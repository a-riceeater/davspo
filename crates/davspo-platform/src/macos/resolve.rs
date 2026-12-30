//! Detects playback through the power assertion Resolve holds while its transport runs.
//!
//! Resolve asks macOS to keep the display awake (`NoDisplaySleepAssertion`) from the
//! moment playback starts until it stops. Assertions are public: reading them needs
//! no permission, no script inside Resolve, and works in the Free edition. See
//! docs/DETECTION.md for the measurements.
use core_foundation::{
    base::{CFType, TCFType},
    array::CFArray,
    dictionary::{CFDictionary, CFDictionaryRef},
    number::CFNumber,
    string::CFString,
};
use davspo_core::resolve::{ResolveMonitor, ResolveStatus};
use std::time::{Duration, Instant};

/// The website and Studio builds share the first id; the App Store build uses the second.
const BUNDLE_IDS: [&str; 2] = ["com.blackmagic-design.DaVinciResolve", "com.blackmagic-design.DaVinciResolveLite"];
/// The legacy name Resolve uses today, and Apple's current name for the same thing.
const DISPLAY_AWAKE: [&str; 2] = ["NoDisplaySleepAssertion", "PreventUserIdleDisplaySleep"];

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOPMCopyAssertionsByProcess(assertions: *mut CFDictionaryRef) -> i32;
}

#[derive(Default)]
pub struct AssertionMonitor {
    pid: Option<i32>,
    checked: Option<Instant>,
}

impl ResolveMonitor for AssertionMonitor {
    fn poll(&mut self) -> ResolveStatus {
        if self.checked.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
            self.checked = Some(Instant::now());
            self.pid = BUNDLE_IDS.iter().find_map(|id| super::running_pid(id));
        }
        let Some(pid) = self.pid else { return ResolveStatus::NotRunning };
        match keeps_display_awake(pid) {
            Ok(true) => ResolveStatus::Playing,
            Ok(false) => ResolveStatus::Stopped,
            Err(code) => ResolveStatus::Unavailable(format!("macOS power assertions, error {code:#x}")),
        }
    }
}

fn keeps_display_awake(pid: i32) -> Result<bool, i32> {
    let mut raw: CFDictionaryRef = std::ptr::null();
    // SAFETY: on success the call stores a dictionary that we own.
    let code = unsafe { IOPMCopyAssertionsByProcess(&mut raw) };
    if code != 0 || raw.is_null() {
        return Err(code);
    }
    // SAFETY: documented as pid (CFNumber) -> array of assertion dictionaries.
    let by_process: CFDictionary<CFNumber, CFArray<CFDictionary<CFString, CFType>>> =
        unsafe { TCFType::wrap_under_create_rule(raw) };
    let Some(assertions) = by_process.find(CFNumber::from(pid)) else { return Ok(false) };
    let key = CFString::from_static_string("AssertType");
    let awake = assertions.iter().any(|assertion| {
        assertion
            .find(&key)
            .and_then(|value| value.downcast::<CFString>())
            .is_some_and(|kind| DISPLAY_AWAKE.iter().any(|name| kind == *name))
    });
    Ok(awake)
}
