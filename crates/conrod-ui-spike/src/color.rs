//! Colour management for the spike: the embedded ICC profile of a JPEG,
//! and the transform of its pixels to sRGB with lcms2.
//!
//! The Windows monitor profile is read through WCS (`MonitorFromWindow`
//! → `GetMonitorInfoW` → `WcsGetDefaultColorProfile`), as the port's
//! `color/monitor.rs` will. On Linux the transform's target is sRGB and
//! nothing is read from the display server; the profile read is printed
//! so a Windows run shows what WCS returned.

use std::cell::RefCell;
use std::collections::hash_map::Entry;
use std::collections::HashMap;

use lcms2::{Intent, PixelFormat, Profile, ThreadContext, Transform};

/// The monitor the window is on, and its ICC profile if the platform
/// gave one.
#[derive(Debug, Clone, Default)]
pub struct MonitorProfile {
    /// The device name the profile belongs to, for the metrics line.
    pub device: String,
    /// The profile's bytes, when the platform gave them.
    pub icc: Option<Vec<u8>>,
    /// Why there is no profile, when there is none.
    pub note: Option<String>,
}

impl MonitorProfile {
    /// What the metrics line says.
    pub fn describe(&self) -> String {
        match (&self.icc, &self.note) {
            (Some(icc), _) => format!("{} ({} bytes)", self.device, icc.len()),
            (None, Some(note)) => format!("sRGB passthrough ({note})"),
            (None, None) => "sRGB passthrough".into(),
        }
    }
}

/// The monitor profile of the window whose native handle is `hwnd`.
/// Windows reads WCS; every other platform says sRGB.
#[cfg(windows)]
pub fn monitor_profile(hwnd: Option<isize>) -> MonitorProfile {
    win::profile_of(hwnd)
}

#[cfg(not(windows))]
pub fn monitor_profile(_hwnd: Option<isize>) -> MonitorProfile {
    MonitorProfile {
        device: "sRGB".into(),
        icc: None,
        note: Some("no system colour manager read on this platform".into()),
    }
}

/// The ICC profile embedded in a JPEG's APP2 segments, if any: the
/// `ICC_PROFILE` marker's chunks in sequence order (the file may split a
/// profile over several of them; a 100 kB profile is one or two).
pub fn read_jpeg_icc(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut at = 2;
    let mut chunks: Vec<(u8, Vec<u8>)> = Vec::new();
    while at + 4 <= bytes.len() {
        if bytes[at] != 0xFF {
            // Not a marker: no well-formed header left to read.
            break;
        }
        let mut marker = bytes[at + 1];
        // Fill bytes: any number of 0xFF before the marker code.
        while marker == 0xFF && at + 2 < bytes.len() {
            at += 1;
            marker = bytes[at + 1];
        }
        if marker == 0xD8 || marker == 0xD9 {
            at += 2;
            continue;
        }
        if marker == 0xDA {
            // Start of scan: the metadata is behind us.
            break;
        }
        let len = usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
        if len < 2 || at + 2 + len > bytes.len() {
            break;
        }
        let body = &bytes[at + 4..at + 2 + len];
        if marker == 0xE2 && body.len() > 14 && body.starts_with(b"ICC_PROFILE\0") {
            let seq = body[12];
            let data = body[14..].to_vec();
            chunks.push((seq, data));
        }
        at += 2 + len;
    }
    if chunks.is_empty() {
        return None;
    }
    chunks.sort_by_key(|(seq, _)| *seq);
    let mut out = Vec::new();
    for (_, chunk) in chunks {
        out.extend_from_slice(&chunk);
    }
    Some(out)
}

// The source profiles a thread has made transforms for. A decode thread
// sees a handful of camera profiles, not thousands; past that the map
// starts again.
thread_local! {
    static TRANSFORMS: RefCell<HashMap<u64, Transform<u8, u8, ThreadContext>>> =
        RefCell::new(HashMap::new());
}

/// The key for the sRGB profile: no ICC data.
const SRGB: u64 = 0;

fn hash_bytes(bytes: &[u8]) -> u64 {
    // FNV-1a: enough to key a handful of profiles.
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Transform `rgb` (three bytes a pixel) in place from `icc` (sRGB when
/// there is none) to sRGB. Returns how long the transform itself took.
///
/// The transform is made once per source profile per thread and kept, so
/// the timing is the per-image cost after the first frame with that
/// profile.
pub fn transform_to_srgb(
    rgb: &mut [u8],
    icc: Option<&[u8]>,
) -> Result<std::time::Duration, String> {
    debug_assert_eq!(rgb.len() % 3, 0);
    let key = icc.map_or(SRGB, hash_bytes);
    TRANSFORMS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() > 32 {
            cache.clear();
        }
        if let Entry::Vacant(slot) = cache.entry(key) {
            let made = build_transform(icc).map_err(|e| e.to_string())?;
            slot.insert(made);
        }
        let transform = cache.get(&key).expect("just made");
        let started = std::time::Instant::now();
        transform.transform_in_place(rgb);
        Ok(started.elapsed())
    })
}

fn build_transform(icc: Option<&[u8]>) -> Result<Transform<u8, u8, ThreadContext>, lcms2::Error> {
    let context = ThreadContext::new();
    let source = match icc {
        Some(bytes) => Profile::new_icc_context(&context, bytes)?,
        None => Profile::new_srgb_context(&context),
    };
    let target = Profile::new_srgb_context(&context);
    Transform::new_context(
        &context,
        &source,
        PixelFormat::RGB_8,
        &target,
        PixelFormat::RGB_8,
        Intent::Perceptual,
    )
}

#[cfg(windows)]
mod win {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::UI::ColorSystem::{
        WcsGetDefaultColorProfile, WcsGetDefaultColorProfileSize, COLORPROFILESUBTYPE,
        COLORPROFILETYPE, WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
    };

    use super::MonitorProfile;

    // `CPT_ICC` and `CPST_NONE`: the constants' own values, named here so
    // the code reads as the WCS documentation does.
    const CPT_ICC: COLORPROFILETYPE = COLORPROFILETYPE(0);
    const CPST_NONE: COLORPROFILESUBTYPE = COLORPROFILESUBTYPE(0);

    /// The profile of the monitor `hwnd` is on, nearest monitor when it
    /// straddles two, and the primary when there is no handle.
    pub(super) fn profile_of(hwnd: Option<isize>) -> MonitorProfile {
        let device = match device_of(hwnd) {
            Ok(name) => name,
            Err(note) => {
                return MonitorProfile {
                    device: "sRGB".into(),
                    icc: None,
                    note: Some(note),
                };
            }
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
        let handle =
            windows::Win32::Foundation::HWND(hwnd.unwrap_or_default() as *mut core::ffi::c_void);
        // A null handle is the primary monitor, which is what
        // `MonitorFromWindow` reports for it.
        let monitor = unsafe { MonitorFromWindow(handle, MONITOR_DEFAULTTONEAREST) };
        if monitor.is_invalid() {
            return Err("MonitorFromWindow returned nothing".into());
        }
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: `info` is the size `cbSize` says, and
        // `MONITORINFOEXW` starts with the `MONITORINFO` written.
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

    /// The default ICC profile WCS has for `device`, for the current
    /// user: its size first, then the path it is at, then its bytes.
    fn default_profile(device: &str) -> Result<Vec<u8>, String> {
        let name: Vec<u16> = device.encode_utf16().chain(std::iter::once(0)).collect();
        let name = PCWSTR(name.as_ptr());
        let mut size = 0u32;
        // SAFETY: the device name is a live wide string; a null buffer
        // asks for the length only.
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
        // SAFETY: the buffer holds `size` UTF-16 code units, the length
        // the call above asked for.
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

    /// A JPEG whose APP2 segment carries `icc`, and a second segment
    /// carrying the rest: the reader joins them in sequence order.
    fn jpeg_with_icc(parts: &[&[u8]]) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8];
        for (i, part) in parts.iter().enumerate() {
            let mut body = b"ICC_PROFILE\0".to_vec();
            body.push(i as u8 + 1);
            body.push(parts.len() as u8);
            body.extend_from_slice(part);
            out.extend_from_slice(&[0xFF, 0xE2]);
            out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
            out.extend_from_slice(&body);
        }
        out.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x02]);
        out
    }

    #[test]
    fn icc_chunks_are_joined_in_sequence_order() {
        let bytes = jpeg_with_icc(&[b"first", b"second"]);
        assert_eq!(
            read_jpeg_icc(&bytes).as_deref(),
            Some(b"firstsecond".as_ref())
        );
    }

    #[test]
    fn a_jpeg_without_icc_has_none() {
        let plain = [0xFF, 0xD8, 0xFF, 0xDA, 0x00, 0x02];
        assert_eq!(read_jpeg_icc(&plain), None);
        assert_eq!(read_jpeg_icc(b"not a jpeg"), None);
    }

    #[test]
    fn srgb_to_srgb_leaves_the_pixels_and_takes_a_little_time() {
        let mut pixels = vec![0u8, 0, 0, 128, 128, 128, 255, 255, 255];
        let before = pixels.clone();
        let took = transform_to_srgb(&mut pixels, None).expect("sRGB transforms");
        assert_eq!(pixels, before);
        assert!(took.as_nanos() > 0);
        // The transform is cached: the second call makes none.
        let took = transform_to_srgb(&mut pixels, None).expect("cached");
        assert!(took.as_micros() < 10_000);
    }

    #[test]
    fn a_broken_profile_falls_back_to_an_error_not_a_panic() {
        let mut pixels = vec![0u8; 3];
        assert!(transform_to_srgb(&mut pixels, Some(b"not an icc profile")).is_err());
    }
}
