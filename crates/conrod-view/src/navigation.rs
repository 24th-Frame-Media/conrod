//! Arrows across stack edges, and what a Library card opens.
//!
//! Port of `frontend/src/lib/navigation.mjs`. The functions only read frame ids
//! and stack emptiness, so the Slint grid can use them as they are.

use crate::job_state::{derive, open_page, JobContext};
use crate::types::Job;

/// `forward` on the right of a stack's last frame, `back` on its first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Forward,
    Back,
}

impl Direction {
    pub fn parse(value: &str) -> Direction {
        if value == "back" {
            Direction::Back
        } else {
            Direction::Forward
        }
    }

    fn step(self) -> i32 {
        match self {
            Direction::Forward => 1,
            Direction::Back => -1,
        }
    }
}

/// The page a Library card opens on, from the album's one job state: a
/// running, paused or waiting album opens its Scan page (Review stays shut
/// until it is done); a stopped album that already read frames opens Review,
/// where those frames are; a stopped album with nothing read, an error or an
/// empty import opens Scan. The card's explicit "Resume scan" action goes
/// through `on_open_scan` either way.
pub fn open_job_page(job: Option<&Job>, ctx: &JobContext) -> &'static str {
    let Some(job) = job else {
        return "Review";
    };
    open_page(&derive(job, ctx))
}

/// The live scan state and the page the user is on, as one value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanOutcome<'a> {
    pub state: Option<&'a str>,
    pub page: Option<&'a str>,
    pub job_id: Option<i64>,
    pub finished_job_id: Option<i64>,
}

/// What to do when a scan's live state turns terminal: open Review, do nothing,
/// offer the toast, or nothing at all.
pub fn review_after_scan(outcome: &ScanOutcome) -> Option<&'static str> {
    let finished = outcome.finished_job_id?;
    if outcome.state != Some("done") && outcome.state != Some("done_errors") {
        return None;
    }
    if outcome.page == Some("Review") && outcome.job_id == Some(finished) {
        return None;
    }
    if outcome.page == Some("Scan") && outcome.job_id == Some(finished) {
        return Some("open");
    }
    Some("toast")
}

/// One stack as navigation sees it: a key and the frame ids it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavStack {
    pub key: String,
    pub frames: Vec<i64>,
}

impl NavStack {
    pub fn new(key: &str, frames: &[i64]) -> Self {
        NavStack {
            key: key.to_string(),
            frames: frames.to_vec(),
        }
    }
}

/// The first stack after `from` in `direction` (+1 forward, -1 back) that holds
/// at least one frame, or `None` at the end of the album.
pub fn next_stack_index(stacks: &[NavStack], from: Option<i64>, direction: i32) -> Option<usize> {
    let direction = if direction < 0 { -1 } else { 1 };
    let base = from.unwrap_or(-1) + direction as i64;
    let len = stacks.len() as i64;
    let start = if direction > 0 {
        base.clamp(0, len)
    } else {
        base.min(len - 1)
    };
    let mut i = start;
    while i >= 0 && i < len {
        if !stacks[i as usize].frames.is_empty() {
            return Some(i as usize);
        }
        i += direction as i64;
    }
    None
}

/// Where one arrow press lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepTarget {
    /// Inside the stack: the frame to focus, with the stack open.
    Frame { id: i64, expanded: bool },
    /// At an edge with cross-stack arrows: the neighbouring stack to enter.
    Stack { stack_index: usize },
}

/// One arrow press inside stack `from`.
pub fn step_in_stack(
    stacks: &[NavStack],
    from: usize,
    id: i64,
    direction: Direction,
    cross_stacks: bool,
) -> Option<StepTarget> {
    let frames = stacks
        .get(from)
        .map(|stack| stack.frames.as_slice())
        .unwrap_or(&[]);
    let at = frames.iter().position(|frame| *frame == id)?;
    let next = at as i64 + direction.step() as i64;
    if next >= 0 && (next as usize) < frames.len() {
        return Some(StepTarget::Frame {
            id: frames[next as usize],
            expanded: true,
        });
    }
    if !cross_stacks {
        return None;
    }
    let stack_index = next_stack_index(stacks, Some(from as i64), direction.step())?;
    Some(StepTarget::Stack { stack_index })
}

/// The frame an edge `{ stackIndex }` lands on: the stack's first going
/// forward, its last going back.
pub fn edge_frame_id(stack: &NavStack, direction: Direction) -> Option<i64> {
    match direction {
        Direction::Back => stack.frames.last().copied(),
        Direction::Forward => stack.frames.first().copied(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(key: &str, ids: &[i64]) -> NavStack {
        NavStack::new(key, ids)
    }

    fn stacks() -> Vec<NavStack> {
        vec![
            stack("b1", &[1, 2, 3]),
            stack("b-empty", &[]),
            stack("b7", &[7, 8]),
            stack("b9", &[9]),
        ]
    }

    #[test]
    fn the_next_stack_skips_empty_stacks_and_stops_at_the_ends_without_wrapping() {
        let stacks = stacks();
        assert_eq!(next_stack_index(&stacks, Some(0), 1), Some(2));
        assert_eq!(next_stack_index(&stacks, Some(2), 1), Some(3));
        assert_eq!(next_stack_index(&stacks, Some(3), 1), None);
        assert_eq!(next_stack_index(&stacks, Some(3), -1), Some(2));
        assert_eq!(next_stack_index(&stacks, Some(2), -1), Some(0));
        assert_eq!(next_stack_index(&stacks, Some(0), -1), None);
        assert_eq!(next_stack_index(&stacks, Some(1), 1), Some(2));
        assert_eq!(next_stack_index(&[], Some(0), 1), None);
    }

    #[test]
    fn forward_from_a_stacks_last_frame_moves_to_the_next_stacks_first_frame() {
        let stacks = stacks();
        let step = step_in_stack(&stacks, 0, 3, Direction::Forward, true);
        assert_eq!(step, Some(StepTarget::Stack { stack_index: 2 }));
        let Some(StepTarget::Stack { stack_index }) = step else {
            panic!("a cross-stack step");
        };
        assert_eq!(
            edge_frame_id(&stacks[stack_index], Direction::Forward),
            Some(7)
        );
    }

    #[test]
    fn back_from_a_stacks_first_frame_moves_to_the_previous_stacks_last_frame() {
        let stacks = stacks();
        let step = step_in_stack(&stacks, 2, 7, Direction::Back, true);
        assert_eq!(step, Some(StepTarget::Stack { stack_index: 0 }));
        let Some(StepTarget::Stack { stack_index }) = step else {
            panic!("a cross-stack step");
        };
        assert_eq!(
            edge_frame_id(&stacks[stack_index], Direction::Back),
            Some(3)
        );
    }

    #[test]
    fn inside_a_stack_the_arrow_keeps_shooting_order_and_the_stack_open() {
        let stacks = stacks();
        assert_eq!(
            step_in_stack(&stacks, 0, 1, Direction::Forward, true),
            Some(StepTarget::Frame {
                id: 2,
                expanded: true
            })
        );
        assert_eq!(
            step_in_stack(&stacks, 0, 3, Direction::Back, true),
            Some(StepTarget::Frame {
                id: 2,
                expanded: true
            })
        );
    }

    #[test]
    fn with_cross_stacks_off_both_edges_are_the_end_of_the_move() {
        let stacks = stacks();
        assert_eq!(
            step_in_stack(&stacks, 0, 3, Direction::Forward, false),
            None
        );
        assert_eq!(step_in_stack(&stacks, 2, 7, Direction::Back, false), None);
    }

    #[test]
    fn a_one_frame_stack_is_a_single_frame() {
        let list = vec![
            stack("b1", &[1, 2]),
            stack("b9", &[9]),
            stack("b11", &[11, 12]),
        ];
        let into = step_in_stack(&list, 0, 2, Direction::Forward, true);
        assert_eq!(into, Some(StepTarget::Stack { stack_index: 1 }));
        let Some(StepTarget::Stack { stack_index }) = into else {
            panic!("a cross-stack step");
        };
        assert_eq!(
            edge_frame_id(&list[stack_index], Direction::Forward),
            Some(9)
        );
        assert_eq!(
            step_in_stack(&list, 1, 9, Direction::Forward, true),
            Some(StepTarget::Stack { stack_index: 2 })
        );
        assert_eq!(
            step_in_stack(&list, 1, 9, Direction::Back, true),
            Some(StepTarget::Stack { stack_index: 0 })
        );
        assert_eq!(step_in_stack(&list, 1, 9, Direction::Forward, false), None);
    }

    #[test]
    fn a_finished_scan_opens_review_only_from_its_own_scan_screen_elsewhere_it_offers_a_toast() {
        let outcome = |state, page, job_id, finished| ScanOutcome {
            state,
            page,
            job_id,
            finished_job_id: finished,
        };
        assert_eq!(
            review_after_scan(&outcome(Some("done"), Some("Scan"), Some(7), Some(7))),
            Some("open")
        );
        assert_eq!(
            review_after_scan(&outcome(
                Some("done_errors"),
                Some("Scan"),
                Some(7),
                Some(7)
            )),
            Some("open")
        );
        assert_eq!(
            review_after_scan(&outcome(Some("done"), Some("Library"), Some(7), Some(7))),
            Some("toast")
        );
        assert_eq!(
            review_after_scan(&outcome(Some("done"), Some("Scan"), Some(8), Some(7))),
            Some("toast")
        );
        assert_eq!(
            review_after_scan(&outcome(Some("done"), Some("Review"), Some(7), Some(7))),
            None
        );
        assert_eq!(
            review_after_scan(&outcome(Some("stopped"), Some("Scan"), Some(7), Some(7))),
            None
        );
        assert_eq!(
            review_after_scan(&outcome(Some("error"), Some("Scan"), Some(7), Some(7))),
            None
        );
        assert_eq!(
            review_after_scan(&outcome(Some("done"), Some("Scan"), None, None)),
            None
        );
    }

    #[test]
    fn a_frame_outside_the_stack_and_an_empty_stack_move_nowhere() {
        let stacks = stacks();
        assert_eq!(step_in_stack(&stacks, 1, 7, Direction::Forward, true), None);
        assert_eq!(
            step_in_stack(&stacks, 0, 99, Direction::Forward, true),
            None
        );
        assert_eq!(step_in_stack(&[], 0, 1, Direction::Forward, true), None);
    }

    fn active(id: i64) -> JobContext {
        JobContext {
            active_job: Some(id),
            ..JobContext::default()
        }
    }

    #[test]
    fn a_library_card_opens_the_worker_screen_while_its_scan_is_live() {
        let job = Job {
            id: 7,
            status: "done".into(),
            total: 10,
            done: 10,
            ..Job::default()
        };
        let none = JobContext::default();
        assert_eq!(open_job_page(None, &none), "Review");
        assert_eq!(open_job_page(Some(&job), &active(7)), "Scan");
        assert_eq!(open_job_page(Some(&job), &none), "Review");
        let scanning = Job {
            status: "scanning".into(),
            ..job.clone()
        };
        assert_eq!(open_job_page(Some(&scanning), &none), "Scan");
        let queued = Job {
            status: "queued".into(),
            ..job.clone()
        };
        assert_eq!(open_job_page(Some(&queued), &none), "Scan");
        // Waiting in the engine's queue locks Review whatever the row says.
        let waiting = JobContext {
            queue: vec![7],
            ..JobContext::default()
        };
        assert_eq!(open_job_page(Some(&job), &waiting), "Scan");
    }

    #[test]
    fn a_locked_album_routes_to_scan_even_when_it_is_a_rescan() {
        use crate::job_state::OperationLive;
        let done = Job {
            id: 7,
            status: "done".into(),
            total: 2141,
            done: 2141,
            ..Job::default()
        };
        let rescan = JobContext {
            operations: vec![OperationLive {
                key: "Rescanning:7".into(),
                kind: "Rescanning".into(),
                job: 7,
                done: 158,
                total: 2141,
                ..OperationLive::default()
            }],
            ..JobContext::default()
        };
        assert_eq!(open_job_page(Some(&done), &rescan), "Scan");
        // Another album is untouched.
        let other = Job { id: 8, ..done };
        assert_eq!(open_job_page(Some(&other), &rescan), "Review");
    }

    #[test]
    fn a_stopped_album_with_frames_opens_review_but_an_empty_one_opens_scan() {
        let read = Job {
            id: 7,
            status: "stopped".into(),
            total: 2141,
            done: 118,
            ..Job::default()
        };
        let none = JobContext::default();
        // The card body and Enter open what the frames are for, not the
        // worker screen again; an album stopped before it read anything
        // still opens Scan, as the explicit "Resume scan" action does.
        assert_eq!(open_job_page(Some(&read), &none), "Review");
        let unread = Job {
            done: 0,
            ..read.clone()
        };
        assert_eq!(open_job_page(Some(&unread), &none), "Scan");
        let empty = Job {
            total: 0,
            done: 0,
            ..read.clone()
        };
        assert_eq!(open_job_page(Some(&empty), &none), "Scan");
        // A stopped album that is scanning again is live, whatever it read.
        assert_eq!(open_job_page(Some(&read), &active(7)), "Scan");
        let queued_read = Job {
            status: "queued".into(),
            ..read
        };
        assert_eq!(open_job_page(Some(&queued_read), &none), "Scan");
    }
}
