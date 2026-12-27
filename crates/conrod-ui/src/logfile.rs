//! `conrod.log` beside the library: the release app has no console, so this
//! is where a failure leaves its words. Start, end, every error `run()`
//! returns, and panics from any thread. A log that cannot be written is
//! ignored. Keep command-line values and arbitrary panic payloads out of it.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// Past this size the log steps aside to `conrod.log.1` and starts anew.
const MAX_BYTES: u64 = 1024 * 1024;

struct Log {
    path: PathBuf,
    file: Option<std::fs::File>,
    bytes: u64,
}

static LOG: OnceLock<Mutex<Log>> = OnceLock::new();

/// Open `conrod.log` in `root` (the data folder). Once only: a second call
/// keeps the first folder, which is the one the run started with.
pub fn install(root: &Path) {
    let root = root.to_path_buf();
    LOG.get_or_init(|| {
        let path = root.join("conrod.log");
        let _ = std::fs::create_dir_all(&root);
        rotate(&path);
        let (file, bytes) = match std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            Ok(file) => {
                let bytes = file.metadata().map(|m| m.len()).unwrap_or(0);
                (Some(file), bytes)
            }
            Err(_) => (None, 0),
        };
        Mutex::new(Log { path, file, bytes })
    });
    install_panic_hook();
    write_line(&format!(
        "start version={} os={}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS
    ));
}

/// Install against the data folder `run()` would pick, for an error that
/// came back before the run reached its own install (a bad `--page`).
pub fn ensure_installed() {
    if LOG.get().is_none() {
        install(&conrod_core::settings::data_root());
    }
}

/// One timestamped line, rotating past [`MAX_BYTES`]. Every failure to
/// write is swallowed: the log must never be the reason the app fails.
pub fn write_line(message: &str) {
    let Some(mut log) = LOG
        .get()
        .map(|log| log.lock().unwrap_or_else(|e| e.into_inner()))
    else {
        return;
    };
    if log.bytes > MAX_BYTES {
        rotate(&log.path);
        log.file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&log.path)
            .ok();
        log.bytes = 0;
    }
    let Some(file) = log.file.as_mut() else {
        return;
    };
    let line = format!("{} {message}\n", stamp(SystemTime::now()));
    let _ = file.write_all(line.as_bytes());
    let _ = file.flush();
    log.bytes += line.len() as u64;
}

fn rotate(path: &Path) {
    if std::fs::metadata(path).map(|m| m.len()).unwrap_or(0) > MAX_BYTES {
        let aside = path.with_file_name("conrod.log.1");
        let _ = std::fs::remove_file(&aside);
        let _ = std::fs::rename(path, aside);
    }
}

/// Keep the window backend's reason for failure. Other startup errors can
/// include command-line arguments or the full path to the library.
fn diagnostic(message: &str) -> String {
    if message.starts_with("unknown argument ") || message.starts_with("--") {
        return "invalid command-line argument".into();
    }
    if message.starts_with("another Conrod is already using ") {
        return "another Conrod is already using this library".into();
    }
    message
        .chars()
        .take(2048)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

pub fn error(message: &str) {
    write_line(&format!("error: {}", diagnostic(message)));
}

pub fn retry(attempt: u32, message: &str) {
    write_line(&format!(
        "event loop failed, trying again ({attempt} of 2): {}",
        diagnostic(message)
    ));
}

/// The run ended; written on the way out, error or not.
pub fn finish() {
    write_line("end");
}

fn install_panic_hook() {
    static HOOK: OnceLock<()> = OnceLock::new();
    HOOK.get_or_init(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            // A failed assertion may print an entire record. Only the source
            // location belongs in a file the photographer might share.
            let at = info
                .location()
                .map(|l| {
                    let file = l.file().rsplit(['/', '\\']).next().unwrap_or_default();
                    format!("{file}:{}:{}", l.line(), l.column())
                })
                .unwrap_or_else(|| "unknown location".to_string());
            write_line(&format!("panic at {at}"));
            previous(info);
        }));
    });
}

/// `2026-12-26 12:34:56` UTC, from days since the epoch (Hinnant's civil
/// algorithm); a clock before the epoch reads as the epoch.
fn stamp(when: SystemTime) -> String {
    let secs = when.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let days = (secs / 86_400) as i64;
    let tod = secs % 86_400;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        tod / 3600,
        (tod % 3600) / 60,
        tod % 60
    )
}

/// Does the error sound like running out of memory?
pub fn sounds_like_memory(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    [
        "out of memory",
        "low on memory",
        "not enough memory",
        "allocation failed",
        "0x8007000e",
    ]
    .iter()
    .any(|word| error.contains(word))
        || error
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| w == "oom")
}

/// Little commit left, on Windows: under 2 GiB of page file to spare.
/// Elsewhere the error text has to say it.
#[cfg(windows)]
pub fn low_commit_left() -> bool {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `status` is a valid, zeroed-except-length buffer for the call.
    unsafe { GlobalMemoryStatusEx(&mut status) }.is_ok() && status.ullAvailPageFile < 2 << 30
}

#[cfg(not(windows))]
pub fn low_commit_left() -> bool {
    false
}

/// The words for a window that ended in error: the title, and the body a
/// photographer reads. Memory is mentioned only when it is plausible.
pub fn notice(error: &str, low_commit: bool) -> (&'static str, String) {
    let title = "Conrod had to close";
    if low_commit || sounds_like_memory(error) {
        (
            title,
            "Conrod had to close.\n\n\
             This computer may be low on memory. Your photos and ratings are safe. \
             Close other programs and open Conrod again: the album can go on where it stopped.\n\n\
             Details are in conrod.log."
                .to_string(),
        )
    } else {
        (
            title,
            "Conrod had to close.\n\n\
             Your photos and ratings are safe. Open Conrod again to carry on where it stopped.\n\n\
             Details are in conrod.log."
                .to_string(),
        )
    }
}

/// Tell the person the window ended in error. On Windows a native box (the
/// release app has no console for `eprintln`); elsewhere the caller has
/// already printed to stderr.
#[cfg(windows)]
pub fn show_notice(error: &str, low_commit: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let (title, body) = notice(error, low_commit || low_commit_left());
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(std::iter::once(0)).collect() };
    let (body, title) = (wide(&body), wide(title));
    // SAFETY: both buffers outlive the call and are NUL-terminated.
    unsafe {
        let _ = MessageBoxW(
            None,
            windows::core::PCWSTR(body.as_ptr()),
            windows::core::PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(windows))]
pub fn show_notice(error: &str, low_commit: bool) {
    let (_, body) = notice(error, low_commit);
    eprintln!("{body}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_keep_the_window_error_but_not_launch_arguments() {
        for input in [
            "unknown argument private.cr3\nUsage: Conrod",
            "--page private.cr3: no such page",
            "another Conrod is already using private.cr3: the snapshot was not taken",
        ] {
            assert!(!diagnostic(input).contains("private.cr3"));
        }
        assert_eq!(
            diagnostic("the event loop: device lost\r\n0x8007000e"),
            "the event loop: device lost  0x8007000e"
        );
    }

    #[test]
    fn memory_is_named_only_when_it_is_plausible() {
        assert!(sounds_like_memory("renderer: OOM (device)"));
        assert!(!sounds_like_memory("Lightroom failed to zoom"));
        let (title, body) = notice("the event loop: out of memory", false);
        assert_eq!(title, "Conrod had to close");
        assert!(body.contains("low on memory"), "{body}");
        assert!(body.contains("Your photos and ratings are safe"), "{body}");
        assert!(body.contains("go on where it stopped"), "{body}");
        assert!(body.contains("conrod.log"), "{body}");

        let (_, body) = notice("building the window: no backend", false);
        assert!(!body.contains("low on memory"), "{body}");
        assert!(body.contains("Your photos and ratings are safe"), "{body}");

        // Little commit left names memory even when the error does not.
        let (_, body) = notice("the event loop: failed", true);
        assert!(body.contains("low on memory"), "{body}");
    }

    #[test]
    fn the_stamp_is_the_right_day() {
        assert_eq!(stamp(UNIX_EPOCH), "1970-01-01 00:00:00");
        let later = UNIX_EPOCH + std::time::Duration::from_secs(86_400 * 20_000 + 3_661);
        assert!(
            stamp(later).starts_with("2024-10-04 01:01:01"),
            "{}",
            stamp(later)
        );
    }
}
