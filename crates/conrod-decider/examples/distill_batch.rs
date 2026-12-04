//! Batch teacher logit extractor & calibration runner for `conrod-decider:2b`.
//!
//! Usage:
//!   distill_batch <runtime-dir> <model.gguf> <mmproj.gguf> <in.jsonl> <out.jsonl> [max_pixels]
//!
//! Each line of `<in.jsonl>` is a JSON object containing at least:
//!   {"id": "...", "request": <conrod_core::decision::Request>, ...optional fields...}
//!
//! Each line of `<out.jsonl>` copies all input fields and adds:
//!   "teacher_temperature": <f64>,
//!   "teacher_logits": [[f32, ...], ...]   // one Vec<f32> per question in request order
//!
//! Optional env `DISTILL_PATH_MAP`: `;`-separated `FROM=TO` prefix pairs applied to every
//! image path of a request before decoding (the written row keeps the original paths);
//! a backslash in the remainder of a mapped path becomes `/`. Leading UTF-8 BOMs on
//! input lines are ignored.
//!
//! Supports resume: any `id` already present in `<out.jsonl>` is skipped.
use conrod_decider::*;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;
use std::time::Instant;

fn load_done_ids(out_path: &Path) -> HashSet<String> {
    let mut done = HashSet::new();
    let Ok(f) = File::open(out_path) else {
        return done;
    };
    for line in BufReader::new(f).lines().map_while(std::result::Result::ok) {
        if let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&line) {
            if let Some(id) = obj.get("id").and_then(|v| v.as_str()) {
                done.insert(id.to_string());
            }
        }
    }
    done
}

fn parse_path_map() -> Vec<(String, String)> {
    std::env::var("DISTILL_PATH_MAP")
        .unwrap_or_default()
        .split(';')
        .filter_map(|p| p.split_once('='))
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

fn map_path(map: &[(String, String)], p: &str) -> String {
    for (from, to) in map {
        if let Some(rest) = p.strip_prefix(from.as_str()) {
            return format!("{to}{}", rest.replace('\\', "/"));
        }
    }
    p.to_string()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 6 {
        eprintln!("Usage: distill_batch <runtime-dir> <model.gguf> <mmproj.gguf> <in.jsonl> <out.jsonl> [max_pixels]");
        std::process::exit(2);
    }
    let runtime = &args[1];
    let model = &args[2];
    let mmproj = &args[3];
    let in_path = Path::new(&args[4]);
    let out_path = Path::new(&args[5]);
    let max_pixels: u64 = args
        .get(6)
        .and_then(|s| s.parse().ok())
        .unwrap_or(DEFAULT_PIXELS);

    let done = load_done_ids(out_path);
    let in_file = File::open(in_path).expect("open input jsonl");
    let lines: Vec<String> = BufReader::new(in_file)
        .lines()
        .map_while(std::result::Result::ok)
        .map(|l| l.trim_start_matches('\u{feff}').to_string())
        .filter(|l| !l.trim().is_empty())
        .collect();
    let path_map = parse_path_map();
    let total = lines.len();
    println!(
        "[distill] input={} ({} rows, {} already done) max_pixels={}",
        in_path.display(),
        total,
        done.len(),
        max_pixels
    );

    let t_load = Instant::now();
    let paths = DeciderPaths::new(runtime, model, mmproj);
    let decider = Decider::load(
        &paths,
        &LoadOptions {
            device: Device::Auto,
            max_pixels,
            ..LoadOptions::default()
        },
    )
    .expect("load decider");
    println!(
        "[distill] loaded in {:.1}s on {:?}, temperature={}",
        t_load.elapsed().as_secs_f64(),
        decider.device.as_ref().map(|d| &d.name),
        decider.temperature
    );

    if let Some(parent) = out_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let out_file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(out_path)
        .expect("open output jsonl");
    let mut writer = BufWriter::new(out_file);

    let t0 = Instant::now();
    let mut processed = 0usize;
    let mut failed = 0usize;

    for line in &lines {
        let mut obj: Map<String, Value> = match serde_json::from_str(line) {
            Ok(Value::Object(m)) => m,
            _ => {
                failed += 1;
                continue;
            }
        };
        let id = obj
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if !id.is_empty() && done.contains(&id) {
            continue;
        }
        let req_val = match obj.get("request") {
            Some(v) => v.clone(),
            None => {
                failed += 1;
                continue;
            }
        };
        let mut req: Request = match serde_json::from_value(req_val) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("[warn] {id}: invalid request: {e}");
                failed += 1;
                continue;
            }
        };

        for img in req.images.iter_mut() {
            *img = map_path(&path_map, img);
        }
        match decider.logits(&req) {
            Ok(ordered_logits) => {
                let logits_vec: Vec<Vec<f32>> =
                    ordered_logits.iter().map(|(_, v)| v.clone()).collect();
                obj.insert(
                    "teacher_temperature".into(),
                    serde_json::json!(decider.temperature),
                );
                obj.insert("teacher_logits".into(), serde_json::json!(logits_vec));
                writeln!(writer, "{}", Value::Object(obj)).expect("write jsonl");
                processed += 1;
                if processed.is_multiple_of(10) {
                    writer.flush().ok();
                }
                if processed.is_multiple_of(50) {
                    let dt = t0.elapsed().as_secs_f64();
                    let rate = processed as f64 / dt.max(0.001);
                    let rem = total.saturating_sub(done.len() + processed);
                    let eta_min = (rem as f64 / rate.max(0.001)) / 60.0;
                    println!(
                        "[distill] {}/{} ({:.2} req/s, failed={}, ETA {:.1} min)",
                        done.len() + processed,
                        total,
                        rate,
                        failed,
                        eta_min
                    );
                }
            }
            Err(e) => {
                eprintln!("[warn] {id}: decider error: {e}");
                failed += 1;
            }
        }
    }
    writer.flush().ok();
    println!(
        "[distill] finished: newly_processed={} failed={} elapsed={:.1}s",
        processed,
        failed,
        t0.elapsed().as_secs_f64()
    );
}
