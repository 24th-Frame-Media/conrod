//! Round-trip coverage for the setters, plus proof that a library the retired Python app wrote
//! (`fixtures/legacy_library.sql`) and the schema it created (`fixtures/legacy_schema.json`)
//! still open and read correctly. Both fixtures were recorded from that app's own store
//! (branch `legacy-python`) and are frozen regression snapshots.

use conrod_core::bursts::Frame;
use conrod_store::{
    add_detection, add_images, add_sharpness_label, clear_groups, create_job, cull_detection,
    delete_detection, get_detection, latest_job, list_detections, list_jobs, next_to_rate,
    pending_images, set_analysis, set_detection_group, set_detection_measurement,
    set_existing_marks, set_frame_origin, set_image_quality, set_image_result, set_job_status,
    set_number, set_quality, sharpness_label_counts, sharpness_labels, undo_sharpness_label,
    unread_detections, update_detection_review, update_image_review, Analysis,
};
use rusqlite::Connection;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(unix)]
#[test]
fn add_images_refuses_a_non_utf8_path_and_inserts_nothing() {
    use std::os::unix::ffi::OsStrExt;
    let conn = fresh_conn("nonutf8_images");
    let job_id = create_job(&conn, Path::new("C:/album"), None, &serde_json::json!({})).unwrap();
    let bad = PathBuf::from(std::ffi::OsStr::from_bytes(b"C:/album/bad\xff.jpg"));
    let err = add_images(&conn, job_id, &[PathBuf::from("C:/album/good.jpg"), bad]).unwrap_err();
    assert!(err.to_string().contains("not valid UTF-8"), "{err}");
    assert!(
        pending_images(&conn, job_id, "pending").unwrap().is_empty(),
        "the batch is refused whole: not even the UTF-8 frame is stored lossily beside it"
    );
    // UTF-8 paths are unaffected.
    add_images(&conn, job_id, &[PathBuf::from("C:/album/good.jpg")]).unwrap();
    assert_eq!(pending_images(&conn, job_id, "pending").unwrap().len(), 1);
}

/// A path under the system temp dir that no other test or process is using.
fn temp_db_path(label: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("conrod-store-test-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(format!("{label}.db"))
}

fn fresh_conn(label: &str) -> Connection {
    conrod_store::connect(Some(&temp_db_path(label))).unwrap()
}

// --- round trips ---------------------------------------------------------------

#[test]
fn every_connection_gets_the_performance_pragmas_and_keeps_wal() {
    let path = temp_db_path("pragmas");
    for _ in 0..2 {
        let conn = conrod_store::connect(Some(&path)).unwrap();
        let get = |pragma: &str| -> i64 {
            conn.query_row(&format!("PRAGMA {pragma}"), [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(get("cache_size"), -65536);
        assert_eq!(get("temp_store"), 2, "MEMORY");
        assert_eq!(get("mmap_size"), 268_435_456);
        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
    }
}

#[test]
fn an_existing_library_gets_the_hand_pick_index() {
    // Build a normal library, then remove the index to mimic one created before
    // the identify scopes existed. The next connect on a fresh path must add it.
    let first = temp_db_path("index_old");
    let conn = conrod_store::connect(Some(&first)).unwrap();
    conn.execute_batch("DROP INDEX idx_images_hand_pick")
        .unwrap();
    drop(conn);
    let second = first.with_file_name("index_migrated.db");
    std::fs::copy(&first, &second).unwrap();
    let conn = conrod_store::connect(Some(&second)).unwrap();
    let found: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='idx_images_hand_pick'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(found, 1, "the migration adds the hand-pick index");
}

#[test]
fn round_trip_job_and_images() {
    let conn = fresh_conn("job_and_images");
    let settings = serde_json::json!({"detect_conf": 0.25});
    let job_id = create_job(&conn, Path::new("C:/album"), None, &settings).unwrap();

    let job = latest_job(&conn).unwrap().unwrap();
    assert_eq!(job.id, job_id);
    // No label given -- defaults to the root folder's name, like store.py.
    assert_eq!(job.label.as_deref(), Some("album"));
    assert_eq!(job.status, "scanning");
    assert_eq!(job.settings_json, Some(settings));

    set_job_status(&conn, job_id, "done").unwrap();
    assert_eq!(latest_job(&conn).unwrap().unwrap().status, "done");

    add_images(
        &conn,
        job_id,
        &[
            PathBuf::from("C:/album/a.jpg"),
            PathBuf::from("C:/album/b.jpg"),
        ],
    )
    .unwrap();
    // INSERT OR IGNORE: a repeat of an existing (job_id, path) is a no-op.
    add_images(&conn, job_id, &[PathBuf::from("C:/album/a.jpg")]).unwrap();
    let pending = pending_images(&conn, job_id, "pending").unwrap();
    assert_eq!(pending.len(), 2);

    set_image_result(
        &conn,
        pending[0].id,
        "detected",
        Some("C:/album/preview/a.jpg"),
        Some(100),
        Some(80),
        None,
    )
    .unwrap();
    assert_eq!(pending_images(&conn, job_id, "pending").unwrap().len(), 1);
    assert_eq!(pending_images(&conn, job_id, "detected").unwrap().len(), 1);

    let summaries = list_jobs(&conn).unwrap();
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].image_count, 2);
    assert_eq!(summaries[0].unfinished_count, 1);
}

#[test]
fn round_trip_detection_lifecycle() {
    let conn = fresh_conn("detection_lifecycle");
    let job_id = create_job(
        &conn,
        Path::new("C:/album"),
        Some("Album"),
        &serde_json::json!({}),
    )
    .unwrap();
    add_images(&conn, job_id, &[PathBuf::from("C:/album/a.jpg")]).unwrap();
    let image_id = pending_images(&conn, job_id, "pending").unwrap()[0].id;

    let det_id = add_detection(
        &conn,
        image_id,
        [1.0, 2.0, 3.0, 4.0],
        "car",
        0.9,
        "C:/album/crops/1.jpg",
    )
    .unwrap();
    set_number(&conn, det_id, Some("88"), "manual", 1.0).unwrap();

    let analysis = Analysis {
        race_number: Some("88".into()),
        number_source: Some("manual".into()),
        number_conf: Some(1.0),
        plate: Some("ABC123".into()),
        plate_state: Some("NSW".into()),
        plate_conf: Some(0.7),
        attributes: serde_json::json!({"make": "Holden", "model": "Commodore"}),
    };
    set_analysis(
        &conn,
        det_id,
        &analysis,
        Some("#ff0000"),
        Some(0.8),
        Some("sharp"),
    )
    .unwrap();
    set_quality(
        &conn, det_id, 0.8, "sharp", 0, 4.5, "good", false, "even", -1.0, false,
    )
    .unwrap();

    // number_source is set, so this detection has left the unread queue.
    assert!(unread_detections(&conn, job_id).unwrap().is_empty());

    let row = one_detection(&conn, det_id);
    assert_eq!(row.number.as_deref(), Some("88"));
    assert_eq!(row.plate.as_deref(), Some("ABC123"));
    assert_eq!(row.colour_hex.as_deref(), Some("#ff0000"));
    assert_eq!(row.attributes, Some(analysis.attributes.clone()));
    assert_eq!(row.rating_verdict.as_deref(), Some("good"));
    assert!(!row.rejected);

    cull_detection(&conn, det_id, "clipped", true).unwrap();
    let row = one_detection(&conn, det_id);
    assert!(row.rejected);
    assert_eq!(row.cull_reason.as_deref(), Some("clipped"));
    assert_eq!(row.uncertain, Some(1));

    conrod_store::set_embedding(&conn, det_id, "[0.1,0.2,0.3]").unwrap();
    assert_eq!(
        one_detection(&conn, det_id).embedding.as_deref(),
        Some("[0.1,0.2,0.3]")
    );
}

fn one_detection(conn: &Connection, det_id: i64) -> conrod_store::Detection {
    conn.query_row(
        "SELECT * FROM detections WHERE id=?",
        [det_id],
        conrod_store::detection_from_row,
    )
    .unwrap()
}

#[test]
fn frame_origin_and_marks_match_on_normalised_path() {
    let conn = fresh_conn("path_normalisation");
    let job_id = create_job(&conn, Path::new("C:/album"), None, &serde_json::json!({})).unwrap();
    // Stored with backslashes and mixed case, the way Windows hands them back.
    add_images(&conn, job_id, &[PathBuf::from(r"C:\album\A.JPG")]).unwrap();

    // exiftool and a plain folder walk both hand back forward slashes.
    let frame = Frame {
        path: "C:/album/a.jpg".to_string(),
        camera: "Canon-123".to_string(),
        taken: Some(1000.0),
        burst: 3,
        unit: 0,
    };
    let updated = set_frame_origin(&conn, job_id, std::slice::from_ref(&frame)).unwrap();
    assert_eq!(updated, 1);
    let img = pending_images(&conn, job_id, "pending").unwrap().remove(0);
    assert_eq!(img.camera.as_deref(), Some("Canon-123"));
    assert_eq!(img.burst_key, Some(3));
    assert_eq!(img.taken_at, Some(1000.0));

    let mut marks = HashMap::new();
    marks.insert(
        "c:/album/a.jpg".to_string(),
        (Some(4), Some(" Green ".to_string())),
    );
    // Not a real image in this job -- ignored, not an error.
    marks.insert("c:/album/missing.jpg".to_string(), (Some(2), None));
    let with_rating = set_existing_marks(&conn, job_id, &marks).unwrap();
    assert_eq!(with_rating, 1);
    let img = pending_images(&conn, job_id, "pending").unwrap().remove(0);
    assert_eq!(img.rating_in_file, Some(4));
    assert_eq!(img.label_in_file.as_deref(), Some("Green"));

    // A rating of 0 is "not rated", not a real one star -- must not stick.
    let mut zero = HashMap::new();
    zero.insert("c:/album/a.jpg".to_string(), (Some(0), None));
    assert_eq!(set_existing_marks(&conn, job_id, &zero).unwrap(), 0);
}

#[test]
fn round_trip_sharpness_labels() {
    let conn = fresh_conn("sharpness_labels");
    let job_id = create_job(&conn, Path::new("C:/album"), None, &serde_json::json!({})).unwrap();
    add_images(&conn, job_id, &[PathBuf::from("C:/album/a.jpg")]).unwrap();
    let image_id = pending_images(&conn, job_id, "pending").unwrap()[0].id;
    let det_id = add_detection(
        &conn,
        image_id,
        [1.0, 2.0, 3.0, 4.0],
        "car",
        0.9,
        "C:/album/crops/1.jpg",
    )
    .unwrap();
    set_quality(
        &conn, det_id, 0.5, "soft", 0, 2.0, "fair", false, "even", -1.0, false,
    )
    .unwrap();

    let candidate = next_to_rate(&conn, 0, 0.0, 1.0, Some(job_id))
        .unwrap()
        .unwrap();
    assert_eq!(candidate.id, det_id);
    assert_eq!(candidate.frame, "C:/album/a.jpg");
    // A job that never ran this detection is not offered it.
    assert!(next_to_rate(&conn, 0, 0.0, 1.0, Some(job_id + 1))
        .unwrap()
        .is_none());

    add_sharpness_label(
        &conn,
        "C:/album/a.jpg",
        [1.0, 2.0, 3.0, 4.0],
        3,
        false,
        false,
        Some(&[0.1, 0.2]),
        1,
    )
    .unwrap();
    // Now labelled, so it drops out of the queue.
    assert!(next_to_rate(&conn, 0, 0.0, 1.0, Some(job_id))
        .unwrap()
        .is_none());

    let labels = sharpness_labels(&conn, 1).unwrap();
    assert_eq!(labels.len(), 1);
    assert_eq!(labels[0].stars, 3);
    assert_eq!(labels[0].features, Some(serde_json::json!([0.1, 0.2])));
    assert!(sharpness_labels(&conn, 2).unwrap().is_empty()); // wrong feature_version

    let counts = sharpness_label_counts(&conn).unwrap();
    assert_eq!(counts.get(&3), Some(&1));

    undo_sharpness_label(&conn).unwrap();
    assert!(sharpness_labels(&conn, 1).unwrap().is_empty());
}

#[test]
fn needs_review_sql_function_covers_all_branches() {
    let conn = fresh_conn("needs_review");
    let ask = |sql: &str| -> i64 { conn.query_row(sql, [], |r| r.get(0)).unwrap() };

    assert_eq!(
        ask("SELECT _needs_review(0.9, 1, 0, 0, 0.8)"),
        0,
        "reviewed wins"
    );
    assert_eq!(
        ask("SELECT _needs_review(0.9, 0, 1, 0, 0.8)"),
        0,
        "rejected, not uncertain"
    );
    assert_eq!(
        ask("SELECT _needs_review(0.9, 0, 1, 1, 0.8)"),
        1,
        "rejected but uncertain"
    );
    assert_eq!(
        ask("SELECT _needs_review(0.5, 0, 0, 0, 0.8)"),
        1,
        "below threshold"
    );
    assert_eq!(
        ask("SELECT _needs_review(NULL, 0, 0, 0, 0.8)"),
        1,
        "no number at all"
    );
    assert_eq!(
        ask("SELECT _needs_review(0.85, 0, 0, 0, NULL)"),
        0,
        "threshold NULL -> 0.8 default"
    );
}

#[test]
fn review_group_and_frame_fields_round_trip() {
    let conn = fresh_conn("review_fields");
    let job_id = create_job(&conn, Path::new("C:/album"), None, &serde_json::json!({})).unwrap();
    add_images(&conn, job_id, &[PathBuf::from("C:/album/a.jpg")]).unwrap();
    let image = pending_images(&conn, job_id, "pending").unwrap().remove(0);
    set_image_quality(
        &conn,
        image.id,
        Some(0.3),
        Some(1.5),
        Some("soft"),
        Some(2),
        Some(true),
    )
    .unwrap();
    update_image_review(&conn, image.id, Some(4), Some(false)).unwrap();
    let image = conrod_store::get_image(&conn, image.id).unwrap().unwrap();
    assert_eq!(image.stars, Some(4));
    assert!(!image.rejected);

    let det_id = add_detection(
        &conn,
        image.id,
        [0.0, 0.0, 10.0, 10.0],
        "car",
        0.9,
        "crop.jpg",
    )
    .unwrap();
    set_detection_measurement(&conn, det_id, Some(&[0.2, 0.4]), Some(0.7), Some("vehicle"))
        .unwrap();
    set_detection_group(&conn, det_id, Some(7), Some(1), Some(1.0), Some("#fff")).unwrap();
    update_detection_review(
        &conn,
        det_id,
        Some(Some("12")),
        None,
        None,
        Some(false),
        Some(true),
        Some(Some(5)),
        Some(false),
    )
    .unwrap();
    let det = get_detection(&conn, det_id).unwrap().unwrap();
    assert_eq!(det.number.as_deref(), Some("12"));
    assert_eq!(det.group_key, Some(7));
    assert_eq!(det.features, Some(serde_json::json!([0.2, 0.4])));
    assert_eq!(det.stars, Some(5));
    assert_eq!(list_detections(&conn, job_id).unwrap().len(), 1);
    clear_groups(&conn, Some(job_id)).unwrap();
    assert_eq!(
        get_detection(&conn, det_id).unwrap().unwrap().group_key,
        None
    );
    assert!(delete_detection(&conn, det_id).unwrap());
    assert!(get_detection(&conn, det_id).unwrap().is_none());
}

// --- compatibility with libraries the legacy Python app wrote ---------------------

#[test]
fn a_library_written_by_the_legacy_app_opens_and_reads() {
    let db = temp_db_path("legacy_library");
    {
        let raw = Connection::open(&db).unwrap();
        // The dump lists tables alphabetically, so a child's rows precede its parent's table.
        raw.pragma_update(None, "foreign_keys", "OFF").unwrap();
        raw.execute_batch(include_str!("../../../fixtures/legacy_library.sql"))
            .unwrap();
    }
    let conn = conrod_store::connect(Some(&db)).unwrap();
    let job = latest_job(&conn).unwrap().unwrap();
    assert_eq!(job.label.as_deref(), Some("Py Shoot"));

    let imgs = pending_images(&conn, job.id, "pending").unwrap();
    assert_eq!(imgs.len(), 2);

    // The numbered detection has a number_source; only the culled one, with none, is unread.
    let unread = unread_detections(&conn, job.id).unwrap();
    assert_eq!(unread.len(), 1);
    assert!(unread[0].rejected);
    assert_eq!(unread[0].cull_reason.as_deref(), Some("no plate"));
    assert_eq!(unread[0].uncertain, Some(1));

    let numbered = list_detections(&conn, job.id)
        .unwrap()
        .into_iter()
        .find(|d| d.number.as_deref() == Some("7"))
        .expect("the numbered detection");
    assert_eq!(numbered.sharpness, Some(0.6));
    assert_eq!(numbered.rating_verdict.as_deref(), Some("fair"));
    assert_eq!(numbered.panning, Some(1));

    let labels = sharpness_labels(&conn, 1).unwrap();
    assert_eq!(labels.len(), 1);
    assert_eq!(labels[0].stars, 5);
    assert_eq!(labels[0].features, Some(serde_json::json!([0.3, 0.4])));
}

// --- leftover rejects from frame marks before 8193318c -----------------------
//
// Up to beta 2, marking a frame rejected wrote rejected=1 on every subject,
// and taking it back cleared them (and their cull reasons). Now only the
// frame is marked, so a beta 2 library carries subject rejects that are
// really the frame's. Opening it must clear exactly those: frames still
// rejected whose subjects are ALL rejected, leaving cull reasons alone.

fn write_beta2_library(path: &Path) {
    let raw = Connection::open(path).unwrap();
    raw.pragma_update(None, "foreign_keys", "OFF").unwrap();
    raw.execute_batch(include_str!("../../../fixtures/beta2_library.sql"))
        .unwrap();
}

fn det_state(conn: &Connection, id: i64) -> (i64, Option<String>, Option<i64>) {
    conn.query_row(
        "SELECT COALESCE(rejected,0),cull_reason,stars FROM detections WHERE id=?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .unwrap()
}

#[test]
fn a_beta2_librarys_leftover_subject_rejects_are_cleared_once_and_nothing_else_moves() {
    let db_path = temp_db_path("beta2_library");
    write_beta2_library(&db_path);
    let conn = conrod_store::connect(Some(&db_path)).unwrap();

    // Frame 1 (rejected, both subjects rejected): subjects cleared, reasons kept.
    assert_eq!(det_state(&conn, 1), (0, Some("blurred".into()), None));
    assert_eq!(det_state(&conn, 2), (0, None, None));
    // Frame 2 (rejected, mixed subjects): untouched.
    assert_eq!(det_state(&conn, 3), (1, Some("behind".into()), None));
    assert_eq!(det_state(&conn, 4), (0, None, None));
    // Frame 3 (not rejected, one subject rejected by hand): untouched.
    assert_eq!(det_state(&conn, 5), (1, None, None));
    // Frame 5 (rejected, only subject rejected and starred): cleared, star kept.
    assert_eq!(det_state(&conn, 6), (0, None, Some(5)));
    // Frame 6 (normal, auto-culled subject): untouched.
    assert_eq!(det_state(&conn, 7), (0, Some("blurred".into()), None));
    // The frames themselves keep their marks.
    let frames: Vec<i64> = {
        let mut stmt = conn
            .prepare("SELECT COALESCE(rejected,0) FROM images ORDER BY id")
            .unwrap();
        stmt.query_map([], |r| r.get::<_, i64>(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(frames, vec![1, 1, 0, 1, 1, 0]);
    // The one-time stamp is in the library, so this never runs again.
    let stamped: i64 = conn
        .query_row(
            "SELECT count(*) FROM library_migrations WHERE name='frame_rejects_leave_subjects_v1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stamped, 1);
}

#[test]
fn the_leftover_migration_never_runs_twice_and_spares_a_new_library() {
    // A beta 2 library migrated once: a later all-rejected pattern (a subject
    // reject covering every subject of a rejected frame, made by this
    // version) must survive a reopen at a new path, which re-runs migrate().
    let db_path = temp_db_path("beta2_twice");
    write_beta2_library(&db_path);
    {
        let conn = conrod_store::connect(Some(&db_path)).unwrap();
        conn.execute(
            "INSERT INTO images(id,job_id,path,status,rejected) VALUES(7,1,'/shoot/later.CR3','done',1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO detections(image_id,cls,conf,rejected,region_type) VALUES(7,'car',0.9,1,'vehicle')",
            [],
        )
        .unwrap();
    }
    let copy_path = temp_db_path("beta2_twice_copy");
    std::fs::copy(&db_path, &copy_path).unwrap();
    let conn = conrod_store::connect(Some(&copy_path)).unwrap();
    let later: i64 = conn
        .query_row(
            "SELECT COALESCE(rejected,0) FROM detections WHERE image_id=7",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(later, 1, "the stamped migration does not run again");

    // A library made by this version is stamped at creation, before any
    // marks exist, so the same pattern made by hand afterwards is untouched.
    let fresh_path = temp_db_path("fresh_leftover");
    {
        let conn = conrod_store::connect(Some(&fresh_path)).unwrap();
        conn.execute(
            "INSERT INTO jobs(id,root,created_at,status,settings_json) VALUES(1,'/shoot',0,'done','{}')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO images(id,job_id,path,status,rejected) VALUES(1,1,'/shoot/a.CR3','done',1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO detections(image_id,cls,conf,rejected,region_type) VALUES(1,'car',0.9,1,'vehicle')",
            [],
        )
        .unwrap();
    }
    let fresh_copy = temp_db_path("fresh_leftover_copy");
    std::fs::copy(&fresh_path, &fresh_copy).unwrap();
    let conn = conrod_store::connect(Some(&fresh_copy)).unwrap();
    let kept: i64 = conn
        .query_row("SELECT COALESCE(rejected,0) FROM detections", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(kept, 1, "a library made by this version is never migrated");
}

#[test]
fn a_failed_leftover_migration_rolls_back_and_runs_again_next_open() {
    // A crash half way through is the update done and the stamp not yet
    // written: one transaction means either both land or neither does, and
    // the next open tries again. Simulated by a trigger that refuses the
    // stamp insert.
    let db_path = temp_db_path("beta2_crash");
    write_beta2_library(&db_path);
    {
        let raw = Connection::open(&db_path).unwrap();
        raw.execute_batch(
            "CREATE TABLE IF NOT EXISTS library_migrations(name TEXT PRIMARY KEY, applied_at REAL NOT NULL);
             CREATE TRIGGER fail_leftover_stamp BEFORE INSERT ON library_migrations
             BEGIN SELECT RAISE(ABORT,'simulated crash'); END;",
        )
        .unwrap();
    }
    assert!(conrod_store::connect(Some(&db_path)).is_err());
    {
        let raw = Connection::open(&db_path).unwrap();
        assert_eq!(
            det_state(&raw, 1).0,
            1,
            "the update rolled back with the stamp"
        );
        raw.execute_batch("DROP TRIGGER fail_leftover_stamp")
            .unwrap();
    }
    let conn = conrod_store::connect(Some(&db_path)).unwrap();
    assert_eq!(det_state(&conn, 1), (0, Some("blurred".into()), None));
}

#[test]
fn the_schema_keeps_every_column_of_the_legacy_schema() {
    let rust_db = temp_db_path("schema_rust");
    conrod_store::connect(Some(&rust_db)).unwrap();
    let rust_conn = Connection::open(&rust_db).unwrap();

    let legacy: serde_json::Value =
        serde_json::from_str(include_str!("../../../fixtures/legacy_schema.json")).unwrap();
    for (table, columns) in legacy.as_object().unwrap() {
        let rust_columns = table_info(&rust_conn, table);
        // This crate carries additive engine fields; every column the legacy app created must
        // keep the same type and constraints so a library it wrote opens unchanged.
        for c in columns.as_array().unwrap() {
            let (name, kind) = (c[1].as_str().unwrap(), c[2].as_str().unwrap());
            let (notnull, default, pk) = (
                c[3].as_i64().unwrap(),
                c[4].as_str(),
                c[5].as_i64().unwrap(),
            );
            assert!(
                rust_columns.iter().any(|(_, n, k, nn, d, p)| n == name
                    && k == kind
                    && *nn == notnull
                    && d.as_deref() == default
                    && *p == pk),
                "legacy column {table}.{name} is missing or changed in the schema"
            );
        }
    }

    for (table, column) in [
        ("images", "stars"),
        ("images", "rejected"),
        ("images", "picked"),
        ("detections", "region_type"),
    ] {
        assert!(
            table_info(&rust_conn, table)
                .iter()
                .any(|(_, name, _, _, _, _)| name == column),
            "the Rust schema adds {table}.{column}"
        );
    }
}

#[test]
fn the_shot_detail_columns_are_added_to_an_existing_database() {
    let conn = fresh_conn("shot_details");
    let columns = table_info(&conn, "images");
    for (column, kind) in [
        ("lens", "TEXT"),
        ("iso", "INTEGER"),
        ("file_size", "INTEGER"),
    ] {
        assert!(
            columns
                .iter()
                .any(|(_, name, k, ..)| name == column && k == kind),
            "images.{column} is a {kind} column"
        );
    }
    // They are additive and nullable: an old row keeps no shot details rather
    // than failing to read.
    let job = create_job(&conn, Path::new("C:/album"), None, &serde_json::json!({})).unwrap();
    add_images(&conn, job, &[PathBuf::from("C:/album/a.jpg")]).unwrap();
    let (lens, iso, size): (Option<String>, Option<i64>, Option<i64>) = conn
        .query_row(
            "SELECT lens, iso, file_size FROM images WHERE job_id=?",
            [job],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!((lens, iso, size), (None, None, None));
}

type ColumnRow = (i64, String, String, i64, Option<String>, i64);

fn table_info(conn: &Connection, table: &str) -> Vec<ColumnRow> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .unwrap();
    stmt.query_map([], |r| {
        Ok((
            r.get(0)?,
            r.get(1)?,
            r.get(2)?,
            r.get(3)?,
            r.get(4)?,
            r.get(5)?,
        ))
    })
    .unwrap()
    .collect::<rusqlite::Result<Vec<ColumnRow>>>()
    .unwrap()
}
