//! Owns the controller on its own thread, so a slow window can never delay the music.
use crate::storage::{Log, Storage};
use davspo_core::{
    controller::{Controller, View},
    player::Command,
    settings::Settings,
};
use std::{
    sync::{
        mpsc::{Receiver, RecvTimeoutError, Sender},
        Arc, Mutex,
    },
    time::Instant,
};
use tauri::{AppHandle, Emitter};

pub enum Message {
    Settings(Settings),
    Player(Command),
    /// Whether the window is open.
    Watched(bool),
    /// Restore the music, answer, and stop.
    Shutdown(Sender<()>),
}

pub struct Shared {
    pub settings: Settings,
    pub view: Option<View>,
    pub log: Log,
}

pub fn run(app: AppHandle, storage: Storage, shared: Arc<Mutex<Shared>>, inbox: Receiver<Message>) {
    davspo_platform::stay_responsive();
    let start = Instant::now();
    let now = || start.elapsed().as_secs_f64();
    let settings = shared.lock().unwrap().settings.clone();
    let mut controller = Controller::new(davspo_platform::monitor(), davspo_platform::spotify(), settings);
    let mut saved = storage.recovery();
    if let Some(recovery) = saved {
        note(&app, &shared, "Checking for a volume left changed by the last run");
        controller.recover(recovery);
    }

    loop {
        let sleep = controller.step(now());
        for line in controller.take_log() {
            note(&app, &shared, &line);
        }

        // Keep the note from a crashed run until the player has been seen, then follow our own changes.
        let changed = controller.engine().recovery();
        if changed != saved && (changed.is_some() || controller.view().player.playback.is_some()) {
            if let Err(error) = storage.save_recovery(changed) {
                note(&app, &shared, &format!("Could not save the recovery file: {error}"));
            }
            saved = changed;
        }

        let view = controller.view();
        let is_new = shared.lock().unwrap().view.replace(view.clone()).as_ref() != Some(&view);
        if is_new {
            crate::show_status(&app, &view);
            let _ = app.emit("view", &view);
        }

        match inbox.recv_timeout(sleep) {
            Ok(Message::Settings(settings)) => controller.set_settings(settings, now()),
            Ok(Message::Player(command)) => controller.user_command(command, now()),
            Ok(Message::Watched(watched)) => controller.set_watched(watched, now()),
            Ok(Message::Shutdown(done)) => {
                controller.shutdown(now());
                let _ = storage.save_recovery(None);
                note(&app, &shared, "Stopped");
                let _ = done.send(());
                return;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

pub fn note(app: &AppHandle, shared: &Mutex<Shared>, text: &str) {
    let line = shared.lock().unwrap().log.add(text);
    let _ = app.emit("log", line);
}
