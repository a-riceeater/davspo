//! Platform-independent behaviour. Nothing here touches the OS, and time is
//! always passed in, so every rule can be tested deterministically.
pub mod controller;
pub mod engine;
pub mod player;
pub mod resolve;
pub mod settings;
