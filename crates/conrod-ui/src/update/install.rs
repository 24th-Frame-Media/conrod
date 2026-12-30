//! Downloading and installing an update.
//!
//! The download runs on a worker with progress into [`crate::UpdateState`];
//! the install hands the verified bytes to the NSIS installer, which runs
//! passively (`/P /R`) and restarts Conrod. Two things can stand in the way:
//!
//! - a scan or identify run: the caller asks first, and the confirm sheet's
//!   "Stop and update" calls [`confirmed`];
//! - the `portable` marker: the zip is not installed, so the window offers
//!   `UpdateState.download-url` instead and never runs an installer.
//!
//! The installer is not started from a second copy of the process: on Windows
//! `Update::install` spawns it through PowerShell and exits this one, so the
//! event loop ends by itself. Nothing here holds a lock across that exit.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

use slint::ComponentHandle;

use crate::App;

use super::{busy, check, is_portable, Channel, Prefs};

/// Report progress at most every this many bytes: a chunk-sized update per
/// event-loop tick would keep the window busy doing nothing.
const REPORT_EVERY: usize = 256 * 1024;
/// How long to wait after stopping for any active scan or identify run to
/// finish before giving up on installing the update.
const IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
/// Interval between event-loop checks of [`busy`].
const IDLE_POLL: std::time::Duration = std::time::Duration::from_millis(100);

fn wait_until_idle(weak: &slint::Weak<App>, downloaded_len: usize) -> Result<(), &'static str> {
    let deadline = std::time::Instant::now() + IDLE_TIMEOUT;
    loop {
        let (tx, rx) = std::sync::mpsc::channel();
        if weak
            .upgrade_in_event_loop(move |app| {
                let state = app.global::<crate::UpdateState>();
                state.set_downloaded(clamp_i32(downloaded_len));
                state.set_total(clamp_i32(downloaded_len));
                let is_busy = busy();
                if !is_busy {
                    state.set_downloading(false);
                    state.set_installing(true);
                }
                let _ = tx.send(is_busy);
            })
            .is_err()
        {
            return Err("The window closed before the update could install.");
        }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return Err(
                "A scan or identify run is still stopping. Wait for it to finish, then try again.",
            );
        }
        match rx.recv_timeout(remaining) {
            Ok(false) => return Ok(()),
            Ok(true) => {
                let wait = deadline
                    .saturating_duration_since(std::time::Instant::now())
                    .min(IDLE_POLL);
                if wait.is_zero() {
                    return Err(
                        "A scan or identify run is still stopping. Wait for it to finish, then try again.",
                    );
                }
                std::thread::sleep(wait);
            }
            Err(_) => {
                return Err(
                    "A scan or identify run is still stopping. Wait for it to finish, then try again.",
                );
            }
        }
    }
}

fn clamp_i32(bytes: usize) -> i32 {
    i32::try_from(bytes).unwrap_or(i32::MAX)
}

/// "Install and restart" (or the Confirm sheet's yes): start the install, or
/// put the question to the person if a scan or an identify run is going.
///
/// `stop` is the window's own "stop the running work" call; it runs on the
/// window's thread, before the download, so the engine is idle when the
/// installer restarts the app.
pub fn request(app: &App, stop: &dyn Fn()) {
    let state = app.global::<crate::UpdateState>();
    if state.get_downloading() || state.get_installing() {
        return;
    }
    if !check::has_pending() {
        state.set_error("Check for updates first: there is nothing to install.".into());
        return;
    }
    if is_portable() {
        state.set_portable(true);
        state.set_download_url(check::pending_url().unwrap_or_default().into());
        state.set_confirm_needed(false);
        return;
    }
    state.set_portable(false);
    if busy() {
        state.set_confirm_needed(true);
        return;
    }
    begin(app, stop);
}

/// The confirm sheet's "Stop and update": the person agreed to stop the scan
/// or identify run, so stop it and install.
pub fn confirmed(app: &App, stop: &dyn Fn()) {
    let state = app.global::<crate::UpdateState>();
    if state.get_downloading() || state.get_installing() {
        return;
    }
    state.set_confirm_needed(false);
    if is_portable() {
        state.set_portable(true);
        state.set_download_url(check::pending_url().unwrap_or_default().into());
        return;
    }
    begin(app, stop);
}

/// Stop the window's work, download on a worker, then install.
fn begin(app: &App, stop: &dyn Fn()) {
    let state = app.global::<crate::UpdateState>();
    if state.get_downloading() || state.get_installing() {
        return;
    }
    let Some(update) = check::take_pending() else {
        state.set_error("Check for updates first: there is nothing to install.".into());
        return;
    };
    state.set_downloading(true);
    state.set_installing(false);
    state.set_downloaded(0);
    state.set_total(0);
    state.set_error("".into());
    // Before the download, not after: the installer replaces the engine's
    // database files while it restarts, and a scan writing to them must not
    // be running.
    stop();

    let weak = app.as_weak();
    // The thread gets its own handle so a failed spawn can put the offer back.
    let offered = update.clone();
    let spawned = std::thread::Builder::new()
        .name("conrod-update-install".into())
        .spawn(move || {
            let update = offered;
            let downloaded = Arc::new(AtomicUsize::new(0));
            let total = Arc::new(AtomicU64::new(0));
            let reported = Arc::new(AtomicUsize::new(0));
            let on_chunk = {
                let downloaded = downloaded.clone();
                let total = total.clone();
                let reported = reported.clone();
                let weak = weak.clone();
                move |chunk: usize, content_length: Option<u64>| {
                    if let Some(length) = content_length {
                        total.store(length, Ordering::Relaxed);
                    }
                    let done = downloaded.fetch_add(chunk, Ordering::Relaxed) + chunk;
                    let last = reported.load(Ordering::Relaxed);
                    if done.saturating_sub(last) < REPORT_EVERY {
                        return;
                    }
                    reported.fetch_max(done, Ordering::Relaxed);
                    let total = total.load(Ordering::Relaxed);
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        let state = app.global::<crate::UpdateState>();
                        state.set_downloaded(clamp_i32(done));
                        state.set_total(total.min(i32::MAX as u64) as i32);
                    });
                }
            };
            let result = update.download_extended(on_chunk, || {});
            match result {
                Ok(bytes) => {
                    let length = bytes.len();
                    // Wait until the window reports no active scan/identify run
                    // before replacing files, so we do not race engine writes.
                    if let Err(message) = wait_until_idle(&weak, length) {
                        check::remember(update);
                        let _ = weak.upgrade_in_event_loop(move |app| {
                            let state = app.global::<crate::UpdateState>();
                            state.set_downloading(false);
                            state.set_installing(false);
                            state.set_error(message.into());
                        });
                        return;
                    }
                    // On Windows this spawns the NSIS installer, passively,
                    // and exits the process; it returns only on failure.
                    if let Err(error) = update.install(bytes) {
                        let message = error.to_string();
                        check::remember(update.clone());
                        let _ = weak.upgrade_in_event_loop(move |app| {
                            let state = app.global::<crate::UpdateState>();
                            state.set_installing(false);
                            state.set_error(message.into());
                        });
                    }
                }
                Err(error) => {
                    let message = error.to_string();
                    // The bytes are gone; keep the offer so "Install" can be
                    // pressed again without another check.
                    check::remember(update);
                    let _ = weak.upgrade_in_event_loop(move |app| {
                        let state = app.global::<crate::UpdateState>();
                        state.set_downloading(false);
                        state.set_installing(false);
                        state.set_error(message.into());
                    });
                }
            }
        });
    if spawned.is_err() {
        check::remember(update);
        let state = app.global::<crate::UpdateState>();
        state.set_downloading(false);
        state.set_installing(false);
        state.set_error("Could not start the update download.".into());
    }
}

/// Store the person's channel choice (`UpdateState.set-channel`). This is
/// the only writer that marks the choice as theirs. A failure is returned so
/// the window can put the control back instead of showing a choice a
/// restart would lose.
pub fn set_channel(channel: Channel) -> std::io::Result<()> {
    let root = conrod_core::settings::data_root();
    Prefs::update(&root, |prefs| {
        prefs.channel = channel;
        prefs.channel_chosen = true;
    })
}

/// Store the person's automatic-check choice
/// (`UpdateState.set-check-enabled`).
pub fn set_enabled(enabled: bool) -> std::io::Result<()> {
    let root = conrod_core::settings::data_root();
    Prefs::update(&root, |prefs| prefs.check = enabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_counts_clamp_instead_of_wrapping() {
        assert_eq!(clamp_i32(0), 0);
        assert_eq!(clamp_i32(1024), 1024);
        assert_eq!(clamp_i32(usize::MAX), i32::MAX);
        // A 120 MB installer is well inside an int.
        assert_eq!(clamp_i32(120 * 1024 * 1024), 125_829_120);
    }
}
