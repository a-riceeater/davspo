# davspo

Pauses, ducks or mutes your music while your DaVinci Resolve timeline plays, and
puts it back afterwards. Lives in the menu bar (macOS) or system tray (Windows).
Works with Resolve Free. No server, no Spotify developer account, no Web API.

**Status:** tested on macOS with Resolve Free 21.2.1. The Windows code compiles but
has never been run. See [docs/DETECTION.md](docs/DETECTION.md) for how detection
works, its measurements and its limits.

## Behaviour

- Music is only resumed if davspo paused it.
- If you press play, pause or change the volume while davspo is holding the music,
  you win: it leaves things alone until the timeline next starts.
- Stopping and starting again within the restore delay changes nothing.
- Quitting, disabling, or losing Resolve or Spotify restores the music. After a
  crash, a changed volume is repaired on the next launch.
- Only Spotify's own volume is changed, never the system's or Resolve's.

On first use macOS asks whether davspo may control Spotify. If you decline, change
it in System Settings > Privacy & Security > Automation.

## Layout

| Crate | Contents |
|---|---|
| `davspo-core` | State machine, controller and settings. No OS code, fully tested |
| `davspo-platform` | Resolve detection and Spotify control for each OS |
| `davspo-app` | Tauri tray app, settings window, storage |

To support another player, implement `Player` from `davspo-core/src/player.rs`. To
support another detection method, implement `ResolveMonitor` from `resolve.rs`.

## Building

Needs Rust and `cargo install tauri-cli --version '^2'`.

```sh
cargo test
cd crates/davspo-app && cargo tauri build            # app and installer
cargo run --release -p davspo-platform --example probe      # watch the live signals
cargo run --release -p davspo-platform --example headless   # automation without a window
```

On an exFAT or network drive, set `CARGO_TARGET_DIR` to a folder on your internal
disk, and if the build complains about files starting with `._`, delete them with
`find . -name '._*' -delete`.
