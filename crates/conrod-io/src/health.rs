//! Provider availability, without issuing a paid inference request.
use crate::settings::Settings;
use conrod_core::packs::VisionPack;
use serde_json::{json, Value};
pub fn vision(settings: &Settings, enabled: bool, pack: &VisionPack) -> Value {
    if !enabled {
        return json!({"name": "Vision model", "file": "vlm", "ready": true, "detail": "Disabled in settings"});
    }
    if settings.vlm_provider.eq_ignore_ascii_case("builtin") {
        // The pair the server would load for the resolved pack.
        let (weights_name, mmproj_name) = conrod_core::models::vision_pair(pack);
        let weights = conrod_core::models::find(weights_name).is_some();
        let mmproj = conrod_core::models::find(mmproj_name).is_some();
        let server = conrod_core::models::vision_server().is_some();
        let ready = weights && mmproj && server;
        let detail = if ready {
            "Ready on this PC (built-in)".to_string()
        } else if !weights || !mmproj {
            "Download the built-in vision model in Settings → AI models".to_string()
        } else {
            "Built-in runtime missing; reinstall in Settings → AI models".to_string()
        };
        return json!({
            "name": "This PC (built-in)", "file": "vlm", "ready": ready,
            "detail": detail, "pack": pack.id,
        });
    }
    if settings.vlm_provider != "ollama" {
        return json!({"name": "Vision model", "file": "vlm", "ready": !settings.vlm_api_key.trim().is_empty(), "detail": "API key presence checked; availability is checked during identification"});
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(4)))
        .build()
        .into();
    let result = (|| -> Result<bool, String> {
        let url = format!("{}/api/tags", settings.vlm_host.trim_end_matches('/'));
        // Never probe a host the settings only allow over https: a health
        // check is still a request, and plain http to a remote host would
        // leak the photo and the key.
        crate::vlm::guard_remote(&url, "vlm_host").map_err(|e| e.to_string())?;
        let v: Value = agent
            .get(url)
            .call()
            .map_err(|e| e.to_string())?
            .body_mut()
            .read_json()
            .map_err(|e| e.to_string())?;
        Ok(v["models"].as_array().is_some_and(|models| {
            models.iter().any(|m| {
                m["name"].as_str().is_some_and(|n| {
                    n == settings.vlm_model
                        || n.strip_suffix(":latest") == Some(settings.vlm_model.as_str())
                })
            })
        }))
    })();
    match result {
        Ok(ready) => {
            json!({"name": "Vision model", "file": "vlm", "ready": ready, "detail": if ready { format!("{} available", settings.vlm_model) } else { format!("Install {} in Ollama", settings.vlm_model) }})
        }
        Err(e) => {
            json!({"name": "Vision model", "file": "vlm", "ready": false, "detail": format!("Ollama unavailable: {e}")})
        }
    }
}

/// Display name for a service (a server): "Ollama @ gpu-box:11434"
/// for Ollama (scheme and trailing slash stripped), else the provider name
/// capitalised ("Anthropic"). Match rows by `id`, not by this.
pub fn service_label(provider: &str, host: &str) -> String {
    if provider != "ollama" {
        return crate::vlm::display_name(provider);
    }
    let mut name = provider.to_string();
    if let Some(c) = name.get_mut(0..1) {
        c.make_ascii_uppercase();
    }
    let h = host.trim().trim_end_matches('/');
    let h = h.split_once("://").map_or(h, |(_, rest)| rest);
    format!("{name} @ {h}")
}

/// One status row per enabled VLM service, checked in parallel so N hosts
/// cost one timeout, not N. No services configured: the single legacy row.
/// Every configured service disabled: one row saying so, since the legacy
/// fields may still name a model the user turned off.
/// Row shape: `{"id", "name", "file": "vlm", "ready", "detail"}` where `id`
/// is `VlmService::id`, `name` is `service_label`, and `detail` starts with
/// the server's selected model ("qwen2.5vl:7b: qwen2.5vl:7b available").
/// The legacy row has no `id`.
pub fn services(settings: &Settings, enabled: bool, pack: &VisionPack) -> Vec<Value> {
    let active: Vec<_> = settings
        .vlm_services
        .iter()
        .filter(|s| s.enabled && conrod_core::settings::is_vision_provider(&s.provider))
        .collect();
    if !enabled {
        return vec![vision(settings, enabled, pack)];
    }
    if active.is_empty() {
        if settings.vlm_services.is_empty() {
            return vec![vision(settings, enabled, pack)];
        }
        return vec![json!({
            "name": "Vision model",
            "file": "vlm",
            "ready": false,
            "detail": "No vision service enabled",
        })];
    }
    std::thread::scope(|scope| {
        let checks: Vec<_> = active
            .iter()
            .map(|&service| {
                let handle = scope.spawn(move || {
                    let one = Settings {
                        vlm_provider: service.provider.clone(),
                        vlm_model: service.model.clone(),
                        vlm_host: service.host.clone(),
                        vlm_api_key: service.api_key.clone(),
                        ..settings.clone()
                    };
                    let mut row = vision(&one, true, pack);
                    row["id"] = json!(service.id);
                    row["name"] = json!(service_label(&service.provider, &service.host));
                    // Ollama's detail already names the model; cloud's does not.
                    let detail = row["detail"].as_str().unwrap_or("").to_string();
                    if !detail.contains(&service.model) {
                        row["detail"] = json!(format!("{}: {detail}", service.model));
                    }
                    row
                });
                (service, handle)
            })
            .collect();
        checks
            .into_iter()
            .map(|(service, c)| {
                c.join().unwrap_or_else(|_| {
                    json!({
                        "id": service.id,
                        "name": service_label(&service.provider, &service.host),
                        "file": "vlm",
                        "ready": false,
                        "detail": format!("{}: Health check failed", service.model),
                    })
                })
            })
            .collect()
    })
}

/// Query Ollama's `/api/tags` on `host` and return discovered models with metadata and vision capability flags.
pub fn ollama_models(host: &str) -> Value {
    let host = host.trim();
    let host_str = if host.is_empty() {
        conrod_core::settings::DEFAULT_VLM_HOST
    } else {
        host
    };
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(3)))
        .build()
        .into();
    let url = format!("{}/api/tags", host_str.trim_end_matches('/'));
    // A model list is a GET to whatever host the settings name: refuse a
    // remote plain-http host before the socket is opened, and answer with an
    // empty list rather than anything the refused host might have returned.
    if let Err(e) = crate::vlm::guard_remote(&url, "ollama host") {
        return json!({
            "ok": false,
            "host": host_str,
            "online": false,
            "error": e.to_string(),
            "note": e.to_string(),
            "models": []
        });
    }
    let resp = match agent.get(&url).call() {
        Ok(mut r) => {
            if r.status().as_u16() != 200 {
                return json!({
                    "ok": false,
                    "host": host_str,
                    "online": false,
                    "error": format!("Ollama returned status {}", r.status().as_u16()),
                    "models": []
                });
            }
            match r.body_mut().read_json::<Value>() {
                Ok(v) => v,
                Err(e) => {
                    return json!({
                        "ok": false,
                        "host": host_str,
                        "online": false,
                        "error": format!("Could not parse Ollama response: {e}"),
                        "models": []
                    });
                }
            }
        }
        Err(e) => {
            return json!({
                "ok": false,
                "host": host_str,
                "online": false,
                "error": format!("Could not connect to Ollama: {e}"),
                "models": []
            });
        }
    };

    let models: Vec<Value> = resp["models"]
        .as_array()
        .unwrap_or(&Vec::new())
        .iter()
        .filter_map(|m| {
            let name = m["name"].as_str()?;
            let size = m["size"].as_u64().unwrap_or(0);
            let modified_at = m["modified_at"].as_str().unwrap_or("");
            let param_size = m["details"]["parameter_size"].as_str().unwrap_or("");

            let caps_has_vision = m["capabilities"]
                .as_array()
                .is_some_and(|c| c.iter().any(|cap| cap.as_str() == Some("vision")));
            let families_has_vision = m["details"]["families"].as_array().is_some_and(|fams| {
                fams.iter().any(|f| {
                    let fam = f.as_str().unwrap_or("");
                    fam == "clip" || fam.contains("vl") || fam.contains("vision")
                })
            });
            let name_lower = name.to_lowercase();
            let name_has_vision = name_lower.contains("vl")
                || name_lower.contains("vision")
                || name_lower.contains("minicpm-v")
                || name_lower.contains("llava");

            let vision = caps_has_vision || families_has_vision || name_has_vision;

            Some(json!({
                "name": name,
                "size": size,
                "modified_at": modified_at,
                "parameter_size": param_size,
                "vision": vision,
            }))
        })
        .collect();

    json!({
        "ok": true,
        "host": host_str,
        "online": true,
        "models": models
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_label_is_server_not_model() {
        assert_eq!(
            super::service_label("ollama", "http://192.168.1.100:11434/"),
            "Ollama @ 192.168.1.100:11434"
        );
        assert_eq!(super::service_label("anthropic", ""), "Anthropic");
    }

    #[test]
    fn the_builtin_row_names_the_resolved_pack() {
        let settings = Settings {
            vlm_provider: "builtin".into(),
            ..Settings::default()
        };
        let row = super::vision(
            &settings,
            true,
            conrod_core::packs::pack_for_id("vehicles").unwrap(),
        );
        assert_eq!(row["pack"], "vehicles");
        assert_eq!(row["file"], "vlm");
    }

    #[test]
    fn every_service_disabled_says_so_instead_of_naming_the_legacy_model() {
        let settings = Settings {
            vlm_provider: "ollama".into(),
            vlm_model: "qwen2.5vl:7b".into(),
            vlm_services: vec![conrod_core::settings::VlmService {
                id: "off".into(),
                provider: "ollama".into(),
                model: "qwen2.5vl:7b".into(),
                enabled: false,
                ..conrod_core::settings::VlmService::default()
            }],
            ..Settings::default()
        };
        let rows = super::services(
            &settings,
            true,
            conrod_core::packs::pack_for_id("stock").unwrap(),
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["detail"], "No vision service enabled");
        assert_eq!(rows[0]["ready"], false);
        assert!(!rows[0].to_string().contains("qwen2.5vl"));
    }

    #[test]
    fn ollama_models_refuses_a_remote_plain_http_host_with_an_empty_list() {
        // No socket is opened: the guard answers before the GET is built, so
        // this test cannot hang on a host it must not reach.
        let answer = super::ollama_models("http://evil.example:11434");
        assert_eq!(answer["ok"], false);
        assert_eq!(answer["online"], false);
        assert_eq!(answer["models"], json!([]));
        let note = answer["note"].as_str().unwrap_or("");
        assert!(note.contains("ollama host"), "{note}");
        assert!(note.contains("https"), "{note}");

        let local = super::ollama_models("http://127.0.0.1:1");
        // A refused-connection local host is an error, but never the guard's.
        assert!(!local["error"]
            .as_str()
            .unwrap_or("")
            .contains("only go to a secure or local address"));
    }
}
