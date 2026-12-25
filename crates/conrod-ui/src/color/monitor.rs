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
//! Windows HDR is asked about too: the monitor's DisplayConfig source is
//! found by the GDI device name `GetMonitorInfoW` gave, and its
//! advanced-colour info says whether Windows drives the display in a wide
//! gamut. When it does, the pictures stay as they are stored: transforming
//! to the monitor's ICC on top of the desktop's own conversion would apply
//! it twice.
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

/// The monitor the window is on, its ICC profile when the platform gave
/// one, and whether Windows drives it in advanced colour (HDR).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MonitorProfile {
    /// The device name the profile belongs to, for the trace line.
    pub device: String,
    /// The profile's bytes, when the platform gave them.
    pub icc: Option<Vec<u8>>,
    /// Why there is no profile, when there is none, or why the one read is
    /// not used.
    pub note: Option<String>,
    /// Windows has advanced colour (HDR) on for this monitor: the desktop
    /// is already wide gamut, so an ICC transform on top would apply the
    /// conversion twice and the pictures are left as they are stored.
    pub hdr: bool,
}

impl MonitorProfile {
    /// The sRGB passthrough: no profile, no transform.
    pub fn srgb() -> Self {
        Self {
            device: "sRGB".into(),
            icc: None,
            note: None,
            hdr: false,
        }
    }

    /// sRGB because this platform has no colour manager read.
    pub fn passthrough(note: impl Into<String>) -> Self {
        Self {
            device: "sRGB".into(),
            icc: None,
            note: Some(note.into()),
            hdr: false,
        }
    }

    /// The profile a monitor read gives: WCS's answer for the device and
    /// DisplayConfig's advanced-colour flag, resolved by [`decide`].
    fn from_read(device: String, icc: Result<Vec<u8>, String>, hdr: bool) -> Self {
        match decide(icc.as_ref().ok().map(Vec::as_slice), hdr) {
            Decision::Transform => Self {
                device,
                icc: icc.ok(),
                note: None,
                hdr: false,
            },
            Decision::Passthrough(reason) => Self {
                device,
                icc: None,
                // The WCS error says what went wrong, when it did; on
                // advanced colour the flag itself is the reason.
                note: Some(match (reason, icc) {
                    (Passthrough::NoProfile, Err(error)) => error,
                    (reason, _) => reason.note().into(),
                }),
                hdr: reason == Passthrough::AdvancedColour,
            },
        }
    }

    /// Whether a transform to this profile would change anything: without
    /// bytes there is nothing but sRGB.
    pub fn is_srgb(&self) -> bool {
        self.icc.is_none()
    }

    /// What the trace line says.
    pub fn describe(&self) -> String {
        if self.hdr {
            return format!(
                "{} passthrough ({})",
                self.device,
                Passthrough::AdvancedColour.note()
            );
        }
        match (&self.icc, &self.note) {
            (Some(icc), _) => format!("{} ({} bytes)", self.device, icc.len()),
            (None, Some(note)) => format!("sRGB passthrough ({note})"),
            (None, None) => "sRGB passthrough".into(),
        }
    }
}

/// What the colour of a monitor asks a decode to do: transform the pixels to
/// a profile, or show the picture as it is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Transform to the profile's bytes.
    Transform,
    /// sRGB passthrough, for the reason the trace line gives.
    Passthrough(Passthrough),
}

/// Why a monitor shows the picture untransformed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Passthrough {
    /// Windows has advanced colour (HDR) on for the monitor.
    AdvancedColour,
    /// WCS has no profile for the monitor.
    NoProfile,
}

impl Passthrough {
    /// The reason as the trace line spells it.
    pub fn note(self) -> &'static str {
        match self {
            Self::AdvancedColour => "advanced colour/HDR on",
            Self::NoProfile => "WCS has no default profile for the monitor",
        }
    }
}

/// What to do with a monitor's colour, from the profile WCS gave (when it
/// gave one) and whether DisplayConfig says Windows drives it in advanced
/// colour (HDR). Advanced colour wins: Windows composites that desktop in a
/// wide gamut itself, so a transform to the monitor's ICC on top of it would
/// apply the conversion twice.
pub fn decide(icc: Option<&[u8]>, hdr: bool) -> Decision {
    if hdr {
        Decision::Passthrough(Passthrough::AdvancedColour)
    } else if icc.is_some() {
        Decision::Transform
    } else {
        Decision::Passthrough(Passthrough::NoProfile)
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
    {
        let state = state.clone();
        crate::window_events::on_window_event(app, move |window, event| {
            use slint::winit_030::winit::event::WindowEvent;
            if matches!(
                event,
                WindowEvent::Moved(_)
                    | WindowEvent::Resized(_)
                    | WindowEvent::ScaleFactorChanged { .. }
            ) {
                state.set(profile_of(window));
            }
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
    use windows::Win32::Devices::Display::{
        DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
        DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
        DISPLAYCONFIG_DEVICE_INFO_TYPE, DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO,
        DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_PATH_SOURCE_INFO,
        DISPLAYCONFIG_SOURCE_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
    };
    use windows::Win32::Foundation::{ERROR_SUCCESS, HWND};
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

    /// Bit 1 of `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO`'s value union, as
    /// the DisplayConfig documentation names it (`advancedColorEnabled`).
    const ADVANCED_COLOR_ENABLED: u32 = 0b10;

    /// The profile of the monitor `hwnd` is on, the nearest monitor when it
    /// straddles two, the primary when there is no handle.
    pub(super) fn profile_of(hwnd: Option<isize>) -> MonitorProfile {
        READS.fetch_add(1, Ordering::Relaxed);
        let device = match device_of(hwnd) {
            Ok(name) => name,
            Err(note) => return MonitorProfile::passthrough(note),
        };
        let hdr = advanced_colour(&device);
        let icc = default_profile(&device);
        MonitorProfile::from_read(device, icc, hdr)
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

    /// Whether Windows drives the display whose GDI device name is `device`
    /// in advanced colour (HDR). A DisplayConfig that cannot be read is an
    /// SDR display, so the WCS read decides.
    fn advanced_colour(device: &str) -> bool {
        advanced_colour_info(device).unwrap_or(false)
    }

    /// The `advancedColorEnabled` bit of the source's advanced-colour info,
    /// `None` when DisplayConfig has no active path for the name.
    fn advanced_colour_info(device: &str) -> Option<bool> {
        let source = source_for(device)?;
        let mut info = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO {
            header: header(
                DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
                std::mem::size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(),
                &source,
            ),
            ..Default::default()
        };
        // SAFETY: `info` is a whole `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO`,
        // the size its header says, and the request type names that struct.
        let status = unsafe { DisplayConfigGetDeviceInfo(&mut info.header) };
        if status != ERROR_SUCCESS.0 as i32 {
            return None;
        }
        // SAFETY: the union's two members are plain `u32` words, so either
        // reading is the same bytes.
        let value = unsafe { info.Anonymous.value };
        Some(value & ADVANCED_COLOR_ENABLED != 0)
    }

    /// The active DisplayConfig source whose GDI device name is `device`.
    fn source_for(device: &str) -> Option<DISPLAYCONFIG_PATH_SOURCE_INFO> {
        let flags = QDC_ONLY_ACTIVE_PATHS;
        let mut paths = 0u32;
        let mut modes = 0u32;
        // SAFETY: both counts are writable locals the call fills.
        let status = unsafe { GetDisplayConfigBufferSizes(flags, &mut paths, &mut modes) };
        if status != ERROR_SUCCESS || paths == 0 {
            return None;
        }
        let mut path_array = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut mode_array = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        // SAFETY: the arrays hold the elements the call above asked for and
        // it writes at most that many; the topology id is optional.
        let status = unsafe {
            QueryDisplayConfig(
                flags,
                &mut paths,
                path_array.as_mut_ptr(),
                &mut modes,
                mode_array.as_mut_ptr(),
                None,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        path_array.truncate(paths as usize);
        path_array
            .into_iter()
            .map(|path| path.sourceInfo)
            .find(|source| gdi_name(source).is_some_and(|name| name == device))
    }

    /// The GDI device name (`\\.\DISPLAY1`) a DisplayConfig source reports,
    /// the name `GetMonitorInfoW` gives for the same monitor.
    fn gdi_name(source: &DISPLAYCONFIG_PATH_SOURCE_INFO) -> Option<String> {
        let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
            header: header(
                DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(),
                source,
            ),
            ..Default::default()
        };
        // SAFETY: `name` is a whole `DISPLAYCONFIG_SOURCE_DEVICE_NAME`, the
        // size its header says, and the request type names that struct.
        let status = unsafe { DisplayConfigGetDeviceInfo(&mut name.header) };
        if status != ERROR_SUCCESS.0 as i32 {
            return None;
        }
        let len = name
            .viewGdiDeviceName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(name.viewGdiDeviceName.len());
        Some(
            OsString::from_wide(&name.viewGdiDeviceName[..len])
                .to_string_lossy()
                .into_owned(),
        )
    }

    /// The device-info header a request of `kind` about `source` carries:
    /// its size is the whole request struct's.
    fn header(
        kind: DISPLAYCONFIG_DEVICE_INFO_TYPE,
        size: usize,
        source: &DISPLAYCONFIG_PATH_SOURCE_INFO,
    ) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
        DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: kind,
            size: size as u32,
            adapterId: source.adapterId,
            id: source.id,
        }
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
            hdr: false,
        };
        assert!(!profiled.is_srgb());
        assert!(!profiled.hdr);
        assert_eq!(profiled.describe(), r"\\.\DISPLAY1 (420 bytes)");
    }

    /// No profile and no advanced colour: the plan's sRGB passthrough
    /// fallback for a monitor WCS has nothing for.
    #[test]
    fn a_monitor_without_a_profile_is_the_srgb_passthrough() {
        assert_eq!(
            decide(None, false),
            Decision::Passthrough(Passthrough::NoProfile)
        );
    }

    /// HDR on: the desktop is wide gamut already, so no transform even when
    /// WCS has a profile for the monitor.
    #[test]
    fn advanced_colour_skips_the_transform() {
        assert_eq!(
            decide(None, true),
            Decision::Passthrough(Passthrough::AdvancedColour)
        );
        let icc = vec![7u8; 420];
        assert_eq!(
            decide(Some(&icc), true),
            Decision::Passthrough(Passthrough::AdvancedColour)
        );
    }

    /// A profile on an SDR display is the one case that transforms.
    #[test]
    fn a_profile_on_an_sdr_display_transforms() {
        assert_eq!(decide(Some(&[1, 2, 3]), false), Decision::Transform);
    }

    /// A read of an HDR monitor reports the flag, keeps the profile out of
    /// the pipeline, and says why on one line.
    #[test]
    fn an_advanced_colour_read_is_passthrough_with_the_flag() {
        let hdr = MonitorProfile::from_read(r"\\.\DISPLAY1".into(), Ok(vec![0; 420]), true);
        assert!(hdr.hdr);
        assert!(hdr.icc.is_none(), "the profile is not used");
        assert_eq!(hdr.note.as_deref(), Some("advanced colour/HDR on"));
        assert_eq!(
            hdr.describe(),
            r"\\.\DISPLAY1 passthrough (advanced colour/HDR on)"
        );

        let sdr = MonitorProfile::from_read(r"\\.\DISPLAY1".into(), Ok(vec![0; 420]), false);
        assert!(!sdr.hdr);
        assert_eq!(sdr.describe(), r"\\.\DISPLAY1 (420 bytes)");

        let none =
            MonitorProfile::from_read(r"\\.\DISPLAY1".into(), Err("no path to it".into()), false);
        assert!(none.is_srgb());
        assert_eq!(
            none.note.as_deref(),
            Some("no path to it"),
            "the WCS error survives"
        );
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
