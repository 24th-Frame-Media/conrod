//! Per-album Review view preferences and album-level settings.
//!
//! Port of `frontend/src/lib/album.mjs`. Pure: the stored JSON text is handed
//! in, never read from a browser store.

use conrod_core::profile::{Lanes, Overrides, ShootPreset};
use conrod_core::settings::Settings as CoreSettings;
use conrod_core::workflow::WorkflowSpec;
use serde_json::Value;

use crate::side_filters::LabelPalette;
use crate::types::Job;

/// A complete, valid set of Review view preferences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewPrefs {
    pub grouping: String,
    pub sort: String,
    pub view: String,
    pub min_stars: i64,
}

impl Default for ReviewPrefs {
    fn default() -> Self {
        ReviewPrefs {
            grouping: "bursts".to_string(),
            sort: "frame".to_string(),
            view: "all".to_string(),
            min_stars: 0,
        }
    }
}

/// An album's own value for a setting, else the global default.
pub fn album_setting(job: Option<&Job>, key: &str, globals: Option<&Value>) -> Option<Value> {
    let own = job
        .and_then(|job| job.settings_json.as_deref())
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|value| value.get(key).cloned())
        .filter(|value| !value.is_null());
    own.or_else(|| globals.and_then(|globals| globals.get(key)).cloned())
}

fn album_word(job: &Job, key: &str, globals: &Value) -> Option<String> {
    album_setting(Some(job), key, Some(globals))
        .and_then(|value| value.as_str().map(str::to_string))
}

/// The shoot type an album is scanned as.
pub fn album_preset(job: &Job, globals: &Value) -> String {
    album_setting(Some(job), "scan_profile", None)
        .and_then(|value| value.as_str().map(str::to_string))
        .filter(|word| !word.is_empty())
        .or_else(|| {
            job.scan_profile
                .as_deref()
                .filter(|word| !word.is_empty())
                .map(str::to_string)
        })
        .or_else(|| {
            globals
                .get("scan_profile")
                .and_then(Value::as_str)
                .filter(|word| !word.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "motorsport".to_string())
}

/// Resolve the declarative [`WorkflowSpec`] for an album from its `Job` row
/// and global settings.
pub fn album_workflow(job: Option<&Job>, globals: Option<&Value>) -> WorkflowSpec {
    let mut settings = CoreSettings::default();
    if let Some(on) =
        album_setting(job, "use_dealer_tagger", globals).and_then(|value| value.as_bool())
    {
        settings.use_dealer_tagger = on;
    }
    if let Some(mode) = album_setting(job, "workflow_mode", globals)
        .and_then(|value| value.as_str().map(str::to_string))
    {
        settings.workflow_mode = mode;
    }
    if let Some(overrides) = album_setting(job, "overrides", None)
        .as_ref()
        .and_then(Value::as_object)
    {
        settings.overrides = overrides.clone();
    }
    if let Some(defaults) = album_setting(job, "user_defaults", globals)
        .as_ref()
        .and_then(Value::as_object)
    {
        settings.user_defaults = defaults.clone();
    }
    let preset_word = album_setting(job, "scan_profile", None)
        .and_then(|value| value.as_str().map(str::to_string))
        .filter(|word| !word.is_empty())
        .or_else(|| {
            job.and_then(|job| job.scan_profile.as_deref())
                .filter(|word| !word.is_empty())
                .map(str::to_string)
        })
        .or_else(|| {
            globals
                .and_then(|globals| globals.get("scan_profile"))
                .and_then(Value::as_str)
                .filter(|word| !word.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "motorsport".to_string());
    ShootPreset::parse(&preset_word).workflow(&settings)
}

/// What an album looks for and reads, as the engine resolves it: its shoot type,
/// the photographer's defaults it was given for that type, and its own switches
/// over both.
pub fn album_lanes(job: &Job, globals: &Value) -> Lanes {
    let switches = |key: &str| {
        album_setting(Some(job), key, None)
            .as_ref()
            .and_then(Value::as_object)
            .map(Overrides::from_map)
            .unwrap_or_default()
    };
    Lanes::resolve_with(
        ShootPreset::parse(&album_preset(job, globals)),
        &switches("overrides"),
        &switches("user_defaults"),
    )
}

/// The colour labels an album's photos get.
pub fn album_palette(job: &Job, globals: &Value) -> LabelPalette<'static> {
    let label =
        |key: &str, usual: &str| album_word(job, key, globals).unwrap_or_else(|| usual.to_string());
    LabelPalette::from_options(
        Some(&label("pick_label", "Blue")),
        Some(&label("high_star_label", "Green")),
        Some(&label("mid_star_label", "Yellow")),
        Some(&label("low_star_label", "Red")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_albums_lanes_are_its_type_its_given_defaults_and_its_own_switches() {
        let job = |own: Value| Job {
            settings_json: Some(own.to_string()),
            ..Job::default()
        };
        let globals = json!({ "scan_profile": "motorsport", "user_defaults": {} });
        let plain = album_lanes(&job(json!({})), &globals);
        assert!(plain.numbers && !plain.animals, "the library's shoot type");
        let given = json!({ "user_defaults": { "animals": true, "numbers": false } });
        let lanes = album_lanes(&job(given.clone()), &globals);
        assert!(lanes.animals && !lanes.numbers);
        let mut own = given;
        own["overrides"] = json!({ "animals": false });
        let lanes = album_lanes(&job(own), &globals);
        assert!(!lanes.animals && !lanes.numbers);
        let wedding = job(json!({ "scan_profile": "wedding" }));
        assert!(!album_lanes(&wedding, &globals).numbers);
    }

    #[test]
    fn an_album_setting_is_the_album_override_else_the_global_default() {
        let job = Job {
            settings_json: Some(json!({"read_numbers": false}).to_string()),
            ..Job::default()
        };
        assert_eq!(
            album_setting(
                Some(&job),
                "read_numbers",
                Some(&json!({"read_numbers": true}))
            ),
            Some(json!(false))
        );
        assert_eq!(
            album_setting(
                Some(&job),
                "read_plates",
                Some(&json!({"read_plates": true}))
            ),
            Some(json!(true))
        );
        assert_eq!(
            album_setting(
                Some(&Job {
                    settings_json: Some("broken".to_string()),
                    ..Job::default()
                }),
                "read_plates",
                Some(&json!({"read_plates": false}))
            ),
            Some(json!(false))
        );
        assert_eq!(
            album_setting(None, "read_plates", Some(&json!({"read_plates": true}))),
            Some(json!(true))
        );
    }

    #[test]
    fn album_workflow_resolves_dealership_and_subject_specs() {
        let dealer = Job {
            scan_profile: Some("auto-dealer".into()),
            ..Job::default()
        };
        let wf = album_workflow(Some(&dealer), None);
        assert_eq!(wf.id, "dealership");
        assert!(wf.is_single_vehicle());
        assert!(!wf.runs_detect());
        assert!(!wf.runs_identify());
        assert!(wf.runs_shot_tagger());
        assert!(wf.runs_frame_plates());

        let dealer_no_tagger = Job {
            scan_profile: Some("auto-dealer".into()),
            settings_json: Some(json!({ "use_dealer_tagger": false }).to_string()),
            ..Job::default()
        };
        let wf_off = album_workflow(Some(&dealer_no_tagger), None);
        assert_eq!(wf_off.id, "dealership");
        assert!(!wf_off.runs_shot_tagger());
        assert!(!wf_off.runs_frame_plates());

        let ms = album_workflow(None, Some(&json!({ "scan_profile": "motorsport" })));
        assert_eq!(ms.id, "subjects");
        assert!(ms.runs_detect());
        assert!(ms.runs_identify());
        assert!(!ms.is_single_vehicle());
    }
}
