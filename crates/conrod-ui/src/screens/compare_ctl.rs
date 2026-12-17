//! The compare demo page (`--page compare-demo`): 1, 2 or 4 panes of one
//! burst over mock frames with one linked zoom, and the controller that keeps
//! the panes in step.
//!
//! The pane arithmetic is not here: `conrod_view::compare_panes` decides
//! which frame each pane shows, which pane the keys follow and the foot's
//! words; `conrod_view::zoom` fits, clamps and zooms. This module owns the
//! state those functions are called with and the Slint properties they are
//! written to - the same `Zoom` glue the loupe owns, reused from
//! [`crate::screens::loupe_ctl`] rather than written twice.
//!
//! Pictures come from one `PreviewService` per pane: `open` supersedes a
//! service's last request, so four panes need four services to decode at
//! once, each opening at the fit size first and its own size after. Their
//! deliveries are marshalled to the event loop where a `slint::Image` may
//! be made, and the services are returned in [`Services`] and held by `main`
//! for the window's life.

use std::sync::{Arc, Mutex, MutexGuard};

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use conrod_view::compare_panes::{clamp_focus, keeper_state, pane_ids, pane_state, parse_panes};
use conrod_view::i18n::t;
use conrod_view::zoom::{clamp_pan, View};

use crate::color::monitor::MonitorProfile;
use crate::color::ColorState;
use crate::images::mock::Library;
use crate::images::preview::{PreviewService, PreviewSettings};
use crate::prefs::Prefs;
use crate::screens::loupe_ctl::{dashed_box, decoded_view, rows, BoxSpec, FrameRow, Zoom};
use crate::{App, ComparePane, CompareState, LoupeBox};

/// The first mock frame id: the same numbering the mock engine uses.
const FIRST_ID: i64 = 1000;
/// The most frames the demo paints: every frame is three JPEGs on disk.
const MOST_FRAMES: usize = 64;
/// Compare shows at most four panes, so at most four previews decode at once.
const MOST_PANES: usize = 4;

/// The services the window keeps alive: dropping them stops their threads.
pub struct Services {
    _previews: Vec<Arc<PreviewService>>,
}

/// One compare pane's state: the frame it shows, its zoom, its overlays.
#[derive(Clone)]
struct Pane {
    /// The frame's index in [`Inner::frames`], or none for an empty slot.
    frame: Option<usize>,
    zoom: Zoom,
    boxes: Vec<BoxSpec>,
    af: Option<[f64; 4]>,
    /// -1 for none, else the box the F key is on.
    focus_box: i32,
    /// What this pane shows now: the frame and how sharp its picture is.
    shown: Option<(i64, bool)>,
    /// The frame whose decode is in flight for this pane, if any. A
    /// rebuild must not open it again while it is: `PreviewService::open`
    /// supersedes the in-flight request, dropping its delivery and
    /// queueing the replacement behind the first decode and the
    /// prefetches - which is how a pane stayed blank while its neighbour
    /// (opened second, queued luckier) landed.
    opening: Option<i64>,
    /// A preset or a key glides; a wheel or a drag does not.
    animate: bool,
}

impl Pane {
    fn new() -> Pane {
        Pane {
            frame: None,
            zoom: Zoom::new((0.0, 0.0), (3000.0, 2000.0)),
            boxes: Vec::new(),
            af: None,
            focus_box: -1,
            shown: None,
            opening: None,
            animate: false,
        }
    }
}

/// The whole demo's state. Plain data and service-free, so a callback that
/// must be `Send` (the preview's) can hold it behind a lock.
struct Inner {
    frames: Vec<FrameRow>,
    /// The burst in shooting order: the pane ids walk it.
    stack_ids: Vec<i64>,
    /// The selected (left) frame's index.
    selected: usize,
    /// The right pane's frame, when a person moved it.
    right: Option<usize>,
    count: i64,
    focus: usize,
    panes: Vec<Pane>,
    /// The zoom every pane follows.
    linked: View,
    show_boxes: bool,
    show_labels: bool,
    /// The fingerprint of the rows last fed in: a feed rebuilds the panes
    /// only when the marks or the frames moved.
    signature: u64,
}

type Shared = Arc<Mutex<Inner>>;

fn lock(shared: &Shared) -> MutexGuard<'_, Inner> {
    shared.lock().unwrap_or_else(|error| error.into_inner())
}

/// A view held inside one pane's stage and photo: the linked view, scaled to
/// what this pane can show.
fn linked_view(view: View, zoom: &Zoom) -> View {
    if zoom.stage.0 <= 0.0 || zoom.image.0 <= 0.0 {
        return view;
    }
    let scale = view.scale.clamp(1.0, zoom.max_scale());
    View {
        scale,
        x: clamp_pan(view.x, scale, zoom.image.0, zoom.stage.0),
        y: clamp_pan(view.y, scale, zoom.image.1, zoom.stage.1),
    }
}

/// Rebuild the panes from the burst, the selected frame, the right frame and
/// the count, keeping each pane's zoom when its frame stays.
fn refresh(inner: &mut Inner) {
    let left = inner.frames.get(inner.selected).map(|row| row.id);
    let right = inner
        .right
        .and_then(|index| inner.frames.get(index))
        .map(|row| row.id);
    let ids = pane_ids(&inner.stack_ids, left, right, inner.count);
    let mut panes: Vec<Pane> = Vec::with_capacity(ids.len());
    for id in ids {
        let frame = id.and_then(|id| inner.frames.iter().position(|row| row.id == id));
        let mut pane = inner
            .panes
            .get(panes.len())
            .cloned()
            .unwrap_or_else(Pane::new);
        if pane.frame != frame {
            pane.frame = frame;
            pane.shown = None;
            pane.opening = None;
            pane.focus_box = -1;
            match frame {
                Some(index) => {
                    let row = &inner.frames[index];
                    pane.zoom.rephoto((row.width, row.height));
                    pane.boxes = row.boxes.clone();
                    pane.af = row.af;
                }
                None => {
                    pane.boxes.clear();
                    pane.af = None;
                }
            }
            pane.zoom.view = linked_view(inner.linked, &pane.zoom);
        }
        panes.push(pane);
    }
    inner.panes = panes;
    inner.focus = clamp_focus(inner.focus as i64, inner.panes.len() as i64) as usize;
}

/// One pane moved: every other pane follows it.
fn adopt(inner: &mut Inner, from: usize) {
    let Some(view) = inner.panes.get(from).map(|pane| pane.zoom.view) else {
        return;
    };
    inner.linked = view;
    for (index, pane) in inner.panes.iter_mut().enumerate() {
        if index == from || pane.frame.is_none() {
            continue;
        }
        pane.zoom.view = linked_view(view, &pane.zoom);
    }
}

/// The four-up's honesty line: a short burst still shows the panes it has and
/// says how many frames there are.
fn short_note(inner: &Inner) -> String {
    if inner.count < 4 || inner.panes.len() >= 4 {
        return String::new();
    }
    let frames = inner.panes.len().max(1);
    if frames == 1 {
        t("This burst has one frame; four-up needs four.", None, None)
    } else {
        t(
            "This burst has {frames} frames; four-up needs four.",
            Some(&[("frames", frames.to_string())]),
            None,
        )
    }
}

/// One pane's row for the window, without its picture (the model keeps it).
fn pane_row(inner: &Inner, index: usize) -> ComparePane {
    let pane = &inner.panes[index];
    let row = pane.frame.map(|frame| &inner.frames[frame]);
    let excluded = row.map(|row| row.culled).unwrap_or(false);
    let suggested = row.map(|row| row.rank > 0).unwrap_or(false);
    let frame = row.map(|row| conrod_view::types::Frame {
        id: row.id,
        picked: i64::from(row.picked),
        ..conrod_view::types::Frame::default()
    });
    let (x, y, width, height) = pane.zoom.rect();
    let af = pane.af.map(|af| pane.zoom.box_rect(af));
    ComparePane {
        frame_id: row.map(|row| row.id as i32).unwrap_or(-1),
        name: row.map(|row| row.name.clone()).unwrap_or_default().into(),
        image: slint::Image::default(),
        has_frame: row.is_some(),
        loading: pane.frame.is_some() && pane.opening.is_some() && pane.shown.is_none(),
        state: keeper_state(frame.as_ref(), excluded, suggested).into(),
        words: pane_state(frame.as_ref(), excluded, suggested).into(),
        stars: row.map(|row| row.stars).unwrap_or(0),
        picked: row.map(|row| row.picked).unwrap_or(false),
        rejected: excluded,
        animate: pane.animate,
        at_fit: pane.zoom.view.scale <= 1.02,
        picture_x: x as f32,
        picture_y: y as f32,
        picture_width: width as f32,
        picture_height: height as f32,
        boxes: ModelRc::new(VecModel::from(
            pane.boxes
                .iter()
                .enumerate()
                .map(|(box_index, spec)| {
                    let (x, y, w, h) = pane.zoom.box_rect(spec.frac);
                    LoupeBox {
                        id: spec.id as i32,
                        label: spec.label.clone().into(),
                        x: x as f32,
                        y: y as f32,
                        w: w as f32,
                        h: h as f32,
                        focused: pane.focus_box == box_index as i32,
                    }
                })
                .collect::<Vec<_>>(),
        )),
        has_af: af.is_some(),
        af_x: af.map(|af| af.0 as f32).unwrap_or(0.0),
        af_y: af.map(|af| af.1 as f32).unwrap_or(0.0),
        af_width: af.map(|af| af.2 as f32).unwrap_or(0.0),
        af_height: af.map(|af| af.3 as f32).unwrap_or(0.0),
        af_path: match af {
            Some((_, _, w, h)) => dashed_box(w as f32, h as f32).into(),
            None => "".into(),
        },
    }
}

/// The focused pane's zoom, relative to the photo's own pixels.
fn zoom_percent(inner: &Inner) -> String {
    match inner.panes.get(inner.focus) {
        Some(pane) => format!(
            "{}%",
            (pane.zoom.view.scale / pane.zoom.scale1to1 * 100.0).round() as i64
        ),
        None => "100%".to_string(),
    }
}

/// One snapshot of the state, taken under the lock and written to the window
/// after it is released: a model update moves the panes, which reports their
/// sizes back, which would deadlock on a held lock.
struct Shown {
    rows: Vec<ComparePane>,
    count: i32,
    focus: i32,
    short_note: String,
    zoom_percent: String,
    show_boxes: bool,
    show_labels: bool,
}

fn snapshot(inner: &Inner) -> Shown {
    Shown {
        rows: (0..inner.panes.len()).map(|i| pane_row(inner, i)).collect(),
        count: inner.count as i32,
        focus: inner.focus as i32,
        short_note: short_note(inner),
        zoom_percent: zoom_percent(inner),
        show_boxes: inner.show_boxes,
        show_labels: inner.show_labels,
    }
}

/// Write the state to `CompareState`: the one place the window's panes are
/// set from. A pane's picture is kept across the rebuild - the model owns it,
/// not this state - so a zoom tick never blanks a photo.
fn apply(app: &App, shared: &Shared) {
    // Scoped, so the lock is released before the model is written below
    // (writing it can call back in through a pane's size report, which
    // takes the same lock) whichever way a let temporary is scoped.
    let shown = {
        let inner = lock(shared);
        snapshot(&inner)
    };
    let state = app.global::<CompareState>();
    let model = state.get_panes();
    let rows = shown.rows;
    if model.row_count() != rows.len() {
        // A count change rebuilds the rows: carry each frame's picture over
        // by its id, so a pane that stays does not go blank.
        let old: Vec<(i32, slint::Image)> = (0..model.row_count())
            .filter_map(|i| model.row_data(i).map(|row| (row.frame_id, row.image)))
            .collect();
        let mut rows = rows;
        for row in &mut rows {
            if let Some((_, image)) = old.iter().find(|(id, _)| *id == row.frame_id) {
                row.image = image.clone();
            } else if let Some(image) = crate::screens::review::cached_thumb(i64::from(row.frame_id)) {
                row.image = image;
            }
        }
        state.set_panes(ModelRc::new(VecModel::from(rows)));
    } else {
        for (index, mut row) in rows.into_iter().enumerate() {
            if let Some(old) = model.row_data(index).filter(|old| old.frame_id == row.frame_id) {
                row.image = old.image;
            } else if let Some(image) = crate::screens::review::cached_thumb(i64::from(row.frame_id)) {
                row.image = image;
            }
            model.set_row_data(index, row);
        }
    }
    state.set_count(shown.count);
    state.set_focus(shown.focus);
    state.set_short_note(shown.short_note.into());
    state.set_zoom_percent(shown.zoom_percent.into());
    state.set_show_boxes(shown.show_boxes);
    state.set_show_labels(shown.show_labels);
}

/// Open the pane's preview: fit first, then full, and warm its neighbours.
fn open_pane(app: &App, shared: &Shared, previews: &[Arc<PreviewService>], index: usize) {
    let id = {
        let inner = lock(shared);
        let Some(pane) = inner.panes.get(index) else {
            return;
        };
        let Some(frame) = pane.frame else {
            return;
        };
        inner.frames[frame].id
    };
    let Some(preview) = previews.get(index) else {
        return;
    };
    // Mark the decode in flight before it starts, so a rebuild that
    // lands before the delivery (the view is fed, then focused, in one
    // breath) does not open the pane again and supersede this request.
    {
        let mut inner = lock(shared);
        let current = inner
            .panes
            .get(index)
            .and_then(|pane| pane.frame)
            .map(|frame| inner.frames[frame].id);
        if current == Some(id) {
            if let Some(pane) = inner.panes.get_mut(index) {
                pane.opening = Some(id);
            }
        }
    }
    let fit_weak = app.as_weak();
    let fit_shared = shared.clone();
    let full_weak = app.as_weak();
    let full_shared = shared.clone();
    let failed_shared = shared.clone();
    let failed_weak = app.as_weak();
    set_pane_loading(app, index, id, true);
    preview.open(
        id,
        move |image| {
            if let Some(app) = fit_weak.upgrade() {
                picture_landed(&app, &fit_shared, index, id, image, false);
            }
        },
        move |image| {
            if let Some(app) = full_weak.upgrade() {
                picture_landed(&app, &full_shared, index, id, image, true);
            }
        },
        // A failed decode forgets it ever asked: `shown` stays unset
        // and the opening mark clears, so the next rebuild asks again
        // instead of believing this frame is still on its way.
        move || {
            clear_opening(&failed_shared, index, id);
            if let Some(app) = failed_weak.upgrade() {
                set_pane_loading(&app, index, id, false);
            }
        },
    );
    let neighbours: Vec<i64> = {
        let inner = lock(shared);
        match inner.panes.get(index).and_then(|pane| pane.frame) {
            Some(frame) => [frame.wrapping_sub(1), frame + 1, frame + 2]
                .into_iter()
                .filter_map(|at| inner.frames.get(at).map(|row| row.id))
                .collect(),
            None => Vec::new(),
        }
    };
    preview.prefetch(&neighbours);
    // Compare keeps its picture: make this pane's missing RAW view in the
    // background, one ask per shown pane, never the whole burst.
    if !crate::screens::loupe_ctl::demo_page(app, "compare") {
        crate::images::warm::warm(&[id]);
    }
}

/// A warmed view file landed: re-open the panes showing that frame, so the
/// thumbnail fallback they settled on is replaced by the sharp view.
pub(crate) fn frame_warmed(app: &App, id: i64) {
    if !crate::screens::loupe_ctl::viewer_shown(app, "compare")
        || crate::screens::loupe_ctl::demo_page(app, "compare")
    {
        return;
    }
    let Some(live) = LIVE.with(|live| live.borrow().clone()) else {
        return;
    };
    let touched: Vec<usize> = {
        let inner = lock(&live.shared);
        (0..inner.panes.len())
            .filter(|index| {
                inner.panes[*index]
                    .frame
                    .and_then(|frame| inner.frames.get(frame))
                    .map(|row| row.id)
                    == Some(id)
            })
            .collect()
    };
    if touched.is_empty() {
        return;
    }
    for index in &touched {
        if let Some(preview) = live.previews.get(*index) {
            preview.forget(id);
        }
    }
    {
        let mut inner = lock(&live.shared);
        for index in touched {
            if let Some(pane) = inner.panes.get_mut(index) {
                pane.shown = None;
                pane.opening = None;
            }
        }
    }
    rebuild(app, &live.shared, &live.previews);
}

/// Put a pane's loading ring up or down, when the pane still shows `id`.
fn set_pane_loading(app: &App, index: usize, id: i64, on: bool) {
    let model = app.global::<CompareState>().get_panes();
    if let Some(mut row) = model.row_data(index) {
        if row.frame_id == id as i32 && row.loading != on {
            row.loading = on;
            model.set_row_data(index, row);
        }
    }
}

/// Forget a pane's in-flight mark for `id' (a decode that landed nowhere
/// or failed): the next rebuild may ask for the frame again.
fn clear_opening(shared: &Shared, index: usize, id: i64) {
    let mut inner = lock(shared);
    if let Some(pane) = inner.panes.get_mut(index) {
        if pane.opening == Some(id) {
            pane.opening = None;
        }
    }
}

/// The panes a rebuild must open: they show a frame, have not landed it,
/// and are not already decoding it.
fn fresh_panes(inner: &Inner) -> Vec<usize> {
    (0..inner.panes.len())
        .filter(|&index| {
            let pane = &inner.panes[index];
            let current = pane.frame.map(|frame| inner.frames[frame].id);
            pane.frame.is_some() && pane.shown.is_none() && pane.opening != current
        })
        .collect()
}

/// A preview arrived: show it, unless the pane already shows this frame at
/// this sharpness (an unchanged Image is never set, so an idle redraw stalls).
/// `expected` is the frame the decode was asked for, carried by the
/// callback: a delivery that arrives after the pane moved to another
/// frame is stale and lands nowhere, instead of being booked against
/// whatever frame the pane shows now.
fn picture_landed(
    app: &App,
    shared: &Shared,
    index: usize,
    expected: i64,
    image: slint::Image,
    full: bool,
) {
    let size = image.size();
    {
        let mut inner = lock(shared);
        // The pane may have been rebuilt (or dropped) since this decode
        // started: a stale delivery never lands on the wrong frame.
        let Some(frame_index) = inner.panes.get(index).and_then(|pane| pane.frame) else {
            return;
        };
        if inner.frames.get(frame_index).map(|row| row.id) != Some(expected) {
            return;
        }
        let row_size = (inner.frames[frame_index].width, inner.frames[frame_index].height);
        let pane = &mut inner.panes[index];
        if pane.shown == Some((expected, true)) || pane.shown == Some((expected, full)) {
            return;
        }
        if full
            && crate::screens::loupe_ctl::is_full_size(
                (size.width as f64, size.height as f64),
                row_size,
            )
        {
            // The full picture is the photo's true size: the stage's 1:1
            // scale is read from it from now on. A thumbnail fallback (no
            // cached preview yet on a real library) renders at the pane's
            // fit size and leaves the row's own size in charge.
            pane.zoom.natural = (size.width as f64, size.height as f64);
            let stage = pane.zoom.stage;
            pane.zoom.resize(stage);
        }
        pane.shown = Some((expected, full));
        if pane.opening == Some(expected) {
            pane.opening = None;
        }
    }
    let model = app.global::<CompareState>().get_panes();
    match model.row_data(index) {
        Some(mut row) if row.frame_id == expected as i32 => {
            row.image = image;
            row.loading = false;
            model.set_row_data(index, row);
        }
        // The model on the window is not this pane any more (or has no
        // such row): the picture would land nowhere, so forget the
        // landing instead of marking the pane shown - the next rebuild
        // asks again rather than leaving the pane blank for good.
        _ => {
            let mut inner = lock(shared);
            if let Some(pane) = inner.panes.get_mut(index) {
                if pane.shown == Some((expected, full)) {
                    pane.shown = None;
                }
            }
            return;
        }
    }
    apply(app, shared);
}

/// Refresh the panes, start the previews of the ones that changed, and draw.
fn rebuild(app: &App, shared: &Shared, previews: &[Arc<PreviewService>]) {
    {
        let mut inner = lock(shared);
        refresh(&mut inner);
    }
    let fresh: Vec<usize> = {
        let inner = lock(shared);
        fresh_panes(&inner)
    };
    for index in fresh {
        open_pane(app, shared, previews, index);
    }
    apply(app, shared);
}

/// The live compare of this window: installed once by [`install`] and handed
/// the Review page's burst through [`feed`]. A `feed` replaces the demo's mock
/// rows with the album's.
#[derive(Clone)]
struct Live {
    shared: Shared,
    previews: Vec<Arc<PreviewService>>,
}

thread_local! {
    static LIVE: std::cell::RefCell<Option<Live>> = const { std::cell::RefCell::new(None) };
}

/// The Review page's frames for compare: the same album rows the loupe walks,
/// the current frame, and the burst it belongs to in shooting order. The
/// panes show that burst; the strip's selection is the current frame.
/// Returns false when compare is not installed yet, so the caller does not
/// record the rows as fed and suppress the next real feed.
pub fn feed(app: &App, rows: &[FrameRow], selected: i64, stack_ids: &[i64]) -> bool {
    let Some(live) = LIVE.with(|live| live.borrow().clone()) else {
        return false;
    };
    // The explicit demo page owns its mock burst; Review's adoption feed must
    // not replace it (see `loupe_ctl::demo_page`). Still report it as taken.
    if crate::screens::loupe_ctl::demo_page(app, "compare") {
        return true;
    }
    let mut wanted = crate::screens::loupe_ctl::signature(rows);
    for id in stack_ids {
        wanted = wanted.rotate_left(7) ^ (*id as u64);
    }
    let index = rows.iter().position(|row| row.id == selected);
    let (changed, same_ids) = {
        let inner = lock(&live.shared);
        let same_ids = inner.frames.len() == rows.len()
            && inner.frames.iter().zip(rows).all(|(a, b)| a.id == b.id);
        let changed =
            inner.signature != wanted || inner.selected != index.unwrap_or(inner.selected) || inner.stack_ids != stack_ids;
        (changed, same_ids)
    };
    if !changed {
        return true;
    }
    {
        let mut inner = lock(&live.shared);
        if inner.signature != wanted || !same_ids {
            inner.frames = rows.to_vec();
            inner.signature = wanted;
        }
        inner.stack_ids = stack_ids.to_vec();
        if !same_ids {
            // A new frame list: every pane's picture is a new decode, and a
            // chosen right pane belongs to the list it was picked from.
            inner.panes.clear();
            inner.linked = View::identity();
            inner.right = None;
        }
        if let Some(index) = index {
            inner.selected = index;
        }
    }
    if crate::screens::loupe_ctl::viewer_shown(app, "compare") {
        rebuild(app, &live.shared, &live.previews);
    } else {
        // The data is ready; nothing decodes until the view is brought up.
        {
            let mut inner = lock(&live.shared);
            refresh(&mut inner);
        }
        apply(app, &live.shared);
    }
    true
}

/// The compare view was brought forward: decode the panes now, whatever
/// their last feed did.
pub fn focus(app: &App) {
    let Some(live) = LIVE.with(|live| live.borrow().clone()) else {
        return;
    };
    rebuild(app, &live.shared, &live.previews);
}

/// Fill the models, wire the actions, and start the decoders.
///
/// With `demo` compare seeds its own mock burst and opens its first panes
/// (the `--page compare-demo` page). Without it — Review's embedded
/// compare on every live run — it starts with no frames and no panes: no
/// painters, no demo previews, no install-time rebuild, until the Review
/// page feeds it the album's burst through [`feed`] (the P0 fixture leak).
pub fn install(
    app: &App,
    frames: Option<usize>,
    panes: Option<i64>,
    root: &std::path::Path,
    demo: bool,
) -> Services {
    install_inner(
        app,
        demo.then(|| frames.unwrap_or(12).clamp(3, MOST_FRAMES)),
        panes,
        root,
    )
}

fn install_inner(
    app: &App,
    demo_frames: Option<usize>,
    panes: Option<i64>,
    root: &std::path::Path,
) -> Services {
    let count = demo_frames.unwrap_or(0);
    // Compare's own folder: the mock engine paints `conrod-mock/images` for
    // other demo pages, and two painters of one JPEG would race.
    let dir = std::env::temp_dir().join("conrod-mock").join("compare");
    // No background pass: the demo paints just its frames. The small
    // first-pass thumbnails are painted below, synchronously; the full views
    // are detached, for the same reason as the loupe's painters (L81): a
    // parked event loop never mapped the window. Frames land by rename and
    // are skipped when already painted.
    let library = Library::new(dir, FIRST_ID, 0);
    // The cold demo's panes resolve through `decoded_view`, which falls
    // back to a thumbnail while the view is unpainted. The detached
    // painters below have not written even the first thumb when `rebuild`
    // opens the panes, so they failed once into blank stages. Paint the
    // small first-pass thumbnails here, synchronously: the expensive
    // 3000 × 2000 views stay detached (L81) and are skipped when present.
    if count > 0 {
        if let Err(error) = library.render_thumbs(FIRST_ID, count) {
            eprintln!("Conrod compare demo: painting thumbnails: {error}");
        }
    }
    let painters = std::thread::available_parallelism()
        .map(|cores| (cores.get() / 4).clamp(1, 4))
        .unwrap_or(1)
        .min(count);
    for painter in 0..painters {
        let library = library.clone();
        let _ = std::thread::Builder::new()
            .name("conrod-compare-paint".into())
            .spawn(move || {
                let mut index = painter;
                while index < count {
                    let id = FIRST_ID + index as i64;
                    if let Err(error) = library.render_frame(id) {
                        eprintln!("Conrod compare demo: painting frame {id}: {error}");
                    }
                    index += painters;
                }
            });
    }

    let frame_rows = rows(&library, count);
    let stack_ids: Vec<i64> = frame_rows.iter().map(|row| row.id).collect();

    // The pane count: the command line wins, then the stored choice.
    let prefs = Prefs::in_root(root);
    let count_panes = panes
        .map(|n| parse_panes(Some(&n.to_string())))
        .unwrap_or_else(|| prefs.compare_panes());

    let shared: Shared = Arc::new(Mutex::new(Inner {
        frames: frame_rows,
        stack_ids,
        selected: 0,
        right: if demo_frames.is_some() { Some(1) } else { None },
        count: count_panes,
        focus: 0,
        panes: Vec::new(),
        linked: View::identity(),
        show_boxes: true,
        show_labels: true,
        signature: 0,
    }));

    // One preview service per pane: `open` supersedes only its own service's
    // last request, so four panes need four to decode at once.
    let colors = Arc::new(ColorState::new(MonitorProfile::srgb()));
    let previews: Vec<Arc<PreviewService>> = (0..MOST_PANES)
        .map(|_| {
            // The path is read at decode time: the Review page replaces the
            // demo's rows with the album's after this install.
            let shared = shared.clone();
            PreviewService::new(
                move |id| {
                    let path = lock(&shared)
                        .frames
                        .iter()
                        .find(|row| row.id == id)
                        .map(|row| row.view.clone());
                    path.map(|view| decoded_view(&view, id))
                        .filter(|path| !path.as_os_str().is_empty())
                },
                PreviewSettings::default(),
                colors.clone(),
            )
        })
        .collect();

    // ── The shared zoom tools ─────────────────────────────────────
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<CompareState>().on_preset(move |name| {
            let Some(app) = weak.upgrade() else { return };
            let mut inner = lock(&shared);
            let focus = inner.focus;
            if let Some(pane) = inner.panes.get_mut(focus) {
                pane.animate = true;
                pane.zoom.preset(name.as_str());
            }
            adopt(&mut inner, focus);
            drop(inner);
            apply(&app, &shared);
        });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<CompareState>().on_zoom_step(move |dir| {
            let Some(app) = weak.upgrade() else { return };
            let mut inner = lock(&shared);
            let focus = inner.focus;
            if let Some(pane) = inner.panes.get_mut(focus) {
                pane.animate = true;
                pane.zoom.step(dir);
            }
            adopt(&mut inner, focus);
            drop(inner);
            apply(&app, &shared);
        });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<CompareState>().on_toggle_zoom(move |index| {
            let Some(app) = weak.upgrade() else { return };
            let mut inner = lock(&shared);
            let Some(at) = inner
                .panes
                .get(index as usize)
                .map(|pane| (pane.zoom.stage.0 / 2.0, pane.zoom.stage.1 / 2.0))
            else {
                return;
            };
            if let Some(pane) = inner.panes.get_mut(index as usize) {
                pane.animate = true;
                pane.zoom.toggle(at);
            }
            adopt(&mut inner, index as usize);
            drop(inner);
            apply(&app, &shared);
        });
    }
    // A pane's own gestures: the wheel zooms about the pointer, a drag pans,
    // a click toggles and a double-click goes Fit <-> 1:1.
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<CompareState>()
            .on_pane_wheel(move |index, delta, x, y| {
                let Some(app) = weak.upgrade() else { return };
                let mut inner = lock(&shared);
                if let Some(pane) = inner.panes.get_mut(index as usize) {
                    pane.animate = false;
                    let factor = conrod_view::zoom::wheel_factor(delta as f64);
                    pane.zoom.zoom_factor(factor, (x as f64, y as f64));
                }
                adopt(&mut inner, index as usize);
                drop(inner);
                apply(&app, &shared);
            });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<CompareState>()
            .on_pane_pan(move |index, dx, dy| {
                let Some(app) = weak.upgrade() else { return };
                let mut inner = lock(&shared);
                if let Some(pane) = inner.panes.get_mut(index as usize) {
                    pane.animate = false;
                    pane.zoom.pan(dx as f64, dy as f64);
                }
                adopt(&mut inner, index as usize);
                drop(inner);
                apply(&app, &shared);
            });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<CompareState>()
            .on_pane_toggle_zoom(move |index, x, y| {
                let Some(app) = weak.upgrade() else { return };
                let mut inner = lock(&shared);
                if let Some(pane) = inner.panes.get_mut(index as usize) {
                    pane.animate = true;
                    pane.zoom.toggle((x as f64, y as f64));
                }
                adopt(&mut inner, index as usize);
                drop(inner);
                apply(&app, &shared);
            });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<CompareState>()
            .on_pane_double_click(move |index, x, y| {
                let Some(app) = weak.upgrade() else { return };
                let mut inner = lock(&shared);
                if let Some(pane) = inner.panes.get_mut(index as usize) {
                    pane.animate = true;
                    pane.zoom.double_click((x as f64, y as f64));
                }
                adopt(&mut inner, index as usize);
                drop(inner);
                apply(&app, &shared);
            });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<CompareState>()
            .on_pane_pinch(move |index, factor, x, y| {
                let Some(app) = weak.upgrade() else { return };
                let mut inner = lock(&shared);
                if let Some(pane) = inner.panes.get_mut(index as usize) {
                    pane.animate = false;
                    pane.zoom.zoom_factor(factor as f64, (x as f64, y as f64));
                }
                adopt(&mut inner, index as usize);
                drop(inner);
                apply(&app, &shared);
            });
    }

    // ── The page's own controls ───────────────────────────────────
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        let previews = previews.clone();
        let mut prefs = prefs.clone();
        app.global::<CompareState>().on_set_count(move |count| {
            let Some(app) = weak.upgrade() else { return };
            let count = parse_panes(Some(&count.to_string()));
            if lock(&shared).count == count {
                return;
            }
            lock(&shared).count = count;
            prefs.set_compare_panes(count);
            if let Err(error) = prefs.flush() {
                eprintln!("Conrod compare: saving the pane count: {error}");
            }
            rebuild(&app, &shared, &previews);
        });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<CompareState>().on_focus_pane(move |index| {
            let Some(app) = weak.upgrade() else { return };
            {
                let mut inner = lock(&shared);
                inner.focus = clamp_focus(index as i64, inner.panes.len() as i64) as usize;
            }
            apply(&app, &shared);
        });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<CompareState>().on_toggle_boxes(move || {
            let Some(app) = weak.upgrade() else { return };
            let on = !lock(&shared).show_boxes;
            lock(&shared).show_boxes = on;
            app.global::<CompareState>().set_show_boxes(on);
        });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<CompareState>().on_toggle_labels(move || {
            let Some(app) = weak.upgrade() else { return };
            let on = !lock(&shared).show_labels;
            lock(&shared).show_labels = on;
            app.global::<CompareState>().set_show_labels(on);
        });
    }
    // F: every pane cycles its boxes; the focused pane's zoom is the one the
    // others follow.
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<CompareState>().on_cycle_box(move || {
            let Some(app) = weak.upgrade() else { return };
            let mut inner = lock(&shared);
            for index in 0..inner.panes.len() {
                let count = inner.panes[index].boxes.len() as i32;
                if count == 0 {
                    continue;
                }
                let focus = if inner.panes[index].focus_box + 1 >= count {
                    -1
                } else {
                    inner.panes[index].focus_box + 1
                };
                inner.panes[index].focus_box = focus;
                inner.panes[index].animate = true;
                if focus >= 0 {
                    let box_ = inner.panes[index].boxes[focus as usize].frac;
                    inner.panes[index].zoom.focus_box(box_);
                } else {
                    inner.panes[index].zoom.reset();
                }
            }
            let focus = inner.focus;
            adopt(&mut inner, focus);
            drop(inner);
            apply(&app, &shared);
        });
    }
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<CompareState>()
            .on_mark_stars(move |index, stars| {
                let Some(app) = weak.upgrade() else { return };
                // Stars are Review's: mark through its queue so the engine
                // writes them and the grid follows, instead of a colour that
                // the next feed wipes out.
                let id = {
                    let inner = lock(&shared);
                    inner
                        .panes
                        .get(index as usize)
                        .and_then(|pane| pane.frame)
                        .map(|frame| inner.frames[frame].id)
                };
                if let Some(id) = id {
                    crate::screens::review::viewer_star(&app, id, stars);
                }
                apply(&app, &shared);
            });
    }
    // The filmstrip region under compare picked a frame: it is Review's
    // current frame now, through the same door the loupe's strip uses, so
    // the panes, the strip and the decide strip all follow it.
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<CompareState>().on_select_frame(move |index| {
            let Some(app) = weak.upgrade() else { return };
            let id = {
                let inner = lock(&shared);
                inner.frames.get(index.max(0) as usize).map(|row| row.id)
            };
            if let Some(id) = id {
                crate::screens::review::viewer_selected(&app, id);
            }
        });
    }
    // The panes' stages report their sizes: the zoom's stage, per pane.
    {
        let weak = app.as_weak();
        let shared = shared.clone();
        app.global::<CompareState>()
            .on_pane_sized(move |index, width, height| {
                let Some(app) = weak.upgrade() else { return };
                if width <= 0.0 || height <= 0.0 {
                    return;
                }
                {
                    let mut inner = lock(&shared);
                    if let Some(pane) = inner.panes.get_mut(index as usize) {
                        pane.zoom
                            .resize((width.max(1.0) as f64, height.max(1.0) as f64));
                    }
                }
                apply(&app, &shared);
            });
    }
    // Close: the demo goes back to Review's grid; a host inside Review
    // switches its view instead.
    {
        let weak = app.as_weak();
        app.global::<CompareState>().on_close(move || {
            let Some(app) = weak.upgrade() else { return };
            // Through the shell's switch so the layout mode and panes follow
            // (as the loupe's close does); then the property itself for a
            // bare test window.
            app.global::<crate::Shell>()
                .invoke_set_review_view("grid".into());
            app.global::<crate::Shell>().set_review_view("grid".into());
            app.global::<crate::AppState>().set_page("review".into());
        });
    }

    // The demo's first panes and their previews; the live compare opens
    // nothing until the Review page feeds it the album's burst.
    if demo_frames.is_some() {
        rebuild(app, &shared, &previews);
    }
    LIVE.with(|live| {
        *live.borrow_mut() = Some(Live {
            shared: shared.clone(),
            previews: previews.clone(),
        });
    });
    Services {
        _previews: previews,
    }
}

/// A demo state over `frames` mock frames, painted once per test binary.
#[cfg(test)]
fn demo_inner(count: i64, frames: usize) -> Inner {
    use std::sync::OnceLock;
    static LIBRARY: OnceLock<Arc<Library>> = OnceLock::new();
    static PAINT: Mutex<()> = Mutex::new(());
    let library = LIBRARY.get_or_init(|| {
        Library::new(
            std::env::temp_dir().join(format!("conrod-compare-test-{}", std::process::id())),
            FIRST_ID,
            0,
        )
    });
    // Paint only what this test needs, one test at a time: the same ids are
    // the same pictures, and two painters of one JPEG would race.
    let painted = PAINT.lock().unwrap_or_else(|error| error.into_inner());
    for index in 0..frames {
        let _ = library.render_frame(FIRST_ID + index as i64);
    }
    drop(painted);
    let rows = rows(library, frames);
    Inner {
        stack_ids: rows.iter().map(|row| row.id).collect(),
        frames: rows,
        selected: 0,
        right: Some(1),
        count,
        focus: 0,
        panes: Vec::new(),
        linked: View::identity(),
        show_boxes: true,
        show_labels: true,
        signature: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inner(count: i64, frames: usize) -> Inner {
        demo_inner(count, frames)
    }

    #[test]
    fn the_pane_count_is_one_two_or_four_and_nothing_else() {
        let mut state = inner(4, 12);
        refresh(&mut state);
        assert_eq!(state.panes.len(), 4);
        state.count = 2;
        refresh(&mut state);
        assert_eq!(state.panes.len(), 2);
        state.count = 1;
        refresh(&mut state);
        assert_eq!(state.panes.len(), 1);
    }

    #[test]
    fn a_short_burst_says_so_in_four_up() {
        let mut state = inner(4, 3);
        refresh(&mut state);
        assert_eq!(state.panes.len(), 3);
        assert_eq!(
            short_note(&state),
            "This burst has 3 frames; four-up needs four."
        );
        state.count = 2;
        refresh(&mut state);
        assert_eq!(short_note(&state), "", "two-up has nothing to explain");

        let mut one = inner(4, 1);
        refresh(&mut one);
        assert_eq!(one.panes.len(), 1);
        assert_eq!(
            short_note(&one),
            "This burst has one frame; four-up needs four."
        );
    }

    #[test]
    fn a_zoom_moves_every_pane_together() {
        let mut state = inner(4, 6);
        refresh(&mut state);
        for pane in &mut state.panes {
            pane.zoom.resize((1000.0, 800.0));
        }
        state.panes[0].zoom.toggle((500.0, 400.0));
        adopt(&mut state, 0);
        let scale = state.panes[0].zoom.view.scale;
        assert!(scale > 1.0);
        for pane in &state.panes[1..] {
            assert!((pane.zoom.view.scale - scale).abs() < 1e-9, "linked scale");
            assert!((pane.zoom.view.x - state.panes[0].zoom.view.x).abs() < 1e-9);
        }
        // A fit goes back everywhere.
        state.panes[1].zoom.reset();
        adopt(&mut state, 1);
        assert_eq!(state.linked, View::identity());
    }

    #[test]
    fn a_four_up_walks_the_burst_and_never_repeats_a_frame() {
        let mut state = inner(4, 6);
        refresh(&mut state);
        let frames = |state: &Inner| {
            state
                .panes
                .iter()
                .map(|pane| pane.frame)
                .collect::<Vec<_>>()
        };
        assert_eq!(frames(&state), [Some(0), Some(1), Some(2), Some(3)]);
        // The right pane steps on: the panes follow it, wrapping the burst.
        state.right = Some(5);
        refresh(&mut state);
        assert_eq!(frames(&state), [Some(0), Some(5), Some(1), Some(2)]);
    }

    #[test]
    fn the_focus_stays_inside_the_panes_that_exist() {
        let mut state = inner(2, 4);
        refresh(&mut state);
        state.focus = 9;
        refresh(&mut state);
        assert_eq!(state.focus, 1);
        state.count = 1;
        refresh(&mut state);
        assert_eq!(state.focus, 0);
    }

    #[test]
    fn a_cold_compare_opens_every_pane_from_its_painted_thumbnail() {
        // The cold `--page compare-demo` start: both panes rebuild before
        // any view file exists. The installer paints the thumbnail pass
        // first, so each pane's resolver finds a readable thumbnail while
        // the 3000 × 2000 view is still on the background pass.
        let dir = std::env::temp_dir().join(format!("conrod-cold-compare-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let library = Library::new(dir.clone(), FIRST_ID, 0);
        library.render_thumbs(FIRST_ID, 4).unwrap();
        let rows = rows(&library, 4);
        let stack_ids = rows.iter().map(|row| row.id).collect();
        let mut state = Inner {
            frames: rows,
            stack_ids,
            selected: 0,
            right: Some(1),
            count: 2,
            focus: 0,
            panes: Vec::new(),
            linked: View::identity(),
            show_boxes: true,
            show_labels: true,
            signature: 0,
        };
        refresh(&mut state);
        assert_eq!(fresh_panes(&state), [0, 1], "both panes ask for their frame");
        for pane in &state.panes {
            let frame = pane.frame.expect("a pane shows a frame");
            let row = &state.frames[frame];
            assert!(
                !std::path::Path::new(&library.view(row.id)).exists(),
                "the full view is still on the background pass: {}",
                row.id
            );
            let decoded = decoded_view(&row.view, row.id);
            assert_eq!(decoded, std::path::PathBuf::from(library.thumb(row.id)));
            assert!(image::open(&decoded).is_ok(), "the pane can decode it");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Entering compare feeds it and then focuses it, two rebuilds back
    /// to back. The second must not open a pane whose decode is already
    /// in flight: `open` supersedes, dropping the first delivery and
    /// queueing the replacement behind it and the prefetches, which left
    /// the first pane blank while the second landed. A failed decode
    /// clears the mark (by its own id only), and moving the pane to a
    /// new frame clears it too, so the next rebuild asks again.
    #[test]
    fn a_rebuild_never_reopens_a_pane_whose_decode_is_in_flight() {
        let shared = Arc::new(Mutex::new(inner(2, 4)));
        {
            let mut state = lock(&shared);
            refresh(&mut state);
            assert_eq!(fresh_panes(&state), [0, 1]);
            state.panes[0].opening = Some(FIRST_ID);
        }
        {
            let state = lock(&shared);
            assert_eq!(
                fresh_panes(&state),
                [1],
                "pane 0 is decoding; a second rebuild leaves it alone"
            );
        }
        clear_opening(&shared, 0, FIRST_ID + 99);
        {
            let state = lock(&shared);
            assert_eq!(fresh_panes(&state), [1], "another frame's mark is not pane 0's");
        }
        clear_opening(&shared, 0, FIRST_ID);
        {
            let mut state = lock(&shared);
            assert_eq!(fresh_panes(&state), [0, 1], "the failure forgot the ask");
            state.panes[0].opening = Some(FIRST_ID);
            state.selected = 2;
            refresh(&mut state);
            assert_eq!(state.panes[0].opening, None, "a new frame starts unopened");
            assert!(
                fresh_panes(&state).contains(&0),
                "pane 0's new frame is asked for"
            );
        }
    }
}

/// The compare page through the testing backend: the panes drawn, the
/// controls found by their labels, the clicks answered.
#[cfg(test)]
mod window_tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{ComponentHandle, LogicalPosition, Model};

    use super::*;

    /// The compare demo shown over four mock frames, two panes, no services:
    /// the panes and the controls are what these tests drive.
    fn page() -> crate::App {
        let app = crate::testing::window();
        app.global::<crate::AppState>()
            .set_page("compare-demo".into());
        let shared = Arc::new(Mutex::new(demo_inner(2, 4)));
        {
            let mut inner = lock(&shared);
            refresh(&mut inner);
        }
        apply(&app, &shared);
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
        app
    }

    fn click(app: &crate::App, at: LogicalPosition) {
        for event in [
            WindowEvent::PointerMoved { position: at },
            WindowEvent::PointerPressed {
                position: at,
                button: PointerEventButton::Left,
            },
            WindowEvent::PointerReleased {
                position: at,
                button: PointerEventButton::Left,
            },
        ] {
            app.window().dispatch_event(event);
        }
    }

    /// The centre of the `nth` element carrying `label`.
    fn centre(app: &crate::App, label: &str, nth: usize) -> LogicalPosition {
        let element = i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label)
            .nth(nth)
            .unwrap_or_else(|| panic!("no element labelled {label}"));
        let at = element.absolute_position();
        let size = element.size();
        LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0)
    }

    #[test]
    fn a_window_born_at_its_size_keeps_the_photo_centred_in_each_pane() {
        // The real start-up order: the window is sized before it is shown and
        // before the panes exist, so the stage's size never "changes" after
        // the host is listening - it is born final.
        crate::testing::backend();
        let app = crate::App::new().expect("the window builds");
        app.window().set_size(slint::LogicalSize::new(900.0, 620.0));
        app.global::<crate::AppState>()
            .set_page("compare-demo".into());
        let shared = Arc::new(Mutex::new(demo_inner(2, 4)));
        app.global::<crate::CompareState>().on_pane_sized({
            let shared = shared.clone();
            let weak = app.as_weak();
            move |index, width, height| {
                eprintln!("pane {index} sized {width}x{height}");
                let Some(app) = weak.upgrade() else { return };
                {
                    let mut inner = lock(&shared);
                    if let Some(pane) = inner.panes.get_mut(index as usize) {
                        pane.zoom
                            .resize((width.max(1.0) as f64, height.max(1.0) as f64));
                    }
                }
                apply(&app, &shared);
            }
        });
        {
            let mut inner = lock(&shared);
            refresh(&mut inner);
        }
        apply(&app, &shared);
        app.show().expect("the window shows");
        for _ in 0..3 {
            app.window().dispatch_event(WindowEvent::PointerMoved {
                position: LogicalPosition::new(0.0, 0.0),
            });
        }
        let row = app
            .global::<crate::CompareState>()
            .get_panes()
            .row_data(0)
            .expect("pane 0");
        eprintln!(
            "picture y={} h={} w={}",
            row.picture_y, row.picture_height, row.picture_width
        );
        assert_eq!(row.picture_height, 300.0);
        assert_eq!(row.picture_y, 123.0, "the photo is centred in the stage");
    }

    #[test]
    fn a_pane_per_frame_is_drawn_with_its_marks_and_words() {
        let app = page();
        let state = app.global::<crate::CompareState>();
        assert_eq!(state.get_panes().row_count(), 2);
        assert_eq!(state.get_count(), 2);
        let first = state.get_panes().row_data(0).expect("pane 0");
        assert!(first.has_frame);
        assert_eq!(first.name, "IMG_1000.CR3");
        // Frame 0 opens rejected, as the viewer baseline's first frame.
        assert_eq!(first.words, "Rejected");
        assert_eq!(first.stars, 0);
        let second = state.get_panes().row_data(1).expect("pane 1");
        assert_eq!(second.name, "IMG_1001.CR3");
        assert_eq!(second.words, "Keeper", "frame 1 is picked");
        assert!(second.picked);
        assert_eq!(second.stars, 3);
    }

    #[test]
    fn clicking_a_pane_focuses_it() {
        let app = page();
        let focused = Rc::new(Cell::new(-1));
        let seen = focused.clone();
        app.global::<crate::CompareState>()
            .on_focus_pane(move |pane| seen.set(pane));
        // The second pane's foot is its click target (a stage click also
        // toggles zoom, which is a different callback).
        click(&app, centre(&app, "Focus compare pane 2", 0));
        assert_eq!(focused.get(), 1);
    }

    #[test]
    fn a_pane_count_button_asks_for_its_count() {
        let app = page();
        let asked = Rc::new(Cell::new(0));
        let seen = asked.clone();
        app.global::<crate::CompareState>()
            .on_set_count(move |count| seen.set(count));
        let at = centre(&app, "4", 0);
        click(&app, at);
        assert_eq!(asked.get(), 4);
    }

    #[test]
    fn the_stars_under_a_pane_mark_that_frame() {
        let app = page();
        let marked = Rc::new(Cell::new((0, 0)));
        let seen = marked.clone();
        app.global::<crate::CompareState>()
            .on_mark_stars(move |pane, stars| seen.set((pane, stars)));
        // The second pane's star row, its fourth star.
        let at = centre(&app, "Star rating for IMG_1001.CR3", 0);
        click(
            &app,
            LogicalPosition::new(at.x - 90.0 / 2.0 + 3.5 * 18.0, at.y),
        );
        assert_eq!(marked.get(), (1, 4));
    }

    #[test]
    fn the_close_button_leaves_compare() {
        let app = page();
        let closed = Rc::new(Cell::new(false));
        let seen = closed.clone();
        app.global::<crate::CompareState>()
            .on_close(move || seen.set(true));
    #[test]
    fn escape_closes_compare_with_no_sheet_open() {
        let (app, state, _services) = compare_in_the_shell();
        assert!(app.global::<crate::Shell>().get_sheet().is_empty());
        let text: slint::SharedString = slint::platform::Key::Escape.into();
        app.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        app.window().dispatch_event(WindowEvent::KeyReleased { text });
        assert_eq!(state.borrow().view, "grid");
    }

    #[test]
    fn a_real_click_on_the_close_control_takes_the_shell_back_to_the_grid() {
        let (app, state, _services) = compare_in_the_shell();
        let element = i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Close (Esc)")
            .next()
            .expect("the close control");
        let (at, size) = (element.absolute_position(), element.size());
        assert!(at.x < 100.0 && at.y < 60.0, "it sits at the top left, not the right: {at:?}");
        click(&app, LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0));
        assert_eq!(state.borrow().view, "grid", "the shell left compare");
        assert_eq!(app.global::<crate::Shell>().get_review_view().as_str(), "grid");
    }

    #[test]
    fn the_wheel_zooms_a_pane_in_where_a_native_flickable_moves_its_content_toward_the_top() {
        let (app, _state, _services) = compare_in_the_shell();
        let pane = i_slint_backend_testing::ElementHandle::find_by_element_type_name(&app, "ComparePaneView")
            .next()
            .expect("a pane");
        let (at, size) = (pane.absolute_position(), pane.size());
        let over = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
        let percent = || {
            app.global::<crate::CompareState>()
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
        let up = if crate::testing::native_content_shift(120.0) > 0.0 { 120.0 } else { -120.0 };
        let start = percent();
        wheel(up);
        let zoomed = percent();
        assert!(zoomed > start, "the wheel that scrolls a native page up zooms in: {start}% -> {zoomed}%");
        wheel(-up);
        assert!(percent() < zoomed, "the other way zooms out");
    }

    /// Compare opened over Review in the real shell: the shell's state, its
    /// hotkeys and compare's own handlers, as the running app wires them.
    fn compare_in_the_shell() -> (crate::App, Rc<std::cell::RefCell<crate::ShellState>>, Services) {
        let app = crate::testing::window();
        app.window().set_size(slint::LogicalSize::new(1440.0, 920.0));
        let dir = std::env::temp_dir().join(format!("conrod-compare-close-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let mut state = crate::ShellState::new(
            crate::Page::Review,
            "compare",
            false,
            false,
            crate::prefs::Prefs::load(dir.join("ui-prefs.json")),
        );
        state.view = "compare";
        let state = Rc::new(std::cell::RefCell::new(state));
        app.global::<crate::AppState>().set_page("review".into());
        crate::install_shell(&app, state.clone());
        crate::install_hotkeys(&app, state.clone());
        app.global::<crate::Shell>().set_review_view("compare".into());
        let services = install(&app, Some(4), Some(2), &dir, true);
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
        (app, state, services)
    }

        let at = centre(&app, "Close (Esc)", 0);
        click(&app, at);
        assert!(closed.get());
    }

    #[test]
    fn the_zoom_tools_ask_the_focused_pane() {
        let app = page();
        let asked = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let seen = asked.clone();
        app.global::<crate::CompareState>()
            .on_preset(move |name| seen.borrow_mut().push(name.to_string()));
        let steps = Rc::new(Cell::new(0));
        let seen = steps.clone();
        app.global::<crate::CompareState>()
            .on_zoom_step(move |dir| seen.set(dir));
        click(&app, centre(&app, "1:1", 0));
        click(&app, centre(&app, "+", 0));
        assert_eq!(asked.borrow().as_slice(), &["1:1".to_string()]);
        assert_eq!(steps.get(), 1);
    }
}
