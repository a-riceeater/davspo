#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod storage;
mod worker;

use davspo_core::{
    controller::View,
    player::{Command, Playback},
    resolve::ResolveStatus,
    settings::Settings,
};
use serde::Serialize;
use std::{
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};
use storage::{Log, Storage};
use tauri::{
    image::Image,
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
    AppHandle, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder, WindowEvent, Wry,
};
use tauri_plugin_autostart::ManagerExt;
use worker::{note, Message, Shared};

struct Davspo {
    shared: Arc<Mutex<Shared>>,
    storage: Storage,
    worker: Mutex<mpsc::Sender<Message>>,
}

struct Tray {
    status: MenuItem<Wry>,
    enabled: CheckMenuItem<Wry>,
}

impl Davspo {
    fn send(&self, message: Message) {
        let _ = self.worker.lock().unwrap().send(message);
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Everything {
    settings: Settings,
    view: Option<View>,
    launch_at_login: bool,
    log: Vec<String>,
    log_path: String,
}

#[tauri::command]
fn load(app: AppHandle, state: State<Davspo>) -> Everything {
    let shared = state.shared.lock().unwrap();
    Everything {
        settings: shared.settings.clone(),
        view: shared.view.clone(),
        launch_at_login: app.autolaunch().is_enabled().unwrap_or(false),
        log: shared.log.lines(),
        log_path: shared.log.path().display().to_string(),
    }
}

#[tauri::command]
fn save_settings(app: AppHandle, settings: Settings) -> Result<(), String> {
    apply_settings(&app, settings.sanitized())
}

#[tauri::command]
fn control(state: State<Davspo>, action: &str) -> Result<(), String> {
    let command = match action {
        "play" => Command::Play,
        "pause" => Command::Pause,
        "next" => Command::Next,
        "previous" => Command::Previous,
        _ => return Err(format!("unknown action {action}")),
    };
    state.send(Message::Player(command));
    Ok(())
}

#[tauri::command]
fn set_launch_at_login(app: AppHandle, enabled: bool) -> Result<bool, String> {
    let launcher = app.autolaunch();
    let result = if enabled { launcher.enable() } else { launcher.disable() };
    result.map_err(|e| e.to_string())?;
    launcher.is_enabled().map_err(|e| e.to_string())
}

fn apply_settings(app: &AppHandle, settings: Settings) -> Result<(), String> {
    let state = app.state::<Davspo>();
    state.shared.lock().unwrap().settings = settings.clone();
    let _ = app.state::<Tray>().enabled.set_checked(settings.enabled);
    state.send(Message::Settings(settings.clone()));
    state.storage.save_settings(&settings).map_err(|e| {
        let text = format!("Could not save settings: {e}");
        note(app, &state.shared, &text);
        text
    })
}

fn show_status(app: &AppHandle, view: &View) {
    let resolve = match &view.resolve {
        ResolveStatus::NotRunning => "Resolve not running",
        ResolveStatus::Stopped => "Resolve stopped",
        ResolveStatus::Playing => "Resolve playing",
        ResolveStatus::Unavailable(_) => "Resolve unreadable",
    };
    let music = match view.player.playback {
        _ if view.player.error.is_some() => "needs attention",
        Some(Playback::Playing) => "playing",
        Some(_) => "paused",
        None => "not running",
    };
    if let Some(tray) = app.try_state::<Tray>() {
        let _ = tray.status.set_text(format!("{resolve} · {} {music}", view.player.name));
    }
}

/// The window exists only while it is open, so its web view costs nothing in the background.
fn open_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show().and_then(|_| window.set_focus());
        return;
    }
    let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
        .title("davspo")
        .inner_size(380.0, 640.0)
        .min_inner_size(340.0, 420.0)
        .maximizable(false)
        .build();
    match window {
        Ok(window) => {
            let _ = window.set_focus();
            app.state::<Davspo>().send(Message::Watched(true));
            let app = app.clone();
            window.on_window_event(move |event| {
                if matches!(event, WindowEvent::Destroyed) {
                    app.state::<Davspo>().send(Message::Watched(false));
                }
            });
        }
        Err(error) => note(app, &app.state::<Davspo>().shared, &format!("Could not open the window: {error}")),
    }
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "macos")]
    app.set_activation_policy(tauri::ActivationPolicy::Accessory);

    let folder = app.path().app_config_dir()?;
    let storage = Storage::new(&folder)?;
    let saved = storage.settings();
    let first_launch = saved.is_none();
    let settings = saved.unwrap_or_default();
    let log = Log::open(&app.path().app_log_dir()?);
    let shared = Arc::new(Mutex::new(Shared { settings: settings.clone(), view: None, log }));

    let status = MenuItem::with_id(app, "status", "Starting…", false, None::<&str>)?;
    let enabled =
        CheckMenuItem::with_id(app, "enabled", "Automation Enabled", true, settings.enabled, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &status,
            &PredefinedMenuItem::separator(app)?,
            &enabled,
            &MenuItem::with_id(app, "open", "Open davspo…", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "quit", "Quit davspo", true, None::<&str>)?,
        ],
    )?;
    app.manage(Tray { status, enabled });
    TrayIconBuilder::with_id("tray")
        .icon_templated(Image::from_bytes(include_bytes!("../icons/tray.png"))?)
        .tooltip("davspo")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "enabled" => {
                let mut settings = app.state::<Davspo>().shared.lock().unwrap().settings.clone();
                settings.enabled = !settings.enabled;
                let _ = apply_settings(app, settings.clone());
                let _ = tauri::Emitter::emit(app, "settings", settings);
            }
            "open" => open_window(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;

    let (sender, inbox) = mpsc::channel();
    app.manage(Davspo { shared: shared.clone(), storage: Storage::new(&folder)?, worker: Mutex::new(sender) });
    let handle = app.handle().clone();
    note(&handle, &shared, &format!("davspo {} started", app.package_info().version));
    std::thread::Builder::new().name("worker".into()).spawn(move || worker::run(handle, storage, shared, inbox))?;

    if first_launch {
        let _ = app.state::<Davspo>().storage.save_settings(&settings);
        open_window(app.handle());
    }
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| open_window(app)))
        .plugin(tauri_plugin_autostart::Builder::new().build())
        .invoke_handler(tauri::generate_handler![load, save_settings, control, set_launch_at_login])
        .setup(setup)
        .build(tauri::generate_context!())
        .expect("davspo could not start")
        .run(|app, event| match event {
            // Closing the window leaves us in the tray; only an explicit quit carries a code.
            RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
            // Opened again from Finder or the Dock while already running.
            #[cfg(target_os = "macos")]
            RunEvent::Reopen { .. } => open_window(app),
            RunEvent::Exit => {
                let (done, finished) = mpsc::channel();
                app.state::<Davspo>().send(Message::Shutdown(done));
                let _ = finished.recv_timeout(Duration::from_secs(3));
            }
            _ => {}
        });
}
