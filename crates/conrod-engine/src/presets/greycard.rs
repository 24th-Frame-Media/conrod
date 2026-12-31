//! Greycard as a preset program: its store through the CLI, and applying a
//! preset by its `.gcp` path.
//!
//! The greycard CLI surface used here, all parsed as text; the `.gcd`
//! sidecar schema is never read or written by Conrod (verified on 0.13.1
//! and 0.15.0, whose listing, sidecar status, import and apply output are
//! the same):
//!
//! - `greycard presets` prints `store <dir>` then one row per preset:
//!   `<name>  <sections> (<abs path>.gcp)`. Names may have spaces and run
//!   longer than the name column, so the exact name is read from the `.gcp`
//!   JSON (`name`) when the file can be read; the row text is only a
//!   fallback.
//! - `greycard presets FILE...` prints `no sidecar <file>`, or `sidecar
//!   <file>` followed by `original  N state(s)`. A file has an edit to
//!   protect iff N >= 2; ratings-only meta is the single original state.
//!   A sidecar whose `original` line is missing or unreadable counts as
//!   edited: unknown is edited, never the other way round.
//! - `greycard presets --apply <path> FILE...` prints `applied <name> to
//!   <file>` or `unchanged <file> has <name> already` per file, and writes
//!   one history step. It exits 1 at the first corrupt/newer-schema
//!   sidecar and stops, keeping what it already applied, so a failed batch
//!   is retried file by file to find the rest. It never skips edited files
//!   itself, and a ghost (nonexistent) file would still gain a sidecar, so
//!   the caller checks existence before handing any path over. The
//!   reference handed to `--apply` is always a `.gcp` path, never a name.
//! - `greycard presets --dir <private> --import <file>` converts an `.xmp`
//!   or `.lrtemplate` into that private store and prints `imported <name>
//!   (...) into <path>.gcp`. Only the import takes `--dir`: applying by
//!   the produced path needs none, and the user's own store is never
//!   written to by a conversion.

use super::{
    sha256_hex, ApplyOutcome, CatalogPreset, FailedFile, PresetFile, PresetProgram, ProgramContext,
};
use crate::desktop::Result;
use crate::greycard::{cli_error, cli_path, run_cli};
use conrod_core::tasks::Task;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// The Greycard program in the catalogue.
pub(crate) struct GreycardProgram;

fn binary(ctx: &ProgramContext) -> Result<PathBuf> {
    match &ctx.greycard_binary {
        Some(path) => Ok(path.clone()),
        None => cli_path(),
    }
}

/// One preset from a `greycard presets` listing, before catalogue merging.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListedPreset {
    pub name: String,
    pub path: String,
    pub sections: Option<String>,
}

/// A store listing: the store directory and its presets.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct PresetList {
    pub store: Option<String>,
    pub presets: Vec<ListedPreset>,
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
/// here and are made exact from each `.gcp` by [`list_presets_with_dir`].
fn parse_preset_list(stdout: &str) -> PresetList {
    let mut list = PresetList::default();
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
        list.presets.push(ListedPreset {
            name,
            path: path.to_string(),
            sections,
        });
    }
    list
}

/// List presets through `binary`: the user's store when `dir` is `None`
/// (production), or the given Conrod-owned store. Each name is read
/// exactly from its `.gcp` file.
fn list_presets_with_dir(binary: &Path, dir: Option<&Path>) -> Result<PresetList> {
    let mut args = vec![OsString::from("presets")];
    if let Some(dir) = dir {
        args.push(OsString::from("--dir"));
        args.push(dir.as_os_str().to_os_string());
    }
    let run = run_cli(binary, &args)?;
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
pub(crate) struct SidecarInfo {
    pub has_sidecar: bool,
    /// States in the original history, when the CLI reported them.
    pub states: Option<u64>,
    /// An edit exists worth protecting: the original holds 2+ states, or
    /// the count could not be read and the file must be treated as edited.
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
            // Edited until the `original` line proves otherwise: a sidecar
            // whose count cannot be read is an edit to protect, not a
            // clean file.
            out.insert(
                path.clone(),
                SidecarInfo {
                    has_sidecar: true,
                    states: None,
                    has_edit: true,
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
                    info.has_edit = states.is_none_or(|n| n >= 2);
                }
            }
        }
        // Any other line is not a file's verdict and is ignored.
    }
    out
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
enum FileOutcome {
    Applied,
    Unchanged,
}

/// Parse `--apply` output lines for one preset.
fn parse_apply_output(stdout: &str, preset_name: &str) -> Vec<(PathBuf, FileOutcome)> {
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
                out.push((PathBuf::from(path.trim()), FileOutcome::Applied));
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
                out.push((PathBuf::from(path.trim()), FileOutcome::Unchanged));
            }
        }
    }
    out
}

/// A preset ready to apply: its exact name, and the `.gcp` path to hand
/// the CLI. Always a path, never a bare name.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ResolvedPreset {
    name: String,
    reference: String,
}

fn path_reference(path: &Path) -> String {
    std::fs::canonicalize(path)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_string_lossy().into_owned())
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
) -> std::result::Result<FileOutcome, String> {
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
                let outcomes: HashMap<PathBuf, FileOutcome> =
                    parse_apply_output(&run.stdout, &preset.name)
                        .into_iter()
                        .collect();
                let mut unreported: Vec<&PathBuf> = Vec::new();
                for file in chunk {
                    match outcomes.get(file) {
                        Some(FileOutcome::Applied) => tally.applied += 1,
                        Some(FileOutcome::Unchanged) => tally.unchanged += 1,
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
                            Ok(FileOutcome::Applied) => tally.applied += 1,
                            Ok(FileOutcome::Unchanged) => tally.unchanged += 1,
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

/// A Conrod-owned private store, removed when the guard drops: on
/// success at the end of the apply, and on every early return between.
struct PrivateStore(PathBuf);

impl Drop for PrivateStore {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Convert an `.xmp` or `.lrtemplate` preset into a Conrod-owned private
/// store and resolve the produced `.gcp`. Returns the resolved preset and
/// the private store guard to hold until the apply is done. The user's
/// own Greycard store is never written.
fn convert_to_gcp(
    ctx: &ProgramContext,
    binary: &Path,
    preset: &CatalogPreset,
) -> Result<(ResolvedPreset, PrivateStore)> {
    static N: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{}-{}-{}",
        std::process::id(),
        (crate::now() * 1000.0) as u64,
        N.fetch_add(1, Ordering::Relaxed)
    );
    let store_path = ctx.desktop.root.join("presets-greycard").join(unique);
    std::fs::create_dir_all(&store_path)
        .map_err(|e| format!("cannot create {} ({e})", store_path.display()))?;
    let store = PrivateStore(store_path);
    let run = run_cli(
        binary,
        &[
            OsString::from("presets"),
            OsString::from("--dir"),
            store.0.as_os_str().to_os_string(),
            OsString::from("--import"),
            OsString::from(&preset.path),
        ],
    )?;
    if !run.success {
        return Err(cli_error(&run));
    }
    // The import line names the produced file: `imported <name> (...) into
    // <path>.gcp`. A warning line may follow; it is not the path.
    let mut produced: Option<PathBuf> = None;
    for raw in run.stdout.lines() {
        let line = raw.trim();
        if let Some(in_pos) = line
            .strip_prefix("imported")
            .and_then(|r| r.rfind(" into "))
        {
            let candidate =
                PathBuf::from(line.strip_prefix("imported").unwrap()[in_pos + 6..].trim());
            if candidate.is_file() {
                produced = Some(candidate);
                break;
            }
        }
    }
    let produced = match produced {
        Some(path) => Some(path),
        None => {
            // Fall back to the one `.gcp` the private store now holds.
            let mut found = Vec::new();
            super::walk_files(&store.0, &["gcp"], &mut found);
            found.sort();
            found.into_iter().next()
        }
    };
    let Some(produced) = produced else {
        return Err("Greycard did not produce a preset file".to_string());
    };
    Ok((
        ResolvedPreset {
            name: exact_preset_name(&produced, &preset.name),
            reference: path_reference(&produced),
        },
        store,
    ))
}

/// Install a `.gcp`, `.xmp`, or `.lrtemplate` preset into Greycard's preset
/// store (or `store_dir` in tests). Refuses `.dtstyle` clearly, and returns a
/// structured clash result without overwriting when `replace` is false.
pub(crate) fn install_into_greycard(
    ctx: &ProgramContext,
    preset: &CatalogPreset,
    store_dir: Option<&Path>,
    replace: bool,
) -> Result<Value> {
    if preset.format == "dtstyle" {
        return Err(
            "A darktable style cannot be added to Greycard. The programs edit in different ways."
                .to_string(),
        );
    }
    let binary = binary(ctx)?;
    let mut args = vec![OsString::from("presets")];
    if let Some(dir) = store_dir {
        args.push(OsString::from("--dir"));
        args.push(dir.as_os_str().to_os_string());
    }
    if replace {
        args.push(OsString::from("--replace"));
    }
    args.push(OsString::from("--import"));
    args.push(OsString::from(&preset.path));
    let run = run_cli(&binary, &args)?;
    if !run.success {
        let combined = format!("{}\n{}", run.stderr, run.stdout);
        if !replace && combined.contains("already") {
            let existing = list_presets_with_dir(&binary, store_dir)
                .ok()
                .and_then(|list| {
                    list.presets
                        .into_iter()
                        .find(|p| p.name.eq_ignore_ascii_case(&preset.name))
                        .map(|p| p.path)
                });
            return Ok(serde_json::json!({
                "ok": false,
                "clash": true,
                "target": "greycard",
                "name": preset.name,
                "existingPath": existing,
                "message": format!(
                    "Greycard already has a preset called {}. Replace it?",
                    super::quoted_name(&preset.name)
                ),
            }));
        }
        return Err(cli_error(&run));
    }
    let mut produced: Option<String> = None;
    for raw in run.stdout.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("imported") {
            if let Some(at) = rest.rfind(" into ") {
                produced = Some(rest[at + 6..].trim().to_string());
                break;
            }
        }
    }
    Ok(serde_json::json!({
        "ok": true,
        "clash": false,
        "target": "greycard",
        "name": preset.name,
        "path": produced,
        "instructions": "Greycard can now apply this preset.",
    }))
}

impl PresetProgram for GreycardProgram {
    fn id(&self) -> &'static str {
        "greycard"
    }

    fn name(&self) -> &'static str {
        "Greycard"
    }

    fn readiness(&self, ctx: &ProgramContext) -> (bool, String) {
        match binary(ctx) {
            Ok(_) => (true, String::new()),
            Err(note) => (false, note),
        }
    }

    fn accepts_format(&self, format: &str) -> bool {
        matches!(format, "gcp" | "xmp" | "lrtemplate")
    }

    fn own_presets(&self, ctx: &ProgramContext) -> (Vec<PresetFile>, Vec<String>) {
        let Ok(binary) = binary(ctx) else {
            // Not on this computer: readiness says why, and a missing
            // program is not a source that could not be read.
            return (Vec::new(), Vec::new());
        };
        let list = match list_presets_with_dir(&binary, None) {
            Ok(list) => list,
            Err(e) => {
                return (
                    Vec::new(),
                    vec![format!("Greycard presets could not be read: {e}")],
                )
            }
        };
        let store = list.store.as_deref().map(Path::new);
        let mut files = Vec::new();
        let mut problems = Vec::new();
        for listed in list.presets {
            let path = PathBuf::from(&listed.path);
            let Ok(bytes) = std::fs::read(&path) else {
                problems.push(format!(
                    "Greycard preset {} could not be read",
                    path.display()
                ));
                continue;
            };
            let parsed = match super::decode_text(&bytes) {
                Ok(text) => match super::parse_gcp(&text) {
                    Ok(parsed) => Some(parsed),
                    Err(refusal) if refusal.is_not_preset() => {
                        // Readable, simply not a preset: leave it out
                        // silently, as in the other program folders.
                        continue;
                    }
                    Err(refusal) => {
                        problems.push(format!(
                            "Greycard preset {} could not be read: {}",
                            path.display(),
                            refusal.reason()
                        ));
                        continue;
                    }
                },
                Err(refusal) => {
                    problems.push(format!(
                        "Greycard preset {} could not be read: {}",
                        path.display(),
                        refusal.reason()
                    ));
                    continue;
                }
            };
            let group = match store {
                Some(store) => path
                    .strip_prefix(store)
                    .ok()
                    .and_then(|rel| rel.parent())
                    .map(|parent| {
                        parent
                            .components()
                            .map(|c| c.as_os_str().to_string_lossy().into_owned())
                            .collect::<Vec<_>>()
                            .join("/")
                    })
                    .unwrap_or_default(),
                None => String::new(),
            };
            let detail = match &parsed {
                Some(parsed) if !parsed.detail.is_empty() => parsed.detail.clone(),
                _ => listed.sections.clone().unwrap_or_default(),
            };
            files.push(PresetFile {
                name: listed.name,
                group,
                uuid: parsed.as_ref().and_then(|p| p.uuid.clone()),
                format: "gcp",
                origin: "greycard",
                path,
                detail,
                sha: sha256_hex(&bytes),
                internal_name: parsed.and_then(|p| p.name),
                internal_group: None,
            });
        }
        (files, problems)
    }

    fn apply(
        &self,
        ctx: &ProgramContext,
        _job: i64,
        preset: &CatalogPreset,
        files: &[PathBuf],
        include_edited: bool,
        stop: &AtomicBool,
        task: &Task,
    ) -> Result<ApplyOutcome> {
        let binary = binary(ctx)?;
        let mut store_guard: Option<PrivateStore> = None;
        let resolved = if preset.format == "gcp" {
            let path = PathBuf::from(&preset.path);
            if !path.is_file() {
                return Err("That preset file does not exist".to_string());
            }
            ResolvedPreset {
                name: preset.name.clone(),
                reference: path_reference(&path),
            }
        } else {
            let (resolved, store) = convert_to_gcp(ctx, &binary, preset)?;
            store_guard = Some(store);
            resolved
        };
        let mut outcome = ApplyOutcome::default();
        let to_apply: Vec<PathBuf> = if include_edited || stop.load(Ordering::Relaxed) {
            files.to_vec()
        } else {
            let (infos, failures) = detect_edited(&binary, files);
            for (path, error) in failures {
                outcome.failed.push(FailedFile {
                    path: path.display().to_string(),
                    error,
                });
            }
            let mut keep = Vec::new();
            for file in files {
                match infos.get(file) {
                    // Unknown (no verdict) was already counted a failure
                    // above; a sidecar of unknown edit counts edited.
                    Some(info) if info.has_edit => outcome.skipped += 1,
                    Some(_) => keep.push(file.clone()),
                    None => {}
                }
            }
            keep
        };
        let skipped_so_far = outcome.skipped;
        let tally = apply_files(&binary, &resolved, &to_apply, stop, &|done| {
            task.progress((skipped_so_far + done) as u64, files.len() as u64);
            if let Some(file) = to_apply.get(done.saturating_sub(1)) {
                task.detail(file.file_name().unwrap_or_default().to_string_lossy());
            }
        });
        outcome.applied = tally.applied;
        outcome.unchanged = tally.unchanged;
        outcome
            .failed
            .extend(tally.failed.into_iter().map(|(path, error)| FailedFile {
                path: path.display().to_string(),
                error,
            }));
        // The guard drops here, at the end of the apply it guarded.
        drop(store_guard);
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::presets::stub_greycard_cli;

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
                (PathBuf::from("/photos/my shot.jpg"), FileOutcome::Applied),
                (PathBuf::from("/photos/meta.jpg"), FileOutcome::Unchanged),
            ]
        );
    }

    #[test]
    fn a_sidecar_whose_original_cannot_be_read_counts_as_edited() {
        // No `original` line at all, and one whose count will not parse:
        // both are edits to protect, never clean files.
        let missing = parse_sidecar_status("sidecar       /photos/a.jpg\n");
        let info = missing[&PathBuf::from("/photos/a.jpg")];
        assert!(
            info.has_sidecar && info.has_edit && info.states.is_none(),
            "{info:?}"
        );

        let garbled =
            parse_sidecar_status("sidecar       /photos/a.jpg\noriginal      many states\n");
        let info = garbled[&PathBuf::from("/photos/a.jpg")];
        assert!(
            info.has_sidecar && info.has_edit && info.states.is_none(),
            "{info:?}"
        );

        let one = parse_sidecar_status(
            "sidecar       /photos/a.jpg\noriginal      1 state, at \"Ratings\"\n",
        );
        assert!(!one[&PathBuf::from("/photos/a.jpg")].has_edit);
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

    #[cfg(unix)]
    #[test]
    fn the_stub_lists_presets_with_their_exact_json_names() {
        let (bin, dir) = stub_greycard_cli("list");
        let list = list_presets_with_dir(&bin, None).unwrap();
        assert!(list.store.as_deref().is_some_and(|s| s.ends_with("/store")));
        let names: Vec<&str> = list.presets.iter().map(|p| p.name.as_str()).collect();
        // The long name keeps every word: only the `.gcp` JSON knows it whole.
        assert!(names.contains(&"Muted Slide Long Name Preset"), "{names:?}");
        assert!(names.contains(&"Warm Negative"), "{names:?}");
        for preset in &list.presets {
            assert!(Path::new(&preset.path).is_file(), "{}", preset.path);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn detection_distinguishes_edits_meta_and_corruption() {
        let (bin, dir) = stub_greycard_cli("detect");
        let marker = |kind: &str, base: &str| {
            std::fs::write(dir.join(kind).join(base), b"").unwrap();
        };
        marker("edited", "edited.jpg");
        marker("meta", "meta.jpg");
        marker("corrupt", "broken.jpg");
        marker("unknown", "mystery.jpg");
        let root = dir.join("photos");
        std::fs::create_dir_all(&root).unwrap();
        let files: Vec<PathBuf> = [
            "clean.jpg",
            "meta.jpg",
            "edited.jpg",
            "broken.jpg",
            "mystery.jpg",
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
            infos[&files[4]].has_edit && infos[&files[4]].states.is_none(),
            "a sidecar of unknown count counts as edited: {:?}",
            infos[&files[4]]
        );
        assert!(
            !infos[&files[5]].has_sidecar,
            "files past the bad one are read"
        );
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert!(failures[0].0.ends_with("broken.jpg"), "{failures:?}");
        assert!(failures[0].1.contains("corrupt"), "{}", failures[0].1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_convert_failure_leaves_no_private_store_behind() {
        // The CLI cannot even start (no such binary): the private
        // conversion folder must still be cleaned up.
        let lib = crate::testkit::Lib::new("preset-convert-cleanup");
        let incoming =
            std::env::temp_dir().join(format!("conrod-convert-src-{}", std::process::id()));
        std::fs::create_dir_all(&incoming).unwrap();
        let source = incoming.join("Warm.xmp");
        std::fs::write(&source, "<x:xmpmeta/>").unwrap();
        let ctx = ProgramContext {
            desktop: lib.d(),
            greycard_binary: Some(PathBuf::from("/nonexistent/greycard-bin")),
            lightroom_roots: None,
            lightroom_settings_dir: None,
            lightroom_ready: None,
            darktable_config: None,
            greycard_store_dir: None,
        };
        let preset = CatalogPreset {
            id: "xmp:test".into(),
            name: "Track Warm".into(),
            group: "Racing".into(),
            format: "xmp",
            origin: "library",
            path: source.to_string_lossy().into_owned(),
            detail: String::new(),
            uuid: Some("ABC-123".into()),
            sha: "test".into(),
            programs: vec!["greycard".into()],
            holders: Vec::new(),
            file_name: "Track Warm".into(),
            file_group: Some("Racing".into()),
            removable: true,
            available: true,
            remembered: false,
        };
        let missing = PathBuf::from("/nonexistent/greycard-bin");
        assert!(convert_to_gcp(&ctx, &missing, &preset).is_err());
        let priv_root = lib.d().root.join("presets-greycard");
        let left = priv_root.exists() && std::fs::read_dir(&priv_root).unwrap().next().is_some();
        assert!(!left, "the private store was left behind");
        let _ = std::fs::remove_dir_all(&incoming);
    }

    #[cfg(unix)]
    #[test]
    fn a_damaged_store_preset_is_a_problem_not_a_row() {
        let (bin, dir) = stub_greycard_cli("damaged-store");
        std::fs::write(dir.join("store/broken.gcp"), "{not json").unwrap();
        let lib = crate::testkit::Lib::new("preset-greycard-damaged");
        let ctx = crate::presets::ProgramContext {
            desktop: lib.d(),
            greycard_binary: Some(bin),
            lightroom_roots: None,
            lightroom_settings_dir: None,
            lightroom_ready: None,
            darktable_config: None,
            greycard_store_dir: None,
        };
        let (files, problems) = GreycardProgram.own_presets(&ctx);
        assert!(
            files.iter().all(|f| f.name != "broken"),
            "the damaged preset is not listed: {files:?}"
        );
        assert!(
            problems.iter().any(|p| p.contains("broken.gcp")),
            "the damaged preset is a problem: {problems:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
