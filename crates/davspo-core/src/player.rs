//! What a music player must provide. Add a player by implementing [`Player`].
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Playback {
    Playing,
    Paused,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub title: String,
    pub artist: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub playback: Playback,
    /// The player's own volume, 0 to 100. Never the system volume.
    pub volume: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    Play,
    Pause,
    Next,
    Previous,
    SetVolume(f32),
}

#[derive(Debug, Clone, PartialEq)]
pub enum PlayerError {
    /// The OS refused to let us control the player.
    PermissionDenied,
    Other(String),
}

impl std::fmt::Display for PlayerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PermissionDenied => f.write_str("permission to control the player was denied"),
            Self::Other(message) => f.write_str(message),
        }
    }
}

pub trait Player {
    fn name(&self) -> &'static str;
    /// `Ok(None)` when the player is not running. Must never launch it.
    ///
    /// Runs right before we act on playback, so it should be fast. Setting the
    /// volume it reports must reproduce that volume, or it would drift over time.
    fn snapshot(&mut self) -> Result<Option<Snapshot>, PlayerError>;
    /// The current song, only asked for while our window is open.
    fn track(&mut self) -> Result<Option<Track>, PlayerError>;
    fn execute(&mut self, command: Command) -> Result<(), PlayerError>;
}
