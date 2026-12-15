//! The stack grid's controller (`--page stacks-demo`): the burst stacks, the
//! window of cards, the open stack's drawer and strip, and the keys.
//!
//! `ui/panel/stack-grid.slint` draws what this fills: the cards of the virtual
//! stack grid, placed by `conrod_view::stacks`, the expanded drawer under its
//! row, and the burst strip in shooting order. Every React rule of the stacks
//! view lives here: the keeper concept (`keepers_of`), the engine's suggestion
//! (`suggestion_sizes`), the soft bursts, the cross-stack arrows
//! (`conrod_view::navigation`), Tab between bursts, Enter to expand, Escape to
//! close, and B / Shift+B for the drawer's two bulk actions.
//!
//! Thumbnails come from [`ThumbService`]: the cards in the window first, the
//! open strip behind them. Delivery runs on the decoder threads, crosses a
//! channel and lands on the event loop in the controller's timer.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use conrod_view::composition::{
    composition_labels, pan_comparison, relative_cleaner, stack_clutter,
};
use conrod_view::decisions::low_star_badge;
use conrod_view::i18n::{t, tx};
use conrod_view::navigation::{self, Direction, NavStack, StepTarget};
use conrod_view::review::{self, ReviewFrameFacts};
use conrod_view::stacks::{self, SoftBurst, Stack, StackLayout, StackLayoutParams};
use conrod_view::types::{Review, ReviewFrame};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};

use crate::bridge::api::Api;
use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::images::thumbs::{ThumbEvent, ThumbService, ThumbSettings, MARGIN, VISIBLE};
use crate::images::Pending;
use crate::models::rows::{self, Row};
use crate::{App, FilmFrame, StackCardData, StacksState};

/// The card grid's own numbers, React's `StackGrid.tsx:17`.
const PAD: f32 = 16.0;
const GAP: f32 = 16.0;
const MIN_W: f32 = 230.0;
const LAYER_INSET: f32 = 8.0;
const CAPTION_H: f32 = 38.0;
/// The drawer's floor; its content can want more.
const EXPANDED_H: f32 = 320.0;

/// How often the controller looks for landed pictures.
const TICK: Duration = Duration::from_millis(16);
/// How long a thumbnail waits for its file to appear before asking again:
/// the mock album paints its JPEGs in the background.
const RETRY: Duration = Duration::from_millis(250);
/// How many tries a thumbnail gets, a few seconds' worth.
const TRIES: u32 = 40;

/// One layout's inputs: the cache key of [`StackLayout`].
type LayoutKey = (u32, i32, i32, u32, u32);

/// The stack grid's state, shared by the Slint callbacks and the timer.
pub struct StacksCtl {
    app: slint::Weak<App>,
    frames: RefCell<Vec<ReviewFrame>>,
    facts: RefCell<HashMap<i64, ReviewFrameFacts>>,
    stacks: RefCell<Vec<Stack>>,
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
    expanded_height: Cell<f32>,
    /// The least card width: the toolbar cell size on Review (React's
    /// `minW={cell}`), the component's own 230 px on the demo page.
    min_w: Cell<f32>,
    width: Cell<f32>,
    height: Cell<f32>,
    scroll: Cell<f32>,
    max_scroll: Cell<f32>,
    layout: RefCell<Option<(LayoutKey, Rc<StackLayout>)>>,
    cards: Rc<VecModel<StackCardData>>,
    strip: Rc<VecModel<FilmFrame>>,
    notes: Rc<VecModel<slint::SharedString>>,
    thumbs: Arc<ThumbService>,
    events: crossbeam_channel::Receiver<ThumbEvent>,
    /// The decode tickets of frames waiting for a picture.
    held: RefCell<HashMap<i64, Pending>>,
    /// What was asked for already: a rebuild asks only for the new.
    asked: RefCell<HashSet<i64>>,
    tries: RefCell<HashMap<i64, u32>>,
    retry_at: RefCell<HashMap<i64, Instant>>,
    generation: Cell<u64>,
    exec: Option<Exec>,
    timer: slint::Timer,
    /// Mounted inside Review (not the demo page): keep/cull verbs go to the
    /// Review body, which owns the strip, the undo step and the advance, so
    /// P/X act on the visible stack through the one model.
    review_mode: Cell<bool>,
}

impl StacksCtl {
    fn new(
        app: &App,
        review: Review,
        engine: Option<Arc<dyn EngineApi>>,
        state: Option<&str>,
    ) -> Rc<StacksCtl> {
        let facts = review::build_facts(&review);
        let rows = rows::from_review(&review);
        let by_id: HashMap<i64, Row> = rows.iter().map(|row| (row.id, row.clone())).collect();
        let frames = review.frames.clone();
        let keepers = stacks::keeper_ids(&frames, &facts);
        let nav = nav_of(&build_all(&frames, &facts, &keepers));
        let burst_stacks = build_all(&frames, &facts, &keepers);
        let suggestions = stacks::suggestion_sizes(&frames, &facts);
        let soft = stacks::soft_bursts(&frames, &facts);
        let ranks = review::burst_rank_map(&frames, &keepers);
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
            frames: RefCell::new(frames),
            facts: RefCell::new(facts),
            stacks: RefCell::new(burst_stacks),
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
            expanded: RefCell::new(expanded),
            expanded_height: Cell::new(EXPANDED_H),
            min_w: Cell::new(MIN_W),
            width: Cell::new(0.0),
            height: Cell::new(0.0),
            scroll: Cell::new(0.0),
            max_scroll: Cell::new(0.0),
            layout: RefCell::new(None),
            cards,
            strip,
            notes,
            thumbs,
            events,
            held: RefCell::new(HashMap::new()),
            asked: RefCell::new(HashSet::new()),
            tries: RefCell::new(HashMap::new()),
            retry_at: RefCell::new(HashMap::new()),
            generation: Cell::new(0),
            exec: engine.map(Exec::new),
            timer: slint::Timer::default(),
            review_mode: Cell::new(false),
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
        state.on_bar_length(|height, far| conrod_view::grid::bar_length(height, far));
        state.on_bar_offset(|height, far, at| conrod_view::grid::bar_offset(height, far, at));
        state.on_bar_drag(|height, far, from, by| {
            conrod_view::grid::bar_drag(height, far, from, by)
        });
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
            state.on_card_toggled(move |index| ctl.toggle(index));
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
            state.on_burst_step(move |delta| ctl.burst_step(delta));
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
        {
            let ctl = ctl.clone();
            state.on_expanded_measured(move |height| ctl.expanded_measured(height));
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
                ctl.drain();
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
        state.set_strip_item_width(card_width - LAYER_INSET);
    }

    fn card_width(&self, layout: &StackLayout) -> f32 {
        let cols = layout.cols.max(1) as f32;
        (self.width.get() - GAP * (cols - 1.0)) / cols
    }

    fn card_height(&self, width: f32) -> f32 {
        (((width - LAYER_INSET) * 2.0) / 3.0).round() + 9.0 + CAPTION_H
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
        let expanded_h = self.expanded_height.get();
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
        self.width.set(width);
        self.height.set(height);
        self.settle_at(self.expanded_stack());
    }

    /// Recompute the layout from the current scroll, and draw it.
    fn settle(&self) {
        self.settle_at(None);
    }

    // Only explicit navigation or a geometry change should reveal a stack.
    // Ordinary model refreshes keep the user's scroll position.
    fn settle_at(&self, target: Option<usize>) {
        if self.width.get() <= 0.0 || self.height.get() <= 0.0 {
            return;
        }
        let layout = self.layout();
        let max = (layout.height() as f32 - self.height.get()).max(0.0);
        self.max_scroll.set(max);
        let scroll = target.map_or(self.scroll.get(), |index| self.scroll_target(&layout, index));
        self.scroll.set(scroll.clamp(0.0, max));
        self.publish_all();
        self.refresh(&layout);
    }

    /// Lay the window out afresh: the cards it holds, their pictures and the
    /// open strip's.
    fn refresh(&self, layout: &StackLayout) {
        let (first, last) = stacks::visible_rows(
            layout,
            self.scroll.get() as f64,
            self.height.get() as f64,
            1,
        );
        let count = self.stacks.borrow().len();
        let card_width = self.card_width(layout);
        let card_height = self.card_height(card_width);
        let grids = self.stacks.borrow().clone();
        let mut cards = Vec::new();
        let mut at = HashMap::new();
        for i in first * layout.cols..(last * layout.cols).min(count) {
            let col = i % layout.cols;
            let row = i / layout.cols;
            let card = self.card(&grids[i], i, layout, col, row, card_width, card_height);
            at.insert(grids[i].lead.id, cards.len());
            cards.push(card);
        }
        self.cards.set_vec(cards);
        *self.card_at.borrow_mut() = at;
        // The pictures of the cards in the window, then the strip behind them.
        for stack in &grids[(first * layout.cols).min(count)..(last * layout.cols).min(count)] {
            self.request_thumb(stack.lead.id, card_width, VISIBLE);
        }
        self.request_strip(layout);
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
            x: (col as f32 * (width + GAP)).into(),
            // The sheet clips its children; it does not translate them.
            y: (layout.row_top(row) as f32 - self.scroll.get()).into(),
            width: width.into(),
            height: height.into(),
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
                    "Culled {culled}/{count}",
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

    /// React's `describe`: the vehicle (or the file's name) and the photos line.
    fn title_of(&self, stack: &Stack) -> String {
        let rows = self.rows.borrow();
        let chips = rows.get(&stack.lead.id).map(|row| &row.thumb.chips);
        chips
            .and_then(|chips| {
                if !chips.vehicle.is_empty() {
                    Some(chips.vehicle.to_string())
                } else if !chips.plate.is_empty() {
                    Some(chips.plate.to_string())
                } else if !chips.number.is_empty() {
                    Some(format!("#{}", chips.number))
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
            if !chips.plate.is_empty() {
                words.push_str(&format!(" · {}", chips.plate));
            }
            if !chips.number.is_empty() {
                words.push_str(&format!(" · #{}", chips.number));
            }
            if !chips.team.is_empty() {
                words.push_str(&format!(" · {}", chips.team));
            }
        }
        words
    }

    /// A frame is set aside by a hand reject or the engine's cull.
    fn culled(&self, frame: &ReviewFrame) -> bool {
        frame.rejected != 0
            || self
                .facts
                .borrow()
                .get(&frame.id)
                .is_some_and(|facts| facts.cull.is_some())
    }

    /// The open stack's drawer and strip.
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
            return;
        };
        // Only when the strip is in view (200 px of grace, as React).
        let top = layout.expanded_top as f32 - self.scroll.get();
        state.set_expanded_top(top);
        let grace = 200.0;
        if top + self.expanded_height.get() <= -grace || top >= self.height.get() + grace {
            state.set_expanded_shown(false);
            return;
        }
        let stack = self.stacks.borrow()[index].clone();
        let clutter = stack_clutter(Some(&stack.frames));
        let cleanest = if clutter.cleanest_ids.is_empty() {
            None
        } else {
            pan_comparison(Some(&stack.frames)).map(|(id, _)| id)
        };
        let keepers = self.keepers.borrow().clone();
        let ranks = self.ranks.borrow().clone();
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
            frames.push(FilmFrame {
                id: frame.id as i32,
                name: review::filename(&frame.path).into(),
                image: images.get(&frame.id).cloned().unwrap_or_default(),
                kept: keepers.contains(&frame.id),
                picked: frame.picked != 0,
                culled: self.culled(frame),
                stars: review::frame_stars(frame) as i32,
                rank: ranks.get(&frame.id).copied().unwrap_or(0) as i32,
            });
            notes.push(words.join(" · ").into());
        }
        self.strip_ids.borrow_mut().clone_from(&ids);
        self.strip.set_vec(frames);
        self.notes.set_vec(notes);
        let selected = ids
            .iter()
            .position(|id| *id == self.selected.get())
            .unwrap_or(0);
        state.set_strip_selected(selected as i32);
        for id in &ids {
            self.request_thumb(*id, self.card_width(layout) - LAYER_INSET, MARGIN);
        }
        state.set_expanded_shown(true);
    }

    /// Ask for a frame's picture unless it has one, failed, or waits.
    fn request_thumb(&self, id: i64, width: f32, priority: u8) {
        if self.images.borrow().contains_key(&id) || self.held.borrow().contains_key(&id) {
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
        if !self.asked.borrow_mut().insert(id) {
            return;
        }
        self.held.borrow_mut().insert(id, Pending::new());
        self.thumbs.request(
            id,
            path,
            conrod_view::grid::render_size(width),
            priority,
            self.generation.get(),
        );
    }

    /// Take what the decoders have left, and retry the files not written yet.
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
                if let Some(&at) = self.card_at.borrow().get(&id) {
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
                // A model row's nested image update does not always reach
                // the window's cache, so the cards are made again from the
                // rows (which now carry the picture) and the image cache.
                let layout = self.layout();
                self.refresh(&layout);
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
            }
        }
    }

    fn scroll_by(&self, delta: f32) {
        let next = (self.scroll.get() + delta).clamp(0.0, self.max_scroll.get());
        if next != self.scroll.get() {
            self.scroll.set(next);
            if let Some(app) = self.app.upgrade() {
                app.global::<StacksState>().set_scroll(next);
            }
            let layout = self.layout();
            self.refresh(&layout);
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

    /// The scroll that shows stack `index` with the least movement.
    fn reveal(&self, index: usize) {
        let layout = self.layout();
        let next = self.scroll_target(&layout, index).clamp(0.0, self.max_scroll.get());
        if next != self.scroll.get() {
            self.scroll.set(next);
            if let Some(app) = self.app.upgrade() {
                app.global::<StacksState>().set_scroll(next);
            }
        }
        self.refresh(&layout);
    }

    fn select(&self, id: i64) {
        if id < 0 || self.selected.get() == id {
            return;
        }
        self.selected.set(id);
        if let Some(app) = self.app.upgrade() {
            app.global::<StacksState>().set_selected_id(id as i32);
            app.global::<StacksState>()
                .invoke_selected_changed(id as i32);
        }
        if let Some(at) = self
            .strip_ids
            .borrow()
            .iter()
            .position(|frame| *frame == id)
        {
            if let Some(app) = self.app.upgrade() {
                app.global::<StacksState>().set_strip_selected(at as i32);
            }
        }
        if let Some(index) = self
            .stacks
            .borrow()
            .iter()
            .position(|stack| stack.frames.iter().any(|frame| frame.id == id))
        {
            self.reveal(index);
        } else {
            let layout = self.layout();
            self.refresh(&layout);
        }
    }

    /// Move the selection to `id` without announcing it: Review already
    /// set its selected frame, and an announcement here would write this
    /// grid's id back over Review's as if the user had just moved.
    /// Returns whether a shown stack holds `id`.
    fn select_quiet(&self, id: i64) -> bool {
        let index = self
            .stacks
            .borrow()
            .iter()
            .position(|stack| stack.frames.iter().any(|frame| frame.id == id));
        let Some(index) = index else {
            return false;
        };
        self.selected.set(id);
        if let Some(app) = self.app.upgrade() {
            let state = app.global::<StacksState>();
            state.set_selected_id(id as i32);
            if let Some(at) = self
                .strip_ids
                .borrow()
                .iter()
                .position(|frame| *frame == id)
            {
                state.set_strip_selected(at as i32);
            }
        }
        self.reveal(index);
        true
    }

    /// Sync the cursor to frame `id` without announcing it (Review's
    /// selected frame is authoritative; the cards only follow). A no-op
    /// when already on `id`. Returns whether a shown stack holds `id`.
    pub fn sync_to_id(&self, id: i64) -> bool {
        if self.selected.get() == id {
            return self
                .stacks
                .borrow()
                .iter()
                .any(|stack| stack.frames.iter().any(|frame| frame.id == id));
        }
        self.select_quiet(id)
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

    /// ← / → starting from frame `id` (Review's current frame), not from
    /// wherever this hidden grid was left: sync first, then take the
    /// stack step, which announces the frame it lands on.
    pub fn step_from_id(&self, id: i64, delta: i32) {
        if self.sync_to_id(id) {
            self.step(delta, false);
        }
    }

    /// Up / down bursts starting from frame `id`: sync, then burst-step.
    pub fn burst_step_from_id(&self, id: i64, delta: i32) {
        if self.sync_to_id(id) {
            self.burst_step(delta);
        }
    }

    /// The open stack's place in the list, if it is a real burst.
    fn expanded_stack(&self) -> Option<usize> {
        let key = self.expanded.borrow();
        let key = key.as_ref()?;
        let stacks = self.stacks.borrow();
        let index = stacks.iter().position(|stack| &stack.key == key)?;
        if stacks::is_singleton(&stacks[index]) {
            return None;
        }
        Some(index)
    }

    /// A click on a card.
    fn toggle(&self, index: i32) {
        let stacks = self.stacks.borrow().clone();
        let Some(stack) = stacks.get(index.max(0) as usize) else {
            return;
        };
        let here = stack
            .frames
            .iter()
            .any(|frame| frame.id == self.selected.get());
        let target = if here {
            self.selected.get()
        } else {
            stack.lead.id
        };
        self.select(target);
        if stacks::is_singleton(stack) {
            *self.expanded.borrow_mut() = None;
            self.after_expand();
            return;
        }
        let open = self.expanded.borrow().as_deref() == Some(stack.key.as_str());
        *self.expanded.borrow_mut() = if open { None } else { Some(stack.key.clone()) };
        self.selected.set(target);
        self.after_expand();
    }

    fn after_expand(&self) {
        let target = self.expanded_stack().or_else(|| {
            // Closing a drawer that displaced its cover brings the selected
            // cover back, using the collapsed layout's scroll range.
            self.expanded_height.set(EXPANDED_H);
            self.stacks.borrow().iter().position(|stack| {
                stack.frames.iter().any(|frame| frame.id == self.selected.get())
            })
        });
        self.settle_at(target);
    }

    fn expanded_measured(&self, height: f32) {
        // The hidden drawer still measures; only an open one moves the grid.
        let Some(index) = self.expanded_stack() else {
            return;
        };
        let clamped = height.max(EXPANDED_H);
        if (clamped - self.expanded_height.get()).abs() < 0.5 {
            return;
        }
        self.expanded_height.set(clamped);
        self.settle_at(Some(index));
    }

    /// → / ←: along the burst, crossing stacks at its ends exactly as React.
    fn step(&self, delta: i32, repeat: bool) {
        let stacks = self.stacks.borrow().clone();
        if stacks.is_empty() {
            return;
        }
        let nav = self.nav.borrow().clone();
        let Some(index) = stacks.iter().position(|stack| {
            stack
                .frames
                .iter()
                .any(|frame| frame.id == self.selected.get())
        }) else {
            self.select(stacks[0].lead.id);
            return;
        };
        let stack = &stacks[index];
        let open = self.expanded.borrow().as_deref() == Some(stack.key.as_str());
        let direction = if delta > 0 {
            Direction::Forward
        } else {
            Direction::Back
        };
        // A collapsed card is the stack's cover: → enters it at its first frame.
        if !open && delta > 0 && self.selected.get() == stack.lead.id && stack.frames.len() > 1 {
            self.select(stack.frames[0].id);
            *self.expanded.borrow_mut() = Some(stack.key.clone());
            self.after_expand();
            return;
        }
        // Inside an open strip a held key stays put; ← closes it onto the
        // cover before it ever crosses. A cross takes one keydown.
        let edge = !repeat && (delta > 0 || !open);
        match navigation::step_in_stack(&nav, index, self.selected.get(), direction, edge) {
            Some(StepTarget::Frame { id, .. }) => {
                self.select(id);
                if open || stack.frames.len() > 1 {
                    *self.expanded.borrow_mut() = Some(stack.key.clone());
                }
                self.after_expand();
            }
            Some(StepTarget::Stack { stack_index }) => {
                if let Some(id) = navigation::edge_frame_id(&nav[stack_index], direction) {
                    self.select(id);
                    *self.expanded.borrow_mut() = Some(stacks[stack_index].key.clone());
                    self.after_expand();
                }
            }
            None => {
                // ← from an open stack's first frame closes it onto its cover.
                if delta < 0 && open && self.selected.get() == stack.frames[0].id {
                    self.select(stack.lead.id);
                    *self.expanded.borrow_mut() = None;
                    self.after_expand();
                }
            }
        }
    }

    /// Up/down and Tab: the previous or next burst, landing on its lead.
    fn burst_step(&self, delta: i32) {
        let stacks = self.stacks.borrow().clone();
        if let Some(id) = stacks::step_stack(&stacks, Some(self.selected.get()), delta as i64) {
            self.select(id);
            *self.expanded.borrow_mut() = None;
            self.after_expand();
        }
    }

    fn enter(&self) {
        let stacks = self.stacks.borrow().clone();
        let Some(stack) = stacks.iter().find(|stack| {
            stack
                .frames
                .iter()
                .any(|frame| frame.id == self.selected.get())
        }) else {
            return;
        };
        if stack.frames.len() > 1 && self.expanded.borrow().as_deref() != Some(stack.key.as_str()) {
            *self.expanded.borrow_mut() = Some(stack.key.clone());
            self.after_expand();
        }
    }

    fn escape(&self) {
        if self.expanded.borrow_mut().take().is_some() {
            self.after_expand();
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

    /// A decision pill on a card or the drawer's strip.
    fn decide(&self, id: i64, keep: bool) {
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

    fn select_strip(&self, index: i32) {
        let id = self.strip_ids.borrow().get(index.max(0) as usize).copied();
        if let Some(id) = id {
            self.select(id);
            if let Some(app) = self.app.upgrade() {
                app.global::<StacksState>().set_strip_selected(index);
            }
        }
    }

    /// A double-click on a frame in the open stack's strip: make it the frame
    /// on show and open the loupe on it, as React's viewer does. On the demo
    /// page there is no Review view to switch, so the selection is all.
    fn open_strip(&self, index: i32) {
        let id = self.strip_ids.borrow().get(index.max(0) as usize).copied();
        let Some(id) = id else { return };
        self.select(id);
        let Some(app) = self.app.upgrade() else { return };
        app.global::<StacksState>().set_strip_selected(index);
        crate::screens::review::viewer_selected(&app, id);
        app.global::<crate::Shell>().invoke_set_review_view("loupe".into());
        app.global::<crate::Shell>().set_review_view("loupe".into());
        crate::screens::review::viewers_shown(&app);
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
        let frames = self.frames.borrow();
        for frame in frames.iter() {
            if let Some(fact) = facts.get_mut(&frame.id) {
                fact.pick = frame.picked != 0;
            }
        }
    }

    /// The album changed under a decision: the stacks, keepers and suggestions
    /// are made again, and the drawer's stack follows if it still exists.
    fn rebuild(&self) {
        let frames = self.frames.borrow().clone();
        let facts = self.facts.borrow().clone();
        let keepers = stacks::keeper_ids(&frames, &facts);
        let made = build_all(&frames, &facts, &keepers);
        *self.nav.borrow_mut() = nav_of(&made);
        *self.stacks.borrow_mut() = made;
        *self.keepers.borrow_mut() = keepers.clone();
        *self.suggestions.borrow_mut() = stacks::suggestion_sizes(&frames, &facts);
        *self.soft.borrow_mut() = stacks::soft_bursts(&frames, &facts);
        *self.ranks.borrow_mut() = review::burst_rank_map(&frames, &keepers);
        if let Some(key) = self.expanded.borrow().clone() {
            if !self.stacks.borrow().iter().any(|stack| stack.key == key) {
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

    pub fn set_min_w(&self, min_w: f32) {
        if (min_w - self.min_w.get()).abs() < 0.5 {
            return;
        }
        self.min_w.set(min_w);
        self.layout.borrow_mut().take();
        self.settle_at(self.expanded_stack());
    }

    /// Move the grid to `id` from another control (the Review body).
    /// Quiet, like `sync_to_id`: Review set the frame already.
    pub fn select_id(&self, id: i64) {
        self.sync_to_id(id);
        self.settle();
    }

    /// Replace the album under the grid (a filter, a mark): the frames,
    /// their rows and facts are made again and the selection follows
    /// `keep` — Review's selected frame id — when it is still shown,
    /// else the first stack's lead. Quiet: no `selected-changed` is
    /// announced back over Review's selection.
    pub fn reload(&self, review: Review, keep: Option<i64>) {
        let facts = review::build_facts(&review);
        let rows = rows::from_review(&review);
        let by_id: HashMap<i64, Row> = rows.into_iter().map(|row| (row.id, row)).collect();
        self.frames.replace(review.frames);
        self.facts.replace(facts);
        self.rows.replace(by_id);
        self.asked.borrow_mut().clear();
        self.rebuild();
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
        self.settle();
    }
}

/// The burst stacks of the frames the filter shows, album-wide sizes kept.
fn build_all(
    frames: &[ReviewFrame],
    facts: &HashMap<i64, ReviewFrameFacts>,
    keepers: &HashSet<i64>,
) -> Vec<Stack> {
    let done: Vec<ReviewFrame> = frames
        .iter()
        .filter(|frame| frame.status == "done")
        .cloned()
        .collect();
    stacks::build_stacks(&done, facts, keepers, frames, false)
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
    let ctl = StacksCtl::new(app, review, engine, state);
    StacksCtl::wire(&ctl);
    let size = app.window().size().to_logical(app.window().scale_factor());
    ctl.resized(size.width, size.height - 40.0);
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

    fn grid() -> (App, Rc<StacksCtl>) {
        let app = window();
        app.global::<crate::AppState>()
            .set_page("stacks-demo".into());
        let ctl = install_review(&app, review(), None, None);
        (app, ctl)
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

    /// Wheel sign at real geometry, routing separated from logic: the
    /// programmatic `scrolled` path moves the offset, and a dispatched
    /// wheel over the first card's photo must do the same in the native
    /// direction (negative delta = down = offset grows). Overflow and
    /// the hit element are asserted first, so a routing miss fails here
    /// instead of masquerading as a sign result.
    #[test]
    fn dispatched_wheel_over_a_card_matches_programmatic_scroll() {
        use slint::Model;

        let (app, ctl) = grid();
        // The established fixture geometry (the click-through-surface
        // tests drive the same resized()): a 300x332 wall with four stacks
        // genuinely overflows, and Slint draws the cards at these model
        // positions. A real 900x620 window fits the wall (max_scroll 0).
        ctl.resized(300.0, 332.0);
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
        let state = app.global::<StacksState>();
        assert!(
            state.get_max_scroll() > 120.0,
            "precondition: wall overflows at 300x332 geometry, max={}",
            state.get_max_scroll()
        );
        let card = state.get_cards().row_data(0).expect("a card in the window");
        let mut label = card.title.to_string();
        if !card.subtitle.is_empty() {
            label.push_str(" · ");
            label.push_str(&card.subtitle);
        }
        if !card.count_text.is_empty() {
            label.push_str(" · ");
            label.push_str(&card.count_text);
        }
        let handle = i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, &label)
            .next()
            .unwrap_or_else(|| panic!("hit element not found: {label:?}"));
        let at = handle.absolute_position();
        let size = handle.size();
        assert!(
            size.width > 0.0 && size.height > 0.0 && at.x >= 0.0 && at.y >= 0.0,
            "hit precondition: first card has real Slint geometry: {at:?} {size:?}"
        );
        let centre = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);

        // Programmatic path (scrollbar scroll-to semantics): unchanged.
        state.invoke_scrolled(120.0.into());
        assert_eq!(state.get_scroll(), 120.0, "programmatic offset delta");
        state.invoke_scrolled((-120.0_f32).into());
        assert_eq!(state.get_scroll(), 0.0);

        // Dispatched wheel over the card photo: down then up.
        let wheel = |dy: f32| {
            app.window().dispatch_event(WindowEvent::PointerMoved {
                position: centre,
            });
            app.window().dispatch_event(WindowEvent::PointerScrolled {
                position: centre,
                delta_x: 0.0,
                delta_y: dy,
            });
        };
        wheel(-120.0);
        assert_eq!(
            state.get_scroll(),
            120.0,
            "dispatched wheel-down grew the offset (routing + sign)"
        );
        wheel(120.0);
        assert_eq!(state.get_scroll(), 0.0, "dispatched wheel-up shrank it");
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
            layout.row_top(1) >= top + ctl.expanded_height.get() as f64,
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
        // Captured 900x620 Review with sidebar and inspector: the grid runs
        // from (264, 260) to (564, 592). Its only row is also the last row.
        ctl.resized(300.0, 332.0);
        for _ in 0..2 {
            assert_eq!(state.get_max_scroll(), 0.0);
            ctl.toggle(0);
            ctl.expanded_measured(328.0);
            let top = 260.0 + state.get_expanded_top();
            assert!(state.get_expanded_shown());
            assert!(top >= 260.0 && top + 328.0 <= 592.0, "drawer at {top}");
            let selected = state.get_strip_selected() as usize;
            let photo = state.get_strip().row_data(selected).expect("selected photo");
            assert_eq!(photo.id as i64, ctl.selected.get());
            let cover = state.get_cards().row_data(0).expect("overscan cover");
            assert!((cover.y + cover.height + GAP - state.get_expanded_top()).abs() < 0.5);
            ctl.escape();
            assert_eq!(state.get_scroll(), 0.0);
            assert_eq!(state.get_cards().row_data(0).unwrap().y, PAD);
        }
    }

    #[test]
    fn an_initially_expanded_stack_follows_resize_but_not_manual_scroll() {
        let app = window();
        let ctl = install_review(&app, review(), None, Some("expanded"));
        let state = app.global::<StacksState>();
        ctl.resized(840.0, 737.0);
        ctl.expanded_measured(380.0);
        assert_eq!(state.get_scroll(), 0.0, "cover and drawer fit together");
        ctl.resized(300.0, 332.0);
        assert_eq!(state.get_expanded_top(), 0.0, "oversize drawer starts in view");
        ctl.expanded_measured(320.0);
        assert!(state.get_expanded_top() + 320.0 <= 332.0);
        ctl.scroll_by(96.0);
        let scrolled = state.get_scroll();
        assert_eq!(state.get_expanded_top(), -96.0);
        ctl.settle();
        ctl.resized(300.0, 332.0);
        ctl.expanded_measured(320.0);
        assert_eq!(state.get_scroll(), scrolled, "a refresh must not snap back");
        assert_eq!(state.get_expanded_top(), -96.0);
    }

    #[test]
    fn a_larger_drawer_measurement_reveals_the_new_bottom() {
        let (app, ctl) = grid();
        let state = app.global::<StacksState>();
        ctl.resized(300.0, 440.0);
        ctl.toggle(0);
        let before = state.get_expanded_top();
        assert!(before + 400.0 > 440.0, "growth would hide the footer");
        ctl.expanded_measured(400.0);
        let after = state.get_expanded_top();
        assert!(after >= 0.0 && after + 400.0 <= 440.0, "drawer at {after}");
    }

    #[test]
    fn right_on_a_collapsed_stack_enters_it_at_the_first_frame() {
        let (_app, ctl) = grid();
        ctl.select(1);
        assert_eq!(ctl.expanded.borrow().as_deref(), None);
        // The key path, not the method: the grid's own FocusScope.
        let app = ctl.app.upgrade().unwrap();
        press(&app, Key::RightArrow);
        assert_eq!(ctl.selected.get(), 1, "still on the cover's frame");
        assert_eq!(ctl.expanded.borrow().as_deref(), Some("b1"));
    }

    #[test]
    fn right_at_the_last_frame_crosses_to_the_next_stack_once_per_press() {
        let (app, ctl) = grid();
        ctl.select(1);
        press(&app, Key::RightArrow); // enter at frame 1 (the lead is 1 here)
                                      // The stack's frames are 1..4 in name order; walk to its last.
        for _ in 0..4 {
            press(&app, Key::RightArrow);
        }
        let stacks = ctl.stacks.borrow().clone();
        let next = stacks[1].frames[0].id;
        assert_eq!(
            ctl.selected.get(),
            next,
            "crossed to the next stack's first frame"
        );
        assert_eq!(
            ctl.expanded.borrow().as_deref(),
            Some(stacks[1].key.as_str())
        );
        // A held key repeats inside the stack: no second crossing.
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::RightArrow.into(),
        });
        assert_eq!(ctl.selected.get(), next + 1);
    }

    #[test]
    fn left_from_the_first_frame_closes_onto_the_cover_and_the_next_left_crosses() {
        let app = window();
        app.global::<crate::AppState>()
            .set_page("stacks-demo".into());
        let review = Review {
            frames: vec![
                frame(21, 10, 0.9),
                frame(22, 10, 0.8),
                frame(31, 20, 0.9),
                frame(32, 20, 0.8),
            ],
            ..Review::default()
        };
        let ctl = install_review(&app, review, None, None);
        let second = ctl.stacks.borrow()[1].lead.id;
        assert_eq!(second, 31, "the second burst's lead is its first frame");
        ctl.select(second);
        press(&app, Key::RightArrow);
        assert_eq!(ctl.expanded.borrow().as_deref(), Some("b31"));
        press(&app, Key::LeftArrow);
        assert_eq!(ctl.selected.get(), second, "back on the cover");
        assert_eq!(ctl.expanded.borrow().as_deref(), None, "the drawer closed");
        press(&app, Key::LeftArrow);
        assert_eq!(
            ctl.selected.get(),
            22,
            "crossed back to the previous stack's last frame"
        );
        assert_eq!(ctl.expanded.borrow().as_deref(), Some("b21"));
    }

    #[test]
    fn tab_steps_bursts_and_enter_opens_a_closed_one() {
        let (app, ctl) = grid();
        ctl.select(1);
        press(&app, Key::Tab);
        assert_eq!(ctl.selected.get(), ctl.stacks.borrow()[1].lead.id);
        press_shifted(&app, Key::Tab);
        assert_eq!(ctl.selected.get(), ctl.stacks.borrow()[0].lead.id);
        press(&app, Key::Return);
        assert_eq!(ctl.expanded.borrow().as_deref(), Some("b1"));
        press(&app, Key::Escape);
        assert_eq!(ctl.expanded.borrow().as_deref(), None);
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

    /// Wheel over an expanded burst photo: negative delta must move the
    /// row left (content-x negative), matching the strip's bar formula.
    #[test]
    fn dispatched_wheel_over_a_burst_photo_scrolls_the_row_right() {
        use i_slint_backend_testing::ElementHandle;
        use slint::Model;

        let (app, ctl) = grid();
        ctl.toggle(0);
        app.window().set_size(slint::LogicalSize::new(900.0, 620.0));
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
        let strip = ElementHandle::find_by_accessible_label(&app, "Burst frames, in shooting order")
            .next()
            .expect("open burst strip");
        // The widest match: a hidden sibling strip can share the label at
        // zero width. Frame 1 is revealed (the toggle's lead), so no
        // dependence on later cells being findable.
        let cells: Vec<_> =
            ElementHandle::find_by_accessible_label(&app, "Frame 1").collect();
        let frame = cells
            .into_iter()
            .max_by(|a, b| {
                a.size()
                    .width
                    .partial_cmp(&b.size().width)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .expect("the first burst cell");
        let count = app.global::<StacksState>().get_strip().row_count();
        assert!(
            count as f32 * frame.size().width > strip.size().width + 1.0,
            "precondition: burst overflows the strip viewport: {count} cells x {} px > {} px",
            frame.size().width,
            strip.size().width
        );
        let at = frame.absolute_position();
        let size = frame.size();
        assert!(size.width > 0.0, "hit precondition: burst cell has size");
        let centre = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
        let frame_x = |label: &str| {
            ElementHandle::find_by_accessible_label(&app, label)
                .into_iter()
                .max_by(|a, b| {
                    a.size()
                        .width
                        .partial_cmp(&b.size().width)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .unwrap_or_else(|| panic!("no cell named {label}"))
                .absolute_position()
                .x
        };
        let before = frame_x("Frame 1");
        let wheel = |dy: f32| {
            app.window().dispatch_event(WindowEvent::PointerMoved {
                position: centre,
            });
            app.window().dispatch_event(WindowEvent::PointerScrolled {
                position: centre,
                delta_x: 0.0,
                delta_y: dy,
            });
            app.window().dispatch_event(WindowEvent::PointerMoved {
                position: LogicalPosition::new(0.0, 0.0),
            });
        };
        wheel(-120.0);
        let after_down = frame_x("Frame 1");
        assert!(
            after_down < before - 1.0,
            "wheel down moves the row left: {before} -> {after_down}"
        );
        wheel(240.0);
        assert!(
            frame_x("Frame 1") > after_down + 1.0,
            "wheel up moves the row right"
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
            let strip = ElementHandle::find_by_accessible_label(&app, "Burst frames, in shooting order")
                .next()
                .expect("open strip");
            let frame = ElementHandle::find_by_accessible_label(&app, "Frame 4")
                .next()
                .expect("the selected cell must be visible");
            let left = strip.absolute_position().x;
            let right = left + strip.size().width;
            let x = frame.absolute_position().x;
            let w = frame.size().width;
            assert!(w > 0.0 && 4.0 * w > strip.size().width, "the burst must overflow");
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
        // The selected index is still 3 when the strip model fills again.
        // A handler watching only the index would leave the first cell shown.
        ctl.toggle(0);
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
        let mut previous = [0.0; 3];
        for step in [1, 2, 3] {
            // Only the wide toolbar exposes the slider. Drive its actual
            // track, then check the same selection at each narrower size.
            resize(2560.0, 1396.0);
            let slider = ElementHandle::find_by_accessible_label(&app, "Thumbnail size")
                .next()
                .expect("wide Review toolbar slider");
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
            assert_eq!(app.global::<ReviewTopState>().get_cell().round() as i32, step);
            for (i, (width, height)) in sizes.into_iter().enumerate() {
                resize(width, height);
                assert_eq!(state.get_selected_id(), selected);
                let strip = ElementHandle::find_by_accessible_label(
                    &app,
                    "Burst frames, in shooting order",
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
                assert!(
                    w > previous[i] + 8.0,
                    "{width}: step {step}, {w} after {}",
                    previous[i]
                );
                previous[i] = w;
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
        let x = card.x + 10.0;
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
        assert_eq!(
            *verbs.borrow(),
            vec![
                ("keep".to_string(), 0),
                ("cull".to_string(), 0),
                ("stack-keep".to_string(), 0),
                ("pick-frame".to_string(), 6),
            ],
            "P/X, the drawer bulk and the suggestion go to the Review body"
        );
    }

    #[test]
    fn a_key_the_stacks_reject_reaches_the_window_hotkeys() {
        let (app, _ctl) = grid();
        let seen: Rc<std::cell::RefCell<Vec<String>>> =
            Rc::new(std::cell::RefCell::new(Vec::new()));
        let recorded = seen.clone();
        app.on_hotkey(move |text, _, _, _, _| recorded.borrow_mut().push(text.to_string()));
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: "3".into(),
        });
        app.window().dispatch_event(WindowEvent::KeyReleased {
            text: "3".into(),
        });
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
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, &label)
                .count()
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

        ctl.reload(review(), Some(2));
        assert!(seen.borrow().is_empty(), "reload stays quiet");
        assert_eq!(ctl.selected_id(), Some(2), "reload follows Review's id");

        // A step from a given frame syncs first, then announces its landing.
        ctl.step_from_id(2, 1);
        assert_eq!(*seen.borrow(), vec![3]);
        assert_eq!(ctl.selected_id(), Some(3));
    }

}
