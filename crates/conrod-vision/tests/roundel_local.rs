//! RoundelReader parity against the conrod-numbers v5 fixtures (mode ours),
//! plus a latency comparison against the legacy PP-OCR reader.
//!
//! Local-only: the photos and ONNX models are private and never enter the
//! repo. Set `CONROD_ROUNDEL_FIXTURES` (the fixtures folder, holding
//! `images/` and `expected/`) and `CONROD_ROUNDEL_MODELS` (holding
//! `number_det_v5.onnx` / `number_rec_v5.onnx`); without either, the tests
//! print why and return.
//!
//! ## Two pixel sources, kept distinct
//!
//! The expected JSON was produced from PIL-decoded RGB (`verify_fixtures.py`
//! in the reference: `Image.open(...).convert("RGB")`, i.e. libjpeg-turbo).
//! `RoundelReader::read` takes an already-decoded `Rgb` (spec section 1), so
//! the legitimate strict-parity check is: same input pixels in, every
//! intermediate out. That is `roundel_parity_ours_fixtures`, and it runs on
//! *canonical pixels*: PNGs made by PIL from the ORIGINAL fixture JPGs,
//! stored outside the repo (never commit images). Generate them with any
//! Pillow >= 10 environment, e.g.:
//!
//! ```text
//! PIXELS=/path/outside/repo   # e.g. /tmp/opencode/roundel-pil
//! mkdir -p "$PIXELS/images"
//! uv run --with pillow python3 - <<'PY'
//! from PIL import Image
//! import os
//! from pathlib import Path
//! src = Path(os.environ["SRC"]) / "images"          # original fixtures
//! dst = Path(os.environ["PIXELS"]) / "images"
//! for jpg in sorted(src.glob("f*.jpg")):
//!     Image.open(jpg).convert("RGB").save(dst / (jpg.stem + ".png"))
//! PY
//! CONROD_ROUNDEL_PIXELS=$PIXELS
//! ```
//!
//! (PNG is lossless, so only the RGB bytes matter; `CANONICAL_FNV` below
//! pins them. A PNG saved from any other JPEG decoder fails the hash.)
//! Search order for a canonical PNG: `$CONROD_ROUNDEL_PIXELS/images/`,
//! `$CONROD_ROUNDEL_PIXELS/`, then the fixtures folder itself. If the
//! fixtures and models are set but no canonical PNG exists, the strict
//! test panics with this recipe instead of silently passing on the wrong
//! pixels. No tolerance is widened to make the production decoder fit.
//!
//! The production app path decodes JPEGs with `Rgb::decode_jpeg`
//! (jpeg-decoder crate) before `RoundelReader` ever sees them. Its pixels
//! differ from libjpeg-turbo's by +-1 level on ~5-8% of channels
//! (mean |delta| 0.06-0.10, max 4; see the ignored
//! `roundel_jpeg_pixel_diff` diagnostic). jpeg-decoder exposes no
//! IDCT/upsampling settings, and the `image` crate's zune-jpeg decoder is
//! *farther* from PIL (mean |delta| up to 0.24), so there is no low-impact
//! decoder setting that reproduces libjpeg exactly; matching the last
//! rounding level would mean reimplementing libjpeg's ISLOW IDCT +
//! fancy upsampling for a test. Instead:
//! `roundel_production_decoder_decisions` decodes the original JPGs
//! through the production `Rgb::decode_jpeg` and requires every final
//! decision (both thresholds, with and without the entry list, all 12
//! fixtures) to match the expected JSON, reporting intermediate
//! deviations without failing on them. Set
//! `CONROD_ROUNDEL_STRICT_PRODUCTION=1` to also gate those intermediates
//! on the production decoder (currently fails; diagnostic only).

use conrod_core::settings::Settings;
use conrod_vision::imageops::Rgb;
use conrod_vision::ocr::{read_number, Ocr};
use conrod_vision::roundel::{Reading, RoundelReader, CONSERVATIVE_THRESHOLD, DEFAULT_THRESHOLD};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const NAMES: [&str; 12] = [
    "f01", "f02", "f03", "f04", "f05", "f06", "f07", "f08", "f09", "f10", "f11", "f12",
];
/// Knife-edge fixtures (spec section 11): reported, never failed.
const SOFT: [&str; 2] = ["f05", "f09"];
/// Feature indices scaled by the reader confidence.
const CONF_BASED: [usize; 3] = [1, 14, 15];

/// FNV-1a-64 of the canonical (PIL-decoded) RGB bytes per fixture, in
/// `NAMES` order. Pins the exact pixels the expected JSON was made from;
/// regenerate with the recipe in the module docs if Pillow/libjpeg ever
/// changes its rounding.
const CANONICAL_FNV: [u64; 12] = [
    0xfe4d_db49_af7b_a234,
    0xdd45_0b39_1a4c_2282,
    0xb2c2_2ce5_341b_3cfe,
    0xb176_bf71_a8dc_d8f2,
    0x0862_9733_f569_ee47,
    0xca86_63ea_5db5_c7e6,
    0x4ee6_6405_6c69_ffa0,
    0x0596_3d72_d8fd_3090,
    0x56e3_2833_728d_9b4c,
    0x86c2_3354_8ed3_b52d,
    0x50d6_0063_af38_763f,
    0x0000_3c2b_3756_a54e_0a4e,
];

fn fnv1a64(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in data {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn fixtures_dir() -> Option<PathBuf> {
    std::env::var_os("CONROD_ROUNDEL_FIXTURES").map(PathBuf::from)
}

fn pixels_dir() -> Option<PathBuf> {
    std::env::var_os("CONROD_ROUNDEL_PIXELS").map(PathBuf::from)
}

const CANONICAL_RECIPE: &str = "canonical pixels missing: decode the ORIGINAL \
fixture JPGs with PIL and save PNGs outside the repo, then set \
CONROD_ROUNDEL_PIXELS to that folder (see the module docs of this test file \
for the exact recipe). Never commit the PNGs.";

fn models_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("CONROD_ROUNDEL_MODELS").map(PathBuf::from)?;
    (dir.join("number_det_v5.onnx").is_file() && dir.join("number_rec_v5.onnx").is_file())
        .then_some(dir)
}

fn expected_path(root: &Path, name: &str) -> Option<PathBuf> {
    [
        root.join("expected").join(format!("{name}.json")),
        root.join(format!("{name}.json")),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

fn canonical_png_path(root: &Path, pixels: Option<&Path>, name: &str) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(pixels) = pixels {
        candidates.push(pixels.join("images").join(format!("{name}.png")));
        candidates.push(pixels.join(format!("{name}.png")));
    }
    candidates.push(root.join("images").join(format!("{name}.png")));
    candidates.push(root.join(format!("{name}.png")));
    candidates.into_iter().find(|p| p.is_file())
}

/// Canonical pixels for the strict same-RGB parity check: the PNG PIL made
/// from the original JPG. Panics when missing, or when the bytes are not
/// the PIL decode (hash mismatch), so a PNG from another JPEG decoder can
/// never masquerade as a strict pass.
fn load_canonical(root: &Path, pixels: Option<&Path>, idx: usize, name: &str) -> Rgb {
    let path = canonical_png_path(root, pixels, name)
        .unwrap_or_else(|| panic!("{name}: {CANONICAL_RECIPE}"));
    let img = Rgb::open(&path).unwrap_or_else(|e| panic!("{name}: cannot decode PNG: {e}"));
    let got = fnv1a64(&img.data);
    assert_eq!(
        got,
        CANONICAL_FNV[idx],
        "{name}: canonical pixels are not the PIL decode of the original JPG \
         (fnv1a64 {got:#018x} != {:#018x} in {}); {CANONICAL_RECIPE}",
        CANONICAL_FNV[idx],
        path.display()
    );
    img
}

fn production_jpg_path(root: &Path, name: &str) -> PathBuf {
    [
        root.join("images").join(format!("{name}.jpg")),
        root.join(format!("{name}.jpg")),
    ]
    .into_iter()
    .find(|p| p.is_file())
    .unwrap_or_else(|| root.join("images").join(format!("{name}.jpg")))
}

/// Production-decoder pixels: the original JPG through `Rgb::decode_jpeg`,
/// the app's JPEG path.
fn load_production(root: &Path, name: &str) -> Rgb {
    let path = production_jpg_path(root, name);
    let bytes =
        std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: cannot read fixture photo: {e}"));
    Rgb::decode_jpeg(&bytes, 1).unwrap_or_else(|e| panic!("{name}: cannot decode JPEG: {e}"))
}

#[derive(Default)]
struct Worst {
    box_px: f64,
    det_conf: f64,
    crop_hw: f64,
    conf_rel: f64,
    feat_other: f64,
    p: f64,
}

fn cmp_abs(fails: &mut Vec<String>, ctx: &str, got: f64, want: f64, tol: f64, worst: &mut f64) {
    let diff = (got - want).abs();
    *worst = worst.max(diff);
    if diff > tol {
        fails.push(format!(
            "{ctx}: got {got:.6} want {want:.6} (|d| {diff:.6} > {tol})"
        ));
    }
}

fn cmp_rel(fails: &mut Vec<String>, ctx: &str, got: f64, want: f64, tol: f64, worst: &mut f64) {
    let rel = if want == 0.0 {
        got.abs()
    } else {
        (got - want).abs() / want.abs()
    };
    *worst = worst.max(rel);
    if rel > tol {
        fails.push(format!(
            "{ctx}: got {got:.6} want {want:.6} (rel {rel:.4} > {tol})"
        ));
    }
}

fn fnum(v: &Value) -> f64 {
    v.as_f64()
        .unwrap_or_else(|| panic!("expected number, got {v}"))
}

fn load_expected(root: &Path, name: &str) -> Value {
    let Some(exp_path) = expected_path(root, name) else {
        panic!("{name}: no expected JSON under {}", root.display());
    };
    serde_json::from_str(&std::fs::read_to_string(&exp_path).expect("read expected fixture"))
        .expect("parse expected fixture")
}

/// Every strict check for one fixture (spec section 11 tolerances, no
/// widening): detector boxes, crop sizes, stretch reads, candidates,
/// features, `p`, and the final decisions. Decision failures are the
/// entries starting with `{name}: decision.`; callers gate on them
/// separately for the production-decoder test.
fn check_reading(name: &str, expected: &Value, reading: &Reading) -> (Vec<String>, Worst) {
    let ours = &expected["ours"];
    let mut fails: Vec<String> = Vec::new();
    let mut worst = Worst::default();
    let fail = |fails: &mut Vec<String>, msg: String| fails.push(format!("{name}: {msg}"));

    // Detector boxes.
    let det_boxes = ours["det"]["boxes"].as_array().expect("det.boxes");
    if det_boxes.len() != reading.boxes.len() {
        fail(
            &mut fails,
            format!(
                "det box count got {} want {}",
                reading.boxes.len(),
                det_boxes.len()
            ),
        );
    }
    for (i, want) in det_boxes.iter().enumerate() {
        let Some(got) = reading.boxes.get(i) else {
            break;
        };
        let ctx = format!("{name} box{i}");
        cmp_abs(
            &mut fails,
            &format!("{ctx}.det_conf"),
            got.det_conf,
            fnum(&want["conf"]),
            0.01,
            &mut worst.det_conf,
        );
        for k in 0..4 {
            cmp_abs(
                &mut fails,
                &format!("{ctx}.box[{k}]"),
                got.bbox[k],
                fnum(&want["box"][k]),
                1.0,
                &mut worst.box_px,
            );
        }
    }

    // Per-box crop size and stretch reads.
    let exp_boxes = ours["boxes"].as_array().expect("boxes");
    if exp_boxes.len() != reading.boxes.len() {
        fail(
            &mut fails,
            format!(
                "boxes count got {} want {}",
                reading.boxes.len(),
                exp_boxes.len()
            ),
        );
    }
    for (i, want) in exp_boxes.iter().enumerate() {
        let Some(got) = reading.boxes.get(i) else {
            break;
        };
        let ctx = format!("{name} trace{i}");
        if got.bid != want["bid"].as_u64().unwrap_or(u64::MAX) as usize {
            fail(
                &mut fails,
                format!("{ctx}.bid got {} want {}", got.bid, want["bid"]),
            );
        }
        if got.det_src.as_str() != want["src"].as_str().unwrap_or("") {
            fail(
                &mut fails,
                format!(
                    "{ctx}.src got {} want {}",
                    got.det_src.as_str(),
                    want["src"]
                ),
            );
        }
        match (&want["crop_hw"], got.crop_hw) {
            (Value::Null, None) => {}
            (Value::Array(hw), Some((gh, gw))) if hw.len() == 2 => {
                let dh = (gh as f64 - fnum(&hw[0])).abs();
                let dw = (gw as f64 - fnum(&hw[1])).abs();
                worst.crop_hw = worst.crop_hw.max(dh).max(dw);
                if dh > 1.0 || dw > 1.0 {
                    fail(
                        &mut fails,
                        format!("{ctx}.crop_hw got [{gh},{gw}] want {hw:?}"),
                    );
                }
            }
            (w, g) => fail(&mut fails, format!("{ctx}.crop_hw got {g:?} want {w}")),
        }
        if let Some(want_reads) = want["stretch_reads"].as_array() {
            if want_reads.len() != got.stretch_reads.len() {
                fail(
                    &mut fails,
                    format!(
                        "{ctx}.stretch_reads got {} want {}",
                        got.stretch_reads.len(),
                        want_reads.len()
                    ),
                );
            }
            for (j, (gr, wr)) in got.stretch_reads.iter().zip(want_reads).enumerate() {
                let rctx = format!("{ctx}.stretch{j}");
                cmp_abs(
                    &mut fails,
                    &format!("{rctx}.stretch"),
                    gr.stretch,
                    fnum(&wr["stretch"]),
                    1e-9,
                    &mut worst.feat_other,
                );
                if gr.text != wr["text"].as_str().unwrap_or("") {
                    fail(
                        &mut fails,
                        format!("{rctx}.text got {:?} want {:?}", gr.text, wr["text"]),
                    );
                }
                cmp_rel(
                    &mut fails,
                    &format!("{rctx}.conf"),
                    gr.conf,
                    fnum(&wr["conf"]),
                    0.05,
                    &mut worst.conf_rel,
                );
            }
        }
    }

    // Candidates: every field, features, p.
    let exp_cands = ours["cands"].as_array().expect("cands");
    if exp_cands.len() != reading.candidates.len() {
        fail(
            &mut fails,
            format!(
                "cand count got {} want {}",
                reading.candidates.len(),
                exp_cands.len()
            ),
        );
    }
    for (i, want) in exp_cands.iter().enumerate() {
        let Some(got) = reading.candidates.get(i) else {
            break;
        };
        let ctx = format!("{name} cand{i}");
        if got.bid != want["bid"].as_u64().unwrap_or(u64::MAX) as usize
            || got.det_rank != want["det_rank"].as_u64().unwrap_or(u64::MAX) as usize
        {
            fail(
                &mut fails,
                format!(
                    "{ctx}.bid/det_rank got {}/{} want {}/{}",
                    got.bid, got.det_rank, want["bid"], want["det_rank"]
                ),
            );
        }
        if got.det_src.as_str() != want["det_src"].as_str().unwrap_or("")
            || got.reader.as_str() != want["reader"].as_str().unwrap_or("")
        {
            fail(
                &mut fails,
                format!(
                    "{ctx}.src/reader got {}/{} want {}/{}",
                    got.det_src.as_str(),
                    got.reader.as_str(),
                    want["det_src"],
                    want["reader"]
                ),
            );
        }
        cmp_abs(
            &mut fails,
            &format!("{ctx}.det_conf"),
            got.det_conf,
            fnum(&want["det_conf"]),
            0.01,
            &mut worst.det_conf,
        );
        if got.text != want["text"].as_str().unwrap_or("") {
            fail(
                &mut fails,
                format!("{ctx}.text got {:?} want {:?}", got.text, want["text"]),
            );
        }
        if got.norm != want["norm"].as_str().unwrap_or("") {
            fail(
                &mut fails,
                format!("{ctx}.norm got {:?} want {:?}", got.norm, want["norm"]),
            );
        }
        cmp_rel(
            &mut fails,
            &format!("{ctx}.conf"),
            got.conf,
            fnum(&want["conf"]),
            0.05,
            &mut worst.conf_rel,
        );
        cmp_abs(
            &mut fails,
            &format!("{ctx}.s_agree"),
            got.s_agree,
            fnum(&want["s_agree"]),
            1e-3,
            &mut worst.feat_other,
        );
        let want_feats = want["features"].as_array().expect("cand.features");
        if want_feats.len() != 20 {
            fail(
                &mut fails,
                format!("{ctx}.features len {}", want_feats.len()),
            );
        }
        for (j, wf) in want_feats.iter().enumerate() {
            let (g, w) = (f64::from(got.features[j]), fnum(wf));
            if CONF_BASED.contains(&j) {
                cmp_rel(
                    &mut fails,
                    &format!("{ctx}.feat{j}"),
                    g,
                    w,
                    0.05,
                    &mut worst.conf_rel,
                );
            } else {
                cmp_abs(
                    &mut fails,
                    &format!("{ctx}.feat{j}"),
                    g,
                    w,
                    1e-3,
                    &mut worst.feat_other,
                );
            }
        }
        cmp_abs(
            &mut fails,
            &format!("{ctx}.p"),
            got.p,
            fnum(&want["p"]),
            0.03,
            &mut worst.p,
        );
    }

    // Final read / abstain at both thresholds, with and without the list.
    let allowed: Option<HashSet<String>> = expected["allowed"].as_array().map(|a| {
        a.iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    });
    for (label, thr, key) in [
        ("default", DEFAULT_THRESHOLD, "decision"),
        (
            "conservative",
            CONSERVATIVE_THRESHOLD,
            "decision_conservative",
        ),
    ] {
        let want_read = ours[key]["read"].as_str().map(str::to_string);
        let got_read = reading.choose(None, thr).map(|c| c.number);
        if got_read != want_read {
            fail(
                &mut fails,
                format!("decision.{label} got {got_read:?} want {want_read:?}"),
            );
        }
        if let Some(set) = &allowed {
            if let Some(want_list) = ours[key].get("read_list") {
                let got_list = reading
                    .choose(Some(&|n: &str| set.contains(n)), thr)
                    .map(|c| c.number);
                let want_list = want_list.as_str().map(str::to_string);
                if got_list != want_list {
                    fail(
                        &mut fails,
                        format!("decision.{label}.read_list got {got_list:?} want {want_list:?}"),
                    );
                }
            }
        }
    }

    (fails, worst)
}

fn partition_decisions(name: &str, fails: Vec<String>) -> (Vec<String>, Vec<String>) {
    let prefix = format!("{name}: decision.");
    let mut decisions = Vec::new();
    let mut other = Vec::new();
    for f in fails {
        if f.starts_with(&prefix) {
            decisions.push(f);
        } else {
            other.push(f);
        }
    }
    (decisions, other)
}

fn report_line(name: &str, tag: &str, worst: &Worst, reading: &Reading) {
    eprintln!(
        "{name}: {tag} worst box {:.3}px det_conf {:.4} crop_hw {:.0} conf_rel {:.2}% feat_other {:.2e} p {:.4} final {:?}",
        worst.box_px,
        worst.det_conf,
        worst.crop_hw,
        worst.conf_rel * 100.0,
        worst.feat_other,
        worst.p,
        reading.choose(None, DEFAULT_THRESHOLD).map(|c| c.number),
    );
}

/// Strict same-RGB parity on canonical (PIL) pixels. Fixtures f05/f09 are
/// SOFT (spec section 11): reported, never failed here.
#[test]
fn roundel_parity_ours_fixtures() {
    let (Some(root), Some(models)) = (fixtures_dir(), models_dir()) else {
        eprintln!("skipping roundel parity: set CONROD_ROUNDEL_FIXTURES and CONROD_ROUNDEL_MODELS");
        return;
    };
    let pixels = pixels_dir();
    // Fixtures present means the strict run was requested: never fall back
    // to production-decoder pixels for it.
    let missing: Vec<&str> = NAMES
        .iter()
        .filter(|&&n| canonical_png_path(&root, pixels.as_deref(), n).is_none())
        .copied()
        .collect();
    assert!(
        missing.is_empty(),
        "{CANONICAL_RECIPE} Missing: {}.",
        missing.join(", ")
    );
    let mut reader = RoundelReader::load(&models).expect("load roundel models");

    let mut hard_fails: Vec<String> = Vec::new();
    let mut soft_fails: Vec<String> = Vec::new();

    for (idx, name) in NAMES.iter().enumerate() {
        let expected = load_expected(&root, name);
        let crop = load_canonical(&root, pixels.as_deref(), idx, name);
        let reading = reader.read(&crop).expect("roundel read");
        let (fails, worst) = check_reading(name, &expected, &reading);
        let soft = SOFT.contains(name);
        report_line(
            name,
            if fails.is_empty() {
                if soft {
                    "SOFT-PASS"
                } else {
                    "PASS"
                }
            } else if soft {
                "SOFT"
            } else {
                "FAIL"
            },
            &worst,
            &reading,
        );
        if soft {
            soft_fails.extend(fails);
        } else {
            hard_fails.extend(fails);
        }
    }

    for f in &soft_fails {
        eprintln!("soft deviation: {f}");
    }
    assert!(
        hard_fails.is_empty(),
        "roundel parity failures ({}):\n{}",
        hard_fails.len(),
        hard_fails
            .iter()
            .take(120)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// End-to-end on the production JPEG decoder: original JPGs through
/// `Rgb::decode_jpeg`, requiring every final decision (both thresholds,
/// with and without the entry list) on all 12 fixtures. Intermediate
/// deviations from the PIL-based expected JSON are reported, not gated,
/// unless `CONROD_ROUNDEL_STRICT_PRODUCTION=1` (diagnostic opt-in).
#[test]
fn roundel_production_decoder_decisions() {
    let (Some(root), Some(models)) = (fixtures_dir(), models_dir()) else {
        eprintln!("skipping roundel production-decoder decisions: set CONROD_ROUNDEL_FIXTURES and CONROD_ROUNDEL_MODELS");
        return;
    };
    let strict_production =
        std::env::var_os("CONROD_ROUNDEL_STRICT_PRODUCTION").is_some_and(|v| v != "0");
    let mut reader = RoundelReader::load(&models).expect("load roundel models");

    let mut decision_fails: Vec<String> = Vec::new();
    let mut intermediate_fails: Vec<String> = Vec::new();

    for name in NAMES {
        let expected = load_expected(&root, name);
        let crop = load_production(&root, name);
        let reading = reader.read(&crop).expect("roundel read");
        let (fails, worst) = check_reading(name, &expected, &reading);
        let (decisions, other) = partition_decisions(name, fails);
        let soft = SOFT.contains(&name);
        eprintln!(
            "{name}: production-decoder {} intermediate deviations {}, {}",
            if decisions.is_empty() {
                "DECISIONS-PASS"
            } else {
                "DECISIONS-FAIL"
            },
            other.len(),
            if soft {
                "(soft fixture)"
            } else {
                "(hard fixture)"
            }
        );
        report_line(name, "", &worst, &reading);
        decision_fails.extend(decisions);
        if strict_production && !soft {
            intermediate_fails.extend(other);
        }
    }

    assert!(
        decision_fails.is_empty(),
        "production-decoder final-decision failures ({}):\n{}",
        decision_fails.len(),
        decision_fails.join("\n")
    );
    assert!(
        intermediate_fails.is_empty(),
        "CONROD_ROUNDEL_STRICT_PRODUCTION: production-decoder intermediate \
         failures ({}):\n{}",
        intermediate_fails.len(),
        intermediate_fails
            .iter()
            .take(120)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

fn legacy_models_dir(roundel_models: Option<&Path>) -> Option<PathBuf> {
    let found = |d: PathBuf| d.join("ch_PP-OCRv4_det_infer.onnx").is_file().then_some(d);
    std::env::var_os("CONROD_MODELS")
        .map(PathBuf::from)
        .and_then(found)
        .or_else(|| roundel_models.and_then(|d| found(d.to_path_buf())))
        .or_else(|| found(conrod_core::settings::data_root().join("models")))
}

fn median(times: &mut [f64]) -> f64 {
    times.sort_by(|a, b| a.total_cmp(b));
    if times.is_empty() {
        return 0.0;
    }
    let mid = times.len() / 2;
    if times.len() % 2 == 1 {
        times[mid]
    } else {
        0.5 * (times[mid - 1] + times[mid])
    }
}

fn p90(times: &mut [f64]) -> f64 {
    if times.is_empty() {
        return 0.0;
    }
    times.sort_by(|a, b| a.total_cmp(b));
    let idx = (0.9 * times.len() as f64).ceil() as usize;
    times[idx.saturating_sub(1).min(times.len() - 1)]
}

fn diff_stats(label: &str, a: &Rgb, b: &Rgb) -> String {
    assert_eq!((a.width, a.height), (b.width, b.height), "{label} size");
    let mut hist = [0usize; 6];
    let mut sum = 0u64;
    let mut max = 0u32;
    for (&x, &y) in a.data.iter().zip(&b.data) {
        let d = u32::from(x.abs_diff(y));
        sum += u64::from(d);
        max = max.max(d);
        let bucket = match d {
            0 => 0,
            1 => 1,
            2 => 2,
            3..=4 => 3,
            5..=8 => 4,
            _ => 5,
        };
        hist[bucket] += 1;
    }
    let n = a.data.len() as f64;
    format!(
        "{label}: meanabs {:.4} max {} eq {:.2}% le1 {:.2}% le2 {:.2}% le4 {:.2}% le8 {:.2}% gt8 {:.4}%",
        sum as f64 / n,
        max,
        hist[0] as f64 * 100.0 / n,
        (hist[0] + hist[1]) as f64 * 100.0 / n,
        (hist[0] + hist[1] + hist[2]) as f64 * 100.0 / n,
        (hist[0] + hist[1] + hist[2] + hist[3]) as f64 * 100.0 / n,
        (hist[0] + hist[1] + hist[2] + hist[3] + hist[4]) as f64 * 100.0 / n,
        hist[5] as f64 * 100.0 / n,
    )
}

#[test]
#[ignore = "JPEG decoder pixel-diff diagnostic (needs CONROD_ROUNDEL_FIXTURES=original jpg fixtures, CONROD_ROUNDEL_PIXELS=pil png dir)"]
fn roundel_jpeg_pixel_diff() {
    let Some(root) = fixtures_dir() else {
        eprintln!("skipping: set CONROD_ROUNDEL_FIXTURES (and CONROD_ROUNDEL_PIXELS)");
        return;
    };
    let pixels = pixels_dir();
    for (idx, name) in NAMES.iter().enumerate() {
        let canon = load_canonical(&root, pixels.as_deref(), idx, name);
        let jpg = production_jpg_path(&root, name);
        let bytes = std::fs::read(&jpg).expect("jpg bytes");
        let prod = Rgb::decode_jpeg(&bytes, 1).expect("jpeg-decoder");
        let zune = Rgb::open(&jpg).expect("image/zune");
        eprintln!("{name} {}x{}", canon.width, canon.height);
        eprintln!("  {}", diff_stats("jpeg-decoder vs PIL", &prod, &canon));
        eprintln!("  {}", diff_stats("zune/image vs PIL", &zune, &canon));
        eprintln!("  {}", diff_stats("jpeg-decoder vs zune", &prod, &zune));
    }
}

#[test]
#[ignore = "latency bench: cargo test -p conrod-vision --test roundel_local -- --ignored --nocapture (needs CONROD_ROUNDEL_FIXTURES/CONROD_ROUNDEL_MODELS)"]
fn roundel_latency_vs_legacy_ocr() {
    let (Some(root), Some(models)) = (fixtures_dir(), models_dir()) else {
        eprintln!(
            "skipping roundel latency: set CONROD_ROUNDEL_FIXTURES and CONROD_ROUNDEL_MODELS"
        );
        return;
    };
    let mut reader = RoundelReader::load(&models).expect("load roundel models");
    let ocr = legacy_models_dir(Some(&models)).map(|d| Ocr::load(&d).expect("load legacy OCR"));
    let settings = Settings::default();
    let crops: Vec<(String, Rgb)> = NAMES
        .iter()
        .map(|&n| (n.to_string(), load_production(&root, n)))
        .collect();

    // Warm-up, untimed.
    let _ = reader.read(&crops[0].1);
    if let Some(ocr) = &ocr {
        let _ = ocr.read(&crops[0].1);
    }

    const REPS: usize = 3;
    let mut roundel_medians: Vec<f64> = Vec::new();
    let mut legacy_medians: Vec<f64> = Vec::new();
    for (name, crop) in &crops {
        let mut rt = Vec::with_capacity(REPS);
        let mut lt = Vec::with_capacity(REPS);
        for _ in 0..REPS {
            let t = std::time::Instant::now();
            let _ = reader.read(crop);
            rt.push(t.elapsed().as_secs_f64() * 1000.0);
            if let Some(ocr) = &ocr {
                let t = std::time::Instant::now();
                let tokens = ocr.read(crop).expect("legacy ocr");
                let _ = read_number(&tokens, &settings);
                lt.push(t.elapsed().as_secs_f64() * 1000.0);
            }
        }
        let rm = median(&mut rt);
        roundel_medians.push(rm);
        if ocr.is_some() {
            let lm = median(&mut lt);
            legacy_medians.push(lm);
            eprintln!("{name}: roundel {rm:.1} ms, legacy {lm:.1} ms (median of {REPS})");
        } else {
            eprintln!("{name}: roundel {rm:.1} ms, legacy unavailable (no PP-OCRv4 models)");
        }
    }
    eprintln!(
        "aggregate over {} crops: roundel median {:.1} ms p90 {:.1} ms",
        roundel_medians.len(),
        median(&mut roundel_medians.clone()),
        p90(&mut roundel_medians.clone())
    );
    if !legacy_medians.is_empty() {
        eprintln!(
            "aggregate over {} crops: legacy median {:.1} ms p90 {:.1} ms",
            legacy_medians.len(),
            median(&mut legacy_medians.clone()),
            p90(&mut legacy_medians.clone())
        );
    }
}
