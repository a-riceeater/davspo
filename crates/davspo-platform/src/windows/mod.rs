mod audio;
mod resolve;
mod spotify;

use davspo_core::resolve::{ResolveMonitor, ResolveStatus};
use std::{
    collections::HashSet,
    mem::size_of,
    sync::{Arc, Mutex},
    time::Duration,
};
use windows::Win32::{
    Foundation::CloseHandle,
    System::{
        Com::{CoInitializeEx, COINIT_MULTITHREADED},
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
        },
    },
};

pub fn monitor() -> impl ResolveMonitor {
    Background::start()
}

/// Reading Resolve's interface can take many seconds while it is playing, so it gets
/// its own thread and never holds up the music.
struct Background(Arc<Mutex<ResolveStatus>>);

impl Background {
    fn start() -> Self {
        let latest = Arc::new(Mutex::new(ResolveStatus::NotRunning));
        let theirs = Arc::downgrade(&latest);
        std::thread::spawn(move || {
            init_com();
            let mut monitor = resolve::TransportMonitor::default();
            // Ends once the monitor is dropped.
            while theirs.strong_count() > 0 {
                let status = monitor.poll();
                let idle = status == ResolveStatus::NotRunning;
                if let Some(latest) = theirs.upgrade() {
                    *latest.lock().unwrap() = status;
                }
                std::thread::sleep(Duration::from_millis(if idle { 1000 } else { 40 }));
            }
        });
        Self(latest)
    }
}

impl ResolveMonitor for Background {
    fn poll(&mut self) -> ResolveStatus {
        self.0.lock().unwrap().clone()
    }
}

pub fn spotify() -> impl davspo_core::player::Player {
    init_com();
    spotify::Spotify::default()
}

/// Nothing to do: Windows does not suspend tray apps.
pub fn stay_responsive() {}

fn init_com() {
    // SAFETY: harmless when repeated on a thread. The objects stay on the thread that made them.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

/// Ids of all processes with this executable name.
fn pids(executable: &str) -> HashSet<u32> {
    let mut found = HashSet::new();
    // SAFETY: the snapshot handle is closed below and the entry has its size set.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return found };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let end = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
            if String::from_utf16_lossy(&entry.szExeFile[..end]).eq_ignore_ascii_case(executable) {
                found.insert(entry.th32ProcessID);
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    found
}
