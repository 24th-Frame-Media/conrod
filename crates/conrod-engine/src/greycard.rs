//! Integration with Greycard (`greycard` CLI and `greycard-ui` viewer).
//!
//! `status()` checks `greycard --version` with a bounded wait and locates
//! `greycard-ui` without ever spawning the GUI binary.
//!
//! Presets themselves live in `crate::presets`: applying one (`greycard
//! presets --apply`) is an explicit ask only, nothing runs it during an
//! import or scan, and the CLI writes one history step (`Preset: <name>`)
//! to each file's `.gcd` sidecar, which Conrod never reads; whether a file
//! already carries an edit is asked of the CLI itself (`greycard presets
//! <files>`), never parsed from `.gcd`.

use crate::desktop::Result;
use conrod_core::tasks::TaskHub;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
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

pub(crate) fn find(binary: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    find_in(binary, std::env::split_paths(&path).chain(usual_places()))
}

/// Whether Greycard is on this computer, by a look at the disk alone.
pub(crate) fn found() -> bool {
    find("greycard").or_else(|| find("greycard-ui")).is_some()
}

/// No console window for a greycard process on Windows: every one Conrod
/// starts, the viewer included, runs hidden.
fn no_window(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}

fn run_version_bounded(binary: &Path) -> Option<String> {
    let mut command = Command::new(binary);
    no_window(&mut command);
    let mut child = command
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
    let mut command = Command::new(program);
    no_window(&mut command);
    let output = command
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

/// Spawn `program` with `path` detached and reap the child in a background thread.
pub(crate) fn spawn_detached(program: &Path, path: &Path, name: &str) -> Result<()> {
    let mut command = Command::new(program);
    no_window(&mut command);
    let mut child = command
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not start {name}: {e}"))?;
    // Unix keeps a finished child until somebody asks after it.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Open a photo or a folder in `greycard-ui`: in the window that is open, if one
/// is. Any flag would start another beside it.
pub fn open_in_ui(path: &Path) -> Result<()> {
    if !path.exists() {
        return Err(format!("Path does not exist: {}", path.display()));
    }
    let program = find("greycard-ui").ok_or("Greycard is not on this computer")?;
    spawn_detached(&program, path, "Greycard")
}

// ---- running the CLI -------------------------------------------------------

/// One finished CLI run: whether it succeeded, and what it said.
pub(crate) struct CliRun {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

pub(crate) fn run_cli(binary: &Path, args: &[OsString]) -> Result<CliRun> {
    let mut command = Command::new(binary);
    no_window(&mut command);
    let output = command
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
pub(crate) fn cli_error(run: &CliRun) -> String {
    for text in [&run.stderr, &run.stdout] {
        if let Some(line) = text.lines().map(str::trim).find(|l| !l.is_empty()) {
            return line.to_string();
        }
    }
    "greycard failed without saying why".to_string()
}

/// The `greycard` CLI binary, or why there is none on this computer.
pub(crate) fn cli_path() -> Result<PathBuf> {
    find("greycard").ok_or_else(|| "The greycard command is not on this computer".to_string())
}

// ---- library (read-only) ---------------------------------------------------

/// One photo's marks read from Greycard's `library.sqlite`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryMark {
    pub path: String,
    pub folder: String,
    pub rating: Option<i64>,
    pub pick: Option<i64>,
    pub label: Option<String>,
}

/// Where Greycard stores its default `library.sqlite` on this platform.
pub fn default_library_db() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    let under = |base: &str, rest: &str| {
        std::env::var_os(base)
            .filter(|v| !v.is_empty())
            .map(|v| PathBuf::from(v).join(rest))
    };
    #[cfg(target_os = "windows")]
    {
        if let Some(p) = under("APPDATA", "greycard/library.sqlite") {
            candidates.push(p);
        }
        if let Some(p) = under("LOCALAPPDATA", "greycard/library.sqlite") {
            candidates.push(p);
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(p) = under(
            "HOME",
            "Library/Application Support/greycard/library.sqlite",
        ) {
            candidates.push(p);
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(p) = under("XDG_DATA_HOME", "greycard/library.sqlite") {
            candidates.push(p);
        }
        if let Some(p) = under("HOME", ".local/share/greycard/library.sqlite") {
            candidates.push(p);
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// Read stars, pick/reject flags, and colour labels from a Greycard
/// `library.sqlite`, opened strictly read-only.
pub fn marks_in_library(db_path: &Path) -> Result<Vec<LibraryMark>> {
    if !db_path.is_file() {
        return Err(format!(
            "There is no Greycard library at {}.",
            db_path.display()
        ));
    }
    let conn = crate::lightroom::open_catalog(db_path)?;
    let mut stmt = conn
        .prepare(
            "SELECT path, folder_text, name, rating, flag, label \
               FROM files WHERE missing_since IS NULL",
        )
        .map_err(|e| format!("Conrod could not read the Greycard library ({e})"))?;
    let rows = stmt
        .query_map([], |row| {
            let path_val = row.get_ref(0)?;
            let folder: String = row.get::<_, Option<String>>(1)?.unwrap_or_default();
            let name: String = row.get::<_, Option<String>>(2)?.unwrap_or_default();
            let path = match path_val {
                rusqlite::types::ValueRef::Text(bytes) => {
                    String::from_utf8_lossy(bytes).into_owned()
                }
                rusqlite::types::ValueRef::Blob(bytes) => {
                    String::from_utf8_lossy(bytes).into_owned()
                }
                _ => Path::new(&folder)
                    .join(&name)
                    .to_string_lossy()
                    .into_owned(),
            };
            let rating: i64 = row.get::<_, Option<i64>>(3)?.unwrap_or(0);
            let flag: String = row.get::<_, Option<String>>(4)?.unwrap_or_default();
            let label: String = row.get::<_, Option<String>>(5)?.unwrap_or_default();
            let pick = match flag.trim().to_ascii_lowercase().as_str() {
                "pick" => Some(1),
                "reject" => Some(-1),
                _ => Some(0),
            };
            let label_lower = label.trim().to_ascii_lowercase();
            let label = crate::lightroom::COLORS
                .contains(&label_lower.as_str())
                .then_some(label_lower);
            Ok(LibraryMark {
                path,
                folder,
                rating: Some(rating.clamp(0, 5)),
                pick,
                label,
            })
        })
        .map_err(|e| format!("Conrod could not read the Greycard library ({e})"))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(|e| format!("Conrod could not read the Greycard library ({e})"))?);
    }
    Ok(out)
}

/// Distinct folders currently indexed in a Greycard `library.sqlite`, read-only.
pub fn library_folders(db_path: &Path) -> Result<Vec<String>> {
    if !db_path.is_file() {
        return Err(format!(
            "There is no Greycard library at {}.",
            db_path.display()
        ));
    }
    let conn = crate::lightroom::open_catalog(db_path)?;
    let mut stmt = conn
        .prepare(
            "SELECT DISTINCT folder_text FROM files \
              WHERE missing_since IS NULL AND folder_text IS NOT NULL AND folder_text != '' \
              ORDER BY folder_text",
        )
        .map_err(|e| format!("Conrod could not read the Greycard library ({e})"))?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|e| format!("Conrod could not read the Greycard library ({e})"))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(|e| format!("Conrod could not read the Greycard library ({e})"))?);
    }
    Ok(out)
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
}
