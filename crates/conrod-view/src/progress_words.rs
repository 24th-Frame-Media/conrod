//! Pure wording for the progress page (scan and identify): the photographer's
//! names for each step, the one header sentence, the words under the status
//! dot, and the time-left phrase.
//!
//! Port of `frontend/src/lib/progressWords.mjs`. No engine and no DOM.

use crate::i18n::{fmt_number, t};

/// The scan/ingest stage ids as the page names them for a photographer.
/// The ids are the engine's (`read`…`pick`, `identify:*`); the words are the
/// review's glossary. `done` is not a step, but the header sentence uses it
/// once the run has finished.
pub const STEP_NAMES: [(&str, &str); 14] = [
    ("read", "Reading photos"),
    ("detect", "Finding subjects"),
    ("sharpness", "Checking sharpness"),
    ("faces", "Finding faces"),
    ("identify:ocr", "Reading numbers"),
    ("identify:decision", "Spotting moments"),
    ("identify:vision", "Naming subjects"),
    ("identify", "Naming subjects"),
    ("vision", "Naming subjects"),
    ("decider", "Spotting moments"),
    ("group", "Grouping bursts"),
    ("pick", "Picking keepers"),
    ("done", "All photos read"),
    ("starting", "Getting ready"),
];

/// The identify-only flow row uses its own node ids (`identifyFlow`'s
/// `FLOW_NODES`), so it gets its own names.
pub const IDENTIFY_STEP_NAMES: [(&str, &str); 7] = [
    ("load", "Opening photos"),
    ("crop", "Cropping each subject"),
    ("read", "Reading numbers"),
    ("vision", "Naming subjects"),
    ("decider", "Spotting moments"),
    ("entry list", "Checking entries"),
    ("result", "Finished"),
];

/// Which page's glossary to prefer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StepMode {
    /// The import / scan screen.
    #[default]
    Import,
    /// The standalone identification screen.
    Identify,
}

/// One row of the steps strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoStep {
    pub id: String,
    pub name: String,
    pub state: String,
    pub off: bool,
}

/// A page node as `photo_steps` reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhotoNode {
    pub id: String,
    pub label: Option<String>,
    pub state: Option<String>,
    pub off: bool,
}

fn lookup<'a>(list: &'a [(&'a str, &'a str)], key: &str) -> Option<&'a str> {
    list.iter()
        .find(|(id, _)| *id == key)
        .map(|(_, name)| *name)
}

/// The photographer's name for a stage or flow node, or `""` when this page has
/// no name for it. `mode` is [`StepMode::Identify`] for the standalone
/// identification screen, otherwise the import screen. The other map is the
/// fallback, so the identify header can still name an `identify:*` stage.
pub fn step_name(id: Option<&str>, mode: StepMode) -> String {
    let Some(id) = id else { return String::new() };
    if id.is_empty() {
        return String::new();
    }
    let lowered = id.to_lowercase();
    let (first, second) = match mode {
        StepMode::Identify => (&IDENTIFY_STEP_NAMES[..], &STEP_NAMES[..]),
        StepMode::Import => (&STEP_NAMES[..], &IDENTIFY_STEP_NAMES[..]),
    };
    let found = lookup(first, id)
        .or_else(|| lookup(first, lowered.as_str()))
        .or_else(|| lookup(second, id))
        .or_else(|| lookup(second, lowered.as_str()))
        .unwrap_or("");
    t(found, None, None)
}

/// The steps strip's rows, from the page's own node list: every node but the
/// trailing DONE card, each carrying its photographer name and state. `mode`
/// picks the identify-only names.
pub fn photo_steps(nodes: Option<&[PhotoNode]>, mode: StepMode) -> Vec<PhotoStep> {
    nodes
        .unwrap_or(&[])
        .iter()
        .filter(|node| node.id != "done")
        .map(|node| {
            let named = step_name(Some(&node.id), mode);
            PhotoStep {
                id: node.id.clone(),
                name: if named.is_empty() {
                    node.label.clone().unwrap_or_default()
                } else {
                    named
                },
                state: node.state.clone().unwrap_or_else(|| "pending".to_string()),
                off: node.off,
            }
        })
        .collect()
}

/// The strip lights the one stage the run is on. The engine can keep several
/// stage counters moving at once (frames overlap stages), so the strip cannot
/// trust every stage's own state; it follows the header's stage and marks the
/// stages before it done, the stage after it pending. A finished run marks them
/// all done.
pub fn step_strip_states(steps: &[PhotoStep], current_id: Option<&str>) -> Vec<PhotoStep> {
    let list = steps;
    let set_all = |state: &str| -> Vec<PhotoStep> {
        list.iter()
            .map(|step| {
                if step.off {
                    step.clone()
                } else {
                    PhotoStep {
                        state: state.to_string(),
                        ..step.clone()
                    }
                }
            })
            .collect()
    };
    match current_id {
        Some("done") => return set_all("done"),
        Some("starting") | None => return set_all("pending"),
        Some(current) => {
            // The identify header names the engine's sub-stages
            // (`identify:vision` …) while the identify flow's nodes carry
            // their own ids (`vision`, `decider`, `read`): the strip
            // follows the header, so the name is resolved to the node.
            let node_id = match current {
                "identify:ocr" | "ocr" => "read",
                "identify:decision" | "decider" | "moments" | "peaks" => "decider",
                "identify:vision" | "vision" => "vision",
                other => other,
            };
            let Some(at) = list
                .iter()
                .position(|step| step.id == current || step.id == node_id)
            else {
                return list.to_vec();
            };
            list.iter()
                .enumerate()
                .map(|(i, step)| {
                    if step.off {
                        return step.clone();
                    }
                    // A stage that failed or was skipped keeps that word: only
                    // the overlap of healthy stages is collapsed.
                    if step.state == "failed" || step.state == "skipped" {
                        return step.clone();
                    }
                    let state = if i < at {
                        "done"
                    } else if i == at {
                        "active"
                    } else {
                        "pending"
                    };
                    if step.state == state {
                        step.clone()
                    } else {
                        PhotoStep {
                            state: state.to_string(),
                            ..step.clone()
                        }
                    }
                })
                .collect()
        }
    }
}

const RUNNING: [&str; 5] = ["scan", "group", "pick", "vision", "peaks"];

fn round_nonneg(v: f64) -> f64 {
    if v.is_finite() {
        v.max(0.0).round()
    } else {
        0.0
    }
}

fn num(v: f64) -> String {
    fmt_number(round_nonneg(v))
}

/// The header sentence: `<step> · <done> of <total> · <time left>`, dropping
/// the parts it does not have. e.g. `Checking sharpness · 40 of 100 · about
/// 2 min left`.
pub fn hero_sentence(step: Option<&str>, done: f64, total: f64, left: Option<&str>) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(step) = step.filter(|step| !step.is_empty()) {
        parts.push(step.to_string());
    }
    if total > 0.0 && total.is_finite() {
        parts.push(t(
            "{done} of {total}",
            Some(&[("done", num(done)), ("total", num(total))]),
            None,
        ));
    }
    if let Some(left) = left.filter(|left| !left.is_empty()) {
        parts.push(left.to_string());
    }
    parts.join(" · ")
}

/// The line in the workers panel before any worker has a photo in hand: what
/// the scan is doing instead, with its count, e.g. `Reading photos · 120 of
/// 1,284`. `step` is the snapshot's stage id.
pub fn waiting_line(step: Option<&str>, done: f64, total: f64) -> String {
    let step = step.filter(|step| !step.is_empty());
    let named = match step {
        Some(step) => step_name(Some(step), StepMode::Import),
        None => String::new(),
    };
    let fallback = t("Reading photos", None, None);
    let text = if named.is_empty() { fallback } else { named };
    hero_sentence(Some(&text), done, total, None)
}

/// One calm line about where the photos are, shown only when that changes how
/// they are read: a hard drive or another computer is read one photo at a time.
/// `""` for a fast drive or no answer yet.
pub fn drive_note(drive: Option<&str>) -> String {
    match drive {
        Some("slow") => t(
            "Your photos are on a hard drive, so Conrod reads them one at a time to keep it steady.",
            None,
            None,
        ),
        Some("network") => t(
            "Your photos are on another computer, so Conrod reads them one at a time.",
            None,
            None,
        ),
        _ => String::new(),
    }
}

/// The ETA line in photographer words: `about 2 min left`, `almost done`,
/// `Working out time left`.
pub fn left_words(label: Option<&str>) -> String {
    let text = label.unwrap_or("").trim();
    if text.is_empty() {
        return String::new();
    }
    if text == "estimating…" {
        t("Working out time left", None, None)
    } else {
        text.to_string()
    }
}

/// The word beside the status dot, in the same voice as the sentence.
pub fn status_word(phase: &str, paused: bool) -> String {
    if paused && RUNNING.contains(&phase) && phase != "starting" {
        return t("Paused", None, None);
    }
    let word = match phase {
        "starting" => "Getting ready",
        "scan" => "Scanning",
        "group" | "pick" | "vision" | "peaks" => "Working",
        "done" => "Complete",
        "stopped" => "Stopped",
        "error" => "Failed",
        _ => "Ready",
    };
    t(word, None, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scan_stage_has_the_glossary_photographer_name_whatever_the_mode_says() {
        let expected = [
            ("read", "Reading photos"),
            ("detect", "Finding subjects"),
            ("sharpness", "Checking sharpness"),
            ("faces", "Finding faces"),
            ("identify:ocr", "Reading numbers"),
            ("identify:decision", "Spotting moments"),
            ("identify:vision", "Naming subjects"),
            ("group", "Grouping bursts"),
            ("pick", "Picking keepers"),
        ];
        for (id, name) in expected {
            assert_eq!(step_name(Some(id), StepMode::Import), name);
        }
        assert_eq!(
            step_name(Some("vision"), StepMode::Identify),
            "Naming subjects"
        );
        assert_eq!(
            step_name(Some("load"), StepMode::Identify),
            "Opening photos"
        );
        assert_eq!(
            step_name(Some("read"), StepMode::Identify),
            "Reading numbers",
            "the identify row reads numbers, not photos"
        );
        assert_eq!(
            step_name(Some("read"), StepMode::Import),
            "Reading photos",
            "the import row opens photos"
        );
        assert_eq!(
            step_name(Some("mystery"), StepMode::Import),
            "",
            "an unknown id never gets an invented name"
        );
        assert_eq!(step_name(None, StepMode::Import), "");
    }

    #[test]
    fn no_step_name_leaks_model_worker_lane_or_engine_language() {
        let banned = [
            "model",
            "worker",
            "lane",
            "gpu",
            "vram",
            "ocr",
            "vlm",
            "ingest",
            "scan",
            "identify:",
        ];
        for (_, name) in STEP_NAMES.iter().chain(IDENTIFY_STEP_NAMES.iter()) {
            let lowered = name.to_lowercase();
            for word in banned {
                assert!(!lowered.contains(word), "{name:?} leaks {word:?}");
            }
        }
    }

    #[test]
    fn the_steps_strip_drops_done_and_names_each_real_step() {
        let nodes = vec![
            PhotoNode {
                id: "read".into(),
                state: Some("done".into()),
                ..Default::default()
            },
            PhotoNode {
                id: "detect".into(),
                state: Some("active".into()),
                ..Default::default()
            },
            PhotoNode {
                id: "group".into(),
                state: Some("pending".into()),
                off: false,
                ..Default::default()
            },
            PhotoNode {
                id: "done".into(),
                state: Some("pending".into()),
                ..Default::default()
            },
        ];
        assert_eq!(
            photo_steps(Some(&nodes), StepMode::Import),
            vec![
                PhotoStep {
                    id: "read".into(),
                    name: "Reading photos".into(),
                    state: "done".into(),
                    off: false
                },
                PhotoStep {
                    id: "detect".into(),
                    name: "Finding subjects".into(),
                    state: "active".into(),
                    off: false
                },
                PhotoStep {
                    id: "group".into(),
                    name: "Grouping bursts".into(),
                    state: "pending".into(),
                    off: false
                },
            ]
        );
        let identify = photo_steps(
            Some(&[
                PhotoNode {
                    id: "load".into(),
                    state: Some("done".into()),
                    ..Default::default()
                },
                PhotoNode {
                    id: "read".into(),
                    state: Some("active".into()),
                    ..Default::default()
                },
                PhotoNode {
                    id: "result".into(),
                    state: Some("pending".into()),
                    ..Default::default()
                },
            ]),
            StepMode::Identify,
        );
        assert_eq!(
            identify.into_iter().map(|s| s.name).collect::<Vec<_>>(),
            vec!["Opening photos", "Reading numbers", "Finished"]
        );
        assert!(photo_steps(None, StepMode::Import).is_empty());
    }

    #[test]
    fn the_step_strip_lights_only_the_stage_the_header_names_never_every_busy_stage() {
        let steps = vec![
            PhotoStep {
                id: "read".into(),
                name: "Reading photos".into(),
                state: "active".into(),
                off: false,
            },
            PhotoStep {
                id: "detect".into(),
                name: "Finding subjects".into(),
                state: "active".into(),
                off: false,
            },
            PhotoStep {
                id: "sharpness".into(),
                name: "Checking sharpness".into(),
                state: "active".into(),
                off: false,
            },
            PhotoStep {
                id: "faces".into(),
                name: "Finding faces".into(),
                state: "pending".into(),
                off: true,
            },
            PhotoStep {
                id: "group".into(),
                name: "Grouping bursts".into(),
                state: "pending".into(),
                off: false,
            },
        ];
        let states = |current: &str| -> Vec<String> {
            step_strip_states(&steps, Some(current))
                .into_iter()
                .map(|s| s.state)
                .collect()
        };
        assert_eq!(
            states("detect"),
            ["done", "active", "pending", "pending", "pending"]
        );
        assert_eq!(
            states("done"),
            ["done", "done", "done", "pending", "done"],
            "off stays off"
        );
        assert_eq!(
            states("starting"),
            ["pending", "pending", "pending", "pending", "pending"]
        );
        assert_eq!(
            states("mystery"),
            ["active", "active", "active", "pending", "pending"],
            "an unknown id leaves the engine states alone"
        );
    }

    #[test]
    fn the_identify_strip_follows_the_header_sub_stage_names() {
        // The identify flow's node ids, in order (load … result): the
        // header's `identify:vision` lights the Vision node and marks
        // everything before it done, never the Decider before it.
        let steps: Vec<PhotoStep> = [
            "load",
            "crop",
            "read",
            "decider",
            "vision",
            "entry list",
            "result",
        ]
        .iter()
        .map(|id| PhotoStep {
            id: id.to_string(),
            name: id.to_string(),
            state: "pending".into(),
            off: false,
        })
        .collect();
        let states = |current: &str| -> Vec<String> {
            step_strip_states(&steps, Some(current))
                .into_iter()
                .map(|s| s.state)
                .collect()
        };
        assert_eq!(
            states("identify:vision"),
            ["done", "done", "done", "done", "active", "pending", "pending"]
        );
        assert_eq!(states("identify:decision")[3], "active");
        assert_eq!(states("identify:ocr")[2], "active");
    }

    #[test]
    fn the_header_sentence_is_step_done_of_total_time_left_with_only_the_parts_it_has() {
        assert_eq!(
            hero_sentence(
                Some("Checking sharpness"),
                40.0,
                100.0,
                Some("about 2 min left")
            ),
            "Checking sharpness · 40 of 100 · about 2 min left"
        );
        assert_eq!(
            hero_sentence(Some("Naming subjects"), 0.0, 12.0, None),
            "Naming subjects · 0 of 12"
        );
        assert_eq!(
            hero_sentence(Some("Getting ready"), 0.0, 0.0, None),
            "Getting ready",
            "no count before the first item"
        );
        assert_eq!(
            hero_sentence(Some("Grouping bursts"), 2000.0, 3061.0, None),
            "Grouping bursts · 2,000 of 3,061"
        );
        assert_eq!(hero_sentence(None, 0.0, 0.0, None), "");
        assert_eq!(
            hero_sentence(None, 5.0, 0.0, None),
            "",
            "a zero total is not \"5 of 0\""
        );
    }

    #[test]
    fn time_left_and_the_status_dot_speak_photographer_not_terminal() {
        assert_eq!(left_words(Some("about 2 min left")), "about 2 min left");
        assert_eq!(left_words(Some("estimating…")), "Working out time left");
        assert_eq!(left_words(Some("almost done")), "almost done");
        assert_eq!(left_words(Some("")), "");
        assert_eq!(status_word("scan", false), "Scanning");
        assert_eq!(status_word("scan", true), "Paused");
        assert_eq!(
            status_word("starting", true),
            "Getting ready",
            "nothing is paused before it starts"
        );
        assert_eq!(status_word("done", true), "Complete");
        assert_eq!(status_word("stopped", false), "Stopped");
        assert_eq!(status_word("error", false), "Failed");
        assert_eq!(status_word("vision", false), "Working");
        assert_eq!(status_word("group", false), "Working");
    }

    #[test]
    fn before_any_worker_has_a_photo_the_panel_says_what_is_being_read_and_how_far_along() {
        assert_eq!(
            waiting_line(Some("read"), 120.0, 1284.0),
            "Reading photos · 120 of 1,284"
        );
        assert_eq!(
            waiting_line(Some("detect"), 0.0, 40.0),
            "Finding subjects · 0 of 40"
        );
        assert_eq!(waiting_line(None, 0.0, 0.0), "Reading photos");
        assert_eq!(waiting_line(None, 0.0, 0.0), "Reading photos");
        assert_eq!(
            waiting_line(Some("mystery"), 1.0, 2.0),
            "Reading photos · 1 of 2"
        );
    }

    #[test]
    fn a_slow_or_network_drive_gets_one_calm_line_and_a_fast_one_none() {
        assert_eq!(
            drive_note(Some("slow")),
            "Your photos are on a hard drive, so Conrod reads them one at a time to keep it steady."
        );
        assert_eq!(
            drive_note(Some("network")),
            "Your photos are on another computer, so Conrod reads them one at a time."
        );
        for fast in [Some("fast"), None, Some(""), Some("unknown")] {
            assert_eq!(drive_note(fast), "", "{fast:?}");
        }
        for drive in ["slow", "network"] {
            let note = drive_note(Some(drive));
            assert!(!note.contains('—') && !note.contains('–'));
            assert!(!note.to_lowercase().contains("disk i/o"));
            assert!(!note.to_lowercase().contains("rotational"));
            assert!(!note.to_lowercase().contains("hdd"));
        }
    }

    // Not ported: the JS test `the scan payload carries the drive and the screen
    // uses it instead of the old waiting text` reads `Ingest.tsx`, `types.ts`,
    // `mockIngest.ts` and `mock.ts` with regexes. That checks the React sources,
    // not this module's behaviour, and those files are the port's input.
}
