//! Making sure the models and tools a run needs are on disk, and installing what
//! is missing from the pinned manifest (`conrod_io::assets`), with progress in the
//! status area. Scan, identify and write call [`ensure`] before they load anything,
//! so a missing file is fetched rather than being an error the user has to fix.

use crate::desktop::Desktop;
use crate::lock;
use conrod_core::model_size::{self, SizedModel};
use conrod_core::models;
use conrod_core::packs::{self, VisionPack};
use conrod_core::settings::Settings;
use conrod_core::tasks::TaskHub;
use conrod_io::assets::{self, Asset};
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

pub const SCAN: &[&str] = &[models::DETECTOR];
/// Extras a run is better with but works without: failing to install them is
/// shown in the status area and is not an error.
const OPTIONAL: &[&str] = &[];
pub const IDENTIFY_PLATES: &[&str] = &[models::PLATE_DETECTOR, models::PLATE_READER];
pub const TEXT: &[&str] = &[models::OCR_DETECTOR, models::OCR_RECOGNISER];
/// The Roundel race-number pair: detector + reader, both or neither.
pub const ROUNDEL: &[&str] = &[models::NUMBER_DETECTOR, models::NUMBER_READER];
pub const SIMILARITY: &[&str] = &[models::SIMILARITY];
/// The legacy road head. The tower is [`SIMILARITY`]; this is the small JSON
/// beside it. Trained locally, never published: absent means the road
/// fallback is off, never an error.
pub const CLASSIFIER: &[&str] = &[models::VEHICLE_HEAD];
/// The unified vehicle pair: the backbone tower and its head (with both the
/// road and motorsport calibrations). The one downloadable classifier: the
/// Setup row, `install_missing` and start-up all fetch exactly these two.
pub const CLASSIFIER_UNIFIED: &[&str] =
    &[models::VEHICLE_UNIFIED_TOWER, models::VEHICLE_UNIFIED_HEAD];
/// The legacy motorsport pair: the fine-tuned tower and its family head.
/// Local only, like [`CLASSIFIER`]; kept as the fallback a run loads when the
/// unified pair is not on disk.
pub const CLASSIFIER_RACE: &[&str] = &[models::VEHICLE_RACE_TOWER, models::VEHICLE_RACE_HEAD];
pub const WRITE: &[&str] = &["exiftool"];
/// NIMA technical quality. Opt-in: not in `GROUPS`/`everything()`, so a
/// fresh install or "install everything" never fetches it; only a settings
/// screen that turns quality scoring on should call [`ensure`] with this.
pub const QUALITY: &[&str] = &[models::QUALITY];
/// Experimental Dealership Shot Tagger ONNX and its paired config JSON.
/// Included in `everything()` and start-up downloads (matching
/// `CLASSIFIER_UNIFIED`) while remaining clearly labelled Experimental.
pub const DEALER_TAGGER: &[&str] = &[models::DEALER_TAGGER_MODEL, models::DEALER_TAGGER_CONFIG];
/// The built-in vision model: weights + vision projector, one Download button.
pub const VISION: &[&str] = &[models::VISION, models::VISION_MMPROJ];
/// The v4 spotter pair: what the built-in vision server loads when both files are
/// on disk, so a Download of "the built-in vision model" fetches these.
pub const SPOTTER: &[&str] = &[models::SPOTTER, models::SPOTTER_MMPROJ];

/// The two manifest files a reader pack installs: for the Spotter, the size
/// this PC uses (or would download).
pub fn pack_assets(pack: &VisionPack) -> [&'static str; 2] {
    let (weights, mmproj) = models::vision_pair(pack);
    [weights, mmproj]
}

/// Every file a reader pack may have on disk: both sizes for the Spotter.
fn pack_files_all(pack: &VisionPack) -> Vec<&'static str> {
    let mut files = vec![pack.weights, pack.mmproj];
    if let Some(model) = SizedModel::for_best_weights(pack.weights) {
        files.extend(model.variants().iter().flat_map(|variant| variant.files()));
    }
    let mut seen = HashSet::new();
    files.retain(|file| seen.insert(*file));
    files
}

/// The rows of the Setup card: what a person would name it, and the assets it needs.
const GROUPS: [(&str, &[&str]); 7] = [
    ("Detector", SCAN),
    ("Similarity", SIMILARITY),
    ("Vehicle classifier", CLASSIFIER_UNIFIED),
    ("Plates", IDENTIFY_PLATES),
    ("Text (OCR)", TEXT),
    ("Roundel (race numbers)", ROUNDEL),
    ("ExifTool", WRITE),
];

/// The stable row id the UI matches on (never a fuzzy name search).
pub fn group_id(name: &str) -> &'static str {
    match name {
        "Detector" => "detector",
        "Similarity" => "similarity",
        "Vehicle classifier" => "vehicle-classifier",
        "Motorsport classifier" => "vehicle-classifier-race",
        "Plates" => "plates",
        "Text (OCR)" => "text",
        "Roundel (race numbers)" => "roundel",
        "ExifTool" => "exiftool",
        _ => "other",
    }
}

/// Which manifest row an asset belongs to, for install progress the card can
/// attribute to the button that was clicked. A file tagged with a pack, or one
/// of the reader pack's own files, reads as `pack:<id>`.
pub fn row_id_for(asset_id: &str) -> String {
    if crate::sizes::parse_row_id(asset_id).is_some() {
        return asset_id.to_string();
    }
    if let Some(rest) = asset_id.strip_prefix("pack:") {
        if packs::pack_for_id(rest).is_some() {
            return format!("pack:{rest}");
        }
    }
    if let Some(pack) = asset_pack(asset_id) {
        return format!("pack:{}", pack.id);
    }
    // The legacy local pairs are the unified row's fallback (see `rows`), so
    // their progress reports against the same row.
    if [
        models::VEHICLE_HEAD,
        models::VEHICLE_RACE_TOWER,
        models::VEHICLE_RACE_HEAD,
    ]
    .contains(&asset_id)
    {
        return "vehicle-classifier".into();
    }
    for (name, ids) in GROUPS {
        if ids.contains(&asset_id) {
            return group_id(name).to_string();
        }
    }
    if [
        models::DECIDER_2B,
        models::DECIDER_2B_MMPROJ,
        models::DECIDER_SMALL,
        models::DECIDER_SMALL_MMPROJ,
        models::DECIDER_RUNTIME,
    ]
    .contains(&asset_id)
    {
        return "decider".into();
    }
    if VISION.contains(&asset_id) || SPOTTER.contains(&asset_id) {
        return "builtin-vision".into();
    }
    if QUALITY.contains(&asset_id) {
        return "quality".into();
    }
    if DEALER_TAGGER.contains(&asset_id) {
        return "dealer-tagger".into();
    }
    asset_id.to_string()
}

/// The reader pack an asset belongs to: the manifest's `pack` join key first,
/// then the table's own file names. The stock pair keeps the old
/// `builtin-vision` row so the wizard and the old AI card do not break.
fn asset_pack(asset_id: &str) -> Option<&'static VisionPack> {
    let tagged = assets::manifest()
        .into_iter()
        .find(|a| a.id() == asset_id)
        .and_then(|a| a.pack().and_then(packs::pack_for_id));
    tagged.or_else(|| {
        packs::PACKS
            .iter()
            .find(|pack| !pack.is_stock() && (pack.weights == asset_id || pack.mmproj == asset_id))
    })
}

/// One install in flight (or the last one's failure), in real bytes. The card
/// polls this through `models_status` so its progress bar is the download's
/// own, not a timer. `error` stays until the next install starts.
#[derive(Debug, Clone)]
pub struct InstallProgress {
    pub id: String,
    pub done: u64,
    pub total: u64,
    pub error: Option<String>,
}

fn tracker() -> &'static Mutex<Option<InstallProgress>> {
    static TRACKER: OnceLock<Mutex<Option<InstallProgress>>> = OnceLock::new();
    TRACKER.get_or_init(|| Mutex::new(None))
}

/// Start a fresh install: any previous failure is cleared.
pub fn progress_begin(id: &str, total: u64) {
    *lock(tracker()) = Some(InstallProgress {
        id: id.into(),
        done: 0,
        total,
        error: None,
    });
}

pub fn progress_note(id: &str, done: u64, total: u64) {
    let mut t = lock(tracker());
    match t.as_mut() {
        Some(p) if p.id == id && p.error.is_none() => {
            p.done = done;
            p.total = total;
        }
        _ => {
            *t = Some(InstallProgress {
                id: id.into(),
                done,
                total,
                error: None,
            })
        }
    }
}

/// Keep the byte counts and record why the install failed.
pub fn progress_error(id: &str, error: &str) {
    let mut t = lock(tracker());
    match t.as_mut() {
        Some(p) if p.id == id => p.error = Some(error.into()),
        _ => {
            *t = Some(InstallProgress {
                id: id.into(),
                done: 0,
                total: 0,
                error: Some(error.into()),
            })
        }
    }
}

/// A finished, verified install leaves no running state behind.
pub fn progress_done() {
    *lock(tracker()) = None;
}

pub fn install_progress() -> Option<Value> {
    lock(tracker())
        .as_ref()
        .map(|p| json!({"id": p.id, "done": p.done, "total": p.total, "error": p.error}))
}

pub(crate) fn present(asset: &Asset) -> bool {
    if asset.id() == models::DECIDER_RUNTIME {
        models::decider_runtime().is_some()
    } else if asset.extract {
        models::exiftool().is_some() || exiftool_on_path()
    } else {
        models::find(&asset.name).is_some()
            || (asset.id() == models::OCR_DETECTOR && models::ocr_dir().is_some())
    }
}

/// Whether `exiftool` runs from PATH (a dev machine; a release bundles its own).
/// Cached for 30s so status polls do not spawn `exiftool -ver` on every call
/// while still detecting a newly installed binary.
pub(crate) fn exiftool_on_path() -> bool {
    const TTL: std::time::Duration = std::time::Duration::from_secs(30);
    static CACHE: OnceLock<Mutex<Option<(std::time::Instant, bool)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    let mut guard = lock(cache);
    if let Some((checked_at, found)) = *guard {
        if checked_at.elapsed() < TTL {
            return found;
        }
    }
    let found = std::process::Command::new("exiftool")
        .arg("-ver")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    *guard = Some((std::time::Instant::now(), found));
    found
}

pub(crate) fn name_of(id: &str) -> &str {
    // The legacy pairs share the unified row's name, so an install of either
    // reads as the one vehicle classifier.
    match id {
        id if id == models::VEHICLE_HEAD
            || id == models::VEHICLE_RACE_TOWER
            || id == models::VEHICLE_RACE_HEAD =>
        {
            "Vehicle classifier"
        }
        id if DEALER_TAGGER.contains(&id) => "Dealership shot tagger (Experimental)",
        _ => GROUPS
            .iter()
            .find(|(_, ids)| ids.contains(&id))
            .map_or(id, |(name, _)| name),
    }
}

/// Whether a legacy local pair is complete on disk: the road pair (the shared
/// [`SIMILARITY`] tower with [`CLASSIFIER`]) or the motorsport pair
/// ([`CLASSIFIER_RACE`]). A run loads one of these when the unified pair is
/// missing, so the Setup row must read ready for it too rather than claim a
/// working classifier is not downloaded.
fn legacy_classifier_ready() -> bool {
    (models::find(models::SIMILARITY).is_some() && models::find(models::VEHICLE_HEAD).is_some())
        || (models::find(models::VEHICLE_RACE_TOWER).is_some()
            && models::find(models::VEHICLE_RACE_HEAD).is_some())
}

/// The Setup card: one row per group, ready when everything in it is on disk.
/// `id` is the stable handle the UI matches on; `downloaded` is disk truth;
/// `available` is false when an asset has no trustworthy pinned source yet.
/// The vehicle classifier row is the one exception to "ready means its own
/// files": a complete legacy pair counts, because that is what a run loads
/// when the unified pair is absent. Its `available` still means only the
/// unified pair can be downloaded, so the card never offers a button that
/// can only fail — and once both unified files are pinned, Settings'
/// "Install what is missing" fetches exactly them (see [`everything`]).
pub fn rows() -> Value {
    let manifest = assets::manifest();
    let asset_for = |id: &str| manifest.iter().find(|a| a.id() == id);
    // A file with no manifest entry is ready only when it is really on disk:
    // saying a row is ready for a file this PC has never seen is a lie the
    // card would show.
    let ready = |ids: &[&str]| {
        ids.iter().all(|id| match asset_for(id) {
            Some(asset) => present(asset),
            None => models::find(id).is_some(),
        })
    };
    // Available means "a Download could fetch it", so a file with no manifest
    // entry is not available: the card must not offer a button that can only
    // fail.
    let available = |ids: &[&str]| {
        ids.iter()
            .all(|id| asset_for(id).is_some_and(Asset::pinned))
    };
    Value::Array(
        GROUPS
            .iter()
            .map(|(name, ids)| {
                let ok = if *name == "Text (OCR)" {
                    models::ocr_dir().is_some()
                } else if *name == "Vehicle classifier" {
                    ready(ids) || legacy_classifier_ready()
                } else {
                    ready(ids)
                };
                json!({
                    "id": group_id(name), "name": name, "file": ids[0],
                    "ready": ok, "downloaded": ok, "available": available(ids),
                    "assets": ids,
                })
            })
            .collect(),
    )
}

/// The built-in vision row: disk truth for the pair the server would load, never
/// a serving claim from a cloud service. `downloaded` flips only when both
/// verified files exist. The pair is the v4 spotter when it is on disk and the
/// stock Qwen3-VL-8B otherwise, the same choice [`models::builtin_vision`] makes
/// for the server; `assets` names exactly the two files a Download should fetch.
pub fn vision_row() -> Value {
    let (weights, mmproj) = models::builtin_vision();
    let have_weights = models::find(weights).is_some();
    let have_mmproj = models::find(mmproj).is_some();
    let downloaded = have_weights && have_mmproj;
    let manifest = assets::manifest();
    let available = [weights, mmproj].iter().all(|id| {
        manifest
            .iter()
            .find(|a| a.id() == *id)
            .is_some_and(|a| a.pinned())
    });
    let (missing_bytes, total_bytes) =
        [weights, mmproj]
            .iter()
            .fold((0u64, 0u64), |(missing, total), id| {
                match manifest.iter().find(|a| a.id() == *id) {
                    Some(a) if !present(a) => (missing + a.size, total + a.size),
                    Some(a) => (missing, total + a.size),
                    None => (missing, total),
                }
            });
    let detail = if downloaded {
        if crate::builtin_vlm::service().running() {
            "Running on this PC (built-in).".to_string()
        } else if models::vision_server().is_some() {
            "On this PC (built-in).".to_string()
        } else {
            "On this PC (runtime installs automatically when enabled).".to_string()
        }
    } else if !available {
        "Not available yet: no pinned source to download it from.".to_string()
    } else {
        format!(
            "Not downloaded yet ({:.1} GB).",
            missing_bytes as f64 / (1u64 << 30) as f64
        )
    };
    // Name the weights, not the slot: the v4 spotter is what ships, and the
    // stock Qwen3-VL-8B is only the fallback when no spotter pair is on disk.
    // Either size of the Spotter counts, with its own memory figure.
    let spotter = model_size::variant_for_weights(weights)
        .filter(|variant| variant.model == SizedModel::Spotter);
    let name = if spotter.is_some() {
        "Spotter 2B (built-in)"
    } else {
        "Vision model (built-in)"
    };
    let vram_bytes = spotter.map_or(crate::vram_fit::VISION_BYTES, |variant| variant.vram_bytes);
    json!({
        "id": "builtin-vision", "name": name, "file": weights,
        "ready": downloaded, "downloaded": downloaded, "optional": true,
        "available": available, "detail": detail,
        "assets": [weights, mmproj], "bytes": missing_bytes, "total_bytes": total_bytes,
        "vramBytes": vram_bytes,
        "size": spotter.map(|variant| variant.size.word()),
    })
}

/// One reader pack row: disk truth from the manifest, with the pack's own name,
/// size, licence and source. Unpublished packs read as "not trained yet".
pub fn pack_row(pack: &VisionPack, settings: &Settings) -> Value {
    let [weights, mmproj] = pack_assets(pack);
    let manifest = assets::manifest();
    let have_weights = models::find(weights).is_some();
    let have_mmproj = models::find(mmproj).is_some();
    let downloaded = have_weights && have_mmproj;
    let available = [weights, mmproj].iter().all(|id| {
        manifest
            .iter()
            .find(|a| a.id() == *id)
            .is_some_and(|a| a.pinned())
    });
    let (missing_bytes, total_bytes) =
        [weights, mmproj]
            .iter()
            .fold((0u64, 0u64), |(missing, total), id| {
                match manifest.iter().find(|a| a.id() == *id) {
                    Some(a) if !present(a) => (missing + a.size, total + a.size),
                    Some(a) => (missing, total + a.size),
                    None => (missing, total),
                }
            });
    let detail = if !pack.published {
        "Not trained yet.".to_string()
    } else if downloaded {
        if crate::builtin_vlm::service().running() {
            "Running on this PC.".to_string()
        } else {
            "On this PC.".to_string()
        }
    } else if !available {
        "Not available yet: no pinned source to download it from.".to_string()
    } else {
        format!(
            "Not downloaded yet ({:.1} GB).",
            missing_bytes as f64 / (1u64 << 30) as f64
        )
    };
    // The Spotter's pack says which of its two sizes is in use.
    let size =
        SizedModel::for_best_weights(pack.weights).map(|model| models::current_size(model).word());
    json!({
        "id": format!("pack:{}", pack.id), "name": pack.name, "file": weights,
        "ready": downloaded, "downloaded": downloaded, "optional": true,
        "available": available, "detail": detail,
        "assets": [weights, mmproj], "bytes": missing_bytes, "total_bytes": total_bytes,
        // The fields a pack card needs; none of them is a file name in the
        // primary view.
        "pack": pack.id, "reads": pack.reads, "presets": pack.presets.iter().filter(|preset| conrod_core::capabilities::preset_enabled(**preset, settings)).map(|p| p.name()).collect::<Vec<_>>(),
        "licence": pack.licence, "source": pack.source, "version": pack.version,
        "published": pack.published, "vramBytes": models::pack_vram(pack),
        "size": size,
        "progressId": format!("pack:{}", pack.id),
        "isStock": pack.is_stock(),
    })
}

/// Every published reader pack a photographer may choose. The stock model is
/// deliberately absent: it is the safety net, not a reader.
pub fn pack_rows(settings: &Settings) -> Value {
    Value::Array(
        packs::PACKS
            .iter()
            .filter(|pack| pack.published && !pack.is_stock())
            .map(|pack| pack_row(pack, settings))
            .collect(),
    )
}

/// Every reader pack in the table, published or not, for the Settings list.
/// Unpublished entries carry `published: false` and the "Not trained yet"
/// detail, so the card can show them without offering a download. The stock
/// model stays out: it is the fallback, not a reader.
pub fn pack_catalogue(settings: &Settings) -> Value {
    Value::Array(
        packs::PACKS
            .iter()
            .filter(|pack| !pack.is_stock())
            .map(|pack| pack_row(pack, settings))
            .collect(),
    )
}

/// The opt-in quality model: honest about its placeholder pin (not available).
pub fn quality_row() -> Value {
    let manifest = assets::manifest();
    let available = manifest
        .iter()
        .find(|a| a.id() == models::QUALITY)
        .is_some_and(|a| a.pinned());
    let downloaded = models::find(models::QUALITY).is_some();
    json!({
        "id": "quality", "name": "Quality", "file": models::QUALITY,
        "ready": downloaded, "downloaded": downloaded, "optional": true,
        "available": available,
        "detail": if available { "Opt-in sharpness tiebreak" } else { "Not available yet: no pinned source to download it from." },
    })
}

/// The opt-in experimental Dealership Shot Tagger model pair.
pub fn dealer_tagger_row() -> Value {
    let manifest = assets::manifest();
    let available = DEALER_TAGGER.iter().all(|id| {
        manifest
            .iter()
            .find(|a| a.id() == *id)
            .is_some_and(Asset::pinned)
    });
    let downloaded = models::dealer_tagger_pair().is_some();
    let (missing_bytes, total_bytes) =
        DEALER_TAGGER
            .iter()
            .fold((0u64, 0u64), |(missing, total), id| {
                match manifest.iter().find(|a| a.id() == *id) {
                    Some(a) if !present(a) => (missing + a.size, total + a.size),
                    Some(a) => (missing, total + a.size),
                    None => (missing, total),
                }
            });
    let detail = if downloaded {
        "Experimental · On this PC (assist-prefill for dealership stock).".to_string()
    } else if !available {
        "Experimental · Not available yet: no pinned source to download it from.".to_string()
    } else {
        format!(
            "Experimental · Optional download ({:.0} MB) for dealership angle prefill.",
            missing_bytes as f64 / (1u64 << 20) as f64
        )
    };
    json!({
        "id": "dealer-tagger",
        "name": "Dealership shot tagger (Experimental)",
        "file": models::DEALER_TAGGER_MODEL,
        "ready": downloaded,
        "downloaded": downloaded,
        "optional": true,
        "experimental": true,
        "available": available,
        "assets": DEALER_TAGGER,
        "bytes": missing_bytes,
        "total_bytes": total_bytes,
        "detail": detail,
    })
}

/// Install whichever of `ids` is missing, one task for each model, and say what
/// failed. An asset with no pinned source is skipped with a plain note, never
/// fetched.
pub fn ensure(hub: &TaskHub, stop: &AtomicBool, ids: &[&str]) -> Result<(), String> {
    ensure_from(hub, stop, ids, &assets::manifest())
}

/// [`ensure`] against a given manifest (tests pin small local assets).
pub fn ensure_from(
    hub: &TaskHub,
    stop: &AtomicBool,
    ids: &[&str],
    manifest: &[Asset],
) -> Result<(), String> {
    ensure_rows(hub, stop, ids, manifest, None)
}

/// One download as the status area names it: a model's files, installed one
/// after another under one name and one progress figure.
struct Group<'a> {
    name: &'a str,
    assets: Vec<&'a Asset>,
}

/// The assets behind `ids`, each once, gathered by the name a person sees. A
/// model in two files (Plates, Text, Roundel) is one group, in the place its
/// first file has in `ids`.
fn groups<'a>(ids: &[&'a str], manifest: &'a [Asset]) -> Vec<Group<'a>> {
    let mut out: Vec<Group<'a>> = Vec::new();
    for id in ids {
        let Some(asset) = manifest.iter().find(|a| a.id() == *id) else {
            continue;
        };
        let name = name_of(id);
        match out.iter_mut().find(|group| group.name == name) {
            Some(group) if group.assets.iter().any(|a| a.id() == asset.id()) => {}
            Some(group) => group.assets.push(asset),
            None => out.push(Group {
                name,
                assets: vec![asset],
            }),
        }
    }
    out
}

/// How many models `assets` are to a person: a pair of files counts once.
pub(crate) fn model_count(assets: &[&Asset]) -> usize {
    assets
        .iter()
        .map(|asset| name_of(asset.id()))
        .collect::<HashSet<_>>()
        .len()
}

/// The files being fetched right now, by where they land, and the bell rung
/// when one run is through with its own.
fn fetching() -> &'static (Mutex<HashSet<PathBuf>>, Condvar) {
    static FETCHING: OnceLock<(Mutex<HashSet<PathBuf>>, Condvar)> = OnceLock::new();
    FETCHING.get_or_init(Default::default)
}

/// The right to fetch some files, held by one run at a time. Letting go of it,
/// however the run ends, lets the next one in.
pub(crate) struct Claim(Vec<PathBuf>);

impl Drop for Claim {
    fn drop(&mut self) {
        let (files, bell) = fetching();
        let mut files = lock(files);
        for file in &self.0 {
            files.remove(file);
        }
        bell.notify_all();
    }
}

/// Wait until no other run fetches any of `assets`, then claim them all. A scan
/// started while the launch download runs waits here instead of writing the
/// same part file beside it. Afterwards the caller looks at the disk again: the
/// other run left the files there, or it stopped or failed and they are this
/// run's to fetch. `stop` ends the wait.
pub(crate) fn claim(assets: &[&Asset], stop: &AtomicBool) -> Result<Claim, String> {
    let wanted: Vec<PathBuf> = assets
        .iter()
        .map(|asset| asset.folder().join(&asset.name))
        .collect();
    let (files, bell) = fetching();
    let mut files = lock(files);
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err("stopped".into());
        }
        if !wanted.iter().any(|file| files.contains(file)) {
            files.extend(wanted.iter().cloned());
            return Ok(Claim(wanted));
        }
        // Stop is a plain flag that rings no bell, so look at it now and then.
        files = bell
            .wait_timeout(files, Duration::from_millis(100))
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
}

/// Install `ids` and report every byte against one row id (a pack job), or
/// against each model's own row. `row` carries the whole job's total bytes, so
/// a two-file pack ticks once instead of restarting at the second file. The
/// status area gets one task for each model, however many files it has.
fn ensure_rows(
    hub: &TaskHub,
    stop: &AtomicBool,
    ids: &[&str],
    manifest: &[Asset],
    row: Option<(&str, u64)>,
) -> Result<(), String> {
    let mut failures = Vec::new();
    let mut offset = 0u64;
    for group in groups(ids, manifest) {
        let mut wanted = Vec::with_capacity(group.assets.len());
        for asset in group.assets {
            if present(asset) {
                offset = offset.saturating_add(asset.size);
            } else if !asset.pinned() {
                hub.note(format!(
                    "{} is not available yet: no pinned source to download it from.",
                    asset.name
                ));
                offset = offset.saturating_add(asset.size);
            } else {
                wanted.push(asset);
            }
        }
        if wanted.is_empty() {
            continue;
        }
        // One run at a time for a model's files. A run that waited starts no
        // task of its own unless something is still missing.
        let _claim = claim(&wanted, stop)?;
        wanted.retain(|asset| {
            let here = present(asset);
            if here {
                offset = offset.saturating_add(asset.size);
            }
            !here
        });
        let Some(first) = wanted.first() else {
            continue;
        };
        let row_id = row
            .map(|(id, _)| id.to_string())
            .unwrap_or_else(|| row_id_for(first.id()));
        let all: u64 = wanted.iter().map(|asset| asset.size).sum();
        let task = hub.start(format!("Installing {}", group.name), 100);
        let mut before = 0u64;
        let mut left = wanted.len();
        let mut failed = Vec::new();
        for asset in wanted {
            let mut report = |done: u64, _: u64| {
                let done = before.saturating_add(done.min(asset.size));
                task.progress(done.saturating_mul(100) / all.max(1), 100);
                match row {
                    Some((_, job)) => progress_note(&row_id, offset.saturating_add(done), job),
                    None => progress_note(&row_id, done, all),
                }
            };
            match assets::install(asset, &asset.folder(), stop, &mut report) {
                // The update check compares against this verified hash.
                Ok(_) => crate::updates::record_install(asset),
                Err(e) => {
                    if !OPTIONAL.contains(&asset.id()) {
                        failures.push(e.clone());
                    }
                    failed.push(e);
                }
            }
            before = before.saturating_add(asset.size);
            left -= 1;
            if stop.load(Ordering::Relaxed) {
                break;
            }
        }
        if !failed.is_empty() {
            let reason = failed.join("; ");
            progress_error(&row_id, &reason);
            task.fail(reason);
        } else if left > 0 {
            task.fail("stopped");
        } else {
            task.finish();
        }
        offset = offset.saturating_add(before);
        if stop.load(Ordering::Relaxed) {
            return Err("stopped".into());
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

/// The total bytes of a job, for a per-pack progress bar.
fn job_total(ids: &[String], manifest: &[Asset]) -> u64 {
    ids.iter()
        .filter_map(|id| manifest.iter().find(|a| a.id() == id))
        .map(|asset| asset.size)
        .sum()
}

/// Every asset the manifest lists, for "install what is missing", minus the opt-in ones
/// (`optional` in the manifest: the multi-GB decision model installs from its own Settings card).
/// The unified vehicle pair and the experimental Dealership Shot Tagger are the
/// exceptions: both are enabled by default, so Settings' "Install what is
/// missing" and start-up fetch them even if the manifest marks them optional.
/// Unpinned, they simply are not fetched.
pub fn everything() -> Vec<String> {
    assets::manifest()
        .iter()
        .filter(|a| {
            !a.optional || CLASSIFIER_UNIFIED.contains(&a.id()) || DEALER_TAGGER.contains(&a.id())
        })
        .map(|a| a.id().to_string())
        .filter(|id| !QUALITY.contains(&id.as_str()))
        .collect()
}

/// The Setup card's button: install all that is missing in the background.
pub fn install_missing(d: &Arc<Desktop>) -> Result<Value, String> {
    install_ids(d, everything())
}

/// One queued install: the files, the row progress is reported against (a
/// `pack:<id>` when the install came from the Reader packs card), and the app
/// it runs in.
struct PackJob {
    ids: Vec<String>,
    row: Option<String>,
    desktop: Arc<Desktop>,
}

#[derive(Default)]
struct InstallQueue {
    waiting: VecDeque<PackJob>,
    active_ids: HashSet<String>,
    active: bool,
}

fn queue_sync() -> &'static (Mutex<InstallQueue>, Condvar) {
    static QUEUE: OnceLock<(Mutex<InstallQueue>, Condvar)> = OnceLock::new();
    QUEUE.get_or_init(|| (Mutex::new(InstallQueue::default()), Condvar::new()))
}

fn queue_cell() -> &'static Mutex<InstallQueue> {
    &queue_sync().0
}

/// If a background `setup` download is already running or queued for any of
/// `ids`, wait cleanly until those assets finish downloading (or leave the
/// queue / fail, or `stop` is set). Returns immediately when nothing is
/// downloading — never initiates a network fetch and never hangs offline/tests.
pub(crate) fn wait_if_downloading(ids: &[&str], stop: &AtomicBool) {
    let manifest = assets::manifest();
    let targets: Vec<&Asset> = ids
        .iter()
        .filter_map(|id| manifest.iter().find(|a| a.id() == *id))
        .collect();
    if targets.is_empty() || targets.iter().all(|a| present(a)) {
        return;
    }
    let paths: Vec<PathBuf> = targets.iter().map(|a| a.folder().join(&a.name)).collect();
    let is_queued = |queue: &InstallQueue| {
        ids.iter().any(|id| {
            queue.active_ids.contains(*id)
                || queue
                    .waiting
                    .iter()
                    .any(|job| job.ids.iter().any(|queued| queued == id))
        })
    };
    let is_fetching = || {
        let files = lock(&fetching().0);
        paths.iter().any(|p| files.contains(p))
    };
    let (queue_lock, bell) = queue_sync();
    let mut queue = lock(queue_lock);
    while !stop.load(Ordering::Relaxed)
        && !targets.iter().all(|a| present(a))
        && (is_queued(&queue) || is_fetching())
    {
        queue = bell
            .wait_timeout(queue, Duration::from_millis(100))
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
}

/// The jobs waiting their turn, as the card's row ids ("pack:vehicles"). The
/// active job is not in here; `install_progress` reports it.
pub fn queue() -> Vec<String> {
    lock(queue_cell())
        .waiting
        .iter()
        .filter_map(|job| {
            job.row
                .clone()
                .or_else(|| job.ids.first().map(|id| row_id_for(id)))
        })
        .collect()
}

/// Drop a job that has not started yet. An active download cannot be stopped.
pub fn dequeue(row: &str) -> bool {
    let mut queue = lock(queue_cell());
    let before = queue.waiting.len();
    queue.waiting.retain(|job| job.row.as_deref() != Some(row));
    queue.waiting.len() != before
}

/// Expand the ids a row asks for into manifest ids, and name the progress row.
/// `pack:vehicles` becomes its two files; a download of either built-in pair
/// also ensures the bundled llama.cpp runtime is present.
fn expand_ids(ids: Vec<String>) -> (Vec<String>, Option<String>) {
    let mut files = Vec::with_capacity(ids.len() + 1);
    let mut row = None;
    let mut decider = false;
    for id in ids {
        // One size of a built-in model: exactly its two files (a file the
        // other size already put on disk is skipped by the install).
        if let Some((model, size)) = crate::sizes::parse_row_id(&id) {
            files.extend(model.variant(size).files().iter().map(|f| f.to_string()));
            decider |= model == SizedModel::Decider;
            if row.is_none() {
                row = Some(id);
            }
            continue;
        }
        if let Some(rest) = id.strip_prefix("pack:") {
            if let Some(pack) = packs::pack_for_id(rest) {
                files.extend(pack_assets(pack).iter().map(|id| id.to_string()));
                if row.is_none() {
                    row = Some(format!("pack:{}", pack.id));
                }
                continue;
            }
        }
        files.push(id);
    }
    let builtin = files.iter().any(|id| {
        VISION.contains(&id.as_str())
            || SPOTTER.contains(&id.as_str())
            || packs::PACKS
                .iter()
                .any(|pack| pack.weights == id.as_str() || pack.mmproj == id.as_str())
    });
    let runtime_missing = (builtin && models::vision_server().is_none())
        || (decider && models::decider_runtime().is_none());
    if runtime_missing && !files.iter().any(|id| id == models::DECIDER_RUNTIME) {
        files.push(models::DECIDER_RUNTIME.to_string());
    }
    // One install per file: a pack id and a file id can name the same asset.
    let mut seen = HashSet::new();
    files.retain(|id| seen.insert(id.clone()));
    (files, row)
}

/// Install exactly the named assets in the background (the card's per-model
/// Download), or everything missing when `ids` is empty. Downloads are serial:
/// a second press queues and starts when the active one lands.
pub fn install_ids(d: &Arc<Desktop>, ids: Vec<String>) -> Result<Value, String> {
    let ids = if ids.is_empty() { everything() } else { ids };
    let (ids, row) = expand_ids(ids);
    if ids.is_empty() {
        return Err("Nothing to install".into());
    }
    let job = PackJob {
        ids,
        row,
        desktop: d.clone(),
    };
    let (queued, start) = {
        let mut queue = lock(queue_cell());
        let queued = queue.active;
        queue.waiting.push_back(job);
        if !queued {
            queue.active = true;
        }
        (queued, !queued)
    };
    if start {
        // One operation key for the whole drain: the card's busy state.
        let mut ops = lock(&d.operations);
        ops.entry("Installing models".to_string())
            .or_insert_with(|| Arc::new(AtomicBool::new(false)));
    }
    if start {
        std::thread::spawn(drain);
    }
    Ok(json!({"operation": "Installing models", "queued": queued}))
}

/// Run queued jobs one at a time until the queue is empty. A failure marks that
/// job and the next one still starts. A stop request clears what is waiting.
fn drain() {
    let mut desktop: Option<Arc<Desktop>> = None;
    loop {
        let job = {
            let (queue_lock, bell) = queue_sync();
            let mut queue = lock(queue_lock);
            match queue.waiting.pop_front() {
                Some(job) => {
                    queue.active_ids = job.ids.iter().cloned().collect();
                    job
                }
                None => {
                    queue.active_ids.clear();
                    queue.active = false;
                    bell.notify_all();
                    break;
                }
            }
        };
        let flag = {
            let ops = lock(&job.desktop.operations);
            ops.get("Installing models").cloned()
        }
        .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        desktop = Some(job.desktop.clone());
        let manifest = assets::manifest();
        let total = job_total(&job.ids, &manifest);
        let row = job
            .row
            .clone()
            .unwrap_or_else(|| row_id_for(job.ids.first().map(String::as_str).unwrap_or("")));
        // A new job clears the previous failure so the card never reads a stale
        // reason as this job's outcome.
        progress_begin(&row, total);
        let ids: Vec<&str> = job.ids.iter().map(String::as_str).collect();
        match ensure_rows(
            &job.desktop.hub,
            &flag,
            &ids,
            &manifest,
            Some((row.as_str(), total)),
        ) {
            Ok(()) => progress_done(),
            Err(e) if e == "stopped" => progress_done(),
            // A failure keeps its plain reason in the tracker for the card.
            Err(_) => {}
        }
        let (queue_lock, bell) = queue_sync();
        let mut queue = lock(queue_lock);
        queue.active_ids.clear();
        if flag.load(Ordering::Relaxed) {
            queue.waiting.clear();
        }
        bell.notify_all();
    }
    if let Some(desktop) = desktop {
        lock(&desktop.operations).remove("Installing models");
    }
}

/// Remove one reader pack from this PC. Refused while the settings override or
/// the resolved default names it; otherwise deletes exactly its two files and
/// their parts. The stock pair, the runtime, prompts and settings are untouched.
pub fn remove_pack(d: &Arc<Desktop>, pack: &VisionPack) -> Result<Value, String> {
    let settings = lock(&d.settings).clone();
    remove_pack_with(&settings, pack, || crate::builtin_vlm::service().unload())
}

fn remove_pack_with(
    settings: &conrod_core::settings::Settings,
    pack: &VisionPack,
    release: impl FnOnce(),
) -> Result<Value, String> {
    if pack.is_stock() {
        return Err("The built-in general model cannot be removed.".into());
    }
    let word = settings.vlm_pack.trim();
    let chosen = !word.is_empty()
        && !word.eq_ignore_ascii_case(packs::PACK_AUTO)
        && packs::pack_for_id(word).is_some_and(|chosen| chosen.id == pack.id);
    let is_default = packs::default_for(settings).id == pack.id;
    if chosen || is_default {
        return Err(format!(
            "The {} reader is in use. Choose another reader or finish the run before removing it.",
            pack.name
        ));
    }
    release();
    let manifest = assets::manifest();
    let mut removed = Vec::new();
    // Both sizes of the Spotter: removing the reader removes all of it.
    let files = pack_files_all(pack);
    for id in files.iter().copied() {
        match manifest.iter().find(|asset| asset.id() == id) {
            Some(asset) => assets::remove_asset(asset)?,
            None => remove_loose_model(id),
        }
        removed.push(id);
    }
    // A newer build an update installed under another name goes too.
    crate::updates::forget_pack_files(&files);
    if let Some(model) = SizedModel::for_best_weights(pack.weights) {
        let roles: Vec<&str> = model
            .variants()
            .iter()
            .flat_map(|variant| [variant.weights_role, variant.mmproj_role])
            .collect();
        crate::updates::forget_roles(&roles);
    }
    Ok(json!({"pack": pack.id, "removed": removed}))
}

/// A model file the manifest does not list (an unpublished pack): delete the
/// data-root copy and any part beside it, never anywhere else.
fn remove_loose_model(id: &str) {
    let dir = conrod_core::settings::data_root().join("models");
    let _ = std::fs::remove_file(dir.join(id));
    let _ = std::fs::remove_file(dir.join(format!("{id}.part")));
}

#[cfg(test)]
mod tests {
    use super::*;
    use conrod_io::assets::Asset;
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};
    use std::net::TcpListener;

    // These tests move `CONROD_HOME` / `CONROD_ASSETS_URL`, which every album
    // test reads ambiently (`~/.conrod` models). They must NOT run inside the
    // parallel suite: the gate runs them in their own serial pass
    // (`cargo test -p conrod-engine --lib setup::tests -- --test-threads=1`,
    // the main pass skips `setup::tests`). HOME_LOCK serialises them against
    // the decider row test, which moves the same variables.
    use crate::testkit::PinBestSize;
    use crate::HOME_LOCK;

    struct Home {
        dir: std::path::PathBuf,
        old_home: Option<std::ffi::OsString>,
        old_mirror: Option<std::ffi::OsString>,
    }

    impl Home {
        fn new(tag: &str) -> Home {
            let dir =
                std::env::temp_dir().join(format!("conrod-setup-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("models")).unwrap();
            let old_home = std::env::var_os("CONROD_HOME");
            let old_mirror = std::env::var_os("CONROD_ASSETS_URL");
            std::env::set_var("CONROD_HOME", &dir);
            Home {
                dir,
                old_home,
                old_mirror,
            }
        }
        fn mirror(&self, base: &str) {
            std::env::set_var("CONROD_ASSETS_URL", base);
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            match self.old_home.take() {
                Some(v) => std::env::set_var("CONROD_HOME", v),
                None => std::env::remove_var("CONROD_HOME"),
            }
            match self.old_mirror.take() {
                Some(v) => std::env::set_var("CONROD_ASSETS_URL", v),
                None => std::env::remove_var("CONROD_ASSETS_URL"),
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// A tiny HTTP server: answers each request from `routes` (path -> body) or 404.
    fn serve(routes: Vec<(&'static str, Vec<u8>)>, requests: usize) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for _ in 0..requests {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0u8; 2048];
                let n = stream.read(&mut request).unwrap_or(0);
                let path = String::from_utf8_lossy(&request[..n])
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/")
                    .to_string();
                let reply = match routes.iter().find(|(p, _)| *p == path) {
                    Some((_, body)) => {
                        let mut r = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        )
                        .into_bytes();
                        r.extend_from_slice(body);
                        r
                    }
                    None => {
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_vec()
                    }
                };
                let _ = stream.write_all(&reply);
            }
        });
        base
    }

    fn asset(name: &str, body: &[u8]) -> Asset {
        Asset {
            name: name.into(),
            dest: "models".into(),
            extract: false,
            sha256: format!("{:x}", Sha256::digest(body)),
            size: body.len() as u64,
            sources: vec![],
            strip: 0,
            os: None,
            pack: None,
            optional: false,
        }
    }

    #[test]
    fn the_decision_model_is_opt_in_and_never_part_of_install_everything() {
        let manifest = assets::manifest();
        // Weights, vision projector, and the llama.cpp runtime.
        let decider: Vec<_> = manifest
            .iter()
            .filter(|a| {
                [
                    models::DECIDER_2B,
                    models::DECIDER_2B_MMPROJ,
                    models::DECIDER_RUNTIME,
                ]
                .contains(&a.id())
            })
            .collect();
        assert_eq!(decider.len(), 3, "{decider:?}");
        assert!(decider.iter().all(|a| a.optional));
        // The two Conrod Decider files are pinned, with their own projector. They are
        // hosted on Hugging Face, public under Apache-2.0.
        let student: Vec<_> = decider
            .iter()
            .filter(|a| [models::DECIDER_2B, models::DECIDER_2B_MMPROJ].contains(&a.id()))
            .collect();
        assert_eq!(student.len(), 2, "{student:?}");
        assert!(student.iter().all(|a| a.sha256.len() == 64));
        assert!(student
            .iter()
            .any(|a| a.id() == models::DECIDER_2B && a.size == 2_165_040_512));
        assert!(student
            .iter()
            .any(|a| a.id() == models::DECIDER_2B_MMPROJ && a.size == 819_394_816));
        assert!(decider
            .iter()
            .any(|a| a.id() == models::DECIDER_RUNTIME && a.extract));
        // The built-in vision pair is opt-in too, and never fetched by default.
        let vision: Vec<_> = manifest
            .iter()
            .filter(|a| a.optional && VISION.contains(&a.id()))
            .collect();
        assert_eq!(vision.len(), 2, "{vision:?}");
        let everything = everything();
        for a in decider.iter().chain(vision.iter()) {
            assert!(
                !everything.iter().any(|id| id == a.id()),
                "{} would be fetched by default",
                a.id()
            );
        }
        // The big files have upstream sources to resume from (no release mirror hosts them).
        assert!(decider.iter().all(|a| !a.sources.is_empty()));
        assert!(vision.iter().all(|a| !a.sources.is_empty()));
        // The old detector stays pinned and installable on request, but a fresh
        // install only fetches the current one.
        assert!(manifest
            .iter()
            .any(|a| a.id() == "yolo11s-960.onnx" && a.optional));
        assert!(!everything.iter().any(|id| id == "yolo11s-960.onnx"));
    }

    #[test]
    fn only_the_requested_asset_installs_and_the_row_flips_after_verify() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let home = Home::new("only");
        let wanted = vec![7u8; 40_000];
        let other = vec![9u8; 40_000];
        let base = serve(
            vec![
                ("/wanted.onnx", wanted.clone()),
                ("/other.onnx", other.clone()),
            ],
            2,
        );
        home.mirror(&base);
        let manifest = vec![asset("wanted.onnx", &wanted), asset("other.onnx", &other)];
        let hub = TaskHub::new();
        let stop = AtomicBool::new(false);
        ensure_from(&hub, &stop, &["wanted.onnx"], &manifest).unwrap();
        assert!(home.dir.join("models/wanted.onnx").is_file());
        assert!(
            !home.dir.join("models/other.onnx").exists(),
            "installing one model must not fetch another"
        );
        assert!(present(&manifest[0]));
        assert!(!present(&manifest[1]));
        // The tracker reported the clicked row's real bytes; the background
        // wrapper (not `ensure` itself) clears it when the install ends.
        let p = install_progress().expect("progress for the clicked row");
        assert_eq!(p["id"], "wanted.onnx");
        assert_eq!(p["done"], 40_000);
        assert_eq!(p["total"], 40_000);
        assert_eq!(p["error"], Value::Null);
        progress_done();
        assert!(install_progress().is_none());
    }

    /// The pair's two manifest entries, pinned to small local bodies.
    fn roundel_pair(detector: &[u8], reader: &[u8]) -> Vec<Asset> {
        vec![
            asset(models::NUMBER_DETECTOR, detector),
            asset("between.onnx", b"between"),
            asset(models::NUMBER_READER, reader),
        ]
    }

    #[test]
    fn a_model_in_two_files_is_one_task_with_one_progress_figure() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let home = Home::new("pair");
        let (detector, reader) = (vec![3u8; 10_000], vec![4u8; 30_000]);
        let base = serve(
            vec![
                ("/number_det_v5.onnx", detector.clone()),
                ("/number_rec_v5.onnx", reader.clone()),
            ],
            2,
        );
        home.mirror(&base);
        let manifest = roundel_pair(&detector, &reader);
        let hub = TaskHub::new();
        let stop = AtomicBool::new(false);
        // A run can ask for a file twice; it is still fetched once.
        let ids = [ROUNDEL, ROUNDEL].concat();
        ensure_from(&hub, &stop, &ids, &manifest).unwrap();
        for id in ROUNDEL {
            assert!(home.dir.join("models").join(id).is_file(), "{id}");
        }
        let tasks = hub.snapshot();
        let labels: Vec<_> = tasks.iter().map(|task| task.label.as_str()).collect();
        assert_eq!(labels, ["Installing Roundel (race numbers)"]);
        assert_eq!(tasks[0].state, conrod_core::tasks::State::Done);
        assert_eq!((tasks[0].done, tasks[0].total), (100, 100));
        // The row counts both files: it does not start again at the second.
        let p = install_progress().expect("progress for the pair");
        assert_eq!(p["id"], "roundel");
        assert_eq!((&p["done"], &p["total"]), (&json!(40_000), &json!(40_000)));
        progress_done();
    }

    #[test]
    fn half_a_pair_on_disk_fetches_the_other_half_and_a_failure_names_the_model() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let home = Home::new("half-pair");
        let (detector, reader) = (vec![3u8; 10_000], vec![4u8; 30_000]);
        // The reader arrives damaged first, then whole.
        let bad = serve(vec![("/number_rec_v5.onnx", vec![9u8; 30_000])], 1);
        home.mirror(&bad);
        std::fs::write(
            home.dir.join("models").join(models::NUMBER_DETECTOR),
            &detector,
        )
        .unwrap();
        let manifest = roundel_pair(&detector, &reader);
        let hub = TaskHub::new();
        let stop = AtomicBool::new(false);
        let error = ensure_from(&hub, &stop, ROUNDEL, &manifest).unwrap_err();
        assert!(error.contains("does not match"), "{error}");
        let tasks = hub.snapshot();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].label, "Installing Roundel (race numbers)");
        assert_eq!(tasks[0].state, conrod_core::tasks::State::Failed);
        let good = serve(vec![("/number_rec_v5.onnx", reader.clone())], 1);
        home.mirror(&good);
        ensure_from(&hub, &stop, ROUNDEL, &manifest).unwrap();
        let p = install_progress().expect("progress for what was missing");
        assert_eq!((&p["done"], &p["total"]), (&json!(30_000), &json!(30_000)));
        progress_done();
    }

    /// A server that sends half of its first reply and holds the rest until the
    /// returned sender speaks. The nth request gets the nth reply, each on its
    /// own connection, and the counter says how many came.
    fn serve_held(
        replies: Vec<Vec<u8>>,
    ) -> (
        String,
        std::sync::mpsc::Sender<()>,
        Arc<std::sync::atomic::AtomicUsize>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (go, held) = std::sync::mpsc::channel();
        let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = count.clone();
        std::thread::spawn(move || {
            let mut held = Some(held);
            for body in replies {
                let (mut stream, _) = listener.accept().unwrap();
                seen.fetch_add(1, Ordering::SeqCst);
                let held = held.take();
                std::thread::spawn(move || {
                    let mut request = [0u8; 2048];
                    let _ = stream.read(&mut request);
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let (first, rest) = body.split_at(body.len() / 2);
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(first);
                    let _ = stream.flush();
                    if let Some(held) = held {
                        let _ = held.recv();
                    }
                    let _ = stream.write_all(rest);
                });
            }
        });
        (base, go, count)
    }

    /// The launch download and a scan, both after the same pair of files.
    struct Overlap {
        home: Home,
        manifest: Arc<Vec<Asset>>,
        hub: TaskHub,
        go: std::sync::mpsc::Sender<()>,
        requests: Arc<std::sync::atomic::AtomicUsize>,
    }

    type Run = std::thread::JoinHandle<Result<(), String>>;

    impl Overlap {
        fn new(tag: &str, replies: Vec<Vec<u8>>, detector: &[u8], reader: &[u8]) -> Overlap {
            let home = Home::new(tag);
            let (base, go, requests) = serve_held(replies);
            home.mirror(&base);
            Overlap {
                home,
                manifest: Arc::new(roundel_pair(detector, reader)),
                hub: TaskHub::new(),
                go,
                requests,
            }
        }
        fn run(&self) -> (Run, Arc<AtomicBool>) {
            let stop = Arc::new(AtomicBool::new(false));
            let (hub, flag) = (self.hub.clone(), stop.clone());
            let manifest = self.manifest.clone();
            let run =
                std::thread::spawn(move || ensure_from(&hub, &flag, ROUNDEL, manifest.as_slice()));
            (run, stop)
        }
        /// The launch run, held half way through the first file, and a scan's
        /// run that has had time to get in its way.
        fn both(&self) -> ((Run, Arc<AtomicBool>), (Run, Arc<AtomicBool>)) {
            let launch = self.run();
            let begun = std::time::Instant::now();
            while !self.hub.snapshot().iter().any(|task| task.done > 0) {
                assert!(begun.elapsed() < Duration::from_secs(20), "no download");
                std::thread::sleep(Duration::from_millis(5));
            }
            let scan = self.run();
            std::thread::sleep(Duration::from_millis(250));
            assert!(!scan.0.is_finished(), "the scan waits for the files");
            assert_eq!(self.asked(), 1, "the scan fetched a file twice");
            (launch, scan)
        }
        fn asked(&self) -> usize {
            self.requests.load(Ordering::SeqCst)
        }
        /// Both files are whole and nothing is left half written.
        fn assert_installed(&self, detector: &[u8], reader: &[u8]) {
            let dir = self.home.dir.join("models");
            for (id, body) in [
                (models::NUMBER_DETECTOR, detector),
                (models::NUMBER_READER, reader),
            ] {
                assert_eq!(std::fs::read(dir.join(id)).unwrap(), body, "{id}");
                assert!(!dir.join(format!("{id}.part")).exists(), "{id}");
            }
            let claimed = lock(&fetching().0)
                .iter()
                .any(|file| file.starts_with(&dir));
            assert!(!claimed, "a claim was left behind");
            progress_done();
        }
    }

    #[test]
    fn a_scan_started_during_the_launch_download_waits_for_it() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (det, rec) = (vec![3u8; 10_000], vec![4u8; 30_000]);
        // Enough replies for the scan to fetch both again, if it tried.
        let replies = [&det, &rec, &det, &rec].map(|body| body.to_vec()).to_vec();
        let both = Overlap::new("overlap", replies, &det, &rec);
        let ((launch, _), (scan, _)) = both.both();
        both.go.send(()).unwrap();
        launch.join().unwrap().unwrap();
        scan.join().unwrap().unwrap();
        assert_eq!(both.asked(), 2, "each file is fetched once");
        let tasks = both.hub.snapshot();
        assert_eq!(tasks.len(), 1, "one download on show: {tasks:?}");
        both.assert_installed(&det, &rec);
    }

    #[test]
    fn a_scan_fetches_the_files_itself_when_the_launch_download_is_stopped() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (det, rec) = (vec![3u8; 10_000], vec![4u8; 30_000]);
        let replies = [&det, &det, &rec].map(|body| body.to_vec()).to_vec();
        let both = Overlap::new("overlap-stop", replies, &det, &rec);
        let ((launch, stop), (scan, _)) = both.both();
        stop.store(true, Ordering::Relaxed);
        both.go.send(()).unwrap();
        assert_eq!(launch.join().unwrap().unwrap_err(), "stopped");
        scan.join().unwrap().unwrap();
        both.assert_installed(&det, &rec);
    }

    #[test]
    fn a_scan_fetches_the_files_itself_when_the_launch_download_fails() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (det, rec) = (vec![3u8; 10_000], vec![4u8; 30_000]);
        // The launch run gets a damaged detector, then a good reader.
        let replies = [&vec![9u8; 10_000], &rec, &det]
            .map(|body| body.to_vec())
            .to_vec();
        let both = Overlap::new("overlap-fail", replies, &det, &rec);
        let ((launch, _), (scan, _)) = both.both();
        both.go.send(()).unwrap();
        let error = launch.join().unwrap().unwrap_err();
        assert!(error.contains("does not match"), "{error}");
        scan.join().unwrap().unwrap();
        assert_eq!(both.asked(), 3, "only the damaged file is fetched again");
        both.assert_installed(&det, &rec);
    }

    #[test]
    fn a_waiting_scan_can_be_stopped_and_the_launch_download_goes_on() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (det, rec) = (vec![3u8; 10_000], vec![4u8; 30_000]);
        let replies = [&det, &rec].map(|body| body.to_vec()).to_vec();
        let both = Overlap::new("overlap-leave", replies, &det, &rec);
        let ((launch, _), (scan, stop)) = both.both();
        // The launch download is still held: the scan ends without it.
        stop.store(true, Ordering::Relaxed);
        assert_eq!(scan.join().unwrap().unwrap_err(), "stopped");
        assert!(!launch.is_finished());
        both.go.send(()).unwrap();
        launch.join().unwrap().unwrap();
        both.assert_installed(&det, &rec);
    }

    #[test]
    fn every_pair_the_app_installs_is_one_group_and_counts_as_one_model() {
        let manifest = assets::manifest();
        let everything = everything();
        let ids: Vec<&str> = everything.iter().map(String::as_str).collect();
        let groups = groups(&ids, &manifest);
        for (name, pair) in [
            ("Plates", IDENTIFY_PLATES),
            ("Text (OCR)", TEXT),
            ("Roundel (race numbers)", ROUNDEL),
            ("Dealership shot tagger (Experimental)", DEALER_TAGGER),
        ] {
            let found: Vec<_> = groups.iter().filter(|group| group.name == name).collect();
            assert_eq!(found.len(), 1, "{name} is listed once");
            let files: Vec<_> = found[0].assets.iter().map(|asset| asset.id()).collect();
            assert_eq!(files, pair, "{name}");
            assert_eq!(model_count(&found[0].assets), 1, "{name}");
        }
        let files: usize = groups.iter().map(|group| group.assets.len()).sum();
        assert_eq!(files, ids.len(), "nothing is dropped or fetched twice");
    }

    #[test]
    fn a_bad_hash_never_flips_the_row_and_keeps_the_reason() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let home = Home::new("badhash");
        let good = vec![1u8; 8_000];
        let base = serve(vec![("/m.onnx", vec![2u8; 8_000])], 1);
        home.mirror(&base);
        let manifest = vec![asset("m.onnx", &good)];
        let hub = TaskHub::new();
        let stop = AtomicBool::new(false);
        progress_begin("m.onnx", 8_000);
        let err = ensure_from(&hub, &stop, &["m.onnx"], &manifest).unwrap_err();
        assert!(err.contains("does not match"), "{err}");
        assert!(!home.dir.join("models/m.onnx").exists());
        assert!(!home.dir.join("models/m.onnx.part").exists());
        assert!(
            !present(&manifest[0]),
            "the row must not flip on a bad hash"
        );
        let p = install_progress().expect("failure kept for the card");
        assert_eq!(p["id"], "m.onnx");
        assert!(p["error"].as_str().unwrap().contains("does not match"));
        progress_done();
    }

    #[test]
    fn a_full_disk_is_refused_plainly_before_downloading() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let home = Home::new("full");
        let mut big = asset("big.gguf", b"x");
        big.size = 1 << 40; // a terabyte: no volume on this machine has it
        let hub = TaskHub::new();
        let stop = AtomicBool::new(false);
        progress_begin("big.gguf", big.size);
        let err = ensure_from(&hub, &stop, &["big.gguf"], &[big]).unwrap_err();
        assert!(err.contains("Not enough disk space"), "{err}");
        assert!(err.contains("Free some space"), "{err}");
        assert!(!home.dir.join("models/big.gguf.part").exists());
        let p = install_progress().expect("failure kept for the card");
        assert!(p["error"]
            .as_str()
            .unwrap()
            .contains("Not enough disk space"));
        progress_done();
    }

    #[test]
    fn an_unpinned_asset_is_skipped_with_a_plain_note() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let home = Home::new("unpinned");
        let mut placeholder = asset("nima.onnx", b"x");
        placeholder.sha256 = "0".repeat(64);
        placeholder.size = 1;
        let hub = TaskHub::new();
        let stop = AtomicBool::new(false);
        ensure_from(&hub, &stop, &["nima.onnx"], &[placeholder]).unwrap();
        assert!(!home.dir.join("models/nima.onnx").exists());
        assert!(
            hub.log().iter().any(|l| l.contains("not available yet")),
            "{:?}",
            hub.log()
        );
    }

    #[test]
    fn reader_pack_rows_and_progress_ids_use_the_pack_and_hide_stock() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let home = Home::new("pack-rows");
        let _best_size = PinBestSize::new();
        let rows = pack_rows(&Settings::default());
        let list = rows.as_array().unwrap();
        assert_eq!(list.len(), 1, "only the vehicles reader is published");
        let row = &list[0];
        assert_eq!(row["id"], "pack:vehicles");
        assert_eq!(row["name"], "Cars and bikes");
        assert_eq!(row["pack"], "vehicles");
        assert_eq!(
            row["presets"].as_array().unwrap().len(),
            13,
            "only the offered shoot types are listed"
        );
        assert_eq!(row["downloaded"], false);
        assert_eq!(row["available"], true);
        assert_eq!(row["vramBytes"], 35u64 * (1 << 30) / 10);
        // No stock row: it is the safety net, not a reader.
        assert!(list.iter().all(|row| row["pack"] != "stock"));
        std::fs::write(home.dir.join("models").join(models::SPOTTER), b"x").unwrap();
        assert_eq!(
            pack_rows(&Settings::default())[0]["downloaded"],
            false,
            "both files are needed"
        );
        std::fs::write(home.dir.join("models").join(models::SPOTTER_MMPROJ), b"x").unwrap();
        assert_eq!(pack_rows(&Settings::default())[0]["downloaded"], true);
        assert_eq!(pack_rows(&Settings::default())[0]["detail"], "On this PC.");
        // An unpublished pack lists nothing until an override re-enables one
        // of its types.
        let catalogue = pack_catalogue(&Settings::default());
        let people = catalogue
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["pack"] == "people")
            .unwrap();
        assert_eq!(people["presets"], json!([]));
        let mut weddings_on = Settings::default();
        weddings_on.preset_overrides.insert("wedding".into(), true);
        let catalogue = pack_catalogue(&weddings_on);
        let people = catalogue
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["pack"] == "people")
            .unwrap();
        assert_eq!(people["presets"], json!(["wedding"]));
        // Progress is keyed by the pack, and the stock pair keeps the old row.
        assert_eq!(row_id_for(models::SPOTTER), "pack:vehicles");
        assert_eq!(row_id_for(models::SPOTTER_MMPROJ), "pack:vehicles");
        assert_eq!(row_id_for("pack:vehicles"), "pack:vehicles");
        assert_eq!(row_id_for(models::VISION), "builtin-vision");
        assert_eq!(row_id_for(models::VISION_MMPROJ), "builtin-vision");
    }

    #[test]
    fn the_vision_and_quality_rows_tell_disk_truth_and_availability() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let home = Home::new("rows");
        let row = vision_row();
        assert_eq!(row["id"], "builtin-vision");
        assert_eq!(row["downloaded"], false);
        assert_eq!(row["available"], true, "the Qwen pair is pinned upstream");
        assert!(row["detail"]
            .as_str()
            .unwrap()
            .contains("Not downloaded yet"));
        // A Download fetches exactly the pair the server would load, with the
        // bytes still missing (the stock pair, since no spotter is on disk).
        assert_eq!(
            row["assets"],
            json!([models::VISION, models::VISION_MMPROJ])
        );
        assert_eq!(row["file"], models::VISION);
        assert!(row["bytes"].as_u64().unwrap() > 1_000_000);
        // Only one of the two files is NOT downloaded.
        std::fs::write(home.dir.join("models").join(models::VISION), b"x").unwrap();
        assert_eq!(vision_row()["downloaded"], false);
        std::fs::write(home.dir.join("models").join(models::VISION_MMPROJ), b"x").unwrap();
        let row = vision_row();
        assert_eq!(row["downloaded"], true);
        assert_eq!(row["ready"], true);
        // nima's placeholder pin reads as not available, never as a Download.
        let q = quality_row();
        assert_eq!(q["id"], "quality");
        assert_eq!(q["available"], false);
        assert_eq!(q["downloaded"], false);
        assert!(q["detail"].as_str().unwrap().contains("Not available yet"));
        // Dealer tagger is pinned, clearly labelled Experimental, and included in everything().
        let d = dealer_tagger_row();
        assert_eq!(d["id"], "dealer-tagger");
        assert_eq!(d["name"], "Dealership shot tagger (Experimental)");
        assert_eq!(d["optional"], true);
        assert_eq!(d["experimental"], true);
        assert_eq!(d["available"], true);
        assert_eq!(d["downloaded"], false);
        assert_eq!(d["assets"], json!(DEALER_TAGGER));
        let all = everything();
        for id in DEALER_TAGGER {
            assert!(
                all.contains(&(*id).to_string()),
                "{id} must be part of install-everything"
            );
        }
    }

    /// The one Setup row for the vehicle classifier: the unified pair, one
    /// task and one progress row, with the legacy pairs reporting there too.
    #[test]
    fn the_vehicle_classifier_is_one_grouped_unified_row() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _home = Home::new("unified-row");
        assert_eq!(
            CLASSIFIER_UNIFIED,
            &[models::VEHICLE_UNIFIED_TOWER, models::VEHICLE_UNIFIED_HEAD]
        );
        assert_eq!(group_id("Vehicle classifier"), "vehicle-classifier");
        for id in CLASSIFIER_UNIFIED {
            assert_eq!(row_id_for(id), "vehicle-classifier", "{id}");
            assert_eq!(name_of(id), "Vehicle classifier", "{id}");
        }
        // Legacy fallback files keep the unified row's name and progress id.
        for id in [
            models::VEHICLE_HEAD,
            models::VEHICLE_RACE_TOWER,
            models::VEHICLE_RACE_HEAD,
        ] {
            assert_eq!(row_id_for(id), "vehicle-classifier", "{id}");
            assert_eq!(name_of(id), "Vehicle classifier", "{id}");
        }
        let list = rows().as_array().unwrap().clone();
        let mine: Vec<_> = list
            .iter()
            .filter(|r| r["id"] == "vehicle-classifier")
            .collect();
        assert_eq!(mine.len(), 1, "one grouped row, not road plus motorsport");
        assert!(list.iter().all(|r| r["id"] != "vehicle-classifier-race"));
        assert_eq!(mine[0]["name"], "Vehicle classifier");
        assert_eq!(mine[0]["file"], models::VEHICLE_UNIFIED_TOWER);
        assert_eq!(
            mine[0]["assets"],
            json!([models::VEHICLE_UNIFIED_TOWER, models::VEHICLE_UNIFIED_HEAD])
        );
        // Settings' "Install what is missing" (via `everything`) fetches both
        // unified files once the manifest pins them, optional flag or not.
        for id in CLASSIFIER_UNIFIED {
            assert!(
                everything().iter().any(|have| have == id),
                "{id} must be part of install-everything"
            );
        }
    }

    #[test]
    fn the_vehicle_classifier_row_reads_unified_disk_truth_then_legacy_fallback() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let home = Home::new("unified-disk");
        let put = |name: &str| {
            std::fs::write(home.dir.join("models").join(name), b"x").unwrap();
        };
        let drop_file = |name: &str| {
            let _ = std::fs::remove_file(home.dir.join("models").join(name));
        };
        let row = || {
            rows()
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == "vehicle-classifier")
                .cloned()
                .unwrap_or(Value::Null)
        };
        // Availability is the manifest's word: true only once both unified
        // files are pinned, so no Download is offered that cannot work.
        let manifest = assets::manifest();
        let pinned = CLASSIFIER_UNIFIED.iter().all(|id| {
            manifest
                .iter()
                .find(|a| a.id() == *id)
                .is_some_and(|a| a.pinned())
        });
        assert_eq!(row()["available"], pinned);
        assert_eq!(row()["ready"], false, "nothing on disk yet");
        assert_eq!(row()["downloaded"], false);

        put(models::VEHICLE_UNIFIED_TOWER);
        assert_eq!(row()["ready"], false, "the tower alone is not the pair");
        put(models::VEHICLE_UNIFIED_HEAD);
        assert_eq!(row()["ready"], true);
        assert_eq!(row()["downloaded"], true);

        // Without the unified head a complete legacy pair still counts: that
        // is the pair a run loads, so the row must not claim it is missing.
        drop_file(models::VEHICLE_UNIFIED_HEAD);
        assert_eq!(row()["ready"], false, "unified tower alone, no legacy");
        put(models::VEHICLE_RACE_TOWER);
        put(models::VEHICLE_RACE_HEAD);
        assert_eq!(row()["ready"], true, "the motorsport legacy pair");
        drop_file(models::VEHICLE_RACE_TOWER);
        assert_eq!(row()["ready"], false, "a legacy head alone is not a pair");
        drop_file(models::VEHICLE_RACE_HEAD);
        put(models::SIMILARITY);
        put(models::VEHICLE_HEAD);
        assert_eq!(row()["ready"], true, "the road legacy pair");
        drop_file(models::VEHICLE_HEAD);
        assert_eq!(row()["ready"], false);
    }

    #[test]
    fn the_unified_pair_installs_as_one_task_under_the_classifier_row() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let home = Home::new("unified-pair");
        let (tower, head) = (vec![5u8; 12_000], vec![6u8; 3_000]);
        let path = |name: &str| -> &'static str { Box::leak(format!("/{name}").into_boxed_str()) };
        let routes: Vec<(&'static str, Vec<u8>)> = vec![
            (path(models::VEHICLE_UNIFIED_TOWER), tower.clone()),
            (path(models::VEHICLE_UNIFIED_HEAD), head.clone()),
        ];
        let base = serve(routes, 2);
        home.mirror(&base);
        let manifest = vec![
            asset(models::VEHICLE_UNIFIED_TOWER, &tower),
            asset("between.onnx", b"between"),
            asset(models::VEHICLE_UNIFIED_HEAD, &head),
        ];
        let hub = TaskHub::new();
        let stop = AtomicBool::new(false);
        // Asked for twice (tower requested by two stages): fetched once.
        let ids = [CLASSIFIER_UNIFIED, CLASSIFIER_UNIFIED].concat();
        ensure_from(&hub, &stop, &ids, &manifest).unwrap();
        for id in CLASSIFIER_UNIFIED {
            assert!(home.dir.join("models").join(id).is_file(), "{id}");
        }
        assert!(!home.dir.join("models/between.onnx").exists());
        let tasks = hub.snapshot();
        let labels: Vec<_> = tasks.iter().map(|task| task.label.as_str()).collect();
        assert_eq!(labels, ["Installing Vehicle classifier"]);
        assert_eq!(tasks[0].state, conrod_core::tasks::State::Done);
        let p = install_progress().expect("progress for the unified pair");
        assert_eq!(p["id"], "vehicle-classifier");
        assert_eq!((&p["done"], &p["total"]), (&json!(15_000), &json!(15_000)));
        progress_done();
    }

    #[test]
    fn the_roundel_row_is_pinned_downloadable_and_ready_only_with_both_files() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let home = Home::new("roundel-row");
        assert_eq!(group_id("Roundel (race numbers)"), "roundel");
        assert_eq!(ROUNDEL, &[models::NUMBER_DETECTOR, models::NUMBER_READER]);
        assert_eq!(row_id_for(models::NUMBER_DETECTOR), "roundel");
        assert_eq!(row_id_for(models::NUMBER_READER), "roundel");
        // Both files are pinned in the manifest with public sources, so a
        // Download can fetch them; neither is quietly optional.
        let manifest = assets::manifest();
        let expected = [
            (
                models::NUMBER_DETECTOR,
                "64757b464702cb7aa6d9171f61c8eb9c6c9292dd4437dd804906fc697d0c9470",
                10_873_323u64,
                "https://huggingface.co/kapsikkum/conrod-roundel/resolve/main/number_det_v5.onnx",
            ),
            (
                models::NUMBER_READER,
                "243088cfbb7a87bfca0bcbc436803b1feda763e391441ff3ab886feed7c95f27",
                24_213_392u64,
                "https://huggingface.co/kapsikkum/conrod-roundel/resolve/main/number_rec_v5.onnx",
            ),
        ];
        for (name, sha256, size, source) in expected {
            let asset = manifest.iter().find(|a| a.id() == name).expect(name);
            assert!(asset.pinned(), "{name} is not pinned");
            assert_eq!(asset.sha256, sha256, "{name}");
            assert_eq!(asset.size, size, "{name}");
            assert!(!asset.optional, "{name} is part of install-everything");
            assert_eq!(asset.sources, vec![source.to_string()], "{name}");
            assert!(
                everything().iter().any(|id| id == name),
                "{name} installs with everything"
            );
        }
        let row = |id: &str| {
            rows()
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == id)
                .cloned()
                .unwrap_or(Value::Null)
        };
        let roundel = row("roundel");
        assert_eq!(roundel["name"], "Roundel (race numbers)");
        assert_eq!(roundel["file"], models::NUMBER_DETECTOR);
        assert_eq!(roundel["available"], true, "both files have pinned sources");
        assert_eq!(roundel["ready"], false, "nothing on disk yet");
        assert_eq!(roundel["downloaded"], false);
        std::fs::write(home.dir.join("models").join(models::NUMBER_DETECTOR), b"x").unwrap();
        assert_eq!(
            row("roundel")["ready"],
            false,
            "the detector alone is not the pair"
        );
        std::fs::write(home.dir.join("models").join(models::NUMBER_READER), b"x").unwrap();
        assert_eq!(row("roundel")["ready"], true);
        assert_eq!(row("roundel")["downloaded"], true);
    }

    #[test]
    fn a_pack_id_expands_to_its_two_files_and_the_runtime_only_once() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _home = Home::new("expand");
        let _best_size = PinBestSize::new();
        let (ids, row) = expand_ids(vec!["pack:vehicles".into()]);
        assert_eq!(row.as_deref(), Some("pack:vehicles"));
        assert_eq!(ids[0], models::SPOTTER);
        assert_eq!(ids[1], models::SPOTTER_MMPROJ);
        assert_eq!(
            ids.iter()
                .filter(|id| id.as_str() == models::DECIDER_RUNTIME)
                .count(),
            1,
            "the runtime is added once"
        );
        // Asking for the files as well as the pack id does not duplicate anything.
        let (again, _) = expand_ids(vec![
            "pack:vehicles".into(),
            models::SPOTTER.into(),
            models::SPOTTER_MMPROJ.into(),
        ]);
        assert_eq!(
            again
                .iter()
                .filter(|id| id.as_str() == models::DECIDER_RUNTIME)
                .count(),
            1
        );
        assert_eq!(
            again
                .iter()
                .filter(|id| id.as_str() == models::SPOTTER)
                .count(),
            1,
            "an id named twice is only installed once"
        );
        // An unpublished pack still expands to its table pair.
        let (people, row) = expand_ids(vec!["pack:people".into()]);
        assert_eq!(row.as_deref(), Some("pack:people"));
        assert_eq!(
            people[0],
            conrod_core::packs::pack_for_id("people").unwrap().weights
        );
    }

    #[test]
    fn a_size_id_expands_to_that_sizes_files_and_reports_against_its_own_row() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _home = Home::new("expand-size");
        let (ids, row) = expand_ids(vec!["size:spotter:small".into()]);
        assert_eq!(row.as_deref(), Some("size:spotter:small"));
        assert_eq!(ids[0], models::SPOTTER_SMALL);
        assert_eq!(ids[1], models::SPOTTER_MMPROJ, "the shared projector");
        let (ids, row) = expand_ids(vec!["size:decider:small".into()]);
        assert_eq!(row.as_deref(), Some("size:decider:small"));
        assert_eq!(ids[0], models::DECIDER_SMALL);
        assert_eq!(ids[1], models::DECIDER_SMALL_MMPROJ);
        assert_eq!(row_id_for("size:decider:small"), "size:decider:small");
        assert_eq!(row_id_for(models::DECIDER_SMALL), "decider");
        assert_eq!(row_id_for(models::SPOTTER_SMALL), "pack:vehicles");
        // The new files are pinned, opt-in, and come from the public repos.
        let manifest = assets::manifest();
        for name in [
            models::SPOTTER_SMALL,
            models::DECIDER_SMALL,
            models::DECIDER_SMALL_MMPROJ,
        ] {
            let asset = manifest.iter().find(|a| a.id() == name).expect(name);
            assert!(asset.pinned() && asset.optional, "{name}");
            assert!(!everything().iter().any(|id| id == name), "{name}");
        }
        // The variant table's byte counts are the manifest's.
        for variant in model_size::all_variants() {
            for (name, bytes) in [
                (variant.weights, variant.weights_bytes),
                (variant.mmproj, variant.mmproj_bytes),
            ] {
                let asset = manifest.iter().find(|a| a.id() == name).expect(name);
                assert_eq!(asset.size, bytes, "{name}");
            }
        }
    }

    #[test]
    fn queued_jobs_wait_and_a_queued_one_can_be_dropped() {
        let lib = crate::testkit::Lib::new("install-queue");
        let job = |row: &str| PackJob {
            ids: vec!["not-a-real-file".into()],
            row: Some(row.into()),
            desktop: lib.d().clone(),
        };
        {
            let mut queue = lock(queue_cell());
            queue.waiting.clear();
            // Pretend a worker is already running so nothing starts here.
            queue.active = true;
            queue.waiting.push_back(job("pack:vehicles"));
            queue.waiting.push_back(job("pack:people"));
        }
        assert_eq!(
            queue(),
            vec!["pack:vehicles".to_string(), "pack:people".to_string()]
        );
        assert!(dequeue("pack:people"), "a waiting job can be dropped");
        assert_eq!(queue(), vec!["pack:vehicles".to_string()]);
        assert!(!dequeue("pack:people"), "it is gone");
        {
            let mut queue = lock(queue_cell());
            queue.waiting.clear();
            queue.active = false;
        }
    }

    #[test]
    fn removing_a_pack_deletes_its_pair_and_refuses_while_it_is_the_default() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let home = Home::new("remove-pack");
        let models_dir = home.dir.join("models");
        for name in [
            models::SPOTTER,
            models::SPOTTER_MMPROJ,
            models::SPOTTER_SMALL,
            models::VISION,
            models::VISION_MMPROJ,
        ] {
            std::fs::write(models_dir.join(name), b"x").unwrap();
        }
        std::fs::write(models_dir.join(format!("{}.part", models::SPOTTER)), b"x").unwrap();
        let vehicles = conrod_core::packs::pack_for_id("vehicles").unwrap();
        // With only the vehicles pair on disk it is the resolved default.
        let settings = conrod_core::settings::Settings::default();
        let err = remove_pack_with(&settings, vehicles, || {}).unwrap_err();
        assert!(err.contains("in use"), "{err}");
        assert!(models_dir.join(models::SPOTTER).is_file());

        // Choosing the stock model explicitly frees the vehicles reader.
        let settings = conrod_core::settings::Settings {
            vlm_pack: "stock".into(),
            ..conrod_core::settings::Settings::default()
        };
        let out = remove_pack_with(&settings, vehicles, || {}).unwrap();
        assert_eq!(out["pack"], "vehicles");
        assert!(!models_dir.join(models::SPOTTER).exists());
        assert!(!models_dir.join(models::SPOTTER_MMPROJ).exists());
        assert!(
            !models_dir.join(models::SPOTTER_SMALL).exists(),
            "both sizes go with the reader"
        );
        assert!(!models_dir
            .join(format!("{}.part", models::SPOTTER))
            .exists());
        // The stock pair and everything else are untouched.
        assert!(models_dir.join(models::VISION).is_file());
        assert!(models_dir.join(models::VISION_MMPROJ).is_file());
    }

    #[test]
    fn the_progress_tracker_keeps_bytes_and_the_last_failure() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        progress_begin("decider", 100);
        progress_note("decider", 40, 100);
        let p = install_progress().unwrap();
        assert_eq!(p["done"], 40);
        assert_eq!(p["total"], 100);
        assert_eq!(p["error"], Value::Null);
        progress_error("decider", "the download does not match its checksum");
        let p = install_progress().unwrap();
        assert_eq!(p["done"], 40, "a failure keeps how far it got");
        assert!(p["error"].as_str().unwrap().contains("checksum"));
        progress_begin("builtin-vision", 200);
        assert_eq!(install_progress().unwrap()["error"], Value::Null);
        progress_done();
        assert!(install_progress().is_none());
    }

    #[test]
    fn wait_if_downloading_returns_immediately_when_idle_and_waits_for_active_job() {
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _home = Home::new("wait-dl");
        let stop = AtomicBool::new(false);
        // Idle queue: returns immediately without blocking or touching network.
        let start = std::time::Instant::now();
        wait_if_downloading(DEALER_TAGGER, &stop);
        assert!(start.elapsed() < Duration::from_secs(1));

        // Active queue holding DEALER_TAGGER: waits until cleared.
        {
            let mut q = lock(queue_cell());
            q.active_ids.insert(models::DEALER_TAGGER_MODEL.to_string());
        }
        let waiter = std::thread::spawn(move || {
            let stop = AtomicBool::new(false);
            wait_if_downloading(DEALER_TAGGER, &stop);
        });
        std::thread::sleep(Duration::from_millis(60));
        assert!(
            !waiter.is_finished(),
            "must wait while active_ids holds asset"
        );
        {
            let (ql, bell) = queue_sync();
            lock(ql).active_ids.clear();
            bell.notify_all();
        }
        waiter.join().unwrap();
    }
}
