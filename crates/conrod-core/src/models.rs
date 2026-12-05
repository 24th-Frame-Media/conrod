//! Where the model files, ExifTool and the llama.cpp runtime live.
//!
//! One lookup for every reader, so a developer checkout, the owner's existing
//! `~/.conrod` and an installed release all resolve the same way.
//!
//! The llama.cpp runtime, ExifTool and the archive tool are looked for in this
//! order: the environment (`CONROD_RUNTIME_DIR`, `CONROD_EXIFTOOL`,
//! `CONROD_BSDTAR`); a bundled copy (`../lib/conrod` relative to the executable,
//! `/app/lib/conrod` in a Flatpak, `resources/` beside the executable); what the
//! app downloaded into `<data>/tools`; then `PATH` (ExifTool, `bsdtar`, `tar`).
//!
//! Models: `CONROD_MODELS_DIR`, the data directory's `models/` (what a user can
//! override or download), the bundled `models/` folders, then the on-disk caches
//! an earlier install may have left behind for the two plate models.

use crate::settings::data_root;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The car/person detector: YOLO26m at 960 px (dynamic input, `[1, 84, N]`
/// output). `yolo11s-960.onnx` stays pinned in the manifest as the fallback.
pub const DETECTOR: &str = "yolo26m-960.onnx";
pub const FACES: &str = "face_detection_yunet_2023mar.onnx";
/// OCEC eyes open/closed (PINTO0309, MIT), the large variant.
pub const EYES: &str = "ocec_l.onnx";
/// SFace face identity (OpenCV zoo, Apache-2.0).
pub const FACE_ID: &str = "face_recognition_sface_2021dec.onnx";
pub const SIMILARITY: &str = "dinov2-small-quantized.onnx";
pub const PLATE_DETECTOR: &str = "yolo-v9-t-640-license-plates-end2end.onnx";
pub const PLATE_READER: &str = "global_mobile_vit_v2_ocr.onnx";
/// The OCR pair is found by its detector; the recogniser sits beside it.
pub const OCR_DETECTOR: &str = "ch_PP-OCRv4_det_infer.onnx";
pub const OCR_RECOGNISER: &str = "ch_PP-OCRv4_rec_infer.onnx";
/// NIMA technical quality (idealo/image-quality-assessment, MobileNet, Apache-2.0).
/// Opt-in, not part of a fresh install's default set.
pub const QUALITY: &str = "nima-mobilenet-technical.onnx";
/// DINOv2-small image tower for the learned taste score (Apache-2.0). The
/// fp32 export the experiment measured, not the quantised similarity model.
pub const TASTE_TOWER: &str = "dinov2-small-tower.onnx";
/// The learned head beside it: weights, feature order and standardisation.
/// Absent means taste is off; `scripts/taste/train_head.py` writes it.
pub const TASTE_HEAD: &str = "taste-head.json";
/// The built-in vision model (Qwen3-VL-8B-Instruct, official GGUF, Apache-2.0):
/// the Q4_K_M weights the 2026-11-22/23 benchmarks picked, plus its F16 vision
/// projector. Opt-in (optional in scripts/assets.json), fetched resumably.
pub const VISION: &str = "Qwen3VL-8B-Instruct-Q4_K_M.gguf";
pub const VISION_MMPROJ: &str = "mmproj-Qwen3VL-8B-Instruct-F16.gguf";
/// conrod-spotter-2b-v4: the Qwen3-VL-2B fine-tune for cars, motorcycles,
/// trucks and buses (make, model, plates, race numbers, captions and action
/// tags). When both files are installed the built-in vision server runs it
/// instead of the stock 8B (see [`builtin_vision`]). Opt-in, public on Hugging
/// Face under Apache-2.0.
pub const SPOTTER: &str = "conrod-spotter-2b-v4-q8_0.gguf";
pub const SPOTTER_MMPROJ: &str = "mmproj-conrod-spotter-2b-v4-f16.gguf";
/// The decision model (Conrod Decider, a Qwen3-VL-2B fine-tune): Q8_0 weights
/// plus its own F16 vision projector. Opt-in (optional in scripts/assets.json).
pub const DECIDER_2B: &str = "conrod-decider-2b-v4-q8_0.gguf";
pub const DECIDER_2B_MMPROJ: &str = "mmproj-conrod-decider-2b-v4-f16.gguf";
/// The llama.cpp runtime asset (a folder id, unpacked under <data>/tools).
pub const DECIDER_RUNTIME: &str = "decider-runtime";
const OCR_DETECTOR_V3: &str = "ch_PP-OCRv3_det_infer.onnx";

/// The plate models' homes in the OCR libraries' on-disk caches, under
/// `~/.cache`.
const LIBRARY_CACHES: [(&str, &str); 2] = [
    (
        PLATE_DETECTOR,
        "open-image-models/yolo-v9-t-640-license-plate-end2end",
    ),
    (
        PLATE_READER,
        "fast-plate-ocr/global-plates-mobile-vit-v2-model",
    ),
];

/// `<folder of the executable>/resources`, where a release keeps its assets.
pub fn resources() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join("resources"))
}

fn user_home() -> PathBuf {
    PathBuf::from(
        std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .unwrap_or_default(),
    )
}

/// Folders a package bundles its runtime pieces in: `lib/conrod` of the
/// install prefix the executable is in, and the Flatpak's `/app/lib/conrod`.
fn bundled_dirs(exe_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = exe_dir {
        dirs.push(dir.join("..").join("lib").join("conrod"));
    }
    dirs.push(PathBuf::from("/app/lib/conrod"));
    dirs
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(Path::to_path_buf)
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Folders that may hold `name`, best first.
fn candidates(name: &str) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = env_path("CONROD_MODELS_DIR").into_iter().collect();
    dirs.push(data_root().join("models"));
    dirs.extend(resources().map(|r| r.join("models")));
    dirs.extend(
        bundled_dirs(exe_dir().as_deref())
            .into_iter()
            .map(|d| d.join("models")),
    );
    if let Some((_, cache)) = LIBRARY_CACHES.iter().find(|(n, _)| *n == name) {
        dirs.push(user_home().join(".cache").join(cache));
    }
    dirs
}

/// The full path of a model file, if it exists anywhere we look. A file a
/// model update replaced (see [`ROLES`]) resolves to its newer build when
/// the pointer file names one that is on disk.
pub fn find(name: &str) -> Option<PathBuf> {
    match role_of(name) {
        Some(_) => resolve(&read_pointer(&pointer_path()), name, find_exact),
        None => find_exact(name),
    }
}

fn find_exact(name: &str) -> Option<PathBuf> {
    candidates(name)
        .into_iter()
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// The model files an update may replace with a newer build under another
/// name: (role in the pointer file, compiled-in file name).
pub const ROLES: [(&str, &str); 4] = [
    ("spotter", SPOTTER),
    ("spotter-mmproj", SPOTTER_MMPROJ),
    ("decider", DECIDER_2B),
    ("decider-mmproj", DECIDER_2B_MMPROJ),
];

/// The role a compiled-in file name fills, if an update may replace it.
pub fn role_of(name: &str) -> Option<&'static str> {
    ROLES
        .iter()
        .find(|(_, file)| *file == name)
        .map(|(role, _)| *role)
}

/// `<data>/models/current.json`: which file each role uses after an update.
pub fn pointer_path() -> PathBuf {
    data_root().join("models").join("current.json")
}

/// The role -> file name map in the pointer file. A missing or unreadable
/// file, and any entry that is not a bare file name, count as absent: the
/// compiled-in names stand, so an install from before updates keeps working.
pub fn read_pointer(path: &Path) -> BTreeMap<String, String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    let value: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let Some(roles) = value["roles"].as_object() else {
        return BTreeMap::new();
    };
    roles
        .iter()
        .filter_map(|(role, file)| {
            let file = file.as_str()?;
            crate::model_updates::plain_file_name(file).then(|| (role.clone(), file.to_string()))
        })
        .collect()
}

/// Replace the pointer file in one rename, so a reader never sees half of it.
pub fn write_pointer(path: &Path, roles: &BTreeMap<String, String>) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = serde_json::to_string_pretty(&serde_json::json!({ "roles": roles }))?;
    let staged = path.with_extension("json.tmp");
    std::fs::write(&staged, text)?;
    std::fs::rename(&staged, path)
}

/// The pointer's choice for `name` when `locate` finds it, else `name` itself.
fn resolve(
    roles: &BTreeMap<String, String>,
    name: &str,
    locate: impl Fn(&str) -> Option<PathBuf>,
) -> Option<PathBuf> {
    let chosen = role_of(name).and_then(|role| roles.get(role));
    chosen
        .and_then(|file| locate(file.as_str()))
        .or_else(|| locate(name))
}

/// The file name a compiled-in model name stands for on this PC right now:
/// the pointer's newer build when it is on disk, else the name itself.
pub fn current_name(name: &str) -> String {
    find(name)
        .and_then(|path| path.file_name().map(|f| f.to_string_lossy().into_owned()))
        .unwrap_or_else(|| name.to_string())
}

/// The folder holding the OCR models (PP-OCRv4, else the older v3), which the
/// OCR engine wants as a directory.
pub fn ocr_dir() -> Option<PathBuf> {
    [OCR_DETECTOR, OCR_DETECTOR_V3]
        .into_iter()
        .find_map(|name| find(name).and_then(|p| p.parent().map(PathBuf::from)))
}

/// Where a model should be looked for or reported missing: its real path if it
/// exists, else the data directory's (which is where a user would put it).
pub fn expected(name: &str) -> PathBuf {
    find(name).unwrap_or_else(|| data_root().join("models").join(name))
}

#[cfg(windows)]
const EXIFTOOL_NAMES: [&str; 2] = ["exiftool.exe", "exiftool(-k).exe"];
#[cfg(not(windows))]
const EXIFTOOL_NAMES: [&str; 2] = ["exiftool", "exiftool(-k)"];

/// ExifTool this install carries or has fetched: `CONROD_EXIFTOOL` (a file),
/// a bundled copy, else `<data>/tools/exiftool` (else it is found on PATH).
pub fn exiftool() -> Option<PathBuf> {
    exiftool_in(
        env_path("CONROD_EXIFTOOL"),
        exe_dir().as_deref(),
        &data_root(),
    )
    .or_else(|| {
        // Arch's perl-image-exiftool installs here, which only login shells have on PATH.
        Some(PathBuf::from("/usr/bin/vendor_perl/exiftool")).filter(|p| p.is_file())
    })
}

fn exiftool_in(env: Option<PathBuf>, exe_dir: Option<&Path>, data: &Path) -> Option<PathBuf> {
    if let Some(file) = env.filter(|f| f.is_file()) {
        return Some(file);
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    for bundled in bundled_dirs(exe_dir) {
        dirs.push(bundled.join("exiftool"));
        dirs.push(bundled);
    }
    dirs.extend(exe_dir.map(|d| d.join("resources").join("exiftool")));
    dirs.push(data.join("tools").join("exiftool"));
    dirs.into_iter()
        .flat_map(|dir| EXIFTOOL_NAMES.map(|n| dir.join(n)))
        .find(|p| p.is_file())
}

/// The tool that unpacks downloaded archives: `CONROD_BSDTAR`, a bundled or
/// downloaded `bsdtar`, `bsdtar` on PATH, then GNU `tar` on PATH (which reads
/// the Linux `.tar.gz` assets, not zips).
pub fn archive_tool() -> Option<PathBuf> {
    archive_tool_in(
        env_path("CONROD_BSDTAR"),
        exe_dir().as_deref(),
        &data_root(),
        std::env::var_os("PATH"),
    )
}

fn archive_tool_in(
    env: Option<PathBuf>,
    exe_dir: Option<&Path>,
    data: &Path,
    path: Option<OsString>,
) -> Option<PathBuf> {
    if let Some(file) = env.filter(|f| f.is_file()) {
        return Some(file);
    }
    let mut dirs = bundled_dirs(exe_dir);
    dirs.push(data.join("tools"));
    let on_path: Vec<PathBuf> = path
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    ["bsdtar", "tar"].into_iter().find_map(|name| {
        // A bundled or downloaded copy only counts for bsdtar; `tar` is the system's.
        let own = (name == "bsdtar").then_some(&dirs);
        own.into_iter()
            .flatten()
            .chain(on_path.iter())
            .map(|d| d.join(name))
            .find(|p| p.is_file())
    })
}

/// The (weights, projector) pair a pack loads.
pub fn vision_pair(pack: &crate::packs::VisionPack) -> (&'static str, &'static str) {
    (pack.weights, pack.mmproj)
}

/// Whether both of a pack's files are on disk. A weights file without its
/// projector is not a reader and must never be selected.
pub fn pack_installed(pack: &crate::packs::VisionPack) -> bool {
    find(pack.weights).is_some() && find(pack.mmproj).is_some()
}

/// The (weights, projector) pair the built-in vision server loads when no pack
/// is resolved: the vehicles reader when both its files are installed, else the
/// stock Qwen3-VL-8B.
///
/// Migration shim for call sites with no album context. New code must resolve a
/// pack (see [`crate::packs`]) and call [`vision_pair`]; health, VRAM and
/// selection must never use this, or a portraits album is reserved and reported
/// as if the vehicles reader were reading it.
pub fn builtin_vision() -> (&'static str, &'static str) {
    let vehicles =
        crate::packs::pack_for_id("vehicles").expect("the vehicles pack is in the table");
    if pack_installed(vehicles) {
        vision_pair(vehicles)
    } else {
        vision_pair(crate::packs::pack_for_id("stock").expect("the stock pack is in the table"))
    }
}

// ── developer model overrides ────────────────────────────────────────────

/// A validated developer override for the built-in vision (spotter) slot.
/// Each field may be absent; an absent field keeps the hardcoded default.
/// `prompt` is the file's text, already read and checked.
#[derive(Debug, Clone, PartialEq)]
pub struct VlmOverride {
    pub model: Option<PathBuf>,
    pub mmproj: Option<PathBuf>,
    pub prompt: Option<String>,
    pub display_name: Option<String>,
}

impl VlmOverride {
    /// Whether any field differs from the default.
    pub fn is_empty(&self) -> bool {
        self.model.is_none()
            && self.mmproj.is_none()
            && self.prompt.is_none()
            && self.display_name.is_none()
    }
}

/// A validated developer override for the in-process decision model. Both
/// files are required: the model is useless without its vision projector.
#[derive(Debug, Clone, PartialEq)]
pub struct DeciderOverride {
    pub model: PathBuf,
    pub mmproj: PathBuf,
    pub display_name: Option<String>,
}

static VLM_OVERRIDE: std::sync::Mutex<Option<VlmOverride>> = std::sync::Mutex::new(None);

/// The override in force for this process. Set from settings by the engine
/// before the built-in server starts; the prompt builder reads it too.
pub fn vlm_override() -> Option<VlmOverride> {
    VLM_OVERRIDE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

pub fn set_vlm_override(over: Option<VlmOverride>) {
    *VLM_OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()) = over.filter(|o| !o.is_empty());
}

/// Resolve the VLM override from settings, then the environment. A setting
/// field that is present but unusable produces a warning and falls back to the
/// hardcoded default for that field (never to the environment).
pub fn resolve_vlm_override(
    settings: &crate::settings::Settings,
) -> (Option<VlmOverride>, Vec<String>) {
    resolve_vlm_override_with(|name| std::env::var_os(name), settings)
}

pub fn resolve_vlm_override_with(
    env: impl Fn(&str) -> Option<OsString>,
    settings: &crate::settings::Settings,
) -> (Option<VlmOverride>, Vec<String>) {
    let mut warnings = Vec::new();
    let model = pick_override_file(
        "VLM model",
        &settings.vlm_override_model,
        "CONROD_VLM_MODEL",
        &env,
        &mut warnings,
    );
    let mmproj = pick_override_file(
        "VLM mmproj",
        &settings.vlm_override_mmproj,
        "CONROD_VLM_MMPROJ",
        &env,
        &mut warnings,
    );
    let prompt = pick_override_prompt(
        &settings.vlm_override_prompt,
        "CONROD_VLM_PROMPT",
        &env,
        &mut warnings,
    );
    let display_name = pick_override_text(&settings.vlm_override_name, "CONROD_VLM_NAME", &env);
    let over = VlmOverride {
        model,
        mmproj,
        prompt,
        display_name,
    };
    if over.is_empty() {
        (None, warnings)
    } else {
        (Some(over), warnings)
    }
}

/// [`resolve_vlm_override`] for the decision model.
pub fn resolve_decider_override(
    settings: &crate::settings::Settings,
) -> (Option<DeciderOverride>, Vec<String>) {
    resolve_decider_override_with(|name| std::env::var_os(name), settings)
}

pub fn resolve_decider_override_with(
    env: impl Fn(&str) -> Option<OsString>,
    settings: &crate::settings::Settings,
) -> (Option<DeciderOverride>, Vec<String>) {
    let mut warnings = Vec::new();
    let model = pick_override_file(
        "decider model",
        &settings.decider_override_model,
        "CONROD_DECIDER_MODEL",
        &env,
        &mut warnings,
    );
    let mmproj = pick_override_file(
        "decider mmproj",
        &settings.decider_override_mmproj,
        "CONROD_DECIDER_MMPROJ",
        &env,
        &mut warnings,
    );
    match (model, mmproj) {
        (Some(model), Some(mmproj)) => {
            let display_name =
                pick_override_text(&settings.decider_override_name, "CONROD_DECIDER_NAME", &env);
            (
                Some(DeciderOverride {
                    model,
                    mmproj,
                    display_name,
                }),
                warnings,
            )
        }
        (Some(_), None) => {
            warnings.push(
                "Decider override: a mmproj path is required; using the default decision model."
                    .into(),
            );
            (None, warnings)
        }
        (None, Some(_)) => {
            warnings.push(
                "Decider override: a model path is required when mmproj is set; using the default."
                    .into(),
            );
            (None, warnings)
        }
        (None, None) => (None, warnings),
    }
}

fn pick_override_text(
    setting: &str,
    env_name: &str,
    env: &impl Fn(&str) -> Option<OsString>,
) -> Option<String> {
    let setting = setting.trim();
    if !setting.is_empty() {
        return Some(setting.to_string());
    }
    env(env_name)
        .filter(|v| !v.is_empty())
        .map(|v| v.to_string_lossy().trim().to_string())
        .filter(|v| !v.is_empty())
}

fn pick_override_file(
    what: &str,
    setting: &str,
    env_name: &str,
    env: &impl Fn(&str) -> Option<OsString>,
    warnings: &mut Vec<String>,
) -> Option<PathBuf> {
    let setting = setting.trim();
    let (value, source) = if !setting.is_empty() {
        (setting.to_string(), "setting")
    } else {
        let value = env(env_name).filter(|v| !v.is_empty())?;
        (value.to_string_lossy().trim().to_string(), "environment")
    };
    match locate_override(&value) {
        Some(path) => Some(path),
        None => {
            warnings.push(format!(
                "{what} override from {source} ({value}) is not a readable file; using the default."
            ));
            None
        }
    }
}

fn pick_override_prompt(
    setting: &str,
    env_name: &str,
    env: &impl Fn(&str) -> Option<OsString>,
    warnings: &mut Vec<String>,
) -> Option<String> {
    let text = pick_override_text(setting, env_name, env)?;
    match locate_override(&text) {
        Some(path) => match std::fs::read_to_string(&path) {
            Ok(prompt) if !prompt.trim().is_empty() => Some(prompt),
            Ok(_) => {
                warnings.push(format!(
                    "VLM prompt override {} is empty; using the built-in prompt.",
                    path.display()
                ));
                None
            }
            Err(error) => {
                warnings.push(format!(
                    "VLM prompt override {} is unreadable ({error}); using the built-in prompt.",
                    path.display()
                ));
                None
            }
        },
        None => {
            warnings.push(format!(
                "VLM prompt override ({text}) is not a readable file; using the built-in prompt."
            ));
            None
        }
    }
}

/// A path as given, else a model catalogue id resolved through the normal
/// model folders (`<data>/models`, bundled, downloaded).
fn locate_override(value: &str) -> Option<PathBuf> {
    let path = PathBuf::from(value);
    if path.is_file() {
        return Some(path);
    }
    find(value)
}

/// Where the llama.cpp runtime may be, best first: `CONROD_RUNTIME_DIR`, a
/// bundled folder, then `<data>/tools/decider-runtime`.
fn runtime_candidates(env: Option<PathBuf>, exe_dir: Option<&Path>, data: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = env.into_iter().collect();
    dirs.extend(bundled_dirs(exe_dir));
    dirs.push(data.join("tools").join(DECIDER_RUNTIME));
    dirs
}

fn runtime_in(env: Option<PathBuf>, exe_dir: Option<&Path>, data: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    let marker = "llama.dll";
    #[cfg(not(windows))]
    let marker = "libllama.so";
    runtime_candidates(env, exe_dir, data)
        .into_iter()
        .find(|dir| dir.join(marker).is_file())
}

/// The unpacked llama.cpp runtime for the decision model, if installed.
pub fn decider_runtime() -> Option<PathBuf> {
    runtime_in(
        env_path("CONROD_RUNTIME_DIR"),
        exe_dir().as_deref(),
        &data_root(),
    )
}

/// The bundled `llama-server` executable inside [`decider_runtime`] used to
/// serve the built-in Qwen3-VL vision model locally without Ollama.
pub fn vision_server() -> Option<PathBuf> {
    let dir = decider_runtime()?;
    #[cfg(windows)]
    let exe = dir.join("llama-server.exe");
    #[cfg(not(windows))]
    let exe = dir.join("llama-server");
    exe.is_file().then_some(exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_directory_wins_and_a_missing_model_is_reported_there() {
        let dir = std::env::temp_dir().join(format!("conrod-models-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("models")).unwrap();
        std::fs::write(dir.join("models").join(DETECTOR), b"x").unwrap();
        std::env::set_var("CONROD_HOME", &dir);
        assert_eq!(find(DETECTOR), Some(dir.join("models").join(DETECTOR)));
        assert_eq!(find("nope.onnx"), None);
        assert_eq!(expected("nope.onnx"), dir.join("models").join("nope.onnx"));
        // The built-in vision pair is the stock one until both spotter files exist.
        assert_eq!(builtin_vision(), (VISION, VISION_MMPROJ));
        std::fs::write(dir.join("models").join(SPOTTER), b"x").unwrap();
        assert_eq!(builtin_vision(), (VISION, VISION_MMPROJ));
        std::fs::write(dir.join("models").join(SPOTTER_MMPROJ), b"x").unwrap();
        assert_eq!(builtin_vision(), (SPOTTER, SPOTTER_MMPROJ));
        // The pair is a pack lookup, and both files are needed for "installed".
        let vehicles = crate::packs::pack_for_id("vehicles").unwrap();
        assert_eq!(vision_pair(vehicles), (SPOTTER, SPOTTER_MMPROJ));
        assert!(pack_installed(vehicles));
        let stock = crate::packs::pack_for_id("stock").unwrap();
        assert_eq!(vision_pair(stock), (VISION, VISION_MMPROJ));
        assert!(!pack_installed(stock));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("conrod-find-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
    }

    #[test]
    fn the_runtime_is_found_env_then_bundled_then_downloaded() {
        // The lookup asks for the platform's own library name, and the test
        // runs on Windows CI as well as on Linux.
        let marker = if cfg!(windows) {
            "llama.dll"
        } else {
            "libllama.so"
        };
        let root = scratch("runtime");
        let (bin, data) = (root.join("opt/bin"), root.join("data"));
        std::fs::create_dir_all(&bin).unwrap();
        let env = root.join("env-rt");
        let bundled = root.join("opt/lib/conrod");
        let downloaded = data.join("tools").join(DECIDER_RUNTIME);
        let pick = |use_env: bool| {
            runtime_in(use_env.then(|| env.clone()), Some(&bin), &data)
                .map(|p| p.canonicalize().unwrap())
        };
        assert_eq!(pick(true), None);
        touch(&downloaded.join(marker));
        assert_eq!(pick(false), Some(downloaded.canonicalize().unwrap()));
        touch(&bundled.join(marker));
        assert_eq!(pick(false), Some(bundled.canonicalize().unwrap()));
        touch(&env.join(marker));
        assert_eq!(pick(true), Some(env.canonicalize().unwrap()));
        // An env folder without the library does not shadow the rest.
        std::fs::remove_file(env.join(marker)).unwrap();
        assert_eq!(pick(true), Some(bundled.canonicalize().unwrap()));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn exiftool_is_found_env_then_bundled_then_downloaded() {
        let name = if cfg!(windows) {
            "exiftool.exe"
        } else {
            "exiftool"
        };
        let root = scratch("exiftool");
        let (bin, data) = (root.join("opt/bin"), root.join("data"));
        std::fs::create_dir_all(&bin).unwrap();
        let env = root.join("custom").join(name);
        let bundled = root.join("opt/lib/conrod/exiftool").join(name);
        let downloaded = data.join("tools/exiftool").join(name);
        let pick = |env: Option<&PathBuf>| exiftool_in(env.cloned(), Some(&bin), &data);
        assert_eq!(pick(None), None);
        touch(&downloaded);
        assert_eq!(pick(None), Some(downloaded.clone()));
        touch(&bundled);
        assert_eq!(
            pick(None).map(|p| p.canonicalize().unwrap()),
            Some(bundled.canonicalize().unwrap())
        );
        touch(&env);
        assert_eq!(pick(Some(&env)), Some(env.clone()));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_archive_tool_is_env_then_bundled_then_path_with_bsdtar_first() {
        let root = scratch("tar");
        let (bin, data) = (root.join("opt/bin"), root.join("data"));
        std::fs::create_dir_all(&bin).unwrap();
        let (sys, other) = (root.join("sys"), root.join("other"));
        let path = std::env::join_paths([&sys, &other]).unwrap();
        let pick = |env: Option<&PathBuf>| {
            archive_tool_in(env.cloned(), Some(&bin), &data, Some(path.clone()))
                .map(|p| p.canonicalize().unwrap())
        };
        assert_eq!(pick(None), None);
        touch(&sys.join("tar"));
        assert_eq!(pick(None), Some(sys.join("tar").canonicalize().unwrap()));
        touch(&other.join("bsdtar"));
        assert_eq!(
            pick(None),
            Some(other.join("bsdtar").canonicalize().unwrap())
        );
        let bundled = root.join("opt/lib/conrod/bsdtar");
        touch(&bundled);
        assert_eq!(pick(None), Some(bundled.canonicalize().unwrap()));
        let env = root.join("mine/tar");
        touch(&env);
        assert_eq!(pick(Some(&env)), Some(env.canonicalize().unwrap()));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_pointer_names_a_newer_build_and_falls_back_to_the_compiled_in_name() {
        let root = scratch("pointer");
        let v5 = "conrod-spotter-2b-v5-q8_0.gguf";
        touch(&root.join(SPOTTER));
        let locate = |name: &str| Some(root.join(name)).filter(|p| p.is_file());
        // No pointer: the compiled-in name.
        let none = BTreeMap::new();
        assert_eq!(resolve(&none, SPOTTER, locate), Some(root.join(SPOTTER)));
        // A pointer to a file that is not there (a failed or deleted update):
        // still the compiled-in name, never "missing".
        let mut roles = BTreeMap::new();
        roles.insert("spotter".to_string(), v5.to_string());
        assert_eq!(resolve(&roles, SPOTTER, locate), Some(root.join(SPOTTER)));
        // The newer build on disk wins.
        touch(&root.join(v5));
        assert_eq!(resolve(&roles, SPOTTER, locate), Some(root.join(v5)));
        // Only the role's own name is redirected.
        assert_eq!(resolve(&roles, DETECTOR, locate), None);
        assert_eq!(
            resolve(&roles, SPOTTER_MMPROJ, locate),
            None,
            "the projector has its own role"
        );
        // With the old file gone the newer build still answers.
        std::fs::remove_file(root.join(SPOTTER)).unwrap();
        assert_eq!(resolve(&roles, SPOTTER, locate), Some(root.join(v5)));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_pointer_file_round_trips_and_ignores_anything_but_bare_file_names() {
        let root = scratch("pointer-file");
        let path = root.join("models").join("current.json");
        assert!(read_pointer(&path).is_empty(), "no file is no pointer");
        let mut roles = BTreeMap::new();
        roles.insert(
            "decider".to_string(),
            "conrod-decider-2b-v5-q8_0.gguf".to_string(),
        );
        write_pointer(&path, &roles).unwrap();
        assert_eq!(read_pointer(&path), roles);
        assert!(!path.with_extension("json.tmp").exists());
        std::fs::write(
            &path,
            r#"{"roles":{"spotter":"../../etc/passwd","decider":"/tmp/x.gguf","decider-mmproj":7,"spotter-mmproj":"ok.gguf"}}"#,
        )
        .unwrap();
        let read = read_pointer(&path);
        assert_eq!(read.len(), 1, "{read:?}");
        assert_eq!(
            read.get("spotter-mmproj").map(String::as_str),
            Some("ok.gguf")
        );
        std::fs::write(&path, "not json").unwrap();
        assert!(read_pointer(&path).is_empty());
        assert_eq!(role_of(SPOTTER), Some("spotter"));
        assert_eq!(role_of(DECIDER_2B_MMPROJ), Some("decider-mmproj"));
        assert_eq!(role_of(VISION), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn settings_with(pairs: &[(&str, &str)]) -> crate::settings::Settings {
        let mut settings = crate::settings::Settings::default();
        for (key, value) in pairs {
            match *key {
                "vlm_override_model" => settings.vlm_override_model = value.to_string(),
                "vlm_override_mmproj" => settings.vlm_override_mmproj = value.to_string(),
                "vlm_override_prompt" => settings.vlm_override_prompt = value.to_string(),
                "vlm_override_name" => settings.vlm_override_name = value.to_string(),
                "decider_override_model" => settings.decider_override_model = value.to_string(),
                "decider_override_mmproj" => settings.decider_override_mmproj = value.to_string(),
                "decider_override_name" => settings.decider_override_name = value.to_string(),
                other => panic!("unknown setting {other}"),
            }
        }
        settings
    }

    #[test]
    fn an_empty_override_keeps_the_default() {
        let settings = settings_with(&[]);
        let (over, warnings) = resolve_vlm_override_with(|_| None, &settings);
        assert!(over.is_none());
        assert!(warnings.is_empty());
        let (decider, warnings) = resolve_decider_override_with(|_| None, &settings);
        assert!(decider.is_none());
        assert!(warnings.is_empty());
    }

    #[test]
    fn a_setting_wins_over_the_environment_and_the_environment_over_the_default() {
        let root = scratch("override-order");
        let setting_model = root.join("setting.gguf");
        let env_model = root.join("env.gguf");
        touch(&setting_model);
        touch(&env_model);
        let settings = settings_with(&[("vlm_override_model", &setting_model.to_string_lossy())]);
        let env = |_name: &str| Some(env_model.clone().into_os_string());
        let (over, warnings) = resolve_vlm_override_with(env, &settings);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(over.and_then(|o| o.model), Some(setting_model.clone()));

        // An empty setting lets the environment through.
        let empty = settings_with(&[]);
        let env = |_name: &str| Some(env_model.clone().into_os_string());
        let (over, _) = resolve_vlm_override_with(env, &empty);
        assert_eq!(over.and_then(|o| o.model), Some(env_model.clone()));

        // Neither set: the hardcoded default (no override).
        let (over, _) = resolve_vlm_override_with(|_| None, &empty);
        assert!(over.is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_invalid_setting_falls_back_to_the_default_with_a_warning() {
        let root = scratch("override-invalid");
        let env_model = root.join("env.gguf");
        touch(&env_model);
        let missing = root.join("missing.gguf");
        let settings = settings_with(&[("vlm_override_model", &missing.to_string_lossy())]);
        // The environment must not rescue a present-but-broken setting.
        let env =
            |name: &str| (name == "CONROD_VLM_MODEL").then(|| env_model.clone().into_os_string());
        let (over, warnings) = resolve_vlm_override_with(env, &settings);
        assert!(over.is_none());
        assert!(
            warnings.iter().any(|w| w.contains("not a readable file")),
            "{warnings:?}"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_prompt_override_is_read_and_the_decider_needs_both_files() {
        let root = scratch("override-prompt");
        let prompt = root.join("car.txt");
        std::fs::write(&prompt, "read the car {CANDIDATES}").unwrap();
        let model = root.join("decider.gguf");
        let mmproj = root.join("mmproj.gguf");
        touch(&model);
        touch(&mmproj);
        let settings = settings_with(&[
            ("vlm_override_prompt", &prompt.to_string_lossy()),
            ("decider_override_model", &model.to_string_lossy()),
        ]);
        let (over, warnings) = resolve_vlm_override_with(|_| None, &settings);
        assert_eq!(
            over.and_then(|o| o.prompt),
            Some("read the car {CANDIDATES}".to_string())
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        // A decider model without a projector is ignored, not half-used.
        let (decider, warnings) = resolve_decider_override_with(|_| None, &settings);
        assert!(decider.is_none());
        assert!(
            warnings.iter().any(|w| w.contains("mmproj")),
            "{warnings:?}"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}
