//! What Conrod applies to an album without being asked, in Review's words.
//!
//! Port of `frontend/src/lib/apply.mjs`.

use crate::i18n::t;

/// The album state the note is written from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplyLineInput {
    pub auto_apply: Option<bool>,
    pub status: Option<String>,
    /// The "Colour for suggested picks" setting; "None" means no colour.
    pub pick_label: Option<String>,
}

fn colour(label: Option<&str>) -> Option<&str> {
    let name = label.map(str::trim).unwrap_or_default();
    if name.is_empty() || name.eq_ignore_ascii_case("none") {
        None
    } else {
        Some(name)
    }
}

/// "Stars and Blue picks are applied when the scan finishes." and its siblings.
pub fn apply_line(input: &ApplyLineInput) -> String {
    if input.auto_apply == Some(false) {
        return t("Stars and picks are not applied automatically", None, None);
    }
    let what = match colour(input.pick_label.as_deref()) {
        Some(colour) => t(
            "Stars and {colour} picks",
            Some(&[("colour", colour.to_string())]),
            None,
        ),
        None => t("Stars", None, None),
    };
    match input.status.as_deref() {
        Some("done") => t("{what} applied to the files", Some(&[("what", what)]), None),
        Some("done_errors") => t(
            "{what} are applied when the frames that failed are read",
            Some(&[("what", what)]),
            None,
        ),
        _ => t(
            "{what} are applied when the scan finishes",
            Some(&[("what", what)]),
            None,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::__reset_for_tests;

    #[test]
    fn the_review_note_says_what_arrives_at_album_finish_and_names_the_pick_colour() {
        __reset_for_tests();
        assert_eq!(
            apply_line(&ApplyLineInput {
                auto_apply: Some(true),
                status: Some("scanning".to_string()),
                pick_label: Some("Blue".to_string()),
            }),
            "Stars and Blue picks are applied when the scan finishes"
        );
        assert_eq!(
            apply_line(&ApplyLineInput {
                auto_apply: Some(true),
                status: Some("done".to_string()),
                pick_label: Some("Blue".to_string()),
            }),
            "Stars and Blue picks applied to the files"
        );
        assert_eq!(
            apply_line(&ApplyLineInput {
                auto_apply: Some(true),
                status: Some("done_errors".to_string()),
                pick_label: Some("Purple".to_string()),
            }),
            "Stars and Purple picks are applied when the frames that failed are read"
        );
        assert_eq!(
            apply_line(&ApplyLineInput {
                auto_apply: Some(true),
                status: Some("scanning".to_string()),
                pick_label: Some("None".to_string()),
            }),
            "Stars are applied when the scan finishes"
        );
        assert_eq!(
            apply_line(&ApplyLineInput {
                auto_apply: Some(true),
                status: Some("done".to_string()),
                pick_label: None,
            }),
            "Stars applied to the files"
        );
    }

    #[test]
    fn turning_the_switch_off_says_so_instead_of_promising_an_apply() {
        __reset_for_tests();
        assert_eq!(
            apply_line(&ApplyLineInput {
                auto_apply: Some(false),
                status: Some("done".to_string()),
                pick_label: Some("Blue".to_string()),
            }),
            "Stars and picks are not applied automatically"
        );
    }
}
