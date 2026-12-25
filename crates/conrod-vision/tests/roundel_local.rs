//! RoundelReader parity against the conrod-numbers v5 fixtures (mode ours),
//! plus a latency comparison against the legacy PP-OCR reader.
//!
//! Local-only: the photos and ONNX models are private and never enter the
//! repo. Set `CONROD_ROUNDEL_FIXTURES` (the fixtures folder, holding
//! `images/` and `expected/`) and `CONROD_ROUNDEL_MODELS` (holding
//! `number_det_v5.onnx` / `number_rec_v5.onnx`); without either, the test
//! prints why and returns.

use conrod_core::settings::Settings;
use conrod_vision::imageops::Rgb;
use conrod_vision::ocr::{read_number, Ocr};
use conrod_vision::roundel::{RoundelReader, CONSERVATIVE_THRESHOLD, DEFAULT_THRESHOLD};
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

fn fixtures_dir() -> Option<PathBuf> {
    std::env::var_os("CONROD_ROUNDEL_FIXTURES").map(PathBuf::from)
}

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

fn image_path(root: &Path, name: &str) -> PathBuf {
    [
        root.join("images").join(format!("{name}.jpg")),
        root.join(format!("{name}.jpg")),
        // PNG fallback (e.g. a PIL-decoded copy, for isolating JPEG-decoder
        // differences from pipeline differences).
        root.join("images").join(format!("{name}.png")),
        root.join(format!("{name}.png")),
    ]
    .into_iter()
    .find(|p| p.is_file())
    .unwrap_or_else(|| root.join("images").join(format!("{name}.jpg")))
}

fn load_crop(root: &Path, name: &str) -> Rgb {
    let path = image_path(root, name);
    if path.extension().is_some_and(|e| e == "png") {
        return Rgb::open(&path).unwrap_or_else(|e| panic!("{name}: cannot decode PNG: {e}"));
    }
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

#[test]
fn roundel_parity_ours_fixtures() {
    let (Some(root), Some(models)) = (fixtures_dir(), models_dir()) else {
        eprintln!("skipping roundel parity: set CONROD_ROUNDEL_FIXTURES and CONROD_ROUNDEL_MODELS");
        return;
    };
    let mut reader = RoundelReader::load(&models).expect("load roundel models");

    let mut hard_fails: Vec<String> = Vec::new();
    let mut soft_fails: Vec<String> = Vec::new();

    for name in NAMES {
        let Some(exp_path) = expected_path(&root, name) else {
            panic!("{name}: no expected JSON under {}", root.display());
        };
        let expected: Value = serde_json::from_str(
            &std::fs::read_to_string(&exp_path).expect("read expected fixture"),
        )
        .expect("parse expected fixture");
        let ours = &expected["ours"];
        let crop = load_crop(&root, name);
        let reading = reader.read(&crop).expect("roundel read");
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
                            format!(
                                "decision.{label}.read_list got {got_list:?} want {want_list:?}"
                            ),
                        );
                    }
                }
            }
        }

        let soft = SOFT.contains(&name);
        eprintln!(
            "{name}: {} worst box {:.3}px det_conf {:.4} crop_hw {:.0} conf_rel {:.2}% feat_other {:.2e} p {:.4} final {:?}",
            if fails.is_empty() { if soft { "SOFT-PASS" } else { "PASS" } } else if soft { "SOFT" } else { "FAIL" },
            worst.box_px, worst.det_conf, worst.crop_hw, worst.conf_rel * 100.0, worst.feat_other, worst.p,
            reading.choose(None, DEFAULT_THRESHOLD).map(|c| c.number),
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
        .map(|&n| (n.to_string(), load_crop(&root, n)))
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
