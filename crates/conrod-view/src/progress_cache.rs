//! A bounded cache of each album's newest progress payload. A long session
//! opens many albums, and every identify snapshot carries a decider feed with
//! recent answers, so an unbounded map only grows.
//!
//! Port of `frontend/src/lib/progressCache.mjs`. The payload is any live
//! snapshot with a job id and a state: the scan's `ScanProgress` and the
//! identify run's `IdentifyLive` share the same eviction rule.

use std::collections::HashMap;

use crate::types::{IdentifyLive, ScanProgress};

/// How many albums keep their last payload. The running one and the newest are
/// never evicted.
pub const PROGRESS_KEEP: usize = 6;

/// What the cache needs to know about a payload: which album it belongs to and
/// whether that album is still running.
pub trait ProgressPayload: Clone {
    fn job_id(&self) -> i64;
    fn state(&self) -> &str;
}

impl ProgressPayload for ScanProgress {
    fn job_id(&self) -> i64 {
        self.job_id
    }

    fn state(&self) -> &str {
        &self.state
    }
}

impl ProgressPayload for IdentifyLive {
    fn job_id(&self) -> i64 {
        self.job_id
    }

    fn state(&self) -> &str {
        &self.state
    }
}

/// The next cache: payloads by album, and the album ids oldest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProgressCache<T> {
    pub all: HashMap<i64, T>,
    pub order: Vec<i64>,
}

/// Remember `payload` (keyed by its job id) and evict the oldest FINISHED
/// albums beyond `limit`. `order` lists job ids oldest first. Returns the next
/// `{ all, order }`; the inputs are not changed.
pub fn remember_progress<T: ProgressPayload>(
    all: &HashMap<i64, T>,
    order: &[i64],
    payload: &T,
    limit: usize,
) -> ProgressCache<T> {
    let id = payload.job_id();
    let mut next_order: Vec<i64> = order.iter().copied().filter(|old| *old != id).collect();
    next_order.push(id);
    let mut next: HashMap<i64, T> = all.clone();
    next.insert(id, payload.clone());
    let mut excess = next_order.len() as i64 - (limit.max(1)) as i64;
    let mut kept: Vec<i64> = Vec::new();
    for old in next_order {
        // Oldest first: a finished, older album goes; the running one and this
        // payload stay.
        let evictable = next
            .get(&old)
            .map(|album| album.state() != "running")
            .unwrap_or(true);
        if excess > 0 && old != id && evictable {
            next.remove(&old);
            excess -= 1;
        } else {
            kept.push(old);
        }
    }
    ProgressCache {
        all: next,
        order: kept,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(job_id: i64, state: &str) -> ScanProgress {
        ScanProgress {
            job_id,
            state: state.to_string(),
            ..Default::default()
        }
    }

    fn identify(job_id: i64, state: &str) -> IdentifyLive {
        IdentifyLive {
            job_id,
            state: state.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn scan_payloads_keep_the_running_album_and_the_newest_and_evict_finished_ones() {
        let mut all = HashMap::new();
        let mut order = Vec::new();
        for (id, state) in [(1, "done"), (2, "done"), (3, "running")] {
            let payload = scan(id, state);
            let next = remember_progress(&all, &order, &payload, 3);
            all = next.all;
            order = next.order;
        }
        assert_eq!(order, [1, 2, 3]);
        // One more finished album: the oldest finished one goes, the running
        // one stays.
        let next = remember_progress(&all, &order, &scan(4, "done"), 3);
        assert_eq!(next.order, [2, 3, 4]);
        assert_eq!(next.all.keys().copied().collect::<Vec<_>>().len(), 3);
        assert!(next.all.contains_key(&3), "the running album is kept");
        assert!(next.all.contains_key(&4), "the newest payload is kept");
        assert!(!next.all.contains_key(&1), "the oldest finished album went");
    }

    #[test]
    fn identify_payloads_use_the_same_rule_so_a_finished_run_does_not_grow_the_map() {
        let mut all = HashMap::new();
        let mut order = Vec::new();
        for id in 1..=PROGRESS_KEEP as i64 {
            let next = remember_progress(&all, &order, &identify(id, "done"), PROGRESS_KEEP);
            all = next.all;
            order = next.order;
        }
        assert_eq!(all.len(), PROGRESS_KEEP);
        // The running album is never evicted, however old it is.
        let next = remember_progress(&all, &order, &identify(100, "running"), PROGRESS_KEEP);
        all = next.all;
        order = next.order;
        let next = remember_progress(&all, &order, &identify(101, "done"), PROGRESS_KEEP);
        assert_eq!(next.all.len(), PROGRESS_KEEP);
        assert!(next.all.contains_key(&100), "the running album survives");
        assert!(next.all.contains_key(&101), "the newest survives");
        assert_eq!(next.order.last(), Some(&101));
    }

    #[test]
    fn a_payload_that_is_remembered_again_moves_to_the_newest_without_duplicating() {
        let all = HashMap::new();
        let first = remember_progress(&all, &[], &identify(7, "done"), PROGRESS_KEEP);
        let second = remember_progress(
            &first.all,
            &first.order,
            &identify(7, "running"),
            PROGRESS_KEEP,
        );
        assert_eq!(second.order, [7]);
        assert_eq!(second.all[&7].state, "running");
    }
}
