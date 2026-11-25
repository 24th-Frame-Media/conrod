//! Diagnostic: why do vehicle boxes miss the front of the car?
//!
//! Decodes the same image the scan feeds the detector (the CR3's embedded
//! JpgFromRaw, full size, oriented), runs the detector on the CPU and prints
//! raw pre-NMS candidates, post-NMS boxes, post-rules boxes, and the stored DB
//! box. Not part of the app.
//!
//!   boxprobe <db> <job> frames <CR3 path>...            detail per frame
//!   boxprobe <db> <job> sample <n> <outdir> [imgsz2]    prevalence + overlays
//!
//! The DB is opened read-only.

use conrod_core::settings::Settings;
use conrod_io::raw;
use conrod_vision::detect::{self, DetectOptions, Detector};
use conrod_vision::imageops::Rgb;
use rusqlite::Connection;
use serde_json::{Map, Value};
use std::path::Path;

type Cand = (usize, f32, [f64; 4]);

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let db_path = args.first().ok_or("db")?;
    let job: i64 = args.get(1).ok_or("job")?.parse().map_err(|e| format!("{e}"))?;
    let mode = args.get(2).ok_or("mode")?.as_str();
    let db = Connection::open_with_flags(
        format!("file:{db_path}?mode=ro"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|e| e.to_string())?;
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
    let options = conrod_engine::detect_options(&settings);
    let model = conrod_engine::detector_model();
    let mut detector = Detector::load(&model, detect::Device::Cpu)?;
    eprintln!(
        "model {} [{}] conf {} iou {} classes {:?} min_box {:.4} max {} pad {} dom {}",
        model.display(),
        detector.device,
        options.conf,
        options.iou,
        options.classes,
        options.min_box_fraction,
        options.max_per_frame,
        options.crop_padding,
        options.dominant_subject_fraction
    );
    match mode {
        "frames" => {
            for p in &args[3..] {
                frame_detail(&db, &mut detector, &options, p)?;
            }
        }
        "sample" => {
            let n: usize = args.get(3).ok_or("n")?.parse().map_err(|e| format!("{e}"))?;
            let out = args.get(4).ok_or("outdir")?;
            let big: usize = args
                .get(5)
                .map_or(Ok(1280), |v| v.parse())
                .map_err(|e| format!("{e}"))?;
            sample(&db, &mut detector, &options, job, n, out, big)?;
        }
        _ => return Err("mode: frames|sample".into()),
    }
    Ok(())
}

fn load(path: &str) -> Result<Rgb, String> {
    let mut f = raw::read(Path::new(path))?;
    let img = Rgb::decode_jpeg(&f.preview, 1)?.orient(f.orientation);
    f.preview.clear();
    Ok(img)
}

fn fmt(b: &[f64; 4]) -> String {
    format!(
        "[{:.0},{:.0},{:.0},{:.0}] w{:.0} h{:.0}",
        b[0],
        b[1],
        b[2],
        b[3],
        b[2] - b[0],
        b[3] - b[1]
    )
}

struct Stored {
    id: i64,
    bbox: [f64; 4],
    cls: String,
    conf: f64,
    bystander: Option<i64>,
}

fn stored_for(db: &Connection, path: &str) -> Result<(i64, i64, i64, Vec<Stored>), String> {
    let (iid, w, h): (i64, i64, i64) = db
        .query_row(
            "SELECT id, width, height FROM images WHERE path=?1 ORDER BY id DESC LIMIT 1",
            [path],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(|e| format!("{path}: {e}"))?;
    let mut st = db
        .prepare("SELECT id,x1,y1,x2,y2,cls,conf,bystander FROM detections WHERE image_id=?1 AND region_type='vehicle' ORDER BY conf DESC")
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([iid], |r| {
            Ok(Stored {
                id: r.get(0)?,
                bbox: [r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?],
                cls: r.get(5)?,
                conf: r.get(6)?,
                bystander: r.get(7)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok((iid, w, h, rows))
}

fn iou(a: &[f64; 4], b: &[f64; 4]) -> f64 {
    let ix = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0);
    let iy = (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    let i = ix * iy;
    let u = (a[2] - a[0]) * (a[3] - a[1]) + (b[2] - b[0]) * (b[3] - b[1]) - i;
    if u > 0.0 {
        i / u
    } else {
        0.0
    }
}

/// Class-wise greedy NMS, as detect.rs's decode does (input sorted by conf).
fn nms(found: &[Cand], thr: f64) -> Vec<Cand> {
    let mut kept: Vec<Cand> = Vec::new();
    for d in found {
        if kept.iter().all(|k| k.0 != d.0 || iou(&k.2, &d.2) <= thr) {
            kept.push(*d);
        }
    }
    kept
}

fn frame_detail(
    db: &Connection,
    detector: &mut Detector,
    options: &DetectOptions,
    path: &str,
) -> Result<(), String> {
    let img = load(path)?;
    let (iid, dbw, dbh, stored) = stored_for(db, path)?;
    println!("\n=== {path}");
    println!("image {}x{} (db {}x{}) image_id {iid}", img.width, img.height, dbw, dbh);
    for s in &stored {
        println!(
            "  STORED det {} {} conf {:.3} bystander {:?} {}",
            s.id,
            s.cls,
            s.conf,
            s.bystander,
            fmt(&s.bbox)
        );
    }
    for imgsz in [detect::IMGSZ, 1280] {
        println!("--- imgsz {imgsz}");
        let cands = detector.candidates(&img, &options.classes, 0.25, imgsz)?;
        println!("pre-NMS candidates >0.25: {}", cands.len());
        for c in cands.iter().take(12) {
            println!("  cand {} {:.3} {}", detect::class_name(c.0), c.1, fmt(&c.2));
        }
        let strong: Vec<&Cand> = cands.iter().filter(|c| c.1 >= 0.5).collect();
        if !strong.is_empty() {
            let x1 = strong.iter().map(|c| c.2[0]).fold(f64::MAX, f64::min);
            let x2 = strong.iter().map(|c| c.2[2]).fold(0.0, f64::max);
            println!("  extent of >=0.5 candidates: x {x1:.0}..{x2:.0} ({} cands)", strong.len());
        }
        let above: Vec<Cand> = cands.iter().copied().filter(|c| c.1 > options.conf).collect();
        for c in nms(&above, f64::from(options.iou)).iter().take(6) {
            println!("  nms  {} {:.3} {}", detect::class_name(c.0), c.1, fmt(&c.2));
        }
        let ruled = detector.detect_letterboxed(detect::letterbox_at(&img, imgsz), options)?;
        for d in &ruled {
            println!("  rule {} {:.3} {}", detect::class_name(d.class_id), d.conf, fmt(&d.bbox));
        }
        if imgsz == detect::IMGSZ {
            for c in detector.raw(&img, options)?.iter().take(6) {
                println!("  raw()  {} {:.3} {}", detect::class_name(c.0), c.1, fmt(&c.2));
            }
        }
    }
    Ok(())
}

type Sampled = (f64, String, Rgb, [f64; 4], Option<[f64; 4]>, Option<[f64; 4]>);

fn sample(
    db: &Connection,
    detector: &mut Detector,
    options: &DetectOptions,
    job: i64,
    n: usize,
    out: &str,
    big: usize,
) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let mut st = db
        .prepare(
            "SELECT i.path, d.id, d.x1,d.y1,d.x2,d.y2, d.conf FROM detections d JOIN images i ON i.id=d.image_id \
             WHERE i.job_id=?1 AND COALESCE(i.copy_of,0)=0 AND d.region_type='vehicle' AND COALESCE(d.bystander,0)=0 \
             ORDER BY i.taken_at, i.id",
        )
        .map_err(|e| e.to_string())?;
    let rows: Vec<(String, i64, [f64; 4], f64)> = st
        .query_map([job], |r| {
            Ok((r.get(0)?, r.get(1)?, [r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?], r.get(6)?))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    let total = rows.len();
    println!("main-subject vehicle detections in job {job}: {total}");
    println!("csv: file,det,w,h,conf,sx1,sx2,r960_x1,r960_x2,iou960,big_x1,big_x2,iou_big,envL,envR,extL_big,extR_big,extL_env,extR_env,sw");
    let mut results: Vec<Sampled> = Vec::new();
    for k in 0..n.min(total) {
        let idx = (((k as f64 + 0.5) * total as f64 / n as f64) as usize).min(total - 1);
        let (path, id, sb, sconf) = &rows[idx];
        let img = match load(path) {
            Ok(i) => i,
            Err(e) => {
                eprintln!("{path}: {e}");
                continue;
            }
        };
        let sw = sb[2] - sb[0];
        let best_of = |dets: &[detect::Detection]| -> Option<[f64; 4]> {
            dets.iter()
                .map(|d| d.bbox)
                .max_by(|a, b| iou(a, sb).total_cmp(&iou(b, sb)))
                .filter(|b| iou(b, sb) > 0.3)
        };
        let d960 = detector.detect_letterboxed(detect::letterbox(&img), options)?;
        let b960 = best_of(&d960);
        let dbig = detector.detect_letterboxed(detect::letterbox_at(&img, big), options)?;
        let bbig = best_of(&dbig);
        // Envelope: pre-NMS candidates (conf>=0.4) overlapping the stored box (IoU>0.5).
        let cands = detector.candidates(&img, &options.classes, 0.4, detect::IMGSZ)?;
        let env = cands
            .iter()
            .filter(|c| iou(&c.2, sb) > 0.5)
            .fold(None::<[f64; 2]>, |acc, c| {
                Some(match acc {
                    None => [c.2[0], c.2[2]],
                    Some(a) => [a[0].min(c.2[0]), a[1].max(c.2[2])],
                })
            });
        let ext = |b: &Option<[f64; 4]>| -> (f64, f64) {
            b.map_or((f64::NAN, f64::NAN), |b| ((sb[0] - b[0]) / sw, (b[2] - sb[2]) / sw))
        };
        let (el, er) = ext(&bbig);
        let (xl, xr) = env.map_or((f64::NAN, f64::NAN), |e| ((sb[0] - e[0]) / sw, (e[1] - sb[2]) / sw));
        println!(
            "{},{id},{},{},{:.3},{:.0},{:.0},{},{},{:.2},{},{},{:.2},{},{},{:.3},{:.3},{:.3},{:.3},{:.0}",
            Path::new(path).file_name().unwrap().to_string_lossy(),
            img.width,
            img.height,
            sconf,
            sb[0],
            sb[2],
            b960.map_or("".into(), |b| format!("{:.0}", b[0])),
            b960.map_or("".into(), |b| format!("{:.0}", b[2])),
            b960.map_or(0.0, |b| iou(&b, sb)),
            bbig.map_or("".into(), |b| format!("{:.0}", b[0])),
            bbig.map_or("".into(), |b| format!("{:.0}", b[2])),
            bbig.map_or(0.0, |b| iou(&b, sb)),
            env.map_or("".into(), |e| format!("{:.0}", e[0])),
            env.map_or("".into(), |e| format!("{:.0}", e[1])),
            el,
            er,
            xl,
            xr,
            sw
        );
        let worst = [el, er, xl, xr].into_iter().filter(|v| v.is_finite()).fold(0.0, f64::max);
        results.push((
            worst,
            Path::new(path).file_stem().unwrap().to_string_lossy().into_owned(),
            img,
            *sb,
            bbig,
            env.map(|e| [e[0], sb[1], e[1], sb[3]]),
        ));
    }
    results.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (worst, name, img, sb, bbig, env) in results.into_iter().take(12) {
        let file = format!("{out}/{name}_ext{:.0}.jpg", worst * 100.0);
        overlay(&img, &sb, bbig.as_ref(), env.as_ref(), &file)?;
        println!("overlay {file}");
    }
    Ok(())
}

/// Stored = red, imgsz-big result = green, pre-NMS envelope = yellow.
fn overlay(
    img: &Rgb,
    stored: &[f64; 4],
    big: Option<&[f64; 4]>,
    env: Option<&[f64; 4]>,
    file: &str,
) -> Result<(), String> {
    let scale = 1800.0 / img.width as f64;
    let (w, h) = (1800usize, (img.height as f64 * scale).round() as usize);
    let mut small = img.resize_cv2_linear(w, h);
    let mut rect = |b: &[f64; 4], c: [u8; 3], inset: usize| {
        let x1 = ((b[0] * scale) as usize).min(w - 1);
        let x2 = ((b[2] * scale) as usize).min(w - 1);
        let y1 = ((b[1] * scale) as usize).min(h - 1);
        let y2 = ((b[3] * scale) as usize).min(h - 1);
        for t in 0..3usize {
            for x in x1..=x2 {
                for y in [y1 + t + inset, y2.saturating_sub(t + inset)] {
                    let o = (y.min(h - 1) * w + x) * 3;
                    small.data[o..o + 3].copy_from_slice(&c);
                }
            }
            for y in y1..=y2 {
                for x in [x1 + t + inset, x2.saturating_sub(t + inset)] {
                    let o = (y * w + x.min(w - 1)) * 3;
                    small.data[o..o + 3].copy_from_slice(&c);
                }
            }
        }
    };
    if let Some(e) = env {
        rect(e, [255, 220, 0], 6);
    }
    if let Some(b) = big {
        rect(b, [0, 255, 0], 3);
    }
    rect(stored, [255, 0, 0], 0);
    let file = std::fs::File::create(file).map_err(|e| e.to_string())?;
    let mut enc =
        image::codecs::jpeg::JpegEncoder::new_with_quality(std::io::BufWriter::new(file), 82);
    enc.encode(&small.data, w as u32, h as u32, image::ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())
}