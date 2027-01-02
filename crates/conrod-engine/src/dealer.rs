//! Dealership stock workflow helpers: album-level single-vehicle info,
//! experimental shot-angle re-tagging, and full-frame plate OCR on frames
//! flagged `plate_visible` (zero YOLO car detection required).

use crate::desktop::{rows, Desktop, Result};
use crate::{err, lock};
use conrod_core::dealer::DealerTag;
use conrod_core::models;
use conrod_core::progress::{READ_PLATES, TAG_ANGLES};
use conrod_core::settings::Settings;
use conrod_core::tasks::Task;
use conrod_vision::dealer::DealerTagger;
use conrod_vision::detect::Device;
use conrod_vision::imageops::Rgb;
use conrod_vision::plates::{self, PlateDetector, PlateOptions, PlateReader};
use conrod_vision::sharpness;
use rusqlite::params;
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Key under which album-level [`conrod_core::dealer::DealerCarInfo`] is stored
/// inside `jobs.settings_json`.
pub(crate) const DEALER_CAR_INFO: &str = "dealer_car_info";

/// Plate-OCR options for flagged dealership frames (`plate_reader` forced on).
pub(crate) fn plate_options(s: &Settings) -> PlateOptions {
    PlateOptions {
        plate_conf: s.plate_conf as f32,
        plate_reader: true,
        plate_reader_min_conf: s.plate_reader_min_conf as f32,
        plate_native_search: s.plate_native_search,
        plate_native_lower: s.plate_native_lower,
        plate_tile_edge: s.plate_tile_edge.max(32) as usize,
        plate_tile_overlap: s.plate_tile_overlap,
        plate_pad_x: s.plate_pad_x,
        plate_pad_y: s.plate_pad_y,
        plate_ocr_edge: s.plate_ocr_edge.max(32) as usize,
        plate_min_len: s.plate_min_len.max(1) as usize,
        plate_max_len: s.plate_max_len.max(1) as usize,
        max_plates_per_vehicle: s.max_plates_per_vehicle.max(1) as usize,
        number_min_len: s.number_min_len.max(1) as usize,
        number_max_len: s.number_max_len.max(1) as usize,
    }
}

/// Pick the album's consensus registration plate from per-frame reads:
/// highest vote count wins; ties break by summed confidence, then max
/// confidence, then alphabetical order for determinism.
pub(crate) fn consensus_plate(reads: &[(String, f64)]) -> Option<(String, f64)> {
    let mut votes: HashMap<String, (usize, f64, f64)> = HashMap::new();
    for (raw, conf) in reads {
        let plate: String = raw
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_uppercase())
            .collect();
        if plate.is_empty() || !conf.is_finite() || *conf <= 0.0 {
            continue;
        }
        let entry = votes.entry(plate).or_insert((0, 0.0, 0.0));
        entry.0 += 1;
        entry.1 += *conf;
        entry.2 = entry.2.max(*conf);
    }
    votes
        .into_iter()
        .max_by(|(p1, v1), (p2, v2)| {
            v1.0.cmp(&v2.0)
                .then_with(|| v1.1.total_cmp(&v2.1))
                .then_with(|| v1.2.total_cmp(&v2.2))
                .then_with(|| p2.cmp(p1))
        })
        .map(|(plate, (_, _, max_conf))| (plate, max_conf))
}

/// Crop one plate box with padding and Lanczos upscale for the plate reader.
fn crop_plate_box(image: &Rgb, bbox: [i64; 4], opts: &PlateOptions) -> Rgb {
    let [x1, y1, x2, y2] = bbox;
    let pad_x = (x2 - x1) as f64 * opts.plate_pad_x;
    let pad_y = (y2 - y1) as f64 * opts.plate_pad_y;
    let cx1 = (((x1 as f64 - pad_x) as i64).max(0) as usize).min(image.width);
    let cy1 = (((y1 as f64 - pad_y) as i64).max(0) as usize).min(image.height);
    let cx2 = (((x2 as f64 + pad_x) as i64).max(0) as usize)
        .min(image.width)
        .max(cx1);
    let cy2 = (((y2 as f64 + pad_y) as i64).max(0) as usize)
        .min(image.height)
        .max(cy1);
    let crop = image.crop(cx1, cy1, cx2, cy2);
    if crop.width < 10 || crop.height < 6 {
        return crop;
    }
    let longest = crop.width.max(crop.height);
    if longest < opts.plate_ocr_edge {
        let scale = opts.plate_ocr_edge as f64 / longest as f64;
        let w = ((crop.width as f64 * scale) as i64).max(1) as usize;
        let h = ((crop.height as f64 * scale) as i64).max(1) as usize;
        return crop.resize(w, h, conrod_vision::imageops::Filter::Lanczos);
    }
    crop
}

/// Validate a raw plate-reader candidate via [`plates::interpret`] and
/// [`plates::looks_like_plate`] / [`plates::trim_to_format`].
pub(crate) fn validate_plate_candidate(
    raw: &str,
    conf: f64,
    opts: &PlateOptions,
) -> Option<(String, f64)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !conf.is_finite() || conf <= 0.0 {
        return None;
    }
    let interpreted = plates::interpret(&[(trimmed.to_string(), conf)], opts);
    let text = interpreted.text?;
    let candidate = plates::trim_to_format(&text);
    plates::looks_like_plate(&candidate).then_some((candidate, conf))
}

/// Detect and read a registration plate directly on a full RGB frame
/// (no YOLO vehicle detection required).
pub(crate) fn read_plate_on_frame(
    rgb: &Rgb,
    opts: &PlateOptions,
    detector: &mut PlateDetector,
    reader: &mut PlateReader,
) -> std::result::Result<Option<(String, f64)>, String> {
    let mut candidates = detector.detect_on(rgb, opts.plate_conf)?;
    if candidates.is_empty() && opts.plate_native_search {
        candidates = plates::find_plates_native(rgb, opts, detector)?;
    }
    candidates.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut best: Option<(String, f64)> = None;
    for (bbox, det_conf) in candidates.into_iter().take(opts.max_plates_per_vehicle) {
        let crop = crop_plate_box(rgb, bbox, opts);
        if crop.width < 10 || crop.height < 6 {
            continue;
        }
        let (raw, text_conf) = reader.read(&crop, opts.plate_reader_min_conf)?;
        let weight = 0.5 + 0.5 * f64::from(det_conf);
        let weighted = f64::from(text_conf) * weight;
        if let Some((plate, score)) = validate_plate_candidate(&raw, weighted, opts) {
            if best.as_ref().is_none_or(|(_, prev)| score > *prev) {
                best = Some((plate, score));
            }
        }
    }
    Ok(best)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PlatePassSummary {
    pub flagged: usize,
    pub read: usize,
    pub consensus: Option<String>,
    pub updated_album: bool,
    pub skipped_missing_models: bool,
}

/// Run the `read_plates` stage over every visible frame in `job` whose
/// `dealer_tag.flags.plate_visible == true`, compute the consensus plate, and
/// merge it into the album's `DealerCarInfo` via `merge_auto_plate` (never
/// overwriting a hand-edited plate). Skips gracefully when no frames are
/// flagged or plate ONNX models are not installed on disk.
pub(crate) fn read_flagged_plates(
    d: &Desktop,
    job: i64,
    cfg: &Settings,
    stop: &AtomicBool,
    task: Option<&Task>,
    progress: Option<&crate::progress::Progress>,
) -> Result<PlatePassSummary> {
    let found = rows(
        &lock(&d.reader),
        "SELECT id, path, dealer_tag FROM images \
         WHERE job_id=? AND status='done' AND COALESCE(copy_of,0)=0 \
           AND dealer_tag IS NOT NULL AND TRIM(dealer_tag)<>'' \
         ORDER BY id",
        [job],
    )?;
    let flagged: Vec<(i64, String)> = found
        .into_iter()
        .filter_map(|row| {
            let id = row["id"].as_i64()?;
            let path = row["path"].as_str()?.to_string();
            let tag = DealerTag::from_json(row["dealer_tag"].as_str())?;
            tag.flags.plate_visible.then_some((id, path))
        })
        .collect();

    if flagged.is_empty() {
        if let Some(p) = progress {
            p.total(READ_PLATES, 0);
            p.finish_stage(READ_PLATES);
        }
        return Ok(PlatePassSummary::default());
    }

    // If a background download of the plate pair is already running, wait cleanly;
    // otherwise never block or hit the network in offline/test runs.
    if models::find(models::PLATE_DETECTOR).is_none()
        || models::find(models::PLATE_READER).is_none()
    {
        crate::setup::wait_if_downloading(crate::setup::IDENTIFY_PLATES, stop);
    }
    let (Some(det_path), Some(rec_path)) = (
        models::find(models::PLATE_DETECTOR),
        models::find(models::PLATE_READER),
    ) else {
        d.hub
            .note("Plate reading skipped (plate ONNX models are not installed)");
        if let Some(p) = progress {
            p.skip_stage(READ_PLATES);
        }
        return Ok(PlatePassSummary {
            flagged: flagged.len(),
            skipped_missing_models: true,
            ..PlatePassSummary::default()
        });
    };

    let mut detector = match PlateDetector::load(&det_path, Device::Cpu) {
        Ok(det) => det,
        Err(e) => {
            d.hub
                .note(format!("Plate reading skipped (detector load failed): {e}"));
            if let Some(p) = progress {
                p.skip_stage(READ_PLATES);
            }
            return Ok(PlatePassSummary {
                flagged: flagged.len(),
                skipped_missing_models: true,
                ..PlatePassSummary::default()
            });
        }
    };
    let mut reader = match PlateReader::load(&rec_path, Device::Cpu) {
        Ok(rec) => rec,
        Err(e) => {
            d.hub
                .note(format!("Plate reading skipped (reader load failed): {e}"));
            if let Some(p) = progress {
                p.skip_stage(READ_PLATES);
            }
            return Ok(PlatePassSummary {
                flagged: flagged.len(),
                skipped_missing_models: true,
                ..PlatePassSummary::default()
            });
        }
    };

    let total = flagged.len() as u64;
    if let Some(p) = progress {
        p.phase(READ_PLATES);
        p.describe(
            READ_PLATES,
            format!("{} + {}", models::PLATE_DETECTOR, models::PLATE_READER),
            detector.device,
        );
        p.total(READ_PLATES, total);
    }
    if let Some(task) = task {
        task.progress(0, total);
        task.detail(format!("Reading plates on {total} flagged frames"));
    }

    let opts = plate_options(cfg);
    let control = d.stage_control(job);
    let mut reads: Vec<(String, f64)> = Vec::new();
    let mut skipped_by_user = false;

    for (idx, (image_id, path_str)) in flagged.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if control.is_skipped(READ_PLATES) {
            skipped_by_user = true;
            break;
        }
        if !control.park_with(READ_PLATES, stop, progress) {
            break;
        }
        if control.is_skipped(READ_PLATES) {
            skipped_by_user = true;
            break;
        }
        let path = Path::new(path_str);
        let file = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Some(p) = progress {
            p.busy(READ_PLATES, 0, READ_PLATES, "read_plates", &file);
        }
        let decoded = conrod_io::raw::read(path)
            .and_then(|frame| Ok(Rgb::decode_jpeg(&frame.preview, 1)?.orient(frame.orientation)));
        if let Ok(rgb) = decoded {
            if let Ok(Some((plate, conf))) =
                read_plate_on_frame(&rgb, &opts, &mut detector, &mut reader)
            {
                reads.push((plate.clone(), conf));
                d.finished(
                    job,
                    crate::worklog::Kind::Angle,
                    *image_id,
                    json!({
                        "plate": plate,
                        "plateConf": conf,
                    }),
                );
            }
        }
        if let Some(p) = progress {
            p.advance(READ_PLATES, 1);
        }
        if let Some(task) = task {
            task.progress(idx as u64 + 1, total);
        }
    }

    if let Some(p) = progress {
        p.idle(READ_PLATES, 0);
        if skipped_by_user {
            p.skip_stage(READ_PLATES);
        } else if !stop.load(Ordering::Relaxed) {
            p.finish_stage(READ_PLATES);
        }
    }

    let consensus = consensus_plate(&reads).map(|(plate, _)| plate);
    let mut updated_album = false;
    if let Some(ref plate) = consensus {
        let mut info = d.dealer_car_info(job)?;
        if info.merge_auto_plate(plate) {
            d.write_dealer_car_info(job, &info)?;
            updated_album = true;
        }
        if let Some(p) = progress {
            p.add_found(|found| found.plates = found.plates.max(1));
        }
    }

    Ok(PlatePassSummary {
        flagged: flagged.len(),
        read: reads.len(),
        consensus,
        updated_album,
        skipped_missing_models: false,
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TagPassSummary {
    pub total: usize,
    pub tagged: usize,
    pub preserved_confirmed: usize,
    pub unread: usize,
}

/// Re-run the experimental Dealership Shot Tagger over every visible scanned
/// frame of `job` without re-scanning the album. User-confirmed tags are
/// always preserved.
pub(crate) fn tag_album_angles(
    d: &Desktop,
    job: i64,
    cfg: &Settings,
    stop: &AtomicBool,
    task: &Task,
    progress: Option<&crate::progress::Progress>,
) -> Result<TagPassSummary> {
    if models::dealer_tagger_pair().is_none() {
        crate::setup::wait_if_downloading(crate::setup::DEALER_TAGGER, stop);
    }
    let Some((model, config)) = models::dealer_tagger_pair() else {
        return Err(
            "Dealership shot tagger model is not installed. Download it in Settings → AI first."
                .into(),
        );
    };

    let frames = rows(
        &lock(&d.reader),
        "SELECT id, path, dealer_tag, rating FROM images \
         WHERE job_id=? AND status='done' AND COALESCE(copy_of,0)=0 ORDER BY id",
        [job],
    )?;
    if frames.is_empty() {
        task.detail("No scanned frames to tag");
        return Ok(TagPassSummary::default());
    }

    let _gpu = crate::gpu::stage();
    let mut tagger = DealerTagger::load(&model, &config, Device::Auto)
        .map_err(|e| format!("Could not load dealership shot tagger: {e}"))?;
    let use_tta = tagger.resolve_tta(cfg.dealer_tagger_tta());

    let total = frames.len() as u64;
    task.progress(0, total);
    task.detail(format!(
        "Tagging angles & sides on {total} frames ({}, TTA={})",
        tagger.device,
        if use_tta { "on" } else { "off" }
    ));
    if let Some(p) = progress {
        p.phase(TAG_ANGLES);
        p.describe(TAG_ANGLES, models::DEALER_TAGGER_MODEL, tagger.device);
        p.total(TAG_ANGLES, total);
    }

    let control = d.stage_control(job);
    let mut summary = TagPassSummary {
        total: frames.len(),
        ..TagPassSummary::default()
    };

    for (idx, row) in frames.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if !control.park_with(TAG_ANGLES, stop, progress) {
            break;
        }
        let image_id = row["id"].as_i64().unwrap_or_default();
        if DealerTag::from_json(row["dealer_tag"].as_str()).is_some_and(|tag| tag.confirmed) {
            summary.preserved_confirmed += 1;
            if let Some(p) = progress {
                p.advance(TAG_ANGLES, 1);
            }
            task.progress(idx as u64 + 1, total);
            continue;
        }
        let path = Path::new(row["path"].as_str().unwrap_or_default());
        let file = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Some(p) = progress {
            p.busy("read", 0, TAG_ANGLES, "tag_angles", &file);
        }
        let decoded = conrod_io::raw::read(path)
            .and_then(|frame| Ok(Rgb::decode_jpeg(&frame.preview, 1)?.orient(frame.orientation)));
        match decoded.and_then(|rgb| tagger.tag(&rgb, use_tta)) {
            Ok(tag) => {
                let encoded = serde_json::to_string(&tag).map_err(err)?;
                lock(&d.db)
                    .execute(
                        "UPDATE images SET dealer_tag=?1 \
                         WHERE id=?2 AND NOT (json_valid(dealer_tag) AND COALESCE(json_extract(dealer_tag,'$.confirmed'),0)=1)",
                        params![encoded, image_id],
                    )
                    .map_err(err)?;
                let rating = row["rating"].as_f64();
                let note = match rating {
                    Some(r) => json!({
                        "stars": sharpness::stars_for(r),
                        "verdict": sharpness::verdict_for(r, cfg.sharp_at, cfg.blurred_below),
                    }),
                    None => serde_json::Value::Null,
                };
                d.finished(job, crate::worklog::Kind::Angle, image_id, note);
                summary.tagged += 1;
            }
            Err(_) => {
                summary.unread += 1;
            }
        }
        if let Some(p) = progress {
            p.advance(TAG_ANGLES, 1);
        }
        task.progress(idx as u64 + 1, total);
    }

    if let Some(p) = progress {
        p.idle("read", 0);
        if !stop.load(Ordering::Relaxed) {
            p.finish_stage(TAG_ANGLES);
        }
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::Lib;
    use conrod_core::dealer::DealerCarInfo;

    #[test]
    fn consensus_plate_picks_majority_vote_then_confidence_and_preserves_hand_edit() {
        assert_eq!(consensus_plate(&[]), None);
        assert_eq!(consensus_plate(&[("   ".into(), 0.99)]), None);

        // Majority vote beats a single higher-confidence misread.
        let reads = vec![
            ("abc-123".into(), 0.82),
            ("ABD123".into(), 0.96),
            ("ABC123".into(), 0.85),
        ];
        let (plate, conf) = consensus_plate(&reads).expect("consensus");
        assert_eq!(plate, "ABC123");
        assert!((conf - 0.85).abs() < 1e-9);

        // Equal votes break by summed confidence.
        let tie = vec![
            ("XYZ789".into(), 0.91),
            ("AAA111".into(), 0.80),
            ("XYZ789".into(), 0.88),
            ("AAA111".into(), 0.82),
        ];
        assert_eq!(consensus_plate(&tie).unwrap().0, "XYZ789");

        // Merging consensus respects hand edits via DealerCarInfo::merge_auto_plate.
        let mut info = DealerCarInfo::default();
        assert!(info.merge_auto_plate(&plate));
        assert_eq!(info.plate, "ABC123");
        assert!(info.plate_auto);

        // Hand-edited plate is never overwritten by a later consensus read.
        info.plate = "CUSTOM9".into();
        info.plate_auto = false;
        assert!(!info.merge_auto_plate("XYZ789"));
        assert_eq!(info.plate, "CUSTOM9");
        assert!(!info.plate_auto);
    }

    #[test]
    fn validate_plate_candidate_filters_noise_and_keeps_valid_formats() {
        let opts = PlateOptions::default();
        assert_eq!(
            validate_plate_candidate("ABC123", 0.9, &opts).map(|(p, _)| p),
            Some("ABC123".to_string())
        );
        assert_eq!(
            validate_plate_candidate("ABC-123", 0.9, &opts).map(|(p, _)| p),
            Some("ABC123".to_string())
        );
        assert_eq!(
            validate_plate_candidate("IABC123", 0.9, &opts).map(|(p, _)| p),
            Some("ABC123".to_string())
        );
        assert_eq!(
            validate_plate_candidate("1ABC123", 0.9, &opts).map(|(p, _)| p),
            Some("1ABC123".to_string())
        );
        assert_eq!(validate_plate_candidate("NSW", 0.95, &opts), None);
        assert_eq!(validate_plate_candidate("X", 0.95, &opts), None);
    }

    #[test]
    fn read_flagged_plates_skips_cleanly_with_no_flagged_frames() {
        let lib = Lib::new("dealer-plates-none");
        let f = lib.frame("interior.jpg", None);
        let tag = json!({
            "tag": "int_dash",
            "prob": 0.93,
            "flags": {"plate_visible": false, "reflection": false, "people": false},
            "top3": [{"tag": "int_dash", "prob": 0.93}],
            "confirmed": false
        });
        lib.sql(
            "UPDATE images SET dealer_tag=? WHERE id=?",
            params![tag.to_string(), f],
        );
        let cfg = crate::operations::settings(lib.d(), lib.job).unwrap();
        let stop = AtomicBool::new(false);
        let summary = read_flagged_plates(lib.d(), lib.job, &cfg, &stop, None, None).unwrap();
        assert_eq!(summary, PlatePassSummary::default());
    }
}
