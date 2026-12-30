//! Reads Resolve's own Play, Play Reverse and Stop buttons through UI Automation.
//!
//! Windows has no unprivileged way to read another app's power requests, which is
//! what the macOS monitor uses. When the buttons cannot be found we fall back to
//! listening for sound from Resolve, which silent passages can fool.
use super::{audio, pids};
use davspo_core::resolve::{ResolveMonitor, ResolveStatus};
use std::time::{Duration, Instant};
use windows::{
    core::{Interface, Result, BSTR},
    Win32::{
        Media::Audio::Endpoints::IAudioMeterInformation,
        System::{
            Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
            Variant::VARIANT,
        },
        UI::Accessibility::{
            CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationElement, IUIAutomationTogglePattern,
            ToggleState_On, TreeScope_Children, TreeScope_Descendants, UIA_NamePropertyId, UIA_ProcessIdPropertyId,
            UIA_TogglePatternId,
        },
    },
};

const EXECUTABLE: &str = "Resolve.exe";
/// Searching the whole window is slow, so never do it more often than this.
const RESCAN: Duration = Duration::from_secs(2);
const SILENCE: Duration = Duration::from_millis(1500);
const AUDIBLE: f32 = 0.0005;

#[derive(Default)]
pub struct TransportMonitor {
    automation: Option<IUIAutomation>,
    pid: Option<u32>,
    process_checked: Option<Instant>,
    buttons: Vec<(Button, IUIAutomationTogglePattern)>,
    scanned: Option<Instant>,
    meters: Vec<IAudioMeterInformation>,
    last_heard: Option<Instant>,
}

#[derive(Clone, Copy, PartialEq)]
enum Button {
    Run,
    Stop,
}

fn due(last: Option<Instant>, every: Duration) -> bool {
    last.is_none_or(|t| t.elapsed() >= every)
}

impl ResolveMonitor for TransportMonitor {
    fn poll(&mut self) -> ResolveStatus {
        if due(self.process_checked, Duration::from_secs(1)) {
            self.process_checked = Some(Instant::now());
            let running = pids(EXECUTABLE);
            if !self.pid.is_some_and(|pid| running.contains(&pid)) {
                *self = Self {
                    automation: self.automation.take(),
                    process_checked: self.process_checked,
                    pid: running.into_iter().next(),
                    ..Default::default()
                };
            }
        }
        let Some(pid) = self.pid else { return ResolveStatus::NotRunning };

        if let Some(playing) = self.read_buttons() {
            return if playing { ResolveStatus::Playing } else { ResolveStatus::Stopped };
        }
        if due(self.scanned, RESCAN) {
            self.scanned = Some(Instant::now());
            self.buttons = self.find_buttons(pid).unwrap_or_default();
            if let Some(playing) = self.read_buttons() {
                return if playing { ResolveStatus::Playing } else { ResolveStatus::Stopped };
            }
            self.meters = audio::sessions(&[pid].into())
                .map(|list| list.iter().filter_map(|s| s.cast().ok()).collect())
                .unwrap_or_default();
        }
        self.listen()
    }
}

impl TransportMonitor {
    /// `None` when the buttons are unknown or have disappeared, for example after a page change.
    fn read_buttons(&mut self) -> Option<bool> {
        let (mut running, mut stopped) = (false, false);
        for (button, toggle) in &self.buttons {
            // SAFETY: a COM call on an interface we own; it fails once the element is gone.
            match unsafe { toggle.CurrentToggleState() } {
                Ok(state) if *button == Button::Run => running |= state == ToggleState_On,
                Ok(state) => stopped |= state == ToggleState_On,
                Err(_) => {
                    self.buttons.clear();
                    return None;
                }
            }
        }
        (!self.buttons.is_empty()).then_some(running && !stopped)
    }

    fn find_buttons(&mut self, pid: u32) -> Result<Vec<(Button, IUIAutomationTogglePattern)>> {
        let mut found = vec![];
        // SAFETY: plain COM calls on interfaces we own.
        unsafe {
            if self.automation.is_none() {
                let automation: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
                if let Ok(limits) = automation.cast::<IUIAutomation2>() {
                    // Never hang because Resolve is busy.
                    let _ = limits.SetConnectionTimeout(500);
                    let _ = limits.SetTransactionTimeout(500);
                }
                self.automation = Some(automation);
            }
            let automation = self.automation.as_ref().unwrap();
            let ours = automation.CreatePropertyCondition(UIA_ProcessIdPropertyId, &VARIANT::from(pid as i32))?;
            let windows = automation.GetRootElement()?.FindAll(TreeScope_Children, &ours)?;
            for i in 0..windows.Length()? {
                let window = windows.GetElement(i)?;
                for (name, button) in [("Play", Button::Run), ("Play Reverse", Button::Run), ("Stop", Button::Stop)] {
                    let named =
                        automation.CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(BSTR::from(name)))?;
                    let matches = window.FindAll(TreeScope_Descendants, &named)?;
                    for j in 0..matches.Length()? {
                        let element: IUIAutomationElement = matches.GetElement(j)?;
                        if let Ok(toggle) = element.GetCurrentPatternAs(UIA_TogglePatternId) {
                            found.push((button, toggle));
                        }
                    }
                }
            }
        }
        // A lone Stop button could never report playback.
        if !found.iter().any(|(b, _)| *b == Button::Run) {
            found.clear();
        }
        Ok(found)
    }

    fn listen(&mut self) -> ResolveStatus {
        if self.meters.is_empty() {
            return ResolveStatus::Unavailable("transport buttons not found".into());
        }
        // SAFETY: a COM call on interfaces we own.
        let peak = self.meters.iter().filter_map(|m| unsafe { m.GetPeakValue() }.ok()).fold(0.0, f32::max);
        if peak > AUDIBLE {
            self.last_heard = Some(Instant::now());
        }
        if self.last_heard.is_some_and(|t| t.elapsed() < SILENCE) {
            ResolveStatus::Playing
        } else {
            ResolveStatus::Stopped
        }
    }
}
