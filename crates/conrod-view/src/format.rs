//! Small words for the chrome: times left, counts, dates and album states.
//!
//! Port of `frontend/src/lib/format.ts`. Every function is pure and returns the
//! exact string the React app showed, including the plural and ordinal
//! edge cases.

use crate::i18n::{fmt_date, fmt_number, t};
use crate::types::Job;

/// "~12s left", "~4 min left", "~1.5 h left"; empty with no estimate.
pub fn eta_text(seconds: Option<f64>) -> String {
    let Some(seconds) = seconds else {
        return String::new();
    };
    if seconds < 90.0 {
        t(
            "~{seconds}s left",
            Some(&[("seconds", fmt_number(seconds.ceil()))]),
            None,
        )
    } else if seconds < 5400.0 {
        t(
            "~{minutes} min left",
            Some(&[("minutes", fmt_number((seconds / 60.0).ceil()))]),
            None,
        )
    } else {
        t(
            "~{hours} h left",
            Some(&[("hours", format!("{:.1}", seconds / 3600.0))]),
            None,
        )
    }
}

/// `done_errors` reads as "done errors".
pub fn words(key: &str) -> String {
    key.replace('_', " ")
}

/// A whole percent, clamped to 0..100; zero for an empty whole.
pub fn pct(done: i64, total: i64) -> i64 {
    if total > 0 {
        ((done as f64 * 100.0) / total as f64).round().min(100.0) as i64
    } else {
        0
    }
}

/// "8 Oct 2025" from epoch seconds, in UTC: EXIF time is a wall clock.
pub fn short_date(unix: f64) -> String {
    fmt_date(unix * 1000.0)
}

/// "{count} {noun}", with the noun picked by English one/many.
pub fn plural(n: i64, one: &str, many: &str) -> String {
    t(
        "{count} {noun}",
        Some(&[
            ("count", fmt_number(n as f64)),
            (
                "noun",
                crate::i18n::t(if n == 1 { one } else { many }, None, None),
            ),
        ]),
        None,
    )
}

/// ` · 3 copies hidden` for an album whose byte-identical copies are collapsed.
pub fn hidden_copies(copies: Option<i64>) -> String {
    match copies {
        Some(copies) if copies != 0 => t(
            " · {copies} hidden",
            Some(&[("copies", plural(copies, "copy", "copies"))]),
            None,
        ),
        _ => String::new(),
    }
}

/// The one-line state of an album, in the words the home screen uses.
pub fn job_state(job: &Job) -> String {
    match job.status.as_str() {
        "done" => t("Ready to review", None, None),
        "done_errors" => t(
            "Ready to review · {photos} could not be read",
            Some(&[("photos", plural(job.errors.unwrap_or(0), "photo", "photos"))]),
            None,
        ),
        "indexed" => t("Indexed · ready to cull", None, None),
        "scanning" => t(
            "Scanning {percent}%",
            Some(&[("percent", pct(job.done, job.total).to_string())]),
            None,
        ),
        // Waiting its turn, or left waiting by a restart: the scan starts by hand.
        "queued" => t("Not started", None, None),
        "stopped" | "incomplete" => t(
            "Stopped at {percent}%",
            Some(&[("percent", pct(job.done, job.total).to_string())]),
            None,
        ),
        _ if job.done < job.total => t(
            "In progress {percent}%",
            Some(&[("percent", pct(job.done, job.total).to_string())]),
            None,
        ),
        _ => job.status.clone(),
    }
}

/// "Queued · 2nd in line" for an album at `position` in the waiting list.
pub fn queue_label(position: i64) -> String {
    let n = position + 1;
    let suffix = if (11..=13).contains(&(n % 100)) {
        "th"
    } else {
        match n % 10 {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        }
    };
    t(
        "Queued · {position} in line",
        Some(&[("position", format!("{n}{suffix}"))]),
        None,
    )
}

/// A stable, muted cover tint per album so the wall of cards is not one grey.
pub fn cover_tint(id: i64) -> String {
    let first = (id * 47).rem_euclid(360);
    let second = (id * 47 + 40).rem_euclid(360);
    format!("linear-gradient(135deg, hsl({first} 32% 15%), hsl({second} 38% 21%))")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::__reset_for_tests;

    #[test]
    fn hidden_copies_says_nothing_when_an_album_hides_no_copies() {
        __reset_for_tests();
        assert_eq!(hidden_copies(None), "");
        assert_eq!(hidden_copies(Some(0)), "");
    }

    #[test]
    fn hidden_copies_counts_the_hidden_copies_in_the_album_line_singular_for_one() {
        __reset_for_tests();
        assert_eq!(hidden_copies(Some(1)), " · 1 copy hidden");
        assert_eq!(hidden_copies(Some(2437)), " · 2,437 copies hidden");
    }

    #[test]
    fn the_queue_label_counts_from_one_and_says_the_ordinal_the_way_a_line_is_read() {
        __reset_for_tests();
        assert_eq!(queue_label(0), "Queued · 1st in line");
        assert_eq!(queue_label(1), "Queued · 2nd in line");
        assert_eq!(queue_label(2), "Queued · 3rd in line");
        assert_eq!(queue_label(3), "Queued · 4th in line");
        assert_eq!(queue_label(20), "Queued · 21st in line");
    }

    #[test]
    fn the_queue_label_keeps_the_teen_endings_which_are_all_th() {
        __reset_for_tests();
        assert_eq!(queue_label(10), "Queued · 11th in line");
        assert_eq!(queue_label(11), "Queued · 12th in line");
        assert_eq!(queue_label(12), "Queued · 13th in line");
        assert_eq!(queue_label(110), "Queued · 111th in line");
    }

    #[test]
    fn a_queued_album_that_a_restart_left_waiting_says_it_has_not_started() {
        __reset_for_tests();
        let job = Job {
            id: 1,
            label: "Bathurst".to_string(),
            root: "D:\\Photos".to_string(),
            status: "queued".to_string(),
            total: 40,
            ..Job::default()
        };
        assert_eq!(job_state(&job), "Not started");
        assert_eq!(
            job_state(&Job {
                status: "stopped".to_string(),
                ..job
            }),
            "Stopped at 0%"
        );
    }
}
