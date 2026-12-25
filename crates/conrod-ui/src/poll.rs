//! What the 4 s payload reads need to stay out of the way of a scroll.
//!
//! A read of the album runs on the command pool, but its reply is applied on
//! the window's thread, where a 2,000-frame compare and the drop of the
//! payload take a few frames. Two things keep that off a scroll: a read that
//! comes back unchanged is told so by the worker (a stamp of the payload, so
//! the window never compares or drops it), and a poll is held back while a
//! wall is being scrolled. And while nothing is written to the library, a poll
//! does not read the album at all ([`Seen`]).

use std::cell::Cell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use conrod_view::types::Review;

use crate::bridge::EngineApi;

/// A wheel step this recent means the person is still scrolling.
const HOLD: Duration = Duration::from_millis(400);
/// A poll waits out a scroll for at most this long, so an album that keeps
/// changing under a long scroll still catches up.
const LONGEST_WAIT: Duration = Duration::from_secs(8);

/// A payload is read again after this long whatever the library says: an entry
/// list is a file of its own.
const TRUSTED: Duration = Duration::from_secs(60);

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

/// What a poll found.
pub enum Found {
    /// What the window has is what the library has.
    Same,
    New {
        stamp: u64,
        review: Box<Review>,
    },
}

/// The library as it was when a payload was last found unchanged.
#[derive(Default)]
pub struct Seen(Mutex<Option<Last>>);

#[derive(Clone, Copy)]
struct Last {
    album: i64,
    stamp: u64,
    version: i64,
    at: Instant,
}

impl Seen {
    /// Read `album` on the worker, unless nothing was written since the window's
    /// payload, stamped `known`, was last found to be the engine's.
    pub fn read(&self, engine: &dyn EngineApi, album: i64, known: Option<u64>) -> Option<Found> {
        // Asked before the read: a write between the two is seen next time.
        let version = engine.library_version();
        let fresh = |last: Last| {
            last.album == album
                && known == Some(last.stamp)
                && version == Some(last.version)
                && last.at.elapsed() < TRUSTED
        };
        let last = *self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if last.is_some_and(fresh) {
            return Some(Found::Same);
        }
        let review = Box::new(engine.review(album).ok()?);
        let stamp = stamp_of(&review);
        if known != Some(stamp) {
            return Some(Found::New { stamp, review });
        }
        let seen = version.map(|version| Last {
            album,
            stamp,
            version,
            at: Instant::now(),
        });
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = seen;
        Some(Found::Same)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicI64, AtomicUsize};

    use super::*;

    /// An engine that counts how often its album is read.
    #[derive(Default)]
    struct Counting {
        version: AtomicI64,
        reads: AtomicUsize,
    }

    impl EngineApi for Counting {
        fn call(&self, _: &str, _: serde_json::Value) -> anyhow::Result<serde_json::Value> {
            Ok(serde_json::Value::Null)
        }

        fn review(&self, _: i64) -> anyhow::Result<Review> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            let frame = conrod_view::types::Frame {
                id: self.version.load(Ordering::Relaxed),
                ..Default::default()
            };
            Ok(Review {
                frames: vec![frame],
                ..Review::default()
            })
        }

        fn thumb_path(&self, _: i64) -> Option<std::path::PathBuf> {
            None
        }

        fn preview_path(&self, _: i64) -> Option<std::path::PathBuf> {
            None
        }

        fn crop_path(&self, _: i64) -> Option<std::path::PathBuf> {
            None
        }

        fn cover_path(&self, _: i64, _: bool) -> Option<std::path::PathBuf> {
            None
        }

        fn library_version(&self) -> Option<i64> {
            Some(self.version.load(Ordering::Relaxed))
        }

        fn snapshots(&self) -> crate::bridge::Snapshots {
            Default::default()
        }
    }

    #[test]
    fn an_album_is_read_again_only_after_a_write() {
        let engine = Counting::default();
        let reads = || engine.reads.load(Ordering::Relaxed);
        let seen = Seen::default();
        let Some(Found::New { stamp, .. }) = seen.read(&engine, 1, None) else {
            panic!("nothing is known yet");
        };
        assert!(matches!(
            seen.read(&engine, 1, Some(stamp)),
            Some(Found::Same)
        ));
        assert_eq!(reads(), 2, "found the same once");
        for _ in 0..3 {
            assert!(matches!(
                seen.read(&engine, 1, Some(stamp)),
                Some(Found::Same)
            ));
        }
        assert_eq!(reads(), 2, "and not read again");
        seen.read(&engine, 2, Some(stamp));
        assert_eq!(reads(), 3, "another album is read");
        // A photo marked in the window has no stamp: it is read.
        assert!(matches!(
            seen.read(&engine, 1, None),
            Some(Found::New { .. })
        ));
        assert_eq!(reads(), 4);
        engine.version.store(1, Ordering::Relaxed);
        assert!(matches!(
            seen.read(&engine, 1, Some(stamp)),
            Some(Found::New { .. })
        ));
    }

    #[test]
    fn a_poll_waits_out_a_scroll_but_not_for_ever() {
        let begun = Instant::now();
        let waiting = Cell::new(None);
        let last = Some(begun);
        assert!(
            hold_at(&waiting, last, begun + Duration::from_millis(100)),
            "mid-scroll: wait"
        );
        let still = Some(begun + Duration::from_secs(9));
        assert!(
            !hold_at(
                &waiting,
                still,
                begun + Duration::from_secs(9) + Duration::from_millis(50)
            ),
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
