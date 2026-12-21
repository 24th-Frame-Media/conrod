//! What the splash shows while the engine starts: the running step, the
//! finished ones, a bar.
//!
//! The engine sends one snapshot shape both as the `startup-progress` event and
//! from the `startup_status` command, so the splash can always replace what it
//! holds.
//!
//! Port of `frontend/src/lib/startup.mjs`.

use serde_json::Value;

use crate::i18n::t;
use crate::types::{StartupModel, StartupStatus, StartupStep};

/// Finished steps listed under the bar.
pub const STARTUP_MAX_VISIBLE: usize = 5;
/// The splash never outlasts this on a stuck start-up step; the app opens
/// anyway.
pub const STARTUP_LIMIT_MS: f64 = 5000.0;

fn count(value: Option<&Value>) -> i64 {
    match value.and_then(Value::as_f64) {
        Some(n) if n.is_finite() && n > 0.0 => n.floor() as i64,
        _ => 0,
    }
}

fn text(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn model_of(raw: Option<&Value>) -> Option<StartupModel> {
    let model = raw?;
    if !model.is_object() {
        return None;
    }
    let file = text(model.get("file"))?;
    Some(StartupModel {
        name: text(model.get("name")).unwrap_or_default(),
        file,
        bytes: model.get("bytes").and_then(Value::as_i64),
    })
}

fn step_of(raw: Option<&Value>) -> Option<StartupStep> {
    let raw = raw?;
    if !raw.is_object() {
        return None;
    }
    let label = text(raw.get("label"))?;
    Some(StartupStep {
        step: text(raw.get("step")).unwrap_or_else(|| label.clone()),
        label,
        detail: text(raw.get("detail")),
        error: text(raw.get("error")),
        model: model_of(raw.get("model")),
    })
}

/// Whatever the engine sent, as a snapshot the splash can trust, or `None` when
/// it is not one.
pub fn normalize_startup(raw: Option<&Value>) -> Option<StartupStatus> {
    let raw = raw?;
    let now = step_of(Some(raw))?;
    let completed = raw
        .get("completed")
        .and_then(Value::as_array)
        .map(|steps| {
            steps
                .iter()
                .filter_map(|step| step_of(Some(step)))
                .collect()
        })
        .unwrap_or_default();
    Some(StartupStatus {
        step: now.step,
        label: now.label,
        detail: now.detail,
        error: now.error,
        model: now.model,
        done: count(raw.get("done")),
        total: count(raw.get("total")),
        ready: raw.get("ready").and_then(Value::as_bool).unwrap_or(false),
        completed,
    })
}

/// How full the bar is, 0 to 1, or `None` when the engine has not said how many
/// steps there are.
pub fn startup_fraction(status: Option<&StartupStatus>) -> Option<f64> {
    let status = status?;
    if status.total <= 0 {
        return None;
    }
    Some((status.done as f64 / status.total as f64).clamp(0.0, 1.0))
}

/// `2 / 5` beside the headline, or nothing while the total is unknown.
pub fn startup_count(status: Option<&StartupStatus>) -> String {
    let Some(status) = status else {
        return String::new();
    };
    if status.total <= 0 {
        return String::new();
    }
    format!("{} / {}", status.done.min(status.total), status.total)
}

/// The line the splash says right now.
pub fn startup_headline(status: Option<&StartupStatus>) -> String {
    match status {
        Some(status) if !status.label.is_empty() => status.label.clone(),
        _ => t("Starting", None, None),
    }
}

/// `1.4 MB`, `38 MB`, `6.5 GB`; empty when the size is unknown.
pub fn size_text(bytes: Option<f64>) -> String {
    let Some(bytes) = bytes.filter(|bytes| bytes.is_finite() && *bytes > 0.0) else {
        return String::new();
    };
    let units = ["B", "KB", "MB", "GB"];
    let mut n = bytes;
    let mut i = 0;
    while n >= 1000.0 && i < units.len() - 1 {
        n /= 1000.0;
        i += 1;
    }
    let number = if n >= 100.0 || i == 0 {
        format!("{}", n.round() as i64)
    } else {
        let one_dp = format!("{n:.1}");
        one_dp.trim_end_matches(".0").to_string()
    };
    format!("{number} {}", units[i])
}

/// The model a step is about: its plain name, its file (shown in mono) and its
/// size.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelParts {
    pub name: String,
    pub file: String,
    pub size: String,
}

pub fn model_parts(model: Option<&StartupModel>) -> Option<ModelParts> {
    let model = model?;
    let file = model.file.trim();
    if file.is_empty() {
        return None;
    }
    Some(ModelParts {
        name: model.name.trim().to_string(),
        file: file.to_string(),
        size: size_text(model.bytes.map(|bytes| bytes as f64)),
    })
}

/// One finished-step line under the bar.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VisibleStep {
    pub key: String,
    pub label: String,
    pub detail: String,
    pub tone: &'static str,
}

/// The newest `max` finished steps, oldest first, each marked `ok` or `warn`
/// (an error shows amber).
pub fn visible_steps(status: Option<&StartupStatus>, max: usize) -> Vec<VisibleStep> {
    let done = status
        .map(|status| status.completed.as_slice())
        .unwrap_or(&[]);
    let from = done.len().saturating_sub(max);
    done[from..]
        .iter()
        .map(|step| VisibleStep {
            key: step.step.clone(),
            label: step.label.clone(),
            detail: step
                .error
                .clone()
                .or_else(|| step.detail.clone())
                .unwrap_or_default(),
            tone: if step.error.is_some() { "warn" } else { "ok" },
        })
        .collect()
}

/// Whether the splash may leave: start-up finished, or its status is
/// unavailable, or it took too long.
pub fn startup_settled(
    status: Option<&StartupStatus>,
    unavailable: bool,
    waited_ms: f64,
    limit_ms: f64,
) -> bool {
    unavailable || status.map(|status| status.ready).unwrap_or(false) || waited_ms >= limit_ms
}

fn mock_file() -> StartupModel {
    StartupModel {
        name: t("Car and person detector", None, None),
        file: "yolo11s-960.onnx".to_string(),
        bytes: Some(38_400_000),
    }
}

/// The steps the mock plays; mirrors what the engine really runs at start.
pub fn mock_steps() -> Vec<StartupStep> {
    vec![
        StartupStep {
            step: "library".into(),
            label: t("Opening your library", None, None),
            detail: Some("3 albums".into()),
            ..Default::default()
        },
        StartupStep {
            step: "albums".into(),
            label: t("Checking for unfinished scans", None, None),
            detail: Some("Nothing to resume".into()),
            ..Default::default()
        },
        StartupStep {
            step: "models".into(),
            label: t("Checking models", None, None),
            detail: Some("All 11 models are on disk".into()),
            model: Some(mock_file()),
            ..Default::default()
        },
        StartupStep {
            step: "exiftool".into(),
            label: t("Looking for ExifTool", None, None),
            detail: Some("Bundled with Conrod".into()),
            ..Default::default()
        },
        StartupStep {
            step: "gpu".into(),
            label: t("Checking the graphics card", None, None),
            detail: Some("NVIDIA GeForce RTX 4070, 12 GB".into()),
            ..Default::default()
        },
    ]
}

/// Dev mock: what start-up looks like `elapsed_ms` into a run of `duration_ms`
/// (even steps).
pub fn mock_startup(elapsed_ms: f64, duration_ms: f64) -> StartupStatus {
    let steps = mock_steps();
    let each = duration_ms / steps.len() as f64;
    let index = if each > 0.0 {
        ((elapsed_ms / each).floor() as i64).clamp(0, steps.len() as i64) as usize
    } else {
        steps.len()
    };
    let completed: Vec<StartupStep> = steps[..index]
        .iter()
        .map(|step| StartupStep {
            model: None,
            ..step.clone()
        })
        .collect();
    let total = steps.len() as i64;
    if index >= steps.len() {
        return StartupStatus {
            step: "ready".into(),
            label: t("Ready", None, None),
            done: total,
            total,
            ready: true,
            completed,
            ..Default::default()
        };
    }
    let now = &steps[index];
    StartupStatus {
        step: now.step.clone(),
        label: now.label.clone(),
        detail: None,
        model: now.model.clone(),
        error: None,
        done: index as i64,
        total,
        ready: false,
        completed,
    }
}

/// Of two snapshots, the one further along: an event and a `startup_status`
/// answer can arrive in either order.
pub fn newer_startup(
    prev: Option<&StartupStatus>,
    next: Option<&StartupStatus>,
) -> Option<StartupStatus> {
    let Some(next) = next else {
        return prev.cloned();
    };
    let Some(prev) = prev else {
        return Some(next.clone());
    };
    if prev.ready && !next.ready {
        return Some(prev.clone());
    }
    if next.ready || next.completed.len() >= prev.completed.len() {
        Some(next.clone())
    } else {
        Some(prev.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn step(id: &str) -> StartupStep {
        StartupStep {
            step: id.to_string(),
            label: format!("Step {id}"),
            ..Default::default()
        }
    }

    fn snap() -> StartupStatus {
        StartupStatus {
            step: "b".into(),
            label: "Step b".into(),
            done: 1,
            total: 5,
            ready: false,
            completed: vec![step("a")],
            ..Default::default()
        }
    }

    #[test]
    fn the_bar_is_determinate_once_the_total_is_known_and_clamped() {
        assert_eq!(startup_fraction(Some(&snap())), Some(0.2));
        assert_eq!(
            startup_fraction(Some(&StartupStatus {
                done: 9,
                total: 5,
                ..snap()
            })),
            Some(1.0)
        );
        assert_eq!(
            startup_fraction(Some(&StartupStatus { total: 0, ..snap() })),
            None
        );
        assert_eq!(startup_fraction(None), None);
        assert_eq!(
            startup_count(Some(&StartupStatus {
                done: 2,
                total: 5,
                ..snap()
            })),
            "2 / 5"
        );
        assert_eq!(
            startup_count(Some(&StartupStatus { total: 0, ..snap() })),
            ""
        );
    }

    #[test]
    fn the_headline_is_the_running_step_or_starting_before_the_engine_says_anything() {
        assert_eq!(startup_headline(Some(&snap())), "Step b");
        assert_eq!(startup_headline(None), "Starting");
    }

    #[test]
    fn only_the_newest_few_finished_steps_show_oldest_first_and_an_error_turns_one_amber() {
        let completed: Vec<StartupStep> = ["a", "b", "c", "d", "e", "f", "g"]
            .into_iter()
            .map(step)
            .collect();
        let lines = visible_steps(
            Some(&StartupStatus {
                completed: completed.clone(),
                ..snap()
            }),
            STARTUP_MAX_VISIBLE,
        );
        assert_eq!(lines.len(), STARTUP_MAX_VISIBLE);
        assert_eq!(
            lines
                .iter()
                .map(|line| line.key.clone())
                .collect::<Vec<_>>(),
            ["c", "d", "e", "f", "g"]
        );
        assert_eq!(
            visible_steps(
                Some(&StartupStatus {
                    completed: completed.clone(),
                    ..snap()
                }),
                2
            )
            .iter()
            .map(|line| line.key.clone())
            .collect::<Vec<_>>(),
            ["f", "g"]
        );
        let mixed = visible_steps(
            Some(&StartupStatus {
                completed: vec![
                    StartupStep {
                        detail: Some("3 albums".into()),
                        ..step("a")
                    },
                    StartupStep {
                        error: Some("Could not check: disk".into()),
                        ..step("b")
                    },
                ],
                ..snap()
            }),
            STARTUP_MAX_VISIBLE,
        );
        assert_eq!(
            mixed
                .iter()
                .map(|line| (line.tone, line.detail.clone()))
                .collect::<Vec<_>>(),
            [
                ("ok", "3 albums".to_string()),
                ("warn", "Could not check: disk".to_string())
            ]
        );
        assert!(visible_steps(None, STARTUP_MAX_VISIBLE).is_empty());
    }

    #[test]
    fn a_model_is_named_by_its_plain_name_file_and_size_no_file_means_no_model_line() {
        assert_eq!(
            model_parts(Some(&StartupModel {
                name: "Car and person detector".into(),
                file: "yolo11s-960.onnx".into(),
                bytes: Some(38_400_000),
            })),
            Some(ModelParts {
                name: "Car and person detector".into(),
                file: "yolo11s-960.onnx".into(),
                size: "38.4 MB".into(),
            })
        );
        assert_eq!(
            model_parts(Some(&StartupModel {
                name: String::new(),
                file: "x.onnx".into(),
                bytes: None,
            })),
            Some(ModelParts {
                name: String::new(),
                file: "x.onnx".into(),
                size: String::new(),
            })
        );
        assert_eq!(
            model_parts(Some(&StartupModel {
                name: "Detector".into(),
                ..Default::default()
            })),
            None
        );
        assert_eq!(model_parts(None), None);
        assert_eq!(size_text(Some(512.0)), "512 B");
        assert_eq!(size_text(Some(6_500_000_000.0)), "6.5 GB");
        assert_eq!(size_text(Some(120_000_000.0)), "120 MB");
        assert_eq!(size_text(Some(0.0)), "");
        assert_eq!(size_text(None), "");
    }

    #[test]
    fn the_engine_payload_is_normalised_and_junk_is_rejected() {
        let raw = json!({
            "step": "models", "label": "Checking models", "detail": null, "model": { "name": "Detector", "file": "detector.onnx", "bytes": 5 }, "error": null,
            "done": 2, "total": 5, "ready": false, "completed": [{ "step": "library", "label": "Opening your library", "detail": "3 albums", "model": null, "error": null }, { "nope": true }],
        });
        let s = normalize_startup(Some(&raw)).expect("snapshot");
        assert_eq!(s.step, "models");
        assert_eq!(
            s.model.as_ref().map(|model| model.file.as_str()),
            Some("detector.onnx")
        );
        assert_eq!(s.completed.len(), 1);
        assert_eq!(s.completed[0].detail.as_deref(), Some("3 albums"));
        assert_eq!(normalize_startup(Some(&Value::Null)), None);
        assert_eq!(normalize_startup(Some(&json!({"label": "  "}))), None);
        assert_eq!(normalize_startup(Some(&json!("x"))), None);
        assert_eq!(
            normalize_startup(Some(&json!({
                "label": "Ready", "done": -3, "total": "x", "completed": "no"
            })))
            .map(|snapshot| snapshot.total),
            Some(0)
        );
    }

    #[test]
    fn an_older_snapshot_never_replaces_a_newer_one_whichever_way_they_arrive() {
        let early = StartupStatus {
            completed: vec![step("a")],
            ..snap()
        };
        let later = StartupStatus {
            completed: vec![step("a"), step("b")],
            ..snap()
        };
        let done = StartupStatus {
            ready: true,
            completed: vec![step("a"), step("b"), step("c")],
            ..snap()
        };
        assert_eq!(newer_startup(None, Some(&early)), Some(early.clone()));
        assert_eq!(
            newer_startup(Some(&later), Some(&early)),
            Some(later.clone())
        );
        assert_eq!(
            newer_startup(Some(&early), Some(&later)),
            Some(later.clone())
        );
        assert_eq!(newer_startup(Some(&done), Some(&later)), Some(done.clone()));
        assert_eq!(newer_startup(Some(&later), Some(&done)), Some(done.clone()));
        assert_eq!(newer_startup(Some(&later), None), Some(later.clone()));
    }

    #[test]
    fn the_splash_leaves_when_start_up_is_done_unreadable_or_too_slow_and_never_earlier() {
        assert!(!startup_settled(
            Some(&snap()),
            false,
            0.0,
            STARTUP_LIMIT_MS
        ));
        assert!(!startup_settled(None, false, 0.0, STARTUP_LIMIT_MS));
        assert!(startup_settled(
            Some(&StartupStatus {
                ready: true,
                ..snap()
            }),
            false,
            0.0,
            STARTUP_LIMIT_MS
        ));
        assert!(startup_settled(None, true, 0.0, STARTUP_LIMIT_MS));
        assert!(!startup_settled(
            Some(&snap()),
            false,
            STARTUP_LIMIT_MS - 1.0,
            STARTUP_LIMIT_MS
        ));
        assert!(startup_settled(
            Some(&snap()),
            false,
            STARTUP_LIMIT_MS,
            STARTUP_LIMIT_MS
        ));
    }

    #[test]
    fn the_mock_plays_the_five_steps_over_two_seconds_then_is_ready() {
        let at = |ms: f64| mock_startup(ms, 2000.0);
        assert_eq!(at(0.0).done, 0);
        assert_eq!(at(0.0).label, mock_steps()[0].label);
        assert_eq!(at(0.0).total, mock_steps().len() as i64);
        assert_eq!(at(500.0).completed.len(), 1);
        // The held frame (1 s) is on the model check, with a model to show.
        let held = at(1000.0);
        assert_eq!(held.step, "models");
        assert_eq!(
            held.model.as_ref().map(|model| model.file.as_str()),
            Some("yolo11s-960.onnx")
        );
        assert_eq!(
            held.completed
                .iter()
                .map(|step| step.step.clone())
                .collect::<Vec<_>>(),
            ["library", "albums"]
        );
        let end = at(2000.0);
        assert!(end.ready);
        assert_eq!(end.done, end.total);
        assert_eq!(end.completed.len(), mock_steps().len());
        assert!(at(99999.0).ready);
        assert_eq!(at(-5.0).done, 0);
        assert!(at(1999.0).completed.len() < at(2000.0).completed.len());
    }
}
