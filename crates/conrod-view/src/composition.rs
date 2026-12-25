//! Composition labels for the review payload's `comp_*` fields.
//!
//! Port of `frontend/src/lib/composition.mjs`. Nothing here is a cull: a label
//! describes how a frame sits in its frame. Cross-frame claims are relative
//! only: a stack's own median background. A frame with none of the fields
//! measured returns no labels at all, never a "not measured" one.

use crate::i18n::{tn, tx};
use crate::types::Frame;

/// One label the frame earned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompositionLabel {
    pub id: String,
    pub text: String,
    pub tone: String,
}

fn label(id: &str, text: &str, tone: &str) -> CompositionLabel {
    CompositionLabel {
        id: id.to_string(),
        text: text.to_string(),
        tone: tone.to_string(),
    }
}

/// How far off the frame's centre line a heavy side may sit and still read as balanced.
const BALANCE_DEAD: f64 = 0.15;

fn mode_text(mode: Option<&str>) -> Option<&'static str> {
    match mode {
        Some("centre") => Some(tx("Centre")),
        Some("thirds") => Some(tx("Thirds")),
        Some("phi") => Some(tx("Golden ratio")),
        _ => None,
    }
}

/// Where the subject sits on the frame's composition grid.
fn placement(frame: &Frame) -> Option<CompositionLabel> {
    let placement = frame.comp_placement?;
    if placement < 0.5 {
        return None;
    }
    let mode = mode_text(frame.comp_mode.as_deref());
    if placement >= 0.75 {
        Some(label(
            "placement",
            mode.unwrap_or(tx("Well placed")),
            "good",
        ))
    } else {
        Some(label(
            "placement",
            mode.unwrap_or(tx("Framing average")),
            "ok",
        ))
    }
}

/// Which way the frame leans; both axes inside the dead zone is the only "Balanced".
fn balance(frame: &Frame) -> Vec<CompositionLabel> {
    let x = frame.comp_balance_x;
    let y = frame.comp_balance_y;
    if let (Some(x), Some(y)) = (x, y) {
        if x.abs() <= BALANCE_DEAD && y.abs() <= BALANCE_DEAD {
            return vec![label("balance", tx("Balanced"), "good")];
        }
    }
    let mut out = Vec::new();
    if let Some(x) = x.filter(|x| x.abs() > BALANCE_DEAD) {
        out.push(label(
            "balance-x",
            if x < 0.0 {
                tx("Heavy left")
            } else {
                tx("Heavy right")
            },
            "ok",
        ));
    }
    if let Some(y) = y.filter(|y| y.abs() > BALANCE_DEAD) {
        out.push(label(
            "balance-y",
            if y < 0.0 {
                tx("Top heavy")
            } else {
                tx("Bottom heavy")
            },
            "ok",
        ));
    }
    out
}

/// A busy background is worth a warning and a clean one worth a tick.
fn clutter(frame: &Frame) -> Option<CompositionLabel> {
    let clutter = frame.comp_clutter?;
    if clutter <= 0.55 {
        return Some(label("clutter", tx("Clean background"), "good"));
    }
    if clutter >= 0.85 {
        return Some(label("clutter", tx("Busy background"), "warn"));
    }
    None
}

fn symmetry(frame: &Frame) -> Option<CompositionLabel> {
    let symmetry = frame.comp_symmetry?;
    (symmetry >= 0.7).then(|| label("symmetry", tx("Symmetric"), "good"))
}

/// One to three lines lead the eye; more than that is a tangle.
fn leading_lines(frame: &Frame) -> Option<CompositionLabel> {
    let lines = frame.comp_lines?;
    if lines < 1 {
        return None;
    }
    if lines <= 3 {
        return Some(label(
            "lines",
            &tn(
                "{n} leading line",
                "{n} leading lines",
                lines as f64,
                Some(&[("n", lines.to_string())]),
                None,
            ),
            "good",
        ));
    }
    Some(label("lines", tx("Cluttered lines"), "warn"))
}

/// Every label the frame earns, in a fixed order.
pub fn composition_labels(frame: Option<&Frame>) -> Vec<CompositionLabel> {
    let Some(frame) = frame else {
        return Vec::new();
    };
    let mut labels = Vec::new();
    labels.extend(placement(frame));
    labels.extend(balance(frame));
    labels.extend(clutter(frame));
    labels.extend(symmetry(frame));
    labels.extend(leading_lines(frame));
    labels
}

/// A stack's own background baseline, and the ids a tenth (and at least 0.05) below it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StackClutter {
    pub median: Option<f64>,
    pub cleanest_ids: Vec<i64>,
}

/// The median clutter of the frames that have a value.
pub fn stack_clutter(frames: Option<&[Frame]>) -> StackClutter {
    let list = frames.unwrap_or(&[]);
    let mut values: Vec<f64> = list.iter().filter_map(|frame| frame.comp_clutter).collect();
    values.sort_by(|a, b| a.total_cmp(b));
    if values.is_empty() {
        return StackClutter::default();
    }
    let mid = values.len() / 2;
    let median = if values.len() % 2 == 1 {
        values[mid]
    } else {
        (values[mid - 1] + values[mid]) / 2.0
    };
    if values.len() < 3 {
        return StackClutter {
            median: Some(median),
            cleanest_ids: Vec::new(),
        };
    }
    let cleanest_ids = list
        .iter()
        .filter(|frame| {
            frame
                .comp_clutter
                .is_some_and(|clutter| clutter <= median * 0.9 && clutter <= median - 0.05)
        })
        .map(|frame| frame.id)
        .collect();
    StackClutter {
        median: Some(median),
        cleanest_ids,
    }
}

/// True when a frame's background is at least a tenth calmer than its stack's median.
pub fn relative_cleaner(median: Option<f64>, clutter: Option<f64>) -> bool {
    matches!((median, clutter), (Some(median), Some(clutter)) if clutter <= median * 0.9)
}

/// The frame with the calmest measured background: `(id, clutter)`, or `None`.
pub fn pan_comparison(frames: Option<&[Frame]>) -> Option<(i64, f64)> {
    let mut best: Option<(i64, f64)> = None;
    for frame in frames.unwrap_or(&[]) {
        let Some(clutter) = frame.comp_clutter else {
            continue;
        };
        if best.is_none_or(|(_, best_clutter)| clutter < best_clutter) {
            best = Some((frame.id, clutter));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::__reset_for_tests;

    fn frame(extra: Frame) -> Frame {
        Frame { id: 1, ..extra }
    }

    fn texts(frame: &Frame) -> Vec<String> {
        composition_labels(Some(frame))
            .into_iter()
            .map(|label| format!("{} ({})", label.text, label.tone))
            .collect()
    }

    fn ids(frame: &Frame) -> Vec<String> {
        composition_labels(Some(frame))
            .into_iter()
            .map(|label| label.id)
            .collect()
    }

    #[test]
    fn a_well_framed_frame_earns_every_good_label_in_a_stable_order() {
        __reset_for_tests();
        let frame = frame(Frame {
            comp_placement: Some(0.82),
            comp_mode: Some("thirds".to_string()),
            comp_balance_x: Some(0.05),
            comp_balance_y: Some(-0.02),
            comp_clutter: Some(0.2),
            comp_symmetry: Some(0.8),
            comp_lines: Some(2),
            comp_subject_share: Some(0.31),
            ..Frame::default()
        });
        assert_eq!(
            composition_labels(Some(&frame)),
            [
                CompositionLabel {
                    id: "placement".to_string(),
                    text: "Thirds".to_string(),
                    tone: "good".to_string()
                },
                CompositionLabel {
                    id: "balance".to_string(),
                    text: "Balanced".to_string(),
                    tone: "good".to_string()
                },
                CompositionLabel {
                    id: "clutter".to_string(),
                    text: "Clean background".to_string(),
                    tone: "good".to_string()
                },
                CompositionLabel {
                    id: "symmetry".to_string(),
                    text: "Symmetric".to_string(),
                    tone: "good".to_string()
                },
                CompositionLabel {
                    id: "lines".to_string(),
                    text: "2 leading lines".to_string(),
                    tone: "good".to_string()
                },
            ]
        );
        assert_eq!(
            ids(&frame),
            ["placement", "balance", "clutter", "symmetry", "lines"]
        );
    }

    #[test]
    fn a_busy_pan_reads_as_heavy_on_both_axes_and_cluttered_with_no_placement_chip() {
        __reset_for_tests();
        let pan = frame(Frame {
            id: 2,
            comp_placement: Some(0.31),
            comp_mode: Some("phi".to_string()),
            comp_balance_x: Some(-0.4),
            comp_balance_y: Some(0.5),
            comp_clutter: Some(0.9),
            comp_symmetry: Some(0.2),
            comp_lines: Some(5),
            comp_subject_share: Some(0.12),
            ..Frame::default()
        });
        assert_eq!(
            composition_labels(Some(&pan)),
            [
                CompositionLabel {
                    id: "balance-x".to_string(),
                    text: "Heavy left".to_string(),
                    tone: "ok".to_string()
                },
                CompositionLabel {
                    id: "balance-y".to_string(),
                    text: "Bottom heavy".to_string(),
                    tone: "ok".to_string()
                },
                CompositionLabel {
                    id: "clutter".to_string(),
                    text: "Busy background".to_string(),
                    tone: "warn".to_string()
                },
                CompositionLabel {
                    id: "lines".to_string(),
                    text: "Cluttered lines".to_string(),
                    tone: "warn".to_string()
                },
            ]
        );
    }

    #[test]
    fn placement_below_0_5_says_nothing_0_55_is_ok_0_8_is_good() {
        __reset_for_tests();
        assert!(texts(&frame(Frame {
            comp_placement: Some(0.2),
            comp_mode: Some("thirds".to_string()),
            ..Frame::default()
        }))
        .is_empty());
        assert!(texts(&frame(Frame {
            comp_placement: Some(0.49),
            comp_mode: Some("thirds".to_string()),
            ..Frame::default()
        }))
        .is_empty());
        assert_eq!(
            texts(&frame(Frame {
                comp_placement: Some(0.55),
                comp_mode: Some("thirds".to_string()),
                ..Frame::default()
            })),
            ["Thirds (ok)"]
        );
        assert_eq!(
            texts(&frame(Frame {
                comp_placement: Some(0.8),
                comp_mode: Some("thirds".to_string()),
                ..Frame::default()
            })),
            ["Thirds (good)"]
        );
    }

    #[test]
    fn placement_thresholds_and_modes_0_75_and_0_5_are_inside_their_band() {
        __reset_for_tests();
        assert_eq!(
            texts(&frame(Frame {
                comp_placement: Some(0.75),
                comp_mode: Some("centre".to_string()),
                ..Frame::default()
            })),
            ["Centre (good)"]
        );
        assert_eq!(
            texts(&frame(Frame {
                comp_placement: Some(0.74),
                comp_mode: Some("centre".to_string()),
                ..Frame::default()
            })),
            ["Centre (ok)"]
        );
        assert_eq!(
            texts(&frame(Frame {
                comp_placement: Some(0.5),
                comp_mode: Some("phi".to_string()),
                ..Frame::default()
            })),
            ["Golden ratio (ok)"]
        );
        assert!(texts(&frame(Frame {
            comp_placement: Some(0.49),
            comp_mode: Some("phi".to_string()),
            ..Frame::default()
        }))
        .is_empty());
        assert_eq!(
            texts(&frame(Frame {
                comp_placement: Some(0.9),
                ..Frame::default()
            })),
            ["Well placed (good)"]
        );
        assert_eq!(
            texts(&frame(Frame {
                comp_placement: Some(0.5),
                ..Frame::default()
            })),
            ["Framing average (ok)"]
        );
        assert!(texts(&frame(Frame {
            comp_mode: Some("thirds".to_string()),
            ..Frame::default()
        }))
        .is_empty());
    }

    #[test]
    fn balance_both_axes_inside_0_15_is_balanced_and_a_leaning_axis_names_its_side() {
        __reset_for_tests();
        assert_eq!(
            ids(&frame(Frame {
                comp_balance_x: Some(0.15),
                comp_balance_y: Some(-0.15),
                ..Frame::default()
            })),
            ["balance"]
        );
        assert_eq!(
            texts(&frame(Frame {
                comp_balance_x: Some(0.16),
                ..Frame::default()
            })),
            ["Heavy right (ok)"]
        );
        assert_eq!(
            texts(&frame(Frame {
                comp_balance_x: Some(-0.2),
                comp_balance_y: Some(0.3),
                ..Frame::default()
            })),
            ["Heavy left (ok)", "Bottom heavy (ok)"]
        );
        assert_eq!(
            texts(&frame(Frame {
                comp_balance_y: Some(-0.9),
                ..Frame::default()
            })),
            ["Top heavy (ok)"]
        );
        assert!(texts(&frame(Frame {
            comp_balance_x: Some(0.1),
            ..Frame::default()
        }))
        .is_empty());
    }

    #[test]
    fn clutter_0_55_is_clean_0_85_is_busy_and_the_crowded_middle_earns_no_chip() {
        __reset_for_tests();
        assert_eq!(
            texts(&frame(Frame {
                comp_clutter: Some(0.55),
                ..Frame::default()
            })),
            ["Clean background (good)"]
        );
        assert!(texts(&frame(Frame {
            comp_clutter: Some(0.56),
            ..Frame::default()
        }))
        .is_empty());
        assert!(texts(&frame(Frame {
            comp_clutter: Some(0.84),
            ..Frame::default()
        }))
        .is_empty());
        assert_eq!(
            texts(&frame(Frame {
                comp_clutter: Some(0.85),
                ..Frame::default()
            })),
            ["Busy background (warn)"]
        );
    }

    #[test]
    fn symmetry_needs_0_7_and_leading_lines_count_one_to_three_and_warn_above_three() {
        __reset_for_tests();
        assert!(texts(&frame(Frame {
            comp_symmetry: Some(0.69),
            ..Frame::default()
        }))
        .is_empty());
        assert_eq!(
            texts(&frame(Frame {
                comp_symmetry: Some(0.7),
                ..Frame::default()
            })),
            ["Symmetric (good)"]
        );
        assert!(texts(&frame(Frame {
            comp_lines: Some(0),
            ..Frame::default()
        }))
        .is_empty());
        assert_eq!(
            texts(&frame(Frame {
                comp_lines: Some(1),
                ..Frame::default()
            })),
            ["1 leading line (good)"]
        );
        assert_eq!(
            texts(&frame(Frame {
                comp_lines: Some(2),
                ..Frame::default()
            })),
            ["2 leading lines (good)"]
        );
        assert_eq!(
            texts(&frame(Frame {
                comp_lines: Some(3),
                ..Frame::default()
            })),
            ["3 leading lines (good)"]
        );
        assert_eq!(
            texts(&frame(Frame {
                comp_lines: Some(4),
                ..Frame::default()
            })),
            ["Cluttered lines (warn)"]
        );
        assert_eq!(
            texts(&frame(Frame {
                comp_lines: Some(7),
                ..Frame::default()
            })),
            ["Cluttered lines (warn)"]
        );
    }

    #[test]
    fn nothing_measured_means_no_labels_at_all_and_nulls_are_the_same_as_absent() {
        __reset_for_tests();
        assert!(composition_labels(Some(&frame(Frame::default()))).is_empty());
        assert!(composition_labels(Some(&frame(Frame {
            comp_placement: None,
            comp_mode: None,
            comp_balance_x: None,
            comp_balance_y: None,
            comp_symmetry: None,
            comp_clutter: None,
            comp_lines: None,
            comp_subject_share: None,
            ..Frame::default()
        })))
        .is_empty());
        assert!(composition_labels(None).is_empty());
    }

    #[test]
    fn pan_comparison_picks_the_lowest_measured_clutter_and_ignores_unmeasured_frames() {
        __reset_for_tests();
        let frames = [
            Frame {
                id: 11,
                comp_clutter: Some(0.62),
                ..Frame::default()
            },
            Frame {
                id: 12,
                comp_clutter: None,
                ..Frame::default()
            },
            Frame {
                id: 13,
                comp_clutter: Some(0.24),
                ..Frame::default()
            },
            Frame {
                id: 14,
                comp_clutter: Some(0.41),
                ..Frame::default()
            },
        ];
        assert_eq!(pan_comparison(Some(&frames)), Some((13, 0.24)));
        assert_eq!(
            pan_comparison(Some(&[
                Frame {
                    id: 1,
                    comp_clutter: None,
                    ..Frame::default()
                },
                Frame {
                    id: 2,
                    comp_clutter: None,
                    ..Frame::default()
                },
            ])),
            None
        );
        assert_eq!(pan_comparison(Some(&[])), None);
        // Ties keep the earlier frame, so the marker does not jump between identical pans.
        assert_eq!(
            pan_comparison(Some(&[
                Frame {
                    id: 1,
                    comp_clutter: Some(0.3),
                    ..Frame::default()
                },
                Frame {
                    id: 2,
                    comp_clutter: Some(0.3),
                    ..Frame::default()
                },
            ])),
            Some((1, 0.3))
        );
    }

    #[test]
    fn a_stack_is_judged_against_its_own_median_so_only_the_calm_pan_is_marked() {
        __reset_for_tests();
        let stack = [
            Frame {
                id: 1,
                comp_clutter: Some(0.9),
                ..Frame::default()
            },
            Frame {
                id: 2,
                comp_clutter: Some(0.92),
                ..Frame::default()
            },
            Frame {
                id: 3,
                comp_clutter: Some(0.6),
                ..Frame::default()
            },
        ];
        let result = stack_clutter(Some(&stack));
        assert_eq!(result.median, Some(0.9));
        assert_eq!(result.cleanest_ids, [3]);
        assert!(!relative_cleaner(result.median, Some(0.9)));
        assert!(relative_cleaner(result.median, Some(0.6)));
        assert!(!relative_cleaner(None, Some(0.1)));
        assert!(!relative_cleaner(Some(0.9), None));
    }

    #[test]
    fn fewer_than_three_measured_frames_has_a_median_but_no_cleanest_marker() {
        __reset_for_tests();
        assert_eq!(
            stack_clutter(Some(&[
                Frame {
                    id: 1,
                    comp_clutter: Some(0.6),
                    ..Frame::default()
                },
                Frame {
                    id: 2,
                    comp_clutter: Some(0.9),
                    ..Frame::default()
                },
            ])),
            StackClutter {
                median: Some(0.75),
                cleanest_ids: Vec::new()
            }
        );
        assert_eq!(
            stack_clutter(Some(&[Frame {
                id: 1,
                comp_clutter: Some(0.6),
                ..Frame::default()
            }])),
            StackClutter {
                median: Some(0.6),
                cleanest_ids: Vec::new()
            }
        );
        assert_eq!(stack_clutter(Some(&[])), StackClutter::default());
        assert_eq!(
            stack_clutter(Some(&[
                Frame {
                    id: 1,
                    comp_clutter: None,
                    ..Frame::default()
                },
                Frame {
                    id: 2,
                    comp_clutter: None,
                    ..Frame::default()
                },
            ])),
            StackClutter::default()
        );
        let two = stack_clutter(Some(&[
            Frame {
                id: 1,
                comp_clutter: Some(0.6),
                ..Frame::default()
            },
            Frame {
                id: 2,
                comp_clutter: Some(0.9),
                ..Frame::default()
            },
        ]));
        assert!(two.cleanest_ids.is_empty());
        assert!(relative_cleaner(two.median, Some(0.6)));
        assert!(!relative_cleaner(two.median, Some(0.9)));
    }

    #[test]
    fn the_cleanest_band_needs_a_real_gap_a_tenth_of_the_median_and_at_least_0_05_below() {
        __reset_for_tests();
        assert!(stack_clutter(Some(&[
            Frame {
                id: 1,
                comp_clutter: Some(0.26),
                ..Frame::default()
            },
            Frame {
                id: 2,
                comp_clutter: Some(0.3),
                ..Frame::default()
            },
            Frame {
                id: 3,
                comp_clutter: Some(0.34),
                ..Frame::default()
            },
        ]))
        .cleanest_ids
        .is_empty());
        assert_eq!(
            stack_clutter(Some(&[
                Frame {
                    id: 1,
                    comp_clutter: Some(0.2),
                    ..Frame::default()
                },
                Frame {
                    id: 2,
                    comp_clutter: Some(0.4),
                    ..Frame::default()
                },
                Frame {
                    id: 3,
                    comp_clutter: Some(0.6),
                    ..Frame::default()
                },
                Frame {
                    id: 4,
                    comp_clutter: Some(0.8),
                    ..Frame::default()
                },
            ])),
            StackClutter {
                median: Some(0.5),
                cleanest_ids: vec![1, 2]
            }
        );
    }
}
