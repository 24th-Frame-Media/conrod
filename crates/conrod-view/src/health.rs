//! One readiness model for the whole app: the health badge, its popover and
//! Library's Setup card all read these helpers. A model row's `file` is `vlm`
//! when it is a vision service (Ollama, OpenRouter, …), not a file Library's
//! "Install missing" can fetch.
//!
//! Port of `frontend/src/lib/health.mjs`.

use crate::engine_text::engine_text_str;
use crate::i18n::t;
use crate::types::{ModelInfo, Task};

const VISION: &str = "vlm";

/// The engine's model rows, grouped by what can be done about them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModelGroups {
    pub local: Vec<ModelInfo>,
    pub optional: Vec<ModelInfo>,
    pub vision: Vec<ModelInfo>,
}

/// Group the engine's model rows by what can be done about them.
pub fn model_groups(models: Option<&[ModelInfo]>) -> ModelGroups {
    let mut groups = ModelGroups::default();
    for model in models.unwrap_or(&[]) {
        if model.file == VISION {
            groups.vision.push(model.clone());
        } else if model.optional == Some(true) {
            groups.optional.push(model.clone());
        } else {
            groups.local.push(model.clone());
        }
    }
    groups
}

/// The rows Library's "Install missing" may fetch: Conrod's own required
/// models, never a vision service.
pub fn installable_models(models: Option<&[ModelInfo]>) -> Vec<ModelInfo> {
    model_groups(models)
        .local
        .into_iter()
        .filter(|model| !model.ready)
        .collect()
}

fn detail_off(model: &ModelInfo) -> bool {
    model
        .detail
        .as_deref()
        .map(|detail| detail.to_lowercase().contains("disabled in settings"))
        .unwrap_or(false)
}

/// A row's short state word, in the same words everywhere.
pub fn model_word(model: &ModelInfo) -> String {
    if model.file == VISION && detail_off(model) {
        return t("Off in Settings", None, None);
    }
    if model.ready {
        return t("Ready", None, None);
    }
    if model.optional == Some(true) {
        return t("Optional", None, None);
    }
    if model.file == VISION {
        return t("Unavailable", None, None);
    }
    t("Not downloaded", None, None)
}

fn starts_with_word(label: &str, phrase: &str) -> bool {
    let lowered = label.to_lowercase();
    let phrase = phrase.to_lowercase();
    if !lowered.starts_with(&phrase) {
        return false;
    }
    match lowered[phrase.len()..].chars().next() {
        Some(ch) => !(ch.is_alphanumeric() || ch == '_'),
        None => true,
    }
}

/// The task label without its album suffix, as the title bar has always shown
/// it.
pub fn work_label(label: &str) -> String {
    if label.starts_with("Identifying") {
        return t("Identifying", None, None);
    }
    if label.starts_with("Grouping") {
        return t("Grouping", None, None);
    }
    if label.starts_with("Culling") {
        return t("Culling", None, None);
    }
    if label.starts_with("Loading") {
        return t("Loading", None, None);
    }
    // Tolerate a stray U+00C2 before the middle dot: a double-encoded separator
    // (U+00C2 U+00B7) once shipped in task labels and must not leak into the
    // badge.
    strip_album_suffix(label)
}

/// Strip a trailing ` · album 12` (also `–`, `-`, and the double-encoded
/// `Â·`), case-insensitively, keeping everything before it.
fn strip_album_suffix(label: &str) -> String {
    let chars: Vec<char> = label.chars().collect();
    let n = chars.len();
    // trailing digits
    let mut i = n;
    while i > 0 && chars[i - 1].is_ascii_digit() {
        i -= 1;
    }
    if i == n {
        return label.to_string();
    }
    // at least one space before the digits
    let mut j = i;
    while j > 0 && chars[j - 1].is_whitespace() {
        j -= 1;
    }
    if j == i || j < 5 {
        return label.to_string();
    }
    // "album"
    let word: String = chars[j - 5..j].iter().collect();
    if !word.eq_ignore_ascii_case("album") {
        return label.to_string();
    }
    // optional spaces before the separator
    let mut k = j - 5;
    while k > 0 && chars[k - 1].is_whitespace() {
        k -= 1;
    }
    if k == 0 {
        return label.to_string();
    }
    let mut cut = match chars[k - 1] {
        '·' => k - 1,
        '–' | '-' => k - 1,
        _ => return label.to_string(),
    };
    if chars[k - 1] == '·' && cut > 0 && chars[cut - 1] == '\u{00C2}' {
        cut -= 1;
    }
    while cut > 0 && chars[cut - 1].is_whitespace() {
        cut -= 1;
    }
    chars[..cut].iter().collect()
}

/// The write of an album's files that somebody asked for.
pub const EXPORT: &str = "Writing metadata";
/// The one that follows a scan by itself.
pub const WRITE_AFTER_SCAN: &str = "Applying stars and picks";

/// A write of an album's files, whoever asked for it.
pub fn is_file_write(task: &Task) -> bool {
    starts_with_word(&task.label, EXPORT) || starts_with_word(&task.label, WRITE_AFTER_SCAN)
}

/// A failed per-file write task: stars or a label for one frame could not be
/// written.
pub fn is_file_write_failure(task: &Task) -> bool {
    task.state == "failed" && is_file_write(task)
}

/// A per-file failure belongs to its album: an unreadable photo, a failed XMP
/// write, or a preview that could not be made for one frame must not paint the
/// whole app red after the album is forgotten.
pub fn is_per_file_failure(task: &Task) -> bool {
    is_file_write_failure(task)
        || (task.state == "failed"
            && (starts_with_word(&task.label, "Skipped")
                || starts_with_word(&task.label, "Loading preview")))
}

/// A readiness badge: tone class, label and detail.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HealthStatus {
    pub tone: &'static str,
    pub label: String,
    pub detail: String,
}

fn vision_detail(rows: &[ModelInfo]) -> String {
    if rows.iter().any(detail_off) {
        return t(
            "Vision is switched off in Settings; Conrod reads plates and numbers only.",
            None,
            None,
        );
    }
    match rows
        .iter()
        .find(|row| !row.ready)
        .and_then(|row| row.detail.clone())
    {
        Some(reason) if !reason.is_empty() => t(
            "Photo reading is not working: {reason}",
            Some(&[("reason", reason)]),
            None,
        ),
        _ => t("Nothing is set up to read photos.", None, None),
    }
}

/// `{ tone, label, detail }`: task state first (Running, Paused, Error), then
/// setup. Missing required models are "Setup needed"; a vision service that is
/// off or down is the amber "Ready · photos not read". Optional models never
/// change the badge. A per-file XMP write failure is not a setup failure and
/// not a run-wide failure: it stays on the album's row.
pub fn health_status(tasks: Option<&[Task]>, models: Option<&[ModelInfo]>) -> HealthStatus {
    if let Some(active) = tasks
        .unwrap_or(&[])
        .iter()
        .find(|task| task.state == "running" || task.state == "paused")
    {
        let paused = active.state == "paused";
        return HealthStatus {
            tone: if paused { "warn" } else { "busy" },
            label: if paused {
                t("Paused", None, None)
            } else {
                engine_text_str(&work_label(&active.label))
            },
            detail: if !active.detail.is_empty() {
                active.detail.clone()
            } else {
                active.error.clone().unwrap_or_default()
            },
        };
    }
    if let Some(failed) = tasks
        .unwrap_or(&[])
        .iter()
        .find(|task| task.state == "failed" && !is_per_file_failure(task))
    {
        return HealthStatus {
            tone: "error",
            label: t("Failed", None, None),
            detail: failed
                .error
                .clone()
                .filter(|error| !error.is_empty())
                .unwrap_or_else(|| failed.label.clone()),
        };
    }

    let groups = model_groups(models);
    let missing: Vec<&ModelInfo> = groups.local.iter().filter(|model| !model.ready).collect();
    if !missing.is_empty() {
        return HealthStatus {
            tone: "warn",
            label: t("Setup needed", None, None),
            detail: format!(
                "{} of {} models are not downloaded yet. Get them in Settings → Advanced.",
                missing.len(),
                groups.local.len()
            ),
        };
    }
    let vision_off = !groups.vision.is_empty()
        && !groups
            .vision
            .iter()
            .any(|model| model.ready && !detail_off(model));
    if vision_off {
        return HealthStatus {
            tone: "warn",
            label: t("Ready · photos not read", None, None),
            detail: vision_detail(&groups.vision),
        };
    }
    HealthStatus {
        tone: "ok",
        label: t("Ready", None, None),
        detail: String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(name: &str, file: &str, ready: bool) -> ModelInfo {
        ModelInfo {
            name: name.to_string(),
            file: file.to_string(),
            ready,
            ..Default::default()
        }
    }

    fn models() -> Vec<ModelInfo> {
        vec![
            model("Detector", "yolo.onnx", true),
            model("ExifTool", "exiftool", false),
            ModelInfo {
                optional: Some(true),
                ..model("Decision model", "decider", false)
            },
            ModelInfo {
                detail: Some("Ollama unavailable".into()),
                ..model("Vision model", "vlm", false)
            },
        ]
    }

    #[test]
    fn groups_split_conrod_models_from_opt_in_models_and_vision_services() {
        let groups = model_groups(Some(&models()));
        let names = |rows: &[ModelInfo]| rows.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&groups.local), ["Detector", "ExifTool"]);
        assert_eq!(names(&groups.optional), ["Decision model"]);
        assert_eq!(names(&groups.vision), ["Vision model"]);
    }

    #[test]
    fn install_missing_never_offers_a_vision_service_or_an_opt_in_model() {
        let names = |rows: Vec<ModelInfo>| rows.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(installable_models(Some(&models()))), ["ExifTool"]);
        let all = models();
        assert!(installable_models(Some(&[all[3].clone(), all[2].clone()])).is_empty());
    }

    #[test]
    fn health_badge_says_setup_needed_for_a_missing_required_model_not_for_optional_ones() {
        let setup = health_status(None, Some(&models()));
        assert_eq!(setup.label, "Setup needed");
        assert_eq!(setup.tone, "warn");
        let all = models();
        let optional_only = health_status(None, Some(&[all[0].clone(), all[2].clone()]));
        assert_eq!(optional_only.label, "Ready");
        assert_eq!(optional_only.tone, "ok");
    }

    #[test]
    fn a_configured_vision_service_that_is_off_is_amber_ready_photos_not_read() {
        let all = models();
        let status = health_status(None, Some(&[all[0].clone(), all[3].clone()]));
        assert_eq!(status.label, "Ready · photos not read");
        assert_eq!(status.tone, "warn");
        assert!(status.detail.contains("Photo reading is not working"));
        assert_eq!(model_word(&all[3]), "Unavailable");
    }

    #[test]
    fn vision_disabled_in_settings_is_the_same_amber_state_worded_as_not_read() {
        let disabled = ModelInfo {
            detail: Some("Disabled in settings".into()),
            ..model("Vision model", "vlm", true)
        };
        let status = health_status(None, Some(&[models()[0].clone(), disabled.clone()]));
        assert_eq!(status.label, "Ready · photos not read");
        assert_eq!(model_word(&disabled), "Off in Settings");
    }

    #[test]
    fn running_and_paused_tasks_win_over_model_setup_a_failed_task_is_error() {
        let running = health_status(
            Some(&[Task {
                id: 1,
                label: "Scanning Bathurst · album 3".into(),
                state: "running".into(),
                detail: "IMG_1.CR3".into(),
                ..Default::default()
            }]),
            Some(&models()),
        );
        assert_eq!(running.label, "Scanning Bathurst");
        assert_eq!(running.tone, "busy");
        let paused = health_status(
            Some(&[Task {
                id: 1,
                label: "Scanning Bathurst".into(),
                state: "paused".into(),
                ..Default::default()
            }]),
            Some(&models()),
        );
        assert_eq!(paused.label, "Paused");
        assert_eq!(paused.tone, "warn");
        let failed = health_status(
            Some(&[Task {
                id: 2,
                label: "Grouping".into(),
                state: "failed".into(),
                error: Some("disk full".into()),
                ..Default::default()
            }]),
            Some(&models()),
        );
        assert_eq!(failed.label, "Failed");
        assert_eq!(failed.tone, "error");
    }

    #[test]
    fn a_per_file_xmp_write_failure_stays_on_its_album_row_never_on_setup() {
        let write = Task {
            id: 3,
            label: "Writing metadata · album 6".into(),
            state: "failed".into(),
            error: Some("/photos/IMG_1.CR3: Permission denied (os error 13)".into()),
            ..Default::default()
        };
        assert!(is_file_write_failure(&write));
        assert!(!is_file_write_failure(&Task {
            id: 4,
            label: "Grouping".into(),
            state: "failed".into(),
            ..Default::default()
        }));
        let skipped = Task {
            id: 5,
            label: "Skipped /photos/bad.CR3".into(),
            state: "failed".into(),
            ..Default::default()
        };
        let preview = Task {
            id: 7,
            label: "Loading preview".into(),
            state: "failed".into(),
            error: Some("/photos/bad.CR3: no JPEG preview found".into()),
            ..Default::default()
        };
        assert!(is_per_file_failure(&skipped));
        assert!(is_per_file_failure(&preview));
        assert!(is_per_file_failure(&write));
        assert!(!is_per_file_failure(&Task {
            id: 6,
            label: "Scanning".into(),
            state: "failed".into(),
            ..Default::default()
        }));
        // The six setup checks are all present, so the badge must not read Failed.
        let healthy = [models()[0].clone(), model("ExifTool", "exiftool", true)];
        let status = health_status(Some(&[write]), Some(&healthy));
        assert_eq!(status.label, "Ready");
        assert_eq!(status.tone, "ok");
        let status = health_status(Some(&[preview]), Some(&healthy));
        assert_eq!(status.label, "Ready");
        assert_eq!(status.tone, "ok");
    }

    #[test]
    fn work_label_drops_the_album_suffix_and_keeps_the_stage_word() {
        assert_eq!(
            work_label("Scanning Bathurst 1000 · album 3"),
            "Scanning Bathurst 1000"
        );
        assert_eq!(work_label("Identifying · album 4"), "Identifying");
        assert_eq!(work_label("Grouping Bathurst"), "Grouping");
        // A double-encoded middle dot (Â·) must never leave a stray U+00C2 in the badge.
        assert_eq!(
            work_label("Rerunning detect \u{00C2}· album 5"),
            "Rerunning detect"
        );
    }
}
