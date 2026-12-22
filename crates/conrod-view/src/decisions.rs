//! Per-photo keep/cull decisions and the stack-wide ones built from them.
//!
//! Port of `frontend/src/lib/decisions.mjs`. The single-frame predicate is the
//! one `stacks.mjs` owns in the React tree, now ported in `stacks.rs`: a hand
//! reject first, then a hand pick, then a fact's cull.

use std::collections::{HashMap, HashSet};

use crate::i18n::t;
use crate::stacks::{is_rejected, FrameFact};
use crate::types::Frame;

/// The mark values a decision sends to `mark`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MarkValues {
    pub stars: Option<i64>,
    pub rejected: Option<bool>,
    pub picked: Option<bool>,
}

impl MarkValues {
    fn decided(picked: bool, rejected: bool) -> Self {
        MarkValues {
            stars: None,
            rejected: Some(rejected),
            picked: Some(picked),
        }
    }
}

/// The mark values for one decision. Keep clears a reject and cull clears a
/// pick, so the two flags stay exclusive; clear resets both.
pub fn apply_decision(_frame: Option<&Frame>, action: &str) -> MarkValues {
    match action {
        "keep" => MarkValues::decided(true, false),
        "cull" => MarkValues::decided(false, true),
        "clear" => MarkValues::decided(false, false),
        other => {
            eprintln!("Conrod: unknown decision: {other}");
            MarkValues::default()
        }
    }
}

/// Which frame a bulk stack decision keeps, or `cull` for the whole stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepId {
    Frame(i64),
    Cull,
}

/// One change in a bulk stack decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackChange {
    pub id: i64,
    pub values: MarkValues,
}

/// The one change list a bulk stack decision sends to `markMany`.
pub fn stack_decision(frames: &[Frame], keep_id: KeepId) -> Vec<StackChange> {
    frames
        .iter()
        .map(|frame| StackChange {
            id: frame.id,
            values: if keep_id == KeepId::Frame(frame.id) {
                apply_decision(Some(frame), "keep")
            } else {
                apply_decision(Some(frame), "cull")
            },
        })
        .collect()
}

/// How many stacks have no undecided frame at all; a single-frame stack counts like any other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReviewedStacks {
    pub reviewed: i64,
    pub total: i64,
}

pub fn reviewed_stacks<T>(stacks: &[Vec<T>], is_undecided: impl Fn(&T) -> bool) -> ReviewedStacks {
    let reviewed = stacks
        .iter()
        .filter(|frames| !frames.iter().any(|frame| is_undecided(frame)))
        .count() as i64;
    ReviewedStacks {
        reviewed,
        total: stacks.len() as i64,
    }
}

/// "No 4-star pick" while the stack's best live frame is below four stars.
pub fn low_star_badge(stars: Option<i64>) -> Option<String> {
    if stars.unwrap_or(0) >= 4 {
        None
    } else {
        Some(t("No 4-star pick", None, None))
    }
}

/// What the burst facts say about one frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DecisionFact {
    pub pick: bool,
    pub cull: Option<String>,
}

/// The Show counts as a partition of `frames`: keepers, rejected and undecided.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DecisionCounts {
    pub keepers: i64,
    pub rejected: i64,
    pub undecided: i64,
    pub total: i64,
}

pub fn decision_counts<F: FrameFact>(
    frames: &[Frame],
    keepers: Option<&HashSet<i64>>,
    facts: Option<&HashMap<i64, F>>,
) -> DecisionCounts {
    decision_counts_iter(frames.iter(), keepers, facts)
}

/// [`decision_counts`] over frames already borrowed in place, so a caller
/// that only counts (the Show chips) never clones them to ask.
pub fn decision_counts_refs<F: FrameFact>(
    frames: &[&Frame],
    keepers: Option<&HashSet<i64>>,
    facts: Option<&HashMap<i64, F>>,
) -> DecisionCounts {
    decision_counts_iter(frames.iter().copied(), keepers, facts)
}

fn decision_counts_iter<'a, F: FrameFact>(
    frames: impl Iterator<Item = &'a Frame>,
    keepers: Option<&HashSet<i64>>,
    facts: Option<&HashMap<i64, F>>,
) -> DecisionCounts {
    let mut kept = 0;
    let mut rejected = 0;
    let mut total = 0;
    for frame in frames {
        total += 1;
        if is_rejected(frame, facts.and_then(|facts| facts.get(&frame.id))) {
            rejected += 1;
        } else if keepers.is_some_and(|keepers| keepers.contains(&frame.id)) {
            kept += 1;
        }
    }
    DecisionCounts {
        keepers: kept,
        rejected,
        undecided: total - kept - rejected,
        total,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(id: i64, picked: i64, rejected: i64) -> Frame {
        Frame {
            id,
            picked,
            rejected,
            ..Frame::default()
        }
    }

    fn is_undecided(frame: &Frame) -> bool {
        frame.picked == 0 && frame.rejected == 0
    }

    #[test]
    fn keep_clears_a_reject_cull_clears_a_picked_keeper_clear_resets_both() {
        assert_eq!(
            apply_decision(Some(&f(1, 0, 1)), "keep"),
            MarkValues::decided(true, false)
        );
        assert_eq!(
            apply_decision(Some(&f(1, 1, 0)), "cull"),
            MarkValues::decided(false, true)
        );
        assert_eq!(
            apply_decision(Some(&f(1, 1, 1)), "clear"),
            MarkValues::decided(false, false)
        );
        assert_eq!(
            apply_decision(None, "keep"),
            MarkValues::decided(true, false)
        );
    }

    #[test]
    fn b_keeps_exactly_one_frame_and_culls_every_other_frame_of_the_stack() {
        let changes = stack_decision(
            &[f(1, 0, 0), f(2, 0, 0), f(3, 0, 0), f(4, 0, 0)],
            KeepId::Frame(2),
        );
        assert_eq!(changes.len(), 4);
        assert_eq!(
            changes
                .iter()
                .filter(|change| change.values.picked == Some(true))
                .map(|change| change.id)
                .collect::<Vec<_>>(),
            [2]
        );
        assert_eq!(
            changes.iter().find(|change| change.id == 2).unwrap().values,
            MarkValues::decided(true, false)
        );
        assert_eq!(
            changes
                .iter()
                .filter(|change| change.values.rejected == Some(true))
                .map(|change| change.id)
                .collect::<Vec<_>>(),
            [1, 3, 4]
        );
    }

    #[test]
    fn a_stack_decision_includes_frames_already_culled_or_kept_with_idempotent_values() {
        let changes = stack_decision(&[f(1, 0, 1), f(2, 1, 0), f(3, 0, 0)], KeepId::Frame(3));
        assert_eq!(
            changes.iter().map(|change| change.id).collect::<Vec<_>>(),
            [1, 2, 3]
        );
        assert_eq!(changes[0].values, MarkValues::decided(false, true));
        assert_eq!(changes[1].values, MarkValues::decided(false, true));
        assert_eq!(changes[2].values, MarkValues::decided(true, false));
    }

    #[test]
    fn shift_b_culls_every_frame_of_the_stack() {
        let changes = stack_decision(&[f(1, 0, 0), f(2, 0, 1), f(3, 1, 0)], KeepId::Cull);
        assert_eq!(
            changes,
            [
                StackChange {
                    id: 1,
                    values: MarkValues::decided(false, true)
                },
                StackChange {
                    id: 2,
                    values: MarkValues::decided(false, true)
                },
                StackChange {
                    id: 3,
                    values: MarkValues::decided(false, true)
                },
            ]
        );
    }

    #[test]
    fn reviewed_stacks_count_a_mixed_stack_as_open_and_a_lone_decided_frame_as_done() {
        let stacks = vec![
            vec![f(1, 1, 0), f(2, 0, 1)],
            vec![f(3, 0, 0), f(4, 0, 1)],
            vec![f(5, 0, 1)],
            vec![f(6, 0, 0)],
            vec![],
        ];
        assert_eq!(
            reviewed_stacks(&stacks, is_undecided),
            ReviewedStacks {
                reviewed: 3,
                total: 5
            }
        );
        assert_eq!(
            reviewed_stacks::<Frame>(&[], is_undecided),
            ReviewedStacks {
                reviewed: 0,
                total: 0
            }
        );
    }

    #[test]
    fn the_low_star_badge_appears_below_four_stars_including_a_lone_frame_and_not_at_four() {
        assert_eq!(low_star_badge(Some(2)).as_deref(), Some("No 4-star pick"));
        assert_eq!(low_star_badge(Some(3)).as_deref(), Some("No 4-star pick"));
        assert_eq!(low_star_badge(Some(0)).as_deref(), Some("No 4-star pick"));
        assert_eq!(low_star_badge(None).as_deref(), Some("No 4-star pick"));
        assert_eq!(low_star_badge(Some(4)), None);
        assert_eq!(low_star_badge(Some(5)), None);
    }

    #[test]
    fn the_show_counts_partition_the_album_keepers_rejected_and_undecided_never_overlap() {
        let frames = [
            f(1, 1, 0),
            f(2, 0, 0),
            f(3, 0, 0),
            f(4, 0, 1),
            f(5, 0, 0),
            f(6, 0, 0),
        ];
        let keepers = HashSet::from([1, 2, 5]);
        let facts = HashMap::from([
            (
                4,
                DecisionFact {
                    pick: false,
                    cull: Some("soft".to_string()),
                },
            ),
            (
                2,
                DecisionFact {
                    pick: true,
                    cull: None,
                },
            ),
            (
                5,
                DecisionFact {
                    pick: true,
                    cull: None,
                },
            ),
        ]);
        let counts = decision_counts(&frames, Some(&keepers), Some(&facts));
        assert_eq!(
            counts,
            DecisionCounts {
                keepers: 3,
                rejected: 1,
                undecided: 2,
                total: 6
            }
        );
        assert_eq!(
            counts.keepers + counts.rejected + counts.undecided,
            frames.len() as i64
        );
        assert_eq!(
            decision_counts(&[], Some(&keepers), Some(&facts)),
            DecisionCounts::default()
        );
    }
    fn culled(id: i64, picked: i64, manual_stars: Option<i64>) -> Frame {
        Frame {
            id,
            picked,
            manual_stars,
            ..Frame::default()
        }
    }

    #[test]
    fn an_engine_culled_frame_counts_as_rejected_never_as_keeper_or_undecided() {
        // 1: culled; 2: culled but hand-picked; 3: culled but hand-rated;
        // 4: culled and also the engine's suggested pick; 5: plain; 6: hand reject.
        let frames = [
            culled(1, 0, None),
            culled(2, 1, None),
            culled(3, 0, Some(3)),
            culled(4, 0, None),
            culled(5, 0, None),
            Frame {
                rejected: 1,
                ..culled(6, 0, None)
            },
        ];
        let cull = |pick| DecisionFact {
            pick,
            cull: Some("obstructed".into()),
        };
        let facts = HashMap::from([(1, cull(false)), (2, cull(false)), (3, cull(false)), (4, cull(true))]);
        // The keeper set as `keeper_ids` would build it from the same facts.
        let keepers = crate::stacks::keeper_ids(&frames, &facts);
        assert!(keepers.contains(&2), "a hand pick is a keeper");
        assert!(!keepers.contains(&1) && !keepers.contains(&4));
        let counts = decision_counts(&frames, Some(&keepers), Some(&facts));
        assert_eq!(counts.rejected, 3, "frames 1, 4 and 6");
        assert_eq!(counts.keepers, 1, "the hand-picked culled frame");
        assert_eq!(counts.undecided, 2, "the hand-rated and the plain frame");
        assert_eq!(counts.keepers + counts.rejected + counts.undecided, counts.total);
        // Without the facts the culls are invisible: this was the live bug.
        let blind = decision_counts(&frames, Some(&keepers), None::<&HashMap<i64, DecisionFact>>);
        assert_eq!(blind.rejected, 1);
    }

    #[test]
    fn a_frame_in_the_keeper_set_but_rejected_is_counted_once_as_rejected() {
        let frames = [culled(1, 0, None)];
        let facts = HashMap::from([(
            1,
            DecisionFact {
                pick: true,
                cull: Some("soft".into()),
            },
        )]);
        let keepers = HashSet::from([1]);
        let counts = decision_counts(&frames, Some(&keepers), Some(&facts));
        assert_eq!((counts.keepers, counts.rejected, counts.undecided), (0, 1, 0));
    }
}
