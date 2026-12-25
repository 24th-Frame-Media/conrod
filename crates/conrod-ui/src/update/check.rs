//! Asking the manifest whether a newer Conrod exists.
//!
//! One worker thread, one HTTP request, and the answer handed back to the
//! window through the event loop. Nothing here logs the endpoint's query string
//! or the key: a check that fails says why, in the window, and nothing else.

use std::sync::{Mutex, OnceLock};

use cargo_packager_updater::{Config, Update, WindowsConfig, WindowsUpdateInstallMode};
use slint::{ComponentHandle, Weak};

use super::{now, Channel, Prefs, PUBKEY};
use crate::App;

/// What one check found, carried from the worker to the window.
#[allow(clippy::large_enum_variant)]
enum Outcome {
    /// A newer release, with its notes and the handle to install it.
    Found {
        version: String,
        notes: String,
        update: Update,
    },
    /// The manifest answered and this build is current.
    UpToDate,
    /// The check did not reach an answer: offline, a bad manifest, a bad
    /// signature. The message is shown, never swallowed.
    Failed(String),
}

/// The update the last successful check found, kept here so an install has
/// something to download without another request. One lock for the whole
/// process: the app has one window.
fn pending() -> &'static Mutex<Option<Update>> {
    static PENDING: OnceLock<Mutex<Option<Update>>> = OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(None))
}

/// The version this build is, as the manifest compares it.
pub fn current_version() -> semver::Version {
    semver::Version::parse(env!("CARGO_PKG_VERSION")).expect("the crate version is semver")
}

/// Whether `remote` is newer than `current`. A malformed remote version is not
/// an update; the caller says so instead of offering a broken install.
pub fn is_newer(current: &str, remote: &str) -> bool {
    match (
        semver::Version::parse(current),
        semver::Version::parse(remote),
    ) {
        (Ok(current), Ok(remote)) => remote > current,
        _ => false,
    }
}

/// The updater configuration: both channels are endpoints of the same
/// `updater` release; only the channel's own manifest is requested.
pub fn config(channel: Channel) -> Config {
    Config {
        endpoints: vec![channel
            .endpoint()
            .parse()
            .expect("the shipped endpoint is a valid URL")],
        pubkey: PUBKEY.into(),
        // Passive: a progress bar, no questions. The installer itself is the
        // same NSIS one a download-and-run gets.
        windows: Some(WindowsConfig {
            install_mode: Some(WindowsUpdateInstallMode::Passive),
            installer_args: None,
        }),
    }
}

/// A check failure in the words the settings card shows: the updater's own
/// serde errors name wire fields ("missing field `format`"), which say
/// nothing to the person reading them, so a manifest that cannot be read
/// is named as such and anything else keeps its own words.
fn friendly(error: String) -> String {
    if error.contains("missing field") || error.contains("failed to parse") {
        "The update information could not be read.".to_string()
    } else {
        error
    }
}

/// The blocking check, on the caller's thread. `Ok(None)` is up to date.
pub fn find(channel: Channel) -> Result<Option<Update>, String> {
    let found = cargo_packager_updater::check_update(current_version(), config(channel))
        .map_err(|error| friendly(error.to_string()))?;
    // The crate compares versions too; keeping the rule here makes it testable
    // and visible: a manifest that names this build, or an older one, is not
    // an update.
    Ok(found.filter(|update| is_newer(env!("CARGO_PKG_VERSION"), &update.version)))
}

/// Take the update the last check found. The install path owns it from here.
pub fn take_pending() -> Option<Update> {
    pending().lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Whether a check has found an update that has not been installed yet.
pub fn has_pending() -> bool {
    pending()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some()
}

/// The installer URL the offered update names, for the portable zip's
/// "Download" link.
pub fn pending_url() -> Option<String> {
    pending()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|update| update.download_url.to_string())
}

/// Offer `update` again after a download or install failed, so "Install" can
/// be retried without another check.
pub fn remember(update: Update) {
    *pending().lock().unwrap_or_else(|e| e.into_inner()) = Some(update);
}

/// Check on a worker and report through [`crate::UpdateState`]. The launch
/// check and "Check now" are the same call: the difference is that the launch
/// one ran a moment ago, so its answer is quiet, and "Check now" is the
/// person's own click.
pub fn start(app: Weak<App>, channel: Channel) {
    if let Some(app) = app.upgrade() {
        let state = app.global::<crate::UpdateState>();
        // One check at a time: the launch check and a quick "Check now" can
        // arrive together.
        if state.get_checking() {
            return;
        }
        state.set_checking(true);
        state.set_error("".into());
    }

    let worker = app.clone();
    let spawned = std::thread::Builder::new()
        .name("conrod-update-check".into())
        .spawn(move || {
            let outcome = match find(channel) {
                Ok(Some(update)) => Outcome::Found {
                    version: update.version.clone(),
                    notes: update.body.clone().unwrap_or_default(),
                    update,
                },
                Ok(None) => Outcome::UpToDate,
                Err(error) => Outcome::Failed(error),
            };
            // A check that reached an answer settles the daily rule; one that
            // did not is retried at the next launch.
            if !matches!(outcome, Outcome::Failed(_)) {
                let root = conrod_core::settings::data_root();
                let mut prefs = Prefs::load(&root);
                prefs.channel = channel;
                prefs.checked_at = now();
                let _ = prefs.save(&root);
            }
            let _ = worker.upgrade_in_event_loop(move |app| {
                let state = app.global::<crate::UpdateState>();
                state.set_checking(false);
                match outcome {
                    Outcome::Found {
                        version,
                        notes,
                        update,
                    } => {
                        *pending().lock().unwrap_or_else(|e| e.into_inner()) = Some(update);
                        state.set_available(true);
                        state.set_up_to_date(false);
                        state.set_version(version.into());
                        state.set_notes(notes.into());
                    }
                    Outcome::UpToDate => {
                        *pending().lock().unwrap_or_else(|e| e.into_inner()) = None;
                        state.set_available(false);
                        state.set_up_to_date(true);
                        state.set_version("".into());
                        state.set_notes("".into());
                    }
                    Outcome::Failed(error) => {
                        // Keep whatever an earlier check found: an offline
                        // check does not withdraw an update already offered.
                        state.set_error(error.into());
                    }
                }
            });
        });
    if spawned.is_err() {
        if let Some(app) = app.upgrade() {
            let state = app.global::<crate::UpdateState>();
            state.set_checking(false);
            state.set_error("Could not start the update check.".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The manifest `scripts/latest-json.mjs` writes, verbatim in shape: one
    /// platform object under both keys, signature and url, plus the `format`
    /// the cargo-packager updater needs. Old Tauri clients ignore `format`;
    /// new clients read the plain `windows-x86_64` key.
    const MANIFEST: &str = r#"{
  "version": "1.0.6",
  "notes": "Faster grid, fixed export.",
  "pub_date": "2026-12-08T00:00:00Z",
  "platforms": {
    "windows-x86_64-nsis": {
      "signature": "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIGNhcmdvLXBhY2thZ2VyIHNlY3JldCBrZXkK",
      "url": "https://github.com/24th-Frame-Media/conrod/releases/download/v1.0.6/Conrod-1.0.6-win64-setup.exe",
      "format": "nsis"
    },
    "windows-x86_64": {
      "signature": "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIGNhcmdvLXBhY2thZ2VyIHNlY3JldCBrZXkK",
      "url": "https://github.com/24th-Frame-Media/conrod/releases/download/v1.0.6/Conrod-1.0.6-win64-setup.exe",
      "format": "nsis"
    }
  }
}"#;

    #[test]
    fn the_published_manifest_parses_with_its_format() {
        let release: cargo_packager_updater::RemoteRelease =
            serde_json::from_str(MANIFEST).expect("the manifest parses");
        assert_eq!(release.version.to_string(), "1.0.6");
        assert_eq!(release.notes.as_deref(), Some("Faster grid, fixed export."));
        assert!(
            matches!(
                release.format("windows-x86_64"),
                Ok(cargo_packager_updater::UpdateFormat::Nsis)
            ),
            "the updater needs format: nsis on the plain target key"
        );
        assert!(
            matches!(
                release.format("windows-x86_64-nsis"),
                Ok(cargo_packager_updater::UpdateFormat::Nsis)
            ),
            "the Tauri key carries the same object"
        );
        let url = release.download_url("windows-x86_64").expect("a url");
        assert!(url.as_str().ends_with("Conrod-1.0.6-win64-setup.exe"));
        assert!(!release.signature("windows-x86_64").unwrap().is_empty());
    }

    #[test]
    fn a_manifest_without_format_is_rejected() {
        // What the manifest looked like before `scripts/latest-json.mjs` added
        // `format`. Tauri reads the key suffix; the cargo-packager updater
        // requires the field, so a stale manifest is an error the window shows
        // rather than an install it cannot run. Old Tauri clients ignore the
        // extra field, which is why one manifest serves both.
        let old = MANIFEST.replace(",\n      \"format\": \"nsis\"", "");
        assert!(!old.contains("format"));
        let parsed = serde_json::from_str::<cargo_packager_updater::RemoteRelease>(&old);
        let error = parsed.expect_err("format is a required field");
        assert!(
            error.to_string().contains("format"),
            "the error names the missing field: {error}"
        );
    }

    #[test]
    fn versions_compare_the_semver_way() {
        assert!(is_newer("1.0.5", "1.0.6"));
        assert!(is_newer("1.0.5", "1.0.10"));
        assert!(is_newer("1.0.5", "1.1.0"));
        assert!(is_newer("1.0.5", "1.0.6-beta.1"));
        assert!(!is_newer("1.0.6", "1.0.6"));
        assert!(!is_newer("1.0.6", "1.0.5"));
        assert!(!is_newer("1.0.6", "1.0.6-rc.1"), "a pre-release is older");
        assert!(!is_newer("1.0.5", "not a version"));
        assert!(!is_newer("not a version", "1.0.6"));
    }

    #[test]
    fn the_config_follows_the_channel() {
        let stable = config(Channel::Stable);
        assert_eq!(stable.endpoints.len(), 1);
        assert_eq!(stable.endpoints[0].as_str(), Channel::Stable.endpoint());
        assert_eq!(stable.pubkey, PUBKEY);
        assert_eq!(
            stable.windows.as_ref().and_then(|w| w.install_mode.clone()),
            Some(WindowsUpdateInstallMode::Passive)
        );
        let beta = config(Channel::Beta);
        assert_eq!(beta.endpoints[0].as_str(), Channel::Beta.endpoint());
    }

    #[test]
    fn this_build_has_a_semver_version() {
        // `is_newer` would silently say no to everything if it did not.
        assert_eq!(current_version().to_string(), env!("CARGO_PKG_VERSION"));
    }
}
