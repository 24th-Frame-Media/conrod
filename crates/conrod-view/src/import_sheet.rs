//! The import sheet's plain wording: the primary button, the reason it cannot
//! be pressed, the one line that stands in for the open shoot checklist, and
//! the honest promise of what a scan writes into the files.
//!
//! Port of `frontend/src/lib/importSheet.mjs`.

use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

use crate::album::album_setting;
use crate::i18n::{fmt_number, get_locale, list_format, t};
use crate::preset_policy::{Row, Summary};
use crate::types::Job;

/// "Import 1 photo", "Import 1,284 photos", or plain "Import photos" before the
/// count is known.
pub fn import_action_label(count: Option<f64>, scanning: bool) -> String {
    if scanning {
        return t("Add to queue", None, None);
    }
    match count {
        Some(count) if count.is_finite() && count > 0.0 => {
            let n = count.round();
            if n == 1.0 {
                t("Import 1 photo", None, None)
            } else {
                t(
                    "Import {count} photos",
                    Some(&[("count", fmt_number(n))]),
                    None,
                )
            }
        }
        _ => t("Import photos", None, None),
    }
}

/// Why the primary is unavailable, in plain words; `None` when it can be pressed.
pub fn import_blocked_reason(root: &str, busy: bool, gap_ok: bool) -> Option<String> {
    if busy {
        return Some(t("Starting the import…", None, None));
    }
    if !gap_ok {
        return Some(t("Burst gap goes from 0.1 to 60 s.", None, None));
    }
    if root.trim().is_empty() {
        return Some(t("Choose a folder to import.", None, None));
    }
    None
}

fn parentheticals() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s*\(.*?\)\s*").expect("valid parenthetical pattern"))
}

fn ampersands() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s*&\s*").expect("valid ampersand pattern"))
}

/// A row's label as a sentence fragment: translated first, then tidied. Only
/// English is lowercased and gets "&" spelled out; every other language keeps
/// its own capitalisation. A parenthetical, such as "(from car numbers)", is dropped.
fn plain(label: &str) -> String {
    let translated = t(label, None, None);
    let word = parentheticals().replace_all(&translated, " ");
    let word = word.trim();
    if get_locale() == "en" {
        ampersands()
            .replace_all(&word.to_lowercase(), " and ")
            .trim()
            .to_string()
    } else {
        word.to_string()
    }
}

/// One plain sentence for the collapsed checklist, built from the rows that are on.
pub fn policy_sentence(summary: Option<&Summary>) -> String {
    let Some(summary) = summary else {
        return String::new();
    };
    let on = |rows: &[Row]| -> Vec<String> {
        rows.iter()
            .filter(|row| row.on && !row.blocked)
            .map(|row| plain(&row.label))
            .collect()
    };
    let looks = on(&summary.detects);
    let reads = on(&summary.reads);
    let mut parts: Vec<String> = Vec::new();
    if !looks.is_empty() {
        parts.push(t(
            "look for {items}",
            Some(&[("items", list_format(&looks))]),
            None,
        ));
    }
    if !reads.is_empty() {
        parts.push(t(
            "read {items}",
            Some(&[("items", list_format(&reads))]),
            None,
        ));
    }
    if summary.moments.detect.on {
        parts.push(t("spot moments", None, None));
    }
    let type_word = t(&summary.label, None, None);
    if parts.is_empty() {
        return t(
            "For {type}, Conrod will pick keepers.",
            Some(&[("type", type_word)]),
            None,
        );
    }
    t(
        "For {type}, Conrod will {what}, and pick keepers.",
        Some(&[("type", type_word), ("what", list_format(&parts))]),
        None,
    )
}

/// What a scan will write into the files while it runs.
///
/// `auto_apply` is the gate the engine uses before it starts the write pass;
/// `rating`, `label` and `picks` are the three switches the import sheet offers
/// as one tick box. `colour` is the pick label's colour from Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteTargets {
    pub auto_apply: bool,
    pub rating: bool,
    pub label: bool,
    pub picks: bool,
    pub colour: String,
}

impl Default for WriteTargets {
    fn default() -> Self {
        WriteTargets {
            auto_apply: true,
            rating: true,
            label: true,
            picks: true,
            colour: "Blue".to_string(),
        }
    }
}

/// The targets with the colour normalised to the label's own lowercase word.
pub fn write_targets(options: Option<&WriteTargets>) -> WriteTargets {
    let options = options.cloned().unwrap_or_default();
    let colour = if options.colour.is_empty() {
        "Blue".to_string()
    } else {
        options.colour.to_lowercase()
    };
    WriteTargets { colour, ..options }
}

/// The honest promise printed before a scan and after it finishes.
///
/// It names exactly what lands in the XMP sidecar, and says nothing is written
/// when the switches or the auto-apply gate are off. Translated here, so callers
/// render it directly instead of wrapping it in `t()`.
pub fn write_promise(options: Option<&WriteTargets>) -> String {
    let WriteTargets {
        auto_apply,
        rating,
        label,
        picks,
        colour,
    } = write_targets(options);
    if !auto_apply || (!rating && !label && !picks) {
        return t(
            "Conrod will not write anything to your files as it scans. Your RAW files are never changed.",
            None,
            None,
        );
    }
    if rating && label {
        return t(
            "Conrod will write a star rating and a {colour} pick label into each file's XMP sidecar as it scans. Your RAW files are never changed.",
            Some(&[("colour", colour)]),
            None,
        );
    }
    if rating {
        return t(
            "Conrod will write a star rating into each file's XMP sidecar as it scans. Your RAW files are never changed.",
            None,
            None,
        );
    }
    if label {
        return t(
            "Conrod will write a {colour} pick label into each file's XMP sidecar as it scans. Your RAW files are never changed.",
            Some(&[("colour", colour)]),
            None,
        );
    }
    t(
        "Conrod will write a pick keyword into each file's XMP sidecar as it scans. Your RAW files are never changed.",
        None,
        None,
    )
}

/// The same promise for an album that already exists, from its own settings
/// then the global defaults.
pub fn write_promise_for(job: Option<&Job>, globals: Option<&Value>) -> String {
    let flag = |key: &str| {
        album_setting(job, key, globals).and_then(|value| value.as_bool()) != Some(false)
    };
    let colour = album_setting(job, "pick_label", globals)
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_else(|| "Blue".to_string());
    write_promise(Some(&WriteTargets {
        auto_apply: flag("auto_apply"),
        rating: flag("write_rating"),
        label: flag("write_label"),
        picks: flag("mark_burst_picks"),
        colour,
    }))
}

/// The import sheet's one tick starts on only when the saved defaults would
/// write all three.
pub fn writes_on_import(settings: Option<&Value>) -> bool {
    let on = |key: &str| {
        settings
            .and_then(|settings| settings.get(key))
            .and_then(Value::as_bool)
            != Some(false)
    };
    on("auto_apply") && on("write_rating") && on("write_label") && on("mark_burst_picks")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preset_policy::{apply_overrides, default_summary};
    use serde_json::json;

    #[test]
    fn the_import_button_counts_the_photos_it_was_given_and_says_the_plain_verb_otherwise() {
        assert_eq!(import_action_label(None, false), "Import photos");
        assert_eq!(import_action_label(Some(0.0), false), "Import photos");
        assert_eq!(import_action_label(Some(1.0), false), "Import 1 photo");
        assert_eq!(
            import_action_label(Some(1284.0), false),
            "Import 1,284 photos"
        );
        assert_eq!(import_action_label(Some(1284.0), true), "Add to queue");
    }

    #[test]
    fn the_reason_names_exactly_what_is_missing_and_nothing_when_all_is_ready() {
        assert_eq!(
            import_blocked_reason("", false, true),
            Some("Choose a folder to import.".to_string())
        );
        assert_eq!(
            import_blocked_reason("   ", false, true),
            Some("Choose a folder to import.".to_string())
        );
        assert_eq!(
            import_blocked_reason("D:\\Photos\\Bathurst", false, true),
            None
        );
        assert_eq!(
            import_blocked_reason("D:\\Photos\\Bathurst", false, false),
            Some("Burst gap goes from 0.1 to 60 s.".to_string())
        );
        assert_eq!(
            import_blocked_reason("", true, true),
            Some("Starting the import…".to_string())
        );
    }

    #[test]
    fn the_collapsed_checklist_line_is_one_sentence_built_from_the_switches_that_are_on() {
        let track = default_summary(Some("motorsport-track"));
        let line = policy_sentence(Some(&track));
        assert!(line.starts_with("For "), "{line}");
        assert!(
            line.contains("look for cars and bikes and people"),
            "{line}"
        );
        assert!(line.contains("read race numbers"), "{line}");
        assert!(line.ends_with("and pick keepers."), "{line}");
        // Turning the detectors off leaves nothing to look for or read.
        let bare = apply_overrides(
            &track,
            Some(&json!({
                "vehicles": false,
                "people": false,
                "moments_detect": false
            })),
            None,
        );
        assert_eq!(
            policy_sentence(Some(&bare)),
            "For Track days, Conrod will pick keepers."
        );
        let wedding = default_summary(Some("wedding"));
        assert!(!policy_sentence(Some(&wedding))
            .to_lowercase()
            .contains("race number"));
        assert_eq!(policy_sentence(None), "");
    }

    #[test]
    fn the_scan_promise_names_exactly_what_lands_in_the_xmp_sidecar_for_every_write_switch() {
        assert_eq!(
            write_promise(None),
            "Conrod will write a star rating and a blue pick label into each file's XMP sidecar as it scans. Your RAW files are never changed.",
        );
        assert_eq!(
            write_promise(Some(&WriteTargets {
                label: false,
                ..WriteTargets::default()
            })),
            "Conrod will write a star rating into each file's XMP sidecar as it scans. Your RAW files are never changed.",
        );
        assert_eq!(
            write_promise(Some(&WriteTargets {
                rating: false,
                ..WriteTargets::default()
            })),
            "Conrod will write a blue pick label into each file's XMP sidecar as it scans. Your RAW files are never changed.",
        );
        assert_eq!(
            write_promise(Some(&WriteTargets {
                rating: false,
                label: false,
                ..WriteTargets::default()
            })),
            "Conrod will write a pick keyword into each file's XMP sidecar as it scans. Your RAW files are never changed.",
        );
        assert_eq!(
            write_promise(Some(&WriteTargets {
                rating: false,
                label: false,
                picks: false,
                ..WriteTargets::default()
            })),
            "Conrod will not write anything to your files as it scans. Your RAW files are never changed.",
        );
        // The engine's auto-apply gate is part of the truth, even when all three
        // switches are on.
        assert_eq!(
            write_promise(Some(&WriteTargets {
                auto_apply: false,
                ..WriteTargets::default()
            })),
            "Conrod will not write anything to your files as it scans. Your RAW files are never changed.",
        );
        // The colour comes from Settings, not a hardcoded blue.
        assert!(write_promise(Some(&WriteTargets {
            colour: "Red".to_string(),
            ..WriteTargets::default()
        }))
        .contains("a red pick label"));
    }

    #[test]
    fn an_album_promise_reads_its_own_stored_switches_before_the_global_defaults() {
        let globals = json!({
            "write_rating": true,
            "write_label": true,
            "mark_burst_picks": true,
            "auto_apply": true,
            "pick_label": "Blue"
        });
        let off = Job {
            settings_json: Some("{\"auto_apply\":false}".to_string()),
            ..Job::default()
        };
        assert_eq!(
            write_promise_for(Some(&off), Some(&globals)),
            "Conrod will not write anything to your files as it scans. Your RAW files are never changed.",
        );
        let batch = Job {
            settings_json: Some("{\"write_label\":false,\"pick_label\":\"Green\"}".to_string()),
            ..Job::default()
        };
        assert!(write_promise_for(Some(&batch), Some(&globals))
            .contains("Conrod will write a star rating into each file's XMP sidecar"));
        assert_eq!(
            write_promise_for(
                Some(&Job {
                    settings_json: None,
                    ..Job::default()
                }),
                Some(&globals)
            ),
            write_promise(None)
        );
    }

    #[test]
    fn the_import_tick_starts_on_only_when_every_write_switch_and_the_gate_are_on() {
        assert!(writes_on_import(Some(&json!({}))));
        assert!(!writes_on_import(Some(&json!({"auto_apply": false}))));
        assert!(!writes_on_import(Some(&json!({"write_rating": false}))));
        assert!(!writes_on_import(Some(&json!({"write_label": false}))));
        assert!(!writes_on_import(Some(&json!({"mark_burst_picks": false}))));
    }
}
