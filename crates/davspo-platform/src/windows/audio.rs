//! Per-application Core Audio sessions. Never touches the master volume.
use std::collections::HashSet;
use windows::{
    core::{Interface, Result},
    Win32::{
        Media::Audio::{
            eRender, IAudioSessionControl, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
            MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
        },
        System::Com::{CoCreateInstance, CLSCTX_ALL},
    },
};

/// The sessions these processes have on every active output device.
pub fn sessions(pids: &HashSet<u32>) -> Result<Vec<IAudioSessionControl>> {
    let mut found = vec![];
    // SAFETY: plain COM calls on interfaces we own.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let devices = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for i in 0..devices.GetCount()? {
            // A device can vanish while we look; skip it instead of failing.
            let Ok(manager) = devices.Item(i).and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None))
            else { continue };
            let Ok(list) = manager.GetSessionEnumerator() else { continue };
            for j in 0..list.GetCount()? {
                let Ok(session) = list.GetSession(j) else { continue };
                let pid = session.cast::<IAudioSessionControl2>().and_then(|s| s.GetProcessId());
                if pid.is_ok_and(|pid| pids.contains(&pid)) {
                    found.push(session);
                }
            }
        }
    }
    Ok(found)
}
