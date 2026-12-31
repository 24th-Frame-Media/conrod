//! Exercised against the photographer's own `conrod.db`, when one exists.
//! Local-only: skips (not fails) when there is no real database, which is
//! true for CI and for anyone else's checkout.
//!
//! The live file is never opened read-write: it's opened SQLITE_OPEN_READONLY
//! and `VACUUM INTO` copies a consistent snapshot (WAL content included) to a
//! throwaway temp file, which is what the rest of the test then drives
//! through the normal, read-write `connect()`.

use rusqlite::{Connection, OpenFlags};

#[test]
fn real_database_reads_cleanly() {
    let real = conrod_store::db_path();
    if !real.exists() {
        eprintln!("no real database at {}; skipping", real.display());
        return;
    }

    let dir = std::env::temp_dir().join(format!("conrod-store-real-db-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let copy = dir.join("conrod.db");
    if copy.exists() {
        std::fs::remove_file(&copy).unwrap();
    }

    {
        let readonly = Connection::open_with_flags(&real, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("open the live database read-only");
        readonly
            .execute("VACUUM INTO ?", [copy.to_str().unwrap()])
            .expect("VACUUM INTO the temp copy");
    }

    let conn = conrod_store::connect(Some(&copy)).expect("open the copy read-write");

    let job_ids: Vec<i64> = {
        let mut stmt = conn
            .prepare("SELECT id FROM jobs ORDER BY id DESC")
            .unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let mut image_total = 0usize;
    let mut detection_total = 0usize;
    for job_id in &job_ids {
        // Every status a real shoot's images can be in, not just "pending".
        for status in ["pending", "detected", "written", "error"] {
            let n: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM images WHERE job_id=? AND status=?",
                    (*job_id, status),
                    |r| r.get(0),
                )
                .unwrap();
            image_total += n as usize;
        }
        let unread: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM detections d
                   JOIN images i ON i.id = d.image_id
                  WHERE i.job_id=? AND d.number_source IS NULL",
                [*job_id],
                |r| r.get(0),
            )
            .unwrap();
        detection_total += unread as usize;
    }

    // A generic scan covers every detection and image row across the columns
    // the store expects.
    let mut all_detections = 0usize;
    {
        let mut stmt = conn
            .prepare(
                "SELECT id, image_id, x1, y1, x2, y2, cls, conf, crop_path, number, number_source,
                        number_conf, plate, plate_state, plate_conf, attributes, reviewed, rejected,
                        signature, group_key, group_size, group_agreement, colour_hex,
                        group_colour_hex, sharpness, sharpness_verdict, cull_reason, clipped,
                        rating, rating_verdict, stars, bystander, panning, background, sharp_end,
                        uncertain, embedding, predicted_stars, burst_pick, features, heuristic,
                        region_type
                   FROM detections",
            )
            .unwrap();
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let _: i64 = row.get("id").unwrap();
            let _: i64 = row.get("image_id").unwrap();
            let _: Option<f64> = row.get("sharpness").unwrap();
            let _: Option<String> = row.get("attributes").unwrap();
            let _: Option<String> = row.get("region_type").unwrap();
            all_detections += 1;
        }
    }
    let mut all_images = 0usize;
    {
        let mut stmt = conn
            .prepare(
                "SELECT id, job_id, path, preview_path, width, height, status, error, written_at,
                        stars, rejected, thumb_path, camera, burst_key, taken_at, rating_in_file,
                        label_in_file, sharpness, rating, rating_verdict
                   FROM images",
            )
            .unwrap();
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let _: i64 = row.get("id").unwrap();
            let _: i64 = row.get("job_id").unwrap();
            let _: String = row.get("path").unwrap();
            let _: String = row.get("status").unwrap();
            let _: i64 = row.get("rejected").unwrap();
            all_images += 1;
        }
    }

    eprintln!(
        "{} jobs, {all_images} images read ({image_total} matched a known status), \
         {all_detections} detections read ({detection_total} unread)",
        job_ids.len()
    );
    assert!(all_images >= image_total);
    assert!(all_detections >= detection_total);
}
