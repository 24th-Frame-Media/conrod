//! One-off diagnostic: score frames the photographer rated by eye with the
//! scan's own `cull_frame`, and print each step of the subject's edge-blur
//! rating beside the stars they gave. Reads the database READ-ONLY and the RAW
//! originals (never writes either). Not part of the app.
//!
//! cargo run --release -p conrod-engine --example starcheck -- <db> <job> <name>=<stars>...
//!
//! `name` is any part of the file name (`20261120_CHB_2926`); `stars` is the
//! photographer's own 1-5.

use conrod_core::settings::Settings;
use conrod_vision::detect::{self, Detector};
use conrod_vision::imageops::Rgb;
use conrod_vision::sharpness;
use rusqlite::Connection;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let db_path = args.first().ok_or("db path")?;
    let job: i64 = args.get(1).ok_or("job")?.parse().map_err(err)?;
    let db = Connection::open_with_flags(db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(err)?;
    let mut settings = Settings::default();
    if let Ok(stored) = db.query_row(
        "SELECT COALESCE(settings_json,'') FROM jobs WHERE id=?1",
        [job],
        |r| r.get::<_, String>(0),
    ) {
        if let Ok(map) = serde_json::from_str::<Map<String, Value>>(&stored) {
            settings = settings.apply(&map);
        }
    }
    let strictness = settings.effective_blur();
    let strict = sharpness::BlurStrictness::parse(&strictness);
    let model = conrod_engine::detector_model();
    // CPU: a training run usually holds the GPU while this is used.
    let mut loaded = Detector::load(&model, detect::Device::Cpu).map_err(err)?;
    // STARCHECK_REFINE=0 scores on the plain 960 pass, for old-vs-new runs.
    loaded.refine_big_boxes = std::env::var("STARCHECK_REFINE").map_or(true, |v| v != "0");
    println!("refine_big_boxes {}", loaded.refine_big_boxes);
    let detector = Mutex::new(loaded);
    let models: HashMap<String, conrod_core::ridge::SharpModel> = HashMap::new();
    let profile = conrod_core::profile::ScanProfile::parse(&settings.scan_profile);
    println!("starcheck: job {job} · strictness {strictness}");

    // `@file` reads name=stars lines (with `#` comments) from a file.
    let mut pairs: Vec<String> = Vec::new();
    for arg in &args[2..] {
        if let Some(file) = arg.strip_prefix('@') {
            let text = std::fs::read_to_string(file).map_err(err)?;
            for line in text.lines() {
                let line = line.split('#').next().unwrap_or("").trim();
                if !line.is_empty() {
                    pairs.push(line.to_string());
                }
            }
        } else {
            pairs.push(arg.clone());
        }
    }
    let mut rows: Vec<(String, u8, u8)> = Vec::new();
    for arg in &pairs {
        let (needle, want) = arg.split_once('=').ok_or("expected name=stars")?;
        let want: u8 = want.parse().map_err(err)?;
        let (path, stored): (String, Option<f64>) = db
            .query_row(
                "SELECT path, rating FROM images WHERE job_id=?1 AND path LIKE ?2",
                rusqlite::params![job, format!("%{needle}%")],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|e| format!("{needle}: {e}"))?;
        let result = conrod_engine::cull_frame(
            Path::new(&path),
            &detector,
            &settings,
            profile,
            &models,
            None,
            None,
            None,
            |_| {},
        )
        .map_err(|e| format!("{needle}: {e}"))?;
        let frame = conrod_io::raw::read(Path::new(&path)).map_err(err)?;
        let grey = Rgb::decode_jpeg(&frame.preview, 1)
            .map_err(err)?
            .orient(frame.orientation)
            .to_gray();
        let long = grey.width.max(grey.height);
        // The scan's boxes are in the frame's own pixels; the preview may be
        // smaller.
        let sx = grey.width as f64 / result.size.0.max(1) as f64;
        let sy = grey.height as f64 / result.size.1.max(1) as f64;
        println!(
            "\n{needle} · flaw {:?} · detail_edges {:?} (blurred under {}) · white {:?} black {:?}",
            result.flaw,
            result.census.detail_edges,
            conrod_engine::flaw::DETAIL_MIN_EDGES,
            result.census.white_clip,
            result.census.black_clip,
        );
        println!(
            "{needle} · you {want} · app {} stars · rating {:.3} (stored {:.3}) · whole {:.3} · af_sharpness {:?} · preview {}x{} frame {}x{}",
            result.stars,
            result.rating,
            stored.unwrap_or(f64::NAN),
            result.whole.unwrap_or(f64::NAN),
            result.af_sharpness.map(|s| (s * 1e3).round() / 1e3),
            grey.width,
            grey.height,
            result.size.0,
            result.size.1,
        );
        for s in &result.subjects {
            let b = [
                s.bbox[0] * sx,
                s.bbox[1] * sy,
                s.bbox[2] * sx,
                s.bbox[3] * sy,
            ];
            let blur = conrod_engine::subject_blur(&grey, b, long);
            let px = |v: f64, e: usize| (v.max(0.0) as usize).min(e);
            let e = conrod_vision::edgeblur::measure(
                &grey,
                Some([
                    px(b[0], grey.width),
                    px(b[1], grey.height),
                    px(b[2], grey.width),
                    px(b[3], grey.height),
                ]),
            );
            let dirs = e
                .dirs
                .map(|d| conrod_vision::edgeblur::at_reference(d, long));
            println!(
                "    dirs 0/45/90/135 deg: {:.2} {:.2} {:.2} {:.2} · edges {} · contrast {:.1} noise {:.2}",
                dirs[0], dirs[1], dirs[2], dirs[3], e.edges, e.contrast, e.noise
            );
            let r = |sigma: f64| sharpness::rating_from_blur(sigma, strict).unwrap_or(f64::NAN);
            println!(
                "  {} rating {:.3} · {} stars · bystander {} · box [{:.0},{:.0},{:.0},{:.0}] · sigma whole {:.2} ({:.3}) centre {:.2} ({:.3}) worst {:.2} ({:.3})",
                s.region_type,
                s.rating,
                s.stars,
                s.bystander,
                s.bbox[0],
                s.bbox[1],
                s.bbox[2],
                s.bbox[3],
                blur.whole,
                r(blur.whole),
                blur.centre,
                r(blur.centre),
                blur.worst,
                r(blur.worst),
            );
        }
        rows.push((needle.to_string(), want, result.stars));
    }
    println!("\nsummary (you / app):");
    for (name, want, got) in &rows {
        let mark = match (*got as i16) - (*want as i16) {
            0 => "ok",
            d if d > 0 => "app HIGH",
            _ => "app LOW",
        };
        println!("  {name}: {want} / {got}  {mark}");
    }
    Ok(())
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
