//! Letterbox (detector), box crop with 10% pad (reader), and the reader
//! canvas. All sizes use Python's round-half-to-even; the crop region uses
//! floor (parity traps 4-7 in the spec, section 10).

use super::imgops::{resize_linear, rotate_ccw, round_half_even, warp_axis};
use crate::imageops::{Filter, Rgb};

pub(super) const DET_SIZE: usize = 960;
pub(super) const DET_PAD: u8 = 114;
pub(super) const READER_H: usize = 32;
pub(super) const READER_W: usize = 128;
pub(super) const READER_GRAY: u8 = 127;

pub(super) struct Letterboxed {
    /// CHW float32 in [0, 1].
    pub tensor: Vec<f32>,
    pub r: f64,
    pub dw: usize,
    pub dh: usize,
}

/// 960x960 letterbox: resize (OpenCV bilinear, no anti-aliasing) to fit,
/// paste centred with floor offsets on a 114 canvas.
pub(super) fn letterbox_960(img: &Rgb) -> Letterboxed {
    let (w, h) = (img.width, img.height);
    if w == 0 || h == 0 {
        return Letterboxed {
            tensor: vec![f32::from(DET_PAD) / 255.0; DET_SIZE * DET_SIZE * 3],
            r: 1.0,
            dw: 0,
            dh: 0,
        };
    }
    let r = (DET_SIZE as f64 / h as f64).min(DET_SIZE as f64 / w as f64);
    let nw = round_half_even(w as f64 * r) as usize;
    let nh = round_half_even(h as f64 * r) as usize;
    debug_assert!(nw >= 1 && nh >= 1 && nw <= DET_SIZE && nh <= DET_SIZE);
    let resized = resize_linear(img, nw, nh);
    let dw = (DET_SIZE - nw) / 2;
    let dh = (DET_SIZE - nh) / 2;
    let plane = DET_SIZE * DET_SIZE;
    let mut tensor = vec![f32::from(DET_PAD) / 255.0; plane * 3];
    for y in 0..nh {
        for x in 0..nw {
            let s = (y * nw + x) * 3;
            let d = (y + dh) * DET_SIZE + (x + dw);
            for c in 0..3 {
                tensor[c * plane + d] = f32::from(resized.data[s + c]) / 255.0;
            }
        }
    }
    Letterboxed { tensor, r, dw, dh }
}

/// Pad a detector box by 10% of its *longer* side on every side, resample
/// the padded rectangle, and rotate 90° CCW when `h >= 1.5 * w`.
/// `None` when the integer source region is empty (its bid is still spent).
pub(super) fn crop_box(img: &Rgb, bbox: [f64; 4]) -> Option<Rgb> {
    let [x0, y0, x1, y1] = bbox;
    let side = (x1 - x0).max(y1 - y0);
    let d = 0.10 * side;
    let (qx0, qy0, qx1, qy1) = (x0 - d, y0 - d, x1 + d, y1 + d);
    let left = (qx0.floor() as i64).max(0);
    let top = (qy0.floor() as i64).max(0);
    let right = (qx1.floor() as i64).min(img.width as i64);
    let bottom = (qy1.floor() as i64).min(img.height as i64);
    if right <= left || bottom <= top {
        return None;
    }
    let (qw, qh) = (qx1 - qx0, qy1 - qy0);
    let cw = round_half_even(qw) as i64;
    let ch = round_half_even(qh) as i64;
    if cw <= 0 || ch <= 0 {
        return None;
    }
    let region = img.crop(left as usize, top as usize, right as usize, bottom as usize);
    let out = warp_axis(
        &region,
        cw as f64 / qw,
        ch as f64 / qh,
        qx0 - left as f64,
        qy0 - top as f64,
        cw as usize,
        ch as usize,
    );
    if out.height as f64 >= out.width as f64 * 1.5 {
        Some(rotate_ccw(&out))
    } else {
        Some(out)
    }
}

/// Reader content width for a stretch: PIL-round semantics, clamped [8, 128].
pub(super) fn reader_width(crop_w: usize, crop_h: usize, stretch: f64) -> usize {
    let raw = crop_w as f64 * READER_H as f64 / crop_h.max(1) as f64 * stretch;
    (round_half_even(raw) as i64).clamp(8, READER_W as i64) as usize
}

/// Reader input: resize to `(nw, 32)` with PIL BILINEAR (anti-aliased), paste
/// left-aligned on a 127 canvas, normalise to [-1, 1]. Layout CHW float32.
pub(super) fn reader_preprocess(crop: &Rgb, stretch: f64) -> Vec<f32> {
    let nw = reader_width(crop.width, crop.height, stretch);
    let resized = crop.resize(nw, READER_H, Filter::Bilinear);
    let gray = (f32::from(READER_GRAY) / 255.0 - 0.5) / 0.5;
    let plane = READER_W * READER_H;
    let mut tensor = vec![gray; plane * 3];
    for y in 0..READER_H {
        for x in 0..nw {
            let s = (y * resized.width + x) * 3;
            let d = y * READER_W + x;
            for c in 0..3 {
                tensor[c * plane + d] = (f32::from(resized.data[s + c]) / 255.0 - 0.5) / 0.5;
            }
        }
    }
    tensor
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern() -> Rgb {
        Rgb::new(20, 16, (0..20 * 16 * 3).map(|i| (i % 251) as u8).collect())
    }

    #[test]
    fn letterbox_size_rounds_half_to_even_and_offsets_floor() {
        // 1920x961: r = 0.5, nh = round(480.5) = 480 (even), dh = 240.
        let img = Rgb::new(1920, 961, vec![200; 1920 * 961 * 3]);
        let lb = letterbox_960(&img);
        assert_eq!(lb.r, 0.5);
        assert_eq!((lb.dw, lb.dh), (0, 240));
        let at = |x: usize, y: usize| lb.tensor[y * DET_SIZE + x];
        assert!((at(0, 239) - 114.0 / 255.0).abs() < 1e-7, "pad row above");
        assert!(
            (at(0, 240) - 200.0 / 255.0).abs() < 1e-7,
            "first content row"
        );
        assert!(
            (at(959, 719) - 200.0 / 255.0).abs() < 1e-7,
            "last content row"
        );
        assert!((at(0, 720) - 114.0 / 255.0).abs() < 1e-7, "pad row below");
    }

    #[test]
    fn crop_box_matches_reference() {
        let img = pattern();
        let out = crop_box(&img, [5.2, 3.7, 8.2, 6.1]).expect("crop");
        assert_eq!((out.width, out.height), (4, 3));
        assert_eq!(
            out.data,
            vec![
                117, 118, 119, 120, 121, 122, 122, 123, 124, 123, 124, 125, 28, 29, 30, 31, 32, 33,
                33, 34, 35, 34, 35, 36, 64, 65, 66, 66, 67, 68, 69, 70, 71, 70, 71, 72,
            ]
        );
    }

    #[test]
    fn crop_box_rotates_tall_crops_ccw() {
        let img = pattern();
        // Pre-rotation crop is 3 wide x 7 tall; ch >= 1.5*cw rotates it.
        let out = crop_box(&img, [8.0, 2.0, 9.0, 8.0]).expect("crop");
        assert_eq!((out.width, out.height), (7, 2));
        assert_eq!(
            out.data,
            vec![
                108, 109, 110, 170, 171, 172, 114, 115, 116, 43, 44, 45, 103, 104, 105, 165, 166,
                167, 193, 194, 195, 107, 108, 109, 168, 169, 170, 113, 114, 115, 41, 42, 43, 101,
                102, 103, 163, 164, 165, 191, 192, 193,
            ]
        );
    }

    #[test]
    fn crop_box_outside_image_is_none() {
        assert!(crop_box(&pattern(), [100.0, 100.0, 110.0, 110.0]).is_none());
    }

    #[test]
    fn reader_width_rounds_half_to_even_and_clamps() {
        assert_eq!(reader_width(21, 64, 1.0), 10, "10.5 -> 10");
        assert_eq!(reader_width(23, 64, 1.0), 12, "11.5 -> 12");
        assert_eq!(reader_width(1, 1000, 1.0), 8, "clamped low");
        assert_eq!(reader_width(1000, 10, 2.4), 128, "clamped high");
    }

    #[test]
    fn reader_canvas_is_left_aligned_on_127() {
        let crop = Rgb::new(21, 64, vec![255; 21 * 64 * 3]);
        let t = reader_preprocess(&crop, 1.0);
        assert_eq!(t.len(), 3 * 32 * 128);
        let plane = 32 * 128;
        let white = (1.0f32 - 0.5) / 0.5;
        let gray = (127.0f32 / 255.0 - 0.5) / 0.5;
        assert_eq!(t[0], white, "content at left");
        assert_eq!(t[9], white, "last content column (nw=10)");
        assert_eq!(t[10], gray, "fill just right of content");
        assert_eq!(t[plane], white, "channel 1 starts white");
        assert_eq!(t[31 * 128 + 127], gray, "fill at far corner");
    }
}
