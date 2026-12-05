//! Model updates: noticing that the Spotter or the Decider has a newer build on
//! Hugging Face, and installing it safely.
//!
//! The check lists the two public repositories (`GET /api/models/<repo>/tree/main`,
//! anonymous, nothing but the URL) and compares them with the files on this PC
//! (see [`conrod_core::model_updates`]). It runs once a day in the background
//! when `check_model_updates` is on, never during a scan, and on "Check now".
//! The answer is kept in `<data>/models/.updates.json`.
//!
//! The local hashes come from `<data>/models/.installed.json`: written when an
//! install verifies a file, and filled once in the background for files that
//! were installed before, keyed by name, size and modified time.
//!
//! An update downloads beside the old files, is verified against the upstream
//! SHA-256, and only then takes over: a same-name file in one rename, a new name
//! through the pointer file (`models/current.json`, see
//! [`conrod_core::models::find`]). Superseded files are deleted afterwards, and
//! never while a scan or a read is running.

use crate::desktop::Desktop;
use crate::lock;
use crate::setup;
use conrod_core::model_size::{self, ModelSize, SizedModel};
use conrod_core::model_updates::{self as mu, Installed, Kind, ModelUpdate, Tracked};
use conrod_core::models;
use conrod_core::settings::{data_root, Settings};
use conrod_io::assets::{self, Asset};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The operation key while an update downloads (cancel_operation stops it).
pub const OPERATION: &str = "Updating models";
const STATE_FILE: &str = ".updates.json";
const HASHES_FILE: &str = ".installed.json";
/// The listing is small: a slow answer is no answer.
const TIMEOUT: Duration = Duration::from_secs(15);
/// Start-up comes first: the first background look waits this long.
const FIRST_LOOK: Duration = Duration::from_secs(90);
/// How often the background thread wakes to see whether a check is due.
const TICK: Duration = Duration::from_secs(10 * 60);

/// Where the repository listing comes from: Hugging Face in the app, a fixture
/// in the tests.
pub trait Fetch {
    fn get(&self, url: &str) -> Result<String, String>;
}

/// The real listing: one anonymous GET to huggingface.co.
pub struct HuggingFace;

impl Fetch for HuggingFace {
    fn get(&self, url: &str) -> Result<String, String> {
        assets::fetch_text(url, TIMEOUT)
    }
}

/// The last check's answer and what an install left to tidy.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// The last check that got an answer (seconds since 1970).
    pub checked_at: Option<u64>,
    /// The last attempt, answered or not.
    pub tried_at: Option<u64>,
    pub updates: Vec<ModelUpdate>,
    /// Why the last attempt failed, if it did.
    pub error: Option<String>,
    /// Whether the last attempt was "Check now": only its failure is shown.
    pub manual: bool,
    /// The last update installed, for "Updated to ...".
    pub updated: Option<Updated>,
    /// Superseded files that could not be deleted yet (a scan was running).
    pub cleanup: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Updated {
    pub model: String,
    pub name: String,
    pub to: String,
    pub at: u64,
}

impl State {
    /// Updates worth a dot: changed or newer models, not variants.
    pub fn waiting(&self) -> usize {
        self.updates.iter().filter(|u| u.waiting()).count()
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn models_dir() -> PathBuf {
    data_root().join("models")
}

/// Write `text` beside `path` and rename it over, so a reader never sees half.
fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let staged = path.with_extension("tmp");
    std::fs::write(&staged, text)?;
    std::fs::rename(&staged, path)
}

// ── the remembered answer ────────────────────────────────────────────────

fn state_cell() -> &'static Mutex<Option<(PathBuf, State)>> {
    static CELL: OnceLock<Mutex<Option<(PathBuf, State)>>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(None))
}

fn load_state(dir: &Path) -> State {
    std::fs::read_to_string(dir.join(STATE_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save_state(dir: &Path, state: &State) {
    if let Ok(text) = serde_json::to_string_pretty(state) {
        let _ = write_atomic(&dir.join(STATE_FILE), &text);
    }
}

/// The remembered state for this data folder (read from disk once).
pub fn state() -> State {
    let dir = models_dir();
    let mut cell = lock(state_cell());
    match cell.as_ref() {
        Some((at, state)) if *at == dir => state.clone(),
        _ => {
            let state = load_state(&dir);
            *cell = Some((dir, state.clone()));
            state
        }
    }
}

/// Change the remembered state and write it to disk.
fn change_state(edit: impl FnOnce(&mut State)) -> State {
    let dir = models_dir();
    let mut cell = lock(state_cell());
    let mut state = match cell.take() {
        Some((at, state)) if at == dir => state,
        _ => load_state(&dir),
    };
    edit(&mut state);
    save_state(&dir, &state);
    *cell = Some((dir, state.clone()));
    state
}

// ── local hashes ─────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Record {
    size: u64,
    mtime: u64,
    sha256: String,
}

fn hashes_lock() -> &'static Mutex<()> {
    static LOCK: Mutex<()> = Mutex::new(());
    &LOCK
}

/// (size, modified time in seconds): what says a hashed file is still the same.
fn stamp(path: &Path) -> Option<(u64, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((meta.len(), mtime.as_secs()))
}

fn read_hashes(dir: &Path) -> BTreeMap<String, Record> {
    std::fs::read_to_string(dir.join(HASHES_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn file_name(path: &Path) -> Option<String> {
    path.file_name().map(|n| n.to_string_lossy().into_owned())
}

/// The recorded hash of `path`, if the file is still the one that was hashed.
pub fn known_hash(dir: &Path, path: &Path) -> Option<String> {
    let name = file_name(path)?;
    let (size, mtime) = stamp(path)?;
    let _guard = lock(hashes_lock());
    read_hashes(dir)
        .get(&name)
        .filter(|r| r.size == size && r.mtime == mtime)
        .map(|r| r.sha256.clone())
}

/// Record that `path` (as it is on disk now) has this SHA-256.
pub fn remember_hash(dir: &Path, path: &Path, sha256: &str) {
    let (Some(name), Some((size, mtime))) = (file_name(path), stamp(path)) else {
        return;
    };
    let _guard = lock(hashes_lock());
    let mut records = read_hashes(dir);
    records.insert(
        name,
        Record {
            size,
            mtime,
            sha256: sha256.to_ascii_lowercase(),
        },
    );
    if let Ok(text) = serde_json::to_string_pretty(&records) {
        let _ = write_atomic(&dir.join(HASHES_FILE), &text);
    }
}

/// A manifest install just verified this file: keep its hash so the update
/// check never has to read it again.
pub fn record_install(asset: &Asset) {
    if asset.extract {
        return;
    }
    let dir = asset.folder();
    remember_hash(&dir, &dir.join(&asset.name), &asset.sha256);
}

/// The file's hash: remembered, else read once and remembered.
fn hash_of(dir: &Path, path: &Path, stop: &AtomicBool) -> Option<String> {
    if let Some(known) = known_hash(dir, path) {
        return Some(known);
    }
    let sha256 = assets::sha256_file(path, stop).ok()?;
    remember_hash(dir, path, &sha256);
    Some(sha256)
}

/// What is on this PC for one model, when both of its files are.
fn installed(dir: &Path, model: &Tracked, stop: &AtomicBool) -> Option<Installed> {
    let weights = models::find(model.weights)?;
    let mmproj = models::find(model.mmproj)?;
    Some(Installed {
        weights: file_name(&weights)?,
        mmproj: file_name(&mmproj)?,
        weights_sha256: hash_of(dir, &weights, stop),
        mmproj_sha256: hash_of(dir, &mmproj, stop),
        extra: smaller_files(model),
    })
}

/// The Smaller build's files of this model that are on this PC.
fn smaller_files(model: &Tracked) -> Vec<String> {
    let Some(sized) = SizedModel::parse(model.id) else {
        return Vec::new();
    };
    let variant = sized.variant(ModelSize::Small);
    [
        (variant.weights_role, variant.weights),
        (variant.mmproj_role, variant.mmproj),
    ]
    .into_iter()
    .filter_map(|(role, name)| models::find_role(role, name))
    .filter_map(|path| file_name(&path))
    .collect()
}

// ── the check ────────────────────────────────────────────────────────────

static CHECKING: AtomicBool = AtomicBool::new(false);

/// Holds the one check that may run; dropping it lets the next one start.
pub struct Checking(());

impl Drop for Checking {
    fn drop(&mut self) {
        CHECKING.store(false, Ordering::Release);
    }
}

fn claim() -> Option<Checking> {
    if CHECKING.swap(true, Ordering::AcqRel) {
        None
    } else {
        Some(Checking(()))
    }
}

/// Ask each installed model's repository and compare. One repository that
/// cannot be reached does not hide another's news; all of them failing is an
/// error. Nothing installed asks nothing.
pub fn check_with(
    fetch: &dyn Fetch,
    have: &[(Tracked, Installed)],
) -> Result<Vec<ModelUpdate>, String> {
    let mut found = Vec::new();
    let mut errors = Vec::new();
    for (model, installed) in have {
        let listing = fetch
            .get(&mu::tree_url(model.repo))
            .and_then(|text| mu::parse_tree(&text));
        match listing {
            Ok(remote) => found.extend(mu::compare(model, installed, &remote)),
            Err(e) => errors.push(e),
        }
    }
    if !errors.is_empty() && errors.len() == have.len() {
        return Err(format!(
            "Could not reach Hugging Face to check for model updates ({}).",
            errors.join("; ")
        ));
    }
    Ok(found)
}

/// Run one check now and remember its answer.
fn run_check(_turn: Checking, fetch: &dyn Fetch, manual: bool, now: u64) -> State {
    let dir = models_dir();
    let stop = AtomicBool::new(false);
    let have: Vec<(Tracked, Installed)> = mu::TRACKED
        .iter()
        .filter_map(|model| installed(&dir, model, &stop).map(|i| (*model, i)))
        .collect();
    let answer = check_with(fetch, &have);
    change_state(|state| {
        state.tried_at = Some(now);
        state.manual = manual;
        match answer {
            Ok(updates) => {
                state.checked_at = Some(now);
                state.updates = updates;
                state.error = None;
            }
            Err(e) => state.error = Some(e),
        }
    })
}

/// "Check now": runs in the background and answers at once. The card polls
/// `models_status`, whose `updates.checking` stays true until it is done.
pub fn check_now(d: &Arc<Desktop>) -> Result<Value, String> {
    let Some(turn) = claim() else {
        return Ok(json!({"checking": true}));
    };
    let desktop = d.clone();
    std::thread::spawn(move || {
        let after = run_check(turn, &HuggingFace, true, now_secs());
        announce(&desktop, &after);
    });
    Ok(json!({"checking": true}))
}

/// One line in the activity log when an update waits, which also wakes the
/// window's status (and its Settings dot).
fn announce(d: &Desktop, state: &State) {
    for update in state.updates.iter().filter(|u| u.waiting()) {
        d.hub
            .note(format!("A newer {} is ready to download.", update.name));
    }
    if state.waiting() == 0 {
        d.hub.note("Model update check finished.");
    }
}

/// One wake of the background thread: tidy what an update left, then check
/// when the setting is on, nothing is scanning and a day has passed. Returns
/// whether it checked.
pub(crate) fn background_tick(d: &Desktop, fetch: &dyn Fetch, now: u64) -> bool {
    tidy(d);
    let enabled = lock(&d.settings).check_model_updates;
    if !should_check(enabled, d.scanning(), &state(), now) {
        return false;
    }
    let Some(turn) = claim() else {
        return false;
    };
    let after = run_check(turn, fetch, false, now);
    if after.waiting() > 0 {
        announce(d, &after);
    }
    true
}

/// Whether a background wake checks: the setting is on, nothing is scanning,
/// and the last answer is a day old (or a failure is old enough to retry).
fn should_check(enabled: bool, scanning: bool, last: &State, now: u64) -> bool {
    enabled && !scanning && mu::check_due(last.checked_at, last.tried_at, now)
}

/// The once-a-day check, off the start-up path. Failures are silent: they are
/// remembered, and shown only after a "Check now".
pub fn start_background(d: &Arc<Desktop>) {
    let desktop = d.clone();
    let _ = std::thread::Builder::new()
        .name("model-updates".into())
        .spawn(move || {
            std::thread::sleep(FIRST_LOOK);
            while !desktop.quit_requested() {
                background_tick(&desktop, &HuggingFace, now_secs());
                std::thread::sleep(TICK);
            }
        });
}

/// What the Settings card and the window need: the remembered answer, whether
/// a check is running, and whether the daily check is on.
pub fn snapshot(settings: &Settings) -> Value {
    let state = state();
    let error = if state.manual {
        state.error.clone()
    } else {
        None
    };
    json!({
        "enabled": settings.check_model_updates,
        "checking": CHECKING.load(Ordering::Acquire),
        "checkedAt": state.checked_at,
        "error": error,
        "updates": state.updates,
        "waiting": state.waiting(),
        "updated": state.updated,
    })
}

/// How many updates wait, for the status payload's Settings dot.
pub fn waiting() -> usize {
    state().waiting()
}

// ── installing ───────────────────────────────────────────────────────────

/// Whether a scan, a read or a download is running.
fn activity(d: &Desktop) -> (bool, bool, bool) {
    let scanning = d.scanning();
    let ops = lock(&d.operations);
    let reading = ops
        .keys()
        .any(|k| k.starts_with("Identifying") || k.starts_with("Rerunning identify"));
    let downloading = ops.contains_key("Installing models") || ops.contains_key(OPERATION);
    (scanning, reading, downloading)
}

/// Install one offered update in the background. Refused, with the reason in
/// plain words, while a scan, a read or another download is running.
pub fn install(d: &Arc<Desktop>, id: &str) -> Result<Value, String> {
    let (scanning, reading, downloading) = activity(d);
    if let Some(why) = mu::busy_reason(scanning, reading, downloading) {
        return Err(why.to_string());
    }
    let update = state()
        .updates
        .into_iter()
        .find(|u| u.id == id)
        .ok_or("That update is no longer offered. Check again for the latest.")?;
    let flag = {
        let mut ops = lock(&d.operations);
        if ops.contains_key(OPERATION) || ops.contains_key("Installing models") {
            return Err(mu::busy_reason(false, false, true)
                .unwrap_or_default()
                .to_string());
        }
        let flag = Arc::new(AtomicBool::new(false));
        ops.insert(OPERATION.to_string(), flag.clone());
        flag
    };
    let desktop = d.clone();
    let row = progress_row(&update);
    std::thread::spawn(move || {
        let outcome = apply(&desktop, &update, &flag, &models_dir());
        lock(&desktop.operations).remove(OPERATION);
        match outcome {
            Ok(()) => setup::progress_done(),
            Err(e) if e == "stopped" => setup::progress_done(),
            Err(e) => setup::progress_error(&row, &e),
        }
    });
    Ok(json!({"operation": OPERATION, "id": id, "progressId": progress_row_of(id)}))
}

/// The install tracker row an update reports against (`update:spotter`).
fn progress_row(update: &ModelUpdate) -> String {
    format!("update:{}", update.model)
}

fn progress_row_of(id: &str) -> String {
    format!("update:{}", id.split(':').next().unwrap_or(id))
}

/// Let go of the models so the next use loads the new files.
fn release_models() {
    crate::builtin_vlm::service().unload();
    crate::decider::service().unload();
}

/// Download, verify and switch. Every early return leaves the old model in use.
fn apply(d: &Desktop, update: &ModelUpdate, stop: &AtomicBool, dir: &Path) -> Result<(), String> {
    let model = mu::tracked(&update.model)
        .ok_or_else(|| format!("{} is not a model Conrod updates.", update.name))?;
    let before = [
        models::current_name(model.weights),
        models::current_name(model.mmproj),
    ];
    let row = progress_row(update);
    let total = update.total_bytes.max(1);
    setup::progress_begin(&row, total);
    let task = d.hub.start(format!("Updating {}", update.name), 100);
    // A same-name file is replaced in place: nothing may hold it open.
    if update.kind == Kind::Changed {
        release_models();
    }
    let mut offset = 0u64;
    for file in &update.files {
        if !mu::plain_file_name(&file.name) || !mu::is_sha256(&file.sha256) {
            let why = format!("{} is not a file Conrod can install.", file.name);
            task.fail(why.clone());
            return Err(why);
        }
        let asset = Asset {
            name: file.name.clone(),
            dest: "models".into(),
            extract: false,
            sha256: file.sha256.to_ascii_lowercase(),
            size: file.size,
            sources: vec![file.url.clone()],
            optional: true,
            strip: 0,
            os: None,
            pack: None,
        };
        let mut report = |done: u64, _: u64| {
            let sofar = offset.saturating_add(done);
            task.progress(sofar.saturating_mul(100) / total, 100);
            setup::progress_note(&row, sofar, total);
        };
        let result = assets::install_revision(&asset, &asset.sources, dir, stop, &mut report);
        match result {
            Ok(path) => remember_hash(dir, &path, &asset.sha256),
            Err(e) if e == "stopped" => {
                task.cancel();
                return Err(e);
            }
            Err(e) => {
                task.fail(e.clone());
                return Err(e);
            }
        }
        offset = offset.saturating_add(file.size);
    }
    if update.kind != Kind::Changed {
        let path = models::pointer_path();
        let mut roles = models::read_pointer(&path);
        for file in &update.files {
            roles.insert(file.role.clone(), file.name.clone());
        }
        if let Err(e) = models::write_pointer(&path, &roles) {
            let why = format!("Could not switch to the new model: {e}");
            task.fail(why.clone());
            return Err(why);
        }
    }
    release_models();
    // The Smaller build installs beside the Best one: nothing is superseded.
    let adds_size = update.adds_size();
    let fresh: Vec<&str> = update.files.iter().map(|f| f.name.as_str()).collect();
    let superseded: Vec<String> = before
        .into_iter()
        .filter(|name| !adds_size && !fresh.contains(&name.as_str()))
        .collect();
    let (scanning, reading, _) = activity(d);
    let leftover: Vec<String> = if scanning || reading {
        superseded
    } else {
        superseded
            .into_iter()
            .filter(|name| !remove_superseded(dir, name))
            .collect()
    };
    change_state(|state| {
        // Every offer for this model was measured against the old files. An
        // added size changed nothing else, so only its own offer goes.
        if adds_size {
            state.updates.retain(|u| u.id != update.id);
        } else {
            state.updates.retain(|u| u.model != update.model);
        }
        state.updated = Some(Updated {
            model: update.model.clone(),
            name: update.name.clone(),
            to: update.to.clone(),
            at: now_secs(),
        });
        for name in leftover {
            if !state.cleanup.contains(&name) {
                state.cleanup.push(name);
            }
        }
    });
    task.finish();
    d.hub
        .note(format!("Updated {} to {}.", update.name, update.to));
    Ok(())
}

/// Whether a file is what some model uses right now, in either size (the
/// Spotter's sizes share a projector, so an update to Best must not delete it).
fn in_use(name: &str) -> bool {
    let tracked = mu::TRACKED
        .iter()
        .any(|m| models::current_name(m.weights) == name || models::current_name(m.mmproj) == name);
    // A size counts only while both of its files are on disk.
    let named = |path: &Path| file_name(path).as_deref() == Some(name);
    let sized = model_size::all_variants()
        .filter_map(models::variant_files)
        .any(|(weights, mmproj)| named(&weights) || named(&mmproj));
    tracked || sized
}

/// Delete one superseded file from the data folder's models (never a bundled
/// copy). True when it is gone, or must stay because it is in use again.
fn remove_superseded(dir: &Path, name: &str) -> bool {
    if !mu::plain_file_name(name) || in_use(name) {
        return true;
    }
    match std::fs::remove_file(dir.join(name)) {
        Ok(()) => true,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

/// Delete what an earlier update could not, once nothing is scanning or reading.
pub fn tidy(d: &Desktop) {
    if state().cleanup.is_empty() {
        return;
    }
    let (scanning, reading, _) = activity(d);
    if scanning || reading {
        return;
    }
    let dir = models_dir();
    change_state(|state| state.cleanup.retain(|name| !remove_superseded(&dir, name)));
}

/// A reader pack was removed: its files may be a newer build the pointer
/// names. Delete those too and drop their roles, so the pack really is gone.
pub fn forget_pack_files(names: &[&str]) {
    let roles: Vec<&str> = names.iter().copied().filter_map(models::role_of).collect();
    forget_roles(&roles);
}

/// Drop these pointer roles and delete the newer builds they named.
pub fn forget_roles(names: &[&str]) {
    let path = models::pointer_path();
    let mut roles = models::read_pointer(&path);
    let dir = models_dir();
    let mut changed = false;
    for role in names {
        if let Some(file) = roles.remove(*role) {
            changed = true;
            if mu::plain_file_name(&file) {
                let _ = std::fs::remove_file(dir.join(&file));
            }
        }
    }
    if changed {
        let _ = models::write_pointer(&path, &roles);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Answers each URL from fixtures and records what was asked.
    struct Fixture {
        answers: Vec<(String, Result<String, String>)>,
        asked: RefCell<Vec<String>>,
    }

    impl Fetch for Fixture {
        fn get(&self, url: &str) -> Result<String, String> {
            self.asked.borrow_mut().push(url.to_string());
            self.answers
                .iter()
                .find(|(u, _)| u == url)
                .map(|(_, answer)| answer.clone())
                .unwrap_or_else(|| Err("404".into()))
        }
    }

    fn sha(c: char) -> String {
        c.to_string().repeat(64)
    }

    fn listing(files: &[(&str, char, u64)]) -> String {
        let entries: Vec<String> = files
            .iter()
            .map(|(path, c, size)| {
                format!(
                    r#"{{"type":"file","path":"{path}","size":{size},"lfs":{{"oid":"{}","size":{size}}}}}"#,
                    sha(*c)
                )
            })
            .collect();
        format!("[{}]", entries.join(","))
    }

    fn installed_spotter() -> (Tracked, Installed) {
        (
            *mu::tracked("spotter").unwrap(),
            Installed {
                weights: models::SPOTTER.into(),
                mmproj: models::SPOTTER_MMPROJ.into(),
                weights_sha256: Some(sha('a')),
                mmproj_sha256: Some(sha('b')),
                extra: Vec::new(),
            },
        )
    }

    #[test]
    fn the_check_asks_only_the_repository_and_returns_typed_updates() {
        let spotter = installed_spotter();
        let url = mu::tree_url(spotter.0.repo);
        let fixture = Fixture {
            answers: vec![(
                url.clone(),
                Ok(listing(&[
                    (models::SPOTTER, 'c', 2_000),
                    (models::SPOTTER_MMPROJ, 'b', 800),
                ])),
            )],
            asked: RefCell::new(Vec::new()),
        };
        let found = check_with(&fixture, &[spotter]).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, Kind::Changed);
        assert_eq!(*fixture.asked.borrow(), vec![url]);
        assert!(fixture.asked.borrow()[0].starts_with("https://huggingface.co/api/models/"));
        // Nothing installed: nothing is asked.
        let quiet = Fixture {
            answers: vec![],
            asked: RefCell::new(Vec::new()),
        };
        assert!(check_with(&quiet, &[]).unwrap().is_empty());
        assert!(quiet.asked.borrow().is_empty());
    }

    #[test]
    fn an_unreachable_hugging_face_is_an_error_but_one_answer_is_enough() {
        let spotter = installed_spotter();
        let decider = (
            *mu::tracked("decider").unwrap(),
            Installed {
                weights: models::DECIDER_2B.into(),
                mmproj: models::DECIDER_2B_MMPROJ.into(),
                weights_sha256: Some(sha('d')),
                mmproj_sha256: Some(sha('e')),
                extra: Vec::new(),
            },
        );
        let down = Fixture {
            answers: vec![],
            asked: RefCell::new(Vec::new()),
        };
        let err = check_with(&down, &[spotter.clone(), decider.clone()]).unwrap_err();
        assert!(err.contains("Could not reach Hugging Face"), "{err}");
        let half = Fixture {
            answers: vec![(
                mu::tree_url(decider.0.repo),
                Ok(listing(&[(models::DECIDER_2B, 'd', 2_000)])),
            )],
            asked: RefCell::new(Vec::new()),
        };
        assert!(check_with(&half, &[spotter, decider]).unwrap().is_empty());
    }

    #[test]
    fn a_hash_is_remembered_for_the_same_file_only() {
        let dir = std::env::temp_dir().join(format!("conrod-hashes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("m.gguf");
        std::fs::write(&file, b"GGUF one").unwrap();
        assert_eq!(known_hash(&dir, &file), None);
        let stop = AtomicBool::new(false);
        let first = hash_of(&dir, &file, &stop).unwrap();
        assert_eq!(first, assets::sha256_file(&file, &stop).unwrap());
        assert_eq!(known_hash(&dir, &file), Some(first.clone()));
        // A different size is a different file: the record no longer applies.
        std::fs::write(&file, b"GGUF two, longer").unwrap();
        assert_eq!(known_hash(&dir, &file), None);
        let second = hash_of(&dir, &file, &stop).unwrap();
        assert_ne!(first, second);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_state_counts_only_changed_and_newer_models_as_waiting() {
        let offer = |kind: Kind| ModelUpdate {
            id: format!("spotter:{kind:?}"),
            model: "spotter".into(),
            kind,
            name: "Conrod Spotter".into(),
            from: "v4-q8_0".into(),
            to: "v5-q8_0".into(),
            files: vec![],
            total_bytes: 0,
        };
        let state = State {
            updates: vec![
                offer(Kind::Changed),
                offer(Kind::NewerVersion),
                offer(Kind::NewVariant),
            ],
            ..State::default()
        };
        assert_eq!(state.waiting(), 2);
        let text = serde_json::to_string(&state).unwrap();
        assert!(text.contains("\"newer_version\""), "{text}");
        let back: State = serde_json::from_str(&text).unwrap();
        assert_eq!(back, state);
        // An older or broken file reads as nothing remembered.
        let empty: State = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, State::default());
    }

    #[test]
    fn an_update_is_refused_in_plain_words_while_photos_are_being_read() {
        let lib = crate::testkit::Lib::new("update-busy");
        let d = lib.d();
        lock(&d.operations).insert(
            format!("Identifying:{}", lib.job),
            Arc::new(AtomicBool::new(false)),
        );
        let err = install(d, "spotter:newer:v5-q8_0:eeeeeeeeeeee").unwrap_err();
        assert!(err.contains("reading photos"), "{err}");
        lock(&d.operations).clear();
        lock(&d.operations).insert(
            "Installing models".to_string(),
            Arc::new(AtomicBool::new(false)),
        );
        let err = install(d, "spotter:newer:v5-q8_0:eeeeeeeeeeee").unwrap_err();
        assert!(err.contains("Another download"), "{err}");
        lock(&d.operations).clear();
        // Idle, but nothing by that id is offered.
        let err = install(d, "spotter:newer:v5-q8_0:eeeeeeeeeeee").unwrap_err();
        assert!(err.contains("no longer offered"), "{err}");
    }

    #[test]
    fn the_background_check_waits_for_the_setting_a_quiet_pc_and_a_day() {
        let t0 = 1_800_000_000;
        let never = State::default();
        assert!(should_check(true, false, &never, t0), "never checked");
        assert!(
            !should_check(false, false, &never, t0),
            "the setting is off"
        );
        assert!(!should_check(true, true, &never, t0), "a scan is running");
        let answered = State {
            checked_at: Some(t0),
            tried_at: Some(t0),
            ..State::default()
        };
        assert!(!should_check(true, false, &answered, t0 + 3_600));
        assert!(!should_check(
            true,
            false,
            &answered,
            t0 + mu::CHECK_EVERY_SECS - 1
        ));
        assert!(should_check(
            true,
            false,
            &answered,
            t0 + mu::CHECK_EVERY_SECS
        ));
        // A failed attempt after that waits before trying again.
        let failed = State {
            tried_at: Some(t0 + mu::CHECK_EVERY_SECS),
            error: Some("offline".into()),
            ..answered
        };
        assert!(!should_check(
            true,
            false,
            &failed,
            t0 + mu::CHECK_EVERY_SECS + 60
        ));
        assert!(should_check(
            true,
            false,
            &failed,
            t0 + mu::CHECK_EVERY_SECS + mu::RETRY_AFTER_SECS
        ));
    }

    #[test]
    fn progress_rows_name_the_model() {
        assert_eq!(
            progress_row_of("spotter:newer:v5-q8_0:eeeeeeeeeeee"),
            "update:spotter"
        );
    }
}
