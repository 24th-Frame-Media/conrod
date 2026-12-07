//! Pure view model for a grouped pipeline run: the nodes, status words,
//! per-stage controls, VRAM fit view and type suggestion the Scan screen draws.
//!
//! Port of `frontend/src/lib/surface.mjs`, rewritten against the engine's policy
//! table: the shoot types, their labels and subject words come from
//! `conrod_core`, never from a generated JSON copy.

use serde_json::Value;

use crate::i18n::{t, tn, tx};
use crate::settings::normalize_identify_order;
use crate::subjects::{self, SubjectWords};
use crate::types::{PipelineStage, Settings};

/// One Identify substage.
pub struct Substage {
    pub id: &'static str,
    pub key: &'static str,
    pub label: &'static str,
    pub name: &'static str,
    /// The resolved setting that determines whether the step is on for this album.
    pub settings_key: &'static str,
    pub purpose: &'static str,
}

/// Identify substage wire ids in flow order.
pub static IDENTIFY_SUBSTAGES: [Substage; 3] = [
    Substage {
        id: "identify:ocr",
        key: "ocr",
        label: "OCR",
        name: "OCR",
        settings_key: "identify_ocr",
        purpose: "Reads plates, numbers and visible text",
    },
    Substage {
        id: "identify:decision",
        key: "decision",
        label: "Spotting moments",
        name: "Spotting moments",
        settings_key: "identify_decision",
        purpose: "Judges moments and suggests the shoot type",
    },
    Substage {
        id: "identify:vision",
        key: "vision",
        label: "Vision",
        name: "Vision",
        settings_key: "use_vlm",
        purpose: "Reads each subject with the vision model",
    },
];

fn substage(id: &str) -> Option<&'static Substage> {
    IDENTIFY_SUBSTAGES.iter().find(|def| def.id == id)
}

fn substage_key(key: &str) -> Option<&'static Substage> {
    IDENTIFY_SUBSTAGES.iter().find(|def| def.key == key)
}

/// The grouped-run stages in flow order, followed by the finish node. The three
/// identify stages sit in the album's `identify_order`; everything around them
/// is fixed.
pub fn flow_order(identify_order: Option<&Value>) -> Vec<String> {
    let mut order: Vec<String> = ["read", "detect", "sharpness", "faces"]
        .iter()
        .map(|id| id.to_string())
        .collect();
    order.extend(
        normalize_identify_order(identify_order)
            .into_iter()
            .map(|key| format!("identify:{key}")),
    );
    order.extend(["group", "pick", "done"].iter().map(|id| id.to_string()));
    order
}

/// The default flow: sequential OCR, Decision, Vision.
pub fn flow_order_default() -> Vec<String> {
    flow_order(None)
}

fn plain_label(id: &str) -> Option<&'static str> {
    match id {
        "read" => Some(tx("Read")),
        "detect" => Some(tx("Detect")),
        "sharpness" => Some(tx("Sharpness")),
        "faces" => Some(tx("Faces")),
        "group" => Some(tx("Group")),
        "pick" => Some(tx("Pick")),
        _ => None,
    }
}

fn plain_purpose(id: &str) -> Option<&'static str> {
    match id {
        "read" => Some(tx("Opens each RAW")),
        "faces" => Some(tx("Finds faces and closed eyes")),
        "group" => Some(tx("Groups frames of one moment")),
        "pick" => Some(tx("Suggests one keeper per burst")),
        _ => None,
    }
}

/// Canonical status vocabulary for a stage node.
pub static STAGE_WORDS: [&str; 6] = ["pending", "running", "paused", "skipped", "done", "failed"];

fn stage_word_label(state: &str) -> String {
    match state {
        "pending" => t("Pending", None, None),
        "running" => t("Running", None, None),
        "paused" => t("Paused", None, None),
        "skipped" => t("Skipped", None, None),
        "done" => t("Done", None, None),
        "failed" => t("Failed", None, None),
        _ => state.to_string(),
    }
}

/// Per-stage engine commands, invoked as `{ action, args: { jobId, stage } }`.
pub fn control_action(action: &str) -> Option<&'static str> {
    match action {
        "pause" => Some("stage_pause"),
        "skip" => Some("stage_skip"),
        "rerun" => Some("stage_rerun"),
        _ => None,
    }
}

/// One control's exact wire call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ControlArgs {
    pub job_id: Option<i64>,
    pub stage: Option<String>,
    pub paused: Option<bool>,
}

/// One control's exact wire call. `stage` is the wire id (e.g. `identify:vision`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlSpec {
    pub action: Option<&'static str>,
    pub args: ControlArgs,
}

pub fn control_spec(action: &str, job_id: Option<i64>, stage: &str) -> ControlSpec {
    ControlSpec {
        action: control_action(action),
        args: ControlArgs {
            job_id,
            stage: Some(stage.to_string()),
            paused: None,
        },
    }
}

/// Sentence case for an engine label that arrives in capitals; acronyms (OCR)
/// stay as they are.
fn sentence(text: &str) -> String {
    let upper = text.to_uppercase() == text && text.chars().count() > 3;
    if !upper {
        return text.to_string();
    }
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first, chars.as_str().to_lowercase()),
        None => String::new(),
    }
}

fn clamp01(value: f64) -> f64 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn counted(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    crate::i18n::fmt_number(value.max(0.0).round())
}

fn two(index: usize) -> String {
    format!("{:02}", index + 1)
}

/// Whether the stage is switched off for the run at all (no workers and no
/// counters). This is the one part of `scan.mjs`'s `stageStatus` the surface
/// needs.
fn stage_off(stage: Option<&PipelineStage>) -> bool {
    match stage {
        Some(stage) => stage.workers_total == 0 && stage.total == 0 && stage.done == 0,
        None => false,
    }
}

/// A plain reason for a stage that failed, or `''` when the stage is fine.
///
/// Reads both the current `status`/`error` wire shape and legacy
/// `state`/`failed`/`reason` fields.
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
        let reason = stage
            .reason
            .as_deref()
            .or(stage.error.as_deref())
            .unwrap_or("")
            .trim();
        if reason.is_empty() {
            return t("This step stopped. The activity list says why.", None, None);
        }
        return reason.to_string();
    }
    String::new()
}

/// Canonical status word for a stage. The engine's explicit `status` wins;
/// legacy payloads fall back to their counters and worker counts.
pub fn stage_word(stage: Option<&PipelineStage>, paused: bool) -> &'static str {
    let Some(stage) = stage else {
        return "pending";
    };
    let raw = stage
        .status
        .as_deref()
        .or(stage.state.as_deref())
        .unwrap_or("")
        .to_lowercase();
    // A stage the engine says is parked reads paused until it is resumed.
    if stage.parked == Some(true) && raw != "done" && raw != "skipped" && raw != "failed" {
        return "paused";
    }
    if let Some(word) = STAGE_WORDS.iter().find(|word| **word == raw) {
        return word;
    }
    if !stage_failure_reason(Some(stage)).is_empty() {
        return "failed";
    }
    if raw == "off" {
        return "skipped";
    }
    let total = stage.total;
    let done = stage.done;
    let busy = stage.workers_busy;
    let workers = stage.workers_total;
    if workers == 0 && total == 0 && done == 0 {
        return "pending";
    }
    if total > 0 && done >= total && busy == 0 {
        return "done";
    }
    if busy > 0 || done > 0 {
        return if paused { "paused" } else { "running" };
    }
    "pending"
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

/// The node box's CSS-shaped state.
fn state_for_word(word: &str, off: bool) -> &'static str {
    if off {
        return "off";
    }
    match word {
        "running" => "active",
        "pending" => "pending",
        "paused" => "paused",
        "skipped" => "skipped",
        "done" => "done",
        "failed" => "failed",
        _ => "pending",
    }
}

fn setting_bool(settings: Option<&Settings>, key: &str, fallback: bool) -> bool {
    settings
        .and_then(|settings| settings.get(key))
        .map(|value| !value.is_null() && value != &Value::Bool(false))
        .unwrap_or(fallback)
}

fn enabled_services(settings: Option<&Settings>, key: &str) -> Vec<Value> {
    match settings.and_then(|settings| settings.get(key)) {
        Some(Value::Array(items)) => items
            .iter()
            .filter(|item| item.get("enabled").and_then(Value::as_bool) != Some(false))
            .cloned()
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether a stage is enabled for this album from its resolved settings.
pub fn stage_enabled(key: &str, settings: Option<&Settings>) -> bool {
    match key {
        "ocr" => {
            setting_bool(settings, "identify_ocr", true)
                && (setting_bool(settings, "read_plates", false)
                    || setting_bool(settings, "read_numbers", false)
                    || setting_bool(settings, "read_text", false))
        }
        "decision" => {
            let moments_detect = settings
                .and_then(|settings| settings.get("moments_detect"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            setting_bool(settings, "identify_decision", true)
                && moments_detect
                && (setting_bool(settings, "use_decider", false)
                    || settings
                        .and_then(|settings| settings.get("moments_backend"))
                        .and_then(Value::as_str)
                        == Some("decider")
                    || !enabled_services(settings, "moments_services").is_empty())
        }
        "vision" => setting_bool(settings, "use_vlm", false),
        _ => true,
    }
}

/// Plain reason shown on a disabled step.
pub fn off_reason(key: &str) -> String {
    let name = substage_key(key).map(|def| def.name).unwrap_or("This step");
    t(
        "{step} is off for this album",
        Some(&[("step", t(name, None, None))]),
        None,
    )
}

/// Shortcut metadata pointing to where a disabled step can be enabled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OffShortcut {
    pub label: String,
    pub target: &'static str,
    pub settings_key: String,
    pub settings_tab: &'static str,
    pub section: &'static str,
}

pub fn off_shortcut(key: &str) -> OffShortcut {
    OffShortcut {
        label: t("Enable in Manage shoot", None, None),
        target: "manage-shoot",
        settings_key: substage_key(key)
            .map(|def| def.settings_key.to_string())
            .unwrap_or_else(|| key.to_string()),
        settings_tab: "identification",
        section: "identify-steps",
    }
}

/// Plain one-line consequence of skipping a step, shown before confirming.
pub fn skip_consequence(key: &str, subject: &SubjectWords, remaining: f64) -> String {
    let left = counted(remaining);
    match key {
        "ocr" => t(
            "Skipping OCR: the vision model reads the numbers on its own. {count} {subjects} still to read.",
            Some(&[
                ("count", left),
                ("subjects", t(subject.many, None, None)),
            ]),
            None,
        ),
        "decision" => t(
            "Skipping Spotting moments: no shoot-type suggestion and no burst peaks. Ranking stays as it is, and a mixed album keeps its stored type.",
            None,
            None,
        ),
        "vision" => t(
            "Skipping Vision: no make/model reads for {count} {subjects}. OCR and Decision results stay as they are.",
            Some(&[
                ("count", left),
                ("subjects", t(subject.many, None, None)),
            ]),
            None,
        ),
        _ => t("Skipping this step: its work will not run.", None, None),
    }
}

/// One stage control: its wire call, whether it is available, its label and,
/// for Skip, the consequence shown before confirming.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Control {
    pub action: Option<&'static str>,
    pub args: ControlArgs,
    pub available: bool,
    pub label: String,
    pub consequence: Option<String>,
}

/// The three controls of a stage node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Controls {
    pub pause: Control,
    pub skip: Control,
    pub rerun: Control,
}

fn control_specs(
    stage_id: &str,
    job_id: Option<i64>,
    word: &str,
    off: bool,
    consequence: String,
    skippable: bool,
    rerunnable: bool,
) -> Controls {
    let mk = |action: &str, available: bool, label: String, paused: Option<bool>| -> Control {
        let mut spec = control_spec(action, job_id, stage_id);
        spec.args.paused = paused;
        Control {
            action: spec.action,
            args: spec.args,
            available: available && !off,
            label,
            consequence: None,
        }
    };
    let is_paused = word == "paused";
    let pause = if is_paused {
        mk("pause", true, t("Resume", None, None), Some(false))
    } else {
        let running = word == "running";
        mk(
            "pause",
            running,
            t("Pause", None, None),
            running.then_some(true),
        )
    };
    let mut skip = mk(
        "skip",
        skippable && word != "skipped" && word != "done" && word != "failed",
        t("Skip", None, None),
        None,
    );
    skip.consequence = Some(consequence);
    let rerun = mk(
        "rerun",
        rerunnable && (word == "done" || word == "skipped" || word == "failed"),
        t("Run again", None, None),
        None,
    );
    Controls { pause, skip, rerun }
}

// ---- VRAM fit and local-model concurrency ----

const GIG: f64 = 1073741824.0;

fn gb(bytes: f64) -> Option<String> {
    (bytes > 0.0).then(|| format!("{:.1} GB", bytes / GIG))
}

fn finite(value: Option<&Value>) -> f64 {
    value
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .unwrap_or(0.0)
}

/// The measured model sizes the engine reports.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VramNumbers {
    pub card: Option<String>,
    pub decision: Option<String>,
    pub vision: Option<String>,
    pub sum: Option<String>,
}

/// `identifyVram` normalised for the page.
#[derive(Debug, Clone, PartialEq)]
pub struct VramView {
    pub present: bool,
    pub card_bytes: f64,
    pub decision_bytes: f64,
    pub vision_bytes: f64,
    pub fits_both: bool,
    pub mode: &'static str,
    pub numbers: VramNumbers,
    pub show_warning: bool,
    pub warning: String,
    pub serial_explanation: String,
}

/// Normalise `identifyVram: { cardBytes, decisionBytes, visionBytes, fitsBoth,
/// mode }`. When `fitsBoth` is false, forces serial mode and surfaces a warning
/// with the measured sizes.
pub fn vram_view(identify_vram: Option<&Value>) -> VramView {
    let v = identify_vram.unwrap_or(&Value::Null);
    let card_bytes = finite(v.get("cardBytes"));
    let decision_bytes = finite(v.get("decisionBytes"));
    let vision_bytes = finite(v.get("visionBytes"));
    let reported = match v.get("fitsBoth").and_then(Value::as_bool) {
        Some(reported) => reported,
        None => {
            if card_bytes > 0.0 {
                decision_bytes + vision_bytes <= card_bytes
            } else {
                true
            }
        }
    };
    let fits_both = reported;
    // Only-one-fits always engages the serial fallback, whatever the preference.
    let mode = if !fits_both {
        "serial"
    } else if v.get("mode").and_then(Value::as_str) == Some("serial") {
        "serial"
    } else {
        "concurrent"
    };
    let numbers = VramNumbers {
        card: gb(card_bytes),
        decision: gb(decision_bytes),
        vision: gb(vision_bytes),
        sum: gb(decision_bytes + vision_bytes),
    };
    let show_warning = !fits_both && identify_vram.is_some();
    let warning = if fits_both {
        String::new()
    } else if let (Some(decision), Some(vision), Some(card)) = (
        numbers.decision.clone(),
        numbers.vision.clone(),
        numbers.card.clone(),
    ) {
        t(
            "This PC can hold one model at a time: Decision {decision} + Vision {vision} > {card}.",
            Some(&[("decision", decision), ("vision", vision), ("card", card)]),
            None,
        )
    } else {
        t(
            "This PC can only hold one of the two models at a time.",
            None,
            None,
        )
    };
    VramView {
        present: identify_vram.is_some(),
        card_bytes,
        decision_bytes,
        vision_bytes,
        fits_both,
        mode,
        numbers,
        show_warning,
        warning,
        serial_explanation: t(
            "Conrod finishes every frame with the first model before loading the second.",
            None,
            None,
        ),
    }
}

fn setting_str(settings: Option<&Settings>, key: &str) -> Option<String> {
    settings
        .and_then(|settings| settings.get(key))
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn is_cloud(provider: Option<&str>) -> bool {
    let provider = provider.unwrap_or("").to_lowercase();
    [
        "opencode",
        "openrouter",
        "gemini",
        "anthropic",
        "openai",
        "google",
    ]
    .iter()
    .any(|cloud| provider.starts_with(cloud))
}

fn is_local(provider: Option<&str>) -> bool {
    let provider = provider.unwrap_or("").to_lowercase();
    ["ollama", "in_process", "local", "builtin"]
        .iter()
        .any(|local| provider.starts_with(local))
}

fn is_loopback(host: Option<&str>) -> bool {
    let host = host.unwrap_or("").trim();
    if host.is_empty() {
        return true;
    }
    let bare = host
        .strip_prefix("http://")
        .or_else(|| host.strip_prefix("https://"))
        .unwrap_or(host);
    let name_end = bare
        .find(|ch: char| ch == '/' || ch == ':')
        .unwrap_or(bare.len());
    let name = &bare[..name_end];
    name == "localhost" || name == "::1" || name == "[::1]" || name.starts_with("127.")
}

/// Whether the decision and vision models both run locally.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModelsLocal {
    pub decision_local: bool,
    pub vision_local: bool,
    pub both_local: bool,
}

/// Whether the decision and vision models both run locally. Only an explicit
/// local signal counts, so the preference stays hidden unless both are local.
pub fn models_local(settings: Option<&Settings>, identify_vram: Option<&Value>) -> ModelsLocal {
    let moment_services = enabled_services(settings, "moments_services");
    let vision_services = enabled_services(settings, "vlm_services");
    let has_vlm_services = match settings.and_then(|settings| settings.get("vlm_services")) {
        Some(Value::Array(items)) => !items.is_empty(),
        _ => false,
    };

    // 'auto' is the Rust default transport and MUST NOT mark decision as cloud
    // when use_decider is true or a local moment service is enabled.
    let transport = setting_str(settings, "moments_transport");
    let decision_cloud_only = matches!(transport.as_deref(), Some("openrouter") | Some("opencode"))
        || (!moment_services.is_empty()
            && moment_services
                .iter()
                .all(|moment| is_cloud(moment.get("provider").and_then(Value::as_str)))
            && !setting_bool(settings, "use_decider", false));
    let decision_local_signal = setting_bool(settings, "use_decider", false)
        || transport.as_deref() == Some("in_process")
        || moment_services
            .iter()
            .any(|moment| is_local(moment.get("provider").and_then(Value::as_str)));
    let mut decision_local =
        stage_enabled("decision", settings) && !decision_cloud_only && decision_local_signal;

    let (mut vision_local, vision_cloud_only, vision_configured) = if has_vlm_services {
        (
            stage_enabled("vision", settings)
                && vision_services.iter().any(|service| {
                    is_local(service.get("provider").and_then(Value::as_str))
                        && is_loopback(service.get("host").and_then(Value::as_str))
                }),
            !vision_services.is_empty()
                && vision_services.iter().all(|service| {
                    is_cloud(service.get("provider").and_then(Value::as_str))
                        || (is_local(service.get("provider").and_then(Value::as_str))
                            && !is_loopback(service.get("host").and_then(Value::as_str)))
                }),
            !vision_services.is_empty(),
        )
    } else {
        let provider = setting_str(settings, "vlm_provider");
        (
            stage_enabled("vision", settings)
                && is_local(provider.as_deref())
                && is_loopback(setting_str(settings, "vlm_host").as_deref()),
            is_cloud(provider.as_deref())
                || (is_local(provider.as_deref())
                    && !is_loopback(setting_str(settings, "vlm_host").as_deref())),
            provider
                .as_deref()
                .map(|provider| !provider.is_empty())
                .unwrap_or(false),
        )
    };

    if let Some(vram) = identify_vram {
        if finite(vram.get("decisionBytes")) > 0.0 && finite(vram.get("visionBytes")) > 0.0 {
            if stage_enabled("decision", settings)
                && !decision_cloud_only
                && (decision_local_signal || transport.is_none())
            {
                decision_local = true;
            }
            if stage_enabled("vision", settings) && !vision_cloud_only && vision_configured {
                vision_local = true;
            }
        }
    }

    ModelsLocal {
        decision_local,
        vision_local,
        both_local: decision_local && vision_local,
    }
}

/// Worker seats per model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConcurrencySeats {
    pub vision: i64,
    pub decision: i64,
    pub vision_key: &'static str,
    pub decision_key: &'static str,
}

/// The concurrency preference, shown only when both models run locally.
#[derive(Debug, Clone, PartialEq)]
pub struct ConcurrencyView {
    pub vram: VramView,
    pub decision_local: bool,
    pub vision_local: bool,
    pub both_local: bool,
    pub seats: ConcurrencySeats,
    pub visible: bool,
    pub mode: &'static str,
    pub explanation: String,
}

fn seat_count(settings: Option<&Settings>, key: &str, fallback: i64) -> i64 {
    let raw = finite(settings.and_then(|settings| settings.get(key)));
    if raw == 0.0 {
        fallback
    } else {
        (raw.round() as i64).max(1)
    }
}

pub fn concurrency_view(
    identify_vram: Option<&Value>,
    settings: Option<&Settings>,
) -> ConcurrencyView {
    let vram = vram_view(identify_vram);
    let local = models_local(settings, identify_vram);
    let seats = ConcurrencySeats {
        vision: seat_count(settings, "identify_vision_workers", 2),
        decision: seat_count(settings, "identify_decision_workers", 1),
        vision_key: "identify_vision_workers",
        decision_key: "identify_decision_workers",
    };
    let mode = if vram.fits_both { vram.mode } else { "serial" };
    let explanation = if !vram.fits_both {
        vram.serial_explanation.clone()
    } else if mode == "serial" {
        t(
            "Stages stay in order: Decision finishes before Vision loads.",
            None,
            None,
        )
    } else {
        t(
            "Both models fit. The seat preference sets how many workers each stage uses; the stages still run in order.",
            None,
            None,
        )
    };
    ConcurrencyView {
        visible: local.both_local,
        vram,
        decision_local: local.decision_local,
        vision_local: local.vision_local,
        both_local: local.both_local,
        seats,
        mode,
        explanation,
    }
}

// ---- Shoot type suggestion ----

/// The engine's `shoot_type_suggested` and confidence on an album.
#[derive(Debug, Clone, PartialEq)]
pub struct TypeSuggestion {
    pub is_auto: bool,
    pub shown: bool,
    pub type_: Option<String>,
    pub type_label: String,
    pub confidence: f64,
    pub confidence_pct: i64,
    pub accepted: bool,
    pub can_accept: bool,
    pub note: String,
}

fn title_case(text: &str) -> String {
    text.split(['-', '_'])
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// View model for the engine's `shoot_type_suggested` and confidence on an album.
pub fn type_suggestion_view(album: Option<&Value>, settings: Option<&Settings>) -> TypeSuggestion {
    let album_profile = album
        .and_then(|album| album.get("scan_profile"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let profile = album_profile
        .or_else(|| setting_str(settings, "scan_profile"))
        .unwrap_or_default();
    let is_auto = profile == "auto";
    let type_ = album
        .and_then(|album| album.get("shoot_type_suggested"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let confidence = finite(album.and_then(|album| album.get("shoot_type_confidence")));
    let accepted = album
        .and_then(|album| album.get("shoot_type_accepted"))
        .and_then(Value::as_str)
        .map(|accepted| !accepted.is_empty())
        .unwrap_or(false);
    let shown = is_auto && type_.is_some() && !accepted;
    let type_label = match type_.as_deref() {
        Some(id) => match conrod_core::profile::ShootPreset::from_name(id) {
            Some(preset) => preset.label().to_string(),
            None => title_case(id),
        },
        None => String::new(),
    };
    TypeSuggestion {
        is_auto,
        shown,
        type_: type_.clone(),
        type_label,
        confidence,
        confidence_pct: (clamp01(confidence) * 100.0).round() as i64,
        accepted,
        can_accept: shown && type_.is_some(),
        note: tx("Your chosen shoot type always wins. Accepting only changes the vision reads that have not run yet; nothing already finished is re-run.").to_string(),
    }
}

/// One Manage shoot stage toggle.
#[derive(Debug, PartialEq, Eq)]
pub struct StageToggle {
    pub key: &'static str,
    pub settings_key: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
}

pub static STAGE_TOGGLES: [StageToggle; 3] = [
    StageToggle {
        key: "ocr",
        settings_key: "identify_ocr",
        label: "Read plates, numbers and text (OCR)",
        hint: "A separate first pass. When it is off, the vision model reads numbers on its own.",
    },
    StageToggle {
        key: "decision",
        settings_key: "identify_decision",
        label: "Judge moments with the decision model",
        hint: "Asks what matters in this shoot, suggests a shoot type for mixed albums, and compares each burst for its peak.",
    },
    StageToggle {
        key: "vision",
        settings_key: "use_vlm",
        label: "Read each subject with the vision model",
        hint: "Reads make, model, colour and team. Off keeps the OCR and Decision results.",
    },
];

// ---- The whole surface ----

fn plain_purpose_for(id: &str, subject: &SubjectWords) -> Option<String> {
    if id == "detect" {
        if subject.many == "people" {
            return Some(t("Person detector", None, None));
        }
        if subject.many == "subjects" {
            return Some(t("Finds the shoot's subjects", None, None));
        }
        return Some(t(
            "{subjects} and people detector",
            Some(&[("subjects", t(subject.title, None, None))]),
            None,
        ));
    }
    if id == "sharpness" {
        return Some(t(
            "Checks the main {subject} is in focus",
            Some(&[("subject", t(subject.one, None, None))]),
            None,
        ));
    }
    plain_purpose(id).map(|purpose| t(purpose, None, None))
}

fn off_reason_for_plain(id: &str) -> String {
    if id == "faces" {
        return t("Faces are off for this album", None, None);
    }
    let label = plain_label(id)
        .map(|label| t(label, None, None))
        .unwrap_or_else(|| id.to_string());
    t(
        "{step} is off for this album",
        Some(&[("step", label)]),
        None,
    )
}

/// One node of the flowchart.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceNode {
    pub id: String,
    pub key: Option<String>,
    pub number: String,
    pub label: String,
    pub sub: String,
    pub meta: String,
    pub title: String,
    pub word: String,
    pub word_label: String,
    pub tone: &'static str,
    pub state: &'static str,
    pub off: bool,
    pub off_reason: String,
    pub off_shortcut: Option<OffShortcut>,
    pub honest_check: bool,
    pub controls: Controls,
    pub suggestion: Option<TypeSuggestion>,
    pub workers_visible: bool,
    pub filter: Option<String>,
    pub counters: Counters,
    pub phase: bool,
}

/// A node's counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counters {
    pub done: i64,
    pub total: i64,
    pub remaining: i64,
}

/// One Manage shoot toggle, with its resolved state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToggleState {
    pub toggle: &'static StageToggle,
    pub on: bool,
}

/// The whole surface model.
#[derive(Debug, Clone, PartialEq)]
pub struct Surface {
    pub nodes: Vec<SurfaceNode>,
    pub identify: Vec<SurfaceNode>,
    pub vram: VramView,
    pub concurrency: ConcurrencyView,
    pub suggestion: TypeSuggestion,
    pub toggles: Vec<ToggleState>,
    pub order: Vec<String>,
    pub parallel: bool,
    pub job_id: Option<i64>,
    pub stage_total: usize,
    pub stage_words: [&'static str; 6],
    pub has_failed_stage: bool,
}

/// The normalised run snapshot the surface is built on.
#[derive(Debug, Clone, Default)]
pub struct RunSnapshot {
    pub stages: Vec<PipelineStage>,
    pub paused: bool,
    /// The run view's state: `done` / `done_errors` when the album finished.
    pub view_state: Option<String>,
}

/// Everything else the surface needs.
#[derive(Default)]
pub struct SurfaceContext<'a> {
    pub settings: Option<&'a Settings>,
    pub album: Option<&'a Value>,
    pub identify_vram: Option<&'a Value>,
    pub decision_service: Option<String>,
    pub subject: Option<&'static SubjectWords>,
    pub job_id: Option<i64>,
}

struct NodeContext<'a> {
    settings: Option<&'a Settings>,
    subject: &'static SubjectWords,
    decision_service: Option<String>,
    suggestion: TypeSuggestion,
    job_id: Option<i64>,
    paused: bool,
}

fn plain_node(id: &str, stage: Option<&PipelineStage>, ctx: &NodeContext<'_>) -> SurfaceNode {
    let subject = ctx.subject;
    let off = stage_off(stage);
    let word = stage_word(stage, ctx.paused);
    let reason = stage_failure_reason(stage);
    let is_failed = !reason.is_empty() && !off;
    let final_word = if is_failed {
        "failed"
    } else if off {
        "skipped"
    } else {
        word
    };
    let workers = stage.map(|stage| stage.workers_total).unwrap_or(0);
    let busy = stage.map(|stage| stage.workers_busy).unwrap_or(0);
    let total = stage.map(|stage| stage.total).unwrap_or(0);
    let done = stage.map(|stage| stage.done).unwrap_or(0);
    let purpose = plain_purpose_for(id, subject)
        .or_else(|| {
            stage
                .map(|stage| stage.label.clone())
                .filter(|label| !label.is_empty())
                .map(|label| t(&sentence(&label), None, None))
        })
        .unwrap_or_else(|| id.to_string());
    let sub = if is_failed {
        reason.clone()
    } else if off {
        off_reason_for_plain(id)
    } else {
        purpose
    };
    let count = if !off && stage.is_some() && total > 0 {
        t(
            "{done} / {total}",
            Some(&[
                ("done", counted(done as f64)),
                ("total", counted(total as f64)),
            ]),
            None,
        )
    } else {
        String::new()
    };
    let errors = stage.and_then(|stage| stage.errors).unwrap_or(0);
    let fails = if !off && errors > 0 {
        t(
            "{count} failed",
            Some(&[("count", counted(errors as f64))]),
            None,
        )
    } else {
        String::new()
    };
    let crew = if workers > 0 {
        if final_word == "done" {
            t(
                "{count} {workers}",
                Some(&[
                    ("count", counted(workers as f64)),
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
                Some(&[
                    ("busy", counted(busy as f64)),
                    ("total", counted(workers as f64)),
                ]),
                None,
            )
        }
    } else {
        String::new()
    };
    let model = stage.map(|stage| stage.model.clone()).unwrap_or_default();
    let device = stage.map(|stage| stage.device.clone()).unwrap_or_default();
    let meta_parts: Vec<String> = if off {
        Vec::new()
    } else {
        [count.clone(), fails.clone(), crew.clone(), model.clone()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect()
    };
    let meta = meta_parts.join(" · ");
    let title = [
        sub.clone(),
        count.clone(),
        fails.clone(),
        crew.clone(),
        model,
        device,
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    let label = match stage
        .map(|stage| stage.label.clone())
        .filter(|label| !label.is_empty())
    {
        Some(label) => t(&sentence(&label), None, None),
        None => match plain_label(id) {
            Some(label) => t(label, None, None),
            None => t(&sentence(id), None, None),
        },
    };
    let unskippable = id == "read" || id == "detect" || id == "sharpness";
    let unrerunnable = id == "read" || id == "faces";
    let consequence = stage
        .and_then(|stage| stage.skip_consequence.clone())
        .filter(|consequence| !consequence.is_empty())
        .unwrap_or_else(|| skip_consequence("", subject, 0.0));
    SurfaceNode {
        id: id.to_string(),
        key: None,
        number: String::new(),
        label,
        sub,
        meta,
        title,
        word: final_word.to_string(),
        word_label: stage_word_label(final_word),
        tone: tone_for(final_word),
        state: state_for_word(final_word, off),
        off,
        off_reason: if off {
            off_reason_for_plain(id)
        } else {
            String::new()
        },
        off_shortcut: if off {
            Some(OffShortcut {
                label: t("Enable in Manage shoot", None, None),
                target: "manage-shoot",
                settings_key: String::new(),
                settings_tab: "culling",
                section: "",
            })
        } else {
            None
        },
        honest_check: final_word == "done" && !off,
        controls: control_specs(
            id,
            ctx.job_id,
            final_word,
            off,
            consequence,
            !unskippable,
            !unrerunnable,
        ),
        suggestion: None,
        workers_visible: !off && (final_word == "running" || final_word == "paused"),
        filter: if off || id == "group" || id == "pick" {
            None
        } else {
            Some(id.to_string())
        },
        counters: Counters {
            done,
            total,
            remaining: (total - done).max(0),
        },
        phase: id == "group" || id == "pick",
    }
}

fn identify_node(
    def: &'static Substage,
    stage: Option<&PipelineStage>,
    ctx: &NodeContext<'_>,
) -> SurfaceNode {
    let on = stage_enabled(def.key, ctx.settings);
    let off = !on;
    let word = if off {
        "skipped"
    } else {
        stage_word(stage, ctx.paused)
    };
    let total = stage.map(|stage| stage.total).unwrap_or(0);
    let done = stage.map(|stage| stage.done).unwrap_or(0);
    let remaining = (total - done).max(0);
    let consequence = stage
        .and_then(|stage| stage.skip_consequence.clone())
        .filter(|consequence| !consequence.is_empty())
        .unwrap_or_else(|| skip_consequence(def.key, ctx.subject, remaining as f64));
    let reason = stage_failure_reason(stage);
    let final_word = if !reason.is_empty() && !off {
        "failed"
    } else {
        word
    };
    let workers = stage.map(|stage| stage.workers_total).unwrap_or(0);
    let busy = stage.map(|stage| stage.workers_busy).unwrap_or(0);
    let sub = if off {
        off_reason(def.key)
    } else if !reason.is_empty() {
        reason
    } else if def.key == "decision" {
        match ctx.decision_service.as_deref() {
            Some(service) => t(
                "Served by {service}",
                Some(&[("service", service.to_string())]),
                None,
            ),
            None => t(def.purpose, None, None),
        }
    } else {
        t(def.purpose, None, None)
    };
    let count = if !off && final_word != "pending" && final_word != "skipped" && total > 0 {
        t(
            "{done} / {total}",
            Some(&[
                ("done", counted(done as f64)),
                ("total", counted(total as f64)),
            ]),
            None,
        )
    } else {
        String::new()
    };
    let crew = if !off && workers > 0 && (final_word == "running" || final_word == "paused") {
        t(
            "{busy}/{total} busy",
            Some(&[
                ("busy", counted(busy as f64)),
                ("total", counted(workers as f64)),
            ]),
            None,
        )
    } else {
        String::new()
    };
    let meta = [count.clone(), crew.clone()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let model = stage.map(|stage| stage.model.clone()).unwrap_or_default();
    let title = [sub.clone(), count.clone(), model]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    SurfaceNode {
        id: def.id.to_string(),
        key: Some(def.key.to_string()),
        number: String::new(),
        label: t(def.label, None, None),
        sub,
        meta,
        title,
        word: final_word.to_string(),
        word_label: stage_word_label(final_word),
        tone: tone_for(final_word),
        state: state_for_word(final_word, off),
        off,
        off_reason: if off {
            off_reason(def.key)
        } else {
            String::new()
        },
        off_shortcut: if off {
            Some(off_shortcut(def.key))
        } else {
            None
        },
        honest_check: final_word == "done" && !off,
        controls: control_specs(def.id, ctx.job_id, final_word, off, consequence, true, true),
        suggestion: if def.key == "decision" && ctx.suggestion.shown {
            Some(ctx.suggestion.clone())
        } else {
            None
        },
        workers_visible: !off && (final_word == "running" || final_word == "paused"),
        filter: None,
        counters: Counters {
            done,
            total,
            remaining,
        },
        phase: false,
    }
}

fn done_node(finished: bool) -> SurfaceNode {
    SurfaceNode {
        id: "done".to_string(),
        key: None,
        number: String::new(),
        label: t("Done", None, None),
        sub: if finished {
            t("ready to review", None, None)
        } else {
            t("review opens", None, None)
        },
        meta: String::new(),
        title: String::new(),
        word: if finished { "done" } else { "pending" }.to_string(),
        word_label: if finished {
            t("Done", None, None)
        } else {
            t("Pending", None, None)
        },
        tone: if finished { "done" } else { "idle" },
        state: if finished { "done" } else { "pending" },
        off: false,
        off_reason: String::new(),
        off_shortcut: None,
        honest_check: finished,
        controls: control_specs(
            "done",
            None,
            if finished { "done" } else { "pending" },
            true,
            String::new(),
            true,
            true,
        ),
        suggestion: None,
        workers_visible: false,
        filter: None,
        counters: Counters::default(),
        phase: false,
    }
}

/// Build the full surface model from the normalised run snapshot and resolved
/// settings.
pub fn build_surface(snapshot: &RunSnapshot, context: &SurfaceContext<'_>) -> Surface {
    let subject = context.subject.unwrap_or(&subjects::SUBJECTS);
    let paused = snapshot.paused;
    let finished = matches!(
        snapshot.view_state.as_deref(),
        Some("done") | Some("done_errors")
    );
    let suggestion = type_suggestion_view(context.album, context.settings);
    let vram = vram_view(context.identify_vram);
    let concurrency = concurrency_view(context.identify_vram, context.settings);

    // The chart follows the order the engine will run: the album's own `identify_order`.
    let identify_order = context
        .settings
        .and_then(|settings| settings.get("identify_order"));
    let order = flow_order(identify_order);
    let parallel = setting_bool(context.settings, "identify_parallel", false);

    let ctx = NodeContext {
        settings: context.settings,
        subject,
        decision_service: context.decision_service.clone(),
        suggestion: suggestion.clone(),
        job_id: context.job_id,
        paused,
    };
    let stage_for = |id: &str| -> Option<&PipelineStage> {
        snapshot.stages.iter().find(|stage| stage.id == id)
    };

    let mut nodes: Vec<SurfaceNode> = Vec::new();
    for id in order.iter() {
        if id == "done" {
            nodes.push(done_node(finished));
            continue;
        }
        match substage(id) {
            Some(def) => nodes.push(identify_node(def, stage_for(id), &ctx)),
            None => nodes.push(plain_node(id, stage_for(id), &ctx)),
        }
    }
    // Unknown stages from a newer engine still render, in snapshot order.
    for stage in snapshot.stages.iter() {
        if order.contains(&stage.id) || stage.id.is_empty() {
            continue;
        }
        nodes.push(plain_node(&stage.id, Some(stage), &ctx));
    }

    // Honest ✓ is phase-gated: only a stage that reported done is ticked.
    let numbered: Vec<SurfaceNode> = nodes
        .into_iter()
        .enumerate()
        .map(|(index, mut node)| {
            node.number = two(index);
            node
        })
        .collect();
    let stage_total = numbered
        .iter()
        .filter(|node| !node.off && node.id != "done")
        .count();
    let identify: Vec<SurfaceNode> = numbered
        .iter()
        .filter(|node| IDENTIFY_SUBSTAGES.iter().any(|def| def.id == node.id))
        .cloned()
        .collect();
    let toggles: Vec<ToggleState> = STAGE_TOGGLES
        .iter()
        .map(|toggle| ToggleState {
            toggle,
            on: stage_enabled(toggle.key, context.settings),
        })
        .collect();
    let has_failed_stage = numbered.iter().any(|node| node.word == "failed");
    Surface {
        nodes: numbered,
        identify,
        vram,
        concurrency,
        suggestion,
        toggles,
        order: order.into_iter().filter(|id| id != "done").collect(),
        parallel,
        job_id: context.job_id,
        stage_total,
        stage_words: STAGE_WORDS,
        has_failed_stage,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use conrod_core::profile::{Lanes, ShootPreset};
    use serde_json::json;

    fn settings(value: Value) -> Settings {
        match value {
            Value::Object(map) => map.into_iter().collect(),
            _ => Settings::default(),
        }
    }

    fn stage(id: &str, over: Value) -> PipelineStage {
        let mut base = json!({
            "id": id,
            "label": "",
            "status": "pending",
            "done": 0,
            "total": 100,
            "workers_total": 2,
            "workers_busy": 0,
        });
        if let (Some(base), Value::Object(over)) = (base.as_object_mut(), over) {
            for (key, value) in over {
                base.insert(key, value);
            }
        }
        serde_json::from_value(base).unwrap()
    }

    const NINE_IDS: [&str; 9] = [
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

    fn nine_stages(over: &[(&str, Value)]) -> Vec<PipelineStage> {
        NINE_IDS
            .iter()
            .enumerate()
            .map(|(index, id)| {
                let defaults = if index < 4 {
                    json!({ "status": "done", "done": 100, "total": 100, "workers_total": 0 })
                } else if index == 4 {
                    json!({ "status": "running", "done": 40, "total": 100, "workers_total": 2 })
                } else {
                    json!({ "status": "pending", "done": 0, "total": 100, "workers_total": 2 })
                };
                let mut merged = defaults.as_object().cloned().unwrap_or_default();
                if let Some((_, extra)) = over.iter().find(|(key, _)| key == id) {
                    if let Value::Object(extra) = extra {
                        for (key, value) in extra {
                            merged.insert(key.clone(), value.clone());
                        }
                    }
                }
                stage(id, Value::Object(merged))
            })
            .collect()
    }

    fn resolved_settings(over: Value) -> Settings {
        let mut base = json!({
            "identify_ocr": true,
            "read_plates": true,
            "read_numbers": true,
            "read_text": true,
            "use_decider": true,
            "moments_backend": "decider",
            "use_vlm": true,
            "scan_profile": "motorsport",
            "identify_vision_workers": 2,
            "identify_decision_workers": 1,
        });
        if let (Some(base), Value::Object(over)) = (base.as_object_mut(), over) {
            for (key, value) in over {
                base.insert(key, value);
            }
        }
        settings(base)
    }

    fn both_local_settings() -> Settings {
        resolved_settings(json!({
            "moments_transport": "in_process",
            "moments_services": [{ "id": "moments-local", "provider": "in_process", "enabled": true }],
            "vlm_services": [{ "id": "vlm-local", "provider": "ollama", "enabled": true }],
            "use_decider": true,
            "use_vlm": true,
        }))
    }

    fn vram_fits() -> Value {
        json!({
            "cardBytes": 12.0 * 1073741824.0,
            "decisionBytes": 4.8 * 1073741824.0,
            "visionBytes": 6.0 * 1073741824.0,
            "fitsBoth": true,
            "visionFits": true,
            "decisionFits": true,
            "mode": "concurrent",
        })
    }

    fn vram_serial() -> Value {
        json!({
            "cardBytes": 8.0 * 1073741824.0,
            "decisionBytes": 4.8 * 1073741824.0,
            "visionBytes": 6.0 * 1073741824.0,
            "fitsBoth": false,
            "visionFits": true,
            "decisionFits": true,
            "mode": "serial",
        })
    }

    fn surface_with(stages: Vec<PipelineStage>, context: SurfaceContext<'_>) -> Surface {
        build_surface(
            &RunSnapshot {
                stages,
                paused: false,
                view_state: None,
            },
            &context,
        )
    }

    fn sub_nodes_surface() -> Surface {
        let settings_ = resolved_settings(json!({}));
        surface_with(
            nine_stages(&[]),
            SurfaceContext {
                settings: Some(&settings_),
                job_id: Some(7),
                ..SurfaceContext::default()
            },
        )
    }

    fn ids(surface: &Surface) -> Vec<&str> {
        surface.nodes.iter().map(|node| node.id.as_str()).collect()
    }

    fn node<'a>(surface: &'a Surface, id: &str) -> &'a SurfaceNode {
        surface
            .nodes
            .iter()
            .find(|node| node.id == id)
            .unwrap_or_else(|| panic!("no node {id}"))
    }

    fn motorsport_subject() -> &'static SubjectWords {
        subjects::subject_words(Some(&Lanes::defaults(ShootPreset::Motorsport)))
    }

    #[test]
    fn the_flowchart_replaces_the_single_identify_block_with_three_sub_nodes_in_wire_order() {
        let surface = sub_nodes_surface();
        assert_eq!(ids(&surface), flow_order_default());
        for def in IDENTIFY_SUBSTAGES.iter() {
            let drawn = node(&surface, def.id);
            assert_eq!(drawn.label, t(def.label, None, None), "{} is drawn", def.id);
            assert_eq!(drawn.key.as_deref(), Some(def.key));
        }
        let decision = surface
            .nodes
            .iter()
            .position(|node| node.id == "identify:decision")
            .unwrap();
        let vision = surface
            .nodes
            .iter()
            .position(|node| node.id == "identify:vision")
            .unwrap();
        // Decision runs BEFORE Vision.
        assert!(decision < vision);
        // No single identify block survives.
        assert!(!surface.nodes.iter().any(|node| node.id == "identify"));
    }

    #[test]
    fn every_sub_node_carries_one_of_the_six_status_words_and_an_honest_phase_gated_tick() {
        let surface = sub_nodes_surface();
        for node in surface.identify.iter() {
            assert!(
                STAGE_WORDS.contains(&node.word.as_str()),
                "{} has a canonical word",
                node.id
            );
            // ✓ only when the stage reported done.
            assert_eq!(node.honest_check, node.word == "done");
        }
        // OCR is running, Decision/Vision pending: neither may claim done.
        assert_eq!(node(&surface, "identify:ocr").word, "running");
        assert!(!node(&surface, "identify:ocr").honest_check);
        assert_eq!(node(&surface, "identify:vision").word, "pending");
    }

    #[test]
    fn a_done_stage_ticks_paused_and_skipped_read_honestly_never_as_done_or_active() {
        let settings_ = resolved_settings(json!({}));
        let paused = surface_with(
            nine_stages(&[
                (
                    "identify:ocr",
                    json!({ "status": "done", "done": 100, "workers_total": 0 }),
                ),
                ("identify:decision", json!({ "parked": true, "done": 10 })),
            ]),
            SurfaceContext {
                settings: Some(&settings_),
                job_id: Some(7),
                ..SurfaceContext::default()
            },
        );
        assert_eq!(node(&paused, "identify:decision").word, "paused");
        assert!(!node(&paused, "identify:decision").honest_check);
        assert_eq!(node(&paused, "identify:ocr").word, "done");
        assert!(node(&paused, "identify:ocr").honest_check);
        let skipped = surface_with(
            nine_stages(&[("identify:vision", json!({ "status": "skipped" }))]),
            SurfaceContext {
                settings: Some(&settings_),
                job_id: Some(7),
                ..SurfaceContext::default()
            },
        );
        assert_eq!(node(&skipped, "identify:vision").word, "skipped");
        assert!(!node(&skipped, "identify:vision").honest_check);
        assert_eq!(node(&skipped, "identify:vision").state, "skipped");
    }

    #[test]
    fn stage_word_reads_b1_status_and_falls_back_to_legacy_counters() {
        let with = |value: Value| serde_json::from_value::<PipelineStage>(value).unwrap();
        assert_eq!(
            stage_word(Some(&with(json!({ "status": "paused" }))), false),
            "paused"
        );
        assert_eq!(
            stage_word(Some(&with(json!({ "status": "skipped" }))), false),
            "skipped"
        );
        assert_eq!(
            stage_word(
                Some(&with(json!({ "status": "failed", "error": "x" }))),
                false
            ),
            "failed"
        );
        assert_eq!(
            stage_word(
                Some(&with(
                    json!({ "total": 10, "done": 10, "workers_busy": 0, "workers_total": 2 })
                )),
                false
            ),
            "done"
        );
        assert_eq!(
            stage_word(
                Some(&with(
                    json!({ "total": 10, "done": 4, "workers_busy": 1, "workers_total": 2 })
                )),
                false
            ),
            "running"
        );
        assert_eq!(
            stage_word(
                Some(&with(
                    json!({ "total": 10, "done": 4, "workers_busy": 1, "workers_total": 2 })
                )),
                true
            ),
            "paused"
        );
    }

    #[test]
    fn controls_call_exactly_stage_pause_stage_skip_stage_rerun_with_job_id_and_stage() {
        let surface = sub_nodes_surface();
        let running = node(&surface, "identify:ocr");
        assert_eq!(running.controls.pause.action, Some("stage_pause"));
        assert_eq!(
            running.controls.pause.args,
            ControlArgs {
                job_id: Some(7),
                stage: Some("identify:ocr".into()),
                paused: Some(true),
            }
        );
        assert_eq!(running.controls.pause.label, "Pause");
        assert_eq!(
            node(&surface, "identify:vision").controls.skip.action,
            Some("stage_skip")
        );
        assert_eq!(
            node(&surface, "identify:vision").controls.skip.args,
            ControlArgs {
                job_id: Some(7),
                stage: Some("identify:vision".into()),
                paused: None,
            }
        );
        assert_eq!(control_action("rerun"), Some("stage_rerun"));
        assert_eq!(
            control_spec("rerun", Some(7), "identify:vision"),
            ControlSpec {
                action: Some("stage_rerun"),
                args: ControlArgs {
                    job_id: Some(7),
                    stage: Some("identify:vision".into()),
                    paused: None,
                },
            }
        );
    }

    #[test]
    fn pause_on_running_resume_on_paused_run_again_on_done_skipped_failed_and_skip_needs_a_consequence(
    ) {
        let surface = sub_nodes_surface();
        // A running node can pause.
        assert!(node(&surface, "identify:ocr").controls.pause.available);
        assert_eq!(node(&surface, "identify:ocr").controls.pause.label, "Pause");
        // A pending node cannot pause.
        assert!(!node(&surface, "identify:vision").controls.pause.available);
        // A pending node cannot re-run.
        assert!(!node(&surface, "identify:vision").controls.rerun.available);
        let settings_ = resolved_settings(json!({}));
        let paused = surface_with(
            nine_stages(&[("identify:decision", json!({ "parked": true, "done": 10 }))]),
            SurfaceContext {
                settings: Some(&settings_),
                job_id: Some(7),
                ..SurfaceContext::default()
            },
        );
        let decision = node(&paused, "identify:decision");
        // A paused node offers Resume.
        assert!(decision.controls.pause.available);
        assert_eq!(decision.controls.pause.label, "Resume");
        assert_eq!(decision.controls.pause.action, Some("stage_pause"));
        assert_eq!(
            decision.controls.pause.args,
            ControlArgs {
                job_id: Some(7),
                stage: Some("identify:decision".into()),
                paused: Some(false),
            }
        );
        // A paused node in an active scan cannot re-run.
        assert!(!decision.controls.rerun.available);
        let skipped = surface_with(
            nine_stages(&[("identify:vision", json!({ "status": "skipped" }))]),
            SurfaceContext {
                settings: Some(&settings_),
                job_id: Some(7),
                ..SurfaceContext::default()
            },
        );
        // Cannot skip an already-skipped node.
        assert!(!node(&skipped, "identify:vision").controls.skip.available);
        assert!(node(&skipped, "identify:vision").controls.rerun.available);
        // The plain consequence comes from the snapshot's counters.
        let vision = node(&surface, "identify:vision");
        let consequence = vision.controls.skip.consequence.as_deref().unwrap();
        assert!(consequence.contains("Skipping Vision"));
        assert!(consequence.to_lowercase().contains("no make/model"));
        // Remaining count comes from the snapshot.
        assert!(consequence.contains("100"));
    }

    #[test]
    fn unskippable_plain_stages_disable_skip_unrerunnable_disable_rerun_and_skip_consequence_is_used(
    ) {
        let settings_ = resolved_settings(json!({}));
        let stages = nine_stages(&[
            (
                "read",
                json!({ "status": "running", "done": 10, "total": 100, "workers_total": 2 }),
            ),
            (
                "detect",
                json!({ "status": "running", "done": 10, "total": 100, "workers_total": 2 }),
            ),
            (
                "sharpness",
                json!({ "status": "running", "done": 10, "total": 100, "workers_total": 2 }),
            ),
            (
                "faces",
                json!({ "status": "done", "done": 100, "total": 100, "workers_total": 0 }),
            ),
            (
                "group",
                json!({ "status": "pending", "skip_consequence": "Skipping Group: frames stay ungrouped." }),
            ),
        ]);
        let surface = surface_with(
            stages,
            SurfaceContext {
                settings: Some(&settings_),
                job_id: Some(7),
                ..SurfaceContext::default()
            },
        );
        for id in ["read", "detect", "sharpness"] {
            assert!(
                !node(&surface, id).controls.skip.available,
                "{id} cannot be skipped"
            );
        }
        // Faces cannot be rerun.
        assert!(!node(&surface, "faces").controls.rerun.available);
        // Group can be skipped while pending.
        assert!(node(&surface, "group").controls.skip.available);
        assert_eq!(
            node(&surface, "group").controls.skip.consequence.as_deref(),
            Some("Skipping Group: frames stay ungrouped.")
        );
    }

    #[test]
    fn skip_consequences_are_plain_and_derived_one_line_each() {
        let subject = motorsport_subject();
        assert!(skip_consequence("ocr", subject, 12.0).contains("Skipping OCR"));
        assert!(skip_consequence("decision", subject, 12.0)
            .to_lowercase()
            .contains("no burst peaks"));
        assert!(skip_consequence("vision", subject, 12.0).contains("12 vehicles"));
        assert!(skip_consequence("vision", subject, 0.0).contains("0 vehicles"));
    }

    #[test]
    fn a_step_off_for_this_album_is_greyed_with_a_plain_reason_and_an_enable_shortcut() {
        let settings_ = resolved_settings(json!({
            "identify_ocr": false,
            "use_decider": false,
            "use_vlm": false,
            "read_plates": false,
            "read_numbers": false,
            "read_text": false,
            "moments_backend": "vlm",
        }));
        let surface = surface_with(
            nine_stages(&[]),
            SurfaceContext {
                settings: Some(&settings_),
                job_id: Some(7),
                ..SurfaceContext::default()
            },
        );
        for key in ["ocr", "decision", "vision"] {
            let greyed = surface
                .identify
                .iter()
                .find(|n| n.key.as_deref() == Some(key))
                .unwrap();
            assert!(greyed.off, "{key} is greyed");
            assert_eq!(greyed.word, "skipped");
            assert_eq!(greyed.state, "off");
            assert_eq!(greyed.off_reason, off_reason(key));
            let name = match key {
                "ocr" => "OCR",
                "decision" => "Spotting moments",
                _ => "Vision",
            };
            assert_eq!(greyed.off_reason, format!("{name} is off for this album"));
            assert_eq!(greyed.off_shortcut.as_ref().unwrap().target, "manage-shoot");
            assert_eq!(
                greyed.off_shortcut.as_ref().unwrap().settings_key,
                IDENTIFY_SUBSTAGES
                    .iter()
                    .find(|def| def.key == key)
                    .unwrap()
                    .settings_key
            );
            // A greyed step never shows workers.
            assert!(!greyed.workers_visible);
            // A greyed step never invents counters.
            assert_eq!(greyed.meta, "");
            // A greyed step is never ticked.
            assert!(!greyed.honest_check);
            assert!(!greyed.controls.pause.available);
            assert!(!greyed.controls.skip.available);
            assert!(!greyed.controls.rerun.available);
        }
        // Greyed steps never count toward progress.
        assert_eq!(
            surface.stage_total, 6,
            "read/detect/sharpness/faces/group/pick"
        );
    }

    #[test]
    fn off_for_this_album_is_derived_from_resolved_settings_not_the_engine_status() {
        assert!(!stage_enabled(
            "ocr",
            Some(&resolved_settings(json!({ "identify_ocr": false })))
        ));
        assert!(!stage_enabled(
            "ocr",
            Some(&resolved_settings(
                json!({ "read_plates": false, "read_numbers": false, "read_text": false })
            ))
        ));
        assert!(stage_enabled("ocr", Some(&resolved_settings(json!({})))));
        assert!(!stage_enabled(
            "vision",
            Some(&resolved_settings(json!({ "use_vlm": false })))
        ));
        assert!(!stage_enabled(
            "decision",
            Some(&resolved_settings(
                json!({ "use_decider": false, "moments_backend": "vlm" })
            ))
        ));
        assert!(stage_enabled(
            "decision",
            Some(&resolved_settings(json!({
                "use_decider": false,
                "moments_backend": "vlm",
                "moments_services": [{ "enabled": true }],
            })))
        ));
        // Per-album identify_decision: false greys out Decision even with a decider.
        assert!(!stage_enabled(
            "decision",
            Some(&resolved_settings(
                json!({ "identify_decision": false, "use_decider": true })
            ))
        ));
        assert!(!stage_enabled(
            "decision",
            Some(&resolved_settings(json!({
                "identify_decision": false,
                "use_decider": false,
                "moments_services": [{ "provider": "opencode", "enabled": true }],
            })))
        ));
        // Settings say ON but the engine reports a runtime skip: NOT greyed.
        let settings_ = resolved_settings(json!({}));
        let runtime = surface_with(
            nine_stages(&[("identify:vision", json!({ "status": "skipped" }))]),
            SurfaceContext {
                settings: Some(&settings_),
                album: None,
                identify_vram: Some(&vram_fits()),
                ..SurfaceContext::default()
            },
        );
        assert!(!node(&runtime, "identify:vision").off);
        assert_eq!(node(&runtime, "identify:vision").word, "skipped");
    }

    #[test]
    fn settings_matrix_every_combination_of_the_three_toggles_renders_the_right_nodes() {
        for mask in 0..8 {
            let bit = |bit: i32| mask & bit != 0;
            let settings_ = resolved_settings(json!({
                "identify_ocr": bit(1),
                "use_decider": bit(2),
                "moments_backend": if bit(2) { "decider" } else { "vlm" },
                "use_vlm": bit(4),
                "moments_services": [],
                "vlm_services": [],
            }));
            let stage_json = |on: bool| {
                if on {
                    json!({ "status": "running", "workers_total": 2, "total": 100, "done": 0 })
                } else {
                    json!({ "status": "skipped", "workers_total": 0, "total": 0, "done": 0 })
                }
            };
            let surface = surface_with(
                nine_stages(&[
                    ("identify:ocr", stage_json(bit(1))),
                    ("identify:decision", stage_json(bit(2))),
                    ("identify:vision", stage_json(bit(4))),
                ]),
                SurfaceContext {
                    settings: Some(&settings_),
                    job_id: Some(7),
                    ..SurfaceContext::default()
                },
            );
            let bits = [bit(1), bit(2), bit(4)];
            for (index, drawn) in surface.identify.iter().enumerate() {
                assert_eq!(
                    drawn.off, !bits[index],
                    "mask {mask}: {} greyed matches",
                    drawn.id
                );
                if bits[index] {
                    assert_eq!(drawn.word, "running");
                    assert!(drawn.workers_visible);
                } else {
                    assert_eq!(
                        drawn.off_reason,
                        off_reason(drawn.key.as_deref().unwrap_or(""))
                    );
                }
            }
            let on = bits.iter().filter(|bit| **bit).count();
            assert_eq!(
                surface.stage_total,
                6 + on,
                "mask {mask}: off steps excluded from progress"
            );
        }
    }

    #[test]
    fn a_greyed_node_never_appears_as_a_filter_no_phantom_workers() {
        let settings_ = resolved_settings(json!({
            "identify_ocr": false,
            "use_decider": false,
            "use_vlm": false,
            "read_plates": false,
            "read_numbers": false,
            "read_text": false,
        }));
        let surface = surface_with(
            nine_stages(&[]),
            SurfaceContext {
                settings: Some(&settings_),
                job_id: Some(7),
                ..SurfaceContext::default()
            },
        );
        assert!(surface.identify.iter().all(|node| node.filter.is_none()));
        assert!(surface.identify.iter().all(|node| !node.workers_visible));
    }

    #[test]
    fn vram_warning_has_the_real_numbers_when_only_one_model_fits_and_explains_serial_mode() {
        let vram = vram_view(Some(&vram_serial()));
        assert!(!vram.fits_both);
        // One-model VRAM forces serial.
        assert_eq!(vram.mode, "serial");
        assert!(vram.show_warning);
        assert!(vram.warning.contains("4.8 GB"));
        assert!(vram.warning.contains("6.0 GB"));
        assert!(vram.warning.contains("8.0 GB"));
        assert!(vram
            .serial_explanation
            .to_lowercase()
            .contains("finishes every frame with the first model before loading the second"));
        let settings_ = resolved_settings(json!({}));
        let surface = surface_with(
            nine_stages(&[]),
            SurfaceContext {
                settings: Some(&settings_),
                identify_vram: Some(&vram_serial()),
                job_id: Some(7),
                ..SurfaceContext::default()
            },
        );
        assert!(surface.vram.show_warning);
        assert_eq!(surface.concurrency.mode, "serial");
    }

    #[test]
    fn no_warning_when_both_fit_and_a_fit_reported_by_bytes_alone_is_honoured() {
        let fits = vram_view(Some(&vram_fits()));
        assert!(fits.fits_both);
        assert!(!fits.show_warning);
        assert_eq!(fits.warning, "");
        let bytes = json!({
            "cardBytes": 20.0 * 1073741824.0,
            "decisionBytes": 4.0 * 1073741824.0,
            "visionBytes": 5.0 * 1073741824.0,
        });
        assert!(vram_view(Some(&bytes)).fits_both);
        // No contract yet = no false alarm.
        assert!(vram_view(None).fits_both);
    }

    #[test]
    fn concurrency_seats_are_shown_only_when_both_decision_and_vision_run_locally() {
        let local_settings = both_local_settings();
        let local = concurrency_view(Some(&vram_fits()), Some(&local_settings));
        assert!(models_local(Some(&local_settings), None).both_local);
        assert!(local.visible);
        assert_eq!(local.seats.vision, 2);
        assert_eq!(local.seats.decision, 1);
        assert_eq!(local.seats.vision_key, "identify_vision_workers");
        assert_eq!(local.seats.decision_key, "identify_decision_workers");
        // A cloud decision service: the preference must not appear.
        let cloud_settings = resolved_settings(json!({ "moments_transport": "opencode" }));
        let cloud = concurrency_view(Some(&vram_fits()), Some(&cloud_settings));
        assert!(!models_local(Some(&cloud_settings), None).decision_local);
        assert!(!cloud.visible);
        let surface = sub_nodes_surface();
        // The default mock uses a cloud opencode service -> not both-local.
        assert!(!surface.concurrency.visible);
    }

    #[test]
    fn models_local_and_concurrency_honour_rust_defaults_and_reject_lan_hosts() {
        let rust_defaults = resolved_settings(json!({
            "use_decider": true,
            "moments_transport": "auto",
            "use_vlm": true,
            "vlm_provider": "ollama",
            "vlm_host": "http://127.0.0.1:11434",
        }));
        assert_eq!(
            models_local(Some(&rust_defaults), None),
            ModelsLocal {
                decision_local: true,
                vision_local: true,
                both_local: true
            }
        );
        assert!(concurrency_view(Some(&vram_fits()), Some(&rust_defaults)).visible);

        let lan_ollama = resolved_settings(json!({
            "use_decider": true,
            "moments_transport": "auto",
            "use_vlm": true,
            "vlm_provider": "ollama",
            "vlm_host": "http://192.168.1.50:11434",
        }));
        // LAN Ollama does not share local VRAM.
        assert!(!models_local(Some(&lan_ollama), None).vision_local);
        assert!(!models_local(Some(&lan_ollama), None).both_local);
        assert!(!concurrency_view(Some(&vram_fits()), Some(&lan_ollama)).visible);

        let lan_service = resolved_settings(json!({
            "use_decider": true,
            "moments_transport": "auto",
            "use_vlm": true,
            "vlm_provider": "ollama",
            "vlm_host": "http://127.0.0.1:11434",
            "vlm_services": [{ "id": "lan", "provider": "ollama", "host": "http://192.168.1.50:11434", "enabled": true }],
        }));
        assert!(!models_local(Some(&lan_service), None).vision_local);
        assert!(!concurrency_view(Some(&vram_fits()), Some(&lan_service)).visible);
    }

    #[test]
    fn serial_mode_is_explained_plainly_even_when_both_models_fit_but_serial_is_chosen() {
        let mut fits = vram_fits();
        fits["mode"] = json!("serial");
        let view = concurrency_view(Some(&fits), Some(&both_local_settings()));
        assert_eq!(view.mode, "serial");
        assert!(view
            .explanation
            .to_lowercase()
            .contains("stages stay in order"));
    }

    #[test]
    fn an_auto_album_shows_the_suggestion_and_confidence_never_applies_it_silently() {
        let settings_ = resolved_settings(json!({}));
        let album = json!({
            "scan_profile": "auto",
            "shoot_type_suggested": "sport-rodeo",
            "shoot_type_confidence": 0.82,
        });
        let surface = surface_with(
            nine_stages(&[]),
            SurfaceContext {
                settings: Some(&settings_),
                album: Some(&album),
                identify_vram: Some(&vram_fits()),
                job_id: Some(7),
                ..SurfaceContext::default()
            },
        );
        let suggestion = &surface.suggestion;
        assert!(suggestion.is_auto);
        assert!(suggestion.shown);
        assert_eq!(suggestion.type_.as_deref(), Some("sport-rodeo"));
        assert_eq!(suggestion.confidence_pct, 82);
        assert!(!suggestion.accepted);
        assert!(suggestion.can_accept);
        assert!(suggestion
            .note
            .to_lowercase()
            .contains("only changes the vision reads that have not run yet"));
        // It rides on the DECISION node, where the type round happened.
        assert!(
            node(&surface, "identify:decision")
                .suggestion
                .as_ref()
                .unwrap()
                .shown
        );
        assert!(node(&surface, "identify:vision").suggestion.is_none());
    }

    #[test]
    fn a_typed_album_and_an_accepted_suggestion_show_nothing_and_declining_keeps_the_type() {
        assert!(
            !type_suggestion_view(
                Some(
                    &json!({ "scan_profile": "motorsport", "shoot_type_suggested": "sport-rodeo" })
                ),
                None
            )
            .shown
        );
        // `mix` is a chosen shoot type, not the auto state.
        let mixed = type_suggestion_view(
            Some(
                &json!({ "scan_profile": "mix", "shoot_type_suggested": "sport-rodeo", "shoot_type_confidence": 0.9 }),
            ),
            None,
        );
        assert!(!mixed.is_auto);
        assert!(!mixed.shown);
        assert!(!type_suggestion_view(
            Some(&json!({ "scan_profile": "auto", "shoot_type_suggested": "x", "shoot_type_confidence": 0.9, "shoot_type_accepted": "x" })),
            None
        )
        .shown);
        assert!(
            !type_suggestion_view(
                Some(&json!({ "scan_profile": "auto", "shoot_type_suggested": null })),
                None
            )
            .shown
        );
        let declined = type_suggestion_view(
            Some(
                &json!({ "scan_profile": "auto", "shoot_type_suggested": "sport-rodeo", "shoot_type_confidence": 0.82 }),
            ),
            None,
        );
        // Showing is not accepting.
        assert!(!declined.accepted);
        assert_eq!(declined.type_.as_deref(), Some("sport-rodeo"));
    }

    #[test]
    fn the_suggestion_label_comes_from_the_preset_table_not_a_hardcoded_shoot_word() {
        let suggestion = type_suggestion_view(
            Some(
                &json!({ "scan_profile": "auto", "shoot_type_suggested": "sport-rodeo", "shoot_type_confidence": 0.82 }),
            ),
            None,
        );
        assert_eq!(suggestion.type_label, "Rodeo");
    }

    #[test]
    fn b1_wire_shape_failures_surface_with_their_plain_reason() {
        let failed = stage(
            "identify:vision",
            json!({ "status": "failed", "error": "The vision service stopped answering.", "workers_total": 2 }),
        );
        assert_eq!(
            stage_failure_reason(Some(&failed)),
            "The vision service stopped answering."
        );
        let settings_ = resolved_settings(json!({}));
        let surface = surface_with(
            nine_stages(&[(
                "identify:vision",
                json!({ "status": "failed", "error": "The vision service stopped answering." }),
            )]),
            SurfaceContext {
                settings: Some(&settings_),
                job_id: Some(7),
                ..SurfaceContext::default()
            },
        );
        assert!(surface.has_failed_stage);
        assert_eq!(node(&surface, "identify:vision").word, "failed");
        assert_eq!(
            node(&surface, "identify:vision").off_reason,
            "",
            "a failed stage is not a greyed one"
        );
    }

    #[test]
    fn unknown_stage_ids_from_a_newer_engine_still_render() {
        let settings_ = resolved_settings(json!({}));
        let mut stages = nine_stages(&[]);
        stages.push(stage(
            "reveal",
            json!({ "label": "Reveal", "status": "pending", "workers_total": 1, "done": 0, "total": 10 }),
        ));
        let surface = surface_with(
            stages,
            SurfaceContext {
                settings: Some(&settings_),
                job_id: Some(7),
                ..SurfaceContext::default()
            },
        );
        assert!(surface.nodes.iter().any(|node| node.id == "reveal"));
    }

    #[test]
    fn the_surface_carries_the_plumbing_fields_alongside_the_nodes() {
        let surface = sub_nodes_surface();
        assert_eq!(surface.job_id, Some(7));
        assert_eq!(surface.order, flow_order_default()[..9]);
        assert_eq!(surface.stage_words, STAGE_WORDS);
    }

    #[test]
    fn a_rodeo_run_words_every_surface_node_for_animals_and_riders_never_vehicles() {
        let settings_ = resolved_settings(json!({}));
        let rodeo = subjects::subject_words(Some(&Lanes::defaults(ShootPreset::SportRodeo)));
        let surface = surface_with(
            nine_stages(&[]),
            SurfaceContext {
                settings: Some(&settings_),
                subject: Some(rodeo),
                job_id: Some(7),
                ..SurfaceContext::default()
            },
        );
        let mut words: Vec<String> = Vec::new();
        for node in surface.nodes.iter() {
            words.push(node.label.clone());
            words.push(node.sub.clone());
            words.push(node.title.clone());
            words.push(node.meta.clone());
            words.push(node.off_reason.clone());
            words.push(node.word_label.clone());
            if let Some(consequence) = &node.controls.skip.consequence {
                words.push(consequence.clone());
            }
        }
        let words = words.join(" ").to_lowercase();
        for banned in ["vehicle", "car "] {
            assert!(
                !words.contains(banned),
                "no node claims {banned} on a rodeo"
            );
        }
        assert!(
            words.contains("the shoot's subjects") || words.contains("main subject"),
            "the detector and sharpness nodes use the album's own subject"
        );
        let consequence = node(&surface, "identify:vision")
            .controls
            .skip
            .consequence
            .clone()
            .unwrap();
        assert!(consequence.contains("subjects"));
        assert!(!consequence.to_lowercase().contains("vehicle"));
    }

    #[test]
    fn manage_shoot_exposes_ocr_decision_vision_toggles_wired_to_b1_settings() {
        let settings_ = resolved_settings(json!({
            "identify_ocr": false,
            "use_decider": false,
            "use_vlm": false,
            "moments_backend": "vlm",
            "read_plates": false,
            "read_numbers": false,
            "read_text": false,
        }));
        let surface = surface_with(
            nine_stages(&[]),
            SurfaceContext {
                settings: Some(&settings_),
                job_id: Some(7),
                ..SurfaceContext::default()
            },
        );
        assert_eq!(
            surface
                .toggles
                .iter()
                .map(|toggle| toggle.toggle.key)
                .collect::<Vec<_>>(),
            ["ocr", "decision", "vision"]
        );
        assert_eq!(
            surface
                .toggles
                .iter()
                .map(|toggle| toggle.toggle.settings_key)
                .collect::<Vec<_>>(),
            ["identify_ocr", "identify_decision", "use_vlm"]
        );
        // All three off for the greyed album.
        assert!(surface.toggles.iter().all(|toggle| !toggle.on));
        assert_eq!(
            STAGE_TOGGLES
                .iter()
                .map(|toggle| toggle.key)
                .collect::<Vec<_>>(),
            ["ocr", "decision", "vision"]
        );
    }
}
