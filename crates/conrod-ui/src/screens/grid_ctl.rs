//! The grid's controller (`--page grid-demo`): the rows, the window of cells,
//! the thumbnails, and the keys.
//!
//! `ui/panel/photo-grid.slint` draws what this fills: the cells of
//! [`RowStore`] (greycard's slot model), each placed by `conrod_view::grid`,
//! the scroll offset, and the selection. Every input lands here: an arrow,
//! Home or End, a page, a click with Ctrl or Shift, the wheel (a scroll, or
//! with Ctrl a cell-size step), the scroll band's drag, and a resize.
//!
//! Thumbnails come from [`ThumbService`]: the rows on screen at the visible
//! priority, the window's margin behind them, and a generation floor that
//! drops the requests of a scroll the sheet has left. Delivery runs on the
//! decoder threads, so it crosses a channel and lands on the event loop in
//! the controller's timer.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use conrod_view::grid::{self, Layout};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::bridge::api::Api;
use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::color::monitor::MonitorProfile;
use crate::color::ColorState;
use crate::images::thumbs::{ThumbEvent, ThumbService, ThumbSettings, MARGIN, VISIBLE};
use crate::images::Pending;
use crate::models::cells::{Cells, RowStore};
use crate::models::rows::{self, Row};
use crate::{App, GridPlace, GridState};

/// How often the controller looks for landed pictures.
const TICK: Duration = Duration::from_millis(33);
/// How long a thumbnail waits for its file to appear before the cell says
/// it is unreadable: the mock album paints its JPEGs in the background.
const RETRY: Duration = Duration::from_millis(250);
/// How many tries a thumbnail gets, a few seconds' worth.
const TRIES: u32 = 40;
/// How much of the next row a key keeps in view, as a share of a row.
const PEEK: f32 = 0.35;
/// The most decoded pictures the sheet holds before it lets the far ones go.
const MAX_PICTURES: usize = 512;

/// One layout's inputs: the cache key of [`Layout`].
type LayoutKey = (u32, i32, i32, i32);

/// The grid's state, shared by the Slint callbacks and the event-loop timer.
pub struct GridCtl {
    app: slint::Weak<App>,
    rows: RefCell<Vec<Row>>,
    by_id: RefCell<HashMap<i64, usize>>,
    store: Rc<RowStore>,
    thumbs: Arc<ThumbService>,
    events: crossbeam_channel::Receiver<ThumbEvent>,
    /// The decode tickets of rows waiting for a picture, so the capture
    /// waits for them across a retry, and when each was asked: a request
    /// the service dropped (the file already in hand) would otherwise hold
    /// its ticket forever.
    held: RefCell<HashMap<i64, (Pending, Instant)>>,
    /// The size each picture was last asked for at: a cell now drawn larger
    /// asks for a larger one.
    asked: RefCell<HashMap<i64, u32>>,
    tries: RefCell<HashMap<i64, u32>>,
    retry_at: RefCell<HashMap<i64, Instant>>,
    layout: RefCell<Option<(LayoutKey, Rc<Layout>)>>,
    width: Cell<f32>,
    height: Cell<f32>,
    cell: Cell<f32>,
    columns: Cell<i32>,
    scroll: Cell<f32>,
    max_scroll: Cell<f32>,
    /// The current frame's row, -1 for none.
    selected: Cell<i32>,
    /// Where a Shift run starts, and what was picked before it: the run is
    /// added to that, and shrinks again as the keys turn back.
    anchor: Cell<i32>,
    before_run: RefCell<Vec<i32>>,
    /// The picked rows, sorted: what a bulk edit marks. None picked, a press
    /// marks the current frame alone.
    chosen: RefCell<Vec<i32>>,
    /// Select mode: a plain click picks and unpicks.
    selecting: Cell<bool>,
    /// Another view is on screen: the cursor follows, and nothing is laid out
    /// or decoded.
    hidden: Cell<bool>,
    generation: Cell<u64>,
    /// How many times a scroll has cancelled the older requests, for the
    /// tests that a scroll does.
    cancels: Cell<u64>,
    shape: Cell<i32>,
    exec: Option<Exec>,
    timer: slint::Timer,
}

impl GridCtl {
    /// The grid over `rows`, with `engine` for the keep/cull marks (none in
    /// a test that only draws).
    fn new(app: &App, rows: Vec<Row>, engine: Option<Arc<dyn EngineApi>>) -> Rc<GridCtl> {
        let store = RowStore::new();
        store.set_rows(rows.iter().map(|row| row.thumb.clone()).collect());
        let by_id = rows
            .iter()
            .enumerate()
            .map(|(at, row)| (row.id, at))
            .collect();
        let (sender, events) = crossbeam_channel::unbounded();
        let colors = Arc::new(ColorState::new(MonitorProfile::srgb()));
        let thumbs = ThumbService::new(ThumbSettings::default(), colors, move |event| {
            let _ = sender.send(event);
        });
        let exec = engine.map(Exec::new);
        let count = rows.len() as i32;
        let selected = if count > 0 { 0 } else { -1 };
        Rc::new(GridCtl {
            app: app.as_weak(),
            rows: RefCell::new(rows),
            by_id: RefCell::new(by_id),
            store,
            thumbs,
            events,
            held: RefCell::new(HashMap::new()),
            asked: RefCell::new(HashMap::new()),
            tries: RefCell::new(HashMap::new()),
            retry_at: RefCell::new(HashMap::new()),
            layout: RefCell::new(None),
            width: Cell::new(0.0),
            height: Cell::new(0.0),
            // The demo opens a step above the grid's own default: at
            // the full window width that is five columns, as the
            // in-shell grid draws them, and the captions fit their
            // cells instead of truncating.
            cell: Cell::new(grid::STEPS[3]),
            columns: Cell::new(1),
            scroll: Cell::new(0.0),
            max_scroll: Cell::new(0.0),
            selected: Cell::new(selected),
            anchor: Cell::new(selected),
            before_run: RefCell::new(Vec::new()),
            chosen: RefCell::new(Vec::new()),
            selecting: Cell::new(false),
            hidden: Cell::new(false),
            generation: Cell::new(0),
            cancels: Cell::new(0),
            shape: Cell::new(1),
            exec,
            timer: slint::Timer::default(),
        })
    }

    /// Wire the callbacks and start the delivery timer.
    fn wire(ctl: &Rc<GridCtl>) {
        let Some(app) = ctl.app.upgrade() else {
            return;
        };
        let state = app.global::<GridState>();
        {
            let ctl = ctl.clone();
            state.on_place(move |row, _shape| ctl.place(row));
        }
        state.on_bar_length(|span, far| grid::bar_length(span, far));
        state.on_bar_offset(|span, far, at| grid::bar_offset(span, far, at));
        state.on_bar_drag(|span, far, from, by| grid::bar_drag(span, far, from, by));
        {
            let ctl = ctl.clone();
            state.on_resized(move |width, height| ctl.resized(width, height));
        }
        {
            let ctl = ctl.clone();
            state.on_wheel(move |dy, ctrl| ctl.wheel(dy, ctrl));
        }
        {
            let ctl = ctl.clone();
            state.on_arrow(move |dx, dy, extend| {
                let to = grid::step(ctl.selected.get(), dx, dy, ctl.columns.get(), ctl.count());
                ctl.move_to(to, extend);
            });
        }
        {
            let ctl = ctl.clone();
            state.on_jump(move |end, extend| {
                let to = grid::end(end, ctl.count());
                ctl.move_to(to, extend);
            });
        }
        {
            let ctl = ctl.clone();
            state.on_page(move |dir, extend| {
                let to = grid::step(
                    ctl.selected.get(),
                    0,
                    dir * ctl.page_rows(),
                    ctl.columns.get(),
                    ctl.count(),
                );
                ctl.move_to(to, extend);
            });
        }
        {
            let ctl = ctl.clone();
            state.on_size_step(move |dir| ctl.size_step(dir));
        }
        {
            let ctl = ctl.clone();
            state.on_toggle_selecting(move || ctl.toggle_picked());
        }
        {
            let ctl = ctl.clone();
            state.on_select_all(move || ctl.select_all());
        }
        {
            let ctl = ctl.clone();
            state.on_frame_clicked(move |row, ctrl, shift| ctl.click(row, ctrl, shift));
        }
        {
            let ctl = ctl.clone();
            state.on_frame_kept(move |row| ctl.decide(row, true));
        }
        {
            let ctl = ctl.clone();
            state.on_frame_culled(move |row| ctl.decide(row, false));
        }
        {
            let ctl = ctl.clone();
            state.on_pick(move |row| ctl.pick(row));
        }
        {
            let ctl = ctl.clone();
            state.on_scroll_to(move |to| ctl.scroll_to(to));
        }
        // A key the sheet does not own (stars, undo, `?`, F8) goes to the
        // window's root hotkeys, so a click into the sheet cannot silence
        // them: the sheet's scope forwards what it rejects.
        {
            let ctl = ctl.clone();
            state.on_forward_key(move |text, control, shift, alt, repeat| {
                if let Some(app) = ctl.app.upgrade() {
                    app.invoke_hotkey(text, control, shift, alt, repeat);
                }
            });
        }
        // The delivery drain: decoder threads leave events in the channel,
        // and the retries of a thumbnail whose file is not written yet.
        let weak = Rc::downgrade(ctl);
        ctl.timer.start(slint::TimerMode::Repeated, TICK, move || {
            if let Some(ctl) = weak.upgrade() {
                let on_page = ctl.app.upgrade().is_some_and(|app| {
                    let page = app.global::<crate::AppState>().get_page();
                    page == "review" || page == "grid-demo"
                });
                if on_page {
                    ctl.drain();
                }
            }
        });
    }

    fn count(&self) -> i32 {
        self.rows.borrow().len() as i32
    }

    /// The width a cell is drawn at: `self.cell` is the least it may be,
    /// and `grid::cell_width` shares the sheet's room among the columns
    /// that fit, so the row fills the sheet as React's grid does.
    fn fit(&self) -> f32 {
        grid::cell_width(self.width.get(), self.cell.get())
    }

    /// The rows a page moves: what the sheet's height fits at the common
    /// row pitch, at least one.
    fn page_rows(&self) -> i32 {
        let pitch = grid::common_pitch(self.fit());
        if pitch <= 0.0 {
            return 1;
        }
        ((self.height.get() - 2.0 * grid::PAD) / pitch)
            .floor()
            .max(1.0) as i32
    }

    /// The layout at the current cell size, columns and shapes: the one
    /// last made when nothing changed, else made now.
    fn layout(&self) -> Rc<Layout> {
        let cell = self.fit();
        let columns = self.columns.get();
        let count = self.count();
        let shape = self.shape.get();
        let key: LayoutKey = (cell.to_bits(), columns, count, shape);
        if let Some((cached, layout)) = self.layout.borrow().as_ref() {
            if *cached == key {
                return layout.clone();
            }
        }
        let aspects: Vec<f32> = self.rows.borrow().iter().map(|row| row.aspect).collect();
        let made = Rc::new(Layout::new(cell, columns, count, &[], |i| {
            aspects.get(i as usize).copied().unwrap_or(0.0)
        }));
        *self.layout.borrow_mut() = Some((key, made.clone()));
        made
    }

    /// Where row `row` sits, from the layout and the window's width: the
    /// padding, then its column of cells as wide as the row's share, on
    /// the row's top.
    fn place(&self, row: i32) -> GridPlace {
        let cell = self.fit();
        let layout = self.layout();
        let aspect = self
            .rows
            .borrow()
            .get(row.max(0) as usize)
            .map(|row| row.aspect)
            .unwrap_or(0.0);
        match layout.place(row) {
            Some(place) => {
                let left = grid::PAD;
                GridPlace {
                    x: (left + place.col as f32 * (cell + grid::GAP)).into(),
                    y: (grid::PAD + place.y).into(),
                    pic: grid::picture_room(cell, aspect).into(),
                }
            }
            None => GridPlace {
                pic: cell.into(),
                ..GridPlace::default()
            },
        }
    }

    /// The sheet's size changed: the columns follow the width, and the
    /// window, the scroll range and the cells follow that.
    fn resized(&self, width: f32, height: f32) {
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        if self.width.get() == width && self.height.get() == height {
            return;
        }
        let anchor = self.anchor_row();
        self.width.set(width);
        self.height.set(height);
        self.columns.set(grid::columns(width, self.cell.get()));
        self.renumber();
        self.settle_on(anchor);
    }

    /// The row a change of size keeps where it is: the current frame while it
    /// is on screen, else the first whole row's first. With it, how far down
    /// the sheet it sits.
    fn anchor_row(&self) -> Option<(i32, f32)> {
        if self.hidden.get() || self.width.get() <= 0.0 || self.height.get() <= 0.0 {
            return None;
        }
        let layout = self.layout();
        let offset = |row: i32| Some(grid::PAD + layout.place(row)?.y - self.scroll.get());
        let pitch = grid::common_pitch(self.fit());
        let here = self.selected.get();
        offset(here)
            .filter(|at| *at > -pitch && *at < self.height.get())
            .map(|at| (here, at))
            .or_else(|| {
                (0..self.count())
                    .step_by(self.columns.get().max(1) as usize)
                    .find_map(|row| offset(row).filter(|at| *at >= 0.0).map(|at| (row, at)))
            })
    }

    /// Lay out again after a change of size, the anchored row left where it
    /// was as far as the sheet allows; with none, the current frame in view.
    fn settle_on(&self, anchor: Option<(i32, f32)>) {
        let Some((row, offset)) = anchor else {
            self.reveal(self.selected.get());
            return;
        };
        if let Some(place) = self.layout().place(row) {
            self.scroll.set(grid::PAD + place.y - offset);
        }
        if row == self.selected.get() {
            self.reveal(row);
        } else {
            self.refresh();
        }
    }

    /// A layout input changed: every binding that asks `place` asks again.
    fn renumber(&self) {
        self.shape.set(self.shape.get().wrapping_add(1));
        if let Some(app) = self.app.upgrade() {
            app.global::<GridState>().set_shape(self.shape.get());
        }
    }

    /// Lay the window out afresh at the current scroll: the cells it holds,
    /// the scroll's range, and the thumbnails they need.
    fn refresh(&self) {
        if self.hidden.get() || self.width.get() <= 0.0 || self.height.get() <= 0.0 {
            return;
        }
        self.columns
            .set(grid::columns(self.width.get(), self.cell.get()));
        let layout = self.layout();
        let max = layout.max_scroll(self.height.get(), 0.0);
        self.max_scroll.set(max);
        let scroll = self.scroll.get().clamp(0.0, max);
        self.scroll.set(scroll);
        let (first, count) = layout.window(scroll, self.height.get(), 0.0);
        let (had, _) = self.store.window();
        if first != had && self.store.window().1 > 0 {
            // The sheet has left the rows the older requests were for:
            // drop them, so a fast scroll never paints a row gone.
            self.cancels.set(self.cancels.get() + 1);
            self.drop_requests();
        }
        self.store.show(first, count);
        self.publish();
        self.request_window(first, count, &layout, scroll);
    }

    /// Let go of every picture still being waited for.
    fn drop_requests(&self) {
        self.generation.set(self.generation.get() + 1);
        self.thumbs.cancel_below(self.generation.get());
        let dropped = std::mem::take(&mut *self.held.borrow_mut());
        self.asked
            .borrow_mut()
            .retain(|id, _| !dropped.contains_key(id));
        self.tries.borrow_mut().clear();
        self.retry_at.borrow_mut().clear();
    }

    /// Put the controller's numbers on the Slint global.
    fn publish(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = app.global::<GridState>();
        state.set_columns(self.columns.get());
        state.set_cell_size(self.fit());
        state.set_scroll(self.scroll.get());
        state.set_max_scroll(self.max_scroll.get());
        state.set_count(self.count());
        state.set_shape(self.shape.get());
        state.set_selected(self.selected.get());
        state.set_selecting(self.selecting.get());
    }

    /// Ask for the pictures of the window: the rows on screen first, the
    /// margin behind them.
    fn request_window(&self, first: usize, count: usize, layout: &Layout, scroll: f32) {
        let visible = layout.visible(scroll, self.height.get(), 0.0);
        for row in first..first + count {
            let priority = match visible {
                Some((a, b)) if (a..=b).contains(&(row as i32)) => VISIBLE,
                _ => MARGIN,
            };
            self.request_row(row, priority);
        }
    }

    /// Ask for row `row`'s picture, once at each size it is drawn at.
    fn request_row(&self, row: usize, priority: u8) {
        let (id, path, failed) = {
            let rows = self.rows.borrow();
            let Some(row) = rows.get(row) else {
                return;
            };
            (row.id, row.thumb_path.clone(), row.thumb.failed)
        };
        let Some(path) = path.filter(|_| !failed) else {
            return;
        };
        let px = grid::render_size(self.fit());
        let asked = self.asked.borrow().get(&id).copied();
        if asked.is_some_and(|asked| !grid::asks_again(asked, px)) {
            return;
        }
        self.asked.borrow_mut().insert(id, px);
        self.held
            .borrow_mut()
            .insert(id, (Pending::new(), Instant::now()));
        self.thumbs
            .request(id, path, px, priority, self.generation.get());
    }

    /// Ask for frame `id`'s picture again: the last ask came to nothing.
    fn request_again(&self, id: i64) {
        self.held.borrow_mut().remove(&id);
        self.asked.borrow_mut().remove(&id);
        let row = self.by_id.borrow().get(&id).copied();
        if let Some(row) = row {
            self.request_row(row, MARGIN);
        }
    }

    /// Take what the decoders have left, and retry the files not written
    /// yet.
    fn drain(&self) {
        let _span = crate::ui_trace::Scope::new("grid-drain");
        while let Ok(event) = self.events.try_recv() {
            self.deliver(event);
        }
        let now = Instant::now();
        let due: Vec<i64> = self
            .retry_at
            .borrow()
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(id, _)| *id)
            .collect();
        for id in due {
            self.retry_at.borrow_mut().remove(&id);
            self.request_again(id);
        }
        // A ticket no event will answer: the service dropped the ask
        // because the same file was already being decoded. Let it go and
        // ask again; the running decode removes its mark when it ends.
        let stuck: Vec<i64> = self
            .held
            .borrow()
            .iter()
            .filter(|(_, (_, at))| now.duration_since(*at) > Duration::from_secs(3))
            .map(|(id, _)| *id)
            .collect();
        for id in stuck {
            self.request_again(id);
        }
    }

    /// One landed picture: on the event loop, the image goes on the row and
    /// its cell alone changes.
    fn deliver(&self, event: ThumbEvent) {
        match event {
            ThumbEvent::Ready {
                id,
                px,
                generation,
                picture,
                pending,
                ..
            } => {
                drop(pending);
                if generation < self.generation.get() {
                    return;
                }
                // A smaller picture asked for earlier can land after the one
                // that took its place.
                if self
                    .asked
                    .borrow()
                    .get(&id)
                    .is_some_and(|asked| px < *asked)
                    && self.cached_thumb(id).is_some()
                {
                    return;
                }
                self.held.borrow_mut().remove(&id);
                self.tries.borrow_mut().remove(&id);
                let image = picture.to_image();
                let row_at = self.by_id.borrow().get(&id).copied();
                if let Some(row) = row_at {
                    let thumb = {
                        let mut rows = self.rows.borrow_mut();
                        let Some(row) = rows.get_mut(row) else {
                            return;
                        };
                        row.thumb.image = image;
                        row.thumb.failed = false;
                        row.thumb.clone()
                    };
                    self.store.set_row(row, thumb);
                    self.trim_pictures();
                }
            }
            ThumbEvent::Failed {
                id,
                generation,
                pending,
                error,
                ..
            } => {
                drop(pending);
                if generation < self.generation.get() {
                    self.held.borrow_mut().remove(&id);
                    return;
                }
                let tries = {
                    let mut tries = self.tries.borrow_mut();
                    let count = tries.entry(id).or_insert(0);
                    *count += 1;
                    *count
                };
                if tries < TRIES {
                    self.retry_at
                        .borrow_mut()
                        .insert(id, Instant::now() + RETRY);
                    return;
                }
                self.held.borrow_mut().remove(&id);
                eprintln!("Conrod grid: frame {id}: {error}");
                let row_at = self.by_id.borrow().get(&id).copied();
                if let Some(row) = row_at {
                    let thumb = {
                        let mut rows = self.rows.borrow_mut();
                        let Some(row) = rows.get_mut(row) else {
                            return;
                        };
                        row.thumb.failed = true;
                        row.thumb.clone()
                    };
                    self.store.set_row(row, thumb);
                }
            }
        }
    }

    /// Let go of the pictures farthest from the window once there are many:
    /// a walk through a whole album must not hold every frame of it decoded.
    fn trim_pictures(&self) {
        let (first, count) = self.store.window();
        let keep = first.saturating_sub(count)..first + 2 * count;
        let most = MAX_PICTURES.max(3 * count);
        let far: Vec<usize> = {
            let rows = self.rows.borrow();
            let has = |row: &Row| row.thumb.image.size().width > 0;
            if self.asked.borrow().len() <= most
                || rows.iter().filter(|row| has(row)).count() <= most
            {
                return;
            }
            (0..rows.len())
                .filter(|at| !keep.contains(at) && has(&rows[*at]))
                .collect()
        };
        for at in far {
            let (id, thumb) = {
                let mut rows = self.rows.borrow_mut();
                rows[at].thumb.image = slint::Image::default();
                (rows[at].id, rows[at].thumb.clone())
            };
            self.asked.borrow_mut().remove(&id);
            self.store.set_row(at, thumb);
        }
    }

    /// Scroll by `dy`, or with `ctrl` step the cell size (greycard's
    /// `wheel-resizes`), by the same callback as the keys: Review answers it
    /// with its own slider's step.
    fn wheel(&self, dy: f32, ctrl: bool) {
        if !ctrl {
            self.scroll_by(dy);
        } else if let Some(app) = self.app.upgrade() {
            app.global::<GridState>()
                .invoke_size_step(if dy < 0.0 { 1 } else { -1 });
        }
    }

    fn scroll_by(&self, dy: f32) {
        self.scroll_to(self.scroll.get() + dy);
    }

    fn scroll_to(&self, to: f32) {
        let _span = crate::ui_trace::Scope::new("grid-scroll");
        let next = to.clamp(0.0, self.max_scroll.get());
        if next != self.scroll.get() {
            crate::poll::scrolled();
            self.scroll.set(next);
            if self.layout().window(next, self.height.get(), 0.0) == self.store.window() {
                if let Some(app) = self.app.upgrade() {
                    app.global::<GridState>().set_scroll(next);
                }
            } else {
                self.refresh();
            }
        }
    }

    /// A cell-size step through `grid::STEPS`, the current frame kept in
    /// view.
    fn size_step(&self, dir: i32) {
        let next = grid::zoom(self.cell.get(), dir);
        if next == self.cell.get() {
            return;
        }
        self.set_cell(next);
    }

    /// The scroll that shows `row` with the least movement.
    fn reveal(&self, row: i32) {
        if self.hidden.get() {
            return;
        }
        if row < 0 {
            self.refresh();
            return;
        }
        let layout = self.layout();
        let wanted = layout.reveal(self.scroll.get(), self.height.get(), row, 0.0);
        self.scroll.set(wanted);
        self.refresh();
    }

    /// A key's step: the cursor onto row `to`. With `extend` (Shift) the run
    /// from the anchor is picked; in Select mode the picks stay as they are;
    /// otherwise a step lets them go.
    fn move_to(&self, to: i32, extend: bool) {
        if to < 0 {
            return;
        }
        if extend {
            self.extend_to(to);
        } else {
            self.anchor.set(to);
            if !self.selecting.get() {
                self.clear_picks();
            }
        }
        self.selected.set(to);
        self.reveal_step(to);
        self.announce_cursor();
    }

    /// Bring a key's frame into view, a part of the next row with it.
    fn reveal_step(&self, row: i32) {
        if self.hidden.get() || row < 0 {
            return;
        }
        let peek = grid::common_pitch(self.fit()) * PEEK;
        let wanted =
            self.layout()
                .reveal_step(self.scroll.get(), self.height.get(), row, 0.0, peek);
        self.scroll.set(wanted);
        self.refresh();
    }

    /// A click on `row`: plain, Ctrl, Shift or in Select mode.
    fn click(&self, row: i32, ctrl: bool, shift: bool) {
        if row < 0 {
            return;
        }
        let mut at = row;
        if shift {
            self.extend_to(row);
        } else if self.selecting.get() {
            self.toggle_row(row);
        } else if ctrl {
            // The first Ctrl+click picks the frame it was on along with it.
            if self.chosen.borrow().is_empty() && self.selected.get() >= 0 {
                self.chosen.replace(vec![self.selected.get()]);
            }
            self.toggle_row(row);
            // The current frame is one of the picked: a frame taken out gives
            // it to the nearest still in.
            let left = self.chosen.borrow();
            if left.binary_search(&row).is_err() {
                at = *left
                    .iter()
                    .min_by_key(|had| (*had - row).abs())
                    .unwrap_or(&row);
            }
        } else {
            self.anchor.set(row);
            self.clear_picks();
        }
        self.selected.set(at);
        self.reveal(at);
        self.announce_cursor();
    }

    /// Pick the run from the anchor to `row`, with what was picked before it.
    fn extend_to(&self, row: i32) {
        if self.anchor.get() < 0 {
            self.anchor.set(row);
        }
        let anchor = self.anchor.get();
        let mut run = self.before_run.borrow().clone();
        // Back on its anchor a run is one frame, the current one: no pick.
        if row != anchor || !run.is_empty() {
            run.extend(anchor.min(row)..=anchor.max(row));
        }
        self.set_picks(run, self.selecting.get());
    }

    /// Row `row` in or out of the picks. A Shift run starts from here.
    fn toggle_row(&self, row: i32) {
        let mut chosen = self.chosen.borrow().clone();
        match chosen.binary_search(&row) {
            Ok(at) => {
                chosen.remove(at);
            }
            Err(at) => chosen.insert(at, row),
        }
        self.anchor.set(row);
        self.before_run.replace(chosen.clone());
        self.set_picks(chosen, self.selecting.get());
    }

    /// S: the current frame in or out of the picks. The first one starts
    /// Select mode, and with none left it is over.
    pub fn toggle_picked(&self) {
        let row = self.selected.get();
        if row < 0 {
            return;
        }
        if self.selecting.get() && *self.chosen.borrow() == [row] {
            self.clear_picks();
            return;
        }
        self.selecting.set(true);
        self.toggle_row(row);
    }

    /// Select mode on, with what is picked already, or off, with nothing.
    pub fn set_selecting(&self, on: bool) {
        if on {
            let picked = self.chosen.borrow().clone();
            self.set_picks(picked, true);
        } else {
            self.clear_picks();
        }
    }

    pub fn selecting(&self) -> bool {
        self.selecting.get()
    }

    /// Nothing picked, and Select mode off.
    pub fn clear_picks(&self) {
        self.before_run.borrow_mut().clear();
        self.set_picks(Vec::new(), false);
    }

    /// Ctrl+A: every frame in the current filter, in Select mode, as React's
    /// `selectAll` does (`Review.tsx:341-343`).
    pub fn select_all(&self) {
        self.set_picks((0..self.count()).collect(), true);
    }

    /// Pick `rows`, Select mode on or off: every cell whose mark changed is
    /// told, and Review hears of it.
    fn set_picks(&self, mut picks: Vec<i32>, selecting: bool) {
        picks.sort_unstable();
        picks.dedup();
        let mut changed = Vec::new();
        for (at, row) in self.rows.borrow_mut().iter_mut().enumerate() {
            let on = picks.binary_search(&(at as i32)).is_ok();
            if row.thumb.chosen != on {
                row.thumb.chosen = on;
                changed.push((at, row.thumb.clone()));
            }
        }
        self.chosen.replace(picks);
        self.selecting.set(selecting);
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = app.global::<GridState>();
        if changed.is_empty() && state.get_selecting() == selecting {
            return;
        }
        for (at, thumb) in changed {
            self.store.set_row(at, thumb);
        }
        state.set_selecting(selecting);
        let picks = self.chosen.borrow().clone();
        state.invoke_selection_changed(ModelRc::new(VecModel::from(picks)));
    }

    /// Tell the Review body which row is current: the inspector follows it.
    fn announce_cursor(&self) {
        if let Some(app) = self.app.upgrade() {
            app.global::<GridState>()
                .invoke_current_changed(self.selected.get());
        }
    }

    /// Move the cursor to `row` from another control (the Review body).
    /// Quiet: the caller already set Review's selected frame, so no
    /// `current-changed` is announced back — an announcement here is what
    /// overwrote Review's frame with the row the hidden grid happened to sit
    /// on.
    pub fn select_row(&self, row: i32) {
        if row < 0 || row >= self.count() {
            return;
        }
        self.anchor.set(row);
        if !self.selecting.get() {
            self.clear_picks();
        }
        self.selected.set(row);
        self.reveal_step(row);
    }

    /// Whether another view is on screen. A hidden sheet keeps its cursor and
    /// nothing more: Review feeds it again (`set_rows`) when it comes back.
    pub fn set_hidden(&self, hidden: bool) {
        if self.hidden.replace(hidden) != hidden && hidden {
            self.drop_requests();
        }
    }

    /// The current frame in view, after the list changed under it.
    pub fn show_current(&self) {
        self.reveal_step(self.selected.get());
    }

    /// The row index of frame `id`, if the sheet shows it.
    pub fn row_of_id(&self, id: i64) -> Option<i32> {
        self.by_id.borrow().get(&id).map(|row| *row as i32)
    }

    /// The frame id at the cursor row, if any row is current.
    pub fn selected_id(&self) -> Option<i64> {
        let row = self.selected.get();
        if row < 0 {
            return None;
        }
        self.rows.borrow().get(row as usize).map(|row| row.id)
    }

    /// Sync the cursor to frame `id` without announcing it (Review's
    /// selected frame is authoritative; the grid only follows). A no-op
    /// when the cursor is already on that row, so a Shift run the grid just
    /// announced is not let go by the sync that follows it. Returns whether
    /// the sheet shows `id`.
    pub fn sync_to_id(&self, id: i64) -> bool {
        let Some(row) = self.row_of_id(id) else {
            return false;
        };
        if self.selected.get() == row {
            return true;
        }
        self.select_row(row);
        true
    }

    pub(super) fn cached_thumb(&self, id: i64) -> Option<slint::Image> {
        let row = *self.by_id.borrow().get(&id)?;
        let image = self.rows.borrow().get(row)?.thumb.image.clone();
        (image.size().width > 0).then_some(image)
    }

    /// Set the least cell width from the toolbar's size slider.
    pub fn set_cell(&self, cell: f32) {
        if (cell - self.cell.get()).abs() < 0.5 {
            return;
        }
        let anchor = self.anchor_row();
        self.cell.set(cell);
        self.columns.set(grid::columns(self.width.get(), cell));
        self.renumber();
        self.settle_on(anchor);
    }

    /// Replace the rows under the sheet (a filter, a mark): the window, the
    /// cursor and the scroll follow, keeping the frame when it is shown, and
    /// the pictures already decoded stay. Quiet, like `select_row`: `keep` and
    /// `picked` are Review's own frame ids, and the sheet must not announce
    /// its rows back as a new selection.
    pub fn set_rows(&self, mut rows: Vec<Row>, keep: Option<i64>, picked: &[i64]) {
        let by_id: HashMap<i64, usize> = rows
            .iter()
            .enumerate()
            .map(|(at, row)| (row.id, at))
            .collect();
        {
            let (had, old) = (self.by_id.borrow(), self.rows.borrow());
            for row in &mut rows {
                if let Some(at) = had.get(&row.id) {
                    row.thumb.image = old[*at].thumb.image.clone();
                }
            }
        }
        let mut chosen: Vec<i32> = picked
            .iter()
            .filter_map(|id| by_id.get(id).map(|at| *at as i32))
            .collect();
        chosen.sort_unstable();
        for at in &chosen {
            rows[*at as usize].thumb.chosen = true;
        }
        self.store
            .set_rows(rows.iter().map(|row| row.thumb.clone()).collect());
        let at = keep
            .and_then(|id| by_id.get(&id).copied())
            .map(|at| at as i32)
            .unwrap_or(if rows.is_empty() { -1 } else { 0 });
        self.asked.borrow_mut().retain(|id, _| {
            by_id
                .get(id)
                .is_some_and(|at| rows[*at].thumb.image.size().width > 0)
        });
        self.rows.replace(rows);
        *self.by_id.borrow_mut() = by_id;
        self.anchor.set(at);
        self.before_run.replace(chosen.clone());
        self.chosen.replace(chosen);
        self.selected.set(at);
        self.renumber();
        self.refresh();
    }

    /// Keep (`keep`) or cull row `row`, as the pill and the keys do: the
    /// frame's mark moves here and on the engine.
    fn decide(&self, row: i32, keep: bool) {
        let (id, values) = {
            let mut rows = self.rows.borrow_mut();
            let Some(row) = rows.get_mut(row.max(0) as usize) else {
                return;
            };
            if keep {
                row.thumb.picked = !row.thumb.picked;
                row.thumb.rejected = false;
                row.thumb.suggested = false;
                row.thumb.keeper = row.thumb.picked;
            } else {
                row.thumb.rejected = !row.thumb.rejected;
                row.thumb.picked = false;
                row.thumb.suggested = false;
            }
            crate::models::rows::refresh_state(&mut row.thumb);
            let values = if keep {
                serde_json::json!({ "picked": row.thumb.picked })
            } else {
                serde_json::json!({ "rejected": row.thumb.rejected })
            };
            (row.id, values)
        };
        self.publish_row(row);
        self.mark(id, values);
    }

    /// Take a suggested keeper: the frame is picked, as pressing P does.
    fn pick(&self, row: i32) {
        let id = {
            let mut rows = self.rows.borrow_mut();
            let Some(row) = rows.get_mut(row.max(0) as usize) else {
                return;
            };
            row.thumb.picked = true;
            row.thumb.suggested = false;
            row.thumb.keeper = true;
            crate::models::rows::refresh_state(&mut row.thumb);
            row.id
        };
        self.publish_row(row);
        self.mark(id, serde_json::json!({ "picked": true }));
    }

    fn publish_row(&self, row: i32) {
        let thumb = {
            let rows = self.rows.borrow();
            let Some(row) = rows.get(row.max(0) as usize) else {
                return;
            };
            row.thumb.clone()
        };
        self.store.set_row(row.max(0) as usize, thumb);
    }

    /// The engine's mark, off the UI thread; the window's own state has
    /// already moved, so the click is drawn at once.
    fn mark(&self, id: i64, values: serde_json::Value) {
        let (Some(exec), Some(app)) = (&self.exec, self.app.upgrade()) else {
            return;
        };
        let (action, args) = Api::mark_call(id, values);
        exec.call(&app, action, args, |_, _| {});
    }
}

/// The grid over the review payload `engine` gives, wired to the window.
pub fn install(app: &App, engine: Option<Arc<dyn EngineApi>>) {
    let rows = engine
        .as_ref()
        .and_then(|engine| engine.review(0).ok())
        .map(|review| rows::from_review(&review))
        .unwrap_or_default();
    install_rows(app, rows, engine);
}

/// Install the grid over `rows` and return its controller (the tests hold
/// it to see the scroll's generation and the window).
pub fn install_rows(app: &App, rows: Vec<Row>, engine: Option<Arc<dyn EngineApi>>) -> Rc<GridCtl> {
    let ctl = GridCtl::new(app, rows, engine);
    GridCtl::wire(&ctl);
    app.global::<GridState>()
        .set_cells(ModelRc::new(Cells::new(ctl.store.clone())));
    let size = app.window().size().to_logical(app.window().scale_factor());
    ctl.resized(size.width, size.height);
    ctl
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use conrod_view::types::Review;
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, Model, SharedString};

    fn review(count: i64) -> Review {
        let frames = (0..count)
            .map(|i| conrod_view::types::ReviewFrame {
                id: i + 1,
                path: format!("/photos/frame-{i}.CR3"),
                status: "done".into(),
                width: Some(6000),
                height: Some(4000),
                rating: Some(0.5 + (i % 4) as f64 / 10.0),
                burst_key: Some(i / 4),
                ..Default::default()
            })
            .collect();
        Review {
            frames,
            ..Review::default()
        }
    }

    /// The page, shown, with `count` rows and the layout settled.
    fn grid(count: i64) -> (App, Rc<GridCtl>) {
        let app = window();
        app.global::<crate::AppState>().set_page("grid-demo".into());
        let ctl = install_rows(&app, rows::from_review(&review(count)), None);
        settle(&app);
        (app, ctl)
    }

    fn settle(app: &App) {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(4.0, 4.0),
        });
    }

    fn press(app: &App, key: Key) {
        let text: SharedString = key.into();
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }

    fn press_shifted(app: &App, key: Key) {
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Shift.into(),
        });
        press(app, key);
        app.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Shift.into(),
        });
    }

    fn wheel(app: &App, x: f32, y: f32, dy: f32) {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(x, y),
        });
        app.window().dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(x, y),
            delta_x: 0.0,
            delta_y: dy,
        });
    }

    #[test]
    fn arrows_move_the_focus_and_the_selection() {
        let (app, ctl) = grid(40);
        let columns = ctl.columns.get();
        assert!(columns > 1);
        assert_eq!(ctl.selected.get(), 0);
        press(&app, Key::RightArrow);
        assert_eq!(ctl.selected.get(), 1);
        press(&app, Key::DownArrow);
        assert_eq!(ctl.selected.get(), 1 + columns);
        press(&app, Key::LeftArrow);
        assert_eq!(ctl.selected.get(), columns);
        press(&app, Key::UpArrow);
        assert_eq!(ctl.selected.get(), 0);
        // Down from the top row never leaves the list.
        press(&app, Key::UpArrow);
        assert_eq!(ctl.selected.get(), 0);
    }

    #[test]
    fn home_end_and_pages_jump_and_a_page_moves_a_screen() {
        let (app, ctl) = grid(400);
        press(&app, Key::End);
        assert_eq!(ctl.selected.get(), 399);
        assert!(ctl.scroll.get() > 0.0, "End reveals the last row");
        press(&app, Key::Home);
        assert_eq!(ctl.selected.get(), 0);
        assert_eq!(ctl.scroll.get(), 0.0);
        press(&app, Key::PageDown);
        assert!(ctl.selected.get() >= ctl.page_rows(), "a page down");
        let after = ctl.selected.get();
        press(&app, Key::PageUp);
        assert!(ctl.selected.get() < after, "and back");
    }

    #[test]
    fn shift_extends_the_selection_from_the_anchor() {
        let (app, ctl) = grid(40);
        press_shifted(&app, Key::RightArrow);
        press_shifted(&app, Key::RightArrow);
        press_shifted(&app, Key::RightArrow);
        assert_eq!(ctl.selected.get(), 3);
        assert_eq!(*ctl.chosen.borrow(), vec![0, 1, 2, 3]);
        // The cells carry the flag: the picked run reads as chosen.
        let cells = Cells::new(ctl.store.clone());
        for slot in 0..cells.row_count() {
            let cell = cells.row_data(slot).unwrap();
            assert_eq!(cell.thumb.chosen, (0..=3).contains(&cell.row));
        }
    }

    #[test]
    fn reveal_scrolls_the_focused_cell_into_view() {
        let (app, ctl) = grid(400);
        assert_eq!(ctl.scroll.get(), 0.0);
        // Down ten rows: the focus leaves the first screen and the sheet
        // follows it.
        for _ in 0..10 {
            press(&app, Key::DownArrow);
        }
        let focused = ctl.selected.get();
        assert!(focused >= 10);
        assert!(ctl.scroll.get() > 0.0);
        let layout = ctl.layout();
        let place = layout.place(focused).expect("the focused row");
        let top = grid::PAD + place.y;
        let room = grid::picture_room(ctl.fit(), 2.0 / 3.0);
        let bottom = top + room + grid::LABEL;
        assert!(top >= ctl.scroll.get() - 1.0, "the row's top is on screen");
        assert!(
            bottom <= ctl.scroll.get() + ctl.height.get() + 1.0,
            "and its foot"
        );
        assert_eq!(
            app.global::<GridState>().get_scroll(),
            ctl.scroll.get(),
            "the window draws the same offset"
        );
    }

    #[test]
    fn a_scroll_cancels_the_older_generation() {
        let (app, ctl) = grid(400);
        assert_eq!(ctl.generation.get(), 0);
        assert_eq!(ctl.cancels.get(), 0);
        let (first, _) = ctl.store.window();
        wheel(&app, 100.0, 100.0, -900.0);
        assert!(ctl.scroll.get() > 0.0, "the wheel scrolled the sheet");
        assert!(ctl.store.window().0 > first, "the window moved");
        assert_eq!(ctl.generation.get(), 1, "one generation on");
        assert_eq!(ctl.cancels.get(), 1, "and the older requests cancelled");
        // A second scroll cancels again.
        wheel(&app, 100.0, 100.0, -900.0);
        assert_eq!(ctl.generation.get(), 2);
        assert_eq!(ctl.cancels.get(), 2);
    }

    #[test]
    fn the_wheel_follows_a_native_flickable_for_scrolling_and_for_the_ctrl_cell_size() {
        let (app, ctl) = grid(400);
        wheel(&app, 100.0, 100.0, -900.0);
        for delta in [120.0, -120.0] {
            let before = ctl.scroll.get();
            wheel(&app, 100.0, 100.0, delta);
            let content = before - ctl.scroll.get();
            let native = crate::testing::native_content_shift(delta);
            assert!(content != 0.0 && content.signum() == native.signum(),
                "a wheel of {delta} moved the grid's content {content}; a native Flickable moves {native}");
        }
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Control.into(),
        });
        for delta in [120.0, -120.0] {
            let before = ctl.cell.get();
            wheel(&app, 100.0, 100.0, delta);
            let native = crate::testing::native_content_shift(delta);
            assert!(
                ctl.cell.get() != before,
                "a ctrl wheel of {delta} stepped the cell size"
            );
            assert_eq!(
                ctl.cell.get() > before,
                native > 0.0,
                "cells grow when the wheel moves a native page toward its top"
            );
        }
        app.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Control.into(),
        });
    }

    #[test]
    fn ctrl_wheel_steps_the_cell_size_within_its_steps() {
        let (_app, ctl) = grid(40);
        assert_eq!(ctl.cell.get(), grid::STEPS[3], "the demo's opening step");
        ctl.wheel(-120.0, true);
        assert_eq!(ctl.cell.get(), grid::STEPS[4]);
        ctl.wheel(120.0, true);
        assert_eq!(ctl.cell.get(), grid::STEPS[3]);
        // The ends hold.
        for _ in 0..10 {
            ctl.wheel(120.0, true);
        }
        assert_eq!(ctl.cell.get(), grid::STEPS[0]);
        for _ in 0..10 {
            ctl.wheel(-120.0, true);
        }
        assert_eq!(ctl.cell.get(), grid::STEPS[grid::STEPS.len() - 1]);
    }

    #[test]
    fn a_card_is_its_picture_with_no_caption_under_it() {
        // The subject, the time and the stars sit over the picture's foot, so
        // the cell keeps no room under it; a footer left here would be a gap.
        assert_eq!(grid::LABEL, 0.0);
    }

    #[test]
    fn a_click_moves_the_current_frame_and_ctrl_picks_from_it() {
        let (app, ctl) = grid(40);
        let columns = ctl.columns.get();
        // A plain click on the second cell of the first row.
        let place = ctl.place(1);
        let x = place.x + 10.0;
        // The grid sits under the 40 px title strip.
        let y = place.y + 10.0 + 40.0;
        for event in [
            WindowEvent::PointerMoved {
                position: LogicalPosition::new(x, y),
            },
            WindowEvent::PointerPressed {
                position: LogicalPosition::new(x, y),
                button: PointerEventButton::Left,
            },
            WindowEvent::PointerReleased {
                position: LogicalPosition::new(x, y),
                button: PointerEventButton::Left,
            },
        ] {
            app.window().dispatch_event(event);
        }
        assert_eq!(ctl.selected.get(), 1);
        assert!(
            ctl.chosen.borrow().is_empty(),
            "a click looks at a frame, it picks none"
        );
        // Ctrl+click on the first cell picks it and the frame the cursor was
        // on, and the cursor follows the pointer.
        let first = ctl.place(0);
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Control.into(),
        });
        for event in [
            WindowEvent::PointerMoved {
                position: LogicalPosition::new(first.x + 10.0, first.y + 10.0 + 40.0),
            },
            WindowEvent::PointerPressed {
                position: LogicalPosition::new(first.x + 10.0, first.y + 10.0 + 40.0),
                button: PointerEventButton::Left,
            },
            WindowEvent::PointerReleased {
                position: LogicalPosition::new(first.x + 10.0, first.y + 10.0 + 40.0),
                button: PointerEventButton::Left,
            },
        ] {
            app.window().dispatch_event(event);
        }
        app.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Control.into(),
        });
        assert_eq!(ctl.selected.get(), 0);
        assert_eq!(*ctl.chosen.borrow(), vec![0, 1]);
        assert!(columns > 1);
    }
    #[test]
    fn a_key_the_sheet_rejects_reaches_the_window_hotkeys_after_a_click() {
        let (app, ctl) = grid(40);
        let seen: Rc<std::cell::RefCell<Vec<String>>> =
            Rc::new(std::cell::RefCell::new(Vec::new()));
        let recorded = seen.clone();
        app.on_hotkey(move |text, _, _, _, _| recorded.borrow_mut().push(text.to_string()));
        // Click the second cell: the sheet takes the keys, as it does on
        // Review. The root verbs must still answer from there.
        let place = ctl.place(1);
        let position = LogicalPosition::new(place.x + 10.0, place.y + 10.0 + 40.0);
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Left,
            },
            WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            },
        ] {
            app.window().dispatch_event(event);
        }
        for text in ["3", "?", "u"] {
            app.window()
                .dispatch_event(WindowEvent::KeyPressed { text: text.into() });
            app.window()
                .dispatch_event(WindowEvent::KeyReleased { text: text.into() });
        }
        assert_eq!(*seen.borrow(), vec!["3", "?", "u"]);
        // And the sheet's own keys still work from the same focus.
        press(&app, Key::RightArrow);
        assert_eq!(ctl.selected.get(), 2);
    }

    #[test]
    fn a_programmatic_cursor_sync_does_not_announce_back() {
        // Review's selected frame is authoritative: when it syncs this
        // (possibly hidden) grid, the grid must not announce its row as
        // a new user selection — that announcement overwrote Review's
        // frame with whatever row the grid sat on (R3).
        let (app, ctl) = grid(40);
        let seen: Rc<std::cell::RefCell<Vec<i32>>> = Rc::new(std::cell::RefCell::new(Vec::new()));
        let recorded = seen.clone();
        app.global::<GridState>()
            .on_current_changed(move |row| recorded.borrow_mut().push(row));

        ctl.select_row(3);
        assert!(seen.borrow().is_empty(), "select_row stays quiet");
        assert_eq!(ctl.selected_id(), Some(4), "row 3 is frame id 4 here");
        assert_eq!(ctl.row_of_id(4), Some(3));

        ctl.set_rows(rows::from_review(&review(40)), Some(5), &[]);
        assert!(seen.borrow().is_empty(), "set_rows stays quiet");
        assert_eq!(ctl.selected_id(), Some(5));

        // A real user move still announces, from the synced row.
        press(&app, Key::RightArrow);
        assert_eq!(*seen.borrow(), vec![5]);
        assert_eq!(ctl.selected_id(), Some(6));
    }

    fn picked(ctl: &GridCtl) -> Vec<i32> {
        ctl.chosen.borrow().clone()
    }

    #[test]
    fn an_arrow_only_moves_the_cursor_and_lets_a_run_go() {
        let (app, ctl) = grid(40);
        let told = Rc::new(Cell::new(0));
        let count = told.clone();
        app.global::<GridState>()
            .on_selection_changed(move |_| count.set(count.get() + 1));
        press(&app, Key::RightArrow);
        press(&app, Key::DownArrow);
        assert_eq!(picked(&ctl), Vec::<i32>::new());
        assert_eq!(told.get(), 0, "nothing picked, nothing to tell");
        // A Shift run is picked, and shrinks as the keys turn back.
        press(&app, Key::Home);
        press_shifted(&app, Key::RightArrow);
        press_shifted(&app, Key::RightArrow);
        assert_eq!(picked(&ctl), vec![0, 1, 2]);
        press_shifted(&app, Key::LeftArrow);
        assert_eq!(picked(&ctl), vec![0, 1]);
        press_shifted(&app, Key::LeftArrow);
        assert_eq!(picked(&ctl), Vec::<i32>::new(), "back where it began");
        press_shifted(&app, Key::RightArrow);
        press(&app, Key::RightArrow);
        assert_eq!((picked(&ctl), ctl.selected.get()), (vec![], 2));
    }

    #[test]
    fn s_picks_as_the_arrows_walk_and_the_last_one_out_ends_it() {
        let (app, ctl) = grid(40);
        let state = app.global::<GridState>();
        let s = || {
            for event in [
                WindowEvent::KeyPressed { text: "s".into() },
                WindowEvent::KeyReleased { text: "s".into() },
            ] {
                app.window().dispatch_event(event);
            }
        };
        s();
        assert_eq!((picked(&ctl), state.get_selecting()), (vec![0], true));
        press(&app, Key::RightArrow);
        press(&app, Key::RightArrow);
        s();
        assert_eq!(picked(&ctl), vec![0, 2], "a walk keeps what is picked");
        // A run adds to it, from the frame picked last.
        press_shifted(&app, Key::RightArrow);
        assert_eq!(picked(&ctl), vec![0, 2, 3]);
        press_shifted(&app, Key::LeftArrow);
        assert_eq!(picked(&ctl), vec![0, 2]);
        s();
        press(&app, Key::Home);
        s();
        assert_eq!((picked(&ctl), state.get_selecting()), (vec![], false));
    }

    #[test]
    fn a_click_in_select_mode_picks_and_unpicks() {
        let (_app, ctl) = grid(40);
        ctl.set_selecting(true);
        assert_eq!(picked(&ctl), Vec::<i32>::new());
        for row in [4, 7, 4] {
            ctl.click(row, false, false);
        }
        assert_eq!((picked(&ctl), ctl.selected.get()), (vec![7], 4));
        ctl.click(9, false, true);
        assert_eq!(
            picked(&ctl),
            vec![4, 5, 6, 7, 8, 9],
            "Shift runs from the last click"
        );
        ctl.set_selecting(false);
        assert_eq!(picked(&ctl), Vec::<i32>::new());
    }

    #[test]
    fn a_frame_taken_out_leaves_the_cursor_on_one_still_picked() {
        let (_app, ctl) = grid(40);
        ctl.click(2, false, false);
        ctl.click(6, true, false);
        ctl.click(20, true, false);
        assert_eq!((picked(&ctl), ctl.selected.get()), (vec![2, 6, 20], 20));
        ctl.click(20, true, false);
        assert_eq!((picked(&ctl), ctl.selected.get()), (vec![2, 6], 6));
    }

    #[test]
    fn the_picks_and_the_pictures_outlive_a_change_of_rows() {
        let (_app, ctl) = grid(40);
        ctl.rows.borrow_mut()[6].thumb.image = pixel();
        ctl.click(2, false, false);
        ctl.click(6, true, false);
        // The filter lets the first three frames go.
        let mut fewer = rows::from_review(&review(40));
        fewer.drain(..3);
        ctl.set_rows(fewer, Some(7), &[7]);
        assert_eq!((picked(&ctl), ctl.selected_id()), (vec![3], Some(7)));
        assert!(ctl.cached_thumb(7).is_some());
    }

    #[test]
    fn a_hidden_sheet_keeps_its_cursor_and_asks_for_nothing() {
        let (_app, ctl) = grid(400);
        ctl.set_hidden(true);
        let (scroll, window) = (ctl.scroll.get(), ctl.store.window());
        assert!(ctl.sync_to_id(300));
        ctl.set_cell(360.0);
        assert_eq!((ctl.scroll.get(), ctl.store.window()), (scroll, window));
        ctl.set_hidden(false);
        ctl.set_rows(rows::from_review(&review(400)), Some(300), &[]);
        ctl.show_current();
        assert!(ctl.scroll.get() > 0.0, "back on screen, on its frame");
        assert!(ctl.store.has_cell(299));
    }

    #[test]
    fn a_long_walk_lets_go_of_the_pictures_behind_it() {
        let (_app, ctl) = grid(2000);
        for row in 0..1500 {
            ctl.rows.borrow_mut()[row].thumb.image = pixel();
            ctl.asked.borrow_mut().insert(row as i64 + 1, 256);
        }
        ctl.trim_pictures();
        let (first, count) = ctl.store.window();
        let held = ctl
            .rows
            .borrow()
            .iter()
            .filter(|row| row.thumb.image.size().width > 0)
            .count();
        assert!(held <= first + 2 * count, "{held} held");
        assert!(ctl.cached_thumb(1).is_some(), "what is on screen stays");
        assert!(
            !ctl.asked.borrow().contains_key(&1500),
            "and is asked for again"
        );
    }

    fn pixel() -> slint::Image {
        slint::Image::from_rgb8(slint::SharedPixelBuffer::new(1, 1))
    }
}
