//! The composition pass: read every visible frame's thumbnail, measure where
//! the subject sits and how the picture is built, and store it beside the frame.
//!
//! The measurement is `conrod_vision::composition`'s: placement of the main
//! subject against the frame (centre, thirds, golden), horizontal and vertical
//! balance, symmetry, background clutter, how many leading lines there are and
//! what share of the frame the subject covers. The subject box comes from the
//! frame's largest detection, as fractions of the upright frame, so the pass
//! and the review grid agree on where the car is; a frame with no detection is
//! measured on the whole picture (`subject: None`).
//!
//! Decoding the thumbnail is the cost, so frames are decoded in parallel and
//! written in one transaction per batch. A thumbnail that is missing or cannot
//! be decoded is skipped, never failed: one bad cache file must not make the
//! album's measurements unusable. A skipped or failed frame still gets its
//! `comp_at` stamped (its value columns stay NULL), so the unmeasured-only
//! pass does not retry it on every scan or album open; a changed detection
//! set or thumbnail clears the stamp again (see the store's
//! `comp_invalidate` triggers and `write_frame_measurements`). Re-running
//! the full pass rewrites every column -- it is a measure, not a snapshot,
//! and `comp_at` says how fresh it is.

use crate::desktop::{rows, Desktop, Result};
use crate::err;
use crate::library::require_job;
use crate::lock;
use crate::now;
use crate::operations::launch;
use conrod_core::tasks::Task;
use conrod_vision::{composition, imageops::Rgb};
use rayon::prelude::*;
use rusqlite::params;
use serde_json::{json, Value};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

/// Thumbnails decoded between two transactions. Big enough that the write lock
/// is taken once per couple of seconds of work, small enough that a cancelled
/// pass still keeps what it measured.
const BATCH: usize = 200;

/// One frame to measure: its thumbnail, and its main subject as fractions of
/// the frame (`None` when no detection boxed anything).
struct Frame {
    id: i64,
    thumb: String,
    subject: Option<[f64; 4]>,
}

/// What measuring one frame produced.
enum Outcome {
    Measured {
        id: i64,
        value: composition::Composition,
    },
    Skipped(i64),
    Failed(i64),
}

/// The action: measure composition for the whole album, in the background.
pub fn measure_all(d: &Arc<Desktop>, job: i64) -> Result<Value> {
    require_job(d, job)?;
    launch(d, job, "Measuring composition", move |d, stop, task| {
        let counts = measure(d, job, stop, task, false, &|| true)?;
        task.detail(detail(&counts));
        Ok(())
    })
}

/// Measure only the done frames that have never been measured (or whose
/// measurement was taken back when their detections changed): `comp_at` NULL.
/// `gate` is asked at every batch boundary and before every batch write --
/// `false` ends the pass keeping what is already written. The scan's finish
/// path parks there on Paused/Stop; the quiet album-open pass stops there
/// when a scan or a real operation takes the album. Returns the same counts
/// as [`measure`].
pub(crate) fn measure_unmeasured(
    d: &Desktop,
    job: i64,
    stop: &AtomicBool,
    task: &Task,
    gate: &dyn Fn() -> bool,
) -> Result<Value> {
    measure(d, job, stop, task, true, gate)
}

/// The quiet pass behind opening an album in Review: if the album is idle
/// (not scanning, not queued, no operation of its own running) and any done
/// frame was never measured, measure those frames on a thread of its own.
/// It is deliberately not an `operations::launch` operation: registering it
/// there would make the photographer's own next operation refuse with "this
/// album already has a background operation", and a scan starting would
/// refuse too. Instead it yields at the next batch boundary once the album
/// is busy again, and its failures are reported as its hub task's failure,
/// never as the open's. One pass per album at a time (`Desktop::comp_quiet`
/// is the guard); a frame whose thumbnail is missing is stamped attempted
/// by the pass itself, so later opens do not start it again.
pub(crate) fn measure_missing_quiet(d: &Arc<Desktop>, job: i64) {
    if d.album_busy(job) {
        return;
    }
    let needs: i64 = lock(&d.reader)
        .query_row(
            "SELECT count(*) FROM images WHERE job_id=? AND status='done' \
             AND COALESCE(copy_of,0)=0 AND comp_at IS NULL",
            [job],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if needs <= 0 {
        return;
    }
    {
        let mut busy = lock(&d.comp_quiet);
        if !busy.insert(job) {
            return;
        }
    }
    let desktop = d.clone();
    std::thread::spawn(move || {
        let task = desktop
            .hub
            .start(format!("Measuring composition · album {job}"), 0);
        let stop = AtomicBool::new(false);
        let gate = || !desktop.album_busy(job) && !desktop.quit_requested();
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            measure_unmeasured(&desktop, job, &stop, &task, &gate)
        }));
        match outcome {
            Ok(Ok(_)) => task.finish(),
            Ok(Err(e)) => task.fail(e),
            Err(_) => task.fail("Worker stopped unexpectedly; this operation can be retried"),
        }
        lock(&desktop.comp_quiet).remove(&job);
    });
}

/// The pass itself, split from the launch so the counts are a plain value.
/// Returns `measured`, `skipped`, `failed` and `ms_per_frame`.
fn measure(
    d: &Desktop,
    job: i64,
    stop: &AtomicBool,
    task: &Task,
    only_unmeasured: bool,
    gate: &dyn Fn() -> bool,
) -> Result<Value> {
    let frames = frames(d, job, only_unmeasured)?;
    let total = frames.len();
    task.progress(0, total as u64);
    let (mut measured, mut skipped, mut failed) = (0usize, 0usize, 0usize);
    let started = Instant::now();
    let mut done = 0usize;
    for chunk in frames.chunks(BATCH) {
        if stop.load(Ordering::Relaxed) || !gate() {
            break;
        }
        // Decode and measure in parallel; the collect keeps the batch's order
        // so a write and a progress tick line up with what was measured.
        let outcomes: Vec<Outcome> = chunk.par_iter().map(one).collect();
        if stop.load(Ordering::Relaxed) || !gate() {
            break;
        }
        let mut pending = Vec::new();
        let mut attempted = Vec::new();
        for outcome in outcomes {
            match outcome {
                Outcome::Measured { id, value } => {
                    pending.push((id, value));
                    measured += 1;
                }
                Outcome::Skipped(id) => {
                    attempted.push(id);
                    skipped += 1;
                }
                Outcome::Failed(id) => {
                    attempted.push(id);
                    failed += 1;
                }
            }
        }
        if !pending.is_empty() || !attempted.is_empty() {
            write(d, &pending, &attempted, now())?;
        }
        done += chunk.len();
        task.progress(done as u64, total as u64);
        task.detail(format!(
            "{measured} measured · {skipped} skipped · {failed} failed · {:.0} ms/frame",
            started.elapsed().as_secs_f64() * 1000.0 / measured.max(1) as f64
        ));
    }
    let counts = json!({
        "measured": measured,
        "skipped": skipped,
        "failed": failed,
        "ms_per_frame": started.elapsed().as_secs_f64() * 1000.0 / measured.max(1) as f64,
    });
    task.detail(detail(&counts));
    Ok(counts)
}

fn detail(counts: &Value) -> String {
    format!(
        "{} measured · {} skipped · {} failed · {:.0} ms/frame",
        counts["measured"].as_u64().unwrap_or_default(),
        counts["skipped"].as_u64().unwrap_or_default(),
        counts["failed"].as_u64().unwrap_or_default(),
        counts["ms_per_frame"].as_f64().unwrap_or_default(),
    )
}

/// Every visible done frame to measure, and its largest detection box. The
/// subquery picks that box by area, whatever its `region_type`; a frame with
/// none keeps NULLs and is measured whole. The full pass takes every done
/// frame with a thumbnail; the unmeasured-only pass takes every done frame
/// whose measurement was never attempted (`comp_at` NULL), thumbnail or not,
/// so a frame with no thumbnail is attempted (and stamped) once here rather
/// than looking unmeasured on every later pass.
fn frames(d: &Desktop, job: i64, only_unmeasured: bool) -> Result<Vec<Frame>> {
    const SQL: &str = "SELECT i.id, i.thumb_path, i.width, i.height, d.x1, d.y1, d.x2, d.y2 \
         FROM images i LEFT JOIN detections d ON d.id = ( \
             SELECT d2.id FROM detections d2 WHERE d2.image_id=i.id \
             ORDER BY (COALESCE(d2.x2,0)-COALESCE(d2.x1,0)) * (COALESCE(d2.y2,0)-COALESCE(d2.y1,0)) DESC \
             LIMIT 1) \
         WHERE i.job_id=? AND i.status='done' AND COALESCE(i.copy_of,0)=0 \
           AND i.thumb_path IS NOT NULL AND i.thumb_path<>'' \
         ORDER BY i.id";
    const UNMEASURED_SQL: &str = "SELECT i.id, i.thumb_path, i.width, i.height, d.x1, d.y1, d.x2, d.y2 \
         FROM images i LEFT JOIN detections d ON d.id = ( \
             SELECT d2.id FROM detections d2 WHERE d2.image_id=i.id \
             ORDER BY (COALESCE(d2.x2,0)-COALESCE(d2.x1,0)) * (COALESCE(d2.y2,0)-COALESCE(d2.y1,0)) DESC \
             LIMIT 1) \
         WHERE i.job_id=? AND i.status='done' AND COALESCE(i.copy_of,0)=0 \
           AND i.comp_at IS NULL \
         ORDER BY i.id";
    let sql = if only_unmeasured { UNMEASURED_SQL } else { SQL };
    Ok(rows(&lock(&d.reader), sql, [job])?
        .iter()
        .filter_map(frame_of)
        .collect())
}

fn frame_of(value: &Value) -> Option<Frame> {
    let id = value["id"].as_i64()?;
    // NULL only on the unmeasured-only pass: an empty path is skipped (and
    // stamped attempted) by `one`, like a thumbnail file that is gone.
    let thumb = value["thumb_path"].as_str().unwrap_or_default().to_string();
    let (width, height) = (value["width"].as_f64()?, value["height"].as_f64()?);
    let subject = match (
        value["x1"].as_f64(),
        value["y1"].as_f64(),
        value["x2"].as_f64(),
        value["y2"].as_f64(),
    ) {
        (Some(x1), Some(y1), Some(x2), Some(y2)) if width > 0.0 && height > 0.0 => {
            let (x1, x2) = (x1.min(x2), x1.max(x2));
            let (y1, y2) = (y1.min(y2), y1.max(y2));
            Some([
                (x1 / width).clamp(0.0, 1.0),
                (y1 / height).clamp(0.0, 1.0),
                (x2 / width).clamp(0.0, 1.0),
                (y2 / height).clamp(0.0, 1.0),
            ])
        }
        _ => None,
    };
    Some(Frame { id, thumb, subject })
}

/// Decode one thumbnail and measure it. A missing or unreadable file is
/// skipped; a measurement that panics or comes back non-finite is failed, so a
/// bad frame is counted rather than taking the pass down with it.
fn one(frame: &Frame) -> Outcome {
    let path = Path::new(&frame.thumb);
    if !path.is_file() {
        return Outcome::Skipped(frame.id);
    }
    let Ok(image) = Rgb::open(path) else {
        return Outcome::Skipped(frame.id);
    };
    match catch_unwind(AssertUnwindSafe(|| {
        composition::measure(&image, frame.subject)
    })) {
        Ok(value) if finite(&value) => Outcome::Measured {
            id: frame.id,
            value,
        },
        _ => Outcome::Failed(frame.id),
    }
}

fn finite(c: &composition::Composition) -> bool {
    [
        c.placement,
        c.balance_x,
        c.balance_y,
        c.symmetry,
        c.clutter,
        c.subject_share,
    ]
    .iter()
    .all(|v| v.is_finite())
}

/// Store one batch in a single transaction. Every column is rewritten, so a
/// re-run overwrites an older measurement instead of keeping it. Frames that
/// were skipped or failed keep their value columns and get only the
/// `comp_at` attempt stamp, so the unmeasured-only pass does not retry them
/// until something about the frame changes.
fn write(
    d: &Desktop,
    pending: &[(i64, composition::Composition)],
    attempted: &[i64],
    at: f64,
) -> Result<()> {
    let db = lock(&d.db);
    let tx = db.unchecked_transaction().map_err(err)?;
    for id in attempted {
        tx.execute("UPDATE images SET comp_at=?1 WHERE id=?2", params![at, id])
            .map_err(err)?;
    }
    for (id, c) in pending {
        tx.execute(
            "UPDATE images SET comp_placement=?1, comp_mode=?2, comp_balance_x=?3, \
             comp_balance_y=?4, comp_symmetry=?5, comp_clutter=?6, comp_lines=?7, \
             comp_subject_share=?8, comp_at=?9 WHERE id=?10",
            params![
                c.placement,
                c.mode,
                c.balance_x,
                c.balance_y,
                c.symmetry,
                c.clutter,
                c.lines,
                c.subject_share,
                at,
                id
            ],
        )
        .map_err(err)?;
    }
    tx.commit().map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Command;
    use crate::testkit::Lib;
    use std::time::Duration;

    /// A 64x64 JPEG thumbnail: grey road with a bright block where the subject
    /// sits. The pass measures the picture, not the box, so any real image will
    /// do; this one gives the line and symmetry detectors an edge to find.
    fn thumbnail(lib: &Lib, name: &str) -> String {
        let (w, h) = (64u32, 64u32);
        let mut data = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                let subject = (10..54).contains(&x) && (18..46).contains(&y);
                data.extend(if subject {
                    [220u8, 210, 60]
                } else {
                    [70, 85, 95]
                });
            }
        }
        let path = lib.root.join(name);
        image::RgbImage::from_raw(w, h, data)
            .unwrap()
            .save(&path)
            .unwrap();
        path.to_string_lossy().into_owned()
    }

    /// Run the command and wait for the background task to end.
    fn run(lib: &Lib) -> Value {
        lib.run("composition", json!({"jobId": lib.job})).unwrap();
        lib.wait_idle();
        lib.task("Measuring composition")
    }

    /// The eight columns plus `comp_at`, all of them non-null.
    type Row = (f64, String, f64, f64, f64, f64, i64, f64, f64);
    fn columns(lib: &Lib, id: i64) -> Row {
        lib.db()
            .query_row(
                "SELECT comp_placement,comp_mode,comp_balance_x,comp_balance_y,comp_symmetry,\
                 comp_clutter,comp_lines,comp_subject_share,comp_at FROM images WHERE id=?",
                [id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                    ))
                },
            )
            .unwrap()
    }

    #[test]
    fn a_frame_with_a_subject_gets_every_column_and_the_box_share() {
        let lib = Lib::new("composition-subject");
        let frame = lib.frame("1.jpg", None);
        let thumb = thumbnail(&lib, "thumb-1.jpg");
        lib.sql(
            "UPDATE images SET thumb_path=? WHERE id=?",
            params![thumb, frame],
        );
        // The testkit box is 1000,1000..3000,2000 on a 6000x4000 frame.
        lib.detection(frame, "vehicle", 0.9);

        let task = run(&lib);
        assert_eq!(task["state"], "done", "{task}");

        let (placement, mode, bx, by, symmetry, clutter, lines, share, at) = columns(&lib, frame);
        assert!((0.0..=1.0).contains(&placement), "{placement}");
        assert!(
            ["centre", "thirds", "phi"].contains(&mode.as_str()),
            "{mode}"
        );
        assert!((-1.0..=1.0).contains(&bx), "{bx}");
        assert!((-1.0..=1.0).contains(&by), "{by}");
        assert!((0.0..=1.0).contains(&symmetry), "{symmetry}");
        assert!((0.0..=1.0).contains(&clutter), "{clutter}");
        assert!((0..=8).contains(&lines), "{lines}");
        assert!(
            (share - 2000.0 * 1000.0 / (6000.0 * 4000.0)).abs() < 0.01,
            "the subject share is the box's area: {share}"
        );
        assert!(at > 0.0, "{at}");
        assert!(
            task["detail"]
                .as_str()
                .is_some_and(|d| d.starts_with("1 measured · 0 skipped · 0 failed")),
            "{task}"
        );
    }

    #[test]
    fn a_frame_without_a_subject_is_still_measured_for_the_whole_picture() {
        let lib = Lib::new("composition-no-subject");
        let frame = lib.frame("1.jpg", None);
        let thumb = thumbnail(&lib, "thumb-1.jpg");
        lib.sql(
            "UPDATE images SET thumb_path=? WHERE id=?",
            params![thumb, frame],
        );

        let task = run(&lib);
        assert_eq!(task["state"], "done", "{task}");

        let (_, _, _, _, _, clutter, _, share, _) = columns(&lib, frame);
        assert!(share <= f64::EPSILON, "no box means no share: {share}");
        assert!((0.0..=1.0).contains(&clutter), "{clutter}");
    }

    #[test]
    fn a_frame_whose_thumbnail_is_gone_is_skipped_not_failed() {
        let lib = Lib::new("composition-missing");
        let gone = lib.frame("gone.jpg", None);
        lib.sql(
            "UPDATE images SET thumb_path=? WHERE id=?",
            params![lib.root.join("no-such-thumb.jpg").to_string_lossy(), gone],
        );
        let good = lib.frame("1.jpg", None);
        let thumb = thumbnail(&lib, "thumb-1.jpg");
        lib.sql(
            "UPDATE images SET thumb_path=? WHERE id=?",
            params![thumb, good],
        );
        lib.detection(good, "vehicle", 0.9);

        let task = run(&lib);
        assert_eq!(task["state"], "done", "{task}");
        let detail = task["detail"].as_str().unwrap_or_default();
        assert!(
            detail.starts_with("1 measured · 1 skipped · 0 failed"),
            "{detail}"
        );
        assert!(
            lib.one::<Option<f64>>("SELECT comp_placement FROM images WHERE id=?", [gone])
                .is_none(),
            "a missing thumbnail leaves the frame unmeasured"
        );
        assert!(
            lib.one::<Option<f64>>("SELECT comp_placement FROM images WHERE id=?", [good])
                .is_some(),
            "one missing file does not stop the rest"
        );
    }

    #[test]
    fn a_second_run_rewrites_the_same_rows_and_refreshes_comp_at() {
        fn count(lib: &Lib) -> (i64, f64) {
            lib.db()
                .query_row(
                    "SELECT count(*), max(comp_at) FROM images WHERE job_id=? AND comp_placement IS NOT NULL",
                    [lib.job],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap()
        }

        let lib = Lib::new("composition-again");
        let frame = lib.frame("1.jpg", None);
        let thumb = thumbnail(&lib, "thumb-1.jpg");
        lib.sql(
            "UPDATE images SET thumb_path=? WHERE id=?",
            params![thumb, frame],
        );
        lib.detection(frame, "vehicle", 0.9);

        run(&lib);
        let (rows, first) = count(&lib);
        assert_eq!(rows, 1);
        std::thread::sleep(Duration::from_millis(30));
        run(&lib);
        let (again, second) = count(&lib);
        assert_eq!(again, rows, "a re-run adds no rows");
        assert!(second > first, "comp_at is refreshed: {first} -> {second}");
    }

    #[test]
    fn the_review_payload_carries_the_composition_columns() {
        let lib = Lib::new("composition-review");
        let frame = lib.frame("1.jpg", None);
        lib.sql(
            "UPDATE images SET comp_placement=0.625, comp_mode='thirds', comp_balance_x=0.125, \
             comp_balance_y=-0.25, comp_symmetry=0.5, comp_clutter=0.375, comp_lines=3, \
             comp_subject_share=0.25, comp_at=1700000000.5 WHERE id=?",
            [frame],
        );

        let review = lib.run("review", json!({"jobId": lib.job})).unwrap();
        let shown = &review["frames"][0];
        assert_eq!(shown["id"].as_i64(), Some(frame));
        assert_eq!(shown["comp_placement"].as_f64(), Some(0.625));
        assert_eq!(shown["comp_mode"], "thirds");
        assert_eq!(shown["comp_balance_x"].as_f64(), Some(0.125));
        assert_eq!(shown["comp_balance_y"].as_f64(), Some(-0.25));
        assert_eq!(shown["comp_symmetry"].as_f64(), Some(0.5));
        assert_eq!(shown["comp_clutter"].as_f64(), Some(0.375));
        assert_eq!(shown["comp_lines"].as_i64(), Some(3));
        assert_eq!(shown["comp_subject_share"].as_f64(), Some(0.25));
        assert_eq!(shown["comp_at"].as_f64(), Some(1700000000.5));
    }

    /// Poll `f` until it holds or the wait runs out (a shared machine can
    /// hold a background thread for a while).
    fn wait_until(f: impl Fn() -> bool) -> bool {
        for _ in 0..1200 {
            if f() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        false
    }

    fn comp_at(lib: &Lib, id: i64) -> Option<f64> {
        lib.one("SELECT comp_at FROM images WHERE id=?", [id])
    }

    /// A done frame with its thumbnail on disk and one detection, unmeasured.
    fn measured_frame(lib: &Lib, name: &str) -> i64 {
        let frame = lib.frame(name, None);
        let thumb = thumbnail(lib, &format!("thumb-{name}"));
        lib.sql(
            "UPDATE images SET thumb_path=? WHERE id=?",
            params![thumb, frame],
        );
        lib.detection(frame, "vehicle", 0.9);
        frame
    }

    fn job_status(lib: &Lib) -> String {
        lib.one("SELECT status FROM jobs WHERE id=?", [lib.job])
    }

    /// Wait for a scan dispatch to leave the finishing thread.
    fn wait_scan_idle(lib: &Lib) {
        assert!(
            wait_until(|| !lib.d().scanning() && job_status(lib) != "scanning"),
            "the scan did not finish (status {})",
            job_status(lib)
        );
    }

    /// How many hub tasks carry `label` as a prefix.
    fn task_count(lib: &Lib, label: &str) -> usize {
        lib.d().status()["tasks"]
            .as_array()
            .map(|tasks| {
                tasks
                    .iter()
                    .filter(|t| t["label"].as_str().is_some_and(|l| l.starts_with(label)))
                    .count()
            })
            .unwrap_or_default()
    }

    fn set_resume_stage(lib: &Lib, word: &str) {
        let stored: String = lib.one("SELECT settings_json FROM jobs WHERE id=?", [lib.job]);
        let mut map: serde_json::Map<String, Value> =
            serde_json::from_str(&stored).unwrap_or_default();
        map.insert("native_resume_stage".into(), json!(word));
        lib.sql(
            "UPDATE jobs SET settings_json=? WHERE id=?",
            params![Value::Object(map).to_string(), lib.job],
        );
    }

    #[test]
    fn a_finished_scan_measures_composition_for_every_done_frame() {
        let lib = Lib::new("composition-scan-finish");
        let a = measured_frame(&lib, "a.jpg");
        let b = measured_frame(&lib, "b.jpg");

        lib.run("scan", json!({"jobId": lib.job})).unwrap();
        wait_scan_idle(&lib);

        assert_eq!(job_status(&lib), "done");
        for frame in [a, b] {
            assert!(
                comp_at(&lib, frame).is_some_and(|at| at > 0.0),
                "frame {frame} was measured by the finished scan"
            );
            assert!(
                lib.one::<Option<f64>>("SELECT comp_placement FROM images WHERE id=?", [frame])
                    .is_some(),
                "frame {frame} carries composition values"
            );
        }
    }

    #[test]
    fn a_resumed_scan_from_after_grouping_still_measures_composition() {
        let lib = Lib::new("composition-resume-tail");
        let frame = measured_frame(&lib, "a.jpg");
        // A resume that starts at Identify never re-runs grouping.
        set_resume_stage(&lib, "identify");

        lib.run("scan", json!({"jobId": lib.job})).unwrap();
        wait_scan_idle(&lib);

        assert!(
            comp_at(&lib, frame).is_some_and(|at| at > 0.0),
            "resuming after Group still measures composition"
        );
    }

    #[test]
    fn opening_an_old_album_measures_composition_once_and_only_once() {
        let lib = Lib::new("composition-review-open");
        let frame = measured_frame(&lib, "a.jpg");

        // Opening the album in Review (twice, while the quiet pass runs)
        // starts one background measurement and never blocks the read.
        lib.d().review_data(lib.job).unwrap();
        lib.d().review_data(lib.job).unwrap();
        assert!(
            wait_until(|| comp_at(&lib, frame).is_some()),
            "the quiet pass measured the frame"
        );
        let first = comp_at(&lib, frame).unwrap();
        assert_eq!(task_count(&lib, "Measuring composition"), 1);

        // Later opens find nothing left to measure: no new pass, no rewrite.
        lib.d().review_data(lib.job).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(task_count(&lib, "Measuring composition"), 1);
        assert_eq!(comp_at(&lib, frame), Some(first));
    }

    #[test]
    fn a_missing_thumbnail_gets_one_composition_attempt_and_no_label() {
        let lib = Lib::new("composition-missing-once");
        let gone = lib.frame("gone.jpg", None);
        lib.sql(
            "UPDATE images SET thumb_path=? WHERE id=?",
            params![lib.root.join("no-such-thumb.jpg").to_string_lossy(), gone],
        );
        let good = measured_frame(&lib, "good.jpg");

        lib.d().review_data(lib.job).unwrap();
        assert!(
            wait_until(|| comp_at(&lib, good).is_some() && comp_at(&lib, gone).is_some()),
            "both frames were attempted exactly once"
        );
        assert!(
            lib.one::<Option<f64>>("SELECT comp_placement FROM images WHERE id=?", [gone])
                .is_none(),
            "no thumbnail, no made-up measurement"
        );

        lib.d().review_data(lib.job).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(
            task_count(&lib, "Measuring composition"),
            1,
            "a skipped frame is not retried on the next open"
        );
    }

    #[test]
    fn measuring_composition_never_touches_ratings_picks_or_rejects() {
        let lib = Lib::new("composition-decisions-untouched");
        let frame = measured_frame(&lib, "a.jpg");
        let det = lib.one::<i64>("SELECT id FROM detections WHERE image_id=?", [frame]);
        lib.sql(
            "UPDATE images SET rating=0.42,stars=4,picked=1,burst_pick=1,taste=0.7 WHERE id=?",
            [frame],
        );
        lib.sql(
            "UPDATE detections SET stars=5,burst_pick=1,rejected=0,cull_reason='hand kept' WHERE id=?",
            [det],
        );
        let image_before: (Option<f64>, Option<i64>, i64, i64, Option<i64>, Option<f64>) = lib
            .db()
            .query_row(
                "SELECT rating,stars,rejected,picked,burst_pick,taste FROM images WHERE id=?",
                [frame],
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
        let det_before: (Option<i64>, Option<i64>, i64, Option<String>) = lib
            .db()
            .query_row(
                "SELECT stars,burst_pick,rejected,cull_reason FROM detections WHERE id=?",
                [det],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();

        lib.d().review_data(lib.job).unwrap();
        assert!(
            wait_until(|| comp_at(&lib, frame).is_some()),
            "the frame was measured"
        );

        let image_after: (Option<f64>, Option<i64>, i64, i64, Option<i64>, Option<f64>) = lib
            .db()
            .query_row(
                "SELECT rating,stars,rejected,picked,burst_pick,taste FROM images WHERE id=?",
                [frame],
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
        let det_after: (Option<i64>, Option<i64>, i64, Option<String>) = lib
            .db()
            .query_row(
                "SELECT stars,burst_pick,rejected,cull_reason FROM detections WHERE id=?",
                [det],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(image_after, image_before, "frame decisions are untouched");
        assert_eq!(det_after, det_before, "subject decisions are untouched");
    }

    #[test]
    fn stop_during_composition_leaves_the_scan_stopped_and_resumable() {
        let lib = Lib::new("composition-stop");
        let frame = measured_frame(&lib, "a.jpg");
        // Pausing Pick parks the composition pass at its first boundary:
        // the neighbouring whole-album step it sits beside.
        lib.run("stage_pause", json!({"jobId": lib.job, "stage": "pick"}))
            .unwrap();
        lib.run("scan", json!({"jobId": lib.job})).unwrap();
        assert!(
            wait_until(|| {
                lib.d().status()["tasks"].as_array().is_some_and(|tasks| {
                    tasks.iter().any(|t| {
                        t["label"]
                            .as_str()
                            .is_some_and(|l| l.starts_with("Measuring composition"))
                            && t["state"].as_str() == Some("paused")
                    })
                })
            }),
            "the composition pass parked on the paused Pick stage"
        );

        lib.run("stop", json!({})).unwrap();
        wait_scan_idle(&lib);

        assert_eq!(job_status(&lib), "stopped", "Stop wins over a quiet pass");
        let stored: String = lib.one("SELECT settings_json FROM jobs WHERE id=?", [lib.job]);
        let map: serde_json::Map<String, Value> = serde_json::from_str(&stored).unwrap();
        assert_eq!(
            map["native_resume_stage"].as_str(),
            Some("pick"),
            "the resume stage is kept, not advanced past composition"
        );

        // Resuming runs composition to completion.
        lib.run(
            "stage_pause",
            json!({"jobId": lib.job, "stage": "pick", "paused": false}),
        )
        .unwrap();
        lib.run("scan", json!({"jobId": lib.job})).unwrap();
        wait_scan_idle(&lib);
        assert_eq!(job_status(&lib), "done");
        assert!(
            comp_at(&lib, frame).is_some_and(|at| at > 0.0),
            "the resumed scan measured composition"
        );
    }

    /// A `FrameResult` carrying one subject, for the persist/replace tests.
    fn frame_with_subject(lib: &Lib, bbox: [f64; 4]) -> crate::FrameResult {
        crate::FrameResult {
            path: lib.root.join("a.jpg"),
            camera: String::new(),
            taken: None,
            size: (6000, 4000),
            subjects: vec![crate::Subject {
                class: "car",
                conf: 0.9,
                bbox,
                sharpness: 0.9,
                panning: false,
                sharp_end: "subject",
                rating: 0.9,
                stars: 4,
                cull_reason: String::new(),
                features: vec![0.9],
                heuristic: 0.9,
                region_type: "vehicle",
                quality: None,
                cut_sides: 0,
                subject_frac: 0.2,
                lead_room: None,
                framing_score: None,
                bystander: false,
                af_bystander: false,
            }],
            whole: None,
            stars: 0,
            thumb: conrod_vision::imageops::Rgb::new(1, 1, vec![0, 0, 0]),
            rating: 0.9,
            exposure: None,
            census: Default::default(),
            flaw: None,
            exif: Default::default(),
            lens: None,
            file_size: 0,
            level: None,
            buck: None,
            whole_raw: None,
            pan_share: None,
            af: None,
            af_sharpness: None,
            thumb_saved: true,
            dealer_tag: None,
        }
    }

    #[test]
    fn replaced_detections_invalidate_and_are_measured_again() {
        let lib = Lib::new("composition-replaced");
        let frame = measured_frame(&lib, "a.jpg");
        // The canonical thumbnail persist_frame writes beside the first one.
        let canonical = lib.root.join(format!("cache/native/thumb-{frame}.jpg"));
        std::fs::create_dir_all(canonical.parent().unwrap()).unwrap();
        std::fs::copy(lib.root.join("thumb-a.jpg"), &canonical).unwrap();
        lib.sql(
            "UPDATE images SET thumb_path=? WHERE id=?",
            params![canonical.to_string_lossy(), frame],
        );

        run(&lib);
        let (_, _, _, _, _, _, _, share, at) = columns(&lib, frame);
        assert!(at > 0.0);
        assert!(
            (share - 2000.0 * 1000.0 / (6000.0 * 4000.0)).abs() < 0.01,
            "first measurement reads the first box: {share}"
        );

        // A re-detect replaces the frame's detections through the scan's own
        // writer, with a box twice the area.
        let mut f = frame_with_subject(&lib, [1000.0, 1000.0, 3000.0, 3000.0]);
        f.path = lib.root.join("a.jpg");
        let cfg = crate::operations::settings(lib.d(), lib.job).unwrap();
        lib.d().persist_frame(lib.job, &f, &cfg, false).unwrap();
        assert_eq!(
            comp_at(&lib, frame),
            None,
            "replaced detections clear the old measurement"
        );

        lib.d().review_data(lib.job).unwrap();
        assert!(
            wait_until(|| comp_at(&lib, frame).is_some()),
            "the frame is measured again after its detections changed"
        );
        let (_, _, _, _, _, _, _, share, _) = columns(&lib, frame);
        assert!(
            (share - 2000.0 * 2000.0 / (6000.0 * 4000.0)).abs() < 0.01,
            "the new measurement reads the new box: {share}"
        );
    }

    #[test]
    fn the_command_takes_a_positive_job_id() {
        assert!(matches!(
            Command::parse("composition", json!({"jobId": 2})),
            Ok(Command::Composition(_))
        ));
        assert!(Command::parse("composition", json!({})).is_err());
        assert!(Command::parse("composition", json!({"jobId": 0})).is_err());
    }
}
