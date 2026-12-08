//! What a failed background task points at, in plain data. The engine sends a
//! write failure as `<file path>: <reason>`; the activity list shows the reason
//! and offers to open the file's folder.
//!
//! Port of `frontend/src/lib/activityError.mjs`. Pure, so the split for POSIX
//! paths and Windows drive paths alike is pinned by tests.

use std::sync::OnceLock;

use regex::Regex;

/// The extensions a write failure can name. The path ends in one of them.
const IMAGE_EXTENSIONS: &str = "cr2|cr3|crw|nef|arw|dng|orf|rw2|raf|tif|tiff|jpg|jpeg|xmp";

fn write_failure() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        Regex::new(&format!(
            r"(?i)^(.*?\.(?:{IMAGE_EXTENSIONS}))\s*:\s*([\s\S]*)$"
        ))
        .expect("write failure pattern compiles")
    })
}

/// A write failure split into the file it names and the reason it gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteFailure {
    /// The file path, or empty when the failure carries none.
    pub path: String,
    /// The reason, in the engine's words.
    pub reason: String,
}

impl WriteFailure {
    pub fn new(path: &str, reason: &str) -> WriteFailure {
        WriteFailure {
            path: path.to_string(),
            reason: reason.to_string(),
        }
    }
}

/// `{ path, reason }` from a write failure, or `{ path: "", reason }` when it
/// carries no file.
pub fn split_write_failure(error: Option<&str>) -> WriteFailure {
    let text = error.unwrap_or("").trim();
    if text.is_empty() {
        return WriteFailure::new("", "");
    }
    let Some(captures) = write_failure().captures(text) else {
        return WriteFailure::new("", text);
    };
    WriteFailure::new(
        captures.get(1).map(|m| m.as_str().trim()).unwrap_or(""),
        captures.get(2).map(|m| m.as_str().trim()).unwrap_or(""),
    )
}

/// The folder that holds a file path, without touching a path module.
pub fn folder_of(path: Option<&str>) -> String {
    let value = path.unwrap_or("");
    let cut = value.rfind(['/', '\\']).map(|i| i as i64).unwrap_or(-1);
    if cut > 0 {
        value[..cut as usize].to_string()
    } else {
        String::new()
    }
}

/// One task of the activity list, as far as a failure is concerned.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActivityTask {
    pub label: String,
}

impl ActivityTask {
    pub fn new(label: &str) -> ActivityTask {
        ActivityTask {
            label: label.to_string(),
        }
    }
}

/// The album id in a task label such as "Writing metadata · album 6", or
/// `None`.
pub fn job_id_of_task(task: Option<&ActivityTask>) -> Option<i64> {
    static ALBUM: OnceLock<Regex> = OnceLock::new();
    let pattern = ALBUM
        .get_or_init(|| Regex::new(r"(?i)\balbum\s+(\d+)\b").expect("album pattern compiles"));
    let label = task.map(|task| task.label.as_str()).unwrap_or("");
    pattern
        .captures(label)
        .and_then(|captures| captures.get(1))
        .and_then(|id| id.as_str().parse::<i64>().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_failure_keeps_its_file_path_apart_from_the_reason_on_any_platform() {
        assert_eq!(
            split_write_failure(Some("/mnt/photos/IMG_1.CR3: Permission denied (os error 13)")),
            WriteFailure::new(
                "/mnt/photos/IMG_1.CR3",
                "Permission denied (os error 13)"
            )
        );
        assert_eq!(
            split_write_failure(Some("D:\\Photos\\IMG_2.CR3: Error: File not found")),
            WriteFailure::new("D:\\Photos\\IMG_2.CR3", "Error: File not found")
        );
        assert_eq!(
            split_write_failure(Some("rating only")),
            WriteFailure::new("", "rating only")
        );
        assert_eq!(split_write_failure(Some("")), WriteFailure::new("", ""));
        assert_eq!(split_write_failure(None), WriteFailure::new("", ""));
    }

    #[test]
    fn the_folder_is_the_file_path_without_its_name_and_a_task_label_names_its_album() {
        assert_eq!(folder_of(Some("/mnt/photos/IMG_1.CR3")), "/mnt/photos");
        assert_eq!(folder_of(Some("D:\\Photos\\IMG_2.CR3")), "D:\\Photos");
        assert_eq!(folder_of(Some("IMG_3.CR3")), "");
        assert_eq!(
            job_id_of_task(Some(&ActivityTask::new("Writing metadata · album 6"))),
            Some(6)
        );
        assert_eq!(
            job_id_of_task(Some(&ActivityTask::new("Writing metadata"))),
            None
        );
        assert_eq!(job_id_of_task(None), None);
    }
}
