//! Where the model files and ExifTool live.
//!
//! One lookup for every reader, so a developer checkout, the owner's existing
//! `~/.conrod` and an installed release all resolve the same way. In order:
//! the data directory's `models/` (what a user can override), the
//! `resources/` folder shipped beside the executable, then the on-disk
//! caches an earlier install may have left behind for the two plate models.

use crate::settings::data_root;
use std::path::PathBuf;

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
/// conrod-spotter-2b-v3: the Qwen3-VL-2B fine-tune for vehicles, plates, race
/// numbers and action tags. When both files are installed the built-in vision
/// server runs it instead of the stock 8B (see [`builtin_vision`]). Opt-in,
/// placed by hand until it is hosted.
pub const SPOTTER: &str = "conrod-spotter-2b-v3-q8_0.gguf";
pub const SPOTTER_MMPROJ: &str = "mmproj-conrod-spotter-2b-v3-f16.gguf";
/// The decision model (Perplexity pplx-decider-flash-v1.2, official GGUF): int8 weights,
/// the vision projector, and the int4 file derived from the int8 on the machine.
/// All opt-in (optional in scripts/assets.json).
pub const DECIDER_INT8: &str = "decider-flash-v1.2-q8_0.gguf";
pub const DECIDER_INT4: &str = "decider-flash-v1.2-q4_k_m.gguf";
pub const DECIDER_MMPROJ: &str = "mmproj-decider-flash-v1.2-f16.gguf";
/// The distilled student of the decision model (conrod-decider:2b, a Qwen3-VL-2B
/// fine-tune): Q8_0 weights and its own vision projector. Opt-in like the rest.
pub const DECIDER_2B: &str = "conrod-decider-2b-q8_0.gguf";
pub const DECIDER_2B_MMPROJ: &str = "mmproj-conrod-decider-2b-f16.gguf";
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

/// Folders that may hold `name`, best first.
fn candidates(name: &str) -> Vec<PathBuf> {
    let mut dirs = vec![data_root().join("models")];
    dirs.extend(resources().map(|r| r.join("models")));
    if let Some((_, cache)) = LIBRARY_CACHES.iter().find(|(n, _)| *n == name) {
        dirs.push(user_home().join(".cache").join(cache));
    }
    dirs
}

/// The full path of a model file, if it exists anywhere we look.
pub fn find(name: &str) -> Option<PathBuf> {
    candidates(name)
        .into_iter()
        .map(|d| d.join(name))
        .find(|p| p.is_file())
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

/// ExifTool this install carries or has fetched: `resources/exiftool` beside the
/// executable, else `<data>/tools/exiftool` (else it is found on PATH).
pub fn exiftool() -> Option<PathBuf> {
    resources()
        .map(|r| r.join("exiftool"))
        .into_iter()
        .chain([data_root().join("tools").join("exiftool")])
        .flat_map(|dir| EXIFTOOL_NAMES.map(|n| dir.join(n)))
        .find(|p| p.is_file())
}

/// The (weights, projector) pair the built-in vision server loads: the
/// spotter when both its files are installed, else the stock Qwen3-VL-8B.
pub fn builtin_vision() -> (&'static str, &'static str) {
    if find(SPOTTER).is_some() && find(SPOTTER_MMPROJ).is_some() {
        (SPOTTER, SPOTTER_MMPROJ)
    } else {
        (VISION, VISION_MMPROJ)
    }
}

/// The unpacked llama.cpp runtime for the decision model, if installed.
pub fn decider_runtime() -> Option<PathBuf> {
    let dir = data_root().join("tools").join(DECIDER_RUNTIME);
    #[cfg(windows)]
    let marker = "llama.dll";
    #[cfg(not(windows))]
    let marker = "libllama.so";
    dir.join(marker).is_file().then_some(dir)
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
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
