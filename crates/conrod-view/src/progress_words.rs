//! The photographer's names for each step of a scan, and the word on a slow
//! drive.
//!
//! Port of `frontend/src/lib/progressWords.mjs`. No engine and no DOM.

use conrod_core::profile::GroupUnit;
use conrod_core::workflow::WorkflowSpec;

use crate::i18n::t;

/// The scan/ingest stage ids as the page names them for a photographer.
/// The ids are the engine's (`read`…`pick`, `identify:*`, `tag_angles`,
/// `read_plates`); the words are the review's glossary. `done` is not a step,
/// but the header sentence uses it once the run has finished.
pub const STEP_NAMES: [(&str, &str); 15] = [
    ("read", "Reading photos"),
    ("detect", "Finding subjects"),
    ("sharpness", "Checking sharpness"),
    ("tag_angles", "Tagging angles & sides"),
    ("read_plates", "Reading plates"),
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

/// The photographer's name for a stage under a specific [`WorkflowSpec`].
/// Uses `"Grouping angles"` when the workflow groups per angle.
pub fn step_name_for_workflow(id: Option<&str>, mode: StepMode, workflow: &WorkflowSpec) -> String {
    if mode == StepMode::Import && id == Some("group") && workflow.grouping == GroupUnit::PerAngle {
        return t("Grouping angles", None, None);
    }
    step_name(id, mode)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scan_stage_has_the_glossary_photographer_name_whatever_the_mode_says() {
        let expected = [
            ("read", "Reading photos"),
            ("detect", "Finding subjects"),
            ("sharpness", "Checking sharpness"),
            ("tag_angles", "Tagging angles & sides"),
            ("read_plates", "Reading plates"),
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
        let settings = conrod_core::settings::Settings::default();
        let dealer = conrod_core::profile::ShootPreset::AutoDealer.workflow(&settings);
        let motorsport = conrod_core::profile::ShootPreset::Motorsport.workflow(&settings);
        assert_eq!(
            step_name_for_workflow(Some("group"), StepMode::Import, &dealer),
            "Grouping angles"
        );
        assert_eq!(
            step_name_for_workflow(Some("group"), StepMode::Import, &motorsport),
            "Grouping bursts"
        );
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
