//! The shape of the Settings page: tabs, sections, field labels and the small
//! pure helpers the page needs (search, dirty state, per-album override counts).
//!
//! Port of `frontend/src/lib/settings.mjs`. Setting names are the engine's wire
//! format and must never change here.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use crate::i18n::t;

/// One header tab of the Settings page.
pub struct Tab {
    pub id: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub hidden: bool,
}

pub static TABS: [Tab; 7] = [
    Tab {
        id: "culling",
        label: "Culling",
        hint: "What counts as a keeper",
        hidden: false,
    },
    Tab {
        id: "identification",
        label: "Identification",
        hint: "Plates, numbers and photo reading",
        hidden: false,
    },
    Tab {
        id: "workflow",
        label: "Workflow",
        hint: "The order Conrod reads in",
        hidden: true,
    },
    Tab {
        id: "metadata",
        label: "Metadata",
        hint: "What is written into your files, and when",
        hidden: false,
    },
    Tab {
        id: "lightroom",
        label: "External",
        hint: "Greycard and other photo programs",
        hidden: false,
    },
    Tab {
        id: "system",
        label: "System",
        hint: "Downloads, saved previews and library data",
        hidden: false,
    },
    Tab {
        id: "about",
        label: "About",
        hint: "App updates, this library and album overrides",
        hidden: false,
    },
];

/// The tabs a photographer sees. Hidden tabs live under System > Advanced.
pub fn visible_tabs() -> Vec<&'static Tab> {
    TABS.iter().filter(|tab| !tab.hidden).collect()
}

/// One entry of the section list on the left of the Settings page.
pub struct Nav {
    pub id: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub aliases: &'static [&'static str],
}

/// Every old tab id still opens the right section (`aliases`), so a link or a
/// remembered tab from before keeps working.
pub static NAV: [Nav; 7] = [
    Nav {
        id: "general",
        label: "General",
        hint: "Display, new albums and desktop",
        aliases: &["general", "new-imports", "display"],
    },
    Nav {
        id: "culling",
        label: "Culling",
        hint: "What counts as a keeper",
        aliases: &["culling"],
    },
    Nav {
        id: "photo-reading",
        label: "AI models",
        hint: "What reads your photos, and what it reads",
        aliases: &["car-names", "photo-reading", "identification", "ai"],
    },
    Nav {
        id: "files",
        label: "Files and metadata",
        hint: "What is written into your files, and when",
        aliases: &["files", "metadata"],
    },
    Nav {
        id: "lightroom",
        label: "External",
        hint: "Greycard and other photo programs",
        aliases: &["lightroom", "external"],
    },
    Nav {
        id: "advanced",
        label: "Advanced",
        hint: "Reading order, maintenance and developer options",
        aliases: &["advanced", "maintenance", "system", "workflow"],
    },
    Nav {
        id: "about",
        label: "About Conrod",
        hint: "Updates, this library and album overrides",
        aliases: &["about"],
    },
];

/// A section whose home differs from its old tab's.
fn section_nav(id: &str) -> Option<&'static str> {
    match id {
        "new-scans" | "desktop" => Some("general"),
        _ => None,
    }
}

/// The section list entry for an id: a new id, or an old tab id. Unknown ids
/// fall back to the first.
pub fn resolve_nav(id: &str) -> &'static Nav {
    NAV.iter()
        .find(|n| n.id == id)
        .or_else(|| NAV.iter().find(|n| n.aliases.contains(&id)))
        .unwrap_or(&NAV[0])
}

/// Which section-list entry shows a settings group.
pub fn nav_of_section(section_id: &str, section_tab: &str) -> &'static str {
    resolve_nav(section_nav(section_id).unwrap_or(section_tab)).id
}

/// Default order of the three Identify stages: OCR, then Decision, then Vision.
pub const DEFAULT_IDENTIFY_ORDER: [&str; 3] = ["ocr", "decision", "vision"];

/// Normalise a configured Identify stage order into a valid 3-stage permutation
/// of `["ocr", "decision", "vision"]`.
pub fn normalize_identify_order(order: Option<&Value>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(Value::Array(items)) = order {
        for raw in items {
            let text = match raw {
                Value::Null => String::new(),
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                other => other.to_string(),
            };
            let mut key = text.trim().to_ascii_lowercase();
            if let Some(rest) = key.strip_prefix("identify:") {
                key = rest.to_string();
            }
            if DEFAULT_IDENTIFY_ORDER.contains(&key.as_str()) && !out.contains(&key) {
                out.push(key);
            }
        }
    }
    for def in DEFAULT_IDENTIFY_ORDER {
        if !out.iter().any(|key| key == def) {
            out.push(def.to_string());
        }
    }
    out
}

/// Move `stage` up (`delta = -1`) or down (`delta = 1`) in the Identify order.
pub fn move_identify_stage(order: Option<&Value>, stage: &str, delta: i64) -> Vec<String> {
    let mut list = normalize_identify_order(order);
    let Some(from) = list.iter().position(|key| key == stage) else {
        return list;
    };
    let to = from as i64 + delta;
    if to < 0 || to >= list.len() as i64 {
        return list;
    }
    list.swap(from, to as usize);
    list
}

/// Which control a field draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Segmented,
    /// A segmented choice of one of Lightroom's colour labels.
    Colour,
    Number,
    Toggle,
    Text,
    Profile,
    Workflow,
    /// No setting but a way to a page of its own, which the key names.
    Page,
}

/// One choice of a segmented field.
#[derive(Clone, Copy)]
pub struct FieldOption {
    pub id: &'static str,
    pub name: &'static str,
}

/// What a number field takes, and how far an arrow key moves it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Range {
    pub least: f64,
    pub most: f64,
    pub step: f64,
}

const PAGE: &str = "page:";

/// One settings field. `album` marks a per-album override.
pub struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: FieldKind,
    pub album: bool,
    pub unit: Option<&'static str>,
    pub hint: Option<&'static str>,
    pub options: &'static [FieldOption],
    /// A number field has one.
    pub range: Option<Range>,
}

impl Field {
    /// Whether these settings have it: a page is there without one.
    pub fn is_in(&self, settings: &Map<String, Value>) -> bool {
        self.kind == FieldKind::Page || settings.contains_key(self.key)
    }
}

/// The page a row opens, by its key.
pub fn page_of(key: &str) -> Option<&str> {
    key.strip_prefix(PAGE)
}

const fn field(
    key: &'static str,
    label: &'static str,
    kind: FieldKind,
    hint: Option<&'static str>,
) -> Field {
    Field {
        key,
        label,
        kind,
        album: false,
        unit: None,
        hint,
        options: &[],
        range: None,
    }
}

/// A number from `least` to `most`, that an arrow key moves by `step`.
const fn number(
    key: &'static str,
    label: &'static str,
    (least, most, step): (f64, f64, f64),
    hint: Option<&'static str>,
) -> Field {
    let mut f = field(key, label, FieldKind::Number, hint);
    f.range = Some(Range { least, most, step });
    f
}

const fn album(mut f: Field) -> Field {
    f.album = true;
    f
}

const fn unit(mut f: Field, unit: &'static str) -> Field {
    f.unit = Some(unit);
    f
}

const fn options(mut f: Field, options: &'static [FieldOption]) -> Field {
    f.options = options;
    f
}

/// The levels a photo can be judged at, the strictest first.
const BLUR_LEVELS: [FieldOption; 4] = [
    FieldOption {
        id: "critical",
        name: "Critical",
    },
    FieldOption {
        id: "strict",
        name: "Strict",
    },
    FieldOption {
        id: "moderate",
        name: "Moderate",
    },
    FieldOption {
        id: "lenient",
        name: "Lenient",
    },
];

/// What the Settings page offers: a level for all shoot types, or none.
const BLUR_OPTIONS: [FieldOption; 5] = [
    FieldOption {
        id: "",
        name: "By shoot type",
    },
    BLUR_LEVELS[0],
    BLUR_LEVELS[1],
    BLUR_LEVELS[2],
    BLUR_LEVELS[3],
];

/// Which reader reads race numbers, in the order the page offers them:
/// the Roundel v5 pair first.
const NUMBER_READER_OPTIONS: [FieldOption; 2] = [
    FieldOption {
        id: "roundel",
        name: "Roundel (race numbers)",
    },
    FieldOption {
        id: "pp-ocr",
        name: "PP-OCR (older)",
    },
];

/// Driver side used to map physical left/right vehicle angles in dealership jobs.
const DEALER_DRIVE_OPTIONS: [FieldOption; 2] = [
    FieldOption {
        id: "rhd",
        name: "RHD",
    },
    FieldOption {
        id: "lhd",
        name: "LHD",
    },
];

/// Flip-check policy for the experimental dealership shot tagger.
const DEALER_TTA_OPTIONS: [FieldOption; 3] = [
    FieldOption {
        id: "auto",
        name: "Auto",
    },
    FieldOption {
        id: "on",
        name: "Always",
    },
    FieldOption {
        id: "off",
        name: "Off",
    },
];

const MOMENT_BACKEND_OPTIONS: [FieldOption; 2] = [
    FieldOption {
        id: "vlm",
        name: "Vision model",
    },
    FieldOption {
        id: "decider",
        name: "Decision model",
    },
];

const TRANSPORT_OPTIONS: [FieldOption; 4] = [
    FieldOption {
        id: "auto",
        name: "Auto",
    },
    FieldOption {
        id: "in_process",
        name: "Local (this PC)",
    },
    FieldOption {
        id: "opencode",
        name: "OpenCode (JEV)",
    },
    FieldOption {
        id: "openrouter",
        name: "OpenRouter",
    },
];

const OPENCODE_MODEL_OPTIONS: [FieldOption; 2] = [
    FieldOption {
        id: "jev-1.13-free",
        name: "JEV Free",
    },
    FieldOption {
        id: "jev-1.13",
        name: "JEV Paid",
    },
];

const STRATEGY_OPTIONS: [FieldOption; 3] = [
    FieldOption {
        id: "least_busy",
        name: "Least busy",
    },
    FieldOption {
        id: "round_robin",
        name: "Round robin",
    },
    FieldOption {
        id: "random",
        name: "Random",
    },
];

const PICK_LABEL_OPTIONS: [FieldOption; 6] = [
    FieldOption {
        id: "None",
        name: "None",
    },
    FieldOption {
        id: "Red",
        name: "Red",
    },
    FieldOption {
        id: "Yellow",
        name: "Yellow",
    },
    FieldOption {
        id: "Green",
        name: "Green",
    },
    FieldOption {
        id: "Blue",
        name: "Blue",
    },
    FieldOption {
        id: "Purple",
        name: "Purple",
    },
];

/// Fields in page order. `kind` picks the control; `album` marks a per-album
/// override.
pub static FIELDS: [Field; 75] = [
    // ── culling ──
    album(options(
        Field {
            key: "blur_strictness",
            label: "Blur strictness",
            kind: FieldKind::Segmented,
            album: false,
            unit: None,
            hint: Some("How much softness a photo may have. Each shoot type has its own level; pick one here to use it for all of them."),
            options: &[],
            range: None,
        },
        &BLUR_OPTIONS,
    )),
    unit(album(number(
        "burst_gap",
        "Burst gap",
        (0.1, 60.0, 0.1),
        Some("Photos taken closer together than this form one burst."),
    )), "s"),
    number(
        "sharp_at",
        "Sharp at",
        (0.0, 1.0, 0.01),
        Some("A subject scoring at or above this counts as sharp."),
    ),
    number(
        "blurred_below",
        "Blurred below",
        (0.0, 1.0, 0.01),
        Some("A subject scoring below this is treated as blurred."),
    ),
    unit(number(
        "auto_reject_below_stars",
        "Reject below",
        (0.0, 5.0, 1.0),
        Some("A subject with fewer stars than this is rejected. 0 rejects none."),
    ), "stars"),
    unit(number(
        "auto_pick_min_stars",
        "Suggest picks from",
        (0.0, 5.0, 1.0),
        Some("A burst's best photo is only suggested as the pick with this many stars. 0 allows any."),
    ), "stars"),
    field(
        "cull_blurred",
        "Reject blurred photos",
        FieldKind::Toggle,
        Some("Photos with nothing in focus."),
    ),
    field(
        "cull_exposure",
        "Reject blown or crushed photos",
        FieldKind::Toggle,
        Some("Too bright or too dark for even a raw file to recover. Night, stage and high-key shoots are exempt."),
    ),
    album(field(
        "scan_profile",
        "Default shoot type",
        FieldKind::Profile,
        Some("The import sheet starts on this. Each album can choose another."),
    )),
    field("include_cars", "Cars", FieldKind::Toggle, None),
    field("include_bikes", "Bikes", FieldKind::Toggle, None),
    field("include_trucks", "Trucks", FieldKind::Toggle, None),
    number(
        "detect_conf",
        "Detection confidence",
        (0.0, 1.0, 0.05),
        Some("Lower finds more vehicles, and more false ones."),
    ),
    number(
        "min_box_fraction",
        "Smallest subject",
        (0.0, 1.0, 0.01),
        Some("As a fraction of the photo. Smaller values find more distant subjects."),
    ),
    number(
        "max_vehicles_per_frame",
        "Vehicles per photo",
        (1.0, 100.0, 1.0),
        Some("Ignore extra subjects beyond this in one photo."),
    ),
    // ── identification ──
    options(
        field(
            "moments_backend",
            "Judge moments with",
            FieldKind::Segmented,
            Some("The vision model names what it sees but cannot say how sure it is, so its moments are marked unverified. A moments helper gives real odds, on this PC or online, as set under Advanced."),
        ),
        &MOMENT_BACKEND_OPTIONS,
    ),
    album(number(
        "moments_threshold",
        "Moment confidence",
        (0.5, 1.0, 0.05),
        Some("A moment must be this likely (0.5 to 1) before it is shown as sure or can make a photo a stronger pick. Below it, down to 0.5, it shows as maybe and never changes which photo is kept."),
    )),
    options(
        field(
            "moments_transport",
            "Where it runs",
            FieldKind::Segmented,
            Some("Local uses this PC’s graphics card, with no account or internet. OpenCode sends each question to JEV, its decision model, in the cloud, charged per use to your OpenCode credits. OpenRouter sends them to a smaller decision model."),
        ),
        &TRANSPORT_OPTIONS,
    ),
    field(
        "moments_openrouter_model",
        "OpenRouter model",
        FieldKind::Text,
        Some("Model id used for the decision model through OpenRouter."),
    ),
    field(
        "moments_openrouter_key",
        "OpenRouter key",
        FieldKind::Text,
        Some("Shared with an OpenRouter vision service if you add one. Stored in your settings file; never written to logs."),
    ),
    options(
        field(
            "moments_opencode_model",
            "JEV model",
            FieldKind::Segmented,
            Some("JEV is OpenCode’s decision model and reads a photo as well as text. Paid is charged to your Console credits ($0.042 per million input tokens; output free). Free costs nothing but OpenCode only allows it after you turn on free endpoints that train on request data; the paid model works straight away."),
        ),
        &OPENCODE_MODEL_OPTIONS,
    ),
    field(
        "moments_opencode_key",
        "OpenCode key",
        FieldKind::Text,
        Some("The OpenCode Console key, charged per use to your pay-as-you-go credits. Do not paste an OpenCode Go coding-subscription key. Leave blank to reuse the key of an OpenCode vision service. Stored in your settings file; never written to logs."),
    ),
    album(field(
        "read_plates",
        "Read number plates",
        FieldKind::Toggle,
        Some("Reads the letters and numbers on plates."),
    )),
    album(field(
        "read_numbers",
        "Read race numbers",
        FieldKind::Toggle,
        Some("Competition numbers wherever they appear."),
    )),
    options(
        field(
            "number_reader",
            "Race number reader",
            FieldKind::Segmented,
            Some("Which reader reads race numbers. Plates and other text are unchanged."),
        ),
        &NUMBER_READER_OPTIONS,
    ),
    number(
        "roundel_threshold",
        "Roundel confidence",
        (0.0, 1.0, 0.01),
        Some("Below this leave the number blank; higher is stricter."),
    ),
    field(
        "read_text",
        "Read other text",
        FieldKind::Toggle,
        Some("Signage, sponsor boards and anything else in frame."),
    ),
    album(field(
        "read_action",
        "Read action",
        FieldKind::Toggle,
        Some("Dust, tyre smoke, airborne, flames and contact, read by the vision model."),
    )),
    field(
        "page:known",
        "Known vehicles",
        FieldKind::Page,
        Some("The plates and cars Conrod remembers. Correct them, add some, or merge two that are one."),
    ),
    field(
        "page:benchmark",
        "Model benchmark",
        FieldKind::Page,
        Some("Say what is on a few photos, and see which vision model gets the most right."),
    ),
    field(
        "use_known_vehicles",
        "Use known vehicles",
        FieldKind::Toggle,
        Some("Fill blanks from cars you have met before."),
    ),
    field(
        "entry_list",
        "Entry list",
        FieldKind::Text,
        Some("Optional CSV or JSON (number, team, drivers, make, model, sponsors). Team and drivers are filled from the car number instead of guessed."),
    ),
    field(
        "entry_fast_path",
        "Skip the vision model for listed numbers",
        FieldKind::Toggle,
        Some("With an entry list, a confidently read number that names one entry fills the car from the list and the vision model is not asked. Colour and action effects are not read for those subjects."),
    ),
    number(
        "entry_fast_path_confidence",
        "Number confidence for the fast path",
        (0.0, 1.0, 0.01),
        Some("How sure the number read must be, from 0 to 1. Lower reads go to the vision model."),
    ),
    field(
        "entry_group",
        "Entry list group or class",
        FieldKind::Text,
        Some("For a list that repeats a number in several groups (for example \"Supersprint A\"). Leave empty when numbers are unique."),
    ),
    options(
        field(
            "vlm_strategy",
            "Load balancing",
            FieldKind::Segmented,
            Some("How work is shared between your online helpers."),
        ),
        &STRATEGY_OPTIONS,
    ),
    options(
        field(
            "moments_strategy",
            "How work is shared",
            FieldKind::Segmented,
            Some("How moment questions are spread across the enabled services. Least busy uses the shortest queue; round robin takes turns."),
        ),
        &STRATEGY_OPTIONS,
    ),
    field(
        "moments_vlm_fallback",
        "Use the vision model if no moment service answers",
        FieldKind::Toggle,
        Some("When every moment service fails, let the vision model judge the photo. Its readings stay unverified."),
    ),
    field(
        "use_vlm",
        "Read subjects",
        FieldKind::Toggle,
        Some("Ask a vision model what the subject is: make or name, colour and team."),
    ),
    field(
        "vlm_reasoning",
        "Thinking",
        FieldKind::Toggle,
        Some("Some models think step by step before answering. Off keeps photo reading fast and cheap. Not all services support this."),
    ),
    field(
        "use_decider",
        "Use the decision model",
        FieldKind::Toggle,
        Some("Judges moments on this PC. When it is off, or the graphics card is too small, scans run as they would without it."),
    ),
    field(
        "use_quality_score",
        "Break ties by quality",
        FieldKind::Toggle,
        Some("Scores each subject for quality, only to break a tie between equally sharp photos. Needs its own small download."),
    ),
    field(
        "use_dealer_tagger",
        "Dealership shot tagger (Experimental)",
        FieldKind::Toggle,
        Some("Optional 342 MB local model that prefills dealership stock angles, groups matching angles, and flags visible plates. Off by default."),
    ),
    options(
        field(
            "dealer_drive_side",
            "Driver side (Dealership)",
            FieldKind::Segmented,
            Some("Maps physical left/right angles to Driver or Passenger side."),
        ),
        &DEALER_DRIVE_OPTIONS,
    ),
    options(
        field(
            "dealer_tagger_tta",
            "Dealership flip check (TTA)",
            FieldKind::Segmented,
            Some("Auto runs the horizontal-flip check on GPU and uses fast single-pass tagging on CPU."),
        ),
        &DEALER_TTA_OPTIONS,
    ),
    unit(
        number(
            "vlm_timeout",
            "Timeout",
            (1.0, 3600.0, 10.0),
            Some("Give up on one request after this long."),
        ),
        "s",
    ),
    number(
        "vlm_max_retries",
        "Retries",
        (0.0, 20.0, 1.0),
        Some("How many times to retry a failed request."),
    ),
    unit(
        number(
            "vlm_input_edge",
            "Longest image edge",
            (256.0, 8192.0, 64.0),
            Some("Photos are made smaller to fit this before they are sent."),
        ),
        "px",
    ),
    // Developer overrides. Shown only under Advanced → Developer.
    field(
        "vlm_override_model",
        "Spotter model",
        FieldKind::Text,
        Some("Local GGUF path or a file name already in the model folder. Empty uses the built-in model."),
    ),
    field(
        "vlm_override_mmproj",
        "Spotter mmproj",
        FieldKind::Text,
        Some("The vision projector that matches the spotter override."),
    ),
    field(
        "vlm_override_prompt",
        "Spotter prompt file",
        FieldKind::Text,
        Some("A text prompt file for the spotter. The file replaces the built-in prompt."),
    ),
    field(
        "vlm_override_name",
        "Spotter display name",
        FieldKind::Text,
        Some("Optional name shown in the status line."),
    ),
    field(
        "decider_override_model",
        "Decider model",
        FieldKind::Text,
        Some("Local GGUF path for the in-process decision model. Empty uses the built-in Conrod Decider."),
    ),
    field(
        "decider_override_mmproj",
        "Decider mmproj",
        FieldKind::Text,
        Some("The vision projector that matches the decider override."),
    ),
    field(
        "decider_override_name",
        "Decider display name",
        FieldKind::Text,
        Some("Optional name shown in the status line."),
    ),
    // ── workflow ──
    field(
        "identify_parallel",
        "Run the steps at the same time",
        FieldKind::Toggle,
        Some("OCR, Spotting moments and Vision work side by side. Quicker when your computer can hold every model at once. Results can differ a little."),
    ),
    field(
        "identify_order",
        "Reading order",
        FieldKind::Workflow,
        Some("Which of OCR, Spotting moments and Vision goes first."),
    ),
    // ── metadata ──
    field(
        "auto_apply",
        "Write the files after each scan",
        FieldKind::Toggle,
        Some("Off, they are only written when you export."),
    ),
    field("write_rating", "Write star rating", FieldKind::Toggle, None),
    field("write_label", "Write colour label", FieldKind::Toggle, None),
    field("write_caption", "Write caption", FieldKind::Toggle, None),
    field("write_plate_keyword", "Write plate as a keyword", FieldKind::Toggle, None),
    field(
        "write_sidecar_for_raw",
        "Write sidecars next to RAW files",
        FieldKind::Toggle,
        Some("Off, it goes inside a Canon RAW file. Other RAW files always get a sidecar."),
    ),
    field(
        "keyword_prefix",
        "Keyword prefix",
        FieldKind::Text,
        Some("Prepended to every keyword Conrod writes."),
    ),
    field(
        "overwrite_rating",
        "Overwrite existing stars",
        FieldKind::Toggle,
        Some("Off keeps the rating already in the file."),
    ),
    field("overwrite_label", "Overwrite existing colour labels", FieldKind::Toggle, None),
    field("overwrite_caption", "Overwrite existing captions", FieldKind::Toggle, None),
    field(
        "close_to_tray",
        "Keep running in the tray when closed",
        FieldKind::Toggle,
        Some("Only if your desktop shows a tray icon; there is no tray on GNOME by default."),
    ),
    field(
        "check_model_updates",
        "Check for model updates once a day",
        FieldKind::Toggle,
        Some("Conrod only asks huggingface.co, where its models come from, for the list of model files. Nothing about you or your photos is sent. Check now works even when this is off."),
    ),
    // ── colour labels ──
    options(
        field(
            "pick_label",
            "Keepers",
            FieldKind::Colour,
            Some("Yours and the suggested ones."),
        ),
        &PICK_LABEL_OPTIONS,
    ),
    options(
        field(
            "high_star_label",
            "4–5 stars",
            FieldKind::Colour,
            None,
        ),
        &PICK_LABEL_OPTIONS,
    ),
    options(
        field(
            "mid_star_label",
            "3 stars",
            FieldKind::Colour,
            None,
        ),
        &PICK_LABEL_OPTIONS,
    ),
    options(
        field(
            "low_star_label",
            "1–2 stars and rejected",
            FieldKind::Colour,
            None,
        ),
        &PICK_LABEL_OPTIONS,
    ),
    // ── other photo programs ──
    field(
        "greycard_sync",
        "Keep the Greycard library up to date",
        FieldKind::Toggle,
        Some("Greycard reads an album's files as soon as Conrod has written them. Off, it does so when it next looks at the folder."),
    ),
    field(
        "use_lightroom",
        "I use Lightroom Classic",
        FieldKind::Toggle,
        Some("On another computer. Conrod then reads your picks from its catalog, and says what to do there after an export."),
    ),
];

/// The field definition for a settings key.
pub fn field_of(key: &str) -> Option<&'static Field> {
    FIELDS.iter().find(|f| f.key == key)
}

/// One settings group on the page.
pub struct Section {
    pub id: &'static str,
    pub tab: &'static str,
    pub title: &'static str,
    pub hint: Option<&'static str>,
    pub advanced: bool,
    pub keys: &'static [&'static str],
}

const fn section(
    id: &'static str,
    tab: &'static str,
    title: &'static str,
    hint: &'static str,
    keys: &'static [&'static str],
) -> Section {
    Section {
        id,
        tab,
        title,
        hint: Some(hint),
        advanced: false,
        keys,
    }
}

const fn advanced(mut s: Section) -> Section {
    s.advanced = true;
    s
}

/// Page order. `advanced` sections are folded until opened.
pub static SECTIONS: [Section; 15] = [
    section(
        "culling",
        "culling",
        "Keep or reject",
        "Rejected photos are only marked. No file is ever deleted.",
        &[
            "blur_strictness",
            "burst_gap",
            "cull_blurred",
            "cull_exposure",
            "auto_reject_below_stars",
            "auto_pick_min_stars",
        ],
    ),
    section(
        "colour-labels",
        "culling",
        "Colour labels",
        "The label each photo gets, here and in its file. None leaves its label alone.",
        &[
            "pick_label",
            "high_star_label",
            "mid_star_label",
            "low_star_label",
        ],
    ),
    section(
        "new-scans",
        "culling",
        "New albums",
        "Where the import sheet starts.",
        &["scan_profile"],
    ),
    advanced(section(
        "detection-tuning",
        "culling",
        "Detection tuning",
        "Scores and fractions for rare cases. Blur strictness covers everyday use.",
        &[
            "sharp_at",
            "blurred_below",
            "detect_conf",
            "min_box_fraction",
            "max_vehicles_per_frame",
        ],
    )),
    section(
        "ai-models",
        "identification",
        "Photo helpers",
        "What Conrod finds, checks and reads in your photos.",
        &[
            "include_cars",
            "include_bikes",
            "include_trucks",
            "read_plates",
            "read_numbers",
            "number_reader",
            "roundel_threshold",
            "read_text",
            "use_quality_score",
            "use_dealer_tagger",
            "dealer_drive_side",
            "dealer_tagger_tta",
            "use_vlm",
            "vlm_reasoning",
            "read_action",
            "vlm_strategy",
            "use_decider",
            "moments_transport",
            "moments_strategy",
            "moments_vlm_fallback",
            "moments_openrouter_model",
            "moments_openrouter_key",
            "moments_opencode_model",
            "moments_opencode_key",
            "check_model_updates",
        ],
    ),
    advanced(section(
        "moments-tuning",
        "identification",
        "Moment confidence",
        "How sure a moment must be before it is shown as sure or can make a photo a stronger pick.",
        &["moments_threshold"],
    )),
    section(
        "known-fill",
        "identification",
        "Known vehicles and names",
        "Fill in what Conrod could not read, without overwriting a fresh reading.",
        &[
            "use_known_vehicles",
            "page:known",
            "entry_list",
            "entry_fast_path",
            "entry_fast_path_confidence",
            "entry_group",
        ],
    ),
    section(
        "compare-models",
        "identification",
        "Compare models",
        "For choosing between the models of your services.",
        &["page:benchmark"],
    ),
    advanced(section(
        "vision-limits",
        "identification",
        "Vision limits",
        "Only worth changing when a helper is slow or turns away large photos.",
        &["vlm_timeout", "vlm_max_retries", "vlm_input_edge"],
    )),
    section(
        "identify-workflow",
        "workflow",
        "Reading order",
        "Choose the order numbers, moments and subjects are read in, or read them all at once.",
        &["identify_parallel", "identify_order"],
    ),
    section(
        "metadata-write",
        "metadata",
        "What Conrod writes",
        "It goes into an .xmp file beside each photo, a JPEG carries it inside. The pictures are never changed.",
        &[
            "auto_apply",
            "write_rating",
            "write_label",
            "write_caption",
            "write_plate_keyword",
            "write_sidecar_for_raw",
            "keyword_prefix",
        ],
    ),
    advanced(section(
        "metadata-overwrite",
        "metadata",
        "Overwrite existing metadata",
        "Off keeps whatever is already in the file.",
        &["overwrite_rating", "overwrite_label", "overwrite_caption"],
    )),
    Section {
        id: "desktop",
        tab: "metadata",
        title: "Desktop",
        hint: None,
        advanced: false,
        keys: &["close_to_tray"],
    },
    section(
        "greycard",
        "lightroom",
        "Greycard",
        "Opens Conrod's photos and albums, and reads the stars, labels, picks and keywords from their files.",
        &["greycard_sync"],
    ),
    advanced(section(
        "lightroom",
        "lightroom",
        "Other photo programs",
        "They read the same files. There is nothing to set up for them here.",
        &["use_lightroom"],
    )),
];

/// Settings an album can carry its own value for, in sidebar order.
pub struct Overridable {
    pub key: &'static str,
    pub label: &'static str,
}

pub static OVERRIDABLE: [Overridable; 7] = [
    Overridable {
        key: "scan_profile",
        label: "Shoot type",
    },
    Overridable {
        key: "blur_strictness",
        label: "Blur strictness",
    },
    Overridable {
        key: "burst_gap",
        label: "Burst gap",
    },
    Overridable {
        key: "read_plates",
        label: "Number plates",
    },
    Overridable {
        key: "read_numbers",
        label: "Race numbers",
    },
    Overridable {
        key: "read_action",
        label: "Action effects",
    },
    Overridable {
        key: "moments_threshold",
        label: "Moment confidence",
    },
];

/// Whole objects that behave like one field on the page, and the tab they dirty.
const EXTRA_KEY_TABS: [(&str, &str); 3] = [
    ("vlm_services", "identification"),
    ("moments_services", "identification"),
    ("model_size", "identification"),
];

fn section_of(key: &str) -> Option<&'static Section> {
    SECTIONS.iter().find(|s| s.keys.contains(&key))
}

pub fn tab_by_id(id: &str) -> Option<&'static Tab> {
    TABS.iter().find(|tab| tab.id == id)
}

pub fn key_tab(key: &str) -> Option<&'static str> {
    if let Some(section) = section_of(key) {
        return Some(section.tab);
    }
    EXTRA_KEY_TABS
        .iter()
        .find(|(extra, _)| *extra == key)
        .map(|(_, tab)| *tab)
}

pub fn fields_of(section_id: &str) -> Vec<&'static Field> {
    SECTIONS
        .iter()
        .find(|s| s.id == section_id)
        .map(|s| s.keys.iter().filter_map(|key| field_of(key)).collect())
        .unwrap_or_default()
}

/// Deep value equality, the way the page compares a draft against the saved
/// settings: scalars by value, objects and lists by their JSON.
pub fn same_value(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            if a == b {
                return true;
            }
            let object = |v: &Value| v.is_object() || v.is_array();
            object(a) && object(b) && a == b
        }
        _ => false,
    }
}

/// The blur level, and whether it was chosen or is only the default: two stored
/// values and one setting on the page.
const BLUR: &str = "blur_strictness";
const BLUR_CHOSEN: &str = "blur_explicit";

/// Whether the setting `key` differs from the saved one.
pub fn is_dirty(key: &str, draft: &Map<String, Value>, saved: &Map<String, Value>) -> bool {
    match key {
        BLUR => strictness_in(|key| draft.get(key)) != strictness_in(|key| saved.get(key)),
        BLUR_CHOSEN => false,
        key => !same_value(draft.get(key), saved.get(key)),
    }
}

/// Every setting that differs from the saved one.
pub fn dirty_keys(draft: &Map<String, Value>, saved: &Map<String, Value>) -> Vec<String> {
    let mut keys: BTreeSet<&String> = draft.keys().collect();
    keys.extend(saved.keys());
    keys.into_iter()
        .filter(|key| is_dirty(key, draft, saved))
        .cloned()
        .collect()
}

/// What a save sends: the settings that were changed here and no others, so it
/// never puts back what another page saved in the meantime.
pub fn changes(draft: &Map<String, Value>, saved: &Map<String, Value>) -> Map<String, Value> {
    let mut keys = dirty_keys(draft, saved);
    if keys.iter().any(|key| key == BLUR) {
        keys.push(BLUR_CHOSEN.to_string());
    }
    keys.into_iter()
        .filter_map(|key| draft.get(&key).cloned().map(|value| (key, value)))
        .collect()
}

/// Unsaved-change counts per tab, so each tab can show its own dot.
pub fn dirty_tabs(
    draft: &Map<String, Value>,
    saved: &Map<String, Value>,
) -> BTreeMap<&'static str, i64> {
    let mut counts: BTreeMap<&'static str, i64> = TABS.iter().map(|tab| (tab.id, 0)).collect();
    for key in dirty_keys(draft, saved) {
        if let Some(tab) = key_tab(&key) {
            if let Some(count) = counts.get_mut(tab) {
                *count += 1;
            }
        }
    }
    counts
}

/// Unsaved-change counts per section-list entry, so each entry can show its own dot.
pub fn dirty_nav(
    draft: &Map<String, Value>,
    saved: &Map<String, Value>,
) -> BTreeMap<&'static str, i64> {
    let mut counts: BTreeMap<&'static str, i64> = NAV.iter().map(|nav| (nav.id, 0)).collect();
    for key in dirty_keys(draft, saved) {
        let nav = match section_of(&key) {
            Some(section) => Some(nav_of_section(section.id, section.tab)),
            None => EXTRA_KEY_TABS
                .iter()
                .find(|(extra, _)| *extra == key)
                .map(|(_, tab)| resolve_nav(tab).id),
        };
        if let Some(nav) = nav {
            if let Some(count) = counts.get_mut(nav) {
                *count += 1;
            }
        }
    }
    counts
}

/// One search hit: the field, and where it lives.
pub struct SearchHit {
    pub key: &'static str,
    pub label: &'static str,
    pub tab: &'static str,
    pub section: &'static str,
    pub section_title: &'static str,
}

/// Search every field by its label, key words, hint, displayed choices and the
/// section it lives in.
pub fn search_fields(query: &str) -> Vec<SearchHit> {
    // `_` and `-` read as word breaks, so `fast path`, `fast_path` and
    // `PP-OCR` all find the key or choice they name.
    let normalize = |text: &str| text.to_lowercase().replace(['_', '-'], " ");
    let needle = normalize(query.trim());
    if needle.trim().is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for section in SECTIONS.iter() {
        let tab = tab_by_id(section.tab);
        let where_ = [Some(section.title), section.hint, tab.map(|tab| tab.label)]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        for key in section.keys {
            let Some(field) = field_of(key) else {
                continue;
            };
            let mut pieces = vec![*key, field.label];
            if let Some(hint) = field.hint {
                pieces.push(hint);
            }
            pieces.push(where_.as_str());
            // The choices as displayed (`Roundel (race numbers)`, `PP-OCR
            // (older)`), so searching for a choice finds its field even when
            // neither its label nor its hint names it.
            for option in field.options {
                pieces.push(option.id);
                pieces.push(option.name);
            }
            let haystack = normalize(&pieces.join(" "));
            if haystack.contains(&needle) {
                out.push(SearchHit {
                    key: field.key,
                    label: field.label,
                    tab: section.tab,
                    section: section.id,
                    section_title: section.title,
                });
            }
        }
    }
    out
}

/// One album's own value for a key: the stored `settings_json` first, then a
/// same-named column on the album row.
fn own_album_value(job: &Value, key: &str) -> Option<Value> {
    let parsed = job
        .get("settings_json")
        .and_then(Value::as_str)
        .and_then(|text| serde_json::from_str::<Value>(text).ok());
    if let Some(Value::Object(map)) = &parsed {
        if let Some(value) = map.get(key) {
            // A JSON null is still the album's own value; only a missing key is not.
            return Some(value.clone());
        }
    }
    job.get(key).cloned()
}

/// How many albums carry their own value for each overridable default.
pub fn album_override_counts(
    jobs: Option<&[Value]>,
    settings: &Map<String, Value>,
) -> Vec<(&'static str, &'static str, i64)> {
    let empty: [Value; 0] = [];
    let list = jobs.unwrap_or(&empty);
    OVERRIDABLE
        .iter()
        .map(|over| {
            let mut count = 0;
            for job in list {
                let Some(own) = own_album_value(job, over.key) else {
                    continue;
                };
                if !same_value(Some(&own), settings.get(over.key)) {
                    count += 1;
                }
            }
            (over.key, over.label, count)
        })
        .collect()
}

/// The strictness the import sheet starts at when nothing was ever chosen.
pub const DEFAULT_STRICTNESS: &str = "moderate";

/// The one-line reason under each stop of the strictness slider: React's
/// `StrictnessSlider`, which keeps its hints beside the ids rather than in the
/// field table (the Settings page prints the field's own hint instead).
pub const STRICTNESS_HINTS: [(&str, &str); 4] = [
    (
        "critical",
        "Stars need visibly crisp edges. For track and race work.",
    ),
    (
        "strict",
        "Flags any softness. Best for sharp, short-lens work.",
    ),
    (
        "moderate",
        "Suits long lenses and heat haze. The usual choice.",
    ),
    ("lenient", "Only clearly blurred photos count as soft."),
];

/// The four stops a slider offers, in order: the strictest first.
pub fn strictness_stops() -> &'static [FieldOption] {
    &BLUR_LEVELS
}

/// The level that was chosen, or `None` while the shoot type brings its own. A
/// choice says so; a level that is not the old default was one before the
/// settings said so.
pub fn chosen_strictness(level: Option<&str>, chosen: Option<bool>) -> Option<&'static str> {
    let level = strictness_of(Some(level?));
    (chosen == Some(true) || level != DEFAULT_STRICTNESS).then_some(level)
}

/// The level all shoot types take, in the settings `get` reads from.
pub fn strictness_in<'a>(get: impl Fn(&str) -> Option<&'a Value>) -> Option<&'static str> {
    chosen_strictness(
        get(BLUR).and_then(Value::as_str),
        get(BLUR_CHOSEN).and_then(Value::as_bool),
    )
}

/// Choose the level all shoot types take, or leave it to each of them.
pub fn choose_strictness(settings: &mut Map<String, Value>, level: Option<&str>) {
    let stored = level.unwrap_or(DEFAULT_STRICTNESS);
    settings.insert(BLUR.into(), Value::from(stored));
    settings.insert(BLUR_CHOSEN.into(), Value::Bool(level.is_some()));
}

/// Whatever was stored (or nothing) becomes a stop the sheet can show.
pub fn strictness_of(value: Option<&str>) -> &'static str {
    let stops = strictness_stops();
    value
        .and_then(|value| stops.iter().find(|stop| stop.id == value))
        .map(|stop| stop.id)
        .unwrap_or(DEFAULT_STRICTNESS)
}

/// A stop as the slider's index: 0 for the strictest.
pub fn strictness_index(value: Option<&str>) -> i32 {
    let stop = strictness_of(value);
    strictness_stops()
        .iter()
        .position(|option| option.id == stop)
        .unwrap_or(0) as i32
}

/// The stop at an index the slider was dragged to, clamped to the four.
pub fn strictness_id(index: i64) -> &'static str {
    let stops = strictness_stops();
    if stops.is_empty() {
        return DEFAULT_STRICTNESS;
    }
    let at = index.clamp(0, stops.len() as i64 - 1) as usize;
    stops[at].id
}

/// The sentence under the track for the stop that is on.
pub fn strictness_hint(value: Option<&str>) -> String {
    let stop = strictness_of(value);
    let hint = STRICTNESS_HINTS
        .iter()
        .find(|(id, _)| *id == stop)
        .map(|(_, hint)| *hint)
        .unwrap_or(STRICTNESS_HINTS[2].1);
    t(hint, None, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn map(value: Value) -> Map<String, Value> {
        match value {
            Value::Object(map) => map,
            _ => panic!("not an object"),
        }
    }

    const LEGACY_GROUPS: [&str; 31] = [
        "detect_conf",
        "min_box_fraction",
        "max_vehicles_per_frame",
        "include_cars",
        "include_bikes",
        "include_trucks",
        "sharp_at",
        "blurred_below",
        "blur_strictness",
        "auto_reject_below_stars",
        "cull_blurred",
        "burst_gap",
        "read_plates",
        "read_numbers",
        "read_text",
        "use_vlm",
        "vlm_timeout",
        "vlm_max_retries",
        "vlm_input_edge",
        "use_known_vehicles",
        "entry_list",
        "write_rating",
        "write_label",
        "overwrite_rating",
        "overwrite_label",
        "write_caption",
        "overwrite_caption",
        "write_plate_keyword",
        "write_sidecar_for_raw",
        "keyword_prefix",
        "close_to_tray",
    ];

    #[test]
    fn every_setting_keeps_its_engine_key_and_appears_in_exactly_one_section() {
        let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
        for section in SECTIONS.iter() {
            for key in section.keys {
                assert!(field_of(key).is_some(), "field definition for {key}");
                assert!(
                    !seen.contains_key(key),
                    "{key} listed twice ({} and {})",
                    seen.get(key).unwrap_or(&""),
                    section.id
                );
                seen.insert(key, section.id);
            }
        }
        for key in LEGACY_GROUPS {
            assert!(seen.contains_key(key), "{key} is still on the page");
        }
        assert!(
            seen.contains_key("scan_profile"),
            "scan_profile is still on the page"
        );
        assert!(
            seen.contains_key("vlm_strategy"),
            "vlm_strategy is still on the page"
        );
        // A whole list, rendered by the providers section.
        assert!(key_tab("vlm_services").is_some());
        assert_eq!(
            SECTIONS.len(),
            15,
            "includes the Workflow tab, colour-labels, greycard and Advanced folds"
        );
        assert_eq!(
            TABS.iter().map(|t| t.label).collect::<Vec<_>>(),
            [
                "Culling",
                "Identification",
                "Workflow",
                "Metadata",
                "External",
                "System",
                "About"
            ]
        );
    }

    #[test]
    fn workflow_is_hidden_from_photographers_and_lives_under_system_advanced() {
        assert_eq!(
            visible_tabs().iter().map(|t| t.id).collect::<Vec<_>>(),
            [
                "culling",
                "identification",
                "metadata",
                "lightroom",
                "system",
                "about"
            ]
        );
        assert!(tab_by_id("workflow").unwrap().hidden);
        assert_eq!(tab_by_id("about").unwrap().label, "About");
    }

    #[test]
    fn blur_strictness_offers_critical_as_the_strictest_stop() {
        let ids = |options: &[FieldOption]| options.iter().map(|o| o.id).collect::<Vec<_>>();
        let levels = ["critical", "strict", "moderate", "lenient"];
        assert_eq!(ids(strictness_stops()), levels);
        let page = ids(field_of("blur_strictness").unwrap().options);
        assert_eq!(page[0], "", "each shoot type's own");
        assert_eq!(page[1..], levels);
    }

    #[test]
    fn the_blur_level_is_one_setting_that_can_be_left_to_the_shoot_types() {
        let level = |settings: &Map<String, Value>| strictness_in(|key| settings.get(key));
        let saved = map(json!({ "blur_strictness": "moderate", "blur_explicit": false }));
        assert_eq!(level(&saved), None);
        // The default, chosen: only the mark beside it changes.
        let mut draft = saved.clone();
        choose_strictness(&mut draft, Some("moderate"));
        assert_eq!(level(&draft), Some("moderate"));
        assert_eq!(dirty_keys(&draft, &saved), ["blur_strictness"]);
        assert_eq!(dirty_nav(&draft, &saved)["culling"], 1);
        assert_eq!(
            changes(&draft, &saved),
            map(json!({ "blur_strictness": "moderate", "blur_explicit": true }))
        );
        choose_strictness(&mut draft, None);
        assert!(changes(&draft, &saved).is_empty());
        // A file from before the mark, whose level was a choice all the same.
        let old = map(json!({ "blur_strictness": "strict", "blur_explicit": false }));
        assert_eq!(level(&old), Some("strict"));
        let mut draft = old.clone();
        choose_strictness(&mut draft, Some("strict"));
        assert!(changes(&draft, &old).is_empty());
        choose_strictness(&mut draft, None);
        assert_eq!(
            changes(&draft, &old),
            map(json!({ "blur_strictness": "moderate", "blur_explicit": false }))
        );
    }

    #[test]
    fn a_save_sends_what_was_changed_and_nothing_else() {
        let saved = map(json!({ "burst_gap": 1.5, "workers": 4 }));
        let mut draft = saved.clone();
        draft.insert("burst_gap".into(), json!(2.0));
        assert_eq!(changes(&draft, &saved), map(json!({ "burst_gap": 2.0 })));
    }

    #[test]
    fn the_strictness_slider_maps_stops_to_indices_and_prints_the_stops_own_reason() {
        assert_eq!(strictness_index(Some("critical")), 0);
        assert_eq!(strictness_index(Some("moderate")), 2);
        assert_eq!(strictness_index(Some("lenient")), 3);
        // A sheet with nothing stored starts at the usual choice.
        assert_eq!(strictness_index(None), 2);
        assert_eq!(strictness_of(Some("nonsense")), "moderate");
        assert_eq!(strictness_id(0), "critical");
        assert_eq!(strictness_id(3), "lenient");
        assert_eq!(strictness_id(99), "lenient");
        assert_eq!(strictness_id(-4), "critical");
        assert_eq!(
            strictness_hint(Some("critical")),
            "Stars need visibly crisp edges. For track and race work."
        );
        assert_eq!(
            strictness_hint(Some("lenient")),
            "Only clearly blurred photos count as soft."
        );
        assert_eq!(
            strictness_hint(None),
            "Suits long lenses and heat haze. The usual choice."
        );
    }

    #[test]
    fn sections_expose_their_fields_in_section_order_and_every_visible_tab_has_a_section() {
        assert_eq!(
            fields_of("culling")
                .iter()
                .map(|f| f.key)
                .collect::<Vec<_>>(),
            [
                "blur_strictness",
                "burst_gap",
                "cull_blurred",
                "cull_exposure",
                "auto_reject_below_stars",
                "auto_pick_min_stars"
            ]
        );
        assert_eq!(
            fields_of("colour-labels")
                .iter()
                .map(|f| f.key)
                .collect::<Vec<_>>(),
            [
                "pick_label",
                "high_star_label",
                "mid_star_label",
                "low_star_label"
            ]
        );
        assert_eq!(
            fields_of("greycard")
                .iter()
                .map(|f| f.key)
                .collect::<Vec<_>>(),
            ["greycard_sync"]
        );
        assert_eq!(
            fields_of("detection-tuning")
                .iter()
                .map(|f| f.key)
                .collect::<Vec<_>>(),
            [
                "sharp_at",
                "blurred_below",
                "detect_conf",
                "min_box_fraction",
                "max_vehicles_per_frame"
            ]
        );
        assert_eq!(
            fields_of("moments-tuning")
                .iter()
                .map(|f| f.key)
                .collect::<Vec<_>>(),
            ["moments_threshold"]
        );
        assert!(
            SECTIONS
                .iter()
                .find(|s| s.id == "moments-tuning")
                .unwrap()
                .advanced
        );
        assert!(fields_of("missing").is_empty());
        for tab in TABS.iter() {
            let count = SECTIONS.iter().filter(|s| s.tab == tab.id).count();
            assert_eq!(
                count > 0,
                tab.id != "system" && tab.id != "about",
                "{} sections",
                tab.id
            );
        }
        assert_eq!(tab_by_id("culling").unwrap().label, "Culling");
        assert!(tab_by_id("nope").is_none());
        assert_eq!(key_tab("read_plates"), Some("identification"));
        assert_eq!(key_tab("moments_threshold"), Some("identification"));
        assert_eq!(key_tab("vlm_services"), Some("identification"));
        assert_eq!(key_tab("not_a_setting"), None);
    }

    #[test]
    fn the_per_album_settings_are_exactly_the_ones_the_engine_overrides() {
        let album: Vec<&str> = FIELDS.iter().filter(|f| f.album).map(|f| f.key).collect();
        assert_eq!(
            album,
            [
                "blur_strictness",
                "burst_gap",
                "scan_profile",
                "moments_threshold",
                "read_plates",
                "read_numbers",
                "read_action"
            ]
        );
        let mut overridable: Vec<&str> = OVERRIDABLE.iter().map(|o| o.key).collect();
        overridable.sort();
        let mut sorted = album.clone();
        sorted.sort();
        assert_eq!(overridable, sorted);
    }

    #[test]
    fn retired_name_switch_is_absent_from_settings_and_search() {
        let on_page = fields_of("known-fill")
            .iter()
            .any(|field| field.key == "normalise_names");
        let found = [
            "normalise_names",
            "Tidy make and model names",
            "Fixes spelling and capitals",
        ]
        .map(|query| search_fields(query).len());
        assert_eq!((on_page, found), (false, [0; 3]));
    }

    #[test]
    fn search_matches_labels_keys_and_hints_ignoring_case_and_padding() {
        assert!(search_fields("  ").is_empty());
        assert_eq!(
            search_fields("burst")
                .iter()
                .map(|m| m.key)
                .collect::<Vec<_>>(),
            ["burst_gap", "auto_pick_min_stars"]
        );
        assert_eq!(search_fields("STRICTNESS")[0].key, "blur_strictness");
        assert_eq!(search_fields("number plates")[0].key, "read_plates");
        assert!(search_fields("vlm_services").is_empty());
        let plate: Vec<&str> = search_fields("plate").iter().map(|m| m.key).collect();
        assert!(plate.contains(&"read_plates") && plate.contains(&"write_plate_keyword"));
        let vision = search_fields("vision");
        assert!(vision
            .iter()
            .any(|m| m.tab == "identification" && m.section == "ai-models"));
        assert!(search_fields("zzzz").is_empty());
        assert_eq!(search_fields("burst")[0].section_title, "Keep or reject");
    }

    #[test]
    fn search_matches_displayed_option_names_and_key_words() {
        let keys = |query: &str| {
            search_fields(query)
                .iter()
                .map(|hit| hit.key)
                .collect::<Vec<_>>()
        };
        // The choice names as displayed, not only the field's label or hint.
        assert!(keys("roundel").contains(&"number_reader"));
        assert!(keys("Roundel (race numbers)").contains(&"number_reader"));
        assert!(keys("PP-OCR").contains(&"number_reader"));
        assert!(keys("PP-OCR (older)").contains(&"number_reader"));
        // The feature's own words, though its label is a full sentence.
        assert!(keys("fast path").contains(&"entry_fast_path"));
        assert!(keys("entry_fast_path").contains(&"entry_fast_path"));
        // Existing matches are preserved.
        assert!(keys("roundel").contains(&"roundel_threshold"));
        assert!(keys("fast path").contains(&"entry_fast_path_confidence"));
    }

    #[test]
    fn dirty_state_is_per_key_per_tab_and_compares_lists_deeply() {
        let saved = map(json!({
            "blur_strictness": "lenient", "burst_gap": 1.5, "include_cars": true,
            "vlm_services": [{ "id": "a" }],
        }));
        assert!(dirty_keys(&saved, &saved).is_empty());
        let mut draft = saved.clone();
        draft.insert("blur_strictness".into(), json!("strict"));
        draft.insert("burst_gap".into(), json!(2));
        draft.insert("include_cars".into(), json!(true));
        let mut keys = dirty_keys(&draft, &saved);
        keys.sort();
        assert_eq!(keys, ["blur_strictness", "burst_gap"]);
        assert_eq!(
            dirty_tabs(&draft, &saved),
            BTreeMap::from([
                ("about", 0),
                ("culling", 2),
                ("identification", 0),
                ("lightroom", 0),
                ("metadata", 0),
                ("system", 0),
                ("workflow", 0),
            ])
        );
        let mut services = saved.clone();
        services.insert("vlm_services".into(), json!([{ "id": "a" }, { "id": "b" }]));
        assert_eq!(
            dirty_tabs(&services, &saved).get("identification"),
            Some(&1)
        );
        let mut more = draft.clone();
        more.insert("close_to_tray".into(), json!(true));
        more.insert("odd_key".into(), json!(1));
        assert_eq!(
            dirty_tabs(&more, &saved),
            BTreeMap::from([
                ("about", 0),
                ("culling", 2),
                ("identification", 0),
                ("lightroom", 0),
                ("metadata", 1),
                ("system", 0),
                ("workflow", 0),
            ])
        );
        let mut empty_keys: Vec<String> = dirty_keys(&Map::new(), &saved);
        empty_keys.sort();
        let mut saved_keys: Vec<String> = saved.keys().cloned().collect();
        saved_keys.sort();
        assert_eq!(empty_keys, saved_keys);
    }

    #[test]
    fn album_override_counts_only_count_explicit_values_that_differ_from_the_default() {
        let settings = map(json!({
            "scan_profile": "motorsport", "blur_strictness": "moderate", "burst_gap": 1.5,
            "read_plates": true, "read_numbers": true,
        }));
        let jobs = vec![
            json!({ "id": 1, "scan_profile": "portrait-group", "settings_json": "{\"blur_strictness\":\"strict\",\"burst_gap\":1.5}" }),
            json!({ "id": 2, "settings_json": "{\"read_plates\":false,\"read_numbers\":true}" }),
            json!({ "id": 3, "burst_gap": 2.5, "settings_json": "{broken" }),
            json!({ "id": 4 }),
        ];
        let counts: BTreeMap<&str, i64> = album_override_counts(Some(&jobs), &settings)
            .into_iter()
            .map(|(key, _, count)| (key, count))
            .collect();
        assert_eq!(counts["scan_profile"], 1);
        assert_eq!(counts["blur_strictness"], 1);
        assert_eq!(counts["burst_gap"], 1);
        assert_eq!(counts["read_plates"], 1);
        assert_eq!(counts["read_numbers"], 0);
        assert_eq!(
            album_override_counts(None, &settings)
                .into_iter()
                .map(|(_, _, count)| count)
                .collect::<Vec<_>>(),
            [0, 0, 0, 0, 0, 0, 0]
        );
    }

    #[test]
    fn opencode_is_described_as_pay_as_you_go_credits_never_the_go_coding_subscription() {
        for key in [
            "moments_transport",
            "moments_opencode_model",
            "moments_opencode_key",
        ] {
            let hint = field_of(key).unwrap().hint.unwrap();
            assert!(
                hint.to_lowercase().contains("credit"),
                "{key} names credits"
            );
        }
        let hint = field_of("moments_opencode_key").unwrap().hint.unwrap();
        assert!(
            hint.contains("Go coding-subscription"),
            "the key hint warns off Go"
        );
        assert!(hint.contains("Do not paste"), "the warning is direct");
    }

    #[test]
    fn workflow_stage_order_normalises_and_reorders_cleanly() {
        assert_eq!(DEFAULT_IDENTIFY_ORDER, ["ocr", "decision", "vision"]);
        assert_eq!(
            normalize_identify_order(Some(&json!(["identify:vision", "OCR", "bogus", "vision"]))),
            ["vision", "ocr", "decision"]
        );
        assert_eq!(
            normalize_identify_order(None),
            ["ocr", "decision", "vision"]
        );
        assert_eq!(
            move_identify_stage(Some(&json!(["ocr", "decision", "vision"])), "vision", -1),
            ["ocr", "vision", "decision"]
        );
        assert_eq!(
            move_identify_stage(Some(&json!(["ocr", "decision", "vision"])), "ocr", -1),
            ["ocr", "decision", "vision"]
        );
        assert_eq!(
            move_identify_stage(Some(&json!(["ocr", "decision", "vision"])), "ocr", 1),
            ["decision", "ocr", "vision"]
        );
        assert_eq!(key_tab("identify_parallel"), Some("workflow"));
        assert_eq!(key_tab("identify_order"), Some("workflow"));
    }

    #[test]
    fn the_section_list_every_old_tab_id_opens_a_section_and_every_group_has_one_home() {
        assert_eq!(
            NAV.iter().map(|n| n.label).collect::<Vec<_>>(),
            [
                "General",
                "Culling",
                "AI models",
                "Files and metadata",
                "External",
                "Advanced",
                "About Conrod"
            ]
        );
        let ids: BTreeSet<&str> = NAV.iter().map(|n| n.id).collect();
        assert_eq!(ids.len(), NAV.len());
        for tab in TABS.iter() {
            let resolved = resolve_nav(tab.id);
            assert!(
                NAV.iter().any(|n| n.id == resolved.id),
                "{} has no section",
                tab.id
            );
        }
        assert_eq!(resolve_nav("new-imports").id, "general");
        assert_eq!(resolve_nav("display").id, "general");
        assert_eq!(resolve_nav("identification").id, "photo-reading");
        assert_eq!(resolve_nav("ai").id, "photo-reading");
        assert_eq!(resolve_nav("system").id, "advanced");
        assert_eq!(resolve_nav("maintenance").id, "advanced");
        assert_eq!(resolve_nav("metadata").id, "files");
        assert_eq!(resolve_nav("workflow").id, "advanced");
        assert_eq!(resolve_nav("car-names").id, "photo-reading");
        assert_eq!(resolve_nav("nonsense").id, "general");
        for section in SECTIONS.iter() {
            let nav = nav_of_section(section.id, section.tab);
            assert!(
                NAV.iter().any(|n| n.id == nav),
                "{} has no home",
                section.id
            );
        }
        let new_scans = SECTIONS.iter().find(|s| s.id == "new-scans").unwrap();
        assert_eq!(nav_of_section(new_scans.id, new_scans.tab), "general");
        let desktop = SECTIONS.iter().find(|s| s.id == "desktop").unwrap();
        assert_eq!(nav_of_section(desktop.id, desktop.tab), "general");
        let keys: Vec<&str> = SECTIONS
            .iter()
            .flat_map(|s| s.keys.iter().copied())
            .collect();
        assert_eq!(
            keys.iter().collect::<BTreeSet<_>>().len(),
            keys.len(),
            "a key is listed twice"
        );
        for key in keys {
            assert!(field_of(key).is_some(), "{key} has no field");
        }
    }

    #[test]
    fn the_number_reader_and_fast_path_fields_offer_the_right_choices_ranges_and_sections() {
        let reader = field_of("number_reader").expect("number_reader field");
        assert_eq!(reader.label, "Race number reader");
        assert_eq!(reader.kind, FieldKind::Segmented);
        assert_eq!(
            reader
                .options
                .iter()
                .map(|option| (option.id, option.name))
                .collect::<Vec<_>>(),
            [
                ("roundel", "Roundel (race numbers)"),
                ("pp-ocr", "PP-OCR (older)"),
            ],
            "Roundel first, with these exact names"
        );
        assert_eq!(
            reader.hint,
            Some("Which reader reads race numbers. Plates and other text are unchanged.")
        );

        let threshold = field_of("roundel_threshold").expect("roundel_threshold field");
        assert_eq!(threshold.label, "Roundel confidence");
        assert_eq!(threshold.kind, FieldKind::Number);
        assert_eq!(
            threshold.range,
            Some(Range {
                least: 0.0,
                most: 1.0,
                step: 0.01,
            })
        );
        assert_eq!(
            threshold.hint,
            Some("Below this leave the number blank; higher is stricter.")
        );

        let fast_path = field_of("entry_fast_path").expect("entry_fast_path field");
        assert_eq!(fast_path.label, "Skip the vision model for listed numbers");
        assert_eq!(fast_path.kind, FieldKind::Toggle);
        assert_eq!(
            fast_path.hint,
            Some("With an entry list, a confidently read number that names one entry fills the car from the list and the vision model is not asked. Colour and action effects are not read for those subjects.")
        );

        let floor =
            field_of("entry_fast_path_confidence").expect("entry_fast_path_confidence field");
        assert_eq!(floor.label, "Number confidence for the fast path");
        assert_eq!(floor.kind, FieldKind::Number);
        assert_eq!(
            floor.range,
            Some(Range {
                least: 0.0,
                most: 1.0,
                step: 0.01,
            })
        );
        assert_eq!(
            floor.hint,
            Some("How sure the number read must be, from 0 to 1. Lower reads go to the vision model.")
        );

        let group = field_of("entry_group").expect("entry_group field");
        assert_eq!(group.label, "Entry list group or class");
        assert_eq!(group.kind, FieldKind::Text);
        assert_eq!(
            group.hint,
            Some("For a list that repeats a number in several groups (for example \"Supersprint A\"). Leave empty when numbers are unique.")
        );

        // The reader pair sits with the race-number toggle; the fast path
        // sits with the entry list it fills from. All are Identification.
        for key in [
            "number_reader",
            "roundel_threshold",
            "entry_fast_path",
            "entry_fast_path_confidence",
            "entry_group",
        ] {
            assert_eq!(key_tab(key), Some("identification"), "{key}");
        }
        let ai_models: Vec<&str> = fields_of("ai-models").iter().map(|f| f.key).collect();
        assert!(ai_models.contains(&"number_reader"), "{ai_models:?}");
        assert!(ai_models.contains(&"roundel_threshold"), "{ai_models:?}");
        let known: Vec<&str> = fields_of("known-fill").iter().map(|f| f.key).collect();
        assert!(known.contains(&"entry_fast_path"), "{known:?}");
        assert!(known.contains(&"entry_fast_path_confidence"), "{known:?}");
        assert!(known.contains(&"entry_group"), "{known:?}");
        // Search reaches them by their words, the way a person would look.
        assert!(search_fields("roundel")
            .iter()
            .any(|hit| hit.key == "roundel_threshold"));
        assert!(search_fields("race number reader")
            .iter()
            .any(|hit| hit.key == "number_reader"));
        assert!(search_fields("fast path")
            .iter()
            .any(|hit| hit.key == "entry_fast_path_confidence"));
        assert!(search_fields("vision model for listed")
            .iter()
            .any(|hit| hit.key == "entry_fast_path"));
    }

    #[test]
    fn unsaved_changes_count_against_the_section_that_shows_them() {
        let saved = map(json!({
            "blur_strictness": "moderate", "scan_profile": "motorsport",
            "close_to_tray": false, "identify_parallel": false,
        }));
        let mut draft = saved.clone();
        draft.insert("blur_strictness".into(), json!("strict"));
        draft.insert("scan_profile".into(), json!("rodeo"));
        draft.insert("close_to_tray".into(), json!(true));
        draft.insert("identify_parallel".into(), json!(true));
        let counts = dirty_nav(&draft, &saved);
        assert_eq!(
            [
                counts["general"],
                counts["culling"],
                counts["files"],
                counts["advanced"],
                counts["photo-reading"]
            ],
            [2, 1, 0, 1, 0]
        );
    }
}
