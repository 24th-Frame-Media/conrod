//! What the run screens say about a stage the photographer has parked or
//! skipped, kept apart from the scan itself: a parked stage (`stage_pause`) and
//! a paused scan (`pause` / `resume_scan`) are two different holds with two
//! different Resume buttons.
//!
//! Port of `frontend/src/lib/stageState.mjs`.

use serde_json::Value;

use crate::album::album_setting;
use crate::i18n::t;
use crate::progress_words::{step_name, StepMode};
use crate::types::{Job, PipelineStage};

/// Plain names for the wire stage ids, for chips and buttons.
pub const STAGE_NAMES: [(&str, &str); 8] = [
    ("read", "Read"),
    ("detect", "Detect"),
    ("sharpness", "Sharpness"),
    ("group", "Group"),
    ("pick", "Pick"),
    ("identify:ocr", "OCR"),
    ("identify:decision", "Spotting moments"),
    ("identify:vision", "Vision"),
];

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

/// Stage ids currently parked by `stage_pause`. Sources, in order of trust:
///  - a stage in the run snapshot that says so: an explicit `parked: true` or
///    the status word `paused` that `Progress::pause_stage` already sends;
///  - the album's stored stage controls (`native_stage_pause`), which the app
///    re-reads after every stage command.
///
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
