//! Words for when the vision model is not asked: the identify screen's header,
//! the VISION node and the worker cards, plus the album's own vision switch.
//!
//! Port of `frontend/src/lib/vision.mjs`. The engine sends `model: null` and a
//! `vision_off_reason` instead of a model name.

use serde_json::Value;

use crate::i18n::{t, tx};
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

/// A vision model as a photographer reads it: a friendly name (`Qwen3-VL`), not
/// the file or tag (`qwen3-vl:8b-instruct-q4_K_M`).
pub fn vision_model_words(model: Option<&str>) -> String {
    let Some(raw) = model.map(str::trim).filter(|raw| !raw.is_empty()) else {
        return String::new();
    };
    // `\s+via\s+.+$` — drop a provider suffix.
    let lower = raw.to_lowercase();
    let base = match lower.find(" via ") {
        Some(index) => raw[..index].trim(),
        None => raw,
    };
    let base_lower = base.to_lowercase();
    let qwen3 = base_lower.contains("qwen3-vl")
        || base_lower.contains("qwen3vl")
        || base_lower.contains("qwen3.vl");
    if qwen3 {
        return "Qwen3-VL".to_string();
    }
    if base_lower.contains("qwen2.5vl") {
        return "Qwen2.5-VL".to_string();
    }
    if base_lower.contains("qwen") {
        return "Qwen".to_string();
    }
    // `:[^/]+$` — drop a tag that is not part of a path.
    match base.rfind(':') {
        Some(index) if !base[index + 1..].contains('/') && index > 0 => base[..index].to_string(),
        _ => base.to_string(),
    }
}

fn header_word(reason: &str) -> &'static str {
    match reason {
        "settings" => tx("vision model off in Settings"),
        "no_service" => tx("no vision service set up"),
        "lanes" => tx("this type of shoot does not ask the vision model"),
        _ => tx("vision model off for this album"),
    }
}

/// The header's line while a run goes on without vision.
pub fn vision_header(reason: Option<&str>) -> String {
    t(
        "Reading plates and numbers: {reason}",
        Some(&[("reason", header_word(reason.unwrap_or("album")).to_string())]),
        None,
    )
}

fn node_word(reason: &str) -> &'static str {
    match reason {
        "settings" => tx("off in Settings"),
        "no_service" => tx("no service set up"),
        "lanes" => tx("not used here"),
        _ => tx("off for this album"),
    }
}

/// The VISION node's subtitle when vision is off.
pub fn vision_node_sub(reason: Option<&str>) -> &'static str {
    node_word(reason.unwrap_or("album"))
}

fn why_word(reason: &str) -> &'static str {
    match reason {
        "settings" => tx("Vision is switched off in Settings, so Conrod reads plates and numbers only. Details, colour and team stay blank."),
        "no_service" => tx("No vision service is switched on in Settings, so Conrod reads plates and numbers only. Details, colour and team stay blank."),
        "lanes" => tx("This type of shoot has nothing to ask the vision model."),
        _ => tx("You turned vision off for this album, so Conrod reads plates and numbers only. Details, colour and team stay blank."),
    }
}

/// The one action a vision worker's card offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisionAction {
    pub id: &'static str,
    pub label: &'static str,
}

/// What a vision worker's card says in place of "Make not read" and the prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisionLaneWords {
    pub title: &'static str,
    pub why: &'static str,
    pub action: Option<VisionAction>,
}

/// What a vision worker's card says, with the button, if any.
pub fn vision_lane_words(reason: Option<&str>) -> VisionLaneWords {
    let reason = reason.unwrap_or("album");
    let action = match reason {
        "album" | "settings" => Some(VisionAction {
            id: "album",
            label: tx("Turn vision on for this album"),
        }),
        "no_service" => Some(VisionAction {
            id: "service",
            label: tx("Set up a vision service"),
        }),
        _ => None,
    };
    VisionLaneWords {
        title: tx("Vision off"),
        why: why_word(reason),
        action,
    }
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

/// Whether vision runs for an album: its own choice, else the Settings switch.
pub fn album_vision_on(job: Option<&Job>, globals: Option<&Settings>) -> bool {
    if let Some(own) = album_vision_choice(job) {
        return own;
    }
    globals
        .and_then(|settings| settings.get("use_vlm"))
        .and_then(Value::as_bool)
        .unwrap_or(true)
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
    fn the_header_says_why_vision_is_off_in_the_photographers_words() {
        assert_eq!(
            vision_header(Some("album")),
            "Reading plates and numbers: vision model off for this album"
        );
        assert!(vision_header(Some("settings")).contains("off in Settings"));
        assert!(vision_header(Some("no_service")).contains("no vision service set up"));
        assert!(vision_header(Some("lanes")).contains("does not ask the vision model"));
        for reason in VISION_OFF_REASONS {
            let line = vision_header(Some(reason)).to_lowercase();
            assert!(!line.ends_with(" off"), "{reason} ends with off");
            assert!(!line.contains("null") && !line.contains("undefined"));
        }
    }

    #[test]
    fn the_vision_node_and_the_worker_card_never_call_off_a_model() {
        assert_eq!(vision_node_sub(Some("album")), "off for this album");
        assert_eq!(vision_node_sub(Some("no_service")), "no service set up");
        let album = vision_lane_words(Some("album"));
        assert_eq!(album.title, "Vision off");
        assert!(album.why.contains("turned vision off for this album"));
        assert_eq!(
            album.action,
            Some(VisionAction {
                id: "album",
                label: "Turn vision on for this album"
            })
        );
        // Settings off: the album can still turn it on.
        assert_eq!(
            vision_lane_words(Some("settings")).action,
            Some(VisionAction {
                id: "album",
                label: "Turn vision on for this album"
            })
        );
        assert_eq!(
            vision_lane_words(Some("no_service")).action,
            Some(VisionAction {
                id: "service",
                label: "Set up a vision service"
            })
        );
        // Nothing to switch on: the shoot type does not ask.
        assert_eq!(vision_lane_words(Some("lanes")).action, None);
        for reason in VISION_OFF_REASONS {
            let words = vision_lane_words(Some(reason));
            let text = format!("{} {}", words.title, words.why);
            assert!(!text.contains("Make not read") && !text.contains("No prompt"));
        }
    }

    #[test]
    fn the_friendly_model_name_reads_qwen3_vl_without_a_bogus_location_tag() {
        assert_eq!(
            vision_model_words(Some("qwen3-vl:8b-instruct-q4_K_M")),
            "Qwen3-VL"
        );
        assert_eq!(
            vision_model_words(Some("qwen3-vl:8b-instruct-q4_K_M via ollama")),
            "Qwen3-VL"
        );
        // The older tag keeps its old name.
        assert_eq!(vision_model_words(Some("qwen2.5vl:7b")), "Qwen2.5-VL");
        assert_eq!(vision_model_words(Some("")), "");
        assert_eq!(vision_model_words(None), "");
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

        let inherits = job(json!({ "vlm_inherit": 1 }));
        let global_on = settings(json!({ "use_vlm": true }));
        let global_off = settings(json!({ "use_vlm": false }));
        assert!(album_vision_on(Some(&inherits), Some(&global_on)));
        // Follows Settings off.
        assert!(!album_vision_on(Some(&inherits), Some(&global_off)));
        // On for this album alone.
        let own_on = job(json!({ "vlm_inherit": 1, "use_vlm": true }));
        assert!(album_vision_on(Some(&own_on), Some(&global_off)));
        let own_off = job(json!({ "vlm_inherit": 1, "use_vlm": false }));
        assert!(!album_vision_on(Some(&own_off), Some(&global_on)));
        // A stale copy is ignored.
        assert!(album_vision_on(
            Some(&job(json!({ "use_vlm": false }))),
            Some(&global_on)
        ));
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
