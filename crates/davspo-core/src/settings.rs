use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Pause,
    Duck,
    Mute,
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub enabled: bool,
    pub action: Action,
    /// Volume while ducked, as a percentage of the volume before ducking.
    pub duck_percent: u8,
    pub resume_delay_ms: u32,
    pub fade_ms: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self { enabled: true, action: Action::Pause, duck_percent: 20, resume_delay_ms: 1000, fade_ms: 300 }
    }
}

impl Settings {
    /// Clamps values that may come from an edited or older settings file.
    pub fn sanitized(mut self) -> Self {
        self.duck_percent = self.duck_percent.min(100);
        self.resume_delay_ms = self.resume_delay_ms.min(30_000);
        self.fade_ms = self.fade_ms.min(5_000);
        self
    }
}
