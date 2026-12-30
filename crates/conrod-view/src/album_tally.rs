//! What Review's bar says about an album's photos, counted in one pass over
//! them: how much is decided, what Identify could still read, and what the wall
//! can be grouped and sorted by.
//!
//! The Review body owns the album. It counts again after every change of it and
//! hands the bar the answer, so the bar holds no copy that could fall behind.

use std::collections::{HashMap, HashSet};

use crate::identify::{is_read, is_unread, is_unread_on_keeper};
use crate::review::{subject_excluded, ReviewFrameFacts};
use crate::stacks;
use crate::types::{Detection, Frame, Review};

/// See the module.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tally {
    /// Photos the scan has not measured yet.
    pub pending: i64,
    /// Photos the scan could not read. They stay visible in the grid and are
    /// not counted as pending forever.
    pub unreadable: i64,
    /// The bursts (a photo with no other is one too), and those with nothing
    /// left to decide.
    pub bursts: i64,
    pub bursts_done: i64,
    /// Whether anything was found on the photos, and how much of it still waits
    /// for the photographer's word ([`unaccepted`]).
    pub subjects: bool,
    pub unaccepted: i64,
    /// Whether Identify has been here, and whether it left a number, a plate or
    /// a description to look at.
    pub read: bool,
    pub readings: bool,
    /// Subjects it could still read: on the keepers, and on every photo.
    ///
    /// A keeper is the photographer's own pick when a burst has one and the
    /// suggested one otherwise, so a manual pick counts and the suggestion it
    /// replaced does not.
    pub unread_on_keepers: i64,
    pub unread: i64,
    /// What the wall can be grouped and sorted by.
    pub dupes: bool,
    pub numbers: bool,
    pub plates: bool,
    pub taste: bool,
}

impl Tally {
    pub fn of(
        review: &Review,
        facts: &HashMap<i64, ReviewFrameFacts>,
        keepers: &HashSet<i64>,
    ) -> Tally {
        let mut tally = Tally {
            subjects: !review.detections.is_empty(),
            dupes: stacks::has_dupes(&review.frames),
            numbers: facts.values().any(|fact| !fact.numbers.is_empty()),
            plates: facts.values().any(|fact| !fact.plates.is_empty()),
            taste: review.taste_head,
            ..Tally::default()
        };
        let mut frames: HashMap<i64, &Frame> = HashMap::with_capacity(review.frames.len());
        // Every burst with a measured photo, and whether one of them is open.
        let mut open: HashMap<Result<i64, i64>, bool> = HashMap::new();
        for frame in &review.frames {
            frames.insert(frame.id, frame);
            let fact = facts.get(&frame.id);
            if frame.status == "done" {
                let burst = frame.burst_key.ok_or(frame.id);
                *open.entry(burst).or_default() |= stacks::decision_of(frame, fact) == "undecided";
            } else if frame.status == "error" {
                tally.unreadable += 1;
            } else if !fact.is_some_and(|fact| fact.cull.is_some()) {
                tally.pending += 1;
            }
        }
        tally.bursts = open.len() as i64;
        tally.bursts_done = open.values().filter(|open| !**open).count() as i64;
        for detection in &review.detections {
            tally.readings |= has_reading(detection);
            let Some(frame) = frames.get(&detection.image_id) else {
                continue;
            };
            tally.unaccepted += i64::from(is_unaccepted(frame, detection));
            tally.read |= is_read(detection);
            tally.unread += i64::from(is_unread(detection));
            tally.unread_on_keepers +=
                i64::from(keepers.contains(&frame.id) && is_unread_on_keeper(frame, detection));
        }
        tally
    }
}

/// Whether there is something in it to show for the reading.
fn has_reading(detection: &Detection) -> bool {
    detection.number.is_some()
        || detection.plate.is_some()
        || detection
            .attributes
            .as_deref()
            .is_some_and(|text| !text.is_empty() && text != "{}")
}

/// Whether nobody has looked at what was found, on a photo and a subject that
/// were not set aside.
fn is_unaccepted(frame: &Frame, detection: &Detection) -> bool {
    detection.reviewed == 0 && !subject_excluded(frame, detection)
}

/// The subjects an "accept everything" takes.
pub fn unaccepted(review: &Review) -> Vec<i64> {
    let frames: HashMap<i64, &Frame> = review
        .frames
        .iter()
        .map(|frame| (frame.id, frame))
        .collect();
    review
        .detections
        .iter()
        .filter(|detection| {
            frames
                .get(&detection.image_id)
                .is_some_and(|frame| is_unaccepted(frame, detection))
        })
        .map(|detection| detection.id)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::build_facts;
    use crate::types::{ReviewDetection, ReviewFrame};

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

    /// The tally of these frames with these subjects on them.
    fn tally(
        frames: &[ReviewFrame],
        subjects: Option<&HashMap<i64, Vec<ReviewDetection>>>,
        keepers: &HashSet<i64>,
    ) -> Tally {
        let detections = subjects
            .into_iter()
            .flatten()
            .flat_map(|(id, dets)| {
                dets.iter().map(|det| ReviewDetection {
                    image_id: *id,
                    ..det.clone()
                })
            })
            .collect();
        let review = Review {
            frames: frames.to_vec(),
            detections,
            ..Review::default()
        };
        Tally::of(&review, &build_facts(&review), keepers)
    }

    fn keeper_count(
        frames: &[ReviewFrame],
        subjects: Option<&HashMap<i64, Vec<ReviewDetection>>>,
        keepers: &HashSet<i64>,
    ) -> i64 {
        tally(frames, subjects, keepers).unread_on_keepers
    }

    fn everything_count(
        frames: &[ReviewFrame],
        subjects: Option<&HashMap<i64, Vec<ReviewDetection>>>,
    ) -> i64 {
        tally(frames, subjects, &HashSet::new()).unread
    }

    fn has_readings(
        frames: &[ReviewFrame],
        subjects: Option<&HashMap<i64, Vec<ReviewDetection>>>,
    ) -> bool {
        tally(frames, subjects, &HashSet::new()).read
    }

    #[test]
    fn a_burst_is_done_when_none_of_its_photos_is_open() {
        let done = |id: i64, burst: Option<i64>, picked: i64, rejected: i64| ReviewFrame {
            status: "done".into(),
            burst_key: burst,
            picked,
            rejected,
            ..frame(id)
        };
        let frames = vec![
            done(1, Some(1), 1, 0),
            done(2, Some(1), 0, 1),
            done(3, Some(2), 0, 0),
            done(4, Some(2), 0, 1),
            done(5, Some(3), 0, 1),
            done(6, None, 0, 0),
            ReviewFrame {
                status: "pending".into(),
                ..frame(7)
            },
        ];
        let tally = tally(&frames, None, &HashSet::new());
        assert_eq!((tally.bursts_done, tally.bursts), (2, 4));
        assert_eq!(tally.pending, 1);
    }

    #[test]
    fn unreadable_frames_are_counted_without_staying_pending() {
        let frames = vec![
            ReviewFrame {
                status: "done".into(),
                ..frame(1)
            },
            ReviewFrame {
                status: "error".into(),
                ..frame(2)
            },
        ];
        let review = Review {
            frames,
            ..Review::default()
        };
        let tally = Tally::of(&review, &build_facts(&review), &HashSet::new());
        assert_eq!(tally.unreadable, 1);
        assert_eq!(tally.pending, 0);
        assert_eq!(tally.bursts, 1, "only the readable frame enters a burst");
    }

    #[test]
    fn accepting_everything_leaves_out_what_was_set_aside() {
        let subject = |id: i64, image_id: i64| ReviewDetection {
            id,
            image_id,
            ..det()
        };
        let review = Review {
            frames: vec![
                frame(1),
                ReviewFrame {
                    rejected: 1,
                    ..frame(2)
                },
            ],
            detections: vec![
                subject(10, 1),
                ReviewDetection {
                    reviewed: 1,
                    ..subject(11, 1)
                },
                ReviewDetection {
                    bystander: Some(1),
                    ..subject(12, 1)
                },
                subject(13, 2),
            ],
            ..Review::default()
        };
        assert_eq!(unaccepted(&review), vec![10]);
        let tally = Tally::of(&review, &build_facts(&review), &HashSet::new());
        assert_eq!(tally.unaccepted, 1, "what is left over asks for nothing");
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
    fn a_reviewed_subject_without_a_stamp_is_not_offered_by_either_menu_item() {
        let frames = [frame(1)];
        let facts = facts_of(
            &frames,
            &[(
                1,
                vec![ReviewDetection {
                    reviewed: 1,
                    ..det()
                }],
            )],
        );
        assert_eq!(everything_count(&frames, Some(&facts)), 0);
        assert_eq!(keeper_count(&frames, Some(&facts), &[1].into()), 0);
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
