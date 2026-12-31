//! The one theme switch: `conrod-theme`, remembered per machine.
//!
//! Port of `frontend/src/lib/theme.mjs`. The browser writes a `data-theme`
//! attribute and `color-scheme`; the Slint host sets its own theme tokens and
//! persists the value it is handed, so this module keeps only the rule for
//! reading a stored value.

/// The key the chosen theme is remembered under.
pub const THEME_KEY: &str = "conrod-theme";
