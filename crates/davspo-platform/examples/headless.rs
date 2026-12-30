//! Runs the real automation without a window, logging every decision.
//!
//!   cargo run --release --example headless [seconds] [pause|duck|mute] [fade_ms] [delay_ms]
use davspo_core::{controller::Controller, settings::{Action, Settings}};
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |i: usize, default| args.get(i).and_then(|s| s.parse().ok()).unwrap_or(default);
    let action = match args.get(1).map(String::as_str) {
        Some("duck") => Action::Duck,
        Some("mute") => Action::Mute,
        _ => Action::Pause,
    };
    let settings =
        Settings { action, fade_ms: number(2, 300), resume_delay_ms: number(3, 1000), ..Default::default() };
    let mut controller = Controller::new(davspo_platform::monitor(), davspo_platform::spotify(), settings);
    let start = Instant::now();
    let now = || start.elapsed().as_secs_f64();
    while start.elapsed() < Duration::from_secs(number(0, 30) as u64) {
        let sleep = controller.step(now());
        for line in controller.take_log() {
            println!("{:8.3}s  {line}", now());
        }
        std::thread::sleep(sleep);
    }
    controller.shutdown(now());
    std::thread::sleep(Duration::from_millis(200));
}
