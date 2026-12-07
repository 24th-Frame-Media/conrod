//! What the run screens say about a stage the photographer has parked or
//! skipped, kept apart from the scan itself.
//!
//! A parked stage (`stage_pause`) and a paused scan (`pause` / `resume_scan`)
//! are two different holds with two different Resume buttons. The engine marks
//! the parent task paused when a stage parks (a parked Decision stage pauses
//! "Judging moments"), so the task list alone cannot tell them apart; the stage
//! controls can.
//!
//! Port of `frontend/src/lib/stageState.mjs`.

use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

use crate::album::album_setting;
use crate::i18n::{t, tn};
use crate::progress_words::{step_name, StepMode};
use crate::types::{Job, PipelineStage, Task};

/// Plain names for the wire stage ids, for chips and buttons.
pub const STAGE_NAMES: [(&str, &str); 9] = [
    ("read", "Read"),
    ("detect", "Detect"),
    ("sharpness", "Sharpness"),
    ("faces", "Faces"),
    ("group", "Group"),
    ("pick", "Pick"),
    ("identify:ocr", "OCR"),
    ("identify:decision", "Spotting moments"),
    ("identify:vision", "Vision"),
];

/// The three identify sub-stages.
pub const IDENTIFY_STAGE_IDS: [&str; 3] = ["identify:ocr", "identify:decision", "identify:vision"];

/// The cull stages: parking one holds the scan itself (engine `CULL_STAGES`).
const CULL_STAGE_IDS: [&str; 4] = ["read", "detect", "sharpness", "faces"];

/// The plain name of a wire stage id; an unknown id keeps itself.
pub fn stage_name(id: Option<&str>) -> String {
    let id = id.unwrap_or("");
    let known = STAGE_NAMES
        .iter()
        .find(|(key, _)| *key == id)
        .map(|(_, name)| *name)
        .unwrap_or(id);
    t(known, None, None)
}

fn id_list(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

fn uniq(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in list {
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out
}

/// The task a parked stage marks paused: its label, so the screen can tell it
/// from a scan pause.
fn stage_task(id: &str) -> Option<&'static Regex> {
    static JUDGING: OnceLock<Regex> = OnceLock::new();
    match id {
        "identify:decision" => Some(
            JUDGING
                .get_or_init(|| Regex::new(r"(?i)^Judging\b").expect("judging pattern compiles")),
        ),
        _ => None,
    }
}

/// Stage ids currently parked by `stage_pause`. Sources, in order of trust:
///  - a stage in the run snapshot that says so: an explicit `parked: true` or
///    the status word `paused` that `Progress::pause_stage` already sends;
///  - the album's stored stage controls (`native_stage_pause`), which the app
///    re-reads after every stage command.
/// Only meaningful while a run is active; the caller passes `active`.
pub fn parked_stage_ids(
    stages: Option<&[PipelineStage]>,
    album: Option<&Job>,
    active: bool,
) -> Vec<String> {
    if !active {
        return Vec::new();
    }
    let mut found: Vec<String> = stages
        .unwrap_or(&[])
        .iter()
        .filter(|stage| {
            stage.parked == Some(true)
                || stage
                    .status
                    .as_deref()
                    .or(stage.state.as_deref())
                    .map(|word| word.to_lowercase() == "paused")
                    .unwrap_or(false)
        })
        .map(|stage| stage.id.clone())
        .collect();
    found.extend(id_list(
        album_setting(album, "native_stage_pause", None).as_ref(),
    ));
    uniq(found)
}

/// Is the scan itself paused (the Pause button), as opposed to a stage that
/// parked? A paused task counts unless it belongs to a parked stage: a parked
/// Decision pauses "Judging moments", a parked cull stage holds the scan, and a
/// task the engine flags as stage-parked is never the scan's. `Identifying…`
/// tasks are the identify run's own pause, not the scan's.
pub fn scan_paused_from(tasks: Option<&[Task]>, parked: Option<&[String]>) -> bool {
    let parked = parked.unwrap_or(&[]);
    if parked
        .iter()
        .any(|id| CULL_STAGE_IDS.contains(&id.as_str()))
    {
        return false;
    }
    let owned: Vec<&Regex> = parked.iter().filter_map(|id| stage_task(id)).collect();
    tasks.unwrap_or(&[]).iter().any(|task| {
        if task.state != "paused" {
            return false;
        }
        if task.label.starts_with("Identifying") {
            return false;
        }
        if task.parked == Some(true) || task.stage_parked == Some(true) {
            return false;
        }
        !owned.iter().any(|pattern| pattern.is_match(&task.label))
    })
}

/// Parked stages in a plain sentence: "Decision is paused", "OCR and Vision are
/// paused".
pub fn parked_sentence(parked: Option<&[String]>) -> String {
    let names: Vec<String> = parked
        .unwrap_or(&[])
        .iter()
        .map(|id| stage_name(Some(id)))
        .collect();
    if names.is_empty() {
        return String::new();
    }
    let list = if names.len() > 1 {
        format!(
            "{} and {}",
            names[..names.len() - 1].join(", "),
            names[names.len() - 1]
        )
    } else {
        names[0].clone()
    };
    t(
        "{stages} {paused}",
        Some(&[
            ("stages", list),
            (
                "paused",
                tn("is paused", "are paused", names.len() as f64, None, None),
            ),
        ]),
        None,
    )
}

/// Stages the photographer skipped that still apply to later runs. The skip is
/// stored on the album (`native_stage_skip`) and read by every later identify,
/// so a header Skip is not a one-run action.
pub fn skipped_stage_ids(album: Option<&Job>) -> Vec<String> {
    uniq(id_list(
        album_setting(album, "native_stage_skip", None).as_ref(),
    ))
}

/// The chip a skipped stage shows, with the consequence that it persists.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkippedChip {
    pub id: String,
    pub name: String,
    pub label: String,
    pub note: String,
    pub undo: String,
}

pub fn skipped_chip(id: &str) -> SkippedChip {
    let name = stage_name(Some(id));
    SkippedChip {
        id: id.to_string(),
        name: name.clone(),
        label: t("{stage} skipped", Some(&[("stage", name.clone())]), None),
        note: t(
            "Skipped for this album: later runs skip {stage} too until you undo it.",
            Some(&[("stage", name.clone())]),
            None,
        ),
        undo: t("Undo skip {stage}", Some(&[("stage", name)]), None),
    }
}

/// What the header Skip button promises: it persists.
pub fn skip_header_note(id: &str, consequence: &str) -> String {
    let name = stage_name(Some(id));
    let tail = t(
        "It stays skipped on later runs of this album until you undo it.",
        None,
        None,
    );
    [
        consequence.to_string(),
        t(
            "{stage} will be skipped. {tail}",
            Some(&[("stage", name), ("tail", tail)]),
            None,
        ),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" ")
}

/// The Skip button's own text: "{action} {stage}", never glued together.
pub fn skip_button_label(label: &str) -> String {
    format!("{} {label}", t("Skip", None, None))
}

/// Continue's button names the stage it will actually do first.
pub fn continue_reading_label(stage: Option<&str>) -> String {
    match stage.filter(|stage| !stage.is_empty()) {
        Some(stage) => t(
            "Continue reading · {stage}",
            Some(&[("stage", step_name(Some(stage), StepMode::Import))]),
            None,
        ),
        None => t("Continue reading", None, None),
    }
}
