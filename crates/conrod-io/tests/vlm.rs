use conrod_io::settings::Settings;
use conrod_io::vlm::{
    anthropic_auth, build_request_with_system, parse_anthropic_response, parse_gemini_response,
    parse_ollama_response, parse_openai_response, prompt_for, schema, vehicle_prompt, SubjectKind,
    VlmHints, AIRCRAFT_PROMPT, BIKE_PROMPT, CAR_PROMPT, CYCLIST_PROMPT, GENERAL_PROMPT,
    HEAVY_VEHICLE_PROMPT, OLLAMA_MULTI_IMAGE_NUM_CTX, OLLAMA_NUM_BATCH, OLLAMA_NUM_CTX,
    PLAYER_PROMPT, SHIP_PROMPT, TRAIN_PROMPT, VEHICLE_USER_PROMPT,
};
use serde_json::{json, Value};

fn fixture() -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/vlm.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn settings_for(provider: &str) -> Settings {
    let mut settings = Settings::default();
    match provider {
        "ollama" => {
            settings.vlm_provider = "ollama".into();
            settings.vlm_model = "qwen2.5vl:7b".into();
            settings.vlm_host = "http://127.0.0.1:11434".into();
        }
        "openai" => {
            settings.vlm_provider = "openai".into();
            settings.vlm_model = "gpt-4o".into();
            settings.vlm_api_key = "sk-test-123".into();
        }
        "anthropic" => {
            settings.vlm_provider = "anthropic".into();
            settings.vlm_model = "claude-sonnet-5".into();
            settings.vlm_api_key = "sk-ant-test".into();
        }
        "anthropic-claude-code" => {
            settings.vlm_provider = "anthropic".into();
            settings.vlm_model = "claude-sonnet-5".into();
            settings.vlm_api_key = "sk-ant-oat01-test".into();
        }
        "gemini" => {
            settings.vlm_provider = "gemini".into();
            settings.vlm_model = "gemini-2.0-flash".into();
            settings.vlm_api_key = "AIzaTest".into();
        }
        "openrouter" => {
            settings.vlm_provider = "openrouter".into();
            settings.vlm_model = "qwen/qwen3-vl-235b-a22b-instruct".into();
            settings.vlm_api_key = "sk-or-test".into();
        }
        "opencode" => {
            settings.vlm_provider = "opencode".into();
            settings.vlm_model = "deepseek-v4.1-flash".into();
            settings.vlm_api_key = "sk-oc-test".into();
        }
        _ => unreachable!(),
    }
    settings
}

fn headers(request: &Value) -> Vec<(String, String)> {
    request["headers"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(key, value)| (key.clone(), value.as_str().unwrap().into()))
        .collect()
}

fn query(request: &Value) -> Vec<(String, String)> {
    request["query"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(key, value)| (key.clone(), value.as_str().unwrap().into()))
        .collect()
}

fn sorted(mut pairs: Vec<(String, String)>) -> Vec<(String, String)> {
    pairs.sort();
    pairs
}

#[test]
fn ollama_request_caps_the_context_and_keeps_the_model_loaded() {
    let request = build_request_with_system(
        &settings_for("ollama"),
        None,
        "describe it",
        &["b64img".to_string()],
        &json!({"type": "object"}),
        600,
    )
    .unwrap();
    assert_eq!(request.json["options"]["num_ctx"], json!(OLLAMA_NUM_CTX));
    assert_eq!(request.json["options"]["num_ctx"], json!(4096));
    assert_eq!(
        request.json["options"]["num_batch"],
        json!(OLLAMA_NUM_BATCH)
    );
    assert_eq!(request.json["options"]["num_batch"], json!(2048));
    assert_eq!(request.json["keep_alive"], json!("2m"));
    assert_eq!(request.json["options"]["num_predict"], json!(600));
    assert!(request.json.get("system").is_none());

    let multi = build_request_with_system(
        &settings_for("ollama"),
        None,
        "describe burst",
        &["img1".to_string(), "img2".to_string()],
        &json!({"type": "object"}),
        400,
    )
    .unwrap();
    assert_eq!(
        multi.json["options"]["num_ctx"],
        json!(OLLAMA_MULTI_IMAGE_NUM_CTX)
    );
    assert_eq!(multi.json["options"]["num_ctx"], json!(8192));
}

#[test]
fn system_prompt_splits_static_instructions_before_the_photo_across_providers() {
    let images = vec!["b64img".to_string()];
    let reply_schema =
        json!({"type": "object", "properties": {"make": {"type": ["string", "null"]}}});
    let sys = "Static vehicle instructions";

    let ollama = build_request_with_system(
        &settings_for("ollama"),
        Some(sys),
        VEHICLE_USER_PROMPT,
        &images,
        &reply_schema,
        600,
    )
    .unwrap();
    assert_eq!(ollama.json["system"], json!(sys));
    assert_eq!(ollama.json["prompt"], json!(VEHICLE_USER_PROMPT));

    let openai = build_request_with_system(
        &settings_for("openai"),
        Some(sys),
        VEHICLE_USER_PROMPT,
        &images,
        &reply_schema,
        600,
    )
    .unwrap();
    assert_eq!(openai.json["messages"][0]["role"], json!("system"));
    assert_eq!(openai.json["messages"][0]["content"], json!(sys));
    assert_eq!(openai.json["messages"][1]["role"], json!("user"));
    assert_eq!(
        openai.json["messages"][1]["content"][0]["text"],
        json!(VEHICLE_USER_PROMPT)
    );
    assert_eq!(
        openai.json["messages"][1]["content"][1]["type"],
        json!("image_url")
    );

    // Non-strict gateways (OpenRouter / OpenCode) append the schema to the
    // cached system prompt instead of the per-photo user turn.
    let openrouter = build_request_with_system(
        &settings_for("openrouter"),
        Some(sys),
        VEHICLE_USER_PROMPT,
        &images,
        &reply_schema,
        600,
    )
    .unwrap();
    assert_eq!(openrouter.json["messages"][0]["role"], json!("system"));
    let sys_content = openrouter.json["messages"][0]["content"].as_str().unwrap();
    assert!(sys_content.starts_with(sys));
    assert!(sys_content.contains("\"make\""));
    assert_eq!(
        openrouter.json["messages"][1]["content"][0]["text"],
        json!(VEHICLE_USER_PROMPT)
    );

    let anthropic = build_request_with_system(
        &settings_for("anthropic"),
        Some(sys),
        VEHICLE_USER_PROMPT,
        &images,
        &reply_schema,
        600,
    )
    .unwrap();
    assert_eq!(anthropic.json["system"], json!(sys));
    assert_eq!(
        anthropic.json["messages"][0]["content"][0]["text"],
        json!(VEHICLE_USER_PROMPT)
    );

    let gemini = build_request_with_system(
        &settings_for("gemini"),
        Some(sys),
        VEHICLE_USER_PROMPT,
        &images,
        &reply_schema,
        600,
    )
    .unwrap();
    assert_eq!(
        gemini.json["systemInstruction"]["parts"][0]["text"],
        json!(sys)
    );
    assert_eq!(
        gemini.json["contents"][0]["parts"][0]["text"],
        json!(VEHICLE_USER_PROMPT)
    );
}

#[test]
fn provider_requests_match_recorded_fixture() {
    let payload = fixture();
    let images = vec!["b64img".to_string()];
    for case in payload["requests"].as_array().unwrap() {
        let provider = case["provider"].as_str().unwrap();
        let settings = settings_for(provider);
        let request = build_request_with_system(
            &settings,
            None,
            "describe it",
            &images,
            &json!({
                "type": "object",
                "properties": {"make": {"type": ["string", "null"]}},
                "required": ["make"],
            }),
            500,
        )
        .unwrap();
        let expected = &case["request"];
        assert_eq!(
            request.url,
            expected["url"].as_str().unwrap(),
            "{provider} URL"
        );
        assert_eq!(
            sorted(request.headers),
            sorted(headers(expected)),
            "{provider} headers"
        );
        assert_eq!(
            sorted(request.query),
            sorted(query(expected)),
            "{provider} query"
        );
        assert_eq!(request.json, expected["json"], "{provider} body");
    }
}

#[test]
fn gemini_key_travels_in_a_header_never_in_the_url() {
    let request = build_request_with_system(
        &settings_for("gemini"),
        None,
        "describe it",
        &["b64img".to_string()],
        &json!({"type": "object"}),
        500,
    )
    .unwrap();
    // A query string is written to every proxy and server log it passes; the
    // key must never be there.
    assert!(
        !request.url.contains("AIzaTest"),
        "the key is in the URL: {}",
        request.url
    );
    assert!(
        request.query.iter().all(|(k, _)| k != "key"),
        "the key is still a query parameter"
    );
    assert!(
        request
            .headers
            .iter()
            .any(|(k, v)| k == "x-goog-api-key" && v == "AIzaTest"),
        "the key must ride in x-goog-api-key: {:?}",
        request.headers
    );
}

#[test]
fn provider_responses_match_recorded_fixture() {
    let payload = fixture();
    for case in payload["responses"].as_array().unwrap() {
        let provider = case["provider"].as_str().unwrap();
        let body = &case["body"];
        let result = match provider {
            "ollama" => parse_ollama_response(body),
            "openai" => parse_openai_response(body),
            "anthropic" => parse_anthropic_response(body),
            "gemini" => parse_gemini_response(body),
            _ => unreachable!(),
        };
        if case["ok"].as_bool().unwrap() {
            assert_eq!(result.unwrap(), case["result"], "{provider} response");
        } else {
            assert!(result.is_err(), "{provider} should reject {body}");
        }
    }
}

#[test]
fn settings_hosts_and_anthropic_auth_match_fixture() {
    let payload = fixture();
    for case in payload["ollama_hosts"].as_array().unwrap() {
        let settings = Settings {
            vlm_host: case["vlm_host"].as_str().unwrap().into(),
            vlm_extra_hosts: case["vlm_extra_hosts"].as_str().unwrap().into(),
            ..Settings::default()
        };
        let expected: Vec<String> = case["expected"]
            .as_array()
            .unwrap()
            .iter()
            .map(|host| host.as_str().unwrap().into())
            .collect();
        assert_eq!(settings.ollama_hosts(), expected);
    }
    for case in payload["anthropic_key_kind"].as_array().unwrap() {
        let settings = Settings {
            vlm_api_key: case["vlm_api_key"].as_str().unwrap().into(),
            anthropic_key_kind: case["anthropic_key_kind"].as_str().unwrap().into(),
            ..Settings::default()
        };
        let expected: Vec<(String, String)> = case["expected_auth"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.as_str().unwrap().into()))
            .collect();
        assert_eq!(anthropic_auth(&settings), expected);
    }
}

#[test]
fn schema_is_stable() {
    let req = schema(true)["required"].as_array().unwrap().clone();
    assert_eq!(req.len(), 12);
    assert!(req.iter().any(|v| v.as_str() == Some("is_competition")));
    assert!(req.iter().any(|v| v.as_str() == Some("plate")));
    assert!(req.iter().any(|v| v.as_str() == Some("action")));
    assert!(req.iter().any(|v| v.as_str() == Some("description")));
    let without = schema(false)["required"].as_array().unwrap().clone();
    assert_eq!(without.len(), 11);
    assert!(!without.iter().any(|v| v.as_str() == Some("plate")));
}

#[test]
fn vehicle_prompt_is_the_v4_file_itself() {
    let mut settings = Settings {
        vlm_pack: "vehicles".into(),
        ..Settings::default()
    };
    let hints = VlmHints::default();
    let baseline = vehicle_prompt(&settings, false, &hints);
    // The built-in prompt is the trainer's file: no v3 tail, no dropped plate.
    assert!(!baseline.contains("Context guides attention only"));
    assert!(!baseline.contains("Reply with one JSON object only."));
    assert!(baseline.contains("- plate: the registration plate"));
    assert!(!baseline.contains("{CANDIDATES}"));
    assert!(
        baseline.len() < 4200,
        "local prompt (v4 car text) should stay concise"
    );
    settings.scan_profile = "motorsport-rally".into();
    assert_eq!(vehicle_prompt(&settings, false, &hints), baseline);
    // Even an album that does not read numbers sends the file whole.
    settings.read_numbers = false;
    assert_eq!(vehicle_prompt(&settings, false, &hints), baseline);
    settings.read_plates = false;
    let bike = vehicle_prompt(&settings, true, &hints);
    assert!(bike.contains("motorcycle and its rider"));
    assert!(bike.contains("- plate: the registration plate"));
}

#[test]
fn every_prompt_named_by_a_published_pack_is_compiled_in() {
    let known: std::collections::HashMap<&str, &str> = [
        ("car.txt", CAR_PROMPT),
        ("bike.txt", BIKE_PROMPT),
        ("heavy_vehicle.txt", HEAVY_VEHICLE_PROMPT),
        ("cyclist.txt", CYCLIST_PROMPT),
        ("train.txt", TRAIN_PROMPT),
        ("ship.txt", SHIP_PROMPT),
        ("aircraft.txt", AIRCRAFT_PROMPT),
        ("player.txt", PLAYER_PROMPT),
        ("general.txt", GENERAL_PROMPT),
    ]
    .into_iter()
    .collect();
    for pack in conrod_core::packs::PACKS
        .iter()
        .filter(|pack| pack.published)
    {
        for name in pack.prompts {
            assert!(
                known.contains_key(name),
                "the {} pack names {name}, which is not compiled in",
                pack.id
            );
        }
    }
    // The vehicles pack keeps today's file per subject, byte for byte.
    let vehicles = conrod_core::packs::pack_for_id("vehicles").unwrap();
    assert_eq!(prompt_for(vehicles, SubjectKind::Road), CAR_PROMPT);
    assert_eq!(prompt_for(vehicles, SubjectKind::Aircraft), AIRCRAFT_PROMPT);
    assert_eq!(prompt_for(vehicles, SubjectKind::Player), PLAYER_PROMPT);
    assert_eq!(prompt_for(vehicles, SubjectKind::Cyclist), CYCLIST_PROMPT);
    assert_eq!(prompt_for(vehicles, SubjectKind::Train), TRAIN_PROMPT);
    assert_eq!(prompt_for(vehicles, SubjectKind::Ship), SHIP_PROMPT);
    assert_eq!(
        prompt_for(vehicles, SubjectKind::HeavyVehicle),
        HEAVY_VEHICLE_PROMPT
    );
    // A motorcycle is still the bike prompt; the stock pair and every
    // unpublished reader use the general prompt.
    let bike = vehicle_prompt(
        &Settings {
            vlm_pack: "vehicles".into(),
            ..Settings::default()
        },
        true,
        &VlmHints::default(),
    );
    assert!(
        bike.contains("motorcycle and its rider"),
        "a motorcycle still uses the bike prompt"
    );
    let stock = conrod_core::packs::pack_for_id("stock").unwrap();
    assert_eq!(prompt_for(stock, SubjectKind::Road), GENERAL_PROMPT);
    let people = conrod_core::packs::pack_for_id("people").unwrap();
    assert_eq!(prompt_for(people, SubjectKind::Road), GENERAL_PROMPT);
}

#[test]
fn racing_hints_drop_the_plate_from_the_schema_but_not_the_prompt() {
    let settings = Settings {
        vlm_input_edge: 1024,
        vlm_pack: "vehicles".into(),
        ..Settings::default()
    };
    let racing = VlmHints {
        racing: true,
        candidates: vec!["#17 Ford Mustang S650".into(), "Toyota GR Supra".into()],
        ..VlmHints::default()
    };
    let prompt = vehicle_prompt(&settings, false, &racing);
    assert!(
        prompt.contains("- plate:"),
        "the v4 file always asks for the plate line"
    );
    assert!(prompt.contains(
        "Known entries at this event (pick only if visually confirmed): \
         #17 Ford Mustang S650; Toyota GR Supra."
    ));
    assert!(!schema(false)["properties"]
        .as_object()
        .unwrap()
        .contains_key("plate"));
}

#[test]
fn thinking_is_off_by_default_and_back_on_when_asked() {
    let images = vec!["b64img".to_string()];
    let schema = json!({"type": "object"});

    let mut ollama = settings_for("ollama");
    let off =
        build_request_with_system(&ollama, None, "describe it", &images, &schema, 500).unwrap();
    assert_eq!(off.json["think"], false, "Ollama thinks unless told not to");
    ollama.vlm_reasoning = true;
    let on =
        build_request_with_system(&ollama, None, "describe it", &images, &schema, 500).unwrap();
    assert_eq!(on.json["think"], true);

    let mut openrouter = settings_for("openrouter");
    let off =
        build_request_with_system(&openrouter, None, "describe it", &images, &schema, 500).unwrap();
    assert_eq!(off.json["reasoning"]["enabled"], false);
    openrouter.vlm_reasoning = true;
    let on =
        build_request_with_system(&openrouter, None, "describe it", &images, &schema, 500).unwrap();
    assert_eq!(on.json["reasoning"]["enabled"], true);

    // Claude thinks before it answers by default on the newest models.
    let mut anthropic = settings_for("anthropic");
    let off =
        build_request_with_system(&anthropic, None, "describe it", &images, &schema, 500).unwrap();
    assert_eq!(off.json["thinking"]["type"], "disabled");
    anthropic.vlm_reasoning = true;
    let on =
        build_request_with_system(&anthropic, None, "describe it", &images, &schema, 500).unwrap();
    assert!(
        on.json.get("thinking").is_none(),
        "on leaves the model's own default in place"
    );

    let mut gemini = settings_for("gemini");
    gemini.vlm_model = "gemini-2.5-flash".into();
    let off =
        build_request_with_system(&gemini, None, "describe it", &images, &schema, 500).unwrap();
    assert_eq!(
        off.json["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        0
    );
    gemini.vlm_reasoning = true;
    let on =
        build_request_with_system(&gemini, None, "describe it", &images, &schema, 500).unwrap();
    assert!(on.json["generationConfig"].get("thinkingConfig").is_none());
}

#[test]
fn the_off_form_is_the_lowest_one_each_model_accepts() {
    let images = vec!["b64img".to_string()];
    let schema = json!({"type": "object"});
    let ask = |provider: &str, model: &str| {
        let mut settings = settings_for(provider);
        settings.vlm_model = model.into();
        build_request_with_system(&settings, None, "describe it", &images, &schema, 500).unwrap()
    };

    // Sonnet 5.5 rejects "disabled"; between_tools is its lowest accepted value.
    assert_eq!(
        ask("anthropic", "claude-sonnet-5-5").json["thinking"]["type"],
        "between_tools"
    );
    // Opus 5.5, Fable and Mythos cannot turn thinking off at all.
    assert!(ask("anthropic", "claude-opus-5-5")
        .json
        .get("thinking")
        .is_none());
    assert!(ask("anthropic", "claude-fable-5-2")
        .json
        .get("thinking")
        .is_none());

    // Gemini 3 and later always think: low is the lowest level, not budget 0.
    let gemini3 = ask("gemini", "gemini-3.8-flash");
    assert_eq!(
        gemini3.json["generationConfig"]["thinkingConfig"]["thinkingLevel"],
        "low"
    );
    assert!(gemini3.json["generationConfig"]["thinkingConfig"]
        .get("thinkingBudget")
        .is_none());
    // 2.5 Pro cannot reach zero and 2.0 has no thinking: send nothing.
    assert!(ask("gemini", "gemini-2.5-pro").json["generationConfig"]
        .get("thinkingConfig")
        .is_none());
    assert!(ask("gemini", "gemini-2.0-flash").json["generationConfig"]
        .get("thinkingConfig")
        .is_none());
}

#[test]
fn providers_without_a_documented_switch_send_nothing() {
    let images = vec!["b64img".to_string()];
    let schema = json!({"type": "object"});
    for provider in ["openai", "opencode"] {
        let request = build_request_with_system(
            &settings_for(provider),
            None,
            "describe it",
            &images,
            &schema,
            500,
        )
        .unwrap();
        assert!(
            request.json.get("think").is_none()
                && request.json.get("reasoning").is_none()
                && request.json.get("thinking").is_none()
                && request.json["generationConfig"]
                    .get("thinkingConfig")
                    .is_none(),
            "{provider} has no verified off switch"
        );
    }
}

#[test]
fn ollama_carries_the_think_flag_on_the_wire() {
    use conrod_io::vlm::{RealClock, VlmClient};
    use std::io::{Read, Write};
    use std::sync::Arc;

    fn capture_once() -> (String, std::thread::JoinHandle<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut seen = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = stream.read(&mut buf).unwrap_or(0);
                seen.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&seen).to_string();
                if let Some(end) = text.find("\r\n\r\n") {
                    let len = text
                        .lines()
                        .find_map(|l| {
                            let l = l.to_ascii_lowercase();
                            l.strip_prefix("content-length:")
                                .map(|v| v.trim().to_string())
                        })
                        .and_then(|v| v.parse::<usize>().ok())
                        .unwrap_or(0);
                    if n == 0 || seen.len() >= end + 4 + len {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            let body = String::from_utf8_lossy(&seen).to_string();
            let body = match body.find("\r\n\r\n") {
                Some(end) => body[end + 4..].to_string(),
                None => body,
            };
            let reply = br#"{"response":"{\"ok\":true}"}"#;
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                reply.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(reply);
            body
        });
        (base, server)
    }

    let (base, server) = capture_once();
    let settings = Settings {
        vlm_provider: "ollama".into(),
        vlm_host: base,
        ..Settings::default()
    };
    let client = VlmClient::new(Arc::new(RealClock::default()));
    client
        .call(
            &settings,
            "describe it",
            &[],
            &json!({"type": "object"}),
            500,
        )
        .expect("the mock answers");
    let body = server.join().unwrap();
    let sent: Value = serde_json::from_str(body.trim()).expect("the wire body is JSON");
    assert_eq!(sent["think"], false, "the off switch must reach the wire");

    let (base, server) = capture_once();
    let settings = Settings {
        vlm_host: base.clone(),
        vlm_services: vec![conrod_core::settings::VlmService {
            id: "loud".into(),
            provider: "ollama".into(),
            model: "qwen2.5vl:7b".into(),
            host: base,
            reasoning: true,
            ..conrod_core::settings::VlmService::default()
        }],
        ..Settings::default()
    };
    client
        .call(
            &settings,
            "describe it",
            &[],
            &json!({"type": "object"}),
            500,
        )
        .expect("the mock answers");
    let body = server.join().unwrap();
    let sent: Value = serde_json::from_str(body.trim()).expect("the wire body is JSON");
    assert_eq!(
        sent["think"], true,
        "the service's own flag beats the global default"
    );
}

#[test]
fn openai_schema_has_all_properties_in_required() {
    let s = schema(true);
    let req = conrod_io::vlm::openai_request_at_with_system(
        conrod_io::vlm::OPENAI_URL,
        true,
        "gpt-4o",
        "sk-test",
        None,
        "describe",
        &[],
        &s,
        500,
    );
    let strict_schema = &req.json["response_format"]["json_schema"]["schema"];
    assert_eq!(strict_schema["additionalProperties"], false);

    let props = strict_schema["properties"].as_object().unwrap();
    let required: Vec<String> = strict_schema["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();

    for key in props.keys() {
        assert!(
            required.contains(key),
            "Property '{key}' missing from required in OpenAI schema"
        );
    }
}
