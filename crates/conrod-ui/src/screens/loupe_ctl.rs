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
//! filmstrip and `PreviewService` for the stage (fit first, then full), their
//! deliveries marshalled to the event loop where a `slint::Image` may be made.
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

    /// A new frame: its own shape, at fit.
    pub(crate) fn rephoto(&mut self, natural: (f64, f64)) {
        self.natural = natural;
        self.view = View::identity();
        let (image, scale1to1) = fit(self.stage, natural);
        self.image = image;
        self.scale1to1 = scale1to1;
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

/// The whole demo's state. Plain data and service-free, so a callback that
/// must be `Send` (the preview's) can hold it behind a lock.
struct Inner {
    frames: Vec<FrameRow>,
    selected: usize,
    zoom: Zoom,
    boxes: Vec<BoxSpec>,
    af: Option<[f64; 4]>,
    show_boxes: bool,
    show_labels: bool,
    /// -1 for none, else the box the F key is on.
    focus: i32,
    strip: strip::Layout,
    strip_range: std::ops::Range<usize>,
    // Album indices of the covers and the frames in the unfolded burst.
    strip_indices: Vec<usize>,
    expanded_burst: Option<i64>,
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
    /// What the stage shows now: the frame and how sharp its picture is.
    shown: Option<(i64, bool)>,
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

/// A fingerprint of the strip's frames and marks: a feed rebuilds the model
/// only when this changes, so a publish on every key press costs a scan.
pub(crate) fn signature(rows: &[FrameRow]) -> u64 {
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
    }
    add(rows.len() as u64);
    hash
}

/// The rows of the window's strip, as the strip model draws them.
fn frame_model(rows: &[FrameRow]) -> Vec<FilmFrame> {
    rows.iter()
        .enumerate()
        .map(|(i, row)| FilmFrame {
            burst: row.burst.map(|(number, _)| number as i32).unwrap_or(0),
            burst_start: i == 0 || rows[i - 1].burst != row.burst,
            burst_count: if row.burst.is_some() && (i == 0 || rows[i - 1].burst != row.burst) {
                rows[i..].iter().take_while(|other| other.burst == row.burst).count() as i32
            } else { 0 },
            id: row.id as i32,
            name: row.name.clone().into(),
            image: slint::Image::default(),
            failed: false,
            kept: row.kept,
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
        if let Some(row) = inner.strip_indices.get(index as usize).and_then(|&i| inner.frames.get(i)) {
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

/// Hand the Review page's visible frames and current frame to the loupe. The
/// strip and the stage are rebuilt only when the rows or their marks change;
/// a publish that only moved the selection re-opens one frame. Returns
/// false when the loupe is not installed yet, so the caller does not record
/// the rows as fed and suppress the next real feed.
pub fn feed(app: &App, rows: &[FrameRow], selected: i64) -> bool {
    let Some(live) = LIVE.with(|live| live.borrow().clone()) else {
        return false;
    };
    // The explicit demo page owns its mock burst: Review's adoption feed must
    // not replace it, or the only picture it opened is cleared (see
    // [`demo_page`]). Still report the feed as taken so Review does not retry.
    if demo_page(app, "loupe") {
        return true;
    }
    let wanted = signature(rows);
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
            inner.expanded_burst = None;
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
    {
        let mut inner = lock(&live.shared);
        inner.signature = wanted;
        inner.generation += 1;
        if inner.frames.first().map(|r| r.id) != rows.first().map(|r| r.id) {
            inner.expanded_burst = None;
        }
        inner.frames = rows.to_vec();
        inner.strip_photo = inner.strip_photo.max(40.0);
        inner.selected = rows
            .iter()
            .position(|row| row.id == selected)
            .unwrap_or(inner.selected.min(rows.len().saturating_sub(1)));
        relayout(&mut inner, false);
        inner.shown = None;
        inner.opening = None;
        // The old album's boxes and AF belong to frames this list no longer
        // has; the stage is either hidden or about to open the new frame.
        inner.boxes.clear();
        inner.af = None;
    }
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
        let index = lock(&live.shared).selected;
        open_frame(app, &live.shared, index, &live.preview);
    } else {
        // The loupe is hidden, but its words, marks and picture were the old
        // album's until now. Clear the picture and name the new selection
        // without decoding: the stage opens it when the loupe is shown.
        app.global::<LoupeState>().set_picture(slint::Image::default());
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
    let (generation, px, requests) = {
        let inner = lock(&live.shared);
        (inner.generation, thumb_px(&inner), thumb_requests(&inner))
    };
    ask_thumbs(&live.thumbs, requests, generation, px);
}

/// Move only the strip's selection to a frame Review names — its ring, its
/// words and its scroll, plus the thumbnails of the window it reveals —
/// without decoding the stage's picture or opening the frame. Compare's
/// filmstrip region reads this same strip state, so an arrow move there
/// re-rings the strip at once while compare owns the pictures.
pub fn select_only(app: &App, id: i64) {
    let Some(live) = LIVE.with(|live| live.borrow().clone()) else {
        return;
    };
    let moved = {
        let mut inner = lock(&live.shared);
        let Some(index) = inner.frames.iter().position(|row| row.id == id) else {
            return;
        };
        if inner.selected == index {
            false
        } else {
            inner.selected = index;
            relayout(&mut inner, false);
            true
        }
    };
    let (generation, px, requests) = {
        let inner = lock(&live.shared);
        (inner.generation, thumb_px(&inner), thumb_requests(&inner))
    };
    ask_thumbs(&live.thumbs, requests, generation, px);
    if moved {
        show_frame_words(app, &live.shared);
    }
    apply(app, &live.shared);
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

/// Where the stage is in the strip: "Frame 3 of 24", plus its burst when the
/// payload knows it.
fn position_words(inner: &Inner) -> String {
    let index = inner.selected as i64;
    let total = inner.frames.len() as i64;
    match inner.frames.get(inner.selected).and_then(|row| row.burst) {
        Some((number, bursts)) => {
            conrod_view::filmstrip::burst_position_label(index, total, number, bursts)
        }
        None => conrod_view::filmstrip::position_label(index, total),
    }
}

/// Rebuild the strip's layout from the frames and the pictures' height,
/// keeping the view steady under the new cells (or revealing the selection
/// when the selection is what changed).
/// How many bursts the strip keeps either side of the current one. A
/// folded burst is one cell, so this is about a strip and a half of cells
/// each way at the default height: the strip reads as the album running
/// past, as Lightroom's does, while only this window is ever instantiated.
const STRIP_BEFORE: i64 = 24;
const STRIP_AFTER: i64 = 40;

fn burst_range(frames: &[FrameRow], selected: usize) -> std::ops::Range<usize> {
    if frames.is_empty() { return 0..0; }
    let mut starts = vec![0];
    for i in 1..frames.len() {
        if frames[i].burst != frames[i - 1].burst { starts.push(i); }
    }
    let group = starts.partition_point(|&i| i <= selected).saturating_sub(1);
    let window = conrod_view::filmstrip::burst_window(
        starts.len() as i64, group as i64, STRIP_BEFORE, STRIP_AFTER,
    );
    starts[window.from]..starts.get(window.to).copied().unwrap_or(frames.len())
}

fn relayout(inner: &mut Inner, keep_view: bool) {
    let range = burst_range(&inner.frames, inner.selected);
    let same_window = range == inner.strip_range;
    inner.strip_range = range;
    let rows = &inner.frames;
    let indices: Vec<_> = inner.strip_range.clone().filter(|&i| {
        rows[i].burst.is_none() || i == inner.strip_range.start || rows[i].burst != rows[i - 1].burst
            || rows[i].burst.map(|b| b.0) == inner.expanded_burst
    }).collect();
    // The wider burst gutter sets an open burst apart from its neighbours;
    // folded bursts sit one plain gap apart, as Lightroom's strip does (an
    // album of single frames would otherwise be all gutter).
    let expanded = inner.expanded_burst;
    let opened = |row: usize| rows[row].burst.map(|b| b.0) == expanded && expanded.is_some();
    let after = strip::Layout::grouped(indices.len(), inner.strip_photo,
        |i| rows[indices[i]].aspect, |i| {
            i > 0
                && rows[indices[i]].burst != rows[indices[i - 1]].burst
                && (opened(indices[i]) || opened(indices[i - 1]))
        });
    let view = inner.strip_view;
    let offset = -inner.strip_x;
    let selected = indices.partition_point(|&i| i <= inner.selected).saturating_sub(1) as i32;
    inner.strip_indices = indices;
    let scroll = if keep_view && same_window && inner.strip.len() == after.len() {
        strip::held(&inner.strip, &after, offset, view, selected)
    } else {
        after.reveal(offset, view, selected)
    };
    inner.strip = after;
    inner.strip_x = -scroll;
    inner.strip_shape += 1;
}

fn sync_strip_model(app: &App, shared: &Shared, force: bool) {
    let state = app.global::<LoupeState>();
    let (indices, expanded, selected) = {
        let inner = lock(shared);
        let indices: Vec<i32> = inner.strip_indices.iter().map(|&i| (i - inner.strip_range.start) as i32).collect();
        let selected = inner.strip_indices.partition_point(|&i| i <= inner.selected).saturating_sub(1);
        (indices, inner.expanded_burst.unwrap_or(0) as i32, selected as i32)
    };
    if !state.get_strip_indices().iter().eq(indices.iter().copied()) {
        state.set_strip_indices(ModelRc::new(VecModel::from(indices)));
    }
    state.set_strip_selected(selected);
    state.set_expanded_burst(expanded);
    let (first, count) = {
        let inner = lock(shared);
        (inner.strip_range.start, inner.strip_range.len())
    };
    if force || state.get_strip_first() != first as i32 || state.get_frames().row_count() != count {
        let rows = {
            let inner = lock(shared);
            frame_model(&inner.frames[inner.strip_range.clone()])
        };
        state.set_strip_first(first as i32);
        state.set_frames(ModelRc::new(VecModel::from(rows)));
    }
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
    strip_next: String,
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
        strip_next: inner.frames.get(inner.selected).and_then(|row| row.burst)
            .filter(|(number, total)| number < total)
            .map(|(number, _)| format!("Burst {} ›", number + 1)).unwrap_or_default(),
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
    state.set_strip_next(shown.strip_next.into());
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
        if (inner.strip_height - height).abs() <= 0.01
            && (inner.strip_photo - photo).abs() <= 0.01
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
    state.set_rejected(row.culled);
    state.set_caption(row.name.clone().into());
    state.set_position(position_words(&inner).into());
}

/// Open frame `index`: its shape, its boxes, its picture, and its neighbours
/// warmed.
fn open_frame(app: &App, shared: &Shared, index: usize, preview: &Arc<PreviewService>) {
    let (id, neighbours) = {
        let mut inner = lock(shared);
        if inner.frames.is_empty() {
            return;
        }
        let index = index.min(inner.frames.len().saturating_sub(1));
        inner.selected = index;
        inner.focus = -1;
        inner.shown = None;
        inner.opening = Some(inner.frames[index].id);
        let row = inner.frames[index].clone();
        inner.zoom.rephoto((row.width, row.height));
        inner.boxes = row.boxes.clone();
        inner.af = row.af;
        relayout(&mut inner, false);
        let neighbours: Vec<i64> = [index.wrapping_sub(1), index + 1]
            .into_iter()
            .filter_map(|at| inner.frames.get(at).map(|row| row.id))
            .collect();
        (row.id, neighbours)
    };
    show_frame_words(app, shared);
    apply(app, shared);
    let state = app.global::<LoupeState>();
    let thumb = state.get_frames().row_data(index.saturating_sub(state.get_strip_first() as usize))
        .filter(|row| row.id as i64 == id && row.image.size().width > 0).map(|row| row.image)
        .or_else(|| crate::screens::review::cached_thumb(id));
    state.set_picture(thumb.unwrap_or_default());
    state.set_loading(true);
    // The sharp view is on its way until a full-size picture lands, or the
    // warmer says it could not make one. The demo page makes none.
    state.set_sharpening(!demo_page(app, "loupe"));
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
    preview.open(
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
    preview.prefetch(&neighbours);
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

/// A warmed view file landed: re-open the frame if it is still the one on
/// show, forgetting the thumbnail decode the open fell back to.
pub(crate) fn frame_warmed(app: &App, id: i64, made: bool) {
    if !viewer_shown(app, "loupe") || demo_page(app, "loupe") {
        return;
    }
    if !made {
        // No sharp view will come for this frame: stop saying one is.
        let current = LIVE.with(|live| {
            live.borrow().as_ref().and_then(|live| {
                let inner = lock(&live.shared);
                inner.frames.get(inner.selected).map(|row| row.id)
            })
        });
        if current == Some(id) {
            app.global::<LoupeState>().set_sharpening(false);
        }
        return;
    }
    let Some(live) = LIVE.with(|live| live.borrow().clone()) else {
        return;
    };
    let index = {
        let inner = lock(&live.shared);
        inner.frames.iter().position(|row| row.id == id)
    };
    let Some(index) = index else { return };
    if lock(&live.shared).selected != index {
        return;
    }
    live.preview.forget(id);
    open_frame(app, &live.shared, index, &live.preview);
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
/// (the idle-redraw gotcha: an unchanged Image is never set).
fn picture_landed(app: &App, shared: &Shared, expected: i64, image: slint::Image, full: bool) {
    let size = image.size();
    let sharp;
    {
        let mut inner = lock(shared);
        let Some(row) = inner.frames.get(inner.selected) else {
            return;
        };
        let id = row.id;
        if id != expected {
            return;
        }
        if inner.shown == Some((id, full)) {
            return;
        }
        sharp = full
            && is_full_size(
                (size.width as f64, size.height as f64),
                (row.width, row.height),
            );
        if sharp {
            // The full picture is the photo's true size: the stage's 1:1
            // scale is read from it from now on. A thumbnail fallback (no
            // cached preview yet) is shown at the fit size instead and
            // leaves the row's own size in charge.
            inner.zoom.natural = (size.width as f64, size.height as f64);
            let stage = inner.zoom.stage;
            inner.zoom.resize(stage);
        }
        inner.shown = Some((id, full));
        if inner.opening == Some(id) {
            inner.opening = None;
        }
    }
    app.global::<LoupeState>().set_picture(image);
    app.global::<LoupeState>().set_loading(false);
    if sharp {
        app.global::<LoupeState>().set_sharpening(false);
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
        inner.frames[inner.strip_range.clone()].iter().position(|row| row.id == id)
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
        (inner.frames[inner.strip_range.clone()].iter().position(|row| row.id == id),
         inner.opening == Some(id) && inner.shown.is_none())
    };
    let Some(index) = index else { return };
    let state = app.global::<LoupeState>();
    let model = state.get_frames();
    if let Some(mut row) = model.row_data(index) {
        row.image = picture.to_image();
        if pending { state.set_picture(row.image.clone()); }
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
    state.set_frames(ModelRc::new(VecModel::from(frame_model(&frames_rows))));
    state.set_boxes(ModelRc::new(VecModel::from(Vec::<LoupeBox>::new())));
    state.set_strip_photo(76.0);
    state.set_strip_height(112.0);
    // The stage can always go back to a grid from here: the Grid pill
    // and G, as on the integrated review loupe.
    state.set_closable(true);
    if !frames_rows.is_empty() {
        state.set_strip_head(strip_head(&frames_rows).into());
    }
    state.set_strip_next("".into());

    let (first_w, first_h) = frames_rows
        .first()
        .map(|row| (row.width, row.height))
        .unwrap_or((0.0, 0.0));
    let first_zoom = Zoom::new((0.0, 0.0), (first_w, first_h));
    let strip = strip::Layout::new(0, 76.0, |_| 0.0);
    let has_frames = !frames_rows.is_empty();
    let initial = signature(&frames_rows);
    let shared: Shared = Arc::new(Mutex::new(Inner {
        frames: frames_rows,
        selected: 0,
        zoom: first_zoom,
        boxes: Vec::new(),
        af: None,
        show_boxes: true,
        show_labels: true,
        focus: -1,
        strip,
        strip_range: 0..0,
        strip_indices: Vec::new(),
        expanded_burst: None,
        strip_photo: 76.0,
        strip_view: 0.0,
        strip_x: 0.0,
        strip_shape: 0,
        strip_hidden: false,
        strip_height: 112.0,
        sized: false,
        preset: zoom_preset.map(str::to_owned),
        shown: None,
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
        PreviewSettings::default(),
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
        });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        let preview = preview.clone();
        app.global::<LoupeState>().on_select_frame(move |index| {
            let Some(app) = weak.upgrade() else { return };
            open_frame(&app, &shared, index.max(0) as usize, &preview);
        });
    }
    // The stage reports its size: the zoom's stage, and the strip's height
    // against the window's.
    {
        let weak = app.as_weak();
        let shared = shared.clone();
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
                let preferred_strip = app.global::<LoupeState>().get_strip_height() as f32;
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
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        let thumbs = thumbs.clone();
        state.on_toggle_burst(move |number| {
            let Some(app) = weak.upgrade() else { return };
            let (generation, px, requests) = {
                let mut inner = lock(&shared);
                let burst = Some(i64::from(number));
                inner.expanded_burst = if inner.expanded_burst == burst { None } else { burst };
                relayout(&mut inner, false);
                if let Some(at) = inner.strip_indices.iter().position(|&i| inner.frames[i].burst.map(|b| b.0) == burst) {
                    inner.strip_x = -inner.strip.reveal(-inner.strip_x, inner.strip_view.max(1.0), at as i32);
                }
                (inner.generation, thumb_px(&inner), thumb_requests(&inner))
            };
            apply(&app, &shared);
            ask_thumbs(&thumbs, requests, generation, px);
        });
    }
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
                if i == inner.selected { VISIBLE } else { PREFETCH },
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
            assert!((lx - cx).abs() <= 0.5, "the words are off the cap's middle across: {lx} v {cx}");
            assert!((ly - cy).abs() <= 0.5, "the words are off the cap's middle down: {ly} v {cy}");
        }
        // Each bar toggle's cap sits on the toggle's middle, not at its top.
        let toggles: Vec<_> = ElementHandle::find_by_element_type_name(&app, "BarToggle").collect();
        assert!(!toggles.is_empty(), "the loupe bar draws its toggles");
        for toggle in &toggles {
            let (_, pill_y) = middle(toggle);
            let at = toggle.absolute_position();
            let size = toggle.size();
            let cap = caps
                .iter()
                .find(|cap| {
                    let (x, y) = middle(cap);
                    x >= at.x && x <= at.x + size.width && y >= at.y && y <= at.y + size.height
                })
                .expect("the toggle's key cap is inside it");
            let (_, cap_y) = middle(cap);
            assert!((cap_y - pill_y).abs() <= 0.5, "a cap is off its toggle's middle: {cap_y} v {pill_y}");
        }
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
            app.window().dispatch_event(WindowEvent::PointerMoved { position: over });
            app.window().dispatch_event(WindowEvent::PointerScrolled {
                position: over, delta_x: 0.0, delta_y,
            });
        };
        // The delta a native page would scroll up on goes first, so there is
        // room to zoom in; the opposite one then zooms back out.
        let up = if crate::testing::native_content_shift(120.0) > 0.0 { 120.0 } else { -120.0 };
        let start = percent();
        wheel(up);
        let zoomed = percent();
        assert!(zoomed > start, "the wheel that scrolls a native page up zooms in: {start}% -> {zoomed}%");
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
        assert_eq!(labels.get(), 0, "L has no part of its own: O shows the boxes with their labels");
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
        zoom.rephoto((6000.0, 4000.0));
        assert_eq!(zoom.rect(), (-400.0, -300.0, 800.0, 600.0));
        // The late report (the stage re-reports when a picture lands)
        // resizes the zoom to the real stage: at fit the whole photo
        // fills the stage's width and is centred in both axes.
        zoom.resize((1000.0, 700.0));
        let (x, y, w, h) = zoom.rect();
        assert!((w - 1000.0).abs() < 1e-9, "fit fills the width: {w}x{h}");
        assert!((h - 2000.0 / 3.0).abs() < 1e-9, "fit keeps the shape: {w}x{h}");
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
        assert!(feed(&app, &album, album[100].id));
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
            app.window().dispatch_event(WindowEvent::PointerMoved { position: over });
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
        assert!(down < before - 60.0, "wheel-down moves the content left: {before} -> {down}");
        wheel(120.0);
        let up = cell_x();
        assert!((up - before).abs() < 1.0, "wheel-up moves it back: {down} -> {up}, was {before}");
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
        }
        assert!(feed(&app, &album, album[2000].id));
        let state = app.global::<LoupeState>();
        assert_eq!(state.get_selected(), 2000);
        assert_eq!(state.get_strip_first(), 1760);
        assert_eq!(state.get_frames().row_count(), 650, "24 bursts before, 40 after");
        assert!(state.get_strip_head().as_str().starts_with("Burst 201"));
        let first = state.get_frames().row_data(0).unwrap();
        assert_eq!(first.burst, 177);
        assert!(first.burst_start);
        assert!(!state.get_frames().row_data(1).unwrap().burst_start);
        assert!(state.get_frames().row_data(10).unwrap().burst_start);
        assert_eq!(
            state.get_strip_indices().iter().collect::<Vec<_>>(),
            (0..65).map(|b| b * 10).collect::<Vec<_>>(),
            "one cell a folded burst"
        );
        // Folded bursts sit one plain gap apart.
        let shape = state.get_strip_shape();
        let a = state.invoke_strip_place(3, shape);
        let b = state.invoke_strip_place(4, shape);
        assert!(b.x - a.x - a.width < 16.0, "no gutter between folded bursts");
        state.invoke_toggle_burst(201);
        assert_eq!(state.get_strip_indices().row_count(), 74);
        assert_eq!(state.get_strip_indices().row_data(24), Some(240));
        assert_eq!(state.get_strip_indices().row_data(33), Some(249));
        let shape = state.get_strip_shape();
        let before = state.invoke_strip_place(23, shape);
        let first = state.invoke_strip_place(24, shape);
        assert!(first.x - before.x - before.width >= 32.0, "the open burst has a real gutter before");
        let last = state.invoke_strip_place(33, shape);
        let after = state.invoke_strip_place(34, shape);
        assert!(after.x - last.x - last.width >= 32.0, "and after");
        state.invoke_toggle_burst(201);
        assert_eq!(state.get_strip_indices().row_count(), 65);

        select_only(&app, album[2150].id);
        assert_eq!(state.get_selected(), 2150);
        assert_eq!(state.get_strip_first(), 1910, "burst 216, 24 bursts back");
        assert_eq!(state.get_frames().row_data(240).unwrap().id, album[2150].id as i32);
        assert_eq!(state.get_frames().row_count(), 650);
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
        assert_eq!(decoded_view(&view, 1004), thumb, "the painted thumbnail serves");
        // A thumb-named row still upgrades once its view is painted.
        assert_eq!(decoded_view(&thumb, 1004), thumb);
        std::fs::write(&view, b"x").unwrap();
        assert_eq!(decoded_view(&view, 1004), view, "the painted view wins");
        assert_eq!(decoded_view(&thumb, 1004), view, "and upgrades the thumbnail row");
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
