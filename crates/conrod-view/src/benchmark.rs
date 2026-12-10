//! The Benchmark page's own rules: the sample truth, the model picks, the
//! run gate, the result cells and the payloads the bridge takes. React's
//! `frontend/src/screens/Benchmark.tsx` is the reference and every function
//! cites the lines it ports; the Slint page only draws these answers.
//!
//! There is no engine in this module. It reads the `bench_pick` and
//! `bench_run` payloads, keeps the truth the way React's `conrod.bench.truth`
//! record did, and says which control is enabled. The score itself is the
//! engine's (`bench_run`), never recomputed here.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::engine_text::engine_text_str;
use crate::i18n::t;

/// The four truth fields, in the card's and the table's order
/// (`Benchmark.tsx:19`).
pub const FIELDS: [&str; 4] = ["make", "model", "colour", "number"];

/// One picked photo (`Benchmark.tsx:8`): `BenchItem`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BenchItem {
    pub image_id: i64,
    pub path: String,
    pub thumb: String,
    pub sharp: bool,
}

impl BenchItem {
    /// A `bench_pick` row. Thumbnails are an asset URL in React; the native
    /// window asks the image services by id and keeps the URL only as data.
    pub fn from_json(value: &Value) -> BenchItem {
        BenchItem {
            image_id: value
                .get("imageId")
                .and_then(Value::as_i64)
                .unwrap_or_default(),
            path: text(value, "path"),
            thumb: text(value, "thumb"),
            sharp: value.get("sharp").and_then(Value::as_bool).unwrap_or(false),
        }
    }
}

/// `bench_pick`'s reply as the page's picks (`Benchmark.tsx:90-95`). A null
/// reply is no picks, exactly the browser mock's default.
pub fn items_from_json(value: &Value) -> Vec<BenchItem> {
    value
        .as_array()
        .map(|items| items.iter().map(BenchItem::from_json).collect())
        .unwrap_or_default()
}

/// One image's marked truth (`Benchmark.tsx:9`): every field optional, empty
/// where React held `undefined`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Truth {
    pub make: String,
    pub model: String,
    pub colour: String,
    pub number: String,
}

impl Truth {
    pub fn from_json(value: &Value) -> Truth {
        Truth {
            make: text(value, "make"),
            model: text(value, "model"),
            colour: text(value, "colour"),
            number: text(value, "number"),
        }
    }

    pub fn to_json(&self) -> Value {
        let mut map = Map::new();
        for field in FIELDS {
            map.insert(
                field.to_string(),
                Value::String(self.get(field).to_string()),
            );
        }
        Value::Object(map)
    }

    /// One field by its React key; an unknown key reads empty.
    pub fn get(&self, field: &str) -> &str {
        match field {
            "make" => &self.make,
            "model" => &self.model,
            "colour" => &self.colour,
            "number" => &self.number,
            _ => "",
        }
    }

    /// One field by its React key; an unknown key is ignored.
    pub fn set(&mut self, field: &str, value: impl Into<String>) {
        let slot = match field {
            "make" => &mut self.make,
            "model" => &mut self.model,
            "colour" => &mut self.colour,
            "number" => &mut self.number,
            _ => return,
        };
        *slot = value.into();
    }

    /// Whether any field has words once trimmed: React's `hasTruth` test for
    /// one image (`Benchmark.tsx:134`).
    pub fn is_filled(&self) -> bool {
        FIELDS
            .iter()
            .any(|field| !self.get(field).trim().is_empty())
    }
}

/// The truth record React kept in `localStorage` under
/// [`TRUTH_KEY`] (`Benchmark.tsx:15,17-30`): image path to its fields.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TruthStore {
    entries: BTreeMap<String, Truth>,
}

/// The storage key React used, kept so the port reads the same record when
/// it moves to `ui-prefs.json` (the L50 doc's gap).
pub const TRUTH_KEY: &str = "conrod.bench.truth";

impl TruthStore {
    /// Read the JSON React's `loadTruth` parsed, or nothing for a malformed
    /// record (`Benchmark.tsx:17-21`).
    pub fn from_json(raw: Option<&str>) -> TruthStore {
        let Some(raw) = raw.filter(|raw| !raw.trim().is_empty()) else {
            return TruthStore::default();
        };
        let Ok(Value::Object(entries)) = serde_json::from_str::<Value>(raw) else {
            return TruthStore::default();
        };
        TruthStore {
            entries: entries
                .iter()
                .map(|(path, value)| (path.clone(), Truth::from_json(value)))
                .collect(),
        }
    }

    /// The record React wrote with `JSON.stringify` (`Benchmark.tsx:22-24`).
    pub fn to_json(&self) -> String {
        let mut map = Map::new();
        for (path, truth) in &self.entries {
            map.insert(path.clone(), truth.to_json());
        }
        Value::Object(map).to_string()
    }

    /// One image's truth, empty when it has never been marked. React's
    /// `truth[it.path] || {}` (`Benchmark.tsx:134,241`).
    pub fn get(&self, path: &str) -> Truth {
        self.entries.get(path).cloned().unwrap_or_default()
    }

    /// Keep one image's truth (`Benchmark.tsx:123-127`).
    pub fn set(&mut self, path: &str, truth: Truth) {
        self.entries.insert(path.to_string(), truth);
    }

    /// Write one field, as `setField` did (`Benchmark.tsx:122-127`).
    pub fn set_field(&mut self, path: &str, field: &str, value: &str) {
        let mut truth = self.get(path);
        truth.set(field, value);
        self.set(path, truth);
    }

    /// Whether the record holds no image at all: the page leaves the pref
    /// empty rather than writing a new `{}` on every launch.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Whether any picked image has any truth (`Benchmark.tsx:134`).
    pub fn has_truth(&self, items: &[BenchItem]) -> bool {
        items.iter().any(|item| self.get(&item.path).is_filled())
    }
}

/// One model the person ticked (`Benchmark.tsx:10`): the server and the model
/// name on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSpec {
    pub service_id: String,
    pub model: String,
}

impl ModelSpec {
    pub fn new(service_id: impl Into<String>, model: impl Into<String>) -> ModelSpec {
        ModelSpec {
            service_id: service_id.into(),
            model: model.into(),
        }
    }
}

/// One enabled vision service from `settings.vlm_services`
/// (`Benchmark.tsx:22-25,37-71`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VlmService {
    pub id: String,
    pub provider: String,
    pub model: String,
    pub host: String,
    pub enabled: bool,
}

/// The enabled services in settings order (`Benchmark.tsx:86-87`).
pub fn enabled_services(settings: &Value) -> Vec<VlmService> {
    let Some(list) = settings.get("vlm_services").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter(|entry| {
            entry
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        })
        .map(|entry| VlmService {
            id: text(entry, "id"),
            provider: text(entry, "provider"),
            model: text(entry, "model"),
            host: text(entry, "host"),
            enabled: true,
        })
        .collect()
}

/// A group's heading: `{provider} · {host without scheme}` for a server, or
/// `{provider} · {model}` for a cloud model (`Benchmark.tsx:61`).
pub fn group_title(service: &VlmService) -> String {
    let place = if service.host.is_empty() {
        service.model.as_str()
    } else {
        strip_scheme(&service.host)
    };
    format!("{} · {}", service.provider, place)
}

/// `host.replace(/^https?:\/\//, '')` (`Benchmark.tsx:61`).
pub fn strip_scheme(host: &str) -> &str {
    host.strip_prefix("https://")
        .or_else(|| host.strip_prefix("http://"))
        .unwrap_or(host)
}

/// The names of the server's vision models (`Benchmark.tsx:47`): an Ollama
/// reply's installed models, vision only.
pub fn vision_models(reply: &Value) -> Vec<String> {
    reply
        .get("models")
        .and_then(Value::as_array)
        .map(|models| {
            models
                .iter()
                .filter(|model| {
                    model
                        .get("vision")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                })
                .map(|model| text(model, "name"))
                .collect()
        })
        .unwrap_or_default()
}

/// The models a service group offers before the server is asked: a cloud
/// service's one configured model, none for Ollama (`Benchmark.tsx:43`).
pub fn initial_models(service: &VlmService) -> Vec<String> {
    if service.provider == "ollama" {
        Vec::new()
    } else {
        vec![service.model.clone()]
    }
}

/// Whether a model is ticked (`Benchmark.tsx:66-68`).
pub fn model_selected(selected: &[ModelSpec], service_id: &str, model: &str) -> bool {
    selected
        .iter()
        .any(|spec| spec.service_id == service_id && spec.model == model)
}

/// Add or remove one model, React's `toggleModel` (`Benchmark.tsx:129-133`).
pub fn toggle_model(selected: &mut Vec<ModelSpec>, spec: ModelSpec) {
    if let Some(at) = selected
        .iter()
        .position(|picked| picked.service_id == spec.service_id && picked.model == spec.model)
    {
        selected.remove(at);
    } else {
        selected.push(spec);
    }
}

/// Whether the run button takes a hand (`Benchmark.tsx:135`):
/// `selected.length > 0 && hasTruth && items.length > 0 && !running`.
pub fn can_run(selected: usize, items: usize, has_truth: bool, running: bool) -> bool {
    selected > 0 && has_truth && items > 0 && !running
}

/// `Set the blanks from the model's answer, keeping what is already typed`
/// (`Benchmark.tsx:108-118`): a field with words stays, an empty one takes
/// the answer trimmed of nothing.
pub fn fill_blanks(current: &Truth, got: &Truth) -> Truth {
    let mut filled = Truth::default();
    for field in FIELDS {
        let mine = current.get(field).trim();
        let value = if !mine.is_empty() {
            current.get(field).to_string()
        } else {
            got.get(field).to_string()
        };
        filled.set(field, value);
    }
    filled
}

/// One row of `bench_pick`, with a repeat dropped: the repick's "first unused"
/// find (`Benchmark.tsx:99-105`).
pub fn unused_pick(candidates: &[BenchItem], items: &[BenchItem]) -> Option<BenchItem> {
    candidates
        .iter()
        .find(|candidate| !items.iter().any(|item| item.image_id == candidate.image_id))
        .cloned()
}

/// The file's name, React's `path.split(/[\\/]/).pop()`
/// (`Benchmark.tsx:242`).
pub fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

/// One answer for one image (`Benchmark.tsx:11`): the four fields, or the
/// engine's error words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Fields(Truth),
    Error(String),
}

impl Answer {
    pub fn from_json(value: &Value) -> Answer {
        match value {
            Value::String(reason) => Answer::Error(reason.clone()),
            Value::Object(_) => Answer::Fields(Truth::from_json(value)),
            _ => Answer::Error(String::new()),
        }
    }
}

/// React's `isAnswer` (`Benchmark.tsx:27-29`).
pub fn is_answer(value: &Answer) -> bool {
    matches!(value, Answer::Fields(_))
}

/// One model's run (`Benchmark.tsx:12-15`): `ResultRow`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultRow {
    pub service_id: String,
    pub provider: String,
    pub model: String,
    pub score: f64,
    pub sharp_score: f64,
    pub blurry_score: f64,
    pub avg_secs: f64,
    pub errors: i64,
    pub answers: Vec<Answer>,
}

impl ResultRow {
    pub fn from_json(value: &Value) -> ResultRow {
        let number = |key: &str| value.get(key).and_then(Value::as_f64).unwrap_or(0.0);
        ResultRow {
            service_id: text(value, "serviceId"),
            provider: text(value, "provider"),
            model: text(value, "model"),
            score: number("score"),
            sharp_score: number("sharpScore"),
            blurry_score: number("blurryScore"),
            avg_secs: number("avgSecs"),
            errors: value.get("errors").and_then(Value::as_i64).unwrap_or(0),
            answers: value
                .get("answers")
                .and_then(Value::as_array)
                .map(|answers| answers.iter().map(Answer::from_json).collect())
                .unwrap_or_default(),
        }
    }

    /// `{provider}/{model}` (`Benchmark.tsx:231`).
    pub fn provider_model(&self) -> String {
        format!("{}/{}", self.provider, self.model)
    }
}

/// `bench_run`'s reply as rows (`Benchmark.tsx:143-148`). A null reply is no
/// run, exactly the browser mock's default.
pub fn rows_from_json(value: &Value) -> Vec<ResultRow> {
    value
        .as_array()
        .map(|rows| rows.iter().map(ResultRow::from_json).collect())
        .unwrap_or_default()
}

/// The results table's score cell: `Math.round(score * 100)%`
/// (`Benchmark.tsx:231`).
pub fn score_text(score: f64) -> String {
    format!("{}%", (score * 100.0).round() as i64)
}

/// The results table's seconds cell: `avgSecs.toFixed(1)`
/// (`Benchmark.tsx:232`). Rust's formatter and JavaScript's `toFixed` agree
/// on every value except an exact tie, where Rust rounds to even (12.25 is
/// "12.2") and JavaScript rounds up ("12.3"). A one-decimal tie is exactly an
/// odd multiple of a quarter, and a quarter is a power of two, so the test
/// `secs * 4` is exact.
pub fn secs_text(secs: f64) -> String {
    let quarters = secs * 4.0;
    let exact_tie = secs >= 0.0 && quarters.fract() == 0.0 && (quarters as i64) % 2 != 0;
    if exact_tie {
        format!("{:.1}", (secs * 10.0 + 0.5).floor() / 10.0)
    } else {
        format!("{secs:.1}")
    }
}

/// One answer cell (`Benchmark.tsx:247-251`): the field's words, empty is
/// the dash React draws, and an error rope repeats for every field.
pub fn answer_text(answer: &Answer, field: &str) -> String {
    match answer {
        Answer::Fields(fields) => fields.get(field).to_string(),
        Answer::Error(reason) => t(
            "error: {reason}",
            Some(&[("reason", engine_text_str(reason))]),
            None,
        ),
    }
}

/// Whether the cell is wrong and should be red (`Benchmark.tsx:248-250`):
/// only a field answer that has truth to compare against, and then only when
/// the trimmed, lower-cased words differ.
pub fn answer_mismatch(answer: &Answer, want: &Truth, field: &str) -> bool {
    let Answer::Fields(got) = answer else {
        return false;
    };
    let wanted = want.get(field).trim();
    if wanted.is_empty() {
        return false;
    }
    got.get(field).trim().to_lowercase() != wanted.to_lowercase()
}

/// `bench_run`'s `items`: `{path, sharp, truth}` with the marked truth
/// (`Benchmark.tsx:144-147`).
pub fn run_items(items: &[BenchItem], truth: &TruthStore) -> Value {
    Value::Array(
        items
            .iter()
            .map(|item| {
                let mut map = Map::new();
                map.insert("path".to_string(), Value::String(item.path.clone()));
                map.insert("sharp".to_string(), Value::Bool(item.sharp));
                map.insert("truth".to_string(), truth.get(&item.path).to_json());
                Value::Object(map)
            })
            .collect(),
    )
}

/// `bench_run`'s `models`: the ticked specs (`Benchmark.tsx:146`).
pub fn run_models(selected: &[ModelSpec]) -> Value {
    Value::Array(
        selected
            .iter()
            .map(|spec| {
                let mut map = Map::new();
                map.insert(
                    "service_id".to_string(),
                    Value::String(spec.service_id.clone()),
                );
                map.insert("model".to_string(), Value::String(spec.model.clone()));
                Value::Object(map)
            })
            .collect(),
    )
}

/// The progress bar's fraction: `value / max`, with React's `total || 1`
/// floor and a done count that never runs past the bar
/// (`Benchmark.tsx:208-209`).
pub fn progress_fraction(done: i64, total: i64) -> f32 {
    let total = if total <= 0 { 1 } else { total };
    (done.max(0) as f32 / total as f32).clamp(0.0, 1.0)
}

/// The progress line's words: the task's engine detail through
/// [`engine_text_str`], or `Starting…` while it has none
/// (`Benchmark.tsx:209`).
pub fn progress_text(detail: &str) -> String {
    let words = engine_text_str(detail);
    if words.is_empty() {
        t("Starting…", None, None)
    } else {
        words
    }
}

/// The pick button's words (`Benchmark.tsx:169`).
pub fn pick_label(items: usize, picking: bool) -> String {
    if picking {
        t("Picking…", None, None)
    } else if items > 0 {
        t("Repick", None, None)
    } else {
        t("Pick images", None, None)
    }
}

/// The run button's words (`Benchmark.tsx:205`).
pub fn run_label(running: bool) -> String {
    if running {
        t("Running…", None, None)
    } else {
        t("Run benchmark", None, None)
    }
}

/// The error toast when `bench_pick` found only photos already picked
/// (`Benchmark.tsx:102`).
pub fn no_other_photo_toast() -> String {
    t("No other photo found, try again", None, None)
}

/// The toast a finished run shows (`Benchmark.tsx:149`).
pub fn complete_toast() -> String {
    t("Benchmark complete", None, None)
}

/// The empty group's words when a server has no vision model
/// (`Benchmark.tsx:67`).
pub fn no_vision_models() -> String {
    t("No vision models found on this server", None, None)
}

/// The page's words when no vision provider is enabled
/// (`Benchmark.tsx:192`).
pub fn no_vision_providers() -> String {
    t("No vision providers enabled above", None, None)
}

/// A JSON string field, empty when absent.
fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn item(id: i64, path: &str) -> BenchItem {
        BenchItem {
            image_id: id,
            path: path.to_string(),
            thumb: String::new(),
            sharp: true,
        }
    }

    /// `Benchmark.tsx:17-24,123-127`: the truth record keeps each image's
    /// fields, survives a JSON round trip, and writes one field at a time.
    #[test]
    fn the_truth_record_survives_the_pref_json() {
        let mut store = TruthStore::default();
        store.set_field("/a/IMG_1.CR3", "make", "Ford");
        store.set_field("/a/IMG_1.CR3", "number", "17");
        assert_eq!(store.get("/a/IMG_1.CR3").make, "Ford");
        assert_eq!(store.get("/a/IMG_1.CR3").number, "17");
        assert_eq!(store.get("/never").make, "");

        let blob = store.to_json();
        assert_eq!(TruthStore::from_json(Some(&blob)), store);
        // A malformed record is no record, as React's catch did.
        assert_eq!(TruthStore::from_json(Some("{oops")), TruthStore::default());
        assert_eq!(TruthStore::from_json(None), TruthStore::default());
        assert!(TruthStore::default().is_empty());
        assert!(!store.is_empty());
        assert_eq!(TRUTH_KEY, "conrod.bench.truth");
    }

    /// `Benchmark.tsx:90-95,99-105`: the pick reply carries the frame's id,
    /// path, thumbnail URL and sharp flag; null is no picks.
    #[test]
    fn a_pick_reply_becomes_the_cards_the_page_draws() {
        let reply = json!([
            { "imageId": 1000, "path": "/a/IMG_4200.CR3", "thumb": "/mock/thumb-1000.jpg", "sharp": true },
            { "imageId": 1001, "path": "/a/IMG_4201.CR3", "thumb": null, "sharp": false },
        ]);
        let items = items_from_json(&reply);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].image_id, 1000);
        assert_eq!(items[0].path, "/a/IMG_4200.CR3");
        assert_eq!(items[0].thumb, "/mock/thumb-1000.jpg");
        assert!(items[0].sharp);
        assert_eq!(items[1].thumb, "");
        assert!(!items[1].sharp);
        assert!(items_from_json(&Value::Null).is_empty());
    }

    /// `Benchmark.tsx:108-118`: filling blanks keeps typed words, even when
    /// they differ from the model's, and takes the model's for empty fields.
    #[test]
    fn filling_blanks_keeps_what_is_typed() {
        let typed = Truth {
            make: "Ford".into(),
            model: "  ".into(),
            colour: "red".into(),
            number: String::new(),
        };
        let got = Truth {
            make: "Chevrolet".into(),
            model: "Camaro".into(),
            colour: "blue".into(),
            number: "88".into(),
        };
        let filled = fill_blanks(&typed, &got);
        assert_eq!(filled.make, "Ford");
        assert_eq!(filled.model, "Camaro");
        assert_eq!(filled.colour, "red");
        assert_eq!(filled.number, "88");
    }

    /// `Benchmark.tsx:134-135`: one field of one image is enough truth; the
    /// run needs a model, truth, a photo, and no run in flight.
    #[test]
    fn the_run_gate_needs_a_model_truth_and_a_photo() {
        let items = [item(1, "/a/IMG_1.CR3")];
        let mut store = TruthStore::default();
        assert!(!store.has_truth(&items));

        store.set_field("/a/IMG_1.CR3", "colour", "  red ");
        assert!(store.has_truth(&items));

        let selected = [ModelSpec::new("vlm", "qwen2.5vl:7b")];
        assert!(can_run(
            selected.len(),
            items.len(),
            store.has_truth(&items),
            false
        ));
        assert!(!can_run(0, 1, true, false));
        assert!(!can_run(1, 0, true, false));
        assert!(!can_run(1, 1, false, false));
        assert!(!can_run(1, 1, true, true));
    }

    /// `Benchmark.tsx:129-133,66-68`: a model tick adds, the same tick
    /// removes, and two services may offer the same name.
    #[test]
    fn a_model_tick_toggles_that_one_service_and_name() {
        let mut selected = Vec::new();
        let qwen = ModelSpec::new("vlm-a", "qwen2.5vl:7b");
        toggle_model(&mut selected, qwen.clone());
        assert_eq!(selected, vec![qwen.clone()]);
        assert!(model_selected(&selected, "vlm-a", "qwen2.5vl:7b"));
        assert!(!model_selected(&selected, "vlm-b", "qwen2.5vl:7b"));
        toggle_model(&mut selected, qwen.clone());
        assert!(selected.is_empty());
        toggle_model(&mut selected, qwen);
        toggle_model(&mut selected, ModelSpec::new("vlm-b", "qwen2.5vl:7b"));
        assert_eq!(selected.len(), 2);
    }

    /// `Benchmark.tsx:61`: a server group is named by provider and its host
    /// without the scheme; a cloud group by its model.
    #[test]
    fn a_group_names_provider_and_host_or_model() {
        let server = VlmService {
            id: "vlm-a".into(),
            provider: "ollama".into(),
            model: "qwen2.5vl:7b".into(),
            host: "http://localhost:11434".into(),
            enabled: true,
        };
        assert_eq!(group_title(&server), "ollama · localhost:11434");
        let secure = VlmService {
            host: "https://gpu.lan:443".into(),
            ..server.clone()
        };
        assert_eq!(group_title(&secure), "ollama · gpu.lan:443");
        let cloud = VlmService {
            provider: "opencode".into(),
            model: "glm-5.3-flash".into(),
            host: String::new(),
            ..server
        };
        assert_eq!(group_title(&cloud), "opencode · glm-5.3-flash");
        assert_eq!(strip_scheme("http://x"), "x");
        assert_eq!(strip_scheme("x"), "x");
    }

    /// `Benchmark.tsx:22-25,43,47`: only enabled services, and only the
    /// vision models an Ollama reply lists.
    #[test]
    fn the_service_groups_come_from_settings_and_vision_models_only() {
        let settings = json!({
            "vlm_services": [
                { "id": "a", "provider": "opencode", "model": "glm-5.3-flash", "host": "", "enabled": true },
                { "id": "b", "provider": "ollama", "model": "qwen", "host": "http://localhost:11434", "enabled": true },
                { "id": "c", "provider": "opencode", "model": "off", "host": "", "enabled": false },
            ]
        });
        let services = enabled_services(&settings);
        assert_eq!(services.len(), 2);
        assert_eq!(services[0].id, "a");
        assert_eq!(initial_models(&services[0]), vec!["glm-5.3-flash"]);
        assert!(initial_models(&services[1]).is_empty());

        let reply = json!({ "models": [
            { "name": "qwen2.5vl:7b", "vision": true },
            { "name": "llama3:8b", "vision": false },
            { "name": "qwen3-vl:8b", "vision": true },
        ]});
        assert_eq!(vision_models(&reply), vec!["qwen2.5vl:7b", "qwen3-vl:8b"]);
        assert!(vision_models(&Value::Null).is_empty());
        assert!(enabled_services(&Value::Null).is_empty());
    }

    /// `Benchmark.tsx:99-105`: repicking takes the first photo the page does
    /// not already hold; a set with no fresh photo has none.
    #[test]
    fn a_repick_takes_the_first_photo_not_already_on_the_page() {
        let items = [item(1, "/a"), item(2, "/b")];
        let candidates = [item(2, "/b"), item(3, "/c"), item(4, "/d")];
        assert_eq!(unused_pick(&candidates, &items), Some(item(3, "/c")));
        assert_eq!(unused_pick(&[item(1, "/a")], &items), None);
        assert_eq!(unused_pick(&[], &items), None);
    }

    /// `Benchmark.tsx:231-232`: a score is a whole percent, a time one
    /// decimal, whatever the numbers are.
    #[test]
    fn the_results_cells_round_as_react_did() {
        assert_eq!(score_text(0.754), "75%");
        assert_eq!(score_text(0.755), "76%");
        assert_eq!(score_text(1.0), "100%");
        assert_eq!(secs_text(2.44), "2.4");
        assert_eq!(secs_text(0.0), "0.0");
        // JavaScript's toFixed rounds the exact tie up; Rust's formatter
        // would say "12.2".
        assert_eq!(secs_text(12.25), "12.3");
        // 12.35 is not an exact tie in binary: both round it down.
        assert_eq!(secs_text(12.35), "12.3");
        assert_eq!(file_name(r"C:\photos\IMG_4200.CR3"), "IMG_4200.CR3");
        assert_eq!(file_name("/photos/IMG_4200.CR3"), "IMG_4200.CR3");
        assert_eq!(file_name("IMG_4200.CR3"), "IMG_4200.CR3");
    }

    /// `Benchmark.tsx:27-29,247-252`: a field answer is compared trimmed and
    /// case-folded against truth; an error is never a mismatch and repeats
    /// the engine's words through `engineText`.
    #[test]
    fn answer_cells_compare_and_an_error_is_never_a_mismatch() {
        let want = Truth {
            make: "Ford".into(),
            model: "Mustang GT".into(),
            colour: String::new(),
            number: "17".into(),
        };
        let got = Answer::Fields(Truth {
            make: " ford ".into(),
            model: "Camaro".into(),
            colour: "red".into(),
            number: String::new(),
        });
        assert!(is_answer(&got));
        assert!(!answer_mismatch(&got, &want, "make"));
        assert!(answer_mismatch(&got, &want, "model"));
        // No truth to compare: React leaves the cell unmarked.
        assert!(!answer_mismatch(&got, &want, "colour"));
        // The answer has no number: empty differs from "17".
        assert!(answer_mismatch(&got, &want, "number"));
        assert_eq!(answer_text(&got, "make"), " ford ");
        assert_eq!(answer_text(&got, "colour"), "red");
        assert_eq!(answer_text(&got, "number"), "");

        let error = Answer::Error("Could not reach the server".into());
        assert!(!is_answer(&error));
        assert!(!answer_mismatch(&error, &want, "make"));
        assert_eq!(
            answer_text(&error, "make"),
            "error: Could not reach the server"
        );
    }

    /// `Benchmark.tsx:143-148`: the run payload carries every picked photo's
    /// path, sharp flag and truth, and every ticked model.
    #[test]
    fn the_run_payload_names_the_photos_the_truth_and_the_models() {
        let items = [item(7, "/a/IMG_7.CR3")];
        let mut store = TruthStore::default();
        store.set_field("/a/IMG_7.CR3", "make", "Ford");
        let payload = run_items(&items, &store);
        assert_eq!(
            payload,
            json!([{ "path": "/a/IMG_7.CR3", "sharp": true,
                     "truth": { "make": "Ford", "model": "", "colour": "", "number": "" } }])
        );
        let models = run_models(&[ModelSpec::new("vlm-a", "qwen2.5vl:7b")]);
        assert_eq!(
            models,
            json!([{ "service_id": "vlm-a", "model": "qwen2.5vl:7b" }])
        );
    }

    /// `Benchmark.tsx:12-15,140-153`: a run's reply is the table's rows, with
    /// its answers in photo order and a null reply is no rows at all.
    #[test]
    fn a_run_reply_becomes_the_rows_the_table_draws() {
        let reply = json!([{
            "serviceId": "vlm-a", "provider": "opencode", "model": "glm-5.3-flash",
            "score": 0.75, "sharpScore": 0.8, "blurryScore": 0.2,
            "avgSecs": 2.44, "errors": 1,
            "answers": [
                { "make": "Ford", "model": "Mustang GT", "colour": "red", "number": "17" },
                "the model timed out",
            ],
        }]);
        let rows = rows_from_json(&reply);
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.provider_model(), "opencode/glm-5.3-flash");
        assert_eq!(row.score, 0.75);
        assert_eq!(row.sharp_score, 0.8);
        assert_eq!(row.blurry_score, 0.2);
        assert_eq!(row.avg_secs, 2.44);
        assert_eq!(row.errors, 1);
        assert_eq!(row.answers.len(), 2);
        assert_eq!(row.answers[1], Answer::Error("the model timed out".into()));
        assert!(rows_from_json(&Value::Null).is_empty());
    }

    /// `Benchmark.tsx:169,205-209`: the button words and the progress line.
    #[test]
    fn the_button_words_and_progress_line_follow_the_task() {
        assert_eq!(pick_label(0, false), "Pick images");
        assert_eq!(pick_label(0, true), "Picking…");
        assert_eq!(pick_label(3, false), "Repick");
        assert_eq!(run_label(false), "Run benchmark");
        assert_eq!(run_label(true), "Running…");
        assert_eq!(progress_text(""), "Starting…");
        assert_eq!(
            progress_text("Reading IMG_4200.CR3"),
            "Reading IMG_4200.CR3"
        );
        assert!((progress_fraction(3, 6) - 0.5).abs() < f32::EPSILON);
        assert!((progress_fraction(3, 0) - 1.0).abs() < f32::EPSILON);
        assert!((progress_fraction(0, 0) - 0.0).abs() < f32::EPSILON);
        assert!((progress_fraction(9, 6) - 1.0).abs() < f32::EPSILON);
        assert!((progress_fraction(-2, 6) - 0.0).abs() < f32::EPSILON);
        assert_eq!(no_other_photo_toast(), "No other photo found, try again");
        assert_eq!(complete_toast(), "Benchmark complete");
        assert_eq!(no_vision_models(), "No vision models found on this server");
        assert_eq!(no_vision_providers(), "No vision providers enabled above");
    }
}
