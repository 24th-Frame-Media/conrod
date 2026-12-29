//! Lightroom's requests to Conrod (issue #64): the app announcement, the
//! albums status the plug-in reads, and the version-2 requests in `bridge\in`.
//!
//! The wire contract is `/tmp/opencode/lr-contract.md` (the same text the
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
    bridge_root, ensure_directory, epoch_from_iso, iso_from_epoch, modified_epoch,
    normalize_path, write_package, COLORS,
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
    let path = path.trim().replace('/', "\\");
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
fn split_head(path: &str) -> (String, Vec<String>) {
    let trimmed = path.trim();
    let drive = drive_of(trimmed);
    let rest = if drive.is_empty() {
        trimmed.to_string()
    } else {
        trimmed[drive.len()..].to_string()
    };
    let parts: Vec<String> = rest
        .split(['\\', '/'])
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect();
    (drive, parts)
}

/// The deepest folder holding every one of `paths`, in the first path's own
/// spelling, or `None` when they share no folder (different drives).
pub fn common_ancestor(paths: &[String]) -> Option<String> {
    let (first, first_rest) = paths.first().map(|path| split_head(path))?;
    let mut common: Vec<String> = first_rest;
    for other in &paths[1..] {
        let (head, rest) = split_head(other);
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
    let sep = if first.contains('\\') || first.len() >= 2 && first.as_bytes()[1] == b':' {
        "\\"
    } else {
        "/"
    };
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

/// Where the last status write per bridge folder landed, and what it said
/// (the albums array): unchanged albums are not rewritten.
static LAST_STATUS: Mutex<Option<(PathBuf, Instant, String)>> = Mutex::new(None);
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
    for album in album_rows(d)? {
        albums.push(json!({
            "id": album.id,
            "label": album.label,
            "root": album.root,
            "state": contract_state(d, &album),
            "photos": album.total,
            "done": album.done,
            "results_at": album.results_at,
        }));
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
        let last = lock(&LAST_STATUS);
        if !force {
            if let Some((path, at, _)) = last.as_ref() {
                if *path == directory && at.elapsed() < THROTTLE {
                    return;
                }
            }
        }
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
        if let Some((path, at, said)) = last.as_ref() {
            // Unchanged albums are rewritten at most once an hour (the
            // keep-alive above), sooner only when something changed.
            if *path == directory && *said == albums_text && !force && at.elapsed() < KEEPALIVE {
                return;
            }
        }
        *last = Some((directory.clone(), Instant::now(), albums_text));
    }
    let bytes = match serde_json::to_vec_pretty(&payload) {
        Ok(bytes) => bytes,
        Err(e) => {
            log_status_failure(crate::err(e));
            return;
        }
    };
    if let Err(e) = ensure_directory(&directory).and_then(|()| {
        write_package(&directory, "albums", &bytes).map(|_| ())
    }) {
        log_status_failure(e);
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

/// Remember on the album that it came from Lightroom (the source's name as
/// the window read it), without disturbing anything else in its settings.
pub fn set_origin(d: &Desktop, job: i64, origin: &str) {
    set_job_setting(d, job, "lightroom_origin", json!(origin.to_string()));
}

fn set_job_setting(d: &Desktop, job: i64, key: &str, value: Value) {
    let mut settings = job_settings(d, job);
    settings.insert(key.to_string(), value);
    let _ = lock(&d.db).execute(
        "UPDATE jobs SET settings_json=? WHERE id=?",
        params![Value::Object(settings).to_string(), job],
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
}

/// Whether a parsed file is a version-2 request this command consumes, as
/// against a version-1 flag package [`crate::lightroom::import`] owns.
pub(crate) fn is_request_value(value: &Value) -> bool {
    value["direction"].as_str() == Some("to-conrod")
        && value["kind"].is_string()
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
    fs::rename(from, &target)
        .map_err(|e| format!("cannot move {} ({e})", from.display()))?;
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

fn valid_marks(photos: &[Value]) -> std::result::Result<(), String> {
    if photos.len() > MAX_PHOTOS {
        return Err(format!(
            "too many photos: {} (at most {MAX_PHOTOS})",
            photos.len()
        ));
    }
    for photo in photos {
        let path = photo["path"].as_str().unwrap_or_default();
        if !is_absolute(path) {
            return Err(format!("a photo path is not absolute: {path:?}"));
        }
        if let Some(rating) = photo.get("rating").filter(|value| !value.is_null()) {
            match rating.as_i64() {
                Some(rating) if (0..=5).contains(&rating) => {}
                _ => return Err("a photo rating is not 0 to 5".into()),
            }
        }
        if let Some(pick) = photo.get("pick").filter(|value| !value.is_null()) {
            match pick.as_i64() {
                Some(pick) if (-1..=1).contains(&pick) => {}
                _ => return Err("a photo pick is not -1, 0 or 1".into()),
            }
        }
        if let Some(label) = photo.get("label").filter(|value| !value.is_null()) {
            match label.as_str() {
                Some(label) if COLORS.contains(&label.to_ascii_lowercase().as_str()) => {}
                _ => return Err("a photo label is not a known colour".into()),
            }
        }
    }
    Ok(())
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
            let photos = value["photos"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if source_type != "folder" && photos.is_empty() {
                return Err("the request names no photos to cull".into());
            }
            valid_marks(&photos)?;
            Ok(Request {
                kind,
                source_type,
                source_name,
                folders: parsed_folders,
                photos,
                path: String::new(),
            })
        }
        "open" | "results" => {
            let path = value["path"].as_str().unwrap_or_default();
            if !is_absolute(path) {
                return Err(format!("the request path is not absolute: {path:?}"));
            }
            Ok(Request {
                kind,
                source_type: String::new(),
                source_name: String::new(),
                folders: Vec::new(),
                photos: Vec::new(),
                path: path.to_string(),
            })
        }
        other => Err(format!("unknown request kind {other:?}")),
    }
}

/// The album (if any) whose root is `root`, by normalised folder equality.
fn album_for_root(d: &Desktop, root: &str) -> Option<AlbumRow> {
    let key = folder_key(root);
    album_rows(d)
        .ok()?
        .into_iter()
        .find(|album| folder_key(&album.root) == key)
}

/// The photos of `root` on this computer, when it can be reached: how many
/// there are, and (for a collection or selection) those the request leaves
/// out, named from `from` down as the import screen's `leaveOut` names them.
fn folder_plan(root: &str, from: &Path, keep: Option<&HashSet<String>>) -> (usize, Vec<String>) {
    let root_path = Path::new(root);
    let discovered = crate::discover_files(root_path, true);
    let mut leave_out = Vec::new();
    if let Some(keep) = keep {
        for path in &discovered.paths {
            let text = path.to_string_lossy();
            if !keep.contains(&normalize_path(&text)) {
                leave_out.push(crate::importing::within(from, path));
            }
        }
    }
    (discovered.paths.len(), leave_out)
}

fn import_reply(d: &Desktop, request: &Request) -> Value {
    let folder_paths: Vec<String> = request
        .folders
        .iter()
        .map(|(path, _)| path.clone())
        .collect();
    let root = common_ancestor(&folder_paths)
        .unwrap_or_else(|| folder_paths[0].clone());
    let from = Path::new(&root);
    let is_folder = request.source_type == "folder";
    let keep: Option<HashSet<String>> = (!is_folder).then(|| {
        request
            .photos
            .iter()
            .filter_map(|photo| photo["path"].as_str())
            .map(normalize_path)
            .collect()
    });
    let mut folders = Vec::new();
    let mut missing = Vec::new();
    let mut leave_out: Vec<String> = Vec::new();
    let mut folder_photo_count = 0usize;
    for (path, recursive) in &request.folders {
        let exists = Path::new(path).is_dir();
        let (count, out) = if exists {
            folder_plan(path, from, keep.as_ref())
        } else {
            (0, Vec::new())
        };
        folder_photo_count += count;
        leave_out.extend(out);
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
        request.photos.len()
    };
    // An album the folder already is, with how many of its photos are new.
    let album = album_for_root(d, &root).map(|album| {
        let mut fresh = 0i64;
        if Path::new(&root).is_dir() {
            let known: HashSet<String> = rows(
                &lock(&d.reader),
                "SELECT path FROM images WHERE job_id=? AND COALESCE(copy_of,0)=0",
                [album.id],
            )
            .unwrap_or_default()
            .iter()
            .filter_map(|row| row["path"].as_str().map(normalize_path))
            .collect();
            for (path, rec) in &request.folders {
                if !Path::new(path).is_dir() {
                    continue;
                }
                for found in crate::discover_files(Path::new(path), *rec).paths {
                    if !known.contains(&normalize_path(&found.to_string_lossy())) {
                        fresh += 1;
                    }
                }
            }
        }
        json!({
            "jobId": album.id,
            "label": album.label,
            "fresh": fresh,
            "state": contract_state(d, &album),
        })
    });
    let marks = request
        .photos
        .iter()
        .filter(|photo| {
            ["rating", "pick", "label"].iter().any(|key| {
                photo.get(*key).is_some_and(|value| !value.is_null())
            })
        })
        .count();
    json!({
        "kind": "import",
        "source": { "type": request.source_type, "name": request.source_name },
        "folders": folders,
        "root": root,
        "recursive": recursive,
        "leaveOut": leave_out,
        "photoCount": photo_count,
        "marks": marks,
        "missing": missing,
        "album": album,
    })
}

/// Marks waiting for the album of `root` to exist: `<root>\lightroom-pending-marks.json`
/// in Conrod's own home (not the bridge, which the plug-in reads by name).
fn pending_path(d: &Desktop) -> PathBuf {
    d.root.join("lightroom-pending-marks.json")
}

fn pending_marks(d: &Desktop) -> Vec<Value> {
    fs::read_to_string(pending_path(d))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default()
}

fn save_pending_marks(d: &Desktop, entries: &[Value]) {
    if let Ok(bytes) = serde_json::to_vec(entries) {
        let _ = fs::write(pending_path(d), bytes);
    }
}

/// Put one import request's marks aside, or into the album when its frames
/// are already there.
fn stash_or_apply_marks(d: &Desktop, root: &str, photos: &[Value]) {
    if photos.is_empty() {
        return;
    }
    if let Some(album) = album_for_root(d, root) {
        let _ = crate::lightroom::apply_marks(d, album.id, photos);
        return;
    }
    let mut entries = pending_marks(d);
    entries.retain(|entry| folder_key(entry["root"].as_str().unwrap_or_default()) != folder_key(root));
    entries.push(json!({ "root": root, "photos": photos }));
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
                let _ = crate::lightroom::apply_marks(d, job, photos);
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
    let key = normalize_path(path);
    let found: Option<(i64, i64)> = rows(
        &lock(&d.reader),
        "SELECT id,job_id FROM images WHERE COALESCE(copy_of,0)=0",
        [],
    )
    .ok()
    .and_then(|images| {
        images.iter().find_map(|image| {
            let image_path = image["path"].as_str().unwrap_or_default();
            (normalize_path(image_path) == key)
                .then(|| (image["job_id"].as_i64(), image["id"].as_i64()))
                .and_then(|(job, id)| Some((job?, id?)))
        })
    });
    if let Some((job, image)) = found {
        return json!({
            "kind": "open", "path": path, "jobId": job, "imageId": image, "known": true,
        });
    }
    let album = album_for_root(d, path);
    match album {
        Some(album) => json!({
            "kind": "open", "path": path, "jobId": album.id, "imageId": null, "known": true,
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

/// The finished album holding `path`, longest root first. `None` when no
/// album holds it or its scan has not finished -- the albums status already
/// says which, so the plug-in needs no second answer.
fn finished_album_for(d: &Desktop, path: &str) -> Option<AlbumRow> {
    let key = folder_key(path);
    let mut candidates: Vec<AlbumRow> = album_rows(d)
        .ok()?
        .into_iter()
        .filter(|album| {
            let root = folder_key(&album.root);
            key == root || key.starts_with(&format!("{root}\\"))
        })
        .collect();
    candidates.sort_by_key(|album| std::cmp::Reverse(album.root.len()));
    candidates
        .into_iter()
        .find(|album| contract_state(d, album) == "done")
}

fn results_reply(d: &Desktop, path: &str) -> Value {
    let Some(album) = finished_album_for(d, path) else {
        // Known but not finished still owes the plug-in a state; unknown
        // owes it nothing but the name it asked for.
        let known = album_rows(d).ok().is_some_and(|albums| {
            albums.iter().any(|other| {
                let root = folder_key(&other.root);
                let key = folder_key(path);
                key == root || key.starts_with(&format!("{root}\\"))
            })
        });
        return json!({
            "kind": "results", "path": path, "ok": false, "known": known,
        });
    };
    match crate::lightroom::export(d, album.id) {
        Ok(written) => {
            set_job_setting(d, album.id, "lightroom_results_at", json!(iso_from_epoch(now())));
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

/// Consume the waiting requests, oldest first, and say what each asks for,
/// plus the albums from Lightroom whose results are ready. Requests are
/// validated and moved out of `in\` (to `done\`, or `failed\` with a reason);
/// version-1 packages and anything else in `in\` are left alone.
pub fn consume(d: &Desktop) -> Result<Value> {
    let source = folder(d, "in");
    let done = folder(d, "done");
    let failed = folder(d, "failed");
    for directory in [&source, &done, &failed, &status_dir(d)] {
        ensure_directory(directory)?;
    }
    let canonical_in = fs::canonicalize(&source).map_err(err)?;
    let mut files: Vec<(PathBuf, f64)> = fs::read_dir(&source)
        .map_err(err)?
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let is_json = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"));
            (is_json && path.is_file()).then(|| {
                let at = modified_epoch(&path).unwrap_or(f64::MAX);
                (path, at)
            })
        })
        .collect();
    files.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.0.cmp(&b.0)));

    let mut requests = Vec::new();
    for (path, _) in files {
        // No symlink escape from `in\`: a linked file outside it is refused
        // sight unseen, whatever it contains.
        if path.is_symlink() {
            let outside = fs::canonicalize(&path)
                .map(|target| !target.starts_with(&canonical_in))
                .unwrap_or(true);
            if outside {
                let _ = file_away(&path, &failed, "failed", Some("the request file points outside the bridge folder"));
                continue;
            }
        }
        let size = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(u64::MAX);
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
            continue;
        }
        let request = match parse_request(&value) {
            Ok(request) => request,
            Err(reason) => {
                let _ = file_away(&path, &failed, "failed", Some(&reason));
                continue;
            }
        };
        let _ = file_away(&path, &done, "done", None);
        let reply = match request.kind.as_str() {
            "import" => {
                let reply = import_reply(d, &request);
                let root = reply["root"].as_str().unwrap_or_default().to_string();
                stash_or_apply_marks(d, &root, &request.photos);
                reply
            }
            "open" => open_reply(d, &request.path),
            _ => results_reply(d, &request.path),
        };
        requests.push(reply);
    }
    Ok(json!({
        "requests": requests,
        "ready": lightroom_ready(d),
    }))
}

/// A scan just ended for `job`. The albums status is always written once;
/// an album that came from Lightroom gets its waiting marks applied and its
/// results package written, when it finished.
pub fn scan_finished(d: &Desktop, job: i64, outcome: &str) {
    if (outcome == "done" || outcome == "done_errors") && job_settings(d, job).contains_key("lightroom_origin") {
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
        assert_eq!(
            common_ancestor(&["C:\\A".into(), "D:\\B".into()]),
            None
        );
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
    }

    #[test]
    fn app_json_is_written_temp_then_rename() {
        let lib = Lib::new("lr-app-json");
        let path = write_app_json(lib.d(), "C:\\Conrod\\conrod.exe", "2.0.0-beta.4").unwrap();
        assert_eq!(path, lib.root.join("bridge/app.json"));
        let value: Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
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
        assert_eq!(request["source"]["name"], "Bathurst Friday");
        assert_eq!(request["photoCount"], 3);
        assert_eq!(request["marks"], 1);
        assert_eq!(request["missing"], json!([]));
        assert!(!lib.root.join("bridge/in/req-import.json").exists());
        assert_eq!(
            fs::read_dir(lib.root.join("bridge/done"))
                .unwrap()
                .count(),
            1
        );
        // Consumed once: the next poll finds nothing.
        let again = lib.run("lightroom_requests", json!({})).unwrap();
        assert_eq!(again["requests"], json!([]));
    }

    #[test]
    fn a_collection_request_leaves_the_other_photos_out() {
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
        let mut leave_out: Vec<&str> = request["leaveOut"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item.as_str().unwrap())
            .collect();
        leave_out.sort();
        assert_eq!(leave_out, ["exports/skip2.CR3", "raw/skip.CR3"]);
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
        assert!(lib.root.join("bridge/in/flags-v1.json").exists(), "v1 stays");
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
            fs::read_dir(lib.root.join("bridge/done"))
                .unwrap()
                .count(),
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
        // The same folder, now unfinished: no package.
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
        let rating: i64 = lib.one(
            "SELECT catalog_rating FROM images WHERE id=?",
            [image],
        );
        assert_eq!(rating, 4);
        let label: String = lib.one(
            "SELECT catalog_label FROM images WHERE id=?",
            [image],
        );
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
        let job =
            i64::try_from(out["jobId"].as_i64().unwrap()).unwrap_or(0);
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
    /// own Lua validation (`/tmp/opencode/lrcull-roundtrip/validate.lua`
    /// beside this note in the run report).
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
        let value: Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            value["exe"],
            r"C:\Users\Jürgen Müller\Conrod & Co [beta]\Conrod.exe"
        );
        let path = write_app_json(lib.d(), r"\\?\UNC\server\share\Conrod.exe", "2.0.0").unwrap();
        let value: Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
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
            assert_eq!(request["photoCount"], 1);
        }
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
    fn lightroom_import_leaves_requests_alone() {
        let lib = Lib::new("lr-import-leaves-requests");
        let folder = lib.root.to_string_lossy().into_owned();
        let path = put_request(&lib, "req-keep", import_request(json!([]), &folder));
        let out = lib.run("lightroom_import", json!({"jobId": lib.job})).unwrap();
        assert!(path.exists(), "the request is still waiting");
        assert_eq!(out["failed"], 0);
    }
}
