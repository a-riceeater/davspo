//! The state machine that decides what to do to the music.
//!
//! ```text
//!            timeline starts              fade done
//!   Idle ───────────────────► Lowering ───────────► Held
//!    ▲                           │  ▲                │ timeline stops
//!    │ fade done                 ▼  │ starts again   ▼
//!   Raising ◄──────────────── Waiting ◄──────────────┘
//!                delay over
//!
//!   any engaged state ── the user changes the music ──► Yielded ── timeline stops ──► Idle
//! ```
use crate::{
    player::{Command, Playback, Snapshot},
    settings::{Action, Settings},
};
use serde::{Deserialize, Serialize};

/// Players round volumes, so a readback this close is still ours.
const VOLUME_TOLERANCE: f32 = 2.5;
/// Ignore readbacks this soon after a command; they may predate it.
const SETTLE: f64 = 0.7;
/// Let the player's audio buffer drain before raising the volume of paused music.
const DRAIN: f64 = 0.25;

/// Everything needed to put the music back.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Hold {
    /// The volume before we touched anything.
    original: f32,
    /// The volume we last asked for.
    level: f32,
    /// Where lowering ends. Pausing also fades towards zero first.
    target: f32,
    /// True only while the music is paused because of us.
    paused: bool,
}

/// How to recognise a volume we left changed, should we crash or the player quit.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Recovery {
    /// Our volume is between these. They only differ during a fade.
    pub low: f32,
    pub high: f32,
    pub original: f32,
}

impl Recovery {
    fn matches(&self, volume: f32) -> bool {
        (self.low - VOLUME_TOLERANCE..=self.high + VOLUME_TOLERANCE).contains(&volume)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    Idle,
    Lowering(Fade),
    Held { restore_volume_at: Option<f64> },
    Waiting { until: f64 },
    Raising(Fade),
    Yielded,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Fade {
    from: f32,
    to: f32,
    start: f64,
    duration: f64,
}

impl Fade {
    fn level(&self, now: f64) -> (f32, bool) {
        let progress = if self.duration <= 0.0 { 1.0 } else { ((now - self.start) / self.duration).clamp(0.0, 1.0) };
        let eased = progress * progress * (3.0 - 2.0 * progress);
        (self.from + (self.to - self.from) * eased as f32, progress >= 1.0)
    }
}

#[derive(Debug)]
pub struct Engine {
    settings: Settings,
    phase: Phase,
    hold: Option<Hold>,
    active: bool,
    quiet_until: f64,
    /// A volume we changed on a player that then quit, or before a crash.
    orphan: Option<Recovery>,
}

impl Engine {
    pub fn new(settings: Settings) -> Self {
        Self { settings, phase: Phase::Idle, hold: None, active: false, quiet_until: 0.0, orphan: None }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// What to save so the volume can be repaired later. `None` when it needs no repair.
    pub fn recovery(&self) -> Option<Recovery> {
        let hold = self.hold?;
        let (low, high) = match self.phase {
            Phase::Lowering(fade) | Phase::Raising(fade) => (fade.from.min(fade.to), fade.from.max(fade.to)),
            _ => (hold.level, hold.level),
        };
        (low != hold.original || high != hold.original).then_some(Recovery { low, high, original: hold.original })
    }

    pub fn is_fading(&self) -> bool {
        matches!(self.phase, Phase::Lowering(_) | Phase::Raising(_))
    }

    pub fn is_engaged(&self) -> bool {
        self.hold.is_some()
    }

    pub fn describe(&self) -> &'static str {
        match self.phase {
            Phase::Idle => "idle",
            Phase::Lowering(_) => "lowering",
            Phase::Held { .. } => "holding",
            Phase::Waiting { .. } => "waiting to restore",
            Phase::Raising(_) => "restoring",
            Phase::Yielded => "yielded to you",
        }
    }

    /// A volume left changed by an earlier run or by a player that quit.
    pub fn adopt_orphan(&mut self, recovery: Recovery) {
        self.orphan = Some(recovery);
    }

    /// The timeline started. `music` must be fresh, because it decides what we restore later.
    pub fn timeline_started(&mut self, music: Option<&Snapshot>, now: f64) -> Vec<Command> {
        if self.active {
            return vec![];
        }
        self.active = true;
        if !self.settings.enabled || self.settings.action == Action::Nothing {
            return vec![];
        }
        if let Some(hold) = self.hold {
            // Started again before the music was back.
            if hold.paused {
                self.phase = Phase::Held { restore_volume_at: self.volume_due(hold, now) };
                return vec![];
            }
            return self.lower(now);
        }
        let Some(music) = music.filter(|m| m.playback == Playback::Playing) else {
            return vec![]; // Nothing to do, and so nothing to resume later.
        };
        // A volume we left lowered earlier is not the one to go back to.
        let original = match self.orphan.take() {
            Some(orphan) if orphan.matches(music.volume) => orphan.original,
            _ => music.volume,
        };
        self.hold = Some(Hold { original, level: music.volume, target: self.target(original), paused: false });
        self.lower(now)
    }

    pub fn timeline_stopped(&mut self, now: f64) -> Vec<Command> {
        if !self.active {
            return vec![];
        }
        self.active = false;
        match self.phase {
            Phase::Lowering(_) | Phase::Held { .. } => {
                self.phase = Phase::Waiting { until: now + self.settings.resume_delay_ms as f64 / 1000.0 };
                self.tick(now)
            }
            Phase::Yielded => {
                self.phase = Phase::Idle;
                vec![]
            }
            _ => vec![],
        }
    }

    /// Advances fades and delays.
    pub fn tick(&mut self, now: f64) -> Vec<Command> {
        let Some(mut hold) = self.hold else { return vec![] };
        match self.phase {
            Phase::Lowering(fade) => {
                let (level, done) = fade.level(now);
                let mut commands = vec![];
                if self.settings.action == Action::Pause {
                    if done {
                        hold.paused = true;
                        commands.push(Command::Pause);
                    } else {
                        commands.extend(change(&mut hold, level));
                    }
                } else {
                    commands.extend(change(&mut hold, level));
                }
                if done {
                    let restore_volume_at = self.volume_due(hold, now);
                    self.phase = Phase::Held { restore_volume_at };
                }
                self.hold = Some(hold);
                self.sent(commands, now)
            }
            Phase::Held { restore_volume_at: Some(at) } if now >= at => {
                self.phase = Phase::Held { restore_volume_at: None };
                let commands = restore(&mut hold).into_iter().collect();
                self.hold = Some(hold);
                self.sent(commands, now)
            }
            Phase::Waiting { until } if now >= until => {
                let duration = self.settings.fade_ms as f64 / 1000.0;
                let mut commands = vec![];
                if hold.paused {
                    if duration > 0.0 {
                        hold.level = 0.0;
                        commands.push(Command::SetVolume(0.0));
                    } else {
                        commands.extend(restore(&mut hold));
                    }
                    commands.push(Command::Play);
                    hold.paused = false;
                }
                self.hold = Some(hold);
                self.phase = Phase::Raising(self.fade(hold.level, hold.original, now));
                let mut commands = self.sent(commands, now);
                if duration <= 0.0 {
                    commands.extend(self.tick(now));
                }
                commands
            }
            Phase::Raising(fade) => {
                let (level, done) = fade.level(now);
                let commands = change(&mut hold, level).into_iter().collect();
                self.hold = (!done).then_some(hold);
                if done {
                    self.phase = Phase::Idle;
                }
                self.sent(commands, now)
            }
            _ => vec![],
        }
    }

    /// Compares what the player reports with what we asked for, to spot the user stepping in.
    pub fn observe(&mut self, music: Option<&Snapshot>, now: f64) -> Vec<Command> {
        let Some(music) = music else {
            if self.hold.is_some() {
                self.orphan = self.recovery();
                self.hold = None;
                self.yield_to_user();
            }
            return vec![];
        };
        if let Some(orphan) = self.orphan.take() {
            if self.hold.is_none() && orphan.matches(music.volume) {
                return self.sent(vec![Command::SetVolume(orphan.original)], now);
            }
        }
        if now < self.quiet_until || !matches!(self.phase, Phase::Held { .. } | Phase::Waiting { .. }) {
            return vec![];
        }
        let Some(hold) = self.hold.as_mut() else { return vec![] };
        let volume_changed = (music.volume - hold.level).abs() > VOLUME_TOLERANCE;
        let playing = music.playback == Playback::Playing;
        if hold.paused {
            if playing {
                return self.release_to_user(!volume_changed, now);
            }
            if volume_changed {
                hold.original = music.volume; // They want this volume when it resumes.
                hold.level = music.volume;
            }
            return vec![];
        }
        if volume_changed || !playing {
            return self.release_to_user(!volume_changed, now);
        }
        vec![]
    }

    /// The user pressed play or pause in our own window.
    pub fn user_took_over(&mut self, now: f64) -> Vec<Command> {
        self.release_to_user(true, now)
    }

    /// Applies new settings. The next `timeline_started` sees them, so callers keep polling as usual.
    pub fn set_settings(&mut self, settings: Settings, now: f64) -> Vec<Command> {
        let before = std::mem::replace(&mut self.settings, settings);
        let engaged_differently = before.action != self.settings.action || !self.settings.enabled;
        if engaged_differently || (before.enabled != self.settings.enabled) {
            let commands = self.release_now(now);
            // Forget the timeline so that, if it is still playing, it counts as a new start.
            self.active = false;
            return commands;
        }
        if before.duck_percent != self.settings.duck_percent && self.settings.action == Action::Duck {
            if let Some(original) = self.hold.map(|h| h.original) {
                let target = self.target(original);
                self.hold.as_mut().unwrap().target = target;
                if matches!(self.phase, Phase::Lowering(_) | Phase::Held { .. }) {
                    return self.lower(now);
                }
            }
        }
        vec![]
    }

    /// Puts everything back at once, for shutdown.
    pub fn release_now(&mut self, now: f64) -> Vec<Command> {
        self.phase = Phase::Idle;
        let Some(mut hold) = self.hold.take() else { return vec![] };
        let mut commands: Vec<_> = restore(&mut hold).into_iter().collect();
        if hold.paused {
            commands.push(Command::Play);
        }
        self.sent(commands, now)
    }

    fn release_to_user(&mut self, restore_volume: bool, now: f64) -> Vec<Command> {
        let mut commands = vec![];
        if let Some(mut hold) = self.hold.take() {
            if restore_volume {
                commands.extend(restore(&mut hold));
            }
        }
        self.yield_to_user();
        self.sent(commands, now)
    }

    fn yield_to_user(&mut self) {
        self.phase = if self.active { Phase::Yielded } else { Phase::Idle };
    }

    fn target(&self, original: f32) -> f32 {
        match self.settings.action {
            Action::Duck => original * self.settings.duck_percent as f32 / 100.0,
            _ => 0.0,
        }
    }

    fn lower(&mut self, now: f64) -> Vec<Command> {
        let hold = self.hold.expect("lowering without a hold");
        self.phase = Phase::Lowering(self.fade(hold.level, hold.target, now));
        self.tick(now)
    }

    /// Partial fades take proportionally less time, so quick toggling stays responsive.
    fn fade(&self, from: f32, to: f32, now: f64) -> Fade {
        let original = self.hold.map_or(100.0, |h| h.original);
        let full = (original - self.target(original)).abs().max(1.0);
        let share = ((from - to).abs() / full).min(1.0) as f64;
        Fade { from, to, start: now, duration: self.settings.fade_ms as f64 / 1000.0 * share }
    }

    fn volume_due(&self, hold: Hold, now: f64) -> Option<f64> {
        (hold.paused && hold.level != hold.original).then_some(now + DRAIN)
    }

    fn sent(&mut self, commands: Vec<Command>, now: f64) -> Vec<Command> {
        if !commands.is_empty() {
            self.quiet_until = now + SETTLE;
        }
        commands
    }
}

/// Skips steps too small to hear, but always lands exactly on the final value.
fn change(hold: &mut Hold, level: f32) -> Option<Command> {
    let landing = level == hold.original || level == hold.target;
    if level == hold.level || (!landing && (level - hold.level).abs() < 1.0) {
        return None;
    }
    hold.level = level;
    Some(Command::SetVolume(level))
}

fn restore(hold: &mut Hold) -> Option<Command> {
    change(hold, hold.original)
}
