//! The stacking choices: how a shoot's frames become bursts and stacks.
//!
//! Port of the non-visual half of `frontend/src/components/GroupingFields.tsx`:
//! the five choices, their defaults, the pause bounds, and the six keys the
//! album's settings take. The same answers feed the Shoot settings sheet (L44a)
//! and the Import sheet's advanced block (L46b), so one sheet cannot drift from
//! the other. The words are on the control (`shoot-settings-grouping.slint`).

use serde_json::{Map, Value};

use crate::i18n::t;

/// The sensitivity choices, in the order the picker lists them: id, name, hint.
pub const SENSITIVITIES: [(&str, &str, &str); 4] = [
    (
        "off",
        "Off",
        "One stack per burst: a burst of shooting is never cut. Stacking stays on, so this is not the same as Stack photos off.",
    ),
    (
        "gentle",
        "Gentle",
        "Only a big change of subject starts a new stack: fewer, longer stacks.",
    ),
    (
        "normal",
        "Normal",
        "The measured balance between a change of subject and a new stack.",
    ),
    (
        "eager",
        "Eager",
        "The smallest change of subject starts a new stack: more, shorter stacks.",
    ),
];

/// The sentence under the pause field.
pub const PAUSE_HINT: &str =
    "Frames further apart than this start a new stack, if the picture also changed. 0 never splits on a pause.";

/// What the sheet has when nothing is stored: React's `GROUPING_DEFAULTS`.
pub const DEFAULT_PAUSE: f64 = 0.8;
pub const DEFAULT_SENSITIVITY: &str = "normal";

/// The six settings keys a grouping change writes, in the engine's own
/// (snake_case) spelling.
pub const GROUPING_KEYS: [&str; 6] = [
    "grouping_stacks",
    "grouping_sensitivity",
    "grouping_pause",
    "grouping_keep_pans",
    "grouping_merge",
    "grouping_focus_anchor",
];

/// The five grouping choices from a settings blob (an album's, the defaults, or
/// an older payload), always complete.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupingValues {
    pub stacks: bool,
    pub sensitivity: &'static str,
    pub pause: f64,
    pub keep_pans: bool,
    pub merge: bool,
    pub focus_anchor: bool,
}

impl Default for GroupingValues {
    fn default() -> GroupingValues {
        GroupingValues {
            stacks: true,
            sensitivity: DEFAULT_SENSITIVITY,
            pause: DEFAULT_PAUSE,
            keep_pans: true,
            merge: true,
            focus_anchor: true,
        }
    }
}

/// Whatever was stored (or nothing) becomes a stop the sheets can show.
pub fn sensitivity_of(value: Option<&str>) -> &'static str {
    value
        .and_then(|value| {
            SENSITIVITIES
                .iter()
                .find(|(id, _, _)| *id == value)
                .map(|(id, _, _)| *id)
        })
        .unwrap_or(DEFAULT_SENSITIVITY)
}

/// A sensitivity as the picker's index.
pub fn sensitivity_index(value: Option<&str>) -> i32 {
    let stop = sensitivity_of(value);
    SENSITIVITIES
        .iter()
        .position(|(id, _, _)| *id == stop)
        .unwrap_or(2) as i32
}

/// The sensitivity at an index the picker was given, clamped to the four.
pub fn sensitivity_id(index: i64) -> &'static str {
    let at = index.clamp(0, SENSITIVITIES.len() as i64 - 1) as usize;
    SENSITIVITIES[at].0
}

/// The picker's words for a sensitivity.
pub fn sensitivity_label(value: Option<&str>) -> String {
    let stop = sensitivity_of(value);
    let name = SENSITIVITIES
        .iter()
        .find(|(id, _, _)| *id == stop)
        .map(|(_, name, _)| *name)
        .unwrap_or(SENSITIVITIES[2].1);
    t(name, None, None)
}

/// The sentence under the picker for the sensitivity that is on.
pub fn sensitivity_hint(value: Option<&str>) -> String {
    let stop = sensitivity_of(value);
    let hint = SENSITIVITIES
        .iter()
        .find(|(id, _, _)| *id == stop)
        .map(|(_, _, hint)| *hint)
        .unwrap_or(SENSITIVITIES[2].2);
    t(hint, None, None)
}

/// A stored pause as seconds: never below zero, never past ten, and the usual
/// 0.8 s when nothing usable is stored.
pub fn pause_of(value: Option<f64>) -> f64 {
    match value {
        Some(seconds) if seconds.is_finite() && seconds >= 0.0 => seconds.min(10.0),
        _ => DEFAULT_PAUSE,
    }
}

fn flag(raw: &Map<String, Value>, key: &str, fallback: bool) -> bool {
    raw.get(key).and_then(Value::as_bool).unwrap_or(fallback)
}

/// The five grouping choices from a settings blob (an album's, the defaults, or
/// an older payload), always complete.
pub fn grouping_of(settings: Option<&Value>) -> GroupingValues {
    let raw = match settings {
        Some(Value::Object(map)) => map,
        _ => return GroupingValues::default(),
    };
    GroupingValues {
        stacks: flag(raw, "grouping_stacks", true),
        sensitivity: sensitivity_of(raw.get("grouping_sensitivity").and_then(Value::as_str)),
        pause: pause_of(raw.get("grouping_pause").and_then(Value::as_f64)),
        keep_pans: flag(raw, "grouping_keep_pans", true),
        merge: flag(raw, "grouping_merge", true),
        focus_anchor: flag(raw, "grouping_focus_anchor", true),
    }
}

/// The six keys a save sends for these choices, exactly as React's
/// `GroupingValues` spread them into the settings patch.
pub fn grouping_patch(values: &GroupingValues) -> Map<String, Value> {
    let mut patch = Map::new();
    patch.insert("grouping_stacks".to_string(), Value::Bool(values.stacks));
    patch.insert(
        "grouping_sensitivity".to_string(),
        Value::String(values.sensitivity.to_string()),
    );
    patch.insert("grouping_pause".to_string(), Value::from(values.pause));
    patch.insert(
        "grouping_keep_pans".to_string(),
        Value::Bool(values.keep_pans),
    );
    patch.insert("grouping_merge".to_string(), Value::Bool(values.merge));
    patch.insert(
        "grouping_focus_anchor".to_string(),
        Value::Bool(values.focus_anchor),
    );
    patch
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn nothing_stored_gives_the_usual_five_choices() {
        for empty in [
            None,
            Some(&json!(null)),
            Some(&json!("x")),
            Some(&json!([])),
        ] {
            assert_eq!(grouping_of(empty), GroupingValues::default());
        }
        let defaults = grouping_of(None);
        assert!(defaults.stacks && defaults.keep_pans && defaults.merge);
        assert!(defaults.focus_anchor);
        assert_eq!(defaults.sensitivity, "normal");
        assert_eq!(defaults.pause, 0.8);
    }

    #[test]
    fn stored_choices_are_read_leniently() {
        let read = grouping_of(Some(&json!({
            "grouping_stacks": false,
            "grouping_sensitivity": "eager",
            "grouping_pause": 2.5,
            "grouping_keep_pans": false,
            "grouping_merge": false,
            "grouping_focus_anchor": false,
        })));
        assert_eq!(
            read,
            GroupingValues {
                stacks: false,
                sensitivity: "eager",
                pause: 2.5,
                keep_pans: false,
                merge: false,
                focus_anchor: false,
            }
        );
        // A word no picker offers, a pause out of range, and a non-boolean:
        // each falls back on its own.
        let odd = grouping_of(Some(&json!({
            "grouping_sensitivity": "wild",
            "grouping_pause": 40,
            "grouping_stacks": "no",
        })));
        assert_eq!(odd.sensitivity, "normal");
        assert_eq!(odd.pause, 10.0);
        assert!(odd.stacks);
    }

    #[test]
    fn the_pause_keeps_its_bounds_and_its_default() {
        assert_eq!(pause_of(None), 0.8);
        assert_eq!(pause_of(Some(0.0)), 0.0);
        assert_eq!(pause_of(Some(10.0)), 10.0);
        assert_eq!(pause_of(Some(11.5)), 10.0);
        assert_eq!(pause_of(Some(-1.0)), 0.8);
        assert_eq!(pause_of(Some(f64::NAN)), 0.8);
        assert_eq!(pause_of(Some(f64::INFINITY)), 0.8);
    }

    #[test]
    fn the_sensitivity_picker_round_trips_its_four_stops() {
        for (index, (id, name, hint)) in SENSITIVITIES.iter().enumerate() {
            assert_eq!(sensitivity_index(Some(id)), index as i32);
            assert_eq!(sensitivity_id(index as i64), *id);
            assert_eq!(sensitivity_label(Some(id)), *name);
            assert_eq!(sensitivity_hint(Some(id)), *hint);
        }
        assert_eq!(sensitivity_id(-4), "off");
        assert_eq!(sensitivity_id(99), "eager");
        assert_eq!(sensitivity_index(Some("none")), 2);
    }

    #[test]
    fn the_save_sends_the_six_keys_in_the_engine_s_own_words() {
        let patch = grouping_patch(&GroupingValues::default());
        let mut keys: Vec<&String> = patch.keys().collect();
        keys.sort();
        let mut wanted: Vec<&str> = GROUPING_KEYS.to_vec();
        wanted.sort();
        assert_eq!(keys, wanted);
        assert_eq!(patch["grouping_sensitivity"], json!("normal"));
        assert_eq!(patch["grouping_pause"], json!(0.8));
        assert_eq!(patch["grouping_stacks"], json!(true));
    }
}
