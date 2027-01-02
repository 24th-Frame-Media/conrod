//! The reads engine adoption makes once and shares.
//!
//! Adoption installs the Library page, the Review bar, body and inspector on
//! the window's thread, and each used to ask the engine for the same rows on
//! its own: `bootstrap` for settings and the album list (and `bootstrap`
//! itself answers with `jobs` and `status`), then the first album's whole
//! `review` payload for both the body and the inspector. On a real library
//! every `jobs` reply runs four `images` subqueries per album and `review`
//! reads every frame, so those repeats were a seconds-long stall on the
//! window's thread.
//!
//! [`Adoption`] carries one read of `bootstrap` and one of an album's review
//! to the screens installed at adoption. `main` has it read on the existing
//! engine-opening worker before the engine is published, so the window's
//! thread never runs the query itself and adoption cannot race the worker.
//! The snapshot is not pinned to the first album: the shell's open job
//! selects the row, and a screen given an album other than the one prefetched
//! reads that album (the only re-read left).
//!
//! A `bootstrap` failure leaves no snapshot: `main` retries the read once on
//! adoption (as it always did) and the screens keep their own reads as the
//! last fallback. An album switch later still goes through the Review body's
//! own refresh and the inspector's payload re-read; this snapshot is never
//! consulted again.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use conrod_view::review::{build_facts, ReviewFrameFacts};
use conrod_view::review_types::ReviewPayload;
use conrod_view::stacks::keeper_ids;
use serde_json::{json, Value};

use super::EngineApi;

/// The per-frame facts and keeper set derived from a review payload.
fn derive(review: &ReviewPayload) -> (HashMap<i64, ReviewFrameFacts>, HashSet<i64>) {
    let facts = build_facts(review);
    let keepers = keeper_ids(&review.frames, &facts);
    (facts, keepers)
}

/// What adoption reads once and shares.
#[derive(Clone, Debug, Default)]
pub struct Adoption {
    /// The engine's `bootstrap` reply: `settings`, `jobs`, `status` and the
    /// rest of the first paint.
    pub bootstrap: Value,
    /// The album the shared `review` is for, or `-1` when there is none.
    pub album: i64,
    /// `album`'s payload; empty when there is no album.
    pub review: ReviewPayload,
    /// Per-frame review facts derived on the adoption worker, so the window
    /// thread does not pay the full-album pass when Review and the inspector
    /// are installed.
    pub facts: HashMap<i64, ReviewFrameFacts>,
    /// The keeper set derived alongside `facts`.
    pub keepers: HashSet<i64>,
}

impl Adoption {
    /// Read start-up's shared payload on the engine-opening worker: one
    /// `bootstrap` and one review for `wanted` (the shell's open album, when
    /// it names one) or the first album. `None` when `bootstrap` fails or
    /// carries no album list, so the caller falls back to the synchronous
    /// path it used before.
    pub fn prefetch(engine: &Arc<dyn EngineApi>, wanted: Option<i64>) -> Option<Adoption> {
        let bootstrap = engine.call("bootstrap", json!({})).ok()?;
        if !bootstrap.get("jobs").is_some_and(Value::is_array) {
            return None;
        }
        Some(Self::from_bootstrap(bootstrap, engine, wanted))
    }

    /// Build the snapshot from a `bootstrap` reply already in hand (`main`
    /// reads one for `user_profile`) and one `review` read for the album
    /// `wanted` names, else the first. Used on adoption when the worker's
    /// prefetch failed.
    pub fn from_bootstrap(
        bootstrap: Value,
        engine: &Arc<dyn EngineApi>,
        wanted: Option<i64>,
    ) -> Adoption {
        let album = job_row(
            bootstrap
                .get("jobs")
                .and_then(Value::as_array)
                .map(|jobs| jobs.as_slice())
                .unwrap_or_default(),
            wanted,
        )
        .and_then(|job| job.get("id").and_then(Value::as_i64))
        .unwrap_or(-1);
        let review = if album < 0 {
            ReviewPayload::default()
        } else {
            engine.review(album).unwrap_or_default()
        };
        let (facts, keepers) = if album < 0 {
            (HashMap::new(), HashSet::new())
        } else {
            derive(&review)
        };
        Adoption {
            bootstrap,
            album,
            review,
            facts,
            keepers,
        }
    }

    /// The album rows `bootstrap` carried; `None` when it carried none (the
    /// caller then asks the engine, as it used to).
    pub fn jobs(&self) -> Option<&[Value]> {
        self.bootstrap
            .get("jobs")
            .and_then(Value::as_array)
            .map(|jobs| jobs.as_slice())
    }

    /// The row `wanted` names out of the shared jobs, else the first when the
    /// shell named none; `None` when the list no longer holds `wanted`.
    #[cfg(test)]
    pub fn job_for(&self, wanted: Option<i64>) -> Option<Value> {
        job_row(self.jobs().unwrap_or_default(), wanted)
    }

    /// `bootstrap.settings`, as the Review body and the inspector read it at
    /// install.
    pub fn settings(&self) -> Value {
        self.bootstrap
            .get("settings")
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// The shared payload when `album` is the one prefetched, else a read of
    /// `album` -- a screen whose shell job differs from the prefetch's first
    /// album must not draw another album's frames.
    #[cfg(test)]
    pub fn review_for(&self, album: i64, engine: &Arc<dyn EngineApi>) -> ReviewPayload {
        if album == self.album {
            self.review.clone()
        } else {
            engine.review(album).unwrap_or_default()
        }
    }

    /// The payload with its facts and keepers for `album`: the prefetched
    /// derivations when available, else a fresh derivation. A mismatched
    /// album is read and derived here.
    pub fn parts_for(
        &self,
        album: i64,
        engine: &Arc<dyn EngineApi>,
    ) -> (ReviewPayload, HashMap<i64, ReviewFrameFacts>, HashSet<i64>) {
        if album == self.album && (self.review.frames.is_empty() || !self.facts.is_empty()) {
            return (
                self.review.clone(),
                self.facts.clone(),
                self.keepers.clone(),
            );
        }
        let review = if album == self.album {
            self.review.clone()
        } else {
            engine.review(album).unwrap_or_default()
        };
        let (facts, keepers) = derive(&review);
        (review, facts, keepers)
    }
}

/// The album row `wanted` names, else the first when the shell named none.
/// A `wanted` id the list no longer holds yields `None`: a stale open album
/// must not fall back to another album's row.
pub fn job_row(jobs: &[Value], wanted: Option<i64>) -> Option<Value> {
    match wanted {
        Some(id) => jobs
            .iter()
            .find(|job| job.get("id").and_then(Value::as_i64) == Some(id))
            .cloned(),
        None => jobs.first().cloned(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use super::*;
    use crate::bridge::Snapshots;

    fn job(id: i64) -> Value {
        json!({ "id": id, "label": format!("Album {id}"), "status": "done" })
    }

    fn payload(id: i64) -> ReviewPayload {
        ReviewPayload {
            frames: vec![conrod_view::types::Frame {
                id,
                ..conrod_view::types::Frame::default()
            }],
            detections: Vec::new(),
            taste_head: false,
            newest_after_id: 0,
            dealer_checklist: None,
            dealer_car_info: None,
            workflow: None,
        }
    }

    /// Counts the three reads adoption touches, so a shared snapshot can be
    /// proved to cost one `bootstrap` and one `review`.
    struct Counting {
        bootstrap: AtomicUsize,
        review: AtomicUsize,
        fail_bootstrap: bool,
        reviewed: Mutex<Vec<i64>>,
    }

    impl Counting {
        fn new() -> Arc<Counting> {
            Arc::new(Counting {
                bootstrap: AtomicUsize::new(0),
                review: AtomicUsize::new(0),
                fail_bootstrap: false,
                reviewed: Mutex::new(Vec::new()),
            })
        }

        fn failing() -> Arc<Counting> {
            Arc::new(Counting {
                bootstrap: AtomicUsize::new(0),
                review: AtomicUsize::new(0),
                fail_bootstrap: true,
                reviewed: Mutex::new(Vec::new()),
            })
        }

        fn count(&self) -> (usize, usize) {
            (
                self.bootstrap.load(Ordering::SeqCst),
                self.review.load(Ordering::SeqCst),
            )
        }

        fn reviewed(&self) -> Vec<i64> {
            self.reviewed
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        }
    }

    impl EngineApi for Counting {
        fn call(&self, action: &str, _args: Value) -> anyhow::Result<Value> {
            if action == "bootstrap" {
                self.bootstrap.fetch_add(1, Ordering::SeqCst);
                if self.fail_bootstrap {
                    return Err(anyhow::anyhow!("library is locked"));
                }
                return Ok(json!({
                    "settings": { "user_profile": null },
                    "jobs": [job(2), job(1)],
                    "status": { "activeJob": null, "queue": [] },
                }));
            }
            Ok(json!({}))
        }
        fn thumb_path(&self, _image: i64) -> Option<PathBuf> {
            None
        }
        fn preview_path(&self, _image: i64) -> Option<PathBuf> {
            None
        }
        fn crop_path(&self, _detection: i64) -> Option<PathBuf> {
            None
        }
        fn cover_path(&self, _job: i64, _full: bool) -> Option<PathBuf> {
            None
        }
        fn review(&self, album: i64) -> anyhow::Result<ReviewPayload> {
            self.review.fetch_add(1, Ordering::SeqCst);
            self.reviewed
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(album);
            Ok(payload(album))
        }
        fn snapshots(&self) -> Snapshots {
            Snapshots::default()
        }
    }

    #[test]
    fn prefetch_reads_bootstrap_and_the_first_album_once() {
        let engine = Counting::new();
        let api: Arc<dyn EngineApi> = engine.clone();
        let adopt = Adoption::prefetch(&api, None).expect("bootstrap answered");
        assert_eq!(engine.count(), (1, 1), "one bootstrap, one review");
        assert_eq!(adopt.album, 2, "the newest job, not the list order's tail");
        assert_eq!(adopt.jobs().map(|jobs| jobs.len()), Some(2));
        assert_eq!(adopt.review.frames[0].id, 2);
    }

    #[test]
    fn a_named_job_selects_its_own_row_and_payload() {
        let engine = Counting::new();
        let api: Arc<dyn EngineApi> = engine.clone();
        let adopt = Adoption::prefetch(&api, Some(1)).expect("bootstrap answered");
        assert_eq!(engine.count(), (1, 1), "still one bootstrap and one review");
        assert_eq!(adopt.album, 1, "the shell's album, not jobs[0]");
        assert_eq!(adopt.review.frames[0].id, 1);
        assert_eq!(engine.reviewed(), [1]);
        assert_eq!(
            adopt.job_for(Some(1)).and_then(|job| job["id"].as_i64()),
            Some(1)
        );
        assert_eq!(
            adopt.job_for(None).and_then(|job| job["id"].as_i64()),
            Some(2),
            "the shell naming none still opens the first job"
        );
        assert_eq!(adopt.job_for(Some(99)), None, "a stale id has no row");
    }

    #[test]
    fn prefetch_derives_the_album_facts_and_keepers_once() {
        let engine = Counting::new();
        let api: Arc<dyn EngineApi> = engine.clone();
        let adopt = Adoption::prefetch(&api, None).expect("bootstrap answered");
        assert_eq!(engine.count(), (1, 1));
        assert!(
            adopt.facts.contains_key(&2),
            "the prefetched album's facts are ready off the window thread"
        );
        let (_, facts, keepers) = adopt.parts_for(2, &api);
        assert!(facts.contains_key(&2));
        assert_eq!(engine.count(), (1, 1), "cached facts need no reread");
        let _ = keepers;
    }

    #[test]
    fn a_matching_album_shares_the_payload_and_only_another_reads() {
        let engine = Counting::new();
        let api: Arc<dyn EngineApi> = engine.clone();
        let adopt = Adoption::prefetch(&api, None).expect("bootstrap answered");
        assert_eq!(engine.count(), (1, 1));

        // The shell's album is the prefetched one: no second read.
        let shared = adopt.review_for(2, &api);
        assert_eq!(shared.frames[0].id, 2);
        assert_eq!(engine.count(), (1, 1), "the shared payload cost nothing");

        // A different album is read for itself, not drawn from the snapshot.
        let other = adopt.review_for(1, &api);
        assert_eq!(other.frames[0].id, 1);
        assert_eq!(engine.count(), (1, 2), "one read for the other album");
        assert_eq!(engine.reviewed(), [2, 1]);
    }

    #[test]
    fn a_bootstrap_failure_leaves_no_snapshot() {
        let engine = Counting::failing();
        let api: Arc<dyn EngineApi> = engine.clone();
        assert!(Adoption::prefetch(&api, None).is_none());
        assert_eq!(engine.count(), (1, 0), "no review read without a list");
        assert!(engine.reviewed().is_empty());
    }
}
