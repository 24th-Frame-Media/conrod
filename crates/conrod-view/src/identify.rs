//! Which subjects identification reads (the suggested keeper of each burst, or
//! everything) and the counts behind its labels.
//!
//! Port of `frontend/src/lib/identify.mjs`.
//!
//! The JS reads `subjectExcluded` from `review.mjs` (lane P2). `review.rs` has
//! not landed, so the same predicate lives here privately; when it does, this
//! copy should be replaced by `crate::review::subject_excluded`.

use std::collections::{HashMap, HashSet};

use crate::i18n::{fmt_number, t, tn};
use crate::review_types::{ReviewDetection, ReviewFrame};

pub const IDENTIFY_SCOPES: [&str; 2] = ["keepers", "everything"];
pub const DEFAULT_IDENTIFY_SCOPE: &str = "keepers";

/// One choice in the scope pickers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdentifyScopeOption {
    pub id: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
}

/// The two choices, in the order the pickers list them: the same words in the
/// shoot settings, the import sheet and the toolbar.
pub const IDENTIFY_SCOPE_OPTIONS: [IdentifyScopeOption; 2] = [
    IdentifyScopeOption {
        id: "keepers",
        label: "Keepers (suggested)",
        hint: "The keeper you picked, or the suggested keeper of each burst.",
    },
    IdentifyScopeOption {
        id: "everything",
        label: "Everything",
        hint: "Every subject, including frames you have not kept.",
    },
];

/// Whatever was stored (or nothing) becomes a scope the rest of the UI can
/// switch on.
pub fn identify_scope_of(value: Option<&str>) -> &'static str {
    match value {
        Some("keepers") => "keepers",
        Some("everything") => "everything",
        _ => DEFAULT_IDENTIFY_SCOPE,
    }
}

/// The picker's words for a scope; an unknown value reads as the default.
pub fn identify_scope_label(value: Option<&str>) -> String {
    let scope = identify_scope_of(value);
    let label = IDENTIFY_SCOPE_OPTIONS
        .iter()
        .find(|option| option.id == scope)
        .map(|option| option.label)
        .unwrap_or(IDENTIFY_SCOPE_OPTIONS[0].label);
    t(label, None, None)
}

/// `Identify keepers (n)` or `Identify everything (n)`. The workflow mode has no
/// say here: it decides whether identification exists at all, the scope decides
/// what it reads.
pub fn identify_action_label(value: Option<&str>, n: f64) -> String {
    let count = if n.is_finite() { n } else { 0.0 };
    let scope = if identify_scope_of(value) == "everything" {
        t("Identify everything", None, None)
    } else {
        t("Identify keepers", None, None)
    };
    t(
        "{scope} ({count})",
        Some(&[("scope", scope), ("count", fmt_number(count))]),
        None,
    )
}

fn detections<'a>(
    facts: Option<&'a HashMap<i64, Vec<ReviewDetection>>>,
    frame_id: i64,
) -> &'a [ReviewDetection] {
    facts
        .and_then(|facts| facts.get(&frame_id))
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn is_vehicle(detection: &ReviewDetection) -> bool {
    detection.region_type.as_deref().unwrap_or("vehicle") == "vehicle"
}

fn is_read(detection: &ReviewDetection) -> bool {
    detection.read_at.is_some()
}

fn is_bystander(detection: &ReviewDetection) -> bool {
    detection.bystander.unwrap_or(0) != 0
}

/// The cull's own exclusion, in the words of `review.mjs`: a rejected frame or
/// subject, a bystander, or an automatic cull nobody starred.
pub fn subject_excluded(frame: &ReviewFrame, detection: &ReviewDetection) -> bool {
    frame.rejected != 0
        || detection.rejected != 0
        || is_bystander(detection)
        || (detection.cull_reason.is_some()
            && detection.stars.is_none()
            && frame.manual_stars.is_none())
}

/// How many subjects identification would read on the album's effective
/// keepers.
///
/// `keepers` is `rv.keepers` (`keeperIds` -> `keepersOf`): the photographer's
/// manual pick when a burst has one, the engine's suggestion (`burst_pick` on
/// the detection or its frame) otherwise. A manual pick therefore counts and
/// the suggestion it replaced does not, and a hand star that lost the pick
/// counts nothing. Only unread vehicle rows on a keeper frame count, and rows
/// the cull excluded (rejected, bystander, an automatic cull nobody starred)
/// are skipped like the engine's query.
pub fn keeper_count(
    frames: &[ReviewFrame],
    facts: Option<&HashMap<i64, Vec<ReviewDetection>>>,
    keepers: &HashSet<i64>,
) -> i64 {
    let mut count = 0;
    for frame in frames {
        if !keepers.contains(&frame.id) {
            continue;
        }
        for detection in detections(facts, frame.id) {
            if is_read(detection) || subject_excluded(frame, detection) {
                continue;
            }
            if is_vehicle(detection) {
                count += 1;
            }
        }
    }
    count
}

/// Every subject the everything scope could still read: unread vehicle rows,
/// bystanders skipped, automatic culls and manual rejects included. The engine
/// filters the final rows; this is only the label's count.
pub fn everything_count(
    frames: &[ReviewFrame],
    facts: Option<&HashMap<i64, Vec<ReviewDetection>>>,
) -> i64 {
    let mut count = 0;
    for frame in frames {
        for detection in detections(facts, frame.id) {
            if is_read(detection) || is_bystander(detection) {
                continue;
            }
            if is_vehicle(detection) {
                count += 1;
            }
        }
    }
    count
}

/// True when Identify has read at least one subject here: the album has been
/// identified.
pub fn has_readings(
    frames: &[ReviewFrame],
    facts: Option<&HashMap<i64, Vec<ReviewDetection>>>,
) -> bool {
    frames
        .iter()
        .any(|frame| detections(facts, frame.id).iter().any(is_read))
}

/// The primary action once the album has a reading: it only reads what nobody
/// has read. "Unread", not "new": a keeper that moved to a frame Identify never
/// saw counts here too, though no car was added.
pub fn identify_new_label(n: f64) -> String {
    let count = if n.is_finite() { n } else { 0.0 };
    t(
        "Identify {count} unread {subjects}",
        Some(&[
            ("count", fmt_number(count)),
            ("subjects", tn("car", "cars", count, None, None)),
        ]),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(id: i64) -> ReviewFrame {
        ReviewFrame {
            id,
            ..Default::default()
        }
    }

    fn det() -> ReviewDetection {
        ReviewDetection {
            cls: Some("car".into()),
            region_type: Some("vehicle".into()),
            ..Default::default()
        }
    }

    /// The review payload's facts map, cut down to what the keeper set and the
    /// counts read.
    fn facts_of(
        frames: &[ReviewFrame],
        rows: &[(i64, Vec<ReviewDetection>)],
    ) -> HashMap<i64, Vec<ReviewDetection>> {
        frames
            .iter()
            .map(|frame| {
                let detections = rows
                    .iter()
                    .find(|(id, _)| *id == frame.id)
                    .map(|(_, detections)| detections.clone())
                    .unwrap_or_default();
                (frame.id, detections)
            })
            .collect()
    }

    #[test]
    fn the_default_scope_is_keepers_and_an_unknown_value_falls_back_to_it() {
        assert_eq!(DEFAULT_IDENTIFY_SCOPE, "keepers");
        assert_eq!(IDENTIFY_SCOPES, ["keepers", "everything"]);
        assert_eq!(identify_scope_of(Some("keepers")), "keepers");
        assert_eq!(identify_scope_of(Some("everything")), "everything");
        assert_eq!(identify_scope_of(None), "keepers");
        assert_eq!(identify_scope_of(Some("")), "keepers");
        assert_eq!(identify_scope_of(Some("picked")), "keepers");
        assert_eq!(
            identify_scope_of(Some("Everything")),
            "keepers",
            "the stored word is lower case"
        );
    }

    #[test]
    fn the_two_scopes_are_the_same_two_choices_with_their_hint() {
        assert_eq!(
            IDENTIFY_SCOPE_OPTIONS
                .iter()
                .map(|option| option.id)
                .collect::<Vec<_>>(),
            ["keepers", "everything"]
        );
        assert_eq!(
            IDENTIFY_SCOPE_OPTIONS
                .iter()
                .map(|option| option.label)
                .collect::<Vec<_>>(),
            ["Keepers (suggested)", "Everything"]
        );
        assert_eq!(
            IDENTIFY_SCOPE_OPTIONS[0].hint,
            "The keeper you picked, or the suggested keeper of each burst."
        );
        assert_eq!(
            IDENTIFY_SCOPE_OPTIONS[1].hint,
            "Every subject, including frames you have not kept."
        );
        assert_eq!(identify_scope_label(Some("everything")), "Everything");
        assert_eq!(
            identify_scope_label(Some("nonsense")),
            "Keepers (suggested)"
        );
    }

    #[test]
    fn the_action_is_named_for_the_scope_never_for_the_workflow_mode() {
        assert_eq!(
            identify_action_label(Some("keepers"), 12.0),
            "Identify keepers (12)"
        );
        assert_eq!(
            identify_action_label(Some("everything"), 12.0),
            "Identify everything (12)"
        );
        assert_eq!(
            identify_action_label(None, 3.0),
            "Identify keepers (3)",
            "an unknown value is the default"
        );
        assert_eq!(
            identify_action_label(Some("everything"), 1200.0),
            "Identify everything (1,200)"
        );
        assert_eq!(
            identify_action_label(Some("keepers"), f64::NAN),
            "Identify keepers (0)"
        );
    }

    #[test]
    fn the_suggested_keeper_of_a_burst_is_counted_a_hand_star_alone_is_not() {
        let frames = vec![
            frame(1),
            ReviewFrame {
                manual_stars: Some(4),
                ..frame(2)
            },
            frame(3),
        ];
        let facts = facts_of(
            &frames,
            &[
                (
                    1,
                    vec![ReviewDetection {
                        burst_pick: Some(1),
                        ..det()
                    }],
                ),
                (
                    2,
                    vec![ReviewDetection {
                        stars: Some(4),
                        ..det()
                    }],
                ),
                (3, vec![det()]),
            ],
        );
        // keeperIds (lane P2's `stacks.rs`) picks frame 1; that is the set this
        // count is given.
        let keepers: HashSet<i64> = [1].into_iter().collect();
        assert_eq!(
            keeper_count(&frames, Some(&facts), &keepers),
            1,
            "the starred frame is not the effective keeper"
        );
    }

    #[test]
    fn a_manual_pick_overrides_the_suggestion_the_picked_frame_counts_the_suggested_one_does_not() {
        let frames = vec![
            ReviewFrame {
                burst_key: Some(1),
                ..frame(1)
            },
            ReviewFrame {
                burst_key: Some(1),
                picked: 1,
                ..frame(2)
            },
        ];
        let facts = facts_of(
            &frames,
            &[
                (
                    1,
                    vec![ReviewDetection {
                        burst_pick: Some(1),
                        ..det()
                    }],
                ),
                (2, vec![det(), det()]),
            ],
        );
        let keepers: HashSet<i64> = [2].into_iter().collect();
        assert_eq!(
            keeper_count(&frames, Some(&facts), &keepers),
            2,
            "every subject on the picked frame counts"
        );
        assert_eq!(
            keeper_count(&frames[..1], Some(&facts), &keepers),
            0,
            "the suggested frame it replaced is not read"
        );
    }

    #[test]
    fn a_frame_level_pick_keeps_its_whole_frame_a_subject_less_frame_has_nothing_to_read() {
        let frames = vec![
            ReviewFrame {
                burst_key: Some(1),
                burst_pick: Some(1),
                ..frame(1)
            },
            ReviewFrame {
                burst_key: Some(2),
                ..frame(2)
            },
        ];
        let facts = facts_of(&frames, &[(1, vec![det(), det()]), (2, Vec::new())]);
        let keepers: HashSet<i64> = [1].into_iter().collect();
        assert_eq!(
            keeper_count(&frames, Some(&facts), &keepers),
            2,
            "both subjects of the picked frame"
        );
    }

    #[test]
    fn a_read_or_excluded_subject_on_a_keeper_frame_is_not_pending() {
        let frames = vec![
            frame(1),
            ReviewFrame {
                rejected: 1,
                ..frame(2)
            },
        ];
        let facts = facts_of(
            &frames,
            &[
                (
                    1,
                    vec![
                        ReviewDetection {
                            burst_pick: Some(1),
                            ..det()
                        },
                        ReviewDetection {
                            burst_pick: Some(1),
                            read_at: Some(1.0),
                            ..det()
                        },
                        ReviewDetection {
                            burst_pick: Some(1),
                            bystander: Some(1),
                            ..det()
                        },
                        ReviewDetection {
                            burst_pick: Some(1),
                            rejected: 1,
                            ..det()
                        },
                        ReviewDetection {
                            burst_pick: Some(1),
                            cull_reason: Some("blurred".into()),
                            ..det()
                        },
                    ],
                ),
                (
                    2,
                    vec![ReviewDetection {
                        burst_pick: Some(1),
                        ..det()
                    }],
                ),
            ],
        );
        let keepers: HashSet<i64> = [1].into_iter().collect();
        assert_eq!(keeper_count(&frames, Some(&facts), &keepers), 1);
    }

    #[test]
    fn a_frame_whose_whole_burst_was_soft_has_no_keeper_to_read() {
        let frames = vec![ReviewFrame {
            burst_pick: Some(1),
            ..frame(1)
        }];
        let facts = facts_of(
            &frames,
            &[(
                1,
                vec![ReviewDetection {
                    cull_reason: Some("blurred".into()),
                    ..det()
                }],
            )],
        );
        let keepers: HashSet<i64> = [1].into_iter().collect();
        assert_eq!(keeper_count(&frames, Some(&facts), &keepers), 0);
    }

    #[test]
    fn everything_counts_every_unread_vehicle_subject_culls_and_rejects_included() {
        let frames = vec![
            frame(1),
            ReviewFrame {
                rejected: 1,
                ..frame(2)
            },
        ];
        let facts = facts_of(
            &frames,
            &[
                (
                    1,
                    vec![
                        det(),
                        ReviewDetection {
                            cull_reason: Some("blurred".into()),
                            ..det()
                        },
                        ReviewDetection {
                            read_at: Some(1.0),
                            ..det()
                        },
                        ReviewDetection {
                            bystander: Some(1),
                            ..det()
                        },
                        ReviewDetection {
                            region_type: Some("person".into()),
                            ..det()
                        },
                    ],
                ),
                (
                    2,
                    vec![
                        ReviewDetection {
                            rejected: 1,
                            ..det()
                        },
                        ReviewDetection {
                            region_type: None,
                            ..det()
                        },
                        ReviewDetection {
                            region_type: Some("animal".into()),
                            ..det()
                        },
                    ],
                ),
            ],
        );
        assert_eq!(everything_count(&frames, Some(&facts)), 4);
    }

    #[test]
    fn the_two_scopes_differ_on_a_culled_keeper_keepers_skips_it_everything_reads_it() {
        let frames = vec![frame(1), frame(2)];
        let facts = facts_of(
            &frames,
            &[
                (
                    1,
                    vec![ReviewDetection {
                        burst_pick: Some(1),
                        cull_reason: Some("blurred".into()),
                        ..det()
                    }],
                ),
                (2, vec![det()]),
            ],
        );
        let keepers: HashSet<i64> = [1].into_iter().collect();
        assert_eq!(keeper_count(&frames, Some(&facts), &keepers), 0);
        assert_eq!(everything_count(&frames, Some(&facts)), 2);
    }

    #[test]
    fn everything_ignores_the_keeper_flags_so_it_is_never_smaller_than_the_keeper_set() {
        let frames = vec![
            ReviewFrame {
                burst_pick: Some(1),
                ..frame(1)
            },
            frame(2),
        ];
        let facts = facts_of(
            &frames,
            &[
                (
                    1,
                    vec![
                        ReviewDetection {
                            burst_pick: Some(1),
                            ..det()
                        },
                        det(),
                    ],
                ),
                (2, vec![det()]),
            ],
        );
        let keepers: HashSet<i64> = [1].into_iter().collect();
        assert_eq!(keeper_count(&frames, Some(&facts), &keepers), 2);
        assert_eq!(everything_count(&frames, Some(&facts)), 3);
    }

    #[test]
    fn an_explicit_keeper_set_overrides_the_suggestion_every_unreviewed_subject_on_those_frames_counts(
    ) {
        let frames = vec![
            frame(1),
            ReviewFrame {
                picked: 1,
                ..frame(2)
            },
        ];
        let facts = facts_of(
            &frames,
            &[
                (
                    1,
                    vec![ReviewDetection {
                        burst_pick: Some(1),
                        ..det()
                    }],
                ),
                (2, vec![det(), det()]),
            ],
        );
        assert_eq!(
            keeper_count(&frames, Some(&facts), &[1].into_iter().collect()),
            1,
            "the suggested frame only"
        );
        assert_eq!(
            keeper_count(&frames, Some(&facts), &[2].into_iter().collect()),
            2,
            "a caller-supplied set reads all of frame 2"
        );
    }

    #[test]
    fn an_identified_album_with_new_subjects_stays_identified_and_reads_only_the_new_cars() {
        let frames = vec![frame(1), frame(2)];
        let facts = facts_of(
            &frames,
            &[
                (
                    1,
                    vec![ReviewDetection {
                        burst_pick: Some(1),
                        read_at: Some(1_700_000_000.0),
                        reviewed: 1,
                        ..det()
                    }],
                ),
                (
                    2,
                    vec![
                        ReviewDetection {
                            burst_pick: Some(1),
                            ..det()
                        },
                        ReviewDetection {
                            burst_pick: Some(1),
                            ..det()
                        },
                    ],
                ),
            ],
        );
        let keepers: HashSet<i64> = [2].into_iter().collect();
        assert!(
            has_readings(&frames, Some(&facts)),
            "accepting the album does not unidentify it"
        );
        assert_eq!(
            keeper_count(&frames, Some(&facts), &keepers),
            2,
            "only the new subjects are pending"
        );
        assert_eq!(
            identify_new_label(keeper_count(&frames, Some(&facts), &keepers) as f64),
            "Identify 2 unread cars"
        );
    }

    #[test]
    fn an_empty_album_counts_zero_in_either_scope() {
        assert_eq!(keeper_count(&[], None, &HashSet::new()), 0);
        assert_eq!(everything_count(&[], None), 0);
    }

    #[test]
    fn an_album_whose_every_subject_is_read_is_identified_and_asks_for_nothing() {
        let frames = vec![
            frame(1),
            ReviewFrame {
                burst_key: Some(1),
                ..frame(2)
            },
        ];
        let facts = facts_of(
            &frames,
            &[
                (
                    1,
                    vec![ReviewDetection {
                        burst_pick: Some(1),
                        read_at: Some(1_700_000_000.0),
                        ..det()
                    }],
                ),
                (
                    2,
                    vec![ReviewDetection {
                        burst_pick: Some(1),
                        read_at: Some(1_700_000_001.0),
                        reviewed: 1,
                        ..det()
                    }],
                ),
            ],
        );
        let keepers: HashSet<i64> = [1, 2].into_iter().collect();
        assert!(has_readings(&frames, Some(&facts)));
        assert_eq!(
            keeper_count(&frames, Some(&facts), &keepers),
            0,
            "no keeper subject is pending"
        );
        assert_eq!(
            everything_count(&frames, Some(&facts)),
            0,
            "no subject at all is pending"
        );
        // Review's own verdict: nothing eligible plus detections present =
        // identified, so the "identify again" banner (which needs eligible > 0)
        // never shows.
        let identified = keeper_count(&frames, Some(&facts), &keepers) == 0 && !frames.is_empty();
        assert!(identified);
    }

    #[test]
    fn new_cars_on_an_identified_album_are_the_only_prompt_and_skip_leaves_the_old_readings() {
        let frames = vec![frame(1), frame(2)];
        let facts = facts_of(
            &frames,
            &[
                (
                    1,
                    vec![ReviewDetection {
                        burst_pick: Some(1),
                        read_at: Some(1_700_000_000.0),
                        ..det()
                    }],
                ),
                (
                    2,
                    vec![
                        ReviewDetection {
                            burst_pick: Some(1),
                            ..det()
                        },
                        ReviewDetection {
                            burst_pick: Some(1),
                            ..det()
                        },
                    ],
                ),
            ],
        );
        let keepers: HashSet<i64> = [1, 2].into_iter().collect();
        let eligible = keeper_count(&frames, Some(&facts), &keepers);

        assert_eq!(eligible, 2);
        assert_eq!(
            identify_new_label(eligible as f64),
            "Identify 2 unread cars"
        );
        assert!(
            has_readings(&frames, Some(&facts)),
            "the album stays identified"
        );
        // Skip accepts the new cars as they stand without re-reading the old
        // one: the old reading is untouched and the new ones simply count as
        // read.
        let skipped = facts_of(
            &frames,
            &[
                (
                    1,
                    vec![ReviewDetection {
                        burst_pick: Some(1),
                        read_at: Some(1_700_000_000.0),
                        attributes: Some("{\"make\":\"BMW\"}".into()),
                        ..det()
                    }],
                ),
                (
                    2,
                    vec![
                        ReviewDetection {
                            burst_pick: Some(1),
                            read_at: Some(1_700_000_002.0),
                            ..det()
                        },
                        ReviewDetection {
                            burst_pick: Some(1),
                            read_at: Some(1_700_000_002.0),
                            ..det()
                        },
                    ],
                ),
            ],
        );
        assert_eq!(
            keeper_count(&frames, Some(&skipped), &keepers),
            0,
            "after Skip nothing is pending"
        );
        assert_eq!(
            skipped[&1][0].attributes.as_deref(),
            Some("{\"make\":\"BMW\"}"),
            "the old reading survives"
        );
    }
}
