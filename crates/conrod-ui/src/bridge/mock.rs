//! The mock engine: `--mock` runs the window on an invented album instead of
//! the user's library.
//!
//! It is the Rust port of the browser mock (`frontend/src/lib/mock.ts`,
//! `mockIngest.ts`, `mockSeeds.mjs`, `mockDecider.ts`, `mockPaths.mjs`): the
//! same four albums, the same sixty-four invented frames with their bursts,
//! ratings and reads, the same settings, and the same ~80 s ingest timeline
//! that moves the scan lanes through read, decode, detect, sharpness and
//! persist, then group, pick and three vision workers. `--frames N` sizes the
//! album the way `?frames=N` sized it in the browser mock; without it the album
//! keeps the browser mock's own sizes.
//!
//! A 250 ms clock thread advances the ingest timeline and the decision model's
//! feed, and rebuilds the four live snapshots the pump reads. Nothing here
//! touches the real engine or the database.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use conrod_core::profile::{Feature, Lanes, Overrides, ShootPreset};
use conrod_core::progress::{
    AfKind, Found, LiveBox, LiveFrame, Overall, Pipeline, ScanProgress, StageNode, Waiting,
    WorkerLane,
};
use conrod_core::settings::Settings;
use conrod_core::user_profile::UserProfile;
use conrod_engine::{metadata, verdict};
use conrod_view::review_types::{ReviewDetection, ReviewFrame, ReviewPayload};
use serde_json::{json, Map, Value};

use super::{EngineApi, Snapshots};
use crate::images::mock::Library;

/// The invented album names, shared by every screen's `--mock` / `--state`
/// fixture builder. Fixture names live here and nowhere else in the UI
/// crate: screen controllers read them from these constants, and
/// `testing.rs`'s banned-literals test fails the build if one appears in
/// UI or controller code.
/// What the `imported` demo of the Presets window brings in: a name that
/// clashes with one in the library, a photo's own edits, a new preset, and
/// one that is already there.
pub const FIXTURE_PRESET_IMPORT: [&str; 4] = [
    "/mock/in/Pit Lane Punch.xmp",
    "/mock/in/IMG_4021.xmp",
    "/mock/in/Fresh Look.gcp",
    "/mock/in/same/Night Neon.dtstyle",
];
pub const FIXTURE_ALBUM_CHALLENGE: &str = "Challenge Bathurst";
pub const FIXTURE_ALBUM_HILLCLIMB: &str = "Hillclimb Sprint Day";
pub const FIXTURE_ALBUM_ISLAND: &str = "Island Classic";
pub const FIXTURE_ALBUM_SUMMER: &str = "Summer Twilight Meet";

/// The invented frame-file prefix every fixture builder names its frames
/// with (`IMG_4200.CR3` and kin).
pub const FIXTURE_FRAME_PREFIX: &str = "IMG_";

/// The invented cars, exactly as the browser mock lists them.
pub(crate) const CARS: [[&str; 6]; 6] = [
    [
        "Ford",
        "Mustang GT",
        "red",
        "Trackside Motorsport",
        "17",
        "TSM17",
    ],
    [
        "Chevrolet",
        "Camaro ZL1",
        "dodgerblue",
        "Apex Racing",
        "88",
        "APX88",
    ],
    [
        "Toyota",
        "GR Supra",
        "white",
        "Club Competitors",
        "5",
        "CLB5",
    ],
    ["Porsche", "911 GT3 R", "gold", "Garage 23", "911", "G23911"],
    ["Mazda", "MX-5", "silver", "Privateer", "23", "PRV23"],
    [
        "BMW",
        "M4 GT3",
        "darkorange",
        "Northside Racing",
        "7",
        "NRT7",
    ],
];

/// The invented registry `--mock` starts with: the six cars of the sample
/// album, in the browser mock's own order (`Known.tsx`'s baseline order).
pub fn mock_known() -> Vec<Value> {
    CARS.iter()
        .map(|[make, model, colour, team, race_number, plate]| {
            json!({
                "plate": plate,
                "make": make,
                "model": model,
                "colour": colour,
                "team": team,
                "race_number": race_number,
            })
        })
        .collect()
}

/// The recorded size of most frames; frame 1000 is the "tall" one, reported by
/// its camera as landscape exactly like this.
const FRAME_WIDTH: i64 = 6000;
const FRAME_HEIGHT: i64 = 4000;
const COMP_MODES: [&str; 3] = ["centre", "thirds", "phi"];

/// The engine's real pinned model sizes, so mock progress is honest.
const VISION_TOTAL: u64 = 2_653_821_304;
const DECIDER_TOTAL: u64 = 2_165_040_512 + 819_394_816 + 38_090_643;
const DEALER_TAGGER_TOTAL: u64 = 358_983_733 + 11_079;
const PACK_TOTAL: u64 = 2_653_821_304;
const GIB: u64 = 1 << 30;

/// The first frame id the album uses (`IMG_4200.CR3` is frame 1000).
const FIRST_ID: i64 = 1000;

// ---- paths (mockPaths.mjs) ----------------------------------------------

/// `windows` or `unix`: how the mock writes paths on this machine.
fn mock_os() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else {
        "unix"
    }
}

fn mock_join(os: &str, parts: &[&str]) -> String {
    let sep = if os == "windows" { '\\' } else { '/' };
    let mut kept: Vec<String> = Vec::new();
    for (index, part) in parts.iter().filter(|p| !p.is_empty()).enumerate() {
        let trimmed = if index == 0 {
            part.trim_end_matches(['\\', '/']).to_string()
        } else {
            part.trim_matches(['\\', '/']).to_string()
        };
        if index == 0 || !trimmed.is_empty() {
            kept.push(trimmed);
        }
    }
    kept.join(&sep.to_string())
}

fn mock_home(os: &str) -> &'static str {
    if os == "windows" {
        "C:\\Users\\you"
    } else {
        "/home/photographer"
    }
}

fn mock_pictures(os: &str) -> String {
    mock_join(os, &[mock_home(os), "Pictures"])
}

/// The album's folder, optionally with one file in it.
fn album_path(os: &str, year: &str, month: &str, name: &str, file: Option<&str>) -> String {
    let pictures = mock_pictures(os);
    match file {
        Some(file) => mock_join(os, &[&pictures, year, month, name, file]),
        None => mock_join(os, &[&pictures, year, month, name]),
    }
}

fn album_file(os: &str, file: &str) -> String {
    album_path(os, "2026", "10", "Challenge Bathurst", Some(file))
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs() as i64)
        .unwrap_or(0)
}

// ---- the browser mock's seeds (mock.ts makeDb) ---------------------------

struct Db {
    jobs: Vec<Value>,
    frames: Vec<Value>,
    dets: Vec<Value>,
    known: Vec<Value>,
    settings: Value,
    dealer_car_info: HashMap<i64, conrod_core::dealer::DealerCarInfo>,
    identify_vram: Option<Value>,
    identify_skipped: bool,
    /// The exports of this run, as the finished tasks they left.
    exports: Vec<Value>,
    /// The presets this run imported into Conrod's own library, as
    /// `presets_list` rows (the two it starts with included).
    library_presets: Vec<Value>,
    /// The preset an album was last given: its id, name and program.
    remembered_preset: Option<(String, String, String)>,
}

/// `mockSizes`'s per-model facts, in whole bytes: the engine sends counts, not
/// fractions, and the typed bridge structs read `i64`.
fn size_facts(model: &str, size: &str) -> (u64, u64) {
    match (model, size) {
        ("spotter", "best") => (1_834_427_520 + 819_394_784, 3_758_096_384),
        ("spotter", _) => (1_107_410_272 + 819_394_784, 2_952_790_016),
        ("decider", "best") => (2_165_040_512 + 819_394_816, 4_563_402_752),
        _ => (1_357_800_832 + 445_053_152, 3_543_348_019),
    }
}

/// The browser mock's default settings object, merged over the engine's own
/// defaults so every field a settings screen reads is present.
pub(crate) fn mock_settings() -> Value {
    let mut settings = serde_json::to_value(Settings::default()).unwrap_or_else(|_| json!({}));
    let service = |id: &str, provider: &str, model: &str| {
        json!({
            "id": id, "provider": provider, "model": model, "host": "",
            "api_key": "oc_sk_live_7f3a", "key_kind": "auto", "enabled": true, "reasoning": false,
        })
    };
    // Several small objects: one `json!` this size trips the macro's
    // recursion limit.
    let parts = [
        json!({
            "scan_profile": "motorsport", "detect_conf": 0.35, "min_box_fraction": 0.04,
            "max_vehicles_per_frame": 8, "include_cars": true, "include_bikes": true,
            "include_trucks": false,
            "vlm_pack": "vehicles", "model_size": "auto",
            "sharp_at": 0.8, "blurred_below": 0.5, "blur_strictness": "moderate",
            "entry_list": "", "entry_fast_path": true, "entry_fast_path_confidence": 0.84,
            "entry_group": "", "number_reader": "roundel", "roundel_threshold": 0.68,
            "auto_reject_below_stars": 3, "auto_pick_min_stars": 3, "cull_blurred": true,
            "cull_exposure": true, "burst_gap": 1.5,
        }),
        json!({
            "read_plates": true, "read_numbers": true, "read_text": true,
            "use_vlm": true, "vlm_provider": "ollama", "vlm_model": "qwen2.5vl:7b",
            "vlm_host": "http://localhost:11434", "vlm_extra_hosts": "", "vlm_api_key": "",
            "vlm_timeout": 120,
            "vlm_services": [service("vlm-opencode", "opencode", "glm-5.3-flash")],
            "moments_services": [service("moments-opencode", "opencode", "jev-1.13")],
            "use_decider": false,
        }),
        json!({
            "moments_strategy": "round_robin", "moments_vlm_fallback": true,
            "moments_threshold": 0.85,
            "vlm_strategy": "round_robin", "vlm_reasoning": false, "use_quality_score": true,
            "use_dealer_tagger": false, "dealer_drive_side": "rhd", "dealer_tagger_tta": "auto",
            "workflow_mode": "both", "identify_scope": "keepers",
            "identify_ocr": true, "identify_decision": true,
            "identify_vision_workers": 2, "identify_decision_workers": 1,
        }),
        json!({
            "use_known_vehicles": true,
            "write_rating": true, "write_label": true,
            "overwrite_rating": false, "overwrite_label": false,
            "write_caption": true, "overwrite_caption": false, "write_plate_keyword": true,
            "write_sidecar_for_raw": true, "keyword_prefix": "conrod", "close_to_tray": false,
            "check_model_updates": true,
            "high_star_label": "Green", "mid_star_label": "Yellow", "low_star_label": "Red",
            "greycard_sync": false,
        }),
    ];
    if let Some(target) = settings.as_object_mut() {
        for part in parts {
            if let Value::Object(source) = part {
                for (key, value) in source {
                    target.insert(key, value);
                }
            }
        }
    }
    apply_settings_override(&mut settings);
    settings
}

/// Snapshot aid: `--set key=json` overrides the mock's settings so a page can
/// be captured in a state a click would otherwise have to reach. Set once,
/// before the mock engine opens.
static SETTINGS_OVERRIDE: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

pub fn set_settings_override(sets: Vec<String>) {
    let _ = SETTINGS_OVERRIDE.set(sets);
}

fn apply_settings_override(settings: &mut Value) {
    let Some(sets) = SETTINGS_OVERRIDE.get() else {
        return;
    };
    let Some(map) = settings.as_object_mut() else {
        return;
    };
    for pair in sets {
        let Some((key, raw)) = pair.split_once('=') else {
            eprintln!("Conrod: --set {pair}: expected key=value");
            continue;
        };
        // JSON first ("false", "3", "[\"ocr\"]"), else the plain words.
        let value = serde_json::from_str(raw)
            .unwrap_or_else(|_| Value::String(raw.trim_matches('"').to_string()));
        map.insert(key.trim().to_string(), value);
    }
}

/// The browser mock's album (`makeDb`): frames, their detections, the four
/// albums, the known cars and the settings.
fn make_db(frames: usize, images: &Library, os: &str) -> Db {
    let count = frames.max(8);
    let mut album_frames = Vec::with_capacity(count);
    let mut dets = Vec::with_capacity(count);
    for i in 0..count {
        let [make, model, colour, team, no, plate] = CARS[i % CARS.len()];
        // A few cars carry several colours, so the split swatch has something
        // to draw: two, and three.
        let colour = match i % 8 {
            1 => "white, red",
            5 => "black / yellow / blue",
            _ => colour,
        };
        // Burst 2 is all soft (two stars or less) and has no engine pick.
        let soft = i / 5 == 2;
        let id = FIRST_ID + i as i64;
        let rating = if soft {
            0.6 + ((i * 7) % 6) as f64 / 100.0
        } else {
            0.5 + ((i * 37) % 48) as f64 / 100.0
        };
        let cx = 0.38 + ((i * 13) % 25) as f64 / 100.0;
        let s = 0.5 + ((i * 7) % 20) as f64 / 100.0;
        let read = i % 4 != 3;
        let clutter = if i == 3 {
            0.18
        } else if i % 3 == 0 {
            0.85 + ((i * 11) % 9) as f64 / 100.0
        } else {
            0.4 + ((i * 17) % 24) as f64 / 100.0
        };
        let manual_stars = if soft {
            None
        } else if i % 9 == 4 {
            Some(5)
        } else if i % 11 == 6 {
            Some(2)
        } else {
            None
        };
        let catalog_label = if i % 7 == 3 {
            Some("green")
        } else if i % 11 == 2 {
            Some("red")
        } else {
            None
        };
        let moments = if i % 7 == 3 {
            Some(
                json!({
                    "backend": "decider", "strength": 0.9,
                    "readings": [
                        { "tag": "tyre_smoke", "p": 0.93, "calibrated": true },
                        { "tag": "flames", "p": 0.62, "calibrated": true },
                    ],
                })
                .to_string(),
            )
        } else {
            None
        };
        album_frames.push(json!({
            "id": id,
            "path": album_file(os, &format!("IMG_{}.CR3", 4200 + i)),
            "status": if i > count - 4 { "pending" } else { "done" },
            "thumb_path": images.thumb(id),
            "preview_path": images.view(id),
            "width": FRAME_WIDTH, "height": FRAME_HEIGHT, "rating": rating,
            "manual_stars": manual_stars,
            "rejected": if i % 13 == 8 { 1 } else { 0 },
            "picked": if i % 17 == 5 { 1 } else { 0 },
            "burst_key": i / 5,
            "taken_at": 1_760_000_000.0 + (i * 3 + (i / 5) * 9) as f64,
            "error": null,
            "catalog_label": catalog_label,
            "moments": moments,
            "comp_placement": 0.52 + ((i * 23) % 42) as f64 / 100.0,
            "comp_mode": COMP_MODES[i % 3],
            "comp_balance_x": (((i * 13 + 15) % 40) as f64 - 20.0) / 100.0,
            "comp_balance_y": (((i * 19 + 10) % 40) as f64 - 20.0) / 100.0,
            "comp_symmetry": ((i * 29) % 80) as f64 / 100.0,
            "comp_clutter": clutter,
            "comp_lines": i % 5,
            "comp_subject_share": 0.18 + ((i * 13) % 45) as f64 / 100.0,
        }));
        dets.push(json!({
            "id": 5000 + i as i64,
            "image_id": id,
            "cls": "car",
            "crop_path": images.crop(id),
            "x1": (cx - s / 2.0) * FRAME_WIDTH as f64,
            "y1": 0.38 * FRAME_HEIGHT as f64,
            "x2": (cx + s / 2.0) * FRAME_WIDTH as f64,
            "y2": 0.74 * FRAME_HEIGHT as f64,
            "sharpness": rating,
            "panning": if i % 3 == 0 { 1 } else { 0 },
            "number": if read { Some(no) } else { None },
            "plate": if read { Some(plate) } else { None },
            "cull_reason": if rating < 0.6 { Some("Motion blur") } else { None },
            "rating": rating,
            "rating_verdict": if rating >= 0.8 { "good" } else if rating >= 0.6 { "fair" } else { "poor" },
            "sharp_end": if i % 3 != 0 { "even" } else if i % 2 == 0 { "left" } else { "right" },
            "attributes": if read {
                json!({ "make": make, "model": model, "colour": colour, "team": team, "race_number": no, "plate": plate }).to_string()
            } else {
                "{}".to_string()
            },
            "burst_pick": if soft { 0 } else if i % 5 == 0 { 1 } else { 0 },
            "region_type": "vehicle",
            "read_at": if read { Some(1_789_000_000) } else { None },
            "reviewed": 0,
        }));
    }
    let job = |id: i64,
               label: &str,
               year: &str,
               month: &str,
               name: &str,
               status: &str,
               total: i64,
               done: i64,
               created_at: i64| {
        json!({
            "id": id, "label": label,
            "root": album_path(os, year, month, name, None),
            "status": status, "total": total, "done": done, "created_at": created_at,
        })
    };
    let jobs = vec![
        job(
            1,
            "Challenge Bathurst",
            "2026",
            "10",
            "Challenge Bathurst",
            "done",
            1284,
            1284,
            1_789_000_000,
        ),
        job(
            2,
            "Island Classic",
            "2026",
            "08",
            "Island Classic",
            "done",
            612,
            612,
            1_786_000_000,
        ),
        job(
            3,
            "Hillclimb Sprint Day",
            "2026",
            "09",
            "Hillclimb Sprint",
            "scanning",
            120,
            62,
            1_789_900_000,
        ),
        job(
            4,
            "Summer Twilight Meet",
            "2026",
            "07",
            "Twilight Meet",
            "stopped",
            340,
            118,
            1_783_000_000,
        ),
    ];
    // An album scanned before the line went up: it keeps the line it had.
    let mut jobs = jobs;
    jobs[1]["settings_json"] = json!(json!({ "auto_reject_below_stars": 2 }).to_string());
    let known = mock_known();
    Db {
        jobs,
        frames: album_frames,
        dets,
        known,
        settings: mock_settings(),
        dealer_car_info: HashMap::new(),
        identify_vram: None,
        identify_skipped: false,
        exports: Vec::new(),
        library_presets: mock_library_seed(),
        remembered_preset: Some((
            "xmp:mock-track-warm".to_string(),
            "Track Warm".to_string(),
            "lightroom".to_string(),
        )),
    }
}

// ---- the ingest simulator (mockIngest.ts) -------------------------------

const LANES: usize = 6;
const DETECTORS: usize = 2;
const VISION_WORKERS: usize = 3;
const GROUP_S: f64 = 3.0;
const PICK_S: f64 = 3.0;
const CAR_S: f64 = 5.0;
/// A subject's number takes this long to read, and a photo to be judged. Both
/// go on beside the naming, one after another.
const NUMBER_S: f64 = 0.4;
const JUDGE_S: f64 = 2.4;
const JUDGED: usize = 8;
/// What the mock's photos are judged to show.
const MOMENT_TAGS: [(&str, &str); 4] = [
    ("drift", "Drifting"),
    ("dust", "Dust"),
    ("wheel_lift", "Wheel lift"),
    ("close_racing", "Close racing"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LaneStep {
    Read,
    Decode,
    Detect,
    Sharpness,
    Persist,
}

const SCAN_STEPS: [LaneStep; 5] = [
    LaneStep::Read,
    LaneStep::Decode,
    LaneStep::Detect,
    LaneStep::Sharpness,
    LaneStep::Persist,
];

impl LaneStep {
    fn index(self) -> usize {
        SCAN_STEPS
            .iter()
            .position(|step| *step == self)
            .unwrap_or(0)
    }

    fn word(self) -> &'static str {
        match self {
            LaneStep::Read => "read",
            LaneStep::Decode => "decode",
            LaneStep::Detect => "detect",
            LaneStep::Sharpness => "sharpness",
            LaneStep::Persist => "persist",
        }
    }

    /// `STEP_STAGE` in `ingest.mjs`: the flowchart node this step belongs to.
    fn stage(self) -> &'static str {
        match self {
            LaneStep::Read | LaneStep::Decode => "read",
            LaneStep::Detect => "detect",
            LaneStep::Sharpness | LaneStep::Persist => "sharpness",
        }
    }

    /// `STAGE_META` in `mockIngest.ts`.
    fn meta(self) -> (&'static str, &'static str, &'static str, u32) {
        match self.stage() {
            "read" => ("Read", "RAW preview decoder", "CPU", LANES as u32),
            "detect" => ("Detect", "yolo11s-960.onnx", "DirectML", DETECTORS as u32),
            _ => ("Sharpness", "edge blur · subject crop", "CPU", LANES as u32),
        }
    }

    fn duration(self, k: usize) -> f64 {
        let base = match self {
            LaneStep::Read => 0.5,
            LaneStep::Decode => 0.6,
            LaneStep::Detect => 1.2,
            LaneStep::Sharpness => 0.8,
            LaneStep::Persist => 0.3,
        };
        base * (0.8 + ((k * 7) % 9) as f64 / 20.0)
    }
}

struct Lane {
    k: Option<usize>,
    step: LaneStep,
    start: f64,
    waiting: Option<&'static str>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Scan,
    Group,
    Pick,
    Vision,
    Done,
    Stopped,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Ingest,
    Identify,
}

/// The car's place in the mock picture, as fractions of the frame.
fn car_box(k: usize) -> [f64; 4] {
    let i = k % 24;
    let cx = 0.38 + ((i * 13) % 25) as f64 / 100.0;
    let s = 0.5 + ((i * 7) % 20) as f64 / 100.0;
    [cx - s / 2.0, 0.39, cx + s / 2.0, 0.77]
}

fn frame_boxes(k: usize) -> Vec<LiveBox> {
    let x2 = car_box(k)[2];
    let mut boxes = vec![LiveBox {
        cls: "car".into(),
        conf: (0.78 + ((k * 11) % 21) as f64 / 100.0) as f32,
        bbox: car_box(k).map(|value| value as f32),
    }];
    if k.is_multiple_of(5) {
        boxes.push(LiveBox {
            cls: "person".into(),
            conf: (0.46 + ((k * 3) % 12) as f64 / 100.0) as f32,
            bbox: [
                (x2 + 0.03f64).min(0.9) as f32,
                0.52,
                (x2 + 0.09f64).min(0.97) as f32,
                0.76,
            ],
        });
    }
    boxes
}

fn frame_af(k: usize) -> Option<[f64; 4]> {
    if k % 6 == 5 {
        return None;
    }
    let [x1, _, x2, _] = car_box(k);
    let cx = x1 + (x2 - x1) * 0.32;
    Some([cx - 0.06, 0.47, cx + 0.06, 0.58])
}

fn frame_af_kind(k: usize) -> AfKind {
    if k % 9 == 4 {
        AfKind::Grid
    } else {
        AfKind::Point
    }
}

fn verdict_of(k: usize) -> &'static str {
    if k % 11 == 7 {
        "blurred"
    } else if k % 5 == 3 {
        "soft"
    } else {
        "sharp"
    }
}

fn stars_of(k: usize) -> u8 {
    match verdict_of(k) {
        "blurred" => 1,
        "soft" => 2,
        _ => 3 + (k % 3) as u8,
    }
}

fn pan_of(k: usize) -> bool {
    verdict_of(k) != "blurred" && k % 7 == 2
}

fn clamp01(value: f64) -> f64 {
    value.clamp(0.0, 1.0)
}

fn file_name(k: usize) -> String {
    format!("IMG_{}.CR3", 4200 + k)
}

/// The same timeline `mockIngest.ts` plays: one clock, six scan lanes, then
/// group, pick and three vision workers.
struct Ingest {
    job_id: i64,
    mode: Mode,
    total: usize,
    cars: usize,
    lanes: Vec<Lane>,
    /// Every result in the order it came: its kind and its frame. `scan_feed`
    /// hands them out.
    results: Vec<(&'static str, usize)>,
    t: f64,
    next: usize,
    finished: usize,
    rate: f64,
    paused: bool,
    group_t: f64,
    pick_t: f64,
    vision_t: f64,
    phase: Phase,
    over: bool,
    started_at: f64,
    /// How the run ended, for the album row: `Some(true)` done, `Some(false)`
    /// stopped. Taken once by the clock thread.
    ended: Option<bool>,
    images: Arc<Library>,
}

impl Ingest {
    fn new(job_id: i64, mode: Mode, total: usize, cars: usize, images: Arc<Library>) -> Ingest {
        Ingest {
            job_id,
            mode,
            total,
            cars,
            lanes: (0..LANES)
                .map(|_| Lane {
                    k: None,
                    step: LaneStep::Read,
                    start: 0.0,
                    waiting: None,
                })
                .collect(),
            results: Vec::new(),
            t: 0.0,
            next: 0,
            finished: 0,
            rate: 0.0,
            paused: false,
            group_t: 0.0,
            pick_t: 0.0,
            vision_t: 0.0,
            phase: if mode == Mode::Identify {
                Phase::Vision
            } else {
                Phase::Scan
            },
            over: false,
            started_at: now_seconds(),
            ended: None,
            images,
        }
    }

    fn slot_free(&self, step: LaneStep) -> bool {
        let limit = if step == LaneStep::Detect {
            DETECTORS
        } else {
            1
        };
        self.lanes
            .iter()
            .filter(|lane| lane.k.is_some() && lane.step == step && lane.waiting.is_none())
            .count()
            < limit
    }

    fn enter(&mut self, lane: usize, step: LaneStep) {
        let blocked = match step {
            LaneStep::Detect if !self.slot_free(LaneStep::Detect) => Some("detector"),
            _ => None,
        };
        let lane = &mut self.lanes[lane];
        lane.step = step;
        lane.start = self.t;
        lane.waiting = blocked;
    }

    fn finish(&mut self, lane: usize) {
        let Some(k) = self.lanes[lane].k else {
            return;
        };
        self.results.push(("photo", k));
        self.finished += 1;
        self.lanes[lane].k = None;
    }

    /// The vision phase as a pure function of its own clock: worker w holds car
    /// w, w + 3, w + 6 …
    fn vision_done(&self) -> usize {
        (0..self.cars)
            .filter(|&k| Self::named_from(k) + CAR_S <= self.vision_t)
            .count()
    }

    /// When a worker takes car `k`.
    fn named_from(k: usize) -> f64 {
        (k % VISION_WORKERS) as f64 * 0.9 + (k / VISION_WORKERS) as f64 * CAR_S
    }

    /// How many of `items` that take `each` seconds are through by now.
    fn through(&self, each: f64, items: usize) -> usize {
        ((self.vision_t / each) as usize).min(items)
    }

    fn judged(&self) -> usize {
        JUDGED.min(self.total)
    }

    /// Note what finished in the vision phase since its clock stood at `before`.
    fn note_answers(&mut self, before: f64) {
        let after = self.vision_t;
        let ends = |at: f64| before < at && at <= after;
        for k in 0..self.cars {
            if ends((k + 1) as f64 * NUMBER_S) {
                self.results.push(("number", k));
            }
            if ends(Self::named_from(k) + CAR_S) {
                self.results.push(("name", k));
            }
        }
        for k in 0..self.judged() {
            if ends((k + 1) as f64 * JUDGE_S) {
                self.results.push(("moment", k));
            }
        }
    }

    /// `scan_feed`: what came after `a.after`, as the engine words it.
    fn feed(&self, a: &Value) -> Value {
        const FIRST: usize = 1_000_000;
        let kinds: Vec<&str> = a["kinds"]
            .as_array()
            .map(|kinds| kinds.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let after = (get_i64(a, "after").max(0) as usize).saturating_sub(FIRST);
        let mut items: Vec<Value> = self
            .results
            .iter()
            .enumerate()
            .skip(after)
            .filter(|(_, (kind, _))| kinds.is_empty() || kinds.contains(kind))
            .map(|(at, (kind, k))| self.result(FIRST + at + 1, kind, *k))
            .collect();
        let limit = a["limit"].as_u64().unwrap_or(60) as usize;
        items.drain(..items.len().saturating_sub(limit));
        json!({ "jobId": self.job_id, "items": items, "last": FIRST + self.results.len() })
    }

    fn result(&self, seq: usize, kind: &str, k: usize) -> Value {
        let id = FIRST_ID + k as i64;
        let [make, model, colour, team, number, plate] = CARS[k % CARS.len()];
        let mut item = json!({
            "seq": seq, "kind": kind, "imageId": id, "file": file_name(k),
            "thumbPath": self.images.thumb(id),
        });
        let more = match kind {
            "photo" | "moment" => {
                let subjects: Vec<Value> = frame_boxes(k)
                    .iter()
                    .enumerate()
                    .map(|(at, found)| {
                        json!({
                            "id": 9000 + (k + at * 1000) as i64, "cls": found.cls,
                            "person": found.cls == "person", "conf": found.conf, "box": found.bbox,
                        })
                    })
                    .collect();
                if kind == "photo" {
                    json!({
                        "stars": stars_of(k), "verdict": verdict_of(k), "panning": pan_of(k),
                        "subjects": subjects,
                    })
                } else {
                    let mut readings: Vec<Value> = MOMENT_TAGS
                        .iter()
                        .enumerate()
                        .map(|(at, (tag, label))| {
                            json!({ "tag": tag, "label": label, "p": noise(k, at) })
                        })
                        .filter(|reading| reading["p"].as_f64() >= Some(0.3))
                        .collect();
                    readings.sort_by(|a, b| b["p"].as_f64().partial_cmp(&a["p"].as_f64()).unwrap());
                    json!({ "subjects": subjects, "readings": readings })
                }
            }
            _ => json!({
                "id": 9000 + k as i64, "cls": "car", "person": false, "box": car_box(k),
                "cropPath": self.images.crop(id), "number": number,
                "numberConf": 0.62 + ((k * 7) % 36) as f64 / 100.0,
                "plate": k.is_multiple_of(2).then_some(plate), "plateConf": 0.8,
                "title": format!("{make} {model}"), "colour": colour, "team": team,
                "description": null,
            }),
        };
        if let (Some(item), Value::Object(more)) = (item.as_object_mut(), more) {
            item.extend(more);
        }
        item
    }

    fn lane_frame(&self, lane: &Lane) -> LiveFrame {
        let Some(k) = lane.k else {
            return LiveFrame::new(0, "");
        };
        let at = lane.step.index();
        let fraction = if lane.waiting.is_some() {
            0.0
        } else {
            clamp01((self.t - lane.start) / lane.step.duration(k))
        };
        let mut frame = LiveFrame::new(FIRST_ID + k as i64, &file_name(k));
        frame.step = lane.step.word().into();
        if at >= 2 || (at == 1 && fraction > 0.6) {
            frame.thumb_url = Some(self.images.thumb(FIRST_ID + k as i64));
        }
        let boxes = frame_boxes(k);
        if at > 2 {
            frame.boxes = Some(boxes);
        } else if at == 2 && lane.waiting.is_none() {
            frame.boxes = Some(
                boxes
                    .into_iter()
                    .enumerate()
                    .filter(|(index, _)| fraction > 0.3 + *index as f64 * 0.35)
                    .map(|(_, item)| item)
                    .collect(),
            );
        }
        let af = frame_af(k);
        if let Some(af) = af {
            if at > 3 || (at == 3 && fraction > 0.2) {
                frame.af = Some(af);
                frame.af_kind = Some(frame_af_kind(k));
            }
        }
        if at > 3 || (at == 3 && fraction > 0.6) {
            frame.stars = Some(stars_of(k));
            frame.verdict = Some(verdict_of(k).into());
            frame.panning = Some(pan_of(k));
        }
        frame
    }

    /// A subject or a photo the vision phase has in hand, `seconds` in.
    fn asked(&self, k: usize, step: &str, since: f64) -> (LiveFrame, f64) {
        let id = FIRST_ID + k as i64;
        let mut frame = LiveFrame::new(id, &file_name(k));
        frame.step = step.into();
        frame.thumb_url = Some(self.images.thumb(id));
        if step != "judge" {
            frame.detection_id = Some(9000 + k as i64);
            frame.crop_url = Some(self.images.crop(id));
        }
        (frame, self.vision_t - since)
    }

    /// One worker as the engine reports it: with what it has in hand and for
    /// how many seconds, or at rest.
    fn worker(&self, stage: &str, index: usize, hand: Option<(LiveFrame, f64)>) -> WorkerLane {
        let paused = self.paused && hand.is_some();
        WorkerLane {
            stage: stage.into(),
            worker_index: index as u32,
            lane: 0,
            state: match hand {
                None => "done",
                Some(_) if paused => "paused",
                Some(_) => "working",
            }
            .into(),
            waiting_for: paused.then(|| "paused".into()),
            last_report_at: ((self.started_at + self.t) * 1000.0) as i64,
            file: hand.as_ref().map(|(frame, _)| frame.file.clone()),
            step: hand.as_ref().map(|(frame, _)| frame.step.clone()),
            ms_in_step: hand
                .as_ref()
                .map_or(0.0, |(_, seconds)| (seconds * 1000.0).round()),
            current: hand.map(|(frame, _)| frame),
        }
    }

    fn workers(&self) -> Vec<WorkerLane> {
        let mut out: Vec<WorkerLane> = self
            .lanes
            .iter()
            .enumerate()
            .map(|(at, lane)| {
                let hand = lane.k.map(|_| (self.lane_frame(lane), self.t - lane.start));
                let stage = lane.k.map_or("read", |_| lane.step.stage());
                let mut worker = self.worker(stage, at, hand);
                if !self.paused {
                    worker.waiting_for = lane.waiting.map(str::to_owned);
                }
                worker
            })
            .collect();
        if self.phase == Phase::Vision {
            let read = self.through(NUMBER_S, self.cars);
            let judged = self.through(JUDGE_S, self.judged());
            out.push(self.worker(
                "identify:ocr",
                0,
                (read < self.cars).then(|| self.asked(read, "ocr", read as f64 * NUMBER_S)),
            ));
            out.push(
                self.worker(
                    "identify:decision",
                    0,
                    (judged < self.judged())
                        .then(|| self.asked(judged, "judge", judged as f64 * JUDGE_S)),
                ),
            );
            for worker in 0..VISION_WORKERS {
                let hand = (worker..self.cars)
                    .step_by(VISION_WORKERS)
                    .map(|k| (k, Self::named_from(k)))
                    .find(|(_, from)| (*from..*from + CAR_S).contains(&self.vision_t))
                    .map(|(k, from)| self.asked(k, "vision", from));
                out.push(self.worker("identify:vision", worker, hand));
            }
        }
        for (at, worker) in out.iter_mut().enumerate() {
            worker.lane = at as u32;
        }
        out
    }

    fn scan(&self, state: &str) -> ScanProgress {
        let workers = self.workers();
        let node = |id: &str,
                    label: &str,
                    (model, device): (&str, &str),
                    (done, total): (usize, usize),
                    crew: usize,
                    busy: usize,
                    rate: f64| {
            let left = total.saturating_sub(done);
            StageNode {
                id: id.into(),
                label: label.into(),
                model: model.into(),
                device: device.into(),
                workers_total: crew as u32,
                workers_busy: busy as u32,
                queue_len: 0,
                done: done as u64,
                total: total as u64,
                errors: 0,
                status: if total > 0 && left == 0 {
                    "done"
                } else if busy > 0 || done > 0 {
                    "running"
                } else {
                    "pending"
                }
                .into(),
                error: None,
                skip_consequence: None,
                parked: false,
                rate_per_s: if busy > 0 {
                    (rate * 100.0).round() / 100.0
                } else {
                    0.0
                },
                eta_s: (busy > 0 && rate > 0.05).then(|| left as f64 / rate),
            }
        };
        // A run that only reads has no part in what a scan does before that.
        let reading = self.mode == Mode::Identify;
        let busy = |stage: &str| {
            workers
                .iter()
                .filter(|worker| {
                    worker.stage == stage
                        && worker.state == "working"
                        && worker.waiting_for.is_none()
                })
                .count()
        };
        let beyond = |from: usize| {
            let lanes = self.lanes.iter();
            self.finished
                + lanes
                    .filter(|lane| lane.k.is_some() && lane.step.index() >= from)
                    .count()
        };
        let passed = [beyond(2), beyond(3), beyond(4)];
        let of_album = |clock: f64, whole: f64| (clock / whole * self.total as f64) as usize;
        let grouped = of_album(self.group_t, GROUP_S);
        let picked = of_album(self.pick_t, PICK_S);
        let read = self.through(NUMBER_S, self.cars);
        let judged = self.through(JUDGE_S, self.judged());
        let named = self.vision_done();
        // How many subjects there are is known when their turn comes.
        let known = |items: usize| {
            if matches!(self.phase, Phase::Vision | Phase::Done) {
                items
            } else {
                0
            }
        };

        let mut stages: Vec<StageNode> = [LaneStep::Read, LaneStep::Detect, LaneStep::Sharpness]
            .into_iter()
            .zip(passed)
            .map(|(step, done)| {
                let (label, model, device, crew) = step.meta();
                let id = step.stage();
                node(
                    id,
                    label,
                    (model, device),
                    (done, self.total),
                    crew as usize,
                    busy(id),
                    self.rate,
                )
            })
            .collect();
        for (id, label, model, items, crew, each) in [
            (
                "identify:ocr",
                "Identify · OCR",
                "plate + OCR readers",
                (read, known(self.cars)),
                1,
                NUMBER_S,
            ),
            (
                "identify:decision",
                "Identify · Decision",
                "local decision model",
                (judged, known(self.judged())),
                1,
                JUDGE_S,
            ),
            (
                "identify:vision",
                "Identify · Vision",
                "qwen2.5vl:7b via Ollama",
                (named, known(self.cars)),
                VISION_WORKERS,
                CAR_S / VISION_WORKERS as f64,
            ),
        ] {
            stages.push(node(
                id,
                label,
                (model, "ollama"),
                items,
                crew,
                busy(id),
                1.0 / each,
            ));
        }
        for (id, label, model, done, phase, whole) in [
            (
                "group",
                "Group",
                "EXIF time + similarity",
                grouped,
                Phase::Group,
                GROUP_S,
            ),
            ("pick", "Pick", "keeper ranker", picked, Phase::Pick, PICK_S),
        ] {
            stages.push(node(
                id,
                label,
                (model, "CPU"),
                (done, self.total),
                1,
                usize::from(self.phase == phase),
                self.total as f64 / whole,
            ));
        }

        let on = match self.phase {
            Phase::Scan => "detect",
            Phase::Group => "group",
            Phase::Pick => "pick",
            _ if read < self.cars => "identify:ocr",
            _ if judged < self.judged() => "identify:decision",
            _ => "identify:vision",
        };
        let index = stages.iter().position(|stage| stage.id == on).unwrap_or(0);
        let head = stages[index].clone();

        // In seconds, as the engine counts it: a photo is through the six lanes
        // every 0.57 s.
        let photos = self.total as f64 * 0.57;
        let naming = match self.cars {
            0 => 0.0,
            cars => Self::named_from(cars - 1) + CAR_S,
        };
        if reading {
            for stage in stages
                .iter_mut()
                .filter(|stage| !stage.id.starts_with("identify:"))
            {
                stage.status = "skipped".into();
                (stage.done, stage.total) = (0, 0);
            }
        }
        let before = if reading {
            0.0
        } else {
            photos + GROUP_S + PICK_S
        };
        let whole = before + naming;
        let spent = photos * passed.iter().sum::<usize>() as f64 / (self.total.max(1) * 3) as f64
            + self.group_t
            + self.pick_t
            + self.vision_t.min(naming);
        let share = if state == "done" {
            1.0
        } else {
            clamp01(spent / whole)
        };
        let people = passed[1].div_ceil(5);
        let found = Found {
            subjects: (passed[1] + people) as u64,
            cars: passed[1] as u64,
            people: people as u64,
            soft: (0..self.finished)
                .filter(|k| verdict_of(*k) != "sharp")
                .count() as u64,
            numbers: read.min(CARS.len()) as u64,
            plates: read.div_ceil(2).min(CARS.len() / 2) as u64,
            bursts: (grouped as f64 / 5.5).round() as u64,
            keepers: (picked as f64 / 8.0).round() as u64,
            tagged_angles: 0,
            needs_check: 0,
            plates_visible: 0,
            angle_groups: 0,
        };
        ScanProgress {
            job_id: self.job_id,
            workflow_id: None,
            state: state.into(),
            reading,
            paused: self.paused,
            finishing: false,
            stage: on.into(),
            stage_index: index as u32,
            stage_count: stages.len() as u32,
            done: head.done,
            total: head.total,
            rate_per_s: head.rate_per_s,
            eta_s: head.eta_s,
            found,
            pipeline: Pipeline { stages, workers },
            overall: Overall {
                done: (share * 1000.0).round(),
                total: 1000.0,
                fraction: share,
                eta_s: (state == "running").then_some(whole - spent),
                eta_confident: self.finished >= 8,
            },
            drive: Some("fast".into()),
            waiting: if state == "running" {
                mock_waiting()
            } else {
                None
            },
        }
    }

    fn advance(&mut self, dt: f64) {
        self.t += dt;
        match self.phase {
            Phase::Scan => {
                for lane in 0..self.lanes.len() {
                    if self.lanes[lane].k.is_none() {
                        if self.next < self.total && self.t >= lane as f64 * 0.4 {
                            self.lanes[lane].k = Some(self.next);
                            self.next += 1;
                            self.enter(lane, LaneStep::Read);
                        }
                        continue;
                    }
                    if self.lanes[lane].waiting.is_some() {
                        let step = self.lanes[lane].step;
                        if self.slot_free(step) {
                            self.lanes[lane].waiting = None;
                            self.lanes[lane].start = self.t;
                        }
                        continue;
                    }
                    let k = self.lanes[lane].k.unwrap_or(0);
                    if self.t - self.lanes[lane].start < self.lanes[lane].step.duration(k) {
                        continue;
                    }
                    let at = self.lanes[lane].step.index();
                    if at >= SCAN_STEPS.len() - 1 {
                        self.finish(lane);
                    } else {
                        self.enter(lane, SCAN_STEPS[at + 1]);
                    }
                }
                if self.finished >= self.total && self.lanes.iter().all(|lane| lane.k.is_none()) {
                    self.phase = Phase::Group;
                }
            }
            Phase::Group => {
                self.group_t += dt;
                if self.group_t >= GROUP_S {
                    self.group_t = GROUP_S;
                    self.phase = Phase::Pick;
                }
            }
            Phase::Pick => {
                self.pick_t += dt;
                if self.pick_t >= PICK_S {
                    self.pick_t = PICK_S;
                    if self.cars > 0 {
                        self.phase = Phase::Vision;
                    } else {
                        self.conclude(Some(true), None);
                    }
                }
            }
            Phase::Vision => {
                let before = self.vision_t;
                self.vision_t += dt;
                self.note_answers(before);
                if self.vision_done() >= self.cars {
                    let scan = (self.mode == Mode::Ingest).then_some(true);
                    self.conclude(scan, Some(true));
                }
            }
            Phase::Done | Phase::Stopped => {}
        }
    }

    fn step(&mut self, seconds: f64) {
        if self.paused || self.over {
            return;
        }
        let before = self.finished;
        let mut left = seconds;
        while left > 1e-6 && !self.over {
            let dt = left.min(0.1);
            self.advance(dt);
            left -= dt;
        }
        if seconds > 0.0 {
            self.rate = self.rate * 0.85 + ((self.finished - before) as f64 / seconds) * 0.15;
        }
    }

    /// End the run. `scan`/`identify` say whether that part of it ended `done`
    /// (`true`) or `stopped` (`false`); `None` leaves it alone.
    fn conclude(&mut self, scan: Option<bool>, identify: Option<bool>) {
        if self.over {
            return;
        }
        self.over = true;
        let stopped = scan == Some(false) || identify == Some(false);
        self.phase = if stopped { Phase::Stopped } else { Phase::Done };
        self.ended = Some(!stopped);
    }

    fn stop(&mut self) {
        let scan = (self.mode == Mode::Ingest).then_some(false);
        let identify =
            (self.mode == Mode::Identify || self.phase == Phase::Vision).then_some(false);
        if scan.is_some() || identify.is_some() {
            self.conclude(scan, identify);
        }
    }

    fn cancel_vision(&mut self) {
        if self.phase == Phase::Vision {
            let scan = (self.mode == Mode::Ingest).then_some(true);
            self.conclude(scan, Some(false));
        }
    }

    fn info(&self) -> (Phase, bool, usize, usize, String) {
        let in_vision = self.phase == Phase::Vision;
        let done = if in_vision {
            self.vision_done()
        } else {
            self.finished
        };
        let total = if in_vision { self.cars } else { self.total };
        let detail = if in_vision {
            "Reading cars".to_string()
        } else if let Some(lane) = self.lanes.iter().find(|lane| lane.k.is_some()) {
            file_name(lane.k.unwrap_or(0))
        } else {
            "Grouping".to_string()
        };
        (self.phase, self.paused, done, total, detail)
    }
}

fn now_seconds() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs_f64())
        .unwrap_or(0.0)
}

/// A deterministic 0..1 from two integers, so the same frame always gets the
/// same answer.
fn noise(k: usize, j: usize) -> f64 {
    let x = ((k as f64) * 12.9898 + (j as f64) * 78.233).sin() * 43758.5453;
    x - x.floor()
}

// ---- the shared state the pump reads ------------------------------------

struct Live {
    scan: Option<Value>,
    readings: Option<Value>,
    status: Option<Value>,
    revision: u64,
    last_status: Option<Value>,
}

/// One mock install in flight, advanced by the clock.
struct Install {
    id: String,
    done: u64,
    total: u64,
    error: Option<String>,
    step: u64,
}

struct Inner {
    db: Db,
    ingest: Option<Ingest>,
    install: Option<Install>,
    checking_until: Option<Instant>,
    checked_at: i64,
    /// Status words the per-stage controls forced onto the live flowchart.
    forced_stage: BTreeMap<String, String>,
    vision_installed: bool,
    decision_installed: bool,
    dealer_tagger_installed: bool,
    installed_packs: BTreeSet<String>,
    sizes_installed: BTreeMap<String, BTreeSet<String>>,
    updated: Option<Value>,
    os: &'static str,
}

/// The mock engine. `--mock` builds one and the window never learns the
/// difference.
pub struct Mock {
    frames_param: Option<usize>,
    page: String,
    images: Arc<Library>,
    inner: Mutex<Inner>,
    live: Mutex<Live>,
}

impl Mock {
    /// The engine `--mock` runs: an invented album of `frames` frames (the
    /// browser mock's 64 when `--frames` is absent) and, for the pages the
    /// browser mock started a run on, the ingest simulator.
    pub fn new(frames: Option<usize>, page: &str) -> Arc<Mock> {
        SLOW_START.get_or_init(std::time::Instant::now);
        let root = std::env::temp_dir().join("conrod-mock").join("images");
        let count = frames.unwrap_or(64).max(8);
        let images = Library::new(root, FIRST_ID, count);
        let os = mock_os();
        let mut db = make_db(count, &images, os);
        // A look at the reject line note on the album the page opens on.
        if let Some(job) = std::env::var("CONROD_MOCK_OLD_LINE_ALBUM")
            .ok()
            .and_then(|id| id.parse::<i64>().ok())
        {
            if let Some(at) = position(&db.jobs, "id", job) {
                db.jobs[at]["settings_json"] =
                    json!(json!({ "auto_reject_below_stars": 2 }).to_string());
            }
        }
        let inner = Inner {
            db,
            ingest: None,
            install: None,
            checking_until: None,
            checked_at: unix_now() - 3 * 3600,
            forced_stage: BTreeMap::new(),
            vision_installed: false,
            decision_installed: false,
            dealer_tagger_installed: false,
            installed_packs: ["vehicles".to_string()].into_iter().collect(),
            sizes_installed: [
                (
                    "spotter".to_string(),
                    ["best".to_string()].into_iter().collect(),
                ),
                (
                    "decider".to_string(),
                    ["best".to_string()].into_iter().collect(),
                ),
            ]
            .into_iter()
            .collect(),
            updated: None,
            os,
        };
        let mock = Arc::new(Mock {
            frames_param: frames,
            page: page.to_string(),
            images,
            inner: Mutex::new(inner),
            live: Mutex::new(Live {
                scan: None,
                readings: None,
                status: None,
                revision: 0,
                last_status: None,
            }),
        });
        mock.prime_live();
        let clock = mock.clone();
        std::thread::Builder::new()
            .name("conrod-mock-clock".into())
            .spawn(move || {
                let mut last = Instant::now();
                loop {
                    std::thread::sleep(Duration::from_millis(250));
                    let now = Instant::now();
                    let dt = now.duration_since(last).as_secs_f64().min(0.5);
                    last = now;
                    clock.tick_clock(dt);
                }
            })
            .expect("a thread for the mock clock");
        mock
    }

    /// The folder the mock's JPEGs live in, so a test can eyeball them.
    #[allow(dead_code)]
    pub fn images(&self) -> &Arc<Library> {
        &self.images
    }

    fn lock_inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn lock_live(&self) -> std::sync::MutexGuard<'_, Live> {
        self.live.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// The first snapshots: a finished start-up and the idle status.
    fn prime_live(&self) {
        let inner = self.lock_inner();
        let status = status_value(
            &inner.db,
            inner.ingest.as_ref(),
            &self.model_updates(&inner),
        );
        let mut live = self.lock_live();
        live.status = Some(status.clone());
        live.last_status = Some(status);
    }

    fn tick_clock(&self, dt: f64) {
        let mut inner = self.lock_inner();
        if let Some(ingest) = inner.ingest.as_mut() {
            ingest.step(dt);
            if let Some(done) = ingest.ended.take() {
                let id = ingest.job_id;
                if let Some(job) = inner.db.jobs.iter_mut().find(|job| job["id"] == json!(id)) {
                    job["status"] = json!(if done { "done" } else { "stopped" });
                    if done {
                        let total = job["total"].as_i64().unwrap_or(0);
                        job["done"] = json!(total);
                    }
                }
            }
        }
        self.advance_install(&mut inner);
        if let Some(until) = inner.checking_until {
            if Instant::now() >= until {
                inner.checking_until = None;
                inner.checked_at = unix_now();
            }
        }
        let run = inner.ingest.as_ref().map(|ingest| {
            let state = match (ingest.over, ingest.phase) {
                (false, _) => "running",
                (true, Phase::Stopped) => "stopped",
                (true, _) => "done",
            };
            let mut value = serde_json::to_value(ingest.scan(state)).unwrap_or(Value::Null);
            apply_forced(&mut value, &inner.forced_stage);
            (ingest.mode, value)
        });
        let (scan, readings) = match run {
            Some((Mode::Ingest, run)) => (Some(run), None),
            Some((Mode::Identify, run)) => (None, Some(json!([run]))),
            None => (None, None),
        };
        let status = status_value(
            &inner.db,
            inner.ingest.as_ref(),
            &self.model_updates(&inner),
        );
        drop(inner);
        let mut live = self.lock_live();
        live.scan = scan;
        live.readings = readings;
        if live.last_status.as_ref() != Some(&status) {
            live.revision += 1;
            live.last_status = Some(status.clone());
        }
        let mut stamped = status;
        stamped["revision"] = json!(live.revision);
        live.status = Some(stamped);
    }

    /// The model-update summary `modelUpdatesSnapshot()` builds.
    fn model_updates(&self, inner: &Inner) -> Value {
        let enabled = inner.db.settings["check_model_updates"] != json!(false);
        json!({
            "enabled": enabled,
            "checking": inner.checking_until.is_some(),
            "checkedAt": inner.checked_at,
            "error": null,
            "updates": [],
            "waiting": 0,
            "updated": inner.updated,
        })
    }

    fn advance_install(&self, inner: &mut Inner) {
        let Some(install) = inner.install.as_mut() else {
            return;
        };
        if install.error.is_some() {
            return;
        }
        install.done = (install.done + install.step).min(install.total);
        if install.done < install.total {
            return;
        }
        let id = inner
            .install
            .take()
            .map(|install| install.id)
            .unwrap_or_default();
        if id == "builtin-vision" {
            inner.vision_installed = true;
        } else if id == "decider" {
            inner.decision_installed = true;
        } else if id == "dealer-tagger" {
            inner.dealer_tagger_installed = true;
        } else if let Some(pack) = id.strip_prefix("pack:") {
            inner.installed_packs.insert(pack.to_string());
        } else if let Some(rest) = id.strip_prefix("size:") {
            let mut parts = rest.split(':');
            let model = parts.next().unwrap_or_default().to_string();
            let size = parts.next().unwrap_or_default().to_string();
            inner.sizes_installed.entry(model).or_default().insert(size);
        }
    }

    fn start_install(&self, inner: &mut Inner, id: &str, fail: bool) {
        let (total, step) = if let Some(rest) = id.strip_prefix("size:") {
            let mut parts = rest.split(':');
            let (bytes, _) = size_facts(
                parts.next().unwrap_or("spotter"),
                parts.next().unwrap_or("best"),
            );
            (bytes, bytes / 40)
        } else if let Some(rest) = id.strip_prefix("update:") {
            (
                if rest == "spotter" {
                    2_750_000_000
                } else {
                    1_270_000_000
                },
                (if rest == "spotter" {
                    2_750_000_000
                } else {
                    1_270_000_000
                }) / 40,
            )
        } else if id == "builtin-vision" {
            (VISION_TOTAL, VISION_TOTAL / 40)
        } else if id == "decider" {
            (DECIDER_TOTAL, DECIDER_TOTAL / 40)
        } else if id == "dealer-tagger" {
            (DEALER_TAGGER_TOTAL, DEALER_TAGGER_TOTAL / 40)
        } else {
            (PACK_TOTAL, PACK_TOTAL / 40)
        };
        let fail_at = fail.then(|| (total as f64 * 0.3).round() as u64);
        inner.install = Some(Install {
            id: id.to_string(),
            done: 0,
            total,
            error: fail_at.map(|_| {
                format!(
                    "Not enough disk space for the model: it needs {:.1} GB free, but only 66 MB is left. Free some space and try again.",
                    total as f64 / GIB as f64
                )
            }),
            step: step.max(1),
        });
    }

    fn start_ingest(&self, inner: &mut Inner, job_id: i64, mode: Mode) {
        if inner.ingest.as_ref().is_some_and(|ingest| !ingest.over) {
            return;
        }
        let total = match mode {
            Mode::Ingest => self.frames_param.unwrap_or(60).max(12),
            Mode::Identify => self.frames_param.unwrap_or(60).max(12),
        };
        let cars = 12;
        if mode == Mode::Ingest {
            if let Some(job) = inner
                .db
                .jobs
                .iter_mut()
                .find(|job| job["id"] == json!(job_id))
            {
                job["status"] = json!("scanning");
                job["total"] = json!(total);
                job["done"] = json!(0);
            }
        }
        inner.ingest = Some(Ingest::new(job_id, mode, total, cars, self.images.clone()));
    }
}

/// Overlay the per-stage controls' status words onto a live scan snapshot.
fn apply_forced(value: &mut Value, forced: &BTreeMap<String, String>) {
    let Some(stages) = value
        .get_mut("pipeline")
        .and_then(|pipeline| pipeline.get_mut("stages"))
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    for stage in stages {
        let id = stage["id"].as_str().unwrap_or_default().to_string();
        if let Some(word) = forced.get(&id) {
            stage["status"] = json!(word);
        }
    }
}

/// `status(db)` in `mock.ts`: the task list, log and queue the Activity popover
/// reads.
/// The identify stages the mock's settings switch off (`--set
/// identify_ocr=false`), the way the engine's album rows and live feed say it.
fn off_stages(settings: &Value) -> Vec<&'static str> {
    [
        ("ocr", "identify_ocr"),
        ("decision", "identify_decision"),
        ("vision", "use_vlm"),
    ]
    .into_iter()
    .filter(|(_, key)| settings.get(*key) == Some(&json!(false)))
    .map(|(stage, _)| stage)
    .collect()
}

fn status_value(db: &Db, ingest: Option<&Ingest>, updates: &Value) -> Value {
    let waiting = updates["waiting"].as_i64().unwrap_or(0);
    if let Some(ingest) = ingest.filter(|ingest| !ingest.over) {
        let (phase, paused, done, total, detail) = ingest.info();
        let state = if paused { "paused" } else { "running" };
        let job_label = db
            .jobs
            .iter()
            .find(|job| job["id"] == json!(ingest.job_id))
            .and_then(|job| job["label"].as_str())
            .unwrap_or("album")
            .to_string();
        if ingest.mode == Mode::Identify || phase == Phase::Vision {
            return json!({
                "tasks": [{
                    "id": 11,
                    "label": format!("Identifying · album {}", ingest.job_id),
                    "detail": detail,
                    "state": state, "done": done, "total": total, "eta": null, "error": null,
                }],
                "log": [format!("Reading {job_label} subjects")],
                "activeJob": if ingest.mode == Mode::Ingest { json!(ingest.job_id) } else { Value::Null },
                "operations": [format!("Identifying:{}", ingest.job_id)],
                "queue": [],
                "modelUpdates": waiting,
            });
        }
        let scan = ingest.scan("running");
        return json!({
            "tasks": [{
                "id": 9,
                "label": format!("Scanning {job_label}"),
                "detail": detail,
                "state": state, "done": done, "total": total, "eta": scan.overall.eta_s, "error": null,
            }],
            "log": ["scan started"],
            "activeJob": ingest.job_id,
            "operations": [],
            "queue": [],
            "modelUpdates": waiting,
        });
    }
    let mut tasks = vec![json!({
        "id": 1, "label": "Identify Challenge Bathurst", "detail": "Done", "state": "done",
        "done": 300, "total": 300, "eta": null, "error": null,
    })];
    tasks.extend(db.exports.iter().cloned());
    json!({
        "tasks": tasks,
        "log": ["12:02:11 scan finished", "12:04:40 identified 300 subjects"],
        "activeJob": null,
        "operations": [],
        "queue": [],
        "modelUpdates": waiting,
    })
}

// ---- the calls ----------------------------------------------------------

fn get_i64(value: &Value, key: &str) -> i64 {
    value
        .get(key)
        .and_then(|value| value.as_i64().or_else(|| value.as_f64().map(|n| n as i64)))
        .unwrap_or(0)
}

/// An album's reject line, the library's, and the album's earlier one.
fn reject_lines(db: &Db, job: i64) -> (i64, i64, Option<i64>) {
    let global = get_i64(&db.settings, "auto_reject_below_stars");
    let stored: Value = position(&db.jobs, "id", job)
        .and_then(|at| db.jobs[at]["settings_json"].as_str())
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or(Value::Null);
    let here = stored
        .get("auto_reject_below_stars")
        .and_then(Value::as_i64)
        .unwrap_or(global);
    let previous = stored
        .pointer("/recull_previous/auto_reject_below_stars")
        .and_then(Value::as_i64);
    (here, global, previous)
}

fn position(items: &[Value], key: &str, wanted: i64) -> Option<usize> {
    items.iter().position(|item| get_i64(item, key) == wanted)
}

fn user_profile(settings: &Value) -> UserProfile {
    let map = settings
        .get("user_profile")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    UserProfile::from_map(&map)
}

/// `overridesOf(map)`.
fn overrides(map: Option<&Value>) -> Overrides {
    let Some(Value::Object(map)) = map else {
        return Overrides::default();
    };
    let clean: Map<String, Value> = map
        .iter()
        .filter(|(key, _)| Feature::parse(key).is_some())
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    Overrides::from_map(&clean)
}

/// `profileDefaults(userProfile, preset)`.
fn profile_defaults(settings: &Value, preset: ShootPreset) -> Overrides {
    user_profile(settings).defaults_for(preset)
}

fn preset_of(word: &str) -> ShootPreset {
    ShootPreset::parse(word)
}

impl Mock {
    fn review_payload(&self, job: i64) -> ReviewPayload {
        let inner = self.lock_inner();
        let frames = inner
            .db
            .frames
            .iter()
            .map(|frame| {
                let id = get_i64(frame, "id");
                let burst_pick = inner
                    .db
                    .dets
                    .iter()
                    .filter(|det| get_i64(det, "image_id") == id && get_i64(det, "burst_pick") == 1)
                    .map(|det| get_i64(det, "burst_pick"))
                    .max()
                    .or_else(|| frame.get("burst_pick").and_then(Value::as_i64));
                ReviewFrame {
                    id,
                    path: frame["path"].as_str().unwrap_or_default().to_string(),
                    status: frame["status"].as_str().unwrap_or_default().to_string(),
                    thumb_path: text(frame, "thumb_path"),
                    preview_path: text(frame, "preview_path"),
                    width: frame.get("width").and_then(Value::as_i64),
                    height: frame.get("height").and_then(Value::as_i64),
                    rating: frame.get("rating").and_then(Value::as_f64),
                    rejected: get_i64(frame, "rejected"),
                    picked: get_i64(frame, "picked"),
                    burst_key: frame.get("burst_key").and_then(Value::as_i64),
                    taken_at: frame.get("taken_at").and_then(Value::as_f64),
                    error: text(frame, "error"),
                    manual_stars: frame.get("manual_stars").and_then(Value::as_i64),
                    burst_pick,
                    moments: text(frame, "moments"),
                    comp_placement: frame.get("comp_placement").and_then(Value::as_f64),
                    comp_mode: text(frame, "comp_mode"),
                    comp_balance_x: frame.get("comp_balance_x").and_then(Value::as_f64),
                    comp_balance_y: frame.get("comp_balance_y").and_then(Value::as_f64),
                    comp_symmetry: frame.get("comp_symmetry").and_then(Value::as_f64),
                    comp_clutter: frame.get("comp_clutter").and_then(Value::as_f64),
                    comp_lines: frame.get("comp_lines").and_then(Value::as_i64),
                    comp_subject_share: frame.get("comp_subject_share").and_then(Value::as_f64),
                    catalog_label: text(frame, "catalog_label"),
                    ..ReviewFrame::default()
                }
            })
            .collect();
        let detections = inner
            .db
            .dets
            .iter()
            .map(|det| ReviewDetection {
                id: get_i64(det, "id"),
                image_id: get_i64(det, "image_id"),
                cls: text(det, "cls"),
                crop_path: text(det, "crop_path"),
                x1: det.get("x1").and_then(Value::as_f64),
                y1: det.get("y1").and_then(Value::as_f64),
                x2: det.get("x2").and_then(Value::as_f64),
                y2: det.get("y2").and_then(Value::as_f64),
                sharpness: det.get("sharpness").and_then(Value::as_f64),
                panning: det.get("panning").and_then(Value::as_i64),
                number: text(det, "number"),
                plate: text(det, "plate"),
                cull_reason: text(det, "cull_reason"),
                attributes: text(det, "attributes"),
                burst_pick: det.get("burst_pick").and_then(Value::as_i64),
                region_type: text(det, "region_type"),
                reviewed: get_i64(det, "reviewed"),
                read_at: det.get("read_at").and_then(Value::as_f64),
                rejected: get_i64(det, "rejected"),
                stars: det.get("stars").and_then(Value::as_i64),
                rating: det.get("rating").and_then(Value::as_f64),
                rating_verdict: text(det, "rating_verdict"),
                sharp_end: text(det, "sharp_end"),
                ..ReviewDetection::default()
            })
            .collect();
        let job_row = inner.db.jobs.iter().find(|row| get_i64(row, "id") == job);
        let job_settings: Option<Value> = job_row
            .and_then(|row| row.get("settings_json"))
            .and_then(Value::as_str)
            .and_then(|text| serde_json::from_str::<Value>(text).ok());
        let preset_word = job_settings
            .as_ref()
            .and_then(|s| s.get("scan_profile"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                job_row
                    .and_then(|row| row.get("scan_profile"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| {
                inner
                    .db
                    .settings
                    .get("scan_profile")
                    .and_then(Value::as_str)
            })
            .unwrap_or("motorsport");
        let mut settings: Settings =
            serde_json::from_value(inner.db.settings.clone()).unwrap_or_default();
        if let Some(own) = job_settings.as_ref().and_then(Value::as_object) {
            if let Some(on) = own.get("use_dealer_tagger").and_then(Value::as_bool) {
                settings.use_dealer_tagger = on;
            }
            if let Some(mode) = own.get("workflow_mode").and_then(Value::as_str) {
                settings.workflow_mode = mode.to_string();
            }
        }
        let workflow = preset_of(preset_word).workflow(&settings);
        let dealer_car_info = inner
            .db
            .dealer_car_info
            .get(&job)
            .cloned()
            .or_else(|| workflow.is_single_vehicle().then(Default::default));
        ReviewPayload {
            frames,
            detections,
            taste_head: false,
            newest_after_id: 0,
            dealer_checklist: None,
            dealer_car_info,
            workflow: Some(workflow),
        }
    }

    /// What an export puts into each file, by the engine's own rule. The files
    /// of every third photo are behind until one has run.
    fn write_preview(&self, job: i64, compare: bool) -> Value {
        let payload = self.review_payload(job);
        let (settings, written) = {
            let inner = self.lock_inner();
            let settings: Settings =
                serde_json::from_value(inner.db.settings.clone()).unwrap_or_default();
            (settings, !inner.db.exports.is_empty())
        };
        let mut subjects: HashMap<i64, Vec<ReviewDetection>> = HashMap::new();
        for detection in payload.detections {
            subjects
                .entry(detection.image_id)
                .or_default()
                .push(detection);
        }
        let verdicts = verdict::verdicts(&payload.frames, &subjects);
        let mut changed = 0;
        let photos: Vec<Value> = payload
            .frames
            .iter()
            .zip(verdicts)
            .map(|(frame, verdict)| {
                let stars = Some(verdict::frame_stars(frame)).filter(|stars| *stars > 0);
                let change = !written && frame.id % 3 == 0;
                changed += i64::from(change);
                let read = subjects.get(&frame.id).and_then(|own| own.first());
                let attributes: Value = read
                    .and_then(|own| own.attributes.as_deref())
                    .and_then(|text| serde_json::from_str(text).ok())
                    .unwrap_or(Value::Null);
                let mut keywords: Vec<String> = ["make", "model", "team"]
                    .iter()
                    .filter_map(|key| attributes[*key].as_str())
                    .filter(|word| !word.is_empty())
                    .map(str::to_string)
                    .collect();
                keywords.extend(read.and_then(|own| own.number.clone()));
                if verdict == verdict::Verdict::Keeper {
                    keywords.push("Pick".into());
                }
                json!({
                    "id": frame.id,
                    "name": frame.path.rsplit(['/', '\\']).next(),
                    "thumb": frame.thumb_path,
                    "verdict": verdict,
                    "stars": stars.filter(|_| verdict != verdict::Verdict::Rejected),
                    "label": metadata::label_for(verdict, stars, &settings),
                    "keywords": keywords,
                    "caption": null,
                    "change": compare.then_some(change),
                    "keeps": [],
                })
            })
            .collect();
        json!({
            "photos": photos, "changed": compare.then_some(changed), "beside": payload.frames.len(),
            "stars": settings.write_rating, "label": settings.write_label,
            "caption": settings.write_caption,
        })
    }

    /// `localRows()`: the local model rows, shaped like `models_status`.
    fn local_rows(&self, inner: &Inner) -> Value {
        let decider_ready = inner.decision_installed;
        let vision = inner.vision_installed;
        let dealer_tagger = inner.dealer_tagger_installed;
        json!([
            { "id": "detector", "name": "Detector", "file": "yolo26m-960.onnx", "ready": true, "downloaded": true, "available": true },
            { "id": "similarity", "name": "Similarity", "file": "dinov2-small-quantized.onnx", "ready": true, "downloaded": true, "available": true },
            { "id": "plates", "name": "Plates", "file": "yolo-v9-t-640-license-plates-end2end.onnx", "ready": true, "downloaded": true, "available": true },
            { "id": "text", "name": "Text (OCR)", "file": "ch_PP-OCRv4_det_infer.onnx", "ready": true, "downloaded": true, "available": true },
            { "id": "roundel", "name": "Roundel (race numbers)", "file": "number_det_v5.onnx", "ready": true, "downloaded": true, "available": true },
            { "id": "exiftool", "name": "ExifTool", "file": "exiftool", "ready": true, "downloaded": true, "available": true },
            {
                "id": "decider", "name": "Decision model", "file": "conrod-decider-2b-v4-q8_0.gguf",
                "ready": decider_ready, "downloaded": decider_ready, "optional": true,
                "total_bytes": 2_165_040_512u64 + 819_394_816, "vramBytes": 4_563_402_752u64,
                "available": true,
                "detail": if decider_ready { "Ready" } else { "Not installed yet." },
            },
            {
                "id": "builtin-vision", "name": "Spotter 2B (built-in)", "file": "conrod-spotter-2b-v4-q8_0.gguf",
                "assets": ["conrod-spotter-2b-v4-q8_0.gguf", "mmproj-conrod-spotter-2b-v4-f16.gguf"],
                "bytes": VISION_TOTAL, "total_bytes": VISION_TOTAL, "vramBytes": 3_758_096_384u64,
                "ready": vision, "downloaded": vision, "optional": true, "available": true,
                "detail": if vision { "On this PC." } else { "Not downloaded yet (2.5 GB)." },
            },
            {
                "id": "quality", "name": "Quality", "file": "nima-mobilenet-technical.onnx",
                "ready": false, "downloaded": false, "optional": true, "available": false,
                "detail": "Not available yet: no pinned source to download it from.",
            },
            {
                "id": "dealer-tagger", "name": "Dealership shot tagger (Experimental)", "file": "dealer_tagger_pespatial_v0.1.onnx",
                "assets": ["dealer_tagger_pespatial_v0.1.onnx", "dealer_tagger_pespatial_v0.1.config.json"],
                "bytes": DEALER_TAGGER_TOTAL, "total_bytes": DEALER_TAGGER_TOTAL,
                "ready": dealer_tagger, "downloaded": dealer_tagger, "optional": true, "experimental": true, "available": true,
                "detail": if dealer_tagger {
                    "Experimental · On this PC (assist-prefill for dealership stock)."
                } else {
                    "Experimental · Auto-downloaded on Dealership stock scans (342 MB)."
                },
            },
        ])
    }

    /// `packCatalogue()`.
    fn packs(&self, inner: &Inner) -> Value {
        let packs = [
            (
                "vehicles",
                "Cars and bikes",
                vec!["cars", "motorcycles", "trucks", "buses"],
                true,
            ),
            (
                "people",
                "People",
                vec!["people", "pets"],
                // Published in the mock, as React's mock marks it
                // (`frontend/src/lib/mock.ts:57`), so the card can show an
                // installed reader and a missing one at the same time.
                true,
            ),
            (
                "sport",
                "Sport",
                vec!["athletes", "ball", "horse and rider"],
                false,
            ),
            ("wildlife", "Wildlife", vec!["birds", "mammals"], false),
            (
                "architecture",
                "Buildings",
                vec!["rooms", "exteriors", "defects"],
                false,
            ),
            ("general", "General reader", vec!["anything"], false),
        ];
        Value::Array(
            packs
                .iter()
                .map(|(pack, name, reads, published)| {
                    let id = format!("pack:{pack}");
                    let downloaded = inner.installed_packs.contains(*pack);
                    let running = inner.install.as_ref().filter(|install| install.id == id);
                    let done = running.map(|install| install.done).unwrap_or(0);
                    let total = if *published { PACK_TOTAL } else { 0 };
                    json!({
                        "id": id, "name": name, "file": format!("{pack}.gguf"),
                        "ready": downloaded, "downloaded": downloaded, "optional": true,
                        "available": published,
                        "assets": if *published {
                            vec![format!("{pack}.gguf"), format!("mmproj-{pack}.gguf")]
                        } else {
                            Vec::new()
                        },
                        "bytes": if downloaded { 0 } else { total.saturating_sub(done) },
                        "total_bytes": total,
                        "pack": pack, "reads": reads, "licence": "Apache-2.0",
                        "source": "https://huggingface.co/kapsikkum",
                        "version": "v1", "published": published,
                        "vramBytes": 3_758_096_384u64, "progressId": format!("pack:{pack}"),
                        "isStock": false,
                        "detail": if !*published {
                            "Not trained yet."
                        } else if downloaded {
                            "On this PC."
                        } else {
                            "Not downloaded yet (2.7 GB)."
                        },
                    })
                })
                .collect(),
        )
    }

    /// `mockSizes()`: what each built-in model's sizes are, fit and chosen.
    fn sizes(&self, inner: &Inner) -> Value {
        let word = inner.db.settings["model_size"].as_str().unwrap_or("auto");
        let choice = if word == "best" || word == "small" {
            word
        } else {
            "auto"
        };
        let free = 7_623_566_950u64;
        let pick = |model: &str, sizes: &[&'static str]| -> Option<String> {
            sizes
                .iter()
                .find(|size| size_facts(model, size).1 <= free)
                .map(|size| size.to_string())
        };
        let one = |model: &str| {
            let have = inner.sizes_installed.get(model);
            let is_set = |size: &str| have.is_some_and(|set| set.contains(size));
            let both = is_set("best") && is_set("small");
            let active: Option<String> = if both {
                Some(match choice {
                    "small" => "small".into(),
                    "best" => "best".into(),
                    _ => pick(model, &["best", "small"]).unwrap_or_else(|| "small".into()),
                })
            } else if is_set("best") {
                Some("best".into())
            } else if is_set("small") {
                Some("small".into())
            } else {
                None
            };
            let shared = if model == "spotter" && have.is_some_and(|set| !set.is_empty()) {
                819_394_784
            } else {
                0
            };
            let install = if choice == "best" || choice == "small" {
                Some(choice.to_string())
            } else {
                pick(model, &["best", "small"])
            };
            let options: Vec<Value> = ["best", "small"]
                .iter()
                .map(|size| {
                    let (download, vram) = size_facts(model, size);
                    json!({
                        "size": size, "installed": is_set(size),
                        "downloadBytes": download,
                        "missingBytes": if is_set(size) { 0 } else { download - shared },
                        "vramBytes": vram,
                        "fits": vram <= free,
                        "progressId": format!("size:{model}:{size}"),
                    })
                })
                .collect();
            json!({
                "id": model, "active": active,
                "recommended": pick(model, &["best", "small"]),
                "install": install, "options": options,
            })
        };
        json!({
            "choice": choice, "freeBytes": free,
            "spotter": one("spotter"), "decider": one("decider"),
        })
    }

    fn models_status(&self, inner: &Inner) -> Value {
        let packs = self.packs(inner);
        let published: Vec<Value> = packs
            .as_array()
            .map(|packs| {
                packs
                    .iter()
                    .filter(|pack| pack["published"] == json!(true))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        json!({
            "rows": self.local_rows(inner),
            "packs": published,
            "catalogue": packs,
            "queue": [],
            "install": inner.install.as_ref().map(|install| json!({
                "id": install.id, "done": install.done, "total": install.total, "error": install.error,
            })),
            "identifyVram": inner.db.identify_vram,
            "updates": self.model_updates(inner),
            "sizes": self.sizes(inner),
        })
    }

    fn decider_status(&self) -> Value {
        json!({
            "state": "ready", "enabled": true, "installed": true, "needs_install": false,
            "download_bytes": 0,
            "gpu": { "name": "NVIDIA GeForce RTX 3070 Ti Laptop GPU", "total": 8 * GIB, "free": 7_623_566_950u64 },
            "needs": 4_563_402_752u64,
            "message": "Ready", "install": null,
        })
    }
}

/// One string column, absent when null or empty (what `rows_compact` did).
fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

impl EngineApi for Mock {
    fn call(&self, action: &str, args: Value) -> anyhow::Result<Value> {
        // The commands a button or a sheet waits on, slowed on request to look
        // at their loading states (before the lock, so nothing else waits).
        if matches!(
            action,
            "shoot_stats"
                | "global_stats"
                | "openrouter_check"
                | "openCodeCheck"
                | "install_models"
        ) {
            slow("CONROD_MOCK_SLOW_CALL_MS");
        }
        if action == "write_preview" {
            let compare = args["compare"].as_bool().unwrap_or(true);
            if compare {
                slow("CONROD_MOCK_SLOW_CALL_MS");
            }
            return Ok(self.write_preview(get_i64(&args, "jobId"), compare));
        }
        let mut inner = self.lock_inner();
        let os = inner.os;
        let a = args;
        Ok(match action {
            "watch_status" => json!({ "active": false, "jobId": null }),
            "set_watch" => a,
            // The folder picker: the mock answers with a folder of its own
            // instead of opening a dialog a test or a snapshot cannot close.
            "choose_folder" => json!(mock_join(
                os,
                &[&mock_pictures(os), "2026", "12", "Bathurst 108"]
            )),
            "cover" => {
                let job = get_i64(&a, "jobId").max(1);
                json!({ "path": self.images.thumb(FIRST_ID + job - 1) })
            }
            "models_status" => self.models_status(&inner),
            "check_model_updates" => {
                inner.checking_until = Some(Instant::now() + Duration::from_millis(1500));
                json!({ "checking": true })
            }
            "install_model_update" => {
                anyhow::bail!("That update is no longer offered. Check again for the latest.")
            }
            "health" => {
                let mut rows = self
                    .local_rows(&inner)
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                if let Some(services) = inner.db.settings["vlm_services"].as_array() {
                    for service in services
                        .iter()
                        .filter(|service| service["enabled"] == json!(true))
                    {
                        let provider = service["provider"].as_str().unwrap_or("vision");
                        let model = service["model"].as_str().unwrap_or("model");
                        rows.push(json!({
                            "id": service["id"],
                            "name": format!("{provider} ({model})"),
                            "file": "vlm", "ready": true,
                            "detail": format!("{model} available"),
                        }));
                    }
                }
                Value::Array(rows)
            }
            "decider_status" => self.decider_status(),
            "install_decider" => {
                self.start_install(&mut inner, "decider", false);
                json!({ "operation": "Installing decision model" })
            }
            "install_models" => {
                let ids: Vec<String> = a["ids"]
                    .as_array()
                    .map(|ids| {
                        ids.iter()
                            .filter_map(|id| id.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                if let Some(size) = ids.iter().find(|id| id.starts_with("size:")) {
                    self.start_install(&mut inner, size, false);
                    json!({ "operation": "Installing models", "queued": false })
                } else if let Some(pack) = ids.iter().find(|id| id.starts_with("pack:")) {
                    self.start_install(&mut inner, pack, false);
                    json!({ "operation": "Installing models", "queued": false })
                } else if ids
                    .iter()
                    .any(|id| id == conrod_core::models::DEALER_TAGGER_MODEL)
                {
                    self.start_install(&mut inner, "dealer-tagger", false);
                    json!({ "operation": "Installing models", "queued": false })
                } else {
                    self.start_install(&mut inner, "builtin-vision", false);
                    json!({ "operation": "Installing models" })
                }
            }
            "set_dealer_tag" => {
                let image_id = get_i64(&a, "imageId");
                let tag = a.get("tag").and_then(Value::as_str);
                let side = a.get("side").and_then(Value::as_str);
                let updated = tag.map(|t| {
                    let s = if conrod_core::dealer::is_side_required(t) {
                        side.map(str::to_string)
                    } else {
                        None
                    };
                    conrod_core::dealer::DealerTag {
                        tag: t.to_string(),
                        prob: 1.0,
                        side: s,
                        side_prob: None,
                        flags: conrod_core::dealer::DealerTagFlags::default(),
                        top3: vec![conrod_core::dealer::DealerTagCandidate {
                            tag: t.to_string(),
                            prob: 1.0,
                        }],
                        confirmed: true,
                    }
                });
                json!({ "imageId": image_id, "dealer_tag": updated })
            }
            "set_dealer_car_info" => {
                let job_id = get_i64(&a, "jobId");
                let incoming: conrod_core::dealer::DealerCarInfo = a
                    .get("info")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default();
                let existing = inner.db.dealer_car_info.get(&job_id).cloned();
                let plate = incoming.plate.trim().to_string();
                let plate_auto = !plate.is_empty()
                    && incoming.plate_auto
                    && existing
                        .as_ref()
                        .map(|ex| ex.plate == plate && ex.plate_auto)
                        .unwrap_or(true);
                let saved = conrod_core::dealer::DealerCarInfo {
                    plate,
                    plate_auto,
                    make: incoming.make.trim().to_string(),
                    model: incoming.model.trim().to_string(),
                    year: incoming.year.trim().to_string(),
                    odometer_km: incoming.odometer_km.trim().to_string(),
                    stock_no: incoming.stock_no.trim().to_string(),
                    notes: incoming.notes.trim().to_string(),
                };
                inner.db.dealer_car_info.insert(job_id, saved.clone());
                json!({ "jobId": job_id, "dealerCarInfo": saved })
            }
            "remove_model_size" => {
                let model = a["model"].as_str().unwrap_or_default().to_string();
                let size = a["size"].as_str().unwrap_or_default().to_string();
                let Some(have) = inner.sizes_installed.get(&model) else {
                    anyhow::bail!("There is no {size} {model} model.");
                };
                let other = if size == "best" { "small" } else { "best" };
                if !have.contains(other) {
                    anyhow::bail!(
                        "This is the only size on this PC. Download the other size first."
                    );
                }
                let active = self.sizes(&inner)[&model]["active"]
                    .as_str()
                    .map(str::to_owned);
                if active.as_deref() == Some(size.as_str()) {
                    anyhow::bail!(
                        "This size is in use. Choose the other size first, then remove this one."
                    );
                }
                if let Some(have) = inner.sizes_installed.get_mut(&model) {
                    have.remove(&size);
                }
                json!({ "model": model, "size": size, "removed": [] })
            }
            "remove_pack" => {
                let pack = a["pack"].as_str().unwrap_or_default().to_string();
                inner.installed_packs.remove(&pack);
                if inner.db.settings["vlm_pack"].as_str() == Some(pack.as_str()) {
                    inner.db.settings["vlm_pack"] = json!("auto");
                }
                json!({ "pack": pack, "removed": [] })
            }
            "cache_info" => json!({ "total": { "files": 64, "bytes": 3_200_000 } }),
            "check_update" => json!({
                "ok": true, "current": "0.0.0-mock", "latest": "0.0.1-mock",
                "newer": true, "installable": true,
            }),
            "ollama_models" => json!({
                "ok": true, "host": "http://127.0.0.1:11434", "online": true,
                "models": [
                    { "name": "qwen2.5vl:7b", "size": 5_969_245_856u64, "vision": true, "parameter_size": "8.3B" },
                    { "name": "qwen3-vl:8b", "size": 6_140_415_879u64, "vision": true, "parameter_size": "8.8B" },
                    { "name": "gemma4:12b", "size": 7_556_508_396u64, "vision": true, "parameter_size": "11.9B" },
                    { "name": "minicpm-v:8b", "size": 5_473_838_466u64, "vision": true, "parameter_size": "7.6B" },
                ],
            }),
            "provider_models" => {
                let provider = a["provider"].as_str().unwrap_or_default();
                json!({ "models": [], "error": format!("'{provider}' does not list models; type the model name") })
            }
            "decision_models" => {
                let provider = a["provider"].as_str().unwrap_or_default();
                json!({ "models": [], "freeText": true, "error": format!("'{provider}' does not list decision models") })
            }
            "openrouter_check" => {
                json!({ "ok": true, "label": "Conrod dev key", "limit": null, "usage": null })
            }
            "openCodeCheck" => json!({ "ok": true, "label": "OpenCode Console (JEV enabled)" }),
            "summary" => {
                let scanned = inner.db.frames.len();
                json!({
                    "images": { "scanned": scanned, "written": 0, "errors": 0 },
                    "counts": { "numbered": 48, "plated": 48, "to_review": 12 },
                })
            }
            "shoot_stats" => shoot_stats(inner.db.frames.len()),
            "global_stats" => global_stats(&inner.db.jobs),
            "lightroom_export" => {
                let name = format!("challenge-bathurst-{}", unix_now());
                json!({
                    "package": name,
                    "photos": inner.db.frames.len(),
                    "path": mock_join(os, &[mock_home(os), ".conrod", "bridge", "out", &format!("{name}.json")]),
                })
            }
            "lightroom_pending" => {
                if a["dir"].as_str().unwrap_or("in") != "in" {
                    json!({ "packages": [] })
                } else {
                    json!({
                        "packages": [
                            {
                                "name": "challenge-bathurst-1763600000", "album": "Challenge Bathurst",
                                "photos": inner.db.frames.len(), "age_s": 420,
                            },
                            {
                                "name": "island-classic-1763550000", "album": "Island Classic",
                                "photos": 37, "age_s": 7200,
                            },
                        ],
                    })
                }
            }
            "lightroom_import" => {
                let compared = inner.db.frames.len();
                let matched = (compared as f64 * 0.66).round() as i64;
                json!({
                    "matched": matched, "unmatched": compared as i64 - matched, "missing": 9,
                    "percent": (matched as f64 / compared.max(1) as f64 * 100.0).round() as i64,
                })
            }
            "import_marks" => {
                let source = a["source"].as_str().unwrap_or("lightroom");
                let compared = inner.db.frames.len();
                let matched = (compared as f64 * 0.66).round() as i64;
                json!({
                    "source": source,
                    "imported": matched,
                    "applied": matched,
                    "conflicts": 0,
                    "skipped": 0,
                    "matched": matched,
                    "unmatched": compared as i64 - matched,
                    "missing": 9,
                    "percent": (matched as f64 / compared.max(1) as f64 * 100.0).round() as i64,
                    "failed": 0,
                    "left": 0,
                })
            }
            "apply_catalog_marks" => json!({ "applied": 1, "conflicts": 0, "skipped": 0 }),
            // No requests wait in the mock's invented bridge; a demo run of
            // "Cull in Conrod" finds the sheet as it stands.
            "lightroom_requests" => json!({ "requests": [], "ready": [] }),
            "lightroom_requests_ack" => {
                json!({ "acked": a["files"].as_array().map(Vec::len).unwrap_or(0) })
            }
            "programs" => json!({
                "lightroom": {
                    "found": false,
                    "asked": inner.db.settings["use_lightroom"] == json!(true),
                    "plugin": false,
                },
                "greycard": {
                    "cli_found": true, "cli_version": "greycard 0.13.1", "ui_found": true,
                },
                "darktable": {
                    "found": false, "ui_found": false, "cli_found": false,
                },
            }),
            "open_in_greycard" => json!({ "ok": true }),
            "open_in_program" => json!({ "ok": true, "program": a["program"] }),
            "presets_keep" => json!({ "id": a["id"], "kept": true, "alreadyKept": false }),
            "presets_add_to" => json!({
                "ok": true,
                "clash": false,
                "target": a["target"],
                "path": "/mock/exported/preset",
                "instructions": "Done.",
            }),
            "presets_list" => {
                let job = a.get("jobId").and_then(Value::as_i64);
                let mut presets = mock_catalogue(&inner.db.library_presets);
                let mut remembered = Value::Null;
                if let (Some(_), Some((id, name, program))) = (job, &inner.db.remembered_preset) {
                    match presets.iter_mut().find(|p| p["id"] == json!(id)) {
                        Some(row) => row["remembered"] = json!(true),
                        None => presets.push(json!({
                            "id": id, "name": name, "group": "", "format": "xmp",
                            "origin": "library", "path": "", "detail": "",
                            "programs": ["lightroom", "greycard"], "removable": false,
                            "remembered": true, "available": false,
                        })),
                    }
                    mock_sort_presets(&mut presets);
                    remembered = json!({ "id": id, "name": name, "program": program });
                }
                let (picked, keepers) = match job {
                    Some(_) => (
                        inner
                            .db
                            .frames
                            .iter()
                            .filter(|f| get_i64(f, "picked") == 1 && get_i64(f, "rejected") == 0)
                            .count(),
                        mock_keeper_ids(&inner.db.frames, &inner.db.dets).len(),
                    ),
                    None => (0, 0),
                };
                json!({
                    "presets": presets,
                    "programs": mock_programs(),
                    "remembered": remembered,
                    "problems": [],
                    "pickedCount": picked,
                    "keeperCount": keepers,
                })
            }
            "presets_import" => {
                let replace = a["replace"] == json!(true);
                let paths: Vec<String> = a["paths"]
                    .as_array()
                    .map(|paths| {
                        paths
                            .iter()
                            .filter_map(|path| path.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                mock_import(&mut inner.db.library_presets, &paths, replace)
            }
            "presets_remove" => {
                let id = a["id"].as_str().unwrap_or("").to_string();
                match inner
                    .db
                    .library_presets
                    .iter()
                    .position(|p| p["id"] == json!(id))
                {
                    Some(at) => {
                        let row = inner.db.library_presets.remove(at);
                        json!({ "id": id, "removed": true, "path": row["path"] })
                    }
                    None => match mock_catalogue(&[]).iter().find(|p| p["id"] == json!(id)) {
                        Some(row) => {
                            let origin = row["origin"].as_str().unwrap_or_default();
                            let program = mock_programs()
                                .as_array()
                                .and_then(|all| all.iter().find(|p| p["id"] == json!(origin)))
                                .and_then(|p| p["name"].as_str().map(str::to_string))
                                .unwrap_or_else(|| origin.to_string());
                            anyhow::bail!(
                                "This preset is in {program}'s own folder and cannot be removed here"
                            )
                        }
                        None => anyhow::bail!(
                            "This preset is no longer there. Close this window and open it again"
                        ),
                    },
                }
            }
            "preset_apply" => {
                let job = get_i64(&a, "jobId").max(1);
                let scope_word = a["scope"]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                let selected: Vec<i64> = a["imageIds"]
                    .as_array()
                    .map(|ids| ids.iter().filter_map(Value::as_i64).collect())
                    .unwrap_or_default();
                let ids: Vec<i64> = match scope_word.as_str() {
                    "picked" | "hand_picked" => inner
                        .db
                        .frames
                        .iter()
                        .filter(|f| get_i64(f, "picked") == 1 && get_i64(f, "rejected") == 0)
                        .map(|f| get_i64(f, "id"))
                        .collect(),
                    "selected" | "selection" => selected.clone(),
                    "single" | "photo" | "image" => {
                        match a["imageId"].as_i64().or_else(|| selected.first().copied()) {
                            Some(id) => vec![id],
                            None => anyhow::bail!("Select a photo first"),
                        }
                    }
                    "keepers" | "keeper" | "" => mock_keeper_ids(&inner.db.frames, &inner.db.dets),
                    other => anyhow::bail!(
                        "Unknown preset scope {other:?}; use keepers, picked or selected"
                    ),
                };
                let known: std::collections::HashSet<i64> =
                    inner.db.frames.iter().map(|f| get_i64(f, "id")).collect();
                let total = ids.iter().filter(|id| known.contains(id)).count();
                let preset_id = a["presetId"].as_str().unwrap_or("").to_string();
                let program_id = a["program"].as_str().unwrap_or("").to_string();
                // Like the engine, the command answers at once with a task;
                // the counts live only in that task's words.
                let scope_for_words = scope_word.clone();
                let skipped = if a["includeEdited"] == json!(true) {
                    0
                } else {
                    total / 6
                };
                let outcome = mock_apply_words(
                    &inner.db.library_presets,
                    &preset_id,
                    &program_id,
                    (total, skipped),
                    &scope_for_words,
                );
                let id = 100 + inner.db.exports.len();
                let label = format!("Applying preset · album {job}");
                match outcome {
                    Ok((name, detail)) => {
                        if a["remember"] == json!(true) {
                            inner.db.remembered_preset = Some((preset_id, name, program_id));
                        }
                        inner.db.exports.push(json!({
                            "id": id, "label": label, "detail": detail, "state": "done",
                            "done": total, "total": total, "eta": null, "error": null,
                        }));
                    }
                    Err(error) => inner.db.exports.push(json!({
                        "id": id, "label": label, "detail": "", "state": "failed",
                        "done": 0, "total": total, "eta": null, "error": error,
                    })),
                }
                json!({ "operation": format!("Applying preset:{job}"), "task": id })
            }
            // The mock copies nothing: it reports the picks it was handed.
            // The engine finishes in a task whose detail carries these
            // counts; the mock answers with them at once, like the
            // greycard preset apply above.
            "copy_picks" => {
                let ids = a
                    .get("ids")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let job = get_i64(&a, "jobId");
                json!({
                    "operation": format!("Copying picks:{job}"),
                    "task": 950 + job,
                    "copied": ids.len(),
                    "alreadyThere": 0,
                    "failed": [],
                    "failedCount": 0,
                    "destination": a.get("destination").cloned().unwrap_or(Value::Null),
                    "total": ids.len(),
                    "neededBytes": 0,
                })
            }
            "write" => {
                let job = get_i64(&a, "jobId");
                let files = inner
                    .db
                    .frames
                    .iter()
                    .filter(|f| get_i64(f, "id") % 3 == 0)
                    .count();
                let files = if inner.db.exports.is_empty() {
                    files
                } else {
                    0
                };
                let total = inner.db.frames.len();
                let id = 100 + inner.db.exports.len();
                inner.db.exports.push(json!({
                    "id": id, "label": format!("Writing metadata · album {job}"),
                    "detail": format!("{files} of {total} files written"),
                    "state": "done", "done": total, "total": total, "eta": null, "error": null,
                }));
                json!({ "operation": format!("Writing metadata:{job}"), "task": id })
            }
            "rename_job" => {
                if let Some(at) = position(&inner.db.jobs, "id", get_i64(&a, "jobId")) {
                    let label = a["label"]
                        .as_str()
                        .filter(|l| !l.is_empty())
                        .unwrap_or("Album");
                    inner.db.jobs[at]["label"] = json!(label);
                }
                Value::Null
            }
            "bulk_edit" => {
                let ids: Vec<i64> = a["ids"]
                    .as_array()
                    .map(|ids| ids.iter().filter_map(Value::as_i64).collect())
                    .unwrap_or_default();
                for det in &mut inner.db.dets {
                    if !ids.contains(&get_i64(det, "id")) {
                        continue;
                    }
                    if let Some(number) = a.get("number") {
                        det["number"] = json!(number.as_str().unwrap_or_default());
                    }
                    if let Some(reviewed) = a.get("reviewed") {
                        det["reviewed"] = json!(if reviewed.as_bool().unwrap_or(false) {
                            1
                        } else {
                            0
                        });
                    }
                }
                json!({ "updated": ids.len() })
            }
            "seed_known" => json!({ "written": inner.db.known.len() }),
            "import_known" => json!({ "written": 1 }),
            // The bridge's CSV dialogs are the real engine's; a mock run has
            // no files to pick, so the page's buttons stay quiet.
            "import_known_file" => json!({ "written": 1 }),
            "export_known_file" => Value::Null,
            "export_known" => json!("plate,make,model\nABC123,Ford,Falcon\n"),
            // The pictures the mock paints stand in for the photos of a folder.
            "folder_photos" => {
                let some = inner.db.frames.iter().take(180);
                let ids: Vec<i64> = some.filter_map(|frame| frame["id"].as_i64()).collect();
                let folder = ids.first().map(|id| PathBuf::from(self.images.thumb(*id)));
                let root = folder
                    .as_deref()
                    .and_then(Path::parent)
                    .unwrap_or(Path::new("/"));
                let photos: Vec<Value> = ids
                    .iter()
                    .map(|id| json!({ "name": format!("thumb-{id}.jpg"), "known": false }))
                    .collect();
                json!({
                    "root": root.to_string_lossy(), "photos": ids.len(), "fresh": ids.len(),
                    "album": null, "folders": [{ "path": "", "photos": photos }],
                })
            }
            "import_places" => json!({ "places": [
                { "path": "/home/photographer/Pictures/2026/12/Friday practice",
                  "name": "Friday practice", "within": "/home/photographer/Pictures/2026/12",
                  "source": "nearby" },
                { "path": "/home/photographer/Pictures/2026/12/Sydney Dragway",
                  "name": "Sydney Dragway", "within": "/home/photographer/Pictures/2026/12",
                  "source": "nearby" },
            ] }),
            "import_entries" => json!({ "count": 12 }),
            // The Import sheet's entry list goes through the same real dialog;
            // the mock answers with the engine's count, as the browser mock did.
            "import_entries_file" => json!({ "count": 12 }),
            "worker_limits" => {
                // The browser mock's settings carry none of these keys, so each
                // pool answers with its seeded count.
                let pool = |current: i64, max: i64, default: i64| {
                    json!({
                        "current": current.clamp(1, max),
                        "min": 1, "max": max, "default": default, "live": false,
                    })
                };
                json!({
                    "cores": 12,
                    "preview": pool(4, 8, 4),
                    "cull": pool(6, 10, 6),
                    "detect": pool(1, 2, 1),
                    "identify": pool(3, 4, 3),
                    "decision": pool(1, 4, 1),
                    "naming": pool(3, 4, 3),
                    "note": "Worker counts apply to the next scan; a running pool cannot be resized.",
                })
            }
            "bootstrap" => {
                if self.page == "scan" || self.page == "ingest" {
                    self.start_ingest(&mut inner, 3, Mode::Ingest);
                }
                let updates = self.model_updates(&inner);
                let mut status = status_value(&inner.db, inner.ingest.as_ref(), &updates);
                status["modelUpdates"] = updates["waiting"].clone();
                let off = off_stages(&inner.db.settings);
                let mut jobs = json!(inner.db.jobs);
                for job in jobs.as_array_mut().into_iter().flatten() {
                    job["identify_off"] = json!(off);
                }
                json!({
                    "jobs": jobs,
                    "settings": inner.db.settings,
                    "status": status,
                    "models": self.local_rows(&inner),
                    "identifyVram": inner.db.identify_vram,
                    "modelUpdates": updates,
                    "install_kind": "standard",
                    "dev": false,
                    "devUrl": "http://localhost:1420",
                    "devServer": false,
                    "devHome": "~/.conrod-dev",
                })
            }
            "status" => {
                let updates = self.model_updates(&inner);
                let mut status = status_value(&inner.db, inner.ingest.as_ref(), &updates);
                status["modelUpdates"] = updates["waiting"].clone();
                status["revision"] = json!(self.lock_live_revision());
                status
            }
            "scan_status" => scan_status(&inner.db, inner.ingest.as_ref(), &a),
            "scan_feed" => inner
                .ingest
                .as_ref()
                .filter(|ingest| ingest.job_id == get_i64(&a, "jobId"))
                .map_or_else(
                    || json!({ "jobId": a["jobId"], "items": [], "last": a["after"] }),
                    |ingest| ingest.feed(&a),
                ),
            "jobs" => Value::Array(inner.db.jobs.clone()),
            "reject_line" => {
                let (here, global, previous) = reject_lines(&inner.db, get_i64(&a, "jobId"));
                json!({
                    "jobId": get_i64(&a, "jobId"), "albumStars": here, "globalStars": global,
                    "differs": here != global, "previousStars": previous,
                    "previousDiffers": previous.is_some_and(|line| line != here),
                })
            }
            "recull" => {
                let job = get_i64(&a, "jobId");
                let apply = a["apply"] == json!(true);
                let (here, global, previous) = reject_lines(&inner.db, job);
                let want = if a["restore"] == json!(true) {
                    previous.ok_or_else(|| {
                        anyhow::anyhow!("There is no earlier reject line to go back to")
                    })?
                } else {
                    global
                };
                // The frames the line moves: the ones no hand has touched.
                let touched = |frame: &Value| {
                    !frame["manual_stars"].is_null()
                        || get_i64(frame, "rejected") == 1
                        || get_i64(frame, "picked") == 1
                };
                let moves = |frame: &Value| {
                    let stars = conrod_view::review::stars_for(frame["rating"].as_f64());
                    (stars < here) != (stars < want)
                };
                let changed = inner
                    .db
                    .frames
                    .iter()
                    .filter(|f| !touched(f) && moves(f))
                    .count();
                let left = inner.db.frames.iter().filter(|f| touched(f)).count();
                let applied = apply && want != here;
                if applied {
                    if let Some(at) = position(&inner.db.jobs, "id", job) {
                        let mut next: Map<String, Value> = inner.db.jobs[at]["settings_json"]
                            .as_str()
                            .and_then(|text| serde_json::from_str(text).ok())
                            .unwrap_or_default();
                        next.insert("auto_reject_below_stars".into(), json!(want));
                        next.insert(
                            "recull_previous".into(),
                            json!({ "auto_reject_below_stars": here }),
                        );
                        inner.db.jobs[at]["settings_json"] = json!(Value::Object(next).to_string());
                    }
                }
                json!({
                    "jobId": job, "applied": applied, "differs": want != here,
                    "albumStars": here, "targetStars": want, "globalStars": global,
                    "changed": changed, "left": left,
                    "undoStars": if applied { Some(here) } else { previous },
                })
            }
            "preset_policy" => {
                let preset = preset_of(a["preset"].as_str().unwrap_or("mix"));
                let given = overrides(a.get("overrides"));
                let user = match a.get("userDefaults").and_then(Value::as_object) {
                    Some(_) => overrides(a.get("userDefaults")),
                    None => profile_defaults(&inner.db.settings, preset),
                };
                Lanes::resolve_with(preset, &given, &user).summary()
            }
            "set_feature" => {
                let Some(job_id) = a.get("jobId").and_then(Value::as_i64) else {
                    anyhow::bail!("No such album");
                };
                let Some(at) = position(&inner.db.jobs, "id", job_id) else {
                    anyhow::bail!("No such album");
                };
                let stored: Value = inner.db.jobs[at]["settings_json"]
                    .as_str()
                    .and_then(|text| serde_json::from_str(text).ok())
                    .unwrap_or_else(|| json!({}));
                let mut next = overrides(stored.get("overrides"));
                if let Some(feature) = a["feature"].as_str().and_then(Feature::parse) {
                    match a.get("value").and_then(Value::as_bool) {
                        Some(on) => next.set(feature, Some(on)),
                        None => next.set(feature, None),
                    }
                }
                let overrides_json = Value::Object(next.to_map());
                let mut patched = stored.clone();
                patched["overrides"] = overrides_json.clone();
                inner.db.jobs[at]["settings_json"] = json!(patched.to_string());
                let preset = preset_of(
                    inner.db.jobs[at]["scan_profile"]
                        .as_str()
                        .unwrap_or("motorsport"),
                );
                let user = overrides(stored.get("user_defaults"));
                json!({
                    "ok": true, "jobId": job_id,
                    "settings": { "overrides": overrides_json },
                    "operation": null, "needsRescan": false,
                    "lanes": Lanes::resolve_with(preset, &next, &user).summary(),
                })
            }
            "update_job_settings" => {
                if let Some(at) = position(&inner.db.jobs, "id", get_i64(&a, "jobId")) {
                    let patch = a["patch"].clone();
                    let mut next: Map<String, Value> = inner.db.jobs[at]["settings_json"]
                        .as_str()
                        .and_then(|text| serde_json::from_str(text).ok())
                        .unwrap_or_default();
                    next.entry("vlm_inherit").or_insert(json!(1));
                    if let Value::Object(patch) = &patch {
                        for (key, value) in patch {
                            next.insert(key.clone(), value.clone());
                        }
                    }
                    if patch.get("use_vlm") == Some(&Value::Null) {
                        next.remove("use_vlm");
                    }
                    if let Some(profile) = patch["scan_profile"].as_str() {
                        inner.db.jobs[at]["scan_profile"] = json!(profile);
                    }
                    inner.db.jobs[at]["settings_json"] = json!(Value::Object(next).to_string());
                }
                json!({ "ok": true, "jobId": get_i64(&a, "jobId") })
            }
            "review" => {
                let job = get_i64(&a, "jobId");
                drop(inner);
                return Ok(serde_json::to_value(self.review_payload(job))?);
            }
            "identified" => {
                let mut rows = Vec::new();
                for det in &inner.db.dets {
                    let has_read = det["number"].as_str().is_some_and(|n| !n.is_empty())
                        || det["plate"].as_str().is_some_and(|p| !p.is_empty())
                        || det["attributes"]
                            .as_str()
                            .is_some_and(|a| !a.is_empty() && a != "{}");
                    if !has_read {
                        continue;
                    }
                    let frame = inner
                        .db
                        .frames
                        .iter()
                        .find(|frame| get_i64(frame, "id") == get_i64(det, "image_id"));
                    // Conrod is not sure of every sixth one.
                    let conf = if rows.len() % 6 == 5 {
                        (0.55, 0.4)
                    } else {
                        (0.9, 0.8)
                    };
                    rows.push(json!({
                        "id": det["id"], "image_id": det["image_id"], "cls": det["cls"],
                        "region_type": det["region_type"], "crop_path": det["crop_path"],
                        "number": det["number"], "plate": det["plate"],
                        "number_conf": det["number"].as_str().map(|_| conf.0),
                        "plate_conf": det["plate"].as_str().map(|_| conf.1),
                        "attributes": det["attributes"],
                        "quality": det.get("quality").cloned().unwrap_or(Value::Null),
                        "reviewed": det.get("reviewed").cloned().unwrap_or(json!(0)),
                        "rejected": det.get("rejected").cloned().unwrap_or(json!(0)),
                        "frame_path": frame.and_then(|frame| frame["path"].as_str()).unwrap_or_default(),
                        "frame_thumb": frame.map(|frame| frame["thumb_path"].clone()).unwrap_or(Value::Null),
                    }));
                }
                let total = rows.len();
                let unreviewed = rows
                    .iter()
                    .filter(|row| row["reviewed"].as_i64() != Some(1))
                    .count();
                json!({ "rows": rows, "total": total, "unreviewed": unreviewed })
            }
            "scan" => {
                if a.get("jobId").is_none_or(Value::is_null) {
                    if let Some(root) = a["root"].as_str() {
                        let id = inner
                            .db
                            .jobs
                            .iter()
                            .map(|job| get_i64(job, "id"))
                            .max()
                            .unwrap_or(0)
                            + 1;
                        let label = a["label"]
                            .as_str()
                            .map(str::trim)
                            .filter(|label| !label.is_empty())
                            .map(str::to_owned)
                            .or_else(|| {
                                root.split(['\\', '/'])
                                    .rfind(|part| !part.is_empty())
                                    .map(str::to_owned)
                            })
                            .unwrap_or_else(|| "Album".into());
                        let profile = a["profile"].as_str().unwrap_or("motorsport").to_string();
                        let preset = preset_of(&profile);
                        let user = profile_defaults(&inner.db.settings, preset).to_map();
                        let settings_json = json!({
                            "overrides": a.get("overrides").cloned().unwrap_or_else(|| json!({})),
                            "user_defaults": Value::Object(user),
                            "auto_apply": a.get("autoApply").and_then(Value::as_bool).unwrap_or(true),
                            "write_rating": a.get("writeRating").and_then(Value::as_bool).unwrap_or(true),
                            "write_label": a.get("writeLabel").and_then(Value::as_bool).unwrap_or(true),
                            "mark_burst_picks": a.get("markBurstPicks").and_then(Value::as_bool).unwrap_or(true),
                        });
                        inner.db.jobs.insert(
                            0,
                            json!({
                                "id": id, "label": label, "root": root, "status": "scanning",
                                "total": 0, "done": 0, "created_at": unix_now(),
                                "scan_profile": profile, "settings_json": settings_json.to_string(),
                            }),
                        );
                        if a["stage"].as_str() == Some("all") {
                            self.start_ingest(&mut inner, id, Mode::Ingest);
                        }
                        json!({ "jobId": id })
                    } else {
                        json!({ "jobId": 3 })
                    }
                } else {
                    let job_id = get_i64(&a, "jobId");
                    for frame in &mut inner.db.frames {
                        if get_i64(frame, "rejected") == 0 {
                            frame["status"] = json!("done");
                        }
                    }
                    if let Some(at) = position(&inner.db.jobs, "id", job_id) {
                        let total = inner.db.jobs[at]["total"].as_i64().unwrap_or(0);
                        inner.db.jobs[at]["status"] = json!("done");
                        inner.db.jobs[at]["done"] = json!(total);
                    }
                    json!({ "jobId": job_id })
                }
            }
            "identify" => {
                self.start_ingest(&mut inner, get_i64(&a, "jobId").max(1), Mode::Identify);
                let frames = inner.db.frames.clone();
                for det in &mut inner.db.dets {
                    let image = get_i64(det, "image_id");
                    let Some(frame) = frames.iter().find(|frame| get_i64(frame, "id") == image)
                    else {
                        continue;
                    };
                    let cull = det["cull_reason"]
                        .as_str()
                        .is_some_and(|reason| !reason.is_empty());
                    if get_i64(frame, "rejected") == 0
                        && get_i64(det, "rejected") == 0
                        && (!cull || frame["manual_stars"].as_i64().is_some())
                    {
                        det["reviewed"] = json!(1);
                    }
                }
                Value::Null
            }
            "composition" => json!({ "jobId": a.get("jobId").cloned().unwrap_or(Value::Null) }),
            "rerun_stage" => {
                let job_id = get_i64(&a, "jobId").max(1);
                let stage = a["stage"].as_str().unwrap_or("pick");
                if stage == "identify" {
                    for det in &mut inner.db.dets {
                        if det["read_at"].is_null() {
                            det["read_at"] = json!(unix_now());
                        }
                    }
                }
                json!({ "operation": format!("Rerunning {stage}:{job_id}") })
            }
            "mark" => {
                let image = get_i64(&a, "imageId");
                let stars = a.get("stars").cloned();
                let rejected = a.get("rejected").cloned();
                let picked = a.get("picked").cloned();
                if let Some(frame) = inner
                    .db
                    .frames
                    .iter_mut()
                    .find(|frame| get_i64(frame, "id") == image)
                {
                    if let Some(stars) = stars.as_ref() {
                        frame["manual_stars"] = stars.clone();
                    }
                    if let Some(rejected) = rejected.as_ref() {
                        let on = rejected.as_bool().unwrap_or(false);
                        frame["rejected"] = json!(if on { 1 } else { 0 });
                        if on {
                            frame["picked"] = json!(0);
                        }
                    }
                    if let Some(picked) = picked.as_ref() {
                        let on = picked.as_bool().unwrap_or(false);
                        frame["picked"] = json!(if on { 1 } else { 0 });
                        if on {
                            frame["rejected"] = json!(0);
                        }
                    }
                }
                for det in &mut inner.db.dets {
                    if get_i64(det, "image_id") != image {
                        continue;
                    }
                    if let Some(stars) = stars.clone() {
                        det["stars"] = stars;
                    }
                    // A frame mark leaves per-subject rejects and reasons
                    // alone, as the engine does.
                }
                Value::Null
            }
            "edit_detection" => {
                if let Some(at) = position(&inner.db.dets, "id", get_i64(&a, "detectionId")) {
                    let mut attrs: Map<String, Value> = inner.db.dets[at]["attributes"]
                        .as_str()
                        .and_then(|text| serde_json::from_str(text).ok())
                        .unwrap_or_default();
                    if let Value::Object(patch) = &a {
                        for (key, value) in patch {
                            if key != "detectionId" {
                                attrs.insert(key.clone(), value.clone());
                            }
                        }
                    }
                    inner.db.dets[at]["attributes"] = json!(Value::Object(attrs).to_string());
                }
                Value::Null
            }
            "preview" => {
                let id = get_i64(&a, "imageId");
                Value::String(self.images.view(if id == 0 { FIRST_ID } else { id }))
            }
            "known" => Value::Array(inner.db.known.clone()),
            "save_known" => {
                let mut a = a;
                let old = a.as_object_mut().and_then(|car| car.remove("old_plate"));
                inner.db.known.retain(|known| {
                    known["plate"] != a["plate"] && Some(&known["plate"]) != old.as_ref()
                });
                inner.db.known.push(a);
                inner
                    .db
                    .known
                    .sort_by(|left, right| left["plate"].as_str().cmp(&right["plate"].as_str()));
                Value::Null
            }
            "delete_known" => {
                let at = inner
                    .db
                    .known
                    .iter()
                    .position(|known| known["plate"] == a["plate"]);
                at.map_or(Value::Null, |at| inner.db.known.remove(at))
            }
            "delete_all_known" => {
                let removed = inner.db.known.len();
                inner.db.known.clear();
                json!({ "removed": removed })
            }
            "save_settings" => {
                if let Value::Object(patch) = &a {
                    if let Some(settings) = inner.db.settings.as_object_mut() {
                        for (key, value) in patch {
                            settings.insert(key.clone(), value.clone());
                        }
                    }
                }
                inner.db.settings.clone()
            }
            "stop" => {
                if let Some(ingest) = inner.ingest.as_mut() {
                    ingest.stop();
                }
                let updates = self.model_updates(&inner);
                status_value(&inner.db, inner.ingest.as_ref(), &updates)
            }
            "pause" => {
                if let Some(ingest) = inner.ingest.as_mut() {
                    ingest.paused = true;
                }
                Value::Null
            }
            "resume_scan" => {
                if let Some(ingest) = inner.ingest.as_mut() {
                    ingest.paused = false;
                }
                Value::Null
            }
            "stage_pause" | "stage_skip" | "stage_rerun" => {
                let stage = a["stage"].as_str().unwrap_or_default().to_string();
                let word = match action {
                    "stage_pause" if a["paused"] != json!(false) => Some("paused"),
                    "stage_skip" if a["skip"] != json!(false) => Some("skipped"),
                    _ => None,
                };
                match word {
                    Some(word) => inner.forced_stage.insert(stage, word.to_string()),
                    None => inner.forced_stage.remove(&stage),
                };
                if let Some(ingest) = inner.ingest.as_ref() {
                    let mut value =
                        serde_json::to_value(ingest.scan("running")).unwrap_or(Value::Null);
                    apply_forced(&mut value, &inner.forced_stage);
                    self.lock_live().scan = Some(value);
                }
                json!({ "ok": true })
            }
            "accept_type_suggestion" => {
                let job_id = get_i64(&a, "jobId");
                let kind = a["type"].as_str().unwrap_or_default();
                if let Some(at) = position(&inner.db.jobs, "id", job_id) {
                    inner.db.jobs[at]["shoot_type_accepted"] = json!(kind);
                }
                json!({ "accepted": true, "type": kind })
            }
            "delete_job" => {
                let job_id = get_i64(&a, "jobId");
                inner.db.jobs.retain(|job| get_i64(job, "id") != job_id);
                Value::Null
            }
            "cancel_operation" => {
                // A model download stops where it is.
                if matches!(
                    a["key"].as_str(),
                    Some("Installing models" | "Installing decision model")
                ) {
                    inner.install = None;
                    return Ok(Value::Null);
                }
                inner.db.identify_skipped = true;
                let mode = inner.ingest.as_ref().map(|ingest| ingest.mode);
                if let Some(ingest) = inner.ingest.as_mut() {
                    if mode == Some(Mode::Identify) {
                        ingest.stop();
                    } else {
                        ingest.cancel_vision();
                    }
                }
                Value::Null
            }
            _ => Value::Null,
        })
    }

    // The mock's pictures live in one folder (`images::mock::Library`), the
    // same files its payloads name, so the services decode exactly what a
    // screen sees.

    fn thumb_path(&self, image: i64) -> Option<PathBuf> {
        Some(PathBuf::from(self.images.thumb(image)))
    }

    fn preview_path(&self, image: i64) -> Option<PathBuf> {
        Some(PathBuf::from(self.images.view(image)))
    }

    fn preview_path_cached(&self, image: i64) -> Option<PathBuf> {
        let path = PathBuf::from(self.images.view(image));
        path.is_file().then_some(path)
    }

    fn crop_path(&self, detection: i64) -> Option<PathBuf> {
        // A detection's crop is painted per frame (`crop-{frame}.jpg`), the
        // path `edit_detection` and the review payload carry.
        let inner = self.lock_inner();
        let image = inner
            .db
            .dets
            .iter()
            .find(|det| get_i64(det, "id") == detection)
            .map(|det| get_i64(det, "image_id"))?;
        Some(PathBuf::from(self.images.crop(image)))
    }

    fn cover_path(&self, job: i64, _full: bool) -> Option<PathBuf> {
        slow("CONROD_MOCK_SLOW_COVER_MS");
        // `cover` in the browser mock: `photo((jobId || 1) - 1)`.
        Some(PathBuf::from(self.images.thumb(FIRST_ID + job.max(1) - 1)))
    }

    fn cover_paths(&self, job: i64, full: bool) -> Vec<PathBuf> {
        // Albums cycle through a three-car mosaic, two cars and a single cover.
        let mut paths: Vec<PathBuf> = self.cover_path(job, full).into_iter().collect();
        let first = FIRST_ID + job.max(1) - 1;
        let extra = match job.max(1) % 3 {
            1 => 2,
            2 => 1,
            _ => 0,
        };
        paths.extend((1..=extra).map(|k| PathBuf::from(self.images.crop(first + k))));
        paths
    }

    fn review(&self, job: i64) -> anyhow::Result<ReviewPayload> {
        slow("CONROD_MOCK_SLOW_REVIEW_MS");
        Ok(self.review_payload(job))
    }

    fn snapshots(&self) -> Snapshots {
        let live = self.lock_live();
        Snapshots {
            startup: Some(startup_ready()),
            scan: live.scan.clone(),
            readings: live.readings.clone(),
            status: live.status.clone(),
            revision: live.revision,
        }
    }

    fn quit_requested(&self) -> bool {
        // `--snapshot` ends the loop itself; `--mock` has no engine to ask.
        false
    }
}

impl Mock {
    fn lock_live_revision(&self) -> u64 {
        self.lock_live().revision
    }
}

/// `status(db)` for the scan-status command, without the pump's event.
fn scan_status(db: &Db, ingest: Option<&Ingest>, a: &Value) -> Value {
    let id = get_i64(a, "jobId");
    let job = db.jobs.iter().find(|job| get_i64(job, "id") == id);
    let updates = json!({ "waiting": 0 });
    let status = status_value(db, ingest, &updates);
    let queue: Vec<i64> = status["queue"]
        .as_array()
        .map(|items| items.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    let waiting = queue
        .iter()
        .position(|queued| *queued == id)
        .map(|at| at as i64 + 1);
    let active = status["activeJob"].as_i64();
    let paused = ingest.is_some_and(|ingest| !ingest.over && ingest.paused);
    let progress = ingest
        .filter(|ingest| ingest.job_id == id && !ingest.over)
        .map(|ingest| ingest.scan("running"));
    if active == Some(id) {
        return json!({
            "state": "running", "paused": paused,
            "progress": progress.map(|progress| serde_json::to_value(progress).unwrap_or(Value::Null)),
            "queue_position": null, "errors": 0, "error_samples": [], "resume_stage": null,
        });
    }
    let queued = job.is_some_and(|job| job["status"] == json!("queued"));
    if waiting.is_some() || queued {
        return json!({
            "state": "queued", "paused": false, "progress": null,
            "queue_position": waiting,
            "errors": 0, "error_samples": [], "resume_stage": null,
        });
    }
    if job.is_some_and(|job| job["status"] == json!("scanning")) {
        return json!({
            "state": "running", "paused": false,
            "progress": progress.map(|progress| serde_json::to_value(progress).unwrap_or(Value::Null)),
            "queue_position": null, "errors": 0, "error_samples": [], "resume_stage": null,
        });
    }
    let state = match job {
        None => "done",
        Some(job) => match job["status"].as_str().unwrap_or_default() {
            "done_errors" => "done_errors",
            "error" => "error",
            "stopped" | "incomplete" | "indexed" => "stopped",
            _ => "done",
        },
    };
    json!({
        "state": state, "paused": false, "progress": null, "queue_position": null,
        "errors": job.map(|job| job["errors"].clone()).unwrap_or(json!(0)),
        "error_samples": job.map(|job| job["error_samples"].clone()).unwrap_or(json!([])),
        "resume_stage": if state == "done" { "done" } else { "scan" },
    })
}

/// What the mock lists for the three photo programs. darktable is not
/// ready, as it is on a computer that cannot apply with it yet.
fn mock_programs() -> Value {
    json!([
        { "id": "lightroom", "name": "Lightroom Classic", "ready": true, "note": "" },
        { "id": "greycard", "name": "Greycard", "ready": true, "note": "" },
        {
            "id": "darktable", "name": "darktable", "ready": false,
            "note": "darktable was not found on this computer",
        },
    ])
}

fn mock_slug(name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.trim_matches('-').to_string()
}

/// The programs that can apply a format, as `presets_list` says.
fn mock_programs_for(format: &str) -> Value {
    match format {
        "gcp" => json!(["greycard"]),
        "dtstyle" => json!(["darktable"]),
        _ => json!(["lightroom", "greycard"]),
    }
}

fn mock_preset(
    id: &str,
    name: &str,
    group: &str,
    format: &str,
    origin: &str,
    detail: &str,
    removable: bool,
) -> Value {
    json!({
        "id": id, "name": name, "group": group, "format": format, "origin": origin,
        "path": format!("/mock/{origin}/{}.{format}", mock_slug(name)),
        "detail": detail, "programs": mock_programs_for(format),
        "removable": removable, "remembered": false, "available": true,
    })
}

/// The presets in Conrod's own library when the mock starts.
fn mock_library_seed() -> Vec<Value> {
    vec![
        mock_preset(
            "lrtemplate:lib-pit-lane-punch",
            "Pit Lane Punch",
            "Racing",
            "lrtemplate",
            "library",
            "Light, Color, Detail",
            true,
        ),
        mock_preset(
            "dtstyle:lib-night-neon",
            "Night Neon",
            "Night",
            "dtstyle",
            "library",
            "Color",
            true,
        ),
    ]
}

fn mock_sort_presets(presets: &mut [Value]) {
    let key = |p: &Value, field: &str| p[field].as_str().unwrap_or_default().to_lowercase();
    presets.sort_by(|a, b| {
        key(a, "group")
            .cmp(&key(b, "group"))
            .then_with(|| key(a, "name").cmp(&key(b, "name")))
            .then_with(|| key(a, "id").cmp(&key(b, "id")))
    });
}

/// The whole catalogue the mock lists: each program's own presets in a mix
/// of formats, 120 more Lightroom ones in six groups (a long list to scroll
/// and search), and what was imported into the library.
fn mock_catalogue(library: &[Value]) -> Vec<Value> {
    const GROUPS: [&str; 6] = [
        "Racing",
        "Portraits",
        "Landscape",
        "Street",
        "Night",
        "Film",
    ];
    const ADJECTIVES: [&str; 10] = [
        "Bold", "Soft", "Warm", "Cool", "Faded", "Crisp", "Moody", "Clean", "Vivid", "Dusty",
    ];
    const NOUNS: [&str; 12] = [
        "Apex", "Chicane", "Podium", "Paddock", "Sunset", "Harbour", "Alley", "Studio", "Meadow",
        "Neon", "Grain", "Ridge",
    ];
    const DETAILS: [&str; 4] = [
        "Light, Color",
        "Light, Detail",
        "Color, Curves",
        "Light, Grain",
    ];
    let mut rows = vec![
        mock_preset(
            "xmp:mock-track-warm",
            "Track Warm",
            "Racing",
            "xmp",
            "lightroom",
            "Light, Detail",
            false,
        ),
        mock_preset(
            "gcp:mock-warm-negative",
            "Warm Negative",
            "Film",
            "gcp",
            "greycard",
            "Light, Color, Curves",
            false,
        ),
        mock_preset(
            "gcp:mock-muted-slide",
            "Muted Slide Long Name Preset",
            "Film",
            "gcp",
            "greycard",
            "Light, Color, Grain",
            false,
        ),
        mock_preset(
            "dtstyle:mock-autumn-colours",
            "Autumn Colours",
            "Landscape",
            "dtstyle",
            "darktable",
            "Color",
            false,
        ),
    ];
    for (g, group) in GROUPS.iter().enumerate() {
        for k in 0..20 {
            let name = format!(
                "{} {}",
                ADJECTIVES[(g * 7 + k) % ADJECTIVES.len()],
                NOUNS[(g * 5 + k * 3) % NOUNS.len()]
            );
            rows.push(mock_preset(
                &format!("xmp:mock-{g}-{k}"),
                &name,
                group,
                "xmp",
                "lightroom",
                DETAILS[k % DETAILS.len()],
                false,
            ));
        }
    }
    rows.extend(library.iter().cloned());
    mock_sort_presets(&mut rows);
    rows
}

/// `presets_import` on the mock library. A folder (a name with no dot) brings
/// in three presets named after it; a file named like a library preset is a
/// conflict (or unchanged, under a `same` folder; written over when
/// `replace`); `IMG_` files are photo sidecars; other extensions are refused.
fn mock_import(library: &mut Vec<Value>, paths: &[String], replace: bool) -> Value {
    let (mut imported, mut unchanged) = (Vec::new(), Vec::new());
    let (mut conflicts, mut refused) = (Vec::new(), Vec::new());
    let brief = |row: &Value| json!({ "id": row["id"], "name": row["name"], "path": row["path"] });
    for path in paths {
        let norm = path.replace('\\', "/");
        let file = norm.rsplit('/').next().unwrap_or("").to_string();
        let (stem, ext) = match file.rsplit_once('.') {
            Some((stem, ext)) => (stem.to_string(), ext.to_ascii_lowercase()),
            None => (file.clone(), String::new()),
        };
        let mut names: Vec<(String, String)> = Vec::new();
        if ext.is_empty() {
            for n in 1..=3 {
                names.push((format!("{stem} {n}"), "xmp".to_string()));
            }
        } else if !["xmp", "lrtemplate", "gcp", "dtstyle"].contains(&ext.as_str()) {
            refused
                .push(json!({ "path": path, "reason": "Conrod does not know this kind of file" }));
            continue;
        } else if stem.starts_with("IMG_") {
            refused.push(json!({
                "path": path,
                "reason": "This file holds the edits of one photo. It is not a preset",
            }));
            continue;
        } else {
            names.push((stem.clone(), ext));
        }
        let group = if file.contains('.') {
            ""
        } else {
            stem.as_str()
        };
        for (name, format) in names {
            let existing = library.iter().position(|p| p["name"] == json!(name));
            match existing {
                Some(at) if ext_is_folder(&file) || norm.contains("/same/") => {
                    unchanged.push(brief(&library[at]));
                }
                Some(_) if !replace => {
                    conflicts.push(json!({ "name": name, "path": path }));
                }
                Some(at) => imported.push(brief(&library[at])),
                None => {
                    let row = mock_preset(
                        &format!("{format}:lib-{}", mock_slug(&name)),
                        &name,
                        group,
                        &format,
                        "library",
                        "Light, Color",
                        true,
                    );
                    imported.push(brief(&row));
                    library.push(row);
                }
            }
        }
    }
    json!({
        "imported": imported, "unchanged": unchanged,
        "conflicts": conflicts, "refused": refused,
    })
}

fn ext_is_folder(file: &str) -> bool {
    !file.contains('.')
}

/// The words the engine's task ends with for one apply, or why it failed.
/// Lightroom's say the preset is ready for photos there, never that it was
/// applied. `photos` is how many the scope holds and how many of those were
/// left alone because they already have an edit.
fn mock_apply_words(
    library: &[Value],
    preset_id: &str,
    program_id: &str,
    photos: (usize, usize),
    scope: &str,
) -> Result<(String, String), String> {
    let (total, skipped) = photos;
    let catalogue = mock_catalogue(library);
    let Some(preset) = catalogue.iter().find(|p| p["id"] == json!(preset_id)) else {
        return Err(
            "This preset is no longer there. Close this window and open it again".to_string(),
        );
    };
    let name = preset["name"].as_str().unwrap_or_default().to_string();
    let programs = mock_programs();
    let Some(program) = programs
        .as_array()
        .and_then(|all| all.iter().find(|p| p["id"] == json!(program_id)))
    else {
        return Err(format!("Unknown photo program {program_id:?}"));
    };
    let program_name = program["name"].as_str().unwrap_or_default();
    if !preset["programs"]
        .as_array()
        .is_some_and(|all| all.iter().any(|p| p == &json!(program_id)))
    {
        return Err(format!("{program_name} cannot use this preset"));
    }
    if program["ready"] != json!(true) {
        return Err(program["note"].as_str().unwrap_or_default().to_string());
    }
    if total == 0 {
        return Err(match scope {
            "picked" | "hand_picked" => "No photos are picked in this album yet",
            "selected" | "selection" => "No photos are selected",
            _ => "This album has no suggested keepers yet",
        }
        .to_string());
    }
    let photos_word = |n: usize| if n == 1 { "photo" } else { "photos" };
    let reached = total - skipped;
    let mut parts = vec![if program_id == "lightroom" {
        format!(
            "“{name}” is ready for {reached} {} in Lightroom Classic",
            photos_word(reached)
        )
    } else {
        format!("“{name}” was applied to {reached} {}", photos_word(reached))
    }];
    if skipped == 1 {
        parts.push("1 was left alone because it already has an edit".to_string());
    } else if skipped > 1 {
        parts.push(format!(
            "{skipped} were left alone because they already have an edit"
        ));
    }
    Ok((name, format!("{}.", parts.join(". "))))
}

/// The mock album's effective keepers, by the engine's rule: a hand pick, or
/// a detection's suggested pick when no hand pick covers its burst.
fn mock_keeper_ids(frames: &[Value], dets: &[Value]) -> Vec<i64> {
    let hand_bursts: std::collections::HashSet<i64> = frames
        .iter()
        .filter(|f| get_i64(f, "picked") == 1 && get_i64(f, "rejected") == 0)
        .map(|f| get_i64(f, "burst_key"))
        .collect();
    let suggested: std::collections::HashSet<i64> = dets
        .iter()
        .filter(|d| get_i64(d, "burst_pick") == 1)
        .map(|d| get_i64(d, "image_id"))
        .collect();
    frames
        .iter()
        .filter(|f| get_i64(f, "rejected") == 0)
        .filter(|f| {
            get_i64(f, "picked") == 1
                || (suggested.contains(&get_i64(f, "id"))
                    && !hand_bursts.contains(&get_i64(f, "burst_key")))
        })
        .map(|f| get_i64(f, "id"))
        .collect()
}

/// `shoot_stats` for an album of `frames` frames, exactly the browser mock's
/// arithmetic.
fn shoot_stats(frames: usize) -> Value {
    let frames = frames as i64;
    // Quality counts are per frame here, so they add up to the sheet's
    // Frames tile instead of running past it (the browser mock counted
    // four subjects a frame: 108 + 123 + 25 against 64 frames).
    let round = |value: f64| value.round() as i64;
    let sharp = round(frames as f64 * 0.42);
    let soft = round(frames as f64 * 0.48);
    let from = 1_788_858_720; // Date.UTC(2026, 8, 8, 9, 12) / 1000
    json!({
        "frames": frames, "copies_hidden": 0, "size_bytes": frames * 24_300_000, "backfilled": 0,
        "cameras": [{ "name": "Canon EOS R7", "count": frames }],
        "lenses": [
            { "name": "EF100-400mm", "count": round(frames as f64 * 0.7) },
            { "name": "RF24-70mm", "count": round(frames as f64 * 0.3) },
        ],
        "most_used": {
            "camera": "Canon EOS R7", "lens": "EF100-400mm",
            "f_number": 5.6, "shutter": 0.001, "iso": 400, "focal_length": 400,
        },
        "f_numbers": [
            { "value": 5.6, "count": round(frames as f64 * 0.6) },
            { "value": 4, "count": round(frames as f64 * 0.4) },
        ],
        "shutters": [
            { "value": 0.001, "count": round(frames as f64 * 0.7) },
            { "value": 0.002, "count": round(frames as f64 * 0.3) },
        ],
        "isos": [
            { "value": 100, "count": round(frames as f64 * 0.55) },
            { "value": 1600, "count": round(frames as f64 * 0.45) },
        ],
        "focal_lengths": [{ "value": 400, "count": frames }],
        "pans": round(frames as f64 * 0.3), "bursts": round(frames as f64 / 5.0),
        "blurred": (frames - sharp - soft).max(0), "soft": soft, "sharp": sharp,
        "af": {
            "frames": frames, "missing": 0, "off_subject": round(frames as f64 * 0.05),
            "no_subject": 1, "soft": 3,
        },
        "keepers": round(frames as f64 * 0.25), "rejected": 4,
        "stars": [
            { "value": 3, "count": round(frames as f64 * 0.4) },
            { "value": 5, "count": round(frames as f64 * 0.25) },
        ],
        "taken_from": from, "taken_to": from + 6 * 3600, "shooting_seconds": 6 * 3600,
        "catalog_match": {
            "matched": round(frames as f64 * 0.66), "compared": frames, "percent": 66,
        },
    })
}

/// `global_stats` over the album list, exactly the browser mock's arithmetic.
fn global_stats(jobs: &[Value]) -> Value {
    let albums = jobs.len() as i64;
    let frames: i64 = jobs
        .iter()
        .map(|job| job["total"].as_i64().unwrap_or(0))
        .sum();
    let round = |value: f64| value.round() as i64;
    let complete = (albums - 1).max(0);
    let shot = if complete > 0 {
        round(frames as f64 * 0.98)
    } else {
        0
    };
    let subjects = round(frames as f64 * 3.6);
    let sharp = round(subjects as f64 * 0.38);
    let soft = round(subjects as f64 * 0.58);
    let shooting = frames * 30;
    json!({
        "albums": albums, "complete_albums": complete,
        "frames": frames, "complete_frames": shot,
        "copies_hidden": 2437, "size_bytes": frames * 24_300_000,
        "cameras": [
            { "name": "Canon EOS R7", "count": round(shot as f64 * 0.96) },
            { "name": "Canon EOS R5", "count": shot - round(shot as f64 * 0.96) },
        ],
        "lenses": [
            { "name": "RF-S 18-150mm", "count": round(shot as f64 * 0.52) },
            { "name": "EF100-400mm", "count": round(shot as f64 * 0.28) },
            { "name": "RF24-70mm", "count": round(shot as f64 * 0.12) },
            { "name": "50mm", "count": round(shot as f64 * 0.05) },
            { "name": "85mm", "count": round(shot as f64 * 0.02) },
            { "name": "24mm", "count": round(shot as f64 * 0.01) },
        ],
        "most_used": {
            "camera": "Canon EOS R7", "lens": "RF-S 18-150mm",
            "f_number": 6.3, "shutter": 0.008, "iso": 800, "focal_length": 150,
        },
        "f_numbers": [
            { "value": 6.3, "count": round(shot as f64 * 0.42) },
            { "value": 5.6, "count": round(shot as f64 * 0.31) },
            { "value": 4, "count": round(shot as f64 * 0.18) },
        ],
        "shutters": [
            { "value": 0.001, "count": round(shot as f64 * 0.46) },
            { "value": 0.002, "count": round(shot as f64 * 0.33) },
        ],
        "isos": [
            { "value": 100, "count": round(shot as f64 * 0.5) },
            { "value": 400, "count": round(shot as f64 * 0.3) },
            { "value": 1600, "count": round(shot as f64 * 0.2) },
        ],
        "focal_lengths": [
            { "value": 18, "count": round(shot as f64 * 0.2) },
            { "value": 150, "count": round(shot as f64 * 0.55) },
            { "value": 400, "count": round(shot as f64 * 0.25) },
        ],
        "pans": round(frames as f64 * 0.28), "bursts": round(frames as f64 / 8.0),
        "blurred": (subjects - sharp - soft).max(0), "soft": soft, "sharp": sharp,
        "af": {
            "frames": frames, "missing": 0, "off_subject": round(frames as f64 * 0.04),
            "no_subject": round(frames as f64 * 0.01), "soft": round(frames as f64 * 0.02),
        },
        "keepers": round(frames as f64 * 0.15), "rejected": 3,
        "shooting_seconds": shooting,
        "average_shoot_seconds": if albums > 0 { round(shooting as f64 / albums as f64) } else { 0 },
        "longest_shoot_seconds": round(shooting as f64 / 5.0),
        "timed_albums": albums,
    })
}

/// `CONROD_MOCK_WAITING_S=3600` has the run wait for a service that asked it to
/// slow down, for that many seconds from now: a look at what the screen says
/// then.
fn mock_waiting() -> Option<Waiting> {
    let seconds: f64 = std::env::var("CONROD_MOCK_WAITING_S").ok()?.parse().ok()?;
    Some(Waiting {
        service: "OpenCode".into(),
        reason: "slow_down".into(),
        until: unix_now() as f64 + seconds,
    })
}

/// A finished start-up, so the splash never waits for an engine that will not
/// open. The steps are the real engine's five.
/// `CONROD_MOCK_SLOW_REVIEW_MS` and `CONROD_MOCK_SLOW_COVER_MS` make the mock's
/// album and cover reads take that long, so the loading states can be looked
/// at; `CONROD_MOCK_SLOW_AFTER_MS` leaves the start-up alone for that long
/// after the mock is built.
static SLOW_START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

fn slow(var: &str) {
    let start = *SLOW_START.get_or_init(std::time::Instant::now);
    let millis = |name: &str| {
        std::env::var(name)
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
    };
    let Some(ms) = millis(var) else { return };
    if start.elapsed().as_millis() as u64 >= millis("CONROD_MOCK_SLOW_AFTER_MS").unwrap_or(0) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

fn startup_ready() -> Value {
    let step = |id: &str, label: &str| {
        json!({
            "step": id, "label": label, "detail": null, "model": null, "error": null, "ms": 0,
        })
    };
    json!({
        "step": "ready", "label": "Ready", "detail": null, "model": null, "error": null,
        "done": 5, "total": 5, "ready": true,
        "completed": [
            step("library", "Opening your library"),
            step("albums", "Checking for unfinished scans"),
            step("models", "Checking models"),
            step("exiftool", "Looking for ExifTool"),
            step("gpu", "Checking the graphics card"),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::OnceLock;

    /// One mock for the whole file: every action test reads the same seeded
    /// album, exactly as one browser tab read one `makeDb()`.
    fn mock() -> &'static Arc<Mock> {
        static MOCK: OnceLock<Arc<Mock>> = OnceLock::new();
        MOCK.get_or_init(|| Mock::new(Some(64), "splash"))
    }

    fn call(action: &str, args: Value) -> Value {
        mock().call(action, args).expect("the mock engine answers")
    }

    #[test]
    fn presets_list_is_the_contract_shape_with_a_mix_of_formats() {
        let listed = call("presets_list", json!({ "jobId": 1 }));
        let presets = listed["presets"].as_array().unwrap();
        assert!(presets.len() > 100, "a long list: {}", presets.len());
        let formats: std::collections::BTreeSet<&str> = presets
            .iter()
            .filter_map(|p| p["format"].as_str())
            .collect();
        for format in ["xmp", "lrtemplate", "gcp", "dtstyle"] {
            assert!(formats.contains(format), "{formats:?}");
        }
        let programs = listed["programs"].as_array().unwrap();
        let ready: Vec<(&str, bool)> = programs
            .iter()
            .map(|p| (p["id"].as_str().unwrap(), p["ready"].as_bool().unwrap()))
            .collect();
        assert_eq!(
            ready,
            [
                ("lightroom", true),
                ("greycard", true),
                ("darktable", false)
            ]
        );
        assert!(!programs[2]["note"].as_str().unwrap().is_empty());
        assert_eq!(listed["remembered"]["name"], json!("Track Warm"));
        assert_eq!(listed["remembered"]["program"], json!("lightroom"));
        assert_eq!(
            presets
                .iter()
                .filter(|p| p["remembered"] == json!(true))
                .count(),
            1
        );
        assert!(listed["keeperCount"].as_i64().is_some_and(|n| n > 0));
        // No album: no remembered preset and no counts.
        let none = call("presets_list", json!({}));
        assert_eq!(none["remembered"], Value::Null);
        assert_eq!(none["keeperCount"], json!(0));
        assert_eq!(none["pickedCount"], json!(0));
        // Grouped: sorted by group.
        let groups: Vec<String> = presets
            .iter()
            .map(|p| p["group"].as_str().unwrap().to_lowercase())
            .collect();
        let mut sorted = groups.clone();
        sorted.sort();
        assert_eq!(groups, sorted);
    }

    #[test]
    fn importing_on_the_mock_reports_a_conflict_a_refusal_and_replaces_only_on_ask() {
        let mock = Mock::new(Some(8), "review");
        let paths = vec![
            "/mock/in/Pit Lane Punch.xmp".to_string(),
            "/mock/in/IMG_4021.xmp".to_string(),
            "/mock/in/Fresh Look.gcp".to_string(),
            "/mock/in/same/Night Neon.dtstyle".to_string(),
        ];
        let report = mock
            .call(
                "presets_import",
                json!({ "paths": paths, "replace": false }),
            )
            .unwrap();
        assert_eq!(report["imported"].as_array().unwrap().len(), 1);
        assert_eq!(report["unchanged"].as_array().unwrap().len(), 1);
        assert_eq!(report["conflicts"].as_array().unwrap().len(), 1);
        assert_eq!(report["conflicts"][0]["name"], json!("Pit Lane Punch"));
        assert_eq!(report["refused"].as_array().unwrap().len(), 1);
        assert!(report["refused"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("edits of one photo"));
        let again = mock
            .call(
                "presets_import",
                json!({ "paths": ["/mock/in/Pit Lane Punch.xmp"], "replace": true }),
            )
            .unwrap();
        assert_eq!(again["imported"].as_array().unwrap().len(), 1);
        assert!(again["conflicts"].as_array().unwrap().is_empty());
    }

    #[test]
    fn removing_on_the_mock_takes_only_library_presets() {
        let mock = Mock::new(Some(8), "review");
        let removed = mock
            .call("presets_remove", json!({ "id": "dtstyle:lib-night-neon" }))
            .unwrap();
        assert_eq!(removed["removed"], json!(true));
        let refused = mock
            .call("presets_remove", json!({ "id": "xmp:mock-track-warm" }))
            .unwrap_err()
            .to_string();
        assert!(refused.contains("own folder"), "{refused}");
        let gone = mock
            .call("presets_remove", json!({ "id": "xmp:nope" }))
            .unwrap_err()
            .to_string();
        assert_eq!(
            gone,
            "This preset is no longer there. Close this window and open it again"
        );
    }

    #[test]
    fn mock_result_words_are_the_engines_final_words() {
        let words = |program: &str, photos: (usize, usize), scope: &str| {
            mock_apply_words(
                &mock_library_seed(),
                "xmp:mock-track-warm",
                program,
                photos,
                scope,
            )
        };
        assert_eq!(
            words("lightroom", (14, 2), "keepers").unwrap().1,
            "“Track Warm” is ready for 12 photos in Lightroom Classic. 2 were left alone because they already have an edit."
        );
        assert_eq!(
            words("greycard", (2, 1), "keepers").unwrap().1,
            "“Track Warm” was applied to 1 photo. 1 was left alone because it already has an edit."
        );
        assert_eq!(
            words("greycard", (3, 0), "keepers").unwrap().1,
            "“Track Warm” was applied to 3 photos."
        );
        assert_eq!(
            words("greycard", (0, 0), "keepers").unwrap_err(),
            "This album has no suggested keepers yet"
        );
        assert_eq!(
            words("greycard", (0, 0), "picked").unwrap_err(),
            "No photos are picked in this album yet"
        );
        assert_eq!(
            words("greycard", (0, 0), "selected").unwrap_err(),
            "No photos are selected"
        );
        assert_eq!(
            words("darktable", (3, 0), "keepers").unwrap_err(),
            "darktable cannot use this preset"
        );
    }

    #[test]
    fn applying_on_the_mock_answers_a_task_and_the_counts_live_in_its_words() {
        let mock = Mock::new(Some(8), "review");
        let reply = mock
            .call(
                "preset_apply",
                json!({
                    "jobId": 1, "presetId": "xmp:mock-track-warm", "program": "lightroom",
                    "scope": "keepers", "remember": true
                }),
            )
            .unwrap();
        assert!(reply.get("applied").is_none(), "{reply}");
        let task = reply["task"].as_i64().unwrap();
        let status = mock.call("status", json!({})).unwrap();
        let row = status["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == json!(task))
            .unwrap();
        assert_eq!(row["state"], json!("done"));
        let detail = row["detail"].as_str().unwrap();
        assert!(detail.contains("is ready for"), "{detail}");
        assert!(detail.contains("in Lightroom Classic"), "{detail}");
        assert!(!detail.contains(" applied"), "{detail}");
        // Greycard's own words say applied; darktable cannot yet.
        let greycard = mock
            .call(
                "preset_apply",
                json!({ "jobId": 1, "presetId": "gcp:mock-warm-negative", "program": "greycard" }),
            )
            .unwrap();
        let darktable = mock
            .call(
                "preset_apply",
                json!({ "jobId": 1, "presetId": "dtstyle:mock-autumn-colours", "program": "darktable" }),
            )
            .unwrap();
        let status = mock.call("status", json!({})).unwrap();
        let of = |reply: &Value| {
            status["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["id"] == reply["task"])
                .unwrap()
                .clone()
        };
        assert!(of(&greycard)["detail"]
            .as_str()
            .unwrap()
            .contains(" applied"));
        assert_eq!(of(&darktable)["state"], json!("failed"));
        assert!(!of(&darktable)["error"].as_str().unwrap().is_empty());
    }

    #[test]
    fn the_mock_moves_an_old_album_onto_the_library_line_and_back() {
        let lines = |job| call("reject_line", json!({ "jobId": job }));
        assert_eq!(
            lines(1)["differs"],
            json!(false),
            "a new album follows the library"
        );
        let old = lines(2);
        assert_eq!(
            (old["albumStars"].as_i64(), old["globalStars"].as_i64()),
            (Some(2), Some(3))
        );
        assert_eq!(old["differs"], json!(true));

        let count = call("recull", json!({ "jobId": 2 }));
        assert_eq!(count["applied"], json!(false));
        let changed = count["changed"].as_u64().unwrap();
        assert!(
            changed > 0,
            "some 2-star frames sit under the new line: {count}"
        );
        assert_eq!(lines(2)["albumStars"], json!(2), "counting changes nothing");

        let done = call("recull", json!({ "jobId": 2, "apply": true }));
        assert_eq!(done["applied"], json!(true));
        assert_eq!(done["changed"].as_u64(), Some(changed));
        let after = lines(2);
        assert_eq!(after["albumStars"], json!(3));
        assert_eq!(after["differs"], json!(false));
        assert_eq!(after["previousStars"], json!(2));

        let back = call(
            "recull",
            json!({ "jobId": 2, "apply": true, "restore": true }),
        );
        assert_eq!(back["applied"], json!(true));
        assert_eq!(lines(2)["albumStars"], json!(2));
    }

    /// `mock.ts` `review`: `{ frames: db.frames, detections: db.dets }` for the
    /// 64-frame default album. The numbers below are that file's arithmetic
    /// with `count = 64`: `rating = 0.5 + ((i * 37) % 48) / 100`,
    /// `burst_key = floor(i / 5)`, `manual_stars` 5 at `i % 9 === 4`, the car
    /// box `x1 = (0.38 + ... - s / 2) * 6000` at `i = 0`, and so on.
    #[test]
    fn review_returns_the_browser_mocks_seeded_frames_and_detections() {
        let payload = call("review", json!({ "jobId": 1 }));
        let frames = payload["frames"].as_array().expect("frames");
        let detections = payload["detections"].as_array().expect("detections");
        assert_eq!(frames.len(), 64);
        assert_eq!(detections.len(), 64);

        let first = &frames[0];
        assert_eq!(first["id"], json!(1000));
        assert!(first["path"]
            .as_str()
            .unwrap()
            .replace('\\', "/")
            .ends_with("2026/10/Challenge Bathurst/IMG_4200.CR3"));
        assert!(first["thumb_path"]
            .as_str()
            .unwrap()
            .ends_with("thumb-1000.jpg"));
        assert_eq!(first["rating"], json!(0.5));
        assert_eq!(first["burst_key"], json!(0));
        assert_eq!(first["rejected"], json!(0));
        assert_eq!(first["picked"], json!(0));
        assert_eq!(first["width"], json!(6000));
        assert_eq!(first["height"], json!(4000));
        assert_eq!(first["manual_stars"], Value::Null);

        // i = 4: soft is false, so `i % 9 === 4` gives five hand stars.
        assert_eq!(frames[4]["id"], json!(1004));
        assert_eq!(frames[4]["rating"], json!(0.54));
        assert_eq!(frames[4]["manual_stars"], json!(5));
        // i = 10: burst 2 (`floor(i / 5)`) is the all-soft burst, no hand stars.
        assert_eq!(frames[10]["burst_key"], json!(2));
        assert_eq!(frames[10]["rating"], json!(0.64));
        assert_eq!(frames[10]["manual_stars"], Value::Null);
        assert_eq!(frames[10]["catalog_label"], json!("green"));
        // i = 22: `i % 17 === 5`.
        assert_eq!(frames[22]["picked"], json!(1));

        let det = &detections[0];
        assert_eq!(det["id"], json!(5000));
        assert_eq!(det["image_id"], json!(1000));
        assert_eq!(det["cls"], json!("car"));
        assert_eq!(det["x1"], json!(780.0));
        assert_eq!(det["y1"], json!(1520.0));
        assert_eq!(det["x2"], json!(3780.0));
        assert_eq!(det["y2"], json!(2960.0));
        assert_eq!(det["number"], json!("17"));
        assert_eq!(det["plate"], json!("TSM17"));
        assert_eq!(
            det["rating_verdict"],
            json!("poor"),
            "0.5 is below the browser mock's 0.6 fair line"
        );
        assert_eq!(det["burst_pick"], json!(1));
        assert_eq!(det["region_type"], json!("vehicle"));
        assert_eq!(det["read_at"].as_f64(), Some(1_789_000_000.0));

        // The typed hot path carries the same frames: `review()` is what the
        // Review screen reads, and it must not go through the JSON above.
        let typed = mock().review(1).expect("the typed payload");
        assert_eq!(typed.frames.len(), 64);
        assert_eq!(typed.frames[0].id, 1000);
        assert_eq!(typed.frames[0].rating, Some(0.5));
        assert_eq!(typed.frames[10].burst_key, Some(2));
        assert_eq!(typed.frames[10].manual_stars, None);
        assert_eq!(typed.detections[0].x1, Some(780.0));
        assert_eq!(typed.detections[0].number.as_deref(), Some("17"));
        assert!(!typed.taste_head, "the mock has no learned taste head");
    }

    /// `shoot_stats` with `frames = 64`: quality counts per frame, so
    /// `sharp = round(64 * 0.42) = 27`, `soft = round(64 * 0.48) = 31`,
    /// `blurred = 64 - 27 - 31 = 6` (they add up to the frame total),
    /// `size_bytes = 64 * 24_300_000`.
    #[test]
    fn shoot_stats_is_the_browser_mocks_arithmetic() {
        let stats = call("shoot_stats", json!({}));
        assert_eq!(stats["frames"], json!(64));
        assert_eq!(stats["copies_hidden"], json!(0));
        assert_eq!(stats["size_bytes"], json!(1_555_200_000i64));
        assert_eq!(
            stats["cameras"],
            json!([{ "name": "Canon EOS R7", "count": 64 }])
        );
        assert_eq!(stats["lenses"][0]["count"], json!(45)); // round(64 * 0.7)
        assert_eq!(stats["lenses"][1]["count"], json!(19)); // round(64 * 0.3)
        assert_eq!(stats["pans"], json!(19)); // round(64 * 0.3)
        assert_eq!(stats["bursts"], json!(13)); // round(64 / 5)
        assert_eq!(stats["sharp"], json!(27));
        assert_eq!(stats["soft"], json!(31));
        assert_eq!(stats["blurred"], json!(6));
        assert_eq!(
            stats["sharp"].as_i64().unwrap()
                + stats["soft"].as_i64().unwrap()
                + stats["blurred"].as_i64().unwrap(),
            64,
            "the quality counts add up to the frames"
        );
        assert_eq!(stats["keepers"], json!(16)); // round(64 * 0.25)
        assert_eq!(stats["af"]["off_subject"], json!(3)); // round(64 * 0.05)
        assert_eq!(stats["af"]["no_subject"], json!(1));
        assert_eq!(stats["af"]["soft"], json!(3));
        assert_eq!(stats["isos"][0]["count"], json!(35)); // round(64 * 0.55)
        assert_eq!(stats["isos"][1]["count"], json!(29)); // round(64 * 0.45)
        assert_eq!(stats["f_numbers"][0]["count"], json!(38)); // round(64 * 0.6)
        assert_eq!(stats["f_numbers"][1]["count"], json!(26)); // round(64 * 0.4)
        assert_eq!(stats["stars"][0], json!({ "value": 3, "count": 26 }));
        assert_eq!(stats["stars"][1], json!({ "value": 5, "count": 16 }));
        assert_eq!(
            stats["catalog_match"],
            json!({ "matched": 42, "compared": 64, "percent": 66 })
        );
        // Date.UTC(2026, 8, 8, 9, 12) / 1000, to the second: the Duration
        // tile reads "8 Sep 2026 · 09:12–15:12", as the baseline does.
        assert_eq!(stats["taken_from"], json!(1_788_858_720i64));
        assert_eq!(stats["taken_to"], json!(1_788_858_720i64 + 6 * 3600));
    }

    /// `mock.ts` `global_stats`: the four albums total 1284 + 612 + 120 + 340 =
    /// 2356 frames, `shot = round(2356 * 0.98) = 2309`, `subjects = round(2356
    /// * 3.6) = 8482`, `sharp = 3223`, `soft = 4920`, `blurred = 339`.
    #[test]
    fn global_stats_is_the_browser_mocks_arithmetic() {
        let stats = call("global_stats", json!({}));
        assert_eq!(stats["albums"], json!(4));
        assert_eq!(stats["complete_albums"], json!(3));
        assert_eq!(stats["frames"], json!(2356));
        assert_eq!(stats["complete_frames"], json!(2309));
        assert_eq!(stats["size_bytes"], json!(2356i64 * 24_300_000));
        assert_eq!(stats["size_bytes"], json!(57_250_800_000i64));
        assert_eq!(stats["sharp"], json!(3223));
        assert_eq!(stats["soft"], json!(4920));
        assert_eq!(stats["blurred"], json!(339));
        assert_eq!(stats["pans"], json!(660)); // round(2356 * 0.28)
        assert_eq!(stats["bursts"], json!(295)); // round(2356 / 8)
        assert_eq!(stats["keepers"], json!(353)); // round(2356 * 0.15)
        assert_eq!(stats["shooting_seconds"], json!(70_680)); // 2356 * 30
        assert_eq!(stats["average_shoot_seconds"], json!(17_670));
        assert_eq!(stats["longest_shoot_seconds"], json!(14_136));
        assert_eq!(stats["timed_albums"], json!(4));
        // round(2309 * 0.96) = 2217, the rest 92.
        assert_eq!(
            stats["cameras"],
            json!([
                { "name": "Canon EOS R7", "count": 2217 },
                { "name": "Canon EOS R5", "count": 92 },
            ])
        );
        assert_eq!(stats["lenses"][0]["count"], json!(1201)); // round(2309 * 0.52)
        assert_eq!(stats["af"]["off_subject"], json!(94)); // round(2356 * 0.04)
        assert_eq!(stats["af"]["no_subject"], json!(24)); // round(2356 * 0.01)
        assert_eq!(stats["af"]["soft"], json!(47)); // round(2356 * 0.02)
        assert_eq!(stats["rejected"], json!(3));
        assert_eq!(stats["copies_hidden"], json!(2437));
    }

    /// `makeDb()`'s `jobs` list, verbatim: four albums, ids 1-4, with the
    /// browser mock's totals, done counts, statuses and creation seconds.
    #[test]
    fn jobs_are_the_browser_mocks_four_albums() {
        let jobs = call("jobs", json!({}));
        let jobs = jobs.as_array().expect("albums");
        assert_eq!(jobs.len(), 4);
        let summary: Vec<(i64, String, String, i64, i64, i64)> = jobs
            .iter()
            .map(|job| {
                (
                    get_i64(job, "id"),
                    job["label"].as_str().unwrap_or_default().to_string(),
                    job["status"].as_str().unwrap_or_default().to_string(),
                    get_i64(job, "total"),
                    get_i64(job, "done"),
                    get_i64(job, "created_at"),
                )
            })
            .collect();
        assert_eq!(
            summary[0],
            (
                1,
                "Challenge Bathurst".into(),
                "done".into(),
                1284,
                1284,
                1_789_000_000
            )
        );
        assert_eq!(
            summary[1],
            (
                2,
                "Island Classic".into(),
                "done".into(),
                612,
                612,
                1_786_000_000
            )
        );
        assert_eq!(
            summary[2],
            (
                3,
                "Hillclimb Sprint Day".into(),
                "scanning".into(),
                120,
                62,
                1_789_900_000
            )
        );
        assert_eq!(
            summary[3],
            (
                4,
                "Summer Twilight Meet".into(),
                "stopped".into(),
                340,
                118,
                1_783_000_000
            )
        );
        assert!(jobs[0]["root"]
            .as_str()
            .unwrap()
            .replace('\\', "/")
            .ends_with("Pictures/2026/10/Challenge Bathurst"));
        assert_eq!(summary[0].1, "Challenge Bathurst");
    }

    /// `mock.ts` `bootstrap`: the first paint's payload, with the browser mock's
    /// settings object (motorsport profile, 0.35 confidence, the vehicles
    /// reader, automatic model size) and its idle status.
    #[test]
    fn bootstrap_seeds_the_browser_mocks_settings_and_status() {
        let boot = call("bootstrap", json!({}));
        assert_eq!(boot["jobs"].as_array().map(Vec::len), Some(4));
        let settings = &boot["settings"];
        assert_eq!(settings["scan_profile"], json!("motorsport"));
        assert_eq!(settings["detect_conf"], json!(0.35));
        assert_eq!(settings["min_box_fraction"], json!(0.04));
        assert_eq!(settings["max_vehicles_per_frame"], json!(8));
        assert_eq!(settings["vlm_pack"], json!("vehicles"));
        assert_eq!(settings["model_size"], json!("auto"));
        assert_eq!(settings["sharp_at"], json!(0.8));
        assert_eq!(settings["workflow_mode"], json!("both"));
        assert_eq!(settings["identify_vision_workers"], json!(2));
        assert_eq!(boot["status"]["activeJob"], Value::Null);
        assert_eq!(boot["status"]["modelUpdates"], json!(0));
        assert_eq!(boot["modelUpdates"]["waiting"], json!(0));
        assert_eq!(boot["identifyVram"], Value::Null);
        assert_eq!(boot["install_kind"], json!("standard"));
        assert_eq!(boot["dev"], json!(false));
        assert_eq!(boot["devHome"], json!("~/.conrod-dev"));
        let models = boot["models"].as_array().expect("model rows");
        assert_eq!(models.len(), 10);
        assert_eq!(models[0]["id"], json!("detector"));
        assert_eq!(models[1]["id"], json!("similarity"));
        assert_eq!(models[4]["id"], json!("roundel"));
        assert_eq!(models[6]["id"], json!("decider"));
        assert_eq!(models[8]["id"], json!("quality"));
        assert_eq!(models[9]["id"], json!("dealer-tagger"));
        assert_eq!(models[9]["experimental"], json!(true));
    }

    /// `mock.ts` `worker_limits`: 12 cores, the four pools at their defaults
    /// (4 / 6 / 1 / 3) with min 1 and the browser mock's maxima, and its note.
    #[test]
    fn worker_limits_are_the_browser_mocks_answer() {
        let limits = call("worker_limits", json!({}));
        assert_eq!(limits["cores"], json!(12));
        assert_eq!(
            limits["preview"],
            json!({ "current": 4, "min": 1, "max": 8, "default": 4, "live": false })
        );
        assert_eq!(
            limits["cull"],
            json!({ "current": 6, "min": 1, "max": 10, "default": 6, "live": false })
        );
        assert_eq!(
            limits["detect"],
            json!({ "current": 1, "min": 1, "max": 2, "default": 1, "live": false })
        );
        assert_eq!(
            limits["identify"],
            json!({ "current": 3, "min": 1, "max": 4, "default": 3, "live": false })
        );
        assert_eq!(
            limits["note"],
            json!("Worker counts apply to the next scan; a running pool cannot be resized.")
        );
    }

    /// `summary` and `identified` for the same album: 64 scanned, 48 subjects
    /// read (`i % 4 !== 3`), and the browser mock's fixed review counts.
    #[test]
    fn summary_and_identified_match_the_browser_mock() {
        let summary = call("summary", json!({}));
        assert_eq!(
            summary["images"],
            json!({ "scanned": 64, "written": 0, "errors": 0 })
        );
        assert_eq!(
            summary["counts"],
            json!({ "numbered": 48, "plated": 48, "to_review": 12 })
        );

        let rows = call("identified", json!({ "jobId": 1 }));
        assert_eq!(rows["total"], json!(48));
        assert_eq!(rows["unreviewed"], json!(48));
        let rows = rows["rows"].as_array().expect("rows");
        assert_eq!(rows.len(), 48);
        assert_eq!(rows[0]["number"], json!("17"));
        assert_eq!(rows[0]["number_conf"], json!(0.9));
        assert_eq!(rows[0]["plate_conf"], json!(0.8));
        assert!(rows[0]["frame_path"]
            .as_str()
            .unwrap()
            .ends_with("IMG_4200.CR3"));
        assert!(rows[0]["frame_thumb"]
            .as_str()
            .unwrap()
            .ends_with("thumb-1000.jpg"));
    }

    /// The splash never waits: the mock reports the engine's five start-up
    /// steps finished on the first snapshot.
    #[test]
    fn snapshots_report_a_finished_startup_and_the_idle_status() {
        let snapshots = mock().snapshots();
        let startup = snapshots.startup.expect("a start-up snapshot");
        assert_eq!(startup["ready"], json!(true));
        assert_eq!(startup["done"], json!(5));
        let status = snapshots.status.expect("a status snapshot");
        assert_eq!(status["activeJob"], Value::Null);
        assert_eq!(
            status["tasks"][0]["label"],
            json!("Identify Challenge Bathurst")
        );
        assert_eq!(status["tasks"][0]["state"], json!("done"));
    }

    /// The ingest timeline is the browser mock's: within half a minute the six
    /// scan lanes are working, and a long run ends "done" with all twelve cars
    /// read by the three vision workers.
    #[test]
    fn the_ingest_timeline_scans_groups_picks_and_reads_the_cars() {
        let dir = std::env::temp_dir().join(format!("conrod-mock-ingest-{}", std::process::id()));
        let images = Library::new(dir, FIRST_ID, 0);
        let mut ingest = Ingest::new(3, Mode::Ingest, 60, 12, images);
        assert_eq!(ingest.phase, Phase::Scan);
        ingest.step(30.0);
        assert_eq!(ingest.phase, Phase::Scan, "still scanning at 30 s");
        assert!(ingest.finished > 0, "some frames are through the lanes");
        let scan = ingest.scan("running");
        assert_eq!(scan.stage_count, 8);
        assert_eq!(scan.pipeline.stages.len(), 8);
        assert_eq!(scan.pipeline.workers.len(), 6);
        assert_eq!(scan.pipeline.stages[0].id, "read");
        assert_eq!(scan.pipeline.stages[3].id, "identify:ocr");
        assert_eq!(scan.pipeline.stages[7].id, "pick");
        assert!(scan.total > 0);

        ingest.step(200.0);
        assert!(ingest.over, "the run is over");
        assert_eq!(ingest.ended, Some(true));
        assert_eq!(ingest.phase, Phase::Done);
        assert_eq!(ingest.vision_done(), 12);
        assert_eq!(ingest.scan("done").state, "done");
    }

    /// The actions the bridge gained after `api.ts`: the mock answers each as
    /// `mock.ts` does, with the line cited.
    #[test]
    fn the_new_bridge_commands_answer_like_the_browser_mock() {
        // mock.ts:603 `cover`: `{ path: photo((jobId || 1) - 1) }`. The mock's
        // pictures are per frame, so job 2 is frame 1001.
        let cover = call("cover", json!({ "jobId": 2 }));
        assert!(cover["path"].as_str().unwrap().ends_with("thumb-1001.jpg"));
        let first = call("cover", json!({ "jobId": 1 }));
        assert!(first["path"].as_str().unwrap().ends_with("thumb-1000.jpg"));

        // mock.ts:717 `cache_info`: `{total: {files: 64, bytes: 3200000}}`.
        assert_eq!(
            call("cache_info", json!({})),
            json!({ "total": { "files": 64, "bytes": 3_200_000 } })
        );
        // mock.ts:1047: `cache_clear` has no case, so the default answers null.
        assert_eq!(
            call("cache_clear", json!({ "orphaned": true })),
            Value::Null
        );

        // mock.ts:818-820: the known vehicles' CSV and the entry list.
        assert_eq!(
            call("import_known", json!({ "csv": "plate,make" })),
            json!({ "written": 1 })
        );
        assert_eq!(
            call("export_known", json!({})),
            json!("plate,make,model\nABC123,Ford,Falcon\n")
        );
        assert_eq!(
            call("import_entries", json!({ "csv": "7,Norris" })),
            json!({ "count": 12 })
        );

        // mock.ts:601-602: no folder watcher in the mock.
        assert_eq!(
            call("watch_status", json!({})),
            json!({ "active": false, "jobId": null })
        );
        assert_eq!(
            call("set_watch", json!({ "active": true, "path": "/photos" })),
            json!({ "active": true, "path": "/photos" })
        );

        // mock.ts:989 `composition`: the album echoed back.
        assert_eq!(
            call("composition", json!({ "jobId": 3 })),
            json!({ "jobId": 3 })
        );
    }

    /// The Lightroom bridge, as `mock.ts:793-813` answers it.
    #[test]
    fn the_lightroom_bridge_answers_like_the_browser_mock() {
        let export = call("lightroom_export", json!({ "jobId": 1 }));
        let package = export["package"].as_str().expect("a package name");
        assert!(package.starts_with("challenge-bathurst-"), "{package}");
        assert_eq!(export["photos"], json!(64));
        assert!(export["path"]
            .as_str()
            .unwrap()
            .ends_with(&format!("{package}.json")));

        // `dir` defaults to `in`; anything else is empty (mock.ts:801).
        let pending = call("lightroom_pending", json!({}));
        let packages = pending["packages"].as_array().expect("packages");
        assert_eq!(packages.len(), 2);
        assert_eq!(packages[0]["name"], json!("challenge-bathurst-1763600000"));
        assert_eq!(packages[0]["photos"], json!(64));
        assert_eq!(packages[1]["age_s"], json!(7200));
        assert_eq!(
            call("lightroom_pending", json!({ "dir": "out" })),
            json!({ "packages": [] })
        );

        // mock.ts:810: 66% of the album matched.
        let import = call("lightroom_import", json!({ "jobId": 1 }));
        assert_eq!(import["matched"], json!(42));
        assert_eq!(import["unmatched"], json!(22));
        assert_eq!(import["missing"], json!(9));
        assert_eq!(import["percent"], json!(66));
    }

    /// The bench, the plug-in card and start-up status have no `mock.ts` case:
    /// its default answers null (`mock.ts:1047`), and so does the Rust mock.
    #[test]
    fn the_unmocked_actions_answer_null_like_the_browser_mocks_default() {
        for (action, args) in [
            ("bench_pick", json!({})),
            ("bench_run", json!({ "items": [], "models": [] })),
            ("describe_image", json!({ "path": "x.jpg" })),
            ("lightroom_plugin_status", json!({})),
            ("install_lightroom_plugin", json!({})),
            ("remove_lightroom_plugin", json!({})),
            ("startup_status", json!({})),
            ("model_overrides", json!({})),
        ] {
            assert_eq!(call(action, args), Value::Null, "{action}");
        }
    }

    /// `scan_status` (`mock.ts:845`): a finished album is done with nothing
    /// queued, and the scanning one reads running.
    #[test]
    fn scan_status_of_a_finished_album_is_done() {
        let status = call("scan_status", json!({ "jobId": 1 }));
        assert_eq!(status["state"], json!("done"));
        assert_eq!(status["paused"], json!(false));
        assert_eq!(status["progress"], Value::Null);
        assert_eq!(status["queue_position"], Value::Null);
        assert_eq!(status["resume_stage"], json!("done"));
        let scanning = call("scan_status", json!({ "jobId": 3 }));
        assert_eq!(scanning["state"], json!("running"));
    }

    /// The asset accessors hand the image services the same files the mock's
    /// payloads name: a frame's thumbnail and view, a detection's frame crop,
    /// and the album cover.
    #[test]
    fn asset_paths_are_the_mocks_image_files() {
        let mock = mock();
        assert!(mock.thumb_path(1000).unwrap().ends_with("thumb-1000.jpg"));
        assert!(mock.preview_path(1000).unwrap().ends_with("view-1000.jpg"));
        // Detection 5000 is frame 1000's car; its crop is painted per frame.
        assert!(mock.crop_path(5000).unwrap().ends_with("crop-1000.jpg"));
        assert!(mock
            .cover_path(1, false)
            .unwrap()
            .ends_with("thumb-1000.jpg"));
    }

    #[test]
    fn set_dealer_car_info_persists_and_dealer_tagger_row_reflects_experimental_autodownload() {
        let mock = mock();
        let models = mock.call("models_status", json!({})).unwrap();
        let dealer_row = models["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == json!("dealer-tagger"))
            .expect("dealer-tagger row");
        assert_eq!(dealer_row["experimental"], json!(true));
        assert!(dealer_row["detail"]
            .as_str()
            .unwrap_or("")
            .contains("Auto-downloaded"));

        mock.call(
            "update_job_settings",
            json!({ "jobId": 1, "patch": { "scan_profile": "auto-dealer", "use_dealer_tagger": true } }),
        )
        .unwrap();
        let saved = mock
            .call(
                "set_dealer_car_info",
                json!({
                    "jobId": 1,
                    "info": {
                        "plate": "  ABC123 ",
                        "plateAuto": true,
                        "make": " Mazda ",
                        "model": "MX-5",
                        "year": "2023",
                        "odometerKm": "18200",
                        "stockNo": "D-42"
                    }
                }),
            )
            .unwrap();
        assert_eq!(saved["dealerCarInfo"]["plate"], json!("ABC123"));
        assert_eq!(saved["dealerCarInfo"]["plateAuto"], json!(true));
        assert_eq!(saved["dealerCarInfo"]["make"], json!("Mazda"));

        let review = mock.review(1).unwrap();
        assert_eq!(
            review.workflow.as_ref().map(|w| w.id.as_str()),
            Some("dealership")
        );
        let info = review.dealer_car_info.expect("persisted dealer car info");
        assert_eq!(info.plate, "ABC123");
        assert!(info.plate_auto);
        assert_eq!(info.odometer_km, "18200");
        assert_eq!(info.stock_no, "D-42");

        // Changing the plate clears plate_auto.
        let edited = mock
            .call(
                "set_dealer_car_info",
                json!({
                    "jobId": 1,
                    "info": { "plate": "ZZZ999", "plateAuto": false }
                }),
            )
            .unwrap();
        assert_eq!(edited["dealerCarInfo"]["plate"], json!("ZZZ999"));
        assert_eq!(edited["dealerCarInfo"]["plateAuto"], json!(false));
    }
}
