//! The monitor the window is on, and the ICC profile the system's colour
//! manager has for it.
//!
//! Windows reads the profile through WCS: `MonitorFromWindow` names the
//! monitor the window is on, `GetMonitorInfoW` names the device, and
//! `WcsGetDefaultColorProfile` gives that device's default profile for the
//! current user. The read is repeated when the window moves, is resized or
//! changes scale factor (a different monitor, a different mode), and on a
//! slow timer as well, because Windows has no event for "the user picked
//! another profile for this monitor". Every other platform is sRGB
//! passthrough: the pictures are shown as they are stored, untransformed.
//!
//! The colour of the transform is the profile's bytes here; turning them
//! into a transform is [`crate::color::transform`]'s.

use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use std::time::Duration;

use slint::winit_030::WinitWindowAccessor;
use slint::ComponentHandle;

use super::ColorState;

/// How often the profile is looked up again behind the window events: a
/// display change or a new default profile has no event of its own on
/// Windows.
const POLL: Duration = Duration::from_secs(5);

/// The monitor the window is on, and its ICC profile when the platform
/// gave one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MonitorProfile {
    /// The device name the profile belongs to, for the trace line.
    pub device: String,
    /// The profile's bytes, when the platform gave them.
    pub icc: Option<Vec<u8>>,
    /// Why there is no profile, when there is none.
    pub note: Option<String>,
}

impl MonitorProfile {
    /// The sRGB passthrough: no profile, no transform.
    pub fn srgb() -> Self {
        Self {
            device: "sRGB".into(),
            icc: None,
            note: None,
        }
    }

    /// sRGB because this platform has no colour manager read.
    pub fn passthrough(note: impl Into<String>) -> Self {
        Self {
            device: "sRGB".into(),
            icc: None,
            note: Some(note.into()),
        }
    }

    /// Whether a transform to this profile would change anything: without
    /// bytes there is nothing but sRGB.
    pub fn is_srgb(&self) -> bool {
        self.icc.is_none()
    }

    /// What the trace line says.
    pub fn describe(&self) -> String {
        match (&self.icc, &self.note) {
            (Some(icc), _) => format!("{} ({} bytes)", self.device, icc.len()),
            (None, Some(note)) => format!("sRGB passthrough ({note})"),
            (None, None) => "sRGB passthrough".into(),
        }
    }
}

/// The profile of the monitor the window whose native handle is `hwnd` is
/// on: WCS on Windows, sRGB everywhere else. `None` is the primary monitor.
#[cfg(windows)]
pub fn profile_for(hwnd: Option<isize>) -> MonitorProfile {
    win::profile_of(hwnd)
}

/// Every platform but Windows shows sRGB: the display server is not asked.
#[cfg(not(windows))]
pub fn profile_for(_hwnd: Option<isize>) -> MonitorProfile {
    MonitorProfile::passthrough("no system colour manager read on this platform")
}

/// A counter of the profiles read: the WCS read sits behind it, and the
/// tests can see that a move re-read rather than reuse.
pub static READS: AtomicU64 = AtomicU64::new(0);

/// The watch that keeps [`ColorState`] on the monitor's profile: the
/// current read, and on Windows the window events and timer that repeat it.
/// Dropping the watch stops the repeating.
pub struct MonitorWatch {
    /// The colour the decoders read; shared with them.
    pub state: Arc<ColorState>,
    timer: Option<slint::Timer>,
}

impl MonitorWatch {
    /// Read the profile now, and keep reading it while the window moves.
    pub fn install(app: &crate::App) -> MonitorWatch {
        let state = Arc::new(ColorState::new(profile_of(app.window())));
        let timer = watch_window(app, state.clone());
        MonitorWatch { state, timer }
    }
}

/// The profile of the monitor the Slint window is on.
fn profile_of(window: &slint::Window) -> MonitorProfile {
    let hwnd = window.with_winit_window(hwnd_of).flatten();
    profile_for(hwnd)
}

/// Re-read the profile on a move, a resize or a scale change, and on a slow
/// timer, and swap it into `state` when it differs. `None` where the
/// platform reads no profile, so nothing is watched.
#[cfg(windows)]
fn watch_window(app: &crate::App, state: Arc<ColorState>) -> Option<slint::Timer> {
    use slint::winit_030::WinitWindowAccessor;

    {
        let state = state.clone();
        app.window().on_winit_window_event(move |window, event| {
            use slint::winit_030::winit::event::WindowEvent;
            if matches!(
                event,
                WindowEvent::Moved(_)
                    | WindowEvent::Resized(_)
                    | WindowEvent::ScaleFactorChanged { .. }
            ) {
                state.set(profile_of(window));
            }
            slint::winit_030::EventResult::Propagate
        });
    }
    let timer = slint::Timer::default();
    {
        let weak = app.as_weak();
        timer.start(slint::TimerMode::Repeated, POLL, move || {
            let Some(app) = weak.upgrade() else {
                return;
            };
            state.set(profile_of(app.window()));
        });
    }
    Some(timer)
}

/// No platform colour manager to re-read: the state stays sRGB.
#[cfg(not(windows))]
fn watch_window(_app: &crate::App, _state: Arc<ColorState>) -> Option<slint::Timer> {
    None
}

/// The native handle of the winit window, when the platform has one.
#[cfg(windows)]
fn hwnd_of(window: &slint::winit_030::winit::window::Window) -> Option<isize> {
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

/// No platform handle is asked for off Windows.
#[cfg(not(windows))]
fn hwnd_of(_window: &slint::winit_030::winit::window::Window) -> Option<isize> {
    None
}

/// The trace line once per profile change: which monitor, which profile.
pub fn trace(state: &ColorState) {
    eprintln!("Conrod colour: {}", state.current().describe());
}

#[cfg(windows)]
mod win {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::sync::atomic::Ordering;

    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::UI::ColorSystem::{
        WcsGetDefaultColorProfile, WcsGetDefaultColorProfileSize, COLORPROFILESUBTYPE,
        COLORPROFILETYPE, WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
    };

    use super::{MonitorProfile, READS};

    // `CPT_ICC` and `CPST_NONE` as the WCS documentation names them; the
    // crate carries them as a newtype over the raw value.
    const CPT_ICC: COLORPROFILETYPE = COLORPROFILETYPE(0);
    const CPST_NONE: COLORPROFILESUBTYPE = COLORPROFILESUBTYPE(0);

    /// The profile of the monitor `hwnd` is on, the nearest monitor when it
    /// straddles two, the primary when there is no handle.
    pub(super) fn profile_of(hwnd: Option<isize>) -> MonitorProfile {
        READS.fetch_add(1, Ordering::Relaxed);
        let device = match device_of(hwnd) {
            Ok(name) => name,
            Err(note) => return MonitorProfile::passthrough(note),
        };
        match default_profile(&device) {
            Ok(icc) => MonitorProfile {
                device,
                icc: Some(icc),
                note: None,
            },
            Err(note) => MonitorProfile {
                device,
                icc: None,
                note: Some(note),
            },
        }
    }

    fn device_of(hwnd: Option<isize>) -> Result<String, String> {
        let handle = HWND(hwnd.unwrap_or_default() as *mut core::ffi::c_void);
        // A null handle asks for the primary monitor, which is what
        // `MonitorFromWindow` reports for it.
        let monitor = unsafe { MonitorFromWindow(handle, MONITOR_DEFAULTTONEAREST) };
        if monitor.is_invalid() {
            return Err("MonitorFromWindow returned nothing".into());
        }
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: `info` is the size `cbSize` says, and `MONITORINFOEXW`
        // begins with the `MONITORINFO` the call writes.
        if !unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) }.as_bool() {
            return Err("GetMonitorInfoW failed".into());
        }
        let len = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        Ok(OsString::from_wide(&info.szDevice[..len])
            .to_string_lossy()
            .into_owned())
    }

    /// The default ICC profile WCS has for `device`, for the current user:
    /// its size first, then the path WCS keeps it at, then its bytes.
    fn default_profile(device: &str) -> Result<Vec<u8>, String> {
        let name: Vec<u16> = device.encode_utf16().chain(std::iter::once(0)).collect();
        let name = PCWSTR(name.as_ptr());
        let mut size = 0u32;
        // SAFETY: the device name is a live wide string; a null buffer asks
        // for the length only.
        if !unsafe {
            WcsGetDefaultColorProfileSize(
                WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
                name,
                CPT_ICC,
                CPST_NONE,
                0,
                &mut size,
            )
        }
        .as_bool()
            || size == 0
        {
            return Err("WCS has no default profile for the monitor".into());
        }
        let mut buffer = vec![0u16; size as usize];
        // SAFETY: the buffer holds the `size` UTF-16 code units the call
        // above asked for, and the call writes at most that many.
        let ok = unsafe {
            WcsGetDefaultColorProfile(
                WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
                name,
                CPT_ICC,
                CPST_NONE,
                0,
                size,
                PWSTR(buffer.as_mut_ptr()),
            )
        };
        if !ok.as_bool() {
            return Err("WcsGetDefaultColorProfile failed".into());
        }
        let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        let path = OsString::from_wide(&buffer[..len])
            .to_string_lossy()
            .into_owned();
        std::fs::read(&path).map_err(|e| format!("reading {path}: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srgb_is_the_passthrough_the_decoders_skip() {
        let srgb = MonitorProfile::srgb();
        assert!(srgb.is_srgb());
        assert_eq!(srgb.describe(), "sRGB passthrough");
        let linux = MonitorProfile::passthrough("no system colour manager read on this platform");
        assert!(linux.is_srgb());
        assert_eq!(
            linux.describe(),
            "sRGB passthrough (no system colour manager read on this platform)"
        );
        let profiled = MonitorProfile {
            device: r"\\.\DISPLAY1".into(),
            icc: Some(vec![0; 420]),
            note: None,
        };
        assert!(!profiled.is_srgb());
        assert_eq!(profiled.describe(), r"\\.\DISPLAY1 (420 bytes)");
    }

    /// Every platform but Windows answers sRGB, so a Linux run never
    /// transforms: the test holds the passthrough the plan asks for.
    #[cfg(not(windows))]
    #[test]
    fn every_platform_but_windows_is_srgb() {
        let profile = profile_for(None);
        assert!(profile.is_srgb());
        assert!(profile.note.is_some());
    }
}
