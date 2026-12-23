//! Running one pipeline stage again on a finished album: the plain labels, the
//! busy/running state read from the engine's operation keys, and the done toast.
//!
//! Port of `frontend/src/lib/rerun.mjs`.

use crate::engine_text::engine_text;
use crate::i18n::{t, tx};

/// The stages a rerun can name, in the order the scan runs them.
pub const RERUN_STAGES: [&str; 5] = ["detect", "rate", "identify", "moments", "pick"];

/// The operation-name prefix the engine gives every stage rerun
/// (`Rerunning detect:5`).
pub const RERUN_KIND: &str = "Rerunning";

/// The two plain labels of a stage: the vehicle shoot's words and the generic
/// shoot's words.
struct Labels {
    vehicles: &'static str,
    subjects: &'static str,
}

fn labels(stage: &str) -> Option<Labels> {
    let pair = match stage {
        "detect" => (tx("Find cars again"), tx("Find subjects again")),
        "rate" => (tx("Check sharpness again"), tx("Check sharpness again")),
        "identify" => (tx("Read cars again"), tx("Read subjects again")),
        "moments" => (tx("Judge moments again"), tx("Judge moments again")),
        "pick" => (
            tx("Pick best of bursts again"),
            tx("Pick best of bursts again"),
        ),
        _ => return None,
    };
    Some(Labels {
        vehicles: pair.0,
        subjects: pair.1,
    })
}

fn hint(stage: &str) -> Option<&'static str> {
    Some(match stage {
        "detect" => tx("Look for subjects in every photo again; your reads, stars and marks stay"),
        "rate" => tx("Re-measure sharpness from the pixels; a hand star is never lowered"),
        "identify" => tx("Read numbers, plates and details on the new subjects only"),
        "moments" => tx("Look at each keeper for a moment again, then choose the keepers"),
        "pick" => tx("Choose the best photo of each burst again; a hand pick always wins"),
        _ => return None,
    })
}

/// Whatever was stored (or nothing) becomes a stage the rest of the UI can
/// switch on, or `None`.
pub fn rerun_stage_of(value: Option<&str>) -> Option<&'static str> {
    let value = value?;
    RERUN_STAGES.iter().find(|stage| **stage == value).copied()
}

/// The plain button label for a stage. A shoot with no vehicles reads
/// "subjects", not "cars".
pub fn rerun_label(stage: Option<&str>, vehicles: bool) -> String {
    match rerun_stage_of(stage).and_then(labels) {
        Some(labels) => t(
            if vehicles {
                labels.vehicles
            } else {
                labels.subjects
            },
            None,
            None,
        ),
        None => t("Run again", None, None),
    }
}

/// The menu hint for a stage; an unknown stage has none.
pub fn rerun_hint(stage: Option<&str>) -> String {
    match rerun_stage_of(stage).and_then(hint) {
        Some(hint) => t(hint, None, None),
        None => String::new(),
    }
}

/// The engine operation key a stage rerun runs under.
pub fn rerun_key(stage: &str, job_id: i64) -> String {
    format!("{RERUN_KIND} {stage}:{job_id}")
}

/// The stage rerun running on this album right now, or `None`.
pub fn running_rerun(operations: Option<&[String]>, job_id: i64) -> Option<&'static str> {
    let suffix = format!(":{job_id}");
    let prefix = format!("{RERUN_KIND} ");
    for key in operations.unwrap_or(&[]) {
        if key.starts_with(&prefix) && key.ends_with(&suffix) {
            let start = RERUN_KIND.len() + 1;
            let end = key.len() - suffix.len();
            if start <= end {
                if let Some(stage) = rerun_stage_of(Some(&key[start..end])) {
                    return Some(stage);
                }
            }
        }
    }
    None
}

/// True when any stage rerun is running on any album: only one rerun at a time.
pub fn any_rerun_running(operations: Option<&[String]>) -> bool {
    let prefix = format!("{RERUN_KIND} ");
    operations
        .unwrap_or(&[])
        .iter()
        .any(|key| key.starts_with(&prefix))
}

/// Whether the album's cars are being put in groups again.
pub fn grouping_cars(operations: &[String], job_id: i64) -> bool {
    operations
        .iter()
        .any(|key| *key == format!("Grouping vehicles:{job_id}"))
}

/// The toast once a rerun finishes. The engine writes a plain count summary for
/// every stage but identify; identify gets a short done line.
pub fn rerun_done_text(stage: &str, detail: Option<&str>) -> String {
    let label = rerun_label(Some(stage), true);
    let text = detail.unwrap_or("").trim();
    if !text.is_empty() && rerun_stage_of(Some(stage)) != Some("identify") {
        return engine_text(Some(text));
    }
    t("{label}: done.", Some(&[("label", label)]), None)
}

/// The toast when a rerun starts (the work runs in the background).
pub fn rerun_started_text(stage: &str, vehicles: bool) -> String {
    t(
        "{label} started. Progress in Activity.",
        Some(&[("label", rerun_label(Some(stage), vehicles))]),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_five_stages_are_named_in_pipeline_order() {
        assert_eq!(
            RERUN_STAGES,
            ["detect", "rate", "identify", "moments", "pick"]
        );
        assert_eq!(rerun_stage_of(Some("moments")), Some("moments"));
        assert_eq!(rerun_stage_of(Some("group")), None);
        assert_eq!(rerun_stage_of(None), None);
    }

    #[test]
    fn each_stage_has_the_plain_label_the_photographer_asked_for() {
        assert_eq!(rerun_label(Some("detect"), true), "Find cars again");
        assert_eq!(rerun_label(Some("rate"), true), "Check sharpness again");
        assert_eq!(rerun_label(Some("identify"), true), "Read cars again");
        assert_eq!(rerun_label(Some("moments"), true), "Judge moments again");
        assert_eq!(rerun_label(Some("pick"), true), "Pick best of bursts again");
        assert_eq!(rerun_label(Some("nonsense"), true), "Run again");
    }

    #[test]
    fn a_shoot_with_no_vehicles_reads_subjects_not_cars() {
        assert_eq!(rerun_label(Some("detect"), false), "Find subjects again");
        assert_eq!(rerun_label(Some("identify"), false), "Read subjects again");
        assert_eq!(rerun_label(Some("rate"), false), "Check sharpness again");
        assert_eq!(
            rerun_label(Some("pick"), false),
            "Pick best of bursts again"
        );
    }

    #[test]
    fn every_stage_carries_a_hint_that_says_what_stays() {
        for stage in RERUN_STAGES {
            assert!(!rerun_hint(Some(stage)).is_empty(), "{stage}");
        }
        assert!(rerun_hint(Some("rate")).contains("hand star is never lowered"));
        assert!(rerun_hint(Some("pick")).contains("hand pick always wins"));
        assert!(rerun_hint(Some("detect")).contains("reads, stars and marks stay"));
        assert_eq!(rerun_hint(Some("nonsense")), "");
    }

    #[test]
    fn the_operation_key_matches_the_engine_and_reads_back_the_running_stage() {
        assert_eq!(rerun_key("moments", 5), "Rerunning moments:5");
        let ops = [
            "Identifying:5".to_string(),
            "Rerunning moments:5".to_string(),
        ];
        assert_eq!(running_rerun(Some(&ops), 5), Some("moments"));
        assert_eq!(
            running_rerun(Some(&ops), 6),
            None,
            "another album is not this one"
        );
        assert_eq!(
            running_rerun(Some(&["Identifying:5".to_string()]), 5),
            None,
            "a first identify is not a rerun"
        );
        assert_eq!(running_rerun(Some(&[]), 5), None);
        assert_eq!(running_rerun(None, 5), None);
        assert_eq!(
            running_rerun(Some(&["Rerunning bogus:5".to_string()]), 5),
            None,
            "an unknown stage is ignored"
        );
    }

    #[test]
    fn grouping_the_cars_is_told_apart_by_album() {
        let ops = ["Grouping vehicles:5".to_string()];
        assert!(grouping_cars(&ops, 5));
        assert!(!grouping_cars(&ops, 55));
        assert!(!grouping_cars(&[], 5));
    }

    #[test]
    fn only_one_rerun_at_a_time_any_rerun_anywhere_blocks_the_next() {
        assert!(any_rerun_running(Some(&["Rerunning detect:9".to_string()])));
        assert!(!any_rerun_running(Some(&[
            "Identifying:9".to_string(),
            "Writing metadata:2".to_string()
        ])));
        assert!(!any_rerun_running(Some(&[])));
        assert!(!any_rerun_running(None));
    }

    #[test]
    fn the_done_toast_carries_the_engine_counts_and_identify_gets_a_short_line() {
        assert_eq!(
            rerun_done_text(
                "moments",
                Some("Judged 214 frames · 3 moments found · 12 keepers")
            ),
            "Judged 214 photos · 3 moments found · 12 keepers"
        );
        assert_eq!(
            rerun_done_text(
                "pick",
                Some("Picked 40 keepers from 214 frames across 60 passes")
            ),
            "Picked 40 keepers from 214 photos in 60 bursts"
        );
        assert_eq!(
            rerun_done_text("identify", Some("Picking keepers")),
            "Read cars again: done."
        );
        assert_eq!(
            rerun_done_text("rate", Some("")),
            "Check sharpness again: done."
        );
        assert_eq!(rerun_done_text("detect", None), "Find cars again: done.");
    }

    #[test]
    fn the_started_toast_names_the_stage_and_points_at_activity() {
        assert_eq!(
            rerun_started_text("moments", true),
            "Judge moments again started. Progress in Activity."
        );
    }
}
