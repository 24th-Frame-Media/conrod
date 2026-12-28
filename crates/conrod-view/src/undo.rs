//! Undo and redo for culling decisions.
//!
//! Port of `frontend/src/lib/undo.mjs`. Pure: the history is a value the UI
//! owns, not a global.

/// How many decisions one visit can step back through.
pub const UNDO_LIMIT: usize = 500;

/// The mark values a change restored or produced.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MarkValues {
    pub stars: Option<i64>,
    pub rejected: Option<bool>,
    pub picked: Option<bool>,
}

/// Which keys a change touched; a touched key is restored even when its old
/// value was `None` (JS `'stars' in values`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Touched {
    pub stars: bool,
    pub rejected: bool,
    pub picked: bool,
}

impl Touched {
    pub const ALL: Touched = Touched {
        stars: true,
        rejected: true,
        picked: true,
    };
}

/// One frame's part of an undo step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoChange {
    pub id: i64,
    pub restore: MarkValues,
    pub after: MarkValues,
}

/// One undo step. `id` is the frame the view goes back to; `group` names a bulk batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoEntry {
    pub id: i64,
    pub group: Option<String>,
    pub changes: Vec<UndoChange>,
}

/// The values that put a frame back the way it was, for only the keys the change touched.
///
/// The engine couples `rejected` and `picked`: rejecting clears the pick and
/// picking clears a hand reject. Capturing only the touched flag would lose
/// the other one on undo (pick, reject by mistake, undo came back undecided),
/// so touching either flag captures both.
pub fn capture(frame: Option<&crate::types::Frame>, touched: Touched) -> MarkValues {
    let coupled = touched.rejected || touched.picked;
    MarkValues {
        stars: touched
            .stars
            .then(|| frame.and_then(|frame| frame.manual_stars))
            .flatten(),
        rejected: coupled.then(|| frame.is_some_and(|frame| frame.rejected != 0)),
        picked: coupled.then(|| frame.is_some_and(|frame| frame.picked != 0)),
    }
}

/// True when the history is full, so the next decision makes the oldest one un-undoable.
pub fn at_limit(past: &[UndoEntry], limit: usize) -> bool {
    past.len() >= limit
}

/// Keep at most `limit` entries; the newest is last. At the cap the oldest drops.
pub fn record(mut past: Vec<UndoEntry>, entry: UndoEntry, limit: usize) -> Vec<UndoEntry> {
    past.push(entry);
    if past.len() > limit {
        let excess = past.len() - limit;
        past.drain(0..excess);
    }
    past
}

/// Options for `record_batch`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchOptions {
    pub id: Option<i64>,
    pub group: Option<String>,
}

impl BatchOptions {
    pub fn new() -> Self {
        BatchOptions::default()
    }
}

/// One undo step for several frames at once. `group` names the batch, so the
/// whole bulk action comes back with one Ctrl+Z instead of one step per frame.
pub fn record_batch(
    past: Vec<UndoEntry>,
    changes: Vec<UndoChange>,
    options: BatchOptions,
    limit: usize,
) -> Vec<UndoEntry> {
    if changes.is_empty() {
        return past;
    }
    let id = options.id.unwrap_or(changes[0].id);
    record(
        past,
        UndoEntry {
            id,
            group: options.group,
            changes,
        },
        limit,
    )
}

/// The result of an undo or redo step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoStep {
    pub entry: UndoEntry,
    pub past: Vec<UndoEntry>,
    pub future: Vec<UndoEntry>,
}

/// Take the newest entry off `past` and park it on `future` for redo.
pub fn undo(past: Vec<UndoEntry>, future: Vec<UndoEntry>) -> Option<UndoStep> {
    let entry = past.last()?.clone();
    let mut past = past;
    past.pop();
    let future = record(future, entry.clone(), UNDO_LIMIT);
    Some(UndoStep {
        entry,
        past,
        future,
    })
}

/// Put the newest undone entry back, for both lists.
pub fn redo(past: Vec<UndoEntry>, future: Vec<UndoEntry>) -> Option<UndoStep> {
    let entry = future.last()?.clone();
    let mut future = future;
    future.pop();
    let past = record(past, entry.clone(), UNDO_LIMIT);
    Some(UndoStep {
        entry,
        past,
        future,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Frame;

    fn frame(id: i64, manual_stars: Option<i64>, rejected: i64, picked: i64) -> Frame {
        Frame {
            id,
            manual_stars,
            rejected,
            picked,
            ..Frame::default()
        }
    }

    fn entry(id: i64) -> UndoEntry {
        UndoEntry {
            id,
            group: None,
            changes: Vec::new(),
        }
    }

    #[test]
    fn the_inverse_restores_the_touched_key_and_the_flag_the_engine_couples_to_it() {
        let frame = frame(7, Some(3), 0, 1);
        // Rejecting clears the pick in the engine, so a reject-only change
        // captures the pick too: undoing it brings the pick back.
        assert_eq!(
            capture(
                Some(&frame),
                Touched {
                    rejected: true,
                    ..Touched::default()
                }
            ),
            MarkValues {
                stars: None,
                rejected: Some(false),
                picked: Some(true)
            }
        );
        // And picking clears a hand reject, so a pick-only change captures it.
        assert_eq!(
            capture(
                Some(&frame),
                Touched {
                    picked: true,
                    ..Touched::default()
                }
            ),
            MarkValues {
                stars: None,
                rejected: Some(false),
                picked: Some(true)
            }
        );
        assert_eq!(
            capture(Some(&frame), Touched::ALL),
            MarkValues {
                stars: Some(3),
                rejected: Some(false),
                picked: Some(true)
            }
        );
        assert_eq!(
            capture(
                None,
                Touched {
                    stars: true,
                    ..Touched::default()
                }
            ),
            MarkValues {
                stars: None,
                rejected: None,
                picked: None
            }
        );
    }

    #[test]
    fn undo_and_redo_walk_the_same_entries_back_and_forth() {
        let a = UndoEntry {
            id: 1,
            group: None,
            changes: Vec::new(),
        };
        let b = UndoEntry {
            id: 2,
            group: None,
            changes: Vec::new(),
        };
        let past = record(record(Vec::new(), a, UNDO_LIMIT), b, UNDO_LIMIT);
        let future = Vec::new();
        let u1 = undo(past, future).unwrap();
        assert_eq!(u1.entry.id, 2);
        let u2 = undo(u1.past, u1.future).unwrap();
        assert_eq!(u2.entry.id, 1);
        assert!(undo(u2.past.clone(), u2.future.clone()).is_none());
        let r1 = redo(u2.past, u2.future).unwrap();
        assert_eq!(r1.entry.id, 1);
        assert_eq!(r1.future.len(), 1);
        assert!(redo(r1.past, Vec::new()).is_none());
    }

    #[test]
    fn a_grouped_batch_is_one_undo_step_for_every_frame_in_it() {
        let changes = vec![
            UndoChange {
                id: 3,
                restore: MarkValues {
                    stars: None,
                    rejected: Some(false),
                    picked: None,
                },
                after: MarkValues {
                    stars: None,
                    rejected: Some(true),
                    picked: None,
                },
            },
            UndoChange {
                id: 4,
                restore: MarkValues {
                    stars: None,
                    rejected: Some(false),
                    picked: None,
                },
                after: MarkValues {
                    stars: None,
                    rejected: Some(true),
                    picked: None,
                },
            },
        ];
        let past = record_batch(
            Vec::new(),
            changes,
            BatchOptions {
                id: None,
                group: Some("bulk-1".to_string()),
            },
            UNDO_LIMIT,
        );
        assert_eq!(past.len(), 1);
        assert_eq!(past[0].group.as_deref(), Some("bulk-1"));
        assert_eq!(past[0].id, 3);
        let step = undo(past, Vec::new()).unwrap();
        assert_eq!(step.entry.changes.len(), 2);
        assert_eq!(step.past.len(), 0);
        assert_eq!(
            record_batch(
                step.past.clone(),
                Vec::new(),
                BatchOptions::new(),
                UNDO_LIMIT
            )
            .len(),
            0
        );
    }

    #[test]
    fn the_history_is_bounded_and_keeps_the_newest() {
        let mut past = Vec::new();
        for id in 0..130 {
            past = record(past, entry(id), 100);
        }
        assert_eq!(past.len(), 100);
        assert_eq!(past.last().unwrap().id, 129);
        assert_eq!(past[0].id, 30);
    }

    #[test]
    fn six_hundred_decisions_keep_the_newest_500_and_can_be_undone_500_times() {
        let mut past = Vec::new();
        for id in 0..600 {
            past = record(past, entry(id), UNDO_LIMIT);
        }
        assert_eq!(UNDO_LIMIT, 500);
        assert_eq!(past.len(), 500);
        assert_eq!(past[0].id, 100);
        assert_eq!(past.last().unwrap().id, 599);
        assert!(at_limit(&past, UNDO_LIMIT));
        assert!(!at_limit(&past[..499], UNDO_LIMIT));

        let mut future = Vec::new();
        let mut undone = Vec::new();
        for _ in 0..600 {
            let Some(step) = undo(past.clone(), future.clone()) else {
                break;
            };
            past = step.past;
            future = step.future;
            undone.push(step.entry.id);
        }
        assert_eq!(undone.len(), 500);
        assert_eq!(undone[0], 599);
        assert_eq!(undone[undone.len() - 1], 100);
        assert!(undo(past.clone(), future.clone()).is_none());

        let mut redone = Vec::new();
        for _ in 0..500 {
            let step =
                redo(past.clone(), future.clone()).expect("redo walks every undone decision back");
            past = step.past;
            future = step.future;
            redone.push(step.entry.id);
        }
        assert_eq!(redone[0], 100);
        assert_eq!(redone[redone.len() - 1], 599);
        assert_eq!(past.len(), 500);
        assert_eq!(future.len(), 0);
        assert!(redo(past, future).is_none());
    }
}
