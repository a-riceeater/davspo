//! Prints what the real integrations see, without changing anything.
//!
//!   cargo run --release --example probe [seconds]
use davspo_core::{player::Player, resolve::ResolveMonitor};
use std::time::{Duration, Instant};

fn main() {
    let secs = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(30);
    let (mut monitor, mut spotify) = (davspo_platform::monitor(), davspo_platform::spotify());
    let start = Instant::now();
    println!("Spotify: {:?} ({:.1} ms)", spotify.snapshot(), start.elapsed().as_secs_f64() * 1000.0);
    let start = Instant::now();
    let (mut last, mut polls, mut busy) = (None, 0u32, Duration::ZERO);
    while start.elapsed() < Duration::from_secs(secs) {
        let before = Instant::now();
        let status = monitor.poll();
        busy += before.elapsed();
        polls += 1;
        if last.as_ref() != Some(&status) {
            println!("{:8.3}s  Resolve: {status:?}", start.elapsed().as_secs_f64());
            last = Some(status);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("{polls} polls, {:.2} ms each", busy.as_secs_f64() * 1000.0 / polls as f64);
}
