//! Watching a folder: the engine's half.
//!
//! `conrod_io::watch::Watcher` answers "which files are new and finished being
//! written". This decides what to do about them: add them to the album and resume
//! it, the way a card still copying while the shoot is packed up needs. A watch is
//! a resume that happens on its own; nothing here scans anything itself.

use crate::commands::WatchArgs;
use crate::desktop::Desktop;
use crate::lock;
use crate::now;
use conrod_io::watch::{self, Watcher};
use rusqlite::OptionalExtension;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const DEFAULT_INTERVAL: f64 = 60.0;
/// Where a watch is remembered in `settings.json` (the Python app's key and field
/// names, so one library can be opened by either app).
const SETTING: &str = "watch";

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchStatus {
    pub active: bool,
    pub folder: Option<String>,
    pub job_id: Option<i64>,
    pub recursive: bool,
    pub interval: f64,
    /// Frames handed to the album since the watch was turned on.
    pub added: u64,
    /// Unix seconds of the last look at the folder.
    pub checked: Option<f64>,
    pub message: String,
}

/// What the desktop holds: the public status, and the handle to end the loop.
#[derive(Default)]
pub struct Watching {
    status: WatchStatus,
    running: Option<(Arc<AtomicBool>, std::thread::Thread)>,
}

impl Watching {
    pub(crate) fn stop(&mut self) {
        if let Some((flag, thread)) = self.running.take() {
            flag.store(true, Ordering::Release);
            thread.unpark(); // interruptible: turning it off is immediate
        }
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn status(d: &Desktop) -> Value {
    json!(lock(&d.watching).status)
}

/// Turn folder monitoring on or off.
pub fn set(d: &Arc<Desktop>, a: &WatchArgs) -> Result<Value, String> {
    if !a.active {
        {
            let mut w = lock(&d.watching);
            w.stop();
            w.status = WatchStatus::default();
        }
        forget(d);
        return Ok(status(d));
    }
    let job = a
        .job_id
        .ok_or("A watch continues an album, so it needs one")?;
    // The folder defaults to the album's own, so the UI need only say which album.
    let root: Option<String> = d
        .reader
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .query_row("SELECT root FROM jobs WHERE id=?", [job], |r| r.get(0))
        .optional()
        .map_err(|e| e.to_string())?;
    if root.is_none() {
        return Err("That album no longer exists".into());
    }
    let folder = a
        .path
        .clone()
        .or(root)
        .ok_or("That album no longer exists")?;
    // Spelled as a scan stores it: `D:\Work` and `d:/work` must compare equal
    // against what the album holds.
    let opened =
        crate::spelling::open_folder(Path::new(&folder)).map_err(|_| "Not a folder".to_string())?;
    if !opened.is_dir() {
        return Err("Not a folder".into());
    }
    let folder = opened.settle(&lock(&d.reader))?.root;
    if a.interval
        .is_some_and(|n| !n.is_finite() || !(0.0..=86400.0).contains(&n))
    {
        return Err("Watch interval must be between 0 and 86400 seconds".into());
    }
    let interval = a
        .interval
        .unwrap_or(DEFAULT_INTERVAL)
        .max(watch::MIN_INTERVAL.as_secs_f64());
    let recursive = a.recursive.unwrap_or(true);
    start(d, folder.clone(), job, recursive, interval);
    {
        let mut settings = lock(&d.settings);
        // Remembered so a watch survives closing the app: the copy is still
        // running and Conrod is not.
        settings.extra.insert(
            SETTING.into(),
            json!({"path": folder, "job_id": job, "recursive": recursive, "interval": interval}),
        );
        settings
            .save(&d.root.join("settings.json"))
            .map_err(|e| e.to_string())?;
    }
    Ok(status(d))
}

/// Resume the watch the last session left on. An album that is gone ends it.
pub fn restore(d: &Arc<Desktop>) {
    let saved = lock(&d.settings).extra.get(SETTING).cloned();
    let Some(saved) = saved else { return };
    let (Some(path), Some(job)) = (saved["path"].as_str(), saved["job_id"].as_i64()) else {
        return forget(d);
    };
    if !album_exists(d, job) {
        return forget(d);
    }
    start(
        d,
        PathBuf::from(path),
        job,
        saved["recursive"].as_bool().unwrap_or(true),
        saved["interval"]
            .as_f64()
            .filter(|n| n.is_finite())
            .unwrap_or(DEFAULT_INTERVAL)
            .clamp(watch::MIN_INTERVAL.as_secs_f64(), 86400.0),
    );
}

fn start(d: &Arc<Desktop>, folder: PathBuf, job: i64, recursive: bool, interval: f64) {
    if d.quit_requested() {
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let weak = Arc::downgrade(d);
    let handle = {
        let (stop, folder) = (stop.clone(), folder.clone());
        std::thread::spawn(move || run(weak, Watcher::new(folder, recursive), job, interval, stop))
    };
    let mut w = lock(&d.watching);
    w.stop(); // one loop per folder: two would both try to resume the same album
    w.running = Some((stop, handle.thread().clone()));
    w.status = WatchStatus {
        active: true,
        folder: Some(folder.to_string_lossy().into_owned()),
        job_id: Some(job),
        recursive,
        interval,
        message: "waiting".into(),
        ..WatchStatus::default()
    };
    d.hub
        .note(format!("watch: monitoring {}", folder.display()));
}

/// Take a watch out of `settings.json` as well as out of memory. Otherwise it comes
/// straight back on the next launch, rescanning an album that is long gone.
fn forget(d: &Desktop) {
    let mut settings = lock(&d.settings);
    if settings.extra.remove(SETTING).is_some() {
        let _ = settings.save(&d.root.join("settings.json"));
    }
}

fn album_exists(d: &Desktop, job: i64) -> bool {
    match d
        .reader
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .query_row("SELECT 1 FROM jobs WHERE id=?", [job], |_| Ok(()))
        .optional()
    {
        Ok(found) => found.is_some(),
        // Not knowing is not proof it is gone, and ending a watch on a locked
        // database would be worse than one wasted pass.
        Err(_) => true,
    }
}

/// The frames an album already holds, in the watcher's spelling.
fn known(d: &Desktop, job: i64) -> HashSet<String> {
    let db = lock(&d.reader);
    let Ok(mut stmt) = db.prepare("SELECT path FROM images WHERE job_id=?") else {
        return HashSet::new();
    };
    stmt.query_map([job], |r| r.get::<_, String>(0))
        .map(|rows| {
            rows.flatten()
                .map(|p| watch::key(std::path::Path::new(&p)))
                .collect()
        })
        .unwrap_or_default()
}

/// Apply `change` to the public status, but only while `stop` is still the current
/// watch: a loop that was turned off must not write over its successor.
fn update(d: &Desktop, stop: &Arc<AtomicBool>, change: impl FnOnce(&mut WatchStatus)) {
    let mut w = lock(&d.watching);
    if w.running
        .as_ref()
        .is_some_and(|(flag, _)| Arc::ptr_eq(flag, stop))
    {
        change(&mut w.status);
    }
}

fn run(
    weak: std::sync::Weak<Desktop>,
    mut watcher: Watcher,
    job: i64,
    interval: f64,
    stop: Arc<AtomicBool>,
) {
    let started = Instant::now();
    let mut owed = false;
    let mut reported_skipped: HashSet<PathBuf> = HashSet::new();
    loop {
        if stop.load(Ordering::Acquire) {
            return;
        }
        std::thread::park_timeout(Duration::from_secs_f64(interval));
        if stop.load(Ordering::Acquire) {
            return;
        }
        let Some(d) = weak.upgrade() else {
            return;
        };
        if d.quit_requested() {
            return;
        }
        if d.scanning() {
            continue; // a scan is using the folder
        }
        // Deleted albums were the whole of a real runaway in the Python app: with
        // the job gone every frame looked new on every pass, and a fresh full scan
        // started once a minute for ever. A watch with nothing to add to is
        // finished, not idle.
        if !album_exists(&d, job) {
            let mut w = lock(&d.watching);
            if w.running
                .as_ref()
                .is_some_and(|(flag, _)| Arc::ptr_eq(flag, &stop))
            {
                w.running = None;
                w.status = WatchStatus {
                    message: "The album this was watching has been deleted, so watching stopped"
                        .into(),
                    ..WatchStatus::default()
                };
                drop(w);
                d.hub
                    .note("watch: the album was deleted, so watching stopped");
                forget(&d);
            }
            return;
        }
        let found = watcher.poll(&known(&d, job), started.elapsed());
        update(&d, &stop, |s| s.checked = Some(now()));
        let mut n = 0usize;
        if !found.is_empty() {
            match add(&d, job, &found) {
                Err(e) => {
                    d.hub.note(format!("watch: {e}"));
                    update(&d, &stop, |s| s.message = e);
                    continue; // not in the album, so offered again next pass
                }
                Ok(outcome) => {
                    n = outcome.added;
                    if outcome.added > 0 {
                        owed = true;
                    }
                    // Left-out names are said once, however often the
                    // folder offers them again.
                    let fresh = newly_skipped(&mut reported_skipped, &outcome.skipped);
                    if !fresh.is_empty() {
                        let message = skipped_message(&fresh);
                        d.hub.note(format!("watch: {message}"));
                        update(&d, &stop, move |s| s.message = message);
                    }
                }
            }
        }
        // Frames that are in the album but not yet scanned stay owed a resume until
        // one starts: the album may have been busy when they arrived.
        if owed {
            match d.resume_album(job) {
                Ok(()) => {
                    owed = false;
                    d.hub.note("watch: new frames, continuing the album");
                    update(&d, &stop, |s| {
                        s.added += n as u64;
                        s.message = format!("{n} new frame{}", if n == 1 { "" } else { "s" });
                    });
                }
                Err(e) => {
                    d.hub
                        .note(format!("watch: could not continue the album: {e}"));
                    update(&d, &stop, |s| s.added += n as u64);
                }
            }
        }
    }
}

/// What one watched batch did: how many photos joined the album, and
/// which found photos were left out because their names are not valid
/// UTF-8 (paths are stored as UTF-8 text, so those can never be stored
/// exactly; the rest of the batch goes on without them).
struct AddOutcome {
    added: usize,
    skipped: Vec<PathBuf>,
}

fn add(d: &Desktop, job: i64, found: &[PathBuf]) -> Result<AddOutcome, String> {
    let (storable, skipped): (Vec<&PathBuf>, Vec<&PathBuf>) =
        found.iter().partition(|path| path.to_str().is_some());
    let mut skipped: Vec<&PathBuf> = skipped;
    skipped.dedup();
    let skipped: Vec<PathBuf> = skipped.into_iter().cloned().collect();
    if storable.is_empty() {
        return Ok(AddOutcome { added: 0, skipped });
    }
    let storable: Vec<PathBuf> = storable.into_iter().cloned().collect();
    let added = storable.len();
    let db = lock(&d.db);
    let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
    // Frames a watch finds join the newest session, unless four hours or
    // more passed since photos last arrived: the boundary only moves then,
    // in the same transaction that adds the frames.
    let prior_max = crate::desktop::max_image_id(&tx, job)?;
    conrod_store::add_images(&tx, job, &storable).map_err(|e| e.to_string())?;
    crate::desktop::set_watcher_newest_boundary(&tx, job, prior_max, crate::now())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(AddOutcome { added, skipped })
}

/// The skipped photos not yet said out loud: each bad name is said once,
/// however many passes offer it again.
fn newly_skipped(reported: &mut HashSet<PathBuf>, skipped: &[PathBuf]) -> Vec<PathBuf> {
    skipped
        .iter()
        .filter(|path| reported.insert((*path).clone()))
        .cloned()
        .collect()
}

/// The one message for a batch's fresh left-out photos.
fn skipped_message(fresh: &[PathBuf]) -> String {
    let names: Vec<String> = fresh
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    if fresh.len() == 1 {
        format!(
            "Left out {}: its name is not valid UTF-8. Rename it to a UTF-8 name and it will be picked up",
            names[0]
        )
    } else {
        format!(
            "Left out {} photos: their names are not valid UTF-8 ({}). Rename them to UTF-8 names and they will be picked up",
            fresh.len(),
            names.join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Desktop;
    use crate::testkit::Lib;
    use rusqlite::params;
    use serde_json::{Map, Value};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    fn scratch_library() -> (PathBuf, Arc<Desktop>, i64) {
        static N: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "conrod-watcher-session-{}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed),
            crate::now() as i64
        ));
        let photos = root.join("photos");
        std::fs::create_dir_all(&photos).unwrap();
        let desktop = Desktop::open(root.clone()).unwrap();
        let job = {
            let db = lock(&desktop.db);
            let job = conrod_store::create_job(
                &db,
                &photos,
                Some("Watch"),
                &json!({ "newest_session_after_id": 1 }),
            )
            .unwrap();
            let paths: Vec<PathBuf> = ["a.CR3", "b.CR3", "c.CR3"]
                .iter()
                .map(|name| photos.join(name))
                .collect();
            conrod_store::add_images(&db, job, &paths).unwrap();
            job
        };
        (root, desktop, job)
    }

    fn album_map(desktop: &Desktop, job: i64) -> Map<String, Value> {
        let db = lock(&desktop.db);
        let stored: String = db
            .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
                r.get(0)
            })
            .unwrap();
        serde_json::from_str(&stored).unwrap()
    }

    fn set_album_key(desktop: &Desktop, job: i64, key: &str, value: Value) {
        let db = lock(&desktop.db);
        let stored: String = db
            .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
                r.get(0)
            })
            .unwrap();
        let mut map: Map<String, Value> = serde_json::from_str(&stored).unwrap();
        map.insert(key.into(), value);
        db.execute(
            "UPDATE jobs SET settings_json=? WHERE id=?",
            (serde_json::to_string(&map).unwrap(), job),
        )
        .unwrap();
    }

    fn boundary_and_arrival(desktop: &Desktop, job: i64) -> (i64, Option<f64>) {
        let map = album_map(desktop, job);
        (
            map.get("newest_session_after_id")
                .and_then(Value::as_i64)
                .unwrap_or(0),
            map.get("newest_session_last_arrival_at")
                .and_then(Value::as_f64),
        )
    }

    fn batch(desktop: &Desktop, job: i64, names: &[&str]) {
        let photos = {
            let db = lock(&desktop.db);
            let root: String = db
                .query_row("SELECT root FROM jobs WHERE id=?", [job], |r| r.get(0))
                .unwrap();
            PathBuf::from(root)
        };
        let found: Vec<PathBuf> = names.iter().map(|name| photos.join(name)).collect();
        add(desktop, job, &found).unwrap();
    }

    /// A watcher batch joins the newest session unless four hours or more
    /// passed since photos last arrived. The arrival time is stored on the
    /// album, so it survives a reopen; a clock that went backwards joins
    /// this batch, stamps now, and leaves the next batch to be judged
    /// normally. A manual import (through `set_newest_boundary`) always
    /// starts a new session and stamps now.
    #[test]
    fn watcher_batches_join_unless_four_hours_passed_since_the_last_arrival() {
        let (root, desktop, job) = scratch_library();
        let now = crate::now();
        set_album_key(
            &desktop,
            job,
            "newest_session_last_arrival_at",
            json!(now - 3600.0),
        );
        batch(&desktop, job, &["d.CR3", "e.CR3"]);
        let (boundary, arrival) = boundary_and_arrival(&desktop, job);
        assert_eq!(
            boundary, 1,
            "an hour since the last arrival joins the session"
        );
        assert!(
            arrival.is_some_and(|at| at > now - 3600.0 && at <= crate::now()),
            "the arrival moved to this batch: {arrival:?}"
        );
        batch(&desktop, job, &["f.CR3"]);
        assert_eq!(
            boundary_and_arrival(&desktop, job).0,
            1,
            "a batch right after the last one still joins"
        );

        // Four hours or more since the last arrival starts a new session.
        set_album_key(
            &desktop,
            job,
            "newest_session_last_arrival_at",
            json!(crate::now() - 14400.0),
        );
        batch(&desktop, job, &["g.CR3"]);
        assert_eq!(
            boundary_and_arrival(&desktop, job).0,
            6,
            "the boundary moved to everything before this batch"
        );

        // The clock going backwards (a stamp a year ahead, corrected)
        // still joins this batch, but the stamp becomes now, so the next
        // batch is judged normally instead of joining for a year.
        let future = crate::now() + 7200.0;
        set_album_key(
            &desktop,
            job,
            "newest_session_last_arrival_at",
            json!(future),
        );
        let before = crate::now();
        batch(&desktop, job, &["h.CR3"]);
        let (boundary, arrival) = boundary_and_arrival(&desktop, job);
        assert_eq!(boundary, 6, "a backwards clock starts no session");
        assert!(
            arrival.is_some_and(|at| at >= before && at <= crate::now()),
            "the stamp becomes now, not the corrected-from future: {arrival:?}"
        );
        // Judged normally from that stamp: four hours later starts a session.
        let stamped = arrival.unwrap();
        set_album_key(
            &desktop,
            job,
            "newest_session_last_arrival_at",
            json!(stamped - 14400.0),
        );
        batch(&desktop, job, &["i.CR3"]);
        assert_eq!(
            boundary_and_arrival(&desktop, job).0,
            8,
            "a batch four hours after the corrected stamp starts a session"
        );

        // A manual import always starts a new session, even inside the
        // break, and its stamp is now even if a future stamp stood there.
        set_album_key(
            &desktop,
            job,
            "newest_session_last_arrival_at",
            json!(future),
        );
        let before = crate::now();
        {
            let db = lock(&desktop.db);
            crate::desktop::set_newest_boundary(&db, job, 9).unwrap();
        }
        let (boundary, arrival) = boundary_and_arrival(&desktop, job);
        assert_eq!(boundary, 9, "a manual import always starts a new session");
        assert!(
            arrival.is_some_and(|at| at >= before && at <= crate::now()),
            "the manual stamp is now, not the future one: {arrival:?}"
        );

        // The stored arrival drives the decision after a reopen too.
        set_album_key(&desktop, job, "newest_session_after_id", json!(8));
        set_album_key(
            &desktop,
            job,
            "newest_session_last_arrival_at",
            json!(crate::now() - 14400.0),
        );
        drop(desktop);
        let desktop = Desktop::open(root.clone()).unwrap();
        batch(&desktop, job, &["j.CR3"]);
        assert_eq!(
            boundary_and_arrival(&desktop, job).0,
            9,
            "four hours since the stored arrival, across a reopen, starts a session"
        );
        drop(desktop);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// One file whose name is not valid UTF-8 must not stop the others in
    /// its batch from joining the album.
    #[cfg(unix)]
    #[test]
    fn a_non_utf8_name_does_not_stop_the_rest_of_the_batch() {
        use std::os::unix::ffi::OsStringExt;
        let (root, desktop, job) = scratch_library();
        let photos = root.join("photos");
        let mut bad_bytes = photos.as_os_str().as_encoded_bytes().to_vec();
        bad_bytes.extend_from_slice(b"/bad\xff.CR3");
        let bad = PathBuf::from(std::ffi::OsString::from_vec(bad_bytes));
        let found = vec![
            photos.join("good1.CR3"),
            bad.clone(),
            photos.join("good2.CR3"),
        ];
        let outcome = add(&desktop, job, &found).unwrap();
        assert_eq!(outcome.added, 2, "both good photos joined");
        assert_eq!(
            outcome.skipped,
            vec![bad.clone()],
            "only the bad name was left out"
        );
        // Said once, however often the folder offers it again.
        let mut reported = HashSet::new();
        let first = newly_skipped(&mut reported, &outcome.skipped);
        assert_eq!(first.len(), 1);
        assert!(
            newly_skipped(&mut reported, &outcome.skipped).is_empty(),
            "the same file is not said twice"
        );
        let message = skipped_message(&first);
        assert!(message.contains("bad"), "{message}");
        assert!(message.contains("not valid UTF-8"), "{message}");
        // A batch of only the bad name adds nothing and stamps nothing.
        let before = boundary_and_arrival(&desktop, job);
        let only_bad = add(&desktop, job, std::slice::from_ref(&bad)).unwrap();
        assert_eq!(only_bad.added, 0);
        assert_eq!(
            boundary_and_arrival(&desktop, job),
            before,
            "no arrival is stamped for a batch that added nothing"
        );
        let stored: Vec<String> = {
            let db = lock(&desktop.db);
            let mut stmt = db
                .prepare("SELECT path FROM images WHERE job_id=? ORDER BY path")
                .unwrap();
            stmt.query_map([job], |r| r.get::<_, String>(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        assert!(
            stored.iter().any(|path| path.ends_with("good1.CR3")),
            "the first good photo joined: {stored:?}"
        );
        assert!(
            stored.iter().any(|path| path.ends_with("good2.CR3")),
            "the photo after the bad name joined too: {stored:?}"
        );
        assert_eq!(stored.len(), 5, "three already held, two added: {stored:?}");
        drop(desktop);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A JPEG thumbnail the composition pass can decode.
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

    #[test]
    fn a_watched_frame_gets_its_composition_when_the_watch_resumes_the_album() {
        let lib = Lib::new("composition-watched");
        // The watch finds a new frame and hands it to the album.
        let found = lib.root.join("new.jpg");
        add(lib.d(), lib.job, std::slice::from_ref(&found)).unwrap();
        let image: i64 = lib.one(
            "SELECT id FROM images WHERE job_id=? AND path=?",
            params![lib.job, found.to_string_lossy()],
        );
        // The resumed scan reads it (persisted here as the scan would leave
        // it) and finishes through the same tail a watched resume takes.
        let thumb = thumbnail(&lib, "thumb-new.jpg");
        lib.sql(
            "UPDATE images SET status='done',width=6000,height=4000,thumb_path=? WHERE id=?",
            params![thumb, image],
        );
        lib.detection(image, "vehicle", 0.9);

        lib.d().resume_album(lib.job).unwrap();
        for _ in 0..1200 {
            if !lib.d().scanning() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }

        let at: Option<f64> = lib.one("SELECT comp_at FROM images WHERE id=?", [image]);
        assert!(
            at.is_some_and(|at| at > 0.0),
            "a watched/live-added frame is measured when its scan finishes"
        );
    }
}
