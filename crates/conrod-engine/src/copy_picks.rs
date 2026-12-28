//! Copy the picks' original files to a folder the photographer chose.
//!
//! The card workflow's second half: Review names the picks (the sharpest of
//! each burst of the newest session, or the frames the photographer
//! selected), and this copies those files, byte for byte, to the destination
//! keeping each one's place from the album root down. Sources are only read:
//! nothing is written beside them, no sidecar is copied or changed, and a
//! name that is taken at the destination gains a number instead of
//! overwriting what is there.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::commands::CopyPicksArgs;
use crate::desktop::{rows, Desktop, Result};
use crate::lock;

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

/// `target`, or the first `stem_1.ext`, `stem_2.ext`, ... that does not
/// exist yet: a copy never overwrites, and never lands on its own source.
fn collision_free(target: &Path) -> PathBuf {
    if !target.exists() {
        return target.to_path_buf();
    }
    let stem = target
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = target
        .extension()
        .map(|ext| ext.to_string_lossy().into_owned());
    for n in 1.. {
        let name = match &extension {
            Some(ext) if !ext.is_empty() => format!("{stem}_{n}.{ext}"),
            _ => format!("{stem}_{n}"),
        };
        let candidate = target.with_file_name(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!("a free suffix always exists")
}

/// Copy the originals named by `ids` (each a frame of this album) to
/// `destination`, preserving the layout from the album root down. The reply
/// counts what landed and names, per frame that did not, why: one missing
/// file never stops the rest.
pub fn copy_picks(d: &Desktop, a: &CopyPicksArgs) -> Result<serde_json::Value> {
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
    if let Err(e) = std::fs::create_dir_all(&dest_root) {
        return Err(format!(
            "Could not use {} as the copy folder: {e}",
            dest_root.display()
        ));
    }
    let mut by_id: std::collections::HashMap<i64, String> = std::collections::HashMap::new();
    for row in &rows_found {
        if let (Some(id), Some(path)) = (row["id"].as_i64(), row["path"].as_str()) {
            by_id.insert(id, path.to_string());
        }
    }
    let mut seen: HashSet<i64> = HashSet::new();
    let mut copied = 0usize;
    let mut failed = Vec::new();
    for id in &a.ids {
        if !seen.insert(*id) {
            continue;
        }
        let Some(source_text) = by_id.get(id) else {
            failed.push(json!({
                "id": id,
                "error": format!("photo {id} is not in this album"),
            }));
            continue;
        };
        let source = PathBuf::from(source_text);
        let target = collision_free(&dest_root.join(relative_layout(&root, &source)));
        let outcome = (|| -> std::io::Result<()> {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&source, &target)?;
            Ok(())
        })();
        match outcome {
            Ok(()) => copied += 1,
            Err(e) => failed.push(json!({
                "id": id,
                "path": source_text,
                "error": format!("{}: {e}", source.display()),
            })),
        }
    }
    let failed_count = failed.len();
    Ok(json!({
        "copied": copied,
        "failed": failed,
        "failedCount": failed_count,
        "destination": dest_root.to_string_lossy(),
        "total": seen.len(),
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
        assert_eq!(out["copied"], 2, "{out}");
        assert_eq!(out["failedCount"], 0, "{out}");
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
        assert_eq!(out["copied"], 1, "{out}");
        assert_eq!(out["failedCount"], 2, "{out}");
        let failed = out["failed"].as_array().unwrap();
        assert!(failed.iter().any(|f| f["id"] == gone), "{out}");
        assert!(failed.iter().any(|f| f["id"] == 999_999), "{out}");
        assert_eq!(std::fs::read(dest.join("good.CR3")).unwrap(), b"good");
        assert!(lib
            .run(
                "copy_picks",
                json!({"jobId": lib.job, "destination": dest.to_string_lossy(), "ids": []})
            )
            .is_err());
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
