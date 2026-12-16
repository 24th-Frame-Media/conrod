//! Pure model for the AI services and Photo helpers card.
//!
//! Port of `frontend/src/lib/aiCard.mjs`. No engine calls: the caller passes
//! the settings draft and the model lists it enumerated, and every answer is
//! deterministic. Setting names are the engine's wire format.
//!
//! Snapshot prices are dollars per million input/output tokens; one photo is
//! estimated at ~900 tokens in + ~250 out. An unknown live model's price is
//! reported as "varies" rather than invented.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::i18n::{t, tn, tx};
use crate::types::Settings;

fn arr_services(settings: &Settings, key: &str) -> Vec<Value> {
    match settings.get(key) {
        Some(Value::Array(items)) => items.clone(),
        _ => Vec::new(),
    }
}

/// One of the seven photo helpers, in reading order.
pub struct Helper {
    pub id: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
    pub keys: &'static [&'static str],
    /// `Some("vision")` / `Some("decision")` marks the two served by AI services.
    pub capability: Option<&'static str>,
}

pub static HELPERS: [Helper; 7] = [
    Helper {
        id: "cars-people",
        title: "Finds cars & people",
        desc: "Spots the cars, bikes, trucks and people to check in each photo.",
        keys: &["include_cars", "include_bikes", "include_trucks"],
        capability: None,
    },
    Helper {
        id: "sharpness",
        title: "Checks sharpness",
        desc: "Flags soft photos and helps choose the sharpest frame in a burst.",
        keys: &["use_quality_score"],
        capability: None,
    },
    Helper {
        id: "faces",
        title: "Finds faces",
        desc: "Checks faces and closed eyes, so a blink can lower a portrait's rating.",
        keys: &["include_people"],
        capability: None,
    },
    Helper {
        id: "plates",
        title: "Reads plates",
        desc: "Finds number plates and reads their letters and numbers.",
        keys: &["read_plates"],
        capability: None,
    },
    Helper {
        id: "race-numbers",
        title: "Reads race numbers",
        desc: "Reads competition numbers, and can also read signs and sponsor boards.",
        keys: &["read_numbers", "read_text"],
        capability: None,
    },
    Helper {
        id: "reads-cars",
        title: "Reads subjects",
        desc: "Tells you what the subject is: its make or name, colour and team, and confirms its number.",
        keys: &[],
        capability: Some("vision"),
    },
    Helper {
        id: "moments",
        title: "Spots moments",
        desc: "Finds things like tyre smoke, a kiss or the peak of a jump, to help choose between sharp frames.",
        keys: &[],
        capability: Some("decision"),
    },
];

/// One switch a simple helper owns.
pub struct SimpleControl {
    pub key: &'static str,
    pub label: &'static str,
}

static CARS_PEOPLE: [SimpleControl; 3] = [
    SimpleControl {
        key: "include_cars",
        label: "Cars",
    },
    SimpleControl {
        key: "include_bikes",
        label: "Bikes",
    },
    SimpleControl {
        key: "include_trucks",
        label: "Trucks",
    },
];
static SHARPNESS: [SimpleControl; 1] = [SimpleControl {
    key: "use_quality_score",
    label: "Use an extra quality check to break ties",
}];
static FACES: [SimpleControl; 1] = [SimpleControl {
    key: "include_people",
    label: "Check faces and closed eyes",
}];
static PLATES: [SimpleControl; 1] = [SimpleControl {
    key: "read_plates",
    label: "Read number plates",
}];
static RACE_NUMBERS: [SimpleControl; 2] = [
    SimpleControl {
        key: "read_numbers",
        label: "Read race numbers",
    },
    SimpleControl {
        key: "read_text",
        label: "Also read signs and sponsor boards",
    },
];
static READS_CARS: [SimpleControl; 1] = [SimpleControl {
    key: "use_vlm",
    label: "Read subjects",
}];
static MOMENTS: [SimpleControl; 1] = [SimpleControl {
    key: "identify_decision",
    label: "Judge moments",
}];

/// The real settings keys each Photo helper switch reads and writes.
pub fn simple_controls(helper_id: &str) -> &'static [SimpleControl] {
    match helper_id {
        "cars-people" => &CARS_PEOPLE,
        "sharpness" => &SHARPNESS,
        "faces" => &FACES,
        "plates" => &PLATES,
        "race-numbers" => &RACE_NUMBERS,
        "reads-cars" => &READS_CARS,
        "moments" => &MOMENTS,
        _ => &[],
    }
}

pub const IN_TOK: f64 = 900.0;
pub const OUT_TOK: f64 = 250.0;

/// One model a service offers.
pub struct ModelDef {
    pub id: &'static str,
    pub name: Option<&'static str>,
    /// `vision`, `decisions` or `both`.
    pub role: &'static str,
    pub local: bool,
    pub img: bool,
    /// Dollars per million input tokens; -1 varies, 0 free tier.
    pub p_m: f64,
    pub c_m: f64,
    pub on: bool,
    pub group: Option<&'static str>,
}

const fn model(id: &'static str, role: &'static str, p_m: f64, c_m: f64, on: bool) -> ModelDef {
    ModelDef {
        id,
        name: None,
        role,
        local: false,
        img: true,
        p_m,
        c_m,
        on,
        group: None,
    }
}

const fn local_model(id: &'static str, on: bool) -> ModelDef {
    ModelDef {
        id,
        name: None,
        role: "vision",
        local: true,
        img: true,
        p_m: 0.0,
        c_m: 0.0,
        on,
        group: None,
    }
}

static OPENCODE_MODELS: [ModelDef; 5] = [
    model("glm-5.3-flash", "vision", 0.15, 0.5, true),
    model("jev-1.13", "decisions", 0.042, 0.0, true),
    model("jev-1.13-free", "decisions", 0.0, 0.0, false),
    model("gemini-decision-1", "decisions", 0.1, 0.0, true),
    model("gpt-6-luna-decision", "decisions", 0.1, 0.0, false),
];

static OPENROUTER_MODELS: [ModelDef; 6] = [
    model("qwen/qwen2.5-vl-72b-instruct", "vision", 0.8, 1.0, true),
    model("qwen/qwen3-vl-30b-a3b-instruct", "vision", 0.15, 0.6, false),
    model("tencent/hy4", "vision", 0.417, 1.2505, false),
    model("typesafe/jev-router", "decisions", -1.0, -1.0, true),
    model("openrouter/auto", "decisions", -1.0, -1.0, false),
    model("openrouter/free", "decisions", 0.0, 0.0, false),
];

static OLLAMA_MODELS: [ModelDef; 3] = [
    local_model("qwen3-vl:8b", true),
    local_model("qwen3-vl:4b", true),
    local_model("llava:7b", false),
];

static GEMINI_MODELS: [ModelDef; 2] = [
    model("gemini-4-hydrogen", "both", 1.5, 7.5, true),
    model("gemini-3.8-flash", "both", 0.825, 4.125, false),
];

static ANTHROPIC_MODELS: [ModelDef; 2] = [
    model("claude-haiku-5.5", "both", 0.1, 0.5, true),
    model("claude-sonnet-5.5", "both", 2.0, 10.0, false),
];

static OPENAI_MODELS: [ModelDef; 2] = [
    model("gpt-6-luna", "both", 0.1, 0.5, true),
    model("gpt-6.1-terra", "both", 1.0, 5.0, false),
];

/// One addable service. `kind` is `key` (API key) or `host` (a per-host Ollama
/// server). `decisions` offers a Decisions dropdown; `thinking` a Thinking toggle.
pub struct ServiceDef {
    pub id: &'static str,
    pub name: &'static str,
    pub tag: &'static str,
    pub dot: &'static str,
    pub kind: &'static str,
    pub decisions: bool,
    pub thinking: bool,
    pub key_placeholder: &'static str,
    pub note: &'static str,
    pub models: &'static [ModelDef],
}

pub static OPENCODE: ServiceDef = ServiceDef {
    id: "opencode",
    name: "OpenCode",
    tag: "Pay per photo",
    dot: "amber",
    kind: "key",
    decisions: true,
    thinking: true,
    key_placeholder: "Paste your OpenCode key",
    note: "Buy credits in the OpenCode Console. Conrod never logs your key.",
    models: &OPENCODE_MODELS,
};

pub static OPENROUTER: ServiceDef = ServiceDef {
    id: "openrouter",
    name: "OpenRouter",
    tag: "Pay per photo",
    dot: "amber",
    kind: "key",
    decisions: true,
    thinking: true,
    key_placeholder: "Paste your OpenRouter key",
    note: "One key, many model makers. The decision routers can see photos too.",
    models: &OPENROUTER_MODELS,
};

pub static OLLAMA: ServiceDef = ServiceDef {
    id: "ollama",
    name: "Local Ollama",
    tag: "Your network",
    dot: "amber",
    kind: "host",
    decisions: false,
    thinking: true,
    key_placeholder: "",
    note: "A host on your network. Its vision models join photo reading and moments.",
    models: &OLLAMA_MODELS,
};

pub static GEMINI: ServiceDef = ServiceDef {
    id: "gemini",
    name: "Gemini",
    tag: "Pay per photo",
    dot: "amber",
    kind: "key",
    decisions: true,
    thinking: true,
    key_placeholder: "Paste your Google AI key",
    note: "Google's models, billed to your Google AI key. They read photos and decide.",
    models: &GEMINI_MODELS,
};

pub static ANTHROPIC: ServiceDef = ServiceDef {
    id: "anthropic",
    name: "Anthropic",
    tag: "Pay per photo",
    dot: "amber",
    kind: "key",
    decisions: true,
    thinking: true,
    key_placeholder: "Paste your Anthropic key",
    note: "Claude models, billed to your Anthropic key. They read photos and decide.",
    models: &ANTHROPIC_MODELS,
};

pub static OPENAI: ServiceDef = ServiceDef {
    id: "openai",
    name: "OpenAI",
    tag: "Pay per photo",
    dot: "amber",
    kind: "key",
    decisions: true,
    thinking: true,
    key_placeholder: "Paste your OpenAI key",
    note: "GPT models, billed to your OpenAI key. They read photos and decide.",
    models: &OPENAI_MODELS,
};

pub static SERVICE_TYPES: [&ServiceDef; 6] = [
    &OPENCODE,
    &OPENROUTER,
    &OLLAMA,
    &GEMINI,
    &ANTHROPIC,
    &OPENAI,
];

/// The addable services, in the order the picker lists them.
pub const ADD_ORDER: [&str; 6] = [
    "opencode",
    "openrouter",
    "ollama",
    "gemini",
    "anthropic",
    "openai",
];

/// The one-line description next to each Add row.
pub fn add_desc(service_id: &str) -> &'static str {
    match service_id {
        "opencode" => "Credits key · many makers",
        "openrouter" => "One key · many makers",
        "ollama" => "One card per host · vision only",
        "gemini" => "Google AI key",
        "anthropic" => "Anthropic key",
        "openai" => "OpenAI key",
        _ => "",
    }
}

pub const THINK_HINT: &str =
    "Models reason step by step before answering. Off keeps reads fast and cheap.";

/// One row of the always-present built-in card.
pub struct BuiltinModel {
    pub id: &'static str,
    pub name: &'static str,
    pub role: &'static str,
    pub group: &'static str,
    pub on: bool,
    /// The size comes from the engine row or `LOCAL_MODEL_FACTS`, never a
    /// hand-typed string.
    pub dl: Option<f64>,
    pub assets: Option<&'static [&'static str]>,
}

/// The always-present built-in card: Conrod's own bundled models on this PC.
pub struct BuiltinCard {
    pub name: &'static str,
    pub tag: &'static str,
    pub note: &'static str,
    pub models: [BuiltinModel; 2],
}

pub static BUILTIN: BuiltinCard = BuiltinCard {
    name: "On this PC",
    tag: "Own PC",
    note: "Runs on this PC. Nothing is uploaded.",
    models: [
        BuiltinModel {
            id: "conrod-spotter-2b",
            name: "Conrod Spotter",
            role: "vision",
            group: "Reads photos",
            on: true,
            dl: None,
            assets: None,
        },
        BuiltinModel {
            id: "conrod-decider-local",
            name: "Conrod Decider",
            role: "decisions",
            group: "Makes decisions",
            on: false,
            dl: None,
            assets: None,
        },
    ],
};

/// What each local model costs, one size per model.
pub fn local_model_facts(id: &str) -> Option<(f64, f64)> {
    let gib = 2f64.powi(30);
    match id {
        "conrod-spotter-2b" => Some((2_653_821_304.0, 3.5 * gib)),
        "conrod-decider-local" => Some((2_984_435_328.0, 4.25 * gib)),
        _ => None,
    }
}

/// The engine row id each built-in card row reads.
pub fn builtin_row_id(id: &str) -> &'static str {
    match id {
        "conrod-spotter-2b" => "builtin-vision",
        _ => "decider",
    }
}

/// One global "How work is shared" option.
pub struct SharingOption {
    pub id: &'static str,
    pub name: &'static str,
}

pub static SHARING: [SharingOption; 3] = [
    SharingOption {
        id: "round_robin",
        name: "Round robin",
    },
    SharingOption {
        id: "least_busy",
        name: "Least busy",
    },
    SharingOption {
        id: "random",
        name: "Random",
    },
];

pub const SHARING_HINT: &str =
    "Across every enabled service and picked model. Switched-off cards sit out.";

fn sharing_id(value: Option<&str>) -> &'static str {
    let value = value.unwrap_or("round_robin");
    SHARING
        .iter()
        .find(|option| option.id == value)
        .map(|option| option.id)
        .unwrap_or("round_robin")
}

pub fn sharing_value(settings: &Settings) -> &'static str {
    sharing_id(settings.get("vlm_strategy").and_then(Value::as_str))
}

/// The settings patch for choosing a work-sharing mode. Both keys move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SharingPatch {
    pub vlm_strategy: &'static str,
    pub moments_strategy: &'static str,
}

pub fn set_sharing(value: Option<&str>) -> SharingPatch {
    let value = sharing_id(value);
    SharingPatch {
        vlm_strategy: value,
        moments_strategy: value,
    }
}

fn price_of(id: &str) -> Option<(f64, f64)> {
    SERVICE_TYPES.iter().find_map(|def| {
        def.models
            .iter()
            .find(|model| model.id == id)
            .map(|model| (model.p_m, model.c_m))
    })
}

pub fn fmt_usd(v: f64, deep: bool) -> String {
    if deep {
        if v < 0.0001 {
            format!("{v:.5}")
        } else {
            format!("{v:.4}")
        }
    } else if v < 0.01 {
        format!("{v:.4}")
    } else {
        format!("{v:.2}")
    }
}

/// One picked model's cost.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhotoCost {
    pub usd: Option<f64>,
    pub varies: bool,
    pub free: bool,
}

/// One picked model's cost object.
pub fn photo_cost(id: &str) -> PhotoCost {
    let Some((p_m, c_m)) = price_of(id) else {
        // Honest: unknown price.
        return PhotoCost {
            usd: None,
            varies: true,
            free: false,
        };
    };
    if p_m == 0.0 && c_m == 0.0 {
        return PhotoCost {
            usd: None,
            varies: false,
            free: true,
        };
    }
    if p_m < 0.0 || c_m < 0.0 {
        return PhotoCost {
            usd: None,
            varies: true,
            free: false,
        };
    }
    PhotoCost {
        usd: Some((IN_TOK * p_m + OUT_TOK * c_m) / 1e6),
        varies: false,
        free: false,
    }
}

/// A cleared "None" (or an empty free-text row) is not a picked model.
pub fn is_picked(selection: Option<&str>) -> bool {
    match selection {
        Some(selection) => !selection.trim().is_empty() && selection != "none",
        None => false,
    }
}

/// One entry of the cost line's list.
#[derive(Debug, Clone)]
pub struct PickedModel<'a> {
    pub id: &'a str,
    pub local: bool,
}

impl<'a> PickedModel<'a> {
    pub fn new(id: &'a str, local: bool) -> PickedModel<'a> {
        PickedModel { id, local }
    }
}

/// Card cost line: per photo AND per 1,000, always "est." unless free.
pub fn cost_line(picked: &[PickedModel<'_>]) -> String {
    let chosen: Vec<&PickedModel<'_>> = picked.iter().filter(|p| is_picked(Some(p.id))).collect();
    if chosen.is_empty() {
        return t("Nothing picked yet, so no cost.", None, None);
    }
    if chosen.iter().all(|p| p.local) {
        return t("Free. Runs on your own computer.", None, None);
    }
    let costs: Vec<PhotoCost> = chosen
        .iter()
        .filter(|p| !p.local)
        .map(|p| photo_cost(p.id))
        .collect();
    if costs.iter().any(|c| c.varies) {
        return t(
            "Price varies: the service picks the model for each photo.",
            None,
            None,
        );
    }
    let usd: f64 = costs.iter().filter_map(|c| c.usd).sum();
    if usd == 0.0 {
        return t("Free tier: $0 per photo.", None, None);
    }
    t(
        "est. ${each} per photo · ${thousand} per 1,000 photos",
        Some(&[
            ("each", fmt_usd(usd, true)),
            ("thousand", fmt_usd(usd * 1000.0, false)),
        ]),
        None,
    )
}

/// A service card the page keeps while editing.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub key: String,
    pub service_type: String,
    pub enabled: bool,
    pub thinking: bool,
    pub reasoning: bool,
    pub vision_sel: String,
    pub decision_sel: String,
    pub api_key: String,
    pub url: String,
    pub host: String,
    pub tested: bool,
    pub live_models: Vec<LiveModel>,
}

impl Default for Card {
    fn default() -> Self {
        Card {
            key: String::new(),
            service_type: String::new(),
            enabled: true,
            thinking: false,
            reasoning: false,
            vision_sel: "none".into(),
            decision_sel: "none".into(),
            api_key: String::new(),
            url: String::new(),
            host: String::new(),
            tested: false,
            live_models: Vec::new(),
        }
    }
}

/// One model the engine enumerated.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiveModel {
    pub id: Option<String>,
    pub name: Option<String>,
    pub model: Option<String>,
    pub image: Option<bool>,
    pub unverified: Option<bool>,
    pub vision: Option<bool>,
}

impl LiveModel {
    pub fn new(id: &str) -> LiveModel {
        LiveModel {
            id: Some(id.to_string()),
            name: Some(id.to_string()),
            ..LiveModel::default()
        }
    }
}

/// `makeCard` options.
#[derive(Debug, Clone, Default)]
pub struct CardOptions<'a> {
    pub host_index: Option<i64>,
    pub url: Option<&'a str>,
    /// The id a new Ollama card is stored under; the caller owns uniqueness.
    pub id: Option<&'a str>,
}

fn service_def(service_id: &str) -> Option<&'static ServiceDef> {
    SERVICE_TYPES
        .iter()
        .copied()
        .find(|def| def.id == service_id)
}

fn vision_models(service_id: &str) -> Vec<&'static ModelDef> {
    let Some(def) = service_def(service_id) else {
        return Vec::new();
    };
    def.models
        .iter()
        .filter(|model| model.img && (model.role == "vision" || model.role == "both"))
        .collect()
}

pub fn decision_models(service_id: &str) -> Vec<&'static ModelDef> {
    let Some(def) = service_def(service_id) else {
        return Vec::new();
    };
    if !def.decisions {
        return Vec::new();
    }
    def.models
        .iter()
        .filter(|model| model.role == "decisions" || model.role == "both")
        .collect()
}

pub fn make_card(service_id: &str, options: CardOptions<'_>) -> Card {
    let mut card = Card {
        key: if service_id == "ollama" {
            format!("ollama-{}", options.host_index.unwrap_or(1))
        } else {
            service_id.to_string()
        },
        service_type: service_id.to_string(),
        url: options.url.map(str::to_string).unwrap_or_else(|| {
            if service_id == "ollama" {
                "http://localhost:11434".to_string()
            } else {
                String::new()
            }
        }),
        ..Card::default()
    };
    let visions = vision_models(service_id);
    if let Some(pick) = visions
        .iter()
        .find(|model| model.on)
        .or_else(|| visions.first())
    {
        card.vision_sel = pick.id.to_string();
    }
    if let Some(pick) = decision_models(service_id)
        .into_iter()
        .find(|model| model.on && model.role == "decisions")
    {
        card.decision_sel = pick.id.to_string();
    }
    card
}

/// The Thinking default for every card.
pub fn default_thinking() -> bool {
    false
}

fn card_ready(card: &Card) -> bool {
    let Some(def) = service_def(&card.service_type) else {
        return false;
    };
    if def.kind == "key" {
        return !card.api_key.is_empty();
    }
    card.tested || !card.live_models.is_empty()
}

/// One dropdown row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub id: String,
    pub name: String,
}

/// Which live models fill the Vision dropdown (all honest about gaps).
pub fn vision_candidates(service_id: &str, live: &[LiveModel]) -> Vec<Candidate> {
    if service_id == "ollama" {
        return live
            .iter()
            .filter(|model| model.vision == Some(true))
            .map(|model| {
                let name = model.name.clone().unwrap_or_default();
                Candidate {
                    id: name.clone(),
                    name,
                }
            })
            .collect();
    }
    let mut list: Vec<&LiveModel> = live.iter().collect();
    if service_id == "openrouter" {
        let decisions: Vec<&str> = decision_models("openrouter")
            .iter()
            .map(|model| model.id)
            .collect();
        list = list
            .into_iter()
            .filter(|model| {
                let id = model.id.as_deref().or(model.name.as_deref()).unwrap_or("");
                !decisions.contains(&id)
            })
            .collect();
    }
    let out: Vec<Candidate> = list
        .iter()
        .map(|model| Candidate {
            id: model
                .id
                .clone()
                .or_else(|| model.name.clone())
                .unwrap_or_default(),
            name: model
                .name
                .clone()
                .or_else(|| model.id.clone())
                .unwrap_or_default(),
        })
        .collect();
    // A provider that cannot list models still gets its known capable ones.
    if out.is_empty() && service_def(service_id).is_some() {
        return vision_models(service_id)
            .into_iter()
            .map(|model| Candidate {
                id: model.id.to_string(),
                name: model.id.to_string(),
            })
            .collect();
    }
    out
}

/// One decision-model dropdown row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionCandidate {
    pub id: String,
    pub name: String,
    pub image: Option<bool>,
    pub unverified: Option<bool>,
}

/// The Decisions dropdown: models, and whether the engine offers a free-text row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DecisionCandidates {
    pub models: Vec<DecisionCandidate>,
    pub free_text: bool,
}

fn named(model: &LiveModel) -> DecisionCandidate {
    DecisionCandidate {
        id: model
            .id
            .clone()
            .or_else(|| model.model.clone())
            .or_else(|| model.name.clone())
            .unwrap_or_default(),
        name: model
            .name
            .clone()
            .or_else(|| model.id.clone())
            .or_else(|| model.model.clone())
            .unwrap_or_default(),
        image: model.image,
        unverified: model.unverified,
    }
}

/// `decisionLive` is the engine's own `decision_models` list: each model keeps
/// what the engine said about it, and `engine_free_text` is the engine's own
/// "type the id yourself" answer.
pub fn decision_candidates(
    service_id: &str,
    live: &[LiveModel],
    decision_live: &[LiveModel],
    engine_free_text: bool,
) -> DecisionCandidates {
    let Some(def) = service_def(service_id) else {
        return DecisionCandidates::default();
    };
    if !def.decisions {
        return DecisionCandidates::default();
    }
    if service_id == "opencode" || service_id == "openrouter" {
        let models: Vec<DecisionCandidate> = decision_live.iter().map(named).collect();
        if !models.is_empty() {
            return DecisionCandidates {
                models,
                free_text: engine_free_text,
            };
        }
        if service_id == "openrouter" {
            let matches: Vec<DecisionCandidate> = live
                .iter()
                .filter(|model| {
                    let haystack = format!(
                        "{} {}",
                        model.id.clone().unwrap_or_default(),
                        model.name.clone().unwrap_or_default()
                    )
                    .to_lowercase();
                    haystack.contains("decision")
                        || haystack.contains("decider")
                        || haystack.contains("jev")
                })
                .map(named)
                .collect();
            return DecisionCandidates {
                free_text: matches.is_empty() || engine_free_text,
                models: matches,
            };
        }
        return DecisionCandidates {
            models: decision_models("opencode")
                .into_iter()
                .map(|model| DecisionCandidate {
                    id: model.id.to_string(),
                    name: model.id.to_string(),
                    image: None,
                    unverified: None,
                })
                .collect(),
            free_text: false,
        };
    }
    // gemini / anthropic / openai: every offered model both sees and decides.
    let out: Vec<DecisionCandidate> = live.iter().map(named).collect();
    DecisionCandidates {
        models: if out.is_empty() {
            decision_models(service_id)
                .into_iter()
                .map(|model| DecisionCandidate {
                    id: model.id.to_string(),
                    name: model.id.to_string(),
                    image: None,
                    unverified: None,
                })
                .collect()
        } else {
            out
        },
        free_text: false,
    }
}

/// What a decision-model option says about itself beyond its id.
pub fn decision_flag(model: Option<&DecisionCandidate>) -> String {
    let Some(model) = model else {
        return String::new();
    };
    let mut flags: Vec<&str> = Vec::new();
    if model.image == Some(false) {
        flags.push("text only");
    }
    if model.unverified == Some(true) {
        flags.push("unverified");
    }
    if flags.is_empty() {
        String::new()
    } else {
        format!(" ({})", flags.join(", "))
    }
}

/// The line under a picked decision model: it only says "sees photos" when the
/// engine did.
pub fn decision_meta(model: Option<&DecisionCandidate>) -> String {
    let Some(model) = model else {
        return String::new();
    };
    let Some(image) = model.image else {
        return if model.unverified == Some(true) {
            "unverified".to_string()
        } else {
            String::new()
        };
    };
    let sees = if image {
        "sees photos"
    } else {
        "text only: cannot see photos"
    };
    if model.unverified == Some(true) {
        format!("{sees}, unverified")
    } else {
        sees.to_string()
    }
}

/// The service type a stored provider maps to, or `None` for the built-in path.
pub fn provider_to_type(provider: Option<&str>) -> Option<&'static str> {
    let provider = provider.unwrap_or("").to_lowercase();
    if provider == "opencode-go" {
        return Some("opencode");
    }
    match provider.as_str() {
        "opencode" => Some("opencode"),
        "openrouter" => Some("openrouter"),
        "ollama" => Some("ollama"),
        "gemini" => Some("gemini"),
        "anthropic" => Some("anthropic"),
        "openai" => Some("openai"),
        // in_process / local = built-in (separate).
        _ => None,
    }
}

fn card_key_for(entry: &Value) -> Option<String> {
    let service_type = provider_to_type(entry.get("provider").and_then(Value::as_str))?;
    if service_type == "ollama" {
        return Some(
            entry
                .get("id")
                .and_then(Value::as_str)
                .or_else(|| entry.get("host").and_then(Value::as_str))
                .unwrap_or("ollama")
                .to_string(),
        );
    }
    Some(service_type.to_string())
}

/// One added service card, derived from the real settings draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftCard {
    pub key: String,
    pub service_type: String,
    pub api_key: String,
    pub host: String,
    pub enabled: bool,
    pub reasoning: bool,
    pub vision_sel: String,
    pub decision_sel: String,
}

fn str_field(entry: &Value, key: &str) -> String {
    entry
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// Derive the added service cards from the real settings draft. One card per
/// service type; one card per host for Ollama.
pub fn cards_from_draft(settings: &Settings) -> Vec<DraftCard> {
    struct Group {
        key: String,
        service_type: String,
        vlm: Option<Value>,
        moments: Option<Value>,
    }
    let mut groups: Vec<Group> = Vec::new();
    let mut add = |entry: &Value, vlm: bool| {
        let Some(key) = card_key_for(entry) else {
            return;
        };
        let service_type = provider_to_type(entry.get("provider").and_then(Value::as_str))
            .unwrap_or("")
            .to_string();
        let index = match groups.iter().position(|group| group.key == key) {
            Some(index) => index,
            None => {
                groups.push(Group {
                    key,
                    service_type,
                    vlm: None,
                    moments: None,
                });
                groups.len() - 1
            }
        };
        if vlm {
            groups[index].vlm = Some(entry.clone());
        } else {
            groups[index].moments = Some(entry.clone());
        }
    };
    for entry in arr_services(settings, "vlm_services") {
        add(&entry, true);
    }
    for entry in arr_services(settings, "moments_services") {
        add(&entry, false);
    }
    groups
        .into_iter()
        .map(|group| {
            let first = group
                .vlm
                .clone()
                .or_else(|| group.moments.clone())
                .unwrap_or(Value::Null);
            DraftCard {
                key: group.key,
                service_type: group.service_type,
                api_key: str_field(&first, "api_key"),
                host: str_field(&first, "host"),
                enabled: first
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                reasoning: first
                    .get("reasoning")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                vision_sel: group
                    .vlm
                    .as_ref()
                    .map(|vlm| str_field(vlm, "model"))
                    .filter(|model| !model.is_empty())
                    .unwrap_or_else(|| "none".into()),
                decision_sel: group
                    .moments
                    .as_ref()
                    .map(|moments| str_field(moments, "model"))
                    .filter(|model| !model.is_empty())
                    .unwrap_or_else(|| "none".into()),
            }
        })
        .collect()
}

/// The two service lists a save writes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ServiceLists {
    pub vlm_services: Vec<Value>,
    pub moments_services: Vec<Value>,
}

fn provider_of(service_id: &str) -> &'static str {
    service_def(service_id)
        .map(|def| def.id)
        .unwrap_or("opencode")
}

/// Add a service: seed both service lists with its default picked models.
pub fn add_service(
    settings: &Settings,
    service_id: &str,
    options: CardOptions<'_>,
) -> ServiceLists {
    let vlm = arr_services(settings, "vlm_services");
    let moments = arr_services(settings, "moments_services");
    let Some(def) = service_def(service_id) else {
        return ServiceLists {
            vlm_services: vlm,
            moments_services: moments,
        };
    };
    let card = make_card(service_id, options.clone());
    let id = if service_id == "ollama" {
        options
            .id
            .map(str::to_string)
            .unwrap_or_else(|| format!("ollama-{}", options.host_index.unwrap_or(1)))
    } else {
        service_id.to_string()
    };
    let host = if service_id == "ollama" {
        card.url.clone()
    } else {
        String::new()
    };
    let row_id = |prefix: &str| -> String {
        if service_id == "ollama" {
            id.clone()
        } else {
            format!("{prefix}-{service_id}")
        }
    };
    let vlm_row = serde_json::json!({
        "id": row_id("vlm"),
        "provider": provider_of(service_id),
        "model": card.vision_sel,
        "host": host,
        "api_key": "",
        "enabled": true,
        "reasoning": false,
    });
    let moments_row = serde_json::json!({
        "id": row_id("moments"),
        "provider": provider_of(service_id),
        "model": card.decision_sel,
        "host": host,
        "api_key": "",
        "enabled": true,
        "reasoning": false,
    });
    let mut vlms = vlm;
    vlms.push(vlm_row);
    let mut moments_out = moments;
    if def.decisions {
        moments_out.push(moments_row);
    }
    ServiceLists {
        vlm_services: vlms,
        moments_services: moments_out,
    }
}

/// Remove a card (all its vlm + moments rows).
pub fn remove_service(settings: &Settings, key: &str) -> ServiceLists {
    let drop_rows = |list: Vec<Value>| -> Vec<Value> {
        list.into_iter()
            .filter(|entry| card_key_for(entry).as_deref() != Some(key))
            .collect()
    };
    ServiceLists {
        vlm_services: drop_rows(arr_services(settings, "vlm_services")),
        moments_services: drop_rows(arr_services(settings, "moments_services")),
    }
}

/// What one card patch changes.
#[derive(Debug, Clone, Default)]
pub struct ServicePatch<'a> {
    pub api_key: Option<&'a str>,
    pub host: Option<&'a str>,
    pub enabled: Option<bool>,
    pub reasoning: Option<bool>,
    pub vision_sel: Option<&'a str>,
    pub decision_sel: Option<&'a str>,
}

/// Patch one card's key/host/enabled or a picked model.
pub fn patch_service(settings: &Settings, key: &str, patch: ServicePatch<'_>) -> ServiceLists {
    let map = |list: Vec<Value>, vlm: bool| -> Vec<Value> {
        list.into_iter()
            .map(|entry| {
                if card_key_for(&entry).as_deref() != Some(key) {
                    return entry;
                }
                let mut map: Map<String, Value> = match entry {
                    Value::Object(map) => map,
                    other => return other,
                };
                if let Some(api_key) = patch.api_key {
                    map.insert("api_key".into(), Value::String(api_key.to_string()));
                }
                if let Some(host) = patch.host {
                    map.insert("host".into(), Value::String(host.to_string()));
                }
                if let Some(enabled) = patch.enabled {
                    map.insert("enabled".into(), Value::Bool(enabled));
                }
                if let Some(reasoning) = patch.reasoning {
                    map.insert("reasoning".into(), Value::Bool(reasoning));
                }
                if vlm {
                    if let Some(selection) = patch.vision_sel {
                        map.insert("model".into(), Value::String(selection.to_string()));
                    }
                } else if let Some(selection) = patch.decision_sel {
                    map.insert("model".into(), Value::String(selection.to_string()));
                }
                Value::Object(map)
            })
            .collect()
    };
    ServiceLists {
        vlm_services: map(arr_services(settings, "vlm_services"), true),
        moments_services: map(arr_services(settings, "moments_services"), false),
    }
}

const VISION_HELPER: &str = "reads-cars";
pub const DECISION_HELPER: &str = "moments";

/// One model serving a helper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Serving {
    pub id: String,
    pub ready: bool,
}

/// Everything `serving_for` looks at.
#[derive(Debug, Clone, Default)]
pub struct ServingContext {
    pub builtin_vision: Vec<String>,
    pub builtin_decisions: Vec<String>,
    pub cards: Vec<Card>,
    pub bundled: BTreeMap<String, Vec<Serving>>,
}

/// Who serves a helper: the built-in rows plus every enabled card's pick.
pub fn serving_for(helper_id: &str, ctx: &ServingContext) -> Vec<Serving> {
    let mut list: Vec<Serving> = Vec::new();
    let mut push = |id: &str, ready: bool| {
        if !id.is_empty() && !list.iter().any(|item| item.id == id) {
            list.push(Serving {
                id: id.to_string(),
                ready,
            });
        }
    };
    let cards: Vec<&Card> = ctx.cards.iter().filter(|card| card.enabled).collect();
    if helper_id == DECISION_HELPER {
        for id in ctx.builtin_decisions.iter() {
            push(id, true);
        }
        for card in cards {
            let ready = card_ready(card);
            if is_picked(Some(&card.decision_sel)) {
                push(&card.decision_sel, ready);
            } else if card.service_type == "ollama" && is_picked(Some(&card.vision_sel)) {
                push(&card.vision_sel, ready);
            }
        }
    } else if helper_id == VISION_HELPER {
        for id in ctx.builtin_vision.iter() {
            push(id, true);
        }
        for card in cards {
            if is_picked(Some(&card.vision_sel)) {
                push(&card.vision_sel, card_ready(card));
            }
        }
    } else if let Some(models) = ctx.bundled.get(helper_id) {
        // Non-AI helpers run on Conrod's own bundled models, never a cloud provider.
        for model in models {
            push(&model.id, model.ready);
        }
    }
    list
}

/// The compact "model in use" line and its anchored popup.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelLine {
    pub head: Option<String>,
    pub rest: Vec<String>,
    pub all: Vec<String>,
    pub no_model: bool,
}

/// Data for the compact "model in use" line + its anchored popup.
pub fn model_line(list: &[Serving]) -> ModelLine {
    if list.is_empty() {
        return ModelLine {
            head: None,
            rest: Vec::new(),
            all: Vec::new(),
            no_model: true,
        };
    }
    let all: Vec<String> = list.iter().map(|item| item.id.clone()).collect();
    ModelLine {
        head: all.first().cloned(),
        rest: all.iter().skip(1).cloned().collect(),
        all,
        no_model: false,
    }
}

/// A failure reason short enough for a small line: its first sentence, cut at a
/// word near 60 characters. The full text stays on hover.
pub fn brief_reason(message: &str) -> String {
    let text = message.trim();
    if text.is_empty() {
        return t("The download stopped. Try again.", None, None);
    }
    // A command or file prefix ("install_models: ") says nothing to a photographer.
    let plain = strip_command_prefix(text);
    let plain = if plain.is_empty() { text } else { plain };
    let first = first_sentence(plain);
    let mut chars = first.trim().chars();
    let sentence = match chars.next() {
        Some(first_char) => {
            format!("{}{}", first_char.to_uppercase(), chars.as_str())
        }
        None => String::new(),
    };
    if sentence.chars().count() <= 60 {
        return sentence;
    }
    let cut: Vec<char> = sentence.chars().take(60).collect();
    let space = cut.iter().rposition(|ch| *ch == ' ');
    let head: String = match space {
        Some(space) if space > 30 => cut[..space].iter().collect(),
        _ => cut[..57.min(cut.len())].iter().collect(),
    };
    let trimmed = head
        .trim_end_matches(|ch: char| ch.is_whitespace() || matches!(ch, ',' | '.' | ':' | ';'))
        .to_string();
    format!("{trimmed}...")
}

/// `^(?:[\w.\/-]+:\s+)+` — drop leading `name: ` prefixes.
fn strip_command_prefix(text: &str) -> &str {
    let mut rest = text;
    loop {
        let token: String = rest
            .chars()
            .take_while(|ch| {
                ch.is_alphanumeric() || *ch == '_' || *ch == '.' || *ch == '/' || *ch == '-'
            })
            .collect();
        if token.is_empty() {
            return rest;
        }
        let after = rest[token.len()..].strip_prefix(':').and_then(|tail| {
            let trimmed = tail.trim_start();
            (trimmed != tail && !trimmed.is_empty()).then_some(trimmed)
        });
        match after {
            Some(next) => rest = next,
            None => return rest,
        }
    }
}

/// `^.*?[.?](?=\s|$)` — the first sentence, else the whole text.
fn first_sentence(text: &str) -> &str {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for (index, (offset, ch)) in chars.iter().enumerate() {
        if *ch != '.' && *ch != '?' {
            continue;
        }
        // The delimiter must be followed by whitespace or the end.
        let next = chars.get(index + 1).map(|(_, ch)| *ch);
        if next.is_none() || next.map(|ch| ch.is_whitespace()).unwrap_or(false) {
            let end = offset + ch.len_utf8();
            return &text[..end];
        }
    }
    text
}

const VRAM_GIB: f64 = 1073741824.0;

fn vram_gb(bytes: f64) -> String {
    // One decimal, rounded the way a reader expects ("4.25 -> 4.3").
    let tenths = (bytes / VRAM_GIB * 10.0).round();
    format!("{:.1} GB", tenths / 10.0)
}

/// A video-memory figure rounded UP to one decimal ("4.3 GB"), so a need is
/// never understated.
pub fn vram_words(bytes: f64) -> String {
    let gib = bytes / VRAM_GIB;
    format!("{:.1} GB", (gib * 10.0 - 1e-6).ceil() / 10.0)
}

/// A download size in plain decimal gigabytes ("3.0 GB", "640 MB").
fn download_words(bytes: f64) -> String {
    if bytes >= 1e9 {
        format!("{:.1} GB", bytes / 1e9)
    } else {
        format!("{} MB", (bytes / 1e6).round())
    }
}

/// The download and video memory a local model needs, in bytes: the engine
/// row's own figures when it has them, else the built-in ones.
pub fn local_model_needs(id: &str, row: Option<&Value>) -> (f64, f64) {
    let facts = local_model_facts(id).unwrap_or((0.0, 0.0));
    let total = row
        .and_then(|row| row.get("total_bytes"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let vram = row
        .and_then(|row| row.get("vramBytes"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    (
        if total > 0.0 { total } else { facts.0 },
        if vram > 0.0 { vram } else { facts.1 },
    )
}

/// The one plain line under a local model: "About 3.0 GB download · needs about
/// 4.3 GB of video memory" (just the second half once it is installed).
pub fn needs_line(id: &str, row: Option<&Value>, installed: bool) -> String {
    let (download, vram) = local_model_needs(id, row);
    let mut parts: Vec<String> = Vec::new();
    if !installed && download > 0.0 {
        parts.push(t(
            "About {size} download",
            Some(&[("size", download_words(download))]),
            None,
        ));
    }
    if vram > 0.0 {
        if parts.is_empty() {
            parts.push(t(
                "Needs about {size} of video memory",
                Some(&[("size", vram_words(vram))]),
                None,
            ));
        } else {
            parts.push(t(
                "needs about {size} of video memory",
                Some(&[("size", vram_words(vram))]),
                None,
            ));
        }
    }
    parts.join(" · ")
}

/// "Needs 3.4 GB of video memory, has 2.0 GB." One visual line on a helper row.
pub fn vram_need_reason(bytes: f64, card_bytes: f64) -> String {
    let need = bytes;
    let card = card_bytes;
    if need > 0.0 && card > 0.0 {
        return t(
            "Needs {need} of video memory, has {card}.",
            Some(&[("need", vram_gb(need)), ("card", vram_gb(card))]),
            None,
        );
    }
    if need > 0.0 {
        return t(
            "Needs {need} of video memory, no usable graphics card.",
            Some(&[("need", vram_gb(need))]),
            None,
        );
    }
    if card > 0.0 {
        return t(
            "Needs more video memory, has {card}.",
            Some(&[("card", vram_gb(card))]),
            None,
        );
    }
    t(
        "Needs more video memory, no usable graphics card.",
        None,
        None,
    )
}

/// The one-sentence consequence when a built-in model does not fit.
pub fn vram_consequence(vision_fits: bool, decision_fits: bool) -> String {
    if vision_fits && decision_fits {
        return String::new();
    }
    if !vision_fits && !decision_fits {
        return t(
            "Conrod may not run both helpers here, so it can use an online helper or read photos on the CPU (slower).",
            None,
            None,
        );
    }
    if !vision_fits {
        return t(
            "Conrod may not read photos here, so it can use an online helper or the CPU (slower).",
            None,
            None,
        );
    }
    t(
        "Conrod may not be able to judge moments here, so it will use an online helper if one is set up.",
        None,
        None,
    )
}

/// The VRAM fit the card was told about.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct VramFacts {
    pub vision_fits: Option<bool>,
    pub decision_fits: Option<bool>,
    pub card_bytes: Option<f64>,
}

/// The AI card's quiet warning line.
#[derive(Debug, Clone, PartialEq)]
pub struct VramNotice {
    pub vision_fits: bool,
    pub decision_fits: bool,
    pub text: String,
    pub detail: String,
}

/// The AI card's quiet warning line, or `None` when both built-in models fit.
pub fn vram_notice(vram: Option<VramFacts>) -> Option<VramNotice> {
    let vram = vram?;
    let vision_fits = vram.vision_fits.unwrap_or(true);
    let decision_fits = vram.decision_fits.unwrap_or(true);
    if vision_fits && decision_fits {
        return None;
    }
    let card = vram.card_bytes.unwrap_or(0.0);
    let has = if card > 0.0 {
        t(
            "this PC has {size}.",
            Some(&[("size", vram_words(card))]),
            None,
        )
    } else {
        t("this PC has no usable graphics card.", None, None)
    };
    let spotter = local_model_facts("conrod-spotter-2b")
        .unwrap_or((0.0, 0.0))
        .1;
    let decider = local_model_facts("conrod-decider-local")
        .unwrap_or((0.0, 0.0))
        .1;
    let detail = [
        if vision_fits {
            String::new()
        } else {
            t(
                "The photo helper needs about {size} of video memory; {has}",
                Some(&[("size", vram_words(spotter)), ("has", has.clone())]),
                None,
            )
        },
        if decision_fits {
            String::new()
        } else {
            t(
                "The moment judge needs about {size} of video memory; {has}",
                Some(&[("size", vram_words(decider)), ("has", has.clone())]),
                None,
            )
        },
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" ");
    Some(VramNotice {
        vision_fits,
        decision_fits,
        text: vram_consequence(vision_fits, decision_fits),
        detail,
    })
}

/// One online helper's own state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OnlineHelper {
    pub service: String,
    pub ready: bool,
}

/// The PC model's install state.
#[derive(Debug, Clone, Default)]
pub struct PcState {
    /// `ready`, `off`, `missing`, `unavailable`, `downloading` or `failed`.
    pub state: String,
    pub size: Option<String>,
    pub pct: Option<i64>,
    pub error: Option<String>,
}

/// A bundled model's install.
#[derive(Debug, Clone, Default)]
pub struct Install {
    pub running: bool,
    pub pct: Option<i64>,
    pub failed: Option<String>,
    pub size: Option<String>,
}

/// A per-model memory figure.
#[derive(Debug, Clone, Default)]
pub struct VramWarn {
    pub fits: Option<bool>,
    pub bytes: Option<f64>,
    pub card: Option<f64>,
}

/// Everything a helper row's status reads.
#[derive(Debug, Clone, Default)]
pub struct HelperFacts {
    pub on: bool,
    pub ready: bool,
    pub quality_pending: bool,
    pub install: Option<Install>,
    pub pc: Option<PcState>,
    pub online: Vec<OnlineHelper>,
    /// The decision model on this PC will answer.
    pub pc_judge: bool,
    /// The engine falls back to the vision model, and it works.
    pub car_reader: bool,
    pub unreleased: bool,
    pub vram: Option<VramWarn>,
}

/// The one thing a helper row offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperAction {
    pub kind: &'static str,
    pub label: String,
}

/// The status of one helper row.
#[derive(Debug, Clone, PartialEq)]
pub struct HelperView {
    pub word: String,
    pub tone: &'static str,
    pub reason: String,
    pub hover: String,
    pub action: Option<HelperAction>,
    /// Show the reason as small text on the row.
    pub note: bool,
}

fn off_view() -> HelperView {
    let reason = t("Switched off. Conrod skips this.", None, None);
    HelperView {
        word: t("Off", None, None),
        tone: "quiet",
        hover: reason.clone(),
        reason,
        action: None,
        note: false,
    }
}

fn keep_open() -> String {
    t("Keep Conrod open while it downloads.", None, None)
}

fn not_out() -> String {
    t("A moments helper for this PC is not out yet.", None, None)
}

fn downloading(pct: Option<i64>) -> String {
    match pct {
        Some(pct) => t(
            "Downloading {pct}%",
            Some(&[("pct", pct.to_string())]),
            None,
        ),
        None => t("Downloading", None, None),
    }
}

fn download_label(size: Option<&str>) -> String {
    match size.filter(|size| !size.is_empty()) {
        Some(size) => t("Download {size}", Some(&[("size", size.to_string())]), None),
        None => t("Download", None, None),
    }
}

fn join_names(names: &[String]) -> String {
    if names.len() <= 1 {
        return names.first().cloned().unwrap_or_default();
    }
    t(
        "{list} and {last}",
        Some(&[
            ("list", names[..names.len() - 1].join(", ")),
            ("last", names[names.len() - 1].clone()),
        ]),
        None,
    )
}

fn view(
    word: &str,
    tone: &'static str,
    reason: String,
    action: Option<HelperAction>,
    note: bool,
) -> HelperView {
    HelperView {
        word: word.to_string(),
        tone,
        hover: reason.clone(),
        reason,
        action,
        note,
    }
}

fn failed_view(error: &str) -> HelperView {
    let hover = error.trim().to_string();
    let hover = if hover.is_empty() {
        brief_reason(error)
    } else {
        hover
    };
    HelperView {
        word: t("Download failed", None, None),
        tone: "warn",
        reason: brief_reason(error),
        hover,
        action: Some(HelperAction {
            kind: "retry",
            label: t("Try again", None, None),
        }),
        note: true,
    }
}

/// The status of one helper row: what is true, and what to do.
pub fn helper_view(helper_id: &str, facts: &HelperFacts) -> HelperView {
    if !facts.on {
        return off_view();
    }
    let online = &facts.online;
    let mut ready_online: Vec<String> = Vec::new();
    for helper in online {
        if helper.ready && !ready_online.contains(&helper.service) {
            ready_online.push(helper.service.clone());
        }
    }
    let keyless = online.iter().find(|helper| !helper.ready);
    // A wanted model that the card cannot hold gets the real numbers, in the
    // amber warn tone. It is not a failed download, and its switch still works.
    let memory_warn = match facts.vram.as_ref() {
        Some(vram) if vram.fits == Some(false) && vram.bytes.unwrap_or(0.0) > 0.0 => Some(view(
            &t("Needs more memory", None, None),
            "warn",
            vram_need_reason(vram.bytes.unwrap_or(0.0), vram.card.unwrap_or(0.0)),
            None,
            true,
        )),
        _ => None,
    };

    if helper_id == DECISION_HELPER {
        let later = if facts.unreleased {
            format!(" {}", not_out())
        } else {
            String::new()
        };
        if facts.pc_judge {
            if let Some(warn) = memory_warn {
                return warn;
            }
        }
        if facts.pc_judge && !ready_online.is_empty() {
            return view(
                &t("Ready", None, None),
                "ok",
                t(
                    "Judged on this PC, with {services} as backup.",
                    Some(&[("services", join_names(&ready_online))]),
                    None,
                ),
                None,
                false,
            );
        }
        if facts.pc_judge {
            return view(
                &t("Ready", None, None),
                "ok",
                t("Judged on this PC.", None, None),
                None,
                false,
            );
        }
        if !ready_online.is_empty() {
            return view(
                &t("Ready", None, None),
                "ok",
                t(
                    "Judged by {services}.",
                    Some(&[("services", join_names(&ready_online))]),
                    None,
                ),
                None,
                false,
            );
        }
        if facts.car_reader {
            let key = match keyless {
                Some(keyless) => format!(
                    " {}",
                    t(
                        "Add your {service} key under Advanced to use it instead.",
                        Some(&[("service", keyless.service.clone())]),
                        None,
                    )
                ),
                None => String::new(),
            };
            // No Decider is judging: the vision model covers moments as a
            // stand-in, and its readings stay unverified (the same words
            // as the `moments_vlm_fallback` setting), until a Decider —
            // on this PC or online — takes the job over.
            return view(
                &t("Vision stands in", None, None),
                "ok",
                format!(
                    "{}{later}{key}",
                    t(
                        "No Decider is judging moments yet, so the vision model steps in. Its moments are unverified until a Decider takes over.",
                        None,
                        None
                    )
                ),
                None,
                true,
            );
        }
        if let Some(keyless) = keyless {
            return view(
                &t("Needs a key", None, None),
                "quiet",
                t(
                    "Add your {service} key under Advanced to judge moments.",
                    Some(&[("service", keyless.service.clone())]),
                    None,
                ),
                Some(HelperAction {
                    kind: "key",
                    label: t("Add key", None, None),
                }),
                true,
            );
        }
        return view(
            &t("Skipped for now", None, None),
            "quiet",
            format!(
                "{}{later}",
                t(
                    "Nothing can judge moments yet. Switch on Reads subjects, or add an online helper.",
                    None,
                    None
                )
            ),
            None,
            true,
        );
    }

    if helper_id == VISION_HELPER {
        let pc = facts.pc.clone().unwrap_or(PcState {
            state: "missing".into(),
            ..PcState::default()
        });
        let pc_ready = pc.state == "ready";
        if pc_ready {
            if let Some(warn) = memory_warn {
                return warn;
            }
        }
        if pc_ready && !ready_online.is_empty() {
            return view(
                &t("Ready", None, None),
                "ok",
                t(
                    "Reads subjects on this PC and through {services}.",
                    Some(&[("services", join_names(&ready_online))]),
                    None,
                ),
                None,
                false,
            );
        }
        if pc_ready {
            return view(
                &t("Ready", None, None),
                "ok",
                t("Reads subjects on this PC.", None, None),
                None,
                false,
            );
        }
        if !ready_online.is_empty() {
            return view(
                &t("Ready", None, None),
                "ok",
                t(
                    "Reads subjects through {services}.",
                    Some(&[("services", join_names(&ready_online))]),
                    None,
                ),
                None,
                false,
            );
        }
        if pc.state == "downloading" {
            return view(&downloading(pc.pct), "quiet", keep_open(), None, true);
        }
        if pc.state == "failed" {
            return failed_view(pc.error.as_deref().unwrap_or(""));
        }
        if let Some(keyless) = keyless {
            return view(
                &t("Needs a key", None, None),
                "quiet",
                t(
                    "Add your {service} key under Advanced to read photos.",
                    Some(&[("service", keyless.service.clone())]),
                    None,
                ),
                Some(HelperAction {
                    kind: "key",
                    label: t("Add key", None, None),
                }),
                true,
            );
        }
        if pc.state == "off" {
            return view(
                "",
                "quiet",
                t("The reader on this PC is switched off.", None, None),
                Some(HelperAction {
                    kind: "use-pc",
                    label: t("Use this PC", None, None),
                }),
                true,
            );
        }
        if pc.state == "unavailable" {
            return view(
                &t("Online only", None, None),
                "quiet",
                t(
                    "This PC cannot read photos yet. An online helper can.",
                    None,
                    None,
                ),
                Some(HelperAction {
                    kind: "add-helper",
                    label: t("Add helper", None, None),
                }),
                true,
            );
        }
        return view(
            "",
            "quiet",
            t(
                "Reads subjects on this PC after a one-time download, or add an online helper.",
                None,
                None,
            ),
            Some(HelperAction {
                kind: "download",
                label: download_label(pc.size.as_deref()),
            }),
            true,
        );
    }

    // Bundled helpers: Conrod's own models on this PC.
    if facts.ready {
        let reason = if facts.quality_pending {
            t(
                "Runs on this PC. The extra tie-break check is not out yet.",
                None,
                None,
            )
        } else {
            t("Runs on this PC.", None, None)
        };
        return view(&t("Ready", None, None), "ok", reason, None, false);
    }
    let install = facts.install.clone().unwrap_or_default();
    if install.running {
        return view(&downloading(install.pct), "quiet", keep_open(), None, true);
    }
    if let Some(error) = install.failed.as_deref().filter(|error| !error.is_empty()) {
        return failed_view(error);
    }
    view(
        "",
        "quiet",
        t("Needs a one-time download to run on this PC.", None, None),
        Some(HelperAction {
            kind: "download",
            label: download_label(install.size.as_deref()),
        }),
        true,
    )
}

/// Cloud decision services, keyed by the provider ids the settings use.
fn decision_service_name(service_type: &str) -> Option<&'static str> {
    match service_type {
        "opencode" => Some("OpenCode"),
        "openrouter" => Some("OpenRouter"),
        "gemini" => Some("Gemini"),
        "anthropic" => Some("Anthropic"),
        "openai" => Some("OpenAI"),
        _ => None,
    }
}

struct CloudDecision {
    service: &'static str,
    model: String,
    ready: bool,
}

fn cloud_decisions(settings: &Settings) -> Vec<CloudDecision> {
    cards_from_draft(settings)
        .into_iter()
        .filter(|card| {
            card.enabled
                && is_picked(Some(&card.decision_sel))
                && card.decision_sel != "in_process"
                && decision_service_name(&card.service_type).is_some()
        })
        .map(|card| CloudDecision {
            service: decision_service_name(&card.service_type).unwrap_or(""),
            model: card.decision_sel,
            ready: !card.api_key.is_empty(),
        })
        .collect()
}

/// The online services judging moments, as `(service, ready)`.
pub fn decision_services(settings: &Settings) -> Vec<OnlineHelper> {
    cloud_decisions(settings)
        .into_iter()
        .map(|cloud| OnlineHelper {
            service: cloud.service.to_string(),
            ready: cloud.ready,
        })
        .collect()
}

/// Whether the moments lane's own seat on this PC is switched on.
pub fn local_judge_enabled(settings: &Settings) -> bool {
    arr_services(settings, "moments_services")
        .iter()
        .any(|service| {
            let provider = service
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase();
            let enabled = service
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            enabled && (provider == "in_process" || provider == "local")
        })
}

/// The online services reading subjects, as `(service, ready)`, from the card
/// context `serving_for` uses.
pub fn vision_services(cards: &[Card]) -> Vec<OnlineHelper> {
    cards
        .iter()
        .filter(|card| {
            card.enabled
                && service_def(&card.service_type).is_some()
                && is_picked(Some(&card.vision_sel))
        })
        .map(|card| OnlineHelper {
            service: service_def(&card.service_type)
                .map(|def| def.name.to_string())
                .unwrap_or_default(),
            ready: card_ready(card),
        })
        .collect()
}

/// Who serves the moments job, in plain words.
#[derive(Debug, Clone, PartialEq)]
pub struct MomentsStatus {
    /// `cloud` or `local`.
    pub path: &'static str,
    pub service: Option<String>,
    pub model: Option<String>,
    pub label: String,
    pub status: String,
    pub ready: bool,
    pub others: Vec<String>,
}

pub fn moments_status(settings: &Settings, local_installed: bool) -> MomentsStatus {
    let cloud = cloud_decisions(settings);
    if let Some(first) = cloud.first() {
        return MomentsStatus {
            path: "cloud",
            service: Some(first.service.to_string()),
            model: Some(first.model.clone()),
            label: t(
                "{model} via {service}",
                Some(&[
                    ("model", first.model.clone()),
                    ("service", first.service.to_string()),
                ]),
                None,
            ),
            status: if first.ready {
                t("Ready", None, None)
            } else {
                t("Needs a key", None, None)
            },
            ready: first.ready,
            others: cloud[1..]
                .iter()
                .map(|cloud| {
                    t(
                        "{model} via {service}",
                        Some(&[
                            ("model", cloud.model.clone()),
                            ("service", cloud.service.to_string()),
                        ]),
                        None,
                    )
                })
                .collect(),
        };
    }
    MomentsStatus {
        path: "local",
        service: None,
        model: local_installed.then(|| "conrod-decider-local".to_string()),
        label: t("On this PC", None, None),
        status: if local_installed {
            t("Ready", None, None)
        } else {
            t("Not downloaded", None, None)
        },
        ready: local_installed,
        others: Vec::new(),
    }
}

/// The pool of models the helpers draw on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PoolCount {
    pub n: usize,
    pub svc: usize,
}

/// Everything `pool_count` and `summary_text` look at.
#[derive(Debug, Clone, Default)]
pub struct PoolContext {
    pub builtin_vision: Vec<String>,
    pub builtin_decisions: Vec<String>,
    pub routing: Option<String>,
    pub cards: Vec<Card>,
}

pub fn pool_count(ctx: &PoolContext) -> PoolCount {
    let builtin_vision = ctx
        .builtin_vision
        .iter()
        .filter(|id| is_picked(Some(id)))
        .count();
    let builtin_decisions = ctx
        .builtin_decisions
        .iter()
        .filter(|id| is_picked(Some(id)))
        .count();
    let mut n = builtin_vision + builtin_decisions;
    let mut svc = usize::from(n > 0);
    for card in ctx.cards.iter() {
        if !card.enabled {
            continue;
        }
        let mut joined = 0;
        if is_picked(Some(&card.vision_sel)) {
            joined += 1;
        }
        if is_picked(Some(&card.decision_sel)) {
            joined += 1;
        }
        if joined > 0 {
            svc += 1;
            n += joined;
        }
    }
    PoolCount { n, svc }
}

/// The one-line summary strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub text: String,
    pub dot: &'static str,
}

pub fn summary_text(ctx: &PoolContext) -> Summary {
    let pool = pool_count(ctx);
    let routing = SHARING
        .iter()
        .find(|option| Some(option.id) == ctx.routing.as_deref())
        .unwrap_or(&SHARING[0])
        .name
        .to_lowercase();
    if pool.n == 0 {
        return Summary {
            text: t(
                "No models in the pool. Enable a service and pick its models.",
                None,
                None,
            ),
            dot: "amber",
        };
    }
    let models = tn(
        "{n} model",
        "{n} models",
        pool.n as f64,
        Some(&[("n", pool.n.to_string())]),
        None,
    );
    let services = tn(
        "{n} service",
        "{n} services",
        pool.svc as f64,
        Some(&[("n", pool.svc.to_string())]),
        None,
    );
    Summary {
        text: t(
            "{models} ready across {services}, shared {routing}",
            Some(&[
                ("models", models),
                ("services", services),
                ("routing", routing),
            ]),
            None,
        ),
        dot: "ok",
    }
}

/// The Test button's verdict: ready only on a clean reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckOutcome {
    pub ready: bool,
    pub reason: String,
}

fn plain_reason(value: Option<&Value>) -> String {
    let fallback = || t("The service did not answer.", None, None);
    match value {
        None => fallback(),
        Some(Value::String(text)) => {
            let text = text.trim();
            if text.is_empty() {
                fallback()
            } else {
                text.to_string()
            }
        }
        Some(Value::Object(map)) => {
            let field = map
                .get("error")
                .filter(|value| !value.is_null())
                .or_else(|| map.get("message").filter(|value| !value.is_null()));
            match field {
                Some(Value::String(text)) if !text.trim().is_empty() => text.trim().to_string(),
                Some(other) if !other.is_null() => other.to_string(),
                _ => fallback(),
            }
        }
        Some(_) => fallback(),
    }
}

/// Interpret a real engine check reply and a rejected call.
pub fn check_outcome(res: Option<&Value>, err: Option<&str>) -> CheckOutcome {
    let mut reason = err.map(|err| {
        let value = Value::String(err.to_string());
        plain_reason(Some(&value))
    });
    if reason.is_none() {
        if let Some(Value::Object(map)) = res {
            let failed = map.get("ok").and_then(Value::as_bool) == Some(false)
                || map.get("online").and_then(Value::as_bool) == Some(false)
                || map
                    .get("error")
                    .and_then(Value::as_str)
                    .map(|error| !error.trim().is_empty())
                    .unwrap_or(false);
            if failed {
                reason = Some(match map.get("error").filter(|value| !value.is_null()) {
                    Some(error) => plain_reason(Some(error)),
                    None => plain_reason(Some(res.unwrap_or(&Value::Null))),
                });
            }
        }
    }
    CheckOutcome {
        ready: reason.is_none(),
        reason: reason.unwrap_or_default(),
    }
}

/// Whether Conrod's built-in vision runner is enabled in `vlm_services`.
pub fn builtin_vision_enabled(settings: &Settings) -> bool {
    let list = arr_services(settings, "vlm_services");
    if !list.is_empty() {
        return list.iter().any(|service| {
            service
                .get("provider")
                .and_then(Value::as_str)
                .map(|provider| provider.to_lowercase() == "builtin")
                .unwrap_or(false)
                && service
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true)
        });
    }
    settings
        .get("vlm_provider")
        .and_then(Value::as_str)
        .map(|provider| provider.to_lowercase() == "builtin")
        .unwrap_or(false)
}

/// An updated `vlm_services` array with the built-in vision service enabled or
/// disabled.
pub fn set_builtin_vision(settings: &Settings, enabled: bool) -> Vec<Value> {
    let list = arr_services(settings, "vlm_services");
    let index = list.iter().position(|service| {
        service
            .get("provider")
            .and_then(Value::as_str)
            .map(|provider| provider.to_lowercase() == "builtin")
            .unwrap_or(false)
    });
    if let Some(index) = index {
        return list
            .into_iter()
            .enumerate()
            .map(|(i, service)| {
                if i != index {
                    return service;
                }
                let mut map = match service {
                    Value::Object(map) => map,
                    other => return other,
                };
                map.insert("enabled".into(), Value::Bool(enabled));
                let model = map
                    .get("model")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if model.is_empty() {
                    map.insert("model".into(), Value::String("conrod-spotter-2b".into()));
                }
                Value::Object(map)
            })
            .collect();
    }
    if !enabled {
        return list;
    }
    let mut out = list;
    out.push(serde_json::json!({
        "id": "vlm-builtin",
        "provider": "builtin",
        "model": "conrod-spotter-2b",
        "host": "",
        "api_key": "",
        "key_kind": "auto",
        "enabled": true,
        "reasoning": false,
    }));
    out
}

/// One built-in card row's state: disk truth, the switch, and whether a pinned
/// source exists.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BuiltinRowState {
    pub downloaded: bool,
    pub on: bool,
    pub available: bool,
}

fn builtin_matches(id: &str) -> &'static [&'static str] {
    match id {
        "conrod-spotter-2b" => &["vision", "spotter", "qwen"],
        _ => &["decision", "decider"],
    }
}

/// The engine's model manifest, not invented flags. Each row reads its OWN row
/// by stable id (`builtin-vision`, `decider`).
pub fn builtin_row_states(
    models: &[Value],
    use_decider: bool,
    use_builtin_vision: bool,
) -> Vec<(&'static str, BuiltinRowState)> {
    let row_for = |id: &str| -> Option<&Value> {
        let want = builtin_row_id(id);
        if let Some(by_id) = models
            .iter()
            .find(|model| model.get("id").and_then(Value::as_str) == Some(want))
        {
            return Some(by_id);
        }
        let needles = builtin_matches(id);
        models.iter().find(|model| {
            // A cloud service row (`file: 'vlm'`) is never a built-in model.
            if model.get("id").and_then(Value::as_str).is_some()
                || model.get("file").and_then(Value::as_str) == Some("vlm")
            {
                return false;
            }
            let name = model
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase();
            let file = model
                .get("file")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase();
            needles
                .iter()
                .any(|needle| name.contains(needle) || file.contains(needle))
        })
    };
    let state_of = |id: &str| -> (bool, bool) {
        let row = row_for(id);
        let downloaded = row
            .and_then(|row| {
                row.get("downloaded")
                    .and_then(Value::as_bool)
                    .or_else(|| row.get("ready").and_then(Value::as_bool))
            })
            .unwrap_or(false);
        let available = row
            .map(|row| row.get("available").and_then(Value::as_bool) != Some(false))
            .unwrap_or(true);
        (downloaded, available)
    };
    let (vision_downloaded, vision_available) = state_of("conrod-spotter-2b");
    let (decision_downloaded, decision_available) = state_of("conrod-decider-local");
    vec![
        (
            "conrod-spotter-2b",
            BuiltinRowState {
                downloaded: vision_downloaded,
                on: vision_downloaded && use_builtin_vision,
                available: vision_available,
            },
        ),
        (
            "conrod-decider-local",
            BuiltinRowState {
                downloaded: decision_downloaded,
                on: decision_downloaded && use_decider,
                available: decision_available,
            },
        ),
    ]
}

/// The two choices of the plain Settings card.
pub struct ChoiceText {
    pub title: &'static str,
    pub cost: &'static str,
}

pub static PC_CHOICE: ChoiceText = ChoiceText {
    title: "On this PC",
    cost: "Free. Nothing leaves your computer.",
};

pub static ONLINE_CHOICE: ChoiceText = ChoiceText {
    title: "Other helper",
    cost: "Paid per photo for an online service. A service on this PC is free.",
};

/// Which choice is doing the work: both may run at once (work is shared).
pub fn choice_state(pc: bool, online: bool) -> &'static str {
    match (pc, online) {
        (true, true) => "both",
        (false, true) => "online",
        (true, false) => "pc",
        (false, false) => "none",
    }
}

/// One active "other helper" row.
#[derive(Debug, Clone, Default)]
pub struct ActiveHelper {
    pub name: String,
    pub local: bool,
}

/// One plain line for the state above. No model names.
pub fn choice_line(state: &str, pc_installed: bool, helpers: &[ActiveHelper]) -> String {
    let active: Vec<&ActiveHelper> = helpers.iter().filter(|h| !h.name.is_empty()).collect();
    let names = join_names(
        &active
            .iter()
            .map(|h| h.name.clone())
            .collect::<Vec<String>>(),
    );
    let all_local = !active.is_empty() && active.iter().all(|h| h.local);
    match state {
        "pc" => t("Photos are read on this PC.", None, None),
        "online" => {
            if names.is_empty() {
                t("Photos are read by your online helper.", None, None)
            } else if all_local {
                t(
                    "Photos are read by {helper} on this PC.",
                    Some(&[("helper", names)]),
                    None,
                )
            } else {
                t(
                    "Photos are read by {helper}.",
                    Some(&[("helper", names)]),
                    None,
                )
            }
        }
        "both" => {
            if names.is_empty() {
                t(
                    "Photos are read on this PC and by your online helper.",
                    None,
                    None,
                )
            } else {
                t(
                    "Photos are read on this PC and by {helper}.",
                    Some(&[("helper", names)]),
                    None,
                )
            }
        }
        _ => {
            if pc_installed {
                t(
                    "The helper on this PC is downloaded but switched off.",
                    None,
                    None,
                )
            } else {
                t(
                    "Nothing is set up yet. Download a helper or add a service.",
                    None,
                    None,
                )
            }
        }
    }
}

/// A short, rounded download size for the plain card (2.6 GB, 430 MB).
pub fn plain_size(bytes: f64) -> String {
    if bytes >= 1e9 {
        format!("{:.1} GB", (bytes / 1e8).floor() / 10.0)
    } else {
        format!("{} MB", (bytes / 1e6).round())
    }
}

/// The plain state of the built-in model on this PC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PcChoice {
    pub state: &'static str,
    pub status: String,
    pub detail: String,
    pub action: &'static str,
}

/// `pcChoice` options.
#[derive(Debug, Clone, Default)]
pub struct PcChoiceOptions<'a> {
    pub downloaded: bool,
    pub on: bool,
    pub available: Option<bool>,
    pub running: bool,
    pub failed: Option<&'a str>,
    pub size: Option<&'a str>,
    pub progress: Option<&'a str>,
    pub vram: Option<&'a str>,
    pub both: bool,
}

/// The plain state of the built-in model on this PC. `action` tells the card
/// which one control to show.
pub fn pc_choice(options: PcChoiceOptions<'_>) -> PcChoice {
    let memory = match options.vram.filter(|vram| !vram.is_empty()) {
        Some(vram) if options.both => t(
            "needs up to {vram} with both models",
            Some(&[("vram", vram.to_string())]),
            None,
        ),
        Some(vram) => t(
            "needs about {vram} of video memory",
            Some(&[("vram", vram.to_string())]),
            None,
        ),
        None => String::new(),
    };
    let size_line = [
        match options.size.filter(|size| !size.is_empty()) {
            Some(size) => t(
                "About {size} download",
                Some(&[("size", size.to_string())]),
                None,
            ),
            None => t("Free to use", None, None),
        },
        memory.clone(),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    if options.running {
        let detail = [
            match options.size.filter(|size| !size.is_empty()) {
                Some(size) => t("About {size}", Some(&[("size", size.to_string())]), None),
                None => String::new(),
            },
            options.progress.unwrap_or("").to_string(),
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        return PcChoice {
            state: "busy",
            status: t("Downloading", None, None),
            detail: if detail.is_empty() {
                t("Keep Conrod open.", None, None)
            } else {
                detail
            },
            action: "none",
        };
    }
    if options.downloaded {
        return PcChoice {
            state: "ready",
            status: if options.on {
                t("Ready on this PC", None, None)
            } else {
                t("Downloaded, switched off", None, None)
            },
            detail: memory,
            action: "switch",
        };
    }
    if options.available == Some(false) {
        return PcChoice {
            state: "unavailable",
            status: t("Not out yet", None, None),
            detail: t("The online helper does this job for now.", None, None),
            action: "none",
        };
    }
    if let Some(failed) = options.failed.filter(|failed| !failed.is_empty()) {
        return PcChoice {
            state: "failed",
            status: t("Download failed", None, None),
            detail: failed.to_string(),
            action: "retry",
        };
    }
    PcChoice {
        state: "missing",
        status: t("Not downloaded", None, None),
        detail: size_line,
        action: "download",
    }
}

/// True for an Ollama-style host on this machine: localhost, 127.x or ::1.
pub fn is_loopback_host(host: Option<&str>) -> bool {
    let raw = host.unwrap_or("").trim().to_lowercase();
    if raw.is_empty() {
        return false;
    }
    let bare = match raw.find("://") {
        Some(index) if raw[..index].chars().all(|ch| ch.is_ascii_alphabetic()) => {
            raw[index + 3..].to_string()
        }
        _ => raw.clone(),
    };
    let name = if let Some(rest) = bare.strip_prefix('[') {
        rest.split(']').next().unwrap_or("").to_string()
    } else {
        bare.split('/')
            .next()
            .unwrap_or("")
            .split(':')
            .next()
            .unwrap_or("")
            .to_string()
    };
    name == "localhost" || name == "::1" || name == "0.0.0.0" || name.starts_with("127.")
}

/// One row of the Online helper card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlineServiceRow {
    pub key: String,
    pub name: &'static str,
    pub local: bool,
    pub cost: String,
    pub needs_key: bool,
    pub active: bool,
}

/// The Online helper card: its rows, and whether any of them is in use.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OnlineChoice {
    pub services: Vec<OnlineServiceRow>,
    pub active: bool,
}

/// The plain rows for the Online helper card: service name and its cost line,
/// with the model ids left out.
pub fn online_choice(cards: &[Card]) -> OnlineChoice {
    let services: Vec<OnlineServiceRow> = cards
        .iter()
        .filter_map(|card| {
            let def = service_def(&card.service_type)?;
            let mut picks: Vec<PickedModel<'_>> = Vec::new();
            if is_picked(Some(&card.vision_sel)) {
                picks.push(PickedModel::new(
                    &card.vision_sel,
                    card.service_type == "ollama",
                ));
            }
            if def.decisions && is_picked(Some(&card.decision_sel)) {
                picks.push(PickedModel::new(&card.decision_sel, false));
            }
            let set_up = if def.kind == "host" {
                !card.host.is_empty()
            } else {
                !card.api_key.is_empty()
            };
            let cost = if picks.is_empty() {
                t("Nothing picked yet, so no cost.", None, None)
            } else {
                cost_line(&picks)
            };
            Some(OnlineServiceRow {
                key: card.key.clone(),
                name: def.name,
                local: card.service_type == "ollama" && is_loopback_host(Some(&card.host)),
                cost,
                needs_key: !set_up,
                active: card.enabled && !picks.is_empty() && set_up,
            })
        })
        .collect();
    OnlineChoice {
        active: services.iter().any(|service| service.active),
        services,
    }
}

/// Honest download progress from the engine's real byte counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadProgress {
    pub known: bool,
    pub pct: Option<i64>,
    pub label: String,
}

/// Honest download progress. `total` of 0 (or missing) is truly unknown: an
/// indeterminate bar, never a fake percent.
pub fn download_progress(done: f64, total: f64) -> DownloadProgress {
    let gb = |bytes: f64| -> String {
        if bytes < 10.0 * VRAM_GIB {
            format!("{:.2}", bytes / VRAM_GIB)
        } else {
            format!("{:.1}", bytes / VRAM_GIB)
        }
    };
    if total <= 0.0 {
        return DownloadProgress {
            known: false,
            pct: None,
            label: t("Downloading…", None, None),
        };
    }
    let pct = ((done / total) * 100.0).round().clamp(0.0, 100.0) as i64;
    DownloadProgress {
        known: true,
        pct: Some(pct),
        label: t(
            "{done} GB of {total} GB · {percent}%",
            Some(&[
                ("done", gb(done)),
                ("total", gb(total)),
                ("percent", pct.to_string()),
            ]),
            None,
        ),
    }
}

pub const PACK_AUTO: &str = "auto";

/// The Reader packs section's heading and sub-line.
pub struct PackSection {
    pub title: &'static str,
    pub sub: &'static str,
}

pub static PACK_SECTION: PackSection = PackSection {
    title: "Reader packs",
    sub: "Each reader is trained for one kind of subject. Conrod picks one from the album's shoot type.",
};

/// The reader rows, in catalogue order, with the stock fallback removed.
pub fn reader_packs(rows: &[Value]) -> Vec<&Value> {
    rows.iter()
        .filter(|row| {
            row.get("pack").and_then(Value::as_str).is_some()
                && row.get("isStock").and_then(Value::as_bool) != Some(true)
        })
        .collect()
}

fn read_noun(word: &str) -> Option<&'static str> {
    let known = match word {
        "cars" => "cars",
        "motorcycles" => "motorcycles",
        "trucks" => "trucks",
        "buses" => "buses",
        "people" => "people",
        "faces" => "faces",
        "expressions" => "expressions",
        "pets" => "pets",
        "athletes" => "athletes",
        "ball" => "ball",
        "horse" => "horse",
        "rider" => "rider",
        "horse and rider" => "horse and rider",
        "birds" => "birds",
        "mammals" => "mammals",
        "rooms" => "rooms",
        "exteriors" => "exteriors",
        "defects" => "defects",
        "anything" => "anything",
        _ => return None,
    };
    Some(tx(known))
}

/// What a reader reads, as plain words ("cars and bikes").
pub fn pack_read_names(row: Option<&Value>) -> Vec<String> {
    let Some(Value::Array(items)) = row.and_then(|row| row.get("reads")) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(Value::as_str)
        .map(|word| match read_noun(word) {
            Some(known) => t(known, None, None),
            None => word.to_string(),
        })
        .collect()
}

/// "Reads cars, motorcycles, trucks and buses." The row's own subject nouns.
pub fn pack_reads(row: Option<&Value>) -> String {
    let names = pack_read_names(row);
    if names.is_empty() {
        String::new()
    } else {
        t(
            "Reads {names}.",
            Some(&[("names", join_names(&names))]),
            None,
        )
    }
}

/// A pack's size in one decimal of decimal GB ("2.7 GB", "640 MB").
pub fn pack_size_words(bytes: f64) -> String {
    if bytes >= 1e9 {
        format!("{:.1} GB", bytes / 1e9)
    } else {
        format!("{} MB", (bytes / 1e6).round())
    }
}

/// The published readers still missing, for Download all.
pub fn missing_packs(rows: &[Value]) -> Vec<&Value> {
    reader_packs(rows)
        .into_iter()
        .filter(|row| {
            row.get("published").and_then(Value::as_bool) != Some(false)
                && row.get("available").and_then(Value::as_bool) != Some(false)
                && row.get("downloaded").and_then(Value::as_bool) != Some(true)
        })
        .collect()
}

/// The Download all button's two parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadAllParts {
    pub size: String,
}

pub fn download_all_parts(rows: &[Value]) -> DownloadAllParts {
    let total: f64 = missing_packs(rows)
        .iter()
        .map(|row| {
            row.get("total_bytes")
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
        })
        .sum();
    DownloadAllParts {
        size: if total > 0.0 {
            pack_size_words(total)
        } else {
            String::new()
        },
    }
}

/// The size and memory line under a pack.
pub fn pack_needs_line(row: Option<&Value>, installed: bool) -> String {
    let id = row
        .and_then(|row| {
            row.get("pack")
                .and_then(Value::as_str)
                .or_else(|| row.get("id").and_then(Value::as_str))
        })
        .unwrap_or("");
    needs_line(id, row, installed)
}

/// The pack that will read right now.
pub fn active_pack_id(settings: &Settings, rows: &[Value]) -> Option<String> {
    let list = reader_packs(rows);
    let word = settings
        .get("vlm_pack")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if !word.is_empty() && word.to_lowercase() != PACK_AUTO {
        return list
            .iter()
            .find(|row| row.get("pack").and_then(Value::as_str) == Some(word.as_str()))
            .and_then(|row| row.get("pack").and_then(Value::as_str))
            .map(str::to_string);
    }
    list.into_iter()
        .find(|row| {
            row.get("pack").and_then(Value::as_str) == Some("vehicles")
                && row.get("downloaded").and_then(Value::as_bool) == Some(true)
        })
        .and_then(|row| row.get("pack").and_then(Value::as_str))
        .map(str::to_string)
}

/// One pack's plain state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackState {
    pub state: &'static str,
    pub word: String,
    pub pct: Option<i64>,
    pub detail: String,
    pub in_use: bool,
}

/// The active install the card was told about.
#[derive(Debug, Clone, Default)]
pub struct PackInstall {
    pub id: Option<String>,
    pub done: f64,
    pub total: f64,
    pub error: Option<String>,
}

/// One pack's plain state. `install` is the active download, `queue` its
/// waiting row ids.
pub fn pack_state(
    row: Option<&Value>,
    install: Option<&PackInstall>,
    queue: &[String],
    active_id: Option<&str>,
) -> PackState {
    let Some(row) = row else {
        return PackState {
            state: "unavailable",
            word: t("Not out yet", None, None),
            pct: None,
            detail: String::new(),
            in_use: false,
        };
    };
    if row.get("published").and_then(Value::as_bool) == Some(false)
        || row.get("available").and_then(Value::as_bool) == Some(false)
    {
        return PackState {
            state: "unavailable",
            word: t("Not out yet", None, None),
            pct: None,
            detail: String::new(),
            in_use: false,
        };
    }
    let id = row.get("id").and_then(Value::as_str).unwrap_or("");
    if let Some(install) = install {
        if install.id.as_deref() == Some(id) {
            if let Some(error) = install.error.as_deref().filter(|error| !error.is_empty()) {
                return PackState {
                    state: "failed",
                    word: t("Download failed", None, None),
                    pct: None,
                    detail: brief_reason(error),
                    in_use: false,
                };
            }
            let progress = download_progress(install.done, install.total);
            return PackState {
                state: "downloading",
                word: match progress.pct {
                    Some(pct) => t(
                        "Downloading {pct}%",
                        Some(&[("pct", pct.to_string())]),
                        None,
                    ),
                    None => t("Downloading", None, None),
                },
                pct: progress.pct,
                detail: progress.label,
                in_use: false,
            };
        }
    }
    if queue.iter().any(|queued| queued == id) {
        return PackState {
            state: "queued",
            word: t("Queued", None, None),
            pct: None,
            detail: String::new(),
            in_use: false,
        };
    }
    if row.get("downloaded").and_then(Value::as_bool) == Some(true) {
        let in_use = active_id
            .map(|active| row.get("pack").and_then(Value::as_str) == Some(active))
            .unwrap_or(false);
        return PackState {
            state: if in_use { "in-use" } else { "installed" },
            word: if in_use {
                t("In use", None, None)
            } else {
                t("Ready", None, None)
            },
            pct: None,
            detail: String::new(),
            in_use,
        };
    }
    PackState {
        state: "missing",
        word: t("Not downloaded", None, None),
        pct: None,
        detail: String::new(),
        in_use: false,
    }
}

/// Whether any install is running or waiting: the shared busy rule.
pub fn packs_busy(install: Option<&PackInstall>, queue: &[String]) -> bool {
    install
        .map(|install| {
            install
                .error
                .as_deref()
                .map(|error| error.is_empty())
                .unwrap_or(true)
        })
        .unwrap_or(false)
        || !queue.is_empty()
}

/// Which buttons a pack row shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PackActions {
    pub download: bool,
    pub use_pack: bool,
    pub remove: bool,
    pub retry: bool,
    pub disabled: bool,
}

pub fn pack_actions(row: Option<&Value>, state: &str, busy: bool) -> PackActions {
    let none = PackActions::default();
    if row.is_none() || matches!(state, "unavailable" | "downloading" | "queued") {
        return none;
    }
    if state == "failed" {
        return PackActions {
            retry: true,
            disabled: busy,
            ..none
        };
    }
    if state == "installed" || state == "in-use" {
        return PackActions {
            use_pack: state != "in-use",
            remove: state != "in-use",
            disabled: false,
            ..none
        };
    }
    PackActions {
        download: true,
        disabled: busy,
        ..none
    }
}

/// "Download all (2.7 GB)", or plain "Download all" when nothing is missing.
pub fn download_all_label(rows: &[Value]) -> String {
    let total: f64 = missing_packs(rows)
        .iter()
        .map(|row| {
            row.get("total_bytes")
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
        })
        .sum();
    if total > 0.0 {
        t(
            "Download all ({size})",
            Some(&[("size", pack_size_words(total))]),
            None,
        )
    } else {
        t("Download all", None, None)
    }
}

/// The row ids Download all sends, in catalogue order.
pub fn download_all_ids(rows: &[Value]) -> Vec<String> {
    missing_packs(rows)
        .iter()
        .filter_map(|row| row.get("id").and_then(Value::as_str).map(str::to_string))
        .collect()
}

/// One Reader control option.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderOption {
    pub id: String,
    pub name: String,
}

/// The Reader control's options: automatic first, then every published reader.
pub fn reader_options(rows: &[Value]) -> Vec<ReaderOption> {
    let mut out = vec![ReaderOption {
        id: PACK_AUTO.to_string(),
        name: t("Choose from the shoot type", None, None),
    }];
    out.extend(
        reader_packs(rows)
            .into_iter()
            .filter(|row| {
                row.get("published").and_then(Value::as_bool) != Some(false)
                    && row.get("available").and_then(Value::as_bool) != Some(false)
            })
            .map(|row| {
                let pack = row.get("pack").and_then(Value::as_str).unwrap_or("");
                let name = row
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.is_empty())
                    .unwrap_or(pack);
                ReaderOption {
                    id: pack.to_string(),
                    name: name.to_string(),
                }
            }),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::FIELDS;
    use serde_json::json;

    fn settings(value: Value) -> Settings {
        match value {
            Value::Object(map) => map.into_iter().collect(),
            _ => Settings::default(),
        }
    }

    fn card(service_id: &str, vision: &str, decision: &str, api_key: &str) -> Card {
        Card {
            key: service_id.to_string(),
            service_type: service_id.to_string(),
            vision_sel: vision.to_string(),
            decision_sel: decision.to_string(),
            api_key: api_key.to_string(),
            ..Card::default()
        }
    }

    fn online(rows: &[(&str, bool)]) -> Vec<OnlineHelper> {
        rows.iter()
            .map(|(service, ready)| OnlineHelper {
                service: service.to_string(),
                ready: *ready,
            })
            .collect()
    }

    fn pick(id: &str, local: bool) -> PickedModel<'_> {
        PickedModel::new(id, local)
    }

    #[test]
    fn the_card_is_exactly_seven_helpers_with_plain_names_and_real_setting_keys() {
        assert_eq!(HELPERS.len(), 7);
        assert_eq!(
            HELPERS.iter().map(|h| h.id).collect::<Vec<_>>(),
            [
                "cars-people",
                "sharpness",
                "faces",
                "plates",
                "race-numbers",
                "reads-cars",
                "moments"
            ]
        );
        for helper in HELPERS.iter() {
            assert!(!helper.title.is_empty() && !helper.desc.is_empty());
            // No visible row title leaks engine names.
            let title = helper.title.to_lowercase();
            for word in [
                "yolo", "ocr", "vlm", "model", "provider", "quant", "endpoint",
            ] {
                assert!(!title.contains(word), "{} leaks {word}", helper.id);
            }
            assert!(
                !simple_controls(helper.id).is_empty(),
                "{} has real setting keys",
                helper.id
            );
        }
        assert_eq!(
            HELPERS
                .iter()
                .filter(|h| h.capability.is_some())
                .map(|h| h.capability.unwrap())
                .collect::<Vec<_>>(),
            ["vision", "decision"]
        );
    }

    #[test]
    fn service_definitions_six_addable_services_built_in_rows_vision_only_ollama_one_local_decider()
    {
        assert_eq!(ADD_ORDER.len(), 6);
        assert_eq!(BUILTIN.models.len(), 2);
        assert!(!OLLAMA.decisions);
        assert!(!THINK_HINT.is_empty());
        assert_eq!(provider_to_type(Some("opencode-go")), Some("opencode"));
        // Built-in, not a service card.
        assert_eq!(provider_to_type(Some("in_process")), None);
        assert_eq!(
            BUILTIN.models.iter().map(|m| m.name).collect::<Vec<_>>(),
            ["Conrod Spotter", "Conrod Decider"]
        );
        assert!(!decision_models("opencode").is_empty());
        assert!(!decision_models("openrouter").is_empty());
        assert!(decision_models("ollama").is_empty());
    }

    #[test]
    fn sharing_control_one_global_value_writes_both_strategy_keys_together() {
        assert_eq!(
            SHARING.iter().map(|s| s.id).collect::<Vec<_>>(),
            ["round_robin", "least_busy", "random"]
        );
        assert_eq!(
            SHARING.iter().map(|s| s.name).collect::<Vec<_>>(),
            ["Round robin", "Least busy", "Random"]
        );
        assert_eq!(
            set_sharing(Some("least_busy")),
            SharingPatch {
                vlm_strategy: "least_busy",
                moments_strategy: "least_busy"
            }
        );
        assert_eq!(
            set_sharing(Some("random")),
            SharingPatch {
                vlm_strategy: "random",
                moments_strategy: "random"
            }
        );
        assert_eq!(
            set_sharing(Some("bogus")),
            SharingPatch {
                vlm_strategy: "round_robin",
                moments_strategy: "round_robin"
            }
        );
        assert_eq!(
            sharing_value(&settings(json!({ "vlm_strategy": "least_busy" }))),
            "least_busy"
        );
        assert_eq!(sharing_value(&settings(json!({}))), "round_robin");
        assert_eq!(
            sharing_value(&settings(json!({ "vlm_strategy": "bogus" }))),
            "round_robin"
        );
    }

    #[test]
    fn cost_line_is_estimated_per_photo_and_per_thousand_free_or_varies_honestly() {
        assert_eq!(IN_TOK, 900.0);
        assert_eq!(OUT_TOK, 250.0);
        assert_eq!(
            photo_cost("glm-5.3-flash").usd,
            Some((900.0 * 0.15 + 250.0 * 0.5) / 1e6)
        );
        assert!(photo_cost("not-a-known-model").varies);
        assert_eq!(fmt_usd(0.00026, true), "0.0003");
        assert_eq!(fmt_usd(0.26, false), "0.26");
        let line = cost_line(&[pick("glm-5.3-flash", false), pick("jev-1.13", false)]);
        assert!(line.starts_with("est. $"), "{line}");
        assert!(line.contains("per photo · $"), "{line}");
        assert!(line.ends_with("per 1,000 photos"), "{line}");
        assert_eq!(cost_line(&[]), "Nothing picked yet, so no cost.");
        assert!(cost_line(&[pick("qwen3-vl:8b", true)]).contains("Free. Runs on your own computer"));
        assert_eq!(
            cost_line(&[pick("openrouter/auto", false)]),
            "Price varies: the service picks the model for each photo."
        );
        assert_eq!(
            cost_line(&[pick("jev-1.13-free", false)]),
            "Free tier: $0 per photo."
        );
    }

    #[test]
    fn popup_data_the_model_line_lists_every_serving_model_behind_more() {
        let list = vec![
            Serving {
                id: "qwen3-vl:8b".into(),
                ready: true,
            },
            Serving {
                id: "glm-5.3-flash".into(),
                ready: true,
            },
            Serving {
                id: "gemini-4-hydrogen".into(),
                ready: false,
            },
        ];
        let line = model_line(&list);
        assert!(!line.no_model);
        assert_eq!(line.head.as_deref(), Some("qwen3-vl:8b"));
        assert_eq!(line.rest, ["glm-5.3-flash", "gemini-4-hydrogen"]);
        assert_eq!(
            line.all,
            ["qwen3-vl:8b", "glm-5.3-flash", "gemini-4-hydrogen"]
        );
        assert!(model_line(&[]).no_model);
    }

    #[test]
    fn per_card_thinking_defaults_off_and_is_persisted_as_reasoning_on_both_lists() {
        assert!(!default_thinking());
        for service_id in ADD_ORDER {
            assert!(
                !make_card(service_id, CardOptions::default()).reasoning,
                "{service_id} default"
            );
        }
        let mut a = make_card("opencode", CardOptions::default());
        let b = make_card("gemini", CardOptions::default());
        a.reasoning = true;
        // Toggling one card does not affect another.
        assert!(!b.reasoning);
        let added = add_service(
            &settings(json!({ "vlm_services": [], "moments_services": [] })),
            "opencode",
            CardOptions::default(),
        );
        assert_eq!(added.vlm_services[0]["reasoning"], json!(false));
        assert_eq!(added.moments_services[0]["reasoning"], json!(false));
        let draft = settings(Value::Object(
            [
                (
                    "vlm_services".to_string(),
                    Value::Array(added.vlm_services.clone()),
                ),
                (
                    "moments_services".to_string(),
                    Value::Array(added.moments_services.clone()),
                ),
            ]
            .into_iter()
            .collect(),
        ));
        assert!(!cards_from_draft(&draft)[0].reasoning);
        let on = patch_service(
            &draft,
            "opencode",
            ServicePatch {
                reasoning: Some(true),
                ..ServicePatch::default()
            },
        );
        assert_eq!(on.vlm_services[0]["reasoning"], json!(true));
        assert_eq!(on.moments_services[0]["reasoning"], json!(true));
        let patched = settings(Value::Object(
            [
                (
                    "vlm_services".to_string(),
                    Value::Array(on.vlm_services.clone()),
                ),
                (
                    "moments_services".to_string(),
                    Value::Array(on.moments_services.clone()),
                ),
            ]
            .into_iter()
            .collect(),
        ));
        assert!(cards_from_draft(&patched)[0].reasoning);
    }

    #[test]
    fn helper_serving_non_ai_helpers_use_bundled_models_ai_helpers_use_the_pool() {
        let mut bundled = BTreeMap::new();
        bundled.insert(
            "cars-people".to_string(),
            vec![
                Serving {
                    id: "Vehicle detector (YOLO)".into(),
                    ready: true,
                },
                Serving {
                    id: "Person detector".into(),
                    ready: true,
                },
            ],
        );
        let ctx = ServingContext {
            builtin_vision: Vec::new(),
            builtin_decisions: vec!["conrod-decider-local".into()],
            cards: vec![card("opencode", "glm-5.3-flash", "jev-1.13", "k")],
            bundled,
        };
        assert_eq!(
            serving_for("cars-people", &ctx)
                .iter()
                .map(|x| x.id.as_str())
                .collect::<Vec<_>>(),
            ["Vehicle detector (YOLO)", "Person detector"]
        );
        assert_eq!(
            serving_for("reads-cars", &ctx)
                .iter()
                .map(|x| x.id.as_str())
                .collect::<Vec<_>>(),
            ["glm-5.3-flash"]
        );
        assert_eq!(
            serving_for("moments", &ctx)
                .iter()
                .map(|x| x.id.as_str())
                .collect::<Vec<_>>(),
            ["conrod-decider-local", "jev-1.13"]
        );
    }

    const BANNED: [&str; 6] = ["not installed", "install", "model", "engine", "—", "!"];

    fn row_text(view: &HelperView) -> String {
        match &view.action {
            Some(action) => format!("{} {}", view.word, action.label),
            None => view.word.clone(),
        }
    }

    #[test]
    fn helper_view_off_is_quiet_ready_is_green_and_nothing_reads_not_installed() {
        let off = helper_view(
            "faces",
            &HelperFacts {
                on: false,
                ready: true,
                ..HelperFacts::default()
            },
        );
        assert_eq!(
            (off.word.as_str(), off.tone, off.action, off.note),
            ("Off", "quiet", None, false)
        );
        let ready = helper_view(
            "faces",
            &HelperFacts {
                on: true,
                ready: true,
                ..HelperFacts::default()
            },
        );
        assert_eq!(
            (
                ready.word.as_str(),
                ready.tone,
                ready.reason.as_str(),
                ready.note
            ),
            ("Ready", "ok", "Runs on this PC.", false)
        );
        let sharp = helper_view(
            "sharpness",
            &HelperFacts {
                on: true,
                ready: true,
                quality_pending: true,
                ..HelperFacts::default()
            },
        );
        assert_eq!(sharp.word, "Ready");
        assert!(sharp.reason.contains("tie-break check is not out yet"));
    }

    #[test]
    fn helper_view_a_missing_bundled_model_is_a_download_offer_with_its_size() {
        let missing = helper_view(
            "plates",
            &HelperFacts {
                on: true,
                install: Some(Install {
                    size: Some("45 MB".into()),
                    ..Install::default()
                }),
                ..HelperFacts::default()
            },
        );
        assert_eq!(missing.word, "");
        assert_eq!(missing.tone, "quiet");
        assert_eq!(
            missing.action,
            Some(HelperAction {
                kind: "download",
                label: "Download 45 MB".into()
            })
        );
        let bare = helper_view(
            "plates",
            &HelperFacts {
                on: true,
                install: Some(Install::default()),
                ..HelperFacts::default()
            },
        );
        assert_eq!(bare.action.unwrap().label, "Download");
        let running = helper_view(
            "plates",
            &HelperFacts {
                on: true,
                install: Some(Install {
                    running: true,
                    pct: Some(42),
                    ..Install::default()
                }),
                ..HelperFacts::default()
            },
        );
        assert_eq!(running.word, "Downloading 42%");
        assert_eq!(running.action, None);
        let failed = helper_view(
            "plates",
            &HelperFacts {
                on: true,
                install: Some(Install {
                    failed: Some("install_models: connection reset by peer".into()),
                    ..Install::default()
                }),
                ..HelperFacts::default()
            },
        );
        assert_eq!(
            (failed.word.as_str(), failed.tone, failed.reason.as_str()),
            ("Download failed", "warn", "Connection reset by peer")
        );
        assert_eq!(
            failed.action,
            Some(HelperAction {
                kind: "retry",
                label: "Try again".into()
            })
        );
    }

    #[test]
    fn helper_view_reads_subjects_says_where_it_reads_and_offers_the_one_next_step() {
        let ready = online(&[("OpenCode", true)]);
        let facts = |pc: PcState, online_rows: Vec<OnlineHelper>| HelperFacts {
            on: true,
            pc: Some(pc),
            online: online_rows,
            ..HelperFacts::default()
        };
        let ready_pc = PcState {
            state: "ready".into(),
            ..PcState::default()
        };
        assert_eq!(
            helper_view("reads-cars", &facts(ready_pc.clone(), ready.clone())).reason,
            "Reads subjects on this PC and through OpenCode."
        );
        assert_eq!(
            helper_view(
                "reads-cars",
                &facts(
                    PcState {
                        state: "missing".into(),
                        ..PcState::default()
                    },
                    ready.clone()
                )
            )
            .reason,
            "Reads subjects through OpenCode."
        );
        assert_eq!(
            helper_view("reads-cars", &facts(ready_pc, Vec::new())).reason,
            "Reads subjects on this PC."
        );
        let download = helper_view(
            "reads-cars",
            &facts(
                PcState {
                    state: "missing".into(),
                    size: Some("2.6 GB".into()),
                    ..PcState::default()
                },
                Vec::new(),
            ),
        );
        assert_eq!(
            download.action,
            Some(HelperAction {
                kind: "download",
                label: "Download 2.6 GB".into()
            })
        );
        let off = helper_view(
            "reads-cars",
            &facts(
                PcState {
                    state: "off".into(),
                    ..PcState::default()
                },
                Vec::new(),
            ),
        );
        assert_eq!(
            off.action,
            Some(HelperAction {
                kind: "use-pc",
                label: "Use this PC".into()
            })
        );
        let key = helper_view(
            "reads-cars",
            &facts(
                PcState {
                    state: "missing".into(),
                    ..PcState::default()
                },
                online(&[("Gemini", false)]),
            ),
        );
        assert_eq!(key.word, "Needs a key");
        assert_eq!(key.action.unwrap().kind, "key");
        assert!(key.reason.contains("Gemini key"));
        let only = helper_view(
            "reads-cars",
            &facts(
                PcState {
                    state: "unavailable".into(),
                    ..PcState::default()
                },
                Vec::new(),
            ),
        );
        assert_eq!(only.word, "Online only");
        assert_eq!(only.action.unwrap().label, "Add helper");
        let downloading = helper_view(
            "reads-cars",
            &facts(
                PcState {
                    state: "downloading".into(),
                    ..PcState::default()
                },
                Vec::new(),
            ),
        );
        assert_eq!(downloading.word, "Downloading");
        let failed = helper_view(
            "reads-cars",
            &facts(
                PcState {
                    state: "failed".into(),
                    error: Some(String::new()),
                    ..PcState::default()
                },
                Vec::new(),
            ),
        );
        assert_eq!(failed.tone, "warn");
    }

    #[test]
    fn helper_view_spots_moments_follows_the_engine_order_and_never_looks_broken() {
        let ready = online(&[("OpenCode", true)]);
        let facts = |judge: bool, online_rows: Vec<OnlineHelper>| HelperFacts {
            on: true,
            pc_judge: judge,
            online: online_rows,
            ..HelperFacts::default()
        };
        assert_eq!(
            helper_view("moments", &facts(true, ready.clone())).reason,
            "Judged on this PC, with OpenCode as backup."
        );
        assert_eq!(
            helper_view("moments", &facts(true, Vec::new())).reason,
            "Judged on this PC."
        );
        assert_eq!(
            helper_view("moments", &facts(false, ready.clone())).reason,
            "Judged by OpenCode."
        );
        // No moments helper anywhere: the vision model stands in, green,
        // and the row says which model, why, and what replaces it.
        let fallback = helper_view(
            "moments",
            &HelperFacts {
                on: true,
                car_reader: true,
                unreleased: true,
                ..HelperFacts::default()
            },
        );
        assert_eq!(
            (fallback.word.as_str(), fallback.tone, fallback.action),
            ("Vision stands in", "ok", None)
        );
        assert!(
            fallback
                .reason
                .contains("the vision model steps in. Its moments are unverified until a Decider takes over."),
            "{}",
            fallback.reason
        );
        assert!(fallback.reason.contains("not out yet"));
        let with_key = helper_view(
            "moments",
            &HelperFacts {
                on: true,
                car_reader: true,
                online: online(&[("OpenCode", false)]),
                ..HelperFacts::default()
            },
        );
        assert!(with_key.reason.contains("Add your OpenCode key"));
        let key = helper_view(
            "moments",
            &HelperFacts {
                on: true,
                online: online(&[("OpenCode", false)]),
                ..HelperFacts::default()
            },
        );
        assert_eq!(key.word, "Needs a key");
        assert_eq!(key.action.unwrap().label, "Add key");
        let none = helper_view(
            "moments",
            &HelperFacts {
                on: true,
                unreleased: false,
                ..HelperFacts::default()
            },
        );
        assert_eq!(
            (none.word.as_str(), none.tone, none.action),
            ("Skipped for now", "quiet", None)
        );
        assert!(!none.reason.contains("not out yet"));
    }

    #[test]
    fn helper_view_row_text_stays_plain() {
        let mut cases: Vec<(&str, HelperFacts)> = vec![
            (
                "faces",
                HelperFacts {
                    on: false,
                    ..HelperFacts::default()
                },
            ),
            (
                "faces",
                HelperFacts {
                    on: true,
                    ready: true,
                    ..HelperFacts::default()
                },
            ),
            (
                "plates",
                HelperFacts {
                    on: true,
                    install: Some(Install {
                        size: Some("9 MB".into()),
                        ..Install::default()
                    }),
                    ..HelperFacts::default()
                },
            ),
            (
                "plates",
                HelperFacts {
                    on: true,
                    install: Some(Install {
                        running: true,
                        ..Install::default()
                    }),
                    ..HelperFacts::default()
                },
            ),
            (
                "plates",
                HelperFacts {
                    on: true,
                    install: Some(Install {
                        failed: Some("x".into()),
                        ..Install::default()
                    }),
                    ..HelperFacts::default()
                },
            ),
        ];
        for state in [
            "ready",
            "off",
            "missing",
            "unavailable",
            "downloading",
            "failed",
        ] {
            cases.push((
                "reads-cars",
                HelperFacts {
                    on: true,
                    pc: Some(PcState {
                        state: state.to_string(),
                        ..PcState::default()
                    }),
                    ..HelperFacts::default()
                },
            ));
        }
        cases.push((
            "reads-cars",
            HelperFacts {
                on: true,
                pc: Some(PcState {
                    state: "missing".into(),
                    ..PcState::default()
                }),
                online: online(&[("OpenCode", false)]),
                ..HelperFacts::default()
            },
        ));
        for facts in [
            HelperFacts {
                on: true,
                pc_judge: true,
                ..HelperFacts::default()
            },
            HelperFacts {
                on: true,
                car_reader: true,
                ..HelperFacts::default()
            },
            HelperFacts {
                on: true,
                ..HelperFacts::default()
            },
            HelperFacts {
                on: true,
                online: online(&[("OpenCode", false)]),
                ..HelperFacts::default()
            },
        ] {
            cases.push(("moments", facts));
        }
        for (id, facts) in cases {
            let view = helper_view(id, &facts);
            let row = row_text(&view).to_lowercase();
            for banned in BANNED {
                assert!(!row.contains(banned), "{id}: {row} contains {banned}");
            }
            for part in [
                Some(view.word.clone()),
                view.action.as_ref().map(|a| a.label.clone()),
            ] {
                if let Some(part) = part.filter(|p| !p.is_empty()) {
                    assert!(
                        part.split_whitespace().count() <= 3,
                        "{id}: \"{part}\" is 1 to 3 words"
                    );
                }
            }
            assert!(!view.reason.contains('—') && !view.reason.contains('!'));
            assert!(!view.reason.is_empty());
            assert!(
                !view.word.is_empty() || view.action.is_some(),
                "a row always says something"
            );
        }
    }

    #[test]
    fn helper_view_video_memory_is_a_per_model_warning_with_the_real_numbers() {
        let gib = 1073741824.0;
        let vision = helper_view(
            "reads-cars",
            &HelperFacts {
                on: true,
                pc: Some(PcState {
                    state: "ready".into(),
                    ..PcState::default()
                }),
                vram: Some(VramWarn {
                    fits: Some(false),
                    bytes: Some(3.4 * gib),
                    card: Some(2.0 * gib),
                }),
                ..HelperFacts::default()
            },
        );
        assert_eq!(
            (vision.word.as_str(), vision.tone, vision.action),
            ("Needs more memory", "warn", None)
        );
        assert_eq!(vision.reason, "Needs 3.4 GB of video memory, has 2.0 GB.");
        // The reason is small text on the row, not hover only.
        assert!(vision.note);
        let decision = helper_view(
            "moments",
            &HelperFacts {
                on: true,
                pc_judge: true,
                vram: Some(VramWarn {
                    fits: Some(false),
                    bytes: Some(4.25 * gib),
                    card: Some(2.0 * gib),
                }),
                ..HelperFacts::default()
            },
        );
        assert_eq!(
            (
                decision.word.as_str(),
                decision.tone,
                decision.reason.as_str()
            ),
            (
                "Needs more memory",
                "warn",
                "Needs 4.3 GB of video memory, has 2.0 GB."
            )
        );
        // A model that fits keeps today's answer.
        let fits = helper_view(
            "reads-cars",
            &HelperFacts {
                on: true,
                pc: Some(PcState {
                    state: "ready".into(),
                    ..PcState::default()
                }),
                vram: Some(VramWarn {
                    fits: Some(true),
                    bytes: Some(3.4 * gib),
                    card: Some(12.0 * gib),
                }),
                ..HelperFacts::default()
            },
        );
        assert_eq!((fits.word.as_str(), fits.tone), ("Ready", "ok"));
        // No usable card: say that, not "0.0 GB".
        assert_eq!(
            vram_need_reason(3.4 * gib, 0.0),
            "Needs 3.4 GB of video memory, no usable graphics card."
        );
    }

    #[test]
    fn the_main_ai_card_warns_once_with_the_consequence_only_when_a_built_in_model_does_not_fit() {
        assert_eq!(vram_notice(None), None);
        assert_eq!(
            vram_notice(Some(VramFacts {
                vision_fits: Some(true),
                decision_fits: Some(true),
                card_bytes: None,
            })),
            None
        );
        let judge = vram_notice(Some(VramFacts {
            vision_fits: Some(true),
            decision_fits: Some(false),
            card_bytes: None,
        }))
        .unwrap();
        assert_eq!(
            judge.text,
            "Conrod may not be able to judge moments here, so it will use an online helper if one is set up."
        );
        let reader = vram_notice(Some(VramFacts {
            vision_fits: Some(false),
            decision_fits: Some(true),
            card_bytes: None,
        }))
        .unwrap();
        assert_eq!(
            reader.text,
            "Conrod may not read photos here, so it can use an online helper or the CPU (slower)."
        );
        let both = vram_notice(Some(VramFacts {
            vision_fits: Some(false),
            decision_fits: Some(false),
            card_bytes: None,
        }))
        .unwrap();
        assert_eq!(both.text, vram_consequence(false, false));
        assert!(both.text.contains("online helper"));
        assert!(!both.text.contains('—') && !both.text.contains('!'));
    }

    #[test]
    fn helper_facts_online_services_the_local_seat_and_brief_reasons() {
        let settings_ = settings(json!({
            "moments_services": [
                { "provider": "in_process", "model": "in_process", "enabled": true },
                { "provider": "opencode", "model": "jev-1.13", "api_key": "", "enabled": true },
            ],
        }));
        assert!(local_judge_enabled(&settings_));
        assert!(!local_judge_enabled(&settings(json!({
            "moments_services": [{ "provider": "in_process", "enabled": false }],
        }))));
        assert_eq!(
            decision_services(&settings_),
            [OnlineHelper {
                service: "OpenCode".into(),
                ready: false
            }]
        );
        assert_eq!(
            vision_services(&[
                card("opencode", "glm-5.3-flash", "none", "k"),
                Card {
                    enabled: false,
                    ..card("gemini", "gemini-4-hydrogen", "none", "k")
                },
                card("openai", "none", "none", "k"),
            ]),
            [OnlineHelper {
                service: "OpenCode".into(),
                ready: true
            }]
        );
        assert_eq!(brief_reason(""), "The download stopped. Try again.");
        assert_eq!(
            brief_reason("Not enough disk space for the model: it needs 5.8 GB free, but only 66 MB is left. Free some space and try again."),
            "Not enough disk space for the model: it needs 5.8 GB free..."
        );
        let failed = helper_view(
            "reads-cars",
            &HelperFacts {
                on: true,
                pc: Some(PcState {
                    state: "failed".into(),
                    error: Some("x: Disk full. Free some space.".into()),
                    ..PcState::default()
                }),
                ..HelperFacts::default()
            },
        );
        assert_eq!(failed.reason, "Disk full.");
        assert_eq!(failed.hover, "x: Disk full. Free some space.");
        let long = brief_reason(&"a".repeat(100));
        assert!(long.ends_with("..."));
        assert!(long.chars().count() <= 60);
        assert!(brief_reason(&"word ".repeat(30)).chars().count() <= 63);
    }

    #[test]
    fn wiring_add_patch_remove_service_rows_one_card_per_service() {
        let added = add_service(
            &settings(json!({ "vlm_services": [], "moments_services": [] })),
            "opencode",
            CardOptions::default(),
        );
        let draft = settings(Value::Object(
            [
                (
                    "vlm_services".into(),
                    Value::Array(added.vlm_services.clone()),
                ),
                (
                    "moments_services".into(),
                    Value::Array(added.moments_services.clone()),
                ),
            ]
            .into_iter()
            .collect(),
        ));
        let cards = cards_from_draft(&draft);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].service_type, "opencode");
        assert_eq!(cards[0].vision_sel, "glm-5.3-flash");
        assert_eq!(cards[0].decision_sel, "jev-1.13");
        let patched = patch_service(
            &draft,
            "opencode",
            ServicePatch {
                api_key: Some("secret"),
                enabled: Some(false),
                vision_sel: Some("glm-4.6v"),
                ..ServicePatch::default()
            },
        );
        let patched_settings = settings(Value::Object(
            [
                (
                    "vlm_services".into(),
                    Value::Array(patched.vlm_services.clone()),
                ),
                (
                    "moments_services".into(),
                    Value::Array(patched.moments_services.clone()),
                ),
            ]
            .into_iter()
            .collect(),
        ));
        let row = &cards_from_draft(&patched_settings)[0];
        assert_eq!(row.api_key, "secret");
        assert!(!row.enabled);
        assert_eq!(row.vision_sel, "glm-4.6v");
        let removed = remove_service(&patched_settings, "opencode");
        let removed_settings = settings(Value::Object(
            [
                ("vlm_services".into(), Value::Array(removed.vlm_services)),
                (
                    "moments_services".into(),
                    Value::Array(removed.moments_services),
                ),
            ]
            .into_iter()
            .collect(),
        ));
        assert_eq!(cards_from_draft(&removed_settings).len(), 0);
    }

    #[test]
    fn ollama_is_one_card_per_host_and_openrouter_decisions_render_through_decision_models() {
        let empty = settings(json!({ "vlm_services": [], "moments_services": [] }));
        let o1 = add_service(
            &empty,
            "ollama",
            CardOptions {
                id: Some("ollama-1"),
                url: Some("http://h1:11434"),
                ..CardOptions::default()
            },
        );
        let with_one = settings(Value::Object(
            [
                ("vlm_services".into(), Value::Array(o1.vlm_services.clone())),
                (
                    "moments_services".into(),
                    Value::Array(o1.moments_services.clone()),
                ),
            ]
            .into_iter()
            .collect(),
        ));
        let o2 = add_service(
            &with_one,
            "ollama",
            CardOptions {
                id: Some("ollama-2"),
                url: Some("http://h2:11434"),
                ..CardOptions::default()
            },
        );
        let with_two = settings(Value::Object(
            [
                ("vlm_services".into(), Value::Array(o2.vlm_services)),
                ("moments_services".into(), Value::Array(o2.moments_services)),
            ]
            .into_iter()
            .collect(),
        ));
        assert_eq!(cards_from_draft(&with_two).len(), 2);

        // `decision_models` enumeration (same shape) feeds the same path as OpenCode.
        let live = vec![LiveModel::new("qwen/qwen2.5-vl-72b-instruct")];
        let decision_live = vec![
            LiveModel::new("typesafe/jev-router"),
            LiveModel::new("openrouter/auto"),
        ];
        let dc = decision_candidates("openrouter", &live, &decision_live, false);
        assert!(!dc.free_text);
        assert_eq!(
            dc.models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["typesafe/jev-router", "openrouter/auto"]
        );
        // Honest free-text when nothing matches.
        assert!(decision_candidates("openrouter", &[], &[], false).free_text);
        assert_eq!(
            decision_candidates("opencode", &[], &[LiveModel::new("jev-1.13")], false).models[0].id,
            "jev-1.13"
        );
        assert_eq!(
            vision_candidates(
                "openrouter",
                &[
                    LiveModel::new("typesafe/jev-router"),
                    LiveModel::new("qwen/qwen2.5-vl-72b-instruct")
                ]
            )
            .len(),
            1
        );
    }

    fn jev_settings() -> Settings {
        settings(json!({
            "vlm_services": [{ "provider": "opencode", "model": "glm-5.3-flash", "host": "", "api_key": "oc-key", "enabled": true }],
            "moments_services": [{ "provider": "opencode", "model": "jev-1.13", "host": "", "api_key": "oc-key", "enabled": true }],
            "use_decider": false,
        }))
    }

    #[test]
    fn moments_status_a_cloud_service_active_shows_that_service_and_model() {
        // The local model is NOT installed, yet a cloud service is judging moments.
        let ms = moments_status(&jev_settings(), false);
        assert_eq!(ms.path, "cloud");
        assert_eq!(ms.service.as_deref(), Some("OpenCode"));
        assert_eq!(ms.model.as_deref(), Some("jev-1.13"));
        assert_eq!(ms.label, "jev-1.13 via OpenCode");
        assert_eq!(ms.status, "Ready");
        assert!(ms.ready);
        let line = format!("{} {}", ms.label, ms.status).to_lowercase();
        assert!(
            !line.contains("not installed")
                && !line.contains("not downloaded")
                && !line.contains("off")
        );
        // The picked decision model is read from the OpenCode service, not the local seat.
        assert!(!ms.label.contains("in_process"));
    }

    #[test]
    fn moments_status_local_only_shows_the_local_install_state() {
        let local = settings(json!({
            "use_decider": true,
            "moments_services": [{ "provider": "in_process", "model": "in_process", "host": "", "api_key": "", "enabled": true }],
            "vlm_services": [],
        }));
        let missing = moments_status(&local, false);
        assert_eq!(missing.path, "local");
        assert_eq!(missing.label, "On this PC");
        assert_eq!(missing.status, "Not downloaded");
        assert!(!missing.ready);
        let installed = moments_status(&local, true);
        assert_eq!(installed.path, "local");
        assert_eq!(installed.status, "Ready");
        assert!(installed.ready);
        assert_eq!(installed.model.as_deref(), Some("conrod-decider-local"));
    }

    #[test]
    fn moments_status_a_cloud_service_with_no_key_is_named_but_not_ready() {
        let settings_ = settings(json!({
            "moments_services": [{ "provider": "opencode", "model": "jev-1.13", "host": "", "api_key": "", "enabled": true }],
            "vlm_services": [],
        }));
        let ms = moments_status(&settings_, false);
        assert_eq!(ms.path, "cloud");
        assert_eq!(ms.label, "jev-1.13 via OpenCode");
        assert_eq!(ms.status, "Needs a key");
        assert!(!ms.ready);
    }

    #[test]
    fn moments_status_every_serving_cloud_service_is_named_first_is_the_head() {
        let settings_ = settings(json!({
            "moments_services": [
                { "provider": "opencode", "model": "jev-1.13", "host": "", "api_key": "k", "enabled": true },
                { "provider": "gemini", "model": "gemini-4-hydrogen", "host": "", "api_key": "k", "enabled": true },
            ],
            "vlm_services": [],
        }));
        let ms = moments_status(&settings_, false);
        assert_eq!(ms.label, "jev-1.13 via OpenCode");
        assert_eq!(ms.others, ["gemini-4-hydrogen via Gemini"]);
    }

    #[test]
    fn pool_and_summary_strip_follow_enabled_services_and_routing() {
        let ctx = PoolContext {
            builtin_vision: Vec::new(),
            builtin_decisions: vec!["conrod-decider-local".into()],
            routing: Some("round_robin".into()),
            cards: vec![card("opencode", "glm-5.3-flash", "none", "")],
        };
        assert_eq!(pool_count(&ctx), PoolCount { n: 2, svc: 2 });
        assert_eq!(
            summary_text(&ctx).text,
            "2 models ready across 2 services, shared round robin"
        );
        let mut empty_cards = ctx.clone();
        empty_cards.cards.clear();
        empty_cards.builtin_decisions.clear();
        assert_eq!(pool_count(&empty_cards).n, 0);
        assert!(summary_text(&PoolContext {
            builtin_vision: Vec::new(),
            builtin_decisions: Vec::new(),
            routing: Some("round_robin".into()),
            cards: Vec::new(),
        })
        .text
        .contains("No models in the pool"));
    }

    #[test]
    fn a_real_check_failure_is_surfaced_only_a_clean_reply_is_ready() {
        // A bad key resolves with { ok:false, error }.
        let bad_key = check_outcome(
            Some(&json!({ "ok": false, "error": "OpenRouter rejected the key (401)." })),
            None,
        );
        assert!(!bad_key.ready);
        assert!(bad_key.reason.contains("401"));
        // An offline host resolves with { online:false, error }.
        let offline = check_outcome(
            Some(
                &json!({ "ok": false, "online": false, "error": "Could not connect to Ollama: connection refused" }),
            ),
            None,
        );
        assert!(!offline.ready);
        assert!(offline.reason.contains("connection refused"));
        // A rejected call carries the same plain reason.
        let thrown = check_outcome(None, Some("network unreachable"));
        assert!(!thrown.ready);
        assert!(thrown.reason.contains("network unreachable"));
        let listed = check_outcome(
            Some(&json!({ "models": [], "error": "the key was rejected" })),
            None,
        );
        assert!(!listed.ready);
        // Clean replies from every check command are ready, with no reason.
        for good in [
            json!({ "ok": true, "label": "Conrod dev key" }),
            json!({ "ok": true, "online": true, "models": [{ "name": "qwen3-vl:8b" }] }),
            json!({ "models": [{ "id": "glm-5.3-flash" }] }),
        ] {
            let outcome = check_outcome(Some(&good), None);
            assert!(outcome.ready);
            assert_eq!(outcome.reason, "");
        }
    }

    #[test]
    fn built_in_rows_downloaded_is_disk_truth_on_follows_the_setting_matched_by_row_id() {
        let rows = vec![
            json!({ "id": "detector", "name": "Detector", "file": "yolo26m-960.onnx", "ready": true, "downloaded": true }),
            json!({ "id": "builtin-vision", "name": "Vision model (built-in)", "file": "Qwen3VL-8B-Instruct-Q4_K_M.gguf", "ready": false, "downloaded": false }),
            json!({ "id": "decider", "name": "Decision model", "file": "conrod-decider-2b-v4-q8_0.gguf", "ready": false, "downloaded": false, "optional": true }),
        ];
        let states: BTreeMap<&str, BuiltinRowState> =
            builtin_row_states(&rows, false, true).into_iter().collect();
        assert_eq!(
            states["conrod-spotter-2b"],
            BuiltinRowState {
                downloaded: false,
                on: false,
                available: true
            }
        );
        assert_eq!(
            states["conrod-decider-local"],
            BuiltinRowState {
                downloaded: false,
                on: false,
                available: true
            }
        );

        // The decider IS on disk but switched off: ready=false, downloaded=true.
        let installed_off: BTreeMap<&str, BuiltinRowState> = builtin_row_states(
            &[
                json!({ "id": "builtin-vision", "name": "Vision model (built-in)", "ready": true, "downloaded": true }),
                json!({ "id": "decider", "name": "Decision model", "ready": false, "downloaded": true, "optional": true }),
            ],
            false,
            true,
        )
        .into_iter()
        .collect();
        assert_eq!(
            installed_off["conrod-decider-local"],
            BuiltinRowState {
                downloaded: true,
                on: false,
                available: true
            }
        );
        assert_eq!(
            installed_off["conrod-spotter-2b"],
            BuiltinRowState {
                downloaded: true,
                on: true,
                available: true
            }
        );

        // Installed AND active: the switch is on.
        let installed_on: BTreeMap<&str, BuiltinRowState> = builtin_row_states(
            &[
                json!({ "id": "builtin-vision", "ready": true, "downloaded": true }),
                json!({ "id": "decider", "ready": true, "downloaded": true, "optional": true }),
            ],
            true,
            true,
        )
        .into_iter()
        .collect();
        assert_eq!(
            installed_on["conrod-decider-local"],
            BuiltinRowState {
                downloaded: true,
                on: true,
                available: true
            }
        );
        assert!(!builtin_row_states(&[], false, true)[0].1.downloaded);
    }

    #[test]
    fn a_cloud_vision_model_health_row_is_never_the_built_in_vision_model() {
        // Health's service row (file:'vlm', ready:true because vision is
        // disabled) must not read as an installed built-in model.
        let rows = vec![
            json!({ "id": "vlm-opencode", "name": "Vision model", "file": "vlm", "ready": true, "detail": "Disabled in settings" }),
            json!({ "id": "vlm-local", "name": "Ollama (localhost)", "file": "vlm", "ready": true }),
            json!({ "name": "Vision model", "file": "vlm", "ready": true }),
        ];
        let states: BTreeMap<&str, BuiltinRowState> =
            builtin_row_states(&rows, false, true).into_iter().collect();
        assert!(!states["conrod-spotter-2b"].downloaded);
        assert!(!states["conrod-decider-local"].downloaded);
        // With the real local row present, only IT decides the state.
        let mut with_local = rows.clone();
        with_local.push(json!({ "id": "builtin-vision", "ready": false, "downloaded": false }));
        let states: BTreeMap<&str, BuiltinRowState> = builtin_row_states(&with_local, false, true)
            .into_iter()
            .collect();
        assert!(!states["conrod-spotter-2b"].downloaded);
    }

    #[test]
    fn legacy_rows_without_ids_still_match_locally_and_unavailable_is_honest() {
        let legacy: BTreeMap<&str, BuiltinRowState> = builtin_row_states(
            &[json!({ "name": "Decision model", "file": "conrod-decider-2b-v4-q8_0.gguf", "ready": true })],
            true,
            true,
        )
        .into_iter()
        .collect();
        assert!(legacy["conrod-decider-local"].downloaded);
        // No pinned source: the row says not available, with no Download to offer.
        let na: BTreeMap<&str, BuiltinRowState> = builtin_row_states(
            &[json!({ "id": "builtin-vision", "ready": false, "downloaded": false, "available": false })],
            false,
            true,
        )
        .into_iter()
        .collect();
        assert_eq!(
            na["conrod-spotter-2b"],
            BuiltinRowState {
                downloaded: false,
                on: false,
                available: false
            }
        );
    }

    #[test]
    fn none_is_never_billed_or_counted_in_the_pool_or_cost() {
        assert!(!is_picked(Some("none")));
        assert!(!is_picked(Some("")));
        assert!(is_picked(Some("glm-5.3-flash")));
        // A stray "none" in picked is not a model.
        assert_eq!(
            cost_line(&[pick("none", false)]),
            "Nothing picked yet, so no cost."
        );
        assert_eq!(
            cost_line(&[pick("", false)]),
            "Nothing picked yet, so no cost."
        );
        assert_eq!(
            cost_line(&[pick("none", false), pick("glm-5.3-flash", false)]),
            cost_line(&[pick("glm-5.3-flash", false)])
        );
        let base = PoolContext {
            builtin_vision: Vec::new(),
            builtin_decisions: Vec::new(),
            routing: Some("round_robin".into()),
            cards: vec![card("opencode", "none", "none", "")],
        };
        assert_eq!(pool_count(&base), PoolCount { n: 0, svc: 0 });
        let mut with_pick = base.clone();
        with_pick.cards = vec![card("opencode", "glm-5.3-flash", "none", "")];
        assert_eq!(pool_count(&with_pick), PoolCount { n: 1, svc: 1 });
        let mut builtin_none = base.clone();
        builtin_none.builtin_vision = vec!["none".into()];
        assert_eq!(pool_count(&builtin_none), PoolCount { n: 0, svc: 0 });
    }

    #[test]
    fn a_download_completes_only_when_the_row_flips_to_downloaded() {
        // While the files are not verified on disk, the row stays in its Download state.
        let before = [
            json!({ "id": "builtin-vision", "ready": false, "downloaded": false }),
            json!({ "id": "decider", "ready": false, "downloaded": false }),
        ];
        let states: BTreeMap<&str, BuiltinRowState> = builtin_row_states(&before, false, true)
            .into_iter()
            .collect();
        assert!(!states["conrod-spotter-2b"].downloaded);
        assert!(!states["conrod-decider-local"].downloaded);
        // A serving "ready" without downloaded (a cloud row) still never completes it.
        let states: BTreeMap<&str, BuiltinRowState> = builtin_row_states(
            &[json!({ "id": "vlm-x", "name": "Vision model", "file": "vlm", "ready": true })],
            false,
            true,
        )
        .into_iter()
        .collect();
        assert!(!states["conrod-spotter-2b"].downloaded);
        // Once the installer verifies the hashes and the row flips, only then does the row show its switch.
        let after = [
            json!({ "id": "builtin-vision", "ready": true, "downloaded": true }),
            json!({ "id": "decider", "ready": false, "downloaded": true }),
        ];
        let states: BTreeMap<&str, BuiltinRowState> =
            builtin_row_states(&after, true, true).into_iter().collect();
        assert!(states["conrod-spotter-2b"].downloaded);
        assert!(states["conrod-decider-local"].downloaded);
    }

    #[test]
    fn download_progress_surfaces_real_totals_and_never_invents_a_percent() {
        let progress = download_progress(1_610_612_736.0, 6_186_814_624.0);
        assert!(progress.known);
        assert_eq!(progress.pct, Some(26));
        assert!(
            progress.label.contains("1.50 GB of 5.76 GB · 26%"),
            "{}",
            progress.label
        );
        assert_eq!(
            download_progress(0.0, 0.0),
            DownloadProgress {
                known: false,
                pct: None,
                label: "Downloading…".into()
            }
        );
        assert!(!download_progress(50.0, 0.0).known);
        assert_eq!(
            download_progress(6_186_814_624.0, 6_186_814_624.0).pct,
            Some(100)
        );
        // Over-read (resume accounting) clamps, never exceeds 100.
        assert_eq!(download_progress(7e9, 6_186_814_624.0).pct, Some(100));
    }

    #[test]
    fn built_in_vision_toggle_writes_provider_builtin_without_creating_an_external_card() {
        let base = settings(json!({
            "vlm_services": [{ "id": "vlm-1", "provider": "ollama", "model": "qwen3-vl:8b", "host": "http://127.0.0.1:11434", "enabled": false }],
        }));
        assert!(!builtin_vision_enabled(&base));

        let on_list = set_builtin_vision(&base, true);
        assert_eq!(on_list.len(), 2);
        assert_eq!(on_list[1]["provider"], json!("builtin"));
        assert_eq!(on_list[1]["enabled"], json!(true));
        let on_settings = settings(Value::Object(
            [("vlm_services".into(), Value::Array(on_list.clone()))]
                .into_iter()
                .collect(),
        ));
        assert!(builtin_vision_enabled(&on_settings));
        // External cards exclude provider:'builtin' (it lives on the Built-in card).
        assert_eq!(cards_from_draft(&on_settings).len(), 1);

        let off_list = set_builtin_vision(&on_settings, false);
        let off_settings = settings(Value::Object(
            [("vlm_services".into(), Value::Array(off_list))]
                .into_iter()
                .collect(),
        ));
        assert!(!builtin_vision_enabled(&off_settings));

        let rows = [json!({ "id": "builtin-vision", "ready": true, "downloaded": true })];
        let off: BTreeMap<&str, BuiltinRowState> = builtin_row_states(&rows, false, false)
            .into_iter()
            .collect();
        assert!(!off["conrod-spotter-2b"].on);
        let on: BTreeMap<&str, BuiltinRowState> =
            builtin_row_states(&rows, false, true).into_iter().collect();
        assert!(on["conrod-spotter-2b"].on);
    }

    #[test]
    fn the_two_plain_choices_are_named_in_photographer_words() {
        assert_eq!(PC_CHOICE.title, "On this PC");
        assert_eq!(ONLINE_CHOICE.title, "Other helper");
        assert!(PC_CHOICE.cost.contains("Free"));
        assert!(PC_CHOICE.cost.contains("Nothing leaves your computer"));
        assert!(ONLINE_CHOICE.cost.contains("Paid per photo"));
        for text in [PC_CHOICE.cost, ONLINE_CHOICE.cost] {
            let lower = text.to_lowercase();
            for word in [
                "model",
                "provider",
                "quant",
                "vram",
                "pipeline",
                "inference",
                "tokens",
            ] {
                assert!(!lower.contains(word), "{text} names {word}");
            }
        }
    }

    #[test]
    fn which_choice_is_active_pc_online_both_none_with_one_plain_line() {
        assert_eq!(choice_state(true, false), "pc");
        assert_eq!(choice_state(false, true), "online");
        assert_eq!(choice_state(true, true), "both");
        assert_eq!(choice_state(false, false), "none");
        assert_eq!(
            ["pc", "online", "both", "none"]
                .iter()
                .map(|state| choice_line(state, false, &[]))
                .collect::<Vec<_>>(),
            [
                "Photos are read on this PC.",
                "Photos are read by your online helper.",
                "Photos are read on this PC and by your online helper.",
                "Nothing is set up yet. Download a helper or add a service.",
            ]
        );
        for state in ["pc", "online", "both", "none"] {
            let line = choice_line(state, false, &[]).to_lowercase();
            for word in ["model", "provider", "quant", "round robin"] {
                assert!(!line.contains(word));
            }
        }
        // Installed but switched off is not "nothing is set up".
        assert_eq!(
            choice_line("none", true, &[]),
            "The helper on this PC is downloaded but switched off."
        );
        assert_eq!(
            choice_line("none", false, &[]),
            "Nothing is set up yet. Download a helper or add a service."
        );
        // The summary names the actual source, and never calls a loopback service online.
        assert_eq!(
            choice_line(
                "online",
                false,
                &[ActiveHelper {
                    name: "Local Ollama".into(),
                    local: true
                }]
            ),
            "Photos are read by Local Ollama on this PC."
        );
        assert_eq!(
            choice_line(
                "online",
                false,
                &[ActiveHelper {
                    name: "OpenCode".into(),
                    local: false
                }]
            ),
            "Photos are read by OpenCode."
        );
        assert_eq!(
            choice_line(
                "both",
                false,
                &[ActiveHelper {
                    name: "Local Ollama".into(),
                    local: true
                }]
            ),
            "Photos are read on this PC and by Local Ollama."
        );
    }

    #[test]
    fn plain_download_size_rounds_the_way_the_card_says_it() {
        assert_eq!(plain_size(2_653_821_304.0), "2.6 GB");
        assert_eq!(plain_size(5_866_161_155.0), "5.8 GB");
        assert_eq!(plain_size(430_000_000.0), "430 MB");
        assert_eq!(plain_size(0.0), "0 MB");
    }

    #[test]
    fn the_on_this_pc_card_shows_one_plain_state_and_one_action() {
        // Nothing installed: the size and a Download.
        assert_eq!(
            pc_choice(PcChoiceOptions {
                size: Some("2.6 GB"),
                ..PcChoiceOptions::default()
            }),
            PcChoice {
                state: "missing",
                status: "Not downloaded".into(),
                detail: "About 2.6 GB download".into(),
                action: "download",
            }
        );
        // Running: no second Download, real size, no invented percent here.
        let running = pc_choice(PcChoiceOptions {
            running: true,
            size: Some("2.6 GB"),
            ..PcChoiceOptions::default()
        });
        assert_eq!(running.state, "busy");
        assert_eq!(running.action, "none");
        // Real byte progress replaces the size line while it runs.
        assert_eq!(
            pc_choice(PcChoiceOptions {
                running: true,
                progress: Some("1.50 GB of 2.47 GB · 61%"),
                ..PcChoiceOptions::default()
            })
            .detail,
            "1.50 GB of 2.47 GB · 61%"
        );
        // The size stays visible next to the running percentage.
        assert_eq!(
            pc_choice(PcChoiceOptions {
                running: true,
                size: Some("2.6 GB"),
                progress: Some("12% downloaded"),
                ..PcChoiceOptions::default()
            })
            .detail,
            "About 2.6 GB · 12% downloaded"
        );
        // Installed: the switch, and it says when it is switched off.
        assert_eq!(
            pc_choice(PcChoiceOptions {
                downloaded: true,
                on: true,
                ..PcChoiceOptions::default()
            })
            .status,
            "Ready on this PC"
        );
        assert_eq!(
            pc_choice(PcChoiceOptions {
                downloaded: true,
                on: false,
                ..PcChoiceOptions::default()
            })
            .status,
            "Downloaded, switched off"
        );
        assert_eq!(
            pc_choice(PcChoiceOptions {
                downloaded: true,
                on: true,
                ..PcChoiceOptions::default()
            })
            .action,
            "switch"
        );
        // The old local decision model is not offered by the default view.
        assert_eq!(
            pc_choice(PcChoiceOptions {
                available: Some(false),
                ..PcChoiceOptions::default()
            })
            .action,
            "none"
        );
        assert_eq!(
            pc_choice(PcChoiceOptions {
                available: Some(false),
                ..PcChoiceOptions::default()
            })
            .status,
            "Not out yet"
        );
        // A failed install keeps the engine's plain reason and offers Retry.
        let failed = pc_choice(PcChoiceOptions {
            failed: Some("Not enough disk space."),
            ..PcChoiceOptions::default()
        });
        assert_eq!(failed.action, "retry");
        assert_eq!(failed.detail, "Not enough disk space.");
        for view in [
            pc_choice(PcChoiceOptions {
                size: Some("2.6 GB"),
                ..PcChoiceOptions::default()
            }),
            pc_choice(PcChoiceOptions {
                downloaded: true,
                ..PcChoiceOptions::default()
            }),
            pc_choice(PcChoiceOptions {
                available: Some(false),
                ..PcChoiceOptions::default()
            }),
        ] {
            let line = format!("{} {}", view.status, view.detail).to_lowercase();
            for word in ["model", "gguf", "vram", "provider"] {
                assert!(!line.contains(word));
            }
        }
    }

    #[test]
    fn the_online_helper_card_lists_services_by_name_with_the_existing_cost_line() {
        let one = online_choice(&[card("opencode", "glm-5.3-flash", "jev-1.13", "k")]);
        assert!(one.active);
        assert_eq!(one.services.len(), 1);
        assert_eq!(one.services[0].name, "OpenCode");
        assert!(one.services[0].cost.contains("per 1,000 photos"));
        assert!(!one.services[0].needs_key);
        let line = format!("{} {}", one.services[0].name, one.services[0].cost);
        assert!(!line.contains("glm") && !line.contains("jev") && !line.contains("model id"));

        // No key: named, but not in use, and the card can say it needs one.
        let no_key = online_choice(&[card("gemini", "gemini-4-hydrogen", "none", "")]);
        assert!(!no_key.active);
        assert!(no_key.services[0].needs_key);

        // A switched-off card never counts as in use.
        let mut off_card = card("opencode", "glm-5.3-flash", "none", "k");
        off_card.enabled = false;
        assert!(!online_choice(&[off_card]).active);

        // An Ollama host needs a host, not a key.
        let mut host_card = card("ollama", "qwen3-vl:8b", "none", "");
        host_card.host = "http://h:11434".into();
        let host = online_choice(&[host_card]);
        assert!(host.active);
        assert!(host.services[0].cost.contains("Free"));
        // A host elsewhere is not this PC.
        assert!(!host.services[0].local);
        let mut local_card = card("ollama", "qwen3-vl:8b", "none", "");
        local_card.host = "http://localhost:11434".into();
        let local = online_choice(&[local_card]);
        assert!(local.services[0].local);
        assert!(is_loopback_host(Some("http://127.0.0.1:11434")));
        assert!(!is_loopback_host(Some("http://192.168.1.5:11434")));

        // Nothing set up: no rows, no active helper, and no invented cost.
        assert_eq!(
            online_choice(&[]),
            OnlineChoice {
                services: Vec::new(),
                active: false
            }
        );
    }

    #[test]
    fn the_built_in_card_never_names_the_old_teacher_model_and_offers_no_precision_choice() {
        let mut seen: Vec<String> = Vec::new();
        for helper in HELPERS.iter() {
            seen.push(helper.title.to_string());
            seen.push(helper.desc.to_string());
        }
        for model in BUILTIN.models.iter() {
            seen.push(model.name.to_string());
        }
        for def in SERVICE_TYPES.iter() {
            seen.push(def.name.to_string());
            seen.push(def.note.to_string());
        }
        for service_id in ADD_ORDER {
            seen.push(add_desc(service_id).to_string());
        }
        for field in FIELDS.iter() {
            seen.push(field.label.to_string());
            if let Some(hint) = field.hint {
                seen.push(hint.to_string());
            }
        }
        assert!(seen.len() > 10);
        for text in seen {
            let lower = text.to_lowercase();
            for banned in [
                "pplx",
                "perplexity",
                "teacher",
                "int8",
                "int4",
                "8-bit",
                "4-bit",
                "fast (2b)",
            ] {
                assert!(!lower.contains(banned), "{text} names {banned}");
            }
        }
        let decider = BUILTIN
            .models
            .iter()
            .find(|m| m.role == "decisions")
            .unwrap();
        assert_eq!(decider.name, "Conrod Decider");
        // The size comes from the engine row or the built-in facts, never a hand-typed string.
        assert_eq!(decider.dl, None);
        assert!(local_model_facts("conrod-decider-local").unwrap().0 > 2.9e9);
    }

    #[test]
    fn both_local_models_say_their_size_the_same_plain_way() {
        assert_eq!(
            needs_line("conrod-spotter-2b", None, false),
            "About 2.7 GB download · needs about 3.5 GB of video memory"
        );
        assert_eq!(
            needs_line("conrod-decider-local", None, false),
            "About 3.0 GB download · needs about 4.3 GB of video memory"
        );
        // Once installed the download half goes; the memory half stays.
        assert_eq!(
            needs_line("conrod-spotter-2b", None, true),
            "Needs about 3.5 GB of video memory"
        );
        assert_eq!(
            needs_line("conrod-decider-local", None, true),
            "Needs about 4.3 GB of video memory"
        );
        // The engine's own figures win over the built-in ones.
        let gib = 1073741824.0;
        assert_eq!(
            needs_line(
                "conrod-decider-local",
                Some(&json!({ "total_bytes": 1_500_000_000.0, "vramBytes": 5.01 * gib })),
                false
            ),
            "About 1.5 GB download · needs about 5.1 GB of video memory"
        );
        assert_eq!(
            local_model_needs(
                "conrod-decider-local",
                Some(&json!({ "total_bytes": 0, "vramBytes": 0 }))
            ),
            local_model_facts("conrod-decider-local").unwrap()
        );
        // Rounded up to one decimal, never down; an exact figure stays exact.
        assert_eq!(vram_words(4.25 * gib), "4.3 GB");
        assert_eq!(vram_words(3.5 * gib), "3.5 GB");
        assert_eq!(vram_words(3.4 * gib), "3.4 GB");
        for line in [
            needs_line("conrod-spotter-2b", None, false),
            needs_line("conrod-decider-local", None, false),
            needs_line("conrod-decider-local", None, true),
        ] {
            let lower = line.to_lowercase();
            for banned in ["q8", "quant", "int8", "int4", "gguf", "vram", "bit"] {
                assert!(!lower.contains(banned), "{line} names {banned}");
            }
        }
    }

    #[test]
    fn the_plain_card_and_the_memory_warning_carry_the_same_figures() {
        let missing = pc_choice(PcChoiceOptions {
            size: Some("2.7 GB"),
            vram: Some(vram_words(local_model_facts("conrod-spotter-2b").unwrap().1).as_str()),
            ..PcChoiceOptions::default()
        });
        assert_eq!(
            missing.detail,
            "About 2.7 GB download · needs about 3.5 GB of video memory"
        );
        assert_eq!(
            pc_choice(PcChoiceOptions {
                downloaded: true,
                on: true,
                vram: Some("3.5 GB"),
                ..PcChoiceOptions::default()
            })
            .detail,
            "needs about 3.5 GB of video memory"
        );
        // No figure, no claim.
        assert_eq!(
            pc_choice(PcChoiceOptions {
                size: Some("2.7 GB"),
                ..PcChoiceOptions::default()
            })
            .detail,
            "About 2.7 GB download"
        );
        let gib = 1073741824.0;
        let both = vram_notice(Some(VramFacts {
            vision_fits: Some(false),
            decision_fits: Some(false),
            card_bytes: Some(2.0 * gib),
        }))
        .unwrap();
        assert_eq!(
            both.detail,
            "The photo helper needs about 3.5 GB of video memory; this PC has 2.0 GB. The moment judge needs about 4.3 GB of video memory; this PC has 2.0 GB."
        );
        assert_eq!(
            vram_notice(Some(VramFacts {
                vision_fits: Some(true),
                decision_fits: Some(false),
                card_bytes: Some(0.0),
            }))
            .unwrap()
            .detail,
            "The moment judge needs about 4.3 GB of video memory; this PC has no usable graphics card."
        );
    }
}
