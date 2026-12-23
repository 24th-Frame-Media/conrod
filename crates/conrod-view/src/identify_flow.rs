//! Pure logic for the identify live screen: the flow row, the image to show,
//! the confidence meter and the words around them.
//!
//! Port of `frontend/src/lib/identifyFlow.mjs`.
//!
//! The vision words at the bottom (`vision_off_reason`, `vision_model_words`,
//! `vision_node_sub`) are the three helpers `ingest.mjs` also reads from
//! `vision.mjs`; `vision.rs` is lane P4's file and has not landed, so they live
//! here for now and `ingest` imports them from this module.

use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

use crate::decider::{ms_words, percent, DeciderNode};
use crate::i18n::t;
use crate::subjects::SubjectWords;
use crate::types::{DeciderLive, IdentifyItem, IdentifyLive, IdentifyPhase};

/// The stages the `identify-progress` event reports, in the order they happen.
pub const IDENTIFY_STAGES: [&str; 5] = ["read", "crop", "vision", "merge", "done"];

/// One fixed node of the flow row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlowNodeSpec {
    pub number: &'static str,
    pub label: &'static str,
    pub sub: &'static str,
    pub stage: &'static str,
}

/// The six nodes the flow row draws. `vision` lights the two AI nodes: READ is
/// the plate/number read, VISION is the model's own answer, so both glow while
/// the model is working.
pub const FLOW_NODES: [FlowNodeSpec; 6] = [
    FlowNodeSpec {
        number: "01",
        label: "Load",
        sub: "RAW",
        stage: "read",
    },
    FlowNodeSpec {
        number: "02",
        label: "Crop",
        sub: "subject",
        stage: "crop",
    },
    FlowNodeSpec {
        number: "03",
        label: "Read",
        sub: "plate + OCR",
        stage: "vision",
    },
    FlowNodeSpec {
        number: "04",
        label: "Vision",
        sub: "model",
        stage: "vision",
    },
    FlowNodeSpec {
        number: "05",
        label: "Entry list",
        sub: "candidates",
        stage: "merge",
    },
    FlowNodeSpec {
        number: "06",
        label: "Result",
        sub: "number + fields",
        stage: "done",
    },
];

/// One drawn node of the flow row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowNode {
    pub number: String,
    pub label: String,
    pub sub: String,
    pub stage: &'static str,
    pub state: &'static str,
    pub off: bool,
}

/// The first node index of a stage; before the first car, and for an unknown
/// stage, that is the start.
pub fn active_stage(stage: Option<&str>) -> usize {
    let Some(stage) = stage else { return 0 };
    FLOW_NODES
        .iter()
        .position(|node| node.stage == stage)
        .unwrap_or(0)
}

/// The row's nodes with their state. Everything before the first node of the
/// active stage is `done`, a node of the active stage is `active`, the rest is
/// `pending`. `stage` overrides the subject-specific stage the screen is
/// showing; otherwise the live subject's own stage wins over the run-wide one.
/// `subject` is the album's own words, never a hardcoded car. A finished run has
/// every node done: there is nothing left to pulse.
pub fn flow_nodes(
    live: Option<&IdentifyLive>,
    model: &str,
    stage: Option<&str>,
    subject: &SubjectWords,
) -> Vec<FlowNode> {
    let at = stage
        .filter(|stage| !stage.is_empty())
        .or_else(|| {
            live.and_then(|live| live.current.as_ref())
                .map(|current| current.stage.as_str())
                .filter(|stage| !stage.is_empty())
        })
        .or_else(|| {
            live.map(|live| live.stage.as_str())
                .filter(|stage| !stage.is_empty())
        })
        .unwrap_or("read");
    let active = active_stage(Some(at));
    let ocr_running = live
        .and_then(|live| live.phase.as_ref())
        .map(|phase| phase.name == "ocr" && phase.state == "running")
        .unwrap_or(false);
    let decider_running = live
        .and_then(|live| live.phase.as_ref())
        .map(|phase| (phase.name == "moments" || phase.name == "peaks") && phase.state == "running")
        .unwrap_or(false);
    // `done` only ever comes from a finished car (the engine clears `current`
    // when the run ends), so the whole row checks off while that result is
    // held. During Decision, OCR's last item may have set `stage = done`, so
    // never check off VISION/ENTRY LIST/RESULT early.
    let finished = at == "done" && !decider_running && !ocr_running;
    // Vision off is a reason, not a model: the VISION node says so instead of
    // naming one.
    let reason = vision_off_reason(live);
    // A stage the album switched off is drawn off, not pending/pulsing. The
    // engine says which ones in the run's own feed.
    let off = |stage: &str| live.is_some_and(|live| live.off_stages.iter().any(|key| key == stage));
    let off_ocr = off("ocr");
    let off_vision = off("vision");
    let service = vision_model_words(model);
    FLOW_NODES
        .iter()
        .enumerate()
        .map(|(i, node)| {
            let label = t(node.label, None, None);
            let sub = if node.label != "Vision" {
                t(node.sub, None, None)
            } else if let Some(reason) = reason {
                vision_node_sub(reason)
            } else if !service.is_empty() {
                t(
                    "Reading {subjects}: {service}",
                    Some(&[
                        ("subjects", subject.many.to_string()),
                        ("service", service.clone()),
                    ]),
                    None,
                )
            } else {
                t(node.sub, None, None)
            };
            let state = if decider_running {
                if i < 3 {
                    "done"
                } else {
                    "pending"
                }
            } else if finished || i < active {
                "done"
            } else if node.stage == at {
                if ocr_running && node.label == "Vision" {
                    "pending"
                } else {
                    "active"
                }
            } else {
                "pending"
            };
            FlowNode {
                number: node.number.to_string(),
                label,
                sub,
                stage: node.stage,
                state,
                off: off_ocr && node.label == "Read"
                    || off_vision && node.label == "Vision"
                    || node.label == "Vision" && reason.is_some(),
            }
        })
        .collect()
}

/// States in which the decision model cannot run as things stand, for the
/// node's dimmed look.
const DECIDER_OFF: [&str; 5] = ["off", "not_installed", "installing", "no_gpu", "no_vram"];

/// The words for each run-level phase.
fn phase_words(name: &str) -> Option<&'static str> {
    Some(match name {
        "ocr" => "Reading plates and numbers",
        "moments" => "Judging moments",
        "peaks" => "Comparing bursts",
        _ => return None,
    })
}

/// A run-level phase as the header and the DECIDER node say it: "Comparing
/// bursts 12/214". `phase` is the identify snapshot's `phase`: what the moments
/// lane is doing once the cars are read, with its own count. Empty for no
/// phase, or one this screen cannot name.
pub fn phase_label(phase: Option<&IdentifyPhase>) -> String {
    let Some(phase) = phase else {
        return String::new();
    };
    let Some(words) = phase_words(&phase.name) else {
        return String::new();
    };
    let done = phase.done.max(0);
    let total = phase.total.max(0);
    if total > 0 {
        t(
            "{words} {done}/{total}",
            Some(&[
                ("words", t(words, None, None)),
                ("done", done.to_string()),
                ("total", total.to_string()),
            ]),
            None,
        )
    } else {
        t(words, None, None)
    }
}

/// A question, shortened for the node's subline; the whole text stays in the
/// node's title.
fn short_ask(text: &str) -> String {
    static SPACE: OnceLock<Regex> = OnceLock::new();
    let collapsed = SPACE
        .get_or_init(|| Regex::new(r"\s+").expect("space pattern compiles"))
        .replace_all(text, " ");
    let trimmed = collapsed.trim();
    if trimmed.chars().count() > 44 {
        let mut short: String = trimmed.chars().take(43).collect();
        short.push('…');
        short
    } else {
        trimmed.to_string()
    }
}

/// The decision model's node for the identify flow: what it is asking (or last
/// answered), how many frames it has judged, and the seconds each frame takes.
/// It runs beside the vision workers, so it appears in the same row; when it is
/// off, the node is dimmed and says why.
///
/// `serving` is the cloud decision service actually doing the moments job (e.g.
/// "jev-1.13 via OpenCode"). Its state comes from `decider-progress`, a feed for
/// the LOCAL model only: when a cloud service serves, nothing is installed
/// locally, so the node must name that service and never show the local
/// model's "not installed"/off state.
///
/// `phase` is the identify snapshot's run-level phase. The tick is honest: the
/// node checks off only once that phase reports finished. A lane that is merely
/// between frames — or is still comparing bursts after the last car — stays
/// active, and never pretends the moments work is over.
pub fn decider_step_node(
    live: Option<&DeciderLive>,
    serving: Option<&str>,
    phase: Option<&IdentifyPhase>,
) -> Option<DeciderNode> {
    let live = live?;
    let frames = live.done.max(0);
    let busy = live.busy > 0 || live.current.is_some();
    let ask = live
        .current
        .as_ref()
        .and_then(|current| current.asking.first())
        .map(|ask| ask.text.as_str())
        .unwrap_or("");
    let said = live.recent.first().and_then(|recent| recent.says.first());
    let answer = said
        .map(|said| format!("{} {}", said.label, percent(said.p)))
        .unwrap_or_default();
    let cloud = serving.map(|serving| !serving.is_empty()).unwrap_or(false);
    let off = !cloud && DECIDER_OFF.contains(&live.state.as_str()) && !busy && frames == 0;
    let run = phase.filter(|phase| phase.name == "moments" || phase.name == "peaks");
    let work = phase_label(run);
    let finished = run.map(|run| run.state == "done").unwrap_or(false);
    // A run that stopped mid-phase leaves work undone: the node must not keep
    // pulsing as if the model were still working through it.
    let stopped = run.map(|run| run.state == "stopped").unwrap_or(false);
    let frames_text = if frames > 0 {
        t("{n} photos", Some(&[("n", frames.to_string())]), None)
    } else {
        String::new()
    };
    let sub = if off {
        t("off", None, None)
    } else if cloud {
        serving.unwrap_or("").to_string()
    } else {
        let asked = short_ask(ask);
        if !asked.is_empty() {
            asked
        } else if !work.is_empty() {
            work.clone()
        } else if frames > 0 {
            frames_text.clone()
        } else {
            t("waiting", None, None)
        }
    };
    let per = live
        .avg_ms
        .filter(|ms| *ms > 0.0)
        .map(|ms| format!("{}/photo", ms_words(Some(ms))))
        .unwrap_or_default();
    let meta = if off {
        String::new()
    } else {
        [frames_text, per, work, answer.clone()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    };
    let state = if off {
        "pending"
    } else if finished {
        "done"
    } else if busy || (run.is_some() && !stopped) {
        "active"
    } else if stopped {
        "pending"
    } else if frames > 0 {
        "done"
    } else {
        "pending"
    };
    let title = if cloud {
        [serving.unwrap_or("").to_string(), short_ask(ask), answer]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    } else {
        [sub.clone(), live.message.clone(), answer]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    };
    Some(DeciderNode {
        id: "decider",
        number: String::new(),
        label: t("Decider", None, None),
        sub,
        meta,
        title,
        state,
        off,
        filter: None,
    })
}

/// The picture of the car: the crop when there is one, else the preview, else
/// the thumbnail.
pub fn display_path(item: Option<&IdentifyItem>) -> String {
    let Some(item) = item else {
        return String::new();
    };
    for path in [
        item.crop_path.as_deref(),
        item.preview_path.as_deref(),
        item.thumb_path.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if !path.is_empty() {
            return path.to_string();
        }
    }
    item.path.clone()
}

/// Just the file name of [`display_path`], for the caption over the stage.
pub fn file_name(item: Option<&IdentifyItem>) -> String {
    let path = display_path(item);
    path.split(['\\', '/']).last().unwrap_or(&path).to_string()
}

/// The race number as the cards print it: `#96`, a leading `#` only once, or
/// `No number` when nothing was read.
pub fn hash(number: Option<&str>) -> String {
    match number.map(str::trim).filter(|number| !number.is_empty()) {
        Some(number) if number.starts_with('#') => number.to_string(),
        Some(number) => format!("#{number}"),
        None => t("No number", None, None),
    }
}

/// The car the stage and the side panels show: the strip's selection when it
/// still exists in this run, otherwise the live car, otherwise the newest
/// finished one.
pub fn display_item(live: Option<&IdentifyLive>, selected_id: Option<i64>) -> Option<IdentifyItem> {
    let live = live?;
    if let Some(selected_id) = selected_id {
        let hit = live
            .active
            .iter()
            .chain(live.recent.iter())
            .find(|item| item.detection_id == selected_id);
        if let Some(hit) = hit {
            return Some(hit.clone());
        }
    }
    live.current
        .clone()
        .or_else(|| live.recent.first().cloned())
}

/// One lane per identify worker.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorkerLane {
    pub worker: i64,
    pub item: Option<IdentifyItem>,
    pub live: bool,
}

/// One lane per identify worker: its car being read, else the last car it
/// finished, else empty. `live.workers` is the run's worker count; older
/// snapshots or tests fall back to the highest worker index seen. `live` says
/// whether that lane is reading right now.
pub fn worker_lanes(live: Option<&IdentifyLive>) -> Vec<WorkerLane> {
    let Some(live) = live else { return Vec::new() };
    let active = &live.active;
    let recent = &live.recent;
    let seen: Vec<i64> = active
        .iter()
        .chain(recent.iter())
        .map(|item| item.worker.unwrap_or(0))
        .collect();
    let mut count = live.workers.unwrap_or(0).max(0);
    for worker in &seen {
        count = count.max(worker + 1);
    }
    let mut reading: Vec<(i64, IdentifyItem)> = Vec::new();
    for item in active {
        let worker = item.worker.unwrap_or(0);
        if !reading.iter().any(|(seen, _)| *seen == worker) {
            reading.push((worker, item.clone()));
        }
    }
    let mut finished: Vec<(i64, IdentifyItem)> = Vec::new();
    for item in recent {
        let worker = item.worker.unwrap_or(0);
        if !finished.iter().any(|(seen, _)| *seen == worker) {
            finished.push((worker, item.clone()));
        }
    }
    (0..count.max(0))
        .map(|worker| {
            let live_item = reading
                .iter()
                .find(|(seen, _)| *seen == worker)
                .map(|(_, item)| item.clone());
            let done_item = finished
                .iter()
                .find(|(seen, _)| *seen == worker)
                .map(|(_, item)| item.clone());
            WorkerLane {
                worker,
                item: live_item.clone().or(done_item),
                live: live_item.is_some(),
            }
        })
        .collect()
}

/// Worker lanes worth drawing in the grid: drops completely empty placeholder
/// cards, and during the Decision phase (`moments` / `peaks`) drops non-live
/// cards so blank or stale OCR/Vision cards do not crowd out the DECIDER card.
pub fn visible_worker_lanes(
    lanes: Option<&[WorkerLane]>,
    phase: Option<&IdentifyPhase>,
) -> Vec<WorkerLane> {
    let Some(lanes) = lanes else {
        return Vec::new();
    };
    let decider_running = phase
        .map(|phase| phase.state == "running" && (phase.name == "moments" || phase.name == "peaks"))
        .unwrap_or(false);
    lanes
        .iter()
        .filter(|lane| {
            if decider_running {
                lane.live
            } else {
                lane.live || lane.item.is_some()
            }
        })
        .cloned()
        .collect()
}

/// The worker grid's density choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GridDensity {
    /// Pick the mode from the worker count.
    #[default]
    Auto,
    Cards,
    Tiles,
}

/// Adaptive worker grid mode:
/// - explicit `Cards` or `Tiles` honours the user's toggle;
/// - `Auto` gives a solo Decider the side-by-side `hero` card, 1–3 workers
///   vertical `cards`, and 4+ workers horizontal-split `tiles` so more workers
///   fit side by side.
pub fn worker_grid_mode(count: f64, solo_decider: bool, density: GridDensity) -> &'static str {
    match density {
        GridDensity::Cards => return "cards",
        GridDensity::Tiles => return "tiles",
        GridDensity::Auto => {}
    }
    let n = if count.is_finite() {
        count.max(0.0).round() as i64
    } else {
        0
    };
    if solo_decider && n == 1 {
        return "hero";
    }
    if n >= 4 {
        "tiles"
    } else {
        "cards"
    }
}

/// Human labels for the vision model's action tags.
fn action_words(id: &str) -> Option<&'static str> {
    Some(match id {
        "airborne" => "Airborne",
        "dust" => "Dust",
        "tyre_smoke" => "Tyre smoke",
        "spray" => "Spray",
        "flames" => "Flames",
        "sparks" => "Sparks",
        "contact" => "Contact",
        "wheel_lift" => "Wheel lift",
        "knee_down" => "Knee down",
        "elbow_down" => "Elbow down",
        "foot_down" => "Foot down",
        _ => return None,
    })
}

pub fn action_label(id: Option<&str>) -> String {
    let id = id.unwrap_or("");
    match action_words(id) {
        Some(word) => t(word, None, None),
        None => id.to_string(),
    }
}

/// 0..100, rounded, clamped; `None` when there is no confidence at all.
pub fn confidence_percent(conf: Option<f64>) -> Option<i64> {
    let conf = conf.filter(|conf| conf.is_finite())?;
    Some(((conf * 100.0).round() as i64).clamp(0, 100))
}

/// Green from .8, amber from .5, red below; `none` when the value is missing.
pub fn confidence_tone(conf: Option<f64>) -> &'static str {
    let Some(conf) = conf.filter(|conf| conf.is_finite()) else {
        return "none";
    };
    let c = conf.clamp(0.0, 1.0);
    if c >= 0.8 {
        "good"
    } else if c >= 0.5 {
        "warn"
    } else {
        "bad"
    }
}

/// The header's bar: 0..100, never past the ends and never NaN.
pub fn progress_percent(done: f64, total: f64) -> i64 {
    if !done.is_finite() || !total.is_finite() || total <= 0.0 {
        return 0;
    }
    ((done * 100.0 / total).round() as i64).clamp(0, 100)
}

/// `1.2 s`, `42 s`, `2 min 03 s`, `1 h 02 min`: a stopwatch, never finer than
/// it deserves.
pub fn elapsed(ms: Option<f64>) -> String {
    let Some(ms) = ms.filter(|ms| ms.is_finite()) else {
        return String::new();
    };
    let s = ms / 1000.0;
    if s < 0.0 {
        return String::new();
    }
    if s < 60.0 {
        return if s < 10.0 {
            format!("{s:.1} s")
        } else {
            format!("{} s", s.round() as i64)
        };
    }
    let whole = s.round() as i64;
    if whole < 3600 {
        return format!("{} min {:02} s", whole / 60, whole % 60);
    }
    let m = (whole as f64 / 60.0).round() as i64;
    format!("{} h {:02} min", m / 60, m % 60)
}

/// Subjects a minute and seconds a subject, or `None` before anything finished.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rate {
    pub per_min: f64,
    pub seconds_per_subject: f64,
}

pub fn rate(done: f64, elapsed_ms: f64) -> Option<Rate> {
    if !(done > 0.0) || !(elapsed_ms > 0.0) {
        return None;
    }
    let per_min = done / (elapsed_ms / 60000.0);
    let seconds_per_subject = elapsed_ms / 1000.0 / done;
    if !per_min.is_finite() || !seconds_per_subject.is_finite() {
        return None;
    }
    Some(Rate {
        per_min,
        seconds_per_subject,
    })
}

/// The header's rate: subjects a minute once it is quick, seconds a subject
/// while it is slow.
pub fn rate_label(done: f64, elapsed_ms: f64, subject: &SubjectWords) -> String {
    let Some(rate) = rate(done, elapsed_ms) else {
        return String::new();
    };
    if rate.per_min >= 10.0 {
        format!("{} {}", rate.per_min.round() as i64, subject.rate)
    } else {
        format!("{:.1} {}", rate.seconds_per_subject, subject.each)
    }
}

/// The model's reply as pretty JSON; a JSON string is parsed, anything else is
/// left as it came.
pub fn pretty_reply(reply: Option<&Value>) -> String {
    match reply {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => match serde_json::from_str::<Value>(text) {
            Ok(parsed) => serde_json::to_string_pretty(&parsed).unwrap_or_default(),
            Err(_) => text.clone(),
        },
        Some(value) => serde_json::to_string_pretty(value).unwrap_or_default(),
    }
}

fn source_word(word: &str) -> Option<&'static str> {
    Some(match word {
        "vlm" => "VLM",
        "ocr" => "OCR",
        "entry" => "entry",
        "entrylist" => "entry",
        "manual" => "manual",
        "plate" => "plate",
        "text" => "text",
        _ => return None,
    })
}

/// The number's provenance as a chip: `vlm` -> `VLM`, `ocr+entry` ->
/// `OCR+entry`.
pub fn source_label(source: Option<&str>) -> String {
    let source = source.unwrap_or("").trim().to_lowercase();
    if source.is_empty() {
        return String::new();
    }
    source
        .split('+')
        .map(|word| match source_word(word) {
            Some(known) => t(known, None, None),
            None => word.to_string(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

// ---- Vision words (move to `vision.rs` when lane P4 lands) ----

/// Why vision is off: the album chose it, Settings has it off, no service is
/// switched on, or this shoot type has nothing to ask.
pub const VISION_OFF_REASONS: [&str; 4] = ["album", "settings", "no_service", "lanes"];

/// The reason an identify snapshot carries, or `None` when vision is on (or the
/// snapshot predates the field).
pub fn vision_off_reason(live: Option<&IdentifyLive>) -> Option<&'static str> {
    let reason = live.and_then(|live| live.vision_off_reason.as_deref())?;
    VISION_OFF_REASONS
        .iter()
        .find(|known| **known == reason)
        .copied()
}

/// A vision model as a photographer reads it: a friendly name (`Qwen3-VL`), not
/// the file or tag (`qwen3-vl:8b-instruct-q4_K_M`). Unknown names keep their
/// base name with provider suffix and tag stripped.
pub fn vision_model_words(model: &str) -> String {
    static VIA: OnceLock<Regex> = OnceLock::new();
    static TAG: OnceLock<Regex> = OnceLock::new();
    static QWEN3: OnceLock<Regex> = OnceLock::new();
    static QWEN25: OnceLock<Regex> = OnceLock::new();
    static QWEN: OnceLock<Regex> = OnceLock::new();
    let raw = model.trim();
    if raw.is_empty() {
        return String::new();
    }
    let base = VIA
        .get_or_init(|| Regex::new(r"(?i)\s+via\s+.+$").expect("via pattern compiles"))
        .replace(raw, "")
        .trim()
        .to_string();
    if QWEN3
        .get_or_init(|| Regex::new(r"(?i)qwen3[-.]?vl").expect("qwen3 pattern compiles"))
        .is_match(&base)
    {
        return "Qwen3-VL".to_string();
    }
    if QWEN25
        .get_or_init(|| Regex::new(r"(?i)qwen2\.5vl").expect("qwen2.5 pattern compiles"))
        .is_match(&base)
    {
        return "Qwen2.5-VL".to_string();
    }
    if QWEN
        .get_or_init(|| Regex::new(r"(?i)qwen").expect("qwen pattern compiles"))
        .is_match(&base)
    {
        return "Qwen".to_string();
    }
    let stripped = TAG
        .get_or_init(|| Regex::new(r":[^/]+$").expect("tag pattern compiles"))
        .replace(&base, "")
        .to_string();
    if stripped.is_empty() {
        base
    } else {
        stripped
    }
}

fn vision_node_word(reason: &str) -> &'static str {
    match reason {
        "album" => "off for this album",
        "settings" => "off in Settings",
        "no_service" => "no service set up",
        "lanes" => "not used here",
        _ => "off for this album",
    }
}

/// The VISION node's subtitle when vision is off.
pub fn vision_node_sub(reason: &str) -> String {
    t(vision_node_word(reason), None, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subjects::VEHICLES;
    use crate::types::{DeciderResult, DeciderSaid, IdentifyItem};
    use serde_json::json;

    fn item(detection_id: i64, worker: Option<i64>, stage: &str) -> IdentifyItem {
        IdentifyItem {
            detection_id,
            worker,
            stage: stage.to_string(),
            ..Default::default()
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
    fn the_stages_are_the_engine_contract_in_flow_order() {
        assert_eq!(IDENTIFY_STAGES, ["read", "crop", "vision", "merge", "done"]);
        assert_eq!(FLOW_NODES.len(), 6);
        assert_eq!(
            FLOW_NODES.iter().map(|node| node.label).collect::<Vec<_>>(),
            ["Load", "Crop", "Read", "Vision", "Entry list", "Result"]
        );
        assert_eq!(
            FLOW_NODES
                .iter()
                .map(|node| node.number)
                .collect::<Vec<_>>(),
            ["01", "02", "03", "04", "05", "06"]
        );
    }

    #[test]
    fn a_stage_that_is_off_is_drawn_off_not_pending() {
        let mut snapshot = live("vision");
        snapshot.off_stages = vec!["ocr".into()];
        let nodes = flow_nodes(Some(&snapshot), "qwen", None, &VEHICLES);
        let read = nodes.iter().find(|node| node.label == "Read").unwrap();
        assert!(read.off, "OCR is off for the album");
        assert!(
            !nodes
                .iter()
                .find(|node| node.label == "Vision")
                .unwrap()
                .off,
            "Vision still runs"
        );
        // Vision off (a reason from the run) is off too.
        snapshot.off_stages = vec!["ocr".into(), "vision".into()];
        let nodes = flow_nodes(Some(&snapshot), "", None, &VEHICLES);
        assert!(
            nodes
                .iter()
                .find(|node| node.label == "Vision")
                .unwrap()
                .off
        );
    }

    #[test]
    fn a_stage_maps_onto_the_node_that_is_lit() {
        assert_eq!(active_stage(Some("read")), 0);
        assert_eq!(active_stage(Some("crop")), 1);
        assert_eq!(active_stage(Some("vision")), 2);
        assert_eq!(active_stage(Some("merge")), 4);
        assert_eq!(active_stage(Some("done")), 5);
        assert_eq!(
            active_stage(None),
            0,
            "before the first car the flow is at the start"
        );
        assert_eq!(active_stage(Some("nonsense")), 0);
    }

    #[test]
    fn flow_nodes_mark_done_active_and_pending_vision_lights_both_ai_nodes() {
        let mut snapshot = live("vision");
        snapshot.state = "running".into();
        let nodes = flow_nodes(Some(&snapshot), "", None, &VEHICLES);
        assert_eq!(
            nodes.iter().map(|node| node.state).collect::<Vec<_>>(),
            ["done", "done", "active", "active", "pending", "pending"]
        );
        assert_eq!(nodes[2].label, "Read");
        assert_eq!(nodes[3].label, "Vision");
        assert_eq!(
            flow_nodes(Some(&live("vision")), "qwen2.5vl:7b", None, &VEHICLES)[3].sub,
            "Reading vehicles: Qwen2.5-VL",
            "the VISION node says what it does and names the model plainly"
        );
        assert_eq!(
            flow_nodes(Some(&live("vision")), "qwen2.5vl:7b", None, &VEHICLES)[2].sub,
            "plate + OCR",
            "the other sublines stay put"
        );
        // During the OCR phase, only READ lights up while VISION stays pending.
        let mut ocr = live("vision");
        ocr.phase = Some(IdentifyPhase {
            name: "ocr".into(),
            done: 10,
            total: 50,
            state: "running".into(),
        });
        let ocr_nodes = flow_nodes(Some(&ocr), "qwen3-vl:8b-instruct-q4_K_M", None, &VEHICLES);
        assert_eq!(
            ocr_nodes.iter().map(|node| node.state).collect::<Vec<_>>(),
            ["done", "done", "active", "pending", "pending", "pending"]
        );
        // During Decision (moments/peaks), LOAD/CROP/READ are done and
        // VISION/ENTRY LIST/RESULT stay pending (no stale CROP pulse).
        let mut crop = live("crop");
        crop.phase = Some(IdentifyPhase {
            name: "moments".into(),
            done: 1221,
            total: 1572,
            state: "running".into(),
        });
        let decider_nodes = flow_nodes(Some(&crop), "qwen3-vl:8b-instruct-q4_K_M", None, &VEHICLES);
        assert_eq!(
            decider_nodes
                .iter()
                .map(|node| node.state)
                .collect::<Vec<_>>(),
            ["done", "done", "done", "pending", "pending", "pending"]
        );
    }

    #[test]
    fn a_finished_run_has_nothing_left_to_pulse_and_no_snapshot_starts_at_load() {
        assert!(flow_nodes(Some(&live("done")), "", None, &VEHICLES)
            .iter()
            .all(|node| node.state == "done"));
        let mut stopped = live("done");
        stopped.state = "stopped".into();
        assert!(flow_nodes(Some(&stopped), "", None, &VEHICLES)
            .iter()
            .all(|node| node.state == "done"));
        assert_eq!(
            flow_nodes(None, "", None, &VEHICLES)
                .iter()
                .map(|node| node.state)
                .collect::<Vec<_>>(),
            ["active", "pending", "pending", "pending", "pending", "pending"]
        );
        assert_eq!(flow_nodes(None, "", None, &VEHICLES)[0].label, "Load");
    }

    #[test]
    fn the_flow_follows_the_car_on_screen_and_a_held_result_completes_it() {
        // The live car's own stage wins over the run-wide stage while it is
        // being read.
        let mut snapshot = live("vision");
        snapshot.current = Some(item(1, Some(0), "crop"));
        assert_eq!(
            flow_nodes(Some(&snapshot), "", None, &VEHICLES)
                .iter()
                .map(|node| node.state)
                .collect::<Vec<_>>(),
            ["done", "active", "pending", "pending", "pending", "pending"]
        );
        // A held finished car shows every node done, even while other workers
        // read on.
        let mut held = snapshot.clone();
        held.current = Some(item(2, Some(0), "vision"));
        assert!(flow_nodes(Some(&held), "", Some("done"), &VEHICLES)
            .iter()
            .all(|node| node.state == "done"));
    }

    #[test]
    fn one_lane_per_worker_the_live_car_else_its_last_finished_car() {
        let mut snapshot = IdentifyLive {
            workers: Some(3),
            ..Default::default()
        };
        snapshot.active = vec![item(10, Some(0), "vision"), item(11, Some(2), "crop")];
        snapshot.recent = vec![
            item(9, Some(0), "done"),
            item(8, Some(1), "done"),
            item(7, Some(1), "done"),
        ];
        let lanes = worker_lanes(Some(&snapshot));
        assert_eq!(
            lanes.iter().map(|lane| lane.worker).collect::<Vec<_>>(),
            [0, 1, 2]
        );
        assert_eq!(
            lanes
                .iter()
                .map(|lane| lane.item.as_ref().map(|item| item.detection_id))
                .collect::<Vec<_>>(),
            [Some(10), Some(8), Some(11)],
            "a live car beats the last finished one, and the newest finished car represents its worker"
        );
        assert_eq!(
            lanes.iter().map(|lane| lane.live).collect::<Vec<_>>(),
            [true, false, true]
        );
        assert!(worker_lanes(None).is_empty());
        assert!(worker_lanes(Some(&IdentifyLive::default())).is_empty());
        // Snapshots without a worker count still lay out one lane per worker
        // seen.
        let mut one = IdentifyLive::default();
        one.active = vec![item(5, Some(1), "vision")];
        assert_eq!(worker_lanes(Some(&one)).len(), 2);
    }

    #[test]
    fn visible_worker_lanes_hides_empty_placeholders_and_hides_non_live_cards_during_decision() {
        let lanes = vec![
            WorkerLane {
                worker: 0,
                item: Some(item(1, Some(0), "vision")),
                live: true,
            },
            WorkerLane {
                worker: 1,
                item: Some(item(2, Some(1), "done")),
                live: false,
            },
            WorkerLane {
                worker: 2,
                item: None,
                live: false,
            },
        ];
        let workers = |phase: Option<&IdentifyPhase>| -> Vec<i64> {
            visible_worker_lanes(Some(&lanes), phase)
                .into_iter()
                .map(|lane| lane.worker)
                .collect()
        };
        // Normal OCR/Vision: keeps live and finished lanes, drops blank idle
        // placeholders.
        assert_eq!(
            workers(Some(&IdentifyPhase {
                name: "ocr".into(),
                state: "running".into(),
                ..Default::default()
            })),
            [0, 1]
        );
        assert_eq!(workers(None), [0, 1]);
        // Decision (moments/peaks): only live lanes survive, so blank/stale
        // vision cards never crowd DECIDER.
        assert_eq!(
            workers(Some(&IdentifyPhase {
                name: "moments".into(),
                state: "running".into(),
                ..Default::default()
            })),
            [0]
        );
        assert!(visible_worker_lanes(
            Some(&[WorkerLane {
                worker: 0,
                item: None,
                live: false
            }]),
            Some(&IdentifyPhase {
                name: "peaks".into(),
                state: "running".into(),
                ..Default::default()
            })
        )
        .is_empty());
        // Once Decision ends, finished lanes are visible again.
        assert_eq!(
            workers(Some(&IdentifyPhase {
                name: "peaks".into(),
                state: "done".into(),
                ..Default::default()
            })),
            [0, 1]
        );
    }

    #[test]
    fn worker_grid_mode_adapts_hero_cards_tiles_automatically_and_honours_density_overrides() {
        assert_eq!(worker_grid_mode(1.0, true, GridDensity::Auto), "hero");
        assert_eq!(worker_grid_mode(1.0, false, GridDensity::Auto), "cards");
        assert_eq!(worker_grid_mode(3.0, false, GridDensity::Auto), "cards");
        assert_eq!(worker_grid_mode(4.0, false, GridDensity::Auto), "tiles");
        assert_eq!(worker_grid_mode(9.0, false, GridDensity::Auto), "tiles");
        assert_eq!(worker_grid_mode(6.0, false, GridDensity::Cards), "cards");
        assert_eq!(worker_grid_mode(2.0, false, GridDensity::Tiles), "tiles");
        assert_eq!(worker_grid_mode(1.0, true, GridDensity::Tiles), "tiles");
    }

    #[test]
    fn an_in_flight_car_can_be_pinned_before_it_finishes() {
        let mut snapshot = IdentifyLive {
            ..Default::default()
        };
        snapshot.current = Some(item(10, Some(0), "vision"));
        snapshot.active = vec![item(10, Some(0), "vision"), item(11, Some(1), "vision")];
        snapshot.recent = vec![item(9, Some(0), "done")];
        assert_eq!(
            display_item(Some(&snapshot), Some(11)).map(|item| item.detection_id),
            Some(11),
            "a pinned worker car shows while it is read"
        );
        assert_eq!(
            display_item(Some(&snapshot), Some(9)).map(|item| item.detection_id),
            Some(9),
            "a finished car still shows"
        );
        assert_eq!(
            display_item(Some(&snapshot), Some(99)).map(|item| item.detection_id),
            Some(10),
            "a stale pick falls back to the narrated car"
        );
    }

    #[test]
    fn nothing_to_show_stays_empty_instead_of_crashing() {
        assert_eq!(display_path(None), "");
        assert_eq!(display_path(Some(&IdentifyItem::default())), "");
        assert_eq!(display_item(None, None), None);
        assert_eq!(
            display_item(
                Some(&IdentifyLive {
                    current: None,
                    recent: Vec::new(),
                    ..Default::default()
                }),
                Some(42)
            ),
            None
        );
        assert_eq!(pretty_reply(None), "");
        assert_eq!(pretty_reply(Some(&Value::Null)), "");
        assert_eq!(rate_label(0.0, 1000.0, &VEHICLES), "");
        assert_eq!(rate_label(12.0, 0.0, &VEHICLES), "");
    }

    #[test]
    fn the_stage_prefers_the_crop_then_the_preview_then_the_thumb() {
        let item = IdentifyItem {
            crop_path: Some("crop.jpg".into()),
            preview_path: Some("preview.jpg".into()),
            thumb_path: Some("thumb.jpg".into()),
            path: "raw.cr3".into(),
            ..Default::default()
        };
        assert_eq!(display_path(Some(&item)), "crop.jpg");
        assert_eq!(
            display_path(Some(&IdentifyItem {
                crop_path: None,
                ..item.clone()
            })),
            "preview.jpg"
        );
        assert_eq!(
            display_path(Some(&IdentifyItem {
                crop_path: None,
                preview_path: None,
                ..item.clone()
            })),
            "thumb.jpg"
        );
        assert_eq!(
            display_path(Some(&IdentifyItem {
                crop_path: None,
                preview_path: None,
                thumb_path: None,
                ..item.clone()
            })),
            "raw.cr3"
        );
        assert_eq!(
            display_path(Some(&IdentifyItem {
                crop_path: Some(String::new()),
                preview_path: Some("preview.jpg".into()),
                ..item
            })),
            "preview.jpg"
        );
    }

    #[test]
    fn percent_helpers_clamp_to_0_100_and_never_print_nan() {
        assert_eq!(progress_percent(12.0, 1090.0), 1);
        assert_eq!(progress_percent(545.0, 1090.0), 50);
        assert_eq!(progress_percent(1090.0, 1090.0), 100);
        assert_eq!(progress_percent(2000.0, 1090.0), 100);
        assert_eq!(progress_percent(-5.0, 100.0), 0);
        assert_eq!(progress_percent(1.0, 0.0), 0);
        assert_eq!(progress_percent(f64::NAN, f64::NAN), 0);
        assert_eq!(confidence_percent(Some(0.95)), Some(95));
        assert_eq!(confidence_percent(Some(1.2)), Some(100));
        assert_eq!(confidence_percent(Some(-0.2)), Some(0));
        assert_eq!(confidence_percent(None), None);
    }

    #[test]
    fn confidence_tone_crosses_at_0_8_and_0_5() {
        assert_eq!(confidence_tone(Some(0.95)), "good");
        assert_eq!(confidence_tone(Some(0.8)), "good");
        assert_eq!(confidence_tone(Some(0.79)), "warn");
        assert_eq!(confidence_tone(Some(0.5)), "warn");
        assert_eq!(confidence_tone(Some(0.49)), "bad");
        assert_eq!(confidence_tone(Some(0.0)), "bad");
        assert_eq!(confidence_tone(None), "none");
    }

    #[test]
    fn the_model_reply_prints_as_pretty_json_null_safe() {
        assert_eq!(
            pretty_reply(Some(&json!({"number": "96", "make": "Toyota"}))),
            "{\n  \"number\": \"96\",\n  \"make\": \"Toyota\"\n}"
        );
        assert_eq!(
            pretty_reply(Some(&json!("{\"number\":\"96\"}"))),
            "{\n  \"number\": \"96\"\n}"
        );
        assert_eq!(pretty_reply(Some(&json!("not json"))), "not json");
        assert_eq!(pretty_reply(None), "");
    }

    #[test]
    fn the_source_chip_says_where_the_number_came_from() {
        assert_eq!(source_label(Some("vlm")), "VLM");
        assert_eq!(source_label(Some("ocr+entry")), "OCR+entry");
        assert_eq!(source_label(Some("entry")), "entry");
        assert_eq!(source_label(Some("")), "");
        assert_eq!(source_label(None), "");
    }

    #[test]
    fn action_tags_read_as_words_and_an_unknown_tag_passes_through() {
        assert_eq!(action_label(Some("airborne")), "Airborne");
        assert_eq!(action_label(Some("tyre_smoke")), "Tyre smoke");
        assert_eq!(action_label(Some("wheel_lift")), "Wheel lift");
        assert_eq!(action_label(Some("knee_down")), "Knee down");
        assert_eq!(action_label(Some("mystery")), "mystery");
        assert_eq!(action_label(None), "");
    }

    #[test]
    fn the_number_prints_with_one_hash_or_says_none_was_read() {
        assert_eq!(hash(Some("96")), "#96");
        assert_eq!(hash(Some("#96")), "#96", "no second hash");
        assert_eq!(hash(Some(" C151 ")), "#C151", "letters count, spaces go");
        assert_eq!(hash(Some("   ")), "No number");
        assert_eq!(hash(None), "No number");
    }

    #[test]
    fn the_strip_can_pin_a_finished_car_and_falls_back_to_the_live_one() {
        let snapshot = IdentifyLive {
            current: Some(IdentifyItem {
                detection_id: 55,
                number: Some("96".into()),
                ..Default::default()
            }),
            recent: vec![
                IdentifyItem {
                    detection_id: 54,
                    number: Some("5".into()),
                    ..Default::default()
                },
                IdentifyItem {
                    detection_id: 53,
                    number: Some("7".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert_eq!(
            display_item(Some(&snapshot), None).map(|item| item.detection_id),
            Some(55)
        );
        assert_eq!(
            display_item(Some(&snapshot), Some(54)).map(|item| item.detection_id),
            Some(54)
        );
        assert_eq!(
            display_item(Some(&snapshot), Some(999)).map(|item| item.detection_id),
            Some(55),
            "a stale pick falls back to the current car"
        );
        let finished = IdentifyLive {
            current: None,
            recent: snapshot.recent.clone(),
            ..Default::default()
        };
        assert_eq!(
            display_item(Some(&finished), None).map(|item| item.detection_id),
            Some(54),
            "before the first live car, the newest finished one shows"
        );
    }

    #[test]
    fn elapsed_and_rate_read_like_a_stopwatch_not_a_debug_dump() {
        assert_eq!(elapsed(Some(1234.0)), "1.2 s");
        assert_eq!(elapsed(Some(42000.0)), "42 s");
        assert_eq!(elapsed(Some(123456.0)), "2 min 03 s");
        assert_eq!(elapsed(Some(3723000.0)), "1 h 02 min");
        assert_eq!(elapsed(None), "");
        assert_eq!(elapsed(Some(-5.0)), "");
        assert_eq!(rate_label(12.0, 30000.0, &VEHICLES), "24 vehicles/min");
        assert_eq!(rate_label(1.0, 8000.0, &VEHICLES), "8.0 s/vehicle");
        assert_eq!(rate_label(0.0, 8000.0, &VEHICLES), "");
    }

    #[test]
    fn a_phase_reads_as_a_count_in_words_and_an_unknown_one_as_nothing() {
        let phase = |name: &str, done: i64, total: i64| IdentifyPhase {
            name: name.into(),
            done,
            total,
            state: "running".into(),
        };
        assert_eq!(
            phase_label(Some(&phase("ocr", 82, 499))),
            "Reading plates and numbers 82/499"
        );
        assert_eq!(
            phase_label(Some(&phase("peaks", 12, 214))),
            "Comparing bursts 12/214"
        );
        assert_eq!(
            phase_label(Some(&phase("moments", 3, 40))),
            "Judging moments 3/40"
        );
        assert_eq!(
            phase_label(Some(&phase("peaks", 0, 0))),
            "Comparing bursts",
            "before the first burst there is still a name"
        );
        assert_eq!(
            phase_label(Some(&IdentifyPhase {
                name: "nonsense".into(),
                total: 3,
                ..Default::default()
            })),
            ""
        );
        assert_eq!(phase_label(None), "");
    }

    #[test]
    fn the_decider_node_ignores_the_ocr_phase_and_ticks_only_when_the_moments_lane_has_finished() {
        let decider = || DeciderLive {
            state: "ready".into(),
            done: 5,
            busy: 0,
            current: None,
            recent: Vec::new(),
            ..Default::default()
        };
        let phase = |name: &str, done: i64, total: i64, state: &str| IdentifyPhase {
            name: name.into(),
            done,
            total,
            state: state.into(),
        };
        // OCR is not a decider phase: a waiting decider must not falsely pulse
        // active during OCR.
        let during_ocr = decider_step_node(
            Some(&DeciderLive {
                done: 0,
                ..decider()
            }),
            None,
            Some(&phase("ocr", 82, 499, "running")),
        )
        .expect("node");
        assert_eq!(during_ocr.state, "pending");
        assert_eq!(during_ocr.sub, "waiting");
        // Idle between frames, but the lane has not finished: no tick yet.
        let between = decider_step_node(
            Some(&decider()),
            None,
            Some(&phase("moments", 5, 5, "running")),
        )
        .expect("node");
        assert_eq!(between.state, "active");
        // The last car is read; the bursts still to be compared carry their own
        // count.
        let peaks = decider_step_node(
            Some(&decider()),
            None,
            Some(&phase("peaks", 12, 214, "running")),
        )
        .expect("node");
        assert_eq!(peaks.state, "active");
        assert_eq!(peaks.sub, "Comparing bursts 12/214");
        assert!(peaks.meta.contains("Comparing bursts 12/214"));
        // Only the phase's own terminal checks off.
        assert_eq!(
            decider_step_node(
                Some(&decider()),
                None,
                Some(&phase("peaks", 214, 214, "done"))
            )
            .expect("node")
            .state,
            "done"
        );
        // A run that stopped mid-phase leaves work undone: the node is pending,
        // not pulsing.
        let stopped = decider_step_node(
            Some(&decider()),
            None,
            Some(&phase("peaks", 12, 214, "stopped")),
        )
        .expect("node");
        assert_eq!(stopped.state, "pending");
        assert_eq!(
            stopped.sub, "Comparing bursts 12/214",
            "the remaining work stays visible"
        );
        // A cloud service names the node even while the local model is not
        // installed, and its tick waits too.
        let cloud = decider_step_node(
            Some(&DeciderLive {
                state: "not_installed".into(),
                ..decider()
            }),
            Some("jev-1.13 via OpenCode"),
            Some(&phase("peaks", 12, 214, "running")),
        )
        .expect("node");
        assert_eq!(
            (cloud.off, cloud.sub.as_str(), cloud.state),
            (false, "jev-1.13 via OpenCode", "active")
        );
        assert!(!cloud.title.to_lowercase().contains("not installed"));
        assert_eq!(
            decider_step_node(
                Some(&decider()),
                Some("jev-1.13 via OpenCode"),
                Some(&phase("peaks", 214, 214, "done"))
            )
            .expect("node")
            .state,
            "done"
        );
        // A serving node with no phase still ticks on its own frames, as before.
        assert_eq!(
            decider_step_node(Some(&decider()), Some("jev-1.13 via OpenCode"), None)
                .expect("node")
                .state,
            "done"
        );
        // Without a phase (an older engine) the old rule stands, so nothing
        // else changes.
        assert_eq!(
            decider_step_node(Some(&decider()), None, None)
                .expect("node")
                .state,
            "done"
        );
        assert_eq!(
            decider_step_node(
                Some(&DeciderLive {
                    done: 0,
                    ..decider()
                }),
                None,
                None
            )
            .expect("node")
            .state,
            "pending"
        );
        assert_eq!(decider_step_node(None, None, None), None);

        // The answer chip on a finished feed keeps its probability.
        let said = DeciderSaid {
            label: "yes".into(),
            p: 0.91,
            ..Default::default()
        };
        let answered = decider_step_node(
            Some(&DeciderLive {
                done: 30,
                avg_ms: Some(900.0),
                recent: vec![DeciderResult {
                    ms: 900.0,
                    says: vec![said],
                    ..Default::default()
                }],
                ..decider()
            }),
            None,
            None,
        )
        .expect("node");
        assert_eq!(answered.state, "done");
        assert!(answered.meta.contains("30 photos"));
        assert!(answered.meta.contains("yes 91%"));
    }
}
