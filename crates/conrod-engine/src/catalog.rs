//! Entry lists and the cross-album vehicle registry.
use crate::desktop::{rows, Desktop, Result};
use crate::err;
use crate::lock;
use conrod_core::{
    mapping::NumberMap,
    registry::{self, Member, Reading, Row},
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::BTreeMap;
fn row(v: &Value) -> Row {
    let text = |k: &str| v[k].as_str().map(str::to_owned);
    Row {
        plate: text("plate").unwrap_or_default(),
        make: text("make"),
        model: text("model"),
        colour: text("colour"),
        body_type: text("body_type"),
        team: text("team"),
        sponsors: text("sponsors"),
        race_number: text("race_number"),
    }
}
fn put(db: &Connection, r: &Row) -> Result<()> {
    db.execute("INSERT INTO known_vehicles(plate,make,model,colour,body_type,team,sponsors,race_number,updated_at) VALUES(?,?,?,?,?,?,?,?,unixepoch('now')) ON CONFLICT(plate) DO UPDATE SET make=excluded.make,model=excluded.model,colour=excluded.colour,body_type=excluded.body_type,team=excluded.team,sponsors=excluded.sponsors,race_number=excluded.race_number,updated_at=excluded.updated_at", params![r.plate,r.make,r.model,r.colour,r.body_type,r.team,r.sponsors,r.race_number]).map_err(err)?;
    Ok(())
}
pub fn export(d: &Desktop) -> Result<Value> {
    Ok(json!(registry::to_csv(
        &rows(
            &lock(&d.reader),
            "SELECT * FROM known_vehicles ORDER BY plate",
            []
        )?
        .iter()
        .map(row)
        .collect::<Vec<_>>()
    )))
}
pub fn import(d: &Desktop, csv: &str) -> Result<Value> {
    let (incoming, skipped) = registry::parse_csv(csv)?;
    let db = lock(&d.db);
    let tx = db.unchecked_transaction().map_err(err)?;
    for r in &incoming {
        let existing = rows(
            &tx,
            "SELECT * FROM known_vehicles WHERE plate=?",
            [&r.plate],
        )?
        .first()
        .map(row);
        put(&tx, &registry::merge_csv_row(r, existing.as_ref()))?;
    }
    tx.commit().map_err(err)?;
    Ok(json!({"written": incoming.len(), "skipped": skipped}))
}
/// The other ways a car's plate has been read, out of lists of them.
pub(crate) fn spellings<'a>(plate: &str, lists: impl IntoIterator<Item = &'a str>) -> String {
    let mut read: std::collections::BTreeSet<String> = lists
        .into_iter()
        .flat_map(|list| list.split(','))
        .map(|spelling| registry::normalise(Some(spelling)))
        .collect();
    read.remove("");
    read.remove(plate);
    read.into_iter().collect::<Vec<_>>().join(", ")
}

/// The entry a reading belongs to when its plate has none of its own: a plate
/// that was merged into another car's does not come back as a car.
fn belongs(known: &[Value]) -> BTreeMap<String, String> {
    let plate = |car: &Value| registry::normalise(car["plate"].as_str());
    let mut belongs = BTreeMap::new();
    for car in known {
        for spelling in car["aliases"].as_str().unwrap_or_default().split(',') {
            belongs
                .entry(registry::normalise(Some(spelling)))
                .or_insert_with(|| plate(car));
        }
    }
    belongs.remove("");
    for car in known {
        belongs.remove(&plate(car));
    }
    belongs
}

pub fn seed(d: &Desktop, job: Option<i64>) -> Result<Value> {
    if let Some(job) = job {
        crate::library::require_job(d, job)?;
    }
    let db = lock(&d.db);
    let tx = db.unchecked_transaction().map_err(err)?;
    let found = rows(&tx, "SELECT d.*,i.job_id FROM detections d JOIN images i ON i.id=d.image_id WHERE (?1 IS NULL OR i.job_id=?1) AND COALESCE(i.copy_of,0)=0 AND d.plate IS NOT NULL AND d.plate!='' AND d.attributes IS NOT NULL ORDER BY d.id", [job])?;
    let mut cars: BTreeMap<(i64, String), Vec<Member>> = BTreeMap::new();
    let mut loose = Vec::new();
    let mut order = Vec::new();
    for v in &found {
        let Some(attrs) = v["attributes"]
            .as_str()
            .and_then(|s| serde_json::from_str::<serde_json::Map<String, Value>>(s).ok())
        else {
            continue;
        };
        let plate = v["plate"].as_str().unwrap_or_default();
        if v["group_key"].is_null() {
            loose.push(Reading::from_parsed(plate, &attrs, v["number"].as_str()));
        } else {
            let key = (
                v["job_id"].as_i64().unwrap_or_default(),
                v["group_key"].to_string(),
            );
            if !cars.contains_key(&key) {
                order.push(key.clone());
            }
            cars.entry(key).or_default().push(Member {
                plate: Some(plate.into()),
                attributes: attrs,
            });
        }
    }
    let mut readings = Vec::new();
    for key in order {
        let members = &cars[&key];
        if let Some(r) = registry::agreed(members) {
            readings.push(r);
        }
    }
    readings.extend(loose);
    let belongs = belongs(&rows(
        &tx,
        "SELECT plate,aliases FROM known_vehicles ORDER BY plate",
        [],
    )?);
    let mut written = 0;
    for r in &readings {
        let read = registry::normalise(Some(&r.plate));
        if read.is_empty() {
            continue;
        }
        let plate = belongs.get(&read).unwrap_or(&read).clone();
        let fresh = Row {
            plate: plate.clone(),
            make: r.make.clone(),
            model: r.model.clone(),
            colour: r.colour.clone(),
            body_type: r.body_type.clone(),
            team: r.team.clone(),
            sponsors: r
                .sponsors
                .as_ref()
                .map(|s| s.join(", "))
                .filter(|s| !s.is_empty()),
            race_number: r.race_number.clone(),
        };
        if [
            &fresh.make,
            &fresh.model,
            &fresh.colour,
            &fresh.body_type,
            &fresh.team,
            &fresh.sponsors,
            &fresh.race_number,
        ]
        .iter()
        .all(|v| v.as_deref().is_none_or(str::is_empty))
        {
            continue;
        }
        let existing = rows(&tx, "SELECT * FROM known_vehicles WHERE plate=?", [&plate])?;
        // Seeding fills blanks; a CSV import deliberately replaces supplied fields.
        let merged = existing.first().map_or_else(
            || fresh.clone(),
            |v| registry::merge_csv_row(&row(v), Some(&fresh)),
        );
        let before = existing.first().and_then(|v| v["aliases"].as_str());
        let aliases = spellings(
            &plate,
            r.aliases
                .iter()
                .map(String::as_str)
                .chain([read.as_str()])
                .chain(before),
        );
        let visual = found.iter().find(|v| {
            let reading = registry::normalise(v["plate"].as_str());
            reading == read
                || r.aliases
                    .iter()
                    .any(|alias| registry::normalise(Some(alias)) == reading)
        });
        let embedding = visual
            .and_then(|v| v["embedding"].as_str())
            .filter(|v| !v.is_empty());
        let visual_attrs = visual
            .and_then(|v| v["attributes"].as_str())
            .and_then(|raw| serde_json::from_str::<serde_json::Map<String, Value>>(raw).ok());
        let driver = visual_attrs
            .as_ref()
            .and_then(|a| a.get("driver"))
            .and_then(Value::as_str);
        let country = visual_attrs
            .as_ref()
            .and_then(|a| a.get("country"))
            .and_then(Value::as_str);
        let enrichment_changed = existing.first().is_none_or(|old| {
            (embedding.is_some() && old["embedding"].as_str() != embedding)
                || (old["driver"].as_str().is_none() && driver.is_some())
                || (old["country"].as_str().is_none() && country.is_some())
        });
        if existing.first().is_some_and(|old| {
            row(old) == merged && old["aliases"].as_str().unwrap_or_default() == aliases
        }) && !enrichment_changed
        {
            continue;
        }
        put(&tx, &merged)?;
        tx.execute(
            "UPDATE known_vehicles SET aliases=?,embedding=COALESCE(?2,embedding),driver=COALESCE(driver,?3),country=COALESCE(country,?4) WHERE plate=?5",
            params![aliases, embedding, driver, country, plate],
        )
        .map_err(err)?;
        written += 1;
    }
    let known: i64 = tx
        .query_row("SELECT count(*) FROM known_vehicles", [], |r| r.get(0))
        .map_err(err)?;
    tx.commit().map_err(err)?;
    Ok(
        json!({"looked_at": found.len(), "cars": readings.len(), "written": written, "known": known}),
    )
}
pub fn entries(d: &Desktop, text: &str) -> Result<Value> {
    // A JSON entry list (bare, or under "entries") is stored as the CSV both
    // readers take: the keyword map and the identify reconcile.
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    let converted;
    let text = if trimmed.starts_with('{') || trimmed.starts_with('[') {
        converted = conrod_core::entrylist::parse_json(trimmed)?.to_csv();
        converted.as_str()
    } else {
        text
    };
    let map = NumberMap::parse(text)?;
    if map.is_empty() {
        return Err("The entry list contains no race numbers".into());
    }
    let dir = d.root.join("entries");
    std::fs::create_dir_all(&dir).map_err(err)?;
    let path = dir.join(format!(
        "entries-{}.csv",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::write(&path, text).map_err(err)?;
    let mut settings = lock(&d.settings);
    settings.extra.insert("map_path".into(), json!(path));
    settings.save(&d.root.join("settings.json")).map_err(err)?;
    Ok(json!({"path": path, "count": map.len()}))
}
/// The entry list the settings point at, read only from this library's own
/// `entries` folder. `map_path` lives in `settings.extra`, which a webview
/// settings save can write, so the stored string is canonicalised and must
/// stay under `root/entries`: `..`, another drive and a UNC path all resolve
/// outside it and are refused rather than read.
fn entry_map_path(root: &std::path::Path, path: &str) -> Result<std::path::PathBuf> {
    let dir = std::fs::canonicalize(root.join("entries"))
        .map_err(|e| format!("the entries folder is missing: {e}"))?;
    let file =
        std::fs::canonicalize(path).map_err(|e| format!("cannot open the entry list: {e}"))?;
    if !file.starts_with(&dir) {
        return Err("the entry list must be inside this library's entries folder".into());
    }
    Ok(file)
}

/// The imported entry list's file, when there is one and it is where the
/// import put it; anything else is no list.
pub fn imported_list(
    root: &std::path::Path,
    settings: &conrod_core::settings::Settings,
) -> Option<std::path::PathBuf> {
    let path = settings
        .extra
        .get("map_path")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())?;
    entry_map_path(root, path).ok()
}

pub fn mapping(
    root: &std::path::Path,
    settings: &conrod_core::settings::Settings,
) -> Result<Option<NumberMap>> {
    let Some(path) = settings
        .extra
        .get("map_path")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };
    let file = entry_map_path(root, path)?;
    Ok(Some(NumberMap::parse(
        &std::fs::read_to_string(file).map_err(err)?,
    )?))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::Lib;
    #[test]
    fn csv_round_trip_and_entries_feed_keywords() {
        let lib = Lib::new("catalog");
        import(lib.d(), "plate,make,model\nABC123,Ford,Falcon\n").unwrap();
        import(lib.d(), "plate,make,team\nABC123,,Test team\n").unwrap();
        let text = export(lib.d()).unwrap();
        assert!(text.as_str().unwrap().contains("Ford,Falcon"));
        let out = entries(lib.d(), "number,driver\n07,Alex\n").unwrap();
        assert_eq!(out["count"], 1);
        let map = mapping(&lib.root, &lock(&lib.d().settings))
            .unwrap()
            .unwrap();
        assert!(map.keywords_for("7", "", None).contains(&"Alex".into()));
        assert!(entries(lib.d(), "driver\nAlex\n").is_err());
    }

    /// The album goes on saying what was read on its photos: one car stays one
    /// all the same.
    #[test]
    fn a_plate_merged_into_another_car_does_not_come_back() {
        let lib = Lib::new("known-merge");
        for (name, plate) in [("a.jpg", "2FK1NH"), ("b.jpg", "2FK1NR")] {
            let subject = lib.detection(lib.frame(name, None), "vehicle", 0.9);
            lib.sql(
                "UPDATE detections SET plate=?,attributes='{\"make\":\"Ford\",\"colour\":\"green\"}' WHERE id=?",
                params![plate, subject],
            );
        }
        let plates = || {
            let all = lib.run("known", json!({})).unwrap();
            let all = all.as_array().unwrap().iter();
            all.map(|car| car["plate"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        seed(lib.d(), None).unwrap();
        assert_eq!(plates(), ["2FK1NH", "2FK1NR"]);

        let merged = json!({ "plate": "2FK1NR", "old_plate": "2FK1NH", "make": "Ford" });
        lib.run("save_known", merged).unwrap();
        assert_eq!(seed(lib.d(), None).unwrap()["written"], 1);
        assert_eq!(plates(), ["2FK1NR"]);
        assert_eq!(
            lib.one::<String>("SELECT aliases FROM known_vehicles", []),
            "2FK1NH"
        );
        // The merge left the colour empty, and the albums know it.
        assert_eq!(
            lib.one::<String>("SELECT colour FROM known_vehicles", []),
            "green"
        );
        assert_eq!(seed(lib.d(), None).unwrap()["written"], 0);
    }

    #[test]
    fn an_imported_json_list_checks_the_album_against_it() {
        let lib = Lib::new("entry-truth");
        let fixture = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/entry_list_small.json"),
        )
        .unwrap();
        let out = entries(lib.d(), &fixture).unwrap();
        assert_eq!(out["count"], 7);
        // Identify reads the imported list through the album's settings.
        let settings = crate::operations::settings(lib.d(), lib.job).unwrap();
        assert!(
            settings.entry_list.ends_with(".csv"),
            "{}",
            settings.entry_list
        );

        let image = lib.frame("a.jpg", Some(1));
        let wrong = lib.detection(image, "vehicle", 0.9);
        let unknown = lib.detection(image, "vehicle", 0.8);
        lib.sql(
            "UPDATE detections SET number='88',attributes=? WHERE id=?",
            rusqlite::params![
                r#"{"race_number":"88","make":"Holden","model":"Commodore","vlm_conf":0.98}"#,
                wrong
            ],
        );
        lib.sql(
            "UPDATE detections SET number='021',attributes=? WHERE id=?",
            rusqlite::params![
                r#"{"race_number":"021","make":"Ford","model":"Falcon","vlm_conf":0.98}"#,
                unknown
            ],
        );
        let review = lib.run("review", json!({"jobId": lib.job})).unwrap();
        let attrs = |id: i64| -> Value {
            let d = review["detections"]
                .as_array()
                .unwrap()
                .iter()
                .find(|d| d["id"].as_i64() == Some(id))
                .unwrap();
            serde_json::from_str(d["attributes"].as_str().unwrap()).unwrap()
        };
        let a = attrs(wrong);
        assert_eq!(a["make"], "Ford");
        assert_eq!(a["model"], "Mustang S650");
        assert_eq!(a["read_make"], "Holden");
        assert_eq!(a["entry"], "confirmed");
        assert_eq!(a["vlm_conf"], 0.5);
        let b = attrs(unknown);
        assert_eq!(b["entry"], "not_listed");
        assert_eq!(b["make"], "Ford");
        assert_eq!(b["vlm_conf"], 0.5);

        // A make typed by hand stays, even against the list.
        let out = lib
            .run(
                "edit_detection",
                json!({"detectionId": wrong, "make": "Holden"}),
            )
            .unwrap();
        assert_eq!(out["attributes"]["make"], "Holden");
        assert_eq!(out["attributes"]["model"], "Mustang S650");
        assert_eq!(out["attributes"]["hand"], json!(["make"]));
    }

    #[test]
    fn the_entry_list_is_read_only_from_the_entries_folder() {
        let lib = Lib::new("map-path");
        entries(lib.d(), "number,driver\n07,Alex\n").unwrap();
        assert!(
            mapping(&lib.root, &lock(&lib.d().settings))
                .unwrap()
                .is_some(),
            "the album's own list is read"
        );

        let outside = lib.root.join("outside.csv");
        std::fs::write(&outside, "number,driver\n07,Alex\n").unwrap();
        let mut settings = lock(&lib.d().settings).clone();
        settings.extra.insert("map_path".into(), json!(outside));
        let err = mapping(&lib.root, &settings).expect_err("outside the folder");
        assert!(err.contains("inside this library"), "{err}");

        // `..` resolves back out of the folder even when it starts inside it.
        let escaped = lib.root.join("entries").join("..").join("outside.csv");
        settings.extra.insert("map_path".into(), json!(escaped));
        assert!(
            mapping(&lib.root, &settings).is_err(),
            "a .. walk is refused"
        );
    }
}

#[cfg(test)]
mod integration_tests {
    use super::*;
    use crate::testkit::Lib;
    #[test]
    fn seeding_is_idempotent_and_preserves_a_manual_identity() {
        let lib = Lib::new("seed");
        let frame = lib.frame("1.jpg", Some(1));
        let det = lib.detection(frame, "vehicle", 0.9);
        lib.sql(
            "UPDATE detections SET plate='ABC123',attributes=? WHERE id=?",
            params![json!({"make":"Ford","model":"Falcon"}).to_string(), det],
        );
        assert_eq!(seed(lib.d(), Some(lib.job)).unwrap()["written"], 1);
        assert_eq!(seed(lib.d(), Some(lib.job)).unwrap()["written"], 0);
        import(lib.d(), "plate,model\nABC123,Mustang\n").unwrap();
        seed(lib.d(), Some(lib.job)).unwrap();
        assert!(export(lib.d())
            .unwrap()
            .as_str()
            .unwrap()
            .contains("Mustang"));
    }
    #[test]
    fn index_respects_subfolders_and_write_dry_run_touches_no_photos() {
        let lib = Lib::new("index");
        let photos = lib.root.join("photos");
        std::fs::create_dir_all(photos.join("nested")).unwrap();
        std::fs::write(photos.join("a.jpg"), b"test original").unwrap();
        std::fs::write(photos.join("nested/b.jpg"), b"another original").unwrap();
        let out = lib
            .run(
                "scan",
                json!({"root": photos, "stage":"index", "recursive":false}),
            )
            .unwrap();
        let job = out["jobId"].as_i64().unwrap();
        assert_eq!(
            lib.one::<i64>("SELECT count(*) FROM images WHERE job_id=?", [job]),
            1
        );
        assert!(!lib.d().scanning());
        lib.sql(
            "UPDATE images SET status='done',rating=0.9 WHERE job_id=?",
            [job],
        );
        lib.run("write", json!({"jobId":job,"dryRun":true}))
            .unwrap();
        lib.wait_idle();
        assert_eq!(
            lib.one::<i64>(
                "SELECT count(*) FROM images WHERE written_at IS NOT NULL",
                []
            ),
            0
        );
        assert_eq!(
            std::fs::read(photos.join("a.jpg")).unwrap(),
            b"test original"
        );
        assert!(!photos.join("a.xmp").exists());
        assert_eq!(lib.task("Writing metadata")["state"], "done");
    }
}
