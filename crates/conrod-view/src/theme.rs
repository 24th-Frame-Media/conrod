//! The one theme switch: `conrod-theme`, remembered per machine.
//!
//! Port of `frontend/src/lib/theme.mjs`. The browser writes a `data-theme`
//! attribute and `color-scheme`; the Slint host sets its own theme tokens and
//! persists the value it is handed, so this module keeps only the rule for
//! reading a stored value.

/// The key the chosen theme is remembered under.
pub const THEME_KEY: &str = "conrod-theme";

/// Any stored value is either `light` or `dark`; anything else reads as `dark`.
pub fn as_theme(value: Option<&str>) -> &'static str {
    if value == Some("light") {
        "light"
    } else {
        "dark"
    }
}

/// The saved theme, or the value already in `current` (the host's own seed).
/// A store that cannot be read reads as the seed.
pub fn stored_theme(saved: Option<&str>, current: Option<&str>) -> &'static str {
    match saved.filter(|value| !value.is_empty()) {
        Some(saved) => as_theme(Some(saved)),
        None => as_theme(current),
    }
}

/// The theme a value applies as, the one thing `applyTheme` hands on.
pub fn applied_theme(value: Option<&str>) -> &'static str {
    as_theme(value)
}
