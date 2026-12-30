//! Drives the whole controller against a simulated Resolve and player.
use davspo_core::{
    controller::Controller,
    engine::Recovery,
    player::{Command, Playback, Player, PlayerError, Snapshot, Track},
    resolve::{ResolveMonitor, ResolveStatus},
    settings::{Action, Settings},
};
use std::{cell::RefCell, rc::Rc};

struct World {
    resolve: ResolveStatus,
    music: Option<Snapshot>,
    fail: bool,
    sent: Vec<(f64, Command)>,
    now: f64,
}
type Shared = Rc<RefCell<World>>;
struct FakeResolve(Shared);
struct FakePlayer(Shared);

impl ResolveMonitor for FakeResolve {
    fn poll(&mut self) -> ResolveStatus {
        self.0.borrow().resolve.clone()
    }
}
impl Player for FakePlayer {
    fn name(&self) -> &'static str {
        "Fake"
    }
    fn snapshot(&mut self) -> Result<Option<Snapshot>, PlayerError> {
        let world = self.0.borrow();
        if world.fail { Err(PlayerError::Other("timeout".into())) } else { Ok(world.music.clone()) }
    }
    fn track(&mut self) -> Result<Option<Track>, PlayerError> {
        Ok(None)
    }
    fn execute(&mut self, command: Command) -> Result<(), PlayerError> {
        let mut world = self.0.borrow_mut();
        let now = world.now;
        world.sent.push((now, command));
        if let Some(music) = &mut world.music {
            match command {
                Command::Play => music.playback = Playback::Playing,
                Command::Pause => music.playback = Playback::Paused,
                // Spotify reports whole percentages, sometimes one lower than asked.
                Command::SetVolume(v) => music.volume = (v.round() - 1.0).max(0.0),
                _ => {}
            }
        }
        Ok(())
    }
}

struct Rig {
    world: Shared,
    controller: Controller<FakeResolve, FakePlayer>,
}

impl Rig {
    fn new(action: Action) -> Self {
        Self::with(Settings { action, duck_percent: 25, resume_delay_ms: 1000, fade_ms: 300, enabled: true })
    }
    fn with(settings: Settings) -> Self {
        let world = Rc::new(RefCell::new(World {
            resolve: ResolveStatus::Stopped,
            music: Some(Snapshot { playback: Playback::Playing, volume: 80.0 }),
            fail: false,
            sent: vec![],
            now: 0.0,
        }));
        let controller = Controller::new(FakeResolve(world.clone()), FakePlayer(world.clone()), settings);
        let mut rig = Self { world, controller };
        rig.run(1.0);
        rig.world.borrow_mut().sent.clear();
        rig
    }
    fn run(&mut self, secs: f64) {
        let end = self.world.borrow().now + secs;
        while self.now() < end {
            let sleep = self.controller.step(self.now());
            self.world.borrow_mut().now += sleep.as_secs_f64();
        }
    }
    fn now(&self) -> f64 {
        self.world.borrow().now
    }
    fn timeline(&mut self, playing: bool, secs: f64) {
        self.world.borrow_mut().resolve = if playing { ResolveStatus::Playing } else { ResolveStatus::Stopped };
        self.run(secs);
    }
    fn playback(&self) -> Playback {
        self.world.borrow().music.as_ref().unwrap().playback
    }
    fn volume(&self) -> f32 {
        self.world.borrow().music.as_ref().unwrap().volume
    }
    fn edit(&self, f: impl FnOnce(&mut Snapshot)) {
        f(self.world.borrow_mut().music.as_mut().unwrap())
    }
    fn count(&self, command: Command) -> usize {
        self.world.borrow().sent.iter().filter(|(_, c)| *c == command).count()
    }
    fn settings(&mut self, f: impl FnOnce(&mut Settings)) {
        let mut settings = self.controller.engine().settings().clone();
        f(&mut settings);
        let now = self.now();
        self.controller.set_settings(settings, now);
    }
}

use Playback::{Paused, Playing};
const FULL: f32 = 79.0; // 80 as the fake player reads it back

#[test]
fn pauses_and_resumes_at_the_original_volume() {
    let mut rig = Rig::new(Action::Pause);
    rig.timeline(true, 2.0);
    assert_eq!((rig.playback(), rig.volume()), (Paused, FULL));
    rig.timeline(false, 0.8);
    assert_eq!(rig.playback(), Paused, "must wait for the delay");
    rig.run(1.0);
    assert_eq!((rig.playback(), rig.volume()), (Playing, FULL));
}

#[test]
fn never_resumes_music_the_user_had_paused() {
    let mut rig = Rig::new(Action::Pause);
    rig.edit(|m| m.playback = Paused);
    rig.timeline(true, 2.0);
    rig.timeline(false, 5.0);
    assert!(rig.world.borrow().sent.is_empty());
}

#[test]
fn ducks_relative_to_the_original_and_restores() {
    let mut rig = Rig::new(Action::Duck);
    rig.timeline(true, 2.0);
    assert_eq!((rig.playback(), rig.volume()), (Playing, 19.0));
    rig.timeline(false, 3.0);
    assert_eq!(rig.volume(), FULL);
    assert_eq!(rig.count(Command::Play) + rig.count(Command::Pause), 0);
}

#[test]
fn mutes_and_restores() {
    let mut rig = Rig::new(Action::Mute);
    rig.timeline(true, 1.0);
    assert_eq!(rig.volume(), 0.0);
    rig.timeline(false, 3.0);
    assert_eq!(rig.volume(), FULL);
}

#[test]
fn does_nothing_when_told_to_or_disabled() {
    for (action, enabled) in [(Action::Nothing, true), (Action::Pause, false)] {
        let mut rig = Rig::with(Settings { action, enabled, ..Settings::default() });
        rig.timeline(true, 2.0);
        rig.timeline(false, 3.0);
        assert!(rig.world.borrow().sent.is_empty());
    }
}

#[test]
fn fades_are_smooth() {
    let mut rig = Rig::new(Action::Duck);
    rig.timeline(true, 1.0);
    let volumes: Vec<f32> = rig.world.borrow().sent.iter()
        .filter_map(|(_, c)| if let Command::SetVolume(v) = c { Some(*v) } else { None }).collect();
    assert!(volumes.len() >= 8, "{volumes:?}");
    assert!(volumes.windows(2).all(|w| w[1] < w[0] && w[0] - w[1] < 15.0), "{volumes:?}");
}

#[test]
fn without_a_fade_it_acts_immediately_and_leaves_volume_alone() {
    let mut rig = Rig::with(Settings { fade_ms: 0, ..Settings::default() });
    let start = rig.now();
    rig.timeline(true, 1.0);
    rig.timeline(false, 3.0);
    let sent = rig.world.borrow().sent.clone();
    assert_eq!(sent.iter().map(|s| s.1).collect::<Vec<_>>(), [Command::Pause, Command::Play]);
    assert!(sent[0].0 - start < 0.06);
}

#[test]
fn rapid_toggling_keeps_the_original_volume_and_does_not_flap() {
    for action in [Action::Pause, Action::Duck, Action::Mute] {
        for (on, off) in [(0.05, 0.05), (0.1, 0.2), (0.35, 0.4), (0.6, 0.9)] {
            let mut rig = Rig::new(action);
            for _ in 0..15 {
                rig.timeline(true, on);
                rig.timeline(false, off);
            }
            assert_eq!(rig.count(Command::Play), 0, "{action:?} {on} {off}: resumed inside the delay");
            rig.run(3.0);
            assert_eq!((rig.playback(), rig.volume()), (Playing, FULL), "{action:?} {on} {off}");
        }
    }
}

#[test]
fn starting_again_while_restoring_lowers_again() {
    for action in [Action::Pause, Action::Duck] {
        let mut rig = Rig::new(action);
        rig.timeline(true, 1.0);
        rig.timeline(false, 1.15); // part way through the fade back up
        rig.timeline(true, 1.0);
        if action == Action::Pause { assert_eq!(rig.playback(), Paused) } else { assert_eq!(rig.volume(), 19.0) }
        rig.timeline(false, 3.0);
        assert_eq!((rig.playback(), rig.volume()), (Playing, FULL));
    }
}

#[test]
fn user_resuming_during_playback_wins() {
    let mut rig = Rig::new(Action::Pause);
    rig.timeline(true, 2.0);
    rig.edit(|m| m.playback = Playing);
    rig.run(2.0);
    assert_eq!(rig.playback(), Playing);
    rig.edit(|m| m.playback = Paused); // and then pausing it themselves
    rig.timeline(false, 5.0);
    assert_eq!(rig.playback(), Paused);
    assert_eq!(rig.count(Command::Play), 0);
    rig.edit(|m| m.playback = Playing);
    rig.timeline(true, 2.0);
    assert_eq!(rig.playback(), Paused, "works again next time");
}

#[test]
fn user_volume_change_while_ducked_is_kept() {
    let mut rig = Rig::new(Action::Duck);
    rig.timeline(true, 2.0);
    rig.edit(|m| m.volume = 50.0);
    rig.run(1.0);
    rig.timeline(false, 3.0);
    assert_eq!(rig.volume(), 50.0);
}

#[test]
fn user_pausing_while_ducked_stays_paused_with_volume_restored() {
    let mut rig = Rig::new(Action::Duck);
    rig.timeline(true, 2.0);
    rig.edit(|m| m.playback = Paused);
    rig.run(1.0);
    rig.timeline(false, 3.0);
    assert_eq!((rig.playback(), rig.volume()), (Paused, FULL));
}

#[test]
fn volume_changed_while_paused_is_used_on_resume() {
    let mut rig = Rig::new(Action::Pause);
    rig.timeline(true, 2.0);
    rig.edit(|m| m.volume = 40.0);
    rig.run(1.0);
    rig.timeline(false, 3.0);
    assert_eq!((rig.playback(), rig.volume()), (Playing, 39.0));
}

#[test]
fn our_own_buttons_count_as_the_user() {
    let mut rig = Rig::new(Action::Pause);
    rig.timeline(true, 2.0);
    let now = rig.now();
    rig.controller.user_command(Command::Pause, now);
    rig.timeline(false, 5.0);
    assert_eq!(rig.playback(), Paused, "they asked for pause, so do not resume");

    let mut rig = Rig::new(Action::Duck);
    rig.timeline(true, 2.0);
    let now = rig.now();
    rig.controller.user_command(Command::Next, now);
    rig.timeline(false, 3.0);
    assert_eq!(rig.volume(), FULL, "skipping a track is not a takeover");
}

#[test]
fn shutdown_and_disabling_restore_at_once() {
    for action in [Action::Pause, Action::Duck] {
        for at in [0.1, 0.35, 2.0] {
            let mut rig = Rig::new(action);
            rig.timeline(true, at);
            let now = rig.now();
            rig.controller.shutdown(now);
            assert_eq!((rig.playback(), rig.volume()), (Playing, FULL), "{action:?} {at}");

            let mut rig = Rig::new(action);
            rig.timeline(true, at);
            rig.settings(|s| s.enabled = false);
            assert_eq!((rig.playback(), rig.volume()), (Playing, FULL));
            rig.run(2.0);
            assert_eq!(rig.playback(), Playing, "stays off");
        }
    }
}

#[test]
fn settings_apply_while_the_timeline_plays() {
    let mut rig = Rig::new(Action::Pause);
    rig.timeline(true, 2.0);
    rig.settings(|s| s.action = Action::Duck);
    rig.run(1.0);
    assert_eq!((rig.playback(), rig.volume()), (Playing, 19.0));
    rig.settings(|s| s.duck_percent = 50);
    rig.run(1.0);
    assert!((rig.volume() - 39.0).abs() <= 1.0, "{}", rig.volume());
    rig.timeline(false, 3.0);
    assert!((rig.volume() - FULL).abs() <= 1.0);
}

#[test]
fn resolve_quitting_restores_the_music() {
    for gone in [ResolveStatus::NotRunning, ResolveStatus::Unavailable("lost".into())] {
        let mut rig = Rig::new(Action::Pause);
        rig.timeline(true, 2.0);
        rig.world.borrow_mut().resolve = gone;
        rig.run(6.0);
        assert_eq!((rig.playback(), rig.volume()), (Playing, FULL));
    }
}

#[test]
fn a_brief_loss_of_signal_changes_nothing() {
    let mut rig = Rig::new(Action::Pause);
    rig.timeline(true, 2.0);
    rig.world.borrow_mut().resolve = ResolveStatus::Unavailable("busy".into());
    rig.run(1.5);
    rig.timeline(true, 2.0);
    assert_eq!((rig.playback(), rig.count(Command::Play)), (Paused, 0));
}

#[test]
fn player_quitting_while_ducked_gets_its_volume_back_on_return() {
    let mut rig = Rig::new(Action::Duck);
    rig.timeline(true, 2.0);
    let music = rig.world.borrow_mut().music.take();
    rig.run(1.0);
    rig.timeline(false, 5.0);
    rig.world.borrow_mut().music = music; // it saved the lowered volume
    rig.run(6.0);
    assert_eq!(rig.volume(), FULL);
}

#[test]
fn a_failing_player_is_not_mistaken_for_one_that_quit() {
    let mut rig = Rig::new(Action::Duck);
    rig.timeline(true, 2.0);
    rig.world.borrow_mut().fail = true;
    rig.run(2.0);
    assert!(rig.controller.view().player.error.is_some());
    rig.world.borrow_mut().fail = false;
    rig.timeline(false, 6.0);
    assert_eq!(rig.volume(), FULL);
    assert!(rig.controller.view().player.error.is_none());
}

#[test]
fn a_crashed_run_is_repaired_unless_the_user_already_did() {
    for (found, expected) in [(20.0, 79.0), (60.0, 60.0)] {
        let mut rig = Rig::new(Action::Duck);
        rig.edit(|m| m.volume = found);
        rig.controller.recover(Recovery { low: 20.0, high: 20.0, original: 80.0 });
        rig.run(6.0);
        assert_eq!(rig.volume(), expected);
    }
}

#[test]
fn a_crashed_run_is_repaired_even_if_the_timeline_is_already_playing() {
    for action in [Action::Pause, Action::Duck] {
        let mut rig = Rig::new(action);
        rig.edit(|m| m.volume = 20.0);
        rig.controller.recover(Recovery { low: 20.0, high: 20.0, original: 80.0 });
        rig.timeline(true, 2.0);
        rig.timeline(false, 3.0);
        assert_eq!((rig.playback(), rig.volume()), (Playing, FULL), "{action:?}");
    }
}

#[test]
fn a_crash_at_any_moment_is_repaired() {
    for action in [Action::Pause, Action::Duck, Action::Mute] {
        let mut rig = Rig::new(action);
        let mut repaired = 0;
        // Play, stop, start again mid-restore, stop: every phase, looking after every step.
        for (playing, secs) in [(true, 0.15), (false, 0.5), (true, 1.0), (false, 1.15), (true, 0.6), (false, 2.0)] {
            rig.world.borrow_mut().resolve = if playing { ResolveStatus::Playing } else { ResolveStatus::Stopped };
            let end = rig.now() + secs;
            while rig.now() < end {
                rig.run(0.001);
                let left_at = rig.volume();
                let Some(recovery) = rig.controller.engine().recovery() else {
                    assert_eq!(left_at, FULL, "{action:?}: changed but not recorded");
                    continue;
                };
                let mut next = Rig::new(action);
                next.edit(|m| m.volume = left_at);
                next.controller.recover(recovery);
                next.run(6.0);
                assert_eq!(next.volume(), FULL, "{action:?} crashed at {left_at} with {recovery:?}");
                repaired += 1;
            }
        }
        assert!(repaired > 30, "{action:?}: only {repaired} crash points");
    }
}
