//! A scan that did not finish, in the words a photographer can act on. The
//! engine sends one raw error string; this turns it into a kind, a plain reason
//! and a Resume prompt, so the scan screen can keep it in view instead of a
//! six-second toast.
//!
//! Port of `frontend/src/lib/scanError.mjs`.

use std::sync::OnceLock;

use regex::Regex;

use crate::i18n::t;
use crate::types::{Job, ScanProgress, Status};

/// The plain-language family a failure falls into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanErrorKind {
    DiskFull,
    FolderMissing,
    NasUnreachable,
    ModelFailed,
    Unknown,
}

impl ScanErrorKind {
    pub fn id(self) -> &'static str {
        match self {
            ScanErrorKind::DiskFull => "disk_full",
            ScanErrorKind::FolderMissing => "folder_missing",
            ScanErrorKind::NasUnreachable => "nas_unreachable",
            ScanErrorKind::ModelFailed => "model_failed",
            ScanErrorKind::Unknown => "unknown",
        }
    }

    /// The headline a photographer reads.
    pub fn title(self) -> &'static str {
        match self {
            ScanErrorKind::DiskFull => "The disk is full",
            ScanErrorKind::FolderMissing => "Conrod lost the folder",
            ScanErrorKind::NasUnreachable => "The network drive is offline",
            ScanErrorKind::ModelFailed => "Conrod could not start reading",
            ScanErrorKind::Unknown => "The scan did not finish",
        }
    }
}

/// A compiled pattern, built once.
fn pattern(slot: &'static OnceLock<Regex>, source: &str) -> &'static Regex {
    slot.get_or_init(|| Regex::new(source).expect("scan error pattern compiles"))
}

/// The last path segment, so a long root reads as "Bathurst 1000", not the
/// whole path.
fn folder_name(root: &str) -> &str {
    root.split(['\\', '/'])
        .filter(|part| !part.is_empty())
        .last()
        .unwrap_or("")
}

fn text_of(raw: &str, root: &str) -> String {
    format!("{root} {raw}")
}

fn is_network_path(root: &str) -> bool {
    root.starts_with("\\\\") || root.starts_with("//")
}

/// Which plain-language reason the engine's error falls into.
pub fn scan_error_kind(raw: &str, root: &str) -> ScanErrorKind {
    static DISK: OnceLock<Regex> = OnceLock::new();
    static NETWORK: OnceLock<Regex> = OnceLock::new();
    static FOLDER: OnceLock<Regex> = OnceLock::new();
    static MODEL: OnceLock<Regex> = OnceLock::new();
    let text = text_of(raw, root);
    if pattern(
        &DISK,
        r"(?i)(?:no space|disk full|not enough (?:disk )?space|enospc|os error 112|quota)",
    )
    .is_match(&text)
    {
        return ScanErrorKind::DiskFull;
    }
    if is_network_path(root)
        || pattern(
            &NETWORK,
            r"(?i)(?:nas|network|smb|unreachable|no route|timed out|timeout|offline|connection (?:refused|reset)|host is down)",
        )
        .is_match(&text)
    {
        return ScanErrorKind::NasUnreachable;
    }
    if pattern(
        &FOLDER,
        r"(?i)(?:no such file|not found|does not exist|cannot find|os error 2|folder.*(?:missing|gone)|path.*(?:missing|invalid)|drive.*(?:missing|not ready))",
    )
    .is_match(&text)
    {
        return ScanErrorKind::FolderMissing;
    }
    if pattern(
        &MODEL,
        r"(?i)(?:model|onnx|detector|face detector|install the models|load the detector|could not load|cannot load)",
    )
    .is_match(&text)
    {
        return ScanErrorKind::ModelFailed;
    }
    ScanErrorKind::Unknown
}

/// `{ kind, title, message, detail, resumable }`. `detail` is the raw engine
/// text, for a title or the activity log, never the main line. Every kind can
/// be resumed once the cause is fixed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanErrorWords {
    pub kind: &'static str,
    pub title: String,
    pub message: String,
    pub detail: String,
    pub resumable: bool,
}

/// A scan failure bound to the album it belongs to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanFailure {
    pub kind: &'static str,
    pub title: String,
    pub message: String,
    pub detail: String,
    pub resumable: bool,
    pub job_id: Option<i64>,
    pub label: String,
    pub raw: String,
}

impl From<ScanFailure> for ScanErrorWords {
    fn from(failure: ScanFailure) -> Self {
        ScanErrorWords {
            kind: failure.kind,
            title: failure.title,
            message: failure.message,
            detail: failure.detail,
            resumable: failure.resumable,
        }
    }
}

/// The plain reason and the message for one engine error string.
pub fn classify_scan_error(raw: &str, root: &str, label: &str) -> ScanErrorWords {
    let kind = scan_error_kind(raw, root);
    let folder = folder_name(root);
    let folder = if folder.is_empty() {
        "the folder"
    } else {
        folder
    };
    let name = if label.is_empty() { folder } else { label };
    let title = t(kind.title(), None, None);
    let message = match kind {
        ScanErrorKind::DiskFull => t(
            "Conrod ran out of room for its cache, so it stopped safely. Clear some space or use Settings → System → Clear cache, then press Resume. Nothing already measured is lost.",
            None,
            None,
        ),
        ScanErrorKind::FolderMissing => t(
            "The folder “{name}” is not there any more. Reconnect the drive and press Resume. Nothing already measured is lost.",
            Some(&[("name", name.to_string())]),
            None,
        ),
        ScanErrorKind::NasUnreachable => t(
            "Conrod cannot reach “{name}”. Check the NAS or the network, then press Resume. Nothing already measured is lost.",
            Some(&[("name", name.to_string())]),
            None,
        ),
        ScanErrorKind::ModelFailed => t(
            "Conrod could not load what it needs to read frames. Check the downloads in Library, Setup, then press Resume. Nothing already measured is lost.",
            None,
            None,
        ),
        ScanErrorKind::Unknown => t(
            "Conrod stopped safely. Check the activity log in the top bar, then press Resume. Nothing already measured is lost.",
            None,
            None,
        ),
    };
    ScanErrorWords {
        kind: kind.id(),
        title,
        message,
        detail: raw.to_string(),
        resumable: true,
    }
}

/// The failure the scan screen should show, if any. A seed is a `scan` call that
/// threw before the engine made an album. Otherwise only an album the engine
/// marked `error` counts; unreadable files on a finished album are
/// `done_errors` and keep their own summary.
pub fn scan_failure_for(
    job: Option<&Job>,
    progress: Option<&ScanProgress>,
    status: Option<&Status>,
    seed: Option<&ScanFailure>,
) -> Option<ScanFailure> {
    if let Some(seed) = seed {
        return Some(seed.clone());
    }
    let job = job?;
    let failed_scan = progress
        .map(|progress| progress.state == "error")
        .unwrap_or(false);
    if job.status != "error" && !failed_scan {
        return None;
    }
    let mut failed: Vec<&crate::types::Task> = status
        .map(|status| {
            status
                .tasks
                .iter()
                .filter(|task| task.state == "failed")
                .collect()
        })
        .unwrap_or_default();
    failed.sort_by(|a, b| b.id.cmp(&a.id));
    let raw = failed
        .first()
        .and_then(|task| task.error.clone())
        .or_else(|| job.error_samples.first().cloned())
        .unwrap_or_default();
    let words = classify_scan_error(&raw, &job.root, &job.label);
    Some(ScanFailure {
        kind: words.kind,
        title: words.title,
        message: words.message,
        detail: words.detail,
        resumable: words.resumable,
        job_id: Some(job.id),
        label: job.label.clone(),
        raw,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Task;

    #[test]
    fn disk_full_errors_are_recognised_before_anything_else() {
        assert_eq!(
            scan_error_kind("There is not enough space on the disk. (os error 112)", ""),
            ScanErrorKind::DiskFull
        );
        assert_eq!(
            scan_error_kind("ENOSPC: no space left on device", ""),
            ScanErrorKind::DiskFull
        );
        let words = classify_scan_error("There is not enough space on the disk.", "", "Bathurst");
        assert_eq!(words.title, "The disk is full");
        assert!(words.message.contains("Clear some space"));
        assert!(words.message.contains("press Resume"));
    }

    #[test]
    fn a_network_path_or_network_wording_is_nas_unreachable() {
        assert_eq!(
            scan_error_kind(
                "The system cannot find the path specified.",
                r"\\NAS\photos"
            ),
            ScanErrorKind::NasUnreachable
        );
        assert_eq!(
            scan_error_kind("connection timed out", ""),
            ScanErrorKind::NasUnreachable
        );
        let words = classify_scan_error("connection refused", r"\\NAS\photos", "Rally");
        assert_eq!(words.title, "The network drive is offline");
        assert!(words.message.contains("Rally"));
    }

    #[test]
    fn a_local_missing_folder_is_folder_missing_not_a_model_failure() {
        assert_eq!(
            scan_error_kind(
                "The system cannot find the file specified. (os error 2)",
                r"D:\Photos\2026"
            ),
            ScanErrorKind::FolderMissing
        );
        let words = classify_scan_error("os error 2", r"D:\Photos\Sunday hillclimb", "");
        assert_eq!(words.title, "Conrod lost the folder");
        assert!(words.message.contains("Sunday hillclimb"));
    }

    #[test]
    fn model_load_and_install_failures_get_the_model_line() {
        assert_eq!(
            scan_error_kind("could not load the detector: invalid onnx", ""),
            ScanErrorKind::ModelFailed
        );
        assert_eq!(
            scan_error_kind("could not install the models: download failed", ""),
            ScanErrorKind::ModelFailed
        );
        let words = classify_scan_error("could not load the detector", "", "");
        assert_eq!(words.title, "Conrod could not start reading");
    }

    #[test]
    fn anything_else_is_the_safe_unknown_line_never_the_raw_engine_text() {
        let words = classify_scan_error("some internal thing", "", "");
        assert_eq!(words.kind, "unknown");
        assert_eq!(words.title, "The scan did not finish");
        assert!(!words.message.contains("some internal thing"));
        assert_eq!(words.detail, "some internal thing");
    }

    #[test]
    fn a_seed_failure_wins_otherwise_only_an_errored_album_makes_a_banner() {
        let seed = ScanFailure {
            kind: "disk_full",
            title: "The disk is full".into(),
            message: "message".into(),
            detail: "boom".into(),
            resumable: true,
            job_id: None,
            label: "Seed".into(),
            raw: "boom".into(),
        };
        assert_eq!(
            scan_failure_for(None, None, None, Some(&seed)),
            Some(seed.clone())
        );
        let finished = Job {
            id: 1,
            status: "done_errors".into(),
            label: "A".into(),
            root: String::new(),
            ..Default::default()
        };
        assert_eq!(scan_failure_for(Some(&finished), None, None, None), None);
        let errored = Job {
            id: 2,
            status: "error".into(),
            label: "Sunday".into(),
            root: r"D:\Photos\Sunday".into(),
            ..Default::default()
        };
        let progress = ScanProgress {
            state: "error".into(),
            ..Default::default()
        };
        let status = Status {
            tasks: vec![Task {
                id: 9,
                state: "failed".into(),
                error: Some("There is not enough space on the disk.".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let failure =
            scan_failure_for(Some(&errored), Some(&progress), Some(&status), None).expect("banner");
        assert_eq!(failure.kind, "disk_full");
        assert_eq!(failure.job_id, Some(2));
        assert_eq!(failure.label, "Sunday");
    }
}
