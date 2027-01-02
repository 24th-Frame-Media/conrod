//! Everything tunable, persisted to `settings.json` in the data directory.
//!
//! Reading is tolerant, since the file on disk may predate fields this
//! struct has added or removed: unknown keys are ignored, a value of the
//! wrong type is ignored rather than stored and left to fail later, and the
//! sharpness thresholds are retired when they were set against an older
//! scale.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Focus score at or above which a frame reads as sharp. The one definition:
/// `conrod-vision`'s sharpness measure re-exports both of these.
pub const SHARP_AT: f64 = 0.825;
/// Focus score below which a frame reads as blurred.
pub const BLURRED_BELOW: f64 = 0.606;
/// Bumped whenever the focus scale is re-derived; see `load`.
pub const FOCUS_SCALE: i64 = 3;
/// Bumped by the burst-gap migration: a file without it predates per-album
/// gaps. See [`migrate_burst_gap`].
pub const BURST_GAP_SCALE: i64 = 1;
/// Bumped by the moment-service migration: a file without it predates
/// `moments_services`. See [`migrate_moments_services`].
pub const MOMENTS_SERVICES_SCALE: i64 = 1;
/// Bumped by the per-service reasoning migration: a file without it has
/// service entries that predate `reasoning`. See [`migrate_service_reasoning`].
pub const SERVICE_REASONING_SCALE: i64 = 1;
/// The old default for `burst_gap`. The engine used to ignore it as a sentinel
/// (and grouped at 1.5 s), so stored files carrying it mean the old default,
/// not four seconds. The migration rewrites it once.
pub const LEGACY_IGNORED_BURST_GAP: f64 = 4.0;
/// Default Ollama endpoint, shared by every crate that talks to it.
pub const DEFAULT_VLM_HOST: &str = "http://127.0.0.1:11434";

/// An album's workflow, as stored in `workflow_mode`: the full pipeline.
pub const WORKFLOW_BOTH: &str = "both";
/// Scan and cull, but never identify.
pub const WORKFLOW_CULL: &str = "cull";
/// Scan and identify every subject, with no automatic culling.
pub const WORKFLOW_IDENTIFY: &str = "identify";

/// Identify only the effective keeper: the frame the photographer picked by
/// hand when its burst has one, otherwise the pick `pick_keepers` marked on the
/// detection or its frame. The default, and the cheap lane.
pub const IDENTIFY_KEEPERS: &str = "keepers";
/// Identify every unreviewed, non-bystander subject, culled or not.
pub const IDENTIFY_EVERYTHING: &str = "everything";

/// The one normaliser for `identify_scope`, shared by the settings loader, the
/// scan sheet, the identify command and every reader of the album's choice:
/// surrounding space and case are ignored, and a word this build does not know
/// reads as [`IDENTIFY_KEEPERS`], so an old or nonsense value keeps the cheap
/// lane.
pub fn identify_scope_word(word: &str) -> &'static str {
    match word.trim().to_ascii_lowercase().as_str() {
        IDENTIFY_EVERYTHING => IDENTIFY_EVERYTHING,
        _ => IDENTIFY_KEEPERS,
    }
}

/// The race-number reader choices for `number_reader`: the v5 Roundel reader
/// (`"roundel"`, Conrod's own detector + PARSeq + selector) or the legacy
/// PP-OCR whole-crop reader (`"pp-ocr"`).
pub const NUMBER_READER_ROUNDEL: &str = "roundel";
pub const NUMBER_READER_PPOCR: &str = "pp-ocr";
/// Default `roundel_threshold`: the Roundel selector's default operating
/// point (mode "ours"). A read below it abstains.
pub const DEFAULT_ROUNDEL_THRESHOLD: f64 = 0.68;
/// Default `entry_fast_path_confidence`: the Roundel selector's conservative
/// operating point. Only a read at or above it may skip the vision model.
pub const DEFAULT_ENTRY_FAST_PATH_CONFIDENCE: f64 = 0.84;

/// Driver side used to map physical vehicle left/right (`L`/`R`) for the
/// experimental dealership shot tagger.
pub const DEALER_DRIVE_RHD: &str = "rhd";
pub const DEALER_DRIVE_LHD: &str = "lhd";

/// Normalise `dealer_drive_side`: `"lhd"` if explicitly requested, else `"rhd"`.
pub fn dealer_drive_side_word(word: &str) -> &'static str {
    match word.trim().to_ascii_lowercase().as_str() {
        DEALER_DRIVE_LHD => DEALER_DRIVE_LHD,
        _ => DEALER_DRIVE_RHD,
    }
}

/// Horizontal-flip TTA policy for the experimental dealership shot tagger.
pub const DEALER_TTA_AUTO: &str = "auto";
pub const DEALER_TTA_ON: &str = "on";
pub const DEALER_TTA_OFF: &str = "off";

/// Normalise `dealer_tagger_tta`: `"on"`, `"off"`, or `"auto"` (GPU TTA, CPU fast).
pub fn dealer_tagger_tta_word(word: &str) -> &'static str {
    match word.trim().to_ascii_lowercase().as_str() {
        DEALER_TTA_ON => DEALER_TTA_ON,
        DEALER_TTA_OFF => DEALER_TTA_OFF,
        _ => DEALER_TTA_AUTO,
    }
}

/// The one normaliser for `number_reader`, shared by the settings loader and
/// every reader of the choice: surrounding space and case are ignored. An
/// unknown word reads as [`NUMBER_READER_PPOCR`] (never silently switches to
/// Roundel); a missing setting uses the Roundel default.
pub fn number_reader_word(word: &str) -> &'static str {
    match word.trim().to_ascii_lowercase().replace('_', "-").as_str() {
        NUMBER_READER_ROUNDEL => NUMBER_READER_ROUNDEL,
        _ => NUMBER_READER_PPOCR,
    }
}

/// A 0-to-1 threshold as stored: a finite value clamped into range, anything
/// else (a hand-built NaN) the given default.
pub fn threshold_or_default(value: f64, default: f64) -> f64 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        default
    }
}

/// Default order of the three Identify stages: OCR, then Decision, then Vision.
pub const DEFAULT_IDENTIFY_ORDER: [&str; 3] = ["ocr", "decision", "vision"];

/// The Identify stage keys, in the default order. Used by the order, the
/// stage switches and the screens that number the stages.
pub const IDENTIFY_STAGES: [&str; 3] = DEFAULT_IDENTIFY_ORDER;

/// Normalise a configured Identify stage order into a valid 3-stage permutation
/// of `["ocr", "decision", "vision"]`. Strips optional `identify:` prefixes,
/// ignores unknown entries, deduplicates, and appends any missing stages in
/// default order.
pub fn normalize_identify_order(order: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(3);
    for raw in order {
        let trimmed = raw.trim().to_ascii_lowercase();
        let key = trimmed.strip_prefix("identify:").unwrap_or(&trimmed);
        if matches!(key, "ocr" | "decision" | "vision") && !out.iter().any(|s| s == key) {
            out.push(key.to_string());
        }
    }
    for def in DEFAULT_IDENTIFY_ORDER {
        if !out.iter().any(|s| s == def) {
            out.push(def.to_string());
        }
    }
    out
}

/// The one normaliser for `workflow_mode`, shared by the settings loader, the
/// scan sheet and every reader of the album's choice: surrounding space and
/// case are ignored, and a word this build does not know reads as
/// [`WORKFLOW_BOTH`], so an old or nonsense value keeps today's pipeline.
pub fn workflow_mode_word(word: &str) -> &'static str {
    match word.trim().to_ascii_lowercase().as_str() {
        WORKFLOW_CULL => WORKFLOW_CULL,
        WORKFLOW_IDENTIFY => WORKFLOW_IDENTIFY,
        _ => WORKFLOW_BOTH,
    }
}

/// The one normaliser for `moments_strategy`, shared by the settings loader and
/// every reader of the strategy: surrounding space and case are ignored, and a
/// word this build does not know reads as `least_busy`.
pub fn moments_strategy_word(word: &str) -> &'static str {
    match word.trim().to_ascii_lowercase().as_str() {
        "round_robin" => "round_robin",
        "random" => "random",
        _ => "least_busy",
    }
}

/// The gap to group with: a positive, finite setting is honoured as-is;
/// anything else is [`crate::bursts::DEFAULT_BURST_GAP_SECONDS`].
pub fn burst_gap_or_default(gap: f64) -> f64 {
    if gap.is_finite() && gap > 0.0 {
        gap
    } else {
        crate::bursts::DEFAULT_BURST_GAP_SECONDS
    }
}

/// One-time migration of a stored settings map (the global file or an album's
/// `settings_json`): before per-album gaps, 4.0 was the ignored default and
/// every album grouped at 1.5 s. Such a map has no `burst_gap_scale`, so its
/// 4.0 becomes 1.5 and the marker is written; afterwards a 4.0 is a real
/// choice and is left alone. Returns whether anything was rewritten.
pub fn migrate_burst_gap(map: &mut Map<String, Value>) -> bool {
    if map.get("burst_gap_scale").and_then(Value::as_i64) == Some(BURST_GAP_SCALE) {
        return false;
    }
    let legacy = map.get("burst_gap").and_then(Value::as_f64) == Some(LEGACY_IGNORED_BURST_GAP);
    if legacy {
        map.insert(
            "burst_gap".into(),
            Value::from(crate::bursts::DEFAULT_BURST_GAP_SECONDS),
        );
    }
    map.insert("burst_gap_scale".into(), Value::from(BURST_GAP_SCALE));
    true
}

/// The blur levels a photo can be judged at, the strictest first.
pub const BLUR_WORDS: [&str; 4] = ["critical", "strict", "moderate", "lenient"];

/// One-time move in the global settings file: the setup wrote the blur level it
/// was given into the photographer's profile, where it won over the one on the
/// Settings page without that page saying so. There is one level now,
/// `blur_strictness`, and the profile's becomes it. Returns whether anything was
/// rewritten.
pub fn migrate_profile_blur(map: &mut Map<String, Value>) -> bool {
    let Some(level) = map
        .get_mut("user_profile")
        .and_then(Value::as_object_mut)
        .and_then(|profile| profile.remove("blur"))
    else {
        return false;
    };
    if level
        .as_str()
        .is_some_and(|word| BLUR_WORDS.contains(&word))
    {
        map.insert("blur_strictness".into(), level);
        map.insert("blur_explicit".into(), Value::Bool(true));
    }
    true
}

/// One-time migration of a stored settings map (the global file or an album's
/// `settings_json`): before `moments_services`, the moments lane chose a
/// transport and one cloud model per provider. Synthesise the service list the
/// lane now reads, once, then retire the legacy fields so no second version is
/// ever written. `moments_backend=vlm` is the car reader: it leaves the list
/// off and turns the fallback on. The threshold is left alone (it is per
/// album). Returns whether anything was rewritten.
pub fn migrate_moments_services(map: &mut Map<String, Value>) -> bool {
    if map.get("moments_services_scale").and_then(Value::as_i64) == Some(MOMENTS_SERVICES_SCALE) {
        return false;
    }
    fn word(map: &Map<String, Value>, key: &str) -> String {
        map.get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    }
    let stored_list = map
        .get("moments_services")
        .and_then(Value::as_array)
        .is_some_and(|list| !list.is_empty());
    if !stored_list {
        let mut services: Vec<MomentsService> = Vec::new();
        let backend = word(map, "moments_backend");
        let backend = if backend.is_empty() {
            "vlm"
        } else {
            backend.as_str()
        };
        if backend != "vlm" {
            let mut transport = word(map, "moments_transport");
            if transport.is_empty() {
                transport = "auto".into();
            }
            let use_decider = map
                .get("use_decider")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let local_wanted = matches!(transport.as_str(), "auto" | "in_process");
            let openrouter_wanted = matches!(transport.as_str(), "auto" | "openrouter");
            let opencode_wanted = matches!(transport.as_str(), "auto" | "opencode");
            if use_decider && local_wanted {
                services.push(MomentsService {
                    id: "moments-local".into(),
                    provider: "in_process".into(),
                    ..MomentsService::default()
                });
            }
            let openrouter_key = word(map, "moments_openrouter_key");
            if openrouter_wanted && !openrouter_key.is_empty() {
                let model = word(map, "moments_openrouter_model");
                services.push(MomentsService {
                    id: "moments-openrouter".into(),
                    provider: "openrouter".into(),
                    model: if model.is_empty() {
                        "perplexity/pplx-decider-flash-v1.3:free".into()
                    } else {
                        model
                    },
                    api_key: openrouter_key,
                    enabled: true,
                    ..MomentsService::default()
                });
            }
            let opencode_key = word(map, "moments_opencode_key");
            if opencode_wanted && !opencode_key.is_empty() {
                let model = word(map, "moments_opencode_model");
                services.push(MomentsService {
                    id: "moments-opencode".into(),
                    provider: "opencode".into(),
                    model: if model.is_empty() {
                        "jev-1.13".into()
                    } else {
                        model
                    },
                    api_key: opencode_key,
                    enabled: true,
                    ..MomentsService::default()
                });
            }
        }
        map.insert(
            "moments_services".into(),
            serde_json::to_value(services).expect("a service list serialises"),
        );
    }
    map.entry("moments_vlm_fallback")
        .or_insert(Value::Bool(true));
    let strategy = word(map, "moments_strategy");
    map.insert(
        "moments_strategy".into(),
        Value::String(moments_strategy_word(&strategy).into()),
    );
    map.insert(
        "moments_services_scale".into(),
        Value::from(MOMENTS_SERVICES_SCALE),
    );
    for key in [
        "moments_backend",
        "moments_transport",
        "moments_openrouter_model",
        "moments_openrouter_key",
        "moments_opencode_model",
        "moments_opencode_key",
    ] {
        map.remove(key);
    }
    true
}

/// One-time migration of a stored settings map: service entries written before
/// per-service thinking have no `reasoning` flag. Stamp each with the global
/// `vlm_reasoning` (false when that too is absent), so an old entry keeps the
/// behaviour it had -- the one switch the whole list followed -- and the field
/// is always present for the settings card. A marked map is left alone, so a
/// choice made since stays. Returns whether anything was rewritten.
pub fn migrate_service_reasoning(map: &mut Map<String, Value>) -> bool {
    if map.get("service_reasoning_scale").and_then(Value::as_i64) == Some(SERVICE_REASONING_SCALE) {
        return false;
    }
    let global = map
        .get("vlm_reasoning")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    for key in ["vlm_services", "moments_services"] {
        let Some(list) = map.get_mut(key).and_then(Value::as_array_mut) else {
            continue;
        };
        for entry in list.iter_mut() {
            let Some(object) = entry.as_object_mut() else {
                continue;
            };
            object.entry("reasoning").or_insert(Value::Bool(global));
        }
    }
    map.insert(
        "service_reasoning_scale".into(),
        Value::from(SERVICE_REASONING_SCALE),
    );
    true
}

/// Can this provider answer a vision ask? A vision provider is somewhere a
/// crop can be POSTed to, so every cloud name and `ollama` qualify.
/// `in_process` (and its old spelling `local`) is the moments lane's own seat:
/// the decision model on this machine, with no HTTP transport at all, so it is
/// never a vision provider. A vision list that holds one is the two service
/// lists conflated, and asking it fails every crop with "unknown vision
/// provider".
pub fn is_vision_provider(provider: &str) -> bool {
    !matches!(
        provider.trim().to_ascii_lowercase().as_str(),
        "in_process" | "local"
    )
}

/// One-time cleanup of a stored settings map: drop any `vlm_services` entry
/// whose provider is the moments lane's own seat (`in_process`). `moments_services`
/// is left alone -- that is where such a row belongs -- and a clean list is not
/// touched, so a re-run is free. Returns whether a row was dropped.
pub fn drop_builtin_vision_services(map: &mut Map<String, Value>) -> bool {
    let Some(list) = map.get_mut("vlm_services").and_then(Value::as_array_mut) else {
        return false;
    };
    let before = list.len();
    list.retain(
        |entry| match entry.get("provider").and_then(Value::as_str) {
            Some(provider) => is_vision_provider(provider),
            None => true,
        },
    );
    list.len() < before
}

/// The most workers each pool may use, by what it waits on. Documented so the
/// Settings screen can show the cap rather than letting a user set 40.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct WorkerCaps {
    /// The cull pool (read, detect, sharpness): past ~16 workers the
    /// hyperthreads and E-cores add little (10.1, 12.3, 13.8 and 14.4
    /// frames/s at 8, 12, 16 and 20 workers on a 20-thread laptop).
    pub cull: i64,
    /// Thumbnail backfill: disk- and JPEG-encoder bound, not cores.
    pub preview: i64,
    /// YOLO sessions: each one's weights live in VRAM on a GPU build, so this
    /// stays at two where the provider takes two concurrent sessions
    /// (Windows DirectML); Linux's WebGPU shares one Dawn context and runs one
    /// (see `conrod_vision::detect::detect_workers_for`).
    pub detect: i64,
    /// Identify workers: each one holds an Ollama conversation, so this is
    /// Ollama's own `OLLAMA_NUM_PARALLEL` (4 by default). More workers only
    /// queue on the server.
    pub identify: i64,
    /// Cores this machine has.
    pub cores: i64,
}

/// Clamp a stored worker count into `1..=cap`, falling back to `fallback` for a
/// nonsense value.
pub fn clamp_workers(setting: i64, cap: i64, fallback: i64) -> i64 {
    if setting >= 1 {
        setting.min(cap)
    } else {
        fallback.clamp(1, cap)
    }
}

impl Default for WorkerCaps {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map_or(8, |n| n.get()) as i64;
        WorkerCaps {
            cull: 16,
            preview: 4,
            detect: 2,
            identify: 4,
            cores,
        }
    }
}

/// The caps for this machine.
pub fn worker_caps() -> WorkerCaps {
    WorkerCaps::default()
}

/// `CONROD_HOME`, else `%USERPROFILE%\.conrod` (or `.conrod-dev` in dev mode)
/// -- deliberately not LOCALAPPDATA, which sandboxed hosts redirect into a
/// per-app container.
pub fn data_root() -> PathBuf {
    if let Some(home) = std::env::var_os("CONROD_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(home);
    }
    let profile = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .unwrap_or_default();
    PathBuf::from(profile).join(if dev_mode() { ".conrod-dev" } else { ".conrod" })
}

/// `--dev` on the command line, or `CONROD_DEV=1` / `true` / `yes` / `on`: a
/// development run. Every data path then lives under `~/.conrod-dev`, so a dev
/// instance and the release app never share a database.
pub fn dev_mode() -> bool {
    if let Some(value) = std::env::var_os("CONROD_DEV") {
        return value.to_str().is_some_and(is_dev_value);
    }
    std::env::args_os().skip(1).any(|arg| arg == "--dev")
}

fn is_dev_value(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// The Vite dev server's address in dev mode (its `--port` in package.json).
pub const DEFAULT_DEV_URL: &str = "http://localhost:1420";

/// Where the Vite dev server serves the UI: `--dev-url <url>` (or
/// `--dev-url=<url>`), then `CONROD_DEV_URL`, then [`DEFAULT_DEV_URL`].
pub fn dev_url() -> String {
    // `args_os`, not `args`: a non-UTF-8 argument must not panic the
    // process here; it simply is not a `--dev-url` flag.
    dev_url_from(
        std::env::args_os()
            .skip(1)
            .filter_map(|arg| arg.into_string().ok()),
        std::env::var("CONROD_DEV_URL").ok(),
    )
}

fn dev_url_from(args: impl IntoIterator<Item = String>, env: Option<String>) -> String {
    let mut args = args.into_iter().peekable();
    while let Some(arg) = args.next() {
        let value = if let Some(value) = arg.strip_prefix("--dev-url=") {
            Some(value.to_string())
        } else if arg == "--dev-url" {
            args.next().filter(|value| !value.starts_with("--"))
        } else {
            None
        };
        if let Some(value) = value.filter(|value| !value.trim().is_empty()) {
            return value;
        }
    }
    env.filter(|url| !url.trim().is_empty())
        .map(|url| url.trim().to_string())
        .unwrap_or_else(|| DEFAULT_DEV_URL.into())
}

/// Whether `url`'s host and port accept a TCP connection right now: the app
/// loads the bundled UI when the dev server is not running.
pub fn dev_server_reachable(url: &str) -> bool {
    use std::net::{TcpStream, ToSocketAddrs};
    let Some((host, port)) = dev_host_port(url) else {
        return false;
    };
    let Ok(addrs) = (host.as_str(), port).to_socket_addrs() else {
        return false;
    };
    addrs.into_iter().any(|addr| {
        TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(250)).is_ok()
    })
}

/// `http://localhost:1420/` -> `("localhost", 1420)`.
fn dev_host_port(url: &str) -> Option<(String, u16)> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    if authority.is_empty() {
        return None;
    }
    let default_port = if scheme.eq_ignore_ascii_case("https") {
        443
    } else {
        80
    };
    match authority.rsplit_once(':') {
        Some((host, port)) => Some((host.to_string(), port.parse().ok()?)),
        None => Some((authority.to_string(), default_port)),
    }
}

/// A settings file that could not be read, moved aside instead of being
/// silently replaced by the defaults. `backup` is where the unreadable file now
/// lives (`settings.json.corrupt-<unix millis>`), `error` is the parse error.
/// The screen surfaces it; the next `save` writes a clean file and clears it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CorruptSettings {
    pub backup: String,
    pub error: String,
}

fn default_high_star_label() -> String {
    "Green".into()
}

fn default_mid_star_label() -> String {
    "Yellow".into()
}

fn default_low_star_label() -> String {
    "Red".into()
}

fn default_auto_pick_min_stars() -> i64 {
    3
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub detect_model: String,
    pub detect_imgsz: i64,
    pub detect_conf: f64,
    pub min_box_fraction: f64,
    pub max_vehicles_per_frame: i64,
    pub include_cars: bool,
    pub include_bikes: bool,
    pub include_trucks: bool,
    pub crop_padding: f64,
    pub dominant_subject_fraction: f64,
    pub crop_min_edge: i64,
    pub crop_max_edge: i64,
    pub read_plates: bool,
    pub plate_model: String,
    pub plate_conf: f64,
    pub plate_ocr_edge: i64,
    pub plate_pad_x: f64,
    pub plate_pad_y: f64,
    pub plate_reader: bool,
    pub plate_reader_model: String,
    pub plate_reader_min_conf: f64,
    pub plate_native_search: bool,
    pub plate_native_lower: f64,
    pub plate_tile_edge: i64,
    pub plate_tile_overlap: f64,
    pub plate_min_len: i64,
    pub plate_max_len: i64,
    pub max_plates_per_vehicle: i64,
    pub read_numbers: bool,
    /// Which reader reads race numbers: [`NUMBER_READER_ROUNDEL`] ("roundel",
    /// the v5 detector/reader/selector) or [`NUMBER_READER_PPOCR`] ("pp-ocr",
    /// the legacy whole-crop and plate-crop PP-OCR reads). Default Roundel;
    /// normalised by [`number_reader_word`]. Plates and unrelated visible
    /// text keep their own readers either way -- only the race-number read
    /// switches.
    pub number_reader: String,
    /// Below this selector probability the Roundel reader abstains (no race
    /// number): [`DEFAULT_ROUNDEL_THRESHOLD`] (0.68, the default operating
    /// point). Only consulted when `number_reader` is "roundel".
    pub roundel_threshold: f64,
    pub ocr_accept_confidence: f64,
    pub number_min_len: i64,
    pub number_max_len: i64,
    pub read_text: bool,
    /// Ask the vision model for visible action effects (dust, smoke, airborne,
    /// flames) as well as identity. Identity-only shoots can turn it off.
    pub read_action: bool,
    pub text_min_confidence: f64,
    pub text_min_length: i64,
    pub max_text_items: i64,
    pub use_vlm: bool,
    /// The reader every album uses: [`crate::packs::PACK_AUTO`] ("auto") lets
    /// the album's shoot type decide, or a pack id (for example "people").
    pub vlm_pack: String,
    /// Which size of the built-in models to use: "auto" (the default: Best
    /// when it fits the card, else Smaller), "best" or "small". One setting
    /// for the Spotter and the Decider (see [`crate::model_size`]).
    pub model_size: String,
    /// Developer override: a local GGUF path or catalogue file name for the
    /// built-in spotter. Empty uses the hardcoded default (or `CONROD_VLM_MODEL`).
    pub vlm_override_model: String,
    /// Developer override: the spotter's vision projector path or file name.
    pub vlm_override_mmproj: String,
    /// Developer override: a prompt text file for the spotter.
    pub vlm_override_prompt: String,
    /// Developer override: a name shown in the status area.
    pub vlm_override_name: String,
    /// Developer override: the in-process decision model's GGUF path.
    pub decider_override_model: String,
    /// Developer override: the decision model's vision projector path.
    pub decider_override_mmproj: String,
    /// Developer override: a name shown in the status area.
    pub decider_override_name: String,
    pub vlm_provider: String,
    pub vlm_model: String,
    pub vlm_host: String,
    pub vlm_extra_hosts: String,
    pub vlm_api_key: String,
    pub anthropic_key_kind: String,
    /// Every VLM endpoint to spread calls over. Empty on an older file; `load`
    /// seeds it from the single-provider fields above, which stay for that.
    pub vlm_services: Vec<VlmService>,
    /// "least_busy", "round_robin" or "random".
    pub vlm_strategy: String,
    pub vlm_max_retries: i64,
    pub vlm_timeout: f64,
    pub vlm_input_edge: i64,
    /// Let the vision model think step by step before it answers. Off by
    /// default: a structured identification reply gains nothing from it, and
    /// a thinking model otherwise spends its whole token budget reasoning.
    pub vlm_reasoning: bool,
    pub burst_second_look: bool,
    pub group_by_burst: bool,
    /// Seconds between two frames of one camera that still belong to one
    /// burst. Per album; [`DEFAULT_BURST_GAP_SECONDS`] when unset.
    pub burst_gap: f64,
    /// Set by the one-time burst-gap migration (see `migrate_burst_gap`): once
    /// present, a stored 4.0 is a real choice and is never rewritten.
    pub burst_gap_scale: i64,
    /// How eagerly a time burst is split into moments: "off" (one stack per
    /// burst), "gentle", "normal" or "eager". An album's explicit choice; an
    /// unknown word reads as "normal".
    pub grouping_sensitivity: String,
    /// Seconds between two frames of a burst that count as a pause: the next
    /// frame starts a new moment if the picture also changed. 0 disables the
    /// pause cut.
    pub grouping_pause: f64,
    /// Compare a pan's box like any other, rather than allowing it to travel
    /// further between frames.
    pub grouping_keep_pans: bool,
    /// Join neighbouring time bursts that look like the same subject a few
    /// seconds apart (see `bursts::merge_bursts`). Off, the time cut is final.
    pub grouping_merge: bool,
    /// Anchor a frame the detector missed on the camera's focus area. Off, such
    /// a frame has no subject at all.
    pub grouping_focus_anchor: bool,
    /// Give every frame a stack of its own. Off, a regroup stops stacking at
    /// all: no burst or moment key is shared, and no keeper is suggested.
    pub grouping_stacks: bool,
    /// What this album's scan does: "both" (scan, cull and identify),
    /// "cull" (no identification lane) or "identify" (no automatic cull, and
    /// every subject identified). Normalised by [`workflow_mode_word`]; an
    /// album saved without it keeps today's "both".
    pub workflow_mode: String,
    /// Which subjects this album's identify lane works on: "keepers" (the
    /// effective keeper -- a hand pick, or the engine's suggestion when the
    /// burst has no hand pick) or "everything" (every unreviewed, non-bystander
    /// subject, culled or not). Normalised by [`identify_scope_word`]; an album
    /// saved without it keeps "keepers".
    pub identify_scope: String,
    /// Read plates, numbers and visible text before the decision and vision
    /// stages. On by default, which is today's behaviour; a per-album override
    /// turns it off in either direction.
    pub identify_ocr: bool,
    /// Ask the decision model for moments, type suggestions and burst peaks
    /// between OCR and Vision. On by default, which is today's behaviour; a
    /// per-album override turns it off.
    pub identify_decision: bool,
    /// Order in which Identify runs its three stages (`"ocr"`, `"decision"`,
    /// `"vision"`). Normalised via [`normalize_identify_order`].
    pub identify_order: Vec<String>,
    /// Allow OCR, Decision, and Vision to run concurrently in parallel. When
    /// both local Decider and local Vision exceed card VRAM, CPU OCR still runs
    /// in parallel while Decision and Vision take turns in `identify_order`.
    pub identify_parallel: bool,
    pub sharp_at: f64,
    pub blurred_below: f64,
    pub focus_scale: i64,
    pub auto_reject_below_stars: i64,
    /// Minimum star rating required to auto-pick a burst winner (`0` = any, `1..=5` = star floor).
    #[serde(default = "default_auto_pick_min_stars")]
    pub auto_pick_min_stars: i64,
    pub import_existing_ratings: bool,
    pub cull_blurred: bool,
    /// Rate and cull a frame blown out or crushed beyond what a RAW can give
    /// back (`flaw`). Presets that shoot in the dark or in high key are exempt.
    pub cull_exposure: bool,
    pub mark_burst_picks: bool,
    pub pick_label: String,
    /// Colour label for 4–5 star frames ("Green" by default).
    #[serde(default = "default_high_star_label")]
    pub high_star_label: String,
    /// Colour label for 3 star frames ("Yellow" by default).
    #[serde(default = "default_mid_star_label")]
    pub mid_star_label: String,
    /// Colour label for 1–2 star and rejected frames ("Red" by default).
    #[serde(default = "default_low_star_label")]
    pub low_star_label: String,
    pub use_known_vehicles: bool,
    pub identify_make_model: bool,
    pub identify_colour: bool,
    pub identify_team: bool,
    pub group_vehicles: bool,
    /// Read make/model with the local DINOv2 linear head as well as the VLM.
    /// Fills a blank model above the head's calibrated threshold and never
    /// overwrites a stronger reading. Off simply means the VLM alone.
    pub use_vehicle_classifier: bool,
    pub respect_culling: bool,
    pub skip_rejected: bool,
    pub write_rating: bool,
    pub write_label: bool,
    pub overwrite_rating: bool,
    pub overwrite_label: bool,
    pub min_rating: i64,
    pub require_label: String,
    pub close_to_tray: bool,
    /// Look for newer builds of Conrod's own models on Hugging Face once a
    /// day, in the background. Off, only "Check now" looks.
    pub check_model_updates: bool,
    pub write_sidecar_for_raw: bool,
    pub overwrite_caption: bool,
    pub keyword_prefix: String,
    pub write_plate_keyword: bool,
    pub write_caption: bool,
    /// Optional extra: keep the Conrod Bridge plug-in installed in Lightroom
    /// Classic and let Conrod's verdicts reach the catalog live. Off by
    /// default; Conrod writes stars, picks and colour labels to the files
    /// without it.
    pub lightroom_bridge: bool,
    /// When exporting to Lightroom Classic, include per-car/competitor
    /// collection names alongside the album's keepers collection.
    #[serde(default)]
    pub lightroom_car_collections: bool,
    /// Lightroom is on another computer: show what Conrod can do with it here
    /// too. Where Lightroom is found that needs no asking.
    pub use_lightroom: bool,
    /// Run `greycard library index <folder>` in the background after writing XMP sidecars.
    #[serde(default)]
    pub greycard_sync: bool,
    /// The preset this album remembers (its catalogue id), so the preset
    /// picker can open on it. Empty means the album remembers none. An
    /// album stores its own choice in its `settings_json`; the global
    /// settings only carry it as the copy a new album would start from.
    #[serde(default)]
    pub preset: String,
    /// The remembered preset's name, as shown in the picker. Empty with
    /// [`Settings::preset`] when neither is known.
    #[serde(default)]
    pub preset_name: String,
    /// The program the remembered preset was applied with (`greycard`,
    /// `lightroom` or `darktable`). Empty with [`Settings::preset`].
    #[serde(default)]
    pub preset_program: String,
    /// When an album finishes, write its stars and suggested picks (the pick
    /// colour label, because Lightroom keeps pick flags catalog-only). Off,
    /// only an export does it.
    pub auto_apply: bool,
    /// The newest imported batch's lower edge: frames with an image id above
    /// this were added by the most recent import that added anything, so they
    /// are the newest session. 0 (the default, and what an album saved before
    /// this field existed reads as) means every frame is in the newest
    /// session. Per album: written when new frames join an existing album,
    /// and left alone by a scan that adds nothing.
    #[serde(default)]
    pub newest_session_after_id: i64,
    pub analysis_workers: i64,
    pub preview_workers: i64,
    pub detect_workers: i64,
    pub workers: i64,
    pub extra: Map<String, Value>,
    /// What kind of shoot a new scan defaults to.
    pub scan_profile: String,
    /// Per-preset capability overrides, by preset name: `true` re-enables a
    /// type the registry ships disabled, `false` hides an enabled one. A
    /// missing name follows [`crate::capabilities::CAPABILITIES`].
    pub preset_overrides: BTreeMap<String, bool>,
    /// The album's own on/off choice for each detector and reader, by
    /// `profile::Feature` key ("vehicles", "people", "numbers", ...). A
    /// missing key follows the shoot preset; see `Settings::lanes`.
    pub overrides: Map<String, Value>,
    /// What the photographer told the setup wizard (see
    /// `user_profile::UserProfile`): the shoot types they work in and their
    /// own defaults per type. Global; an album never reads it, it only takes
    /// a copy of its type's defaults when it is created (`user_defaults`).
    pub user_profile: Map<String, Value>,
    /// The photographer's defaults for this album's shoot type, copied from
    /// `user_profile` when the album was created. Between the album's own
    /// `overrides` and the preset policy; see `Settings::lanes`. Always empty
    /// in the global settings, so an album saved before this existed has none.
    pub user_defaults: Map<String, Value>,
    /// Score the subject crop with NIMA technical quality and use it only as
    /// a burst tiebreak after sharpness. Opt-in: off until the model is
    /// installed and a photographer turns it on.
    pub use_quality_score: bool,
    /// Experimental local Dealership Shot Tagger ONNX (`kapsikkum/conrod-dealer`).
    /// Enabled by default for `auto-dealer` albums; can be toggled off in Settings.
    pub use_dealer_tagger: bool,
    /// Driver side (`"rhd"` or `"lhd"`) for mapping physical left/right angles.
    pub dealer_drive_side: String,
    /// Flip-check TTA policy (`"auto"`, `"on"`, or `"off"`). `"auto"` enables
    /// batch-2 TTA on GPU and fast batch-1 inference on CPU.
    pub dealer_tagger_tta: String,
    /// Run the Conrod Decider decision model (in-process, on the GPU) where a scan asks it
    /// questions. Opt-in: the model is a multi-GB download. Off means every scan
    /// behaves as without it.
    pub use_decider: bool,
    /// Deprecated and ignored: there is one local decision model, so there is no
    /// precision to pick. Kept so settings saved by earlier versions still load.
    pub decider_quant: String,
    /// How many workers the Vision stage uses when both the decision model and
    /// a local vision model run on this card (0 follows `analysis_workers`).
    /// Clamped by the identify cap and applied only when both models are
    /// local; the stages themselves always run one after the other.
    pub identify_vision_workers: i64,
    /// How many workers the Decision stage uses when both models run locally
    /// (0 follows `analysis_workers`). Same clamp and the same both-local rule
    /// as `identify_vision_workers`.
    pub identify_decision_workers: i64,
    /// How hard blur culls: "strict", "moderate" or "lenient". Unknown text
    /// reads as "moderate".
    pub blur_strictness: String,
    /// Whether `blur_strictness` was chosen for this album. Until it is, the
    /// shoot preset's own `default_blur` applies.
    pub blur_explicit: bool,
    /// Path to a race entry list (CSV or JSON). Empty means none.
    pub entry_list: String,
    /// With an entry list loaded, a confidently read number that names one
    /// entry fills the car from the list and the vision model is not asked.
    pub entry_fast_path: bool,
    /// How sure the number read must be (0 to 1) for the fast path: for
    /// Roundel that is the selector probability, and the default is the
    /// conservative operating point ([`DEFAULT_ENTRY_FAST_PATH_CONFIDENCE`],
    /// 0.84). An unsure read still goes to the model.
    pub entry_fast_path_confidence: f64,
    /// The group or class this album shoots ("Supersprint A", "FB"), used to
    /// tell apart a number the list holds in several groups. Empty: all.
    pub entry_group: String,
    /// Which strategy shares work between moment services: "least_busy",
    /// "round_robin" or "random". Missing or unknown reads as "least_busy"
    /// (see [`moments_strategy_word`]).
    pub moments_strategy: String,
    /// When no moment service answers, let the car reader judge the frame
    /// (uncalibrated readings, shown as "maybe"). On by default.
    pub moments_vlm_fallback: bool,
    /// Every moment service, in the same wire shape as `vlm_services`. Empty
    /// on a file from before the list; `load` synthesises it once from the
    /// retired fields below.
    pub moments_services: Vec<MomentsService>,
    /// Set by the one-time moment-service migration (see
    /// [`migrate_moments_services`]): once present, a stored list is a choice
    /// and is never synthesised again.
    pub moments_services_scale: i64,
    /// A moment must reach this probability before it is shown as sure or
    /// can lift a frame's rank; below it (down to 0.5) it is a "maybe".
    pub moments_threshold: f64,
    /// Retired: the old single-decider transport, read only by the one-time
    /// migration. Never written.
    #[serde(skip_serializing, default)]
    pub moments_transport: String,
    /// Retired: OpenRouter model id for the old single decider. Never written.
    #[serde(skip_serializing, default)]
    pub moments_openrouter_model: String,
    /// Retired: OpenRouter API key for the old single decider. Never written.
    /// Never logged.
    #[serde(skip_serializing, default)]
    pub moments_openrouter_key: String,
    /// Retired: OpenCode's JEV model id for the old single decider. Never
    /// written.
    #[serde(skip_serializing, default)]
    pub moments_opencode_model: String,
    /// Retired: OpenCode API key for the old single decider. Never written.
    /// Never logged.
    #[serde(skip_serializing, default)]
    pub moments_opencode_key: String,
    /// Set by [`Settings::load`] when the file on disk would not parse and had
    /// to be moved aside. Runtime state: never written by [`Settings::save`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corrupt: Option<CorruptSettings>,
}

impl Default for Settings {
    fn default() -> Self {
        let cpus = std::thread::available_parallelism().map_or(8, |n| n.get()) as i64;
        Settings {
            detect_model: "yolo26m-960.onnx".into(),
            detect_imgsz: 960,
            detect_conf: 0.25,
            min_box_fraction: 0.08,
            max_vehicles_per_frame: 8,
            include_cars: true,
            include_bikes: true,
            include_trucks: true,
            crop_padding: 0.18,
            dominant_subject_fraction: 0.45,
            crop_min_edge: 320,
            crop_max_edge: 2048,
            read_plates: true,
            plate_model: "yolo-v9-t-640-license-plate-end2end".into(),
            plate_conf: 0.35,
            plate_ocr_edge: 700,
            plate_pad_x: 0.06,
            plate_pad_y: 0.18,
            plate_reader: true,
            plate_reader_model: "global-plates-mobile-vit-v2-model".into(),
            plate_reader_min_conf: 0.75,
            plate_native_search: true,
            plate_native_lower: 0.55,
            plate_tile_edge: 1280,
            plate_tile_overlap: 0.25,
            plate_min_len: 2,
            plate_max_len: 8,
            max_plates_per_vehicle: 2,
            read_numbers: true,
            number_reader: NUMBER_READER_ROUNDEL.into(),
            roundel_threshold: DEFAULT_ROUNDEL_THRESHOLD,
            ocr_accept_confidence: 0.80,
            number_min_len: 1,
            number_max_len: 3,
            read_text: true,
            read_action: true,
            text_min_confidence: 0.55,
            text_min_length: 2,
            max_text_items: 12,
            use_vlm: true,
            vlm_pack: crate::packs::PACK_AUTO.into(),
            model_size: crate::model_size::SIZE_AUTO.into(),
            vlm_override_model: String::new(),
            vlm_override_mmproj: String::new(),
            vlm_override_prompt: String::new(),
            vlm_override_name: String::new(),
            decider_override_model: String::new(),
            decider_override_mmproj: String::new(),
            decider_override_name: String::new(),
            vlm_provider: "ollama".into(),
            vlm_model: "qwen3-vl:8b-instruct-q4_K_M".into(),
            vlm_host: DEFAULT_VLM_HOST.into(),
            vlm_extra_hosts: String::new(),
            vlm_api_key: String::new(),
            anthropic_key_kind: "auto".into(),
            vlm_services: Vec::new(),
            vlm_strategy: "least_busy".into(),
            vlm_max_retries: 4,
            vlm_timeout: 180.0,
            vlm_input_edge: 1568,
            vlm_reasoning: false,
            burst_second_look: true,
            group_by_burst: true,
            burst_gap: crate::bursts::DEFAULT_BURST_GAP_SECONDS,
            burst_gap_scale: BURST_GAP_SCALE,
            grouping_sensitivity: "normal".into(),
            grouping_pause: crate::bursts::MOMENT_PAUSE,
            grouping_keep_pans: true,
            grouping_merge: true,
            grouping_focus_anchor: true,
            grouping_stacks: true,
            workflow_mode: WORKFLOW_BOTH.into(),
            identify_scope: IDENTIFY_KEEPERS.into(),
            identify_ocr: true,
            identify_decision: true,
            identify_order: DEFAULT_IDENTIFY_ORDER.map(String::from).to_vec(),
            identify_parallel: false,
            identify_vision_workers: 0,
            identify_decision_workers: 0,
            sharp_at: SHARP_AT,
            blurred_below: BLURRED_BELOW,
            focus_scale: FOCUS_SCALE,
            auto_reject_below_stars: 3,
            auto_pick_min_stars: default_auto_pick_min_stars(),
            import_existing_ratings: true,
            cull_blurred: true,
            cull_exposure: true,
            mark_burst_picks: true,
            pick_label: "Blue".into(),
            high_star_label: default_high_star_label(),
            mid_star_label: default_mid_star_label(),
            low_star_label: default_low_star_label(),
            use_known_vehicles: true,
            identify_make_model: true,
            identify_colour: true,
            identify_team: true,
            group_vehicles: true,
            use_vehicle_classifier: true,
            respect_culling: true,
            skip_rejected: true,
            write_rating: true,
            write_label: true,
            overwrite_rating: false,
            overwrite_label: false,
            min_rating: 0,
            require_label: String::new(),
            close_to_tray: true,
            check_model_updates: true,
            write_sidecar_for_raw: true,
            overwrite_caption: false,
            keyword_prefix: String::new(),
            write_plate_keyword: true,
            write_caption: false,
            lightroom_bridge: false,
            lightroom_car_collections: false,
            use_lightroom: false,
            greycard_sync: false,
            preset: String::new(),
            preset_name: String::new(),
            preset_program: String::new(),
            auto_apply: true,
            newest_session_after_id: 0,
            analysis_workers: 3,
            preview_workers: 4,
            detect_workers: 2,
            workers: (cpus - 2).max(2),
            extra: Map::new(),
            scan_profile: "motorsport".into(),
            preset_overrides: BTreeMap::new(),
            overrides: Map::new(),
            user_profile: Map::new(),
            user_defaults: Map::new(),
            use_quality_score: false,
            use_dealer_tagger: true,
            dealer_drive_side: DEALER_DRIVE_RHD.into(),
            dealer_tagger_tta: DEALER_TTA_AUTO.into(),
            use_decider: false,
            decider_quant: "auto".into(),
            blur_strictness: "moderate".into(),
            blur_explicit: false,
            entry_list: String::new(),
            entry_fast_path: true,
            entry_fast_path_confidence: DEFAULT_ENTRY_FAST_PATH_CONFIDENCE,
            entry_group: String::new(),
            moments_strategy: "least_busy".into(),
            moments_vlm_fallback: true,
            moments_services: Vec::new(),
            moments_services_scale: MOMENTS_SERVICES_SCALE,
            moments_threshold: crate::moments::DEFAULT_THRESHOLD,
            moments_transport: "auto".into(),
            moments_openrouter_model: "perplexity/pplx-decider-flash-v1.3:free".into(),
            moments_openrouter_key: String::new(),
            moments_opencode_model: "jev-1.13".into(),
            moments_opencode_key: String::new(),
            corrupt: None,
        }
    }
}

/// Why the vision model is not asked for an album. The word is what the
/// identify screen receives as `vision_off_reason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisionOff {
    /// Turned off for this album.
    Album,
    /// Turned off in Settings, and the album did not choose otherwise.
    Settings,
    /// On, but no vision service is switched on.
    NoService,
    /// This shoot type has nothing to ask the model.
    Lanes,
}

impl VisionOff {
    pub fn word(self) -> &'static str {
        match self {
            VisionOff::Album => "album",
            VisionOff::Settings => "settings",
            VisionOff::NoService => "no_service",
            VisionOff::Lanes => "lanes",
        }
    }
}

/// Present in an album's stored settings once its `use_vlm` means something:
/// an album with it follows the global vision switch unless it carries its own
/// boolean `use_vlm`. An album without it was created before that, when the
/// switch was copied in at creation and never offered as a choice, so its
/// `use_vlm` is only a stale copy. See [`follow_global_vlm`].
pub const ALBUM_VLM_MARK: &str = "vlm_inherit";

/// Make a stored album settings map follow the global vision switch, once:
/// drop the stale `use_vlm` copy and stamp [`ALBUM_VLM_MARK`]. Does nothing
/// to an album that already has the mark, so a choice made since stays.
/// Returns whether the map changed.
pub fn follow_global_vlm(map: &mut Map<String, Value>) -> bool {
    if map.contains_key(ALBUM_VLM_MARK) {
        return false;
    }
    map.remove("use_vlm");
    map.insert(ALBUM_VLM_MARK.into(), Value::from(1));
    true
}

/// The album's own vision choice, if it made one: a boolean `use_vlm` in an
/// album that carries [`ALBUM_VLM_MARK`]. `None` follows the global switch.
pub fn album_vlm_choice(map: &Map<String, Value>) -> Option<bool> {
    if !map.contains_key(ALBUM_VLM_MARK) {
        return None;
    }
    map.get("use_vlm").and_then(Value::as_bool)
}

/// One VLM server: a provider at a host (with its key), and the model
/// selected on that server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VlmService {
    pub id: String,
    pub provider: String,
    pub model: String,
    pub host: String,
    pub api_key: String,
    pub key_kind: String,
    pub enabled: bool,
    /// Let this service's model think step by step. Per entry rather than one
    /// global switch: a thinking model spends its budget reasoning, but one
    /// service may be a reasoning model while another is a plain reader. An
    /// entry from before the field follows the global `vlm_reasoning` once
    /// (see [`migrate_service_reasoning`]).
    pub reasoning: bool,
}

impl Default for VlmService {
    fn default() -> Self {
        VlmService {
            id: String::new(),
            provider: "ollama".into(),
            model: String::new(),
            host: String::new(),
            api_key: String::new(),
            key_kind: "auto".into(),
            enabled: true,
            reasoning: false,
        }
    }
}

/// A moment service has the vision service's wire shape; its `provider` names
/// the decision transport ("in_process", "openrouter", "opencode" or
/// "opencode-go"). Reused rather than duplicated so the settings screen can
/// share one card component for both jobs.
pub type MomentsService = VlmService;

/// The built-in vision service's `model` is a label for the weights the app
/// ships, not an Ollama tag. Files written before the v4 spotter called it
/// `qwen3-vl:8b`; rename that once so Settings and the status area name what
/// really runs.
fn rename_builtin_vision_model(settings: &mut Settings) -> bool {
    let mut changed = false;
    for service in &mut settings.vlm_services {
        if !service.provider.eq_ignore_ascii_case("builtin") {
            continue;
        }
        let model = service.model.trim();
        if model.is_empty() || model.eq_ignore_ascii_case("qwen3-vl:8b") {
            service.model = "conrod-spotter-2b".into();
            changed = true;
        }
    }
    changed
}

/// Same JSON kind, with ints and floats both counting as numbers -- a file
/// on disk may store `1` where `1.0` is meant, or vice versa.
fn same_kind(a: &Value, b: &Value) -> bool {
    matches!(
        (a, b),
        (Value::Bool(_), Value::Bool(_))
            | (Value::Number(_), Value::Number(_))
            | (Value::String(_), Value::String(_))
            | (Value::Object(_), Value::Object(_))
            | (Value::Array(_), Value::Array(_))
    )
}

/// `value` for the place `slot` is in: a count written as `4.0` is 4. One that
/// does not fit its field would cost every change it came with.
fn as_written_there(slot: &Value, value: &Value) -> Value {
    match value.as_f64() {
        Some(number) if value.is_f64() && !slot.is_f64() => Value::from(number.round() as i64),
        _ => value.clone(),
    }
}

/// The JSON kind of a value, for an error that reads in a log.
fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

/// Move an unreadable settings file to `settings.json.corrupt-<unix millis>` and
/// say where it went, so the person can recover keys from it. A failed move is
/// reported too, with the file where it is: the defaults then come with a
/// warning rather than a silent reset.
fn set_aside(path: &Path, error: &str) -> Option<CorruptSettings> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "settings.json".into());
    let backup = path.with_file_name(format!("{name}.corrupt-{stamp}"));
    match std::fs::rename(path, &backup) {
        Ok(()) => Some(CorruptSettings {
            backup: backup.display().to_string(),
            error: error.to_string(),
        }),
        Err(e) => Some(CorruptSettings {
            backup: path.display().to_string(),
            error: format!("{error} (could not move it aside: {e})"),
        }),
    }
}

impl Settings {
    pub fn path() -> PathBuf {
        data_root().join("settings.json")
    }

    /// The settings a brand-new install starts with: the built-in reader, never
    /// the legacy Ollama service. An existing file keeps its own provider (see
    /// [`Settings::load`]); this is only the starting point when none exists.
    pub fn fresh() -> Settings {
        let mut settings = Settings {
            vlm_provider: "builtin".into(),
            vlm_model: "conrod-spotter-2b".into(),
            vlm_host: String::new(),
            ..Settings::default()
        };
        settings.seed_vlm_services();
        settings
    }

    /// Read settings. A missing file starts on the built-in reader -- that is a
    /// first run. An existing file keeps the provider it names. A file that will
    /// not parse is not silently replaced: it is moved aside as
    /// `settings.json.corrupt-<unix millis>` and the returned settings carry
    /// [`Settings::corrupt`], so the screen can say so and the person never
    /// loses keys to a crash-truncated write without being told.
    pub fn load(path: &Path) -> Settings {
        let mut fresh = false;
        let (mut stored, corrupt) = match std::fs::read_to_string(path) {
            Ok(text) => match serde_json::from_str::<Value>(&text) {
                Ok(Value::Object(map)) => (map, None),
                Ok(other) => {
                    let error = format!("settings are not an object: {}", kind_of(&other));
                    (Map::new(), set_aside(path, &error))
                }
                Err(e) => (Map::new(), set_aside(path, &e.to_string())),
            },
            // A missing file is the ordinary first run: it starts on the
            // built-in reader, not the legacy Ollama service. Anything else (a
            // permission problem, a directory in its place) is left alone and
            // not reported as corruption: nothing was lost by this read.
            Err(e) => {
                fresh = e.kind() == std::io::ErrorKind::NotFound;
                (Map::new(), None)
            }
        };
        // A file written by an older build: its 4.0 burst gap meant the default
        // (1.5 s), not four seconds. Rewrite it once, in place. A file from
        // before moment services gets its list synthesised from the retired
        // transport fields in the same pass.
        let mut migrated = false;
        if !stored.is_empty() {
            migrated |= migrate_burst_gap(&mut stored);
            migrated |= migrate_moments_services(&mut stored);
            migrated |= migrate_service_reasoning(&mut stored);
            migrated |= migrate_profile_blur(&mut stored);
            // A vision list holding the moments lane's own seat would fail
            // every car read ("unknown vision provider 'in_process'"): drop it
            // once and rewrite the file.
            migrated |= drop_builtin_vision_services(&mut stored);
        }
        let mut settings = if fresh {
            Settings::fresh()
        } else {
            Settings::default().apply(&stored)
        };
        // One spelling of the moment strategy, whatever the file holds: a
        // missing or nonsense word is the default, least busy.
        settings.moments_strategy = moments_strategy_word(&settings.moments_strategy).to_string();
        // One spelling of the workflow word, whatever the file holds: an album
        // saved before the field existed stays "both", a nonsense word too.
        settings.workflow_mode = settings.workflow().to_string();
        // One spelling of the scope word too: a missing or nonsense value is
        // the default, keepers.
        settings.identify_scope = settings.identify_scope().to_string();
        // One spelling of the number-reader word too: an unknown word is the
        // legacy reader, never a silent switch to Roundel.
        settings.number_reader = settings.number_reader().to_string();
        settings.dealer_drive_side = settings.dealer_drive_side().to_string();
        settings.dealer_tagger_tta = settings.dealer_tagger_tta().to_string();
        settings.roundel_threshold =
            threshold_or_default(settings.roundel_threshold, DEFAULT_ROUNDEL_THRESHOLD);
        settings.entry_fast_path_confidence = threshold_or_default(
            settings.entry_fast_path_confidence,
            DEFAULT_ENTRY_FAST_PATH_CONFIDENCE,
        );
        settings.auto_pick_min_stars = settings.auto_pick_min_stars.clamp(0, 5);
        // The wizard's answers, with anything this build does not know gone.
        settings.user_profile = crate::user_profile::UserProfile::sanitize(&settings.user_profile);
        // A threshold is a number about a scale; one set against an older
        // scale now means something nobody asked for, so it is retired.
        if stored.get("focus_scale").and_then(Value::as_i64) != Some(FOCUS_SCALE) {
            settings.sharp_at = SHARP_AT;
            settings.blurred_below = BLURRED_BELOW;
            settings.focus_scale = FOCUS_SCALE;
        }
        settings.seed_vlm_services();
        migrated |= rename_builtin_vision_model(&mut settings);
        settings.corrupt = corrupt;
        if migrated {
            let _ = settings.save(path);
        }
        settings
    }

    /// An older file has only the single-provider fields: turn them into one
    /// service, plus one Ollama service per extra host with the same model.
    pub fn seed_vlm_services(&mut self) {
        if !self.vlm_services.is_empty() {
            return;
        }
        let main = VlmService {
            id: "vlm-1".into(),
            provider: self.vlm_provider.clone(),
            model: self.vlm_model.clone(),
            host: self.vlm_host.clone(),
            api_key: self.vlm_api_key.clone(),
            key_kind: self.anthropic_key_kind.clone(),
            enabled: true,
            // The legacy single-provider file had one switch for it.
            reasoning: self.vlm_reasoning,
        };
        let extra: Vec<String> = self.ollama_hosts().into_iter().skip(1).collect();
        self.vlm_services.push(main);
        for host in extra {
            let id = format!("vlm-{}", self.vlm_services.len() + 1);
            self.vlm_services.push(VlmService {
                id,
                provider: "ollama".into(),
                model: self.vlm_model.clone(),
                host,
                ..VlmService::default()
            });
        }
    }

    /// The vision service that will actually answer: the first enabled one.
    /// `None` when every configured service is off (the legacy single
    /// provider is then not a fallback: a disabled service means the model is
    /// not asked).
    pub fn enabled_vlm_service(&self) -> Option<&VlmService> {
        self.vlm_services
            .iter()
            .find(|service| service.enabled && is_vision_provider(&service.provider))
    }

    /// This album's workflow, normalised: [`WORKFLOW_BOTH`] unless the album
    /// says "cull" or "identify".
    pub fn workflow(&self) -> &'static str {
        workflow_mode_word(&self.workflow_mode)
    }

    /// This album's identify scope, normalised: [`IDENTIFY_KEEPERS`] unless it
    /// says "everything".
    pub fn identify_scope(&self) -> &'static str {
        identify_scope_word(&self.identify_scope)
    }

    /// This album's race-number reader, normalised: [`NUMBER_READER_ROUNDEL`]
    /// only when the stored word says so, else [`NUMBER_READER_PPOCR`]. Call
    /// it instead of comparing the stored string: a hand-built or patched
    /// settings value may not be normalised yet.
    pub fn number_reader(&self) -> &'static str {
        number_reader_word(&self.number_reader)
    }

    /// Driver side for dealership angle tags, normalised (`"rhd"` or `"lhd"`).
    pub fn dealer_drive_side(&self) -> &'static str {
        dealer_drive_side_word(&self.dealer_drive_side)
    }

    /// TTA policy for the dealership shot tagger, normalised (`"auto"`, `"on"`, or `"off"`).
    pub fn dealer_tagger_tta(&self) -> &'static str {
        dealer_tagger_tta_word(&self.dealer_tagger_tta)
    }

    /// The Roundel abstain threshold in force: the stored value clamped to
    /// 0..=1, or [`DEFAULT_ROUNDEL_THRESHOLD`] when it is not finite.
    pub fn effective_roundel_threshold(&self) -> f64 {
        threshold_or_default(self.roundel_threshold, DEFAULT_ROUNDEL_THRESHOLD)
    }

    /// The entry fast path's confidence floor in force, likewise clamped.
    pub fn effective_entry_fast_path_confidence(&self) -> f64 {
        threshold_or_default(
            self.entry_fast_path_confidence,
            DEFAULT_ENTRY_FAST_PATH_CONFIDENCE,
        )
    }

    /// The blur strictness a scan applies: the album's own choice when one was
    /// made (the flag, or any album saved before the flag whose value is not
    /// the old default), otherwise the shoot preset's default.
    pub fn effective_blur(&self) -> String {
        if self.blur_explicit || self.blur_strictness != "moderate" {
            self.blur_strictness.clone()
        } else {
            crate::profile::ShootPreset::parse(&self.scan_profile)
                .policy()
                .default_blur
                .to_string()
        }
    }

    /// What this album looks for and reads: the preset's policy with the
    /// album's overrides applied. The one answer every lane asks.
    pub fn lanes(&self) -> crate::profile::Lanes {
        let mut lanes = crate::profile::Lanes::resolve_with(
            crate::profile::ShootPreset::parse(&self.scan_profile),
            &crate::profile::Overrides::from_map(&self.overrides),
            &crate::profile::Overrides::from_map(&self.user_defaults),
        );
        if self.moments_threshold.is_finite() {
            lanes.moments_threshold = self.moments_threshold.clamp(0.5, 1.0);
        }
        lanes
    }

    /// Is a vision service switched on? A settings file from before the
    /// service list has none and uses the single-provider fields instead.
    pub fn has_vision_service(&self) -> bool {
        self.vlm_services.is_empty()
            || self
                .vlm_services
                .iter()
                .any(|s| s.enabled && is_vision_provider(&s.provider))
    }

    /// The vision model a run would call: the first enabled service's, else
    /// the single-provider model.
    pub fn vision_model(&self) -> String {
        self.enabled_vlm_service()
            .map(|service| service.model.clone())
            .unwrap_or_else(|| self.vlm_model.clone())
    }

    /// Why the vision model is not asked for this album, or `None` when it is.
    /// `album_choice` is the album's own stored `use_vlm`, if it ever set one:
    /// it tells "turned off for this album" from "off in Settings".
    /// Call it on settings that are not yet [`Settings::resolved`].
    pub fn vision_off(&self, album_choice: Option<bool>) -> Option<VisionOff> {
        if !self.lanes().asks_model() {
            Some(VisionOff::Lanes)
        } else if !self.use_vlm {
            Some(if album_choice == Some(false) {
                VisionOff::Album
            } else {
                VisionOff::Settings
            })
        } else if !self.has_vision_service() {
            Some(VisionOff::NoService)
        } else {
            None
        }
    }

    /// The wizard's answers, read tolerantly.
    pub fn profile(&self) -> crate::user_profile::UserProfile {
        crate::user_profile::UserProfile::from_map(&self.user_profile)
    }

    /// Give a new album the photographer's defaults for its shoot type, as a
    /// copy: later changes to the profile never reach an album that exists.
    /// Call it once `scan_profile` is chosen.
    pub fn take_profile_defaults(&mut self) {
        let preset = crate::profile::ShootPreset::parse(&self.scan_profile);
        self.user_defaults = self.profile().defaults_for(preset).to_map();
    }

    /// These settings with the lane switches folded in: a reader the album
    /// turned off (or its preset does not need) is off here, so the reading
    /// code only has to look at its usual flags.
    pub fn resolved(mut self) -> Settings {
        let lanes = self.lanes();
        self.read_plates &= lanes.plates;
        self.read_numbers &= lanes.numbers;
        self.read_text &= lanes.numbers || lanes.plates || lanes.sponsors;
        // OCR needs at least one reader; with all of them off the stage is
        // skipped, not a lane with nothing to do.
        self.identify_ocr &= self.read_plates || self.read_numbers || self.read_text;
        // Decision needs a moments vocabulary / lane; with moments off the
        // stage has nothing to ask.
        self.identify_decision &= lanes.moments_detect;
        self.identify_make_model &= lanes.make_model;
        self.identify_team &= lanes.sponsors;
        // With every vision service switched off there is nothing to ask.
        self.use_vlm &= self.has_vision_service();
        self
    }

    /// Overlay known keys whose values have the right type.
    pub fn apply(self, updates: &Map<String, Value>) -> Settings {
        // Corruption is a fact about the file, not a setting: neither a stored
        // file nor a patch may set or clear it.
        let corrupt = self.corrupt.clone();
        let Value::Object(mut current) = serde_json::to_value(&self).unwrap() else {
            unreachable!("Settings serialises to an object")
        };
        for (key, value) in updates {
            if let Some(slot) = current.get_mut(key) {
                if same_kind(slot, value) {
                    *slot = as_written_there(slot, value);
                }
            }
        }
        let mut settings: Settings = serde_json::from_value(Value::Object(current)).unwrap_or(self);
        // Whatever an older file, an album or a settings PATCH sent, the vision
        // list only ever holds vision providers: the moments seat is masked
        // here, the one place every read and every write passes through.
        settings
            .vlm_services
            .retain(|service| is_vision_provider(&service.provider));
        settings.number_reader = settings.number_reader().to_string();
        settings.dealer_drive_side = settings.dealer_drive_side().to_string();
        settings.dealer_tagger_tta = settings.dealer_tagger_tta().to_string();
        settings.roundel_threshold = settings.effective_roundel_threshold();
        settings.entry_fast_path_confidence = settings.effective_entry_fast_path_confidence();
        settings.auto_pick_min_stars = settings.auto_pick_min_stars.clamp(0, 5);
        settings.corrupt = corrupt;
        settings
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        // One spelling of the strategy is written, even if a caller built the
        // struct by hand.
        let mut copy = self.clone();
        copy.moments_strategy = moments_strategy_word(&copy.moments_strategy).to_string();
        copy.number_reader = copy.number_reader().to_string();
        copy.roundel_threshold = copy.effective_roundel_threshold();
        copy.entry_fast_path_confidence = copy.effective_entry_fast_path_confidence();
        // Corruption is a fact about the file that was just read, not a setting:
        // the next save writes a clean file and the warning goes away.
        copy.corrupt = None;
        let text = serde_json::to_string_pretty(&copy).map_err(std::io::Error::other)?;
        write_atomic(path, text.as_bytes())
    }

    /// Cull-pool workers: `workers` when set, else most of the machine, a
    /// fifth left for the UI. Past ~16 workers the hyperthreads and E-cores add
    /// little (10.1, 12.3, 13.8 and 14.4 frames/s at 8, 12, 16 and 20 workers
    /// on a 20-thread laptop).
    pub fn cull_workers(&self) -> i64 {
        let caps = worker_caps();
        let default = (std::thread::available_parallelism().map_or(8, |n| n.get() as i64) * 4 / 5)
            .clamp(2, caps.cull);
        clamp_workers(self.workers, caps.cull, default)
    }

    /// Identify workers: `analysis_workers` when set, else a fifth of the
    /// cores. Each worker holds one Ollama conversation, so the cap is
    /// Ollama's own parallelism.
    pub fn identify_worker_count(&self) -> i64 {
        let caps = worker_caps();
        let default = (std::thread::available_parallelism().map_or(4, |n| n.get() as i64) / 5)
            .clamp(1, caps.identify);
        clamp_workers(self.analysis_workers, caps.identify, default)
    }

    /// Vision-stage seats when both models run locally: the album's own
    /// preference within the identify cap, else today's identify count.
    pub fn identify_vision_worker_count(&self) -> i64 {
        let caps = worker_caps();
        clamp_workers(
            self.identify_vision_workers,
            caps.identify,
            self.identify_worker_count(),
        )
    }

    /// Decision-stage seats when both models run locally. The decision model
    /// answers one request at a time, so this is a queue depth, not extra
    /// throughput; the cap keeps it with the identify pool.
    pub fn identify_decision_worker_count(&self) -> i64 {
        let caps = worker_caps();
        clamp_workers(
            self.identify_decision_workers,
            caps.identify,
            self.identify_worker_count(),
        )
    }

    /// Normalised Identify stage execution order (`["ocr", "decision", "vision"]`
    /// permutation).
    pub fn identify_stage_order(&self) -> Vec<String> {
        normalize_identify_order(&self.identify_order)
    }

    /// Whether one Identify stage runs at all. Call it on
    /// [`Settings::resolved`] settings: the album's readers and lanes are
    /// folded in there, so a stage with nothing left to do reads as off too.
    /// The stage keys are the same ones the order uses: `"ocr"`,
    /// `"decision"` and `"vision"`.
    pub fn identify_stage_enabled(&self, stage: &str) -> bool {
        match stage {
            "ocr" => self.identify_ocr,
            "decision" => self.identify_decision,
            "vision" => self.use_vlm,
            _ => false,
        }
    }

    /// The album's stage order with the disabled stages left out, so a screen
    /// can number only the stages that run. The stored order is untouched: a
    /// stage put back on returns to the place it already has.
    pub fn identify_enabled_order(&self) -> Vec<String> {
        self.identify_stage_order()
            .into_iter()
            .filter(|stage| self.identify_stage_enabled(stage))
            .collect()
    }

    /// Whether any Identify stage runs. With all three off the pipeline has
    /// nothing to ask, and the engine does not start an empty job.
    pub fn identify_any_stage(&self) -> bool {
        IDENTIFY_STAGES
            .iter()
            .any(|stage| self.identify_stage_enabled(stage))
    }

    /// Every configured Ollama host, the main one first, de-duplicated.
    pub fn ollama_hosts(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for host in std::iter::once(self.vlm_host.as_str()).chain(self.vlm_extra_hosts.split(',')) {
            let host = host.trim().trim_end_matches('/');
            if !host.is_empty() && !out.iter().any(|h| h == host) {
                out.push(host.to_string());
            }
        }
        out
    }

    /// COCO vehicle ids to ask the detector for, per the include switches.
    pub fn vehicle_classes(&self) -> Vec<usize> {
        let mut wanted = Vec::new();
        if self.include_cars {
            wanted.push(2);
        }
        if self.include_bikes {
            wanted.push(3);
        }
        if self.include_trucks {
            wanted.extend([5, 7]);
        }
        if wanted.is_empty() {
            vec![2, 3, 5, 7]
        } else {
            wanted
        }
    }
}

/// Write `bytes` to a unique temporary sibling file, flush it to disk, then
/// atomically rename it onto `path`, removing the temporary file on error.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)?;
        }
    }
    static NEXT_TMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = NEXT_TMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| std::ffi::OsString::from("file"));
    name.push(format!(".{}.{}.tmp", std::process::id(), seq));
    let temp = path.with_file_name(name);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Settings may contain provider credentials. Make the staged file
        // private from the moment it exists, not only after the rename.
        options.mode(0o600);
    }
    let mut file = options.open(&temp)?;
    let res = (|| -> std::io::Result<()> {
        std::io::Write::write_all(&mut file, bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, path)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_album_workflow_is_both_unless_it_says_cull_or_identify() {
        assert_eq!(Settings::default().workflow(), "both");
        assert_eq!(
            Settings::default().workflow_mode,
            "both",
            "the stored default is the full pipeline"
        );
        assert_eq!(workflow_mode_word(" IDENTIFY "), "identify");
        assert_eq!(workflow_mode_word("Cull"), "cull");
        assert_eq!(workflow_mode_word("both"), "both");
        assert_eq!(
            workflow_mode_word("later"),
            "both",
            "an unknown word is both"
        );
        assert_eq!(workflow_mode_word(""), "both");

        // A patch stores the album's own choice, and the loader normalises it.
        let patch: Map<String, Value> =
            serde_json::from_str(r#"{"workflow_mode":" IDENTIFY "}"#).unwrap();
        let chosen = Settings::default().apply(&patch);
        assert_eq!(chosen.workflow(), "identify");
        let root = std::env::temp_dir().join(format!("conrod-workflow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        std::fs::write(&path, r#"{"workflow_mode":" Identify "}"#).unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(
            loaded.workflow_mode, "identify",
            "the loader normalises it once"
        );
        std::fs::write(&path, r#"{"workflow_mode":"sometimes"}"#).unwrap();
        assert_eq!(Settings::load(&path).workflow(), "both");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_album_identifies_keepers_unless_it_chooses_everything() {
        let settings = Settings::default();
        assert_eq!(settings.identify_scope(), "keepers");
        assert_eq!(
            settings.identify_scope, "keepers",
            "the stored default is the cheap lane"
        );
        assert_eq!(identify_scope_word(" EVERYTHING "), "everything");
        assert_eq!(identify_scope_word("Everything"), "everything");
        assert_eq!(identify_scope_word("keepers"), "keepers");
        assert_eq!(
            identify_scope_word("most"),
            "keepers",
            "an unknown word is keepers"
        );
        assert_eq!(identify_scope_word(""), "keepers");

        // A patch stores the album's own choice, and the loader normalises it.
        let patch: Map<String, Value> =
            serde_json::from_str(r#"{"identify_scope":" EVERYTHING "}"#).unwrap();
        let chosen = Settings::default().apply(&patch);
        assert_eq!(chosen.identify_scope(), "everything");
        let root = std::env::temp_dir().join(format!("conrod-scope-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        std::fs::write(&path, r#"{"identify_scope":" Everything "}"#).unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(
            loaded.identify_scope, "everything",
            "the loader normalises it once"
        );
        std::fs::write(&path, r#"{"identify_scope":"all of them"}"#).unwrap();
        assert_eq!(Settings::load(&path).identify_scope(), "keepers");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_number_reader_defaults_to_roundel_and_both_choices_normalise() {
        assert_eq!(Settings::default().number_reader, "roundel");
        assert_eq!(Settings::default().number_reader(), NUMBER_READER_ROUNDEL);
        assert_eq!(Settings::default().roundel_threshold, 0.68);
        assert_eq!(Settings::default().entry_fast_path_confidence, 0.84);
        assert!(Settings::default().entry_fast_path);
        assert_eq!(number_reader_word(" roundel "), NUMBER_READER_ROUNDEL);
        assert_eq!(number_reader_word("ROUNDEL"), NUMBER_READER_ROUNDEL);
        assert_eq!(number_reader_word("pp-ocr"), NUMBER_READER_PPOCR);
        assert_eq!(number_reader_word("pp_ocr"), NUMBER_READER_PPOCR);
        // Unknown words are the legacy reader, not a silent switch.
        assert_eq!(number_reader_word("roundell"), NUMBER_READER_PPOCR);
        assert_eq!(number_reader_word(""), NUMBER_READER_PPOCR);

        // A patch and a stored file normalise to one spelling, and the
        // thresholds clamp into 0..=1.
        let patch: Map<String, Value> = serde_json::from_str(
            r#"{"number_reader":" Roundel ","roundel_threshold":1.7,
                "entry_fast_path_confidence":-0.5,"entry_group":" Group A "}"#,
        )
        .unwrap();
        let chosen = Settings::default().apply(&patch);
        assert_eq!(chosen.number_reader, "roundel");
        assert_eq!(chosen.roundel_threshold, 1.0);
        assert_eq!(chosen.entry_fast_path_confidence, 0.0);
        assert_eq!(chosen.entry_group.trim(), "Group A");

        let root =
            std::env::temp_dir().join(format!("conrod-roundel-reader-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        std::fs::write(
            &path,
            r#"{"number_reader":"roundel","roundel_threshold":0.5,"focus_scale":3}"#,
        )
        .unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(loaded.number_reader(), NUMBER_READER_ROUNDEL);
        assert_eq!(loaded.roundel_threshold, 0.5);
        // A settings file from before this setting existed gets the default.
        std::fs::write(&path, r#"{"focus_scale":3}"#).unwrap();
        assert_eq!(Settings::load(&path).number_reader(), NUMBER_READER_ROUNDEL);
        std::fs::write(&path, r#"{"number_reader":"nonsense","focus_scale":3}"#).unwrap();
        assert_eq!(Settings::load(&path).number_reader(), NUMBER_READER_PPOCR);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn settings_without_blur_strictness_load_as_moderate() {
        let settings: Settings = serde_json::from_str(r#"{"scan_profile":"motorsport"}"#).unwrap();
        assert_eq!(settings.blur_strictness, "moderate");
    }

    #[test]
    fn a_settings_file_without_a_model_size_reads_auto_and_an_unknown_one_is_auto() {
        use crate::model_size::{ModelSize, SizeChoice};
        let settings: Settings = serde_json::from_str(r#"{"scan_profile":"motorsport"}"#).unwrap();
        assert_eq!(settings.model_size, "auto");
        assert_eq!(SizeChoice::parse(&settings.model_size), SizeChoice::Auto);
        let small: Settings = serde_json::from_str(r#"{"model_size":"small"}"#).unwrap();
        let fixed = SizeChoice::parse(&small.model_size);
        assert_eq!(fixed, SizeChoice::Fixed(ModelSize::Small));
        let odd: Settings = serde_json::from_str(r#"{"model_size":"huge"}"#).unwrap();
        assert_eq!(odd.model_size, "huge", "kept as written");
        assert_eq!(SizeChoice::parse(&odd.model_size), SizeChoice::Auto);
    }

    #[test]
    fn a_settings_file_without_a_reader_pack_reads_auto() {
        let settings: Settings = serde_json::from_str(r#"{"scan_profile":"motorsport"}"#).unwrap();
        assert_eq!(settings.vlm_pack, "auto", "the default is auto");
        let root = std::env::temp_dir().join(format!("conrod-pack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        std::fs::write(&path, r#"{"scan_profile":"motorsport","focus_scale":3}"#).unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(
            loaded.vlm_pack, "auto",
            "a file from before the key lets the shoot type decide"
        );
        std::fs::write(
            &path,
            r#"{"scan_profile":"motorsport","focus_scale":3,"vlm_pack":" people "}"#,
        )
        .unwrap();
        assert_eq!(Settings::load(&path).vlm_pack.trim(), "people");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_settings_file_without_preset_overrides_follows_the_registry() {
        use crate::capabilities::preset_enabled;
        use crate::profile::ShootPreset;
        let settings: Settings = serde_json::from_str(r#"{"scan_profile":"motorsport"}"#).unwrap();
        assert!(settings.preset_overrides.is_empty(), "an old file loads");
        assert!(preset_enabled(ShootPreset::Motorsport, &settings));
        assert!(!preset_enabled(ShootPreset::Wedding, &settings));

        let stored: Settings =
            serde_json::from_str(r#"{"preset_overrides":{"wedding":true}}"#).unwrap();
        assert_eq!(stored.preset_overrides.get("wedding"), Some(&true));
        assert!(preset_enabled(ShootPreset::Wedding, &stored));
        let back: Settings =
            serde_json::from_str(&serde_json::to_string(&stored).unwrap()).unwrap();
        assert_eq!(back.preset_overrides, stored.preset_overrides);
    }

    #[test]
    fn an_old_album_keeps_todays_grouping_until_it_chooses_otherwise() {
        let settings: Settings = serde_json::from_str(r#"{"burst_gap":2.0}"#).unwrap();
        assert_eq!(settings.grouping_sensitivity, "normal");
        assert_eq!(settings.grouping_pause, crate::bursts::MOMENT_PAUSE);
        assert!(settings.grouping_keep_pans);
        assert!(settings.grouping_merge);
        assert!(settings.grouping_focus_anchor);
        assert!(settings.grouping_stacks);

        // A patch stores the album's own choice and keeps it on reload.
        let patch: Map<String, Value> = serde_json::from_str(
            r#"{"grouping_sensitivity":"eager","grouping_pause":0.0,"grouping_keep_pans":false,"grouping_merge":false,"grouping_focus_anchor":false,"grouping_stacks":false}"#,
        )
        .unwrap();
        let chosen = Settings::default().apply(&patch);
        assert_eq!(chosen.grouping_sensitivity, "eager");
        assert_eq!(chosen.grouping_pause, 0.0);
        assert!(!chosen.grouping_keep_pans);
        assert!(!chosen.grouping_merge);
        assert!(!chosen.grouping_focus_anchor);
        assert!(!chosen.grouping_stacks);
        let reloaded: Settings =
            serde_json::from_str(&serde_json::to_string(&chosen).unwrap()).unwrap();
        assert_eq!(reloaded, chosen, "every grouping choice survives a save");
    }

    #[test]
    fn the_setups_blur_level_moves_into_the_settings_once() {
        let map = |text: &str| -> Map<String, Value> { serde_json::from_str(text).unwrap() };
        let mut stored = map(r#"{"blur_strictness":"lenient","blur_explicit":true,
                "user_profile":{"done":true,"blur":"strict"}}"#);
        assert!(migrate_profile_blur(&mut stored));
        assert_eq!(
            stored["blur_strictness"], "strict",
            "new albums took this one"
        );
        assert_eq!(stored["blur_explicit"], true);
        assert_eq!(stored["user_profile"], serde_json::json!({"done": true}));
        assert!(!migrate_profile_blur(&mut stored));

        let mut plain = map(r#"{"blur_strictness":"lenient","user_profile":{"done":true}}"#);
        assert!(!migrate_profile_blur(&mut plain));
        let mut junk = map(r#"{"blur_strictness":"lenient","user_profile":{"blur":"extreme"}}"#);
        assert!(migrate_profile_blur(&mut junk));
        assert_eq!(junk["blur_strictness"], "lenient");
        assert!(junk.get("blur_explicit").is_none());
    }

    #[test]
    fn the_preset_default_blur_applies_until_the_album_chooses() {
        let mut s = Settings {
            scan_profile: "portrait".into(),
            ..Default::default()
        };
        assert_eq!(
            s.effective_blur(),
            "strict",
            "nothing chosen: the preset's default"
        );
        s.blur_strictness = "lenient".into();
        assert_eq!(
            s.effective_blur(),
            "lenient",
            "an album saved before the flag keeps its choice"
        );
        s.blur_strictness = "moderate".into();
        s.blur_explicit = true;
        assert_eq!(
            s.effective_blur(),
            "moderate",
            "an explicit moderate beats a strict preset"
        );
    }

    #[test]
    fn the_old_ignored_burst_gap_becomes_the_one_default_exactly_once() {
        let mut old: Map<String, Value> = serde_json::from_str(r#"{"burst_gap": 4.0}"#).unwrap();
        assert!(migrate_burst_gap(&mut old));
        assert_eq!(
            old["burst_gap"], 1.5,
            "existing albums keep grouping at 1.5 s"
        );
        assert_eq!(old["burst_gap_scale"], BURST_GAP_SCALE);
        assert!(!migrate_burst_gap(&mut old), "the marker makes it one-time");
        // From now on 4.0 is a real choice and is left alone.
        old.insert("burst_gap".into(), Value::from(4.0));
        assert!(!migrate_burst_gap(&mut old));
        let settings = Settings::default().apply(&old);
        assert_eq!(settings.burst_gap, 4.0);

        // A map with no gap at all just gains the marker.
        let mut fresh: Map<String, Value> = Map::new();
        assert!(migrate_burst_gap(&mut fresh));
        assert_eq!(fresh.get("burst_gap"), None);
    }

    #[test]
    fn identify_ocr_defaults_on_for_an_older_album_and_can_be_turned_off() {
        // An album stored before the switch existed keeps today's behaviour.
        let older: Settings = serde_json::from_str(r#"{"scan_profile":"motorsport"}"#).unwrap();
        assert!(older.identify_ocr, "OCR is on by default");
        let patch: Map<String, Value> = serde_json::from_str(r#"{"identify_ocr":false}"#).unwrap();
        assert!(
            !Settings::default().apply(&patch).identify_ocr,
            "the album's own choice wins"
        );
        // With every reader off the resolved run has nothing for OCR to do.
        let no_readers = Settings {
            read_plates: false,
            read_numbers: false,
            read_text: false,
            ..Settings::default()
        }
        .resolved();
        assert!(!no_readers.identify_ocr);
    }

    #[test]
    fn identify_decision_defaults_on_for_an_older_album_and_can_be_turned_off() {
        // An album stored before the switch existed keeps today's behaviour.
        let older: Settings = serde_json::from_str(r#"{"scan_profile":"motorsport"}"#).unwrap();
        assert!(older.identify_decision, "Decision is on by default");
        let patch: Map<String, Value> =
            serde_json::from_str(r#"{"identify_decision":false}"#).unwrap();
        assert!(
            !Settings::default().apply(&patch).identify_decision,
            "the album's own choice wins"
        );
        // A preset with no moments vocabulary resolves Decision off.
        let no_moments = Settings {
            scan_profile: "property-listing".into(),
            ..Settings::default()
        }
        .resolved();
        assert!(!no_moments.lanes().moments_detect);
        assert!(!no_moments.identify_decision);
    }

    #[test]
    fn retired_name_switch_drops_out_without_changing_other_settings() {
        let root = std::env::temp_dir().join(format!("conrod-retired-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        let mut stored = serde_json::to_value(Settings::fresh()).unwrap();
        stored["use_known_vehicles"] = serde_json::json!(false);
        stored["entry_list"] = serde_json::json!("entries.csv");
        stored["vlm_timeout"] = serde_json::json!(42.0);
        stored["normalise_names"] = serde_json::json!(false);
        std::fs::write(&path, stored.to_string()).unwrap();
        let loaded = Settings::load(&path);
        assert!(loaded.corrupt.is_none());
        loaded.save(&path).unwrap();
        let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        std::fs::remove_dir_all(root).unwrap();
        assert!(saved.get("normalise_names").is_none());
        stored.as_object_mut().unwrap().remove("normalise_names");
        assert_eq!(saved, stored);
    }

    #[test]
    fn loading_a_file_from_before_album_gaps_rewrites_it() {
        let root = std::env::temp_dir().join(format!("conrod-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        std::fs::write(&path, r#"{"burst_gap": 4.0, "focus_scale": 3}"#).unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(loaded.burst_gap, crate::bursts::DEFAULT_BURST_GAP_SECONDS);
        let rewritten: Map<String, Value> =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(rewritten["burst_gap"], 1.5, "the migration is persisted");
        assert_eq!(rewritten["burst_gap_scale"], BURST_GAP_SCALE);
        // A later deliberate 4.0 survives a reload.
        std::fs::write(
            &path,
            r#"{"burst_gap": 4.0, "burst_gap_scale": 1, "focus_scale": 3}"#,
        )
        .unwrap();
        assert_eq!(Settings::load(&path).burst_gap, 4.0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_reject_line_defaults_to_three_stars_and_a_stored_two_stays() {
        assert_eq!(Settings::default().auto_reject_below_stars, 3);
        let root = std::env::temp_dir().join(format!("conrod-reject-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        std::fs::write(&path, r#"{"auto_reject_below_stars": 2, "focus_scale": 3}"#).unwrap();
        assert_eq!(Settings::load(&path).auto_reject_below_stars, 2);
        std::fs::write(&path, r#"{"focus_scale": 3}"#).unwrap();
        assert_eq!(Settings::load(&path).auto_reject_below_stars, 3);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn auto_pick_min_stars_defaults_to_three_and_clamps_to_zero_through_five() {
        assert_eq!(Settings::default().auto_pick_min_stars, 3);
        assert_eq!(Settings::fresh().auto_pick_min_stars, 3);
        let applied_low = Settings::default().apply(&map(r#"{"auto_pick_min_stars": -2}"#));
        assert_eq!(applied_low.auto_pick_min_stars, 0);
        let applied_high = Settings::default().apply(&map(r#"{"auto_pick_min_stars": 9}"#));
        assert_eq!(applied_high.auto_pick_min_stars, 5);
        let applied_valid = Settings::default().apply(&map(r#"{"auto_pick_min_stars": 4}"#));
        assert_eq!(applied_valid.auto_pick_min_stars, 4);

        let root = std::env::temp_dir().join(format!("conrod-autopick-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        std::fs::write(&path, r#"{"focus_scale": 3}"#).unwrap();
        assert_eq!(Settings::load(&path).auto_pick_min_stars, 3);
        std::fs::write(&path, r#"{"auto_pick_min_stars": -1, "focus_scale": 3}"#).unwrap();
        assert_eq!(Settings::load(&path).auto_pick_min_stars, 0);
        std::fs::write(&path, r#"{"auto_pick_min_stars": 8, "focus_scale": 3}"#).unwrap();
        assert_eq!(Settings::load(&path).auto_pick_min_stars, 5);
        std::fs::write(&path, r#"{"auto_pick_min_stars": 0, "focus_scale": 3}"#).unwrap();
        assert_eq!(Settings::load(&path).auto_pick_min_stars, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_non_positive_burst_gap_means_the_default() {
        assert_eq!(
            burst_gap_or_default(0.0),
            crate::bursts::DEFAULT_BURST_GAP_SECONDS
        );
        assert_eq!(
            burst_gap_or_default(-3.0),
            crate::bursts::DEFAULT_BURST_GAP_SECONDS
        );
        assert_eq!(
            burst_gap_or_default(f64::NAN),
            crate::bursts::DEFAULT_BURST_GAP_SECONDS
        );
        assert_eq!(burst_gap_or_default(4.0), 4.0);
        assert_eq!(
            Settings::default().burst_gap,
            crate::bursts::DEFAULT_BURST_GAP_SECONDS,
            "the stored default is the one documented default"
        );
    }

    #[test]
    fn a_moments_seat_in_the_vision_list_is_dropped_and_the_moments_copy_stays() {
        // The shape the AI services card wrote once: the built-in reader as a
        // vision "service". Every car read then failed with "unknown vision
        // provider 'in_process'".
        let mut stored = map(r#"{"vlm_services":[
                 {"id":"vlm-1","provider":"ollama","model":"qwen2.5vl:7b","enabled":false},
                 {"id":"vision-local-1","provider":"in_process","model":"Built-in car reader","enabled":true}
               ],
               "moments_services":[{"id":"moments-local","provider":"in_process","enabled":true}]}"#);
        assert!(drop_builtin_vision_services(&mut stored));
        let vlm = stored["vlm_services"].as_array().unwrap();
        assert_eq!(vlm.len(), 1, "{stored:?}");
        assert_eq!(vlm[0]["id"], "vlm-1");
        assert_eq!(
            stored["moments_services"].as_array().unwrap().len(),
            1,
            "its own copy belongs there and stays"
        );
        assert!(
            !drop_builtin_vision_services(&mut stored),
            "a clean list is left alone, so a re-run is free"
        );
        // A row that is not an object at all is not a moments seat either.
        let mut odd = map(r#"{"vlm_services":[7,{"provider":"local"}]}"#);
        assert!(drop_builtin_vision_services(&mut odd));
        assert_eq!(odd["vlm_services"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_count_written_with_a_point_is_taken_and_costs_no_other_change() {
        let patch = map(r#"{"auto_pick_min_stars": 4.0, "vlm_max_retries": 2.6,
                            "burst_gap": 3, "sharp_at": 0.8}"#);
        let settings = Settings::default().apply(&patch);
        assert_eq!(settings.auto_pick_min_stars, 4);
        assert_eq!(settings.vlm_max_retries, 3);
        assert_eq!(settings.burst_gap, 3.0);
        assert_eq!(settings.sharp_at, 0.8);
    }

    #[test]
    fn apply_never_lets_the_vision_list_hold_a_moments_seat() {
        // The settings screen PATCHes the whole list, so a stale row from an
        // older card could be sent back in. `apply` is the one seam: mask it.
        let patch = map(r#"{"vlm_services":[
                 {"id":"vlm-1","provider":"ollama","enabled":true},
                 {"id":"vision-local-9","provider":"in_process","model":"Built-in car reader","enabled":true}
               ],
               "moments_services":[{"id":"moments-local","provider":"in_process","enabled":true}]}"#);
        let settings = Settings::default().apply(&patch);
        assert_eq!(
            settings
                .vlm_services
                .iter()
                .map(|s| s.provider.as_str())
                .collect::<Vec<_>>(),
            ["ollama"]
        );
        assert_eq!(settings.enabled_vlm_service().unwrap().id, "vlm-1");
        assert_eq!(
            settings.moments_services.len(),
            1,
            "the moments list is untouched"
        );
    }

    #[test]
    fn a_vision_list_of_only_moments_seats_falls_back_to_the_single_provider() {
        // Nothing but the seat means no vision service was ever listed, so the
        // legacy single-provider fields answer (as they do for any empty list)
        // rather than the seat being asked and failing.
        let patch = map(
            r#"{"vlm_services":[{"id":"vision-local-9","provider":"in_process","enabled":true}],
                "vlm_provider":"ollama","vlm_model":"qwen2.5vl:7b"}"#,
        );
        let settings = Settings::default().apply(&patch);
        assert!(settings.vlm_services.is_empty());
        assert!(settings.enabled_vlm_service().is_none());
        assert!(
            settings.has_vision_service(),
            "the empty list is the legacy row"
        );
        assert_eq!(settings.vision_model(), "qwen2.5vl:7b");
        assert_ne!(
            settings.enabled_vlm_service().map(|s| s.provider.as_str()),
            Some("in_process")
        );
    }

    #[test]
    fn worker_counts_are_clamped_to_their_documented_caps() {
        let caps = worker_caps();
        assert_eq!(caps.cull, 16);
        assert_eq!(caps.identify, 4, "Ollama's parallel default");
        assert_eq!(caps.detect, 2, "VRAM");
        assert_eq!(clamp_workers(40, caps.cull, 4), 16);
        assert_eq!(clamp_workers(0, caps.identify, 3), 3);
        assert_eq!(clamp_workers(-2, caps.preview, 40), 4);
        assert_eq!(clamp_workers(2, caps.cull, 4), 2);
    }

    #[test]
    fn identify_seats_follow_the_album_and_clamp_to_the_identify_cap() {
        let caps = worker_caps();
        let mut settings = Settings {
            analysis_workers: 3,
            ..Settings::default()
        };
        // Unset: today's identify count shapes both stages.
        assert_eq!(settings.identify_vision_worker_count(), 3);
        assert_eq!(settings.identify_decision_worker_count(), 3);
        // A chosen seat is kept, and a nonsense or oversized one is clamped.
        settings.identify_vision_workers = 2;
        settings.identify_decision_workers = 1;
        assert_eq!(settings.identify_vision_worker_count(), 2);
        assert_eq!(settings.identify_decision_worker_count(), 1);
        settings.identify_vision_workers = 40;
        settings.identify_decision_workers = -3;
        assert_eq!(settings.identify_vision_worker_count(), caps.identify);
        assert_eq!(settings.identify_decision_worker_count(), 3);
        // A stored album carries them through a save/load like any setting.
        let root = std::env::temp_dir().join(format!("conrod-seats-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        settings.identify_vision_workers = 2;
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path).identify_vision_workers, 2);
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn map(text: &str) -> Map<String, Value> {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn a_service_entry_from_before_reasoning_follows_the_global_switch_once() {
        // No global switch either: every old entry reads as thinking off.
        let mut old = map(
            r#"{"vlm_services":[{"id":"a","provider":"ollama"}],"moments_services":[{"id":"m","provider":"openrouter"}]}"#,
        );
        assert!(migrate_service_reasoning(&mut old));
        assert_eq!(old["vlm_services"][0]["reasoning"], false);
        assert_eq!(old["moments_services"][0]["reasoning"], false);
        assert!(
            !migrate_service_reasoning(&mut old),
            "the marker makes it one-time"
        );

        // A file written while the one global switch was on keeps what it did.
        let mut on = map(r#"{"vlm_reasoning":true,"vlm_services":[{"id":"a"}]}"#);
        assert!(migrate_service_reasoning(&mut on));
        assert_eq!(on["vlm_services"][0]["reasoning"], true);

        // An entry that already carries its own choice keeps it.
        let mut own =
            map(r#"{"vlm_reasoning":true,"vlm_services":[{"id":"a","reasoning":false}]}"#);
        assert!(migrate_service_reasoning(&mut own));
        assert_eq!(own["vlm_services"][0]["reasoning"], false);
    }

    #[test]
    fn an_old_albums_vision_copy_is_dropped_once_and_a_later_choice_stays() {
        // Stored before the mark existed: a copy of the global switch.
        let mut old = map(r#"{"use_vlm":false,"scan_profile":"motorsport"}"#);
        assert_eq!(album_vlm_choice(&old), None, "unmarked: never a choice");
        assert!(follow_global_vlm(&mut old));
        assert!(!old.contains_key("use_vlm"));
        assert_eq!(old[ALBUM_VLM_MARK], 1);
        assert_eq!(album_vlm_choice(&old), None, "now it follows the global");
        assert_eq!(old["scan_profile"], "motorsport", "nothing else touched");

        // The album then chooses; a second pass keeps the choice.
        old.insert("use_vlm".into(), Value::Bool(false));
        assert!(!follow_global_vlm(&mut old));
        assert_eq!(album_vlm_choice(&old), Some(false));
        old.insert("use_vlm".into(), Value::Bool(true));
        assert_eq!(album_vlm_choice(&old), Some(true));
    }

    #[test]
    fn an_album_that_follows_the_global_gets_the_global_vision_switch() {
        let mut stored = map(r#"{"use_vlm":false}"#);
        follow_global_vlm(&mut stored);
        let mut global = Settings::default();
        assert!(global.clone().apply(&stored).use_vlm, "global on: album on");
        global.use_vlm = false;
        assert!(!global.apply(&stored).use_vlm, "global off: album off");
    }

    #[test]
    fn the_reason_vision_is_off_is_the_first_that_applies() {
        let on = Settings::default();
        assert_eq!(on.vision_off(None), None);
        assert_eq!(on.vision_off(Some(true)), None);

        let off = Settings {
            use_vlm: false,
            ..Settings::default()
        };
        assert_eq!(off.vision_off(Some(false)), Some(VisionOff::Album));
        assert_eq!(off.vision_off(None), Some(VisionOff::Settings));
        assert_eq!(VisionOff::Album.word(), "album");
        assert_eq!(VisionOff::Settings.word(), "settings");

        // On, but every service is switched off.
        let mut none = Settings::default();
        none.seed_vlm_services();
        for service in &mut none.vlm_services {
            service.enabled = false;
        }
        assert_eq!(none.vision_off(None), Some(VisionOff::NoService));
        assert_eq!(VisionOff::NoService.word(), "no_service");
        assert!(!none.clone().resolved().use_vlm, "nothing to ask");

        // A shoot type with nothing to ask the model comes first.
        let nothing = Settings {
            scan_profile: "portrait".into(),
            ..Settings::default()
        };
        assert!(!nothing.lanes().asks_model());
        assert_eq!(nothing.vision_off(None), Some(VisionOff::Lanes));
        assert_eq!(VisionOff::Lanes.word(), "lanes");
    }

    #[test]
    fn an_old_builtin_vision_label_is_renamed_to_the_spotter() {
        let mut settings = Settings {
            vlm_services: vec![VlmService {
                id: "vlm-builtin".into(),
                provider: "builtin".into(),
                model: "qwen3-vl:8b".into(),
                ..VlmService::default()
            }],
            ..Settings::default()
        };
        assert!(rename_builtin_vision_model(&mut settings));
        assert_eq!(settings.vlm_services[0].model, "conrod-spotter-2b");
        // A label somebody chose is theirs; only the old shipped one changes.
        settings.vlm_services[0].model = "my reader".into();
        assert!(!rename_builtin_vision_model(&mut settings));
        assert_eq!(settings.vlm_services[0].model, "my reader");
    }

    #[test]
    fn the_vision_model_is_the_first_enabled_services() {
        let mut settings = Settings::default();
        settings.seed_vlm_services();
        settings.vlm_services[0].enabled = false;
        settings.vlm_services.push(VlmService {
            id: "vlm-9".into(),
            provider: "opencode".into(),
            model: "glm-5.3-flash".into(),
            ..VlmService::default()
        });
        assert_eq!(settings.vision_model(), "glm-5.3-flash");
        assert!(settings.has_vision_service());
    }

    #[test]
    fn a_fresh_settings_seeds_the_builtin_reader_not_ollama() {
        let settings = Settings::fresh();
        assert_eq!(settings.vlm_services.len(), 1);
        let only = &settings.vlm_services[0];
        assert_eq!(only.provider, "builtin");
        assert_eq!(only.model, "conrod-spotter-2b");
        assert!(only.enabled);
        assert_eq!(settings.vision_model(), "conrod-spotter-2b");
    }

    #[test]
    fn a_missing_settings_file_starts_on_the_builtin_reader() {
        let root = std::env::temp_dir().join(format!("conrod-fresh-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        let _ = std::fs::remove_file(&path);
        let settings = Settings::load(&path);
        assert_eq!(settings.vlm_services.len(), 1);
        assert_eq!(settings.vlm_services[0].provider, "builtin");
        assert_eq!(settings.vlm_services[0].model, "conrod-spotter-2b");
        assert!(settings.vlm_services[0].enabled);
        assert!(settings.vlm_services[0].host.is_empty());
        std::fs::remove_dir_all(&root).ok();
    }

    fn services_of(map: &Map<String, Value>) -> Vec<(String, String, String, bool)> {
        serde_json::from_value::<Vec<MomentsService>>(map["moments_services"].clone())
            .unwrap()
            .into_iter()
            .map(|s| (s.provider, s.model, s.api_key, s.enabled))
            .collect()
    }

    #[test]
    fn an_old_in_process_moments_choice_becomes_the_local_service_once() {
        let mut map = map(
            r#"{"moments_backend":"decider","moments_transport":"in_process","use_decider":true}"#,
        );
        assert!(migrate_moments_services(&mut map));
        assert_eq!(
            services_of(&map),
            [("in_process".into(), String::new(), String::new(), true)]
        );
        assert_eq!(map["moments_vlm_fallback"], true, "the fallback is on");
        assert_eq!(map["moments_strategy"], "least_busy");
        assert_eq!(map["moments_services_scale"], MOMENTS_SERVICES_SCALE);
        assert!(!map.contains_key("moments_transport"));
        assert!(!map.contains_key("moments_backend"));

        // The marker makes it one-time: later legacy edits are never read.
        map.insert("moments_transport".into(), Value::from("openrouter"));
        map.insert("moments_openrouter_key".into(), Value::from("late"));
        assert!(!migrate_moments_services(&mut map));
        assert_eq!(services_of(&map).len(), 1);
    }

    #[test]
    fn an_old_auto_moments_choice_becomes_local_plus_each_cloud_account() {
        let mut map = map(
            r#"{"moments_backend":"decider","moments_transport":"auto","use_decider":true,
                "moments_openrouter_model":"or-model","moments_openrouter_key":"or-key",
                "moments_opencode_model":"jev-1.13","moments_opencode_key":"oc-key"}"#,
        );
        assert!(migrate_moments_services(&mut map));
        assert_eq!(
            services_of(&map),
            [
                ("in_process".into(), String::new(), String::new(), true),
                (
                    "openrouter".into(),
                    "or-model".into(),
                    "or-key".into(),
                    true
                ),
                ("opencode".into(), "jev-1.13".into(), "oc-key".into(), true),
            ]
        );
    }

    #[test]
    fn an_old_strict_cloud_choice_leaves_the_local_model_out() {
        let mut openrouter = map(
            r#"{"moments_backend":"decider","moments_transport":"openrouter","use_decider":true,
                "moments_openrouter_model":"m","moments_openrouter_key":"k"}"#,
        );
        assert!(migrate_moments_services(&mut openrouter));
        assert_eq!(
            services_of(&openrouter),
            [("openrouter".into(), "m".into(), "k".into(), true)],
            "in_process is forced off by the transport word"
        );

        let mut opencode = map(
            r#"{"moments_backend":"decider","moments_transport":"opencode","use_decider":true,
                "moments_opencode_model":"","moments_opencode_key":"oc"}"#,
        );
        assert!(migrate_moments_services(&mut opencode));
        assert_eq!(
            services_of(&opencode),
            [("opencode".into(), "jev-1.13".into(), "oc".into(), true)],
            "an empty model falls back to JEV's id"
        );
    }

    #[test]
    fn an_old_car_reader_choice_leaves_the_services_off_and_the_fallback_on() {
        let mut map = map(
            r#"{"moments_backend":"vlm","moments_transport":"auto","use_decider":true,
                "moments_openrouter_key":"k","moments_threshold":0.7}"#,
        );
        assert!(migrate_moments_services(&mut map));
        assert!(
            services_of(&map).is_empty(),
            "the car reader, not a service"
        );
        assert_eq!(map["moments_vlm_fallback"], true);
        assert_eq!(map["moments_threshold"], 0.7, "the threshold stays put");
    }

    #[test]
    fn a_stored_moment_service_list_is_a_choice_the_migration_never_rewrites() {
        let mut map = map(
            r#"{"moments_services":[{"id":"mine","provider":"openrouter","model":"m","api_key":"k","enabled":true}],"moments_strategy":"round_robin"}"#,
        );
        assert!(migrate_moments_services(&mut map));
        assert_eq!(services_of(&map).len(), 1);
        assert_eq!(map["moments_strategy"], "round_robin", "kept as chosen");
        assert!(!migrate_moments_services(&mut map));
    }

    #[test]
    fn a_moment_strategy_is_least_busy_unless_it_says_otherwise() {
        assert_eq!(moments_strategy_word("least_busy"), "least_busy");
        assert_eq!(moments_strategy_word(" ROUND_ROBIN "), "round_robin");
        assert_eq!(moments_strategy_word("random"), "random");
        assert_eq!(moments_strategy_word("busiest"), "least_busy");
        assert_eq!(moments_strategy_word(""), "least_busy");
        assert_eq!(Settings::default().moments_strategy, "least_busy");
        assert!(Settings::default().moments_vlm_fallback);
    }

    /// A save must never leave a truncated file behind: it writes beside the
    /// real one and renames over it, so a reader sees the old file or the new
    /// one, never half of either.
    #[test]
    fn a_save_is_atomic_and_leaves_no_scratch_file() {
        let root = std::env::temp_dir().join(format!("conrod-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        let mut settings = Settings {
            vlm_api_key: "sk-keep".into(),
            ..Settings::default()
        };
        settings.save(&path).unwrap();
        assert!(
            !path.with_extension("json.tmp").exists(),
            "the scratch file is renamed away, not left beside the settings"
        );
        assert_eq!(Settings::load(&path).vlm_api_key, "sk-keep");
        // A second save over an existing file replaces it whole.
        settings.vlm_api_key = "sk-keep-2".into();
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path).vlm_api_key, "sk-keep-2");
        assert!(!path.with_extension("json.tmp").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A crash-truncated (or otherwise unreadable) file is never a silent reset:
    /// the bad file is kept aside, the defaults come with a `corrupt` report,
    /// and the next save writes a clean file.
    #[test]
    fn a_corrupt_settings_file_is_set_aside_and_reported_not_silently_reset() {
        let root = std::env::temp_dir().join(format!("conrod-corrupt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("settings.json");
        // What a crash mid-write leaves: the file ends mid-object, and the API
        // keys in it are not recoverable by the parser.
        let broken = r#"{"vlm_api_key":"sk-secret","vlm_services":[{"id":"vlm-1","model":"m""#;
        std::fs::write(&path, broken).unwrap();

        let loaded = Settings::load(&path);
        let corrupt = loaded
            .corrupt
            .clone()
            .expect("the settings must say the file was unreadable, not hide it");
        assert!(!corrupt.error.is_empty(), "the reason is carried");
        let backup = std::path::Path::new(&corrupt.backup);
        assert!(backup.exists(), "the bad file is kept: {}", corrupt.backup);
        assert_eq!(
            std::fs::read_to_string(backup).unwrap(),
            broken,
            "byte for byte, so the keys in it can be recovered by hand"
        );
        assert!(
            !path.exists(),
            "the unreadable file is moved aside, not left to be written over"
        );
        assert_eq!(
            loaded.vlm_api_key,
            Settings::default().vlm_api_key,
            "the defaults are in force, and the screen is told why"
        );

        // The next save writes a clean file, and the warning goes with it.
        loaded.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("corrupt"), "runtime state is never written");
        let reloaded = Settings::load(&path);
        assert!(
            reloaded.corrupt.is_none(),
            "a clean file carries no warning"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn dev_mode_is_an_env_flag_or_the_flag_on_the_command_line() {
        for on in ["1", "true", "TRUE", "yes", "on", " 1 "] {
            assert!(is_dev_value(on), "{on:?} switches dev mode on");
        }
        for off in ["0", "false", "no", "", "dev"] {
            assert!(!is_dev_value(off), "{off:?} does not");
        }
    }

    #[test]
    fn the_dev_url_prefers_the_flag_then_the_environment_then_vite() {
        let args = |list: &[&str]| -> Vec<String> { list.iter().map(|s| s.to_string()).collect() };
        assert_eq!(
            dev_url_from(args(&["--dev-url", "http://localhost:3000"]), None),
            "http://localhost:3000"
        );
        assert_eq!(
            dev_url_from(args(&["--dev-url=http://127.0.0.1:5000"]), None),
            "http://127.0.0.1:5000"
        );
        assert_eq!(
            dev_url_from(args(&[]), Some(" http://localhost:4000 ".into())),
            "http://localhost:4000"
        );
        assert_eq!(dev_url_from(args(&["--dev"]), None), DEFAULT_DEV_URL);
        assert_eq!(
            dev_url_from(args(&["--dev"]), Some("  ".into())),
            DEFAULT_DEV_URL
        );
    }

    #[test]
    fn a_dev_url_splits_into_host_and_port() {
        assert_eq!(
            dev_host_port("http://localhost:1420"),
            Some(("localhost".into(), 1420))
        );
        assert_eq!(
            dev_host_port("http://localhost:1420/index.html?x=1"),
            Some(("localhost".into(), 1420))
        );
        assert_eq!(
            dev_host_port("https://example.com"),
            Some(("example.com".into(), 443))
        );
        assert_eq!(
            dev_host_port("http://127.0.0.1"),
            Some(("127.0.0.1".into(), 80))
        );
        assert_eq!(dev_host_port("localhost:1420"), None);
        assert_eq!(dev_host_port("http://localhost:port"), None);
    }

    #[test]
    fn a_closed_port_is_not_a_running_dev_server() {
        assert!(!dev_server_reachable("http://127.0.0.1:1"));
        assert!(!dev_server_reachable("not a url"));
    }

    #[test]
    fn identify_order_normalises_permutations_prefixes_and_missing_stages() {
        assert_eq!(
            Settings::default().identify_stage_order(),
            vec!["ocr", "decision", "vision"]
        );
        assert!(!Settings::default().identify_parallel);
        assert_eq!(
            normalize_identify_order(&[
                "identify:vision".into(),
                "DECISION".into(),
                "ocr".into(),
                "vision".into(),
                "bogus".into(),
            ]),
            vec!["vision", "decision", "ocr"]
        );
        assert_eq!(
            normalize_identify_order(&["vision".into()]),
            vec!["vision", "ocr", "decision"]
        );
        assert_eq!(
            normalize_identify_order(&[]),
            vec!["ocr", "decision", "vision"]
        );
    }

    #[test]
    fn every_stage_is_on_in_a_fresh_or_older_album_and_a_disabled_one_keeps_its_place() {
        // A fresh album runs all three stages.
        let fresh = Settings::default();
        assert!(fresh.identify_any_stage());
        assert_eq!(
            fresh.identify_enabled_order(),
            vec!["ocr", "decision", "vision"]
        );
        assert!(IDENTIFY_STAGES
            .iter()
            .all(|stage| fresh.identify_stage_enabled(stage)));

        // A settings file from before the stage switches existed loads with
        // all three on: every key is `#[serde(default = ...)]` true.
        for (older, wanted) in [
            (serde_json::json!({}), vec!["ocr", "decision", "vision"]),
            (
                serde_json::json!({"identify_order": ["vision", "ocr", "decision"]}),
                vec!["vision", "ocr", "decision"],
            ),
        ] {
            let migrated: Settings = serde_json::from_value(older).unwrap();
            assert!(migrated.identify_any_stage());
            assert_eq!(migrated.identify_enabled_order(), wanted);
        }

        // Round trip: saving and loading keeps the switches.
        let stored = serde_json::to_value(Settings {
            identify_ocr: false,
            ..Settings::default()
        })
        .unwrap();
        let reloaded: Settings = serde_json::from_value(stored).unwrap();
        assert!(!reloaded.identify_ocr);
        assert!(reloaded.identify_decision && reloaded.use_vlm);

        // Off keeps the stored place: turning OCR back on restores it.
        let ocr_off = Settings {
            identify_ocr: false,
            identify_order: vec!["vision".into(), "ocr".into(), "decision".into()],
            ..Settings::default()
        };
        assert_eq!(ocr_off.identify_enabled_order(), vec!["vision", "decision"]);
        let back_on = Settings {
            identify_ocr: true,
            ..ocr_off.clone()
        };
        assert_eq!(
            back_on.identify_enabled_order(),
            vec!["vision", "ocr", "decision"]
        );

        // All three off means nothing to run.
        let nothing = Settings {
            identify_ocr: false,
            identify_decision: false,
            use_vlm: false,
            ..Settings::default()
        };
        assert!(!nothing.identify_any_stage());
        assert!(nothing.identify_enabled_order().is_empty());
    }

    #[test]
    fn a_default_or_migrated_album_identifies_sequentially() {
        // The approved plan is OCR -> Decision -> Vision, one after the other,
        // with the number tie-break at the end of Vision. Running them side
        // by side is an explicit opt-in.
        let fresh = Settings::default();
        assert!(!fresh.identify_parallel);
        assert_eq!(
            fresh.identify_stage_order(),
            vec!["ocr", "decision", "vision"]
        );

        // An album saved before these settings existed (or with an empty
        // stored object) loads as sequential too.
        for stored in [
            serde_json::json!({}),
            serde_json::json!({"read_numbers": true, "use_vlm": true}),
            serde_json::json!({"identify_order": []}),
        ] {
            let migrated: Settings = serde_json::from_value(stored).unwrap();
            assert!(!migrated.identify_parallel);
            assert_eq!(
                migrated.identify_stage_order(),
                vec!["ocr", "decision", "vision"]
            );
        }

        // Opting in is still possible.
        let on: Settings =
            serde_json::from_value(serde_json::json!({"identify_parallel": true})).unwrap();
        assert!(on.identify_parallel);
    }

    #[test]
    fn developer_model_overrides_default_to_empty_and_old_files_load_unchanged() {
        let fresh = Settings::default();
        for value in [
            &fresh.vlm_override_model,
            &fresh.vlm_override_mmproj,
            &fresh.vlm_override_prompt,
            &fresh.vlm_override_name,
            &fresh.decider_override_model,
            &fresh.decider_override_mmproj,
            &fresh.decider_override_name,
        ] {
            assert!(value.is_empty());
        }

        // An old settings file without the keys keeps the same defaults; a
        // file with them round-trips.
        let old: Settings = serde_json::from_value(serde_json::json!({
            "use_vlm": true,
            "scan_profile": "motorsport"
        }))
        .unwrap();
        assert!(old.vlm_override_model.is_empty());
        assert!(old.decider_override_model.is_empty());

        let mut saved = old.clone();
        saved.vlm_override_model = "/tmp/spotter.gguf".into();
        saved.decider_override_mmproj = "/tmp/mmproj.gguf".into();
        let text = serde_json::to_string(&saved).unwrap();
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.vlm_override_model, "/tmp/spotter.gguf");
        assert_eq!(back.decider_override_mmproj, "/tmp/mmproj.gguf");
        assert_eq!(back.scan_profile, "motorsport");
    }

    #[test]
    fn colour_labels_and_greycard_sync_default_cleanly_and_round_trip_apply() {
        let fresh = Settings::default();
        assert_eq!(fresh.pick_label, "Blue");
        assert_eq!(fresh.high_star_label, "Green");
        assert_eq!(fresh.mid_star_label, "Yellow");
        assert_eq!(fresh.low_star_label, "Red");
        assert!(!fresh.greycard_sync);

        // Older settings.json without these keys deserializes cleanly with defaults.
        let older: Settings = serde_json::from_str(r#"{"scan_profile":"motorsport"}"#).unwrap();
        assert_eq!(older.pick_label, "Blue");
        assert_eq!(older.high_star_label, "Green");
        assert_eq!(older.mid_star_label, "Yellow");
        assert_eq!(older.low_star_label, "Red");
        assert!(!older.greycard_sync);
        // The remembered preset defaults cleanly too: an older file has none.
        assert!(fresh.preset.is_empty() && fresh.preset_name.is_empty());
        assert!(fresh.preset_program.is_empty());
        assert!(older.preset.is_empty() && older.preset_name.is_empty());
        assert!(older.preset_program.is_empty());

        // Round-trip apply overlays valid types and ignores mismatched types.
        let patch = map(r#"{
                "pick_label": "Purple",
                "high_star_label": "Blue",
                "mid_star_label": "None",
                "low_star_label": "Yellow",
                "greycard_sync": true,
                "preset": "gcp:abc123",
                "preset_name": "Warm Negative",
                "preset_program": "greycard"
            }"#);
        let applied = fresh.apply(&patch);
        assert_eq!(applied.pick_label, "Purple");
        assert_eq!(applied.high_star_label, "Blue");
        assert_eq!(applied.mid_star_label, "None");
        assert_eq!(applied.low_star_label, "Yellow");
        assert!(applied.greycard_sync);
        assert_eq!(applied.preset, "gcp:abc123");
        assert_eq!(applied.preset_name, "Warm Negative");
        assert_eq!(applied.preset_program, "greycard");

        let text = serde_json::to_string(&applied).unwrap();
        let reloaded: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(reloaded.pick_label, "Purple");
        assert_eq!(reloaded.high_star_label, "Blue");
        assert_eq!(reloaded.mid_star_label, "None");
        assert_eq!(reloaded.low_star_label, "Yellow");
        assert!(reloaded.greycard_sync);
        assert_eq!(reloaded.preset, "gcp:abc123");
        assert_eq!(reloaded.preset_name, "Warm Negative");
        assert_eq!(reloaded.preset_program, "greycard");

        // The unreleased Greycard-only keys are simply ignored: a file
        // carrying them still loads, and none of them becomes a setting.
        let legacy = map(r#"{
                "greycard_preset": "Warm Negative",
                "greycard_preset_path": "/presets/warm-negative.gcp"
            }"#);
        let ignored = Settings::default().apply(&legacy);
        assert!(ignored.preset.is_empty());
        assert!(
            ignored.preset_name.is_empty(),
            "the old name key is ignored"
        );
        assert!(
            ignored.preset_program.is_empty(),
            "the old path key is ignored"
        );
        let text = serde_json::to_string(&ignored).unwrap();
        assert!(!text.contains("greycard_preset"), "{text}");
    }
}
