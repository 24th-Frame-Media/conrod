//! The window's remembered choices: `<data_root>/ui-prefs.json`.
//!
//! The file keeps the same flat keys the React app kept in WebView2's
//! localStorage, so a preference names the same thing it always did
//! (`conrod-theme`, `conrod.layout.<mode>`, `conrod.layout.sideW`,
//! `conrod.cell.<kind>`, `conrod.side.<mode>.<id>`). Writing is atomic: a
//! temporary file beside the real one, then a rename. Writes are debounced by
//! `DEBOUNCE`, because a drag on a pane produces a change every frame; the host
//! runs `flush_if_due` from a timer and calls `flush` once at exit.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use conrod_view::layout::{
    layout_key, parse_cell, parse_layout, parse_section_open, section_key, write_layout,
    LayoutMode, Stored,
};

/// The pref that names the palette: `charcoal`, `grey` or `light`.
pub const THEME_KEY: &str = "conrod-theme";
/// Compare's pane count (1, 2 or 4), React's `conrod.comparePanes`.
pub const COMPARE_PANES_KEY: &str = "conrod.comparePanes";
/// The sidebar's width, one choice for the whole app rather than per mode.
pub const SIDE_WIDTH_KEY: &str = "conrod.layout.sideW";
/// How long after the last change the file is written.
pub const DEBOUNCE: Duration = Duration::from_millis(500);

/// The three palettes plus the two names the old React app stored.
pub fn theme_name(value: Option<&str>) -> &'static str {
    match value {
        Some("grey") => "grey",
        Some("light") => "light",
        _ => "charcoal",
    }
}

/// The window's remembered choices on disk.
#[derive(Debug, Clone)]
pub struct Prefs {
    path: PathBuf,
    values: BTreeMap<String, String>,
    /// The keys changed since the last write. A flush merges just these over
    /// the file, so a second handle on the same file (the shell's and the
    /// settings page's) never drops the other's choices.
    changed: BTreeSet<String>,
    dirty: bool,
    changed_at: Option<Instant>,
    /// The last write's failure, in words, for the log.
    error: Option<String>,
}

impl Prefs {
    /// The pref file in a data root.
    pub fn in_root(root: &Path) -> Prefs {
        Prefs::load(root.join("ui-prefs.json"))
    }

    /// Read the file. A missing, unreadable or malformed file is no choices,
    /// never an error the window has to handle.
    pub fn load(path: impl Into<PathBuf>) -> Prefs {
        let path = path.into();
        let values = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<BTreeMap<String, String>>(&text).ok())
            .unwrap_or_default();
        Prefs {
            path,
            values,
            changed: BTreeSet::new(),
            dirty: false,
            changed_at: None,
            error: None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    /// Remember one value. The same value again is not a change.
    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        let value = value.into();
        if self.values.get(key) == Some(&value) {
            return;
        }
        self.values.insert(key.to_string(), value);
        self.changed.insert(key.to_string());
        self.touched();
    }

    pub fn remove(&mut self, key: &str) {
        if self.values.remove(key).is_some() {
            self.changed.insert(key.to_string());
            self.touched();
        }
    }

    fn touched(&mut self) {
        self.dirty = true;
        self.changed_at = Some(Instant::now());
    }

    pub fn dirty(&self) -> bool {
        self.dirty
    }

    /// The part of a drag's changes that has waited out the debounce.
    pub fn due(&self, now: Instant) -> bool {
        match self.changed_at {
            Some(at) => now.saturating_duration_since(at) >= DEBOUNCE,
            None => false,
        }
    }

    /// Write the file if it has waited out the debounce. Returns whether a
    /// write happened.
    pub fn flush_if_due(&mut self, now: Instant) -> bool {
        if !self.dirty || !self.due(now) {
            return false;
        }
        self.flush().is_ok()
    }

    /// Write the file now, if anything changed. The write is atomic: a
    /// temporary file beside it and a rename, so a crash leaves the old file
    /// whole.
    pub fn flush(&mut self) -> Result<(), String> {
        if !self.dirty {
            return Ok(());
        }
        // Merge over what is on disk: this handle only writes the keys it
        // changed, so another handle's choices (the shell's layout, this
        // page's display settings) survive.
        let mut merged: BTreeMap<String, String> = fs::read_to_string(&self.path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        for key in &self.changed {
            match self.values.get(key) {
                Some(value) => {
                    merged.insert(key.clone(), value.clone());
                }
                None => {
                    merged.remove(key);
                }
            }
        }
        let outcome = self.write_atomic(&merged);
        match &outcome {
            Ok(()) => {
                self.values = merged;
                self.changed.clear();
                self.dirty = false;
                self.changed_at = None;
                self.error = None;
            }
            Err(message) => self.error = Some(message.clone()),
        }
        outcome
    }

    fn write_atomic(&self, values: &BTreeMap<String, String>) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("creating {}: {error}", parent.display()))?;
        }
        let text = serde_json::to_string_pretty(values)
            .map_err(|error| format!("the prefs file: {error}"))?;
        let temp = self.path.with_extension("json.tmp");
        {
            let mut file = fs::File::create(&temp)
                .map_err(|error| format!("opening {}: {error}", temp.display()))?;
            file.write_all(text.as_bytes())
                .map_err(|error| format!("writing {}: {error}", temp.display()))?;
            file.write_all(b"\n")
                .map_err(|error| format!("writing {}: {error}", temp.display()))?;
            file.sync_all()
                .map_err(|error| format!("saving {}: {error}", temp.display()))?;
        }
        fs::rename(&temp, &self.path).map_err(|error| {
            format!(
                "moving {} to {}: {error}",
                temp.display(),
                self.path.display()
            )
        })
    }

    pub fn last_error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    // ── Typed choices ──────────────────────────────────────────────

    /// The palette's name: charcoal unless a valid one is stored. Old
    /// `dark`/`light` values are read the way the plan maps them.
    pub fn theme(&self) -> &'static str {
        theme_name(self.get(THEME_KEY))
    }

    pub fn set_theme(&mut self, name: &str) {
        self.set(THEME_KEY, theme_name(Some(name)));
    }

    /// One mode's panel choices.
    pub fn layout(&self, mode: LayoutMode) -> Stored {
        parse_layout(self.get(&layout_key(mode)))
    }

    pub fn store_layout(&mut self, mode: LayoutMode, stored: &Stored) {
        let key = layout_key(mode);
        if stored.is_empty() {
            self.remove(&key);
        } else {
            self.set(&key, write_layout(stored));
        }
    }

    pub fn side_width(&self) -> Option<f64> {
        self.get(SIDE_WIDTH_KEY)
            .and_then(|text| text.trim().parse::<f64>().ok())
            .filter(|value| value.is_finite())
    }

    pub fn set_side_width(&mut self, width: Option<f64>) {
        match width.filter(|value| value.is_finite()) {
            Some(width) => self.set(SIDE_WIDTH_KEY, width.round().to_string()),
            None => self.remove(SIDE_WIDTH_KEY),
        }
    }

    /// The thumbnail width of one grid ("albums" or "bursts").
    pub fn cell(&self, kind: &str) -> f64 {
        parse_cell(
            self.get(&format!("conrod.cell.{kind}")),
            conrod_view::layout::default_cell(kind),
        )
    }

    pub fn set_cell(&mut self, kind: &str, width: f64) {
        self.set(&format!("conrod.cell.{kind}"), width.round().to_string());
    }

    pub fn section_open(&self, mode: LayoutMode, id: &str, fallback: bool) -> bool {
        parse_section_open(self.get(&section_key(mode, id)), fallback)
    }

    pub fn set_section_open(&mut self, mode: LayoutMode, id: &str, open: bool) {
        self.set(&section_key(mode, id), if open { "1" } else { "0" });
    }

    /// Compare's pane count: one, two or four, two unless a valid one is
    /// stored (React's `parsePanes`).
    pub fn compare_panes(&self) -> i64 {
        conrod_view::compare_panes::parse_panes(self.get(COMPARE_PANES_KEY))
    }

    pub fn set_compare_panes(&mut self, count: i64) {
        self.set(COMPARE_PANES_KEY, count.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use conrod_view::layout::{LayoutMode, Panel};

    /// A file under the test's own directory, removed on drop.
    struct TempFile(PathBuf);

    impl TempFile {
        fn new(name: &str) -> TempFile {
            let dir = std::env::temp_dir().join(format!(
                "conrod-prefs-{}-{name}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("a test directory");
            TempFile(dir.join("ui-prefs.json"))
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            if let Some(parent) = self.0.parent() {
                let _ = fs::remove_dir_all(parent);
            }
        }
    }

    #[test]
    fn choices_round_trip_through_the_file() {
        let file = TempFile::new("roundtrip");
        let mut prefs = Prefs::load(&file.0);
        assert_eq!(prefs.theme(), "charcoal");
        prefs.set_theme("light");
        prefs.set_side_width(Some(272.4));
        prefs.set_cell("albums", 340.0);
        prefs.set_section_open(LayoutMode::Grid, "album", false);
        let stored = Stored {
            side_hidden: Some(true),
            insp_w: Some(321.0),
            ..Stored::default()
        };
        prefs.store_layout(LayoutMode::Grid, &stored);
        assert!(prefs.dirty());
        prefs.flush().expect("the file writes");

        let read = Prefs::load(&file.0);
        assert_eq!(read.theme(), "light");
        assert_eq!(read.side_width(), Some(272.0));
        assert_eq!(read.cell("albums"), 340.0);
        assert!(!read.section_open(LayoutMode::Grid, "album", true));
        assert_eq!(read.layout(LayoutMode::Grid), stored);
        assert!(!read.dirty(), "a fresh read has nothing to save");
        // The temporary file is gone: only the real one is left.
        assert!(!file.0.with_extension("json.tmp").exists());
    }

    #[test]
    fn a_missing_or_malformed_file_is_no_choices() {
        let file = TempFile::new("malformed");
        assert_eq!(Prefs::load(&file.0).theme(), "charcoal");
        fs::write(&file.0, "{ not json").expect("a malformed file");
        let prefs = Prefs::load(&file.0);
        assert_eq!(prefs.theme(), "charcoal");
        assert_eq!(prefs.layout(LayoutMode::Loupe), Stored::default());
        // A JSON array is not a key/value map either.
        fs::write(&file.0, "[]").expect("a wrong shape");
        assert_eq!(Prefs::load(&file.0).theme(), "charcoal");
    }

    #[test]
    fn the_theme_reads_old_names_the_way_the_plan_maps_them() {
        assert_eq!(theme_name(Some("charcoal")), "charcoal");
        assert_eq!(theme_name(Some("grey")), "grey");
        assert_eq!(theme_name(Some("light")), "light");
        assert_eq!(theme_name(Some("dark")), "charcoal");
        assert_eq!(theme_name(Some("nonsense")), "charcoal");
        assert_eq!(theme_name(None), "charcoal");
        let mut prefs = Prefs::load("/nonexistent/ui-prefs.json");
        prefs.set(THEME_KEY, "dark");
        assert_eq!(prefs.theme(), "charcoal");
        prefs.set_theme("grey");
        assert_eq!(prefs.get(THEME_KEY), Some("grey"));
    }

    #[test]
    fn the_compare_pane_count_round_trips_and_reads_only_offered_counts() {
        let file = TempFile::new("compare-panes");
        let mut prefs = Prefs::load(&file.0);
        assert_eq!(prefs.compare_panes(), 2, "two is the default");
        prefs.set_compare_panes(4);
        prefs.flush().expect("the file writes");
        assert_eq!(Prefs::load(&file.0).compare_panes(), 4);
        // Anything else stored is the default again.
        let mut prefs = Prefs::load(&file.0);
        prefs.set(COMPARE_PANES_KEY, "3");
        assert_eq!(prefs.compare_panes(), 2);
    }

    #[test]
    fn a_change_waits_out_the_debounce_before_it_is_written() {
        let file = TempFile::new("debounce");
        let mut prefs = Prefs::load(&file.0);
        prefs.set("conrod.cell.bursts", "280");
        let changed = Instant::now();
        assert!(!prefs.due(changed + DEBOUNCE / 2));
        assert!(!prefs.flush_if_due(changed + DEBOUNCE / 2));
        assert!(!file.0.exists(), "nothing written before the debounce");
        assert!(prefs.due(changed + DEBOUNCE));
        assert!(prefs.flush_if_due(changed + DEBOUNCE));
        assert!(file.0.exists());
        assert!(!prefs.dirty());
    }

    #[test]
    fn the_same_value_again_is_not_a_change() {
        let file = TempFile::new("unchanged");
        let mut prefs = Prefs::load(&file.0);
        prefs.set("conrod-theme", "grey");
        assert!(prefs.dirty());
        prefs.flush().expect("the file writes");
        prefs.set("conrod-theme", "grey");
        assert!(!prefs.dirty(), "the same value writes nothing");
        prefs.remove("conrod-theme");
        assert!(prefs.dirty());
        assert_eq!(prefs.theme(), "charcoal", "removal reads as the default");
    }

    #[test]
    fn two_handles_on_one_file_keep_each_others_keys() {
        let file = TempFile::new("two-handles");
        let mut shell = Prefs::load(&file.0);
        let mut page = Prefs::load(&file.0);
        shell.set("conrod-theme", "light");
        page.set("color_manage_previews", "false");
        // The shell writes first, then the page: neither loses the other's key.
        shell.flush().expect("the shell writes");
        page.flush().expect("the page writes");
        let read = Prefs::load(&file.0);
        assert_eq!(read.get("conrod-theme"), Some("light"));
        assert_eq!(read.get("color_manage_previews"), Some("false"));
        // A removal is a change too, and sticks.
        let mut page = Prefs::load(&file.0);
        page.remove("conrod-theme");
        page.flush().expect("the removal writes");
        assert_eq!(Prefs::load(&file.0).get("conrod-theme"), None);
        assert_eq!(
            Prefs::load(&file.0).get("color_manage_previews"),
            Some("false")
        );
    }

    #[test]
    fn a_panel_toggle_is_stored_per_mode_and_an_empty_layout_clears_the_key() {
        let file = TempFile::new("panes");
        let mut prefs = Prefs::load(&file.0);
        let resolved = conrod_view::layout::defaults_for(LayoutMode::Grid, 1920.0, 1080.0);
        let patch = conrod_view::layout::toggle_panel(LayoutMode::Grid, &resolved, Panel::Side);
        prefs.store_layout(LayoutMode::Grid, &patch);
        prefs.flush().expect("the file writes");
        assert_eq!(Prefs::load(&file.0).layout(LayoutMode::Grid), patch);
        assert_eq!(
            Prefs::load(&file.0).layout(LayoutMode::Library),
            Stored::default(),
            "one mode's choices never leak into another's"
        );
        prefs.store_layout(LayoutMode::Grid, &Stored::default());
        prefs.flush().expect("the file writes");
        assert!(Prefs::load(&file.0)
            .get(&conrod_view::layout::layout_key(LayoutMode::Grid))
            .is_none());
    }
}
