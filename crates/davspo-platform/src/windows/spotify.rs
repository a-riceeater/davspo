//! Playback through the system media controls, volume through Spotify's own mixer session.
use super::{audio, pids};
use davspo_core::player::{Command, Playback, Player, PlayerError, Snapshot, Track};
use std::time::{Duration, Instant};
use windows::{
    core::{Error, Interface, Result},
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as SessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    },
    Win32::Media::Audio::ISimpleAudioVolume,
};

const EXECUTABLE: &str = "Spotify.exe";
/// Sessions come and go with output devices, so look them up again this often.
const CACHE: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct Spotify {
    manager: Option<SessionManager>,
    volumes: Vec<ISimpleAudioVolume>,
    volumes_found: Option<Instant>,
}

impl Player for Spotify {
    fn name(&self) -> &'static str {
        "Spotify"
    }

    fn snapshot(&mut self) -> std::result::Result<Option<Snapshot>, PlayerError> {
        if pids(EXECUTABLE).is_empty() {
            self.volumes.clear();
            return Ok(None);
        }
        self.read().map(Some).map_err(failure)
    }

    fn track(&mut self) -> std::result::Result<Option<Track>, PlayerError> {
        let Some(session) = self.session().map_err(failure)? else { return Ok(None) };
        let media = session.TryGetMediaPropertiesAsync().and_then(|operation| operation.join()).map_err(failure)?;
        let track = Track {
            title: media.Title().map_err(failure)?.to_string(),
            artist: media.Artist().map_err(failure)?.to_string(),
        };
        Ok(Some(track).filter(|track| !track.title.is_empty()))
    }

    fn execute(&mut self, command: Command) -> std::result::Result<(), PlayerError> {
        if let Command::SetVolume(volume) = command {
            return self.set_volume(volume).map_err(failure);
        }
        let Some(session) = self.session().map_err(failure)? else { return Ok(()) };
        let accepted = match command {
            Command::Play => session.TryPlayAsync(),
            Command::Pause => session.TryPauseAsync(),
            Command::Next => session.TrySkipNextAsync(),
            Command::Previous => session.TrySkipPreviousAsync(),
            Command::SetVolume(_) => unreachable!(),
        }
        .and_then(|operation| operation.join())
        .map_err(failure)?;
        if accepted { Ok(()) } else { Err(PlayerError::Other(format!("Spotify refused {command:?}"))) }
    }
}

impl Spotify {
    fn session(&mut self) -> Result<Option<Session>> {
        if self.manager.is_none() {
            self.manager = Some(SessionManager::RequestAsync()?.join()?);
        }
        for session in self.manager.as_ref().unwrap().GetSessions()? {
            // "Spotify.exe" from the website, "SpotifyAB.SpotifyMusic_…!Spotify" from the Store.
            if session.SourceAppUserModelId()?.to_string().to_lowercase().contains("spotify") {
                return Ok(Some(session));
            }
        }
        Ok(None)
    }

    fn read(&mut self) -> Result<Snapshot> {
        let volume = self.volume()?;
        let Some(session) = self.session()? else {
            return Ok(Snapshot { playback: Playback::Stopped, volume });
        };
        let playback = match session.GetPlaybackInfo()?.PlaybackStatus()? {
            Status::Playing => Playback::Playing,
            Status::Paused => Playback::Paused,
            _ => Playback::Stopped,
        };
        Ok(Snapshot { playback, volume })
    }

    fn volumes(&mut self) -> Result<&[ISimpleAudioVolume]> {
        if self.volumes.is_empty() || self.volumes_found.is_none_or(|t| t.elapsed() > CACHE) {
            self.volumes = audio::sessions(&pids(EXECUTABLE))?.iter().filter_map(|s| s.cast().ok()).collect();
            self.volumes_found = Some(Instant::now());
        }
        Ok(&self.volumes)
    }

    fn volume(&mut self) -> Result<f32> {
        // SAFETY: a COM call on interfaces we own.
        let loudest = self.volumes()?.iter().filter_map(|v| unsafe { v.GetMasterVolume() }.ok()).reduce(f32::max);
        // Spotify has no session until it first plays, and new sessions start at full volume.
        Ok(loudest.unwrap_or(1.0) * 100.0)
    }

    fn set_volume(&mut self, volume: f32) -> Result<()> {
        let level = (volume / 100.0).clamp(0.0, 1.0);
        for session in self.volumes()? {
            // SAFETY: a COM call on an interface we own. "Master" here means this session only.
            unsafe { session.SetMasterVolume(level, std::ptr::null())? };
        }
        Ok(())
    }
}

fn failure(error: Error) -> PlayerError {
    PlayerError::Other(format!("Windows media controls: {}", error.message()))
}
