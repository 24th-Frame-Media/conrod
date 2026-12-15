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
use conrod_view::selection;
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
const TICK: Duration = Duration::from_millis(16);
/// How long a thumbnail waits for its file to appear before the cell says
/// it is unreadable: the mock album paints its JPEGs in the background.
const RETRY: Duration = Duration::from_millis(250);
/// How many tries a thumbnail gets, a few seconds' worth.
const TRIES: u32 = 40;
/// Quiet boundary for a page-entry wheel tail: suppressed events extend
/// the tail by this much; a longer quiet gap ends it.
const WHEEL_TAIL_QUIET: Duration = Duration::from_millis(150);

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
    tries: RefCell<HashMap<i64, u32>>,
    retry_at: RefCell<HashMap<i64, Instant>>,
    layout: RefCell<Option<(LayoutKey, Rc<Layout>)>>,
    width: Cell<f32>,
    height: Cell<f32>,
    cell: Cell<f32>,
    columns: Cell<i32>,
    scroll: Cell<f32>,
    max_scroll: Cell<f32>,
    /// Wheel-tail suppression deadline (armed only by a prior gesture).
    wheel_tail_until: Cell<Option<Instant>>,
    selected: Cell<i32>,
    focused: Cell<i32>,
    anchor: Cell<i32>,
    chosen: RefCell<Vec<i32>>,
    selecting: Cell<bool>,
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
            wheel_tail_until: Cell::new(None),
            selected: Cell::new(selected),
            focused: Cell::new(selected),
            anchor: Cell::new(selected),
            chosen: RefCell::new(if count > 0 { vec![0] } else { Vec::new() }),
            selecting: Cell::new(false),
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
                let to = grid::step(ctl.focused.get(), dx, dy, ctl.columns.get(), ctl.count());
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
                let ctl2 = ctl.clone();
                let step = ctl2.page_rows();
                let to = grid::step(
                    ctl.focused.get(),
                    0,
                    dir * step,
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
            state.on_toggle_selecting(move || {
                ctl.selecting.set(!ctl.selecting.get());
                if let Some(app) = ctl.app.upgrade() {
                    app.global::<GridState>().set_selecting(ctl.selecting.get());
                }
            });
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
                ctl.drain();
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
        self.width.set(width);
        self.height.set(height);
        self.columns.set(grid::columns(width, self.cell.get()));
        self.renumber();
        self.refresh();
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
        if self.width.get() <= 0.0 || self.height.get() <= 0.0 {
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
            self.generation.set(self.generation.get() + 1);
            self.cancels.set(self.cancels.get() + 1);
            self.thumbs.cancel_below(self.generation.get());
            self.held.borrow_mut().clear();
            self.tries.borrow_mut().clear();
            self.retry_at.borrow_mut().clear();
        }
        self.store.show(first, count);
        self.publish();
        self.request_window(first, count, &layout, scroll);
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
        state.set_focused(self.focused.get());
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

    /// Ask for row `row`'s picture, unless it has one, failed, or waits.
    fn request_row(&self, row: usize, priority: u8) {
        let (id, path, has) = {
            let rows = self.rows.borrow();
            let Some(row) = rows.get(row) else {
                return;
            };
            (
                row.id,
                row.thumb_path.clone(),
                row.thumb.image.size().width > 0 || row.thumb.failed,
            )
        };
        if has {
            return;
        }
        let Some(path) = path else {
            return;
        };
        if self.held.borrow().contains_key(&id) {
            return;
        }
        self.held
            .borrow_mut()
            .insert(id, (Pending::new(), Instant::now()));
        self.thumbs.request(
            id,
            path,
            grid::render_size(self.fit()),
            priority,
            self.generation.get(),
        );
    }

    /// Take what the decoders have left, and retry the files not written
    /// yet.
    fn drain(&self) {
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
            if let Some(row) = self.by_id.borrow().get(&id).copied() {
                self.request_row(row, MARGIN);
            }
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
            self.held.borrow_mut().remove(&id);
            if let Some(row) = self.by_id.borrow().get(&id).copied() {
                self.request_row(row, MARGIN);
            }
        }
    }

    /// One landed picture: on the event loop, the image goes on the row and
    /// its cell alone changes.
    fn deliver(&self, event: ThumbEvent) {
        match event {
            ThumbEvent::Ready {
                id,
                generation,
                picture,
                pending,
                ..
            } => {
                drop(pending);
                self.held.borrow_mut().remove(&id);
                self.tries.borrow_mut().remove(&id);
                if generation < self.generation.get() {
                    return;
                }
                let image = picture.to_image();
                if let Some(row) = self.by_id.borrow().get(&id).copied() {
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
                if let Some(row) = self.by_id.borrow().get(&id).copied() {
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

    /// A raw Slint wheel delta (negative is scroll-down, positive is
    /// wheel-up), or with `ctrl` a cell-size step (wheel-up zooms in).
    /// Programmatic scrolls (`scroll_to` from the band) do not pass
    /// through here and are never gated.
    fn wheel(&self, dy: f32, ctrl: bool) {
        if self.wheel_tail_active() {
            return;
        }
        if ctrl {
            self.size_step(if dy > 0.0 { 1 } else { -1 });
        } else {
            self.scroll_by(-dy);
        }
    }

    /// Arm tail suppression: called on Review entry only when the Library
    /// scroll was actually moving, so its late axis events cannot scroll
    /// this page. Each suppressed event extends the tail by the quiet
    /// boundary; deliberate scrolling after a quiet gap works.
    pub fn arm_wheel_tail(&self) {
        self.wheel_tail_until
            .set(Some(Instant::now() + WHEEL_TAIL_QUIET));
    }

    fn wheel_tail_active(&self) -> bool {
        let now = Instant::now();
        match self.wheel_tail_until.get() {
            Some(until) if now < until => {
                self.wheel_tail_until.set(Some(now + WHEEL_TAIL_QUIET));
                true
            }
            _ => false,
        }
    }

    fn scroll_by(&self, dy: f32) {
        let next = (self.scroll.get() + dy).clamp(0.0, self.max_scroll.get());
        if next != self.scroll.get() {
            self.scroll.set(next);
            self.refresh();
        }
    }

    fn scroll_to(&self, to: f32) {
        let next = to.clamp(0.0, self.max_scroll.get());
        if next != self.scroll.get() {
            self.scroll.set(next);
            self.refresh();
        }
    }

    /// A cell-size step through `grid::STEPS`, the current frame kept in
    /// view.
    fn size_step(&self, dir: i32) {
        let next = grid::zoom(self.cell.get(), dir);
        if next == self.cell.get() {
            return;
        }
        self.cell.set(next);
        self.columns.set(grid::columns(self.width.get(), next));
        self.renumber();
        self.reveal(self.selected.get());
    }

    /// The scroll that shows `row` with the least movement.
    fn reveal(&self, row: i32) {
        if row < 0 {
            self.refresh();
            return;
        }
        let layout = self.layout();
        let wanted = layout.reveal(self.scroll.get(), self.height.get(), row, 0.0);
        self.scroll.set(wanted);
        self.refresh();
    }

    /// Move the focus to `to`, extending the selection from the anchor
    /// when `extend` (Shift).
    fn move_to(&self, to: i32, extend: bool) {
        if to < 0 {
            return;
        }
        self.focused.set(to);
        if extend {
            let anchor = if self.anchor.get() >= 0 {
                self.anchor.get()
            } else {
                to
            };
            let shown: Vec<usize> = (0..self.count() as usize).collect();
            let run = selection::range(&shown, anchor as usize, to as usize);
            self.set_chosen(run.iter().map(|row| *row as i32).collect());
            self.selected.set(to);
        } else {
            self.selected.set(to);
            self.anchor.set(to);
            self.set_chosen(vec![to]);
        }
        self.reveal(to);
    }

    /// A click on `row`: plain, Ctrl, Shift or in multi-select mode.
    fn click(&self, row: i32, ctrl: bool, shift: bool) {
        if row < 0 {
            return;
        }
        self.focused.set(row);
        if shift {
            let anchor = if self.anchor.get() >= 0 {
                self.anchor.get()
            } else {
                row
            };
            let shown: Vec<usize> = (0..self.count() as usize).collect();
            let run = selection::range(&shown, anchor as usize, row as usize);
            self.set_chosen(run.iter().map(|r| *r as i32).collect());
            self.selected.set(row);
        } else if ctrl || self.selecting.get() {
            let mut chosen = self.chosen.borrow().clone();
            match chosen.binary_search(&row) {
                Ok(at) => {
                    chosen.remove(at);
                }
                Err(at) => chosen.insert(at, row),
            }
            self.set_chosen(chosen);
            self.selected.set(row);
        } else {
            self.selected.set(row);
            self.anchor.set(row);
            self.set_chosen(vec![row]);
        }
        self.reveal(row);
    }

    /// Ctrl+A: every frame in the current filter, in multi-select, as React's
    /// `selectAll` does (`Review.tsx:341-343`).
    fn select_all(&self) {
        let all: Vec<i32> = (0..self.count()).collect();
        self.set_chosen(all);
        self.selecting.set(true);
        self.publish();
    }

    /// The selection's set, as rows: every row whose flag changed is told
    /// to its cell. A user move announces the change to Review; a
    /// programmatic sync from Review does not (see `set_chosen_quiet`).
    fn set_chosen(&self, rows: Vec<i32>) {
        self.set_chosen_inner(rows, true);
    }

    /// Set the chosen rows without announcing them: Review already owns
    /// this cursor move, and an announcement would write the grid's row
    /// index back over Review's frame id as if it were a fresh user move.
    fn set_chosen_quiet(&self, rows: Vec<i32>) {
        self.set_chosen_inner(rows, false);
    }

    fn set_chosen_inner(&self, rows: Vec<i32>, announce: bool) {
        let mut rows = rows;
        rows.sort_unstable();
        rows.dedup();
        let old = std::mem::replace(&mut *self.chosen.borrow_mut(), rows);
        let new = self.chosen.borrow().clone();
        let mut changed: Vec<i32> = old.iter().chain(new.iter()).copied().collect();
        changed.sort_unstable();
        changed.dedup();
        for row in changed {
            let on = new.binary_search(&row).is_ok();
            let thumb = {
                let mut rows = self.rows.borrow_mut();
                let Some(row) = rows.get_mut(row.max(0) as usize) else {
                    continue;
                };
                if row.thumb.chosen == on {
                    continue;
                }
                row.thumb.chosen = on;
                row.thumb.clone()
            };
            self.store.set_row(row.max(0) as usize, thumb);
        }
        if announce {
            self.announce();
        }
    }

    /// Tell the Review body which rows the multi-select holds now, and which
    /// row is current: the strip follows the cursor, not only the set.
    fn announce(&self) {
        if let Some(app) = self.app.upgrade() {
            let chosen: Vec<i32> = self.chosen.borrow().clone();
            let state = app.global::<GridState>();
            state.invoke_selection_changed(ModelRc::new(VecModel::from(chosen)));
            state.invoke_current_changed(self.selected.get());
        }
    }

    /// The columns the sheet fits at the current cell size.
    pub fn columns(&self) -> i32 {
        self.columns.get()
    }

    /// Move the cursor to `row` from another control (the Review body).
    /// Quiet: the caller already set Review's selected frame, so no
    /// `current-changed`/`selection-changed` is announced back — an
    /// announcement here is what overwrote Review's frame with the row
    /// the hidden grid happened to sit on.
    pub fn select_row(&self, row: i32) {
        if row < 0 || row >= self.count() {
            return;
        }
        self.selected.set(row);
        self.focused.set(row);
        self.anchor.set(row);
        self.set_chosen_quiet(vec![row]);
        self.reveal(row);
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
    /// when the cursor is already on that row, so a Shift-extended user
    /// selection the grid just announced is not collapsed by the sync
    /// that follows it. Returns whether the sheet shows `id`.
    pub fn sync_to_id(&self, id: i64) -> bool {
        let Some(row) = self.row_of_id(id) else {
            return false;
        };
        if self.selected.get() == row && self.focused.get() == row {
            return true;
        }
        self.select_row(row);
        true
    }

    /// Set the least cell width from the toolbar's size slider.
    pub fn set_cell(&self, cell: f32) {
        if (cell - self.cell.get()).abs() < 0.5 {
            return;
        }
        self.cell.set(cell);
        self.columns.set(grid::columns(self.width.get(), cell));
        self.renumber();
        self.reveal(self.selected.get());
    }

    /// Replace the rows under the sheet (a filter, a mark): the window, the
    /// selection and the scroll follow, keeping the frame when it is shown.
    /// Quiet, like `select_row`: `keep` is Review's selected frame id, and
    /// the sheet must not announce its row back as a new selection.
    pub fn set_rows(&self, rows: Vec<Row>, keep: Option<i64>) {
        let by_id: HashMap<i64, usize> = rows
            .iter()
            .enumerate()
            .map(|(at, row)| (row.id, at))
            .collect();
        self.store
            .set_rows(rows.iter().map(|row| row.thumb.clone()).collect());
        let at = keep
            .and_then(|id| by_id.get(&id).copied())
            .map(|at| at as i32)
            .unwrap_or(if rows.is_empty() { -1 } else { 0 });
        self.rows.replace(rows);
        *self.by_id.borrow_mut() = by_id;
        self.selected.set(at);
        self.focused.set(at);
        self.anchor.set(at);
        self.chosen.borrow_mut().clear();
        self.set_chosen_quiet(if at >= 0 { vec![at] } else { Vec::new() });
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
        assert_eq!(ctl.focused.get(), 0);
        press(&app, Key::RightArrow);
        assert_eq!(ctl.focused.get(), 1);
        assert_eq!(ctl.selected.get(), 1);
        press(&app, Key::DownArrow);
        assert_eq!(ctl.focused.get(), 1 + columns);
        press(&app, Key::LeftArrow);
        assert_eq!(ctl.focused.get(), columns);
        press(&app, Key::UpArrow);
        assert_eq!(ctl.focused.get(), 0);
        // Down from the top row never leaves the list.
        press(&app, Key::UpArrow);
        assert_eq!(ctl.focused.get(), 0);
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
        assert!(ctl.focused.get() >= ctl.page_rows(), "a page down");
        let after = ctl.focused.get();
        press(&app, Key::PageUp);
        assert!(ctl.focused.get() < after, "and back");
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
        let focused = ctl.focused.get();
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

    /// Slint wheel signs: negative delta scrolls down (offset grows),
    /// positive scrolls up — over the cells, by actual dispatched events.
    #[test]
    fn the_wheel_scrolls_down_on_negative_delta_and_up_on_positive() {
        let (app, ctl) = grid(400);
        wheel(&app, 100.0, 100.0, -120.0);
        assert_eq!(ctl.scroll.get(), 120.0, "wheel down grows the offset");
        wheel(&app, 100.0, 100.0, 120.0);
        assert_eq!(ctl.scroll.get(), 0.0, "wheel up shrinks it back");
    }

    /// A page-entry gesture guard eats the previous page's late wheel
    /// events, then deliberate scrolling works again.
    #[test]
    fn an_armed_wheel_tail_is_suppressed_until_a_quiet_gap() {
        let (app, ctl) = grid(400);
        ctl.arm_wheel_tail();
        wheel(&app, 100.0, 100.0, -900.0);
        assert_eq!(ctl.scroll.get(), 0.0, "the old gesture cannot scroll");
        std::thread::sleep(Duration::from_millis(450));
        wheel(&app, 100.0, 100.0, -120.0);
        assert_eq!(ctl.scroll.get(), 120.0, "deliberate scroll works after");
    }

    #[test]
    fn ctrl_wheel_steps_the_cell_size_within_its_steps() {
        let (_app, ctl) = grid(40);
        assert_eq!(ctl.cell.get(), grid::STEPS[3], "the demo's opening step");
        // Slint delta: positive is wheel-up (zoom in), negative is down.
        ctl.wheel(120.0, true);
        assert_eq!(ctl.cell.get(), grid::STEPS[4]);
        ctl.wheel(-120.0, true);
        assert_eq!(ctl.cell.get(), grid::STEPS[3]);
        // The ends hold.
        for _ in 0..10 {
            ctl.wheel(-120.0, true);
        }
        assert_eq!(ctl.cell.get(), grid::STEPS[0]);
        for _ in 0..10 {
            ctl.wheel(120.0, true);
        }
        assert_eq!(ctl.cell.get(), grid::STEPS[grid::STEPS.len() - 1]);
    }

    #[test]
    fn the_caption_has_two_lines_under_the_picture() {
        // The cell draws its caption in `label-height`, which
        // `photo-grid.slint` sets to `grid::LABEL`: React's `.body`, the
        // file's name and then the car's chips. A footer a line short
        // would clip the chips and a line long would leave a gap.
        assert_eq!(grid::LABEL, 44.0);
    }

    #[test]
    fn a_click_moves_the_current_frame_and_ctrl_toggles_the_set() {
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
        assert_eq!(*ctl.chosen.borrow(), vec![1]);
        // Ctrl+click the first cell adds it to the set, and the current
        // frame follows the pointer as React's `onSelect` does.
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
            app.window().dispatch_event(WindowEvent::KeyPressed {
                text: text.into(),
            });
            app.window().dispatch_event(WindowEvent::KeyReleased {
                text: text.into(),
            });
        }
        assert_eq!(*seen.borrow(), vec!["3", "?", "u"]);
        // And the sheet's own keys still work from the same focus.
        press(&app, Key::RightArrow);
        assert_eq!(ctl.focused.get(), 2);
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

        ctl.set_rows(rows::from_review(&review(40)), Some(5));
        assert!(seen.borrow().is_empty(), "set_rows stays quiet");
        assert_eq!(ctl.selected_id(), Some(5));
        assert_eq!(ctl.focused.get(), 4);

        // A real user move still announces, from the synced row.
        press(&app, Key::RightArrow);
        assert_eq!(*seen.borrow(), vec![5]);
        assert_eq!(ctl.selected_id(), Some(6));
    }

}
