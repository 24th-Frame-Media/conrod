//! Application operations shared by Tauri and the CLI. Database writes and
//! scans stay here; the frontend receives data, never arbitrary SQL or paths.
use crate::commands::{Command, KnownArgs, MarkArgs, ScanArgs};
use crate::err;
use crate::lock;
use crate::now;
use crate::review_types::{
    self, attach_known, KnownMatch, KnownMatchCandidate, ReviewDetection, ReviewPayload,
};
use crate::verdict::{KEEPER, REJECTED};
use crate::{FrameResult, Scan};
use conrod_core::{
    profile::{ScanProfile, ShootPreset},
    settings::Settings,
    tasks::TaskHub,
};
use conrod_vision::{imageops::Rgb, similarity};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

pub type Result<T> = std::result::Result<T, String>;
/// The single number a counting query returns.
fn scalar(db: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<i64> {
    db.query_row(sql, args, |row| row.get(0)).map_err(err)
}
/// The break that ends a session: four hours. `shooting_times` does not
/// count a gap of this long as time at the track, and a watched-folder
/// batch arriving this long after the last photos arrived starts a new
/// newest session instead of joining the current one.
pub(crate) const SESSION_BREAK_SECONDS: f64 = 14400.0;

/// The seconds spent shooting, for each album with two timed photos or more:
/// from its first photo to its last without the breaks of four hours and longer.
/// A night between two days is not time at the track.
fn shooting_times(db: &Connection, visible: &str, args: impl rusqlite::Params) -> Result<Vec<f64>> {
    let sql = format!(
        "SELECT SUM(CASE WHEN gap<{SESSION_BREAK_SECONDS} THEN gap ELSE 0 END) AS seconds FROM (
             SELECT i.job_id AS job, i.taken_at - LAG(i.taken_at)
                    OVER (PARTITION BY i.job_id ORDER BY i.taken_at) AS gap
               FROM images i WHERE {visible} AND i.taken_at IS NOT NULL
         ) WHERE gap IS NOT NULL GROUP BY job"
    );
    Ok(rows(db, &sql, args)?
        .iter()
        .filter_map(|row| row["seconds"].as_f64())
        .collect())
}

/// Does `subject` contain the centre of `af`? Both are fractions of the frame.
/// The same rule as `rescore::holds_middle`, which decides whether the camera
/// focused on a stored subject.
fn holds_middle(subject: [f64; 4], af: [f64; 4]) -> bool {
    let (cx, cy) = ((af[0] + af[2]) / 2.0, (af[1] + af[3]) / 2.0);
    cx >= subject[0] && cx <= subject[2] && cy >= subject[1] && cy <= subject[3]
}

/// The burst gap to group an album with: its own setting, or the one default.
fn burst_gap(setting: f64) -> f64 {
    conrod_core::settings::burst_gap_or_default(setting)
}

/// How this copy of Conrod was installed. A Flatpak updates through its own
/// software center, never Tauri's updater, so About must say so.
fn install_kind_with(flatpak_id: Option<&str>, flatpak_info: bool) -> &'static str {
    if flatpak_info || flatpak_id.is_some() {
        "flatpak"
    } else {
        "standard"
    }
}

fn install_kind() -> &'static str {
    install_kind_with(
        std::env::var("FLATPAK_ID").ok().as_deref(),
        Path::new("/.flatpak-info").exists(),
    )
}

/// Whether a one-shot scan should run the identification lane at its end:
/// every workflow but "cull", and only when the shoot's preset identifies
/// subjects and reads numbers or plates. "cull" is today's scan without it.
fn wants_identify(mode: &str, profile_identifies: bool, reads_text: bool) -> bool {
    conrod_core::settings::workflow_mode_word(mode) != conrod_core::settings::WORKFLOW_CULL
        && profile_identifies
        && reads_text
}

/// [`wants_identify`] for an album's own settings: whether its one-shot scan
/// goes on to the numbers, moments and names.
fn scan_identifies(cfg: &Settings) -> bool {
    let lanes = cfg.lanes();
    wants_identify(
        cfg.workflow(),
        lanes.identifies() || lanes.moments_detect,
        cfg.read_plates || cfg.read_numbers || lanes.moments_detect,
    ) && cfg.identify_any_stage()
}

/// The album setting that records how far its pipeline got, so Resume can
/// continue at that stage instead of starting over. Stored next to
/// `native_scan_stage` in the album's `settings_json`.
const RESUME_STAGE: &str = "native_resume_stage";

/// The album setting that records a read-only scan (`readOnly: true`, or
/// `autoApply: false`) for as long as its run is unfinished. A resume, a
/// queued scan after a restart and a watched-folder batch carry no
/// readOnly of their own, so without this they would write into the
/// photographer's files. Cleared when the run finishes; an explicit
/// Export writes regardless.
const READ_ONLY_RUN: &str = "native_read_only_run";

/// Whether the album's stored settings keep an unfinished run read-only.
fn stored_read_only_run(settings: &Map<String, Value>) -> bool {
    settings
        .get(READ_ONLY_RUN)
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// Record whether this album's unfinished run is read-only, next to
/// whatever else its `settings_json` carries.
fn write_read_only_run(conn: &Connection, job: i64, read_only: bool) -> Result<()> {
    let stored: String = conn
        .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
            r.get(0)
        })
        .map_err(err)?;
    let mut map: Map<String, Value> = serde_json::from_str(&stored).unwrap_or_default();
    if stored_read_only_run(&map) == read_only {
        return Ok(());
    }
    if read_only {
        map.insert(READ_ONLY_RUN.into(), json!(true));
    } else {
        map.remove(READ_ONLY_RUN);
    }
    let saved = serde_json::to_string(&map).map_err(err)?;
    conn.execute(
        "UPDATE jobs SET settings_json=? WHERE id=?",
        params![saved, job],
    )
    .map_err(err)?;
    Ok(())
}

/// How far an album's pipeline got. Ordered: every stage before it is done.
///
/// A crash or Stop leaves the album in one of these; a resume starts at the
/// stored one. `Scan` also means "read the frames that are not done yet".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Tail {
    Scan,
    Group,
    Pick,
    Identify,
    Taste,
    Done,
}

impl Tail {
    fn parse(word: &str) -> Tail {
        match word {
            "group" => Tail::Group,
            "pick" => Tail::Pick,
            "identify" => Tail::Identify,
            "taste" => Tail::Taste,
            "done" => Tail::Done,
            _ => Tail::Scan,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Tail::Scan => "scan",
            Tail::Group => "group",
            Tail::Pick => "pick",
            Tail::Identify => "identify",
            Tail::Taste => "taste",
            Tail::Done => "done",
        }
    }
}

/// The tail a resume continues at: the album's own record, or its start.
fn stored_tail(settings: &Map<String, Value>) -> Tail {
    settings
        .get(RESUME_STAGE)
        .and_then(Value::as_str)
        .map_or(Tail::Scan, Tail::parse)
}

/// Where a resume that has no frames left to read picks the pipeline up. An
/// album that finished (`done`) is run again from the grouping, as before.
fn resume_tail(settings: &Map<String, Value>) -> Tail {
    match stored_tail(settings) {
        Tail::Done => Tail::Scan,
        tail => tail,
    }
}

/// The workflow a resume runs: the album's stored scan stage, never the
/// sheet's (a resume has no sheet). Checks both top-level `native_scan_stage`
/// and legacy nested `extra.native_scan_stage` (written when `Settings::extra`
/// was serialized as a nested object). An album that was only indexed is culled.
fn stored_stage(settings: &Map<String, Value>) -> crate::commands::ScanStage {
    let raw = settings
        .get("native_scan_stage")
        .and_then(Value::as_str)
        .or_else(|| {
            settings
                .get("extra")
                .and_then(Value::as_object)
                .and_then(|extra| extra.get("native_scan_stage"))
                .and_then(Value::as_str)
        });
    match raw {
        Some("all") => crate::commands::ScanStage::All,
        _ => crate::commands::ScanStage::Cull,
    }
}

/// The frames a resume still has to read: not done, not rejected by hand, not
/// a hidden copy. Frames already done are never read again.
pub(crate) fn unfinished_paths(db: &Connection, job: i64) -> Result<Vec<PathBuf>> {
    Ok(rows(
        db,
        "SELECT path FROM images WHERE job_id=? AND status!='done' AND COALESCE(rejected,0)=0 AND COALESCE(copy_of,0)=0",
        [job],
    )?
    .iter()
    .filter_map(|v| v["path"].as_str().map(PathBuf::from))
    .collect())
}

/// The frames a finished scan could not read: how many, and a few reasons in
/// the words the reader reported. One unreadable file never fails an album.
fn scan_errors(db: &Connection, job: i64) -> (i64, Vec<String>) {
    let count = scalar(
        db,
        "SELECT count(*) FROM images WHERE job_id=? AND status='error' AND COALESCE(rejected,0)=0 AND COALESCE(copy_of,0)=0",
        [job],
    )
    .unwrap_or(0);
    if count == 0 {
        return (0, Vec::new());
    }
    let samples = rows(
        db,
        "SELECT path,error FROM images WHERE job_id=? AND status='error' AND COALESCE(rejected,0)=0 AND COALESCE(copy_of,0)=0 ORDER BY id LIMIT 3",
        [job],
    )
    .map(|found| {
        found
            .iter()
            .filter_map(|row| {
                let path = row["path"].as_str()?;
                let name = Path::new(path)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let reason = row["error"].as_str().unwrap_or("could not be read");
                Some(format!("{name}: {reason}"))
            })
            .collect()
    })
    .unwrap_or_default();
    (count, samples)
}

/// The status a finished scan leaves behind. Per-frame failures are
/// `done_errors` (Review opens, the album offers a retry); only a failed
/// pipeline is `error`.
fn album_status(
    stopped: bool,
    pipeline_failed: bool,
    incomplete: i64,
    errors: i64,
) -> &'static str {
    if stopped {
        "stopped"
    } else if pipeline_failed {
        "error"
    } else if incomplete > 0 && errors == incomplete {
        "done_errors"
    } else if incomplete > 0 {
        "error"
    } else {
        "done"
    }
}

/// What importing a folder would do to the library: the album that already
/// holds this root, the files already in *any* album (never imported twice),
/// and the files that are genuinely new.
pub(crate) struct ImportPlan {
    pub(crate) album: Option<i64>,
    duplicates: usize,
    pub(crate) fresh: Vec<PathBuf>,
}

/// Canonical key for comparing file paths across imports: case-insensitive,
/// slash-normalised and without the system's `\\?\` on Windows, exact on
/// case-sensitive filesystems.
fn path_key(path: &str) -> String {
    if cfg!(windows) {
        crate::spelling::windows_key(path)
    } else {
        path.to_string()
    }
}

pub(crate) fn plan_import(
    db: &Connection,
    folder: &crate::spelling::Folder,
    paths: &[PathBuf],
) -> Result<ImportPlan> {
    // Defence in depth behind the discovery partition: a non-UTF-8 path
    // keys and stores lossily, so refuse it here too rather than plan an
    // import of a spelling that names no file.
    if let Some(bad) = paths.iter().find(|path| !crate::storable_path(path)) {
        return Err(crate::non_utf8_path_message(bad));
    }
    let album = crate::spelling::album_of_root(db, &folder.root)?;
    // A photograph already in an album is not imported again, even under
    // another root: two rows would mean two scans of the same file. Load known
    // paths in one query so importing thousands of frames never does N+1 probes
    // and Windows case variants match cleanly.
    let mut existing = std::collections::HashSet::new();
    {
        let mut stmt = db.prepare("SELECT path FROM images").map_err(err)?;
        let iter = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(err)?;
        for row in iter {
            existing.insert(path_key(&row.map_err(err)?));
        }
    }
    let mut duplicates = 0;
    let mut fresh = Vec::with_capacity(paths.len());
    for path in paths {
        let key = path_key(&path.to_string_lossy());
        // The same file under the folder's other names (`Z:\shoot` and the
        // system's `\\?\UNC\server\share\shoot`) is the same photo.
        let others: Vec<String> = folder
            .other_names(path)
            .iter()
            .map(|other| path_key(&other.to_string_lossy()))
            .collect();
        if existing.contains(&key) || others.iter().any(|key| existing.contains(key)) {
            duplicates += 1;
        } else {
            existing.insert(key);
            existing.extend(others);
            fresh.push(path.clone());
        }
    }
    Ok(ImportPlan {
        album,
        duplicates,
        fresh,
    })
}

/// The highest image id an album already holds, 0 when it holds none: the
/// newest-session boundary the next batch to join it is measured from.
pub(crate) fn max_image_id(db: &Connection, job: i64) -> Result<i64> {
    scalar(
        db,
        "SELECT COALESCE(MAX(id),0) FROM images WHERE job_id=?",
        [job],
    )
}

/// When photos last arrived in this album (Unix seconds, the wall clock
/// when a batch was added), next to its newest-session edge in
/// `settings_json`. A watched-folder batch is measured against it.
pub(crate) const NEWEST_ARRIVAL_KEY: &str = "newest_session_last_arrival_at";

/// Record an arrival at `now_secs`. The stamp always becomes now: if the
/// clock went backwards (it was once set a year ahead and has been
/// corrected, so `now < last` holds for a year), keeping the old stamp
/// would join every batch to the same session for that year. The batch
/// that finds the backwards clock still joins (see
/// `set_watcher_newest_boundary`); stamping now leaves the next batch to
/// be judged normally.
fn stamp_newest_arrival(map: &mut Map<String, Value>, now_secs: f64) {
    map.insert(NEWEST_ARRIVAL_KEY.into(), json!(now_secs));
}

fn newest_album_map(db: &Connection, job: i64) -> Result<Map<String, Value>> {
    let stored: Option<String> = db
        .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
            r.get(0)
        })
        .optional()
        .map_err(err)?;
    Ok(stored
        .and_then(|text| serde_json::from_str::<Map<String, Value>>(&text).ok())
        .unwrap_or_default())
}

fn write_newest_album_map(db: &Connection, job: i64, map: &Map<String, Value>) -> Result<()> {
    let text = serde_json::to_string(map).map_err(err)?;
    db.execute(
        "UPDATE jobs SET settings_json=? WHERE id=?",
        params![text, job],
    )
    .map_err(err)?;
    Ok(())
}

/// Record `boundary` in the album's `settings_json` as its newest-session
/// edge (see `Settings::newest_session_after_id`), next to whatever else the
/// album carries, and stamp the arrival. This is the manual-import edge: a
/// manual import that adds photos always starts a new session. Called in
/// the same transaction that adds the new frames: a scan that adds nothing
/// never calls it, so the previous newest session stands.
pub(crate) fn set_newest_boundary(db: &Connection, job: i64, boundary: i64) -> Result<()> {
    let mut map = newest_album_map(db, job)?;
    map.insert(
        "newest_session_after_id".into(),
        Value::Number(boundary.into()),
    );
    stamp_newest_arrival(&mut map, now());
    write_newest_album_map(db, job, &map)
}

/// The watched-folder edge: a batch joins the current newest session
/// unless [`SESSION_BREAK_SECONDS`] or more passed since photos last
/// arrived (the stored arrival, so this survives a restart and a backwards
/// clock). The boundary only moves to `prior_max` then; either way the
/// arrival is stamped. Called in the same transaction that adds the batch.
pub(crate) fn set_watcher_newest_boundary(
    db: &Connection,
    job: i64,
    prior_max: i64,
    now_secs: f64,
) -> Result<()> {
    let mut map = newest_album_map(db, job)?;
    let break_reached = map
        .get(NEWEST_ARRIVAL_KEY)
        .and_then(Value::as_f64)
        .is_some_and(|last| now_secs >= last && now_secs - last >= SESSION_BREAK_SECONDS);
    if break_reached {
        map.insert(
            "newest_session_after_id".into(),
            Value::Number(prior_max.into()),
        );
    }
    stamp_newest_arrival(&mut map, now_secs);
    write_newest_album_map(db, job, &map)
}

/// Burst keys stay small and positive; a keep-set's key is offset past them so
/// a bracket never collides with a burst number.
const SET_KEY_BASE: i64 = 1_000_000;

fn set_kind_name(kind: conrod_core::sets::SetKind) -> &'static str {
    use conrod_core::sets::SetKind;
    match kind {
        SetKind::Bracket => "bracket",
        SetKind::FocusStack => "focus",
        SetKind::Interval => "interval",
    }
}

/// Which keep-together set each image belongs to, from the EXIF the scan
/// stored. An album scanned before those columns existed reads the headers
/// once; that is the only slow path in a regroup, and only for old albums.
fn keep_sets(images: &[Value]) -> Vec<Option<(i64, conrod_core::sets::SetKind)>> {
    use conrod_core::sets::{find_sets, SetFrame};
    let mut out = vec![None; images.len()];
    if images.is_empty() {
        return out;
    }
    let stored = images
        .iter()
        .any(|v| v["exposure_time"].as_f64().is_some() || v["exposure_bias"].as_f64().is_some());
    let mut order: Vec<usize> = (0..images.len()).collect();
    order.sort_by(|&a, &c| {
        images[a]["taken_at"]
            .as_f64()
            .unwrap_or_default()
            .total_cmp(&images[c]["taken_at"].as_f64().unwrap_or_default())
            .then_with(|| {
                images[a]["path"]
                    .as_str()
                    .unwrap_or_default()
                    .cmp(images[c]["path"].as_str().unwrap_or_default())
            })
    });
    let mut frames = Vec::with_capacity(images.len());
    for &i in &order {
        let v = &images[i];
        let path = v["path"].as_str().unwrap_or_default();
        let read = if stored {
            None
        } else {
            conrod_io::raw::exposure_meta(std::path::Path::new(path)).ok()
        };
        let number = |key: &str, from: Option<f64>| {
            if stored {
                v[key].as_f64()
            } else {
                from
            }
        };
        frames.push(SetFrame {
            taken: v["taken_at"].as_f64(),
            camera: v["camera"].as_str().unwrap_or_default().to_string(),
            exposure_bias: number("exposure_bias", read.as_ref().and_then(|e| e.exposure_bias)),
            exposure_time: number("exposure_time", read.as_ref().and_then(|e| e.exposure_time)),
            f_number: number("f_number", read.as_ref().and_then(|e| e.f_number)),
            focal_length: number("focal_length", read.as_ref().and_then(|e| e.focal_length)),
            focus_distance: number(
                "focus_distance",
                read.as_ref().and_then(|e| e.focus_distance),
            ),
            width: v["width"].as_u64().unwrap_or_default() as u32,
            height: v["height"].as_u64().unwrap_or_default() as u32,
        });
    }
    let found = find_sets(&frames);
    for (n, set) in found.into_iter().enumerate() {
        out[order[n]] = set.map(|(first, kind)| {
            let key = images[order[first as usize]]["id"]
                .as_i64()
                .unwrap_or_default();
            (key, kind)
        });
    }
    out
}

pub struct Desktop {
    pub hub: TaskHub,
    pub root: PathBuf,
    pub(crate) db: Mutex<Connection>,
    /// A second connection for reads: WAL lets it run while a scan writes, so the
    /// review grid and the album list never wait on (or hold up) the writer.
    pub(crate) reader: Mutex<Connection>,
    pub(crate) settings: Mutex<Settings>,
    quit: AtomicBool,
    finishing: AtomicBool,
    pub(crate) watching: Mutex<crate::watching::Watching>,
    active: Mutex<Option<(i64, Arc<Scan>)>>,
    /// Albums whose scan was asked for while another ran: they start, first
    /// asked first, when that one ends. The album rows already exist.
    queue: Mutex<std::collections::VecDeque<i64>>,
    /// The scan in progress (or just finished), for `scan-progress` events.
    progress: Mutex<Option<Arc<crate::progress::Progress>>>,
    /// The albums whose subjects are read by themselves, outside a scan.
    readings: Mutex<Vec<Arc<crate::progress::Progress>>>,
    /// What the running work has finished, for the Scan page's wall.
    pub(crate) worklog: Mutex<crate::worklog::WorkLog>,
    /// The identify run in progress (or just finished), for `identify-progress`
    /// events: the car being read, its prompt and reply, and its final fields.
    pub(crate) identify: Mutex<Option<Arc<crate::identify_live::IdentifyLive>>>,
    /// Per-album pause/skip stage controls, created from the album's stored
    /// settings on first use and shared by the run and the commands.
    pub(crate) stage_controls:
        Mutex<std::collections::HashMap<i64, Arc<crate::stage_control::StageControl>>>,
    pub(crate) operations:
        Mutex<std::collections::BTreeMap<String, Arc<std::sync::atomic::AtomicBool>>>,
    /// Albums whose quiet composition pass (see
    /// `composition::measure_missing_quiet`) is running now. Kept apart from
    /// `operations` on purpose: the quiet pass must never make the
    /// photographer's own operation refuse for a busy album.
    pub(crate) comp_quiet: Mutex<std::collections::HashSet<i64>>,
    /// What start-up is doing, for the splash (`startup-progress`, `startup_status`).
    pub startup: crate::startup::Tracker,
}

pub fn rows(conn: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<Vec<Value>> {
    let mut stmt = conn.prepare(sql).map_err(err)?;
    let names: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
    let result = stmt
        .query_map(args, |row| {
            let mut item = Map::new();
            for (i, name) in names.iter().enumerate() {
                use rusqlite::types::ValueRef;
                let value = match row.get_ref(i)? {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(n) => json!(n),
                    ValueRef::Real(n) => json!(n),
                    ValueRef::Text(s) => Value::String(String::from_utf8_lossy(s).into_owned()),
                    ValueRef::Blob(_) => Value::Null,
                };
                item.insert(name.clone(), value);
            }
            Ok(Value::Object(item))
        })
        .map_err(err)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(err)?;
    Ok(result)
}

/// `rows`, minus the fields that are null or empty.
///
/// A review payload repeats every key on every row, and more than a third of
/// this table's fields are empty; the UI reads an absent key as null, so the
/// empty ones cost bytes on the wire and `JSON.parse` time for nothing.
pub fn rows_compact(
    conn: &Connection,
    sql: &str,
    args: impl rusqlite::Params,
) -> Result<Vec<Value>> {
    let mut stmt = conn.prepare(sql).map_err(err)?;
    let names: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
    let result = stmt
        .query_map(args, |row| {
            let mut item = Map::new();
            for (i, name) in names.iter().enumerate() {
                use rusqlite::types::ValueRef;
                let value = match row.get_ref(i)? {
                    ValueRef::Null => continue,
                    ValueRef::Integer(n) => json!(n),
                    ValueRef::Real(n) => json!(n),
                    ValueRef::Text(s) => {
                        if s.is_empty() {
                            continue;
                        }
                        Value::String(String::from_utf8_lossy(s).into_owned())
                    }
                    ValueRef::Blob(_) => continue,
                };
                item.insert(name.clone(), value);
            }
            Ok(Value::Object(item))
        })
        .map_err(err)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(err)?;
    Ok(result)
}

/// Everything the Review screen opens with: the album's frames and detections.
///
/// Only what the UI reads: `SELECT *` was 17 MB and 0.8 s for 4,808 frames,
/// 3.6 MB of it the raw sharpness `features`. The same SQL maps into
/// [`ReviewPayload`]; detections carrying an identity embedding are matched
/// against the known vehicles and people here, and the embedding itself never
/// leaves this function.
pub fn review_payload_typed(db: &Connection, job: i64) -> Result<ReviewPayload> {
    let frames = review_types::frames(db, job)?;
    let mut detections = review_types::detections(db, job, true)?;
    let known = known_candidates(db)?;
    attach_known(&mut detections, &known);
    Ok(ReviewPayload {
        frames,
        detections,
        taste_head: crate::taste::available(),
        newest_after_id: 0,
        dealer_checklist: None,
    })
}

/// The wire shape of [`review_payload_typed`]: the same JSON the frontend has
/// always received, now generated from the typed payload.
pub fn review_payload(db: &Connection, job: i64) -> Result<Value> {
    serde_json::to_value(review_payload_typed(db, job)?).map_err(err)
}

/// Every known car with a fingerprint, read once for the whole album.
fn known_candidates(db: &Connection) -> Result<Vec<KnownMatchCandidate>> {
    let mut stmt = db
        .prepare("SELECT plate,make,model,colour,team,race_number,driver,country,embedding FROM known_vehicles WHERE embedding IS NOT NULL AND embedding!=''")
        .map_err(err)?;
    let found = stmt
        .query_map([], |row| {
            Ok((
                KnownMatch {
                    plate: row.get("plate")?,
                    make: row.get("make")?,
                    model: row.get("model")?,
                    colour: row.get("colour")?,
                    team: row.get("team")?,
                    race_number: row.get("race_number")?,
                    driver: row.get("driver")?,
                    country: row.get("country")?,
                    similarity: 0.0,
                },
                row.get::<_, Option<String>>("embedding")?,
            ))
        })
        .map_err(err)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(err)?;
    Ok(found
        .into_iter()
        .filter_map(|(car, embedding)| {
            similarity::unpack(embedding.as_deref()?).map(|vector| KnownMatchCandidate(car, vector))
        })
        .collect())
}

/// Checks every vehicle (and numbered person) in a review payload against the
/// entry list, so an album read before the list was imported shows the list's
/// cars too. The stored rows are not touched; see `conrod_core::reconcile`.
pub fn reconcile_detections(detections: &mut Value, list: &conrod_core::entrylist::EntryList) {
    let Some(items) = detections.as_array_mut() else {
        return;
    };
    for item in items {
        let region = item["region_type"].as_str().unwrap_or("vehicle");
        if region != "vehicle" && region != "person" {
            continue;
        }
        let mut attrs = crate::edits::attributes_of(item["attributes"].as_str());
        let before = attrs.clone();
        let number = item["number"].as_str().map(str::to_owned);
        conrod_core::reconcile::reconcile(list, &mut attrs, number.as_deref());
        if attrs != before {
            item["attributes"] = json!(Value::Object(attrs).to_string());
        }
    }
}

/// [`reconcile_detections`] over the typed detections, for the UI's typed
/// payload: the same entry-list reconciliation, without a `Value` detour.
pub fn reconcile_typed(
    detections: &mut [ReviewDetection],
    list: &conrod_core::entrylist::EntryList,
) {
    for detection in detections {
        let region = detection.region_type.as_deref().unwrap_or("vehicle");
        if region != "vehicle" && region != "person" {
            continue;
        }
        let mut attrs = crate::edits::attributes_of(detection.attributes.as_deref());
        let before = attrs.clone();
        conrod_core::reconcile::reconcile(list, &mut attrs, detection.number.as_deref());
        if attrs != before {
            detection.attributes = Some(Value::Object(attrs).to_string());
        }
    }
}

/// The first identify sub-stage a Continue would do real work in, from counts
/// only. OCR that a previous run stored is already done per subject, so a
/// resume at naming does not read them again.
pub(crate) fn resume_stage_for(
    unread: i64,
    ocr_pending: i64,
    moments_pending: i64,
    on: crate::operations::StagesOn,
) -> Option<&'static str> {
    if unread == 0 {
        return None;
    }
    // A stage the album switched off is never where a Continue starts, and
    // with every stage off there is nothing to continue.
    if on.ocr && ocr_pending > 0 {
        return Some(conrod_core::progress::IDENTIFY_OCR);
    }
    if on.decision && moments_pending > 0 {
        return Some(conrod_core::progress::IDENTIFY_DECISION);
    }
    on.vision.then_some(conrod_core::progress::IDENTIFY_VISION)
}

/// The first identify sub-stage a Continue would do real work in, from the
/// subjects still unread. OCR that a previous run stored in `attributes` is
/// already done per subject, so a resume at naming does not read them again.
pub(crate) fn identify_resume_stage(
    reader: &rusqlite::Connection,
    job: i64,
    on: crate::operations::StagesOn,
) -> Option<&'static str> {
    let unread: i64 = reader
        .query_row(
            "SELECT count(*) FROM detections d JOIN images i ON i.id=d.image_id
             WHERE i.job_id=? AND COALESCE(i.copy_of,0)=0 AND COALESCE(d.reviewed,0)=0
               AND COALESCE(d.bystander,0)=0 AND d.read_at IS NULL",
            [job],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if unread == 0 {
        return None;
    }
    let ocr_pending: i64 = reader
        .query_row(
            "SELECT count(*) FROM detections d JOIN images i ON i.id=d.image_id
             WHERE i.job_id=? AND COALESCE(i.copy_of,0)=0 AND COALESCE(d.reviewed,0)=0
               AND COALESCE(d.bystander,0)=0 AND d.read_at IS NULL
               AND INSTR(COALESCE(d.attributes,''), '\"ocr_read\":true') = 0",
            [job],
            |r| r.get(0),
        )
        .unwrap_or(0);
    // The moments stage is album-wide, not per subject: when frames are still
    // unjudged and the album has not skipped it, it comes before naming.
    let stored: Option<String> = reader
        .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
            r.get(0)
        })
        .ok();
    let settings: serde_json::Map<String, Value> = stored
        .as_deref()
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_default();
    let skipped: Vec<&str> = settings
        .get(crate::stage_control::STAGE_SKIP)
        .and_then(Value::as_array)
        .map(|ids| ids.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    // The photographer's own skip of the Decision stage reads as off too.
    let on = crate::operations::StagesOn {
        decision: on.decision && !skipped.contains(&conrod_core::progress::IDENTIFY_DECISION),
        ..on
    };
    let moments_pending: i64 = reader
        .query_row(
            "SELECT count(*) FROM images i
             WHERE i.job_id=? AND i.status='done' AND COALESCE(i.copy_of,0)=0
               AND COALESCE(i.rejected,0)=0 AND i.moments IS NULL",
            [job],
            |r| r.get(0),
        )
        .unwrap_or(0);
    resume_stage_for(unread, ocr_pending, moments_pending, on)
}

impl Desktop {
    pub fn open(root: PathBuf) -> Result<Arc<Self>> {
        let hub = TaskHub::new();
        let task = hub.start("Opening library", 0);
        let startup = crate::startup::Tracker::new(crate::startup::TOTAL);
        startup.begin("library", "Opening your library", None);
        std::fs::create_dir_all(root.join("cache/native")).map_err(err)?;
        let db = conrod_store::connect(Some(&root.join("conrod.db"))).map_err(err)?;
        let reader = conrod_store::connect(Some(&root.join("conrod.db"))).map_err(err)?;
        let settings = Settings::load(&root.join("settings.json"));
        crate::decider::service().configure(&settings);
        crate::builtin_vlm::apply_settings(&settings);
        crate::builtin_vlm::register();
        task.finish();
        let albums: i64 = db
            .query_row("SELECT count(*) FROM jobs", [], |r| r.get(0))
            .unwrap_or(0);
        startup.finish(
            None,
            Some(match albums {
                0 => "No albums yet".to_string(),
                1 => "1 album".to_string(),
                n => format!("{n} albums"),
            }),
            None,
        );
        let desktop = Arc::new(Self {
            hub,
            root,
            db: Mutex::new(db),
            reader: Mutex::new(reader),
            settings: Mutex::new(settings),
            quit: AtomicBool::new(false),
            finishing: AtomicBool::new(false),
            watching: Mutex::new(Default::default()),
            active: Mutex::new(None),
            queue: Mutex::new(std::collections::VecDeque::new()),
            progress: Mutex::new(None),
            readings: Mutex::default(),
            worklog: Mutex::new(Default::default()),
            identify: Mutex::new(None),
            stage_controls: Mutex::new(std::collections::HashMap::new()),
            operations: Mutex::new(std::collections::BTreeMap::new()),
            comp_quiet: Mutex::new(std::collections::HashSet::new()),
            startup,
        });
        crate::watching::restore(&desktop);
        // Albums made before vision had a per-album switch hold a stale copy of
        // the global one: let them follow it.
        if let Err(e) = desktop.follow_global_vision() {
            desktop
                .hub
                .note(format!("Could not update albums' vision setting: {e}"));
        }
        // Before anything can offer to resume: an album a crash left mid-scan
        // still says `scanning`, which hides Resume. Mark it stopped instead;
        // every finished frame and its results are kept.
        desktop
            .startup
            .begin("albums", "Checking for unfinished scans", None);
        match desktop.reconcile_interrupted() {
            Ok(0) => desktop
                .startup
                .finish(None, Some("Nothing to resume".into()), None),
            Ok(n) => desktop.startup.finish(
                Some("Unfinished scans ready to resume"),
                Some(format!("{n} {}", if n == 1 { "album" } else { "albums" })),
                None,
            ),
            Err(e) => {
                desktop.startup.fail(format!("Could not check: {e}"));
                desktop
                    .hub
                    .note(format!("Could not reconcile interrupted albums: {e}"));
            }
        }
        Ok(desktop)
    }

    /// One-time, per album: before an album had its own vision switch,
    /// creation copied the global one into its settings and no screen could
    /// change it, so a stored `use_vlm` is only the global value of the day
    /// (an album made while it was off stayed off after it was turned back
    /// on). Drop that copy and stamp the album as following the global switch;
    /// an album that already carries the stamp keeps whatever it chose.
    /// Returns how many albums changed.
    pub(crate) fn follow_global_vision(&self) -> Result<usize> {
        let db = lock(&self.db);
        let stored: Vec<(i64, Option<String>)> = {
            let mut stmt = db
                .prepare("SELECT id, settings_json FROM jobs")
                .map_err(err)?;
            let rows = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(err)?;
            rows.collect::<std::result::Result<_, _>>().map_err(err)?
        };
        let mut changed = 0;
        for (id, json) in stored {
            let Some(mut map) =
                json.and_then(|text| serde_json::from_str::<Map<String, Value>>(&text).ok())
            else {
                continue;
            };
            if conrod_core::settings::follow_global_vlm(&mut map) {
                db.execute(
                    "UPDATE jobs SET settings_json=? WHERE id=?",
                    params![Value::Object(map).to_string(), id],
                )
                .map_err(err)?;
                changed += 1;
            }
        }
        Ok(changed)
    }

    /// Mark every album a previous run left in an in-progress status as
    /// stopped, so it is resumable again. Returns how many were fixed.
    ///
    /// Statuses other than `scanning` are not written today, but they are the
    /// in-progress words a future stage could leave behind; treating them the
    /// same costs nothing and keeps a crash from stranding an album.
    fn reconcile_interrupted(&self) -> Result<usize> {
        let db = lock(&self.db);
        let changed = db
            .execute(
                "UPDATE jobs SET status='stopped' WHERE status IN ('scanning','indexing','grouping','picking','identifying','queued')",
                [],
            )
            .map_err(err)?;
        // A crash between seed and the last stage left its units hidden. The
        // album is stopped and resumable, not empty, so show what it has.
        db.execute(
            "UPDATE images SET visible=1
              WHERE COALESCE(visible,1)=0
                AND job_id IN (SELECT id FROM jobs WHERE status='stopped')",
            [],
        )
        .map_err(err)?;
        Ok(changed)
    }

    /// Record how far the album's pipeline got, so a later resume continues at
    /// that stage. Best effort: a failure is noted, never fatal to the scan.
    fn note_resume_stage(&self, job: i64, stage: Tail) {
        let db = lock(&self.db);
        let stored: String =
            match db.query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
                r.get(0)
            }) {
                Ok(stored) => stored,
                Err(e) => {
                    drop(db);
                    self.hub
                        .note(format!("Could not record the scan stage: {}", err(e)));
                    return;
                }
            };
        let mut map: Map<String, Value> = serde_json::from_str(&stored).unwrap_or_default();
        if map.get(RESUME_STAGE).and_then(Value::as_str) == Some(stage.word()) {
            return;
        }
        map.insert(RESUME_STAGE.into(), json!(stage.word()));
        let saved = match serde_json::to_string(&map) {
            Ok(saved) => saved,
            Err(_) => return,
        };
        if let Err(e) = db.execute(
            "UPDATE jobs SET settings_json=? WHERE id=?",
            params![saved, job],
        ) {
            drop(db);
            self.hub
                .note(format!("Could not record the scan stage: {}", err(e)));
        }
    }

    /// Record whether this album's unfinished run is read-only, so a stop,
    /// a restart, the queue and the watcher all resume it the same way.
    /// Best effort like `note_resume_stage`: this run's own read-only
    /// choice still applies in memory even if the record fails.
    fn note_read_only_run(&self, job: i64, read_only: bool) {
        if let Err(e) = write_read_only_run(&lock(&self.db), job, read_only) {
            self.hub
                .note(format!("Could not record the read-only run: {e}"));
        }
    }

    /// The scan in progress (or the one that just ended), if any.
    pub fn progress(&self) -> Option<Arc<crate::progress::Progress>> {
        lock(&self.progress).clone()
    }

    /// The progress of the run on `job`: its scan, or else the reading of its
    /// subjects by itself. An album that is read never moves the bar of the one
    /// that scans, or of its own scan that ended.
    pub(crate) fn run_progress(&self, job: i64) -> Option<Arc<crate::progress::Progress>> {
        let going = |progress: &Arc<crate::progress::Progress>| {
            progress.job() == job && !progress.finished()
        };
        self.progress()
            .filter(going)
            .or_else(|| lock(&self.readings).iter().find(|p| going(p)).cloned())
    }

    /// Read an album's subjects outside a scan, with a progress of its own for
    /// the Scan page. Inside one the scan's own covers it.
    pub(crate) fn as_reading(
        &self,
        job: i64,
        stop: &AtomicBool,
        lay_out: impl FnOnce(crate::pace::Paces) -> Arc<crate::progress::Progress>,
        work: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        /// A worker that panics must not leave the album reading for ever.
        struct Ends(Arc<crate::progress::Progress>);
        impl Drop for Ends {
            fn drop(&mut self) {
                if !self.0.finished() {
                    self.0.finish("error");
                }
            }
        }
        if self.run_progress(job).is_some() {
            return work();
        }
        let progress = lay_out(crate::pace::Paces::load(&self.root));
        progress.add_found(|found| *found = self.found_in(job));
        self.stage_control(job).hold(false);
        lock(&self.worklog).begin(job);
        lock(&self.readings).push(progress.clone());
        let ends = Ends(progress);
        let outcome = work();
        let stopped = stop.load(Ordering::Relaxed);
        if outcome.is_ok() && !stopped {
            ends.0.remember(&self.root);
        }
        ends.0.finish(match (&outcome, stopped) {
            (_, true) => "stopped",
            (Ok(()), _) => "done",
            (Err(_), _) => "error",
        });
        self.stage_control(job).hold(false);
        outcome
    }

    /// A run finished one photo or subject: the Scan page's wall follows these.
    /// `note` is what the album's tables do not hold.
    pub(crate) fn finished(&self, job: i64, kind: crate::worklog::Kind, id: i64, note: Value) {
        lock(&self.worklog).note(job, kind, id, note);
    }

    /// What the album's tables hold of the things a run finds.
    fn found_in(&self, job: i64) -> conrod_core::progress::Found {
        let sharp_at = lock(&self.settings).sharp_at;
        let db = lock(&self.reader);
        let count = |sql: &str| {
            db.query_row(sql, [job], |r| r.get::<_, i64>(0))
                .unwrap_or(0)
                .max(0) as u64
        };
        let subjects = |region: &str| {
            count(&format!(
                "SELECT count(*) FROM detections d JOIN images i ON i.id=d.image_id
                  WHERE i.job_id=? AND COALESCE(i.copy_of,0)=0 AND COALESCE(d.bystander,0)=0
                    AND COALESCE(d.region_type,'vehicle')='{region}'"
            ))
        };
        let different = |column: &str| {
            count(&format!(
                "SELECT count(DISTINCT NULLIF(TRIM(d.{column}),'')) FROM detections d
                   JOIN images i ON i.id=d.image_id
                  WHERE i.job_id=? AND COALESCE(i.copy_of,0)=0"
            ))
        };
        let (cars, people) = (subjects("vehicle"), subjects("person"));
        conrod_core::progress::Found {
            subjects: cars + people,
            cars,
            people,
            soft: count(&format!(
                "SELECT count(*) FROM images WHERE job_id=? AND status='done'
                    AND COALESCE(copy_of,0)=0 AND COALESCE(rating,0)<{sharp_at}"
            )),
            numbers: different("number"),
            plates: different("plate"),
            // Photos that belong together: one by itself is not a burst.
            bursts: count(
                "SELECT count(*) FROM (SELECT 1 FROM images WHERE job_id=? AND status='done'
                    AND COALESCE(copy_of,0)=0 AND burst_key IS NOT NULL
                  GROUP BY burst_key HAVING count(*)>1)",
            ),
            keepers: count(
                "SELECT count(*) FROM images i WHERE i.job_id=? AND COALESCE(i.copy_of,0)=0
                    AND (COALESCE(i.picked,0)=1 OR COALESCE(i.burst_pick,0)=1
                     OR EXISTS (SELECT 1 FROM detections d
                                 WHERE d.image_id=i.id AND COALESCE(d.burst_pick,0)=1))",
            ),
        }
    }

    /// Count what the later stages of a running scan have found. The subjects
    /// are counted photo by photo in [`Desktop::report_frame`].
    pub(crate) fn recount_found(&self, job: i64) {
        let Some(progress) = self.run_progress(job) else {
            return;
        };
        let now = self.found_in(job);
        progress.add_found(|found| {
            found.numbers = now.numbers;
            found.plates = now.plates;
            found.bursts = now.bursts;
            found.keepers = now.keepers;
        });
    }

    /// One album's pause/skip stage controls. Created from the album's stored
    /// `settings_json` the first time it is asked for, then shared: the run and
    /// every control command act on the same object.
    /// Stop waiting on every provider request already in flight and unload the
    /// local vision/decision helpers now. A Stop then lands at the next frame
    /// boundary instead of after a model's current answer.
    fn stop_models(&self) {
        conrod_io::vlm::cancel_in_flight();
        crate::decider::service().unload();
        let settings = lock(&self.settings).clone();
        conrod_io::vlm::release_local_models(&conrod_io::settings::Settings::from_core(&settings));
        crate::builtin_vlm::service().unload();
    }

    pub fn stage_control(&self, job: i64) -> Arc<crate::stage_control::StageControl> {
        if let Some(control) = lock(&self.stage_controls).get(&job) {
            return control.clone();
        }
        let stored: Option<String> = lock(&self.db)
            .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
                r.get(0)
            })
            .ok();
        let map = stored
            .as_deref()
            .and_then(|text| serde_json::from_str::<Map<String, Value>>(text).ok())
            .unwrap_or_default();
        let control = crate::stage_control::StageControl::from_map(job, &map);
        lock(&self.stage_controls).insert(job, control.clone());
        control
    }

    /// Write an album's pause/skip sets into its `settings_json`, next to
    /// `native_resume_stage`, so a crash or a reopen restores them. Best effort:
    /// a failure is noted, never fatal to the run.
    pub(crate) fn persist_stage_control(
        &self,
        job: i64,
        control: &crate::stage_control::StageControl,
    ) {
        let db = lock(&self.db);
        let stored: String =
            match db.query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
                r.get(0)
            }) {
                Ok(stored) => stored,
                Err(e) => {
                    drop(db);
                    self.hub
                        .note(format!("Could not record the stage controls: {}", err(e)));
                    return;
                }
            };
        let mut map: Map<String, Value> = serde_json::from_str(&stored).unwrap_or_default();
        let paused: Vec<&str> = control.paused_stages();
        let skipped: Vec<&str> = control.skipped_stages();
        if paused.is_empty() {
            map.remove(crate::stage_control::STAGE_PAUSE);
        } else {
            map.insert(crate::stage_control::STAGE_PAUSE.into(), json!(paused));
        }
        if skipped.is_empty() {
            map.remove(crate::stage_control::STAGE_SKIP);
        } else {
            map.insert(crate::stage_control::STAGE_SKIP.into(), json!(skipped));
        }
        let saved = match serde_json::to_string(&map) {
            Ok(saved) => saved,
            Err(_) => return,
        };
        if let Err(e) = db.execute(
            "UPDATE jobs SET settings_json=? WHERE id=?",
            params![saved, job],
        ) {
            drop(db);
            self.hub
                .note(format!("Could not record the stage controls: {}", err(e)));
        }
    }

    /// Pause or resume the running scan's cull lanes. A per-stage pause on a
    /// cull stage is the same hold as the run-level Pause, because the lanes
    /// read/detect/sharpness run in one pool.
    pub(crate) fn set_scan_paused(&self, paused: bool) {
        if let Some((_, scan)) = lock(&self.active).as_ref() {
            if !scan.is_finished() {
                scan.pause(paused);
            }
        }
    }

    /// The `scan-progress` payload for this tick, throttled by the caller: one
    /// per tick while the scan runs, then one final snapshot and nothing.
    pub fn progress_snapshot(&self) -> Option<Value> {
        let progress = self.progress()?;
        progress.emit_snapshot().map(|snapshot| json!(snapshot))
    }

    /// The same for every album that is read by itself, `None` while there is
    /// none. One that ended is sent once more and then forgotten.
    pub fn reading_snapshots(&self) -> Option<Value> {
        let mut readings = lock(&self.readings);
        let sent: Vec<Value> = readings
            .iter()
            .filter_map(|progress| progress.emit_snapshot())
            .map(|snapshot| json!(snapshot))
            .collect();
        readings.retain(|progress| !progress.said_all());
        (!sent.is_empty()).then(|| Value::Array(sent))
    }

    /// The identify run in progress (or the one that just ended), if any.
    pub fn identify_live(&self) -> Option<Arc<crate::identify_live::IdentifyLive>> {
        lock(&self.identify).clone()
    }

    /// The `identify-progress` payload for this tick, throttled the same way as
    /// `scan-progress`: one per tick while the run is live, then one final
    /// snapshot. The last snapshot is what the screen shows as its summary.
    pub fn identify_snapshot(&self) -> Option<Value> {
        self.identify_live()?.emit_snapshot()
    }

    pub fn request_quit(&self) {
        self.quit.store(true, Ordering::Release);
        lock(&self.watching).stop();
        crate::builtin_vlm::service().shutdown();
    }
    pub fn quit_requested(&self) -> bool {
        self.quit.load(Ordering::Acquire)
    }
    /// Whether closing the window should leave Conrod running in the tray.
    pub fn close_to_tray(&self) -> bool {
        lock(&self.settings).close_to_tray
    }
    /// Whether the cull worker pool (Stage A) is currently running.
    pub(crate) fn cull_running(&self) -> bool {
        self.active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_some_and(|(_, scan)| !scan.is_finished())
    }
    pub fn scanning(&self) -> bool {
        self.active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_some_and(|(_, scan)| !scan.is_finished() || self.finishing.load(Ordering::Acquire))
    }
    /// Whether `job` is busy enough that quiet background work must leave it
    /// alone: scanning (including its finishing tail), waiting in the scan
    /// queue, or running a registered operation of its own.
    pub(crate) fn album_busy(&self, job: i64) -> bool {
        self.scanning()
            || lock(&self.queue).contains(&job)
            || lock(&self.operations)
                .keys()
                .any(|k| k.ends_with(&format!(":{job}")))
    }
    /// Wait for one scan at a time: put `job` at the back of the line and mark
    /// it queued. An album already waiting keeps its place, so asking again
    /// from the sheet or the watcher does not jump it. Returns its place in
    /// line, counting from 1.
    fn enqueue(&self, job: i64) -> Result<usize> {
        let place = {
            let mut queue = lock(&self.queue);
            match queue.iter().position(|waiting| *waiting == job) {
                Some(place) => place + 1,
                None => {
                    queue.push_back(job);
                    queue.len()
                }
            }
        };
        self.db
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .execute("UPDATE jobs SET status='queued' WHERE id=?", [job])
            .map_err(err)?;
        // A note bumps the task revision, so the open window sees the new line
        // at once instead of on its next poll.
        self.hub.note("Album added to the scan queue");
        Ok(place)
    }

    /// The next album in line, if any. An album deleted while it waited is
    /// skipped rather than started.
    fn take_queued(&self) -> Option<i64> {
        loop {
            let next = {
                let mut queue = lock(&self.queue);
                queue.pop_front()
            }?;
            let exists: i64 = self
                .reader
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .query_row("SELECT count(*) FROM jobs WHERE id=?", [next], |r| r.get(0))
                .unwrap_or(0);
            if exists > 0 {
                return Some(next);
            }
        }
    }

    /// Take an album out of the line: it keeps its frames and results, and
    /// waits to be started by hand. If a prior crash left the DB row `queued`
    /// with an empty in-memory queue, heal it back to `stopped`.
    fn unqueue(&self, job: i64) -> Result<Value> {
        let removed = {
            let mut queue = lock(&self.queue);
            match queue.iter().position(|waiting| *waiting == job) {
                Some(place) => {
                    let _ = queue.remove(place);
                    true
                }
                None => false,
            }
        };
        let db = lock(&self.db);
        if !removed {
            let stale_queued: bool = db
                .query_row("SELECT status FROM jobs WHERE id=?", [job], |r| {
                    r.get::<_, String>(0)
                })
                .optional()
                .map_err(err)?
                .is_some_and(|s| s == "queued");
            if !stale_queued {
                return Err("That album is not waiting in the queue".into());
            }
        }
        db.execute("UPDATE jobs SET status='stopped' WHERE id=?", [job])
            .map_err(err)?;
        Ok(Value::Null)
    }

    pub(crate) fn resume_album(self: &Arc<Self>, job: i64) -> Result<()> {
        // No readOnly or autoApply of its own: start_scan inherits the
        // promise stored with the unfinished run, if there is one.
        let stored = crate::operations::settings(self, job)?;
        let stage = stored
            .extra
            .get("native_scan_stage")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        self.start_scan(&ScanArgs {
            job_id: Some(job),
            root: None,
            profile: None,
            label: None,
            stage,
            recursive: true,
            read_plates: None,
            read_numbers: None,
            overrides: None,
            scan_profile: None,
            blur_strictness: None,
            burst_gap: None,
            grouping_stacks: None,
            grouping_sensitivity: None,
            grouping_pause: None,
            grouping_keep_pans: None,
            grouping_merge: None,
            grouping_focus_anchor: None,
            workflow_mode: None,
            identify_scope: None,
            write_rating: None,
            write_label: None,
            mark_burst_picks: None,
            auto_apply: None,
            read_only: None,
            leave_out: Vec::new(),
            lightroom_origin: None,
            only_photos: Vec::new(),
        })
        .map(|_| ())
    }
    pub fn dispatch(self: &Arc<Self>, action: &str, args: Value) -> Result<Value> {
        let result = self.run(Command::parse(action, args)?);
        if result.is_ok()
            && [
                "mark",
                "edit_detection",
                "bulk_edit",
                "rename_job",
                "update_job_settings",
                "regroup",
                "rerun_stage",
                "reset_all",
                "reset_album",
                "reset_detections",
                "reset_identifications",
                "reset_ratings",
                "skip_identify",
                "save_settings",
                "delete_job",
            ]
            .contains(&action)
        {
            self.hub.note(format!("Library changed: {action}"));
        }
        result
    }

    pub fn run(self: &Arc<Self>, command: Command) -> Result<Value> {
        match command {
            Command::Bootstrap {} => {
                // Dev mode tells the UI to show its badge, and whether the Vite
                // server is actually up: the window falls back to bundled dist.
                let dev = conrod_core::settings::dev_mode();
                let dev_url = conrod_core::settings::dev_url();
                let dev_server = dev && conrod_core::settings::dev_server_reachable(&dev_url);
                // Resolved data root (forward slashes) so the dev UI can show
                // `~/.conrod-dev` and open the real folder from the popover/banner.
                let dev_home = conrod_core::settings::data_root()
                    .to_string_lossy()
                    .replace('\\', "/");
                let settings = lock(&self.settings).clone();
                let identify_vram = crate::vram_fit::snapshot(&settings);
                let model_updates = crate::updates::snapshot(&settings);
                let models = self.models(&settings);
                Ok(
                    json!({"settings": settings, "jobs": self.jobs()?, "models": models, "status": self.status(),
                    "identifyVram": identify_vram, "modelUpdates": model_updates,
                    "install_kind": install_kind(),
                    "dev": dev, "devUrl": dev_url, "devServer": dev_server, "devHome": dev_home}),
                )
            }
            Command::Health {} => {
                let settings = lock(&self.settings).clone();
                let mut models = self.models(&settings);
                let pack = conrod_core::packs::default_for(&settings);
                models
                    .as_array_mut()
                    .unwrap()
                    .extend(conrod_io::health::services(
                        &conrod_io::settings::Settings::from_core(&settings),
                        settings.use_vlm,
                        pack,
                    ));
                Ok(models)
            }
            Command::Status {} => Ok(self.status()),
            Command::ScanStatus(a) => self.scan_status(a.job_id),
            Command::StartupStatus {} => Ok(self.startup.snapshot()),
            Command::Jobs {} => Ok(json!(self.jobs()?)),
            Command::Review(a) => self.review(a.job_id),
            Command::Scan(a) => self.start_scan(&a),
            Command::Pause(a) => self.hold_run(a.job_id, true),
            Command::ResumeScan(a) => self.hold_run(a.job_id, false),
            Command::Stop {} => {
                self.hub.note("Stopping scan...");
                // Stop now, not when a busy model finishes: stop waiting on any
                // provider request and unload the local helper so its connection
                // ends. The run then ends at its next frame boundary.
                self.stop_models();
                let active_job = {
                    let active = lock(&self.active);
                    if let Some((j, scan)) = active.as_ref() {
                        scan.cancel();
                        Some(*j)
                    } else {
                        None
                    }
                };
                if let Some(job) = active_job {
                    // Wake any parked stage (Group / Pick / Identify) so Stop
                    // takes effect immediately instead of waiting on a pause.
                    self.stage_control(job).wake_all();
                    // Also cancel the scan-owned Identify operation if the
                    // post-scan thread is currently inside Identify.
                    let key = format!("Identifying:{job}");
                    if let Some(flag) = lock(&self.operations).get(&key) {
                        flag.store(true, Ordering::Relaxed);
                    }
                }
                Ok(self.status())
            }
            Command::Unqueue(a) => self.unqueue(a.job_id),
            Command::DeleteJob(a) => self.delete_job(a.job_id),
            Command::Identify(a) => {
                crate::operations::identify(self, a.job_id, a.scope.as_deref(), a.only_new)
            }
            Command::Identified(a) => self.identified(a.job_id),
            Command::SkipIdentify(a) => crate::operations::skip_identify(self, a.job_id),
            Command::DecisionModels(a) => Ok(
                match conrod_io::vlm::decision_models(&a.provider, &a.host, &a.api_key, &a.model) {
                    Ok(list) => json!({
                        "models": list.models.into_iter().map(|model| json!({
                            "id": model.id,
                            "name": model.name,
                            "image": model.image,
                            "unverified": model.unverified,
                        })).collect::<Vec<_>>(),
                        "freeText": list.free_text,
                        "note": list.note,
                    }),
                    Err(e) => json!({"models": [], "freeText": true, "error": e}),
                },
            ),
            Command::ProviderModels(a) => Ok(
                match conrod_io::vlm::list_models(&a.provider, &a.host, &a.api_key) {
                    Ok(models) => json!({
                        "models": models.iter().map(|model| model.to_json()).collect::<Vec<_>>(),
                    }),
                    Err(e) => json!({"models": [], "error": e}),
                },
            ),
            Command::OpenRouterCheck(a) => Ok(match conrod_io::vlm::openrouter_key_check(&a.key) {
                Ok(info) => info,
                Err(e) => json!({"ok": false, "error": e}),
            }),
            Command::OpenCodeCheck(a) => Ok(match conrod_io::vlm::opencode_key_check(&a.key) {
                Ok(info) => info,
                Err(e) => json!({"ok": false, "error": e}),
            }),
            Command::Write(a) => {
                let order = crate::metadata::Order {
                    dry_run: a.dry_run,
                    embed_in_raw: a.embed_in_raw,
                    automatic: false,
                };
                crate::metadata::write(self, a.job_id, order)
            }
            Command::WritePreview(a) => crate::metadata::preview(self, a.job_id, a.compare),
            Command::CancelOperation(k) => {
                if let Some(flag) = lock(&self.operations).get(&k.key) {
                    flag.store(true, Ordering::Relaxed);
                }
                // The flag is read between frames; a model already answering is
                // what makes Stop feel late. Stop waiting on it and unload the
                // local helper now.
                self.stop_models();
                Ok(Value::Null)
            }
            Command::InstallModels(a) => {
                if a.ids.is_empty() {
                    crate::setup::install_missing(self)
                } else {
                    crate::setup::install_ids(self, a.ids)
                }
            }
            Command::RemovePack(a) => match conrod_core::packs::pack_for_id(&a.pack) {
                Some(pack) => crate::setup::remove_pack(self, pack),
                None => Err(format!("There is no reader called {}.", a.pack)),
            },
            Command::RemoveModelSize(a) => {
                let model = conrod_core::model_size::SizedModel::parse(&a.model);
                let size = conrod_core::model_size::ModelSize::parse(&a.size);
                match (model, size) {
                    (Some(model), Some(size)) => crate::sizes::remove(model, size),
                    _ => Err(format!("There is no {} {} model.", a.size, a.model)),
                }
            }
            Command::CheckModelUpdates {} => crate::updates::check_now(self),
            Command::InstallModelUpdate(a) => crate::updates::install(self, &a.id),
            Command::ModelsStatus {} => Ok(self.models_status()),
            Command::ModelOverrides {} => Ok(self.model_overrides()),
            Command::DeciderStatus {} => Ok(crate::decider::service().status()),
            Command::InstallDecider {} => crate::decider::install_in_background(self),
            Command::SaveSettings(updates) => self.save_settings(&updates),
            Command::Mark(a) => self.mark(&a),
            Command::SetDealerTag(a) => self.set_dealer_tag(&a),
            Command::EditDetection(a) => crate::edits::edit_detection(self, &a),
            Command::Preview(a) => self.preview(a.image_id),
            Command::Known {} => Ok(json!(rows(
                &lock(&self.reader),
                "SELECT * FROM known_vehicles ORDER BY plate",
                []
            )?)),
            Command::ExportKnown {} => crate::catalog::export(self),
            Command::ImportKnown(a) => crate::catalog::import(self, &a.csv),
            Command::SeedKnown(a) => crate::catalog::seed(self, a.job_id),
            Command::ImportEntries(a) => crate::catalog::entries(self, &a.csv),
            Command::SaveKnown(a) => self.save_known(&a),
            Command::DeleteKnown(a) => self.delete_known(&a.plate),
            Command::DeleteAllKnown {} => self.delete_all_known(),
            Command::Rescore(a) => crate::rescore::rescore(self, a.job_id),
            Command::Rescan(a) => crate::rescore::rescan(self, a.job_id),
            Command::PickKeepers(a) => crate::passes::pick_keepers(self, a.job_id),
            Command::FocusPoints(a) => crate::passes::focus_points(self, a.job_id),
            Command::Redetect(a) => crate::passes::redetect(self, a.job_id),
            Command::Composition(a) => crate::composition::measure_all(self, a.job_id),
            Command::CollapseCopies(a) => crate::passes::collapse_copies(self, a.job_id),
            Command::RestoreCopies(a) => crate::passes::restore_copies(self, a.job_id),
            Command::TasteRank(a) => crate::taste::taste_rank(self, a.job_id, a.force),
            Command::Group(a) => crate::passes::group(self, a.job_id),
            Command::Regroup(a) => self.regroup(a.job_id),
            Command::RejectLine(a) => crate::recull::line(self, a.job_id),
            Command::Recull(a) => {
                let out = crate::recull::recull(self, a.job_id, a.apply, a.restore)?;
                if out["applied"] == true {
                    self.hub.note("Library changed: recull".to_string());
                }
                Ok(out)
            }
            Command::RerunStage(a) => {
                crate::rerun::rerun_stage(self, a.job_id, a.stage, a.full, a.scope.as_deref())
            }
            Command::StagePause(a) => crate::stage_control::pause(self, &a),
            Command::StageSkip(a) => crate::stage_control::skip(self, &a),
            Command::StageRerun(a) => crate::stage_control::rerun(self, &a),
            Command::AcceptTypeSuggestion(a) => {
                crate::moments::accept_type_suggestion(self, a.job_id, &a.r#type)
            }
            Command::BulkEdit(a) => crate::edits::bulk_edit(self, &a),
            Command::RenameJob(a) => crate::library::rename_job(self, &a),
            Command::UpdateJobSettings(a) => {
                // A burst gap or preset is what the library regroups on; a
                // grouping choice needs the same, and it lives here so the
                // album on screen changes as the control does.
                const LIBRARY_REGROUPS: [&str; 3] =
                    ["burst_gap", "scan_profile", "auto_pick_min_stars"];
                const GROUPING: [&str; 6] = [
                    "grouping_sensitivity",
                    "grouping_pause",
                    "grouping_keep_pans",
                    "grouping_merge",
                    "grouping_focus_anchor",
                    "grouping_stacks",
                ];
                let groupings = a.patch.keys().any(|k| GROUPING.contains(&k.as_str()));
                let already = a
                    .patch
                    .keys()
                    .any(|k| LIBRARY_REGROUPS.contains(&k.as_str()));
                let out = crate::library::update_job_settings(self, &a)?;
                if groupings && !already && !self.scanning() {
                    let _ = self.regroup(a.job_id);
                }
                Ok(out)
            }
            Command::PresetPolicy(a) => {
                let preset = ShootPreset::parse(&a.preset);
                let enabled =
                    conrod_core::capabilities::preset_enabled(preset, &lock(&self.settings));
                // An album carries its own copy of the photographer's defaults;
                // the import sheet shows what a new album would take.
                let user = match &a.user_defaults {
                    Some(map) => conrod_core::profile::Overrides::from_map(map),
                    None => lock(&self.settings).profile().defaults_for(preset),
                };
                let mut summary = conrod_core::profile::Lanes::resolve_with(
                    preset,
                    &conrod_core::profile::Overrides::from_map(&a.overrides),
                    &user,
                )
                .summary();
                // The old frontend ignores the extra field; a new one can gray
                // out what this build does not offer without a new command.
                if let Some(map) = summary.as_object_mut() {
                    map.insert("enabled".into(), json!(enabled));
                }
                Ok(summary)
            }
            Command::SetFeature(a) => {
                crate::passes::set_feature(self, a.job_id, &a.feature, a.value)
            }
            Command::Summary(a) => crate::library::summary(self, a.job_id),
            Command::ShootStats(a) => self.shoot_stats(a.job_id),
            Command::GlobalStats {} => self.global_stats(),
            Command::Filling(a) => crate::library::filling(self, a.job_id),
            Command::Cover(a) => crate::library::cover(self, a.job_id, a.full),
            Command::CacheInfo {} => crate::housekeeping::cache_info(self),
            Command::CacheClear(a) => crate::housekeeping::cache_clear(self, &a),
            Command::ResetIdentifications(a) => {
                crate::housekeeping::reset_identifications(self, a.job_id)
            }
            Command::ResetRatings(a) => crate::housekeeping::reset_ratings(self, a.job_id),
            Command::ResetDetections(a) => crate::housekeeping::reset_detections(self, a.job_id),
            Command::ResetAlbum(a) => match a.job_id {
                Some(job) => crate::housekeeping::reset_album(self, job),
                None => Err("reset_album needs a jobId: it resets one album".into()),
            },
            Command::ResetAll {} => crate::housekeeping::reset_all(self),
            Command::OllamaModels(a) => {
                let host = a
                    .host
                    .unwrap_or_else(|| lock(&self.settings).vlm_host.clone());
                Ok(conrod_io::health::ollama_models(&host))
            }
            Command::WatchStatus {} => Ok(crate::watching::status(self)),
            Command::SetWatch(a) => crate::watching::set(self, &a),
            Command::BenchPick(a) => crate::bench::pick(self, &a),
            Command::BenchRun(a) => crate::bench::run(self, &a),
            Command::WorkerLimits {} => Ok(self.worker_limits()),
            Command::FolderPhotos(a) => crate::importing::folder_photos(self, &a),
            Command::ImportPlaces {} => crate::importing::import_places(self),
            Command::DescribeImage { path } => crate::bench::describe_one(self, &path),
            Command::LightroomExport(a) => crate::lightroom::export(self, a.job_id),
            Command::LightroomPending(a) => crate::lightroom::pending(self, a.dir.as_deref()),
            Command::LightroomImport(a) => {
                crate::lightroom::import(self, a.job_id, a.catalog.as_deref())
            }
            Command::LightroomRequests {} => crate::lightroom_requests::consume(self),
            Command::LightroomRequestsAck(a) => crate::lightroom_requests::ack(self, &a.files),
            Command::LightroomPluginStatus {} => crate::lightroom::status(self, None, None),
            Command::InstallLightroomPlugin {} => crate::lightroom::install(None, None),
            Command::RemoveLightroomPlugin {} => crate::lightroom::remove(None),
            Command::Programs {} => Ok(json!({
                "lightroom": crate::lightroom::presence(self),
                "greycard": crate::greycard::status(),
            })),
            Command::OpenInGreycard { path } => {
                crate::greycard::open_in_ui(Path::new(&path))?;
                Ok(json!({ "ok": true }))
            }
            Command::PresetsList(a) => crate::presets::list_command(self, a.job_id),
            Command::PresetsImport(a) => crate::presets::import_command(self, &a),
            Command::PresetsRemove(a) => crate::presets::remove_command(self, &a.id),
            Command::PresetApply(a) => crate::presets::apply_command(self, &a),
            Command::CopyPicks(a) => crate::copy_picks::copy_picks(self, &a),
            Command::ScanFeed(a) => crate::scan_feed::scan_feed(self, &a),
        }
    }

    /// Hold the running scan, whichever stage it is in, or let it go on; or the
    /// reading of `job` when that runs by itself. Every worker finishes the photo
    /// or question it has in hand first.
    fn hold_run(&self, job: Option<i64>, held: bool) -> Result<Value> {
        let reading = job.and_then(|job| {
            let readings = lock(&self.readings);
            let mut mine = readings.iter().filter(|p| p.job() == job && !p.finished());
            mine.next().cloned()
        });
        if let Some(progress) = reading {
            self.stage_control(progress.job()).hold(held);
            progress.paused(held);
            return Ok(self.status());
        }
        let running = {
            let active = lock(&self.active);
            active
                .as_ref()
                .filter(|(_, scan)| !scan.is_finished() || self.finishing.load(Ordering::Acquire))
                .map(|(job, scan)| (*job, scan.clone()))
        };
        if let Some((job, scan)) = running {
            let control = self.stage_control(job);
            control.hold(held);
            // Read, detect and sharpness share one pool: it goes on only when
            // none of them is paused by itself.
            scan.pause(control.cull_paused());
            if let Some(progress) = self.run_progress(job) {
                progress.paused(held);
            }
        }
        Ok(self.status())
    }

    fn save_settings(&self, updates: &Map<String, Value>) -> Result<Value> {
        let mut stored = lock(&self.settings);
        let mut next = stored.clone().apply(updates);
        // One spelling of the moment strategy, whatever the screen sent.
        next.moments_strategy =
            conrod_core::settings::moments_strategy_word(&next.moments_strategy).to_string();
        // The wizard's answers: known shoot types, known switches, nothing
        // else. An album's copy never lives in the global file.
        next.user_profile = conrod_core::user_profile::UserProfile::sanitize(&next.user_profile);
        next.user_defaults = Map::new();
        // A save writes a clean file, so the "settings were unreadable" warning
        // is over: the caller has just replaced what was there.
        next.corrupt = None;
        // A new level is a choice, unless the save says it is none: the default
        // goes back in when each shoot type is to bring its own.
        if next.blur_strictness != stored.blur_strictness && !updates.contains_key("blur_explicit")
        {
            next.blur_explicit = true;
        }
        if !(0.0..=1.0).contains(&next.detect_conf)
            || next.crop_min_edge < 1
            || next.crop_max_edge < next.crop_min_edge
        {
            return Err("Invalid detection or crop settings".into());
        }
        let task = self.hub.start("Saving settings", 0);
        next.save(&self.root.join("settings.json")).map_err(err)?;
        crate::decider::service().configure(&next);
        crate::builtin_vlm::apply_settings(&next);
        *stored = next;
        let saved = stored.clone();
        drop(stored);
        task.finish();
        crate::lightroom::sync(self);
        Ok(json!(saved))
    }

    fn delete_job(&self, job: i64) -> Result<Value> {
        if lock(&self.active).as_ref().is_some_and(|(j, s)| {
            *j == job && (!s.is_finished() || self.finishing.load(Ordering::Acquire))
        }) {
            return Err("Stop the scan before removing its album".into());
        }
        if lock(&self.operations)
            .keys()
            .any(|k| k.ends_with(&format!(":{job}")))
        {
            return Err("Cancel the running task on this album before removing it".into());
        }
        lock(&self.queue).retain(|waiting| *waiting != job);
        lock(&self.stage_controls).remove(&job);
        let task = self.hub.start("Removing album from library", 0);
        self.db
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .execute("DELETE FROM jobs WHERE id=?", [job])
            .map_err(err)?;
        task.finish();
        // The plug-in's albums status loses the album at once.
        crate::lightroom_requests::maybe_write(self, true);
        Ok(Value::Null)
    }

    fn save_known(&self, a: &KnownArgs) -> Result<Value> {
        let plate = a.plate.trim().to_uppercase();
        if plate.is_empty() {
            return Err("Plate is required".into());
        }
        let db = lock(&self.db);
        let tx = db.unchecked_transaction().map_err(err)?;
        tx.execute(
            "INSERT INTO known_vehicles(plate,make,model,colour,team,race_number,driver,country,body_type,sponsors,embedding,aliases,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(plate) DO UPDATE SET make=excluded.make,model=excluded.model,colour=excluded.colour,team=excluded.team,race_number=excluded.race_number,driver=excluded.driver,country=excluded.country,body_type=COALESCE(excluded.body_type,body_type),sponsors=COALESCE(excluded.sponsors,sponsors),embedding=COALESCE(excluded.embedding,embedding),aliases=COALESCE(excluded.aliases,aliases),updated_at=excluded.updated_at",
            params![plate, a.make, a.model, a.colour, a.team, a.race_number, a.driver, a.country, a.body_type, a.sponsors, a.embedding, a.aliases, now()],
        )
        .map_err(err)?;
        let old = a
            .old_plate
            .as_deref()
            .unwrap_or_default()
            .trim()
            .to_uppercase();
        if !old.is_empty() && old != plate {
            // It is the same car: how it looks, who sponsors it and the other
            // ways its plate has been read come along.
            tx.execute(
                "UPDATE known_vehicles SET body_type=COALESCE(NULLIF(known_vehicles.body_type,''),was.body_type),sponsors=COALESCE(NULLIF(known_vehicles.sponsors,''),was.sponsors),embedding=COALESCE(NULLIF(known_vehicles.embedding,''),was.embedding) FROM known_vehicles AS was WHERE known_vehicles.plate=?1 AND was.plate=?2",
                [&plate, &old],
            )
            .map_err(err)?;
            let both = rows(
                &tx,
                "SELECT plate,aliases FROM known_vehicles WHERE plate IN(?,?)",
                [&plate, &old],
            )?;
            let read = both
                .iter()
                .flat_map(|car| [car["plate"].as_str(), car["aliases"].as_str()]);
            tx.execute(
                "UPDATE known_vehicles SET aliases=? WHERE plate=?",
                [&crate::catalog::spellings(&plate, read.flatten()), &plate],
            )
            .map_err(err)?;
            tx.execute("DELETE FROM known_vehicles WHERE plate=?", [&old])
                .map_err(err)?;
        }
        tx.commit().map_err(err)?;
        Ok(Value::Null)
    }

    /// The deleted entry, which `save_known` takes back as it is.
    fn delete_known(&self, plate: &str) -> Result<Value> {
        let deleted = rows(
            &lock(&self.db),
            "DELETE FROM known_vehicles WHERE plate=? RETURNING *",
            [plate],
        )?;
        Ok(deleted.into_iter().next().unwrap_or(Value::Null))
    }

    fn delete_all_known(&self) -> Result<Value> {
        let removed = self
            .db
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .execute("DELETE FROM known_vehicles", [])
            .map_err(err)?;
        Ok(json!({"removed": removed}))
    }

    fn models(&self, settings: &Settings) -> Value {
        let mut rows = crate::setup::rows();
        if let Some(list) = rows.as_array_mut() {
            // One row per published reader pack, then the decider, then the
            // built-in row kept as an alias for the wizard and the old AI card.
            if let Some(packs) = crate::setup::pack_rows(settings).as_array().cloned() {
                list.extend(packs);
            }
            list.push(crate::decider::service().model_row());
            // The built-in vision model: disk truth for its pinned GGUF pair.
            list.push(crate::setup::vision_row());
            // Status only: the quality model is opt-in, so it is never part of
            // "install everything", but Settings can still say whether it is here.
            list.push(crate::setup::quality_row());
            // Experimental opt-in Dealership Shot Tagger ONNX + config.json pair.
            list.push(crate::setup::dealer_tagger_row());
        }
        rows
    }

    /// The AI card's live re-check: every local model row re-read from disk
    /// right now, plus the install in flight (real bytes, or its plain failure).
    /// Never a cached snapshot, and never a cloud service row.
    /// The developer overrides in force: effective file and where it came from.
    /// The UI shows this under the deliberate Developer toggle; warnings mean a
    /// configured path was skipped and the default is in use.
    pub fn model_overrides(&self) -> Value {
        let settings = lock(&self.settings);
        let (vlm, vlm_warnings) = conrod_core::models::resolve_vlm_override(&settings);
        let (decider, decider_warnings) = conrod_core::models::resolve_decider_override(&settings);
        let (model_name, mmproj_name) = conrod_core::models::builtin_vision();
        let vlm_model = vlm
            .as_ref()
            .and_then(|o| o.model.clone())
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| model_name.to_string());
        let vlm_mmproj = vlm
            .as_ref()
            .and_then(|o| o.mmproj.clone())
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| mmproj_name.to_string());
        json!({
            "vlm": {
                "model": vlm_model,
                "mmproj": vlm_mmproj,
                "name": vlm.as_ref().and_then(|o| o.display_name.clone()),
                "overridden": vlm.as_ref().is_some_and(|o| o.model.is_some()),
                "prompt_overridden": vlm.as_ref().is_some_and(|o| o.prompt.is_some()),
                "warnings": vlm_warnings,
            },
            "decider": {
                "model": decider.as_ref().map(|o| o.model.display().to_string()),
                "mmproj": decider.as_ref().map(|o| o.mmproj.display().to_string()),
                "name": decider.as_ref().and_then(|o| o.display_name.clone()),
                "overridden": decider.is_some(),
                "warnings": decider_warnings,
            },
        })
    }

    pub fn models_status(&self) -> Value {
        let settings = lock(&self.settings).clone();
        let identify_vram = crate::vram_fit::snapshot(&settings);
        json!({
            "rows": self.models(&settings),
            // The same reader-pack rows, for the Reader packs section.
            "packs": crate::setup::pack_rows(&settings),
            // Every reader in the table, so unpublished ones show as not out yet.
            "catalogue": crate::setup::pack_catalogue(&settings),
            // Downloads waiting their turn, by row id ("pack:vehicles").
            "queue": crate::setup::queue(),
            "install": crate::setup::install_progress(),
            // The fit check again with the settings in force: a settings change
            // re-renders the AI card's concurrency warning without a restart.
            "identifyVram": identify_vram,
            // Newer builds of the Spotter and the Decider: the last check's
            // answer, whether one is running, and whether the daily one is on.
            "updates": crate::updates::snapshot(&settings),
            // Best quality or Smaller and faster, for each built-in model.
            "sizes": crate::sizes::snapshot(&settings),
        })
    }

    /// The worker count of every pool, its cap and whether a change applies
    /// live. No pool can be resized mid-scan (each is a scoped thread set), so
    /// every `live` is false and the UI says "applies next scan".
    pub fn worker_limits(&self) -> Value {
        let settings = lock(&self.settings);
        let caps = conrod_core::settings::worker_caps();
        let pool = |current: i64, max: i64, default: i64| json!({"current": current, "min": 1, "max": max, "default": default, "live": false});
        // Linux runs the WebGPU provider on one shared graphics context, so the
        // cap shown is one and the hint says why; the stored setting may say 2.
        let detect_cap = conrod_vision::detect::detect_workers_for(i64::MAX, caps.detect);
        let mut detect = pool(
            conrod_vision::detect::detect_workers_for(settings.detect_workers, caps.detect),
            detect_cap,
            1,
        );
        if conrod_vision::detect::GPU_PROVIDER == conrod_vision::detect::GpuProvider::WebGpu {
            detect["hint"] = json!(
                "One at a time: detector sessions share one graphics context on this system."
            );
        }
        json!({
            "cores": caps.cores,
            "cull": pool(settings.cull_workers(), caps.cull, (caps.cores - 2).max(2).min(caps.cull)),
            "detect": detect,
            "preview": pool(
                conrod_core::settings::clamp_workers(settings.preview_workers, caps.preview, 4),
                caps.preview,
                4,
            ),
            "identify": pool(settings.identify_worker_count(), caps.identify, 3),
            "decision": pool(settings.identify_decision_worker_count(), caps.identify, 1),
            "naming": pool(settings.identify_vision_worker_count(), caps.identify, 2),
            "note": "Worker counts apply to the next scan; a running pool cannot be resized.",
        })
    }

    pub fn status(&self) -> Value {
        let tasks: Vec<_> = self.hub.snapshot().iter().map(|t| json!({"id":t.id,"label":t.label,"detail":t.detail,"state":format!("{:?}",t.state).to_lowercase(),"done":t.done,"total":t.total,"elapsed":t.elapsed.as_secs_f64(),"eta":t.eta.map(|d|d.as_secs_f64()),"error":t.error})).collect();
        let finishing = self.finishing.load(Ordering::Acquire);
        let (active_job, ended) = {
            let active = lock(&self.active);
            (
                active
                    .as_ref()
                    .filter(|(_, s)| !s.is_finished() || finishing)
                    .map(|(j, _)| *j),
                active
                    .as_ref()
                    .filter(|(_, s)| s.is_finished() && !finishing)
                    .map(|(j, _)| *j),
            )
        };
        let operations: Vec<_> = lock(&self.operations).keys().cloned().collect();
        // Frames the scan that just ended could not read, with a few reasons:
        // the UI says "done with errors" from this instead of calling the album failed.
        let scan = ended.map(|job| {
            let (errors, error_samples) = scan_errors(&lock(&self.reader), job);
            json!({"job": job, "errors": errors, "error_samples": error_samples})
        });
        // The albums waiting their turn, in the order they will start.
        let queue: Vec<i64> = lock(&self.queue).iter().copied().collect();
        // Model updates waiting: the Settings entry's small dot.
        let model_updates = crate::updates::waiting();
        let reply = json!({"revision":self.hub.version(),"tasks":tasks,"log":self.hub.log(),"operations":operations,"activeJob":active_job,"queue":queue,"scan":scan,"modelUpdates":model_updates});
        // The plug-in's albums status follows the scans (throttled inside);
        // the window's pump reads this often enough to carry it.
        crate::lightroom_requests::maybe_write(self, false);
        reply
    }

    /// What this album's scan is doing right now, for the worker screen's entry
    /// and re-entry: running with its live snapshot, waiting its turn, or how it
    /// ended. The screen reads this instead of depending on catching the event
    /// stream, so a queued, stopped or finished album still has a page.
    pub fn scan_status(&self, job: i64) -> Result<Value> {
        let controls = self.stage_controls_json(job);
        let running = {
            let active = lock(&self.active);
            active
                .as_ref()
                .filter(|(running, scan)| {
                    *running == job
                        && (!scan.is_finished() || self.finishing.load(Ordering::Acquire))
                })
                .map(|_| ())
        };
        if running.is_some() {
            let paused = self.stage_control(job).held();
            let snapshot = self
                .progress()
                .filter(|progress| progress.job() == job)
                .map(|progress| json!(progress.snapshot()));
            return Ok(json!({
                "state": "running",
                "paused": paused,
                "progress": snapshot,
                "queue_position": Value::Null,
                "errors": 0,
                "error_samples": Vec::<String>::new(),
                "resume_stage": Value::Null,
                "stage_controls": controls,
            }));
        }
        // The line in front of this album, counting from 1 (1 = starts next).
        let place = {
            let queue = lock(&self.queue);
            queue
                .iter()
                .position(|waiting| *waiting == job)
                .map(|place| place + 1)
        };
        let (status, settings): (String, Option<String>) = {
            let reader = lock(&self.reader);
            reader
                .query_row(
                    "SELECT status,settings_json FROM jobs WHERE id=?",
                    [job],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(err)?
                .ok_or("No such album")?
        };
        if place.is_some() || status == "queued" {
            return Ok(json!({
                "state": "queued",
                "paused": false,
                "progress": Value::Null,
                "queue_position": place,
                "errors": 0,
                "error_samples": Vec::<String>::new(),
                "resume_stage": Value::Null,
                "stage_controls": controls,
            }));
        }
        let (errors, error_samples) = scan_errors(&lock(&self.reader), job);
        // A finished run keeps the status it recorded. Anything else is not in
        // the one-scan slot any more (a crash, a restart, or an album that was
        // only indexed), so it stopped where it was and a resume picks it up.
        let state = match status.as_str() {
            "done" | "done_errors" | "stopped" | "error" => status.as_str(),
            _ => "stopped",
        };
        let map = serde_json::from_str::<Map<String, Value>>(settings.as_deref().unwrap_or(""))
            .unwrap_or_default();
        Ok(json!({
            "state": state,
            "paused": false,
            "progress": Value::Null,
            "queue_position": Value::Null,
            "errors": errors,
            "error_samples": error_samples,
            "resume_stage": resume_tail(&map).word(),
            "identify_skipped": lock(&self.worklog).identify_skipped(job),
            "stage_controls": controls,
        }))
    }

    /// The album's pause/skip stage sets, as the run screen hydrates them.
    fn stage_controls_json(&self, job: i64) -> Value {
        let control = self.stage_control(job);
        json!({
            "paused": control.paused_stages(),
            "skipped": control.skipped_stages(),
        })
    }

    fn jobs(&self) -> Result<Vec<Value>> {
        let current = lock(&self.settings).clone();
        let fallback_gap = current.burst_gap;
        let reader = lock(&self.reader);
        let mut jobs = rows(&reader, "SELECT j.*, (SELECT count(*) FROM images i WHERE i.job_id=j.id AND COALESCE(i.copy_of,0)=0) AS total, (SELECT count(*) FROM images i WHERE i.job_id=j.id AND i.status='done' AND COALESCE(i.copy_of,0)=0) AS done, (SELECT count(*) FROM images i WHERE i.job_id=j.id AND i.status='error' AND COALESCE(i.rejected,0)=0 AND COALESCE(i.copy_of,0)=0) AS errors, (SELECT count(*) FROM images i WHERE i.job_id=j.id AND COALESCE(i.copy_of,0)<>0) AS copies FROM jobs j ORDER BY j.id DESC", [])?;
        for job in &mut jobs {
            if job["errors"].as_i64().unwrap_or(0) > 0 {
                if let Some(id) = job["id"].as_i64() {
                    job["error_samples"] = json!(scan_errors(&reader, id).1);
                }
            }
            if job["label"].as_str().is_none_or(|s| s.trim().is_empty()) {
                job["label"] = json!(Path::new(job["root"].as_str().unwrap_or_default())
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy());
            }
            // The album's own burst gap, or the global default when it has none.
            job["burst_gap"] = json!(conrod_core::settings::burst_gap_or_default(fallback_gap));
            // What a Continue would do first, so its button can name the stage.
            let on = crate::operations::stages_on(&current, job["settings_json"].as_str());
            job["identify_resume_stage"] = job["id"]
                .as_i64()
                .and_then(|id| identify_resume_stage(&reader, id, on))
                .map_or(Value::Null, |stage| json!(stage));
            // The stages this album does not run, so a screen can say so.
            job["identify_off"] = json!(on.off());
            job["identify_why"] =
                crate::operations::stages_why(&current, job["settings_json"].as_str()).into();
            if let Some(sj) = job.get("settings_json").and_then(|v| v.as_str()) {
                if let Ok(mut val) = serde_json::from_str::<Map<String, Value>>(sj) {
                    // An album stored before per-album gaps means the old
                    // effective default, not its ignored 4.0 sentinel.
                    conrod_core::settings::migrate_burst_gap(&mut val);
                    if let Some(profile) = val.get("scan_profile").and_then(|p| p.as_str()) {
                        job["scan_profile"] = json!(profile);
                    }
                    if let Some(gap) = val.get("burst_gap").and_then(Value::as_f64) {
                        job["burst_gap"] = json!(conrod_core::settings::burst_gap_or_default(gap));
                    }
                }
            }
        }
        Ok(jobs)
    }

    /// The review payload, typed for the UI: the same SQL as [`review_payload`],
    /// with the album's entry list reconciled in.
    ///
    /// Opening an album for review is also where never-measured frames of an
    /// older album get their composition pass, quietly and in the background
    /// (see `composition::measure_missing_quiet`): the read itself never
    /// waits on it, and the writes it lands bump the library version the
    /// window polls, so the labels arrive without reopening the album.
    pub fn review_data(self: &Arc<Self>, job: i64) -> Result<ReviewPayload> {
        crate::composition::measure_missing_quiet(self, job);
        let mut payload = review_payload_typed(&lock(&self.reader), job)?;
        let settings = crate::operations::settings(self, job)?;
        payload.newest_after_id = settings.newest_session_after_id;
        if ShootPreset::parse(&settings.scan_profile) == ShootPreset::AutoDealer {
            let tags: Vec<conrod_core::dealer::DealerTag> = payload
                .frames
                .iter()
                .filter_map(|f| conrod_core::dealer::DealerTag::from_json(f.dealer_tag.as_deref()))
                .collect();
            if settings.use_dealer_tagger || !tags.is_empty() {
                payload.dealer_checklist = Some(conrod_core::dealer::checklist(
                    tags.iter(),
                    settings.dealer_drive_side(),
                ));
            }
        }
        if let Some(list) = crate::analyze::entries_for(&settings) {
            reconcile_typed(&mut payload.detections, &list);
        }
        Ok(payload)
    }

    /// A number that moves with every write to the library, for next to nothing.
    /// The reader never writes, so SQLite counts all of them.
    pub fn library_version(&self) -> Option<i64> {
        lock(&self.reader)
            .query_row("PRAGMA data_version", [], |row| row.get(0))
            .ok()
    }

    fn review(self: &Arc<Self>, job: i64) -> Result<Value> {
        serde_json::to_value(self.review_data(job)?).map_err(err)
    }

    /// What the identify pass has read in this album: numbers, plates and the
    /// vision model's attributes. A light query for the identifications list,
    /// not the whole review payload.
    fn identified(&self, job: i64) -> Result<Value> {
        let db = lock(&self.reader);
        let rows = rows_compact(
            &db,
            "SELECT d.id,d.image_id,d.cls,d.region_type,d.crop_path,d.number,d.plate,d.number_conf,d.plate_conf,
                    d.attributes,d.quality,d.reviewed,d.rejected,d.group_key,
                    i.path AS frame_path,i.thumb_path AS frame_thumb
             FROM detections d JOIN images i ON i.id=d.image_id
             WHERE i.job_id=?1 AND COALESCE(i.copy_of,0)=0
               AND (COALESCE(d.number,'')<>'' OR COALESCE(d.plate,'')<>''
                    OR COALESCE(d.attributes,'') NOT IN ('','{}','null'))
             ORDER BY COALESCE(d.reviewed,0) ASC,
                      (COALESCE(d.number,'')='' AND COALESCE(d.plate,'')='') ASC,
                      d.image_id, d.id",
            [job],
        )?;
        let unreviewed = rows
            .iter()
            .filter(|row| row["reviewed"].as_i64() != Some(1))
            .count();
        Ok(json!({
            "total": rows.len(),
            "unreviewed": unreviewed,
            "rows": rows,
        }))
    }

    fn mark(&self, a: &MarkArgs) -> Result<Value> {
        if let Some(Some(stars)) = a.stars {
            if !(0..=5).contains(&stars) {
                return Err("Stars must be 0–5 or null".into());
            }
        }
        let db = lock(&self.db);
        let tx = db.unchecked_transaction().map_err(err)?;
        // A mark on an image that is no longer there (the album changed
        // while Review was open) is an error, not a silent no-op (#57).
        // Checked inside the transaction, before any update lands.
        let exists: Option<i64> = tx
            .query_row("SELECT id FROM images WHERE id=?", [a.image_id], |r| {
                r.get(0)
            })
            .optional()
            .map_err(err)?;
        if exists.is_none() {
            return Err(format!("No such image: {}", a.image_id));
        }
        if let Some(stars) = a.stars {
            tx.execute(
                "UPDATE images SET stars=? WHERE id=?",
                params![stars, a.image_id],
            )
            .map_err(err)?;
            tx.execute(
                "UPDATE detections SET stars=? WHERE image_id=?",
                params![stars, a.image_id],
            )
            .map_err(err)?;
        }
        if let Some(rejected) = a.rejected {
            // Frame-level only: a rejected frame sets its subjects aside at
            // read time (`verdict::subject_excluded` asks the frame first), so
            // per-subject rejects and cull reasons are left exactly as they
            // were. Writing them here destroyed a subject's hand reject (and
            // its reason) the moment the frame's reject was taken back.
            tx.execute(
                "UPDATE images SET rejected=?,picked=CASE WHEN ?1=0 THEN picked ELSE 0 END WHERE id=?2",
                params![rejected, a.image_id],
            )
            .map_err(err)?;
        }
        if let Some(picked) = a.picked {
            tx.execute(
                "UPDATE images SET picked=?,rejected=CASE WHEN ?1=0 THEN rejected ELSE 0 END WHERE id=?2",
                params![picked, a.image_id],
            )
            .map_err(err)?;
        }
        tx.commit().map_err(err)?;
        Ok(Value::Null)
    }

    fn start_scan(self: &Arc<Self>, a: &ScanArgs) -> Result<Value> {
        use crate::commands::ScanStage;
        if a.stage == ScanStage::Identify {
            // The album's own scope applies: the scan sheet's `identifyScope`
            // belongs to a new album's settings, and the identify command
            // carries the one-off override.
            return crate::operations::identify(
                self,
                a.job_id.ok_or("Identify requires an existing album")?,
                None,
                false,
            );
        }
        // Validate cheap inputs BEFORE starting the `Indexing album` hub task,
        // so bad paths or empty folders never drop an unfinished Task into the
        // activity log as "stopped without finishing".
        let base_settings = lock(&self.settings).clone();
        let validated_root = if a.job_id.is_none() {
            let opened = crate::spelling::open_folder(Path::new(
                a.root.as_deref().ok_or("Choose a photo folder")?,
            ))
            .map_err(|e| format!("Could not open folder: {e}"))?;
            if !opened.is_dir() {
                return Err("Choose a photo folder".into());
            }
            if let Some(strictness) = a.blur_strictness.as_deref() {
                if !conrod_core::settings::BLUR_WORDS.contains(&strictness) {
                    return Err("Strictness must be critical, strict, moderate or lenient".into());
                }
            }
            if let Some(gap) = a.burst_gap {
                if !(gap.is_finite() && gap > 0.0) {
                    return Err("Burst gap must be a positive number of seconds".into());
                }
            }
            Some(opened.settle(&lock(&self.reader))?)
        } else {
            None
        };

        // How the photographer spelled the folder, when the album is not stored
        // under that spelling: an album made for Lightroom remembers it.
        let given_spelling = validated_root
            .as_ref()
            .and_then(|folder| folder.given.as_ref())
            .map(|given| given.to_string_lossy().into_owned());
        let task = self.hub.start("Indexing album", 0);
        struct PreparedScan {
            job: i64,
            paths: Vec<PathBuf>,
            stage: ScanStage,
            from: Tail,
            existing: bool,
            duplicates: usize,
            added: usize,
            settings: Settings,
            /// This run writes nothing into the source files, whatever the
            /// album's stored `auto_apply` says (a read-only card run, or the
            /// import sheet unticked for an album that already exists).
            suppress_auto_apply: bool,
            early: Option<Value>,
            /// Photos found but refused because their path is not valid
            /// UTF-8: reported to the caller, never stored lossily.
            skipped: Vec<PathBuf>,
            /// Photos the request named that are not there any more.
            missing_photos: usize,
        }
        let prepared: Result<PreparedScan> = (|| {
            let mut settings = base_settings;
            // This run writes nothing into the source files: an explicit
            // read-only run, or the import sheet unticked (which an album
            // that already exists must honour for this run too, not only at
            // creation). The album's stored `auto_apply` choice is
            // untouched, so a later explicit Export still writes. A run
            // that says nothing either way (a resume, the queue, the
            // watcher) inherits the read-only promise stored with the
            // unfinished run; only an explicit writable answer lifts it.
            let suppress_requested = a.read_only == Some(true) || a.auto_apply == Some(false);
            let writable_requested =
                !suppress_requested && (a.read_only == Some(false) || a.auto_apply == Some(true));
            let suppress_auto_apply = suppress_requested;
            // How far this run's tail goes, which stage it reads at, and what the
            // import found. A resume keeps the album's own stage; a folder that is
            // already an album only gains the frames it does not have yet.
            if let Some(job) = a.job_id {
                let db = lock(&self.db);
                let stored: String = db
                    .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
                        r.get(0)
                    })
                    .optional()
                    .map_err(err)?
                    .ok_or("No such album")?;
                let map = serde_json::from_str::<Map<String, Value>>(&stored).unwrap_or_default();
                settings = settings.apply(&map);
                let suppress_auto_apply =
                    suppress_requested || (!writable_requested && stored_read_only_run(&map));
                let paths = unfinished_paths(&db, job)?;
                // Frames left to read start the pipeline at the scan again; with
                // none, continue at the stage the album stopped in.
                let from = if paths.is_empty() {
                    resume_tail(&map)
                } else {
                    Tail::Scan
                };
                Ok(PreparedScan {
                    job,
                    paths,
                    stage: stored_stage(&map),
                    from,
                    existing: true,
                    duplicates: 0,
                    added: 0,
                    settings,
                    suppress_auto_apply,
                    early: None,
                    skipped: Vec::new(),
                    missing_photos: 0,
                })
            } else {
                let folder = validated_root.expect("validated above");
                let root = folder.root.clone();
                // Exactly the named photos when Lightroom sent a keep list:
                // only their folders are read, never the ancestor's listing,
                // so nothing unsent is ever pulled in. The list counts for
                // this scan only and is NOT kept on the album: a later plain
                // import of the folder finds everything in it again (resume
                // needs no list -- it works by job id from the frames
                // already in the library). Named photos that are gone are
                // counted, not hidden.
                let named: Vec<String> = a.only_photos.clone();
                let (skipped, mut found, missing_photos) = if named.is_empty() {
                    let discovered = crate::discover_files(&root, a.recursive);
                    (discovered.skipped, discovered.paths, 0)
                } else {
                    let mut there = Vec::new();
                    let mut gone = 0usize;
                    for name in &named {
                        let path = folder.as_listed(name);
                        if path.is_file() {
                            there.push(path);
                        } else {
                            gone += 1;
                        }
                    }
                    (Vec::new(), there, gone)
                };
                if !a.leave_out.is_empty() {
                    let out: std::collections::HashSet<&str> =
                        a.leave_out.iter().map(String::as_str).collect();
                    found.retain(|path| {
                        !out.contains(crate::importing::within(&root, path).as_str())
                    });
                }
                if found.is_empty() {
                    if !skipped.is_empty() {
                        return Err(format!(
                            "No photos could be imported from that folder: {} photo{} skipped because {} path is not valid UTF-8 ({}); rename {} to a UTF-8 name and import again",
                            skipped.len(),
                            if skipped.len() == 1 { "" } else { "s" },
                            if skipped.len() == 1 { "its" } else { "their" },
                            skipped
                                .iter()
                                .map(|path| path.display().to_string())
                                .collect::<Vec<_>>()
                                .join(", "),
                            if skipped.len() == 1 { "it" } else { "them" },
                        ));
                    }
                    return Err("No CR2, CR3 or JPEG photos found in that folder".into());
                }
                // Import planning and writes must see the same database state.
                let mut db = lock(&self.db);
                let tx = db
                    .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                    .map_err(err)?;
                let plan = plan_import(&tx, &folder, &found)?;
                if let Some(job) = plan.album {
                    // The folder already is an album: it gains only the frames it
                    // has not seen, and keeps the settings it was created with.
                    let added = plan.fresh.len();
                    if added == 0 {
                        return Ok(PreparedScan {
                            job,
                            paths: Vec::new(),
                            stage: ScanStage::Index,
                            from: Tail::Scan,
                            existing: true,
                            duplicates: plan.duplicates,
                            added: 0,
                            settings,
                            suppress_auto_apply,
                            early: Some(json!({
                                "jobId": job,
                                "duplicates": plan.duplicates,
                                "added": 0,
                                "existing": true,
                                "scanning": false,
                            })),
                            skipped,
                            missing_photos,
                        });
                    }
                    // The newest session starts after everything the album
                    // already holds: record that edge with the frames that
                    // cross it, in the same transaction. The read-only
                    // promise rides in that transaction too: this run's
                    // answer, or the unfinished run's stored one.
                    let prior_stored: String = tx
                        .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
                            r.get(0)
                        })
                        .map_err(err)?;
                    let prior_map: Map<String, Value> =
                        serde_json::from_str(&prior_stored).unwrap_or_default();
                    let suppress_auto_apply = suppress_requested
                        || (!writable_requested && stored_read_only_run(&prior_map));
                    let prior_max = max_image_id(&tx, job)?;
                    conrod_store::add_images(&tx, job, &plan.fresh).map_err(err)?;
                    set_newest_boundary(&tx, job, prior_max)?;
                    write_read_only_run(&tx, job, suppress_auto_apply)?;
                    let stored: String = tx
                        .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
                            r.get(0)
                        })
                        .map_err(err)?;
                    tx.commit().map_err(err)?;
                    let map =
                        serde_json::from_str::<Map<String, Value>>(&stored).unwrap_or_default();
                    settings = settings.apply(&map);
                    // The sheet can still ask for an index-only import; otherwise
                    // the new frames are read the way the album was created.
                    let stage = if a.stage == ScanStage::Index {
                        ScanStage::Index
                    } else {
                        stored_stage(&map)
                    };
                    Ok(PreparedScan {
                        job,
                        paths: unfinished_paths(&db, job)?,
                        stage,
                        from: Tail::Scan,
                        existing: true,
                        duplicates: plan.duplicates,
                        added,
                        settings,
                        suppress_auto_apply,
                        early: None,
                        skipped,
                        missing_photos,
                    })
                } else if plan.fresh.is_empty() {
                    // Every frame is already in another album. Nothing is created:
                    // report the album that holds them so the sheet can say so.
                    let sql = if cfg!(windows) {
                        "SELECT job_id FROM images WHERE path=? COLLATE NOCASE LIMIT 1"
                    } else {
                        "SELECT job_id FROM images WHERE path=? LIMIT 1"
                    };
                    let holds = |path: &Path| -> Result<Option<i64>> {
                        tx.query_row(sql, [path.to_string_lossy().as_ref()], |r| r.get(0))
                            .optional()
                            .map_err(err)
                    };
                    let mut holder = holds(&found[0])?;
                    for other in folder.other_names(&found[0]) {
                        if holder.is_some() {
                            break;
                        }
                        holder = holds(&other)?;
                    }
                    Ok(PreparedScan {
                        job: holder.unwrap_or(0),
                        paths: Vec::new(),
                        stage: ScanStage::Index,
                        from: Tail::Scan,
                        existing: true,
                        duplicates: plan.duplicates,
                        added: 0,
                        settings,
                        suppress_auto_apply,
                        early: Some(json!({
                            "jobId": holder,
                            "duplicates": plan.duplicates,
                            "added": 0,
                            "existing": true,
                            "scanning": false,
                        })),
                        skipped,
                        missing_photos,
                    })
                } else {
                    // The sheet's choices belong to the album being created, not to the
                    // global defaults: they are written once, into its settings_json.
                    let profile = a
                        .scan_profile
                        .as_deref()
                        .or(a.profile.as_deref())
                        .unwrap_or(&settings.scan_profile);
                    // A type with no trained reader falls back for a NEW album only:
                    // an existing album keeps its stored type when it is opened or
                    // rescanned (its lanes are read from settings_json as written).
                    let chosen = ShootPreset::parse(profile);
                    let preset = conrod_core::capabilities::resolve_preset(chosen, &settings);
                    if preset != chosen {
                        task.detail(format!(
                            "Shoot type `{}` is not available in this build; using `{}`",
                            chosen.name(),
                            preset.name()
                        ));
                    }
                    settings.scan_profile = preset.name().into();
                    // A first import is its own newest session: every frame
                    // it adds is newer than the boundary 0.
                    settings.newest_session_after_id = 0;
                    // The photographer's own defaults for this type, copied in now:
                    // the album keeps them whatever the profile does later.
                    settings.take_profile_defaults();
                    // The profile is global; the album keeps only its copy.
                    settings.user_profile = Map::new();
                    if let Some(read) = a.read_plates {
                        settings.read_plates = read;
                    }
                    if let Some(read) = a.read_numbers {
                        settings.read_numbers = read;
                    }
                    if let Some(map) = &a.overrides {
                        // Only known features, only booleans.
                        settings.overrides =
                            conrod_core::profile::Overrides::from_map(map).to_map();
                    }
                    if let Some(strictness) = a.blur_strictness.as_deref() {
                        settings.blur_strictness = strictness.to_string();
                        settings.blur_explicit = true;
                    }
                    if let Some(gap) = a.burst_gap {
                        settings.burst_gap = gap;
                    }
                    // The grouping sheet's choices go through the same normalisers the
                    // settings loader and regroup use: an unknown word is "normal", and
                    // a pause is clamped to the 0..=10 the cut honours (0 disables it).
                    if let Some(stacks) = a.grouping_stacks {
                        settings.grouping_stacks = stacks;
                    }
                    if let Some(word) = a.grouping_sensitivity.as_deref() {
                        settings.grouping_sensitivity = conrod_core::bursts::sensitivity_word(word);
                    }
                    if let Some(pause) = a.grouping_pause {
                        settings.grouping_pause = conrod_core::bursts::clamped_pause(pause);
                    }
                    if let Some(keep) = a.grouping_keep_pans {
                        settings.grouping_keep_pans = keep;
                    }
                    if let Some(merge) = a.grouping_merge {
                        settings.grouping_merge = merge;
                    }
                    if let Some(anchor) = a.grouping_focus_anchor {
                        settings.grouping_focus_anchor = anchor;
                    }
                    if let Some(word) = a.workflow_mode.as_deref() {
                        settings.workflow_mode =
                            conrod_core::settings::workflow_mode_word(word).to_string();
                    }
                    if let Some(word) = a.identify_scope.as_deref() {
                        settings.identify_scope =
                            conrod_core::settings::identify_scope_word(word).to_string();
                    }
                    // The import sheet's one tick: on writes ratings and picks
                    // while the scan runs; off leaves the files alone.
                    if let Some(write) = a.write_rating {
                        settings.write_rating = write;
                    }
                    if let Some(write) = a.write_label {
                        settings.write_label = write;
                    }
                    if let Some(write) = a.mark_burst_picks {
                        settings.mark_burst_picks = write;
                    }
                    if let Some(write) = a.auto_apply {
                        settings.auto_apply = write;
                    }
                    let stage_word = match a.stage {
                        ScanStage::Index => "index",
                        ScanStage::All => "all",
                        _ => "cull",
                    };
                    settings
                        .extra
                        .insert("native_scan_stage".into(), json!(stage_word));
                    let added = plan.fresh.len();
                    // Vision is not copied in: the album follows the global switch
                    // until the photographer sets it for this album alone.
                    // Store `native_scan_stage` at top-level too so `stored_stage`
                    // always finds it directly alongside `native_resume_stage`.
                    let mut stored = json!(settings);
                    if let Some(map) = stored.as_object_mut() {
                        conrod_core::settings::follow_global_vlm(map);
                        map.insert("native_scan_stage".into(), json!(stage_word));
                        map.insert(NEWEST_ARRIVAL_KEY.into(), json!(now()));
                        if suppress_auto_apply {
                            map.insert(READ_ONLY_RUN.into(), json!(true));
                        }
                    }
                    // An album made for a Lightroom request keeps the exact
                    // name Lightroom sent: for a collection the plug-in finds
                    // the album by that label alone. An album that already
                    // exists keeps its own name (the origin merge below only
                    // records where it came from).
                    let label = a
                        .lightroom_origin
                        .as_deref()
                        .map(str::trim)
                        .filter(|origin| !origin.is_empty())
                        .or(a.label.as_deref());
                    let job = conrod_store::create_job(&tx, &root, label, &stored).map_err(err)?;
                    conrod_store::add_images(&tx, job, &plan.fresh).map_err(err)?;
                    tx.commit().map_err(err)?;
                    Ok(PreparedScan {
                        job,
                        paths: plan.fresh,
                        stage: a.stage,
                        from: Tail::Scan,
                        existing: false,
                        duplicates: plan.duplicates,
                        added,
                        settings,
                        suppress_auto_apply,
                        early: None,
                        skipped,
                        missing_photos,
                    })
                }
            }
        })();

        let PreparedScan {
            job,
            paths,
            stage,
            from,
            existing,
            duplicates,
            added,
            settings,
            suppress_auto_apply,
            early,
            skipped,
            missing_photos,
        } = match prepared {
            Ok(p) => p,
            Err(e) => {
                task.fail(e.clone());
                return Err(e);
            }
        };
        // An album that came from Lightroom carries its origin, so the scan's
        // end writes its results package (see `lightroom_requests`).
        if job > 0 {
            if let Some(origin) = a
                .lightroom_origin
                .as_deref()
                .filter(|o| !o.trim().is_empty())
            {
                crate::lightroom_requests::set_origin(self, job, origin);
                if let Some(given) = &given_spelling {
                    crate::lightroom_requests::set_spelling(self, job, given);
                }
            }
            // A new album (or new frames) changes what the plug-in is told.
            crate::lightroom_requests::maybe_write(self, true);
        }
        // Refused photos are said out loud -- in the reply, the task's
        // detail and the activity log -- never dropped silently, and
        // never stored under a lossy spelling and marked done.
        let skipped_warnings: Vec<String> = skipped
            .iter()
            .map(|p| crate::non_utf8_path_message(p))
            .collect();
        if !skipped_warnings.is_empty() {
            for warning in &skipped_warnings {
                self.hub.note(warning.clone());
            }
            let prior = self
                .hub
                .snapshot()
                .iter()
                .find(|t| t.id == task.id())
                .map_or_else(String::new, |t| t.detail.clone());
            let detail = skipped_warnings.join("\n");
            task.detail(if prior.is_empty() {
                detail
            } else {
                format!("{prior}\n{detail}")
            });
        }
        let with_skipped = |mut reply: Value| -> Value {
            if missing_photos > 0 {
                if let Some(object) = reply.as_object_mut() {
                    object.insert("missingPhotos".into(), json!(missing_photos));
                }
            }
            if !skipped.is_empty() {
                if let Some(object) = reply.as_object_mut() {
                    object.insert(
                        "skippedNonUtf8".into(),
                        json!(skipped
                            .iter()
                            .map(|path| path.to_string_lossy().into_owned())
                            .collect::<Vec<_>>()),
                    );
                }
            }
            reply
        };
        // The album's own auto-apply choice, not the global default: the
        // import sheet's tick must actually stop the write pass. A read-only
        // run (or the sheet unticked) stops it whatever the album stored.
        let auto_apply = settings.auto_apply && !suppress_auto_apply;
        if let Some(reply) = early {
            task.finish();
            return Ok(with_skipped(reply));
        }
        if stage == ScanStage::Index {
            if let Err(e) = lock(&self.db)
                .execute("UPDATE jobs SET status='indexed' WHERE id=?", [job])
                .map_err(err)
            {
                task.fail(e.clone());
                return Err(e);
            }
            // An index-only run is finished at once, write pass and all:
            // any read-only promise from an earlier unfinished run ends.
            self.note_read_only_run(job, false);
            task.finish();
            // An album was added or indexed: the plug-in's status follows.
            crate::lightroom_requests::maybe_write(self, true);
            return Ok(with_skipped(
                json!({"jobId": job, "duplicates": duplicates, "added": added, "existing": existing, "scanning": false}),
            ));
        }
        // Cancel any thumbnail backfill on this album (scanning writes thumbnails
        // itself), and refuse if a real album operation (Identify, Rerun, Write)
        // is already running on it so we never fail mid-pipeline.
        let mut waiting_for_fill = None;
        {
            let ops = lock(&self.operations);
            let suffix = format!(":{job}");
            for (k, flag) in ops.iter() {
                if !k.ends_with(&suffix) {
                    continue;
                }
                if k.starts_with("Filling thumbnails:") {
                    flag.store(true, Ordering::Relaxed);
                    waiting_for_fill = Some(k.clone());
                } else {
                    let msg = "This album already has a task running. Wait for it to finish or cancel it first.".to_string();
                    task.fail(msg.clone());
                    return Err(msg);
                }
            }
        }
        if let Some(fill_key) = waiting_for_fill {
            for _ in 0..20 {
                if !lock(&self.operations).contains_key(&fill_key) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
        }

        let mut active = lock(&self.active);
        if let Some((running, _)) = active
            .as_ref()
            .filter(|(_, s)| !s.is_finished() || self.finishing.load(Ordering::Acquire))
        {
            if *running == job {
                let msg = "That album is already scanning".to_string();
                task.fail(msg.clone());
                return Err(msg);
            }
            // One scan at a time: the album is already made (its rows, its
            // settings), so it waits its turn and starts when this one ends.
            // Its read-only promise is stored now, so the queued start (in
            // this process or after a restart) keeps it.
            drop(active);
            self.note_read_only_run(job, suppress_auto_apply);
            task.finish();
            let position = self.enqueue(job)?;
            return Ok(with_skipped(json!({
                "jobId": job,
                "duplicates": duplicates,
                "added": added,
                "existing": existing,
                "scanning": false,
                "queued": true,
                "queuePosition": position,
            })));
        }
        if let Err(e) = lock(&self.db)
            .execute("UPDATE jobs SET status='scanning' WHERE id=?", [job])
            .map_err(err)
        {
            task.fail(e.clone());
            return Err(e);
        }
        // A run that reads frames starts the pipeline at the scan; one that
        // only continues a stage keeps the stage it already recorded.
        if from == Tail::Scan {
            self.note_resume_stage(job, Tail::Scan);
        }
        self.note_read_only_run(job, suppress_auto_apply);
        task.finish();
        let desktop = self.clone();
        let eligibility = self.clone();
        let seeder = self.clone();
        // One progress object per scan: the pools write to it and the app
        // emits its snapshot as `scan-progress`.
        let cfg = crate::operations::settings(self, job).unwrap_or_else(|_| settings.clone());
        let progress = crate::progress::for_scan(
            job,
            &cfg,
            stage == ScanStage::All && scan_identifies(&cfg),
            crate::pace::Paces::load(&self.root),
        );
        crate::operations::describe_stages(&progress, &cfg);
        // Frames an earlier run of this album already read count as done, so a
        // resume reads `500 / 1000` and the counters add up to the album.
        let carried = scalar(
            &lock(&self.reader),
            "SELECT count(*) FROM images WHERE job_id=? AND status='done' AND COALESCE(rejected,0)=0 AND COALESCE(copy_of,0)=0",
            [job],
        )
        .unwrap_or(0)
        .max(0) as u64;
        for stage in ["read", "detect", "sharpness"] {
            progress.carry(stage, carried);
        }
        // The header pass is told the same way: frames whose headers an
        // earlier run already read are seeded, even where a column could
        // never be filled and this run reads the file again.
        let seeded = scalar(
            &lock(&self.reader),
            "SELECT count(*) FROM images WHERE job_id=? AND COALESCE(copy_of,0)=0 AND camera IS NOT NULL AND taken_at IS NOT NULL AND lens IS NOT NULL AND iso IS NOT NULL AND file_size IS NOT NULL",
            [job],
        )
        .unwrap_or(0)
        .max(0) as u64;
        progress.carry_seed(seeded);
        let photos = carried + paths.len() as u64;
        progress.album(photos);
        // Grouping and picking each pass the whole album once, at the end; a run
        // that goes on after them has both behind it.
        for stage in ["group", "pick"] {
            if from > Tail::Group {
                progress.settle(stage, photos);
            } else {
                progress.plan(stage, photos);
            }
        }
        progress.add_found(|found| *found = self.found_in(job));
        lock(&self.worklog).begin(job);
        *lock(&self.progress) = Some(progress.clone());
        // The photographer's persisted controls apply from the first frame: a
        // skipped stage starts skipped, and a paused cull stage starts parked.
        let control = self.stage_control(job);
        control.hold(false);
        for stage in control.skipped_stages() {
            progress.skip_stage(stage);
        }
        let run_seed = from == Tail::Scan && !paths.is_empty();
        let seed_progress = progress.clone();
        let scan = Arc::new(crate::scan_files_with_setup(
            paths,
            settings.clone(),
            ScanProfile::parse(&settings.scan_profile),
            self.hub.clone(),
            Some(progress.clone()),
            move |stop| {
                if !run_seed {
                    seed_progress.end_seed();
                    return;
                }
                // Capture times and seeded units on the background scan thread
                // (never holding `Desktop.active` during IPC!), stopping early
                // if the user cancels while EXIF headers are read.
                let seeding = seeder.hub.start("Reading capture times", 0);
                // A count from the first file, in the activity list and as the
                // scan's "Reading photos" step.
                let tick = |done: u64, total: u64| {
                    seeding.progress(done, total);
                    seed_progress.seed(done, total);
                };
                let seeded =
                    crate::seed::seed_cancellable(&seeder, job, Some(stop), &seed_progress, &tick);
                seed_progress.end_seed();
                match seeded {
                    Ok(_units) if stop.load(Ordering::Relaxed) => {
                        seeding.cancel();
                    }
                    Ok(units) => {
                        seeding.detail(format!("{units} bursts"));
                        seeding.finish();
                    }
                    Err(e) => {
                        seeding.fail(e.clone());
                        seeder
                            .hub
                            .note(format!("Could not seed bursts from capture time: {e}"));
                    }
                }
            },
            move |path| {
                // The frame's row, which a hand reject or a missing row skips.
                let image_id = eligibility
                    .reader
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .query_row(
                        "SELECT id FROM images WHERE job_id=? AND path=? AND COALESCE(rejected,0)=0",
                        params![job, path.to_string_lossy()],
                        |r| r.get::<_, i64>(0),
                    )
                    .ok()?;
                Some(crate::Pickup {
                    image_id,
                    thumb: Some(
                        eligibility
                            .root
                            .join(format!("cache/native/thumb-{image_id}.jpg")),
                    ),
                })
            },
            move |result| match result {
                Ok(frame) => {
                    if let Err(e) = desktop.persist_frame(job, &frame, &settings, true) {
                        // The frame was read but its result could not be
                        // stored. Leaving the row `pending` made the whole
                        // album look unfinished ("The scan did not finish")
                        // even though every other frame was saved. Mark just
                        // this frame failed so the album finishes as
                        // done-with-errors and Resume retries it.
                        let saved = lock(&desktop.db).execute(
                            "UPDATE images SET status='error',error=? WHERE job_id=? AND path=?",
                            params![err(&e), job, frame.path.to_string_lossy()],
                        );
                        if let Err(saved) = saved {
                            desktop.hub.start("Saving scan result", 0).fail(err(saved));
                        }
                        desktop.hub.start("Saving scan result", 0).fail(e);
                    }
                }
                Err((path, e)) => {
                    let saved = lock(&desktop.db).execute(
                        "UPDATE images SET status='error',error=? WHERE job_id=? AND path=?",
                        params![e, job, path.to_string_lossy()],
                    );
                    if let Err(e) = saved {
                        desktop.hub.start("Saving scan result", 0).fail(err(e));
                    }
                }
            },
        ));
        self.finishing.store(true, Ordering::Release);
        *active = Some((job, scan.clone()));
        if control.cull_paused() {
            scan.pause(true);
            for stage in control.paused_stages() {
                if crate::stage_control::cull_stage(stage) {
                    progress.pause_stage(stage);
                }
            }
        }
        drop(active);
        let desktop = self.clone();
        // A one-shot scan runs every stage to the end: bursts and keepers, then
        // identification when the album's preset reads numbers or plates.
        let one_shot = stage == ScanStage::All;
        std::thread::spawn(move || {
            // Guarantees `finishing` is always released even if a post-scan step
            // panics, so the scan slot can never wedge permanently.
            struct FinishingGuard(Arc<Desktop>);
            impl Drop for FinishingGuard {
                fn drop(&mut self) {
                    self.0.finishing.store(false, Ordering::Release);
                }
            }
            let _finishing_guard = FinishingGuard(desktop.clone());

            while !scan.is_finished() {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            let mut stopped = scan.stop.load(Ordering::Relaxed);
            let mut final_status = if stopped {
                "stopped"
            } else if lock(&scan.error).is_some() {
                "error"
            } else {
                "done"
            };
            if !stopped {
                // Only the stages that had not finished run again: a resume
                // continues where the album stopped instead of starting over.
                if from <= Tail::Group {
                    // An identify-only album was not scanned to cull: the automatic
                    // cull the scan just measured is cleared before regrouping picks
                    // keepers, and before the identification lane, so a rescan
                    // cannot put it back. A hand reject, the stars and the measured
                    // scores are left exactly as they are.
                    if one_shot && final_status == "done" {
                        if let Err(e) = desktop.clear_automatic_culls_if_identify(job) {
                            desktop.hub.start("Clearing automatic culls", 0).fail(e);
                        }
                    }
                    desktop.note_resume_stage(job, Tail::Group);
                    // Grouping is one whole-album pass: the pause takes effect at
                    // its edge, and a skipped group keeps the seed bursts.
                    let control = desktop.stage_control(job);
                    if control.is_skipped("group") {
                        if let Some(p) = &desktop.progress() {
                            p.skip_stage("group");
                        }
                    } else {
                        if let Some(p) = &desktop.progress() {
                            p.phase("group");
                        }
                        if control.park_with("group", &scan.stop, desktop.progress().as_deref()) {
                            if let Err(e) = desktop.regroup(job) {
                                desktop.hub.start("Grouping album", 0).fail(e);
                                final_status = "error";
                            }
                        } else {
                            final_status = "stopped";
                        }
                    }
                    if final_status == "done" {
                        desktop.note_resume_stage(job, Tail::Pick);
                    }
                }
                // Composition labels, measured right after grouping and
                // before the slow identify lane, so they are there when the
                // album opens. Unconditional on `from`: a resume starting
                // after Group (Pick, Identify, Taste) still gets them, and
                // only frames never measured are read. The pass parks on the
                // Pick stage's pause (and the whole-run hold) at its batch
                // boundaries and ends at once on Stop; either way the scan
                // stays stopped and resumable at the stage already recorded.
                // Information only: a failure here fails this task alone and
                // never the scan's result, and no column the photographer
                // owns is written.
                if final_status == "done" {
                    let task = desktop
                        .hub
                        .start(format!("Measuring composition · album {job}"), 0);
                    let control = desktop.stage_control(job);
                    let outcome = {
                        let gate = || control.park_task("pick", &scan.stop, None, &task);
                        crate::composition::measure_unmeasured(
                            &desktop, job, &scan.stop, &task, &gate,
                        )
                    };
                    match outcome {
                        Ok(_) if scan.stop.load(Ordering::Relaxed) => task.cancel(),
                        Ok(_) => task.finish(),
                        Err(e) => task.fail(e),
                    }
                    if scan.stop.load(Ordering::Relaxed) {
                        final_status = "stopped";
                    }
                }
                if final_status == "done" && from <= Tail::Pick {
                    if let Some(p) = &desktop.progress() {
                        p.phase("pick");
                    }
                }
                if final_status == "done" && from <= Tail::Identify {
                    if scan.stop.load(Ordering::Relaxed) {
                        final_status = "stopped";
                    } else {
                        // Identify when this shoot's presets read numbers or plates:
                        // identification is the slow lane, so it runs last and the
                        // scan is not "done" until it is.
                        let wants_identify = one_shot
                            && crate::operations::settings(&desktop, job)
                                .is_ok_and(|cfg| scan_identifies(&cfg));
                        if wants_identify {
                            desktop.note_resume_stage(job, Tail::Identify);
                            // No scope argument: the album's own setting applies
                            // (keepers unless it chose everything).
                            if scan.stop.load(Ordering::Relaxed) {
                                final_status = "stopped";
                            } else if let Err(e) =
                                crate::operations::identify(&desktop, job, None, true)
                            {
                                desktop.hub.start("Identification", 0).fail(e);
                                final_status = "error";
                            } else {
                                // `identify` runs as its own operation; hold the scan
                                // open until it has finished, propagating Stop into
                                // the identify operation's cancel flag.
                                let key = format!("Identifying:{job}");
                                let op_flag = lock(&desktop.operations).get(&key).cloned();
                                while lock(&desktop.operations).contains_key(&key) {
                                    if scan.stop.load(Ordering::Relaxed) {
                                        if let Some(flag) = &op_flag {
                                            flag.store(true, Ordering::Relaxed);
                                        }
                                    }
                                    std::thread::sleep(std::time::Duration::from_millis(100));
                                }
                                if scan.stop.load(Ordering::Relaxed)
                                    || op_flag
                                        .as_ref()
                                        .is_some_and(|flag| flag.load(Ordering::Relaxed))
                                {
                                    final_status = "stopped";
                                } else if let Some(live) = desktop.identify_live() {
                                    let snap = live.snapshot();
                                    if snap["job_id"].as_i64() == Some(job) {
                                        match snap["state"].as_str() {
                                            Some("stopped") => final_status = "stopped",
                                            Some("error") => final_status = "error",
                                            _ => {}
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                // The learned taste order comes last, after the pick it sits
                // beside: without a head file it is skipped without a word.
                if final_status == "done"
                    && from <= Tail::Taste
                    && !scan.stop.load(Ordering::Relaxed)
                {
                    desktop.note_resume_stage(job, Tail::Taste);
                    if let Some(p) = &desktop.progress() {
                        p.phase("pick");
                    }
                    crate::taste::after_scan_with_stop(&desktop, job, &scan.stop);
                }
            }
            // Re-evaluate `stopped` after all post-scan stages so stopping
            // during Group, Pick, Identify, or Taste is never misclassified as
            // `done` and preserves its recorded `native_resume_stage`.
            stopped = stopped || scan.stop.load(Ordering::Relaxed) || final_status == "stopped";
            // Every unit's last stage has finished: make its frames visible in
            // one transaction per burst. A stopped or failed album shows
            // everything instead of looking empty.
            let shown = if stopped || final_status == "error" {
                crate::seed::reveal_all(&desktop, job)
            } else {
                crate::seed::reveal_units(&desktop, job)
                    .or_else(|_| crate::seed::reveal_all(&desktop, job))
            };
            if let Err(e) = shown {
                desktop.hub.start("Showing finished bursts", 0).fail(e);
            }
            // Frames that could not be read are counted, with a few reasons:
            // one unreadable file finishes the album done-with-errors instead
            // of failing it, and a retry of those frames resumes the scan.
            let (incomplete, errors) = {
                let db = lock(&desktop.db);
                // A count that cannot be read counts as incomplete: the scan is
                // not called done on a guess.
                let incomplete: i64 = db
                    .query_row(
                        "SELECT count(*) FROM images WHERE job_id=? AND status!='done' AND COALESCE(rejected,0)=0 AND COALESCE(copy_of,0)=0",
                        [job],
                        |r| r.get(0),
                    )
                    .unwrap_or_else(|e| {
                        desktop.hub.start("Checking scan result", 0).fail(err(e));
                        1
                    });
                let (errors, _) = scan_errors(&db, job);
                (incomplete, errors)
            };
            let outcome = album_status(stopped, final_status == "error", incomplete, errors);
            if !stopped {
                match outcome {
                    "done" => desktop.note_resume_stage(job, Tail::Done),
                    // The failed frames are a scan again, even though the
                    // rest of the pipeline finished.
                    "done_errors" => desktop.note_resume_stage(job, Tail::Scan),
                    // On `error`, keep whichever stage recorded the failure
                    // (`Group`, `Identify`, etc.) so Resume picks up there.
                    _ => {}
                }
            }
            if let Err(e) = lock(&desktop.db)
                .execute("UPDATE jobs SET status=? WHERE id=?", params![outcome, job])
            {
                desktop.hub.start("Saving scan status", 0).fail(err(e));
            }
            if outcome == "done" {
                // This run finished, so its read-only promise ends with it.
                // The captured `auto_apply` above already decided this run,
                // and a stopped or failed run keeps the flag for its resume.
                desktop.note_read_only_run(job, false);
            }
            desktop.recount_found(job);
            // The plug-in's albums status, always once at a scan's end; an
            // album from Lightroom also gets its results package here.
            crate::lightroom_requests::scan_finished(&desktop, job, outcome);
            if let Some(progress) = desktop.run_progress(job) {
                progress.end_last_pass();
                if final_status != "error" {
                    progress.remember(&desktop.root);
                }
                progress.finish(outcome);
            }
            desktop.stage_control(job).hold(false);
            drop(_finishing_guard);
            // Only now is the album no longer "scanning": the plug-in is told.
            crate::lightroom_requests::maybe_write(&desktop, true);
            // The photographer's folders get their verdicts without a second
            // command; unreadable photos are skipped inside `write` so one bad
            // file never withholds stars from the rest of the album.
            if !stopped
                && matches!(outcome, "done" | "done_errors")
                && auto_apply
                && crate::metadata::auto_apply_enabled()
            {
                use crate::metadata::{write, Order, AUTOMATIC};
                let order = Order {
                    automatic: true,
                    ..Order::default()
                };
                if let Err(e) = write(&desktop, job, order) {
                    desktop.hub.start(AUTOMATIC, 0).fail(e);
                }
            }
            desktop.hub.note(if stopped {
                "Scan stopped"
            } else {
                "Album processing updated"
            });
            // FIFO: the album that waited for this one starts now, whether this
            // one finished, failed or was stopped. A new thread runs it so the
            // next start does not happen while this one is still closing.
            if let Some(next) = desktop.take_queued() {
                let waiting = desktop.clone();
                std::thread::spawn(move || {
                    if let Err(e) = waiting.resume_album(next) {
                        waiting.hub.start("Starting the queued album", 0).fail(e);
                    }
                });
            }
        });
        Ok(with_skipped(
            json!({"jobId": job, "duplicates": duplicates, "added": added, "existing": existing, "scanning": true}),
        ))
    }

    /// The shoot's own numbers, for the statistics card in the settings sheet:
    /// what it was taken with, how it was exposed, how the frames and their
    /// detections came out, and how much space the files take.
    ///
    /// An album scanned before the lens/ISO/file-size columns existed is
    /// backfilled here, once: the headers are read with a small disk-bound
    /// pool and each row is written as it is read. A file that has moved is
    /// skipped, never failing the card. Nothing is rounded; the frontend
    /// formats.
    pub fn shoot_stats(&self, job: i64) -> Result<Value> {
        crate::library::require_job(self, job)?;
        let settings = crate::operations::settings(self, job)?;
        let backfilled = self.backfill_shot_details(job)?;
        let db = lock(&self.reader);
        // What every count is about: the album's frames that are done and are
        // not hidden copies of another import.
        const VISIBLE: &str = "i.job_id=? AND i.status='done' AND COALESCE(i.copy_of,0)=0";
        let frames = scalar(
            &db,
            &format!("SELECT COUNT(*) FROM images i WHERE {VISIBLE}"),
            [job],
        )?;
        let copies_hidden = scalar(
            &db,
            "SELECT COUNT(*) FROM images WHERE job_id=? AND COALESCE(copy_of,0)<>0",
            [job],
        )?;
        let totals = rows(
            &db,
            &format!(
                "SELECT COALESCE(SUM(i.file_size),0) AS size_bytes,
                        MIN(i.taken_at) AS taken_from, MAX(i.taken_at) AS taken_to
                   FROM images i WHERE {VISIBLE}"
            ),
            [job],
        )?
        .pop()
        .unwrap_or(Value::Null);
        let cameras = rows(
            &db,
            &format!(
                "SELECT i.camera AS name, COUNT(*) AS count FROM images i
                  WHERE {VISIBLE} AND i.camera IS NOT NULL AND i.camera<>''
                  GROUP BY i.camera ORDER BY count DESC, name"
            ),
            [job],
        )?;
        let lenses = rows(
            &db,
            &format!(
                "SELECT i.lens AS name, COUNT(*) AS count FROM images i
                  WHERE {VISIBLE} AND i.lens IS NOT NULL AND i.lens<>''
                  GROUP BY i.lens ORDER BY count DESC, name"
            ),
            [job],
        )?;
        // The most common value of a setting, or null when the album records
        // none. Ties go to the smaller value, so the card does not flutter
        // between two equally used lenses.
        let mode = |column: &str, skip_blank: bool| -> Result<Value> {
            let blank = if skip_blank {
                format!(" AND i.{column}<>''")
            } else {
                String::new()
            };
            let sql = format!(
                "SELECT i.{column} AS value FROM images i
                  WHERE {VISIBLE} AND i.{column} IS NOT NULL{blank}
                  GROUP BY i.{column} ORDER BY COUNT(*) DESC, value LIMIT 1"
            );
            Ok(rows(&db, &sql, [job])?
                .pop()
                .and_then(|mut row| {
                    row.as_object_mut()
                        .and_then(|object| object.remove("value"))
                })
                .unwrap_or(Value::Null))
        };
        let histogram = |column: &str| -> Result<Vec<Value>> {
            rows(
                &db,
                &format!(
                    "SELECT i.{column} AS value, COUNT(*) AS count FROM images i
                      WHERE {VISIBLE} AND i.{column} IS NOT NULL
                      GROUP BY i.{column} ORDER BY count DESC, value"
                ),
                [job],
            )
        };
        let pans = scalar(
            &db,
            &format!(
                "SELECT COUNT(DISTINCT d.image_id) FROM detections d
                   JOIN images i ON i.id=d.image_id
                  WHERE {VISIBLE} AND COALESCE(d.panning,0)=1"
            ),
            [job],
        )?;
        // A burst is the time burst grouping found: frames shot within the
        // album's gap of each other, per camera. It is what `regroup` reports.
        let bursts = scalar(
            &db,
            &format!(
                "SELECT COUNT(DISTINCT i.time_burst) FROM images i
                  WHERE {VISIBLE} AND i.time_burst IS NOT NULL"
            ),
            [job],
        )?;
        let verdicts = rows(
            &db,
            &format!(
                "SELECT d.sharpness_verdict AS verdict, COUNT(*) AS count
                   FROM detections d JOIN images i ON i.id=d.image_id
                  WHERE {VISIBLE} AND d.sharpness_verdict IS NOT NULL
                  GROUP BY d.sharpness_verdict"
            ),
            [job],
        )?;
        let verdict = |word: &str| -> i64 {
            verdicts
                .iter()
                .find(|row| row["verdict"].as_str() == Some(word))
                .and_then(|row| row["count"].as_i64())
                .unwrap_or(0)
        };
        let af_missing = scalar(
            &db,
            &format!("SELECT COUNT(*) FROM images i WHERE {VISIBLE} AND i.af_x1 IS NULL"),
            [job],
        )?;
        let af_soft = scalar(
            &db,
            &format!(
                "SELECT COUNT(*) FROM images i WHERE {VISIBLE}
                    AND i.af_sharpness IS NOT NULL AND i.af_sharpness < ?"
            ),
            params![job, settings.blurred_below],
        )?;
        // Whether the camera's focus area landed on a subject: the same centre
        // rule `rescore.rs` uses. Geometry needs the preview's size, which a
        // scanned frame always has.
        let af_boxes = rows(
            &db,
            &format!(
                "SELECT i.id, i.af_x1, i.af_y1, i.af_x2, i.af_y2, i.width, i.height,
                        d.x1 AS dx1, d.y1 AS dy1, d.x2 AS dx2, d.y2 AS dy2
                   FROM images i
              LEFT JOIN detections d ON d.image_id=i.id
                    AND COALESCE(d.region_type,'vehicle') IN ('vehicle','person')
                  WHERE {VISIBLE} AND i.af_x1 IS NOT NULL AND i.af_y1 IS NOT NULL
                    AND i.af_x2 IS NOT NULL AND i.af_y2 IS NOT NULL"
            ),
            [job],
        )?;
        let mut found: std::collections::HashMap<i64, (bool, bool)> =
            std::collections::HashMap::new();
        for row in af_boxes {
            let id = row["id"].as_i64().unwrap_or_default();
            let entry = found.entry(id).or_insert((false, false));
            let (Some(dx1), Some(dy1), Some(dx2), Some(dy2)) = (
                row["dx1"].as_f64(),
                row["dy1"].as_f64(),
                row["dx2"].as_f64(),
                row["dy2"].as_f64(),
            ) else {
                continue;
            };
            entry.0 = true;
            let af = [
                row["af_x1"].as_f64().unwrap_or_default(),
                row["af_y1"].as_f64().unwrap_or_default(),
                row["af_x2"].as_f64().unwrap_or_default(),
                row["af_y2"].as_f64().unwrap_or_default(),
            ];
            let (w, h) = (
                row["width"].as_f64().unwrap_or_default(),
                row["height"].as_f64().unwrap_or_default(),
            );
            if w > 0.0 && h > 0.0 && holds_middle([dx1 / w, dy1 / h, dx2 / w, dy2 / h], af) {
                entry.1 = true;
            }
        }
        let af_no_subject = found.values().filter(|(detected, _)| !detected).count() as i64;
        let af_off_subject = found
            .values()
            .filter(|(detected, holds)| *detected && !holds)
            .count() as i64;
        let keepers = scalar(
            &db,
            &format!("SELECT COUNT(*) FROM images i WHERE {VISIBLE} AND {KEEPER}"),
            [job],
        )?;
        let rejected = scalar(
            &db,
            &format!("SELECT COUNT(*) FROM images i WHERE {VISIBLE} AND {REJECTED}"),
            [job],
        )?;
        // A hand star wins over any subject's; no star anywhere is zero, which
        // is a value the card shows rather than an absence.
        let stars = rows(
            &db,
            &format!(
                "SELECT COALESCE(i.stars,
                                (SELECT MAX(d.stars) FROM detections d WHERE d.image_id=i.id),
                                0) AS value,
                        COUNT(*) AS count
                   FROM images i WHERE {VISIBLE} GROUP BY value ORDER BY value"
            ),
            [job],
        )?;
        let most_used = json!({
            "camera": mode("camera", true)?,
            "lens": mode("lens", true)?,
            "f_number": mode("f_number", false)?,
            "shutter": mode("exposure_time", false)?,
            "iso": mode("iso", false)?,
            "focal_length": mode("focal_length", false)?,
        });
        Ok(json!({
            "frames": frames,
            "copies_hidden": copies_hidden,
            "size_bytes": totals["size_bytes"].clone(),
            "backfilled": backfilled,
            "cameras": cameras,
            "lenses": lenses,
            "most_used": most_used,
            "f_numbers": histogram("f_number")?,
            "shutters": histogram("exposure_time")?,
            "isos": histogram("iso")?,
            "focal_lengths": histogram("focal_length")?,
            "pans": pans,
            "bursts": bursts,
            "blurred": verdict("blurred"),
            "soft": verdict("soft"),
            "sharp": verdict("sharp"),
            "af": {
                "frames": frames,
                "missing": af_missing,
                "off_subject": af_off_subject,
                "no_subject": af_no_subject,
                "soft": af_soft,
            },
            "keepers": keepers,
            "rejected": rejected,
            "stars": stars,
            "taken_from": totals["taken_from"].clone(),
            "taken_to": totals["taken_to"].clone(),
            "shooting_seconds": shooting_times(&db, VISIBLE, [job])?.iter().sum::<f64>().round() as i64,
            "catalog_match": crate::lightroom::catalog_match(&db, job)?,
        }))
    }

    /// The whole library in one set of numbers: every album's frames, space,
    /// keepers and quality, and -- across the albums that record all of them --
    /// what was used and how it was exposed.
    ///
    /// An album is "complete" when every one of its visible frames has a
    /// non-empty camera and lens and a non-null ISO, f-number, shutter and
    /// focal length. Gear and exposure lists count complete albums only, so an
    /// album whose headers lacked a lens cannot skew the library's camera
    /// list; every other number covers all albums. Nothing is read from disk:
    /// only the columns a scan already stored are aggregated.
    pub fn global_stats(&self) -> Result<Value> {
        // The blur bar is the app's global one: an album's own strictness is
        // not stored per frame, so it cannot be applied library-wide.
        let blurred_below = lock(&self.settings).blurred_below;
        let db = lock(&self.reader);
        // What every count is about: a frame the scan finished, never a hidden
        // copy of another import.
        const VISIBLE: &str = "i.status='done' AND COALESCE(i.copy_of,0)=0";
        let albums = scalar(
            &db,
            &format!("SELECT COUNT(DISTINCT i.job_id) FROM images i WHERE {VISIBLE}"),
            [],
        )?;
        let frames = scalar(
            &db,
            &format!("SELECT COUNT(*) FROM images i WHERE {VISIBLE}"),
            [],
        )?;
        let copies_hidden = scalar(
            &db,
            "SELECT COUNT(*) FROM images WHERE COALESCE(copy_of,0)<>0",
            [],
        )?;
        let size_bytes = scalar(
            &db,
            &format!("SELECT COALESCE(SUM(i.file_size),0) FROM images i WHERE {VISIBLE}"),
            [],
        )?;
        // The albums whose visible frames all record what a gear list needs.
        // An album with no visible frame is not in the table at all.
        let complete: Vec<i64> = rows(
            &db,
            &format!(
                "SELECT i.job_id AS job FROM images i WHERE {VISIBLE}
                  GROUP BY i.job_id
                 HAVING SUM(CASE WHEN i.camera IS NULL OR i.camera='' THEN 1 ELSE 0 END)=0
                    AND SUM(CASE WHEN i.lens IS NULL OR i.lens='' THEN 1 ELSE 0 END)=0
                    AND SUM(CASE WHEN i.iso IS NULL THEN 1 ELSE 0 END)=0
                    AND SUM(CASE WHEN i.f_number IS NULL THEN 1 ELSE 0 END)=0
                    AND SUM(CASE WHEN i.exposure_time IS NULL THEN 1 ELSE 0 END)=0
                    AND SUM(CASE WHEN i.focal_length IS NULL THEN 1 ELSE 0 END)=0"
            ),
            [],
        )?
        .iter()
        .filter_map(|row| row["job"].as_i64())
        .collect();
        // Only these job ids narrow a gear query; an empty list must never
        // become an empty `IN ()` (which SQLite rejects).
        let scope = if complete.is_empty() {
            String::new()
        } else {
            format!(
                " AND i.job_id IN ({})",
                complete
                    .iter()
                    .map(i64::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            )
        };
        let complete_frames = if complete.is_empty() {
            0
        } else {
            scalar(
                &db,
                &format!("SELECT COUNT(*) FROM images i WHERE {VISIBLE}{scope}"),
                [],
            )?
        };
        let (cameras, lenses, most_used, f_numbers, shutters, isos, focal_lengths) =
            if complete.is_empty() {
                (
                    Vec::new(),
                    Vec::new(),
                    json!({
                        "camera": Value::Null,
                        "lens": Value::Null,
                        "f_number": Value::Null,
                        "shutter": Value::Null,
                        "iso": Value::Null,
                        "focal_length": Value::Null,
                    }),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                )
            } else {
                let cameras = rows(
                    &db,
                    &format!(
                        "SELECT i.camera AS name, COUNT(*) AS count FROM images i
                          WHERE {VISIBLE}{scope} AND i.camera IS NOT NULL AND i.camera<>''
                          GROUP BY i.camera ORDER BY count DESC, name"
                    ),
                    [],
                )?;
                let lenses = rows(
                    &db,
                    &format!(
                        "SELECT i.lens AS name, COUNT(*) AS count FROM images i
                          WHERE {VISIBLE}{scope} AND i.lens IS NOT NULL AND i.lens<>''
                          GROUP BY i.lens ORDER BY count DESC, name"
                    ),
                    [],
                )?;
                // The most common value of a setting. Ties go to the smaller
                // value, as `shoot_stats` does.
                let mode = |column: &str| -> Result<Value> {
                    let sql = format!(
                        "SELECT i.{column} AS value FROM images i
                          WHERE {VISIBLE}{scope} AND i.{column} IS NOT NULL
                          GROUP BY i.{column} ORDER BY COUNT(*) DESC, value LIMIT 1"
                    );
                    Ok(rows(&db, &sql, [])?
                        .pop()
                        .and_then(|mut row| {
                            row.as_object_mut()
                                .and_then(|object| object.remove("value"))
                        })
                        .unwrap_or(Value::Null))
                };
                let histogram = |column: &str| -> Result<Vec<Value>> {
                    rows(
                        &db,
                        &format!(
                            "SELECT i.{column} AS value, COUNT(*) AS count FROM images i
                              WHERE {VISIBLE}{scope} AND i.{column} IS NOT NULL
                              GROUP BY i.{column} ORDER BY count DESC, value"
                        ),
                        [],
                    )
                };
                let most_used = json!({
                    "camera": mode("camera")?,
                    "lens": mode("lens")?,
                    "f_number": mode("f_number")?,
                    "shutter": mode("exposure_time")?,
                    "iso": mode("iso")?,
                    "focal_length": mode("focal_length")?,
                });
                (
                    cameras,
                    lenses,
                    most_used,
                    histogram("f_number")?,
                    histogram("exposure_time")?,
                    histogram("iso")?,
                    histogram("focal_length")?,
                )
            };
        let pans = scalar(
            &db,
            &format!(
                "SELECT COUNT(DISTINCT d.image_id) FROM detections d
                   JOIN images i ON i.id=d.image_id
                  WHERE {VISIBLE} AND COALESCE(d.panning,0)=1"
            ),
            [],
        )?;
        // A burst is one `(album, time_burst)` row: the same burst number in
        // two albums is two bursts. SQLite has no tuple DISTINCT, hence the
        // subquery.
        let bursts = scalar(
            &db,
            &format!(
                "SELECT COUNT(*) FROM (
                     SELECT DISTINCT i.job_id, i.time_burst FROM images i
                      WHERE {VISIBLE} AND i.time_burst IS NOT NULL
                 )"
            ),
            [],
        )?;
        let verdicts = rows(
            &db,
            &format!(
                "SELECT d.sharpness_verdict AS verdict, COUNT(*) AS count
                   FROM detections d JOIN images i ON i.id=d.image_id
                  WHERE {VISIBLE} AND d.sharpness_verdict IS NOT NULL
                  GROUP BY d.sharpness_verdict"
            ),
            [],
        )?;
        let verdict = |word: &str| -> i64 {
            verdicts
                .iter()
                .find(|row| row["verdict"].as_str() == Some(word))
                .and_then(|row| row["count"].as_i64())
                .unwrap_or(0)
        };
        let af_missing = scalar(
            &db,
            &format!("SELECT COUNT(*) FROM images i WHERE {VISIBLE} AND i.af_x1 IS NULL"),
            [],
        )?;
        let af_soft = scalar(
            &db,
            &format!(
                "SELECT COUNT(*) FROM images i WHERE {VISIBLE}
                    AND i.af_sharpness IS NOT NULL AND i.af_sharpness < ?"
            ),
            params![blurred_below],
        )?;
        // Whether the camera's focus area landed on a subject: the same centre
        // rule and per-image grouping `shoot_stats` uses, over every album.
        let af_boxes = rows(
            &db,
            &format!(
                "SELECT i.id, i.af_x1, i.af_y1, i.af_x2, i.af_y2, i.width, i.height,
                        d.x1 AS dx1, d.y1 AS dy1, d.x2 AS dx2, d.y2 AS dy2
                   FROM images i
              LEFT JOIN detections d ON d.image_id=i.id
                    AND COALESCE(d.region_type,'vehicle') IN ('vehicle','person')
                  WHERE {VISIBLE} AND i.af_x1 IS NOT NULL AND i.af_y1 IS NOT NULL
                    AND i.af_x2 IS NOT NULL AND i.af_y2 IS NOT NULL"
            ),
            [],
        )?;
        let mut found: std::collections::HashMap<i64, (bool, bool)> =
            std::collections::HashMap::new();
        for row in af_boxes {
            let id = row["id"].as_i64().unwrap_or_default();
            let entry = found.entry(id).or_insert((false, false));
            let (Some(dx1), Some(dy1), Some(dx2), Some(dy2)) = (
                row["dx1"].as_f64(),
                row["dy1"].as_f64(),
                row["dx2"].as_f64(),
                row["dy2"].as_f64(),
            ) else {
                continue;
            };
            entry.0 = true;
            let af = [
                row["af_x1"].as_f64().unwrap_or_default(),
                row["af_y1"].as_f64().unwrap_or_default(),
                row["af_x2"].as_f64().unwrap_or_default(),
                row["af_y2"].as_f64().unwrap_or_default(),
            ];
            let (w, h) = (
                row["width"].as_f64().unwrap_or_default(),
                row["height"].as_f64().unwrap_or_default(),
            );
            if w > 0.0 && h > 0.0 && holds_middle([dx1 / w, dy1 / h, dx2 / w, dy2 / h], af) {
                entry.1 = true;
            }
        }
        let af_no_subject = found.values().filter(|(detected, _)| !detected).count() as i64;
        let af_off_subject = found
            .values()
            .filter(|(detected, holds)| *detected && !holds)
            .count() as i64;
        let keepers = scalar(
            &db,
            &format!("SELECT COUNT(*) FROM images i WHERE {VISIBLE} AND {KEEPER}"),
            [],
        )?;
        let rejected = scalar(
            &db,
            &format!("SELECT COUNT(*) FROM images i WHERE {VISIBLE} AND {REJECTED}"),
            [],
        )?;
        let spans = shooting_times(&db, VISIBLE, [])?;
        let total_span: f64 = spans.iter().sum();
        let timed_albums = spans.len() as i64;
        Ok(json!({
            "albums": albums,
            "complete_albums": complete.len(),
            "frames": frames,
            "complete_frames": complete_frames,
            "copies_hidden": copies_hidden,
            "size_bytes": size_bytes,
            "cameras": cameras,
            "lenses": lenses,
            "most_used": most_used,
            "f_numbers": f_numbers,
            "shutters": shutters,
            "isos": isos,
            "focal_lengths": focal_lengths,
            "pans": pans,
            "bursts": bursts,
            "blurred": verdict("blurred"),
            "soft": verdict("soft"),
            "sharp": verdict("sharp"),
            "af": {
                "frames": frames,
                "missing": af_missing,
                "off_subject": af_off_subject,
                "no_subject": af_no_subject,
                "soft": af_soft,
            },
            "keepers": keepers,
            "rejected": rejected,
            "shooting_seconds": total_span.round() as i64,
            "average_shoot_seconds": if timed_albums == 0 {
                0
            } else {
                (total_span / timed_albums as f64).round() as i64
            },
            "longest_shoot_seconds": spans.iter().copied().fold(0.0, f64::max).round() as i64,
            "timed_albums": timed_albums,
        }))
    }

    /// Read the lens, ISO and file size of the frames that are missing them.
    /// Resumable by design: every row is written as it is read, so an
    /// interrupted backfill leaves the rest for the next `shoot_stats`.
    fn backfill_shot_details(&self, job: i64) -> Result<i64> {
        let todo = rows(
            &lock(&self.reader),
            "SELECT id, path, lens, iso, file_size FROM images
              WHERE job_id=? AND status='done' AND COALESCE(copy_of,0)=0
                AND (lens IS NULL OR iso IS NULL OR file_size IS NULL)
              ORDER BY id",
            [job],
        )?;
        if todo.is_empty() {
            return Ok(0);
        }
        // Disk-bound, like the preview pool: a little under the cores.
        let workers = std::thread::available_parallelism()
            .map_or(4, |n| n.get() * 4 / 5)
            .clamp(2, 16)
            .min(todo.len());
        let next = AtomicUsize::new(0);
        let done = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..workers {
                let todo = &todo;
                let (next, done) = (&next, &done);
                scope.spawn(move || loop {
                    let n = next.fetch_add(1, Ordering::Relaxed);
                    let Some(row) = todo.get(n) else { break };
                    let Some(id) = row["id"].as_i64() else {
                        continue;
                    };
                    let Some(path) = row["path"].as_str().map(Path::new) else {
                        continue;
                    };
                    let Ok(meta) = std::fs::metadata(path) else {
                        // Moved, renamed or on an unplugged card: skip it and
                        // let a later attempt try again.
                        continue;
                    };
                    let file_size = meta.len() as i64;
                    let exposure = conrod_io::raw::exposure_meta(path).ok();
                    let lens = exposure.as_ref().and_then(|e| e.lens.as_deref());
                    let iso = exposure.as_ref().and_then(|e| e.iso);
                    // Only a value that actually fills a missing column counts:
                    // a header with no lens or ISO leaves those null, and the
                    // card reports the frames it really learned something from.
                    let new_lens = row["lens"].is_null() && lens.is_some();
                    let new_iso = row["iso"].is_null() && iso.is_some();
                    let new_size = row["file_size"].is_null();
                    if !(new_lens || new_iso || new_size) {
                        continue;
                    }
                    let changed = lock(&self.db)
                        .execute(
                            "UPDATE images
                                SET lens=COALESCE(?, lens), iso=COALESCE(?, iso),
                                    file_size=COALESCE(?, file_size)
                              WHERE id=?",
                            params![
                                exposure.as_ref().and_then(|e| e.lens.as_deref()),
                                exposure.as_ref().and_then(|e| e.iso),
                                file_size,
                                id
                            ],
                        )
                        .unwrap_or(0);
                    if changed != 0 {
                        done.fetch_add(1, Ordering::Relaxed);
                    }
                });
            }
        });
        Ok(done.load(Ordering::Relaxed) as i64)
    }

    /// Save one scanned frame. `report` tells the scan screen, which a one-off
    /// pass such as a re-detect must not: its counts are not a scan's.
    pub(crate) fn persist_frame(
        &self,
        job: i64,
        f: &FrameResult,
        settings: &Settings,
        report: bool,
    ) -> Result<()> {
        let image: i64 = self
            .db
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .query_row(
                "SELECT id FROM images WHERE job_id=? AND path=?",
                params![job, f.path.to_string_lossy()],
                |r| r.get(0),
            )
            .map_err(err)?;
        // Encoding and writing the thumbnail is the slow part; do it before taking
        // the write lock, so sixteen workers do not queue behind each other for it.
        let thumb = self.root.join(format!("cache/native/thumb-{image}.jpg"));
        // The scan's lane may have written it already, to show the frame early.
        if !f.thumb_saved {
            save_jpeg(&f.thumb, &thumb)?;
        }
        let db = lock(&self.db);
        let tx = db.unchecked_transaction().map_err(err)?;
        tx.execute("DELETE FROM detections WHERE image_id=?", [image])
            .map_err(err)?;
        for s in &f.subjects {
            insert_subject(&tx, image, s)?;
        }
        write_frame_measurements(&tx, image, f, &thumb)?;
        tx.commit().map_err(err)?;
        if report {
            self.report_frame(job, image, f, settings);
        }
        Ok(())
    }

    /// Tell the scan screen what this frame was: its stars and verdict, and the
    /// running found counts.
    fn report_frame(&self, job: i64, image: i64, f: &FrameResult, settings: &Settings) {
        let Some(progress) = self.run_progress(job) else {
            return;
        };
        // A pan is an extra flag, never a replacement for the sharpness verdict:
        // a panned car can still come out soft, and the strip must say which.
        let panning = f.subjects.iter().any(|subject| subject.panning);
        let verdict = conrod_vision::sharpness::verdict_for(
            f.rating,
            settings.sharp_at,
            settings.blurred_below,
        );
        // "Soft" in the found counts is anything short of sharp; the wall's own
        // card can say blurred.
        let soft = verdict != "sharp";
        let subjects = |region: &str| {
            f.subjects
                .iter()
                .filter(|s| !s.bystander && s.region_type == region)
                .count() as u64
        };
        let (cars, people) = (subjects("vehicle"), subjects("person"));
        progress.add_found(|found| {
            found.cars += cars;
            found.people += people;
            found.subjects += cars + people;
            found.soft += u64::from(soft);
        });
        self.finished(
            job,
            crate::worklog::Kind::Photo,
            image,
            json!({"stars": f.stars, "verdict": verdict, "panning": panning}),
        );
    }

    /// In an "identify" album, clear the automatic cull a scan measured: the
    /// photographer asked for identification, not culling. Only `cull_reason`
    /// is cleared -- a hand reject (`images.rejected`/`detections.rejected`),
    /// the stars, the framing and the measured scores stay as they were.
    /// Returns the number of detections the clear let back in.
    pub(crate) fn clear_automatic_culls(&self, job: i64) -> Result<usize> {
        self.db
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .execute(
                "UPDATE detections SET cull_reason=NULL WHERE image_id IN (SELECT id FROM images WHERE job_id=?)",
                [job],
            )
            .map_err(err)
    }

    /// The scan's finish path: after a one-shot scan of an "identify" album has
    /// finished, drop the automatic cull. "both" and "cull" albums keep it.
    /// Returns whether anything was cleared.
    pub(crate) fn clear_automatic_culls_if_identify(&self, job: i64) -> Result<bool> {
        let cfg = crate::operations::settings(self, job)?;
        if cfg.workflow() != conrod_core::settings::WORKFLOW_IDENTIFY {
            return Ok(false);
        }
        self.clear_automatic_culls(job)?;
        Ok(true)
    }

    /// Group the album's bursts and moments again, in place: no pixels are
    /// read, and nothing a person decided (picked, rejected, stars) is
    /// touched. The keeper of each pass is then chosen again by the same rule
    /// the identify stage uses, so a regroup leaves exactly the keeper a later
    /// pick would choose.
    ///
    /// Returns `{bursts, moments, keepers}`: the counts the UI shows after a
    /// burst-gap or preset change.
    pub(crate) fn regroup(&self, job: i64) -> Result<Value> {
        let task = self.hub.start("Grouping bursts", 0);
        let result = (|| -> Result<Value> {
            // Settings before the write lock: reading them takes it too.
            let cfg = crate::operations::settings(self, job)?;
            let gap = burst_gap(cfg.burst_gap);
            // What this album's stacking rules are: the sensitivity ladder plus its
            // own pause and pan choices.
            let rules = conrod_core::bursts::MomentRules::from_sensitivity(
                &cfg.grouping_sensitivity,
                cfg.grouping_pause,
                cfg.grouping_keep_pans,
            );
            // The grouping is worked out on the reader connection, so the writer
            // is only held to store the result.
            let db = lock(&self.reader);
            let images = rows(
            &db,
            "SELECT id,path,camera,taken_at,rating,width,height,exposure_time,exposure_bias,f_number,focal_length,focus_distance,burst_key,dealer_tag FROM images WHERE job_id=? AND status='done' AND COALESCE(copy_of,0)=0 ORDER BY path",
            [job],
        )?;
            // Keep-together sets from the EXIF: a bracket is meant to hold a dark
            // and a bright frame, so its frames are one unit and are never culled
            // for exposure or blur individually.
            let sets = keep_sets(&images);
            let mut frames: Vec<_> = images
                .iter()
                .map(|v| conrod_core::bursts::Frame {
                    path: v["path"].as_str().unwrap_or_default().into(),
                    camera: v["camera"].as_str().unwrap_or_default().into(),
                    taken: v["taken_at"].as_f64(),
                    burst: 0,
                    unit: 0,
                })
                .collect();
            conrod_core::bursts::assign_bursts(&mut frames, gap);
            // Each image's largest subject, as a box: pixels until normalised below.
            let mut main: std::collections::HashMap<i64, (f64, [f64; 4])> =
                std::collections::HashMap::new();
            // Frames taken as a pan: one continuous action, so their moments merge.
            let mut pans: std::collections::HashSet<i64> = std::collections::HashSet::new();
            // Images whose largest subject is a vehicle: only liveries of vehicles
            // tell one car from another.
            let mut vehicles: std::collections::HashSet<i64> = std::collections::HashSet::new();
            // Frames whose detections the camera's focus area made bystanders: the
            // AF box is their subject, whatever the album's anchor setting says.
            let mut af_subject: std::collections::HashSet<i64> = std::collections::HashSet::new();
            for d in rows(
            &db,
            "SELECT d.image_id AS image,d.x1,d.y1,d.x2,d.y2,d.panning AS pan,COALESCE(d.region_type,'vehicle') AS region,COALESCE(d.bystander,0) AS bystander,COALESCE(d.af_bystander,0) AS af_bystander FROM detections d JOIN images i ON i.id=d.image_id WHERE i.job_id=?",
            [job],
        )? {
            let image = d["image"].as_i64().unwrap_or_default();
            // A bystander is not what the frame is of: it neither anchors the
            // moment nor marks the frame as a pan.
            if d["bystander"].as_i64() == Some(1) {
                if d["af_bystander"].as_i64() == Some(1) {
                    af_subject.insert(image);
                }
                continue;
            }
            let bbox = ["x1", "y1", "x2", "y2"].map(|k| d[k].as_f64().unwrap_or_default());
            let area = (bbox[2] - bbox[0]) * (bbox[3] - bbox[1]);
            if d["pan"].as_i64() == Some(1) {
                pans.insert(image);
            }
            if main.get(&image).is_none_or(|&(seen, _)| area > seen) {
                main.insert(image, (area, bbox));
                if d["region"].as_str() == Some("vehicle") {
                    vehicles.insert(image);
                } else {
                    vehicles.remove(&image);
                }
            }
        }
            // Each image's main subject as fractions of the frame.
            let mut fractions: std::collections::HashMap<i64, [f64; 4]> = images
                .iter()
                .filter_map(|v| {
                    let id = v["id"].as_i64()?;
                    let (w, h) = (v["width"].as_f64()?, v["height"].as_f64()?);
                    let &(_, [x1, y1, x2, y2]) = main.get(&id)?;
                    (w > 0.0 && h > 0.0).then_some((id, [x1 / w, y1 / h, x2 / w, y2 / h]))
                })
                .collect();
            // A frame the detector missed but the camera focused: the AF box (already
            // fractions of the upright frame) is the moment's anchor, so such a frame
            // stays in its car's moment instead of standing beside it, unless the
            // album turned `grouping_focus_anchor` off. Only a frame with no usable
            // detection box falls back to it. The looks below keep to
            // detection boxes on purpose: an AF-only frame's livery is still the
            // car, but measuring a look from a box the detector never confirmed is a
            // larger change than this needs.
            let mut af_boxes: std::collections::HashMap<i64, [f64; 4]> =
                std::collections::HashMap::new();
            for v in rows(
            &db,
            "SELECT id,af_x1,af_y1,af_x2,af_y2 FROM images WHERE job_id=? AND af_x1 IS NOT NULL",
            [job],
        )? {
            let (Some(id), Some(x1), Some(y1), Some(x2), Some(y2)) = (
                v["id"].as_i64(),
                v["af_x1"].as_f64(),
                v["af_y1"].as_f64(),
                v["af_x2"].as_f64(),
                v["af_y2"].as_f64(),
            ) else {
                continue;
            };
            af_boxes.insert(id, [x1, y1, x2, y2]);
        }
            // A frame the focus area rates has no detection box to measure a look
            // from: it is measured on the AF box instead.
            for id in &af_subject {
                if let (false, Some(af)) = (fractions.contains_key(id), af_boxes.get(id)) {
                    fractions.insert(*id, *af);
                }
            }
            // What each frame looks like, measured from its thumbnail once and kept.
            drop(db);
            let looks = crate::looks::load(&self.reader, &self.db, job, &fractions)?;
            // A photo of the empty track is told by the others of its album, so
            // it can only be told now that they are all measured.
            if crate::empty_view::look(self, job, &cfg)? {
                crate::flaw::refresh(&lock(&self.db), job, &cfg)?;
            }
            let mut order: Vec<usize> = (0..frames.len()).collect();
            order.sort_by(|&a, &b| {
                frames[a]
                    .taken
                    .unwrap_or_default()
                    .total_cmp(&frames[b].taken.unwrap_or_default())
                    .then_with(|| frames[a].path.cmp(&frames[b].path))
            });
            let mut moment_frames: Vec<_> = {
                // An album-local id per camera: two bodies' bursts are never joined.
                let mut camera_ids: std::collections::HashMap<String, u32> =
                    std::collections::HashMap::new();
                let mut next_camera = 0u32;
                order
                    .iter()
                    .map(|&i| {
                        let (w, h) = (images[i]["width"].as_f64(), images[i]["height"].as_f64());
                        let id = images[i]["id"].as_i64().unwrap_or_default();
                        let subject = match (main.get(&id), w, h) {
                            (Some(&(_, [x1, y1, x2, y2])), Some(w), Some(h))
                                if w > 0.0 && h > 0.0 =>
                            {
                                Some([x1 / w, y1 / h, x2 / w, y2 / h])
                            }
                            // The album can turn the focus-area anchor off, leaving a
                            // frame the detector missed with no subject at all.
                            _ if cfg.grouping_focus_anchor || af_subject.contains(&id) => {
                                af_boxes.get(&id).copied()
                            }
                            _ => None,
                        };
                        let camera =
                            *camera_ids
                                .entry(frames[i].camera.clone())
                                .or_insert_with(|| {
                                    next_camera += 1;
                                    next_camera - 1
                                });
                        conrod_core::bursts::MomentFrame {
                            burst: i64::from(frames[i].burst),
                            camera,
                            portrait: h.is_some_and(|h| w.is_some_and(|w| h > w)),
                            taken: frames[i].taken,
                            look: looks.get(&id).map(|look| conrod_core::bursts::Look {
                                vehicle: vehicles.contains(&id),
                                ..*look
                            }),
                            subject,
                            panning: pans.contains(&id),
                        }
                    })
                    .collect()
            };
            // The time cut is a fixed gap: join the neighbouring time bursts that
            // are the same subject a few seconds apart before moments are cut, so
            // two stacks of one car become one. The joined group is one time burst
            // from here on, which is what the album shows as its stack.
            if cfg.grouping_merge {
                for (position, &key) in conrod_core::bursts::merge_bursts(&moment_frames)
                    .iter()
                    .enumerate()
                {
                    moment_frames[position].burst = key;
                    frames[order[position]].burst = key as u32;
                }
            }
            let moment_keys = conrod_core::bursts::split_moments_with(&moment_frames, &rules);
            let mut key = vec![0; frames.len()];
            for (&i, moment) in order.iter().zip(moment_keys) {
                key[i] = moment;
            }
            // A bracket, focus stack or interval is one stack in every preset: the
            // frames were shot to be judged together, whatever the shoot type.
            for (i, set) in sets.iter().enumerate() {
                if let Some((first, _)) = set {
                    key[i] = SET_KEY_BASE + first;
                }
            }
            // Dealership stock (`PerAngle`): cluster frames with a confirmed or
            // high-confidence dealer tag by `(tag, physical_side)`. Untouched,
            // medium- and low-confidence frames keep their normal burst/moment keys.
            const ANGLE_KEY_BASE: i64 = 2_000_000;
            let per_angle = ShootPreset::parse(&cfg.scan_profile).group_unit()
                == conrod_core::profile::GroupUnit::PerAngle
                && cfg.grouping_stacks;
            if per_angle {
                let parsed: Vec<Option<(String, Option<String>)>> = images
                    .iter()
                    .enumerate()
                    .map(|(i, v)| {
                        if sets[i].is_some() {
                            return None;
                        }
                        let tag =
                            conrod_core::dealer::DealerTag::from_json(v["dealer_tag"].as_str())?;
                        let (id, side) = tag.angle_group_key()?;
                        Some((id.to_string(), side.map(str::to_string)))
                    })
                    .collect();
                let mut angle_keys: Vec<(String, Option<String>)> =
                    parsed.iter().filter_map(Clone::clone).collect();
                angle_keys.sort();
                angle_keys.dedup();
                for (i, entry) in parsed.iter().enumerate() {
                    if let Some(entry) = entry {
                        if let Ok(pos) = angle_keys.binary_search(entry) {
                            key[i] = ANGLE_KEY_BASE + pos as i64;
                        }
                    }
                }
            }
            if !cfg.grouping_stacks {
                // Stacking turned off for this album: every frame is its own stack,
                // even a bracket's. The key is the frame's place in the order the
                // moments are numbered (time, then path), so it is dense from 1 and
                // the same on every run for the same album.
                for (position, &i) in order.iter().enumerate() {
                    key[i] = position as i64 + 1;
                }
            }
            let bursts = frames
                .iter()
                .map(|frame| frame.burst)
                .collect::<std::collections::BTreeSet<_>>()
                .len();
            let moments = key.iter().collect::<std::collections::BTreeSet<_>>().len();
            // The frames whose moment this regroup changed: a car group cut for the
            // old moment says nothing about the new one.
            let changed: Vec<i64> = images
                .iter()
                .enumerate()
                .filter(|(i, v)| v["burst_key"].as_i64() != Some(key[*i]))
                .filter_map(|(_, v)| v["id"].as_i64())
                .collect();
            let db = lock(&self.db);
            let tx = db.unchecked_transaction().map_err(err)?;
            for (i, frame) in frames.iter().enumerate() {
                let set = sets[i];
                tx.execute(
                "UPDATE images SET burst_key=?,time_burst=?,set_id=?,set_kind=? WHERE job_id=? AND path=?",
                params![
                    key[i],
                    i64::from(frame.burst),
                    set.map(|(id, _)| id),
                    set.map(|(_, kind)| set_kind_name(kind)),
                    job,
                    frame.path
                ],
            )
            .map_err(err)?;
            }
            // A hidden copy keeps no key of its own: nothing may see it as a burst
            // or moment member, even if it is shown again before the next regroup.
            tx.execute(
            "UPDATE images SET burst_key=NULL,time_burst=NULL,set_id=NULL,set_kind=NULL WHERE job_id=? AND COALESCE(copy_of,0)<>0",
            [job],
        )
        .map_err(err)?;
            tx.commit().map_err(err)?;
            if let Some(progress) = self.run_progress(job) {
                progress.settle("group", frames.len() as u64);
            }
            // A frame with no subject in a burst where another frame has one is a
            // shot the detector missed: rate it on the whole frame before the
            // keepers below are picked on the ratings.
            crate::passes::rate_missed_frames(&db, job)?;
            // Car groups were cut per old moment (`Group` numbers them per burst):
            // where a frame changed moment, its group is stale -- a merged moment
            // would keep two cars' groups and so two keepers, a split one a group
            // across two moments. Take them back and cut them afresh from the
            // stored looks; with none to cut from, the moment is one unit.
            let cleared = clear_stale_groups(&db, job, &changed)?;
            let db = if cleared > 0 && cfg.grouping_stacks {
                drop(db);
                let _ = crate::passes::consolidate(self, job, &task);
                lock(&self.db)
            } else {
                db
            };
            // The same rule the identify stage uses, so the keeper regroup leaves
            // is the one a later pick would choose anyway. With stacking off it
            // suggests none (every frame is its own stack, so "best of the stack"
            // would mark every frame and tell the photographer nothing).
            let keepers = crate::passes::pick_of_pass(
                &db,
                job,
                &cfg.lanes(),
                cfg.use_quality_score,
                cfg.identify_decision,
                cfg.auto_pick_min_stars,
            )?["picks"]
                .as_u64()
                .unwrap_or_default();
            task.detail(format!(
                "{bursts} bursts · {moments} moments · {keepers} keepers"
            ));
            if let Some(progress) = self.run_progress(job) {
                progress.settle("pick", frames.len() as u64);
            }
            drop(db);
            self.recount_found(job);
            Ok(json!({"bursts": bursts, "moments": moments, "keepers": keepers}))
        })();
        match &result {
            Ok(_) => task.finish(),
            Err(e) => task.fail(e.clone()),
        }
        result
    }

    /// Confirm, override, or clear one frame's experimental dealership shot tag.
    fn set_dealer_tag(&self, a: &crate::commands::SetDealerTagArgs) -> Result<Value> {
        let (job, existing_raw): (i64, Option<String>) = lock(&self.reader)
            .query_row(
                "SELECT job_id, dealer_tag FROM images WHERE id=?",
                [a.image_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(err)?;
        let existing = conrod_core::dealer::DealerTag::from_json(existing_raw.as_deref());
        let updated: Option<conrod_core::dealer::DealerTag> = match &a.tag {
            Some(None) => None,
            Some(Some(new_tag)) => {
                let tag_id = new_tag.trim();
                if !conrod_core::dealer::is_valid_tag(tag_id) {
                    return Err(format!("Unknown dealership shot tag: {tag_id}"));
                }
                let prev = existing.as_ref();
                let prob = prev
                    .and_then(|p| {
                        if p.tag == tag_id {
                            Some(p.prob)
                        } else {
                            p.top3.iter().find(|c| c.tag == tag_id).map(|c| c.prob)
                        }
                    })
                    .unwrap_or(1.0);
                let side = if conrod_core::dealer::is_side_required(tag_id) {
                    match &a.side {
                        Some(Some(s)) => {
                            let up = s.trim().to_ascii_uppercase();
                            match up.as_str() {
                                "L" | "R" => Some(up),
                                _ => return Err(format!("Invalid vehicle side: {s}")),
                            }
                        }
                        Some(None) => None,
                        None => prev.and_then(|p| p.side.clone()),
                    }
                } else {
                    None
                };
                let side_prob = if side.is_some() {
                    prev.and_then(|p| p.side_prob)
                } else {
                    None
                };
                let flags = prev.map(|p| p.flags).unwrap_or_default();
                let top3 = prev.map(|p| p.top3.clone()).unwrap_or_else(|| {
                    vec![conrod_core::dealer::DealerTagCandidate {
                        tag: tag_id.to_string(),
                        prob,
                    }]
                });
                Some(conrod_core::dealer::DealerTag {
                    tag: tag_id.to_string(),
                    prob,
                    side,
                    side_prob,
                    flags,
                    top3,
                    confirmed: a.confirmed.unwrap_or(true),
                })
            }
            None => {
                let mut cur = existing
                    .ok_or_else(|| "This photo has no dealership tag to update".to_string())?;
                if let Some(side_patch) = &a.side {
                    if conrod_core::dealer::is_side_required(&cur.tag) {
                        cur.side = match side_patch {
                            Some(s) => {
                                let up = s.trim().to_ascii_uppercase();
                                match up.as_str() {
                                    "L" | "R" => Some(up),
                                    _ => return Err(format!("Invalid vehicle side: {s}")),
                                }
                            }
                            None => None,
                        };
                    } else {
                        cur.side = None;
                    }
                }
                cur.confirmed = a.confirmed.unwrap_or(true);
                Some(cur)
            }
        };
        let encoded = match &updated {
            Some(tag) => Some(serde_json::to_string(tag).map_err(err)?),
            None => None,
        };
        lock(&self.db)
            .execute(
                "UPDATE images SET dealer_tag=? WHERE id=?",
                params![encoded, a.image_id],
            )
            .map_err(err)?;
        if let Ok(cfg) = crate::operations::settings(self, job) {
            if ShootPreset::parse(&cfg.scan_profile) == ShootPreset::AutoDealer && !self.scanning()
            {
                let _ = self.regroup(job);
            }
        }
        Ok(json!({
            "imageId": a.image_id,
            "dealer_tag": updated,
        }))
    }

    fn preview(&self, image: i64) -> Result<Value> {
        let output = self.root.join(format!("cache/native/view-{image}.jpg"));
        if !output.is_file() {
            // The scan already recorded an unreadable frame. Do not start a
            // preview task or repeat the decode failure on the status area:
            // the card and the scan already say why this frame is unavailable.
            let (path, status, error): (String, String, Option<String>) = self
                .reader
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .query_row(
                    "SELECT path, status, error FROM images WHERE id=?",
                    [image],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .map_err(err)?;
            if status == "error" {
                return Err(error
                    .filter(|reason| !reason.is_empty())
                    .unwrap_or_else(|| "The photo could not be read".into()));
            }
            let task = self.hub.start("Loading preview", 0);
            // Every failure ends the task with its real error (the pattern at
            // the scan-preparation match above): a `?` here would drop the
            // task unfinished, and the activity log would report a damaged
            // frame's preview as "stopped without finishing" instead of why
            // it could not be made.
            let made: Result<()> = (|| {
                let raw = conrod_io::raw::read(Path::new(&path))?;
                if matches!(raw.orientation, 3 | 6 | 8) || !raw.preview.starts_with(&[0xFF, 0xD8]) {
                    let rgb = Rgb::decode_jpeg(&raw.preview, 1)?.orient(raw.orientation);
                    save_jpeg(&rgb, &output)?;
                } else {
                    // An upright frame's embedded JPEG is the view as it is:
                    // written whole, it skips a full decode and re-encode, the
                    // most of the wait for a frame opened before it was warmed.
                    save_bytes(&raw.preview, &output)?;
                }
                Ok(())
            })();
            match made {
                Ok(()) => task.finish(),
                Err(e) => {
                    task.fail(e.clone());
                    return Err(e);
                }
            }
        }
        Ok(json!(output))
    }

    /// The cached loupe preview of one frame, when one has been made:
    /// the path `preview` writes, without making it. Row builders on the
    /// window's thread use this so a missing preview never turns into a
    /// synchronous decode-and-encode of every frame in an album (L81);
    /// generation stays with `preview`, called off that thread.
    pub fn preview_cached_path(&self, image: i64) -> Option<PathBuf> {
        let output = self.preview_candidate(image);
        output.is_file().then_some(output)
    }

    /// The decoder can try this path even before a warm job has written it.
    pub fn preview_candidate(&self, image: i64) -> PathBuf {
        self.root.join(format!("cache/native/view-{image}.jpg"))
    }

    /// The cached thumbnail of one frame, for the window's thumbnail service.
    pub fn thumb_path(&self, image: i64) -> Option<PathBuf> {
        cached_path(
            &self.reader,
            "SELECT thumb_path FROM images WHERE id=?",
            image,
        )
    }

    /// The cached subject crop of one detection, for the window's crop service.
    pub fn crop_path(&self, detection: i64) -> Option<PathBuf> {
        cached_path(
            &self.reader,
            "SELECT crop_path FROM detections WHERE id=?",
            detection,
        )
    }
}

/// One cached asset's recorded path, if the library has one: the same column
/// the review payload carries, read for one id.
fn cached_path(reader: &Mutex<Connection>, sql: &str, id: i64) -> Option<PathBuf> {
    let reader = reader.lock().unwrap_or_else(|e| e.into_inner());
    reader
        .query_row(sql, [id], |row| row.get::<_, Option<String>>(0))
        .ok()
        .flatten()
        .map(PathBuf::from)
}

/// Store one measured subject of a frame.
/// Store one frame's measured columns (size, sharpness, rating, exposure, EXIF,
/// focus area) without touching its detections or anything a person decided
/// (stars, picked, rejected). The scan's `persist_frame` writes this after
/// replacing the detections; a detect rerun writes it while merging the new
/// boxes into the old rows, so the two cannot disagree about the frame itself.
pub(crate) fn write_frame_measurements(
    tx: &rusqlite::Connection,
    image: i64,
    f: &crate::FrameResult,
    thumb: &Path,
) -> Result<()> {
    // The comp_* columns are taken back with the frame's measurements: a
    // fresh thumbnail and size (and the callers' fresh detections) make any
    // older composition reading stale, and the next pass redoes it.
    let dealer_json = f
        .dealer_tag
        .as_ref()
        .and_then(|tag| serde_json::to_string(tag).ok());
    tx.execute("UPDATE images SET status='done',error=NULL,width=?,height=?,camera=?,taken_at=?,sharpness=?,rating=?,sharpness_whole=?,pan_share=?,thumb_path=?,comp_placement=NULL,comp_mode=NULL,comp_balance_x=NULL,comp_balance_y=NULL,comp_symmetry=NULL,comp_clutter=NULL,comp_lines=NULL,comp_subject_share=NULL,comp_at=NULL,exposure_verdict=?,highlight_clip=?,shadow_clip=?,dark_frame=?,detail_edges=?,white_clip=?,black_clip=?,obstructed=?,empty_view=NULL,flaw=?,tilt_deg=?,converge_deg=?,level_verdict=?,buck_score=?,exposure_time=?,exposure_bias=?,f_number=?,focal_length=?,focus_distance=?,lens=?,iso=?,file_size=?,af_x1=COALESCE(?,af_x1),af_y1=COALESCE(?,af_y1),af_x2=COALESCE(?,af_x2),af_y2=COALESCE(?,af_y2),af_mode=CASE WHEN ? THEN ? ELSE af_mode END,af_sharpness=CASE WHEN ? THEN ? ELSE af_sharpness END,dealer_tag=CASE WHEN ? IS NOT NULL AND NOT (json_valid(dealer_tag) AND COALESCE(json_extract(dealer_tag,'$.confirmed'),0)=1) THEN ? ELSE dealer_tag END WHERE id=?",params![f.size.0 as i64,f.size.1 as i64,f.camera,f.taken,f.whole,f.rating,f.whole_raw,f.pan_share,thumb.to_string_lossy(),f.exposure.as_ref().map(|e| e.verdict),f.exposure.as_ref().map(|e| e.highlight_clip),f.exposure.as_ref().map(|e| e.shadow_clip),f.exposure.as_ref().map(|e| e.dark_frame),f.census.detail_edges,f.census.white_clip,f.census.black_clip,f.census.obstructed.map(|v| v as i64),f.flaw.map(|flaw| flaw.reason()),f.level.as_ref().and_then(|l| l.tilt_deg),f.level.as_ref().and_then(|l| l.verticals_converge_deg),f.level.as_ref().map(|l| l.verdict),f.buck,f.exif.exposure_time,f.exif.exposure_bias,f.exif.f_number,f.exif.focal_length,f.exif.focus_distance,f.lens,f.exif.iso,f.file_size,f.af.map(|a| a.x1),f.af.map(|a| a.y1),f.af.map(|a| a.x2),f.af.map(|a| a.y2),f.af.is_some(),f.af.and_then(|a| a.mode).map(i64::from),f.af.is_some(),f.af_sharpness,dealer_json,dealer_json,image]).map_err(err)?;
    Ok(())
}

/// Take back the car groups of every detection whose group touches a frame
/// that changed moment (`changed` image ids): the group, its size, agreement and
/// colour. Legacy face and eye rows are left alone. Returns how many
/// detections lost a group.
fn clear_stale_groups(db: &rusqlite::Connection, job: i64, changed: &[i64]) -> Result<usize> {
    if changed.is_empty() {
        return Ok(0);
    }
    db.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS regroup_changed(id INTEGER PRIMARY KEY); DELETE FROM regroup_changed;",
    )
    .map_err(err)?;
    let tx = db.unchecked_transaction().map_err(err)?;
    for id in changed {
        tx.execute("INSERT OR IGNORE INTO regroup_changed(id) VALUES(?)", [id])
            .map_err(err)?;
    }
    let cleared = tx
        .execute(
            "UPDATE detections SET group_key=NULL,group_size=NULL,group_agreement=NULL,group_colour_hex=NULL \
             WHERE group_key IS NOT NULL AND COALESCE(region_type,'vehicle') NOT IN ('face','eye') \
             AND image_id IN (SELECT id FROM images WHERE job_id=?1) \
             AND group_key IN (SELECT d.group_key FROM detections d WHERE d.group_key IS NOT NULL \
                 AND COALESCE(d.region_type,'vehicle') NOT IN ('face','eye') \
                 AND d.image_id IN (SELECT id FROM regroup_changed))",
            [job],
        )
        .map_err(err)?;
    tx.commit().map_err(err)?;
    Ok(cleared)
}

pub(crate) fn insert_subject(
    db: &rusqlite::Connection,
    image: i64,
    s: &crate::Subject,
) -> Result<()> {
    db.execute("INSERT INTO detections(image_id,x1,y1,x2,y2,cls,conf,sharpness,rating,rating_verdict,panning,sharp_end,cull_reason,features,heuristic,region_type,quality,attributes,cut_sides,subject_frac,lead_room,framing_score,bystander,af_bystander) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",params![image,s.bbox[0],s.bbox[1],s.bbox[2],s.bbox[3],s.class,s.conf,s.sharpness,s.rating,conrod_vision::sharpness::rating_for(s.rating,0.825,0.606),s.panning,s.sharp_end,s.cull_reason,serde_json::to_string(&s.features).map_err(err)?,s.heuristic,s.region_type,s.quality,Option::<String>::None,s.cut_sides,s.subject_frac,s.lead_room,s.framing_score,s.bystander.then_some(1),s.af_bystander.then_some(1)]).map_err(err)?;
    Ok(())
}

/// Write `bytes` to `path` through a temporary file in the same folder, so a
/// reader never sees half a file.
fn save_bytes(bytes: &[u8], path: &Path) -> Result<()> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(err)?;
        }
    }
    static NEXT_TMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| std::ffi::OsString::from("image.jpg"));
    name.push(format!(".{}.{}.bytes.tmp", std::process::id(), seq));
    let temp = path.with_file_name(name);
    let res = std::fs::write(&temp, bytes)
        .map_err(err)
        .and_then(|()| std::fs::rename(&temp, path).map_err(err));
    if res.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    res
}

pub fn save_jpeg(rgb: &Rgb, path: &Path) -> Result<()> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(err)?;
        }
    }
    static NEXT_TMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| std::ffi::OsString::from("image.jpg"));
    name.push(format!(".{}.{}.tmp", std::process::id(), seq));
    let temp = path.with_file_name(name);
    let res = (|| -> Result<()> {
        {
            let file = std::fs::File::create(&temp).map_err(err)?;
            let mut writer = std::io::BufWriter::new(file);
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut writer, 90)
                .encode(
                    &rgb.data,
                    rgb.width as u32,
                    rgb.height as u32,
                    image::ExtendedColorType::Rgb8,
                )
                .map_err(err)?;
            std::io::Write::flush(&mut writer).map_err(err)?;
        }
        std::fs::rename(&temp, path).map_err(err)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flatpak_is_recognised_by_its_marker_or_its_id() {
        assert_eq!(install_kind_with(None, false), "standard");
        assert_eq!(
            install_kind_with(Some("app.conrod.Conrod"), false),
            "flatpak"
        );
        assert_eq!(install_kind_with(None, true), "flatpak");
        assert_eq!(
            install_kind_with(Some("app.conrod.Conrod"), true),
            "flatpak"
        );
    }

    #[test]
    fn a_preview_that_cannot_be_made_fails_its_task_with_the_real_error() {
        use crate::testkit::Lib;
        let lib = Lib::new("preview-fails");
        let image = lib.frame("bad.jpg", None);
        std::fs::write(lib.root.join("bad.jpg"), b"not a picture").unwrap();

        let err = lib.run("preview", json!({"imageId": image})).unwrap_err();
        assert!(!err.is_empty(), "the caller still gets the failure");

        let task = lib.task("Loading preview");
        assert_eq!(task["state"], "failed");
        assert_eq!(
            task["error"], err,
            "the task keeps the real error, not the dropped-task placeholder"
        );
        assert_ne!(task["error"], "stopped without finishing");
        assert!(
            !lib.d()
                .hub
                .log()
                .iter()
                .any(|l| l.contains("stopped without finishing")),
            "a handled preview failure must not read as an unfinished drop: {:?}",
            lib.d().hub.log()
        );
    }

    #[test]
    fn a_frame_already_marked_unreadable_does_not_start_a_failing_preview_task() {
        use crate::testkit::Lib;
        let lib = Lib::new("preview-unreadable");
        let image = lib.frame("unreadable.jpg", None);
        lib.sql(
            "UPDATE images SET status='error',error='no JPEG preview found' WHERE id=?",
            [image],
        );

        let err = lib.run("preview", json!({"imageId": image})).unwrap_err();
        assert_eq!(err, "no JPEG preview found");
        assert!(
            !lib.d().status()["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|task| task["label"] == "Loading preview"),
            "no preview task should be recorded for a frame the scan already rejected"
        );
    }

    #[test]
    fn a_preview_that_can_be_made_finishes_its_task() {
        use crate::testkit::Lib;
        let lib = Lib::new("preview-made");
        let image = lib.frame("good.jpg", None);
        save_jpeg(
            &Rgb::new(4, 3, vec![128; 4 * 3 * 3]),
            &lib.root.join("good.jpg"),
        )
        .unwrap();

        let out = lib
            .run("preview", json!({"imageId": image}))
            .expect("a readable frame makes its preview");
        assert!(Path::new(out.as_str().expect("preview path")).is_file());

        let task = lib.task("Loading preview");
        assert_eq!(task["state"], "done");
        assert!(task["error"].is_null(), "{task}");
    }

    #[test]
    fn the_gap_setting_honours_an_album_value_and_falls_back_to_the_one_default() {
        assert_eq!(
            burst_gap(Settings::default().burst_gap),
            conrod_core::bursts::DEFAULT_BURST_GAP_SECONDS,
            "the stored default is the one documented default"
        );
        assert_eq!(
            burst_gap(conrod_core::bursts::DEFAULT_BURST_GAP_SECONDS),
            1.5
        );
        for nonsense in [0.0, -2.5, f64::NAN] {
            assert_eq!(burst_gap(nonsense), 1.5, "setting {nonsense} falls back");
        }
        assert_eq!(burst_gap(2.5), 2.5, "a user's gap is honoured");
        assert_eq!(burst_gap(4.0), 4.0, "4.0 is no longer a sentinel");
    }

    #[test]
    fn an_exposure_bracket_becomes_one_keep_set_and_is_never_culled_alone() {
        use crate::testkit::Lib;
        let lib = Lib::new("bracket-set");
        // A landscape album: keep-sets, deliver-most, level. Landscape is off
        // by default, so the override is what brings its policy back.
        crate::lock(&lib.d().settings)
            .preset_overrides
            .insert("landscape".into(), true);
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {"scan_profile": "landscape"}}),
        )
        .unwrap();
        // Four frames on one body, half a second apart, two stops apart: a
        // bracket, not a burst.
        let mut images = Vec::new();
        for (i, shutter) in [1.0 / 100.0, 1.0 / 50.0, 1.0 / 25.0, 1.0 / 12.5]
            .into_iter()
            .enumerate()
        {
            let image = lib.frame(&format!("{i}.jpg"), None);
            lib.sql(
                "UPDATE images SET camera='cam',taken_at=?,exposure_time=?,f_number=8.0,focal_length=24.0 WHERE id=?",
                rusqlite::params![f64::from(i as u32) * 0.5, shutter, image],
            );
            lib.detection(image, "vehicle", 0.5);
            images.push(image);
        }
        let counts = lib.d().regroup(lib.job).unwrap();
        assert_eq!(counts["bursts"], 1);
        assert_eq!(counts["moments"], 1, "the bracket is one stack");
        let kind: String = lib.one("SELECT set_kind FROM images WHERE id=?", [images[0]]);
        assert_eq!(kind, "bracket");
        let set_ids: i64 = lib.one(
            "SELECT count(DISTINCT set_id) FROM images WHERE job_id=? AND set_id IS NOT NULL",
            [lib.job],
        );
        assert_eq!(set_ids, 1);
        let keys: i64 = lib.one(
            "SELECT count(DISTINCT burst_key) FROM images WHERE job_id=?",
            [lib.job],
        );
        assert_eq!(keys, 1, "one key for the whole bracket");

        // A culled (say, darker) bracket frame still competes: the bracket is
        // meant to hold one frame that looks wrong on its own.
        lib.sql(
            "UPDATE detections SET rating=0.9, sharpness=0.9, cull_reason='too blurred' WHERE image_id=?",
            [images[0]],
        );
        lib.sql(
            "UPDATE detections SET rating=0.2, sharpness=0.2, cull_reason='' WHERE image_id=?",
            [images[1]],
        );
        crate::passes::pick_keepers(lib.d(), lib.job).unwrap();
        assert_eq!(
            lib.one::<i64>(
                "SELECT image_id FROM detections WHERE burst_pick=1 AND image_id=?",
                [images[0]]
            ),
            1,
            "the cull exemption lets the bracket's best frame win"
        );
    }

    #[test]
    fn a_time_burst_is_the_frames_shot_within_the_gap_per_camera() {
        use crate::testkit::Lib;
        let lib = Lib::new("time-burst");
        let (a, b, c) = (
            lib.frame("1.jpg", None),
            lib.frame("2.jpg", None),
            lib.frame("3.jpg", None),
        );
        for (taken, image) in [(100.0, a), (100.2, b), (105.0, c)] {
            lib.sql(
                "UPDATE images SET camera='cam',taken_at=? WHERE id=?",
                params![taken, image],
            );
            lib.detection(image, "vehicle", 0.6);
        }
        lib.d().regroup(lib.job).unwrap();
        let time =
            |id: i64| -> Option<i64> { lib.one("SELECT time_burst FROM images WHERE id=?", [id]) };
        assert!(time(a).is_some(), "a regrouped frame has a time burst");
        assert_eq!(time(a), time(b), "0.2 s apart is one time burst");
        assert_ne!(
            time(a),
            time(c),
            "5 s later is another time burst: {:?} vs {:?}",
            time(a),
            time(c)
        );
    }

    #[test]
    fn regroup_in_place_keeps_manual_decisions_and_reports_counts() {
        use crate::testkit::Lib;
        let lib = Lib::new("regroup-preserve");
        let (picked, rejected, starred) = (
            lib.frame("1.jpg", None),
            lib.frame("2.jpg", None),
            lib.frame("3.jpg", None),
        );
        for (taken, image) in [(0.0, picked), (0.4, rejected), (0.8, starred)] {
            lib.sql(
                "UPDATE images SET camera='cam',taken_at=? WHERE id=?",
                params![taken, image],
            );
            lib.detection(image, "vehicle", 0.6);
        }
        lib.run("mark", json!({"imageId": picked, "picked": true}))
            .unwrap();
        lib.run("mark", json!({"imageId": rejected, "rejected": true}))
            .unwrap();
        lib.run("mark", json!({"imageId": starred, "stars": 5}))
            .unwrap();

        let counts = lib.d().regroup(lib.job).unwrap();

        assert_eq!(counts["bursts"], 1, "three frames a half second apart");
        assert_eq!(counts["moments"], 1);
        assert!(counts["keepers"].as_u64().unwrap() >= 1, "{counts}");
        assert_eq!(
            lib.one::<i64>("SELECT picked FROM images WHERE id=?", [picked]),
            1,
            "a manual pick survives a regroup"
        );
        assert_eq!(
            lib.one::<i64>("SELECT rejected FROM images WHERE id=?", [rejected]),
            1,
            "a manual reject survives a regroup"
        );
        assert_eq!(
            lib.one::<Option<i64>>("SELECT stars FROM images WHERE id=?", [starred]),
            Some(5),
            "manual stars survive a regroup"
        );
        assert_eq!(
            lib.one::<Option<i64>>("SELECT burst_key FROM images WHERE id=?", [rejected]),
            Some(1),
            "every frame gets its moment key"
        );
        // The command path returns the same counts.
        let out = lib.run("regroup", json!({"jobId": lib.job})).unwrap();
        assert_eq!(out["bursts"], 1);
        assert_eq!(out["moments"], 1);
        assert!(out["keepers"].as_u64().unwrap() >= 1);
    }

    #[test]
    fn marking_a_missing_image_is_an_error_not_a_silent_noop() {
        // #57: the album changed while Review was open, so the id is gone.
        // Success must not be reported for a mark that landed nowhere.
        use crate::testkit::Lib;
        let lib = Lib::new("mark-missing");
        for values in [
            json!({"stars": 5}),
            json!({"picked": true}),
            json!({"rejected": true}),
        ] {
            let mut args = json!({"imageId": 9999});
            args.as_object_mut()
                .unwrap()
                .extend(values.as_object().unwrap().clone());
            let err = lib.run("mark", args).unwrap_err();
            assert!(err.contains("No such image"), "{err}");
        }
    }

    #[test]
    fn a_new_album_takes_the_sheets_choices_without_touching_the_global_defaults() {
        let root =
            std::env::temp_dir().join(format!("conrod-scanargs-{}-{}", std::process::id(), now()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.jpg"), b"x").unwrap();
        let desktop = Desktop::open(root.clone()).unwrap();
        let before = lock(&desktop.settings).clone();

        let out = desktop
            .dispatch(
                "scan",
                json!({
                    "root": root.to_string_lossy(),
                    "label": "Sheet album",
                    "stage": "index",
                    "scanProfile": "motorsport-track",
                    "blurStrictness": "lenient",
                    "burstGap": 2.5,
                }),
            )
            .unwrap();
        let job = out["jobId"].as_i64().unwrap();

        let stored: String = lock(&desktop.db)
            .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
                r.get(0)
            })
            .unwrap();
        let map: Map<String, Value> = serde_json::from_str(&stored).unwrap();
        assert_eq!(
            map["scan_profile"], "motorsport-track",
            "an enabled type is stored as chosen"
        );
        assert_eq!(map["blur_strictness"], "lenient");
        assert_eq!(
            map["blur_explicit"], true,
            "a sheet choice must beat the preset's default"
        );
        assert_eq!(map["burst_gap"], 2.5);

        let after = lock(&desktop.settings).clone();
        assert_eq!(after, before, "the sheet never writes the global defaults");

        // The album's own settings report what the sheet chose.
        let effective = crate::operations::settings(&desktop, job).unwrap();
        assert_eq!(effective.blur_strictness, "lenient");
        assert_eq!(effective.burst_gap, 2.5);

        // Nonsense is refused before an album exists (a folder that already is
        // an album only gains frames and takes no sheet choices).
        let fresh = root.join("fresh");
        std::fs::create_dir_all(&fresh).unwrap();
        std::fs::write(fresh.join("b.jpg"), b"y").unwrap();
        for args in [
            json!({"root": fresh.to_string_lossy(), "stage": "index", "burstGap": 0}),
            json!({"root": fresh.to_string_lossy(), "stage": "index", "blurStrictness": "loud"}),
        ] {
            assert!(desktop.dispatch("scan", args).is_err());
        }
        drop(desktop);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_non_utf8_photo_is_refused_openly_not_stored_lossily_and_marked_done() {
        use std::os::unix::ffi::OsStrExt;
        let root = std::env::temp_dir().join(format!(
            "conrod-nonutf8-scan-{}-{}",
            std::process::id(),
            now()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let desktop = Desktop::open(root.clone()).unwrap();
        let shots = root.join("shots");
        std::fs::create_dir_all(&shots).unwrap();
        // A valid UTF-8 frame beside a JPEG whose name bytes are not UTF-8,
        // with a sidecar rating beside it: the refusal must not read that
        // rating under a lossy spelling and call the frame done.
        std::fs::write(shots.join("good.jpg"), b"x").unwrap();
        let bad = shots.join(std::ffi::OsStr::from_bytes(b"bad\xff.jpg"));
        std::fs::write(&bad, b"x").unwrap();
        std::fs::write(
            shots.join(std::ffi::OsStr::from_bytes(b"bad\xff.xmp")),
            br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="2"/></rdf:RDF></x:xmpmeta>"#,
        )
        .unwrap();

        let out = desktop
            .dispatch("scan", json!({"root": shots, "stage": "index"}))
            .unwrap();
        assert_eq!(out["added"], 1, "the UTF-8 frame imports as before: {out}");
        let skipped = out["skippedNonUtf8"]
            .as_array()
            .expect("the refusal is reported");
        assert_eq!(skipped.len(), 1, "{out}");
        assert!(
            skipped[0].as_str().unwrap().contains('\u{fffd}'),
            "the skipped name is shown lossily, as a warning only: {skipped:?}"
        );
        assert!(
            desktop
                .hub
                .log()
                .iter()
                .any(|line| line.contains("not valid UTF-8")),
            "the activity log says why: {:?}",
            desktop.hub.log()
        );
        assert!(
            desktop
                .hub
                .snapshot()
                .iter()
                .any(|t| t.detail.contains("not valid UTF-8")),
            "the indexing task carries the warning a headless run prints"
        );

        // Stored exactly once, under its true name, and not done; no row
        // exists under the lossy spelling at all.
        let canonical = dunce::canonicalize(&shots).unwrap();
        let db = lock(&desktop.db);
        let mut stmt = db
            .prepare("SELECT path,status FROM images ORDER BY id")
            .unwrap();
        let rows: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<std::result::Result<Vec<_>, _>>()
            .unwrap();
        drop(stmt);
        assert_eq!(
            rows.len(),
            1,
            "no lossy row for the refused frame: {rows:?}"
        );
        assert_eq!(rows[0].0, canonical.join("good.jpg").to_string_lossy());
        assert_ne!(
            rows[0].1, "done",
            "an index-only import is not done, either"
        );
        assert!(
            !rows.iter().any(|(path, _)| path.contains('\u{fffd}')),
            "no stored path carries the replacement character: {rows:?}"
        );
        let jobs: i64 = db
            .query_row("SELECT count(*) FROM jobs", [], |r| r.get(0))
            .unwrap();
        drop(db);

        // The folder listing says the same, and counts only the importable.
        let listed = desktop
            .dispatch("folder_photos", json!({"root": shots}))
            .unwrap();
        assert_eq!(listed["photos"], 1, "{listed}");
        assert_eq!(
            listed["skippedNonUtf8"].as_array().unwrap().len(),
            1,
            "{listed}"
        );

        // A folder with only a non-UTF-8 photo is refused outright: a
        // clear error, no album, no rows.
        let lonely = root.join("lonely");
        std::fs::create_dir_all(&lonely).unwrap();
        std::fs::write(
            lonely.join(std::ffi::OsStr::from_bytes(b"only\xfe.jpg")),
            b"x",
        )
        .unwrap();
        let err = desktop
            .dispatch("scan", json!({"root": lonely, "stage": "index"}))
            .unwrap_err();
        assert!(err.contains("not valid UTF-8"), "{err}");
        let db = lock(&desktop.db);
        let after: i64 = db
            .query_row("SELECT count(*) FROM jobs", [], |r| r.get(0))
            .unwrap();
        let images: i64 = db
            .query_row("SELECT count(*) FROM images", [], |r| r.get(0))
            .unwrap();
        assert_eq!((after, images), (jobs, 1), "the refusal created nothing");
        drop(db);
        drop(desktop);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_new_album_falls_back_from_a_disabled_shoot_type_but_an_old_album_keeps_its_own() {
        let root =
            std::env::temp_dir().join(format!("conrod-fallback-{}-{}", std::process::id(), now()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.jpg"), b"x").unwrap();
        let desktop = Desktop::open(root.clone()).unwrap();

        let out = desktop
            .dispatch(
                "scan",
                json!({"root": root.to_string_lossy(), "stage": "index", "scanProfile": "wedding"}),
            )
            .unwrap();
        let job = out["jobId"].as_i64().unwrap();
        let stored: String = lock(&desktop.db)
            .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
                r.get(0)
            })
            .unwrap();
        let map: Map<String, Value> = serde_json::from_str(&stored).unwrap();
        assert_eq!(
            map["scan_profile"], "motorsport",
            "a type with no trained reader falls back for a new album"
        );
        assert!(
            desktop.status()["tasks"]
                .to_string()
                .contains("is not available in this build"),
            "the fallback says why"
        );

        // An album already stored with the disabled type still opens and
        // rescans with its own policy: only NEW albums fall back.
        lock(&desktop.db)
            .execute(
                "UPDATE jobs SET settings_json=json_set(settings_json,'$.scan_profile','wedding') WHERE id=?",
                [job],
            )
            .unwrap();
        let effective = crate::operations::settings(&desktop, job).unwrap();
        assert_eq!(effective.scan_profile, "wedding");
        assert_eq!(effective.lanes().preset, ShootPreset::Wedding);

        drop(desktop);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_new_album_follows_the_global_vision_switch_until_it_chooses() {
        use conrod_core::settings::VisionOff;
        let root =
            std::env::temp_dir().join(format!("conrod-vision-{}-{}", std::process::id(), now()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.jpg"), b"x").unwrap();
        let desktop = Desktop::open(root.clone()).unwrap();
        // The Import sheet: vision is on in Settings, and the album is made.
        let job = desktop
            .dispatch(
                "scan",
                json!({"root": root.to_string_lossy(), "stage": "index", "scanProfile": "motorsport-track"}),
            )
            .unwrap()["jobId"]
            .as_i64()
            .unwrap();
        let stored = |desktop: &Desktop| -> Map<String, Value> {
            let text: String = lock(&desktop.db)
                .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
                    r.get(0)
                })
                .unwrap();
            serde_json::from_str(&text).unwrap()
        };
        let map = stored(&desktop);
        assert!(
            !map.contains_key("use_vlm"),
            "creation does not copy the switch"
        );
        assert_eq!(map["vlm_inherit"], 1);
        let on = |desktop: &Desktop| crate::operations::settings(desktop, job).unwrap().use_vlm;
        let why = |desktop: &Desktop| crate::operations::vision_off(desktop, job).unwrap();
        assert!(
            on(&desktop),
            "an album made while Settings has it on uses it"
        );
        assert_eq!(why(&desktop), None);

        // Turning it off in Settings reaches the album that already exists.
        desktop
            .dispatch("save_settings", json!({"use_vlm": false}))
            .unwrap();
        assert!(!on(&desktop), "the album follows the global switch");
        assert_eq!(why(&desktop), Some(VisionOff::Settings));
        desktop
            .dispatch("save_settings", json!({"use_vlm": true}))
            .unwrap();
        assert!(on(&desktop));
        assert_eq!(why(&desktop), None);

        // The album's own choice beats the global one, in both directions.
        desktop
            .dispatch(
                "update_job_settings",
                json!({"jobId": job, "patch": {"use_vlm": false}}),
            )
            .unwrap();
        assert!(!on(&desktop));
        assert_eq!(why(&desktop), Some(VisionOff::Album));
        assert_eq!(stored(&desktop)["use_vlm"], false);
        desktop
            .dispatch("save_settings", json!({"use_vlm": false}))
            .unwrap();
        desktop
            .dispatch(
                "update_job_settings",
                json!({"jobId": job, "patch": {"use_vlm": true}}),
            )
            .unwrap();
        assert!(on(&desktop), "on for this album although off in Settings");
        // Null hands the choice back to Settings; junk changes nothing.
        desktop
            .dispatch(
                "update_job_settings",
                json!({"jobId": job, "patch": {"use_vlm": "maybe"}}),
            )
            .unwrap();
        assert_eq!(stored(&desktop)["use_vlm"], true);
        desktop
            .dispatch(
                "update_job_settings",
                json!({"jobId": job, "patch": {"use_vlm": null}}),
            )
            .unwrap();
        assert!(!stored(&desktop).contains_key("use_vlm"));
        assert!(!on(&desktop));
        assert_eq!(why(&desktop), Some(VisionOff::Settings));

        // Every service off: there is nothing to ask, and the reason says so.
        desktop
            .dispatch("save_settings", json!({"use_vlm": true}))
            .unwrap();
        let mut services = lock(&desktop.settings).vlm_services.clone();
        for service in &mut services {
            service.enabled = false;
        }
        lock(&desktop.settings).vlm_services = services;
        assert!(!on(&desktop));
        assert_eq!(why(&desktop), Some(VisionOff::NoService));
        drop(desktop);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn albums_from_before_the_vision_switch_follow_the_global_once() {
        let lib = crate::testkit::Lib::new("vision-migrate");
        // Stored the old way: a copy of the global switch the album never chose.
        let old = json!({"use_vlm": false, "scan_profile": "motorsport"}).to_string();
        lib.sql(
            "UPDATE jobs SET settings_json=? WHERE id=?",
            params![old, lib.job],
        );
        assert_eq!(lib.d().follow_global_vision().unwrap(), 1);
        let text: String = lib.one("SELECT settings_json FROM jobs WHERE id=?", [lib.job]);
        let map: Map<String, Value> = serde_json::from_str(&text).unwrap();
        assert!(!map.contains_key("use_vlm"));
        assert_eq!(map["vlm_inherit"], 1);
        assert_eq!(map["scan_profile"], "motorsport");
        assert!(
            crate::operations::settings(lib.d(), lib.job)
                .unwrap()
                .use_vlm
        );

        // A choice made after that is kept by every later start.
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {"use_vlm": false}}),
        )
        .unwrap();
        assert_eq!(lib.d().follow_global_vision().unwrap(), 0);
        assert!(
            !crate::operations::settings(lib.d(), lib.job)
                .unwrap()
                .use_vlm
        );
    }

    #[test]
    fn the_blur_level_can_be_left_to_the_shoot_types_again() {
        let root =
            std::env::temp_dir().join(format!("conrod-blur-back-{}-{}", std::process::id(), now()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let desktop = Desktop::open(root.clone()).unwrap();
        let save = |patch: Value| desktop.dispatch("save_settings", patch).unwrap();
        assert_eq!(
            save(json!({"blur_strictness": "strict"}))["blur_explicit"],
            true,
            "a new level is a choice"
        );
        let back = save(json!({"blur_strictness": "moderate", "blur_explicit": false}));
        assert_eq!(back["blur_explicit"], false);
        drop(desktop);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_new_album_copies_the_photographers_defaults_and_keeps_them_when_the_profile_changes() {
        let root = std::env::temp_dir().join(format!(
            "conrod-user-profile-{}-{}",
            std::process::id(),
            now()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let first = root.join("first");
        let second = root.join("second");
        for dir in [&first, &second] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("a.jpg"), dir.to_string_lossy().as_bytes()).unwrap();
        }
        let desktop = Desktop::open(root.clone()).unwrap();
        let saved = desktop
            .dispatch(
                "save_settings",
                json!({"user_profile": {
                    "done": true,
                    "default_preset": "motorsport-track",
                    "presets": {"motorsport-track": {"animals": true}, "nonsense": {"people": false}},
                    "junk": 1,
                }, "user_defaults": {"animals": true}, "blur_strictness": "strict"}),
            )
            .unwrap();
        // Unknown keys are dropped. An unknown shoot type is kept for the build
        // that wrote it; the global file never carries an album's copy.
        assert_eq!(
            saved["user_profile"]["presets"],
            json!({"motorsport-track": {"animals": true}, "nonsense": {"people": false}})
        );
        assert!(saved["user_profile"].get("junk").is_none());
        assert_eq!(saved["user_defaults"], json!({}));
        let scan = |dir: &std::path::Path, extra: Value| {
            let mut args = json!({"root": dir.to_string_lossy(), "stage": "index", "scanProfile": "motorsport-track"});
            args.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            desktop.dispatch("scan", args).unwrap()["jobId"]
                .as_i64()
                .unwrap()
        };
        let job = scan(&first, json!({}));
        let effective = crate::operations::settings(&desktop, job).unwrap();
        assert_eq!(effective.user_defaults["animals"], true);
        assert!(
            effective.user_profile.is_empty(),
            "an album keeps a copy, not the profile"
        );
        // The photographer's default for the type: animals on at a track day.
        assert!(effective.lanes().animals);
        // The unknown type is not the album's type: its switches stay on disk
        // and are never copied into the album.
        assert!(
            effective.user_defaults.get("people").is_none(),
            "the unknown type's switch is not copied into the album"
        );
        // The level chosen for all shoot types applies where the sheet chose none.
        assert_eq!(effective.effective_blur(), "strict");

        // The profile changes; the existing album does not.
        desktop
            .dispatch(
                "save_settings",
                json!({"user_profile": {"presets": {"motorsport-track": {"animals": false}}}}),
            )
            .unwrap();
        let effective = crate::operations::settings(&desktop, job).unwrap();
        assert!(effective.lanes().animals, "{:?}", effective.user_defaults);
        // A new album follows the new profile; a sheet choice beats the general level.
        let job2 = scan(&second, json!({"blurStrictness": "lenient"}));
        let effective = crate::operations::settings(&desktop, job2).unwrap();
        assert!(!effective.lanes().animals);
        assert_eq!(effective.effective_blur(), "lenient");
        // The album's own override still wins, both ways.
        let on = crate::passes::set_feature(&desktop, job2, "animals", Some(true)).unwrap();
        assert_eq!(on["lanes"]["detects"][2]["on"], true);
        assert_eq!(on["lanes"]["detects"][2]["default"], false);
        let off = crate::passes::set_feature(&desktop, job, "animals", Some(false)).unwrap();
        assert_eq!(off["lanes"]["detects"][2]["on"], false);
        assert_eq!(off["lanes"]["detects"][2]["default"], true);
        // The policy command reports the saved profile for the import sheet.
        let sheet = desktop
            .dispatch("preset_policy", json!({"preset": "motorsport-track"}))
            .unwrap();
        assert_eq!(sheet["detects"][2]["on"], false);
        assert_eq!(sheet["enabled"], true, "an offered type says so");
        let disabled = desktop
            .dispatch("preset_policy", json!({"preset": "wedding"}))
            .unwrap();
        assert_eq!(
            disabled["enabled"], false,
            "a type with no trained reader is still summarised, marked off"
        );
        drop(desktop);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_new_album_takes_the_sheets_grouping_choices_and_normalises_them() {
        let root = std::env::temp_dir().join(format!(
            "conrod-grouping-sheet-{}-{}",
            std::process::id(),
            now()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.jpg"), b"x").unwrap();
        let desktop = Desktop::open(root.clone()).unwrap();

        let out = desktop
            .dispatch(
                "scan",
                json!({
                    "root": root.to_string_lossy(),
                    "label": "Grouping album",
                    "stage": "index",
                    "groupingSensitivity": " EAGER ",
                    "groupingPause": 25.0,
                    "groupingKeepPans": false,
                    "groupingFocusAnchor": false,
                    "groupingStacks": false,
                }),
            )
            .unwrap();
        let job = out["jobId"].as_i64().unwrap();

        let settings = crate::operations::settings(&desktop, job).unwrap();
        assert_eq!(
            settings.grouping_sensitivity, "eager",
            "the word is normalised the way the cut reads it"
        );
        assert_eq!(
            settings.grouping_pause, 10.0,
            "a pause is clamped to the 0..=10 the cut honours"
        );
        assert!(!settings.grouping_keep_pans);
        assert!(!settings.grouping_focus_anchor);
        assert!(!settings.grouping_stacks);
        // The album stores them, so a later load keeps the sheet's choices.
        let stored: String = lock(&desktop.db)
            .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
                r.get(0)
            })
            .unwrap();
        let map: Map<String, Value> = serde_json::from_str(&stored).unwrap();
        assert_eq!(map["grouping_sensitivity"], "eager");
        assert_eq!(map["grouping_pause"], 10.0);
        assert_eq!(map["grouping_stacks"], false);

        // A sheet that sends none of them leaves today's behaviour.
        let plain_root = root.join("plain");
        std::fs::create_dir_all(&plain_root).unwrap();
        std::fs::write(plain_root.join("b.jpg"), b"x").unwrap();
        let plain = desktop
            .dispatch(
                "scan",
                json!({"root": plain_root.to_string_lossy(), "stage": "index"}),
            )
            .unwrap();
        let plain =
            crate::operations::settings(&desktop, plain["jobId"].as_i64().unwrap()).unwrap();
        assert_eq!(plain.grouping_sensitivity, "normal");
        assert_eq!(plain.grouping_pause, conrod_core::bursts::MOMENT_PAUSE);
        assert!(plain.grouping_keep_pans);
        assert!(plain.grouping_focus_anchor);
        assert!(plain.grouping_stacks);
        drop(desktop);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_album_left_scanning_by_a_crash_is_stopped_when_the_app_opens() {
        let root = std::env::temp_dir().join(format!(
            "conrod-stale-scan-{}-{}",
            std::process::id(),
            now()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let desktop = Desktop::open(root.clone()).unwrap();
        let job = conrod_store::create_job(
            &lock(&desktop.db),
            &root,
            Some("Interrupted"),
            &json!(Settings::default()),
        )
        .unwrap();
        // One frame finished before the crash, one still waiting: the crash
        // leaves the album in `scanning`.
        lock(&desktop.db)
            .execute(
                "INSERT INTO images(job_id,path,status) VALUES(?,?,'done'),(?,?,'pending')",
                params![
                    job,
                    root.join("done.jpg").to_string_lossy(),
                    job,
                    root.join("waiting.jpg").to_string_lossy()
                ],
            )
            .unwrap();
        desktop.note_resume_stage(job, Tail::Identify);
        lock(&desktop.db)
            .execute("UPDATE jobs SET status='scanning' WHERE id=?", [job])
            .unwrap();
        // A crash inside the identify lane leaves `identifying` (the stage a
        // later build writes); it is reconciled the same way, and its hidden
        // frame is shown again instead of the album looking empty.
        let later = conrod_store::create_job(
            &lock(&desktop.db),
            &root,
            Some("Identifying"),
            &json!(Settings::default()),
        )
        .unwrap();
        lock(&desktop.db)
            .execute(
                "INSERT INTO images(job_id,path,status,visible) VALUES(?,?,'done',0)",
                params![later, root.join("car.jpg").to_string_lossy()],
            )
            .unwrap();
        lock(&desktop.db)
            .execute("UPDATE jobs SET status='identifying' WHERE id=?", [later])
            .unwrap();
        drop(desktop);

        let reopened = Desktop::open(root.clone()).unwrap();
        let (status, settings): (String, String) = lock(&reopened.db)
            .query_row(
                "SELECT status,settings_json FROM jobs WHERE id=?",
                [job],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(status, "stopped", "so the Library offers Resume again");
        let settings: Map<String, Value> = serde_json::from_str(&settings).unwrap();
        assert_eq!(stored_tail(&settings), Tail::Identify, "the stage is kept");
        let (frames, done): (i64, i64) = lock(&reopened.db)
            .query_row(
                "SELECT count(*), COALESCE(SUM(status='done'),0) FROM images WHERE job_id=?",
                [job],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((frames, done), (2, 1), "nothing is deleted or re-read");
        let (identify_status, visible): (String, i64) = lock(&reopened.db)
            .query_row(
                "SELECT j.status,COALESCE(i.visible,1) FROM jobs j JOIN images i ON i.job_id=j.id WHERE j.id=?",
                [later],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            identify_status, "stopped",
            "an identify lane cut short is resumable too"
        );
        assert_eq!(visible, 1, "its hidden frame is shown again");
        drop(reopened);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_album_that_is_read_by_itself_has_its_own_progress_and_its_own_pause() {
        use crate::testkit::Lib;
        use conrod_core::progress::IDENTIFY_OCR;
        let lib = Lib::new("reading");
        let d = lib.d();
        let stop = AtomicBool::new(false);
        let lay_out = |paces| {
            let settings = Settings::default();
            crate::progress::for_reading(lib.job, &settings, |id| id == IDENTIFY_OCR, paces)
        };
        assert_eq!(d.reading_snapshots(), None);
        let read = |work: &dyn Fn() -> Result<()>| {
            let outcome = d.as_reading(lib.job, &stop, lay_out, work);
            let said = d.reading_snapshots().expect("its last word");
            assert_eq!(d.reading_snapshots(), None, "it is said once");
            assert!(d.run_progress(lib.job).is_none());
            (
                outcome.is_ok(),
                said[0]["state"].as_str().unwrap().to_string(),
            )
        };
        let went = read(&|| {
            let progress = d.run_progress(lib.job).expect("the work finds it");
            progress.begin();
            let said = d.reading_snapshots().unwrap();
            assert_eq!(said[0]["job_id"], lib.job);
            assert_eq!(
                (&said[0]["reading"], &said[0]["state"]),
                (&json!(true), &json!("running"))
            );
            assert_eq!(
                d.progress_snapshot(),
                None,
                "the scan's own bar stays out of it"
            );
            for (action, held) in [("pause", true), ("resume_scan", false)] {
                lib.run(action, json!({"jobId": lib.job})).unwrap();
                assert_eq!(
                    d.reading_snapshots().unwrap()[0]["paused"],
                    held,
                    "{action}"
                );
            }
            // A run inside this one reports to it and does not end it.
            d.as_reading(lib.job, &stop, |_| unreachable!(), || Ok(()))?;
            assert!(!progress.finished());
            Ok(())
        });
        assert_eq!(went, (true, "done".into()));
        assert_eq!(read(&|| Err("no model".into())), (false, "error".into()));
        let went = read(&|| {
            stop.store(true, Ordering::Relaxed);
            Ok(())
        });
        assert_eq!(went, (true, "stopped".into()));
    }

    #[test]
    fn an_album_says_why_a_naming_step_is_off() {
        use crate::testkit::Lib;
        let lib = Lib::new("why-off");
        // It goes by the library's switches until it has some of its own.
        lib.sql("UPDATE jobs SET settings_json='{}' WHERE id=?", [lib.job]);
        lib.run(
            "save_settings",
            json!({"identify_ocr": false, "use_vlm": false}),
        )
        .unwrap();
        let why = || {
            let jobs = lib.run("jobs", json!({})).unwrap();
            jobs.as_array()
                .unwrap()
                .iter()
                .find(|job| job["id"] == lib.job)
                .unwrap()["identify_why"]
                .clone()
        };
        assert_eq!(why()["identify:ocr"], "settings");
        assert_eq!(why()["identify:vision"], "settings");
        lib.run(
            "save_settings",
            json!({"identify_ocr": true, "identify_decision": true}),
        )
        .unwrap();
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {"identify_decision": false}}),
        )
        .unwrap();
        assert_eq!(why()["identify:ocr"], Value::Null, "it runs");
        assert_eq!(why()["identify:decision"], "album");
    }

    #[test]
    fn every_reading_of_an_album_is_listed_until_it_is_accepted() {
        use crate::testkit::Lib;
        let lib = Lib::new("identified");
        let mut first = 0;
        for n in 0..450 {
            let image = lib.frame(&format!("IMG_{n:04}.CR3"), None);
            let subject = lib.detection(image, "vehicle", 0.9);
            lib.sql(
                "UPDATE detections SET number=? WHERE id=?",
                params![n.to_string(), subject],
            );
            if n == 0 {
                first = subject;
            }
        }
        let told = || lib.run("identified", json!({"jobId": lib.job})).unwrap();
        let all = told();
        assert_eq!(all["rows"].as_array().unwrap().len(), 450);
        assert_eq!(
            (&all["total"], &all["unreviewed"]),
            (&json!(450), &json!(450))
        );
        lib.run("bulk_edit", json!({"ids": [first], "reviewed": true}))
            .unwrap();
        let all = told();
        assert_eq!(all["unreviewed"], 449);
        let last = all["rows"].as_array().unwrap().last().unwrap();
        assert_eq!(last["id"], first, "what is accepted comes last");
    }

    #[test]
    fn scan_status_tells_the_worker_screen_what_the_album_is_doing() {
        use crate::testkit::Lib;
        let lib = Lib::new("scan-status");
        let status = |job: i64| lib.run("scan_status", json!({"jobId": job})).unwrap();

        // Running: the one-scan slot holds this album, its progress carries the
        // live snapshot, and a pause is reported as one.
        let progress = crate::progress::for_scan(
            lib.job,
            &Settings::default(),
            true,
            crate::pace::Paces::default(),
        );
        *lock(&lib.d().progress) = Some(progress);
        *lock(&lib.d().active) = Some((lib.job, Arc::new(Scan::held())));
        lib.run("pause", json!({})).unwrap();
        lib.sql("UPDATE jobs SET status='scanning' WHERE id=?", [lib.job]);
        let running = status(lib.job);
        assert_eq!(running["state"], "running");
        assert_eq!(running["paused"], true);
        assert_eq!(running["progress"]["job_id"], lib.job);
        assert_eq!(running["progress"]["paused"], true);
        assert_eq!(running["queue_position"], Value::Null);
        lib.run("resume_scan", json!({})).unwrap();
        assert_eq!(status(lib.job)["paused"], false);
        *lock(&lib.d().active) = None;
        *lock(&lib.d().progress) = None;

        // Queued: the album waits its turn, with its place in line and no
        // snapshot of its own yet.
        lock(&lib.d().queue).push_back(lib.job);
        lib.sql("UPDATE jobs SET status='queued' WHERE id=?", [lib.job]);
        let queued = status(lib.job);
        assert_eq!(queued["state"], "queued");
        assert_eq!(queued["queue_position"], 1);
        assert!(queued["progress"].is_null());
        lock(&lib.d().queue).clear();

        // Done: no snapshot, the count of frames it could not read, and the
        // stage a resume would continue at.
        lib.sql(
            "UPDATE jobs SET status='done',settings_json=? WHERE id=?",
            params![
                json!({"native_resume_stage": "identify"}).to_string(),
                lib.job
            ],
        );
        let done = status(lib.job);
        assert_eq!(done["state"], "done");
        assert!(done["progress"].is_null());
        assert_eq!(done["resume_stage"], "identify");

        // Done with errors: the per-frame failures are counted and sampled.
        let bad = lib.frame("bad.cr3", None);
        lib.sql(
            "UPDATE images SET status='error',error='unsupported RAW' WHERE id=?",
            [bad],
        );
        lib.sql("UPDATE jobs SET status='done_errors' WHERE id=?", [lib.job]);
        let done_errors = status(lib.job);
        assert_eq!(done_errors["state"], "done_errors");
        assert_eq!(done_errors["errors"], 1);
        assert_eq!(done_errors["error_samples"][0], "bad.cr3: unsupported RAW");

        // Stopped, failed, and an album the engine no longer holds (a stale
        // `scanning` row reads as stopped, so Resume is offered).
        lib.sql("UPDATE jobs SET status='stopped' WHERE id=?", [lib.job]);
        assert_eq!(status(lib.job)["state"], "stopped");
        lib.sql("UPDATE jobs SET status='error' WHERE id=?", [lib.job]);
        assert_eq!(status(lib.job)["state"], "error");
        lib.sql("UPDATE jobs SET status='scanning' WHERE id=?", [lib.job]);
        assert_eq!(status(lib.job)["state"], "stopped");
        assert!(lib
            .run("scan_status", json!({"jobId": lib.job + 99}))
            .is_err());
    }

    #[test]
    fn a_scan_that_could_not_read_some_frames_is_done_with_errors() {
        assert_eq!(album_status(false, false, 0, 0), "done");
        assert_eq!(
            album_status(false, false, 2, 2),
            "done_errors",
            "per-frame failures do not fail the album"
        );
        assert_eq!(album_status(true, false, 3, 1), "stopped");
        assert_eq!(
            album_status(false, false, 3, 1),
            "error",
            "frames left unread beside the failed ones are not a clean finish"
        );
        assert_eq!(album_status(false, true, 1, 0), "error");
        assert_eq!(
            album_status(false, false, 2, 0),
            "error",
            "frames left without a reason are not a clean finish"
        );

        // The payload carries the count and a few reasons for the UI.
        use crate::testkit::Lib;
        let lib = Lib::new("scan-errors");
        let bad = lib.frame("bad.cr3", None);
        let worse = lib.frame("worse.cr3", None);
        lib.sql(
            "UPDATE images SET status='error',error='unsupported RAW' WHERE id=?",
            [bad],
        );
        lib.sql(
            "UPDATE images SET status='error',error='file is missing' WHERE id=?",
            [worse],
        );
        let (errors, samples) = scan_errors(&lib.db(), lib.job);
        assert_eq!(errors, 2);
        assert_eq!(samples.len(), 2);
        assert!(samples.iter().any(|s| s.contains("unsupported RAW")));
        let jobs = lib.run("jobs", json!({})).unwrap();
        assert_eq!(jobs[0]["errors"], 2);
        assert_eq!(jobs[0]["error_samples"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn a_resume_keeps_the_album_stage_and_skips_finished_frames() {
        use crate::commands::ScanStage;
        let one_shot = json!({"native_scan_stage": "all", "native_resume_stage": "identify"});
        let one_shot = one_shot.as_object().unwrap();
        assert_eq!(stored_stage(one_shot), ScanStage::All);
        assert_eq!(
            stored_tail(one_shot),
            Tail::Identify,
            "a vision run that stopped resumes at vision"
        );
        // Legacy nested `extra.native_scan_stage` (written before top-level
        // promotion) must still resolve to ScanStage::All on resume.
        let nested_all =
            json!({"extra": {"native_scan_stage": "all"}, "native_resume_stage": "identify"});
        assert_eq!(
            stored_stage(nested_all.as_object().unwrap()),
            ScanStage::All,
            "nested extra.native_scan_stage must resume as one-shot all"
        );
        let indexed = json!({"native_scan_stage": "index"});
        assert_eq!(
            stored_stage(indexed.as_object().unwrap()),
            ScanStage::Cull,
            "an album that was only indexed resumes as a cull"
        );
        let fresh = Map::new();
        assert_eq!(stored_tail(&fresh), Tail::Scan);
        assert_eq!(stored_stage(&fresh), ScanStage::Cull);
        let finished = json!({"native_resume_stage": "done"});
        assert_eq!(
            resume_tail(finished.as_object().unwrap()),
            Tail::Scan,
            "a finished album resumes from the grouping, as before"
        );

        // Only frames that are not done are read again.
        use crate::testkit::Lib;
        let lib = Lib::new("resume-stage");
        lib.frame("done.jpg", None);
        let waiting = lib.frame("waiting.jpg", None);
        lib.sql("UPDATE images SET status='pending' WHERE id=?", [waiting]);
        let paths = unfinished_paths(&lib.db(), lib.job).unwrap();
        assert_eq!(paths, vec![lib.root.join("waiting.jpg")]);
    }

    /// An album whose scan was cut off mid-cull (status still `scanning`:
    /// the process died, or the window ended in an error before the engine
    /// could stop it) is marked `stopped` at the next open, so the album
    /// is offered its resume instead of looking running forever.
    #[test]
    fn a_scan_left_scanning_is_stopped_and_resumable_at_the_next_open() {
        use crate::testkit::Lib;
        let lib = Lib::new("left-scanning");
        lib.frame("seeded.jpg", None);
        lib.sql("UPDATE jobs SET status='scanning' WHERE id=?", [lib.job]);
        lib.sql("UPDATE images SET visible=0 WHERE job_id=?", [lib.job]);
        assert_eq!(lib.d().reconcile_interrupted().unwrap(), 1);
        let st: String = lib.one("SELECT status FROM jobs WHERE id=?", [lib.job]);
        assert_eq!(st, "stopped");
        let visible: i64 = lib.one(
            "SELECT visible FROM images WHERE job_id=? LIMIT 1",
            [lib.job],
        );
        assert_eq!(visible, 1, "what the scan seeded is shown, not hidden");
    }

    #[test]
    fn hardening_reconcile_queued_delete_precedence_and_finishing_status() {
        use crate::testkit::Lib;
        let lib = Lib::new("hardening");
        // 1. A crash-orphaned `queued` album is reconciled to `stopped`, and
        //    unqueue also heals a stale `queued` DB row not in the memory queue.
        lib.sql("UPDATE jobs SET status='queued' WHERE id=?", [lib.job]);
        assert!(lib.run("unqueue", json!({"jobId": lib.job})).is_ok());
        let st: String = lib.one("SELECT status FROM jobs WHERE id=?", [lib.job]);
        assert_eq!(st, "stopped");

        lib.sql("UPDATE jobs SET status='queued' WHERE id=?", [lib.job]);
        assert_eq!(lib.d().reconcile_interrupted().unwrap(), 1);
        let st: String = lib.one("SELECT status FROM jobs WHERE id=?", [lib.job]);
        assert_eq!(st, "stopped");

        // 2. While a scan is in `finishing` (post-scan Group/Identify/Taste),
        //    `status().activeJob` stays set even after Stage A finishes, while
        //    `cull_running()` is false (so `wait_for_cull` does not deadlock).
        let scan = Arc::new(Scan::held());
        scan.release();
        *lock(&lib.d().active) = Some((lib.job, scan));
        lib.d().finishing.store(true, Ordering::Release);
        assert!(!lib.d().cull_running());
        assert!(lib.d().scanning());
        let status = lib.d().status();
        assert_eq!(status["activeJob"], json!(lib.job));
        assert!(status["scan"].is_null());

        // 3. `delete_job` precedence: deleting an UNRELATED album succeeds
        //    even while another album has `finishing == true`.
        let other = conrod_store::create_job(
            &lib.db(),
            &lib.root.join("other"),
            Some("Other"),
            &json!(Settings::default()),
        )
        .unwrap();
        assert!(
            lib.run("delete_job", json!({"jobId": other})).is_ok(),
            "another album finishing must not block deleting an unrelated album"
        );
        // Deleting the finishing album itself is still refused.
        assert!(lib.run("delete_job", json!({"jobId": lib.job})).is_err());
        lib.d().finishing.store(false, Ordering::Release);
        *lock(&lib.d().active) = None;

        // 4. Starting a fresh scan on a missing or empty folder fails cleanly
        //    without dropping an unfinished Task ("stopped without finishing").
        let empty_dir = lib.root.join("empty-shoot");
        std::fs::create_dir_all(&empty_dir).unwrap();
        assert!(lib
            .run("scan", json!({"root": empty_dir.to_string_lossy()}))
            .is_err());
        assert!(
            !lib.d()
                .hub
                .log()
                .iter()
                .any(|l| l.contains("stopped without finishing")),
            "early scan validation errors must never drop an unfinished Task: {:?}",
            lib.d().hub.log()
        );
    }

    #[test]
    fn importing_a_folder_that_is_already_an_album_adds_only_new_frames() {
        let root =
            std::env::temp_dir().join(format!("conrod-reimport-{}-{}", std::process::id(), now()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.jpg"), b"x").unwrap();
        std::fs::write(root.join("b.jpg"), b"x").unwrap();
        let desktop = Desktop::open(root.clone()).unwrap();
        let scan = |desktop: &Arc<Desktop>| {
            desktop
                .dispatch(
                    "scan",
                    json!({"root": root.to_string_lossy(), "stage": "index"}),
                )
                .unwrap()
        };

        let first = scan(&desktop);
        let job = first["jobId"].as_i64().unwrap();
        assert_eq!(first["duplicates"], 0);
        assert_eq!(first["added"], 2);

        // The same folder again: no second album, nothing added, and the
        // duplicate count the sheet needs to say so.
        let again = scan(&desktop);
        assert_eq!(again["jobId"], job, "the album that already holds it");
        assert_eq!(again["duplicates"], 2);
        assert_eq!(again["added"], 0);
        assert_eq!(again["existing"], true);
        assert_eq!(again["scanning"], false);
        // Asking for a full scan changes nothing either: no frame is new.
        let culled = desktop
            .dispatch("scan", json!({"root": root.to_string_lossy()}))
            .unwrap();
        assert_eq!(
            (culled["added"].as_u64(), culled["scanning"].as_bool()),
            (Some(0), Some(false))
        );
        assert_eq!(culled["duplicates"], 2);
        assert!(desktop.progress().is_none(), "no scan was started");
        assert_eq!(
            lock(&desktop.db)
                .query_row("SELECT count(*) FROM jobs", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            lock(&desktop.db)
                .query_row("SELECT count(*) FROM images WHERE job_id=?", [job], |r| {
                    r.get::<_, i64>(0)
                })
                .unwrap(),
            2
        );

        // A frame that arrived since joins the same album.
        std::fs::write(root.join("c.jpg"), b"x").unwrap();
        let third = scan(&desktop);
        assert_eq!(third["jobId"], job);
        assert_eq!(third["duplicates"], 2);
        assert_eq!(third["added"], 1);
        assert_eq!(
            lock(&desktop.db)
                .query_row("SELECT count(*) FROM images WHERE job_id=?", [job], |r| {
                    r.get::<_, i64>(0)
                })
                .unwrap(),
            3
        );
        drop(desktop);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The newest-session edge stored on an album, read back out of its
    /// `settings_json` the way the review payload reads it.
    fn newest_boundary(desktop: &Arc<Desktop>, job: i64) -> i64 {
        let text: String = lock(&desktop.db)
            .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
                r.get(0)
            })
            .unwrap();
        let map: Map<String, Value> = serde_json::from_str(&text).unwrap();
        map["newest_session_after_id"].as_i64().unwrap_or(0)
    }

    #[test]
    fn the_newest_session_boundary_moves_only_when_frames_arrive_and_survives_a_restart() {
        let root =
            std::env::temp_dir().join(format!("conrod-boundary-{}-{}", std::process::id(), now()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.jpg"), b"x").unwrap();
        std::fs::write(root.join("b.jpg"), b"x").unwrap();
        let scan_index = |desktop: &Arc<Desktop>| {
            desktop
                .dispatch(
                    "scan",
                    json!({"root": root.to_string_lossy(), "stage": "index"}),
                )
                .unwrap()
        };
        let max_id = |desktop: &Arc<Desktop>, job: i64| -> i64 {
            lock(&desktop.db)
                .query_row(
                    "SELECT COALESCE(MAX(id),0) FROM images WHERE job_id=?",
                    [job],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap()
        };

        let desktop = Desktop::open(root.clone()).unwrap();
        let first = scan_index(&desktop);
        let job = first["jobId"].as_i64().unwrap();
        assert_eq!(first["added"], 2);
        assert_eq!(
            newest_boundary(&desktop, job),
            0,
            "a first import is its own newest session"
        );
        let after_first = max_id(&desktop, job);

        // A re-scan that adds nothing keeps the previous newest session.
        let again = scan_index(&desktop);
        assert_eq!(again["added"], 0);
        assert_eq!(newest_boundary(&desktop, job), 0);

        // A frame that arrived since moves the edge to what the album held
        // before it, and a further empty re-scan leaves that standing.
        std::fs::write(root.join("c.jpg"), b"x").unwrap();
        assert_eq!(scan_index(&desktop)["added"], 1);
        assert_eq!(newest_boundary(&desktop, job), after_first);
        assert_eq!(scan_index(&desktop)["added"], 0);
        assert_eq!(newest_boundary(&desktop, job), after_first);
        let after_third = max_id(&desktop, job);
        assert!(after_third > after_first);
        drop(desktop);

        // The edge is in the album's own settings, so a restart reads the
        // same newest session, and the next arrival moves it again.
        let desktop = Desktop::open(root.clone()).unwrap();
        assert_eq!(
            newest_boundary(&desktop, job),
            after_first,
            "persisted across a restart"
        );
        std::fs::write(root.join("d.jpg"), b"x").unwrap();
        assert_eq!(scan_index(&desktop)["added"], 1);
        assert_eq!(newest_boundary(&desktop, job), after_third);
        drop(desktop);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_read_only_scan_writes_nothing_to_the_source_even_with_auto_apply_on() {
        use crate::testkit::Lib;
        // The shell's own switch, held only for this test and put back after.
        struct AutoOn;
        impl AutoOn {
            fn new() -> (AutoOn, std::sync::MutexGuard<'static, ()>) {
                let guard = lock(&crate::HOME_LOCK);
                crate::metadata::set_auto_apply_enabled(true);
                (AutoOn, guard)
            }
        }
        impl Drop for AutoOn {
            fn drop(&mut self) {
                crate::metadata::set_auto_apply_enabled(false);
            }
        }
        let (_on, _lock) = AutoOn::new();

        let lib = Lib::new("read-only-scan");
        let source = lib.root.join("card.jpg");
        std::fs::write(&source, b"camera-bytes").unwrap();
        let bytes_before = std::fs::read(&source).unwrap();
        let mtime_before = std::fs::metadata(&source).unwrap().modified().unwrap();
        lib.frame("card.jpg", Some(1));
        let stored: String = lib.one("SELECT settings_json FROM jobs WHERE id=?", [lib.job]);
        let map: Map<String, Value> = serde_json::from_str(&stored).unwrap();
        assert_eq!(map["auto_apply"], json!(true), "the album would auto-apply");

        let reply = lib
            .run("scan", json!({"jobId": lib.job, "readOnly": true}))
            .unwrap();
        assert_eq!(reply["jobId"], lib.job);
        for _ in 0..1200 {
            if !lib.d().scanning()
                && lib.one::<String>("SELECT status FROM jobs WHERE id=?", [lib.job]) != "scanning"
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        // The write pass, were it to run, follows the finishing flag at once.
        std::thread::sleep(std::time::Duration::from_millis(250));
        assert_eq!(
            std::fs::read(&source).unwrap(),
            bytes_before,
            "the source bytes are untouched"
        );
        assert_eq!(
            std::fs::metadata(&source).unwrap().modified().unwrap(),
            mtime_before,
            "the source mtime is untouched"
        );
        assert!(
            !lib.root.join("card.xmp").exists(),
            "no sidecar was written"
        );
    }

    #[test]
    fn a_scan_with_one_unreadable_photo_still_writes_stars_for_the_rest() {
        use crate::testkit::Lib;
        struct AutoOn;
        impl AutoOn {
            fn new() -> (AutoOn, std::sync::MutexGuard<'static, ()>) {
                let guard = lock(&crate::HOME_LOCK);
                crate::metadata::set_auto_apply_enabled(true);
                (AutoOn, guard)
            }
        }
        impl Drop for AutoOn {
            fn drop(&mut self) {
                crate::metadata::set_auto_apply_enabled(false);
            }
        }
        let (_on, _lock) = AutoOn::new();

        let lib = Lib::new("done-errors-auto-apply");
        std::fs::write(lib.root.join("good.CR3"), b"raw").unwrap();
        let good = lib.frame("good.CR3", None);
        lib.sql("UPDATE images SET rating=0.9 WHERE id=?", [good]);

        let bad_path = lib.root.join("bad.CR3");
        std::fs::write(&bad_path, b"not-a-raw").unwrap();
        let bad = lib.frame("bad.CR3", None);
        lib.sql("UPDATE images SET status='pending' WHERE id=?", [bad]);

        let reply = lib.run("scan", json!({"jobId": lib.job})).unwrap();
        assert_eq!(reply["jobId"], lib.job);
        for _ in 0..1200 {
            if !lib.d().scanning()
                && lib.one::<String>("SELECT status FROM jobs WHERE id=?", [lib.job]) != "scanning"
                && lock(&lib.d().operations).is_empty()
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        lib.wait_idle();

        assert_eq!(
            lib.one::<String>("SELECT status FROM jobs WHERE id=?", [lib.job]),
            "done_errors"
        );
        assert_eq!(
            lib.one::<String>("SELECT status FROM images WHERE id=?", [bad]),
            "error"
        );
        let good_xmp = lib.root.join("good.xmp");
        assert!(
            good_xmp.exists(),
            "readable photo received its sidecar on done_errors"
        );
        let packet = conrod_io::xmp::read(&std::fs::read_to_string(&good_xmp).unwrap()).unwrap();
        assert_eq!(packet.rating.as_deref(), Some("4"));
        assert!(
            !lib.root.join("bad.xmp").exists(),
            "unreadable photo received no sidecar"
        );
        assert_eq!(std::fs::read(&bad_path).unwrap(), b"not-a-raw");
        assert_eq!(
            lib.one::<Option<f64>>("SELECT written_at FROM images WHERE id=?", [bad]),
            None
        );
        let task = lib.task(crate::metadata::AUTOMATIC);
        assert_eq!(task["state"], "done", "{task}");
        assert_eq!(task["detail"], "1 of 1 files written", "{task}");
    }

    /// Opening a beta 2 library clears the subject rejects a frame mark left
    /// behind, and nothing a photographer sees changes while the frame stays
    /// rejected: the summary, the review payload (apart from those subjects'
    /// own rejected flags) and the write preview are identical before and
    /// after. Taking the frame's reject back then frees only the subjects
    /// with no cull reason of their own.
    #[test]
    fn opening_a_beta2_library_changes_nothing_visible_while_the_frame_stays_rejected() {
        fn beta2_root(tag: &str) -> PathBuf {
            let root =
                std::env::temp_dir().join(format!("conrod-{tag}-{}-{}", std::process::id(), now()));
            std::fs::create_dir_all(&root).unwrap();
            let conn = rusqlite::Connection::open(root.join("conrod.db")).unwrap();
            conn.pragma_update(None, "foreign_keys", "OFF").unwrap();
            conn.execute_batch(include_str!("../../../fixtures/beta2_library.sql"))
                .unwrap();
            drop(conn);
            root
        }
        let job = 1;
        // Before: the same library with the migration stamp already present,
        // so opening it runs everything except the leftover-reject clearing.
        let before_root = beta2_root("beta2-visible-before");
        {
            let conn = rusqlite::Connection::open(before_root.join("conrod.db")).unwrap();
            conn.execute_batch(&format!(
                "CREATE TABLE IF NOT EXISTS library_migrations(name TEXT PRIMARY KEY, applied_at REAL NOT NULL);
                 INSERT INTO library_migrations(name,applied_at) VALUES('{}',0);",
                conrod_store::LEFTOVER_REJECTS_MIGRATION
            ))
            .unwrap();
        }
        let (summary_before, review_before, preview_before) = {
            let before = Desktop::open(before_root.clone()).unwrap();
            (
                before.dispatch("summary", json!({"jobId": job})).unwrap(),
                before.dispatch("review", json!({"jobId": job})).unwrap(),
                before
                    .dispatch("write_preview", json!({"jobId": job, "compare": true}))
                    .unwrap(),
            )
        };
        drop(before_root);

        let after_root = beta2_root("beta2-visible-after");
        let after = Desktop::open(after_root.clone()).unwrap();
        let summary_after = after.dispatch("summary", json!({"jobId": job})).unwrap();
        let review_after = after.dispatch("review", json!({"jobId": job})).unwrap();
        let preview_after = after
            .dispatch("write_preview", json!({"jobId": job, "compare": true}))
            .unwrap();
        assert_eq!(summary_before, summary_after, "counts and lists unchanged");
        assert_eq!(
            preview_before, preview_after,
            "what a write would put in the files is unchanged"
        );
        // The only review difference is the cleared flags on the subjects of
        // frame 1 (ids 1, 2) and frame 5 (id 6): masking those in the before
        // payload makes the two identical.
        // Both opens stamp `read_at` with their own clock; the second may tick
        // over in between.
        let mut masked = review_before.clone();
        let mut review_after = review_after;
        for payload in [&mut masked, &mut review_after] {
            for det in payload["detections"].as_array_mut().expect("detections") {
                det["read_at"] = json!(det["read_at"].is_number());
            }
        }
        for det in masked["detections"]
            .as_array_mut()
            .expect("review detections")
            .iter_mut()
            .filter(|det| [1, 2, 6].contains(&det["id"].as_i64().unwrap_or(0)))
        {
            det["rejected"] = json!(0);
        }
        assert_eq!(
            masked, review_after,
            "only the cleared subject flags differ"
        );

        // Taking frame 1 back frees its subject with no cull reason (id 2)
        // and leaves the auto-culled one (id 1) set aside.
        after
            .dispatch("mark", json!({"imageId": 1, "rejected": false}))
            .unwrap();
        let payload = review_payload_typed(&lock(&after.reader), job).unwrap();
        let frame = payload.frames.iter().find(|f| f.id == 1).unwrap().clone();
        let dets: Vec<crate::review_types::ReviewDetection> = payload
            .detections
            .iter()
            .filter(|d| d.image_id == 1)
            .cloned()
            .collect();
        assert!(
            !crate::verdict::frame_rejected(&frame, &dets),
            "the lifted frame is no longer rejected"
        );
        let by_id = |id: i64| dets.iter().find(|d| d.id == id).unwrap();
        assert!(
            crate::verdict::subject_excluded(&frame, by_id(1)),
            "the blurred subject stays set aside by its own cull reason"
        );
        assert!(
            !crate::verdict::subject_excluded(&frame, by_id(2)),
            "the subject with no reason of its own is free again"
        );
        drop(after);
        std::fs::remove_dir_all(&after_root).unwrap();
    }

    /// A read-only scan that never finished keeps its read-only promise
    /// across a restart: the flag is stored with the unfinished run, a
    /// resumed scan (which carries no readOnly of its own) writes nothing
    /// beside the sources, and an explicit Export still writes. The scan
    /// is held in the queue so the unfinished state is deterministic, then
    /// the library is reopened, which is the restart that used to lose it.
    #[test]
    fn a_stopped_read_only_scan_stays_read_only_after_reopen_and_resume() {
        struct AutoApplyOn;
        impl AutoApplyOn {
            fn new() -> (AutoApplyOn, std::sync::MutexGuard<'static, ()>) {
                let guard = lock(&crate::HOME_LOCK);
                crate::metadata::set_auto_apply_enabled(true);
                (AutoApplyOn, guard)
            }
        }
        impl Drop for AutoApplyOn {
            fn drop(&mut self) {
                crate::metadata::set_auto_apply_enabled(false);
            }
        }
        let (_on, _lock) = AutoApplyOn::new();

        let root = std::env::temp_dir().join(format!(
            "conrod-readonly-resume-{}-{}",
            std::process::id(),
            now()
        ));
        let photos = root.join("photos");
        std::fs::create_dir_all(&photos).unwrap();
        let source = photos.join("card.CR3");
        std::fs::write(&source, b"camera-bytes").unwrap();
        let bytes_before = std::fs::read(&source).unwrap();
        let mtime_before = std::fs::metadata(&source).unwrap().modified().unwrap();
        let read_only_flag = |desktop: &Desktop, job: i64| -> Option<bool> {
            let db = lock(&desktop.db);
            let stored: String = db
                .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
                    r.get(0)
                })
                .unwrap();
            let map: Map<String, Value> = serde_json::from_str(&stored).unwrap();
            map.get("native_read_only_run").and_then(Value::as_bool)
        };

        let job = {
            let desktop = Desktop::open(root.clone()).unwrap();
            let job = {
                let db = lock(&desktop.db);
                let job = conrod_store::create_job(
                    &db,
                    &photos,
                    Some("Test"),
                    &json!(Settings::default()),
                )
                .unwrap();
                db.execute(
                    "INSERT INTO images(job_id,path,status,width,height,rating) VALUES(?,?,'done',6000,4000,0.9)",
                    params![job, source.to_string_lossy()],
                )
                .unwrap();
                job
            };
            // Hold the one scan slot, so this scan waits in line unfinished.
            let held = Arc::new(Scan::held());
            *lock(&desktop.active) = Some((0, held.clone()));
            let reply = desktop
                .dispatch("scan", json!({"jobId": job, "readOnly": true}))
                .unwrap();
            assert_eq!(
                reply["queued"], true,
                "the read-only scan is queued: {reply}"
            );
            assert_eq!(
                read_only_flag(&desktop, job),
                Some(true),
                "the read-only promise is stored with the unfinished run"
            );
            held.release();
            job
        };

        // Reopen, as after an app restart: the queued album is stopped and
        // resumable, and a resume carries no readOnly of its own.
        let desktop = Desktop::open(root.clone()).unwrap();
        let status: String = {
            let db = lock(&desktop.db);
            db.query_row("SELECT status FROM jobs WHERE id=?", [job], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(status, "stopped", "the queued album reconciles to stopped");
        desktop.resume_album(job).unwrap();
        for _ in 0..1200 {
            let status: String = {
                let db = lock(&desktop.db);
                db.query_row("SELECT status FROM jobs WHERE id=?", [job], |r| r.get(0))
                    .unwrap()
            };
            if !desktop.scanning() && status != "scanning" && status != "queued" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        assert_eq!(
            std::fs::read(&source).unwrap(),
            bytes_before,
            "the resumed read-only scan left the source bytes alone"
        );
        assert_eq!(
            std::fs::metadata(&source).unwrap().modified().unwrap(),
            mtime_before,
            "the resumed read-only scan left the source mtime alone"
        );
        assert!(
            !photos.join("card.xmp").exists(),
            "no sidecar was written by the resumed scan"
        );
        assert_eq!(
            read_only_flag(&desktop, job),
            None,
            "the flag clears when the run finishes"
        );

        // An explicit Export still writes, because the photographer asked.
        desktop.dispatch("write", json!({"jobId": job})).unwrap();
        for _ in 0..1200 {
            if lock(&desktop.operations).is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(
            photos.join("card.xmp").exists(),
            "an explicit write after a read-only run still writes"
        );
        drop(desktop);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_second_start_while_one_runs_waits_in_line_and_starts_after_it() {
        // Two folders, each with one frame: two albums.
        let temp =
            std::env::temp_dir().join(format!("conrod-queue-{}-{}", std::process::id(), now()));
        let folders: Vec<_> = ["first", "second"]
            .into_iter()
            .map(|name| {
                let folder = temp.join(name);
                std::fs::create_dir_all(&folder).unwrap();
                std::fs::write(folder.join("a.jpg"), b"x").unwrap();
                folder
            })
            .collect();
        let desktop = Desktop::open(temp.join("library")).unwrap();
        // A scan that holds the one-scan slot without reading anything.
        let held = Arc::new(Scan::held());
        *lock(&desktop.active) = Some((0, held.clone()));
        let scan = |desktop: &Arc<Desktop>, folder: &Path| {
            desktop
                .dispatch(
                    "scan",
                    json!({"root": folder.to_string_lossy(), "stage": "all"}),
                )
                .unwrap()
        };

        let first = scan(&desktop, &folders[0]);
        assert_eq!(first["queued"], true, "a scan was running");
        assert_eq!(first["scanning"], false);
        assert_eq!(first["queuePosition"], 1);
        let first_job = first["jobId"].as_i64().unwrap();
        let second = scan(&desktop, &folders[1]);
        let second_job = second["jobId"].as_i64().unwrap();
        assert_ne!(first_job, second_job, "each folder is its own album");
        assert_eq!(second["queuePosition"], 2, "first asked is first in line");
        assert_eq!(desktop.status()["queue"], json!([first_job, second_job]));
        let status = |job: i64| -> String {
            lock(&desktop.db)
                .query_row("SELECT status FROM jobs WHERE id=?", [job], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(status(first_job), "queued");
        assert_eq!(status(second_job), "queued");
        // Asking again for an album already waiting keeps its place.
        let again = desktop
            .dispatch("scan", json!({"jobId": first_job}))
            .unwrap();
        assert_eq!(again["queuePosition"], 1, "asking again keeps its place");
        assert_eq!(desktop.status()["queue"], json!([first_job, second_job]));

        // The album on the card can be taken out of the line.
        desktop
            .dispatch("unqueue", json!({"jobId": second_job}))
            .unwrap();
        assert_eq!(desktop.status()["queue"], json!([first_job]));
        assert_eq!(
            status(second_job),
            "stopped",
            "it waits to be started by hand"
        );

        // The running scan ends (finished, stopped or failed alike): the head
        // of the line is next, then nothing.
        held.release();
        assert_eq!(desktop.take_queued(), Some(first_job));
        assert_eq!(desktop.take_queued(), None);
        assert_eq!(desktop.status()["queue"], json!([]));
        drop(desktop);
        std::fs::remove_dir_all(&temp).unwrap();
    }

    #[test]
    fn only_cull_mode_skips_the_identification_lane() {
        assert!(wants_identify("both", true, true));
        assert!(wants_identify("identify", true, true));
        assert!(
            !wants_identify("cull", true, true),
            "cull mode is today's scan without identification"
        );
        assert!(
            !wants_identify(" CULL ", true, true),
            "the word is normalised before it is judged"
        );
        assert!(
            !wants_identify("identify", false, true),
            "the preset says so"
        );
        assert!(
            !wants_identify("identify", true, false),
            "identification without plates or numbers reads nothing"
        );
        assert!(wants_identify("nonsense", true, true), "unknown is both");
    }

    #[test]
    fn the_identify_lane_stays_on_the_workflow_gate_whatever_the_scope() {
        // Scope picks which subjects the lane works on, never whether it runs:
        // a "cull" album runs neither, an "everything" album still runs.
        for scope in ["keepers", "everything", " EVERYTHING "] {
            let settings = Settings {
                identify_scope: scope.into(),
                ..Default::default()
            };
            assert!(wants_identify(settings.workflow(), true, true));
            assert!(
                !wants_identify("cull", true, true),
                "{scope} does not turn identification on for a cull album"
            );
            assert_eq!(
                settings.identify_scope(),
                if scope.trim().eq_ignore_ascii_case("everything") {
                    "everything"
                } else {
                    "keepers"
                }
            );
        }
    }

    #[test]
    fn an_identify_album_stores_its_workflow_and_clears_the_automatic_cull() {
        let root = std::env::temp_dir().join(format!(
            "conrod-workflow-sheet-{}-{}",
            std::process::id(),
            now()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.jpg"), b"x").unwrap();
        let desktop = Desktop::open(root.clone()).unwrap();

        let out = desktop
            .dispatch(
                "scan",
                json!({
                    "root": root.to_string_lossy(),
                    "label": "Identify album",
                    "stage": "index",
                    "workflowMode": " IDENTIFY ",
                    "identifyScope": " Everything ",
                }),
            )
            .unwrap();
        let job = out["jobId"].as_i64().unwrap();
        let stored: String = lock(&desktop.db)
            .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
                r.get(0)
            })
            .unwrap();
        let map: Map<String, Value> = serde_json::from_str(&stored).unwrap();
        assert_eq!(
            map["workflow_mode"], "identify",
            "the sheet's word is stored normalised"
        );
        assert_eq!(
            map["identify_scope"], "everything",
            "the sheet's scope is stored normalised, and it is separate from the workflow"
        );
        assert_eq!(
            crate::operations::settings(&desktop, job)
                .unwrap()
                .identify_scope(),
            "everything"
        );
        assert_eq!(
            crate::operations::settings(&desktop, job)
                .unwrap()
                .workflow(),
            "identify"
        );

        // What the scan measured: one soft subject culled automatically, one
        // subject a person rejected by hand.
        let image: i64 = lock(&desktop.db)
            .query_row("SELECT id FROM images WHERE job_id=?", [job], |r| r.get(0))
            .unwrap();
        let (soft, rejected) = {
            let db = lock(&desktop.db);
            db.execute(
                "INSERT INTO detections(image_id,x1,y1,x2,y2,cls,conf,sharpness,rating,region_type,cull_reason) VALUES(?,1000,1000,3000,2000,'car',0.9,0.2,0.2,'vehicle','too blurred')",
                [image],
            )
            .unwrap();
            let soft = db.last_insert_rowid();
            db.execute(
                "INSERT INTO detections(image_id,x1,y1,x2,y2,cls,conf,sharpness,rating,region_type,rejected) VALUES(?,1000,1000,3000,2000,'car',0.9,0.9,0.9,'vehicle',1)",
                [image],
            )
            .unwrap();
            (soft, db.last_insert_rowid())
        };

        // The scan's finish path, before regrouping and the identify lane.
        assert!(
            desktop.clear_automatic_culls_if_identify(job).unwrap(),
            "identify mode clears the automatic cull"
        );
        assert_eq!(
            lock(&desktop.db)
                .query_row(
                    "SELECT cull_reason FROM detections WHERE id=?",
                    [soft],
                    |r| { r.get::<_, Option<String>>(0) }
                )
                .unwrap(),
            None,
            "no detection is left culled"
        );
        assert_eq!(
            lock(&desktop.db)
                .query_row(
                    "SELECT rejected FROM detections WHERE id=?",
                    [rejected],
                    |r| { r.get::<_, i64>(0) }
                )
                .unwrap(),
            1,
            "a hand reject is not an automatic cull"
        );

        // A sheet that sends no workflow leaves today's pipeline: a measured
        // cull stays.
        let plain_root = root.join("plain");
        std::fs::create_dir_all(&plain_root).unwrap();
        std::fs::write(plain_root.join("b.jpg"), b"x").unwrap();
        let plain = desktop
            .dispatch(
                "scan",
                json!({"root": plain_root.to_string_lossy(), "stage": "index"}),
            )
            .unwrap();
        let plain_job = plain["jobId"].as_i64().unwrap();
        assert_eq!(
            crate::operations::settings(&desktop, plain_job)
                .unwrap()
                .workflow(),
            "both",
            "missing is today's full pipeline"
        );
        let plain_image: i64 = lock(&desktop.db)
            .query_row("SELECT id FROM images WHERE job_id=?", [plain_job], |r| {
                r.get(0)
            })
            .unwrap();
        let plain_soft = {
            let db = lock(&desktop.db);
            db.execute(
                "INSERT INTO detections(image_id,x1,y1,x2,y2,cls,conf,sharpness,rating,region_type,cull_reason) VALUES(?,1000,1000,3000,2000,'car',0.9,0.2,0.2,'vehicle','too blurred')",
                [plain_image],
            )
            .unwrap();
            db.last_insert_rowid()
        };
        assert!(!desktop
            .clear_automatic_culls_if_identify(plain_job)
            .unwrap());
        assert_eq!(
            lock(&desktop.db)
                .query_row(
                    "SELECT cull_reason FROM detections WHERE id=?",
                    [plain_soft],
                    |r| r.get::<_, Option<String>>(0)
                )
                .unwrap(),
            Some("too blurred".into()),
            "both keeps the scan's cull"
        );

        drop(desktop);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_known_car_keeps_its_look_through_a_new_plate_and_an_undone_delete() {
        let lib = crate::testkit::Lib::new("known-rename");
        lib.sql(
            "INSERT INTO known_vehicles(plate,make,sponsors,embedding,aliases,updated_at) VALUES('2FK1NH','Ford','Shell','[1,2]','2FK1NE, 2FK1NR',1),('2FK1NR','Ford',NULL,NULL,NULL,1)",
            [],
        );
        let held = |plate: &str| {
            let all = lib.d().dispatch("known", json!({})).unwrap();
            let all = all.as_array().unwrap().clone();
            (all.len(), all.into_iter().find(|car| car["plate"] == plate))
        };
        // Two spellings of one plate made one.
        let car =
            json!({ "plate": "2fk1nr", "old_plate": "2fk1nh", "make": "Ford", "model": "Ranger" });
        lib.d().dispatch("save_known", car).unwrap();
        let (count, car) = held("2FK1NR");
        let car = car.unwrap();
        assert_eq!(count, 1);
        assert_eq!(
            (&car["model"], &car["sponsors"], &car["embedding"]),
            (&json!("Ranger"), &json!("Shell"), &json!("[1,2]"))
        );
        assert_eq!(car["aliases"], "2FK1NE, 2FK1NH");

        let deleted = lib
            .d()
            .dispatch("delete_known", json!({ "plate": "2FK1NR" }))
            .unwrap();
        assert_eq!(held("2FK1NR").0, 0);
        lib.d().dispatch("save_known", deleted).unwrap();
        let back = held("2FK1NR").1.unwrap();
        for key in ["make", "model", "sponsors", "embedding", "aliases"] {
            assert_eq!(back[key], car[key], "{key}");
        }
        assert_eq!(
            lib.d()
                .dispatch("delete_known", json!({ "plate": "NOBODY" }))
                .unwrap(),
            Value::Null
        );
    }

    #[test]
    fn delete_all_known_removes_every_vehicle() {
        let root =
            std::env::temp_dir().join(format!("conrod-known-{}-{}", std::process::id(), now()));
        let desktop = Desktop::open(root.clone()).unwrap();
        {
            let db = lock(&desktop.db);
            db.execute(
                "INSERT INTO known_vehicles(plate, updated_at) VALUES('ABC123', 1), ('XYZ789', 1)",
                [],
            )
            .unwrap();
        }

        let result = desktop.dispatch("delete_all_known", json!({})).unwrap();

        assert_eq!(result["removed"], 2);
        assert_eq!(
            desktop
                .db
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .query_row("SELECT count(*) FROM known_vehicles", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        drop(desktop);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn regroup_alone_picks_the_keeper_the_same_way_pick_of_pass_does() {
        use crate::testkit::Lib;
        let lib = Lib::new("regroup-pick");
        // Two frames a half second apart: one burst, no grouping stage.
        let (f1, f2) = (lib.frame("1.jpg", None), lib.frame("2.jpg", None));
        for (taken, image) in [(0.0, f1), (0.5, f2)] {
            lib.sql(
                "UPDATE images SET camera='cam',taken_at=? WHERE id=?",
                params![taken, image],
            );
        }
        let (weak, strong) = (
            lib.detection(f1, "vehicle", 0.3),
            lib.detection(f2, "vehicle", 0.86),
        );
        // The frame rating would favour the first; the subjects favour the second.
        lib.sql("UPDATE images SET rating=0.9 WHERE id=?", [f1]);
        lib.sql("UPDATE images SET rating=0.1 WHERE id=?", [f2]);
        lib.d().regroup(lib.job).unwrap();
        assert_eq!(
            lib.one::<i64>("SELECT id FROM detections WHERE burst_pick=1", []),
            strong,
            "regroup must not leave a keeper of its own choosing"
        );
        assert_eq!(
            lib.one::<Option<i64>>("SELECT burst_pick FROM images WHERE id=?", [f1]),
            None
        );
        // A later pick by the identify rule keeps exactly that frame.
        let lanes = Settings::default().lanes();
        crate::passes::pick_of_pass(&lock(&lib.d().db), lib.job, &lanes, false, true, 3).unwrap();
        assert_eq!(
            lib.one::<i64>("SELECT id FROM detections WHERE burst_pick=1", []),
            strong
        );
        let _ = weak;
    }

    #[test]
    fn regroup_splits_a_burst_where_the_subject_cuts_and_picks_once_per_moment() {
        use crate::testkit::Lib;
        let lib = Lib::new("regroup-moments");
        // Eight frames, 0.2 s apart, in one burst: four of a car centred in the
        // frame, then four of another far off to one side -- a cut, not a drift.
        for i in 0..8 {
            let image = lib.frame(&format!("{i}.jpg"), None);
            lib.sql(
                "UPDATE images SET camera='cam',taken_at=? WHERE id=?",
                params![f64::from(i) * 0.2, image],
            );
            let detection = lib.detection(image, "vehicle", 0.8);
            let scale = 0.1_f64.sqrt();
            let (w, h) = (6000.0 * scale, 4000.0 * scale);
            let (cx, cy) = if i < 4 {
                (3000.0, 2000.0)
            } else {
                (800.0, 3200.0)
            };
            lib.sql(
                "UPDATE detections SET x1=?,y1=?,x2=?,y2=? WHERE id=?",
                params![
                    cx - w / 2.0,
                    cy - h / 2.0,
                    cx + w / 2.0,
                    cy + h / 2.0,
                    detection
                ],
            );
        }
        lib.d().regroup(lib.job).unwrap();
        let keys: i64 = lib.one(
            "SELECT count(DISTINCT burst_key) FROM images WHERE job_id=?",
            [lib.job],
        );
        assert_eq!(keys, 2, "a cut must split the burst in two");
        let picks: i64 = lib.one("SELECT count(*) FROM detections WHERE burst_pick=1", []);
        assert_eq!(picks, keys, "one pick per burst_key");
        let one_each: i64 = lib.one(
            "SELECT count(*) FROM (SELECT i.burst_key FROM detections d JOIN images i ON i.id=d.image_id WHERE d.burst_pick=1 GROUP BY i.burst_key HAVING count(*)=1)",
            [],
        );
        assert_eq!(one_each, keys, "every key gets exactly one pick");
    }

    #[test]
    fn regroup_uses_the_albums_own_grouping_sensitivity() {
        use crate::testkit::Lib;
        let lib = Lib::new("regroup-sensitivity");
        // One time burst, 0.2 s apart: four frames of a car centred in the
        // frame, then four of another far off to one side -- a cut.
        for i in 0..8 {
            let image = lib.frame(&format!("{i}.jpg"), None);
            lib.sql(
                "UPDATE images SET camera='cam',taken_at=? WHERE id=?",
                params![f64::from(i) * 0.2, image],
            );
            let detection = lib.detection(image, "vehicle", 0.8);
            let scale = 0.1_f64.sqrt();
            let (w, h) = (6000.0 * scale, 4000.0 * scale);
            let (cx, cy) = if i < 4 {
                (3000.0, 2000.0)
            } else {
                (800.0, 3200.0)
            };
            lib.sql(
                "UPDATE detections SET x1=?,y1=?,x2=?,y2=? WHERE id=?",
                params![
                    cx - w / 2.0,
                    cy - h / 2.0,
                    cx + w / 2.0,
                    cy + h / 2.0,
                    detection
                ],
            );
        }
        let keys = |lib: &Lib| -> i64 {
            lib.one(
                "SELECT count(DISTINCT burst_key) FROM images WHERE job_id=?",
                [lib.job],
            )
        };
        let choose = |lib: &Lib, word: &str| {
            lib.run(
                "update_job_settings",
                json!({"jobId": lib.job, "patch": {"grouping_sensitivity": word}}),
            )
            .unwrap();
        };
        choose(&lib, "eager");
        lib.d().regroup(lib.job).unwrap();
        assert_eq!(keys(&lib), 2, "eager splits the burst at the other car");
        choose(&lib, "off");
        lib.d().regroup(lib.job).unwrap();
        assert_eq!(keys(&lib), 1, "off stacks the whole time burst");
        let stored: String = lib.one("SELECT settings_json FROM jobs WHERE id=?", [lib.job]);
        assert!(
            stored.contains("\"grouping_sensitivity\":\"off\""),
            "the album stores its own choice: {stored}"
        );
    }

    #[test]
    fn look_alike_bursts_join_unless_the_album_turns_it_off() {
        use crate::testkit::Lib;
        let lib = Lib::new("regroup-merge");
        // Two frames 4 s apart: the time cut (1.5 s) makes two bursts, but the
        // same camera, size, scene, box and livery say one subject.
        let thumb = lib.root.join("thumb.jpg");
        let image = image::RgbImage::from_fn(420, 280, |x, y| {
            let inside = (150..270).contains(&x) && (110..170).contains(&y);
            image::Rgb(if inside { [200, 30, 30] } else { [90, 90, 92] })
        });
        image.save(&thumb).unwrap();
        let mut frames = Vec::new();
        for (i, taken) in [(0, 0.0), (1, 4.0)] {
            let id = lib.frame(&format!("{i}.jpg"), None);
            lib.sql(
                "UPDATE images SET camera='cam',taken_at=?,thumb_path=? WHERE id=?",
                params![taken, thumb.to_string_lossy(), id],
            );
            lib.detection(id, "vehicle", 0.8);
            frames.push(id);
        }
        let key =
            |image: i64| -> i64 { lib.one("SELECT burst_key FROM images WHERE id=?", [image]) };

        lib.d().regroup(lib.job).unwrap();
        assert_eq!(
            key(frames[0]),
            key(frames[1]),
            "look-alikes join by default"
        );

        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {"grouping_merge": false}}),
        )
        .unwrap();
        assert_ne!(
            key(frames[0]),
            key(frames[1]),
            "the album can keep the time cut final"
        );
        let stored: String = lib.one("SELECT settings_json FROM jobs WHERE id=?", [lib.job]);
        assert!(
            stored.contains("\"grouping_merge\":false"),
            "the album stores its own choice: {stored}"
        );
    }

    #[test]
    fn turning_stacking_off_gives_every_frame_its_own_stack_and_no_keeper() {
        use crate::testkit::Lib;
        let lib = Lib::new("regroup-no-stacks");
        // Three frames a half second apart: one time burst, one moment.
        let mut frames = Vec::new();
        for i in 0..3 {
            let image = lib.frame(&format!("{i}.jpg"), None);
            lib.sql(
                "UPDATE images SET camera='cam',taken_at=? WHERE id=?",
                params![f64::from(i) * 0.5, image],
            );
            lib.detection(image, "vehicle", 0.8);
            frames.push(image);
        }
        let keys = || -> Vec<i64> {
            frames
                .iter()
                .map(|&image| lib.one("SELECT burst_key FROM images WHERE id=?", [image]))
                .collect()
        };
        let stacks = |on: bool| {
            lib.run(
                "update_job_settings",
                json!({"jobId": lib.job, "patch": {"grouping_stacks": on}}),
            )
            .unwrap();
        };
        stacks(false);
        let counts = lib.d().regroup(lib.job).unwrap();
        let off = keys();
        assert_eq!(
            counts["moments"], 3,
            "every frame is its own stack: {counts}"
        );
        assert_eq!(
            off,
            vec![1, 2, 3],
            "dense keys in the order the moments are numbered"
        );
        assert_eq!(
            lib.one::<i64>("SELECT count(*) FROM detections WHERE burst_pick=1", []),
            0,
            "no keeper is suggested when nothing is stacked"
        );
        assert_eq!(
            lib.one::<i64>(
                "SELECT count(*) FROM images WHERE job_id=? AND COALESCE(burst_pick,0)<>0",
                [lib.job]
            ),
            0
        );
        // The same album regrouped again numbers the same frames the same way.
        lib.d().regroup(lib.job).unwrap();
        assert_eq!(keys(), off, "the keys are deterministic");
        // Stacking back on: one stack, and a keeper.
        stacks(true);
        let counts = lib.d().regroup(lib.job).unwrap();
        assert_eq!(counts["moments"], 1, "{counts}");
        assert_eq!(
            lib.one::<i64>(
                "SELECT count(DISTINCT burst_key) FROM images WHERE job_id=?",
                [lib.job]
            ),
            1
        );
        assert!(counts["keepers"].as_u64().unwrap() >= 1, "{counts}");
        assert_eq!(
            lib.one::<i64>("SELECT count(*) FROM detections WHERE burst_pick=1", []),
            1,
            "one stack, one keeper"
        );
    }

    #[test]
    fn the_camera_focus_area_keeps_a_missed_frame_in_its_cars_moment() {
        use crate::testkit::Lib;
        let lib = Lib::new("regroup-af");
        // One burst: car A centred, a frame the detector missed, then car B far
        // off to one side. The missed frame's AF box sits where B is, which is
        // what the camera focused on.
        let a = lib.frame("a.jpg", None);
        let bare = lib.frame("bare.jpg", None);
        let b = lib.frame("b.jpg", None);
        for (taken, image) in [(0.0, a), (0.2, bare), (0.4, b)] {
            lib.sql(
                "UPDATE images SET camera='cam',taken_at=? WHERE id=?",
                params![taken, image],
            );
        }
        lib.detection(a, "vehicle", 0.8);
        lib.detection(b, "vehicle", 0.8);
        lib.sql(
            "UPDATE detections SET x1=3600,y1=2400,x2=4800,y2=3200 WHERE image_id=?",
            [b],
        );
        lib.sql(
            "UPDATE images SET af_x1=0.6,af_y1=0.6,af_x2=0.8,af_y2=0.8 WHERE id=?",
            [bare],
        );

        lib.d().regroup(lib.job).unwrap();
        let key =
            |image: i64| -> i64 { lib.one("SELECT burst_key FROM images WHERE id=?", [image]) };
        assert_ne!(key(a), key(b), "two cars, two moments");
        assert_eq!(
            key(bare),
            key(b),
            "the AF box anchors the missed frame to the car it focused on"
        );

        // Without the AF box the missed frame has no subject to be anchored by:
        // it joins the moment open before it, and B's car stands apart from it.
        lib.sql(
            "UPDATE images SET af_x1=NULL,af_y1=NULL,af_x2=NULL,af_y2=NULL WHERE id=?",
            [bare],
        );
        lib.d().regroup(lib.job).unwrap();
        assert_eq!(key(bare), key(a), "a box-less frame joins the open moment");
        assert_ne!(key(bare), key(b), "and stays apart from the car it was of");
    }

    #[test]
    fn the_albums_focus_anchor_choice_decides_where_a_missed_frame_goes() {
        use crate::testkit::Lib;
        let lib = Lib::new("regroup-af-off");
        let a = lib.frame("a.jpg", None);
        let bare = lib.frame("bare.jpg", None);
        let b = lib.frame("b.jpg", None);
        for (taken, image) in [(0.0, a), (0.2, bare), (0.4, b)] {
            lib.sql(
                "UPDATE images SET camera='cam',taken_at=? WHERE id=?",
                params![taken, image],
            );
        }
        lib.detection(a, "vehicle", 0.8);
        lib.detection(b, "vehicle", 0.8);
        lib.sql(
            "UPDATE detections SET x1=3600,y1=2400,x2=4800,y2=3200 WHERE image_id=?",
            [b],
        );
        lib.sql(
            "UPDATE images SET af_x1=0.6,af_y1=0.6,af_x2=0.8,af_y2=0.8 WHERE id=?",
            [bare],
        );
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {"grouping_focus_anchor": false}}),
        )
        .unwrap();
        lib.d().regroup(lib.job).unwrap();
        let key =
            |image: i64| -> i64 { lib.one("SELECT burst_key FROM images WHERE id=?", [image]) };
        assert_eq!(
            key(bare),
            key(a),
            "anchor off: the missed frame has no subject and joins the open moment"
        );
        assert_ne!(
            key(bare),
            key(b),
            "and is not anchored to the car the camera focused on"
        );
    }

    #[test]
    fn a_frame_the_focus_area_rates_is_anchored_by_it_not_by_its_bystander() {
        use crate::testkit::Lib;
        let lib = Lib::new("regroup-af-bystander");
        let a = lib.frame("a.jpg", None);
        let x = lib.frame("x.jpg", None);
        let b = lib.frame("b.jpg", None);
        for (taken, image) in [(0.0, a), (0.2, x), (0.4, b)] {
            lib.sql(
                "UPDATE images SET camera='cam',taken_at=? WHERE id=?",
                params![taken, image],
            );
        }
        lib.detection(a, "vehicle", 0.8);
        lib.detection(b, "vehicle", 0.8);
        lib.sql(
            "UPDATE detections SET x1=3600,y1=2400,x2=4800,y2=3200 WHERE image_id=?",
            [b],
        );
        // A detection that looks like car A's, but the camera focused on B's.
        let truck = lib.detection(x, "vehicle", 0.8);
        lib.sql(
            "UPDATE detections SET bystander=1,af_bystander=1 WHERE id=?",
            [truck],
        );
        lib.sql(
            "UPDATE images SET af_x1=0.6,af_y1=0.6,af_x2=0.8,af_y2=0.8 WHERE id=?",
            [x],
        );
        // The album's anchor choice is about frames the detector missed; a
        // frame whose subject the camera named is anchored by it regardless.
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {"grouping_focus_anchor": false}}),
        )
        .unwrap();
        lib.d().regroup(lib.job).unwrap();
        let key =
            |image: i64| -> i64 { lib.one("SELECT burst_key FROM images WHERE id=?", [image]) };
        assert_eq!(key(x), key(b), "the AF box is the subject");
        assert_ne!(key(x), key(a), "not the bystander that looks like car A");
    }

    #[test]
    fn the_review_payload_carries_the_camera_focus_box() {
        use crate::testkit::Lib;
        let lib = Lib::new("review-af");
        let focused = lib.frame("focused.jpg", None);
        let bare = lib.frame("bare.jpg", None);
        lib.sql(
            "UPDATE images SET af_x1=0.05,af_y1=0.1,af_x2=0.45,af_y2=0.55 WHERE id=?",
            [focused],
        );

        let review = lib.run("review", json!({"jobId": lib.job})).unwrap();
        let frames = review["frames"].as_array().unwrap();
        let shown = |id: i64| {
            frames
                .iter()
                .find(|frame| frame["id"].as_i64() == Some(id))
                .unwrap_or_else(|| panic!("frame {id} is in the payload: {review}"))
        };
        let box_ = shown(focused);
        assert_eq!(box_["af_x1"].as_f64(), Some(0.05));
        assert_eq!(box_["af_y1"].as_f64(), Some(0.1));
        assert_eq!(box_["af_x2"].as_f64(), Some(0.45));
        assert_eq!(box_["af_y2"].as_f64(), Some(0.55));
        let none = shown(bare);
        for column in ["af_x1", "af_y1", "af_x2", "af_y2"] {
            assert!(
                none[column].is_null(),
                "a frame the camera's focus area was not read for has no {column}: {none}"
            );
        }
    }

    #[test]
    fn a_hidden_copy_stays_out_of_the_review_payload_and_the_album_counts() {
        use crate::testkit::Lib;
        let lib = Lib::new("review-copy");
        let frame = lib.frame("frame.jpg", Some(1));
        let copy = lib.frame("copy.jpg", Some(1));
        lib.detection(frame, "vehicle", 0.9);
        lib.detection(copy, "vehicle", 0.8);
        lib.sql(
            "UPDATE images SET copy_of=? WHERE id=?",
            params![frame, copy],
        );

        let review = lib.run("review", json!({"jobId": lib.job})).unwrap();
        let frames = review["frames"].as_array().unwrap();
        assert_eq!(frames.len(), 1, "{review}");
        assert_eq!(frames[0]["id"].as_i64(), Some(frame));
        let detections = review["detections"].as_array().unwrap();
        assert!(
            detections
                .iter()
                .all(|d| d["image_id"].as_i64() == Some(frame)),
            "the copy's detection is hidden too: {review}"
        );

        let jobs = lib.run("jobs", json!({})).unwrap();
        let album = jobs
            .as_array()
            .unwrap()
            .iter()
            .find(|j| j["id"].as_i64() == Some(lib.job))
            .unwrap();
        assert_eq!(
            album["total"].as_i64(),
            Some(1),
            "the copy is not a frame of the album: {album}"
        );
        assert_eq!(album["copies"].as_i64(), Some(1), "{album}");
    }

    #[test]
    fn picking_and_rejecting_a_frame_are_mutually_exclusive() {
        let root =
            std::env::temp_dir().join(format!("conrod-pick-{}-{}", std::process::id(), now()));
        let desktop = Desktop::open(root.clone()).unwrap();
        let (job, image) = {
            let db = lock(&desktop.db);
            let job =
                conrod_store::create_job(&db, &root, Some("Test"), &json!(Settings::default()))
                    .unwrap();
            conrod_store::add_images(&db, job, &[root.join("test.jpg")]).unwrap();
            let image: i64 = db
                .query_row("SELECT id FROM images WHERE job_id=?", [job], |r| r.get(0))
                .unwrap();
            (job, image)
        };

        desktop
            .dispatch("mark", json!({"imageId":image,"picked":true}))
            .unwrap();
        let review = desktop.dispatch("review", json!({"jobId":job})).unwrap();
        assert_eq!(review["frames"][0]["picked"], 1);
        assert_eq!(review["frames"][0]["rejected"], 0);

        desktop
            .dispatch("mark", json!({"imageId":image,"rejected":true}))
            .unwrap();
        let review = desktop.dispatch("review", json!({"jobId":job})).unwrap();
        assert_eq!(review["frames"][0]["rejected"], 1);
        assert_eq!(review["frames"][0]["picked"], 0, "rejecting clears a pick");

        drop(desktop);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A frame-level reject, take-back or pick leaves every subject's own
    /// reject and cull reason standing: the frame's reject sets subjects
    /// aside at read time, never by rewriting them.
    #[test]
    fn a_frame_mark_leaves_subject_rejects_and_reasons_alone() {
        let root = std::env::temp_dir().join(format!(
            "conrod-frame-mark-{}-{}",
            std::process::id(),
            now()
        ));
        let desktop = Desktop::open(root.clone()).unwrap();
        let (job, image) = {
            let db = lock(&desktop.db);
            let job =
                conrod_store::create_job(&db, &root, Some("Test"), &json!(Settings::default()))
                    .unwrap();
            conrod_store::add_images(&db, job, &[root.join("test.jpg")]).unwrap();
            let image: i64 = db
                .query_row("SELECT id FROM images WHERE job_id=?", [job], |r| r.get(0))
                .unwrap();
            db.execute(
                "INSERT INTO detections(image_id,x1,y1,x2,y2,cls,conf,sharpness,rating,region_type,rejected,cull_reason) VALUES(?,1000,1000,3000,2000,'car',0.9,0.9,0.9,'vehicle',1,'behind')",
                [image],
            )
            .unwrap();
            let hand_rejected = db.last_insert_rowid();
            db.execute(
                "INSERT INTO detections(image_id,x1,y1,x2,y2,cls,conf,sharpness,rating,region_type,cull_reason) VALUES(?,1000,1000,3000,2000,'car',0.9,0.2,0.2,'vehicle','too blurred')",
                [image],
            )
            .unwrap();
            let culled = db.last_insert_rowid();
            (job, (image, hand_rejected, culled))
        };
        let (image, hand_rejected, culled) = image;
        let subjects = |desktop: &Desktop| {
            let db = lock(&desktop.db);
            let read = |id: i64| {
                db.query_row(
                    "SELECT rejected,cull_reason FROM detections WHERE id=?",
                    [id],
                    |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?)),
                )
                .unwrap()
            };
            (read(hand_rejected), read(culled))
        };
        let whole = (
            (1, Some("behind".to_string())),
            (0, Some("too blurred".to_string())),
        );
        assert_eq!(subjects(&desktop), whole, "as inserted");
        for mark in [
            json!({"imageId": image, "rejected": true}),
            json!({"imageId": image, "rejected": false}),
            json!({"imageId": image, "picked": true}),
            json!({"imageId": image, "rejected": true}),
        ] {
            desktop.dispatch("mark", mark.clone()).unwrap();
            assert_eq!(subjects(&desktop), whole, "after {mark}");
        }
        let _ = job;
        drop(desktop);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The real album the user opens (default `~/.conrod/conrod.db`, job 106:
    /// 3,061 frames and 41,779 detections), read-only. Measures the SQL read,
    /// the payload build and the JSON encode -- the three parts between the
    /// click and the grid.
    ///
    /// `cargo test -p conrod-engine --release review_payload_speed -- --ignored --nocapture`
    /// (override with `CONROD_REVIEW_DB` / `CONROD_REVIEW_JOB`).
    #[test]
    #[ignore]
    fn review_payload_speed() {
        use rusqlite::OpenFlags;
        use std::time::Instant;
        let path = std::env::var("CONROD_REVIEW_DB")
            .map(PathBuf::from)
            .unwrap_or_else(|_| conrod_store::db_path());
        if !path.exists() {
            eprintln!("no album database at {}; skipping", path.display());
            return;
        }
        let job: i64 = std::env::var("CONROD_REVIEW_JOB")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(106);
        let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("open the album read-only");
        const FRAME_SQL: &str = "SELECT i.id,i.path,i.status,i.thumb_path,i.preview_path,i.width,i.height,i.rating,i.rejected,i.picked,i.burst_key,i.dupe_key,i.error, COALESCE(i.stars,(SELECT max(d.stars) FROM detections d WHERE d.image_id=i.id)) AS manual_stars, COALESCE((SELECT max(d.burst_pick) FROM detections d WHERE d.image_id=i.id AND d.burst_pick=1), i.burst_pick) AS burst_pick, i.set_id,i.set_kind,i.moments,i.exposure_verdict,i.highlight_clip,i.shadow_clip,i.dark_frame,i.flaw,i.tilt_deg,i.converge_deg,i.level_verdict,i.buck_score,i.taste,i.comp_placement,i.comp_mode,i.comp_balance_x,i.comp_balance_y,i.comp_symmetry,i.comp_clutter,i.comp_lines,i.comp_subject_share,i.comp_at,i.af_x1,i.af_y1,i.af_x2,i.af_y2,i.camera,i.lens,i.iso,i.file_size,i.exposure_time,i.exposure_bias,i.f_number,i.focal_length,i.focus_distance,i.taken_at FROM images i WHERE job_id=? AND COALESCE(i.copy_of,0)=0 AND COALESCE(i.visible,1)=1 ORDER BY path";
        const DET_SQL: &str = "SELECT d.id,d.image_id,d.cls,d.crop_path,d.x1,d.y1,d.x2,d.y2,d.sharpness,d.panning,d.number,d.plate,d.cull_reason,d.attributes,d.burst_pick,d.region_type,d.reviewed,d.read_at,d.rejected,d.bystander,d.stars,d.group_key,d.group_size,d.group_agreement,d.embedding,d.rating,d.rating_verdict,d.sharp_end,d.quality,d.cut_sides,d.subject_frac,d.lead_room,d.framing_score FROM detections d JOIN images i ON i.id=d.image_id WHERE i.job_id=? AND COALESCE(i.copy_of,0)=0 AND COALESCE(i.visible,1)=1 ORDER BY d.image_id,d.id";

        let mut sql = f64::MAX;
        let mut payload = f64::MAX;
        let mut encode = f64::MAX;
        let mut bytes = 0;
        let mut counted = (0, 0);
        for _ in 0..3 {
            let t = Instant::now();
            let frames = rows(&db, FRAME_SQL, [job]).unwrap();
            let detections = rows(&db, DET_SQL, [job]).unwrap();
            sql = sql.min(t.elapsed().as_secs_f64());
            counted = (frames.len(), detections.len());
            drop(frames);

            let t = Instant::now();
            let value = review_payload(&db, job).unwrap();
            payload = payload.min(t.elapsed().as_secs_f64());

            let t = Instant::now();
            bytes = serde_json::to_string(&value).unwrap().len();
            encode = encode.min(t.elapsed().as_secs_f64());
        }
        println!(
            "review job {job}: {} frames, {} detections; sql {sql:.3} s, payload {payload:.3} s, json {encode:.3} s, {} MB",
            counted.0,
            counted.1,
            bytes / (1024 * 1024)
        );
        assert!(
            payload < 1.0,
            "the review payload takes {payload:.2} s (target under 1 s)"
        );
    }

    #[test]
    fn the_review_payload_carries_the_shot_details() {
        use crate::testkit::Lib;
        let lib = Lib::new("review-shot-details");
        let image = lib.frame("1.jpg", None);
        lib.sql(
            "UPDATE images SET camera='Canon EOS R7 358',lens='EF100-400mm F4.5-5.6L IS II USM',
                    iso=400,file_size=123456,exposure_time=0.001,exposure_bias=-0.3,
                    f_number=5.6,focal_length=400,focus_distance=7.5,taken_at=1760000000
              WHERE id=?",
            params![image],
        );
        let out = lib.run("review", json!({"jobId": lib.job})).unwrap();
        let frame = &out["frames"][0];
        assert_eq!(frame["camera"], "Canon EOS R7 358");
        assert_eq!(frame["lens"], "EF100-400mm F4.5-5.6L IS II USM");
        assert_eq!(frame["iso"], 400);
        assert_eq!(frame["file_size"], 123456);
        assert_eq!(frame["exposure_time"].as_f64(), Some(0.001));
        assert_eq!(frame["exposure_bias"].as_f64(), Some(-0.3));
        assert_eq!(frame["f_number"].as_f64(), Some(5.6));
        assert_eq!(frame["focal_length"].as_f64(), Some(400.0));
        assert_eq!(frame["focus_distance"].as_f64(), Some(7.5));
        assert_eq!(frame["taken_at"].as_f64(), Some(1760000000.0));
    }

    #[test]
    fn shoot_stats_counts_the_album_and_backfills_an_old_row() {
        use crate::testkit::Lib;
        let lib = Lib::new("shoot-stats");
        let (f1, f2, f3) = (
            lib.frame("1.jpg", Some(1)),
            lib.frame("2.jpg", Some(2)),
            lib.frame("3.jpg", Some(2)),
        );
        lib.sql(
            "UPDATE images SET camera='Canon EOS R7 358',lens='EF100-400mm',iso=400,
                    file_size=1000,f_number=5.6,exposure_time=0.001,focal_length=400,
                    taken_at=100,stars=5,af_x1=0.20,af_y1=0.30,af_x2=0.30,af_y2=0.40,
                    af_sharpness=0.9,time_burst=1
              WHERE id=?",
            params![f1],
        );
        lib.sql(
            "UPDATE images SET camera='Nikon Z9',lens='NIKKOR Z 400mm',iso=800,
                    file_size=2000,f_number=4.0,exposure_time=0.002,focal_length=400,
                    taken_at=200,rejected=1,af_x1=0.70,af_y1=0.70,af_x2=0.80,af_y2=0.80,
                    af_sharpness=0.3,time_burst=2
              WHERE id=?",
            params![f2],
        );
        lib.sql(
            "UPDATE images SET camera='Canon EOS R7 358',lens='EF100-400mm',iso=400,
                    file_size=4000,f_number=5.6,exposure_time=0.001,focal_length=400,
                    burst_pick=1,af_x1=0.10,af_y1=0.10,af_x2=0.20,af_y2=0.20,
                    time_burst=2
              WHERE id=?",
            params![f3],
        );
        // A hidden copy is counted apart and never in the shoot's own totals.
        let copy = lib.frame("copy.jpg", Some(1));
        lib.sql(
            "UPDATE images SET copy_of=?,camera='Canon EOS R7 358',file_size=9999 WHERE id=?",
            params![f1, copy],
        );
        // A row an older scan left without shot details, backed by a real file.
        std::fs::write(lib.root.join("old.jpg"), b"backfill").unwrap();
        let old = lib.frame("old.jpg", None);
        let (d1, d2, d3) = (
            lib.detection(f1, "vehicle", 0.9),
            lib.detection(f2, "vehicle", 0.9),
            lib.detection(f1, "vehicle", 0.9),
        );
        lib.sql(
            "UPDATE detections SET panning=1,sharpness_verdict='sharp',burst_pick=1,stars=4 WHERE id=?",
            [d1],
        );
        lib.sql(
            "UPDATE detections SET sharpness_verdict='soft',stars=2 WHERE id=?",
            [d2],
        );
        lib.sql(
            "UPDATE detections SET sharpness_verdict='blurred',stars=3 WHERE id=?",
            [d3],
        );

        let out = lib.run("shoot_stats", json!({"jobId": lib.job})).unwrap();
        assert_eq!(out["frames"], 4, "four visible done originals");
        assert_eq!(out["copies_hidden"], 1);
        assert_eq!(out["size_bytes"], 7008, "the old row's real 8-byte file");
        assert_eq!(out["backfilled"], 1, "only the old row had to be read");
        assert_eq!(
            out["cameras"],
            json!([
                {"name": "Canon EOS R7 358", "count": 2},
                {"name": "Nikon Z9", "count": 1}
            ])
        );
        assert_eq!(
            out["lenses"],
            json!([
                {"name": "EF100-400mm", "count": 2},
                {"name": "NIKKOR Z 400mm", "count": 1}
            ])
        );
        assert_eq!(
            out["most_used"],
            json!({
                "camera": "Canon EOS R7 358",
                "lens": "EF100-400mm",
                "f_number": 5.6,
                "shutter": 0.001,
                "iso": 400,
                "focal_length": 400.0
            })
        );
        assert_eq!(
            out["f_numbers"],
            json!([{"value": 5.6, "count": 2}, {"value": 4.0, "count": 1}])
        );
        assert_eq!(
            out["isos"],
            json!([{"value": 400, "count": 2}, {"value": 800, "count": 1}])
        );
        assert_eq!(out["focal_lengths"], json!([{"value": 400.0, "count": 3}]));
        assert_eq!(
            out["shutters"],
            json!([{"value": 0.001, "count": 2}, {"value": 0.002, "count": 1}])
        );
        assert_eq!(out["pans"], 1, "one frame has a panning detection");
        assert_eq!(out["bursts"], 2, "two distinct burst keys");
        assert_eq!(out["blurred"], 1);
        assert_eq!(out["soft"], 1);
        assert_eq!(out["sharp"], 1);
        assert_eq!(
            out["af"],
            json!({"frames": 4, "missing": 1, "off_subject": 1, "no_subject": 1, "soft": 1})
        );
        assert_eq!(out["keepers"], 2, "a picked frame and a picked subject");
        assert_eq!(out["rejected"], 1);
        assert_eq!(
            out["stars"],
            json!([
                {"value": 0, "count": 2},
                {"value": 2, "count": 1},
                {"value": 5, "count": 1}
            ]),
            "a hand star outranks a subject's, and both outrank nothing"
        );
        assert_eq!(out["taken_from"].as_f64(), Some(100.0));
        assert_eq!(out["taken_to"].as_f64(), Some(200.0));
        assert_eq!(out["shooting_seconds"], 100);
        assert_eq!(
            out["catalog_match"]["compared"], 0,
            "Lightroom was never asked"
        );

        // The old row now knows its size, and a second call has nothing to do.
        let (size, lens, iso): (i64, Option<String>, Option<i64>) = lib
            .db()
            .query_row(
                "SELECT file_size, lens, iso FROM images WHERE id=?",
                [old],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((size, lens, iso), (8, None, None));
        let again = lib.run("shoot_stats", json!({"jobId": lib.job})).unwrap();
        assert_eq!(again["backfilled"], 0);
        assert_eq!(again["size_bytes"], out["size_bytes"]);
    }

    #[test]
    fn global_stats_aggregates_every_album_and_only_complete_gear() {
        use crate::testkit::Lib;
        let lib = Lib::new("global-stats");
        // `Lib` only opens one album; the second is this library's own next job
        // in the same database.
        let job2 = conrod_store::create_job(
            &lib.db(),
            &lib.root,
            Some("Second"),
            &json!(Settings::default()),
        )
        .unwrap();
        let frame = |job: i64, name: &str, burst: Option<i64>| -> i64 {
            let db = lib.db();
            db.execute(
                "INSERT INTO images(job_id,path,status,width,height,burst_key,time_burst)
                 VALUES(?,?,'done',6000,4000,?,?)",
                params![job, lib.root.join(name).to_string_lossy(), burst, burst],
            )
            .unwrap();
            db.last_insert_rowid()
        };
        let job1 = lib.job;
        let (a1, a2, a3, a4, a5, a6) = (
            frame(job1, "a1.cr3", Some(1)),
            frame(job1, "a2.cr3", Some(2)),
            frame(job1, "a3.cr3", Some(2)),
            frame(job1, "a4.cr3", None),
            frame(job1, "a5.cr3", None),
            frame(job1, "a6.cr3", Some(3)),
        );
        let (b1, b2) = (
            frame(job2, "b1.cr3", Some(1)),
            frame(job2, "b2.cr3", Some(1)),
        );

        // Album 1 records the whole gear chain on every visible frame, so it is
        // the one album the gear and exposure lists may count.
        let canon = "UPDATE images SET camera='Canon EOS R7 358', lens='RF-S 18-150mm',
                iso=?, f_number=?, exposure_time=?, focal_length=?, file_size=?,
                taken_at=?, stars=? WHERE id=?";
        lib.sql(canon, params![100, 6.3, 0.008, 50.0, 1000, 1000, 0, a1]);
        lib.sql(canon, params![100, 6.3, 0.008, 50.0, 1000, 1010, 0, a2]);
        lib.sql(canon, params![100, 6.3, 0.008, 50.0, 1000, 1020, 0, a3]);
        lib.sql(canon, params![100, 6.3, 0.008, 150.0, 1000, 1030, 0, a4]);
        lib.sql(canon, params![200, 8.0, 0.004, 150.0, 1000, 1040, 0, a5]);
        lib.sql(canon, params![200, 8.0, 0.004, 150.0, 1000, 1050, 5, a6]);
        // Album 2 is incomplete: its second frame lost the lens in the header,
        // so none of its gear or exposure may reach the library lists.
        let nikon = "UPDATE images SET camera='Nikon Z9', lens=?, iso=800, f_number=4.0,
                exposure_time=0.002, focal_length=400.0, file_size=?, taken_at=?,
                rejected=? WHERE id=?";
        lib.sql(nikon, params!["NIKKOR Z 400mm", 2000, 2000, 0, b1]);
        lib.sql(nikon, params![None::<String>, 3000, 2300, 1, b2]);

        // Picks: a3 overrides the engine's suggestion in its burst (a2); a4 is
        // picked with no burst at all; a5 is suggested in the same NULL burst
        // and must not be suppressed by a4; a6 is only hand-starred.
        lib.sql("UPDATE images SET picked=1 WHERE id=?", [a3]);
        lib.sql("UPDATE images SET picked=1 WHERE id=?", [a4]);
        // A hidden copy is counted apart and never in the library's totals.
        let copy = frame(job1, "a1-copy.cr3", None);
        lib.sql(
            "UPDATE images SET copy_of=?, camera='Canon EOS R7 358', lens='RF-S 18-150mm',
                    iso=100, f_number=6.3, exposure_time=0.008, focal_length=50.0,
                    file_size=9999, taken_at=5000 WHERE id=?",
            params![a1, copy],
        );

        // Autofocus: a1/a3/a5/a6/b1 inside their subject, a2 beside it, b2 with
        // no subject at all, a4 without an AF area.
        let af_on = "UPDATE images SET af_x1=0.20, af_y1=0.30, af_x2=0.30, af_y2=0.40,
                af_sharpness=? WHERE id=?";
        lib.sql(af_on, params![0.3, a1]);
        lib.sql(af_on, params![0.9, a3]);
        lib.sql(af_on, params![None::<f64>, a5]);
        lib.sql(af_on, params![None::<f64>, a6]);
        lib.sql(af_on, params![0.9, b1]);
        lib.sql(af_on, params![None::<f64>, b2]);
        lib.sql(
            "UPDATE images SET af_x1=0.70, af_y1=0.70, af_x2=0.80, af_y2=0.80 WHERE id=?",
            [a2],
        );

        let (d1, d2, d3, d4, d5, d6) = (
            lib.detection(a1, "vehicle", 0.9),
            lib.detection(a2, "vehicle", 0.9),
            lib.detection(a3, "vehicle", 0.9),
            lib.detection(a5, "vehicle", 0.9),
            lib.detection(a6, "vehicle", 0.9),
            lib.detection(b1, "vehicle", 0.9),
        );
        lib.sql(
            "UPDATE detections SET sharpness_verdict='sharp', panning=1 WHERE id=?",
            [d1],
        );
        lib.sql(
            "UPDATE detections SET sharpness_verdict='soft', burst_pick=1 WHERE id=?",
            [d2],
        );
        lib.sql(
            "UPDATE detections SET sharpness_verdict='sharp' WHERE id=?",
            [d3],
        );
        lib.sql(
            "UPDATE detections SET sharpness_verdict='soft', burst_pick=1 WHERE id=?",
            [d4],
        );
        lib.sql(
            "UPDATE detections SET sharpness_verdict='blurred' WHERE id=?",
            [d5],
        );
        lib.sql(
            "UPDATE detections SET sharpness_verdict='sharp', burst_pick=1 WHERE id=?",
            [d6],
        );

        let out = lib.run("global_stats", json!({})).unwrap();
        assert_eq!(
            out,
            json!({
                "albums": 2,
                "complete_albums": 1,
                "frames": 8,
                "complete_frames": 6,
                "copies_hidden": 1,
                "size_bytes": 11000,
                "cameras": [{"name": "Canon EOS R7 358", "count": 6}],
                "lenses": [{"name": "RF-S 18-150mm", "count": 6}],
                "most_used": {
                    "camera": "Canon EOS R7 358",
                    "lens": "RF-S 18-150mm",
                    "f_number": 6.3,
                    "shutter": 0.008,
                    "iso": 100,
                    "focal_length": 50.0,
                },
                "f_numbers": [
                    {"value": 6.3, "count": 4},
                    {"value": 8.0, "count": 2}
                ],
                "shutters": [
                    {"value": 0.008, "count": 4},
                    {"value": 0.004, "count": 2}
                ],
                "isos": [
                    {"value": 100, "count": 4},
                    {"value": 200, "count": 2}
                ],
                "focal_lengths": [
                    {"value": 50.0, "count": 3},
                    {"value": 150.0, "count": 3}
                ],
                "pans": 1,
                "bursts": 4,
                "blurred": 1,
                "soft": 2,
                "sharp": 3,
                "af": {
                    "frames": 8,
                    "missing": 1,
                    "off_subject": 1,
                    "no_subject": 1,
                    "soft": 1
                },
                "keepers": 4,
                "rejected": 1,
                "shooting_seconds": 350,
                "average_shoot_seconds": 175,
                "longest_shoot_seconds": 300,
                "timed_albums": 2
            })
        );
    }

    #[test]
    fn a_night_between_two_days_is_not_time_spent_shooting() {
        use crate::testkit::Lib;
        let lib = Lib::new("shooting-time");
        for (name, at) in [("1", 1000), ("2", 4600), ("3", 90_000), ("4", 90_600)] {
            let photo = lib.frame(name, None);
            lib.sql(
                "UPDATE images SET taken_at=? WHERE id=?",
                params![at, photo],
            );
        }
        let album = lib.run("shoot_stats", json!({"jobId": lib.job})).unwrap();
        assert_eq!(album["shooting_seconds"], 3600 + 600);
        let library = lib.run("global_stats", json!({})).unwrap();
        assert_eq!(library["shooting_seconds"], 3600 + 600);
        assert_eq!(library["longest_shoot_seconds"], 3600 + 600);
        assert_eq!(library["timed_albums"], 1);
    }

    #[test]
    fn global_stats_without_a_complete_album_has_no_gear() {
        use crate::testkit::Lib;
        let lib = Lib::new("global-stats-empty");
        let frame = lib.frame("only.cr3", Some(1));
        // One missing lens is enough to keep the album out of the gear lists.
        lib.sql(
            "UPDATE images SET camera='Canon EOS R7 358', lens=NULL, iso=100, f_number=6.3,
                    exposure_time=0.008, focal_length=50.0, file_size=500, taken_at=10,
                    time_burst=1
              WHERE id=?",
            [frame],
        );
        lib.detection(frame, "vehicle", 0.9);
        let out = lib.run("global_stats", json!({})).unwrap();
        assert_eq!(
            out,
            json!({
                "albums": 1,
                "complete_albums": 0,
                "frames": 1,
                "complete_frames": 0,
                "copies_hidden": 0,
                "size_bytes": 500,
                "cameras": [],
                "lenses": [],
                "most_used": {
                    "camera": null,
                    "lens": null,
                    "f_number": null,
                    "shutter": null,
                    "iso": null,
                    "focal_length": null,
                },
                "f_numbers": [],
                "shutters": [],
                "isos": [],
                "focal_lengths": [],
                "pans": 0,
                "bursts": 1,
                "blurred": 0,
                "soft": 0,
                "sharp": 0,
                "af": {
                    "frames": 1,
                    "missing": 1,
                    "off_subject": 0,
                    "no_subject": 0,
                    "soft": 0
                },
                "keepers": 0,
                "rejected": 0,
                "shooting_seconds": 0,
                "average_shoot_seconds": 0,
                "longest_shoot_seconds": 0,
                "timed_albums": 0
            })
        );
    }

    #[test]
    fn a_resume_starts_at_the_first_stage_with_unfinished_work() {
        use conrod_core::progress::{IDENTIFY_DECISION, IDENTIFY_OCR, IDENTIFY_VISION};
        // Nothing unread: no Continue work.
        use crate::operations::StagesOn;
        let all = StagesOn {
            ocr: true,
            decision: true,
            vision: true,
        };
        let no_decision = StagesOn {
            decision: false,
            ..all
        };
        // Nothing unread: no Continue work.
        assert_eq!(resume_stage_for(0, 0, 0, all), None);
        // Any subject without an OCR pass: reading numbers comes first.
        assert_eq!(resume_stage_for(10, 3, 4, all), Some(IDENTIFY_OCR));
        // Every unread subject has its OCR pass (the report's stop at naming),
        // so naming is the first real work: no duplicate OCR.
        assert_eq!(resume_stage_for(161, 0, 0, all), Some(IDENTIFY_VISION));
        // Unjudged frames come before naming when moments is on...
        assert_eq!(resume_stage_for(10, 0, 6, all), Some(IDENTIFY_DECISION));
        // ...but a skipped moments stage never claims first place.
        assert_eq!(
            resume_stage_for(10, 0, 6, no_decision),
            Some(IDENTIFY_VISION)
        );
        // An album with OCR switched off never resumes at OCR, whatever the
        // subjects lack: its Continue would only be refused.
        let no_ocr = StagesOn { ocr: false, ..all };
        assert_eq!(resume_stage_for(10, 3, 4, no_ocr), Some(IDENTIFY_DECISION));
        assert_eq!(resume_stage_for(10, 3, 0, no_ocr), Some(IDENTIFY_VISION));
        // Vision off as well: only the Decision stage is left to continue.
        let ocr_vision_off = StagesOn {
            ocr: false,
            vision: false,
            ..all
        };
        assert_eq!(
            resume_stage_for(10, 3, 4, ocr_vision_off),
            Some(IDENTIFY_DECISION)
        );
        // Every stage off: nothing to continue, so no Continue button.
        let none = StagesOn {
            ocr: false,
            decision: false,
            vision: false,
        };
        assert_eq!(resume_stage_for(10, 3, 4, none), None);
    }

    #[test]
    fn dealer_per_angle_grouping_and_set_dealer_tag_checklist() {
        let lib = crate::testkit::Lib::new("dealer-angle");
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {"scan_profile": "auto-dealer", "use_dealer_tagger": true, "dealer_drive_side": "rhd"}}),
        )
        .unwrap();
        let a = lib.frame("01.jpg", None);
        let b = lib.frame("02.jpg", None);
        let c = lib.frame("03.jpg", None);
        let d = lib.frame("04.jpg", None);
        lib.sql(
            "UPDATE images SET taken_at=100.0, rating=0.8, status='done' WHERE id=?",
            [a],
        );
        lib.sql(
            "UPDATE images SET taken_at=200.0, rating=0.9, status='done' WHERE id=?",
            [b],
        );
        lib.sql(
            "UPDATE images SET taken_at=101.0, rating=0.7, status='done' WHERE id=?",
            [c],
        );
        lib.sql(
            "UPDATE images SET taken_at=102.0, rating=0.7, status='done' WHERE id=?",
            [d],
        );

        let front34_r = json!({
            "tag": "ext_front34", "prob": 0.90, "side": "R", "side_prob": 0.95,
            "flags": {"plate_visible": true, "reflection": false, "people": false},
            "top3": [{"tag": "ext_front34", "prob": 0.90}, {"tag": "ext_front", "prob": 0.06}],
            "confirmed": false
        });
        let med = json!({
            "tag": "ext_rear", "prob": 0.65,
            "flags": {"plate_visible": false, "reflection": false, "people": false},
            "top3": [{"tag": "ext_rear", "prob": 0.65}, {"tag": "ext_rear34", "prob": 0.25}],
            "confirmed": false
        });
        lib.sql(
            "UPDATE images SET dealer_tag=? WHERE id IN (?,?)",
            params![front34_r.to_string(), a, b],
        );
        lib.sql(
            "UPDATE images SET dealer_tag=? WHERE id=?",
            params![med.to_string(), c],
        );

        lib.d().regroup(lib.job).unwrap();
        let bk = |id: i64| -> i64 {
            lib.db()
                .query_row("SELECT burst_key FROM images WHERE id=?", [id], |r| {
                    r.get(0)
                })
                .unwrap()
        };
        // High-confidence frames with identical (tag, side) share one angle stack
        // even though they were shot 100s apart.
        assert_eq!(bk(a), bk(b));
        // Medium unconfirmed frame stays in normal time grouping with frame d.
        assert_ne!(bk(c), bk(a));
        assert_eq!(bk(c), bk(d));

        let review = lib.d().review_data(lib.job).unwrap();
        let checklist = review.dealer_checklist.expect("checklist on auto-dealer");
        assert_eq!(checklist.done, 1, "only ext_front34 R is covered");

        // User confirms c as ext_rear34 (R) -> marks ext_rear34 R covered and regroups.
        lib.run(
            "set_dealer_tag",
            json!({"imageId": c, "tag": "ext_rear34", "side": "R"}),
        )
        .unwrap();
        let review2 = lib.d().review_data(lib.job).unwrap();
        let checklist2 = review2.dealer_checklist.expect("checklist");
        assert_eq!(checklist2.done, 2);
        assert_ne!(bk(c), bk(d));

        // Clear tag with null.
        lib.run("set_dealer_tag", json!({"imageId": c, "tag": null}))
            .unwrap();
        let cleared: Option<String> = lib
            .db()
            .query_row("SELECT dealer_tag FROM images WHERE id=?", [c], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(cleared, None);
    }
}
