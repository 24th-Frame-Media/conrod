//! Normalized run snapshot built purely from engine status and live progress.
//!
//! Flowchart nodes, worker lanes, header counters, the TitleBar badge, and the
//! jobs dropdown all read from [`build_run_snapshot`]. Nothing here invents or
//! defaults a stage, worker, or status: `scan_status` plus live events are the
//! authority, and stage ids are carried through stage-agnostically.
//!
//! Port of `frontend/src/lib/runSnapshot.mjs`. The `surface` model is lane P4's
//! `surface.rs` and is not built here yet (see the module's Deviation note in
//! the lane report); everything the snapshot needs before that is present.

use std::collections::HashMap;

use crate::i18n::t;
use crate::ingest::select_lanes;
use crate::scan::order_stages;
use crate::scan_error::ScanFailure;
use crate::scan_status::{scan_view, Hydrate, LiveScan, ScanView};
use crate::stage_state::{parked_stage_ids, scan_paused_from};
use crate::types::{Job, PipelineStage, PipelineWorker, ScanOverall, ScanProgress, Status};

/// Generous last-report window before flagging a worker stalled: cloud vision
/// requests can take 30 s+.
pub const STALL_MS: f64 = 45000.0;

/// A worker whose engine `state` is terminal has finished and LEAVES the grid.
const TERMINAL_WORKER: [&str; 2] = ["done", "failed"];

/// One normalised worker: its engine payload, the step it holds, and the
/// lifecycle state the lane grid draws.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorkerLifecycle {
    pub worker: PipelineWorker,
    pub step: Option<String>,
    pub lifecycle: &'static str,
    pub stalled: bool,
}

impl WorkerLifecycle {
    /// The worker as the grid draws it: a stalled worker carries `state:
    /// stalled`, everything else keeps the engine's state.
    pub fn drawn(&self) -> PipelineWorker {
        let mut worker = self.worker.clone();
        if self.lifecycle == "stalled" {
            worker.state = "stalled".to_string();
        }
        worker
    }
}

/// Normalise a worker into the lifecycle state the lane grid draws.
///
/// Current engines emit `state` (working | paused | done | failed), `step`,
/// `last_report_at` (epoch ms), and `lane`/`worker_index`; legacy engines emit
/// busy | waiting | idle | paused, which map to working.
///  - done / failed  -> lifecycle `done` | `failed` (leaves the grid; result
///    goes to the feed);
///  - paused         -> `paused` (a parked worker is never "stalled");
///  - any active worker past the stall window -> `stalled` with its last step;
///  - otherwise      -> `working`.
///
/// Done-vs-stalled is decided by the engine's `state`; the UI only flags stalled
/// past the window when `last_report_at` is supplied.
pub fn worker_lifecycle(
    worker: Option<&PipelineWorker>,
    now: f64,
    stall_ms: f64,
) -> WorkerLifecycle {
    let Some(worker) = worker else {
        return WorkerLifecycle {
            worker: PipelineWorker {
                state: "idle".to_string(),
                ..Default::default()
            },
            step: None,
            lifecycle: "done",
            stalled: false,
        };
    };
    let state = if worker.state.is_empty() {
        "idle".to_string()
    } else {
        worker.state.to_lowercase()
    };
    let step = worker
        .current
        .as_ref()
        .map(|current| current.step.clone())
        .or_else(|| worker.step.clone());
    if TERMINAL_WORKER.contains(&state.as_str()) {
        return WorkerLifecycle {
            worker: PipelineWorker {
                state,
                ..worker.clone()
            },
            step,
            lifecycle: if worker.state.to_lowercase() == "done" {
                "done"
            } else {
                "failed"
            },
            stalled: false,
        };
    }
    if state == "paused" {
        return WorkerLifecycle {
            worker: PipelineWorker {
                state,
                ..worker.clone()
            },
            step,
            lifecycle: "paused",
            stalled: false,
        };
    }
    let last = worker.last_report_at;
    let stalled = last
        .map(|last| last.is_finite() && stall_ms > 0.0 && (now - last) > stall_ms)
        .unwrap_or(false);
    WorkerLifecycle {
        worker: PipelineWorker {
            state,
            ..worker.clone()
        },
        step,
        lifecycle: if stalled { "stalled" } else { "working" },
        stalled,
    }
}

/// What the lane grid shows: the kept lanes, how many were hidden, and how many
/// are honestly stalled.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ActiveWorkers {
    pub lanes: Vec<PipelineWorker>,
    pub hidden: usize,
    pub stalled: usize,
}

/// The options [`active_workers`] reads.
#[derive(Debug, Clone, Copy)]
pub struct ActiveWorkersOptions<'a> {
    pub now: f64,
    pub stall_ms: f64,
    pub filter: Option<&'a str>,
    pub cap: usize,
    pub all: bool,
    pub paused: bool,
    pub identify: bool,
    pub run_active: bool,
}

impl Default for ActiveWorkersOptions<'_> {
    fn default() -> Self {
        ActiveWorkersOptions {
            now: 0.0,
            stall_ms: STALL_MS,
            filter: None,
            cap: 8,
            all: false,
            paused: false,
            identify: false,
            run_active: true,
        }
    }
}

/// The ONLY workers the lane grid draws. Finished workers (done/failed) are
/// dropped — they leave the grid — and every remaining worker is shown on its
/// real current step. A worker past the last-report window is honestly stalled,
/// never busy. `run_active: false` (run end) clears every stale lane; on a stage
/// transition the authoritative `workers` array simply no longer carries the old
/// stage's lanes, so they cannot survive.
pub fn active_workers(
    workers: Option<&[PipelineWorker]>,
    options: ActiveWorkersOptions<'_>,
) -> ActiveWorkers {
    if !options.run_active {
        return ActiveWorkers::default();
    }
    let list: Vec<PipelineWorker> = workers
        .unwrap_or(&[])
        .iter()
        .map(|worker| worker_lifecycle(Some(worker), options.now, options.stall_ms))
        .filter(|lifecycle| !TERMINAL_WORKER.contains(&lifecycle.lifecycle))
        .map(|lifecycle| lifecycle.drawn())
        .collect();
    let stalled = list
        .iter()
        .filter(|worker| worker.state == "stalled")
        .count();
    let picked = select_lanes(
        Some(&list),
        options.filter,
        options.cap,
        options.all,
        options.paused,
        options.identify,
    );
    ActiveWorkers {
        lanes: picked.lanes,
        hidden: picked.hidden,
        stalled,
    }
}

// ---- Shared status vocabulary for flowchart, badge, and dropdown ----

/// The one canonical short word for each stored run state.
pub const RUN_WORDS: [(&str, &str); 13] = [
    ("running", "Running"),
    ("queued", "Queued"),
    ("paused", "Paused"),
    ("stopped", "Stopped"),
    ("failed", "Failed"),
    ("error", "Failed"),
    ("done", "Done"),
    ("done_errors", "Done"),
    // A stage the photographer parked while the scan itself keeps running.
    ("stage_paused", "Stage paused"),
    // Stored statuses that mean "not actually running any more".
    ("scanning", "Stopped"),
    ("indexed", "Stopped"),
    ("incomplete", "Stopped"),
    ("idle", "Idle"),
];

/// The one canonical short word for a run state.
pub fn run_state_word(state: &str) -> String {
    let lowered = state.to_lowercase();
    let word = RUN_WORDS
        .iter()
        .find(|(key, _)| *key == lowered)
        .map(|(_, word)| *word)
        .unwrap_or("Idle");
    t(word, None, None)
}

/// The colour/tone class shared by status chips and flowchart nodes.
pub fn tone_for(state: &str) -> &'static str {
    match state.to_lowercase().as_str() {
        "running" => "running",
        "paused" | "stage_paused" => "paused",
        "queued" => "queued",
        "failed" | "error" => "error",
        "done" | "done_errors" => "done",
        "skipped" | "stopped" | "scanning" | "indexed" | "incomplete" => "stopped",
        _ => "idle",
    }
}

/// The live chip + progress for one job.
#[derive(Debug, Clone, PartialEq)]
pub struct JobChip {
    pub word: String,
    pub state: String,
    pub tone: &'static str,
    pub progress: Option<f64>,
}

/// The options the chip, the dropdown and the snapshot read.
pub struct ChipOptions<'a> {
    pub active_job: Option<i64>,
    pub queue: &'a [i64],
    pub live_by_job: &'a HashMap<i64, LiveScan>,
    pub paused_job_ids: &'a [i64],
    pub stage_parked_job_ids: &'a [i64],
}

impl Default for ChipOptions<'_> {
    fn default() -> Self {
        static EMPTY: std::sync::OnceLock<HashMap<i64, LiveScan>> = std::sync::OnceLock::new();
        ChipOptions {
            active_job: None,
            queue: &[],
            live_by_job: EMPTY.get_or_init(HashMap::new),
            paused_job_ids: &[],
            stage_parked_job_ids: &[],
        }
    }
}

/// The engine's `overall` when the payload actually carries one. A payload from
/// before `overall` existed deserialises an all-zero default, which the JS saw
/// as no `overall` at all; treating that shape as absent keeps the old
/// fallbacks.
fn overall_of(progress: &ScanProgress) -> Option<&ScanOverall> {
    let overall = &progress.overall;
    if overall.done == 0.0 && overall.total == 0.0 && overall.fraction == 0.0 {
        None
    } else {
        Some(overall)
    }
}

/// The live chip + progress for ONE job, derived only from the single snapshot
/// (status.activeJob, queue and the live events). No component invents a default.
/// `progress` is 0..1 or none. Changing a pushed status or a live event changes
/// the returned chip on the next render — the dropdown updates without opening.
pub fn job_chip(job: Option<&Job>, options: &ChipOptions<'_>) -> JobChip {
    let Some(job) = job else {
        return JobChip {
            word: t("Idle", None, None),
            state: "idle".to_string(),
            tone: "idle",
            progress: None,
        };
    };
    let mut state = if job.status.is_empty() {
        "idle".to_string()
    } else {
        job.status.to_lowercase()
    };
    if options.active_job == Some(job.id) {
        // A parked stage is not a paused scan: the chip says which, and Resume
        // differs.
        state = if options.paused_job_ids.contains(&job.id) {
            "paused".to_string()
        } else if options.stage_parked_job_ids.contains(&job.id) {
            "stage_paused".to_string()
        } else {
            "running".to_string()
        };
    } else if options.queue.contains(&job.id) {
        state = "queued".to_string();
    }
    let mut progress = None;
    if options.active_job == Some(job.id) {
        if let Some(progress_) = options
            .live_by_job
            .get(&job.id)
            .and_then(|live| live.progress.as_ref())
        {
            if let Some(overall) = overall_of(progress_) {
                progress = Some(overall.fraction.clamp(0.0, 1.0));
            } else if progress_.total > 0 {
                progress = Some((progress_.done as f64 / progress_.total as f64).clamp(0.0, 1.0));
            }
        }
    } else if job.total > 0 {
        progress = Some((job.done as f64 / job.total as f64).clamp(0.0, 1.0));
    }
    JobChip {
        word: run_state_word(&state),
        tone: tone_for(&state),
        state,
        progress,
    }
}

/// One row of the TitleBar's jobs dropdown.
#[derive(Debug, Clone, PartialEq)]
pub struct DropdownRow {
    pub id: i64,
    pub label: String,
    pub chip: JobChip,
}

/// The options the dropdown reads.
pub struct DropdownOptions<'a> {
    pub active_job: Option<i64>,
    pub queue: &'a [i64],
    pub live_by_job: &'a HashMap<i64, LiveScan>,
    pub paused_job_ids: &'a [i64],
    pub stage_parked_job_ids: &'a [i64],
    pub limit: usize,
}

impl Default for DropdownOptions<'_> {
    fn default() -> Self {
        DropdownOptions {
            active_job: None,
            queue: &[],
            live_by_job: ChipOptions::default().live_by_job,
            paused_job_ids: &[],
            stage_parked_job_ids: &[],
            limit: 8,
        }
    }
}

/// Recent/active jobs for the TitleBar dropdown, active first, then queued, then
/// newest.
pub fn dropdown_rows(jobs: Option<&[Job]>, options: &DropdownOptions<'_>) -> Vec<DropdownRow> {
    let rank = |job: &Job| {
        if options.active_job == Some(job.id) {
            0
        } else if options.queue.contains(&job.id) {
            1
        } else {
            2
        }
    };
    let mut list: Vec<&Job> = jobs.unwrap_or(&[]).iter().collect();
    list.sort_by(|a, b| {
        rank(a).cmp(&rank(b)).then(
            b.created_at
                .partial_cmp(&a.created_at)
                .unwrap_or(std::cmp::Ordering::Equal),
        )
    });
    let chips = ChipOptions {
        active_job: options.active_job,
        queue: options.queue,
        live_by_job: options.live_by_job,
        paused_job_ids: options.paused_job_ids,
        stage_parked_job_ids: options.stage_parked_job_ids,
    };
    list.into_iter()
        .take(options.limit)
        .map(|job| DropdownRow {
            id: job.id,
            label: job.label.clone(),
            chip: job_chip(Some(job), &chips),
        })
        .collect()
}

// ---- Error binding and stage failures ----

/// Bind a scan-failure seed to the album on screen. A seed with a null job id (an
/// import that failed before an album existed) is shown only while no album is
/// selected so it never leaks onto unrelated albums. A seed with an id shows only
/// on that exact album, preventing cross-album banners or misdirected retries.
pub fn scan_seed_for(seed: Option<&ScanFailure>, job_id: Option<i64>) -> Option<ScanFailure> {
    let seed = seed?;
    match seed.job_id {
        None => job_id.is_none().then(|| seed.clone()),
        Some(id) => (Some(id) == job_id).then(|| seed.clone()),
    }
}

/// A plain reason for a stage that failed, or `""` when the stage is fine. Reads
/// both the current `status`/`error` wire shape and legacy `state`/`failed`/
/// `reason` fields.
///
/// Temporary home: `surface.mjs` is lane P4's file (`surface.rs`).
pub fn stage_failure_reason(stage: Option<&PipelineStage>) -> String {
    let Some(stage) = stage else {
        return String::new();
    };
    let raw = stage
        .status
        .as_deref()
        .or(stage.state.as_deref())
        .unwrap_or("")
        .to_lowercase();
    if raw == "failed" || stage.failed == Some(true) {
        let fallback = t("This step stopped. The activity list says why.", None, None);
        let reason = stage
            .reason
            .clone()
            .or_else(|| stage.error.clone())
            .unwrap_or_else(|| fallback.clone());
        let trimmed = reason.trim();
        return if trimmed.is_empty() {
            fallback
        } else {
            trimmed.to_string()
        };
    }
    String::new()
}

pub fn stage_failed(stage: Option<&PipelineStage>) -> bool {
    !stage_failure_reason(stage).is_empty()
}

/// One failed stage with its plain reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedStage {
    pub id: String,
    pub label: String,
    pub reason: String,
}

/// Every failed stage as `{ id, label, reason }`, in whatever stage ids the
/// engine sent.
pub fn failed_stages(stages: Option<&[PipelineStage]>) -> Vec<FailedStage> {
    stages
        .unwrap_or(&[])
        .iter()
        .filter(|stage| stage_failed(Some(stage)))
        .map(|stage| FailedStage {
            id: stage.id.clone(),
            label: if stage.label.is_empty() {
                stage.id.to_uppercase()
            } else {
                stage.label.clone()
            },
            reason: stage_failure_reason(Some(stage)),
        })
        .collect()
}

// ---- The single snapshot ----

/// The header's one set of counters.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Counters {
    pub done: f64,
    pub total: f64,
    pub fraction: Option<f64>,
    pub stage: Option<String>,
}

/// The badge: the short word, the tone and the run's progress.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Badge {
    pub word: String,
    pub state: String,
    pub tone: &'static str,
    pub progress: Option<f64>,
}

/// Everything the run screens draw, from one snapshot.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunSnapshot {
    pub active_job: Option<i64>,
    /// The SCAN is paused (Pause / Resume scan); never a parked stage.
    pub paused: bool,
    /// Stage ids parked by `stage_pause`: Resume them with the stage control.
    pub parked_stages: Vec<String>,
    pub view: ScanView,
    pub progress: Option<ScanProgress>,
    /// Stage-agnostic, for the flowchart.
    pub stages: Vec<PipelineStage>,
    /// Authoritative, for [`active_workers`].
    pub workers: Vec<PipelineWorker>,
    pub counters: Counters,
    /// Run end / stage transition clears stale lanes.
    pub run_active: bool,
    pub badge: Badge,
    /// TitleBar dropdown.
    pub jobs: Vec<DropdownRow>,
    /// Failed nodes + plain reasons + retry.
    pub failed_stages: Vec<FailedStage>,
    /// Run error banner bound to the correct job.
    pub error: Option<ScanFailure>,
    pub now: f64,
    pub stall_ms: f64,
}

/// The options [`build_run_snapshot`] reads.
pub struct RunOptions<'a> {
    pub status: Option<&'a Status>,
    pub jobs: &'a [Job],
    pub live_by_job: &'a HashMap<i64, LiveScan>,
    /// The open album's `scan_status` read.
    pub hydrate: Option<&'a Hydrate>,
    /// A failed `startScan`.
    pub seed: Option<&'a ScanFailure>,
    /// The album currently on screen.
    pub job_id: Option<i64>,
    pub now: f64,
    pub stall_ms: f64,
}

/// Build the normalized run snapshot from authoritative engine data.
///
/// The active run's view is resolved via [`scan_view`] (hydrate-then-live with
/// the ordering guard). Stages, workers, and counters are taken verbatim from
/// that view's progress so new stages pass through stage-agnostically.
pub fn build_run_snapshot(options: RunOptions<'_>) -> RunSnapshot {
    let status = options.status;
    let active_job = status.and_then(|status| status.active_job);
    let queue: Vec<i64> = status
        .map(|status| status.queue.clone())
        .unwrap_or_default();
    let tasks = status
        .map(|status| status.tasks.clone())
        .unwrap_or_default();
    let target_job_id = options.job_id.or(active_job);
    let live = target_job_id.and_then(|id| options.live_by_job.get(&id));
    let target_record = target_job_id.and_then(|id| options.jobs.iter().find(|job| job.id == id));
    let active_job_record = active_job.and_then(|id| options.jobs.iter().find(|job| job.id == id));
    let view = scan_view(target_record, live, options.hydrate, active_job);
    let progress = view.progress.clone();

    // Whatever stages the snapshot carries, in flow order; nothing is invented.
    let stages = order_stages(
        progress
            .as_ref()
            .map(|progress| progress.pipeline.stages.as_slice()),
    );
    // A parked stage is not a paused scan. The engine marks the parent task
    // paused when a stage parks, so the scan-level pause is the paused tasks no
    // parked stage owns.
    let parked_stages = parked_stage_ids(
        Some(if target_job_id == active_job {
            stages.as_slice()
        } else {
            &[]
        }),
        active_job_record,
        active_job.is_some(),
    );
    let paused = scan_paused_from(Some(&tasks), Some(&parked_stages));
    let paused_job_ids: Vec<i64> = if paused {
        active_job.into_iter().collect()
    } else {
        Vec::new()
    };
    let stage_parked_job_ids: Vec<i64> = if !paused && !parked_stages.is_empty() {
        active_job.into_iter().collect()
    } else {
        Vec::new()
    };
    let workers = progress
        .as_ref()
        .map(|progress| progress.pipeline.workers.clone())
        .unwrap_or_default();
    let overall = progress.as_ref().and_then(overall_of);
    let fallback_done = progress.as_ref().map(|progress| progress.done).unwrap_or(0);
    let fallback_total = progress
        .as_ref()
        .map(|progress| progress.total)
        .or_else(|| target_record.map(|job| job.total))
        .unwrap_or(0);
    let done_value = overall
        .map(|overall| overall.done)
        .unwrap_or(fallback_done as f64);
    let total_value = overall
        .map(|overall| overall.total)
        .unwrap_or(fallback_total as f64);
    let counters = Counters {
        done: if done_value.is_finite() {
            done_value
        } else {
            0.0
        },
        total: if total_value.is_finite() {
            total_value
        } else {
            0.0
        },
        fraction: overall.map(|overall| overall.fraction.clamp(0.0, 1.0)),
        stage: progress
            .as_ref()
            .map(|progress| progress.stage.clone())
            .filter(|stage| !stage.is_empty()),
    };

    let run_active = view.state == "running";
    let chips = ChipOptions {
        active_job,
        queue: &queue,
        live_by_job: options.live_by_job,
        paused_job_ids: &paused_job_ids,
        stage_parked_job_ids: &stage_parked_job_ids,
    };
    let badge = match active_job_record {
        Some(job) => {
            let chip = job_chip(Some(job), &chips);
            Badge {
                word: chip.word,
                state: chip.state,
                tone: chip.tone,
                progress: chip.progress,
            }
        }
        None => Badge {
            word: run_state_word(&view.state),
            state: view.state.clone(),
            tone: tone_for(&view.state),
            progress: counters.fraction,
        },
    };
    let jobs = dropdown_rows(
        Some(options.jobs),
        &DropdownOptions {
            active_job,
            queue: &queue,
            live_by_job: options.live_by_job,
            paused_job_ids: &paused_job_ids,
            stage_parked_job_ids: &stage_parked_job_ids,
            limit: 8,
        },
    );
    RunSnapshot {
        active_job,
        paused,
        parked_stages,
        view,
        progress,
        stages: stages.clone(),
        workers,
        counters,
        run_active,
        badge,
        jobs,
        failed_stages: failed_stages(Some(&stages)),
        error: scan_seed_for(options.seed, options.job_id),
        now: options.now,
        stall_ms: options.stall_ms,
    }
}

/// Export `stage_status` for callers that want the snapshot's per-stage word.
pub use crate::scan::stage_status as snapshot_stage_status;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan_status::{apply_snapshot, order_wins, LogicalClock, Source, Stamp};
    use crate::types::{ScanFound, ScanPipeline, Task};

    const NOW: f64 = 60000.0;
    const STALL: f64 = 45000.0;

    // ---- Ordering guard (§6.1, audit P2-1 / P2-6) ----

    #[test]
    fn make_clock_is_monotonic_even_when_the_wall_clock_steps_backwards() {
        let c = LogicalClock::new();
        let a = c.now(1000.0);
        let b = c.now(500.0); // NTP correction / backward step
        let d = c.now(500.0);
        assert_eq!(a, 1000.0);
        assert!(
            b > a,
            "a backward wall step must not produce a smaller stamp"
        );
        assert_eq!(b, 1001.0);
        assert!(d > b, "every call strictly increases");
        assert_eq!(c.peek(), d);
    }

    #[test]
    fn a_slow_poll_never_overwrites_a_newer_pushed_live_event() {
        // Poll requested (at=10) in flight; a pushed live event arrives (at=20);
        // then the poll resolves with its OLD request stamp.
        let poll = Stamp {
            at: Some(10.0),
            source: Source::Poll,
            seq: None,
        };
        let pushed = Stamp {
            at: Some(20.0),
            source: Source::Live,
            seq: None,
        };
        assert_eq!(
            apply_snapshot(None, Some(pushed)),
            Some(pushed),
            "first live event is applied"
        );
        assert_eq!(
            apply_snapshot(Some(pushed), Some(poll)),
            Some(pushed),
            "the late, stale poll is REJECTED"
        );
        assert!(!order_wins(Some(&pushed), Some(&poll)));
        assert!(
            order_wins(
                Some(&pushed),
                Some(&Stamp {
                    at: Some(21.0),
                    source: Source::Live,
                    seq: None
                })
            ),
            "a genuinely newer event still wins"
        );
    }

    #[test]
    fn a_live_event_stamped_in_the_same_millisecond_as_a_poll_wins() {
        let poll = Stamp {
            at: Some(100.0),
            source: Source::Poll,
            seq: None,
        };
        let live_same_ms = Stamp {
            at: Some(100.0),
            source: Source::Live,
            seq: None,
        };
        assert!(Source::Live.rank() > Source::Hydrate.rank());
        assert!(Source::Hydrate.rank() > Source::Poll.rank());
        assert!(
            order_wins(Some(&poll), Some(&live_same_ms)),
            "live beats poll on a tie"
        );
        assert!(
            !order_wins(Some(&live_same_ms), Some(&poll)),
            "a poll cannot beat a live event on a tie"
        );
        assert!(
            order_wins(
                Some(&Stamp {
                    at: Some(100.0),
                    source: Source::Hydrate,
                    seq: None
                }),
                Some(&live_same_ms)
            ),
            "live beats hydration on a tie"
        );
    }

    #[test]
    fn same_source_on_a_tie_the_last_arrival_wins() {
        let a = Stamp {
            at: Some(5.0),
            source: Source::Live,
            seq: Some(1),
        };
        let b = Stamp {
            at: Some(5.0),
            source: Source::Live,
            seq: Some(2),
        };
        assert!(order_wins(Some(&a), Some(&b)));
        assert!(!order_wins(Some(&b), Some(&a)));
    }

    #[test]
    fn an_older_stamp_never_wins_for_any_source_combination() {
        assert!(!order_wins(
            Some(&Stamp {
                at: Some(50.0),
                source: Source::Poll,
                seq: None
            }),
            Some(&Stamp {
                at: Some(49.0),
                source: Source::Live,
                seq: None
            })
        ));
        assert_eq!(
            apply_snapshot(
                Some(Stamp {
                    at: Some(50.0),
                    source: Source::Hydrate,
                    seq: None
                }),
                Some(Stamp {
                    at: Some(1.0),
                    source: Source::Live,
                    seq: None
                })
            )
            .and_then(|stamp| stamp.at),
            Some(50.0)
        );
    }

    // ---- Worker lifecycle (§6.4) ----

    fn make_worker(lane: i64, state: &str, step: &str, last_report_at: f64) -> PipelineWorker {
        PipelineWorker {
            stage: "read".into(),
            worker_index: 0,
            lane: Some(lane),
            state: state.into(),
            waiting_for: None,
            file: None,
            step: Some(step.into()),
            ms_in_step: 0.0,
            last_report_at: Some(last_report_at),
            current: None,
        }
    }

    fn active_worker() -> PipelineWorker {
        make_worker(0, "working", "detect", NOW - 1000.0)
    }
    fn done_worker() -> PipelineWorker {
        make_worker(2, "done", "persist", NOW - 1000.0)
    }
    fn failed_worker() -> PipelineWorker {
        make_worker(4, "failed", "vision", NOW - 1000.0)
    }
    fn paused_worker() -> PipelineWorker {
        make_worker(1, "paused", "read", NOW - 1000.0)
    }
    fn stalled_worker() -> PipelineWorker {
        make_worker(3, "working", "detect", 1000.0)
    }

    fn active_stage(id: &str) -> PipelineStage {
        PipelineStage {
            id: id.to_string(),
            label: format!("{}{}", id[..1].to_uppercase(), &id[1..]),
            model: String::new(),
            device: "CPU".into(),
            workers_total: 2,
            workers_busy: 1,
            done: 40,
            total: 100,
            errors: Some(0),
            rate_per_s: 1.2,
            eta_s: Some(50.0),
            ..Default::default()
        }
    }

    fn base_job(id: i64, status: &str) -> Job {
        Job {
            id,
            label: format!("Album {id}"),
            root: String::new(),
            status: status.to_string(),
            total: 100,
            done: 40,
            errors: Some(0),
            error_samples: Vec::new(),
            created_at: 1_700_000_000.0 + id as f64,
            ..Default::default()
        }
    }

    fn running_task() -> Task {
        Task {
            id: 1,
            label: "Scanning".into(),
            state: "running".into(),
            done: 40,
            total: 100,
            ..Default::default()
        }
    }

    fn status(active_job: Option<i64>) -> Status {
        Status {
            active_job,
            tasks: vec![running_task()],
            ..Default::default()
        }
    }

    fn scan_progress(job_id: i64) -> ScanProgress {
        ScanProgress {
            job_id,
            state: "running".into(),
            stage: "read".into(),
            stage_index: 0,
            stage_count: 6,
            done: 40,
            total: 100,
            rate_per_s: 1.2,
            eta_s: Some(50.0),
            recent: Vec::new(),
            found: ScanFound::default(),
            pipeline: ScanPipeline {
                stages: vec![active_stage("read")],
                workers: Vec::new(),
            },
            overall: ScanOverall {
                done: 40.0,
                total: 100.0,
                fraction: 0.4,
                rate_per_s: 1.2,
                eta_s: Some(50.0),
                eta_confident: false,
            },
            ..Default::default()
        }
    }

    fn live(job_id: i64, progress: ScanProgress, at: f64) -> LiveScan {
        LiveScan {
            progress: Some(ScanProgress { job_id, ..progress }),
            at,
        }
    }

    #[derive(Default)]
    struct Seed {
        status: Status,
        jobs: Vec<Job>,
        live: HashMap<i64, LiveScan>,
        hydrate: Option<Hydrate>,
        seed: Option<ScanFailure>,
        job_id: Option<i64>,
    }

    impl Seed {
        fn run(&self) -> RunSnapshot {
            build_run_snapshot(RunOptions {
                status: Some(&self.status),
                jobs: &self.jobs,
                live_by_job: &self.live,
                hydrate: self.hydrate.as_ref(),
                seed: self.seed.as_ref(),
                job_id: self.job_id,
                now: NOW,
                stall_ms: STALL,
            })
        }
    }

    #[test]
    fn a_done_or_failed_worker_leaves_the_grid_active_and_paused_remain() {
        let workers = vec![
            active_worker(),
            paused_worker(),
            stalled_worker(),
            done_worker(),
            failed_worker(),
        ];
        let grid = active_workers(
            Some(&workers),
            ActiveWorkersOptions {
                now: NOW,
                stall_ms: STALL,
                cap: 100,
                ..Default::default()
            },
        );
        let lanes = grid.lanes;
        assert!(
            !lanes
                .iter()
                .any(|w| w.state == "done" || w.state == "failed"),
            "terminal workers are not drawn"
        );
        assert_eq!(lanes.len(), 3, "active, paused and stalled remain");
        assert!(lanes.iter().any(|w| w.state == "paused"));
        assert!(lanes.iter().any(|w| w.state == "stalled"));
    }

    #[test]
    fn a_worker_past_the_last_report_window_is_honestly_stalled_never_busy() {
        let w = worker_lifecycle(Some(&stalled_worker()), NOW, STALL);
        assert_eq!(w.lifecycle, "stalled");
        assert!(w.stalled);
        assert_eq!(w.step.as_deref(), Some("detect"), "keeps its last step");
        let grid = active_workers(
            Some(&[w.drawn()]),
            ActiveWorkersOptions {
                now: NOW,
                stall_ms: STALL,
                ..Default::default()
            },
        );
        assert_eq!(grid.lanes[0].state, "stalled");
        assert_eq!(grid.stalled, 1);
    }

    #[test]
    fn a_recent_worker_is_working_a_paused_worker_is_paused_never_stalled() {
        assert_eq!(
            worker_lifecycle(Some(&active_worker()), NOW, STALL).lifecycle,
            "working"
        );
        let paused = worker_lifecycle(Some(&paused_worker()), NOW, STALL);
        assert_eq!(paused.lifecycle, "paused");
        assert!(!paused.stalled, "a parked worker is not stalled");
        // Slow is not dead: a worker inside the window is never flagged stalled.
        let within = {
            let mut worker = active_worker();
            worker.last_report_at = Some(NOW - STALL + 1.0);
            worker
        };
        assert_eq!(
            worker_lifecycle(Some(&within), NOW, STALL).lifecycle,
            "working"
        );
    }

    #[test]
    fn legacy_workers_without_last_report_at_are_never_falsely_stalled() {
        let legacy = PipelineWorker {
            stage: "read".into(),
            worker_index: 0,
            state: "busy".into(),
            step: Some("read".into()),
            waiting_for: None,
            ..Default::default()
        };
        assert_eq!(
            worker_lifecycle(Some(&legacy), 1e12, STALL).lifecycle,
            "working"
        );
    }

    #[test]
    fn run_end_a_terminal_run_clears_every_stale_lane() {
        let grid = active_workers(
            Some(&[active_worker(), stalled_worker()]),
            ActiveWorkersOptions {
                now: NOW,
                stall_ms: STALL,
                run_active: true,
                ..Default::default()
            },
        );
        assert_eq!(grid.lanes.len(), 2);
        let ended = active_workers(
            Some(&[active_worker(), stalled_worker()]),
            ActiveWorkersOptions {
                now: NOW,
                stall_ms: STALL,
                run_active: false,
                ..Default::default()
            },
        );
        assert!(ended.lanes.is_empty(), "run end clears stale lanes");
    }

    #[test]
    fn a_stage_transition_clears_old_stage_lanes_only_the_current_snapshot_is_drawn() {
        let prev = vec![
            active_worker(),
            PipelineWorker {
                lane: Some(5),
                stage: "detect".into(),
                ..active_worker()
            },
        ];
        let next = vec![PipelineWorker {
            lane: Some(0),
            stage: "vision".into(),
            ..active_worker()
        }];
        let a = active_workers(
            Some(&prev),
            ActiveWorkersOptions {
                now: NOW,
                stall_ms: STALL,
                ..Default::default()
            },
        );
        let b = active_workers(
            Some(&next),
            ActiveWorkersOptions {
                now: NOW,
                stall_ms: STALL,
                ..Default::default()
            },
        );
        assert_eq!(a.lanes.len(), 2);
        assert_eq!(
            b.lanes.iter().map(|w| w.stage.clone()).collect::<Vec<_>>(),
            ["vision"],
            "the old detect lane did not survive"
        );
    }

    fn stalled_worker_seed() -> Seed {
        let mut progress = scan_progress(7);
        progress.pipeline = ScanPipeline {
            stages: vec![active_stage("read"), active_stage("detect")],
            workers: vec![
                active_worker(),
                paused_worker(),
                stalled_worker(),
                done_worker(),
                failed_worker(),
            ],
        };
        Seed {
            status: status(Some(7)),
            jobs: vec![base_job(7, "scanning")],
            live: HashMap::from([(7, live(7, progress, 200.0))]),
            hydrate: None,
            seed: None,
            job_id: Some(7),
        }
    }

    #[test]
    fn mock_seed_stalled_worker_builds_a_grid_with_exactly_one_honest_stalled_lane() {
        let snap = stalled_worker_seed().run();
        let grid = active_workers(
            Some(&snap.workers),
            ActiveWorkersOptions {
                now: snap.now,
                stall_ms: snap.stall_ms,
                run_active: snap.run_active,
                cap: 100,
                ..Default::default()
            },
        );
        assert_eq!(grid.stalled, 1);
        assert!(!grid
            .lanes
            .iter()
            .any(|w| w.state == "done" || w.state == "failed"));
    }

    // ---- Errors are never silent (§6.6) ----

    fn null_job_error() -> ScanFailure {
        ScanFailure {
            kind: "folder_missing",
            title: "Conrod lost the folder".into(),
            message: "The folder is not there any more. Reconnect the drive and press Resume."
                .into(),
            detail: "ENOENT".into(),
            resumable: true,
            job_id: None,
            label: "Import".into(),
            raw: "ENOENT".into(),
        }
    }

    #[test]
    fn a_null_job_error_shows_on_the_empty_scan_page_but_never_on_another_album() {
        let seed = null_job_error();
        assert_eq!(
            scan_seed_for(Some(&seed), None),
            Some(seed.clone()),
            "shown where the import failed (no album)"
        );
        assert_eq!(
            scan_seed_for(Some(&seed), Some(8)),
            None,
            "the null-job error must not match album 8"
        );
        let input = Seed {
            status: status(None),
            jobs: Vec::new(),
            live: HashMap::new(),
            hydrate: None,
            seed: Some(seed.clone()),
            job_id: None,
        };
        assert_eq!(input.run().error, Some(seed));
        let other = Seed {
            status: status(None),
            jobs: vec![base_job(8, "stopped")],
            live: HashMap::new(),
            hydrate: None,
            seed: Some(null_job_error()),
            job_id: Some(8),
        };
        assert_eq!(
            other.run().error,
            None,
            "album B never shows album A failure"
        );
    }

    #[test]
    fn an_error_with_a_job_id_is_bound_only_to_that_exact_album() {
        let seed = ScanFailure {
            job_id: Some(5),
            title: "Failed".into(),
            message: "why".into(),
            ..Default::default()
        };
        assert_eq!(scan_seed_for(Some(&seed), Some(5)), Some(seed.clone()));
        assert_eq!(scan_seed_for(Some(&seed), Some(6)), None);
        assert_eq!(scan_seed_for(Some(&seed), None), None);
        assert_eq!(scan_seed_for(None, Some(5)), None);
    }

    fn failed_stage_seed() -> Seed {
        let mut failed = active_stage("vision");
        failed.state = Some("failed".into());
        failed.done = 3;
        failed.total = 10;
        failed.errors = Some(1);
        failed.reason = Some("The vision service stopped answering.".into());
        let mut progress = scan_progress(7);
        progress.pipeline = ScanPipeline {
            stages: vec![active_stage("read"), failed],
            workers: vec![active_worker()],
        };
        Seed {
            status: status(Some(7)),
            jobs: vec![base_job(7, "scanning")],
            live: HashMap::from([(7, live(7, progress, 200.0))]),
            hydrate: None,
            seed: None,
            job_id: Some(7),
        }
    }

    #[test]
    fn a_failed_stage_yields_a_plain_reason_a_healthy_stage_does_not() {
        let snap = failed_stage_seed().run();
        assert_eq!(snap.failed_stages.len(), 1);
        assert_eq!(snap.failed_stages[0].id, "vision");
        assert_eq!(
            snap.failed_stages[0].reason,
            "The vision service stopped answering."
        );
        assert_eq!(
            stage_failure_reason(Some(&PipelineStage {
                id: "read".into(),
                ..Default::default()
            })),
            ""
        );
        assert!(stage_failed(Some(&PipelineStage {
            state: Some("failed".into()),
            reason: Some("x".into()),
            ..Default::default()
        })));
        assert!(!stage_failed(Some(&PipelineStage {
            state: Some("running".into()),
            ..Default::default()
        })));
        assert!(failed_stages(Some(&[])).is_empty());
        assert!(stage_failure_reason(Some(&PipelineStage {
            state: Some("failed".into()),
            ..Default::default()
        }))
        .contains("This step stopped. The activity list says why."));
    }

    // ---- One status vocabulary + dropdown live update (§6.7) ----

    #[test]
    fn one_canonical_status_vocabulary_for_every_chip_badge_and_node() {
        assert_eq!(run_state_word("running"), "Running");
        assert_eq!(run_state_word("paused"), "Paused");
        assert_eq!(run_state_word("queued"), "Queued");
        assert_eq!(run_state_word("stopped"), "Stopped");
        assert_eq!(run_state_word("error"), "Failed");
        assert_eq!(run_state_word("done"), "Done");
        assert_eq!(
            run_state_word("scanning"),
            "Stopped",
            "a stored scanning record with no active slot is honest"
        );
        assert_eq!(run_state_word("nonsense"), "Idle");
        assert_eq!(tone_for("running"), "running");
        assert_eq!(tone_for("error"), "error");
        assert_eq!(tone_for("done"), "done");
        assert!(RUN_WORDS.len() > 8);
    }

    fn dropdown_seed() -> Seed {
        let mut progress = scan_progress(7);
        progress.overall = ScanOverall {
            done: 60.0,
            total: 100.0,
            fraction: 0.6,
            rate_per_s: 1.2,
            eta_s: Some(30.0),
            eta_confident: false,
        };
        Seed {
            status: Status {
                queue: vec![8],
                ..status(Some(7))
            },
            jobs: vec![
                base_job(7, "scanning"),
                base_job(8, "queued"),
                base_job(9, "done"),
            ],
            live: HashMap::from([(7, live(7, progress, 200.0))]),
            hydrate: None,
            seed: None,
            job_id: Some(7),
        }
    }

    fn dropdown_seed_advanced() -> Seed {
        let mut progress = scan_progress(8);
        progress.overall = ScanOverall {
            done: 80.0,
            total: 100.0,
            fraction: 0.8,
            rate_per_s: 1.2,
            eta_s: Some(10.0),
            eta_confident: false,
        };
        Seed {
            status: status(Some(8)),
            jobs: vec![
                base_job(7, "stopped"),
                base_job(8, "scanning"),
                base_job(9, "done"),
            ],
            live: HashMap::from([(8, live(8, progress, 200.0))]),
            hydrate: None,
            seed: None,
            job_id: Some(8),
        }
    }

    #[test]
    fn the_jobs_dropdown_lists_active_queued_recent_jobs_with_a_live_chip_progress() {
        let snap = dropdown_seed().run();
        assert_eq!(snap.jobs.len(), 3);
        let find = |id: i64| snap.jobs.iter().find(|row| row.id == id).expect("row");
        let active = find(7);
        let queued = find(8);
        let done = find(9);
        assert_eq!(active.chip.word, "Running");
        assert_eq!(active.chip.tone, "running");
        assert_eq!(
            active.chip.progress,
            Some(0.6),
            "progress from the live event"
        );
        assert_eq!(queued.chip.word, "Queued");
        assert_eq!(done.chip.word, "Done");
    }

    #[test]
    fn the_dropdown_updates_on_a_pushed_change_without_opening_anything() {
        let before = dropdown_seed().run();
        let after = dropdown_seed_advanced().run();
        let chip = |snap: &RunSnapshot, id: i64| {
            snap.jobs
                .iter()
                .find(|row| row.id == id)
                .unwrap()
                .chip
                .clone()
        };
        assert_eq!(chip(&before, 7).word, "Running");
        assert_eq!(chip(&before, 7).progress, Some(0.6));
        assert_eq!(chip(&before, 8).word, "Queued");
        // A pushed status changed the active job (7 -> 8) and a live event moved
        // progress.
        assert_eq!(
            chip(&after, 7).word,
            "Stopped",
            "the old active album no longer claims to run"
        );
        assert_eq!(
            chip(&after, 8).word,
            "Running",
            "the new active album is live"
        );
        assert_eq!(chip(&after, 8).progress, Some(0.8));
        assert_eq!(after.active_job, Some(8));
    }

    #[test]
    fn job_chip_derives_progress_from_the_live_snapshot_and_the_badge_follows_the_run_state() {
        let job = Job {
            id: 1,
            label: "A".into(),
            status: "scanning".into(),
            total: 100,
            done: 20,
            ..Default::default()
        };
        let live_progress = ScanProgress {
            job_id: 1,
            overall: ScanOverall {
                fraction: 0.42,
                ..Default::default()
            },
            ..Default::default()
        };
        let live_map = HashMap::from([(
            1,
            LiveScan {
                progress: Some(live_progress),
                at: 200.0,
            },
        )]);
        let run = job_chip(
            Some(&job),
            &ChipOptions {
                active_job: Some(1),
                live_by_job: &live_map,
                ..Default::default()
            },
        );
        assert_eq!(run.word, "Running");
        assert_eq!(run.progress, Some(0.42));
        let stored = job_chip(Some(&job), &ChipOptions::default());
        assert_eq!(stored.word, "Stopped");
        assert_eq!(stored.progress, Some(0.2));
        let rows = dropdown_rows(
            Some(&[job]),
            &DropdownOptions {
                active_job: Some(1),
                ..Default::default()
            },
        );
        assert_eq!(rows[0].chip.word, "Running");
        assert!(dropdown_rows(None, &DropdownOptions::default()).is_empty());
    }

    // ---- Single snapshot is stage-agnostic and hydrated-then-live ----

    #[test]
    fn build_run_snapshot_carries_whatever_stages_the_engine_sent_for_b1() {
        let mut input = failed_stage_seed();
        let progress = input.live.get_mut(&7).unwrap().progress.as_mut().unwrap();
        // New sub-stage ids B1 will emit: the snapshot must carry them verbatim.
        progress.pipeline.stages = vec![
            PipelineStage {
                id: "identify:ocr".into(),
                label: "OCR".into(),
                workers_total: 1,
                workers_busy: 1,
                done: 5,
                total: 10,
                ..Default::default()
            },
            PipelineStage {
                id: "identify:decision".into(),
                label: "DECISION".into(),
                workers_total: 1,
                workers_busy: 0,
                done: 0,
                total: 10,
                ..Default::default()
            },
            PipelineStage {
                id: "identify:vision".into(),
                label: "VISION".into(),
                workers_total: 1,
                workers_busy: 1,
                done: 2,
                total: 10,
                ..Default::default()
            },
        ];
        let snap = input.run();
        assert_eq!(
            snap.stages.iter().map(|s| s.id.clone()).collect::<Vec<_>>(),
            ["identify:ocr", "identify:decision", "identify:vision"]
        );
        assert_eq!(snap.counters.done, 40.0);
        assert_eq!(snap.badge.word, "Running");
        assert!(snap.run_active);
    }

    #[test]
    fn a_hydrate_then_live_snapshot_keeps_the_live_event_when_it_is_newer() {
        let mut input = stalled_worker_seed();
        input.hydrate = Some(Hydrate {
            status: Some(crate::types::ScanStatus {
                state: "queued".into(),
                progress: None,
                paused: false,
                queue_position: Some(1),
                errors: 0,
                error_samples: Vec::new(),
                resume_stage: None,
            }),
            at: 100.0,
            job_id: Some(7),
        });
        let snap = input.run();
        assert_eq!(snap.view.source, "live");
        assert_eq!(snap.view.state, "running");
    }

    #[test]
    fn paused_run_is_honest_badge_paused_no_stalled_flag_on_parked_workers() {
        let mut progress = scan_progress(7);
        progress.pipeline = ScanPipeline {
            stages: vec![active_stage("read")],
            workers: vec![paused_worker()],
        };
        let input = Seed {
            status: Status {
                tasks: vec![Task {
                    state: "paused".into(),
                    ..running_task()
                }],
                ..status(Some(7))
            },
            jobs: vec![base_job(7, "scanning")],
            live: HashMap::from([(7, live(7, progress, 200.0))]),
            hydrate: None,
            seed: None,
            job_id: Some(7),
        };
        let snap = input.run();
        assert!(snap.paused);
        let grid = active_workers(
            Some(&snap.workers),
            ActiveWorkersOptions {
                now: snap.now,
                stall_ms: snap.stall_ms,
                paused: true,
                cap: 100,
                ..Default::default()
            },
        );
        assert_eq!(grid.stalled, 0);
        assert_eq!(grid.lanes.len(), 1);
    }

    #[test]
    fn run_end_produces_no_active_lanes_stale_lanes_cleared() {
        let mut progress = scan_progress(7);
        progress.state = "done".into();
        progress.pipeline = ScanPipeline {
            stages: vec![active_stage("read")],
            workers: vec![active_worker()],
        };
        let input = Seed {
            status: status(None),
            jobs: vec![base_job(7, "done")],
            live: HashMap::from([(7, live(7, progress, 200.0))]),
            hydrate: None,
            seed: None,
            job_id: Some(7),
        };
        let snap = input.run();
        assert!(!snap.run_active);
        assert!(active_workers(
            Some(&snap.workers),
            ActiveWorkersOptions {
                now: snap.now,
                run_active: snap.run_active,
                ..Default::default()
            }
        )
        .lanes
        .is_empty());
    }

    #[test]
    fn build_run_snapshot_binds_view_to_a_non_active_album_without_corrupting_active_job_or_dropdown(
    ) {
        let status = Status {
            active_job: Some(1),
            queue: Vec::new(),
            log: Vec::new(),
            operations: Vec::new(),
            tasks: vec![Task {
                id: 1,
                label: "Scanning Album 1".into(),
                detail: String::new(),
                state: "running".into(),
                done: 40,
                total: 100,
                eta: None,
                error: None,
                ..Default::default()
            }],
            ..Default::default()
        };
        let jobs = vec![
            Job {
                id: 1,
                label: "Album 1".into(),
                root: String::new(),
                status: "scanning".into(),
                total: 100,
                done: 40,
                errors: Some(0),
                error_samples: Vec::new(),
                created_at: 1_700_000_001.0,
                ..Default::default()
            },
            Job {
                id: 2,
                label: "Album 2".into(),
                root: String::new(),
                status: "done".into(),
                total: 50,
                done: 50,
                errors: Some(0),
                error_samples: Vec::new(),
                created_at: 1_700_000_002.0,
                ..Default::default()
            },
        ];
        let progress = ScanProgress {
            job_id: 1,
            state: "running".into(),
            stage: "read".into(),
            stage_index: 0,
            stage_count: 6,
            done: 40,
            total: 100,
            rate_per_s: 1.2,
            eta_s: Some(50.0),
            recent: Vec::new(),
            found: ScanFound::default(),
            pipeline: ScanPipeline {
                stages: vec![active_stage("read")],
                workers: vec![active_worker()],
            },
            overall: ScanOverall {
                done: 40.0,
                total: 100.0,
                fraction: 0.4,
                rate_per_s: 1.2,
                eta_s: Some(50.0),
                eta_confident: false,
            },
            ..Default::default()
        };
        let live_by_job = HashMap::from([(
            1,
            LiveScan {
                progress: Some(progress),
                at: 200.0,
            },
        )]);
        let snap = build_run_snapshot(RunOptions {
            status: Some(&status),
            jobs: &jobs,
            live_by_job: &live_by_job,
            hydrate: None,
            seed: None,
            job_id: Some(2),
            now: NOW,
            stall_ms: STALL,
        });
        // Global activeJob + badge + dropdown still reflect album 1 running.
        assert_eq!(snap.active_job, Some(1));
        assert_eq!(snap.badge.word, "Running");
        assert_eq!(
            snap.jobs.iter().find(|row| row.id == 1).unwrap().chip.word,
            "Running"
        );
        assert_eq!(
            snap.jobs.iter().find(|row| row.id == 2).unwrap().chip.word,
            "Done"
        );
        // Target album view binds to album 2, not album 1.
        assert_eq!(snap.view.state, "done");
        assert!(!snap.run_active);
        assert_eq!(snap.counters.total, 50.0);
        // Deviation: the `surface` model (lane P4's `surface.mjs`) is not built
        // here, so `snap.surface.jobId` has no Rust counterpart yet.
        assert!(snap.workers.is_empty());
    }
}
