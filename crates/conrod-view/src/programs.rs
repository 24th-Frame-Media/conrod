//! The photo programs beside Conrod (`programs`). The window speaks only of
//! those this computer has, and of one the photographer said they use.

use serde::Deserialize;

use crate::i18n::t;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Programs {
    pub lightroom: Lightroom,
    pub greycard: Greycard,
    pub darktable: Darktable,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Darktable {
    pub found: bool,
    pub ui_found: bool,
    pub cli_found: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Lightroom {
    /// It is on this computer.
    pub found: bool,
    /// The setting for one that is on another.
    pub asked: bool,
    /// This system has a place for Conrod's plug-in.
    pub plugin: bool,
}

impl Lightroom {
    pub fn used(&self) -> bool {
        self.found || self.asked
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Greycard {
    /// Its command, which keeps its library up to date.
    pub cli_found: bool,
    pub cli_version: String,
    /// Its window, which opens photos.
    pub ui_found: bool,
}

impl Greycard {
    pub fn found(&self) -> bool {
        self.cli_found || self.ui_found
    }

    /// What of it is here.
    pub fn line(&self) -> String {
        let said = self.cli_version.trim();
        let version = said.strip_prefix("greycard ").unwrap_or(said).trim();
        let installed = if version.is_empty() {
            t("Greycard is installed.", None, None)
        } else {
            t(
                "Greycard {version} is installed.",
                Some(&[("version", version.to_string())]),
                None,
            )
        };
        let missing = match (self.cli_found, self.ui_found) {
            (true, true) => return installed,
            (true, false) => t(
                "Its window (greycard-ui) was not found, so photos cannot open in it.",
                None,
                None,
            ),
            (false, true) => t(
                "Its command (greycard) was not found, so its library cannot be kept up to date.",
                None,
                None,
            ),
            (false, false) => {
                return t(
                    "Not installed. It is a free raw editor for Linux, macOS and Windows.",
                    None,
                    None,
                )
            }
        };
        format!("{installed} {missing}")
    }
}

/// Where Greycard comes from.
pub const GREYCARD_SITE: &str = "https://greycard.org";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::__reset_for_tests;
    use serde_json::json;

    #[test]
    fn lightroom_counts_where_it_is_found_or_said_to_be_used() {
        let of = |found: bool, asked: bool| {
            let said = json!({ "lightroom": { "found": found, "asked": asked, "plugin": false } });
            serde_json::from_value::<Programs>(said)
                .unwrap()
                .lightroom
                .used()
        };
        assert!(!of(false, false));
        assert!(of(true, false));
        assert!(of(false, true));
        assert!(
            !Programs::default().lightroom.used(),
            "nobody has looked yet"
        );
    }

    #[test]
    fn greycards_line_says_what_is_missing_of_it() {
        __reset_for_tests();
        let of = |cli_found: bool, version: &str, ui_found: bool| {
            Greycard {
                cli_found,
                cli_version: version.into(),
                ui_found,
            }
            .line()
        };
        assert_eq!(
            of(true, "greycard 0.13.1\n", true),
            "Greycard 0.13.1 is installed."
        );
        assert_eq!(of(true, "", true), "Greycard is installed.");
        assert!(of(true, "greycard 0.13.1", false).contains("photos cannot open in it"));
        assert!(of(false, "", true).contains("cannot be kept up to date"));
        assert!(of(false, "", false).starts_with("Not installed."));
    }
}
