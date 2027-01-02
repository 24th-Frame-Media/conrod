//! Re-measure an album with the sharpness models as they stand now.
//!
//! The scan keeps each subject's 18 focus features and its hand-built score
//! (`heuristic`), so a newly trained model can be applied to an old album without
//! touching a photograph: features through the model, then the framing penalty
//! and the cull decision exactly as `cull_frame` makes them. The frame size
//! and box are stored alongside the features, so the framing factor is
//! computed fresh rather than guessed back out of the old rating.
//!
//! What a model cannot change is left alone: the features themselves, and the
//! pan / background / sharp-end facts, which come from the hand-built measure.
//! Hand stars, rejects and reviews are in other columns and are never written.
use crate::afsubject;
use crate::desktop::{rows, Desktop, Result};
use crate::err;
use crate::library::require_job;
use crate::lock;
use crate::operations::{launch, settings};
use crate::passes::pick_of_pass;
use conrod_core::{
    framing, profile::ShootPreset, ridge::SharpModel, settings::Settings, tasks::Task,
};
use conrod_vision::sharpness;
use rayon::prelude::*;
use rusqlite::params;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

/// What the scan stored about one subject.
pub struct Stored<'a> {
    pub region: &'a str,
    /// Frame pixels, as detected.
    pub bbox: [f64; 4],
    pub frame: (i64, i64),
    pub features: &'a [f64],
    /// The hand-built focus score.
    pub heuristic: f64,
    pub panning: bool,
    /// The scan's synthetic rider-on-animal subject (`RIDER_CLASS`): culled on
    /// the star floor alone, never as a person.
    pub rider: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub sharpness: f64,
    pub sharpness_verdict: &'static str,
    pub rating: f64,
    pub rating_verdict: &'static str,
    pub cull_reason: String,
}

/// The focus score, rating, verdicts and cull decision for one stored subject.
pub fn remeasure(s: &Stored, model: Option<&SharpModel>, cfg: &Settings) -> Outcome {
    let learned = model
        .filter(|_| !s.features.is_empty())
        .and_then(|m| sharpness::learned_score(m, s.features));
    let score = learned.unwrap_or(s.heuristic);
    let edges = if s.region == "vehicle" {
        framing::assess(Some(s.bbox), s.frame.0, s.frame.1)
    } else {
        framing::Framing::default()
    };
    let deliver_most = ShootPreset::parse(&cfg.scan_profile).policy().deliver_most;
    // Composition orders sharp frames, it never marks one down: a sharp car
    // that touches the frame edge keeps its focus rating (0944: 0.763 sharp,
    // one edge cut, read 2 stars and was culled). The cut sides stay in the
    // stored framing and rank the burst instead.
    let rating = score;
    let verdict = sharpness::rating_for(rating, cfg.sharp_at, cfg.blurred_below);
    let stars = sharpness::stars_for(rating);
    // The scan's own decisions, one function each (`lib.rs`): a re-score must
    // cull what a scan culls.
    let cull_reason = if s.rider {
        crate::rider_cull_reason(stars, cfg)
    } else {
        crate::subject_cull_reason(
            cfg,
            deliver_most,
            stars,
            verdict,
            s.panning,
            edges.cut_off().then(|| framing::describe(&edges)),
        )
    };
    Outcome {
        sharpness: score,
        sharpness_verdict: sharpness::verdict_for(score, cfg.sharp_at, cfg.blurred_below),
        rating,
        rating_verdict: verdict,
        cull_reason,
    }
}

/// The models trained so far, by region.
fn load_models(d: &Desktop) -> HashMap<&'static str, SharpModel> {
    ["vehicle", "person"]
        .into_iter()
        .filter_map(|region| {
            let text = std::fs::read_to_string(crate::region_training::path(d, region)).ok()?;
            Some((region, serde_json::from_str(&text).ok()?))
        })
        .collect()
}

/// The action: re-read every photo, re-measure each stored subject and each
/// subject-less frame from the pixels, then derive ratings, verdicts and keepers.
///
/// It re-reads pixels on purpose: a threshold change (the pan sharp-share cap,
/// a new strictness) cannot be applied from stored scores alone, and a photographer
/// who asks for a re-score expects the numbers on screen to change. The stored
/// boxes are kept, so nothing is re-detected and no hand work is lost.
pub fn rescore(d: &Arc<Desktop>, job: i64) -> Result<Value> {
    require_job(d, job)?;
    if !d.status()["activeJob"].is_null() {
        return Err("A scan is running. Stop it first.".into());
    }
    let cfg = settings(d, job)?;
    launch(d, job, "Re-scoring", move |d, stop, task| {
        let unread = remeasure_pixels(d, job, &cfg, stop, task)?;
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let (subjects, changed, skipped, keepers) = run(d, job, &cfg, stop, task)?;
        task.detail(format!(
            "Re-scored {subjects} subjects ({changed} changed, {skipped} kept as stored), {unread} photos unread, {keepers} keepers"
        ));
        Ok(())
    })
}

/// The action: read every photo of the album again and re-measure each stored
/// subject, as a background operation.
pub fn rescan(d: &Arc<Desktop>, job: i64) -> Result<Value> {
    require_job(d, job)?;
    if !d.status()["activeJob"].is_null() {
        return Err("A scan is running. Stop it first.".into());
    }
    let cfg = settings(d, job)?;
    launch(d, job, "Rescanning", move |d, stop, task| {
        lock(&d.worklog).begin(job);
        let unread = remeasure_pixels(d, job, &cfg, stop, task)?;
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let (subjects, changed, skipped, keepers) = run(d, job, &cfg, stop, task)?;
        task.detail(format!(
            "Rescanned the album: {subjects} subjects ({changed} changed, {skipped} kept as stored), {unread} photos unread, {keepers} keepers"
        ));
        Ok(())
    })
}

/// Re-measure the focus features of each stored subject from the image's pixels,
/// exactly as `cull_frame` measures a detection, but inside the boxes already
/// stored: nothing is re-detected, so no row is replaced and no hand work (stars,
/// rejects, reviews, numbers, attributes, people) can be lost. Only `features`,
/// `heuristic`, `panning` and `sharp_end` (and the whole-frame sharpness) are
/// written; `run` then derives the ratings, verdicts and cull reasons from them.
/// Returns how many photos could not be read (moved or deleted originals).
pub(crate) fn remeasure_pixels(
    d: &Desktop,
    job: i64,
    cfg: &Settings,
    stop: &AtomicBool,
    task: &Task,
) -> Result<usize> {
    let images = rows(
        &lock(&d.reader),
        "SELECT id, path, width, height, sharpness, flaw, af_x1, af_y1, af_x2, af_y2 FROM images WHERE job_id=? AND status='done' AND COALESCE(copy_of,0)=0 ORDER BY id",
        [job],
    )?;
    let subjects = rows(
        &lock(&d.reader),
        "SELECT d.id, d.image_id, d.x1, d.y1, d.x2, d.y2, COALESCE(d.region_type,'vehicle') AS region, d.cls, COALESCE(d.bystander,0) AS bystander FROM detections d JOIN images i ON i.id=d.image_id WHERE i.job_id=? AND COALESCE(d.region_type,'vehicle') NOT IN ('face','eye')",
        [job],
    )?;
    let mut by_image: HashMap<i64, Vec<&Value>> = HashMap::new();
    for s in &subjects {
        by_image
            .entry(s["image_id"].as_i64().unwrap_or_default())
            .or_default()
            .push(s);
    }
    let total = images.len() as u64;
    task.progress(0, total);
    task.detail(format!("Reading {total} photos"));
    let (next, done, unread) = (
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
    );
    // The album's own worker setting decides, not a private copy of the default.
    let workers = cfg.cull_workers() as usize;
    let preset = ShootPreset::parse(&cfg.scan_profile);
    let workflow = preset.workflow(cfg);
    let pan_ok = preset.pan_compatible();
    let frame_focal = workflow.uses_frame_focal_sharpness();
    let (models, lanes) = (load_models(d), cfg.lanes());
    let failed = AtomicBool::new(false);
    let first_error: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let n = next.fetch_add(1, Ordering::Relaxed);
                if n >= images.len() || stop.load(Ordering::Relaxed) || failed.load(Ordering::Relaxed)
                {
                    return;
                }
                let image = &images[n];
                let id = image["id"].as_i64().unwrap_or_default();
                let path = std::path::Path::new(image["path"].as_str().unwrap_or_default());
                let empty = Vec::new();
                match measure_frame(
                    path,
                    by_image.get(&id).unwrap_or(&empty),
                    af_box(image),
                    cfg,
                    pan_ok,
                    frame_focal,
                ) {
                    Ok(m) => {
                        // One transaction per frame: a failure part-way leaves
                        // the frame as it was, not half re-measured.
                        let saved = (|| -> Result<()> {
                            let db = lock(&d.db);
                            let tx = db.unchecked_transaction().map_err(err)?;
                            for (det, focus) in &m.subjects {
                                let features =
                                    serde_json::to_string(&focus.features).map_err(err)?;
                                tx.execute(
                                    "UPDATE detections SET features=?,heuristic=?,panning=?,sharp_end=? WHERE id=?",
                                    params![features, focus.heuristic, focus.panning, focus.sharp_end, det],
                                )
                                .map_err(err)?;
                            }
                            // Written even when empty: a frame that is no longer a
                            // pan must not keep its old share, nor a frame that
                            // gained a subject its old whole-frame score.
                            // A subject nothing could judge is neither rated nor
                            // culled (the scan leaves it out): its measures go.
                            for det in &m.unmeasured {
                                tx.execute(
                                    "UPDATE detections SET heuristic=NULL,rating=NULL,sharpness=NULL,rating_verdict=NULL,sharpness_verdict=NULL,cull_reason=NULL WHERE id=?",
                                    params![det],
                                )
                                .map_err(err)?;
                            }
                            tx.execute(
                                "UPDATE images SET sharpness=COALESCE(?,sharpness),sharpness_whole=?,pan_share=?,detail_edges=?,white_clip=?,black_clip=?,obstructed=?,shadow_clip=COALESCE(?,shadow_clip) WHERE id=?",
                                params![
                                    m.sharpness,
                                    m.whole_raw,
                                    m.pan_share,
                                    m.census.detail_edges,
                                    m.census.white_clip,
                                    m.census.black_clip,
                                    m.census.obstructed.map(|v| v as i64),
                                    m.shadow_clip,
                                    id
                                ],
                            )
                            .map_err(err)?;
                            // A frame whose every stored subject was unmeasurable
                            // reads as the subject-less frame it is.
                            if m.subjects.is_empty() && !m.unmeasured.is_empty() {
                                tx.execute(
                                    "UPDATE images SET rating=COALESCE(?,rating) WHERE id=?",
                                    params![m.sharpness, id],
                                )
                                .map_err(err)?;
                            }
                            if m.af_present {
                                write_af_call(&tx, id, m.af_sharpness, m.af_parks_vehicles)?;
                            }
                            tx.commit().map_err(err)
                        })();
                        if let Err(e) = saved {
                            lock(&first_error).get_or_insert(e);
                            failed.store(true, Ordering::Relaxed);
                            return;
                        }
                        let subjects = by_image.get(&id).unwrap_or(&empty);
                        d.finished(
                            job,
                            crate::worklog::Kind::Photo,
                            id,
                            rated_now(image, subjects, &m, &models, &lanes, cfg, frame_focal),
                        );
                    }
                    Err(_) => {
                        unread.fetch_add(1, Ordering::Relaxed);
                    }
                }
                task.progress(done.fetch_add(1, Ordering::Relaxed) as u64 + 1, total);
            });
        }
    });
    if let Some(e) = first_error.into_inner().unwrap_or_else(|e| e.into_inner()) {
        return Err(format!("Could not save the re-measured scores: {e}"));
    }
    Ok(unread.into_inner())
}

/// What a photo that was just measured comes out as, by the rules [`run`] will
/// store it with: the scan page shows it while the album is still being read.
fn rated_now(
    image: &Value,
    subjects: &[&Value],
    m: &Measures,
    models: &HashMap<&'static str, SharpModel>,
    lanes: &conrod_core::profile::Lanes,
    cfg: &Settings,
    frame_focal: bool,
) -> Value {
    if frame_focal {
        let base = m
            .sharpness
            .or_else(|| image["sharpness"].as_f64())
            .unwrap_or(0.0);
        let rescued = afsubject::rescue(base, m.af_sharpness);
        let flaw = image["flaw"]
            .as_str()
            .and_then(crate::flaw::Flaw::parse)
            .filter(|f| *f != crate::flaw::Flaw::Obstructed);
        let rating = flaw.map_or(rescued, |f| rescued.min(f.cap()));
        return json!({
            "stars": sharpness::stars_for(rating),
            "verdict": sharpness::verdict_for(rating, cfg.sharp_at, cfg.blurred_below),
            "panning": false,
        });
    }
    let size = |k: &str| image[k].as_i64().unwrap_or_default();
    let rated: Vec<(&str, [f64; 4], f64)> = m
        .subjects
        .iter()
        .filter_map(|(id, focus)| {
            let s = subjects.iter().find(|s| s["id"].as_i64() == Some(*id))?;
            let region = s["region"].as_str().unwrap_or("vehicle");
            // What the camera focused outside of is not what the photo is of.
            let aside = s["bystander"].as_i64() == Some(1)
                || m.af_sharpness.is_some()
                || (m.af_parks_vehicles && region == "vehicle")
                || (region == "person" && !lanes.people && !lanes.animals);
            if aside {
                return None;
            }
            let bbox = ["x1", "y1", "x2", "y2"].map(|k| s[k].as_f64().unwrap_or_default());
            let outcome = remeasure(
                &Stored {
                    region,
                    bbox,
                    frame: (size("width"), size("height")),
                    features: &focus.features,
                    heuristic: focus.heuristic,
                    panning: focus.panning,
                    rider: s["cls"].as_str() == Some(crate::RIDER_CLASS),
                },
                models.get(region),
                cfg,
            );
            Some((region, bbox, outcome.rating))
        })
        .collect();
    let panning = m.subjects.iter().any(|(_, focus)| focus.panning);
    let rating = crate::final_frame_rating(
        lanes,
        &rated,
        m.sharpness.or_else(|| image["sharpness"].as_f64()),
        panning,
        m.pan_share,
        m.af_sharpness,
        image["flaw"].as_str().and_then(crate::flaw::Flaw::parse),
    );
    json!({
        "stars": sharpness::stars_for(rating),
        "verdict": sharpness::verdict_for(rating, cfg.sharp_at, cfg.blurred_below),
        "panning": panning,
    })
}

/// Store what the AF area means for one frame: its rating when it is the
/// subject (NULL otherwise), and the bystander marks that follow from it. Only
/// marks this rule made (`af_bystander` 1) are ever taken back, and a detection
/// a person has marked or unmarked (`af_bystander` 0, or a bystander set before
/// this rule existed) is never touched, so hand work survives a re-measure.
fn write_af_call(
    tx: &rusqlite::Connection,
    image: i64,
    subject: Option<f64>,
    park_vehicles: bool,
) -> Result<()> {
    tx.execute(
        "UPDATE images SET af_sharpness=? WHERE id=?",
        params![subject, image],
    )
    .map_err(err)?;
    if subject.is_some() {
        tx.execute(
            "UPDATE detections SET bystander=1,af_bystander=1,cull_reason=NULL \
             WHERE image_id=? AND af_bystander IS NULL AND COALESCE(bystander,0)=0 \
               AND COALESCE(region_type,'vehicle') NOT IN ('face','eye')",
            [image],
        )
        .map_err(err)?;
    } else if park_vehicles {
        tx.execute(
            "UPDATE detections SET bystander=0,af_bystander=NULL \
             WHERE image_id=? AND af_bystander=1 AND COALESCE(region_type,'vehicle')<>'vehicle' \
               AND COALESCE(region_type,'vehicle') NOT IN ('face','eye')",
            [image],
        )
        .map_err(err)?;
        tx.execute(
            "UPDATE detections SET bystander=1,af_bystander=1,cull_reason=NULL \
             WHERE image_id=? AND COALESCE(region_type,'vehicle')='vehicle' \
             AND af_bystander IS NULL AND COALESCE(bystander,0)=0",
            [image],
        )
        .map_err(err)?;
    } else {
        tx.execute(
            "UPDATE detections SET bystander=0,af_bystander=NULL \
             WHERE image_id=? AND af_bystander=1 \
               AND COALESCE(region_type,'vehicle') NOT IN ('face','eye')",
            [image],
        )
        .map_err(err)?;
    }
    Ok(())
}

/// Read the camera's AF area against each visible frame's stored detections
/// and keep the verdict: `images.af_sharpness` and the bystander marks (see
/// `afsubject`).
///
/// Geometry decides first, from the boxes already in the database: a frame
/// whose AF area is held by a detection, or is a zone covering much of the
/// frame, needs no pixels. A frame whose AF centre is outside every detection
/// (or that has none) is read, and the box measured on the upright preview's
/// native luma exactly as `cull_frame` measures a detected subject, rated with
/// the album's effective strictness. This is the backfill of an album scanned
/// before the scan did it itself.
///
/// Returns `(measured, unread)`: how many frames took a score, and how many
/// could not be read (moved or deleted originals). A frame it cannot read keeps
/// the score it already had -- the old score of that same AF box is still a
/// better answer than none -- while a box that measures to nothing is NULLed.
pub(crate) fn measure_af_frames(
    d: &Desktop,
    job: i64,
    cfg: &Settings,
    task: &Task,
) -> Result<(usize, usize)> {
    let images = rows(
        &lock(&d.reader),
        "SELECT id,path,width,height,af_x1,af_y1,af_x2,af_y2 FROM images WHERE job_id=? \
         AND status='done' AND COALESCE(copy_of,0)=0 AND af_x1 IS NOT NULL \
         AND af_y1 IS NOT NULL AND af_x2 IS NOT NULL AND af_y2 IS NOT NULL ORDER BY id",
        [job],
    )?;
    let stored = rows(
        &lock(&d.reader),
        "SELECT d.image_id, d.x1, d.y1, d.x2, d.y2, COALESCE(d.region_type,'vehicle') AS region, \
         COALESCE(d.cls,'') AS cls FROM detections d JOIN images i ON i.id=d.image_id \
         WHERE i.job_id=? AND COALESCE(d.region_type,'vehicle') IN ('vehicle','person')",
        [job],
    )?;
    let mut dets: HashMap<i64, Vec<afsubject::Detection<'_>>> = HashMap::new();
    for s in &stored {
        dets.entry(s["image_id"].as_i64().unwrap_or_default())
            .or_default()
            .push(afsubject::Detection {
                region_type: s["region"].as_str().unwrap_or("vehicle"),
                class: s["cls"].as_str().unwrap_or(""),
                bbox: ["x1", "y1", "x2", "y2"].map(|k| s[k].as_f64().unwrap_or_default()),
            });
    }
    // (id, frame, whether the geometry makes the AF area a candidate subject).
    let mut to_read = Vec::new();
    let mut not_subject = Vec::new();
    // One header read per RAW, all lanes at once, instead of one at a time.
    let kinds: Vec<_> = images
        .par_iter()
        .map(|row| {
            frame_kind(std::path::Path::new(
                row["path"].as_str().unwrap_or_default(),
            ))
        })
        .collect();
    for (row, kind) in images.iter().zip(kinds) {
        let id = row["id"].as_i64().unwrap_or_default();
        let (w, h) = (
            row["width"].as_f64().unwrap_or_default(),
            row["height"].as_f64().unwrap_or_default(),
        );
        let frac =
            ["af_x1", "af_y1", "af_x2", "af_y2"].map(|key| row[key].as_f64().unwrap_or_default());
        let area = [frac[0] * w, frac[1] * h, frac[2] * w, frac[3] * h];
        let held_dets = dets.get(&id).map_or(&[][..], Vec::as_slice);
        let held: Vec<[f64; 4]> = held_dets.iter().map(|d| d.bbox).collect();
        let af_area = afsubject::FocusArea { area, kind };
        // A grid's union is stored like a point's box; the makernote says which
        // it is, so the gate can be applied here as at scan time.
        let candidate = w > 0.0
            && h > 0.0
            && afsubject::geometry(af_area, (w as usize, h as usize), &held) == Some(true);
        if candidate {
            to_read.push((id, row, frac));
        } else {
            let park_vehicles = w > 0.0
                && h > 0.0
                && afsubject::af_parks_vehicles(Some(af_area), (w as usize, h as usize), held_dets);
            not_subject.push((id, park_vehicles));
        }
    }
    let total = to_read.len() as u64;
    task.progress(0, total);
    task.detail(format!(
        "Measuring {total} frames inside the focus area (off every detected subject)"
    ));
    let strictness = cfg.effective_blur();
    let done = AtomicUsize::new(0);
    let results: Vec<(i64, Result<Option<f64>>)> = to_read
        .par_iter()
        .map(|(id, row, area)| {
            let path = std::path::Path::new(row["path"].as_str().unwrap_or_default());
            let result = af_rating(path, *area, &strictness);
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            task.progress(n as u64, total);
            (*id, result)
        })
        .collect();
    let db = lock(&d.db);
    let tx = db.unchecked_transaction().map_err(err)?;
    let (mut measured, mut unread) = (0, 0);
    for &(id, park_vehicles) in &not_subject {
        write_af_call(&tx, id, None, park_vehicles)?;
    }
    for (id, result) in &results {
        match result {
            Ok(Some(score)) => {
                measured += 1;
                write_af_call(&tx, *id, Some(*score), false)?;
            }
            Ok(None) => write_af_call(&tx, *id, None, false)?,
            Err(_) => unread += 1,
        }
    }
    tx.commit().map_err(err)?;
    Ok((measured, unread))
}

/// Whether a frame's makernote names a focus grid rather than one point. Only
/// the record's kind is needed here, not its box: the box is already stored.
/// A file that cannot be read again is taken as a point, so its stored box
/// behaves as it did before grids were read at all.
fn frame_kind(path: &std::path::Path) -> conrod_io::af::AreaKind {
    use conrod_io::af::AreaKind;
    conrod_io::raw::af_header(path)
        .ok()
        .and_then(|h| h.af)
        .map_or(AreaKind::Point, |af| {
            if af.names_grid() {
                AreaKind::Grid
            } else {
                AreaKind::Point
            }
        })
}

/// One AF box's edge-blur rating, on the upright preview's native luma. The box
/// is fractions of the upright frame, the space `af::read` returns.
fn af_rating(path: &std::path::Path, area: [f64; 4], strictness: &str) -> Result<Option<f64>> {
    let frame = conrod_io::raw::read(path)?;
    let image =
        conrod_vision::imageops::Rgb::decode_jpeg(&frame.preview, 1)?.orient(frame.orientation);
    let grey = image.to_gray();
    let (fw, fh) = (grey.width as f64, grey.height as f64);
    let px = [
        area[0].clamp(0.0, 1.0) * fw,
        area[1].clamp(0.0, 1.0) * fh,
        area[2].clamp(0.0, 1.0) * fw,
        area[3].clamp(0.0, 1.0) * fh,
    ];
    Ok(afsubject::rate_box(&grey, px, strictness))
}

/// What `cull_frame` would have measured for one frame.
struct Measures {
    /// Each stored subject and its fresh measure.
    subjects: Vec<(i64, sharpness::Sharpness)>,
    /// Stored subjects nothing could measure: they are neither rated nor
    /// culled, exactly as the scan leaves such a subject out.
    unmeasured: Vec<i64>,
    /// The score `images.sharpness` takes: a bare frame's rescued score, else
    /// the measured whole frame.
    sharpness: Option<f64>,
    /// The bare frame's raw whole-frame score; `None` when it has subjects.
    whole_raw: Option<f64>,
    /// How much of a panning frame is sharp; `None` when it is not a pan.
    pan_share: Option<f64>,
    /// Whether the frame has a stored AF box at all.
    af_present: bool,
    /// The AF box's rating when it is the frame's subject; `None` when a
    /// detection holds it or it is unusable.
    af_sharpness: Option<f64>,
    /// True when the AF box landed on a standalone person (not a rider on a
    /// bike), so vehicles in the frame are parked as bystanders.
    af_parks_vehicles: bool,
    /// What the pixels add up to in absolute terms (`flaw::census`), read from
    /// the same exposure subject the scan reads it on.
    census: crate::flaw::Census,
    /// The whole frame's crushed-shadow share, as the scan stores it.
    shadow_clip: f64,
}

/// A frame's stored autofocus area, as fractions of the upright frame (the
/// space `conrod_io::af::read` returns); `None` when it has no box or only part
/// of one.
fn af_box(row: &Value) -> Option<[f64; 4]> {
    let c = |k: &str| row[k].as_f64();
    Some([c("af_x1")?, c("af_y1")?, c("af_x2")?, c("af_y2")?])
}

/// The focus area is a second opinion on a subject's sharpness, never a veto
/// against the detection box: it may lower the score (on a motion-smeared car
/// it reads worse) but it may not raise it, because it can also land on a sharp
/// corner of a subject the detection box found soft.
#[doc(hidden)]
pub fn second_opinion(detection: Option<f64>, af: Option<f64>) -> Option<f64> {
    match (detection, af) {
        (Some(detection), Some(af)) => Some(detection.min(af)),
        (detection, af) => detection.or(af),
    }
}

/// What `cull_frame` would have measured for each stored subject of one frame
/// (subject id, measure), and for the frame as a whole.
///
/// `af` is the frame's AF box in fractions; its kind comes from the makernote
/// (the scan does not persist it, a grid's box is still the box). `afsubject`
/// says what it means: when its centre lies inside a subject's detection box it
/// is a second opinion on that subject's sharpness that can only lower the
/// score; when it lies outside every detection it is the subject itself. A
/// grid speaks only when every detection is small. `cull_frame` makes the same
/// call at scan time, so a scan and a re-score agree.
fn measure_frame(
    path: &std::path::Path,
    subjects: &[&Value],
    af: Option<[f64; 4]>,
    cfg: &Settings,
    pan_ok: bool,
    frame_focal: bool,
) -> Result<Measures> {
    let frame = conrod_io::raw::read(path)?;
    let image =
        conrod_vision::imageops::Rgb::decode_jpeg(&frame.preview, 1)?.orient(frame.orientation);
    let grey = image.to_gray();
    let (fw, fh) = (image.width, image.height);
    let kind = frame
        .af
        .as_ref()
        .map_or(conrod_io::af::AreaKind::Point, |af| {
            if af.names_grid() {
                conrod_io::af::AreaKind::Grid
            } else {
                conrod_io::af::AreaKind::Point
            }
        });
    let af_present = af.is_some();
    let strictness = cfg.effective_blur();
    if frame_focal {
        let af = af
            .map(|[x1, y1, x2, y2]| afsubject::FocusArea {
                area: [
                    x1 * fw as f64,
                    y1 * fh as f64,
                    x2 * fw as f64,
                    y2 * fh as f64,
                ],
                kind,
            })
            .filter(|af| afsubject::usable(*af, (fw, fh), &[]));
        let af_sharpness = afsubject::decide(&grey, af, &[], &strictness).subject();
        let bare = crate::rate_frame_focal(
            &grey,
            sharpness::BlurStrictness::parse(&strictness),
            af_sharpness,
        );
        let subject_region = crate::flaw::subject_box(
            match (af_sharpness, af) {
                (Some(_), Some(af)) => Some([
                    af.area[0] / fw as f64,
                    af.area[1] / fh as f64,
                    af.area[2] / fw as f64,
                    af.area[3] / fh as f64,
                ]),
                _ => None,
            },
            std::iter::empty(),
            (fw, fh),
        );
        let exposure = conrod_vision::exposure::measure(&image, subject_region.map(|s| s.bbox));
        let mut census = crate::flaw::census(&grey, Some(&exposure), subject_region, false);
        census.obstructed = None;
        return Ok(Measures {
            subjects: Vec::new(),
            unmeasured: Vec::new(),
            sharpness: bare.score,
            whole_raw: bare.whole,
            pan_share: None,
            af_present,
            af_sharpness,
            af_parks_vehicles: false,
            census,
            shadow_clip: exposure.shadow_clip,
        });
    }
    let opts = conrod_vision::detect::DetectOptions {
        crop_padding: cfg.crop_padding,
        dominant_subject_fraction: cfg.dominant_subject_fraction,
        ..Default::default()
    };
    // The detections that count for the AF rule, as the scan builds them.
    let boxes: Vec<[f64; 4]> = subjects
        .iter()
        .filter(|s| {
            matches!(
                s["region"].as_str().unwrap_or("vehicle"),
                "vehicle" | "person"
            )
        })
        .map(|s| ["x1", "y1", "x2", "y2"].map(|k| s[k].as_f64().unwrap_or_default()))
        .collect();
    // The AF box is fractions of the upright frame; the edge census works in
    // the preview's pixels. The record kind comes from the file itself: a grid
    // whose union is stored is only trusted when everything the detector found
    // is small (`afsubject::usable`), exactly as at scan time.
    let af = af
        .map(|[x1, y1, x2, y2]| afsubject::FocusArea {
            area: [
                x1 * fw as f64,
                y1 * fh as f64,
                x2 * fw as f64,
                y2 * fh as f64,
            ],
            kind,
        })
        .filter(|af| afsubject::usable(*af, (fw, fh), &boxes));
    // The same area may rescue the frame, but only a big enough one may be a
    // detected subject's second opinion.
    let af_opinion = af.and_then(|af| afsubject::opinion(af, (fw, fh), &boxes));
    let dets: Vec<afsubject::Detection<'_>> = subjects
        .iter()
        .map(|s| afsubject::Detection {
            region_type: s["region"].as_str().unwrap_or("vehicle"),
            class: s["cls"].as_str().unwrap_or(""),
            bbox: ["x1", "y1", "x2", "y2"].map(|k| s[k].as_f64().unwrap_or_default()),
        })
        .collect();
    let af_parks_vehicles = afsubject::af_parks_vehicles(af, (fw, fh), &dets);
    let mut out = Vec::new();
    let mut unmeasured = Vec::new();
    let mut panning = false;
    for s in subjects {
        let c = |k: &str| s[k].as_f64().unwrap_or_default();
        let id = s["id"].as_i64().unwrap_or_default();
        let bbox = [c("x1"), c("y1"), c("x2"), c("y2")];
        let region = s["region"].as_str().unwrap_or("vehicle");
        // Each kind of stored subject is rated by the function the scan rates
        // it by (`lib.rs`), so a re-score cannot disagree with the scan.
        let focus = if s["cls"].as_str() == Some(crate::RIDER_CLASS) {
            // The rider-on-animal union box: whole-box edge blur, no pan, no
            // AF opinion, exactly as the scan rates it.
            crate::rider_rating(&grey, bbox, &strictness).map(|score| sharpness::Sharpness {
                measured: true,
                score,
                heuristic: score,
                sharp_end: "subject",
                ..Default::default()
            })
        } else {
            let crop_box =
                conrod_vision::detect::expand_box(bbox, image.width, image.height, &opts);
            // As the scan cuts it: a learned model is not loaded here, so the
            // crop is only upscaled below the minimum edge.
            let crop_grey = crate::cut_gray(&grey, crop_box, cfg, false);
            let scale = crop_grey.width as f64 / (crop_box[2] - crop_box[0]);
            let inner = [
                (bbox[0] - crop_box[0]) * scale,
                (bbox[1] - crop_box[1]) * scale,
                (bbox[2] - crop_box[0]) * scale,
                (bbox[3] - crop_box[1]) * scale,
            ];
            let mut focus = sharpness::measure(&crop_grey, Some(inner), None);
            // The edge-blur estimate on native pixels (worse of the whole box
            // and its centre 60%), with the camera's focus area as a second
            // opinion: `rate_detected` is the scan's own function. The tile
            // score is only the fallback and the pan flag's and features' source.
            if crate::rate_detected(&mut focus, &grey, bbox, af_opinion, &strictness) {
                crate::finalize_detected_focus(
                    &mut focus,
                    &grey,
                    bbox,
                    region,
                    pan_ok,
                    cfg,
                    &strictness,
                );
                Some(focus)
            } else {
                None
            }
        };
        let Some(mut focus) = focus else {
            // Nothing could judge it: it is neither rated nor culled.
            unmeasured.push(id);
            continue;
        };
        // As the scan stores it: without a model the hand-built score is the score.
        focus.heuristic = focus.score;
        let parked_by_af = af_parks_vehicles && region == "vehicle";
        if !parked_by_af && focus.panning && matches!(region, "vehicle" | "person") {
            panning = true;
        }
        out.push((id, focus));
    }
    // Where the camera focused outside every detection, the focus area is the
    // subject (the scan's rule, `afsubject::decide`): no pan, and the frame is
    // rated on it. Decided before the bare-frame score, because a missed frame
    // is rated on that area, not on a sharp edge elsewhere in the picture.
    let af_sharpness = afsubject::decide(&grey, af, &boxes, &strictness).subject();
    // A frame with no subject the scan could keep is rated by the same function
    // the scan uses, so the two cannot disagree; one with subjects keeps the
    // plain measured whole-frame score it always had.
    let no_subject = out.is_empty();
    let (sharpness, whole_raw) = if no_subject {
        let bare = crate::bare_frame(&grey, &strictness, af_sharpness);
        (bare.score, bare.whole)
    } else {
        let whole = sharpness::measure(&grey, None, None);
        (whole.measured.then_some(whole.score), None)
    };
    let panning = panning && af_sharpness.is_none();
    let pan_share = panning
        .then(|| sharpness::frame_sharp_share(&grey))
        .flatten();
    // The scan's own exposure subject: the focus area when it is the subject,
    // else the largest vehicle or person the scan kept (a bystander never is).
    let subject_region = crate::flaw::subject_box(
        match (af_sharpness, af) {
            (Some(_), Some(af)) => Some([
                af.area[0] / fw as f64,
                af.area[1] / fh as f64,
                af.area[2] / fw as f64,
                af.area[3] / fh as f64,
            ]),
            _ => None,
        },
        subjects
            .iter()
            .filter(|s| {
                let region = s["region"].as_str().unwrap_or("vehicle");
                matches!(region, "vehicle" | "person")
                    && s["bystander"].as_i64() != Some(1)
                    && !(af_parks_vehicles && region == "vehicle")
            })
            .map(|s| {
                (
                    s["region"].as_str().unwrap_or("vehicle"),
                    ["x1", "y1", "x2", "y2"].map(|k| s[k].as_f64().unwrap_or_default()),
                )
            }),
        (fw, fh),
    );
    let exposure = conrod_vision::exposure::measure(&image, subject_region.map(|s| s.bbox));
    let census = crate::flaw::census(&grey, Some(&exposure), subject_region, panning);
    Ok(Measures {
        subjects: out,
        unmeasured,
        sharpness,
        whole_raw,
        pan_share,
        af_present,
        af_sharpness,
        af_parks_vehicles,
        census,
        shadow_clip: exposure.shadow_clip,
    })
}
fn write(d: &Desktop, batch: &[(i64, Outcome)]) -> Result<()> {
    let db = lock(&d.db);
    let tx = db.unchecked_transaction().map_err(err)?;
    for (id, o) in batch {
        tx.execute(
            "UPDATE detections SET sharpness=?1,sharpness_verdict=?2,rating=?3,rating_verdict=?4,cull_reason=?5 WHERE id=?6",
            params![o.sharpness, o.sharpness_verdict, o.rating, o.rating_verdict, o.cull_reason, id],
        )
        .map_err(err)?;
    }
    tx.commit().map_err(err)
}

pub(crate) fn run(
    d: &Desktop,
    job: i64,
    cfg: &Settings,
    stop: &AtomicBool,
    task: &Task,
) -> Result<(usize, usize, usize, usize)> {
    let models = load_models(d);
    let found = rows(
        &lock(&d.reader),
        "SELECT d.id, d.x1, d.y1, d.x2, d.y2, COALESCE(d.region_type,'vehicle') AS region, d.cls, d.features, d.heuristic, d.panning, d.rating, COALESCE(d.bystander,0) AS bystander, i.width, i.height FROM detections d JOIN images i ON i.id=d.image_id WHERE i.job_id=? AND COALESCE(d.region_type,'vehicle') NOT IN ('face','eye') ORDER BY d.id",
        [job],
    )?;
    // The photos are read and the task's count is theirs: this pass over what
    // was measured is the end of the same work, not a second one from zero.
    task.detail("Working out the ratings");
    let (mut changed, mut skipped) = (0, 0);
    let mut batch = Vec::new();
    for row in &found {
        if stop.load(Ordering::Relaxed) {
            return Ok((0, 0, 0, 0));
        }
        let region = row["region"].as_str().unwrap_or("vehicle");
        // A bystander (the camera focused elsewhere, or a person said so) is
        // measured like any subject but drives neither the frame's rating nor
        // the cull: a frame with only bystanders is rated by `rate_missed_frames`.
        let bystander = row["bystander"].as_i64() == Some(1);
        let old = row["rating"].as_f64();
        // A detection stored without its hand-built score (a legacy scan,
        // from before that score was recorded) cannot be re-measured without
        // its crop: kept as it was.
        match row["heuristic"].as_f64().filter(|h| *h >= 0.0) {
            None => skipped += 1,
            Some(heuristic) => {
                let features: Vec<f64> = row["features"]
                    .as_str()
                    .and_then(|s| serde_json::from_str(s).ok())
                    .unwrap_or_default();
                let corner = |k: &str| row[k].as_f64().unwrap_or_default();
                let mut outcome = remeasure(
                    &Stored {
                        region,
                        bbox: [corner("x1"), corner("y1"), corner("x2"), corner("y2")],
                        frame: (
                            row["width"].as_i64().unwrap_or_default(),
                            row["height"].as_i64().unwrap_or_default(),
                        ),
                        features: &features,
                        heuristic,
                        panning: row["panning"].as_i64() == Some(1),
                        rider: row["cls"].as_str() == Some(crate::RIDER_CLASS),
                    },
                    models.get(region),
                    cfg,
                );
                if bystander {
                    outcome.cull_reason.clear();
                }
                if old.is_none_or(|o| (o - outcome.rating).abs() > 1e-9) {
                    changed += 1;
                }
                batch.push((row["id"].as_i64().unwrap_or_default(), outcome));
            }
        }
        if batch.len() >= 200 {
            write(d, &batch)?;
            batch.clear();
        }
    }
    write(d, &batch)?;

    // The frame's own rating, from the subject the profile rates it by.
    rate_frames(d, job, cfg)?;
    // The stars have moved, so the keeper of a pass may have moved with them.
    let picked = pick_of_pass(
        &lock(&d.db),
        job,
        &cfg.lanes(),
        cfg.use_quality_score,
        cfg.identify_decision,
        cfg.auto_pick_min_stars,
    )?;
    task.detail(format!(
        "Re-measured {} subjects: {changed} changed, {skipped} kept as stored",
        found.len() - skipped
    ));
    Ok((
        found.len() - skipped,
        changed,
        skipped,
        picked["picks"].as_u64().unwrap_or_default() as usize,
    ))
}

/// Every frame's own rating again, from its stored subjects: the one place a
/// re-score, a re-scan and a feature toggle (`passes::rerate`) all rate a
/// frame, by the function the scan rates it with (`final_frame_rating`): the
/// subject the profile rates it by, a pan capped by how much of the frame is
/// sharp, the camera's focus area rescuing it. Then the frames the detector
/// missed (`rate_missed_frames`).
pub(crate) fn rate_frames(d: &Desktop, job: i64, cfg: &Settings) -> Result<()> {
    /// One frame's non-bystander subjects and what its rating also reads.
    #[derive(Default)]
    struct Frame {
        whole: Option<f64>,
        pan_share: Option<f64>,
        af_sharpness: Option<f64>,
        /// Whether any vehicle or person of the frame is a held pan.
        panning: bool,
        flaw: Option<crate::flaw::Flaw>,
        subjects: Vec<(String, [f64; 4], f64)>,
    }
    let preset = ShootPreset::parse(&cfg.scan_profile);
    let workflow = preset.workflow(cfg);
    if !workflow.uses_frame_focal_sharpness() {
        crate::empty_view::look(d, job, cfg)?;
    }
    // The frames' own faults first, from the numbers stored: the album's
    // toggles and the preset may have changed since they were judged.
    crate::flaw::refresh(&lock(&d.db), job, cfg)?;
    if workflow.uses_frame_focal_sharpness() {
        let images = rows(
            &lock(&d.reader),
            "SELECT id, sharpness, af_sharpness, flaw FROM images \
             WHERE job_id=? AND status='done' AND COALESCE(copy_of,0)=0 \
               AND (sharpness IS NOT NULL OR af_sharpness IS NOT NULL)",
            [job],
        )?;
        let db = lock(&d.db);
        let tx = db.unchecked_transaction().map_err(err)?;
        for row in &images {
            let id = row["id"].as_i64().unwrap_or_default();
            let base = row["sharpness"].as_f64().unwrap_or(0.0);
            let af_sharpness = row["af_sharpness"].as_f64();
            let flaw = row["flaw"]
                .as_str()
                .and_then(crate::flaw::Flaw::parse)
                .filter(|f| *f != crate::flaw::Flaw::Obstructed);
            let rescued = afsubject::rescue(base, af_sharpness);
            let rating = flaw.map_or(rescued, |f| rescued.min(f.cap()));
            tx.execute("UPDATE images SET rating=? WHERE id=?", params![rating, id])
                .map_err(err)?;
        }
        tx.commit().map_err(err)?;
        crate::flaw::cap_ratings(&db, job)?;
        return Ok(());
    }
    let lanes = cfg.lanes();
    let found = rows(
        &lock(&d.reader),
        "SELECT d.image_id, COALESCE(d.region_type,'vehicle') AS region, d.cls, d.x1, d.y1, d.x2, d.y2, d.rating, d.panning, i.sharpness AS whole, i.pan_share, i.af_sharpness, i.flaw FROM detections d JOIN images i ON i.id=d.image_id WHERE i.job_id=? AND COALESCE(d.region_type,'vehicle') NOT IN ('face','eye') AND COALESCE(d.bystander,0)=0 AND d.rating IS NOT NULL ORDER BY d.image_id, d.id",
        [job],
    )?;
    let mut frames: std::collections::BTreeMap<i64, Frame> = std::collections::BTreeMap::new();
    for r in &found {
        let c = |k: &str| r[k].as_f64().unwrap_or_default();
        let region = r["region"].as_str().unwrap_or("vehicle");
        let cls = r["cls"].as_str().unwrap_or("");
        let frame = frames
            .entry(r["image_id"].as_i64().unwrap_or_default())
            .or_default();
        frame.whole = r["whole"].as_f64();
        frame.pan_share = r["pan_share"].as_f64();
        frame.af_sharpness = r["af_sharpness"].as_f64();
        frame.flaw = r["flaw"].as_str().and_then(crate::flaw::Flaw::parse);
        // Animals are stored as `person` region rows; when People is off but
        // Animals stays on, keep only those animal classes and hide people.
        // The frame still exists so it falls back to its whole-frame rating.
        let animal = matches!(
            cls,
            "bird"
                | "cat"
                | "dog"
                | "horse"
                | "sheep"
                | "cow"
                | "elephant"
                | "bear"
                | "zebra"
                | "giraffe"
        );
        if region == "person" && !lanes.people && !(lanes.animals && animal) {
            continue;
        }
        if matches!(region, "vehicle" | "person") && r["panning"].as_i64() == Some(1) {
            frame.panning = true;
        }
        frame.subjects.push((
            region.into(),
            [c("x1"), c("y1"), c("x2"), c("y2")],
            c("rating"),
        ));
    }
    let db = lock(&d.db);
    let tx = db.unchecked_transaction().map_err(err)?;
    for (image, frame) in &frames {
        let subjects: Vec<(&str, [f64; 4], f64)> = frame
            .subjects
            .iter()
            .map(|(region, bbox, rating)| (region.as_str(), *bbox, *rating))
            .collect();
        let rating = crate::final_frame_rating(
            &lanes,
            &subjects,
            frame.whole,
            frame.panning,
            frame.pan_share,
            frame.af_sharpness,
            // Judged by `flaw::refresh` above: a bracket member's exposure
            // fault is already excused there.
            frame.flaw,
        );
        tx.execute(
            "UPDATE images SET rating=? WHERE id=?",
            params![rating, image],
        )
        .map_err(err)?;
    }
    tx.commit().map_err(err)?;
    // A frame the detector found nothing in has no subject to rate it: in a
    // burst where the other frames have one it is a shot the detector
    // missed, and takes its whole-frame score rather than the almost
    // always-perfect score of its sharpest patch; alone, its in-focus area
    // is the rating, which `remeasure_pixels` has just refreshed.
    crate::passes::rate_missed_frames(&db, job)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::Lib;
    use conrod_core::ridge;
    use conrod_vision::imageops::Gray;

    fn cfg() -> Settings {
        Settings::default()
    }

    #[test]
    fn a_frame_with_no_subject_is_rated_by_its_own_sharpness_on_a_rescore() {
        let lib = Lib::new("rescore-bare");
        let bare = lib.frame("bare.jpg", Some(1));
        // The scan stored 1.0 for a pan the detector missed; the measure has since
        // changed. No file on disk, so the pixel pass leaves the stored sharpness
        // alone and the rating must still follow it.
        lib.sql(
            "UPDATE images SET sharpness=0.66, rating=1.0 WHERE id=?",
            [bare],
        );
        lib.run("rescore", json!({"jobId": lib.job})).unwrap();
        lib.wait_idle();
        let rating: f64 = lib.one("SELECT rating FROM images WHERE id=?", [bare]);
        assert!((rating - 0.66).abs() < 1e-9, "rating {rating}");
        assert_eq!(lib.task("Re-scoring")["state"], "done");
    }

    #[test]
    fn a_pan_frame_rating_is_capped_by_the_stored_share() {
        let lib = Lib::new("rescore-pan-cap");
        let frame = lib.frame("pan.jpg", Some(1));
        let car = lib.detection(frame, "vehicle", 0.95);
        // A stored heuristic so the subject is re-rated, a pan flag so the frame
        // is capped, and a share the scan would have stored for a small car.
        with_features(&lib, car, 0.95, 0.1);
        lib.sql(
            "UPDATE detections SET panning=1,rating=0.95 WHERE id=?",
            [car],
        );
        lib.sql(
            "UPDATE images SET sharpness=0.95,rating=0.95,pan_share=0.1 WHERE id=?",
            [frame],
        );

        lib.run("rescore", json!({"jobId": lib.job})).unwrap();
        lib.wait_idle();

        let rating: f64 = lib.one("SELECT rating FROM images WHERE id=?", [frame]);
        assert!(
            rating <= sharpness::pan_share_cap(0.1) + 1e-9,
            "the frame rating is capped by the pan's sharp share: {rating}"
        );
        let subject: f64 = lib.one("SELECT rating FROM detections WHERE id=?", [car]);
        assert_eq!(
            subject, 0.95,
            "the detection keeps the car's own rating: the keeper of the burst is chosen on it"
        );

        // The same frame not held as a pan keeps its subject's rating.
        lib.sql("UPDATE detections SET panning=0 WHERE id=?", [car]);
        lib.sql("UPDATE images SET rating=0.95 WHERE id=?", [frame]);
        lib.run("rescore", json!({"jobId": lib.job})).unwrap();
        lib.wait_idle();
        let rating: f64 = lib.one("SELECT rating FROM images WHERE id=?", [frame]);
        assert!(
            (rating - 0.95).abs() < 1e-9,
            "a still frame is not capped: {rating}"
        );
    }

    fn stored<'a>(region: &'a str, heuristic: f64, features: &'a [f64]) -> Stored<'a> {
        Stored {
            region,
            bbox: [1000.0, 1000.0, 3000.0, 2000.0],
            frame: (6000, 4000),
            features,
            heuristic,
            panning: false,
            rider: false,
        }
    }

    /// Everything zero but the first weight: stars = 3 * first feature + 0.5.
    fn model() -> SharpModel {
        let mut weights = vec![0.0; 18];
        weights[0] = 3.0;
        SharpModel {
            version: ridge::FEATURE_VERSION,
            trained_on: 40,
            mean: vec![0.0; 18],
            spread: vec![1.0; 18],
            weights,
            intercept: 0.5,
        }
    }

    #[test]
    fn without_a_model_the_hand_built_score_stands_and_the_frame_edge_never_lowers_it() {
        let inside = remeasure(&stored("vehicle", 0.9, &[]), None, &cfg());
        assert_eq!((inside.sharpness, inside.rating), (0.9, 0.9));
        assert_eq!(inside.rating_verdict, "good");
        assert_eq!(inside.cull_reason, "");
        let mut clipped = stored("vehicle", 0.9, &[]);
        clipped.bbox = [0.0, 1000.0, 3000.0, 2000.0];
        let clipped = remeasure(&clipped, None, &cfg());
        assert_eq!(
            clipped.rating, 0.9,
            "a cut edge only orders frames, it never lowers the rating"
        );
        assert_eq!(clipped.sharpness, 0.9);
        // 0944: sharp 0.763, one edge cut, on an album that culls below three
        // stars. It is three stars and kept, not two stars and culled.
        let mut edge = stored("vehicle", 0.763, &[]);
        edge.bbox = [6164.0, 1613.0, 6960.0, 3444.0];
        edge.frame = (6960, 4640);
        let mut strict = cfg();
        strict.auto_reject_below_stars = 3;
        let kept = remeasure(&edge, None, &strict);
        assert_eq!(kept.rating, 0.763);
        assert_eq!(sharpness::stars_for(kept.rating), 3);
        assert_eq!(kept.cull_reason, "");
    }

    #[test]
    fn the_cull_decision_follows_the_new_rating() {
        let mut lenient = cfg();
        lenient.auto_reject_below_stars = 0;
        lenient.cull_blurred = true;
        let blurred = remeasure(&stored("vehicle", 0.2, &[]), None, &lenient);
        assert_eq!(blurred.cull_reason, "too blurred");
        assert_eq!(blurred.rating_verdict, "poor");
        let mut pan = stored("vehicle", 0.2, &[]);
        pan.panning = true;
        assert_eq!(
            remeasure(&pan, None, &lenient).cull_reason,
            "",
            "a held pan is never culled"
        );
        let mut edge = stored("vehicle", 0.4, &[]);
        edge.bbox = [0.0, 0.0, 3000.0, 2000.0];
        assert_eq!(
            remeasure(&edge, None, &lenient).cull_reason,
            "cut off on 2 edges"
        );
        let mut strict = cfg();
        strict.auto_reject_below_stars = 3;
        assert_eq!(
            remeasure(&stored("vehicle", 0.3, &[]), None, &strict).cull_reason,
            "1 star"
        );
    }

    #[test]
    fn a_model_of_another_version_or_a_missing_one_falls_back_to_the_heuristic() {
        let features = vec![0.9; 18];
        let learned = remeasure(&stored("vehicle", 0.4, &features), Some(&model()), &cfg());
        // 3*0.9+0.5 = 3.2 stars, seven tenths of the way from 0.728 to 0.825.
        assert!((learned.sharpness - 0.7959).abs() < 1e-9, "{learned:?}");
        let mut old = model();
        old.version += 1;
        assert_eq!(
            remeasure(&stored("vehicle", 0.4, &features), Some(&old), &cfg()).sharpness,
            0.4
        );
        assert_eq!(
            remeasure(&stored("vehicle", 0.4, &[]), Some(&model()), &cfg()).sharpness,
            0.4
        );
    }

    /// Guards the copy of the stars-to-score mapping: what the scan would have
    /// stored for a real measured subject must be what a re-measure gives.
    #[test]
    fn a_learned_model_gives_what_the_scan_would_have_given() {
        let (w, h) = (400usize, 300usize);
        let mut seed = 12345u32;
        let data: Vec<u8> = (0..w * h)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect();
        let bbox = [50.0, 50.0, 350.0, 250.0];
        for m in [model(), {
            let mut m = model();
            m.weights[0] = 5.0;
            m.intercept = 0.0;
            m
        }] {
            let scanned = sharpness::measure(&Gray::new(w, h, data.clone()), Some(bbox), Some(&m));
            assert!(scanned.learned, "the model applied to a measured subject");
            assert_eq!(scanned.features.len(), sharpness::FEATURE_NAMES.len());
            let again = remeasure(
                &Stored {
                    region: "vehicle",
                    bbox: [0.0; 4],
                    frame: (0, 0),
                    features: &scanned.features,
                    heuristic: scanned.heuristic,
                    panning: scanned.panning,
                    rider: false,
                },
                Some(&m),
                &cfg(),
            );
            assert!(
                (again.sharpness - scanned.score).abs() < 1e-12,
                "{again:?} vs {scanned:?}"
            );
        }
    }

    fn with_features(lib: &Lib, det: i64, heuristic: f64, first: f64) {
        let mut features = vec![0.0; 18];
        features[0] = first;
        lib.sql(
            "UPDATE detections SET features=?,heuristic=?,panning=0 WHERE id=?",
            params![serde_json::to_string(&features).unwrap(), heuristic, det],
        );
    }

    #[test]
    fn rescore_brings_a_new_model_to_an_old_album_and_spares_hand_work() {
        let lib = Lib::new("rescore");
        let (f1, f2, f3) = (
            lib.frame("1.jpg", Some(1)),
            lib.frame("2.jpg", Some(1)),
            lib.frame("3.jpg", Some(2)),
        );
        let (low, high) = (
            lib.detection(f1, "vehicle", 0.30),
            lib.detection(f2, "vehicle", 0.35),
        );
        let (no_features, starred) = (
            lib.detection(f3, "vehicle", 0.66),
            lib.detection(f3, "vehicle", 0.10),
        );
        with_features(&lib, low, 0.30, 0.1);
        with_features(&lib, high, 0.35, 1.0);
        with_features(&lib, starred, 0.10, 0.1);
        lib.sql(
            "UPDATE detections SET stars=5,reviewed=1,rejected=1 WHERE id=?",
            [starred],
        );
        lib.sql(
            "UPDATE images SET rating=0.35, sharpness=0.5 WHERE id=?",
            [f2],
        );
        std::fs::create_dir_all(lib.root.join("models")).unwrap();
        std::fs::write(
            lib.root.join("models/sharpness.json"),
            serde_json::to_string(&model()).unwrap(),
        )
        .unwrap();

        let started = lib.run("rescore", json!({"jobId": lib.job})).unwrap();
        assert!(started["operation"]
            .as_str()
            .unwrap()
            .starts_with("Re-scoring"));
        lib.wait_idle();
        let task = lib.task("Re-scoring");
        assert_eq!(task["state"], "done", "{task}");
        assert!(
            task["detail"]
                .as_str()
                .unwrap()
                .contains("1 kept as stored"),
            "{task}"
        );

        let rating =
            |det: i64| -> f64 { lib.one("SELECT rating FROM detections WHERE id=?", [det]) };
        // 3*1.0+0.5 = 3.5 stars -> 0.825; 3*0.1+0.5 = 0.8 stars -> 0.24.
        assert!((rating(high) - 0.825).abs() < 1e-9, "{}", rating(high));
        assert!((rating(low) - 0.24).abs() < 1e-9, "{}", rating(low));
        assert_eq!(
            rating(no_features),
            0.66,
            "no stored features: left as it was"
        );
        let verdict: String = lib.one("SELECT rating_verdict FROM detections WHERE id=?", [high]);
        assert_eq!(verdict, "good");
        // The hand star, reject and review are untouched.
        let (stars, rejected, reviewed): (i64, i64, i64) = lib
            .db()
            .query_row(
                "SELECT stars,rejected,reviewed FROM detections WHERE id=?",
                [starred],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((stars, rejected, reviewed), (5, 1, 1));
        // The frame's own rating follows its subject; keepers were re-picked.
        let frame: f64 = lib.one("SELECT rating FROM images WHERE id=?", [f2]);
        assert!((frame - 0.825).abs() < 1e-9);
        let frame: f64 = lib.one("SELECT rating FROM images WHERE id=?", [f3]);
        assert_eq!(frame, 0.66);
        let keeper: i64 = lib.one("SELECT burst_pick FROM detections WHERE id=?", [high]);
        assert_eq!(keeper, 1);
        // Reading the stored features again changes nothing.
        lib.run("rescore", json!({"jobId": lib.job})).unwrap();
        lib.wait_idle();
        assert!((rating(high) - 0.825).abs() < 1e-9);
    }

    #[test]
    fn rescan_reads_pixels_again_and_spares_hand_work() {
        let lib = Lib::new("rescan");
        let (w, h) = (1200usize, 800usize);
        let mut seed = 7u32;
        let data: Vec<u8> = (0..w * h * 3)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect();
        crate::desktop::save_jpeg(
            &conrod_vision::imageops::Rgb::new(w, h, data),
            &lib.root.join("real.jpg"),
        )
        .unwrap();
        let (real, gone) = (lib.frame("real.jpg", None), lib.frame("gone.jpg", None));
        let (car, lost) = (
            lib.detection(real, "vehicle", 0.5),
            lib.detection(gone, "vehicle", 0.5),
        );
        for det in [car, lost] {
            lib.sql(
                "UPDATE detections SET x1=200,y1=150,x2=1000,y2=650,features='[]',heuristic=0.123,panning=1,sharp_end='left' WHERE id=?",
                [det],
            );
        }
        lib.sql(
            "UPDATE detections SET stars=5,reviewed=1,rejected=1,number='42',number_source='manual',attributes='{\"make\":\"Ford\"}' WHERE id=?",
            [car],
        );

        let started = lib.run("rescan", json!({"jobId": lib.job})).unwrap();
        assert!(started["operation"]
            .as_str()
            .unwrap()
            .starts_with("Rescanning"));
        lib.wait_idle();
        let task = lib.task("Rescanning");
        assert_eq!(task["state"], "done", "{task}");
        assert!(
            task["detail"].as_str().unwrap().contains("1 photos unread"),
            "{task}"
        );

        // Recomputed from the pixels.
        let features: String = lib.one("SELECT features FROM detections WHERE id=?", [car]);
        let features: Vec<f64> = serde_json::from_str(&features).unwrap();
        assert_eq!(features.len(), sharpness::FEATURE_NAMES.len());
        let heuristic: f64 = lib.one("SELECT heuristic FROM detections WHERE id=?", [car]);
        let rating: f64 = lib.one("SELECT rating FROM detections WHERE id=?", [car]);
        assert_ne!(heuristic, 0.123);
        assert!(
            (rating - heuristic).abs() < 1e-9,
            "no model: the heuristic is the rating"
        );
        // Hand work and the box stand.
        let kept: (i64, i64, i64, String, String, f64) = lib
            .db()
            .query_row(
                "SELECT stars,reviewed,rejected,number,attributes,x2 FROM detections WHERE id=?",
                [car],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(
            kept,
            (5, 1, 1, "42".into(), "{\"make\":\"Ford\"}".into(), 1000.0)
        );
        // A missing original is left exactly as it was.
        let (heuristic, sharp_end): (f64, String) = lib
            .db()
            .query_row(
                "SELECT heuristic,sharp_end FROM detections WHERE id=?",
                [lost],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((heuristic, sharp_end.as_str()), (0.123, "left"));
    }

    #[test]
    fn rescore_refuses_an_unknown_album() {
        let lib = Lib::new("rescore-none");
        assert!(lib
            .run("rescore", json!({"jobId": 77}))
            .unwrap_err()
            .contains("No such album"));
    }

    #[test]
    fn a_missed_frame_is_measured_inside_its_af_box_and_a_detected_one_is_not() {
        let lib = Lib::new("af-measure");
        // A readable fixture: deterministic value noise at several block
        // scales, so edges run in every direction (as a real subject's do) and
        // the native-pixel sigma, normalised to the 6000 px reference the way
        // `cull_frame` does it, reads as sharp.
        let (w, h) = (2400usize, 1600usize);
        let hash = |x: usize, y: usize| {
            let mut v = (x as u32).wrapping_mul(0x9E37_79B9) ^ (y as u32).wrapping_mul(0x85EB_CA6B);
            v ^= v >> 13;
            v = v.wrapping_mul(0xC2B2_AE35);
            v ^ (v >> 16)
        };
        let mut data = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                let mut level = 0.0f64;
                for (block, amp) in [(16usize, 90.0), (8, 60.0), (4, 40.0), (2, 25.0)] {
                    let n = hash(x / block, y / block) % 256;
                    level += amp * (f64::from(n) / 255.0 - 0.5);
                }
                let v = (128.0 + level).clamp(0.0, 255.0) as u8;
                data.extend([v, v, v]);
            }
        }
        crate::desktop::save_jpeg(
            &conrod_vision::imageops::Rgb::new(w, h, data),
            &lib.root.join("af.jpg"),
        )
        .unwrap();
        let bare = lib.frame("af.jpg", None);
        lib.sql(
            "UPDATE images SET af_x1=0.25,af_y1=0.25,af_x2=0.75,af_y2=0.75 WHERE id=?",
            [bare],
        );
        // A frame with a detection already has a better box: left alone.
        let seen = lib.frame("seen.jpg", None);
        lib.detection(seen, "vehicle", 0.9);
        lib.sql(
            "UPDATE images SET af_x1=0.25,af_y1=0.25,af_x2=0.75,af_y2=0.75 WHERE id=?",
            [seen],
        );
        // A stored box whose original is gone cannot be read.
        let gone = lib.frame("gone.jpg", None);
        lib.sql(
            "UPDATE images SET af_x1=0.25,af_y1=0.25,af_x2=0.75,af_y2=0.75 WHERE id=?",
            [gone],
        );

        let task = lib.d().hub.start("Measuring", 0);
        let (measured, unread) = measure_af_frames(lib.d(), lib.job, &cfg(), &task).unwrap();
        task.finish();

        assert_eq!((measured, unread), (1, 1));
        let score: Option<f64> = lib.one("SELECT af_sharpness FROM images WHERE id=?", [bare]);
        assert!(score.is_some_and(|s| s > 0.5), "a sharp AF box: {score:?}");
        let kept: Option<f64> = lib.one("SELECT af_sharpness FROM images WHERE id=?", [seen]);
        assert_eq!(kept, None, "a detected frame is never AF-measured");
    }

    /// A readable fixture: deterministic value noise at several block scales, so
    /// edges run in every direction (as a real subject's do), with one rectangle
    /// box-blurred so its edge census reads as a smeared subject while the rest
    /// of the frame stays sharp. `blurred` is in pixels; an empty rect blurs
    /// nothing.
    fn noise_data(w: usize, h: usize, blurred: [usize; 4]) -> Vec<u8> {
        let hash = |x: usize, y: usize| {
            let mut v = (x as u32).wrapping_mul(0x9E37_79B9) ^ (y as u32).wrapping_mul(0x85EB_CA6B);
            v ^= v >> 13;
            v = v.wrapping_mul(0xC2B2_AE35);
            v ^ (v >> 16)
        };
        let mut grey = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let mut level = 0.0f64;
                for (block, amp) in [(16usize, 90.0), (8, 60.0), (4, 40.0), (2, 25.0)] {
                    let n = hash(x / block, y / block) % 256;
                    level += amp * (f64::from(n) / 255.0 - 0.5);
                }
                grey.push((128.0 + level).clamp(0.0, 255.0) as u8);
            }
        }
        // A 5x5 box blur over the rectangle: a defocused, smeared subject.
        let [x0, y0, x1, y1] = blurred;
        let src = grey.clone();
        for y in y0..y1.min(h) {
            for x in x0..x1.min(w) {
                let (mut sum, mut n) = (0u32, 0u32);
                for dy in -2i32..=2 {
                    for dx in -2i32..=2 {
                        let sx = (x as i32 + dx).clamp(0, w as i32 - 1) as usize;
                        let sy = (y as i32 + dy).clamp(0, h as i32 - 1) as usize;
                        sum += u32::from(src[sy * w + sx]);
                        n += 1;
                    }
                }
                grey[y * w + x] = (sum / n) as u8;
            }
        }
        grey.iter().flat_map(|&v| [v, v, v]).collect()
    }

    /// The pixels an AF box's fractions cover, as the engine reads them.
    fn af_pixels(area: [f64; 4], w: usize, h: usize) -> [usize; 4] {
        [
            (area[0] * w as f64) as usize,
            (area[1] * h as f64) as usize,
            (area[2] * w as f64) as usize,
            (area[3] * h as f64) as usize,
        ]
    }

    /// What a re-score measures for one AF box: the whole-box edge blur, rated
    /// with the album's own strictness.
    fn af_score(lib: &Lib, name: &str, area: [f64; 4]) -> f64 {
        let frame = conrod_io::raw::read(&lib.root.join(name)).unwrap();
        let image = conrod_vision::imageops::Rgb::decode_jpeg(&frame.preview, 1)
            .unwrap()
            .orient(frame.orientation);
        let grey = image.to_gray();
        let (fw, fh) = (grey.width, grey.height);
        let rect = [
            area[0] * fw as f64,
            area[1] * fh as f64,
            area[2] * fw as f64,
            area[3] * fh as f64,
        ];
        let blur = crate::subject_blur(&grey, rect, fw.max(fh));
        let strictness = settings(lib.d(), lib.job).unwrap().effective_blur();
        sharpness::rating_from_blur(blur.worst, sharpness::BlurStrictness::parse(&strictness))
            .expect("the AF box measures")
    }

    fn save_frame(lib: &Lib, name: &str, w: usize, h: usize, data: &[u8]) {
        crate::desktop::save_jpeg(
            &conrod_vision::imageops::Rgb::new(w, h, data.to_vec()),
            &lib.root.join(name),
        )
        .unwrap();
    }

    #[test]
    fn a_detected_subject_is_scored_inside_the_af_box_that_sits_on_it() {
        let lib = Lib::new("af-subject");
        let (w, h) = (2400usize, 1600usize);
        // The blurred patch sits in the detection box's margins, so the
        // detection-box measure would read the sharp noise around it.
        let af = [0.72, 0.62, 0.84, 0.74];
        let data = noise_data(w, h, af_pixels(af, w, h));
        save_frame(&lib, "af.jpg", w, h, &data);
        save_frame(&lib, "plain.jpg", w, h, &data);
        let framed = lib.frame("af.jpg", Some(1));
        let plain = lib.frame("plain.jpg", Some(1));
        let (with_af, control) = (
            lib.detection(framed, "vehicle", 0.95),
            lib.detection(plain, "vehicle", 0.95),
        );
        for det in [with_af, control] {
            lib.sql(
                "UPDATE detections SET x1=200,y1=200,x2=2200,y2=1400,heuristic=0.95 WHERE id=?",
                [det],
            );
        }
        lib.sql(
            "UPDATE images SET af_x1=?,af_y1=?,af_x2=?,af_y2=? WHERE id=?",
            params![af[0], af[1], af[2], af[3], framed],
        );

        lib.run("rescore", json!({"jobId": lib.job})).unwrap();
        lib.wait_idle();

        let af_rating: f64 = lib.one("SELECT rating FROM detections WHERE id=?", [with_af]);
        let control_rating: f64 = lib.one("SELECT rating FROM detections WHERE id=?", [control]);
        let expected = af_score(&lib, "af.jpg", af);
        assert!(
            (af_rating - expected).abs() < 1e-9,
            "the stored rating follows the AF box: {af_rating} vs {expected}"
        );
        assert!(
            expected < sharpness::KEEPER_MIN_RATING,
            "the fixture's AF box is the worse measure: {expected}"
        );
        assert!(
            control_rating >= sharpness::KEEPER_MIN_RATING && control_rating > expected + 0.05,
            "the same pixels scored on the detection box would have kept their stars: {control_rating} vs {expected}"
        );
    }

    #[test]
    fn the_focus_area_is_a_second_opinion_and_can_only_lower_a_score() {
        // A smeared car: the AF box reads worse, and that is the score.
        assert_eq!(second_opinion(Some(0.92), Some(0.77)), Some(0.77));
        // The AF box landed on a sharp corner of a soft subject: no rescue.
        assert_eq!(second_opinion(Some(0.86), Some(0.98)), Some(0.86));
        // One measure only.
        assert_eq!(second_opinion(Some(0.86), None), Some(0.86));
        assert_eq!(second_opinion(None, Some(0.77)), Some(0.77));
        assert_eq!(second_opinion(None, None), None);
    }

    /// A 2400x1600 frame of sharp noise with a smeared "car" at `car` (pixels)
    /// and one detection on it, stored as an album frame with the given AF box.
    /// Returns (frame, detection).
    fn smeared_car_frame(
        lib: &Lib,
        name: &str,
        car: [usize; 4],
        af: [f64; 4],
        mode: i64,
    ) -> (i64, i64) {
        let (w, h) = (2400usize, 1600usize);
        save_frame(lib, name, w, h, &noise_data(w, h, car));
        let frame = lib.frame(name, Some(1));
        lib.sql(
            "UPDATE images SET width=?,height=?,af_x1=?,af_y1=?,af_x2=?,af_y2=?,af_mode=? WHERE id=?",
            params![w as i64, h as i64, af[0], af[1], af[2], af[3], mode, frame],
        );
        let det = lib.detection(frame, "vehicle", 0.95);
        lib.sql(
            "UPDATE detections SET x1=?,y1=?,x2=?,y2=?,heuristic=0.95,rating=0.95,cull_reason='2 stars' WHERE id=?",
            params![car[0] as f64, car[1] as f64, car[2] as f64, car[3] as f64, det],
        );
        (frame, det)
    }

    fn rescore_and_wait(lib: &Lib) {
        lib.run("rescore", json!({"jobId": lib.job})).unwrap();
        lib.wait_idle();
    }

    #[test]
    fn an_af_box_off_every_subject_is_the_subject_and_the_detection_a_bystander() {
        let lib = Lib::new("af-off");
        // The smeared car sits top-left; the camera focused on sharp ground to
        // the right, a 3% patch outside every detection.
        let af = [0.70, 0.55, 0.85, 0.70];
        let (frame, det) = smeared_car_frame(&lib, "af.jpg", [100, 100, 900, 700], af, 9);

        rescore_and_wait(&lib);

        let expected = af_score(&lib, "af.jpg", af);
        let af_sharp: Option<f64> = lib.one("SELECT af_sharpness FROM images WHERE id=?", [frame]);
        assert_eq!(af_sharp, Some(expected), "the AF area is measured");
        let rating: f64 = lib.one("SELECT rating FROM images WHERE id=?", [frame]);
        assert!(
            (rating - expected).abs() < 1e-9,
            "the frame is rated on the AF area, not the car: {rating} vs {expected}"
        );
        let (bystander, auto): (i64, i64) = lib
            .db()
            .query_row(
                "SELECT bystander,af_bystander FROM detections WHERE id=?",
                [det],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((bystander, auto), (1, 1));
        let cull: Option<String> = lib.one("SELECT cull_reason FROM detections WHERE id=?", [det]);
        assert!(
            cull.unwrap_or_default().is_empty(),
            "a bystander drives no cull"
        );
        // And it no longer competes: the frame is its own candidate.
        let picked: Option<i64> = lib.one("SELECT burst_pick FROM images WHERE id=?", [frame]);
        let det_pick: Option<i64> = lib.one("SELECT burst_pick FROM detections WHERE id=?", [det]);
        assert_eq!(det_pick, None, "a bystander is never the keeper");
        assert_eq!(
            picked.unwrap_or_default() == 1,
            expected >= sharpness::KEEPER_MIN_RATING,
            "the frame itself is the keeper candidate when its AF area clears the bar"
        );
    }

    #[test]
    fn a_hand_decision_about_a_detection_outlives_the_focus_area() {
        let lib = Lib::new("af-hand");
        let af = [0.70, 0.55, 0.85, 0.70];
        let (_, kept) = smeared_car_frame(&lib, "a.jpg", [100, 100, 900, 700], af, 9);
        // The photographer said this car is not a bystander.
        lib.sql(
            "UPDATE detections SET bystander=0,af_bystander=0,reviewed=1 WHERE id=?",
            [kept],
        );
        let (_, marked) = smeared_car_frame(&lib, "b.jpg", [100, 100, 900, 700], af, 9);
        // ... and this one is, set by hand before the camera's word counted.
        lib.sql("UPDATE detections SET bystander=1 WHERE id=?", [marked]);

        rescore_and_wait(&lib);

        let state = |det: i64| -> (i64, Option<i64>) {
            lib.db()
                .query_row(
                    "SELECT COALESCE(bystander,0),af_bystander FROM detections WHERE id=?",
                    [det],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap()
        };
        assert_eq!(state(kept), (0, Some(0)), "an unmarked car stays unmarked");
        assert_eq!(state(marked), (1, None), "a hand mark is not the camera's");
    }

    #[test]
    fn the_marks_the_focus_area_made_are_taken_back_when_it_lands_on_a_subject() {
        let lib = Lib::new("af-undo");
        // The focus area is now inside the car.
        let af = [0.10, 0.10, 0.20, 0.20];
        let (frame, det) = smeared_car_frame(&lib, "u.jpg", [100, 100, 900, 700], af, 9);
        lib.sql(
            "UPDATE detections SET bystander=1,af_bystander=1,cull_reason=NULL WHERE id=?",
            [det],
        );
        lib.sql("UPDATE images SET af_sharpness=0.9 WHERE id=?", [frame]);

        rescore_and_wait(&lib);

        let (bystander, auto): (i64, Option<i64>) = lib
            .db()
            .query_row(
                "SELECT COALESCE(bystander,0),af_bystander FROM detections WHERE id=?",
                [det],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((bystander, auto), (0, None));
        let af_sharp: Option<f64> = lib.one("SELECT af_sharpness FROM images WHERE id=?", [frame]);
        assert_eq!(af_sharp, None);
    }

    #[test]
    fn a_large_af_zone_is_not_the_subject() {
        let lib = Lib::new("af-zone");
        // Mode 22, whole-area AF: 60% of the frame, centred off the car.
        let zone = [0.30, 0.20, 0.95, 0.90];
        let (frame, det) = smeared_car_frame(&lib, "z.jpg", [100, 100, 500, 400], zone, 22);

        rescore_and_wait(&lib);

        let bystander: Option<i64> = lib.one("SELECT bystander FROM detections WHERE id=?", [det]);
        assert_eq!(
            bystander.unwrap_or_default(),
            0,
            "the car stays the subject"
        );
        let af_sharp: Option<f64> = lib.one("SELECT af_sharpness FROM images WHERE id=?", [frame]);
        assert_eq!(af_sharp, None, "the zone is not measured as a subject");
    }

    #[test]
    fn the_backfill_marks_bystanders_without_reading_a_frame_the_area_does_not_decide() {
        let lib = Lib::new("af-backfill");
        let af = [0.70, 0.55, 0.85, 0.70];
        let (frame, det) = smeared_car_frame(&lib, "bf.jpg", [100, 100, 900, 700], af, 9);
        // A frame whose AF centre is inside its car needs no pixels at all:
        // its original is not even on disk.
        let (inside, inside_det) = smeared_car_frame(
            &lib,
            "gone.jpg",
            [100, 100, 900, 700],
            [0.1, 0.1, 0.2, 0.2],
            9,
        );
        std::fs::remove_file(lib.root.join("gone.jpg")).unwrap();

        let task = lib.d().hub.start("Measuring", 0);
        let (measured, unread) = measure_af_frames(lib.d(), lib.job, &cfg(), &task).unwrap();
        task.finish();

        assert_eq!((measured, unread), (1, 0));
        let bystander: i64 = lib.one(
            "SELECT COALESCE(bystander,0) FROM detections WHERE id=?",
            [det],
        );
        assert_eq!(bystander, 1);
        let kept: i64 = lib.one(
            "SELECT COALESCE(bystander,0) FROM detections WHERE id=?",
            [inside_det],
        );
        assert_eq!(kept, 0);
        let cull: Option<String> = lib.one("SELECT cull_reason FROM detections WHERE id=?", [det]);
        assert!(cull.unwrap_or_default().is_empty());
        let none: Option<f64> = lib.one("SELECT af_sharpness FROM images WHERE id=?", [inside]);
        assert_eq!(none, None);
        let score: Option<f64> = lib.one("SELECT af_sharpness FROM images WHERE id=?", [frame]);
        assert!(score.is_some());
    }

    #[test]
    fn a_frame_without_an_af_box_keeps_the_detection_box_measure() {
        let lib = Lib::new("af-none");
        let (w, h) = (2400usize, 1600usize);
        let data = noise_data(w, h, [0; 4]);
        save_frame(&lib, "plain.jpg", w, h, &data);
        let frame = lib.frame("plain.jpg", Some(1));
        let car = lib.detection(frame, "vehicle", 0.95);
        lib.sql(
            "UPDATE detections SET x1=400,y1=400,x2=2000,y2=1200,heuristic=0.95 WHERE id=?",
            [car],
        );

        lib.run("rescore", json!({"jobId": lib.job})).unwrap();
        lib.wait_idle();
        let rating: f64 = lib.one("SELECT rating FROM detections WHERE id=?", [car]);
        assert!(
            rating >= sharpness::KEEPER_MIN_RATING,
            "no AF box: the detection box is measured as before: {rating}"
        );
        let af: Option<f64> = lib.one("SELECT af_x1 FROM images WHERE id=?", [frame]);
        assert_eq!(af, None, "nothing invented an AF box");
        // A second re-score of the same pixels keeps the same number.
        lib.run("rescore", json!({"jobId": lib.job})).unwrap();
        lib.wait_idle();
        let again: f64 = lib.one("SELECT rating FROM detections WHERE id=?", [car]);
        assert_eq!(again, rating);
    }

    // ---- one rating everywhere ------------------------------------------------
    //
    // A frame is rated by the scan, by a re-score and by a feature toggle's
    // re-rate. These tests scan synthetic frames with the scan's own functions,
    // store what the scan stores, run `rescore`, and demand the same numbers.

    use conrod_vision::imageops::Rgb;

    const W: usize = 3000;
    const H: usize = 2000;

    fn hash(x: usize, y: usize) -> u32 {
        let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA6B);
        h ^= h >> 15;
        h = h.wrapping_mul(0x2C1B_3C6D);
        h ^ (h >> 12)
    }

    /// A box blur of `len` px along x (`along_x`) or y, twice: a smear.
    fn smear(src: &[u8], len: usize, along_x: bool) -> Vec<u8> {
        let mut cur = src.to_vec();
        for _ in 0..2 {
            let mut out = vec![0u8; cur.len()];
            for y in 0..H {
                for x in 0..W {
                    let mut acc = 0u32;
                    for i in 0..len {
                        let o = i as isize - len as isize / 2;
                        let (sx, sy) = if along_x {
                            ((x as isize + o).clamp(0, W as isize - 1) as usize, y)
                        } else {
                            (x, (y as isize + o).clamp(0, H as isize - 1) as usize)
                        };
                        acc += u32::from(cur[sy * W + sx]);
                    }
                    out[y * W + x] = (acc / len as u32) as u8;
                }
            }
            cur = out;
        }
        cur
    }

    /// The three planes every fixture is cut from: 32 px blocks of two luma
    /// levels (real step edges the edge census can judge), the same blocks
    /// smeared in both axes (nothing in it is sharp), and smeared along x only
    /// (the streaked background of a held pan).
    fn planes() -> &'static (Vec<u8>, Vec<u8>, Vec<u8>) {
        static PLANES: std::sync::OnceLock<(Vec<u8>, Vec<u8>, Vec<u8>)> =
            std::sync::OnceLock::new();
        PLANES.get_or_init(|| {
            let mut sharp = vec![0u8; W * H];
            for y in 0..H {
                for x in 0..W {
                    let level = if hash(x / 32, y / 32) & 1 == 0 {
                        70
                    } else {
                        190
                    };
                    sharp[y * W + x] = level + (hash(x, y) % 7) as u8;
                }
            }
            let soft = smear(&smear(&sharp, 41, true), 41, false);
            let streak = smear(&sharp, 121, true);
            (sharp, soft, streak)
        })
    }

    fn crisp(x: usize, y: usize) -> u8 {
        planes().0[y * W + x]
    }

    fn smeared(x: usize, y: usize) -> u8 {
        planes().1[y * W + x]
    }

    fn streaked(x: usize, y: usize) -> u8 {
        planes().2[y * W + x]
    }
    fn scene(pixel: impl Fn(usize, usize) -> u8) -> Rgb {
        let (w, h) = (W, H);
        let mut data = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                let v = pixel(x, y);
                data.extend_from_slice(&[v, v, v]);
            }
        }
        Rgb::new(w, h, data)
    }

    fn inside(bbox: [f64; 4], x: usize, y: usize) -> bool {
        (bbox[0]..bbox[2]).contains(&(x as f64)) && (bbox[1]..bbox[3]).contains(&(y as f64))
    }

    /// One frame of the parity test: what is in it, and the album's preset.
    struct Fixture {
        name: &'static str,
        preset: &'static str,
        image: Rgb,
        /// The detector's boxes: (COCO class, box).
        found: Vec<(usize, [f64; 4])>,
    }

    fn fixtures() -> Vec<Fixture> {
        let car = [800.0, 600.0, 1800.0, 1300.0];
        let person = [800.0, 300.0, 1600.0, 1700.0];
        let rider = (conrod_core::sport::PERSON, [1240.0, 500.0, 1440.0, 1100.0]);
        let bull = (conrod_core::sport::COW, [1000.0, 800.0, 1800.0, 1800.0]);
        vec![
            Fixture {
                name: "vehicle-sharp",
                preset: "motorsport",
                image: scene(crisp),
                found: vec![(2, car)],
            },
            Fixture {
                name: "vehicle-smeared-over-a-sharp-banner",
                preset: "motorsport",
                image: scene(|x, y| {
                    if inside(car, x, y) {
                        smeared(x, y)
                    } else {
                        crisp(x, y)
                    }
                }),
                found: vec![(2, car)],
            },
            Fixture {
                name: "pan",
                preset: "motorsport",
                image: scene(|x, y| {
                    if inside(car, x, y) {
                        crisp(x, y)
                    } else {
                        streaked(x, y)
                    }
                }),
                found: vec![(2, car)],
            },
            Fixture {
                name: "rider-on-a-bull",
                preset: "sport-rodeo",
                image: scene(crisp),
                found: vec![rider, bull],
            },
            Fixture {
                name: "portrait",
                preset: "portrait",
                image: scene(|x, y| {
                    if inside([1050.0, 600.0, 1150.0, 700.0], x, y) {
                        smeared(x, y)
                    } else {
                        crisp(x, y)
                    }
                }),
                found: vec![(conrod_core::sport::PERSON, person)],
            },
            // A sharp car over a smooth, deliberately blurred background:
            // detail anywhere in the frame is enough, the bokeh is no fault.
            Fixture {
                name: "vehicle-sharp-on-bokeh",
                preset: "motorsport",
                image: scene(|x, y| if inside(car, x, y) { crisp(x, y) } else { 128 }),
                found: vec![(2, car)],
            },
            // Nothing in focus anywhere: smeared everywhere, no subject.
            Fixture {
                name: "frame-smeared-everywhere",
                preset: "motorsport",
                image: scene(smeared),
                found: vec![],
            },
            // The whole frame at clipped white, and at clipped black.
            Fixture {
                name: "frame-blown-out",
                preset: "motorsport",
                image: scene(|_, _| 255),
                found: vec![],
            },
            Fixture {
                name: "frame-crushed",
                preset: "motorsport",
                image: scene(|_, _| 0),
                found: vec![],
            },
        ]
    }

    /// What a scan of `fixture` stores: the same functions `cull_frame` calls,
    /// in the same order, on the pixels the scan would decode from the file.
    #[allow(clippy::type_complexity)]
    fn scanned(
        fixture: &Fixture,
        path: &std::path::Path,
        cfg: &Settings,
    ) -> (
        Vec<crate::Subject>,
        f64,
        Option<f64>,
        Option<f64>,
        crate::flaw::Census,
        Option<crate::flaw::Flaw>,
        f64,
    ) {
        let frame = conrod_io::raw::read(path).unwrap();
        let image = Rgb::decode_jpeg(&frame.preview, 1)
            .unwrap()
            .orient(frame.orientation);
        let grey = image.to_gray();
        let strictness = cfg.effective_blur();
        let preset = ShootPreset::parse(&cfg.scan_profile);
        let opts = crate::detect_options(cfg);
        let found: Vec<conrod_vision::detect::Detection> = fixture
            .found
            .iter()
            .map(|(class_id, bbox)| conrod_vision::detect::Detection {
                class_id: *class_id,
                conf: 0.9,
                bbox: *bbox,
                crop_box: conrod_vision::detect::expand_box(
                    *bbox,
                    image.width,
                    image.height,
                    &opts,
                ),
            })
            .collect();
        let boxes: Vec<[f64; 4]> = found.iter().map(|d| d.bbox).collect();
        let models = HashMap::new();
        let framing_policy = crate::framing_policy(preset);
        let ctx = crate::DetectCtx {
            image: &image,
            grey: &grey,
            settings: cfg,
            preset,
            strictness: &strictness,
            models: &models,
            boxes: &boxes,
            af_opinion_area: None,
            framing_policy: framing_policy.as_ref(),
            tilt: None,
            quality: None,
        };
        let mut subjects: Vec<crate::Subject> = found
            .iter()
            .filter_map(|det| crate::rate_detection(det, &ctx))
            .collect();
        if matches!(
            preset,
            ShootPreset::SportRodeo | ShootPreset::SportEquestrian
        ) {
            subjects.extend(crate::rodeo_read(&grey, &found, cfg, &strictness).1);
        }
        // A frame with no subject is rated by `bare_frame`, as the scan does.
        let whole = if subjects.is_empty() {
            crate::bare_frame(&grey, &strictness, None).score
        } else {
            let whole = sharpness::measure(&grey, None, None);
            whole.measured.then_some(whole.score)
        };
        let panning = subjects
            .iter()
            .any(|s| matches!(s.region_type, "vehicle" | "person") && s.panning);
        let share = panning
            .then(|| sharpness::frame_sharp_share(&grey))
            .flatten();
        let rated: Vec<_> = subjects
            .iter()
            .map(|s| (s.region_type, s.bbox, s.rating))
            .collect();
        let boxes = subjects
            .iter()
            .filter(|s| !s.bystander)
            .map(|s| (s.region_type, s.bbox));
        let subject_region = crate::flaw::subject_box(None, boxes, (grey.width, grey.height));
        let exposure = conrod_vision::exposure::measure(&image, subject_region.map(|s| s.bbox));
        let census = crate::flaw::census(&grey, Some(&exposure), subject_region, false);
        let flaw = crate::flaw::judge(
            &census,
            Some(exposure.shadow_clip),
            cfg,
            &preset.policy(),
            false,
        );
        let rating =
            crate::final_frame_rating(&cfg.lanes(), &rated, whole, panning, share, None, flaw);
        (
            subjects,
            rating,
            whole,
            share,
            census,
            flaw,
            exposure.shadow_clip,
        )
    }

    #[test]
    fn a_scan_and_a_rescore_rate_the_same_frame_the_same() {
        for fixture in fixtures() {
            let lib = Lib::new("rate-parity");
            // This compares scan and rescore for every preset's own policy, so
            // every type is enabled here regardless of the shipping defaults.
            for preset in conrod_core::profile::ShootPreset::ALL {
                crate::lock(&lib.d().settings)
                    .preset_overrides
                    .insert(preset.name().into(), true);
            }
            lib.run(
                "update_job_settings",
                json!({"jobId": lib.job, "patch": {"scan_profile": fixture.preset}}),
            )
            .unwrap();
            let cfg = settings_of(&lib);
            let name = format!("{}.jpg", fixture.name);
            let path = lib.root.join(&name);
            crate::desktop::save_jpeg(&fixture.image, &path).unwrap();
            let image = lib.frame(&name, Some(1));
            let (subjects, rating, whole, share, census, flaw, shadow) =
                scanned(&fixture, &path, &cfg);
            assert!(
                !subjects.is_empty() || fixture.found.is_empty(),
                "{}: nothing scanned",
                fixture.name
            );
            for s in &subjects {
                crate::desktop::insert_subject(&lib.db(), image, s).unwrap();
            }
            lib.sql(
                "UPDATE images SET width=3000,height=2000,sharpness=?,rating=?,pan_share=?,detail_edges=?,white_clip=?,black_clip=?,obstructed=?,shadow_clip=?,flaw=? WHERE id=?",
                params![
                    whole,
                    rating,
                    share,
                    census.detail_edges,
                    census.white_clip,
                    census.black_clip,
                    census.obstructed.map(|v| v as i64),
                    shadow,
                    flaw.map(|f| f.reason()),
                    image
                ],
            );
            let stored = |lib: &Lib| -> Vec<(f64, String, i64)> {
                let db = lib.db();
                let mut q = db
                    .prepare(
                        "SELECT rating, COALESCE(cull_reason,''), COALESCE(panning,0) FROM detections WHERE image_id=? ORDER BY id",
                    )
                    .unwrap();
                q.query_map([image], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                    .unwrap()
                    .map(|row| row.unwrap())
                    .collect()
            };
            let before = stored(&lib);
            let frame_before: f64 = lib.one("SELECT rating FROM images WHERE id=?", [image]);

            lib.run("rescore", json!({"jobId": lib.job})).unwrap();
            lib.wait_idle();

            let after = stored(&lib);
            assert_eq!(before.len(), after.len(), "{}", fixture.name);
            for (n, (b, a)) in before.iter().zip(&after).enumerate() {
                assert!(
                    (b.0 - a.0).abs() < 1e-9,
                    "{} subject {n}: scan rated {}, rescore {}",
                    fixture.name,
                    b.0,
                    a.0
                );
                assert_eq!(b.1, a.1, "{} subject {n}: cull reason", fixture.name);
                assert_eq!(b.2, a.2, "{} subject {n}: pan flag", fixture.name);
            }
            let frame_after: f64 = lib.one("SELECT rating FROM images WHERE id=?", [image]);
            assert!(
                (frame_before - frame_after).abs() < 1e-9,
                "{}: scan rated the frame {frame_before}, rescore {frame_after}",
                fixture.name
            );
            // The frame's own fault is one rule: the scan's verdict is the
            // re-score's, and a flawed frame is capped by it.
            let flaw_after: Option<String> = lib.one("SELECT flaw FROM images WHERE id=?", [image]);
            assert_eq!(
                flaw_after.as_deref(),
                flaw.map(|f| f.reason()),
                "{}: flaw",
                fixture.name
            );
            if let Some(flaw) = flaw {
                assert!(
                    frame_after <= flaw.cap() + 1e-9,
                    "{}: a {} frame is rated {frame_after}",
                    fixture.name,
                    flaw.reason()
                );
            }
            // The fixtures must mean what they say.
            match fixture.name {
                "pan" => {
                    assert!(
                        before.iter().any(|s| s.2 == 1),
                        "the pan fixture is a held pan: {before:?}"
                    );
                    assert!(share.is_some(), "a pan carries its sharp share");
                }
                "rider-on-a-bull" => {
                    let riders: i64 = lib.one(
                        "SELECT count(*) FROM detections WHERE image_id=? AND cls=?",
                        params![image, crate::RIDER_CLASS],
                    );
                    assert_eq!(riders, 1, "one synthetic rider row");
                    assert_eq!(subjects.len(), 3, "person, bull and the rider pair");
                }
                "portrait" => assert_eq!(subjects.len(), 1, "the person"),
                "vehicle-sharp" => assert!(before[0].0 > 0.7, "{before:?}"),
                "vehicle-sharp-on-bokeh" => {
                    assert!(flaw.is_none(), "a sharp car on smooth bokeh is no fault");
                    assert!(before[0].0 > 0.7, "{before:?}");
                }
                "frame-smeared-everywhere" => {
                    assert_eq!(flaw, Some(crate::flaw::Flaw::Blurred), "{census:?}");
                    assert!(frame_after < sharpness::KEEPER_MIN_RATING);
                }
                "frame-blown-out" => assert_eq!(flaw, Some(crate::flaw::Flaw::Overexposed)),
                "frame-crushed" => assert_eq!(flaw, Some(crate::flaw::Flaw::Underexposed)),
                "vehicle-smeared-over-a-sharp-banner" => {
                    assert!(before[0].0 < 0.5, "a smeared car is soft: {before:?}")
                }
                _ => {}
            }
        }
    }

    fn settings_of(lib: &Lib) -> Settings {
        crate::operations::settings(lib.d(), lib.job).unwrap()
    }

    #[test]
    fn a_subject_nothing_can_measure_is_left_out_and_never_culled() {
        let mut cfg = cfg();
        cfg.auto_reject_below_stars = 3;
        let flat = scene(|_, _| 90);
        let grey = flat.to_gray();
        let opts = crate::detect_options(&cfg);
        let bbox = [800.0, 600.0, 1800.0, 1300.0];
        let det = conrod_vision::detect::Detection {
            class_id: 2,
            conf: 0.9,
            bbox,
            crop_box: conrod_vision::detect::expand_box(bbox, 3000, 2000, &opts),
        };
        let models = HashMap::new();
        let strictness = cfg.effective_blur();
        let ctx = crate::DetectCtx {
            image: &flat,
            grey: &grey,
            settings: &cfg,
            preset: ShootPreset::Motorsport,
            strictness: &strictness,
            models: &models,
            boxes: &[bbox],
            af_opinion_area: None,
            framing_policy: None,
            tilt: None,
            quality: None,
        };
        assert!(
            crate::rate_detection(&det, &ctx).is_none(),
            "an unmeasurable car is not a subject scored 0.0 and culled as '1 star'"
        );
        assert!(crate::rider_rating(&grey, bbox, &strictness).is_none());
    }

    #[test]
    fn a_condition_report_re_score_does_not_cull_on_the_star_floor() {
        let mut report = cfg();
        report.scan_profile = "property-report".into();
        report.auto_reject_below_stars = 3;
        report.cull_blurred = true;
        // Two stars, soft but not blurred: the scan keeps it on a condition
        // report, and so must the re-score.
        let soft = remeasure(&stored("vehicle", 0.66, &[]), None, &report);
        assert_eq!(sharpness::stars_for(soft.rating), 2);
        assert_eq!(soft.cull_reason, "");
        // The same album as a motorsport shoot culls it.
        let mut shoot = report.clone();
        shoot.scan_profile = "motorsport".into();
        assert_eq!(
            remeasure(&stored("vehicle", 0.66, &[]), None, &shoot).cull_reason,
            "2 stars"
        );
        // Clearly blurred goes either way.
        assert_eq!(
            remeasure(&stored("vehicle", 0.2, &[]), None, &report).cull_reason,
            "too blurred"
        );
    }

    #[test]
    fn rescore_fixes_old_soft_dealership_album_using_frame_focal() {
        let lib = Lib::new("rescore-dealer-frame-focal");
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {"scan_profile": "auto-dealer"}}),
        )
        .unwrap();
        // Create a crisp shallow-DOF close-up JPEG: sharp checkerboard in 15% of frame,
        // smooth neutral background elsewhere.
        let (w, h) = (768usize, 768usize);
        let mut rgb = vec![128u8; w * h * 3];
        let side = (w as f64 * 0.15_f64.sqrt()) as usize;
        let corner = (w - side) / 2;
        for y in corner..corner + side {
            for x in corner..corner + side {
                let v = if ((x - corner) / 6 + (y - corner) / 6).is_multiple_of(2) {
                    235u8
                } else {
                    20u8
                };
                let i = (y * w + x) * 3;
                rgb[i] = v;
                rgb[i + 1] = v;
                rgb[i + 2] = v;
            }
        }
        crate::desktop::save_jpeg(
            &conrod_vision::imageops::Rgb::new(w, h, rgb),
            &lib.root.join("detail.jpg"),
        )
        .unwrap();
        let frame = lib.frame("detail.jpg", Some(1));
        // Simulate an older Dealership scan that ran YOLO and rated the frame soft + obstructed.
        let old_det = lib.detection(frame, "vehicle", 0.45);
        lib.sql(
            "UPDATE detections SET x1=50,y1=50,x2=700,y2=700,heuristic=0.45,rating=0.45 WHERE id=?",
            [old_det],
        );
        lib.sql(
            "UPDATE images SET width=768,height=768,sharpness=0.45,rating=0.45,obstructed=1,flaw='obstructed' WHERE id=?",
            [frame],
        );

        lib.run("rescore", json!({"jobId": lib.job})).unwrap();
        lib.wait_idle();
        assert_eq!(lib.task("Re-scoring")["state"], "done");
        let rating: f64 = lib.one("SELECT rating FROM images WHERE id=?", [frame]);
        let flaw: Option<String> = lib.one("SELECT flaw FROM images WHERE id=?", [frame]);
        assert!(
            rating >= sharpness::SHARP_AT,
            "rescore under FrameFocal must rescue old soft dealership rating: {rating:.4}"
        );
        assert_ne!(
            flaw.as_deref(),
            Some("obstructed"),
            "FrameFocal rescore must clear legacy obstructed flaw"
        );
    }
}
