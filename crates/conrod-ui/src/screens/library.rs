//! The Library page (`--page library`), split lane L49a.
//!
//! `ui/panel/library.slint` draws the screen bar, the alert line, the two
//! labelled album groups, the 3:2 cover card and the two sheets. This
//! controller owns what changes: the one status filter, the search, the sort,
//! the size slider, the groups and each card's whole anatomy — all from the
//! ported `conrod_view::library` logic — plus the covers from
//! [`ThumbService`] and the engine calls behind the overflow menu (rename,
//! rescan, forget) and the queue.
//!
//! The albums are the browser mock's four until the shell attaches the real
//! engine (`attach`), so `--page library --mock` is a stable snapshot. The
//! left sidebar (Status, TOTALS, WATCH) is L34b's; this module only answers
//! its `status-filter`.
//!
//! The global statistics sheet (L49b), the Import sheet (L46) and the setup
//! wizard are the shell's sheets, and the rename prompt, the forget confirm
//! and the toasts are the shell's dialogs and toast host (L36a): this
//! controller asks through them, records `last-action`, and invokes the
//! shell's navigation callbacks (`open-job`/`open-scan`) for
//! its cards, primaries and menu instead of stopping at the record.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use conrod_view::i18n;
use conrod_view::library::{
    self as view, AlbumMenuItem, CardOptions, JobContext, LibraryContext, ScanLine, StripError,
    StripWork,
};
use conrod_view::types::Job;
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::bridge::adoption::Adoption;
use crate::bridge::EngineApi;
use crate::color::monitor::MonitorProfile;
use crate::color::ColorState;
use crate::images::thumbs::{ThumbEvent, ThumbService, ThumbSettings, VISIBLE};
use crate::images::Pending;
use crate::models::{kept, same_things, write_rows};
use crate::{App, LibraryCardRow, LibraryState};

/// How often the controller looks for landed covers.
const TICK: Duration = Duration::from_millis(33);
/// How long an album with no cover picture waits before the engine is asked
/// for one again.
const COVER_RETRY: Duration = Duration::from_secs(10);
/// How long a cover waits for its file to appear: the mock album paints its
/// JPEGs in the background.
const RETRY: Duration = Duration::from_millis(250);
/// How many tries a cover gets, a few seconds' worth.
const TRIES: u32 = 40;
/// The page's horizontal padding, as `Library.tsx`'s `.lib-zone` has it.
const ZONE_PAD: f64 = 16.0;
/// The card grid's gap, `--space-4`.
const GRID_GAP: f64 = 16.0;

/// One card's data the model does not carry: the view's own placeholder flag
/// and whether its picture failed.
struct CardState {
    row: LibraryCardRow,
    /// The card is a placeholder whatever the picture does (`card_view`).
    needs_placeholder: bool,
    /// The picture failed for good.
    failed: bool,
    /// The primary action's id (`unqueue`, `resume`, `identify`, `open`).
    action: String,
}

/// One engine command's answer, sent back from its worker thread.
enum CommandReply {
    Rename {
        id: i64,
        label: String,
        result: anyhow::Result<()>,
    },
    Rescan {
        id: i64,
        result: anyhow::Result<()>,
    },
    Unqueue {
        album: String,
        result: anyhow::Result<()>,
    },
    Forget {
        id: i64,
        result: anyhow::Result<()>,
    },
    /// A cover lookup finished on its worker: `found` is whether the engine
    /// named a picture (and the thumbnail service already has the ask).
    Cover {
        id: i64,
        found: bool,
    },
}

/// The library page's state, shared by its Slint callbacks and the cover
/// delivery timer.
pub struct LibraryCtl {
    app: slint::Weak<App>,
    jobs: RefCell<Vec<Job>>,
    /// The one status filter the shell's sidebar sets.
    status: RefCell<String>,
    search: RefCell<String>,
    /// The index into `view::sort_options`.
    sort: Cell<usize>,
    cell: Cell<i64>,
    /// The prefs file the size slider is kept in (`conrod.cell.albums`);
    /// none in tests and demos.
    prefs: RefCell<Option<Rc<RefCell<crate::prefs::Prefs>>>>,
    width: Cell<f64>,
    /// The page's own height (the window minus the title strip): the
    /// viewport arrow navigation reveals cards against.
    height: Cell<f64>,
    attention_len: Cell<usize>,
    /// Whether a card of the group has a line under its action, so the group's
    /// cards make room for it.
    attention_hint: Cell<bool>,
    ready_hint: Cell<bool>,
    ready_len: Cell<usize>,
    empty_page: Cell<bool>,
    /// The albums stay empty (`--state empty`) even after the engine attaches.
    empty: Cell<bool>,
    /// The snapshot state to reapply after an attach (`confirm`, `rename`).
    overlay: RefCell<Option<String>>,
    states: RefCell<HashMap<i64, CardState>>,
    positions: RefCell<HashMap<i64, (bool, usize)>>,
    attention: RefCell<Rc<VecModel<LibraryCardRow>>>,
    ready: RefCell<Rc<VecModel<LibraryCardRow>>>,
    thumbs: Arc<ThumbService>,
    events: crossbeam_channel::Receiver<ThumbEvent>,
    images: RefCell<HashMap<i64, slint::Image>>,
    /// The mosaic's other crops, by album: slot 0 and 1 are the second and
    /// third car; a slot that failed or is not here yet stays empty.
    tiles: RefCell<HashMap<i64, [Option<slint::Image>; 2]>>,
    held: RefCell<HashMap<i64, (Pending, Instant)>>,
    tries: RefCell<HashMap<i64, u32>>,
    retry_at: RefCell<HashMap<i64, Instant>>,
    failed: RefCell<HashSet<i64>>,
    /// Albums whose cover path a worker is still looking up.
    resolving: RefCell<HashSet<i64>>,
    /// Albums the engine had no picture for when last asked. Asking again is
    /// quiet: a card that waited each time would blink every few seconds.
    bare: RefCell<HashSet<i64>>,
    confirm_job: Cell<i64>,
    prompt_job: Cell<i64>,
    /// The card the keyboard is on (-1 for none), mirrored to the global
    /// so its ring and real focus follow arrows and clicks (audit R5).
    focused: Cell<i64>,
    /// The column a run of ↑ and ↓ keeps to, past the short rows on its way.
    column: Cell<Option<usize>>,
    /// Whether the one start-up key grab has fired (see `drain`).
    grabbed: Cell<bool>,
    /// What the engine is doing (active slot, queue, operations, the scan
    /// snapshot), as the job board last read it: every card's state is derived
    /// from the rows and this, never from a row's status alone.
    ctx: RefCell<JobContext>,
    /// What the wall last drew its groups from; a change regroups, anything
    /// else only patches the cards that show progress.
    shape: RefCell<Vec<(i64, String, i64, String, &'static str, Option<i64>)>>,
    engine: RefCell<Option<Arc<dyn EngineApi>>>,
    /// The workers' answers, drained on the event-loop timer.
    commands: crossbeam_channel::Sender<CommandReply>,
    replies: crossbeam_channel::Receiver<CommandReply>,
    timer: slint::Timer,
}

impl LibraryCtl {
    fn new(app: &App) -> Rc<LibraryCtl> {
        let (sender, events) = crossbeam_channel::unbounded();
        let (commands, replies) = crossbeam_channel::unbounded();
        let colors = Arc::new(ColorState::new(MonitorProfile::srgb()));
        let thumbs = ThumbService::new(ThumbSettings::default(), colors, move |event| {
            let _ = sender.send(event);
        });
        Rc::new(LibraryCtl {
            app: app.as_weak(),
            jobs: RefCell::new(Vec::new()),
            status: RefCell::new("all".into()),
            search: RefCell::new(String::new()),
            sort: Cell::new(0),
            cell: Cell::new(view::DEFAULT_CELL),
            prefs: RefCell::new(None),
            width: Cell::new(1440.0),
            height: Cell::new(0.0),
            attention_len: Cell::new(0),
            attention_hint: Cell::new(false),
            ready_hint: Cell::new(false),
            ready_len: Cell::new(0),
            empty_page: Cell::new(false),
            empty: Cell::new(false),
            overlay: RefCell::new(None),
            states: RefCell::new(HashMap::new()),
            positions: RefCell::new(HashMap::new()),
            attention: RefCell::new(Rc::new(VecModel::default())),
            ready: RefCell::new(Rc::new(VecModel::default())),
            thumbs,
            events,
            images: RefCell::new(HashMap::new()),
            tiles: RefCell::new(HashMap::new()),
            held: RefCell::new(HashMap::new()),
            tries: RefCell::new(HashMap::new()),
            retry_at: RefCell::new(HashMap::new()),
            failed: RefCell::new(HashSet::new()),
            resolving: RefCell::new(HashSet::new()),
            bare: RefCell::new(HashSet::new()),
            confirm_job: Cell::new(-1),
            prompt_job: Cell::new(-1),
            focused: Cell::new(-1),
            column: Cell::new(None),
            grabbed: Cell::new(false),
            ctx: RefCell::new(JobContext::default()),
            shape: RefCell::new(Vec::new()),
            engine: RefCell::new(None),
            commands,
            replies,
            timer: slint::Timer::default(),
        })
    }

    fn jobs_context(&self) -> LibraryContext {
        self.ctx.borrow().clone()
    }

    /// The albums the job board last read and the engine's live view, onto
    /// the wall: a new group or order republishes the wall, a share moving
    /// only patches the cards that draw one.
    fn sync_board(&self) {
        if !crate::job_board::fed() || self.empty.get() {
            return;
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let rows = crate::job_board::rows();
        let ctx = crate::job_board::context(&app);
        let shape: Vec<_> = rows
            .iter()
            .map(|job| {
                (
                    job.id,
                    job.label.clone(),
                    job.total,
                    job.status.clone(),
                    view::status_bucket(job, &ctx),
                    ctx.queue_position(job.id),
                )
            })
            .collect();
        let rows_changed = *self.jobs.borrow() != rows;
        let ctx_changed = *self.ctx.borrow() != ctx;
        if !rows_changed && !ctx_changed {
            return;
        }
        self.jobs.replace(rows);
        self.ctx.replace(ctx);
        if *self.shape.borrow() != shape {
            self.shape.replace(shape);
            self.publish();
        } else {
            self.patch_cards();
        }
    }

    /// Redraw the cards whose words moved (a scan's count, its time left)
    /// without rebuilding the wall.
    fn patch_cards(&self) {
        let jobs = self.jobs.borrow().clone();
        let ctx = self.jobs_context();
        let scanning_elsewhere = ctx.active_job.is_some() || !ctx.starting.is_empty();
        let mut changed = Vec::new();
        {
            let mut states = self.states.borrow_mut();
            for job in &jobs {
                let Some(entry) = states.get_mut(&job.id) else {
                    continue;
                };
                let card = view::card_view(
                    job,
                    &CardOptions {
                        ctx: ctx.clone(),
                        scanning_elsewhere: scanning_elsewhere
                            && view::status_bucket(job, &ctx) != "scanning",
                    },
                );
                let chip = card.chip.text.as_str();
                if entry.row.chip.as_str() == chip
                    && entry.row.meta.as_str() == card.meta
                    && entry.row.percent == card.percent as i32
                    && entry.row.has_bar == card.bar
                {
                    continue;
                }
                entry.row.chip = card.chip.text.clone().into();
                entry.row.meta = card.meta.clone().into();
                entry.row.percent = card.percent as i32;
                entry.row.has_bar = card.bar;
                changed.push(job.id);
            }
        }
        for id in changed {
            self.refresh_row(id);
        }
    }

    /// The number the page asked for last, or the default window's.
    fn content_width(&self) -> f64 {
        (self.width.get() - 2.0 * ZONE_PAD).max(0.0)
    }

    fn card_width(&self) -> i64 {
        view::grid_card_width(self.content_width(), self.cell.get(), GRID_GAP)
    }

    /// The page's size changed: the card width and the narrow layout follow
    /// the width; the height is kept for scroll-into-view.
    fn resized(&self, width: f64, height: f64) {
        if height > 0.0 {
            self.height.set(height);
        }
        if width <= 0.0 {
            return;
        }
        self.width.set(width);
        self.publish_size();
    }

    /// One group's columns and card width at the page's content width: as
    /// many tracks as fit, but no more than the group holds, so a short
    /// group fills its row (audit R5). `group_len` 0 draws nothing.
    fn group_size(&self, group_len: usize) -> (usize, i64) {
        let content = self.content_width();
        let cell = self.cell.get();
        (
            view::grid_group_columns(content, cell, GRID_GAP, group_len),
            view::grid_group_card_width(content, cell, GRID_GAP, group_len),
        )
    }

    /// One card's whole height at a card width: the 3:2 cover, the name,
    /// the meta line and the action, with its hint where the group has one.
    fn card_height_at(card_width: i64, hint: bool) -> f64 {
        let words = if hint { 106.0 } else { 84.0 };
        (card_width.max(1) as f64 * 2.0 / 3.0 + words).round()
    }

    /// Where the groups and the cards sit in the scrolled column, worked out
    /// here rather than by nested layouts: a window that starts at one size
    /// and is given another leaves the scroll content's layout stale. Each
    /// group sits at its own columns and card height.
    fn publish_geometry(&self, state: &LibraryState) {
        let attention = self.attention_len.get();
        let ready = self.ready_len.get();
        let (attention_cols, attention_w) = self.group_size(attention);
        let (ready_cols, ready_w) = self.group_size(ready);
        let attention_h_full = Self::card_height_at(attention_w, self.attention_hint.get());
        let ready_h_full = Self::card_height_at(ready_w, self.ready_hint.get());
        let rows = |n: usize, cols: usize| -> f64 { (n as f64 / cols.max(1) as f64).ceil() };
        let block = |card_h: f64, n: usize, cols: usize| -> f64 {
            if n == 0 {
                0.0
            } else {
                32.0 + card_h * rows(n, cols) + (rows(n, cols) - 1.0) * GRID_GAP
            }
        };
        let attention_h = block(attention_h_full, attention, attention_cols);
        let ready_h = block(ready_h_full, ready, ready_cols);
        let gap = if attention > 0 && ready > 0 {
            GRID_GAP + 8.0
        } else {
            0.0
        };
        let attention_y = 16.0;
        let ready_y = attention_y + attention_h + gap;
        let content = if self.empty_page.get() || (attention == 0 && ready == 0) {
            640.0
        } else {
            16.0 + attention_h + gap + ready_h + 32.0
        };
        state.set_attention_card_height(attention_h_full as f32);
        state.set_ready_card_height(ready_h_full as f32);
        state.set_attention_y(attention_y as f32);
        state.set_ready_y(ready_y as f32);
        state.set_content_height(content.max(600.0) as f32);
    }

    fn columns(&self) -> usize {
        view::grid_columns(self.content_width(), self.cell.get(), GRID_GAP)
    }

    fn publish_size(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = app.global::<LibraryState>();
        state.set_narrow(self.width.get() < 1000.0);
        // Under this the bar's controls do not fit beside its words, with some
        // room for longer languages, and they get a row of their own.
        state.set_cramped(self.width.get() < 860.0);
        state.set_cell(self.cell.get() as i32);
        state.set_cell_index(view::cell_index(self.cell.get()) as i32);
        state.set_card_width(self.card_width() as f32);
        state.set_columns(self.columns() as i32);
        let (attention_cols, attention_w) = self.group_size(self.attention_len.get());
        state.set_attention_columns(attention_cols as i32);
        state.set_attention_card_width(attention_w as f32);
        let (ready_cols, ready_w) = self.group_size(self.ready_len.get());
        state.set_ready_columns(ready_cols as i32);
        state.set_ready_card_width(ready_w as f32);
        self.publish_geometry(&state);
    }

    /// The visible groups' album ids, attention first: the wall's order,
    /// for the keyboard and for keeping its focus on a card that remains.
    fn group_orders(&self) -> (Vec<i64>, Vec<i64>) {
        let jobs = self.jobs.borrow().clone();
        let ctx = self.jobs_context();
        let search = self.search.borrow().clone();
        let status = self.status.borrow().clone();
        let sort_options = view::sort_options();
        let sort = sort_options
            .get(self.sort.get())
            .map(|(value, _)| *value)
            .unwrap_or("newest");
        let visible = view::visible_jobs(&jobs, &search, &status, &ctx);
        let groups = view::group_albums(&visible, &ctx, sort);
        (
            groups.attention.iter().map(|job| job.id).collect(),
            groups.ready.iter().map(|job| job.id).collect(),
        )
    }

    /// Put the wall's cursor on one card (or nowhere, for -1).
    fn focus_card(&self, id: i64) {
        self.focused.set(id);
        self.column.set(None);
        if let Some(app) = self.app.upgrade() {
            app.global::<LibraryState>().set_focused_id(id as i32);
        }
    }

    /// One arrow on the wall: work out the next card from the groups as
    /// drawn, put the keyboard on it, and scroll just enough to reveal it
    /// (audit R5: the cards were unreachable by keys; only a click focused
    /// one).
    fn card_nav(&self, dx: i32, dy: i32) {
        let (attention, ready) = self.group_orders();
        let groups: [&[i64]; 2] = [&attention, &ready];
        let columns = [
            self.group_size(attention.len()).0,
            self.group_size(ready.len()).0,
        ];
        let from = self.focused.get();
        let column = self
            .column
            .get()
            .or_else(|| view::card_place(&groups, &columns, from).map(|(_, _, column)| column));
        if let Some(id) = view::card_nav_target(&groups, &columns, from, column, dx, dy) {
            self.focus_card(id);
            if dy != 0 {
                self.column.set(column);
            }
            self.reveal(id, &attention, &ready);
        }
    }

    /// Home and End: the wall's first card, or its last.
    fn card_jump(&self, end: bool) {
        let (attention, ready) = self.group_orders();
        let mut ids = attention.iter().chain(&ready).copied();
        if let Some(id) = if end { ids.last() } else { ids.next() } {
            self.focus_card(id);
            self.reveal(id, &attention, &ready);
        }
    }

    /// The cursor's card in view, where there is one.
    fn show_focused(&self) {
        let (attention, ready) = self.group_orders();
        self.reveal(self.focused.get(), &attention, &ready);
    }

    /// Page Up and Down: as many rows as the pane shows, and at least one.
    fn card_page(&self, dir: i32) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = app.global::<LibraryState>();
        let row = state
            .get_ready_card_height()
            .max(state.get_attention_card_height()) as f64
            + GRID_GAP;
        let rows = (self.viewport_height(&state) / row).floor().max(1.0) as i32;
        for _ in 0..rows {
            self.card_nav(0, dir.signum());
        }
    }

    /// The height the wall shows its cards in: the page less its bar and the
    /// alert line.
    fn viewport_height(&self, state: &LibraryState) -> f64 {
        let bar = if self.width.get() < 760.0 { 88.0 } else { 48.0 };
        let alert = if state.get_alert().is_empty() {
            0.0
        } else {
            30.0
        };
        self.height.get() - bar - alert
    }

    /// Whether a sheet or a text field owns the keyboard right now: the
    /// start-up grab stands down then, so it never steals from a dialog or a
    /// half-typed search.
    fn keys_busy(app: &App) -> bool {
        app.global::<crate::Keys>().get_typing()
            || !app.global::<crate::Shell>().get_sheet().is_empty()
            || app.get_confirm_open()
            || app.get_prompt_open()
            || app.global::<crate::WhatsNewState>().get_open()
    }

    /// What the wall must show for one card, as a top and a height in the
    /// scrolled column: the card with the gap around it, and its group's
    /// heading (32 px) when it is in the first row. From the geometry
    /// `publish_geometry` published.
    fn card_rect(
        &self,
        state: &LibraryState,
        attention: &[i64],
        ready: &[i64],
        id: i64,
    ) -> Option<(f64, f64)> {
        let group = |ids: &[i64], top: f32, height: f32| -> Option<(f64, f64)> {
            let at = ids.iter().position(|candidate| *candidate == id)?;
            let cols = self.group_size(ids.len()).0.max(1);
            let row = at / cols;
            let above = if row == 0 { 32.0 } else { 0.0 };
            Some((
                top as f64 + 32.0 + row as f64 * (height as f64 + GRID_GAP) - above - GRID_GAP,
                height as f64 + above + 2.0 * GRID_GAP,
            ))
        };
        group(
            attention,
            state.get_attention_y(),
            state.get_attention_card_height(),
        )
        .or_else(|| group(ready, state.get_ready_y(), state.get_ready_card_height()))
    }

    /// Scroll the wall just enough to reveal the focused card in the
    /// pane's actual viewport (the page height less the bar and any alert
    /// line). Sets only the scroll global: focus itself never moves here.
    fn reveal(&self, id: i64, attention: &[i64], ready: &[i64]) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if self.height.get() <= 0.0 {
            return;
        }
        let state = app.global::<LibraryState>();
        let Some((card_y, card_h)) = self.card_rect(&state, attention, ready, id) else {
            return;
        };
        let viewport_h = self.viewport_height(&state);
        let content_h = state.get_content_height() as f64;
        let current = -(state.get_scroll_y() as f64);
        let target = view::reveal_scroll(current, card_y, card_h, viewport_h, content_h);
        state.set_scroll_y((-(target as f32)).into());
    }

    /// The albums, grouped and filtered, onto the global.
    fn publish(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = app.global::<LibraryState>();
        let jobs = self.jobs.borrow().clone();
        let ctx = self.jobs_context();
        let search = self.search.borrow().clone();
        let status = self.status.borrow().clone();
        let sort_options = view::sort_options();
        let sort = sort_options
            .get(self.sort.get())
            .map(|(value, _)| *value)
            .unwrap_or("newest");

        let visible = view::visible_jobs(&jobs, &search, &status, &ctx);
        let groups = view::group_albums(&visible, &ctx, sort);
        let states = conrod_view::job_state::derive_all(&jobs, &ctx);
        let lead = conrod_view::job_state::primary(&states);
        // Only the engine's scan slot makes another album wait in line: a row
        // that merely still says "scanning" does not.
        let scanning = ctx.active_job.is_some() || !ctx.starting.is_empty();
        let other_unfinished = jobs.iter().any(|job| {
            Some(job.id) != lead.map(|lead| lead.id)
                && (job.total == 0
                    || matches!(job.status.as_str(), "stopped" | "incomplete" | "queued"))
        });
        let scanning_elsewhere = scanning && other_unfinished;
        let work = view::strip_work(&StripWork {
            error: jobs
                .iter()
                .find(|job| job.status == "error")
                .map(|job| StripError {
                    label: job.label.clone(),
                    kind: "folder_unreachable".into(),
                }),
            scan: lead.map(|lead| ScanLine {
                label: lead.label.clone(),
                percent: lead.percent,
                stage: (!lead.stage.is_empty()).then(|| lead.stage.clone()),
                eta: (!lead.eta.is_empty()).then(|| lead.eta.clone()),
            }),
            queue_labels: Vec::new(),
            elsewhere: scanning_elsewhere,
        });

        let attention_label = i18n::t("Needs attention", None, None);
        let ready_label = i18n::t("Ready to review", None, None);
        let photos: i64 = jobs.iter().map(|job| job.total.max(0)).sum();
        let count_line = format!(
            "{} · {}",
            view::album_count(jobs.len() as i64),
            photo_count(photos)
        );

        {
            let mut states = self.states.borrow_mut();
            states.retain(|id, _| jobs.iter().any(|job| job.id == *id));
        }
        {
            let mut images = self.images.borrow_mut();
            images.retain(|id, _| jobs.iter().any(|job| job.id == *id));
            self.tiles
                .borrow_mut()
                .retain(|id, _| jobs.iter().any(|job| job.id == *id));
        }
        let attention_rows = self.rows_for(
            &groups.attention,
            &ctx,
            scanning_elsewhere,
            &attention_label,
        );
        let ready_rows = self.rows_for(&groups.ready, &ctx, scanning_elsewhere, &ready_label);

        // The same albums keep their cards: a poll must not take the one that is
        // pointed at, or its open menu, from under the pointer.
        let kept_cards = |held: &RefCell<Rc<VecModel<LibraryCardRow>>>, rows: &[LibraryCardRow]| {
            let shown = held.borrow().clone();
            if same_things(&*shown, rows, |row| row.id) {
                write_rows(&shown, rows.to_vec());
            } else {
                held.replace(Rc::new(VecModel::from(rows.to_vec())));
            }
            ModelRc::from(held.borrow().clone())
        };
        let attention_model = kept_cards(&self.attention, &attention_rows);
        let ready_model = kept_cards(&self.ready, &ready_rows);
        {
            let mut positions = self.positions.borrow_mut();
            positions.clear();
            for (at, row) in attention_rows.iter().enumerate() {
                positions.insert(row.id as i64, (true, at));
            }
            for (at, row) in ready_rows.iter().enumerate() {
                positions.insert(row.id as i64, (false, at));
            }
        }

        state.set_has_albums(!jobs.is_empty());
        state.set_count_line(count_line.into());
        state.set_alert(if work.tone == "bad" {
            work.text.clone().into()
        } else {
            "".into()
        });
        let hinted = |rows: &[LibraryCardRow]| rows.iter().any(|row| !row.hint.is_empty());
        self.attention_hint.set(hinted(&attention_rows));
        self.ready_hint.set(hinted(&ready_rows));
        self.attention_len.set(attention_rows.len());
        self.ready_len.set(ready_rows.len());
        // The keyboard's card survives a republish only while its album is
        // still on the wall; a filtered or forgotten card drops the focus
        // instead of leaving the ring on a card that is gone.
        let focused = self.focused.get();
        if focused >= 0
            && !attention_rows
                .iter()
                .chain(ready_rows.iter())
                .any(|row| row.id as i64 == focused)
        {
            self.focus_card(-1);
        }
        self.empty_page.set(jobs.is_empty());
        state.set_attention_title(attention_label.into());
        state.set_attention_count(attention_rows.len() as i32);
        state.set_attention(attention_model);
        state.set_ready_title(ready_label.into());
        state.set_ready_count(ready_rows.len() as i32);
        state.set_ready(ready_model);
        state.set_no_match(!jobs.is_empty() && visible.is_empty());
        state.set_sort_labels(kept(
            state.get_sort_labels(),
            sort_options
                .iter()
                .map(|(_, label)| label.clone().into())
                .collect(),
        ));
        state.set_sort_current(self.sort.get() as i32);
        state.set_status(status.clone().into());
        state.set_status_rows(kept(
            state.get_status_rows(),
            view::status_rows(&jobs, &status, &ctx)
                .into_iter()
                .map(|row| crate::StatusFilterRow {
                    value: row.value.into(),
                    label: row.label.into(),
                    count: row.count as i32,
                })
                .collect(),
        ));

        let menu = menu_of(&jobs, &ctx);
        state.set_menu_open_label(menu[0].label.clone().into());
        state.set_menu_rename_label(menu[1].label.clone().into());
        state.set_menu_rescan_label(menu[2].label.clone().into());
        state.set_menu_forget_label(menu[3].label.clone().into());

        self.publish_size();
        self.request_covers();
    }

    /// Refresh one group's card states from the jobs and return the rows the
    /// model draws, in the group's order.
    fn rows_for(
        &self,
        jobs: &[Job],
        ctx: &LibraryContext,
        scanning_elsewhere: bool,
        group_label: &str,
    ) -> Vec<LibraryCardRow> {
        let menu_ctx = ctx;
        let mut states = self.states.borrow_mut();
        let images = self.images.borrow();
        let tiles = self.tiles.borrow();
        let failed = self.failed.borrow();
        let mut rows = Vec::with_capacity(jobs.len());
        for job in jobs {
            let options = CardOptions {
                ctx: ctx.clone(),
                scanning_elsewhere,
            };
            let card = view::card_view(job, &options);
            let menu = view::album_menu(job, menu_ctx);
            let flag = |id: &str| -> bool {
                menu.iter()
                    .find(|item| item.id == id)
                    .map_or(false, |item| item.disabled)
            };
            let entry = states.entry(job.id).or_insert_with(|| CardState {
                row: LibraryCardRow::default(),
                needs_placeholder: card.placeholder,
                failed: false,
                action: card.primary.action.clone(),
            });
            entry.needs_placeholder = card.placeholder;
            entry.action = card.primary.action.clone();
            entry.row.id = job.id as i32;
            entry.row.label = job.label.clone().into();
            entry.row.root_path = job.root.clone().into();
            entry.row.chip = card.chip.text.clone().into();
            entry.row.chip_tone = card.chip.tone.clone().into();
            entry.row.show_chip = card.chip.text != group_label;
            entry.row.meta = card.meta.clone().into();
            entry.row.badge = card.badge.clone().unwrap_or_default().into();
            entry.row.primary = card.primary.label.clone().into();
            entry.row.hint = card.primary.hint.clone().into();
            entry.row.has_bar = card.bar;
            entry.row.percent = card.percent as i32;
            entry.row.open_disabled = flag("open");
            entry.row.open_label = menu[0].label.clone().into();
            entry.row.rescan_disabled = flag("rescan");
            let (tint_a, tint_b) = cover_tint(job.id);
            entry.row.tint_a = tint_a;
            entry.row.tint_b = tint_b;
            entry.row.cover = images.get(&job.id).cloned().unwrap_or_default();
            (entry.row.tile_2, entry.row.tile_3) =
                tiles.get(&job.id).map(mosaic_tiles).unwrap_or_default();
            entry.row.placeholder = entry.needs_placeholder
                || entry.failed
                || failed.contains(&job.id)
                || !images.contains_key(&job.id);
            entry.row.cover_loading = !entry.needs_placeholder
                && !entry.failed
                && !failed.contains(&job.id)
                && !images.contains_key(&job.id)
                && !self.bare.borrow().contains(&job.id)
                && (self.held.borrow().contains_key(&job.id)
                    || self.resolving.borrow().contains(&job.id));
            rows.push(entry.row.clone());
        }
        rows
    }

    /// Ask for the covers of the albums the page is showing, unless the
    /// picture, a failure or a waiting request already owns the id.
    fn request_covers(&self) {
        let Some(engine) = self.engine.borrow().clone() else {
            return;
        };
        let jobs: Vec<i64> = {
            let positions = self.positions.borrow();
            positions.keys().copied().collect()
        };
        let px = (self.card_width().max(1) as u32 * 2).clamp(320, 720);
        let full = px > 480;
        let asking: Vec<i64> = jobs
            .into_iter()
            .filter(|id| {
                !(self.images.borrow().contains_key(id)
                    || self.failed.borrow().contains(id)
                    || self.held.borrow().contains_key(id)
                    || self.resolving.borrow().contains(id))
            })
            .collect();
        if asking.is_empty() {
            return;
        }
        // `cover_path` is an engine command (a catalogue read, sometimes a
        // file decision): it never runs on the window's thread. The ticket is
        // held now so a sweep does not ask twice while the worker looks.
        let now = Instant::now();
        for id in &asking {
            self.resolving.borrow_mut().insert(*id);
            self.held.borrow_mut().insert(*id, (Pending::new(), now));
            self.set_cover_loading(*id, true);
        }
        let thumbs = self.thumbs.clone();
        let sender = self.commands.clone();
        let spawned = std::thread::Builder::new()
            .name("conrod-library-covers".into())
            .spawn(move || {
                for id in asking {
                    // A lookup that panics is a lookup that found nothing: the
                    // answer still goes back, or the id would stay in
                    // `resolving` and its card would spin for good.
                    let paths = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let mut paths = engine.cover_paths(id, full);
                        if paths.is_empty() && full {
                            paths = engine.cover_paths(id, false);
                        }
                        paths
                    }))
                    .unwrap_or_else(|_| {
                        eprintln!("Conrod library: the cover lookup for album {id} panicked");
                        Vec::new()
                    });
                    let found = !paths.is_empty();
                    let mut paths = paths.into_iter();
                    if let Some(path) = paths.next() {
                        thumbs.request(id, path, px, VISIBLE, 0);
                    }
                    for (slot, path) in paths.take(2).enumerate() {
                        thumbs.request(tile_key(id, slot), path, (px / 2).max(160), VISIBLE, 0);
                    }
                    let _ = sender.send(CommandReply::Cover { id, found });
                }
            });
        if spawned.is_err() {
            let asked: Vec<i64> = self.resolving.borrow_mut().drain().collect();
            for id in asked {
                self.held.borrow_mut().remove(&id);
                self.set_cover_loading(id, false);
            }
        }
    }

    /// Set a card's `cover-loading` (its spinner over the empty cover). Only
    /// a card that could have a picture and has not failed ever carries it, so
    /// an album with no cover to find never shows a spinner that cannot end.
    fn set_cover_loading(&self, id: i64, on: bool) {
        {
            let mut states = self.states.borrow_mut();
            let Some(state) = states.get_mut(&id) else {
                return;
            };
            let on = on
                && !state.needs_placeholder
                && !state.failed
                && !self.failed.borrow().contains(&id)
                && !self.bare.borrow().contains(&id)
                && !self.images.borrow().contains_key(&id);
            if state.row.cover_loading == on {
                return;
            }
            state.row.cover_loading = on;
        }
        self.refresh_row(id);
    }

    /// Hand the wall's key scope the keys once, at start-up. The shell
    /// gives the window's keys to its root scope after this page is first
    /// published (`main.rs`'s `take_hotkeys`), which would leave the
    /// arrows dead on the library; the page's own scopes ask for them
    /// back on the first tick the library is up with albums, not typing
    /// and no sheet over it. One shot only: afterwards clicks and Tab
    /// move focus as they always did.
    fn grab_keys_once(&self) {
        if self.grabbed.get() {
            return;
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if app.global::<crate::AppState>().get_page().as_str() != "library" {
            return;
        }
        let state = app.global::<LibraryState>();
        if !state.get_has_albums()
            || state.get_focused_id() != -1
            || state.get_menu_for() != -1
            || Self::keys_busy(&app)
        {
            return;
        }
        state.set_keys_grab(state.get_keys_grab() + 1);
        self.grabbed.set(true);
    }

    /// Take what the decoders have left, and retry the files not written yet.
    fn drain(&self) {
        self.grab_keys_once();
        self.sync_board();
        while let Ok(event) = self.events.try_recv() {
            self.deliver(event);
        }
        while let Ok(reply) = self.replies.try_recv() {
            self.answer(reply);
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
            if self.states.borrow().contains_key(&id) {
                self.request_covers();
            }
        }
        // A ticket no event will answer: the service dropped the ask because
        // the same file was already being decoded. Let it go and ask again.
        let stuck: Vec<i64> = self
            .held
            .borrow()
            .iter()
            .filter(|(_, (_, at))| now.duration_since(*at) > Duration::from_secs(3))
            .map(|(id, _)| *id)
            .collect();
        for id in &stuck {
            self.held.borrow_mut().remove(id);
            // A lookup still out on its worker is still a wait.
            if !self.resolving.borrow().contains(id) {
                self.set_cover_loading(*id, false);
            }
        }
        if !stuck.is_empty() {
            self.request_covers();
        }
    }

    fn deliver(&self, event: ThumbEvent) {
        if let Some((id, slot)) = tile_slot(match &event {
            ThumbEvent::Ready { id, .. } | ThumbEvent::Failed { id, .. } => *id,
        }) {
            // A tile that fails is a tile the mosaic does without: no retry,
            // no spinner, nothing for the album's cover bookkeeping.
            if let ThumbEvent::Ready { picture, .. } = event {
                self.tiles.borrow_mut().entry(id).or_default()[slot] = Some(picture.to_image());
                if let Some(state) = self.states.borrow_mut().get_mut(&id) {
                    (state.row.tile_2, state.row.tile_3) = self
                        .tiles
                        .borrow()
                        .get(&id)
                        .map(mosaic_tiles)
                        .unwrap_or_default();
                }
                self.refresh_row(id);
            }
            return;
        }
        match event {
            ThumbEvent::Ready {
                id,
                picture,
                pending,
                ..
            } => {
                drop(pending);
                self.held.borrow_mut().remove(&id);
                self.tries.borrow_mut().remove(&id);
                let image = picture.to_image();
                self.images.borrow_mut().insert(id, image.clone());
                if let Some(state) = self.states.borrow_mut().get_mut(&id) {
                    state.row.cover = image;
                    state.row.placeholder =
                        state.needs_placeholder || self.failed.borrow().contains(&id);
                    state.row.cover_loading = false;
                }
                self.refresh_row(id);
            }
            ThumbEvent::Failed {
                id, pending, error, ..
            } => {
                drop(pending);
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
                    self.held.borrow_mut().remove(&id);
                    self.set_cover_loading(id, false);
                    return;
                }
                self.held.borrow_mut().remove(&id);
                self.failed.borrow_mut().insert(id);
                if let Some(state) = self.states.borrow_mut().get_mut(&id) {
                    state.failed = true;
                    state.row.placeholder = true;
                    state.row.cover_loading = false;
                }
                self.refresh_row(id);
                eprintln!("Conrod library: album {id}: {error}");
            }
        }
    }

    /// One card's row changed: only that row is set, so the wall does not
    /// rebuild under a menu.
    fn refresh_row(&self, id: i64) {
        let Some((attention, at)) = self.positions.borrow().get(&id).copied() else {
            return;
        };
        let row = {
            let states = self.states.borrow();
            let Some(state) = states.get(&id) else {
                return;
            };
            state.row.clone()
        };
        let model = if attention {
            self.attention.borrow().clone()
        } else {
            self.ready.borrow().clone()
        };
        if at < model.row_count() {
            model.set_row_data(at, row);
        }
    }

    /// A note at the window's foot: the shell's toast host owns them (L36a).
    fn toast(&self, text: String, bad: bool) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        crate::toast(&app, &text, bad);
    }

    fn record(&self, action: impl Into<String>) {
        if let Some(app) = self.app.upgrade() {
            app.global::<LibraryState>()
                .set_last_action(action.into().into());
        }
    }

    fn find(&self, id: i64) -> Option<Job> {
        self.jobs.borrow().iter().find(|job| job.id == id).cloned()
    }

    fn ask_forget(self: &Rc<Self>, id: i64) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let Some(job) = self.find(id) else {
            return;
        };
        let mut text = i18n::t(
            "{album}: its results and saved crops go. Your photos and any XMP already written are not touched.",
            Some(&[("album", job.label.clone())]),
            None,
        );
        let ctx = self.jobs_context();
        if ctx.active_job == Some(job.id) {
            text.push_str("\n\n");
            text.push_str(&i18n::t(
                "This album is being scanned. Stop the scan first, then forget it.",
                None,
                None,
            ));
        } else if ctx.queue.contains(&job.id) {
            text.push_str("\n\n");
            text.push_str(&i18n::t(
                "This album is waiting to scan. Forgetting it also takes it out of the queue.",
                None,
                None,
            ));
        }
        self.confirm_job.set(job.id);
        // React asks with its `Confirm` dialog; the shell's confirm sheet
        // draws the same words over the whole window (L36a).
        let ctl = self.clone();
        crate::dialogs::confirm(
            &app,
            &i18n::t("Forget this album?", None, None),
            &text,
            &i18n::t("Forget album", None, None),
            true,
            move |go| {
                if go {
                    ctl.forget();
                } else {
                    ctl.confirm_job.set(-1);
                }
            },
        );
    }

    fn ask_rename(self: &Rc<Self>, id: i64) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let Some(job) = self.find(id) else {
            return;
        };
        self.prompt_job.set(job.id);
        app.global::<LibraryState>().set_menu_for(-1);
        let ctl = self.clone();
        crate::dialogs::prompt(
            &app,
            &i18n::t("Rename album", None, None),
            &i18n::t("Album name", None, None),
            &job.label,
            &i18n::t("Rename", None, None),
            move |accepted, words| {
                if accepted {
                    ctl.rename(id, words.trim().to_string());
                } else {
                    ctl.prompt_job.set(-1);
                }
            },
        );
    }

    fn cancel_prompt(&self) {
        self.prompt_job.set(-1);
    }

    fn cancel_confirm(&self) {
        self.confirm_job.set(-1);
    }

    fn set_label(&self, id: i64, label: &str) {
        if let Some(job) = self.jobs.borrow_mut().iter_mut().find(|job| job.id == id) {
            job.label = label.to_string();
        }
        crate::job_board::patch_label(id, label);
    }

    fn forget_locally(&self, id: i64) {
        self.jobs.borrow_mut().retain(|job| job.id != id);
        crate::job_board::remove(id);
        self.states.borrow_mut().remove(&id);
        self.images.borrow_mut().remove(&id);
        self.tiles.borrow_mut().remove(&id);
        self.failed.borrow_mut().remove(&id);
    }

    /// One engine command on its own thread; its answer lands on the timer.
    fn call(
        &self,
        action: &str,
        args: Value,
        reply: impl FnOnce(anyhow::Result<()>) -> CommandReply + Send + 'static,
    ) -> bool {
        let Some(engine) = self.engine.borrow().clone() else {
            return false;
        };
        let sender = self.commands.clone();
        let action = action.to_string();
        std::thread::Builder::new()
            .name(format!("conrod-library-{action}"))
            .spawn(move || {
                let result = engine.call(&action, args).map(|_| ());
                let _ = sender.send(reply(result));
            })
            .ok();
        true
    }

    fn answer(&self, reply: CommandReply) {
        match reply {
            CommandReply::Cover { id, found } => {
                self.resolving.borrow_mut().remove(&id);
                if found {
                    self.bare.borrow_mut().remove(&id);
                } else {
                    // Nothing to ask the thumbnail service for yet (a scan
                    // may still be writing the album's first picture): look
                    // again in a while, not on every sweep.
                    self.held.borrow_mut().remove(&id);
                    self.retry_at
                        .borrow_mut()
                        .insert(id, Instant::now() + COVER_RETRY);
                    self.set_cover_loading(id, false);
                    self.bare.borrow_mut().insert(id);
                }
            }
            CommandReply::Rename { id, label, result } => match result {
                Ok(()) => {
                    self.set_label(id, &label);
                    self.publish();
                    self.toast(i18n::t("Album renamed.", None, None), false);
                }
                Err(error) => self.toast(format!("{error}"), true),
            },
            CommandReply::Rescan { id, result } => match result {
                Ok(()) => {
                    if let Some(app) = self.app.upgrade() {
                        crate::job_board::rescan_started(&app, id);
                    }
                }
                Err(error) => self.toast(format!("{error}"), true),
            },
            CommandReply::Unqueue { album, result } => match result {
                Ok(()) => self.toast(
                    i18n::t(
                        "{album} is out of the queue. Start it from its card when you’re ready.",
                        Some(&[("album", album)]),
                        None,
                    ),
                    false,
                ),
                Err(error) => self.toast(format!("{error}"), true),
            },
            CommandReply::Forget { id, result } => match result {
                Ok(()) => {
                    self.forget_locally(id);
                    self.publish();
                    self.toast(
                        i18n::t("Album forgotten. Your photos are not touched.", None, None),
                        false,
                    );
                }
                Err(error) => self.toast(format!("{error}"), true),
            },
        }
    }

    fn rename(self: &Rc<Self>, id: i64, label: String) {
        let Some(job) = self.find(id) else {
            return;
        };
        if label.is_empty() || label == job.label {
            self.cancel_prompt();
            return;
        }
        self.cancel_prompt();
        let worker_label = label.clone();
        let called = self.call(
            "rename_job",
            json!({ "jobId": id, "label": label }),
            move |result| CommandReply::Rename {
                id,
                label: worker_label,
                result,
            },
        );
        if !called {
            self.set_label(id, &label);
            self.publish();
            self.toast(i18n::t("Album renamed.", None, None), false);
        }
    }

    fn rescan(self: &Rc<Self>, id: i64) {
        let called = self.call("rescan", json!({ "jobId": id }), move |result| {
            CommandReply::Rescan { id, result }
        });
        if !called {
            self.record(format!("rescan:{id}"));
        }
    }

    fn unqueue(self: &Rc<Self>, id: i64) {
        let Some(job) = self.find(id) else {
            return;
        };
        let album = job.label.clone();
        let worker_album = album.clone();
        let called = self.call("unqueue", json!({ "jobId": id }), move |result| {
            CommandReply::Unqueue {
                album: worker_album,
                result,
            }
        });
        if called {
            return;
        }
        self.toast(
            i18n::t(
                "{album} is out of the queue. Start it from its card when you’re ready.",
                Some(&[("album", album)]),
                None,
            ),
            false,
        );
    }

    fn forget(self: &Rc<Self>) {
        let id = self.confirm_job.get();
        self.cancel_confirm();
        if id < 0 {
            return;
        }
        let called = self.call("delete_job", json!({ "jobId": id }), move |result| {
            CommandReply::Forget { id, result }
        });
        if !called {
            self.forget_locally(id);
            self.publish();
            self.toast(
                i18n::t("Album forgotten. Your photos are not touched.", None, None),
                false,
            );
        }
    }

    /// The snapshot's named state: the empty library, a card's menu, the
    /// Forget confirm or the rename prompt.
    fn apply_overlay(self: &Rc<Self>, name: Option<&str>) {
        let Some(name) = name else {
            return;
        };
        let first = self.first_attention();
        match name {
            "confirm" | "forget" => {
                if let Some(id) = first {
                    self.ask_forget(id);
                }
            }
            "rename" | "prompt" => {
                if let Some(id) = first {
                    self.ask_rename(id);
                }
            }
            "menu" => {
                if let Some(id) = first {
                    if let Some(app) = self.app.upgrade() {
                        app.global::<LibraryState>().set_menu_for(id as i32);
                    }
                }
            }
            _ => {}
        }
    }

    fn first_attention(&self) -> Option<i64> {
        let jobs = self.jobs.borrow().clone();
        let ctx = self.jobs_context();
        let visible = view::visible_jobs(&jobs, "", "all", &ctx);
        let groups = view::group_albums(&visible, &ctx, "newest");
        groups
            .attention
            .first()
            .or_else(|| groups.ready.first())
            .map(|job| job.id)
    }

    /// Fill the page before the engine attaches: the browser mock's four
    /// albums in a demo (`--mock` or an explicit demo state), none for
    /// `--state empty`, and the real empty library on a live run — its
    /// albums arrive with `attach`, never as fixtures.
    fn seed(&self, state: Option<&str>, sheet: Option<&str>, demo: bool) {
        let overlay = sheet.or(state);
        self.overlay.replace(overlay.map(str::to_owned));
        if state == Some("empty") {
            self.empty.set(true);
            self.jobs.replace(Vec::new());
        } else if demo {
            self.jobs.replace(fixture_jobs());
        } else {
            self.jobs.replace(Vec::new());
        }
    }

    fn wire(ctl: &Rc<LibraryCtl>) {
        if let Some(app) = ctl.app.upgrade() {
            let state = app.global::<LibraryState>();
            {
                let ctl = ctl.clone();
                state.on_resized(move |width, height| ctl.resized(width as f64, height as f64));
            }
            {
                let ctl = ctl.clone();
                state.on_search_edited(move |words| {
                    ctl.search.replace(words.to_string());
                    ctl.publish();
                    // The cursor waits on the first album found: Enter goes
                    // to it, and Enter again opens it.
                    if words.is_empty() {
                        ctl.show_focused();
                    } else {
                        ctl.card_jump(false);
                    }
                });
            }
            {
                let ctl = ctl.clone();
                state.on_sort_picked(move |index| {
                    let options = view::sort_options();
                    let at = (index.max(0) as usize).min(options.len().saturating_sub(1));
                    ctl.sort.set(at);
                    ctl.publish();
                });
            }
            {
                let ctl = ctl.clone();
                state.on_cell_changed(move |value| {
                    let at = (value.round() as i64).clamp(0, view::CELL_STEPS.len() as i64 - 1);
                    let cell = view::CELL_STEPS[at as usize];
                    if cell == ctl.cell.get() {
                        return;
                    }
                    ctl.cell.set(cell);
                    ctl.publish_size();
                    ctl.request_covers();
                    // Kept, so the library opens at the size it was left at.
                    if let Some(prefs) = ctl.prefs.borrow().as_ref() {
                        let mut prefs = prefs.borrow_mut();
                        prefs.set_cell("albums", cell as f64);
                        if let Err(error) = prefs.flush() {
                            eprintln!("Conrod: saving the album card size: {error}");
                        }
                    }
                });
            }
            {
                let ctl = ctl.clone();
                state.on_clear_filters(move || {
                    ctl.search.replace(String::new());
                    ctl.status.replace("all".into());
                    ctl.sort.set(0);
                    ctl.publish();
                });
            }
            {
                let ctl = ctl.clone();
                state.on_status_filter(move |status| {
                    ctl.status.replace(status.to_string());
                    ctl.publish();
                });
            }
            {
                // A card click is React's `onOpen` (`Library.tsx:106`): the
                // shell's `openJob` picks Review or Scan for the album (L36a).
                // The cursor stays on it, for the way back.
                let ctl = ctl.clone();
                state.on_card_opened(move |id| {
                    ctl.record(format!("open:{id}"));
                    ctl.focus_card(id as i64);
                    if let Some(app) = ctl.app.upgrade() {
                        app.global::<crate::Shell>().invoke_open_job(id);
                    }
                });
            }
            {
                let ctl = ctl.clone();
                state.on_card_nav(move |dx, dy| ctl.card_nav(dx, dy));
            }
            {
                let ctl = ctl.clone();
                state.on_card_jump(move |end| ctl.card_jump(end));
            }
            {
                let ctl = ctl.clone();
                state.on_card_page(move |dir| ctl.card_page(dir));
            }
            {
                let ctl = ctl.clone();
                state.on_primary_picked(move |id| {
                    let id = id as i64;
                    let action = ctl
                        .states
                        .borrow()
                        .get(&id)
                        .map(|state| state.action.clone())
                        .unwrap_or_default();
                    match action.as_str() {
                        "unqueue" => ctl.unqueue(id),
                        // The engine knows how far the album came, and goes on
                        // from there.
                        "resume" | "identify" => {
                            ctl.record(format!("{action}:{id}"));
                            if let Some(app) = ctl.app.upgrade() {
                                super::scan::start(&app, id);
                            }
                        }
                        "open" => {
                            ctl.record(format!("open:{id}"));
                            if let Some(app) = ctl.app.upgrade() {
                                app.global::<crate::Shell>().invoke_open_job(id as i32);
                            }
                        }
                        other => ctl.record(format!("{other}:{id}")),
                    }
                });
            }
            {
                let ctl = ctl.clone();
                state.on_menu_picked(move |id, item| {
                    let id = id as i64;
                    match item.as_str() {
                        "open" => {
                            ctl.record(format!("open:{id}"));
                            if let Some(app) = ctl.app.upgrade() {
                                app.global::<crate::Shell>().invoke_open_job(id as i32);
                            }
                        }
                        "greycard" => {
                            if let Some(app) = ctl.app.upgrade() {
                                super::programs::open_album(&app, id);
                            }
                        }
                        "rename" => ctl.ask_rename(id),
                        "rescan" => ctl.rescan(id),
                        "forget" => ctl.ask_forget(id),
                        _ => {}
                    }
                });
            }
            {
                let ctl = ctl.clone();
                state.on_statistics(move || {
                    ctl.record("statistics");
                    if let Some(app) = ctl.app.upgrade() {
                        crate::open_sheet(&app, "global-stats");
                    }
                });
            }
            {
                let ctl = ctl.clone();
                state.on_import_photos(move || {
                    ctl.record("import");
                    if let Some(app) = ctl.app.upgrade() {
                        crate::open_sheet(&app, "import");
                    }
                });
            }
            {
                let ctl = ctl.clone();
                state.on_setup(move || {
                    ctl.record("setup");
                    if let Some(app) = ctl.app.upgrade() {
                        crate::open_sheet(&app, "wizard");
                    }
                });
            }
            let weak = Rc::downgrade(ctl);
            ctl.timer.start(slint::TimerMode::Repeated, TICK, move || {
                if let Some(ctl) = weak.upgrade() {
                    if let Some(app) = ctl.app.upgrade() {
                        let on_library =
                            app.global::<crate::AppState>().get_page().as_str() == "library";
                        if !on_library && ctl.events.is_empty() && ctl.replies.is_empty() {
                            return;
                        }
                    }
                    ctl.drain();
                }
            });
        }
    }
}

/// Fill the page and return its controller (the tests hold it too).
/// `demo` is the caller's `--mock` (or an explicit library demo state):
/// only then does the page seed the mock albums. A live install starts
/// with the real empty library and `attach` fills it — fixture albums are
/// never actionable on a live page, before the engine lands or if the
/// attach fails.
/// Keep the size slider in `prefs`, and open at the size stored there.
pub fn attach_prefs(ctl: &Rc<LibraryCtl>, prefs: Rc<RefCell<crate::prefs::Prefs>>) {
    let stored = prefs.borrow().cell("albums");
    let at = view::cell_index(stored.round() as i64);
    *ctl.prefs.borrow_mut() = Some(prefs);
    let cell = view::CELL_STEPS[at];
    if cell != ctl.cell.get() {
        ctl.cell.set(cell);
        ctl.publish_size();
        ctl.request_covers();
    }
}

pub fn install(app: &App, state: Option<&str>, sheet: Option<&str>, demo: bool) -> Rc<LibraryCtl> {
    let ctl = LibraryCtl::new(app);
    LibraryCtl::wire(&ctl);
    ctl.seed(state, sheet, demo);
    let size = app.window().size().to_logical(app.window().scale_factor());
    // The page is the stage below the 40 px title strip, as `changed
    // height` will report it once layout settles.
    ctl.resized(size.width as f64, (size.height - 40.0).max(0.0) as f64);
    ctl.publish();
    ctl.apply_overlay(ctl.overlay.borrow().as_deref());
    ctl
}

/// Attach the running engine: the real album list, the cover files and the
/// menu's commands. `--state empty` keeps the page empty. `adopt` is
/// adoption's shared `bootstrap` reply, whose `jobs` and `status` are the
/// reads this page used to make itself; without one, it asks the engine.
pub fn attach(ctl: &Rc<LibraryCtl>, engine: Arc<dyn EngineApi>, adopt: Option<&Adoption>) {
    if !ctl.empty.get() {
        let jobs = match adopt.and_then(|adopt| adopt.bootstrap.get("jobs")) {
            Some(jobs) => Some(jobs.clone()),
            None => engine.call("jobs", json!({})).ok(),
        };
        if let Some(Value::Array(items)) = jobs {
            if let Ok(jobs) = serde_json::from_value::<Vec<Job>>(Value::Array(items)) {
                ctl.jobs.replace(jobs);
            }
        }
    }
    // The engine's active slot and queue, as React reads them from `status`
    // (`App.tsx`'s `activeJob`/`queue`): a stopped album then offers "Resume
    // scan" unless a scan is truly running elsewhere.
    let status = match adopt.and_then(|adopt| adopt.bootstrap.get("status")) {
        Some(status) => Some(status.clone()),
        None => engine.call("status", json!({})).ok(),
    };
    if let Some(status) = status {
        let mut ctx = ctl.ctx.borrow_mut();
        if let Some(active) = status.get("activeJob").and_then(Value::as_i64) {
            ctx.active_job = Some(active);
        }
        if let Some(queue) = status.get("queue").and_then(Value::as_array) {
            ctx.queue = queue.iter().filter_map(Value::as_i64).collect::<Vec<i64>>();
        }
    }
    ctl.engine.replace(Some(engine));
    ctl.publish();
    ctl.apply_overlay(ctl.overlay.borrow().as_deref());
}

fn photo_count(n: i64) -> String {
    i18n::tn(
        "1 photo",
        "{n} photos",
        n as f64,
        Some(&[("n", i18n::fmt_number(n as f64))]),
        None,
    )
}

/// The browser mock's four albums, as `bridge/mock.rs` seeds them: the
/// demo wall (`--mock` or an explicit demo state) only. A live install
/// starts empty and `attach` fills it from the engine.
fn fixture_jobs() -> Vec<Job> {
    let job = |id: i64, label: &str, status: &str, total: i64, done: i64, created_at: f64| Job {
        id,
        label: label.into(),
        root: format!("D:\\Photos\\2026\\{label}"),
        status: status.into(),
        total,
        done,
        created_at,
        ..Job::default()
    };
    vec![
        job(
            1,
            crate::bridge::mock::FIXTURE_ALBUM_CHALLENGE,
            "done",
            1284,
            1284,
            1_789_000_000.0,
        ),
        job(
            2,
            crate::bridge::mock::FIXTURE_ALBUM_ISLAND,
            "done",
            612,
            612,
            1_786_000_000.0,
        ),
        job(
            3,
            crate::bridge::mock::FIXTURE_ALBUM_HILLCLIMB,
            "scanning",
            120,
            62,
            1_789_900_000.0,
        ),
        job(
            4,
            crate::bridge::mock::FIXTURE_ALBUM_SUMMER,
            "stopped",
            340,
            118,
            1_783_000_000.0,
        ),
    ]
}

/// The four rows every card's overflow carries, for the labels. The state
/// behind them is `conrod_view::library::album_menu`, asked per card.
fn menu_of(jobs: &[Job], ctx: &LibraryContext) -> Vec<AlbumMenuItem> {
    let owned;
    let job = match jobs.first() {
        Some(job) => job,
        None => {
            owned = Job {
                status: "done".into(),
                total: 1,
                ..Job::default()
            };
            &owned
        }
    };
    view::album_menu(job, ctx)
}

/// The cover tint `format::cover_tint` names, in RGB: two HSL stops, 135°.
/// The thumbnail service's id for an album's extra mosaic tile: negative, so
/// it never meets an album's own cover id.
fn tile_key(id: i64, slot: usize) -> i64 {
    -(id * 2 + slot as i64) - 1
}

fn tile_slot(key: i64) -> Option<(i64, usize)> {
    (key < 0).then(|| {
        let n = -key - 1;
        (n / 2, (n % 2) as usize)
    })
}

/// The tiles that loaded, packed to the front, so a failed second car leaves
/// the third to take its place.
fn mosaic_tiles(tiles: &[Option<slint::Image>; 2]) -> (slint::Image, slint::Image) {
    let mut loaded = tiles.iter().flatten().cloned();
    (
        loaded.next().unwrap_or_default(),
        loaded.next().unwrap_or_default(),
    )
}

fn cover_tint(id: i64) -> (slint::Color, slint::Color) {
    let first = (id * 47).rem_euclid(360);
    let second = (id * 47 + 40).rem_euclid(360);
    (
        hsl(first as f64, 0.32, 0.15),
        hsl(second as f64, 0.38, 0.21),
    )
}

fn hsl(hue: f64, saturation: f64, lightness: f64) -> slint::Color {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let at = (hue / 60.0).rem_euclid(6.0);
    let x = chroma * (1.0 - (at % 2.0 - 1.0).abs());
    let (r, g, b) = match at as i32 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    let m = lightness - chroma / 2.0;
    let byte = |value: f64| ((value + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    slint::Color::from_rgb_u8(byte(r), byte(g), byte(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize, SharedString};

    fn page(state: Option<&str>) -> App {
        let app = window();
        // The rename prompt and forget confirm are the shell's sheets (L36a):
        // their answers are wired like the real window's.
        crate::dialogs::install(&app);
        app.global::<crate::AppState>().set_page("library".into());
        install(&app, state, None, true);
        settle(&app);
        app
    }

    fn settle(app: &App) {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(4.0, 44.0),
        });
    }

    fn at(app: &App, label: &str) -> Option<(LogicalPosition, LogicalSize)> {
        settle(app);
        let found =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label).next()?;
        Some((found.absolute_position(), found.size()))
    }

    fn count(app: &App, label: &str) -> usize {
        settle(app);
        i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label).count()
    }

    fn click(app: &App, x: f32, y: f32) {
        click_with(app, x, y, PointerEventButton::Left);
    }

    fn click_with(app: &App, x: f32, y: f32, button: PointerEventButton) {
        let position = LogicalPosition::new(x, y);
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed { position, button },
            WindowEvent::PointerReleased { position, button },
        ] {
            app.window().dispatch_event(event);
        }
    }

    fn click_label(app: &App, label: &str) {
        let (at, size) = at(app, label).unwrap_or_else(|| panic!("no control named {label}"));
        click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        settle(app);
    }

    fn press(app: &App, key: Key) {
        let text: SharedString = key.into();
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }

    /// One wheel notch at `position`; the testing backend's scroll carries
    /// the cancelled phase, so the Flickable applies it at once.
    fn wheel(app: &App, position: LogicalPosition, delta_y: f32) {
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        app.window().dispatch_event(WindowEvent::PointerScrolled {
            position,
            delta_x: 0.0,
            delta_y,
        });
        settle(app);
    }

    fn type_text(app: &App, words: &str) {
        for ch in words.chars() {
            let text: SharedString = ch.to_string().into();
            app.window()
                .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            app.window()
                .dispatch_event(WindowEvent::KeyReleased { text });
        }
        settle(app);
    }

    #[test]
    fn the_library_wall_names_the_albums_the_groups_and_every_control() {
        let app = page(None);
        for label in [
            "Challenge Bathurst",
            "Island Classic",
            crate::bridge::mock::FIXTURE_ALBUM_HILLCLIMB,
            crate::bridge::mock::FIXTURE_ALBUM_SUMMER,
            "Needs attention · 2",
            "Ready to review · 2",
            "Search albums",
            "Sort albums",
            "Thumbnail size",
            "Statistics",
            "Import photos",
        ] {
            assert!(count(&app, label) > 0, "no control named {label}");
        }
        assert_eq!(count(&app, "Album options"), 4, "one overflow per album");
        assert!(
            count(&app, "View progress") > 0,
            "the scanning card's action"
        );
        // No scan is running (the engine's active slot is empty), so the
        // stopped album offers to resume, as React's baseline does.
        assert!(count(&app, "Resume scan") > 0, "the stopped card's action");
        assert_eq!(
            count(&app, "Add to queue"),
            0,
            "nothing is queued behind a scan"
        );
        assert_eq!(
            count(&app, "Starts when the current scan finishes."),
            0,
            "no queue hint without a running scan"
        );
    }

    #[test]
    fn every_interactive_control_on_the_page_has_a_name() {
        use i_slint_backend_testing::{AccessibleRole, ElementRoot};
        use std::ops::ControlFlow;

        let interactive = [
            AccessibleRole::Button,
            AccessibleRole::Checkbox,
            AccessibleRole::Combobox,
            AccessibleRole::RadioButton,
            AccessibleRole::Slider,
            AccessibleRole::Spinbox,
            AccessibleRole::Switch,
            AccessibleRole::Tab,
            AccessibleRole::TextInput,
        ];
        for state in [None, Some("empty"), Some("confirm")] {
            let app = page(state);
            let mut counted = 0;
            let mut unnamed = Vec::new();
            app.root_element().visit_descendants(|element| {
                let Some(role) = element.accessible_role() else {
                    return ControlFlow::<()>::Continue(());
                };
                if !interactive.contains(&role) {
                    return ControlFlow::Continue(());
                }
                counted += 1;
                let named = element
                    .accessible_label()
                    .is_some_and(|words| !words.trim().is_empty());
                if !named {
                    unnamed.push(role);
                }
                ControlFlow::Continue(())
            });
            assert!(counted >= 8, "only {counted} controls in state {state:?}");
            assert!(unnamed.is_empty(), "controls with no name: {unnamed:?}");
        }
    }

    #[test]
    fn a_card_opens_and_its_primary_runs_the_engine_action_for_its_state() {
        let app = page(None);
        click_label(&app, "Island Classic");
        assert_eq!(
            app.global::<LibraryState>().get_last_action(),
            SharedString::from("open:2")
        );
        click_label(&app, "View progress");
        assert_eq!(
            app.global::<LibraryState>().get_last_action(),
            SharedString::from("open:3")
        );
    }

    /// The library at a chosen window size (no shell panes, so the stage
    /// is the whole window): the geometry tests' stand-in for `--size`.
    fn page_sized(width: f32, height: f32) -> App {
        let app = window();
        app.window().set_size(LogicalSize::new(width, height));
        crate::dialogs::install(&app);
        app.global::<crate::AppState>().set_page("library".into());
        install(&app, None, None, true);
        settle(&app);
        app
    }

    #[test]
    fn arrows_walk_the_wall_and_enter_opens_the_focused_album() {
        let app = page(None);
        let state = app.global::<LibraryState>();
        let attention: Vec<i32> = state.get_attention().iter().map(|row| row.id).collect();
        let ready: Vec<i32> = state.get_ready().iter().map(|row| row.id).collect();
        assert!(
            !attention.is_empty() && !ready.is_empty(),
            "both groups are on the wall"
        );
        assert_eq!(state.get_focused_id(), -1, "no card is the keyboard's yet");
        // The first arrow enters the wall at its first card: until now
        // "down down enter" from a cold page did nothing at all (R5).
        press(&app, Key::DownArrow);
        settle(&app);
        assert_eq!(
            state.get_focused_id(),
            attention[0],
            "down enters at the first card"
        );
        // Down again crosses into the next group at the same column (each
        // mock group is one row at this width), right and left then walk
        // the flattened wall, and up crosses back.
        press(&app, Key::DownArrow);
        settle(&app);
        assert_eq!(
            state.get_focused_id(),
            ready[0],
            "down crosses groups by column"
        );
        if ready.len() > 1 {
            press(&app, Key::RightArrow);
            settle(&app);
            assert_eq!(
                state.get_focused_id(),
                ready[1],
                "right steps along the wall"
            );
            press(&app, Key::LeftArrow);
            settle(&app);
            assert_eq!(state.get_focused_id(), ready[0], "left steps back");
        }
        press(&app, Key::UpArrow);
        settle(&app);
        assert_eq!(
            state.get_focused_id(),
            attention[0],
            "up crosses back by column"
        );
        press(&app, Key::Return);
        settle(&app);
        assert_eq!(
            state.get_last_action(),
            SharedString::from(format!("open:{}", attention[0])),
            "enter opens the focused album"
        );
    }

    #[test]
    fn home_end_and_the_page_keys_reach_the_ends_of_the_wall() {
        let app = page_sized(900.0, 620.0);
        let state = app.global::<LibraryState>();
        let first = state.get_attention().iter().next().expect("an album").id;
        let last = state.get_ready().iter().last().expect("an album").id;
        press(&app, Key::End);
        settle(&app);
        assert_eq!(state.get_focused_id(), last);
        assert!(state.get_scroll_y() < 0.0, "the last card is in view");
        press(&app, Key::Home);
        settle(&app);
        assert_eq!(state.get_focused_id(), first);
        assert_eq!(state.get_scroll_y(), 0.0, "with its group's heading");
        press(&app, Key::PageDown);
        press(&app, Key::PageDown);
        settle(&app);
        let ready: Vec<i32> = state.get_ready().iter().map(|row| row.id).collect();
        assert!(ready.contains(&state.get_focused_id()));
        press(&app, Key::PageUp);
        press(&app, Key::PageUp);
        settle(&app);
        assert_eq!(state.get_focused_id(), first);
    }

    #[test]
    fn a_search_waits_on_the_first_album_it_finds_and_enter_goes_to_it() {
        let app = page_sized(1440.0, 920.0);
        let weak = app.as_weak();
        app.global::<crate::ChromeKeys>()
            .on_give_back(move || weak.unwrap().invoke_take_hotkeys());
        let state = app.global::<LibraryState>();
        click_label(&app, "Search albums");
        for letter in "island".chars() {
            let text: SharedString = letter.into();
            app.window()
                .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            app.window()
                .dispatch_event(WindowEvent::KeyReleased { text });
        }
        settle(&app);
        assert_eq!(
            state.get_focused_id(),
            2,
            "the ring is on what Enter goes to"
        );
        press(&app, Key::Return);
        settle(&app);
        assert_eq!(
            state.get_last_action(),
            "",
            "the first Enter leaves the box"
        );
        press(&app, Key::Return);
        settle(&app);
        assert_eq!(state.get_last_action(), "open:2");
        assert_eq!(
            state.get_focused_id(),
            2,
            "the cursor is there on the way back"
        );
    }

    #[test]
    fn short_groups_keep_the_full_row_card_size_at_1440() {
        let app = page_sized(1440.0, 920.0);
        let state = app.global::<LibraryState>();
        // No sidebar in this harness: the stage is the window, so the
        // content is 1440 - 32. Four tracks fit at the default cell (280);
        // each two-album group uses two of them at the full row's card
        // width and leaves the rest of its row empty, so every card on the
        // page is one size and none turns into a billboard.
        assert_eq!(state.get_columns(), 4, "four tracks fit the stage");
        assert_eq!(
            state.get_attention_columns(),
            2,
            "the group holds two albums"
        );
        assert_eq!(state.get_ready_columns(), 2, "the group holds two albums");
        for card in [
            state.get_attention_card_width(),
            state.get_ready_card_width(),
        ] {
            assert_eq!(card, 340.0, "the full row's share: (1408 - 3 x 16) / 4");
        }
        // The drawn cards agree: the last card of the ready group ends
        // inside the window, not past its right edge.
        let keys: Vec<String> = state
            .get_ready()
            .iter()
            .map(|row| row.label.to_string())
            .collect();
        let (at, size) = at(&app, keys.last().expect("a ready card")).expect("the card is drawn");
        assert!(
            at.x + size.width <= 1440.5,
            "the last card ends past the right edge: x {} w {}",
            at.x,
            size.width
        );
    }

    #[test]
    fn the_wheel_over_the_size_slider_grows_where_a_native_flickable_moves_toward_the_top() {
        let app = page_sized(1440.0, 920.0);
        let (at, size) = at(&app, "Thumbnail size").expect("the slider");
        let over = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
        let state = app.global::<crate::LibraryState>();
        // The delta a native page would scroll up on is the "bigger" one; go
        // toward the room there is first.
        let bigger = if crate::testing::native_content_shift(120.0) > 0.0 {
            120.0
        } else {
            -120.0
        };
        let order = if state.get_cell_index() > 2 {
            [-bigger, bigger]
        } else {
            [bigger, -bigger]
        };
        for delta in order {
            let before = state.get_cell_index();
            wheel(&app, over, delta);
            assert!(
                state.get_cell_index() != before,
                "a wheel of {delta} moved the slider"
            );
            assert_eq!(
                state.get_cell_index() > before,
                delta == bigger,
                "the slider grows when the wheel moves a native page toward its top"
            );
        }
    }

    #[test]
    fn the_cover_size_icon_is_centred_on_the_slider() {
        use i_slint_backend_testing::ElementHandle;
        for (width, height) in [(1440.0, 920.0), (1024.0, 700.0), (900.0, 620.0)] {
            let app = page_sized(width, height);
            settle(&app);
            let (slider_at, slider_size) = at(&app, "Thumbnail size").expect("the slider");
            let slider_centre = slider_at.y + slider_size.height / 2.0;
            // The icon is the Icon just left of the slider, on its row.
            let icons: Vec<_> = ElementHandle::find_by_element_type_name(&app, "Icon")
                .filter(|icon| {
                    let (at, size) = (icon.absolute_position(), icon.size());
                    let gap = slider_at.x - (at.x + size.width);
                    (0.0..16.0).contains(&gap)
                        && at.y < slider_at.y + slider_size.height
                        && at.y + size.height > slider_at.y
                })
                .collect();
            assert_eq!(
                icons.len(),
                1,
                "one icon beside the slider at {width}x{height}"
            );
            let (at, size) = (icons[0].absolute_position(), icons[0].size());
            assert!(
                ((at.y + size.height / 2.0) - slider_centre).abs() <= 0.5,
                "the icon's centre {} is the slider's {slider_centre} at {width}x{height}",
                at.y + size.height / 2.0
            );
        }
    }

    #[test]
    fn at_900_the_slider_stays_and_no_card_clips_off_the_right() {
        let app = page_sized(900.0, 620.0);
        let state = app.global::<LibraryState>();
        // The cover-size control used to vanish under 1000 px (R5); the
        // bar wraps instead, so it is here and named at the minimum size.
        assert_eq!(
            count(&app, "Thumbnail size"),
            1,
            "the size slider is reachable"
        );
        assert_eq!(
            count(&app, "Search albums"),
            1,
            "the search field is reachable"
        );
        // Every drawn card sits inside the window: the columns come from
        // the stage width, so nothing runs past the right edge with no
        // scroll path to it.
        let labels: Vec<String> = state
            .get_attention()
            .iter()
            .chain(state.get_ready().iter())
            .map(|row| row.label.to_string())
            .collect();
        assert_eq!(labels.len(), 4, "the whole mock wall is drawn");
        for label in &labels {
            let (at, size) = at(&app, label).unwrap_or_else(|| panic!("no card named {label}"));
            assert!(at.x >= 0.0, "{label} starts off the left edge at {at:?}");
            assert!(
                at.x + size.width <= 900.5,
                "{label} ends past the right edge: x {} w {}",
                at.x,
                size.width
            );
        }
    }

    #[test]
    fn a_lone_filtered_album_is_anchored_left_and_hit_at_its_left_edge() {
        // The actual rendered wall, not the width arithmetic: searching
        // narrows the mock wall to one ready album ("Island Classic",
        // id 2), and the lone card must sit at the content's left edge
        // (the 16 px zone padding in this sidebar-less harness) under
        // its heading, leftover space on the right. A click just inside
        // that left edge, mid-cover, opens it. The old centred lone
        // placement started the card hundreds of pixels to the right at
        // both sizes (about x 195 at 900, x 465 at 1440), so this same
        // click landed on empty canvas and opened nothing.
        for (width, height) in [(900.0, 620.0), (1440.0, 920.0)] {
            let app = page_sized(width, height);
            let state = app.global::<LibraryState>();
            click_label(&app, "Search albums");
            type_text(&app, "island");
            settle(&app);
            assert_eq!(count(&app, "Island Classic"), 1, "one lone card at {width}");
            assert_eq!(state.get_ready().row_count(), 1, "the lone card at {width}");
            assert_eq!(
                state.get_attention().row_count(),
                0,
                "no other group at {width}"
            );
            let (rect, size) = at(&app, "Island Classic").expect("the lone card is drawn");
            assert!(
                rect.x >= 15.0 && rect.x <= 17.0,
                "lone card starts at the content's left edge at {width}: x {}",
                rect.x
            );
            assert!(
                (size.width - state.get_card_width()).abs() <= 1.0 && size.width < 500.0,
                "a lone card is a full row's card, not a billboard, at {width}: w {} v {}",
                size.width,
                state.get_card_width()
            );
            click(&app, 20.0, rect.y + size.height / 2.0);
            settle(&app);
            assert_eq!(
                state.get_last_action(),
                SharedString::from("open:2"),
                "a hit just inside the left edge opens the lone card at {width}"
            );
        }
    }

    #[test]
    fn the_wheel_scrolls_over_cards_and_gaps_and_a_refresh_keeps_it() {
        let app = window();
        app.window().set_size(LogicalSize::new(900.0, 620.0));
        crate::dialogs::install(&app);
        app.global::<crate::AppState>().set_page("library".into());
        let ctl = install(&app, None, None, true);
        settle(&app);
        let state = app.global::<LibraryState>();
        let labels: Vec<String> = state
            .get_attention()
            .iter()
            .map(|row| row.label.to_string())
            .collect();
        assert!(
            labels.len() >= 2,
            "the 900 px fixture needs two cards in a row"
        );
        let (first, first_size) = at(&app, &labels[0]).expect("the first card is drawn");
        let (second, _) = at(&app, &labels[1]).expect("the second card is drawn");
        assert!(
            second.x > first.x + first_size.width,
            "the two cards leave a gap between their columns: {first:?} {second:?}"
        );
        let card = LogicalPosition::new(
            first.x + first_size.width / 2.0,
            first.y + first_size.height / 2.0,
        );
        let gap = LogicalPosition::new((first.x + first_size.width + second.x) / 2.0, card.y);

        // A wheel over a card, then over the blank gap between cards: both
        // belong to the same Flickable and must move the wall.
        state.set_scroll_y((0.0_f32).into());
        settle(&app);
        wheel(&app, card, -120.0);
        assert!(
            state.get_scroll_y() < 0.0,
            "a wheel over a card scrolls the wall"
        );

        state.set_scroll_y((0.0_f32).into());
        settle(&app);
        wheel(&app, gap, -120.0);
        assert!(
            state.get_scroll_y() < 0.0,
            "a wheel over the blank gap scrolls the wall"
        );

        // A jobs republish and a geometry pass are what a refresh does: the
        // manual viewport must survive both.
        let before = state.get_scroll_y();
        ctl.publish();
        ctl.publish_size();
        settle(&app);
        assert_eq!(
            state.get_scroll_y(),
            before,
            "a refresh must not snap the wall back to the top"
        );
    }

    #[test]
    fn arrows_scroll_an_offscreen_card_into_the_viewport_at_900() {
        let app = page_sized(900.0, 620.0);
        let state = app.global::<LibraryState>();
        let attention0 = state
            .get_attention()
            .iter()
            .next()
            .expect("an attention card");
        let ready0 = state.get_ready().iter().next().expect("a ready card");
        let (ready_id, ready_label) = (ready0.id, ready0.label.to_string());
        // The ready card starts below the fold at the minimum size: its
        // centre (what a click would need) is outside the window.
        let (position, size) = at(&app, &ready_label).expect("the ready card is drawn");
        assert!(
            position.y + size.height > 620.0,
            "the ready card starts offscreen: y {} h {}",
            position.y,
            size.height
        );
        press(&app, Key::DownArrow);
        settle(&app);
        assert_eq!(
            state.get_focused_id(),
            attention0.id,
            "first down enters the wall"
        );
        press(&app, Key::DownArrow);
        settle(&app);
        assert_eq!(
            state.get_focused_id(),
            ready_id,
            "second down crosses to the ready group"
        );
        // The wall scrolled just enough: the card is inside the window now.
        assert!(
            state.get_scroll_y() < 0.0,
            "the wall scrolled to reveal the card"
        );
        let (position, size) = at(&app, &ready_label).expect("the ready card is drawn");
        assert!(
            position.y >= 40.0 && position.y + size.height <= 620.5,
            "the focused card is revealed in the viewport: y {} h {}",
            position.y,
            size.height
        );
        // Back up: the first card comes back into view above it.
        press(&app, Key::UpArrow);
        settle(&app);
        assert_eq!(state.get_focused_id(), attention0.id);
        let (position, size) =
            at(&app, &attention0.label.to_string()).expect("the attention card is drawn");
        assert!(
            position.y >= 40.0 && position.y + size.height <= 620.5,
            "the first card is revealed again: y {} h {}",
            position.y,
            size.height
        );
    }

    /// An engine stand-in for the attach tests: one real job, or failure.
    /// It also remembers which threads asked for a cover.
    struct FakeEngine {
        fail: bool,
        /// `cover_path` panics, as a broken engine call would.
        panic_covers: bool,
        cover_threads: std::sync::Mutex<Vec<std::thread::ThreadId>>,
        covers: std::sync::atomic::AtomicUsize,
    }

    impl FakeEngine {
        fn panicking_covers() -> Arc<FakeEngine> {
            Arc::new(FakeEngine {
                fail: false,
                panic_covers: true,
                cover_threads: std::sync::Mutex::new(Vec::new()),
                covers: std::sync::atomic::AtomicUsize::new(0),
            })
        }

        fn new(fail: bool) -> Arc<FakeEngine> {
            Arc::new(FakeEngine {
                fail,
                panic_covers: false,
                cover_threads: std::sync::Mutex::new(Vec::new()),
                covers: std::sync::atomic::AtomicUsize::new(0),
            })
        }
    }

    impl EngineApi for FakeEngine {
        fn call(&self, action: &str, _args: Value) -> anyhow::Result<Value> {
            if self.fail {
                anyhow::bail!("the engine is down");
            }
            Ok(match action {
                "jobs" => serde_json::json!([{
                    "id": 7,
                    "label": "Live Album One",
                    "root": "/photos/live",
                    "status": "done",
                    "total": 42,
                    "done": 42,
                    "created_at": 1_700_000_000.0
                }]),
                "status" => serde_json::json!({ "activeJob": null, "queue": [] }),
                _ => serde_json::json!({}),
            })
        }

        fn thumb_path(&self, _image: i64) -> Option<std::path::PathBuf> {
            None
        }

        fn preview_path(&self, _image: i64) -> Option<std::path::PathBuf> {
            None
        }

        fn crop_path(&self, _detection: i64) -> Option<std::path::PathBuf> {
            None
        }

        fn cover_path(&self, _job: i64, _full: bool) -> Option<std::path::PathBuf> {
            if self.panic_covers {
                panic!("the cover lookup broke");
            }
            self.covers
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.cover_threads
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(std::thread::current().id());
            None
        }

        fn review(&self, _job: i64) -> anyhow::Result<conrod_view::review_types::ReviewPayload> {
            Ok(conrod_view::review_types::ReviewPayload::default())
        }

        fn snapshots(&self) -> crate::bridge::Snapshots {
            crate::bridge::Snapshots::default()
        }
    }

    fn live_page() -> (App, Rc<LibraryCtl>) {
        let app = window();
        crate::dialogs::install(&app);
        app.global::<crate::AppState>().set_page("library".into());
        let ctl = install(&app, None, None, false);
        settle(&app);
        (app, ctl)
    }

    #[test]
    fn a_live_page_starts_with_no_albums_and_attach_fills_the_real_ones() {
        let (app, ctl) = live_page();
        // No fixture wall on a live page: not before attach, not ever.
        assert_eq!(
            count(&app, "Live Album One"),
            0,
            "nothing before the engine lands"
        );
        assert_eq!(
            count(&app, crate::bridge::mock::FIXTURE_ALBUM_ISLAND),
            0,
            "no mock album is actionable on a live page"
        );
        assert!(
            count(&app, "No albums yet") > 0,
            "the real empty library shows"
        );
        assert_eq!(
            app.global::<LibraryState>().get_attention().row_count()
                + app.global::<LibraryState>().get_ready().row_count(),
            0,
            "both groups are empty"
        );
        attach(&ctl, FakeEngine::new(false), None);
        settle(&app);
        assert!(
            count(&app, "Live Album One") > 0,
            "attach fills the real album"
        );
        assert_eq!(
            count(&app, "No albums yet"),
            0,
            "the empty state stands down"
        );
    }

    /// The cover lookup is an engine command: it runs on a worker, and an
    /// album with no cover is not asked about again on every 16 ms sweep.
    #[test]
    fn cover_lookups_leave_the_window_thread_and_are_not_repeated_every_sweep() {
        let (app, ctl) = live_page();
        let engine = FakeEngine::new(false);
        attach(&ctl, engine.clone(), None);
        let me = std::thread::current().id();
        let started = std::time::Instant::now();
        while engine.covers.load(std::sync::atomic::Ordering::SeqCst) < 2
            && started.elapsed() < Duration::from_secs(5)
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        let asked = engine.covers.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            asked, 2,
            "the loupe view, then the thumbnail, for the one album"
        );
        assert!(
            engine
                .cover_threads
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .all(|thread| *thread != me),
            "the engine was never asked on the window's thread"
        );
        // The worker's answer lands on the timer; sweeping again right away
        // must not ask for a cover that was just found missing.
        for _ in 0..50 {
            ctl.drain();
            std::thread::sleep(Duration::from_millis(2));
        }
        settle(&app);
        assert_eq!(
            engine.covers.load(std::sync::atomic::Ordering::SeqCst),
            asked,
            "a missing cover waits out its retry"
        );
        assert!(ctl.retry_at.borrow().contains_key(&7));
    }

    fn card_loading(app: &App) -> Vec<bool> {
        let state = app.global::<LibraryState>();
        let mut flags = Vec::new();
        for model in [state.get_attention(), state.get_ready()] {
            for at in 0..model.row_count() {
                flags.push(model.row_data(at).expect("row").cover_loading);
            }
        }
        flags
    }

    /// A card shows its cover ring from the moment its lookup starts to the
    /// moment it ends, by the picture, a lookup that finds none, a decode that
    /// gives up, or a dropped ticket, and never for an album that cannot have
    /// a cover.
    #[test]
    fn a_cover_ring_stands_until_the_cover_lands_or_the_ask_ends() {
        let (app, ctl) = live_page();
        let engine = FakeEngine::new(false);
        attach(&ctl, engine.clone(), None);
        assert_eq!(card_loading(&app), vec![true], "the lookup is out");
        let started = std::time::Instant::now();
        while engine.covers.load(std::sync::atomic::Ordering::SeqCst) < 2
            && started.elapsed() < Duration::from_secs(5)
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        let started = std::time::Instant::now();
        while card_loading(&app) != vec![false] && started.elapsed() < Duration::from_secs(5) {
            ctl.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            card_loading(&app),
            vec![false],
            "a lookup that finds none ends the wait"
        );
        ctl.set_cover_loading(7, true);
        assert_eq!(
            card_loading(&app),
            vec![false],
            "asking again does not blink the card"
        );

        ctl.bare.borrow_mut().clear();
        ctl.set_cover_loading(7, true);
        assert_eq!(card_loading(&app), vec![true]);
        ctl.tries.borrow_mut().insert(7, TRIES - 1);
        ctl.deliver(ThumbEvent::Failed {
            id: 7,
            px: 320,
            generation: 0,
            pending: Pending::none(),
            error: "unreadable".into(),
        });
        assert_eq!(
            card_loading(&app),
            vec![false],
            "a decode that gives up ends the wait"
        );
        ctl.set_cover_loading(7, true);
        assert_eq!(
            card_loading(&app),
            vec![false],
            "a failed album never waits again"
        );

        ctl.failed.borrow_mut().remove(&7);
        if let Some(state) = ctl.states.borrow_mut().get_mut(&7) {
            state.failed = false;
        }
        ctl.set_cover_loading(7, true);
        assert_eq!(card_loading(&app), vec![true]);
        ctl.deliver(ThumbEvent::Ready {
            id: 7,
            px: 320,
            generation: 0,
            picture: Arc::new(crate::images::Picture::new(2, 2, vec![0; 12])),
            cached: false,
            pending: Pending::none(),
        });
        assert_eq!(
            card_loading(&app),
            vec![false],
            "the picture landing ends the wait"
        );
    }

    /// A cover lookup that panics still answers, as one that found nothing, so
    /// the id leaves `resolving` and its card stops spinning.
    #[test]
    fn a_cover_lookup_that_panics_still_answers_and_the_ring_stops() {
        let (app, ctl) = live_page();
        attach(&ctl, FakeEngine::panicking_covers(), None);
        assert_eq!(card_loading(&app), vec![true], "the lookup is out");
        let started = std::time::Instant::now();
        while card_loading(&app) != vec![false] && started.elapsed() < Duration::from_secs(5) {
            ctl.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(card_loading(&app), vec![false], "the panic ends the wait");
        assert!(
            ctl.resolving.borrow().is_empty(),
            "nothing is left resolving"
        );
        assert!(
            ctl.retry_at.borrow().contains_key(&7),
            "and the album is asked again later"
        );
    }

    #[test]
    fn a_failed_attach_on_a_live_page_never_surfaces_fixture_albums() {
        let (app, ctl) = live_page();
        attach(&ctl, FakeEngine::new(true), None);
        settle(&app);
        assert_eq!(
            count(&app, "Live Album One"),
            0,
            "the failed engine contributed nothing"
        );
        assert_eq!(
            count(&app, crate::bridge::mock::FIXTURE_ALBUM_ISLAND),
            0,
            "no mock album appears when attach fails"
        );
        assert!(
            count(&app, "No albums yet") > 0,
            "the page stays on the real empty library"
        );
    }

    #[test]
    fn a_poll_writes_into_the_cards_that_are_there() {
        let app = window();
        app.global::<crate::AppState>().set_page("library".into());
        let ctl = install(&app, None, None, true);
        let state = app.global::<LibraryState>();
        let shown = (state.get_attention(), state.get_ready());
        ctl.publish();
        assert!(
            (state.get_attention(), state.get_ready()) == shown,
            "the same cards"
        );
        *ctl.search.borrow_mut() = "island".into();
        ctl.publish();
        assert!(state.get_ready() != shown.1, "other albums, other cards");
    }

    /// Between two widths the controls had wrapped out of a one-row bar.
    #[test]
    fn the_bars_controls_stay_inside_it_at_every_width() {
        for width in (780..=1300).step_by(40) {
            let app = page_sized(width as f32, 720.0);
            for label in [
                "Search albums",
                "Sort albums",
                "Statistics",
                "Import photos",
            ] {
                let inside =
                    i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, label)
                        .any(|found| {
                            let (at, size) = (found.absolute_position(), found.size());
                            size.height > 0.0
                                && at.y >= 0.0
                                && at.y + size.height <= 130.0
                                && at.x + size.width <= width as f32
                        });
                assert!(inside, "{label} at {width}");
            }
        }
    }

    #[test]
    fn search_narrows_the_wall_to_the_matching_album() {
        let app = page(None);
        click_label(&app, "Search albums");
        type_text(&app, "island");
        assert!(count(&app, "Island Classic") > 0, "the match stays");
        assert_eq!(count(&app, "Challenge Bathurst"), 0, "the rest is filtered");
        assert!(
            count(&app, "Needs attention · 2") == 0,
            "an empty group is gone"
        );
        assert!(
            count(&app, "Ready to review · 1") > 0,
            "the group count follows"
        );
    }

    #[test]
    fn the_sort_and_the_size_slider_move_by_keyboard() {
        let app = page(None);
        click_label(&app, "Sort albums");
        assert!(count(&app, "Oldest first") > 0, "the sort menu is up");
        // The press that opened the menu keeps the row's keys for one step;
        // the next Down moves the menu's highlight, Return takes the row.
        settle(&app);
        press(&app, Key::DownArrow);
        settle(&app);
        press(&app, Key::DownArrow);
        press(&app, Key::Return);
        settle(&app);
        assert_eq!(app.global::<LibraryState>().get_sort_current(), 1);

        click_label(&app, "Thumbnail size");
        press(&app, Key::End);
        settle(&app);
        assert_eq!(app.global::<LibraryState>().get_cell(), 420);
        assert_eq!(app.global::<LibraryState>().get_cell_index(), 4);
    }

    #[test]
    fn the_overflow_menu_renames_an_album_and_says_so() {
        let app = page(None);
        click_label(&app, "Album options");
        assert!(count(&app, "Rename album…") > 0, "the menu is open");
        click_label(&app, "Rename album…");
        assert!(count(&app, "Rename album") > 0, "the prompt sheet is up");
        assert!(count(&app, "Album name") > 0, "the field is named");

        app.set_prompt_value("Hillclimb Sprint".into());
        click_label(&app, "Rename");
        settle(&app);
        assert!(
            count(&app, "Hillclimb Sprint") > 0,
            "the card carries the new name"
        );
        assert!(count(&app, "Album renamed.") > 0, "the toast says so");
        assert_eq!(count(&app, "Rename album"), 0, "the sheet closed");
    }

    #[test]
    fn the_overflow_menu_forgets_an_album_after_the_confirm() {
        let app = page(None);
        click_label(&app, "Album options");
        click_label(&app, "Forget album…");
        assert!(
            count(&app, "Forget this album?") > 0,
            "the confirm sheet names the album's fate"
        );
        click_label(&app, "Forget album");
        settle(&app);
        assert_eq!(count(&app, "Hillclimb Sprint Day"), 0, "the album is gone");
        assert!(
            count(&app, "Album forgotten. Your photos are not touched.") > 0,
            "the toast says what happened"
        );
        assert_eq!(count(&app, "Forget this album?"), 0, "the sheet closed");
    }

    #[test]
    fn the_empty_library_offers_import_and_set_up() {
        let app = page(Some("empty"));
        assert!(count(&app, "No albums yet") > 0);
        assert_eq!(count(&app, "Search albums"), 0, "no filter without albums");
        assert!(count(&app, "Set up Conrod") > 0);
        click_label(&app, "Set up Conrod");
        assert_eq!(
            app.global::<LibraryState>().get_last_action(),
            SharedString::from("setup")
        );
        assert!(
            app.global::<crate::Shell>().get_sheet_wizard(),
            "the setup button raises the wizard sheet (L36a)"
        );
    }

    #[test]
    fn the_statistics_button_raises_the_global_stats_sheet() {
        let app = page(None);
        assert!(!app.global::<crate::Shell>().get_sheet_global_stats());
        click_label(&app, "Statistics");
        assert_eq!(
            app.global::<LibraryState>().get_last_action(),
            SharedString::from("statistics")
        );
        assert!(app.global::<crate::Shell>().get_sheet_global_stats());
        assert_eq!(
            app.global::<crate::Shell>().get_sheet(),
            SharedString::from("global-stats")
        );
    }

    #[test]
    fn the_import_button_raises_the_import_sheet() {
        let app = page(None);
        click_label(&app, "Import photos");
        assert_eq!(
            app.global::<LibraryState>().get_last_action(),
            SharedString::from("import")
        );
        assert!(app.global::<crate::Shell>().get_sheet_import());
        assert!(app.global::<crate::ImportState>().get_open());
    }

    #[test]
    fn the_menu_hangs_from_its_button_or_opens_where_the_right_click_was() {
        let app = page(None);
        let (button, size) = at(&app, "Album options").unwrap();
        click_label(&app, "Album options");
        let (first, _) = at(&app, "Rename album…").expect("the menu is up");
        assert!(
            first.y > button.y + size.height && first.y < button.y + 100.0,
            "under its button: {button:?} {first:?}"
        );
        press(&app, Key::Escape);

        // A right click on the picture, and one near the card's bottom.
        let (card, size) = at(&app, "Hillclimb Sprint Day").unwrap();
        for down in [60.0, size.height - 6.0] {
            click_with(
                &app,
                card.x + 40.0,
                card.y + down,
                PointerEventButton::Right,
            );
            settle(&app);
            let (first, _) = at(&app, "Rename album…").expect("the menu is up");
            assert!(first.x < card.x + 60.0, "at the pointer: {first:?}");
            let (last, row) = at(&app, "Forget album…").unwrap();
            assert!(
                last.y + row.height <= card.y + size.height,
                "all of it inside the card: {last:?}"
            );
            assert_eq!(
                app.global::<LibraryState>().get_last_action(),
                "",
                "the album did not open"
            );
            press(&app, Key::Escape);
            settle(&app);
        }

        // Any press beside the menu takes it down.
        click_label(&app, "Album options");
        click_with(
            &app,
            card.x + 20.0,
            card.y + 200.0,
            PointerEventButton::Right,
        );
        settle(&app);
        assert_eq!(app.global::<LibraryState>().get_menu_for(), -1);
    }

    #[test]
    fn escape_closes_the_overflow_menu() {
        let app = page(None);
        click_label(&app, "Album options");
        settle(&app);
        assert!(count(&app, "Forget album…") > 0, "the menu is up");
        press(&app, Key::Escape);
        settle(&app);
        assert_eq!(count(&app, "Forget album…"), 0, "Escape closed it");
        assert_eq!(app.global::<LibraryState>().get_menu_for(), -1);
    }

    #[test]
    fn a_press_outside_the_overflow_menu_closes_it_without_opening() {
        let app = page(None);
        click_label(&app, "Album options");
        settle(&app);
        assert!(count(&app, "Forget album…") > 0, "the menu is up");
        // The next card in the same row: the press lands on the menu's
        // outside plate (the open card draws over the wall), so the menu
        // closes and the card does not open.
        click_label(&app, "Summer Twilight Meet");
        settle(&app);
        assert_eq!(
            count(&app, "Forget album…"),
            0,
            "the outside press closed it"
        );
        assert_eq!(app.global::<LibraryState>().get_menu_for(), -1);
        assert_eq!(
            app.global::<crate::AppState>().get_page(),
            "library",
            "the card under the press did not open"
        );
    }

    #[test]
    fn the_confirm_state_opens_the_forget_sheet_over_the_wall() {
        let app = page(Some("confirm"));
        assert!(count(&app, "Forget this album?") > 0);
        assert!(
            count(&app, "Hillclimb Sprint Day") > 0,
            "the wall is behind it"
        );
        press(&app, Key::Escape);
        settle(&app);
        assert_eq!(count(&app, "Forget this album?"), 0, "Escape cancels");
    }

    /// One element by its qualified id (`Component::id`), as Slint's debug
    /// info names it.
    fn id_at(app: &App, id: &str) -> Option<(LogicalPosition, LogicalSize)> {
        use i_slint_backend_testing::ElementHandle;
        settle(app);
        let found = ElementHandle::find_by_element_id(app, id).next()?;
        Some((found.absolute_position(), found.size()))
    }

    /// L70final library S1: the status chip's dot was drawn on the chip's top
    /// border because its row was a plain HorizontalLayout (main-axis
    /// alignment only). It now centres across the 24 px chip, beside the
    /// words, and the chip itself is announced instead of only being painted.
    #[test]
    fn the_status_chip_centres_its_dot_and_is_announced() {
        let app = page(None);
        let state = app.global::<LibraryState>();
        let chip_words = state
            .get_attention()
            .iter()
            .chain(state.get_ready().iter())
            .find(|row| row.show_chip)
            .map(|row| row.chip.to_string())
            .expect("the mock wall has a card whose chip differs from its group");
        let (chip_at, chip_size) = at(&app, &chip_words)
            .unwrap_or_else(|| panic!("the chip “{chip_words}” is not announced"));
        let (dot_at, dot_size) =
            id_at(&app, "StatusChip::chip-dot").expect("the chip draws its dot");
        assert!((dot_size.width - 6.0).abs() < 0.5, "dot is 6 px");
        assert!((chip_size.height - 24.0).abs() < 0.5, "chip is 24 px");
        // Inside the chip, not on its border, and on the text's centre line.
        assert!(
            dot_at.y >= chip_at.y + 1.0
                && dot_at.y + dot_size.height <= chip_at.y + chip_size.height - 1.0,
            "the dot is inside the chip: dot y {} chip y {} h {}",
            dot_at.y,
            chip_at.y,
            chip_size.height
        );
        let dot_middle = dot_at.y + dot_size.height / 2.0;
        let chip_middle = chip_at.y + chip_size.height / 2.0;
        assert!(
            (dot_middle - chip_middle).abs() <= 0.51,
            "the dot is centred on the chip: dot {dot_middle}, chip {chip_middle}"
        );
        assert!(
            dot_at.x >= chip_at.x + 1.0,
            "the dot sits after the chip's left edge"
        );
    }
}
