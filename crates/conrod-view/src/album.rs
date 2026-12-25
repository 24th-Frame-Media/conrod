//! Per-album Review view preferences and album-level settings.
//!
//! Port of `frontend/src/lib/album.mjs`. Pure: the stored JSON text is handed
//! in, never read from a browser store.

use conrod_core::profile::{Lanes, Overrides, ShootPreset};
use serde_json::Value;

use crate::side_filters::LabelPalette;
use crate::types::Job;

pub const GROUPINGS: [&str; 4] = ["bursts", "vehicles", "dupes", "flat"];
pub const SORTS: [&str; 6] = ["review", "best", "worst", "frame", "pick", "taste"];
pub const VIEWS: [&str; 6] = [
    "all",
    "keepers",
    "undecided",
    "rejected",
    "top3",
    "needsLook",
];

/// View ids from older builds, mapped to the closest current one.
fn legacy_view(view: &str) -> Option<&'static str> {
    match view {
        "kept" | "picks" => Some("keepers"),
        "stacks" | "vehicles" => Some("all"),
        "review" => Some("undecided"),
        _ => None,
    }
}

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

/// The key an album's view prefs are stored under.
pub fn prefs_key(job_id: i64) -> String {
    format!("conrod.review.view.{job_id}")
}

/// Whatever was stored (or nothing) becomes a complete, valid set of prefs.
pub fn normalise_prefs(raw: Option<&Value>) -> ReviewPrefs {
    let object = raw.and_then(Value::as_object);
    let get = |key: &str| object.and_then(|object| object.get(key));
    let text = |key: &str| get(key).and_then(Value::as_str);
    let view = get("view")
        .and_then(Value::as_str)
        .map(|view| legacy_view(view).unwrap_or(view));
    ReviewPrefs {
        grouping: text("grouping")
            .filter(|grouping| GROUPINGS.contains(grouping))
            .unwrap_or("bursts")
            .to_string(),
        sort: text("sort")
            .filter(|sort| SORTS.contains(sort))
            .unwrap_or("frame")
            .to_string(),
        view: view
            .filter(|view| VIEWS.contains(view))
            .unwrap_or("all")
            .to_string(),
        min_stars: get("minStars")
            .and_then(Value::as_f64)
            .filter(|stars| stars.fract() == 0.0 && (0.0..=5.0).contains(stars))
            .map(|stars| stars as i64)
            .unwrap_or(0),
    }
}

/// `normalise_prefs` over stored JSON text; bad JSON means defaults.
pub fn parse_prefs(text: Option<&str>) -> ReviewPrefs {
    let parsed: Option<Value> = text.and_then(|text| serde_json::from_str(text).ok());
    normalise_prefs(parsed.as_ref())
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
    album_word(job, "scan_profile", globals).unwrap_or_else(|| "motorsport".to_string())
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
    fn stored_view_prefs_are_repaired_unknown_values_fall_back_legacy_view_ids_map_to_a_current_one(
    ) {
        assert_eq!(normalise_prefs(None), ReviewPrefs::default());
        assert_eq!(
            normalise_prefs(Some(&json!({
                "grouping": "flat", "sort": "best", "view": "rejected", "minStars": 3
            }))),
            ReviewPrefs {
                grouping: "flat".to_string(),
                sort: "best".to_string(),
                view: "rejected".to_string(),
                min_stars: 3,
            }
        );
        assert_eq!(
            normalise_prefs(Some(&json!({"view": "picks"}))).view,
            "keepers"
        );
        assert_eq!(
            normalise_prefs(Some(&json!({"view": "kept"}))).view,
            "keepers"
        );
        assert_eq!(
            normalise_prefs(Some(&json!({"view": "stacks"}))).view,
            "all"
        );
        assert_eq!(
            normalise_prefs(Some(&json!({"view": "review"}))).view,
            "undecided"
        );
        assert_eq!(
            normalise_prefs(Some(
                &json!({"grouping": "nonsense", "sort": 7, "minStars": 9})
            ))
            .grouping,
            "bursts"
        );
        assert_eq!(normalise_prefs(Some(&json!({"minStars": 9}))).min_stars, 0);
    }

    #[test]
    fn prefs_survive_a_json_round_trip_and_bad_json_means_defaults_keys_are_per_album() {
        let prefs = ReviewPrefs {
            grouping: "dupes".to_string(),
            sort: "worst".to_string(),
            view: "undecided".to_string(),
            min_stars: 2,
        };
        let text = serde_json::to_string(&json!({
            "grouping": prefs.grouping,
            "sort": prefs.sort,
            "view": prefs.view,
            "minStars": prefs.min_stars,
        }))
        .unwrap();
        assert_eq!(parse_prefs(Some(&text)), prefs);
        assert_eq!(parse_prefs(Some("{oops")), ReviewPrefs::default());
        assert_eq!(parse_prefs(None), ReviewPrefs::default());
        assert_ne!(prefs_key(1), prefs_key(2));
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
}
