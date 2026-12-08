//! Colour management: which profile the monitor has, and the user's
//! setting that turns previews' conversion on or off.
//!
//! The pipeline is the plan's §2.5: a JPEG's embedded profile (or sRGB when
//! it carries none) is transformed to the profile of the monitor the window
//! is on, perceptually, on the decode thread, for thumbnails, previews and
//! crops alike. On Linux the target is sRGB, so every transform is the
//! identity and is skipped; the setting matters only where a profile is
//! read.
//!
//! A monitor Windows drives in advanced colour (HDR) is passthrough too:
//! the desktop is already wide gamut, so the pictures are shown as stored
//! and no transform is made to the monitor's profile.
//!
//! The setting is `color_manage_previews` in `<data_root>/ui-prefs.json`,
//! the file the shell (L34) owns, and defaults to on. This module only
//! reads it and swaps the flag the decoders ask
//! [`manage_previews`]; the shell writes the file when the user flips the
//! switch.

// The services and the shell (L31, L33, L34) construct this library; until
// they land in the same binary nothing here is called.
#![allow(dead_code)]

pub mod monitor;
pub mod transform;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::RwLock;

#[allow(unused_imports)] // the window's watch is installed by the shell (L34)
pub use monitor::{MonitorProfile, MonitorWatch};

/// The pref's key in `ui-prefs.json`, as the shell writes it.
pub const MANAGE_PREVIEWS_KEY: &str = "color_manage_previews";

/// Whether previews are colour-managed. On by default; the shell flips it.
static MANAGE_PREVIEWS: AtomicBool = AtomicBool::new(true);

/// Whether the decoders should transform to the monitor profile.
pub fn manage_previews() -> bool {
    MANAGE_PREVIEWS.load(Ordering::Relaxed)
}

/// Turn the conversion on or off; the next decode reads it. The file is
/// the shell's to write, so this only moves the flag.
pub fn set_manage_previews(on: bool) {
    MANAGE_PREVIEWS.store(on, Ordering::Relaxed);
}

/// Read `color_manage_previews` from `<root>/ui-prefs.json` and apply it.
/// A missing file, an unreadable one or a key of another type leaves the
/// setting on, so a fresh install is colour-managed.
pub fn load_manage_previews(root: &Path) -> bool {
    let path = root.join("ui-prefs.json");
    let on = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|value| value.get(MANAGE_PREVIEWS_KEY).and_then(|v| v.as_bool()))
        .unwrap_or(true);
    set_manage_previews(on);
    on
}

/// The monitor profile in use, shared with every decode thread: read by
/// [`monitor::MonitorWatch`] when the window moves, read by the decoders
/// per picture.
#[derive(Debug)]
pub struct ColorState {
    target: RwLock<MonitorProfile>,
}

impl ColorState {
    /// A state holding `profile`.
    pub fn new(profile: MonitorProfile) -> Self {
        Self {
            target: RwLock::new(profile),
        }
    }

    /// The profile of the monitor, whatever the setting says: what the
    /// watch compares against.
    pub fn current(&self) -> MonitorProfile {
        self.target
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The profile a decode should transform to: the monitor's, or sRGB
    /// when the user turned colour management off.
    pub fn target(&self) -> MonitorProfile {
        if manage_previews() {
            self.current()
        } else {
            MonitorProfile::srgb()
        }
    }

    /// Swap in a profile read now; true when it differs from the one held,
    /// the case worth a trace line.
    pub fn set(&self, profile: MonitorProfile) -> bool {
        let mut held = self.target.write().unwrap_or_else(|e| e.into_inner());
        if *held == profile {
            return false;
        }
        *held = profile;
        true
    }
}

impl Default for ColorState {
    fn default() -> Self {
        Self::new(MonitorProfile::srgb())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The flag is process-wide, so the tests that move it take turns.
    static PREF: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn a_fresh_install_is_colour_managed() {
        let _pref = PREF.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("conrod-prefs-none-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert!(load_manage_previews(&root), "no file means on");
        assert!(manage_previews());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_pref_is_read_and_the_default_kept_on_a_bad_file() {
        let _pref = PREF.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("conrod-prefs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("ui-prefs.json");

        std::fs::write(&path, br#"{"color_manage_previews": false}"#).unwrap();
        assert!(!load_manage_previews(&root));
        assert!(!manage_previews());

        std::fs::write(&path, br#"{"color_manage_previews": "yes"}"#).unwrap();
        assert!(load_manage_previews(&root), "a string is not a switch");
        assert!(manage_previews());

        std::fs::write(&path, b"not json at all").unwrap();
        assert!(load_manage_previews(&root), "a corrupt file leaves it on");

        std::fs::write(&path, br#"{"color_manage_previews": false}"#).unwrap();
        assert!(!load_manage_previews(&root));
        let _ = std::fs::remove_dir_all(&root);
        set_manage_previews(true);
    }

    #[test]
    fn the_target_is_srgb_when_the_setting_is_off() {
        let _pref = PREF.lock().unwrap_or_else(|e| e.into_inner());
        let state = ColorState::new(MonitorProfile::srgb());
        assert!(!state.set(MonitorProfile::srgb()), "the same profile");
        let profiled = MonitorProfile {
            device: "test".into(),
            icc: Some(vec![7; 128]),
            note: None,
            hdr: false,
        };
        assert!(state.set(profiled.clone()));
        assert_eq!(state.target(), profiled);
        set_manage_previews(false);
        assert!(state.target().is_srgb(), "the switch overrides the monitor");
        set_manage_previews(true);
        assert_eq!(state.target(), profiled);
    }
}
