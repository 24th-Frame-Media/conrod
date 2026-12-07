//! Ordering guard for run snapshot streams (status polls, hydration reads and
//! live events).
//!
//! Port of `frontend/src/lib/snapshotOrder.mjs`. The bug it pins: a slow
//! `status` poll resolves AFTER a newer pushed live event, so the stale poll
//! won and drew a snapshot older than the event in hand. Every update carries a
//! monotonic logical stamp taken at request/emit time; a strictly newer stamp
//! always wins, an older one never does, and on an exact tie a live event
//! outranks a poll or a hydration.

use std::sync::{Mutex, OnceLock};

/// Source precedence when two updates carry the same logical stamp.
pub const SOURCE_POLL: i64 = 0;
pub const SOURCE_HYDRATE: i64 = 1;
pub const SOURCE_LIVE: i64 = 2;

/// The precedence of a source name; an unknown source ranks with a poll.
pub fn source_precedence(source: &str) -> i64 {
    match source {
        "hydrate" => SOURCE_HYDRATE,
        "live" => SOURCE_LIVE,
        _ => SOURCE_POLL,
    }
}

/// A monotonic logical clock.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Clock {
    last: f64,
}

impl Clock {
    pub fn new() -> Self {
        Clock { last: 0.0 }
    }

    /// The wall time when it is usable, else a monotonic read of the system
    /// clock. The stamp tracks wall time but never goes backwards: after a
    /// backward system-clock step it keeps rising by one.
    pub fn now(&mut self, wall: Option<f64>) -> f64 {
        let time = match wall.filter(|wall| wall.is_finite()) {
            Some(wall) => wall,
            None => system_now(),
        };
        self.last = time.max(self.last + 1.0);
        self.last
    }

    pub fn peek(&self) -> f64 {
        self.last
    }
}

fn system_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

/// The one clock the whole app uses, so `at` is comparable across every stream.
pub fn clock() -> &'static Mutex<Clock> {
    static CLOCK: OnceLock<Mutex<Clock>> = OnceLock::new();
    CLOCK.get_or_init(|| Mutex::new(Clock::new()))
}

/// One stamped update: when it was requested/emitted, its source and its
/// sequence number within that source.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stamped {
    pub at: f64,
    pub source: String,
    pub seq: Option<i64>,
}

impl Stamped {
    pub fn new(at: f64, source: &str) -> Self {
        Stamped {
            at,
            source: source.to_string(),
            seq: None,
        }
    }

    pub fn with_seq(at: f64, source: &str, seq: i64) -> Self {
        Stamped {
            at,
            source: source.to_string(),
            seq: Some(seq),
        }
    }
}

/// Does `incoming` replace `current`?
pub fn order_wins(current: Option<&Stamped>, incoming: Option<&Stamped>) -> bool {
    let Some(current) = current else {
        return true;
    };
    let Some(incoming) = incoming else {
        return false;
    };
    let a = if incoming.at.is_finite() {
        incoming.at
    } else {
        f64::NEG_INFINITY
    };
    let b = if current.at.is_finite() {
        current.at
    } else {
        f64::NEG_INFINITY
    };
    if a != b {
        return a > b;
    }
    let sa = source_precedence(&incoming.source);
    let sb = source_precedence(&current.source);
    if sa != sb {
        return sa > sb;
    }
    incoming.seq.unwrap_or(0) >= current.seq.unwrap_or(0)
}

/// The winner of two stamped updates (`incoming` when it wins, else `current`).
pub fn apply_snapshot<'a>(
    current: Option<&'a Stamped>,
    incoming: Option<&'a Stamped>,
) -> Option<&'a Stamped> {
    if order_wins(current, incoming) {
        incoming
    } else {
        current
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn make_clock_is_monotonic_even_when_the_wall_clock_steps_backwards() {
        let mut clock = Clock::new();
        let a = clock.now(Some(1000.0));
        let b = clock.now(Some(500.0));
        let d = clock.now(Some(500.0));
        assert_eq!(a, 1000.0);
        assert!(
            b > a,
            "a backward wall step must not produce a smaller stamp"
        );
        assert_eq!(b, 1001.0);
        assert!(d > b, "every call strictly increases");
        assert_eq!(clock.peek(), d);
    }

    #[test]
    fn a_slow_poll_never_overwrites_a_newer_pushed_live_event() {
        // Poll requested (at=10) in flight; a pushed live event arrives (at=20);
        // then the poll resolves with its OLD request stamp.
        let poll = Stamped::new(10.0, "poll");
        let pushed = Stamped::new(20.0, "live");
        assert_eq!(apply_snapshot(None, Some(&pushed)), Some(&pushed));
        assert_eq!(apply_snapshot(Some(&pushed), Some(&poll)), Some(&pushed));
        assert!(!order_wins(Some(&pushed), Some(&poll)));
        assert!(order_wins(Some(&pushed), Some(&Stamped::new(21.0, "live"))));
    }

    #[test]
    fn a_live_event_stamped_in_the_same_millisecond_as_a_poll_wins() {
        let poll = Stamped::new(100.0, "poll");
        let live_same_ms = Stamped::new(100.0, "live");
        assert!(SOURCE_LIVE > SOURCE_HYDRATE && SOURCE_HYDRATE > SOURCE_POLL);
        assert!(order_wins(Some(&poll), Some(&live_same_ms)));
        assert!(!order_wins(Some(&live_same_ms), Some(&poll)));
        assert!(order_wins(
            Some(&Stamped::new(100.0, "hydrate")),
            Some(&live_same_ms)
        ));
    }

    #[test]
    fn same_source_on_a_tie_the_last_arrival_wins() {
        let a = Stamped::with_seq(5.0, "live", 1);
        let b = Stamped::with_seq(5.0, "live", 2);
        assert!(order_wins(Some(&a), Some(&b)));
        assert!(!order_wins(Some(&b), Some(&a)));
    }

    #[test]
    fn an_older_stamp_never_wins_for_any_source_combination() {
        assert!(!order_wins(
            Some(&Stamped::new(50.0, "poll")),
            Some(&Stamped::new(49.0, "live"))
        ));
        let hydrate = Stamped::new(50.0, "hydrate");
        let old_live = Stamped::new(1.0, "live");
        assert_eq!(
            apply_snapshot(Some(&hydrate), Some(&old_live)),
            Some(&hydrate)
        );
        assert_eq!(source_precedence("poll"), 0);
        assert_eq!(source_precedence("hydrate"), 1);
        assert_eq!(source_precedence("live"), 2);
    }
}
