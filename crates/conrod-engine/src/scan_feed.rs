//! The Scan page's wall: the photos, numbers, moments and names a run has
//! produced, in the order they were finished.
//!
//! The run notes what it finished in [`crate::worklog`]; this reads the rest of
//! each result from the album's tables. The window asks for what came after the
//! last number it saw, so a slow worker's result is never missed and nothing is
//! sent twice. With no notes for an album (Conrod was restarted) the newest rows
//! of its tables stand in.

use crate::commands::ScanFeedArgs;
use crate::desktop::{rows, Desktop, Result};
use crate::library::require_job;
use crate::lock;
use crate::worklog::{Entry, Kind};
use conrod_core::moments::MomentVerdict;
use conrod_core::profile::ShootPreset;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::OnceLock;

/// The most results one read returns: more than any window has room for.
pub const MAX_ITEMS: usize = 60;
/// Subjects a photo carries: the page shows its largest ones.
const MAX_SUBJECTS: usize = 4;
/// Readings a judged photo carries, and what is not worth a line at all.
const MAX_READINGS: usize = 3;
const READING_FLOOR: f64 = 0.05;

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

/// The columns every result starts from: its photo.
const PHOTO: &str = "i.id AS image_id, i.path, i.thumb_path, i.width, i.height";
/// A subject and the box it sits in.
const SUBJECT: &str =
    "d.id, d.cls, d.conf, d.x1, d.y1, d.x2, d.y2, COALESCE(d.region_type,'vehicle') AS region";
/// Whole subjects only: a face or an eye is a part of one.
const WHOLE: &str = "COALESCE(d.region_type,'vehicle') IN ('vehicle','person')";

fn photo_item(row: &Value) -> Map<String, Value> {
    let mut item = Map::new();
    item.insert("imageId".into(), row["image_id"].clone());
    item.insert(
        "file".into(),
        json!(file_name(row["path"].as_str().unwrap_or_default())),
    );
    item.insert("thumbPath".into(), text(&row["thumb_path"]));
    item
}

/// A subject's box as fractions of the frame, or `null` when either is unknown.
fn corners(row: &Value) -> Value {
    let (w, h) = (&row["width"], &row["height"]);
    let corners = [
        fraction(&row["x1"], w),
        fraction(&row["y1"], h),
        fraction(&row["x2"], w),
        fraction(&row["y2"], h),
    ];
    if corners.iter().any(Value::is_null) {
        Value::Null
    } else {
        json!(corners)
    }
}

/// `1,2,3` for an `IN (...)`: these are the engine's own row ids.
fn list(ids: &[i64]) -> String {
    ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
}

/// The subjects of these photos, each photo's vehicles before its people and
/// the largest first: the order the page shows them in.
fn subjects(d: &Desktop, photos: &str) -> Result<HashMap<i64, Vec<Value>>> {
    let found = rows(
        &lock(&d.reader),
        &format!(
            "SELECT i.id AS image_id, i.width, i.height, {SUBJECT} FROM detections d \
             JOIN images i ON i.id=d.image_id \
             WHERE i.id IN ({photos}) AND {WHOLE} AND COALESCE(d.bystander,0)=0 \
             ORDER BY i.id, region='person', (d.x2-d.x1)*(d.y2-d.y1) DESC"
        ),
        [],
    )?;
    let mut out: HashMap<i64, Vec<Value>> = HashMap::new();
    for row in found {
        let of = out
            .entry(row["image_id"].as_i64().unwrap_or_default())
            .or_default();
        if of.len() < MAX_SUBJECTS {
            of.push(json!({
                "id": row["id"],
                "cls": text(&row["cls"]),
                "person": row["region"] == "person",
                "conf": row["conf"],
                "box": corners(&row),
            }));
        }
    }
    Ok(out)
}

fn photos(d: &Desktop, ids: &str) -> Result<HashMap<i64, Map<String, Value>>> {
    let (sharp_at, blurred_below) = {
        let settings = lock(&d.settings);
        (settings.sharp_at, settings.blurred_below)
    };
    let mut subjects = subjects(d, ids)?;
    let found = rows(
        &lock(&d.reader),
        &format!(
            "SELECT {PHOTO}, i.rating, \
             COALESCE(i.stars,(SELECT MAX(d.stars) FROM detections d WHERE d.image_id=i.id)) AS stars, \
             (SELECT MAX(COALESCE(d.panning,0)) FROM detections d WHERE d.image_id=i.id) AS panning \
             FROM images i WHERE i.id IN ({ids})"
        ),
        [],
    )?;
    Ok(found
        .iter()
        .map(|row| {
            let id = row["image_id"].as_i64().unwrap_or_default();
            let mut item = photo_item(row);
            item.insert("stars".into(), row["stars"].clone());
            item.insert(
                "verdict".into(),
                row["rating"].as_f64().map_or(Value::Null, |rating| {
                    json!(conrod_vision::sharpness::verdict_for(
                        rating,
                        sharp_at,
                        blurred_below
                    ))
                }),
            );
            item.insert("panning".into(), json!(row["panning"].as_i64() == Some(1)));
            item.insert(
                "subjects".into(),
                json!(subjects.remove(&id).unwrap_or_default()),
            );
            (id, item)
        })
        .collect())
}

fn angles(d: &Desktop, job: i64, ids: &str) -> Result<HashMap<i64, Map<String, Value>>> {
    let settings =
        crate::operations::settings(d, job).unwrap_or_else(|_| lock(&d.settings).clone());
    let drive_side = settings.dealer_drive_side().to_string();
    let (sharp_at, blurred_below) = (settings.sharp_at, settings.blurred_below);
    let album_plate = d
        .dealer_car_info(job)
        .ok()
        .map(|info| info.plate)
        .filter(|plate| !plate.trim().is_empty());
    let found = rows(
        &lock(&d.reader),
        &format!(
            "SELECT {PHOTO}, i.rating, \
             COALESCE(i.stars,(SELECT MAX(d.stars) FROM detections d WHERE d.image_id=i.id)) AS stars, \
             i.dealer_tag FROM images i WHERE i.id IN ({ids})"
        ),
        [],
    )?;
    Ok(found
        .iter()
        .filter_map(|row| {
            let id = row["image_id"].as_i64().unwrap_or_default();
            let tag = conrod_core::dealer::DealerTag::from_json(row["dealer_tag"].as_str())?;
            let mut item = photo_item(row);
            item.insert("stars".into(), row["stars"].clone());
            item.insert(
                "verdict".into(),
                row["rating"].as_f64().map_or(Value::Null, |rating| {
                    json!(conrod_vision::sharpness::verdict_for(
                        rating,
                        sharp_at,
                        blurred_below
                    ))
                }),
            );
            item.insert("tag".into(), json!(tag.tag));
            item.insert(
                "label".into(),
                json!(conrod_core::dealer::tag_label(&tag.tag)),
            );
            item.insert("title".into(), json!(tag.display_title(&drive_side)));
            item.insert("side".into(), json!(tag.side));
            item.insert("sideRole".into(), json!(tag.side_role(&drive_side)));
            item.insert("prob".into(), json!(tag.prob));
            item.insert("band".into(), json!(tag.raw_band()));
            item.insert("state".into(), json!(tag.state_label()));
            item.insert("confirmed".into(), json!(tag.confirmed));
            item.insert("plateVisible".into(), json!(tag.flags.plate_visible));
            item.insert("reflection".into(), json!(tag.flags.reflection));
            item.insert("people".into(), json!(tag.flags.people));
            item.insert(
                "plate".into(),
                if tag.flags.plate_visible {
                    album_plate.as_deref().map_or(Value::Null, |p| json!(p))
                } else {
                    Value::Null
                },
            );
            Some((id, item))
        })
        .collect())
}

/// A read subject: whose number and plate were looked for, or who was named.
fn read_subjects(
    d: &Desktop,
    ids: &str,
    describe: impl Fn(&Value, &mut Map<String, Value>),
) -> Result<HashMap<i64, Map<String, Value>>> {
    let found = rows(
        &lock(&d.reader),
        &format!(
            "SELECT {PHOTO}, {SUBJECT}, d.number, d.number_conf, d.plate, d.plate_conf, \
             d.attributes, d.colour_hex FROM detections d JOIN images i ON i.id=d.image_id \
             WHERE d.id IN ({ids})"
        ),
        [],
    )?;
    Ok(found
        .iter()
        .map(|row| {
            let id = row["id"].as_i64().unwrap_or_default();
            let mut item = photo_item(row);
            item.insert("id".into(), json!(id));
            item.insert("cls".into(), text(&row["cls"]));
            item.insert("person".into(), json!(row["region"] == "person"));
            item.insert("box".into(), corners(row));
            // The close-up the readers looked at, once one of them has saved it.
            let crop = d.root.join(format!("cache/native/crop-{id}.jpg"));
            item.insert(
                "cropPath".into(),
                if crop.is_file() {
                    json!(crop.to_string_lossy())
                } else {
                    Value::Null
                },
            );
            item.insert("number".into(), text(&row["number"]));
            item.insert("plate".into(), text(&row["plate"]));
            describe(row, &mut item);
            (id, item)
        })
        .collect())
}

fn number_fields(row: &Value, item: &mut Map<String, Value>) {
    item.insert("numberConf".into(), row["number_conf"].clone());
    item.insert("plateConf".into(), row["plate_conf"].clone());
}

/// What the naming step wrote about one subject, from its `attributes` JSON.
fn name_fields(row: &Value, item: &mut Map<String, Value>) {
    let attributes: Value = row["attributes"]
        .as_str()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or(Value::Null);
    let field = |key: &str| text(&attributes[key]);
    let name = [field("make"), field("model")]
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    item.insert(
        "title".into(),
        if name.is_empty() {
            Value::Null
        } else {
            json!(name)
        },
    );
    for key in ["colour", "team", "entry", "description"] {
        item.insert(key.into(), field(key));
    }
    item.insert("colourHex".into(), text(&row["colour_hex"]));
}

fn moments(d: &Desktop, ids: &str) -> Result<HashMap<i64, Map<String, Value>>> {
    let mut subjects = subjects(d, ids)?;
    let found = rows(
        &lock(&d.reader),
        &format!("SELECT {PHOTO}, i.moments FROM images i WHERE i.id IN ({ids})"),
        [],
    )?;
    Ok(found
        .iter()
        .map(|row| {
            let id = row["image_id"].as_i64().unwrap_or_default();
            let mut readings = row["moments"]
                .as_str()
                .map(MomentVerdict::from_json)
                .unwrap_or_default()
                .readings;
            readings.retain(|reading| reading.p >= READING_FLOOR);
            readings.sort_by(|a, b| b.p.total_cmp(&a.p));
            readings.truncate(MAX_READINGS);
            let mut item = photo_item(row);
            item.insert(
                "readings".into(),
                json!(readings
                    .iter()
                    .map(|reading| json!({
                        "tag": reading.tag,
                        "label": moment_label(&reading.tag),
                        "p": reading.p,
                    }))
                    .collect::<Vec<_>>()),
            );
            item.insert(
                "subjects".into(),
                json!(subjects.remove(&id).unwrap_or_default()),
            );
            (id, item)
        })
        .collect())
}

/// The newest rows of an album nobody took notes on, oldest first, numbered
/// below every number a run hands out.
fn earlier(d: &Desktop, job: i64, kinds: &[Kind], limit: usize) -> Result<Vec<Entry>> {
    let mut found = Vec::new();
    for kind in kinds {
        let sql = match kind {
            Kind::Photo => {
                "SELECT i.id FROM images i WHERE i.job_id=? AND i.status='done' \
                 AND COALESCE(i.copy_of,0)=0 ORDER BY i.id DESC LIMIT ?"
            }
            // OCR marks a subject in its attributes even when it read nothing, and
            // the naming step's write replaces them with `read_at`.
            Kind::Number => {
                "SELECT d.id FROM detections d JOIN images i ON i.id=d.image_id WHERE i.job_id=? \
                 AND (d.number IS NOT NULL OR d.plate IS NOT NULL \
                 OR instr(COALESCE(d.attributes,''), '\"ocr_read\":true') > 0) \
                 ORDER BY d.id DESC LIMIT ?"
            }
            Kind::Moment => {
                "SELECT i.id FROM images i WHERE i.job_id=? AND i.moments IS NOT NULL \
                 ORDER BY i.id DESC LIMIT ?"
            }
            Kind::Name => {
                "SELECT d.id FROM detections d JOIN images i ON i.id=d.image_id WHERE i.job_id=? \
                 AND d.read_at IS NOT NULL AND d.crop_path IS NOT NULL \
                 ORDER BY d.read_at DESC, d.id DESC LIMIT ?"
            }
            Kind::Angle => {
                "SELECT i.id FROM images i WHERE i.job_id=? \
                 AND i.dealer_tag IS NOT NULL AND TRIM(i.dealer_tag)<>'' \
                 AND COALESCE(i.copy_of,0)=0 ORDER BY i.id DESC LIMIT ?"
            }
        };
        let newest = rows(&lock(&d.reader), sql, rusqlite::params![job, limit as i64])?;
        found.extend(
            newest
                .iter()
                .rev()
                .filter_map(|row| row["id"].as_i64())
                .map(|id| (*kind, id)),
        );
    }
    let skip = found.len().saturating_sub(limit);
    Ok(found
        .into_iter()
        .skip(skip)
        .enumerate()
        .map(|(at, (kind, id))| Entry {
            seq: at as u64 + 1,
            kind,
            id,
            note: Value::Null,
        })
        .collect())
}

pub fn scan_feed(d: &Desktop, a: &ScanFeedArgs) -> Result<Value> {
    require_job(d, a.job_id)?;
    let limit = a.limit.unwrap_or(MAX_ITEMS).clamp(1, MAX_ITEMS);
    let mut kinds = Vec::new();
    for word in &a.kinds {
        let kind = Kind::ALL
            .into_iter()
            .find(|kind| kind.word() == word)
            .ok_or_else(|| format!("scan_feed: there is no \"{word}\" to follow"))?;
        kinds.push(kind);
    }
    if kinds.is_empty() {
        kinds = Kind::ALL.to_vec();
    }
    let (mut entries, noted) = {
        let log = lock(&d.worklog);
        (
            log.after(a.job_id, &kinds, a.after, limit),
            log.has(a.job_id, &kinds),
        )
    };
    if a.after == 0 && a.earlier && !noted {
        entries = earlier(d, a.job_id, &kinds, limit)?;
    }
    let mut found: HashMap<(Kind, i64), Map<String, Value>> = HashMap::new();
    for kind in Kind::ALL {
        let ids: Vec<i64> = entries
            .iter()
            .filter(|entry| entry.kind == kind)
            .map(|entry| entry.id)
            .collect();
        if ids.is_empty() {
            continue;
        }
        let ids = list(&ids);
        let items = match kind {
            Kind::Photo => photos(d, &ids)?,
            Kind::Number => read_subjects(d, &ids, number_fields)?,
            Kind::Moment => moments(d, &ids)?,
            Kind::Name => read_subjects(d, &ids, name_fields)?,
            Kind::Angle => angles(d, a.job_id, &ids)?,
        };
        found.extend(items.into_iter().map(|(id, item)| ((kind, id), item)));
    }
    // A result whose row is gone (the photo was detected again) is left out.
    let items: Vec<Value> = entries
        .iter()
        .filter_map(|entry| {
            let mut item = found.remove(&(entry.kind, entry.id))?;
            item.insert("seq".into(), json!(entry.seq));
            item.insert("kind".into(), json!(entry.kind.word()));
            if let Some(note) = entry.note.as_object() {
                item.extend(note.iter().map(|(key, value)| (key.clone(), value.clone())));
            }
            Some(Value::Object(item))
        })
        .collect();
    let last = entries.last().map_or(a.after, |entry| entry.seq);
    Ok(json!({"jobId": a.job_id, "items": items, "last": last}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::Lib;
    use crate::worklog::FIRST;
    use rusqlite::params;

    fn feed(lib: &Lib, args: Value) -> Value {
        let mut all = json!({"jobId": lib.job});
        all.as_object_mut()
            .unwrap()
            .extend(args.as_object().unwrap().clone());
        lib.run("scan_feed", all).unwrap()
    }

    fn note(lib: &Lib, kind: Kind, id: i64) {
        lib.d().finished(lib.job, kind, id, Value::Null);
    }

    fn items(out: &Value) -> &Vec<Value> {
        out["items"].as_array().unwrap()
    }

    #[test]
    fn a_photo_carries_what_the_run_knows_and_its_subjects_cars_first() {
        let lib = Lib::new("feed-photo");
        let frame = lib.frame("a.jpg", None);
        let person = lib.detection(frame, "person", 0.5);
        let car = lib.detection(frame, "vehicle", 0.5);
        let away = lib.detection(frame, "vehicle", 0.5);
        lib.sql(
            "UPDATE detections SET bystander=1 WHERE id=?",
            params![away],
        );
        lib.d().finished(
            lib.job,
            Kind::Photo,
            frame,
            json!({"stars": 4, "verdict": "sharp", "panning": true}),
        );
        let out = feed(&lib, json!({}));
        let photo = &items(&out)[0];
        assert_eq!(
            (&photo["kind"], &photo["file"]),
            (&json!("photo"), &json!("a.jpg"))
        );
        // The tables have no stars until the scan is over; the run does.
        assert_eq!(
            (&photo["stars"], &photo["verdict"]),
            (&json!(4), &json!("sharp"))
        );
        assert_eq!(photo["panning"], true);
        let subjects = photo["subjects"].as_array().unwrap();
        assert_eq!(subjects.len(), 2, "a bystander is not a subject");
        assert_eq!(subjects[0]["id"], car);
        assert_eq!(
            (&subjects[1]["id"], &subjects[1]["person"]),
            (&json!(person), &json!(true))
        );
        // The frame is 6000x4000 and the box 1000,1000..3000,2000.
        let boxed: Vec<f64> = subjects[0]["box"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        for (got, want) in boxed.iter().zip([1.0 / 6.0, 0.25, 0.5, 0.5]) {
            assert!((got - want).abs() < 1e-9, "{boxed:?}");
        }
    }

    #[test]
    fn results_come_once_and_in_the_order_they_were_finished() {
        let lib = Lib::new("feed-order");
        let frames: Vec<i64> = ["a.jpg", "b.jpg", "c.jpg"]
            .iter()
            .map(|name| lib.frame(name, None))
            .collect();
        for at in [2, 0] {
            note(&lib, Kind::Photo, frames[at]);
        }
        let first = feed(&lib, json!({}));
        let files: Vec<&str> = items(&first)
            .iter()
            .map(|item| item["file"].as_str().unwrap())
            .collect();
        assert_eq!(files, ["c.jpg", "a.jpg"]);
        let last = first["last"].as_u64().unwrap();
        assert!(last >= FIRST);
        let none = feed(&lib, json!({"after": last}));
        assert!(items(&none).is_empty());
        assert_eq!(none["last"], last, "nothing new: the place is kept");
        // The slow worker's photo has a lower id than one already shown.
        note(&lib, Kind::Photo, frames[1]);
        let next = feed(&lib, json!({"after": last}));
        assert_eq!(items(&next)[0]["file"], "b.jpg");
    }

    #[test]
    fn the_wall_can_follow_one_kind_and_never_another_album() {
        let lib = Lib::new("feed-kinds");
        let frame = lib.frame("a.jpg", None);
        let car = lib.detection(frame, "vehicle", 0.5);
        note(&lib, Kind::Photo, frame);
        note(&lib, Kind::Number, car);
        assert_eq!(items(&feed(&lib, json!({}))).len(), 2);
        let numbers = feed(&lib, json!({"kinds": ["number"]}));
        assert_eq!(items(&numbers).len(), 1);
        assert_eq!(items(&numbers)[0]["id"], car);
        assert!(lib
            .run(
                "scan_feed",
                json!({"jobId": lib.job, "kinds": ["nonsense"]})
            )
            .is_err());
        assert!(lib.run("scan_feed", json!({"jobId": lib.job + 9})).is_err());
    }

    #[test]
    fn a_number_says_how_sure_it_is_and_an_empty_read_says_so() {
        let lib = Lib::new("feed-number");
        let frame = lib.frame("a.jpg", None);
        let (empty, read) = (
            lib.detection(frame, "vehicle", 0.5),
            lib.detection(frame, "vehicle", 0.5),
        );
        lib.sql(
            "UPDATE detections SET number='42',number_conf=0.91,plate=' ' WHERE id=?",
            params![read],
        );
        note(&lib, Kind::Number, empty);
        note(&lib, Kind::Number, read);
        let out = feed(&lib, json!({"kinds": ["number"]}));
        assert!(items(&out)[0]["number"].is_null());
        let number = &items(&out)[1];
        assert_eq!(number["number"], "42");
        assert!((number["numberConf"].as_f64().unwrap() - 0.91).abs() < 1e-9);
        assert!(number["plate"].is_null());
        assert!(
            number["cropPath"].is_null(),
            "no close-up yet: the page clips the frame"
        );
        let crop = lib.root.join(format!("cache/native/crop-{read}.jpg"));
        std::fs::create_dir_all(crop.parent().unwrap()).unwrap();
        std::fs::write(&crop, b"jpeg").unwrap();
        let out = feed(&lib, json!({"kinds": ["number"]}));
        assert_eq!(items(&out)[1]["cropPath"], json!(crop.to_string_lossy()));
    }

    #[test]
    fn a_name_comes_from_the_subjects_attributes() {
        let lib = Lib::new("feed-name");
        let frame = lib.frame("a.jpg", None);
        let (car, horse) = (
            lib.detection(frame, "vehicle", 0.5),
            lib.detection(frame, "vehicle", 0.5),
        );
        lib.sql(
            "UPDATE detections SET colour_hex='#aa0000',attributes='{\"make\":\"Ford\",\"model\":\"Falcon\",\"colour\":\"red\",\"team\":\" \"}' WHERE id=?",
            params![car],
        );
        lib.sql(
            "UPDATE detections SET attributes='{\"description\":\"A rider on a horse\"}' WHERE id=?",
            params![horse],
        );
        note(&lib, Kind::Name, car);
        note(&lib, Kind::Name, horse);
        let out = feed(&lib, json!({}));
        let named = &items(&out)[0];
        assert_eq!(named["title"], "Ford Falcon");
        assert_eq!(
            (&named["colour"], &named["colourHex"]),
            (&json!("red"), &json!("#aa0000"))
        );
        assert!(named["team"].is_null());
        assert!(items(&out)[1]["title"].is_null());
        assert_eq!(items(&out)[1]["description"], "A rider on a horse");
    }

    #[test]
    fn a_judged_photo_carries_its_three_strongest_readings_in_plain_words() {
        let lib = Lib::new("feed-moment");
        let (a, b) = (lib.frame("a.jpg", None), lib.frame("b.jpg", None));
        lib.sql(
            "UPDATE images SET moments=? WHERE id=?",
            params![
                r#"{"backend":"decider","readings":[{"tag":"wheel_lift","p":0.3},{"tag":"airborne","p":0.93},{"tag":"dust","p":0.2},{"tag":"smoke","p":0.1},{"tag":"flames","p":0.01}],"strength":0.7}"#,
                a
            ],
        );
        lib.sql(
            "UPDATE images SET moments='{\"backend\":\"vlm\",\"readings\":[]}' WHERE id=?",
            params![b],
        );
        note(&lib, Kind::Moment, a);
        note(&lib, Kind::Moment, b);
        let out = feed(&lib, json!({}));
        let readings = items(&out)[0]["readings"].as_array().unwrap();
        let tags: Vec<&str> = readings
            .iter()
            .map(|r| r["tag"].as_str().unwrap())
            .collect();
        assert_eq!(tags, ["airborne", "wheel_lift", "dust"]);
        assert!(!readings[0]["label"].as_str().unwrap().is_empty());
        assert!(items(&out)[1]["readings"].as_array().unwrap().is_empty());
    }

    #[test]
    fn an_album_without_notes_shows_what_its_tables_have() {
        let lib = Lib::new("feed-earlier");
        let (a, b) = (lib.frame("a.jpg", None), lib.frame("b.jpg", None));
        let car = lib.detection(b, "vehicle", 0.5);
        lib.sql("UPDATE detections SET number='7' WHERE id=?", params![car]);
        let out = feed(&lib, json!({}));
        let files: Vec<&Value> = items(&out).iter().map(|item| &item["file"]).collect();
        assert_eq!(files, ["a.jpg", "b.jpg", "b.jpg"]);
        assert_eq!(items(&out)[2]["kind"], "number");
        assert!(out["last"].as_u64().unwrap() < FIRST);
        // A rescan starts from an empty wall: what is there is what it replaces.
        assert!(items(&feed(&lib, json!({"earlier": false}))).is_empty());
        // The run's own results come after them, whatever their ids.
        note(&lib, Kind::Photo, a);
        let next = feed(&lib, json!({"after": out["last"]}));
        assert_eq!(items(&next).len(), 1);
        assert_eq!(items(&next)[0]["file"], "a.jpg");
    }

    #[test]
    fn an_angle_card_carries_formatted_title_side_role_confidence_and_plate() {
        let lib = Lib::new("feed-angle");
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {"scan_profile": "auto-dealer", "dealer_drive_side": "rhd"}}),
        )
        .unwrap();
        let frame = lib.frame("front34.jpg", None);
        let tag = json!({
            "tag": "ext_front34",
            "prob": 0.92,
            "side": "R",
            "side_prob": 0.95,
            "flags": {"plate_visible": true, "reflection": false, "people": false},
            "top3": [{"tag": "ext_front34", "prob": 0.92}],
            "confirmed": false
        });
        lib.sql(
            "UPDATE images SET rating=0.91, dealer_tag=? WHERE id=?",
            params![tag.to_string(), frame],
        );
        lib.d().finished(
            lib.job,
            Kind::Angle,
            frame,
            json!({"stars": 4, "verdict": "sharp", "plate": "ABC123"}),
        );
        let out = feed(&lib, json!({"kinds": ["angle"]}));
        let card = &items(&out)[0];
        assert_eq!(card["kind"], "angle");
        assert_eq!(card["file"], "front34.jpg");
        assert_eq!(card["tag"], "ext_front34");
        assert_eq!(card["label"], "Front 3/4");
        assert_eq!(card["title"], "Front 3/4 · Driver");
        assert_eq!(card["side"], "R");
        assert_eq!(card["sideRole"], "Driver");
        assert_eq!(card["plateVisible"], true);
        assert_eq!(card["plate"], "ABC123");
        assert_eq!(card["stars"], 4);
        assert_eq!(card["verdict"], "sharp");
        assert!((card["prob"].as_f64().unwrap() - 0.92).abs() < 1e-5);
    }
}
