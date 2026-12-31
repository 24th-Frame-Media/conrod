// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Review page body (`--page review`), lane L41: React's `useReview`
//! model and decision loop, the toolbar's Select button and the sidebar filters.
//!
//! What this owns, ported from `frontend/src/state/useReview.ts` and
//! `frontend/src/screens/Review.tsx:279-657,1133-1400`:
//!
//! - the album payload with its derived facts, keeper set and facets;
//! - the one filtered frame list (`review::visible_frames`) every consumer
//!   reads: the grid, the stacks, the counts and the keyboard steps;
//! - the current frame and the multi-select set, with its scope reset and
//!   pruning (`selection`);
//! - optimistic marks: the payload is patched locally first, then written
//!   through the serial save queue (`cull_queue`), one engine call at a time,
//!   and the undo history (`undo`) keeps one step per press or batch;
//! - the bulk bar's `markBatch`: parallel writes, failures put back;
//! - the auto-advance after P and X, the stack-wide keep/cull, the next
//!   burst and next undecided jumps;
//! - the shell's forwarded hotkeys (`Shell.hotkey`): undo, redo, next-burst,
//!   next-undecided, stack-keep, stack-cull, stars and clear.
//!
//! The grids are L31/L32's controllers, mounted over the same payload: the
//! flat photo grid for `Individual photos`, the stack grid for the three
//! stack groupings. This controller feeds the one in use the filtered rows
//! and follows its selection back, so the decide strip always shows the frame
//! the grid is on.
//!
//! `ui/panel/review-body.slint` draws what this fills; it decides nothing.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use conrod_view::album::{album_lanes, album_palette};
use conrod_view::album_tally::{self, Tally};
use conrod_view::bulk;
use conrod_view::cull_queue::CullQueue;
use conrod_view::decisions::{self, KeepId};
use conrod_view::facets;
use conrod_view::i18n::{fmt_number, t, tn};
use conrod_view::review::{self, Facet, FacetItem, Filters, ReviewFrameFacts, Sort, View};
use conrod_view::selection;
use conrod_view::side_filters;
use conrod_view::stacks::{self, Stack};
use conrod_view::types::{Frame, Job, Review};
use conrod_view::undo::{
    self, at_limit, capture, record_batch, BatchOptions, MarkValues, Touched, UndoChange,
    UndoEntry, UNDO_LIMIT,
};
use serde_json::{json, Value};
use slint::{ComponentHandle, Model as SlintModel, ModelRc, SharedString, VecModel};

use crate::bridge::adoption::{self, Adoption};
use crate::bridge::api::Api;
use crate::bridge::EngineApi;
use crate::models::rows::{self, Row};
use crate::models::write_rows;
use crate::screens::{grid_ctl, loupe_ctl, stacks_ctl};
use crate::{
    App, FacetRow, FacetSection, FilterChip, GridState, InspectorState, ReviewBodyState,
    ReviewTopState, Shell, StacksState,
};

/// How often the album is re-read while the page is open, as React's engine
/// poll does (4 s once the album is the active one).
const REFRESH: std::time::Duration = std::time::Duration::from_secs(4);

/// How long after a change the toolbar's numbers follow: the count walks the
/// whole album, and a held key marks many photos a second.
const COUNT_AFTER: std::time::Duration = std::time::Duration::from_millis(120);

// ---- values ---------------------------------------------------------------

fn touched(values: &MarkValues) -> Touched {
    Touched {
        stars: values.stars.is_some(),
        rejected: values.rejected.is_some(),
        picked: values.picked.is_some(),
    }
}

/// The JSON `mark` sends: only the keys the change touches, as React spreads
/// them (an absent key is `undefined` and drops out of the call).
fn engine_values(values: &MarkValues) -> Value {
    let mut out = serde_json::Map::new();
    if let Some(stars) = values.stars {
        out.insert("stars".into(), json!(stars));
    }
    if let Some(rejected) = values.rejected {
        out.insert("rejected".into(), json!(rejected));
    }
    if let Some(picked) = values.picked {
        out.insert("picked".into(), json!(picked));
    }
    Value::Object(out)
}

fn from_decisions(values: &decisions::MarkValues) -> MarkValues {
    MarkValues {
        stars: values.stars,
        rejected: values.rejected,
        picked: values.picked,
    }
}

/// The mark values for one decide-strip action.
fn strip_values(frame: Option<&Frame>, action: &str) -> MarkValues {
    match action {
        "keep" => from_decisions(&decisions::apply_decision(frame, "keep")),
        "cull" => from_decisions(&decisions::apply_decision(frame, "cull")),
        "clear" => MarkValues {
            stars: None,
            rejected: Some(false),
            picked: Some(false),
        },
        "unkeep" => MarkValues {
            picked: Some(false),
            ..MarkValues::default()
        },
        "restore" => MarkValues {
            rejected: Some(false),
            ..MarkValues::default()
        },
        other => match other.strip_prefix("star:") {
            Some(stars) => MarkValues {
                stars: Some(stars.parse().unwrap_or(0)),
                ..MarkValues::default()
            },
            None => MarkValues::default(),
        },
    }
}

fn facet_items<'a>(facets: &'a review::Facets, kind: &str) -> &'a [FacetItem] {
    match kind {
        "number" => &facets.number,
        "plate" => &facets.plate,
        "make" => &facets.make,
        "team" => &facets.team,
        "person" => &facets.person,
        "subject" => &facets.subject,
        "moment" => &facets.moment,
        _ => &[],
    }
}

fn facet_title(kind: &str) -> &'static str {
    match kind {
        "number" => "Numbers",
        "plate" => "Plates",
        "make" => "Makes",
        "team" => "Teams",
        "person" => "People",
        "subject" => "Subjects",
        "moment" => "Moments",
        _ => "",
    }
}

fn facet_empty(kind: &str) -> &'static str {
    match kind {
        "number" => "No race numbers read yet",
        "plate" => "No plates read yet",
        "make" => "No makes read yet",
        "team" => "No teams read yet",
        "person" => "No people found yet. Turn on people for this album",
        "subject" => "No subjects found yet",
        "moment" => "No moments spotted yet",
        _ => "",
    }
}

// ---- the model ------------------------------------------------------------

/// One decision to apply: the values, and which keys it touched. A touched
/// key set to `None` clears that value (React's `'stars' in values`), which
/// `undo::MarkValues` alone cannot say.
#[derive(Debug, Clone, Default, PartialEq)]
struct Change {
    id: i64,
    values: MarkValues,
    touched: Touched,
}

impl Change {
    /// A change as a press makes it: every set key is touched.
    fn plain(id: i64, values: MarkValues) -> Change {
        Change {
            id,
            touched: touched(&values),
            values,
        }
    }

    /// A change replayed from the history: the keys the original change
    /// touched are all applied, a `None` value included.
    fn replay(id: i64, values: MarkValues, after: &MarkValues) -> Change {
        Change {
            id,
            touched: touched(after),
            values,
        }
    }

    /// The JSON `mark` sends: a touched key goes even when it is null.
    fn send(&self) -> Value {
        let mut out = serde_json::Map::new();
        if self.touched.stars {
            out.insert("stars".into(), json!(self.values.stars));
        }
        if self.touched.rejected {
            out.insert("rejected".into(), json!(self.values.rejected));
        }
        if self.touched.picked {
            out.insert("picked".into(), json!(self.values.picked));
        }
        Value::Object(out)
    }
}

/// How the batch a save carries reached the history: a fresh mark recorded
/// it in `past`; an undo parked its step in `future`; a redo put it back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum SaveOp {
    #[default]
    Mark,
    Undo,
    Redo,
}

/// What the end of a save must put right, and the success words it may say
/// only once the engine has taken the batch: the history changes it made,
/// with the step they belong to, so a refused write leaves no step behind
/// and no success said. Mirrors the bulk bar's put-back.
#[derive(Debug, Clone, Default)]
struct SaveTracking {
    entries: Vec<UndoChange>,
    step: Option<UndoEntry>,
    op: SaveOp,
    /// (words, photo name) for the deferred success toast.
    toast: Option<(String, String)>,
}

/// The photos the filters leave, as the wall in use has them.
#[derive(Clone)]
struct Shown {
    /// In display order. A card's photos stand together, in the order of its
    /// tray, so the loupe walks the wall whatever it is sorted by.
    frames: Rc<Vec<Frame>>,
    /// The cards: bursts, or sets of duplicates. Bursts on the flat wall too,
    /// for the keys that go from one to the next.
    stacks: Rc<Vec<Stack>>,
}

/// React's `useReview` state and its pure transitions.
struct Model {
    album: i64,
    review: Review,
    /// Moves with every change of the photos, their marks or their facts.
    version: u64,
    /// The last [`Model::shown`], with what it was made for.
    shown: RefCell<Option<((u64, Filters, String), Shown)>>,
    /// The stamp (`poll::stamp_of`) of `review` as the engine last sent it,
    /// or `None` once anything here has changed it or it came another way.
    stamp: Option<u64>,
    /// Shared with the wall, which lets go of it before a mark.
    facts: Rc<HashMap<i64, ReviewFrameFacts>>,
    keepers: HashSet<i64>,
    /// The car of each burst that has one.
    cars: Rc<HashMap<String, review::Car>>,
    has_dupes: bool,
    facets: review::Facets,
    filters: Filters,
    grouping: String,
    selected: Option<i64>,
    /// The frames picked for a bulk edit, and whether Select mode is on: the
    /// flat grid's own (`GridCtl`), as it last announced them.
    picked: Vec<i64>,
    picking: bool,
    past: Vec<UndoEntry>,
    future: Vec<UndoEntry>,
    queue: CullQueue,
    undo_limit_hit: u64,
    warned_limit: bool,
    loading: bool,
    /// Frames this burst of presses already decided, as React's `settled`.
    settled: HashSet<i64>,
    /// The scope string a pick set belongs to; a change clears the set.
    pick_scope: String,
    group_seq: u64,
    /// The rows of the whole album, by frame id, for the grids.
    rows: HashMap<i64, Row>,
    /// The frame ids the flat grid shows, in its row order.
    row_ids: Vec<i64>,
    /// Configured Lightroom 4-band label palette (album override -> global -> defaults).
    label_palette: side_filters::LabelPalette<'static>,
}

impl Model {
    #[cfg(test)]
    fn new(album: i64, review: Review, grouping: &str, sort: &str) -> Model {
        Self::new_with_palette(
            album,
            review,
            grouping,
            sort,
            side_filters::LabelPalette::default(),
        )
    }

    #[cfg(test)]
    fn new_with_palette(
        album: i64,
        review: Review,
        grouping: &str,
        sort: &str,
        label_palette: side_filters::LabelPalette<'static>,
    ) -> Model {
        let facts = review::build_facts(&review);
        let keepers = stacks::keeper_ids(&review.frames, &facts);
        Self::new_with_parts(album, review, facts, keepers, grouping, sort, label_palette)
    }

    /// Build the model from facts and keepers already derived off the window
    /// thread (adoption's shared snapshot).
    fn new_with_parts(
        album: i64,
        review: Review,
        facts: HashMap<i64, ReviewFrameFacts>,
        keepers: HashSet<i64>,
        grouping: &str,
        sort: &str,
        label_palette: side_filters::LabelPalette<'static>,
    ) -> Model {
        let filters = Filters {
            sort: Sort::parse(sort),
            ..Filters::default()
        };
        let mut model = Model {
            stamp: None,
            album,
            review,
            version: 0,
            shown: RefCell::new(None),
            facts: Rc::default(),
            keepers: HashSet::new(),
            cars: Rc::default(),
            has_dupes: false,
            facets: review::Facets::default(),
            filters,
            grouping: grouping.to_string(),
            selected: None,
            picked: Vec::new(),
            picking: false,
            past: Vec::new(),
            future: Vec::new(),
            queue: CullQueue::new(),
            undo_limit_hit: 0,
            warned_limit: false,
            loading: false,
            settled: HashSet::new(),
            pick_scope: String::new(),
            group_seq: 0,
            rows: HashMap::new(),
            row_ids: Vec::new(),
            label_palette,
        };
        model.rebuild_with(facts, keepers);
        model.filters.newest_after_id = model.review.newest_after_id;
        model.selected = model.visible().first().map(|frame| frame.id);
        model.new_scope();
        model
    }

    fn tally(&self) -> Tally {
        Tally::of(&self.review, &self.facts, &self.keepers)
    }

    /// Everything derived from the payload, as React's `useMemo`s do.
    fn rebuild(&mut self) {
        let facts = review::build_facts(&self.review);
        let keepers = stacks::keeper_ids(&self.review.frames, &facts);
        self.rebuild_with(facts, keepers);
    }

    /// Continue a payload read off the window thread: its facts and keepers
    /// came with it, so only facets and rows are built here.
    fn rebuild_with(&mut self, facts: HashMap<i64, ReviewFrameFacts>, keepers: HashSet<i64>) {
        self.version += 1;
        self.facts = Rc::new(facts);
        self.keepers = keepers;
        self.cars = Rc::new(review::cars_of_bursts(&self.review.frames, &self.facts));
        self.has_dupes = stacks::has_dupes(&self.review.frames);
        self.facets = review::build_facets(&self.review.frames, &self.facts);
        self.rebuild_rows();
    }

    fn rebuild_rows(&mut self) {
        self.rows =
            rows::from_review_with_facts_and_palette(&self.review, &self.facts, self.label_palette)
                .into_iter()
                .map(|row| (row.id, row))
                .collect();
    }

    /// Refresh the derived state after marking `ids`: only those frames'
    /// facts are recomputed, then the keepers, and the rows of their bursts. A
    /// mark changes nothing the facets count, so those stay.
    fn rebuild_marks(&mut self, ids: &[i64]) {
        let mut burst_sizes: HashMap<i64, usize> = HashMap::new();
        for id in ids {
            let Some(frame) = self.review.frames.iter().find(|frame| frame.id == *id) else {
                continue;
            };
            let size = frame
                .burst_key
                .map(|key| {
                    *burst_sizes.entry(key).or_insert_with(|| {
                        self.review
                            .frames
                            .iter()
                            .filter(|other| other.burst_key == Some(key))
                            .count()
                    })
                })
                .unwrap_or(1);
            let dets: Vec<conrod_view::types::Detection> = self
                .review
                .detections
                .iter()
                .filter(|detection| detection.image_id == *id)
                .cloned()
                .collect();
            Rc::make_mut(&mut self.facts).insert(*id, review::facts_for_frame(frame, &dets, size));
        }
        self.version += 1;
        self.keepers = stacks::keeper_ids(&self.review.frames, &self.facts);
        let marked: HashSet<i64> = ids.iter().copied().collect();
        let bursts: HashSet<i64> = self
            .review
            .frames
            .iter()
            .filter(|frame| marked.contains(&frame.id))
            .filter_map(|frame| frame.burst_key)
            .collect();
        let touched = Review {
            frames: self
                .review
                .frames
                .iter()
                .filter(|frame| {
                    marked.contains(&frame.id)
                        || frame.burst_key.is_some_and(|key| bursts.contains(&key))
                })
                .cloned()
                .collect(),
            ..Review::default()
        };
        let rows =
            rows::from_review_with_facts_and_palette(&touched, &self.facts, self.label_palette);
        self.rows.extend(rows.into_iter().map(|row| (row.id, row)));
    }

    fn apply_loaded(
        &mut self,
        review: Review,
        facts: HashMap<i64, ReviewFrameFacts>,
        keepers: HashSet<i64>,
    ) {
        self.filters.newest_after_id = review.newest_after_id;
        self.review = review;
        self.stamp = None;
        self.rebuild_with(facts, keepers);
    }

    /// The picks the Copy/Open actions act on: those the newest view shows,
    /// or, outside it, the multi-selected frames that are newest picks.
    fn newest_action_ids(&self) -> Vec<i64> {
        let picks = stacks::newest_pick_ids(
            &self.review.frames,
            &self.facts,
            self.filters.newest_after_id,
        );
        if self.filters.view == View::Newest {
            self.visible()
                .iter()
                .map(|frame| frame.id)
                .filter(|id| picks.contains(id))
                .collect()
        } else {
            self.picked
                .iter()
                .copied()
                .filter(|id| picks.contains(id))
                .collect()
        }
    }

    /// The visible frames with `filters.view` held at All, for the Show counts.
    #[cfg(test)]
    fn counted(&self) -> Vec<Frame> {
        let filters = Filters {
            view: View::All,
            ..self.filters.clone()
        };
        review::visible_frames_with_palette(
            &self.review.frames,
            &self.facts,
            &filters,
            Some(&self.keepers),
            self.label_palette,
        )
    }

    #[cfg(test)]
    fn visible_with(&self, patch: impl Fn(&mut Filters)) -> Vec<Frame> {
        let mut filters = self.filters.clone();
        patch(&mut filters);
        review::visible_frames_with_palette(
            &self.review.frames,
            &self.facts,
            &filters,
            Some(&self.keepers),
            self.label_palette,
        )
    }

    /// How many frames a patched filter leaves, without cloning or sorting
    /// them: the sidebar chips only display a length.
    fn visible_count_with(&self, patch: impl Fn(&mut Filters)) -> usize {
        let mut filters = self.filters.clone();
        patch(&mut filters);
        review::visible_count_with_palette(
            &self.review.frames,
            &self.facts,
            &filters,
            Some(&self.keepers),
            self.label_palette,
        )
    }

    /// The counted frames (view held at All) by reference, for the Show
    /// counts: the same set as `counted`, without the clones or the sort.
    fn counted_refs(&self) -> Vec<&Frame> {
        let filters = Filters {
            view: View::All,
            ..self.filters.clone()
        };
        review::visible_refs_with_palette(
            &self.review.frames,
            &self.facts,
            &filters,
            Some(&self.keepers),
            self.label_palette,
        )
    }

    /// How many frames carry each sidebar colour, over the label-free
    /// candidate set: one pass, in `side_filters::LABELS` order.
    fn label_counts(&self) -> Vec<usize> {
        let filters = Filters {
            label: None,
            ..self.filters.clone()
        };
        review::visible_counts_by_label_with_palette(
            &self.review.frames,
            &self.facts,
            &filters,
            Some(&self.keepers),
            self.label_palette,
            &side_filters::LABELS,
        )
    }

    /// What the filters leave, made once for each change of the album, the
    /// filters or the group.
    fn shown(&self) -> Shown {
        let key = (self.version, self.filters.clone(), self.grouping.clone());
        if let Some((made_for, shown)) = self.shown.borrow().as_ref() {
            if *made_for == key {
                return shown.clone();
            }
        }
        let frames = review::visible_frames_with_palette(
            &self.review.frames,
            &self.facts,
            &self.filters,
            Some(&self.keepers),
            self.label_palette,
        );
        let stacks = stacks::build_stacks(
            &frames,
            &self.facts,
            &self.keepers,
            &self.review.frames,
            self.dupes(),
        );
        let frames = if self.stacked() {
            stacks
                .iter()
                .flat_map(|stack| stack.frames.iter().cloned())
                .collect()
        } else {
            frames
        };
        let shown = Shown {
            frames: Rc::new(frames),
            stacks: Rc::new(stacks),
        };
        *self.shown.borrow_mut() = Some((key, shown.clone()));
        shown
    }

    /// The photos the wall has, in its order.
    fn visible(&self) -> Rc<Vec<Frame>> {
        self.shown().frames
    }

    fn stacks(&self) -> Rc<Vec<Stack>> {
        self.shown().stacks
    }

    fn stacked(&self) -> bool {
        self.grouping != "flat"
    }

    /// Whether the cards are sets of duplicates. An album whose last scan found
    /// none has its bursts.
    fn dupes(&self) -> bool {
        self.grouping == "dupes" && self.has_dupes
    }

    fn stack_of(&self, id: i64) -> Option<Stack> {
        self.stacks()
            .iter()
            .find(|stack| stack.frames.iter().any(|frame| frame.id == id))
            .cloned()
    }

    /// The whole group behind a frame for a bulk decision; the filter may
    /// hide frames, but a stack action settles the burst.
    fn stack_frames_of(&self, frame: &Frame) -> Vec<Frame> {
        let dupes = self.dupes();
        let key = stacks::group_key_of(frame, dupes);
        self.review
            .frames
            .iter()
            .filter(|other| stacks::group_key_of(other, dupes) == key)
            .cloned()
            .collect()
    }

    fn frame(&self, id: i64) -> Option<&Frame> {
        self.review.frames.iter().find(|frame| frame.id == id)
    }

    fn fact(&self, id: i64) -> Option<&ReviewFrameFacts> {
        self.facts.get(&id)
    }

    /// React's `patchReview`: one frame's local values after a mark.
    fn patch(&mut self, change: &Change) {
        let values = &change.values;
        self.version += 1;
        self.stamp = None;
        // Stars propagate to subjects. Frame rejects leave subject marks intact.
        if change.touched.stars {
            for det in self
                .review
                .detections
                .iter_mut()
                .filter(|d| d.image_id == change.id)
            {
                det.stars = values.stars;
            }
        }
        for frame in &mut self.review.frames {
            if frame.id != change.id {
                continue;
            }
            if change.touched.stars {
                frame.manual_stars = values.stars;
            }
            if change.touched.rejected {
                let rejected = values.rejected.unwrap_or(false);
                frame.rejected = if rejected { 1 } else { 0 };
                if rejected {
                    frame.picked = 0;
                }
            }
            if change.touched.picked {
                let picked = values.picked.unwrap_or(false);
                frame.picked = if picked { 1 } else { 0 };
                if picked {
                    frame.rejected = 0;
                }
            }
        }
    }

    /// The undo entry one change makes: what to restore and what it set.
    fn entry(&self, change: &Change) -> UndoChange {
        let frame = self.frame(change.id);
        // The frame's actual flags, both of the coupled pair. A photo the
        // engine set aside (its subjects culled, frame flag untouched) comes
        // back that way: its subjects still carry their reasons, so the
        // derived reject re-forms without making it a hand reject.
        let restore = capture(frame, change.touched);
        // The engine couples the two flags (rejecting clears the pick,
        // picking clears a hand reject), so a one-flag change's `after`
        // carries the flag it cleared: the replay then sends both keys, and
        // a redo lands the same frame the press made.
        let mut after = change.values.clone();
        if after.rejected == Some(true) && after.picked.is_none() {
            after.picked = Some(false);
        }
        if after.picked == Some(true) && after.rejected.is_none() {
            after.rejected = Some(false);
        }
        UndoChange {
            id: change.id,
            restore,
            after,
        }
    }

    /// Frame `id` and its subjects, for the marks on them.
    fn marks(&self, id: i64) -> Option<(&Frame, &[conrod_view::types::Detection])> {
        let dets = self
            .fact(id)
            .map(|fact| fact.dets.as_slice())
            .unwrap_or_default();
        Some((self.frame(id)?, dets))
    }

    /// The mark that takes frame `id` out of the rejects. A frame-level
    /// take-back leaves the subjects' own rejects and reasons standing, so
    /// the lift is judged on the subjects as they are: a fault of the whole
    /// photo, only bystanders in it, or subjects the engine culled all still
    /// set it aside, and a keeper's mark is what overrules those.
    fn restored(&self, id: i64) -> Option<MarkValues> {
        let lifted = Frame {
            rejected: 0,
            ..self.frame(id)?.clone()
        };
        let dets: Vec<conrod_view::types::Detection> = self
            .fact(id)
            .into_iter()
            .flat_map(|fact| fact.dets.iter().cloned())
            .collect();
        Some(if review::frame_rejected(&lifted, &dets) {
            MarkValues {
                picked: Some(true),
                ..MarkValues::default()
            }
        } else {
            strip_values(None, "restore")
        })
    }

    /// Record one batch as a single undo step, and drop the redo side.
    fn record(&mut self, entries: Vec<UndoChange>, name: &str) {
        if entries.is_empty() {
            return;
        }
        if at_limit(&self.past, UNDO_LIMIT) && !self.warned_limit {
            self.undo_limit_hit += 1;
            self.warned_limit = true;
        }
        self.group_seq += 1;
        // Undo goes back to the frame the press was made on, not to the first
        // of the burst it was for.
        let at = self
            .selected
            .filter(|id| entries.iter().any(|entry| entry.id == *id))
            .unwrap_or(entries[0].id);
        let options = BatchOptions {
            id: Some(at),
            group: Some(format!("{name}-{}", self.group_seq)),
        };
        self.past = record_batch(std::mem::take(&mut self.past), entries, options, UNDO_LIMIT);
        self.future.clear();
    }

    /// A filter, grouping or album change clears the multi-select, as React's
    /// `pickScope` effect does. Says whether there was one.
    fn new_scope(&mut self) -> bool {
        let scope = format!(
            "{}|{}|{}|{}|{}|{}|{}|{}",
            self.album,
            self.filters.search,
            self.filters.min_stars,
            self.filters.view.id(),
            self.filters.sort.id(),
            self.filters
                .facet
                .as_ref()
                .map(|facet| format!("{}:{}", facet.kind, facet.value))
                .unwrap_or_default(),
            self.filters.label.clone().unwrap_or_default(),
            self.grouping
        );
        if scope == self.pick_scope {
            return false;
        }
        self.pick_scope = scope;
        self.picked = selection::clear_selection();
        self.picking = false;
        true
    }

    /// Keep the current frame while the filter shows it. One that left gives
    /// the cursor to the next frame still shown, else the one before, in the
    /// order the wall had them (the album's, for a frame the wall did not
    /// have). Selection is an id in the visible list, never a row index in
    /// some other grid. An empty filter keeps the id (nothing is displayed or
    /// markable — `can_act` gates every verb — and clearing the filter
    /// restores the frame the user was on).
    fn fixup_selection(&mut self) {
        let shown = self.visible();
        let on: HashSet<i64> = shown.iter().map(|frame| frame.id).collect();
        if on.is_empty() || self.selected.is_some_and(|id| on.contains(&id)) {
            return;
        }
        let nearest = |order: &[i64]| {
            let at = order.iter().position(|id| Some(*id) == self.selected)?;
            let (before, after) = order.split_at(at);
            after
                .iter()
                .chain(before.iter().rev())
                .copied()
                .find(|id| on.contains(id))
        };
        self.selected = nearest(&self.row_ids)
            .or_else(|| {
                let album: Vec<i64> = self.review.frames.iter().map(|frame| frame.id).collect();
                nearest(&album)
            })
            .or_else(|| shown.first().map(|frame| frame.id));
    }

    /// Drop picked frames the filter no longer shows.
    fn prune(&mut self, shown: &[Frame]) {
        let ids: Vec<i64> = shown.iter().map(|frame| frame.id).collect();
        if let Some(next) = selection::prune_selection(&self.picked, &ids) {
            self.picked = next;
        }
    }
}

// ---- the controller -------------------------------------------------------

/// The foot bar's keys, the most used first: a narrow bar keeps only those.
const CARD_HINTS: &[(&str, &str)] = &[
    ("P", "keep"),
    ("X", "reject"),
    ("Enter", "open burst"),
    ("Space", "view large"),
    ("1–5", "stars"),
    ("?", "all keys"),
];
/// The same, inside an open burst.
const BURST_HINTS: &[(&str, &str)] = &[
    ("P", "keep"),
    ("X", "reject"),
    ("B", "keep only this"),
    ("Enter", "view large"),
    ("↑", "close"),
    ("?", "all keys"),
];
/// The same, with every photo its own cell.
const PHOTO_HINTS: &[(&str, &str)] = &[
    ("P", "keep"),
    ("X", "reject"),
    ("Space", "view large"),
    ("S", "select"),
    ("1–5", "stars"),
    ("?", "all keys"),
];

/// Key, word, key, word: how the foot bar takes them.
fn hint_parts(hints: &[(&str, &str)]) -> Vec<SharedString> {
    hints
        .iter()
        .flat_map(|(key, word)| [SharedString::from(*key), t(word, None, None).into()])
        .collect()
}

/// What the cursor keys move through.
enum Wall {
    /// The burst cards and the open burst's frames.
    Stacks(Rc<stacks_ctl::StacksCtl>),
    /// One cell per photo.
    Flat,
    /// The loupe, on this frame.
    Loupe(i64),
}

/// Unique controller identity for a worker reply: a replacement Review body
/// must not have its in-flight flag cleared by the old body's callback.
static INSTANCE_NEXT: AtomicU64 = AtomicU64::new(1);

fn next_instance() -> u64 {
    INSTANCE_NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The Review body's controller.
pub struct ReviewCtl {
    app: slint::Weak<App>,
    api: Api,
    engine: Arc<dyn EngineApi>,
    instance: u64,
    /// The pool that runs the periodic payload read + pure derivation off
    /// the window's thread; none in the direct test install.
    exec: Option<crate::bridge::exec::Exec>,
    /// Tests that drive `install` read on entry and on an album move in
    /// place: the testing backend has no event loop to deliver a worker's
    /// reply. A test of the async path builds the controller with
    /// `install_for_test_with` instead.
    sync_reads: bool,
    /// One worker, so marks reach the engine in the order they were pressed;
    /// the window's thread never waits for the catalogue's lock.
    writer: Option<crate::bridge::exec::Exec>,
    /// Marks sent to `writer` that have not been answered: a read that began
    /// before one landed must not stand in for the album.
    writes_out: std::cell::Cell<usize>,
    /// One periodic read at a time; a newer request supersedes by token.
    payload_inflight: std::cell::Cell<bool>,
    /// The token of the read started last: only its reply ends the wait, so a
    /// reply an overtaking read left behind cannot clear the newer one's mark.
    reading_token: std::cell::Cell<u64>,
    /// The album a worker is reading because the shell moved to it.
    switching: std::cell::Cell<Option<i64>>,
    payload_token: std::cell::Cell<u64>,
    /// Monotonic local-edit generation: every publish after a mark, undo,
    /// redo, bulk decision, album follow or entry read invalidates a periodic
    /// reply that started before it.
    edit_seq: std::cell::Cell<u64>,
    /// The album on show: follows `Shell.job` on entry and on the refresh
    /// tick. A `Cell` because the shell can open another album on a page the
    /// body is already installed over.
    album: std::cell::Cell<i64>,
    model: RefCell<Model>,
    grid: RefCell<Option<Rc<grid_ctl::GridCtl>>>,
    stacks: RefCell<Option<Rc<stacks_ctl::StacksCtl>>>,
    /// The album's job row and the engine's settings, for the shoot type.
    job: RefCell<Job>,
    settings: RefCell<Value>,
    /// Where the Copy picks action copies to: the shell's folder picker,
    /// replaceable in tests (which never open a dialog).
    copy_folder: RefCell<Rc<dyn Fn() -> Option<PathBuf>>>,
    /// How Open picks opens a file: the desktop's own program through the
    /// shell's opener, replaceable in tests (which never spawn one).
    open_path: RefCell<Rc<dyn Fn(&str) -> Result<(), String>>>,
    /// The album and the version of it the toolbar's numbers are for, and the
    /// wait before they follow a change.
    counted: std::cell::Cell<(i64, u64)>,
    count_timer: slint::Timer,
    timer: slint::Timer,
    poll_wait: std::cell::Cell<Option<Instant>>,
    seen: Arc<crate::poll::Seen>,
    /// The frame the inspector was last told about: `publish` fires the
    /// inspector's burst-picked path only when the committed frame changes,
    /// so the pane follows the strip without rebuilding on every publish.
    inspector_sent: std::cell::Cell<Option<i64>>,
    /// The viewer rows last handed to the loupe and compare: a publish only
    /// rebuilds them when this moves.
    viewer_sig: std::cell::Cell<Option<u64>>,
    /// The selected frame the viewers were last told about (by a full feed
    /// or the cheap selection sync): a publish whose rows fingerprint did
    /// not move still re-selects in the viewers when this differs.
    viewer_sel: std::cell::Cell<Option<i64>>,
    /// The rows of the last delivered feed, kept so a selection-only sync
    /// can hand compare its new burst without rebuilding every row.
    viewer_cache: RefCell<Option<Vec<loupe_ctl::FrameRow>>>,
    side: SideRows,
}

/// The rows of the sidebar's filters and of the foot bar, kept from one publish
/// to the next: a section the photographer unfolded stays so through a mark, and
/// only a row that changed is drawn again.
#[derive(Default)]
struct SideRows {
    /// The album the facet sections are of.
    album: std::cell::Cell<i64>,
    show: Rc<VecModel<FilterChip>>,
    stars: Rc<VecModel<FilterChip>>,
    labels: Rc<VecModel<FilterChip>>,
    facets: Rc<VecModel<FacetSection>>,
    values: RefCell<HashMap<String, Rc<VecModel<FacetRow>>>>,
    hints: Rc<VecModel<SharedString>>,
    drawer_hints: Rc<VecModel<SharedString>>,
}

impl SideRows {
    /// The values of one kind, written into the list that kind already has.
    fn values(&self, kind: &str, rows: Vec<FacetRow>) -> ModelRc<FacetRow> {
        let list = self
            .values
            .borrow_mut()
            .entry(kind.to_string())
            .or_default()
            .clone();
        write_rows(&list, rows);
        ModelRc::from(list)
    }
}

thread_local! {
    /// The Review page's controller, for the toolbar's view switch: the loupe
    /// and compare need the album's frames before their first paint.
    static LIVE: std::cell::RefCell<Option<std::rc::Weak<ReviewCtl>>> =
        const { std::cell::RefCell::new(None) };
}

/// A periodic payload read that ran off the window thread, with its two
/// album-wide pure derivations. `Exec::run` hands this to the event loop.
struct Loaded {
    stamp: u64,
    review: Review,
    facts: HashMap<i64, ReviewFrameFacts>,
    keepers: HashSet<i64>,
}

/// A Slint model's items, read one by one.
fn model_items<T: Clone>(model: &ModelRc<T>) -> Vec<T> {
    (0..model.row_count())
        .filter_map(|at| model.row_data(at))
        .collect()
}

// ---- the loupe and compare ------------------------------------------------

/// The frame list the loupe and compare walk: their ids and the marks the
/// cells draw. Cheap (one pass, no allocation) so a publish can compare it on
/// every key press and only rebuild the subviews when something moved. The
/// selection is deliberately not here: it syncs through the cheap path in
/// `publish` (the rows are rebuilt only when this fingerprint moves, while
/// an arrow step re-selects in the viewers at once — R1).
fn viewer_signature(visible: &[Frame], detections: usize, stacked: bool) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut add = |value: u64| {
        hash ^= value;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for frame in visible {
        add(frame.id as u64);
        add(frame.rejected as u64);
        add(frame.picked as u64);
        add(frame.manual_stars.unwrap_or(0) as u64);
        add(frame.burst_pick.unwrap_or(0) as u64);
        // A regroup rewrites the burst key under the same frames: the strip's
        // burst numbers and compare's burst must follow it.
        add(frame.burst_key.unwrap_or(-frame.id - 1) as u64);
    }
    add(visible.len() as u64);
    // The box overlay is built in the rows: a scan or identify pass that adds
    // detections must refresh it even when no mark moved.
    add(detections as u64);
    // The strip folds bursts where the wall does.
    add(u64::from(stacked));
    hash
}

/// The photos on the wall as the loupe's strip takes them. The boxes and the
/// AF area are made here, once per feed, from the payload's own detections.
fn viewer_rows(model: &Model, api: &Api, shown: &Shown) -> Vec<loupe_ctl::FrameRow> {
    // Each photo's card, by its number on the wall, and the one its cover is.
    let mut card_of: HashMap<i64, (i64, bool)> = HashMap::new();
    for (at, stack) in shown.stacks.iter().enumerate() {
        for frame in &stack.frames {
            card_of.insert(frame.id, (at as i64 + 1, frame.id == stack.lead.id));
        }
    }
    let cards = shown.stacks.len() as i64;
    // The payload's detections, by frame: one pass for the whole strip.
    let mut detections: HashMap<i64, Vec<&conrod_view::types::Detection>> = HashMap::new();
    for detection in &model.review.detections {
        detections
            .entry(detection.image_id)
            .or_default()
            .push(detection);
    }
    let mut rows = Vec::with_capacity(shown.frames.len());
    for frame in shown.frames.iter() {
        let Some(row) = model.rows.get(&frame.id) else {
            continue;
        };
        let boxes = detections
            .get(&frame.id)
            .map(|list| {
                let mut boxes: Vec<_> = list
                    .iter()
                    .filter_map(|detection| {
                        Some(loupe_ctl::BoxSpec {
                            id: detection.id,
                            label: review::detection_label(detection),
                            frac: review::box_of(detection, frame)?,
                        })
                    })
                    .collect();
                // What the frame is about leads: F and a zoom by key go to it
                // first.
                let main = review::main_detection(list).map(|main| main.id);
                boxes.sort_by_key(|spec| Some(spec.id) != main);
                boxes
            })
            .unwrap_or_default();
        let candidate = api.preview_candidate(frame.id);
        let thumb = frame
            .thumb_path
            .as_ref()
            .filter(|path| !path.is_empty())
            .map(std::path::PathBuf::from)
            .or_else(|| {
                candidate
                    .as_ref()
                    .map(|p| p.with_file_name(format!("thumb-{}.jpg", frame.id)))
            })
            .or_else(|| api.thumb_path(frame.id))
            .unwrap_or_default();
        // The cached preview only, never a made one: `preview_path`
        // generates missing previews synchronously (a RAW decode and a
        // JPEG encode per frame), and running that here for every frame
        // in a real album parked the window's thread for minutes at
        // start-up — before the first frame was ever drawn, so no window
        // showed at all (L81). The viewer warms the one frame it actually
        // shows (`images::warm`); until that lands it paints the
        // thumbnail, and its resolver upgrades to the cached view once
        // the file exists.
        let view = frame
            .preview_path
            .as_ref()
            .filter(|path| !path.is_empty())
            .map(std::path::PathBuf::from)
            .or(candidate)
            .or_else(|| api.preview_path_cached(frame.id))
            .unwrap_or_else(|| thumb.clone());
        let card = card_of.get(&frame.id);
        let (kept, culled) = crate::models::rows::loupe_flags(&row.thumb);
        rows.push(loupe_ctl::FrameRow {
            id: frame.id,
            name: review::filename(&frame.path).to_string(),
            view,
            thumb,
            aspect: row.aspect,
            width: frame.width.unwrap_or(0) as f64,
            height: frame.height.unwrap_or(0) as f64,
            stars: row.thumb.stars,
            kept,
            picked: row.thumb.picked,
            culled,
            rank: row.thumb.rank,
            boxes,
            af: conrod_view::viewer::af_box(Some(frame)),
            burst: card.map(|(number, _)| (*number, cards)),
            cover: card.is_some_and(|(_, cover)| *cover),
            label_color: row.thumb.label_color,
        });
    }
    rows
}

impl ReviewCtl {
    fn app(&self) -> Option<App> {
        self.app.upgrade()
    }

    /// Whether the grid can take a press: not loading, a frame visible.
    fn can_act(&self) -> bool {
        let model = self.model.borrow();
        conrod_view::grid_guard::can_use_grid(Some(conrod_view::grid_guard::GridGuardInput {
            loading: model.loading,
            frames: Some(&model.row_ids),
        }))
    }

    fn current(&self) -> Option<i64> {
        self.model.borrow().selected
    }

    fn auto_advance(&self) -> bool {
        self.app()
            .map(|app| app.global::<ReviewBodyState>().get_auto_advance())
            .unwrap_or(true)
    }

    /// The album the shell has open, else the engine's real first job when
    /// the shell names none (`-1`), else the album this body was installed
    /// over (a test host with no `jobs` list).
    fn wanted_album(&self) -> Option<i64> {
        if let Some(app) = self.app() {
            let open = app.global::<Shell>().get_job();
            if open >= 0 {
                return Some(i64::from(open));
            }
        }
        let first = self
            .api
            .jobs()
            .ok()
            .as_ref()
            .and_then(Value::as_array)
            .and_then(|jobs| jobs.first())
            .and_then(|job| job.get("id").and_then(Value::as_i64));
        first.or_else(|| Some(self.album.get()).filter(|id| *id >= 0))
    }

    /// Move the body to the shell's album when it changed. The old album's
    /// selection, multi-select, undo/redo history, settled set and viewer
    /// feed all name frames the new payload does not show, so they go with
    /// it; the queue is left alone, because its pending marks name their own
    /// frames and must still reach the engine for that album.
    fn follow_album(&self) -> bool {
        let Some(wanted) = self.wanted_album() else {
            return false;
        };
        if wanted == self.album.get() {
            return false;
        }
        // An error still moves the pane off the old album's payload (a stale
        // read must not stand in for the new one); the next poll fills it.
        let review = self.engine.review(wanted).unwrap_or_default();
        self.switch_album(wanted, review, None);
        true
    }

    /// Land the shell's other album: `derived` carries the facts and keepers
    /// a worker already built from `review`.
    fn switch_album(
        &self,
        wanted: i64,
        review: Review,
        derived: Option<(HashMap<i64, ReviewFrameFacts>, HashSet<i64>)>,
    ) {
        // Any applied payload invalidates a periodic read still out.
        self.payload_token
            .set(self.payload_token.get().wrapping_add(1));
        self.album.set(wanted);
        self.check_line(wanted);
        // An album the list does not know clears the old row: no previous
        // album's shoot type or overrides may stand in for it.
        let job = crate::job_board::row_of(&self.api, wanted);
        *self.job.borrow_mut() = job.clone().unwrap_or_default();
        {
            let mut model = self.model.borrow_mut();
            model.album = wanted;
            model.label_palette = album_palette(&self.job.borrow(), &self.settings.borrow());
            model.loading = false;
            model.review = review;
            model.stamp = None;
            model.selected = None;
            model.picked.clear();
            model.picking = false;
            model.past.clear();
            model.future.clear();
            model.settled.clear();
            model.undo_limit_hit = 0;
            model.warned_limit = false;
            match derived {
                Some((facts, keepers)) => model.rebuild_with(facts, keepers),
                None => model.rebuild(),
            }
            self.counted.set((wanted, model.version));
            // The bar shares this switch, and keeps the group and the order this
            // album has too. The filters were for the last album's photos: this
            // one opens whole.
            let kept = super::review_top::album_changed(wanted, job, model.tally());
            let sort = match kept {
                Some((group, order)) => {
                    model.grouping = group;
                    Sort::parse(&order)
                }
                None => model.filters.sort,
            };
            model.filters = Filters {
                sort,
                newest_after_id: model.review.newest_after_id,
                ..Filters::default()
            };
            model.fixup_selection();
            let shown = model.visible();
            model.prune(&shown);
            model.new_scope();
        }
        // The previous album's cursor and feed are stale: forget them so the
        // publish below re-feeds the loupe and compare and re-tells the pane.
        self.inspector_sent.set(None);
        self.viewer_sig.set(None);
        self.viewer_sel.set(None);
        *self.viewer_cache.borrow_mut() = None;
        self.start_over();
        self.publish();
        // An empty album has no frame for `publish` to feed: clear the old
        // album out of the viewers explicitly, or their strips keep it.
        if self.model.borrow().selected.is_none() {
            if let Some(app) = self.app() {
                loupe_ctl::feed(&app, &[], -1, true);
            }
        }
    }

    /// The album, cursor and the selection/undo sizes a test asserts after an
    /// album switch.
    #[cfg(test)]
    pub fn album_state(&self) -> (i64, Option<i64>, usize, usize, usize, bool) {
        let model = self.model.borrow();
        (
            model.album,
            model.selected,
            model.past.len(),
            model.future.len(),
            model.picked.len(),
            model.picking,
        )
    }

    /// Re-read the album from the engine, keeping the session's selection,
    /// picked frames and history. When the shell has opened another album,
    /// move to it instead of re-reading the one installed over.
    fn refresh(&self) {
        // The body is installed on every run and its timer keeps beating on
        // Settings and Library too. A full album `review` is a synchronous
        // reader/DB read on the window's thread; doing that while the page
        // is not on screen can stall the whole window for seconds (L83).
        // Entering Review re-reads through `review-entered`, and every other
        // caller of `refresh` is already on the Review page.
        if self
            .app()
            .is_none_or(|app| app.global::<crate::AppState>().get_page().as_str() != "review")
        {
            return;
        }
        if self.follow_album() {
            return;
        }
        let started = Instant::now();
        let Ok(payload) = self.engine.review(self.album.get()) else {
            return;
        };
        let facts = review::build_facts(&payload);
        let keepers = stacks::keeper_ids(&payload.frames, &facts);
        crate::ui_trace::span("review-entry-read+derive", started, "review");
        self.apply_payload(payload, facts, keepers);
    }

    /// Apply a payload whose facts and keepers are already built: rebuild the
    /// rows and publish. Used by the synchronous entry read and by the
    /// worker's periodic read.
    fn apply_payload(
        &self,
        payload: Review,
        facts: HashMap<i64, ReviewFrameFacts>,
        keepers: HashSet<i64>,
    ) {
        // Any applied payload (entry read included) invalidates an in-flight
        // periodic read started against the older one.
        self.payload_token
            .set(self.payload_token.get().wrapping_add(1));
        let started = Instant::now();
        {
            let mut model = self.model.borrow_mut();
            model.apply_loaded(payload, facts, keepers);
            model.loading = false;
            model.fixup_selection();
            let shown = model.visible();
            model.prune(&shown);
            model.new_scope();
        }
        crate::ui_trace::span("review-rebuild", started, "review");
        let started = Instant::now();
        self.sync_grid();
        crate::ui_trace::span("sync-grid", started, "review");
        let started = Instant::now();
        self.publish();
        crate::ui_trace::span("publish-only", started, "review");
    }

    /// A worker reply for this controller instance: clear its single
    /// in-flight mark even when the read is stale, so polling can resume;
    /// only a current page/album/edit generation may apply.
    fn apply_async_reply(
        &self,
        instance: u64,
        token: u64,
        album: i64,
        edit_seq: u64,
        loaded: Option<Loaded>,
    ) -> bool {
        let _span = crate::ui_trace::Scope::new("review-apply");
        if self.instance != instance {
            return false;
        }
        if token == self.reading_token.get() {
            self.payload_inflight.set(false);
        }
        let cleared = self.end_loading(token);
        let Some(loaded) = loaded else {
            self.show_loaded(cleared);
            return false;
        };
        if !self.reply_is_current(token, album, edit_seq) {
            self.show_loaded(cleared);
            return false;
        }
        if self.model.borrow().review == loaded.review {
            self.model.borrow_mut().stamp = Some(loaded.stamp);
            self.show_loaded(cleared);
            return false;
        }
        self.apply_payload(loaded.review, loaded.facts, loaded.keepers);
        self.model.borrow_mut().stamp = Some(loaded.stamp);
        true
    }

    /// The read that put the body on its loading overlay is over: drop the
    /// flag when `token` is the read now current. A reply whose token was
    /// overtaken leaves it to the read that overtook it, which sets and clears
    /// it itself, so neither a stale drop nor an error can leave it stuck.
    fn end_loading(&self, token: u64) -> bool {
        if self.payload_token.get() != token {
            return false;
        }
        let mut model = self.model.borrow_mut();
        std::mem::replace(&mut model.loading, false)
    }

    /// A reply that applied nothing still has to take the overlay down and
    /// show what the body holds, which may be the empty state.
    fn show_loaded(&self, cleared: bool) {
        if cleared {
            self.publish();
        }
    }

    /// Whether a periodic reply still belongs to this page, album, read and
    /// local-edit generation. `edit_seq` is monotonic, so an undo that
    /// restores the same history length still invalidates the reply.
    fn reply_is_current(&self, token: u64, album: i64, edit_seq: u64) -> bool {
        self.payload_token.get() == token
            && self.writes_out.get() == 0
            && self.album.get() == album
            && self.edit_seq.get() == edit_seq
            && self
                .app
                .upgrade()
                .is_some_and(|app| app.global::<crate::AppState>().get_page().as_str() == "review")
    }

    /// One periodic follow of the album, off the window thread. Only one runs
    /// at a time; a reply is dropped if the page/album/token moved, and an
    /// unchanged payload rebuilds nothing.
    fn refresh_async(&self) {
        self.read_async(false);
    }

    /// Landing on Review: the same read, but it supersedes one already out
    /// and never waits for the 4 s beat.
    fn enter_async(&self) {
        let album = self
            .app()
            .and_then(|app| self.moved_album(&app))
            .unwrap_or(self.album.get());
        self.check_line(album);
        self.read_async(true);
    }

    /// The same, for a change made under the page that the 4 s beat would
    /// otherwise show late.
    fn refresh_async_forced(&self) {
        self.read_async(true);
    }

    /// Ask the engine whether `album` rejects under another line than the
    /// library's, and show the note when it does.
    fn check_line(&self, album: i64) {
        let (Some(app), Some(exec)) = (self.app(), self.exec.as_ref()) else {
            return;
        };
        crate::screens::reject_line::fetch(&app, exec, album, |app, album, line| {
            let shown = LIVE
                .with(|live| live.borrow().as_ref().and_then(|weak| weak.upgrade()))
                .map(|ctl| ctl.album.get());
            if shown != Some(album) && i64::from(app.global::<Shell>().get_job()) != album {
                return;
            }
            let body = app.global::<ReviewBodyState>();
            match line.filter(|line| line.differs) {
                Some(line) => {
                    let (title, text, action) = conrod_view::reject_line::banner(&line);
                    body.set_line_title(title.into());
                    body.set_line_text(text.into());
                    body.set_line_action(action.into());
                    body.set_line_visible(true);
                }
                None => body.set_line_visible(false),
            }
        });
    }

    /// The album the shell has open when it differs from the one installed.
    fn moved_album(&self, app: &App) -> Option<i64> {
        let open = app.global::<Shell>().get_job();
        (open >= 0)
            .then(|| i64::from(open))
            .filter(|open| *open != self.album.get())
    }

    fn read_async(&self, force: bool) {
        let Some(app) = self.app() else { return };
        if app.global::<crate::AppState>().get_page().as_str() != "review" {
            return;
        }
        let moved = self.moved_album(&app);
        let Some(exec) = self
            .exec
            .as_ref()
            .filter(|_| !(self.sync_reads && (force || moved.is_some())))
        else {
            if force || !self.payload_inflight.get() {
                self.refresh();
            }
            return;
        };
        if !force && moved.is_none() && self.writes_out.get() > 0 {
            return;
        }
        if !force && self.payload_inflight.get() {
            // A read for another album does not hold up a switch, but one
            // already reading for this very switch is not asked twice.
            if moved.is_none() || self.switching.get() == moved {
                return;
            }
        }
        // A wall under the person's hand is not interrupted by a poll: it
        // waits for the scroll to stop (at most a few seconds).
        if !force && moved.is_none() && crate::poll::hold_poll(&self.poll_wait) {
            return;
        }
        let album = moved.unwrap_or(self.album.get());
        let edit_seq = self.edit_seq.get();
        let instance = self.instance;
        // Another album is wanted whole, whatever the window has.
        let known = self.model.borrow().stamp.filter(|_| moved.is_none());
        let seen = self.seen.clone();
        let token = self.payload_token.get().wrapping_add(1);
        self.payload_token.set(token);
        self.reading_token.set(token);
        self.payload_inflight.set(true);
        self.switching.set(moved);
        let want_job = moved.is_some();
        let sent = exec.run_or(
            &app,
            move |engine| {
                let started = Instant::now();
                // An unchanged payload is answered with nothing: the window
                // neither compares nor drops it, and its facts are not built.
                let loaded = match seen.read(&*engine, album, known) {
                    Some(crate::poll::Found::New { stamp, review }) => {
                        let facts = review::build_facts(&review);
                        let keepers = stacks::keeper_ids(&review.frames, &facts);
                        Some(Loaded {
                            stamp,
                            review: *review,
                            facts,
                            keepers,
                        })
                    }
                    Some(crate::poll::Found::Same) | None => None,
                };
                crate::ui_trace::span("review-read+derive", started, "review");
                loaded
            },
            move |_app, loaded: Option<Loaded>| {
                let Some(ctl) =
                    LIVE.with(|live| live.borrow().as_ref().and_then(|weak| weak.upgrade()))
                else {
                    return;
                };
                if want_job {
                    let _ = ctl.apply_switch_reply(instance, token, album, loaded);
                } else {
                    let _ = ctl.apply_async_reply(instance, token, album, edit_seq, loaded);
                }
            },
            // The engine panicked: the same as a read that failed, so the
            // in-flight mark, the loading plate and the 4 s polling all come
            // back instead of waiting on a reply that will not come.
            move |_app| {
                let Some(ctl) =
                    LIVE.with(|live| live.borrow().as_ref().and_then(|weak| weak.upgrade()))
                else {
                    return;
                };
                ctl.read_failed(instance, token, album, edit_seq, want_job);
            },
        );
        if !sent {
            self.payload_inflight.set(false);
            self.switching.set(None);
            return;
        }
        // Another album's frames, or none yet, are not what the person asked
        // for: the body says it is loading until the read lands.
        let stale_view = moved.is_some() || self.model.borrow().review.frames.is_empty();
        if (force || moved.is_some()) && stale_view {
            self.model.borrow_mut().loading = true;
            self.publish();
        }
    }

    /// The engine panicked on a read: it ends as a read that failed.
    fn read_failed(&self, instance: u64, token: u64, album: i64, edit_seq: u64, switch: bool) {
        if switch {
            let _ = self.apply_switch_reply(instance, token, album, None);
        } else {
            let _ = self.apply_async_reply(instance, token, album, edit_seq, None);
        }
    }

    /// The reply to a read for the album the shell moved to. An error still
    /// moves the pane off the old album's payload (a stale read must not
    /// stand in for the new one); the next poll fills it.
    fn apply_switch_reply(
        &self,
        instance: u64,
        token: u64,
        album: i64,
        loaded: Option<Loaded>,
    ) -> bool {
        if self.instance != instance {
            return false;
        }
        if token == self.reading_token.get() {
            self.payload_inflight.set(false);
            self.switching.set(None);
        }
        let cleared = self.end_loading(token);
        if self.payload_token.get() != token || self.album.get() == album {
            self.show_loaded(cleared);
            return false;
        }
        let current = self.app().is_some_and(|app| {
            app.global::<crate::AppState>().get_page().as_str() == "review"
                && self.moved_album(&app) == Some(album)
        });
        if !current {
            self.show_loaded(cleared);
            return false;
        }
        match loaded {
            Some(loaded) => {
                self.switch_album(album, loaded.review, Some((loaded.facts, loaded.keepers)))
            }
            None => self.switch_album(album, Review::default(), None),
        }
        true
    }

    /// Write one decision through the serial queue, then drain it: the queue
    /// keeps press order and a failed write is reported, not swallowed. A
    /// change that clears a value (an undo of a star) is sent directly after
    /// the queue, because the queue only carries plain values. The end of
    /// the write goes to [`Self::finish_save`] with `tracking`: what to put
    /// back and un-record when the engine refuses a mark, and the success
    /// words to say only once it has taken the batch.
    fn save_tracked(&self, changes: &[Change], tracking: SaveTracking) {
        let mut direct = Vec::new();
        {
            let mut model = self.model.borrow_mut();
            for change in changes {
                if change.touched == touched(&change.values) {
                    model.queue.enqueue(change.id, change.values.clone());
                } else {
                    direct.push(change.clone());
                }
            }
        }
        if let (Some(writer), Some(app)) = (&self.writer, self.app()) {
            let mut jobs: Vec<(i64, Value)> = Vec::new();
            self.model.borrow_mut().queue.drain_with(
                |id, values| {
                    jobs.push((id, engine_values(&values)));
                    Ok::<(), String>(())
                },
                |_| {},
            );
            jobs.extend(direct.iter().map(|change| (change.id, change.send())));
            let album = self.album.get();
            if jobs.is_empty() {
                self.finish_save(album, &tracking, &[], None);
                return;
            }
            let all: Vec<i64> = jobs.iter().map(|(id, _)| *id).collect();
            let done_tracking = tracking.clone();
            self.writes_out.set(self.writes_out.get() + 1);
            let sent = writer.run_or(
                &app,
                move |engine| {
                    let api = Api::new(engine);
                    let mut failed_ids: Vec<i64> = Vec::new();
                    let mut error: Option<String> = None;
                    for (id, values) in jobs {
                        if let Err(e) = api.mark(id, values) {
                            failed_ids.push(id);
                            error = Some(e.to_string());
                        }
                    }
                    (failed_ids, error)
                },
                move |_app, (failed_ids, error)| save_done(album, done_tracking, failed_ids, error),
                // A panic in the engine ends the batch as fully refused: the
                // count comes back down in `save_done` (or no read would ever
                // run again) and every frame is put back.
                move |_app| {
                    save_done(
                        album,
                        tracking,
                        all,
                        Some(t("The engine stopped while saving.", None, None)),
                    )
                },
            );
            if !sent {
                self.writes_out.set(self.writes_out.get().saturating_sub(1));
            }
            return;
        }
        let mut failed_ids: Vec<i64> = Vec::new();
        let mut error: Option<String> = None;
        {
            let mut model = self.model.borrow_mut();
            let api = &self.api;
            model.queue.drain_with(
                |id, values| -> Result<(), anyhow::Error> {
                    match api.mark(id, engine_values(&values)) {
                        Ok(_) => Ok(()),
                        Err(e) => {
                            failed_ids.push(id);
                            Err(e)
                        }
                    }
                },
                |e| error = Some(e.to_string()),
            );
        }
        for change in direct {
            if let Err(e) = self.api.mark(change.id, change.send()) {
                failed_ids.push(change.id);
                error = Some(e.to_string());
            }
        }
        let album = self.album.get();
        self.finish_save(album, &tracking, &failed_ids, error.as_deref());
    }

    /// The end of a save, on the window thread: refused frames go back the
    /// way the bulk bar puts them back, a batch nothing of which landed
    /// leaves no history step (an undo or redo gets its step back), and the
    /// success words are said only when the engine took the whole batch.
    fn finish_save(
        &self,
        album: i64,
        tracking: &SaveTracking,
        failed_ids: &[i64],
        error: Option<&str>,
    ) {
        let failed: HashSet<i64> = failed_ids.iter().copied().collect();
        if album == self.album.get() && !failed_ids.is_empty() {
            let restore: HashMap<i64, UndoChange> = tracking
                .entries
                .iter()
                .map(|entry| (entry.id, entry.clone()))
                .collect();
            let mut model = self.model.borrow_mut();
            for id in failed_ids {
                if let Some(entry) = restore.get(id) {
                    let back = match tracking.op {
                        SaveOp::Undo => entry.after.clone(),
                        _ => entry.restore.clone(),
                    };
                    model.patch(&Change::replay(entry.id, back, &entry.after));
                }
            }
            // Nothing landed: the step this batch moved must not stand. A
            // landed part keeps its step, as the bulk bar's does; the
            // put-back above already restored the refused frames.
            if tracking.step.is_some()
                && !tracking.entries.is_empty()
                && tracking
                    .entries
                    .iter()
                    .all(|entry| failed.contains(&entry.id))
            {
                match tracking.op {
                    SaveOp::Mark => {
                        if model.past.last() == tracking.step.as_ref() {
                            model.past.pop();
                        }
                    }
                    SaveOp::Undo => {
                        if model.future.last() == tracking.step.as_ref() {
                            if let Some(step) = model.future.pop() {
                                model.past.push(step);
                            }
                        }
                    }
                    SaveOp::Redo => {
                        if model.past.last() == tracking.step.as_ref() {
                            if let Some(step) = model.past.pop() {
                                model.future.push(step);
                            }
                        }
                    }
                }
            }
            // The put-back patched the frames; the grid rows, facts and
            // keepers still show the refused marks until they are rebuilt.
            model.rebuild_marks(failed_ids);
            drop(model);
            self.tell_pane(failed_ids);
            self.sync_grid();
            self.publish();
        }
        let Some(app) = self.app() else { return };
        if failed_ids.is_empty() {
            if let Some((words, name)) = &tracking.toast {
                crate::toast(
                    &app,
                    &t(words, Some(&[("photo", name.clone())]), None),
                    false,
                );
            }
        } else {
            let text = error.map(str::to_string).unwrap_or_else(|| {
                tn(
                    "1 photo could not be marked and was put back",
                    "{n} photos could not be marked and were put back",
                    failed_ids.len() as f64,
                    Some(&[("n", failed_ids.len().to_string())]),
                    None,
                )
            });
            crate::toast(&app, &text, true);
        }
    }

    /// Apply a change list locally at once, then store it: the grid and the
    /// cursor are truthful immediately. `tracking` says what the end of the
    /// write puts back when the engine refuses a mark.
    fn apply_many(&self, changes: Vec<Change>, tracking: SaveTracking) {
        if changes.is_empty() {
            return;
        }
        let ids: Vec<i64> = changes.iter().map(|change| change.id).collect();
        {
            let mut model = self.model.borrow_mut();
            for change in &changes {
                model.patch(change);
            }
            if let Some(stacks) = self.stacks.borrow().as_ref() {
                stacks.let_go();
            }
            model.rebuild_marks(&ids);
        }
        self.tell_pane(&ids);
        self.save_tracked(&changes, tracking);
        self.sync_grid();
        self.publish();
    }

    /// The right pane has the album's photos too: the marks of `ids` go on its
    /// copies at once.
    fn tell_pane(&self, ids: &[i64]) {
        let model = self.model.borrow();
        crate::screens::inspector::follow_marks(ids.iter().filter_map(|&id| model.marks(id)));
    }

    /// One undo step for any number of frames. `toast` is the success word
    /// for the batch, said by the save's end only when the engine took it.
    fn mark_many(&self, changes: Vec<Change>, toast: Option<(String, String)>) {
        if changes.is_empty() || self.model.borrow().loading {
            return;
        }
        let hit = self.model.borrow().undo_limit_hit;
        let (entries, step) = {
            let mut model = self.model.borrow_mut();
            let entries: Vec<UndoChange> =
                changes.iter().map(|change| model.entry(change)).collect();
            model.record(entries.clone(), "batch");
            let step = model.past.last().cloned();
            (entries, step)
        };
        self.warn_limit(hit);
        self.apply_many(
            changes,
            SaveTracking {
                entries,
                step,
                op: SaveOp::Mark,
                toast,
            },
        );
    }

    /// Say once that the oldest decisions stopped being undoable, as React's
    /// `undoLimitHit` effect does.
    fn warn_limit(&self, before: u64) {
        let after = self.model.borrow().undo_limit_hit;
        if after > before {
            if let Some(app) = self.app() {
                crate::toast(
                    &app,
                    &t(
                        "Undo limit reached. The oldest decisions can no longer be undone.",
                        None,
                        None,
                    ),
                    false,
                );
            }
        }
    }

    /// A bulk edit: optimistic, one mark per frame, failures put back. The
    /// marks go through the same serial writer as a single decision, so a bulk
    /// bar over a big selection never holds the window while the engine writes;
    /// the answer, a toast and any put-back, comes when the writer replies.
    fn mark_batch(&self, changes: Vec<Change>) {
        if changes.is_empty() || self.model.borrow().loading {
            return;
        }
        let hit = self.model.borrow().undo_limit_hit;
        let ids: Vec<i64> = changes.iter().map(|change| change.id).collect();
        let (entries, step) = {
            let mut model = self.model.borrow_mut();
            let entries: Vec<UndoChange> =
                changes.iter().map(|change| model.entry(change)).collect();
            model.record(entries.clone(), "bulk");
            let step = model.past.last().and_then(|entry| entry.group.clone());
            for change in &changes {
                model.patch(change);
            }
            if let Some(stacks) = self.stacks.borrow().as_ref() {
                stacks.let_go();
            }
            model.rebuild_marks(&ids);
            (entries, step)
        };
        self.tell_pane(&ids);
        self.warn_limit(hit);
        self.sync_grid();
        self.publish();
        let album = self.album.get();
        if let (Some(writer), Some(app)) = (&self.writer, self.app()) {
            let jobs: Vec<(i64, Value)> = changes
                .iter()
                .map(|change| (change.id, change.send()))
                .collect();
            let all: Vec<i64> = jobs.iter().map(|(id, _)| *id).collect();
            let (done_entries, lost_entries) = (entries.clone(), entries);
            let (done_step, lost_step) = (step.clone(), step);
            self.writes_out.set(self.writes_out.get() + 1);
            let sent = writer.run_or(
                &app,
                move |engine| {
                    let api = Api::new(engine);
                    let mut failed = Vec::new();
                    for (id, values) in jobs {
                        if api.mark(id, values).is_err() {
                            failed.push(id);
                        }
                    }
                    failed
                },
                move |_app, failed: Vec<i64>| batch_done(album, done_entries, done_step, failed),
                // The engine panicked part-way: nothing is known to have landed.
                move |_app| batch_done(album, lost_entries, lost_step, all),
            );
            if !sent {
                self.writes_out.set(self.writes_out.get().saturating_sub(1));
            }
            return;
        }
        let mut failed = Vec::new();
        for change in &changes {
            if self.api.mark(change.id, change.send()).is_err() {
                failed.push(change.id);
            }
        }
        self.finish_batch(album, &entries, step.as_deref(), failed);
    }

    /// The end of a bulk edit: put back the frames the engine refused, then
    /// say how it went. `step` is the undo step this batch pushed, so a
    /// fully refused batch removes its own step by identity, not whatever a
    /// later mark put on top of the history in the meantime.
    fn finish_batch(
        &self,
        album: i64,
        entries: &[UndoChange],
        step: Option<&str>,
        failed: Vec<i64>,
    ) {
        if album == self.album.get() {
            if !failed.is_empty() {
                let restore: HashMap<i64, UndoChange> = entries
                    .iter()
                    .map(|entry| (entry.id, entry.clone()))
                    .collect();
                let mut model = self.model.borrow_mut();
                for id in &failed {
                    if let Some(entry) = restore.get(id) {
                        model.patch(&Change::replay(
                            entry.id,
                            entry.restore.clone(),
                            &entry.after,
                        ));
                    }
                }
                // Nothing landed: do not leave an undo step that would do
                // nothing. Remove this batch's own step, wherever later
                // marks have buried it, never the newest step on top.
                if failed.len() == entries.len() {
                    if let Some(at) = step.and_then(|step| {
                        model
                            .past
                            .iter()
                            .rposition(|entry| entry.group.as_deref() == Some(step))
                    }) {
                        model.past.remove(at);
                    }
                }
                model.rebuild_marks(&failed);
                drop(model);
                self.tell_pane(&failed);
            }
            self.sync_grid();
            self.publish();
        }
        let Some(app) = self.app() else { return };
        if !failed.is_empty() {
            crate::toast(
                &app,
                &tn(
                    "1 photo could not be marked and was put back",
                    "{n} photos could not be marked and were put back",
                    failed.len() as f64,
                    Some(&[("n", failed.len().to_string())]),
                    None,
                ),
                true,
            );
        } else {
            crate::toast(
                &app,
                &tn(
                    "1 photo updated",
                    "{n} photos updated",
                    entries.len() as f64,
                    Some(&[("n", entries.len().to_string())]),
                    None,
                ),
                false,
            );
        }
    }

    /// Undo one decision; returns the frame the view goes back to.
    fn undo(&self) -> Option<i64> {
        let step = {
            let mut model = self.model.borrow_mut();
            let step = undo::undo(
                std::mem::take(&mut model.past),
                std::mem::take(&mut model.future),
            )?;
            model.past = step.past.clone();
            model.future = step.future.clone();
            step
        };
        let changes: Vec<Change> = step
            .entry
            .changes
            .iter()
            .map(|change| Change::replay(change.id, change.restore.clone(), &change.after))
            .collect();
        let name = self.name_of(step.entry.id);
        self.apply_many(
            changes,
            SaveTracking {
                entries: step.entry.changes.clone(),
                step: Some(step.entry.clone()),
                op: SaveOp::Undo,
                toast: Some(("Undone · {photo}".into(), name)),
            },
        );
        Some(step.entry.id)
    }

    fn redo(&self) -> Option<i64> {
        let step = {
            let mut model = self.model.borrow_mut();
            let step = undo::redo(
                std::mem::take(&mut model.past),
                std::mem::take(&mut model.future),
            )?;
            model.past = step.past.clone();
            model.future = step.future.clone();
            step
        };
        let changes: Vec<Change> = step
            .entry
            .changes
            .iter()
            .map(|change| Change::replay(change.id, change.after.clone(), &change.after))
            .collect();
        let name = self.name_of(step.entry.id);
        self.apply_many(
            changes,
            SaveTracking {
                entries: step.entry.changes.clone(),
                step: Some(step.entry.clone()),
                op: SaveOp::Redo,
                toast: Some(("Redone · {photo}".into(), name)),
            },
        );
        Some(step.entry.id)
    }

    /// React's `decide`: mark, then say what happened.
    fn decide(&self, change: Change) {
        let id = change.id;
        if !self.can_act() {
            return;
        }
        let values = change.values.clone();
        let was_culled = self
            .model
            .borrow()
            .fact(id)
            .map(|fact| fact.cull.is_some())
            .unwrap_or(false);
        let name = self.name_of(id);
        // The success word waits for the save's end: only what the engine
        // took is said to have happened.
        let toast = if values.picked == Some(true) {
            Some(("Kept · {photo}".to_string(), name))
        } else if values.rejected == Some(true) {
            Some(("Rejected · {photo}".to_string(), name))
        } else if values.rejected == Some(false) && was_culled {
            Some(("Restored · {photo}".to_string(), name))
        } else {
            None
        };
        self.mark_many(vec![change], toast);
    }

    fn name_of(&self, id: i64) -> String {
        self.model
            .borrow()
            .frame(id)
            .map(|frame| review::filename(&frame.path).to_string())
            .unwrap_or_else(|| "photo".to_string())
    }

    /// Push frame `id` to the cursor of the wall in use, quietly. The other
    /// one is fed the frame along with its rows when the group changes
    /// (`sync_grid`), so it never comes back on the row it was left on.
    fn sync_cursors(&self, id: i64) {
        if self.model.borrow().stacked() {
            if let Some(stacks) = self.stacks.borrow().as_ref() {
                stacks.sync_to_id(id);
            }
        } else if let Some(grid) = self.grid.borrow().as_ref() {
            grid.sync_to_id(id);
        }
    }

    /// Move the cursor and its wall. `Model.selected` (a frame id) is
    /// authoritative: every writer goes through here, and the wall
    /// follows it without announcing back.
    fn go_to(&self, id: Option<i64>) {
        let Some(id) = id else { return };
        {
            let mut model = self.model.borrow_mut();
            if model.frame(id).is_none() {
                return;
            }
            model.selected = Some(id);
        }
        self.sync_cursors(id);
        self.publish_selection();
    }

    /// The surface the keys move through, its cursor on Review's frame first:
    /// a grid another surface left behind never steps from a stale card.
    fn wall(&self) -> Option<Wall> {
        if !self.can_act() {
            return None;
        }
        let id = self.current()?;
        if !self.on_grid() {
            return Some(Wall::Loupe(id));
        }
        if self.model.borrow().stacked() {
            let stacks = self.stacks.borrow().clone()?;
            stacks.sync_to_id(id).then_some(Wall::Stacks(stacks))
        } else {
            let grid = self.grid.borrow().clone()?;
            grid.sync_to_id(id).then_some(Wall::Flat)
        }
    }

    /// Whether Review shows its grid, and not the loupe.
    fn on_grid(&self) -> bool {
        self.app().is_some_and(|app| {
            let view = app.global::<Shell>().get_review_view();
            view.is_empty() || view == "grid"
        })
    }

    /// ← / →: the card or frame before or after. `held` is a key held down.
    fn step_frame(&self, delta: i32, held: bool) {
        match self.wall() {
            Some(Wall::Stacks(stacks)) => stacks.step(delta, held),
            Some(Wall::Flat) => self.flat(|grid| grid.invoke_arrow(delta, 0, false)),
            Some(Wall::Loupe(id)) => {
                let next = {
                    let model = self.model.borrow();
                    let at = model.row_ids.iter().position(|&frame| frame == id);
                    at.and_then(|at| at.checked_add_signed(delta as isize))
                        .and_then(|to| model.row_ids.get(to).copied())
                };
                self.go_to(next);
            }
            None => {}
        }
    }

    /// ↑ / ↓: the row above or below in a grid, the burst before or after in
    /// the loupe.
    fn step_row(&self, delta: i32) {
        match self.wall() {
            Some(Wall::Stacks(stacks)) => stacks.row_step(delta),
            Some(Wall::Flat) => self.flat(|grid| grid.invoke_arrow(0, delta, false)),
            Some(Wall::Loupe(_)) => self.jump_stack(delta as i64),
            None => {}
        }
    }

    /// Tab / Shift+Tab: done with this burst.
    fn step_burst(&self, delta: i32) {
        match self.wall() {
            Some(Wall::Stacks(stacks)) => stacks.burst_step(delta),
            Some(_) => self.jump_stack(delta as i64),
            None => {}
        }
    }

    /// Home / End: the wall's ends, or the open burst's, as in the loupe.
    fn jump(&self, end: bool) {
        match self.wall() {
            Some(Wall::Stacks(stacks)) => stacks.jump(end),
            Some(Wall::Flat) => self.flat(|grid| grid.invoke_jump(end, false)),
            Some(Wall::Loupe(id)) => {
                let to = self.model.borrow().stack_of(id).and_then(|stack| {
                    let frames = &stack.frames;
                    if end { frames.last() } else { frames.first() }.map(|frame| frame.id)
                });
                self.go_to(to);
            }
            None => {}
        }
    }

    /// Page Up / Page Down. The loupe has no page.
    fn page(&self, dir: i32) {
        match self.wall() {
            Some(Wall::Stacks(stacks)) => stacks.page(dir),
            Some(Wall::Flat) => self.flat(|grid| grid.invoke_page(dir, false)),
            _ => {}
        }
    }

    /// Enter: a shut burst opens, any other frame goes to the loupe.
    fn enter(&self) {
        match self.wall() {
            Some(Wall::Stacks(stacks)) => stacks.enter(),
            Some(Wall::Flat) => {
                if let (Some(app), Some(id)) = (self.app(), self.current()) {
                    open_in_loupe(&app, id);
                }
            }
            _ => {}
        }
    }

    fn flat(&self, act: impl FnOnce(GridState<'_>)) {
        if let Some(app) = self.app() {
            act(app.global::<GridState>());
        }
    }

    /// Shift with a cursor key: a run of picked photos on the flat grid, and
    /// the plain step everywhere else.
    fn extend(&self, act: impl FnOnce(GridState<'_>), plain: impl FnOnce(&Self)) {
        if matches!(self.wall(), Some(Wall::Flat)) {
            self.flat(act);
        } else {
            plain(self);
        }
    }

    fn jump_stack(&self, delta: i64) {
        if !self.can_act() {
            return;
        }
        let next = {
            let model = self.model.borrow();
            stacks::step_stack(&model.stacks(), model.selected, delta)
        };
        if let Some(next) = next {
            self.go_to(Some(next));
        }
    }

    fn jump_undecided(&self) {
        if !self.can_act() {
            return;
        }
        let next = {
            let model = self.model.borrow();
            let frames = model.visible();
            let undecided =
                |frame: &Frame| stacks::decision_of(frame, model.fact(frame.id)) == "undecided";
            if !model.stacked() {
                let base = model.selected;
                base.and_then(|id| stacks::next_undecided(&frames, id, undecided, 1, true))
                    .or_else(|| {
                        frames
                            .iter()
                            .find(|frame| undecided(frame))
                            .map(|frame| frame.id)
                    })
            } else {
                let stack_list = model.stacks();
                let leads: Vec<Frame> = stack_list.iter().map(|stack| stack.lead.clone()).collect();
                let by_lead: HashMap<i64, Stack> = stack_list
                    .iter()
                    .map(|stack| (stack.lead.id, stack.clone()))
                    .collect();
                let stack_undecided = |frame: &Frame| {
                    by_lead.get(&frame.id).is_some_and(|stack| {
                        !stack.frames.iter().any(|f| f.picked != 0)
                            && stack.frames.iter().any(&undecided)
                    })
                };
                let current = model.selected.and_then(|id| {
                    stack_list
                        .iter()
                        .find(|stack| stack.frames.iter().any(|f| f.id == id))
                        .map(|stack| stack.lead.id)
                });
                match current {
                    Some(id) => stacks::next_undecided(&leads, id, stack_undecided, 1, true),
                    None => leads
                        .iter()
                        .find(|frame| stack_undecided(frame))
                        .map(|frame| frame.id),
                }
            }
        };
        if let Some(next) = next {
            self.go_to(Some(next));
        }
    }

    /// Where the cursor goes after P/X: X to the next undecided frame of the
    /// burst (then the next burst), P to the next burst.
    fn advance_from(&self, id: i64, values: &MarkValues) -> Option<i64> {
        let model = self.model.borrow();
        if !model.stacked() {
            return stacks::step_flat(&model.visible(), Some(id), 1);
        }
        let stack = model.stack_of(id)?;
        if values.rejected == Some(true) {
            let within = stacks::next_undecided(
                &stack.frames,
                id,
                |frame| {
                    frame.id != id
                        && !model.settled.contains(&frame.id)
                        && stacks::decision_of(frame, model.fact(frame.id)) == "undecided"
                },
                1,
                false,
            );
            if within.is_some() {
                return within;
            }
        }
        let next = stacks::step_stack(&model.stacks(), Some(id), 1);
        if next == Some(id) {
            None
        } else {
            next
        }
    }

    /// A star pressed in compare.
    #[cfg(test)]
    pub(crate) fn mark_stars(&self, id: i64, stars: i32) {
        if !self.can_act() {
            return;
        }
        self.model.borrow_mut().settled.insert(id);
        self.decide(Change {
            id,
            values: MarkValues {
                stars: Some(stars as i64),
                ..MarkValues::default()
            },
            touched: Touched {
                stars: true,
                rejected: false,
                picked: false,
            },
        });
    }

    /// P / X on the current frame, with React's auto-advance.
    fn mark_current(&self, values: MarkValues) {
        let mask = touched(&values);
        let decided = values.picked == Some(true) || values.rejected == Some(true);
        self.mark_current_masked(values, mask, decided);
    }

    /// A press whose touched keys are known: a clear touches a key even when
    /// its value is null. One that `decided` the photo is done with it.
    fn mark_current_masked(&self, values: MarkValues, mask: Touched, decided: bool) {
        if !self.can_act() {
            return;
        }
        let Some(target) = self.current() else { return };
        self.model.borrow_mut().settled.insert(target);
        let next = if decided && self.auto_advance() {
            self.advance_from(target, &values)
        } else {
            None
        };
        self.decide(Change {
            id: target,
            values,
            touched: mask,
        });
        if next.is_some() {
            self.go_to(next);
        } else if self.current() == Some(target) {
            // The burst may have another cover now: the wall still shows the
            // frame the press was for.
            self.sync_cursors(target);
        }
    }

    /// The flat grid, for a pick. Picking needs a cell of its own for every
    /// photo: on the burst wall this says how to get one.
    fn pick_grid(&self) -> Option<Rc<grid_ctl::GridCtl>> {
        if !self.model.borrow().stacked() {
            return self.grid.borrow().clone();
        }
        if let Some(app) = self.app() {
            crate::toast(
                &app,
                &t(
                    "Switch Group to Individual photos to select several photos.",
                    None,
                    None,
                ),
                false,
            );
        }
        None
    }

    /// The toolbar's Select button: Select mode on, or off with nothing
    /// picked.
    fn toggle_selecting(&self) {
        if let Some(grid) = self.pick_grid() {
            grid.set_selecting(!grid.selecting());
        }
    }

    /// S: the current photo in or out of the picks.
    fn toggle_picked(&self) {
        if !self.on_grid() || !self.can_act() {
            return;
        }
        if let Some(grid) = self.pick_grid() {
            grid.toggle_picked();
        }
    }

    /// Ctrl+A: every photo the filter shows.
    fn select_all(&self) {
        if !self.on_grid() || !self.can_act() {
            return;
        }
        if let Some(grid) = self.pick_grid() {
            grid.select_all();
        }
    }

    /// A decision key with photos picked is for all of them, not for the one
    /// under the cursor. A second press takes the first back, as on one photo.
    fn mark_picks(&self, action: &str) -> bool {
        if !self.on_grid() || self.model.borrow().stacked() {
            return false;
        }
        let undo = {
            let model = self.model.borrow();
            if model.picked.is_empty() {
                return false;
            }
            let all = |on: &dyn Fn(&Frame) -> bool| {
                model
                    .picked
                    .iter()
                    .all(|id| model.frame(*id).is_some_and(on))
            };
            match action {
                "keep" => all(&|frame| frame.picked != 0),
                "cull" => all(&|frame| stacks::is_rejected(frame, model.fact(frame.id))),
                _ => false,
            }
        };
        self.bulk_apply(match action {
            "keep" if undo => "unkeep",
            "cull" if undo => "restore",
            action => action,
        });
        true
    }

    /// What a press of keep or reject means for frame `id`: a second press
    /// takes the first back.
    fn toggled(&self, id: i64, keep: bool) -> Option<MarkValues> {
        let model = self.model.borrow();
        let frame = model.frame(id)?;
        Some(if keep {
            if frame.picked != 0 {
                MarkValues {
                    picked: Some(false),
                    ..MarkValues::default()
                }
            } else {
                strip_values(Some(frame), "keep")
            }
        } else if stacks::is_rejected(frame, model.fact(id)) {
            model.restored(id)?
        } else {
            MarkValues {
                rejected: Some(true),
                ..MarkValues::default()
            }
        })
    }

    fn rejected(&self, id: i64) -> bool {
        let model = self.model.borrow();
        model
            .frame(id)
            .is_some_and(|frame| stacks::is_rejected(frame, model.fact(id)))
    }

    /// P and X on the current frame: keeper or reject, each undone by a
    /// second press, with the decision, the toast and the advance in one path.
    fn toggle_mark(&self, action: &str) {
        let id = self.current();
        let values = match action {
            "keep" | "cull" => match id.and_then(|id| self.toggled(id, action == "keep")) {
                Some(values) => values,
                None => return,
            },
            stars => {
                let frame = id.and_then(|id| self.model.borrow().frame(id).cloned());
                strip_values(frame.as_ref(), stars)
            }
        };
        if action == "clear" {
            // A clear touches the stars too: the engine's rating comes back,
            // so the value goes even though it is null.
            self.mark_current_masked(values, Touched::ALL, false);
        } else if action == "cull" && id.is_some_and(|id| self.rejected(id)) {
            // A reject taken back is to be looked at, not left behind.
            let mask = touched(&values);
            self.mark_current_masked(values, mask, false);
        } else {
            self.mark_current(values);
        }
    }

    /// A decision made on `id` in the right pane: what its key does, but for the
    /// advance. The pointer is on the button, and the photo it is for stays.
    fn press(&self, id: i64, action: &str) {
        if !self.can_act() {
            return;
        }
        let change = match action {
            "keep" | "cull" => self
                .toggled(id, action == "keep")
                .map(|values| Change::plain(id, values)),
            "clear" => Some(Change {
                id,
                values: strip_values(None, "clear"),
                touched: Touched::ALL,
            }),
            stars => Some(Change::plain(id, strip_values(None, stars))),
        };
        if let Some(change) = change {
            self.model.borrow_mut().settled.insert(id);
            self.decide(change);
        }
    }

    /// The bulk bar: one batch over every picked frame.
    fn bulk_apply(&self, action: &str) {
        if action == "clear-selection" {
            if let Some(grid) = self.grid.borrow().as_ref() {
                grid.clear_picks();
            }
            return;
        }
        if action == "all" {
            self.select_all();
            return;
        }
        if !self.can_act() {
            return;
        }
        let values = strip_values(None, action);
        let ids: Vec<i64> = {
            let model = self.model.borrow();
            let shown: HashSet<i64> = model.visible().iter().map(|f| f.id).collect();
            model
                .picked
                .iter()
                .copied()
                .filter(|id| shown.contains(id))
                .collect()
        };
        if ids.is_empty() {
            return;
        }
        let changes: Vec<Change> = if action == "clear" {
            ids.iter()
                .map(|id| Change {
                    id: *id,
                    values: values.clone(),
                    touched: Touched::ALL,
                })
                .collect()
        } else if action == "restore" {
            let model = self.model.borrow();
            ids.iter()
                .filter_map(|&id| Some(Change::plain(id, model.restored(id)?)))
                .collect()
        } else {
            bulk::bulk_changes(&ids, &values)
                .into_iter()
                .map(|change| Change::plain(change.id, change.values))
                .collect()
        };
        self.mark_batch(changes);
    }

    /// B / Shift+B: one stack decision as one undo step, then the next stack
    /// that still has undecided frames.
    fn stack_action(&self, keep: bool) {
        if let Some(target) = self.current() {
            self.stack_decide(target, keep, true);
        }
    }

    /// A burst decision made in the right pane on `id`: the same stack
    /// decision as `B`, but the photo it is for stays on show (the pointer
    /// is on the button).
    fn burst_press(&self, id: i64, keep: bool) {
        self.stack_decide(id, keep, false);
    }

    fn stack_decide(&self, target: i64, keep: bool, advance: bool) {
        if !self.can_act() {
            return;
        }
        let (changes, next) = {
            let model = self.model.borrow();
            let Some(frame) = model.frame(target) else {
                return;
            };
            let members = model.stack_frames_of(frame);
            let changes = decisions::stack_decision(
                &members,
                if keep {
                    KeepId::Frame(target)
                } else {
                    KeepId::Cull
                },
            );
            let settled: HashSet<i64> = changes.iter().map(|change| change.id).collect();
            let current_lead = model.stack_of(target).map(|stack| stack.lead.id);
            let nav = model.stacks();
            let by_lead: HashMap<i64, Stack> = nav
                .iter()
                .map(|stack| (stack.lead.id, stack.clone()))
                .collect();
            let holds = |lead: &Frame| {
                by_lead.get(&lead.id).is_some_and(|stack| {
                    stack.frames.iter().any(|frame| {
                        !settled.contains(&frame.id)
                            && stacks::decision_of(frame, model.fact(frame.id)) == "undecided"
                    })
                })
            };
            let leads: Vec<Frame> = nav.iter().map(|stack| stack.lead.clone()).collect();
            let next = current_lead
                .and_then(|lead| stacks::next_undecided(&leads, lead, holds, 1, true))
                .filter(|next| Some(*next) != current_lead);
            let changes: Vec<Change> = changes
                .into_iter()
                .map(|change| Change::plain(change.id, from_decisions(&change.values)))
                .collect();
            (changes, next)
        };
        self.mark_many(changes, None);
        if advance {
            if let Some(next) = next {
                self.go_to(Some(next));
            }
        }
    }

    /// The shell forwarded a Review verb (undo, next burst, a stack action,
    /// stars): answer it here, where the frames are.
    fn hotkey(&self, name: &str, arg: i32) {
        match name {
            "undo" => {
                if let Some(id) = self.undo() {
                    self.after_history(id);
                }
            }
            "redo" => {
                if let Some(id) = self.redo() {
                    self.after_history(id);
                }
            }
            "step-frame" => self.step_frame(arg, false),
            "step-frame-held" => self.step_frame(arg, true),
            "step-row" => self.step_row(arg),
            "extend-frame" => self.extend(
                |grid| grid.invoke_arrow(arg, 0, true),
                |ctl| ctl.step_frame(arg, false),
            ),
            "extend-row" => self.extend(
                |grid| grid.invoke_arrow(0, arg, true),
                |ctl| ctl.step_row(arg),
            ),
            "extend-jump" => self.extend(
                |grid| grid.invoke_jump(arg != 0, true),
                |ctl| ctl.jump(arg != 0),
            ),
            "extend-page" => self.extend(|grid| grid.invoke_page(arg, true), |ctl| ctl.page(arg)),
            "next-burst" => self.step_burst(arg),
            "jump" => self.jump(arg != 0),
            "page" => self.page(arg),
            "enter" => self.enter(),
            "next-undecided" => self.jump_undecided(),
            "stack-keep" => self.stack_action(true),
            "stack-cull" => self.stack_action(false),
            // P / X from the root hotkeys: the strip's own toggle on the
            // current frame, whichever grid is showing (stacked or flat),
            // so the decision, the toast and the advance are one path.
            "keep" | "cull" => {
                if !self.mark_picks(name) {
                    self.toggle_mark(name);
                }
            }
            // The pill on a card or on a frame of the open burst: that frame's
            // mark, with the cursor on it, and no advance: the pointer is
            // already on the next one to press.
            "keep-frame" | "cull-frame" => {
                let id = arg as i64;
                let values = self
                    .can_act()
                    .then(|| self.toggled(id, name == "keep-frame"))
                    .flatten();
                if let Some(values) = values {
                    self.model.borrow_mut().settled.insert(id);
                    self.go_to(Some(id));
                    self.decide(Change::plain(id, values));
                }
            }
            "pick-frame" => {
                let id = arg as i64;
                if self.can_act() && self.model.borrow().frame(id).is_some() {
                    self.decide(Change::plain(
                        id,
                        MarkValues {
                            picked: Some(true),
                            ..MarkValues::default()
                        },
                    ));
                }
            }
            "stars" => {
                if !self.mark_picks(&format!("star:{arg}")) {
                    self.mark_current(MarkValues {
                        stars: Some(arg as i64),
                        ..MarkValues::default()
                    });
                }
            }
            "clear" if !self.mark_picks("clear") => {
                self.mark_current_masked(strip_values(None, "clear"), Touched::ALL, false);
            }
            _ => {}
        }
    }

    /// The cursor follows an undo or redo at once; the word for it is the
    /// save's to say, once the engine has taken the batch.
    fn after_history(&self, id: i64) {
        self.go_to(Some(id));
    }

    // ---- the grids ---------------------------------------------------

    /// Push the filtered model into the wall in use and remember the flat row
    /// order.
    ///
    /// `selected` (a frame id, fixed up here to a visible frame) is the keep
    /// id, so a wall that comes into use starts on Review's frame and not on
    /// the row it last showed. The feed is quiet: no selection is announced
    /// back. The other wall is put to rest: it lays nothing out and asks for
    /// no pictures until the group brings it back, through here.
    fn sync_grid(&self) {
        let started = Instant::now();
        let mut model = self.model.borrow_mut();
        model.fixup_selection();
        let visible = model.visible();
        model.prune(&visible);
        model.row_ids = visible.iter().map(|frame| frame.id).collect();
        let selected = model.selected;
        let stacked = model.stacked();
        crate::ui_trace::span("sync-grid-prep", started, "review");
        let grid = self.grid.borrow().clone();
        let stacks = self.stacks.borrow().clone();
        if let Some(grid) = &grid {
            grid.set_hidden(stacked);
        }
        if let Some(stacks) = &stacks {
            stacks.set_hidden(!stacked);
            stacks.set_palette(model.label_palette);
        }
        let started = Instant::now();
        if !stacked {
            let rows: Vec<Row> = visible
                .iter()
                .filter_map(|frame| model.rows.get(&frame.id).cloned())
                .collect();
            let picked = model.picked.clone();
            drop(model);
            if let Some(grid) = grid {
                grid.set_rows(rows, selected, &picked);
            }
            crate::ui_trace::span("grid-set-rows", started, "review");
            return;
        }
        let Some(stacks) = stacks else { return };
        // The cards are the ones every key goes by, and the facts and rows are
        // the model's own, already derived for this payload.
        let wall = stacks_ctl::Wall {
            frames: visible,
            stacks: model.stacks(),
            facts: model.facts.clone(),
            rows: model.rows.clone(),
            cars: model.cars.clone(),
        };
        drop(model);
        stacks.reload(wall, selected);
        crate::ui_trace::span("stacks-reload", started, "review");
    }

    /// Change what the wall shows (a filter, the group, the order) and start
    /// it afresh. A change that turns out to be none lays nothing out again.
    fn rescope(&self, change: impl FnOnce(&mut Model)) {
        let fresh = {
            let mut model = self.model.borrow_mut();
            change(&mut model);
            model.new_scope()
        };
        if fresh {
            self.start_over();
            self.publish();
        }
    }

    /// Take off every filter, and the search with them.
    fn show_everything(&self, app: &App) {
        self.rescope(|model| {
            model.filters = Filters {
                sort: model.filters.sort,
                ..Filters::default()
            }
        });
        let top = app.global::<ReviewTopState>();
        top.set_search("".into());
        top.invoke_search_edited("".into());
    }

    /// Feed the wall as if it were new: nothing picked, every burst shut, the
    /// current photo or its burst's cover in view.
    fn start_over(&self) {
        let grid = self.grid.borrow().clone();
        let stacks = self.stacks.borrow().clone();
        if let Some(grid) = &grid {
            grid.clear_picks();
        }
        if let Some(stacks) = &stacks {
            stacks.shut();
        }
        self.sync_grid();
        if !self.model.borrow().stacked() {
            if let Some(grid) = grid {
                grid.show_current();
            }
        } else if self.on_grid() {
            // The loupe stays on its photo; the wall is on whole bursts.
            let cover = stacks.and_then(|stacks| stacks.show_cover());
            if let Some(cover) = cover {
                self.model.borrow_mut().selected = Some(cover);
            }
        }
    }

    /// The card size, from the slider's step: the flat grid's cells and the
    /// burst cards alike.
    fn set_cell(&self, step: i32) {
        let steps = conrod_view::layout::BURST_CELL_STEPS;
        let width = steps[(step.max(0) as usize).min(steps.len() - 1)] as f32;
        if let Some(grid) = self.grid.borrow().as_ref() {
            grid.set_cell(width);
        }
        if let Some(stacks) = self.stacks.borrow().as_ref() {
            stacks.set_min_w(width);
        }
    }

    // ---- what the tree draws ----------------------------------------

    fn publish_frame(&self, app: &App, model: &Model) {
        let body = app.global::<ReviewBodyState>();
        let frame = model.selected.and_then(|id| model.frame(id));
        crate::screens::inspector::follow_marks(model.selected.and_then(|id| model.marks(id)));

        // The current frame.
        body.set_has_frame(frame.is_some());
        body.set_frame_name(
            frame
                .map(|frame| review::filename(&frame.path).to_string())
                .unwrap_or_default()
                .into(),
        );
        body.set_frame_path(
            frame
                .map(|frame| frame.path.clone())
                .unwrap_or_default()
                .into(),
        );
        // The inspector follows the same committed frame as the strip: the
        // flat grid and the stack lead commit through here, while the pane
        // only ever heard its own burst thumbnails, so it lagged one frame
        // behind (L70final review M1). Fire its burst-picked path on change.
        if let Some(committed) = frame.map(|frame| frame.id) {
            if self.inspector_sent.get() != Some(committed) {
                self.inspector_sent.set(Some(committed));
                app.global::<InspectorState>()
                    .invoke_burst_frame_picked(committed as i32);
            }
        }
    }

    /// What is picked, for the toolbar's selection bar. Nothing else on the
    /// page reads it.
    fn publish_picks(&self) {
        let Some(app) = self.app() else { return };
        let model = self.model.borrow();
        let body = app.global::<ReviewBodyState>();
        body.set_picking(model.picking);
        body.set_picked_count(model.picked.len() as i32);
        body.set_picked_label(selection::selection_count_label(model.picked.len()).into());
        let newest = model.newest_action_ids();
        body.set_newest_actions_visible(!newest.is_empty());
        body.set_newest_picks_count(newest.len() as i32);
    }

    /// Copy picks…: the shown (or selected) newest picks, original files
    /// only, to a folder the photographer chooses. The engine does the
    /// copying and reports per file; the sources are only read.
    fn copy_newest_picks(&self) {
        let Some(app) = self.app() else { return };
        let ids = self.model.borrow().newest_action_ids();
        if ids.is_empty() {
            crate::toast(&app, &t("No newest picks to copy", None, None), true);
            return;
        }
        let picker = self.copy_folder.borrow().clone();
        let Some(destination) = picker() else {
            return;
        };
        let destination = destination.to_string_lossy().into_owned();
        let album = self.album.get();
        if let Some(exec) = &self.exec {
            exec.call(
                &app,
                "copy_picks".to_string(),
                json!({ "jobId": album, "destination": destination, "ids": ids }),
                copy_picks_done,
            );
        } else {
            let reply = self.api.copy_picks(album, &destination, &ids);
            copy_picks_done(&app, reply);
        }
    }

    /// Open picks: the same picks, in the desktop's own program for each
    /// file. Opening reads a file; it never writes to it. More than twenty
    /// photos ask first, because that many programs can take a while to
    /// open; Cancel opens nothing.
    fn open_newest_picks(&self) {
        let Some(app) = self.app() else { return };
        let model = self.model.borrow();
        let paths: Vec<String> = model
            .newest_action_ids()
            .into_iter()
            .filter_map(|id| model.frame(id))
            .map(|frame| frame.path.clone())
            .collect();
        drop(model);
        if paths.is_empty() {
            crate::toast(&app, &t("No newest picks to open", None, None), true);
            return;
        }
        if paths.len() > 20 {
            let count = paths.len();
            crate::dialogs::confirm(
                &app,
                &t(
                    "Open {count} photos in your photo program?",
                    Some(&[("count", count.to_string())]),
                    None,
                ),
                &t(
                    "Opening many photos can take a while and may slow your computer down. Nothing opens if you choose Cancel.",
                    None,
                    None,
                ),
                &t("Open photos", None, None),
                false,
                move |go| {
                    if go {
                        if let Some(ctl) = live() {
                            ctl.open_paths(paths);
                        }
                    }
                },
            );
            return;
        }
        self.open_paths(paths);
    }

    /// Open these pick files, and say how many landed.
    fn open_paths(&self, paths: Vec<String>) {
        let Some(app) = self.app() else { return };
        let opener = self.open_path.borrow().clone();
        let mut failed = 0usize;
        let mut first_error = String::new();
        for path in &paths {
            if let Err(error) = opener(path) {
                failed += 1;
                if first_error.is_empty() {
                    first_error = error;
                }
            }
        }
        let opened = paths.len() - failed;
        if failed == 0 {
            crate::toast(
                &app,
                &t(
                    "{count} picks opened",
                    Some(&[("count", opened.to_string())]),
                    None,
                ),
                false,
            );
        } else {
            let words = t(
                "{opened} picks opened; {failed} failed",
                Some(&[
                    ("opened", opened.to_string()),
                    ("failed", failed.to_string()),
                ]),
                None,
            );
            crate::toast(
                &app,
                &if first_error.is_empty() {
                    words
                } else {
                    format!("{words}: {first_error}")
                },
                true,
            );
        }
    }

    // Cursor movement cannot change filters, counts, facets or the album feed.
    fn publish_selection(&self) {
        let Some(app) = self.app() else { return };
        let Some(id) = self.current() else { return };
        if self.viewer_cache.borrow().is_none() {
            self.publish();
            return;
        }
        if self.viewer_sel.replace(Some(id)) != Some(id)
            && app.global::<Shell>().get_review_view().as_str() == "loupe"
        {
            loupe_ctl::focus(&app, Some(id));
        }
        self.publish_frame(&app, &self.model.borrow());
    }

    fn publish(&self) {
        let Some(app) = self.app() else { return };
        self.edit_seq.set(self.edit_seq.get().wrapping_add(1));
        let model = self.model.borrow();
        let visible = model.visible();
        let stacked = model.stacked();
        let frame = model.selected.and_then(|id| model.frame(id));
        let body = app.global::<ReviewBodyState>();
        self.publish_frame(&app, &model);
        body.set_stacked(stacked);
        body.set_select_tip(
            if stacked {
                t(
                    "Switch Group to Individual photos to select several photos.",
                    None,
                    None,
                )
            } else {
                t("Select several photos for a bulk edit (S)", None, None)
            }
            .into(),
        );
        let shell = app.global::<Shell>();
        self.publish_picks();

        // The grid host: loading and the empty / failed state.
        body.set_loading(model.loading);
        let failed = review::all_frames_failed(&model.review.frames);
        let filtered = !model.filters.search.is_empty()
            || model.filters.facet.is_some()
            || model.filters.view != View::All
            || model.filters.min_stars > 0
            || model.filters.label.is_some();
        let (title, text, action) = if failed {
            let failed_frames = review::failed_frames(&model.review.frames);
            (
                t("No photos could be read", None, None),
                t(
                    "{count} files could not be read",
                    Some(&[("count", failed_frames.len().to_string())]),
                    None,
                ),
                true,
            )
        } else if visible.is_empty() && !model.loading {
            if filtered && !model.review.frames.is_empty() {
                (
                    t("Nothing matches these filters", None, None),
                    String::new(),
                    true,
                )
            } else if model.review.frames.is_empty() {
                (t("No photos yet", None, None), String::new(), false)
            } else {
                (String::new(), String::new(), false)
            }
        } else {
            (String::new(), String::new(), false)
        };
        body.set_empty_title(title.into());
        body.set_empty_text(text.into());
        body.set_empty_action(action);
        body.set_empty_action_text(
            if failed {
                t("Open library", None, None)
            } else {
                t("Clear filters", None, None)
            }
            .into(),
        );

        let hints = if stacked { CARD_HINTS } else { PHOTO_HINTS };
        write_rows(&self.side.hints, hint_parts(hints));
        write_rows(&self.side.drawer_hints, hint_parts(BURST_HINTS));
        body.set_hint_parts(ModelRc::from(self.side.hints.clone()));
        body.set_drawer_hint_parts(ModelRc::from(self.side.drawer_hints.clone()));

        // The loupe and the compare panes walk the same frames as the grid.
        // The rows are built now, while the model is in hand; they are
        // handed over after it is dropped, because a feed opens a frame and
        // that can ask this body to move its cursor (the same RefCell). The
        // fingerprint is recorded only once a feed actually lands (below):
        // startup publishes before the viewers are installed, and recording
        // then suppressed every later feed of the same rows.
        let selection = frame.map(|frame| frame.id);
        let feed = frame.and_then(|frame| {
            let signature = viewer_signature(&visible, model.review.detections.len(), stacked);
            if self.viewer_sig.get() == Some(signature) {
                return None;
            }
            let rows = viewer_rows(&model, &self.api, &model.shown());
            Some((signature, rows, frame.id))
        });

        // The sidebar filters.
        let vehicle = !model.facets.number.is_empty()
            || !model.facets.plate.is_empty()
            || !model.facets.make.is_empty();
        let counts_started = Instant::now();
        let counted = model.counted_refs();
        let parts =
            decisions::decision_counts_refs(&counted, Some(&model.keepers), Some(&model.facts));
        let show = side_filters::show_options(vehicle, Some(model.filters.view.id()));
        let mut show_chips = Vec::new();
        for option in &show {
            let count = match option.id {
                "all" => counted.len() as i64,
                "keepers" => parts.keepers,
                "newest" => model.visible_count_with(|f| f.view = View::Newest) as i64,
                "undecided" => parts.undecided,
                "rejected" => parts.rejected,
                "top3" => model.visible_count_with(|f| f.view = View::Top3) as i64,
                "needsLook" => model.visible_count_with(|f| f.view = View::NeedsLook) as i64,
                _ => 0,
            };
            show_chips.push(FilterChip {
                id: option.id.into(),
                label: t(option.label, None, None).into(),
                count: count as i32,
                count_text: fmt_number(count as f64).into(),
                on: model.filters.view.id() == option.id,
                hint: t(option.hint, None, None).into(),
                dot: "".into(),
                star: false,
            });
        }
        write_rows(&self.side.show, show_chips);
        body.set_show_options(ModelRc::from(self.side.show.clone()));
        let stars: Vec<FilterChip> = side_filters::STAR_STEPS
            .iter()
            .map(|n| {
                let count = model.visible_count_with(|f| f.min_stars = *n);
                FilterChip {
                    id: n.to_string().into(),
                    label: t(&side_filters::star_label(*n), None, None).into(),
                    count: count as i32,
                    count_text: fmt_number(count as f64).into(),
                    on: model.filters.min_stars == *n,
                    hint: if *n == 5 {
                        t("Five stars", None, None)
                    } else if *n == 0 {
                        t("Any rating", None, None)
                    } else {
                        t(
                            "{stars} stars or more",
                            Some(&[("stars", n.to_string())]),
                            None,
                        )
                    }
                    .into(),
                    dot: "".into(),
                    star: *n > 0,
                }
            })
            .collect();
        write_rows(&self.side.stars, stars);
        body.set_star_options(ModelRc::from(self.side.stars.clone()));
        let label_counts = model.label_counts();
        let labels: Vec<FilterChip> = side_filters::LABELS
            .iter()
            .zip(label_counts.iter())
            .map(|(label, label_count)| {
                let count = *label_count as i32;
                FilterChip {
                    id: (*label).into(),
                    label: t(&side_filters::label_name(label), None, None).into(),
                    count,
                    count_text: fmt_number(count as f64).into(),
                    on: model.filters.label.as_deref() == Some(*label),
                    hint: if count == 0 {
                        t(
                            "No photo carries the {label} label yet",
                            Some(&[("label", t(&side_filters::label_name(label), None, None))]),
                            None,
                        )
                    } else {
                        String::new()
                    }
                    .into(),
                    dot: (*label).into(),
                    star: false,
                }
            })
            .collect();
        write_rows(&self.side.labels, labels);
        body.set_label_options(ModelRc::from(self.side.labels.clone()));
        crate::ui_trace::span("sidebar-counts", counts_started, "review");

        // The facets: one section per kind this shoot reads and the album has.
        let lanes = album_lanes(&self.job.borrow(), &self.settings.borrow());
        let allowed = facets::facets_for(&lanes);
        let mut source: HashMap<&str, Vec<()>> = HashMap::new();
        for kind in facets::FACET_KINDS {
            source.insert(kind, vec![(); facet_items(&model.facets, kind).len()]);
        }
        let kinds = facets::tabs_with_data(&lanes, &source);
        let active = model
            .filters
            .facet
            .as_ref()
            .filter(|facet| allowed.contains(&facet.kind.as_str()));
        if self.side.album.replace(self.album.get()) != self.album.get() {
            self.side.facets.set_vec(Vec::new());
            self.side.values.borrow_mut().clear();
        }
        let mut sections = Vec::new();
        for (at, kind) in kinds.iter().enumerate() {
            let here = active.filter(|facet| facet.kind == *kind);
            let items = facet_items(&model.facets, kind);
            let rows: Vec<FacetRow> = items
                .iter()
                .enumerate()
                .map(|(index, item)| FacetRow {
                    value: item.value.clone().into(),
                    label: if *kind == "person" {
                        if item.who.is_empty() {
                            t("Person {n}", Some(&[("n", (index + 1).to_string())]), None)
                        } else {
                            item.who.clone()
                        }
                    } else {
                        side_filters::facet_text(kind, &item.value)
                    }
                    .into(),
                    who: if *kind == "person" {
                        String::new()
                    } else {
                        item.who.clone()
                    }
                    .into(),
                    note: item.note.clone().unwrap_or_default().into(),
                    count: item.count as i32,
                    count_text: fmt_number(item.count as f64).into(),
                    on: here.is_some_and(|facet| facet.value == item.value),
                    unsure: item.unsure,
                })
                .collect();
            sections.push(FacetSection {
                kind: (*kind).into(),
                title: t(facet_title(kind), None, None).into(),
                empty: t(facet_empty(kind), None, None).into(),
                clear: here.is_some(),
                collapsed: !(kinds.len() < 3 || at == 0),
                rows: self.side.values(kind, rows),
            });
        }
        write_rows(&self.side.facets, sections);
        body.set_facet_sections(ModelRc::from(self.side.facets.clone()));

        drop(model);
        self.recount();
        if let Some((signature, rows, id)) = feed {
            let loupe_fed = loupe_ctl::feed(&app, &rows, id, stacked);
            if loupe_fed {
                self.viewer_sig.set(Some(signature));
                *self.viewer_cache.borrow_mut() = Some(rows);
                self.viewer_sel.set(Some(id));
            }
        } else if let Some(id) = selection {
            // The rows did not move, but the cursor did: sync the selection
            // cheaply instead of rebuilding every row. The loupe re-opens
            // its frame (caption, strip ring, picture).
            if self.viewer_sel.get() != Some(id) {
                if shell.get_review_view().as_str() == "loupe" {
                    loupe_ctl::focus(&app, Some(id));
                }
                self.viewer_sel.set(Some(id));
            }
        }
    }

    /// Have the toolbar's numbers follow the album, soon.
    fn recount(&self) {
        let now = {
            let model = self.model.borrow();
            (model.album, model.version)
        };
        if self.counted.get() == now || self.count_timer.running() {
            return;
        }
        self.count_timer
            .start(slint::TimerMode::SingleShot, COUNT_AFTER, || {
                if let Some(ctl) = live() {
                    ctl.count();
                }
            });
    }

    fn count(&self) {
        let (album, tally) = {
            let model = self.model.borrow();
            self.counted.set((model.album, model.version));
            (model.album, model.tally())
        };
        super::review_top::counted(album, tally);
    }

    /// Take the album's row as the job board has it.
    fn look(&self) {
        let Some(row) = crate::job_board::job_of(self.album.get()) else {
            return;
        };
        let same = {
            let job = self.job.borrow();
            job.settings_json == row.settings_json && job.scan_profile == row.scan_profile
        };
        *self.job.borrow_mut() = row;
        if !same {
            self.restyle();
        }
    }

    /// The album's shoot type decides which filters the sidebar has, and its
    /// colours the label of a photo.
    fn restyle(&self) {
        let palette = album_palette(&self.job.borrow(), &self.settings.borrow());
        let repaint = {
            let mut model = self.model.borrow_mut();
            let moved = model.label_palette != palette;
            if moved {
                model.label_palette = palette;
                model.version += 1;
                model.rebuild_rows();
            }
            moved
        };
        if repaint {
            self.sync_grid();
        }
        self.publish();
    }
}

// ---- install --------------------------------------------------------------

/// A bulk edit's writer reply: one write fewer is out, then the put-back and
/// the toast.
fn batch_done(album: i64, entries: Vec<UndoChange>, step: Option<String>, failed: Vec<i64>) {
    let Some(ctl) = LIVE.with(|live| live.borrow().as_ref().and_then(|weak| weak.upgrade())) else {
        return;
    };
    ctl.writes_out.set(ctl.writes_out.get().saturating_sub(1));
    ctl.finish_batch(album, &entries, step.as_deref(), failed);
}

/// A save's writer reply: one write fewer is out, then the put-back, the
/// history repair and the word for how it went.
fn save_done(album: i64, tracking: SaveTracking, failed_ids: Vec<i64>, error: Option<String>) {
    let Some(ctl) = LIVE.with(|live| live.borrow().as_ref().and_then(|weak| weak.upgrade())) else {
        return;
    };
    ctl.writes_out.set(ctl.writes_out.get().saturating_sub(1));
    ctl.finish_save(album, &tracking, &failed_ids, error.as_deref());
}

/// Install the Review body (on every run, at engine adoption, like the bar
/// and inspector): the album's model, the decide strip, the filters, and
/// the two grids over the same payload, so a Library card, a crumb or the
/// sidebar can land on a whole Review without a `--page review` start.
/// `state` is the command line's `--state`: "flat" opens the photo grid,
/// "expanded" the first burst's drawer. `adopt` is adoption's shared
/// `bootstrap` and album payload; without it (a direct install) the body
/// reads its own.
pub fn install(
    app: &App,
    engine: Option<Arc<dyn EngineApi>>,
    state: Option<&str>,
    adopt: Option<&Adoption>,
) {
    let Some(engine) = engine else {
        return;
    };
    let api = Api::new(engine.clone());
    // Only a snapshot with the album list can stand in for `jobs`; a
    // hand-made one without it takes the body's own read.
    let adopt = adopt.filter(|adopt| adopt.jobs().is_some());
    let jobs: Vec<Value> = match adopt {
        Some(adopt) => adopt.jobs().unwrap_or_default().to_vec(),
        None => api
            .jobs()
            .ok()
            .and_then(|jobs| jobs.as_array().cloned())
            .unwrap_or_default(),
    };
    // The shell's open album when it has one (Review is installed after the
    // toolbar, which names the first job); the real first job only when the
    // shell has not named one.
    let open = app.global::<Shell>().get_job();
    let wanted = (open >= 0).then(|| i64::from(open));
    let job =
        adoption::job_row(&jobs, wanted).and_then(|job| serde_json::from_value::<Job>(job).ok());
    let album = job.as_ref().map_or(-1, |job| job.id);
    let job = job.unwrap_or_default();
    // An empty library still needs the review-entered handler for its first import.
    let settings = match adopt {
        Some(adopt) => adopt.settings(),
        None => api
            .bootstrap()
            .ok()
            .and_then(|value| value.get("settings").cloned())
            .unwrap_or(Value::Null),
    };
    // The shared snapshot carries the payload and its derived facts/keepers;
    // a differing shell job is read and derived here, once.
    let (review, facts, keepers) = match adopt {
        _ if album < 0 => (Review::default(), HashMap::new(), HashSet::new()),
        Some(adopt) => adopt.parts_for(album, &engine),
        None => {
            let review = engine.review(album).unwrap_or_default();
            let facts = review::build_facts(&review);
            let keepers = stacks::keeper_ids(&review.frames, &facts);
            (review, facts, keepers)
        }
    };
    let palette = album_palette(&job, &settings);
    let grouping = if state == Some("flat") {
        "flat"
    } else {
        "bursts"
    };
    let ctl = Rc::new(ReviewCtl {
        app: app.as_weak(),
        api,
        engine: engine.clone(),
        instance: next_instance(),
        exec: Some(crate::bridge::exec::Exec::new(engine.clone())),
        sync_reads: cfg!(test),
        writer: Some(crate::bridge::exec::Exec::with_workers(engine.clone(), 1)),
        writes_out: std::cell::Cell::new(0),
        payload_inflight: std::cell::Cell::new(false),
        reading_token: std::cell::Cell::new(0),
        switching: std::cell::Cell::new(None),
        payload_token: std::cell::Cell::new(0),
        edit_seq: std::cell::Cell::new(0),
        album: std::cell::Cell::new(album),
        model: RefCell::new(Model::new_with_parts(
            album, review, facts, keepers, grouping, "frame", palette,
        )),
        grid: RefCell::new(None),
        stacks: RefCell::new(None),
        job: RefCell::new(job),
        settings: RefCell::new(settings),
        copy_folder: RefCell::new(Rc::new(crate::dialogs::pick_folder)),
        open_path: RefCell::new(Rc::new(|path: &str| crate::open::open_path(path))),
        counted: std::cell::Cell::new((-1, 0)),
        count_timer: slint::Timer::default(),
        timer: slint::Timer::default(),
        poll_wait: std::cell::Cell::new(None),
        seen: Arc::default(),
        inspector_sent: std::cell::Cell::new(None),
        viewer_sig: std::cell::Cell::new(None),
        viewer_sel: std::cell::Cell::new(None),
        viewer_cache: RefCell::new(None),
        side: SideRows::default(),
    });
    if album >= 0 {
        ctl.api.filling(album).ok();
    }
    mount(&ctl, engine, state);
    ctl.set_cell(app.global::<ReviewTopState>().get_cell().round() as i32);
    wire(&ctl);
    ctl.publish();
    start_refresh(&ctl);
    LIVE.with(|live| {
        *live.borrow_mut() = Some(Rc::downgrade(&ctl));
    });
    ctl.count();
    ctl.check_line(ctl.album.get());
}

/// The live Review controller, if this window has one.
fn live() -> Option<Rc<ReviewCtl>> {
    LIVE.with(|live| live.borrow().as_ref().and_then(|weak| weak.upgrade()))
}

/// A press in the right pane on photo `id`: "keep", "cull", "clear" or
/// "star:N". Review holds the photos, their history and the walls, so it is the
/// one to do it; `false` when it does not have this one.
pub(super) fn press(app: &App, id: i64, action: &str) -> bool {
    let here = app.global::<crate::AppState>().get_page() == "review";
    let Some(ctl) = live().filter(|ctl| here && ctl.model.borrow().frame(id).is_some()) else {
        return false;
    };
    ctl.press(id, action);
    true
}

/// Review's multi-select and current frame, for the Greycard preset sheet's
/// scopes: the photos picked for a bulk edit, and the frame under the cursor.
pub(super) fn preset_selection() -> (Vec<i64>, Option<i64>) {
    let Some(ctl) = live() else {
        return (Vec::new(), None);
    };
    let model = ctl.model.borrow();
    (model.picked.clone(), model.selected)
}

/// The album Review shows, for a window that speaks of "this album" while
/// the shell has not named one (Review then shows the engine's first).
pub(super) fn shown_album() -> Option<i64> {
    let ctl = live()?;
    let album = ctl.model.borrow().album;
    (album >= 0).then_some(album)
}

/// One visible frame's file path, for opening that photo in Greycard.
pub(super) fn preset_path(id: i64) -> Option<String> {
    let ctl = live()?;
    let path = ctl
        .model
        .borrow()
        .frame(id)
        .map(|frame| frame.path.clone())
        .filter(|path| !path.is_empty());
    path
}

/// A burst keep/cull in the right pane on photo `id`: Review's stack
/// decision (one undo step, the serial writer, the re-read on a refused
/// write) for the frame the pane shows; `false` when it does not have it.
pub(super) fn burst_press(app: &App, id: i64, keep: bool) -> bool {
    let here = app.global::<crate::AppState>().get_page() == "review";
    let Some(ctl) = live().filter(|ctl| here && ctl.model.borrow().frame(id).is_some()) else {
        return false;
    };
    ctl.burst_press(id, keep);
    true
}

/// Start the stage with the actual picture already painted in the grid.
pub(super) fn cached_thumb(id: i64) -> Option<slint::Image> {
    let ctl = live()?;
    let stack = ctl
        .stacks
        .borrow()
        .as_ref()
        .and_then(|s| s.cached_thumb(id));
    stack.or_else(|| ctl.grid.borrow().as_ref().and_then(|g| g.cached_thumb(id)))
}

/// The album's reject line moved (from its settings sheet): read it again and
/// look at the note.
pub fn album_line_changed(_app: &App, album: i64) {
    let Some(ctl) = LIVE.with(|live| live.borrow().as_ref().and_then(|weak| weak.upgrade())) else {
        return;
    };
    if ctl.album.get() == album {
        ctl.refresh_async_forced();
    }
    ctl.check_line(album);
}

/// Something changed the album under the page: show it now, not at the next
/// beat.
pub(super) fn read_again() {
    if let Some(ctl) = live() {
        ctl.refresh_async_forced();
    }
}

/// The subjects of `album` nobody has accepted yet.
pub(super) fn unaccepted(album: i64) -> Vec<i64> {
    live()
        .filter(|ctl| ctl.album.get() == album)
        .map(|ctl| album_tally::unaccepted(&ctl.model.borrow().review))
        .unwrap_or_default()
}

pub(super) struct AlbumCounts {
    pub keepers: i64,
    pub rejected: i64,
    pub bursts: i64,
}

/// The keepers, rejected photos and bursts of `album`, as the sidebar and the
/// bar count them; nothing while Review has another one.
pub(super) fn album_counts(album: i64) -> Option<AlbumCounts> {
    let ctl = live().filter(|ctl| ctl.album.get() == album)?;
    let model = ctl.model.borrow();
    let photos = &model.review.frames;
    let decided = decisions::decision_counts(photos, Some(&model.keepers), Some(&model.facts));
    (!photos.is_empty()).then(|| AlbumCounts {
        keepers: decided.keepers,
        rejected: decided.rejected,
        bursts: model.tally().bursts,
    })
}

/// The job board was written: the album's own settings may be others.
pub fn board_changed() {
    if let Some(ctl) = live() {
        ctl.look();
    }
}

/// The library's settings were saved, which an album falls back on.
pub fn settings_saved(settings: &Value) {
    super::review_top::settings_saved(settings);
    super::inspector::settings_saved(settings);
    if let Some(ctl) = live() {
        *ctl.settings.borrow_mut() = settings.clone();
        ctl.restyle();
    }
}

/// The album was reset back to its imported state: drop every cached frame,
/// detection, selection, undo entry and viewer strip so returning to Review
/// never shows deleted data.
pub fn album_reset(app: &App, album: i64) {
    let Some(ctl) = live() else {
        return;
    };
    if ctl.album.get() != album {
        return;
    }
    ctl.payload_token
        .set(ctl.payload_token.get().wrapping_add(1));
    {
        let mut model = ctl.model.borrow_mut();
        model.loading = false;
        model.review = Review::default();
        model.stamp = None;
        model.selected = None;
        model.picked.clear();
        model.picking = false;
        model.past.clear();
        model.future.clear();
        model.settled.clear();
        model.undo_limit_hit = 0;
        model.warned_limit = false;
        model.rebuild();
        model.fixup_selection();
        let shown = model.visible();
        model.prune(&shown);
        model.new_scope();
    }
    ctl.inspector_sent.set(None);
    ctl.viewer_sig.set(None);
    ctl.viewer_sel.set(None);
    *ctl.viewer_cache.borrow_mut() = None;
    ctl.start_over();
    ctl.publish();
    loupe_ctl::feed(app, &[], -1, true);
    app.global::<ReviewBodyState>().set_line_visible(false);
}

/// Ratings, identifications or detections were reset in place: drop cached
/// payload stamps, undo history and viewer/inspector caches so the forced
/// reload repaints every pane immediately.
pub fn invalidate_for_reload(_app: &App, album: i64) {
    let Some(ctl) = live() else {
        return;
    };
    if ctl.album.get() != album {
        return;
    }
    {
        let mut model = ctl.model.borrow_mut();
        model.stamp = None;
        model.past.clear();
        model.future.clear();
        model.settled.clear();
    }
    ctl.inspector_sent.set(None);
    ctl.viewer_sig.set(None);
    ctl.viewer_sel.set(None);
    *ctl.viewer_cache.borrow_mut() = None;
}

/// What the reject line note shows while a change runs and after it.
fn line_progress(app: &App, album: i64, progress: crate::screens::reject_line::Progress) {
    use crate::screens::reject_line::Progress;
    let body = app.global::<ReviewBodyState>();
    match progress {
        Progress::Busy(busy) => body.set_line_busy(busy),
        Progress::Failed(reason) => body.set_line_text(reason.into()),
        Progress::Changed => album_line_changed(app, album),
    }
}

/// The loupe's filmstrip walked to a frame: make it Review's current frame,
/// so the decide strip, P/X and the inspector follow the viewer — and
/// both grids' cursors follow it too, through `go_to`'s quiet sync.
pub fn viewer_selected(_app: &App, id: i64) {
    let Some(ctl) = live() else { return };
    {
        // A feed opens a frame from inside a publish that holds this model;
        // that is not a new selection, so a busy cell is simply left alone.
        let Ok(model) = ctl.model.try_borrow_mut() else {
            return;
        };
        // The loupe may be walking frames Review does not show (a stale feed
        // or the demo's own burst): never move the cursor off the visible
        // album, and never by a row index this id does not resolve to.
        if !model.row_ids.contains(&id) {
            return;
        }
        if model.selected == Some(id) {
            return;
        }
    }
    // Through `go_to`, not a bare publish: the grid's cursor (or the stack
    // selection) moves with the frame, so leaving the loupe lands back on
    // the frame the viewer walked to instead of the one the grid was on.
    ctl.go_to(Some(id));
}

/// Open the loupe on one frame of the visible album: the cursor moves to it,
/// the view switches, and the loupe is fed so its strip walks the visible
/// order. Any frame can be opened this way, in a burst or alone.
pub fn open_in_loupe(app: &App, id: i64) {
    viewer_selected(app, id);
    app.global::<Shell>().invoke_set_review_view("loupe".into());
    app.global::<Shell>().set_review_view("loupe".into());
    viewers_shown(app);
}

/// Open the loupe on `photo`, with what was read on one of its subjects in the
/// inspector. Where the filters hide the photo, they go.
pub(super) fn open_subject(app: &App, photo: i64, subject: i64) {
    if let Some(ctl) = live() {
        let shown = ctl
            .model
            .borrow()
            .visible()
            .iter()
            .any(|frame| frame.id == photo);
        if !shown {
            ctl.show_everything(app);
        }
    }
    open_in_loupe(app, photo);
    super::inspector::show_subject(app, subject);
}

/// A star pressed in compare: marked through the Review queue, so it is
/// written and survives the next feed (compare holds no engine).
#[cfg(test)]
pub fn viewer_star(_app: &App, id: i64, stars: i32) {
    let Some(ctl) = live() else { return };
    ctl.mark_stars(id, stars);
}

/// The Review page was brought to the loupe or compare view: hand the
/// subviews the album's frames now. The next publish is not guaranteed to
/// come, and their first paint must not be the demo's frames.
pub fn viewers_shown(app: &App) {
    let Some(ctl) = live() else {
        return;
    };
    if let (Some(id), Some(rows)) = (ctl.current(), ctl.viewer_cache.borrow().as_ref()) {
        if rows.iter().any(|row| row.id == id) {
            ctl.viewer_sel.set(Some(id));
            if app.global::<Shell>().get_review_view() == "loupe" {
                loupe_ctl::focus(app, Some(id));
            }
            return;
        }
    }
    let (rows, id, stacked, signature) = {
        let model = ctl.model.borrow();
        let visible = model.visible();
        let stacked = model.stacked();
        let id = model.selected.filter(|&id| model.frame(id).is_some());
        let rows = viewer_rows(&model, &ctl.api, &model.shown());
        let signature = viewer_signature(&visible, model.review.detections.len(), stacked);
        (rows, id, stacked, signature)
    };
    let Some(id) = id else { return };
    let loupe_fed = loupe_ctl::feed(app, &rows, id, stacked);
    if loupe_fed {
        ctl.viewer_sig.set(Some(signature));
        *ctl.viewer_cache.borrow_mut() = Some(rows);
        ctl.viewer_sel.set(Some(id));
    }
    if app.global::<Shell>().get_review_view().as_str() == "loupe" {
        loupe_ctl::focus(app, Some(id));
    }
}

/// Review came back to the grid view from the loupe or compare: put the
/// grid's cursor back on the committed frame. The grid element is rebuilt
/// by the view switch, so its own row state cannot be trusted to still
/// name the frame the viewer left on (R1: `e`, walk, `g` reset the grid).
pub fn grid_shown(_app: &App) {
    let Some(ctl) = live() else { return };
    let id = ctl.current();
    ctl.go_to(id);
}

/// Mount the two grid controllers over the album.
fn mount(ctl: &Rc<ReviewCtl>, engine: Arc<dyn EngineApi>, state: Option<&str>) {
    let Some(app) = ctl.app() else { return };
    let (rows, review, palette, facts, keepers, all_rows) = {
        let mut model = ctl.model.borrow_mut();
        // The flat grid's row order, before either grid exists.
        let visible = model.visible();
        model.row_ids = visible.iter().map(|frame| frame.id).collect();
        model.prune(&visible);
        // The flat grid is fed when the group brings it on (`sync_grid`).
        let rows: Vec<Row> = visible
            .iter()
            .filter(|_| !model.stacked())
            .filter_map(|frame| model.rows.get(&frame.id).cloned())
            .collect();
        (
            rows,
            model.review.clone(),
            model.label_palette,
            (*model.facts).clone(),
            model.keepers.clone(),
            model.rows.clone(),
        )
    };
    let grid = grid_ctl::install_rows(&app, rows, Some(engine.clone()));
    let stacks = stacks_ctl::install_review_parts(
        &app,
        review,
        Some((facts, keepers, all_rows)),
        Some(engine),
        if state == Some("expanded") {
            Some("expanded")
        } else {
            None
        },
    );
    let stacked = ctl.model.borrow().stacked();
    grid.set_hidden(stacked);
    stacks.set_hidden(!stacked);
    stacks.set_palette(palette);
    // Inside Review the stacks' decide verbs are this body's: P/X and the
    // drawer buttons mark through here, never through the hidden flat grid.
    stacks.set_review_mode(true);
    // The stack grid leads: the decide strip follows the frame it is on.
    // Read the lead id off the controller itself (not the i32 global),
    // and adopt it only while the filter shows it.
    let lead = stacks.selected_id();
    *ctl.grid.borrow_mut() = Some(grid);
    *ctl.stacks.borrow_mut() = Some(stacks);
    if let Some(lead) = lead {
        let mut model = ctl.model.borrow_mut();
        if model.visible().iter().any(|frame| frame.id == lead) {
            model.selected = Some(lead);
        }
    }
    let selected = ctl.model.borrow().selected;
    if let Some(id) = selected {
        ctl.sync_cursors(id);
    }
}

/// A copy_picks reply as a toast. Counts answered at once (the mock, and
/// engines that copy where they stand) are the whole result: how many
/// landed, how many were already there, and the first failure in its own
/// words. An operation and task id alone mean the copy is running in the
/// background; its progress and final counts, with every failure reason,
/// are the task's detail in Activity.
fn copy_picks_done(app: &App, reply: anyhow::Result<Value>) {
    match reply {
        Ok(value) if value.get("copied").is_some() => {
            let copied = value.get("copied").and_then(Value::as_i64).unwrap_or(0);
            let already = value
                .get("alreadyThere")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let failed = value
                .get("failed")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let failed_count = value
                .get("failedCount")
                .and_then(Value::as_i64)
                .unwrap_or(failed.len() as i64);
            if failed_count == 0 && already == 0 {
                crate::toast(
                    app,
                    &t(
                        "{count} picks copied",
                        Some(&[("count", copied.to_string())]),
                        None,
                    ),
                    false,
                );
            } else if failed_count == 0 {
                crate::toast(
                    app,
                    &t(
                        "{copied} picks copied; {already} already there",
                        Some(&[
                            ("copied", copied.to_string()),
                            ("already", already.to_string()),
                        ]),
                        None,
                    ),
                    false,
                );
            } else {
                let first = failed
                    .first()
                    .and_then(|entry| entry.get("error"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let words = if already > 0 {
                    t(
                        "{copied} picks copied; {already} already there; {failed} failed",
                        Some(&[
                            ("copied", copied.to_string()),
                            ("already", already.to_string()),
                            ("failed", failed_count.to_string()),
                        ]),
                        None,
                    )
                } else {
                    t(
                        "{copied} picks copied; {failed} failed",
                        Some(&[
                            ("copied", copied.to_string()),
                            ("failed", failed_count.to_string()),
                        ]),
                        None,
                    )
                };
                crate::toast(
                    app,
                    &if first.is_empty() {
                        words
                    } else {
                        format!("{words}: {first}")
                    },
                    true,
                );
            }
        }
        Ok(value) if value.get("operation").is_some() => {
            let total = value.get("total").and_then(Value::as_i64).unwrap_or(0);
            crate::toast(
                app,
                &t(
                    "Copying {count} picks",
                    Some(&[("count", total.to_string())]),
                    None,
                ),
                false,
            );
        }
        Ok(_) => crate::toast(
            app,
            &t("Copying picks did not report a result.", None, None),
            true,
        ),
        Err(error) => crate::toast(app, &error.to_string(), true),
    }
}

fn start_refresh(ctl: &Rc<ReviewCtl>) {
    let weak = Rc::downgrade(ctl);
    ctl.timer
        .start(slint::TimerMode::Repeated, REFRESH, move || {
            if let Some(ctl) = weak.upgrade() {
                ctl.refresh_async();
            }
        });
}

fn wire(ctl: &Rc<ReviewCtl>) {
    let Some(app) = ctl.app() else { return };

    // The shell's forwarded Review verbs.
    {
        let ctl = ctl.clone();
        app.global::<Shell>().on_hotkey(move |name, arg| {
            ctl.hotkey(name.as_ref(), arg);
        });
    }
    // Landing on Review however it was reached (Library card, crumb,
    // sidebar): re-read the album and republish, so the strip and both
    // grids are whole the moment the page shows.
    {
        let ctl = ctl.clone();
        app.global::<Shell>().on_review_entered(move || {
            ctl.enter_async();
        });
    }
    // The toolbar's four consumers: search, group, order and cell size.
    {
        let ctl = ctl.clone();
        app.global::<ReviewTopState>()
            .on_filters_changed(move |search, group, order, cell| {
                ctl.set_cell(cell);
                ctl.rescope(|model| {
                    model.filters.search = search.to_string();
                    model.grouping = group.to_string();
                    model.filters.sort = Sort::parse(&order);
                });
            });
    }
    // The flat grid's pills and its Pick mark are the burst cards': one
    // undoable decision through this body, the cursor on the frame (the
    // grid's own handler would write to the engine behind Review's back).
    let pill = |verb: &'static str| {
        let ctl = ctl.clone();
        move |row: i32| {
            let id = ctl.model.borrow().row_ids.get(row.max(0) as usize).copied();
            if let Some(id) = id {
                ctl.hotkey(verb, id as i32);
            }
        }
    };
    let grid = app.global::<GridState>();
    grid.on_frame_kept(pill("keep-frame"));
    grid.on_frame_culled(pill("cull-frame"));
    grid.on_pick(pill("pick-frame"));
    // Picking is the flat grid's own, set off from here: the burst wall has
    // the same keys and answers them with words.
    {
        let ctl = ctl.clone();
        grid.on_toggle_selecting(move || ctl.toggle_picked());
    }
    {
        let ctl = ctl.clone();
        grid.on_select_all(move || ctl.select_all());
    }
    {
        let ctl = ctl.clone();
        grid.on_selection_changed(move |rows| {
            {
                let mut model = ctl.model.borrow_mut();
                model.picked = model_items(&rows)
                    .iter()
                    .filter_map(|row| model.row_ids.get(*row as usize).copied())
                    .collect();
                model.picking = ctl
                    .grid
                    .borrow()
                    .as_ref()
                    .is_some_and(|grid| grid.selecting());
            }
            ctl.publish_picks();
        });
    }
    // A step of the size from the sheet (its keys, Ctrl with the wheel) is the
    // window's: the slider moves with it and the size is remembered.
    {
        let weak = ctl.app.clone();
        grid.on_size_step(move |dir| {
            if let Some(app) = weak.upgrade() {
                let key = if dir > 0 { "+" } else { "-" };
                app.invoke_hotkey(key.into(), false, false, false, false);
            }
        });
    }
    // The flat grid's current row is the decide strip's current frame: a
    // click or an arrow there moves `selected` here through `go_to` (so
    // the stacks' cursor follows too) and republishes, so the strip names
    // the frame under the cursor at once. Programmatic grid syncs are
    // quiet and never reach this handler.
    {
        let ctl = ctl.clone();
        app.global::<GridState>().on_current_changed(move |row| {
            let id = ctl.model.borrow().row_ids.get(row.max(0) as usize).copied();
            let stale = id.is_some_and(|id| ctl.model.borrow().selected != Some(id));
            if let Some(id) = id.filter(|_| stale) {
                ctl.go_to(Some(id));
            }
        });
    }
    // A double-click on a flat-grid cell opens the loupe on that frame.
    {
        let ctl = ctl.clone();
        app.global::<GridState>().on_frame_opened(move |row| {
            let id = ctl.model.borrow().row_ids.get(row.max(0) as usize).copied();
            let (Some(id), Some(app)) = (id, ctl.app()) else {
                return;
            };
            open_in_loupe(&app, id);
        });
    }
    // The stack grid's selection is the decide strip's current frame,
    // adopted through `go_to` so the flat grid's cursor follows too.
    {
        let ctl = ctl.clone();
        app.global::<StacksState>().on_selected_changed(move |id| {
            let stale = ctl.model.borrow().selected != Some(id as i64);
            if stale {
                ctl.go_to(Some(id as i64));
            }
        });
    }
    let body = app.global::<ReviewBodyState>();
    {
        let ctl = ctl.clone();
        body.on_select_toggled(move || ctl.toggle_selecting());
    }
    {
        let ctl = ctl.clone();
        body.on_bulk(move |action| ctl.bulk_apply(&action));
    }
    {
        let ctl = ctl.clone();
        body.on_newest_copy_picks(move || ctl.copy_newest_picks());
    }
    {
        let ctl = ctl.clone();
        body.on_newest_open_picks(move || ctl.open_newest_picks());
    }
    {
        let ctl = ctl.clone();
        body.on_filter_picked(move |section, id| {
            ctl.rescope(|model| match section.as_str() {
                "show" => model.filters.view = View::parse(&id),
                "stars" => model.filters.min_stars = id.parse().unwrap_or(0),
                "label" => {
                    let id = id.to_string();
                    model.filters.label = if model.filters.label.as_deref() == Some(&id) {
                        None
                    } else {
                        Some(id)
                    };
                }
                _ => {}
            });
        });
    }
    {
        let ctl = ctl.clone();
        body.on_facet_picked(move |kind, value| {
            let (kind, value) = (kind.to_string(), value.to_string());
            ctl.rescope(|model| {
                let same = model
                    .filters
                    .facet
                    .as_ref()
                    .is_some_and(|facet| facet.kind == kind && facet.value == value);
                model.filters.facet = (!same).then_some(Facet { kind, value });
            });
        });
    }
    {
        let ctl = ctl.clone();
        body.on_facet_cleared(move |_kind| {
            ctl.rescope(|model| model.filters.facet = None);
        });
    }
    {
        let ctl = ctl.clone();
        body.on_banner_action(move |action| {
            let Some(app) = ctl.app() else { return };
            if action.as_str() == "reject-line" {
                if let Some(exec) = ctl.exec.as_ref() {
                    crate::screens::reject_line::change(
                        &app,
                        exec,
                        ctl.album.get(),
                        false,
                        line_progress,
                    );
                }
            }
        });
    }
    {
        let ctl = ctl.clone();
        body.on_empty_act(move || {
            let Some(app) = ctl.app() else { return };
            let failed = review::all_frames_failed(&ctl.model.borrow().review.frames);
            if failed {
                app.global::<Shell>().invoke_set_page("library".into());
            } else {
                ctl.show_everything(&app);
            }
        });
    }
}

/// Install the body for a test over a given engine and album row.
#[cfg(test)]
pub fn install_for_test(app: &App, engine: Arc<dyn EngineApi>, album: i64) -> Rc<ReviewCtl> {
    install_for_test_with(app, engine, album, false)
}

/// The test install with the live command pool turned on, for an async
/// periodic-read regression.
#[cfg(test)]
fn install_for_test_with(
    app: &App,
    engine: Arc<dyn EngineApi>,
    album: i64,
    pool: bool,
) -> Rc<ReviewCtl> {
    let api = Api::new(engine.clone());
    let review = engine.review(album).unwrap_or_default();
    let ctl = Rc::new(ReviewCtl {
        app: app.as_weak(),
        api,
        engine: engine.clone(),
        instance: next_instance(),
        exec: pool.then(|| crate::bridge::exec::Exec::new(engine.clone())),
        sync_reads: false,
        writer: pool.then(|| crate::bridge::exec::Exec::with_workers(engine.clone(), 1)),
        writes_out: std::cell::Cell::new(0),
        payload_inflight: std::cell::Cell::new(false),
        reading_token: std::cell::Cell::new(0),
        switching: std::cell::Cell::new(None),
        payload_token: std::cell::Cell::new(0),
        edit_seq: std::cell::Cell::new(0),
        album: std::cell::Cell::new(album),
        model: RefCell::new(Model::new(album, review, "bursts", "frame")),
        grid: RefCell::new(None),
        stacks: RefCell::new(None),
        job: RefCell::new(Job::default()),
        settings: RefCell::new(Value::Null),
        copy_folder: RefCell::new(Rc::new(crate::dialogs::pick_folder)),
        open_path: RefCell::new(Rc::new(|path: &str| crate::open::open_path(path))),
        counted: std::cell::Cell::new((-1, 0)),
        count_timer: slint::Timer::default(),
        timer: slint::Timer::default(),
        poll_wait: std::cell::Cell::new(None),
        seen: Arc::default(),
        inspector_sent: std::cell::Cell::new(None),
        viewer_sig: std::cell::Cell::new(None),
        viewer_sel: std::cell::Cell::new(None),
        viewer_cache: RefCell::new(None),
        side: SideRows::default(),
    });
    mount(&ctl, engine, None);
    wire(&ctl);
    ctl.publish();
    LIVE.with(|live| {
        *live.borrow_mut() = Some(Rc::downgrade(&ctl));
    });
    ctl
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use conrod_view::review_types::ReviewDetection;
    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize};

    use crate::bridge::Snapshots;
    use crate::testing::window;
    use crate::AppState;

    fn frame(id: i64, burst: i64, rating: f64) -> Frame {
        Frame {
            id,
            path: format!("/photos/IMG_{id:04}.CR3"),
            status: "done".into(),
            width: Some(6000),
            height: Some(4000),
            rating: Some(rating),
            burst_key: Some(burst),
            ..Frame::default()
        }
    }

    fn detection(id: i64, image_id: i64, stars: Option<i64>) -> ReviewDetection {
        ReviewDetection {
            id,
            image_id,
            cls: Some("car".into()),
            number: Some("103F".into()),
            region_type: Some("vehicle".into()),
            stars,
            ..ReviewDetection::default()
        }
    }

    /// The sidebar counts must equal the old cloned passes they replaced, on
    /// every toolbar combination publish counts over: counted (Show parts),
    /// the Top3/NeedsLook lengths, the star steps and the colour labels.
    #[test]
    fn sidebar_count_apis_match_the_cloned_passes() {
        let frames: Vec<Frame> = (1..=12)
            .map(|id| {
                let mut frame = frame(id, (id - 1) / 4 + 1, 0.5);
                frame.manual_stars = Some(id % 6);
                frame.catalog_label = Some(
                    match id % 5 {
                        0 => "blue",
                        1 => "red",
                        2 => "yellow",
                        3 => "green",
                        _ => "purple",
                    }
                    .into(),
                );
                if id % 7 == 0 {
                    frame.rejected = 1;
                }
                if id % 11 == 0 {
                    frame.picked = 1;
                }
                frame
            })
            .collect();
        let review = Review {
            frames,
            detections: vec![detection(201, 2, None)],
            taste_head: false,
            newest_after_id: 0,
            dealer_checklist: None,
        };
        let mut model = Model::new(1, review, "bursts", "frame");
        let views = [
            View::All,
            View::Keepers,
            View::Undecided,
            View::Rejected,
            View::Top3,
            View::NeedsLook,
        ];
        for view in views {
            for search in ["", "103f", "zzz-nomatch"] {
                for min_stars in [0, 4] {
                    for label in [None, Some("red")] {
                        model.filters = Filters {
                            search: search.into(),
                            min_stars,
                            view,
                            label: label.map(str::to_owned),
                            ..Filters::default()
                        };
                        let context = format!(
                            "view={view:?} search={search:?} min_stars={min_stars} label={label:?}"
                        );
                        let counted_refs = model.counted_refs();
                        let counted_owned = model.counted();
                        assert_eq!(counted_refs.len(), counted_owned.len(), "{context}");
                        assert_eq!(
                            decisions::decision_counts_refs(
                                &counted_refs,
                                Some(&model.keepers),
                                Some(&model.facts),
                            ),
                            decisions::decision_counts(
                                &counted_owned,
                                Some(&model.keepers),
                                Some(&model.facts),
                            ),
                            "{context}"
                        );
                        assert_eq!(
                            model.visible_count_with(|f| f.view = View::Top3),
                            model.visible_with(|f| f.view = View::Top3).len(),
                            "{context}"
                        );
                        assert_eq!(
                            model.visible_count_with(|f| f.view = View::NeedsLook),
                            model.visible_with(|f| f.view = View::NeedsLook).len(),
                            "{context}"
                        );
                        for step in side_filters::STAR_STEPS {
                            assert_eq!(
                                model.visible_count_with(|f| f.min_stars = step),
                                model.visible_with(|f| f.min_stars = step).len(),
                                "{context} step={step}"
                            );
                        }
                        let expected_labels: Vec<usize> = side_filters::LABELS
                            .iter()
                            .map(|wanted| {
                                model
                                    .visible_with(|f| f.label = None)
                                    .iter()
                                    .filter(|frame| {
                                        side_filters::rating_label_with_palette(
                                            frame,
                                            model.keepers.contains(&frame.id),
                                            model
                                                .facts
                                                .get(&frame.id)
                                                .is_some_and(|f| f.cull.is_some()),
                                            model.label_palette,
                                        ) == Some(*wanted)
                                    })
                                    .count()
                            })
                            .collect();
                        assert_eq!(model.label_counts(), expected_labels, "{context}");
                    }
                }
            }
        }
    }

    /// Two bursts of three, then a lone frame; the second burst is soft.
    fn review() -> Review {
        Review {
            frames: vec![
                frame(1, 1, 0.9),
                frame(2, 1, 0.8),
                frame(3, 1, 0.7),
                frame(4, 2, 0.5),
                frame(5, 2, 0.4),
                frame(6, 2, 0.3),
                frame(7, 7, 0.9),
            ],
            detections: vec![
                detection(101, 1, None),
                detection(102, 2, None),
                detection(103, 3, None),
                detection(104, 4, None),
                detection(105, 5, None),
                detection(106, 6, None),
                detection(107, 7, None),
            ],
            taste_head: false,
            newest_after_id: 0,
            dealer_checklist: None,
        }
    }

    /// An engine that answers the album payload and takes marks into it, so a
    /// refresh sees what was stored; `fail` ids are refused once.
    struct Recorder {
        review: Mutex<Review>,
        calls: Mutex<Vec<(String, Value)>>,
        fail: Mutex<Vec<i64>>,
        /// The frames a row pass asked the engine to warm.
        previews: Mutex<Vec<i64>>,
        /// The albums `review` was asked for, for the hidden-page poll test.
        reviews: Mutex<Vec<i64>>,
        /// A held review for the async-return regression.
        delay: Mutex<Option<std::time::Duration>>,
    }

    impl Recorder {
        fn new(review: Review) -> Arc<Recorder> {
            Arc::new(Recorder {
                review: Mutex::new(review),
                calls: Mutex::new(Vec::new()),
                fail: Mutex::new(Vec::new()),
                previews: Mutex::new(Vec::new()),
                reviews: Mutex::new(Vec::new()),
                delay: Mutex::new(None),
            })
        }

        fn marks(&self) -> Vec<(i64, Value)> {
            self.calls
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .filter(|(action, _)| action == "mark")
                .map(|(_, args)| {
                    (
                        args.get("imageId").and_then(Value::as_i64).unwrap_or(0),
                        args.clone(),
                    )
                })
                .collect()
        }
    }

    impl EngineApi for Recorder {
        fn call(&self, action: &str, args: Value) -> anyhow::Result<Value> {
            self.calls
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((action.to_string(), args.clone()));
            if action == "copy_picks" {
                let ids = args
                    .get("ids")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                return Ok(json!({
                    "copied": ids.len(), "failed": [], "failedCount": 0,
                    "destination": args.get("destination").cloned().unwrap_or(Value::Null),
                    "total": ids.len(),
                }));
            }
            if action == "mark" {
                let id = args.get("imageId").and_then(Value::as_i64).unwrap_or(0);
                if self
                    .fail
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .contains(&id)
                {
                    return Err(anyhow::anyhow!("engine busy"));
                }
                let mut review = self.review.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(frame) = review.frames.iter_mut().find(|frame| frame.id == id) {
                    if let Some(stars) = args.get("stars").and_then(Value::as_i64) {
                        frame.manual_stars = Some(stars);
                    }
                    if let Some(rejected) = args.get("rejected").and_then(Value::as_bool) {
                        frame.rejected = if rejected { 1 } else { 0 };
                        if rejected {
                            frame.picked = 0;
                        }
                    }
                    if let Some(picked) = args.get("picked").and_then(Value::as_bool) {
                        frame.picked = if picked { 1 } else { 0 };
                        if picked {
                            frame.rejected = 0;
                        }
                    }
                }
            }
            Ok(json!({}))
        }
        fn thumb_path(&self, _image: i64) -> Option<PathBuf> {
            None
        }
        fn preview_path(&self, image: i64) -> Option<PathBuf> {
            self.previews
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(image);
            None
        }
        fn crop_path(&self, _detection: i64) -> Option<PathBuf> {
            None
        }
        fn cover_path(&self, _job: i64, _full: bool) -> Option<PathBuf> {
            None
        }
        fn review(&self, job: i64) -> anyhow::Result<Review> {
            self.reviews
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(job);
            if let Some(delay) = *self.delay.lock().unwrap_or_else(|e| e.into_inner()) {
                std::thread::sleep(delay);
            }
            Ok(self
                .review
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone())
        }
        fn snapshots(&self) -> Snapshots {
            Snapshots::default()
        }
    }

    /// L83: the Review body is installed on every run and its timer kept
    /// re-reading the whole album on Settings/Library, synchronously on the
    /// window thread. That hidden poll was a seconds-long reader/DB stall
    /// every 4 s; only a page that is actually on Review may poll.
    #[test]
    fn a_hidden_review_does_not_poll_the_album() {
        let engine = Recorder::new(review());
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("library".into());
        let ctl = install_for_test(&app, engine.clone(), 1);
        engine
            .reviews
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();

        ctl.refresh();
        assert!(
            engine
                .reviews
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty(),
            "a Library/Settings page must not re-read the album"
        );

        app.global::<AppState>().set_page("review".into());
        ctl.refresh();
        assert_eq!(
            *engine.reviews.lock().unwrap_or_else(|e| e.into_inner()),
            vec![1],
            "on Review the timer still follows the engine"
        );
    }

    /// A local undo may restore the same undo-history length while the
    /// payload changed; the generation, not `past.len()`, must drop the old
    /// reply.
    #[test]
    fn a_local_publish_with_the_same_history_length_invalidates_a_read() {
        let engine = Recorder::new(review());
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("review".into());
        let ctl = install_for_test(&app, engine, 1);
        let token = ctl.payload_token.get();
        let album = ctl.album.get();
        let edit = ctl.edit_seq.get();
        assert!(ctl.reply_is_current(token, album, edit));

        // An undo/redo or another local publish that leaves the undo stack
        // length where it was must still invalidate the older payload.
        ctl.publish();
        assert!(
            !ctl.reply_is_current(token, album, edit),
            "a monotonic local generation, not history length, guards the reply"
        );
    }

    /// The periodic controller call uses the real pool: a held engine read
    /// must not hold the window. (The testing backend has no event loop, so
    /// this proves the dispatch side, not the eventual apply.)
    #[test]
    fn a_periodic_review_returns_before_the_engine_releases() {
        let engine = Recorder::new(review());
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("review".into());
        let ctl = install_for_test_with(&app, engine.clone(), 1, true);
        *engine.delay.lock().unwrap_or_else(|e| e.into_inner()) = Some(Duration::from_millis(300));
        let at = Instant::now();
        ctl.refresh_async();
        assert!(
            at.elapsed() < Duration::from_millis(150),
            "the periodic call must not wait for the worker"
        );
        assert!(ctl.payload_inflight.get(), "one read is in flight");
        std::thread::sleep(Duration::from_millis(350));
    }

    /// Landing on Review and a switch of album used to read the whole album on
    /// the window's thread (hundreds of ms on a real library). Both go to the
    /// pool now, and only a reply that still names the open album, on the
    /// current token, may switch the pane.
    #[test]
    fn entering_review_and_switching_album_read_off_the_window_thread() {
        let engine = Recorder::new(review());
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("review".into());
        let ctl = install_for_test_with(&app, engine.clone(), 1, true);
        app.global::<Shell>().set_job(2);
        engine
            .reviews
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        *engine.delay.lock().unwrap_or_else(|e| e.into_inner()) = Some(Duration::from_millis(300));
        let at = Instant::now();
        ctl.enter_async();
        assert!(
            at.elapsed() < Duration::from_millis(150),
            "entering Review must not wait for the engine"
        );
        assert!(ctl.payload_inflight.get());
        assert_eq!(ctl.switching.get(), Some(2));
        assert_eq!(ctl.album.get(), 1, "the old album stays up until the reply");

        let token = ctl.payload_token.get();
        let payload = review();
        let facts = review::build_facts(&payload);
        let keepers = stacks::keeper_ids(&payload.frames, &facts);
        let loaded = |payload: &Review| Loaded {
            stamp: 0,
            review: payload.clone(),
            facts: facts.clone(),
            keepers: keepers.clone(),
        };
        assert!(
            !ctl.apply_switch_reply(
                ctl.instance,
                token.wrapping_sub(1),
                2,
                Some(loaded(&payload))
            ),
            "an older read cannot switch the pane"
        );
        assert_eq!(ctl.album.get(), 1);
        // The shell moved on while the read was out: the reply is stale.
        app.global::<Shell>().set_job(3);
        ctl.payload_token.set(token);
        assert!(!ctl.apply_switch_reply(ctl.instance, token, 2, Some(loaded(&payload))));
        assert_eq!(ctl.album.get(), 1);
        app.global::<Shell>().set_job(2);
        ctl.payload_token.set(token);
        assert!(ctl.apply_switch_reply(ctl.instance, token, 2, Some(loaded(&payload))));
        assert_eq!(ctl.album.get(), 2);
        assert!(!ctl.payload_inflight.get());
        assert_eq!(ctl.switching.get(), None);
        std::thread::sleep(Duration::from_millis(350));
        assert_eq!(
            *engine.reviews.lock().unwrap_or_else(|e| e.into_inner()),
            vec![2],
            "the worker read the album the shell opened"
        );
    }

    /// The body says it is loading while an album read for a switch is out,
    /// and stops on every way it can end: the reply, an error, a reply for an
    /// album the shell has left. A reply another read overtook leaves it.
    #[test]
    fn the_loading_overlay_clears_on_reply_error_and_a_stale_drop() {
        let engine = Recorder::new(review());
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("review".into());
        let ctl = install_for_test_with(&app, engine.clone(), 1, true);
        let body = app.global::<ReviewBodyState>();
        assert!(!body.get_loading());
        let payload = review();
        let facts = review::build_facts(&payload);
        let keepers = stacks::keeper_ids(&payload.frames, &facts);
        let loaded = || Loaded {
            stamp: 0,
            review: payload.clone(),
            facts: facts.clone(),
            keepers: keepers.clone(),
        };

        app.global::<Shell>().set_job(2);
        ctl.enter_async();
        assert!(ctl.model.borrow().loading, "the switch is out");
        assert!(body.get_loading(), "and the body says so");
        let token = ctl.payload_token.get();
        assert!(!ctl.apply_switch_reply(ctl.instance, token.wrapping_sub(1), 2, Some(loaded())));
        assert!(
            body.get_loading(),
            "an overtaken reply leaves it to the newer read"
        );
        assert!(ctl.apply_switch_reply(ctl.instance, token, 2, None));
        assert!(!ctl.model.borrow().loading, "an error ends the wait");
        assert!(!body.get_loading());

        app.global::<Shell>().set_job(3);
        ctl.enter_async();
        assert!(body.get_loading());
        app.global::<Shell>().set_job(4);
        assert!(!ctl.apply_switch_reply(ctl.instance, ctl.payload_token.get(), 3, Some(loaded())));
        assert!(
            !body.get_loading(),
            "a reply for an album the shell left ends the wait"
        );

        app.global::<Shell>().set_job(5);
        ctl.enter_async();
        assert!(body.get_loading());
        assert!(ctl.apply_switch_reply(ctl.instance, ctl.payload_token.get(), 5, Some(loaded())));
        assert!(!body.get_loading(), "the payload landing ends the wait");
    }

    /// A panic in the engine ends a read as a failed one: the in-flight mark,
    /// the loading plate and the write count all come back, or polling would
    /// stop for good.
    #[test]
    fn a_panicked_engine_call_gives_every_wait_back() {
        let engine = Recorder::new(review());
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("review".into());
        let ctl = install_for_test_with(&app, engine.clone(), 1, true);
        let body = app.global::<ReviewBodyState>();

        app.global::<Shell>().set_job(2);
        ctl.enter_async();
        assert!(ctl.payload_inflight.get() && ctl.model.borrow().loading);
        ctl.read_failed(
            ctl.instance,
            ctl.payload_token.get(),
            2,
            ctl.edit_seq.get(),
            true,
        );
        assert!(!ctl.payload_inflight.get(), "the read is no longer out");
        assert_eq!(ctl.switching.get(), None);
        assert!(!ctl.model.borrow().loading && !body.get_loading());

        ctl.refresh_async();
        assert!(ctl.payload_inflight.get(), "the next poll starts a read");
        ctl.read_failed(
            ctl.instance,
            ctl.payload_token.get(),
            ctl.album.get(),
            ctl.edit_seq.get(),
            false,
        );
        assert!(
            !ctl.payload_inflight.get(),
            "a panicked poll lets the next one run"
        );

        ctl.writes_out.set(2);
        save_done(
            ctl.album.get(),
            SaveTracking::default(),
            vec![1],
            Some("The engine stopped while saving.".into()),
        );
        assert_eq!(ctl.writes_out.get(), 1, "a panicked write is no longer out");
    }

    /// Only the read started last may end the wait: a reply an overtaking read
    /// left behind keeps the newer one's in-flight mark.
    #[test]
    fn a_reply_the_newer_read_overtook_keeps_its_in_flight_mark() {
        let engine = Recorder::new(review());
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("review".into());
        let ctl = install_for_test_with(&app, engine.clone(), 1, true);
        ctl.enter_async();
        let older = ctl.payload_token.get();
        ctl.enter_async();
        let newer = ctl.payload_token.get();
        assert_ne!(older, newer);
        assert!(!ctl.apply_async_reply(ctl.instance, older, 1, ctl.edit_seq.get(), None));
        assert!(ctl.payload_inflight.get(), "the newer read is still out");
        assert!(!ctl.apply_async_reply(ctl.instance, newer, 1, ctl.edit_seq.get(), None));
        assert!(!ctl.payload_inflight.get(), "its own reply ends it");

        app.global::<Shell>().set_job(2);
        ctl.enter_async();
        let first = ctl.payload_token.get();
        app.global::<Shell>().set_job(3);
        ctl.enter_async();
        assert!(!ctl.apply_switch_reply(ctl.instance, first, 2, None));
        assert!(
            ctl.payload_inflight.get(),
            "an overtaken switch keeps the newer one out"
        );
        assert_eq!(ctl.switching.get(), Some(3));
    }

    /// A bulk edit goes through the serial writer, so it holds no window time
    /// while the engine writes, and the frames the engine refused are put back
    /// when the writer answers.
    #[test]
    fn a_bulk_edit_is_written_off_the_window_thread_and_a_refused_frame_comes_back() {
        let engine = Recorder::new(review());
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("review".into());
        let ctl = install_for_test_with(&app, engine.clone(), 1, true);
        {
            let mut model = ctl.model.borrow_mut();
            model.grouping = "flat".into();
            model.picked = vec![1, 2, 4];
        }
        ctl.bulk_apply("cull");
        assert_eq!(ctl.writes_out.get(), 1, "the batch is out on the writer");
        {
            let model = ctl.model.borrow();
            for id in [1, 2, 4] {
                assert_eq!(model.frame(id).unwrap().rejected, 1, "optimistic at once");
            }
        }
        let started = Instant::now();
        while engine.marks().len() < 3 && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(engine.marks().len(), 3, "the writer sent every mark");
        let step = ctl
            .model
            .borrow()
            .past
            .last()
            .cloned()
            .expect("one undo step");
        let entries = step.changes.clone();
        batch_done(ctl.album.get(), entries, step.group, vec![2]);
        assert_eq!(ctl.writes_out.get(), 0);
        let model = ctl.model.borrow();
        assert_eq!(model.frame(1).unwrap().rejected, 1);
        assert_eq!(
            model.frame(2).unwrap().rejected,
            0,
            "the refused frame is put back"
        );
        assert_eq!(model.past.len(), 1);
    }

    /// A fully refused bulk edit removes its own undo step, even when a later
    /// mark landed meanwhile and put its step on top of the history: the
    /// later decision stays undoable and the dead bulk step goes.
    #[test]
    fn a_fully_refused_bulk_removes_its_own_step_not_a_later_marks() {
        let engine = Recorder::new(review());
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("review".into());
        let ctl = install_for_test_with(&app, engine.clone(), 1, true);
        {
            let mut model = ctl.model.borrow_mut();
            model.grouping = "flat".into();
            model.picked = vec![1, 2, 4];
        }
        *engine.fail.lock().unwrap() = vec![1, 2, 4];
        ctl.bulk_apply("cull");
        let started = Instant::now();
        while engine.marks().len() < 3 && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(engine.marks().len(), 3, "the writer sent every mark");
        let step = ctl.model.borrow().past.last().cloned().expect("bulk step");
        let entries = step.changes.clone();
        // A later mark lands while the bulk reply is still out.
        ctl.decide(Change::plain(
            7,
            MarkValues {
                picked: Some(true),
                ..MarkValues::default()
            },
        ));
        assert_eq!(ctl.model.borrow().past.len(), 2, "later step on top");
        batch_done(ctl.album.get(), entries, step.group, vec![1, 2, 4]);
        {
            let model = ctl.model.borrow();
            assert_eq!(model.past.len(), 1, "only the dead bulk step went");
            assert_eq!(
                model.past[0].changes[0].id, 7,
                "the later mark's step is the one left"
            );
            for id in [1, 2, 4] {
                assert_eq!(
                    model.frame(id).unwrap().rejected,
                    0,
                    "refused bulk frame {id} is put back"
                );
            }
            assert_eq!(model.frame(7).unwrap().picked, 1);
        }
        assert_eq!(ctl.undo(), Some(7), "the later mark is still undoable");
        assert_eq!(ctl.model.borrow().frame(7).unwrap().picked, 0);
    }

    /// A mark reaches the engine from a single writer thread, in press
    /// order, and while one is out no album read may land over it.
    #[test]
    fn marks_are_written_in_press_order_off_the_window_thread() {
        let engine = Recorder::new(review());
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("review".into());
        let ctl = install_for_test_with(&app, engine.clone(), 1, true);
        let pick = |id| {
            Change::plain(
                id,
                MarkValues {
                    picked: Some(true),
                    ..MarkValues::default()
                },
            )
        };
        ctl.save_tracked(&[pick(1)], SaveTracking::default());
        ctl.save_tracked(&[pick(2)], SaveTracking::default());
        ctl.save_tracked(&[pick(3)], SaveTracking::default());
        assert_eq!(ctl.writes_out.get(), 3);
        assert!(
            !ctl.reply_is_current(ctl.payload_token.get(), ctl.album.get(), ctl.edit_seq.get()),
            "a read that began before the writes cannot stand in for the album"
        );
        let started = Instant::now();
        while engine.marks().len() < 3 && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let ids: Vec<i64> = engine.marks().into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, vec![1, 2, 3]);
    }

    /// A worker reply from a replaced controller must not clear or apply on
    /// the current one; an old request from the same instance may clear its
    /// own in-flight mark without applying.
    #[test]
    fn an_old_instance_reply_cannot_clear_the_new_controller() {
        let engine = Recorder::new(review());
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("review".into());
        let first = install_for_test_with(&app, engine.clone(), 1, false);
        let second = install_for_test_with(&app, engine.clone(), 1, false);
        let payload = review();
        let facts = review::build_facts(&payload);
        let keepers = stacks::keeper_ids(&payload.frames, &facts);
        let loaded = Some(Loaded {
            stamp: 0,
            review: payload,
            facts,
            keepers,
        });

        second.payload_inflight.set(true);
        assert!(!second.apply_async_reply(
            first.instance,
            second.payload_token.get(),
            second.album.get(),
            second.edit_seq.get(),
            loaded,
        ));
        assert!(
            second.payload_inflight.get(),
            "a replaced controller's reply cannot clear the new one"
        );

        second.payload_inflight.set(true);
        let old_token = second.payload_token.get();
        second
            .payload_token
            .set(second.payload_token.get().wrapping_add(1));
        assert!(!second.apply_async_reply(
            second.instance,
            old_token,
            second.album.get(),
            second.edit_seq.get(),
            None,
        ));
        assert!(
            !second.payload_inflight.get(),
            "a stale reply from this instance must release its held request"
        );
    }

    /// The worker stamps what it read: an equal payload keeps the stamp, so
    /// the next read can be answered "unchanged" without a compare; a change
    /// of the model's own (a mark) takes the stamp away.
    #[test]
    fn a_read_the_model_already_holds_leaves_its_stamp_and_a_mark_takes_it_away() {
        let engine = Recorder::new(review());
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("review".into());
        let ctl = install_for_test_with(&app, engine.clone(), 1, false);
        let payload = ctl.model.borrow().review.clone();
        let facts = review::build_facts(&payload);
        let keepers = stacks::keeper_ids(&payload.frames, &facts);
        assert_eq!(
            ctl.model.borrow().stamp,
            None,
            "a payload read the old way has no stamp"
        );
        ctl.payload_inflight.set(true);
        let applied = ctl.apply_async_reply(
            ctl.instance,
            ctl.payload_token.get(),
            ctl.album.get(),
            ctl.edit_seq.get(),
            Some(Loaded {
                stamp: 77,
                review: payload,
                facts,
                keepers,
            }),
        );
        assert!(!applied, "an equal payload applies nothing");
        assert_eq!(
            ctl.model.borrow().stamp,
            Some(77),
            "but the model now knows its stamp"
        );
        let id = ctl.model.borrow().review.frames[0].id;
        let mut change = Change {
            id,
            ..Change::default()
        };
        change.touched.stars = true;
        change.values.stars = Some(3);
        ctl.model.borrow_mut().patch(&change);
        assert_eq!(
            ctl.model.borrow().stamp,
            None,
            "a local mark invalidates it"
        );
    }

    /// A mark refreshes only its own burst, and leaves the album as a full
    /// rebuild would.
    #[test]
    fn a_mark_leaves_what_a_full_rebuild_makes() {
        let mut frames: Vec<Frame> = (1..=9)
            .map(|id| frame(id, (id - 1) / 3 + 1, (id as f64) / 10.0))
            .collect();
        frames[8].burst_key = None;
        let mut culled = detection(202, 4, None);
        culled.cull_reason = Some("soft".into());
        let review = Review {
            frames,
            detections: vec![detection(201, 2, None), culled],
            taste_head: false,
            newest_after_id: 0,
            dealer_checklist: None,
        };
        let mut model = Model::new(1, review, "bursts", "frame");
        for (id, picked, rejected, stars) in [
            (2, Some(true), None, None),
            (4, None, Some(true), None),
            (4, None, Some(false), None),
            (6, None, None, Some(5)),
            (9, None, Some(true), None),
            (2, Some(false), None, None),
        ] {
            let mut change = Change {
                id,
                ..Change::default()
            };
            change.touched.picked = picked.is_some();
            change.touched.rejected = rejected.is_some();
            change.touched.stars = stars.is_some();
            change.values.picked = picked;
            change.values.rejected = rejected;
            change.values.stars = stars;
            model.patch(&change);
            model.rebuild_marks(&[id]);
            // As text: two lists of the same dots are not equal to each other.
            let thumbs = |model: &Model| -> Vec<String> {
                let of = |frame: &Frame| format!("{:?}", model.rows[&frame.id].thumb);
                model.review.frames.iter().map(of).collect()
            };
            let quick = (
                thumbs(&model),
                model.keepers.clone(),
                model.facets.clone(),
                model.facts.clone(),
            );
            model.rebuild();
            assert_eq!(quick.0, thumbs(&model), "cards after {id}");
            assert_eq!(quick.1, model.keepers, "keepers after {id}");
            assert_eq!(quick.2, model.facets, "facets after {id}");
            assert_eq!(quick.3, model.facts, "facts after {id}");
        }
    }

    /// Install the window's coalescing warmer over a recorder engine, so a
    /// lifecycle test can see exactly which frames the viewers ask to make.
    fn install_warmer(engine: &Arc<Recorder>) {
        let cached = engine.clone();
        let make = engine.clone();
        crate::images::warm::install(
            move |id| cached.preview_path_cached(id).is_some(),
            move |id| make.preview_path(id).is_some(),
            |_, _| {},
        );
    }

    fn previews(engine: &Arc<Recorder>) -> Vec<i64> {
        engine
            .previews
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Wait for `count` asks, giving the warming worker its time.
    fn wait_previews(engine: &Arc<Recorder>, count: usize) -> Vec<i64> {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let seen = previews(engine);
            if seen.len() >= count {
                return seen;
            }
            assert!(
                Instant::now() < deadline,
                "the viewer never warmed its frame"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// L83: the row pass used to warm every missing preview in the album,
    /// decoding RAW files in the background for hours and leaving a
    /// "Loading preview" task in the activity block. The frames on show are
    /// warmed instead — and an arrow goes through the cheap selection path,
    /// not `viewer_rows`, so the warm must live with the open itself.
    #[test]
    fn a_cold_loupe_and_one_arrow_warm_both_shown_frames_only() {
        let engine = Recorder::new(review());
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("review".into());
        app.global::<Shell>().set_review_view("loupe".into());
        app.global::<Shell>().set_side_live(true);
        app.global::<Shell>().set_insp_live(true);
        install_warmer(&engine);
        let _loupe = loupe_ctl::install(&app, None, None, false);
        let ctl = install_for_test(&app, engine.clone(), 1);
        settle(&app);
        assert_eq!(ctl.current(), Some(1));
        // The shown frame warms first, then its neighbour (frame 1 has
        // none before it), so the next arrow finds its sharp view made.
        assert_eq!(
            wait_previews(&engine, 2),
            vec![1, 2],
            "the cold frame warms, then its neighbour"
        );

        app.global::<Shell>().invoke_hotkey("step-frame".into(), 1);
        settle(&app);
        assert_eq!(ctl.current(), Some(2), "the arrow moves to the next frame");
        let seen = wait_previews(&engine, 3);
        assert!(seen.contains(&3), "the new neighbour warms: {seen:?}");
        assert!(
            seen.iter().all(|id| (1..=3).contains(id)),
            "only the shown frames and their neighbours, nothing else in the album: {seen:?}"
        );
        crate::images::warm::shutdown();
    }

    /// A grid or Library window shows no picture: no RAW warm may start.
    #[test]
    fn a_hidden_viewer_starts_no_raw_warm() {
        let engine = Recorder::new(review());
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("library".into());
        app.global::<Shell>().set_review_view("grid".into());
        install_warmer(&engine);
        let _loupe = loupe_ctl::install(&app, None, None, false);
        let _ctl = install_for_test(&app, engine.clone(), 1);
        settle(&app);
        std::thread::sleep(Duration::from_millis(50));
        assert!(
            previews(&engine).is_empty(),
            "nothing shown, nothing decoded"
        );
        crate::images::warm::shutdown();
    }

    fn page(engine: Arc<Recorder>) -> (App, Rc<ReviewCtl>) {
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("review".into());
        app.global::<Shell>().set_review_view("grid".into());
        // The shell's sidebar is where Review's filters live; a bare window
        // has it off until the host turns it on for the page.
        app.global::<Shell>().set_side_live(true);
        app.global::<Shell>().set_insp_live(true);
        let ctl = install_for_test(&app, engine, 1);
        settle(&app);
        (app, ctl)
    }

    fn settle(app: &App) {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
    }

    fn at(app: &App, label: &str) -> Option<(LogicalPosition, LogicalSize)> {
        settle(app);
        let found =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label).next()?;
        Some((found.absolute_position(), found.size()))
    }

    fn click(app: &App, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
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
    }

    fn click_label(app: &App, label: &str) {
        let (at, size) = at(app, label).unwrap_or_else(|| panic!("no control named {label}"));
        click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        settle(app);
    }

    #[test]
    fn the_select_button_sits_in_the_toolbar_inside_a_900x620_window() {
        let app = window();
        app.window().set_size(LogicalSize::new(900.0, 620.0));
        app.global::<AppState>().set_page("review".into());
        app.global::<Shell>().set_side_live(true);
        app.global::<Shell>().set_insp_live(true);
        install_for_test(&app, Recorder::new(review()), 1);
        settle(&app);

        let (pos, size) = at(&app, "Select several photos").expect("the Select button");
        assert!(
            pos.x >= 0.0 && pos.x + size.width <= 900.0 + 0.5,
            "Select runs past the window's edge: {pos:?} {size:?}"
        );
        let (primary, _) = at(&app, "Export")
            .or_else(|| at(&app, "Suggest keepers"))
            .or_else(|| at(&app, "Accept all"))
            .unwrap_or((pos, size));
        assert!(
            pos.y < 120.0 && primary.y < 120.0,
            "Select is in the toolbar rows at the top, not a bar of its own: {pos:?}"
        );
        let grid_top = at(&app, "Show").map(|(at, _)| at.y);
        assert!(grid_top.is_none() || pos.y < grid_top.unwrap());
        assert!(
            at(&app, "Keeper").is_none() && at(&app, "Reject").is_none(),
            "no decide strip is drawn over the grid"
        );
    }

    #[test]
    fn the_select_button_turns_multi_select_on_and_off_like_the_s_key() {
        let (app, ctl) = page(Recorder::new(review()));
        app.global::<ReviewTopState>().invoke_filters_changed(
            "".into(),
            "flat".into(),
            "frame".into(),
            2,
        );
        settle(&app);
        assert!(!app.global::<GridState>().get_selecting());
        click_label(&app, "Select several photos");
        assert!(ctl.model.borrow().picking, "the button turned selecting on");
        assert!(app.global::<GridState>().get_selecting());
        assert!(
            app.global::<ReviewBodyState>().get_picking(),
            "and the button reads as on"
        );
        click_label(&app, "Select several photos");
        assert!(!ctl.model.borrow().picking);
        assert!(!app.global::<GridState>().get_selecting());
    }

    #[test]
    fn the_select_button_on_a_stacked_grid_says_what_to_change() {
        let (app, ctl) = page(Recorder::new(review()));
        app.global::<ReviewTopState>().invoke_filters_changed(
            "".into(),
            "bursts".into(),
            "frame".into(),
            2,
        );
        settle(&app);
        click_label(&app, "Select several photos");
        assert!(!ctl.model.borrow().picking, "a stacked grid cannot select");
    }

    #[test]
    fn a_flat_grid_pill_marks_through_review_so_it_undoes() {
        let engine = Recorder::new(review());
        let (app, ctl) = page(engine.clone());
        app.global::<ReviewTopState>().invoke_filters_changed(
            "".into(),
            "flat".into(),
            "frame".into(),
            2,
        );
        settle(&app);
        app.global::<GridState>().invoke_frame_kept(1);
        let marks = engine.marks();
        assert!(
            marks
                .iter()
                .any(|(id, args)| *id == 2 && args["picked"] == true),
            "the cell's Keeper pill wrote through the review queue: {marks:?}"
        );
        assert_eq!(
            ctl.model.borrow().past.len(),
            1,
            "a pill press is one undo step"
        );
    }

    #[test]
    fn an_empty_filter_leaves_the_loupe_blank_instead_of_panicking() {
        let (app, _ctl) = page(Recorder::new(review()));
        let _loupe = crate::screens::loupe_ctl::install(&app, None, None, false);
        app.global::<Shell>().set_review_view("loupe".into());
        app.global::<ReviewTopState>().invoke_filters_changed(
            "no-such-frame".into(),
            "bursts".into(),
            "frame".into(),
            2,
        );
        settle(&app);
        assert_eq!(
            app.global::<crate::LoupeState>().get_frames().row_count(),
            0,
            "no match: the strip is empty, the stage has nothing to open"
        );
        assert_eq!(app.global::<crate::LoupeState>().get_caption(), "");
    }

    #[test]
    fn the_loupe_grid_pill_returns_to_review_grid() {
        let (app, _ctl) = page(Recorder::new(review()));
        let _loupe = crate::screens::loupe_ctl::install(&app, None, None, false);
        app.global::<Shell>().set_review_view("loupe".into());
        app.global::<crate::LoupeState>().invoke_close();
        settle(&app);
        assert_eq!(
            app.global::<Shell>().get_review_view().as_str(),
            "grid",
            "the Grid pill and G go back to the album's grid"
        );
        assert_eq!(app.global::<AppState>().get_page().as_str(), "review");
    }

    #[test]
    fn a_star_in_compare_and_a_loupe_selection_write_through_review() {
        let engine = Recorder::new(review());
        let (app, _ctl) = page(engine.clone());

        // Compare's stars are Review's: the engine is asked and the frame's
        // stars follow, instead of a local colour the next feed wipes.
        crate::screens::review::viewer_selected(&app, 2);
        crate::screens::review::viewer_star(&app, 2, 4);
        let marks = engine.marks();
        assert!(
            marks
                .iter()
                .any(|(id, args)| *id == 2 && args["stars"].as_i64() == Some(4)),
            "the star was written through the review queue: {marks:?}"
        );
        settle(&app);
        assert_eq!(
            review::frame_stars(_ctl.model.borrow().frame(2).unwrap()),
            4,
            "the frame's stars follow the mark at once"
        );

        // The loupe's filmstrip is Review's current frame too.
        crate::screens::review::viewer_selected(&app, 4);
        settle(&app);
        assert_eq!(
            app.global::<ReviewBodyState>().get_frame_name(),
            "IMG_0004.CR3",
            "a frame picked in the loupe is Review's current frame"
        );
    }

    #[test]
    fn p_on_the_current_frame_works_with_the_loupe_open() {
        let engine = Recorder::new(review());
        let (app, _ctl) = page(engine.clone());
        let _loupe = crate::screens::loupe_ctl::install(&app, None, None, false);
        app.global::<Shell>().set_review_view("loupe".into());
        crate::screens::review::viewers_shown(&app);
        settle(&app);
        // The publish behind this press feeds the open loupe, which opens the
        // frame and may ask this body to move: no RefCell re-entry.
        app.global::<Shell>().invoke_hotkey("keep".into(), 0);
        settle(&app);
        assert!(
            engine
                .marks()
                .iter()
                .any(|(id, args)| *id == 1 && args["picked"] == true),
            "P marked the album's first frame with the loupe open"
        );
    }

    #[test]
    fn the_loupe_gets_the_albums_frames_not_the_demo_burst() {
        use slint::Model;

        let (app, _ctl) = page(Recorder::new(review()));
        // Main installs the live viewer empty on every run; only the demo
        // page seeds the mock burst.
        let _loupe = crate::screens::loupe_ctl::install(&app, None, None, false);
        let loupe = app.global::<crate::LoupeState>();
        assert_eq!(
            loupe.get_frames().row_count(),
            0,
            "a live loupe starts empty: no demo burst on a live run (P0)"
        );

        // The toolbar's view switch hands the album over before the first
        // paint, so the stage is never the demo's.
        app.global::<Shell>().set_review_view("loupe".into());
        crate::screens::review::viewers_shown(&app);
        settle(&app);
        let frames = loupe.get_frames();
        assert_eq!(
            frames.row_count(),
            7,
            "the strip walks the album's visible frames"
        );
        assert_eq!(frames.row_data(0).unwrap().name, "IMG_0001.CR3");
        assert_eq!(loupe.get_caption(), "IMG_0001.CR3");
        assert_eq!(
            loupe.get_position(),
            "Frame 1 of 3 · burst 1 of 3",
            "the position names the frame in its burst, and the burst"
        );
        assert_eq!(
            loupe.get_strip_head(),
            "Burst 1 · 3 photos · No keeper",
            "the head describes the current burst, not the whole album"
        );
    }

    #[test]
    fn a_demo_loupe_keeps_its_own_burst_through_review_adoption() {
        use slint::Model;

        // The native `--page loupe-demo` start: main installs the demo viewer
        // first, then the Review body at engine adoption. Review publishes its
        // album feed into the same slot; on the demo page that feed used to
        // replace the demo rows and clear the picture, leaving a black stage
        // under the feed's caption. The demo page must keep its own burst.
        let (app, _ctl) = page(Recorder::new(review()));
        app.global::<AppState>().set_page("loupe-demo".into());
        let _loupe = loupe_ctl::install(&app, Some(3), None, true);
        let loupe = app.global::<crate::LoupeState>();
        assert_eq!(loupe.get_frames().row_count(), 3, "the demo burst");
        assert_eq!(loupe.get_caption(), "IMG_1000.CR3");

        viewers_shown(&app);
        settle(&app);
        assert_eq!(
            loupe.get_frames().row_count(),
            3,
            "Review's adoption feed did not take the demo page's burst"
        );
        assert_eq!(
            loupe.get_frames().row_data(0).unwrap().id,
            1000,
            "the demo's first frame still owns the stage"
        );
        assert_eq!(loupe.get_caption(), "IMG_1000.CR3");
    }

    /// R1: after the loupe is up, Review navigation alone (no further view
    /// switch) must move it. The frame identity is asserted on strip and grid
    /// model.
    #[test]
    fn the_loupe_follows_review_navigation() {
        use slint::Model;

        let (app, ctl) = page(Recorder::new(review()));
        let _loupe = crate::screens::loupe_ctl::install(&app, None, None, false);
        let loupe = app.global::<crate::LoupeState>();

        app.global::<Shell>().set_review_view("loupe".into());
        crate::screens::review::viewers_shown(&app);
        settle(&app);
        assert_eq!(loupe.get_caption(), "IMG_0001.CR3");
        assert_eq!(
            loupe.get_frames().row_data(0).unwrap().id,
            1,
            "the strip walks the album's frames, in order"
        );

        // An arrow's worth of navigation: `go_to` is what the grid's
        // current-changed handler does. No viewers_shown call follows, so
        // only the publish path can move the loupe.
        ctl.go_to(Some(2));
        settle(&app);
        assert_eq!(
            loupe.get_caption(),
            "IMG_0002.CR3",
            "the loupe follows the selection"
        );
        assert_eq!(loupe.get_selected(), 1, "the strip's ring follows too");
        assert_eq!(loupe.get_position(), "Frame 2 of 3 · burst 1 of 3");
        assert_eq!(
            app.global::<ReviewBodyState>().get_frame_name(),
            "IMG_0002.CR3",
            "grid, strip and loupe name one frame"
        );
    }

    /// R1: walking in the loupe and leaving with G must land back on the
    /// frame the viewer walked to, not reset the grid to its first frame.
    #[test]
    fn leaving_the_loupe_keeps_the_frame_it_walked_to() {
        let (app, ctl) = page(Recorder::new(review()));
        let _loupe = crate::screens::loupe_ctl::install(&app, None, None, false);
        app.global::<Shell>().set_review_view("loupe".into());
        crate::screens::review::viewers_shown(&app);
        settle(&app);

        app.global::<crate::LoupeState>().invoke_step_frame(1);
        settle(&app);
        assert_eq!(ctl.model.borrow().selected, Some(2));
        assert_eq!(
            app.global::<ReviewBodyState>().get_frame_name(),
            "IMG_0002.CR3",
            "the strip followed the loupe's walk"
        );

        app.global::<crate::LoupeState>().invoke_close();
        settle(&app);
        // The view switch back to the grid (`set_review_view` in main)
        // re-syncs the rebuilt grid element to the committed frame.
        crate::screens::review::grid_shown(&app);
        settle(&app);
        assert_eq!(
            ctl.model.borrow().selected,
            Some(2),
            "the round trip through the loupe kept the selection"
        );
        assert_eq!(
            app.global::<ReviewBodyState>().get_frame_name(),
            "IMG_0002.CR3",
            "the grid comes back on the frame the loupe left"
        );
    }

    /// P0/R2: a live run's viewers start empty and, once fed, draw only the
    /// album frame's own detections — never the demo burst's boxes.
    #[test]
    fn live_viewers_show_the_albums_detections_only() {
        use slint::Model;

        let mut payload = review();
        payload.detections[0].x1 = Some(1000.0);
        payload.detections[0].y1 = Some(500.0);
        payload.detections[0].x2 = Some(3000.0);
        payload.detections[0].y2 = Some(2000.0);
        let (app, _ctl) = page(Recorder::new(payload));
        let _loupe = crate::screens::loupe_ctl::install(&app, None, None, false);
        let loupe = app.global::<crate::LoupeState>();
        assert_eq!(loupe.get_frames().row_count(), 0, "no fixture frames live");
        assert_eq!(loupe.get_boxes().row_count(), 0, "no fixture boxes live");

        app.global::<Shell>().set_review_view("loupe".into());
        crate::screens::review::viewers_shown(&app);
        settle(&app);
        assert_eq!(loupe.get_caption(), "IMG_0001.CR3");
        assert_eq!(loupe.get_boxes().row_count(), 1, "the frame's own box");
        assert_eq!(
            loupe.get_boxes().row_data(0).unwrap().label,
            "car 103F",
            "the real detection's label, not a demo overlay"
        );
        for row in 0..loupe.get_frames().row_count() {
            let name = loupe.get_frames().row_data(row).unwrap().name;
            assert!(
                name.starts_with("IMG_000"),
                "strip row {row} is an album frame, not {name}"
            );
        }
    }

    /// The real library's shape (2141 frames): a thumbnail path for every
    /// frame, a preview path for none. The loupe/compare row must point
    /// its view at the thumb (the visible fallback, upgraded later by the
    /// resolver once a cached preview exists) while keeping the frame's
    /// real pixel size for the fit arithmetic.
    #[test]
    fn a_frame_without_a_preview_falls_back_to_its_thumbnail_at_real_size() {
        let mut only = frame(9, 3, 0.9);
        only.thumb_path = Some("/photos/thumb-9.jpg".into());
        let mut payload = review();
        payload.frames = vec![only];
        payload.detections.clear();
        let engine = Recorder::new(payload);
        let api = Api::new(engine.clone());
        let model = Model::new(1, engine.review(1).unwrap(), "bursts", "frame");
        let shown = model.shown();
        assert_eq!(shown.frames.len(), 1);
        let rows = viewer_rows(&model, &api, &shown);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].thumb, PathBuf::from("/photos/thumb-9.jpg"));
        assert_eq!(
            rows[0].view, rows[0].thumb,
            "the thumb is the view while no preview is cached"
        );
        assert_eq!(
            (rows[0].width, rows[0].height),
            (6000.0, 4000.0),
            "fit reads the photo's real size, not the thumb's"
        );
        assert!(rows[0].cover, "the strip shows what the wall's card does");
    }

    #[test]
    fn every_control_of_the_toolbar_and_the_filters_is_found_by_its_accessible_label() {
        let (app, _) = page(Recorder::new(review()));
        for label in ["Select several photos", "Show", "Stars", "Colour label"] {
            assert!(
                i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, label)
                    .count()
                    >= 1,
                "the body carries a control named {label}"
            );
        }
        // The facet sections the album reads.
        assert!(
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Numbers")
                .count()
                >= 1
        );
    }

    #[test]
    fn a_filter_section_keeps_its_fold_through_a_mark() {
        let (app, ctl) = page(Recorder::new(review()));
        let numbers = || {
            settle(&app);
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Numbers")
                .next()
                .expect("the album has race numbers")
        };
        let before = numbers().accessible_expanded();
        numbers().invoke_accessible_default_action();
        let after = numbers().accessible_expanded();
        assert_ne!(before, after, "a press folds it or opens it");
        ctl.hotkey("keep", 0);
        assert_eq!(numbers().accessible_expanded(), after);
    }

    #[test]
    fn the_keep_key_picks_the_frame_optimistically_and_stores_it_once() {
        let engine = Recorder::new(review());
        let (app, ctl) = page(engine.clone());
        // No auto-advance: the cursor must stay on the frame it decided.
        app.global::<ReviewBodyState>().set_auto_advance(false);
        ctl.hotkey("keep", 0);
        settle(&app);
        let model = ctl.model.borrow();
        let frame = model.frame(1).unwrap();
        assert_eq!(frame.picked, 1);
        drop(model);
        let marks = engine.marks();
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].0, 1);
        assert_eq!(marks[0].1.get("picked"), Some(&json!(true)));
        ctl.hotkey("keep", 0);
        settle(&app);
        assert_eq!(
            ctl.model.borrow().frame(1).unwrap().picked,
            0,
            "a second press undoes the keeper"
        );
    }

    #[test]
    fn the_reject_key_and_the_star_keys_mark_the_current_frame() {
        let engine = Recorder::new(review());
        let (app, ctl) = page(engine.clone());
        app.global::<ReviewBodyState>().set_auto_advance(false);
        ctl.hotkey("cull", 0);
        settle(&app);
        assert_ne!(ctl.model.borrow().frame(1).unwrap().rejected, 0);
        ctl.hotkey("cull", 0);
        settle(&app);
        assert_eq!(
            ctl.model.borrow().frame(1).unwrap().rejected,
            0,
            "X again clears it"
        );
        ctl.mark_stars(1, 3);
        settle(&app);
        assert_eq!(review::frame_stars(ctl.model.borrow().frame(1).unwrap()), 3);
    }

    #[test]
    fn a_committed_frame_change_moves_the_inspector_with_the_strip() {
        // L70final review M1: the flat grid commits through `publish`, which
        // set the strip's frame name but never told the inspector, so the
        // pane kept showing the previous frame.
        let (app, ctl) = page(Recorder::new(review()));
        let _insp = crate::screens::inspector::install_over(
            &app,
            json!({ "id": 1, "status": "done" }),
            json!({}),
            review(),
            None,
            None,
            false,
        );
        let ui = app.global::<InspectorState>();
        assert!(ui.get_file_line().as_str().contains("IMG_0001.CR3"));
        ctl.go_to(Some(4));
        assert_eq!(
            app.global::<ReviewBodyState>().get_frame_name().as_str(),
            "IMG_0004.CR3"
        );
        assert!(
            ui.get_file_line().as_str().contains("IMG_0004.CR3"),
            "inspector followed the committed frame: {}",
            ui.get_file_line().as_str()
        );
    }

    #[test]
    fn a_mark_is_one_undo_step_and_undo_puts_the_frame_back() {
        let engine = Recorder::new(review());
        let (_app, ctl) = page(engine.clone());
        ctl.mark_current(MarkValues {
            rejected: Some(true),
            ..MarkValues::default()
        });
        assert_eq!(ctl.model.borrow().frame(1).unwrap().rejected, 1);
        let back = ctl.undo().expect("one step to undo");
        assert_eq!(back, 1);
        assert_eq!(ctl.model.borrow().frame(1).unwrap().rejected, 0);
        // The restore is stored too: the engine sees the frame put back.
        let last = engine.marks().last().cloned().unwrap();
        assert_eq!(last.1.get("rejected"), Some(&json!(false)));
    }

    #[test]
    fn the_loupe_walks_the_wall_whatever_it_is_sorted_by() {
        let (app, ctl) = page(Recorder::new(review()));
        let _loupe = crate::screens::loupe_ctl::install(&app, None, None, false);
        app.global::<ReviewTopState>().invoke_filters_changed(
            "".into(),
            "bursts".into(),
            "worst".into(),
            200,
        );
        assert_eq!(
            ctl.model.borrow().row_ids,
            vec![4, 5, 6, 1, 2, 3, 7],
            "the lowest rated burst first, its photos in the order of its tray"
        );
        ctl.go_to(Some(6));
        app.global::<Shell>().set_review_view("loupe".into());
        crate::screens::review::viewers_shown(&app);
        settle(&app);
        ctl.hotkey("step-frame", 1);
        assert_eq!(
            ctl.current(),
            Some(1),
            "past the burst's end to the next card"
        );
        assert_eq!(
            app.global::<crate::LoupeState>().get_position(),
            "Frame 1 of 3 · burst 2 of 3",
            "by its place on the wall"
        );
    }

    #[test]
    fn a_wall_of_duplicates_has_a_card_for_each_set_and_no_other() {
        let mut album = review();
        album.frames[1].dupe_key = Some(5);
        album.frames[3].dupe_key = Some(5);
        album.frames[6].dupe_key = Some(6);
        let (app, ctl) = page(Recorder::new(album));
        let pick = |group: &str| {
            let top = app.global::<ReviewTopState>();
            top.invoke_filters_changed("".into(), group.into(), "frame".into(), 200);
            settle(&app);
        };
        pick("dupes");
        assert_eq!(app.global::<crate::StacksState>().get_count(), 1);
        assert_eq!(
            ctl.model.borrow().row_ids,
            vec![2, 4],
            "a set of one is no duplicate"
        );
        ctl.go_to(Some(4));
        ctl.hotkey("stack-keep", 0);
        let decided = |id: i64| {
            let model = ctl.model.borrow();
            let frame = model.frame(id).unwrap();
            (frame.picked, frame.rejected)
        };
        assert_eq!(
            (decided(4), decided(2)),
            ((1, 0), (0, 1)),
            "one of the set is kept"
        );
        assert_eq!(
            (decided(1), decided(5)),
            ((0, 0), (0, 0)),
            "their bursts are left alone"
        );
        pick("bursts");
        assert_eq!(app.global::<crate::StacksState>().get_count(), 3);
    }

    #[test]
    fn another_album_opens_with_every_photo_on_the_wall() {
        let (_app, ctl) = page(Recorder::new(review()));
        ctl.rescope(|model| {
            model.filters.search = "0001".into();
            model.filters.min_stars = 2;
        });
        assert_eq!(ctl.model.borrow().visible().len(), 1);
        ctl.switch_album(2, review(), None);
        assert_eq!(ctl.model.borrow().visible().len(), 7);
    }

    #[test]
    fn the_toolbar_follows_the_marks_and_the_album() {
        let mut album = review();
        for suggested in [0, 3, 6] {
            album.frames[suggested].burst_pick = Some(1);
        }
        let mut other = album.clone();
        other.frames.truncate(3);
        other.detections.truncate(3);
        let engine = Recorder::new(album);
        let (app, ctl) = page(engine.clone());
        let _bar = crate::screens::review_top::install_for_test(
            &app,
            engine.clone(),
            json!({ "id": 1, "label": "One", "status": "done", "total": 7, "done": 7 }),
            json!({}),
            None,
        );
        let top = app.global::<ReviewTopState>();
        let wait = || i_slint_backend_testing::mock_elapsed_time(COUNT_AFTER * 2);
        wait();
        assert_eq!(top.get_reviewed(), " · Bursts reviewed: 0 of 3");
        assert!(
            top.get_primary().starts_with("Identify "),
            "{}",
            top.get_primary()
        );

        ctl.press(7, "keep");
        assert_eq!(
            top.get_reviewed(),
            " · Bursts reviewed: 0 of 3",
            "a held key is not counted"
        );
        wait();
        assert_eq!(top.get_reviewed(), " · Bursts reviewed: 1 of 3");

        // Identify has read them all and they were accepted.
        for detection in &mut engine.review.lock().unwrap().detections {
            detection.read_at = Some(1.0);
            detection.reviewed = 1;
        }
        ctl.refresh();
        wait();
        assert_eq!(top.get_primary(), "Export");

        // Another album brings its own numbers with it.
        ctl.switch_album(2, other, None);
        assert_eq!(top.get_reviewed(), " · Bursts reviewed: 0 of 1");
        assert!(
            top.get_primary().starts_with("Identify "),
            "{}",
            top.get_primary()
        );
    }

    /// The album with its first burst set aside by the engine: a subject it
    /// faulted, a photo blurred all over, and one with only a bystander in it.
    fn set_aside() -> Review {
        let mut album = review();
        album.detections[0].cull_reason = Some("soft".into());
        album.frames[1].flaw = Some("blurred".into());
        album.detections[2].bystander = Some(1);
        album
    }

    #[test]
    fn a_reject_of_the_engines_is_taken_back_and_put_back_like_one_by_hand() {
        let (_app, ctl) = page(Recorder::new(set_aside()));
        for id in [1, 2, 3] {
            ctl.go_to(Some(id));
            assert!(ctl.rejected(id), "frame {id} starts set aside");
            ctl.hotkey("cull", 0);
            assert!(!ctl.rejected(id), "frame {id} is among the photos again");
            assert_eq!(ctl.current(), Some(id), "and stays there to be looked at");
            // The subjects keep their reasons, so the take-back can only
            // overrule the derived reject with a pick: no hand reject is
            // written or cleared.
            let frame = ctl.model.borrow().frame(id).unwrap().clone();
            assert_eq!(
                (frame.picked, frame.rejected),
                (1, 0),
                "frame {id} is taken back by a pick, its subjects untouched"
            );
            assert_eq!(ctl.undo(), Some(id));
            assert!(ctl.rejected(id), "an undo sets frame {id} aside again");
            let frame = ctl.model.borrow().frame(id).unwrap().clone();
            assert_eq!(
                (frame.picked, frame.rejected),
                (0, 0),
                "frame {id} is back to the engine's reject, not a hand reject"
            );
        }
    }

    #[test]
    fn the_right_panes_buttons_decide_in_review() {
        let engine = Recorder::new(set_aside());
        let (app, ctl) = page(engine.clone());
        let _insp = crate::screens::inspector::install_over(
            &app,
            json!({ "id": 1, "status": "done" }),
            json!({}),
            set_aside(),
            None,
            None,
            false,
        );
        let ui = app.global::<InspectorState>();
        ctl.go_to(Some(2));
        assert_eq!(ui.get_reject_text(), "Undo reject");
        ui.invoke_reject_clicked();
        assert!(!ctl.rejected(2), "the wall's card has it too");
        assert_eq!(
            ui.get_reject_text(),
            "Reject",
            "the button takes the word it now has"
        );
        assert_eq!(ctl.current(), Some(2), "the photo the button is for stays");
        assert_eq!(engine.marks().last().unwrap().0, 2, "the engine heard");
        ui.invoke_stars_picked(4);
        assert_eq!(ctl.model.borrow().frame(2).unwrap().manual_stars, Some(4));
        ui.invoke_clear_clicked();
        assert_eq!(ui.get_star_source(), "Measured");
        assert_eq!(
            ctl.model.borrow().past.len(),
            3,
            "each press is one undo step"
        );
        for _ in 0..3 {
            ctl.undo();
        }
        assert_eq!(
            ui.get_reject_text(),
            "Undo reject",
            "and the pane follows them back"
        );
    }

    #[test]
    fn a_stack_action_keeps_one_frame_and_culls_the_rest_as_one_undo_step() {
        let (_app, ctl) = page(Recorder::new(review()));
        ctl.go_to(Some(2));
        ctl.stack_action(true);
        {
            let model = ctl.model.borrow();
            assert_eq!(model.frame(1).unwrap().rejected, 1);
            assert_eq!(model.frame(2).unwrap().picked, 1);
            assert_eq!(model.frame(3).unwrap().rejected, 1);
            // The burst's frames were one step, not three.
            assert_eq!(model.past.len(), 1);
            assert_eq!(model.past[0].changes.len(), 3);
        }
        assert_eq!(ctl.undo(), Some(2), "back on the frame it was pressed on");
        assert_eq!(ctl.model.borrow().frame(1).unwrap().rejected, 0);
    }

    #[test]
    fn a_pill_in_the_open_burst_marks_its_own_frame_and_undoes() {
        let engine = Recorder::new(review());
        let (app, ctl) = page(engine.clone());
        let stacks = app.global::<StacksState>();
        stacks.invoke_enter();
        stacks.invoke_strip_decided(1, false);
        settle(&app);
        assert_eq!(ctl.model.borrow().frame(2).unwrap().rejected, 1);
        assert_eq!(ctl.current(), Some(2), "the cursor stays with the pointer");
        let cell = stacks.get_strip().row_data(1).unwrap();
        assert!(cell.culled, "the frame says so in the drawer");
        // The same pill takes it back, and each press is one undo step.
        stacks.invoke_strip_decided(1, false);
        settle(&app);
        assert_eq!(ctl.model.borrow().frame(2).unwrap().rejected, 0);
        assert_eq!(ctl.model.borrow().past.len(), 2);
        assert_eq!(engine.marks().last().unwrap().0, 2, "and the engine heard");
    }

    #[test]
    fn the_bulk_bar_marks_every_picked_frame_and_puts_a_failed_one_back() {
        let engine = Recorder::new(review());
        let (app, ctl) = page(engine.clone());
        {
            let mut model = ctl.model.borrow_mut();
            model.grouping = "flat".into();
            model.picked = vec![1, 2, 4];
        }
        *engine.fail.lock().unwrap() = vec![2];
        ctl.bulk_apply("cull");
        {
            let model = ctl.model.borrow();
            assert_eq!(model.frame(1).unwrap().rejected, 1);
            // The refused frame is restored, not left optimistically culled.
            assert_eq!(model.frame(2).unwrap().rejected, 0);
            assert_eq!(model.frame(4).unwrap().rejected, 1);
            // One batch is one undo step, and only for the ones that stayed.
            assert_eq!(model.past.len(), 1);
        }
        let _ = app;
    }

    /// Toasts currently showing, as texts.
    fn toast_texts(app: &App) -> Vec<String> {
        let toasts = app.global::<Shell>().get_toasts();
        (0..toasts.row_count())
            .filter_map(|at| toasts.row_data(at))
            .map(|note| note.text.to_string())
            .collect()
    }

    #[test]
    fn the_newest_view_offers_copy_and_open_for_its_shown_picks() {
        let mut payload = review();
        payload.newest_after_id = 3;
        let engine = Recorder::new(payload);
        let (app, ctl) = page(engine.clone());
        let body = app.global::<ReviewBodyState>();
        assert!(
            !body.get_newest_actions_visible(),
            "the copy/open actions wait for the newest-session picks"
        );

        body.invoke_filter_picked("show".into(), "newest".into());
        settle(&app);
        assert!(
            body.get_newest_actions_visible(),
            "the newest view shows its actions"
        );
        assert_eq!(body.get_newest_picks_count(), 2, "one pick per new burst");

        // Copy: a fake folder, so no dialog opens; the engine call is the
        // wiring under test (the copy itself is the engine's test).
        let dest = PathBuf::from("/tmp/picks-dest-test");
        *ctl.copy_folder.borrow_mut() = Rc::new(move || Some(dest.clone()));
        body.invoke_newest_copy_picks();
        settle(&app);
        let calls = engine.calls.lock().unwrap();
        let copy = calls
            .iter()
            .find(|(action, _)| action == "copy_picks")
            .expect("the copy went to the engine");
        assert_eq!(copy.1["jobId"], 1);
        assert_eq!(copy.1["destination"], "/tmp/picks-dest-test");
        assert_eq!(copy.1["ids"], json!([4, 7]));
        drop(calls);
        assert!(
            toast_texts(&app)
                .iter()
                .any(|text| text.contains("2 picks copied")),
            "the brought-back count is shown: {:?}",
            toast_texts(&app)
        );

        // Open: a recording opener, so no program is spawned.
        let opened = Rc::new(RefCell::new(Vec::<String>::new()));
        let seen = opened.clone();
        *ctl.open_path.borrow_mut() = Rc::new(move |path: &str| {
            seen.borrow_mut().push(path.to_string());
            Ok(())
        });
        body.invoke_newest_open_picks();
        settle(&app);
        assert_eq!(
            *opened.borrow(),
            vec![
                "/photos/IMG_0004.CR3".to_string(),
                "/photos/IMG_0007.CR3".to_string()
            ],
            "exactly the shown picks are opened"
        );
    }

    #[test]
    fn opening_more_than_twenty_picks_asks_first_and_cancel_opens_nothing() {
        let payload = Review {
            frames: (1..=25).map(|id| frame(id, id, 0.9)).collect(),
            detections: (1..=25).map(|id| detection(100 + id, id, None)).collect(),
            taste_head: false,
            newest_after_id: 0,
            dealer_checklist: None,
        };
        let (app, ctl) = page(Recorder::new(payload));
        crate::dialogs::install(&app);
        // The newest view, whose shown picks the Open action acts on.
        app.global::<ReviewBodyState>()
            .invoke_filter_picked("show".into(), "newest".into());
        settle(&app);
        assert_eq!(
            app.global::<ReviewBodyState>().get_newest_picks_count(),
            25,
            "every burst contributes its pick"
        );
        let opened = Rc::new(RefCell::new(Vec::<String>::new()));
        let seen = opened.clone();
        *ctl.open_path.borrow_mut() = Rc::new(move |path: &str| {
            seen.borrow_mut().push(path.to_string());
            Ok(())
        });

        ctl.open_newest_picks();
        settle(&app);
        assert!(app.get_confirm_open(), "more than twenty picks asks first");
        assert_eq!(
            app.get_confirm_title().as_str(),
            "Open 25 photos in your photo program?"
        );
        assert!(
            opened.borrow().is_empty(),
            "nothing opens before the answer"
        );

        app.invoke_confirm_answered(false);
        settle(&app);
        assert!(!app.get_confirm_open());
        assert!(opened.borrow().is_empty(), "Cancel opens nothing");

        ctl.open_newest_picks();
        settle(&app);
        assert!(
            app.get_confirm_open(),
            "asking again shows the confirm again"
        );
        app.invoke_confirm_answered(true);
        settle(&app);
        assert_eq!(opened.borrow().len(), 25, "confirm opens every pick");
    }

    #[test]
    fn a_refused_single_mark_leaves_no_undo_step_and_no_success_toast() {
        let engine = Recorder::new(review());
        let (app, ctl) = page(engine.clone());
        app.global::<Shell>().set_job(1);
        *engine.fail.lock().unwrap() = vec![1];
        ctl.mark_current(MarkValues {
            picked: Some(true),
            ..Default::default()
        });
        settle(&app);
        {
            let model = ctl.model.borrow();
            assert_eq!(
                model.frame(1).unwrap().picked,
                0,
                "the refused mark is put back"
            );
            assert!(
                model.past.is_empty(),
                "no undo step for a mark that never landed"
            );
            assert!(
                !model.rows[&1].thumb.picked,
                "the grid row is rebuilt, not left showing the refused keep"
            );
            assert!(
                !model.keepers.contains(&1),
                "the keeper ranking drops the refused keep too"
            );
        }
        let texts = toast_texts(&app);
        assert!(
            texts.iter().any(|text| text.contains("engine busy")),
            "the failure is said: {texts:?}"
        );
        assert!(
            !texts.iter().any(|text| text.contains("Kept")),
            "no success word for a refused mark: {texts:?}"
        );
    }

    #[test]
    fn a_landed_single_mark_says_kept_once_the_engine_has_it() {
        let (app, ctl) = page(Recorder::new(review()));
        app.global::<Shell>().set_job(1);
        ctl.mark_current(MarkValues {
            picked: Some(true),
            ..Default::default()
        });
        settle(&app);
        assert_eq!(ctl.model.borrow().past.len(), 1);
        assert_eq!(ctl.model.borrow().frame(1).unwrap().picked, 1);
        let texts = toast_texts(&app);
        assert!(
            texts.iter().any(|text| text.contains("Kept")),
            "the landed mark is said: {texts:?}"
        );
    }

    /// Pick a frame, reject it by mistake, undo: the pick the reject cleared
    /// comes back. The mirror holds too: picking a hand-rejected frame
    /// clears the reject, and undoing the pick brings the reject back.
    #[test]
    fn undoing_a_reject_brings_the_pick_back_and_the_mirror_holds() {
        let (_app, ctl) = page(Recorder::new(review()));
        let flags = |ctl: &ReviewCtl, id: i64| {
            let frame = ctl.model.borrow().frame(id).unwrap().clone();
            (frame.picked, frame.rejected)
        };
        ctl.go_to(Some(1));
        ctl.hotkey("keep", 0);
        assert_eq!(flags(&ctl, 1), (1, 0), "picked");
        ctl.go_to(Some(1));
        ctl.hotkey("cull", 0);
        assert_eq!(flags(&ctl, 1), (0, 1), "rejected by mistake");
        assert_eq!(ctl.undo(), Some(1));
        assert_eq!(
            flags(&ctl, 1),
            (1, 0),
            "undo brings back the pick the reject cleared"
        );
        assert_eq!(ctl.redo(), Some(1));
        assert_eq!(flags(&ctl, 1), (0, 1), "redo rejects and clears it again");
        ctl.hotkey("pick-frame", 1);
        assert_eq!(flags(&ctl, 1), (1, 0), "the pick clears the hand reject");
        assert_eq!(ctl.undo(), Some(1));
        assert_eq!(
            flags(&ctl, 1),
            (0, 1),
            "undoing the pick brings the reject back"
        );
        assert_eq!(ctl.redo(), Some(1));
        assert_eq!(flags(&ctl, 1), (1, 0), "redo picks and clears it again");
    }

    /// A subject rejected by hand (reason standing) on a frame with a clean
    /// foreground subject: rejecting the frame, undoing, rejecting and
    /// taking it back all leave the subject's reject and reason alone.
    #[test]
    fn a_frame_reject_taken_back_leaves_subject_rejects_and_reasons_alone() {
        let mut album = review();
        album.detections[0].rejected = 1;
        album.detections[0].cull_reason = Some("behind".into());
        album.detections.push(detection(108, 1, None));
        let (_app, ctl) = page(Recorder::new(album));
        let subjects = |ctl: &ReviewCtl| {
            let model = ctl.model.borrow();
            let standing = |id: i64| {
                let det = model
                    .review
                    .detections
                    .iter()
                    .find(|det| det.id == id)
                    .unwrap();
                (det.rejected, det.cull_reason.clone())
            };
            (
                standing(101),
                standing(108),
                model
                    .fact(1)
                    .unwrap()
                    .dets
                    .iter()
                    .find(|det| det.id == 101)
                    .map(|det| (det.rejected, det.cull_reason.clone())),
            )
        };
        let whole = (
            (1, Some("behind".to_string())),
            (0, None),
            Some((1, Some("behind".to_string()))),
        );
        assert_eq!(subjects(&ctl), whole, "as loaded");
        ctl.go_to(Some(1));
        ctl.hotkey("cull", 0);
        assert_eq!(ctl.model.borrow().frame(1).unwrap().rejected, 1);
        assert_eq!(subjects(&ctl), whole, "rejecting the frame keeps them");
        assert_eq!(ctl.undo(), Some(1));
        assert_eq!(ctl.model.borrow().frame(1).unwrap().rejected, 0);
        assert_eq!(subjects(&ctl), whole, "undoing the reject keeps them");
        ctl.go_to(Some(1));
        ctl.hotkey("cull", 0);
        ctl.go_to(Some(1));
        ctl.hotkey("cull", 0);
        assert_eq!(ctl.model.borrow().frame(1).unwrap().rejected, 0);
        assert_eq!(subjects(&ctl), whole, "taking the reject back keeps them");
    }

    #[test]
    fn a_refused_undo_keeps_the_step_undoable_and_says_no_undone() {
        let engine = Recorder::new(review());
        let (app, ctl) = page(engine.clone());
        app.global::<Shell>().set_job(1);
        ctl.mark_current(MarkValues {
            rejected: Some(true),
            ..Default::default()
        });
        assert_eq!(ctl.model.borrow().past.len(), 1);
        *engine.fail.lock().unwrap() = vec![1];
        app.global::<Shell>().invoke_hotkey("undo".into(), 0);
        settle(&app);
        {
            let model = ctl.model.borrow();
            assert_eq!(
                model.frame(1).unwrap().rejected,
                1,
                "the refused undo is put back"
            );
            assert_eq!(model.past.len(), 1, "the step is still there to undo");
            assert!(
                model.future.is_empty(),
                "nothing was undone, so nothing is redoable"
            );
        }
        let texts = toast_texts(&app);
        assert!(
            !texts.iter().any(|text| text.contains("Undone")),
            "no success word for a refused undo: {texts:?}"
        );
        // The engine well again: the same step undoes now.
        engine.fail.lock().unwrap().clear();
        app.global::<Shell>().invoke_hotkey("undo".into(), 0);
        settle(&app);
        assert_eq!(ctl.model.borrow().frame(1).unwrap().rejected, 0);
    }

    #[test]
    fn a_refused_redo_keeps_the_step_redoable_and_says_no_redone() {
        let engine = Recorder::new(review());
        let (app, ctl) = page(engine.clone());
        app.global::<Shell>().set_job(1);
        ctl.mark_current(MarkValues {
            rejected: Some(true),
            ..Default::default()
        });
        app.global::<Shell>().invoke_hotkey("undo".into(), 0);
        settle(&app);
        assert_eq!(ctl.model.borrow().future.len(), 1);
        *engine.fail.lock().unwrap() = vec![1];
        app.global::<Shell>().invoke_hotkey("redo".into(), 0);
        settle(&app);
        {
            let model = ctl.model.borrow();
            assert_eq!(
                model.frame(1).unwrap().rejected,
                0,
                "the refused redo is put back"
            );
            assert_eq!(model.future.len(), 1, "the step is still there to redo");
            assert!(model.past.is_empty(), "nothing was redone");
        }
        let texts = toast_texts(&app);
        assert!(
            !texts.iter().any(|text| text.contains("Redone")),
            "no success word for a refused redo: {texts:?}"
        );
        engine.fail.lock().unwrap().clear();
        app.global::<Shell>().invoke_hotkey("redo".into(), 0);
        settle(&app);
        assert_eq!(ctl.model.borrow().frame(1).unwrap().rejected, 1);
    }

    #[test]
    fn a_partly_refused_batch_puts_back_only_the_refused_frames() {
        let engine = Recorder::new(review());
        let (app, ctl) = page(engine.clone());
        app.global::<Shell>().set_job(1);
        *engine.fail.lock().unwrap() = vec![2];
        let rejected = |id| {
            Change::plain(
                id,
                MarkValues {
                    rejected: Some(true),
                    ..Default::default()
                },
            )
        };
        ctl.mark_many(vec![rejected(1), rejected(2)], None);
        settle(&app);
        let model = ctl.model.borrow();
        assert_eq!(
            model.frame(1).unwrap().rejected,
            1,
            "the landed mark stands"
        );
        assert_eq!(
            model.frame(2).unwrap().rejected,
            0,
            "the refused mark is put back"
        );
        assert_eq!(model.past.len(), 1, "the landed part keeps its undo step");
    }

    #[test]
    fn a_filter_narrows_the_visible_frames_and_clears_the_pick_set() {
        let (app, ctl) = page(Recorder::new(review()));
        {
            let mut model = ctl.model.borrow_mut();
            model.picked = vec![1, 2];
            model.filters.view = View::Rejected;
        }
        ctl.publish();
        {
            let mut model = ctl.model.borrow_mut();
            model.new_scope();
            let shown = model.visible();
            assert!(shown.len() < 7);
            assert!(model.picked.is_empty());
        }
        let _ = app;
    }

    #[test]
    fn the_shells_verbs_star_the_frame_and_next_undecided_moves_the_cursor() {
        let (app, ctl) = page(Recorder::new(review()));
        app.global::<Shell>().invoke_hotkey("stars".into(), 4);
        assert_eq!(ctl.model.borrow().frame(1).unwrap().manual_stars, Some(4));
        app.global::<Shell>().invoke_hotkey("undo".into(), 0);
        assert_eq!(ctl.model.borrow().frame(1).unwrap().manual_stars, None);
        app.global::<Shell>().invoke_hotkey("redo".into(), 0);
        assert_eq!(ctl.model.borrow().frame(1).unwrap().manual_stars, Some(4));

        let before = ctl.current();
        app.global::<Shell>().invoke_hotkey("next-burst".into(), 1);
        assert_ne!(ctl.current(), before);
    }

    #[test]
    fn at_the_undo_limit_the_oldest_decision_gives_a_word_rather_than_going_quiet() {
        let (app, ctl) = page(Recorder::new(review()));
        {
            let mut model = ctl.model.borrow_mut();
            model.past = (0..500)
                .map(|id| UndoEntry {
                    id,
                    group: None,
                    changes: Vec::new(),
                })
                .collect();
        }
        ctl.mark_current(MarkValues {
            stars: Some(2),
            ..MarkValues::default()
        });
        assert_eq!(ctl.model.borrow().undo_limit_hit, 1);
        let toasts = app.global::<Shell>().get_toasts();
        let texts: Vec<String> = (0..toasts.row_count())
            .filter_map(|at| toasts.row_data(at))
            .map(|note| note.text.to_string())
            .collect();
        assert!(
            texts.iter().any(|text| text.contains("Undo limit reached")),
            "the limit is said once: {texts:?}"
        );
    }

    #[test]
    fn the_toolbars_search_reaches_the_one_filtered_model() {
        let (app, ctl) = page(Recorder::new(review()));
        app.global::<ReviewTopState>().invoke_filters_changed(
            "IMG_0004".into(),
            "bursts".into(),
            "frame".into(),
            2,
        );
        let model = ctl.model.borrow();
        assert_eq!(model.filters.search, "IMG_0004");
        assert_eq!(model.visible().len(), 1);
        assert_eq!(model.visible()[0].id, 4);
    }
    #[test]
    fn starting_on_library_still_populates_review_when_it_is_entered() {
        // The body is installed at adoption on every run, not only on a
        // `--page review` start: installed over a Library start, the strip
        // and the stacks are whole before any navigation.
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("library".into());
        app.global::<Shell>().set_review_view("grid".into());
        app.global::<Shell>().set_side_live(true);
        app.global::<Shell>().set_insp_live(true);
        let ctl = install_for_test(&app, Recorder::new(review()), 1);
        settle(&app);
        let body = app.global::<ReviewBodyState>();
        assert!(body.get_has_frame(), "the strip has its frame");
        assert_eq!(body.get_frame_name().as_str(), "IMG_0001.CR3");
        assert!(
            app.global::<crate::StacksState>().get_count() > 0,
            "the stack grid is populated"
        );
        // Landing on Review re-reads and republishes (the shell's
        // review-entered), restoring the strip after a lost selection.
        ctl.model.borrow_mut().selected = None;
        ctl.publish();
        assert!(!body.get_has_frame());
        // `set_page` updates AppState before it invokes review-entered; the
        // hidden-page gate therefore sees the page already on Review.
        app.global::<AppState>().set_page("review".into());
        app.global::<Shell>().invoke_review_entered();
        assert!(
            body.get_has_frame(),
            "entering Review republishes the strip"
        );
        assert_eq!(body.get_frame_name().as_str(), "IMG_0001.CR3");
    }

    #[test]
    fn a_double_click_on_a_frame_with_no_burst_opens_the_loupe_on_it() {
        use i_slint_backend_testing::ElementHandle;
        let mut payload = review();
        let mut loose = frame(8, 0, 0.6);
        loose.burst_key = None;
        payload.frames.push(loose);
        payload.detections.push(detection(108, 8, None));
        let (app, ctl) = page(Recorder::new(payload));
        let _loupe = crate::screens::loupe_ctl::install(&app, None, None, false);
        app.global::<ReviewTopState>().invoke_filters_changed(
            "".into(),
            "flat".into(),
            "frame".into(),
            2,
        );
        settle(&app);
        let mut cells: Vec<_> = ElementHandle::find_by_element_type_name(&app, "ThumbCell")
            .map(|cell| (cell.absolute_position(), cell.size()))
            .collect();
        assert_eq!(cells.len(), 8, "every frame is a cell of the flat grid");
        cells.sort_by(|a, b| (a.0.y, a.0.x).partial_cmp(&(b.0.y, b.0.x)).unwrap());
        let (at, size) = cells[7];
        let position = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 3.0);
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        for _ in 0..2 {
            app.window().dispatch_event(WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Left,
            });
            app.window().dispatch_event(WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            });
        }
        assert_eq!(app.global::<Shell>().get_review_view().as_str(), "loupe");
        assert_eq!(
            ctl.current(),
            Some(8),
            "the loupe opens on the frame that was double-clicked"
        );
    }

    #[test]
    fn a_flat_grid_arrow_moves_the_decide_strip_with_the_cursor() {
        let (app, ctl) = page(Recorder::new(review()));
        app.global::<ReviewTopState>().invoke_filters_changed(
            "".into(),
            "flat".into(),
            "frame".into(),
            2,
        );
        settle(&app);
        assert_eq!(ctl.current(), Some(1));
        app.global::<GridState>().invoke_arrow(1, 0, false);
        settle(&app);
        assert_eq!(ctl.current(), Some(2), "the flat row reached the body");
        assert_eq!(
            app.global::<ReviewBodyState>().get_frame_name().as_str(),
            "IMG_0002.CR3",
            "and the strip names that frame"
        );
    }

    #[test]
    fn p_and_x_on_the_stacked_view_mark_through_the_body() {
        let (app, ctl) = page(Recorder::new(review()));
        // Stacked by default: P keeps the stack's lead and advances to the
        // next burst, through the body's one undoable decision.
        app.global::<Shell>().invoke_hotkey("keep".into(), 0);
        assert_eq!(ctl.model.borrow().frame(1).unwrap().picked, 1);
        assert_eq!(ctl.current(), Some(4), "P advanced to the next burst");
        assert_eq!(ctl.model.borrow().past.len(), 1);
        // X on a fresh page rejects the lead and stays inside its burst.
        let (app, ctl) = page(Recorder::new(review()));
        app.global::<Shell>().invoke_hotkey("cull".into(), 0);
        assert_eq!(ctl.model.borrow().frame(1).unwrap().rejected, 1);
        assert_eq!(ctl.current(), Some(2), "X advanced within the burst");
    }

    /// Bursts whose stack leads are not their first frames: the first
    /// burst leads on 12 (its keeper), the second on 20.
    fn stacked_start_review() -> Review {
        let mut keeper = frame(12, 1, 0.9);
        keeper.burst_pick = Some(1);
        Review {
            frames: vec![
                frame(10, 1, 0.7),
                frame(11, 1, 0.8),
                keeper,
                frame(20, 2, 0.9),
                frame(21, 2, 0.8),
                frame(22, 2, 0.7),
                frame(30, 3, 0.9),
            ],
            detections: vec![],
            taste_head: false,
            newest_after_id: 0,
            dealer_checklist: None,
        }
    }

    fn grid_id(ctl: &ReviewCtl) -> Option<i64> {
        ctl.grid
            .borrow()
            .as_ref()
            .and_then(|grid| grid.selected_id())
    }

    fn stacks_id(ctl: &ReviewCtl) -> Option<i64> {
        ctl.stacks
            .borrow()
            .as_ref()
            .and_then(|stacks| stacks.selected_id())
            .filter(|id| *id >= 0)
    }

    #[test]
    fn a_step_then_p_marks_the_displayed_frame_from_a_stacked_start() {
        // R3 regression: at a stacked start the current frame is the
        // stack lead (12), not visible row 0 (10). Arrows used to step
        // the hidden flat grid from row 0 and P marked that stale row's
        // frame. Every surface must agree on the frame id throughout.
        let engine = Recorder::new(stacked_start_review());
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("review".into());
        app.global::<Shell>().set_review_view("grid".into());
        app.global::<Shell>().set_side_live(true);
        app.global::<Shell>().set_insp_live(true);
        let ctl = install_for_test(&app, engine.clone(), 1);
        settle(&app);

        assert_eq!(ctl.current(), Some(12), "the stacked start is the lead");
        assert_eq!(stacks_id(&ctl), Some(12));
        assert_eq!(
            app.global::<ReviewBodyState>().get_frame_name().as_str(),
            "IMG_0012.CR3"
        );

        // Enter, left (the root review keys, as main routes them): the burst
        // opens on its lead, and left is the frame before it.
        app.global::<Shell>().invoke_hotkey("enter".into(), 0);
        settle(&app);
        assert_eq!(ctl.current(), Some(12));
        app.global::<Shell>().invoke_hotkey("step-frame".into(), -1);
        settle(&app);
        assert_eq!(ctl.current(), Some(11), "the displayed frame is 11");
        assert_eq!(stacks_id(&ctl), Some(11));
        assert_eq!(
            app.global::<ReviewBodyState>().get_frame_name().as_str(),
            "IMG_0011.CR3"
        );

        // P marks the displayed frame — and only it — then advances.
        app.global::<Shell>().invoke_hotkey("keep".into(), 0);
        settle(&app);
        let picked: Vec<i64> = engine
            .marks()
            .iter()
            .filter(|(_, args)| args.get("picked") == Some(&json!(true)))
            .map(|(id, _)| *id)
            .collect();
        assert_eq!(picked, vec![11], "P kept IMG_0011, not a stale row");
        assert_eq!(ctl.current(), Some(20), "P advanced to the next burst");
        assert_eq!(stacks_id(&ctl), Some(20));

        // Switching to flat keeps the same frame on the wall that comes up,
        // though it was not fed while the bursts showed.
        app.global::<ReviewTopState>().invoke_filters_changed(
            "".into(),
            "flat".into(),
            "frame".into(),
            2,
        );
        settle(&app);
        assert_eq!(ctl.current(), Some(20));
        assert_eq!(grid_id(&ctl), Some(20));

        // Flat arrows continue from there, and stars/undo target the
        // frame they land on.
        app.global::<GridState>().invoke_arrow(1, 0, false);
        app.global::<GridState>().invoke_arrow(1, 0, false);
        settle(&app);
        assert_eq!(ctl.current(), Some(22));
        assert_eq!(grid_id(&ctl), Some(22));
        app.global::<Shell>().invoke_hotkey("stars".into(), 5);
        settle(&app);
        assert_eq!(ctl.model.borrow().frame(22).unwrap().manual_stars, Some(5));
        app.global::<Shell>().invoke_hotkey("undo".into(), 0);
        settle(&app);
        assert_eq!(ctl.model.borrow().frame(22).unwrap().manual_stars, None);
        assert_eq!(ctl.current(), Some(22));

        // And back to the bursts: on the cover of the one the frame is in.
        app.global::<ReviewTopState>().invoke_filters_changed(
            "".into(),
            "bursts".into(),
            "frame".into(),
            2,
        );
        settle(&app);
        assert_eq!(ctl.current(), Some(20));
        assert_eq!(stacks_id(&ctl), Some(20));
    }

    /// Review on its flat grid.
    fn flat_page(engine: Arc<Recorder>) -> (App, Rc<ReviewCtl>) {
        let (app, ctl) = page(engine);
        app.global::<ReviewTopState>().invoke_filters_changed(
            "".into(),
            "flat".into(),
            "frame".into(),
            2,
        );
        settle(&app);
        (app, ctl)
    }

    #[test]
    fn a_key_marks_every_picked_photo_and_a_second_press_takes_it_back() {
        let engine = Recorder::new(review());
        let (app, ctl) = flat_page(engine.clone());
        let press = |verb: &str, arg: i32| app.global::<Shell>().invoke_hotkey(verb.into(), arg);
        press("extend-frame", 1);
        press("extend-frame", 1);
        assert_eq!(ctl.model.borrow().picked, vec![1, 2, 3]);
        assert_eq!(app.global::<ReviewBodyState>().get_picked_count(), 3);
        let kept = |id: i64| ctl.model.borrow().frame(id).unwrap().picked != 0;
        press("keep", 0);
        assert!((1..=3).all(kept) && !kept(4), "all three, and no other");
        assert_eq!(ctl.model.borrow().past.len(), 1, "as one step");
        assert_eq!(
            ctl.model.borrow().picked,
            vec![1, 2, 3],
            "still picked for the next key"
        );
        press("keep", 0);
        assert!(!(1..=3).any(kept));
        press("stars", 4);
        assert!((1..=3).all(|id| ctl.model.borrow().frame(id).unwrap().manual_stars == Some(4)));
        // The loupe shows one photo: a key there is that photo's alone.
        app.global::<Shell>().set_review_view("loupe".into());
        press("cull", 0);
        let rejected: Vec<i64> = ctl
            .model
            .borrow()
            .review
            .frames
            .iter()
            .filter(|frame| frame.rejected != 0)
            .map(|frame| frame.id)
            .collect();
        assert_eq!(rejected, vec![3]);
    }

    #[test]
    fn a_filter_moves_the_cursor_to_the_nearest_photo_it_shows() {
        let (app, ctl) = flat_page(Recorder::new(review()));
        for id in [1, 6] {
            ctl.go_to(Some(id));
            app.global::<Shell>().invoke_hotkey("cull".into(), 0);
        }
        ctl.go_to(Some(4));
        app.global::<ReviewBodyState>()
            .invoke_filter_picked("show".into(), "rejected".into());
        assert_eq!(
            ctl.current(),
            Some(6),
            "the next one after it, not the first"
        );
        app.global::<ReviewBodyState>()
            .invoke_filter_picked("show".into(), "all".into());
        assert_eq!(
            ctl.current(),
            Some(6),
            "and it stays there when all are back"
        );
    }

    /// Counts the reads an adoption snapshot is meant to replace: `jobs`,
    /// `bootstrap` and `review`. The list holds two albums so the shell's
    /// pick is a real one, not the mock's empty answer.
    struct SharedReads {
        jobs: AtomicUsize,
        bootstrap: AtomicUsize,
        reviews: Mutex<Vec<i64>>,
    }

    impl SharedReads {
        fn new() -> Arc<SharedReads> {
            Arc::new(SharedReads {
                jobs: AtomicUsize::new(0),
                bootstrap: AtomicUsize::new(0),
                reviews: Mutex::new(Vec::new()),
            })
        }

        fn counts(&self) -> (usize, usize, Vec<i64>) {
            (
                self.jobs.load(Ordering::SeqCst),
                self.bootstrap.load(Ordering::SeqCst),
                self.reviews
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone(),
            )
        }
    }

    fn album_row(id: i64) -> Value {
        json!({ "id": id, "label": format!("Album {id}"), "status": "done" })
    }

    fn album_list() -> Value {
        json!([album_row(2), album_row(1)])
    }

    impl EngineApi for SharedReads {
        fn call(&self, action: &str, _args: Value) -> anyhow::Result<Value> {
            match action {
                "jobs" => {
                    self.jobs.fetch_add(1, Ordering::SeqCst);
                    Ok(album_list())
                }
                "bootstrap" => {
                    self.bootstrap.fetch_add(1, Ordering::SeqCst);
                    Ok(json!({ "settings": {}, "jobs": album_list(), "status": {} }))
                }
                _ => Ok(json!({})),
            }
        }
        fn thumb_path(&self, _image: i64) -> Option<PathBuf> {
            None
        }
        fn preview_path(&self, _image: i64) -> Option<PathBuf> {
            None
        }
        fn crop_path(&self, _detection: i64) -> Option<PathBuf> {
            None
        }
        fn cover_path(&self, _job: i64, _full: bool) -> Option<PathBuf> {
            None
        }
        fn review(&self, job: i64) -> anyhow::Result<Review> {
            self.reviews
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(job);
            Ok(review())
        }
        fn snapshots(&self) -> Snapshots {
            Snapshots::default()
        }
    }

    /// An adoption snapshot as `main` hands it over: the engine's bootstrap
    /// and the review prefetched for `album`.
    fn adopted(album: i64) -> Adoption {
        Adoption {
            bootstrap: json!({ "settings": {}, "jobs": album_list(), "status": {} }),
            album,
            review: review(),
            ..Default::default()
        }
    }

    /// A bare Review window whose shell names `job` (`-1` names none).
    fn review_page_with(job: i32) -> App {
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("review".into());
        app.global::<Shell>().set_review_view("grid".into());
        app.global::<Shell>().set_side_live(true);
        app.global::<Shell>().set_insp_live(true);
        app.global::<Shell>().set_job(job);
        app
    }

    #[test]
    fn first_import_opens_review_without_restarting_the_window() {
        let engine = SharedReads::new();
        let app = review_page_with(-1);
        app.global::<AppState>().set_page("library".into());
        let empty = Adoption {
            bootstrap: json!({ "settings": {}, "jobs": [] }),
            album: -1,
            review: Review::default(),
            ..Default::default()
        };
        install(&app, Some(engine.clone()), None, Some(&empty));
        assert!(engine.counts().2.is_empty());
        app.global::<Shell>().set_job(1);
        app.global::<AppState>().set_page("review".into());
        app.global::<Shell>().invoke_review_entered();
        assert_eq!(engine.counts().2, vec![1]);
        assert_eq!(
            app.global::<ReviewBodyState>().get_frame_name(),
            "IMG_0001.CR3"
        );
    }

    #[test]
    fn an_adoption_snapshot_serves_the_body_without_reading_again() {
        let engine = SharedReads::new();
        let app = review_page_with(2);
        install(&app, Some(engine.clone()), None, Some(&adopted(2)));
        settle(&app);
        assert_eq!(
            engine.counts(),
            (0, 0, Vec::new()),
            "the shared jobs, settings and payload cost no engine read"
        );
        assert_eq!(
            app.global::<ReviewBodyState>().get_frame_name().as_str(),
            "IMG_0001.CR3",
            "the body drew the snapshot's album"
        );
    }

    #[test]
    fn a_snapshot_for_another_album_is_not_drawn() {
        let engine = SharedReads::new();
        let app = review_page_with(1);
        install(&app, Some(engine.clone()), None, Some(&adopted(2)));
        settle(&app);
        assert_eq!(
            engine.counts(),
            (0, 0, vec![1]),
            "the shell's differing album is read once, not jobs[0]'s payload"
        );
        assert_eq!(
            app.global::<ReviewBodyState>().get_frame_name().as_str(),
            "IMG_0001.CR3"
        );
    }

    #[test]
    fn without_a_snapshot_the_body_still_reads_its_own_three() {
        let engine = SharedReads::new();
        let app = review_page_with(-1);
        install(&app, Some(engine.clone()), None, None);
        settle(&app);
        assert_eq!(
            engine.counts(),
            (1, 1, vec![2]),
            "jobs, bootstrap and the first album, once each"
        );
    }
}
