//! The loupe demo page (`--page loupe-demo`): the filmstrip and the loupe
//! over a handful of mock frames, and the controller that keeps the zoom
//! state, the box overlay and the strip's scroll in step.
//!
//! The arithmetic is not here: `conrod_view::zoom` fits, clamps and zooms,
//! `conrod_view::strip` places and reveals the cells, `conrod_view::viewer`
//! reads the AF area. This module owns the state those functions are called
//! with and the Slint properties they are written to.
//!
//! The window's callbacks write the state; `apply` is the one place that
//! reads it back into `LoupeState`, so a wheel tick and a filmstrip click
//! cannot disagree about where the picture is.
//!
//! Pictures come from the services in `crate::images`: thumbnails for the
//! filmstrip and `PreviewService` for the stage, their deliveries marshalled to
//! the event loop where a `slint::Image` may be made. The stage shows the
//! picture made to fit it, and the photo's own pixels once a zoom needs more
//! (`settle_picture`); the frames a step away are made ready (`look_ahead`).
//! The service handles are returned in [`Services`] and held by `main` for the
//! window's life.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use conrod_view::review::box_of;
use conrod_view::review_types::ReviewDetection;
use conrod_view::strip;
use conrod_view::types::Frame as ReviewFrame;
use conrod_view::viewer::af_box;
use conrod_view::zoom::{self, clamp_pan, fit_scale_and_size, focus_view, View, ZoomToPoint};

use crate::color::monitor::MonitorProfile;
use crate::color::ColorState;
use crate::idle::Idle;
use crate::images::mock::Library;
use crate::images::preview::{PreviewService, PreviewSettings};
use crate::images::thumbs::{ThumbEvent, ThumbService, ThumbSettings, MARGIN, PREFETCH, VISIBLE};
use crate::images::Picture;
use crate::{App, FilmFrame, LoupeBox, LoupeState, StripPlace};

/// The first mock frame id: the same numbering the mock engine uses.
const FIRST_ID: i64 = 1000;
/// The most frames the demo paints: every frame is three JPEGs on disk, and
/// the loupe only needs a burst's worth. `--frames` beyond this is cut.
const MOST_FRAMES: usize = 64;
/// How long the stage stays on a photo before its own pixels are made, for the
/// zoom that may come next.
const REST: std::time::Duration = std::time::Duration::from_millis(400);
/// What the strip's panel keeps for itself: the compact head line, the
/// bottom pad and scrollbar, and the cell's ring, gap and 10 px star row. A
/// picture sized from more than the panel leaves had its star row cut at the
/// window's bottom edge.
const STRIP_CHROME: f32 = 36.0;

/// The services the window keeps alive: dropping them stops their threads.
pub struct Services {
    _thumbs: Arc<ThumbService>,
    _preview: Arc<PreviewService>,
}

impl Services {
    /// Stop and join both decoders, as the window's teardown does before
    /// the engine goes. A plain drop only closes them: the live state in
    /// the thread-local below holds the same services, and its late drop
    /// must not join.
    pub fn shutdown(&self) {
        self._thumbs.shutdown();
        self._preview.shutdown();
    }
}

/// The zoom state of the stage: the photo's fit size, its own size, the
/// scale that shows it at 1:1, and the view in hand.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Zoom {
    pub(crate) stage: (f64, f64),
    /// The photo's size at scale 1: fit-contained in the stage, never
    /// enlarged past the photo's own pixels.
    pub(crate) image: (f64, f64),
    /// The photo's own size.
    pub(crate) natural: (f64, f64),
    pub(crate) scale1to1: f64,
    pub(crate) view: View,
}

/// The photo's fit size inside `stage` and the scale that shows it at its
/// own pixels. `conrod_view::zoom::fit_scale_and_size` fills the stage with
/// the photo's shape; a photo smaller than the stage is held at its own size
/// instead, so Fit never enlarges (the plan's rule, and `effective`'s).
fn fit(stage: (f64, f64), natural: (f64, f64)) -> ((f64, f64), f64) {
    let fitted = fit_scale_and_size(stage.0, stage.1, natural.0, natural.1);
    let shrink =
        if natural.0 > 0.0 && natural.1 > 0.0 && fitted.image_w > 0.0 && fitted.image_h > 0.0 {
            (natural.0 / fitted.image_w)
                .min(natural.1 / fitted.image_h)
                .min(1.0)
        } else {
            1.0
        };
    let image = (fitted.image_w * shrink, fitted.image_h * shrink);
    let scale1to1 = if image.0 > 0.0 {
        (natural.0 / image.0).max(1.0)
    } else {
        1.0
    };
    (image, scale1to1)
}

impl Zoom {
    pub(crate) fn new(stage: (f64, f64), natural: (f64, f64)) -> Zoom {
        let (image, scale1to1) = fit(stage, natural);
        Zoom {
            stage,
            image,
            natural,
            scale1to1,
            view: View::identity(),
        }
    }

    /// A new frame in its own shape. A stage at fit stays at fit; a zoom keeps
    /// its share of the photo's own pixels, with `at` (fractions of the new
    /// photo) in the middle.
    pub(crate) fn rephoto(&mut self, natural: (f64, f64), at: (f64, f64)) {
        let share = (self.view.scale > 1.02).then(|| self.view.scale / self.scale1to1);
        self.natural = natural;
        self.view = View::identity();
        let (image, scale1to1) = fit(self.stage, natural);
        self.image = image;
        self.scale1to1 = scale1to1;
        let Some(share) = share else { return };
        let scale = (share * scale1to1).clamp(1.0, self.max_scale());
        if scale <= 1.02 {
            return;
        }
        let place = |at: f64, image: f64, stage: f64| {
            clamp_pan((0.5 - at) * image * scale, scale, image, stage)
        };
        self.view.scale = scale;
        self.view.x = place(at.0, self.image.0, self.stage.0);
        self.view.y = place(at.1, self.image.1, self.stage.1);
    }

    /// The point of the photo in the middle of the stage, in fractions.
    pub(crate) fn middle(&self) -> (f64, f64) {
        let across = (self.image.0 * self.view.scale).max(1.0);
        let down = (self.image.1 * self.view.scale).max(1.0);
        (0.5 - self.view.x / across, 0.5 - self.view.y / down)
    }

    /// The stage changed size: a fit stays a fit, a zoom keeps its scale
    /// but is held inside the new stage.
    pub(crate) fn resize(&mut self, stage: (f64, f64)) {
        let was_fit = self.view.scale <= 1.02;
        self.stage = stage;
        let (image, scale1to1) = fit(stage, self.natural);
        self.image = image;
        self.scale1to1 = scale1to1;
        if was_fit {
            self.view = View::identity();
        } else {
            self.view.x = clamp_pan(self.view.x, self.view.scale, self.image.0, self.stage.0);
            self.view.y = clamp_pan(self.view.y, self.view.scale, self.image.1, self.stage.1);
        }
    }

    pub(crate) fn max_scale(&self) -> f64 {
        (16.0f64).max(self.scale1to1 * 4.0)
    }

    /// The picture's place in the stage: x, y, width, height.
    pub(crate) fn rect(&self) -> (f64, f64, f64, f64) {
        let (w, h) = (
            self.image.0 * self.view.scale,
            self.image.1 * self.view.scale,
        );
        (
            self.stage.0 / 2.0 - w / 2.0 + self.view.x,
            self.stage.1 / 2.0 - h / 2.0 + self.view.y,
            w,
            h,
        )
    }

    /// A fractional box of the photo (x1, y1, x2, y2 of 0..1), in stage
    /// pixels.
    pub(crate) fn box_rect(&self, box_: [f64; 4]) -> (f64, f64, f64, f64) {
        let (x1, y1) = self.on_stage((box_[0], box_[1]));
        let (x2, y2) = self.on_stage((box_[2], box_[3]));
        (x1, y1, x2 - x1, y2 - y1)
    }

    /// Where a point of the photo (fractions of it) sits in the stage.
    fn on_stage(&self, at: (f64, f64)) -> (f64, f64) {
        (
            self.stage.0 / 2.0 + self.view.x + (at.0 - 0.5) * self.image.0 * self.view.scale,
            self.stage.1 / 2.0 + self.view.y + (at.1 - 0.5) * self.image.1 * self.view.scale,
        )
    }

    /// The point of the photo under a stage point, in fractions. The tests
    /// read a zoom back through it.
    #[cfg(test)]
    fn under(&self, at: (f64, f64)) -> (f64, f64) {
        let w = self.image.0 * self.view.scale;
        let h = self.image.1 * self.view.scale;
        (
            (at.0 - self.stage.0 / 2.0 - self.view.x) / w + 0.5,
            (at.1 - self.stage.1 / 2.0 - self.view.y) / h + 0.5,
        )
    }

    pub(crate) fn reset(&mut self) {
        self.view = View::identity();
    }

    /// Ask for `asked` scale, about `at` (stage pixels): a click puts the
    /// point in the middle, a wheel keeps it under the cursor.
    pub(crate) fn zoom_to(&mut self, asked: f64, at: Option<(f64, f64)>, centre: bool) {
        let scale = asked.clamp(1.0, self.max_scale());
        if scale <= 1.01 {
            self.reset();
            return;
        }
        let (offset_x, offset_y) = match at {
            Some((x, y)) => (Some(x - self.stage.0 / 2.0), Some(y - self.stage.1 / 2.0)),
            None => (None, None),
        };
        self.view = zoom::zoom_to_point(ZoomToPoint {
            offset_x,
            offset_y,
            view: self.view,
            scale,
            image_w: self.image.0,
            image_h: self.image.1,
            container_w: self.stage.0,
            container_h: self.stage.1,
            centre,
        });
    }

    pub(crate) fn zoom_factor(&mut self, factor: f64, at: (f64, f64)) {
        self.zoom_to(self.view.scale * factor, Some(at), false);
    }

    pub(crate) fn step(&mut self, dir: i32) {
        let factor = if dir > 0 { 1.3 } else { 1.0 / 1.3 };
        self.zoom_to(self.view.scale * factor, None, false);
    }

    pub(crate) fn preset(&mut self, name: &str) {
        match name {
            "fit" => self.reset(),
            "1:1" => self.zoom_to(self.scale1to1, None, false),
            "2:1" => self.zoom_to(self.scale1to1 * 2.0, None, false),
            other => {
                if let Ok(scale) = other.parse::<f64>() {
                    self.zoom_to(scale, None, false);
                }
            }
        }
    }

    /// A click: Fit goes to 1:1 about the point, anything past it goes back.
    pub(crate) fn toggle(&mut self, at: (f64, f64)) {
        if self.view.scale > 1.05 {
            self.reset();
        } else {
            self.zoom_to(self.scale1to1, Some(at), true);
        }
    }

    /// A double-click: Fit -> 1:1, any zoom -> Fit. Each click of the pair has
    /// already toggled, so this reads the state it lands on, not a count.
    pub(crate) fn double_click(&mut self, at: (f64, f64)) {
        if self.view.scale <= 1.05 {
            self.zoom_to(self.scale1to1, Some(at), true);
        } else {
            self.reset();
        }
    }

    /// A drag of the picture: the offset moves by the pointer, held to the
    /// photo's edges.
    pub(crate) fn pan(&mut self, dx: f64, dy: f64) {
        if self.view.scale <= 1.01 {
            return;
        }
        self.view.x = clamp_pan(
            self.view.x + dx,
            self.view.scale,
            self.image.0,
            self.stage.0,
        );
        self.view.y = clamp_pan(
            self.view.y + dy,
            self.view.scale,
            self.image.1,
            self.stage.1,
        );
    }

    /// Put a fractional box of the photo in the middle.
    pub(crate) fn focus_box(&mut self, box_: [f64; 4]) {
        self.view = focus_view(
            box_,
            self.stage.0,
            self.stage.1,
            self.image.0,
            self.image.1,
            self.scale1to1,
        );
    }
}

/// One frame of the strip, in the order the filmstrip walks: the demo's mock
/// ids, or the Review page's visible frames handed over by `feed`.
#[derive(Debug, Clone)]
pub struct FrameRow {
    pub id: i64,
    pub name: String,
    pub view: PathBuf,
    pub thumb: PathBuf,
    /// Height over width, as the strip's layout takes it.
    pub aspect: f32,
    pub width: f64,
    pub height: f64,
    pub stars: i32,
    pub kept: bool,
    pub picked: bool,
    pub culled: bool,
    pub rank: i32,
    /// The frame's detection boxes, in the photo's fractions.
    pub boxes: Vec<BoxSpec>,
    /// The camera's autofocus area, in the photo's fractions.
    pub af: Option<[f64; 4]>,
    /// The burst this frame belongs to: its 1-based number in the album and
    /// how many bursts there are. One burst's strip names it; an album-wide
    /// strip does not pretend the frames are one burst.
    pub burst: Option<(i64, i64)>,
    /// The frame its burst's card on the wall shows, and its folded cell in the
    /// strip.
    pub cover: bool,
    /// Lightroom rating-driven colour label tint (transparent for none).
    pub label_color: slint::Color,
}

/// The strip's aspect for a frame: height over width, 3:2 on its side when
/// the payload carries no size.
pub fn aspect_of(width: f64, height: f64) -> f32 {
    if width > 0.0 && height > 0.0 && height.is_finite() && width.is_finite() {
        (height / width) as f32
    } else {
        conrod_view::grid::UNKNOWN_ASPECT
    }
}

/// A detection box of the selected frame: its identity, what it read, and
/// where it is as fractions of the photo.
#[derive(Debug, Clone)]
pub(crate) struct BoxSpec {
    pub(crate) id: i64,
    pub(crate) label: String,
    pub(crate) frac: [f64; 4],
}

/// Where the middle of a zoom goes on the next photo: the same place on the
/// subject it was on, which has moved in the frame since, else the same place
/// in the frame.
fn follow(at: (f64, f64), from: &[BoxSpec], to: &[BoxSpec]) -> (f64, f64) {
    /// How far off its box a view still counts as on the subject.
    const BESIDE: f64 = 0.15;
    let on = |spec: &BoxSpec| {
        let [x1, y1, x2, y2] = spec.frac;
        let (dx, dy) = ((x2 - x1) * BESIDE, (y2 - y1) * BESIDE);
        (x1 - dx..=x2 + dx).contains(&at.0) && (y1 - dy..=y2 + dy).contains(&at.1)
    };
    let area = |spec: &BoxSpec| {
        let [x1, y1, x2, y2] = spec.frac;
        (x2 - x1) * (y2 - y1)
    };
    // The car, and not the plate on it.
    let subject = from
        .iter()
        .enumerate()
        .filter(|(_, spec)| on(spec))
        .max_by(|a, b| area(a.1).total_cmp(&area(b.1)));
    let Some((index, subject)) = subject else {
        return at;
    };
    let same = to
        .iter()
        .find(|spec| spec.label == subject.label)
        .or_else(|| to.first().filter(|_| index == 0));
    let Some(same) = same else {
        return at;
    };
    let carry = |at: f64, side: usize| {
        let (a, b) = (subject.frac[side], subject.frac[side + 2]);
        let (c, d) = (same.frac[side], same.frac[side + 2]);
        c + (at - a) / (b - a).max(1e-6) * (d - c)
    };
    (carry(at.0, 0), carry(at.1, 1))
}

/// The long edge the fit picture is made at for a stage: what it can show of
/// any photo, rounded up so a drag of the window's edge does not ask for every
/// size on the way.
fn fit_px(stage: (f64, f64), scale_factor: f32) -> u32 {
    let need = stage.0.min(stage.1 * 1.6).max(stage.1) * f64::from(scale_factor);
    [1280u32, 1600, 1920, 2240, 2560, 3200, 3840]
        .into_iter()
        .find(|&px| f64::from(px) >= need)
        .unwrap_or(5120)
}

fn long(size: (f64, f64)) -> f64 {
    size.0.max(size.1)
}

/// The whole demo's state. Plain data and service-free, so a callback that
/// must be `Send` (the preview's) can hold it behind a lock.
struct Inner {
    frames: Vec<FrameRow>,
    selected: usize,
    /// The last step went to a later frame, so the later ones are next.
    forward: bool,
    zoom: Zoom,
    boxes: Vec<BoxSpec>,
    af: Option<[f64; 4]>,
    show_boxes: bool,
    show_labels: bool,
    /// -1 for none, else the box the F key is on.
    focus: i32,
    strip: strip::Layout,
    strip_range: std::ops::Range<usize>,
    /// The album index of each cell of the strip.
    strip_indices: Vec<usize>,
    /// The wall stacks bursts, so the strip does: every burst is one cell but
    /// the one on the stage, which shows all its frames.
    folds: bool,
    strip_photo: f32,
    strip_view: f32,
    /// The Flickable's content offset, negative when scrolled along.
    strip_x: f32,
    strip_shape: i32,
    strip_hidden: bool,
    strip_height: f32,
    /// The stage has been laid out once: the strip takes its default from
    /// the window's width then, and only clamps after.
    sized: bool,
    /// A zoom named on the command line, applied once the stage is known.
    preset: Option<String>,
    /// What the stage shows now: the frame, and whether it is the photo at its
    /// own size or the picture made to fit.
    shown: Option<(i64, bool)>,
    /// The long edge of the fit picture that landed; 0 before it has.
    fit_long: u32,
    /// The frame whose picture was asked for and has not landed yet. A
    /// same-frame re-entry must neither ask again while this stands nor
    /// mistake "selected" for "shown" while it does (see `show_frame`).
    opening: Option<i64>,
    /// The fingerprint of the rows last fed in: a feed rebuilds only when it
    /// moves, so a publish on every key press costs one scan.
    signature: u64,
    /// The thumbnail scroll epoch: a new feed cancels the queued asks of the
    /// frame list it replaced.
    generation: u64,
}

impl Inner {
    /// Where a press zooms, in stage pixels: at the pointer, or for a key with
    /// the pointer elsewhere (below 0) in the middle of the frame's first box,
    /// its subject, else of the stage.
    fn zoom_point(&self, x: f64, y: f64) -> (f64, f64) {
        if x >= 0.0 {
            return (x, y);
        }
        let middle = [0.0, 0.0, 1.0, 1.0];
        let subject = self.boxes.first().map_or(middle, |subject| subject.frac);
        let (left, top, width, height) = self.zoom.box_rect(subject);
        (left + width / 2.0, top + height / 2.0)
    }

    /// Whether the stage draws the photo larger than its fit picture is, with
    /// more pixels of it to be had.
    fn past_fit(&self, scale_factor: f32) -> bool {
        let scale = self.zoom.view.scale;
        if self.fit_long == 0 {
            return scale > 1.02;
        }
        let fit = f64::from(self.fit_long);
        let drawn = long(self.zoom.image) * scale * f64::from(scale_factor);
        fit < long(self.zoom.natural) && drawn > fit * 1.05
    }

    /// The burst on the stage, where the strip folds the others.
    fn open_burst(&self) -> Option<i64> {
        let burst = self.frames.get(self.selected)?.burst?;
        self.folds.then_some(burst.0)
    }
}

/// The state shared by the window's callbacks and the decoders' deliveries.
type Shared = Arc<Mutex<Inner>>;

fn lock(shared: &Shared) -> MutexGuard<'_, Inner> {
    shared.lock().unwrap_or_else(|error| error.into_inner())
}

/// The demo's frame rows: `count` mock ids from [`FIRST_ID`], a burst's worth
/// of marks and shapes.
pub(crate) fn rows(library: &Library, count: usize) -> Vec<FrameRow> {
    (0..count)
        .map(|i| {
            let id = FIRST_ID + i as i64;
            let row = FrameRow {
                id,
                name: format!("{}{id}.CR3", crate::bridge::mock::FIXTURE_FRAME_PREFIX),
                view: PathBuf::from(library.view(id)),
                thumb: PathBuf::from(library.thumb(id)),
                aspect: aspect_of(3000.0, 2000.0),
                width: 3000.0,
                height: 2000.0,
                stars: ((i * 3) % 6) as i32,
                kept: i % 4 == 1,
                picked: i % 8 == 1,
                // The demo opens on a rejected frame, as the viewer
                // baseline does, so its decision pill shows at once.
                culled: i % 4 == 2 || i == 0,
                rank: if i % 5 == 0 { (i % 3) as i32 + 1 } else { 0 },
                boxes: Vec::new(),
                af: None,
                // Five to a burst, as the mock album's bursts run: a 40-frame
                // demo is eight bursts, not one tile that holds them all.
                burst: Some((i as i64 / 5 + 1, (count as i64 + 4) / 5)),
                cover: i % 5 == 1,
                label_color: {
                    let stars = ((i * 3) % 6) as i32;
                    let kept = i % 4 == 1;
                    let culled = i % 4 == 2 || i == 0;
                    let id = if culled {
                        Some("red")
                    } else if kept {
                        Some("blue")
                    } else {
                        match stars {
                            4..=5 => Some("green"),
                            3 => Some("yellow"),
                            1..=2 => Some("red"),
                            _ => None,
                        }
                    };
                    crate::models::rows::label_color(id)
                },
            };
            // The boxes depend on the row's size, so they are made from the
            // finished row rather than inside the literal.
            let mut row = row;
            row.boxes = boxes_for(&row);
            row.af = af_for(&row);
            row
        })
        .collect()
}

/// The selected frame's detection boxes, as the review payload would carry
/// them: full-frame pixels turned into fractions by
/// `conrod_view::review::box_of`. A vehicle with its plate.
pub(crate) fn boxes_for(row: &FrameRow) -> Vec<BoxSpec> {
    let frame = ReviewFrame {
        id: row.id,
        path: row.name.clone(),
        width: Some(row.width as i64),
        height: Some(row.height as i64),
        ..ReviewFrame::default()
    };
    let det = |id: i64, cls: &str, number: Option<&str>, plate: Option<&str>, pixels: [f64; 4]| {
        ReviewDetection {
            id,
            image_id: row.id,
            cls: Some(cls.into()),
            number: number.map(str::to_owned),
            plate: plate.map(str::to_owned),
            x1: Some(pixels[0]),
            y1: Some(pixels[1]),
            x2: Some(pixels[2]),
            y2: Some(pixels[3]),
            ..ReviewDetection::default()
        }
    };
    [
        (
            det(
                1,
                "car",
                Some("1234"),
                None,
                [1050.0, 700.0, 1950.0, 1200.0],
            ),
            "car 1234",
        ),
        (
            det(
                2,
                "plate",
                None,
                Some("AB-12-CD"),
                [1260.0, 1000.0, 1650.0, 1160.0],
            ),
            "plate AB-12-CD",
        ),
    ]
    .into_iter()
    .filter_map(|(detection, label)| {
        Some(BoxSpec {
            id: detection.id,
            label: label.into(),
            frac: box_of(&detection, &frame)?,
        })
    })
    .collect()
}

/// The selected frame's autofocus area, as `conrod_view::viewer` reads it.
pub(crate) fn af_for(row: &FrameRow) -> Option<[f64; 4]> {
    let frame = ReviewFrame {
        id: row.id,
        af_x1: Some(0.38),
        af_y1: Some(0.40),
        af_x2: Some(0.60),
        af_y2: Some(0.65),
        ..ReviewFrame::default()
    };
    af_box(Some(&frame))
}

/// The dashed outline of a box `w` by `h`: segments of `dash` with `gap`
/// between, walking the four sides. Slint's `Path` has no dash array, so the
/// segments are the commands.
pub(crate) fn dashed_box(w: f32, h: f32) -> String {
    const DASH: f32 = 6.0;
    const GAP: f32 = 4.0;
    let mut commands = String::new();
    let mut side = |x0: f32, y0: f32, x1: f32, y1: f32| {
        let (dx, dy) = (x1 - x0, y1 - y0);
        let len = (dx * dx + dy * dy).sqrt();
        if len <= 0.0 {
            return;
        }
        let (ux, uy) = (dx / len, dy / len);
        let mut at = 0.0;
        while at < len {
            let to = (at + DASH).min(len);
            let (ax, ay) = (x0 + ux * at, y0 + uy * at);
            let (bx, by) = (x0 + ux * to, y0 + uy * to);
            commands.push_str(&format!("M {ax} {ay} L {bx} {by} "));
            at += DASH + GAP;
        }
    };
    side(0.0, 0.0, w, 0.0);
    side(w, 0.0, w, h);
    side(w, h, 0.0, h);
    side(0.0, h, 0.0, 0.0);
    commands
}

/// The live loupe of this window: installed once by [`install`], and handed
/// the Review page's frames through [`feed`]. The demo pages use the same
/// state; a `feed` replaces the mock rows with the album's.
#[derive(Clone)]
struct Live {
    shared: Shared,
    preview: Arc<PreviewService>,
    thumbs: Arc<ThumbService>,
}

thread_local! {
    static LIVE: std::cell::RefCell<Option<Live>> = const { std::cell::RefCell::new(None) };
    static STAGE_HOVERED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static STAGE_DRAGGING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Cursor icon for the Loupe stage: magnifying glass `+` at fit (click zooms
/// in), magnifying glass `−` when zoomed (click zooms out), `grabbing` while
/// actively panning, and `default` outside the stage.
fn stage_cursor_icon(
    hover: bool,
    zoomed: bool,
    dragging: bool,
) -> slint::winit_030::winit::window::CursorIcon {
    use slint::winit_030::winit::window::CursorIcon;
    if !hover {
        CursorIcon::Default
    } else if zoomed && dragging {
        CursorIcon::Grabbing
    } else if zoomed {
        CursorIcon::ZoomOut
    } else {
        CursorIcon::ZoomIn
    }
}

/// Apply the Loupe stage's winit cursor. While hovering, dispatch via
/// `invoke_from_event_loop` so it runs right after Slint's own pointer hit-test
/// cursor update; on hover-out, reset synchronously so moving onto an overlaid
/// pill or button still lets Slint's pointer cursor win.
fn apply_stage_cursor(app: &App, hover: bool, zoomed: bool, dragging: bool) {
    use slint::winit_030::WinitWindowAccessor;
    let icon = stage_cursor_icon(hover, zoomed, dragging);
    if !hover {
        let _ = app.window().with_winit_window(|w| w.set_cursor(icon));
        return;
    }
    let weak = app.as_weak();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(app) = weak.upgrade() {
            let _ = app.window().with_winit_window(|w| w.set_cursor(icon));
        }
    });
}

/// Reset the Loupe stage cursor to default when leaving the Loupe view.
pub fn reset_stage_cursor(app: &App) {
    let was_hovered = STAGE_HOVERED.with(|c| c.replace(false));
    STAGE_DRAGGING.with(|c| c.set(false));
    if was_hovered {
        use slint::winit_030::winit::window::CursorIcon;
        use slint::winit_030::WinitWindowAccessor;
        let weak = app.as_weak();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(app) = weak.upgrade() {
                let _ = app
                    .window()
                    .with_winit_window(|w| w.set_cursor(CursorIcon::Default));
            }
        });
    }
}

/// Whether the window is the viewer's explicit QA page (`--page loupe-demo`).
/// Such a page owns its mock burst. Review's body is installed at adoption on
/// every run and publishes its album feed into the same viewer slot; on a demo
/// page that feed used to replace the demo rows and then take the "viewer
/// hidden" branch (the page is not Review's `review` route), clearing the only
/// picture the demo had: a black stage behind the album feed's caption and a
/// black strip.
pub(crate) fn demo_page(app: &App, view: &str) -> bool {
    let page = app.global::<crate::AppState>().get_page();
    match view {
        "loupe" => page == "loupe-demo",
        _ => false,
    }
}

/// Whether a Review subview is the page on screen: a feed still updates the
/// models when it is not, but does not decode pictures nobody sees.
pub(crate) fn viewer_shown(app: &App, view: &str) -> bool {
    app.global::<crate::AppState>().get_page() == "review"
        && app.global::<crate::Shell>().get_review_view().as_str() == view
}

/// A fingerprint of the strip's frames, marks and folding: a feed rebuilds the
/// model only when this changes, so a publish on every key press costs a scan.
pub(crate) fn signature(rows: &[FrameRow], folds: bool) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut add = |value: u64| {
        hash ^= value;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for row in rows {
        add(row.id as u64);
        add(row.stars as u64);
        add(u64::from(row.kept));
        add(u64::from(row.picked));
        add(u64::from(row.culled));
        add(row.rank as u64);
        add(row.burst.map(|(number, _)| number as u64).unwrap_or(0));
        add(row.burst.map(|(_, total)| total as u64).unwrap_or(0));
        add(row.label_color.as_argb_encoded() as u64);
        add(u64::from(row.cover));
    }
    add(rows.len() as u64);
    add(u64::from(folds));
    hash
}

/// The rows of the window's strip, as the strip model draws them. Where the
/// strip folds, each row says how many frames its burst has. As on the wall, a
/// photo without a burst is not marked as the suggested one: there is no choice.
fn frame_model(rows: &[FrameRow], folds: bool) -> Vec<FilmFrame> {
    let mut sizes = std::collections::HashMap::new();
    for row in rows.iter().filter(|row| row.burst.is_some()) {
        *sizes.entry(row.burst).or_insert(0) += 1;
    }
    let size = |row: &FrameRow| sizes.get(&row.burst).copied().unwrap_or(0);
    rows.iter()
        .map(|row| FilmFrame {
            burst: row.burst.map(|(number, _)| number as i32).unwrap_or(0),
            burst_count: if folds { size(row) } else { 0 },
            id: row.id as i32,
            name: row.name.clone().into(),
            image: slint::Image::default(),
            failed: false,
            kept: row.kept && (row.picked || size(row) > 1),
            picked: row.picked,
            culled: row.culled,
            stars: row.stars,
            rank: row.rank,
            label_color: row.label_color,
        })
        .collect()
}

/// Ask for the thumbnails the strip shows, and the margin either side: the
/// review album can be thousands of frames, so a feed never asks for all of
/// them, and a scroll asks for what it brings in. The list is taken under the
/// lock and asked for outside it (a cached picture is delivered on the
/// caller's thread).
fn thumb_requests(inner: &Inner) -> Vec<(i64, PathBuf, u8)> {
    let Some((first, last)) = inner.strip.shown(-inner.strip_x, inner.strip_view.max(1.0)) else {
        return Vec::new();
    };
    let end = inner.strip_indices.len().saturating_sub(1) as i32;
    let mut out = Vec::new();
    for index in (first - 6).max(0)..=(last + 6).min(end) {
        if let Some(row) = inner
            .strip_indices
            .get(index as usize)
            .and_then(|&i| inner.frames.get(i))
        {
            let priority = if index >= first && index <= last {
                VISIBLE
            } else {
                MARGIN
            };
            out.push((row.id, row.thumb.clone(), priority));
        }
    }
    if let Some(row) = inner.frames.get(inner.selected) {
        if !out.iter().any(|(id, _, _)| *id == row.id) {
            out.insert(0, (row.id, row.thumb.clone(), VISIBLE));
        }
    }
    out
}

/// Issue a strip's thumbnail asks at the given scroll epoch.
fn ask_thumbs(thumbs: &ThumbService, requests: Vec<(i64, PathBuf, u8)>, generation: u64, px: u32) {
    for (id, path, priority) in requests {
        // A frame the engine has no thumbnail for yet reads as a blank cell,
        // not as a decode failure on an empty name.
        if path.as_os_str().is_empty() {
            continue;
        }
        thumbs.request(id, path, px, priority, generation);
    }
}

/// The strip's thumbnail size for its picture height.
fn thumb_px(inner: &Inner) -> u32 {
    strip::render_size(inner.strip_photo)
}

/// Hand the Review page's visible frames and current frame to the loupe, and
/// whether the wall stacks them (`folds`). The strip and the stage are rebuilt
/// only when the rows or their marks change; a publish that only moved the
/// selection re-opens one frame. Returns false when the loupe is not installed
/// yet, so the caller does not record the rows as fed and suppress the next
/// real feed.
pub fn feed(app: &App, rows: &[FrameRow], selected: i64, folds: bool) -> bool {
    let Some(live) = LIVE.with(|live| live.borrow().clone()) else {
        return false;
    };
    // The explicit demo page owns its mock burst: Review's adoption feed must
    // not replace it, or the only picture it opened is cleared (see
    // [`demo_page`]). Still report the feed as taken so Review does not retry.
    if demo_page(app, "loupe") {
        return true;
    }
    let wanted = signature(rows, folds);
    let rebuild = {
        let inner = lock(&live.shared);
        inner.signature != wanted
    };
    if !rebuild {
        show_frame(app, &live, selected, false);
        return true;
    }
    // A filter that matches nothing: the strip is empty and the stage has no
    // frame to open (the empty state over the grid names it).
    if rows.is_empty() {
        {
            let mut inner = lock(&live.shared);
            inner.signature = wanted;
            inner.generation += 1;
            inner.frames.clear();
            inner.strip_range = 0..0;
            inner.strip_indices.clear();
            inner.boxes.clear();
            inner.af = None;
            inner.shown = None;
            inner.opening = None;
        }
        let state = app.global::<LoupeState>();
        state.set_frames(ModelRc::new(VecModel::from(Vec::<FilmFrame>::new())));
        state.set_strip_first(0);
        state.set_strip_indices(ModelRc::default());
        state.set_boxes(ModelRc::new(VecModel::from(Vec::<LoupeBox>::new())));
        state.set_picture(slint::Image::default());
        state.set_caption("".into());
        state.set_position("".into());
        state.set_strip_head("".into());
        return true;
    }
    let shown = viewer_shown(app, "loupe");
    let stays = {
        let mut inner = lock(&live.shared);
        inner.signature = wanted;
        inner.generation += 1;
        inner.folds = folds;
        inner.frames = rows.to_vec();
        inner.strip_photo = inner.strip_photo.max(40.0);
        inner.selected = rows
            .iter()
            .position(|row| row.id == selected)
            .unwrap_or(inner.selected.min(rows.len().saturating_sub(1)));
        let row = rows[inner.selected].clone();
        // A mark on the frame on the stage is no reason to load it again, nor
        // to take the person out of a zoom.
        let stays = shown && !frame_needs_open(inner.shown, inner.opening, row.id);
        if stays {
            inner.boxes = row.boxes;
            inner.af = row.af;
            if inner.focus >= inner.boxes.len() as i32 {
                inner.focus = -1;
            }
        } else {
            inner.shown = None;
            inner.opening = None;
            // The old album's boxes and AF belong to frames this list no
            // longer has; the stage is either hidden or about to open the new
            // frame.
            inner.boxes.clear();
            inner.af = None;
        }
        relayout(&mut inner, stays);
        stays
    };
    let (generation, px, requests) = {
        let inner = lock(&live.shared);
        (inner.generation, thumb_px(&inner), thumb_requests(&inner))
    };
    live.thumbs.cancel_below(generation);
    sync_strip_model(app, &live.shared, true);
    // The strip's section (head, shape, scroll) is published even while the
    // loupe itself is not the shown view: compare's filmstrip region reads
    // the same LoupeState strip properties.
    apply(app, &live.shared);
    if shown {
        ask_thumbs(&live.thumbs, requests, generation, px);
    }
    if stays {
        show_frame_words(app, &live.shared);
    } else if shown {
        let index = lock(&live.shared).selected;
        open_frame(app, &live.shared, index, &live.preview);
    } else {
        // The loupe is hidden, but its words, marks and picture were the old
        // album's until now. Clear the picture and name the new selection
        // without decoding: the stage opens it when the loupe is shown.
        app.global::<LoupeState>()
            .set_picture(slint::Image::default());
        show_frame_words(app, &live.shared);
    }
    true
}

/// Whether the stage still has to open `id`: not shown yet, and not
/// already being decoded. Selection alone is not showing — the strip's
/// selection is synced while the grid is up, so entering the loupe on
/// that same frame must still ask for its picture, or the stage stays
/// black (no picture, no boxes, fit over a 0-sized natural) until a
/// frame step happens to force an open.
fn frame_needs_open(shown: Option<(i64, bool)>, opening: Option<i64>, id: i64) -> bool {
    shown.map(|(shown, _)| shown) != Some(id) && opening != Some(id)
}

/// The frame the strip walked to: the Review page's current frame. A no-op
/// when the strip already shows it.
fn show_frame(app: &App, live: &Live, id: i64, force: bool) {
    if !force && !viewer_shown(app, "loupe") {
        return;
    }
    let index = {
        let inner = lock(&live.shared);
        inner.frames.iter().position(|row| row.id == id)
    };
    let Some(index) = index else { return };
    if lock(&live.shared).selected == index {
        let needs_open = {
            let inner = lock(&live.shared);
            match inner.frames.get(index) {
                Some(row) => frame_needs_open(inner.shown, inner.opening, row.id),
                None => false,
            }
        };
        if needs_open {
            open_frame(app, &live.shared, index, &live.preview);
        } else {
            // Marks may have moved even when the frame did not.
            show_frame_words(app, &live.shared);
            apply(app, &live.shared);
        }
        return;
    }
    open_frame(app, &live.shared, index, &live.preview);
}

/// Put the strip back on a frame the Review page names, and keep the stage
/// there through later feeds. `None` leaves the loupe where it is.
pub fn focus(app: &App, id: Option<i64>) {
    let Some(live) = LIVE.with(|live| live.borrow().clone()) else {
        return;
    };
    if let Some(id) = id {
        show_frame(app, &live, id, true);
    }
    // The strip's first window asks for its pictures here: its width may not
    // change when the page is brought up, so no view-changed arrives.
    ask_strip(&live);
}

/// Ask for the pictures of the cells the strip shows now.
fn ask_strip(live: &Live) {
    let (generation, px, requests) = {
        let inner = lock(&live.shared);
        (inner.generation, thumb_px(&inner), thumb_requests(&inner))
    };
    ask_thumbs(&live.thumbs, requests, generation, px);
}

/// The loupe was left for the grid or for another page: the pointer is its own
/// again, and the next photo opens at fit.
pub fn left(app: &App) {
    reset_stage_cursor(app);
    if let Some(live) = LIVE.with(|live| live.borrow().clone()) {
        lock(&live.shared).zoom.reset();
        apply(app, &live.shared);
    }
}

/// The strip's head: one burst's words when every frame is in the same
/// burst, else the album's counts (`conrod_view::filmstrip`).
fn strip_head(frames: &[FrameRow]) -> String {
    let keepers = frames.iter().filter(|row| row.kept).count() as i64;
    let total = frames.len() as i64;
    let one = frames
        .first()
        .and_then(|row| row.burst)
        .filter(|(number, _)| {
            frames
                .iter()
                .all(|row| row.burst.map(|(n, _)| n) == Some(*number))
        });
    match one {
        Some((number, _)) => conrod_view::filmstrip::burst_head(number, total, keepers),
        None => conrod_view::filmstrip::album_head(total, keepers),
    }
}

/// Where the stage is: "Frame 3 of 8 · burst 2 of 436" in a burst on a stacked
/// wall, else its place among the photos shown.
fn position_words(inner: &Inner) -> String {
    let selected = inner.selected;
    let burst = inner.frames.get(selected).and_then(|row| row.burst);
    if let (true, Some((number, bursts))) = (inner.folds, burst) {
        let mates = |rows: &[FrameRow]| rows.iter().filter(|row| row.burst == burst).count() as i64;
        let size = mates(&inner.frames);
        if size > 1 {
            let at = mates(&inner.frames[..selected]);
            return conrod_view::filmstrip::burst_position_label(at, size, number, bursts);
        }
    }
    conrod_view::filmstrip::position_label(selected as i64, inner.frames.len() as i64)
}

/// How many bursts (photos, on a wall that does not stack them) the strip has
/// either side of the current one when its window is cut: about a strip and a
/// half of cells each way at the default height, so it reads as the album
/// running past while only this window is ever instantiated.
const STRIP_BEFORE: i64 = 24;
const STRIP_AFTER: i64 = 40;
/// How near an end of its window the current burst comes before it is cut anew:
/// about half a strip.
const STRIP_EDGE: usize = 10;

/// The album indices the strip is made of: the window it has while the current
/// burst is well inside it, so a step along moves cells and makes none, else
/// one cut about it.
fn strip_window(inner: &Inner) -> std::ops::Range<usize> {
    let frames = &inner.frames;
    if frames.is_empty() {
        return 0..0;
    }
    let starts: Vec<usize> = (0..frames.len())
        .filter(|&i| i == 0 || !inner.folds || frames[i].burst != frames[i - 1].burst)
        .collect();
    let group = starts
        .partition_point(|&i| i <= inner.selected)
        .saturating_sub(1);
    let now = &inner.strip_range;
    if let (Ok(from), true) = (
        starts.binary_search(&now.start),
        now.contains(&inner.selected),
    ) {
        let to = starts.partition_point(|&i| i < now.end);
        let whole = now.end == frames.len() || starts.binary_search(&now.end).is_ok();
        let early = from == 0 || group >= from + STRIP_EDGE;
        let late = to == starts.len() || group + STRIP_EDGE < to;
        if whole && early && late {
            return now.clone();
        }
    }
    let window = conrod_view::filmstrip::burst_window(
        starts.len() as i64,
        group as i64,
        STRIP_BEFORE,
        STRIP_AFTER,
    );
    starts[window.from]..starts.get(window.to).copied().unwrap_or(frames.len())
}

/// The cells of the strip's window, by album index: one a photo, or on a
/// stacked wall one a burst but for the burst on the stage.
fn strip_cells(inner: &Inner) -> Vec<usize> {
    let window = inner.strip_range.clone();
    if !inner.folds {
        return window.collect();
    }
    let rows = &inner.frames[..window.end];
    let mut cells = Vec::new();
    let mut at = window.start;
    while at < window.end {
        let burst = rows[at].burst;
        let mates = rows[at..]
            .iter()
            .take_while(|row| row.burst == burst)
            .count();
        let run = at..at + mates;
        if burst.is_none() || run.contains(&inner.selected) {
            cells.extend(run.clone());
        } else {
            cells.push(run.clone().find(|&i| rows[i].cover).unwrap_or(at));
        }
        at = run.end;
    }
    cells
}

/// Rebuild the strip's layout from the frames and the pictures' height. The
/// burst on the stage goes to the middle of the view, unless `keep_view`: then
/// the view holds still under the new cells.
fn relayout(inner: &mut Inner, keep_view: bool) {
    let window = strip_window(inner);
    let same_window = window == inner.strip_range;
    inner.strip_range = window;
    let cells = strip_cells(inner);
    let rows = &inner.frames;
    let open = inner.open_burst();
    let opened = |cell: usize| open.is_some() && rows[cell].burst.map(|burst| burst.0) == open;
    // The wider gutter sets the open burst apart from its neighbours; folded
    // bursts sit one plain gap apart, as Lightroom's strip does (an album of
    // single frames would otherwise be all gutter).
    let after = strip::Layout::grouped(
        cells.len(),
        inner.strip_photo,
        |i| rows[cells[i]].aspect,
        |i| {
            i > 0
                && rows[cells[i]].burst != rows[cells[i - 1]].burst
                && (opened(cells[i]) || opened(cells[i - 1]))
        },
    );
    let view = inner.strip_view;
    let selected = cells
        .partition_point(|&i| i <= inner.selected)
        .saturating_sub(1);
    let scroll = if keep_view && same_window && inner.strip.len() == after.len() {
        strip::held(&inner.strip, &after, -inner.strip_x, view, selected as i32)
    } else {
        let first = cells.iter().position(|&i| opened(i)).unwrap_or(selected);
        let last = cells.iter().rposition(|&i| opened(i)).unwrap_or(selected);
        after.centre(first as i32, last as i32, selected as i32, view)
    };
    inner.strip_indices = cells;
    inner.strip = after;
    inner.strip_x = -scroll;
    inner.strip_shape += 1;
}

/// Make `model` hold `wanted` by changing only the run where they differ: the
/// cells either side of a burst that opens or shuts stay the ones they are.
fn splice(model: &VecModel<i32>, wanted: &[i32]) {
    let now: Vec<i32> = model.iter().collect();
    let head = now.iter().zip(wanted).take_while(|(a, b)| a == b).count();
    let (old, new) = (&now[head..], &wanted[head..]);
    let tail = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    for at in (head..now.len() - tail).rev() {
        model.remove(at);
    }
    for (i, &index) in new[..new.len() - tail].iter().enumerate() {
        model.insert(head + i, index);
    }
}

fn sync_strip_model(app: &App, shared: &Shared, force: bool) {
    let state = app.global::<LoupeState>();
    let (indices, open, selected, first, count) = {
        let inner = lock(shared);
        let start = inner.strip_range.start;
        let indices: Vec<i32> = inner
            .strip_indices
            .iter()
            .map(|&i| (i - start) as i32)
            .collect();
        let cell = inner
            .strip_indices
            .partition_point(|&i| i <= inner.selected);
        (
            indices,
            inner.open_burst().unwrap_or(0) as i32,
            cell.saturating_sub(1) as i32,
            start as i32,
            inner.strip_range.len(),
        )
    };
    let frames = state.get_frames();
    let moved = state.get_strip_first() != first || frames.row_count() != count;
    if force || moved {
        let mut rows = {
            let inner = lock(shared);
            frame_model(&inner.frames[inner.strip_range.clone()], inner.folds)
        };
        // The pictures in hand stay with their frames.
        let mut before: std::collections::HashMap<i32, FilmFrame> =
            frames.iter().map(|row| (row.id, row)).collect();
        for row in &mut rows {
            if let Some(before) = before.remove(&row.id) {
                row.image = before.image;
                row.failed = before.failed;
            }
        }
        if !moved && frames.iter().zip(&rows).all(|(old, new)| old.id == new.id) {
            for (at, row) in rows.into_iter().enumerate() {
                if frames.row_data(at).as_ref() != Some(&row) {
                    frames.set_row_data(at, row);
                }
            }
        } else {
            state.set_strip_first(first);
            state.set_frames(ModelRc::new(VecModel::from(rows)));
        }
    }
    let cells = state.get_strip_indices();
    match cells.as_any().downcast_ref::<VecModel<i32>>() {
        Some(cells) if !moved => splice(cells, &indices),
        _ => state.set_strip_indices(ModelRc::new(VecModel::from(indices))),
    }
    state.set_strip_selected(selected);
    state.set_expanded_burst(open);
}

/// The strip height the window's size asks for: 112 under 1600 wide, 124 up
/// to 2400, 140 from 2400, held to 88..25% of the window.
fn strip_default(width: f32) -> f32 {
    if width < 1600.0 {
        112.0
    } else if width >= 2400.0 {
        140.0
    } else {
        124.0
    }
}

fn strip_most(stage_height: f32, strip_height: f32) -> f32 {
    (0.25 * (stage_height + strip_height)).round().max(88.0)
}

/// One snapshot of the state, taken under the lock and written to the window
/// after it is released.
struct Shown {
    rect: (f64, f64, f64, f64),
    view: View,
    scale1to1: f64,
    boxes: Vec<LoupeBox>,
    af: Option<(f64, f64, f64, f64)>,
    show_boxes: bool,
    show_labels: bool,
    strip_shape: i32,
    strip_photo: f32,
    strip_x: f32,
    strip_head: String,
}

fn snapshot(inner: &Inner) -> Shown {
    Shown {
        rect: inner.zoom.rect(),
        view: inner.zoom.view,
        scale1to1: inner.zoom.scale1to1,
        boxes: inner
            .boxes
            .iter()
            .enumerate()
            .map(|(i, spec)| {
                let (x, y, w, h) = inner.zoom.box_rect(spec.frac);
                LoupeBox {
                    id: spec.id as i32,
                    label: spec.label.clone().into(),
                    x: x as f32,
                    y: y as f32,
                    w: w as f32,
                    h: h as f32,
                    focused: inner.focus == i as i32,
                }
            })
            .collect(),
        af: inner.af.map(|box_| inner.zoom.box_rect(box_)),
        show_boxes: inner.show_boxes,
        show_labels: inner.show_labels,
        strip_shape: inner.strip_shape,
        strip_photo: inner.strip_photo,
        strip_x: inner.strip_x,
        strip_head: {
            let group = inner.frames.get(inner.selected).and_then(|row| row.burst);
            let mut count = 0;
            let mut keepers = 0;
            for row in inner.frames.iter().filter(|row| row.burst == group) {
                count += 1;
                keepers += i64::from(row.kept);
            }
            match group {
                Some((number, _)) => conrod_view::filmstrip::burst_head(number, count, keepers),
                None => conrod_view::filmstrip::album_head(count, keepers),
            }
        },
    }
}

/// Write the state to `LoupeState`: the one place the window's picture
/// geometry, overlay places and strip section are set from.
fn apply(app: &App, shared: &Shared) {
    sync_strip_model(app, shared, false);
    let shown = snapshot(&lock(shared));
    let state = app.global::<LoupeState>();
    state.set_picture_x(shown.rect.0 as f32);
    state.set_picture_y(shown.rect.1 as f32);
    state.set_picture_width(shown.rect.2 as f32);
    state.set_picture_height(shown.rect.3 as f32);
    state.set_show_boxes(shown.show_boxes);
    state.set_show_labels(shown.show_labels);
    state.set_zoom_percent(
        format!(
            "{}%",
            (shown.view.scale / shown.scale1to1 * 100.0).round() as i64
        )
        .into(),
    );
    let zoomed = shown.view.scale > 1.02;
    state.set_at_fit(!zoomed);
    if STAGE_HOVERED.with(|c| c.get()) {
        let dragging = STAGE_DRAGGING.with(|c| c.get());
        apply_stage_cursor(app, true, zoomed, dragging);
    }
    state.set_at_one_to_one(
        shown.view.scale > 1.02
            && (shown.view.scale - shown.scale1to1).abs() / shown.scale1to1 < 0.05,
    );
    state.set_at_two_to_one(
        shown.view.scale > 1.02
            && (shown.view.scale - shown.scale1to1 * 2.0).abs() / (shown.scale1to1 * 2.0) < 0.05,
    );
    match shown.af {
        Some((x, y, w, h)) => {
            state.set_has_af(true);
            state.set_af_x(x as f32);
            state.set_af_y(y as f32);
            state.set_af_width(w as f32);
            state.set_af_height(h as f32);
            state.set_af_path(dashed_box(w as f32, h as f32).into());
        }
        None => {
            state.set_has_af(false);
            state.set_af_path("".into());
        }
    }
    // The boxes update in place, as the review grid's rows do: a zoom tick
    // must not swap the whole model under the window.
    let model = state.get_boxes();
    if model.row_count() != shown.boxes.len() {
        state.set_boxes(ModelRc::new(VecModel::from(shown.boxes)));
    } else {
        for (i, row) in shown.boxes.into_iter().enumerate() {
            model.set_row_data(i, row);
        }
    }
    state.set_strip_shape(shown.strip_shape);
    state.set_strip_photo(shown.strip_photo);
    state.set_strip_content_x(shown.strip_x);
    state.set_strip_head(shown.strip_head.into());
    settle_picture(app, shared);
}

/// Put the picture on the stage that its zoom needs: the one made to fit while
/// that has the pixels, the photo's own past it. The one that is not in hand
/// yet is asked for and lands through [`picture_landed`].
fn settle_picture(app: &App, shared: &Shared) {
    let Some(live) = LIVE.with(|live| live.borrow().clone()) else {
        return;
    };
    let (id, full) = {
        let inner = lock(shared);
        let Some((id, shown)) = inner.shown else {
            return;
        };
        let full = inner.past_fit(app.window().scale_factor());
        if full == shown {
            return;
        }
        (id, full)
    };
    match live.preview.ask(id, full) {
        Some(image) => picture_landed(app, shared, id, image, full),
        None => app.global::<LoupeState>().set_sharpening(full),
    }
    if full {
        look_ahead(app, shared, &live.preview);
    }
}

/// Have the next steps' pictures ready: the ones made to fit of the frames
/// about this one, further along the way the person is going, and in a zoom the
/// next photo's own pixels too. A frame with no view made yet has only its
/// thumbnail to decode, which is on the stage anyway.
fn look_ahead(app: &App, shared: &Shared, preview: &PreviewService) {
    let (fits, fulls) = {
        let inner = lock(shared);
        let way: isize = if inner.forward { 1 } else { -1 };
        let at = |steps: isize| {
            let row = inner
                .frames
                .get(inner.selected.checked_add_signed(steps * way)?)?;
            let view = decoded_view(&row.view, row.id);
            let name = view.file_name()?.to_string_lossy();
            (name.starts_with("view-") && view.is_file()).then_some(row.id)
        };
        let fits: Vec<i64> = [1, 2, -1, 3, 4].into_iter().filter_map(at).collect();
        let zoomed = inner.past_fit(app.window().scale_factor());
        let fulls: Vec<i64> = zoomed.then_some(1).and_then(at).into_iter().collect();
        (fits, fulls)
    };
    preview.prefetch(&fits, &fulls);
}

/// Keep the controller's strip height and photo height in step with the
/// shell's layout (window resize, F6 / panel toggle, a stored height): the
/// live loupe relayouts and LoupeState is updated. Safe before the loupe is
/// installed.
pub fn sync_strip_height(app: &App, height: f32) {
    let state = app.global::<LoupeState>();
    let photo = (height - STRIP_CHROME).max(40.0);
    if (state.get_strip_height() - height).abs() > 0.01 {
        state.set_strip_height(height);
    }
    let Some(live) = LIVE.with(|live| live.borrow().clone()) else {
        if (state.get_strip_photo() - photo).abs() > 0.01 {
            state.set_strip_photo(photo);
        }
        return;
    };
    let changed = {
        let mut inner = lock(&live.shared);
        if (inner.strip_height - height).abs() <= 0.01 && (inner.strip_photo - photo).abs() <= 0.01
        {
            false
        } else {
            inner.strip_height = height;
            inner.strip_photo = photo;
            relayout(&mut inner, true);
            true
        }
    };
    if changed {
        apply(app, &live.shared);
    }
}

/// The marks and words of the selected frame, outside the lock.
fn show_frame_words(app: &App, shared: &Shared) {
    let inner = lock(shared);
    let Some(row) = inner.frames.get(inner.selected) else {
        return;
    };
    let state = app.global::<LoupeState>();
    state.set_selected(inner.selected as i32);
    state.set_rating(row.stars);
    state.set_kept(row.kept);
    state.set_picked(row.picked);
    state.set_rejected(row.culled);
    state.set_caption(row.name.clone().into());
    state.set_position(position_words(&inner).into());
}

/// Open frame `index`: its shape, its boxes, its picture, and the ones about it
/// made ready.
fn open_frame(app: &App, shared: &Shared, index: usize, preview: &Arc<PreviewService>) {
    let (id, neighbours) = {
        let mut inner = lock(shared);
        if inner.frames.is_empty() {
            return;
        }
        let index = index.min(inner.frames.len().saturating_sub(1));
        if index != inner.selected {
            inner.forward = index > inner.selected;
        }
        inner.selected = index;
        inner.focus = -1;
        inner.shown = None;
        inner.fit_long = 0;
        inner.opening = Some(inner.frames[index].id);
        let row = inner.frames[index].clone();
        let at = follow(inner.zoom.middle(), &inner.boxes, &row.boxes);
        inner.zoom.rephoto((row.width, row.height), at);
        inner.boxes = row.boxes.clone();
        inner.af = row.af;
        relayout(&mut inner, false);
        let mut beside = [index + 1, index.wrapping_sub(1)];
        if !inner.forward {
            beside.reverse();
        }
        let neighbours: Vec<i64> = beside
            .into_iter()
            .filter_map(|at| inner.frames.get(at).map(|row| row.id))
            .collect();
        (row.id, neighbours)
    };
    show_frame_words(app, shared);
    apply(app, shared);
    // The viewer is Review's: a frame picked in its filmstrip is the frame
    // P/X and the decide strip act on. The demo page has no Review behind it.
    if viewer_shown(app, "loupe") {
        crate::screens::review::viewer_selected(app, id);
    }

    let fit_weak = app.as_weak();
    let fit_shared = shared.clone();
    let full_weak = app.as_weak();
    let full_shared = shared.clone();
    let fail_shared = shared.clone();
    let fail_weak = app.as_weak();
    let in_hand = preview.open(
        id,
        move |image| {
            if let Some(app) = fit_weak.upgrade() {
                picture_landed(&app, &fit_shared, id, image, false);
            }
        },
        move |image| {
            if let Some(app) = full_weak.upgrade() {
                picture_landed(&app, &full_shared, id, image, true);
            }
        },
        move || {
            picture_failed(&fail_shared, id);
            if let Some(app) = fail_weak.upgrade() {
                app.global::<LoupeState>().set_loading(false);
                app.global::<LoupeState>().set_sharpening(false);
            }
        },
    );
    if let Some(image) = in_hand {
        picture_landed(app, shared, id, image, false);
    } else {
        let state = app.global::<LoupeState>();
        let cell = index.saturating_sub(state.get_strip_first() as usize);
        let thumb = state
            .get_frames()
            .row_data(cell)
            .filter(|row| row.id as i64 == id && row.image.size().width > 0)
            .map(|row| row.image)
            .or_else(|| crate::screens::review::cached_thumb(id));
        state.set_picture(thumb.unwrap_or_default());
        state.set_loading(true);
        // The demo page has no engine to make a view it has not painted.
        state.set_sharpening(!demo_page(app, "loupe"));
    }
    look_ahead(app, shared, preview);
    // Make this frame's missing RAW view in the background; the viewer
    // keeps painting the thumbnail meanwhile. `frame_warmed` re-opens it
    // when the file lands, so the sharp view replaces the fallback.
    // The neighbours are warmed after it, so the next arrow finds its sharp
    // view made (the queue keeps only the newest asks under a burst of keys).
    if !demo_page(app, "loupe") {
        crate::images::warm::warm(&[id]);
        crate::images::warm::warm(&neighbours);
    }
}

/// A warmed view file landed: forget the thumbnail decode an open fell back to,
/// and re-open the frame if it is still the one on show.
pub(crate) fn frame_warmed(app: &App, id: i64, made: bool) {
    let Some(live) = LIVE.with(|live| live.borrow().clone()) else {
        return;
    };
    if made {
        live.preview.forget(id);
    }
    if !viewer_shown(app, "loupe") || demo_page(app, "loupe") {
        return;
    }
    let index = {
        let inner = lock(&live.shared);
        let current = inner.frames.get(inner.selected);
        current
            .is_some_and(|row| row.id == id)
            .then_some(inner.selected)
    };
    match index {
        Some(index) if made => open_frame(app, &live.shared, index, &live.preview),
        // No sharp view will come for this frame: stop saying one is.
        Some(_) => app.global::<LoupeState>().set_sharpening(false),
        None if made => look_ahead(app, &live.shared, &live.preview),
        None => {}
    }
}

/// Whether a decoded "full" picture really is the photo at its own size,
/// against the row's recorded size (either dimension 0 = unknown).
///
/// On a real library most frames have a thumbnail but no cached preview
/// yet (`preview_path` empty), so `viewer_rows` falls back to the thumb
/// file and the preview service decodes that small picture twice — as
/// "fit" and as "full". Trusting the second decode as the photo's true
/// size shrank the stage's natural size to the thumb's, and Fit (which
/// never enlarges) then drew a small block in the corner instead of
/// filling the stage. The thumb still renders — stretched to the fit
/// size the row's real dimensions give — and only a decode at (near) the
/// row's own pixels may replace the natural size, so a real full preview
/// still takes over the moment one exists.
pub(crate) fn is_full_size(decoded: (f64, f64), row: (f64, f64)) -> bool {
    if decoded.0 <= 0.0 || decoded.1 <= 0.0 {
        return false;
    }
    if row.0 <= 0.0 || row.1 <= 0.0 {
        return true;
    }
    decoded.0 >= row.0 * 0.9 && decoded.1 >= row.1 * 0.9
}

/// A preview arrived for `expected`: show it, unless the stage has
/// already moved on to another frame (a stale decode landing late must
/// not be marked as the current frame's picture, or the current frame
/// would never be shown) or already shows this frame at this sharpness
/// (the idle-redraw gotcha: an unchanged Image is never set). A full picture
/// that lands on a stage at fit stays in hand for a zoom: squeezed that far, the
/// one made to fit is the sharper.
fn picture_landed(app: &App, shared: &Shared, expected: i64, image: slint::Image, full: bool) {
    let size = image.size();
    let decoded = (size.width as f64, size.height as f64);
    let scale_factor = app.window().scale_factor();
    // Whether the picture is as sharp as the stage can show, once it is on it.
    let landed = {
        let mut inner = lock(shared);
        let Some(row) = inner.frames.get(inner.selected) else {
            return;
        };
        let (id, recorded) = (row.id, (row.width, row.height));
        if id != expected {
            return;
        }
        let edge = size.width.max(size.height);
        if inner.shown == Some((id, full)) && (full || inner.fit_long == edge) {
            return;
        }
        // The full picture is the photo's true size: the stage's 1:1 scale is
        // read from it from now on. A thumbnail fallback (no cached preview
        // yet) is shown at the fit size instead and leaves the row's own size
        // in charge; a photo of no recorded size takes the shape of what it has.
        let whole = full && is_full_size(decoded, recorded);
        if whole || long(recorded) <= 0.0 {
            inner.zoom.natural = decoded;
            let stage = inner.zoom.stage;
            inner.zoom.resize(stage);
        }
        if full && inner.shown == Some((id, false)) && !inner.past_fit(scale_factor) {
            None
        } else {
            if !full {
                inner.fit_long = edge;
            }
            inner.shown = Some((id, full));
            if inner.opening == Some(id) {
                inner.opening = None;
            }
            let drawn = long(inner.zoom.image) * f64::from(scale_factor);
            let enough = drawn.min(long(inner.zoom.natural)) * 0.9;
            Some(whole || (!full && f64::from(edge) >= enough))
        }
    };
    if let Some(sharp) = landed {
        let state = app.global::<LoupeState>();
        state.set_picture(image);
        state.set_loading(false);
        state.set_sharpening(!sharp && !demo_page(app, "loupe"));
    }
    apply(app, shared);
    maybe_preset(app, shared);
}

/// The preview for `id` could not be decoded at all (its file does not
/// exist yet — a cold mock album whose painter has not reached this
/// frame, a preview the background pass has not made). Forget that the
/// frame is opening: otherwise `frame_needs_open` would keep believing
/// a decode is in flight and no later entry, feed or focus would ever
/// ask again. The next such ask reopens it, by then usually with the
/// file painted (or the thumbnail fallback in `decoded_view`).
fn picture_failed(shared: &Shared, id: i64) {
    // (The caller clears `loading` and `sharpening` on the window's thread.)
    let mut inner = lock(shared);
    if inner.opening == Some(id) {
        inner.opening = None;
    }
}

/// Apply a `--zoom` once the stage has a size and the picture is on it: the
/// layout has settled by the time a decode lands, so 1:1 is the final 1:1 and
/// not the scale of a stage that is about to change.
fn maybe_preset(app: &App, shared: &Shared) {
    let name = {
        let mut inner = lock(shared);
        if inner.zoom.stage.0 <= 0.0 || inner.shown.is_none() {
            return;
        }
        inner.preset.take()
    };
    if let Some(name) = name {
        let mut inner = lock(shared);
        inner.zoom.preset(&name);
        drop(inner);
        app.global::<LoupeState>().set_animate(false);
        apply(app, shared);
    }
}

/// A thumbnail landed for `id`: put it in its filmstrip row, in place.
/// A strip thumbnail could not be made: its cell stops waiting for it.
fn fail_thumb(app: &App, shared: &Shared, id: i64) {
    let index = {
        let inner = lock(shared);
        inner.frames[inner.strip_range.clone()]
            .iter()
            .position(|row| row.id == id)
    };
    let Some(index) = index else { return };
    let model = app.global::<LoupeState>().get_frames();
    if let Some(mut row) = model.row_data(index) {
        row.failed = true;
        model.set_row_data(index, row);
    }
}

fn deliver_thumb(app: &App, shared: &Shared, id: i64, picture: &Picture) {
    let (index, pending) = {
        let inner = lock(shared);
        (
            inner.frames[inner.strip_range.clone()]
                .iter()
                .position(|row| row.id == id),
            inner.opening == Some(id) && inner.shown.is_none(),
        )
    };
    let Some(index) = index else { return };
    let state = app.global::<LoupeState>();
    let model = state.get_frames();
    if let Some(mut row) = model.row_data(index) {
        row.image = picture.to_image();
        if pending {
            state.set_picture(row.image.clone());
        }
        model.set_row_data(index, row);
    }
}

/// The path a preview decode should read for a row's `view`: the row path
/// itself, upgraded to the cached loupe view beside a thumbnail when one
/// has been made since the row was built (row builders no longer generate
/// previews on the window's thread, L81 — the background pass makes them,
/// and this is where a made preview replaces the thumbnail fallback).
///
/// The mirror case matters just as much: the row names a view that does
/// not exist yet and the thumbnail beside it does (a cold mock album
/// whose painters do the thumbs first, a real preview the background
/// pass has not made). Decoding that thumbnail — stretched to the fit
/// size, with `is_full_size` keeping the row's own size in charge —
/// shows the frame now instead of failing the open outright. When
/// neither exists the row path stands and the decode fails (and the
/// failure clears the loupe's `opening`, so a later ask retries).
pub(crate) fn decoded_view(view: &std::path::Path, id: i64) -> std::path::PathBuf {
    let is_thumb = view
        .file_name()
        .map(|name| name.to_string_lossy().starts_with("thumb-"))
        .unwrap_or(false);
    if is_thumb {
        let cached = view.with_file_name(format!("view-{id}.jpg"));
        if cached.is_file() {
            return cached;
        }
    }
    if view.is_file() {
        return view.to_path_buf();
    }
    let thumb = view.with_file_name(format!("thumb-{id}.jpg"));
    if thumb.is_file() {
        return thumb;
    }
    view.to_path_buf()
}

/// Fill the gallery's models, wire its actions, and start its decoders.
///
/// With `demo` the loupe seeds its own mock burst and opens its first
/// frame (the `--page loupe-demo` page). Without it — Review's embedded
/// loupe on every live run — it starts empty: no painters, no demo
/// thumbnail or preview requests, nothing opened, until the Review page
/// feeds it the album's frames through [`feed`]. Seeding the burst on a
/// live run was the fixture leak (P0): demo frames 1000+ decoded ahead of
/// the album's first feed.
pub fn install(
    app: &App,
    frames: Option<usize>,
    zoom_preset: Option<&str>,
    demo: bool,
) -> Services {
    let demo_frames = demo.then(|| frames.unwrap_or(12).clamp(3, MOST_FRAMES));
    install_inner(app, demo_frames, zoom_preset)
}

fn install_inner(app: &App, demo_frames: Option<usize>, zoom_preset: Option<&str>) -> Services {
    let count = demo_frames.unwrap_or(0);
    // The loupe's own folder: the mock engine paints `conrod-mock/images`
    // for the other demo pages, and two painters of one JPEG would race.
    let dir = std::env::temp_dir().join("conrod-mock").join("loupe");
    // No background pass: the demo paints just its frames. The small
    // first-pass thumbnails are painted below, synchronously; the full views
    // are detached (L81). Painting everything synchronously here parked the
    // event loop for seconds at adoption (every run installs this
    // controller), long enough that the backend's first-window creation —
    // which waits on a 500 ms appearance timer the parked loop cannot fire —
    // never happened and no window was ever mapped. Frames land by rename
    // and are skipped when already painted, so a decode never sees a
    // half-written JPEG and a repeat launch paints nothing.
    let library = Library::new(dir, FIRST_ID, 0);
    // The cold demo's first open resolves through `decoded_view`, which
    // falls back to a thumbnail while its view is unpainted. The detached
    // painters below have not written even the first thumb when
    // `open_frame` runs, so the open failed once into a blank stage. Paint
    // the small first-pass thumbnails here, synchronously: the expensive
    // 3000 × 2000 views stay detached (L81) and are skipped when present.
    if count > 0 {
        if let Err(error) = library.render_thumbs(FIRST_ID, count) {
            eprintln!("Conrod loupe demo: painting thumbnails: {error}");
        }
    }
    let painters = std::thread::available_parallelism()
        .map(|cores| (cores.get() / 4).clamp(1, 4))
        .unwrap_or(1)
        .min(count);
    for painter in 0..painters {
        let library = library.clone();
        let _ = std::thread::Builder::new()
            .name("conrod-loupe-paint".into())
            .spawn(move || {
                let mut index = painter;
                while index < count {
                    let id = FIRST_ID + index as i64;
                    if let Err(error) = library.render_frame(id) {
                        eprintln!("Conrod loupe demo: painting frame {id}: {error}");
                    }
                    index += painters;
                }
            });
    }

    let frames_rows = rows(&library, count);
    let state = app.global::<LoupeState>();
    state.set_strip_first(0);
    state.set_frames(ModelRc::new(VecModel::from(frame_model(
        &frames_rows,
        true,
    ))));
    state.set_boxes(ModelRc::new(VecModel::from(Vec::<LoupeBox>::new())));
    state.set_strip_photo(76.0);
    state.set_strip_height(112.0);
    // The stage can always go back to a grid from here: the Grid pill
    // and G, as on the integrated review loupe.
    state.set_closable(true);
    if !frames_rows.is_empty() {
        state.set_strip_head(strip_head(&frames_rows).into());
    }

    let (first_w, first_h) = frames_rows
        .first()
        .map(|row| (row.width, row.height))
        .unwrap_or((0.0, 0.0));
    let first_zoom = Zoom::new((0.0, 0.0), (first_w, first_h));
    let strip = strip::Layout::new(0, 76.0, |_| 0.0);
    let has_frames = !frames_rows.is_empty();
    let initial = signature(&frames_rows, true);
    let shared: Shared = Arc::new(Mutex::new(Inner {
        frames: frames_rows,
        selected: 0,
        forward: true,
        zoom: first_zoom,
        boxes: Vec::new(),
        af: None,
        show_boxes: true,
        show_labels: true,
        focus: -1,
        strip,
        strip_range: 0..0,
        strip_indices: Vec::new(),
        folds: true,
        strip_photo: 76.0,
        strip_view: 0.0,
        strip_x: 0.0,
        strip_shape: 0,
        strip_hidden: false,
        strip_height: 112.0,
        sized: false,
        preset: zoom_preset.map(str::to_owned),
        shown: None,
        fit_long: 0,
        opening: None,
        signature: initial,
        generation: 0,
    }));

    let colors = Arc::new(ColorState::new(MonitorProfile::srgb()));
    let preview = PreviewService::new(
        // The path is read at decode time, not captured once: the Review page
        // replaces the demo's rows with the album's after this install.
        {
            let shared = shared.clone();
            move |id| {
                let path = lock(&shared)
                    .frames
                    .iter()
                    .find(|row| row.id == id)
                    .map(|row| row.view.clone());
                path.map(|view| decoded_view(&view, id))
                    .filter(|path| !path.as_os_str().is_empty())
            }
        },
        PreviewSettings {
            rest: REST,
            ..PreviewSettings::default()
        },
        colors.clone(),
    );

    // The idle timer: the loupe dims its tools and hides its arrows while the
    // pointer rests; a move, a press, a key or a picture landing wakes it.
    let idle_weak = app.as_weak();
    let idle = Idle::new(2000, move |idle| {
        if let Some(app) = idle_weak.upgrade() {
            app.global::<LoupeState>().set_idle(idle);
        }
    });
    let wake = {
        let idle = idle.clone();
        move || idle.wake()
    };
    {
        let idle = idle.clone();
        app.global::<LoupeState>().on_activity(move || idle.wake());
    }

    // A wheel over the stage zooms about the pointer, softly, in as the wheel
    // rolls away from you (`conrod_view::zoom::wheel_factor`).
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        let wake = wake.clone();
        app.global::<LoupeState>().on_wheel(move |delta, x, y| {
            wake();
            let Some(app) = weak.upgrade() else { return };
            {
                let mut inner = lock(&shared);
                let factor = conrod_view::zoom::wheel_factor(delta as f64);
                inner.zoom.zoom_factor(factor, (x as f64, y as f64));
            }
            app.global::<LoupeState>().set_animate(false);
            apply(&app, &shared);
        });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        let wake = wake.clone();
        app.global::<LoupeState>().on_pan(move |dx, dy| {
            wake();
            let Some(app) = weak.upgrade() else { return };
            lock(&shared).zoom.pan(dx as f64, dy as f64);
            app.global::<LoupeState>().set_animate(false);
            apply(&app, &shared);
        });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        let wake = wake.clone();
        app.global::<LoupeState>().on_toggle_zoom(move |x, y| {
            wake();
            let Some(app) = weak.upgrade() else { return };
            {
                let mut inner = lock(&shared);
                let at = inner.zoom_point(x as f64, y as f64);
                inner.zoom.toggle(at);
            }
            app.global::<LoupeState>().set_animate(true);
            apply(&app, &shared);
        });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        let wake = wake.clone();
        app.global::<LoupeState>().on_double_click(move |x, y| {
            wake();
            let Some(app) = weak.upgrade() else { return };
            lock(&shared).zoom.double_click((x as f64, y as f64));
            app.global::<LoupeState>().set_animate(true);
            apply(&app, &shared);
        });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        let wake = wake.clone();
        app.global::<LoupeState>().on_pinch(move |factor, x, y| {
            wake();
            let Some(app) = weak.upgrade() else { return };
            lock(&shared)
                .zoom
                .zoom_factor(factor as f64, (x as f64, y as f64));
            app.global::<LoupeState>().set_animate(false);
            apply(&app, &shared);
        });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        let wake = wake.clone();
        app.global::<LoupeState>().on_preset(move |name| {
            wake();
            let Some(app) = weak.upgrade() else { return };
            lock(&shared).zoom.preset(name.as_str());
            app.global::<LoupeState>().set_animate(true);
            apply(&app, &shared);
        });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        let wake = wake.clone();
        app.global::<LoupeState>().on_zoom_step(move |dir| {
            wake();
            let Some(app) = weak.upgrade() else { return };
            lock(&shared).zoom.step(dir);
            app.global::<LoupeState>().set_animate(true);
            apply(&app, &shared);
        });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<LoupeState>().on_toggle_boxes(move || {
            let Some(app) = weak.upgrade() else { return };
            let on = !lock(&shared).show_boxes;
            lock(&shared).show_boxes = on;
            app.global::<LoupeState>().set_show_boxes(on);
        });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<LoupeState>().on_toggle_labels(move || {
            let Some(app) = weak.upgrade() else { return };
            let on = !lock(&shared).show_labels;
            lock(&shared).show_labels = on;
            app.global::<LoupeState>().set_show_labels(on);
        });
    }
    // F: vehicle, plate, then back to Fit.
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<LoupeState>().on_cycle_box(move || {
            let Some(app) = weak.upgrade() else { return };
            {
                let mut inner = lock(&shared);
                let count = inner.boxes.len() as i32;
                inner.focus = if inner.focus + 1 >= count {
                    -1
                } else {
                    inner.focus + 1
                };
                if inner.focus >= 0 {
                    let box_ = inner.boxes[inner.focus as usize].frac;
                    inner.zoom.focus_box(box_);
                } else {
                    inner.zoom.reset();
                }
            }
            app.global::<LoupeState>().set_animate(true);
            apply(&app, &shared);
        });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        let preview = preview.clone();
        app.global::<LoupeState>().on_step_frame(move |delta| {
            let Some(app) = weak.upgrade() else { return };
            let index = {
                let inner = lock(&shared);
                (inner.selected as i64 + i64::from(delta))
                    .clamp(0, inner.frames.len().saturating_sub(1) as i64) as usize
            };
            open_frame(&app, &shared, index, &preview);
            LIVE.with(|live| live.borrow().as_ref().map(ask_strip));
        });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        let preview = preview.clone();
        app.global::<LoupeState>().on_select_frame(move |index| {
            let Some(app) = weak.upgrade() else { return };
            open_frame(&app, &shared, index.max(0) as usize, &preview);
            LIVE.with(|live| live.borrow().as_ref().map(ask_strip));
        });
    }
    // The stage reports its size: the zoom's stage, and the strip's height
    // against the window's.
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        let preview = preview.clone();
        app.global::<LoupeState>()
            .on_stage_sized(move |width, height| {
                let Some(app) = weak.upgrade() else { return };
                // A report from before layout (0x0) must not shrink the
                // stage: the real size follows as the window settles.
                if width <= 0.0 || height <= 0.0 {
                    return;
                }
                // The shell's layout may have set the strip height before the
                // stage first reports; prefer it so panel and controller agree.
                let preferred_strip = app.global::<LoupeState>().get_strip_height();
                {
                    let mut inner = lock(&shared);
                    // The stage re-reports its size when a picture lands
                    // (see `loupe.slint`); the same size again changes
                    // nothing — and `apply` below must not feed the
                    // report back into another report.
                    if inner.sized && inner.zoom.stage == (width as f64, height as f64) {
                        return;
                    }
                    inner.zoom.resize((width as f64, height as f64));
                    let most = strip_most(height, inner.strip_height);
                    if !inner.sized {
                        inner.sized = true;
                        inner.strip_height = if preferred_strip > 0.0 {
                            preferred_strip
                        } else {
                            strip_default(width)
                        };
                    }
                    inner.strip_height = inner.strip_height.clamp(88.0, most);
                    inner.strip_photo = (inner.strip_height - STRIP_CHROME).max(40.0);
                    relayout(&mut inner, true);
                }
                maybe_preset(&app, &shared);
                app.global::<LoupeState>()
                    .set_strip_height(lock(&shared).strip_height);
                let px = fit_px((width as f64, height as f64), app.window().scale_factor());
                preview.set_fit_px(px);
                // A larger stage wants a larger picture of the frame on it.
                let small = {
                    let inner = lock(&shared);
                    let less = inner.fit_long > 0 && inner.fit_long < px;
                    let more = f64::from(inner.fit_long) < long(inner.zoom.natural);
                    inner.shown.filter(|_| less && more).map(|(id, _)| id)
                };
                if let Some(id) = small {
                    if let Some(image) = preview.ask(id, false) {
                        picture_landed(&app, &shared, id, image, false);
                    }
                }
                apply(&app, &shared);
            });
    }
    // A drag on the filmstrip's top edge: taller dragging up, held between
    // 88 and a quarter of the window.
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<LoupeState>().on_strip_resized(move |delta| {
            let Some(app) = weak.upgrade() else { return };
            {
                let mut inner = lock(&shared);
                let most = strip_most(inner.zoom.stage.1 as f32, inner.strip_height);
                inner.strip_height = (inner.strip_height - delta).clamp(88.0, most);
                inner.strip_photo = (inner.strip_height - STRIP_CHROME).max(40.0);
                relayout(&mut inner, true);
            }
            app.global::<LoupeState>()
                .set_strip_height(lock(&shared).strip_height);
            apply(&app, &shared);
        });
    }
    // A double-click on the edge: the default for this window's width.
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<LoupeState>().on_strip_reset(move || {
            let Some(app) = weak.upgrade() else { return };
            {
                let mut inner = lock(&shared);
                let width = inner.zoom.stage.0 as f32;
                let most = strip_most(inner.zoom.stage.1 as f32, inner.strip_height);
                inner.strip_height = strip_default(width).clamp(88.0, most);
                inner.strip_photo = (inner.strip_height - STRIP_CHROME).max(40.0);
                relayout(&mut inner, true);
            }
            app.global::<LoupeState>()
                .set_strip_height(lock(&shared).strip_height);
            apply(&app, &shared);
        });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<LoupeState>().on_strip_collapse(move || {
            let Some(app) = weak.upgrade() else { return };
            let hidden = !lock(&shared).strip_hidden;
            lock(&shared).strip_hidden = hidden;
            app.global::<LoupeState>().set_strip_hidden(hidden);
        });
    }
    {
        let weak = app.as_weak();
        app.global::<LoupeState>()
            .on_stage_cursor(move |hover, zoomed, dragging| {
                STAGE_HOVERED.with(|c| c.set(hover));
                STAGE_DRAGGING.with(|c| c.set(dragging));
                let Some(app) = weak.upgrade() else { return };
                apply_stage_cursor(&app, hover, zoomed, dragging);
            });
    }
    // G or the Grid pill: back to Review's grid. The loupe is a view of the
    // Review page, not a page of its own, so this moves the view, never the
    // album.
    {
        let weak = app.as_weak();
        app.global::<LoupeState>().on_close(move || {
            let Some(app) = weak.upgrade() else { return };
            reset_stage_cursor(&app);
            // Through the shell's switch so the layout mode and panes follow;
            // then the property itself for a bare test window.
            app.global::<crate::Shell>()
                .invoke_set_review_view("grid".into());
            app.global::<crate::Shell>().set_review_view("grid".into());
            app.global::<crate::AppState>().set_page("review".into());
        });
    }

    // The strip's arithmetic, answered from `conrod_view::strip`.
    {
        let shared = shared.clone();
        app.global::<LoupeState>()
            .on_strip_place(move |row, _shape| {
                let inner = lock(&shared);
                match (inner.strip.place(row), inner.strip.photo(row)) {
                    (Some((x, width)), Some((inset, photo))) => StripPlace {
                        x,
                        width,
                        inset,
                        photo,
                    },
                    _ => StripPlace {
                        x: 0.0,
                        width: 0.0,
                        inset: 0.0,
                        photo: 0.0,
                    },
                }
            });
    }
    {
        let shared = shared.clone();
        app.global::<LoupeState>()
            .on_strip_length(move |_shape| lock(&shared).strip.length());
    }

    // The filmstrip's thumbnails, decoded off the event loop and set into
    // their rows there.
    let delivered = {
        let weak = app.as_weak();
        let shared = shared.clone();
        move |event: ThumbEvent| match event {
            ThumbEvent::Ready {
                id,
                picture,
                pending,
                ..
            } => {
                let weak = weak.clone();
                let shared = shared.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = weak.upgrade() {
                        deliver_thumb(&app, &shared, id, &picture);
                    }
                    pending.done();
                });
            }
            ThumbEvent::Failed {
                id, error, pending, ..
            } => {
                eprintln!("Conrod filmstrip: frame {id}: {error}");
                let weak = weak.clone();
                let shared = shared.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = weak.upgrade() {
                        fail_thumb(&app, &shared, id);
                    }
                    pending.done();
                });
            }
        }
    };
    let thumbs = ThumbService::new(ThumbSettings::default(), colors, delivered);
    // The strip's thumbnails follow its scroll and its width: the cells a
    // person brings in ask for their pictures at the current epoch, and the
    // first window asks as soon as the strip has a width to measure.
    {
        let shared = shared.clone();
        let thumbs = thumbs.clone();
        app.global::<LoupeState>().on_strip_scrolled(move |x| {
            let (generation, px, requests) = {
                let mut inner = lock(&shared);
                inner.strip_x = x;
                (inner.generation, thumb_px(&inner), thumb_requests(&inner))
            };
            ask_thumbs(&thumbs, requests, generation, px);
        });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        let thumbs = thumbs.clone();
        app.global::<LoupeState>()
            .on_strip_view_changed(move |width| {
                let Some(app) = weak.upgrade() else { return };
                if width <= 0.0 {
                    return;
                }
                let (generation, px, requests) = {
                    let mut inner = lock(&shared);
                    inner.strip_view = width;
                    relayout(&mut inner, false);
                    (inner.generation, thumb_px(&inner), thumb_requests(&inner))
                };
                ask_thumbs(&thumbs, requests, generation, px);
                apply(&app, &shared);
            });
    }
    {
        let inner = lock(&shared);
        let px = strip::render_size(inner.strip_photo);
        for (i, row) in inner.frames.iter().enumerate() {
            if row.thumb.as_os_str().is_empty() {
                continue;
            }
            thumbs.request(
                row.id,
                row.thumb.clone(),
                px,
                if i == inner.selected {
                    VISIBLE
                } else {
                    PREFETCH
                },
                0,
            );
        }
    }

    LIVE.with(|live| {
        *live.borrow_mut() = Some(Live {
            shared: shared.clone(),
            preview: preview.clone(),
            thumbs: thumbs.clone(),
        });
    });

    // The demo opens on its first frame; the live loupe opens nothing until
    // the Review page feeds it the album's frames.
    if has_frames {
        open_frame(app, &shared, 0, &preview);
    }
    Services {
        _thumbs: thumbs,
        _preview: preview,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LANDSCAPE: f32 = 2.0 / 3.0;

    /// The demo page, shown, its layout settled.
    fn page() -> crate::App {
        use slint::platform::WindowEvent;
        use slint::LogicalPosition;
        let app = crate::testing::window();
        app.global::<crate::AppState>()
            .set_page("loupe-demo".into());
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
        app
    }

    /// The middle of an element's box, in window pixels.
    fn middle(element: &i_slint_backend_testing::ElementHandle) -> (f32, f32) {
        let at = element.absolute_position();
        let size = element.size();
        (at.x + size.width / 2.0, at.y + size.height / 2.0)
    }

    #[test]
    fn accessible_loupe_buttons_invoke_their_actions() {
        use i_slint_backend_testing::{AccessibleRole, ElementHandle};
        use std::cell::Cell;
        use std::rc::Rc;
        let app = page();
        let state = app.global::<LoupeState>();
        state.set_closable(true);
        let press = |label| {
            ElementHandle::find_by_accessible_label(&app, label)
                .find(|element| element.accessible_role() == Some(AccessibleRole::Button))
                .unwrap_or_else(|| panic!("missing {label}"))
                .invoke_accessible_default_action();
        };
        let actions = Rc::new(Cell::new(""));
        let seen = actions.clone();
        state.on_close(move || seen.set("Grid"));
        let seen = actions.clone();
        state.on_toggle_boxes(move || seen.set("Boxes"));
        let seen = actions.clone();
        state.on_zoom_step(move |step| seen.set(if step == 1 { "Zoom in" } else { "Zoom out" }));
        let seen = actions.clone();
        state.on_strip_collapse(move || seen.set("Strip"));
        for label in ["Grid", "Boxes", "Zoom in", "Zoom out"] {
            press(label);
            assert_eq!(actions.replace(""), label);
        }
        for label in ["Hide the filmstrip", "Show the filmstrip"] {
            state.set_strip_hidden(label == "Show the filmstrip");
            press(label);
            assert_eq!(actions.replace(""), "Strip", "{label}");
        }
    }

    #[test]
    fn every_keycap_centres_its_words_and_each_bar_toggle_centres_its_cap() {
        use i_slint_backend_testing::ElementHandle;
        let app = page();
        let _services = install(&app, Some(6), None, true);
        let caps: Vec<_> = ElementHandle::find_by_element_type_name(&app, "Keycap").collect();
        assert!(!caps.is_empty(), "the demo page draws keycaps");
        let labels: Vec<_> = ElementHandle::find_by_element_id(&app, "Keycap::label").collect();
        assert_eq!(labels.len(), caps.len(), "each cap has its words");
        for cap in &caps {
            let (cx, cy) = middle(cap);
            let size = cap.size();
            // The words are the one label inside this cap's box.
            let words: Vec<_> = labels
                .iter()
                .filter(|label| {
                    let (lx, ly) = middle(label);
                    (lx - cx).abs() <= size.width / 2.0 && (ly - cy).abs() <= size.height / 2.0
                })
                .collect();
            assert_eq!(words.len(), 1, "one label sits in the cap at {cx},{cy}");
            let (lx, ly) = middle(words[0]);
            assert!(
                (lx - cx).abs() <= 0.5,
                "the words are off the cap's middle across: {lx} v {cx}"
            );
            assert!(
                (ly - cy).abs() <= 0.5,
                "the words are off the cap's middle down: {ly} v {cy}"
            );
        }
        // A bar toggle's cap sits on the toggle's middle, not at its top.
        let mut capped = 0;
        for toggle in ElementHandle::find_by_element_type_name(&app, "BarToggle") {
            let (_, pill_y) = middle(&toggle);
            let at = toggle.absolute_position();
            let size = toggle.size();
            let inside = caps.iter().find(|cap| {
                let (x, y) = middle(cap);
                x >= at.x && x <= at.x + size.width && y >= at.y && y <= at.y + size.height
            });
            let Some(cap) = inside else { continue };
            capped += 1;
            let (_, cap_y) = middle(cap);
            assert!(
                (cap_y - pill_y).abs() <= 0.5,
                "a cap is off its toggle's middle: {cap_y} v {pill_y}"
            );
        }
        assert!(capped > 0, "the way back to the grid shows its key");
    }

    #[test]
    fn the_wheel_zooms_in_where_a_native_flickable_moves_its_content_toward_the_top() {
        use slint::platform::WindowEvent;
        use slint::LogicalPosition;
        let app = page();
        let _services = install(&app, Some(6), None, true);
        let stage =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Photo stage")
                .next()
                .expect("the stage is named");
        let at = stage.absolute_position();
        let size = stage.size();
        let over = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
        let percent = || {
            app.global::<crate::LoupeState>()
                .get_zoom_percent()
                .trim_end_matches('%')
                .parse::<f32>()
                .unwrap_or(0.0)
        };
        let wheel = |delta_y: f32| {
            app.window()
                .dispatch_event(WindowEvent::PointerMoved { position: over });
            app.window().dispatch_event(WindowEvent::PointerScrolled {
                position: over,
                delta_x: 0.0,
                delta_y,
            });
        };
        // The delta a native page would scroll up on goes first, so there is
        // room to zoom in; the opposite one then zooms back out.
        let up = if crate::testing::native_content_shift(120.0) > 0.0 {
            120.0
        } else {
            -120.0
        };
        let start = percent();
        wheel(up);
        let zoomed = percent();
        assert!(
            zoomed > start,
            "the wheel that scrolls a native page up zooms in: {start}% -> {zoomed}%"
        );
        wheel(-up);
        assert!(percent() < zoomed, "the other way zooms out");
    }

    #[test]
    fn the_loupe_stage_takes_the_viewer_keys() {
        use slint::platform::{PointerEventButton, WindowEvent};
        use slint::{LogicalPosition, SharedString};
        use std::cell::Cell;
        use std::rc::Rc;

        let app = page();
        let stage =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Photo stage")
                .next()
                .expect("the stage is named");
        let at = stage.absolute_position();
        let size = stage.size();
        let centre = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
        for event in [
            WindowEvent::PointerMoved { position: centre },
            WindowEvent::PointerPressed {
                position: centre,
                button: PointerEventButton::Left,
            },
            WindowEvent::PointerReleased {
                position: centre,
                button: PointerEventButton::Left,
            },
        ] {
            app.window().dispatch_event(event);
        }

        // The controller answers the keys; here the test stands in for it and
        // counts what the FocusScope on the stage hands over.
        let state = app.global::<crate::LoupeState>();
        let labels = Rc::new(Cell::new(0));
        let seen = labels.clone();
        state.on_toggle_labels(move || seen.set(seen.get() + 1));
        let boxes = Rc::new(Cell::new(0));
        let seen = boxes.clone();
        state.on_toggle_boxes(move || seen.set(seen.get() + 1));

        let press = |text: &str| {
            let text: SharedString = text.into();
            app.window()
                .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            app.window()
                .dispatch_event(WindowEvent::KeyReleased { text });
        };
        press("l");
        assert_eq!(
            labels.get(),
            0,
            "L has no part of its own: O shows the boxes with their labels"
        );
        press("o");
        assert_eq!(boxes.get(), 1, "O toggles the boxes");
        press("q");
        assert_eq!(
            (labels.get(), boxes.get()),
            (0, 1),
            "a key the viewer does not know is left alone"
        );
    }

    #[test]
    fn the_picture_sits_where_the_zoom_state_puts_it() {
        use slint::platform::WindowEvent;
        use slint::LogicalPosition;

        let app = page();
        let state = app.global::<crate::LoupeState>();
        state.set_picture_x(10.0);
        state.set_picture_y(20.0);
        state.set_picture_width(100.0);
        state.set_picture_height(50.0);
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
        let image = i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Photo")
            .next()
            .expect("the picture is named");
        // The title bar sits above the page, so the stage's own place is the
        // origin the picture is measured from (40 px down).
        let stage =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Photo stage")
                .next()
                .expect("the stage is named");
        let at = image.absolute_position();
        let origin = stage.absolute_position();
        let size = image.size();
        assert_eq!(
            (at.x - origin.x, at.y - origin.y),
            (10.0, 20.0),
            "the picture is where it was put"
        );
        assert_eq!((size.width, size.height), (100.0, 50.0));
    }

    #[test]
    fn fit_never_enlarges_a_small_photo() {
        // A 400 x 300 photo in a 1000 x 800 stage fills neither: its own
        // pixels, and 1:1 is the fit.
        let (image, scale1to1) = fit((1000.0, 800.0), (400.0, 300.0));
        assert_eq!(image, (400.0, 300.0));
        assert_eq!(scale1to1, 1.0);
        // A big photo is fitted inside and 1:1 is the enlargement back to it.
        let (image, scale1to1) = fit((1000.0, 800.0), (6000.0, 4000.0));
        assert!((image.0 - 1000.0).abs() < 1e-9 && (image.1 - 2000.0 / 3.0).abs() < 1e-9);
        assert!((scale1to1 - 6.0).abs() < 1e-9);
    }

    #[test]
    fn a_stage_reported_after_the_picture_refits_and_recentres_it() {
        // The screenshot geometry: the picture landed while the zoom
        // stage was still 0x0 (the stage's creation report reached
        // nobody — the controller's handler was not installed yet, and
        // a born-final size never changes again). Fit fell back to
        // 800x600 centred on 0x0, so only its bottom-right quadrant
        // showed, pinned to the stage's top-left corner.
        let mut zoom = Zoom::new((0.0, 0.0), (6000.0, 4000.0));
        zoom.rephoto((6000.0, 4000.0), (0.5, 0.5));
        assert_eq!(zoom.rect(), (-400.0, -300.0, 800.0, 600.0));
        // The late report (the stage re-reports when a picture lands)
        // resizes the zoom to the real stage: at fit the whole photo
        // fills the stage's width and is centred in both axes.
        zoom.resize((1000.0, 700.0));
        let (x, y, w, h) = zoom.rect();
        assert!((w - 1000.0).abs() < 1e-9, "fit fills the width: {w}x{h}");
        assert!(
            (h - 2000.0 / 3.0).abs() < 1e-9,
            "fit keeps the shape: {w}x{h}"
        );
        assert!(
            x.abs() < 1e-9 && ((y + h / 2.0) - 350.0).abs() < 1e-9,
            "centred: x={x} y={y} {w}x{h}"
        );
        assert!(x >= 0.0 && y >= 0.0, "nothing clipped: {x},{y}");
    }

    #[test]
    fn entering_the_loupe_opens_the_selected_frame_even_if_already_selected() {
        // The strip's selection is synced while the grid is up, so the
        // frame `e` lands on is already `selected` — but nothing has
        // opened it: no picture, no boxes, fit over a 0 natural size
        // (the black stage at 100%). It must still be opened.
        assert!(
            frame_needs_open(None, None, 42),
            "selected but never opened: open it"
        );
        assert!(
            !frame_needs_open(Some((42, false)), None, 42),
            "already shown: leave it (marks only)"
        );
        assert!(
            !frame_needs_open(None, Some(42), 42),
            "already decoding: do not ask twice"
        );
        assert!(
            frame_needs_open(Some((7, true)), Some(7), 42),
            "a different frame is up: open the selected one"
        );
    }

    /// The wheel convention is Slint's: the content follows the delta, so a
    /// wheel-down (negative `delta_y`) runs the strip toward later frames, and
    /// the only scroller under the pointer takes a vertical wheel sideways.
    /// The wheel goes in through the window's own `PointerScrolled` entry and
    /// the strip is read off the screen, by the selected frame's label.
    // TODO: the testing backend dispatches the wheel but the selected cell's
    // position does not change (12 -> 12), although the strip does scroll in
    // the running app (checked on a private X display, before and after
    // snapshots). The strip's Flickable content is not scrollable in this
    // headless window: find out why (cells are cut from a width the test has to
    // feed by hand) and drive it through real layout, then drop the ignore.
    #[test]
    #[ignore = "headless window never lays the strip out wide enough to scroll; verified live instead"]
    fn a_vertical_wheel_runs_the_loupe_filmstrip_along_in_the_wheels_direction() {
        use slint::platform::WindowEvent;
        use slint::{LogicalPosition, LogicalSize};
        let app = crate::testing::window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<crate::AppState>().set_page("review".into());
        app.global::<crate::Shell>().set_review_view("loupe".into());
        app.global::<crate::Shell>().set_strip_live(true);
        app.global::<crate::Shell>().set_strip_hidden(false);
        let _services = install(&app, None, None, false);
        let library = Library::new(std::env::temp_dir().join("conrod-strip-wheel"), FIRST_ID, 0);
        let album = rows(&library, 200);
        assert!(feed(&app, &album, album[100].id, true));
        // The strip reports its width when it is built, which is before the
        // test's services listen; say it again so the window of cells is cut.
        app.global::<LoupeState>().invoke_strip_view_changed(1440.0);
        for _ in 0..3 {
            slint::platform::update_timers_and_animations();
        }
        let find = |label: &str| {
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, label).next()
        };
        let hide = find("Hide the filmstrip").expect("the filmstrip is drawn");
        let at = hide.absolute_position();
        let over = LogicalPosition::new(at.x - 300.0, at.y + 50.0);
        let cell_x = || {
            app.window()
                .dispatch_event(WindowEvent::PointerMoved { position: over });
            slint::platform::update_timers_and_animations();
            let cells = i_slint_backend_testing::ElementHandle::find_by_element_type_name(
                &app,
                "StripCell",
            )
            .collect::<Vec<_>>();
            assert!(!cells.is_empty(), "the strip draws its cells");
            cells
                .iter()
                .find(|cell| cell.accessible_item_selected() == Some(true))
                .expect("the selected frame's cell is drawn")
                .absolute_position()
                .x
        };
        let wheel = |delta_y: f32| {
            app.window().dispatch_event(WindowEvent::PointerScrolled {
                position: over,
                delta_x: 0.0,
                delta_y,
            });
            slint::platform::update_timers_and_animations();
        };
        let before = cell_x();
        wheel(-120.0);
        let down = cell_x();
        assert!(
            down < before - 60.0,
            "wheel-down moves the content left: {before} -> {down}"
        );
        wheel(120.0);
        let up = cell_x();
        assert!(
            (up - before).abs() < 1.0,
            "wheel-up moves it back: {down} -> {up}, was {before}"
        );
    }

    #[test]
    fn the_filmstrip_windows_and_labels_neighboring_bursts_without_changing_album_indices() {
        let app = crate::testing::window();
        app.global::<crate::AppState>().set_page("review".into());
        app.global::<crate::Shell>().set_review_view("grid".into());
        let _services = install(&app, None, None, false);
        let library = Library::new(std::env::temp_dir().join("conrod-strip-order"), FIRST_ID, 0);
        let mut album = rows(&library, 4000);
        for (i, row) in album.iter_mut().enumerate() {
            row.burst = Some((i as i64 / 10 + 1, 400));
            row.cover = i % 10 == 4;
        }
        assert!(feed(&app, &album, album[2003].id, true));
        let state = app.global::<LoupeState>();
        assert_eq!(state.get_selected(), 2003);
        assert_eq!(state.get_position(), "Frame 4 of 10 · burst 201 of 400");
        assert_eq!(state.get_strip_first(), 1760);
        assert_eq!(
            state.get_frames().row_count(),
            650,
            "24 bursts before, 40 after"
        );
        assert!(state.get_strip_head().as_str().starts_with("Burst 201"));
        let cells = |state: &LoupeState<'_>| state.get_strip_indices().iter().collect::<Vec<_>>();
        // The burst on the stage shows its frames, the others the cover their
        // card on the wall has.
        let folded = |bursts: std::ops::Range<i32>| bursts.map(|burst| burst * 10 + 4);
        let wanted: Vec<i32> = folded(0..24)
            .chain(240..250)
            .chain(folded(25..65))
            .collect();
        assert_eq!(cells(&state), wanted);
        assert_eq!(state.get_expanded_burst(), 201);
        assert_eq!(state.get_strip_selected(), 27);
        assert_eq!(state.get_frames().row_data(4).unwrap().burst_count, 10);
        // Folded bursts sit one plain gap apart, the open one has a gutter.
        let shape = state.get_strip_shape();
        let gap = |cell: i32| {
            let (a, b) = (
                state.invoke_strip_place(cell, shape),
                state.invoke_strip_place(cell + 1, shape),
            );
            b.x - a.x - a.width
        };
        assert!(gap(3) < 16.0, "no gutter between folded bursts");
        assert!(gap(23) >= 32.0, "a real gutter before the open burst");
        assert!(gap(33) >= 32.0, "and after");

        // The next burst opens and this one folds behind the person; the
        // window, and so every other cell, stays.
        focus(&app, Some(album[2010].id));
        let wanted: Vec<i32> = folded(0..25)
            .chain(250..260)
            .chain(folded(26..65))
            .collect();
        assert_eq!(cells(&state), wanted);
        assert_eq!(state.get_strip_first(), 1760);

        // Near its end the window is cut anew.
        focus(&app, Some(album[2350].id));
        assert_eq!(state.get_strip_first(), 2110, "burst 236, 24 bursts back");
        assert_eq!(
            state.get_frames().row_data(240).unwrap().id,
            album[2350].id as i32
        );
        assert_eq!(state.get_frames().row_count(), 650);
    }

    #[test]
    fn on_a_wall_of_single_photos_the_strip_folds_nothing() {
        let app = crate::testing::window();
        app.global::<crate::AppState>().set_page("review".into());
        let _services = install(&app, None, None, false);
        let library = Library::new(std::env::temp_dir().join("conrod-strip-flat"), FIRST_ID, 0);
        let album = rows(&library, 12);
        assert!(feed(&app, &album, album[6].id, false));
        let state = app.global::<LoupeState>();
        assert_eq!(
            state.get_strip_indices().iter().collect::<Vec<_>>(),
            (0..12).collect::<Vec<_>>()
        );
        assert_eq!(state.get_position(), "Frame 7 of 12");
        assert!(
            state.get_frames().iter().all(|row| row.burst_count == 0),
            "no cell stands for a burst"
        );
        // The same photos on a stacked wall are another strip.
        assert!(feed(&app, &album, album[6].id, true));
        assert_eq!(
            state.get_strip_indices().iter().collect::<Vec<_>>(),
            [1, 5, 6, 7, 8, 9, 11]
        );
        assert_eq!(state.get_position(), "Frame 2 of 5 · burst 2 of 3");
    }

    /// The strip marks a suggested photo only where its burst gave a choice.
    #[test]
    fn a_photo_without_a_burst_is_not_marked_as_the_suggested_one() {
        let library = Library::new(
            std::env::temp_dir().join("conrod-loupe-single"),
            FIRST_ID,
            0,
        );
        let mut album = rows(&library, 4);
        for (row, burst) in album
            .iter_mut()
            .zip([Some((1, 2)), Some((1, 2)), None, None])
        {
            row.burst = burst;
            row.kept = true;
            row.picked = false;
        }
        album[3].picked = true;
        let kept: Vec<_> = frame_model(&album, true)
            .iter()
            .map(|row| row.kept)
            .collect();
        assert_eq!(kept, [true, true, false, true]);
    }

    #[test]
    fn a_mark_on_the_frame_on_the_stage_leaves_it_and_its_zoom_there() {
        let app = crate::testing::window();
        app.global::<crate::AppState>().set_page("review".into());
        app.global::<crate::Shell>().set_review_view("loupe".into());
        let _services = install(&app, None, None, false);
        let library = Library::new(std::env::temp_dir().join("conrod-loupe-mark"), FIRST_ID, 0);
        let mut album = rows(&library, 12);
        assert!(feed(&app, &album, album[6].id, true));
        let state = app.global::<LoupeState>();
        state.invoke_stage_sized(1200.0, 800.0);
        state.invoke_preset("1:1".into());
        assert_eq!(state.get_zoom_percent(), "100%");
        album[6].stars = 5;
        album[6].kept = true;
        album[6].picked = true;
        assert!(feed(&app, &album, album[6].id, true));
        assert_eq!(state.get_zoom_percent(), "100%", "still in the zoom");
        assert!(state.get_picked());
        let cell = state
            .get_frames()
            .row_data(6 - state.get_strip_first() as usize)
            .unwrap();
        assert_eq!((cell.stars, cell.kept), (5, true), "the strip says it too");
        // Another photo opens at the same zoom, and leaving the loupe ends it.
        state.invoke_step_frame(1);
        assert_eq!(state.get_zoom_percent(), "100%");
        left(&app);
        assert!(state.get_at_fit());
    }

    #[test]
    fn a_zoom_stays_on_the_subject_from_photo_to_photo() {
        let spec = |label: &str, frac| BoxSpec {
            id: 1,
            label: label.into(),
            frac,
        };
        let near =
            |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6;
        let car = [
            spec("car 18", [0.2, 0.4, 0.4, 0.6]),
            spec("plate", [0.36, 0.48, 0.4, 0.52]),
        ];
        let later = [
            spec("car 7", [0.0, 0.0, 0.1, 0.1]),
            spec("car 18", [0.6, 0.3, 0.8, 0.5]),
        ];

        let mut zoom = Zoom::new((1000.0, 800.0), (6000.0, 4000.0));
        zoom.rephoto((6000.0, 4000.0), (0.3, 0.5));
        assert_eq!(
            zoom.view,
            View::identity(),
            "a stage at fit opens the next photo at fit"
        );

        // On the car's nose, at 1:1: the next photo opens on its nose.
        let nose = (0.38, 0.5);
        zoom.zoom_to(zoom.scale1to1, Some(zoom.on_stage(nose)), true);
        assert!(near(zoom.middle(), nose));
        let at = follow(zoom.middle(), &car, &later);
        assert!(near(at, (0.78, 0.4)), "{at:?}");
        zoom.rephoto((3000.0, 2000.0), at);
        assert!(near(zoom.middle(), at));
        assert!(
            (zoom.view.scale - zoom.scale1to1).abs() < 1e-9,
            "1:1 of a smaller photo too"
        );

        // Off every subject, or with nothing to follow, the place stays.
        assert_eq!(follow((0.9, 0.9), &car, &later), (0.9, 0.9));
        assert_eq!(follow(nose, &car, &[]), nose);
        // The frame's own subject stands in when its number was not read.
        let unread = [spec("car", [0.5, 0.4, 0.7, 0.6])];
        assert!(near(follow(nose, &car, &unread), (0.68, 0.5)));
        // At a photo's edge the view stops at the edge.
        zoom.rephoto((3000.0, 2000.0), (0.0, 0.0));
        let (x, y, ..) = zoom.rect();
        assert!(x.abs() < 1e-9 && y.abs() < 1e-9, "{x},{y}");
    }

    #[test]
    fn the_fit_picture_is_as_large_as_the_stage_can_show() {
        assert_eq!(fit_px((1840.0, 1220.0), 1.0), 1920);
        assert_eq!(fit_px((1840.0, 1220.0), 2.0), 3840);
        assert_eq!(
            fit_px((2560.0, 1000.0), 1.0),
            1600,
            "a wide stage is as tall as it is"
        );
        assert_eq!(
            fit_px((600.0, 1100.0), 1.0),
            1280,
            "and a tall one holds an upright photo"
        );
        assert_eq!(fit_px((5000.0, 4000.0), 2.0), 5120);
    }

    #[test]
    fn a_strip_that_changes_in_the_middle_keeps_its_ends() {
        for (before, after) in [
            (vec![1, 2, 3], vec![1, 2, 3]),
            (vec![], vec![4, 5]),
            (vec![4, 5], vec![]),
            (vec![0, 14, 20, 21, 22, 34], vec![0, 14, 24, 30, 31, 34]),
            (vec![1, 1, 1], vec![1, 1]),
        ] {
            let model = VecModel::from(before.clone());
            splice(&model, &after);
            assert_eq!(model.iter().collect::<Vec<_>>(), after, "from {before:?}");
        }
    }

    #[test]
    fn a_missing_view_falls_back_to_the_thumbnail_beside_it() {
        // The cold mock album: painters write every thumbnail before any
        // loupe view, so the first `e` can name view-1004.jpg while only
        // thumb-1004.jpg exists. Decoding the thumbnail shows the frame
        // (stretched to fit) instead of failing the open black.
        let dir = std::env::temp_dir().join(format!("conrod-decoded-view-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let view = dir.join("view-1004.jpg");
        let thumb = dir.join("thumb-1004.jpg");
        assert_eq!(
            decoded_view(&view, 1004),
            view,
            "neither painted: the row path stands (the decode fails, \
             and that failure is reported so a later ask retries)"
        );
        std::fs::write(&thumb, b"x").unwrap();
        assert_eq!(
            decoded_view(&view, 1004),
            thumb,
            "the painted thumbnail serves"
        );
        // A thumb-named row still upgrades once its view is painted.
        assert_eq!(decoded_view(&thumb, 1004), thumb);
        std::fs::write(&view, b"x").unwrap();
        assert_eq!(decoded_view(&view, 1004), view, "the painted view wins");
        assert_eq!(
            decoded_view(&thumb, 1004),
            view,
            "and upgrades the thumbnail row"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cold_demo_opens_from_the_thumbnails_its_install_painted() {
        // The cold `--page loupe-demo` start: no view exists when
        // `open_frame` runs, so the open used to fail black. The installer
        // paints the strip's thumbnails first now; the viewer's resolver
        // must find each row's thumbnail while its view is still unpainted.
        let dir = std::env::temp_dir().join(format!("conrod-cold-loupe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let library = Library::new(dir.clone(), FIRST_ID, 0);
        library.render_thumbs(FIRST_ID, 3).unwrap();
        let rows = rows(&library, 3);
        for row in &rows {
            assert!(
                !std::path::Path::new(&library.view(row.id)).exists(),
                "the full view is still on the background pass: {}",
                row.id
            );
            let decoded = decoded_view(&row.view, row.id);
            assert_eq!(decoded, PathBuf::from(library.thumb(row.id)));
            assert!(image::open(&decoded).is_ok(), "the open can decode it");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_thumbnail_fallback_never_shrinks_the_stage() {
        // The real library shape: every frame has a thumb file, none has a
        // cached preview, so the picture that lands as "full" is the
        // 320 px thumbnail. It must render (at the row's fit size) without
        // ever becoming the photo's natural size.
        assert!(!is_full_size((320.0, 213.0), (6000.0, 4000.0)));
        assert!(is_full_size((6000.0, 4000.0), (6000.0, 4000.0)));
        assert!(
            is_full_size((320.0, 213.0), (0.0, 0.0)),
            "an unknown row size trusts the decode"
        );
        assert!(!is_full_size((0.0, 0.0), (6000.0, 4000.0)));
        // Through the guard, a thumb landing leaves the fit untouched: the
        // picture fills the stage width instead of shrinking to 320 px.
        let mut zoom = Zoom::new((1000.0, 700.0), (6000.0, 4000.0));
        if is_full_size((320.0, 213.0), zoom.natural) {
            zoom.natural = (320.0, 213.0);
            zoom.resize((1000.0, 700.0));
        }
        let (_, _, w, h) = zoom.rect();
        assert!(
            (w - 1000.0).abs() < 1e-9 && (h - 2000.0 / 3.0).abs() < 1e-9,
            "fit fills the stage: {w}x{h}"
        );
        // And a real full-size decode still takes over when one exists.
        if is_full_size((6000.0, 4000.0), zoom.natural) {
            zoom.natural = (6000.0, 4000.0);
            zoom.resize((1000.0, 700.0));
        }
        assert_eq!(zoom.natural, (6000.0, 4000.0));
    }

    #[test]
    fn a_wheel_zoom_keeps_the_point_under_the_cursor() {
        let mut zoom = Zoom::new((1000.0, 800.0), (3000.0, 2000.0));
        zoom.zoom_to(2.0, Some((100.0, 100.0)), false);
        // A point of the photo, and where the stage shows it.
        let point = (0.32, 0.41);
        let before = zoom.on_stage(point);
        let back = zoom.under(before);
        assert!(
            (back.0 - point.0).abs() < 1e-9 && (back.1 - point.1).abs() < 1e-9,
            "{point:?} -> {back:?}"
        );
        // Zoom again about the point under the cursor.
        zoom.zoom_factor(2.0, before);
        let after = zoom.on_stage(point);
        assert!(
            (after.0 - before.0).abs() < 1e-9 && (after.1 - before.1).abs() < 1e-9,
            "{before:?} -> {after:?}"
        );
    }

    #[test]
    fn a_pan_stops_at_the_photos_edges() {
        let mut zoom = Zoom::new((1000.0, 800.0), (3000.0, 2000.0));
        zoom.zoom_to(4.0, None, false);
        zoom.pan(10_000.0, 10_000.0);
        let (x, y, w, h) = zoom.rect();
        assert!(
            (x + w / 2.0 - (500.0 + (w - 1000.0) / 2.0)).abs() < 1e-9,
            "held at the right edge"
        );
        assert!(
            (y + h / 2.0 - (400.0 + (h - 800.0) / 2.0)).abs() < 1e-9,
            "held at the bottom"
        );
        zoom.pan(-20_000.0, -20_000.0);
        let (x, y, w, h) = zoom.rect();
        assert!(
            (x + w / 2.0 - (500.0 - (w - 1000.0) / 2.0)).abs() < 1e-9,
            "held at the left"
        );
        assert!(
            (y + h / 2.0 - (400.0 - (h - 800.0) / 2.0)).abs() < 1e-9,
            "held at the top"
        );
        // A fit has nowhere to go.
        zoom.preset("fit");
        zoom.pan(200.0, 200.0);
        assert_eq!(zoom.view, View::identity());
    }

    #[test]
    fn the_filmstrip_keeps_the_current_frame_in_view() {
        let layout = strip::Layout::new(60, 70.0, |_| LANDSCAPE);
        let view = 700.0;
        for selected in [0, 9, 40, 59] {
            let scroll = layout.reveal(0.0, view, selected);
            let (left, width) = layout.place(selected).unwrap();
            assert!(
                left - strip::PAD >= scroll - 0.001
                    && left + width + strip::PAD <= scroll + view + 0.001,
                "frame {selected} at {left}..{} not in {scroll}..{}",
                left + width,
                scroll + view
            );
        }
    }

    #[test]
    fn a_dashed_box_walks_all_four_sides_in_segments() {
        let path = dashed_box(100.0, 50.0);
        // The perimeter is 300: dashes of 6 and gaps of 4 leave 30 segments.
        assert_eq!(path.matches('M').count(), 30);
        assert!(path.starts_with("M 0 0 L 6 0"));
        assert!(path.ends_with(' '));
    }

    #[test]
    fn the_default_strip_follows_the_window() {
        assert_eq!(strip_default(1440.0), 112.0, "compact under 1600");
        assert_eq!(strip_default(1200.0), 112.0);
        assert_eq!(strip_default(1800.0), 124.0);
        assert_eq!(strip_default(2560.0), 140.0, "large from 2400");
        assert_eq!(strip_most(800.0, 120.0), 230.0);
        assert_eq!(strip_most(100.0, 96.0), 88.0, "never under the least");
    }

    #[test]
    fn stage_cursor_picks_zoom_in_zoom_out_grabbing_and_default() {
        use slint::winit_030::winit::window::CursorIcon;
        assert_eq!(stage_cursor_icon(false, false, false), CursorIcon::Default);
        assert_eq!(stage_cursor_icon(false, true, true), CursorIcon::Default);
        assert_eq!(stage_cursor_icon(true, false, false), CursorIcon::ZoomIn);
        assert_eq!(stage_cursor_icon(true, false, true), CursorIcon::ZoomIn);
        assert_eq!(stage_cursor_icon(true, true, false), CursorIcon::ZoomOut);
        assert_eq!(stage_cursor_icon(true, true, true), CursorIcon::Grabbing);
    }
}
