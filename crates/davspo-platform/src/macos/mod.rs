mod resolve;
mod spotify;

pub fn monitor() -> impl davspo_core::resolve::ResolveMonitor {
    resolve::AssertionMonitor::default()
}

pub fn spotify() -> impl davspo_core::player::Player {
    spotify::Spotify::default()
}

/// Opts out of App Nap, which would slow our polling because we have no visible window.
/// Does not keep the Mac or its display awake.
pub fn stay_responsive() {
    use objc2_foundation::{ns_string, NSActivityOptions, NSProcessInfo};
    let activity = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
        NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
        ns_string!("Watching DaVinci Resolve playback"),
    );
    std::mem::forget(activity); // for the life of the process
}

/// The process id of a running app, or `None`. Never launches it.
fn running_pid(bundle_id: &str) -> Option<i32> {
    use objc2_app_kit::NSRunningApplication;
    use objc2_foundation::NSString;
    objc2::rc::autoreleasepool(|_| {
        let id = NSString::from_str(bundle_id);
        let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(&id);
        let pid = apps.iter().map(|app| app.processIdentifier()).find(|pid| *pid > 0);
        pid
    })
}
