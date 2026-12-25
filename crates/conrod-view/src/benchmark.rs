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

use crate::ai_card::{BUILTIN, SERVICE_TYPES};
use crate::engine_text::engine_text_str;
use crate::i18n::{t, tn};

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

    /// The photos a run can score: those somebody said something about.
    pub fn labelled(&self, items: &[BenchItem]) -> Vec<BenchItem> {
        let filled = |item: &&BenchItem| self.get(&item.path).is_filled();
        items.iter().filter(filled).cloned().collect()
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

/// Where a service runs, in the words of the AI models tab.
fn service_name(provider: &str) -> String {
    if provider == "builtin" {
        return t(BUILTIN.name, None, None);
    }
    let known = SERVICE_TYPES.iter().find(|service| service.id == provider);
    known.map_or(provider, |service| service.name).to_string()
}

/// A model's name; the built-in ones have one of their own.
pub fn model_name(provider: &str, model: &str) -> String {
    let own = BUILTIN
        .models
        .iter()
        .find(|own| provider == "builtin" && own.id == model);
    own.map_or(model, |own| own.name).to_string()
}

/// A group's heading: the service, and which server when it is one.
pub fn group_title(service: &VlmService) -> String {
    let name = service_name(&service.provider);
    if service.host.is_empty() || service.provider == "builtin" {
        return name;
    }
    format!("{name} · {}", strip_scheme(&service.host))
}

/// `host.replace(/^https?:\/\//, '')` (`Benchmark.tsx:61`).
pub fn strip_scheme(host: &str) -> &str {
    host.strip_prefix("https://")
        .or_else(|| host.strip_prefix("http://"))
        .unwrap_or(host)
}

/// A server's vision models, from its `ollama_models` reply, or why there are
/// none to tick.
pub fn server_models(reply: &Value) -> (Vec<String>, String) {
    let models = reply.get("models").and_then(Value::as_array);
    let sees = |model: &&Value| model.get("vision").and_then(Value::as_bool) == Some(true);
    let names: Vec<String> = models
        .into_iter()
        .flatten()
        .filter(sees)
        .map(|model| text(model, "name"))
        .collect();
    let words = if !names.is_empty() {
        String::new()
    } else if reply.get("online").and_then(Value::as_bool) == Some(true) {
        t("This server has no vision model.", None, None)
    } else {
        t("This server does not answer.", None, None)
    };
    (names, words)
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

/// Whether the run button takes a hand: a ticked model, a photo that says
/// what is on it, and no run in flight.
pub fn can_run(selected: usize, labelled: usize, running: bool) -> bool {
    selected > 0 && labelled > 0 && !running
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

    /// The model and where it ran.
    pub fn title(&self) -> String {
        let model = model_name(&self.provider, &self.model);
        format!("{model} · {}", service_name(&self.provider))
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

/// What a model said of one photo, and beside each wrong answer what is right.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnswerLine {
    /// Why there is no answer at all.
    pub failed: String,
    /// In the order of [`FIELDS`].
    pub said: [String; 4],
    /// What the photo's owner said, where the model said something else.
    pub wanted: [String; 4],
}

pub fn answer_line(answer: Option<&Answer>, want: &Truth) -> AnswerLine {
    let got = match answer {
        Some(Answer::Fields(got)) => got,
        Some(Answer::Error(reason)) if !reason.is_empty() => {
            let failed = engine_text_str(reason);
            return AnswerLine {
                failed,
                ..AnswerLine::default()
            };
        }
        _ => {
            let failed = t("No answer", None, None);
            return AnswerLine {
                failed,
                ..AnswerLine::default()
            };
        }
    };
    AnswerLine {
        failed: String::new(),
        said: FIELDS.map(|field| match got.get(field).trim() {
            "" => "—".to_string(),
            words => words.to_string(),
        }),
        wanted: FIELDS.map(|field| {
            let wanted = want.get(field).trim();
            let right = same(got.get(field), wanted, field);
            if wanted.is_empty() || right {
                ""
            } else {
                wanted
            }
            .to_string()
        }),
    }
}

/// Whether two answers count as the same, as the score has it: capitals do not
/// matter, nor do the dashes and spaces of a make.
fn same(one: &str, other: &str, field: &str) -> bool {
    let plain = |words: &str| {
        let words = words.trim().to_lowercase();
        if field == "make" {
            words.chars().filter(|c| c.is_alphanumeric()).collect()
        } else {
            words
        }
    };
    plain(one) == plain(other)
}

/// `bench_run`'s `items`: `{path, sharp, truth}` with the marked truth. Only
/// labelled photos: one nobody has said anything about would count as all right.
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
        t("Pick other photos", None, None)
    } else {
        t("Pick photos", None, None)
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

/// What a run still needs before it can start: something to compare with, or a
/// model to ask.
pub fn run_needs(selected: usize, labelled: usize) -> String {
    if labelled == 0 {
        t("Say what is on at least one photo.", None, None)
    } else if selected == 0 {
        t("Tick a model.", None, None)
    } else {
        String::new()
    }
}

/// The error toast when `bench_pick` found only photos already picked.
pub fn no_other_photo_toast() -> String {
    t("There is no other sharp photo to pick.", None, None)
}

/// When there is nothing to pick from at all.
pub fn no_photo_toast() -> String {
    t(
        "There is no sharp photo to pick. Scan an album first.",
        None,
        None,
    )
}

/// The toast a finished run shows (`Benchmark.tsx:149`).
pub fn complete_toast() -> String {
    t("Benchmark complete", None, None)
}

/// A server's group until the server has answered.
pub fn asking_server() -> String {
    t("Asking the server…", None, None)
}

/// How many photos the results are about.
pub fn photos_words(photos: usize) -> String {
    let n = photos.to_string();
    tn(
        "1 photo",
        "{n} photos",
        photos as f64,
        Some(&[("n", n)]),
        None,
    )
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
        let items = [item(1, "/a/IMG_1.CR3"), item(2, "/a/IMG_2.CR3")];
        let mut store = TruthStore::default();
        assert!(store.labelled(&items).is_empty());

        store.set_field("/a/IMG_1.CR3", "colour", "  red ");
        assert_eq!(store.labelled(&items), [item(1, "/a/IMG_1.CR3")]);

        assert!(can_run(1, 1, false));
        assert!(!can_run(0, 1, false));
        assert!(!can_run(1, 0, false));
        assert!(!can_run(1, 1, true));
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

    /// Services and models go by the names the AI models tab gives them, a
    /// server with its host.
    #[test]
    fn a_group_is_named_by_its_service_and_server() {
        let server = VlmService {
            id: "vlm-a".into(),
            provider: "ollama".into(),
            model: "qwen2.5vl:7b".into(),
            host: "http://localhost:11434".into(),
            enabled: true,
        };
        assert_eq!(group_title(&server), "Local Ollama · localhost:11434");
        let secure = VlmService {
            host: "https://gpu.lan:443".into(),
            ..server.clone()
        };
        assert_eq!(group_title(&secure), "Local Ollama · gpu.lan:443");
        let cloud = VlmService {
            provider: "opencode".into(),
            model: "glm-5.3-flash".into(),
            host: String::new(),
            ..server
        };
        assert_eq!(group_title(&cloud), "OpenCode");
        let own = VlmService {
            provider: "builtin".into(),
            ..cloud
        };
        assert_eq!(group_title(&own), "On this PC");
        assert_eq!(model_name("builtin", "conrod-spotter-2b"), "Conrod Spotter");
        assert_eq!(model_name("ollama", "qwen2.5vl:7b"), "qwen2.5vl:7b");
        assert_eq!(strip_scheme("http://x"), "x");
        assert_eq!(strip_scheme("x"), "x");
    }

    /// Only the services that are switched on, and of a server only the models
    /// that see. A server without one says why.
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

        let reply = json!({ "online": true, "models": [
            { "name": "qwen2.5vl:7b", "vision": true },
            { "name": "llama3:8b", "vision": false },
            { "name": "qwen3-vl:8b", "vision": true },
        ]});
        let (names, words) = server_models(&reply);
        assert_eq!(names, ["qwen2.5vl:7b", "qwen3-vl:8b"]);
        assert_eq!(words, "");
        let blind = json!({ "online": true, "models": [{ "name": "llama3:8b", "vision": false }] });
        assert_eq!(server_models(&blind).1, "This server has no vision model.");
        let away = json!({ "online": false, "error": "timed out", "models": [] });
        assert_eq!(server_models(&away).1, "This server does not answer.");
        assert!(enabled_services(&Value::Null).is_empty());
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

    /// A wrong answer stands beside the right one. What nobody said anything
    /// about is neither, and a photo without an answer says why.
    #[test]
    fn a_wrong_answer_says_what_is_right() {
        let want = Truth {
            make: "Mercedes-Benz".into(),
            model: "AMG GT3".into(),
            colour: String::new(),
            number: "17".into(),
        };
        let got = Answer::Fields(Truth {
            make: " mercedes benz ".into(),
            model: "AMG GT4".into(),
            colour: "red".into(),
            number: String::new(),
        });
        let line = answer_line(Some(&got), &want);
        assert_eq!(line.failed, "");
        assert_eq!(line.said, ["mercedes benz", "AMG GT4", "red", "—"]);
        assert_eq!(line.wanted, ["", "AMG GT3", "", "17"]);

        let error = Answer::Error("Could not reach the server".into());
        let line = answer_line(Some(&error), &want);
        assert_eq!(line.failed, "Could not reach the server");
        assert_eq!(line.wanted, ["", "", "", ""]);
        assert_eq!(answer_line(None, &want).failed, "No answer");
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
        assert_eq!(row.title(), "glm-5.3-flash · OpenCode");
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
        assert_eq!(pick_label(0, false), "Pick photos");
        assert_eq!(pick_label(0, true), "Picking…");
        assert_eq!(pick_label(3, false), "Pick other photos");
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
        assert_eq!(run_needs(1, 0), "Say what is on at least one photo.");
        assert_eq!(run_needs(0, 1), "Tick a model.");
        assert_eq!(run_needs(1, 1), "");
        assert_eq!(complete_toast(), "Benchmark complete");
        assert_eq!(photos_words(1), "1 photo");
        assert_eq!(photos_words(3), "3 photos");
    }
}
