//! What Conrod does for a shoot type, as the photographer sees it.
//!
//! Port of `frontend/src/lib/presetPolicy.mjs`, rewritten against the engine's
//! own policy table (`conrod_core::profile`): the summary, the album's switches
//! and the photographer's defaults all resolve through `Lanes`, so the page and
//! the scanner cannot drift. `presetPolicies.mjs` (generated JSON) is not ported.

use conrod_core::profile::{Feature, Lanes, Overrides, ShootPreset};
use serde::Deserialize;
use serde_json::{Map, Value};

/// Detector and reader keys, as the engine stores them in the album's `overrides`.
pub const DETECT_KEYS: [&str; 4] = ["vehicles", "people", "faces", "animals"];
pub const READ_KEYS: [&str; 5] = ["numbers", "plates", "make_model", "sponsors", "names"];
/// The moment judge's two switches: spot moments, and let them help choose keepers.
pub const MOMENT_KEYS: [&str; 2] = ["moments_detect", "moments_rank"];

/// One detector or reader row of a summary.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Row {
    pub key: String,
    pub label: String,
    pub on: bool,
    /// What clearing the album's switch goes back to.
    pub default: bool,
    pub overridden: bool,
    pub requires: Option<String>,
    pub blocked: bool,
}

/// One moment of the shoot's vocabulary.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct VocabularyEntry {
    pub key: String,
    pub label: String,
    pub weight: f64,
}

/// The moment judge's two rows and the shoot's vocabulary.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MomentSummary {
    pub detect: Row,
    pub rank: Row,
    pub vocabulary: Vec<VocabularyEntry>,
}

/// The compact "what Conrod will do" summary for one shoot type.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Summary {
    pub preset: String,
    pub label: String,
    pub profile: String,
    pub detects: Vec<Row>,
    pub reads: Vec<Row>,
    pub moments: MomentSummary,
    #[serde(rename = "panForgiven")]
    pub pan_forgiven: bool,
    pub blur: String,
    #[serde(rename = "levelCheck")]
    pub level_check: bool,
    #[serde(rename = "darkOk")]
    pub dark_ok: bool,
    #[serde(rename = "highKeyOk")]
    pub high_key_ok: bool,
    #[serde(rename = "deliverMost")]
    pub deliver_most: bool,
}

impl Summary {
    /// Every detector, reader and moment row, in the page's order.
    pub fn rows(&self) -> Vec<&Row> {
        let mut rows: Vec<&Row> = self.detects.iter().collect();
        rows.extend(self.reads.iter());
        rows.push(&self.moments.detect);
        rows.push(&self.moments.rank);
        rows
    }

    /// The row with this key, wherever it lives.
    pub fn row(&self, key: &str) -> Option<&Row> {
        self.rows().into_iter().find(|row| row.key == key)
    }
}

fn summary_of(preset: ShootPreset, overrides: &Overrides, user: &Overrides) -> Summary {
    let value = Lanes::resolve_with(preset, false, overrides, user).summary();
    serde_json::from_value(value).unwrap_or_default()
}

/// The summary the UI keeps for each preset's defaults, straight from the table.
pub fn default_summary(preset: Option<&str>) -> Summary {
    let id = preset
        .map(|preset| preset.trim().to_lowercase())
        .unwrap_or_default();
    let preset = ShootPreset::from_name(&id).unwrap_or(ShootPreset::Mix);
    summary_of(preset, &Overrides::default(), &Overrides::default())
}

fn stored_map(stored: Option<&Value>) -> Map<String, Value> {
    match stored {
        Some(Value::Object(map)) => map.clone(),
        _ => Map::new(),
    }
}

fn overrides_from(map: &Map<String, Value>) -> Overrides {
    Overrides::from_map(map)
}

/// The album's stored `overrides` as a plain `{key: boolean}`; anything else in
/// it is ignored.
pub fn overrides_of(stored: Option<&Value>) -> Map<String, Value> {
    let mut out = Map::new();
    if let Some(Value::Object(map)) = stored {
        for key in DETECT_KEYS
            .iter()
            .chain(READ_KEYS.iter())
            .chain(MOMENT_KEYS.iter())
        {
            if let Some(Value::Bool(on)) = map.get(*key) {
                out.insert(key.to_string(), Value::Bool(*on));
            }
        }
    }
    out
}

/// The summary with these switches applied, the way the engine resolves them:
/// the album's `overrides`, then the photographer's own `user` defaults for the
/// type, then the type's policy (a reader needs its detector).
pub fn apply_overrides(
    summary: &Summary,
    overrides: Option<&Value>,
    user: Option<&Value>,
) -> Summary {
    let map = stored_map(overrides);
    let user_map = stored_map(user);
    let preset = ShootPreset::from_name(&summary.preset).unwrap_or(ShootPreset::Mix);
    summary_of(preset, &overrides_from(&map), &overrides_from(&user_map))
}

/// The overrides after the photographer flips `row`: a switch back at the type's
/// default stops being an override.
pub fn next_overrides(overrides: Option<&Value>, row: &Row, on: bool) -> Map<String, Value> {
    let mut next = overrides_of(overrides);
    if on == row.default {
        next.remove(&row.key);
    } else {
        next.insert(row.key.clone(), Value::Bool(on));
    }
    next
}

/// The album's switches as the sheet opens: what was stored, plus the older
/// habit of a shoot with its decision step off and moments to spot keeping
/// moments off too (React's `seedOverrides`).
pub fn seed_overrides(
    preset: &str,
    stored: Option<&Value>,
    identify_decision: Option<bool>,
) -> Map<String, Value> {
    let base = overrides_of(stored);
    if identify_decision == Some(false)
        && !base.contains_key("moments_detect")
        && !default_summary(Some(preset)).moments.vocabulary.is_empty()
    {
        let mut seeded = base;
        seeded.insert("moments_detect".to_string(), Value::Bool(false));
        return seeded;
    }
    base
}

/// The album's resolved lanes for a summary and the same switches the summary
/// was made with; what the shoot's own words (subjects) need.
pub fn lanes_of(summary: &Summary, overrides: Option<&Value>, user: Option<&Value>) -> Lanes {
    let preset = ShootPreset::from_name(&summary.preset).unwrap_or(ShootPreset::Mix);
    Lanes::resolve_with(
        preset,
        false,
        &overrides_from(&stored_map(overrides)),
        &overrides_from(&stored_map(user)),
    )
}

/// Whether the row's reader is on in this summary.
pub fn is_on(summary: &Summary, key: &str) -> bool {
    summary
        .rows()
        .into_iter()
        .any(|row| row.key == key && row.on)
}

/// The settings that are not switches, as short plain sentences.
pub fn note_list(summary: &Summary) -> Vec<String> {
    let mut notes: Vec<String> = Vec::new();
    notes.push(if summary.pan_forgiven {
        "Panning blur is forgiven".to_string()
    } else {
        "Soft backgrounds are not forgiven".to_string()
    });
    let level = match summary.blur.as_str() {
        "critical" => "critical",
        "strict" => "strict",
        "lenient" => "lenient",
        _ => "moderate",
    };
    notes.push(format!("Blur check: {level}"));
    if summary.level_check {
        notes.push("Horizon and verticals checked".to_string());
    }
    if summary.dark_ok {
        notes.push("Dark frames are fine".to_string());
    }
    if summary.high_key_ok {
        notes.push("Bright, high-key frames are fine".to_string());
    }
    if summary.deliver_most {
        notes.push("Keeps nearly everything".to_string());
    }
    notes
}

/// The label of the row a blocked row waits for ("needs Cars & bikes").
pub fn needs_label(summary: &Summary, row: &Row) -> String {
    let Some(requires) = row.requires.as_deref() else {
        return String::new();
    };
    match summary.row(requires) {
        Some(need) => format!("needs {}", need.label),
        None => String::new(),
    }
}

/// Sidebar tabs the shoot can fill, from what it reads.
pub const FACET_ORDER: [&str; 7] = [
    "number", "plate", "make", "team", "person", "subject", "moment",
];

/// Sidebar tabs the shoot can fill: numbers, plates, makes, teams (sponsors),
/// people, subjects, moments.
pub fn facets_from_summary(summary: &Summary) -> Vec<&'static str> {
    let on = |key: &str| is_on(summary, key);
    let wanted = |kind: &str| -> bool {
        match kind {
            "number" => on("numbers"),
            "plate" => on("plates"),
            "make" => on("make_model"),
            "team" => on("sponsors"),
            "person" => on("names") || on("faces") || on("people"),
            "subject" => on("animals"),
            "moment" => on("moments_detect"),
            _ => false,
        }
    };
    FACET_ORDER
        .iter()
        .copied()
        .filter(|kind| wanted(kind))
        .collect()
}

/// The feature a key names, for callers that patch one switch.
pub fn feature_of(key: &str) -> Option<Feature> {
    Feature::parse(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn summary(preset: &str) -> Summary {
        default_summary(Some(preset))
    }

    fn map(value: Value) -> Map<String, Value> {
        match value {
            Value::Object(map) => map,
            _ => Map::new(),
        }
    }

    #[test]
    fn the_type_picker_lists_auto_and_exactly_the_presets_the_engine_knows() {
        assert!(ShootPreset::ALL.len() >= 28, "the engine's preset list");
        for preset in ShootPreset::ALL {
            let summary = default_summary(Some(preset.name()));
            assert_eq!(
                summary.preset,
                preset.name(),
                "{} has a summary",
                preset.name()
            );
            assert_eq!(summary.label, preset.label());
        }
        // Auto is an album state, not a preset the policy table carries.
        assert_eq!(ShootPreset::from_name("auto"), None);
        assert_eq!(default_summary(Some("auto")).preset, "mix");
        let names: std::collections::BTreeSet<&str> = ShootPreset::ALL
            .iter()
            .map(|preset| preset.name())
            .collect();
        assert_eq!(
            names.len(),
            ShootPreset::ALL.len(),
            "every preset is named once"
        );
    }

    #[test]
    fn every_summary_lists_every_detector_and_reader_the_engine_can_switch() {
        for preset in ShootPreset::ALL {
            let summary = default_summary(Some(preset.name()));
            assert_eq!(
                summary
                    .detects
                    .iter()
                    .map(|r| r.key.as_str())
                    .collect::<Vec<_>>(),
                DETECT_KEYS,
                "{}",
                preset.name()
            );
            assert_eq!(
                summary
                    .reads
                    .iter()
                    .map(|r| r.key.as_str())
                    .collect::<Vec<_>>(),
                READ_KEYS,
                "{}",
                preset.name()
            );
            assert_eq!(summary.preset, preset.name());
            for row in summary.detects.iter().chain(summary.reads.iter()) {
                assert!(!row.label.is_empty(), "{} {}", preset.name(), row.key);
            }
        }
    }

    #[test]
    fn race_numbers_are_on_for_competition_and_off_where_they_would_be_noise() {
        for id in [
            "motorsport",
            "motorsport-burnouts",
            "motorsport-track",
            "motorsport-rally",
            "sport-cycling",
            "sport-action",
            "mix",
        ] {
            assert!(is_on(&summary(id), "numbers"), "{id}");
        }
        for id in [
            "motorsport-meet",
            "auto-dealer",
            "aviation",
            "portrait",
            "wedding",
            "concert",
            "event-shows",
            "landscape",
            "property-listing",
        ] {
            assert!(!is_on(&summary(id), "numbers"), "{id}");
        }
    }

    #[test]
    fn cars_are_an_option_everywhere_and_on_by_default_only_where_they_are_the_subject() {
        for preset in ShootPreset::ALL {
            let summary = default_summary(Some(preset.name()));
            let row = summary.row("vehicles").unwrap();
            // Vehicles is never blocked, always available.
            assert!(!row.blocked, "{}: vehicles is never blocked", preset.name());
        }
        for id in [
            "motorsport",
            "motorsport-meet",
            "auto-dealer",
            "mix",
            "motorsport-rally",
        ] {
            assert!(is_on(&summary(id), "vehicles"), "{id}");
        }
        for id in [
            "event-shows",
            "portrait",
            "wedding",
            "concert",
            "event-parties",
            "landscape",
        ] {
            assert!(!is_on(&summary(id), "vehicles"), "{id}");
        }
    }

    #[test]
    fn switching_a_detector_or_reader_works_both_ways_on_every_type() {
        for preset in ShootPreset::ALL {
            let base = default_summary(Some(preset.name()));
            for row in base.detects.iter().chain(base.reads.iter()) {
                for on in [true, false] {
                    // A reader needs its detector: switch that on too.
                    let mut overrides = Map::new();
                    if let Some(requires) = &row.requires {
                        overrides.insert(requires.clone(), Value::Bool(true));
                    }
                    overrides.insert(row.key.clone(), Value::Bool(on));
                    let applied =
                        apply_overrides(&base, Some(&Value::Object(overrides)), Some(&json!({})));
                    assert_eq!(
                        is_on(&applied, &row.key),
                        on,
                        "{} {} {on}",
                        preset.name(),
                        row.key
                    );
                    assert!(
                        applied.row(&row.key).unwrap().overridden,
                        "{} {} overdrawn",
                        preset.name(),
                        row.key
                    );
                }
            }
        }
    }

    #[test]
    fn a_reader_is_blocked_while_its_detector_is_off() {
        let track = apply_overrides(
            &summary("motorsport-track"),
            Some(&json!({ "vehicles": false })),
            Some(&json!({})),
        );
        for key in ["numbers", "plates", "make_model", "sponsors"] {
            let row = track.row(key).unwrap();
            assert!(!row.on, "{key}");
            assert!(row.blocked, "{key}");
            assert_eq!(needs_label(&track, row), "needs Cars & bikes");
        }
        let wedding = apply_overrides(
            &summary("wedding"),
            Some(&json!({ "faces": false })),
            Some(&json!({})),
        );
        assert!(!is_on(&wedding, "names"));
        assert_eq!(
            needs_label(&wedding, wedding.row("names").unwrap()),
            "needs Faces & eyes"
        );
        // Switching the detector back restores what the album had.
        let back = apply_overrides(
            &summary("motorsport-track"),
            Some(&json!({ "vehicles": true, "numbers": false })),
            Some(&json!({})),
        );
        assert!(!is_on(&back, "numbers"));
        assert!(is_on(&back, "plates"));
    }

    #[test]
    fn a_switch_back_at_the_default_stops_being_an_override() {
        let shows = summary("event-shows");
        let vehicles = &shows.detects[0];
        let on = next_overrides(None, vehicles, true);
        assert_eq!(on, map(json!({ "vehicles": true })));
        assert_eq!(
            next_overrides(Some(&Value::Object(on.clone())), vehicles, false),
            Map::new()
        );
        assert_eq!(
            next_overrides(Some(&json!({ "numbers": false })), vehicles, true),
            map(json!({ "numbers": false, "vehicles": true }))
        );
        // Input is never changed.
        let kept = map(json!({ "vehicles": true }));
        next_overrides(Some(&Value::Object(kept.clone())), vehicles, false);
        assert_eq!(kept, map(json!({ "vehicles": true })));
    }

    #[test]
    fn stored_overrides_are_read_leniently() {
        assert_eq!(
            overrides_of(Some(
                &json!({ "vehicles": true, "faces": "yes", "bogus": false, "numbers": false })
            )),
            map(json!({ "vehicles": true, "numbers": false }))
        );
        for bad in [json!(null), json!(3), json!("x"), json!([]), json!([true])] {
            assert_eq!(overrides_of(Some(&bad)), Map::new());
        }
        assert_eq!(overrides_of(None), Map::new());
    }

    #[test]
    fn the_notes_say_what_is_not_a_switch_in_plain_words() {
        assert_eq!(
            note_list(&summary("motorsport-track")),
            ["Panning blur is forgiven", "Blur check: critical"]
        );
        assert!(
            note_list(&summary("landscape")).contains(&"Horizon and verticals checked".to_string())
        );
        assert!(note_list(&summary("concert")).contains(&"Dark frames are fine".to_string()));
        assert!(
            note_list(&summary("property-report")).contains(&"Keeps nearly everything".to_string())
        );
        assert!(note_list(&summary("portrait"))
            .contains(&"Soft backgrounds are not forgiven".to_string()));
    }

    #[test]
    fn the_sidebar_tabs_follow_what_the_shoot_reads() {
        assert_eq!(facets_from_summary(&summary("landscape")), ["moment"]);
        assert!(facets_from_summary(&summary("property-listing")).is_empty());
        assert_eq!(
            facets_from_summary(&apply_overrides(
                &summary("portrait"),
                Some(&json!({ "vehicles": true, "numbers": true })),
                Some(&json!({}))
            )),
            ["number", "person", "subject", "moment"]
        );
        assert_eq!(default_summary(Some("nonsense")).preset, "mix");
        assert_eq!(default_summary(Some("Motorsport ")).preset, "motorsport");
    }

    #[test]
    fn the_moment_switches_are_on_where_the_type_has_moments_and_ranking_needs_detecting() {
        for preset in ShootPreset::ALL {
            let summary = default_summary(Some(preset.name()));
            assert_eq!(
                [
                    summary.moments.detect.key.as_str(),
                    summary.moments.rank.key.as_str()
                ],
                MOMENT_KEYS,
                "{}",
                preset.name()
            );
            let has = !summary.moments.vocabulary.is_empty();
            assert_eq!(summary.moments.detect.default, has, "{}", preset.name());
            assert_eq!(summary.moments.rank.default, has, "{}", preset.name());
            for moment in summary.moments.vocabulary.iter() {
                assert!(!moment.label.is_empty(), "{} {}", preset.name(), moment.key);
                assert!(
                    moment.weight > 0.0 && moment.weight <= 1.0,
                    "{} {}",
                    preset.name(),
                    moment.key
                );
            }
        }
        let off = apply_overrides(
            &summary("wedding"),
            Some(&json!({ "moments_detect": false })),
            Some(&json!({})),
        );
        assert!(!is_on(&off, "moments_detect"));
        assert!(!is_on(&off, "moments_rank"));
        assert!(off.moments.rank.blocked);
        assert_eq!(needs_label(&off, &off.moments.rank), "needs Spot moments");
        let rank_off = apply_overrides(
            &summary("wedding"),
            Some(&json!({ "moments_rank": false })),
            Some(&json!({})),
        );
        assert!(is_on(&rank_off, "moments_detect"));
        assert!(!is_on(&rank_off, "moments_rank"));
        // A wedding's moments are the wedding's, a track day's are the track's.
        let keys = |id: &str| -> Vec<String> {
            default_summary(Some(id))
                .moments
                .vocabulary
                .into_iter()
                .map(|moment| moment.key)
                .collect()
        };
        assert!(keys("wedding").contains(&"first_kiss".to_string()));
        assert!(!keys("wedding").contains(&"tyre_smoke".to_string()));
        assert!(keys("motorsport-track").contains(&"tyre_smoke".to_string()));
        assert!(!keys("motorsport-track").contains(&"first_kiss".to_string()));
    }

    #[test]
    fn a_shoot_with_its_decision_step_off_opens_with_moments_off() {
        // A motorsport shoot has moments to spot, so an album whose decision
        // step was off starts with the moments switch off too.
        assert_eq!(
            seed_overrides("motorsport", None, Some(false)),
            map(json!({ "moments_detect": false }))
        );
        // A stored switch wins; the album's own choice is never overwritten.
        assert_eq!(
            seed_overrides(
                "motorsport",
                Some(&json!({ "moments_detect": true })),
                Some(false)
            ),
            map(json!({ "moments_detect": true }))
        );
        // A shoot with no moments vocabulary has nothing to switch off.
        let landscape = default_summary(Some("landscape"));
        let has_moments = !landscape.moments.vocabulary.is_empty();
        let seeded = seed_overrides("landscape", None, Some(false));
        assert_eq!(seeded.contains_key("moments_detect"), has_moments);
        // With the decision step on, the album's switches are just what was
        // stored, and nothing else.
        assert_eq!(
            seed_overrides("motorsport", Some(&json!({ "numbers": false })), Some(true)),
            map(json!({ "numbers": false }))
        );
        assert_eq!(
            seed_overrides("motorsport", Some(&json!({ "numbers": false })), None),
            map(json!({ "numbers": false }))
        );
    }

    #[test]
    fn the_shoot_s_own_words_follow_the_resolved_lanes() {
        use crate::subjects::{subject_kind, subject_words};

        let kinds = |preset: &str, overrides: Value, user: Value| {
            let summary = default_summary(Some(preset));
            let applied = apply_overrides(&summary, Some(&overrides), Some(&user));
            let lanes = lanes_of(&applied, Some(&overrides), Some(&user));
            subject_kind(Some(&lanes))
        };
        assert_eq!(kinds("motorsport", json!({}), json!({})), "vehicles");
        assert_eq!(kinds("wedding", json!({}), json!({})), "people");
        // The album's own switch changes the words: a portrait shoot that
        // looks for cars talks about vehicles.
        assert_eq!(
            kinds("portrait", json!({ "vehicles": true }), json!({})),
            "vehicles"
        );
        // The photographer's defaults count too, and the album's switch wins.
        assert_eq!(
            kinds(
                "event-shows",
                json!({ "vehicles": true }),
                json!({ "vehicles": false })
            ),
            "vehicles"
        );
        assert_eq!(
            kinds(
                "event-shows",
                json!({ "vehicles": false }),
                json!({ "vehicles": true })
            ),
            "subjects"
        );
        let wedding = default_summary(Some("wedding"));
        let lanes = lanes_of(&wedding, Some(&json!({})), Some(&json!({})));
        assert_eq!(subject_words(Some(&lanes)).many, "people");
    }
}
