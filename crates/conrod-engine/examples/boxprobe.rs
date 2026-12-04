//! Diagnostic: why do vehicle boxes miss the front of the car?
//!
//! Decodes the same image the scan feeds the detector (the CR3's embedded
//! JpgFromRaw, full size, oriented), runs the detector on the CPU and prints
//! raw pre-NMS candidates, post-NMS boxes, post-rules boxes, and the stored DB
//! box. Not part of the app.
//!
//!   boxprobe <db> <job> frames <CR3 path>...            detail per frame
//!   boxprobe <db> <job> sample <n> <outdir> [imgsz2]    prevalence + overlays
//!   boxprobe <db> <job> compare <outdir> <name>...      old vs new (big-box) box, timing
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
    let job: i64 = args
        .get(1)
        .ok_or("job")?
        .parse()
        .map_err(|e| format!("{e}"))?;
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
            let n: usize = args
                .get(3)
                .ok_or("n")?
                .parse()
                .map_err(|e| format!("{e}"))?;
            let out = args.get(4).ok_or("outdir")?;
            let big: usize = args
                .get(5)
                .map_or(Ok(1280), |v| v.parse())
                .map_err(|e| format!("{e}"))?;
            sample(&db, &mut detector, &options, job, n, out, big)?;
        }
        "compare" => {
            let out = args.get(3).ok_or("outdir")?;
            compare(&db, &mut detector, &options, job, out, &args[4..])?;
        }
        _ => return Err("mode: frames|sample|compare".into()),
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
    println!(
        "image {}x{} (db {}x{}) image_id {iid}",
        img.width, img.height, dbw, dbh
    );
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
            println!(
                "  cand {} {:.3} {}",
                detect::class_name(c.0),
                c.1,
                fmt(&c.2)
            );
        }
        let strong: Vec<&Cand> = cands.iter().filter(|c| c.1 >= 0.5).collect();
        if !strong.is_empty() {
            let x1 = strong.iter().map(|c| c.2[0]).fold(f64::MAX, f64::min);
            let x2 = strong.iter().map(|c| c.2[2]).fold(0.0, f64::max);
            println!(
                "  extent of >=0.5 candidates: x {x1:.0}..{x2:.0} ({} cands)",
                strong.len()
            );
        }
        let above: Vec<Cand> = cands
            .iter()
            .copied()
            .filter(|c| c.1 > options.conf)
            .collect();
        for c in nms(&above, f64::from(options.iou)).iter().take(6) {
            println!(
                "  nms  {} {:.3} {}",
                detect::class_name(c.0),
                c.1,
                fmt(&c.2)
            );
        }
        let ruled = detector.detect_letterboxed(detect::letterbox_at(&img, imgsz), options)?;
        for d in &ruled {
            println!(
                "  rule {} {:.3} {}",
                detect::class_name(d.class_id),
                d.conf,
                fmt(&d.bbox)
            );
        }
        if imgsz == detect::IMGSZ {
            for c in detector.raw(&img, options)?.iter().take(6) {
                println!(
                    "  raw()  {} {:.3} {}",
                    detect::class_name(c.0),
                    c.1,
                    fmt(&c.2)
                );
            }
        }
    }
    Ok(())
}

/// (worst extension, path, stored box, new box, 640 proxy box). Frames are
/// reloaded for the overlays: holding 200 full-size frames needs ~19 GB.
type Sampled = (f64, String, [f64; 4], Option<[f64; 4]>, Option<[f64; 4]>);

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
            Ok((
                r.get(0)?,
                r.get(1)?,
                [r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?],
                r.get(6)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    let total = rows.len();
    println!("main-subject vehicle detections in job {job}: {total}");
    println!("csv: file,det,w,h,conf,sx1,sx2,r960_x1,r960_x2,iou960,big_x1,big_x2,iou_big,envL,envR,extL_big,extR_big,extL_env,extR_env,sw,n_x1,n_x2,newL,newR");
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
        let dnew = detector.detect(&img, options)?;
        let bnew = best_of(&dnew);
        let (nl, nr) = match (bnew, bbig) {
            (Some(n), Some(p)) => ((n[0] - p[0]) / (n[2] - n[0]), (p[2] - n[2]) / (n[2] - n[0])),
            _ => (f64::NAN, f64::NAN),
        };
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
            b.map_or((f64::NAN, f64::NAN), |b| {
                ((sb[0] - b[0]) / sw, (b[2] - sb[2]) / sw)
            })
        };
        let (el, er) = ext(&bbig);
        let (xl, xr) = env.map_or((f64::NAN, f64::NAN), |e| {
            ((sb[0] - e[0]) / sw, (e[1] - sb[2]) / sw)
        });
        println!(
            "{},{id},{},{},{:.3},{:.0},{:.0},{},{},{:.2},{},{},{:.2},{},{},{:.3},{:.3},{:.3},{:.3},{:.0},{},{},{:.3},{:.3}",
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
            sw,
            bnew.map_or("".into(), |b| format!("{:.0}", b[0])),
            bnew.map_or("".into(), |b| format!("{:.0}", b[2])),
            nl,
            nr
        );
        let worst = [el, er, xl, xr]
            .into_iter()
            .filter(|v| v.is_finite())
            .fold(0.0, f64::max);
        results.push((worst, path.clone(), *sb, bnew, bbig));
    }
    results.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (worst, path, sb, bbig, env) in results.into_iter().take(12) {
        let name = Path::new(&path)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let img = load(&path)?;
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
    enc.encode(
        &small.data,
        w as u32,
        h as u32,
        image::ExtendedColorType::Rgb8,
    )
    .map_err(|e| e.to_string())
}
/// Old (960 only, as stored) against new (big-box second look) for named
/// frames: every kept box of both, the main stored box, per-pass timing, and
/// an overlay (red = old box, green = new) in `out`.
fn compare(
    db: &Connection,
    detector: &mut Detector,
    options: &DetectOptions,
    job: i64,
    out: &str,
    names: &[String],
) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    println!("name,old_x1,old_x2,new_x1,new_x2,old_w,new_w,gain_px,gain_pct_of_old,old_ms,new_ms,refined");
    for name in names {
        let path: String = db
            .query_row(
                "SELECT path FROM images WHERE job_id=?1 AND path LIKE ?2",
                rusqlite::params![job, format!("%{name}%")],
                |r| r.get(0),
            )
            .map_err(|e| format!("{name}: {e}"))?;
        let img = load(&path)?;
        let (_, _, _, stored) = stored_for(db, &path)?;
        // Time each twice (first run warms the session) and keep the second.
        let time = |detector: &mut Detector,
                    refine: bool|
         -> Result<(Vec<detect::Detection>, f64), String> {
            detector.refine_big_boxes = refine;
            let mut last = (Vec::new(), 0.0);
            for _ in 0..2 {
                let t = std::time::Instant::now();
                let d = detector.detect(&img, options)?;
                last = (d, t.elapsed().as_secs_f64() * 1000.0);
            }
            Ok(last)
        };
        let (old, old_ms) = time(detector, false)?;
        let (new, new_ms) = time(detector, true)?;
        detector.refine_big_boxes = true;
        let vehicles = |d: &[detect::Detection]| -> Vec<detect::Detection> {
            d.iter()
                .filter(|x| detect::VEHICLES.contains(&x.class_id))
                .cloned()
                .collect()
        };
        let (old_v, new_v) = (vehicles(&old), vehicles(&new));
        println!(
            "# {name} {}x{} stored: {}",
            img.width,
            img.height,
            stored
                .iter()
                .map(|s| format!("det{} bys{:?} {}", s.id, s.bystander, fmt(&s.bbox)))
                .collect::<Vec<_>>()
                .join(" | ")
        );
        for (k, o) in old_v.iter().enumerate() {
            // the new box that stands where this old one stood
            let n = new_v
                .iter()
                .max_by(|a, b| iou(&a.bbox, &o.bbox).total_cmp(&iou(&b.bbox, &o.bbox)))
                .filter(|n| iou(&n.bbox, &o.bbox) > 0.3);
            let ow = o.bbox[2] - o.bbox[0];
            match n {
                Some(n) => {
                    let nw = n.bbox[2] - n.bbox[0];
                    println!(
                        "{name}#{k},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{:.0},{:.1},{:.0},{:.0},{}",
                        o.bbox[0],
                        o.bbox[2],
                        n.bbox[0],
                        n.bbox[2],
                        ow,
                        nw,
                        nw - ow,
                        100.0 * (nw - ow) / ow,
                        old_ms,
                        new_ms,
                        (nw - ow).abs() > 1.0 || (n.bbox[1] - o.bbox[1]).abs() > 1.0
                    );
                    if k == 0
                        || stored
                            .iter()
                            .any(|s| iou(&s.bbox, &o.bbox) > 0.9 && s.bystander.unwrap_or(0) == 0)
                    {
                        let stem = Path::new(&path)
                            .file_stem()
                            .unwrap()
                            .to_string_lossy()
                            .into_owned();
                        overlay(
                            &img,
                            &o.bbox,
                            Some(&n.bbox),
                            None,
                            &format!("{out}/{stem}_k{k}.jpg"),
                        )?;
                    }
                }
                None => println!(
                    "{name}#{k},{:.0},{:.0},LOST,,{:.0},,,,{:.0},{:.0},",
                    o.bbox[0], o.bbox[2], ow, old_ms, new_ms
                ),
            }
        }
        for n in &new_v {
            if !old_v.iter().any(|o| iou(&n.bbox, &o.bbox) > 0.3) {
                println!("{name}#NEW,,,{:.0},{:.0}", n.bbox[0], n.bbox[2]);
            }
        }
    }
    Ok(())
}
