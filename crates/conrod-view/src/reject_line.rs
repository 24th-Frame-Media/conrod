//! The words about an album's reject line next to the library's: the quiet
//! note in Review, the row in the album's settings and the question asked
//! before the line moves.
use crate::i18n::{t, tn};
use serde_json::Value;

/// The engine's `reject_line` reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    pub album: i64,
    pub global: i64,
    pub differs: bool,
    /// The line the album had before its last change, when it can go back.
    pub previous: Option<i64>,
}

impl Line {
    pub fn from_reply(reply: &Value) -> Option<Line> {
        Some(Line {
            album: reply.get("albumStars")?.as_i64()?,
            global: reply.get("globalStars")?.as_i64()?,
            differs: reply.get("differs")?.as_bool()?,
            previous: reply
                .get("previousStars")
                .and_then(Value::as_i64)
                .filter(|_| {
                    reply
                        .get("previousDiffers")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                }),
        })
    }
}

/// "3 stars", "1 star", "no line" for 0.
pub fn stars(n: i64) -> String {
    if n <= 0 {
        return t("no line", None, None);
    }
    tn(
        "{n} star",
        "{n} stars",
        n as f64,
        Some(&[("n", n.to_string())]),
        None,
    )
}

fn photos(n: usize) -> String {
    tn(
        "{n} photo",
        "{n} photos",
        n as f64,
        Some(&[("n", n.to_string())]),
        None,
    )
}

/// The button that moves an album onto a line.
fn use_label(n: i64) -> String {
    t("Use {line}", Some(&[("line", stars(n))]), None)
}

/// Review's note: title, text and button.
pub fn banner(line: &Line) -> (String, String, String) {
    (
        t("This album uses another reject line", None, None),
        format!("{} {}", rejects(line.album), library_line(line.global)),
        use_label(line.global),
    )
}

/// What an album does at a line of `n` stars.
fn rejects(n: i64) -> String {
    if n <= 0 {
        return t("It rejects no photos for their stars.", None, None);
    }
    t(
        "It rejects photos under {line}.",
        Some(&[("line", stars(n))]),
        None,
    )
}

fn library_line(n: i64) -> String {
    if n <= 0 {
        return t("Settings now has no line.", None, None);
    }
    t(
        "Settings now says {line}.",
        Some(&[("line", stars(n))]),
        None,
    )
}

/// The row of the album's own settings: what it does now, and the button that
/// puts it on the line Settings has, when it is on another one.
pub fn settings_row(line: &Line) -> (String, Option<String>) {
    if line.differs {
        (
            format!(
                "{} {} {}",
                rejects(line.album),
                library_line(line.global),
                t(
                    "Photos you rated or marked yourself stay as they are.",
                    None,
                    None
                ),
            ),
            Some(use_label(line.global)),
        )
    } else {
        (
            format!(
                "{} {}",
                rejects(line.album),
                t("That is the line in Settings.", None, None)
            ),
            None,
        )
    }
}

/// The button that undoes the last change.
pub fn back_label(previous: i64) -> String {
    t(
        "Go back to {previous}",
        Some(&[("previous", stars(previous))]),
        None,
    )
}

/// The question before the line moves: title, text, button.
pub fn confirm(target: i64, changed: usize, restore: bool) -> (String, String, String) {
    let title = if restore {
        t("Go back to the old reject line?", None, None)
    } else {
        t("Use the current reject line?", None, None)
    };
    let will = if target <= 0 {
        t(
            "This album will reject no photos for their stars.",
            None,
            None,
        )
    } else {
        t(
            "This album will reject photos under {line}.",
            Some(&[("line", stars(target))]),
            None,
        )
    };
    let text = if changed == 0 {
        format!("{will} {}", t("No photo changes.", None, None))
    } else {
        format!(
            "{will} {} {}",
            t(
                "{photos} will change.",
                Some(&[("photos", photos(changed))]),
                None
            ),
            t(
                "Photos you rated or marked yourself stay as they are.",
                None,
                None
            ),
        )
    };
    let button = if restore {
        t("Go back", None, None)
    } else {
        use_label(target)
    };
    (title, text, button)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_reply_becomes_a_line_and_the_old_one_is_offered_only_when_it_differs() {
        let reply = json!({"albumStars": 2, "globalStars": 3, "differs": true,
            "previousStars": 1, "previousDiffers": true});
        let line = Line::from_reply(&reply).unwrap();
        assert_eq!((line.album, line.global, line.previous), (2, 3, Some(1)));
        let same = json!({"albumStars": 3, "globalStars": 3, "differs": false,
            "previousStars": 3, "previousDiffers": false});
        assert_eq!(Line::from_reply(&same).unwrap().previous, None);
        assert!(Line::from_reply(&json!({})).is_none());
    }

    #[test]
    fn the_words_name_both_lines_and_how_many_photos_move() {
        let line = Line {
            album: 2,
            global: 3,
            differs: true,
            previous: None,
        };
        let (title, text, button) = banner(&line);
        assert_eq!(title, "This album uses another reject line");
        assert_eq!(
            text,
            "It rejects photos under 2 stars. Settings now says 3 stars."
        );
        assert_eq!(button, "Use 3 stars");
        let (hint, button) = settings_row(&line);
        assert_eq!(button.as_deref(), Some("Use 3 stars"));
        assert!(
            hint.starts_with("It rejects photos under 2 stars."),
            "{hint}"
        );
        let (hint, button) = settings_row(&Line {
            album: 3,
            differs: false,
            ..line
        });
        assert_eq!(
            hint,
            "It rejects photos under 3 stars. That is the line in Settings."
        );
        assert_eq!(button, None);

        let (title, text, button) = confirm(3, 1, false);
        assert_eq!(title, "Use the current reject line?");
        assert!(text.contains("1 photo will change"), "{text}");
        assert_eq!(button, "Use 3 stars");
        assert!(confirm(3, 12, false).1.contains("12 photos will change"));
        assert!(confirm(3, 0, false).1.ends_with("No photo changes."));
        // No line at all is not a number of stars.
        let none = Line { global: 0, ..line };
        assert!(banner(&none).1.ends_with("Settings now has no line."));
        assert_eq!(
            confirm(0, 2, false).1.split('.').next(),
            Some("This album will reject no photos for their stars")
        );
        assert_eq!(confirm(2, 4, true).2, "Go back");
        assert_eq!(back_label(2), "Go back to 2 stars");
        assert_eq!(stars(1), "1 star");
    }
}
