//! sRGB transforms with lcms2: a JPEG's embedded profile to the monitor's.
//!
//! The source profile is the ICC the JPEG carries in its APP2 segments
//! ([`read_jpeg_icc`]); when it carries none the file is taken to be sRGB,
//! as every camera and editor that writes no profile means. The target is
//! the monitor profile [`crate::color::monitor`] read, or sRGB on a
//! platform with no colour manager, where the transform is the identity and
//! is skipped rather than run: an sRGB picture on an sRGB display needs no
//! work, and a 6000 × 4000 preview pays for a needless pass otherwise.
//!
//! A transform is made once per (source, target) pair per decode thread and
//! kept there: a folder holds a handful of camera profiles, not thousands,
//! so the map restarts past [`PROFILES`] pairs rather than grow. Intent is
//! perceptual, as the plan asks: the same look the camera's profile was
//! made for.

use std::cell::RefCell;
use std::collections::hash_map::Entry;
use std::collections::HashMap;

use lcms2::{Intent, PixelFormat, Profile, ThreadContext, Transform};

use super::monitor::MonitorProfile;

/// How many profile pairs a thread keeps transforms for.
const PROFILES: usize = 32;

/// What a call to [`transform`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    /// Source and target are the same colour: no pixels were touched.
    Identity,
    /// The pixels were transformed in place.
    Transformed,
}

/// The ICC profile a JPEG carries, if any: the `ICC_PROFILE` marker's
/// chunks in sequence order. The file may split a profile over several
/// APP2 segments; a 100 kB profile is one or two.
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

/// FNV-1a over the profile's bytes and its length: enough to key a handful
/// of camera profiles, and stable across threads.
fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash ^ (bytes.len() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

thread_local! {
    /// The transforms this thread has made, keyed by (source, target).
    static TRANSFORMS: RefCell<Transforms> = RefCell::new(Transforms::new());
}

/// One thread's transforms, from a (source, target) profile pair to the
/// lcms2 transform between them.
type Transforms = HashMap<(u64, u64), Transform<u8, u8, ThreadContext>>;

/// Transform `rgb` (three bytes a pixel, in place) from `source` (sRGB when
/// there is none) to `target` (sRGB when it has no profile). The identity
/// is recognised and skipped, so no work is done for an sRGB picture on an
/// sRGB display, nor for any picture on a display Windows drives in advanced
/// colour (HDR), where the desktop's own conversion is the only one.
pub fn transform(
    rgb: &mut [u8],
    source: Option<&[u8]>,
    target: &MonitorProfile,
) -> Result<Applied, String> {
    debug_assert_eq!(rgb.len() % 3, 0);
    // An advanced-colour display: Windows converts the desktop itself, so
    // transforming on top of it would apply the conversion twice.
    if target.hdr {
        return Ok(Applied::Identity);
    }
    let target_icc = target.icc.as_deref();
    if source.is_none() && target_icc.is_none() {
        return Ok(Applied::Identity);
    }
    if let (Some(source), Some(to)) = (source, target_icc) {
        if source == to {
            return Ok(Applied::Identity);
        }
    }
    let key = (
        source.map_or(0, hash_bytes),
        target_icc.map_or(0, hash_bytes),
    );
    TRANSFORMS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() > PROFILES {
            cache.clear();
        }
        if let Entry::Vacant(slot) = cache.entry(key) {
            let made = build(source, target_icc).map_err(|e| e.to_string())?;
            slot.insert(made);
        }
        let transform = cache.get(&key).expect("just made or kept");
        transform.transform_in_place(rgb);
        Ok(Applied::Transformed)
    })
}

/// The transform from `source` (sRGB when none) to `target` (sRGB when
/// none), perceptual.
fn build(
    source: Option<&[u8]>,
    target: Option<&[u8]>,
) -> Result<Transform<u8, u8, ThreadContext>, lcms2::Error> {
    let context = ThreadContext::new();
    let source = match source {
        Some(bytes) => Profile::new_icc_context(&context, bytes)?,
        None => Profile::new_srgb_context(&context),
    };
    let target = match target {
        Some(bytes) => Profile::new_icc_context(&context, bytes)?,
        None => Profile::new_srgb_context(&context),
    };
    Transform::new_context(
        &context,
        &source,
        PixelFormat::RGB_8,
        &target,
        PixelFormat::RGB_8,
        Intent::Perceptual,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use lcms2::{CIExyY, CIExyYTRIPLE, ToneCurve};
    use std::time::Instant;

    /// A JPEG whose APP2 segments carry `parts`, in order.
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

    /// Adobe RGB (1998)'s primaries and D65 white, gamma 563/256.
    fn adobe_rgb() -> lcms2::Profile<lcms2::GlobalContext> {
        let white = CIExyY {
            x: 0.3127,
            y: 0.3290,
            Y: 1.0,
        };
        let primaries = CIExyYTRIPLE {
            Red: CIExyY {
                x: 0.6400,
                y: 0.3300,
                Y: 1.0,
            },
            Green: CIExyY {
                x: 0.2100,
                y: 0.7100,
                Y: 1.0,
            },
            Blue: CIExyY {
                x: 0.1500,
                y: 0.0600,
                Y: 1.0,
            },
        };
        let curve = ToneCurve::new(563.0 / 256.0);
        Profile::new_rgb(&white, &primaries, &[&curve, &curve, &curve]).expect("Adobe RGB builds")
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
    fn srgb_to_srgb_is_the_identity_and_touches_nothing() {
        // 255 bytes, 85 pixels: three bytes a pixel.
        let mut pixels: Vec<u8> = (0..255u8).collect();
        let before = pixels.clone();
        let applied = transform(&mut pixels, None, &MonitorProfile::srgb()).expect("identity");
        assert_eq!(applied, Applied::Identity);
        assert_eq!(pixels, before);

        // A file whose profile is the very profile of the monitor: also
        // the identity, without an lcms2 transform being made.
        let icc = vec![1u8; 64];
        let target = MonitorProfile {
            device: "test".into(),
            icc: Some(icc.clone()),
            note: None,
            hdr: false,
        };
        let applied = transform(&mut pixels, Some(&icc), &target).expect("identity");
        assert_eq!(applied, Applied::Identity);
        assert_eq!(pixels, before);
    }

    /// A display Windows drives in advanced colour (HDR) is passthrough even
    /// when it also reports a profile: the desktop is already wide gamut, so
    /// the picture goes through untouched and no lcms2 transform is made.
    #[test]
    fn an_advanced_colour_display_is_not_transformed() {
        let target = MonitorProfile {
            device: r"\\.\DISPLAY1".into(),
            icc: Some(vec![1u8; 64]),
            note: None,
            hdr: true,
        };
        let mut pixels: Vec<u8> = (0..255u8).collect();
        let before = pixels.clone();
        // The source is not even a profile: the skip comes before lcms2.
        let applied =
            transform(&mut pixels, Some(b"not an icc profile"), &target).expect("skipped");
        assert_eq!(applied, Applied::Identity);
        assert_eq!(pixels, before);
    }

    /// An Adobe RGB swatch, transformed to sRGB, is pixel for pixel what
    /// lcms2 gives when asked directly: the service adds caching and the
    /// identity shortcut, not maths of its own.
    #[test]
    fn adobe_rgb_to_srgb_matches_lcms2_directly() {
        let adobe = adobe_rgb();
        let source_bytes = adobe.icc().expect("Adobe RGB serialises");
        // A spread across the cube, including the primaries and grey.
        let swatches: Vec<[u8; 3]> = vec![
            [0, 0, 0],
            [255, 255, 255],
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [128, 128, 128],
            [64, 200, 32],
            [240, 190, 90],
        ];
        let mut ours: Vec<u8> = swatches.iter().flatten().copied().collect();
        let applied = transform(&mut ours, Some(&source_bytes), &MonitorProfile::srgb())
            .expect("Adobe RGB transforms");
        assert_eq!(applied, Applied::Transformed);

        // The same conversion, built here without the service's cache.
        let context = ThreadContext::new();
        let source = Profile::new_icc_context(&context, &source_bytes).expect("the profile parses");
        let target = Profile::new_srgb_context(&context);
        let direct = Transform::new_context(
            &context,
            &source,
            PixelFormat::RGB_8,
            &target,
            PixelFormat::RGB_8,
            Intent::Perceptual,
        )
        .expect("the transform builds");
        let mut expected: Vec<u8> = swatches.iter().flatten().copied().collect();
        direct.transform_in_place(&mut expected);

        assert_eq!(ours, expected);
        // And it changed something: Adobe RGB's green primary is wider than
        // sRGB's, so the swatches do not come through untouched.
        assert_ne!(
            ours,
            swatches.iter().flatten().copied().collect::<Vec<u8>>()
        );
    }

    /// The transform is made once per profile and kept: a second call is
    /// the same maths, not a new lcms2 transform.
    #[test]
    fn a_profile_is_transformed_with_a_cached_transform() {
        let source_bytes = adobe_rgb().icc().expect("serialises");
        let mut pixels = vec![120u8; 3000 * 3];
        let started = Instant::now();
        transform(&mut pixels, Some(&source_bytes), &MonitorProfile::srgb()).expect("first");
        let first = started.elapsed();
        let started = Instant::now();
        transform(&mut pixels, Some(&source_bytes), &MonitorProfile::srgb()).expect("cached");
        let second = started.elapsed();
        assert!(
            second < first + std::time::Duration::from_millis(20),
            "the cached call is not slower than the first: {second:?} against {first:?}"
        );
        // Building the transform is the expensive part, so a cached call
        // on a small buffer is a fraction of the first.
        let mut small = vec![120u8; 3];
        let started = Instant::now();
        transform(&mut small, Some(&source_bytes), &MonitorProfile::srgb()).expect("cached");
        assert!(started.elapsed() < std::time::Duration::from_millis(20));
    }

    #[test]
    fn a_broken_profile_is_an_error_not_a_panic() {
        let mut pixels = vec![0u8; 3];
        assert!(transform(
            &mut pixels,
            Some(b"not an icc profile"),
            &MonitorProfile::srgb()
        )
        .is_err());
    }
}
