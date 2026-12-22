//! The Scan page's live feed: what one pipeline step has produced so far, newest
//! first, read straight from the album's tables.
//!
//! The window polls it about once a second while a scan runs. Every read is a
//! small indexed query capped at [`MAX_ITEMS`] rows, and it only reads what the
//! steps already stored: nothing here is computed, guessed or kept in memory,
//! so a feed is as honest as the columns behind it and survives a restart.

use crate::commands::ScanFeedArgs;
use crate::desktop::{rows, Desktop, Result};
use crate::library::require_job;
use crate::lock;
use conrod_core::moments::{MomentVerdict, MAYBE_FLOOR};
use conrod_core::profile::ShootPreset;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::OnceLock;

/// The most rows one read returns; the page never draws more.
pub const MAX_ITEMS: usize = 60;
const DEFAULT_ITEMS: usize = 48;
/// Readings kept on a moment row: the rest are noise the page has no room for.
const MAX_READINGS: usize = 6;

/// The last path part, whichever slash the album was imported with.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// A fraction of the frame, or `null` when the frame's size is not known.
fn fraction(value: &Value, total: &Value) -> Value {
    match (value.as_f64(), total.as_f64()) {
        (Some(v), Some(t)) if t > 0.0 => json!((v / t).clamp(0.0, 1.0)),
        _ => Value::Null,
    }
}

/// A plain text column, `null` when it is empty.
fn text(value: &Value) -> Value {
    match value.as_str().map(str::trim) {
        Some(s) if !s.is_empty() => json!(s),
        _ => Value::Null,
    }
}

/// `snake_case` as words with a capital, for a tag the vocabularies do not know.
fn humanize(tag: &str) -> String {
    let words = tag.replace(['_', '-'], " ");
    let mut chars = words.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The plain name of a moment tag. Every preset's own wording is the same for a
/// tag, so one table over all of them answers for any album.
fn moment_label(tag: &str) -> String {
    static LABELS: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    let labels = LABELS.get_or_init(|| {
        let mut map = HashMap::new();
        for preset in ShootPreset::ALL {
            for moment in conrod_core::moments::ranking_vocabulary(preset)
                .iter()
                .chain(conrod_core::moments::vocabulary(preset))
            {
                map.entry(moment.key).or_insert(moment.label);
            }
        }
        map
    });
    labels
        .get(tag)
        .copied()
        .or_else(|| conrod_core::vocab_v4::legacy_moment(tag).map(|m| m.label))
        .map(str::to_owned)
        .unwrap_or_else(|| humanize(tag))
}

/// The detection columns every subject feed carries: what it is, where it sits
/// in the frame as fractions, and the two pictures the window can show for it.
const DETECTION_COLUMNS: &str = "d.id, d.image_id, d.cls, d.conf, d.x1, d.y1, d.x2, d.y2, \
     d.crop_path, i.path, i.thumb_path, i.width, i.height";

fn detection_item(row: &Value) -> serde_json::Map<String, Value> {
    let mut item = serde_json::Map::new();
    item.insert("id".into(), row["id"].clone());
    item.insert("imageId".into(), row["image_id"].clone());
    item.insert(
        "file".into(),
        json!(file_name(row["path"].as_str().unwrap_or_default())),
    );
    item.insert("cls".into(), text(&row["cls"]));
    item.insert("conf".into(), row["conf"].clone());
    let (w, h) = (&row["width"], &row["height"]);
    let corners = [
        fraction(&row["x1"], w),
        fraction(&row["y1"], h),
        fraction(&row["x2"], w),
        fraction(&row["y2"], h),
    ];
    item.insert(
        "box".into(),
        if corners.iter().any(Value::is_null) {
            Value::Null
        } else {
            json!(corners)
        },
    );
    item.insert("cropPath".into(), text(&row["crop_path"]));
    item.insert("thumbPath".into(), text(&row["thumb_path"]));
    item
}

/// The list a subject step shows: its own extra columns, an extra `WHERE` and an
/// order. `since` only ever bounds the detection id.
fn detection_feed(
    d: &Desktop,
    job: i64,
    since: i64,
    limit: usize,
    extra_columns: &str,
    filter: &str,
    order: &str,
    decorate: impl Fn(&Value, &mut serde_json::Map<String, Value>),
) -> Result<Vec<Value>> {
    let sql = format!(
        "SELECT {DETECTION_COLUMNS}{extra_columns} FROM detections d \
         JOIN images i ON i.id=d.image_id \
         WHERE i.job_id=?1 AND d.id>?2 {filter} ORDER BY {order} LIMIT ?3"
    );
    let found = rows(&lock(&d.reader), &sql, rusqlite::params![job, since, limit as i64])?;
    Ok(found
        .iter()
        .map(|row| {
            let mut item = detection_item(row);
            decorate(row, &mut item);
            Value::Object(item)
        })
        .collect())
}

fn moment_feed(d: &Desktop, job: i64, since: i64, limit: usize) -> Result<Vec<Value>> {
    let threshold = lock(&d.settings).moments_threshold.clamp(0.5, 1.0);
    let found = rows(
        &lock(&d.reader),
        "SELECT i.id, i.path, i.thumb_path, i.moments FROM images i \
         WHERE i.job_id=?1 AND i.id>?2 AND i.moments IS NOT NULL \
         ORDER BY i.id DESC LIMIT ?3",
        rusqlite::params![job, since, limit as i64],
    )?;
    Ok(found
        .iter()
        .map(|row| {
            let verdict = MomentVerdict::from_json(row["moments"].as_str().unwrap_or_default());
            let mut readings: Vec<_> = verdict
                .readings
                .iter()
                .filter(|reading| reading.p >= MAYBE_FLOOR)
                .collect();
            readings.sort_by(|a, b| b.p.total_cmp(&a.p));
            readings.truncate(MAX_READINGS);
            json!({
                "id": row["id"],
                "imageId": row["id"],
                "file": file_name(row["path"].as_str().unwrap_or_default()),
                "thumbPath": text(&row["thumb_path"]),
                "backend": text(&json!(verdict.backend)),
                "strength": verdict.strength,
                "peak": verdict.peak,
                "readings": readings.iter().map(|reading| json!({
                    "tag": reading.tag,
                    "label": moment_label(&reading.tag),
                    "p": reading.p,
                    "confident": reading.p >= threshold,
                })).collect::<Vec<_>>(),
            })
        })
        .collect())
}

/// What the naming step wrote about one subject, from its `attributes` JSON.
fn vision_fields(row: &Value, item: &mut serde_json::Map<String, Value>) {
    let attributes: Value = row["attributes"]
        .as_str()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or(Value::Null);
    let field = |key: &str| text(&attributes[key]);
    let words = |key: &str| -> Value {
        json!(attributes[key]
            .as_array()
            .map(|list| list
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>())
            .unwrap_or_default())
    };
    let name = [field("make"), field("model")]
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    item.insert("title".into(), if name.is_empty() { Value::Null } else { json!(name) });
    item.insert("colour".into(), field("colour"));
    item.insert("team".into(), field("team"));
    item.insert("description".into(), field("description"));
    item.insert("text".into(), words("text"));
    item.insert("action".into(), words("action"));
    item.insert("number".into(), text(&row["number"]));
    item.insert("plate".into(), text(&row["plate"]));
}

pub fn scan_feed(d: &Desktop, a: &ScanFeedArgs) -> Result<Value> {
    require_job(d, a.job_id)?;
    let job = a.job_id;
    let since = a.since_id.unwrap_or(0).max(0);
    let limit = a.limit.unwrap_or(DEFAULT_ITEMS).clamp(1, MAX_ITEMS);
    let items = match a.kind.as_str() {
        "detect" => detection_feed(d, job, since, limit, "", "", "d.id DESC", |_, _| {})?,
        "sharpness" => detection_feed(
            d,
            job,
            since,
            limit,
            ", d.sharpness, d.sharpness_verdict, d.stars, d.panning",
            "AND d.sharpness_verdict IS NOT NULL",
            "d.id DESC",
            |row, item| {
                item.insert("verdict".into(), text(&row["sharpness_verdict"]));
                item.insert("sharpness".into(), row["sharpness"].clone());
                item.insert("stars".into(), row["stars"].clone());
                item.insert("panning".into(), json!(row["panning"].as_i64() == Some(1)));
            },
        )?,
        // OCR marks a subject in its attributes even when it read nothing, and the
        // naming step's write replaces them with `read_at`, so either says "read".
        "ocr" => detection_feed(
            d,
            job,
            since,
            limit,
            ", d.number, d.number_conf, d.number_source, d.plate, d.plate_conf",
            "AND (d.read_at IS NOT NULL OR instr(COALESCE(d.attributes,''), '\"ocr_read\":true') > 0)",
            "d.id DESC",
            |row, item| {
                item.insert("number".into(), text(&row["number"]));
                item.insert("numberConf".into(), row["number_conf"].clone());
                item.insert("numberSource".into(), text(&row["number_source"]));
                item.insert("plate".into(), text(&row["plate"]));
                item.insert("plateConf".into(), row["plate_conf"].clone());
            },
        )?,
        "vision" => detection_feed(
            d,
            job,
            since,
            limit,
            ", d.attributes, d.number, d.plate, d.read_at",
            "AND d.read_at IS NOT NULL",
            "d.read_at DESC, d.id DESC",
            vision_fields,
        )?,
        "moments" => moment_feed(d, job, since, limit)?,
        other => return Err(format!("scan_feed: no feed for \"{other}\"")),
    };
    let max_id = items.iter().filter_map(|item| item["id"].as_i64()).max();
    Ok(json!({"kind": a.kind, "jobId": job, "items": items, "maxId": max_id}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::Lib;
    use rusqlite::params;

    fn feed(lib: &Lib, args: Value) -> Value {
        let mut all = json!({"jobId": lib.job});
        all.as_object_mut()
            .unwrap()
            .extend(args.as_object().unwrap().clone());
        lib.run("scan_feed", all).unwrap()
    }

    #[test]
    fn detections_come_newest_first_with_fractional_boxes_and_a_since_bound() {
        let lib = Lib::new("feed-detect");
        let frame = lib.frame("a.jpg", None);
        let first = lib.detection(frame, "vehicle", 0.5);
        let second = lib.detection(frame, "person", 0.5);
        lib.sql(
            "UPDATE detections SET crop_path='/tmp/crop-1.jpg' WHERE id=?",
            params![first],
        );
        let out = feed(&lib, json!({"kind": "detect"}));
        let items = out["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["id"], second, "newest first");
        assert_eq!(items[0]["cls"], "person");
        assert_eq!(items[0]["file"], "a.jpg");
        assert!(items[0]["cropPath"].is_null(), "no crop: the window clips the frame");
        assert_eq!(items[1]["cropPath"], "/tmp/crop-1.jpg");
        // The frame is 6000x4000 and the box 1000,1000..3000,2000.
        let boxed: Vec<f64> = items[0]["box"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        assert!((boxed[0] - 1.0 / 6.0).abs() < 1e-9);
        assert!((boxed[1] - 0.25).abs() < 1e-9);
        assert!((boxed[2] - 0.5).abs() < 1e-9);
        assert!((boxed[3] - 0.5).abs() < 1e-9);
        assert_eq!(out["maxId"], second);
        let newer = feed(&lib, json!({"kind": "detect", "sinceId": first}));
        assert_eq!(newer["items"].as_array().unwrap().len(), 1, "only past the id");
        let none = feed(&lib, json!({"kind": "detect", "sinceId": second}));
        assert!(none["items"].as_array().unwrap().is_empty());
        assert!(none["maxId"].is_null());
    }

    #[test]
    fn a_feed_never_leaks_another_album_and_is_capped() {
        let lib = Lib::new("feed-cap");
        let frame = lib.frame("a.jpg", None);
        for _ in 0..70 {
            lib.detection(frame, "vehicle", 0.5);
        }
        let out = feed(&lib, json!({"kind": "detect", "limit": 500}));
        assert_eq!(out["items"].as_array().unwrap().len(), MAX_ITEMS);
        assert!(lib
            .run("scan_feed", json!({"jobId": lib.job + 9, "kind": "detect"}))
            .is_err());
        assert!(lib
            .run("scan_feed", json!({"jobId": lib.job, "kind": "nonsense"}))
            .is_err());
    }

    #[test]
    fn ocr_lists_read_subjects_with_or_without_a_number() {
        let lib = Lib::new("feed-ocr");
        let frame = lib.frame("a.jpg", None);
        let (unread, read_empty, read_number) = (
            lib.detection(frame, "vehicle", 0.5),
            lib.detection(frame, "vehicle", 0.5),
            lib.detection(frame, "vehicle", 0.5),
        );
        lib.sql(
            "UPDATE detections SET attributes='{\"ocr_read\":true}' WHERE id=?",
            params![read_empty],
        );
        lib.sql(
            "UPDATE detections SET number='42',number_source='ocr',number_conf=0.91,read_at=5 WHERE id=?",
            params![read_number],
        );
        let out = feed(&lib, json!({"kind": "ocr"}));
        let items = out["items"].as_array().unwrap();
        assert_eq!(items.len(), 2, "the unread subject is not in the feed");
        assert!(items.iter().all(|item| item["id"] != unread));
        assert_eq!(items[0]["id"], read_number);
        assert_eq!(items[0]["number"], "42");
        assert_eq!(items[0]["numberSource"], "ocr");
        assert!((items[0]["numberConf"].as_f64().unwrap() - 0.91).abs() < 1e-9);
        assert!(items[1]["number"].is_null(), "an empty read says so");
    }

    #[test]
    fn vision_names_subjects_from_their_attributes_newest_read_first() {
        let lib = Lib::new("feed-vision");
        let frame = lib.frame("a.jpg", None);
        let (old, new) = (
            lib.detection(frame, "vehicle", 0.5),
            lib.detection(frame, "vehicle", 0.5),
        );
        lib.sql(
            "UPDATE detections SET read_at=100,attributes='{\"make\":\"Ford\",\"model\":\"Falcon\",\"colour\":\"red\",\"text\":[\"Shell\",\" \"]}' WHERE id=?",
            params![new],
        );
        lib.sql(
            "UPDATE detections SET read_at=50,attributes='{\"description\":\"A rider on a horse\"}' WHERE id=?",
            params![old],
        );
        let out = feed(&lib, json!({"kind": "vision"}));
        let items = out["items"].as_array().unwrap();
        assert_eq!(items[0]["id"], new);
        assert_eq!(items[0]["title"], "Ford Falcon");
        assert_eq!(items[0]["colour"], "red");
        assert_eq!(items[0]["text"], json!(["Shell"]));
        assert!(items[1]["title"].is_null());
        assert_eq!(items[1]["description"], "A rider on a horse");
    }

    #[test]
    fn moments_carry_their_readings_in_plain_words_strongest_first() {
        let lib = Lib::new("feed-moments");
        let (a, b, none) = (
            lib.frame("a.jpg", None),
            lib.frame("b.jpg", None),
            lib.frame("c.jpg", None),
        );
        lib.sql(
            "UPDATE images SET moments=? WHERE id=?",
            params![
                r#"{"backend":"decider","readings":[{"tag":"wheel_lift","p":0.6},{"tag":"airborne","p":0.93},{"tag":"dust","p":0.2}],"strength":0.7}"#,
                a
            ],
        );
        lib.sql(
            "UPDATE images SET moments='{\"backend\":\"vlm\",\"readings\":[]}' WHERE id=?",
            params![b],
        );
        let out = feed(&lib, json!({"kind": "moments"}));
        let items = out["items"].as_array().unwrap();
        assert_eq!(items.len(), 2, "a frame nobody judged is not listed");
        assert!(items.iter().all(|item| item["id"] != none));
        assert_eq!(items[0]["id"], b, "newest frame first");
        assert!(items[0]["readings"].as_array().unwrap().is_empty());
        let readings = items[1]["readings"].as_array().unwrap();
        assert_eq!(readings.len(), 2, "below the maybe floor is dropped");
        assert_eq!(readings[0]["tag"], "airborne");
        assert_eq!(readings[0]["confident"], true);
        assert_eq!(readings[1]["confident"], false);
        assert!(!readings[0]["label"].as_str().unwrap().is_empty());
        assert!((items[1]["strength"].as_f64().unwrap() - 0.7).abs() < 1e-9);
    }

    #[test]
    fn sharpness_lists_only_scored_subjects() {
        let lib = Lib::new("feed-sharp");
        let frame = lib.frame("a.jpg", None);
        let (_plain, scored) = (
            lib.detection(frame, "vehicle", 0.5),
            lib.detection(frame, "vehicle", 0.5),
        );
        lib.sql(
            "UPDATE detections SET sharpness_verdict='soft',stars=2,panning=1 WHERE id=?",
            params![scored],
        );
        let out = feed(&lib, json!({"kind": "sharpness"}));
        let items = out["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["verdict"], "soft");
        assert_eq!(items[0]["panning"], true);
        assert_eq!(items[0]["stars"], 2);
    }
}
