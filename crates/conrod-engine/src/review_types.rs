//! The review screen's payload, typed.
//!
//! `desktop::review_payload` used to build this object as `serde_json::Value`
//! from two `rows_compact` queries. The same SQL now maps straight into these
//! structs; the wire path is `serde_json::to_value` of [`ReviewPayload`], so
//! the UI and the tests share one definition.
//!
//! Every optional column is skipped when absent, matching `rows_compact`:
//! a null or empty string costs neither bytes on the wire nor `JSON.parse`
//! time. Detections carry no embedding -- it is only used here to find a
//! known car or person -- but may carry the match it found.

use conrod_vision::similarity;
use rusqlite::Row;
use serde::Serialize;

/// Everything the Review screen opens with: the album's frames and detections,
/// and whether the learned taste head is installed.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ReviewPayload {
    pub frames: Vec<ReviewFrame>,
    pub detections: Vec<ReviewDetection>,
    /// Whether the learned taste head is installed; the review grid reads it to
    /// decide whether to show the taste sort.
    #[serde(rename = "tasteHead")]
    pub taste_head: bool,
}

/// One frame, as the review grid and the inspector read it.
///
/// The fields are in the order the SQL selects them and the old
/// `serde_json::Map` inserted them, so the typed payload is byte-for-byte the
/// JSON the frontend used to receive.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ReviewFrame {
    pub id: i64,
    pub path: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumb_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<f64>,
    pub rejected: i64,
    pub picked: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub burst_key: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dupe_key: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The hand star if one was given, else the best star on its subjects.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manual_stars: Option<i64>,
    /// Whether this frame was picked inside its burst, at frame or subject level.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub burst_pick: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub set_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub set_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moments: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exposure_verdict: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight_clip: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow_clip: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dark_frame: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flaw: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tilt_deg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub converge_deg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level_verdict: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eye_open_min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub smile_max: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buck_score: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taste: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_placement: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_balance_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_balance_y: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_symmetry: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_clutter: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_lines: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_subject_share: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comp_at: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub af_x1: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub af_y1: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub af_x2: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub af_y2: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub af_sharpness: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lens: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iso: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_size: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exposure_time: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exposure_bias: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub f_number: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focal_length: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus_distance: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taken_at: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog_label: Option<String>,
}

/// One detection: what was found in a frame, and what it was read as.
///
/// The fields are in SQL order. The embedding is read for the cross-album
/// match below and never serialised; the match it produced rides along in
/// `known_match` or `known_person_match`.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ReviewDetection {
    pub id: i64,
    pub image_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cls: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crop_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x1: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y1: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x2: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y2: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sharpness: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panning: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plate: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cull_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attributes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub burst_pick: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region_type: Option<String>,
    pub reviewed: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_at: Option<f64>,
    pub rejected: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bystander: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stars: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_key: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_size: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_agreement: Option<f64>,
    /// Read for the known-vehicle/known-person match, never written to the UI.
    #[serde(skip)]
    pub embedding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating_verdict: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sharp_end: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cut_sides: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject_frac: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lead_room: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub framing_score: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub known_match: Option<KnownMatch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub known_person_match: Option<KnownPersonMatch>,
}

/// A known car a detection resembles, as the inspector shows it.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct KnownMatch {
    pub plate: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub make: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colour: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub race_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    pub similarity: f64,
}

/// A known person a face detection resembles.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct KnownPersonMatch {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    pub similarity: f64,
}

/// The frames query, exactly as `desktop::review_payload` ran it.
pub(crate) const FRAMES_SQL: &str = "SELECT i.id,i.path,i.status,i.thumb_path,i.preview_path,i.width,i.height,i.rating,i.rejected,i.picked,i.burst_key,i.dupe_key,i.error, COALESCE(i.stars,(SELECT max(d.stars) FROM detections d WHERE d.image_id=i.id)) AS manual_stars, COALESCE((SELECT max(d.burst_pick) FROM detections d WHERE d.image_id=i.id AND d.burst_pick=1), i.burst_pick) AS burst_pick, i.set_id,i.set_kind,i.moments,i.exposure_verdict,i.highlight_clip,i.shadow_clip,i.dark_frame,i.flaw,i.tilt_deg,i.converge_deg,i.level_verdict,i.eye_open_min,i.smile_max,i.buck_score,i.taste,i.comp_placement,i.comp_mode,i.comp_balance_x,i.comp_balance_y,i.comp_symmetry,i.comp_clutter,i.comp_lines,i.comp_subject_share,i.comp_at,i.af_x1,i.af_y1,i.af_x2,i.af_y2,i.af_sharpness,i.camera,i.lens,i.iso,i.file_size,i.exposure_time,i.exposure_bias,i.f_number,i.focal_length,i.focus_distance,i.taken_at,i.catalog_label FROM images i WHERE job_id=? AND COALESCE(i.copy_of,0)=0 AND COALESCE(i.visible,1)=1 ORDER BY path";

/// The detections query, exactly as `desktop::review_payload` ran it.
pub(crate) const DETECTIONS_SQL: &str = "SELECT d.id,d.image_id,d.cls,d.crop_path,d.x1,d.y1,d.x2,d.y2,d.sharpness,d.panning,d.number,d.plate,d.cull_reason,d.attributes,d.burst_pick,d.region_type,d.reviewed,d.read_at,d.rejected,d.bystander,d.stars,d.group_key,d.group_size,d.group_agreement,d.embedding,d.rating,d.rating_verdict,d.sharp_end,d.quality,d.cut_sides,d.subject_frac,d.lead_room,d.framing_score FROM detections d JOIN images i ON i.id=d.image_id WHERE i.job_id=? AND COALESCE(i.copy_of,0)=0 AND COALESCE(i.visible,1)=1 ORDER BY d.image_id,d.id";

/// A text column, empty as absent (what `rows_compact` did on the wire).
fn text(row: &Row<'_>, name: &str) -> rusqlite::Result<Option<String>> {
    Ok(row
        .get::<_, Option<String>>(name)?
        .filter(|s| !s.is_empty()))
}

impl ReviewFrame {
    /// Read one frame row of [`FRAMES_SQL`].
    pub fn from_row(row: &Row<'_>) -> rusqlite::Result<ReviewFrame> {
        Ok(ReviewFrame {
            id: row.get("id")?,
            path: row.get("path")?,
            status: row.get("status")?,
            thumb_path: text(row, "thumb_path")?,
            preview_path: text(row, "preview_path")?,
            width: row.get("width")?,
            height: row.get("height")?,
            rating: row.get("rating")?,
            rejected: row.get("rejected")?,
            picked: row.get("picked")?,
            burst_key: row.get("burst_key")?,
            dupe_key: row.get("dupe_key")?,
            error: text(row, "error")?,
            manual_stars: row.get("manual_stars")?,
            burst_pick: row.get("burst_pick")?,
            set_id: row.get("set_id")?,
            set_kind: text(row, "set_kind")?,
            moments: text(row, "moments")?,
            exposure_verdict: text(row, "exposure_verdict")?,
            highlight_clip: row.get("highlight_clip")?,
            shadow_clip: row.get("shadow_clip")?,
            dark_frame: row.get("dark_frame")?,
            flaw: text(row, "flaw")?,
            tilt_deg: row.get("tilt_deg")?,
            converge_deg: row.get("converge_deg")?,
            level_verdict: text(row, "level_verdict")?,
            eye_open_min: row.get("eye_open_min")?,
            smile_max: row.get("smile_max")?,
            buck_score: row.get("buck_score")?,
            taste: row.get("taste")?,
            comp_placement: row.get("comp_placement")?,
            comp_mode: text(row, "comp_mode")?,
            comp_balance_x: row.get("comp_balance_x")?,
            comp_balance_y: row.get("comp_balance_y")?,
            comp_symmetry: row.get("comp_symmetry")?,
            comp_clutter: row.get("comp_clutter")?,
            comp_lines: row.get("comp_lines")?,
            comp_subject_share: row.get("comp_subject_share")?,
            comp_at: row.get("comp_at")?,
            af_x1: row.get("af_x1")?,
            af_y1: row.get("af_y1")?,
            af_x2: row.get("af_x2")?,
            af_y2: row.get("af_y2")?,
            af_sharpness: row.get("af_sharpness")?,
            camera: text(row, "camera")?,
            lens: text(row, "lens")?,
            iso: row.get("iso")?,
            file_size: row.get("file_size")?,
            exposure_time: row.get("exposure_time")?,
            exposure_bias: row.get("exposure_bias")?,
            f_number: row.get("f_number")?,
            focal_length: row.get("focal_length")?,
            focus_distance: row.get("focus_distance")?,
            taken_at: row.get("taken_at")?,
            catalog_label: text(row, "catalog_label")?,
        })
    }
}

impl ReviewDetection {
    /// Read one detection row of [`DETECTIONS_SQL`].
    pub fn from_row(row: &Row<'_>) -> rusqlite::Result<ReviewDetection> {
        Ok(ReviewDetection {
            id: row.get("id")?,
            image_id: row.get("image_id")?,
            cls: text(row, "cls")?,
            crop_path: text(row, "crop_path")?,
            x1: row.get("x1")?,
            y1: row.get("y1")?,
            x2: row.get("x2")?,
            y2: row.get("y2")?,
            sharpness: row.get("sharpness")?,
            panning: row.get("panning")?,
            number: text(row, "number")?,
            plate: text(row, "plate")?,
            cull_reason: text(row, "cull_reason")?,
            attributes: text(row, "attributes")?,
            burst_pick: row.get("burst_pick")?,
            region_type: text(row, "region_type")?,
            reviewed: row.get("reviewed")?,
            read_at: row.get("read_at")?,
            rejected: row.get("rejected")?,
            bystander: row.get("bystander")?,
            stars: row.get("stars")?,
            group_key: row.get("group_key")?,
            group_size: row.get("group_size")?,
            group_agreement: row.get("group_agreement")?,
            embedding: text(row, "embedding")?,
            rating: row.get("rating")?,
            rating_verdict: text(row, "rating_verdict")?,
            sharp_end: text(row, "sharp_end")?,
            quality: row.get("quality")?,
            cut_sides: row.get("cut_sides")?,
            subject_frac: row.get("subject_frac")?,
            lead_room: row.get("lead_room")?,
            framing_score: row.get("framing_score")?,
            known_match: None,
            known_person_match: None,
        })
    }
}

/// Attach the best known-car match to each vehicle detection, and the best
/// known-person match to each face: the same rule the old Value pass used.
pub(crate) fn attach_known(
    detections: &mut [ReviewDetection],
    known: &[KnownMatchCandidate],
    people: &[KnownPersonCandidate],
) {
    for detection in detections {
        let Some(vector) = detection.embedding.as_deref().and_then(similarity::unpack) else {
            continue;
        };
        let is_face = detection.region_type.as_deref() == Some("face");
        if is_face {
            if let Some((score, person)) = best(people, &vector, |_candidate| {
                // SFace faces match at its own threshold; an older DINOv2
                // one must be near-identical.
                if vector.len() == conrod_vision::faces::IDENTITY_DIM {
                    f64::from(conrod_vision::faces::SAME_PERSON)
                } else {
                    0.97
                }
            }) {
                detection.known_person_match = Some(KnownPersonMatch {
                    name: person.0.name.clone(),
                    country: person.0.country.clone(),
                    similarity: rounded(score),
                });
            }
        } else if let Some((score, car)) = best(known, &vector, |_| conrod_core::grouping::SAME_CAR)
        {
            detection.known_match = Some(KnownMatch {
                similarity: rounded(score),
                ..car.0.clone()
            });
        }
    }
}

/// A known car and its fingerprint, read once for the whole album.
pub(crate) struct KnownMatchCandidate(pub KnownMatch, pub Vec<f32>);

/// A known person and their fingerprint.
pub(crate) struct KnownPersonCandidate(pub KnownPersonMatch, pub Vec<f32>);

/// The highest-scoring candidate over `threshold`, same score wins by position.
fn best<'a, T>(
    candidates: &'a [T],
    vector: &[f32],
    threshold: impl Fn(&T) -> f64,
) -> Option<(f32, &'a T)>
where
    T: HasVector,
{
    candidates
        .iter()
        .filter(|candidate| candidate.vector().len() == vector.len())
        .filter_map(|candidate| {
            let score = similarity::nearness(vector, candidate.vector());
            (f64::from(score) >= threshold(candidate)).then_some((score, candidate))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
}

/// The fingerprint a candidate carries.
trait HasVector {
    fn vector(&self) -> &[f32];
}

impl HasVector for KnownMatchCandidate {
    fn vector(&self) -> &[f32] {
        &self.1
    }
}

impl HasVector for KnownPersonCandidate {
    fn vector(&self) -> &[f32] {
        &self.1
    }
}

/// The number the UI shows, to three decimals.
fn rounded(score: f32) -> f64 {
    f64::from((score * 1000.0).round() / 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{review_payload, review_payload_typed, rows, rows_compact};
    use rusqlite::{params, Connection};
    use serde_json::{json, Value};

    /// The pre-typed implementation, kept here as the reference the typed
    /// payload must reproduce: same SQL, same `Value` building, same match.
    fn legacy_review_payload(db: &Connection, job: i64) -> Value {
        let frames = rows_compact(db, super::FRAMES_SQL, [job]).unwrap();
        let mut detections = rows_compact(db, super::DETECTIONS_SQL, [job]).unwrap();
        let known: Vec<(Value, Vec<f32>)> = rows(
            db,
            "SELECT plate,make,model,colour,team,race_number,driver,country,embedding FROM known_vehicles WHERE embedding IS NOT NULL AND embedding!=''",
            [],
        )
        .unwrap()
        .into_iter()
        .filter_map(|row| {
            similarity::unpack(row["embedding"].as_str()?).map(|vector| (row, vector))
        })
        .collect();
        let people: Vec<(Value, Vec<f32>)> =
            rows(db, "SELECT name,country,embedding FROM known_people", [])
                .unwrap()
                .into_iter()
                .filter_map(|row| {
                    similarity::unpack(row["embedding"].as_str()?).map(|vector| (row, vector))
                })
                .collect();
        for detection in &mut detections {
            if let Some(vector) = detection["embedding"].as_str().and_then(similarity::unpack) {
                let is_face = detection["region_type"].as_str() == Some("face");
                let candidates = if is_face { &people } else { &known };
                let threshold = if is_face && vector.len() == conrod_vision::faces::IDENTITY_DIM {
                    f64::from(conrod_vision::faces::SAME_PERSON)
                } else if is_face {
                    0.97
                } else {
                    conrod_core::grouping::SAME_CAR
                };
                let best = candidates
                    .iter()
                    .filter(|(_, candidate)| candidate.len() == vector.len())
                    .filter_map(|(item, candidate)| {
                        let score = similarity::nearness(&vector, candidate);
                        (f64::from(score) >= threshold).then_some((score, item))
                    })
                    .max_by(|a, b| a.0.total_cmp(&b.0));
                if let Some((score, item)) = best {
                    let mut item = item.clone();
                    item.as_object_mut().map(|v| v.remove("embedding"));
                    item["similarity"] = json!((score * 1000.0).round() / 1000.0);
                    detection[if is_face {
                        "known_person_match"
                    } else {
                        "known_match"
                    }] = item;
                }
            }
            detection.as_object_mut().map(|d| d.remove("embedding"));
        }
        json!({"frames":frames,"detections":detections,"tasteHead":crate::taste::available()})
    }

    /// A scratch store with a job, a few frames and a few detections, built
    /// from the real schema: enough nulls and empty strings to prove the
    /// compact shape, and both kinds of known match.
    fn fixture() -> (std::path::PathBuf, Connection) {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("conrod-review-{}-{stamp}.db", std::process::id()));
        let db = conrod_store::connect(Some(&path)).expect("the scratch store opens");
        db.execute(
            "INSERT INTO jobs (id,root,label,created_at,status,settings_json) VALUES (1,'C:/shoot','Shoot',1.0,'done','{}')",
            [],
        )
        .unwrap();
        let insert_image = "INSERT INTO images (id,job_id,path,thumb_path,preview_path,width,height,status,rating,rejected,picked,burst_key,camera,taken_at,iso,stars) VALUES (?,1,?,?,?,?,?,'done',?,?,?,?,?,?,?,?)";
        db.execute(
            insert_image,
            params![
                1_i64,
                "C:/shoot/a.CR3",
                "cache/native/thumb-1.jpg",
                "",
                6000_i64,
                4000_i64,
                Some(4.5_f64),
                0_i64,
                1_i64,
                12_i64,
                Some("EOS R5"),
                Some(1000.5_f64),
                Some(400_i64),
                Some(5_i64)
            ],
        )
        .unwrap();
        db.execute(
            insert_image,
            params![
                2_i64,
                "C:/shoot/b.CR3",
                "cache/native/thumb-2.jpg",
                "cache/native/view-2.jpg",
                6000_i64,
                4000_i64,
                Option::<f64>::None,
                0_i64,
                0_i64,
                12_i64,
                Some(""),
                Option::<f64>::None,
                Option::<i64>::None,
                Option::<i64>::None
            ],
        )
        .unwrap();
        // A hidden copy: excluded by the review queries.
        db.execute(
            "INSERT INTO images (id,job_id,path,status,copy_of) VALUES (3,1,'C:/shoot/a copy.CR3','done',1)",
            [],
        )
        .unwrap();
        let insert_detection = "INSERT INTO detections (id,image_id,cls,crop_path,x1,y1,x2,y2,sharpness,panning,number,plate,cull_reason,attributes,burst_pick,region_type,reviewed,read_at,rejected,bystander,stars,group_key,group_size,group_agreement,embedding,rating,rating_verdict,sharp_end,quality,cut_sides,subject_frac,lead_room,framing_score) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)";
        db.execute(
            insert_detection,
            params![
                1_i64,
                1_i64,
                "car",
                "cache/crops/1.jpg",
                0.1_f64,
                0.2_f64,
                0.6_f64,
                0.8_f64,
                Some(0.9_f64),
                0_i64,
                "31",
                "",
                Option::<String>::None,
                r#"{"make":"Porsche"}"#,
                Some(1_i64),
                "vehicle",
                1_i64,
                Some(1700000000.0_f64),
                0_i64,
                0_i64,
                Some(5_i64),
                Some(7_i64),
                Some(3_i64),
                Some(1.0_f64),
                Some(similarity::pack(&[1.0, 0.0, 0.0])),
                Some(4.2_f64),
                Some("sharp"),
                Some("even"),
                Some(0.8_f64),
                Some(0_i64),
                Some(0.2_f64),
                Some(0.1_f64),
                Some(0.7_f64)
            ],
        )
        .unwrap();
        db.execute(
            insert_detection,
            params![
                2_i64,
                1_i64,
                "person",
                "",
                0.0_f64,
                0.0_f64,
                1.0_f64,
                1.0_f64,
                Option::<f64>::None,
                0_i64,
                "",
                "",
                Some("empty box"),
                Some(""),
                Option::<i64>::None,
                "face",
                0_i64,
                Option::<f64>::None,
                0_i64,
                1_i64,
                Option::<i64>::None,
                Some(8_i64),
                Some(2_i64),
                Some(0.95_f64),
                Some(similarity::pack(&[0.0, 1.0])),
                Option::<f64>::None,
                Option::<String>::None,
                Option::<String>::None,
                Option::<f64>::None,
                Option::<i64>::None,
                Option::<f64>::None,
                Option::<f64>::None,
                Option::<f64>::None
            ],
        )
        .unwrap();
        // Its frame is a hidden copy, so it must not reach the payload.
        db.execute(
            "INSERT INTO detections (id,image_id,cls,region_type) VALUES (3,3,'car','vehicle')",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO known_vehicles (plate,make,model,colour,team,race_number,driver,country,embedding) VALUES ('ABC123','Porsche','911','Red','Team X','31','Driver','UK',?)",
            [similarity::pack(&[1.0, 0.0, 0.0])],
        )
        .unwrap();
        db.execute(
            "INSERT INTO known_people (name,country,embedding) VALUES ('Ana','ES',?)",
            [similarity::pack(&[0.0, 1.0])],
        )
        .unwrap();
        (path, db)
    }

    #[test]
    fn the_typed_review_payload_is_the_json_the_frontend_used_to_receive() {
        let (path, db) = fixture();
        let legacy = legacy_review_payload(&db, 1);
        let typed = serde_json::to_value(review_payload_typed(&db, 1).unwrap()).unwrap();
        // JSON equality: object key order is not part of the value, and the
        // frontend parses both the same way.
        assert_eq!(legacy, typed);
        // And the wire function is the typed payload, not a second copy.
        assert_eq!(review_payload(&db, 1).unwrap(), typed);
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_detection_carries_the_known_match_and_never_its_embedding() {
        let (path, db) = fixture();
        let payload = review_payload_typed(&db, 1).unwrap();
        assert_eq!(payload.frames.len(), 2, "the hidden copy stays out");
        assert_eq!(payload.detections.len(), 2);
        let json = serde_json::to_value(&payload).unwrap();
        assert!(
            json["detections"][0].get("embedding").is_none(),
            "the fingerprint never leaves the engine"
        );
        assert_eq!(
            json["detections"][0]["known_match"]["plate"],
            json!("ABC123")
        );
        assert_eq!(
            json["detections"][1]["known_person_match"]["name"],
            json!("Ana")
        );
        drop(db);
        let _ = std::fs::remove_file(path);
    }
}
