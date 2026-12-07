//! The export sheet's numbers.
//!
//! Port of `frontend/src/lib/export.mjs`.

use std::collections::HashSet;

use crate::i18n::{fmt_number, t};
use crate::types::Frame;

/// What the album holds, counted once.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExportSummary {
    pub total: i64,
    pub keepers: i64,
    pub rejected: i64,
    pub undecided: i64,
}

/// Count keepers, rejects and the rest; a keeper that was also rejected is a keeper.
pub fn export_summary(
    frames: Option<&[Frame]>,
    keeper_ids: Option<&HashSet<i64>>,
) -> ExportSummary {
    let list = frames.unwrap_or(&[]);
    let mut summary = ExportSummary::default();
    for frame in list {
        if keeper_ids.is_some_and(|keepers| keepers.contains(&frame.id)) {
            summary.keepers += 1;
        } else if frame.rejected != 0 {
            summary.rejected += 1;
        } else {
            summary.undecided += 1;
        }
    }
    summary.total = list.len() as i64;
    summary
}

/// The line above the buttons: what actually lands in the files.
pub fn export_line(summary: &ExportSummary) -> String {
    let n = |value: i64| fmt_number(value as f64);
    t(
        "{photos} photos · {keepers} keepers · {rejected} rejected · {undecided} undecided",
        Some(&[
            ("photos", n(summary.total)),
            ("keepers", n(summary.keepers)),
            ("rejected", n(summary.rejected)),
            ("undecided", n(summary.undecided)),
        ]),
        None,
    )
}

/// What the writer actually does with each kind of frame, in one line.
pub fn export_rule() -> String {
    t(
        "Keepers get their stars and a Pick. Rejected frames are marked Reject. Undecided frames keep their measured stars and colour label.",
        None,
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::__reset_for_tests;

    fn f(id: i64, rejected: i64) -> Frame {
        Frame {
            id,
            rejected,
            ..Frame::default()
        }
    }

    fn frames() -> Vec<Frame> {
        vec![f(1, 0), f(2, 0), f(3, 1), f(4, 0)]
    }

    #[test]
    fn export_summary_counts_keepers_rejects_and_the_rest() {
        __reset_for_tests();
        let summary = export_summary(Some(&frames()), Some(&HashSet::from([1, 4])));
        assert_eq!(
            summary,
            ExportSummary {
                total: 4,
                keepers: 2,
                rejected: 1,
                undecided: 1
            }
        );
    }

    #[test]
    fn a_keeper_that_was_also_rejected_counts_as_a_keeper_and_nothing_is_counted_twice() {
        __reset_for_tests();
        let summary = export_summary(Some(&frames()), Some(&HashSet::from([3])));
        assert_eq!(
            summary.keepers + summary.rejected + summary.undecided,
            summary.total
        );
        assert_eq!(
            summary,
            ExportSummary {
                total: 4,
                keepers: 1,
                rejected: 0,
                undecided: 3
            }
        );
    }

    #[test]
    fn empty_and_missing_input_are_safe() {
        __reset_for_tests();
        assert_eq!(export_summary(Some(&[]), None), ExportSummary::default());
        assert_eq!(export_summary(None, None), ExportSummary::default());
        assert!(export_line(&ExportSummary {
            total: 3061,
            keepers: 1173,
            rejected: 0,
            undecided: 1888,
        })
        .contains("3,061 photos · 1,173 keepers"));
    }

    #[test]
    fn the_sheet_says_what_happens_to_undecided_frames() {
        __reset_for_tests();
        assert!(export_rule().contains("Undecided frames keep their measured stars"));
        assert!(!export_rule().contains("skipped"));
    }
}
