//! The detections panel's controller (`--page detections`): the cards, the
//! subject tabs, the counts, the selected card's drawer and its edits.
//!
//! `ui/panel/detections.slint` draws what this fills. React is the reference
//! (`frontend/src/components/DetectionsTable.tsx`): a card per detection with
//! its category, entry-list note, title and focus meter; the drawer with the
//! shared-number note, the known car, the group's evidence and the editable
//! attributes. Every rule React applies lives here, on `conrod_view`'s ports:
//! `category::get_category`, `review::parse_attributes` and
//! `entry_check`'s wording.
//!
//! Crops come from [`CropService`]: the bridge's `crop_path` names the file,
//! the decoder threads cut it, and the picture lands on the event loop in this
//! controller's timer. A crop file the mock album has not painted yet is
//! retried, its pending ticket keeping a snapshot from firing early.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use conrod_view::category::{get_category, Category};
use conrod_view::entry_check::{
    entry_note, number_cars, number_key, read_alternative, shared_number_note, vehicle_name,
    NumberInfo,
};
use conrod_view::i18n::{t, tn};
use conrod_view::known::KnownVehicle;
use conrod_view::review::parse_attributes;
use conrod_view::types::{Attributes, Detection, Frame, Review, ATTRIBUTE_KEYS};
use serde_json::{json, Value};
use slint::{ComponentHandle, Image, Model, VecModel};

use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::images::crops::{CropEvent, CropService, CropSettings};
use crate::images::Pending;
use crate::models::{kept, kept_by, kept_list, same_things, write_rows};
use crate::{
    App, DetectionRow, DetectionsState, EditFieldData, EvidenceRow, EvidenceValue, MetaItem,
    StageBox,
};

/// The crop service's key for the QA stage's frame picture: not a
/// detection id, so it can never collide with a card's crop.
const STAGE_ID: i64 = -99;

/// How often the controller looks for landed crops.
const TICK: Duration = Duration::from_millis(33);
/// How long a crop waits for its file to appear before asking again: the
/// mock album paints its JPEGs in the background.
const RETRY: Duration = Duration::from_millis(250);
/// How many tries a crop gets, a few seconds' worth.
const TRIES: u32 = 40;
/// The crop's long edge: the avatar is 44 px, two on a high-DPI screen.
const CROP_PX: u32 = 96;
/// The QA page's "frame": the first cards of the mock album. The real host
/// (L42) passes one frame's detections instead.
const QA_SLICE: usize = 8;
// The live controller, for an edit reply delivered on the event loop.
thread_local! {
    static LIVE: RefCell<Option<std::rc::Weak<DetectionsCtl>>> =
        const { RefCell::new(None) };
}

static INSTANCE_NEXT: AtomicU64 = AtomicU64::new(1);

fn next_instance() -> u64 {
    INSTANCE_NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The live panel controller for `instance`, for a worker reply.
fn live_instance(instance: u64) -> Option<Rc<DetectionsCtl>> {
    LIVE.with(|live| {
        live.borrow()
            .as_ref()
            .and_then(|weak| weak.upgrade())
            .filter(|ctl| ctl.instance == instance)
    })
}

/// The fields the group evidence counts, in React's order.
const EVIDENCE_FIELDS: [&str; 7] = [
    "plate",
    "race_number",
    "make",
    "model",
    "team",
    "driver",
    "country",
];

// ── the pure shape of the panel ─────────────────────────────────────

/// The subject tab a filter chip picks (`CategoryFilter` in React).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Vehicles,
    Animals,
    People,
}

impl Filter {
    fn parse(word: &str) -> Filter {
        match word {
            "vehicles" => Filter::Vehicles,
            "animals" => Filter::Animals,
            "people" => Filter::People,
            _ => Filter::All,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Filter::All => "all",
            Filter::Vehicles => "vehicles",
            Filter::Animals => "animals",
            Filter::People => "people",
        }
    }

    /// Whether a detection is in this tab. Vehicles keeps plates too
    /// (`DetectionsTable.tsx:109-127`). Legacy landmark rows are ignored.
    fn keeps(self, detection: &Detection) -> bool {
        let category = get_category(detection);
        match self {
            Filter::All => category != Category::Landmark,
            Filter::Vehicles => category == Category::Vehicle || category == Category::Plate,
            Filter::Animals => category == Category::Animal,
            Filter::People => category == Category::Person,
        }
    }
}

/// The four tab counts (`DetectionsTable.tsx:92-107`): `all` is every card,
/// `vehicles` counts vehicle cards only (a plate has its own count React
/// never shows a tab for).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Counts {
    all: i32,
    vehicles: i32,
    animals: i32,
    people: i32,
}

fn counts(detections: &[Detection]) -> Counts {
    let mut out = Counts::default();
    for detection in detections {
        let category = get_category(detection);
        if category == Category::Landmark {
            continue;
        }
        out.all += 1;
        match category {
            Category::Vehicle => out.vehicles += 1,
            Category::Animal => out.animals += 1,
            Category::Person => out.people += 1,
            Category::Plate | Category::Landmark => {}
        }
    }
    out
}

/// A known car a subject resembles: the review's `known_match` or a row of
/// the registry (`DetectionsTable.tsx:186-199`).
#[derive(Debug, Clone, Default, PartialEq)]
struct Seen {
    plate: String,
    make: Option<String>,
    model: Option<String>,
    colour: Option<String>,
    team: Option<String>,
    race_number: Option<String>,
    driver: Option<String>,
    country: Option<String>,
    similarity: Option<f64>,
}

impl Seen {
    fn from_match(m: &conrod_view::review_types::KnownMatch) -> Seen {
        Seen {
            plate: m.plate.clone(),
            make: m.make.clone(),
            model: m.model.clone(),
            colour: m.colour.clone(),
            team: m.team.clone(),
            race_number: m.race_number.clone(),
            driver: m.driver.clone(),
            country: m.country.clone(),
            similarity: Some(m.similarity),
        }
    }

    fn from_known(car: &KnownVehicle) -> Seen {
        let text = |value: &str| (!value.is_empty()).then(|| value.to_string());
        Seen {
            plate: car.plate.clone(),
            make: text(&car.make),
            model: text(&car.model),
            colour: text(&car.colour),
            team: text(&car.team),
            race_number: text(&car.race_number),
            driver: text(&car.driver),
            country: text(&car.country),
            similarity: None,
        }
    }

    /// The line under the badge: the plate and the car's name.
    fn name(&self) -> String {
        let car = [self.make.as_deref(), self.model.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        format!("{} {car}", self.plate).trim().to_string()
    }
}

/// One evidence field and the values the group read.
#[derive(Debug, Clone, PartialEq)]
struct Suggestion {
    key: String,
    label: String,
    values: Vec<(String, usize)>,
}

/// What the drawer says about a subject's group and known matches.
#[derive(Debug, Clone, Default, PartialEq)]
struct Evidence {
    peers: usize,
    suggestions: Vec<Suggestion>,
    seen: Option<Seen>,
}

/// One editable attribute.
#[derive(Debug, Clone, PartialEq)]
struct FieldData {
    key: String,
    label: String,
    value: String,
    suggested: bool,
}

/// One read-only cell.
#[derive(Debug, Clone, PartialEq)]
struct MetaData {
    label: String,
    value: String,
    alt: String,
    suggested: bool,
}

/// Everything the open drawer shows for one detection.
#[derive(Debug, Clone, Default, PartialEq)]
struct DrawerData {
    shared_note: String,
    seen: Option<Seen>,
    peers: usize,
    agreement: Option<f64>,
    suggestions: Vec<Suggestion>,
    sponsors: String,
    edit_fields: Vec<FieldData>,
    meta: Vec<MetaData>,
    sponsor_tags: Vec<String>,
}

// ── attribute helpers ──────────────────────────────────────────────

/// The values `patch` overwrites on `detection`, as they were (`None` for a
/// key that was absent): what a refused edit puts back.
fn prior_values(detection: &Detection, patch: &Value) -> Vec<(String, Option<Value>)> {
    let attrs = parse_attributes(detection);
    patch
        .as_object()
        .map(|object| {
            object
                .keys()
                .map(|key| (key.clone(), attrs.get(key).cloned()))
                .collect()
        })
        .unwrap_or_default()
}

/// A string attribute, empty as absent (React's `a[key]` read through
/// `filter(Boolean)`).
fn attr_text(attrs: &Attributes, key: &str) -> Option<String> {
    attrs
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn attribute_label(key: &str) -> String {
    match key {
        "plate" => t("Plate", None, None),
        "race_number" => t("No.", None, None),
        "make" => t("Make", None, None),
        "model" => t("Model", None, None),
        "colour" => t("Colour", None, None),
        "team" => t("Team", None, None),
        "driver" => t("Driver", None, None),
        "country" => t("Country", None, None),
        "plate_state" => t("State", None, None),
        "body_type" => t("Body", None, None),
        "sponsors" => t("Sponsors", None, None),
        other => other.to_string(),
    }
}

/// React's `text-transform: capitalize` on the class pill.
fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// The width and height of a detection's box, in whole pixels
/// (`DetectionsTable.tsx:316-317`).
fn box_size(detection: &Detection) -> (i64, i64) {
    let side = |a: Option<f64>, b: Option<f64>| match (a, b) {
        (Some(a), Some(b)) => (b - a).abs().round() as i64,
        _ => 0,
    };
    (
        side(detection.x1, detection.x2),
        side(detection.y1, detection.y2),
    )
}

/// The sharpness React draws: a missing score reads as 0.
fn sharpness_of(detection: &Detection) -> f64 {
    detection.sharpness.unwrap_or(0.0)
}

/// The words of the focus meter's tone: sharp at .75, fair at .5.
fn sharpness_tone(sharpness: f64) -> &'static str {
    if sharpness >= 0.75 {
        "sharp"
    } else if sharpness >= 0.5 {
        "fair"
    } else {
        "soft"
    }
}

fn percent(value: f64) -> String {
    format!("{}", (value * 100.0).round() as i64)
}

/// "· {percent}% match", or nothing when the match has no score
/// (`DetectionsTable.tsx:391`).
fn match_words(similarity: Option<f64>) -> String {
    match similarity.filter(|value| *value > 0.0) {
        Some(value) => format!(
            " {}",
            t(
                "· {percent}% match",
                Some(&[("percent", percent(value))]),
                None
            )
        ),
        None => String::new(),
    }
}

// ── evidence ──────────────────────────────────────────────────────

/// Whether the card's OCR badge shows: the number came from the OCR stage
/// and nothing has confirmed it since. The OCR-stage sources are the legacy
/// whole-crop `"ocr"`, a plate-crop `"roundel"` and Roundel `"roundel-v5"`;
/// `"vlm"`, anything carrying `+vlm`, `"entry"` and `"manual"` never show it.
fn ocr_badge(attrs: &Attributes) -> bool {
    let Some(source) = attrs.get("number_source").and_then(Value::as_str) else {
        return false;
    };
    if source == "vlm" || source.contains("+vlm") || source == "entry" || source == "manual" {
        return false;
    }
    matches!(source, "ocr" | "roundel" | "roundel-v5")
}

/// The identity fields React compares peer detections on
/// (`DetectionsTable.tsx:154-162`).
fn same_identity(identity: &Attributes, candidate: &Attributes) -> bool {
    let eq = |key: &str| match (attr_text(identity, key), attr_text(candidate, key)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    };
    eq("plate") || eq("race_number") || (eq("make") && eq("model"))
}

/// Whether a known car is the subject: plate, race number and make, or make,
/// model and colour (`DetectionsTable.tsx:186-199`).
fn known_matches(identity: &Attributes, car: &KnownVehicle) -> bool {
    let plate = attr_text(identity, "plate");
    let number = attr_text(identity, "race_number");
    let make = attr_text(identity, "make");
    let model = attr_text(identity, "model");
    let colour = attr_text(identity, "colour");
    let same = |mine: &str, theirs: &str| mine.to_lowercase() == theirs.to_lowercase();
    let blank_or_same = |mine: &Option<String>, theirs: &str| {
        mine.is_none() || theirs.is_empty() || mine.as_deref().is_some_and(|m| same(m, theirs))
    };
    plate.is_some_and(|plate| car.plate.to_uppercase() == plate.to_uppercase())
        || (number.is_some()
            && number.as_deref() == Some(car.race_number.as_str())
            && blank_or_same(&make, &car.make))
        || (make.is_some()
            && model.is_some()
            && make.as_deref().is_some_and(|m| same(m, &car.make))
            && model.as_deref().is_some_and(|m| same(m, &car.model))
            && blank_or_same(&colour, &car.colour))
}

/// The group's evidence for one detection (`DetectionsTable.tsx:135-205`):
/// its peers (the same group, or the same burst and identity), the values they
/// read per field, and the known car it resembles.
fn evidence_for(
    detection: &Detection,
    all: &[Detection],
    frames: &[Frame],
    known: &[KnownVehicle],
    burst: Option<i64>,
) -> Evidence {
    let mut out = Evidence::default();
    if all.is_empty() {
        return out;
    }
    let identity = parse_attributes(detection);
    let burst_images: HashSet<i64> = frames
        .iter()
        .filter(|frame| burst.is_some() && frame.burst_key == burst)
        .map(|frame| frame.id)
        .collect();
    let peers: Vec<Detection> = all
        .iter()
        .filter(|other| {
            if other.id == detection.id {
                return true;
            }
            match detection.group_key {
                Some(group) => other.group_key == Some(group),
                None => {
                    burst_images.contains(&other.image_id)
                        && same_identity(&identity, &parse_attributes(other))
                }
            }
        })
        .cloned()
        .collect();
    out.peers = peers.len();
    let readings: Vec<Attributes> = peers.iter().map(parse_attributes).collect();
    out.suggestions = suggestions_of(&readings, &identity);
    out.seen = detection
        .known_match
        .as_ref()
        .map(Seen::from_match)
        .or_else(|| {
            known
                .iter()
                .find(|car| known_matches(&identity, car))
                .map(Seen::from_known)
        });
    out
}

/// Per evidence field, the values the peers read, most common first, with
/// fields that agree with the subject's own read dropped
/// (`DetectionsTable.tsx:172-184`).
fn suggestions_of(readings: &[Attributes], identity: &Attributes) -> Vec<Suggestion> {
    let mut out = Vec::new();
    for key in EVIDENCE_FIELDS {
        let mut values: Vec<(String, usize)> = Vec::new();
        for attrs in readings {
            let Some(value) = attr_text(attrs, key) else {
                continue;
            };
            match values.iter_mut().find(|(text, _)| *text == value) {
                Some((_, count)) => *count += 1,
                None => values.push((value, 1)),
            }
        }
        // Stable, as JavaScript's sort is: ties keep first-read order.
        values.sort_by_key(|a| std::cmp::Reverse(a.1));
        if values.is_empty() {
            continue;
        }
        let current = attr_text(identity, key);
        if values.len() == 1 && current.as_deref() == Some(values[0].0.as_str()) {
            continue;
        }
        out.push(Suggestion {
            key: key.to_string(),
            label: attribute_label(key),
            values,
        });
    }
    out
}

// ── the controller ────────────────────────────────────────────────

/// The detections panel's state, shared by the Slint callbacks and the crop
/// timer.
pub struct DetectionsCtl {
    app: slint::Weak<App>,
    instance: u64,
    /// The album's detections: the panel's list is a slice of these.
    all: RefCell<Vec<Detection>>,
    /// The ids this panel lists, in payload order.
    shown: RefCell<Vec<i64>>,
    frames: RefCell<Vec<Frame>>,
    known: RefCell<Vec<KnownVehicle>>,
    /// Whether `known` has been fetched from the engine for the current album.
    known_loaded: Cell<bool>,
    /// The selected frame's burst, for peer evidence.
    burst: Cell<Option<i64>>,
    filter: Cell<Filter>,
    selected: Cell<i64>,
    /// The frame the QA stage shows: the hosted frame, or the first
    /// listed detection's frame on the QA page.
    stage_frame: Cell<i64>,
    /// The drawer edits (`onEdit` was passed in React).
    edit_enabled: Cell<bool>,
    exec: Option<Exec>,

    // Crops.
    crop_paths: RefCell<HashMap<i64, PathBuf>>,
    images: RefCell<HashMap<i64, Image>>,
    asked: RefCell<HashSet<i64>>,
    held: RefCell<HashMap<i64, Pending>>,
    tries: RefCell<HashMap<i64, u32>>,
    retry_at: RefCell<HashMap<i64, Instant>>,
    events: crossbeam_channel::Receiver<CropEvent>,
    _crops: Arc<CropService>,
    timer: slint::Timer,

    rows_model: Rc<VecModel<DetectionRow>>,
    rows_data: RefCell<Vec<DetectionRow>>,
}

impl DetectionsCtl {
    fn new(
        app: &App,
        review: Review,
        frame: Option<i64>,
        engine: Option<Arc<dyn EngineApi>>,
        state: Option<&str>,
    ) -> Rc<DetectionsCtl> {
        let all = review.detections.clone();
        let frames = review.frames.clone();
        let shown: Vec<i64> = match frame {
            Some(id) => all
                .iter()
                .filter(|detection| detection.image_id == id)
                .map(|detection| detection.id)
                .collect(),
            None => all
                .iter()
                .take(QA_SLICE)
                .map(|detection| detection.id)
                .collect(),
        };
        // One frame's burst, or (on the QA page) the first card's frame.
        let burst = frame
            .and_then(|id| frames.iter().find(|f| f.id == id))
            .and_then(|f| f.burst_key)
            .or_else(|| {
                shown
                    .first()
                    .and_then(|id| all.iter().find(|d| d.id == *id))
                    .and_then(|d| frames.iter().find(|f| f.id == d.image_id))
                    .and_then(|f| f.burst_key)
            });
        let known_loaded = engine.is_some();
        let known = engine
            .as_ref()
            .and_then(|engine| engine.call("known", json!({})).ok())
            .and_then(|value| {
                value
                    .as_array()
                    .map(|rows| rows.iter().map(KnownVehicle::from_json).collect())
            })
            .unwrap_or_default();
        let mut crop_paths = HashMap::new();
        for id in &shown {
            let path = engine
                .as_ref()
                .and_then(|engine| engine.crop_path(*id))
                .or_else(|| {
                    all.iter()
                        .find(|detection| detection.id == *id)
                        .and_then(|detection| detection.crop_path.clone())
                        .map(PathBuf::from)
                });
            if let Some(path) = path {
                crop_paths.insert(*id, path);
            }
        }
        // The stage frame and its picture path, for the QA page's stage.
        let stage_frame = frame
            .or_else(|| {
                shown
                    .first()
                    .and_then(|id| all.iter().find(|d| d.id == *id))
                    .map(|d| d.image_id)
            })
            .unwrap_or(-1);
        if let Some(stage) = frames.iter().find(|f| f.id == stage_frame) {
            if let Some(path) = stage
                .preview_path
                .clone()
                .or_else(|| stage.thumb_path.clone())
                .map(PathBuf::from)
            {
                crop_paths.insert(STAGE_ID, path);
            }
        }
        let edit_enabled = engine.is_some() && state != Some("read");
        let selected = if state == Some("edit") || state == Some("read") {
            shown.first().copied().unwrap_or(-1)
        } else {
            -1
        };

        let (sender, events) = crossbeam_channel::unbounded();
        let colors = Arc::new(crate::color::ColorState::new(
            crate::color::monitor::MonitorProfile::srgb(),
        ));
        let crops = CropService::new(CropSettings::default(), colors, move |event| {
            let _ = sender.send(event);
        });

        Rc::new(DetectionsCtl {
            app: app.as_weak(),
            instance: next_instance(),
            all: RefCell::new(all),
            shown: RefCell::new(shown),
            frames: RefCell::new(frames),
            known: RefCell::new(known),
            known_loaded: Cell::new(known_loaded),
            burst: Cell::new(burst),
            filter: Cell::new(Filter::All),
            selected: Cell::new(selected),
            stage_frame: Cell::new(stage_frame),
            edit_enabled: Cell::new(edit_enabled),
            exec: engine.map(Exec::new),
            crop_paths: RefCell::new(crop_paths),
            images: RefCell::new(HashMap::new()),
            asked: RefCell::new(HashSet::new()),
            held: RefCell::new(HashMap::new()),
            tries: RefCell::new(HashMap::new()),
            retry_at: RefCell::new(HashMap::new()),
            events,
            _crops: crops,
            timer: slint::Timer::default(),
            rows_model: Rc::new(VecModel::from(Vec::<DetectionRow>::new())),
            rows_data: RefCell::new(Vec::new()),
        })
    }

    fn wire(ctl: &Rc<DetectionsCtl>) {
        let Some(app) = ctl.app.upgrade() else {
            return;
        };
        let state = app.global::<DetectionsState>();
        state.set_rows(slint::ModelRc::new(ctl.rows_model.clone()));
        {
            let ctl = ctl.clone();
            state.on_filter_changed(move |word| ctl.set_filter(&word));
        }
        {
            let ctl = ctl.clone();
            state.on_select(move |id| ctl.select(id as i64));
        }
        {
            // The hover is shared state (the loupe overlay reads it in React),
            // so it lands on the global, not in a cell nobody reads.
            let weak = ctl.app.clone();
            state.on_hover(move |id| {
                if let Some(app) = weak.upgrade() {
                    app.global::<DetectionsState>().set_hovered(id);
                }
            });
        }
        {
            let ctl = ctl.clone();
            state.on_edit(move |id, key, words| ctl.edit(id as i64, &key, &words));
        }
        {
            let ctl = ctl.clone();
            state.on_fill_known(move |id| ctl.fill_known(id as i64));
        }
        {
            let ctl = ctl.clone();
            state.on_evidence_picked(move |id, key, value| {
                // Without an edit handler React's chip is a no-op too.
                if !ctl.edit_enabled.get() {
                    return;
                }
                let mut patch = serde_json::Map::new();
                patch.insert(key.to_string(), Value::String(value.to_string()));
                ctl.apply(id as i64, &Value::Object(patch));
            });
        }

        // The crop drain: the decoders leave events in the channel.
        let weak = Rc::downgrade(ctl);
        ctl.timer.start(slint::TimerMode::Repeated, TICK, move || {
            if let Some(ctl) = weak.upgrade() {
                let on_page = ctl.app.upgrade().is_some_and(|app| {
                    let page = app.global::<crate::AppState>().get_page();
                    page == "review" || page == "detections"
                });
                if on_page {
                    ctl.drain();
                }
            }
        });
    }

    /// Replace the hosted review/frame in place, reusing `_crops`, `exec`,
    /// `timer`, and cached `known` (re-querying `known` only when not yet
    /// loaded or when the album changed).
    pub fn set_review(
        &self,
        review: Review,
        frame: Option<i64>,
        engine: Option<&Arc<dyn EngineApi>>,
    ) {
        let all = review.detections;
        let frames = review.frames;
        let shown: Vec<i64> = match frame {
            Some(id) => all
                .iter()
                .filter(|detection| detection.image_id == id)
                .map(|detection| detection.id)
                .collect(),
            None => all
                .iter()
                .take(QA_SLICE)
                .map(|detection| detection.id)
                .collect(),
        };
        let burst = frame
            .and_then(|id| frames.iter().find(|f| f.id == id))
            .and_then(|f| f.burst_key)
            .or_else(|| {
                shown
                    .first()
                    .and_then(|id| all.iter().find(|d| d.id == *id))
                    .and_then(|d| frames.iter().find(|f| f.id == d.image_id))
                    .and_then(|f| f.burst_key)
            });
        let stage_frame = frame
            .or_else(|| {
                shown
                    .first()
                    .and_then(|id| all.iter().find(|d| d.id == *id))
                    .map(|d| d.image_id)
            })
            .unwrap_or(-1);
        let album_changed = {
            let prev = self.frames.borrow();
            if prev.is_empty() || frames.is_empty() {
                false
            } else {
                let prev_ids: HashSet<i64> = prev.iter().map(|f| f.id).collect();
                frames.iter().all(|f| !prev_ids.contains(&f.id))
            }
        };
        if let Some(engine) = engine {
            if album_changed || !self.known_loaded.get() {
                let known = engine
                    .call("known", json!({}))
                    .ok()
                    .and_then(|value| {
                        value
                            .as_array()
                            .map(|rows| rows.iter().map(KnownVehicle::from_json).collect())
                    })
                    .unwrap_or_default();
                *self.known.borrow_mut() = known;
                self.known_loaded.set(true);
            }
        }
        let mut crop_paths = HashMap::new();
        for id in &shown {
            let path = engine.and_then(|engine| engine.crop_path(*id)).or_else(|| {
                all.iter()
                    .find(|detection| detection.id == *id)
                    .and_then(|detection| detection.crop_path.clone())
                    .map(PathBuf::from)
            });
            if let Some(path) = path {
                crop_paths.insert(*id, path);
            }
        }
        if let Some(stage) = frames.iter().find(|f| f.id == stage_frame) {
            if let Some(path) = stage
                .preview_path
                .clone()
                .or_else(|| stage.thumb_path.clone())
                .map(PathBuf::from)
            {
                crop_paths.insert(STAGE_ID, path);
            }
        }
        let stage_changed = self.stage_frame.get() != stage_frame;
        *self.all.borrow_mut() = all;
        *self.frames.borrow_mut() = frames;
        *self.shown.borrow_mut() = shown.clone();
        self.burst.set(burst);
        self.stage_frame.set(stage_frame);
        if !shown.contains(&self.selected.get()) {
            self.selected.set(-1);
        }
        *self.crop_paths.borrow_mut() = crop_paths;
        // Clear transient retry state; drop cached images on album switch.
        self.held.borrow_mut().clear();
        self.tries.borrow_mut().clear();
        self.retry_at.borrow_mut().clear();
        if album_changed {
            self.images.borrow_mut().clear();
            self.asked.borrow_mut().clear();
        } else {
            if stage_changed {
                self.images.borrow_mut().remove(&STAGE_ID);
                self.asked.borrow_mut().remove(&STAGE_ID);
            }
            let cached: HashSet<i64> = self.images.borrow().keys().copied().collect();
            self.asked.borrow_mut().retain(|id| cached.contains(id));
        }
        for id in &shown {
            self.request_crop(*id);
        }
        self.request_crop(STAGE_ID);
        self.rebuild();
    }

    fn shown_dets(&self) -> Vec<Detection> {
        let all = self.all.borrow();
        self.shown
            .borrow()
            .iter()
            .filter_map(|id| all.iter().find(|detection| detection.id == *id).cloned())
            .collect()
    }

    fn detection(&self, id: i64) -> Option<Detection> {
        self.all
            .borrow()
            .iter()
            .find(|detection| detection.id == id)
            .cloned()
    }

    // ── the panel ────────────────────────────────────────────────

    /// Draw the cards of the current filter, the counts and the drawer.
    fn rebuild(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let detections = self.shown_dets();
        let counts = counts(&detections);
        // A kind this frame does not have has no tab: show All for it, and
        // keep the choice for the next frame that has that kind again.
        let filter = match self.filter.get() {
            Filter::Vehicles if counts.vehicles == 0 => Filter::All,
            Filter::Animals if counts.animals == 0 => Filter::All,
            Filter::People if counts.people == 0 => Filter::All,
            chosen => chosen,
        };
        let images = self.images.borrow().clone();
        let mut rows: Vec<DetectionRow> = detections
            .iter()
            .filter(|detection| filter.keeps(detection))
            .enumerate()
            .map(|(index, detection)| self.slint_row(detection, index, &images))
            .collect();
        // The best subject leads and background subjects trail; the rest
        // keep their order, so "#n" names stay where they were read.
        rows.sort_by_key(|row| (!row.best, row.bystander));
        // The same subjects keep their cards, so saving one field of the open
        // one leaves the field the keys went on to. Other subjects get cards of
        // their own: nothing typed for one may end up on another.
        if same_things(&*self.rows_model, &rows, |row| row.id) {
            write_rows(&self.rows_model, rows.clone());
        } else {
            self.rows_model.set_vec(rows.clone());
        }
        *self.rows_data.borrow_mut() = rows;

        let state = app.global::<DetectionsState>();
        state.set_total(counts.all);
        state.set_count_vehicles(counts.vehicles);
        state.set_count_animals(counts.animals);
        state.set_count_people(counts.people);
        state.set_filter(filter.id().into());
        state.set_selected(self.selected.get() as i32);
        self.publish_stage(&app, &state);
        self.publish_drawer(&app);
    }

    /// The QA stage's boxes: the stage frame's detections as fractions
    /// of the frame, with the caption naming the frame. The selected
    /// and hovered cards light their own box in the Slint tree.
    fn publish_stage(&self, app: &App, state: &DetectionsState) {
        let _ = app;
        let frame_id = self.stage_frame.get();
        let frames = self.frames.borrow();
        let frame = frames.iter().find(|f| f.id == frame_id);
        let (fw, fh) = frame
            .map(|f| (f.width.unwrap_or(0) as f64, f.height.unwrap_or(0) as f64))
            .unwrap_or((0.0, 0.0));
        let caption = frame
            .map(|f| {
                f.path
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(&f.path)
                    .to_string()
            })
            .unwrap_or_default();
        state.set_stage_caption(caption.into());
        if fw <= 0.0 || fh <= 0.0 || frame_id < 0 {
            state.set_stage_boxes(slint::ModelRc::new(VecModel::from(Vec::<StageBox>::new())));
            return;
        }
        let frac = |v: Option<f64>, total: f64| (v.unwrap_or(0.0) / total).clamp(0.0, 1.0) as f32;
        let boxes: Vec<StageBox> = self
            .all
            .borrow()
            .iter()
            .filter(|d| d.image_id == frame_id)
            .map(|d| StageBox {
                id: d.id as i32,
                label: format!(
                    "{} {:.2}",
                    d.cls.clone().unwrap_or_default(),
                    sharpness_of(d)
                )
                .trim()
                .to_string()
                .into(),
                x1: frac(d.x1, fw),
                y1: frac(d.y1, fh),
                x2: frac(d.x2, fw),
                y2: frac(d.y2, fh),
            })
            .collect();
        state.set_stage_boxes(slint::ModelRc::new(VecModel::from(boxes)));
    }

    /// One card's words and numbers (`DetectionsTable.tsx:276-380`).
    fn slint_row(
        &self,
        detection: &Detection,
        index: usize,
        images: &HashMap<i64, Image>,
    ) -> DetectionRow {
        let attrs = parse_attributes(detection);
        let category = get_category(detection);
        let cls = detection.cls.clone().unwrap_or_default();
        let make = attr_text(&attrs, "make");
        let model = attr_text(&attrs, "model");
        let vehicle = vehicle_name(make.as_deref(), model.as_deref());
        let title = if !vehicle.is_empty() {
            vehicle
        } else {
            let n = (index + 1).to_string();
            match cls.as_str() {
                "person" => t("Person #{n}", Some(&[("n", n)]), None),
                other => t(
                    "{kind} #{n}",
                    Some(&[("kind", capitalize(other)), ("n", n)]),
                    None,
                ),
            }
        };
        let number = attr_text(&attrs, "race_number");
        let secondary = [
            attr_text(&attrs, "team"),
            attr_text(&attrs, "driver"),
            attr_text(&attrs, "body_type"),
            attr_text(&attrs, "colour"),
            attr_text(&attrs, "country"),
            number.map(|number| format!("#{number}")),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let (width, height) = box_size(detection);
        let sub = if secondary.is_empty() {
            format!("{width} × {height} px")
        } else {
            secondary.clone()
        };
        let sharpness = sharpness_of(detection);
        let tone = sharpness_tone(sharpness);
        let entry = entry_note(&attrs);
        DetectionRow {
            id: detection.id as i32,
            category: category.word().into(),
            pill: capitalize(&cls).into(),
            crop: images.get(&detection.id).cloned().unwrap_or_default(),
            has_crop: self.crop_paths.borrow().contains_key(&detection.id)
                || detection.crop_path.is_some(),
            plate: attr_text(&attrs, "plate").unwrap_or_default().into(),
            entry_label: entry
                .as_ref()
                .map(|note| note.label.clone())
                .unwrap_or_default()
                .into(),
            entry_title: entry
                .as_ref()
                .map(|note| note.title.clone())
                .unwrap_or_default()
                .into(),
            entry_warn: entry
                .as_ref()
                .is_some_and(|note| matches!(note.kind, "not_listed" | "ambiguous")),
            ocr: ocr_badge(&attrs),
            best: detection.burst_pick.unwrap_or(0) != 0,
            panned: detection.panning.unwrap_or(0) != 0,
            bystander: detection.bystander.unwrap_or(0) != 0,
            cull: detection.cull_reason.clone().unwrap_or_default().into(),
            title: title.into(),
            sub: sub.into(),
            sub_title: secondary.into(),
            focus_text: format!("{sharpness:.3}").into(),
            tone: tone.into(),
            meter: ((sharpness.clamp(0.0, 1.0) * 100.0).round() / 100.0) as f32,
            selected: detection.id == self.selected.get(),
        }
    }

    fn set_filter(&self, word: &str) {
        self.filter.set(Filter::parse(word));
        self.rebuild();
    }

    /// A card press: select it, or clear it when it is already selected
    /// (`DetectionsTable.tsx:328`).
    fn select(&self, id: i64) {
        let next = if self.selected.get() == id { -1 } else { id };
        self.selected.set(next);
        self.rebuild();
    }

    // ── the drawer ───────────────────────────────────────────────

    /// Everything the drawer shows for one detection.
    fn drawer_data(&self, detection: &Detection) -> DrawerData {
        let attrs = parse_attributes(detection);
        let category = get_category(detection);
        let mut out = DrawerData::default();

        // The album-wide cars per number, and this subject's number among them
        // (`DetectionsTable.tsx:129-133,284`).
        let cars_by_number: HashMap<String, NumberInfo> = {
            let all = self.all.borrow();
            let source: Vec<&Detection> = all.iter().collect();
            let rows: Vec<Attributes> = source
                .into_iter()
                .filter(|d| get_category(d) == Category::Vehicle)
                .map(parse_attributes)
                .collect();
            number_cars(&rows)
        };
        if let Some(number) = attr_text(&attrs, "race_number") {
            let key = number_key(&number).unwrap_or(number);
            if let Some(info) = cars_by_number.get(&key) {
                if let Some(note) = shared_number_note(&key, info) {
                    out.shared_note = note;
                }
            }
        }

        let evidence = {
            let all = self.all.borrow();
            let frames = self.frames.borrow();
            let known = self.known.borrow();
            evidence_for(
                detection,
                all.as_slice(),
                frames.as_slice(),
                known.as_slice(),
                self.burst.get(),
            )
        };
        out.peers = evidence.peers;
        out.agreement = detection.group_agreement;
        out.suggestions = evidence.suggestions;
        out.seen = evidence.seen;

        let (width, height) = box_size(detection);
        let sharpness = sharpness_of(detection);
        let dimensions = format!("{width} × {height} px");

        if self.edit_enabled.get() {
            match category {
                Category::Vehicle | Category::Plate => {
                    out.sponsors = sponsors_text(&attrs);
                    for key in ATTRIBUTE_KEYS {
                        out.edit_fields.push(FieldData {
                            key: key.to_string(),
                            label: attribute_label(key),
                            value: attr_text(&attrs, key).unwrap_or_default(),
                            suggested: key == "model"
                                && attrs
                                    .get("model_suggested")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false),
                        });
                    }
                }
                Category::Person => {
                    out.edit_fields.push(FieldData {
                        key: "country".to_string(),
                        label: t("Country", None, None),
                        value: attr_text(&attrs, "country").unwrap_or_default(),
                        suggested: false,
                    });
                }
                _ => {}
            }
        } else {
            // The read-only grid (`DetectionsTable.tsx:610-673`).
            let model_suggested = attrs
                .get("model_suggested")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            for (key, label) in [
                ("make", "Make"),
                ("model", "Model"),
                ("team", "Team"),
                ("driver", "Driver"),
                ("country", "Country"),
            ] {
                let Some(value) = attr_text(&attrs, key) else {
                    continue;
                };
                out.meta.push(MetaData {
                    label: t(label, None, None),
                    value,
                    alt: read_alternative(&attrs, key).unwrap_or_default(),
                    suggested: key == "model" && model_suggested,
                });
            }
            out.meta.push(MetaData {
                label: t("Dimensions", None, None),
                value: dimensions,
                alt: String::new(),
                suggested: false,
            });
            out.meta.push(MetaData {
                label: t("Sharpness", None, None),
                value: format!("{sharpness:.3}"),
                alt: String::new(),
                suggested: false,
            });
            out.sponsor_tags = sponsor_list(&attrs);
        }
        out
    }

    /// Put the drawer's words on the global; a cleared selection empties it.
    fn publish_drawer(&self, app: &App) {
        let state = app.global::<DetectionsState>();
        let Some(detection) = self.detection(self.selected.get()) else {
            state.set_drawer_open(false);
            state.set_seen_shown(false);
            state.set_seen_badge("".into());
            state.set_seen_name("".into());
            state.set_suggestions_shown(false);
            state.set_sightings_text("".into());
            state.set_agreement_text("".into());
            state.set_shared_note("".into());
            state.set_sponsors("".into());
            state.set_edit_fields(slint::ModelRc::new(VecModel::from(
                Vec::<EditFieldData>::new(),
            )));
            state.set_meta(slint::ModelRc::new(VecModel::from(Vec::<MetaItem>::new())));
            state.set_sponsor_tags(slint::ModelRc::new(VecModel::from(Vec::<
                slint::SharedString,
            >::new())));
            state.set_suggestions(slint::ModelRc::new(VecModel::from(
                Vec::<EvidenceRow>::new(),
            )));
            return;
        };
        let data = self.drawer_data(&detection);
        state.set_drawer_open(true);
        state.set_drawer_edit(self.edit_enabled.get());
        state.set_drawer_category(get_category(&detection).word().into());
        state.set_shared_note(data.shared_note.into());

        state.set_seen_shown(data.seen.is_some());
        if let Some(seen) = &data.seen {
            state.set_seen_badge(
                format!(
                    "{}{}",
                    t("Seen before", None, None),
                    match_words(seen.similarity)
                )
                .into(),
            );
            state.set_seen_name(seen.name().into());
        }

        state.set_suggestions_shown(!data.suggestions.is_empty());
        state.set_sightings_text(
            tn(
                "1 sighting",
                "{n} sightings",
                data.peers as f64,
                Some(&[("n", data.peers.to_string())]),
                None,
            )
            .into(),
        );
        state.set_agreement_text(
            data.agreement
                .map(|agreement| format!("{}{}", percent(agreement), t("% agreement", None, None)))
                .unwrap_or_default()
                .into(),
        );
        let suggestions: Vec<EvidenceRow> = data
            .suggestions
            .iter()
            .map(|suggestion| EvidenceRow {
                key: suggestion.key.as_str().into(),
                label: suggestion.label.as_str().into(),
                values: slint::ModelRc::new(VecModel::from(
                    suggestion
                        .values
                        .iter()
                        .enumerate()
                        .map(|(index, (text, count))| EvidenceValue {
                            text: text.as_str().into(),
                            count: *count as i32,
                            likely: index == 0,
                            tip: tn(
                                "Seen in 1 photo",
                                "Seen in {n} photos",
                                *count as f64,
                                Some(&[("n", count.to_string())]),
                                None,
                            )
                            .into(),
                        })
                        .collect::<Vec<_>>(),
                )),
            })
            .collect();
        state.set_suggestions(kept_by(
            state.get_suggestions(),
            suggestions,
            |row| row.key.clone(),
            |old, new| new.values = kept_list(old.values, &new.values),
        ));

        state.set_sponsors(data.sponsors.as_str().into());
        state.set_edit_fields(kept(
            state.get_edit_fields(),
            data.edit_fields
                .iter()
                .map(|field| EditFieldData {
                    key: field.key.as_str().into(),
                    label: field.label.as_str().into(),
                    value: field.value.as_str().into(),
                    suggested: field.suggested,
                })
                .collect(),
        ));
        state.set_meta(kept(
            state.get_meta(),
            data.meta
                .iter()
                .map(|item| MetaItem {
                    label: item.label.as_str().into(),
                    value: item.value.as_str().into(),
                    alt: item.alt.as_str().into(),
                    suggested: item.suggested,
                })
                .collect(),
        ));
        state.set_sponsor_tags(kept(
            state.get_sponsor_tags(),
            data.sponsor_tags
                .iter()
                .map(|tag| slint::SharedString::from(tag.as_str()))
                .collect(),
        ));
    }

    // ── edits ───────────────────────────────────────────────────

    /// A field or chip: save the changed words, `null` for a cleared one
    /// (`DetectionsTable.tsx:532-537`).
    fn edit(&self, id: i64, key: &str, words: &str) {
        let Some(detection) = self.detection(id) else {
            return;
        };
        let attrs = parse_attributes(&detection);
        let patch = if key == "sponsors" {
            let list: Vec<String> = words
                .split(',')
                .map(str::trim)
                .filter(|word| !word.is_empty())
                .map(str::to_string)
                .collect();
            if sponsor_list(&attrs) == list {
                return;
            }
            json!({ "sponsors": list })
        } else {
            let new = words.trim();
            if new == attr_text(&attrs, key).unwrap_or_default() {
                return;
            }
            if new.is_empty() {
                json!({ (key): Value::Null })
            } else {
                json!({ (key): new })
            }
        };
        self.apply(id, &patch);
    }

    /// Fill the subject from the known car the drawer matched
    /// (`DetectionsTable.tsx:401-412`).
    fn fill_known(&self, id: i64) {
        let Some(detection) = self.detection(id) else {
            return;
        };
        let Some(seen) = self.drawer_data(&detection).seen else {
            return;
        };
        let patch = json!({
            "plate": seen.plate,
            "make": seen.make,
            "model": seen.model,
            "colour": seen.colour,
            "team": seen.team,
            "race_number": seen.race_number,
            "driver": seen.driver,
            "country": seen.country,
        });
        self.apply(id, &patch);
    }

    /// Keep the patch in the panel's copy at once (React's optimistic state),
    /// send it to the engine, and draw again. A refused edit puts the
    /// overwritten values back and is said (see [`Self::edit_failed`]).
    fn apply(&self, id: i64, patch: &Value) {
        let prior = self
            .detection(id)
            .map(|detection| prior_values(&detection, patch))
            .unwrap_or_default();
        {
            let mut all = self.all.borrow_mut();
            if let Some(detection) = all.iter_mut().find(|detection| detection.id == id) {
                let mut attrs = parse_attributes(detection);
                if let Value::Object(object) = patch {
                    for (key, value) in object {
                        attrs.insert(key.clone(), value.clone());
                    }
                }
                detection.attributes = Some(Value::Object(attrs).to_string());
            }
        }
        self.send(id, patch, &prior);
        self.rebuild();
    }

    fn send(&self, id: i64, patch: &Value, prior: &[(String, Option<Value>)]) {
        let Some(exec) = &self.exec else {
            return;
        };
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let mut args = json!({ "detectionId": id });
        if let Value::Object(object) = patch {
            for (key, value) in object {
                args[key.as_str()] = value.clone();
            }
        }
        let instance = self.instance;
        let done_prior = prior.to_vec();
        let failed_prior = prior.to_vec();
        let sent = exec.run_or(
            &app,
            move |engine| {
                engine
                    .call("edit_detection", args)
                    .err()
                    .map(|error| error.to_string())
            },
            move |_app, failed: Option<String>| {
                if let Some(failed) = failed {
                    if let Some(ctl) = live_instance(instance) {
                        ctl.edit_failed(id, &done_prior, &failed);
                    }
                }
            },
            // A panic in the engine ends the edit as a refused one.
            move |_app| {
                if let Some(ctl) = live_instance(instance) {
                    ctl.edit_failed(id, &failed_prior, "the engine failed on this command");
                }
            },
        );
        if !sent {
            self.edit_failed(id, prior, "the engine could not be reached");
        }
    }

    /// The engine refused this edit: put the overwritten values back as
    /// they were, draw again, and say so. Values an intervening edit set
    /// on other keys stay.
    fn edit_failed(&self, id: i64, prior: &[(String, Option<Value>)], error: &str) {
        {
            let mut all = self.all.borrow_mut();
            if let Some(detection) = all.iter_mut().find(|detection| detection.id == id) {
                let mut attrs = parse_attributes(detection);
                for (key, old) in prior {
                    match old {
                        Some(old) => {
                            attrs.insert(key.clone(), old.clone());
                        }
                        None => {
                            attrs.remove(key);
                        }
                    }
                }
                detection.attributes = Some(Value::Object(attrs).to_string());
            }
        }
        if let Some(app) = self.app.upgrade() {
            crate::toast(&app, error, true);
        }
        self.rebuild();
    }

    // ── crops ──────────────────────────────────────────────────

    /// Ask for a detection's crop unless it has one, failed, or waits.
    fn request_crop(&self, id: i64) {
        if self.images.borrow().contains_key(&id) || self.held.borrow().contains_key(&id) {
            return;
        }
        let Some(path) = self.crop_paths.borrow().get(&id).cloned() else {
            return;
        };
        if !self.asked.borrow_mut().insert(id) {
            return;
        }
        self.held.borrow_mut().insert(id, Pending::new());
        // The stage frame is asked at full stage size, the crops at avatar size.
        let px = if id == STAGE_ID { 1200 } else { CROP_PX };
        self._crops.request(id, path, px);
    }

    /// Take what the decoders have left, and retry the files not written yet.
    fn drain(&self) {
        while let Ok(event) = self.events.try_recv() {
            self.deliver(event);
        }
        let now = Instant::now();
        let due: Vec<i64> = self
            .retry_at
            .borrow()
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(id, _)| *id)
            .collect();
        for id in due {
            self.retry_at.borrow_mut().remove(&id);
            // The old ticket is answered by nothing: let it go and ask again.
            self.held.borrow_mut().remove(&id);
            self.asked.borrow_mut().remove(&id);
            self.request_crop(id);
        }
    }

    fn deliver(&self, event: CropEvent) {
        match event {
            CropEvent::Ready {
                det_id,
                picture,
                pending,
                ..
            } => {
                drop(pending);
                self.held.borrow_mut().remove(&det_id);
                self.tries.borrow_mut().remove(&det_id);
                self.retry_at.borrow_mut().remove(&det_id);
                let image = picture.to_image();
                self.images.borrow_mut().insert(det_id, image.clone());
                if det_id == STAGE_ID {
                    if let Some(app) = self.app.upgrade() {
                        let state = app.global::<DetectionsState>();
                        state.set_stage_image(image.clone());
                        state.set_stage_has_image(true);
                    }
                }
                let at = self
                    .rows_data
                    .borrow()
                    .iter()
                    .position(|row| row.id == det_id as i32);
                if let Some(at) = at {
                    let row = {
                        let mut rows = self.rows_data.borrow_mut();
                        rows[at].crop = image;
                        rows[at].clone()
                    };
                    self.rows_model.set_row_data(at, row);
                }
            }
            CropEvent::Failed {
                det_id,
                error,
                pending,
                ..
            } => {
                let tries = {
                    let mut tries = self.tries.borrow_mut();
                    let count = tries.entry(det_id).or_insert(0);
                    *count += 1;
                    *count
                };
                if tries < TRIES {
                    // Keep the ticket while waiting: the snapshot's idle test
                    // must not take the window before the picture.
                    self.held.borrow_mut().insert(det_id, pending);
                    self.retry_at
                        .borrow_mut()
                        .insert(det_id, Instant::now() + RETRY);
                    return;
                }
                drop(pending);
                self.held.borrow_mut().remove(&det_id);
                eprintln!("Conrod detections: crop {det_id}: {error}");
            }
        }
    }
}

fn sponsors_text(attrs: &Attributes) -> String {
    sponsor_list(attrs).join(", ")
}

fn sponsor_list(attrs: &Attributes) -> Vec<String> {
    attrs
        .get("sponsors")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Install the detections panel over the review payload `engine` gives,
/// wired to the window. `state` is the command line's `--state`: `edit` (or
/// `read`) opens the first card's drawer, editable or not.
pub fn install(app: &App, engine: Option<Arc<dyn EngineApi>>, state: Option<&str>) {
    let review = engine
        .as_ref()
        .and_then(|engine| engine.review(0).ok())
        .unwrap_or_default();
    install_review(app, review, None, engine, state);
}

/// Install the panel over `review`, optionally for one frame, and return its
/// controller (the tests hold it to read the filter and the selection).
pub fn install_review(
    app: &App,
    review: Review,
    frame: Option<i64>,
    engine: Option<Arc<dyn EngineApi>>,
    state: Option<&str>,
) -> Rc<DetectionsCtl> {
    let ctl = DetectionsCtl::new(app, review, frame, engine, state);
    DetectionsCtl::wire(&ctl);
    LIVE.with(|live| *live.borrow_mut() = Some(Rc::downgrade(&ctl)));
    {
        let ids: Vec<i64> = ctl.shown.borrow().clone();
        for id in ids {
            ctl.request_crop(id);
        }
        ctl.request_crop(STAGE_ID);
    }
    ctl.rebuild();
    ctl
}

#[cfg(test)]
mod tests {
    use super::*;
    use conrod_view::review_types::ReviewPayload;
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize, Model, SharedString};
    use std::sync::Mutex;

    use crate::bridge::Snapshots;
    use crate::AppState;

    fn attrs(value: Value) -> Attributes {
        value.as_object().cloned().unwrap_or_default()
    }

    fn detection(id: i64, image: i64, cls: &str, attributes: Value) -> Detection {
        Detection {
            id,
            image_id: image,
            cls: Some(cls.into()),
            attributes: Some(attributes.to_string()),
            x1: Some(100.0),
            y1: Some(100.0),
            x2: Some(300.0),
            y2: Some(250.0),
            sharpness: Some(0.8),
            ..Detection::default()
        }
    }

    fn frame(id: i64, burst: i64) -> Frame {
        Frame {
            id,
            path: format!("/photos/IMG_{id}.CR3"),
            status: "done".into(),
            burst_key: Some(burst),
            ..Frame::default()
        }
    }

    fn known_car(plate: &str, make: &str, model: &str, colour: &str) -> KnownVehicle {
        KnownVehicle {
            plate: plate.into(),
            make: make.into(),
            model: model.into(),
            colour: colour.into(),
            ..KnownVehicle::default()
        }
    }

    // ── the pure rules ─────────────────────────────────────────

    #[test]
    fn the_counts_follow_the_categories_and_the_vehicle_tab_keeps_plates() {
        let dets = vec![
            detection(1, 10, "car", json!({})),
            detection(2, 10, "plate", json!({})),
            detection(3, 10, "person", json!({})),
            detection(4, 10, "horse", json!({})),
        ];
        let counts = counts(&dets);
        assert_eq!(
            counts,
            Counts {
                all: 4,
                vehicles: 1,
                animals: 1,
                people: 1,
            }
        );
        // A plate is a vehicle for the filter, though it has no tab.
        assert!(Filter::Vehicles.keeps(&dets[1]));
        assert!(!Filter::People.keeps(&dets[1]));
        assert!(Filter::People.keeps(&dets[2]));
        assert!(Filter::Animals.keeps(&dets[3]));
        assert!(Filter::All.keeps(&dets[0]));
        assert_eq!(Filter::parse("nonsense"), Filter::All);
        assert_eq!(Filter::parse("people").id(), "people");
    }

    #[test]
    fn the_ocr_badge_shows_for_every_unconfirmed_ocr_stage_source_and_no_other() {
        for source in ["ocr", "roundel", "roundel-v5"] {
            assert!(
                ocr_badge(&attrs(json!({ "number_source": source }))),
                "{source} is an unconfirmed OCR-stage read"
            );
        }
        for source in [
            "vlm",
            "roundel-v5+vlm",
            "ocr+vlm",
            "entry",
            "manual",
            "",
            "something-else",
        ] {
            assert!(
                !ocr_badge(&attrs(json!({ "number_source": source }))),
                "{source} must never carry the OCR badge"
            );
        }
        // No source, or a malformed one, is no badge either.
        assert!(!ocr_badge(&attrs(json!({}))));
        assert!(!ocr_badge(&attrs(json!({ "number_source": 7 }))));
        assert!(!ocr_badge(&attrs(json!({ "number_source": null }))));
    }

    #[test]
    fn a_group_suggests_the_values_its_peers_read() {
        let subject = detection(
            1,
            10,
            "car",
            json!({ "make": "Ford", "model": "Mustang", "race_number": "17" }),
        );
        let mut twin = detection(
            2,
            11,
            "car",
            json!({ "make": "Ford", "model": "Capri", "race_number": "17" }),
        );
        twin.group_key = Some(7);
        let mut subject = subject;
        subject.group_key = Some(7);
        let evidence = evidence_for(&subject, &[subject.clone(), twin], &[], &[], Some(0));
        // Itself and its group mate.
        assert_eq!(evidence.peers, 2);
        let model = evidence
            .suggestions
            .iter()
            .find(|s| s.key == "model")
            .expect("two models were read");
        assert_eq!(model.label, "Model");
        assert_eq!(
            model.values,
            vec![("Mustang".to_string(), 1), ("Capri".to_string(), 1)]
        );
        // The number agrees with the subject's own read, so it is not offered.
        assert!(!evidence.suggestions.iter().any(|s| s.key == "race_number"));
    }

    #[test]
    fn a_known_car_matches_by_plate_or_by_make_model_colour() {
        let cars = [
            known_car("ABC123", "Ford", "Mustang", "red"),
            known_car("XYZ9", "Porsche", "911", "gold"),
        ];
        let by_plate = attrs(json!({ "plate": "abc123" }));
        assert!(known_matches(&by_plate, &cars[0]));
        let by_car = attrs(json!({ "make": "porsche", "model": "911", "colour": "GOLD" }));
        assert!(known_matches(&by_car, &cars[1]));
        // A different colour is another car.
        let wrong = attrs(json!({ "make": "Porsche", "model": "911", "colour": "red" }));
        assert!(!known_matches(&wrong, &cars[1]));
        let nothing = attrs(json!({}));
        assert!(!known_matches(&nothing, &cars[0]));
    }

    #[test]
    fn a_seen_car_names_its_plate_and_car_and_scores_its_match() {
        let seen = Seen {
            plate: "TSM17".into(),
            make: Some("Ford".into()),
            model: Some("Mustang".into()),
            similarity: Some(0.867),
            ..Seen::default()
        };
        assert_eq!(seen.name(), "TSM17 Ford Mustang");
        assert_eq!(match_words(seen.similarity), " · 87% match");
        assert_eq!(match_words(None), "");
        assert_eq!(match_words(Some(0.0)), "");
    }

    #[test]
    fn a_shared_number_is_noted_in_the_drawer() {
        let one = detection(1, 10, "car", json!({ "race_number": "17", "make": "Ford" }));
        let two = detection(
            2,
            11,
            "car",
            json!({ "race_number": "17", "make": "Mazda" }),
        );
        let rows: Vec<Attributes> = [one.clone(), two].iter().map(parse_attributes).collect();
        let cars = number_cars(&rows);
        let note = shared_number_note("17", cars.get("17").expect("two cars")).expect("a note");
        assert!(note.contains("#17"), "{note}");
        assert!(note.contains("2 different cars"), "{note}");
    }

    // ── the drawer's fields ───────────────────────────────────

    /// One detection with a mock engine, so the drawer edits.
    fn with_engine(attributes: Value, state: Option<&str>) -> (crate::App, Rc<DetectionsCtl>) {
        let app = crate::testing::window();
        app.global::<AppState>().set_page("detections".into());
        let review = Review {
            detections: vec![detection(1, 10, "car", attributes)],
            frames: vec![frame(10, 0)],
            ..Review::default()
        };
        let engine: Arc<dyn EngineApi> = Arc::new(Recorder::default());
        let ctl = install_review(&app, review, Some(10), Some(engine), state);
        (app, ctl)
    }

    #[test]
    fn a_vehicle_drawer_edits_every_attribute_key_in_order() {
        let (_app, ctl) = with_engine(json!({ "make": "Ford", "model": "Mustang" }), None);
        let detection = ctl.detection(1).unwrap();
        let data = ctl.drawer_data(&detection);
        assert_eq!(
            data.edit_fields
                .iter()
                .map(|f| f.key.as_str())
                .collect::<Vec<_>>(),
            ATTRIBUTE_KEYS.to_vec()
        );
        assert_eq!(data.edit_fields[0].label, "Plate");
        assert_eq!(data.edit_fields[1].label, "No.");
        assert_eq!(data.sponsors, "");
        assert!(data.meta.is_empty());
    }

    #[test]
    fn a_read_only_drawer_shows_the_meta_grid_and_sponsors() {
        let app = crate::testing::window();
        let review = Review {
            detections: vec![detection(
                1,
                10,
                "car",
                json!({ "make": "Ford", "model": "Mustang", "sponsors": ["Acme", "Tyres"] }),
            )],
            ..Review::default()
        };
        let ctl = install_review(&app, review, None, None, Some("read"));
        let detection = ctl.detection(1).unwrap();
        let data = ctl.drawer_data(&detection);
        assert!(data.edit_fields.is_empty());
        let labels: Vec<&str> = data.meta.iter().map(|m| m.label.as_str()).collect();
        assert_eq!(labels, ["Make", "Model", "Dimensions", "Sharpness"]);
        assert_eq!(data.sponsor_tags, ["Acme", "Tyres"]);
        assert_eq!(data.meta[0].value, "Ford");
    }

    #[test]
    fn a_person_drawer_has_country() {
        let person = detection(1, 10, "person", json!({ "country": "NZ" }));
        let app = crate::testing::window();
        let review = Review {
            detections: vec![person],
            ..Review::default()
        };
        let engine: Arc<dyn EngineApi> = Arc::new(Recorder::default());
        let ctl = install_review(&app, review, None, Some(engine), None);
        let detection = ctl.detection(1).unwrap();
        let data = ctl.drawer_data(&detection);
        let keys: Vec<&str> = data.edit_fields.iter().map(|f| f.key.as_str()).collect();
        assert_eq!(keys, ["country"]);
        assert_eq!(data.edit_fields[0].label, "Country");
    }

    // ── the window ────────────────────────────────────────────

    #[derive(Default)]
    struct Recorder {
        calls: Mutex<Vec<(String, Value)>>,
        known: Value,
        fail_edit: bool,
    }

    impl EngineApi for Recorder {
        fn call(&self, action: &str, args: Value) -> anyhow::Result<Value> {
            self.calls
                .lock()
                .unwrap()
                .push((action.to_string(), args.clone()));
            if action == "known" {
                return Ok(self.known.clone());
            }
            if action == "edit_detection" && self.fail_edit {
                return Err(anyhow::anyhow!("engine busy"));
            }
            Ok(Value::Null)
        }
        fn thumb_path(&self, _image: i64) -> Option<PathBuf> {
            None
        }
        fn preview_path(&self, _image: i64) -> Option<PathBuf> {
            None
        }
        fn crop_path(&self, _detection: i64) -> Option<PathBuf> {
            None
        }
        fn cover_path(&self, _job: i64, _full: bool) -> Option<PathBuf> {
            None
        }
        fn review(&self, _job: i64) -> anyhow::Result<ReviewPayload> {
            Ok(ReviewPayload::default())
        }
        fn snapshots(&self) -> Snapshots {
            Snapshots::default()
        }
    }

    fn album() -> Review {
        Review {
            detections: vec![
                detection(
                    1,
                    10,
                    "car",
                    json!({ "make": "Ford", "model": "Mustang", "race_number": "17", "plate": "TSM17" }),
                ),
                detection(2, 11, "person", json!({ "country": "NZ" })),
                detection(3, 12, "horse", json!({})),
            ],
            frames: vec![frame(10, 0), frame(11, 0), frame(12, 0)],
            ..Review::default()
        }
    }

    fn page(state: Option<&str>) -> (crate::App, Rc<DetectionsCtl>) {
        let app = crate::testing::window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("detections".into());
        let engine: Arc<dyn EngineApi> = Arc::new(Recorder::default());
        let ctl = install_review(&app, album(), None, Some(engine), state);
        settle(&app);
        (app, ctl)
    }

    fn settle(app: &crate::App) {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
    }

    fn at(app: &crate::App, label: &str) -> Option<(LogicalPosition, LogicalSize)> {
        settle(app);
        let found =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label).next()?;
        Some((found.absolute_position(), found.size()))
    }

    fn click(app: &crate::App, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Left,
            },
            WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            },
        ] {
            app.window().dispatch_event(event);
        }
    }

    fn click_label(app: &crate::App, label: &str) {
        let (at, size) = at(app, label).unwrap_or_else(|| panic!("no control named {label}"));
        click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        settle(app);
    }

    fn press(app: &crate::App, key: Key) {
        let text: SharedString = key.into();
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }

    fn type_text(app: &crate::App, words: &str) {
        for ch in words.chars() {
            let text: SharedString = ch.to_string().into();
            app.window()
                .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            app.window()
                .dispatch_event(WindowEvent::KeyReleased { text });
        }
    }

    #[test]
    fn every_subject_tab_is_found_by_its_accessible_label() {
        let (app, _ctl) = page(None);
        for label in ["All 3", "Cars 1", "Animals 1", "People 1"] {
            assert!(at(&app, label).is_some(), "no tab named {label}");
        }
        assert!(at(&app, "Detection categories").is_some());
    }

    #[test]
    fn a_tab_filters_the_cards() {
        let (app, ctl) = page(None);
        click_label(&app, "People 1");
        assert_eq!(ctl.filter.get(), Filter::People);
        assert_eq!(app.global::<DetectionsState>().get_rows().row_count(), 1);
        click_label(&app, "All 3");
        assert_eq!(app.global::<DetectionsState>().get_rows().row_count(), 3);
    }

    #[test]
    fn clicking_a_card_opens_and_closes_its_drawer() {
        let (app, ctl) = page(None);
        let card = "Ford Mustang TSM17";
        click_label(&app, card);
        assert_eq!(ctl.selected.get(), 1);
        let state = app.global::<DetectionsState>();
        assert!(state.get_drawer_open());
        assert!(state.get_drawer_edit());
        assert_eq!(state.get_edit_fields().row_count(), 10);
        click_label(&app, card);
        assert_eq!(ctl.selected.get(), -1);
        assert!(!state.get_drawer_open());
    }

    #[test]
    fn the_edit_state_opens_the_first_card() {
        let (_app, ctl) = page(Some("edit"));
        assert_eq!(ctl.selected.get(), 1);
    }

    #[test]
    fn the_read_state_shows_the_drawer_without_editing() {
        let (app, ctl) = page(Some("read"));
        assert_eq!(ctl.selected.get(), 1);
        let state = app.global::<DetectionsState>();
        assert!(state.get_drawer_open());
        assert!(!state.get_drawer_edit());
        assert_eq!(state.get_edit_fields().row_count(), 0);
        assert_eq!(state.get_meta().row_count(), 4);
    }

    #[test]
    fn a_field_saves_on_enter() {
        let app = crate::testing::window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("detections".into());
        let recorder = Arc::new(Recorder::default());
        let engine: Arc<dyn EngineApi> = recorder.clone();
        let review = Review {
            detections: vec![detection(1, 10, "car", json!({ "model": "Mustang" }))],
            frames: vec![frame(10, 0)],
            ..Review::default()
        };
        install_review(&app, review, Some(10), Some(engine), Some("edit"));
        settle(&app);
        click_label(&app, "Make");
        type_text(&app, "Honda");
        // Enter saves and leaves the field; a click on the next one blurs it,
        // which saves too (React saves on blur).
        press(&app, Key::Return);
        click_label(&app, "Model");
        settle(&app);
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some((action, args)) = recorder
                .calls
                .lock()
                .unwrap()
                .iter()
                .find(|(action, _)| action == "edit_detection")
                .cloned()
            {
                assert_eq!(action, "edit_detection");
                assert_eq!(args["detectionId"], json!(1));
                assert_eq!(args["make"], json!("Honda"));
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the edit never reached the engine"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        // The next field has the keys still, now that the first one is saved.
        type_text(&app, "xyz");
        let model = i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Model")
            .next()
            .unwrap();
        assert!(model.accessible_value().unwrap().contains("xyz"));
    }

    /// An edit the engine refuses is put back on the panel's copy and
    /// said, instead of standing as typed until the panel is reopened.
    /// The reply on the event loop does not reach a test window, so the
    /// test hands the refusal to `edit_failed` itself, as Review's bulk
    /// test hands its writer reply to `batch_done`.
    #[test]
    fn a_refused_edit_is_put_back_and_said() {
        let app = crate::testing::window();
        app.global::<AppState>().set_page("detections".into());
        let recorder = Arc::new(Recorder {
            fail_edit: true,
            ..Recorder::default()
        });
        let engine: Arc<dyn EngineApi> = recorder.clone();
        let review = Review {
            detections: vec![detection(
                1,
                10,
                "car",
                json!({ "make": "Ford", "model": "Mustang" }),
            )],
            frames: vec![frame(10, 0)],
            ..Review::default()
        };
        let ctl = install_review(&app, review, Some(10), Some(engine), Some("edit"));
        let before = ctl.detection(1).unwrap();
        let prior = prior_values(&before, &json!({ "make": "Honda" }));
        ctl.edit(1, "make", "Honda");
        let optimistic = ctl.detection(1).unwrap();
        assert_eq!(
            attr_text(&parse_attributes(&optimistic), "make").as_deref(),
            Some("Honda"),
            "optimistic at once"
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let sent = recorder
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|(action, _)| action == "edit_detection");
            if sent {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the edit never reached the engine"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        ctl.edit_failed(1, &prior, "engine busy");
        let restored = ctl.detection(1).unwrap();
        assert_eq!(
            attr_text(&parse_attributes(&restored), "make").as_deref(),
            Some("Ford"),
            "the refused edit is put back"
        );
        let fields = app.global::<DetectionsState>().get_edit_fields();
        let make = fields
            .row_data(2)
            .unwrap_or_else(|| panic!("the make field"));
        assert_eq!(make.value.as_str(), "Ford", "the drawer shows the put-back");
        let notes = app.global::<crate::Shell>().get_toasts();
        let said = (0..notes.row_count())
            .filter_map(|at| notes.row_data(at))
            .any(|note| note.bad && note.text.as_str() == "engine busy");
        assert!(said, "the refusal is said");
    }

    #[test]
    fn the_empty_list_says_so() {
        let app = crate::testing::window();
        app.global::<AppState>().set_page("detections".into());
        install_review(&app, Review::default(), None, None, None);
        settle(&app);
        assert!(at(&app, "Nothing found in this photo").is_some());
    }

    #[test]
    fn hovering_a_card_shares_its_id() {
        let (app, _ctl) = page(None);
        let (at, size) = at(&app, "Ford Mustang TSM17").expect("the card");
        // The card's padding, clear of the badges over the row.
        let position = LogicalPosition::new(at.x + 2.0, at.y + size.height / 2.0);
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        assert_eq!(app.global::<DetectionsState>().get_hovered(), 1);
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
        assert_eq!(app.global::<DetectionsState>().get_hovered(), -1);
    }

    #[test]
    fn a_group_offers_both_models_in_the_drawer() {
        let (app, ctl) = page(Some("edit"));
        // Two cars in one group, one model each: the drawer offers both.
        {
            let mut all = ctl.all.borrow_mut();
            all[0].group_key = Some(7);
            let mut twin = detection(9, 10, "car", json!({ "make": "Ford", "model": "Capri" }));
            twin.group_key = Some(7);
            all.push(twin);
        }
        ctl.rebuild();
        // The chips are named by their tooltip, not their words: find the
        // chip's text through the drawer's model instead.
        let state = app.global::<DetectionsState>();
        let model_row = state
            .get_suggestions()
            .iter()
            .find(|row| row.key == "model")
            .expect("the model suggestion");
        assert_eq!(model_row.values.row_count(), 2);
    }
}
