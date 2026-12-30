//! OS integrations. Each platform exports `monitor()` and `spotify()`.
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{monitor, spotify, stay_responsive};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use crate::windows::{monitor, spotify, stay_responsive};
