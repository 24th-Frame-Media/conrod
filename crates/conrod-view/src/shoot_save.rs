//! Saving Shoot Settings: several engine calls in order, stopping at the first
//! failure and saying exactly what was saved and what was not.
//!
//! Port of `frontend/src/lib/shootSave.mjs`. There is no single engine command
//! for the lot, so a half-finished save must never fail in silence. Pure: the
//! steps are plain closures, so the order and the wording are testable.

/// One step of a save: a label for the caller and the work to run.
pub struct SaveStep<'a> {
    pub label: &'a str,
    pub run: Box<dyn FnOnce() -> Result<(), String> + 'a>,
}

impl<'a> SaveStep<'a> {
    pub fn new(label: &'a str, run: impl FnOnce() -> Result<(), String> + 'a) -> SaveStep<'a> {
        SaveStep {
            label,
            run: Box::new(run),
        }
    }
}

/// The step that threw, and the engine's own plain reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveFailure {
    pub label: String,
    pub message: String,
}

/// What a save did: the steps that completed, the one that failed, the ones
/// never started.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SaveOutcome {
    pub saved: Vec<String>,
    pub failed: Option<SaveFailure>,
    pub not_run: Vec<String>,
}

/// Plain label for a detector or reader switch key.
pub fn feature_label(key: Option<&str>) -> String {
    let words = key
        .unwrap_or("")
        .replace(['_', '-'], " ")
        .trim()
        .to_string();
    if words.is_empty() {
        return "Setting".to_string();
    }
    let mut chars = words.chars();
    let first = chars.next().unwrap_or_default();
    format!("{}{}", first.to_uppercase(), chars.as_str())
}

fn reason_of(error: &str) -> String {
    let reason = error.trim();
    let reason = reason.strip_prefix("Error:").unwrap_or(reason).trim();
    if reason.is_empty() {
        "No reason given".to_string()
    } else {
        reason.to_string()
    }
}

/// Run `steps` in order and stop at the first failure. Returns the steps that
/// completed, the one that threw, and the ones never started.
pub fn run_save_steps(steps: Vec<SaveStep<'_>>) -> SaveOutcome {
    let mut saved: Vec<String> = Vec::new();
    let labels: Vec<&str> = steps.iter().map(|step| step.label).collect();
    for (index, step) in steps.into_iter().enumerate() {
        match (step.run)() {
            Ok(()) => saved.push(step.label.to_string()),
            Err(error) => {
                return SaveOutcome {
                    saved,
                    failed: Some(SaveFailure {
                        label: step.label.to_string(),
                        message: reason_of(&error),
                    }),
                    not_run: labels[index + 1..].iter().map(|l| l.to_string()).collect(),
                }
            }
        }
    }
    SaveOutcome {
        saved,
        failed: None,
        not_run: Vec::new(),
    }
}

/// The one visible sentence for a save that did not finish; `''` when
/// everything saved.
pub fn save_failure_message(outcome: Option<&SaveOutcome>) -> String {
    let Some(outcome) = outcome else {
        return String::new();
    };
    let Some(failed) = &outcome.failed else {
        return String::new();
    };
    let sentence = |text: &str| {
        if text.ends_with('.') || text.ends_with('!') || text.ends_with('?') {
            text.to_string()
        } else {
            format!("{text}.")
        }
    };
    let mut parts = vec![sentence(&format!(
        "{} could not be saved: {}",
        failed.label, failed.message
    ))];
    parts.push(if outcome.saved.is_empty() {
        "Nothing was changed.".to_string()
    } else {
        format!("Already saved: {}.", outcome.saved.join(", "))
    });
    if !outcome.not_run.is_empty() {
        parts.push(format!("Not applied: {}.", outcome.not_run.join(", ")));
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn a_half_finished_save_names_what_saved_and_what_did_not() {
        let ran = RefCell::new(Vec::new());
        let outcome = run_save_steps(vec![
            SaveStep::new("Shoot settings", || {
                ran.borrow_mut().push("Shoot settings".to_string());
                Ok(())
            }),
            SaveStep::new("Plates", || {
                ran.borrow_mut().push("Plates".to_string());
                Err("Error: regroup refused while a scan runs".into())
            }),
            SaveStep::new("Regroup bursts", || {
                ran.borrow_mut().push("Regroup bursts".to_string());
                Ok(())
            }),
        ]);
        // Nothing runs after the failure.
        assert_eq!(*ran.borrow(), ["Shoot settings", "Plates"]);
        assert_eq!(outcome.saved, ["Shoot settings"]);
        assert_eq!(
            outcome.failed,
            Some(SaveFailure {
                label: "Plates".into(),
                message: "regroup refused while a scan runs".into(),
            })
        );
        assert_eq!(outcome.not_run, ["Regroup bursts"]);
        let message = save_failure_message(Some(&outcome));
        assert!(message.contains("Plates could not be saved: regroup refused while a scan runs."));
        assert!(message.contains("Already saved: Shoot settings."));
        assert!(message.contains("Not applied: Regroup bursts."));
    }

    #[test]
    fn a_clean_save_reports_nothing_and_a_first_step_failure_says_nothing_changed() {
        let outcome = run_save_steps(vec![
            SaveStep::new("a", || Ok(())),
            SaveStep::new("b", || Ok(())),
        ]);
        assert_eq!(
            outcome,
            SaveOutcome {
                saved: vec!["a".into(), "b".into()],
                failed: None,
                not_run: Vec::new(),
            }
        );
        assert_eq!(save_failure_message(Some(&outcome)), "");
        let first = run_save_steps(vec![SaveStep::new("Shoot settings", || {
            Err("disk full.".into())
        })]);
        assert_eq!(
            save_failure_message(Some(&first)),
            "Shoot settings could not be saved: disk full. Nothing was changed."
        );
        assert_eq!(feature_label(Some("read_plates")), "Read plates");
        assert_eq!(feature_label(Some("")), "Setting");
    }
}
