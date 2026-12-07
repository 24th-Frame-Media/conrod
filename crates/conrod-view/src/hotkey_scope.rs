//! Who owns a key press: the window's shortcuts or the control that has focus.
//!
//! Port of `frontend/src/lib/hotkeyScope.mjs`. The React tree asked the DOM's
//! `closest`; the Slint host answers the same three questions from the focused
//! node by implementing [`Target`].

/// Controls that press themselves on Enter and Space.
pub const PRESSABLE: &str = "button, a[href], summary, [role=\"button\"], [role=\"tab\"], [role=\"switch\"], [role=\"menuitem\"], [role=\"checkbox\"], [role=\"radio\"]";
/// Controls that take typing or letters for themselves.
pub const TYPING: &str = "input, textarea, select, [contenteditable=\"\"], [contenteditable=\"true\"], [contenteditable=\"plaintext-only\"]";
/// Chrome around the grid whose buttons must keep Enter and Space: the toolbar,
/// dialogs, the Inspector and the viewer side panel, zoom tools and the stage
/// pills. A button inside the photo grid itself is not chrome: Enter there still
/// opens the burst.
pub const CHROME: &str =
    ".toolbar, dialog, .sidebar, .inspector, .frame-side, .zoom-tools, .stage-pill-btn, .facets";

/// A node that can say whether it, or a node above it, matches a CSS selector.
pub trait Target {
    fn closest(&self, selector: &str) -> bool;
}

impl<T: Target + ?Sized> Target for &T {
    fn closest(&self, selector: &str) -> bool {
        (**self).closest(selector)
    }
}

fn closest(target: Option<&dyn Target>, selector: &str) -> bool {
    target.is_some_and(|target| target.closest(selector))
}

/// True while the target is somewhere a letter or a digit is being typed: the
/// only place navigation keys must stay out.
pub fn is_editable_target(target: Option<&dyn Target>) -> bool {
    closest(target, TYPING)
}

/// Enter and Space belong to a focused button in the toolbar, a dialog, the
/// Inspector, the viewer panel or the zoom tools.
pub fn owns_activation_keys(target: Option<&dyn Target>) -> bool {
    closest(target, CHROME) && closest(target, PRESSABLE)
}

/// Whether Viewer / Compare should leave this key to the focused control.
/// Typing fields and selects keep every key. A pressable control (button, link,
/// summary, switch) keeps Space and Enter so they press it instead of zooming.
pub fn zoom_key_ignored(target: Option<&dyn Target>, key: &str) -> bool {
    if closest(target, TYPING) {
        return true;
    }
    (key == " " || key == "Enter") && closest(target, PRESSABLE)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A focused node that matches the selectors it was built with, like the
    /// element `closest` would walk up to.
    struct Element<'a>(&'a [&'a str]);

    impl Target for Element<'_> {
        fn closest(&self, selector: &str) -> bool {
            selector
                .split(", ")
                .any(|part| self.0.iter().any(|mine| *mine == part))
        }
    }

    fn el<'a>(selectors: &'a [&'a str]) -> Element<'a> {
        Element(selectors)
    }

    #[test]
    fn enter_and_space_press_a_focused_inspector_zoom_tool_or_toolbar_button() {
        assert!(owns_activation_keys(Some(&el(&[".inspector", "button"]))));
        assert!(owns_activation_keys(Some(&el(&[
            ".stage-pill-btn",
            "button"
        ]))));
        assert!(owns_activation_keys(Some(&el(&[".toolbar", "button"]))));
        assert!(
            !owns_activation_keys(Some(&el(&["button"]))),
            "a button in the photo grid keeps Enter for opening the burst"
        );
        assert!(!owns_activation_keys(None));
    }

    #[test]
    fn navigation_keys_stop_only_in_a_typing_field_never_on_a_chrome_button() {
        assert!(is_editable_target(Some(&el(&["input"]))));
        assert!(is_editable_target(Some(&el(&["textarea"]))));
        assert!(is_editable_target(Some(&el(&["select"]))));
        assert!(is_editable_target(Some(&el(&[
            "[contenteditable=\"true\"]"
        ]))));
        assert!(
            !is_editable_target(Some(&el(&[".toolbar", "button"]))),
            "Shift+Tab goes back a burst from a toolbar button"
        );
        assert!(!is_editable_target(Some(&el(&[".sidebar", "button"]))));
        assert!(!is_editable_target(Some(&el(&[".inspector", "button"]))));
        assert!(!is_editable_target(Some(&el(&[".card"]))));
        assert!(!is_editable_target(None));
    }

    #[test]
    fn viewer_and_compare_leave_space_to_a_focused_button_and_every_key_to_a_select() {
        let select = el(&["select"]);
        let button = el(&["button"]);
        let nothing = el(&[]);
        assert!(zoom_key_ignored(Some(&select), "l"));
        assert!(zoom_key_ignored(Some(&select), " "));
        assert!(
            zoom_key_ignored(Some(&button), " "),
            "Space presses the button"
        );
        assert!(zoom_key_ignored(Some(&button), "Enter"));
        assert!(
            !zoom_key_ignored(Some(&button), "l"),
            "a letter still toggles labels"
        );
        assert!(
            !zoom_key_ignored(Some(&nothing), " "),
            "Space zooms when nothing owns it"
        );
        assert!(zoom_key_ignored(Some(&el(&["textarea"])), "z"));
    }
}
