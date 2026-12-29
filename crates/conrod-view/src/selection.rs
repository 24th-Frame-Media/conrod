// SPDX-License-Identifier: AGPL-3.0-or-later
// Adapted from greycard crates/greycard-ui/src/selection.rs @0f3e037
//
//! Selection, in the two shapes the UI asks for it.
//!
//! The browser's selection ([`Click`], [`click`], [`range`], …) is a set
//! of frames and one of them current, addressed by their place in the
//! list: the current frame is the one the viewport shows, the panel
//! edits and a sync copies from; it is also the anchor a Shift+click
//! measures a range from. It is always in the set, and the set is
//! never empty while there is a current frame. Everything here is in
//! files, not rows: a row is only a file's place under the filter, and
//! the filter can move it.
//!
//! The id half ([`toggle_id`], [`range_ids`], …) is the port of
//! `frontend/src/lib/selection.mjs`: the Review grid's multi-select over
//! frame ids, where Ctrl toggles one id, Shift adds the run between the
//! anchor and the target, and a filter change prunes what is hidden.
//! Sets are sorted `Vec<i64>`, so the arithmetic is the same and the
//! results compare.
//!
//! Pure, so the arithmetic is tested here rather than through a
//! window; the browser's panel does the opening and the drawing, and
//! the Review page holds the id set.

use crate::i18n::tn;

/// What a click on a frame asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Click {
    /// Open the frame and make it the whole set: a plain click, or a
    /// modified one with nothing current to measure from.
    Open(usize),
    /// The set becomes this; the current frame stays where it is.
    Set(Vec<usize>),
}

/// A click on `file` with Ctrl and Shift as they were held.
///
/// Ctrl toggles the frame in or out of the set; Shift makes the set
/// the run of rows from the current frame to it; both add that run
/// to the set. Neither moves the current frame, which is the frame a
/// sync copies from: the frame edited is clicked first, the rest are
/// added to it, and what is on screen does not change under the
/// hand. The current frame cannot be toggled out; a plain click on
/// another is how the current frame moves.
pub fn click(
    set: &[usize],
    shown: &[usize],
    current: Option<usize>,
    file: usize,
    ctrl: bool,
    shift: bool,
) -> Click {
    let Some(current) = current else {
        return Click::Open(file);
    };
    let set = frames(set, Some(current));
    match (ctrl, shift) {
        (false, false) => Click::Open(file),
        (true, false) => Click::Set(toggle(&set, current, file)),
        (false, true) => Click::Set(range(shown, current, file)),
        (true, true) => Click::Set(union(&set, &range(shown, current, file))),
    }
}

/// A right-click on `file`, as a file manager has it: on a frame in
/// the set the menu is about the whole set, which stays as it is; on
/// one outside it the frame is opened first and becomes the set, so
/// the menu is about what the pointer is on and not about frames
/// chosen somewhere else. The modifiers do not count: a right-click
/// is not a way to grow the set.
pub fn right_click(set: &[usize], current: Option<usize>, file: usize) -> Click {
    let set = frames(set, current);
    if set.binary_search(&file).is_ok() {
        Click::Set(set)
    } else {
        Click::Open(file)
    }
}

/// `file` in or out of the set, the current frame always in.
pub fn toggle(set: &[usize], current: usize, file: usize) -> Vec<usize> {
    let mut out = frames(set, Some(current));
    if file == current {
        return out;
    }
    match out.binary_search(&file) {
        Ok(at) => {
            out.remove(at);
        }
        Err(at) => out.insert(at, file),
    }
    out
}

/// The frames on the rows from `from`'s to `to`'s, both ends in,
/// whichever way round they are. A frame the filter hides has no
/// row: from a hidden anchor the run is `to` alone.
pub fn range(shown: &[usize], from: usize, to: usize) -> Vec<usize> {
    let row = |f: usize| shown.iter().position(|&s| s == f);
    let (Some(a), Some(b)) = (row(from), row(to)) else {
        return vec![to];
    };
    let (lo, hi) = (a.min(b), a.max(b));
    let mut out = shown[lo..=hi].to_vec();
    out.sort_unstable();
    out
}

/// Two sets as one.
pub fn union(a: &[usize], b: &[usize]) -> Vec<usize> {
    let mut out: Vec<usize> = a.iter().chain(b).copied().collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Every frame shown, as Ctrl+A chooses them: the list as shown,
/// with the current frame in it. The current frame stays
/// current, so a Shift+click after measures from where it did.
pub fn all(shown: &[usize], current: usize) -> Vec<usize> {
    union(shown, &[current])
}

/// The set as it is acted on: sorted, each frame once, and the
/// current frame in it. No current frame is no set.
pub fn frames(set: &[usize], current: Option<usize>) -> Vec<usize> {
    let Some(current) = current else {
        return Vec::new();
    };
    union(set, &[current])
}

/// The set after the list changed under it: what the filter no
/// longer shows leaves it, since a key or a sync must not reach a
/// frame nobody can see is chosen. The current frame stays when it
/// is shown; a current frame the filter hid is the caller's to move.
pub fn prune(set: &[usize], shown: &[usize], current: Option<usize>) -> Vec<usize> {
    let shows = |f: &usize| shown.binary_search(f).is_ok();
    let mut out: Vec<usize> = frames(set, current).into_iter().filter(shows).collect();
    if out.is_empty() {
        if let Some(c) = current {
            out.push(c);
        }
    }
    out
}

/// The other frames of the set: what a sync lays the current frame
/// over.
pub fn others(set: &[usize], current: Option<usize>) -> Vec<usize> {
    frames(set, current)
        .into_iter()
        .filter(|&f| Some(f) != current)
        .collect()
}

/// One id added, or removed when it was already picked: a Ctrl+click on
/// the Review grid. The input is left alone.
pub fn toggle_id(selected: &[i64], id: i64) -> Vec<i64> {
    let mut next = sorted(selected);
    match next.binary_search(&id) {
        Ok(at) => {
            next.remove(at);
        }
        Err(at) => next.insert(at, id),
    }
    next
}

/// Every id between the anchor and the target, in the grid's own order;
/// an unknown end yields just that end. A target outside `ids` yields
/// nothing.
pub fn range_ids(ids: &[i64], anchor: Option<i64>, target: i64) -> Vec<i64> {
    let from = anchor.and_then(|a| ids.iter().position(|&id| id == a));
    let Some(to) = ids.iter().position(|&id| id == target) else {
        return Vec::new();
    };
    let Some(from) = from else {
        return vec![target];
    };
    let (lo, hi) = (from.min(to), from.max(to));
    ids[lo..=hi].to_vec()
}

/// Shift+click: add the range to what is already picked, never drop
/// anything.
pub fn add_range(selected: &[i64], ids: &[i64], anchor: Option<i64>, target: i64) -> Vec<i64> {
    union_ids(selected, &range_ids(ids, anchor, target))
}

/// Select every frame in the current filter.
pub fn select_all(ids: &[i64]) -> Vec<i64> {
    sorted(ids)
}

/// No frames picked.
pub fn clear_selection() -> Vec<i64> {
    Vec::new()
}

/// Drop ids the current filter no longer shows. `None` when nothing
/// changed, so the caller can skip its update (the React effect's "same
/// set" check).
pub fn prune_selection(selected: &[i64], ids: &[i64]) -> Option<Vec<i64>> {
    if selected.is_empty() {
        return None;
    }
    let visible = sorted(ids);
    let kept: Vec<i64> = sorted(selected)
        .into_iter()
        .filter(|id| visible.binary_search(id).is_ok())
        .collect();
    (kept.len() != selected.len()).then_some(kept)
}

/// The bulk bar's count, pluralised through the active catalog.
pub fn selection_count_label(n: usize) -> String {
    tn(
        "1 photo selected",
        "{n} photos selected",
        n as f64,
        Some(&[("n", n.to_string())]),
        None,
    )
}

/// `ids` as a set: sorted, each id once.
fn sorted(ids: &[i64]) -> Vec<i64> {
    let mut out = ids.to_vec();
    out.sort_unstable();
    out.dedup();
    out
}

/// Two id sets as one.
fn union_ids(a: &[i64], b: &[i64]) -> Vec<i64> {
    let mut out: Vec<i64> = a.iter().chain(b).copied().collect();
    out.sort_unstable();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_click_opens_and_a_modified_one_changes_the_set() {
        let shown: Vec<usize> = (0..8).collect();
        assert_eq!(
            click(&[2], &shown, Some(2), 5, false, false),
            Click::Open(5)
        );
        // Nothing current: a modifier has nothing to measure from.
        assert_eq!(click(&[], &shown, None, 5, true, false), Click::Open(5));
        assert_eq!(click(&[], &shown, None, 5, false, true), Click::Open(5));
        assert_eq!(
            click(&[2], &shown, Some(2), 5, true, false),
            Click::Set(vec![2, 5])
        );
        assert_eq!(
            click(&[2], &shown, Some(2), 5, false, true),
            Click::Set(vec![2, 3, 4, 5])
        );
        // Shift replaces the set with the run; Ctrl+Shift adds it.
        assert_eq!(
            click(&[2, 7], &shown, Some(2), 0, false, true),
            Click::Set(vec![0, 1, 2])
        );
        assert_eq!(
            click(&[2, 7], &shown, Some(2), 0, true, true),
            Click::Set(vec![0, 1, 2, 7])
        );
    }

    #[test]
    fn a_right_click_in_the_set_keeps_it_and_one_outside_opens_the_frame() {
        // On the current frame, or another frame of the set: the set
        // as it is, the current frame in it.
        assert_eq!(right_click(&[2, 5], Some(2), 2), Click::Set(vec![2, 5]));
        assert_eq!(right_click(&[2, 5], Some(2), 5), Click::Set(vec![2, 5]));
        // A set that forgot its current frame still counts it.
        assert_eq!(right_click(&[5], Some(2), 2), Click::Set(vec![2, 5]));
        // Outside it: that frame, opened and alone.
        assert_eq!(right_click(&[2, 5], Some(2), 3), Click::Open(3));
        // Nothing open: the frame clicked.
        assert_eq!(right_click(&[], None, 4), Click::Open(4));
    }

    #[test]
    fn select_all_takes_the_shown_frames_in_order_and_keeps_the_current_one() {
        // A sort other than the folder's: the set is sorted all the same.
        assert_eq!(all(&[5, 2, 7], 2), vec![2, 5, 7]);
        // A current frame the filter hid stays in the set.
        assert_eq!(all(&[5, 7], 2), vec![2, 5, 7]);
        // A Shift+click after measures from the current frame.
        let shown = [5, 2, 7, 1];
        assert_eq!(
            click(&all(&shown, 2), &shown, Some(2), 1, false, true),
            Click::Set(vec![1, 2, 7])
        );
    }

    #[test]
    fn ctrl_toggles_a_frame_and_never_the_current_one() {
        assert_eq!(toggle(&[3], 3, 1), vec![1, 3]);
        assert_eq!(toggle(&[1, 3], 3, 1), vec![3]);
        assert_eq!(toggle(&[1, 3, 6], 3, 3), vec![1, 3, 6]);
        // A set that lost its current frame gets it back.
        assert_eq!(toggle(&[1], 3, 6), vec![1, 3, 6]);
    }

    #[test]
    fn a_range_runs_along_the_rows_either_way_under_a_filter() {
        // Rows 0.. are files 1, 4, 5, 9: the filter hides the rest,
        // and a run from 4 to 9 is the three rows, not six files.
        let shown = [1, 4, 5, 9];
        assert_eq!(range(&shown, 4, 9), vec![4, 5, 9]);
        assert_eq!(range(&shown, 9, 1), vec![1, 4, 5, 9]);
        assert_eq!(range(&shown, 5, 5), vec![5]);
        // An anchor the filter hid: the frame clicked alone.
        assert_eq!(range(&shown, 2, 5), vec![5]);
    }

    #[test]
    fn a_set_collapses_and_prunes_to_what_is_shown() {
        assert_eq!(frames(&[5, 1, 5], Some(3)), vec![1, 3, 5]);
        assert!(frames(&[1, 2], None).is_empty());
        assert_eq!(others(&[1, 3, 5], Some(3)), vec![1, 5]);
        assert!(others(&[3], Some(3)).is_empty());
        // A filter that hides two of the set keeps the rest.
        assert_eq!(prune(&[1, 3, 5, 7], &[0, 3, 5, 6], Some(3)), vec![3, 5]);
        // One that hides the current frame leaves the caller to move
        // it, but never an empty set with a frame current.
        assert_eq!(prune(&[1, 3], &[0, 5], Some(3)), vec![3]);
        assert!(prune(&[1, 3], &[0, 5], None).is_empty());
    }

    // ---- the id half, from frontend/tests/selection.test.mjs ----

    #[test]
    fn a_plain_pick_toggles_one_frame_and_leaves_the_input_set_alone() {
        let first = vec![4];
        let added = toggle_id(&first, 7);
        assert_eq!(added, vec![4, 7]);
        assert_eq!(first, vec![4], "the previous selection is not mutated");
        assert_eq!(toggle_id(&added, 4), vec![7]);
    }

    #[test]
    fn a_shift_range_runs_from_the_anchor_to_the_target_in_either_direction() {
        let ids = [10, 11, 12, 13, 14];
        assert_eq!(range_ids(&ids, Some(11), 13), vec![11, 12, 13]);
        assert_eq!(range_ids(&ids, Some(13), 11), vec![11, 12, 13]);
        assert_eq!(range_ids(&ids, Some(12), 12), vec![12]);
        assert_eq!(range_ids(&ids, None, 13), vec![13], "no anchor: the target");
        assert!(
            range_ids(&ids, Some(11), 99).is_empty(),
            "outside the filter"
        );
    }

    #[test]
    fn shift_click_adds_the_range_without_dropping_earlier_picks() {
        let picked = vec![10, 14];
        let next = add_range(&picked, &[10, 11, 12, 13, 14], Some(11), 13);
        assert_eq!(next, vec![10, 11, 12, 13, 14]);
        assert_eq!(picked, vec![10, 14]);
    }

    #[test]
    fn select_all_and_clear_are_the_two_ends_of_the_selection() {
        assert_eq!(select_all(&[3, 5, 8]), vec![3, 5, 8]);
        assert!(clear_selection().is_empty());
    }

    #[test]
    fn a_filter_change_prunes_hidden_frames_and_keeps_nothing_changed() {
        let picked = vec![3, 5, 8];
        let pruned = prune_selection(&picked, &[3, 8, 11]);
        assert_eq!(pruned, Some(vec![3, 8]));
        // An unchanged set is reported as unchanged, so no update runs.
        assert_eq!(prune_selection(&[3, 8], &[3, 8, 11]), None);
        assert_eq!(prune_selection(&[], &[]), None);
    }

    #[test]
    fn the_bulk_bar_says_one_photo_and_then_n_photos() {
        assert_eq!(selection_count_label(1), "1 photo selected");
        assert_eq!(selection_count_label(3), "3 photos selected");
        assert_eq!(selection_count_label(0), "0 photos selected");
    }
}
