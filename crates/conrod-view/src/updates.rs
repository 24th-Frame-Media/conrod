//! Which app-update UI Settings shows. A normal build asks the signed updater;
//! a Flatpak is updated by Flatpak itself, so the app only explains that. Pure,
//! so the choice is tested without a window.
//!
//! Port of `frontend/src/lib/updates.mjs`.

/// The update UI Settings shows.
pub const FLATPAK: &str = "flatpak";
/// The in-app updater's UI.
pub const STANDARD: &str = "standard";

/// The bootstrap's `install_kind` -> the update UI to show: `flatpak`
/// explains Flatpak's own update path, anything else (including an old engine
/// with no field) keeps the in-app updater.
pub fn updates_view(install_kind: Option<&str>) -> &'static str {
    if install_kind == Some(FLATPAK) {
        FLATPAK
    } else {
        STANDARD
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flatpak_is_updated_by_flatpak_not_the_in_app_updater() {
        assert_eq!(updates_view(Some("flatpak")), "flatpak");
    }

    #[test]
    fn a_standard_build_keeps_the_in_app_updater() {
        assert_eq!(updates_view(Some("standard")), "standard");
        assert_eq!(updates_view(None), "standard");
    }
}
