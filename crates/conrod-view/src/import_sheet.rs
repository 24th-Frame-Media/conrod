//! The import sheet's plain wording: the primary button, the reason it cannot
//! be pressed, the one line that stands in for the open shoot checklist, and
//! the honest promise of what a scan writes into the files.
//!
//! Port of `frontend/src/lib/importSheet.mjs`.

use std::sync::OnceLock;

use regex::Regex;
use serde::Deserialize;
use serde_json::Value;

use crate::album::album_setting;
use crate::i18n::{fmt_number, get_locale, list_format, t};
use crate::import_wall::FoundFolder;
use crate::preset_policy::{is_on, Row, Summary};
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

/// What the engine found in the chosen folder (`folder_photos`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct FolderFound {
    pub photos: u64,
    /// How many of them the library does not have yet.
    pub fresh: u64,
    /// The album the folder already is.
    pub album: Option<String>,
    /// The chosen folder, as the engine opened it.
    #[serde(default)]
    pub root: String,
    /// Its photos, folder by folder.
    #[serde(default)]
    pub folders: Vec<FoundFolder>,
}

/// The chosen folder, as far as it is known.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Folder {
    /// None chosen, or nobody to ask.
    #[default]
    Unknown,
    Counting,
    /// It could not be opened.
    Unread,
    Read(FolderFound),
}

impl Folder {
    /// The photos in it that the library does not have, once it was looked into.
    pub fn fresh(&self) -> Option<u64> {
        match self {
            Folder::Read(found) => Some(found.fresh),
            _ => None,
        }
    }

    /// Whether an import of it would come to nothing.
    pub fn nothing_to_import(&self) -> bool {
        *self == Folder::Unread || self.fresh() == Some(0)
    }

    /// What the wall says while it has no photos to show: a line, and the
    /// sentence under it. `None` once it has some.
    pub fn no_wall(&self) -> Option<(String, String)> {
        let said = |title: &str, text: &str| {
            let words = |text: &str| match text {
                "" => String::new(),
                text => t(text, None, None),
            };
            Some((words(title), words(text)))
        };
        match self {
            Folder::Unknown => said(
                "Choose a folder to see its photos",
                "Or drop one anywhere on the window. Photos stay where they are; Conrod never moves or changes them.",
            ),
            Folder::Counting => said("Looking for photos…", ""),
            Folder::Unread => said(
                "This folder cannot be opened",
                "It may have been moved, or its drive is not connected.",
            ),
            Folder::Read(found) if found.photos == 0 => said(
                "No photos in this folder",
                "Conrod reads CR2, CR3 and JPEG files.",
            ),
            Folder::Read(_) => None,
        }
    }

    /// Where the photos go when the folder already is an album: into it, as it
    /// was set up. The choices of the sheet are for a new one.
    pub fn joins(&self) -> Option<String> {
        let Folder::Read(found) = self else {
            return None;
        };
        let album = [("album", found.album.clone()?)];
        Some(if found.fresh == 0 {
            t(
                "This folder is the album “{album}” already, with nothing new in it.",
                Some(&album),
                None,
            )
        } else {
            t(
                "This folder is the album “{album}” already. Its new photos join it and are scanned the way it was set up.",
                Some(&album),
                None,
            )
        })
    }
}

/// Why the primary is unavailable, in plain words; `None` when it can be
/// pressed. `ticked` is how many photos an import would take, once that is known.
pub fn import_blocked_reason(
    root: &str,
    folder: &Folder,
    ticked: Option<usize>,
    busy: bool,
    gap_ok: bool,
) -> Option<String> {
    if busy {
        return Some(t("Starting the import…", None, None));
    }
    if !gap_ok {
        return Some(t("Burst gap goes from 0.1 to 60 s.", None, None));
    }
    if root.trim().is_empty() {
        return Some(t("Choose a folder to import.", None, None));
    }
    if folder.nothing_to_import() {
        return Some(t("Nothing new to import.", None, None));
    }
    if ticked == Some(0) {
        return Some(t("Select the photos to import.", None, None));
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

/// Labels as one list, each said the way a sentence says it.
fn list_of(labels: &[&str]) -> String {
    let words: Vec<String> = labels.iter().map(|label| plain(label)).collect();
    if get_locale() != "en" {
        return list_format(&words);
    }
    // "cars and bikes" and "people" make "cars, bikes and people".
    let words: Vec<String> = words
        .iter()
        .flat_map(|word| word.split(" and "))
        .map(str::to_owned)
        .collect();
    list_format(&words)
}

/// Labels as a line of their own: one list, its first word with a capital.
pub fn spoken_list(labels: &[&str]) -> String {
    let list = list_of(labels);
    let mut letters = list.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => list,
    }
}

/// What the scan will do with this shoot type, from the switches that are on.
/// A shoot that is only culled (`identifies` off) has nothing read in it.
pub fn policy_sentence(summary: Option<&Summary>, identifies: bool) -> String {
    let Some(summary) = summary else {
        return String::new();
    };
    let on = |rows: &[Row]| -> String {
        let labels: Vec<&str> = rows
            .iter()
            .filter(|row| row.on && !row.blocked)
            .map(|row| row.label.as_str())
            .collect();
        list_of(&labels)
    };
    let looks = on(&summary.detects);
    let reads = if identifies {
        on(&summary.reads)
    } else {
        String::new()
    };
    let mut said: Vec<String> = Vec::new();
    if !looks.is_empty() {
        said.push(t("Looks for {items}.", Some(&[("items", looks)]), None));
    }
    if !reads.is_empty() {
        said.push(t("Reads {items}.", Some(&[("items", reads)]), None));
    }
    said.push(if identifies && summary.moments.detect.on {
        t("Spots moments and picks keepers.", None, None)
    } else {
        t("Picks keepers.", None, None)
    });
    said.join(" ")
}

/// What an album looks for now that it did not before, as a sentence says it
/// ("people and animals"); empty when that is nothing.
pub fn newly_looked_for(before: &Summary, now: &Summary) -> String {
    let fresh: Vec<&str> = now
        .detects
        .iter()
        .filter(|row| row.on && !is_on(before, &row.key))
        .map(|row| row.label.as_str())
        .collect();
    list_of(&fresh)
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
        let day = "D:\\Photos\\Bathurst";
        let reason = |root: &str, folder: &Folder, ticked| {
            import_blocked_reason(root, folder, ticked, false, true)
        };
        let choose = Some("Choose a folder to import.".to_string());
        assert_eq!(reason("", &Folder::Unknown, None), choose);
        assert_eq!(reason("   ", &Folder::Unknown, None), choose);
        assert_eq!(
            reason(day, &Folder::Counting, None),
            None,
            "a slow drive holds nobody up"
        );
        assert_eq!(
            reason(day, &found(12, 0, None), Some(0)).as_deref(),
            Some("Nothing new to import.")
        );
        assert_eq!(
            reason(day, &found(12, 12, None), Some(0)).as_deref(),
            Some("Select the photos to import.")
        );
        assert_eq!(reason(day, &found(12, 12, None), Some(3)), None);
        assert_eq!(
            import_blocked_reason(day, &found(12, 12, None), Some(12), false, false).as_deref(),
            Some("Burst gap goes from 0.1 to 60 s.")
        );
        assert_eq!(
            import_blocked_reason("", &Folder::Unknown, None, true, true).as_deref(),
            Some("Starting the import…")
        );
    }

    fn found(photos: u64, fresh: u64, album: Option<&str>) -> Folder {
        Folder::Read(FolderFound {
            photos,
            fresh,
            album: album.map(str::to_string),
            ..FolderFound::default()
        })
    }

    #[test]
    fn a_wall_without_photos_says_why() {
        let title = |folder: Folder| folder.no_wall().map(|(title, _)| title);
        assert_eq!(
            title(Folder::Unknown).as_deref(),
            Some("Choose a folder to see its photos")
        );
        assert_eq!(title(Folder::Counting).as_deref(), Some("Looking for photos…"));
        assert_eq!(
            title(Folder::Unread).as_deref(),
            Some("This folder cannot be opened")
        );
        assert_eq!(
            title(found(0, 0, None)).as_deref(),
            Some("No photos in this folder")
        );
        assert_eq!(title(found(3, 0, None)), None, "known photos are shown");
        assert!(Folder::Unread.nothing_to_import());
        assert!(!Folder::Counting.nothing_to_import());
        assert_eq!(found(40, 28, None).fresh(), Some(28));
    }

    #[test]
    fn a_folder_that_is_an_album_says_that_its_photos_join_it() {
        assert_eq!(found(40, 40, None).joins(), None);
        assert_eq!(
            found(40, 1, Some("Bathurst")).joins().as_deref(),
            Some("This folder is the album “Bathurst” already. Its new photos join it and are scanned the way it was set up.")
        );
        assert_eq!(
            found(40, 0, Some("Bathurst")).joins().as_deref(),
            Some("This folder is the album “Bathurst” already, with nothing new in it.")
        );
    }

    #[test]
    fn a_change_of_shoot_type_names_only_what_is_new_to_look_for() {
        let track = default_summary(Some("motorsport-track"));
        let wedding = default_summary(Some("wedding"));
        assert_eq!(newly_looked_for(&track, &track), "");
        assert_eq!(newly_looked_for(&track, &wedding), "");
        assert_eq!(newly_looked_for(&wedding, &track), "cars and bikes");
        let zoo = apply_overrides(&wedding, Some(&json!({ "animals": true })), None);
        assert_eq!(newly_looked_for(&wedding, &zoo), "animals");
    }

    #[test]
    fn the_shoot_types_line_is_built_from_the_switches_that_are_on() {
        let track = default_summary(Some("motorsport-track"));
        assert_eq!(
            policy_sentence(Some(&track), true),
            "Looks for cars, bikes and people. \
             Reads race numbers, number plates, make, model, sponsors and livery. \
             Spots moments and picks keepers."
        );
        // A shoot that is only culled has nothing read in it.
        assert_eq!(
            policy_sentence(Some(&track), false),
            "Looks for cars, bikes and people. Picks keepers."
        );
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
            policy_sentence(Some(&bare), true),
            "Picks keepers."
        );
        let wedding = default_summary(Some("wedding"));
        assert!(!policy_sentence(Some(&wedding), true)
            .to_lowercase()
            .contains("race number"));
        assert_eq!(policy_sentence(None, true), "");
        assert_eq!(
            spoken_list(&["Tyre smoke", "Crash or spin", "Make & model"]),
            "Tyre smoke, crash or spin, make and model"
        );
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
