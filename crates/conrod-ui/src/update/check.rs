//! Asking the manifest whether a newer Conrod exists.
//!
//! One worker thread, one HTTP request, and the answer handed back to the
//! window through the event loop. Nothing here logs the endpoint's query string
//! or the key: a check that fails says why, in the window, and nothing else.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use cargo_packager_updater::{Config, Update, WindowsConfig, WindowsUpdateInstallMode};
use slint::{ComponentHandle, Weak};

use super::{now, Channel, Prefs, PUBKEY};
use crate::App;

/// What a successful update check found when the manifest names a newer
/// version than this build. `update` is `None` when the manifest has no
/// in-app updater package for this platform (for example the Linux archive).
#[derive(Debug, Clone)]
pub struct Available {
    pub version: String,
    pub notes: String,
    pub update: Option<Update>,
}

/// What one check found, carried from the worker to the window.
#[allow(clippy::large_enum_variant)]
enum Outcome {
    /// A newer release, with its notes and an optional handle to install it.
    Found(Available),
    /// The manifest answered and this build is current.
    UpToDate,
    /// The check did not reach an answer: offline, a bad manifest, a bad
    /// signature. The message is shown, never swallowed.
    Failed(String),
}

/// Bumped whenever a check starts and whenever the channel changes. A worker
/// whose number no longer matches is stale: its answer belongs to the old
/// channel and must never be shown or offered.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// The number the next check's answer must still carry to be shown.
pub fn current_generation() -> u64 {
    GENERATION.load(Ordering::SeqCst)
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

/// The updater configuration for one manifest endpoint: both channels are
/// endpoints of the same `updater` release, and only the channel's own
/// manifest is requested.
fn config_at(endpoint: &str) -> Config {
    Config {
        endpoints: vec![endpoint
            .parse()
            .expect("the updater endpoint is a valid URL")],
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
pub fn find(channel: Channel) -> Result<Option<Available>, String> {
    find_from(current_version(), channel.endpoint())
}

/// [`find`] against a given build and manifest endpoint. The signature check
/// is the crate's, unchanged: it verifies the downloaded installer, and the
/// manifest's signature travels with the update it announces. When the current
/// platform has no entry in `platforms` (such as Linux `.tar.zst`), a newer
/// manifest still reports [`Available`] with `update: None` so the UI can link
/// to the release page instead of failing with `TargetNotFound`.
pub fn find_from(current: semver::Version, endpoint: &str) -> Result<Option<Available>, String> {
    let current_text = current.to_string();
    match cargo_packager_updater::check_update(current.clone(), config_at(endpoint)) {
        // The crate compares versions too; keeping the rule here makes it
        // testable and visible: a manifest that names this build, or an older
        // one, is not an update. Never an older version, on either channel.
        Ok(found) => Ok(found
            .filter(|update| is_newer(&current_text, &update.version))
            .map(|update| Available {
                version: update.version.clone(),
                notes: update.body.clone().unwrap_or_default(),
                update: Some(update),
            })),
        Err(cargo_packager_updater::Error::TargetNotFound(_)) => {
            Ok(newer_release(&current, endpoint)?.map(|release| Available {
                version: release.version,
                notes: release.notes,
                update: None,
            }))
        }
        Err(error) => Err(friendly(error.to_string())),
    }
}

/// What a manifest says of the newest release, for a copy no installer in it
/// fits. The manifests name a Windows installer and nothing else, and the
/// updater reads that as an error even when there is a newer version (#83).
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct Release {
    pub version: String,
    #[serde(default)]
    pub notes: String,
}

/// How long a check by hand waits for the manifest.
const MANIFEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// The release at `endpoint`, when it is newer than `current`. It carries no
/// installer, so nothing of it is ever run: the window only names the version
/// and opens Conrod's own release page.
pub fn newer_release(current: &semver::Version, endpoint: &str) -> Result<Option<Release>, String> {
    let text = conrod_io::assets::fetch_text(endpoint, MANIFEST_TIMEOUT)?;
    let release: Release = serde_json::from_str(&text)
        .map_err(|_| "The update information could not be read.".to_string())?;
    Ok(Some(release).filter(|r| is_newer(&current.to_string(), &r.version)))
}

/// The page to download `version` from. A version that is not one gets the
/// list of releases, so no text of the manifest ends up in an address.
pub fn release_page(version: &str) -> String {
    const RELEASES: &str = "https://github.com/24th-Frame-Media/conrod/releases";
    match semver::Version::parse(version) {
        Ok(version) => format!("{RELEASES}/tag/v{version}"),
        Err(_) => RELEASES.into(),
    }
}

/// One check, the way this copy is updated.
fn look(channel: Channel) -> Outcome {
    let found = if super::by_hand() {
        newer_release(&current_version(), channel.endpoint()).map(|found| {
            found.map(|release| Available {
                version: release.version,
                notes: release.notes,
                update: None,
            })
        })
    } else {
        find(channel)
    };
    match found {
        Ok(Some(available)) => Outcome::Found(available),
        Ok(None) => Outcome::UpToDate,
        Err(error) => Outcome::Failed(error),
    }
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

/// Throw away the update the last check found, so nothing can install it.
pub fn discard_pending() {
    *pending().lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// The channel changed: stale every check still running and throw away the
/// update found for the old channel.
pub fn invalidate_checks() {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    discard_pending();
}

/// Check on a worker and report through [`crate::UpdateState`]. The launch
/// check and "Check now" are the same call: the difference is that the launch
/// one ran a moment ago, so its answer is quiet, and "Check now" is the
/// person's own click.
pub fn start(app: Weak<App>, channel: Channel) {
    start_inner(app, channel, false);
}

/// [`start`] after the channel changed: a check for the old channel may
/// still be running, and its answer is stale, so this one takes its place.
pub fn start_fresh(app: Weak<App>, channel: Channel) {
    start_inner(app, channel, true);
}

fn start_inner(app: Weak<App>, channel: Channel, fresh: bool) {
    if let Some(app) = app.upgrade() {
        let state = app.global::<crate::UpdateState>();
        // One check at a time: the launch check and a quick "Check now" can
        // arrive together. A fresh check replaces the running one instead.
        if state.get_checking() && !fresh {
            return;
        }
        state.set_checking(true);
        state.set_error("".into());
    }
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;

    let worker = app.clone();
    let spawned = std::thread::Builder::new()
        .name("conrod-update-check".into())
        .spawn(move || {
            let outcome = look(channel);
            // A check that reached an answer settles the daily rule; one that
            // did not is retried at the next launch. A stale check, replaced
            // after a channel change, settles nothing and shows nothing. The
            // saved prefs keep the channel as loaded: a check never writes a
            // channel the person did not choose.
            if generation == current_generation() && !matches!(outcome, Outcome::Failed(_)) {
                let root = conrod_core::settings::data_root();
                let _ = Prefs::update(&root, |prefs| prefs.checked_at = now());
            }
            let _ = worker.upgrade_in_event_loop(move |app| {
                if generation != current_generation() {
                    // The channel changed while this check ran: the fresh
                    // check owns the window now, checking flag included.
                    return;
                }
                let state = app.global::<crate::UpdateState>();
                state.set_checking(false);
                match outcome {
                    Outcome::Found(Available {
                        version,
                        notes,
                        update,
                    }) => {
                        let by_hand = super::by_hand() || update.is_none();
                        *pending().lock().unwrap_or_else(|e| e.into_inner()) = update;
                        state.set_available(true);
                        state.set_up_to_date(false);
                        state.set_by_hand(by_hand);
                        state.set_version(version.into());
                        state.set_notes(notes.into());
                    }
                    Outcome::UpToDate => {
                        *pending().lock().unwrap_or_else(|e| e.into_inner()) = None;
                        state.set_available(false);
                        state.set_up_to_date(true);
                        state.set_by_hand(super::by_hand());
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
    if spawned.is_err() && generation == current_generation() {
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
        let stable = config_at(Channel::Stable.endpoint());
        assert_eq!(stable.endpoints.len(), 1);
        assert_eq!(stable.endpoints[0].as_str(), Channel::Stable.endpoint());
        assert_eq!(stable.pubkey, PUBKEY);
        assert_eq!(
            stable.windows.as_ref().and_then(|w| w.install_mode.clone()),
            Some(WindowsUpdateInstallMode::Passive)
        );
        let beta = config_at(Channel::Beta.endpoint());
        assert_eq!(beta.endpoints[0].as_str(), Channel::Beta.endpoint());
    }

    /// A manifest naming `version`, under every platform key the updater
    /// looks up, served like the published one.
    fn manifest(version: &str) -> String {
        let platform = |key: &str| {
            format!(
                r#""{key}": {{"signature": "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIGNhcmdvLXBhY2thZ2VyIHNlY3JldCBrZXkK", "url": "https://example.invalid/Conrod-{version}-setup.exe", "format": "nsis"}}"#
            )
        };
        format!(
            r#"{{"version": "{version}", "notes": "Local test notes.", "pub_date": "2026-12-08T00:00:00Z", "platforms": {{{}}}}}"#,
            [
                platform("windows-x86_64"),
                platform("windows-x86_64-nsis"),
                platform("linux-x86_64"),
                platform("macos-x86_64"),
            ]
            .join(",")
        )
    }

    /// Serve `body` as JSON on a loopback port until the process ends, and
    /// hand back its URL: the real check runs against a local manifest.
    fn serve(body: String) -> String {
        use std::io::{Read, Write};
        let listener =
            std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback manifest port");
        let url = format!("http://{}/latest.json", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut request = [0u8; 8192];
                let _ = stream.read(&mut request);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        url
    }

    fn version(text: &str) -> semver::Version {
        semver::Version::parse(text).unwrap()
    }

    #[test]
    fn the_channel_check_never_offers_an_older_version() {
        // A beta that follows stable: 1.0.7 is not an update for it, and
        // 2.0.0 is.
        let stable_url = serve(manifest("1.0.7"));
        assert!(
            find_from(version("2.0.0-beta.3"), &stable_url)
                .unwrap()
                .is_none(),
            "2.0.0-beta.3 following stable is up to date on 1.0.7"
        );
        let stable_url = serve(manifest("2.0.0"));
        let offered = find_from(version("2.0.0-beta.3"), &stable_url)
            .unwrap()
            .expect("2.0.0 is offered to 2.0.0-beta.3 on stable");
        assert_eq!(offered.version, "2.0.0");
        // A beta that follows beta: beta.3 is offered to beta.2, beta.1 is not.
        let beta_url = serve(manifest("2.0.0-beta.3"));
        let offered = find_from(version("2.0.0-beta.2"), &beta_url)
            .unwrap()
            .expect("beta.3 is offered to beta.2 on beta");
        assert_eq!(offered.version, "2.0.0-beta.3");
        let beta_url = serve(manifest("2.0.0-beta.1"));
        assert!(
            find_from(version("2.0.0-beta.2"), &beta_url)
                .unwrap()
                .is_none(),
            "an older beta is not an update"
        );
    }

    /// Issue 83: the manifests a release publishes hold Windows keys only.
    #[test]
    fn a_manifest_without_a_linux_installer_still_tells_of_the_new_version() {
        let url = serve(MANIFEST.into());
        let found = newer_release(&version("1.0.5"), &url)
            .expect("a manifest for Windows is not an error here")
            .expect("1.0.6 is newer than 1.0.5");
        assert_eq!(found.version, "1.0.6");
        assert_eq!(found.notes, "Faster grid, fixed export.");
        assert_eq!(
            newer_release(&version("1.0.6"), &url),
            Ok(None),
            "the same version is up to date"
        );
        assert_eq!(newer_release(&version("2.0.0-beta.4"), &url), Ok(None));
        // An unreadable reply is said in words, not as a parser's error.
        let broken = serve("<html>not a manifest</html>".into());
        assert_eq!(
            newer_release(&version("1.0.5"), &broken),
            Err("The update information could not be read.".into())
        );
    }

    #[test]
    fn the_download_page_is_always_conrods_own() {
        assert_eq!(
            release_page("2.0.0-beta.5"),
            "https://github.com/24th-Frame-Media/conrod/releases/tag/v2.0.0-beta.5"
        );
        assert_eq!(
            release_page("1.0.0/../../elsewhere"),
            "https://github.com/24th-Frame-Media/conrod/releases"
        );
    }

    #[test]
    fn both_channel_followers_are_offered_the_release() {
        use super::super::{default_channel_for, Channel};
        // Every release lands in both manifests, so one served manifest
        // stands for beta.json and latest.json alike.
        let url = serve(manifest("2.0.0"));
        // Never chose, still on the beta: the build defaults to beta and is
        // offered the release.
        assert_eq!(default_channel_for("2.0.0-beta.2"), Channel::Beta);
        let offered = find_from(version("2.0.0-beta.2"), &url)
            .unwrap()
            .expect("the unchoosing beta is offered 2.0.0");
        assert_eq!(offered.version, "2.0.0");
        // Having taken it, the same person now runs 2.0.0 and the unchosen
        // default has moved to stable with the build.
        assert_eq!(default_channel_for("2.0.0"), Channel::Stable);
        assert!(
            find_from(version("2.0.0"), &url).unwrap().is_none(),
            "on the release itself there is nothing newer to take"
        );
        // Chose beta: still on the beta channel at 2.0.0, so the next beta
        // is offered.
        let beta_url = serve(manifest("2.1.0-beta.1"));
        let offered = find_from(version("2.0.0"), &beta_url)
            .unwrap()
            .expect("the beta-choosing release build is offered the next beta");
        assert_eq!(offered.version, "2.1.0-beta.1");
    }

    #[test]
    fn a_channel_change_throws_away_the_pending_update_and_stales_old_checks() {
        let url = serve(manifest("2.0.0-beta.3"));
        let found = find_from(version("2.0.0-beta.2"), &url)
            .unwrap()
            .expect("beta.3 is found first");
        let update = found.update.expect("this platform is in the test manifest");
        remember(update);
        assert!(has_pending(), "the found update waits to install");
        let stale = current_generation();
        invalidate_checks();
        assert!(!has_pending(), "the other channel's update is thrown away");
        assert_ne!(current_generation(), stale, "old checks are stale");
    }

    fn manifest_for_platforms(version: &str, keys: &[&str]) -> String {
        let platforms: Vec<String> = keys
            .iter()
            .map(|key| {
                format!(
                    r#""{key}": {{"signature": "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIGNhcmdvLXBhY2thZ2VyIHNlY3JldCBrZXkK", "url": "https://example.invalid/Conrod-{version}-setup.exe", "format": "nsis"}}"#
                )
            })
            .collect();
        format!(
            r#"{{"version": "{version}", "notes": "Release notes for {version}.", "pub_date": "2026-12-08T00:00:00Z", "platforms": {{{}}}}}"#,
            platforms.join(",")
        )
    }

    #[test]
    fn newer_version_without_current_platform_reports_available_without_install() {
        // Matches scripts/latest-json.py (no linux-x86_64) plus an unrelated
        // key so the test exercises the absent-platform path on every OS.
        let other_only = serve(manifest_for_platforms("2.0.0", &["other-x86_64"]));
        let found = find_from(version("2.0.0-beta.4"), &other_only)
            .expect("absent platform must not error")
            .expect("newer version is still reported");
        assert_eq!(found.version, "2.0.0");
        assert_eq!(found.notes, "Release notes for 2.0.0.");
        assert!(
            found.update.is_none(),
            "no in-app updater handle when platform is absent"
        );

        #[cfg(target_os = "linux")]
        {
            let win_only = serve(manifest_for_platforms(
                "2.0.0-beta.5",
                &["windows-x86_64-nsis", "windows-x86_64"],
            ));
            let found = find_from(version("2.0.0-beta.4"), &win_only)
                .expect("linux-x86_64 absent from windows-only manifest must not error")
                .expect("newer version is reported on Linux");
            assert_eq!(found.version, "2.0.0-beta.5");
            assert_eq!(found.notes, "Release notes for 2.0.0-beta.5.");
            assert!(found.update.is_none());
        }
    }

    #[test]
    fn same_or_older_version_without_current_platform_reports_up_to_date() {
        let same_url = serve(manifest_for_platforms(
            "2.0.0-beta.4",
            &["windows-x86_64-nsis", "windows-x86_64"],
        ));
        assert!(
            find_from(version("2.0.0-beta.4"), &same_url)
                .expect("same version without platform must not error")
                .is_none(),
            "same version is up to date"
        );

        let older_url = serve(manifest_for_platforms("2.0.0-beta.3", &["other-x86_64"]));
        assert!(
            find_from(version("2.0.0-beta.4"), &older_url)
                .expect("older version without platform must not error")
                .is_none(),
            "older version is up to date"
        );
    }

    #[test]
    fn platform_present_in_manifest_keeps_in_app_updater() {
        let url = serve(manifest("2.0.0"));
        let found = find_from(version("2.0.0-beta.4"), &url)
            .expect("platform present succeeds")
            .expect("newer version is offered");
        assert_eq!(found.version, "2.0.0");
        assert_eq!(found.notes, "Local test notes.");
        let update = found
            .update
            .expect("platform present keeps in-app Update handle");
        assert_eq!(update.version, "2.0.0");
    }

    #[test]
    fn this_build_has_a_semver_version() {
        // `is_newer` would silently say no to everything if it did not.
        assert_eq!(current_version().to_string(), env!("CARGO_PKG_VERSION"));
    }
}
