//! Which subjects identification reads: the suggested keeper of each burst, or
//! everything. `album_tally` counts them.
//!
//! Port of `frontend/src/lib/identify.mjs`.

use crate::i18n::t;
use crate::review::subject_excluded;
use crate::types::{ReviewDetection, ReviewFrame};

pub const IDENTIFY_SCOPES: [&str; 2] = ["keepers", "everything"];
pub const DEFAULT_IDENTIFY_SCOPE: &str = "keepers";

/// One choice in the scope pickers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdentifyScopeOption {
    pub id: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
}

/// The two choices, in the order the pickers list them: the same words in the
/// shoot settings, the import sheet and the toolbar.
pub const IDENTIFY_SCOPE_OPTIONS: [IdentifyScopeOption; 2] = [
    IdentifyScopeOption {
        id: "keepers",
        label: "Keepers (suggested)",
        hint: "The keeper you picked, or the suggested keeper of each burst.",
    },
    IdentifyScopeOption {
        id: "everything",
        label: "Everything",
        hint: "Every subject, including photos you have not kept.",
    },
];

/// Whatever was stored (or nothing) becomes a scope the rest of the UI can
/// switch on.
pub fn identify_scope_of(value: Option<&str>) -> &'static str {
    match value {
        Some("keepers") => "keepers",
        Some("everything") => "everything",
        _ => DEFAULT_IDENTIFY_SCOPE,
    }
}

/// The picker's words for a scope; an unknown value reads as the default.
pub fn identify_scope_label(value: Option<&str>) -> String {
    let scope = identify_scope_of(value);
    let label = IDENTIFY_SCOPE_OPTIONS
        .iter()
        .find(|option| option.id == scope)
        .map(|option| option.label)
        .unwrap_or(IDENTIFY_SCOPE_OPTIONS[0].label);
    t(label, None, None)
}

fn is_vehicle(detection: &ReviewDetection) -> bool {
    detection.region_type.as_deref().unwrap_or("vehicle") == "vehicle"
}

/// Whether Identify has read this subject.
pub fn is_read(detection: &ReviewDetection) -> bool {
    detection.read_at.is_some()
}

fn is_bystander(detection: &ReviewDetection) -> bool {
    detection.bystander.unwrap_or(0) != 0
}

/// A subject the everything scope could still read: an unread vehicle that is
/// no bystander, automatic culls and manual rejects included. The engine
/// filters the final rows; this is only for the label's count.
pub fn is_unread(detection: &ReviewDetection) -> bool {
    detection.reviewed == 0
        && !is_read(detection)
        && !is_bystander(detection)
        && is_vehicle(detection)
}

/// One the keepers scope could still read on `frame`, a keeper: rows the cull
/// excluded (rejected, bystander, an automatic cull nobody starred) are skipped
/// like the engine's query.
pub fn is_unread_on_keeper(frame: &ReviewFrame, detection: &ReviewDetection) -> bool {
    is_unread(detection) && !subject_excluded(frame, detection)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_scope_is_keepers_and_an_unknown_value_falls_back_to_it() {
        assert_eq!(DEFAULT_IDENTIFY_SCOPE, "keepers");
        assert_eq!(IDENTIFY_SCOPES, ["keepers", "everything"]);
        assert_eq!(identify_scope_of(Some("keepers")), "keepers");
        assert_eq!(identify_scope_of(Some("everything")), "everything");
        assert_eq!(identify_scope_of(None), "keepers");
        assert_eq!(identify_scope_of(Some("")), "keepers");
        assert_eq!(identify_scope_of(Some("picked")), "keepers");
        assert_eq!(
            identify_scope_of(Some("Everything")),
            "keepers",
            "the stored word is lower case"
        );
    }

    #[test]
    fn the_two_scopes_are_the_same_two_choices_with_their_hint() {
        assert_eq!(
            IDENTIFY_SCOPE_OPTIONS
                .iter()
                .map(|option| option.id)
                .collect::<Vec<_>>(),
            ["keepers", "everything"]
        );
        assert_eq!(
            IDENTIFY_SCOPE_OPTIONS
                .iter()
                .map(|option| option.label)
                .collect::<Vec<_>>(),
            ["Keepers (suggested)", "Everything"]
        );
        assert_eq!(
            IDENTIFY_SCOPE_OPTIONS[0].hint,
            "The keeper you picked, or the suggested keeper of each burst."
        );
        assert_eq!(
            IDENTIFY_SCOPE_OPTIONS[1].hint,
            "Every subject, including photos you have not kept."
        );
        assert_eq!(identify_scope_label(Some("everything")), "Everything");
        assert_eq!(
            identify_scope_label(Some("nonsense")),
            "Keepers (suggested)"
        );
    }
}
