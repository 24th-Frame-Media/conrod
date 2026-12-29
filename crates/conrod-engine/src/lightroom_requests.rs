//! Lightroom's requests to Conrod (issue #64): the app announcement, the
//! albums status the plug-in reads, and the version-2 requests in `bridge\in`.
//!
//! The wire contract is the Lightroom rows of `API.md` (the same text the
//! plug-in half is built against): `app.json` rewritten at every real app
//! start, `status\albums.json` whenever the albums change (at most every 2 s,
//! always once at a scan's end), and requests of kind `import`, `open` and
//! `results` consumed oldest first by the `lightroom_requests` command.
//! Version-1 `to-conrod` flag packages are not requests: they stay for
//! [`crate::lightroom::import`], which must leave request files alone.
//!
//! Marks that arrive with an import request are second opinions: they are
//! applied through the existing import code ([`crate::lightroom::apply_marks`])
//! once the album's frames exist -- immediately when the album is already
//! there, otherwise from the pending file below at that album's scan end.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use serde_json::{json, Map, Value};

use crate::desktop::{rows, Desktop, Result};
use crate::lightroom::{
    bridge_root, ensure_directory, epoch_from_iso, iso_from_epoch, modified_epoch, normalize_path,
    write_package, COLORS,
};
use crate::{err, lock, now};
use rusqlite::params;

/// The request version of the contract.
pub const REQUEST_VERSION: i64 = 2;
/// The most photos one request may carry.
pub const MAX_PHOTOS: usize = 50_000;
/// The largest request file read, in bytes (64 MB).
pub const MAX_BYTES: u64 = 64 * 1024 * 1024;
/// A request older than this is filed away unopened.
const MAX_AGE_S: f64 = 86_400.0;
/// The albums status is written at most this often per bridge folder.
const THROTTLE: std::time::Duration = std::time::Duration::from_secs(2);
/// ...and at least this often while Conrod runs, changed or not: the plug-in
/// treats a status file older than a day as old news, so an idle Conrod must
/// still say it is there.
const KEEPALIVE: std::time::Duration = std::time::Duration::from_secs(3600);

fn folder(d: &Desktop, name: &str) -> PathBuf {
    bridge_root(d).join(name)
}

fn status_dir(d: &Desktop) -> PathBuf {
    folder(d, "status")
}

// --- paths -------------------------------------------------------------------

/// Whether `path` is absolute in the sense the plug-in's paths are: a Windows
/// drive or UNC path, a rooted path, or a POSIX absolute path.
pub fn is_absolute(path: &str) -> bool {
    let path = path.trim();
    if path.is_empty() {
        return false;
    }
    if path.starts_with('/') || path.starts_with('\\') {
        return true; // POSIX absolute, UNC, or drive-rooted
    }
    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

/// The comparison key of a folder: normalised and without a trailing
/// separator, so `C:\Photos\` and `c:/photos` are the same folder. A drive
/// root keeps its separator (`c:\`).
pub fn folder_key(path: &str) -> String {
    let key = normalize_path(path);
    let trimmed = key.trim_end_matches('\\');
    if trimmed.len() >= 2 && trimmed.ends_with(':') {
        format!("{trimmed}\\")
    } else if trimmed.is_empty() && key.starts_with("\\\\") {
        "\\".to_string()
    } else {
        trimmed.to_string()
    }
}

/// The head of a path as the photographer would name it: `D:` for a drive,
/// `\\server\share` for a network folder, `/` for a POSIX root.
pub fn drive_of(path: &str) -> String {
    let path = crate::spelling::plain(path).replace('/', "\\");
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return path[..2].to_string();
    }
    if let Some(rest) = path.strip_prefix("\\\\") {
        let mut parts = rest.split('\\').filter(|part| !part.is_empty());
        let server = parts.next().unwrap_or("");
        let share = parts.next().unwrap_or("");
        return if share.is_empty() {
            format!("\\\\{server}")
        } else {
            format!("\\\\{server}\\{share}")
        };
    }
    if path.starts_with('\\') {
        return "\\".to_string();
    }
    String::new()
}

/// Split a path into its head (drive, UNC server+share, or root) and the
/// folder names below it, keeping the original spelling for rebuilding.
/// A path split into its head (drive, UNC server+share, or root separator),
/// the folder names below it, and the separator the path itself uses -- a
/// POSIX path keeps `/` (rebuilding it with `\` would name a folder that
/// does not exist there).
fn split_head(path: &str) -> (String, Vec<String>, &'static str) {
    let trimmed = path.trim();
    let bytes = trimmed.as_bytes();
    let sep = if trimmed.contains('\\') || (bytes.len() >= 2 && bytes[1] == b':') {
        "\\"
    } else {
        "/"
    };
    let (head, rest): (String, String) =
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            (trimmed[..2].to_string(), trimmed[2..].to_string())
        } else if trimmed.starts_with("\\\\") || trimmed.starts_with("//") {
            let sep = &trimmed[0..1];
            let all: Vec<&str> = trimmed[2..]
                .split(['\\', '/'])
                .filter(|part| !part.is_empty())
                .collect();
            let server = all.first().copied().unwrap_or("");
            let share = all.get(1).copied().unwrap_or("");
            let head = if share.is_empty() {
                format!("{sep}{sep}{server}")
            } else {
                format!("{sep}{sep}{server}{sep}{share}")
            };
            let rest = all.iter().skip(2).copied().collect::<Vec<_>>().join(sep);
            (head, rest)
        } else if let Some(rest) = trimmed.strip_prefix('/') {
            ("/".to_string(), rest.to_string())
        } else if let Some(rest) = trimmed.strip_prefix('\\') {
            ("\\".to_string(), rest.to_string())
        } else {
            (String::new(), trimmed.to_string())
        };
    let parts: Vec<String> = rest
        .split(['\\', '/'])
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect();
    (head, parts, sep)
}

/// The deepest folder holding every one of `paths`, in the first path's own
/// spelling, or `None` when they share no folder (different drives).
pub fn common_ancestor(paths: &[String]) -> Option<String> {
    let (first, first_rest, sep) = paths.first().map(|path| split_head(path))?;
    let mut common: Vec<String> = first_rest;
    for other in &paths[1..] {
        let (head, rest, _) = split_head(other);
        if !head.eq_ignore_ascii_case(&first) {
            return None;
        }
        let mut keep = 0;
        while keep < common.len()
            && keep < rest.len()
            && common[keep].eq_ignore_ascii_case(&rest[keep])
        {
            keep += 1;
        }
        common.truncate(keep);
        if common.is_empty() {
            break;
        }
    }
    let mut out = first.clone();
    if !common.is_empty() {
        if !out.is_empty() && !out.ends_with(sep) {
            out.push_str(sep);
        }
        out.push_str(&common.join(sep));
    } else if !out.is_empty() && !out.ends_with(sep) && out.len() >= 2 {
        out.push_str(sep);
    }
    Some(out)
}

// --- app.json ----------------------------------------------------------------

/// `bridge\app.json`, rewritten at every start of the real app: where the
/// plug-in finds and launches this build. Written temp then rename, like the
/// packages. The shell calls this once on a real start -- never tests, the
/// mock or a `--dev` run into the real home: those call nothing, and a run
/// with its own home writes into its own bridge root.
pub fn write_app_json(d: &Desktop, exe: &str, app_version: &str) -> Result<PathBuf> {
    let directory = bridge_root(d);
    ensure_directory(&directory)?;
    // The plain path, as the photographer sees it: no `\\?\` verbatim prefix
    // (Windows hands `current_exe` out with one) and no quotes -- the plug-in
    // quotes it itself, spaces, `&`, brackets and non-ASCII letters included.
    let exe = exe
        .strip_prefix(r"\\?\UNC\")
        .map(|rest| format!(r"\\{rest}"))
        .or_else(|| exe.strip_prefix(r"\\?\").map(str::to_string))
        .unwrap_or_else(|| exe.to_string());
    let bytes = serde_json::to_vec(&json!({
        "format": "conrod.app",
        "version": 1,
        "exe": exe,
        "app_version": app_version,
        "bridge_version": REQUEST_VERSION,
    }))
    .map_err(err)?;
    write_package(&directory, "app", &bytes)
}

// --- albums.json -------------------------------------------------------------

/// What is known of the status file, per bridge folder.
struct LastStatus {
    /// When the albums were last LOOKED at (the throttle -- looking is the
    /// expensive part, a query over every album).
    looked: Instant,
    /// When they were last WRITTEN (the hourly keep-alive).
    written: Instant,
    /// What the last write said (the albums array): unchanged albums are not
    /// rewritten.
    said: String,
    /// A look was asked for within the throttle and left out: [`catch_up`]
    /// makes it once the throttle is over, or the last change before a quiet
    /// spell would never reach the plug-in.
    owed: bool,
}
static LAST_STATUS: Mutex<std::collections::BTreeMap<PathBuf, LastStatus>> =
    Mutex::new(std::collections::BTreeMap::new());
/// How often the albums were actually read, per bridge folder (tests prove
/// the throttle with it: polls that change nothing must not recount).
#[cfg(test)]
static STATUS_LOOKS: Mutex<std::collections::BTreeMap<PathBuf, usize>> =
    Mutex::new(std::collections::BTreeMap::new());
/// A failed status write is said once, never on every scan tick.
static STATUS_LOGGED: AtomicBool = AtomicBool::new(false);

struct AlbumRow {
    id: i64,
    label: String,
    root: String,
    stored_status: String,
    total: i64,
    done: i64,
    results_at: Option<String>,
    origin: Option<String>,
    /// How Lightroom spelled this folder when that is not how the album
    /// stores it (see [`set_spelling`]).
    spellings: Vec<String>,
}

fn album_rows(d: &Desktop) -> Result<Vec<AlbumRow>> {
    let rows = rows(
        &lock(&d.reader),
        "SELECT j.id, j.label, j.root, j.status, j.settings_json,
                (SELECT count(*) FROM images i WHERE i.job_id=j.id AND COALESCE(i.copy_of,0)=0) AS total,
                (SELECT count(*) FROM images i WHERE i.job_id=j.id AND i.status='done' AND COALESCE(i.copy_of,0)=0) AS done
           FROM jobs j ORDER BY j.id",
        [],
    )?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            let settings = row["settings_json"]
                .as_str()
                .and_then(|text| serde_json::from_str::<Map<String, Value>>(text).ok())
                .unwrap_or_default();
            let label = row["label"]
                .as_str()
                .map(str::trim)
                .filter(|label| !label.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    Path::new(row["root"].as_str().unwrap_or_default())
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                })
                .unwrap_or_default();
            Some(AlbumRow {
                id: row["id"].as_i64()?,
                label,
                root: row["root"].as_str().unwrap_or_default().to_string(),
                stored_status: row["status"].as_str().unwrap_or_default().to_string(),
                total: row["total"].as_i64().unwrap_or(0),
                done: row["done"].as_i64().unwrap_or(0),
                results_at: settings
                    .get("lightroom_results_at")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                origin: settings
                    .get("lightroom_origin")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                spellings: spellings_in(&settings),
            })
        })
        .collect())
}

/// The contract state of one album, from the same source as `scan_status`:
/// the running scan and the queue first, then the status the scan recorded.
fn contract_state(d: &Desktop, album: &AlbumRow) -> String {
    if let Ok(status) = d.scan_status(album.id) {
        match status["state"].as_str() {
            Some("running") => return "scanning".to_string(),
            Some("queued") => return "queued".to_string(),
            _ => {}
        }
    }
    match album.stored_status.as_str() {
        "indexed" => "indexed".to_string(),
        "done" | "done_errors" => "done".to_string(),
        "error" => "error".to_string(),
        _ => "stopped".to_string(),
    }
}

/// The `status\albums.json` payload the plug-in reads.
pub fn albums_payload(d: &Desktop) -> Result<Value> {
    let mut albums = Vec::new();
    // Asked once for all albums, and only of Windows' own list of connections:
    // nothing here touches a drive that sleeps.
    let letters = crate::spelling::shares();
    for album in album_rows(d)? {
        let root = crate::spelling::plain(&album.root);
        let mut entry = json!({
            "id": album.id,
            "label": album.label,
            "root": root,
            "state": contract_state(d, &album),
            "photos": album.total,
            "done": album.done,
            "results_at": album.results_at,
        });
        // The other spellings of the folder through the drive letters, for a
        // Lightroom that says `Z:\shoot` of an album kept as `\\server\share\shoot`.
        let aliases = crate::spelling::aliases_of(&root, &letters, &album.spellings);
        if !aliases.is_empty() {
            entry["aliases"] = json!(aliases);
        }
        albums.push(entry);
    }
    Ok(json!({
        "format": "conrod.lightroom.status",
        "version": 1,
        "written_at": iso_from_epoch(now()),
        "albums": albums,
    }))
}

/// Write `status\albums.json` when the albums changed. At most every 2 s
/// unless `force` (an album added or removed, a scan's end). A failure is
/// logged once and never returned: a status write must not disturb a scan.
pub fn maybe_write(d: &Desktop, force: bool) {
    let directory = status_dir(d);
    {
        let mut last = lock(&LAST_STATUS);
        if let Some(last) = last.get_mut(&directory) {
            if !force && last.looked.elapsed() < THROTTLE {
                last.owed = true;
                return;
            }
            // Looking counts from now, whether or not anything is written: a
            // status poll that finds no change must not recount every album.
            last.looked = Instant::now();
            last.owed = false;
        } else {
            last.insert(
                directory.clone(),
                LastStatus {
                    looked: Instant::now(),
                    written: Instant::now(),
                    said: String::new(),
                    owed: false,
                },
            );
        }
    }
    #[cfg(test)]
    {
        *lock(&STATUS_LOOKS).entry(directory.clone()).or_default() += 1;
    }
    let payload = match albums_payload(d) {
        Ok(payload) => payload,
        Err(e) => {
            log_status_failure(e);
            return;
        }
    };
    let albums_text = payload["albums"].to_string();
    {
        let mut last = lock(&LAST_STATUS);
        if let Some(last) = last.get_mut(&directory) {
            // Unchanged albums are rewritten at most once an hour (the
            // keep-alive above), sooner only when something changed.
            if last.said == albums_text && !force && last.written.elapsed() < KEEPALIVE {
                return;
            }
            last.written = Instant::now();
            last.said = albums_text;
        }
    }
    let bytes = match serde_json::to_vec_pretty(&payload) {
        Ok(bytes) => bytes,
        Err(e) => {
            log_status_failure(crate::err(e));
            return;
        }
    };
    if let Err(e) = ensure_directory(&directory)
        .and_then(|()| write_package(&directory, "albums", &bytes).map(|_| ()))
    {
        log_status_failure(e);
    }
}

/// The window's steady beat: make the look that the throttle left out, and the
/// hourly keep-alive of a Conrod that has nothing to do. Costs one lock when
/// neither is due.
pub fn catch_up(d: &Desktop) {
    let due = lock(&LAST_STATUS).get(&status_dir(d)).is_some_and(|last| {
        (last.owed && last.looked.elapsed() >= THROTTLE) || last.written.elapsed() >= KEEPALIVE
    });
    if due {
        maybe_write(d, false);
    }
}

fn log_status_failure(message: String) {
    if !STATUS_LOGGED.swap(true, Ordering::Relaxed) {
        eprintln!("Conrod: could not write the Lightroom albums status: {message}");
    }
}

/// An album's `lightroom_origin` / `lightroom_results_at` in its settings.
fn job_settings(d: &Desktop, job: i64) -> Map<String, Value> {
    rows(
        &lock(&d.reader),
        "SELECT settings_json FROM jobs WHERE id=?",
        [job],
    )
    .ok()
    .and_then(|mut rows| rows.pop())
    .and_then(|row| {
        row["settings_json"]
            .as_str()
            .and_then(|text| serde_json::from_str::<Map<String, Value>>(text).ok())
    })
    .unwrap_or_default()
}

const SPELLINGS_KEY: &str = "lightroom_roots";

fn spellings_in(settings: &Map<String, Value>) -> Vec<String> {
    settings
        .get(SPELLINGS_KEY)
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|spelling| spelling.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// How Lightroom spelled an album's folder when that is not how the album
/// stores it.
pub(crate) fn known_spellings(d: &Desktop, job: i64) -> Vec<String> {
    spellings_in(&job_settings(d, job))
}

/// Remember on the album how Lightroom spelled its folder (a junction, a
/// short name: the album stays under the system's name), so that the plug-in
/// is told it as one of the folder's spellings. One statement, like the
/// origin.
pub fn set_spelling(d: &Desktop, job: i64, spelling: &str) {
    let mut known = known_spellings(d, job);
    if known
        .iter()
        .any(|have| crate::spelling::same_key(have) == crate::spelling::same_key(spelling))
    {
        return;
    }
    known.push(spelling.to_string());
    set_job_setting(d, job, SPELLINGS_KEY, json!(known));
}

/// Remember on the album that it came from Lightroom (the source's name as
/// the window read it), without disturbing anything else in its settings.
pub fn set_origin(d: &Desktop, job: i64, origin: &str) {
    set_job_setting(d, job, "lightroom_origin", json!(origin.to_string()));
}

/// One SQL statement (json_set, under the writer lock): a settings change
/// the scan makes in between is never lost to a read-modify-write.
fn set_job_setting(d: &Desktop, job: i64, key: &str, value: Value) {
    let path = format!("$.{key}");
    // `json(?2)`: the serialized value parses as JSON, so a string stays a
    // string and an array stays an array (a bare text argument would be
    // stored as a quoted string).
    let _ = lock(&d.db).execute(
        "UPDATE jobs SET settings_json=json_set(COALESCE(settings_json,'{}'),?1,json(?2)) WHERE id=?3",
        params![path, value.to_string(), job],
    );
}

/// Whether this album came from Lightroom, and since when its last results
/// package was written (ISO), for the window's "ready" line.
pub fn lightroom_ready(d: &Desktop) -> Vec<Value> {
    match album_rows(d) {
        Ok(albums) => albums
            .iter()
            .filter(|album| album.origin.is_some() && album.results_at.is_some())
            .filter(|album| contract_state(d, album) == "done")
            .map(|album| {
                json!({
                    "jobId": album.id,
                    "label": album.label,
                    "resultsAt": album.results_at,
                })
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}

// --- the requests in `in\` ---------------------------------------------------

struct Request {
    kind: String,
    source_type: String,
    source_name: String,
    folders: Vec<(String, bool)>,
    photos: Vec<Value>,
    path: String,
    /// The album a `results` request names. Two albums can share one root, so
    /// the root alone does not say which one is asked for.
    job: Option<i64>,
    /// When Lightroom made the request (its marks' made-at), if it said.
    created: Option<f64>,
}

/// Whether a parsed file is a version-2 request this command consumes, as
/// against a version-1 flag package [`crate::lightroom::import`] owns.
pub(crate) fn is_request_value(value: &Value) -> bool {
    value["direction"].as_str() == Some("to-conrod") && value["kind"].is_string()
}

/// File `from` away into `dir` as `<stem>.<stamp>.<suffix>`, with the reason
/// in a `.txt` beside it when there is one (never a `.json`).
fn file_away(from: &Path, dir: &Path, suffix: &str, reason: Option<&str>) -> Result<()> {
    ensure_directory(dir)?;
    let stem = from
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("package")
        .to_string();
    let base = format!("{stem}.{}.{}", now() as i64, suffix);
    let mut target = dir.join(&base);
    let mut counter = 1;
    while target.exists() {
        counter += 1;
        target = dir.join(format!("{base}-{counter}"));
    }
    fs::rename(from, &target).map_err(|e| format!("cannot move {} ({e})", from.display()))?;
    if let Some(reason) = reason {
        let _ = fs::write(
            dir.join(format!(
                "{}.txt",
                target
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "package".into())
            )),
            format!("{reason}\n"),
        );
    }
    Ok(())
}

/// Check the photo list and clean its marks: the list itself must be sane
/// (at most the cap, every path absolute), but one bad mark -- an unknown
/// colour, a rating of 9 -- loses only that mark, never the whole request
/// and never the photo.
fn sanitize_marks(photos: &[Value]) -> std::result::Result<Vec<Value>, String> {
    if photos.len() > MAX_PHOTOS {
        return Err(format!(
            "too many photos: {} (at most {MAX_PHOTOS})",
            photos.len()
        ));
    }
    let mut clean = Vec::with_capacity(photos.len());
    for photo in photos {
        let path = photo["path"].as_str().unwrap_or_default();
        if !is_absolute(path) {
            return Err(format!("a photo path is not absolute: {path:?}"));
        }
        let bad = |key: &str, ok: fn(&Value) -> bool, photo: &Value| {
            photo
                .get(key)
                .filter(|value| !value.is_null())
                .is_some_and(|value| !ok(value))
        };
        let mut entry = photo.clone();
        if let Some(object) = entry.as_object_mut() {
            if bad(
                "rating",
                |v| v.as_i64().is_some_and(|n| (0..=5).contains(&n)),
                photo,
            ) {
                object.insert("rating".into(), Value::Null);
            }
            if bad(
                "pick",
                |v| v.as_i64().is_some_and(|n| (-1..=1).contains(&n)),
                photo,
            ) {
                object.insert("pick".into(), Value::Null);
            }
            if bad(
                "label",
                |v| {
                    v.as_str()
                        .is_some_and(|s| COLORS.contains(&s.to_ascii_lowercase().as_str()))
                },
                photo,
            ) {
                object.insert("label".into(), Value::Null);
            }
        }
        clean.push(entry);
    }
    Ok(clean)
}

fn parse_request(value: &Value) -> std::result::Result<Request, String> {
    if value.as_object().is_none() {
        return Err("the request is not a JSON object".into());
    }
    if value["format"].as_str() != Some(crate::lightroom::FORMAT) {
        return Err("unknown format".into());
    }
    match value["version"].as_i64() {
        Some(REQUEST_VERSION) => {}
        Some(version) => return Err(format!("request version {version} is not supported")),
        None => return Err("request version is missing".into()),
    }
    if value["direction"].as_str() != Some("to-conrod") {
        return Err("the request is not addressed to Conrod".into());
    }
    let kind = value["kind"]
        .as_str()
        .ok_or_else(|| "the request kind is missing".to_string())?
        .to_string();
    match kind.as_str() {
        "import" => {
            let source_type = value["source"]["type"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            if !matches!(source_type.as_str(), "folder" | "collection" | "selection") {
                return Err(format!("unknown source type {source_type:?}"));
            }
            let source_name = value["source"]["name"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let Some(folders) = value["folders"].as_array() else {
                return Err("the request folders are missing".into());
            };
            if folders.is_empty() {
                return Err("the request names no folder".into());
            }
            if source_type == "folder" && folders.len() != 1 {
                return Err("a folder request names exactly one folder".into());
            }
            let mut parsed_folders = Vec::new();
            for folder in folders {
                let path = folder["path"].as_str().unwrap_or_default();
                if !is_absolute(path) {
                    return Err(format!("a folder path is not absolute: {path:?}"));
                }
                let recursive = folder["recursive"].as_bool().unwrap_or(true);
                parsed_folders.push((path.to_string(), recursive));
            }
            let photos = value["photos"].as_array().cloned().unwrap_or_default();
            if source_type != "folder" && photos.is_empty() {
                return Err("the request names no photos to cull".into());
            }
            let photos = sanitize_marks(&photos)?;
            Ok(Request {
                kind,
                source_type,
                source_name,
                folders: parsed_folders,
                photos,
                path: String::new(),
                job: None,
                created: value["created_at"].as_str().and_then(epoch_from_iso),
            })
        }
        "open" | "results" => {
            let path = value["path"].as_str().unwrap_or_default();
            if !is_absolute(path) {
                return Err(format!("the request path is not absolute: {path:?}"));
            }
            let job = value["job_id"].as_i64().filter(|_| kind == "results");
            Ok(Request {
                kind,
                source_type: String::new(),
                source_name: String::new(),
                folders: Vec::new(),
                photos: Vec::new(),
                path: path.to_string(),
                job,
                created: value["created_at"].as_str().and_then(epoch_from_iso),
            })
        }
        other => Err(format!("unknown request kind {other:?}")),
    }
}

/// An album a request's folder or photo belongs to.
struct Holding {
    album: AlbumRow,
    /// The folder is the album's root itself, not somewhere below it.
    exact: bool,
    /// How Lightroom spells the album's root when the album keeps it another
    /// way (`Z:\shoot` for `\\server\share\shoot`).
    sent_root: Option<String>,
}

/// The albums whose root `path` is, or lies below: as the request writes it
/// first, and only when none holds it, by the other spellings the drive
/// letters allow. The letters are Windows' own list of connections, asked
/// once: no drive is touched.
fn holding(d: &Desktop, path: &str) -> Vec<Holding> {
    let Ok(albums) = album_rows(d) else {
        return Vec::new();
    };
    let within = |key: &str, root: &str| {
        let root = folder_key(root);
        (
            key == root,
            key == root || key.starts_with(&format!("{root}\\")),
        )
    };
    let key = folder_key(path);
    // The album's own root, or a spelling Lightroom gave it.
    let direct = |album: &AlbumRow| {
        let (exact, inside) = within(&key, &album.root);
        if inside {
            return Some((exact, None));
        }
        album.spellings.iter().find_map(|spelling| {
            let (exact, inside) = within(&key, spelling);
            inside.then(|| (exact, Some(spelling.clone())))
        })
    };
    if albums.iter().any(|album| direct(album).is_some()) {
        return albums
            .into_iter()
            .filter_map(|album| {
                let (exact, sent_root) = direct(&album)?;
                Some(Holding {
                    album,
                    exact,
                    sent_root,
                })
            })
            .collect();
    }
    let others = crate::spelling::spellings(path, &crate::spelling::shares());
    albums
        .into_iter()
        .filter_map(|album| {
            let (exact, sent_root) = others.iter().find_map(|other| {
                let (exact, inside) = within(&folder_key(other), &album.root);
                inside.then(|| (exact, crate::spelling::sent_root(path, other, &album.root)))
            })?;
            Some(Holding {
                album,
                exact,
                sent_root,
            })
        })
        .collect()
}

/// The album (if any) whose root is `root`, by normalised folder equality.
fn album_for_root(d: &Desktop, root: &str) -> Option<Holding> {
    holding(d, root).into_iter().find(|hit| hit.exact)
}

/// `path` as the album stores it, given a request that spelled the album's
/// root `sent_root`.
fn as_stored(path: &str, hit: &Holding) -> String {
    hit.sent_root
        .as_deref()
        .and_then(|sent| crate::spelling::swap_root(path, sent, &hit.album.root))
        .unwrap_or_else(|| path.to_string())
}

/// A stored path as the request spells it.
fn as_sent(path: &str, hit: &Holding) -> String {
    hit.sent_root
        .as_deref()
        .and_then(|sent| crate::spelling::swap_root(path, &hit.album.root, sent))
        .unwrap_or_else(|| path.to_string())
}

/// The request's named photos, as absolute paths (the keep list).
fn named_paths(request: &Request) -> Vec<String> {
    request
        .photos
        .iter()
        .filter_map(|photo| photo["path"].as_str().map(str::to_string))
        .collect()
}

/// The distinct drives (or shares) the named folders sit on, in order.
fn drives_of(folders: &[(String, bool)]) -> Vec<String> {
    let mut drives: Vec<String> = Vec::new();
    for (path, _) in folders {
        let drive = drive_of(path);
        if !drives.contains(&drive) {
            drives.push(drive);
        }
    }
    drives
}

fn import_reply(d: &Desktop, request: &Request) -> (Value, Option<Holding>) {
    let folder_paths: Vec<String> = request
        .folders
        .iter()
        .map(|(path, _)| path.clone())
        .collect();
    let is_folder = request.source_type == "folder";
    // Photos on more than one drive cannot be one album: say so and do not
    // start half of it (the window shows the sentence and stops).
    let drives = drives_of(&request.folders);
    let root = common_ancestor(&folder_paths);
    if root.is_none() && drives.len() > 1 {
        return (
            json!({
                "kind": "import",
                "error": "drives",
                "drives": drives,
                "source": { "type": request.source_type, "name": request.source_name },
                "folders": request.folders.iter().map(|(path, recursive)| json!({
                    "path": path, "recursive": recursive,
                    "exists": Path::new(path).is_dir(), "photos": 0,
                })).collect::<Vec<_>>(),
                "photoCount": named_paths(request).len(),
                "onlyPhotos": [],
                "missingPhotos": 0,
                "marks": 0,
                "missing": [],
                "album": null,
            }),
            None,
        );
    }
    let root = root.unwrap_or_else(|| folder_paths[0].clone());
    let named = named_paths(request);
    // Which named photos are not there: said as a count, never silently
    // imported around (they simply are not in the keep list's reach).
    let missing_photos = if is_folder {
        0
    } else {
        named
            .iter()
            .filter(|path| !Path::new(path).is_file())
            .count()
    };
    let mut folders = Vec::new();
    let mut missing = Vec::new();
    let mut folder_photo_count = 0usize;
    // Each folder is listed once: the count and the fresh count share it
    // (a network drive is not walked twice for one request).
    let mut discovered: Vec<Vec<PathBuf>> = Vec::new();
    for (path, recursive) in &request.folders {
        let exists = Path::new(path).is_dir();
        let here: Vec<PathBuf> = if exists && is_folder {
            crate::discover_files(Path::new(path), *recursive).paths
        } else {
            Vec::new()
        };
        let count = if !exists {
            0
        } else if is_folder {
            here.len()
        } else {
            // Named photos under this folder that are there.
            let key = folder_key(path);
            named
                .iter()
                .filter(|named_path| {
                    let parent = named_path
                        .rsplit_once(['\\', '/'])
                        .map_or(named_path.as_str(), |(head, _)| head);
                    (folder_key(parent) == key
                        || folder_key(parent).starts_with(&format!("{key}\\")))
                        && Path::new(named_path).is_file()
                })
                .count()
        };
        folder_photo_count += count;
        discovered.push(here);
        if !exists {
            missing.push(json!({ "path": path, "drive": drive_of(path) }));
        }
        folders.push(json!({
            "path": path,
            "recursive": recursive,
            "exists": exists,
            "photos": count,
        }));
    }
    let recursive = if is_folder {
        request.folders[0].1
    } else {
        true
    };
    let photo_count = if is_folder {
        folder_photo_count
    } else {
        named.len()
    };
    // An album the folder already is, with how many of ITS photos are new:
    // for a collection or selection only the sent photos can be new.
    let hit = album_for_root(d, &root);
    let album = hit.as_ref().map(|hit| {
        let album = &hit.album;
        // What the album holds, spelled as Lightroom spells it: a photo that
        // is in the album under its other spelling is not new.
        let known: HashSet<String> = rows(
            &lock(&d.reader),
            "SELECT path FROM images WHERE job_id=? AND COALESCE(copy_of,0)=0",
            [album.id],
        )
        .unwrap_or_default()
        .iter()
        .filter_map(|row| {
            row["path"]
                .as_str()
                .map(|path| normalize_path(&as_sent(path, hit)))
        })
        .collect();
        let fresh = if is_folder {
            discovered
                .iter()
                .map(|paths| {
                    paths
                        .iter()
                        .filter(|found| !known.contains(&normalize_path(&found.to_string_lossy())))
                        .count()
                })
                .sum::<usize>() as i64
        } else {
            named
                .iter()
                .filter(|path| Path::new(path).is_file() && !known.contains(&normalize_path(path)))
                .count() as i64
        };
        json!({
            "jobId": album.id,
            "label": album.label,
            "fresh": fresh,
            "state": contract_state(d, album),
        })
    });
    let marks = request
        .photos
        .iter()
        .filter(|photo| {
            ["rating", "pick", "label"]
                .iter()
                .any(|key| photo.get(*key).is_some_and(|value| !value.is_null()))
        })
        .count();
    let reply = json!({
        "kind": "import",
        "source": { "type": request.source_type, "name": request.source_name },
        "folders": folders,
        "root": root,
        "recursive": recursive,
        "onlyPhotos": if is_folder { Vec::new() } else { named },
        "photoCount": photo_count,
        "missingPhotos": missing_photos,
        "marks": marks,
        "missing": missing,
        "album": album,
    });
    (reply, hit)
}

/// Marks waiting for the album of `root` to exist: `<root>\lightroom-pending-marks.json`
/// in Conrod's own home (not the bridge, which the plug-in reads by name).
fn pending_path(d: &Desktop) -> PathBuf {
    d.root.join("lightroom-pending-marks.json")
}

/// How long waiting marks are kept before they are dropped.
const PENDING_MAX_AGE_S: f64 = 30.0 * 86_400.0;

fn pending_marks(d: &Desktop) -> Vec<Value> {
    let cutoff = now() - PENDING_MAX_AGE_S;
    fs::read_to_string(pending_path(d))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|entry| {
            // Entries without a stamp (written before stamps) count as fresh.
            entry["at"].as_f64().is_none_or(|at| at >= cutoff)
        })
        .collect()
}

/// Temp then rename, like the bridge packages: a crash never leaves half a
/// file for the next start to forget silently.
fn save_pending_marks(d: &Desktop, entries: &[Value]) {
    let target = pending_path(d);
    let temporary = target.with_extension("json.tmp");
    if let Ok(bytes) = serde_json::to_vec(entries) {
        if fs::write(&temporary, bytes).is_ok() {
            let _ = fs::rename(&temporary, &target);
        }
    }
}

/// Put one import request's marks aside, or into the album when its frames
/// are already there. `made_at` is when Lightroom made them: a mark the
/// photographer landed by hand since then wins.
fn stash_or_apply_marks(
    d: &Desktop,
    root: &str,
    photos: &[Value],
    made_at: Option<f64>,
    hit: Option<&Holding>,
) {
    if photos.is_empty() {
        return;
    }
    if let Some(hit) = hit {
        // The photos as the album stores them.
        let stored: Vec<Value> = photos
            .iter()
            .map(|photo| {
                let mut photo = photo.clone();
                if let Some(path) = photo["path"].as_str().map(|path| as_stored(path, hit)) {
                    photo["path"] = json!(path);
                }
                photo
            })
            .collect();
        let _ = crate::lightroom::apply_marks(d, hit.album.id, &stored, made_at);
        return;
    }
    let mut entries = pending_marks(d);
    entries
        .retain(|entry| folder_key(entry["root"].as_str().unwrap_or_default()) != folder_key(root));
    entries.push(json!({ "root": root, "photos": photos, "at": made_at.unwrap_or_else(now) }));
    save_pending_marks(d, &entries);
}

/// Apply the marks waiting for `job`'s root, if any. Called at a scan's end.
fn apply_pending_marks(d: &Desktop, job: i64) {
    let Some(album) = album_rows(d)
        .ok()
        .and_then(|albums| albums.into_iter().find(|album| album.id == job))
    else {
        return;
    };
    let key = folder_key(&album.root);
    let entries = pending_marks(d);
    let mut kept = Vec::new();
    for entry in &entries {
        if folder_key(entry["root"].as_str().unwrap_or_default()) == key {
            if let Some(photos) = entry["photos"].as_array() {
                let _ = crate::lightroom::apply_marks(d, job, photos, entry["at"].as_f64());
            }
        } else {
            kept.push(entry.clone());
        }
    }
    if kept.len() != entries.len() {
        save_pending_marks(d, &kept);
    }
}

/// Resolve an `open` request: the album holding the photo (or the folder),
/// and the photo's frame when it is known.
fn open_reply(d: &Desktop, path: &str) -> Value {
    let images = rows(
        &lock(&d.reader),
        "SELECT id,job_id,path FROM images WHERE COALESCE(copy_of,0)=0",
        [],
    )
    .unwrap_or_default();
    let find = |key: &str, job: Option<i64>| -> Option<(i64, i64)> {
        images.iter().find_map(|image| {
            let image_path = image["path"].as_str().unwrap_or_default();
            (normalize_path(image_path) == key
                && job.is_none_or(|job| image["job_id"].as_i64() == Some(job)))
            .then(|| (image["job_id"].as_i64(), image["id"].as_i64()))
            .and_then(|(job, id)| Some((job?, id?)))
        })
    };
    let mut found = find(&normalize_path(path), None);
    // Asked of the albums once: the folder as an album's root, or the photo
    // below an album that keeps its root under another spelling.
    let hits = if found.is_some() {
        Vec::new()
    } else {
        holding(d, path)
    };
    if found.is_none() {
        found = hits.iter().find_map(|hit| {
            let stored = normalize_path(&as_stored(path, hit));
            find(&stored, Some(hit.album.id))
        });
    }
    if let Some((job, image)) = found {
        return json!({
            "kind": "open", "path": path, "jobId": job, "imageId": image, "known": true,
        });
    }
    match hits.iter().find(|hit| hit.exact) {
        Some(hit) => json!({
            "kind": "open", "path": path, "jobId": hit.album.id, "imageId": null, "known": true,
        }),
        None => {
            // The folder holding it, for the window's offer to import it.
            let folder = path
                .trim_end_matches(['\\', '/'])
                .rsplit_once(['\\', '/'])
                .map_or(path, |(head, _)| head);
            json!({
                "kind": "open", "path": path, "known": false, "folder": folder,
            })
        }
    }
}

/// The finished album among the hits, longest root first. `None` when no
/// album holds the path or its scan has not finished -- the albums status
/// already says which, so the plug-in needs no second answer.
fn finished_among(d: &Desktop, mut hits: Vec<Holding>) -> Option<Holding> {
    hits.sort_by_key(|hit| std::cmp::Reverse(hit.album.root.len()));
    hits.into_iter()
        .find(|hit| contract_state(d, &hit.album) == "done")
}

/// The album a request names by its number, if there still is one. A number
/// that no album has any more (deleted) is no number: the root decides.
fn named_album(d: &Desktop, job: Option<i64>) -> Option<Holding> {
    let job = job?;
    let album = album_rows(d)
        .ok()?
        .into_iter()
        .find(|album| album.id == job)?;
    Some(Holding {
        album,
        exact: true,
        sent_root: None,
    })
}

fn results_reply(d: &Desktop, path: &str, job: Option<i64>) -> Value {
    let hits = match named_album(d, job) {
        Some(hit) => vec![hit],
        None => holding(d, path),
    };
    // Known but not finished still owes the plug-in a state; unknown owes it
    // nothing but the name it asked for.
    let known = !hits.is_empty();
    let Some(hit) = finished_among(d, hits) else {
        return json!({
            "kind": "results", "path": path, "ok": false, "known": known,
        });
    };
    let album = hit.album;
    match crate::lightroom::export(d, album.id) {
        Ok(written) => {
            set_job_setting(
                d,
                album.id,
                "lightroom_results_at",
                json!(iso_from_epoch(now())),
            );
            maybe_write(d, true);
            json!({
                "kind": "results",
                "path": path,
                "ok": true,
                "known": true,
                "jobId": album.id,
                "package": written["package"],
                "photos": written["photos"],
            })
        }
        Err(_) => json!({
            "kind": "results", "path": path, "ok": false, "known": true,
        }),
    }
}

/// Where a taken request waits for the window's answer, inside `in\` where
/// the plug-in never looks (it lists `*.json` file names at the top level).
const TAKEN: &str = ".taken";

fn taken_dir(d: &Desktop) -> PathBuf {
    folder(d, "in").join(TAKEN)
}

fn reply_cache(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("request");
    path.with_file_name(format!("{stem}.reply.json"))
}

fn json_files(dir: &Path) -> Vec<(PathBuf, f64)> {
    let mut files: Vec<(PathBuf, f64)> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| {
                    let path = entry.path();
                    let name = path.file_name()?.to_string_lossy().into_owned();
                    let is_json = path
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
                        && !name.to_ascii_lowercase().ends_with(".reply.json");
                    (is_json && path.is_file()).then(|| {
                        let at = modified_epoch(&path).unwrap_or(f64::MAX);
                        (path, at)
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort_by(|a, b| {
        a.1.partial_cmp(&b.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });
    files
}

/// Consume the waiting requests, oldest first, and say what each asks for,
/// plus the albums from Lightroom whose results are ready.
///
/// A valid request is taken into `in\.taken\` and stays there until the
/// window confirms it has acted (`lightroom_requests_ack` then files it in
/// `done\`): closing Conrod in between -- or leaving its question open --
/// loses nothing, the next start presents it again. The reply is cached
/// beside the taken file, so its side effects (marks, a results package)
/// happen once, when it is first taken. Requests are validated (bad ones go
/// to `failed\` with a reason, stale ones are filed away unopened);
/// version-1 packages and anything else in `in\` are left alone.
pub fn consume(d: &Desktop) -> Result<Value> {
    let source = folder(d, "in");
    let taken = taken_dir(d);
    let done = folder(d, "done");
    let failed = folder(d, "failed");
    for directory in [&source, &taken, &done, &failed, &status_dir(d)] {
        ensure_directory(directory)?;
    }
    let canonical_in = fs::canonicalize(&source).map_err(err)?;
    // Taken (unconfirmed) requests first, then the freshly arrived ones.
    let mut pending: Vec<(PathBuf, bool)> = json_files(&taken)
        .into_iter()
        .map(|(path, _)| (path, true))
        .collect();
    pending.extend(
        json_files(&source)
            .into_iter()
            .map(|(path, _)| (path, false)),
    );

    let mut requests = Vec::new();
    for (path, was_taken) in pending {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        // The age check comes first, taken requests too: one that stayed
        // unanswered past a day is filed away, never presented again.
        if was_taken {
            let stale = fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .filter(is_request_value)
                .and_then(|value| {
                    value["created_at"]
                        .as_str()
                        .and_then(epoch_from_iso)
                        .or_else(|| modified_epoch(&path))
                })
                .is_some_and(|at| now() - at > MAX_AGE_S);
            if stale {
                let _ = file_away(&path, &done, "done", None);
                let _ = fs::remove_file(reply_cache(&path));
                continue;
            }
        }
        // A reply cached at take time: present it again, side effects done.
        if was_taken {
            if let Ok(cached) = fs::read_to_string(reply_cache(&path)) {
                if let Ok(mut reply) = serde_json::from_str::<Value>(&cached) {
                    if let Some(object) = reply.as_object_mut() {
                        object.insert("file".into(), json!(name));
                    }
                    requests.push(reply);
                    continue;
                }
            }
        }
        // No symlink escape from `in\`: a linked file outside it is refused
        // sight unseen, whatever it contains.
        if path.is_symlink() {
            let outside = fs::canonicalize(&path)
                .map(|target| !target.starts_with(&canonical_in))
                .unwrap_or(true);
            if outside {
                let _ = file_away(
                    &path,
                    &failed,
                    "failed",
                    Some("the request file points outside the bridge folder"),
                );
                continue;
            }
        }
        let size = fs::metadata(&path)
            .map(|meta| meta.len())
            .unwrap_or(u64::MAX);
        if size > MAX_BYTES {
            let _ = file_away(&path, &failed, "failed", Some("the request is too large"));
            continue;
        }
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(_) => continue,
        };
        let value: Value = match serde_json::from_str(&text) {
            Ok(value) => value,
            Err(_) => {
                let _ = file_away(&path, &failed, "failed", Some("the request is not JSON"));
                continue;
            }
        };
        if !is_request_value(&value) {
            continue; // a version-1 package, or not ours to read
        }
        let created = value["created_at"]
            .as_str()
            .and_then(epoch_from_iso)
            .or_else(|| modified_epoch(&path));
        if created.is_some_and(|at| now() - at > MAX_AGE_S) {
            let _ = file_away(&path, &done, "done", None);
            let _ = fs::remove_file(reply_cache(&path));
            continue;
        }
        let request = match parse_request(&value) {
            Ok(request) => request,
            Err(reason) => {
                let _ = file_away(&path, &failed, "failed", Some(&reason));
                continue;
            }
        };
        // Take it before acting on it, and cache the answer beside it. If
        // the take fails, leave the request where it is for the next look:
        // acting on it here would repeat its side effects every poll and
        // drop a reply file into `in\`.
        let taken_path = if was_taken {
            path.clone()
        } else {
            let target = taken.join(&name);
            match fs::rename(&path, &target) {
                Ok(()) => target,
                Err(_) => continue,
            }
        };
        let mut reply = match request.kind.as_str() {
            "import" => {
                let (reply, hit) = import_reply(d, &request);
                if let Some(root) = reply["root"].as_str() {
                    stash_or_apply_marks(d, root, &request.photos, request.created, hit.as_ref());
                }
                reply
            }
            "open" => open_reply(d, &request.path),
            _ => results_reply(d, &request.path, request.job),
        };
        if let Some(object) = reply.as_object_mut() {
            object.insert("file".into(), json!(name));
        }
        if let Ok(bytes) = serde_json::to_vec(&reply) {
            let _ = fs::write(reply_cache(&taken_path), bytes);
        }
        requests.push(reply);
    }
    Ok(json!({
        "requests": requests,
        "ready": lightroom_ready(d),
    }))
}

/// The window confirms it acted on these taken requests: file them in
/// `done\` (and drop their cached replies). Names are plain file names.
pub fn ack(d: &Desktop, files: &[String]) -> Result<Value> {
    let taken = taken_dir(d);
    let done = folder(d, "done");
    ensure_directory(&taken)?;
    ensure_directory(&done)?;
    let mut acked = 0;
    for name in files {
        if name.is_empty()
            || name.contains(['/', '\\'])
            || name.to_ascii_lowercase().ends_with(".reply.json")
            || !name.to_ascii_lowercase().ends_with(".json")
        {
            continue;
        }
        let path = taken.join(name);
        if path.is_file() && file_away(&path, &done, "done", None).is_ok() {
            acked += 1;
            let _ = fs::remove_file(reply_cache(&path));
        }
    }
    Ok(json!({ "acked": acked }))
}

/// Whether the album was made for a request of Lightroom's plug-in.
pub(crate) fn came_from_lightroom(d: &Desktop, job: i64) -> bool {
    job_settings(d, job).contains_key("lightroom_origin")
}

/// A scan just ended for `job`. The albums status is always written once;
/// an album that came from Lightroom gets its waiting marks applied and its
/// results package written, when it finished.
pub fn scan_finished(d: &Desktop, job: i64, outcome: &str) {
    if (outcome == "done" || outcome == "done_errors") && came_from_lightroom(d, job) {
        apply_pending_marks(d, job);
        if let Ok(written) = crate::lightroom::export(d, job) {
            let _ = written;
            set_job_setting(d, job, "lightroom_results_at", json!(iso_from_epoch(now())));
        }
    }
    maybe_write(d, true);
}

// --- tests -------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::Lib;
    use rusqlite::params;

    fn put_request(lib: &Lib, name: &str, value: Value) -> PathBuf {
        let directory = lib.root.join("bridge/in");
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join(format!("{name}.json"));
        fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        path
    }

    fn import_request(photos: Value, folder: &str) -> Value {
        json!({
            "format": "conrod.lightroom.bridge",
            "version": 2,
            "direction": "to-conrod",
            "kind": "import",
            "created_at": iso_from_epoch(now()),
            "producer": {"app": "conrod-bridge", "version": "1.0.0"},
            "source": {"type": "folder", "name": "Bathurst Friday"},
            "folders": [{"path": folder, "recursive": true}],
            "photos": photos,
        })
    }

    #[test]
    fn windows_paths_match_on_any_system() {
        assert!(is_absolute("C:\\Photos\\a.CR3"));
        assert!(is_absolute("c:/photos"));
        assert!(is_absolute("\\\\server\\share\\photos"));
        assert!(is_absolute("/photos"));
        assert!(!is_absolute("Photos\\a.CR3"));
        assert!(!is_absolute(""));
        assert_eq!(folder_key("C:\\Photos\\Bathurst\\"), "c:\\photos\\bathurst");
        assert_eq!(folder_key("c:/photos/bathurst"), "c:\\photos\\bathurst");
        assert_eq!(folder_key("C:\\"), "c:\\");
        assert_eq!(drive_of("D:\\Photos"), "D:");
        assert_eq!(drive_of("\\\\server\\share\\Photos"), "\\\\server\\share");
        assert_eq!(
            common_ancestor(&[
                "C:\\Photos\\Bathurst\\Friday".into(),
                "C:\\Photos\\Bathurst\\Saturday".into(),
            ])
            .as_deref(),
            Some("C:\\Photos\\Bathurst")
        );
        assert_eq!(common_ancestor(&["C:\\A".into(), "D:\\B".into()]), None);
        assert_eq!(
            common_ancestor(&["\\\\srv\\share\\A\\B".into(), "\\\\srv\\share\\A\\C".into()])
                .as_deref(),
            Some("\\\\srv\\share\\A")
        );
        // Non-ASCII folder names survive, case included.
        assert_eq!(
            common_ancestor(&[
                "C:\\Photos\\Übersee\\Tag 1".into(),
                "C:\\Photos\\Übersee\\Tag 2".into(),
            ])
            .as_deref(),
            Some("C:\\Photos\\Übersee")
        );
        // A POSIX path keeps its `/`: rebuilt with `\` it names nothing.
        assert_eq!(
            common_ancestor(&["/tmp/shots/2026/a".into(), "/tmp/shots/2026/b".into(),]).as_deref(),
            Some("/tmp/shots/2026")
        );
        assert_eq!(
            common_ancestor(&["/tmp/shots/many".into()]).as_deref(),
            Some("/tmp/shots/many")
        );
    }

    #[test]
    fn app_json_is_written_temp_then_rename() {
        let lib = Lib::new("lr-app-json");
        let path = write_app_json(lib.d(), "C:\\Conrod\\conrod.exe", "2.0.0-beta.4").unwrap();
        assert_eq!(path, lib.root.join("bridge/app.json"));
        let value: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["format"], "conrod.app");
        assert_eq!(value["version"], 1);
        assert_eq!(value["exe"], "C:\\Conrod\\conrod.exe");
        assert_eq!(value["bridge_version"], 2);
        assert!(!lib.root.join("bridge/app.json.tmp").exists());
    }

    #[test]
    fn an_import_request_is_consumed_and_filled_in() {
        let lib = Lib::new("lr-import");
        let shoot = lib.root.join("shoot");
        fs::create_dir_all(shoot.join("sub")).unwrap();
        for name in ["a.CR3", "b.CR3"] {
            fs::write(shoot.join(name), b"").unwrap();
        }
        fs::write(shoot.join("sub/c.CR3"), b"").unwrap();
        let folder = shoot.to_string_lossy().into_owned();
        put_request(
            &lib,
            "req-import",
            import_request(
                json!([{"path": format!("{folder}/a.CR3"), "rating": 4, "pick": 1, "label": "green"}]),
                &folder,
            ),
        );
        let out = lib.run("lightroom_requests", json!({})).unwrap();
        let requests = out["requests"].as_array().unwrap();
        assert_eq!(requests.len(), 1);
        let request = &requests[0];
        assert_eq!(request["kind"], "import");
        assert_eq!(request["file"], "req-import.json");
        assert_eq!(request["source"]["name"], "Bathurst Friday");
        assert_eq!(request["photoCount"], 3);
        assert_eq!(request["marks"], 1);
        assert_eq!(request["missing"], json!([]));
        assert_eq!(
            request["onlyPhotos"],
            json!([]),
            "a folder keeps no keep list"
        );
        // Taken, not yet filed: the window has not confirmed it acted. The
        // next poll presents it again, byte-identical in effect.
        assert!(!lib.root.join("bridge/in/req-import.json").exists());
        assert!(lib.root.join("bridge/in/.taken/req-import.json").exists());
        assert_eq!(
            fs::read_dir(lib.root.join("bridge/done")).unwrap().count(),
            0
        );
        let again = lib.run("lightroom_requests", json!({})).unwrap();
        assert_eq!(again["requests"][0]["file"], "req-import.json");
        // The window confirms it acted: filed away, and never presented again.
        let acked = lib
            .run(
                "lightroom_requests_ack",
                json!({ "files": ["req-import.json"] }),
            )
            .unwrap();
        assert_eq!(acked["acked"], 1);
        assert_eq!(
            fs::read_dir(lib.root.join("bridge/done")).unwrap().count(),
            1
        );
        let gone = lib.run("lightroom_requests", json!({})).unwrap();
        assert_eq!(gone["requests"], json!([]));
    }

    #[test]
    fn a_collection_request_carries_exactly_its_photos() {
        let lib = Lib::new("lr-collection");
        let shoot = lib.root.join("shoot");
        fs::create_dir_all(shoot.join("raw")).unwrap();
        fs::create_dir_all(shoot.join("exports")).unwrap();
        for rel in ["raw/keep.CR3", "raw/skip.CR3", "exports/skip2.CR3"] {
            fs::write(shoot.join(rel), b"").unwrap();
        }
        let folder = shoot.to_string_lossy().into_owned();
        let mut value = import_request(
            json!([{"path": format!("{folder}/raw/keep.CR3"), "rating": 5, "pick": 1, "label": null}]),
            &folder,
        );
        value["source"] = json!({"type": "collection", "name": "Friday picks"});
        put_request(&lib, "req-coll", value);
        let out = lib.run("lightroom_requests", json!({})).unwrap();
        let request = &out["requests"][0];
        assert_eq!(request["photoCount"], 1);
        assert_eq!(
            request["onlyPhotos"],
            json!([format!("{folder}/raw/keep.CR3")]),
            "the keep list is exactly the sent photos, never a complement"
        );
    }

    /// The review's serious fault, as a test: a collection from A and C must
    /// never import B (or the ancestor's own photos), however the scan is
    /// started again later.
    #[test]
    fn a_collection_from_two_folders_imports_nothing_unsent() {
        let lib = Lib::new("lr-collection-keep-list");
        let root = lib.root.join("2026");
        for rel in ["a/1.CR3", "b/2.CR3", "c/3.CR3", "top.CR3", "c/gone.CR3"] {
            let path = root.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
        }
        for rel in ["a/1.CR3", "b/2.CR3", "c/3.CR3", "top.CR3"] {
            fs::write(root.join(rel), b"").unwrap();
        }
        // As the plug-in writes them: the system's own separators.
        let sent: Vec<String> = [["a", "1.CR3"], ["c", "3.CR3"], ["c", "gone.CR3"]]
            .iter()
            .map(|[dir, name]| root.join(dir).join(name).to_string_lossy().into_owned())
            .collect();
        let scan = |only: Vec<String>| {
            lib.run(
                "scan",
                json!({
                    "root": root, "stage": "index",
                    "onlyPhotos": only, "lightroomOrigin": "2026 picks",
                }),
            )
            .unwrap()
        };
        let first = scan(sent.clone());
        let job = first["jobId"].as_i64().unwrap();
        assert_eq!(first["added"], 2, "only the sent, present photos");
        assert_eq!(first["missingPhotos"], 1, "the gone one is counted");
        let paths: Vec<String> = lib.run("review", json!({ "jobId": job })).unwrap()["frames"]
            .as_array()
            .unwrap()
            .iter()
            .map(|frame| frame["path"].as_str().unwrap().to_string())
            .collect();
        // By file, not by text: a temporary folder given by its short name is
        // stored under its long one.
        let files: Vec<_> = sent
            .iter()
            .filter_map(|path| dunce::canonicalize(path).ok())
            .collect();
        assert!(
            paths
                .iter()
                .all(|path| files.contains(&dunce::canonicalize(path).unwrap())),
            "nothing unsent was imported: {paths:?}"
        );
        // The keep list counts for THAT request only: a plain import of the
        // whole folder afterwards offers and adds the rest.
        let again = scan(Vec::new());
        assert_eq!(again["jobId"], job);
        assert_eq!(again["added"], 2, "B and top.CR3 come in on a plain import");
    }

    /// The stored-list fault, as a test: a full album, then a collection
    /// from it, then new files in the folder, then a plain import must
    /// bring the new files in -- the collection's list must not stick.
    #[test]
    fn a_collection_does_not_shrink_a_full_album_forever() {
        let lib = Lib::new("lr-collection-not-sticky");
        let shoot = lib.root.join("shoot");
        fs::create_dir_all(&shoot).unwrap();
        for name in ["a.jpg", "b.jpg", "c.jpg"] {
            fs::write(shoot.join(name), b"").unwrap();
        }
        let plain = |only: Vec<String>| {
            lib.run(
                "scan",
                json!({ "root": shoot, "stage": "index", "onlyPhotos": only }),
            )
            .unwrap()
        };
        let full = plain(Vec::new());
        assert_eq!(full["added"], 3);
        let job = full["jobId"].as_i64().unwrap();
        // A collection of one photo from this album.
        let one = vec![format!("{}/a.jpg", shoot.to_string_lossy())];
        let coll = plain(one);
        assert_eq!(coll["jobId"], job);
        // New files land in the folder; a plain import must find them.
        fs::write(shoot.join("d.jpg"), b"").unwrap();
        let again = plain(Vec::new());
        assert_eq!(again["added"], 1, "the new file comes in: {again}");
    }

    /// Resume keeps to the sent photos without any stored list: it reads the
    /// album's own unfinished frames and never lists the folder again, after
    /// a stop and after waiting in the queue. No scan is started here: the
    /// detector is one per card, and tests run side by side.
    #[test]
    fn a_resumed_collection_scan_takes_only_the_sent_photos() {
        let lib = Lib::new("lr-resume-keeps-list");
        let shoot = lib.root.join("shoot");
        fs::create_dir_all(&shoot).unwrap();
        for name in ["a.jpg", "b.jpg"] {
            fs::write(shoot.join(name), b"").unwrap();
        }
        let sent = vec![shoot.join("a.jpg").to_string_lossy().into_owned()];
        let first = lib
            .run(
                "scan",
                json!({ "root": shoot, "stage": "index", "onlyPhotos": sent }),
            )
            .unwrap();
        let job = first["jobId"].as_i64().unwrap();
        assert_eq!(first["added"], 1);
        fs::write(shoot.join("c.jpg"), b"").unwrap();
        for status in ["stopped", "queued"] {
            lib.sql("UPDATE jobs SET status=? WHERE id=?", params![status, job]);
            let reopened = crate::desktop::Desktop::open(lib.root.clone()).unwrap();
            let left = crate::desktop::unfinished_paths(&reopened.db.lock().unwrap(), job).unwrap();
            let names: Vec<_> = left.iter().filter_map(|path| path.file_name()).collect();
            assert_eq!(names, ["a.jpg"], "resumed after {status}");
        }
    }

    /// If the taken folder cannot be written, the request stays where it
    /// is, unacted-on, for the next look -- never acted on from `in\` and
    /// never leaving a reply file beside it there.
    #[cfg(unix)]
    #[test]
    fn a_request_whose_take_fails_is_left_for_the_next_look() {
        let lib = Lib::new("lr-take-fails");
        let shoot = lib.root.join("shoot");
        fs::create_dir_all(&shoot).unwrap();
        fs::write(shoot.join("a.CR3"), b"").unwrap();
        let image = lib.frame("a", None);
        let folder = shoot.to_string_lossy().into_owned();
        lib.sql(
            "UPDATE jobs SET root=? WHERE id=?",
            params![folder.clone(), lib.job],
        );
        lib.sql(
            "UPDATE images SET path=? WHERE id=?",
            params![shoot.join("a.CR3").to_string_lossy(), image],
        );
        // Make the taken folder unwritable (same user: rename must fail).
        let taken = lib.root.join("bridge/in/.taken");
        fs::create_dir_all(&taken).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&taken, fs::Permissions::from_mode(0o500)).unwrap();
        let request = put_request(
            &lib,
            "req-stuck",
            import_request(
                json!([{"path": format!("{folder}/a.CR3"), "rating": 4, "pick": 1, "label": "green"}]),
                &folder,
            ),
        );
        let out = lib.run("lightroom_requests", json!({})).unwrap();
        fs::set_permissions(&taken, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(out["requests"], json!([]), "not acted on this look");
        assert!(request.exists(), "still waiting in `in\\`");
        assert!(
            !lib.root.join("bridge/in/req-stuck.reply.json").exists(),
            "no reply file lands in `in\\`"
        );
        let rating: Option<i64> = lib
            .d()
            .db
            .lock()
            .unwrap()
            .query_row(
                "SELECT catalog_rating FROM images WHERE id=?",
                [image],
                |row| row.get(0),
            )
            .ok()
            .flatten();
        assert_eq!(rating, None, "marks were not applied from `in\\`");
        // Next look, writable again: taken and acted on normally.
        let out = lib.run("lightroom_requests", json!({})).unwrap();
        assert_eq!(out["requests"].as_array().unwrap().len(), 1);
    }

    /// A taken request that passes the 24-hour line while unanswered is
    /// filed away, not presented again at the next start.
    #[test]
    fn an_unanswered_request_older_than_a_day_is_filed_away() {
        let lib = Lib::new("lr-taken-stale");
        let folder = lib.root.to_string_lossy().into_owned();
        let path = put_request(&lib, "req-slow", import_request(json!([]), &folder));
        let first = lib.run("lightroom_requests", json!({})).unwrap();
        assert_eq!(first["requests"].as_array().unwrap().len(), 1);
        let taken = lib.root.join("bridge/in/.taken/req-slow.json");
        assert!(taken.exists());
        // A day passes while the question stays open.
        let mut value: Value = serde_json::from_str(&fs::read_to_string(&taken).unwrap()).unwrap();
        value["created_at"] = json!(iso_from_epoch(now() - 100_000.0));
        fs::write(&taken, serde_json::to_vec(&value).unwrap()).unwrap();
        let _ = path;
        let out = lib.run("lightroom_requests", json!({})).unwrap();
        assert_eq!(out["requests"], json!([]), "not presented again");
        assert!(!taken.exists(), "filed away");
    }

    #[test]
    fn photos_on_two_drives_are_refused_wholly() {
        let lib = Lib::new("lr-two-drives");
        let mut value = import_request(
            json!([
                {"path": "C:\\Photos\\a\\1.CR3", "rating": 3},
                {"path": "D:\\Photos\\b\\2.CR3", "rating": 3},
            ]),
            "C:\\Photos\\a",
        );
        value["source"] = json!({"type": "selection", "name": "Picks"});
        value["folders"] = json!([
            {"path": "C:\\Photos\\a", "recursive": false},
            {"path": "D:\\Photos\\b", "recursive": false},
        ]);
        put_request(&lib, "req-drives", value);
        let out = lib.run("lightroom_requests", json!({})).unwrap();
        let request = &out["requests"][0];
        assert_eq!(request["error"], "drives");
        assert_eq!(request["drives"], json!(["C:", "D:"]));
        assert_eq!(request["album"], Value::Null);
    }

    #[test]
    fn one_bad_mark_loses_only_that_mark() {
        let lib = Lib::new("lr-bad-marks");
        let shoot = lib.root.join("shoot");
        fs::create_dir_all(&shoot).unwrap();
        fs::write(shoot.join("a.CR3"), b"").unwrap();
        let folder = shoot.to_string_lossy().into_owned();
        put_request(
            &lib,
            "req-bad-marks",
            import_request(
                json!([{"path": format!("{folder}/a.CR3"), "rating": 9, "pick": 1, "label": "orange"}]),
                &folder,
            ),
        );
        let out = lib.run("lightroom_requests", json!({})).unwrap();
        assert_eq!(out["requests"].as_array().unwrap().len(), 1, "kept: {out}");
        assert_eq!(out["requests"][0]["marks"], 1, "pick survived");
    }

    #[test]
    fn bad_requests_go_to_failed_with_a_reason_and_v1_packages_stay() {
        let lib = Lib::new("lr-bad-requests");
        // A version-1 flag package: not a request, stays for lightroom_import.
        put_request(
            &lib,
            "flags-v1",
            json!({
                "format": "conrod.lightroom.bridge", "version": 1,
                "direction": "to-conrod",
                "album": {"label": "X", "root": "/tmp"},
                "photos": [],
            }),
        );
        // A relative photo path.
        let folder = lib.root.to_string_lossy().into_owned();
        put_request(
            &lib,
            "req-relative",
            import_request(json!([{"path": "relative/a.CR3", "rating": 3}]), &folder),
        );
        // Too many photos.
        let many: Vec<Value> = (0..50_001)
            .map(|n| json!({"path": format!("/photos/{n}.CR3"), "rating": 3}))
            .collect();
        put_request(&lib, "req-many", import_request(json!(many), &folder));
        let out = lib.run("lightroom_requests", json!({})).unwrap();
        assert_eq!(out["requests"], json!([]));
        assert!(
            lib.root.join("bridge/in/flags-v1.json").exists(),
            "v1 stays"
        );
        assert!(!lib.root.join("bridge/in/req-relative.json").exists());
        assert!(!lib.root.join("bridge/in/req-many.json").exists());
        let failed: Vec<String> = fs::read_dir(lib.root.join("bridge/failed"))
            .unwrap()
            .flatten()
            .map(|entry| entry.path().to_string_lossy().into_owned())
            .collect();
        assert!(
            failed.iter().any(|path| path.ends_with(".txt")),
            "a reason note sits beside the failed request: {failed:?}"
        );
    }

    #[test]
    fn a_stale_request_is_filed_away_unopened() {
        let lib = Lib::new("lr-stale");
        let root = lib.root.to_string_lossy().into_owned();
        let mut value = import_request(json!([]), &root);
        value["created_at"] = json!("2020-01-01T00:00:00Z");
        put_request(&lib, "req-old", value);
        let out = lib.run("lightroom_requests", json!({})).unwrap();
        assert_eq!(out["requests"], json!([]));
        assert!(!lib.root.join("bridge/in/req-old.json").exists());
        assert_eq!(
            fs::read_dir(lib.root.join("bridge/done")).unwrap().count(),
            1
        );
    }

    #[test]
    fn results_are_written_only_for_a_finished_album() {
        let lib = Lib::new("lr-results");
        let shoot = lib.root.join("shoot");
        fs::create_dir_all(&shoot).unwrap();
        fs::write(shoot.join("a.CR3"), b"").unwrap();
        lib.sql(
            "UPDATE jobs SET root=?,status='done' WHERE id=?",
            params![shoot.to_string_lossy(), lib.job],
        );
        let image = lib.frame("a", None);
        lib.sql(
            "UPDATE images SET path=? WHERE id=?",
            params![shoot.join("a.CR3").to_string_lossy(), image],
        );
        let ask = |job_name: &str| {
            put_request(
                &lib,
                job_name,
                json!({
                    "format": "conrod.lightroom.bridge", "version": 2,
                    "direction": "to-conrod", "kind": "results",
                    "created_at": iso_from_epoch(now()),
                    "path": shoot.to_string_lossy(),
                }),
            );
            lib.run("lightroom_requests", json!({})).unwrap()
        };
        let out = ask("req-results");
        let request = &out["requests"][0];
        assert_eq!(request["ok"], true);
        assert_eq!(request["jobId"], lib.job);
        assert_eq!(
            fs::read_dir(lib.root.join("bridge/out"))
                .unwrap()
                .filter(|entry| entry
                    .as_ref()
                    .map(|e| e.path().extension().is_some_and(|x| x == "json"))
                    .unwrap_or(false))
                .count(),
            1,
            "the package is written"
        );
        // The window confirms the first request, then the same folder, now
        // unfinished: no package.
        lib.run(
            "lightroom_requests_ack",
            json!({ "files": ["req-results.json"] }),
        )
        .unwrap();
        lib.sql("UPDATE jobs SET status='stopped' WHERE id=?", [lib.job]);
        let out = ask("req-results-2");
        assert_eq!(out["requests"][0]["ok"], false);
        assert_eq!(out["requests"][0]["known"], true);
    }

    #[test]
    fn marks_land_as_second_opinions_once_the_frames_exist() {
        let lib = Lib::new("lr-marks");
        let shoot = lib.root.join("shoot");
        fs::create_dir_all(&shoot).unwrap();
        fs::write(shoot.join("a.CR3"), b"").unwrap();
        let image = lib.frame("a", None);
        lib.sql(
            "UPDATE jobs SET root=? WHERE id=?",
            params![shoot.to_string_lossy(), lib.job],
        );
        lib.sql(
            "UPDATE images SET path=? WHERE id=?",
            params![shoot.join("a.CR3").to_string_lossy(), image],
        );
        let folder = shoot.to_string_lossy().into_owned();
        put_request(
            &lib,
            "req-marks",
            import_request(
                json!([{"path": format!("{folder}/a.CR3"), "rating": 4, "pick": 1, "label": "green"}]),
                &folder,
            ),
        );
        lib.run("lightroom_requests", json!({})).unwrap();
        let rating: i64 = lib.one("SELECT catalog_rating FROM images WHERE id=?", [image]);
        assert_eq!(rating, 4);
        let label: String = lib.one("SELECT catalog_label FROM images WHERE id=?", [image]);
        assert_eq!(label, "green");
    }

    #[test]
    fn marks_wait_for_the_album_and_land_at_its_scan_end() {
        let lib = Lib::new("lr-marks-pending");
        let shoot = lib.root.join("shoot");
        fs::create_dir_all(&shoot).unwrap();
        fs::write(shoot.join("a.CR3"), b"").unwrap();
        let folder = shoot.to_string_lossy().into_owned();
        put_request(
            &lib,
            "req-pending",
            import_request(
                json!([{"path": format!("{folder}/a.CR3"), "rating": 2, "pick": -1, "label": "red"}]),
                &folder,
            ),
        );
        // No album for this folder yet (Lib's job root is elsewhere): the
        // marks wait, unapplied.
        lib.run("lightroom_requests", json!({})).unwrap();
        let image = lib.frame("a", None);
        lib.sql(
            "UPDATE jobs SET root=? WHERE id=?",
            params![folder.clone(), lib.job],
        );
        lib.sql(
            "UPDATE images SET path=? WHERE id=?",
            params![shoot.join("a.CR3").to_string_lossy(), image],
        );
        set_origin(lib.d(), lib.job, "Shoot");
        scan_finished(lib.d(), lib.job, "done");
        let rating: i64 = lib.one("SELECT catalog_rating FROM images WHERE id=?", [image]);
        assert_eq!(rating, 2, "the waiting marks landed at the scan's end");
        let pick: i64 = lib.one("SELECT catalog_pick FROM images WHERE id=?", [image]);
        assert_eq!(pick, -1);
    }

    #[test]
    fn an_album_from_lightroom_keeps_the_exact_name_lightroom_sent() {
        let lib = Lib::new("lr-exact-label");
        let shoot = lib.root.join("shoot");
        fs::create_dir_all(&shoot).unwrap();
        fs::write(shoot.join("a.CR3"), b"").unwrap();
        let out = lib
            .run(
                "scan",
                json!({
                    "root": shoot, "stage": "index",
                    "label": "shoot", "lightroomOrigin": "Bathurst Friday",
                }),
            )
            .unwrap();
        let job = out["jobId"].as_i64().unwrap();
        let label: String = lib.one("SELECT label FROM jobs WHERE id=?", [job]);
        assert_eq!(label, "Bathurst Friday");
    }

    #[test]
    fn albums_status_says_each_album_state() {
        let lib = Lib::new("lr-albums-status");
        lib.sql(
            "UPDATE jobs SET root='/photos/day',label='Day one',status='indexed' WHERE id=?",
            [lib.job],
        );
        maybe_write(lib.d(), true);
        let path = lib.root.join("bridge/status/albums.json");
        let value: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["format"], "conrod.lightroom.status");
        assert_eq!(value["version"], 1);
        let album = &value["albums"][0];
        assert_eq!(album["id"], lib.job);
        assert_eq!(album["label"], "Day one");
        assert_eq!(album["root"], "/photos/day");
        assert_eq!(album["state"], "indexed");
        assert_eq!(album["results_at"], Value::Null);
        assert!(!lib.root.join("bridge/status/albums.json.tmp").exists());
    }

    /// The round trip with the real plug-in (see the report): writes the
    /// bridge files exactly as a run would, then -- when
    /// `CONROD_LR_ROUNDTRIP_DIR` names a folder -- copies app.json,
    /// status/albums.json and the results package there for the plug-in's
    /// own Lua files to read.
    #[test]
    fn a_request_as_the_plugin_writes_it_round_trips() {
        let lib = Lib::new("lr-roundtrip");
        let shoot = lib.root.join("shoot");
        fs::create_dir_all(&shoot).unwrap();
        fs::write(shoot.join("keep.CR3"), b"").unwrap();
        fs::write(shoot.join("plain.CR3"), b"").unwrap();
        let folder = shoot.to_string_lossy().into_owned();
        let keep = lib.frame("keep", None);
        let plain = lib.frame("plain", None);
        lib.sql(
            "UPDATE jobs SET root=?,label='Bathurst Friday',status='done' WHERE id=?",
            params![folder.clone(), lib.job],
        );
        lib.sql(
            "UPDATE images SET path=?,picked=1,stars=4 WHERE id=?",
            params![shoot.join("keep.CR3").to_string_lossy(), keep],
        );
        lib.sql(
            "UPDATE images SET path=?,stars=0 WHERE id=?",
            params![shoot.join("plain.CR3").to_string_lossy(), plain],
        );
        // Exactly as Requests.import writes it (producer version 2.0.0,
        // Json.null marks as nulls), for the folder "Bathurst Friday".
        put_request(
            &lib,
            "import-bathurst-friday-1",
            json!({
                "format": "conrod.lightroom.bridge",
                "version": 2,
                "direction": "to-conrod",
                "kind": "import",
                "created_at": iso_from_epoch(now()),
                "producer": {"app": "conrod-bridge", "version": "2.0.0"},
                "source": {"type": "folder", "name": "Bathurst Friday"},
                "folders": [{"path": folder, "recursive": true}],
                "photos": [
                    {"path": format!("{folder}/keep.CR3"), "rating": 4, "pick": 1, "label": "green"},
                    {"path": format!("{folder}/plain.CR3"), "rating": null, "pick": null, "label": null},
                ],
            }),
        );
        let out = lib.run("lightroom_requests", json!({})).unwrap();
        let request = &out["requests"][0];
        assert_eq!(request["kind"], "import");
        assert_eq!(request["album"]["label"], "Bathurst Friday");
        // The photographer pressed Start (the window does): the album came
        // from Lightroom, and its finished scan writes the results package.
        set_origin(lib.d(), lib.job, "Bathurst Friday");
        scan_finished(lib.d(), lib.job, "done");
        let packages: Vec<PathBuf> = fs::read_dir(lib.root.join("bridge/out"))
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .collect();
        assert_eq!(packages.len(), 1, "one results package: {packages:?}");
        let package: Value =
            serde_json::from_str(&fs::read_to_string(&packages[0]).unwrap()).unwrap();
        assert_eq!(package["format"], "conrod.lightroom.bridge");
        assert_eq!(package["direction"], "to-lightroom");
        for photo in package["photos"].as_array().unwrap() {
            assert_ne!(photo["rating"], 0, "rating is never 0: {photo}");
        }
        // Ready for the plug-in's own validation, when asked.
        if let Ok(dir) = std::env::var("CONROD_LR_ROUNDTRIP_DIR") {
            let dir = PathBuf::from(dir);
            let bridge = dir.join("home/.conrod/bridge");
            fs::create_dir_all(bridge.join("status")).unwrap();
            fs::copy(&packages[0], dir.join("package.json")).unwrap();
            let exe = dir.join("conrod");
            fs::write(&exe, b"stub").unwrap();
            write_app_json(lib.d(), &exe.to_string_lossy(), "2.0.0").unwrap();
            fs::copy(lib.root.join("bridge/app.json"), bridge.join("app.json")).unwrap();
            maybe_write(lib.d(), true);
            fs::copy(
                lib.root.join("bridge/status/albums.json"),
                bridge.join("status/albums.json"),
            )
            .unwrap();
        }
    }

    #[test]
    fn app_json_carries_the_plain_exe_path() {
        let lib = Lib::new("lr-app-exe");
        // Spaces, &, brackets and non-ASCII letters survive untouched; the
        // verbatim prefix does not.
        let path = write_app_json(
            lib.d(),
            r"\\?\C:\Users\Jürgen Müller\Conrod & Co [beta]\Conrod.exe",
            "2.0.0",
        )
        .unwrap();
        let value: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            value["exe"],
            r"C:\Users\Jürgen Müller\Conrod & Co [beta]\Conrod.exe"
        );
        let path = write_app_json(lib.d(), r"\\?\UNC\server\share\Conrod.exe", "2.0.0").unwrap();
        let value: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["exe"], r"\\server\share\Conrod.exe");
    }

    /// Requests the real plug-in wrote in real Lightroom Classic 16 on
    /// Windows (fixtures/lightroom-requests/, user name replaced by
    /// "photographer", everything else byte for byte), read back here with
    /// only their timestamps refreshed.
    #[test]
    fn the_real_plugin_requests_are_read() {
        let lib = Lib::new("lr-real-requests");
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/lightroom-requests");
        let mut names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        names.sort();
        assert_eq!(names.len(), 3, "folder, selection and open");
        for path in &names {
            let mut value: Value =
                serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
            value["created_at"] = json!(iso_from_epoch(now()));
            let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
            put_request(&lib, &stem, value);
        }
        let out = lib.run("lightroom_requests", json!({})).unwrap();
        let requests = out["requests"].as_array().unwrap();
        assert_eq!(requests.len(), 3, "all three consumed: {out}");
        let kinds: Vec<&str> = requests
            .iter()
            .map(|request| request["kind"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["import", "import", "open"]);
        for request in &requests[..2] {
            assert_eq!(
                request["folders"][0]["path"],
                "C:\\Users\\photographer\\conrod-lr-test\\photos"
            );
            // The folder is not on this computer: the request is still read,
            // and the missing drive is named for the window to say.
            assert_eq!(request["missing"][0]["drive"], "C:");
        }
        // A folder import counts what is there (nothing, here); a selection
        // counts what was sent (one photo, also not there).
        assert_eq!(requests[0]["photoCount"], 0);
        assert_eq!(requests[0]["missingPhotos"], 0);
        assert_eq!(requests[1]["photoCount"], 1);
        assert_eq!(requests[1]["missingPhotos"], 1);
        assert_eq!(
            requests[1]["onlyPhotos"],
            json!(["C:\\Users\\photographer\\conrod-lr-test\\photos\\jpg5.jpg"])
        );
        assert_eq!(requests[0]["source"]["type"], "folder");
        assert_eq!(requests[0]["recursive"], true);
        assert_eq!(requests[1]["source"]["type"], "selection");
        assert_eq!(requests[1]["recursive"], true);
        assert_eq!(requests[2]["known"], false);
        assert_eq!(
            requests[2]["folder"],
            "C:\\Users\\photographer\\conrod-lr-test\\photos"
        );
    }

    #[test]
    fn status_polls_that_change_nothing_do_not_recount_the_albums() {
        let lib = Lib::new("lr-status-throttle");
        let directory = status_dir(lib.d());
        let looks = |lib: &Lib| {
            lock(&STATUS_LOOKS)
                .get(&status_dir(lib.d()))
                .copied()
                .unwrap_or(0)
        };
        maybe_write(lib.d(), true);
        let after_first = looks(&lib);
        for _ in 0..5 {
            maybe_write(lib.d(), false);
        }
        assert_eq!(
            looks(&lib),
            after_first,
            "unchanged polls within the throttle do not recount (dir {directory:?})"
        );
    }

    /// A scan's last write says "scanning" (the slot is still held), and the
    /// change to "done" comes within the throttle: the beat brings it, without
    /// anything else happening in Conrod.
    #[test]
    fn a_change_within_the_throttle_reaches_the_plug_in_soon_after() {
        let lib = Lib::new("lr-status-owed");
        let state = || {
            let text = fs::read_to_string(status_dir(lib.d()).join("albums.json")).unwrap();
            let value: Value = serde_json::from_str(&text).unwrap();
            value["albums"][0]["state"].as_str().unwrap().to_string()
        };
        lib.sql("UPDATE jobs SET status='indexed' WHERE id=?", [lib.job]);
        maybe_write(lib.d(), true);
        lib.sql("UPDATE jobs SET status='done' WHERE id=?", [lib.job]);
        maybe_write(lib.d(), false);
        catch_up(lib.d());
        assert_eq!(state(), "indexed", "not before the throttle is over");
        std::thread::sleep(THROTTLE + std::time::Duration::from_millis(100));
        catch_up(lib.d());
        assert_eq!(state(), "done");
    }

    #[test]
    fn waiting_marks_expire_and_never_overwrite_newer_hand_marks() {
        let lib = Lib::new("lr-marks-expiry");
        let shoot = lib.root.join("shoot");
        fs::create_dir_all(&shoot).unwrap();
        fs::write(shoot.join("a.CR3"), b"").unwrap();
        let folder = shoot.to_string_lossy().into_owned();
        let image = lib.frame("a", None);
        lib.sql(
            "UPDATE jobs SET root=? WHERE id=?",
            params![folder.clone(), lib.job],
        );
        lib.sql(
            "UPDATE images SET path=? WHERE id=?",
            params![shoot.join("a.CR3").to_string_lossy(), image],
        );
        // A hand import landed at t=1000 on this frame.
        lib.sql(
            "UPDATE images SET catalog_rating=5,catalog_at=1000 WHERE id=?",
            [image],
        );
        // Marks made long ago, waiting for an album that never came: dropped.
        let other = lib.root.join("other");
        fs::create_dir_all(&other).unwrap();
        stash_or_apply_marks(
            lib.d(),
            &other.to_string_lossy(),
            &[json!({"path": format!("{}/a.CR3", other.to_string_lossy()), "rating": 1})],
            Some(now() - 31.0 * 86_400.0),
            None,
        );
        let kept = pending_marks(lib.d());
        assert!(
            kept.iter()
                .all(|entry| folder_key(entry["root"].as_str().unwrap())
                    != folder_key(&other.to_string_lossy())),
            "entries older than 30 days are dropped: {kept:?}"
        );
        // The guard itself, through apply_marks with an older made-at.
        crate::lightroom::apply_marks(
            lib.d(),
            lib.job,
            &[json!({"path": format!("{folder}/a.CR3"), "rating": 2, "pick": 1, "label": "red"})],
            Some(999.0),
        )
        .unwrap();
        let rating: i64 = lib.one("SELECT catalog_rating FROM images WHERE id=?", [image]);
        assert_eq!(rating, 5, "the newer hand mark is kept");
    }

    /// The synthetic-library timing for the status throttle (run by hand:
    /// `cargo test -- --ignored albums_status_timing`): 100 albums, 200,000
    /// photos. A forced write recounts everything; the poll right after it
    /// must not.
    #[test]
    #[ignore]
    fn albums_status_timing_on_a_big_library() {
        let lib = Lib::new("lr-status-timing");
        {
            let db = lib.db();
            let tx = db.unchecked_transaction().unwrap();
            for album in 0..100 {
                let job = conrod_store::create_job(
                    &tx,
                    &lib.root.join(format!("album-{album}")),
                    Some(&format!("Album {album}")),
                    &json!(conrod_core::settings::Settings::default()),
                )
                .unwrap();
                for photo in 0..2000 {
                    tx.execute(
                        "INSERT INTO images(job_id,path,status) VALUES(?,?,?)",
                        params![job, format!("/photos/album-{album}/{photo}.CR3"), "done"],
                    )
                    .unwrap();
                }
            }
            tx.commit().unwrap();
        }
        let start = std::time::Instant::now();
        maybe_write(lib.d(), true);
        let forced = start.elapsed();
        let start = std::time::Instant::now();
        maybe_write(lib.d(), false);
        let polled = start.elapsed();
        eprintln!("albums status: forced {forced:?}, throttled poll {polled:?}");
        assert!(
            polled < forced / 10,
            "a poll inside the throttle does not recount: forced {forced:?}, poll {polled:?}"
        );
    }

    #[test]
    fn lightroom_import_leaves_requests_alone() {
        let lib = Lib::new("lr-import-leaves-requests");
        let folder = lib.root.to_string_lossy().into_owned();
        let path = put_request(&lib, "req-keep", import_request(json!([]), &folder));
        let out = lib
            .run("lightroom_import", json!({"jobId": lib.job}))
            .unwrap();
        assert!(path.exists(), "the request is still waiting");
        assert_eq!(out["failed"], 0);
    }
    /// An album beta 2 made of a folder on a mapped drive: the system's own
    /// spelling of the share, with its photos, and `Z:` for the same share.
    fn album_made_by_beta_2(lib: &Lib) -> (i64, i64) {
        let root = r"\\?\UNC\nas\share\shoot";
        lib.sql(
            "UPDATE jobs SET root=?,status='done',label='Shoot' WHERE id=?",
            params![root, lib.job],
        );
        let a = lib.frame("a", None);
        let b = lib.frame("b", None);
        for (image, name) in [(a, "a.CR3"), (b, "b.CR3")] {
            lib.sql(
                "UPDATE images SET path=? WHERE id=?",
                params![format!(r"{root}\{name}"), image],
            );
        }
        (a, b)
    }

    fn ask(lib: &Lib, name: &str, value: Value) -> Value {
        put_request(lib, name, value);
        let out = lib.run("lightroom_requests", json!({})).unwrap();
        let file = format!("{name}.json");
        out["requests"]
            .as_array()
            .unwrap()
            .iter()
            .find(|request| request["file"] == file.as_str())
            .unwrap()
            .clone()
    }

    fn request_of(kind: &str, path: &str) -> Value {
        json!({
            "format": "conrod.lightroom.bridge", "version": 2,
            "direction": "to-conrod", "kind": kind,
            "created_at": iso_from_epoch(now()),
            "path": path,
        })
    }

    #[test]
    fn a_results_request_names_the_album_and_conrod_answers_for_exactly_that_one() {
        let lib = Lib::new("lr-results-by-id");
        // two cards copied into one folder: two albums with the same root
        let root = lib.root.clone();
        let second = conrod_store::create_job(
            &lock(&lib.d().db),
            &root,
            Some("Card two"),
            &json!(conrod_core::settings::Settings::default()),
        )
        .unwrap();
        for job in [lib.job, second] {
            lib.sql("UPDATE jobs SET status='done' WHERE id=?", params![job]);
        }
        let mut third_card = request_of("results", &root.to_string_lossy());
        let reply_for = |lib: &Lib, name: &str, job: Option<i64>| {
            let mut request = request_of("results", &root.to_string_lossy());
            if let Some(job) = job {
                request["job_id"] = json!(job);
            }
            ask(lib, name, request)
        };
        let reply = reply_for(&lib, "by-id-second", Some(second));
        assert_eq!(
            (&reply["ok"], &reply["jobId"]),
            (&json!(true), &json!(second))
        );
        let reply = reply_for(&lib, "by-id-first", Some(lib.job));
        assert_eq!(reply["jobId"], lib.job, "{reply}");
        // the package written is the named album's
        let package = |reply: &Value| -> Value {
            let name = reply["package"].as_str().unwrap();
            let path = lib.root.join("bridge/out").join(format!("{name}.json"));
            serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
        };
        assert_eq!(package(&reply)["album"]["job_id"], lib.job);
        // an id nobody has any more: the root decides, as it always did
        let reply = reply_for(&lib, "by-id-gone", Some(9999));
        assert_eq!(reply["ok"], true, "{reply}");
        assert!([json!(lib.job), json!(second)].contains(&reply["jobId"]));
        // not finished: the named album is not answered for, nor is another
        lib.sql(
            "UPDATE jobs SET status='indexed' WHERE id=?",
            params![second],
        );
        let reply = reply_for(&lib, "by-id-not-done", Some(second));
        assert_eq!(
            (&reply["ok"], &reply["known"]),
            (&json!(false), &json!(true))
        );
        third_card["job_id"] = json!("not a number");
        let reply = ask(&lib, "by-id-text", third_card);
        assert_eq!(reply["ok"], true, "a job_id that is no number is no job_id");
    }

    #[test]
    fn the_status_gives_the_plug_in_every_spelling_of_a_share_folder() {
        let lib = Lib::new("lr-status-aliases");
        album_made_by_beta_2(&lib);
        let letters =
            crate::spelling::fixed_shares(&[('Z', r"\\nas\share"), ('Y', r"\\NAS\Share")]);
        let status = albums_payload(lib.d()).unwrap();
        let album = &status["albums"][0];
        assert_eq!(
            album["root"], r"\\nas\share\shoot",
            "no \\\\?\\ for the plug-in"
        );
        let mut aliases: Vec<String> = album["aliases"]
            .as_array()
            .unwrap()
            .iter()
            .map(|alias| alias.as_str().unwrap().to_string())
            .collect();
        aliases.sort();
        assert_eq!(aliases, [r"Y:\shoot", r"Z:\shoot"]);
        drop(letters);
        // a computer with no such drive says nothing more than before
        let status = albums_payload(lib.d()).unwrap();
        assert!(status["albums"][0].get("aliases").is_none());
    }

    #[test]
    fn an_old_album_on_a_share_is_found_by_the_drive_letter_lightroom_uses() {
        let lib = Lib::new("lr-letters");
        let (a, _) = album_made_by_beta_2(&lib);
        let _letters = crate::spelling::fixed_shares(&[('Z', r"\\nas\share")]);

        // "Cull in Conrod" for the folder: the album, with the marks in it
        let mark = json!([{"path": r"Z:\shoot\a.CR3", "rating": 4, "pick": 1, "label": "green"}]);
        let reply = ask(&lib, "req-import", import_request(mark, r"Z:\shoot"));
        assert_eq!(reply["album"]["jobId"], lib.job, "{reply}");
        let rating: i64 = lib.one("SELECT catalog_rating FROM images WHERE id=?", [a]);
        assert_eq!(
            rating, 4,
            "the mark found its photo under the stored spelling"
        );

        // the plug-in's window asks to show a photo and the folder
        let reply = ask(&lib, "req-open", request_of("open", r"Z:\shoot\a.CR3"));
        assert_eq!(
            (&reply["known"], &reply["imageId"]),
            (&json!(true), &json!(a))
        );
        let reply = ask(&lib, "req-open-folder", request_of("open", r"z:/shoot"));
        assert_eq!(
            (&reply["known"], &reply["jobId"]),
            (&json!(true), &json!(lib.job))
        );
        let reply = ask(
            &lib,
            "req-open-other",
            request_of("open", r"Z:\other\a.CR3"),
        );
        assert_eq!(reply["known"], false);

        // "Get results": the package carries the album's own, plain spelling
        // and the letter as a second one
        let reply = ask(&lib, "req-results", request_of("results", r"Z:\shoot"));
        assert_eq!(
            (&reply["ok"], &reply["known"]),
            (&json!(true), &json!(true)),
            "{reply}"
        );
        let out = lib.root.join("bridge/out");
        let package = fs::read_dir(&out)
            .unwrap()
            .flatten()
            .find(|entry| entry.path().extension().is_some_and(|x| x == "json"))
            .unwrap();
        let text = fs::read_to_string(package.path()).unwrap();
        let package: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(package["album"]["root"], r"\\nas\share\shoot");
        assert_eq!(package["album"]["aliases"], json!([r"Z:\shoot"]));
        let paths: Vec<&str> = package["photos"]
            .as_array()
            .unwrap()
            .iter()
            .map(|photo| photo["path"].as_str().unwrap())
            .collect();
        assert_eq!(
            paths,
            [r"\\nas\share\shoot\a.CR3", r"\\nas\share\shoot\b.CR3"]
        );
        assert!(
            !text.contains(r"\\\\?\\"),
            "nothing of the system's spelling: {text}"
        );
    }

    #[test]
    fn an_album_made_for_lightroom_through_a_junction_is_told_in_lightroom_s_spelling() {
        let lib = Lib::new("lr-junction");
        lib.sql(
            "UPDATE jobs SET root=?,status='done',label='Pictures' WHERE id=?",
            params![r"C:\Data\Pictures", lib.job],
        );
        let image = lib.frame("a", None);
        lib.sql(
            "UPDATE images SET path=? WHERE id=?",
            params![r"C:\Data\Pictures\a.CR3", image],
        );
        let lightroom = r"C:\Users\me\Pictures";
        let mark = json!([{"path": format!(r"{lightroom}\a.CR3"), "rating": 4}]);

        // nothing is known of the junction yet: the plug-in's folder is not there
        let status = albums_payload(lib.d()).unwrap();
        assert!(status["albums"][0].get("aliases").is_none());
        let reply = ask(&lib, "req-before", import_request(mark.clone(), lightroom));
        assert!(reply["album"].is_null(), "{reply}");

        // the album, made for the request, remembers Lightroom's spelling once
        set_spelling(lib.d(), lib.job, lightroom);
        set_spelling(lib.d(), lib.job, &lightroom.to_lowercase());
        let stored: String = lib.one("SELECT settings_json FROM jobs WHERE id=?", [lib.job]);
        let settings: Map<String, Value> = serde_json::from_str(&stored).unwrap();
        assert_eq!(settings["lightroom_roots"], json!([lightroom]));
        assert!(
            settings.contains_key("scan_profile"),
            "the rest of the settings stay"
        );
        let status = albums_payload(lib.d()).unwrap();
        assert_eq!(status["albums"][0]["root"], r"C:\Data\Pictures");
        assert_eq!(status["albums"][0]["aliases"], json!([lightroom]));

        let reply = ask(&lib, "req-after", import_request(mark, lightroom));
        assert_eq!(reply["album"]["jobId"], lib.job, "{reply}");
        let rating: i64 = lib.one("SELECT catalog_rating FROM images WHERE id=?", [image]);
        assert_eq!(rating, 4, "the mark found its photo");
        let reply = ask(&lib, "req-results", request_of("results", lightroom));
        assert_eq!(reply["ok"], true, "{reply}");
        let package = fs::read_dir(lib.root.join("bridge/out"))
            .unwrap()
            .flatten()
            .find(|entry| entry.path().extension().is_some_and(|x| x == "json"))
            .unwrap();
        let package: Value = serde_json::from_slice(&fs::read(package.path()).unwrap()).unwrap();
        assert_eq!(package["album"]["root"], r"C:\Data\Pictures");
        assert_eq!(package["album"]["aliases"], json!([lightroom]));
        assert_eq!(package["photos"][0]["path"], r"C:\Data\Pictures\a.CR3");
    }

    #[test]
    fn what_lightroom_sends_is_compared_without_the_systems_own_spelling() {
        assert_eq!(
            normalize_path(r"\\?\UNC\NAS\Share\shoot\A.CR3"),
            normalize_path(r"\\nas\share\SHOOT\a.cr3")
        );
        assert_eq!(folder_key(r"\\?\C:\Photos\"), folder_key("c:/photos"));
        assert_eq!(drive_of(r"\\?\UNC\nas\share\x"), r"\\nas\share");
    }
}
