//! Pure logic for the scan screen: which stage is the bottleneck, whether an
//! ETA can be trusted, and the words around them.
//!
//! Port of `frontend/src/lib/scan.mjs`.

use crate::i18n::{t, tn};
use crate::types::{
    PipelineStage, PipelineWorker, ScanFound, ScanOverall, ScanProgress, WorkerLimit,
};

/// The stages in flow order; the engine's own order is used when it sends
/// something else. Identify runs as three first-class stages in order (OCR →
/// DECISION → VISION) before group/pick; the legacy single `identify` id is
/// rendered as an unknown stage for older snapshots.
pub const STAGE_ORDER: [&str; 9] = [
    "read",
    "detect",
    "sharpness",
    "faces",
    "identify:ocr",
    "identify:decision",
    "identify:vision",
    "group",
    "pick",
];

fn rank(id: &str) -> usize {
    STAGE_ORDER
        .iter()
        .position(|known| *known == id)
        .unwrap_or(STAGE_ORDER.len())
}

/// Stage nodes left to right: known stages by flow order, then any unknown ones
/// as the engine sent them.
pub fn order_stages(stages: Option<&[PipelineStage]>) -> Vec<PipelineStage> {
    let mut indexed: Vec<(usize, PipelineStage)> = stages
        .unwrap_or(&[])
        .iter()
        .cloned()
        .enumerate()
        .map(|(i, stage)| (i, stage))
        .collect();
    indexed.sort_by(|(ia, a), (ib, b)| rank(&a.id).cmp(&rank(&b.id)).then(ia.cmp(ib)));
    indexed.into_iter().map(|(_, stage)| stage).collect()
}

const BARRIER: [&str; 2] = ["group", "pick"];

/// `off` for a stage this shoot does not run (no workers, nothing to do);
/// `done` once every item has passed and nothing is in flight; `active` while
/// anything is moving or has moved; else `pending`.
pub fn stage_status(stage: Option<&PipelineStage>) -> &'static str {
    let Some(stage) = stage else { return "pending" };
    let total = stage.total;
    let done = stage.done;
    if stage.workers_total == 0 && total == 0 && done == 0 {
        return "off";
    }
    if total > 0 && done >= total && stage.workers_busy == 0 {
        return "done";
    }
    if stage.workers_busy > 0 || done > 0 {
        return "active";
    }
    "pending"
}

/// Items waiting at a stage: what the stage upstream has finished that this one
/// has not picked up yet. The engine's `queue_len` is everything left, which is
/// the same for every stage at the start; this is the backlog actually standing
/// in front of the stage. The first stage is a source and never has one.
pub fn ready_queue(ordered: &[PipelineStage], index: usize) -> i64 {
    let Some(stage) = ordered.get(index) else {
        return 0;
    };
    if stage.total <= 0 {
        return 0;
    }
    let mut prev: Option<&PipelineStage> = None;
    let mut i = index;
    while i > 0 && prev.is_none() {
        i -= 1;
        if stage_status(ordered.get(i)) != "off" {
            prev = ordered.get(i);
        }
    }
    let Some(prev) = prev else { return 0 };
    // Grouping and picking need every frame, so nothing waits for them until
    // the stage before has finished.
    if BARRIER.contains(&stage.id.as_str()) {
        return if prev.done >= prev.total {
            (stage.total - stage.done).max(0)
        } else {
            0
        };
    }
    (stage.total.min(prev.done) - stage.done).max(0)
}

/// The stage holding the scan back, as a stage id or `None`.
/// First choice: the biggest backlog standing in front of a running stage (a
/// tie goes to the slower stage); a backlog under `min_queue` is just flow.
/// Second choice, for workers that carry a frame through several stages: the
/// stage that most workers are inside right now (at least two, and more than
/// any other).
pub fn bottleneck(
    stages: Option<&[PipelineStage]>,
    workers: Option<&[PipelineWorker]>,
    min_queue: i64,
) -> Option<String> {
    let ordered = order_stages(stages);
    let mut best: Option<&PipelineStage> = None;
    let mut best_queue = 0;
    for (i, stage) in ordered.iter().enumerate() {
        let status = stage_status(Some(stage));
        if status == "off" || status == "done" || stage.workers_total <= 0 {
            continue;
        }
        let queue = ready_queue(&ordered, i);
        if queue < min_queue {
            continue;
        }
        let rate = if stage.rate_per_s > 0.0 {
            stage.rate_per_s
        } else {
            f64::INFINITY
        };
        let best_rate = match best {
            Some(best) if best.rate_per_s > 0.0 => best.rate_per_s,
            _ => f64::INFINITY,
        };
        if best.is_none() || queue > best_queue || (queue == best_queue && rate < best_rate) {
            best = Some(stage);
            best_queue = queue;
        }
    }
    if let Some(best) = best {
        return Some(best.id.clone());
    }
    // Count non-idle workers per stage, in the engine's order first seen.
    let mut counts: Vec<(String, usize)> = Vec::new();
    for worker in workers.unwrap_or(&[]) {
        if worker.state == "idle" {
            continue;
        }
        match counts.iter_mut().find(|(id, _)| *id == worker.stage) {
            Some((_, count)) => *count += 1,
            None => counts.push((worker.stage.clone(), 1)),
        }
    }
    let mut ranked: Vec<(String, usize)> = counts
        .into_iter()
        .filter(|(id, _)| ordered.iter().any(|stage| stage.id == *id))
        .collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1));
    match ranked.as_slice() {
        [(id, count), rest @ ..] if *count >= 2 && (rest.is_empty() || *count > rest[0].1) => {
            Some(id.clone())
        }
        _ => None,
    }
}

/// The parts of an album's `overall` the bar and ETA helpers read.
///
/// `None` for a whole payload with no `overall`; fields of the engine's own
/// [`ScanOverall`] convert through [`OverallHint::from_overall`]. `fraction`
/// and `eta_s` stay optional so a payload that omits one behaves like the JS
/// (`Number.isFinite` on a missing value is false).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OverallHint {
    pub fraction: Option<f64>,
    pub eta_s: Option<f64>,
}

impl OverallHint {
    pub fn from_overall(overall: &ScanOverall) -> Self {
        OverallHint {
            fraction: Some(overall.fraction),
            eta_s: overall.eta_s,
        }
    }
}

/// 0..1 across every stage this scan runs, for the bar under the header. The
/// engine's `overall.fraction` already weights each stage by its cost per item,
/// so it is preferred; the stage mean below is the fallback for a payload from
/// before it existed (or a mock without one).
pub fn overall_fraction(stages: Option<&[PipelineStage]>, overall: Option<OverallHint>) -> f64 {
    if let Some(overall) = overall {
        if let Some(fraction) = overall.fraction.filter(|f| f.is_finite()) {
            return fraction.clamp(0.0, 1.0);
        }
    }
    derived_fraction(stages)
}

/// The old per-stage mean, kept for payloads with no `overall`.
fn derived_fraction(stages: Option<&[PipelineStage]>) -> f64 {
    let real: Vec<&PipelineStage> = stages
        .unwrap_or(&[])
        .iter()
        .filter(|stage| stage_status(Some(stage)) != "off")
        .collect();
    if real.is_empty() {
        return 0.0;
    }
    let sum: f64 = real
        .iter()
        .map(|stage| {
            if stage.total > 0 {
                (stage.done as f64 / stage.total as f64).min(1.0)
            } else {
                0.0
            }
        })
        .sum();
    sum / real.len() as f64
}

/// The time left for the whole scan: the engine's `overall.eta_s` when present
/// (a null there means it cannot say), else the slowest running stage's own
/// ETA, and `None` while any running stage has no ETA of its own yet.
pub fn overall_eta(stages: Option<&[PipelineStage]>, overall: Option<OverallHint>) -> Option<f64> {
    if let Some(overall) = overall {
        return overall.eta_s.filter(|eta| eta.is_finite());
    }
    derived_eta(stages)
}

fn derived_eta(stages: Option<&[PipelineStage]>) -> Option<f64> {
    let running: Vec<&PipelineStage> = stages
        .unwrap_or(&[])
        .iter()
        .filter(|stage| stage_status(Some(stage)) == "active" && stage.total > stage.done)
        .collect();
    if running.is_empty() {
        return None;
    }
    let mut slowest = 0.0_f64;
    for stage in running {
        let eta = stage.eta_s.filter(|eta| eta.is_finite())?;
        slowest = slowest.max(eta);
    }
    Some(slowest)
}

/// Why a worker is not working, in the words the lane shows.
pub fn waiting_text(worker: Option<&PipelineWorker>) -> String {
    let Some(worker) = worker else {
        return t("idle", None, None);
    };
    if worker.state == "idle" {
        return t("idle", None, None);
    }
    if worker.state != "waiting" {
        return t("working", None, None);
    }
    let word = match worker.waiting_for.as_deref() {
        Some("gpu") => "waiting for the GPU",
        Some("lock") => "waiting for a lock",
        Some("ollama") => "waiting for Ollama",
        Some("paused") => "paused",
        _ => "waiting",
    };
    t(word, None, None)
}

/// Workers of one stage, by index.
pub fn workers_of(workers: Option<&[PipelineWorker]>, stage_id: &str) -> Vec<PipelineWorker> {
    let mut mine: Vec<PipelineWorker> = workers
        .unwrap_or(&[])
        .iter()
        .filter(|worker| worker.stage == stage_id)
        .cloned()
        .collect();
    mine.sort_by_key(|worker| worker.worker_index);
    mine
}

/// The one-line readout under a node: busy, waiting and idle counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WorkerCounts {
    pub busy: i64,
    pub waiting: i64,
    pub idle: i64,
}

pub fn worker_counts(stage: &PipelineStage, workers: Option<&[PipelineWorker]>) -> WorkerCounts {
    let mine = workers_of(workers, &stage.id);
    if mine.is_empty() {
        return WorkerCounts {
            busy: stage.workers_busy,
            waiting: 0,
            idle: (stage.workers_total - stage.workers_busy).max(0),
        };
    }
    let count = |state: &str| mine.iter().filter(|worker| worker.state == state).count() as i64;
    WorkerCounts {
        busy: count("busy"),
        waiting: count("waiting"),
        idle: count("idle"),
    }
}

/// `8 s`, `2 min 05 s`, `1 h 12 min`: a duration for an ETA, never finer than
/// the estimate deserves.
pub fn format_duration(seconds: Option<f64>) -> String {
    let Some(seconds) = seconds.filter(|s| s.is_finite() && *s >= 0.0) else {
        return String::new();
    };
    let s = (seconds.round() as i64).max(1);
    if s < 60 {
        return format!("{s} s");
    }
    if s < 3600 {
        return format!("{} min {:02} s", s / 60, s % 60);
    }
    let m = ((s as f64) / 60.0).round() as i64;
    format!("{} h {:02} min", m / 60, m % 60)
}

/// Items per second as the screen prints it: `42/s`, `3.4/s`, or `""` while
/// unknown.
pub fn format_rate(rate: Option<f64>) -> String {
    let Some(rate) = rate.filter(|r| r.is_finite() && *r > 0.0) else {
        return String::new();
    };
    if rate >= 10.0 {
        format!("{}/s", rate.round() as i64)
    } else {
        format!("{rate:.1}/s")
    }
}

const KEEP: usize = 12;
const MIN_SAMPLES: usize = 6;

/// No ETA before this long, and no ETA before this share of the work has
/// finished.
const ETA_MIN_SECONDS: f64 = 10.0;
const ETA_MIN_FRACTION: f64 = 0.15;
/// Rate samples older than this many entries are dropped: a stage's first
/// seconds are not its pace.
const RATE_KEEP: usize = 10;

/// One remembered progress sample. `finish` is the engine's projected finish
/// (epoch ms); the identify path feeds samples with no projection, which the
/// rate estimator never reads.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EtaPoint {
    pub finish: f64,
    pub now: f64,
    pub done: f64,
    pub total: f64,
    pub stage: String,
}

/// Remember one progress event for the ETA. `finish` is the engine's own guess
/// (kept for the old stability tests); `done`/`total`/`stage` are what the rate
/// estimator reads. No ETA, or no progress, resets the history.
pub fn push_eta_sample(
    history: Option<&[EtaPoint]>,
    now_ms: f64,
    eta_s: Option<f64>,
    done: f64,
    total: f64,
    stage: &str,
) -> Vec<EtaPoint> {
    let Some(eta_s) = eta_s.filter(|eta| eta.is_finite() && *eta >= 0.0) else {
        return Vec::new();
    };
    if !(done > 0.0) || !(total > 0.0) {
        return Vec::new();
    }
    let mut next: Vec<EtaPoint> = history.unwrap_or(&[]).to_vec();
    next.push(EtaPoint {
        finish: now_ms + eta_s * 1000.0,
        now: now_ms,
        done,
        total,
        stage: stage.to_string(),
    });
    if next.len() > KEEP {
        let excess = next.len() - KEEP;
        next.drain(..excess);
    }
    next
}

fn median(values: &[f64]) -> f64 {
    let mut sorted: Vec<f64> = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        sorted[mid]
    } else {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    }
}

/// The honest time left for a scan: `None` until it has watched the first
/// max(10 s, 15 %) of the work, then the remaining weighted work divided by the
/// median of recent rates from the CURRENT stage. A stage change starts a fresh
/// rate window, so a slow stage's pace never leaks into a fast one, and a
/// zero-progress pause is skipped. The result is clamped to
/// `2 x elapsed x remaining/done`: no estimate may claim the rest will take
/// more than twice as long as the work already done, per item.
pub fn estimate_eta(
    history: Option<&[EtaPoint]>,
    now: f64,
    started_at: f64,
    done: f64,
    total: f64,
    stage: &str,
) -> Option<f64> {
    let now_ms = now;
    let started = started_at;
    let current = done;
    let whole = total;
    if !now_ms.is_finite() || !started.is_finite() || !(whole > 0.0) || !(current > 0.0) {
        return None;
    }
    let elapsed = ((now_ms - started) / 1000.0).max(0.0);
    if elapsed < ETA_MIN_SECONDS || current / whole < ETA_MIN_FRACTION {
        return None;
    }
    let samples: Vec<&EtaPoint> = history
        .unwrap_or(&[])
        .iter()
        .filter(|s| s.now.is_finite() && s.done.is_finite() && s.now <= now_ms)
        .collect();
    let mut rates: Vec<f64> = Vec::new();
    for pair in samples.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        // Both ends of a rate must be the stage running now: the boundary
        // sample belongs to the old stage.
        if a.stage != stage || b.stage != stage {
            continue;
        }
        let dt = (b.now - a.now) / 1000.0;
        let step = b.done - a.done;
        if dt > 0.0 && step > 0.0 {
            rates.push(step / dt);
        }
    }
    if rates.len() < 2 {
        return None;
    }
    let recent_from = rates.len().saturating_sub(RATE_KEEP);
    let rate = median(&rates[recent_from..]);
    if !(rate > 0.0) {
        return None;
    }
    let remaining = (whole - current).max(0.0);
    let cap = 2.0 * elapsed * (remaining / current);
    Some((remaining / rate).min(cap).max(0.0))
}

/// The count and the percent from the SAME weights. The engine's `overall` is
/// weighted work units, so its `done`/`total` and its `fraction` describe the
/// same thing; the bar and the "x of y" cannot disagree. A payload without
/// `overall` falls back to plain frames, where done/total is already both.
/// `percent` is recomputed from the rounded pair so the printed count and the
/// printed number always agree.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OverallCount {
    pub done: i64,
    pub total: i64,
    pub percent: i64,
    pub weighted: bool,
}

pub fn overall_count(progress: Option<&ScanProgress>) -> OverallCount {
    let overall = progress.map(|progress| &progress.overall);
    if let Some(overall) = overall {
        if overall.done.is_finite() && overall.total.is_finite() && overall.total > 0.0 {
            let done = (overall.done.round() as i64).max(0);
            let total = (overall.total.round() as i64).max(done);
            return OverallCount {
                done,
                total,
                percent: percent(done as f64, total as f64),
                weighted: true,
            };
        }
    }
    let fallback = ScanProgress::default();
    let progress = progress.unwrap_or(&fallback);
    let done = (progress.done as f64).round().max(0.0) as i64;
    let total = (progress.total as f64).round().max(0.0).max(done as f64) as i64;
    OverallCount {
        done,
        total,
        percent: percent(done as f64, total as f64),
        weighted: false,
    }
}

/// True when at least 80% of the recent estimates agree with their median,
/// within 60% of it (or 15 s). A machine that slows down mid-scan drifts within
/// that band, so a nearly-finished scan keeps showing a time; an estimate that
/// flips between very different answers does not.
pub fn eta_stable(history: Option<&[EtaPoint]>) -> bool {
    let Some(history) = history else { return false };
    if history.len() < MIN_SAMPLES {
        return false;
    }
    let etas: Vec<f64> = history
        .iter()
        .map(|h| ((h.finish - h.now) / 1000.0).max(0.0))
        .collect();
    let m = median(&etas);
    let tol = (m * 0.6).max(15.0);
    let agree = etas.iter().filter(|e| (*e - m).abs() <= tol).count();
    agree as f64 / etas.len() as f64 >= 0.8
}

/// The smoothed time left in seconds: the median of the recent estimates, or
/// `None` before there are samples.
pub fn eta_remaining(history: Option<&[EtaPoint]>) -> Option<f64> {
    let history = history.unwrap_or(&[]);
    if history.len() < 3 {
        return None;
    }
    let m = median(
        &history
            .iter()
            .map(|h| ((h.finish - h.now) / 1000.0).max(0.0))
            .collect::<Vec<_>>(),
    );
    if m.is_finite() {
        Some(m.max(0.0))
    } else {
        None
    }
}

/// What the header says under "Time left": `estimating…` until the ETA is
/// stable, then `about 2 min 05 s`.
pub fn eta_label(eta_s: Option<f64>, stable: bool) -> String {
    let Some(eta_s) = eta_s.filter(|eta| eta.is_finite()) else {
        return t("estimating…", None, None);
    };
    if !stable {
        return t("estimating…", None, None);
    }
    if eta_s < 2.0 {
        return t("almost done", None, None);
    }
    t(
        "about {duration}",
        Some(&[("duration", format_duration(Some(eta_s)))]),
        None,
    )
}

/// 0..100, never past 100 and never NaN.
pub fn percent(done: f64, total: f64) -> i64 {
    if total > 0.0 && total.is_finite() && done.is_finite() {
        ((done * 100.0 / total).round() as i64).clamp(0, 100)
    } else {
        0
    }
}

/// The summary card's line: `3,061 frames · 412 bursts · 286 suggested keepers
/// · 640 soft · 12 closed eyes`.
pub fn summary_line(total: f64, found: Option<&ScanFound>) -> String {
    let n = |v: f64| crate::i18n::fmt_number(v.max(0.0).round());
    let found = found.cloned().unwrap_or_default();
    let mut parts = vec![
        if total == 1.0 {
            t("1 frame", None, None)
        } else {
            t("{n} frames", Some(&[("n", n(total))]), None)
        },
        if found.bursts == 1 {
            t("1 burst", None, None)
        } else {
            t(
                "{n} bursts",
                Some(&[("n", crate::i18n::fmt_number(found.bursts as f64))]),
                None,
            )
        },
        t(
            "{n} suggested {keepers}",
            Some(&[
                ("n", crate::i18n::fmt_number(found.keepers as f64)),
                (
                    "keepers",
                    tn("keeper", "keepers", found.keepers as f64, None, None),
                ),
            ]),
            None,
        ),
        t(
            "{n} soft",
            Some(&[("n", crate::i18n::fmt_number(found.soft as f64))]),
            None,
        ),
    ];
    if found.closed_eyes > 0 {
        parts.push(t(
            "{n} closed {eyes}",
            Some(&[
                ("n", crate::i18n::fmt_number(found.closed_eyes as f64)),
                (
                    "eyes",
                    tn("eye", "eyes", found.closed_eyes as f64, None, None),
                ),
            ]),
            None,
        ));
    }
    parts.join(" · ")
}

/// Clamp a worker count into the pool's range, whole numbers only. A value that
/// is not a number keeps the pool's current count (the JS `Number('abc')`).
pub fn clamp_workers(value: f64, limit: &WorkerLimit) -> i64 {
    let n = value.round();
    if !n.is_finite() {
        return limit.current;
    }
    n.clamp(limit.min as f64, limit.max as f64) as i64
}

/// Which settings key holds each pool, and what the pool does, for the worker
/// panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerPool {
    pub id: &'static str,
    pub key: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
}

pub const WORKER_POOLS: [WorkerPool; 4] = [
    WorkerPool {
        id: "cull",
        key: "workers",
        label: "Frames",
        hint: "The pipeline: read to faces",
    },
    WorkerPool {
        id: "detect",
        key: "detect_workers",
        label: "Detector",
        hint: "Subject detector sessions",
    },
    WorkerPool {
        id: "preview",
        key: "preview_workers",
        label: "Previews",
        hint: "Previews and thumbnails",
    },
    WorkerPool {
        id: "identify",
        key: "analysis_workers",
        label: "Identify",
        hint: "Vision model calls",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn st(id: &str) -> PipelineStage {
        PipelineStage {
            id: id.to_string(),
            label: id.to_string(),
            model: String::new(),
            device: "CPU".to_string(),
            workers_total: 2,
            workers_busy: 0,
            queue_len: 0,
            done: 0,
            total: 100,
            rate_per_s: 0.0,
            eta_s: None,
            ..Default::default()
        }
    }

    fn lane(stage: &str, worker_index: i64, state: &str) -> PipelineWorker {
        PipelineWorker {
            stage: stage.to_string(),
            worker_index,
            state: state.to_string(),
            waiting_for: None,
            file: Some("a.CR3".to_string()),
            step: Some("s".to_string()),
            ms_in_step: 1.0,
            ..Default::default()
        }
    }

    #[test]
    fn stages_are_shown_in_flow_order_whatever_order_the_engine_sends() {
        let stages = vec![
            st("pick"),
            st("read"),
            st("mystery"),
            st("faces"),
            st("detect"),
        ];
        let ids: Vec<String> = order_stages(Some(&stages))
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(ids, ["read", "detect", "faces", "pick", "mystery"]);
        assert_eq!(order_stages(None), Vec::<PipelineStage>::new());
    }

    #[test]
    fn stage_status_off_pending_active_done() {
        assert_eq!(stage_status(Some(&st("read"))), "pending");
        assert_eq!(
            stage_status(Some(&PipelineStage {
                workers_busy: 1,
                ..st("read")
            })),
            "active"
        );
        assert_eq!(
            stage_status(Some(&PipelineStage {
                done: 40,
                ..st("read")
            })),
            "active"
        );
        assert_eq!(
            stage_status(Some(&PipelineStage {
                done: 100,
                ..st("read")
            })),
            "done"
        );
        assert_eq!(
            stage_status(Some(&PipelineStage {
                done: 100,
                workers_busy: 1,
                ..st("read")
            })),
            "active",
            "still busy is not done"
        );
        assert_eq!(
            stage_status(Some(&PipelineStage {
                total: 0,
                ..st("group")
            })),
            "pending",
            "an empty stage with workers has not started"
        );
        assert_eq!(
            stage_status(Some(&PipelineStage {
                total: 0,
                workers_total: 0,
                ..st("faces")
            })),
            "off",
            "no workers and nothing to do: not part of this shoot"
        );
        assert_eq!(stage_status(None), "pending");
    }

    #[test]
    fn the_backlog_in_front_of_a_stage_is_what_upstream_finished_and_it_has_not_taken() {
        let o = [
            PipelineStage {
                done: 80,
                ..st("read")
            },
            PipelineStage {
                done: 30,
                ..st("detect")
            },
            PipelineStage {
                done: 30,
                ..st("sharpness")
            },
        ];
        assert_eq!(ready_queue(&o, 0), 0, "the first stage is a source");
        assert_eq!(ready_queue(&o, 1), 50);
        assert_eq!(ready_queue(&o, 2), 0);
        let skip = [
            PipelineStage {
                done: 60,
                ..st("detect")
            },
            PipelineStage {
                total: 0,
                workers_total: 0,
                ..st("faces")
            },
            PipelineStage {
                done: 10,
                total: 40,
                ..st("identify")
            },
        ];
        assert_eq!(
            ready_queue(&skip, 2),
            30,
            "an off stage is skipped for its upstream"
        );
        let bounded = [
            PipelineStage {
                done: 100,
                ..st("a")
            },
            PipelineStage {
                total: 20,
                done: 0,
                ..st("b")
            },
        ];
        assert_eq!(ready_queue(&bounded, 1), 20, "bounded by its own total");
        let wait = [
            PipelineStage {
                total: 40,
                done: 10,
                ..st("identify")
            },
            PipelineStage {
                total: 100,
                done: 0,
                ..st("group")
            },
        ];
        assert_eq!(
            ready_queue(&wait, 1),
            0,
            "grouping waits for every frame, so nothing queues yet"
        );
        let ready = [
            PipelineStage {
                total: 40,
                done: 40,
                ..st("identify")
            },
            PipelineStage {
                total: 100,
                done: 0,
                ..st("group")
            },
        ];
        assert_eq!(ready_queue(&ready, 1), 100);
    }

    #[test]
    fn the_bottleneck_is_the_biggest_backlog_a_tie_goes_to_the_slower_stage_small_backlogs_are_just_flow(
    ) {
        let big = |id: &str| PipelineStage {
            total: 1000,
            ..st(id)
        };
        let jam = [
            PipelineStage {
                done: 400,
                ..big("read")
            },
            PipelineStage {
                done: 120,
                workers_busy: 2,
                rate_per_s: 40.0,
                ..big("detect")
            },
            PipelineStage {
                done: 118,
                workers_busy: 1,
                rate_per_s: 39.0,
                ..big("sharpness")
            },
            PipelineStage {
                done: 118,
                ..big("faces")
            },
        ];
        assert_eq!(bottleneck(Some(&jam), None, 3), Some("detect".to_string()));
        let diff = |s: &PipelineStage| PipelineStage {
            done: if s.id == "read" { 100 } else { 98 },
            ..s.clone()
        };
        let little: Vec<PipelineStage> = jam.iter().map(diff).collect();
        assert_eq!(
            bottleneck(Some(&little), None, 3),
            None,
            "a backlog of two is not a jam"
        );
        let tie = [
            PipelineStage {
                done: 100,
                ..st("read")
            },
            PipelineStage {
                done: 0,
                rate_per_s: 50.0,
                ..st("a")
            },
            PipelineStage {
                done: 0,
                rate_per_s: 12.0,
                ..st("b")
            },
        ];
        assert_eq!(
            bottleneck(
                Some(&[
                    PipelineStage {
                        done: 100,
                        ..st("read")
                    },
                    PipelineStage {
                        done: 0,
                        rate_per_s: 50.0,
                        ..st("detect")
                    },
                ]),
                None,
                3
            ),
            Some("detect".to_string())
        );
        assert_eq!(bottleneck(Some(&tie[..2]), None, 3), Some("a".to_string()));
        assert_eq!(
            bottleneck(
                Some(&[
                    PipelineStage {
                        done: 100,
                        ..st("read")
                    },
                    PipelineStage {
                        done: 50,
                        rate_per_s: 40.0,
                        ..st("detect")
                    },
                    PipelineStage {
                        done: 0,
                        rate_per_s: 12.0,
                        ..st("sharpness")
                    },
                ]),
                None,
                3
            ),
            Some("sharpness".to_string()),
            "the slower of two equal backlogs"
        );
        assert_eq!(
            bottleneck(
                Some(&[
                    PipelineStage {
                        done: 100,
                        ..st("read")
                    },
                    PipelineStage {
                        done: 50,
                        rate_per_s: 40.0,
                        ..st("detect")
                    },
                    PipelineStage {
                        done: 0,
                        rate_per_s: 0.0,
                        ..st("sharpness")
                    },
                ]),
                None,
                3
            ),
            Some("detect".to_string()),
            "an unknown rate counts as fast"
        );
        assert_eq!(
            bottleneck(
                Some(&[
                    PipelineStage {
                        done: 100,
                        ..st("read")
                    },
                    PipelineStage {
                        done: 0,
                        workers_total: 0,
                        total: 0,
                        ..st("detect")
                    },
                ]),
                None,
                3
            ),
            None,
            "a stage with no workers is not running"
        );
        assert_eq!(bottleneck(None, None, 3), None);
        // at the very start nothing has finished upstream, so nothing is a bottleneck
        assert_eq!(
            bottleneck(Some(&[st("read"), st("detect"), st("sharpness")]), None, 3),
            None
        );
    }

    #[test]
    fn with_workers_that_carry_a_frame_through_every_stage_the_stage_most_of_them_are_inside_is_the_bottleneck(
    ) {
        let flat = [
            PipelineStage {
                done: 50,
                ..st("read")
            },
            PipelineStage {
                done: 50,
                ..st("detect")
            },
            PipelineStage {
                done: 50,
                ..st("sharpness")
            },
        ];
        assert_eq!(
            bottleneck(
                Some(&flat),
                Some(&[
                    lane("detect", 0, "busy"),
                    lane("detect", 1, "busy"),
                    lane("detect", 2, "waiting"),
                    lane("read", 3, "busy"),
                    lane("sharpness", 4, "busy"),
                ]),
                3
            ),
            Some("detect".to_string())
        );
        assert_eq!(
            bottleneck(
                Some(&flat),
                Some(&[lane("detect", 0, "busy"), lane("read", 1, "busy")]),
                3
            ),
            None,
            "one worker is not a pile-up"
        );
        assert_eq!(
            bottleneck(
                Some(&flat),
                Some(&[
                    lane("detect", 0, "busy"),
                    lane("detect", 1, "busy"),
                    lane("read", 2, "busy"),
                    lane("read", 3, "busy"),
                ]),
                3
            ),
            None,
            "a tie is not a bottleneck"
        );
        assert_eq!(
            bottleneck(
                Some(&flat),
                Some(&[lane("read", 0, "idle"), lane("read", 1, "idle")]),
                3
            ),
            None,
            "idle workers do not count"
        );
    }

    #[test]
    fn overall_progress_and_eta_come_from_every_stage_not_the_one_the_header_names() {
        let stages = [
            PipelineStage {
                done: 100,
                ..st("read")
            },
            PipelineStage {
                done: 40,
                workers_busy: 2,
                eta_s: Some(30.0),
                ..st("detect")
            },
            PipelineStage {
                done: 20,
                workers_busy: 1,
                eta_s: Some(12.0),
                ..st("sharpness")
            },
            PipelineStage {
                total: 0,
                workers_total: 0,
                ..st("faces")
            },
        ];
        assert!(
            (overall_fraction(Some(&stages), None) - (1.0 + 0.4 + 0.2) / 3.0).abs() < 1e-12,
            "an off stage does not drag the bar"
        );
        assert_eq!(overall_fraction(Some(&[]), None), 0.0);
        assert_eq!(
            overall_eta(Some(&stages), None),
            Some(30.0),
            "the slowest running stage decides"
        );
        let with_identify: Vec<PipelineStage> = stages
            .iter()
            .cloned()
            .chain([PipelineStage {
                done: 5,
                workers_busy: 1,
                eta_s: None,
                ..st("identify")
            }])
            .collect();
        assert_eq!(
            overall_eta(Some(&with_identify), None),
            None,
            "a running stage with no ETA yet means no honest ETA"
        );
        assert_eq!(
            overall_eta(
                Some(&[PipelineStage {
                    done: 100,
                    ..st("read")
                }]),
                None
            ),
            None,
            "nothing running"
        );
        assert_eq!(overall_eta(None, None), None);
    }

    #[test]
    fn the_engines_weighted_overall_wins_over_the_per_stage_mean_and_the_fallback_stays() {
        let stages = [
            PipelineStage {
                done: 100,
                ..st("read")
            },
            PipelineStage {
                done: 40,
                workers_busy: 2,
                eta_s: Some(30.0),
                ..st("detect")
            },
        ];
        let overall = OverallHint {
            fraction: Some(0.12),
            eta_s: Some(42.0),
        };
        assert_eq!(
            overall_fraction(Some(&stages), Some(overall)),
            0.12,
            "the weighted fraction, not the stage mean"
        );
        assert_eq!(
            overall_eta(Some(&stages), Some(overall)),
            Some(42.0),
            "the engine knows about stages that have not started"
        );
        let mean = overall_fraction(Some(&stages), None);
        assert!(
            (mean - (1.0 + 0.4) / 2.0).abs() < 1e-12,
            "no overall: the old per-stage mean"
        );
        assert_eq!(
            overall_eta(Some(&stages), None),
            Some(30.0),
            "no overall: the old slowest-stage ETA"
        );
        assert_eq!(
            overall_fraction(
                Some(&stages),
                Some(OverallHint {
                    fraction: Some(1.7),
                    eta_s: None
                })
            ),
            1.0,
            "clamped to 0..1"
        );
        assert_eq!(
            overall_fraction(
                Some(&stages),
                Some(OverallHint {
                    fraction: Some(-2.0),
                    eta_s: None
                })
            ),
            0.0
        );
        assert_eq!(
            overall_eta(
                Some(&stages),
                Some(OverallHint {
                    fraction: None,
                    eta_s: None
                })
            ),
            None,
            "an overall without an ETA means unknown, not a guess"
        );
    }

    #[test]
    fn worker_lanes_reasons_and_counts() {
        let worker = |state: &str, waiting: Option<&str>| PipelineWorker {
            state: state.to_string(),
            waiting_for: waiting.map(str::to_string),
            ..Default::default()
        };
        assert_eq!(waiting_text(Some(&worker("idle", None))), "idle");
        assert_eq!(waiting_text(Some(&worker("busy", None))), "working");
        assert_eq!(
            waiting_text(Some(&worker("waiting", Some("gpu")))),
            "waiting for the GPU"
        );
        assert_eq!(
            waiting_text(Some(&worker("waiting", Some("ollama")))),
            "waiting for Ollama"
        );
        assert_eq!(
            waiting_text(Some(&worker("waiting", Some("lock")))),
            "waiting for a lock"
        );
        assert_eq!(
            waiting_text(Some(&worker("waiting", Some("paused")))),
            "paused"
        );
        assert_eq!(waiting_text(Some(&worker("waiting", None))), "waiting");
        let workers = vec![
            PipelineWorker {
                stage: "detect".into(),
                worker_index: 1,
                state: "waiting".into(),
                waiting_for: Some("gpu".into()),
                ..Default::default()
            },
            PipelineWorker {
                stage: "detect".into(),
                worker_index: 0,
                state: "busy".into(),
                ..Default::default()
            },
            PipelineWorker {
                stage: "read".into(),
                worker_index: 0,
                state: "idle".into(),
                ..Default::default()
            },
        ];
        let indexes: Vec<i64> = workers_of(Some(&workers), "detect")
            .into_iter()
            .map(|worker| worker.worker_index)
            .collect();
        assert_eq!(indexes, [0, 1]);
        assert_eq!(
            worker_counts(
                &PipelineStage {
                    workers_total: 2,
                    workers_busy: 1,
                    ..st("detect")
                },
                Some(&workers)
            ),
            WorkerCounts {
                busy: 1,
                waiting: 1,
                idle: 0
            }
        );
        assert_eq!(
            worker_counts(
                &PipelineStage {
                    workers_total: 3,
                    workers_busy: 1,
                    ..st("faces")
                },
                Some(&workers)
            ),
            WorkerCounts {
                busy: 1,
                waiting: 0,
                idle: 2
            },
            "no lanes yet: fall back to the stage totals"
        );
    }

    #[test]
    fn durations_and_rates_read_plainly() {
        assert_eq!(format_duration(Some(0.2)), "1 s");
        assert_eq!(format_duration(Some(42.4)), "42 s");
        assert_eq!(format_duration(Some(125.0)), "2 min 05 s");
        assert_eq!(format_duration(Some(4320.0)), "1 h 12 min");
        assert_eq!(format_duration(None), "");
        assert_eq!(format_duration(Some(-1.0)), "");
        assert_eq!(format_rate(Some(42.3)), "42/s");
        assert_eq!(format_rate(Some(3.44)), "3.4/s");
        assert_eq!(format_rate(Some(0.0)), "");
        assert_eq!(format_rate(None), "");
    }

    #[test]
    fn the_eta_says_estimating_until_the_projected_finish_settles() {
        let mut h: Vec<EtaPoint> = Vec::new();
        assert!(!eta_stable(None));
        assert!(
            push_eta_sample(None, 0.0, None, 10.0, 100.0, "").is_empty(),
            "no ETA, no history"
        );
        assert!(
            push_eta_sample(
                Some(&[EtaPoint {
                    finish: 1.0,
                    now: 1.0,
                    ..Default::default()
                }]),
                5.0,
                Some(30.0),
                0.0,
                100.0,
                ""
            )
            .is_empty(),
            "no progress yet resets"
        );
        // a steady estimate: finish at ~60 s while time passes
        for i in 0..6 {
            h = push_eta_sample(
                Some(&h),
                i as f64 * 250.0,
                Some(60.0 - i as f64 * 0.25),
                10.0 + i as f64,
                100.0,
                "",
            );
        }
        assert!(eta_stable(Some(&h)));
        // an estimate that keeps jumping
        let mut wild: Vec<EtaPoint> = Vec::new();
        for i in 0..8 {
            wild = push_eta_sample(
                Some(&wild),
                i as f64 * 250.0,
                Some(if i % 2 == 1 { 300.0 } else { 20.0 }),
                10.0 + i as f64,
                100.0,
                "",
            );
        }
        assert!(!eta_stable(Some(&wild)));
        // a machine getting slower mid-scan: the finish drifts later but stays
        // within half the time left
        let mut drift: Vec<EtaPoint> = Vec::new();
        for i in 0..10 {
            drift = push_eta_sample(
                Some(&drift),
                i as f64 * 1000.0,
                Some(240.0 + i as f64 * 6.0),
                100.0 + i as f64 * 10.0,
                300.0,
                "",
            );
        }
        assert!(
            eta_stable(Some(&drift)),
            "a drifting estimate is still an estimate"
        );
        // the smoothed readout is the median finish, not the newest sample
        assert!(eta_remaining(Some(&drift)).unwrap() > 200.0);
        assert_eq!(eta_remaining(Some(&[])), None);
        // history is bounded
        let mut long: Vec<EtaPoint> = Vec::new();
        for i in 0..40 {
            long = push_eta_sample(
                Some(&long),
                i as f64 * 250.0,
                Some(60.0 - i as f64 * 0.25),
                10.0 + i as f64,
                100.0,
                "",
            );
        }
        assert_eq!(long.len(), 12);
        assert_eq!(eta_label(Some(60.0), false), "estimating…");
        assert_eq!(eta_label(None, true), "estimating…");
        assert_eq!(eta_label(Some(125.0), true), "about 2 min 05 s");
        assert_eq!(eta_label(Some(0.4), true), "almost done");
    }

    #[test]
    fn the_eta_is_silent_early_follows_the_current_stage_rate_and_never_exceeds_2x_the_work_already_done(
    ) {
        let run =
            |from: i64, to: i64, stage: &str, rate: f64, base_done: f64, total: f64, step: i64| {
                let mut h: Vec<EtaPoint> = Vec::new();
                let mut s = from;
                while s <= to {
                    h = push_eta_sample(
                        Some(&h),
                        s as f64 * 1000.0,
                        Some(15.0),
                        (base_done + s as f64 * rate).round(),
                        total,
                        stage,
                    );
                    s += step;
                }
                h
            };
        let at =
            |h: &[EtaPoint], now_s: f64, done: f64, total: f64, stage: &str, started_at: f64| {
                estimate_eta(
                    Some(h),
                    now_s * 1000.0,
                    started_at * 1000.0,
                    done,
                    total,
                    stage,
                )
            };

        // 77 s scan: 8.3 s in, the true answer is 69 s; the screen must say
        // nothing rather than "~6 min".
        let early = run(1, 8, "detect", 3.87, 0.0, 300.0, 1);
        assert_eq!(
            at(&early, 8.3, 32.0, 300.0, "detect", 0.0),
            None,
            "not before 10 s and 15%"
        );

        // 300-frame C race at 22 s: 14 of 600 is still only 2%, so no estimate either.
        let race = run(1, 22, "read", 0.6, 0.0, 600.0, 1);
        assert_eq!(
            at(&race, 22.0, 14.0, 600.0, "read", 0.0),
            None,
            "a slow early read is not the cull rate"
        );

        // 62 s of 77: 240 of 300 done, ~15.5 s left. A median rate gives it within 25%.
        let late = run(51, 62, "detect", 3.87, 0.0, 300.0, 1);
        let eta = at(&late, 62.0, 240.0, 300.0, "detect", 0.0).expect("sane late ETA");
        assert!(
            (eta - 15.5).abs() / 15.5 <= 0.25,
            "sane late ETA, got {eta}"
        );

        // A stage change starts a fresh rate window: a slow cull must not leak
        // into a fast group.
        let mut changed = run(1, 20, "detect", 1.0, 0.0, 100.0, 1);
        let mut next = run(21, 24, "group", 4.0, 20.0, 100.0, 1);
        changed.append(&mut next);
        let from = changed.len().saturating_sub(12);
        changed = changed[from..].to_vec();
        let after = at(&changed, 24.0, 36.0, 100.0, "group", 0.0).expect("the fast stage wins");
        assert!(after < 30.0, "the fast stage wins, got {after}");
        assert_eq!(
            at(&changed, 24.0, 36.0, 100.0, "sharpness", 0.0),
            None,
            "a stage with no samples yet has no ETA"
        );

        // Restart: a new run starts its clock again and stays silent for 10 s.
        assert_eq!(
            at(
                &run(1, 4, "detect", 3.87, 0.0, 100.0, 1),
                2.0,
                50.0,
                100.0,
                "detect",
                0.0
            ),
            None
        );

        // Pause: a held done count is skipped, so the median rate is not dragged
        // to zero.
        let mut paused: Vec<EtaPoint> = Vec::new();
        for s in 0..=10 {
            paused = push_eta_sample(
                Some(&paused),
                s as f64 * 1000.0,
                Some(15.0),
                s as f64,
                100.0,
                "detect",
            );
        }
        for s in 11..=30 {
            paused = push_eta_sample(
                Some(&paused),
                s as f64 * 1000.0,
                Some(15.0),
                10.0,
                100.0,
                "detect",
            );
        }
        for s in 31..=40 {
            paused = push_eta_sample(
                Some(&paused),
                s as f64 * 1000.0,
                Some(15.0),
                10.0 + (s - 30) as f64,
                100.0,
                "detect",
            );
        }
        let resumed =
            at(&paused, 40.0, 20.0, 100.0, "detect", 0.0).expect("pause does not poison the rate");
        assert!(
            resumed > 0.0 && resumed < 200.0,
            "pause does not poison the rate, got {resumed}"
        );

        // Clamp: a stalled tail may not claim the rest takes longer than 2x
        // elapsed per remaining/done item.
        let mut tail: Vec<EtaPoint> = Vec::new();
        for s in 90..=100 {
            tail = push_eta_sample(
                Some(&tail),
                s as f64 * 1000.0,
                Some(15.0),
                49.0 + (s - 90) as f64 * 0.1,
                100.0,
                "detect",
            );
        }
        assert_eq!(
            at(&tail, 100.0, 50.0, 100.0, "detect", 0.0),
            Some(200.0),
            "clamped to 2 x 100 s x 50/50"
        );
    }

    #[test]
    fn the_count_and_the_percent_come_from_the_same_weights() {
        let progress = |done: i64, total: i64, overall: Option<ScanOverall>| ScanProgress {
            done,
            total,
            overall: overall.unwrap_or_default(),
            ..Default::default()
        };
        // The engine's overall is weighted work units. 41% and 48 of 118 are the
        // same fact.
        assert_eq!(
            overall_count(Some(&progress(
                162,
                300,
                Some(ScanOverall {
                    done: 48.4,
                    total: 117.8,
                    fraction: 0.41,
                    ..Default::default()
                })
            ))),
            OverallCount {
                done: 48,
                total: 118,
                percent: 41,
                weighted: true
            }
        );
        // Older payloads with no overall use frames for both, so 162 of 300 is 54%.
        assert_eq!(
            overall_count(Some(&progress(162, 300, None))),
            OverallCount {
                done: 162,
                total: 300,
                percent: 54,
                weighted: false
            }
        );
        // The percent always follows the rounded count, never the engine's
        // separately rounded fraction.
        assert_eq!(
            overall_count(Some(&progress(
                0,
                0,
                Some(ScanOverall {
                    done: 14.0,
                    total: 600.0,
                    fraction: 0.16,
                    ..Default::default()
                })
            ))),
            OverallCount {
                done: 14,
                total: 600,
                percent: 2,
                weighted: true
            }
        );
        assert_eq!(
            overall_count(None),
            OverallCount {
                done: 0,
                total: 0,
                percent: 0,
                weighted: false
            }
        );
        assert_eq!(
            overall_count(Some(&progress(5, 0, None))),
            OverallCount {
                done: 5,
                total: 5,
                percent: 100,
                weighted: false
            }
        );
    }

    #[test]
    fn percent_and_the_summary_line() {
        assert_eq!(percent(5.0, 0.0), 0);
        assert_eq!(percent(150.0, 100.0), 100);
        assert_eq!(percent(1.0, 3.0), 33);
        assert_eq!(
            summary_line(
                3061.0,
                Some(&ScanFound {
                    bursts: 412,
                    keepers: 286,
                    soft: 640,
                    closed_eyes: 12,
                    ..Default::default()
                })
            ),
            "3,061 frames · 412 bursts · 286 suggested keepers · 640 soft · 12 closed eyes"
        );
        assert_eq!(
            summary_line(
                1.0,
                Some(&ScanFound {
                    bursts: 1,
                    keepers: 1,
                    soft: 0,
                    closed_eyes: 0,
                    ..Default::default()
                })
            ),
            "1 frame · 1 burst · 1 suggested keeper · 0 soft"
        );
        assert_eq!(
            summary_line(0.0, None),
            "0 frames · 0 bursts · 0 suggested keepers · 0 soft"
        );
    }

    #[test]
    fn worker_counts_stay_inside_the_pool_limits() {
        let limit = WorkerLimit {
            current: 4,
            min: 1,
            max: 8,
            default: 4,
            live: false,
            hint: None,
        };
        assert_eq!(clamp_workers(12.0, &limit), 8);
        assert_eq!(clamp_workers(0.0, &limit), 1);
        assert_eq!(clamp_workers(3.6, &limit), 4);
        assert_eq!(clamp_workers(f64::NAN, &limit), 4);
    }
}
