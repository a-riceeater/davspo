//! Connects a Resolve monitor to a player through the engine, one step at a time.
use crate::{
    engine::{Engine, Recovery},
    player::{Command, Playback, Player, PlayerError, Snapshot, Track},
    resolve::{ResolveMonitor, ResolveStatus},
    settings::Settings,
};
use serde::Serialize;
use std::time::Duration;

/// How long Resolve may be unreadable before we treat the timeline as stopped.
const SIGNAL_GRACE: f64 = 2.0;
/// How often to look for manual changes while we hold the music.
const ENGAGED_CHECK: f64 = 0.5;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub resolve: ResolveStatus,
    pub player: PlayerView,
    pub engine: &'static str,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerView {
    pub name: &'static str,
    pub running: bool,
    pub playback: Option<Playback>,
    pub track: Option<Track>,
    pub error: Option<String>,
}

pub struct Controller<M, P> {
    monitor: M,
    player: P,
    engine: Engine,
    resolve: ResolveStatus,
    unavailable_since: Option<f64>,
    music: Option<Snapshot>,
    track: Option<Track>,
    error: Option<PlayerError>,
    next_music_check: f64,
    watched: bool,
    log: Vec<String>,
}

impl<M: ResolveMonitor, P: Player> Controller<M, P> {
    pub fn new(monitor: M, player: P, settings: Settings) -> Self {
        Self {
            monitor,
            player,
            engine: Engine::new(settings.sanitized()),
            resolve: ResolveStatus::NotRunning,
            unavailable_since: None,
            music: None,
            track: None,
            error: None,
            next_music_check: 0.0,
            watched: false,
            log: vec![],
        }
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// Repairs a volume that an earlier run left lowered.
    pub fn recover(&mut self, recovery: Recovery) {
        self.engine.adopt_orphan(recovery);
    }

    /// Does whatever is due and returns how long to sleep before the next step.
    pub fn step(&mut self, now: f64) -> Duration {
        let status = self.monitor.poll();
        if status != self.resolve {
            self.log.push(format!("Resolve: {}", describe(&status)));
            self.resolve = status.clone();
        }

        let playing = match status {
            ResolveStatus::Playing => true,
            ResolveStatus::Unavailable(_) => {
                let since = *self.unavailable_since.get_or_insert(now);
                self.engine.is_active() && now - since < SIGNAL_GRACE
            }
            _ => false,
        };
        if !matches!(self.resolve, ResolveStatus::Unavailable(_)) {
            self.unavailable_since = None;
        }

        let before = self.engine.describe();
        if playing && !self.engine.is_active() {
            // While engaged, a readback could be mid-fade; the engine already knows the original.
            if !self.engine.is_engaged() {
                self.refresh_music(now);
            }
            let commands = self.engine.timeline_started(self.music.as_ref(), now);
            self.run(commands, now);
            self.next_music_check = now + ENGAGED_CHECK;
        } else if !playing && self.engine.is_active() {
            let commands = self.engine.timeline_stopped(now);
            self.run(commands, now);
        }

        if now >= self.next_music_check && !self.engine.is_fading() {
            self.refresh_music(now);
            if self.watched {
                match self.player.track() {
                    Ok(track) => self.track = track,
                    Err(error) => self.fail(error),
                }
            }
            let commands = self.engine.observe(self.music.as_ref(), now);
            self.run(commands, now);
        }
        let commands = self.engine.tick(now);
        self.run(commands, now);

        let after = self.engine.describe();
        if after != before {
            self.log.push(format!("Music: {after}"));
        }

        Duration::from_millis(match self.resolve {
            _ if self.engine.is_fading() => 25,
            _ if !self.engine.settings().enabled && !self.watched => 1000,
            ResolveStatus::Playing | ResolveStatus::Stopped => 50,
            _ if self.engine.is_engaged() => 100,
            _ => 1000,
        })
    }

    pub fn set_settings(&mut self, settings: Settings, now: f64) {
        let commands = self.engine.set_settings(settings.sanitized(), now);
        self.run(commands, now);
    }

    /// Keeps the song up to date while someone is looking.
    pub fn set_watched(&mut self, watched: bool, now: f64) {
        self.watched = watched;
        self.next_music_check = now;
    }

    /// A playback button in our own window.
    pub fn user_command(&mut self, command: Command, now: f64) {
        if matches!(command, Command::Play | Command::Pause) {
            let commands = self.engine.user_took_over(now);
            self.run(commands, now);
        }
        self.run(vec![command], now);
        self.next_music_check = now + 0.2;
    }

    /// Puts the music back. Call before exiting.
    pub fn shutdown(&mut self, now: f64) {
        let commands = self.engine.release_now(now);
        self.run(commands, now);
    }

    pub fn take_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log)
    }

    pub fn view(&self) -> View {
        View {
            resolve: self.resolve.clone(),
            player: PlayerView {
                name: self.player.name(),
                running: self.music.is_some() || self.error.is_some(),
                playback: self.music.as_ref().map(|m| m.playback),
                track: self.track.clone(),
                error: self.error.as_ref().map(|e| e.to_string()),
            },
            engine: self.engine.describe(),
        }
    }

    fn refresh_music(&mut self, now: f64) {
        let result = self.player.snapshot();
        self.next_music_check = now
            + match (&result, self.engine.is_engaged()) {
                (Err(_), _) | (Ok(None), _) => 3.0,
                (_, true) => ENGAGED_CHECK,
                _ if self.watched => 1.0,
                _ => 5.0,
            };
        match result {
            Ok(music) => {
                if music.is_some() != self.music.is_some() {
                    let state = if music.is_some() { "connected" } else { "not running" };
                    self.log.push(format!("{}: {state}", self.player.name()));
                }
                self.music = music;
                self.error = None;
            }
            // Keep the last snapshot: a hiccup must not look like the player quitting.
            Err(error) => self.fail(error),
        }
    }

    fn run(&mut self, commands: Vec<Command>, now: f64) {
        for command in commands {
            if !matches!(command, Command::SetVolume(_)) {
                self.log.push(format!("{}: {command:?}", self.player.name()));
            }
            match self.player.execute(command) {
                Ok(()) => self.error = None,
                Err(error) => {
                    self.fail(error);
                    self.next_music_check = now;
                }
            }
        }
    }

    fn fail(&mut self, error: PlayerError) {
        if self.error.as_ref() != Some(&error) {
            self.log.push(format!("{}: {error}", self.player.name()));
            self.error = Some(error);
        }
    }
}

fn describe(status: &ResolveStatus) -> String {
    match status {
        ResolveStatus::NotRunning => "not running".into(),
        ResolveStatus::Stopped => "connected, stopped".into(),
        ResolveStatus::Playing => "playing".into(),
        ResolveStatus::Unavailable(reason) => format!("unavailable ({reason})"),
    }
}
