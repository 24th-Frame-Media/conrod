//! Words for when the vision model is not asked: the identify screen's header,
//! the VISION node and the worker cards, plus the album's own vision switch.
//!
//! Port of `frontend/src/lib/vision.mjs`. The engine sends `model: null` and a
//! `vision_off_reason` instead of a model name.

use serde_json::Value;

use crate::i18n::t;
use crate::types::{Job, Settings};

/// Why vision is off: the album chose it, Settings has it off, no service is
/// switched on, or this shoot type has nothing to ask.
pub const VISION_OFF_REASONS: [&str; 4] = ["album", "settings", "no_service", "lanes"];

/// The reason an identify snapshot carries, or `None` when vision is on (or the
/// snapshot predates the field).
pub fn vision_off_reason(live: Option<&Value>) -> Option<&'static str> {
    let reason = live?.get("vision_off_reason")?.as_str()?;
    VISION_OFF_REASONS
        .iter()
        .copied()
        .find(|known| *known == reason)
}

fn parsed_settings(job: Option<&Job>) -> Option<Value> {
    let text = job?.settings_json.as_deref()?;
    serde_json::from_str::<Value>(text).ok()
}

/// The album's own vision choice from its stored settings: `Some(true/false)`
/// when it set one, `None` while it follows the Settings switch.
pub fn album_vision_choice(job: Option<&Job>) -> Option<bool> {
    let stored = parsed_settings(job)?;
    let object = stored.as_object()?;
    object.get("vlm_inherit").filter(|value| !value.is_null())?;
    object.get("use_vlm").and_then(Value::as_bool)
}

fn enabled_service_model(globals: Option<&Settings>) -> Option<String> {
    let settings = globals?;
    if let Some(Value::Array(services)) = settings.get("vlm_services") {
        if let Some(model) = services
            .iter()
            .find(|service| service.get("enabled").and_then(Value::as_bool) == Some(true))
            .and_then(|service| service.get("model"))
            .and_then(Value::as_str)
        {
            return Some(model.to_string());
        }
    }
    settings
        .get("vlm_model")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// The album switch's caption for its own choice (`Some(true)`, `Some(false)`,
/// or `None` to follow Settings): what it does now, and where that comes from.
pub fn album_vision_hint(own: Option<bool>, globals: Option<&Settings>) -> String {
    let model = enabled_service_model(globals)
        .map(|model| model.trim().to_string())
        .unwrap_or_default();
    let global_on = globals
        .and_then(|settings| settings.get("use_vlm"))
        .and_then(Value::as_bool);
    match own {
        Some(true) => {
            if global_on == Some(false) {
                t(
                    "On for this album, although it is off in Settings.",
                    None,
                    None,
                )
            } else {
                t("On for this album.", None, None)
            }
        }
        Some(false) => t(
            "Off for this album. Conrod reads plates and numbers only.",
            None,
            None,
        ),
        None => {
            if global_on == Some(false) {
                t(
                    "Off in Settings, so off here. Switch it on to use it for this album only.",
                    None,
                    None,
                )
            } else if model.is_empty() {
                t("Follows Settings: on.", None, None)
            } else {
                t(
                    "Follows Settings: on, using {model}.",
                    Some(&[("model", model)]),
                    None,
                )
            }
        }
    }
}

/// The choice a ticked or cleared switch means: the same as Settings is no
/// choice (`None`), anything else is the album's own.
pub fn next_album_vision(checked: bool, global_on: bool) -> Option<bool> {
    (checked != global_on).then_some(checked)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn job(settings: Value) -> Job {
        Job {
            settings_json: Some(settings.to_string()),
            ..Job::default()
        }
    }

    fn settings(value: Value) -> Settings {
        match value {
            Value::Object(map) => map.into_iter().collect(),
            _ => Settings::default(),
        }
    }

    #[test]
    fn only_a_reason_the_engine_knows_counts_as_vision_being_off() {
        assert_eq!(
            VISION_OFF_REASONS,
            ["album", "settings", "no_service", "lanes"]
        );
        assert_eq!(
            vision_off_reason(Some(&json!({ "vision_off_reason": "album" }))),
            Some("album")
        );
        assert_eq!(
            vision_off_reason(Some(&json!({ "vision_off_reason": null }))),
            None
        );
        // Junk is not a reason.
        assert_eq!(
            vision_off_reason(Some(&json!({ "vision_off_reason": "because" }))),
            None
        );
        // An older snapshot has none.
        assert_eq!(vision_off_reason(Some(&json!({}))), None);
        assert_eq!(vision_off_reason(None), None);
    }

    #[test]
    fn an_album_follows_settings_until_it_has_a_choice_of_its_own() {
        assert_eq!(
            album_vision_choice(Some(&job(json!({ "vlm_inherit": 1 })))),
            None
        );
        assert_eq!(
            album_vision_choice(Some(&job(json!({ "vlm_inherit": 1, "use_vlm": false })))),
            Some(false)
        );
        assert_eq!(
            album_vision_choice(Some(&job(json!({ "vlm_inherit": 1, "use_vlm": true })))),
            Some(true)
        );
        // An old album's use_vlm is only a stale copy.
        assert_eq!(
            album_vision_choice(Some(&job(json!({ "use_vlm": false })))),
            None
        );
        let broken = Job {
            settings_json: Some("not json".into()),
            ..Job::default()
        };
        assert_eq!(album_vision_choice(Some(&broken)), None);
        assert_eq!(album_vision_choice(None), None);
    }

    #[test]
    fn the_switch_stores_a_choice_only_when_it_differs_from_settings() {
        assert_eq!(next_album_vision(true, true), None);
        assert_eq!(next_album_vision(false, false), None);
        assert_eq!(next_album_vision(false, true), Some(false));
        assert_eq!(next_album_vision(true, false), Some(true));
    }

    #[test]
    fn the_switch_caption_says_where_the_answer_comes_from() {
        let globals = settings(json!({
            "use_vlm": true,
            "vlm_model": "qwen2.5vl:7b",
            "vlm_services": [{ "enabled": false, "model": "old" }, { "enabled": true, "model": "glm-5.3-flash" }],
        }));
        assert_eq!(
            album_vision_hint(None, Some(&globals)),
            "Follows Settings: on, using glm-5.3-flash."
        );
        let bare = settings(json!({ "use_vlm": true, "vlm_model": "qwen2.5vl:7b" }));
        assert_eq!(
            album_vision_hint(None, Some(&bare)),
            "Follows Settings: on, using qwen2.5vl:7b."
        );
        assert!(
            album_vision_hint(None, Some(&settings(json!({ "use_vlm": false }))))
                .contains("Off in Settings")
        );
        assert!(album_vision_hint(Some(false), Some(&globals)).contains("Off for this album"));
        assert!(
            album_vision_hint(Some(true), Some(&settings(json!({ "use_vlm": false }))))
                .contains("although it is off in Settings")
        );
        assert_eq!(
            album_vision_hint(Some(true), Some(&globals)),
            "On for this album."
        );
    }
}
