//! Bringing stars, flags, and colour labels in from Lightroom Classic,
//! Greycard, or darktable with a safe merge into Conrod's own marks.
//!
//! Incoming marks always land in `images.catalog_rating`, `catalog_pick`,
//! `catalog_label` and `catalog_at` ("second opinion"). Undecided frames in
//! Conrod receive the imported mark cleanly. Frames where the photographer
//! already set a star, pick, or reject mark in Conrod are never overwritten
//! when `overwrite == false`; instead they are counted in `conflicts` so the
//! UI can ask before re-running with `overwrite == true`.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use rusqlite::params;
use serde_json::{json, Value};

use crate::commands::{ApplyCatalogMarksArgs, ImportMarksArgs};
use crate::desktop::{rows, Desktop, Result};
use crate::lightroom::{
    album_frames, album_roots, apply_flag, catalog_match, match_frame, FrameMatch, COLORS,
};
use crate::{err, lock, now};

#[derive(Default)]
struct ImportStats {
    matched: i64,
    unmatched: i64,
    missing: i64,
    skipped: i64,
    failed: i64,
    left: i64,
    percent: Value,
    matched_ids: Vec<i64>,
}

#[derive(Default)]
struct MergeStats {
    applied: i64,
    conflicts: i64,
    skipped: i64,
}

fn import_greycard(d: &Desktop, job: i64, explicit_path: Option<&str>) -> Result<ImportStats> {
    let db_path = match explicit_path.map(str::trim).filter(|p| !p.is_empty()) {
        Some(path) => std::path::PathBuf::from(path),
        None => crate::greycard::default_library_db()
            .ok_or_else(|| "Greycard's library was not found on this computer.".to_string())?,
    };
    let marks = crate::greycard::marks_in_library(&db_path)?;
    let frames = album_frames(d, job)?;
    let roots = album_roots(d, job);
    let db = lock(&d.db);
    let tx = db.unchecked_transaction().map_err(err)?;
    let at = now();
    let mut stats = ImportStats::default();
    for mark in marks {
        match match_frame(&frames, &mark.path, None, &roots) {
            FrameMatch::One(image) => {
                apply_flag(
                    &tx,
                    image,
                    mark.rating,
                    mark.pick,
                    mark.label.as_deref(),
                    at,
                )?;
                stats.matched += 1;
                stats.matched_ids.push(image);
            }
            FrameMatch::Ambiguous | FrameMatch::None => stats.unmatched += 1,
        }
    }
    tx.commit().map_err(err)?;
    Ok(stats)
}

fn import_darktable(d: &Desktop, job: i64, explicit_path: Option<&str>) -> Result<ImportStats> {
    let library_db = match explicit_path.map(str::trim).filter(|p| !p.is_empty()) {
        Some(path) => {
            let path = std::path::PathBuf::from(path);
            if !path.is_file() {
                return Err(format!(
                    "There is no darktable library at {}.",
                    path.display()
                ));
            }
            Some(path)
        }
        None => crate::presets::darktable::find_library_db(),
    };
    let frames = album_frames(d, job)?;
    let roots = album_roots(d, job);
    let mut by_image: HashMap<i64, (Option<i64>, Option<i64>, Option<String>)> = HashMap::new();
    let mut stats = ImportStats::default();

    // Sidecars first: `<photo>.xmp` beside each photo in the album.
    for frame in &frames {
        if let Some(marks) = conrod_io::darktable::read_sidecar_marks(Path::new(&frame.raw_path)) {
            let parsed_rating = marks
                .rating
                .as_deref()
                .and_then(|s| s.trim().parse::<i64>().ok());
            let (rating, pick) = match parsed_rating {
                Some(-1) => (None, Some(-1)),
                Some(n) if (0..=5).contains(&n) => (Some(n), Some(0)),
                _ => (None, None),
            };
            let label = marks
                .label
                .as_deref()
                .map(|l| l.trim().to_ascii_lowercase())
                .filter(|l| COLORS.contains(&l.as_str()));
            if rating.is_some() || pick.is_some() || label.is_some() {
                by_image.insert(frame.id, (rating, pick, label));
            }
        }
    }

    // library.db overrides sidecars when present (darktable keeps its DB newest).
    if let Some(db_path) = library_db.as_deref() {
        let marks = conrod_io::darktable::marks_in_library(db_path)?;
        for mark in marks {
            let full = Path::new(&mark.folder).join(&mark.filename);
            match match_frame(&frames, &full.to_string_lossy(), None, &roots) {
                FrameMatch::One(image) => {
                    let (rating, pick) = if mark.rejected {
                        (None, Some(-1))
                    } else if let Some(stars) = mark.rating {
                        (Some(stars), Some(0))
                    } else {
                        (None, Some(0))
                    };
                    let label = mark
                        .label
                        .as_deref()
                        .map(|l| l.trim().to_ascii_lowercase())
                        .filter(|l| COLORS.contains(&l.as_str()));
                    by_image.insert(image, (rating, pick, label));
                }
                FrameMatch::Ambiguous | FrameMatch::None => stats.unmatched += 1,
            }
        }
    }

    let db = lock(&d.db);
    let tx = db.unchecked_transaction().map_err(err)?;
    let at = now();
    let mut ids: Vec<i64> = by_image.keys().copied().collect();
    ids.sort_unstable();
    for image in ids {
        let (rating, pick, label) = &by_image[&image];
        apply_flag(&tx, image, *rating, *pick, label.as_deref(), at)?;
        stats.matched += 1;
        stats.matched_ids.push(image);
    }
    tx.commit().map_err(err)?;
    Ok(stats)
}

fn missing_catalog_entries(d: &Desktop, job: i64) -> Result<i64> {
    let found = rows(
        &lock(&d.reader),
        "SELECT COUNT(*) AS n FROM images \
         WHERE job_id=? AND COALESCE(copy_of,0)=0 AND catalog_at IS NULL",
        [job],
    )?;
    Ok(found.first().and_then(|r| r["n"].as_i64()).unwrap_or(0))
}

/// Merge `images.catalog_*` into Conrod's own `stars`, `picked`, `rejected`.
/// Never overwrites an existing Conrod mark when `overwrite == false`.
fn merge_into_conrod(
    d: &Desktop,
    job: i64,
    only_ids: Option<&HashSet<i64>>,
    overwrite: bool,
) -> Result<MergeStats> {
    let candidates = rows(
        &lock(&d.reader),
        "SELECT id, stars, picked, rejected, catalog_rating, catalog_pick \
           FROM images \
          WHERE job_id=? AND COALESCE(copy_of,0)=0 AND catalog_at IS NOT NULL \
          ORDER BY id",
        [job],
    )?;
    let mut stats = MergeStats::default();
    let db = lock(&d.db);
    let tx = db.unchecked_transaction().map_err(err)?;
    for row in candidates {
        let Some(id) = row["id"].as_i64() else {
            continue;
        };
        if let Some(filter) = only_ids {
            if !filter.contains(&id) {
                continue;
            }
        }
        let cur_stars = row["stars"].as_i64();
        let cur_picked = row["picked"].as_i64().unwrap_or(0);
        let cur_rejected = row["rejected"].as_i64().unwrap_or(0);
        let incoming_stars = row["catalog_rating"]
            .as_i64()
            .filter(|rating| (1..=5).contains(rating));
        let incoming_pick = row["catalog_pick"].as_i64().filter(|pick| *pick != 0);
        if incoming_stars.is_none() && incoming_pick.is_none() {
            stats.skipped += 1;
            continue;
        }
        let new_stars = incoming_stars.or(cur_stars);
        let (new_picked, new_rejected) = match incoming_pick {
            Some(1) => (1, 0),
            Some(-1) => (0, 1),
            _ => (cur_picked, cur_rejected),
        };
        if (new_stars, new_picked, new_rejected) == (cur_stars, cur_picked, cur_rejected) {
            stats.skipped += 1;
            continue;
        }
        let has_conrod_mark = cur_stars.is_some() || cur_picked != 0 || cur_rejected != 0;
        if has_conrod_mark && !overwrite {
            stats.conflicts += 1;
            continue;
        }
        tx.execute(
            "UPDATE images SET stars=?1, picked=?2, rejected=?3 WHERE id=?4",
            params![new_stars, new_picked, new_rejected, id],
        )
        .map_err(err)?;
        stats.applied += 1;
    }
    tx.commit().map_err(err)?;
    Ok(stats)
}

/// Import stars, flags, and colour labels from Lightroom, Greycard, or
/// darktable into `catalog_*`, then safely merge them into Conrod marks.
pub fn import_marks(d: &Desktop, a: &ImportMarksArgs) -> Result<Value> {
    crate::library::require_job(d, a.job_id)?;
    let source = a.source.trim().to_ascii_lowercase();
    let mut stats = match source.as_str() {
        "lightroom" => {
            let (val, matched_ids) =
                crate::lightroom::import_with_ids(d, a.job_id, a.path.as_deref())?;
            ImportStats {
                matched: val["matched"].as_i64().unwrap_or(0),
                unmatched: val["unmatched"].as_i64().unwrap_or(0),
                missing: val["missing"].as_i64().unwrap_or(0),
                skipped: val["skipped"].as_i64().unwrap_or(0),
                failed: val["failed"].as_i64().unwrap_or(0),
                left: val["left"].as_i64().unwrap_or(0),
                percent: val["percent"].clone(),
                matched_ids,
            }
        }
        "greycard" => {
            let mut s = import_greycard(d, a.job_id, a.path.as_deref())?;
            s.missing = missing_catalog_entries(d, a.job_id)?;
            s.percent = catalog_match(&lock(&d.reader), a.job_id)?["percent"].clone();
            s
        }
        "darktable" => {
            let mut s = import_darktable(d, a.job_id, a.path.as_deref())?;
            s.missing = missing_catalog_entries(d, a.job_id)?;
            s.percent = catalog_match(&lock(&d.reader), a.job_id)?["percent"].clone();
            s
        }
        other => {
            return Err(format!(
                "Conrod cannot bring in marks from {other:?} (expected lightroom, greycard or darktable)."
            ));
        }
    };

    // If the user confirmed overwrite for Lightroom after packages were already
    // consumed into bridge/done on the first call, merge from catalog_*.
    let filter_set: Option<HashSet<i64>> = if stats.matched_ids.is_empty()
        && source == "lightroom"
        && a.overwrite
        && a.path.as_deref().is_none_or(|p| p.trim().is_empty())
    {
        None
    } else {
        Some(stats.matched_ids.iter().copied().collect())
    };
    let merge = merge_into_conrod(d, a.job_id, filter_set.as_ref(), a.overwrite)?;
    let total_skipped = stats.skipped + merge.skipped;
    stats.skipped = total_skipped;

    Ok(json!({
        "source": source,
        "imported": stats.matched,
        "applied": merge.applied,
        "conflicts": merge.conflicts,
        "skipped": stats.skipped,
        "matched": stats.matched,
        "unmatched": stats.unmatched,
        "missing": stats.missing,
        "percent": stats.percent,
        "failed": stats.failed,
        "left": stats.left,
    }))
}

/// Apply already-imported `catalog_*` marks to Conrod's own marks, never
/// overwriting existing Conrod marks when `overwrite == false`.
pub fn apply_catalog_marks(d: &Desktop, a: &ApplyCatalogMarksArgs) -> Result<Value> {
    crate::library::require_job(d, a.job_id)?;
    let merge = merge_into_conrod(d, a.job_id, None, a.overwrite)?;
    Ok(json!({
        "applied": merge.applied,
        "conflicts": merge.conflicts,
        "skipped": merge.skipped,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::Lib;
    use rusqlite::Connection;
    use std::fs;

    #[test]
    fn darktable_sidecar_and_library_import_and_safe_merge() {
        let lib = Lib::new("marks-darktable");
        let a = lib.frame("a.CR3", None);
        let b = lib.frame("b.CR3", None);
        let c = lib.frame("c.CR3", None);
        // Frame b already has a photographer mark in Conrod (stars=2, rejected=1).
        lib.sql("UPDATE images SET stars=2, rejected=1 WHERE id=?", [b]);

        // Frame a gets marks from darktable sidecar (<photo>.xmp).
        let sidecar_a = conrod_io::darktable::sidecar_for(&lib.root.join("a.CR3"));
        fs::write(
            &sidecar_a,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:darktable="http://darktable.sf.net/"
    darktable:xmp_version="5"
    xmp:Rating="4">
   <darktable:colorlabels><rdf:Seq><rdf:li>2</rdf:li></rdf:Seq></darktable:colorlabels>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#,
        )
        .unwrap();

        // Scratch darktable library.db overrides b (5 stars, blue) and marks c rejected.
        let dt_db = lib.root.join("dt-library.db");
        let conn = Connection::open(&dt_db).unwrap();
        conn.execute_batch(
            "CREATE TABLE film_rolls (id INTEGER PRIMARY KEY, folder TEXT);
             CREATE TABLE images (id INTEGER PRIMARY KEY, film_id INTEGER, filename TEXT, flags INTEGER);
             CREATE TABLE color_labels (imgid INTEGER, color INTEGER);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO film_rolls VALUES (1, ?1)",
            [lib.root.to_string_lossy().as_ref()],
        )
        .unwrap();
        conn.execute("INSERT INTO images VALUES (1, 1, 'b.CR3', 5)", [])
            .unwrap();
        conn.execute("INSERT INTO images VALUES (2, 1, 'c.CR3', 8)", [])
            .unwrap();
        conn.execute("INSERT INTO color_labels VALUES (1, 3)", [])
            .unwrap();
        drop(conn);

        let res = lib
            .run(
                "import_marks",
                json!({
                    "jobId": lib.job,
                    "source": "darktable",
                    "path": dt_db.to_string_lossy(),
                    "overwrite": false
                }),
            )
            .unwrap();
        assert_eq!(res["imported"], 3);
        assert_eq!(res["applied"], 2, "a and c applied cleanly");
        assert_eq!(res["conflicts"], 1, "b preserved");
        assert_eq!(
            lib.one::<i64>("SELECT catalog_rating FROM images WHERE id=?", [a]),
            4
        );
        assert_eq!(
            lib.one::<String>("SELECT catalog_label FROM images WHERE id=?", [a]),
            "green"
        );
        assert_eq!(
            lib.one::<i64>("SELECT stars FROM images WHERE id=?", [a]),
            4
        );
        assert_eq!(
            lib.one::<i64>("SELECT rejected FROM images WHERE id=?", [c]),
            1
        );
        assert_eq!(
            lib.one::<i64>("SELECT catalog_pick FROM images WHERE id=?", [c]),
            -1
        );
        // b kept Conrod marks despite catalog_* update.
        assert_eq!(
            lib.one::<i64>("SELECT catalog_rating FROM images WHERE id=?", [b]),
            5
        );
        assert_eq!(
            lib.one::<String>("SELECT catalog_label FROM images WHERE id=?", [b]),
            "blue"
        );
        assert_eq!(
            lib.one::<i64>("SELECT stars FROM images WHERE id=?", [b]),
            2
        );
        assert_eq!(
            lib.one::<i64>("SELECT rejected FROM images WHERE id=?", [b]),
            1
        );

        // Confirmed overwrite replaces b's stars.
        let res2 = lib
            .run(
                "import_marks",
                json!({
                    "jobId": lib.job,
                    "source": "darktable",
                    "path": dt_db.to_string_lossy(),
                    "overwrite": true
                }),
            )
            .unwrap();
        assert_eq!(res2["applied"], 1);
        assert_eq!(res2["conflicts"], 0);
        assert_eq!(
            lib.one::<i64>("SELECT stars FROM images WHERE id=?", [b]),
            5
        );
    }

    #[test]
    fn greycard_library_import_and_safe_merge() {
        let lib = Lib::new("marks-greycard");
        let a = lib.frame("a.CR3", None);
        let b = lib.frame("b.CR3", None);
        lib.sql("UPDATE images SET picked=1 WHERE id=?", [b]);

        let gc_db = lib.root.join("greycard.sqlite");
        let conn = Connection::open(&gc_db).unwrap();
        conn.execute_batch(
            "CREATE TABLE files (
                id INTEGER PRIMARY KEY,
                path BLOB NOT NULL UNIQUE,
                folder_text TEXT NOT NULL,
                name TEXT NOT NULL,
                rating INTEGER NOT NULL DEFAULT 0,
                flag TEXT NOT NULL DEFAULT 'none',
                label TEXT NOT NULL DEFAULT 'none',
                missing_since INTEGER
            );",
        )
        .unwrap();
        let pa = lib.root.join("a.CR3").to_string_lossy().into_owned();
        let pb = lib.root.join("b.CR3").to_string_lossy().into_owned();
        let pc = lib.root.join("gone.CR3").to_string_lossy().into_owned();
        conn.execute(
            "INSERT INTO files VALUES (1, ?1, ?2, 'a.CR3', 4, 'pick', 'yellow', NULL)",
            params![pa.as_bytes(), lib.root.to_string_lossy().as_ref()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO files VALUES (2, ?1, ?2, 'b.CR3', 1, 'reject', 'red', NULL)",
            params![pb.as_bytes(), lib.root.to_string_lossy().as_ref()],
        )
        .unwrap();
        // Missing file must be ignored.
        conn.execute(
            "INSERT INTO files VALUES (3, ?1, ?2, 'gone.CR3', 5, 'pick', 'blue', 12345)",
            params![pc.as_bytes(), lib.root.to_string_lossy().as_ref()],
        )
        .unwrap();
        drop(conn);

        let res = lib
            .run(
                "import_marks",
                json!({
                    "jobId": lib.job,
                    "source": "greycard",
                    "path": gc_db.to_string_lossy(),
                    "overwrite": false
                }),
            )
            .unwrap();
        assert_eq!(res["imported"], 2);
        assert_eq!(res["applied"], 1);
        assert_eq!(res["conflicts"], 1);
        assert_eq!(
            lib.one::<i64>("SELECT stars FROM images WHERE id=?", [a]),
            4
        );
        assert_eq!(
            lib.one::<i64>("SELECT picked FROM images WHERE id=?", [a]),
            1
        );
        assert_eq!(
            lib.one::<String>("SELECT catalog_label FROM images WHERE id=?", [a]),
            "yellow"
        );
        assert_eq!(
            lib.one::<i64>("SELECT picked FROM images WHERE id=?", [b]),
            1
        );
        assert_eq!(
            lib.one::<i64>("SELECT rejected FROM images WHERE id=?", [b]),
            0
        );

        let res2 = lib
            .run(
                "apply_catalog_marks",
                json!({ "jobId": lib.job, "overwrite": true }),
            )
            .unwrap();
        assert_eq!(res2["applied"], 1);
        assert_eq!(res2["conflicts"], 0);
        assert_eq!(
            lib.one::<i64>("SELECT stars FROM images WHERE id=?", [b]),
            1
        );
        assert_eq!(
            lib.one::<i64>("SELECT picked FROM images WHERE id=?", [b]),
            0
        );
        assert_eq!(
            lib.one::<i64>("SELECT rejected FROM images WHERE id=?", [b]),
            1
        );
    }

    #[test]
    fn lightroom_package_import_preserves_conflicts_then_confirms_overwrite() {
        let lib = Lib::new("marks-lightroom");
        let a = lib.frame("a.CR3", None);
        let b = lib.frame("b.CR3", None);
        lib.sql("UPDATE images SET stars=3, picked=1 WHERE id=?", [b]);

        let in_dir = lib.root.join("bridge/in");
        fs::create_dir_all(&in_dir).unwrap();
        let pkg = json!({
            "format": crate::lightroom::FORMAT,
            "version": crate::lightroom::VERSION,
            "direction": "to-conrod",
            "album": { "label": "Race", "root": lib.root.to_string_lossy() },
            "photos": [
                { "path": lib.root.join("a.CR3").to_string_lossy(), "rating": 5, "pick": 1, "label": "green" },
                { "path": lib.root.join("b.CR3").to_string_lossy(), "rating": 1, "pick": -1, "label": "red" },
            ]
        });
        fs::write(in_dir.join("marks.json"), serde_json::to_vec(&pkg).unwrap()).unwrap();

        let res = lib
            .run(
                "import_marks",
                json!({ "jobId": lib.job, "source": "lightroom", "overwrite": false }),
            )
            .unwrap();
        assert_eq!(res["imported"], 2);
        assert_eq!(res["applied"], 1);
        assert_eq!(res["conflicts"], 1);
        assert_eq!(
            lib.one::<i64>("SELECT stars FROM images WHERE id=?", [a]),
            5
        );
        assert_eq!(
            lib.one::<i64>("SELECT stars FROM images WHERE id=?", [b]),
            3
        );
        assert_eq!(
            lib.one::<i64>("SELECT picked FROM images WHERE id=?", [b]),
            1
        );

        // Even after marks.json moved to bridge/done, overwrite=true merges from catalog_*.
        let res2 = lib
            .run(
                "import_marks",
                json!({ "jobId": lib.job, "source": "lightroom", "overwrite": true }),
            )
            .unwrap();
        assert_eq!(res2["applied"], 1);
        assert_eq!(res2["conflicts"], 0);
        assert_eq!(
            lib.one::<i64>("SELECT stars FROM images WHERE id=?", [b]),
            1
        );
        assert_eq!(
            lib.one::<i64>("SELECT rejected FROM images WHERE id=?", [b]),
            1
        );
    }
}
