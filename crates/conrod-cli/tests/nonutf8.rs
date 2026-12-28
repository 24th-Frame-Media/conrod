//! A non-UTF-8 command-line argument must be refused clearly, never panic
//! (`std::env::args` panics on invalid Unicode): nonzero exit, a say-so on
//! stderr naming the problem, and no "panicked" anywhere.

#![cfg(unix)]

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::process::{Command, Output};

fn run(args: &[&OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_conrod-cli"))
        .args(args)
        .output()
        .expect("run conrod-cli")
}

#[test]
fn a_non_utf8_scan_folder_is_refused_without_a_panic() {
    // Bytes that are not UTF-8, as a folder created by another tool or OS
    // can carry on a Unix filesystem.
    let folder = OsStr::from_bytes(b"/nonexistent/bad\xff-folder");
    for command in ["scan", "cull"] {
        let out = run(&[OsStr::new(command), folder]);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{command} must refuse: {out:?}");
        assert_eq!(out.status.code(), Some(2), "{command}: {stderr}");
        assert!(
            stderr.contains("not valid UTF-8"),
            "{command} says why, on stderr: {stderr}"
        );
        assert!(
            !stderr.contains("panic") && !String::from_utf8_lossy(&out.stdout).contains("panic"),
            "{command} must not panic: {stderr}"
        );
    }
}

#[test]
fn a_non_utf8_argument_after_a_valid_one_is_also_refused() {
    let folder = OsStr::from_bytes(b"bad\xff-profile");
    let out = run(&[
        OsStr::new("cull"),
        OsStr::new("/tmp"),
        OsStr::new("--profile"),
        folder,
    ]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{out:?}");
    assert!(stderr.contains("not valid UTF-8"), "{stderr}");
    assert!(!stderr.contains("panic"), "{stderr}");
}

#[test]
fn cull_refuses_a_non_utf8_photo_inside_a_utf8_folder() {
    let root = std::env::temp_dir().join(format!("conrod-cli-nonutf8-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join(OsStr::from_bytes(b"bad\xff.jpg")), b"x").unwrap();
    let out = run(&[OsStr::new("cull"), OsStr::new(&root)]);
    let _ = std::fs::remove_dir_all(&root);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{out:?}");
    assert!(
        stderr.contains("not valid UTF-8") && stderr.contains("no photos could be scanned"),
        "the refusal is per-file and said out loud before any scanning: {stderr}"
    );
    assert!(!stderr.contains("panic"), "{stderr}");
}

#[test]
fn a_utf8_invocation_still_reaches_usage() {
    let out = run(&[]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(
        stderr.contains("usage:"),
        "valid UTF-8 args behave as before: {stderr}"
    );
}
