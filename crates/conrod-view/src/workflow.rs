//! The album's workflow choice (cull, identify or both) and what the stepper and
//! actions make of it.
//!
//! Port of `frontend/src/lib/workflow.mjs`.

use crate::i18n::t;

pub const WORKFLOW_MODES: [&str; 3] = ["both", "cull", "identify"];
pub const DEFAULT_WORKFLOW: &str = "both";

/// One choice in the pickers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkflowOption {
    pub id: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
}

/// The three choices, in the order the pickers list them: the same words in the
/// review toolbar and the import sheet.
pub const WORKFLOW_OPTIONS: [WorkflowOption; 3] = [
    WorkflowOption {
        id: "both",
        label: "Identify + cull",
        hint: "Rate the photos and reject soft ones, then read numbers, plates and vehicle data on the keepers.",
    },
    WorkflowOption {
        id: "cull",
        label: "Cull only",
        hint: "Rate the photos and reject soft ones. Nothing is identified.",
    },
    WorkflowOption {
        id: "identify",
        label: "Identify only",
        hint: "Keep every photo and identify all subjects. Nothing is rejected for you.",
    },
];

/// Whatever was stored (or nothing) becomes a mode the rest of the UI can
/// switch on.
pub fn workflow_mode_of(value: Option<&str>) -> &'static str {
    match value {
        Some(value) if WORKFLOW_MODES.contains(&value) => WORKFLOW_MODES
            .iter()
            .find(|mode| **mode == value)
            .copied()
            .unwrap_or(DEFAULT_WORKFLOW),
        _ => DEFAULT_WORKFLOW,
    }
}

fn option_of(mode: &str) -> WorkflowOption {
    WORKFLOW_OPTIONS
        .iter()
        .find(|option| option.id == mode)
        .copied()
        .unwrap_or(WORKFLOW_OPTIONS[0])
}

/// A mode's hint for this shoot. A wedding or a bird shoot has no numbers or
/// plates to read, so the words say what Conrod can actually see instead of car
/// data.
pub fn workflow_hint(value: Option<&str>, vehicles: bool) -> String {
    let mode = workflow_mode_of(value);
    if mode == "both" && !vehicles {
        return t(
            "Rate the photos and reject soft ones, then read the names, numbers and details Conrod can see on the keepers.",
            None,
            None,
        );
    }
    t(option_of(mode).hint, None, None)
}

/// The picker's words for a mode; an unknown value reads as the default.
pub fn workflow_label(value: Option<&str>) -> String {
    let mode = workflow_mode_of(value);
    t(option_of(mode).label, None, None)
}

pub fn workflow_includes_cull(value: Option<&str>) -> bool {
    workflow_mode_of(value) != "identify"
}

pub fn workflow_includes_identify(value: Option<&str>) -> bool {
    workflow_mode_of(value) != "cull"
}

/// One step of the album's pipeline stepper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineStep {
    pub key: &'static str,
    pub label: String,
    pub done: bool,
    pub active: bool,
}

/// The album's own progress, as the stepper reads it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PipelineState {
    pub scanned: bool,
    pub identified: bool,
    pub identifying: bool,
    pub scanning: bool,
}

/// The steps the album actually runs, already filtered by its mode and numbered
/// from 1 by position. `scanned` is the engine's own count (`total > 0`, every
/// frame done, no scan running); culling is part of that scan, so both early
/// steps settle together. `identified` is the payload's own verdict, not
/// `job.status`, which can stay `scanning` on a long-finished album.
pub fn pipeline_steps(mode: Option<&str>, state: Option<PipelineState>) -> Vec<PipelineStep> {
    let now = state.unwrap_or_default();
    let scanned = now.scanned && !now.scanning;
    let mut steps = vec![PipelineStep {
        key: "scan",
        label: t("Scanned", None, None),
        done: scanned,
        active: now.scanning,
    }];
    if workflow_includes_cull(mode) {
        steps.push(PipelineStep {
            key: "cull",
            label: t("Culled", None, None),
            done: scanned,
            active: false,
        });
    }
    if workflow_includes_identify(mode) {
        steps.push(PipelineStep {
            key: "identify",
            label: t("Identified", None, None),
            done: now.identified && !now.identifying,
            active: now.identifying,
        });
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    const DONE: PipelineState = PipelineState {
        scanned: true,
        identified: true,
        identifying: false,
        scanning: false,
    };
    const SCANNING: PipelineState = PipelineState {
        scanned: false,
        identified: false,
        identifying: false,
        scanning: true,
    };

    fn keys(mode: &str, state: PipelineState) -> Vec<&'static str> {
        pipeline_steps(Some(mode), Some(state))
            .into_iter()
            .map(|step| step.key)
            .collect()
    }

    #[test]
    fn the_default_mode_is_both_and_an_unknown_value_falls_back_to_it() {
        assert_eq!(DEFAULT_WORKFLOW, "both");
        assert_eq!(workflow_mode_of(Some("both")), "both");
        assert_eq!(workflow_mode_of(Some("cull")), "cull");
        assert_eq!(workflow_mode_of(Some("identify")), "identify");
        assert_eq!(workflow_mode_of(None), "both");
        assert_eq!(workflow_mode_of(Some("")), "both");
        assert_eq!(workflow_mode_of(Some("xmp")), "both");
    }

    #[test]
    fn the_picker_words_are_the_same_three_in_one_order() {
        let ids: Vec<&str> = WORKFLOW_OPTIONS.iter().map(|option| option.id).collect();
        assert_eq!(ids, ["both", "cull", "identify"]);
        let labels: Vec<&str> = WORKFLOW_OPTIONS.iter().map(|option| option.label).collect();
        assert_eq!(labels, ["Identify + cull", "Cull only", "Identify only"]);
        assert_eq!(workflow_label(Some("cull")), "Cull only");
        assert_eq!(workflow_label(Some("nonsense")), "Identify + cull");
    }

    #[test]
    fn both_runs_scanned_culled_and_identified() {
        assert_eq!(keys("both", DONE), ["scan", "cull", "identify"]);
        assert_eq!(
            pipeline_steps(Some("both"), Some(DONE)),
            vec![
                PipelineStep {
                    key: "scan",
                    label: "Scanned".into(),
                    done: true,
                    active: false
                },
                PipelineStep {
                    key: "cull",
                    label: "Culled".into(),
                    done: true,
                    active: false
                },
                PipelineStep {
                    key: "identify",
                    label: "Identified".into(),
                    done: true,
                    active: false
                },
            ]
        );
    }

    #[test]
    fn cull_only_has_no_identified_step_identify_only_has_no_culled_step() {
        assert_eq!(keys("cull", DONE), ["scan", "cull"]);
        assert_eq!(keys("identify", DONE), ["scan", "identify"]);
        assert!(!pipeline_steps(Some("cull"), Some(DONE))
            .iter()
            .any(|step| step.key == "identify"));
        assert!(!pipeline_steps(Some("identify"), Some(DONE))
            .iter()
            .any(|step| step.key == "cull"));
    }

    #[test]
    fn the_steps_follow_real_data_not_job_status_a_running_scan_only_lights_scanned() {
        assert_eq!(
            pipeline_steps(Some("both"), Some(SCANNING)),
            vec![
                PipelineStep {
                    key: "scan",
                    label: "Scanned".into(),
                    done: false,
                    active: true
                },
                PipelineStep {
                    key: "cull",
                    label: "Culled".into(),
                    done: false,
                    active: false
                },
                PipelineStep {
                    key: "identify",
                    label: "Identified".into(),
                    done: false,
                    active: false
                },
            ]
        );
    }

    #[test]
    fn culling_settles_with_the_scan_identification_ticks_only_once_every_subject_is_read() {
        let scanned = PipelineState {
            scanned: true,
            identified: false,
            identifying: false,
            scanning: false,
        };
        assert_eq!(
            pipeline_steps(Some("both"), Some(scanned)),
            vec![
                PipelineStep {
                    key: "scan",
                    label: "Scanned".into(),
                    done: true,
                    active: false
                },
                PipelineStep {
                    key: "cull",
                    label: "Culled".into(),
                    done: true,
                    active: false
                },
                PipelineStep {
                    key: "identify",
                    label: "Identified".into(),
                    done: false,
                    active: false
                },
            ]
        );
        let identifying = PipelineState {
            scanned: true,
            identified: false,
            identifying: true,
            scanning: false,
        };
        assert_eq!(
            pipeline_steps(Some("identify"), Some(identifying)),
            vec![
                PipelineStep {
                    key: "scan",
                    label: "Scanned".into(),
                    done: true,
                    active: false
                },
                PipelineStep {
                    key: "identify",
                    label: "Identified".into(),
                    done: false,
                    active: true
                },
            ]
        );
    }

    #[test]
    fn the_step_keys_carry_no_number_so_filtering_never_renames_one() {
        for mode in ["both", "cull", "identify"] {
            for step in pipeline_steps(Some(mode), Some(DONE)) {
                assert!(!step.key.chars().any(|c| c.is_ascii_digit()));
            }
        }
    }

    #[test]
    fn the_identify_action_is_named_by_the_scope_not_the_mode_the_workflow_only_hides_it_in_cull_only(
    ) {
        assert!(
            !workflow_includes_identify(Some("cull")),
            "cull-only has no Identify step or actions"
        );
        assert!(workflow_includes_identify(Some("both")));
        assert!(workflow_includes_identify(Some("identify")));
    }

    #[test]
    fn each_mode_says_which_halves_of_the_pipeline_it_runs() {
        assert_eq!(
            [
                workflow_includes_cull(Some("both")),
                workflow_includes_identify(Some("both"))
            ],
            [true, true]
        );
        assert_eq!(
            [
                workflow_includes_cull(Some("cull")),
                workflow_includes_identify(Some("cull"))
            ],
            [true, false]
        );
        assert_eq!(
            [
                workflow_includes_cull(Some("identify")),
                workflow_includes_identify(Some("identify"))
            ],
            [false, true]
        );
    }
}
