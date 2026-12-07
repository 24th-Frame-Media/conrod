//! A bounded cache of each album's newest progress payload. A long session
//! opens many albums, and every identify snapshot carries a decider feed with
//! recent answers, so an unbounded map only grows.
//!
//! Port of `frontend/src/lib/progressCache.mjs`.

use std::collections::HashMap;

use crate::types::ScanProgress;

/// How many albums keep their last payload. The running one and the newest are
/// never evicted.
pub const PROGRESS_KEEP: usize = 6;

/// The next cache: payloads by album, and the album ids oldest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProgressCache {
    pub all: HashMap<i64, ScanProgress>,
    pub order: Vec<i64>,
}

/// Remember `payload` (keyed by `payload.job_id`) and evict the oldest FINISHED
/// albums beyond `limit`. `order` lists job ids oldest first. Returns the next
/// `{ all, order }`; the inputs are not changed.
pub fn remember_progress(
    all: &HashMap<i64, ScanProgress>,
    order: &[i64],
    payload: &ScanProgress,
    limit: usize,
) -> ProgressCache {
    let id = payload.job_id;
    let mut next_order: Vec<i64> = order.iter().copied().filter(|old| *old != id).collect();
    next_order.push(id);
    let mut next: HashMap<i64, ScanProgress> = all.clone();
    next.insert(id, payload.clone());
    let mut excess = next_order.len() as i64 - (limit.max(1)) as i64;
    let mut kept: Vec<i64> = Vec::new();
    for old in next_order {
        // Oldest first: a finished, older album goes; the running one and this
        // payload stay.
        let evictable = next
            .get(&old)
            .map(|album| album.state != "running")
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
