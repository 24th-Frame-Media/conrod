//! What the identify steps ask of this computer: whether the two local models
//! fit on the card together, how many workers each gets, and what the album
//! goes without when a step is skipped.
//!
//! Port of `frontend/src/lib/surface.mjs`.

use serde_json::Value;

use crate::i18n::t;
use crate::subjects::SubjectWords;
use crate::types::Settings;

fn counted(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    crate::i18n::fmt_number(value.max(0.0).round())
}

fn setting_bool(settings: Option<&Settings>, key: &str, fallback: bool) -> bool {
    settings
        .and_then(|settings| settings.get(key))
        .map(|value| !value.is_null() && value != &Value::Bool(false))
        .unwrap_or(fallback)
}

fn enabled_services(settings: Option<&Settings>, key: &str) -> Vec<Value> {
    match settings.and_then(|settings| settings.get(key)) {
        Some(Value::Array(items)) => items
            .iter()
            .filter(|item| item.get("enabled").and_then(Value::as_bool) != Some(false))
            .cloned()
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether a stage is enabled for this album from its resolved settings.
pub fn stage_enabled(key: &str, settings: Option<&Settings>) -> bool {
    match key {
        "ocr" => {
            setting_bool(settings, "identify_ocr", true)
                && (setting_bool(settings, "read_plates", false)
                    || setting_bool(settings, "read_numbers", false)
                    || setting_bool(settings, "read_text", false))
        }
        "decision" => {
            let moments_detect = settings
                .and_then(|settings| settings.get("moments_detect"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            setting_bool(settings, "identify_decision", true)
                && moments_detect
                && (setting_bool(settings, "use_decider", false)
                    || settings
                        .and_then(|settings| settings.get("moments_backend"))
                        .and_then(Value::as_str)
                        == Some("decider")
                    || !enabled_services(settings, "moments_services").is_empty())
        }
        "vision" => setting_bool(settings, "use_vlm", false),
        _ => true,
    }
}

/// Plain one-line consequence of skipping a step, shown before confirming.
pub fn skip_consequence(key: &str, subject: &SubjectWords, remaining: f64) -> String {
    let left = counted(remaining);
    match key {
        "ocr" => t(
            "Skipping OCR: the vision model reads the numbers on its own. {count} {subjects} still to read.",
            Some(&[
                ("count", left),
                ("subjects", t(subject.many, None, None)),
            ]),
            None,
        ),
        "decision" => t(
            "Skipping Spotting moments: no shoot-type suggestion and no burst peaks. Ranking stays as it is, and a mixed album keeps its stored type.",
            None,
            None,
        ),
        "vision" => t(
            "Skipping Vision: no make/model reads for {count} {subjects}. OCR and Decision results stay as they are.",
            Some(&[
                ("count", left),
                ("subjects", t(subject.many, None, None)),
            ]),
            None,
        ),
        _ => t("Skipping this step: its work will not run.", None, None),
    }
}

// ---- VRAM fit and local-model concurrency ----

const GIG: f64 = 1073741824.0;

fn gb(bytes: f64) -> Option<String> {
    (bytes > 0.0).then(|| format!("{:.1} GB", bytes / GIG))
}

fn finite(value: Option<&Value>) -> f64 {
    value
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .unwrap_or(0.0)
}

/// `identifyVram` normalised for the page.
#[derive(Debug, Clone, PartialEq)]
pub struct VramView {
    pub present: bool,
    pub card_bytes: f64,
    pub decision_bytes: f64,
    pub vision_bytes: f64,
    pub fits_both: bool,
    pub mode: &'static str,
    /// The card's memory in words, when the engine has measured it.
    pub card: Option<String>,
    pub show_warning: bool,
    pub warning: String,
    pub serial_explanation: String,
}

/// Normalise `identifyVram: { cardBytes, decisionBytes, visionBytes, fitsBoth,
/// mode }`. When `fitsBoth` is false, forces serial mode and surfaces a warning
/// with the measured sizes.
pub fn vram_view(identify_vram: Option<&Value>) -> VramView {
    let v = identify_vram.unwrap_or(&Value::Null);
    let card_bytes = finite(v.get("cardBytes"));
    let decision_bytes = finite(v.get("decisionBytes"));
    let vision_bytes = finite(v.get("visionBytes"));
    let reported = match v.get("fitsBoth").and_then(Value::as_bool) {
        Some(reported) => reported,
        None => {
            if card_bytes > 0.0 {
                decision_bytes + vision_bytes <= card_bytes
            } else {
                true
            }
        }
    };
    let fits_both = reported;
    // Only-one-fits always engages the serial fallback, whatever the preference.
    let mode = if !fits_both {
        "serial"
    } else if v.get("mode").and_then(Value::as_str) == Some("serial") {
        "serial"
    } else {
        "concurrent"
    };
    let show_warning = !fits_both && identify_vram.is_some();
    let warning = if show_warning {
        t(
            "Your graphics card holds one of the two models at a time.",
            None,
            None,
        )
    } else {
        String::new()
    };
    VramView {
        present: identify_vram.is_some(),
        card_bytes,
        decision_bytes,
        vision_bytes,
        fits_both,
        mode,
        card: gb(card_bytes),
        show_warning,
        warning,
        serial_explanation: t(
            "The steps take turns: one finishes every photo before the other's model is loaded.",
            None,
            None,
        ),
    }
}

fn setting_str(settings: Option<&Settings>, key: &str) -> Option<String> {
    settings
        .and_then(|settings| settings.get(key))
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn is_cloud(provider: Option<&str>) -> bool {
    let provider = provider.unwrap_or("").to_lowercase();
    [
        "opencode",
        "openrouter",
        "gemini",
        "anthropic",
        "openai",
        "google",
    ]
    .iter()
    .any(|cloud| provider.starts_with(cloud))
}

fn is_local(provider: Option<&str>) -> bool {
    let provider = provider.unwrap_or("").to_lowercase();
    ["ollama", "in_process", "local", "builtin"]
        .iter()
        .any(|local| provider.starts_with(local))
}

fn is_loopback(host: Option<&str>) -> bool {
    let host = host.unwrap_or("").trim();
    if host.is_empty() {
        return true;
    }
    let bare = host
        .strip_prefix("http://")
        .or_else(|| host.strip_prefix("https://"))
        .unwrap_or(host);
    let name_end = bare
        .find(|ch: char| ch == '/' || ch == ':')
        .unwrap_or(bare.len());
    let name = &bare[..name_end];
    name == "localhost" || name == "::1" || name == "[::1]" || name.starts_with("127.")
}

/// Whether the decision and vision models both run locally.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModelsLocal {
    pub decision_local: bool,
    pub vision_local: bool,
    pub both_local: bool,
}

/// Whether the decision and vision models both run locally. Only an explicit
/// local signal counts, so the preference stays hidden unless both are local.
pub fn models_local(settings: Option<&Settings>, identify_vram: Option<&Value>) -> ModelsLocal {
    let moment_services = enabled_services(settings, "moments_services");
    let vision_services = enabled_services(settings, "vlm_services");
    let has_vlm_services = match settings.and_then(|settings| settings.get("vlm_services")) {
        Some(Value::Array(items)) => !items.is_empty(),
        _ => false,
    };

    // 'auto' is the Rust default transport and MUST NOT mark decision as cloud
    // when use_decider is true or a local moment service is enabled.
    let transport = setting_str(settings, "moments_transport");
    let decision_cloud_only = matches!(transport.as_deref(), Some("openrouter") | Some("opencode"))
        || (!moment_services.is_empty()
            && moment_services
                .iter()
                .all(|moment| is_cloud(moment.get("provider").and_then(Value::as_str)))
            && !setting_bool(settings, "use_decider", false));
    let decision_local_signal = setting_bool(settings, "use_decider", false)
        || transport.as_deref() == Some("in_process")
        || moment_services
            .iter()
            .any(|moment| is_local(moment.get("provider").and_then(Value::as_str)));
    let mut decision_local =
        stage_enabled("decision", settings) && !decision_cloud_only && decision_local_signal;

    let (mut vision_local, vision_cloud_only, vision_configured) = if has_vlm_services {
        (
            stage_enabled("vision", settings)
                && vision_services.iter().any(|service| {
                    is_local(service.get("provider").and_then(Value::as_str))
                        && is_loopback(service.get("host").and_then(Value::as_str))
                }),
            !vision_services.is_empty()
                && vision_services.iter().all(|service| {
                    is_cloud(service.get("provider").and_then(Value::as_str))
                        || (is_local(service.get("provider").and_then(Value::as_str))
                            && !is_loopback(service.get("host").and_then(Value::as_str)))
                }),
            !vision_services.is_empty(),
        )
    } else {
        let provider = setting_str(settings, "vlm_provider");
        (
            stage_enabled("vision", settings)
                && is_local(provider.as_deref())
                && is_loopback(setting_str(settings, "vlm_host").as_deref()),
            is_cloud(provider.as_deref())
                || (is_local(provider.as_deref())
                    && !is_loopback(setting_str(settings, "vlm_host").as_deref())),
            provider
                .as_deref()
                .map(|provider| !provider.is_empty())
                .unwrap_or(false),
        )
    };

    if let Some(vram) = identify_vram {
        if finite(vram.get("decisionBytes")) > 0.0 && finite(vram.get("visionBytes")) > 0.0 {
            if stage_enabled("decision", settings)
                && !decision_cloud_only
                && (decision_local_signal || transport.is_none())
            {
                decision_local = true;
            }
            if stage_enabled("vision", settings) && !vision_cloud_only && vision_configured {
                vision_local = true;
            }
        }
    }

    ModelsLocal {
        decision_local,
        vision_local,
        both_local: decision_local && vision_local,
    }
}

/// Worker seats per model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConcurrencySeats {
    pub vision: i64,
    pub decision: i64,
    pub vision_key: &'static str,
    pub decision_key: &'static str,
}

/// The concurrency preference, shown only when both models run locally.
#[derive(Debug, Clone, PartialEq)]
pub struct ConcurrencyView {
    pub vram: VramView,
    pub decision_local: bool,
    pub vision_local: bool,
    pub both_local: bool,
    pub seats: ConcurrencySeats,
    pub visible: bool,
    pub mode: &'static str,
    /// Why the two steps take turns, empty when they need not.
    pub explanation: String,
    /// What the graphics card has for them, empty while the engine has not
    /// measured it.
    pub room: String,
}

fn seat_count(settings: Option<&Settings>, key: &str, fallback: i64) -> i64 {
    let raw = finite(settings.and_then(|settings| settings.get(key)));
    if raw == 0.0 {
        fallback
    } else {
        (raw.round() as i64).max(1)
    }
}

pub fn concurrency_view(
    identify_vram: Option<&Value>,
    settings: Option<&Settings>,
) -> ConcurrencyView {
    let vram = vram_view(identify_vram);
    let local = models_local(settings, identify_vram);
    let seats = ConcurrencySeats {
        vision: seat_count(settings, "identify_vision_workers", 2),
        decision: seat_count(settings, "identify_decision_workers", 1),
        vision_key: "identify_vision_workers",
        decision_key: "identify_decision_workers",
    };
    let mode = if vram.fits_both { vram.mode } else { "serial" };
    let explanation = if mode == "serial" {
        vram.serial_explanation.clone()
    } else {
        String::new()
    };
    let room = match &vram.card {
        Some(card) => t(
            if vram.fits_both {
                "Both models fit at once: your graphics card has {card} of memory."
            } else {
                "Your graphics card has {card} of memory."
            },
            Some(&[("card", card.clone())]),
            None,
        ),
        None => String::new(),
    };
    ConcurrencyView {
        visible: local.both_local,
        vram,
        decision_local: local.decision_local,
        vision_local: local.vision_local,
        both_local: local.both_local,
        seats,
        mode,
        explanation,
        room,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subjects;
    use conrod_core::profile::{Lanes, ShootPreset};
    use serde_json::json;

    fn settings(value: Value) -> Settings {
        match value {
            Value::Object(map) => map.into_iter().collect(),
            _ => Settings::default(),
        }
    }

    fn resolved_settings(over: Value) -> Settings {
        let mut base = json!({
            "identify_ocr": true,
            "read_plates": true,
            "read_numbers": true,
            "read_text": true,
            "use_decider": true,
            "moments_backend": "decider",
            "use_vlm": true,
            "scan_profile": "motorsport",
            "identify_vision_workers": 2,
            "identify_decision_workers": 1,
        });
        if let (Some(base), Value::Object(over)) = (base.as_object_mut(), over) {
            for (key, value) in over {
                base.insert(key, value);
            }
        }
        settings(base)
    }

    fn both_local_settings() -> Settings {
        resolved_settings(json!({
            "moments_transport": "in_process",
            "moments_services": [{ "id": "moments-local", "provider": "in_process", "enabled": true }],
            "vlm_services": [{ "id": "vlm-local", "provider": "ollama", "enabled": true }],
            "use_decider": true,
            "use_vlm": true,
        }))
    }

    fn vram_fits() -> Value {
        json!({
            "cardBytes": 12.0 * 1073741824.0,
            "decisionBytes": 4.8 * 1073741824.0,
            "visionBytes": 6.0 * 1073741824.0,
            "fitsBoth": true,
            "visionFits": true,
            "decisionFits": true,
            "mode": "concurrent",
        })
    }

    fn motorsport_subject() -> &'static SubjectWords {
        subjects::subject_words(Some(&Lanes::defaults(ShootPreset::Motorsport)))
    }

    #[test]
    fn skip_consequences_are_plain_and_derived_one_line_each() {
        let subject = motorsport_subject();
        assert!(skip_consequence("ocr", subject, 12.0).contains("Skipping OCR"));
        assert!(skip_consequence("decision", subject, 12.0)
            .to_lowercase()
            .contains("no burst peaks"));
        assert!(skip_consequence("vision", subject, 12.0).contains("12 vehicles"));
        assert!(skip_consequence("vision", subject, 0.0).contains("0 vehicles"));
    }

    #[test]
    fn a_card_that_holds_both_has_nothing_to_warn_about_and_its_memory_is_said_either_way() {
        let settings = both_local_settings();
        let both = concurrency_view(Some(&vram_fits()), Some(&settings));
        assert_eq!(
            (both.vram.warning.as_str(), both.explanation.as_str()),
            ("", "")
        );
        assert_eq!(
            both.room,
            "Both models fit at once: your graphics card has 12.0 GB of memory."
        );
        let mut small = vram_fits();
        small["cardBytes"] = json!(8.0 * 1073741824.0);
        small["fitsBoth"] = json!(false);
        let one = concurrency_view(Some(&small), Some(&settings));
        assert!(one.vram.warning.contains("one of the two models at a time"));
        assert!(one.explanation.contains("take turns"));
        assert_eq!(one.room, "Your graphics card has 8.0 GB of memory.");
        assert_eq!(
            concurrency_view(None, Some(&settings)).room,
            "",
            "nothing measured yet"
        );
    }

    #[test]
    fn no_warning_when_both_fit_and_a_fit_reported_by_bytes_alone_is_honoured() {
        let fits = vram_view(Some(&vram_fits()));
        assert!(fits.fits_both);
        assert!(!fits.show_warning);
        assert_eq!(fits.warning, "");
        let bytes = json!({
            "cardBytes": 20.0 * 1073741824.0,
            "decisionBytes": 4.0 * 1073741824.0,
            "visionBytes": 5.0 * 1073741824.0,
        });
        assert!(vram_view(Some(&bytes)).fits_both);
        // No contract yet = no false alarm.
        assert!(vram_view(None).fits_both);
    }

    #[test]
    fn workers_are_asked_for_only_when_both_decision_and_vision_run_locally() {
        let local_settings = both_local_settings();
        let local = concurrency_view(Some(&vram_fits()), Some(&local_settings));
        assert!(models_local(Some(&local_settings), None).both_local);
        assert!(local.visible);
        assert_eq!(local.seats.vision, 2);
        assert_eq!(local.seats.decision, 1);
        assert_eq!(local.seats.vision_key, "identify_vision_workers");
        assert_eq!(local.seats.decision_key, "identify_decision_workers");
        // A cloud decision service: the preference must not appear.
        let cloud_settings = resolved_settings(json!({ "moments_transport": "opencode" }));
        let cloud = concurrency_view(Some(&vram_fits()), Some(&cloud_settings));
        assert!(!models_local(Some(&cloud_settings), None).decision_local);
        assert!(!cloud.visible);
    }

    #[test]
    fn models_local_and_concurrency_honour_rust_defaults_and_reject_lan_hosts() {
        let rust_defaults = resolved_settings(json!({
            "use_decider": true,
            "moments_transport": "auto",
            "use_vlm": true,
            "vlm_provider": "ollama",
            "vlm_host": "http://127.0.0.1:11434",
        }));
        assert_eq!(
            models_local(Some(&rust_defaults), None),
            ModelsLocal {
                decision_local: true,
                vision_local: true,
                both_local: true
            }
        );
        assert!(concurrency_view(Some(&vram_fits()), Some(&rust_defaults)).visible);

        let lan_ollama = resolved_settings(json!({
            "use_decider": true,
            "moments_transport": "auto",
            "use_vlm": true,
            "vlm_provider": "ollama",
            "vlm_host": "http://192.168.1.50:11434",
        }));
        // LAN Ollama does not share local VRAM.
        assert!(!models_local(Some(&lan_ollama), None).vision_local);
        assert!(!models_local(Some(&lan_ollama), None).both_local);
        assert!(!concurrency_view(Some(&vram_fits()), Some(&lan_ollama)).visible);

        let lan_service = resolved_settings(json!({
            "use_decider": true,
            "moments_transport": "auto",
            "use_vlm": true,
            "vlm_provider": "ollama",
            "vlm_host": "http://127.0.0.1:11434",
            "vlm_services": [{ "id": "lan", "provider": "ollama", "host": "http://192.168.1.50:11434", "enabled": true }],
        }));
        assert!(!models_local(Some(&lan_service), None).vision_local);
        assert!(!concurrency_view(Some(&vram_fits()), Some(&lan_service)).visible);
    }

    #[test]
    fn serial_mode_is_explained_plainly_even_when_both_models_fit_but_serial_is_chosen() {
        let mut fits = vram_fits();
        fits["mode"] = json!("serial");
        let view = concurrency_view(Some(&fits), Some(&both_local_settings()));
        assert_eq!(view.mode, "serial");
        assert!(view.explanation.contains("take turns"));
    }
}
