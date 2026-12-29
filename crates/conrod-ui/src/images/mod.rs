// SPDX-License-Identifier: AGPL-3.0-or-later
// Adapted from greycard crates/greycard-viewport/src/render/reduce.rs and
// crates/greycard-engine/src/thumbpool.rs @0f3e037

//! Image work in flight, and the picture every service hands back.
//!
//! [`PENDING`] is the one number the capture needs: the thumbnail, preview
//! and crop services add to it when a decode is accepted and subtract once
//! the picture has landed on the window or the decode has failed, so a
//! `--snapshot` never grabs the window while a cell is still empty.
//!
//! The decode is the same for all three sizes: read the file once, take the
//! ICC profile out of its APP2 segments, decode at the size asked for,
//! transform to the monitor's profile ([`crate::color`]), then reduce by a
//! whole factor if the picture is past the device's texture limit. The
//! result is a [`Picture`], three bytes a pixel, which each service caches
//! in its own [`lru::Lru`] and turns into a `slint::Image` on the event
//! loop.
//!
//! The thread count is greycard's rule, `(cores / 2).clamp(2, 8)`, with
//! `CONROD_THUMB_THREADS` to override it for a measurement.

// The services are constructed by the views (L31, L33); until they land in
// the same binary nothing here is called.
#![allow(dead_code)]

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView};

use crate::color::monitor::MonitorProfile;
use crate::color::transform::{read_jpeg_icc, transform};

pub mod crops;
pub mod lru;
pub mod mock;
pub mod preview;
pub mod thumbs;
pub mod warm;

// The views and the shell (L31, L33) build these; until they land the
// names are a library the binary does not call.
#[allow(unused_imports)]
pub use crops::{CropEvent, CropService};
#[allow(unused_imports)]
pub use lru::{Key, Lru};
#[allow(unused_imports)]
pub use preview::{PreviewService, PreviewSettings};
#[allow(unused_imports)]
pub use thumbs::{ThumbEvent, ThumbService};

/// Decodes asked for and not yet landed.
pub static PENDING: AtomicUsize = AtomicUsize::new(0);

/// The in-memory budget for each service's decoded pictures, 256 MB of RGB.
pub const BUDGET: usize = 256 << 20;

/// The largest texture the window asks the adapter for (greycard
/// `greycard-gpu/src/lib.rs:193-266`); a picture past it is reduced.
pub const MAX_TEXTURE: u32 = 16384;

/// One count of [`PENDING`], released once, when the picture has landed or
/// the decode has failed. Holding it in the delivered event is what lets
/// the window say "a cell is still empty".
#[derive(Debug)]
pub struct Pending {
    counted: AtomicBool,
}

impl Pending {
    /// Count one decode as in flight.
    pub fn new() -> Pending {
        PENDING.fetch_add(1, Ordering::Relaxed);
        Pending {
            counted: AtomicBool::new(true),
        }
    }

    /// A ticket for work that never counted: a picture served from the
    /// cache, which was counted when it was decoded.
    pub fn none() -> Pending {
        Pending {
            counted: AtomicBool::new(false),
        }
    }

    /// Count the decode as landed. Also runs when the ticket is dropped, so
    /// an event a caller throws away is not counted forever.
    pub fn done(&self) {
        if self.counted.swap(false, Ordering::Relaxed) {
            PENDING.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.done();
    }
}

/// Decodes in flight now.
pub fn pending() -> usize {
    PENDING.load(Ordering::Relaxed)
}

/// The tests that decode share the process-wide counter and the lcms2
/// thread-local caches, so they take turns: cargo runs a test binary's
/// tests at once by default.
#[cfg(test)]
pub(crate) fn test_serial() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// How many thumbnails make on a machine of `cores`: half of them, at least
/// two and at most eight. The rest of the machine keeps its cores.
pub fn threads_for(cores: usize) -> usize {
    (cores / 2).clamp(2, 8)
}

/// [`threads_for`] this machine's cores, or the `CONROD_THUMB_THREADS`
/// override when that is a positive number.
pub fn default_threads() -> usize {
    std::env::var("CONROD_THUMB_THREADS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or_else(|| threads_for(std::thread::available_parallelism().map_or(2, |n| n.get())))
}

/// A decoded picture: `width` × `height` texels, four bytes a pixel (RGBA8
/// with opaque alpha 255) in sRGB (the transform has run) or in the
/// monitor's profile.
pub struct Picture {
    /// Texels a row.
    pub width: u32,
    /// Rows.
    pub height: u32,
    /// Prepared on a decoder thread. Image creation only shares the buffer.
    rgba: slint::SharedPixelBuffer<slint::Rgba8Pixel>,
}

impl Picture {
    /// A picture of 3-byte `rgb`, expanded to opaque 4-byte RGBA8 on the
    /// decoder thread so the renderer never expands on the UI thread.
    pub fn new(width: u32, height: u32, rgb: Vec<u8>) -> Picture {
        debug_assert_eq!(rgb.len(), (width as usize) * (height as usize) * 3);
        let mut rgba = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(width, height);
        conrod_vision::imageops::expand_rgba(&rgb, rgba.make_mut_bytes());
        Picture {
            width,
            height,
            rgba,
        }
    }

    /// The pixels held, in bytes.
    pub fn bytes(&self) -> usize {
        (self.width as usize) * (self.height as usize) * 4
    }

    /// The long edge.
    pub fn long_edge(&self) -> u32 {
        self.width.max(self.height)
    }

    /// The picture as a Slint image. Called on the event loop: `Image` is
    /// not `Send`.
    pub fn to_image(&self) -> slint::Image {
        slint::Image::from_rgba8_premultiplied(self.rgba.clone())
    }
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Picture")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("bytes", &self.bytes())
            .finish()
    }
}

/// The smallest whole factor that brings `width` by `height` within `most`
/// a side: 1 for a picture that fits as it is. The reduced sides are
/// `div_ceil` of the factor, a last texel standing for the pixels left over.
pub fn factor(width: u32, height: u32, most: u32) -> u32 {
    let most = most.max(1);
    let long = width.max(height);
    let mut k = long.div_ceil(most).max(1);
    // `div_ceil` of the long side by `most` already fits it; the loop only
    // guards the rounding.
    while long.div_ceil(k) > most {
        k += 1;
    }
    k
}

/// `width` by `height` reduced by `k` each way.
pub fn reduced_size(width: u32, height: u32, k: u32) -> (u32, u32) {
    let k = k.max(1);
    (width.div_ceil(k).max(1), height.div_ceil(k).max(1))
}

/// RGB bytes of `width` by `height`, reduced by `k` each way: texel i the
/// mean of the box of pixels `[k i, k i + k)` each way, a box the far edge
/// cuts padded with the edge pixel, as the sampler clamps. Every texel
/// stands for a whole box, so a position in the picture divided by `k` is
/// the position in the reduced picture.
pub fn reduce(rgb: &[u8], width: u32, height: u32, k: u32) -> Vec<u8> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let k = k.max(1) as usize;
    if k == 1 {
        return rgb.to_vec();
    }
    let (width, height) = (width as usize, height as usize);
    let (w, h) = (width.div_ceil(k), height.div_ceil(k));
    let mut out = vec![0u8; w * h * 3];
    for ry in 0..h {
        for rx in 0..w {
            let mut acc = [0.0f32; 3];
            for y in (ry * k..(ry + 1) * k).map(|y| y.min(height.saturating_sub(1))) {
                let row = &rgb[y * width * 3..(y + 1) * width * 3];
                for x in (rx * k..(rx + 1) * k).map(|x| x.min(width.saturating_sub(1))) {
                    for (channel, a) in acc.iter_mut().enumerate() {
                        *a += f32::from(row[x * 3 + channel]);
                    }
                }
            }
            let n = (k * k) as f32;
            let at = (ry * w + rx) * 3;
            for (channel, a) in acc.iter().enumerate() {
                out[at + channel] = (a / n).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

/// The size a `width` by `height` picture is scaled to so its long edge is
/// `px`, never up: a picture already inside the box keeps its size.
pub fn fit_size(width: u32, height: u32, px: u32) -> (u32, u32) {
    let long = width.max(height);
    if px == 0 || long <= px {
        return (width, height);
    }
    let scale = px as f64 / long as f64;
    (
        ((width as f64 * scale).round() as u32).max(1),
        ((height as f64 * scale).round() as u32).max(1),
    )
}

/// Read `path` whole: the bytes are decoded once and their ICC profile read
/// from the same copy.
pub fn read(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Decode a JPEG's pixels, and deal with the profile being unusable.
fn decode(bytes: &[u8]) -> Result<DynamicImage, String> {
    image::load_from_memory(bytes).map_err(|e| format!("decoding: {e}"))
}

/// Whether a broken embedded profile has been reported: one line per run,
/// not one per picture.
static PROFILE_WARNED: AtomicBool = AtomicBool::new(false);

/// Decode `bytes` to a [`Picture`]: at most `px` on the long edge
/// (`None` for the file's own size), transformed to `target`, and reduced
/// when past `max_texture`.
pub fn prepare(
    bytes: &[u8],
    px: Option<u32>,
    target: &MonitorProfile,
    max_texture: u32,
) -> Result<Picture, String> {
    let image = decode(bytes)?;
    let (w0, h0) = image.dimensions();
    if w0 == 0 || h0 == 0 {
        return Err("empty image".to_string());
    }
    let image = match px {
        Some(px) => {
            let (width, height) = fit_size(w0, h0, px);
            if (width, height) == (w0, h0) {
                image
            } else {
                image.resize_exact(width, height, FilterType::Triangle)
            }
        }
        None => image,
    };
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return Err("empty image".to_string());
    }
    Ok(finish(
        bytes,
        width,
        height,
        image.into_rgb8().into_raw(),
        target,
        max_texture,
    ))
}

/// [`prepare`] for a stage: at most `px` on the long edge, of a preview with
/// many times the pixels. A JPEG is scaled while it is decoded.
pub fn prepare_fit(
    bytes: &[u8],
    px: u32,
    target: &MonitorProfile,
    max_texture: u32,
) -> Result<Picture, String> {
    match conrod_vision::imageops::Rgb::decode_jpeg_fit(bytes, px as usize) {
        Ok(rgb) if rgb.width > 0 && rgb.height > 0 => Ok(finish(
            bytes,
            rgb.width as u32,
            rgb.height as u32,
            rgb.data,
            target,
            max_texture,
        )),
        _ => prepare(bytes, Some(px), target, max_texture),
    }
}

/// A picture of a photo that is not in the library yet, out of the file itself:
/// upright, at most `px` on the long edge.
pub fn prepare_look(
    path: &Path,
    px: Option<u32>,
    target: &MonitorProfile,
    max_texture: u32,
) -> Result<Picture, String> {
    let look = conrod_io::raw::look(path)?;
    let most = px.unwrap_or(max_texture) as usize;
    let rgb =
        conrod_vision::imageops::Rgb::decode_jpeg_fit(&look.jpeg, most)?.orient(look.orientation);
    if rgb.width == 0 || rgb.height == 0 {
        return Err(format!("{}: empty image", path.display()));
    }
    let (width, height) = (rgb.width as u32, rgb.height as u32);
    Ok(finish(
        &look.jpeg,
        width,
        height,
        rgb.data,
        target,
        max_texture,
    ))
}

/// [`prepare`] for a file, read whole.
pub fn prepare_file(
    path: &Path,
    px: Option<u32>,
    target: &MonitorProfile,
    max_texture: u32,
) -> Result<Picture, String> {
    prepare(&read(path)?, px, target, max_texture)
}

/// The pixels decoded from `bytes`, in the monitor's colours and within its
/// largest texture.
fn finish(
    bytes: &[u8],
    width: u32,
    height: u32,
    mut rgb: Vec<u8>,
    target: &MonitorProfile,
    max_texture: u32,
) -> Picture {
    let icc = read_jpeg_icc(bytes);
    if let Err(error) = transform(&mut rgb, icc.as_deref(), target) {
        // The picture is still shown, as sRGB: a colour shift beats a blank
        // cell, and the file's profile is not worth a second try.
        if !PROFILE_WARNED.swap(true, Ordering::Relaxed) {
            eprintln!("Conrod colour: keeping sRGB, the embedded profile is unusable: {error}");
        }
    }
    if width.max(height) > max_texture.max(1) {
        let k = factor(width, height, max_texture);
        let (reduced_width, reduced_height) = reduced_size(width, height, k);
        let reduced = reduce(&rgb, width, height, k);
        return Picture::new(reduced_width, reduced_height, reduced);
    }
    Picture::new(width, height, rgb)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The factor is the smallest that fits, either side the longer, a
    /// picture at the limit is not reduced, and one a pixel over is halved.
    #[test]
    fn the_factor_is_the_smallest_that_fits() {
        assert_eq!(factor(16384, 16384, 16384), 1);
        assert_eq!(factor(16385, 10, 16384), 2);
        assert_eq!(factor(10, 16385, 16384), 2);
        assert_eq!(factor(18432, 10368, 16384), 2);
        assert_eq!(factor(17000, 400, 16384), 2);
        assert_eq!(factor(400, 17000, 16384), 2);
        assert_eq!(factor(32769, 5, 16384), 3);
        assert_eq!(factor(1, 1, 16384), 1);
        // A tiny limit and odd sides.
        for (w, h, most) in [(257, 3, 256), (513, 511, 256), (7, 1001, 13), (999, 999, 1)] {
            let k = factor(w, h, most);
            let (rw, rh) = reduced_size(w, h, k);
            assert!(rw <= most && rh <= most, "{w}x{h} at {most}: {k}");
            if k > 1 {
                let (pw, ph) = reduced_size(w, h, k - 1);
                assert!(
                    pw > most || ph > most,
                    "{w}x{h} at {most}: {k} not the least"
                );
            }
        }
    }

    /// Each texel is the mean of its box, a box the edge cuts padded with
    /// the edge pixel.
    #[test]
    fn a_texel_is_the_mean_of_its_box() {
        let (w, h) = (5u32, 3u32);
        let grey: Vec<u8> = (0..w * h).map(|i| i as u8 * 10).collect();
        let rgb: Vec<u8> = grey.iter().flat_map(|&v| [v, v, v]).collect();
        let r = reduce(&rgb, w, h, 2);
        assert_eq!(r.len(), 3 * 2 * 3);
        let values: Vec<u8> = r.chunks(3).map(|p| p[0]).collect();
        // (0 + 10 + 50 + 60) / 4; the last column (40 + 40 + 90 + 90) / 4;
        // the last row (100 + 110 + 100 + 110) / 4; and 140 four times.
        assert_eq!(values, vec![30, 50, 65, 105, 125, 140]);
        assert!(r.chunks(3).all(|p| p[0] == p[1] && p[1] == p[2]));

        // Where the padding weighs: a box of 3 with one pixel past the edge
        // counts the edge twice.
        let r = reduce(&[0, 0, 0, 30, 30, 30, 90, 90, 90, 0, 0, 0], 4, 1, 3);
        assert_eq!(r, vec![40, 40, 40, 0, 0, 0]);

        // A factor of one is the picture itself.
        assert_eq!(reduce(&rgb, w, h, 1), rgb);
    }

    #[test]
    fn the_fit_size_never_upscales() {
        assert_eq!(fit_size(6000, 4000, 2048), (2048, 1365));
        assert_eq!(fit_size(4000, 6000, 2048), (1365, 2048));
        assert_eq!(fit_size(320, 213, 384), (320, 213));
        assert_eq!(fit_size(320, 213, 320), (320, 213));
        assert_eq!(fit_size(320, 213, 0), (320, 213));
        // The short side keeps its share, never zero.
        assert_eq!(fit_size(20000, 3, 1000), (1000, 1));
    }

    #[test]
    fn a_ticket_counts_once_however_it_is_released() {
        let before = pending();
        let ticket = Pending::new();
        assert_eq!(pending(), before + 1);
        ticket.done();
        assert_eq!(pending(), before);
        ticket.done();
        assert_eq!(pending(), before, "a second release does nothing");
        drop(Pending::new());
        assert_eq!(pending(), before, "a dropped ticket releases too");
    }

    #[test]
    fn the_thread_count_is_half_the_machine_between_two_and_eight() {
        assert_eq!(threads_for(1), 2);
        assert_eq!(threads_for(4), 2);
        assert_eq!(threads_for(12), 6);
        assert_eq!(threads_for(64), 8);
    }
}
