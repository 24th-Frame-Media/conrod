//! Pure logic for the Identify page: the steps of a run as nodes, the phase it
//! is in and how long the reading still takes.
//!
//! Port of `frontend/src/lib/ingest.mjs`.
//!
//! Two pieces the JS imports from other modules are local copies for now, since
//! those modules are other lanes' files: `normalize_identify_order` from
//! `settings.mjs` (lane P4), and the vision words, which live in
//! `identify_flow` here.

use crate::decider::DeciderNode;
use crate::identify_flow::{decider_step_node, flow_nodes};
use crate::scan::{estimate_eta, EtaPoint};
use crate::subjects::SubjectWords;
use crate::types::IdentifyLive;

/// The default Identify stage order.
const DEFAULT_IDENTIFY_ORDER: [&str; 3] = ["ocr", "decision", "vision"];

/// Normalise a configured Identify stage order: known keys only, no duplicates,
/// and every missing key appended in the default order.
///
/// Temporary home: `settings.mjs` is lane P4's file (`settings.rs`).
pub fn normalize_identify_order(order: Option<&[String]>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in order.unwrap_or(&[]) {
        let lower = raw.trim().to_lowercase();
        let key = lower
            .strip_prefix("identify:")
            .unwrap_or(&lower)
            .to_string();
        if DEFAULT_IDENTIFY_ORDER.contains(&key.as_str()) && !out.contains(&key) {
            out.push(key);
        }
    }
    for def in DEFAULT_IDENTIFY_ORDER {
        if !out.iter().any(|key| key == def) {
            out.push(def.to_string());
        }
    }
    out
}

/// One drawn node of the ingest flowchart.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IngestNode {
    pub id: String,
    pub number: String,
    pub label: String,
    pub sub: String,
    pub meta: String,
    pub title: String,
    pub state: &'static str,
    pub off: bool,
    pub failed: bool,
    pub reason: String,
    pub filter: Option<String>,
}

fn from_decider(node: DeciderNode, filter: Option<&str>) -> IngestNode {
    IngestNode {
        id: node.id.to_string(),
        number: node.number,
        label: node.label,
        sub: node.sub,
        meta: node.meta,
        title: node.title,
        state: node.state,
        off: node.off,
        failed: false,
        reason: String::new(),
        filter: node
            .filter
            .map(str::to_string)
            .or_else(|| filter.map(str::to_string)),
    }
}

/// The identify-only flowchart: places READ (OCR), DECIDER, and VISION in the
/// user's configured `identify_order` (default: OCR → DECIDER → VISION) between
/// LOAD/CROP and ENTRY LIST/RESULT.
pub fn identify_nodes(
    live: Option<&IdentifyLive>,
    model: &str,
    decider: Option<&crate::types::DeciderLive>,
    serving: Option<&str>,
    subject: &SubjectWords,
    identify_order: Option<&[String]>,
) -> Vec<IngestNode> {
    let base: Vec<IngestNode> = flow_nodes(live, model, None, subject)
        .into_iter()
        .map(|node| IngestNode {
            id: node.label.to_lowercase(),
            number: node.number,
            label: node.label.clone(),
            sub: node.sub.clone(),
            meta: String::new(),
            title: node.sub,
            state: node.state,
            off: node.off,
            failed: false,
            reason: String::new(),
            filter: None,
        })
        .collect();
    let step = live
        .and_then(|live| live.decider.as_ref())
        .or(decider)
        .and_then(|decider| {
            decider_step_node(
                Some(decider),
                serving,
                live.and_then(|live| live.phase.as_ref()),
            )
        });
    let mut middle: Vec<IngestNode> = Vec::new();
    // A stage the album switched off is drawn off here too: the engine sends
    // the keys in the run's feed.
    let off = |stage: &str| live.is_some_and(|live| live.off_stages.iter().any(|key| key == stage));
    for key in normalize_identify_order(identify_order) {
        match key.as_str() {
            "ocr" => {
                let mut node = base[2].clone();
                node.off |= off("ocr");
                middle.push(node);
            }
            "decision" => {
                if let Some(step) = step.clone() {
                    let mut node = from_decider(step, None);
                    node.off |= off("decision");
                    middle.push(node);
                }
            }
            "vision" => {
                let mut node = base[3].clone();
                node.off |= off("vision");
                middle.push(node);
            }
            _ => {}
        }
    }
    let mut nodes = vec![base[0].clone(), base[1].clone()];
    nodes.extend(middle);
    nodes.push(base[4].clone());
    nodes.push(base[5].clone());
    nodes
        .into_iter()
        .enumerate()
        .map(|(i, node)| IngestNode {
            number: format!("{:02}", i + 1),
            ..node
        })
        .collect()
}

/// Which screen the phase is read for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IngestMode {
    #[default]
    Ingest,
    Identify,
}

/// Which phase the run is in. `scan.state` is `idle` | `starting` | `running` |
/// `done` | `stopped` | `error`; `identify` is the run's identify snapshot
/// (already filtered to this run); `identifying` is whether the engine lists an
/// identify operation for the album. In `identify` mode only the vision phase
/// exists.
pub fn ingest_phase(
    mode: IngestMode,
    scan: Option<&crate::types::ScanProgress>,
    identify: Option<&IdentifyLive>,
    identifying: bool,
) -> &'static str {
    if mode == IngestMode::Identify {
        let Some(identify) = identify else {
            return if identifying { "starting" } else { "idle" };
        };
        return if identify.state == "running" {
            if comparing_bursts(Some(identify)) {
                "peaks"
            } else {
                "vision"
            }
        } else if identify.state == "done" {
            "done"
        } else if identify.state == "stopped" {
            "stopped"
        } else {
            "error"
        };
    }
    let state = scan.map(|scan| scan.state.as_str()).unwrap_or("idle");
    if state == "idle" || state == "starting" || state == "error" || state == "stopped" {
        return match state {
            "idle" => "idle",
            "starting" => "starting",
            "error" => "error",
            _ => "stopped",
        };
    }
    if state == "running" {
        let stage = scan.map(|scan| scan.stage.as_str()).unwrap_or("");
        if stage == "group" || stage == "pick" {
            return if stage == "group" { "group" } else { "pick" };
        }
        // `identify:ocr|decision|vision` are first-class pipeline stages, not
        // the standalone vision run, so they stay in the scan phase. The legacy
        // single `identify` id and a live identify event still mean the vision
        // phase.
        if stage == "identify"
            || identify
                .map(|identify| identify.state == "running")
                .unwrap_or(false)
        {
            return if comparing_bursts(identify) {
                "peaks"
            } else {
                "vision"
            };
        }
        return "scan";
    }
    if identify
        .map(|identify| identify.state == "running")
        .unwrap_or(false)
        || identifying
    {
        return if comparing_bursts(identify) {
            "peaks"
        } else {
            "vision"
        };
    }
    if identify
        .map(|identify| identify.state == "stopped")
        .unwrap_or(false)
    {
        return "stopped";
    }
    if identify
        .map(|identify| identify.state == "error")
        .unwrap_or(false)
    {
        return "error";
    }
    "done"
}

/// Is the identify run past the cars, comparing each burst for its peak? The
/// header says so instead of holding a stale "Cars 5 / 5" while the moments lane
/// still works.
pub fn comparing_bursts(identify: Option<&IdentifyLive>) -> bool {
    identify
        .and_then(|identify| identify.phase.as_ref())
        .map(|phase| phase.name == "peaks" && phase.state == "running")
        .unwrap_or(false)
}

/// A phase that still has work in flight.
pub fn phase_running(phase: &str) -> bool {
    matches!(
        phase,
        "starting" | "scan" | "group" | "pick" | "vision" | "peaks"
    )
}

/// The dot's colour class: `running`, `done`, `stopped` (also paused) or
/// `error`.
pub fn phase_tone(phase: &str, paused: bool) -> &'static str {
    if paused && phase_running(phase) && phase != "starting" {
        return "stopped";
    }
    match phase {
        "done" => "done",
        "stopped" => "stopped",
        "error" => "error",
        _ if phase_running(phase) => "running",
        _ => "stopped",
    }
}

/// The counter one identify stage is judged by.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IdentifyMeasure {
    pub stage: String,
    pub done: f64,
    pub total: f64,
}

/// Seconds left for the identify run from its own pace, or `None` before a car
/// is done.
pub fn identify_measure(identify: Option<&IdentifyLive>) -> IdentifyMeasure {
    let Some(identify) = identify else {
        return IdentifyMeasure {
            stage: "vision".to_string(),
            done: 0.0,
            total: 0.0,
        };
    };
    if let Some(phase) = identify
        .phase
        .as_ref()
        .filter(|phase| !phase.name.is_empty())
    {
        if phase.total > 0 {
            return IdentifyMeasure {
                stage: phase.name.clone(),
                done: phase.done.max(0) as f64,
                total: phase.total.max(0) as f64,
            };
        }
    }
    IdentifyMeasure {
        stage: "vision".to_string(),
        done: identify.done.max(0) as f64,
        total: identify.total.max(0) as f64,
    }
}

/// Add one progress sample to the identify snapshot before it is cached.
/// Samples belong to the stage that is actually counting (moments/peaks when a
/// phase runs, else naming), and a stage or total change starts a fresh window,
/// so one stage's pace never leaks into another's.
pub fn with_eta_sample(
    previous: Option<&IdentifyLive>,
    identify: Option<&IdentifyLive>,
    now: f64,
) -> Option<IdentifyLive> {
    let identify = identify?;
    // The run-level phase (moments, then bursts) replaces its own counters as
    // it moves on, so the finished summary loses the frame count it just
    // judged. Keep the largest phase count this run showed.
    let phase_done = identify.phase.as_ref().map(|phase| phase.done).unwrap_or(0);
    let phase_total = identify
        .phase
        .as_ref()
        .map(|phase| phase.total)
        .unwrap_or(0);
    let seen = previous
        .and_then(|previous| previous.phase_seen)
        .unwrap_or(0)
        .max(phase_done)
        .max(phase_total);
    let seen_done = previous
        .and_then(|previous| previous.phase_done)
        .unwrap_or(0)
        .max(phase_done);
    let mut base = identify.clone();
    if seen > 0 {
        base.phase_seen = Some(seen);
    }
    if seen_done > 0 {
        base.phase_done = Some(seen_done);
    }
    if identify.state != "running" {
        return Some(base);
    }
    let measure = identify_measure(Some(identify));
    if !(measure.total > 0.0) {
        return Some(base);
    }
    let same = previous
        .map(|previous| {
            previous.eta_stage.as_deref() == Some(measure.stage.as_str())
                && previous.eta_total == Some(measure.total)
        })
        .unwrap_or(false);
    let mut history: Vec<crate::types::EtaSample> = if same {
        previous
            .map(|previous| previous.eta_history.clone())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    history.push(crate::types::EtaSample {
        now,
        done: measure.done,
        total: measure.total,
        stage: measure.stage.clone(),
    });
    if history.len() > 16 {
        let excess = history.len() - 16;
        history.drain(..excess);
    }
    base.eta_stage = Some(measure.stage);
    base.eta_total = Some(measure.total);
    base.eta_history = history;
    Some(base)
}

/// Seconds left for the identify run from recent per-frame rates. The same rule
/// as the scan: no ETA before the first max(10 s, 15 %) of a stage, the median
/// of its recent rates, and never more than 2x the elapsed time extrapolated.
pub fn identify_eta(identify: Option<&IdentifyLive>, now: f64) -> Option<f64> {
    let identify = identify?;
    if identify.state != "running" {
        return None;
    }
    let measure = identify_measure(Some(identify));
    if !(measure.total > 0.0) {
        return None;
    }
    if identify.eta_history.is_empty() {
        return None;
    }
    let started_at = identify.eta_history[0].now;
    let points: Vec<EtaPoint> = identify
        .eta_history
        .iter()
        .map(|sample| EtaPoint {
            now: sample.now,
            done: sample.done,
            total: sample.total,
            stage: sample.stage.clone(),
        })
        .collect();
    estimate_eta(
        Some(&points),
        now,
        started_at,
        measure.done,
        measure.total,
        &measure.stage,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subjects::VEHICLES;
    use crate::types::{DeciderLive, IdentifyPhase};

    fn live(stage: &str) -> IdentifyLive {
        IdentifyLive {
            stage: stage.to_string(),
            state: "running".to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn the_identify_only_chart_keeps_the_six_identify_nodes_and_none_is_a_filter() {
        let nodes = identify_nodes(Some(&live("vision")), "qwen", None, None, &VEHICLES, None);
        assert_eq!(
            nodes.iter().map(|n| n.label.clone()).collect::<Vec<_>>(),
            ["Load", "Crop", "Read", "Vision", "Entry list", "Result"]
        );
        assert!(nodes.iter().all(|node| node.filter.is_none()));
        assert_eq!(nodes[3].sub, "Reading vehicles: Qwen");
    }

    #[test]
    fn the_identify_only_chart_dims_a_stage_the_album_switched_off() {
        let mut off = live("vision");
        off.off_stages = vec!["ocr".into(), "decision".into()];
        let nodes = identify_nodes(Some(&off), "qwen", None, None, &VEHICLES, None);
        let read = nodes.iter().find(|node| node.id == "read").expect("Read");
        assert!(read.off, "OCR is off, so the Read node is dimmed");
        assert!(
            nodes
                .iter()
                .find(|node| node.id == "vision")
                .expect("Vision")
                .off
                == false,
            "Vision runs"
        );
        // The DECIDER node is off too when the album switched it off.
        let decider = DeciderLive {
            state: "running".into(),
            ..Default::default()
        };
        let nodes = identify_nodes(Some(&off), "qwen", Some(&decider), None, &VEHICLES, None);
        let decider = nodes
            .iter()
            .find(|node| node.id == "decider")
            .expect("decider");
        assert!(decider.off, "Decision is off for the album");
    }

    #[test]
    fn the_phase_follows_the_scan_then_the_identify_run() {
        let scan = |state: &str, stage: &str| crate::types::ScanProgress {
            state: state.into(),
            stage: stage.into(),
            ..Default::default()
        };
        let running = IdentifyLive {
            state: "running".into(),
            ..Default::default()
        };
        assert_eq!(
            ingest_phase(IngestMode::Ingest, Some(&scan("idle", "")), None, false),
            "idle"
        );
        assert_eq!(
            ingest_phase(IngestMode::Ingest, Some(&scan("starting", "")), None, false),
            "starting"
        );
        assert_eq!(
            ingest_phase(
                IngestMode::Ingest,
                Some(&scan("running", "detect")),
                None,
                false
            ),
            "scan"
        );
        assert_eq!(
            ingest_phase(
                IngestMode::Ingest,
                Some(&scan("running", "group")),
                None,
                false
            ),
            "group"
        );
        assert_eq!(
            ingest_phase(
                IngestMode::Ingest,
                Some(&scan("running", "pick")),
                None,
                false
            ),
            "pick"
        );
        assert_eq!(
            ingest_phase(
                IngestMode::Ingest,
                Some(&scan("running", "identify")),
                None,
                false
            ),
            "vision",
            "a one-shot scan sits in its identify stage"
        );
        assert_eq!(
            ingest_phase(
                IngestMode::Ingest,
                Some(&scan("running", "sharpness")),
                Some(&running),
                false
            ),
            "vision"
        );
        assert_eq!(
            ingest_phase(IngestMode::Ingest, Some(&scan("done", "")), None, false),
            "done"
        );
        assert_eq!(
            ingest_phase(
                IngestMode::Ingest,
                Some(&scan("done", "")),
                Some(&running),
                false
            ),
            "vision",
            "identify keeps the run going after the scan"
        );
        assert_eq!(
            ingest_phase(IngestMode::Ingest, Some(&scan("done", "")), None, true),
            "vision"
        );
        assert_eq!(
            ingest_phase(
                IngestMode::Ingest,
                Some(&scan("done", "")),
                Some(&IdentifyLive {
                    state: "done".into(),
                    ..Default::default()
                }),
                false
            ),
            "done"
        );
        assert_eq!(
            ingest_phase(
                IngestMode::Ingest,
                Some(&scan("done", "")),
                Some(&IdentifyLive {
                    state: "error".into(),
                    ..Default::default()
                }),
                false
            ),
            "error"
        );
        assert_eq!(
            ingest_phase(IngestMode::Ingest, Some(&scan("stopped", "")), None, false),
            "stopped"
        );
        assert_eq!(
            ingest_phase(IngestMode::Identify, None, None, false),
            "idle"
        );
        assert_eq!(
            ingest_phase(IngestMode::Identify, None, None, true),
            "starting"
        );
        assert_eq!(
            ingest_phase(IngestMode::Identify, None, Some(&running), false),
            "vision"
        );
        assert_eq!(
            ingest_phase(
                IngestMode::Identify,
                None,
                Some(&IdentifyLive {
                    state: "stopped".into(),
                    ..Default::default()
                }),
                false
            ),
            "stopped"
        );
        assert!(phase_running("vision"));
        assert!(!phase_running("done"));
    }

    #[test]
    fn past_the_cars_the_run_is_its_own_phase_comparing_bursts_with_the_count() {
        let peaks = IdentifyLive {
            state: "running".into(),
            done: 5,
            total: 5,
            stage: "done".into(),
            workers: Some(0),
            phase: Some(IdentifyPhase {
                name: "peaks".into(),
                done: 12,
                total: 214,
                state: "running".into(),
            }),
            decider: Some(DeciderLive {
                state: "ready".into(),
                done: 5,
                busy: 0,
                current: None,
                recent: Vec::new(),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(comparing_bursts(Some(&peaks)));
        assert_eq!(
            ingest_phase(IngestMode::Identify, None, Some(&peaks), false),
            "peaks"
        );
        assert_eq!(
            ingest_phase(
                IngestMode::Ingest,
                Some(&crate::types::ScanProgress {
                    state: "done".into(),
                    ..Default::default()
                }),
                Some(&peaks),
                false
            ),
            "peaks",
            "a scan that finished its cars follows the identify run"
        );
        assert!(phase_running("peaks"));
        // The chart names the work, and the DECIDER node does not tick until it
        // ends.
        let nodes = identify_nodes(
            Some(&peaks),
            "qwen",
            None,
            None,
            &crate::subjects::SUBJECTS,
            None,
        );
        let decider = nodes
            .iter()
            .find(|node| node.id == "decider")
            .expect("decider");
        assert_eq!(decider.state, "active");
        assert!(decider.meta.contains("Comparing bursts 12/214"));
        // The phase's terminal is the only tick, and the run's own state
        // follows it.
        let ended = IdentifyLive {
            state: "done".into(),
            phase: Some(IdentifyPhase {
                name: "peaks".into(),
                done: 214,
                total: 214,
                state: "done".into(),
            }),
            ..peaks.clone()
        };
        assert!(!comparing_bursts(Some(&ended)));
        assert_eq!(
            identify_nodes(
                Some(&ended),
                "qwen",
                None,
                None,
                &crate::subjects::SUBJECTS,
                None
            )
            .iter()
            .find(|node| node.id == "decider")
            .expect("decider")
            .state,
            "done"
        );
        assert_eq!(
            ingest_phase(IngestMode::Identify, None, Some(&ended), false),
            "done"
        );
        // A run still on its cars has no phase of its own.
        let no_phase = IdentifyLive {
            phase: None,
            ..peaks.clone()
        };
        assert!(!comparing_bursts(Some(&no_phase)));
        assert!(!comparing_bursts(None));
    }

    #[test]
    fn identify_time_left_is_denoised_like_the_scan_from_recent_stage_rates() {
        let at = |stage: &str, points: &[(f64, f64, f64)]| -> Vec<crate::types::EtaSample> {
            points
                .iter()
                .map(|(now, done, total)| crate::types::EtaSample {
                    now: *now,
                    done: *done,
                    total: *total,
                    stage: stage.to_string(),
                })
                .collect()
        };
        // The report's moments stage: 19/300 after a minute, 44/300 after ten.
        // The old helper divided the whole run's elapsed time by this stage's
        // count and showed 1 h 37 min; there is no ETA before 15 % or 10 s.
        let moments = at(
            "moments",
            &[
                (60_000.0, 19.0, 300.0),
                (120_000.0, 24.0, 300.0),
                (180_000.0, 29.0, 300.0),
                (240_000.0, 34.0, 300.0),
                (300_000.0, 39.0, 300.0),
                (360_000.0, 44.0, 300.0),
                (620_000.0, 45.0, 300.0),
            ],
        );
        let with_phase =
            |name: &str, done: i64, total: i64, history: Vec<crate::types::EtaSample>| {
                IdentifyLive {
                    state: "running".into(),
                    phase: Some(IdentifyPhase {
                        name: name.into(),
                        done,
                        total,
                        state: "running".into(),
                    }),
                    eta_history: history,
                    ..Default::default()
                }
            };
        assert_eq!(
            identify_eta(
                Some(&with_phase("moments", 19, 300, moments.clone())),
                60_000.0
            ),
            None,
            "no ETA before the stage has 15 % or 10 s"
        );
        assert_eq!(
            identify_eta(
                Some(&with_phase("moments", 44, 300, moments.clone())),
                600_000.0
            ),
            None,
            "14.7 % is still too early"
        );
        let settled = identify_eta(
            Some(&with_phase("moments", 45, 300, moments.clone())),
            620_000.0,
        )
        .expect("settled");
        assert!(
            settled > 45.0 * 60.0 && settled < 60.0 * 60.0,
            "about 50 min, not 1 h 37: {settled}"
        );
        // A stage change starts a fresh window: the old stage's rate never
        // leaks in.
        assert_eq!(
            identify_eta(
                Some(&with_phase("peaks", 1, 10, moments.clone())),
                620_000.0
            ),
            None
        );
        // Naming's own pace, not the run's: 150/174 over 24 min extrapolates to
        // the remaining 24 at the same recent rate, never 2 h 44.
        let naming = at(
            "vision",
            &[
                (0.0, 0.0, 174.0),
                (60_000.0, 10.0, 174.0),
                (120_000.0, 20.0, 174.0),
                (180_000.0, 30.0, 174.0),
                (240_000.0, 40.0, 174.0),
                (300_000.0, 50.0, 174.0),
                (360_000.0, 60.0, 174.0),
                (420_000.0, 70.0, 174.0),
                (1_440_000.0, 150.0, 174.0),
            ],
        );
        let left = identify_eta(
            Some(&IdentifyLive {
                state: "running".into(),
                done: 150,
                total: 174,
                eta_history: naming,
                ..Default::default()
            }),
            1_440_000.0,
        )
        .expect("naming left");
        assert!(left < 600.0, "naming left is minutes, not hours: {left}");
        assert_eq!(
            identify_eta(
                Some(&IdentifyLive {
                    state: "running".into(),
                    done: 0,
                    total: 30,
                    ..Default::default()
                }),
                1_000.0
            ),
            None
        );
        assert_eq!(
            identify_eta(
                Some(&IdentifyLive {
                    state: "done".into(),
                    done: 30,
                    total: 30,
                    ..Default::default()
                }),
                1_000.0
            ),
            None
        );
    }

    #[test]
    fn a_finished_run_keeps_the_frame_count_it_judged_after_the_moments_phase_is_replaced() {
        let base = IdentifyLive {
            job_id: 1,
            state: "running".into(),
            done: 0,
            total: 0,
            stage: "vision".into(),
            ..Default::default()
        };
        let moments = IdentifyLive {
            phase: Some(IdentifyPhase {
                name: "moments".into(),
                done: 5,
                total: 8,
                state: "running".into(),
            }),
            ..base.clone()
        };
        let kept = with_eta_sample(None, Some(&moments), 1000.0).expect("kept");
        assert_eq!(kept.phase_seen, Some(8));
        assert_eq!(kept.phase_done, Some(5));
        let peaks = IdentifyLive {
            phase: Some(IdentifyPhase {
                name: "peaks".into(),
                done: 0,
                total: 0,
                state: "running".into(),
            }),
            ..base.clone()
        };
        let merged = with_eta_sample(Some(&kept), Some(&peaks), 2000.0).expect("merged");
        assert_eq!(
            merged.phase_seen,
            Some(8),
            "the bursts phase does not wipe the frame count"
        );
        assert_eq!(merged.phase_done, Some(5));
        let final_ = with_eta_sample(
            Some(&merged),
            Some(&IdentifyLive {
                state: "done".into(),
                phase: Some(IdentifyPhase {
                    name: "peaks".into(),
                    done: 0,
                    total: 0,
                    state: "done".into(),
                }),
                ..peaks.clone()
            }),
            3000.0,
        )
        .expect("final");
        assert_eq!(final_.phase_seen, Some(8));
        assert_eq!(final_.phase_done, Some(5));
    }
}
