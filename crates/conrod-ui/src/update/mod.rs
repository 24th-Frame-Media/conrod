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
    /// Which manifest to follow.
    pub channel: Channel,
    /// Unix seconds of the last check that produced an answer; 0 for never.
    pub checked_at: i64,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            check: true,
            channel: Channel::Stable,
            checked_at: 0,
        }
    }
}

impl Prefs {
    /// Read the file; a missing, unreadable or malformed file is the default
    /// prefs. Keys this build does not know are left in the file untouched by
    /// [`Prefs::save`], so another lane may add its own.
    pub fn load(root: &Path) -> Prefs {
        let text = match std::fs::read_to_string(prefs_path(root)) {
            Ok(text) => text,
            Err(_) => return Prefs::default(),
        };
        let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&text) else {
            return Prefs::default();
        };
        let mut prefs = Prefs::default();
        if let Some(Value::Bool(check)) = map.get("update_check") {
            prefs.check = *check;
        }
        if let Some(Value::String(channel)) = map.get("update_channel") {
            prefs.channel = Channel::parse(channel);
        }
        if let Some(Value::Number(checked)) = map.get("update_checked_at") {
            prefs.checked_at = checked.as_i64().unwrap_or(0);
        }
        prefs
    }

    /// Write the three keys, keeping whatever else the file holds. Atomic: a
    /// crash mid-write leaves the old file readable.
    pub fn save(&self, root: &Path) -> std::io::Result<()> {
        let _guard = SAVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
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
        map.insert(
            "update_channel".into(),
            Value::String(self.channel.word().into()),
        );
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

/// Whether a scan or an identify run is in progress. Both lanes report
/// `state: "running"` while they work; the confirm sheet asks the person to
/// stop one before an install restarts the app.
pub fn busy(app: &crate::App) -> bool {
    use slint::ComponentHandle;
    app.global::<crate::ScanLive>().get_state() == "running"
        || app.global::<crate::IdentifyLive>().get_state() == "running"
}

/// The launch hook: one check a day, on a worker, after the window is up.
/// `main.rs` calls this once; `--mock` runs the same path so a snapshot of the
/// settings sheet has data.
pub fn launch_check(app: &crate::App) {
    use slint::ComponentHandle;
    let root = conrod_core::settings::data_root();
    let prefs = Prefs::load(&root);
    // What the settings sheet shows before any check has answered: the stored
    // choices, so the first paint is not a guess.
    let state = app.global::<crate::UpdateState>();
    state.set_enabled(prefs.check);
    state.set_channel(prefs.channel.word().into());
    state.set_portable(is_portable());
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
        assert_eq!(prefs.channel, Channel::Stable);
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
            checked_at: 1_700_000_000,
        };
        // Something a later settings lane stores in the same file.
        std::fs::write(prefs_path(&root), r#"{"something_else": {"kept": true}}"#).unwrap();
        prefs.save(&root).expect("prefs save");
        assert_eq!(Prefs::load(&root), prefs);
        let text = std::fs::read_to_string(prefs_path(&root)).unwrap();
        assert!(text.contains("something_else"), "foreign keys survive");
        assert!(text.contains("\"update_check\": false"));
        assert!(text.contains("\"update_channel\": \"beta\""));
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
