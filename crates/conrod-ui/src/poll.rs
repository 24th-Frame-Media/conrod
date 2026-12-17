//! What the 4 s payload reads need to stay out of the way of a scroll.
//!
//! A read of the album runs on the command pool, but its reply is applied on
//! the window's thread, where a 2,000-frame compare and the drop of the
//! payload take a few frames. Two things keep that off a scroll: a read that
//! comes back unchanged is told so by the worker (a stamp of the payload, so
//! the window never compares or drops it), and a poll is held back while a
//! wall is being scrolled.

use std::cell::Cell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use conrod_view::types::Review;

/// A wheel step this recent means the person is still scrolling.
const HOLD: Duration = Duration::from_millis(400);
/// A poll waits out a scroll for at most this long, so an album that keeps
/// changing under a long scroll still catches up.
const LONGEST_WAIT: Duration = Duration::from_secs(8);

static UNIQUE: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static LAST_SCROLL: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// A wall moved under the person's hand.
pub fn scrolled() {
    LAST_SCROLL.with(|at| at.set(Some(Instant::now())));
}

fn scrolling_at(last: Option<Instant>, now: Instant) -> bool {
    last.is_some_and(|at| now.duration_since(at) < HOLD)
}

/// Whether a periodic read should wait: a wall is being scrolled, and this
/// poll has not already waited the longest. `waiting` is the poller's own
/// mark of when its wait began.
pub fn hold_poll(waiting: &Cell<Option<Instant>>) -> bool {
    let now = Instant::now();
    let last = LAST_SCROLL.with(Cell::get);
    hold_at(waiting, last, now)
}

fn hold_at(waiting: &Cell<Option<Instant>>, last: Option<Instant>, now: Instant) -> bool {
    if !scrolling_at(last, now) {
        waiting.set(None);
        return false;
    }
    let since = waiting.get().unwrap_or(now);
    waiting.set(Some(since));
    if now.duration_since(since) < LONGEST_WAIT {
        return true;
    }
    waiting.set(None);
    false
}

/// A fingerprint of a payload, taken on the worker. Two payloads with the
/// same stamp are the same payload.
pub fn stamp_of(review: &Review) -> u64 {
    let mut hasher = DefaultHasher::new();
    match serde_json::to_vec(review) {
        Ok(bytes) => bytes.hash(&mut hasher),
        // Nothing to compare by: a stamp no other payload shares.
        Err(_) => UNIQUE.fetch_add(1, Ordering::Relaxed).hash(&mut hasher),
    }
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_poll_waits_out_a_scroll_but_not_for_ever() {
        let begun = Instant::now();
        let waiting = Cell::new(None);
        let last = Some(begun);
        assert!(hold_at(&waiting, last, begun + Duration::from_millis(100)), "mid-scroll: wait");
        let still = Some(begun + Duration::from_secs(9));
        assert!(
            !hold_at(&waiting, still, begun + Duration::from_secs(9) + Duration::from_millis(50)),
            "a scroll that has kept the poll waiting for the longest does not hold it again"
        );
        assert!(waiting.get().is_none(), "and the wait starts over");
        assert!(
            !hold_at(&waiting, last, begun + Duration::from_secs(2)),
            "a scroll that stopped does not hold a poll"
        );
    }

    #[test]
    fn the_same_payload_has_the_same_stamp_and_a_changed_one_does_not() {
        let mut review = Review::default();
        let stamp = stamp_of(&review);
        assert_eq!(stamp, stamp_of(&review.clone()));
        review.frames.push(Default::default());
        assert_ne!(stamp, stamp_of(&review));
    }
}
