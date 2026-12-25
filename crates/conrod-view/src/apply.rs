//! When Conrod writes an album's files.

use crate::i18n::t;

/// `automatic` is the album's setting to write them after every scan.
pub fn files_line(automatic: bool) -> String {
    if automatic {
        t(
            "The files are written after each scan. An export brings them up to date.",
            None,
            None,
        )
    } else {
        t("The files are only written when you export.", None, None)
    }
}
