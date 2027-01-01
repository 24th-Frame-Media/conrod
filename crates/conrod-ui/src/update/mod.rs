//! Conrod's signed in-app updater (slint-port Phase 8).
//!
//! The same release manifest Tauri's updater reads (`latest.json` on the
//! `updater` release, `beta.json` for the beta channel), the same minisign
//! signature, and the same NSIS installer arguments — see
//! `docs/dev/installer-compat.md` for why they are identical. Three parts:
//!
//! - [`check`] asks the endpoint whether a newer version exists.
//! - [`install`] downloads it with progress and runs the installer passively.
//! - this module holds what both need: the endpoints, the public key, the
//!   channel and the daily-check preferences.
//!
//! The window reads [`crate::UpdateState`]; everything here is written from a
//! worker thread through `upgrade_in_event_loop`, so no Slint call ever crosses
//! threads. The settings sheet that draws the state is L51's; this lane wires
//! the launch check, "Check now", install and confirm entry points from
//! `main.rs`.

pub mod check;
pub mod install;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

/// Serializes concurrent read-modify-write saves to `updates.json`.
static SAVE_LOCK: Mutex<()> = Mutex::new(());
/// Per-process sequence counter for unique temp files alongside `updates.json`.
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// stable builds follow this manifest; a stable release also refreshes it.
pub const STABLE_ENDPOINT: &str =
    "https://github.com/24th-Frame-Media/conrod/releases/download/updater/latest.json";
/// pre-release builds follow this one. It takes every release, so a beta user
/// moves to the stable build when it ships.
pub const BETA_ENDPOINT: &str =
    "https://github.com/24th-Frame-Media/conrod/releases/download/updater/beta.json";
/// The minisign public key compiled into the Tauri app (`tauri.conf.json`).
/// Identical in both clients: one installer signature verifies for both.
pub const PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDRGRTE4NDhFRkNFQkM3MTgKUldRWXgrdjhqb1RoVDc1QmRmeG9aMjBxNHVqbDd1UFZ4eHNCcW1CQ2N2ZkRUUGpteWxOanpHVnEK";
/// The marker file, beside the executable, that says this copy is the portable
/// zip: the updater then only offers a download link.
pub const PORTABLE_MARKER: &str = "portable";
/// The file beside the executable the portable zip ships, and the one the
/// uninstaller leaves alone.
const PREFS_FILE: &str = "updates.json";
/// A day between automatic checks, as the React app did one per Settings visit.
const DAY_SECONDS: i64 = 24 * 60 * 60;
/// The marker that the channel in `updates.json` is the person's own choice.
/// Written only when the person changes the control in Settings: up to beta 2
/// every successful check wrote `update_channel` with no control existing, so
/// that key alone is never read as a choice.
const CHANNEL_CHOSEN_KEY: &str = "update_channel_chosen";

/// Which manifest the app follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Channel {
    /// Stable releases only (`latest.json`).
    #[default]
    Stable,
    /// Every release (`beta.json`).
    Beta,
}

impl Channel {
    pub fn endpoint(self) -> &'static str {
        match self {
            Channel::Stable => STABLE_ENDPOINT,
            Channel::Beta => BETA_ENDPOINT,
        }
    }

    /// The word the settings file and the UI store.
    pub fn word(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Beta => "beta",
        }
    }

    /// Nonsense and old values fall back to stable, never to beta.
    pub fn parse(word: &str) -> Channel {
        if word.eq_ignore_ascii_case("beta") {
            Channel::Beta
        } else {
            Channel::Stable
        }
    }
}

/// Whether `version` names a pre-release build (`2.0.0-beta.2`, not `2.0.0`).
pub fn is_pre_release(version: &str) -> bool {
    semver::Version::parse(version).is_ok_and(|parsed| !parsed.pre.is_empty())
}

/// The channel a build follows when the person has never chosen one: a
/// pre-release build follows beta, a release build follows stable.
pub fn default_channel_for(version: &str) -> Channel {
    if is_pre_release(version) {
        Channel::Beta
    } else {
        Channel::Stable
    }
}

/// [`default_channel_for`] for this build.
pub fn default_channel() -> Channel {
    default_channel_for(env!("CARGO_PKG_VERSION"))
}

/// Where the update preferences live: beside the settings, in the data root.
/// Kept out of `settings.json` because that file is the typed engine
/// [`conrod_core::settings::Settings`], which round-trips only the keys it
/// knows and would drop these on the next save.
pub fn prefs_path(root: &Path) -> PathBuf {
    root.join(PREFS_FILE)
}

/// The three update preferences, with the defaults a first run gets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prefs {
    /// Check for an update at launch, at most once a day. On by default.
    pub check: bool,
    /// Which manifest to follow: the person's choice when they made one,
    /// otherwise the channel this build defaults to.
    pub channel: Channel,
    /// Whether the person chose `channel` in Settings themselves. Only then
    /// is a channel written to the file.
    pub channel_chosen: bool,
    /// Unix seconds of the last check that produced an answer; 0 for never.
    pub checked_at: i64,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            check: true,
            channel: default_channel(),
            channel_chosen: false,
            checked_at: 0,
        }
    }
}

impl Prefs {
    /// Read the file; a missing, unreadable or malformed file is the default
    /// prefs. Keys this build does not know are left in the file untouched by
    /// [`Prefs::update`], so another lane may add its own.
    pub fn load(root: &Path) -> Prefs {
        Self::load_with_default(root, default_channel())
    }

    /// [`Prefs::load`] with the unchosen channel a given build follows, so
    /// what an unchoosing build does at the next release is testable without
    /// waiting for the version to change.
    fn load_with_default(root: &Path, default: Channel) -> Prefs {
        let base = Prefs {
            channel: default,
            ..Prefs::default()
        };
        let text = match std::fs::read_to_string(prefs_path(root)) {
            Ok(text) => text,
            Err(_) => return base,
        };
        let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&text) else {
            return base;
        };
        let mut prefs = base;
        if let Some(Value::Bool(check)) = map.get("update_check") {
            prefs.check = *check;
        }
        // The channel counts only with the marker the person's own change
        // writes. Without it the stored word may be the one every check wrote
        // before the control existed, so the build's default stands.
        if let Some(Value::Bool(true)) = map.get(CHANNEL_CHOSEN_KEY) {
            prefs.channel_chosen = true;
            if let Some(Value::String(channel)) = map.get("update_channel") {
                prefs.channel = Channel::parse(channel);
            }
        }
        if let Some(Value::Number(checked)) = map.get("update_checked_at") {
            prefs.checked_at = checked.as_i64().unwrap_or(0);
        }
        prefs
    }

    /// Change the prefs and write them back as one step under [`SAVE_LOCK`]:
    /// the load, the change and the save cannot interleave with another
    /// writer, so a check finishing cannot write back the state it loaded
    /// before the person chose a channel and remove that choice. Every
    /// writer goes through here.
    pub fn update(root: &Path, change: impl FnOnce(&mut Prefs)) -> std::io::Result<()> {
        let _guard = SAVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut prefs = Prefs::load(root);
        change(&mut prefs);
        prefs.save_locked(root)
    }

    /// The write half of [`Prefs::update`], with [`SAVE_LOCK`] already held:
    /// the check keys, and the channel only when it was chosen, keeping
    /// whatever else the file holds. Atomic: a crash mid-write leaves the old
    /// file readable.
    fn save_locked(&self, root: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(root)?;
        let path = prefs_path(root);
        // Merge over what is there, so a key another part of the app added is
        // not lost to an update preference change.
        let mut map = match std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        {
            Some(Value::Object(map)) => map,
            _ => Map::new(),
        };
        map.insert("update_check".into(), Value::Bool(self.check));
        if self.channel_chosen {
            map.insert(
                "update_channel".into(),
                Value::String(self.channel.word().into()),
            );
            map.insert(CHANNEL_CHOSEN_KEY.into(), Value::Bool(true));
        } else {
            // A check never writes a channel nobody chose. Removing the keys
            // also clears the word the old checks wrote on their own.
            map.remove("update_channel");
            map.remove(CHANNEL_CHOSEN_KEY);
        }
        map.insert("update_checked_at".into(), Value::from(self.checked_at));
        let text =
            serde_json::to_string_pretty(&Value::Object(map)).map_err(std::io::Error::other)?;
        let temp = path.with_file_name(format!(
            "updates.json.{}.{}.tmp",
            std::process::id(),
            TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        {
            use std::io::Write;
            let mut file = std::fs::File::create(&temp)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
        }
        let renamed = std::fs::rename(&temp, &path);
        if renamed.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        renamed
    }

    /// Whether an automatic check is due: enabled, and a day since the last
    /// check that produced an answer.
    pub fn due(&self, now: i64) -> bool {
        self.check && (self.checked_at <= 0 || now.saturating_sub(self.checked_at) >= DAY_SECONDS)
    }
}

/// Unix seconds, the clock the prefs store.
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// The marker file's presence in `dir`: the portable zip ships one beside
/// Conrod.exe, the installer never creates it.
pub fn portable_in(dir: &Path) -> bool {
    dir.join(PORTABLE_MARKER).exists()
}

/// Whether this copy of the app is the portable zip, decided by the directory
/// of the running executable.
pub fn is_portable() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(portable_in))
        .unwrap_or(false)
}

/// Whether this copy is updated by the person: releases carry an installer
/// for Windows only. On Linux Conrod says that a new version is out and opens
/// its page; what then installs it (the archive, a package manager) is theirs.
pub fn by_hand() -> bool {
    !cfg!(windows)
}

/// Whether an album is scanned or read right now: the confirm sheet asks the
/// person to stop that before an install restarts the app.
pub fn busy() -> bool {
    crate::scan_live::busy()
}

/// Show the stored choices in `UpdateState` before any check has answered,
/// so the first paint is not a guess. A `--mock` run shows them too, without
/// making a network call. Returns the prefs it showed.
pub fn prime(app: &crate::App) -> Prefs {
    use slint::ComponentHandle;
    let prefs = Prefs::load(&conrod_core::settings::data_root());
    let state = app.global::<crate::UpdateState>();
    state.set_enabled(prefs.check);
    state.set_channel(prefs.channel.word().into());
    state.set_portable(is_portable());
    state.set_by_hand(by_hand());
    prefs
}

/// The launch hook: one check a day, on a worker, after the window is up.
/// `main.rs` calls this once; `--mock` runs [`prime`] instead so a snapshot
/// of the settings sheet has data but makes no network call.
pub fn launch_check(app: &crate::App) {
    use slint::ComponentHandle;
    let prefs = prime(app);
    if !prefs.due(now()) {
        return;
    }
    check::start(app.as_weak(), prefs.channel);
}

/// "Check now": the same check, ignoring the daily rule and the opt-out.
pub fn check_now(app: &crate::App) {
    use slint::ComponentHandle;
    let root = conrod_core::settings::data_root();
    let prefs = Prefs::load(&root);
    check::start(app.as_weak(), prefs.channel);
}

/// The person changed the channel in Settings: store the choice, throw away
/// an update already found for the other channel so Install can never take
/// it, stale any check still running for the old channel, and check again
/// now. Choosing the channel already shown only records the choice.
pub fn change_channel(app: &crate::App, channel: Channel) {
    use slint::ComponentHandle;
    let state = app.global::<crate::UpdateState>();
    let shown = state.get_channel().to_string();
    state.set_save_error("".into());
    // Store first: if the choice cannot be saved, the control goes back to
    // the channel still in force and the card says why, instead of showing
    // a choice a restart would lose.
    if let Err(error) = install::set_channel(channel) {
        state.set_channel(shown.into());
        state.set_save_error(format!("{error}").into());
        return;
    }
    if shown == channel.word() {
        return;
    }
    check::invalidate_checks();
    state.set_channel(channel.word().into());
    state.set_available(false);
    state.set_up_to_date(false);
    state.set_by_hand(by_hand());
    state.set_version("".into());
    state.set_notes("".into());
    state.set_download_url("".into());
    state.set_error("".into());
    check::start_fresh(app.as_weak(), channel);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("conrod-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a scratch directory");
        dir
    }

    #[test]
    fn first_run_checks_once_a_day() {
        let prefs = Prefs::default();
        assert!(prefs.check, "checking is on by default");
        assert_eq!(prefs.channel, default_channel());
        assert!(!prefs.channel_chosen, "nobody has chosen a channel yet");
        assert!(prefs.due(1_000_000), "never checked is due");
        let checked = Prefs {
            checked_at: 1_000_000,
            ..prefs.clone()
        };
        assert!(
            !checked.due(1_000_000 + 60 * 60),
            "an hour later is not due"
        );
        assert!(
            !checked.due(1_000_000 + DAY_SECONDS - 1),
            "a second short of a day is not due"
        );
        assert!(checked.due(1_000_000 + DAY_SECONDS), "a day later is due");
        let off = Prefs {
            check: false,
            ..checked
        };
        assert!(!off.due(1_000_000 + 2 * DAY_SECONDS), "opted out stays off");
    }

    #[test]
    fn prefs_round_trip_and_keep_foreign_keys() {
        let root = scratch("prefs");
        let prefs = Prefs {
            check: false,
            channel: Channel::Beta,
            channel_chosen: true,
            checked_at: 1_700_000_000,
        };
        // Something a later settings lane stores in the same file.
        std::fs::write(prefs_path(&root), r#"{"something_else": {"kept": true}}"#).unwrap();
        let stored = prefs.clone();
        Prefs::update(&root, |loaded| *loaded = stored).expect("prefs update");
        assert_eq!(Prefs::load(&root), prefs);
        let text = std::fs::read_to_string(prefs_path(&root)).unwrap();
        assert!(text.contains("something_else"), "foreign keys survive");
        assert!(text.contains("\"update_check\": false"));
        assert!(text.contains("\"update_channel\": \"beta\""));
        assert!(text.contains("\"update_channel_chosen\": true"));
        assert!(text.contains("\"update_checked_at\": 1700000000"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_or_broken_file_is_the_default() {
        let root = scratch("prefs-broken");
        assert_eq!(Prefs::load(&root), Prefs::default());
        std::fs::write(prefs_path(&root), "not json at all").unwrap();
        assert_eq!(Prefs::load(&root), Prefs::default());
        // The wrong type is ignored per key, not fatal.
        std::fs::write(
            prefs_path(&root),
            r#"{"update_check": "yes", "update_channel": 7, "update_checked_at": null}"#,
        )
        .unwrap();
        assert_eq!(Prefs::load(&root), Prefs::default());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_first_run_follows_this_builds_default_channel() {
        assert_eq!(Prefs::default().channel, default_channel());
        assert!(!Prefs::default().channel_chosen);
    }

    #[test]
    fn a_saved_stable_without_a_choice_marker_is_not_a_choice() {
        // Up to beta 2 every successful check wrote this value, and nobody
        // could choose it: a beta build must not follow it.
        let root = scratch("legacy-stable");
        std::fs::write(
            prefs_path(&root),
            r#"{"update_check": true, "update_channel": "stable", "update_checked_at": 1700000000}"#,
        )
        .unwrap();
        let prefs = Prefs::load(&root);
        assert_eq!(
            prefs.channel,
            default_channel(),
            "the legacy stable value is ignored"
        );
        assert!(!prefs.channel_chosen, "no choice was ever made");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_check_save_never_writes_a_channel_the_user_did_not_choose() {
        let root = scratch("check-save");
        std::fs::write(
            prefs_path(&root),
            r#"{"update_channel": "stable", "something_else": {"kept": true}}"#,
        )
        .unwrap();
        Prefs::update(&root, |prefs| prefs.checked_at = 1_700_000_100).expect("prefs update");
        let text = std::fs::read_to_string(prefs_path(&root)).unwrap();
        assert!(
            !text.contains("update_channel"),
            "no channel is written for a check: {text}"
        );
        assert!(text.contains("something_else"), "foreign keys survive");
        assert!(text.contains("\"update_checked_at\": 1700000100"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_default_channel_follows_the_build() {
        assert_eq!(default_channel_for("2.0.0-beta.2"), Channel::Beta);
        assert_eq!(default_channel_for("2.0.0-rc.1"), Channel::Beta);
        assert_eq!(default_channel_for("1.0.7"), Channel::Stable);
        assert_eq!(default_channel_for("2.0.0"), Channel::Stable);
        assert_eq!(default_channel_for("not a version"), Channel::Stable);
        assert!(is_pre_release("2.0.0-beta.2"));
        assert!(!is_pre_release("2.0.0"));
    }

    #[test]
    fn a_chosen_stable_is_honoured_on_a_beta_build() {
        let root = scratch("chosen-stable");
        std::fs::write(
            prefs_path(&root),
            r#"{"update_channel": "stable", "update_channel_chosen": true}"#,
        )
        .unwrap();
        let prefs = Prefs::load(&root);
        assert_eq!(prefs.channel, Channel::Stable);
        assert!(prefs.channel_chosen);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_build_that_never_chose_moves_with_the_release_and_a_choice_stays() {
        // The file beta 2's checks left behind: no choice was ever made.
        let root = scratch("never-chose");
        std::fs::write(
            prefs_path(&root),
            r#"{"update_channel": "stable", "update_checked_at": 1700000000}"#,
        )
        .unwrap();
        assert_eq!(
            Prefs::load_with_default(&root, default_channel_for("2.0.0-beta.2")).channel,
            Channel::Beta,
            "on the beta the unchosen default is beta"
        );
        assert_eq!(
            Prefs::load_with_default(&root, default_channel_for("2.0.0")).channel,
            Channel::Stable,
            "the same person, now on the release build, follows stable"
        );
        let _ = std::fs::remove_dir_all(&root);
        // Someone who chose beta stays on beta on the release build.
        let root = scratch("chose-beta");
        std::fs::write(
            prefs_path(&root),
            r#"{"update_channel": "beta", "update_channel_chosen": true}"#,
        )
        .unwrap();
        let prefs = Prefs::load_with_default(&root, default_channel_for("2.0.0"));
        assert_eq!(prefs.channel, Channel::Beta);
        assert!(prefs.channel_chosen);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_check_finishing_cannot_undo_a_channel_choice_made_mid_check() {
        use std::sync::mpsc;
        let root = scratch("update-race");
        std::fs::write(prefs_path(&root), r#"{"update_channel": "stable"}"#).unwrap();
        let (started_tx, started_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        // The check worker: inside its update, holding the lock, checked_at
        // not yet changed.
        let worker_root = root.clone();
        let worker = std::thread::spawn(move || {
            Prefs::update(&worker_root, |prefs| {
                let _ = started_tx.send(());
                let _ = release_rx.recv();
                prefs.checked_at = 1_700_000_200;
            })
            .expect("the worker update saves");
        });
        started_rx.recv().expect("the worker is inside its update");
        // The person chooses Stable meanwhile.
        let person_root = root.clone();
        let (attempting_tx, attempting_rx) = mpsc::channel::<()>();
        let person = std::thread::spawn(move || {
            let _ = attempting_tx.send(());
            Prefs::update(&person_root, |prefs| {
                prefs.channel = Channel::Stable;
                prefs.channel_chosen = true;
            })
            .expect("the choice saves");
        });
        attempting_rx.recv().expect("the choice is being made");
        release_tx.send(()).expect("release the worker");
        worker.join().unwrap();
        person.join().unwrap();
        let prefs = Prefs::load(&root);
        assert_eq!(prefs.checked_at, 1_700_000_200, "the check still landed");
        assert_eq!(prefs.channel, Channel::Stable, "the choice survived it");
        assert!(prefs.channel_chosen, "the marker survived it");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn channels_pick_their_manifest() {
        assert_eq!(Channel::parse("beta"), Channel::Beta);
        assert_eq!(Channel::parse("BETA"), Channel::Beta);
        assert_eq!(Channel::parse("stable"), Channel::Stable);
        assert_eq!(Channel::parse(""), Channel::Stable);
        assert!(Channel::Stable.endpoint().ends_with("/updater/latest.json"));
        assert!(Channel::Beta.endpoint().ends_with("/updater/beta.json"));
        // One repository, one updater release, two manifests.
        assert_eq!(
            Channel::Stable.endpoint().rsplit_once('/').unwrap().0,
            Channel::Beta.endpoint().rsplit_once('/').unwrap().0
        );
    }

    #[test]
    fn the_marker_file_is_portable() {
        let root = scratch("portable");
        assert!(!portable_in(&root), "an installed copy has no marker");
        std::fs::write(root.join(PORTABLE_MARKER), "").unwrap();
        assert!(portable_in(&root), "the zip's marker says portable");
        let _ = std::fs::remove_dir_all(&root);
    }
}
