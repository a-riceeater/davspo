//! What a Resolve playback detector must provide.
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state", content = "detail")]
pub enum ResolveStatus {
    NotRunning,
    Stopped,
    Playing,
    /// Resolve is running but playback cannot be read, with the reason.
    Unavailable(String),
}

pub trait ResolveMonitor {
    /// Called up to 20 times a second, so it must be cheap.
    fn poll(&mut self) -> ResolveStatus;
}
