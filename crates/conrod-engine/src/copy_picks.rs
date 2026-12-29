//! Copy the picks' original files to a folder the photographer chose.
//!
//! The card workflow's second half: Review names the picks (the sharpest of
//! each burst of the newest session, or the frames the photographer
//! selected), and this copies those files, byte for byte, to the destination
//! keeping each one's place from the album root down, in the background:
//! progress in files and bytes, cancellable, one copy at a time per album.
//! Sources are only read: nothing is written beside them, and no sidecar is
//! copied or changed.
//!
//! Each file is copied to a temporary name in its destination folder,
//! given the source's modified time, flushed, size-checked, then linked
//! or renamed into its final name without ever overwriting: a name that
//! is taken gains a number instead. Before copying, the task compares
//! each file with every name along that suffixed chain (size first, then
//! bytes): identical content anywhere along it counts as already there
//! and is not copied again, so pressing copy twice adds nothing. Free
//! space is refused quickly by sizes alone before the task starts, and
//! exactly, after comparing, inside it. Any failure fails the task with
//! the counts and the reasons; a destination gone or full stops the
//! copy at once instead of failing every remaining photo.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::json;

use crate::commands::CopyPicksArgs;
use crate::desktop::{rows, Desktop, Result};
use crate::lock;

/// The prefix every temporary copy name carries, so the next copy can
/// recognise (and remove) temporaries a crash or a cancelled copy left.
const TEMP_PREFIX: &str = ".conrod-copy-";
/// Report byte progress at most about this often while one file copies.
const REPORT_EVERY: u64 = 4 << 20;

/// The file's place from the album root down: `sub/IMG_1.CR3` for a photo in
/// a folder under the root, just its name at the root or outside it.
pub(crate) fn relative_layout(root: &Path, source: &Path) -> PathBuf {
    match source.strip_prefix(root) {
        Ok(relative) if !relative.as_os_str().is_empty() => relative.to_path_buf(),
        _ => source
            .file_name()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(source)),
    }
}

/// `target` with suffix `n`: `target` itself for 0, `stem_1.ext`,
/// `stem_2.ext`, ... after that.
fn suffixed(target: &Path, n: usize) -> PathBuf {
    if n == 0 {
        return target.to_path_buf();
    }
    let stem = target
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = target
        .extension()
        .map(|ext| ext.to_string_lossy().into_owned());
    let name = match &extension {
        Some(ext) if !ext.is_empty() => format!("{stem}_{n}.{ext}"),
        _ => format!("{stem}_{n}"),
    };
    target.with_file_name(name)
}

/// A size in plain words: bytes under a kilobyte, then KB, MB, GB.
fn plain_bytes(bytes: u64) -> String {
    match bytes {
        0 => "0 bytes".into(),
        1 => "1 byte".into(),
        b if b < 1024 => format!("{b} bytes"),
        b if b < (1 << 20) => format!("{} KB", b / 1024),
        b if b < (1 << 30) => format!("{} MB", b / (1 << 20)),
        b => format!("{:.1} GB", b as f64 / (1u64 << 30) as f64),
    }
}

/// One progress amount pair in one unit: "0.6 of 3.9 GB", never
/// "0 of 1.2 GB bytes". The unit follows the total.
fn amount_pair(done: u64, total: u64) -> (String, String) {
    if total < 1024 {
        (done.to_string(), format!("{total} bytes"))
    } else if total < (1 << 20) {
        (
            format!("{:.1}", done as f64 / 1024.0),
            format!("{:.1} KB", total as f64 / 1024.0),
        )
    } else if total < (1 << 30) {
        (
            format!("{:.1}", done as f64 / (1u64 << 20) as f64),
            format!("{:.1} MB", total as f64 / (1u64 << 20) as f64),
        )
    } else {
        (
            format!("{:.1}", done as f64 / (1u64 << 30) as f64),
            format!("{:.1} GB", total as f64 / (1u64 << 30) as f64),
        )
    }
}

/// One progress line: files and bytes, each with its total once.
fn progress_line(done_files: u64, total_files: u64, done_bytes: u64, total_bytes: u64) -> String {
    let (done, total) = amount_pair(done_bytes, total_bytes);
    format!("{done_files} of {total_files} photos, {done} of {total}")
}

fn photo_word(count: usize) -> &'static str {
    if count == 1 {
        "photo"
    } else {
        "photos"
    }
}

/// The result sentence: only counts that are not zero, singular forms
/// right, at most three failure reasons and "and N more" (the full list
/// is in the activity log). `hopeless` marks a copy stopped at once
/// because the destination was gone or full, so the rest were not
/// attempted and the tail says how many those were.
fn result_sentence(
    copied: usize,
    already: usize,
    failed_count: usize,
    reasons: &[String],
    cancelled: bool,
    hopeless: bool,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if copied > 0 {
        parts.push(format!("{copied} {} copied", photo_word(copied)));
    }
    if already > 0 {
        parts.push(format!(
            "{already} {} already there",
            if already == 1 { "was" } else { "were" }
        ));
    }
    if failed_count > 0 {
        let shown = reasons.len().min(3);
        let mut part = format!(
            "{failed_count} could not be copied: {}",
            reasons[..shown].join("; ")
        );
        let more = failed_count - shown;
        if more > 0 {
            if hopeless {
                part.push_str(&format!("; and {more} more were not copied"));
            } else {
                part.push_str(&format!("; and {more} more"));
            }
        }
        parts.push(part);
    }
    if parts.is_empty() {
        return "Cancelled.".to_string();
    }
    let mut sentence = parts.join(". ");
    if cancelled {
        sentence = format!("Cancelled. {sentence}");
    }
    if !sentence.ends_with('.') {
        sentence.push('.');
    }
    sentence
}

/// The plain refusal for too little space at the destination, the same
/// words before the copy starts and in the task after comparing.
fn space_refusal(dest_root: &Path, needed: u64, free: u64) -> String {
    format!(
        "Not enough space in {} to copy the picks: copying needs {} free, but only {} is left. Free some space or choose another folder.",
        dest_root.display(),
        plain_bytes(needed),
        plain_bytes(free)
    )
}

/// Whether an IO error is the destination filling up, in plain terms the
/// OS words for it (ENOSPC and friends).
fn is_storage_full(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::StorageFull || matches!(e.raw_os_error(), Some(28 | 112 | 122))
}

/// Why a file could not be read or copied, in words a photographer can
/// act on, with a plain sentence before any system error text: a missing
/// file says the card may be unplugged, a full disk says to free space.
fn missing_reason(source: &Path, e: &std::io::Error) -> String {
    use std::io::ErrorKind;
    let name = source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| source.display().to_string());
    match e.kind() {
        ErrorKind::NotFound => {
            format!(
                "{name} is not there. The card may be unplugged or the file may have been moved"
            )
        }
        ErrorKind::PermissionDenied => {
            format!("{name} could not be read: no permission ({e}). Check the file and try again")
        }
        _ if is_storage_full(e) => {
            format!("{name} could not be copied: the destination disk is full ({e}). Free some space and try again")
        }
        _ => format!("{name} could not be copied ({e})"),
    }
}

/// Whether two files hold identical bytes: size first, then content,
/// reporting the source bytes read so far and honouring Cancel between
/// chunks. An unreadable candidate is simply not identical.
fn same_content(
    a: &Path,
    b: &Path,
    stop: &AtomicBool,
    report: &mut dyn FnMut(u64),
) -> std::result::Result<bool, CopyError> {
    let size_a = match std::fs::metadata(a) {
        Ok(meta) => meta.len(),
        Err(_) => return Ok(false),
    };
    let size_b = match std::fs::metadata(b) {
        Ok(meta) => meta.len(),
        Err(_) => return Ok(false),
    };
    if size_a != size_b {
        return Ok(false);
    }
    let (mut fa, mut fb) = match (std::fs::File::open(a), std::fs::File::open(b)) {
        (Ok(fa), Ok(fb)) => (fa, fb),
        _ => return Ok(false),
    };
    let (mut ba, mut bb) = ([0u8; 65536], [0u8; 65536]);
    let (mut read, mut since_report) = (0u64, 0u64);
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(CopyError::Cancelled);
        }
        let (na, nb) = match (fa.read(&mut ba), fb.read(&mut bb)) {
            (Ok(na), Ok(nb)) => (na, nb),
            _ => return Ok(false),
        };
        if na != nb {
            return Ok(false);
        }
        if na == 0 {
            report(read);
            return Ok(true);
        }
        if ba[..na] != bb[..nb] {
            return Ok(false);
        }
        read += na as u64;
        since_report += na as u64;
        if since_report >= REPORT_EVERY {
            report(read);
            since_report = 0;
        }
    }
}

/// One planned file of the copy, decided before any byte moves.
struct PlanItem {
    source: PathBuf,
    /// The final name planned for it (unused for a failed plan).
    target: PathBuf,
    size: u64,
    state: PlanState,
}

#[derive(Clone)]
enum PlanState {
    Copy,
    /// The whole reason, ready to say: a missing source, a foreign id.
    Failed(String),
}

/// Temporaries a copy in this process is writing right now, by path:
/// cleanup must never delete one of those, whatever its age says.
fn active_temps() -> &'static std::sync::Mutex<HashSet<PathBuf>> {
    static ACTIVE: std::sync::OnceLock<std::sync::Mutex<HashSet<PathBuf>>> =
        std::sync::OnceLock::new();
    ACTIVE.get_or_init(|| std::sync::Mutex::new(HashSet::new()))
}

fn register_active_temp(path: &Path) {
    active_temps()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(path.to_path_buf());
}

fn unregister_active_temp(path: &Path) {
    active_temps()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(path);
}

/// Remove our temporaries a crashed or cancelled earlier copy left, but
/// only in the folders this copy itself writes to (never below them,
/// never through a link), and only when a temporary is not in use: not
/// one registered by a copy running now, and otherwise only when it has
/// been untouched for an hour. Returns how many were removed.
fn cleanup_stale_temps(folders: &[PathBuf]) -> usize {
    let mut removed = 0;
    for dir in folders {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            // file_type does not follow links: a symlinked entry is
            // neither descended into nor deleted.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if !kind.is_file() {
                continue;
            }
            let path = entry.path();
            if !path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with(TEMP_PREFIX))
            {
                continue;
            }
            if active_temps()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(&path)
            {
                continue;
            }
            let untouched = std::fs::metadata(&path)
                .and_then(|meta| meta.modified())
                .is_ok_and(|modified| {
                    modified
                        .elapsed()
                        .is_ok_and(|age| age >= std::time::Duration::from_secs(3600))
                });
            if untouched && std::fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

/// A temporary name in `parent` that does not exist yet, ours alone.
fn temp_path(parent: &Path, target: &Path) -> PathBuf {
    let stem: String = target
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|dur| dur.as_nanos())
        .unwrap_or_default();
    parent.join(format!(
        "{TEMP_PREFIX}{stem}-{}-{stamp}.part",
        std::process::id()
    ))
}

enum CopyError {
    /// This file failed; the rest of the copy goes on.
    Failed(String),
    /// The destination itself is gone, full or unwritable: stop at once
    /// instead of failing every remaining photo one by one.
    Hopeless(String),
    Cancelled,
}

/// A write-side failure in plain words, classified for the caller.
fn write_failure(name: &str, e: &std::io::Error) -> CopyError {
    use std::io::ErrorKind;
    if is_storage_full(e) {
        CopyError::Hopeless(format!(
            "{name} could not be copied: the destination disk is full ({e}). Free some space and try again"
        ))
    } else if e.kind() == ErrorKind::PermissionDenied {
        CopyError::Hopeless(format!(
            "{name} could not be copied: no permission to write there ({e}). Check the destination folder and try again"
        ))
    } else if e.kind() == ErrorKind::NotFound {
        CopyError::Hopeless(format!(
            "{name} could not be copied: the destination folder is not there ({e}). It may have been unplugged or moved"
        ))
    } else {
        CopyError::Failed(format!("{name} could not be copied ({e})"))
    }
}

fn remove_temp(path: &Path) {
    unregister_active_temp(path);
    let _ = std::fs::remove_file(path);
}

/// Copy one file to its temporary name, set the source's modified time on
/// it, flush it, check the size, then put it in its final name without
/// ever overwriting: the hard link fails where the name is taken, the
/// rename fallback (filesystems without links) checks the name is free
/// first. `report` gets the bytes written so far, throttled by the caller.
fn copy_one(
    source: &Path,
    target: &Path,
    size: u64,
    stop: &AtomicBool,
    report: &mut dyn FnMut(u64),
) -> std::result::Result<PathBuf, CopyError> {
    let fail = |reason: String| CopyError::Failed(reason);
    let Some(parent) = target.parent() else {
        return Err(fail(format!(
            "{} could not be copied: the copy folder has no parent folder",
            source.display()
        )));
    };
    if let Err(e) = std::fs::create_dir_all(parent) {
        return Err(CopyError::Hopeless(format!(
            "The destination folder {} could not be created. It may be gone, full or not writable ({e})",
            parent.display()
        )));
    }
    let source_name = source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| source.display().to_string());
    let mut reader = std::fs::File::open(source).map_err(|e| fail(missing_reason(source, &e)))?;
    let source_modified = reader.metadata().and_then(|meta| meta.modified()).ok();
    // The temporary is ours alone: create it new, in the destination
    // folder itself, so finishing it is a link or rename on one filesystem.
    let mut temp = None;
    for _ in 0..100 {
        let candidate = temp_path(parent, target);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                register_active_temp(&candidate);
                temp = Some((candidate, file));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(CopyError::Hopeless(format!(
                    "A temporary copy could not be created in {}. The destination may be gone, full or not writable ({e})",
                    parent.display()
                )));
            }
        }
    }
    let Some((temp_path, mut writer)) = temp else {
        return Err(fail(format!(
            "{source_name} could not be copied: could not create a temporary copy"
        )));
    };
    let discard = |writer: std::fs::File, temp_path: &Path| {
        drop(writer);
        remove_temp(temp_path);
    };
    let mut written: u64 = 0;
    let mut since_report: u64 = 0;
    let mut buf = [0u8; 65536];
    loop {
        if stop.load(Ordering::Relaxed) {
            discard(writer, &temp_path);
            return Err(CopyError::Cancelled);
        }
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if let Err(e) = writer.write_all(&buf[..n]) {
                    let failure = write_failure(&source_name, &e);
                    discard(writer, &temp_path);
                    return Err(failure);
                }
                written += n as u64;
                since_report += n as u64;
                if since_report >= REPORT_EVERY {
                    report(written);
                    since_report = 0;
                }
            }
            Err(e) => {
                let reason = missing_reason(source, &e);
                discard(writer, &temp_path);
                return Err(fail(reason));
            }
        }
    }
    // The copy carries the source's date, as copying always has; if the
    // destination will not take it, the copy still counts.
    if let Some(modified) = source_modified {
        let _ = writer.set_times(std::fs::FileTimes::new().set_modified(modified));
    }
    if let Err(e) = writer.flush().and_then(|()| writer.sync_all()) {
        let failure = write_failure(&source_name, &e);
        discard(writer, &temp_path);
        return Err(failure);
    }
    drop(writer);
    let on_disk = std::fs::metadata(&temp_path)
        .map(|meta| meta.len())
        .unwrap_or(u64::MAX);
    if on_disk != size || written != size {
        remove_temp(&temp_path);
        return Err(fail(format!(
            "{source_name} changed size while it was being copied"
        )));
    }
    // Finish without ever overwriting: try the planned name, then _1, _2.
    for n in 0..10_000 {
        let candidate = suffixed(target, n);
        match std::fs::hard_link(&temp_path, &candidate) {
            Ok(()) => {
                remove_temp(&temp_path);
                return Ok(candidate);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => {
                // No hard links here (some cards and drives): rename only
                // onto a name that is free right now.
                if candidate.exists() {
                    continue;
                }
                match std::fs::rename(&temp_path, &candidate) {
                    Ok(()) => {
                        unregister_active_temp(&temp_path);
                        return Ok(candidate);
                    }
                    Err(_) if candidate.exists() => continue,
                    Err(rename_err) => {
                        let failure = write_failure(&source_name, &rename_err);
                        remove_temp(&temp_path);
                        return Err(failure);
                    }
                }
            }
        }
    }
    remove_temp(&temp_path);
    Err(fail(format!(
        "{source_name} could not be copied: no free name at the destination"
    )))
}

/// What the comparison phase decided for one planned file.
enum WorkState {
    /// Copy to this final name (the first free suffixed name).
    Copy(PathBuf),
    AlreadyThere,
    /// Not yet decided (the run was cancelled or stopped first).
    Undecided,
}

/// The work of one copy, on its background thread (see
/// `crate::operations::launch`): stale temporaries in the folders this
/// copy writes to, then compare every file with what is at the
/// destination (progress and Cancel inside each file too), check the
/// exact free space for what is really left to copy, then copy. The
/// result sentence is the task detail; any failure also fails the task
/// with that sentence, as the preset apply does.
fn run_copy(
    desktop: &Desktop,
    dest_root: &Path,
    items: &[PlanItem],
    stop: &AtomicBool,
    task: &conrod_core::tasks::Task,
    free_override: Option<Option<u64>>,
) -> Result<()> {
    let mut folders: Vec<PathBuf> = Vec::new();
    for item in items {
        if let Some(parent) = item.target.parent() {
            if !folders.contains(&parent.to_path_buf()) {
                folders.push(parent.to_path_buf());
            }
        }
    }
    let stale = cleanup_stale_temps(&folders);
    if stale > 0 {
        desktop.hub.note(format!(
            "Copying picks: removed {stale} stale temporary file{} from an earlier copy",
            if stale == 1 { "" } else { "s" }
        ));
    }
    let total = items.len() as u64;
    let total_bytes: u64 = items.iter().map(|item| item.size).sum();
    task.progress(0, total);
    task.detail(format!(
        "Comparing photos: {}",
        progress_line(0, total, 0, total_bytes)
    ));
    let mut reasons: Vec<String> = Vec::new();
    let mut failed_count = 0usize;
    let mut cancelled = false;
    let mut work: Vec<WorkState> = Vec::with_capacity(items.len());
    let mut claimed: HashSet<PathBuf> = HashSet::new();
    // Comparing: already-there is decided here, along the whole suffixed
    // chain, with progress and Cancel inside every comparison.
    let mut compared_files = 0u64;
    let mut compared_bytes = 0u64;
    'compare: for item in items {
        if stop.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        match &item.state {
            PlanState::Failed(reason) => {
                failed_count += 1;
                reasons.push(reason.clone());
                desktop.hub.note(format!("Copying picks: {reason}"));
                work.push(WorkState::Undecided);
            }
            PlanState::Copy => {
                let mut decided = WorkState::Undecided;
                for n in 0..10_000 {
                    let candidate = suffixed(&item.target, n);
                    if claimed.contains(&candidate) {
                        continue;
                    }
                    if !candidate.exists() {
                        claimed.insert(candidate.clone());
                        decided = WorkState::Copy(candidate);
                        break;
                    }
                    let same_size = candidate.is_file()
                        && std::fs::metadata(&candidate).is_ok_and(|meta| meta.len() == item.size);
                    if same_size {
                        let mut report = |read: u64| {
                            task.progress(compared_files, total);
                            task.detail(format!(
                                "Comparing photos: {}",
                                progress_line(
                                    compared_files,
                                    total,
                                    compared_bytes + read,
                                    total_bytes
                                )
                            ));
                        };
                        match same_content(&item.source, &candidate, stop, &mut report) {
                            Ok(true) => {
                                claimed.insert(candidate.clone());
                                decided = WorkState::AlreadyThere;
                                break;
                            }
                            Ok(false) => {}
                            Err(CopyError::Cancelled) => {
                                cancelled = true;
                                break 'compare;
                            }
                            Err(_) => {}
                        }
                    }
                }
                work.push(decided);
            }
        }
        compared_files += 1;
        compared_bytes += item.size;
        task.progress(compared_files, total);
        task.detail(format!(
            "Comparing photos: {}",
            progress_line(compared_files, total, compared_bytes, total_bytes)
        ));
    }
    // The exact free-space check, after comparing: what is really left
    // to copy must fit, in the same plain words as the quick check.
    if !cancelled {
        let needed: u64 = items
            .iter()
            .zip(work.iter())
            .filter(|(_, state)| matches!(state, WorkState::Copy(_)))
            .map(|(item, _)| item.size)
            .sum();
        let free = match free_override {
            Some(given) => given,
            None => conrod_io::assets::free_bytes(dest_root),
        };
        if let Some(free) = free {
            if free < needed {
                let sentence = space_refusal(dest_root, needed, free);
                task.detail(sentence.clone());
                return Err(sentence);
            }
        }
    }
    // Copying: each decided file, in plan order.
    let (mut copied, mut already) = (0usize, 0usize);
    let mut copied_bytes = 0u64;
    let mut hopeless = false;
    if !cancelled {
        let mut resolved = items
            .iter()
            .zip(work.iter())
            .filter(|(_, state)| !matches!(state, WorkState::Copy(_)))
            .count() as u64;
        for (index, item) in items.iter().enumerate() {
            if stop.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }
            match &work[index] {
                WorkState::AlreadyThere => {
                    already += 1;
                    copied_bytes += item.size;
                    resolved += 1;
                }
                // Plan failures were already resolved (and counted) in
                // the comparing phase.
                WorkState::Undecided => {}
                WorkState::Copy(final_target) => {
                    let base_files = resolved;
                    let base_bytes = copied_bytes;
                    let mut report = |written: u64| {
                        task.progress(base_files, total);
                        task.detail(progress_line(
                            base_files,
                            total,
                            base_bytes + written,
                            total_bytes,
                        ));
                    };
                    match copy_one(&item.source, final_target, item.size, stop, &mut report) {
                        Ok(_) => {
                            copied += 1;
                            copied_bytes += item.size;
                        }
                        Err(CopyError::Cancelled) => {
                            cancelled = true;
                            break;
                        }
                        Err(CopyError::Failed(reason)) => {
                            failed_count += 1;
                            reasons.push(reason.clone());
                            desktop.hub.note(format!("Copying picks: {reason}"));
                        }
                        Err(CopyError::Hopeless(reason)) => {
                            failed_count += 1;
                            reasons.push(reason.clone());
                            desktop.hub.note(format!("Copying picks: {reason}"));
                            hopeless = true;
                            // The rest of the copy is not attempted: already
                            // decided files still count as there, planned
                            // copies count as not copied.
                            for (rest_item, rest_state) in
                                items.iter().zip(work.iter()).skip(index + 1)
                            {
                                let _ = rest_item;
                                match rest_state {
                                    WorkState::AlreadyThere => already += 1,
                                    WorkState::Copy(_) => failed_count += 1,
                                    WorkState::Undecided => {}
                                }
                            }
                            break;
                        }
                    }
                }
            }
            if matches!(work[index], WorkState::Copy(_)) {
                resolved += 1;
            }
            task.progress(resolved, total);
            task.detail(progress_line(resolved, total, copied_bytes, total_bytes));
        }
    } else {
        // Cancelled while comparing: the decided already-there files are
        // counted as there; nothing was copied.
        already = work
            .iter()
            .filter(|state| matches!(state, WorkState::AlreadyThere))
            .count();
    }
    let sentence = result_sentence(copied, already, failed_count, &reasons, cancelled, hopeless);
    task.detail(sentence.clone());
    if failed_count > 0 && !cancelled {
        return Err(sentence);
    }
    Ok(())
}

/// `path` resolved through its nearest existing parent: the parent is
/// canonicalized (links, `.` and `..` and letter case on Windows settled
/// by the filesystem), the rest is appended component by component. A
/// folder that does not exist yet therefore still lands on the real
/// folder it will be, instead of comparing as typed text.
fn resolve_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::RootDir => out.push(Path::new("/")),
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(name) => {
                out.push(name);
                // Settle this step against the filesystem where it
                // exists: links followed, letter case as on disk.
                if let Ok(canon) = dunce::canonicalize(&out) {
                    out = canon;
                }
            }
        }
    }
    out
}

/// Whether `dest` is the album folder or inside it, both resolved
/// through their nearest existing parents.
fn inside_album(root: &Path, dest: &Path) -> bool {
    let (root, dest) = (resolve_path(root), resolve_path(dest));
    dest == root || dest.starts_with(&root)
}

/// Whether any name along the suffixed chain at `exact` exists with the
/// source's size: sizes only, for the quick free-space refusal. Such a
/// file may turn out identical (then it needs no space) or not (the
/// exact check in the task decides), so the quick check must not refuse
/// a copy whose files are mostly there already.
fn has_same_size_candidate(exact: &Path, size: u64) -> bool {
    for n in 0..10_000 {
        let candidate = suffixed(exact, n);
        if !candidate.exists() {
            return false;
        }
        if candidate.is_file() && std::fs::metadata(&candidate).is_ok_and(|meta| meta.len() == size)
        {
            return true;
        }
    }
    false
}

/// Copy the originals named by `ids` (each a frame of this album) to
/// `destination`, preserving the layout from the album root down, in the
/// background. The reply is the operation (`Copying picks:<job>`, with
/// its task id) under which progress and the result are reported: the
/// task detail ends with the counts and every failure's reason, and any
/// failure fails the task with that sentence. Refused before anything
/// starts, in plain words: a destination inside the album folder, or
/// (sizes only) too little free space for what the copy needs; the
/// exact free-space check runs in the task after comparing.
pub fn copy_picks(d: &Arc<Desktop>, a: &CopyPicksArgs) -> Result<serde_json::Value> {
    copy_picks_with_free_space(d, a, None)
}

/// `copy_picks` with the free-space answer given: `None` asks the OS,
/// `Some(free)` is the answer (tests refuse the copy with `Some(Some(0))`
/// instead of needing a full disk).
pub(crate) fn copy_picks_with_free_space(
    d: &Arc<Desktop>,
    a: &CopyPicksArgs,
    free_override: Option<Option<u64>>,
) -> Result<serde_json::Value> {
    let destination = a.destination.trim();
    if destination.is_empty() {
        return Err("Choose a folder to copy the picks to".into());
    }
    if a.ids.is_empty() {
        return Err("No picks to copy".into());
    }
    crate::library::require_job(d, a.job_id)?;
    let (root, rows_found) = {
        let db = lock(&d.reader);
        let root: String = db
            .query_row("SELECT root FROM jobs WHERE id=?", [a.job_id], |r| r.get(0))
            .map_err(crate::err)?;
        let wanted: Vec<String> = a.ids.iter().map(i64::to_string).collect();
        let sql = format!(
            "SELECT id,path FROM images WHERE job_id=? AND id IN ({})",
            wanted.join(",")
        );
        (root, rows(&db, &sql, [a.job_id])?)
    };
    let root = PathBuf::from(&root);
    let dest_root = PathBuf::from(destination);
    if inside_album(&root, &dest_root) {
        return Err(format!(
            "Choose a folder outside the album folder to copy the picks to. {} is inside {}.",
            dest_root.display(),
            root.display()
        ));
    }
    if let Err(e) = std::fs::create_dir_all(&dest_root) {
        return Err(format!(
            "Could not use {} as the copy folder: {}",
            dest_root.display(),
            if e.kind() == std::io::ErrorKind::NotFound {
                "the folder is not there. The card may be unplugged.".to_string()
            } else {
                e.to_string()
            }
        ));
    }
    let mut by_id: HashMap<i64, String> = HashMap::new();
    for row in &rows_found {
        if let (Some(id), Some(path)) = (row["id"].as_i64(), row["path"].as_str()) {
            by_id.insert(id, path.to_string());
        }
    }
    let mut seen: HashSet<i64> = HashSet::new();
    let mut items: Vec<PlanItem> = Vec::new();
    for id in &a.ids {
        if !seen.insert(*id) {
            continue;
        }
        let Some(source_text) = by_id.get(id) else {
            items.push(PlanItem {
                source: PathBuf::new(),
                target: dest_root.clone(),
                size: 0,
                state: PlanState::Failed(format!("photo {id} is not in this album")),
            });
            continue;
        };
        let source = PathBuf::from(source_text);
        let exact = dest_root.join(relative_layout(&root, &source));
        let source_meta = match std::fs::metadata(&source) {
            Ok(meta) => meta,
            Err(e) => {
                let reason = missing_reason(&source, &e);
                items.push(PlanItem {
                    source,
                    target: exact,
                    size: 0,
                    state: PlanState::Failed(reason),
                });
                continue;
            }
        };
        if !source_meta.is_file() {
            items.push(PlanItem {
                source: source.clone(),
                target: exact,
                size: 0,
                state: PlanState::Failed(format!("{} is not a file", source.display())),
            });
            continue;
        }
        // Only the exact name is planned here. Whether a file is already
        // there (anywhere along its suffixed chain) is decided in the
        // background task, with progress and Cancel.
        items.push(PlanItem {
            source,
            target: exact,
            size: source_meta.len(),
            state: PlanState::Copy,
        });
    }
    // The quick refusal, sizes only: a file needs its size unless a
    // same-size file already stands anywhere along its chain (it may
    // turn out identical, and then it needs nothing). The exact check
    // after comparing in the task refuses with the same words.
    let needed: u64 = items
        .iter()
        .filter(|item| matches!(item.state, PlanState::Copy))
        .filter(|item| !has_same_size_candidate(&item.target, item.size))
        .map(|item| item.size)
        .sum();
    let free = match free_override {
        Some(given) => given,
        None => conrod_io::assets::free_bytes(&dest_root),
    };
    if let Some(free) = free {
        if free < needed {
            return Err(space_refusal(&dest_root, needed, free));
        }
    }
    let total = items.len();
    let destination_text = dest_root.to_string_lossy().into_owned();
    let launched =
        crate::operations::launch(d, a.job_id, "Copying picks", move |desktop, stop, task| {
            run_copy(desktop, &dest_root, &items, stop, task, free_override)
        })?;
    Ok(json!({
        "operation": launched["operation"],
        "task": launched["task"],
        "destination": destination_text,
        "total": total,
        "neededBytes": needed,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::Lib;
    use serde_json::json;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch(tag: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("conrod-{tag}-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn copying_keeps_the_layout_never_overwrites_and_leaves_the_sources_alone() {
        let lib = Lib::new("copy-picks");
        let dest = scratch("copy-picks-dest");
        let a = lib.frame("day/IMG_1.CR3", None);
        let b = lib.frame("IMG_2.CR3", None);
        for (name, bytes) in [
            ("day/IMG_1.CR3", b"one".as_slice()),
            ("IMG_2.CR3", b"two".as_slice()),
        ] {
            let path = lib.root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, bytes).unwrap();
        }
        // A sidecar beside a source: copying the photo must not touch it.
        std::fs::write(lib.root.join("day/IMG_1.xmp"), b"<xmp/>").unwrap();
        // What is already at the destination keeps its bytes.
        std::fs::create_dir_all(dest.join("day")).unwrap();
        std::fs::write(dest.join("day/IMG_1.CR3"), b"already here").unwrap();
        let before_a = std::fs::read(lib.root.join("day/IMG_1.CR3")).unwrap();
        let mtime_a = std::fs::metadata(lib.root.join("day/IMG_1.CR3"))
            .unwrap()
            .modified()
            .unwrap();

        let out = lib
            .run(
                "copy_picks",
                json!({
                    "jobId": lib.job,
                    "destination": dest.to_string_lossy(),
                    "ids": [a, b, a],
                }),
            )
            .unwrap();
        assert_eq!(
            out["operation"],
            format!("Copying picks:{}", lib.job),
            "the copy runs in the background: {out}"
        );
        assert_eq!(out["total"], 2, "{out}");
        let task = wait_copy(&lib);
        assert_eq!(task["state"], "done", "{task}");
        assert!(
            task["detail"].as_str().unwrap().contains("2 photos copied"),
            "the result counts what landed: {task}"
        );
        assert_eq!(
            std::fs::read(dest.join("day/IMG_1.CR3")).unwrap(),
            b"already here"
        );
        assert_eq!(std::fs::read(dest.join("day/IMG_1_1.CR3")).unwrap(), b"one");
        assert_eq!(std::fs::read(dest.join("IMG_2.CR3")).unwrap(), b"two");
        assert!(!dest.join("day/IMG_1.xmp").exists(), "no sidecar is copied");
        assert_eq!(
            std::fs::read(lib.root.join("day/IMG_1.CR3")).unwrap(),
            before_a
        );
        assert_eq!(
            std::fs::metadata(lib.root.join("day/IMG_1.CR3"))
                .unwrap()
                .modified()
                .unwrap(),
            mtime_a,
            "the source file itself is untouched"
        );
        assert_eq!(
            std::fs::read(lib.root.join("day/IMG_1.xmp")).unwrap(),
            b"<xmp/>"
        );
        std::fs::remove_dir_all(&dest).ok();
    }

    #[test]
    fn a_missing_source_or_a_foreign_id_is_a_named_failure_not_a_stop() {
        let lib = Lib::new("copy-picks-fail");
        let dest = scratch("copy-picks-fail-dest");
        let good = lib.frame("good.CR3", None);
        let gone = lib.frame("gone.CR3", None);
        std::fs::write(lib.root.join("good.CR3"), b"good").unwrap();
        let out = lib
            .run(
                "copy_picks",
                json!({
                    "jobId": lib.job,
                    "destination": dest.to_string_lossy(),
                    "ids": [good, gone, 999_999],
                }),
            )
            .unwrap();
        assert_eq!(
            out["operation"],
            format!("Copying picks:{}", lib.job),
            "the copy runs in the background: {out}"
        );
        let task = wait_copy(&lib);
        assert_eq!(
            task["state"], "failed",
            "any failure fails the task: {task}"
        );
        let detail = task["detail"].as_str().unwrap();
        assert!(detail.contains("1 photo copied"), "{task}");
        assert!(detail.contains("2 could not be copied:"), "{task}");
        assert!(
            task["error"]
                .as_str()
                .is_some_and(|error| error.contains("1 photo copied")),
            "the counts ride on the failure itself: {task}"
        );
        assert!(
            detail.contains("gone.CR3 is not there. The card may be unplugged"),
            "the missing file and why are named: {task}"
        );
        assert!(
            detail.contains("is not in this album"),
            "the foreign id and why are named: {task}"
        );
        assert_eq!(std::fs::read(dest.join("good.CR3")).unwrap(), b"good");
        assert!(lib
            .run(
                "copy_picks",
                json!({"jobId": lib.job, "destination": dest.to_string_lossy(), "ids": []})
            )
            .is_err());
        std::fs::remove_dir_all(&dest).ok();
    }

    /// Wait for the newest Copying picks task to end and return it.
    fn wait_copy(lib: &Lib) -> serde_json::Value {
        for _ in 0..2400 {
            let task = lib.task("Copying picks");
            if ["done", "failed", "cancelled"].contains(&task["state"].as_str().unwrap_or("")) {
                return task;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the copy task did not finish");
    }

    fn files_under(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for entry in std::fs::read_dir(&d).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    out.push(path);
                }
            }
        }
        out.sort();
        out
    }

    fn temp_files(dir: &Path) -> Vec<PathBuf> {
        files_under(dir)
            .into_iter()
            .filter(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with(".conrod-copy-"))
            })
            .collect()
    }

    fn copy(lib: &Lib, dest: &Path, ids: &[i64]) -> serde_json::Value {
        lib.run(
            "copy_picks",
            json!({
                "jobId": lib.job,
                "destination": dest.to_string_lossy(),
                "ids": ids,
            }),
        )
        .unwrap()
    }

    #[test]
    fn pressing_copy_twice_copies_nothing_the_second_time() {
        let lib = Lib::new("copy-picks-twice");
        let dest = scratch("copy-picks-twice-dest");
        let a = lib.frame("IMG_1.CR3", None);
        let b = lib.frame("IMG_2.CR3", None);
        std::fs::write(lib.root.join("IMG_1.CR3"), b"one").unwrap();
        std::fs::write(lib.root.join("IMG_2.CR3"), b"two").unwrap();
        // IMG_1 is already at the destination, byte for byte.
        std::fs::write(dest.join("IMG_1.CR3"), b"one").unwrap();

        copy(&lib, &dest, &[a, b]);
        let first = wait_copy(&lib);
        let detail = first["detail"].as_str().unwrap();
        assert!(detail.contains("1 photo copied"), "{first}");
        assert!(detail.contains("1 was already there"), "{first}");

        copy(&lib, &dest, &[a, b]);
        let second = wait_copy(&lib);
        let detail = second["detail"].as_str().unwrap();
        assert!(!detail.contains("copied."), "{second}");
        assert!(detail.contains("2 were already there"), "{second}");
        let names: Vec<String> = files_under(&dest)
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            vec!["IMG_1.CR3".to_string(), "IMG_2.CR3".to_string()],
            "pressing twice adds no suffixed copies"
        );
        std::fs::remove_dir_all(&dest).ok();
    }

    #[test]
    fn a_destination_inside_the_album_folder_is_refused() {
        let lib = Lib::new("copy-picks-inside");
        let dest = lib.root.join("picks-inside");
        let a = lib.frame("IMG_1.CR3", None);
        std::fs::write(lib.root.join("IMG_1.CR3"), b"one").unwrap();
        let err = lib
            .run(
                "copy_picks",
                json!({
                    "jobId": lib.job,
                    "destination": dest.to_string_lossy(),
                    "ids": [a],
                }),
            )
            .unwrap_err();
        assert!(err.contains("outside the album"), "{err}");
        assert!(!dest.exists(), "the refused copy created nothing");
    }

    #[test]
    fn not_enough_free_space_says_how_much_is_needed() {
        let lib = Lib::new("copy-picks-space");
        let dest = scratch("copy-picks-space-dest");
        let a = lib.frame("IMG_1.CR3", None);
        let b = lib.frame("IMG_2.CR3", None);
        std::fs::write(lib.root.join("IMG_1.CR3"), b"one").unwrap();
        std::fs::write(lib.root.join("IMG_2.CR3"), b"two!!").unwrap();
        let args = crate::commands::CopyPicksArgs {
            job_id: lib.job,
            destination: dest.to_string_lossy().into_owned(),
            ids: vec![a, b],
        };
        let err = copy_picks_with_free_space(lib.d(), &args, Some(Some(0))).unwrap_err();
        assert!(err.contains("Not enough space"), "{err}");
        assert!(err.contains("needs 8 bytes free"), "{err}");
        assert!(err.contains("only 0 bytes is left"), "{err}");
        assert!(
            files_under(&dest).is_empty(),
            "nothing was copied into a folder without room"
        );
        let out = copy_picks_with_free_space(lib.d(), &args, Some(Some(8))).unwrap();
        assert_eq!(out["neededBytes"], 8, "{out}");
        let task = wait_copy(&lib);
        assert_eq!(task["state"], "done", "{task}");
        std::fs::remove_dir_all(&dest).ok();
    }

    fn age_a_file(path: &Path, seconds_ago: u64) {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(
            std::time::SystemTime::now() - std::time::Duration::from_secs(seconds_ago),
        ))
        .unwrap();
    }

    #[test]
    fn stale_temporaries_are_cleaned_only_when_old_and_not_in_use() {
        let lib = Lib::new("copy-picks-stale");
        let dest = scratch("copy-picks-stale-dest");
        let a = lib.frame("IMG_1.CR3", None);
        let b = lib.frame("sub/IMG_2.CR3", None);
        std::fs::write(lib.root.join("IMG_1.CR3"), b"one").unwrap();
        std::fs::create_dir_all(lib.root.join("sub")).unwrap();
        std::fs::write(lib.root.join("sub/IMG_2.CR3"), b"two").unwrap();
        std::fs::create_dir_all(dest.join("sub")).unwrap();
        std::fs::create_dir_all(dest.join("other")).unwrap();
        // Old temporaries in the folders this copy writes to: cleaned.
        for stale in [
            dest.join(".conrod-copy-ancient.part"),
            dest.join("sub/.conrod-copy-ancient2.part"),
        ] {
            std::fs::write(&stale, b"junk").unwrap();
            age_a_file(&stale, 7200);
        }
        // A fresh temporary (another copy may be writing it): kept.
        let fresh = dest.join(".conrod-copy-fresh.part");
        std::fs::write(&fresh, b"junk").unwrap();
        // An old temporary still in use by a running copy: kept.
        let in_use = dest.join("sub/.conrod-copy-inuse.part");
        std::fs::write(&in_use, b"junk").unwrap();
        age_a_file(&in_use, 7200);
        register_active_temp(&in_use);
        // An old temporary in a folder this copy does not write to: kept.
        let elsewhere = dest.join("other/.conrod-copy-ancient.part");
        std::fs::write(&elsewhere, b"junk").unwrap();
        age_a_file(&elsewhere, 7200);
        // A symlink with a temporary's name: never followed or deleted.
        #[cfg(unix)]
        {
            let victim = dest.join("victim.txt");
            std::fs::write(&victim, b"keep me").unwrap();
            std::os::unix::fs::symlink(&victim, dest.join("sub/.conrod-copy-link.part")).unwrap();
        }

        copy(&lib, &dest, &[a, b]);
        let task = wait_copy(&lib);
        assert_eq!(task["state"], "done", "{task}");
        assert!(
            !dest.join(".conrod-copy-ancient.part").exists(),
            "old temp in a written folder is cleaned"
        );
        assert!(!dest.join("sub/.conrod-copy-ancient2.part").exists());
        assert!(fresh.exists(), "a fresh temporary is left alone");
        assert!(in_use.exists(), "a temporary in use is left alone");
        assert!(
            elsewhere.exists(),
            "folders this copy does not write to are not walked"
        );
        #[cfg(unix)]
        {
            assert!(
                dest.join("sub/.conrod-copy-link.part")
                    .symlink_metadata()
                    .is_ok(),
                "a symlink is never deleted through"
            );
            assert_eq!(std::fs::read(dest.join("victim.txt")).unwrap(), b"keep me");
        }
        assert_eq!(std::fs::read(dest.join("IMG_1.CR3")).unwrap(), b"one");
        assert_eq!(std::fs::read(dest.join("sub/IMG_2.CR3")).unwrap(), b"two");
        unregister_active_temp(&in_use);
        std::fs::remove_dir_all(&dest).ok();
    }

    #[test]
    fn a_photo_saved_as_a_suffixed_name_is_already_there_on_the_next_press() {
        let lib = Lib::new("copy-picks-suffixed");
        let dest = scratch("copy-picks-suffixed-dest");
        let a = lib.frame("IMG_1.CR3", None);
        std::fs::write(lib.root.join("IMG_1.CR3"), b"one").unwrap();
        std::fs::write(dest.join("IMG_1.CR3"), b"someone else's photo").unwrap();
        std::fs::write(dest.join("IMG_1_1.CR3"), b"one").unwrap();

        copy(&lib, &dest, &[a]);
        let task = wait_copy(&lib);
        assert_eq!(task["state"], "done", "{task}");
        assert!(
            task["detail"]
                .as_str()
                .unwrap()
                .contains("1 was already there"),
            "{task}"
        );
        assert!(
            !dest.join("IMG_1_2.CR3").exists(),
            "no further copy was added"
        );
        assert_eq!(
            std::fs::read(dest.join("IMG_1.CR3")).unwrap(),
            b"someone else's photo"
        );
        std::fs::remove_dir_all(&dest).ok();
    }

    #[test]
    fn a_copy_keeps_the_sources_modified_time() {
        let lib = Lib::new("copy-picks-mtime");
        let dest = scratch("copy-picks-mtime-dest");
        let a = lib.frame("IMG_1.CR3", None);
        let source = lib.root.join("IMG_1.CR3");
        std::fs::write(&source, b"one").unwrap();
        let taken = std::time::UNIX_EPOCH + std::time::Duration::from_secs(123456789);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&source)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(taken))
            .unwrap();

        copy(&lib, &dest, &[a]);
        let task = wait_copy(&lib);
        assert_eq!(task["state"], "done", "{task}");
        assert_eq!(
            std::fs::metadata(dest.join("IMG_1.CR3"))
                .unwrap()
                .modified()
                .unwrap(),
            taken,
            "the copy carries the source date, not today's"
        );
        std::fs::remove_dir_all(&dest).ok();
    }

    #[test]
    fn a_folder_outside_the_album_through_dotdot_is_allowed() {
        let lib = Lib::new("copy-picks-dotdot");
        let a = lib.frame("IMG_1.CR3", None);
        std::fs::write(lib.root.join("IMG_1.CR3"), b"one").unwrap();
        // Lexically under the album root, really beside it: root/sub/../..
        let dest = lib.root.join("sub/../../outside-picks");
        let resolved = lib.root.parent().unwrap().join("outside-picks");
        let _ = std::fs::remove_dir_all(&resolved);
        copy(&lib, &dest, &[a]);
        let task = wait_copy(&lib);
        assert_eq!(task["state"], "done", "{task}");
        assert_eq!(std::fs::read(resolved.join("IMG_1.CR3")).unwrap(), b"one");
        std::fs::remove_dir_all(&resolved).ok();
    }

    #[test]
    fn mostly_already_there_needs_no_free_space() {
        let lib = Lib::new("copy-picks-mostly");
        let dest = scratch("copy-picks-mostly-dest");
        let a = lib.frame("IMG_1.CR3", None);
        let b = lib.frame("IMG_2.CR3", None);
        std::fs::write(lib.root.join("IMG_1.CR3"), b"one").unwrap();
        std::fs::write(lib.root.join("IMG_2.CR3"), b"two").unwrap();
        std::fs::write(dest.join("IMG_1.CR3"), b"one").unwrap();
        std::fs::write(dest.join("IMG_2.CR3"), b"two").unwrap();
        let args = crate::commands::CopyPicksArgs {
            job_id: lib.job,
            destination: dest.to_string_lossy().into_owned(),
            ids: vec![a, b],
        };
        let out = copy_picks_with_free_space(lib.d(), &args, Some(Some(0))).unwrap();
        assert_eq!(
            out["neededBytes"], 0,
            "sizes only: both may already be there: {out}"
        );
        let task = wait_copy(&lib);
        let detail = task["detail"].as_str().unwrap();
        assert_eq!(task["state"], "done", "{task}");
        assert!(detail.contains("2 were already there"), "{task}");
        std::fs::remove_dir_all(&dest).ok();
    }

    #[test]
    fn the_exact_free_space_check_in_the_task_refuses_and_copies_nothing() {
        let lib = Lib::new("copy-picks-exact-space");
        let dest = scratch("copy-picks-exact-space-dest");
        let a = lib.frame("IMG_1.CR3", None);
        std::fs::write(lib.root.join("IMG_1.CR3"), b"12345678").unwrap();
        // Same size, different content: the quick sizes-only check lets it
        // start, the comparison in the task then refuses it.
        std::fs::write(dest.join("IMG_1.CR3"), b"87654321").unwrap();
        let args = crate::commands::CopyPicksArgs {
            job_id: lib.job,
            destination: dest.to_string_lossy().into_owned(),
            ids: vec![a],
        };
        copy_picks_with_free_space(lib.d(), &args, Some(Some(4))).unwrap();
        let task = wait_copy(&lib);
        assert_eq!(task["state"], "failed", "{task}");
        let words = task["error"].as_str().unwrap_or_default();
        assert!(words.contains("Not enough space"), "{task}");
        assert!(words.contains("needs 8 bytes free"), "{task}");
        assert!(words.contains("only 4 bytes is left"), "{task}");
        assert_eq!(std::fs::read(dest.join("IMG_1.CR3")).unwrap(), b"87654321");
        assert!(!dest.join("IMG_1_1.CR3").exists(), "nothing was copied");
        std::fs::remove_dir_all(&dest).ok();
    }

    #[test]
    fn a_blocked_destination_stops_at_once_and_says_how_many_were_not_copied() {
        let lib = Lib::new("copy-picks-blocked");
        let dest = scratch("copy-picks-blocked-dest");
        let a = lib.frame("sub/IMG_1.CR3", None);
        let b = lib.frame("IMG_2.CR3", None);
        std::fs::create_dir_all(lib.root.join("sub")).unwrap();
        std::fs::write(lib.root.join("sub/IMG_1.CR3"), b"one").unwrap();
        std::fs::write(lib.root.join("IMG_2.CR3"), b"two").unwrap();
        // The destination subfolder is a file: its folder cannot be made.
        std::fs::write(dest.join("sub"), b"blocker").unwrap();

        copy(&lib, &dest, &[a, b]);
        let task = wait_copy(&lib);
        assert_eq!(task["state"], "failed", "{task}");
        let detail = task["detail"].as_str().unwrap();
        assert!(detail.contains("2 could not be copied:"), "{detail}");
        assert!(
            detail.contains("more were not copied"),
            "the count not attempted is said: {detail}"
        );
        assert!(
            !dest.join("IMG_2.CR3").exists(),
            "the remaining photo was not attempted"
        );
        assert_eq!(std::fs::read(dest.join("sub")).unwrap(), b"blocker");
        std::fs::remove_dir_all(&dest).ok();
    }

    #[test]
    fn progress_and_result_wording() {
        assert_eq!(
            progress_line(12, 80, 644245094, 4187594630),
            "12 of 80 photos, 0.6 of 3.9 GB"
        );
        let reason =
            "IMG_1.CR3 is not there. The card may be unplugged or the file may have been moved";
        assert_eq!(
            result_sentence(74, 5, 1, &[reason.to_string()], false, false),
            "74 photos copied. 5 were already there. 1 could not be copied: IMG_1.CR3 is not there. The card may be unplugged or the file may have been moved."
        );
        assert_eq!(
            result_sentence(1, 1, 1, &["x".to_string()], false, false),
            "1 photo copied. 1 was already there. 1 could not be copied: x."
        );
        assert_eq!(
            result_sentence(
                0,
                0,
                5,
                &["a".into(), "b".into(), "c".into(), "d".into(), "e".into()],
                false,
                false
            ),
            "5 could not be copied: a; b; c; and 2 more."
        );
    }

    fn big_files(lib: &Lib, count: usize, each: usize) -> Vec<i64> {
        let mut ids = Vec::new();
        for i in 0..count {
            let name = format!("IMG_{i}.CR3");
            let id = lib.frame(&name, None);
            std::fs::write(lib.root.join(&name), vec![(i + 1) as u8; each]).unwrap();
            ids.push(id);
        }
        ids
    }

    #[test]
    fn only_one_copy_at_a_time_per_album() {
        let lib = Lib::new("copy-picks-one");
        let dest = scratch("copy-picks-one-dest");
        let ids = big_files(&lib, 6, 16 << 20);
        copy(&lib, &dest, &ids);
        let err = lib
            .run(
                "copy_picks",
                json!({
                    "jobId": lib.job,
                    "destination": dest.to_string_lossy(),
                    "ids": ids,
                }),
            )
            .unwrap_err();
        assert!(
            err.contains("background operation"),
            "a second copy while one runs is refused: {err}"
        );
        let task = wait_copy(&lib);
        assert_eq!(task["state"], "done", "{task}");
        assert!(
            task["detail"].as_str().unwrap().contains("6 photos copied"),
            "{task}"
        );
        std::fs::remove_dir_all(&dest).ok();
    }

    #[test]
    fn a_cancelled_copy_leaves_no_file_that_looks_finished() {
        let lib = Lib::new("copy-picks-cancel");
        let dest = scratch("copy-picks-cancel-dest");
        let ids = big_files(&lib, 8, 8 << 20);
        let out = copy(&lib, &dest, &ids);
        let key = out["operation"].as_str().unwrap().to_string();
        lib.run("cancel_operation", json!({"key": key})).unwrap();
        for _ in 0..2400 {
            if lock(&lib.d().operations).is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let task = wait_copy(&lib);
        assert_eq!(task["state"], "cancelled", "{task}");
        assert!(
            task["detail"].as_str().unwrap().starts_with("Cancelled."),
            "the cancelled result says so first: {task}"
        );
        assert!(
            temp_files(&dest).is_empty(),
            "no temporaries are left behind: {:?}",
            temp_files(&dest)
        );
        for file in files_under(&dest) {
            let name = file.file_name().unwrap().to_string_lossy().into_owned();
            let bytes = std::fs::read(&file).unwrap();
            assert!(
                bytes.len() == (8 << 20) && bytes.iter().all(|b| *b == bytes[0]),
                "{name} at the destination is whole, never part-copied"
            );
        }
        std::fs::remove_dir_all(&dest).ok();
    }

    #[test]
    fn relative_layout_keeps_the_folder_under_the_root_and_falls_back_to_the_name() {
        let root = Path::new("/shoot");
        assert_eq!(
            relative_layout(root, Path::new("/shoot/day/a.CR3")),
            PathBuf::from("day").join("a.CR3")
        );
        assert_eq!(
            relative_layout(root, Path::new("/shoot/a.CR3")),
            PathBuf::from("a.CR3")
        );
        assert_eq!(
            relative_layout(root, Path::new("/elsewhere/a.CR3")),
            PathBuf::from("a.CR3")
        );
    }
}
