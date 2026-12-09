//! Opening a folder or a link with the desktop's own program.
//!
//! React called Tauri's `openPath` / `openUrl` (`@tauri-apps/plugin-opener`);
//! the Slint window has no Tauri, so this is the same behaviour through the
//! `opener` crate (a dependency of this crate already). One place to change
//! when the OS-integration lane (L60) takes file and URL opening over.

/// Open `path` in the desktop's file manager (or whatever opens that folder).
/// A failure is the caller's to show; opening a folder is a convenience, so
/// most callers ignore it.
pub fn open_path(path: &str) -> Result<(), String> {
    opener::open(path).map_err(|error| error.to_string())
}

/// Open `url` in the default browser.
pub fn open_url(url: &str) -> Result<(), String> {
    opener::open_browser(url).map_err(|error| error.to_string())
}
