//! Fast keyboard culling: one serial engine queue.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn rejected() -> MarkValues {
        MarkValues {
            rejected: Some(true),
            ..MarkValues::default()
        }
    }

    #[test]
    fn one_hundred_sequential_presses_make_one_hundred_decisions_while_the_first_save_is_still_in_flight(
    ) {
        let mut queue = CullQueue::new();
        let mut saved: Vec<i64> = Vec::new();

        for id in 1..=100 {
            queue.enqueue(id, rejected());
        }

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
        assert_eq!(
            saved,
            (1..=100).collect::<Vec<i64>>(),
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
}
