//! Controls Spotify with the Apple events behind its AppleScript dictionary.
//!
//! Sending events directly avoids starting `osascript` for every fade step. Events
//! go to a process id, so they can never launch Spotify.
use davspo_core::player::{Command, Playback, Player, PlayerError, Snapshot, Track};
use objc2::rc::{autoreleasepool, Retained};
use objc2_foundation::{NSAppleEventDescriptor as Descriptor, NSAppleEventSendOptions};

const BUNDLE_ID: &str = "com.spotify.client";
const TIMEOUT_SECS: f64 = 2.0;

const fn code(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

// From `sdef /Applications/Spotify.app`.
const CURRENT_TRACK: u32 = code(b"pTrk");
const SOUND_VOLUME: u32 = code(b"pVol");
const PLAYER_STATE: u32 = code(b"pPlS");
const NAME: u32 = code(b"pnam");
const ARTIST: u32 = code(b"pArt");
const PLAYING: u32 = code(b"kPSP");
const PAUSED: u32 = code(b"kPSp");
const SPOTIFY: u32 = code(b"spfy");

const NOT_RUNNING: isize = -600;
const CONNECTION_INVALID: isize = -609;
const NOT_PERMITTED: isize = -1743;

#[derive(Default)]
pub struct Spotify {
    last_sent: Option<i32>,
}

enum Failure {
    Gone,
    Error(PlayerError),
}

impl Player for Spotify {
    fn name(&self) -> &'static str {
        "Spotify"
    }

    fn snapshot(&mut self) -> Result<Option<Snapshot>, PlayerError> {
        self.ask(|spotify, pid| {
            let playback = match get(pid, &property(PLAYER_STATE, None))?.enumCodeValue() {
                PLAYING => Playback::Playing,
                PAUSED => Playback::Paused,
                _ => Playback::Stopped,
            };
            let reading = get(pid, &property(SOUND_VOLUME, None))?.int32Value().clamp(0, 100);
            Ok(Snapshot { playback, volume: actual_volume(reading, spotify.last_sent) as f32 })
        })
    }

    fn track(&mut self) -> Result<Option<Track>, PlayerError> {
        let track = self.ask(|_, pid| {
            // There is no current track when stopped, so failing to read one is normal.
            let text = |key| {
                let value = get(pid, &property(key, Some(&property(CURRENT_TRACK, None)))).ok()?;
                value.stringValue().map(|s| s.to_string()).filter(|s| !s.is_empty())
            };
            Ok(text(NAME).map(|title| Track { title, artist: text(ARTIST).unwrap_or_default() }))
        })?;
        Ok(track.flatten())
    }

    fn execute(&mut self, command: Command) -> Result<(), PlayerError> {
        self.ask(|spotify, pid| {
            let event = match command {
                Command::Play => event(pid, SPOTIFY, code(b"Play")),
                Command::Pause => event(pid, SPOTIFY, code(b"Paus")),
                Command::Next => event(pid, SPOTIFY, code(b"Next")),
                Command::Previous => event(pid, SPOTIFY, code(b"Prev")),
                Command::SetVolume(volume) => {
                    let volume = volume.round().clamp(0.0, 100.0) as i32;
                    spotify.last_sent = Some(volume);
                    let event = event(pid, code(b"core"), code(b"setd"));
                    event.setParamDescriptor_forKeyword(&property(SOUND_VOLUME, None), code(b"----"));
                    event.setParamDescriptor_forKeyword(&Descriptor::descriptorWithInt32(volume), code(b"data"));
                    event
                }
            };
            // Spotify answers one event per frame (16 ms). Not waiting keeps fades smooth;
            // the next snapshot reveals any problem.
            send(&event, NSAppleEventSendOptions::NoReply).map(|_| ())
        })
        .map(|_| ())
    }
}

impl Spotify {
    fn ask<T>(&mut self, f: impl FnOnce(&mut Self, i32) -> Result<T, Failure>) -> Result<Option<T>, PlayerError> {
        autoreleasepool(|_| {
            let Some(pid) = super::running_pid(BUNDLE_ID) else { return Ok(None) };
            match f(self, pid) {
                Ok(value) => Ok(Some(value)),
                Err(Failure::Gone) => Ok(None),
                Err(Failure::Error(error)) => Err(error),
            }
        })
    }
}

/// Undoes Spotify's rounding: after setting `v` it reports `v - 1`, except at multiples
/// of 20. Saving and restoring raw readings would lower the volume by 1 each time.
fn actual_volume(reading: i32, last_sent: Option<i32>) -> i32 {
    match last_sent {
        // Also keeps us from drifting if a future version rounds differently.
        Some(sent) if reading == sent || reading == sent - 1 => sent,
        _ if reading % 20 == 0 => reading,
        _ => reading + 1,
    }
}

fn get(pid: i32, what: &Descriptor) -> Result<Retained<Descriptor>, Failure> {
    let event = event(pid, code(b"core"), code(b"getd"));
    event.setParamDescriptor_forKeyword(what, code(b"----"));
    let reply = send(&event, NSAppleEventSendOptions::WaitForReply)?;
    reply
        .paramDescriptorForKeyword(code(b"----"))
        .ok_or_else(|| Failure::Error(PlayerError::Other("Spotify sent an empty reply".into())))
}

fn event(pid: i32, class: u32, id: u32) -> Retained<Descriptor> {
    let target = Descriptor::descriptorWithProcessIdentifier(pid);
    Descriptor::appleEventWithEventClass_eventID_targetDescriptor_returnID_transactionID(
        class, id, Some(&target), -1, 0, // kAutoGenerateReturnID, kAnyTransactionID
    )
}

/// An object specifier: "`key` of `container`", or of the application itself.
fn property(key: u32, container: Option<&Descriptor>) -> Retained<Descriptor> {
    let record = Descriptor::recordDescriptor();
    record.setDescriptor_forKeyword(&Descriptor::descriptorWithTypeCode(code(b"prop")), code(b"want"));
    record.setDescriptor_forKeyword(&Descriptor::descriptorWithEnumCode(code(b"prop")), code(b"form"));
    record.setDescriptor_forKeyword(&Descriptor::descriptorWithTypeCode(key), code(b"seld"));
    let null = Descriptor::nullDescriptor();
    record.setDescriptor_forKeyword(container.unwrap_or(&null), code(b"from"));
    record.coerceToDescriptorType(code(b"obj ")).expect("a record always coerces to a specifier")
}

fn send(event: &Descriptor, reply: NSAppleEventSendOptions) -> Result<Retained<Descriptor>, Failure> {
    let options = reply | NSAppleEventSendOptions::NeverInteract;
    let reply = event.sendEventWithOptions_timeout_error(options, TIMEOUT_SECS).map_err(|e| failure(e.code()))?;
    match reply.paramDescriptorForKeyword(code(b"errn")).map(|e| e.int32Value()) {
        None | Some(0) => Ok(reply),
        Some(number) => Err(failure(number as isize)),
    }
}

fn failure(number: isize) -> Failure {
    match number {
        NOT_RUNNING | CONNECTION_INVALID => Failure::Gone,
        NOT_PERMITTED => Failure::Error(PlayerError::PermissionDenied),
        -1712 => Failure::Error(PlayerError::Other("Spotify did not answer in time".into())),
        other => Failure::Error(PlayerError::Other(format!("Spotify returned error {other}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::actual_volume;

    /// Measured on Spotify 1.3.14 for every value from 0 to 100.
    fn spotify_reports(volume: i32) -> i32 {
        if volume % 20 == 0 { volume } else { volume - 1 }
    }

    #[test]
    fn repeated_save_and_restore_never_drifts() {
        for rounding in [spotify_reports, |v| v] {
            for start in 0..=100 {
                let first = actual_volume(rounding(start), None);
                assert!((first - start).abs() <= 1, "{start}");
                let mut volume = first;
                for _ in 0..50 {
                    volume = actual_volume(rounding(volume), Some(volume));
                }
                assert_eq!(volume, first, "{start}");
            }
        }
    }
}
