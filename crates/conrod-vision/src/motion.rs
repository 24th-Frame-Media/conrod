//! Native-resolution directional structure-function blur and pan-side analysis.
//!
//! Edge-ratio defocus estimation (`edgeblur`) measures the sharpest 20th
//! percentile of local NMS ridges at a 1 px re-blur scale. Two failure modes
//! slip past it on real action photography:
//!
//! 1. **Heavy blur and directional motion smear** (e.g. a missed pan or a
//!    heavily shaken car, especially with busy or dotted liveries): camera
//!    sharpening, JPEG blocks, and smeared dot endpoints leave enough crisp
//!    1-pixel ridges to fool the 20th percentile, letting badly blurred cars
//!    land at 3 or 4 stars.
//! 2. **Pan sharp-end detection**: comparing three thirds on a 1024 px crop
//!    with isotropic gradient energy (`sharpness::bands_of`) fails on pans
//!    because edges parallel to the pan stay crisp across the entire car while
//!    sloping-hood background corners bias the rectangular thirds.
//!
//! This module measures the contrast-normalised directional structure function
//! `sf(d) = D(ls) / D(ll)` where `D(k) = mean((I(p + k*u) - I(p))^2)` along
//! four axes (`0°`, `45°`, `90°`, `135°`) on native-resolution interior tiles:
//!
//! - Amplitude and livery contrast cancel identically within each tile and
//!   axis, so a busy decal and a plain panel read on the same scale.
//! - Lags (`ls`, `ll`) and tile edge scale proportionally with `long_edge /
//!   REFERENCE_EDGE`, keeping the metric resolution-invariant across previews
//!   from 1600 px to 6960+ px.
//! - Taking the 80th percentile over active tiles (`std >= MIN_TILE_STD`)
//!   protects clean, smooth-painted cars (where only panel gaps, badges, and
//!   trim carry high-frequency edges) while still catching globally blurred or
//!   motion-smeared subjects where no tile is sharp along the blur axis.
//! - Splitting the vertically-trimmed subject body (`18%..82%`) into thirds
//!   and comparing `sf` strictly along the pan axis directly identifies which
//!   end of a panned vehicle stayed sharp.

use crate::edgeblur::REFERENCE_EDGE;
use crate::imageops::Gray;
use crate::sharpness::{BlurStrictness, BLURRED_BELOW, SHARP_AT};

/// Minimum tile standard deviation (luma units) for a tile to carry real
/// structure rather than flat paint or uniform sky.
const MIN_TILE_STD: f64 = 4.0;
/// Minimum long-lag structure function (luma^2) so near-flat tiles do not
/// divide noise by noise.
const MIN_LONG_DIFF: f64 = 1.0;
/// Maximum tiles sampled per region to bound latency (< 3 ms per subject).
const MAX_TILES: usize = 160;
/// Minimum usable tiles before a subject-wide blur cap may apply.
pub const MIN_TILES: usize = 4;
/// Minimum usable tiles per third for pan sharp-end comparison.
const MIN_THIRD_TILES: usize = 2;
/// Percentile over usable tiles: high enough that smooth glossy paint panels
/// do not drag down a sharp car, low enough that a single stray speck cannot
/// rescue a blurred subject.
const TILE_PCT: f64 = 0.80;
/// Lower rating floor when severe blur saturates the structure function.
const SEVERE_BLUR_CAP: f64 = 0.25;
/// Softest `aniso` that still reads as motion. On 409 real cars the smeared
/// ones came out at 0.36..0.70 and close-ups with a shallow depth of field at
/// 0.78 and up: motion softens one direction, depth of field all of them.
const MOTION_ANISO: f64 = 0.70;
/// Minimum ratio between sharpest and softest third to name a sharp end.
const END_RATIO: f64 = 1.22;
/// Minimum absolute `sf` gap between sharpest and softest third.
const END_GAP: f64 = 0.020;
/// Minimum `sf` of the winning third: an evenly mud-blurred subject must not
/// claim a sharp end.
const END_MIN_SHARP: f64 = 0.065;
/// Minimum ratio for the middle third to beat both outer thirds.
const MIDDLE_RATIO: f64 = 1.15;
/// Minimum ratio between left and right (or top and bottom) thirds to pick a
/// side.
const SIDE_RATIO: f64 = 1.18;

/// Directional structure-function sharpness of a subject's interior body.
#[derive(Debug, Clone, Copy)]
pub struct MotionBlur {
    /// 80th-percentile `D(ls)/D(ll)` along `0°` (x), `45°`, `90°` (y), `135°`.
    /// Higher is sharper; `NaN` when unmeasured.
    pub sf_dirs: [f64; 4],
    /// Worst of the cardinal axes (`min(sf_x, sf_y)`), or the worst finite
    /// axis when only one is available. `NaN` when unmeasured.
    pub sf_min: f64,
    /// Structure function along the expected motion axis (pan axis when known,
    /// else horizontal `0°`).
    pub sf_along: f64,
    /// Structure function perpendicular to the expected motion axis.
    pub sf_across: f64,
    /// Directional anisotropy `sf_along / sf_across`: `< 1.0` means softer
    /// along the motion axis than across it (directional motion smear).
    pub aniso: f64,
    /// Number of active tiles measured.
    pub tiles: usize,
}

impl Default for MotionBlur {
    fn default() -> Self {
        Self {
            sf_dirs: [f64::NAN; 4],
            sf_min: f64::NAN,
            sf_along: f64::NAN,
            sf_across: f64::NAN,
            aniso: f64::NAN,
            tiles: 0,
        }
    }
}

/// Resolution-scaled lags and tile edge for `long_edge` relative to
/// [`REFERENCE_EDGE`].
#[derive(Clone, Copy)]
struct ScaleParams {
    ls: usize,
    ll: usize,
    ds: usize,
    dl: usize,
    tile: usize,
    pre_smooth: bool,
}

fn scale_params(long_edge: usize) -> ScaleParams {
    let long = long_edge.max(1) as f64;
    let scale = long / REFERENCE_EDGE as f64;
    let ls = (2.0 * scale).round().max(1.0) as usize;
    let ll = (12.0 * scale).round().max(6.0) as usize;
    let ds = (ls as f64 / std::f64::consts::SQRT_2).round().max(1.0) as usize;
    let dl = (ll as f64 / std::f64::consts::SQRT_2).round().max(4.0) as usize;
    let tile = ((64.0 * scale).round() as usize).clamp(32, 96);
    // Apply a light [1, 2, 1]/4 pre-smooth only on high-resolution frames
    // where `ls >= 2`: it suppresses 1-pixel JPEG ringing and sensor grain
    // without over-softening small previews where 1 pixel already spans
    // several reference pixels.
    ScaleParams {
        ls,
        ll,
        ds,
        dl,
        tile,
        pre_smooth: ls >= 2,
    }
}

/// Map an unsigned axis angle in degrees (`(-90, 90]`, 0 = horizontal,
/// 90 = vertical) to the nearest of the four direction bins:
/// `0 = 0° (x)`, `1 = 45°`, `2 = 90° (y)`, `3 = 135° (-45°)`.
pub fn axis_bin(axis_deg: f64) -> usize {
    if !axis_deg.is_finite() {
        return 0;
    }
    let mut a = axis_deg % 180.0;
    if a <= -90.0 {
        a += 180.0;
    } else if a > 90.0 {
        a -= 180.0;
    }
    if a.abs() <= 22.5 {
        0
    } else if a.abs() >= 67.5 {
        2
    } else if a > 0.0 {
        1
    } else {
        3
    }
}

/// Extract a region from `gray` into `f32`, optionally applying a separable
/// `[1, 2, 1] / 4` pre-smooth.
fn extract_plane(gray: &Gray, r: [usize; 4], smooth: bool) -> (Vec<f32>, usize, usize) {
    let [x0, y0, x1, y1] = r;
    let (w, h) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
    if w == 0 || h == 0 {
        return (Vec::new(), 0, 0);
    }
    let mut raw = vec![0f32; w * h];
    for y in 0..h {
        let src = &gray.data[(y0 + y) * gray.width + x0..(y0 + y) * gray.width + x1];
        let dst = &mut raw[y * w..(y + 1) * w];
        for (o, &b) in dst.iter_mut().zip(src) {
            *o = f32::from(b);
        }
    }
    if !smooth || w < 3 || h < 3 {
        return (raw, w, h);
    }
    let mut horiz = vec![0f32; w * h];
    for y in 0..h {
        let row = &raw[y * w..(y + 1) * w];
        let out = &mut horiz[y * w..(y + 1) * w];
        out[0] = row[0];
        for x in 1..w - 1 {
            out[x] = 0.25 * row[x - 1] + 0.5 * row[x] + 0.25 * row[x + 1];
        }
        out[w - 1] = row[w - 1];
    }
    let mut out = vec![0f32; w * h];
    out[..w].copy_from_slice(&horiz[..w]);
    for y in 1..h - 1 {
        let prev = &horiz[(y - 1) * w..y * w];
        let cur = &horiz[y * w..(y + 1) * w];
        let next = &horiz[(y + 1) * w..(y + 2) * w];
        let dst = &mut out[y * w..(y + 1) * w];
        for x in 0..w {
            dst[x] = 0.25 * prev[x] + 0.5 * cur[x] + 0.25 * next[x];
        }
    }
    out[(h - 1) * w..].copy_from_slice(&horiz[(h - 1) * w..]);
    (out, w, h)
}

fn percentile(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(f64::total_cmp);
    let pos = (v.len() - 1) as f64 * p;
    let lo = pos.floor() as usize;
    let hi = (lo + 1).min(v.len() - 1);
    let t = pos - lo as f64;
    v[lo] + t * (v[hi] - v[lo])
}

/// Measure directional `D(ls)/D(ll)` across `region` in pixel coordinates.
fn measure_region(
    gray: &Gray,
    region: [usize; 4],
    params: ScaleParams,
    min_tiles: usize,
) -> ([f64; 4], usize) {
    let (p, w, h) = extract_plane(gray, region, params.pre_smooth);
    let tile = params.tile;
    if w < tile || h < tile {
        return ([f64::NAN; 4], 0);
    }
    let (nx, ny) = (w / tile, h / tile);
    let total = nx * ny;
    if total == 0 {
        return ([f64::NAN; 4], 0);
    }
    let stride = total.div_ceil(MAX_TILES).max(1);
    let (ls, ll, ds, dl) = (params.ls, params.ll, params.ds, params.dl);

    let mut dirs: [Vec<f64>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    let mut active = 0usize;

    for t in (0..total).step_by(stride) {
        let (tx, ty) = ((t % nx) * tile, (t / nx) * tile);
        let (mut sum, mut sum2) = (0.0f64, 0.0f64);
        for y in 0..tile {
            let row = &p[(ty + y) * w + tx..(ty + y) * w + tx + tile];
            for &v in row {
                let vf = f64::from(v);
                sum += vf;
                sum2 += vf * vf;
            }
        }
        let n = (tile * tile) as f64;
        let mean = sum / n;
        let var = (sum2 / n - mean * mean).max(0.0);
        if var.sqrt() < MIN_TILE_STD {
            continue;
        }
        active += 1;

        let mean_sq = |dx: isize, dy: isize| -> f64 {
            let x_start = if dx < 0 { (-dx) as usize } else { 0 };
            let x_end = if dx > 0 { tile - dx as usize } else { tile };
            let y_start = if dy < 0 { (-dy) as usize } else { 0 };
            let y_end = if dy > 0 { tile - dy as usize } else { tile };
            if x_end <= x_start || y_end <= y_start {
                return 0.0;
            }
            let mut acc = 0.0f64;
            let count = (x_end - x_start) * (y_end - y_start);
            for y in y_start..y_end {
                let r0 = (ty + y) * w + tx;
                let r1 = ((ty + y) as isize + dy) as usize * w + tx;
                for x in x_start..x_end {
                    let x2 = (x as isize + dx) as usize;
                    let d = f64::from(p[r1 + x2] - p[r0 + x]);
                    acc += d * d;
                }
            }
            acc / count as f64
        };

        let dx_s = mean_sq(ls as isize, 0);
        let dx_l = mean_sq(ll as isize, 0);
        if dx_l > MIN_LONG_DIFF {
            dirs[0].push(dx_s / dx_l);
        }

        let d1_s = mean_sq(ds as isize, ds as isize);
        let d1_l = mean_sq(dl as isize, dl as isize);
        if d1_l > MIN_LONG_DIFF {
            dirs[1].push(d1_s / d1_l);
        }

        let dy_s = mean_sq(0, ls as isize);
        let dy_l = mean_sq(0, ll as isize);
        if dy_l > MIN_LONG_DIFF {
            dirs[2].push(dy_s / dy_l);
        }

        let d2_s = mean_sq(-(ds as isize), ds as isize);
        let d2_l = mean_sq(-(dl as isize), dl as isize);
        if d2_l > MIN_LONG_DIFF {
            dirs[3].push(d2_s / d2_l);
        }
    }

    let mut out = [f64::NAN; 4];
    for (slot, bucket) in out.iter_mut().zip(dirs.iter_mut()) {
        if bucket.len() >= min_tiles {
            *slot = percentile(bucket, TILE_PCT);
        }
    }
    (out, active)
}

fn clamp_bbox(gray: &Gray, bbox: [f64; 4]) -> Option<[usize; 4]> {
    if !bbox.iter().all(|v| v.is_finite()) {
        return None;
    }
    let (fw, fh) = (gray.width, gray.height);
    let x0 = (bbox[0].max(0.0) as usize).min(fw);
    let y0 = (bbox[1].max(0.0) as usize).min(fh);
    let x1 = (bbox[2].max(0.0) as usize).min(fw).max(x0);
    let y1 = (bbox[3].max(0.0) as usize).min(fh).max(y0);
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1, y1])
}

/// Measure directional structure-function sharpness on the interior body of
/// `bbox` (`x: 10%..90%, y: 15%..78%`, avoiding spinning wheels, tarmac, and
/// background corners).
pub fn measure(
    gray: &Gray,
    bbox: [f64; 4],
    long_edge: usize,
    pan_axis_deg: Option<f64>,
) -> MotionBlur {
    let Some([x0, y0, x1, y1]) = clamp_bbox(gray, bbox) else {
        return MotionBlur::default();
    };
    let (bw, bh) = (x1 - x0, y1 - y0);
    let body = if bw >= bh {
        [
            x0 + bw * 10 / 100,
            y0 + bh * 15 / 100,
            x0 + bw * 90 / 100,
            y0 + bh * 78 / 100,
        ]
    } else {
        [
            x0 + bw * 15 / 100,
            y0 + bh * 10 / 100,
            x0 + bw * 85 / 100,
            y0 + bh * 90 / 100,
        ]
    };
    let params = scale_params(long_edge);
    let (sf_dirs, tiles) = measure_region(gray, body, params, MIN_TILES);
    let along_bin = pan_axis_deg.map_or(0, axis_bin);
    let across_bin = (along_bin + 2) % 4;
    let sf_along = sf_dirs[along_bin];
    let sf_across = sf_dirs[across_bin];
    let aniso = if sf_along.is_finite() && sf_across.is_finite() && sf_across > 0.0 {
        sf_along / sf_across
    } else {
        f64::NAN
    };
    let sf_min = match (sf_dirs[0].is_finite(), sf_dirs[2].is_finite()) {
        (true, true) => sf_dirs[0].min(sf_dirs[2]),
        (true, false) => sf_dirs[0],
        (false, true) => sf_dirs[2],
        (false, false) => sf_dirs
            .iter()
            .copied()
            .filter(|v| v.is_finite())
            .reduce(f64::min)
            .unwrap_or(f64::NAN),
    };
    MotionBlur {
        sf_dirs,
        sf_min,
        sf_along,
        sf_across,
        aniso,
        tiles,
    }
}

/// Upper rating cap from [`MotionBlur`] when the native structure function
/// reveals heavy blur or directional motion smear that slipped past local
/// edge-ratio NMS. Returns `None` when the subject is sharp or unmeasurable.
pub fn blur_cap(m: &MotionBlur, strictness: BlurStrictness) -> Option<f64> {
    if m.tiles < MIN_TILES {
        return None;
    }
    let (soft_start, blurred_at, heavy_at) = match strictness {
        BlurStrictness::Critical => (0.072, 0.056, 0.040),
        BlurStrictness::Strict => (0.070, 0.055, 0.039),
        BlurStrictness::Moderate => (0.066, 0.052, 0.036),
        BlurStrictness::Lenient => (0.060, 0.046, 0.032),
    };
    let mut cap: Option<f64> = None;

    // Overall (both-axis or worst-cardinal-axis) heavy blur cap.
    let sf = if m.sf_along.is_finite() && m.sf_min.is_finite() {
        m.sf_min.min(m.sf_along)
    } else if m.sf_min.is_finite() {
        m.sf_min
    } else {
        m.sf_along
    };
    let directional = m.aniso.is_finite() && m.aniso <= MOTION_ANISO;
    let everywhere =
        m.sf_along.max(m.sf_across) < blurred_at && m.sf_min.is_finite() && m.sf_across.is_finite();
    if sf.is_finite() && sf < soft_start && (directional || everywhere) {
        let c = if sf >= blurred_at {
            let t = (sf - blurred_at) / (soft_start - blurred_at);
            BLURRED_BELOW + t * (SHARP_AT - BLURRED_BELOW)
        } else if sf >= heavy_at {
            let t = (sf - heavy_at) / (blurred_at - heavy_at);
            SEVERE_BLUR_CAP + t * (BLURRED_BELOW - SEVERE_BLUR_CAP)
        } else {
            SEVERE_BLUR_CAP
        };
        cap = Some(c);
    }

    // Strong directional motion smear: when one axis collapses far below the
    // perpendicular axis (e.g. a horizontally smeared busy livery whose vertical
    // contrast stays sharp), cap below the blur line even if `sf_along` sits
    // just inside the borderline band.
    let aniso_limit = match strictness {
        BlurStrictness::Lenient => 0.40,
        _ => 0.45,
    };
    if m.sf_along.is_finite()
        && m.aniso.is_finite()
        && m.aniso <= aniso_limit
        && m.sf_along <= soft_start
    {
        let t = ((m.sf_along - heavy_at) / (soft_start - heavy_at)).clamp(0.0, 1.0);
        let c = SEVERE_BLUR_CAP + t * (BLURRED_BELOW - SEVERE_BLUR_CAP);
        cap = Some(cap.map_or(c, |prev| prev.min(c)));
    }

    cap
}

/// Which end of a panned subject stayed sharp, measured at native resolution
/// along the pan motion axis across the three interior thirds of `bbox`.
///
/// Returns `"left" | "right" | "top" | "bottom" | "middle" | "even"`.
pub fn pan_sharp_end(
    gray: &Gray,
    bbox: [f64; 4],
    long_edge: usize,
    pan_axis_deg: Option<f64>,
) -> &'static str {
    let Some([x0, y0, x1, y1]) = clamp_bbox(gray, bbox) else {
        return "even";
    };
    let (bw, bh) = (x1 - x0, y1 - y0);
    let horizontal = bw >= bh;
    let params = scale_params(long_edge);
    let bin = pan_axis_deg.map_or(if horizontal { 0 } else { 2 }, axis_bin);

    let mut scores = [f64::NAN; 3];
    for (idx, slot) in scores.iter_mut().enumerate() {
        let region = if horizontal {
            let tx0 = x0 + bw * idx / 3;
            let tx1 = x0 + bw * (idx + 1) / 3;
            let ty0 = y0 + bh * 18 / 100;
            let ty1 = y0 + bh * 82 / 100;
            [tx0, ty0, tx1, ty1]
        } else {
            let tx0 = x0 + bw * 18 / 100;
            let tx1 = x0 + bw * 82 / 100;
            let ty0 = y0 + bh * idx / 3;
            let ty1 = y0 + bh * (idx + 1) / 3;
            [tx0, ty0, tx1, ty1]
        };
        let (dirs, _) = measure_region(gray, region, params, MIN_THIRD_TILES);
        *slot = dirs[bin];
    }

    if scores.iter().any(|v| !v.is_finite()) {
        return "even";
    }
    let [first, middle, last] = scores;
    let hi = first.max(middle).max(last);
    let lo = first.min(middle).min(last);
    if hi < END_MIN_SHARP || hi - lo < END_GAP || hi / lo.max(1e-6) < END_RATIO {
        return "even";
    }
    let outer = first.max(last);
    if middle == hi && middle / outer.max(1e-6) >= MIDDLE_RATIO {
        return "middle";
    }
    if first / last.max(1e-6) >= SIDE_RATIO {
        return if horizontal { "left" } else { "top" };
    }
    if last / first.max(1e-6) >= SIDE_RATIO {
        return if horizontal { "right" } else { "bottom" };
    }
    "even"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash(x: usize, y: usize) -> u32 {
        let mut h = (x as u32).wrapping_mul(0x9E37_79B9) ^ (y as u32).wrapping_mul(0x85EB_CA6B);
        h ^= h >> 13;
        h = h.wrapping_mul(0xC2B2_AE35);
        h ^ (h >> 16)
    }

    /// Rich multi-scale texture (vertical, horizontal, diagonal edges).
    fn texture(w: usize, h: usize) -> Gray {
        let mut data = vec![0u8; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut v = 0.0;
                for (block, amp) in [(16usize, 80.0), (8, 55.0), (4, 40.0), (2, 25.0)] {
                    let n = hash(x / block, y / block) % 256;
                    v += amp * (f64::from(n) / 255.0 - 0.5);
                }
                data[y * w + x] = (128.0 + v).clamp(0.0, 255.0) as u8;
            }
        }
        Gray::new(w, h, data)
    }

    /// Horizontal box motion blur of length `len`.
    fn motion_blur_x(img: &Gray, len: usize) -> Gray {
        let (w, h) = (img.width, img.height);
        let mut out = vec![0u8; w * h];
        let half = len as isize / 2;
        for y in 0..h {
            let row = &img.data[y * w..(y + 1) * w];
            for x in 0..w {
                let mut acc = 0u32;
                for i in 0..len {
                    let sx = (x as isize + i as isize - half).clamp(0, w as isize - 1) as usize;
                    acc += u32::from(row[sx]);
                }
                out[y * w + x] = (acc / len as u32) as u8;
            }
        }
        Gray::new(w, h, out)
    }

    /// Separable box blur (approximates isotropic defocus).
    fn blur_both(img: &Gray, radius: usize) -> Gray {
        let (w, h) = (img.width, img.height);
        let len = 2 * radius + 1;
        let tmp = motion_blur_x(img, len);
        let mut out = vec![0u8; w * h];
        let half = radius as isize;
        for y in 0..h {
            for x in 0..w {
                let mut acc = 0u32;
                for i in 0..len {
                    let sy = (y as isize + i as isize - half).clamp(0, h as isize - 1) as usize;
                    acc += u32::from(tmp.data[sy * w + x]);
                }
                out[y * w + x] = (acc / len as u32) as u8;
            }
        }
        Gray::new(w, h, out)
    }

    #[test]
    fn sharp_subject_is_not_capped_and_heavy_blur_is_capped_below_three_stars() {
        let sharp = texture(900, 450);
        let bbox = [0.0, 0.0, 900.0, 450.0];
        let m_sharp = measure(&sharp, bbox, 1500, None);
        assert!(m_sharp.tiles >= MIN_TILES);
        assert!(
            blur_cap(&m_sharp, BlurStrictness::Critical).is_none(),
            "sharp subject must never be capped: {m_sharp:?}"
        );

        let blurred = blur_both(&blur_both(&sharp, 5), 5);
        let m_blur = measure(&blurred, bbox, 1500, None);
        let cap = blur_cap(&m_blur, BlurStrictness::Moderate)
            .expect("heavily blurred subject must be capped");
        assert!(
            cap < BLURRED_BELOW,
            "heavily blurred subject must drop below BLURRED_BELOW (got {cap:.3}, {m_blur:?})"
        );
    }

    #[test]
    fn horizontal_motion_smear_drops_sf_along_and_caps_subject() {
        let sharp = texture(900, 450);
        let smeared = motion_blur_x(&sharp, 15);
        let bbox = [0.0, 0.0, 900.0, 450.0];
        let m = measure(&smeared, bbox, 1500, Some(0.0));
        assert!(
            m.aniso < 0.45,
            "horizontal motion blur must read strongly anisotropic: {m:?}"
        );
        let cap = blur_cap(&m, BlurStrictness::Moderate)
            .expect("horizontally smeared subject must be capped");
        assert!(
            cap <= BLURRED_BELOW,
            "motion-smeared subject must be capped at or below BLURRED_BELOW (got {cap:.3})"
        );
    }

    #[test]
    fn a_shallow_close_up_is_not_motion_but_a_smeared_car_is() {
        // Along and across, as measured on real frames.
        let read = |along: f64, across: f64| MotionBlur {
            sf_dirs: [along, f64::NAN, across, f64::NAN],
            sf_min: along.min(across),
            sf_along: along,
            sf_across: across,
            aniso: along / across,
            tiles: 100,
        };
        let cap = |m| blur_cap(&m, BlurStrictness::Critical);
        for (along, across) in [(0.059, 0.047), (0.078, 0.053), (0.072, 0.059)] {
            assert_eq!(cap(read(along, across)), None, "{along} {across}");
        }
        for (along, across) in [(0.047, 0.102), (0.051, 0.130), (0.042, 0.048)] {
            let cap = cap(read(along, across)).expect("smeared or out of focus");
            assert!(cap < BLURRED_BELOW, "{along} {across}: {cap}");
        }
    }

    #[test]
    fn pan_sharp_end_detects_left_right_middle_and_even_along_pan_axis() {
        let sharp = texture(900, 360);
        let smeared = motion_blur_x(&sharp, 13);
        let bbox = [0.0, 0.0, 900.0, 360.0];

        // Evenly sharp
        assert_eq!(pan_sharp_end(&sharp, bbox, 1500, Some(0.0)), "even");

        // Sharp left third, horizontally motion-blurred middle + right (with
        // strong horizontal stripes added on the right to prove horizontal
        // lines cannot fool the directional measure).
        let mut sharp_left = smeared.clone();
        for y in 0..360 {
            for x in 0..320 {
                sharp_left.data[y * 900 + x] = sharp.data[y * 900 + x];
            }
            // Add crisp horizontal stripes on the blurred right end.
            if (y / 4) % 2 == 0 {
                for x in 600..900 {
                    sharp_left.data[y * 900 + x] = sharp_left.data[y * 900 + x].saturating_add(50);
                }
            }
        }
        assert_eq!(pan_sharp_end(&sharp_left, bbox, 1500, Some(0.0)), "left");

        // Sharp right third, blurred left + middle.
        let mut sharp_right = smeared.clone();
        for y in 0..360 {
            for x in 580..900 {
                sharp_right.data[y * 900 + x] = sharp.data[y * 900 + x];
            }
        }
        assert_eq!(pan_sharp_end(&sharp_right, bbox, 1500, Some(0.0)), "right");

        // Sharp middle third, blurred left + right.
        let mut sharp_mid = smeared.clone();
        for y in 0..360 {
            for x in 300..600 {
                sharp_mid.data[y * 900 + x] = sharp.data[y * 900 + x];
            }
        }
        assert_eq!(pan_sharp_end(&sharp_mid, bbox, 1500, Some(0.0)), "middle");

        // All blurred: never claim a sharp end.
        assert_eq!(pan_sharp_end(&smeared, bbox, 1500, Some(0.0)), "even");
    }

    #[test]
    fn axis_bin_maps_angles_to_four_directions() {
        assert_eq!(axis_bin(0.0), 0);
        assert_eq!(axis_bin(-10.0), 0);
        assert_eq!(axis_bin(45.0), 1);
        assert_eq!(axis_bin(90.0), 2);
        assert_eq!(axis_bin(-85.0), 2);
        assert_eq!(axis_bin(-45.0), 3);
    }
}
