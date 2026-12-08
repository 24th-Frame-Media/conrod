//! Compare shows 1, 2 or 4 photos.
//!
//! Port of `frontend/src/lib/comparePanes.mjs`. Two is the default and keeps
//! its old rules: the left pane is the selected frame, the right pane is the
//! one the arrow keys move. Four adds the next frames of the burst.

use std::collections::HashSet;

use crate::i18n::{t, tx};
use crate::types::Frame;

/// The counts Compare offers.
pub const PANE_COUNTS: [i64; 3] = [1, 2, 4];
/// Two panes is the default.
pub const DEFAULT_PANES: i64 = 2;

/// Whatever was stored becomes a count Compare offers; anything else is the default.
pub fn parse_panes(raw: Option<&str>) -> i64 {
    let count = raw.and_then(|raw| raw.trim().parse::<f64>().ok());
    match count {
        Some(count) if PANE_COUNTS.iter().any(|allowed| *allowed as f64 == count) => count as i64,
        _ => DEFAULT_PANES,
    }
}

/// The frame id for each pane, left to right.
///
/// Pane 0 is the selected frame, pane 1 the right frame. A four-up fills the
/// other two from the burst in shooting order, skipping frames already shown. A
/// right frame equal to the left one is the same photo, so its slot is treated
/// as empty and filled from the burst instead of drawn twice. A pane with
/// nothing to show is `None` in a two-up (it says so), and left out of a four-up.
pub fn pane_ids(
    stack_ids: &[i64],
    left_id: Option<i64>,
    right_id: Option<i64>,
    count: i64,
) -> Vec<Option<i64>> {
    let Some(left_id) = left_id else {
        return Vec::new();
    };
    if count <= 1 {
        return vec![Some(left_id)];
    }
    let right = right_id.filter(|right| *right != left_id);
    let limit = if count >= 4 { 4 } else { 2 };
    let mut shown = vec![left_id];
    let mut taken: HashSet<i64> = HashSet::from([left_id]);
    if let Some(right) = right {
        shown.push(right);
        taken.insert(right);
    }
    // Fill the empty slot, and the rest of a four-up, from the frames after the
    // last pane shown, wrapping the burst.
    let start = if right.is_some() || stack_ids.contains(&left_id) {
        Some(right.unwrap_or(left_id))
    } else {
        None
    };
    let at = start
        .and_then(|start| stack_ids.iter().position(|id| *id == start))
        .map(|at| at as i64)
        .unwrap_or(-1);
    let order: Vec<i64> = if at < 0 {
        stack_ids.to_vec()
    } else {
        let at = at as usize;
        stack_ids[at + 1..]
            .iter()
            .chain(stack_ids[..at].iter())
            .copied()
            .collect()
    };
    for id in order {
        if shown.len() >= limit as usize {
            break;
        }
        if !taken.contains(&id) {
            shown.push(id);
            taken.insert(id);
        }
    }
    let mut panes: Vec<Option<i64>> = shown.into_iter().map(Some).collect();
    while panes.len() < limit as usize {
        panes.push(None);
    }
    // A four-up drops every empty trailing pane; a two-up keeps its one empty
    // slot so the pane can say so.
    if limit >= 4 {
        while panes.last() == Some(&None) {
            panes.pop();
        }
    }
    panes
}

/// The focused pane, kept inside the panes that exist.
pub fn clamp_focus(focus: i64, panes: i64) -> i64 {
    focus.max(0).min((panes - 1).max(0))
}

/// The four states a frame can show, in the grid's own words.
///
/// A frame picked by hand is a keeper, the engine's unaccepted best of a burst
/// is a suggested keeper, a rejection is rejected, and the rest are undecided.
/// Returns the state key (also the CSS class), or "" for no frame.
pub fn keeper_state(frame: Option<&Frame>, excluded: bool, suggested: bool) -> &'static str {
    let Some(frame) = frame else {
        return "";
    };
    if frame.picked != 0 {
        return "keeper";
    }
    if excluded {
        return "rejected";
    }
    if suggested {
        return "suggested";
    }
    "undecided"
}

/// The words for the pane foot's state. `suggested` says the frame is in its
/// burst's keeper set but not picked.
pub fn pane_state(frame: Option<&Frame>, excluded: bool, suggested: bool) -> String {
    let word = match keeper_state(frame, excluded, suggested) {
        "keeper" => tx("Keeper"),
        "suggested" => tx("Suggested keeper"),
        "rejected" => tx("Rejected"),
        "undecided" => tx("Undecided"),
        _ => return String::new(),
    };
    t(word, None, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(picked: i64) -> Frame {
        Frame {
            picked,
            ..Frame::default()
        }
    }

    #[test]
    fn two_panes_is_the_default_and_the_only_counts_are_one_two_and_four() {
        assert_eq!(PANE_COUNTS, [1, 2, 4]);
        assert_eq!(DEFAULT_PANES, 2);
        assert_eq!(parse_panes(Some("4")), 4);
        assert_eq!(parse_panes(Some("3")), 2);
        assert_eq!(parse_panes(None), 2);
    }

    #[test]
    fn two_up_keeps_the_old_pair_the_selected_frame_and_the_right_frame_with_an_empty_right_slot_if_none(
    ) {
        assert_eq!(
            pane_ids(&[1, 2, 3], Some(1), Some(3), 2),
            [Some(1), Some(3)]
        );
        assert_eq!(pane_ids(&[1], Some(1), None, 2), [Some(1), None]);
        assert_eq!(pane_ids(&[], None, None, 2), []);
    }

    #[test]
    fn one_up_shows_only_the_selected_frame() {
        assert_eq!(pane_ids(&[1, 2, 3], Some(2), Some(3), 1), [Some(2)]);
    }

    #[test]
    fn four_up_adds_the_next_frames_of_the_burst_after_the_right_frame_wrapping_never_repeating_one(
    ) {
        assert_eq!(
            pane_ids(&[1, 2, 3, 4, 5], Some(1), Some(2), 4),
            [Some(1), Some(2), Some(3), Some(4)]
        );
        assert_eq!(
            pane_ids(&[1, 2, 3, 4, 5], Some(4), Some(5), 4),
            [Some(4), Some(5), Some(1), Some(2)]
        );
        assert_eq!(
            pane_ids(&[1, 2, 3], Some(1), Some(3), 4),
            [Some(1), Some(3), Some(2)]
        );
        assert_eq!(pane_ids(&[1, 2], Some(1), Some(2), 4), [Some(1), Some(2)]);
    }

    #[test]
    fn a_right_frame_equal_to_the_left_is_one_photo_so_its_slot_is_filled_from_the_burst() {
        assert_eq!(
            pane_ids(&[1, 2, 3], Some(1), Some(1), 2),
            [Some(1), Some(2)]
        );
        assert_eq!(
            pane_ids(&[1, 2, 3], Some(1), Some(1), 4),
            [Some(1), Some(2), Some(3)]
        );
        assert_eq!(pane_ids(&[1], Some(1), Some(1), 2), [Some(1), None]);
        assert_eq!(pane_ids(&[1], Some(1), Some(1), 4), [Some(1)]);
    }

    #[test]
    fn one_two_four_and_six_frame_stacks_give_honest_panes_at_every_count() {
        assert_eq!(pane_ids(&[1], Some(1), None, 1), [Some(1)]);
        assert_eq!(pane_ids(&[1], Some(1), None, 2), [Some(1), None]);
        assert_eq!(pane_ids(&[1], Some(1), None, 4), [Some(1)]);

        assert_eq!(pane_ids(&[1, 2], Some(1), Some(2), 2), [Some(1), Some(2)]);
        assert_eq!(pane_ids(&[1, 2], Some(1), Some(2), 4), [Some(1), Some(2)]);

        assert_eq!(
            pane_ids(&[1, 2, 3, 4], Some(1), Some(2), 4),
            [Some(1), Some(2), Some(3), Some(4)]
        );
        assert_eq!(
            pane_ids(&[1, 2, 3, 4], Some(3), Some(4), 4),
            [Some(3), Some(4), Some(1), Some(2)]
        );

        assert_eq!(
            pane_ids(&[1, 2, 3, 4, 5, 6], Some(1), Some(2), 4),
            [Some(1), Some(2), Some(3), Some(4)]
        );
        assert_eq!(
            pane_ids(&[1, 2, 3, 4, 5, 6], Some(5), Some(6), 4),
            [Some(5), Some(6), Some(1), Some(2)]
        );
        assert_eq!(
            pane_ids(&[1, 2, 3, 4, 5, 6], Some(5), Some(6), 2),
            [Some(5), Some(6)]
        );
    }

    #[test]
    fn the_focused_pane_stays_inside_the_panes_that_exist() {
        assert_eq!(clamp_focus(3, 2), 1);
        assert_eq!(clamp_focus(-1, 4), 0);
        assert_eq!(clamp_focus(2, 4), 2);
        assert_eq!(clamp_focus(5, 0), 0);
    }

    #[test]
    fn the_pane_foot_says_keeper_suggested_keeper_rejected_or_undecided() {
        assert_eq!(pane_state(Some(&frame(1)), false, false), "Keeper");
        assert_eq!(pane_state(Some(&frame(1)), false, true), "Keeper");
        assert_eq!(pane_state(Some(&frame(0)), false, true), "Suggested keeper");
        assert_eq!(pane_state(Some(&frame(0)), true, true), "Rejected");
        assert_eq!(pane_state(Some(&frame(0)), false, false), "Undecided");
        assert_eq!(pane_state(None, false, false), "");
    }

    #[test]
    fn the_state_key_is_also_the_pane_class_and_only_a_manual_pick_wears_the_keeper_class() {
        assert_eq!(keeper_state(Some(&frame(1)), false, false), "keeper");
        assert_eq!(keeper_state(Some(&frame(0)), false, true), "suggested");
        assert_eq!(keeper_state(Some(&frame(0)), true, false), "rejected");
        assert_eq!(keeper_state(Some(&frame(0)), false, false), "undecided");
        assert_eq!(keeper_state(None, false, false), "");
        // A rejection beats a suggestion, so a culled frame never claims to be
        // the burst's pick.
        assert_eq!(keeper_state(Some(&frame(0)), true, true), "rejected");
    }
}
