//! The Scan screen's whole state, decided from three sources: the live event
//! stream, the `scan_status` read the screen makes on entry, and the album
//! record.
//!
//! The rule: a live snapshot is trusted only for the album the engine calls
//! active, and only when it wins the ordering guard over the hydration read
//! (otherwise an older read would be rendered even though a newer event is in
//! hand).
//!
//! Port of `frontend/src/lib/scanStatus.mjs`.
//!
//! The ordering guard lives here too (a port of `snapshotOrder.mjs`, lane P2's
//! file): `scan_status` needs it and `run_snapshot` re-uses it. When P2 lands
//! `snapshot_order.rs`, move these items there and re-export.

use std::cell::Cell;

use crate::types::{Job, ScanProgress, ScanStatus};

const TERMINAL: [&str; 4] = ["done", "done_errors", "stopped", "error"];

fn is_terminal(state: &str) -> bool {
    TERMINAL.contains(&state)
}

/// A source's precedence when two updates carry the same logical stamp.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Source {
    #[default]
    Poll,
    Hydrate,
    Live,
}

impl Source {
    pub fn rank(self) -> i32 {
        match self {
            Source::Poll => 0,
            Source::Hydrate => 1,
            Source::Live => 2,
        }
    }

    pub fn from_id(id: &str) -> Source {
        match id {
            "hydrate" => Source::Hydrate,
            "live" => Source::Live,
            _ => Source::Poll,
        }
    }
}

/// One stamped update. `at` is the monotonic logical time; `seq` breaks a
/// same-source tie (the last arrival wins).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Stamp {
    pub at: Option<f64>,
    pub source: Source,
    pub seq: Option<i64>,
}

/// A monotonic logical clock. [`LogicalClock::now`] returns a number that
/// tracks wall time but never goes backwards: after a backwards system-clock
/// step it keeps rising by one. Pass the wall time captured at REQUEST time for
/// a poll so its stamp stays low while it is in flight.
#[derive(Debug, Default)]
pub struct LogicalClock {
    last: Cell<f64>,
}

impl LogicalClock {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn now(&self, wall: f64) -> f64 {
        let t = if wall.is_finite() { wall } else { 0.0 };
        let next = t.max(self.last.get() + 1.0);
        self.last.set(next);
        next
    }

    pub fn peek(&self) -> f64 {
        self.last.get()
    }
}

/// Does `incoming` replace `current`?
///  - no current state yet: yes;
///  - a newer request/emit stamp: yes, an older one (slow poll): no;
///  - equal stamp: higher source precedence wins (live > hydrate > poll);
///  - same source and stamp: the last arrival wins.
pub fn order_wins(current: Option<&Stamp>, incoming: Option<&Stamp>) -> bool {
    let Some(current) = current else { return true };
    let Some(incoming) = incoming else {
        return false;
    };
    let a = incoming
        .at
        .filter(|at| at.is_finite())
        .unwrap_or(f64::NEG_INFINITY);
    let b = current
        .at
        .filter(|at| at.is_finite())
        .unwrap_or(f64::NEG_INFINITY);
    if a != b {
        return a > b;
    }
    let sa = incoming.source.rank();
    let sb = current.source.rank();
    if sa != sb {
        return sa > sb;
    }
    incoming.seq.unwrap_or(0) >= current.seq.unwrap_or(0)
}

/// The winner of two stamped updates (`incoming` when it wins, else `current`).
pub fn apply_snapshot(current: Option<Stamp>, incoming: Option<Stamp>) -> Option<Stamp> {
    if order_wins(current.as_ref(), incoming.as_ref()) {
        incoming
    } else {
        current
    }
}

/// The `scan_status` read the screen makes on entry, with the album it was read
/// for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hydrate {
    pub status: Option<ScanStatus>,
    pub at: f64,
    pub job_id: Option<i64>,
}

/// One live `scan-progress` event for an album.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiveScan {
    pub progress: Option<ScanProgress>,
    pub at: f64,
}

/// The scan state an album's stored status implies when nothing live answers.
pub fn state_from_job(job: Option<&Job>, progress: Option<&ScanProgress>) -> String {
    if let Some(progress) = progress {
        if !progress.state.is_empty() && progress.state != "running" {
            return progress.state.clone();
        }
    }
    let Some(job) = job else {
        return "idle".to_string();
    };
    match job.status.as_str() {
        "done_errors" => "done_errors",
        "error" => "error",
        "queued" => "queued",
        "done" => "done",
        // `scanning` without the engine's active slot, `stopped`, `incomplete`
        // and an album only indexed are all work that stopped where it was.
        _ => "stopped",
    }
    .to_string()
}

/// The Scan screen's view: the state, the snapshot to draw (none when there is
/// none), and the album's counts for the summary card.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScanView {
    pub source: &'static str,
    pub state: String,
    pub progress: Option<ScanProgress>,
    pub queue_position: Option<i64>,
    pub errors: i64,
    pub error_samples: Vec<String>,
    pub resume_stage: Option<String>,
    pub paused: bool,
    pub terminal: bool,
}

/// `hydrate` is the `scan_status` read; `live` is `scanLive[job.id]`. Returns
/// the state, the snapshot to draw (none when there is none), and the album's
/// counts for the summary card.
pub fn scan_view(
    job: Option<&Job>,
    live: Option<&LiveScan>,
    hydrate: Option<&Hydrate>,
    active_job: Option<i64>,
) -> ScanView {
    // Ignore hydration responses for a different album so switching albums never
    // briefly displays the previous album's counts.
    let hydrate_mine = hydrate
        .filter(|hydrate| hydrate.job_id.is_none() || hydrate.job_id == job.map(|job| job.id));
    let reported = hydrate_mine.and_then(|hydrate| hydrate.status.as_ref());
    let reported_at = hydrate_mine.map(|hydrate| hydrate.at).unwrap_or(0.0);
    let live_progress = live.and_then(|live| live.progress.as_ref());
    // Live event vs a slower `scan_status` read: the shared ordering guard. A
    // live event stamped in the SAME millisecond as the read now wins, and a
    // slow poll can never outrank a newer pushed event.
    let live_stamp = live_progress.map(|_| Stamp {
        at: Some(live.map(|live| live.at).unwrap_or(0.0)),
        source: Source::Live,
        seq: None,
    });
    let report_stamp = reported.map(|_| Stamp {
        at: Some(reported_at),
        source: Source::Hydrate,
        seq: None,
    });
    let live_wins = live_progress.is_some()
        && job.is_some()
        && active_job.is_some()
        && job.map(|job| job.id) == active_job
        && order_wins(report_stamp.as_ref(), live_stamp.as_ref());
    let progress = if live_wins {
        live_progress.cloned()
    } else {
        reported.and_then(|reported| reported.progress.clone())
    };
    let source = if live_wins {
        "live"
    } else if reported
        .map(|reported| reported.progress.is_some())
        .unwrap_or(false)
    {
        "status"
    } else {
        "job"
    };
    let reported_state = reported
        .map(|reported| reported.state.as_str())
        .unwrap_or("");
    let reported_known = !reported_state.is_empty();
    let mut state;
    // A reported terminal state wins even while the engine's active slot is
    // still clearing, so a reported error or completion is never masked as
    // running.
    if reported_known
        && is_terminal(reported_state)
        && (job.map(|job| job.id) == active_job || active_job.is_none())
    {
        state = reported_state.to_string();
    } else if job.map(|job| job.id) == active_job && active_job.is_some() {
        state = "running".to_string();
    } else if reported_known && reported_state != "running" {
        state = reported_state.to_string();
    } else {
        state = state_from_job(job, progress.as_ref());
    }
    // A `running` snapshot that is no longer the active album is a run that
    // ended (or a crash): the screen offers the resume, not a frozen bar.
    if state == "running" && job.map(|job| job.id) != active_job {
        state = "stopped".to_string();
    }
    let errors = reported
        .map(|reported| reported.errors)
        .or_else(|| job.map(|job| job.errors.unwrap_or(0)))
        .unwrap_or(0);
    let error_samples = reported
        .map(|reported| reported.error_samples.clone())
        .or_else(|| job.map(|job| job.error_samples.clone()))
        .unwrap_or_default();
    ScanView {
        source,
        terminal: is_terminal(&state),
        state,
        progress,
        queue_position: reported.and_then(|reported| reported.queue_position),
        errors,
        error_samples,
        resume_stage: reported.and_then(|reported| reported.resume_stage.clone()),
        paused: reported.map(|reported| reported.paused).unwrap_or(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ScanStatus;

    fn job(id: i64, status: &str) -> Job {
        Job {
            id,
            status: status.to_string(),
            total: 100,
            done: 40,
            label: format!("Album {id}"),
            ..Default::default()
        }
    }

    fn snap(id: i64, state: &str) -> ScanProgress {
        ScanProgress {
            job_id: id,
            state: state.to_string(),
            stage: "read".to_string(),
            done: 40,
            total: 100,
            ..Default::default()
        }
    }

    fn hydrate(status: Option<ScanStatus>, at: f64) -> Hydrate {
        Hydrate {
            status,
            at,
            job_id: None,
        }
    }

    // Not ported: the JS test `a card opens the worker screen while its scan is
    // live, waiting, stopped or failed` asserts `openJobPage` from
    // `navigation.mjs`, which is lane P2's file (`navigation.rs`).

    #[test]
    fn a_live_event_newer_than_the_entry_read_is_what_the_screen_draws() {
        let job = job(3, "scanning");
        let live = LiveScan {
            progress: Some(snap(3, "running")),
            at: 200.0,
        };
        let hydrate = hydrate(
            Some(ScanStatus {
                state: "running".into(),
                progress: Some(snap(3, "running")),
                ..Default::default()
            }),
            100.0,
        );
        let view = scan_view(Some(&job), Some(&live), Some(&hydrate), Some(3));
        assert_eq!(view.source, "live");
        assert_eq!(view.state, "running");
        assert_eq!(
            view.progress.as_ref().map(|p| p.stage.as_str()),
            Some("read")
        );
    }

    #[test]
    fn the_entry_read_beats_a_live_event_that_arrived_before_it() {
        let job = job(3, "scanning");
        let live = LiveScan {
            progress: Some(snap(3, "running")),
            at: 100.0,
        };
        let hydrate = hydrate(
            Some(ScanStatus {
                state: "running".into(),
                progress: Some(snap(3, "running")),
                ..Default::default()
            }),
            200.0,
        );
        let view = scan_view(Some(&job), Some(&live), Some(&hydrate), Some(3));
        assert_eq!(view.source, "status");
        assert_eq!(view.state, "running");
        assert!(view.progress.is_some());
    }

    #[test]
    fn a_live_event_for_another_album_is_never_drawn() {
        let job = job(4, "stopped");
        let live = LiveScan {
            progress: Some(snap(4, "running")),
            at: 200.0,
        };
        let view = scan_view(Some(&job), Some(&live), None, Some(9));
        assert_eq!(view.source, "job");
        assert_eq!(view.state, "stopped");
        assert_eq!(view.progress, None);
        assert_eq!(view.errors, 0);
    }

    #[test]
    fn a_queued_album_says_where_it_is_in_line() {
        let job = job(5, "queued");
        let hydrate = hydrate(
            Some(ScanStatus {
                state: "queued".into(),
                progress: None,
                queue_position: Some(2),
                errors: 0,
                error_samples: Vec::new(),
                resume_stage: None,
                paused: false,
            }),
            100.0,
        );
        let view = scan_view(Some(&job), None, Some(&hydrate), Some(3));
        assert_eq!(view.state, "queued");
        assert_eq!(view.queue_position, Some(2));
        assert_eq!(view.progress, None);
        assert!(!view.terminal);
    }

    #[test]
    fn a_running_snapshot_the_engine_no_longer_holds_reads_as_stopped() {
        let job = job(6, "scanning");
        let live = LiveScan {
            progress: Some(snap(6, "running")),
            at: 50.0,
        };
        let hydrate = hydrate(
            Some(ScanStatus {
                state: "running".into(),
                progress: Some(snap(6, "running")),
                ..Default::default()
            }),
            100.0,
        );
        let view = scan_view(Some(&job), Some(&live), Some(&hydrate), None);
        assert_eq!(
            view.state, "stopped",
            "a crash or a finished run offers the resume, not a frozen bar"
        );
    }

    #[test]
    fn a_finished_album_is_summarised_from_its_record_with_its_unreadable_frames() {
        let finished = Job {
            errors: Some(2),
            error_samples: vec!["a.cr3: unsupported RAW".into()],
            ..job(7, "done_errors")
        };
        let hydrate = hydrate(
            Some(ScanStatus {
                state: "done_errors".into(),
                progress: None,
                queue_position: None,
                errors: 2,
                error_samples: finished.error_samples.clone(),
                resume_stage: Some("scan".into()),
                paused: false,
            }),
            100.0,
        );
        let view = scan_view(Some(&finished), None, Some(&hydrate), None);
        assert_eq!(view.state, "done_errors");
        assert_eq!(view.progress, None);
        assert_eq!(view.errors, 2);
        assert_eq!(view.error_samples, ["a.cr3: unsupported RAW"]);
        assert_eq!(view.resume_stage.as_deref(), Some("scan"));
        assert!(view.terminal);
    }

    #[test]
    fn the_album_record_classifies_its_own_state_when_nothing_live_answers() {
        assert_eq!(
            state_from_job(Some(&job(1, "indexed")), None),
            "stopped",
            "an indexed album still has the cull to run"
        );
        assert_eq!(state_from_job(Some(&job(1, "done")), None), "done");
        assert_eq!(state_from_job(Some(&job(1, "scanning")), None), "stopped");
        assert_eq!(state_from_job(None, None), "idle");
    }
}
