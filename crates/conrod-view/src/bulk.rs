//! The change list a bulk bar action sends for the frames the user selected.
//!
//! Port of `frontend/src/lib/bulk.mjs`. One change per frame, each carrying the
//! same mark values, plus the restore values captured before the optimistic
//! patch so one Ctrl+Z brings the whole batch back.

use crate::undo::MarkValues;

/// One frame's change: the values to write, and the frame they belong to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BulkChange {
    pub id: i64,
    pub values: MarkValues,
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
}
