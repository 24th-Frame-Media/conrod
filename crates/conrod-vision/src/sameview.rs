//! Does a photo show the view other photos of its shoot show, and nothing in
//! it that they do not?
//!
//! Whoever waits at a corner takes that corner with a car in it over and over,
//! and now and then once after the car has gone. Nothing measured on such a
//! photo alone tells it from a good one: the fence is sharp. Laid over the
//! photos that do have a car it is plain, because everything in it is behind
//! the car in one or another of them.
//!
//! Two photos are compared small ([`EDGE`] pixels long). The camera moves
//! between two shots, so the shift that lays one over the other is found first
//! (a correlation that leaves out what each photo's own subjects cover,
//! D. Padfield, "Masked object registration in the Fourier domain", 2012),
//! then the photo is gone through tile by tile. A tile is explained when most
//! of the photos that show its place agree with it. What is left over is either
//! odd (others show the place and it looks different) or hidden (a subject
//! stood there in all of them).

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use std::sync::{Arc, OnceLock};

use crate::imageops::Rgb;

/// The long and the short edge photos are compared at.
const EDGE: usize = 120;
const SHORT: usize = 80;
/// The side of one tile.
const TILE: usize = 10;
/// The room two photos are laid over each other in: no less than both together,
/// so that nothing that leaves at one side comes in at the other.
const ROOM: (usize, usize) = (256, 192);
/// The air left around a subject: its box is never exact, and its shadow and
/// its dust are not the view.
const AIR: f64 = 0.02;

/// How alike two photos must be where they overlap, and how much of the photo
/// that has to be.
const ALIKE: f32 = 0.45;
const OVERLAP: f32 = 0.35;
/// One tile agrees when its shapes do, a pixel this way or that...
const TILE_ALIKE: f32 = 0.6;
/// ...and its colour is this close, once the exposure is evened out. A tile
/// that is plain in both has no shapes to compare.
const COLOUR: f32 = 16.0;
const PLAIN: f32 = 5.0;
/// A photo has a say when it shows this much of the view, and this much of what
/// it shows agrees.
const SAY: f32 = 0.2;
const AGREES: f32 = 0.6;
/// How a tile that a subject hides in the other photo is told to be that very
/// subject: it stands there in both, a little further on.
const SUBJECT_REACH: isize = 3;
const SUBJECT_COLOUR: f32 = 30.0;

/// The verdict: this much explained, and nothing larger than this left over.
/// A subject far down the track fills two tiles and more.
const EXPLAINED: f32 = 0.8;
const ODD: usize = 1;
const HIDDEN: usize = 8;

/// A photo made ready to be laid over others.
pub struct View {
    width: usize,
    height: usize,
    /// Its shapes: brightness with the broad light taken out.
    shapes: Vec<f32>,
    colour: Vec<[f32; 3]>,
    /// 1 where no subject of its own stands, else 0.
    clear: Vec<f32>,
}

/// The shift that lays one photo over another, in pixels of the small ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shift {
    x: isize,
    y: isize,
}

/// The parts of a correlation, one per shift.
struct Spectra {
    value: Vec<Complex<f32>>,
    weight: Vec<Complex<f32>>,
    square: Vec<Complex<f32>>,
}

struct Plan {
    along: Arc<dyn Fft<f32>>,
    down: Arc<dyn Fft<f32>>,
    back_along: Arc<dyn Fft<f32>>,
    back_down: Arc<dyn Fft<f32>>,
}

fn plan() -> &'static Plan {
    static PLAN: OnceLock<Plan> = OnceLock::new();
    PLAN.get_or_init(|| {
        let mut planner = FftPlanner::new();
        Plan {
            along: planner.plan_fft_forward(ROOM.0),
            down: planner.plan_fft_forward(ROOM.1),
            back_along: planner.plan_fft_inverse(ROOM.0),
            back_down: planner.plan_fft_inverse(ROOM.1),
        }
    })
}

/// A transform of the whole room: along its rows, then down its columns. What
/// comes back lies on its side, which the way back undoes.
fn there(mut room: Vec<Complex<f32>>, turned: &mut Vec<Complex<f32>>) -> Vec<Complex<f32>> {
    let (width, height) = ROOM;
    plan().along.process(&mut room);
    turned.resize(width * height, Complex::default());
    turn(&room, turned, width, height);
    plan().down.process(turned);
    room.copy_from_slice(turned);
    room
}

fn back(mut turned: Vec<Complex<f32>>) -> Vec<Complex<f32>> {
    let (width, height) = ROOM;
    plan().back_down.process(&mut turned);
    let mut room = vec![Complex::default(); width * height];
    turn(&turned, &mut room, height, width);
    plan().back_along.process(&mut room);
    let whole = 1.0 / (width * height) as f32;
    for value in &mut room {
        *value *= whole;
    }
    room
}

/// Rows of `width` to columns.
fn turn(from: &[Complex<f32>], to: &mut [Complex<f32>], width: usize, height: usize) {
    const BLOCK: usize = 16;
    for top in (0..height).step_by(BLOCK) {
        for left in (0..width).step_by(BLOCK) {
            for y in top..(top + BLOCK).min(height) {
                for x in left..(left + BLOCK).min(width) {
                    to[x * height + y] = from[y * width + x];
                }
            }
        }
    }
}

/// `image` brought to `width` x `height`, each pixel the mean of what it covers.
fn small(image: &Rgb, width: usize, height: usize) -> Vec<[f32; 3]> {
    let spans = |from: usize, to: usize| -> Vec<(usize, Vec<f32>)> {
        let step = from as f64 / to as f64;
        (0..to)
            .map(|at| {
                let (start, end) = (at as f64 * step, (at + 1) as f64 * step);
                let first = start.floor() as usize;
                let last = (end.ceil() as usize).clamp(first + 1, from);
                let shares = (first..last)
                    .map(|n| ((end.min(n as f64 + 1.0) - start.max(n as f64)) / step) as f32)
                    .collect();
                (first, shares)
            })
            .collect()
    };
    let (columns, rows) = (spans(image.width, width), spans(image.height, height));
    let mut out = Vec::with_capacity(width * height);
    let mut line = vec![0.0f32; image.width * 3];
    for (top, shares) in &rows {
        line.fill(0.0);
        for (y, share) in shares.iter().enumerate() {
            let from = (top + y) * image.width * 3;
            for (sum, value) in line.iter_mut().zip(&image.data[from..]) {
                *sum += share * f32::from(*value);
            }
        }
        for (left, shares) in &columns {
            let mut sum = [0.0f32; 3];
            for (share, pixel) in shares.iter().zip(line[left * 3..].as_chunks::<3>().0) {
                for (sum, value) in sum.iter_mut().zip(pixel) {
                    *sum += share * value;
                }
            }
            out.push(sum);
        }
    }
    out
}

/// A soft blur that goes on past the edges with the edge's own value.
fn blur(from: &[f32], width: usize, height: usize, sigma: f32) -> Vec<f32> {
    let reach = (3.0 * sigma + 0.5) as isize;
    let mut kernel: Vec<f32> = (-reach..=reach)
        .map(|at| (-((at * at) as f32) / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = kernel.iter().sum();
    kernel.iter_mut().for_each(|share| *share /= sum);
    let mut down = vec![0.0f32; from.len()];
    for (y, out) in down.chunks_exact_mut(width).enumerate() {
        for (at, share) in kernel.iter().enumerate() {
            let row = (y as isize + at as isize - reach).clamp(0, height as isize - 1) as usize;
            for (sum, value) in out.iter_mut().zip(&from[row * width..]) {
                *sum += share * value;
            }
        }
    }
    let mut out = Vec::with_capacity(from.len());
    let mut wide = vec![0.0f32; width + 2 * reach as usize];
    for row in down.chunks_exact(width) {
        let reach = reach as usize;
        wide[..reach].fill(row[0]);
        wide[reach..reach + width].copy_from_slice(row);
        wide[reach + width..].fill(row[width - 1]);
        out.extend(
            wide.windows(kernel.len())
                .map(|part| part.iter().zip(&kernel).map(|(a, b)| a * b).sum::<f32>()),
        );
    }
    out
}

impl View {
    /// `photo` with `subjects` (left, top, right, bottom in fractions of it) on
    /// it: they are not part of the view. `None` for a picture of nothing.
    pub fn new(photo: &Rgb, subjects: &[[f64; 4]]) -> Option<View> {
        if photo.width < 2 || photo.height < 2 {
            return None;
        }
        let (width, height) = if photo.width >= photo.height {
            (EDGE, SHORT)
        } else {
            (SHORT, EDGE)
        };
        let colour = small(photo, width, height);
        let bright: Vec<f32> = colour
            .iter()
            .map(|[r, g, b]| 0.299 * r + 0.587 * g + 0.114 * b)
            .collect();
        // Shadow and sun change between two shots, shapes do not: only what
        // stands out from the light around it is compared, as strongly in a
        // dark corner as in a bright one.
        let bright = blur(&bright, width, height, 0.7);
        let light = blur(&bright, width, height, 8.0);
        let out: Vec<f32> = bright.iter().zip(&light).map(|(a, b)| a - b).collect();
        let squares: Vec<f32> = out.iter().map(|value| value * value).collect();
        let strength = blur(&squares, width, height, 8.0);
        let shapes = out
            .iter()
            .zip(&strength)
            .map(|(value, strength)| value / (strength.max(0.0).sqrt() + 4.0))
            .collect();
        let mut clear = vec![1.0f32; width * height];
        for [x1, y1, x2, y2] in subjects {
            let from = |edge: f64, size: usize| ((edge - AIR) * size as f64).max(0.0) as usize;
            let to = |edge: f64, size: usize| {
                (((edge + AIR) * size as f64).ceil().max(0.0) as usize).min(size)
            };
            for y in from(*y1, height)..to(*y2, height) {
                let row = &mut clear[y * width..(y + 1) * width];
                let (left, right) = (from(*x1, width), to(*x2, width));
                if left < right {
                    row[left..right].fill(0.0);
                }
            }
        }
        Some(View {
            width,
            height,
            shapes,
            colour,
            clear,
        })
    }

    /// `whole` for the photo that is asked about: nothing on it is left out,
    /// what stands on it is the question.
    fn spectra(&self, whole: bool) -> Spectra {
        let mut turned = Vec::new();
        let mut of = |value: &dyn Fn(usize) -> f32| {
            let mut room = vec![Complex::default(); ROOM.0 * ROOM.1];
            for y in 0..self.height {
                for x in 0..self.width {
                    room[y * ROOM.0 + x].re = value(y * self.width + x);
                }
            }
            there(room, &mut turned)
        };
        let clear = |at: usize| if whole { 1.0 } else { self.clear[at] };
        Spectra {
            value: of(&|at| self.shapes[at] * clear(at)),
            weight: of(&clear),
            square: of(&|at| self.shapes[at] * self.shapes[at] * clear(at)),
        }
    }
}

/// How `other` is to be moved to lie over the photo, if they are the same view
/// at all.
fn shift(asked: &Asked, other: &View) -> Option<Shift> {
    let (view, of) = (&asked.view, &asked.spectra);
    let by = other.spectra(false);
    // Two sums that are real come back from one transform, one as its real and
    // one as its other part.
    let both = |a: (&[Complex<f32>], &[Complex<f32>]), b: (&[Complex<f32>], &[Complex<f32>])| {
        let other_part = Complex::new(0.0f32, 1.0);
        let product =
            a.0.iter()
                .zip(a.1)
                .zip(b.0.iter().zip(b.1))
                .map(|((a, by_a), (b, by_b))| a * by_a.conj() + other_part * (b * by_b.conj()))
                .collect();
        back(product)
    };
    let count_and_products = both((&of.weight, &by.weight), (&of.value, &by.value));
    let sums = both((&of.value, &by.weight), (&of.weight, &by.value));
    let squares = both((&of.square, &by.weight), (&of.weight, &by.square));
    let least = OVERLAP * (view.width * view.height) as f32;
    let mut best = (ALIKE, None);
    for (at, count_and_product) in count_and_products.iter().enumerate() {
        let count = count_and_product.re.round();
        if count <= least {
            continue;
        }
        let (own, others) = (sums[at].re, sums[at].im);
        let spread = (squares[at].re - own * own / count).max(0.0)
            * (squares[at].im - others * others / count).max(0.0);
        let spread = spread.sqrt();
        if spread <= 1e-3 {
            continue;
        }
        let alike = (count_and_product.im - own * others / count) / spread;
        if alike > best.0 {
            // The far half of the room is the way back.
            let signed = |at: usize, room: usize| {
                if at > room / 2 {
                    at as isize - room as isize
                } else {
                    at as isize
                }
            };
            best = (
                alike,
                Some(Shift {
                    x: signed(at % ROOM.0, ROOM.0),
                    y: signed(at / ROOM.0, ROOM.1),
                }),
            );
        }
    }
    best.1
}

/// One tile's place.
#[derive(Clone, Copy)]
struct Place {
    x: usize,
    y: usize,
}

impl View {
    /// The tile whose corner is at `x`, `y`, if all of it is on the photo.
    fn place(&self, x: isize, y: isize) -> Option<Place> {
        let tile = TILE as isize;
        (x >= 0 && y >= 0 && x + tile <= self.width as isize && y + tile <= self.height as isize)
            .then_some(Place {
                x: x as usize,
                y: y as usize,
            })
    }

    fn rows(&self, at: Place) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
        (at.y..at.y + TILE).map(move |y| {
            let from = y * self.width + at.x;
            from..from + TILE
        })
    }

    fn mean_clear(&self, at: Place) -> f32 {
        let sum: f32 = self
            .rows(at)
            .map(|row| self.clear[row].iter().sum::<f32>())
            .sum();
        sum / (TILE * TILE) as f32
    }

    /// The tile's colour, and how much its brightness changes over it.
    fn paint(&self, at: Place) -> ([f32; 3], f32) {
        let count = (TILE * TILE) as f32;
        let (mut mean, mut bright, mut squares) = ([0.0f32; 3], 0.0f32, 0.0f32);
        for row in self.rows(at) {
            for pixel in &self.colour[row] {
                for (sum, value) in mean.iter_mut().zip(pixel) {
                    *sum += value;
                }
                let value = pixel.iter().sum::<f32>() / 3.0;
                bright += value;
                squares += value * value;
            }
        }
        let spread = (squares / count - (bright / count) * (bright / count)).max(0.0);
        (mean.map(|sum| sum / count), spread.sqrt())
    }

    /// How alike the shapes of this tile are to the ones about `at` on `other`,
    /// up to `reach` pixels off it.
    fn tile_alike(&self, tile: Place, other: &View, at: Place, reach: isize) -> f32 {
        let standard = |view: &View, at: Place| {
            let mut values = [0.0f32; TILE * TILE];
            for (row, out) in view.rows(at).zip(values.as_chunks_mut::<TILE>().0) {
                out.copy_from_slice(&view.shapes[row]);
            }
            let mean = values.iter().sum::<f32>() / values.len() as f32;
            values.iter_mut().for_each(|value| *value -= mean);
            let strength: f32 = values.iter().map(|value| value * value).sum();
            (values, strength)
        };
        let (own, strength) = standard(self, tile);
        let mut best = -1.0f32;
        for y in -reach..=reach {
            for x in -reach..=reach {
                let Some(place) = other.place(at.x as isize + x, at.y as isize + y) else {
                    continue;
                };
                let (others, theirs) = standard(other, place);
                let spread = (strength * theirs).sqrt();
                let alike = if spread > 1e-3 {
                    own.iter().zip(&others).map(|(a, b)| a * b).sum::<f32>() / spread
                } else {
                    0.0
                };
                best = best.max(alike);
            }
        }
        best
    }
}

fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max)
}

/// How much brighter the photo is than `other` where they lie over each other.
fn brighter(photo: &View, other: &View, by: Shift) -> Option<f32> {
    let mut shares = Vec::new();
    for y in 0..photo.height {
        let there = y as isize - by.y;
        if there < 0 || there >= other.height as isize {
            continue;
        }
        for x in 0..photo.width {
            let across = x as isize - by.x;
            if across < 0 || across >= other.width as isize {
                continue;
            }
            let at = there as usize * other.width + across as usize;
            if other.clear[at] > 0.5 {
                let light = |colour: &[f32; 3]| colour.iter().sum::<f32>() + 30.0;
                shares.push(light(&photo.colour[y * photo.width + x]) / light(&other.colour[at]));
            }
        }
    }
    if shares.len() < 200 {
        return None;
    }
    let middle = shares.len() / 2;
    let (_, share, _) = shares.select_nth_unstable_by(middle, f32::total_cmp);
    Some(*share)
}

/// What the photos compared so far say about each tile of one photo.
#[derive(Debug, Clone, Default)]
struct Tile {
    /// They show the place...
    seen: u16,
    /// ...and it looks the same there.
    same: u16,
    /// The place is on one of them, behind a subject or not.
    covered: bool,
    /// What is there is the subject that stands there in the other.
    subject: bool,
}

/// The photo that is asked about.
pub struct Asked {
    view: View,
    spectra: Spectra,
}

impl Asked {
    pub fn new(view: View) -> Asked {
        Asked {
            spectra: view.spectra(true),
            view,
        }
    }
}

/// What the photos laid over one so far say about it. It is small, so an album
/// can keep one for each photo it asks about.
#[derive(Debug, Clone, Default)]
pub struct Likeness {
    tiles: Vec<Tile>,
    across: usize,
    used: usize,
}

impl Likeness {
    /// How many of the photos it was compared with show the same view.
    pub fn used(&self) -> usize {
        self.used
    }

    /// Lay `other` over the photo, too. One of something else has no say.
    pub fn compare(&mut self, asked: &Asked, other: &View) {
        let view = &asked.view;
        if (view.width, view.height) != (other.width, other.height) {
            return;
        }
        let Some(by) = shift(asked, other) else {
            return;
        };
        let Some(gain) = brighter(view, other, by) else {
            return;
        };
        self.across = view.width / TILE;
        self.tiles
            .resize(self.across * (view.height / TILE), Tile::default());
        // `Some(true)`: seen and the same.
        let mut found: Vec<(Option<bool>, bool, bool)> = Vec::with_capacity(self.tiles.len());
        for at in 0..self.tiles.len() {
            let tile = Place {
                x: at % self.across * TILE,
                y: at / self.across * TILE,
            };
            let place = other.place(tile.x as isize - by.x, tile.y as isize - by.y);
            let Some(place) = place else {
                found.push((None, false, false));
                continue;
            };
            let clear = other.mean_clear(place);
            let (own, own_spread) = view.paint(tile);
            let (others, their_spread) = other.paint(place);
            if clear < 0.999 {
                let subject = clear < 0.6
                    && apart(own, others) < SUBJECT_COLOUR
                    && view.tile_alike(tile, other, place, SUBJECT_REACH) > TILE_ALIKE;
                found.push((None, true, subject));
                continue;
            }
            let same = apart(own, others.map(|value| value * gain)) <= COLOUR
                && ((own_spread < PLAIN && their_spread < PLAIN)
                    || view.tile_alike(tile, other, place, 1) > TILE_ALIKE);
            found.push((Some(same), true, false));
        }
        let seen = found.iter().filter(|(seen, ..)| seen.is_some()).count();
        let same = found
            .iter()
            .filter(|(seen, ..)| *seen == Some(true))
            .count();
        if (seen as f32) < SAY * self.tiles.len() as f32 || (same as f32) < AGREES * seen as f32 {
            return;
        }
        for (tile, (seen, covered, subject)) in self.tiles.iter_mut().zip(found) {
            tile.seen += u16::from(seen.is_some());
            tile.same += u16::from(seen == Some(true));
            tile.covered |= covered;
            tile.subject |= subject;
        }
        self.used += 1;
    }

    /// The size of the largest patch of touching tiles that `left_over` names.
    fn largest(&self, left_over: impl Fn(&Tile) -> bool) -> usize {
        let mut open: Vec<bool> = self.tiles.iter().map(left_over).collect();
        let mut largest = 0;
        for start in 0..open.len() {
            let mut next = Vec::new();
            if std::mem::take(&mut open[start]) {
                next.push(start);
            }
            let mut size = 0;
            while let Some(at) = next.pop() {
                size += 1;
                let (x, y) = (at % self.across, at / self.across);
                let sides = [
                    (x > 0).then(|| at - 1),
                    (x + 1 < self.across).then(|| at + 1),
                    (y > 0).then(|| at - self.across),
                    (at + self.across < open.len()).then(|| at + self.across),
                ];
                for side in sides.into_iter().flatten() {
                    if std::mem::take(&mut open[side]) {
                        next.push(side);
                    }
                }
            }
            largest = largest.max(size);
        }
        largest
    }

    /// Nothing is in the photo that is not behind the subjects of the others.
    /// False while none of them showed its view.
    pub fn nothing_new(&self) -> bool {
        if self.used == 0 {
            return false;
        }
        // At least half of the photos that show the place agree.
        let explained = |tile: &Tile| tile.same > 0 && 2 * tile.same >= tile.seen;
        let hidden = |tile: &Tile| tile.covered && tile.seen == 0;
        let count = self.tiles.iter().filter(|tile| explained(tile)).count();
        count as f32 >= EXPLAINED * self.tiles.len() as f32
            && self.largest(|tile| {
                (tile.seen > 0 && !explained(tile)) || (hidden(tile) && tile.subject)
            }) <= ODD
            && self.largest(hidden) <= HIDDEN
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stretch of fence, trees and grass, wider than any one photo of it.
    /// `at` is where the photo's left edge stands, and `car` puts one on it.
    fn corner(at: i64, light: f64, car: Option<(i64, [u8; 3])>) -> Rgb {
        let (width, height) = (420usize, 280usize);
        let noise = |x: i64, y: i64, size: i64| {
            let (x, y) = (x.div_euclid(size), y.div_euclid(size));
            let mut n = (x.wrapping_mul(374_761_393)).wrapping_add(y.wrapping_mul(668_265_263));
            n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
            ((n ^ (n >> 16)) & 255) as f64
        };
        let mut data = Vec::with_capacity(width * height * 3);
        for y in 0..height as i64 {
            for x in 0..width as i64 {
                let along = x + at;
                let mut colour = if y < 110 {
                    // Trees.
                    let leaf = 0.5 * noise(along, y, 12) + 0.3 * noise(along + 5, y, 30);
                    [30.0 + 0.3 * leaf, 50.0 + 0.5 * leaf, 30.0 + 0.2 * leaf]
                } else if y < 160 {
                    // A wall of tyres and signs.
                    let sign = if noise(along, 0, 46) > 120.0 {
                        200.0
                    } else {
                        60.0
                    };
                    [sign, 0.8 * sign, 0.3 * sign + noise(along, y, 9) * 0.3]
                } else {
                    let grass = noise(along, y, 14) * 0.25;
                    [90.0 + grass, 120.0 + grass, 50.0 + grass]
                };
                if let Some((left, paint)) = car {
                    if (left..left + 110).contains(&x) && (130..190).contains(&y) {
                        let door = noise(x - left, y, 18) * 0.2;
                        colour = paint.map(|value| f64::from(value) * 0.8 + door);
                    }
                }
                data.extend(colour.map(|value| (value * light).clamp(0.0, 255.0) as u8));
            }
        }
        Rgb::new(width, height, data)
    }

    /// The box of a car at `left`, in fractions of the photo.
    fn boxed(left: i64) -> [f64; 4] {
        let left = left as f64;
        [
            left / 420.0,
            130.0 / 280.0,
            (left + 110.0) / 420.0,
            190.0 / 280.0,
        ]
    }

    fn with_car(at: i64, light: f64, left: i64) -> View {
        let photo = corner(at, light, Some((left, [220, 40, 40])));
        View::new(&photo, &[boxed(left)]).unwrap()
    }

    fn asked(photo: &Rgb, others: &[View]) -> Likeness {
        let photo = Asked::new(View::new(photo, &[]).unwrap());
        let mut likeness = Likeness::default();
        for other in others {
            likeness.compare(&photo, other);
        }
        likeness
    }

    fn others() -> Vec<View> {
        vec![
            with_car(20, 1.0, 40),
            with_car(-15, 1.1, 170),
            with_car(5, 0.9, 260),
        ]
    }

    #[test]
    fn a_corner_without_its_car_has_nothing_new() {
        let likeness = asked(&corner(0, 1.0, None), &others());
        assert_eq!(likeness.used(), 3);
        assert!(likeness.nothing_new());
    }

    #[test]
    fn a_car_nobody_found_is_something_new() {
        for left in [30, 150, 290] {
            let photo = corner(0, 1.0, Some((left, [40, 80, 210])));
            let likeness = asked(&photo, &others());
            assert!(likeness.used() >= 2);
            assert!(!likeness.nothing_new(), "a car at {left}");
        }
    }

    #[test]
    fn the_same_car_standing_there_in_every_photo_is_not_the_view() {
        let still: Vec<View> = (0..3).map(|n| with_car(4 * n, 1.0, 150)).collect();
        let photo = corner(2, 1.0, Some((152, [220, 40, 40])));
        assert!(!asked(&photo, &still).nothing_new());
    }

    #[test]
    fn another_place_says_nothing() {
        let elsewhere: Vec<View> = (1..4).map(|n| with_car(4_000 * n, 1.0, 150)).collect();
        let likeness = asked(&corner(0, 1.0, None), &elsewhere);
        assert_eq!(likeness.used(), 0);
        assert!(!likeness.nothing_new());
        assert!(
            !asked(&corner(0, 1.0, None), &[]).nothing_new(),
            "nothing to go by"
        );
    }

    #[test]
    fn a_view_only_partly_known_is_not_called() {
        let aside: Vec<View> = (0..3).map(|n| with_car(190 + n, 1.0, 40)).collect();
        assert!(!asked(&corner(0, 1.0, None), &aside).nothing_new());
    }

    #[test]
    fn the_shift_is_the_way_the_camera_turned() {
        let photo = Asked::new(View::new(&corner(0, 1.0, None), &[]).unwrap());
        // 35 pixels of 420 are 10 of 120, 21 the other way are 6.
        for (at, x) in [(35, 10), (-21, -6), (0, 0)] {
            let found = shift(&photo, &with_car(at, 1.0, 260));
            assert_eq!(found, Some(Shift { x, y: 0 }), "turned by {at}");
        }
    }

    #[test]
    fn an_upright_photo_is_only_compared_with_upright_ones() {
        let upright = || View::new(&corner(0, 1.0, None).orient(6), &[]).unwrap();
        let photo = Asked::new(upright());
        let mut likeness = Likeness::default();
        likeness.compare(&photo, &with_car(0, 1.0, 40));
        assert_eq!(likeness.used(), 0);
        likeness.compare(&photo, &upright());
        assert_eq!(likeness.used(), 1);
    }
}
