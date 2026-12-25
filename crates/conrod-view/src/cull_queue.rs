//! Fast keyboard culling: one serial engine queue and one press against the model.
//!
//! Port of `frontend/src/lib/cullQueue.mjs`. The JavaScript queue is a promise
//! chain; `conrod-view` has no async runtime, so the chain is this job list:
//! `drain_with` runs the writes in press order, one at a time, and a failing
//! write is reported without stopping the rest.

use std::collections::VecDeque;

use crate::undo::MarkValues;

/// A serial queue for engine writes made by fast keyboard culling.
#[derive(Debug, Default)]
pub struct CullQueue {
    pending: VecDeque<(i64, MarkValues)>,
}

impl CullQueue {
    pub fn new() -> Self {
        CullQueue::default()
    }

    /// Queue one decision; the caller never waits for the write.
    pub fn enqueue(&mut self, id: i64, values: MarkValues) {
        self.pending.push_back((id, values));
    }

    /// Saves made and not finished yet.
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// Write every queued decision, oldest first. A failure is reported and the
    /// queue moves on, so one busy engine call never swallows the presses after it.
    pub fn drain_with<E>(
        &mut self,
        mut save: impl FnMut(i64, MarkValues) -> Result<(), E>,
        mut on_error: impl FnMut(E),
    ) {
        while let Some((id, values)) = self.pending.pop_front() {
            if let Err(error) = save(id, values) {
                on_error(error);
            }
        }
    }
}

/// One press resolved against the cursor current at keydown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PressResult {
    pub id: i64,
    pub next: Option<i64>,
}

/// What a press does to the model: apply the values to the frame it decided.
pub type ApplyMark<'a> = &'a mut dyn FnMut(i64, &MarkValues);
/// Where the cursor moves after a press; `None` for the last frame.
pub type NextFrame<'a> = &'a mut dyn FnMut(i64, &MarkValues) -> Option<i64>;

/// Resolve one press against the cursor that is current at this instant, never
/// against the render it was mounted with. `apply` changes the model, `next`
/// moves the cursor; the returned id is the frame that was decided, so a slow
/// render can neither swallow the press nor replay it onto the same frame.
pub fn press_frame(
    at: Option<i64>,
    values: &MarkValues,
    apply: Option<ApplyMark<'_>>,
    next: Option<NextFrame<'_>>,
) -> Option<PressResult> {
    let at = at?;
    if let Some(apply) = apply {
        apply(at, values);
    }
    Some(PressResult {
        id: at,
        next: next.and_then(|next| next(at, values)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rejected() -> MarkValues {
        MarkValues {
            rejected: Some(true),
            ..MarkValues::default()
        }
    }

    /// One album and cursor, driven the way the Review verb drives it: read now,
    /// apply now, move on now.
    struct FakeModel {
        at: Option<i64>,
        decided: Vec<(i64, MarkValues)>,
    }

    impl FakeModel {
        fn new() -> Self {
            FakeModel {
                at: Some(1),
                decided: Vec::new(),
            }
        }

        fn press(&mut self, values: &MarkValues) -> Option<PressResult> {
            let mut moved = None;
            let done = press_frame(
                self.at,
                values,
                Some(&mut |id, values| self.decided.push((id, values.clone()))),
                Some(&mut |id, _| {
                    moved = Some(id + 1);
                    moved
                }),
            );
            self.at = moved;
            done
        }
    }

    #[test]
    fn one_hundred_sequential_presses_make_one_hundred_decisions_while_the_first_save_is_still_in_flight(
    ) {
        let mut model = FakeModel::new();
        let mut queue = CullQueue::new();
        let mut saved: Vec<i64> = Vec::new();

        for _ in 0..100 {
            let done = model.press(&rejected()).expect("a press with a cursor");
            queue.enqueue(done.id, rejected());
        }

        assert_eq!(model.decided.len(), 100, "every press reached the model");
        let unique: std::collections::HashSet<i64> =
            model.decided.iter().map(|(id, _)| *id).collect();
        assert_eq!(unique.len(), 100, "no press replayed onto an earlier frame");
        assert_eq!(queue.pending(), 100, "the saves are queued, not lost");
        assert!(
            saved.is_empty(),
            "nothing has been stored yet: the save is genuinely in flight"
        );

        queue.drain_with(
            |id, _| {
                saved.push(id);
                Ok::<(), ()>(())
            },
            |_| {},
        );
        let decided: Vec<i64> = model.decided.iter().map(|(id, _)| *id).collect();
        assert_eq!(
            saved, decided,
            "all decisions reach the engine in press order"
        );
        assert_eq!(queue.pending(), 0);
    }

    #[test]
    fn a_failed_save_does_not_stop_the_queue() {
        let mut errors: Vec<String> = Vec::new();
        let mut saved: Vec<i64> = Vec::new();
        let mut queue = CullQueue::new();
        queue.enqueue(1, rejected());
        queue.enqueue(2, rejected());
        queue.enqueue(3, rejected());
        queue.drain_with(
            |id, _| {
                if id == 2 {
                    return Err("engine busy".to_string());
                }
                saved.push(id);
                Ok(())
            },
            |error| errors.push(error),
        );
        assert_eq!(saved, [1, 3]);
        assert_eq!(errors.len(), 1);
        assert_eq!(queue.pending(), 0);
    }

    #[test]
    fn a_press_with_nothing_selected_does_nothing_and_one_press_decides_one_frame() {
        assert_eq!(press_frame(None, &rejected(), None, None), None);

        let values = MarkValues {
            picked: Some(true),
            ..MarkValues::default()
        };
        let mut decided: Vec<(i64, MarkValues)> = Vec::new();
        let done = press_frame(
            Some(7),
            &values,
            Some(&mut |id, values| decided.push((id, values.clone()))),
            Some(&mut |id, _| Some(id + 1)),
        );
        assert_eq!(
            done,
            Some(PressResult {
                id: 7,
                next: Some(8),
            })
        );
        assert_eq!(decided, [(7, values)]);
    }
}
