//! The change list a bulk bar action sends for the frames the user selected.
//!
//! Port of `frontend/src/lib/bulk.mjs`. One change per frame, each carrying the
//! same mark values, plus the restore values captured before the optimistic
//! patch so one Ctrl+Z brings the whole batch back.

use std::collections::HashMap;

use crate::types::Frame;
use crate::undo::{capture, MarkValues, Touched};

/// One frame's change: the values to write, and the frame they belong to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BulkChange {
    pub id: i64,
    pub values: MarkValues,
}

/// A bulk change plus the values that put the frame back the way it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BulkPlanChange {
    pub id: i64,
    pub values: MarkValues,
    pub restore: MarkValues,
}

/// One change per frame, each carrying the same mark values.
pub fn bulk_changes(ids: &[i64], values: &MarkValues) -> Vec<BulkChange> {
    ids.iter()
        .map(|id| BulkChange {
            id: *id,
            values: values.clone(),
        })
        .collect()
}

/// Which keys a change touches; a touched key is captured even when its old
/// value was absent (JS `'stars' in values`).
fn touched(values: &MarkValues) -> Touched {
    Touched {
        stars: values.stars.is_some(),
        rejected: values.rejected.is_some(),
        picked: values.picked.is_some(),
    }
}

/// A bulk change list plus the restore values captured before the optimistic patch.
pub fn bulk_plan(frames: &[Frame], ids: &[i64], values: &MarkValues) -> Vec<BulkPlanChange> {
    let by_id: HashMap<i64, &Frame> = frames.iter().map(|frame| (frame.id, frame)).collect();
    let touched = touched(values);
    bulk_changes(ids, values)
        .into_iter()
        .map(|change| BulkPlanChange {
            restore: capture(by_id.get(&change.id).copied(), touched),
            id: change.id,
            values: change.values,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picked_values() -> MarkValues {
        MarkValues {
            picked: Some(true),
            ..MarkValues::default()
        }
    }

    #[test]
    fn one_change_per_frame_each_carrying_the_same_mark_values() {
        assert_eq!(
            bulk_changes(&[4, 7], &picked_values()),
            vec![
                BulkChange {
                    id: 4,
                    values: picked_values(),
                },
                BulkChange {
                    id: 7,
                    values: picked_values(),
                },
            ]
        );
    }

    #[test]
    fn no_selected_frames_make_no_changes() {
        assert!(bulk_changes(&[], &picked_values()).is_empty());
    }

    #[test]
    fn the_plan_captures_each_frames_own_values_before_the_patch() {
        let frames = vec![
            Frame {
                id: 4,
                manual_stars: Some(2),
                rejected: 0,
                picked: 1,
                ..Frame::default()
            },
            Frame {
                id: 7,
                manual_stars: None,
                rejected: 1,
                picked: 0,
                ..Frame::default()
            },
        ];
        let values = MarkValues {
            stars: Some(4),
            rejected: Some(false),
            picked: None,
        };
        let plan = bulk_plan(&frames, &[4, 7], &values);
        assert_eq!(
            plan,
            vec![
                BulkPlanChange {
                    id: 4,
                    values: values.clone(),
                    restore: MarkValues {
                        stars: Some(2),
                        rejected: Some(false),
                        // Un-rejecting does not clear a pick, but the coupled
                        // flag is captured either way.
                        picked: Some(true),
                    },
                },
                BulkPlanChange {
                    id: 7,
                    values: values.clone(),
                    restore: MarkValues {
                        stars: None,
                        rejected: Some(true),
                        picked: Some(false),
                    },
                },
            ]
        );
    }

    #[test]
    fn a_frame_missing_from_the_list_restores_nothing_and_no_flag() {
        let values = MarkValues {
            stars: Some(3),
            rejected: Some(true),
            picked: Some(true),
        };
        let plan = bulk_plan(&[], &[9], &values);
        assert_eq!(plan.len(), 1);
        assert_eq!(
            plan[0].restore,
            MarkValues {
                stars: None,
                rejected: Some(false),
                picked: Some(false),
            }
        );
    }

    #[test]
    fn only_the_keys_the_change_touches_are_restored_besides_the_coupled_flag() {
        let frame = Frame {
            id: 1,
            manual_stars: Some(5),
            rejected: 1,
            picked: 1,
            ..Frame::default()
        };
        let plan = bulk_plan(&[frame], &[1], &picked_values());
        // Stars stay out; rejected comes along because picking clears it.
        assert_eq!(
            plan[0].restore,
            MarkValues {
                stars: None,
                rejected: Some(true),
                picked: Some(true)
            }
        );
    }
}
