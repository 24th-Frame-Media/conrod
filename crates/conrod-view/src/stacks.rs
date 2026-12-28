//! Stacks, the one keeper concept, keyboard navigation targets and the virtual
//! stack grid's layout math.
//!
//! Port of `frontend/src/lib/stacks.mjs`. Everything works on plain frames and a
//! facts map (`{cull, pick}` per frame id), so the Slint tree can build the same
//! grid, the same keeper set and the same arrow-key targets the React tree did.

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use crate::decisions::DecisionFact;
use crate::review::{cmp_natural, filename, frame_stars};
use crate::types::Frame;

/// What the facts say about one frame: the engine's pick and an auto-cull.
///
/// `DecisionFact` (`decisions.rs`) and `ReviewFrameFacts` (`review.rs`) both
/// answer it, so a stack can be built from either map.
pub trait FrameFact {
    fn pick(&self) -> bool;
    fn cull(&self) -> Option<&str>;
}

impl FrameFact for DecisionFact {
    fn pick(&self) -> bool {
        self.pick
    }

    fn cull(&self) -> Option<&str> {
        self.cull.as_deref()
    }
}

/// The one "rejected" predicate: a hand reject, or an engine cull that no hand
/// pick and no hand rating overrides. The card pill, the inspector, the Show
/// counts and the Show filters all ask this.
pub fn is_rejected<F: FrameFact + ?Sized>(frame: &Frame, fact: Option<&F>) -> bool {
    frame.rejected != 0
        || (frame.picked == 0
            && frame.manual_stars.is_none()
            && fact.and_then(|fact| fact.cull()).is_some())
}

/// A fact's cull beats nothing by hand; the manual flags win first.
pub fn decision_of<F: FrameFact + ?Sized>(frame: &Frame, fact: Option<&F>) -> &'static str {
    if is_rejected(frame, fact) {
        "rejected"
    } else if frame.picked != 0 {
        "picked"
    } else {
        "undecided"
    }
}

/// A burst's keeper frames: the ones picked by hand if any, else the engine's
/// burst pick (never a rejected frame).
pub fn keepers_of<'a, B: Borrow<Frame>, F: FrameFact>(
    group: &'a [B],
    facts: &HashMap<i64, F>,
) -> Vec<&'a Frame> {
    let picked: Vec<&Frame> = group
        .iter()
        .map(Borrow::borrow)
        .filter(|frame: &&Frame| decision_of(frame, facts.get(&frame.id)) == "picked")
        .collect();
    if !picked.is_empty() {
        return picked;
    }
    group
        .iter()
        .map(Borrow::borrow)
        .filter(|frame: &&Frame| {
            facts.get(&frame.id).is_some_and(|fact| fact.pick())
                && decision_of(frame, facts.get(&frame.id)) != "rejected"
        })
        .collect()
}

/// One burst the grid shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Stack {
    pub key: String,
    pub frames: Vec<Frame>,
    pub keepers: Vec<Frame>,
    pub lead: Frame,
    /// The album-wide size, so a filter that leaves one frame visible keeps the stack.
    pub total: usize,
}

/// What a frame is stacked with, in the shape that costs nothing to compare: its
/// group, or itself when it has none. [`group_key_of`] is the same in words.
pub(crate) fn unit_of(frame: &Frame, dupes: bool) -> (bool, i64) {
    let key = if dupes {
        frame.dupe_key
    } else {
        frame.burst_key
    };
    (key.is_some(), key.unwrap_or(frame.id))
}

/// `frame-<id>` or `burst-<key>` (a frame with no group is its own stack).
pub fn group_key_of(frame: &Frame, dupes: bool) -> String {
    let key = if dupes {
        frame.dupe_key
    } else {
        frame.burst_key
    };
    match key {
        None => format!("frame-{}", frame.id),
        Some(key) => format!("{}-{key}", if dupes { "dupe" } else { "burst" }),
    }
}

/// Frames grouped by `key_of`, in the order the frames arrive.
pub(crate) fn group_by<K: Clone + Eq + Hash>(
    frames: &[Frame],
    key_of: impl Fn(&Frame) -> K,
) -> Vec<(K, Vec<&Frame>)> {
    let mut groups: Vec<(K, Vec<&Frame>)> = Vec::new();
    let mut at: HashMap<K, usize> = HashMap::new();
    for frame in frames {
        let key = key_of(frame);
        match at.get(&key) {
            Some(&index) => groups[index].1.push(frame),
            None => {
                at.insert(key.clone(), groups.len());
                groups.push((key, vec![frame]));
            }
        }
    }
    groups
}

/// The star rating a burst must reach for the engine to keep a frame of it.
/// Mirrors `conrod_vision::sharpness::KEEPER_MIN_RATING` (three stars).
const KEEPER_STARS: i64 = 3;

/// A burst with nothing worth keeping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoftBurst {
    pub size: usize,
    pub best: i64,
}

/// The size of the burst each suggested keeper heads: the engine's unaccepted
/// pick, and how many frames it beat.
pub fn suggestion_sizes<F: FrameFact>(
    frames: &[Frame],
    facts: &HashMap<i64, F>,
) -> HashMap<i64, usize> {
    let mut out = HashMap::new();
    for (_, group) in group_by(frames, |frame| unit_of(frame, false)) {
        if group.len() < 2 {
            continue;
        }
        for pick in keepers_of(&group, facts)
            .iter()
            .filter(|frame| frame.picked == 0)
        {
            out.insert(pick.id, group.len());
        }
    }
    out
}

/// A stack holding one frame over the whole album (a burst of one, or a frame
/// with no burst at all).
pub fn is_singleton(stack: &Stack) -> bool {
    stack.total <= 1
}

/// Ids of the frames that sit alone in their burst.
pub fn singleton_ids(frames: &[Frame]) -> HashSet<i64> {
    let mut ids = HashSet::new();
    for (_, group) in group_by(frames, |frame| unit_of(frame, false)) {
        if group.len() <= 1 {
            ids.insert(group[0].id);
        }
    }
    ids
}

/// Bursts where nothing reaches `min_stars` and the engine picked none.
/// `min_stars <= 0` disables the star floor and returns an empty map.
pub fn soft_bursts_with_min_stars<F: FrameFact>(
    frames: &[Frame],
    facts: &HashMap<i64, F>,
    min_stars: i64,
) -> HashMap<i64, SoftBurst> {
    let mut out = HashMap::new();
    if min_stars <= 0 {
        return out;
    }
    let floor = min_stars.clamp(1, 5);
    for (_, group) in group_by(frames, |frame| unit_of(frame, false)) {
        let key = group[0].burst_key;
        if key.is_none() || group.len() < 2 {
            continue;
        }
        if !keepers_of(&group, facts).is_empty() {
            continue;
        }
        let live: Vec<&Frame> = group
            .iter()
            .copied()
            .filter(|frame| decision_of(frame, facts.get(&frame.id)) != "rejected")
            .collect();
        // A photo the scan has not reached has no stars yet, which is not the
        // same as none worth keeping.
        if live.is_empty() || live.iter().any(|frame| frame.status == "pending") {
            continue;
        }
        let best = live
            .iter()
            .fold(0, |best, frame| best.max(frame_stars(frame)));
        if best >= floor {
            continue;
        }
        out.insert(
            key.unwrap(),
            SoftBurst {
                size: group.len(),
                best,
            },
        );
    }
    out
}

/// Bursts where nothing is worth keeping: every frame is below three stars and
/// the engine picked none.
pub fn soft_bursts<F: FrameFact>(
    frames: &[Frame],
    facts: &HashMap<i64, F>,
) -> HashMap<i64, SoftBurst> {
    soft_bursts_with_min_stars(frames, facts, KEEPER_STARS)
}

/// Ids of every keeper in the album, burst by burst. Compute it on all frames,
/// never on a filtered list.
pub fn keeper_ids<F: FrameFact>(frames: &[Frame], facts: &HashMap<i64, F>) -> HashSet<i64> {
    let mut ids = HashSet::new();
    for (_, group) in group_by(frames, |frame| unit_of(frame, false)) {
        ids.extend(keepers_of(&group, facts).iter().map(|frame| frame.id));
    }
    ids
}

/// The picks of the newest session: one (or, when the photographer picked
/// several by hand, those) frame(s) from each burst the newest import
/// touched, where "newest" is every frame with an id above `after_id` (0,
/// an album saved before the boundary existed, is the whole album).
///
/// A burst's own keeper leads when it is itself new. When the keeper is an
/// older frame (a burst that straddles the boundary), or the burst has no
/// keeper at all, the sharpest-ranked new frame of the burst stands in: the
/// same rank `burst_top_ranks` gives the Top 3 view, limited to the new
/// frames. A burst whose new frames are all rejected has no pick.
pub fn newest_pick_ids<F: FrameFact>(
    frames: &[Frame],
    facts: &HashMap<i64, F>,
    after_id: i64,
) -> HashSet<i64> {
    let after_id = after_id.max(0);
    let album_keepers = keeper_ids(frames, facts);
    let mut ids = HashSet::new();
    for (_, group) in group_by(frames, |frame| unit_of(frame, false)) {
        let fresh: Vec<&Frame> = group
            .iter()
            .copied()
            .filter(|frame| frame.id > after_id)
            .collect();
        if fresh.is_empty() {
            continue;
        }
        let fresh_ids: HashSet<i64> = fresh.iter().map(|frame| frame.id).collect();
        let in_new: Vec<i64> = keepers_of(&group, facts)
            .iter()
            .map(|frame| frame.id)
            .filter(|id| fresh_ids.contains(id))
            .collect();
        if !in_new.is_empty() {
            ids.extend(in_new);
            continue;
        }
        let ranked = crate::review::burst_top_ranks(
            &fresh,
            |frame| album_keepers.contains(&frame.id),
            |frame| frame.rejected == 0 && is_rejected(frame, facts.get(&frame.id)),
            1,
        );
        ids.extend(ranked.into_iter().map(|(id, _)| id));
    }
    ids
}

fn lead_score(frame: &Frame) -> f64 {
    frame.manual_stars.unwrap_or(0) as f64 * 10.0
        + if frame.rating.is_some_and(f64::is_finite) {
            frame.rating.unwrap_or(0.0)
        } else {
            0.0
        } * 5.0
}

/// The frame a collapsed stack shows: a keeper if there is one, else the best
/// frame that is not rejected.
fn lead_of<F: FrameFact>(frames: &[Frame], keepers: &[Frame], facts: &HashMap<i64, F>) -> Frame {
    if let Some(first) = keepers.first() {
        return first.clone();
    }
    let live: Vec<&Frame> = frames
        .iter()
        .filter(|frame| decision_of(frame, facts.get(&frame.id)) != "rejected")
        .collect();
    let pool: Vec<&Frame> = if live.is_empty() {
        frames.iter().collect()
    } else {
        live
    };
    let mut best = pool[0];
    for frame in &pool[1..] {
        if lead_score(frame) > lead_score(best) {
            best = frame;
        }
    }
    best.clone()
}

fn natural(frame_a: &Frame, frame_b: &Frame) -> Ordering {
    cmp_natural(filename(&frame_a.path), filename(&frame_b.path))
        .then_with(|| frame_a.id.cmp(&frame_b.id))
}

/// One stack from its visible frames. `keepers` is the album-wide keeper id set;
/// `total` counts the frames the filter hides too.
pub fn make_stack<F: FrameFact>(
    key: String,
    mut ordered: Vec<Frame>,
    facts: &HashMap<i64, F>,
    keepers: &HashSet<i64>,
    total: Option<usize>,
) -> Stack {
    ordered.sort_by(natural);
    let keep: Vec<Frame> = ordered
        .iter()
        .filter(|frame| keepers.contains(&frame.id))
        .cloned()
        .collect();
    let lead = lead_of(&ordered, &keep, facts);
    Stack {
        key,
        total: total.unwrap_or(ordered.len()),
        frames: ordered,
        keepers: keep,
        lead,
    }
}

/// Burst stacks (or, with `dupes`, re-shoot stacks of 2+ frames) from the
/// filtered frame list, in its order. `all` is every frame of the album: it
/// gives each stack its unfiltered size and decides which dupe sets are real.
pub fn build_stacks<F: FrameFact>(
    frames: &[Frame],
    facts: &HashMap<i64, F>,
    keepers: &HashSet<i64>,
    all: &[Frame],
    dupes: bool,
) -> Vec<Stack> {
    // A stack's key is its lowest frame id over the whole album, so a filter
    // cannot rename it.
    let mut sizes: HashMap<(bool, i64), usize> = HashMap::new();
    let mut lowest: HashMap<(bool, i64), i64> = HashMap::new();
    for frame in all {
        let key = unit_of(frame, dupes);
        *sizes.entry(key).or_insert(0) += 1;
        let low = lowest.entry(key).or_insert(frame.id);
        *low = (*low).min(frame.id);
    }
    let mut stacks = Vec::new();
    for (key, list) in group_by(frames, |frame| unit_of(frame, dupes)) {
        let list: Vec<Frame> = list.into_iter().cloned().collect();
        let size = sizes.get(&key).copied().unwrap_or(list.len());
        if dupes && size < 2 {
            continue;
        }
        let id = lowest
            .get(&key)
            .copied()
            .unwrap_or_else(|| list.iter().map(|frame| frame.id).min().unwrap_or(0));
        let name = format!("{}{id}", if dupes { "d" } else { "b" });
        stacks.push(make_stack(name, list, facts, keepers, Some(size)));
    }
    stacks
}

/// Whether the album has a photo that was taken twice, for a wall of duplicates
/// to show.
pub fn has_dupes(frames: &[Frame]) -> bool {
    let mut seen = HashSet::new();
    frames
        .iter()
        .filter_map(|frame| frame.dupe_key)
        .any(|key| !seen.insert(key))
}

fn clamp(n: i64, lo: i64, hi: i64) -> i64 {
    n.max(lo).min(hi)
}

fn locate(stacks: &[Stack], id: i64) -> Option<(usize, usize)> {
    for (s, stack) in stacks.iter().enumerate() {
        if let Some(i) = stack.frames.iter().position(|frame| frame.id == id) {
            return Some((s, i));
        }
    }
    None
}

/// Left/right: along the burst, stopping at its ends.
pub fn step_in_stack(stacks: &[Stack], id: i64, delta: i64) -> Option<i64> {
    let (s, i) = locate(stacks, id)?;
    let frames = &stacks[s].frames;
    let at = clamp((i as i64).saturating_add(delta), 0, frames.len() as i64 - 1);
    Some(frames[at as usize].id)
}

/// Up/down and Tab: to the previous/next burst, landing on its lead. At the
/// first/last burst the selection stays.
pub fn step_stack(stacks: &[Stack], id: Option<i64>, delta: i64) -> Option<i64> {
    if stacks.is_empty() {
        return None;
    }
    let id = match id {
        Some(id) => id,
        None => {
            return Some(if delta < 0 {
                stacks[stacks.len() - 1].lead.id
            } else {
                stacks[0].lead.id
            });
        }
    };
    let Some((s, _)) = locate(stacks, id) else {
        return Some(if delta < 0 {
            stacks[stacks.len() - 1].lead.id
        } else {
            stacks[0].lead.id
        });
    };
    let target = clamp(s as i64 + delta, 0, stacks.len() as i64 - 1) as usize;
    Some(if target == s {
        id
    } else {
        stacks[target].lead.id
    })
}

/// Flat view, left/right.
pub fn step_flat(frames: &[Frame], id: Option<i64>, delta: i64) -> Option<i64> {
    if frames.is_empty() {
        return None;
    }
    let i = id.and_then(|id| frames.iter().position(|frame| frame.id == id));
    let Some(i) = i else {
        return Some(frames[if delta < 0 { frames.len() - 1 } else { 0 }].id);
    };
    let at = clamp(i as i64 + delta, 0, frames.len() as i64 - 1) as usize;
    Some(frames[at].id)
}

/// Flat view, up/down: one row of `cols` cards. A short last row is reached by
/// going down from the row above it.
pub fn step_row(frames: &[Frame], id: Option<i64>, delta: i64, cols: i64) -> Option<i64> {
    if frames.is_empty() {
        return None;
    }
    let i = id.and_then(|id| frames.iter().position(|frame| frame.id == id));
    let Some(i) = i else {
        return Some(frames[if delta < 0 { frames.len() - 1 } else { 0 }].id);
    };
    let width = cols.max(1) as usize;
    let row = i / width;
    let last_row = (frames.len() - 1) / width;
    let target = (i as i64).saturating_add(delta.saturating_mul(width as i64));
    if delta > 0 {
        let at = if target < frames.len() as i64 {
            target as usize
        } else if row < last_row {
            frames.len() - 1
        } else {
            i
        };
        Some(frames[at].id)
    } else {
        let at = if target >= 0 { target as usize } else { i };
        Some(frames[at].id)
    }
}

/// The order the keeper-first review walks a stack: its lead, then the rest as shot.
pub fn review_order(stack: &Stack) -> Vec<Frame> {
    let mut out = vec![stack.lead.clone()];
    out.extend(
        stack
            .frames
            .iter()
            .filter(|frame| frame.id != stack.lead.id)
            .cloned(),
    );
    out
}

/// N and auto-advance: the next frame (after `id`, in `seq`) that `undecided`
/// accepts.
pub fn next_undecided(
    seq: &[Frame],
    id: i64,
    undecided: impl Fn(&Frame) -> bool,
    dir: i64,
    wrap: bool,
) -> Option<i64> {
    let n = seq.len() as i64;
    let dir = if dir < 0 { -1 } else { 1 };
    let start = match seq.iter().position(|frame| frame.id == id) {
        Some(at) => at as i64,
        None => {
            if dir > 0 {
                return seq
                    .iter()
                    .find(|frame| undecided(frame))
                    .map(|frame| frame.id);
            }
            return seq
                .iter()
                .rev()
                .find(|frame| undecided(frame))
                .map(|frame| frame.id);
        }
    };
    let mut k = 1;
    while k < n {
        let j = start + dir * k;
        if !wrap && (j < 0 || j >= n) {
            return None;
        }
        let at = ((j % n) + n) % n;
        let frame = &seq[at as usize];
        if undecided(frame) {
            return Some(frame.id);
        }
        k += 1;
    }
    None
}

/// When a filter hides the selection: the nearest frame (forward first) of the
/// previous list that is still visible.
pub fn nearest_visible(prev_ids: &[i64], visible: &HashSet<i64>, id: i64) -> Option<i64> {
    let i = prev_ids.iter().position(|prev| *prev == id)?;
    for prev in &prev_ids[i + 1..] {
        if visible.contains(prev) {
            return Some(*prev);
        }
    }
    for prev in prev_ids[..i].iter().rev() {
        if visible.contains(prev) {
            return Some(*prev);
        }
    }
    None
}

/// The virtual stack grid's parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StackLayoutParams {
    pub count: usize,
    pub cols: usize,
    pub row_h: f64,
    pub gap: f64,
    pub pad: f64,
    /// The expanded stack's position, or -1.
    pub expanded_index: i64,
    pub expanded_h: f64,
}

impl Default for StackLayoutParams {
    fn default() -> Self {
        StackLayoutParams {
            count: 0,
            cols: 1,
            row_h: 0.0,
            gap: 0.0,
            pad: 0.0,
            expanded_index: -1,
            expanded_h: 0.0,
        }
    }
}

/// The grid's geometry: rows of `cols` cards, with the expanded stack's strip
/// inserted below its row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StackLayout {
    pub cols: usize,
    pub rows: usize,
    pub row_h: f64,
    pub gap: f64,
    pub pad: f64,
    pub expanded_row: i64,
    pub expanded_top: f64,
    pub expanded_h: f64,
}

impl StackLayout {
    /// The top of row `r`, in the scroller's pixels.
    pub fn row_top(&self, r: usize) -> f64 {
        self.pad
            + r as f64 * (self.row_h + self.gap)
            + if self.expanded_row >= 0 && r as i64 > self.expanded_row {
                self.expanded_h + self.gap
            } else {
                0.0
            }
    }

    /// The whole grid's height.
    pub fn height(&self) -> f64 {
        if self.rows == 0 {
            0.0
        } else {
            // The next row starts after any open drawer, including one
            // attached to the very last row. Replace its gap with end padding.
            self.row_top(self.rows) - self.gap + self.pad
        }
    }
}

/// The grid for `params`.
pub fn stack_layout(params: StackLayoutParams) -> StackLayout {
    let width = params.cols.max(1);
    let rows = params.count.div_ceil(width);
    let expanded_row =
        if params.expanded_index >= 0 && (params.expanded_index as usize) < params.count {
            params.expanded_index / width as i64
        } else {
            -1
        };
    let mut layout = StackLayout {
        cols: width,
        rows,
        row_h: params.row_h,
        gap: params.gap,
        pad: params.pad,
        expanded_row,
        expanded_top: -1.0,
        expanded_h: params.expanded_h,
    };
    if expanded_row >= 0 {
        layout.expanded_top = layout.row_top(expanded_row as usize) + layout.row_h + layout.gap;
    }
    layout
}

/// Rows `[first, last)` that touch the viewport, plus `overscan` rows each side.
pub fn visible_rows(
    layout: &StackLayout,
    scroll_top: f64,
    view_h: f64,
    overscan: usize,
) -> (usize, usize) {
    let mut lo = 0usize;
    let mut hi = layout.rows;
    while lo < hi {
        let mid = (lo + hi) / 2;
        if layout.row_top(mid) + layout.row_h < scroll_top {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    let mut last = lo;
    while last < layout.rows && layout.row_top(last) < scroll_top + view_h {
        last += 1;
    }
    (
        lo.saturating_sub(overscan),
        (last + overscan).min(layout.rows),
    )
}

/// New scrollTop that brings stack `index` (and its strip, if open) into view,
/// or `None` when it already is. `chrome` is the height of the toolbar above the
/// scroller: the row must land below it, never under it.
pub fn scroll_top_for(
    layout: &StackLayout,
    index: usize,
    scroll_top: f64,
    view_h: f64,
    pad: f64,
    chrome: f64,
) -> Option<f64> {
    let row = index / layout.cols;
    let top = layout.row_top(row);
    let bottom = if layout.expanded_row == row as i64 {
        layout.expanded_top + layout.expanded_h
    } else {
        top + layout.row_h
    };
    let usable = (view_h - chrome).max(1.0);
    if layout.expanded_row == row as i64 && bottom - top + pad > usable {
        // If the cover and strip cannot both fit, the strip is the working
        // surface. Sacrifice padding before obscuring any part of it. A
        // drawer taller than the viewport starts directly below the toolbar.
        let latest = (layout.expanded_top - chrome).max(0.0);
        let earliest = (bottom - view_h).max(0.0).min(latest);
        return if scroll_top < earliest {
            Some((earliest + pad).min(latest))
        } else if scroll_top > latest {
            Some((latest - pad).max(earliest))
        } else {
            None
        };
    }
    if top < scroll_top + chrome {
        return Some((top - chrome - pad).max(0.0));
    }
    if bottom > scroll_top + view_h {
        return Some(if bottom - top + pad > usable {
            (top - chrome - pad).max(0.0)
        } else {
            bottom - view_h + pad
        });
    }
    None
}

/// [`scroll_top_for`] for a key press: the row lands with `peek` pixels of the
/// rows before and after it in view, so a step never stops blind against the
/// window's edge. A window with no room to spare gives up the peek first. The
/// first and last rows go right to the end of the wall.
pub fn scroll_top_for_step(
    layout: &StackLayout,
    index: usize,
    scroll_top: f64,
    view_h: f64,
    peek: f64,
) -> Option<f64> {
    let row = index / layout.cols;
    let top = layout.row_top(row);
    let bottom = if layout.expanded_row == row as i64 {
        layout.expanded_top + layout.expanded_h
    } else {
        top + layout.row_h
    };
    let spare = view_h - (bottom - top) - 2.0 * layout.pad;
    if spare <= 0.0 {
        return scroll_top_for(layout, index, scroll_top, view_h, layout.pad, 0.0);
    }
    let margin = layout.pad + peek.clamp(0.0, spare / 2.0);
    let next = if top - margin < scroll_top {
        (top - margin).max(0.0)
    } else if bottom + margin > scroll_top + view_h {
        (bottom + margin - view_h).min((layout.height() - view_h).max(0.0))
    } else {
        return None;
    };
    (next != scroll_top).then_some(next)
}

/// The whole rows that fit `view_h`, at least one: what Page Up and Page Down
/// move by.
pub fn page_rows(layout: &StackLayout, view_h: f64) -> usize {
    let pitch = layout.row_h + layout.gap;
    if pitch <= 0.0 {
        return 1;
    }
    ((view_h - 2.0 * layout.pad + layout.gap) / pitch)
        .floor()
        .max(1.0) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(id: i64, burst: Option<i64>) -> Frame {
        Frame {
            id,
            path: format!("D:\\IMG_{:04}.CR3", id),
            burst_key: burst,
            rating: Some(0.5),
            ..Frame::default()
        }
    }

    fn facts_of(spec: &[(i64, bool, Option<&str>)]) -> HashMap<i64, DecisionFact> {
        spec.iter()
            .map(|(id, pick, cull)| {
                (
                    *id,
                    DecisionFact {
                        pick: *pick,
                        cull: cull.map(str::to_string),
                    },
                )
            })
            .collect()
    }

    fn ids<B: Borrow<Frame>>(frames: &[B]) -> Vec<i64> {
        frames.iter().map(|frame| frame.borrow().id).collect()
    }

    fn base_frames() -> Vec<Frame> {
        vec![
            f(1, Some(1)),
            f(2, Some(1)),
            f(3, Some(1)),
            f(4, Some(1)),
            f(5, Some(2)),
            f(6, Some(2)),
            f(7, None),
        ]
    }

    fn base_facts() -> HashMap<i64, DecisionFact> {
        facts_of(&[(2, true, None), (5, true, None)])
    }

    fn no_facts() -> HashMap<i64, DecisionFact> {
        HashMap::new()
    }

    #[test]
    fn keeper_is_the_manual_pick_if_any_else_the_engine_pick_never_a_rejected_frame() {
        let frames = base_frames();
        let facts = base_facts();
        let burst = &frames[..4];
        assert_eq!(ids(&keepers_of(burst, &facts)), vec![2]);

        let picked: Vec<Frame> = burst
            .iter()
            .map(|frame| {
                if frame.id == 3 {
                    Frame {
                        picked: 1,
                        ..frame.clone()
                    }
                } else {
                    frame.clone()
                }
            })
            .collect();
        assert_eq!(ids(&keepers_of(&picked, &facts)), vec![3]);

        let rejected_pick: Vec<Frame> = burst
            .iter()
            .map(|frame| {
                if frame.id == 2 {
                    Frame {
                        rejected: 1,
                        ..frame.clone()
                    }
                } else {
                    frame.clone()
                }
            })
            .collect();
        assert_eq!(ids(&keepers_of(&rejected_pick, &facts)), Vec::<i64>::new());

        let two: Vec<Frame> = burst
            .iter()
            .map(|frame| {
                if frame.id == 1 || frame.id == 4 {
                    Frame {
                        picked: 1,
                        ..frame.clone()
                    }
                } else {
                    frame.clone()
                }
            })
            .collect();
        assert_eq!(ids(&keepers_of(&two, &facts)), vec![1, 4]);
    }

    #[test]
    fn decisions_manual_reject_beats_pick_pick_beats_auto_cull_otherwise_undecided() {
        let rejected = Frame {
            rejected: 1,
            picked: 1,
            ..f(1, Some(1))
        };
        assert_eq!(decision_of(&rejected, None::<&DecisionFact>), "rejected");
        assert_eq!(
            decision_of(
                &Frame {
                    picked: 1,
                    ..f(1, Some(1))
                },
                Some(&DecisionFact {
                    pick: true,
                    cull: Some("soft".into())
                })
            ),
            "picked"
        );
        assert_eq!(
            decision_of(
                &f(1, Some(1)),
                Some(&DecisionFact {
                    pick: false,
                    cull: Some("soft".into())
                })
            ),
            "rejected"
        );
        assert_eq!(
            decision_of(
                &f(1, Some(1)),
                Some(&DecisionFact {
                    pick: true,
                    cull: None
                })
            ),
            "undecided"
        );
    }

    #[test]
    fn keeper_ids_works_burst_by_burst_over_the_whole_album_so_a_filter_cannot_change_it() {
        let frames = base_frames();
        let facts = base_facts();
        let mut got: Vec<i64> = keeper_ids(&frames, &facts).into_iter().collect();
        got.sort();
        assert_eq!(got, vec![2, 5]);

        let marked: Vec<Frame> = frames
            .iter()
            .map(|frame| {
                if frame.id == 4 {
                    Frame {
                        picked: 1,
                        ..frame.clone()
                    }
                } else {
                    frame.clone()
                }
            })
            .collect();
        let mut got: Vec<i64> = keeper_ids(&marked, &facts).into_iter().collect();
        got.sort();
        assert_eq!(got, vec![4, 5]);
    }

    #[test]
    fn newest_picks_are_the_keeper_when_it_is_new_and_the_best_new_frame_when_it_is_not() {
        let mut frames = base_frames();
        // Burst 1's later frames differ in sharpness, so the fallback has a
        // clear winner: id 4 (0.9) over id 3 (0.6).
        frames[2].rating = Some(0.6);
        frames[3].rating = Some(0.9);
        let facts = base_facts();
        let sorted = |ids: HashSet<i64>| {
            let mut got: Vec<i64> = ids.into_iter().collect();
            got.sort_unstable();
            got
        };
        // Boundary 0 (a first import, or an album saved before boundaries):
        // every burst's keeper, and a lone frame is its own pick.
        assert_eq!(sorted(newest_pick_ids(&frames, &facts, 0)), vec![2, 5, 7]);
        // Only burst 2 and the lone frame arrived after id 4.
        assert_eq!(sorted(newest_pick_ids(&frames, &facts, 4)), vec![5, 7]);
        // Burst 1 straddles id 2: its keeper (2) is not new, so the sharpest
        // new frame of the burst (4) stands in for it.
        assert_eq!(sorted(newest_pick_ids(&frames, &facts, 2)), vec![4, 5, 7]);
        // And when the keeper itself is new it leads, even over a
        // sharper newer frame of its burst.
        assert_eq!(sorted(newest_pick_ids(&frames, &facts, 1)), vec![2, 5, 7]);
        // Nothing is newer than the last frame.
        assert!(newest_pick_ids(&frames, &facts, 99).is_empty());
    }

    #[test]
    fn newest_picks_keep_every_hand_pick_that_is_new_and_skip_a_rejected_burst() {
        let mut frames = base_frames();
        frames[0].picked = 1;
        frames[3].picked = 1;
        let facts = base_facts();
        let mut got: Vec<i64> = newest_pick_ids(&frames, &facts, 0).into_iter().collect();
        got.sort_unstable();
        assert_eq!(got, vec![1, 4, 5, 7], "both hand picks of burst 1 stand");

        let rejected = vec![Frame {
            rejected: 1,
            ..f(8, Some(9))
        }];
        assert!(
            newest_pick_ids(&rejected, &no_facts(), 0).is_empty(),
            "a burst of only rejected new frames has no pick to show"
        );
    }

    #[test]
    fn a_burst_with_nothing_above_two_stars_has_no_keeper_and_a_fair_frame_or_hand_star_settles_it()
    {
        let soft = [f(1, Some(9)), f(2, Some(9))]
            .into_iter()
            .map(|frame| Frame {
                rating: Some(if frame.id == 1 { 0.66 } else { 0.67 }),
                ..frame
            })
            .collect::<Vec<_>>();
        assert_eq!(
            soft_bursts(&soft, &no_facts()).get(&9),
            Some(&SoftBurst { size: 2, best: 2 })
        );

        let fair = vec![
            Frame {
                rating: Some(0.66),
                ..f(1, Some(9))
            },
            Frame {
                rating: Some(0.75),
                ..f(2, Some(9))
            },
        ];
        assert_eq!(soft_bursts(&fair, &no_facts()).len(), 0);
        assert_eq!(soft_bursts(&soft, &facts_of(&[(1, true, None)])).len(), 0);

        let hand = vec![
            Frame {
                rating: Some(0.4),
                manual_stars: Some(3),
                ..f(1, Some(9))
            },
            Frame {
                rating: Some(0.4),
                ..f(2, Some(9))
            },
        ];
        assert_eq!(soft_bursts(&hand, &no_facts()).len(), 0);
        assert_eq!(
            soft_bursts(
                &[Frame {
                    rating: Some(0.4),
                    ..f(1, None)
                }],
                &no_facts()
            )
            .len(),
            0
        );
        // A scan that was stopped half way has not judged this burst yet.
        let unread = [
            soft[0].clone(),
            Frame {
                rating: None,
                status: "pending".into(),
                ..f(2, Some(9))
            },
        ];
        assert_eq!(soft_bursts(&unread, &no_facts()).len(), 0);
        // Custom star floor: 0 disables the floor, 4 marks a 3-star burst as soft.
        assert!(soft_bursts_with_min_stars(&soft, &no_facts(), 0).is_empty());
        assert_eq!(
            soft_bursts_with_min_stars(&fair, &no_facts(), 4).get(&9),
            Some(&SoftBurst { size: 2, best: 3 })
        );
        assert!(soft_bursts_with_min_stars(&fair, &no_facts(), 3).is_empty());
    }

    #[test]
    fn a_suggestion_carries_the_size_of_the_burst_it_heads_and_stops_once_you_pick() {
        let burst = vec![f(1, Some(1)), f(2, Some(1)), f(3, Some(1))];
        let sizes = suggestion_sizes(&burst, &facts_of(&[(1, true, None)]));
        assert_eq!(sizes.get(&1), Some(&3));
        assert_eq!(sizes.len(), 1);

        let picked: Vec<Frame> = burst
            .iter()
            .map(|frame| {
                if frame.id == 2 {
                    Frame {
                        picked: 1,
                        ..frame.clone()
                    }
                } else {
                    frame.clone()
                }
            })
            .collect();
        assert_eq!(
            suggestion_sizes(&picked, &facts_of(&[(1, true, None)])).len(),
            0
        );

        let rejected_leader: Vec<Frame> = burst
            .iter()
            .map(|frame| {
                if frame.id == 1 {
                    Frame {
                        rejected: 1,
                        ..frame.clone()
                    }
                } else {
                    frame.clone()
                }
            })
            .collect();
        assert_eq!(
            suggestion_sizes(&rejected_leader, &facts_of(&[(1, true, None)])).len(),
            0
        );

        let two = suggestion_sizes(&base_frames(), &base_facts());
        assert_eq!(two.get(&2), Some(&4));
        assert_eq!(two.get(&5), Some(&2));
        assert_eq!(two.get(&7), None);
    }

    #[test]
    fn a_stack_of_one_is_the_frame_itself_and_the_flat_grid_knows_which_frames_those_are() {
        let lone = vec![f(9, None), f(10, Some(4))];
        let facts = facts_of(&[(10, true, None)]);
        let keepers = keeper_ids(&lone, &facts);
        let stacks = build_stacks(&lone, &facts, &keepers, &lone, false);
        assert_eq!(
            stacks
                .iter()
                .map(|stack| stack.frames.len())
                .collect::<Vec<_>>(),
            vec![1, 1]
        );
        assert!(stacks.iter().all(is_singleton));
        assert_eq!(suggestion_sizes(&lone, &facts).len(), 0);

        let mut lone_ids: Vec<i64> = singleton_ids(&lone).into_iter().collect();
        lone_ids.sort();
        assert_eq!(lone_ids, vec![9, 10]);

        let mut burst_ids: Vec<i64> = singleton_ids(&base_frames()).into_iter().collect();
        burst_ids.sort();
        assert_eq!(burst_ids, vec![7]);

        let frames = base_frames();
        let facts = base_facts();
        let keepers = keeper_ids(&frames, &facts);
        let full = &build_stacks(&frames, &facts, &keepers, &frames, false)[0];
        assert!(!is_singleton(full));

        let visible = vec![f(3, Some(1))];
        let filtered = build_stacks(&visible, &facts, &keepers, &frames, false);
        assert_eq!(filtered[0].frames.len(), 1);
        assert!(!is_singleton(&filtered[0]));

        // A stack record whose album-wide size is one is a lone frame.
        let one = Stack {
            total: 1,
            ..filtered[0].clone()
        };
        assert!(is_singleton(&one));
    }

    #[test]
    fn stacks_are_built_from_the_filtered_list_counts_order_and_lead_follow_the_filter_the_total_stays(
    ) {
        let frames = base_frames();
        let facts = base_facts();
        let keepers = keeper_ids(&frames, &facts);
        let all = build_stacks(&frames, &facts, &keepers, &frames, false);
        assert_eq!(
            all.iter()
                .map(|stack| stack.frames.len())
                .collect::<Vec<_>>(),
            vec![4, 2, 1]
        );
        assert_eq!(
            all.iter().map(|stack| stack.lead.id).collect::<Vec<_>>(),
            vec![2, 5, 7]
        );

        let visible: Vec<Frame> = frames
            .iter()
            .filter(|frame| frame.id != 2 && frame.id != 6)
            .cloned()
            .collect();
        let filtered = build_stacks(&visible, &facts, &keepers, &frames, false);
        assert_eq!(
            filtered
                .iter()
                .map(|stack| stack.frames.len())
                .collect::<Vec<_>>(),
            vec![3, 1, 1]
        );
        assert_eq!(
            filtered.iter().map(|stack| stack.total).collect::<Vec<_>>(),
            vec![4, 2, 1]
        );
        assert!(filtered[0].keepers.is_empty());
        assert_ne!(filtered[0].lead.id, 2);
        assert!(visible.iter().any(|frame| frame.id == filtered[0].lead.id));
    }

    #[test]
    fn stack_keys_do_not_change_with_the_filter_so_an_open_stack_stays_open() {
        let frames = base_frames();
        let facts = base_facts();
        let keepers = keeper_ids(&frames, &facts);
        let keys = |list: &[Frame]| {
            build_stacks(list, &facts, &keepers, &frames, false)
                .into_iter()
                .map(|stack| stack.key)
                .collect::<Vec<_>>()
        };
        assert_eq!(keys(&frames), vec!["b1", "b5", "b7"]);
        let kept: Vec<Frame> = frames
            .iter()
            .filter(|frame| frame.id != 1 && frame.id != 5)
            .cloned()
            .collect();
        assert_eq!(keys(&kept), vec!["b1", "b5", "b7"]);
    }

    #[test]
    fn a_stack_lists_its_frames_as_shot_and_leads_with_the_keeper() {
        let no_keeper = vec![
            Frame {
                rating: Some(0.4),
                ..f(1, Some(1))
            },
            Frame {
                rating: Some(0.9),
                rejected: 1,
                ..f(2, Some(1))
            },
            Frame {
                rating: Some(0.7),
                ..f(3, Some(1))
            },
        ];
        let stack = &build_stacks(&no_keeper, &no_facts(), &HashSet::new(), &no_keeper, false)[0];
        assert_eq!(ids(&stack.frames), vec![1, 2, 3]);
        assert_eq!(stack.lead.id, 3);
        assert_eq!(ids(&review_order(stack)), vec![3, 1, 2]);

        let handled = vec![
            Frame {
                manual_stars: Some(2),
                ..f(1, Some(1))
            },
            Frame {
                rating: Some(0.99),
                ..f(2, Some(1))
            },
        ];
        let stack = &build_stacks(&handled, &no_facts(), &HashSet::new(), &handled, false)[0];
        assert_eq!(stack.lead.id, 1);
    }

    #[test]
    fn dupe_stacks_need_two_or_more_frames_in_the_whole_album_not_just_in_the_filtered_list() {
        let list = vec![
            Frame {
                dupe_key: Some(9),
                ..f(1, Some(1))
            },
            Frame {
                dupe_key: Some(9),
                ..f(2, Some(2))
            },
            Frame {
                dupe_key: Some(10),
                ..f(3, Some(3))
            },
        ];
        let stacks = build_stacks(&list[..1], &no_facts(), &HashSet::new(), &list, true);
        assert_eq!(
            stacks
                .iter()
                .map(|stack| stack.frames.len())
                .collect::<Vec<_>>(),
            vec![1]
        );
        assert_eq!(stacks[0].total, 2);
        assert_eq!(
            build_stacks(&list, &no_facts(), &HashSet::new(), &list, true).len(),
            1
        );
    }

    #[test]
    fn left_right_stay_in_the_burst_up_down_and_tab_go_between_bursts_and_land_on_the_lead() {
        let frames = base_frames();
        let facts = base_facts();
        let stacks = build_stacks(
            &frames,
            &facts,
            &keeper_ids(&frames, &facts),
            &frames,
            false,
        );
        assert_eq!(step_in_stack(&stacks, 2, 1), Some(3));
        assert_eq!(step_in_stack(&stacks, 4, 1), Some(4));
        assert_eq!(step_in_stack(&stacks, 1, -1), Some(1));
        assert_eq!(step_in_stack(&stacks, 1, i64::MAX), Some(4));
        assert_eq!(step_in_stack(&stacks, 99, 1), None);
        assert_eq!(step_stack(&stacks, Some(3), 1), Some(5));
        assert_eq!(step_stack(&stacks, Some(6), -1), Some(2));
        assert_eq!(step_stack(&stacks, Some(7), 1), Some(7));
        assert_eq!(step_stack(&stacks, Some(1), -1), Some(1));
        assert_eq!(step_stack(&stacks, None, 1), Some(2));
        assert_eq!(step_stack(&stacks, None, -1), Some(7));
        assert_eq!(step_stack(&[], Some(1), 1), None);
    }

    #[test]
    fn navigation_never_steps_into_hidden_frames() {
        let frames = base_frames();
        let facts = base_facts();
        let visible: Vec<Frame> = frames
            .iter()
            .filter(|frame| frame.id != 2 && frame.id != 3)
            .cloned()
            .collect();
        let stacks = build_stacks(
            &visible,
            &facts,
            &keeper_ids(&frames, &facts),
            &frames,
            false,
        );
        let reachable: HashSet<i64> = visible.iter().map(|frame| frame.id).collect();
        for start in &reachable {
            for delta in [-1, 1] {
                assert!(reachable.contains(&step_in_stack(&stacks, *start, delta).unwrap()));
                assert!(reachable.contains(&step_stack(&stacks, Some(*start), delta).unwrap()));
            }
        }
        assert_eq!(step_in_stack(&stacks, 1, 1), Some(4));
    }

    #[test]
    fn flat_view_left_right_one_frame_up_down_one_row_short_last_row_reachable_no_wrap() {
        let list: Vec<Frame> = (1..=10).map(|id| f(id, None)).collect();
        assert_eq!(step_flat(&list, Some(3), 1), Some(4));
        assert_eq!(step_flat(&list, Some(10), 1), Some(10));
        assert_eq!(step_row(&list, Some(2), 1, 4), Some(6));
        assert_eq!(step_row(&list, Some(7), 1, 4), Some(10));
        assert_eq!(step_row(&list, Some(9), 1, 4), Some(9));
        assert_eq!(step_row(&list, Some(6), -1, 4), Some(2));
        assert_eq!(step_row(&list, Some(2), -1, 4), Some(2));
        assert_eq!(step_row(&list, Some(99), 1, 4), Some(1));
    }

    #[test]
    fn next_undecided_skips_decided_frames_wraps_for_n_and_stops_for_auto_advance() {
        let list = vec![
            f(1, Some(1)),
            Frame {
                picked: 1,
                ..f(2, Some(1))
            },
            Frame {
                rejected: 1,
                ..f(3, Some(1))
            },
            f(4, Some(1)),
            f(5, Some(2)),
        ];
        let undecided = |frame: &Frame| decision_of(frame, None::<&DecisionFact>) == "undecided";
        assert_eq!(next_undecided(&list, 1, undecided, 1, true), Some(4));
        assert_eq!(next_undecided(&list, 5, undecided, 1, true), Some(1));
        assert_eq!(next_undecided(&list, 5, undecided, 1, false), None);
        assert_eq!(next_undecided(&list, 4, undecided, -1, true), Some(1));
        assert_eq!(
            next_undecided(
                &[Frame {
                    picked: 1,
                    ..f(1, Some(1))
                }],
                1,
                undecided,
                1,
                true
            ),
            None
        );
        assert_eq!(next_undecided(&list, 99, undecided, 1, true), Some(1));
    }

    #[test]
    fn when_a_filter_hides_the_selection_the_nearest_visible_neighbour_is_chosen_forward_first() {
        let prev = [1, 2, 3, 4, 5];
        let set = |ids: &[i64]| ids.iter().copied().collect::<HashSet<_>>();
        assert_eq!(nearest_visible(&prev, &set(&[1, 4, 5]), 2), Some(4));
        assert_eq!(nearest_visible(&prev, &set(&[1, 2]), 4), Some(2));
        assert_eq!(nearest_visible(&prev, &set(&[]), 3), None);
        assert_eq!(nearest_visible(&prev, &set(&[1]), 99), None);
    }

    #[test]
    fn virtual_stack_layout_expanded_strip_pushes_later_rows_down_and_only_touching_rows_mount() {
        let plain = stack_layout(StackLayoutParams {
            count: 100,
            cols: 4,
            row_h: 200.0,
            gap: 20.0,
            pad: 10.0,
            ..Default::default()
        });
        assert_eq!(plain.rows, 25);
        assert_eq!(plain.row_top(3), 10.0 + 3.0 * 220.0);
        assert_eq!(plain.height(), 10.0 + 24.0 * 220.0 + 200.0 + 10.0);

        let open = stack_layout(StackLayoutParams {
            count: 100,
            cols: 4,
            row_h: 200.0,
            gap: 20.0,
            pad: 10.0,
            expanded_index: 5,
            expanded_h: 240.0,
        });
        assert_eq!(open.expanded_row, 1);
        assert_eq!(open.expanded_top, open.row_top(1) + 220.0);
        assert_eq!(open.row_top(2), plain.row_top(2) + 260.0);
        assert_eq!(open.height(), plain.height() + 260.0);

        let last = stack_layout(StackLayoutParams {
            count: 4,
            cols: 4,
            row_h: 200.0,
            gap: 20.0,
            pad: 10.0,
            expanded_index: 3,
            expanded_h: 320.0,
        });
        assert_eq!(last.height(), last.expanded_top + 320.0 + 10.0);

        let (first, last) = visible_rows(&plain, 0.0, 600.0, 0);
        assert_eq!(first, 0);
        assert!((2..=3).contains(&last));

        let (a, b) = visible_rows(&plain, 2000.0, 600.0, 1);
        assert!(a >= 7 && b <= 14, "{a}..{b}");

        assert_eq!(
            visible_rows(
                &stack_layout(StackLayoutParams {
                    count: 0,
                    cols: 4,
                    row_h: 200.0,
                    gap: 20.0,
                    pad: 10.0,
                    ..Default::default()
                }),
                0.0,
                600.0,
                1
            ),
            (0, 0)
        );
    }

    #[test]
    fn scroll_target_only_moves_when_the_stack_is_out_of_view_and_never_jumps_to_the_top() {
        let layout = stack_layout(StackLayoutParams {
            count: 100,
            cols: 4,
            row_h: 200.0,
            gap: 20.0,
            pad: 10.0,
            ..Default::default()
        });
        assert_eq!(scroll_top_for(&layout, 5, 0.0, 600.0, 10.0, 0.0), None);
        assert_eq!(
            scroll_top_for(&layout, 40, 0.0, 600.0, 10.0, 0.0),
            Some(layout.row_top(10) + 200.0 - 600.0 + 10.0)
        );
        assert_eq!(
            scroll_top_for(&layout, 0, 3000.0, 600.0, 10.0, 0.0),
            Some(0.0)
        );
        assert_eq!(scroll_top_for(&layout, 20, 800.0, 600.0, 10.0, 0.0), None);

        let open = stack_layout(StackLayoutParams {
            count: 100,
            cols: 4,
            row_h: 200.0,
            gap: 20.0,
            pad: 10.0,
            expanded_index: 40,
            expanded_h: 700.0,
        });
        assert_eq!(
            scroll_top_for(&open, 40, 0.0, 600.0, 10.0, 0.0),
            Some(open.expanded_top)
        );
        assert_eq!(
            scroll_top_for(&open, 40, open.expanded_top, 600.0, 10.0, 0.0),
            None
        );
        // A 320 px drawer fits in 332 px, but not with two 16 px margins.
        let compact = StackLayout {
            expanded_h: 320.0,
            ..open
        };
        let at = scroll_top_for(&compact, 40, 0.0, 372.0, 16.0, 40.0).unwrap();
        assert!(compact.expanded_top >= at + 40.0);
        assert!(compact.expanded_top + compact.expanded_h <= at + 372.0);
        assert_eq!(scroll_top_for(&compact, 40, at, 372.0, 16.0, 40.0), None);
    }

    #[test]
    fn a_sticky_toolbar_is_never_allowed_to_cover_the_focused_stack() {
        let layout = stack_layout(StackLayoutParams {
            count: 100,
            cols: 4,
            row_h: 200.0,
            gap: 20.0,
            pad: 10.0,
            ..Default::default()
        });
        assert_eq!(
            scroll_top_for(&layout, 4, 200.0, 600.0, 10.0, 96.0),
            Some(230.0 - 96.0 - 10.0)
        );
        assert_eq!(scroll_top_for(&layout, 4, 0.0, 600.0, 10.0, 96.0), None);
        assert_eq!(
            scroll_top_for(&layout, 0, 3000.0, 600.0, 10.0, 96.0),
            Some(0.0)
        );
    }

    fn wall(expanded_index: i64) -> StackLayout {
        stack_layout(StackLayoutParams {
            count: 98,
            cols: 4,
            row_h: 200.0,
            gap: 20.0,
            pad: 10.0,
            expanded_index,
            expanded_h: 180.0,
        })
    }

    #[test]
    fn a_key_keeps_a_peek_of_the_rows_either_side() {
        let layout = wall(-1);
        // Row 2 ends at 650: down past the fold, 60 px of row 3 show under it.
        let down = scroll_top_for_step(&layout, 8, 0.0, 600.0, 60.0).unwrap();
        assert_eq!(down, layout.row_top(2) + 200.0 + 70.0 - 600.0);
        assert_eq!(scroll_top_for_step(&layout, 8, down, 600.0, 60.0), None);
        // Back up one row at a time, the row above peeks the same way.
        let up = scroll_top_for_step(&layout, 20, 1400.0, 600.0, 60.0).unwrap();
        assert_eq!(up, layout.row_top(5) - 70.0);
    }

    #[test]
    fn a_key_onto_the_first_or_last_row_reaches_the_end_of_the_wall() {
        let layout = wall(-1);
        assert_eq!(
            scroll_top_for_step(&layout, 1, 400.0, 600.0, 60.0),
            Some(0.0)
        );
        assert_eq!(scroll_top_for_step(&layout, 1, 0.0, 600.0, 60.0), None);
        let end = layout.height() - 600.0;
        assert_eq!(
            scroll_top_for_step(&layout, 97, 0.0, 600.0, 60.0),
            Some(end)
        );
        assert_eq!(scroll_top_for_step(&layout, 97, end, 600.0, 60.0), None);
    }

    #[test]
    fn a_key_onto_an_open_stack_shows_its_tray_and_gives_up_the_peek_first() {
        let open = wall(40);
        let tray = open.expanded_top + open.expanded_h;
        let at = scroll_top_for_step(&open, 40, 0.0, 600.0, 60.0).unwrap();
        assert_eq!(at, tray + 70.0 - 600.0, "cover, tray and a peek");
        // 430 px hold the cover and its tray with nothing to spare.
        let tight = scroll_top_for_step(&open, 40, 0.0, 430.0, 60.0).unwrap();
        assert!(tight <= open.row_top(10) && tight + 430.0 >= tray);
        // A window too short for both keeps the tray, as a click does.
        assert_eq!(
            scroll_top_for_step(&open, 40, 0.0, 300.0, 60.0),
            scroll_top_for(&open, 40, 0.0, 300.0, 10.0, 0.0)
        );
    }

    #[test]
    fn a_page_is_the_whole_rows_that_fit() {
        let layout = wall(-1);
        assert_eq!(page_rows(&layout, 700.0), 3);
        assert_eq!(page_rows(&layout, 660.0), 3);
        assert_eq!(page_rows(&layout, 659.0), 2);
        assert_eq!(page_rows(&layout, 90.0), 1);
    }
}
