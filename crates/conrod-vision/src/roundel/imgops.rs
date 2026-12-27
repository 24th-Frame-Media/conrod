//! Pixel operations matching the reference pipeline's OpenCV semantics.
//! Parity traps live here: no anti-aliasing on resize/warp, half-to-even
//! rounding, 1/32-pel taps on the warp, edge replication.

use crate::imageops::Rgb;

/// Python `round` (half to even) on a float64.
pub(super) fn round_half_even(x: f64) -> f64 {
    x.round_ties_even()
}

/// OpenCV `INTER_LINEAR` taps along one axis: `(src0, src1, w0, w1)` with
/// 11-bit weights, as in `imgops._axis_coefs` (float32 centres).
fn axis_coefs(dst: usize, src: usize) -> Vec<(usize, usize, i64, i64)> {
    if dst == 0 || src == 0 {
        return Vec::new();
    }
    let scale = src as f64 / dst as f64;
    (0..dst)
        .map(|d| {
            let f = ((d as f64 + 0.5) * scale - 0.5) as f32;
            let floor = f.floor();
            let mut s = floor as i64;
            let mut frac = f64::from(f - floor);
            if s < 0 {
                s = 0;
                frac = 0.0;
            }
            if s >= src as i64 - 1 {
                s = (src - 1) as i64;
                frac = 0.0;
            }
            let w0 = ((1.0 - frac) * 2048.0).round_ties_even() as i64;
            let w1 = (frac * 2048.0).round_ties_even() as i64;
            let x1 = (s + 1).min(src as i64 - 1).max(0) as usize;
            (s.max(0) as usize, x1, w0, w1)
        })
        .collect()
}

/// `cv2.resize(..., INTER_LINEAR)` on uint8 RGB, integer fixed point
/// (mirrors `imgops.resize_linear` exactly, including the +2^21 bias).
pub(super) fn resize_linear(img: &Rgb, out_w: usize, out_h: usize) -> Rgb {
    if out_w == 0 || out_h == 0 {
        return Rgb::new(out_w, out_h, Vec::new());
    }
    if img.width == 0 || img.height == 0 {
        return Rgb::new(out_w, out_h, vec![0; out_w * out_h * 3]);
    }
    if (img.width, img.height) == (out_w, out_h) {
        return img.clone();
    }
    let xs = axis_coefs(out_w, img.width);
    let ys = axis_coefs(out_h, img.height);
    let row = |y: usize| -> Vec<i64> {
        let src = &img.data[y * img.width * 3..(y + 1) * img.width * 3];
        let mut out = Vec::with_capacity(out_w * 3);
        for &(x0, x1, w0, w1) in &xs {
            for c in 0..3 {
                out.push(i64::from(src[x0 * 3 + c]) * w0 + i64::from(src[x1 * 3 + c]) * w1);
            }
        }
        out
    };
    let mut out = Vec::with_capacity(out_w * out_h * 3);
    for &(y0, y1, wy0, wy1) in &ys {
        let (r0, r1) = (row(y0), row(y1));
        for (&a, &b) in r0.iter().zip(&r1) {
            let v = (a * wy0 + b * wy1 + (1 << 21)) >> 22;
            out.push(v.clamp(0, 255) as u8);
        }
    }
    Rgb::new(out_w, out_h, out)
}

/// `dst(u, v) = region(ox + u / sx, oy + v / sy)`, bilinear with 1/32-pel
/// taps and replicated borders (mirrors `imgops.warp_axis`).
pub(super) fn warp_axis(
    region: &Rgb,
    sx: f64,
    sy: f64,
    ox: f64,
    oy: f64,
    out_w: usize,
    out_h: usize,
) -> Rgb {
    if out_w == 0 || out_h == 0 {
        return Rgb::new(out_w, out_h, Vec::new());
    }
    if region.width == 0 || region.height == 0 {
        return Rgb::new(out_w, out_h, vec![0; out_w * out_h * 3]);
    }
    let (w, h) = (region.width as i64, region.height as i64);
    // Per-axis taps with the source extent (not the destination size).
    let taps = |n: usize, scale: f64, off: f64, extent: i64| -> Vec<(usize, usize, f32)> {
        (0..n)
            .map(|u| {
                let x = ((off + u as f64 / scale) * 32.0).round_ties_even() as i64;
                let ix = x >> 5;
                let fx = ((x & 31) as f32) / 32.0;
                let i0 = ix.clamp(0, extent - 1) as usize;
                let i1 = (ix + 1).clamp(0, extent - 1) as usize;
                (i0, i1, fx)
            })
            .collect()
    };
    let xs = taps(out_w, sx, ox, w);
    let ys = taps(out_h, sy, oy, h);
    let px = |x: usize, y: usize| -> [f32; 3] {
        let s = (y * region.width + x) * 3;
        [
            f32::from(region.data[s]),
            f32::from(region.data[s + 1]),
            f32::from(region.data[s + 2]),
        ]
    };
    let mut out = Vec::with_capacity(out_w * out_h * 3);
    for &(iy0, iy1, fy) in &ys {
        for &(ix0, ix1, fx) in &xs {
            let (a, b, c, d) = (px(ix0, iy0), px(ix1, iy0), px(ix0, iy1), px(ix1, iy1));
            for ch in 0..3 {
                let top = a[ch] * (1.0 - fx) + b[ch] * fx;
                let bot = c[ch] * (1.0 - fx) + d[ch] * fx;
                let v = top * (1.0 - fy) + bot * fy;
                out.push(v.round_ties_even().clamp(0.0, 255.0) as u8);
            }
        }
    }
    Rgb::new(out_w, out_h, out)
}

/// Rotate 90 degrees counter-clockwise (`np.rot90(img, 1)`).
pub(super) fn rotate_ccw(img: &Rgb) -> Rgb {
    let (w, h) = (img.width, img.height);
    if w == 0 || h == 0 {
        return Rgb::new(h, w, Vec::new());
    }
    let (nw, nh) = (h, w);
    let mut out = vec![0u8; img.data.len()];
    for y in 0..nh {
        let sx = w - 1 - y;
        for x in 0..nw {
            let sy = x;
            let s = (sy * w + sx) * 3;
            let d = (y * nw + x) * 3;
            out[d..d + 3].copy_from_slice(&img.data[s..s + 3]);
        }
    }
    Rgb::new(nw, nh, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb(w: usize, h: usize, vals: &[u8]) -> Rgb {
        Rgb::new(w, h, vals.to_vec())
    }

    #[test]
    fn half_even_rounding() {
        assert_eq!(round_half_even(2.5), 2.0);
        assert_eq!(round_half_even(3.5), 4.0);
        assert_eq!(round_half_even(10.5), 10.0);
        assert_eq!(round_half_even(11.5), 12.0);
        assert_eq!(round_half_even(-2.5), -2.0);
    }

    #[test]
    fn resize_linear_matches_reference() {
        let img = rgb(
            4,
            3,
            &[
                10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120, 130, 140, 150, 160, 170, 180,
                190, 200, 210, 220, 230, 240, 15, 25, 35, 45, 55, 65, 75, 85, 95, 105, 115, 125,
            ],
        );
        assert_eq!(resize_linear(&img, 4, 3), img, "same size is a copy");
        assert_eq!(
            resize_linear(&img, 3, 2).data,
            vec![45, 55, 65, 85, 95, 105, 125, 135, 145, 49, 59, 69, 89, 99, 109, 129, 139, 149,]
        );
        assert_eq!(
            resize_linear(&img, 6, 5).data,
            vec![
                10, 20, 30, 25, 35, 45, 45, 55, 65, 65, 75, 85, 85, 95, 105, 100, 110, 120, 58, 68,
                78, 73, 83, 93, 93, 103, 113, 113, 123, 133, 133, 143, 153, 148, 158, 168, 130,
                140, 150, 145, 155, 165, 165, 175, 185, 185, 195, 205, 205, 215, 225, 220, 230,
                240, 61, 71, 81, 76, 86, 96, 96, 106, 116, 116, 126, 136, 136, 146, 156, 151, 161,
                171, 15, 25, 35, 30, 40, 50, 50, 60, 70, 70, 80, 90, 90, 100, 110, 105, 115, 125,
            ]
        );
    }

    #[test]
    fn warp_axis_matches_reference() {
        let region = Rgb::new(5, 4, (0..60u8).collect());
        let out = warp_axis(&region, 0.8, 1.25, 0.3, -0.2, 4, 5);
        assert_eq!((out.width, out.height), (4, 5));
        assert_eq!(
            out.data,
            vec![
                1, 2, 3, 5, 6, 7, 8, 9, 10, 12, 13, 14, 10, 11, 12, 14, 15, 16, 17, 18, 19, 21, 22,
                23, 22, 23, 24, 26, 27, 28, 30, 31, 32, 33, 34, 35, 34, 35, 36, 38, 38, 40, 41, 42,
                43, 45, 46, 47, 46, 47, 48, 50, 51, 52, 53, 54, 55, 57, 58, 59,
            ]
        );
    }

    #[test]
    fn rotate_ccw_matches_rot90() {
        let img = rgb(
            2,
            3,
            &[0, 0, 0, 1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4, 4, 5, 5, 5],
        );
        let out = rotate_ccw(&img);
        assert_eq!((out.width, out.height), (3, 2));
        assert_eq!(
            out.data,
            vec![1, 1, 1, 3, 3, 3, 5, 5, 5, 0, 0, 0, 2, 2, 2, 4, 4, 4]
        );
    }
}
