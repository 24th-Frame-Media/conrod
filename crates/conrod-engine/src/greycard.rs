//! Integration with Greycard (`greycard` CLI and `greycard-ui` viewer).
//!
//! `status()` checks `greycard --version` with a bounded wait and locates
//! `greycard-ui` on `PATH` without ever spawning the GUI binary.

use serde::{Deserialize, Serialize};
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
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn find_in_paths(binary: &str, path_var: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let path_var = path_var?;
    for dir in std::env::split_paths(path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        #[cfg(windows)]
        let candidates = [
            dir.join(binary),
            dir.join(format!("{binary}.exe")),
            dir.join(format!("{binary}.cmd")),
            dir.join(format!("{binary}.bat")),
        ];
        #[cfg(not(windows))]
        let candidates = [dir.join(binary)];

        for candidate in candidates {
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

fn find_on_path(binary: &str) -> Option<PathBuf> {
    find_in_paths(binary, std::env::var_os("PATH").as_deref())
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

/// Check whether `greycard` CLI and `greycard-ui` are installed on `PATH`.
pub fn status() -> GreycardStatus {
    let ui_found = find_on_path("greycard-ui").is_some();
    let (cli_found, cli_version) = match find_on_path("greycard").and_then(|p| run_version_bounded(&p)) {
        Some(version) => (true, version),
        None => (false, String::new()),
    };
    GreycardStatus {
        cli_found,
        cli_version,
        ui_found,
    }
}

/// Run `greycard library index <folder>` and return stdout or an error message.
pub fn index_folder(folder: &Path) -> Result<String, String> {
    if !folder.exists() {
        return Err(format!("Folder does not exist: {}", folder.display()));
    }
    let output = Command::new("greycard")
        .args(["library", "index"])
        .arg(folder)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Could not run greycard: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(if detail.is_empty() {
            format!("greycard exited with {}", output.status)
        } else {
            detail
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Launch `greycard-ui <path>` detached with null stdio.
pub fn open_in_ui(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("Path does not exist: {}", path.display()));
    }
    Command::new("greycard-ui")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not launch greycard-ui: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_in_paths_locates_executable_without_running_it() {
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
            assert_eq!(find_in_paths("greycard-ui", Some(dir.as_os_str())), None);

            let mut perms = std::fs::metadata(&bin).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&bin, perms).unwrap();
        }
        assert_eq!(
            find_in_paths("greycard-ui", Some(dir.as_os_str())),
            Some(bin)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_in_ui_and_index_folder_reject_missing_paths() {
        let missing = Path::new("/nonexistent/conrod-greycard-missing-path");
        assert!(open_in_ui(missing).is_err());
        assert!(index_folder(missing).is_err());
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
