//! Pure logic for the unified ingest screen: one flowchart for scan + group +
//! pick + vision, lane state words, which lanes the grid shows, and the single
//! progress bar.
//!
//! Port of `frontend/src/lib/ingest.mjs`.
//!
//! Two pieces the JS imports from other modules are local copies for now, since
//! those modules are other lanes' files: `normalize_identify_order` from
//! `settings.mjs` (lane P4), and the vision words, which live in
//! `identify_flow` here.

use std::collections::HashMap;

use crate::decider::{decider_node, DeciderNode};
use crate::i18n::{fmt_number, t, tn};
use crate::identify_flow::{
    decider_step_node, flow_nodes, vision_model_words, vision_node_sub, vision_off_reason,
};
use crate::scan::{estimate_eta, eta_label, order_stages, stage_status, EtaPoint, STAGE_ORDER};
use crate::subjects::{detector_purpose, SubjectWords};
use crate::types::{
    IdentifyItem, IdentifyLive, LaneBox, PipelineStage, PipelineWorker, ScanRecentFrame,
};

/// The steps a scan lane carries a frame through, in order.
pub const SCAN_STEPS: [&str; 6] = ["read", "decode", "detect", "sharpness", "faces", "persist"];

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

/// The stage of a step; an unknown step keeps `fallback`.
pub fn stage_of_step(step: &str, fallback: &str) -> String {
    let stage = match step {
        "read" | "decode" => "read",
        "detect" => "detect",
        "sharpness" => "sharpness",
        "faces" | "persist" => "faces",
        _ => return fallback.to_string(),
    };
    stage.to_string()
}

/// Index of a step in [`SCAN_STEPS`], or -1.
pub fn step_index(step: Option<&str>) -> i64 {
    let step = step.unwrap_or("");
    SCAN_STEPS
        .iter()
        .position(|known| *known == step)
        .map(|i| i as i64)
        .unwrap_or(-1)
}

/// The header's `at`/`total` place of the head stage.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StagePlace {
    pub at: usize,
    pub total: usize,
}

/// Where the head stage sits among the steps that ACTUALLY RUN: greyed-off
/// nodes never count, and the trailing DONE card is not a stage. The header
/// says "Stage 5 of 6", never "Stage 8 of 6" on an album with three steps turned
/// off.
pub fn stage_place(nodes: Option<&[IngestNode]>, head_id: &str) -> StagePlace {
    let list: Vec<&IngestNode> = nodes
        .unwrap_or(&[])
        .iter()
        .filter(|node| !node.off && node.id != "done")
        .collect();
    let at = list
        .iter()
        .position(|node| node.id == head_id)
        .map(|i| i + 1)
        .unwrap_or(0);
    StagePlace {
        at,
        total: list.len(),
    }
}

const SCAN_NODE_IDS: [&str; 6] = ["read", "detect", "sharpness", "faces", "group", "pick"];

/// Sentence case for an engine label that arrives in capitals; acronyms (OCR)
/// stay as they are.
fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) if text.chars().count() > 3 && text == text.to_uppercase() => {
            format!("{first}{}", chars.as_str().to_lowercase())
        }
        _ => text.to_string(),
    }
}

fn node_label(id: &str) -> &'static str {
    match id {
        "read" => "Read",
        "detect" => "Detect",
        "sharpness" => "Sharpness",
        "faces" => "Faces",
        "group" => "Group",
        "pick" => "Pick",
        _ => "",
    }
}

fn node_purpose(id: &str) -> Option<&'static str> {
    Some(match id {
        "read" => "Opens each RAW",
        "faces" => "Finds faces and closed eyes",
        "group" => "Groups frames of one moment",
        "pick" => "Suggests one keeper per burst",
        _ => return None,
    })
}

fn stage_purpose(id: &str, subject: &SubjectWords) -> Option<String> {
    if id == "detect" {
        return Some(detector_purpose(Some(subject)));
    }
    if id == "sharpness" {
        return Some(t(
            "Checks the main {subject} is in focus",
            Some(&[("subject", subject.one.to_string())]),
            None,
        ));
    }
    node_purpose(id).map(|purpose| t(purpose, None, None))
}

const PHASES: [&str; 2] = ["group", "pick"];

fn is_phase(id: &str) -> bool {
    PHASES.contains(&id)
}

/// A number as the engine counters print it (`3,061`).
fn n(v: f64) -> String {
    fmt_number(if v.is_finite() {
        v.max(0.0).round()
    } else {
        0.0
    })
}

fn two(i: usize) -> String {
    format!("{:02}", i + 1)
}

/// Is a vision phase part of this run: the identify run reports in, or the scan
/// lists an identify stage that is on.
pub fn vision_expected(stages: Option<&[PipelineStage]>, identify: Option<&IdentifyLive>) -> bool {
    if identify.is_some() {
        return true;
    }
    stages.unwrap_or(&[]).iter().any(|stage| {
        (stage.id == "identify" || stage.id.starts_with("identify:"))
            && stage_status(Some(stage)) != "off"
    })
}

/// `2 failed` for the frames that came to nothing inside a stage; `""` for none
/// (and for engines that do not count them).
pub fn failed_words(errors: Option<i64>) -> String {
    let count = errors.unwrap_or(0).max(0);
    if count > 0 {
        t(
            "{count} failed",
            Some(&[("count", fmt_number(count as f64))]),
            None,
        )
    } else {
        String::new()
    }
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

fn scan_node(
    id: &str,
    stage: Option<&PipelineStage>,
    finished: bool,
    subject: &SubjectWords,
    failures: &HashMap<String, String>,
) -> IngestNode {
    let status = stage_status(stage);
    let off = status == "off";
    // A stage the engine marked failed draws a FAILED node with the plain
    // reason, whatever its id — stage-agnostic so all identify sub-stages work
    // unchanged.
    let reason = failures.get(id).cloned().unwrap_or_default();
    let is_failed = !reason.is_empty() && !off;
    let state = if is_failed {
        "failed"
    } else if off {
        "pending"
    } else if finished {
        "done"
    } else if status == "done" {
        "done"
    } else if status == "active" {
        "active"
    } else {
        "pending"
    };
    let workers = stage.map(|stage| stage.workers_total).unwrap_or(0);
    let busy = stage.map(|stage| stage.workers_busy).unwrap_or(0);
    let model = stage.map(|stage| stage.model.clone()).unwrap_or_default();
    let purpose = stage_purpose(id, subject)
        .or_else(|| stage.map(|stage| stage.label.clone()))
        .unwrap_or_else(|| id.to_string());
    let sub = if is_failed {
        reason.clone()
    } else if off {
        t("not used", None, None)
    } else {
        purpose
    };
    let count = match stage {
        Some(stage) if !off && stage.total > 0 => {
            format!("{} / {}", n(stage.done as f64), n(stage.total as f64))
        }
        _ => String::new(),
    };
    let progress = if !off && is_phase(id) {
        match state {
            "done" => t("done", None, None),
            "active" => t("working", None, None),
            _ => t("queued", None, None),
        }
    } else {
        String::new()
    };
    let crew = if workers > 0 {
        if state == "done" {
            t(
                "{count} {workers}",
                Some(&[
                    ("count", format!("{workers}")),
                    (
                        "workers",
                        tn("worker", "workers", workers as f64, None, None),
                    ),
                ]),
                None,
            )
        } else {
            t(
                "{busy}/{total} busy",
                Some(&[("busy", format!("{busy}")), ("total", format!("{workers}"))]),
                None,
            )
        }
    } else {
        String::new()
    };
    let failed = if off {
        String::new()
    } else {
        failed_words(stage.and_then(|stage| stage.errors))
    };
    let meta = if off {
        String::new()
    } else {
        [
            count.clone(),
            progress.clone(),
            failed.clone(),
            crew.clone(),
            model.clone(),
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
    };
    let label_source = match stage {
        Some(stage) if !stage.label.is_empty() => sentence(&stage.label),
        _ => {
            let known = node_label(id);
            if !known.is_empty() {
                known.to_string()
            } else {
                sentence(id)
            }
        }
    };
    let title = [
        sub.clone(),
        count,
        progress,
        failed,
        crew,
        model,
        stage.map(|stage| stage.device.clone()).unwrap_or_default(),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    IngestNode {
        id: id.to_string(),
        number: String::new(),
        label: t(&label_source, None, None),
        sub,
        meta,
        title,
        state,
        off,
        failed: is_failed,
        reason,
        filter: if off || is_phase(id) {
            None
        } else {
            Some(id.to_string())
        },
    }
}

fn vision_node(
    identify: Option<&IdentifyLive>,
    identify_stage: Option<&PipelineStage>,
    model: &str,
    finished: bool,
    subject: &SubjectWords,
) -> IngestNode {
    let mut state = "pending";
    if let Some(identify) = identify {
        state = if identify.state == "running" {
            "active"
        } else if identify.state == "done" {
            "done"
        } else {
            "pending"
        };
    } else if let Some(identify_stage) = identify_stage {
        state = if stage_status(Some(identify_stage)) == "done" {
            "done"
        } else if stage_status(Some(identify_stage)) == "active" {
            "active"
        } else {
            "pending"
        };
    }
    if finished
        && identify
            .map(|identify| identify.state == "done")
            .unwrap_or(true)
    {
        state = "done";
    }
    // Vision off is a reason, never a model name: the engine sends `model: null`
    // and says why.
    let reason = vision_off_reason(identify);
    let shown_model = if reason.is_some() {
        String::new()
    } else {
        identify
            .and_then(|identify| identify.model.clone())
            .filter(|model| !model.is_empty())
            .or_else(|| (!model.is_empty()).then(|| model.to_string()))
            .or_else(|| {
                identify_stage
                    .map(|stage| stage.model.clone())
                    .filter(|model| !model.is_empty())
            })
            .unwrap_or_default()
    };
    let total = identify
        .map(|identify| identify.total)
        .or_else(|| identify_stage.map(|stage| stage.total))
        .unwrap_or(0);
    let done = identify
        .map(|identify| identify.done)
        .or_else(|| identify_stage.map(|stage| stage.done))
        .unwrap_or(0);
    let workers = identify
        .and_then(|identify| identify.workers)
        .or_else(|| identify_stage.map(|stage| stage.workers_total))
        .unwrap_or(0);
    let service = vision_model_words(&shown_model);
    let sub = if let Some(reason) = reason {
        vision_node_sub(reason)
    } else if !service.is_empty() {
        t(
            "Reading {subjects}: {service}",
            Some(&[("subjects", subject.many.to_string()), ("service", service)]),
            None,
        )
    } else {
        t(
            "Reading {subjects}",
            Some(&[("subjects", subject.many.to_string())]),
            None,
        )
    };
    let count = if reason.is_none() && total > 0 {
        t(
            "{done} / {total} {subjects}",
            Some(&[
                ("done", n(done as f64)),
                ("total", n(total as f64)),
                ("subjects", subject.many.to_string()),
            ]),
            None,
        )
    } else {
        String::new()
    };
    let meta = [
        count,
        if reason.is_none() && state == "pending" && total == 0 {
            t("waiting", None, None)
        } else {
            String::new()
        },
        if workers > 0 {
            t(
                "{count} {workers}",
                Some(&[
                    ("count", format!("{workers}")),
                    (
                        "workers",
                        tn("worker", "workers", workers as f64, None, None),
                    ),
                ]),
                None,
            )
        } else {
            String::new()
        },
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    let title = [sub.clone(), shown_model, meta.clone()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    IngestNode {
        id: "vision".to_string(),
        number: String::new(),
        label: t("Vision", None, None),
        sub,
        meta,
        title,
        state,
        off: reason.is_some(),
        failed: false,
        reason: String::new(),
        filter: Some("vision".to_string()),
    }
}

/// The merged flowchart of one ingest run: every scan stage the engine reports
/// (READ to PICK, in flow order), then VISION when the run identifies, then
/// DONE. A scan `identify` stage is VISION's fallback while no identify-progress
/// has arrived, so it never draws a node of its own. A stage the engine has not
/// reported yet is drawn pending, so the row is whole from the first frame.
/// decider (the decision model's live snapshot) adds the DECIDER node before
/// DONE, dimmed while it is off or unavailable. `subject` is the album's own
/// words; `reads` is false for a shoot whose identify run only judges moments,
/// which draws no VISION node because there is nothing to read.
pub struct IngestNodesInput<'a> {
    pub stages: Option<&'a [PipelineStage]>,
    pub identify: Option<&'a IdentifyLive>,
    pub model: &'a str,
    pub finished: bool,
    pub decider: Option<&'a crate::types::DeciderLive>,
    pub serving: Option<&'a str>,
    pub subject: &'a SubjectWords,
    pub reads: bool,
    pub failed: Option<&'a HashMap<String, String>>,
    pub identify_order: Option<&'a [String]>,
}

pub fn ingest_nodes(input: IngestNodesInput<'_>) -> Vec<IngestNode> {
    let ordered = order_stages(input.stages);
    let find = |id: &str| ordered.iter().find(|stage| stage.id == id);
    let mut ids: Vec<String> = SCAN_NODE_IDS.iter().map(|id| id.to_string()).collect();
    for stage in &ordered {
        if stage.id != "identify" && !SCAN_NODE_IDS.contains(&stage.id.as_str()) {
            ids.push(stage.id.clone());
        }
    }
    let rank = |id: &str| {
        STAGE_ORDER
            .iter()
            .position(|known| *known == id)
            .unwrap_or(STAGE_ORDER.len())
    };
    ids.sort_by_key(|id| rank(id));
    let failures = input.failed.cloned().unwrap_or_default();
    let mut nodes: Vec<IngestNode> = ids
        .iter()
        .map(|id| scan_node(id, find(id), input.finished, input.subject, &failures))
        .collect();
    let stage_order = normalize_identify_order(input.identify_order);
    for stage in &stage_order {
        if stage == "decision" {
            if let Some(decider) = input.decider {
                let node = decider_node(
                    Some(decider),
                    input.serving,
                    input.identify.and_then(|identify| identify.phase.as_ref()),
                );
                nodes.push(from_decider(node, Some("decider")));
            }
        }
        if stage == "vision" && input.reads && vision_expected(input.stages, input.identify) {
            nodes.push(vision_node(
                input.identify,
                find("identify"),
                input.model,
                input.finished,
                input.subject,
            ));
        }
    }
    nodes.push(IngestNode {
        id: "done".to_string(),
        number: String::new(),
        label: t("Done", None, None),
        sub: if input.finished {
            t("ready to review", None, None)
        } else {
            t("review opens", None, None)
        },
        meta: String::new(),
        title: String::new(),
        state: if input.finished { "done" } else { "pending" },
        off: false,
        failed: false,
        reason: String::new(),
        filter: None,
    });
    nodes
        .into_iter()
        .enumerate()
        .map(|(i, node)| IngestNode {
            number: two(i),
            ..node
        })
        .collect()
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

fn phase_word_of(phase: &str) -> &'static str {
    match phase {
        "starting" => "Starting",
        "scan" => "Scanning",
        "group" => "Grouping",
        "pick" => "Picking",
        "vision" => "Identifying",
        "peaks" => "Comparing bursts",
        "done" => "Complete",
        "stopped" => "Stopped",
        "error" => "Failed",
        _ => "Idle",
    }
}

/// The word next to the status dot: "Scanning", "Paused" while a running phase
/// is frozen.
pub fn phase_word(phase: &str, paused: bool) -> String {
    if paused && phase_running(phase) && phase != "starting" {
        return t("Paused", None, None);
    }
    t(phase_word_of(phase), None, None)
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

const SCAN_WEIGHT: f64 = 0.7;

/// 0..1 for the one bar. Without a vision phase it is the scan's own fraction.
/// With one, the scan counts for 70% and the identify run for the other 30%, so
/// the bar does not sit at 100% while the model is still reading cars.
pub fn ingest_fraction(scan_fraction: f64, identify: Option<&IdentifyLive>, vision: bool) -> f64 {
    let scan = if scan_fraction.is_finite() {
        scan_fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if !vision {
        return scan;
    }
    let id = match identify {
        Some(identify) if identify.state == "done" => 1.0,
        Some(identify) if identify.total > 0 => {
            (identify.done as f64 / identify.total as f64).clamp(0.0, 1.0)
        }
        _ => 0.0,
    };
    SCAN_WEIGHT * scan + (1.0 - SCAN_WEIGHT) * id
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
            finish: 0.0,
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

/// `about 6 min left`, `estimating…`, `almost done`: the readout under Time
/// left.
pub fn left_label(label: &str) -> String {
    if label.starts_with("about ") {
        t("{time} left", Some(&[("time", label.to_string())]), None)
    } else {
        label.to_string()
    }
}

/// `1.2 fr/s`: the scan's rate as frames, not generic items.
pub fn frame_rate(text: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        text.replace("/s", " fr/s")
    }
}

/// The lane's identity in the grid: a stable lane id when the engine sends one,
/// else its stage and index.
pub fn lane_key(worker: &PipelineWorker) -> String {
    match worker.lane {
        Some(lane) => format!("lane:{lane}"),
        None => format!("{}:{}", worker.stage, worker.worker_index),
    }
}

/// The number on the card: 1-based.
pub fn lane_number(worker: &PipelineWorker) -> i64 {
    worker.lane.unwrap_or(worker.worker_index) + 1
}

/// What the lane is doing as the card shows it. A lane the engine calls
/// `paused`, waiting for `paused`, or that holds a frame while the whole run is
/// paused, is `paused`; paused beats busy, so a frozen lane never looks busy.
pub fn lane_state(worker: Option<&PipelineWorker>, paused: bool) -> &'static str {
    let Some(worker) = worker else { return "idle" };
    if worker.state == "idle" {
        return "idle";
    }
    // A stalled worker is reported honestly, never busy. The engine decides
    // done-vs-stalled; past the window the UI only flags it, showing its last
    // step.
    if worker.state == "stalled" {
        return "stalled";
    }
    if worker.state == "paused" || worker.waiting_for.as_deref() == Some("paused") || paused {
        return "paused";
    }
    if worker.state == "waiting" {
        "waiting"
    } else {
        "busy"
    }
}

fn waiting_word(waiting_for: Option<&str>) -> Option<&'static str> {
    Some(match waiting_for? {
        "gpu" => "waiting for detector",
        "detector" => "waiting for detector",
        "faces" => "waiting for faces",
        "lock" => "waiting for a lock",
        "writer" => "waiting for the database",
        "disk" => "waiting for the disk",
        "ollama" => "waiting for the model",
        _ => return None,
    })
}

/// The words next to the lane's name: `detect`, `waiting for detector`,
/// `paused`, `idle`.
pub fn lane_text(worker: Option<&PipelineWorker>, paused: bool) -> String {
    let state = lane_state(worker, paused);
    let worker_step = worker.map(|worker| {
        worker
            .current
            .as_ref()
            .map(|current| current.step.clone())
            .or_else(|| worker.step.clone())
            .unwrap_or_default()
    });
    match state {
        "idle" => t("idle", None, None),
        "paused" => t("paused", None, None),
        "stalled" => {
            let step = worker_step.unwrap_or_default();
            if step.is_empty() {
                t("no recent report", None, None)
            } else {
                step
            }
        }
        "waiting" => {
            let word = worker
                .and_then(|worker| waiting_word(worker.waiting_for.as_deref()))
                .unwrap_or("waiting");
            t(word, None, None)
        }
        _ => {
            let step = worker_step.unwrap_or_default();
            if step.is_empty() {
                t("working", None, None)
            } else {
                step
            }
        }
    }
}

/// A step's name in full, for the one stage line under a lane's frame (never an
/// ellipsised fragment).
pub fn step_label(step: &str) -> &'static str {
    match step {
        "read" => "Read",
        "decode" => "Decode",
        "detect" => "Detect",
        "sharpness" => "Sharpness",
        "faces" => "Faces",
        "persist" => "Saving",
        _ => "",
    }
}

/// One segment of a lane's step bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepSegment {
    pub id: String,
    pub name: String,
    pub state: &'static str,
}

/// Where a lane is in its scan steps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepProgress {
    pub at: i64,
    pub total: i64,
    pub label: String,
    pub steps: Vec<StepSegment>,
}

/// Where a lane is in its scan steps: `{ at, total, label, steps }` with `label`
/// like "Sharpness · 4 of 6" and `steps` the segments (each with its full name
/// and done / cur / todo state) for a segmented bar; `None` when the step is not
/// known.
pub fn step_progress(step: Option<&str>, stage: &str) -> Option<StepProgress> {
    let mut at = step_index(step);
    if at < 0 {
        at = SCAN_STEPS
            .iter()
            .position(|known| stage_of_step(known, "") == stage)
            .map(|i| i as i64)
            .unwrap_or(-1);
    }
    if at < 0 {
        return None;
    }
    let total = SCAN_STEPS.len() as i64;
    let current = SCAN_STEPS[at as usize];
    Some(StepProgress {
        at,
        total,
        label: t(
            "{step} · {at} of {total}",
            Some(&[
                ("step", t(step_label(current), None, None)),
                ("at", format!("{}", at + 1)),
                ("total", format!("{total}")),
            ]),
            None,
        ),
        steps: SCAN_STEPS
            .iter()
            .enumerate()
            .map(|(i, id)| StepSegment {
                id: id.to_string(),
                name: t(step_label(id), None, None),
                state: if (i as i64) < at {
                    "done"
                } else if i as i64 == at {
                    "cur"
                } else {
                    "todo"
                },
            })
            .collect(),
    })
}

/// One entry of a frame's box key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxLegendItem {
    pub kind: &'static str,
    pub label: String,
}

/// The key to a frame's boxes, since the picture carries no text: which kinds
/// are drawn. `main` is the solid amber box (the car judged), `af` the dashed
/// amber area the camera focused, `other` a thin grey box. Empty when nothing is
/// drawn.
pub fn box_legend(boxes: &[LaneBox], af: Option<[f64; 4]>) -> Vec<BoxLegendItem> {
    let roles: Vec<Option<&'static str>> = boxes
        .iter()
        .enumerate()
        .map(|(i, b)| box_role(b, i, boxes, af))
        .collect();
    let mut out = Vec::new();
    if roles.iter().any(|role| *role == Some("main")) {
        out.push(BoxLegendItem {
            kind: "main",
            label: t("main", None, None),
        });
    }
    if af.is_some() {
        out.push(BoxLegendItem {
            kind: "af",
            label: t("AF", None, None),
        });
    }
    if roles.iter().any(|role| *role == Some("background"))
        || roles.iter().any(|role| role.is_none())
    {
        out.push(BoxLegendItem {
            kind: "other",
            label: t("other", None, None),
        });
    }
    out
}

/// The scan lanes the grid draws.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LaneSelection {
    pub lanes: Vec<PipelineWorker>,
    pub hidden: usize,
}

fn lane_priority(state: &str) -> i32 {
    match state {
        "busy" | "paused" | "stalled" => 0,
        "waiting" => 1,
        _ => 2,
    }
}

/// The scan lanes the grid draws. Group and pick are barriers, not lanes.
/// `filter` is a flowchart node id (a scan stage keeps that stage's lanes). Past
/// `cap` lanes the busiest are kept (busy and paused, then waiting, then idle)
/// and the rest are counted in `hidden`; whatever is kept stays in stable lane
/// order so cards do not shuffle.
pub fn select_lanes(
    workers: Option<&[PipelineWorker]>,
    filter: Option<&str>,
    cap: usize,
    all: bool,
    paused: bool,
    identify: bool,
) -> LaneSelection {
    let rank = |id: &str| {
        STAGE_ORDER
            .iter()
            .position(|known| *known == id)
            .unwrap_or(STAGE_ORDER.len())
    };
    let mut list: Vec<PipelineWorker> = workers
        .unwrap_or(&[])
        .iter()
        .filter(|worker| !is_phase(&worker.stage) && (identify || worker.stage != "identify"))
        .cloned()
        .collect();
    if let Some(filter) = filter {
        list.retain(|worker| worker.stage == filter);
    }
    let mut stable: Vec<(PipelineWorker, usize)> = list
        .into_iter()
        .enumerate()
        .map(|(i, worker)| (worker, i))
        .collect();
    stable.sort_by(|(a, ia), (b, ib)| match (a.lane, b.lane) {
        (Some(lane_a), Some(lane_b)) if lane_a != lane_b => lane_a.cmp(&lane_b),
        (Some(_), Some(_)) => ia.cmp(ib),
        _ => rank(&a.stage)
            .cmp(&rank(&b.stage))
            .then(a.worker_index.cmp(&b.worker_index))
            .then(ia.cmp(ib)),
    });
    let stable: Vec<PipelineWorker> = stable.into_iter().map(|(worker, _)| worker).collect();
    let total = stable.len();
    if all || total <= cap {
        return LaneSelection {
            lanes: stable,
            hidden: 0,
        };
    }
    let mut by_priority: Vec<(usize, &PipelineWorker)> = stable.iter().enumerate().collect();
    by_priority.sort_by(|(ia, a), (ib, b)| {
        lane_priority(lane_state(Some(a), paused))
            .cmp(&lane_priority(lane_state(Some(b), paused)))
            .then(ia.cmp(ib))
    });
    let keep: Vec<usize> = by_priority.into_iter().take(cap).map(|(i, _)| i).collect();
    LaneSelection {
        lanes: stable
            .into_iter()
            .enumerate()
            .filter(|(i, _)| keep.contains(i))
            .map(|(_, worker)| worker)
            .collect(),
        hidden: total - cap,
    }
}

/// The frame a scan lane draws.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LaneFrameView {
    pub file: String,
    pub step: Option<String>,
    pub thumb_url: String,
    pub boxes: Vec<LaneBox>,
    pub af: Option<[f64; 4]>,
    pub af_kind: Option<String>,
    pub stars: Option<i64>,
    pub verdict: Option<String>,
    pub panning: bool,
}

/// The frame a scan lane draws: its own `current`, else its file's entry in the
/// finished list, else just the file name and step.
pub fn lane_frame(worker: &PipelineWorker, recent: Option<&[ScanRecentFrame]>) -> LaneFrameView {
    let file = worker
        .current
        .as_ref()
        .map(|current| current.file.clone())
        .or_else(|| worker.file.clone())
        .unwrap_or_default();
    let done = if file.is_empty() {
        None
    } else {
        recent
            .unwrap_or(&[])
            .iter()
            .find(|frame| frame.file.as_deref() == Some(file.as_str()))
    };
    let cur = worker.current.clone();
    let panning = cur
        .as_ref()
        .and_then(|cur| cur.panning)
        .or_else(|| done.and_then(|done| done.panning))
        .unwrap_or(false);
    let af = cur
        .as_ref()
        .and_then(|cur| cur.af)
        .or_else(|| done.and_then(|done| done.af));
    let af_kind = match (&cur, done) {
        (Some(cur), _) if cur.af.is_some() => {
            Some(cur.af_kind.clone().unwrap_or_else(|| "point".to_string()))
        }
        (_, Some(done)) if done.af.is_some() => {
            Some(done.af_kind.clone().unwrap_or_else(|| "point".to_string()))
        }
        _ => None,
    };
    LaneFrameView {
        file,
        step: cur
            .as_ref()
            .map(|cur| cur.step.clone())
            .or_else(|| worker.step.clone()),
        thumb_url: cur
            .as_ref()
            .map(|cur| cur.thumb_url.clone().unwrap_or_default())
            .or_else(|| done.map(|done| done.thumb_url.clone()))
            .unwrap_or_default(),
        boxes: cur
            .as_ref()
            .map(|cur| cur.boxes.clone())
            .or_else(|| done.map(|done| done.boxes.clone()))
            .unwrap_or_default(),
        af,
        af_kind,
        stars: cur
            .as_ref()
            .and_then(|cur| cur.stars)
            .or_else(|| done.and_then(|done| done.stars)),
        verdict: cur
            .as_ref()
            .and_then(|cur| cur.verdict.clone())
            .or_else(|| done.map(|done| done.verdict.clone())),
        panning,
    }
}

/// A fraction box as CSS percentages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxStyle {
    pub left: String,
    pub top: String,
    pub width: String,
    pub height: String,
}

/// A fraction box `[x1, y1, x2, y2]` as CSS percentages, clamped into the frame;
/// `None` for anything that is not a box.
pub fn box_style(box_: Option<&[f64]>) -> Option<BoxStyle> {
    let box_ = box_?;
    if box_.len() < 4 || box_.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let c = |v: f64| v.clamp(0.0, 1.0);
    let x1 = c(box_[0].min(box_[2]));
    let x2 = c(box_[0].max(box_[2]));
    let y1 = c(box_[1].min(box_[3]));
    let y2 = c(box_[1].max(box_[3]));
    if x2 - x1 <= 0.0 || y2 - y1 <= 0.0 {
        return None;
    }
    let p = |v: f64| {
        let percent = (v * 10000.0).round() / 100.0;
        if percent.fract() == 0.0 {
            format!("{}%", percent as i64)
        } else {
            format!("{percent}%")
        }
    };
    Some(BoxStyle {
        left: p(x1),
        top: p(y1),
        width: p(x2 - x1),
        height: p(y2 - y1),
    })
}

/// `★★★★☆` for 0..5 (rounded); `""` when there is no rating yet.
pub fn stars_text(stars: Option<f64>) -> String {
    let Some(stars) = stars.filter(|stars| stars.is_finite()) else {
        return String::new();
    };
    let s = (stars.round() as i64).clamp(0, 5) as usize;
    format!("{}{}", "★".repeat(s), "☆".repeat(5 - s))
}

/// `Sharp · pan`; `""` while the frame has no verdict.
pub fn verdict_text(verdict: Option<&str>, panning: bool) -> String {
    let word = match verdict {
        Some("sharp") => t("Sharp", None, None),
        Some("soft") => t("Soft", None, None),
        Some("blurred") => t("Blurred", None, None),
        _ => String::new(),
    };
    if !word.is_empty() {
        if panning {
            t("{verdict} · pan", Some(&[("verdict", word)]), None)
        } else {
            word
        }
    } else if panning {
        t("pan", None, None)
    } else {
        String::new()
    }
}

/// Pixels a 9.5 px mono tag needs for `text`: its glyphs plus the padding.
pub fn tag_width(text: &str) -> f64 {
    text.chars().count() as f64 * 5.8 + 12.0
}

/// Whether a label fits inside its box. `box_` is a fraction box `[x1, y1, x2,
/// y2]` and `frame_width` the drawn frame's width in pixels. A box too narrow
/// for its label keeps its outline and drops the text, so a small box never
/// shows a clipped "p…".
pub fn tag_fits(box_: Option<&[f64]>, frame_width: f64, text: &str) -> bool {
    let Some(box_) = box_ else { return false };
    if box_.len() < 4 {
        return false;
    }
    let w = (box_[2] - box_[0]).abs() * frame_width;
    w.is_finite() && w >= tag_width(text)
}

/// Height in pixels of a 9.5 px mono tag (line-height 1.5).
pub const TAG_HEIGHT: f64 = 15.0;

/// The autofocus tag's words: a grid's union is not a point, so it says so.
pub fn af_label(kind: Option<&str>) -> String {
    if kind == Some("grid") {
        t("AF grid", None, None)
    } else {
        "AF".to_string()
    }
}

fn rects_meet(a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)) -> bool {
    let (ax, ay, aw, ah) = a;
    let (bx, by, bw, bh) = b;
    ax < bx + bw && bx < ax + aw && ay < by + bh && by < ay + ah
}

/// Where the autofocus tag goes so it does not sit on a detection label.
/// Detection labels hang at their box's top-left, and the AF box usually sits on
/// the subject, so its tag is tried inside the box at bottom-left, bottom-right,
/// top-right, top-left, then just below and just above the box; the first spot
/// that fits the frame and meets no drawn detection label wins. `None` when the
/// box is too narrow for the tag or every spot collides (the dashed box alone
/// still says where the camera focused).
pub fn af_tag_spot(
    af: Option<&[f64]>,
    boxes: &[LaneBox],
    frame_width: f64,
    frame_height: f64,
    text: &str,
) -> Option<&'static str> {
    let af = af?;
    if af.len() < 4 || af.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let (w, h) = (frame_width, frame_height);
    if !(w > 0.0) || !(h > 0.0) {
        return None;
    }
    let x1 = af[0].min(af[2]) * w;
    let x2 = af[0].max(af[2]) * w;
    let y1 = af[1].min(af[3]) * h;
    let y2 = af[1].max(af[3]) * h;
    let tw = tag_width(text);
    let th = TAG_HEIGHT;
    if x2 - x1 < tw {
        return None;
    }
    let mut taken: Vec<(f64, f64, f64, f64)> = Vec::new();
    for b in boxes {
        let label = box_label(b);
        if label.is_empty() || !tag_fits(Some(&b.box_), w, &label) {
            continue;
        }
        taken.push((
            b.box_[0].min(b.box_[2]) * w,
            b.box_[1].min(b.box_[3]) * h,
            tag_width(&label),
            th,
        ));
    }
    let spots: [(&'static str, f64, f64, bool); 6] = [
        ("bl", x1, y2 - th, true),
        ("br", x2 - tw, y2 - th, true),
        ("tr", x2 - tw, y1, true),
        ("tl", x1, y1, true),
        ("below", x1, y2, false),
        ("above", x1, y1 - th, false),
    ];
    for (spot, x, y, inside) in spots {
        if inside && y2 - y1 < th {
            continue;
        }
        if x < 0.0 || y < 0.0 || x + tw > w + 0.5 || y + th > h + 0.5 {
            continue;
        }
        if !taken.iter().any(|rect| rects_meet(*rect, (x, y, tw, th))) {
            return Some(spot);
        }
    }
    None
}

/// `car 92%` for a box label.
pub fn box_label(box_: &LaneBox) -> String {
    let pct = if box_.conf.is_finite() {
        format!(" {}%", (box_.conf.clamp(0.0, 1.0) * 100.0).round() as i64)
    } else {
        String::new()
    };
    format!("{}{}", box_.cls, pct).trim().to_string()
}

fn is_vehicle_box(cls: &str) -> bool {
    matches!(
        cls.to_lowercase().as_str(),
        "car" | "truck" | "bus" | "motorcycle" | "motorbike" | "bike" | "van" | "vehicle"
    )
}

fn area_of(box_: &[f64; 4]) -> f64 {
    (box_[2] - box_[0]).abs() * (box_[3] - box_[1]).abs()
}

/// The one car the frame is judged on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MainVehicle {
    pub index: i64,
    pub by_af: bool,
}

/// The one car the frame is judged on: the vehicle the camera's focus area
/// landed on, else the biggest vehicle. `by_af` tells the tag which rule chose
/// it. Returns `{ index: -1, by_af: false }` when there is no vehicle.
pub fn main_vehicle(boxes: &[LaneBox], af: Option<[f64; 4]>) -> MainVehicle {
    let vehicles: Vec<usize> = boxes
        .iter()
        .enumerate()
        .filter(|(_, b)| is_vehicle_box(&b.cls))
        .map(|(i, _)| i)
        .collect();
    if vehicles.is_empty() {
        return MainVehicle {
            index: -1,
            by_af: false,
        };
    }
    if let Some(af) = af.filter(|af| af.iter().all(|v| v.is_finite())) {
        let cx = (af[0] + af[2]) / 2.0;
        let cy = (af[1] + af[3]) / 2.0;
        if let Some(hit) = vehicles.iter().find(|i| {
            let b = &boxes[**i].box_;
            cx >= b[0].min(b[2])
                && cx <= b[0].max(b[2])
                && cy >= b[1].min(b[3])
                && cy <= b[1].max(b[3])
        }) {
            return MainVehicle {
                index: *hit as i64,
                by_af: true,
            };
        }
    }
    let biggest = vehicles
        .iter()
        .copied()
        .reduce(|best, i| {
            if area_of(&boxes[i].box_) > area_of(&boxes[best].box_) {
                i
            } else {
                best
            }
        })
        .unwrap_or(vehicles[0]);
    MainVehicle {
        index: biggest as i64,
        by_af: false,
    }
}

/// `main`, `background`, or `None` for a box that is not a vehicle: people are
/// never the judged car.
pub fn box_role(
    box_: &LaneBox,
    index: usize,
    boxes: &[LaneBox],
    af: Option<[f64; 4]>,
) -> Option<&'static str> {
    if !is_vehicle_box(&box_.cls) {
        return None;
    }
    let main = main_vehicle(boxes, af);
    if main.index < 0 {
        return None;
    }
    if index as i64 == main.index {
        Some("main")
    } else {
        Some("background")
    }
}

/// The box's tag with its role: `MAIN · AF`, `MAIN · biggest`, `background`, or
/// the class and confidence.
pub fn role_label(box_: &LaneBox, role: Option<&str>, by_af: bool) -> String {
    match role {
        Some("main") => t(
            if by_af {
                "MAIN · AF"
            } else {
                "MAIN · biggest"
            },
            None,
            None,
        ),
        Some("background") => t("background", None, None),
        _ => box_label(box_),
    }
}

/// The header's "Time left" options.
pub struct EtaLinesInput<'a> {
    /// The caller's clock (the JS reads `Date.now()` inside `identifyEta`).
    pub now: f64,
    pub vision: bool,
    pub scan_done: bool,
    pub scan_eta: Option<f64>,
    pub scan_stable: bool,
    pub identify: Option<&'a IdentifyLive>,
    pub subject: &'a SubjectWords,
}

fn plain_label(label: &str) -> String {
    match label.strip_suffix(" 00 s left") {
        Some(head) => format!("{head} left"),
        None => label.to_string(),
    }
}

/// The header's "Time left", line by line. With a vision phase the single bar
/// spans both jobs, so the words do too: the scan's own time, then the identify
/// pass and the subjects it still has to read.
pub fn eta_lines(input: EtaLinesInput<'_>) -> Vec<String> {
    let scan_line = if input.scan_done {
        t("Scan done", None, None)
    } else {
        plain_label(&left_label(&eta_label(input.scan_eta, input.scan_stable)))
    };
    if !input.vision {
        return vec![scan_line];
    }
    let total = input
        .identify
        .map(|identify| identify.total.max(0) as f64)
        .unwrap_or(0.0);
    let done = input
        .identify
        .map(|identify| identify.done.max(0) as f64)
        .unwrap_or(0.0);
    let many = if total > 0.0 {
        format!(
            " ({} {})",
            n(total),
            if total == 1.0 {
                input.subject.one
            } else {
                input.subject.many
            }
        )
    } else {
        String::new()
    };
    let when = if input.scan_done {
        t("Identify", None, None)
    } else {
        t("Then identify", None, None)
    };
    let id = if input
        .identify
        .map(|identify| identify.state == "done")
        .unwrap_or(false)
    {
        t("Identify done", None, None)
    } else {
        t(
            "{when} {time}{subjects}",
            Some(&[
                ("when", when),
                (
                    "time",
                    left_label(&eta_label(
                        identify_eta(input.identify, input.now),
                        done >= 3.0,
                    )),
                ),
                ("subjects", many),
            ]),
            None,
        )
    };
    vec![scan_line, id]
}

/// The identify snapshot this run shows. In an ingest run it counts when it is
/// running, or when the run planned a vision phase (the scan lists an identify
/// stage) or the engine lists an identify operation; otherwise it is a stale
/// snapshot of an earlier run.
pub fn ingest_identify(
    identify: Option<&IdentifyLive>,
    planned: bool,
    identifying: bool,
) -> Option<IdentifyLive> {
    let identify = identify?;
    if identify.state == "running" || planned || identifying {
        Some(identify.clone())
    } else {
        None
    }
}

/// One strip item: an identified car or a culled frame.
#[derive(Debug, Clone, PartialEq)]
pub struct StripItem {
    pub kind: &'static str,
    pub key: String,
    pub id: i64,
    pub car: Option<IdentifyItem>,
    pub frame: Option<ScanRecentFrame>,
}

/// One strip of everything that just finished, newest first: identified cars
/// lead (the vision phase comes last, so they are the newest), then culled
/// frames.
pub fn strip_items(
    cars: &[IdentifyItem],
    frames: &[ScanRecentFrame],
    limit: usize,
) -> Vec<StripItem> {
    let mut items: Vec<StripItem> = cars
        .iter()
        .map(|car| StripItem {
            kind: "car",
            key: format!("car:{}", car.detection_id),
            id: car.detection_id,
            car: Some(car.clone()),
            frame: None,
        })
        .collect();
    items.extend(frames.iter().map(|frame| StripItem {
        kind: "frame",
        key: format!("frame:{}", frame.image_id),
        id: frame.image_id,
        car: None,
        frame: Some(frame.clone()),
    }));
    items.truncate(limit);
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subjects::VEHICLES;
    use crate::types::{DeciderLive, IdentifyItem, IdentifyPhase, LaneBox, ScanRecentFrame};

    fn stage(id: &str, done: i64, total: i64, busy: i64, workers: i64) -> PipelineStage {
        let mut label = id.to_string();
        label.replace_range(0..1, &label[0..1].to_uppercase());
        PipelineStage {
            id: id.to_string(),
            label,
            model: format!("{id}-model"),
            device: "CPU".to_string(),
            workers_total: workers,
            workers_busy: busy,
            queue_len: 0,
            done,
            total,
            rate_per_s: 0.0,
            eta_s: None,
            ..Default::default()
        }
    }

    fn worker(stage: &str, worker_index: i64, state: &str) -> PipelineWorker {
        PipelineWorker {
            stage: stage.to_string(),
            worker_index,
            state: state.to_string(),
            waiting_for: None,
            file: None,
            step: None,
            ms_in_step: 0.0,
            ..Default::default()
        }
    }

    fn nodes_of(stages: &[PipelineStage]) -> Vec<IngestNode> {
        ingest_nodes(IngestNodesInput {
            stages: Some(stages),
            identify: None,
            model: "",
            finished: false,
            decider: None,
            serving: None,
            subject: &crate::subjects::SUBJECTS,
            reads: true,
            failed: None,
            identify_order: None,
        })
    }

    fn label_node(id: &str, off: bool) -> IngestNode {
        IngestNode {
            id: id.to_string(),
            off,
            ..Default::default()
        }
    }

    fn box_of(cls: &str, conf: f64, box_: [f64; 4]) -> LaneBox {
        LaneBox {
            cls: cls.to_string(),
            conf,
            box_,
        }
    }

    fn live(stage: &str) -> IdentifyLive {
        IdentifyLive {
            stage: stage.to_string(),
            state: "running".to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn the_header_counts_only_steps_that_run_a_greyed_off_step_is_never_8_of_6() {
        let nodes = vec![
            label_node("read", false),
            label_node("detect", false),
            label_node("sharpness", false),
            label_node("faces", false),
            label_node("identify:ocr", true),
            label_node("identify:decision", true),
            label_node("identify:vision", true),
            label_node("group", false),
            label_node("pick", false),
            label_node("done", false),
        ];
        assert_eq!(
            stage_place(Some(&nodes), "group"),
            StagePlace { at: 5, total: 6 }
        );
        assert_eq!(
            stage_place(Some(&nodes), "identify:ocr"),
            StagePlace { at: 0, total: 6 },
            "an off step is not a place"
        );
        assert_eq!(
            stage_place(Some(&nodes), "done"),
            StagePlace { at: 0, total: 6 },
            "DONE is a card, not a stage"
        );
        assert_eq!(
            stage_place(Some(&nodes), "read"),
            StagePlace { at: 1, total: 6 }
        );
    }

    #[test]
    fn steps_map_onto_the_flowchart_stage_they_belong_to() {
        assert_eq!(stage_of_step("decode", ""), "read");
        assert_eq!(stage_of_step("persist", ""), "faces");
        assert_eq!(stage_of_step("nonsense", "detect"), "detect");
        assert_eq!(step_index(Some("sharpness")), 3);
        assert_eq!(step_index(Some("x")), -1);
    }

    #[test]
    fn the_merged_flowchart_runs_read_to_pick_then_vision_then_done() {
        let stages = vec![
            stage("read", 847, 847, 0, 2),
            stage("detect", 412, 847, 2, 2),
            stage("sharpness", 380, 847, 1, 2),
            stage("faces", 0, 847, 0, 2),
            stage("group", 0, 847, 0, 1),
            stage("pick", 0, 847, 0, 1),
            stage("identify", 0, 60, 0, 3),
        ];
        let nodes = ingest_nodes(IngestNodesInput {
            stages: Some(&stages),
            identify: None,
            model: "",
            finished: false,
            decider: None,
            serving: None,
            subject: &VEHICLES,
            reads: true,
            failed: None,
            identify_order: None,
        });
        assert_eq!(
            nodes.iter().map(|n| n.label.clone()).collect::<Vec<_>>(),
            [
                "Read",
                "Detect",
                "Sharpness",
                "Faces",
                "Group",
                "Pick",
                "Vision",
                "Done"
            ]
        );
        assert_eq!(
            nodes.iter().map(|n| n.number.clone()).collect::<Vec<_>>(),
            ["01", "02", "03", "04", "05", "06", "07", "08"]
        );
        assert_eq!(
            nodes.iter().map(|n| n.state).collect::<Vec<_>>(),
            ["done", "active", "active", "pending", "pending", "pending", "pending", "pending"]
        );
        assert_eq!(
            nodes[1].sub, "Vehicles and people detector",
            "the box says the job, not the model file"
        );
        assert!(nodes[1].meta.contains("412 / 847"));
        assert!(nodes[1].meta.contains("2/2 busy"));
        assert!(nodes[1].meta.contains("detect-model"));
        assert_eq!(nodes[1].filter.as_deref(), Some("detect"));
        assert_eq!(nodes[4].filter, None, "group has no workers to filter to");
        assert_eq!(nodes[6].filter.as_deref(), Some("vision"));
    }

    #[test]
    fn the_vision_node_takes_its_count_from_the_identify_run_once_it_reports() {
        let stages = vec![stage("read", 10, 10, 0, 2), stage("identify", 0, 60, 0, 3)];
        let running = IdentifyLive {
            state: "running".into(),
            done: 12,
            total: 60,
            workers: Some(3),
            model: Some("qwen2.5vl:7b".into()),
            stage: "vision".into(),
            ..Default::default()
        };
        let vision = ingest_nodes(IngestNodesInput {
            stages: Some(&stages),
            identify: Some(&running),
            model: "",
            finished: false,
            decider: None,
            serving: None,
            subject: &VEHICLES,
            reads: true,
            failed: None,
            identify_order: None,
        })
        .into_iter()
        .find(|node| node.id == "vision")
        .expect("vision node");
        assert_eq!(vision.state, "active");
        assert_eq!(vision.sub, "Reading vehicles: Qwen2.5-VL");
        assert!(vision.meta.contains("3 workers"));
        assert!(vision.meta.contains("12 / 60 vehicles"));
        assert!(
            vision.title.contains("qwen2.5vl:7b"),
            "the raw file stays in the tooltip"
        );
        let idle = ingest_nodes(IngestNodesInput {
            stages: Some(&stages),
            identify: None,
            model: "",
            finished: false,
            decider: None,
            serving: None,
            subject: &VEHICLES,
            reads: true,
            failed: None,
            identify_order: None,
        })
        .into_iter()
        .find(|node| node.id == "vision")
        .expect("vision node");
        assert_eq!(idle.state, "pending");
        assert_eq!(idle.sub, "Reading vehicles: identify-model");
    }

    #[test]
    fn no_vision_node_when_the_run_does_not_identify_and_an_off_stage_is_dimmed() {
        let stages = vec![
            stage("read", 5, 10, 0, 2),
            stage("faces", 0, 0, 0, 0),
            stage("identify", 0, 0, 0, 0),
        ];
        let nodes = nodes_of(&stages);
        assert!(!nodes.iter().any(|node| node.id == "vision"));
        let faces = nodes.iter().find(|node| node.id == "faces").expect("faces");
        assert!(faces.off);
        assert_eq!(faces.sub, "not used");
        assert_eq!(faces.filter, None);
        assert!(!vision_expected(Some(&stages), None));
        assert!(vision_expected(
            Some(&stages),
            Some(&IdentifyLive {
                state: "running".into(),
                ..Default::default()
            })
        ));
    }

    #[test]
    fn before_the_first_snapshot_every_node_is_drawn_pending_a_finished_run_is_all_done() {
        let empty = nodes_of(&[]);
        assert_eq!(empty.len(), 7);
        assert!(empty.iter().all(|node| node.state == "pending"));
        let stages = vec![
            stage("read", 5, 5, 0, 2),
            stage("detect", 5, 5, 0, 2),
            stage("identify", 3, 3, 0, 2),
        ];
        let identify = IdentifyLive {
            state: "done".into(),
            done: 3,
            total: 3,
            ..Default::default()
        };
        let finished = ingest_nodes(IngestNodesInput {
            stages: Some(&stages),
            identify: Some(&identify),
            model: "",
            finished: true,
            decider: None,
            serving: None,
            subject: &crate::subjects::SUBJECTS,
            reads: true,
            failed: None,
            identify_order: None,
        });
        assert!(finished.iter().all(|node| node.state == "done"));
        assert_eq!(finished.last().unwrap().sub, "ready to review");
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
                Some(&scan("running", "faces")),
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
    fn phase_words_and_tones_paused_wins_while_work_is_in_flight() {
        assert_eq!(phase_word("scan", false), "Scanning");
        assert_eq!(phase_word("vision", false), "Identifying");
        assert_eq!(phase_word("peaks", false), "Comparing bursts");
        assert_eq!(phase_word("scan", true), "Paused");
        assert_eq!(phase_word("done", true), "Complete");
        assert_eq!(phase_tone("scan", false), "running");
        assert_eq!(phase_tone("peaks", false), "running");
        assert_eq!(phase_tone("scan", true), "stopped");
        assert_eq!(phase_tone("error", false), "error");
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
    fn the_one_bar_scan_alone_or_70_30_with_a_vision_phase() {
        assert_eq!(ingest_fraction(0.5, None, false), 0.5);
        assert_eq!(ingest_fraction(1.0, None, true), 0.7);
        assert_eq!(ingest_fraction(0.5, None, true), 0.35);
        assert_eq!(
            ingest_fraction(
                1.0,
                Some(&IdentifyLive {
                    state: "running".into(),
                    done: 30,
                    total: 60,
                    ..Default::default()
                }),
                true
            ),
            0.85
        );
        assert_eq!(
            ingest_fraction(
                1.0,
                Some(&IdentifyLive {
                    state: "done".into(),
                    done: 3,
                    total: 3,
                    ..Default::default()
                }),
                true
            ),
            1.0
        );
        assert_eq!(ingest_fraction(7.0, None, false), 1.0, "never past the end");
        assert_eq!(ingest_fraction(f64::NAN, None, false), 0.0);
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
        assert_eq!(left_label("about 6 min 05 s"), "about 6 min 05 s left");
        assert_eq!(left_label("estimating…"), "estimating…");
        assert_eq!(frame_rate("1.2/s"), "1.2 fr/s");
        assert_eq!(frame_rate(""), "");
    }

    #[test]
    fn lane_state_paused_and_waiting_never_look_busy_idle_stays_idle() {
        assert_eq!(
            lane_state(Some(&worker("detect", 0, "busy")), false),
            "busy"
        );
        assert_eq!(
            lane_state(Some(&worker("detect", 0, "busy")), true),
            "paused",
            "a global pause freezes a busy lane"
        );
        assert_eq!(lane_state(Some(&worker("detect", 0, "idle")), true), "idle");
        assert_eq!(
            lane_state(Some(&worker("detect", 0, "paused")), false),
            "paused"
        );
        assert_eq!(
            lane_state(
                Some(&PipelineWorker {
                    waiting_for: Some("paused".into()),
                    ..worker("detect", 0, "waiting")
                }),
                false
            ),
            "paused"
        );
        assert_eq!(
            lane_state(
                Some(&PipelineWorker {
                    waiting_for: Some("gpu".into()),
                    ..worker("detect", 0, "waiting")
                }),
                false
            ),
            "waiting"
        );
        assert_eq!(lane_state(None, false), "idle");
    }

    #[test]
    fn lane_words_say_why_a_lane_waits_and_what_a_busy_one_does() {
        let waiting = |waiting_for: Option<&str>| PipelineWorker {
            waiting_for: waiting_for.map(str::to_string),
            ..worker("detect", 0, "waiting")
        };
        assert_eq!(
            lane_text(Some(&waiting(Some("gpu"))), false),
            "waiting for detector"
        );
        assert_eq!(
            lane_text(Some(&waiting(Some("faces"))), false),
            "waiting for faces"
        );
        assert_eq!(lane_text(Some(&waiting(None)), false), "waiting");
        assert_eq!(
            lane_text(Some(&worker("detect", 0, "busy")), true),
            "paused"
        );
        assert_eq!(lane_text(Some(&worker("detect", 0, "idle")), false), "idle");
        assert_eq!(
            lane_text(
                Some(&PipelineWorker {
                    step: Some("YOLO".into()),
                    ..worker("detect", 0, "busy")
                }),
                false
            ),
            "YOLO"
        );
        assert_eq!(
            lane_text(
                Some(&PipelineWorker {
                    step: Some("YOLO".into()),
                    current: Some(crate::types::LaneFrame {
                        step: "detect".into(),
                        ..Default::default()
                    }),
                    ..worker("detect", 0, "busy")
                }),
                false
            ),
            "detect"
        );
    }

    #[test]
    fn the_stage_bar_names_the_current_step_once_in_full_never_a_fragment() {
        let p = step_progress(Some("sharpness"), "sharpness").expect("bar");
        assert_eq!(p.label, "Sharpness · 4 of 6");
        assert_eq!(p.total, 6);
        assert_eq!(
            p.steps.iter().map(|s| s.state).collect::<Vec<_>>(),
            ["done", "done", "done", "cur", "todo", "todo"]
        );
        assert_eq!(
            p.steps.iter().map(|s| s.name.clone()).collect::<Vec<_>>(),
            ["Read", "Decode", "Detect", "Sharpness", "Faces", "Saving"],
            "each segment carries its full name for the tooltip"
        );
        assert_eq!(
            step_progress(Some("decode"), "read").expect("bar").label,
            "Decode · 2 of 6"
        );
        assert_eq!(
            step_progress(None, "faces").expect("bar").label,
            "Faces · 5 of 6",
            "no step falls back to the stage"
        );
        assert_eq!(
            step_progress(None, "identify"),
            None,
            "an unknown place draws no bar"
        );
    }

    #[test]
    fn the_box_key_says_which_outline_is_which_since_the_picture_carries_no_text() {
        let boxes = vec![
            box_of("car", 0.9, [0.1, 0.1, 0.3, 0.3]),
            box_of("car", 0.8, [0.4, 0.3, 0.9, 0.8]),
            box_of("person", 0.5, [0.1, 0.5, 0.2, 0.6]),
        ];
        let legend = box_legend(&boxes, Some([0.5, 0.5, 0.55, 0.6]));
        assert_eq!(
            legend.iter().map(|i| i.kind).collect::<Vec<_>>(),
            ["main", "af", "other"]
        );
        assert_eq!(
            box_legend(&boxes[1..2], None)
                .iter()
                .map(|i| i.kind)
                .collect::<Vec<_>>(),
            ["main"]
        );
        assert!(box_legend(&[], None).is_empty());
        assert!(!legend
            .iter()
            .any(|i| i.label.to_lowercase().contains("live")));
    }

    #[test]
    fn a_lane_is_keyed_by_its_stable_id_when_the_engine_sends_one() {
        assert_eq!(lane_key(&worker("detect", 1, "busy")), "detect:1");
        assert_eq!(
            lane_key(&PipelineWorker {
                lane: Some(4),
                ..worker("detect", 1, "busy")
            }),
            "lane:4"
        );
        assert_eq!(
            lane_number(&PipelineWorker {
                lane: Some(4),
                ..worker("detect", 1, "busy")
            }),
            5
        );
        assert_eq!(lane_number(&worker("detect", 1, "busy")), 2);
    }

    #[test]
    fn the_lane_grid_drops_barriers_filters_by_stage_and_keeps_the_busiest_past_the_cap_in_stable_order(
    ) {
        let workers = vec![
            worker("read", 0, "idle"),
            worker("read", 1, "idle"),
            worker("detect", 0, "busy"),
            worker("detect", 1, "waiting"),
            worker("sharpness", 0, "paused"),
            worker("faces", 0, "busy"),
            worker("group", 0, "busy"),
            worker("pick", 0, "busy"),
            worker("identify", 0, "busy"),
        ];
        let all = select_lanes(Some(&workers), None, 100, false, false, false);
        assert_eq!(
            all.lanes.len(),
            6,
            "group, pick and the scan identify lane are not cards"
        );
        assert_eq!(
            all.lanes
                .iter()
                .map(|w| w.stage.clone())
                .collect::<Vec<_>>(),
            ["read", "read", "detect", "detect", "sharpness", "faces"]
        );
        assert_eq!(
            select_lanes(Some(&workers), Some("detect"), 8, false, false, false)
                .lanes
                .len(),
            2
        );
        assert_eq!(
            select_lanes(Some(&workers), None, 100, false, false, true)
                .lanes
                .len(),
            7
        );
        let capped = select_lanes(Some(&workers), None, 4, false, false, false);
        assert_eq!(capped.hidden, 2);
        assert_eq!(
            capped
                .lanes
                .iter()
                .map(|w| format!("{}{}", w.stage, w.worker_index))
                .collect::<Vec<_>>(),
            ["detect0", "detect1", "sharpness0", "faces0"],
            "the two idle lanes go"
        );
        assert_eq!(
            select_lanes(Some(&workers), None, 4, true, false, false).hidden,
            0
        );
        let ided = vec![
            PipelineWorker {
                lane: Some(2),
                ..worker("x", 0, "busy")
            },
            PipelineWorker {
                lane: Some(0),
                ..worker("y", 1, "busy")
            },
        ];
        assert_eq!(
            select_lanes(Some(&ided), None, 8, false, false, false)
                .lanes
                .iter()
                .map(|w| w.lane)
                .collect::<Vec<_>>(),
            [Some(0), Some(2)]
        );
        assert!(select_lanes(None, None, 8, false, false, false)
            .lanes
            .is_empty());
    }

    #[test]
    fn a_lane_draws_its_own_frame_else_its_file_in_the_finished_list_else_nothing_but_the_name() {
        let recent = vec![ScanRecentFrame {
            image_id: 1,
            file: Some("IMG_1.CR3".into()),
            thumb_url: "t1".into(),
            verdict: "soft".into(),
            stars: Some(2),
            boxes: vec![box_of("car", 0.9, [0.0, 0.0, 1.0, 1.0])],
            af: Some([0.1, 0.1, 0.2, 0.2]),
            ..Default::default()
        }];
        let own = lane_frame(
            &PipelineWorker {
                file: Some("IMG_9.CR3".into()),
                current: Some(crate::types::LaneFrame {
                    image_id: 9,
                    file: "IMG_9.CR3".into(),
                    step: "detect".into(),
                    thumb_url: Some("t9".into()),
                    stars: Some(4),
                    verdict: Some("sharp".into()),
                    panning: Some(true),
                    ..Default::default()
                }),
                ..worker("detect", 0, "busy")
            },
            Some(&recent),
        );
        assert_eq!(
            (
                own.thumb_url.as_str(),
                own.stars,
                own.verdict.as_deref(),
                own.panning,
                own.step.as_deref()
            ),
            ("t9", Some(4), Some("sharp"), true, Some("detect"))
        );
        let mapped = lane_frame(
            &PipelineWorker {
                file: Some("IMG_1.CR3".into()),
                ..worker("detect", 0, "busy")
            },
            Some(&recent),
        );
        assert_eq!(
            (
                mapped.thumb_url.as_str(),
                mapped.stars,
                mapped.boxes.len(),
                mapped.verdict.as_deref()
            ),
            ("t1", Some(2), 1, Some("soft"))
        );
        let bare = lane_frame(
            &PipelineWorker {
                file: Some("IMG_5.CR3".into()),
                step: Some("YOLO".into()),
                ..worker("detect", 0, "busy")
            },
            Some(&recent),
        );
        assert_eq!(
            (
                bare.thumb_url.as_str(),
                bare.file.as_str(),
                bare.stars,
                bare.boxes.len(),
                bare.af,
                bare.step.as_deref()
            ),
            ("", "IMG_5.CR3", None, 0, None, Some("YOLO"))
        );
        assert_eq!(lane_frame(&worker("detect", 0, "idle"), None).file, "");
    }

    #[test]
    fn boxes_become_clamped_percentages_and_junk_is_not_drawn() {
        let style = |box_: &[f64]| -> (String, String, String, String) {
            let s = box_style(Some(box_)).expect("style");
            (s.left, s.top, s.width, s.height)
        };
        assert_eq!(
            style(&[0.25, 0.1, 0.75, 0.5]),
            ("25%".into(), "10%".into(), "50%".into(), "40%".into())
        );
        assert_eq!(
            style(&[0.75, 0.5, 0.25, 0.1]),
            ("25%".into(), "10%".into(), "50%".into(), "40%".into()),
            "corners may come in either order"
        );
        assert_eq!(
            style(&[-0.2, 0.5, 1.5, 0.9]),
            ("0%".into(), "50%".into(), "100%".into(), "40%".into())
        );
        assert_eq!(box_style(Some(&[0.2, 0.2, 0.2, 0.5])), None);
        assert_eq!(box_style(None), None);
        assert_eq!(box_style(Some(&[0.1, f64::NAN, 0.5, 0.5])), None);
        assert_eq!(
            box_label(&box_of("car", 0.924, [0.0, 0.0, 1.0, 1.0])),
            "car 92%"
        );
        assert_eq!(
            box_label(&box_of("car", f64::NAN, [0.0, 0.0, 1.0, 1.0])),
            "car"
        );
    }

    #[test]
    fn stars_and_verdict_words() {
        assert_eq!(stars_text(Some(4.0)), "★★★★☆");
        assert_eq!(stars_text(Some(0.0)), "☆☆☆☆☆");
        assert_eq!(stars_text(Some(9.0)), "★★★★★");
        assert_eq!(stars_text(None), "");
        assert_eq!(verdict_text(Some("sharp"), true), "Sharp · pan");
        assert_eq!(verdict_text(Some("blurred"), false), "Blurred");
        assert_eq!(verdict_text(None, false), "");
        assert_eq!(verdict_text(None, true), "pan");
    }

    #[test]
    fn an_identify_snapshot_counts_for_an_ingest_run_only_when_it_is_this_run() {
        let done = IdentifyLive {
            state: "done".into(),
            ..Default::default()
        };
        let running = IdentifyLive {
            state: "running".into(),
            ..Default::default()
        };
        assert_eq!(
            ingest_identify(Some(&done), false, false),
            None,
            "a stale finished run is ignored"
        );
        assert_eq!(
            ingest_identify(Some(&done), true, false),
            Some(done.clone())
        );
        assert_eq!(ingest_identify(Some(&running), false, false), Some(running));
        assert_eq!(ingest_identify(Some(&done), false, true), Some(done));
        assert_eq!(ingest_identify(None, true, false), None);
    }

    #[test]
    fn the_strip_leads_with_cars_then_culled_frames_capped() {
        let cars = vec![
            IdentifyItem {
                detection_id: 7,
                ..Default::default()
            },
            IdentifyItem {
                detection_id: 6,
                ..Default::default()
            },
        ];
        let frames = vec![
            ScanRecentFrame {
                image_id: 1,
                ..Default::default()
            },
            ScanRecentFrame {
                image_id: 2,
                ..Default::default()
            },
        ];
        let items = strip_items(&cars, &frames, 3);
        assert_eq!(
            items.iter().map(|i| i.key.clone()).collect::<Vec<_>>(),
            ["car:7", "car:6", "frame:1"]
        );
        assert!(strip_items(&[], &[], 30).is_empty());
    }

    #[test]
    fn a_label_is_drawn_only_when_its_box_is_wide_enough_for_it() {
        assert!(tag_width("car 92%") > tag_width("AF"));
        assert!(
            tag_fits(Some(&[0.2, 0.4, 0.7, 0.8]), 300.0, "car 92%"),
            "a car box is wide"
        );
        assert!(
            !tag_fits(Some(&[0.9, 0.5, 0.95, 0.8]), 300.0, "person 52%"),
            "a narrow person box keeps only its outline"
        );
        assert!(tag_fits(Some(&[0.3, 0.47, 0.42, 0.58]), 300.0, "AF"));
        assert!(!tag_fits(Some(&[0.3, 0.47, 0.32, 0.58]), 300.0, "AF"));
        assert!(!tag_fits(None, 300.0, "AF"));
    }

    #[test]
    fn a_lane_takes_the_real_fields_of_the_engine_payload_boxes_autofocus_kind_rating() {
        let current = crate::types::LaneFrame {
            image_id: 42,
            file: "IMG_1.CR3".into(),
            step: "sharpness".into(),
            thumb_url: Some("cache/native/thumb-42.jpg".into()),
            boxes: vec![box_of("car", 0.92, [0.2, 0.4, 0.7, 0.8])],
            af: Some([0.4, 0.5, 0.5, 0.6]),
            af_kind: Some("grid".into()),
            stars: Some(4),
            verdict: Some("soft".into()),
            panning: Some(true),
            ..Default::default()
        };
        let frame = lane_frame(
            &PipelineWorker {
                lane: Some(3),
                file: Some("IMG_1.CR3".into()),
                current: Some(current.clone()),
                ..worker("sharpness", 0, "busy")
            },
            Some(&[]),
        );
        assert_eq!(frame.boxes, current.boxes);
        assert_eq!(frame.af_kind.as_deref(), Some("grid"));
        assert_eq!(frame.stars, Some(4));
        assert_eq!(frame.verdict.as_deref(), Some("soft"));
        assert!(frame.panning);
        assert_eq!(frame.step.as_deref(), Some("sharpness"));
        let point = lane_frame(
            &PipelineWorker {
                current: Some(crate::types::LaneFrame {
                    image_id: 1,
                    file: "a".into(),
                    step: "detect".into(),
                    af: Some([0.1, 0.1, 0.2, 0.2]),
                    ..Default::default()
                }),
                ..worker("read", 0, "busy")
            },
            Some(&[]),
        );
        assert_eq!(
            point.af_kind.as_deref(),
            Some("point"),
            "an area with no kind is a point"
        );
        let none = lane_frame(
            &PipelineWorker {
                current: Some(crate::types::LaneFrame {
                    image_id: 1,
                    file: "a".into(),
                    step: "read".into(),
                    ..Default::default()
                }),
                ..worker("read", 0, "busy")
            },
            Some(&[]),
        );
        assert_eq!(none.af_kind, None);
        let finished = lane_frame(
            &PipelineWorker {
                file: Some("IMG_9.CR3".into()),
                current: None,
                ..worker("read", 0, "idle")
            },
            Some(&[ScanRecentFrame {
                file: Some("IMG_9.CR3".into()),
                af: Some([0.1, 0.1, 0.3, 0.3]),
                af_kind: Some("grid".into()),
                thumb_url: "t.jpg".into(),
                verdict: "sharp".into(),
                ..Default::default()
            }]),
        );
        assert_eq!(
            finished.af_kind.as_deref(),
            Some("grid"),
            "the last finished frame fills the lane that has none"
        );
        assert_eq!(
            lane_text(
                Some(&PipelineWorker {
                    waiting_for: Some("faces".into()),
                    current: Some(current),
                    ..worker("read", 0, "waiting")
                }),
                false
            ),
            "waiting for faces"
        );
        assert_eq!(
            lane_text(
                Some(&PipelineWorker {
                    waiting_for: Some("detector".into()),
                    ..worker("read", 0, "waiting")
                }),
                false
            ),
            "waiting for detector"
        );
    }

    #[test]
    fn a_stage_that_lost_frames_says_how_many_failed() {
        assert_eq!(failed_words(Some(0)), "");
        assert_eq!(failed_words(None), "");
        assert_eq!(failed_words(Some(2)), "2 failed");
        assert_eq!(failed_words(Some(1200)), "1,200 failed");
        let stages = vec![
            PipelineStage {
                errors: Some(3),
                ..stage("read", 497, 497, 0, 2)
            },
            stage("detect", 100, 497, 2, 2),
        ];
        let nodes = nodes_of(&stages);
        assert_eq!(nodes[0].sub, "Opens each RAW");
        assert!(
            nodes[0].meta.starts_with("497 / 497 · 3 failed"),
            "the counters reach the total: failed frames are out of it: {}",
            nodes[0].meta
        );
        assert!(nodes[0].meta.contains("3 failed"));
        assert!(nodes[0].title.contains("3 failed"));
        assert!(!nodes[1].meta.contains("failed"));
    }

    #[test]
    fn the_autofocus_label_reads_af_or_af_grid_for_a_grid_union() {
        assert_eq!(af_label(Some("point")), "AF");
        assert_eq!(af_label(None), "AF");
        assert_eq!(af_label(Some("grid")), "AF grid");
    }

    #[test]
    fn the_autofocus_tag_keeps_to_the_bottom_left_unless_a_detection_label_is_there() {
        let (fw, fh) = (400.0, 300.0);
        let af = [0.4, 0.4, 0.6, 0.6];
        assert_eq!(
            af_tag_spot(Some(&af), &[], fw, fh, "AF"),
            Some("bl"),
            "nothing in the way"
        );
        assert_eq!(
            af_tag_spot(
                Some(&af),
                &[box_of("car", 0.9, [0.1, 0.1, 0.9, 0.9])],
                fw,
                fh,
                "AF"
            ),
            Some("bl"),
            "a car label at the car box top-left is far away"
        );
        // A detection whose top-left corner lands on the AF box bottom-left: its
        // label sits where the AF tag would.
        let on_tag = vec![box_of("car", 0.92, [0.4, 0.55, 0.9, 0.95])];
        assert_eq!(
            af_tag_spot(Some(&af), &on_tag, fw, fh, "AF"),
            Some("br"),
            "moves to the bottom-right"
        );
        let both = vec![
            box_of("car", 0.92, [0.4, 0.55, 0.9, 0.95]),
            box_of("car", 0.88, [0.5, 0.55, 0.95, 0.95]),
        ];
        assert_eq!(
            af_tag_spot(Some(&af), &both, fw, fh, "AF"),
            Some("tr"),
            "both bottom corners taken"
        );
    }

    #[test]
    fn a_detection_label_too_narrow_to_be_drawn_does_not_push_the_autofocus_tag_away() {
        let (fw, fh) = (400.0, 300.0);
        let af = [0.4, 0.4, 0.6, 0.6];
        let thin = box_of("person", 0.5, [0.4, 0.55, 0.42, 0.9]);
        assert!(!tag_fits(Some(&thin.box_), fw, &box_label(&thin)));
        assert_eq!(af_tag_spot(Some(&af), &[thin], fw, fh, "AF"), Some("bl"));
    }

    #[test]
    fn the_autofocus_tag_never_overlaps_a_drawn_label_and_is_dropped_rather_than_collide() {
        let (fw, fh) = (400.0, 300.0);
        let af = [0.3, 0.45, 0.55, 0.62];
        let w = tag_width("AF");
        let hit = |a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)| {
            let (ax, ay, aw, ah) = a;
            let (bx, by, bw, bh) = b;
            ax < bx + bw && bx < ax + aw && ay < by + bh && by < ay + ah
        };
        let spots = |x1: f64, y1: f64, x2: f64, y2: f64| {
            [
                ("bl", x1, y2 - TAG_HEIGHT),
                ("br", x2 - w, y2 - TAG_HEIGHT),
                ("tr", x2 - w, y1),
                ("tl", x1, y1),
                ("below", x1, y2),
                ("above", x1, y1 - TAG_HEIGHT),
            ]
        };
        let (x1, y1, x2, y2) = (af[0] * 400.0, af[1] * 300.0, af[2] * 400.0, af[3] * 300.0);
        let where_ = spots(x1, y1, x2, y2);
        // Labels over every spot but 'above': the tag lands there.
        let over: Vec<LaneBox> = where_[..5]
            .iter()
            .enumerate()
            .map(|(i, (_, x, y))| {
                box_of(
                    "car",
                    0.9 - i as f64 / 100.0,
                    [*x / 400.0, *y / 300.0, *x / 400.0 + 0.3, *y / 300.0 + 0.2],
                )
            })
            .collect();
        let spot = af_tag_spot(Some(&af), &over, fw, fh, "AF").expect("a spot");
        assert_eq!(spot, "above");
        let (_, sx, sy) = where_.iter().find(|(name, _, _)| *name == spot).unwrap();
        let tag = (*sx, *sy, w, TAG_HEIGHT);
        for b in &over {
            assert!(!hit(
                tag,
                (
                    b.box_[0] * 400.0,
                    b.box_[1] * 300.0,
                    tag_width(&box_label(b)),
                    TAG_HEIGHT
                )
            ));
        }
        // Now the spot above is taken too.
        let (_, ax, ay) = where_[5];
        let mut all = over.clone();
        all.push(box_of(
            "car",
            0.5,
            [ax / 400.0, ay / 300.0, ax / 400.0 + 0.3, ay / 300.0 + 0.1],
        ));
        assert_eq!(
            af_tag_spot(Some(&af), &all, fw, fh, "AF"),
            None,
            "every spot taken: the dashed box alone says where the camera focused"
        );
        assert_eq!(
            af_tag_spot(Some(&[0.3, 0.45, 0.34, 0.62]), &[], fw, fh, "AF"),
            None,
            "a box too narrow for its tag has none"
        );
        assert_eq!(af_tag_spot(None, &[], fw, fh, "AF"), None);
        assert_eq!(af_tag_spot(Some(&af), &[], 0.0, 0.0, "AF"), None);
    }

    #[test]
    fn the_autofocus_tag_goes_outside_a_box_too_short_for_it_and_never_off_the_picture() {
        let (fw, fh) = (400.0, 300.0);
        assert_eq!(
            af_tag_spot(Some(&[0.3, 0.5, 0.6, 0.52]), &[], fw, fh, "AF"),
            Some("below"),
            "a 6 px tall box cannot hold a 15 px tag"
        );
        assert_eq!(
            af_tag_spot(Some(&[0.3, 0.97, 0.6, 0.99]), &[], fw, fh, "AF"),
            Some("above"),
            "below would fall off the picture"
        );
    }

    #[test]
    fn the_camera_focus_car_is_main_and_every_other_car_is_background() {
        let boxes = vec![
            box_of("car", 0.9, [0.0, 0.2, 0.2, 0.6]),
            box_of("car", 0.8, [0.4, 0.3, 0.9, 0.8]),
            box_of("person", 0.5, [0.1, 0.1, 0.2, 0.5]),
        ];
        let main = main_vehicle(&boxes, Some([0.5, 0.5, 0.55, 0.6]));
        assert_eq!(
            main,
            MainVehicle {
                index: 1,
                by_af: true
            }
        );
        assert_eq!(
            box_role(&boxes[1], 1, &boxes, Some([0.5, 0.5, 0.55, 0.6])),
            Some("main")
        );
        assert_eq!(
            box_role(&boxes[0], 0, &boxes, Some([0.5, 0.5, 0.55, 0.6])),
            Some("background")
        );
        assert_eq!(
            box_role(&boxes[2], 2, &boxes, Some([0.5, 0.5, 0.55, 0.6])),
            None,
            "a person is never the judged car"
        );
        assert_eq!(role_label(&boxes[1], Some("main"), true), "MAIN · AF");
        assert_eq!(
            role_label(&boxes[0], Some("background"), false),
            "background"
        );
        // Focus on empty ground, or no focus data: the biggest vehicle is the
        // main one.
        assert_eq!(
            main_vehicle(&boxes, Some([0.95, 0.05, 0.99, 0.1])),
            MainVehicle {
                index: 1,
                by_af: false
            }
        );
        assert_eq!(
            main_vehicle(&boxes, None),
            MainVehicle {
                index: 1,
                by_af: false
            }
        );
        assert_eq!(role_label(&boxes[1], Some("main"), false), "MAIN · biggest");
        assert_eq!(
            main_vehicle(&[], None),
            MainVehicle {
                index: -1,
                by_af: false
            }
        );
    }

    #[test]
    fn the_time_left_names_the_scan_and_the_identify_pass_separately() {
        let lines = eta_lines(EtaLinesInput {
            now: 0.0,
            vision: false,
            scan_done: false,
            scan_eta: Some(300.0),
            scan_stable: true,
            identify: None,
            subject: &VEHICLES,
        });
        assert_eq!(lines, ["about 5 min left"]);
        let both = eta_lines(EtaLinesInput {
            now: 0.0,
            vision: true,
            scan_done: false,
            scan_eta: Some(300.0),
            scan_stable: true,
            identify: Some(&IdentifyLive {
                state: "running".into(),
                done: 0,
                total: 3000,
                ..Default::default()
            }),
            subject: &VEHICLES,
        });
        assert_eq!(both.len(), 2);
        assert_eq!(both[0], "about 5 min left");
        assert_eq!(both[1], "Then identify estimating… (3,000 vehicles)");
        let base = 1_700_000_000_000.0;
        let history = vec![
            crate::types::EtaSample {
                now: base - 20_000.0,
                done: 0.0,
                total: 30.0,
                stage: "vision".into(),
            },
            crate::types::EtaSample {
                now: base - 10_000.0,
                done: 5.0,
                total: 30.0,
                stage: "vision".into(),
            },
            crate::types::EtaSample {
                now: base,
                done: 10.0,
                total: 30.0,
                stage: "vision".into(),
            },
        ];
        let reading = eta_lines(EtaLinesInput {
            now: base,
            vision: true,
            scan_done: true,
            scan_eta: None,
            scan_stable: false,
            identify: Some(&IdentifyLive {
                state: "running".into(),
                done: 10,
                total: 30,
                eta_history: history,
                ..Default::default()
            }),
            subject: &VEHICLES,
        });
        assert_eq!(reading[0], "Scan done");
        assert_eq!(reading[1], "Identify about 40 s left (30 vehicles)");
        let done = eta_lines(EtaLinesInput {
            now: 0.0,
            vision: true,
            scan_done: true,
            scan_eta: None,
            scan_stable: false,
            identify: Some(&IdentifyLive {
                state: "done".into(),
                done: 30,
                total: 30,
                ..Default::default()
            }),
            subject: &VEHICLES,
        });
        assert_eq!(done, ["Scan done", "Identify done"]);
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
