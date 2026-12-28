//! Integration with Greycard (`greycard` CLI and `greycard-ui` viewer).
//!
//! `status()` checks `greycard --version` with a bounded wait and locates
//! `greycard-ui` without ever spawning the GUI binary.
//!
//! Applying a preset (`greycard presets --apply`) is an explicit ask only:
//! nothing here runs during an import or scan. The CLI writes one history step
//! (`Preset: <name>`) to each file's `.gcd` sidecar, which this module never
//! reads; whether a file already carries an edit is asked of the CLI itself
//! (`greycard presets <files>`), never parsed from `.gcd`.
//!
//! Lightroom develop presets are deliberately not applied anywhere: the
//! Conrod Bridge plug-in only carries rating, pick, label and keywords, and
//! intentionally never touches develop settings (see the `Photo` package in
//! `lightroom.rs`), so there is no plug-in path to lay a develop preset over
//! files. Greycard presets go through the Greycard CLI alone.

use crate::commands::GreycardApplyPresetArgs;
use crate::desktop::{Desktop, Result};
use crate::lock;
use conrod_core::tasks::{Task, TaskHub};
use rusqlite::params_from_iter;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const VERSION_TIMEOUT: Duration = Duration::from_secs(3);

/// Availability of the Greycard CLI and desktop viewer on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GreycardStatus {
    pub cli_found: bool,
    pub cli_version: String,
    pub ui_found: bool,
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

fn find_in(binary: &str, dirs: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    #[cfg(windows)]
    let names = ["", ".exe", ".cmd", ".bat"].map(|ending| format!("{binary}{ending}"));
    #[cfg(not(windows))]
    let names = [binary.to_string()];
    dirs.into_iter()
        .filter(|dir| !dir.as_os_str().is_empty())
        .flat_map(|dir| names.clone().map(|name| dir.join(name)))
        .find(|candidate| is_executable_file(candidate))
}

/// Where Greycard's own installers put its programs. An app started from the
/// desktop often has a shorter `PATH` than a terminal has.
fn usual_places() -> Vec<PathBuf> {
    let under = |base: &str, rest: &str| {
        let base = std::env::var_os(base).filter(|base| !base.is_empty())?;
        Some(PathBuf::from(base).join(rest))
    };
    #[cfg(target_os = "windows")]
    let places = [under("LOCALAPPDATA", "Programs/greycard")];
    #[cfg(target_os = "macos")]
    let places = [
        Some(PathBuf::from("/Applications/greycard.app/Contents/MacOS")),
        under("HOME", "Applications/greycard.app/Contents/MacOS"),
        under("HOME", ".local/bin"),
        Some(PathBuf::from("/opt/homebrew/bin")),
        Some(PathBuf::from("/usr/local/bin")),
    ];
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let places = [under("HOME", ".local/bin")];
    places.into_iter().flatten().collect()
}

fn find(binary: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    find_in(binary, std::env::split_paths(&path).chain(usual_places()))
}

/// Whether Greycard is on this computer, by a look at the disk alone.
pub(crate) fn found() -> bool {
    find("greycard").or_else(|| find("greycard-ui")).is_some()
}

fn run_version_bounded(binary: &Path) -> Option<String> {
    let mut child = Command::new(binary)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + VERSION_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let output = child.wait_with_output().ok()?;
                let stdout = String::from_utf8_lossy(&output.stdout);
                let stderr = String::from_utf8_lossy(&output.stderr);
                let line = stdout
                    .lines()
                    .chain(stderr.lines())
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .unwrap_or_default()
                    .to_string();
                return Some(line);
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Check whether the `greycard` CLI and `greycard-ui` are installed.
pub fn status() -> GreycardStatus {
    let ui_found = find("greycard-ui").is_some();
    let (cli_found, cli_version) = match find("greycard").and_then(|p| run_version_bounded(&p)) {
        Some(version) => (true, version),
        None => (false, String::new()),
    };
    GreycardStatus {
        cli_found,
        cli_version,
        ui_found,
    }
}

/// Have Greycard's library look at these folders again (`greycard library
/// index`), without their subfolders.
fn index(folders: &[PathBuf]) -> Result<()> {
    let program = find("greycard").ok_or("The greycard command is not on this computer")?;
    let output = Command::new(program)
        .args(["library", "index"])
        .args(folders)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Could not run greycard: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    let said = [output.stderr, output.stdout]
        .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_string())
        .into_iter()
        .find(|text| !text.is_empty());
    Err(said.unwrap_or_else(|| format!("greycard stopped with {}", output.status)))
}

/// Tell Greycard's library of the folders whose files were just written.
/// Nobody waits for it; when it fails, a task says so.
pub(crate) fn follow(hub: &TaskHub, folders: Vec<PathBuf>) {
    let hub = hub.clone();
    std::thread::spawn(move || {
        if let Err(e) = index(&folders) {
            hub.start("Updating Greycard", 0).fail(e);
        }
    });
}

/// Open a photo or a folder in `greycard-ui`: in the window that is open, if one
/// is. Any flag would start another beside it.
pub fn open_in_ui(path: &Path) -> Result<()> {
    if !path.exists() {
        return Err(format!("Path does not exist: {}", path.display()));
    }
    let program = find("greycard-ui").ok_or("Greycard is not on this computer")?;
    let mut child = Command::new(program)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not start Greycard: {e}"))?;
    // Unix keeps a finished child until somebody asks after it.
    std::thread::spawn(move || child.wait());
    Ok(())
}

// ---- presets: list, detect edits, apply ----------------------------------
//
// The greycard CLI (0.13.1) surface used here, all parsed as text; the `.gcd`
// sidecar schema is never read or written by Conrod:
//
// - `greycard presets` prints `store <dir>` then one row per preset:
//   `<name>  <sections> (<abs path>.gcp)`. Names may have spaces and run
//   longer than the name column, so the exact name is read from the `.gcp`
//   JSON (`name`) when the file can be read; the row text is only a fallback.
// - `greycard presets FILE...` prints `no sidecar <file>`, or `sidecar <file>`
//   followed by `original  N state(s)`. A file has an edit to protect iff
//   N >= 2; ratings-only meta is the single original state.
// - `greycard presets --apply NAME|PATH FILE...` prints `applied <name> to
//   <file>` or `unchanged <file> has <name> already` per file, and writes one
//   history step. It exits 1 at the first corrupt/newer-schema sidecar and
//   stops, keeping what it already applied, so a failed batch is retried
//   file by file to find the rest. It never skips edited files itself, and a
//   ghost (nonexistent) file would still gain a sidecar, so Conrod checks
//   existence before handing any path over. Production runs never pass
//   `--dir`: the user's own store is the store.

/// One preset from the user's Greycard store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Preset {
    /// The exact name, from the preset file's JSON when it can be read.
    pub name: String,
    /// The `.gcp` path the CLI listed (absolute in the user's store).
    pub path: String,
    /// The sections the CLI row names, as printed. `None` when unknown.
    pub sections: Option<String>,
    /// This is the preset the album remembers.
    pub remembered: bool,
    /// False only for a remembered preset the store no longer lists.
    pub available: bool,
}

/// The store the CLI listed, with its presets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetList {
    pub store: Option<String>,
    pub presets: Vec<Preset>,
}

/// Files per CLI invocation, and the argv characters budgeted for them: the
/// preset apply is handed long absolute paths, and Windows caps a command
/// line far below what a whole album would need.
const PRESET_CHUNK_FILES: usize = 32;
const PRESET_CHUNK_CHARS: usize = 16_000;

fn preset_chunks(files: &[PathBuf]) -> Vec<&[PathBuf]> {
    let mut chunks = Vec::new();
    let mut start = 0;
    let mut chars = 0usize;
    for (at, file) in files.iter().enumerate() {
        let len = file.as_os_str().len() + 1;
        if at > start && (at - start >= PRESET_CHUNK_FILES || chars + len > PRESET_CHUNK_CHARS) {
            chunks.push(&files[start..at]);
            start = at;
            chars = 0;
        }
        chars += len;
    }
    if start < files.len() {
        chunks.push(&files[start..]);
    }
    chunks
}

struct CliRun {
    success: bool,
    stdout: String,
    stderr: String,
}

fn run_cli(binary: &Path, args: &[OsString]) -> Result<CliRun> {
    let output = Command::new(binary)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Could not run greycard: {e}"))?;
    Ok(CliRun {
        success: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// What a failed CLI run said, first line first.
fn cli_error(run: &CliRun) -> String {
    for text in [&run.stderr, &run.stdout] {
        if let Some(line) = text.lines().map(str::trim).find(|l| !l.is_empty()) {
            return line.to_string();
        }
    }
    "greycard failed without saying why".to_string()
}

fn cli() -> Result<PathBuf> {
    find("greycard").ok_or_else(|| "The greycard command is not on this computer".to_string())
}

/// The name a `.gcp` keeps for itself, when the file can be read.
fn exact_preset_name(path: &Path, fallback: &str) -> String {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|v| {
            v.get("name")
                .and_then(Value::as_str)
                .filter(|n| !n.trim().is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| fallback.to_string())
}

/// The sections a preset row prints, as words. Only used to guess where a
/// name ends when the `.gcp` itself cannot be read: a name with spaces and a
/// section list share the row, and neither a fixed column nor a single space
/// separates them once the name outgrows the column.
const SECTION_WORDS: [&str; 7] = [
    "Light",
    "Color",
    "Curves",
    "Color mixer",
    "Black and white",
    "Color grading",
    "Grain",
];

fn fallback_preset_name(label: &str) -> String {
    let end = SECTION_WORDS
        .iter()
        .filter_map(|word| label.find(&format!(" {word}")))
        .min();
    match end {
        Some(at) => label[..at].trim().to_string(),
        None => label.trim().to_string(),
    }
}

/// Parse `greycard presets` output. Pure text: names are the row fallback
/// here and are made exact from each `.gcp` by [`list_presets_with`].
fn parse_preset_list(stdout: &str) -> PresetList {
    let mut list = PresetList {
        store: None,
        presets: Vec::new(),
    };
    for raw in stdout.lines() {
        let line = raw.trim_end();
        if line.trim().is_empty() {
            continue;
        }
        if list.store.is_none() && list.presets.is_empty() {
            if let Some(rest) = line.strip_prefix("store") {
                let rest = rest.trim();
                // The store row is one path and no preset file of its own.
                if !rest.is_empty() && !rest.ends_with(".gcp)") {
                    list.store = Some(rest.to_string());
                    continue;
                }
            }
        }
        let Some(open) = line.rfind(" (") else {
            continue;
        };
        let Some(path) = line[open + 2..].strip_suffix(')') else {
            continue;
        };
        if !path.to_ascii_lowercase().ends_with(".gcp") {
            continue;
        }
        let label = line[..open].trim_end();
        let name = fallback_preset_name(label);
        let sections = label
            .strip_prefix(&name)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        list.presets.push(Preset {
            name,
            path: path.to_string(),
            sections,
            remembered: false,
            available: true,
        });
    }
    list
}

/// List the user's presets through `binary`, with each name read exactly
/// from its `.gcp` file. Production passes no `--dir`: the user's store.
pub fn list_presets_with(binary: &Path) -> Result<PresetList> {
    let run = run_cli(binary, &[OsString::from("presets")])?;
    if !run.success {
        return Err(cli_error(&run));
    }
    let mut list = parse_preset_list(&run.stdout);
    for preset in &mut list.presets {
        preset.name = exact_preset_name(Path::new(&preset.path), &preset.name);
    }
    Ok(list)
}

/// What the CLI says about one file's sidecar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SidecarInfo {
    pub has_sidecar: bool,
    /// States in the original history, when the CLI reported them.
    pub states: Option<u64>,
    /// An edit exists worth protecting: the original holds 2+ states.
    pub has_edit: bool,
}

/// Parse `greycard presets FILE...` output, keyed by the file it names.
fn parse_sidecar_status(stdout: &str) -> BTreeMap<PathBuf, SidecarInfo> {
    let mut out: BTreeMap<PathBuf, SidecarInfo> = BTreeMap::new();
    let mut current: Option<PathBuf> = None;
    for raw in stdout.lines() {
        let line = raw.trim();
        if let Some(path) = line.strip_prefix("no sidecar") {
            let path = PathBuf::from(path.trim());
            out.insert(
                path.clone(),
                SidecarInfo {
                    has_sidecar: false,
                    states: None,
                    has_edit: false,
                },
            );
            current = Some(path);
        } else if let Some(path) = line.strip_prefix("sidecar") {
            let path = PathBuf::from(path.trim());
            out.insert(
                path.clone(),
                SidecarInfo {
                    has_sidecar: true,
                    states: None,
                    has_edit: false,
                },
            );
            current = Some(path);
        } else if line.starts_with("original") {
            if let Some(path) = &current {
                let states = line
                    .split_whitespace()
                    .nth(1)
                    .and_then(|n| n.parse::<u64>().ok());
                if let Some(info) = out.get_mut(path) {
                    info.states = states;
                    info.has_edit = states.is_some_and(|n| n >= 2);
                }
            }
        }
        // Any other line is not a file's verdict and is ignored.
    }
    out
}

/// Ask the CLI which files already carry an edit, in bounded chunks. A chunk
/// the CLI refuses (a corrupt sidecar stops it) falls back to one file at a
/// time so the rest are still answered; failures are per file.
fn detect_edited(
    binary: &Path,
    files: &[PathBuf],
) -> (BTreeMap<PathBuf, SidecarInfo>, Vec<(PathBuf, String)>) {
    let mut infos = BTreeMap::new();
    let mut failures = Vec::new();
    for chunk in preset_chunks(files) {
        let mut args = vec![OsString::from("presets")];
        args.extend(chunk.iter().map(|f| f.as_os_str().to_os_string()));
        match run_cli(binary, &args) {
            Ok(run) if run.success => {
                let parsed = parse_sidecar_status(&run.stdout);
                for file in chunk {
                    match parsed.get(file) {
                        Some(info) => {
                            infos.insert(file.clone(), *info);
                        }
                        None => failures.push((
                            file.clone(),
                            "greycard did not report this file".to_string(),
                        )),
                    }
                }
            }
            Ok(_run) => {
                for file in chunk {
                    match run_cli(
                        binary,
                        &[OsString::from("presets"), file.as_os_str().to_os_string()],
                    ) {
                        Ok(one) if one.success => {
                            match parse_sidecar_status(&one.stdout).get(file) {
                                Some(info) => {
                                    infos.insert(file.clone(), *info);
                                }
                                None => failures.push((
                                    file.clone(),
                                    "greycard did not report this file".to_string(),
                                )),
                            }
                        }
                        Ok(one) => failures.push((file.clone(), cli_error(&one))),
                        Err(e) => failures.push((file.clone(), e)),
                    }
                }
            }
            Err(e) => {
                for file in chunk {
                    failures.push((file.clone(), e.clone()));
                }
            }
        }
    }
    (infos, failures)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ApplyOutcome {
    Applied,
    Unchanged,
}

/// Parse `--apply` output lines for one preset.
fn parse_apply_output(stdout: &str, preset_name: &str) -> Vec<(PathBuf, ApplyOutcome)> {
    let mut out = Vec::new();
    for raw in stdout.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("applied") {
            let rest = rest.trim();
            let path = match rest.strip_prefix(&format!("{preset_name} to ")) {
                Some(p) => p,
                None => match rest.rsplit_once(" to ") {
                    Some((_, p)) => p,
                    None => continue,
                },
            };
            if !path.trim().is_empty() {
                out.push((PathBuf::from(path.trim()), ApplyOutcome::Applied));
            }
        } else if let Some(rest) = line.strip_prefix("unchanged") {
            let rest = rest.trim();
            let suffix = format!(" has {preset_name} already");
            let path = if let Some(p) = rest.strip_suffix(&suffix) {
                p
            } else {
                match rest.rsplit_once(" has ") {
                    Some((p, _)) => p,
                    None => continue,
                }
            };
            if !path.trim().is_empty() {
                out.push((PathBuf::from(path.trim()), ApplyOutcome::Unchanged));
            }
        }
    }
    out
}

/// A preset resolved against the store: its exact name, and the reference to
/// hand the CLI, its absolute `.gcp` path whenever one is known.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ResolvedPreset {
    name: String,
    reference: String,
}

fn same_reference(a: &str, b: &str) -> bool {
    a.replace('\\', "/") == b.replace('\\', "/")
}

fn resolve_preset(wanted: &str, listed: &PresetList) -> Result<ResolvedPreset> {
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return Err("No preset was chosen".to_string());
    }
    for preset in &listed.presets {
        if preset.name == wanted
            || (!preset.path.is_empty() && same_reference(&preset.path, wanted))
        {
            let reference = if preset.path.is_empty() {
                preset.name.clone()
            } else {
                preset.path.clone()
            };
            return Ok(ResolvedPreset {
                name: preset.name.clone(),
                reference,
            });
        }
    }
    let path = Path::new(wanted);
    let is_gcp = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gcp"));
    if is_gcp && path.is_file() {
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let reference = std::fs::canonicalize(path)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| wanted.to_string());
        return Ok(ResolvedPreset {
            name: exact_preset_name(path, &stem),
            reference,
        });
    }
    let store = listed
        .store
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("the greycard preset store");
    Err(format!("No preset called {wanted} in {store}"))
}

/// The counts of one apply, with every per-file failure kept by name.
#[derive(Debug, Default)]
struct ApplyTally {
    applied: usize,
    unchanged: usize,
    failed: Vec<(PathBuf, String)>,
}

/// One single-file `--apply`: its outcome, or why it failed.
fn apply_one(
    binary: &Path,
    preset: &ResolvedPreset,
    file: &Path,
) -> std::result::Result<ApplyOutcome, String> {
    let args: Vec<OsString> = vec![
        OsString::from("presets"),
        OsString::from("--apply"),
        OsString::from(&preset.reference),
        file.as_os_str().to_os_string(),
    ];
    let run = run_cli(binary, &args)?;
    let found = parse_apply_output(&run.stdout, &preset.name)
        .into_iter()
        .find(|(p, _)| p == file)
        .map(|(_, outcome)| outcome);
    match found {
        Some(outcome) => Ok(outcome),
        None if run.success => Err("greycard did not report a result for this file".to_string()),
        None => Err(cli_error(&run)),
    }
}

/// Apply to `files` in bounded chunks. A chunk the CLI stops partway through
/// (its first corrupt sidecar) keeps the results it printed, and each file it
/// never reached is retried on its own, so one bad file never stops the rest.
fn apply_files(
    binary: &Path,
    preset: &ResolvedPreset,
    files: &[PathBuf],
    stop: &AtomicBool,
    progress: &dyn Fn(usize),
) -> ApplyTally {
    let mut tally = ApplyTally::default();
    let mut done = 0usize;
    for chunk in preset_chunks(files) {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let mut args: Vec<OsString> = vec![
            OsString::from("presets"),
            OsString::from("--apply"),
            OsString::from(&preset.reference),
        ];
        args.extend(chunk.iter().map(|f| f.as_os_str().to_os_string()));
        match run_cli(binary, &args) {
            Ok(run) => {
                let outcomes: HashMap<PathBuf, ApplyOutcome> =
                    parse_apply_output(&run.stdout, &preset.name)
                        .into_iter()
                        .collect();
                let mut unreported: Vec<&PathBuf> = Vec::new();
                for file in chunk {
                    match outcomes.get(file) {
                        Some(ApplyOutcome::Applied) => tally.applied += 1,
                        Some(ApplyOutcome::Unchanged) => tally.unchanged += 1,
                        None => unreported.push(file),
                    }
                }
                if run.success {
                    for file in unreported {
                        tally.failed.push((
                            file.clone(),
                            "greycard did not report a result for this file".to_string(),
                        ));
                    }
                } else {
                    // The CLI stopped at its first bad file. The files it
                    // never reached get their own attempt each.
                    for file in unreported {
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        match apply_one(binary, preset, file) {
                            Ok(ApplyOutcome::Applied) => tally.applied += 1,
                            Ok(ApplyOutcome::Unchanged) => tally.unchanged += 1,
                            Err(e) => tally.failed.push((file.clone(), e)),
                        }
                    }
                }
            }
            Err(e) => {
                for file in chunk {
                    tally.failed.push((file.clone(), e.clone()));
                }
            }
        }
        done += chunk.len();
        progress(done);
    }
    tally
}

// ---- scopes: which photos of an album a preset is laid over ---------------

/// The photos one apply works on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PresetScope {
    /// Every effective keeper: a hand pick, or the engine's suggested pick
    /// when its burst has no hand pick (the UI's keeper rule, in SQL).
    Keepers,
    /// The hand picks only (`images.picked`).
    Picked,
    /// Exactly these photos, as the review screen selected them (or the one
    /// photo of a single-photo ask).
    Selected(Vec<i64>),
}

impl PresetScope {
    pub fn word(&self) -> &'static str {
        match self {
            PresetScope::Keepers => "keepers",
            PresetScope::Picked => "picked",
            PresetScope::Selected(_) => "selected",
        }
    }
}

/// The scope a command names. Word spellings are forgiving (`all` and
/// `suggested_keepers` both mean every suggested keeper); a missing scope
/// follows an `imageId`/`imageIds` when one is given and keepers otherwise.
pub(crate) fn preset_scope(
    scope: Option<&str>,
    image_ids: &[i64],
    image_id: Option<i64>,
) -> Result<PresetScope> {
    let word = scope
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .replace('-', "_");
    match word.as_str() {
        "keepers" | "keeper" | "all" | "all_keepers" | "suggested" | "suggested_keepers" => {
            Ok(PresetScope::Keepers)
        }
        "picked" | "hand_picked" | "hand_picks" => Ok(PresetScope::Picked),
        "selected" | "selection" => {
            if image_ids.is_empty() {
                return Err("No photos are selected".to_string());
            }
            Ok(PresetScope::Selected(image_ids.to_vec()))
        }
        "single" | "photo" | "image" => {
            let id = image_id
                .or_else(|| image_ids.first().copied())
                .ok_or_else(|| "A single-photo preset needs a photo".to_string())?;
            Ok(PresetScope::Selected(vec![id]))
        }
        "" => {
            if let Some(id) = image_id {
                Ok(PresetScope::Selected(vec![id]))
            } else if !image_ids.is_empty() {
                Ok(PresetScope::Selected(image_ids.to_vec()))
            } else {
                Ok(PresetScope::Keepers)
            }
        }
        other => Err(format!(
            "Unknown preset scope {other:?}; use keepers, picked or selected"
        )),
    }
}

/// The files a scope resolves to, in album order, and the selected photo ids
/// that are not in this album at all.
pub(crate) struct ScopedFiles {
    pub files: Vec<PathBuf>,
    pub missing_ids: Vec<i64>,
}

pub(crate) fn resolve_scope_files(
    d: &Desktop,
    job: i64,
    scope: &PresetScope,
) -> Result<ScopedFiles> {
    let reader = lock(&d.reader);
    let mut files: Vec<PathBuf> = Vec::new();
    let mut missing_ids: Vec<i64> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut take = |path: String, files: &mut Vec<PathBuf>| {
        let path = PathBuf::from(path);
        if seen.insert(path.clone()) {
            files.push(path);
        }
    };
    match scope {
        PresetScope::Keepers => {
            let sql = format!(
                "SELECT i.path FROM images i WHERE i.job_id=? \
                 AND COALESCE(i.copy_of,0)=0 AND {} ORDER BY i.id",
                crate::verdict::KEEPER
            );
            let mut stmt = reader.prepare(&sql).map_err(crate::err)?;
            let rows = stmt
                .query_map([job], |r| r.get::<_, String>(0))
                .map_err(crate::err)?;
            for row in rows {
                take(row.map_err(crate::err)?, &mut files);
            }
        }
        PresetScope::Picked => {
            let mut stmt = reader
                .prepare(
                    "SELECT i.path FROM images i WHERE i.job_id=? \
                     AND COALESCE(i.copy_of,0)=0 AND COALESCE(i.picked,0)=1 \
                     AND COALESCE(i.rejected,0)=0 ORDER BY i.id",
                )
                .map_err(crate::err)?;
            let rows = stmt
                .query_map([job], |r| r.get::<_, String>(0))
                .map_err(crate::err)?;
            for row in rows {
                take(row.map_err(crate::err)?, &mut files);
            }
        }
        PresetScope::Selected(ids) => {
            if !ids.is_empty() {
                let marks = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                let sql = format!(
                    "SELECT i.id,i.path FROM images i WHERE i.job_id=? \
                     AND i.id IN ({marks}) ORDER BY i.id"
                );
                let mut stmt = reader.prepare(&sql).map_err(crate::err)?;
                let params: Vec<i64> = std::iter::once(job).chain(ids.iter().copied()).collect();
                let rows = stmt
                    .query_map(params_from_iter(params.iter()), |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                    })
                    .map_err(crate::err)?;
                let mut found: HashSet<i64> = HashSet::new();
                for row in rows {
                    let (id, path) = row.map_err(crate::err)?;
                    found.insert(id);
                    take(path, &mut files);
                }
                let mut noted: HashSet<i64> = HashSet::new();
                for id in ids {
                    if !found.contains(id) && noted.insert(*id) {
                        missing_ids.push(*id);
                    }
                }
            }
        }
    }
    Ok(ScopedFiles { files, missing_ids })
}

/// An album's picked and keeper counts, the numbers the preset picker shows
/// beside its scopes.
fn album_counts(d: &Desktop, job: i64) -> Result<(i64, i64)> {
    let reader = lock(&d.reader);
    let picked: i64 = reader
        .query_row(
            "SELECT count(*) FROM images i WHERE i.job_id=? \
             AND COALESCE(i.copy_of,0)=0 AND COALESCE(i.picked,0)=1 \
             AND COALESCE(i.rejected,0)=0",
            [job],
            |r| r.get(0),
        )
        .map_err(crate::err)?;
    let keepers: i64 = reader
        .query_row(
            &format!(
                "SELECT count(*) FROM images i WHERE i.job_id=? \
                 AND COALESCE(i.copy_of,0)=0 AND {}",
                crate::verdict::KEEPER
            ),
            [job],
            |r| r.get(0),
        )
        .map_err(crate::err)?;
    Ok((picked, keepers))
}

/// The preset an album itself remembers, from its own `settings_json` (not
/// the merged settings, whose global copy is only a default for new albums).
fn remembered_preset(d: &Desktop, job: i64) -> (String, String) {
    let raw: Option<String> = lock(&d.reader)
        .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
            r.get(0)
        })
        .ok()
        .flatten();
    let map: Option<serde_json::Map<String, Value>> =
        raw.and_then(|s| serde_json::from_str(&s).ok());
    let get = |key: &str| {
        map.as_ref()
            .and_then(|m| m.get(key))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    (get("greycard_preset"), get("greycard_preset_path"))
}

fn remember_preset(d: &Desktop, job: i64, name: &str, path: &str) -> Result<()> {
    let db = lock(&d.db);
    let current: Option<String> = db
        .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
            r.get(0)
        })
        .map_err(crate::err)?;
    let mut map: serde_json::Map<String, Value> = current
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    map.insert(
        "greycard_preset".to_string(),
        Value::String(name.to_string()),
    );
    map.insert(
        "greycard_preset_path".to_string(),
        Value::String(path.to_string()),
    );
    let text = serde_json::to_string(&map).map_err(crate::err)?;
    db.execute(
        "UPDATE jobs SET settings_json=? WHERE id=?",
        rusqlite::params![text, job],
    )
    .map_err(crate::err)?;
    Ok(())
}

/// The presets `greycard_presets` answers with: the store's list, the entry
/// the album remembers marked (or added, unavailable, when the store no
/// longer has it), and the album's picked/keeper counts.
pub fn presets_for_album(d: &Desktop, job: Option<i64>, binary: &Path) -> Result<Value> {
    if let Some(job) = job {
        crate::library::require_job(d, job)?;
    }
    let mut list = list_presets_with(binary)?;
    let (remembered_name, remembered_path) = match job {
        Some(job) => remembered_preset(d, job),
        None => (String::new(), String::new()),
    };
    let has_remembered = !remembered_name.is_empty() || !remembered_path.is_empty();
    let mut matched = false;
    if has_remembered {
        for preset in &mut list.presets {
            let by_path = !remembered_path.is_empty()
                && !preset.path.is_empty()
                && same_reference(&preset.path, &remembered_path);
            let by_name = !remembered_name.is_empty() && preset.name == remembered_name;
            if by_path || by_name {
                preset.remembered = true;
                matched = true;
            }
        }
        if !matched {
            let name = if !remembered_name.is_empty() {
                remembered_name.clone()
            } else {
                Path::new(&remembered_path)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            };
            list.presets.push(Preset {
                name,
                path: remembered_path.clone(),
                sections: None,
                remembered: true,
                available: false,
            });
        }
    }
    let (picked, keepers) = match job {
        Some(job) => album_counts(d, job)?,
        None => (0, 0),
    };
    Ok(json!({
        "store": list.store,
        "presets": list.presets,
        "remembered": has_remembered.then(|| json!({
            "name": remembered_name,
            "path": remembered_path,
        })),
        "pickedCount": picked,
        "keeperCount": keepers,
    }))
}

/// `greycard_presets` against the installed CLI.
pub fn presets_command(d: &Desktop, job: Option<i64>) -> Result<Value> {
    presets_for_album(d, job, &cli()?)
}

// ---- applying to an album ---------------------------------------------------

/// What one apply was asked to do.
pub(crate) struct ApplyPresetRequest {
    pub preset: String,
    pub scope: PresetScope,
    pub include_edited: bool,
    pub remember: bool,
}

/// One file an apply could not finish, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct FailedFile {
    pub path: String,
    pub error: String,
}

/// The exact outcome of one apply. `failed` is the count; `failures` names
/// every file behind it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ApplyReport {
    pub preset: String,
    pub preset_path: String,
    pub scope: String,
    pub total: usize,
    pub applied: usize,
    pub unchanged: usize,
    pub skipped: usize,
    pub failed: usize,
    pub failures: Vec<FailedFile>,
}

impl ApplyReport {
    /// One line with every count, for the task's detail and error.
    pub fn summary(&self) -> String {
        format!(
            "Preset {:?}: {} applied, {} unchanged, {} skipped (already edited), {} failed of {} files",
            self.preset, self.applied, self.unchanged, self.skipped, self.failed, self.total
        )
    }

    /// The task's ending: any failure fails it, with the counts and the
    /// first failure named. Partial work already done stays done and is
    /// reported as such, never as success.
    pub fn outcome(&self) -> Result<()> {
        if self.failures.is_empty() {
            return Ok(());
        }
        let mut message = self.summary();
        if let Some(first) = self.failures.first() {
            message.push_str(&format!(". {}: {}", first.path, first.error));
            if self.failures.len() > 1 {
                message.push_str(&format!(", and {} more like it", self.failures.len() - 1));
            }
        }
        Err(message)
    }
}

/// Lay a preset over one album's scope, through `binary`. Synchronous core of
/// the background command (tests drive it with a stub CLI): hard errors are
/// `Err` before any file is touched where they can be, and everything else is
/// reported exactly in the [`ApplyReport`], failures included.
pub(crate) fn apply_to_album_with(
    d: &Desktop,
    job: i64,
    req: &ApplyPresetRequest,
    binary: &Path,
    stop: &AtomicBool,
    task: &Task,
) -> Result<ApplyReport> {
    crate::library::require_job(d, job)?;
    let scoped = resolve_scope_files(d, job, &req.scope)?;
    let mut failures: Vec<FailedFile> = scoped
        .missing_ids
        .iter()
        .map(|id| FailedFile {
            path: format!("image {id}"),
            error: "not in this album".to_string(),
        })
        .collect();
    if scoped.files.is_empty() {
        return Err(match &req.scope {
            PresetScope::Selected(_) => "No photos are selected to apply a preset to".to_string(),
            _ => format!(
                "No photos in the {:?} scope of this album",
                req.scope.word()
            ),
        });
    }
    let total = scoped.files.len() + scoped.missing_ids.len();

    let listed = list_presets_with(binary)?;
    let preset = resolve_preset(&req.preset, &listed)?;
    if req.remember {
        remember_preset(d, job, &preset.name, &preset.reference)?;
    }

    // A ghost file would still gain a sidecar from the CLI, so a file that is
    // not there is a per-file failure here and never reaches the CLI.
    let mut existing: Vec<PathBuf> = Vec::new();
    for file in &scoped.files {
        if file.is_file() {
            existing.push(file.clone());
        } else {
            failures.push(FailedFile {
                path: file.display().to_string(),
                error: "file does not exist".to_string(),
            });
        }
    }

    task.progress(0, total as u64);
    task.detail(format!("Applying preset {:?} in album {job}", preset.name));

    let mut skipped = 0usize;
    let to_apply: Vec<PathBuf> = if req.include_edited || stop.load(Ordering::Relaxed) {
        existing
    } else {
        let (infos, detect_failures) = detect_edited(binary, &existing);
        for (path, error) in detect_failures {
            failures.push(FailedFile {
                path: path.display().to_string(),
                error,
            });
        }
        let mut keep = Vec::new();
        for file in existing {
            match infos.get(&file) {
                Some(info) if info.has_edit => skipped += 1,
                Some(_) => keep.push(file),
                None => {} // already counted among the detection failures
            }
        }
        keep
    };

    let skipped_so_far = skipped;
    let tally = apply_files(binary, &preset, &to_apply, stop, &|done| {
        task.progress((skipped_so_far + done) as u64, total as u64);
        if let Some(file) = to_apply.get(done.saturating_sub(1)) {
            task.detail(file.file_name().unwrap_or_default().to_string_lossy());
        }
    });
    failures.extend(tally.failed.into_iter().map(|(path, error)| FailedFile {
        path: path.display().to_string(),
        error,
    }));
    let failed = failures.len();
    let report = ApplyReport {
        preset: preset.name.clone(),
        preset_path: preset.reference.clone(),
        scope: req.scope.word().to_string(),
        total,
        applied: tally.applied,
        unchanged: tally.unchanged,
        skipped,
        failed,
        failures,
    };
    task.detail(report.summary());
    for failure in &report.failures {
        d.hub.note(format!(
            "Preset {} failed for {}: {}",
            report.preset, failure.path, failure.error
        ));
    }
    Ok(report)
}

/// `greycard_apply_preset`: refuse while this album scans (the metadata
/// write's precedent), then lay the preset over in the background.
pub fn apply_preset(d: &Arc<Desktop>, job: i64, a: &GreycardApplyPresetArgs) -> Result<Value> {
    crate::library::require_job(d, job)?;
    if d.status()["activeJob"].as_i64() == Some(job) {
        return Err("Finish or stop scanning this album before applying a preset".to_string());
    }
    let req = ApplyPresetRequest {
        preset: a.preset.clone(),
        scope: preset_scope(a.scope.as_deref(), &a.image_ids, a.image_id)?,
        include_edited: a.include_edited,
        remember: a.remember,
    };
    crate::operations::launch(d, job, "Applying preset", move |d, stop, task| {
        let binary = cli()?;
        let report = apply_to_album_with(d, job, &req, &binary, stop, task)?;
        report.outcome()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_executable_is_found_without_running_it() {
        let dir = std::env::temp_dir().join(format!("conrod-greycard-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("greycard-ui");
        std::fs::write(&bin, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&bin).unwrap().permissions();
            perms.set_mode(0o644);
            std::fs::set_permissions(&bin, perms).unwrap();
            assert_eq!(find_in("greycard-ui", [dir.clone()]), None);

            let mut perms = std::fs::metadata(&bin).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&bin, perms).unwrap();
        }
        let dirs = [PathBuf::new(), dir.join("elsewhere"), dir.clone()];
        assert_eq!(find_in("greycard-ui", dirs), Some(bin));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_path_that_is_gone_is_not_opened() {
        assert!(open_in_ui(Path::new("/nonexistent/conrod-greycard-missing-path")).is_err());
    }

    #[test]
    fn status_serializes_expected_fields() {
        let s = GreycardStatus {
            cli_found: true,
            cli_version: "greycard 0.4.0".into(),
            ui_found: false,
        };
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["cli_found"], true);
        assert_eq!(v["cli_version"], "greycard 0.4.0");
        assert_eq!(v["ui_found"], false);
    }

    #[test]
    fn recorded_preset_rows_parse_the_store_names_and_paths() {
        // Recorded from greycard 0.13.1: names of 11, 15 and 13 chars share
        // one column, so neither a fixed width nor one space splits a name
        // from its sections; the path in parentheses is the anchor.
        let stdout = "\
store         /home/photographer/.config/greycard/presets
Muted Slide   Light, Color, Curves, Color mixer, Black and white, Color grading (/home/photographer/.config/greycard/presets/muted-slide.gcp)
Red-Filter Mono Light, Curves, Black and white, Grain (/home/photographer/.config/greycard/presets/red-filter-mono.gcp)
Warm Negative Light, Color, Curves, Color mixer, Black and white, Color grading, Grain (/home/photographer/.config/greycard/presets/warm-negative.gcp)
";
        let list = parse_preset_list(stdout);
        assert_eq!(
            list.store.as_deref(),
            Some("/home/photographer/.config/greycard/presets")
        );
        let names: Vec<&str> = list.presets.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["Muted Slide", "Red-Filter Mono", "Warm Negative"]
        );
        assert!(
            list.presets[0].path.ends_with("/muted-slide.gcp"),
            "{}",
            list.presets[0].path
        );
        assert!(
            list.presets[0]
                .sections
                .as_deref()
                .is_some_and(|s| s.starts_with("Light, Color")),
            "{:?}",
            list.presets[0].sections
        );
        assert!(list.presets.iter().all(|p| p.available && !p.remembered));
    }

    #[test]
    fn recorded_sidecar_and_apply_lines_parse() {
        let stdout = "\
no sidecar    /photos/my shot.jpg
sidecar       /photos/meta.jpg
original      1 state, at \"Ratings\"
sidecar       /photos/edited.jpg
original      2 states, at \"Preset: Warm Negative\"
";
        let infos = parse_sidecar_status(stdout);
        let clean = infos[&PathBuf::from("/photos/my shot.jpg")];
        assert!(!clean.has_sidecar && !clean.has_edit && clean.states.is_none());
        let meta = infos[&PathBuf::from("/photos/meta.jpg")];
        assert!(
            meta.has_sidecar && !meta.has_edit && meta.states == Some(1),
            "ratings-only meta is one state: not an edit to protect"
        );
        let edited = infos[&PathBuf::from("/photos/edited.jpg")];
        assert!(edited.has_sidecar && edited.has_edit && edited.states == Some(2));

        let applied = "\
applied       Warm Negative to /photos/my shot.jpg
unchanged     /photos/meta.jpg has Warm Negative already
";
        let outcomes = parse_apply_output(applied, "Warm Negative");
        assert_eq!(
            outcomes,
            vec![
                (PathBuf::from("/photos/my shot.jpg"), ApplyOutcome::Applied),
                (PathBuf::from("/photos/meta.jpg"), ApplyOutcome::Unchanged),
            ]
        );
    }

    #[test]
    fn preset_chunks_respect_the_file_and_character_bounds() {
        let files: Vec<PathBuf> = (0..70)
            .map(|n| PathBuf::from(format!("/photos/IMG_{n:04}.CR3")))
            .collect();
        let chunks = preset_chunks(&files);
        assert!(chunks.len() >= 3, "70 files at 32 a chunk is 3 chunks");
        for chunk in &chunks {
            assert!(chunk.len() <= PRESET_CHUNK_FILES);
            let chars: usize = chunk.iter().map(|f| f.as_os_str().len() + 1).sum();
            assert!(chars <= PRESET_CHUNK_CHARS, "{chars} chars in one chunk");
        }
        let joined: Vec<&PathBuf> = chunks.iter().flat_map(|c| c.iter()).collect();
        assert_eq!(joined, files.iter().collect::<Vec<_>>(), "order preserved");
        // One very long path is a chunk of its own, never dropped.
        let long = vec![PathBuf::from(format!("/{}", "x".repeat(20_000)))];
        assert_eq!(preset_chunks(&long).len(), 1);
        assert!(preset_chunks(&[]).is_empty());
    }

    // ---- a stub greycard CLI: the real binary is never run in tests --------
    //
    // The stub speaks the recorded CLI shapes above and keeps its state in
    // marker files beside itself: `store/*.gcp` presets, `edited/` and
    // `meta/` (2-state and 1-state sidecars), `corrupt/` (the CLI stops with
    // an error), `applied/<file>` (the preset already laid over it), and a
    // `cli.log` of every apply attempt. Paths carry no spaces in these
    // fixtures, which the stub's word splitting relies on.

    #[cfg(unix)]
    const STUB_CLI: &str = r##"#!/bin/sh
D=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
name_of() { sed -n 's/.*"name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$1" | head -n 1; }
case "${1:-}" in
  --version) echo "greycard 0.13.1-stub"; exit 0 ;;
  presets) shift ;;
  *) echo "stub: unexpected arguments: $*" >&2; exit 2 ;;
esac
preset=""
files=""
take_preset=0
for a in "$@"; do
  if [ "$take_preset" = 1 ]; then preset="$a"; take_preset=0; continue; fi
  case "$a" in
    --apply) take_preset=1 ;;
    *) files="$files $a" ;;
  esac
done
if [ -z "$preset" ] && [ -z "$files" ]; then
  printf 'store         %s\n' "$D/store"
  for f in "$D"/store/*.gcp; do
    [ -f "$f" ] || continue
    printf '%-13s %s (%s)\n' "$(name_of "$f")" "Light, Color, Curves" "$f"
  done
  exit 0
fi
if [ -n "$preset" ]; then
  pname=""
  for f in "$D"/store/*.gcp; do
    if [ "$preset" = "$f" ] || [ "$preset" = "$(name_of "$f")" ]; then pname="$(name_of "$f")"; fi
  done
  if [ -z "$pname" ] && [ -f "$preset" ]; then pname="$(name_of "$preset")"; fi
  if [ -z "$pname" ]; then
    echo "Error: no preset called $preset in $D/store" >&2
    exit 1
  fi
  for f in $files; do
    base=$(basename "$f")
    echo "apply $pname $f" >> "$D/cli.log"
    if [ -f "$D/corrupt/$base" ] || [ -f "$D/corruptapply/$base" ]; then
      echo "Error: corrupt sidecar at $f" >&2
      exit 1
    fi
    mkdir -p "$D/applied"
    if [ -f "$D/applied/$base" ] && [ "$(cat "$D/applied/$base")" = "$pname" ]; then
      printf 'unchanged     %s has %s already\n' "$f" "$pname"
    else
      printf '%s' "$pname" > "$D/applied/$base"
      printf 'applied       %s to %s\n' "$pname" "$f"
    fi
  done
  exit 0
fi
for f in $files; do
  base=$(basename "$f")
  if [ -f "$D/corrupt/$base" ]; then
    echo "Error: corrupt sidecar at $f" >&2
    exit 1
  fi
  if [ -f "$D/edited/$base" ]; then
    printf 'sidecar       %s\n' "$f"
    printf 'original      2 states, at "A hand edit"\n'
  elif [ -f "$D/meta/$base" ]; then
    printf 'sidecar       %s\n' "$f"
    printf 'original      1 state, at "Ratings"\n'
  elif [ -f "$D/applied/$base" ]; then
    printf 'sidecar       %s\n' "$f"
    printf 'original      2 states, at "Preset: %s"\n' "$(cat "$D/applied/$base")"
  else
    printf 'no sidecar    %s\n' "$f"
  fi
done
exit 0
"##;

    #[cfg(unix)]
    fn stub_cli(tag: &str) -> (PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "conrod-greycard-stub-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in [
            "store",
            "edited",
            "meta",
            "corrupt",
            "corruptapply",
            "applied",
        ] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        std::fs::write(
            dir.join("store/warm-negative.gcp"),
            r#"{"version":3,"name":"Warm Negative","sections":["light","color"]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("store/muted-slide-long-name-preset.gcp"),
            r#"{"version":3,"name":"Muted Slide Long Name Preset","sections":["light"]}"#,
        )
        .unwrap();
        let bin = dir.join("greycard");
        std::fs::write(&bin, STUB_CLI).unwrap();
        let mut perms = std::fs::metadata(&bin).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&bin, perms).unwrap();
        (bin, dir)
    }

    #[cfg(unix)]
    fn marker(dir: &Path, kind: &str, base: &str) {
        std::fs::write(dir.join(kind).join(base), b"").unwrap();
    }

    #[cfg(unix)]
    fn applied_name(dir: &Path, base: &str) -> Option<String> {
        std::fs::read_to_string(dir.join("applied").join(base)).ok()
    }

    #[cfg(unix)]
    fn apply_log(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("cli.log")).unwrap_or_default()
    }

    #[cfg(unix)]
    #[test]
    fn the_stub_lists_presets_with_their_exact_json_names() {
        let (bin, dir) = stub_cli("list");
        let list = list_presets_with(&bin).unwrap();
        assert!(list.store.as_deref().is_some_and(|s| s.ends_with("/store")));
        let names: Vec<&str> = list.presets.iter().map(|p| p.name.as_str()).collect();
        // The long name keeps every word: only the `.gcp` JSON knows it whole.
        assert!(names.contains(&"Muted Slide Long Name Preset"), "{names:?}");
        assert!(names.contains(&"Warm Negative"), "{names:?}");
        for preset in &list.presets {
            assert!(Path::new(&preset.path).is_file(), "{}", preset.path);
        }
        let _ = std::fs::remove_dir_all(&dir);

        // A preset file outside the store resolves by its path and JSON name.
        let (bin, dir) = stub_cli("path");
        let outside = dir.join("elsewhere.gcp");
        std::fs::write(&outside, r#"{"version":3,"name":"Outside Preset"}"#).unwrap();
        let listed = list_presets_with(&bin).unwrap();
        let resolved = resolve_preset(outside.to_str().unwrap(), &listed).unwrap();
        assert_eq!(resolved.name, "Outside Preset");
        assert!(Path::new(&resolved.reference).is_absolute());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn detection_distinguishes_edits_meta_and_corruption() {
        let (bin, dir) = stub_cli("detect");
        marker(&dir, "edited", "edited.jpg");
        marker(&dir, "meta", "meta.jpg");
        marker(&dir, "corrupt", "broken.jpg");
        let root = dir.join("photos");
        std::fs::create_dir_all(&root).unwrap();
        let files: Vec<PathBuf> = [
            "clean.jpg",
            "meta.jpg",
            "edited.jpg",
            "broken.jpg",
            "after.jpg",
        ]
        .iter()
        .map(|f| root.join(f))
        .collect();
        let (infos, failures) = detect_edited(&bin, &files);
        assert!(!infos[&files[0]].has_sidecar);
        assert_eq!(infos[&files[1]].states, Some(1));
        assert!(!infos[&files[1]].has_edit, "ratings meta is not an edit");
        assert!(infos[&files[2]].has_edit);
        assert!(
            !infos[&files[4]].has_sidecar,
            "files past the bad one are read"
        );
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert!(failures[0].0.ends_with("broken.jpg"), "{failures:?}");
        assert!(failures[0].1.contains("corrupt"), "{}", failures[0].1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    fn stub_album(tag: &str, files: &[&str]) -> (crate::testkit::Lib, PathBuf, PathBuf) {
        let (bin, dir) = stub_cli(tag);
        let lib = crate::testkit::Lib::new(tag);
        for file in files {
            std::fs::write(lib.root.join(file), b"raw").unwrap();
        }
        (lib, bin, dir)
    }

    #[cfg(unix)]
    fn keeper(lib: &crate::testkit::Lib, file: &str) -> i64 {
        let frame = lib.frame(file, None);
        lib.sql("UPDATE images SET burst_pick=1 WHERE id=?", [frame]);
        frame
    }

    #[cfg(unix)]
    fn request(preset: &str, scope: PresetScope) -> ApplyPresetRequest {
        ApplyPresetRequest {
            preset: preset.to_string(),
            scope,
            include_edited: false,
            remember: false,
        }
    }

    #[cfg(unix)]
    fn apply(lib: &crate::testkit::Lib, req: &ApplyPresetRequest, bin: &Path) -> ApplyReport {
        let stop = AtomicBool::new(false);
        let task = lib.d().hub.start("test preset", 0);
        let report = apply_to_album_with(lib.d(), lib.job, req, bin, &stop, &task).unwrap();
        task.finish();
        report
    }

    #[test]
    fn scopes_resolve_keepers_picked_selected_and_single() {
        let lib = crate::testkit::Lib::new("preset-scope");
        let path = |id: i64, lib: &crate::testkit::Lib| -> String {
            lib.one::<String>("SELECT path FROM images WHERE id=?", [id])
        };
        // Suggested by the detection, suggested on the frame, hand-picked,
        // a suggested pick its hand-picked burstmate replaces, and a plain.
        let a = lib.frame("a.jpg", None);
        lib.sql(
            "UPDATE detections SET burst_pick=1 WHERE id=?",
            [lib.detection(a, "vehicle", 0.9)],
        );
        let b = lib.frame("b.jpg", None);
        lib.sql("UPDATE images SET burst_pick=1 WHERE id=?", [b]);
        let c = lib.frame("c.jpg", None);
        lib.sql("UPDATE images SET picked=1 WHERE id=?", [c]);
        let d = lib.frame("d.jpg", Some(7));
        lib.sql(
            "UPDATE detections SET burst_pick=1 WHERE id=?",
            [lib.detection(d, "vehicle", 0.9)],
        );
        let e = lib.frame("e.jpg", Some(7));
        lib.sql("UPDATE images SET picked=1 WHERE id=?", [e]);
        let f = lib.frame("f.jpg", None);

        let files = |scope: &PresetScope| {
            resolve_scope_files(lib.d(), lib.job, scope)
                .unwrap()
                .files
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            files(&PresetScope::Keepers),
            vec![path(a, &lib), path(b, &lib), path(c, &lib), path(e, &lib)],
            "every suggested keeper, hand pick taking over its burst"
        );
        assert_eq!(
            files(&PresetScope::Picked),
            vec![path(c, &lib), path(e, &lib)]
        );
        let selected =
            resolve_scope_files(lib.d(), lib.job, &PresetScope::Selected(vec![f, a, 9999]))
                .unwrap();
        assert_eq!(
            selected.files,
            vec![PathBuf::from(path(a, &lib)), PathBuf::from(path(f, &lib))],
            "album order, not selection order"
        );
        assert_eq!(selected.missing_ids, vec![9999]);

        assert_eq!(
            preset_scope(Some("all"), &[], None).unwrap(),
            PresetScope::Keepers
        );
        assert_eq!(
            preset_scope(Some("suggested_keepers"), &[], None).unwrap(),
            PresetScope::Keepers
        );
        assert_eq!(
            preset_scope(Some("single"), &[], Some(f)).unwrap(),
            PresetScope::Selected(vec![f])
        );
        assert_eq!(
            preset_scope(None, &[a, b], None).unwrap(),
            PresetScope::Selected(vec![a, b]),
            "ids without a scope are the selection"
        );
        assert_eq!(preset_scope(None, &[], None).unwrap(), PresetScope::Keepers);
        assert!(preset_scope(Some("everything"), &[], None).is_err());
        assert!(preset_scope(Some("selected"), &[], None).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn edited_files_are_skipped_unless_include_edited_says_otherwise() {
        let (lib, bin, dir) = stub_album("preset-skip", &["a.jpg", "b.jpg"]);
        keeper(&lib, "a.jpg");
        keeper(&lib, "b.jpg");
        marker(&dir, "edited", "a.jpg");

        let report = apply(&lib, &request("Warm Negative", PresetScope::Keepers), &bin);
        assert_eq!((report.applied, report.unchanged), (1, 0));
        assert_eq!(report.skipped, 1);
        assert_eq!(report.failed, 0);
        assert_eq!(report.total, 2);
        assert!(report.outcome().is_ok(), "{}", report.summary());
        assert_eq!(
            applied_name(&dir, "b.jpg").as_deref(),
            Some("Warm Negative")
        );
        assert_eq!(
            applied_name(&dir, "a.jpg"),
            None,
            "the edited file was skipped"
        );
        assert!(
            !apply_log(&dir).contains("a.jpg"),
            "never handed to --apply: {}",
            apply_log(&dir)
        );

        let mut again = request("Warm Negative", PresetScope::Keepers);
        again.include_edited = true;
        let report = apply(&lib, &again, &bin);
        assert_eq!(
            (
                report.applied,
                report.unchanged,
                report.skipped,
                report.failed
            ),
            (1, 1, 0, 0),
            "a.jpg now applied, b.jpg already had it: {}",
            report.summary()
        );
        assert_eq!(
            applied_name(&dir, "a.jpg").as_deref(),
            Some("Warm Negative")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_corrupt_file_fails_alone_and_the_rest_still_apply() {
        let (lib, bin, dir) = stub_album("preset-corrupt", &["a.jpg", "b.jpg", "c.jpg"]);
        keeper(&lib, "a.jpg");
        keeper(&lib, "b.jpg");
        keeper(&lib, "c.jpg");
        // Corrupt only when applied (detection passes it), so the stopped
        // batch's own recovery is what this test exercises.
        marker(&dir, "corruptapply", "b.jpg");

        let report = apply(&lib, &request("Warm Negative", PresetScope::Keepers), &bin);
        assert_eq!(
            (
                report.applied,
                report.unchanged,
                report.skipped,
                report.failed,
                report.total
            ),
            (2, 0, 0, 1, 3),
            "{}",
            report.summary()
        );
        assert_eq!(report.failures.len(), 1);
        assert!(
            report.failures[0].path.ends_with("b.jpg"),
            "{:?}",
            report.failures
        );
        assert!(report.failures[0].error.contains("corrupt"));
        // Never a success with a failure in it: the task fails with the counts.
        let err = report.outcome().unwrap_err();
        assert!(
            err.contains("2 applied") && err.contains("1 failed"),
            "{err}"
        );
        assert!(err.contains("b.jpg"), "{err}");
        // The file before the corrupt one was applied by the chunk and not
        // retried; the file after it was reached by its own retry.
        let log = apply_log(&dir);
        assert_eq!(log.matches("a.jpg").count(), 1, "{log}");
        assert_eq!(
            log.matches("b.jpg").count(),
            2,
            "chunk attempt and its retry: {log}"
        );
        assert_eq!(
            log.matches("c.jpg").count(),
            1,
            "never reached by the stopped chunk, applied by its retry: {log}"
        );
        assert_eq!(
            applied_name(&dir, "a.jpg").as_deref(),
            Some("Warm Negative")
        );
        assert_eq!(
            applied_name(&dir, "c.jpg").as_deref(),
            Some("Warm Negative")
        );
        assert_eq!(applied_name(&dir, "b.jpg"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn an_unknown_preset_fails_before_any_file_is_touched() {
        let (lib, bin, dir) = stub_album("preset-unknown", &["a.jpg"]);
        keeper(&lib, "a.jpg");
        let stop = AtomicBool::new(false);
        let task = lib.d().hub.start("test preset", 0);
        let req = request("No Such Preset", PresetScope::Keepers);
        let err = apply_to_album_with(lib.d(), lib.job, &req, &bin, &stop, &task).unwrap_err();
        task.fail("test");
        assert!(err.contains("No preset called No Such Preset"), "{err}");
        assert_eq!(applied_name(&dir, "a.jpg"), None);
        assert!(!apply_log(&dir).contains("apply"), "{}", apply_log(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_missing_file_is_a_failure_and_never_reaches_the_cli() {
        let (lib, bin, dir) = stub_album("preset-ghost", &["real.jpg"]);
        keeper(&lib, "ghost.jpg"); // frame recorded, file never written
        keeper(&lib, "real.jpg");
        let report = apply(&lib, &request("Warm Negative", PresetScope::Keepers), &bin);
        assert_eq!(
            (report.applied, report.failed, report.total),
            (1, 1, 2),
            "{}",
            report.summary()
        );
        assert!(
            report.failures[0].path.ends_with("ghost.jpg"),
            "{:?}",
            report.failures
        );
        assert!(report.failures[0].error.contains("does not exist"));
        assert!(
            !apply_log(&dir).contains("ghost.jpg"),
            "a ghost handed to the CLI would still gain a sidecar: {}",
            apply_log(&dir)
        );
        assert_eq!(
            applied_name(&dir, "real.jpg").as_deref(),
            Some("Warm Negative")
        );

        // And a scope that resolves to nothing is a hard error, not a report.
        let stop = AtomicBool::new(false);
        let task = lib.d().hub.start("test preset", 0);
        let req = request("Warm Negative", PresetScope::Selected(vec![9999]));
        let err = apply_to_album_with(lib.d(), lib.job, &req, &bin, &stop, &task).unwrap_err();
        task.fail("test");
        assert!(err.contains("No photos are selected"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_remembered_preset_is_stored_on_the_album_and_listed_back() {
        let (lib, bin, dir) = stub_album("preset-remember", &["a.jpg"]);
        let frame = keeper(&lib, "a.jpg");
        lib.sql("UPDATE images SET picked=1 WHERE id=?", [frame]);
        let mut req = request("Warm Negative", PresetScope::Keepers);
        req.remember = true;
        let report = apply(&lib, &req, &bin);
        assert_eq!(report.applied, 1, "{}", report.summary());

        let stored: String = lib.one("SELECT settings_json FROM jobs WHERE id=?", [lib.job]);
        let map: serde_json::Map<String, Value> = serde_json::from_str(&stored).unwrap();
        assert_eq!(map["greycard_preset"], json!("Warm Negative"));
        assert!(
            map["greycard_preset_path"]
                .as_str()
                .is_some_and(|p| p.ends_with("warm-negative.gcp")),
            "{map:?}"
        );

        let listed = presets_for_album(lib.d(), Some(lib.job), &bin).unwrap();
        assert_eq!(listed["remembered"]["name"], json!("Warm Negative"));
        assert_eq!(listed["pickedCount"], json!(1));
        assert_eq!(listed["keeperCount"], json!(1));
        let marked: Vec<&Value> = listed["presets"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["remembered"] == json!(true))
            .collect();
        assert_eq!(marked.len(), 1, "{listed}");
        assert_eq!(marked[0]["name"], json!("Warm Negative"));
        assert_eq!(marked[0]["available"], json!(true));

        // Remembered but since removed from the store: still listed, flagged.
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {
                "greycard_preset": "Gone Preset",
                "greycard_preset_path": "/gone.gcp"
            }}),
        )
        .unwrap();
        let listed = presets_for_album(lib.d(), Some(lib.job), &bin).unwrap();
        let gone = listed["presets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == json!("Gone Preset"))
            .expect("the remembered preset is listed even when gone");
        assert_eq!(gone["available"], json!(false));
        assert_eq!(gone["remembered"], json!(true));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
