//! Settings, crash recovery and logs on disk.
use davspo_core::{engine::Recovery, settings::Settings};
use serde::{de::DeserializeOwned, Serialize};
use std::{
    collections::VecDeque,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

const LOG_LINES: usize = 300;
const LOG_BYTES: u64 = 1_000_000;

pub struct Storage {
    settings: PathBuf,
    /// Present on disk only while we have changed the player's volume.
    recovery: PathBuf,
}

impl Storage {
    pub fn new(folder: &Path) -> io::Result<Self> {
        fs::create_dir_all(folder)?;
        Ok(Self { settings: folder.join("settings.json"), recovery: folder.join("recovery.json") })
    }

    /// `None` on first launch, or if the file is damaged.
    pub fn settings(&self) -> Option<Settings> {
        read(&self.settings).map(Settings::sanitized)
    }

    pub fn save_settings(&self, settings: &Settings) -> io::Result<()> {
        write(&self.settings, settings)
    }

    pub fn recovery(&self) -> Option<Recovery> {
        read(&self.recovery)
    }

    pub fn save_recovery(&self, recovery: Option<Recovery>) -> io::Result<()> {
        match recovery {
            Some(recovery) => write(&self.recovery, &recovery),
            None => match fs::remove_file(&self.recovery) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
        }
    }
}

fn read<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// Replaces the file in one step so a crash cannot leave half of it.
fn write(path: &Path, value: &impl Serialize) -> io::Result<()> {
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, serde_json::to_vec_pretty(value)?)?;
    fs::rename(temporary, path)
}

pub struct Log {
    lines: VecDeque<String>,
    path: PathBuf,
    file: Option<fs::File>,
}

impl Log {
    pub fn open(folder: &Path) -> Self {
        let path = folder.join("davspo.log");
        let _ = fs::create_dir_all(folder);
        if fs::metadata(&path).is_ok_and(|m| m.len() > LOG_BYTES) {
            let _ = fs::rename(&path, folder.join("davspo.old.log"));
        }
        let file = fs::OpenOptions::new().create(true).append(true).open(&path).ok();
        Self { lines: VecDeque::new(), path, file }
    }

    pub fn add(&mut self, text: &str) -> String {
        let now = chrono::Local::now();
        if let Some(file) = &mut self.file {
            let _ = writeln!(file, "{} {text}", now.format("%Y-%m-%d %H:%M:%S%.3f"));
        }
        let line = format!("{} {text}", now.format("%H:%M:%S%.3f"));
        self.lines.push_back(line.clone());
        if self.lines.len() > LOG_LINES {
            self.lines.pop_front();
        }
        line
    }

    pub fn lines(&self) -> Vec<String> {
        self.lines.iter().cloned().collect()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_missing_damaged_and_outdated_files() {
        let folder = std::env::temp_dir().join(format!("davspo-test-{}", std::process::id()));
        let storage = Storage::new(&folder).unwrap();
        assert_eq!(storage.settings(), None);

        fs::write(&storage.settings, b"{ not json").unwrap();
        assert_eq!(storage.settings(), None);

        fs::write(&storage.settings, br#"{"duckPercent": 250, "removedOption": 1}"#).unwrap();
        assert_eq!(storage.settings(), Some(Settings { duck_percent: 100, ..Default::default() }));

        let recovery = Recovery { low: 20.0, high: 20.0, original: 80.0 };
        storage.save_recovery(Some(recovery)).unwrap();
        assert_eq!(storage.recovery(), Some(recovery));
        storage.save_recovery(None).unwrap();
        storage.save_recovery(None).unwrap();
        assert_eq!(storage.recovery(), None);
        fs::remove_dir_all(folder).unwrap();
    }
}
