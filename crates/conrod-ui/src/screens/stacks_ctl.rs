//! The stack grid's controller (`--page stacks-demo`): the burst stacks, the
//! window of cards, the open stack's drawer and strip, and the keys.
//!
//! `ui/panel/stack-grid.slint` draws what this fills: the cards of the virtual
//! stack grid, placed by `conrod_view::stacks`, the expanded drawer under its
//! row, and the burst strip in shooting order. The rules of the stacks view
//! live here: the keeper concept (`keepers_of`), the engine's suggestion
//! (`suggestion_sizes`), the soft bursts, and B / Shift+B for the drawer's two
//! bulk actions.
//!
//! The keys read the wall as it is drawn. With every drawer shut the arrows
//! move between cards, left and right along the rows, up and down the columns.
//! Enter opens a burst; then left and right walk its frames and on into the
//! next burst, up shuts the drawer, and down leaves for the row under it.
//! [`StacksCtl::place`] is the one way the cursor moves, whoever asks.
//!
//! Thumbnails come from [`ThumbService`]: the cards in the window first, the
//! open strip behind them. Delivery runs on the decoder threads, crosses a
//! channel and lands on the event loop in the controller's timer.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use conrod_view::composition::{
    composition_labels, pan_comparison, relative_cleaner, stack_clutter,
};
use conrod_view::decisions::low_star_badge;
use conrod_view::grid;
use conrod_view::i18n::{t, tx};
use conrod_view::navigation::{self, Direction, NavStack, StepTarget};
use conrod_view::review::{self, Car, ReviewFrameFacts};
use conrod_view::stacks::{self, SoftBurst, Stack, StackLayout, StackLayoutParams};
use conrod_view::types::{Review, ReviewFrame};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};

use crate::bridge::api::Api;
use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::images::thumbs::{ThumbEvent, ThumbService, ThumbSettings, MARGIN, VISIBLE};
use crate::images::Pending;
use crate::models::card_meta;
use crate::models::rows::{self, Row};
use crate::{App, FilmFrame, ReviewBodyState, StackCardData, StacksState};
use conrod_view::card;

/// The card grid's own numbers, React's `StackGrid.tsx:17`.
const PAD: f32 = 16.0;
const GAP: f32 = 16.0;
const MIN_W: f32 = 230.0;
/// The room above every card's picture for a burst's paper edges.
const RESERVE: f32 = 10.0;
/// The drawer's padding, and the room between its rows and its frames.
const DRAWER_PAD: f32 = 12.0;
const DRAWER_GAP: f32 = 8.0;
/// A frame's name, note and decision pill, under its picture
/// (`BurstFilmstrip.item-height`).
const CAPTION: f32 = 36.0;
/// How much larger than its card the drawer draws a frame, given the room.
const ENLARGE: f32 = 1.6;
/// How much of the next row a key keeps in view, as a share of a card.
const PEEK: f32 = 0.35;

/// How often the controller looks for landed pictures.
const TICK: Duration = Duration::from_millis(33);
/// How long a thumbnail waits for its file to appear before asking again:
/// the mock album paints its JPEGs in the background.
const RETRY: Duration = Duration::from_millis(250);
/// How many tries a thumbnail gets, a few seconds' worth.
const TRIES: u32 = 40;
/// Cap on decoded cover images held in `StacksCtl.images`.
const MAX_IMAGES: usize = 256;

/// Placeholder data for an idle modulo pool slot.
fn inactive_card() -> StackCardData {
    let mut data = StackCardData {
        index: -1,
        lead_id: -1,
        singleton: true,
        y: -10000.0,
        ..StackCardData::default()
    };
    data.thumb.failed = true;
    data
}

/// How far the wall may scroll to show the card the cursor lands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reveal {
    /// Only what the card needs: a click must not move what is under it.
    Least,
    /// With a peek of the next row: a key's step.
    Peek,
}

/// One layout's inputs: the cache key of [`StackLayout`].
type LayoutKey = (u32, i32, i32, u32, u32);

/// What Review hands the wall: the photos on it, their cards, and what is
/// known of them.
pub struct Wall {
    pub frames: Rc<Vec<ReviewFrame>>,
    pub stacks: Rc<Vec<Stack>>,
    pub facts: Rc<HashMap<i64, ReviewFrameFacts>>,
    pub rows: HashMap<i64, Row>,
    /// The car of each burst ([`review::cars_of_bursts`]).
    pub cars: Rc<HashMap<String, Car>>,
}

/// The stack grid's state, shared by the Slint callbacks and the timer.
pub struct StacksCtl {
    app: slint::Weak<App>,
    frames: RefCell<Rc<Vec<ReviewFrame>>>,
    facts: RefCell<Rc<HashMap<i64, ReviewFrameFacts>>>,
    cars: RefCell<Rc<HashMap<String, Car>>>,
    stacks: RefCell<Rc<Vec<Stack>>>,
    /// The same stacks as ids, for `conrod_view::navigation`.
    nav: RefCell<Vec<NavStack>>,
    keepers: RefCell<HashSet<i64>>,
    suggestions: RefCell<HashMap<i64, usize>>,
    soft: RefCell<HashMap<i64, SoftBurst>>,
    ranks: RefCell<HashMap<i64, i64>>,
    rows: RefCell<HashMap<i64, Row>>,
    /// The lead of each visible card, by its window index.
    card_at: RefCell<HashMap<i64, usize>>,
    /// The frames of the open strip, by their place in it.
    strip_ids: RefCell<Vec<i64>>,
    images: RefCell<HashMap<i64, Image>>,
    selected: Cell<i64>,
    expanded: RefCell<Option<String>>,
    /// The keys walk frames, not cards: a burst was opened by hand, and the
    /// next one opens in its turn, across the lone frames between them. A
    /// drawer the wall opened by itself, to show the frame Review went to,
    /// is not a walk until an arrow moves inside it.
    walking: Cell<bool>,
    /// The column ↑ and ↓ keep to, past a short last row.
    column: Cell<Option<usize>>,
    /// Another view is on screen: the cursor follows, and nothing is laid out
    /// or decoded.
    hidden: Cell<bool>,
    /// The least card width: the toolbar cell size on Review (React's
    /// `minW={cell}`), the component's own 230 px on the demo page.
    min_w: Cell<f32>,
    width: Cell<f32>,
    height: Cell<f32>,
    scroll: Cell<f32>,
    max_scroll: Cell<f32>,
    layout: RefCell<Option<(LayoutKey, Rc<StackLayout>)>>,
    cards: Rc<VecModel<StackCardData>>,
    /// The overscanned row window already bound to the scene. Pixel motion
    /// moves that scene; only crossing this range replaces its cards.
    cards_window: Cell<(usize, usize)>,
    #[cfg(test)]
    card_refreshes: Cell<usize>,
    strip: Rc<VecModel<FilmFrame>>,
    notes: Rc<VecModel<slint::SharedString>>,
    thumbs: Arc<ThumbService>,
    events: crossbeam_channel::Receiver<ThumbEvent>,
    /// The decode tickets of frames waiting for a picture.
    held: RefCell<HashMap<i64, Pending>>,
    /// The size each picture was last asked for at: a rebuild asks only for
    /// the new, and for those a card now draws larger.
    asked: RefCell<HashMap<i64, u32>>,
    tries: RefCell<HashMap<i64, u32>>,
    /// Photos whose picture never came, with its path. A mark does not ask for
    /// them again until the file is there.
    gave_up: RefCell<HashMap<i64, PathBuf>>,
    retry_at: RefCell<HashMap<i64, Instant>>,
    generation: Cell<u64>,
    exec: Option<Exec>,
    timer: slint::Timer,
    /// Mounted inside Review (not the demo page): keep/cull verbs go to the
    /// Review body, which owns the strip, the undo step and the advance, so
    /// P/X act on the visible stack through the one model.
    review_mode: Cell<bool>,
    /// Configured Lightroom 4-band colour label palette.
    palette: Cell<conrod_view::side_filters::LabelPalette<'static>>,
}

impl StacksCtl {
    fn new(
        app: &App,
        review: Review,
        engine: Option<Arc<dyn EngineApi>>,
        state: Option<&str>,
        precomputed: Option<(
            HashMap<i64, ReviewFrameFacts>,
            HashSet<i64>,
            HashMap<i64, Row>,
        )>,
    ) -> Rc<StacksCtl> {
        let (facts, keepers, by_id) = match precomputed {
            Some(parts) => parts,
            None => {
                let facts = review::build_facts(&review);
                let rows = rows::from_review_with_facts(&review, &facts);
                let by_id: HashMap<i64, Row> =
                    rows.iter().map(|row| (row.id, row.clone())).collect();
                let keepers = stacks::keeper_ids(&review.frames, &facts);
                (facts, keepers, by_id)
            }
        };
        let frames = review.frames.clone();
        let burst_stacks = build_all(&frames, &facts, &keepers);
        let nav = nav_of(&burst_stacks);
        let suggestions = stacks::suggestion_sizes(&frames, &facts);
        let soft = stacks::soft_bursts(&frames, &facts);
        let ranks = review::burst_rank_map(&frames, &keepers, &facts);
        let selected = burst_stacks
            .first()
            .map(|stack| stack.lead.id)
            .unwrap_or(-1);
        let expanded = if state == Some("expanded") {
            burst_stacks
                .iter()
                .find(|stack| !stacks::is_singleton(stack))
                .map(|stack| stack.key.clone())
        } else {
            None
        };
        let (sender, events) = crossbeam_channel::unbounded();
        let colors = Arc::new(crate::color::ColorState::new(
            crate::color::monitor::MonitorProfile::srgb(),
        ));
        let thumbs = ThumbService::new(ThumbSettings::default(), colors, move |event| {
            let _ = sender.send(event);
        });
        let cards = Rc::new(VecModel::from(Vec::<StackCardData>::new()));
        let strip = Rc::new(VecModel::from(Vec::<FilmFrame>::new()));
        let notes = Rc::new(VecModel::from(Vec::<slint::SharedString>::new()));
        Rc::new(StacksCtl {
            app: app.as_weak(),
            cars: RefCell::new(Rc::new(review::cars_of_bursts(&frames, &facts))),
            frames: RefCell::new(Rc::new(frames)),
            facts: RefCell::new(Rc::new(facts)),
            stacks: RefCell::new(Rc::new(burst_stacks)),
            nav: RefCell::new(nav),
            keepers: RefCell::new(keepers),
            suggestions: RefCell::new(suggestions),
            soft: RefCell::new(soft),
            ranks: RefCell::new(ranks),
            rows: RefCell::new(by_id),
            card_at: RefCell::new(HashMap::new()),
            strip_ids: RefCell::new(Vec::new()),
            images: RefCell::new(HashMap::new()),
            selected: Cell::new(selected),
            walking: Cell::new(expanded.is_some()),
            column: Cell::new(None),
            hidden: Cell::new(false),
            expanded: RefCell::new(expanded),
            min_w: Cell::new(MIN_W),
            width: Cell::new(0.0),
            height: Cell::new(0.0),
            scroll: Cell::new(0.0),
            max_scroll: Cell::new(0.0),
            layout: RefCell::new(None),
            cards,
            cards_window: Cell::new((0, 0)),
            #[cfg(test)]
            card_refreshes: Cell::new(0),
            strip,
            notes,
            thumbs,
            events,
            held: RefCell::new(HashMap::new()),
            asked: RefCell::new(HashMap::new()),
            tries: RefCell::new(HashMap::new()),
            gave_up: RefCell::new(HashMap::new()),
            retry_at: RefCell::new(HashMap::new()),
            generation: Cell::new(0),
            exec: engine.map(Exec::new),
            timer: slint::Timer::default(),
            review_mode: Cell::new(false),
            palette: Cell::new(conrod_view::side_filters::LabelPalette::default()),
        })
    }

    fn wire(ctl: &Rc<StacksCtl>) {
        let Some(app) = ctl.app.upgrade() else {
            return;
        };
        let state = app.global::<StacksState>();
        state.set_cards(ModelRc::new(ctl.cards.clone()));
        state.set_strip(ModelRc::new(ctl.strip.clone()));
        state.set_strip_notes(ModelRc::new(ctl.notes.clone()));
        state.on_bar_length(grid::bar_length);
        state.on_bar_offset(grid::bar_offset);
        state.on_bar_drag(grid::bar_drag);
        {
            let ctl = ctl.clone();
            state.on_resized(move |width, height| ctl.resized(width, height));
        }
        {
            let ctl = ctl.clone();
            state.on_scrolled(move |delta| ctl.scroll_by(delta));
        }
        {
            let ctl = ctl.clone();
            state.on_wheel_scroll(move |delta| ctl.wheel(delta));
        }
        {
            let ctl = ctl.clone();
            state.on_card_toggled(move |index| ctl.toggle(index));
        }
        {
            let ctl = ctl.clone();
            state.on_card_opened(move |id| ctl.open_card(id as i64));
        }
        {
            let ctl = ctl.clone();
            state.on_decided(move |id, keep| ctl.decide(id as i64, keep));
        }
        {
            let ctl = ctl.clone();
            state.on_picked(move |id| ctl.pick(id as i64));
        }
        {
            let ctl = ctl.clone();
            state.on_step(move |delta, repeat| ctl.step(delta, repeat));
        }
        {
            let ctl = ctl.clone();
            state.on_row_step(move |delta| ctl.row_step(delta));
        }
        {
            let ctl = ctl.clone();
            state.on_burst_step(move |delta| ctl.burst_step(delta));
        }
        {
            let ctl = ctl.clone();
            state.on_jump(move |end| ctl.jump(end));
        }
        {
            let ctl = ctl.clone();
            state.on_page(move |dir| ctl.page(dir));
        }
        {
            let ctl = ctl.clone();
            state.on_enter(move || ctl.enter());
        }
        {
            let ctl = ctl.clone();
            state.on_escape(move || ctl.escape());
        }
        {
            let ctl = ctl.clone();
            state.on_stack_action(move |keep| ctl.stack_action(keep));
        }
        {
            let ctl = ctl.clone();
            state.on_mark(move |keep| ctl.mark_selected(keep));
        }
        {
            let ctl = ctl.clone();
            state.on_frame_selected(move |index| ctl.select_strip(index));
        }
        {
            let ctl = ctl.clone();
            state.on_frame_opened(move |index| ctl.open_strip(index));
        }
        {
            let ctl = ctl.clone();
            state.on_strip_decided(move |index, keep| ctl.decide_strip(index, keep));
        }
        // A key the stacks do not own (stars, undo, `?`, F8) goes to the
        // window's root hotkeys, so a click into the stacks cannot silence
        // them: the stacks' scope forwards what it rejects.
        {
            let ctl = ctl.clone();
            state.on_forward_key(move |text, control, shift, alt, repeat| {
                if let Some(app) = ctl.app.upgrade() {
                    app.invoke_hotkey(text, control, shift, alt, repeat);
                }
            });
        }

        // The delivery drain: decoder threads leave events in the channel.
        let weak = Rc::downgrade(ctl);
        ctl.timer.start(slint::TimerMode::Repeated, TICK, move || {
            if let Some(ctl) = weak.upgrade() {
                let on_page = ctl.app.upgrade().is_some_and(|app| {
                    let page = app.global::<crate::AppState>().get_page();
                    page == "review" || page == "stacks-demo"
                });
                if on_page {
                    ctl.drain();
                }
            }
        });
        ctl.publish_all();
    }

    /// The whole grid's numbers on the Slint global.
    fn publish_all(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = app.global::<StacksState>();
        state.set_count(self.stacks.borrow().len() as i32);
        state.set_selected_id(self.selected.get() as i32);
        state.set_scroll(self.scroll.get());
        state.set_max_scroll(self.max_scroll.get());
        let layout = self.layout();
        state.set_content_height(layout.height() as f32);
        state.set_columns(layout.cols as i32);
        let card_width = self.card_width(&layout);
        state.set_card_width(card_width);
        state.set_card_height(self.card_height(card_width));
        state.set_reserve(RESERVE);
        let (frame_width, drawer_height) = self.drawer(card_width);
        state.set_strip_item_width(frame_width);
        state.set_expanded_height(drawer_height);
        state.set_open(self.expanded_stack().is_some());
        if self.expanded_stack().is_none() {
            state.set_expanded_card_x(0.0);
            state.set_expanded_card_w(0.0);
            state.set_expanded_card_bottom(0.0);
        }
    }

    fn card_width(&self, layout: &StackLayout) -> f32 {
        let cols = layout.cols.max(1) as f32;
        (self.width.get() - GAP * (cols - 1.0)) / cols
    }

    /// A card is its picture (3:2) under the room kept for a burst's edges.
    fn card_height(&self, width: f32) -> f32 {
        ((width * 2.0) / 3.0).round() + RESERVE
    }

    /// The open burst's drawer: the width of its frames and its own height,
    /// worked out here so the wall is laid out once, never measured and moved.
    ///
    /// The frames are as large as lets the whole burst show at once, with the
    /// cover still in view above it, from a card's own width up.
    fn drawer(&self, card_width: f32) -> (f32, f32) {
        let frames = match self.expanded_stack() {
            Some(index) => self.stacks.borrow()[index].frames.len() as f32,
            None => return (card_width, 0.0),
        };
        let (head, band) = self.app.upgrade().map_or((0.0, 0.0), |app| {
            let theme = app.global::<crate::Theme>();
            (theme.get_control_height(), theme.get_scrollbar_band())
        });
        let chrome = 2.0 * DRAWER_PAD + head + DRAWER_GAP + CAPTION;
        let room = (self.width.get() - 2.0 * DRAWER_PAD).max(1.0);
        let whole = (room - DRAWER_GAP * (frames - 1.0)) / frames;
        let tall = self.height.get() - self.card_height(card_width) - GAP - 2.0 * PAD - chrome;
        let width = (card_width * ENLARGE)
            .min(grid::MAX_RENDER as f32)
            .min(whole)
            .min(tall * 1.5)
            .floor()
            .max(card_width)
            .min(room);
        let over = frames * (width + DRAWER_GAP) - DRAWER_GAP > room + 0.5;
        let band = if over { DRAWER_GAP + band } else { 0.0 };
        (width, chrome + width / 1.5 + band)
    }

    /// The layout at the current width, count and drawer height.
    fn layout(&self) -> Rc<StackLayout> {
        let width = self.width.get();
        let min_w = self.min_w.get().max(1.0);
        let cols = (((width + GAP) / (min_w + GAP)).floor().max(1.0)) as usize;
        let card_width = (width - GAP * (cols.saturating_sub(1)) as f32) / cols as f32;
        let row_h = self.card_height(card_width);
        let count = self.stacks.borrow().len();
        let expanded_index = self
            .expanded_stack()
            .map(|index| index as i64)
            .unwrap_or(-1);
        let expanded_h = self.drawer(card_width).1;
        let key: LayoutKey = (
            width.to_bits(),
            count as i32,
            expanded_index as i32,
            expanded_h.to_bits(),
            min_w.to_bits(),
        );
        if let Some((cached, layout)) = self.layout.borrow().as_ref() {
            if *cached == key {
                return layout.clone();
            }
        }
        let made = Rc::new(stacks::stack_layout(StackLayoutParams {
            count,
            cols,
            row_h: row_h as f64,
            gap: GAP as f64,
            pad: PAD as f64,
            expanded_index,
            expanded_h: expanded_h as f64,
        }));
        *self.layout.borrow_mut() = Some((key, made.clone()));
        made
    }

    fn resized(&self, width: f32, height: f32) {
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        if self.width.get() == width && self.height.get() == height {
            return;
        }
        let anchor = self.anchor();
        self.width.set(width);
        self.height.set(height);
        self.settle_on(anchor);
    }

    /// Whether there is a wall to lay out: its size is known and it shows.
    fn on_screen(&self) -> bool {
        !self.hidden.get() && self.width.get() > 0.0 && self.height.get() > 0.0
    }

    /// Whether another view is on screen. A hidden wall keeps its cursor and
    /// nothing more: Review feeds it again (`reload_with`) when it comes back.
    pub fn set_hidden(&self, hidden: bool) {
        if self.hidden.replace(hidden) != hidden && hidden {
            self.drop_requests();
        }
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

    /// The card a change of size keeps where it is: the cursor's while its row
    /// is on screen, else the first whole row's. With it, how far down the
    /// view its row starts.
    fn anchor(&self) -> Option<(usize, f32)> {
        if !self.on_screen() {
            return None;
        }
        let layout = self.layout();
        let cols = layout.cols.max(1);
        let offset = |index: usize| layout.row_top(index / cols) as f32 - self.scroll.get();
        let seen = |index: &usize| {
            let at = offset(*index);
            at > -(layout.row_h as f32) && at < self.height.get()
        };
        self.here()
            .filter(seen)
            .or_else(|| {
                (0..self.stacks.borrow().len())
                    .step_by(cols)
                    .find(|index| offset(*index) >= 0.0)
            })
            .map(|index| (index, offset(index)))
    }

    /// Lay out again after a change of size, the anchored card left where it
    /// was as far as the wall allows.
    fn settle_on(&self, anchor: Option<(usize, f32)>) {
        if !self.on_screen() {
            return;
        }
        let Some((index, offset)) = anchor else {
            self.settle_at(self.expanded_stack());
            return;
        };
        let layout = self.layout();
        self.scroll
            .set(layout.row_top(index / layout.cols.max(1)) as f32 - offset);
        self.settle_at(Some(index));
    }

    /// Recompute the layout from the current scroll, and draw it.
    fn settle(&self) {
        self.settle_at(None);
    }

    // Only explicit navigation or a geometry change should reveal a stack.
    // Ordinary model refreshes keep the user's scroll position.
    fn settle_at(&self, target: Option<usize>) {
        if !self.on_screen() {
            return;
        }
        let layout = self.layout();
        let max = (layout.height() as f32 - self.height.get()).max(0.0);
        self.max_scroll.set(max);
        let scroll = target.map_or(self.scroll.get(), |index| {
            self.scroll_target(&layout, index)
        });
        self.scroll.set(scroll.clamp(0.0, max));
        self.publish_all();
        self.refresh(&layout);
    }

    /// Lay the window out afresh: the cards it holds, their pictures and the
    /// open strip's.
    fn refresh(&self, layout: &StackLayout) {
        self.refresh_cards(layout);
        self.request_strip(layout);
    }

    fn refresh_cards(&self, layout: &StackLayout) {
        #[cfg(test)]
        self.card_refreshes.set(self.card_refreshes.get() + 1);
        let (first, last) = stacks::visible_rows(
            layout,
            self.scroll.get() as f64,
            self.height.get() as f64,
            1,
        );
        let count = self.stacks.borrow().len();
        let had = self.cards_window.get();
        if had.0 != first && had.1 > 0 {
            // The wall has left the rows the older requests were for: the
            // decoders take the rows it is on first.
            self.drop_requests();
        }
        if count == 0 {
            if self.cards.row_count() != 0 {
                self.cards.set_vec(Vec::new());
            }
            self.cards_window.set((first, last));
            self.card_at.borrow_mut().clear();
            return;
        }
        let cols = layout.cols.max(1);
        let card_width = self.card_width(layout);
        let card_height = self.card_height(card_width);
        let range_start = (first * cols).min(count);
        let range_end = (last * cols).min(count);
        let visible_count = range_end.saturating_sub(range_start);
        // Stable circular modulo pool sized to viewport + 2 overscan rows
        // (plus 1 partial-row straddle), clamped to `count` and never smaller
        // than `visible_count` so active indices never collide.
        let max_visible_rows = ((self.height.get() + GAP) / (card_height + GAP))
            .ceil()
            .max(1.0) as usize
            + 1;
        let pool_count = ((max_visible_rows + 2) * cols).min(count);
        let slot_count = pool_count.max(visible_count).min(count);
        if slot_count == 0 {
            if self.cards.row_count() != 0 {
                self.cards.set_vec(Vec::new());
            }
            self.cards_window.set((first, last));
            self.card_at.borrow_mut().clear();
            return;
        }

        let grids = self.stacks.borrow();
        let mut at = HashMap::with_capacity(visible_count);
        if self.cards.row_count() == slot_count {
            let mut used = vec![false; slot_count];
            for i in range_start..range_end {
                let slot = i % slot_count;
                used[slot] = true;
                let col = i % cols;
                let row = i / cols;
                let card = self.card(&grids[i], i, layout, col, row, card_width, card_height);
                at.insert(grids[i].lead.id, slot);
                if self.cards.row_data(slot).as_ref() != Some(&card) {
                    self.cards.set_row_data(slot, card);
                }
            }
            for (slot, is_used) in used.into_iter().enumerate() {
                if !is_used && self.cards.row_data(slot).is_some_and(|c| c.index >= 0) {
                    self.cards.set_row_data(slot, inactive_card());
                }
            }
        } else {
            let mut slots = vec![inactive_card(); slot_count];
            for i in range_start..range_end {
                let slot = i % slot_count;
                let col = i % cols;
                let row = i / cols;
                let card = self.card(&grids[i], i, layout, col, row, card_width, card_height);
                at.insert(grids[i].lead.id, slot);
                slots[slot] = card;
            }
            self.cards.set_vec(slots);
        }
        self.cards_window.set((first, last));
        *self.card_at.borrow_mut() = at;
        // The pictures of the cards in the window, then the strip behind them.
        for stack in &grids[range_start..range_end] {
            self.request_thumb(stack.lead.id, card_width, VISIBLE);
        }
    }

    /// One card's data.
    fn card(
        &self,
        stack: &Stack,
        index: usize,
        layout: &StackLayout,
        col: usize,
        row: usize,
        width: f32,
        height: f32,
    ) -> StackCardData {
        let single = stacks::is_singleton(stack);
        let lead = self.rows.borrow().get(&stack.lead.id).cloned();
        let mut thumb = lead
            .as_ref()
            .map(|row| row.thumb.clone())
            .unwrap_or_default();
        thumb.chips.number = self.number_of(stack);
        // A picture already decoded: the cache is the truth across rebuilds.
        if let Some(image) = self.images.borrow().get(&stack.lead.id) {
            thumb.image = image.clone();
        }
        let culled = stack
            .frames
            .iter()
            .filter(|frame| self.culled(frame))
            .count();
        let live: Vec<&ReviewFrame> = stack
            .frames
            .iter()
            .filter(|frame| !self.culled(frame))
            .collect();
        let pool: Vec<&ReviewFrame> = if live.is_empty() {
            stack.frames.iter().collect()
        } else {
            live
        };
        let best = pool
            .iter()
            .map(|frame| review::frame_stars(frame))
            .max()
            .unwrap_or(0);
        let all_culled = stack
            .frames
            .iter()
            .all(|frame| frame.rejected != 0 || self.culled(frame));
        let decided = stack
            .frames
            .iter()
            .all(|frame| frame.picked != 0 || frame.rejected != 0 || self.culled(frame));
        let tone = if single {
            ""
        } else if all_culled {
            "culled"
        } else if decided && !stack.keepers.is_empty() {
            "kept"
        } else {
            "mixed"
        };
        let suggestion = self
            .suggestions
            .borrow()
            .get(&stack.lead.id)
            .copied()
            .unwrap_or(0);
        let soft = if stack.keepers.is_empty() {
            stack
                .lead
                .burst_key
                .and_then(|key| self.soft.borrow().get(&key).copied())
        } else {
            None
        };
        let burst_card = !single && stack.frames.len() > 1;
        if burst_card {
            let facts = self.facts.borrow();
            let keeper_ids: std::collections::HashSet<i64> =
                stack.keepers.iter().map(|frame| frame.id).collect();
            let dot_frames: Vec<card::DotFrame> = stack
                .frames
                .iter()
                .map(|frame| card::DotFrame {
                    keeper: frame.picked != 0 && frame.rejected == 0,
                    pick: keeper_ids.contains(&frame.id)
                        && frame.picked == 0
                        && !self.culled(frame),
                })
                .collect();
            let no_keeper = stack.keepers.is_empty() && (soft.is_some() || all_culled);
            let reasons: Vec<Option<String>> = stack
                .frames
                .iter()
                .map(|frame| {
                    facts
                        .get(&frame.id)
                        .and_then(|fact| fact.cull_detail.clone())
                })
                .collect();
            let reason = card::no_keeper_reason(&reasons, soft.is_some());
            let lead_fact = facts.get(&stack.lead.id);
            let name = review::filename(&stack.lead.path).to_string();
            let colour = thumb.chips.colour.to_string();
            // The open drawer says all of it, right under the pointer.
            let tip = if self.expanded.borrow().as_deref() == Some(stack.key.as_str()) {
                String::new()
            } else {
                format!("{name} · {}", self.subtitle_of(stack))
            };
            thumb.card = card_meta::burst(
                &card_meta::Common {
                    name: &name,
                    stars: review::frame_stars(&stack.lead),
                    taken_at: stack.lead.taken_at,
                    colour: &colour,
                    panned: lead_fact.is_some_and(|fact| fact.panned),
                    sharp_end: lead_fact.and_then(|fact| fact.sharp_end.as_deref()),
                },
                &dot_frames,
                no_keeper,
                &reason,
                tip,
            );
        }
        let state = if single {
            if stack.lead.rejected != 0 {
                "rejected"
            } else if self.culled(&stack.lead) {
                "culled"
            } else {
                ""
            }
        } else {
            ""
        };
        StackCardData {
            key: stack.key.clone().into(),
            index: index as i32,
            x: (col as f32 * (width + GAP)),
            // Stable content coordinates: Slint subtracts the shared scroll
            // offset without rebuilding this model for every wheel pixel.
            y: (layout.row_top(row) as f32),
            width,
            height,
            lead_id: stack.lead.id as i32,
            thumb: thumb.clone(),
            title: self.title_of(stack).into(),
            subtitle: self.subtitle_of(stack).into(),
            singleton: single,
            count: stack.frames.len() as i32,
            total: stack.total as i32,
            culled: culled as i32,
            best: best as i32,
            low_stars: if single {
                Default::default()
            } else {
                low_star_badge(Some(best)).unwrap_or_default().into()
            },
            culled_text: if !single && culled > 0 && culled < stack.frames.len() {
                t(
                    "{culled} of {count} rejected",
                    Some(&[
                        ("culled", culled.to_string()),
                        ("count", stack.frames.len().to_string()),
                    ]),
                    None,
                )
                .into()
            } else {
                Default::default()
            },
            count_text: if stack.total > stack.frames.len() {
                format!("{}/{}", stack.frames.len(), stack.total).into()
            } else {
                format!("{}", stack.frames.len()).into()
            },
            suggested: !single && thumb.suggested && suggestion > 0 && stack.lead.picked == 0,
            suggestion: suggestion as i32,
            soft: soft.is_some(),
            soft_best: soft.map(|soft| soft.best as i32).unwrap_or(0),
            keeper: !stack.keepers.is_empty(),
            keeper_picked: stack.lead.picked != 0,
            tone: tone.into(),
            state: state.into(),
            selected: self.selected.get() == stack.lead.id
                || stack
                    .frames
                    .iter()
                    .any(|frame| frame.id == self.selected.get()),
            open: self.expanded.borrow().as_deref() == Some(stack.key.as_str()),
            flash: false,
        }
    }

    /// The race number on the card: its cover's, else the one read on the other
    /// photos of the burst.
    fn number_of(&self, stack: &Stack) -> slint::SharedString {
        let rows = self.rows.borrow();
        let own = rows
            .get(&stack.lead.id)
            .map(|row| row.thumb.chips.number.clone());
        own.filter(|number| !number.is_empty()).unwrap_or_else(|| {
            let cars = self.cars.borrow();
            let car = cars.get(&stacks::group_key_of(&stack.lead, false));
            car.filter(|car| !car.plate)
                .map(|car| car.name.as_str().into())
                .unwrap_or_default()
        })
    }

    /// React's `describe`: the vehicle (or the file's name) and the photos line.
    fn title_of(&self, stack: &Stack) -> String {
        let number = self.number_of(stack);
        let rows = self.rows.borrow();
        let chips = rows.get(&stack.lead.id).map(|row| &row.thumb.chips);
        chips
            .and_then(|chips| {
                if !chips.vehicle.is_empty() {
                    Some(chips.vehicle.to_string())
                } else if !chips.plate.is_empty() {
                    Some(chips.plate.to_string())
                } else if !number.is_empty() {
                    Some(format!("#{number}"))
                } else {
                    None
                }
            })
            .unwrap_or_else(|| review::filename(&stack.lead.path).to_string())
    }

    fn subtitle_of(&self, stack: &Stack) -> String {
        let n = stack.frames.len();
        let total = stack.total;
        let mut words = if n == total {
            if n == 1 {
                t("1 photo", None, None)
            } else {
                t("{n} photos", Some(&[("n", n.to_string())]), None)
            }
        } else {
            t(
                "{n} of {total} photos",
                Some(&[("n", n.to_string()), ("total", total.to_string())]),
                None,
            )
        };
        let rows = self.rows.borrow();
        if let Some(chips) = rows.get(&stack.lead.id).map(|row| &row.thumb.chips) {
            // The card's title is the car, else its plate, else its number:
            // the line under it does not say the same thing again.
            let title = self.title_of(stack);
            if !chips.plate.is_empty() && title != chips.plate.as_str() {
                words.push_str(&format!(" · {}", chips.plate));
            }
            let number = self.number_of(stack);
            if !number.is_empty() && title != format!("#{number}") {
                words.push_str(&format!(" · #{number}"));
            }
            if !chips.team.is_empty() {
                words.push_str(&format!(" · {}", chips.team));
            }
        }
        words
    }

    /// A frame is set aside by a hand reject or the engine's cull.
    fn culled(&self, frame: &ReviewFrame) -> bool {
        stacks::is_rejected(frame, self.facts.borrow().get(&frame.id))
    }

    /// The open stack's drawer and strip.
    fn position_strip(&self, layout: &StackLayout) -> bool {
        let Some(app) = self.app.upgrade() else {
            return false;
        };
        let state = app.global::<StacksState>();
        let top = layout.expanded_top as f32 - self.scroll.get();
        let expanded = self.expanded_stack();
        let shown = expanded.is_some()
            && top + layout.expanded_h as f32 > -200.0
            && top < self.height.get() + 200.0;
        state.set_expanded_top(top);
        state.set_expanded_shown(shown);
        if let Some(index) = expanded.filter(|_| self.width.get() > 0.0) {
            let cols = layout.cols.max(1);
            let col = index % cols;
            let row = index / cols;
            let card_width = self.card_width(layout);
            let card_height = self.card_height(card_width);
            state.set_expanded_card_x(col as f32 * (card_width + GAP));
            state.set_expanded_card_w(card_width);
            state.set_expanded_card_bottom(
                layout.row_top(row) as f32 - self.scroll.get() + card_height,
            );
        } else {
            state.set_expanded_card_x(0.0);
            state.set_expanded_card_w(0.0);
            state.set_expanded_card_bottom(0.0);
        }
        shown
    }

    fn request_strip(&self, layout: &StackLayout) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = app.global::<StacksState>();
        let Some(index) = self.expanded_stack() else {
            self.strip.set_vec(Vec::new());
            self.notes.set_vec(Vec::new());
            self.strip_ids.borrow_mut().clear();
            state.set_expanded_top(0.0);
            state.set_expanded_shown(false);
            state.set_expanded_card_x(0.0);
            state.set_expanded_card_w(0.0);
            state.set_expanded_card_bottom(0.0);
            return;
        };
        // Only when the strip is in view (200 px of grace, as React).
        if !self.position_strip(layout) {
            return;
        }
        let stack = self.stacks.borrow()[index].clone();
        let clutter = stack_clutter(Some(&stack.frames));
        let cleanest = if clutter.cleanest_ids.is_empty() {
            None
        } else {
            pan_comparison(Some(&stack.frames)).map(|(id, _)| id)
        };
        let keepers = self.keepers.borrow();
        let ranks = self.ranks.borrow();
        let images = self.images.borrow();
        let mut frames = Vec::new();
        let mut notes = Vec::new();
        let mut ids = Vec::new();
        for frame in &stack.frames {
            let cleanest_here = cleanest == Some(frame.id);
            let cleaner = !cleanest_here && relative_cleaner(clutter.median, frame.comp_clutter);
            let mut words: Vec<String> = Vec::new();
            if cleanest_here {
                words.push(tx("Cleanest background").to_string());
            } else if cleaner {
                words.push(tx("Cleaner background").to_string());
            }
            for label in composition_labels(Some(frame))
                .into_iter()
                .filter(|label| label.id != "clutter")
                .take(3)
            {
                words.push(t(&label.text, None, None));
            }
            ids.push(frame.id);
            let culled = self.culled(frame);
            let kept = keepers.contains(&frame.id);
            let label_color = self
                .rows
                .borrow()
                .get(&frame.id)
                .map(|row| row.thumb.label_color)
                .unwrap_or_else(|| {
                    rows::label_color(conrod_view::side_filters::rating_label_with_palette(
                        frame,
                        kept,
                        culled,
                        self.palette.get(),
                    ))
                });
            frames.push(FilmFrame {
                burst: 0,
                burst_count: 0,
                id: frame.id as i32,
                name: review::frame_number(&frame.path).into(),
                image: images.get(&frame.id).cloned().unwrap_or_default(),
                failed: self
                    .rows
                    .borrow()
                    .get(&frame.id)
                    .is_some_and(|row| row.thumb.failed),
                kept,
                picked: frame.picked != 0,
                culled,
                stars: review::frame_stars(frame) as i32,
                rank: ranks.get(&frame.id).copied().unwrap_or(0) as i32,
                label_color,
            });
            notes.push(words.join(" · ").into());
        }
        drop((keepers, ranks, images));
        self.strip_ids.borrow_mut().clone_from(&ids);
        fill(&self.strip, frames);
        fill(&self.notes, notes);
        state.set_drawer_title(self.title_of(&stack).into());
        state.set_drawer_note(self.tally(&stack).into());
        let selected = ids
            .iter()
            .position(|id| *id == self.selected.get())
            .unwrap_or(0);
        state.set_strip_selected(selected as i32);
        self.request_strip_pictures(layout);
    }

    /// The pictures of the open burst's frames, at the size the drawer draws.
    fn request_strip_pictures(&self, layout: &StackLayout) {
        let ids = self.strip_ids.borrow().clone();
        if ids.is_empty() {
            return;
        }
        let width = self.drawer(self.card_width(layout)).0;
        for id in ids {
            self.request_thumb(id, width, VISIBLE);
        }
    }

    /// The drawer's line: how many frames, and how far their choosing is.
    fn tally(&self, stack: &Stack) -> String {
        let total = stack.frames.len();
        let kept = stack
            .frames
            .iter()
            .filter(|frame| frame.picked != 0)
            .count();
        let set_aside = stack
            .frames
            .iter()
            .filter(|frame| frame.picked == 0 && self.culled(frame))
            .count();
        let left = total - kept - set_aside;
        let count =
            |words: &str, n: usize| (n > 0).then(|| t(words, Some(&[("n", n.to_string())]), None));
        [
            count("{n} photos", total),
            count("{n} kept", kept),
            count("{n} rejected", set_aside),
            // A keeper settles the burst: what is left is no longer to do.
            count("{n} to decide", left).filter(|_| kept == 0),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    }

    /// Ask for a frame's picture, once at each size it is drawn at.
    fn request_thumb(&self, id: i64, width: f32, priority: u8) {
        let px = grid::render_size(width);
        let asked = self.asked.borrow().get(&id).copied();
        if asked.is_some_and(|asked| !grid::asks_again(asked, px)) {
            return;
        }
        let Some(path) = self
            .rows
            .borrow()
            .get(&id)
            .and_then(|row| row.thumb_path.clone())
        else {
            return;
        };
        self.asked.borrow_mut().insert(id, px);
        self.held.borrow_mut().insert(id, Pending::new());
        self.thumbs
            .request(id, path, px, priority, self.generation.get());
    }

    pub(super) fn cached_thumb(&self, id: i64) -> Option<Image> {
        self.images.borrow().get(&id).cloned()
    }

    fn drain(&self) {
        let _span = crate::ui_trace::Scope::new("stacks-drain");
        for event in self.events.try_iter().take(6) {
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
            // The old ticket is answered by nothing: let it go and ask again.
            self.held.borrow_mut().remove(&id);
            self.asked.borrow_mut().remove(&id);
            self.request_thumb(id, self.card_width_of(), MARGIN);
        }
    }

    /// The card width the last layout made.
    fn card_width_of(&self) -> f32 {
        let layout = self.layout();
        self.card_width(&layout)
    }

    /// A thumbnail that failed for good: its card and strip cell stop
    /// showing the ring that waits for it.
    fn give_up_on(&self, id: i64) {
        if let Some(row) = self.rows.borrow_mut().get_mut(&id) {
            row.thumb.failed = true;
            if let Some(path) = row.thumb_path.clone() {
                self.gave_up.borrow_mut().insert(id, path);
            }
        }
        let card_at = self.card_at.borrow().get(&id).copied();
        if let Some(at) = card_at {
            if let Some(mut card) = self.cards.row_data(at) {
                card.thumb.failed = true;
                self.cards.set_row_data(at, card);
            }
        }
        let at = self
            .strip_ids
            .borrow()
            .iter()
            .position(|frame| *frame == id);
        if let Some(at) = at {
            if let Some(mut frame) = self.strip.row_data(at) {
                frame.failed = true;
                self.strip.set_row_data(at, frame);
            }
        }
    }

    fn trim_images(&self) {
        let mut images = self.images.borrow_mut();
        if images.len() <= MAX_IMAGES {
            return;
        }
        let keep: HashSet<i64> = self
            .card_at
            .borrow()
            .keys()
            .copied()
            .chain(self.strip_ids.borrow().iter().copied())
            .collect();
        let excess = images.len() - MAX_IMAGES;
        let evict: Vec<i64> = images
            .keys()
            .copied()
            .filter(|id| !keep.contains(id))
            .take(excess)
            .collect();
        for id in evict {
            images.remove(&id);
            self.asked.borrow_mut().remove(&id);
            if let Some(row) = self.rows.borrow_mut().get_mut(&id) {
                row.thumb.image = Image::default();
            }
        }
    }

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
                // A smaller picture asked for earlier can land after the one
                // that took its place.
                if self.images.borrow().contains_key(&id)
                    && self
                        .asked
                        .borrow()
                        .get(&id)
                        .is_some_and(|asked| px < *asked)
                {
                    return;
                }
                self.held.borrow_mut().remove(&id);
                self.tries.borrow_mut().remove(&id);
                self.retry_at.borrow_mut().remove(&id);
                if generation < self.generation.get() {
                    return;
                }
                let image = picture.to_image();
                self.images.borrow_mut().insert(id, image.clone());
                // The row keeps the picture too: a later rebuild reads it back.
                if let Some(row) = self.rows.borrow_mut().get_mut(&id) {
                    row.thumb.image = image.clone();
                    row.thumb.failed = false;
                }
                let card_at = self.card_at.borrow().get(&id).copied();
                if let Some(at) = card_at {
                    if let Some(mut card) = self.cards.row_data(at) {
                        card.thumb.image = image.clone();
                        self.cards.set_row_data(at, card);
                    }
                }
                if let Some(at) = self
                    .strip_ids
                    .borrow()
                    .iter()
                    .position(|frame| *frame == id)
                {
                    if let Some(mut frame) = self.strip.row_data(at) {
                        frame.image = image;
                        self.strip.set_row_data(at, frame);
                    }
                }
                self.trim_images();
            }
            ThumbEvent::Failed {
                id,
                generation,
                pending,
                error,
                ..
            } => {
                if generation < self.generation.get() {
                    drop(pending);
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
                    // Keep the ticket while waiting: the snapshot's idle
                    // test must not take the window before the picture.
                    self.held.borrow_mut().insert(id, pending);
                    self.retry_at
                        .borrow_mut()
                        .insert(id, Instant::now() + RETRY);
                    return;
                }
                drop(pending);
                self.held.borrow_mut().remove(&id);
                eprintln!("Conrod stacks: frame {id}: {error}");
                self.give_up_on(id);
            }
        }
    }

    /// A wheel step moves the wall by its delta, as the grid and the kit's
    /// scroll panes do: no easing, so every surface answers a notch alike.
    fn wheel(&self, delta: f32) {
        self.scroll_by(delta);
    }

    fn scroll_by(&self, delta: f32) {
        let _span = crate::ui_trace::Scope::new("stacks-scroll");
        let next = (self.scroll.get() + delta).clamp(0.0, self.max_scroll.get());
        if next != self.scroll.get() {
            crate::poll::scrolled();
            self.scroll.set(next);
            if let Some(app) = self.app.upgrade() {
                app.global::<StacksState>().set_scroll(next);
            }
            let layout = self.layout();
            let window = stacks::visible_rows(&layout, next as f64, self.height.get() as f64, 1);
            if self.cards_window.get() != window {
                self.refresh_cards(&layout);
                self.request_strip_pictures(&layout);
            }
            self.position_strip(&layout);
        }
    }

    fn scroll_target(&self, layout: &StackLayout, index: usize) -> f32 {
        stacks::scroll_top_for(
            layout,
            index,
            self.scroll.get() as f64,
            self.height.get() as f64,
            PAD as f64,
            0.0,
        )
        .map_or(self.scroll.get(), |next| next as f32)
    }

    /// The stack that holds frame `id`.
    fn stack_of(&self, id: i64) -> Option<usize> {
        self.stacks
            .borrow()
            .iter()
            .position(|stack| stack.frames.iter().any(|frame| frame.id == id))
    }

    /// The stack the cursor is in.
    fn here(&self) -> Option<usize> {
        self.stack_of(self.selected.get())
    }

    fn lead_of(&self, index: usize) -> Option<i64> {
        self.stacks.borrow().get(index).map(|stack| stack.lead.id)
    }

    /// The one way the cursor moves: onto frame `id`, with its burst's drawer
    /// open or every drawer shut, the wall drawn once for both. A lone frame
    /// has no drawer. `announce` tells Review, which only follows the moves
    /// made here. False when no stack on the wall holds the frame.
    fn place(&self, id: i64, drawer: bool, how: Reveal, announce: bool) -> bool {
        let Some(index) = self.stack_of(id) else {
            return false;
        };
        let open = {
            let stacks = self.stacks.borrow();
            let stack = &stacks[index];
            (drawer && has_drawer(stack)).then(|| stack.key.clone())
        };
        let moved = self.selected.replace(id) != id;
        let relaid = self.expanded.replace(open.clone()) != open;
        self.draw_cursor(index, how, relaid);
        if announce && moved {
            if let Some(app) = self.app.upgrade() {
                app.global::<StacksState>()
                    .invoke_selected_changed(id as i32);
            }
        }
        true
    }

    /// Bring stack `index` into view and move the ring to it. The cards and
    /// the drawer are made again only when they changed.
    fn draw_cursor(&self, index: usize, how: Reveal, relaid: bool) {
        if self.hidden.get() {
            return;
        }
        if !self.on_screen() {
            self.publish_all();
            return;
        }
        let layout = self.layout();
        let max = (layout.height() as f32 - self.height.get()).max(0.0);
        self.max_scroll.set(max);
        let wanted = match how {
            Reveal::Least => self.scroll_target(&layout, index),
            Reveal::Peek => stacks::scroll_top_for_step(
                &layout,
                index,
                self.scroll.get() as f64,
                self.height.get() as f64,
                layout.row_h * PEEK as f64,
            )
            .map_or(self.scroll.get(), |next| next as f32),
        };
        self.scroll.set(wanted.clamp(0.0, max));
        self.publish_all();
        let window = stacks::visible_rows(
            &layout,
            self.scroll.get() as f64,
            self.height.get() as f64,
            1,
        );
        if relaid || self.cards_window.get() != window {
            self.refresh(&layout);
            return;
        }
        for slot in 0..self.cards.row_count() {
            let Some(mut card) = self.cards.row_data(slot) else {
                continue;
            };
            let on = card.index == index as i32;
            if card.selected != on {
                card.selected = on;
                self.cards.set_row_data(slot, card);
            }
        }
        self.position_strip(&layout);
        self.point_strip();
    }

    /// The drawer's ring on the cursor's frame.
    fn point_strip(&self) {
        let at = self
            .strip_ids
            .borrow()
            .iter()
            .position(|id| *id == self.selected.get());
        if let (Some(at), Some(app)) = (at, self.app.upgrade()) {
            app.global::<StacksState>().set_strip_selected(at as i32);
        }
    }

    /// Whether the drawer is open with the cursor on frame `id`: while frames
    /// are being walked, and for a frame its burst's cover does not show.
    fn wants_drawer(&self, id: i64) -> bool {
        self.walking.get()
            || self
                .stack_of(id)
                .and_then(|index| self.lead_of(index))
                .is_some_and(|lead| lead != id)
    }

    /// The cursor onto `id`, its burst opened when that is where the frame is.
    fn select(&self, id: i64) {
        self.column.set(None);
        self.place(id, self.wants_drawer(id), Reveal::Least, true);
    }

    /// Follow Review to frame `id` without announcing it: Review's selected
    /// frame is authoritative, and an announcement here would write this
    /// wall's id back over it. An open drawer goes along to the frame's burst,
    /// so a decision that moves on never leaves the last burst open behind it.
    /// Returns whether a shown stack holds `id`.
    pub fn sync_to_id(&self, id: i64) -> bool {
        let drawer = self.wants_drawer(id);
        if self.selected.get() == id && drawer == self.expanded_stack().is_some() {
            return self.stack_of(id).is_some();
        }
        self.column.set(None);
        self.place(id, drawer, Reveal::Peek, false)
    }

    /// Every drawer shut, with nothing drawn: what the wall shows is about to
    /// change (a filter, the group, the order).
    pub fn shut(&self) {
        self.walking.set(false);
        self.column.set(None);
        self.expanded.replace(None);
    }

    /// The cursor onto the cover of the card it is on, in view. Returns that
    /// frame, for Review to go to.
    pub fn show_cover(&self) -> Option<i64> {
        let lead = self.lead_of(self.here()?)?;
        self.place(lead, false, Reveal::Peek, false);
        Some(lead)
    }

    /// The frame id at the cursor, if a stack is current.
    pub fn selected_id(&self) -> Option<i64> {
        let id = self.selected.get();
        if id < 0 {
            None
        } else {
            Some(id)
        }
    }

    /// The open stack's place in the list, if it is a real burst.
    fn expanded_stack(&self) -> Option<usize> {
        let key = self.expanded.borrow();
        let key = key.as_ref()?;
        let stacks = self.stacks.borrow();
        stacks
            .iter()
            .position(|stack| &stack.key == key && has_drawer(stack))
    }

    /// A click on a card: a burst's drawer opens or shuts, a lone frame is
    /// selected.
    fn toggle(&self, index: i32) {
        let index = index.max(0) as usize;
        let Some(lead) = self.lead_of(index) else {
            return;
        };
        let open = has_drawer(&self.stacks.borrow()[index]) && self.expanded_stack() != Some(index);
        let id = if open && self.here() == Some(index) {
            self.selected.get()
        } else {
            lead
        };
        self.column.set(None);
        self.walking.set(open);
        self.place(id, open, Reveal::Least, true);
    }

    /// Left and right. Between cards: the one before or after, on along the
    /// rows. Inside a burst: the frame before or after in shooting order, and
    /// past either end the next burst opens in its turn, unless that is switched
    /// off. A held key stops at the burst's end, so it never runs off into the
    /// next.
    pub fn step(&self, delta: i32, held: bool) {
        self.column.set(None);
        let Some(index) = self.here() else {
            self.land(0);
            return;
        };
        if !self.walking.get() && self.expanded_stack().is_none() {
            let count = self.stacks.borrow().len() as i32;
            self.land(grid::step(index as i32, delta, 0, 1, count));
            return;
        }
        self.walking.set(true);
        let direction = if delta > 0 {
            Direction::Forward
        } else {
            Direction::Back
        };
        let on = !held
            && self
                .app
                .upgrade()
                .is_some_and(|app| app.global::<ReviewBodyState>().get_cross_stacks());
        let id = {
            let nav = self.nav.borrow();
            match navigation::step_in_stack(&nav, index, self.selected.get(), direction, on) {
                Some(StepTarget::Frame { id, .. }) => Some(id),
                Some(StepTarget::Stack { stack_index }) => {
                    navigation::edge_frame_id(&nav[stack_index], direction)
                }
                None => None,
            }
        };
        self.place(id.unwrap_or(self.selected.get()), true, Reveal::Peek, true);
    }

    /// Up and down: the card above or below in the same column. An open drawer
    /// sits between its card and the next row, so up shuts it onto its own
    /// cover, and down leaves it for the row under.
    pub fn row_step(&self, delta: i32) {
        let shut = self.expanded_stack().is_some();
        self.walking.set(false);
        let Some(index) = self.here() else {
            self.land(0);
            return;
        };
        if shut && delta < 0 {
            self.land(index as i32);
            return;
        }
        self.move_rows(index, delta);
    }

    /// Page Up and Page Down: as many rows as the window shows whole.
    pub fn page(&self, dir: i32) {
        self.walking.set(false);
        let Some(index) = self.here() else {
            self.land(0);
            return;
        };
        let rows = stacks::page_rows(&self.layout(), self.height.get() as f64) as i32;
        self.move_rows(index, dir * rows);
    }

    /// `rows` down (or up) from card `index`. The column is kept past a short
    /// last row: down to its end and up again comes back to the same card.
    fn move_rows(&self, index: usize, rows: i32) {
        let cols = self.layout().cols.max(1) as i32;
        let count = self.stacks.borrow().len() as i32;
        let column = self.column.get().unwrap_or(index % cols as usize);
        let last = grid::rows(count, cols) - 1;
        let row = (index as i32 / cols + rows).clamp(0, last.max(0));
        self.column.set(Some(column));
        self.land(grid::at(row, column as i32, cols, count));
    }

    /// Home and End: the first or last card, or frame of the open burst.
    pub fn jump(&self, end: bool) {
        self.column.set(None);
        let frame = self.expanded_stack().and_then(|index| {
            let stacks = self.stacks.borrow();
            let frames = &stacks[index].frames;
            if end { frames.last() } else { frames.first() }.map(|frame| frame.id)
        });
        match frame {
            Some(id) => {
                self.place(id, true, Reveal::Peek, true);
            }
            None => {
                self.walking.set(false);
                self.land(grid::end(end, self.stacks.borrow().len() as i32));
            }
        }
    }

    /// Tab and Shift+Tab: done with this burst. The next one opens when this
    /// one was.
    pub fn burst_step(&self, delta: i32) {
        self.column.set(None);
        self.walking
            .set(self.walking.get() || self.expanded_stack().is_some());
        let Some(index) = self.here() else {
            self.land(0);
            return;
        };
        let last = self.stacks.borrow().len() as i32 - 1;
        self.land((index as i32 + delta).clamp(0, last));
    }

    /// The cursor onto card `index`'s lead, its drawer open only while frames
    /// are being walked.
    fn land(&self, index: i32) {
        if let Some(lead) = self.lead_of(index.max(0) as usize) {
            self.place(lead, self.walking.get(), Reveal::Peek, true);
        }
    }

    /// Enter: a shut burst opens, anything else is one frame and goes to the
    /// loupe.
    pub fn enter(&self) {
        let Some(index) = self.here() else {
            return;
        };
        let shut = has_drawer(&self.stacks.borrow()[index]) && self.expanded_stack() != Some(index);
        let id = self.selected.get();
        if shut {
            self.walking.set(true);
            self.place(id, true, Reveal::Peek, true);
        } else if let Some(app) = self.app.upgrade() {
            crate::screens::review::open_in_loupe(&app, id);
        }
    }

    /// Escape: the drawer shuts onto its cover, or the key is the window's.
    fn escape(&self) {
        let open = self.expanded_stack();
        self.walking.set(false);
        if let Some(index) = open {
            self.column.set(None);
            self.land(index as i32);
        } else if let Some(app) = self.app.upgrade() {
            app.invoke_hotkey(
                slint::platform::Key::Escape.into(),
                false,
                false,
                false,
                false,
            );
        }
    }

    /// P / X on the selected frame. Inside Review the Review body answers:
    /// it marks its current frame (the visible stack's lead or drawer
    /// frame), records one undo step and advances the cursor.
    fn mark_selected(&self, keep: bool) {
        if self.review_mode.get() {
            self.review_verb(if keep { "keep" } else { "cull" }, 0);
            return;
        }
        self.decide(self.selected.get(), keep);
    }

    /// Hand a verb to the Review body over the shell's hotkey callback.
    fn review_verb(&self, name: &str, arg: i32) {
        if let Some(app) = self.app.upgrade() {
            app.global::<crate::Shell>().invoke_hotkey(name.into(), arg);
        }
    }

    /// The drawer's two bulk buttons: keep the focused frame and cull the rest,
    /// or cull every frame of the stack.
    fn stack_action(&self, keep: bool) {
        if self.review_mode.get() {
            self.review_verb(if keep { "stack-keep" } else { "stack-cull" }, 0);
            return;
        }
        let Some(index) = self.expanded.borrow().as_ref().and_then(|key| {
            self.stacks
                .borrow()
                .iter()
                .position(|stack| &stack.key == key)
        }) else {
            return;
        };
        let stack = self.stacks.borrow()[index].clone();
        let target = self.selected.get();
        for frame in &stack.frames {
            let kept = keep && frame.id == target;
            self.apply(frame.id, kept, !kept);
        }
        self.rebuild();
    }

    /// A decision pill on a card or the drawer's strip. Inside Review the
    /// Review body stores it, undo step and all, as it does a key's.
    fn decide(&self, id: i64, keep: bool) {
        if self.review_mode.get() {
            self.review_verb(if keep { "keep-frame" } else { "cull-frame" }, id as i32);
            return;
        }
        let frame = self
            .frames
            .borrow()
            .iter()
            .find(|frame| frame.id == id)
            .cloned();
        let Some(frame) = frame else {
            return;
        };
        // Clicking the segment that is already on clears that flag.
        let (picked, rejected) = if keep {
            (!(frame.picked != 0 && frame.rejected == 0), false)
        } else {
            (false, !(frame.rejected != 0 && frame.picked == 0))
        };
        self.apply(id, picked, rejected);
        self.rebuild();
    }

    fn decide_strip(&self, index: i32, keep: bool) {
        let id = self.strip_ids.borrow().get(index.max(0) as usize).copied();
        if let Some(id) = id {
            self.decide(id, keep);
        }
    }

    fn strip_frame(&self, index: i32) -> Option<i64> {
        self.strip_ids.borrow().get(index.max(0) as usize).copied()
    }

    /// A click on a frame of the open drawer.
    fn select_strip(&self, index: i32) {
        if let Some(id) = self.strip_frame(index) {
            self.walking.set(true);
            self.select(id);
        }
    }

    /// A double-click on a frame of the open drawer: the loupe opens on it.
    fn open_strip(&self, index: i32) {
        self.select_strip(index);
        if let Some(id) = self.strip_frame(index) {
            self.open_card(id);
        }
    }

    /// A double-click on a card: the loupe opens on the card's frame, a
    /// burst's lead or the lone frame itself.
    fn open_card(&self, id: i64) {
        self.select(id);
        if let Some(app) = self.app.upgrade() {
            crate::screens::review::open_in_loupe(&app, id);
        }
    }

    /// Take the suggested keeper of a card. Inside Review the Review body
    /// stores it as one undoable decision, as the strip would.
    fn pick(&self, id: i64) {
        if self.review_mode.get() {
            self.review_verb("pick-frame", id as i32);
            return;
        }
        self.apply(id, true, false);
        if let Some(exec) = &self.exec {
            if let Some(app) = self.app.upgrade() {
                let (action, args) = Api::mark_call(id, serde_json::json!({ "picked": true }));
                exec.call(&app, action, args, |_, _| {});
            }
        }
        self.rebuild();
    }

    /// The frame's flags in the model, the engine's mark off the UI thread, and
    /// the Thumb of its row moved to match.
    fn apply(&self, id: i64, picked: bool, rejected: bool) {
        {
            let mut frames = self.frames.borrow_mut();
            let frames = Rc::make_mut(&mut frames);
            if let Some(frame) = frames.iter_mut().find(|frame| frame.id == id) {
                frame.picked = picked as i64;
                frame.rejected = rejected as i64;
            }
        }
        {
            let mut rows = self.rows.borrow_mut();
            if let Some(row) = rows.get_mut(&id) {
                row.thumb.picked = picked;
                row.thumb.rejected = rejected;
                row.thumb.keeper = picked && !rejected;
                row.thumb.suggested = false;
                rows::refresh_state_with_palette(&mut row.thumb, self.palette.get());
            }
        }
        self.sync_facts();
        if let Some(exec) = &self.exec {
            if let Some(app) = self.app.upgrade() {
                let values = serde_json::json!({ "picked": picked, "rejected": rejected });
                let (action, args) = Api::mark_call(id, values);
                exec.call(&app, action, args, |_, _| {});
            }
        }
    }

    /// The facts map follows the frames' own picks and rejects.
    fn sync_facts(&self) {
        let mut facts = self.facts.borrow_mut();
        let facts = Rc::make_mut(&mut facts);
        let frames = self.frames.borrow();
        for frame in frames.iter() {
            if let Some(fact) = facts.get_mut(&frame.id) {
                fact.pick = frame.picked != 0;
            }
        }
    }

    /// The album changed under a decision made here: its cards are made again.
    fn rebuild(&self) {
        let made = {
            let (frames, facts) = (self.frames.borrow(), self.facts.borrow());
            build_all(&frames, &facts, &stacks::keeper_ids(&frames, &facts))
        };
        self.show_cards(Rc::new(made));
    }

    /// `made` are the cards now: the keepers and suggestions follow, and the
    /// drawer's stack if it still exists.
    fn show_cards(&self, made: Rc<Vec<Stack>>) {
        {
            let frames = self.frames.borrow();
            let facts = self.facts.borrow();
            let keepers = stacks::keeper_ids(&frames, &facts);
            *self.nav.borrow_mut() = nav_of(&made);
            *self.stacks.borrow_mut() = made;
            *self.suggestions.borrow_mut() = stacks::suggestion_sizes(&frames, &facts);
            *self.soft.borrow_mut() = stacks::soft_bursts(&frames, &facts);
            *self.ranks.borrow_mut() = review::burst_rank_map(&frames, &keepers, &facts);
            *self.keepers.borrow_mut() = keepers;
        }
        let expanded = self.expanded.borrow().clone();
        if let Some(key) = expanded {
            let kept = self.stacks.borrow().iter().any(|stack| stack.key == key);
            if !kept {
                *self.expanded.borrow_mut() = None;
            }
        }
        self.layout.borrow_mut().take();
        self.settle();
    }

    /// The least card width, from the Review toolbar's cell slider
    /// (React's `minW={cell}` at `Review.tsx:1356`).
    /// This grid is Review's stacked view: its decide verbs belong to the
    /// Review body (see `review_mode`).
    pub fn set_review_mode(&self, on: bool) {
        self.review_mode.set(on);
    }

    pub fn set_palette(&self, palette: conrod_view::side_filters::LabelPalette<'static>) {
        self.palette.set(palette);
    }

    pub fn set_min_w(&self, min_w: f32) {
        if (min_w - self.min_w.get()).abs() < 0.5 {
            return;
        }
        let anchor = self.anchor();
        self.min_w.set(min_w);
        self.layout.borrow_mut().take();
        self.settle_on(anchor);
    }

    /// Let go of the album's facts just before Review marks a photo, so that it
    /// need not copy them all to change one. [`Self::reload`] brings them back.
    pub fn let_go(&self) {
        self.facts.take();
    }

    /// Replace what the wall shows (a filter, a mark). The selection follows
    /// `keep` — Review's selected frame id — when it is still shown, else the
    /// first stack's lead. Quiet: no `selected-changed` is announced back over
    /// Review's selection.
    pub fn reload(&self, wall: Wall, keep: Option<i64>) {
        let frames = wall.frames;
        let same_album = {
            let prev = self.frames.borrow();
            if prev.is_empty() || frames.is_empty() {
                true
            } else {
                let prev_ids: HashSet<i64> = prev.iter().map(|f| f.id).collect();
                frames.iter().any(|f| prev_ids.contains(&f.id))
            }
        };
        if !same_album {
            self.shut();
            self.scroll.set(0.0);
            self.images.borrow_mut().clear();
            self.held.borrow_mut().clear();
            self.tries.borrow_mut().clear();
            self.retry_at.borrow_mut().clear();
        }
        self.frames.replace(frames);
        self.facts.replace(wall.facts);
        self.rows.replace(wall.rows);
        self.cars.replace(wall.cars);
        {
            let images = self.images.borrow();
            let mut gave_up = self.gave_up.borrow_mut();
            let mut rows = self.rows.borrow_mut();
            gave_up.retain(|id, path| !path.exists() && rows.contains_key(id));
            for id in gave_up.keys() {
                if let Some(row) = rows.get_mut(id) {
                    row.thumb.failed = true;
                }
            }
            self.asked
                .borrow_mut()
                .retain(|id, _| images.contains_key(id) || gave_up.contains_key(id));
        }
        let started = Instant::now();
        self.show_cards(wall.stacks);
        crate::ui_trace::span("stacks-rebuild", started, "review");
        let target = {
            let stacks = self.stacks.borrow();
            keep.filter(|id| {
                stacks
                    .iter()
                    .any(|stack| stack.frames.iter().any(|frame| frame.id == *id))
            })
            .or_else(|| stacks.first().map(|stack| stack.lead.id))
        };
        self.selected.set(target.unwrap_or(-1));
        // The open burst may have left the filter: a walk goes on where the
        // cursor went.
        if self.walking.get() && self.expanded_stack().is_none() {
            let here = self.here().map(|index| self.stacks.borrow()[index].clone());
            *self.expanded.borrow_mut() = here.filter(has_drawer).map(|stack| stack.key);
        }
        let started = Instant::now();
        self.settle();
        crate::ui_trace::span("stacks-settle", started, "review");
    }
}

/// Put `rows` in `model`, touching only the rows that changed: a row left
/// alone keeps its element, so the drawer's pictures do not blink at a mark.
fn fill<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    if model.row_count() != rows.len() {
        model.set_vec(rows);
        return;
    }
    for (at, row) in rows.into_iter().enumerate() {
        if model.row_data(at).as_ref() != Some(&row) {
            model.set_row_data(at, row);
        }
    }
}

/// Whether a card opens: more than one of its frames is on the wall. A burst
/// the filter left one frame of is that frame.
fn has_drawer(stack: &Stack) -> bool {
    stack.frames.len() > 1
}

fn build_all(
    frames: &[ReviewFrame],
    facts: &HashMap<i64, ReviewFrameFacts>,
    keepers: &HashSet<i64>,
) -> Vec<Stack> {
    stacks::build_stacks(frames, facts, keepers, frames, false)
}

fn nav_of(stacks: &[Stack]) -> Vec<NavStack> {
    stacks
        .iter()
        .map(|stack| {
            NavStack::new(
                &stack.key,
                &stack
                    .frames
                    .iter()
                    .map(|frame| frame.id)
                    .collect::<Vec<_>>(),
            )
        })
        .collect()
}

/// Install the stack grid over the review payload `engine` gives, wired to the
/// window. `state` is the command line's `--state` ("expanded" opens the first
/// real burst).
pub fn install(app: &App, engine: Option<Arc<dyn EngineApi>>, state: Option<&str>) {
    let review = engine
        .as_ref()
        .and_then(|engine| engine.review(0).ok())
        .unwrap_or_default();
    install_review(app, review, engine, state);
}

/// Install the grid over `review` and return its controller (the tests hold it
/// to see the layout and the selection).
pub fn install_review(
    app: &App,
    review: Review,
    engine: Option<Arc<dyn EngineApi>>,
    state: Option<&str>,
) -> Rc<StacksCtl> {
    install_review_parts(app, review, None, engine, state)
}

/// Install over a review whose facts, keepers and rows were already built
/// by Review's model, so the stack grid does not derive them a second time.
pub fn install_review_parts(
    app: &App,
    review: Review,
    precomputed: Option<(
        HashMap<i64, ReviewFrameFacts>,
        HashSet<i64>,
        HashMap<i64, Row>,
    )>,
    engine: Option<Arc<dyn EngineApi>>,
    state: Option<&str>,
) -> Rc<StacksCtl> {
    let ctl = StacksCtl::new(app, review, engine, state, precomputed);
    StacksCtl::wire(&ctl);
    let size = app.window().size().to_logical(app.window().scale_factor());
    // The grid's first width is the one the sheet itself reports: the window
    // less the scroll band and the 16 px kept on each side. A seed wider than
    // that is never corrected on a page the size of the window.
    let band = app.global::<crate::Theme>().get_scrollbar_band();
    ctl.resized((size.width - band - 2.0 * PAD).max(1.0), size.height - 40.0);
    ctl
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, SharedString};

    fn frame(id: i64, burst: i64, rating: f64) -> ReviewFrame {
        ReviewFrame {
            id,
            path: format!("/photos/IMG_{id:04}.CR3"),
            status: "done".into(),
            width: Some(6000),
            height: Some(4000),
            rating: Some(rating),
            burst_key: Some(burst),
            thumb_path: Some(format!("/thumbs/{id}.jpg")),
            ..ReviewFrame::default()
        }
    }

    /// Three bursts: a 4-frame, a 3-frame with the engine's pick, and a soft
    /// 2-frame, then a lone frame.
    fn review() -> Review {
        let mut picked = frame(6, 2, 0.9);
        picked.burst_pick = Some(1);
        Review {
            frames: vec![
                frame(1, 1, 0.9),
                frame(2, 1, 0.8),
                frame(3, 1, 0.7),
                frame(4, 1, 0.6),
                frame(5, 2, 0.8),
                picked,
                frame(7, 2, 0.7),
                frame(8, 3, 0.5),
                frame(9, 3, 0.4),
                frame(10, 0, 0.9),
            ],
            ..Review::default()
        }
    }

    /// The wall over `review`, as Review hands it one.
    fn reload(ctl: &StacksCtl, review: Review, keep: Option<i64>) {
        let facts = review::build_facts(&review);
        let keepers = stacks::keeper_ids(&review.frames, &facts);
        let rows = rows::from_review_with_facts(&review, &facts);
        let wall = Wall {
            stacks: Rc::new(build_all(&review.frames, &facts, &keepers)),
            cars: Rc::new(review::cars_of_bursts(&review.frames, &facts)),
            rows: rows.into_iter().map(|row| (row.id, row)).collect(),
            frames: Rc::new(review.frames),
            facts: Rc::new(facts),
        };
        ctl.reload(wall, keep);
    }

    fn grid() -> (App, Rc<StacksCtl>) {
        let app = window();
        app.global::<crate::AppState>()
            .set_page("stacks-demo".into());
        let ctl = install_review(&app, review(), None, None);
        (app, ctl)
    }

    fn note(ctl: &StacksCtl, at: usize) -> String {
        ctl.notes
            .row_data(at)
            .map(|s| s.to_string())
            .unwrap_or_default()
    }

    /// A measured frame carries its composition labels under its strip
    /// picture; a frame measured while its burst is open gains them on the
    /// next reload of the same album, without reopening the drawer.
    #[test]
    fn a_measured_frame_gives_the_burst_strip_its_composition_notes() {
        let app = window();
        app.global::<crate::AppState>()
            .set_page("stacks-demo".into());
        let mut measured = frame(1, 1, 0.9);
        measured.comp_placement = Some(0.82);
        measured.comp_mode = Some("thirds".into());
        measured.comp_balance_x = Some(0.05);
        measured.comp_balance_y = Some(-0.02);
        measured.comp_clutter = Some(0.2);
        measured.comp_symmetry = Some(0.8);
        measured.comp_lines = Some(2);

        let unmeasured = Review {
            frames: vec![frame(1, 1, 0.9), frame(2, 1, 0.8)],
            ..Review::default()
        };
        let ctl = install_review(&app, unmeasured, None, None);
        ctl.toggle(0);
        assert_eq!(note(&ctl, 0), "", "no measurement, no note yet");

        let measured_payload = Review {
            frames: vec![measured, frame(2, 1, 0.8)],
            ..Review::default()
        };
        reload(&ctl, measured_payload, Some(1));

        // The strip takes the first three labels past the clutter one.
        let first = note(&ctl, 0);
        assert!(first.contains("Thirds"), "placement in the note: {first}");
        assert!(first.contains("Balanced"), "balance in the note: {first}");
        assert!(first.contains("Symmetric"), "symmetry in the note: {first}");
        assert_eq!(note(&ctl, 1), "", "the unmeasured burstmate stays quiet");
    }

    #[test]
    fn a_picture_that_never_came_is_not_asked_for_at_every_mark() {
        let (_app, ctl) = grid();
        let id = ctl.selected.get();
        ctl.asked.borrow_mut().insert(id, 320);
        ctl.give_up_on(id);
        reload(&ctl, review(), Some(id));
        assert!(
            ctl.asked.borrow().contains_key(&id),
            "a mark leaves it alone"
        );
        assert!(
            ctl.rows.borrow()[&id].thumb.failed,
            "and the card still says so"
        );

        let file = std::env::temp_dir().join(format!("conrod-came-{}.jpg", std::process::id()));
        std::fs::write(&file, b"").unwrap();
        ctl.gave_up.borrow_mut().insert(id, file.clone());
        reload(&ctl, review(), Some(id));
        assert!(
            !ctl.gave_up.borrow().contains_key(&id),
            "once the file is there it is asked for"
        );
        assert!(!ctl.rows.borrow()[&id].thumb.failed);
        std::fs::remove_file(file).unwrap();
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

    #[test]
    fn the_wheel_moves_the_stack_wall_as_a_native_flickable_moves_its_content() {
        let app = window();
        app.window().set_size(slint::LogicalSize::new(900.0, 620.0));
        app.global::<crate::AppState>()
            .set_page("stacks-demo".into());
        let payload = Review {
            frames: (1..=800)
                .map(|id| frame(id, (id - 1) / 4 + 1, 0.9))
                .collect(),
            ..Review::default()
        };
        let ctl = install_review(&app, payload, None, None);
        let card = ctl.cards.row_data(0).unwrap();
        let position = LogicalPosition::new(card.x + 30.0, card.y + 70.0);
        let wheel = |delta_y| {
            app.window()
                .dispatch_event(WindowEvent::PointerMoved { position });
            app.window().dispatch_event(WindowEvent::PointerScrolled {
                position,
                delta_x: 0.0,
                delta_y,
            });
        };
        wheel(-600.0);
        for delta in [120.0, -120.0] {
            let before = ctl.scroll.get();
            wheel(delta);
            let content = before - ctl.scroll.get();
            let native = crate::testing::native_content_shift(delta);
            assert!(content != 0.0 && content.signum() == native.signum(),
                "a wheel of {delta} moved the wall's content {content}; a native Flickable moves {native}");
        }
    }

    fn double_click(app: &App, at: LogicalPosition) {
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position: at });
        for _ in 0..2 {
            app.window().dispatch_event(WindowEvent::PointerPressed {
                position: at,
                button: PointerEventButton::Left,
            });
            app.window().dispatch_event(WindowEvent::PointerReleased {
                position: at,
                button: PointerEventButton::Left,
            });
        }
    }

    fn lone_frames_grid() -> (App, Rc<StacksCtl>) {
        let app = window();
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 920.0));
        app.global::<crate::AppState>()
            .set_page("stacks-demo".into());
        let mut loose = frame(9, 0, 0.9);
        loose.burst_key = None;
        let payload = Review {
            frames: vec![frame(1, 1, 0.9), frame(2, 1, 0.8), frame(3, 1, 0.7), loose],
            ..Review::default()
        };
        let ctl = install_review(&app, payload, None, None);
        (app, ctl)
    }

    fn lone_card_centre(app: &App) -> LogicalPosition {
        use i_slint_backend_testing::ElementHandle;
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(1.0, 1.0),
        });
        // Every card is a ThumbCell; the frame with no burst is the one whose
        // name is its own file's (a burst's card is named for the burst).
        let cells: Vec<_> = ElementHandle::find_by_element_type_name(app, "ThumbCell")
            .filter(|cell| cell.accessible_label().as_deref() == Some("IMG_0009.CR3"))
            .collect();
        assert_eq!(
            cells.len(),
            1,
            "only the frame with no burst is a lone card"
        );
        let (at, size) = (cells[0].absolute_position(), cells[0].size());
        LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 3.0)
    }

    #[test]
    fn a_double_click_on_a_lone_card_opens_the_loupe_on_that_frame() {
        let (app, ctl) = lone_frames_grid();
        assert_eq!(
            app.global::<crate::Shell>().get_review_view().as_str(),
            "grid"
        );
        double_click(&app, lone_card_centre(&app));
        assert_eq!(
            app.global::<crate::Shell>().get_review_view().as_str(),
            "loupe"
        );
        assert_eq!(ctl.selected.get(), 9, "the loupe is on the lone frame");
    }

    #[test]
    fn enter_on_a_lone_card_opens_the_loupe_on_that_frame() {
        let (app, ctl) = lone_frames_grid();
        let centre = lone_card_centre(&app);
        // A single click selects the card and gives the grid the keys.
        app.window().dispatch_event(WindowEvent::PointerPressed {
            position: centre,
            button: PointerEventButton::Left,
        });
        app.window().dispatch_event(WindowEvent::PointerReleased {
            position: centre,
            button: PointerEventButton::Left,
        });
        assert_eq!(ctl.selected.get(), 9);
        assert_eq!(
            app.global::<crate::Shell>().get_review_view().as_str(),
            "grid"
        );
        press(&app, Key::Return);
        assert_eq!(
            app.global::<crate::Shell>().get_review_view().as_str(),
            "loupe"
        );
        assert_eq!(ctl.selected.get(), 9);
    }

    #[test]
    fn an_open_burst_that_leaves_the_wall_hands_the_walk_on_and_a_new_filter_shuts_it() {
        let (_app, ctl) = grid();
        ctl.toggle(0);
        assert_eq!(at(&ctl), (0, true));
        let mut narrowed = review();
        narrowed.frames.retain(|frame| frame.burst_key != Some(1));
        // A decision emptied the burst: the next one opens in its turn.
        reload(&ctl, narrowed, Some(5));
        assert_eq!((at(&ctl), ctl.selected.get()), ((0, true), 5));
        // A filter is a new wall: its bursts are shut, the cursor on a cover.
        ctl.shut();
        reload(&ctl, review(), Some(5));
        assert_eq!(at(&ctl), (1, false));
        assert_eq!(ctl.show_cover(), Some(6));
        assert_eq!((at(&ctl), ctl.selected.get()), ((1, false), 6));
    }

    #[test]
    fn a_hidden_wall_keeps_its_cursor_and_asks_for_nothing() {
        let payload = Review {
            frames: (1..=800)
                .map(|id| frame(id, (id - 1) / 4 + 1, 0.9))
                .collect(),
            ..Review::default()
        };
        let (_app, ctl) = wall(payload.clone(), 3);
        ctl.set_hidden(true);
        let (scroll, drawn) = (ctl.scroll.get(), ctl.card_refreshes.get());
        assert!(ctl.sync_to_id(701));
        ctl.set_min_w(150.0);
        assert_eq!(
            (ctl.scroll.get(), ctl.card_refreshes.get()),
            (scroll, drawn)
        );
        assert!(ctl.held.borrow().is_empty());
        ctl.set_hidden(false);
        reload(&ctl, payload, Some(701));
        ctl.show_cover();
        assert!(ctl.scroll.get() > 0.0, "back on screen, on its card");
    }

    #[test]
    fn a_fast_scroll_forgets_the_pictures_of_the_rows_it_passed() {
        let payload = Review {
            frames: (1..=800)
                .map(|id| frame(id, (id - 1) / 4 + 1, 0.9))
                .collect(),
            ..Review::default()
        };
        let (_app, ctl) = wall(payload, 3);
        assert!(ctl.asked.borrow().contains_key(&1));
        ctl.scroll_by(6000.0);
        let asked: HashSet<i64> = ctl.asked.borrow().keys().copied().collect();
        let shown: HashSet<i64> = ctl.card_at.borrow().keys().copied().collect();
        assert_eq!(asked, shown);
    }

    #[test]
    fn wheel_direction_and_pixel_scroll_keep_the_stack_scene_stable() {
        let app = window();
        app.window().set_size(slint::LogicalSize::new(900.0, 620.0));
        app.global::<crate::AppState>()
            .set_page("stacks-demo".into());
        let payload = Review {
            frames: (1..=800)
                .map(|id| frame(id, (id - 1) / 4 + 1, 0.9))
                .collect(),
            ..Review::default()
        };
        let ctl = install_review(&app, payload, None, None);
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(20.0, 70.0),
        });
        assert!(ctl.width.get() > 100.0 && ctl.height.get() > 100.0);
        assert!(ctl.max_scroll.get() > 500.0, "real scene must overflow");
        let card = ctl.cards.row_data(0).unwrap();
        let position = LogicalPosition::new(card.x + 30.0, card.y + 70.0);
        let wheel = |delta_y| {
            app.window().dispatch_event(WindowEvent::PointerScrolled {
                position,
                delta_x: 0.0,
                delta_y,
            })
        };
        wheel(-40.0);
        assert_eq!(ctl.scroll.get(), 40.0, "wheel down advances the wall");
        wheel(40.0);
        assert_eq!(ctl.scroll.get(), 0.0, "wheel up returns the wall");
        wheel(-120.0);
        assert_eq!(
            ctl.scroll.get(),
            120.0,
            "a notch moves at once, as the flat grid does"
        );
        wheel(120.0);
        assert_eq!(ctl.scroll.get(), 0.0);

        // After the overscan window settles, tiny wheel steps must only
        // translate existing cards, not recreate their models or pictures.
        wheel(-1.0);
        let refreshes = ctl.card_refreshes.get();
        let content_y = ctl.cards.row_data(0).unwrap().y;
        for _ in 0..20 {
            wheel(-1.0);
        }
        assert_eq!(ctl.card_refreshes.get(), refreshes);
        assert_eq!(ctl.cards.row_data(0).unwrap().y, content_y);
        assert_eq!(app.global::<StacksState>().get_scroll(), 21.0);

        ctl.scroll_by(800.0);
        assert!(
            ctl.card_refreshes.get() > refreshes,
            "a new window is populated"
        );
        assert!(
            ctl.cards.row_count() < 40,
            "only viewport cards are mounted"
        );
    }

    #[test]
    fn a_double_click_in_the_open_stack_opens_that_frame_in_the_loupe() {
        let (app, ctl) = grid();
        ctl.enter();
        app.global::<StacksState>().invoke_frame_opened(1);
        assert_eq!(
            app.global::<StacksState>().get_strip_selected(),
            1,
            "the frame the drawer opened is the strip's selection"
        );
        assert_eq!(
            app.global::<crate::Shell>().get_review_view().as_str(),
            "loupe",
            "opening a drawer frame moves Review to the loupe"
        );
    }

    #[test]
    fn the_window_holds_only_the_rows_that_touch_the_viewport() {
        let (_app, ctl) = grid();
        let layout = ctl.layout();
        let (first, last) = stacks::visible_rows(&layout, 0.0, ctl.height.get() as f64, 1);
        assert_eq!(first, 0);
        assert!(last <= layout.rows);
        assert!(last >= 1, "the first row is in view");
        // The card model is the window, not the whole album.
        assert!(ctl.cards.row_count() <= ctl.stacks.borrow().len());
    }

    #[test]
    fn the_open_drawer_sits_below_its_row_and_pushes_the_rows_below_it_down() {
        let (_app, ctl) = grid();
        let layout = ctl.layout();
        let top = layout.row_top(0) + layout.row_h + layout.gap;
        assert_eq!(layout.expanded_top, -1.0, "nothing is open yet");
        // Open the first stack: its drawer is inserted under row 0.
        ctl.toggle(0);
        let layout = ctl.layout();
        assert_eq!(layout.expanded_row, 0);
        assert!((layout.expanded_top - top).abs() < 0.5);
        assert!(
            layout.expanded_h > 0.0 && layout.row_top(1) >= top + layout.expanded_h,
            "row 1 moved down"
        );
    }

    #[test]
    fn the_expanded_stack_is_visible_in_the_minimum_review_pane_on_open_and_reopen() {
        let app = window();
        let burst = Review {
            frames: vec![frame(1, 1, 0.9), frame(2, 1, 0.8)],
            ..Review::default()
        };
        let ctl = install_review(&app, burst, None, None);
        let state = app.global::<StacksState>();
        // The grid's room in Review at 900x620 with its panes out; its only
        // row is also the last.
        ctl.resized(300.0, 332.0);
        for _ in 0..2 {
            assert_eq!(state.get_max_scroll(), 0.0);
            ctl.toggle(0);
            let (top, height) = (state.get_expanded_top(), state.get_expanded_height());
            assert!(state.get_expanded_shown());
            assert!(
                top >= 0.0 && top + height <= 332.0,
                "drawer at {top}, {height} tall"
            );
            let selected = state.get_strip_selected() as usize;
            let photo = state
                .get_strip()
                .row_data(selected)
                .expect("selected photo");
            assert_eq!(photo.id as i64, ctl.selected.get());
            let cover = state.get_cards().row_data(0).expect("overscan cover");
            assert!(
                (cover.y - state.get_scroll() + cover.height + GAP - state.get_expanded_top())
                    .abs()
                    < 0.5
            );
            ctl.escape();
            assert_eq!(state.get_scroll(), 0.0);
            assert_eq!(state.get_cards().row_data(0).unwrap().y, PAD);
        }
    }

    #[test]
    fn an_open_stack_stays_in_view_through_a_resize_and_out_of_the_way_of_a_scroll() {
        let app = window();
        let ctl = install_review(&app, review(), None, Some("expanded"));
        let state = app.global::<StacksState>();
        ctl.resized(840.0, 737.0);
        assert_eq!(state.get_scroll(), 0.0, "cover and drawer fit together");
        ctl.resized(300.0, 332.0);
        let (top, height) = (state.get_expanded_top(), state.get_expanded_height());
        assert!(
            top >= 0.0 && top + height <= 332.0,
            "drawer at {top}, {height} tall"
        );
        ctl.scroll_by(96.0);
        let scrolled = state.get_scroll();
        assert_eq!(state.get_expanded_top(), top - 96.0);
        ctl.settle();
        ctl.resized(300.0, 332.0);
        assert_eq!(state.get_scroll(), scrolled, "a refresh must not snap back");
        assert_eq!(state.get_expanded_top(), top - 96.0);
    }

    #[test]
    fn a_drawer_shows_its_whole_burst_when_it_can_and_never_smaller_than_the_cards() {
        let (_app, ctl) = grid();
        ctl.resized(1200.0, 900.0);
        let card = ctl.card_width(&ctl.layout());
        assert_eq!(ctl.drawer(card), (card, 0.0), "nothing is open");
        // Three frames across: larger than the cards, and all of them in view.
        ctl.toggle(1);
        let (width, height) = ctl.drawer(card);
        assert!(width > card, "{width} against a card of {card}");
        assert!(3.0 * width + 2.0 * DRAWER_GAP <= 1200.0 - 2.0 * DRAWER_PAD);
        // The cover stays in view above it.
        assert!(ctl.card_height(card) + GAP + height + 2.0 * PAD <= 900.0);
        // With no room for that, the frames keep the cards' size and scroll.
        ctl.resized(560.0, 900.0);
        let card = ctl.card_width(&ctl.layout());
        assert_eq!(ctl.drawer(card).0, card);
    }

    #[test]
    fn larger_cards_keep_the_open_stack_in_view() {
        let (app, ctl) = grid();
        let state = app.global::<StacksState>();
        ctl.resized(700.0, 640.0);
        ctl.toggle(0);
        ctl.set_min_w(330.0);
        let (top, height) = (state.get_expanded_top(), state.get_expanded_height());
        assert!(
            top >= 0.0 && top + height <= 640.0,
            "drawer at {top}, {height} tall"
        );
    }

    /// The wall in a window of its own, `cols` cards wide: a key lays the
    /// window out again, so a size told to the controller alone does not last.
    fn wall(payload: Review, cols: usize) -> (App, Rc<StacksCtl>) {
        let app = window();
        app.window().set_size(slint::LogicalSize::new(900.0, 620.0));
        app.global::<crate::AppState>()
            .set_page("stacks-demo".into());
        let ctl = install_review(&app, payload, None, None);
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(1.0, 1.0),
        });
        let across = cols as f32;
        ctl.set_min_w((ctl.width.get() - GAP * (across - 1.0)) / across - 1.0);
        assert_eq!(ctl.layout().cols, cols);
        (app, ctl)
    }

    /// The wall two cards wide: the first two bursts, and under them the third
    /// and the lone frame. The cursor is on the first.
    fn two_by_two() -> (App, Rc<StacksCtl>) {
        let (app, ctl) = wall(review(), 2);
        ctl.select(1);
        (app, ctl)
    }

    /// The card the cursor is on, and whether its drawer is open.
    fn at(ctl: &StacksCtl) -> (usize, bool) {
        (
            ctl.here().expect("the cursor is on the wall"),
            ctl.expanded_stack().is_some(),
        )
    }

    #[test]
    fn with_every_drawer_shut_the_arrows_move_between_the_cards_as_they_lie() {
        let (app, ctl) = two_by_two();
        press(&app, Key::RightArrow);
        assert_eq!(at(&ctl), (1, false), "the card to the right, still shut");
        assert_eq!(
            Some(ctl.selected.get()),
            ctl.lead_of(1),
            "on its cover's frame"
        );
        press(&app, Key::DownArrow);
        assert_eq!(at(&ctl), (3, false), "the card under it");
        press(&app, Key::LeftArrow);
        assert_eq!(at(&ctl), (2, false));
        press(&app, Key::LeftArrow);
        assert_eq!(at(&ctl), (1, false), "on along the row above");
        press(&app, Key::LeftArrow);
        press(&app, Key::UpArrow);
        assert_eq!(at(&ctl), (0, false), "no row above the first");
        press(&app, Key::End);
        assert_eq!(at(&ctl), (3, false));
        press(&app, Key::RightArrow);
        assert_eq!(at(&ctl), (3, false), "nothing after the last");
        press(&app, Key::Home);
        assert_eq!(at(&ctl), (0, false));
    }

    #[test]
    fn a_column_is_kept_past_a_short_last_row() {
        // Five bursts, three across: the last row has two.
        let payload = Review {
            frames: (1..=10).map(|id| frame(id, (id + 1) / 2, 0.9)).collect(),
            ..Review::default()
        };
        let (app, ctl) = wall(payload, 3);
        ctl.select(ctl.lead_of(2).unwrap());
        press(&app, Key::DownArrow);
        assert_eq!(at(&ctl).0, 4, "the last card, for want of one under this");
        press(&app, Key::UpArrow);
        assert_eq!(at(&ctl).0, 2, "back up the column it came down");
        // A step along the row is a new column.
        press(&app, Key::DownArrow);
        press(&app, Key::LeftArrow);
        press(&app, Key::UpArrow);
        assert_eq!(at(&ctl).0, 0);
    }

    #[test]
    fn enter_opens_a_burst_and_left_and_right_walk_its_frames_into_the_next() {
        let (app, ctl) = two_by_two();
        press(&app, Key::Return);
        assert_eq!((at(&ctl), ctl.selected.get()), ((0, true), 1));
        for id in [2, 3, 4] {
            press(&app, Key::RightArrow);
            assert_eq!(ctl.selected.get(), id);
        }
        press(&app, Key::RightArrow);
        assert_eq!(
            (at(&ctl), ctl.selected.get()),
            ((1, true), 5),
            "the next burst opens at its first frame"
        );
        press(&app, Key::LeftArrow);
        assert_eq!(
            (at(&ctl), ctl.selected.get()),
            ((0, true), 4),
            "and back into the last frame of this one"
        );
        press(&app, Key::Home);
        assert_eq!(
            (at(&ctl), ctl.selected.get()),
            ((0, true), 1),
            "Home is the burst's first frame"
        );
        press(&app, Key::End);
        assert_eq!((at(&ctl), ctl.selected.get()), ((0, true), 4));
    }

    #[test]
    fn a_walk_goes_on_across_a_lone_frame() {
        let (app, ctl) = two_by_two();
        ctl.select(9);
        press(&app, Key::RightArrow);
        assert_eq!(
            (at(&ctl), ctl.selected.get()),
            ((3, false), 10),
            "a lone frame has no drawer"
        );
        press(&app, Key::LeftArrow);
        assert_eq!(
            (at(&ctl), ctl.selected.get()),
            ((2, true), 9),
            "the burst beside it opens again"
        );
    }

    #[test]
    fn the_arrows_stay_in_the_burst_when_the_next_one_is_switched_off() {
        let (app, ctl) = two_by_two();
        app.global::<ReviewBodyState>().set_cross_stacks(false);
        press(&app, Key::Return);
        press(&app, Key::LeftArrow);
        assert_eq!((at(&ctl), ctl.selected.get()), ((0, true), 1));
        press(&app, Key::End);
        press(&app, Key::RightArrow);
        assert_eq!((at(&ctl), ctl.selected.get()), ((0, true), 4));
    }

    #[test]
    fn a_held_key_stops_at_the_end_of_a_burst() {
        let (app, ctl) = two_by_two();
        press(&app, Key::Return);
        press(&app, Key::End);
        let text: SharedString = Key::RightArrow.into();
        app.window()
            .dispatch_event(WindowEvent::KeyPressRepeated { text });
        assert_eq!(
            ctl.selected.get(),
            4,
            "a held key never runs off into the next"
        );
        press(&app, Key::RightArrow);
        assert_eq!(ctl.selected.get(), 5, "a press does");
    }

    #[test]
    fn up_shuts_a_drawer_onto_its_cover_and_down_leaves_it_for_the_row_below() {
        let (app, ctl) = two_by_two();
        press(&app, Key::Return);
        press(&app, Key::RightArrow);
        press(&app, Key::UpArrow);
        assert_eq!(
            (at(&ctl), ctl.selected.get()),
            ((0, false), 1),
            "back on the cover"
        );
        press(&app, Key::RightArrow);
        assert_eq!(at(&ctl), (1, false), "and between cards again");
        press(&app, Key::Return);
        press(&app, Key::DownArrow);
        assert_eq!(at(&ctl), (3, false), "the row under the drawer");
        press(&app, Key::UpArrow);
        press(&app, Key::Return);
        press(&app, Key::Escape);
        assert_eq!(
            (at(&ctl), ctl.selected.get()),
            ((1, false), 6),
            "Escape is on the cover too"
        );
    }

    #[test]
    fn tab_goes_to_the_next_burst_and_opens_it_when_this_one_was() {
        let (app, ctl) = two_by_two();
        press(&app, Key::Tab);
        assert_eq!(
            (at(&ctl), ctl.selected.get()),
            ((1, false), 6),
            "on its lead"
        );
        press_shifted(&app, Key::Tab);
        assert_eq!(at(&ctl), (0, false));
        press(&app, Key::Return);
        press(&app, Key::Tab);
        assert_eq!((at(&ctl), ctl.selected.get()), ((1, true), 6));
    }

    #[test]
    fn a_drawer_the_wall_opened_by_itself_shuts_when_review_moves_on() {
        let (app, ctl) = two_by_two();
        // Review goes to a frame the cover does not show: the drawer does.
        assert!(ctl.sync_to_id(3));
        assert_eq!(at(&ctl), (0, true));
        // On to the next burst's cover: nobody asked for a drawer there.
        ctl.sync_to_id(6);
        assert_eq!(at(&ctl), (1, false));
        // Opened by hand, the drawer goes along.
        press(&app, Key::Return);
        ctl.sync_to_id(8);
        assert_eq!(at(&ctl), (2, true));
    }

    #[test]
    fn a_step_shows_a_part_of_the_row_after_the_next() {
        let payload = Review {
            frames: (1..=80).map(|id| frame(id, (id + 1) / 2, 0.9)).collect(),
            ..Review::default()
        };
        let (app, ctl) = wall(payload, 3);
        let tall = ctl.height.get();
        ctl.select(1);
        for _ in 0..6 {
            press(&app, Key::DownArrow);
        }
        let layout = ctl.layout();
        let row = ctl.here().unwrap() / layout.cols;
        let below = ctl.scroll.get() + tall - (layout.row_top(row) + layout.row_h) as f32;
        assert!(
            below > layout.gap as f32 + 20.0,
            "{below} px of the next row show"
        );
        assert_eq!(
            ctl.card_width(&layout),
            ctl.cards.row_data(0).unwrap().width
        );
        // A page is the rows in view, less the one the eye was on.
        let before = ctl.here().unwrap();
        press(&app, Key::PageDown);
        let rows = stacks::page_rows(&layout, tall as f64);
        assert_eq!(ctl.here().unwrap(), before + rows * layout.cols);
    }

    #[test]
    fn keep_this_cull_rest_marks_the_focused_frame_and_its_burst() {
        let (_app, ctl) = grid();
        ctl.select(1);
        ctl.toggle(0);
        ctl.select_strip(1);
        let target = ctl.selected.get();
        ctl.stack_action(true);
        let frames = ctl.frames.borrow();
        for frame in frames.iter().filter(|frame| frame.burst_key == Some(1)) {
            if frame.id == target {
                assert_eq!(frame.picked, 1, "the focused frame is kept");
                assert_eq!(frame.rejected, 0);
            } else {
                assert_eq!(frame.rejected, 1, "the rest are culled");
            }
        }
    }

    #[test]
    fn the_suggested_keeper_is_picked_from_the_card() {
        let (_app, ctl) = grid();
        let suggested = ctl
            .stacks
            .borrow()
            .iter()
            .flat_map(|stack| stack.keepers.iter())
            .find(|frame| frame.picked == 0)
            .map(|frame| frame.id)
            .expect("a suggestion");
        ctl.pick(suggested);
        let frames = ctl.frames.borrow();
        assert_eq!(
            frames
                .iter()
                .find(|frame| frame.id == suggested)
                .unwrap()
                .picked,
            1
        );
    }

    #[test]
    fn a_scroll_moves_the_window_and_the_band_reads_it() {
        // Enough bursts that the grid is taller than the window.
        let app = window();
        app.global::<crate::AppState>()
            .set_page("stacks-demo".into());
        let frames: Vec<ReviewFrame> = (1..=400)
            .map(|i| frame(i, (i - 1) / 4, 0.5 + (i % 4) as f64 / 10.0))
            .collect();
        let ctl = install_review(
            &app,
            Review {
                frames,
                ..Review::default()
            },
            None,
            None,
        );
        assert_eq!(ctl.scroll.get(), 0.0);
        ctl.scroll_by(300.0);
        assert!(ctl.scroll.get() > 0.0);
        assert_eq!(
            ctl.app
                .upgrade()
                .unwrap()
                .global::<StacksState>()
                .get_scroll(),
            ctl.scroll.get()
        );
    }

    #[test]
    fn a_card_click_selects_and_a_second_click_closes_the_drawer() {
        let (_app, ctl) = grid();
        ctl.toggle(0);
        assert_eq!(ctl.expanded.borrow().as_deref(), Some("b1"));
        ctl.toggle(0);
        assert_eq!(ctl.expanded.borrow().as_deref(), None);
    }

    #[test]
    fn a_singleton_card_is_a_frame_and_never_opens_a_drawer() {
        let (_app, ctl) = grid();
        let at = ctl
            .stacks
            .borrow()
            .iter()
            .position(stacks::is_singleton)
            .expect("a lone frame");
        ctl.toggle(at as i32);
        assert_eq!(ctl.expanded.borrow().as_deref(), None);
    }

    #[test]
    fn a_click_on_a_strip_frame_selects_it() {
        let (_app, ctl) = grid();
        ctl.select(1);
        ctl.toggle(0);
        ctl.select_strip(2);
        assert_eq!(
            ctl.selected.get(),
            ctl.strip_ids.borrow()[2],
            "the strip's frame is the selection"
        );
    }

    #[test]
    fn the_selected_burst_cell_is_inside_the_strip_after_open_resize_and_reopen() {
        use i_slint_backend_testing::ElementHandle;
        let (app, ctl) = grid();
        let state = app.global::<StacksState>();
        let settle = || {
            app.window().dispatch_event(WindowEvent::PointerMoved {
                position: LogicalPosition::new(0.0, 0.0),
            });
        };
        let check_last = || {
            settle();
            assert_eq!(state.get_strip_selected(), 3);
            let strip = ElementHandle::find_by_accessible_label(
                &app,
                "Photos of this burst, in shooting order",
            )
            .next()
            .expect("open strip");
            let frame = ElementHandle::find_by_accessible_label(&app, "Frame 4")
                .next()
                .expect("the selected cell must be visible");
            let left = strip.absolute_position().x;
            let right = left + strip.size().width;
            let x = frame.absolute_position().x;
            let w = frame.size().width;
            assert!(w > 0.0);
            assert!(
                x >= left - 0.5 && x + w <= right + 0.5,
                "selected cell {x}..{} outside strip {left}..{right}",
                x + w
            );
        };

        ctl.toggle(0);
        ctl.select_strip(3);
        settle();
        app.window().set_size(slint::LogicalSize::new(900.0, 620.0));
        check_last();
        ctl.escape();
        settle();
        // The strip fills again with the cursor on its last frame at once: a
        // handler watching only the index would leave the first cell shown.
        ctl.sync_to_id(4);
        check_last();
    }

    #[test]
    fn review_thumbnail_slider_resizes_the_selected_burst_photo_at_each_window_size() {
        use crate::screens::{review as body, review_top};
        use crate::{AppState, ReviewTopState, Shell};
        use i_slint_backend_testing::ElementHandle;
        use slint::LogicalSize;

        let app = window();
        let shell = app.global::<Shell>();
        shell.set_side_live(true);
        shell.set_insp_live(true);
        shell.set_review_view("grid".into());
        app.global::<AppState>().set_page("review".into());
        let resize = |width, height| {
            app.window().set_size(LogicalSize::new(width, height));
            app.window().dispatch_event(WindowEvent::PointerMoved {
                position: LogicalPosition::new(0.0, 0.0),
            });
        };
        resize(2560.0, 1396.0);
        let engine = crate::bridge::mock::Mock::new(Some(12), "review");
        let _top = review_top::install_for_test(
            &app,
            engine.clone(),
            serde_json::json!({"id": 1, "status": "done"}),
            serde_json::json!({}),
            None,
        );
        let _body = body::install_for_test(&app, engine, 1);
        let state = app.global::<StacksState>();
        let burst = state
            .get_cards()
            .iter()
            .find(|card| !card.singleton)
            .expect("a multi-frame burst");
        state.invoke_card_toggled(burst.index);
        let selected = state.get_selected_id();
        let sizes = [(2560.0, 1396.0), (1440.0, 920.0), (900.0, 620.0)];
        for step in [1, 2, 3] {
            // Drive the grid foot bar's slider track at the wide size, then
            // check the same selection at each narrower size.
            resize(2560.0, 1396.0);
            let slider = ElementHandle::find_by_accessible_label(&app, "Thumbnail size")
                .next()
                .expect("the foot bar's size slider");
            let at = slider.absolute_position();
            let size = slider.size();
            let position = LogicalPosition::new(
                at.x + size.width * step as f32 / 4.0,
                at.y + size.height / 2.0,
            );
            let button = PointerEventButton::Left;
            for event in [
                WindowEvent::PointerMoved { position },
                WindowEvent::PointerPressed { position, button },
                WindowEvent::PointerReleased { position, button },
            ] {
                app.window().dispatch_event(event);
            }
            assert_eq!(
                app.global::<ReviewTopState>().get_cell().round() as i32,
                step
            );
            for (width, height) in sizes {
                resize(width, height);
                assert_eq!(state.get_selected_id(), selected);
                let strip = ElementHandle::find_by_accessible_label(
                    &app,
                    "Photos of this burst, in shooting order",
                )
                .next()
                .expect("open burst");
                let index = state.get_strip_selected() as usize;
                assert_eq!(state.get_strip().row_data(index).unwrap().id, selected);
                let label = format!("Frame {}", index + 1);
                let photo = ElementHandle::find_by_accessible_label(&app, &label)
                    .next()
                    .expect("selected burst photo");
                let x = photo.absolute_position().x - strip.absolute_position().x;
                let w = photo.size().width;
                assert!(
                    x >= -0.5 && x + w <= strip.size().width + 0.5,
                    "{width}: clipped {label}"
                );
                let card = state.get_card_width().min(strip.size().width);
                assert!(
                    w + 1.0 >= card && w <= card * ENLARGE + 1.0,
                    "{width}: step {step}, {w} against a card of {card}"
                );
            }
        }
    }

    #[test]
    fn an_empty_album_draws_no_cards() {
        let app = window();
        app.global::<crate::AppState>()
            .set_page("stacks-demo".into());
        let ctl = install_review(&app, Review::default(), None, None);
        assert_eq!(ctl.stacks.borrow().len(), 0);
        assert_eq!(ctl.cards.row_count(), 0);
    }

    #[test]
    fn a_click_on_a_card_toggles_through_the_slint_surface() {
        let (app, ctl) = grid();
        let card = ctl.cards.row_data(0).unwrap();
        // The cards sit inside the sheet's 16 px side margin.
        let x = card.x + 16.0 + 10.0;
        let y = card.y + 10.0 + 40.0;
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
        assert_eq!(ctl.expanded.borrow().as_deref(), Some("b1"));
    }
    #[test]
    fn inside_review_the_stacks_decide_verbs_belong_to_the_body() {
        let (app, ctl) = grid();
        ctl.set_review_mode(true);
        let verbs: Rc<std::cell::RefCell<Vec<(String, i32)>>> =
            Rc::new(std::cell::RefCell::new(Vec::new()));
        let recorded = verbs.clone();
        app.global::<crate::Shell>()
            .on_hotkey(move |name, arg| recorded.borrow_mut().push((name.to_string(), arg)));
        app.global::<StacksState>().invoke_mark(true);
        app.global::<StacksState>().invoke_mark(false);
        app.global::<StacksState>().invoke_stack_action(true);
        app.global::<StacksState>().invoke_picked(6);
        app.global::<StacksState>().invoke_decided(10, false);
        ctl.toggle(0);
        app.global::<StacksState>().invoke_strip_decided(1, true);
        assert_eq!(
            *verbs.borrow(),
            vec![
                ("keep".to_string(), 0),
                ("cull".to_string(), 0),
                ("stack-keep".to_string(), 0),
                ("pick-frame".to_string(), 6),
                ("cull-frame".to_string(), 10),
                ("keep-frame".to_string(), 2),
            ],
            "P/X, the drawer bulk, the suggestion and the pills go to the Review body"
        );
    }

    #[test]
    fn a_key_the_stacks_reject_reaches_the_window_hotkeys() {
        let (app, _ctl) = grid();
        let seen: Rc<std::cell::RefCell<Vec<String>>> =
            Rc::new(std::cell::RefCell::new(Vec::new()));
        let recorded = seen.clone();
        app.on_hotkey(move |text, _, _, _, _| recorded.borrow_mut().push(text.to_string()));
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: "3".into() });
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text: "3".into() });
        assert_eq!(*seen.borrow(), vec!["3"]);
    }

    #[test]
    fn stack_cards_carry_accessible_labels() {
        use slint::Model;
        let (app, _ctl) = grid();
        let cards = app.global::<StacksState>().get_cards();
        let card = cards.row_data(0).expect("a card in the window");
        let mut label = card.title.to_string();
        if !card.subtitle.is_empty() {
            label.push_str(" · ");
            label.push_str(&card.subtitle);
        }
        if !card.count_text.is_empty() {
            label.push_str(" · ");
            label.push_str(&card.count_text);
        }
        assert!(
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, &label).count()
                >= 1,
            "the first card is found by its label {label:?}"
        );
    }

    #[test]
    fn a_programmatic_cursor_sync_does_not_announce_back() {
        // Review's selected frame is authoritative: syncing this
        // (possibly hidden) grid to it must not announce a new selection.
        let (app, ctl) = grid();
        let seen: Rc<std::cell::RefCell<Vec<i32>>> = Rc::new(std::cell::RefCell::new(Vec::new()));
        let recorded = seen.clone();
        app.global::<StacksState>()
            .on_selected_changed(move |id| recorded.borrow_mut().push(id));

        assert!(ctl.sync_to_id(6));
        assert!(seen.borrow().is_empty(), "sync_to_id stays quiet");
        assert_eq!(ctl.selected_id(), Some(6));
        assert_eq!(app.global::<StacksState>().get_selected_id(), 6);

        reload(&ctl, review(), Some(2));
        assert!(seen.borrow().is_empty(), "reload stays quiet");
        assert_eq!(ctl.selected_id(), Some(2), "reload follows Review's id");

        // A key's step is the user's, and is announced: to the next card, for
        // the drawer here is the wall's own doing.
        ctl.toggle(0);
        ctl.toggle(0);
        seen.borrow_mut().clear();
        ctl.step(1, false);
        assert_eq!(*seen.borrow(), vec![6]);
        assert_eq!(ctl.selected_id(), Some(6));
    }
}
