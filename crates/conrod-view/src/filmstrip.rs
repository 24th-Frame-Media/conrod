//! What the bottom filmstrip shows around the current burst: the slice of
//! bursts to draw, the head line over it, and where the strip scrolls to keep a
//! thumb in view. Pure, so the numbers are tested here.
//!
//! Port of `frontend/src/lib/filmstrip.mjs`. The layout arithmetic lives in
//! [`crate::strip`]; this is the burst window and its words.

use crate::i18n::{fmt_number, t};

/// The default number of bursts kept before the current one.
pub const BEFORE: i64 = 2;
/// The default number of bursts kept after the current one.
pub const AFTER: i64 = 3;
/// The gap kept between a thumb and the view's edge when revealing it.
pub const MARGIN: f64 = 8.0;

/// The slice of bursts to draw, half-open: `from..to`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BurstWindow {
    pub from: usize,
    pub to: usize,
}

/// The slice of bursts to draw: from `before` bursts back to `after` ahead,
/// kept inside the list.
pub fn burst_window(count: i64, index: i64, before: i64, after: i64) -> BurstWindow {
    if count <= 0 {
        return BurstWindow { from: 0, to: 0 };
    }
    let at = (count - 1).min(index.max(0));
    BurstWindow {
        from: (at - before).max(0) as usize,
        to: ((at + after + 1).min(count)) as usize,
    }
}

/// "Burst 1 · 5 frames · 1 keeper": the head line over the current burst.
pub fn burst_head(burst: i64, frames: i64, keepers: i64) -> String {
    let n = if frames == 1 {
        t("1 frame", None, None)
    } else {
        t(
            "{n} frames",
            Some(&[("n", fmt_number(frames as f64))]),
            None,
        )
    };
    let k = if keepers == 0 {
        t("No keeper", None, None)
    } else if keepers == 1 {
        t("{n} keeper", Some(&[("n", keepers.to_string())]), None)
    } else {
        t("{n} keepers", Some(&[("n", keepers.to_string())]), None)
    };
    let head = if frames > 1 { format!("{n} · {k}") } else { n };
    t(
        "Burst {burst} · {frames}",
        Some(&[("burst", fmt_number(burst as f64)), ("frames", head)]),
        None,
    )
}

/// "31 frames · 2 keepers": the head over a strip that spans the album rather
/// than one burst. The review loupe walks every visible frame, so its strip
/// must not claim to be a single burst.
pub fn album_head(frames: i64, keepers: i64) -> String {
    let n = if frames == 1 {
        t("1 frame", None, None)
    } else {
        t(
            "{n} frames",
            Some(&[("n", fmt_number(frames as f64))]),
            None,
        )
    };
    let k = if keepers == 0 {
        t("No keeper", None, None)
    } else if keepers == 1 {
        t("{n} keeper", Some(&[("n", keepers.to_string())]), None)
    } else {
        t("{n} keepers", Some(&[("n", keepers.to_string())]), None)
    };
    format!("{n} · {k}")
}

/// "Frame 3 of 24": where the stage is in the strip.
pub fn position_label(index: i64, total: i64) -> String {
    t(
        "Frame {index} of {total}",
        Some(&[
            ("index", fmt_number((index + 1) as f64)),
            ("total", fmt_number(total as f64)),
        ]),
        None,
    )
}

/// "Frame 3 of 24 · burst 2 of 5": the same line when the strip is one burst.
pub fn burst_position_label(index: i64, total: i64, burst: i64, bursts: i64) -> String {
    t(
        "Frame {index} of {total} · burst {burst} of {bursts}",
        Some(&[
            ("index", fmt_number((index + 1) as f64)),
            ("total", fmt_number(total as f64)),
            ("burst", fmt_number(burst as f64)),
            ("bursts", fmt_number(bursts as f64)),
        ]),
        None,
    )
}

/// Where the filmstrip scrolls to keep a thumb in view: none when it is already
/// fully showing.
pub fn scroll_to_show(
    left: f64,
    width: f64,
    view_left: f64,
    view_width: f64,
    margin: f64,
) -> Option<f64> {
    if left < view_left {
        return Some((left - margin).max(0.0));
    }
    if left + width > view_left + view_width {
        return Some(left + width - view_width + margin);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strip_shows_the_current_burst_with_two_before_and_three_after_kept_inside_the_album() {
        assert_eq!(
            burst_window(13, 5, BEFORE, AFTER),
            BurstWindow { from: 3, to: 9 }
        );
        assert_eq!(
            burst_window(13, 0, BEFORE, AFTER),
            BurstWindow { from: 0, to: 4 }
        );
        assert_eq!(
            burst_window(13, 12, BEFORE, AFTER),
            BurstWindow { from: 10, to: 13 }
        );
        assert_eq!(
            burst_window(2, 9, BEFORE, AFTER),
            BurstWindow { from: 0, to: 2 }
        );
        assert_eq!(
            burst_window(0, 0, BEFORE, AFTER),
            BurstWindow { from: 0, to: 0 }
        );
    }

    #[test]
    fn the_head_line_counts_frames_and_keepers() {
        assert_eq!(burst_head(1, 5, 1), "Burst 1 · 5 frames · 1 keeper");
        assert_eq!(burst_head(2, 4, 0), "Burst 2 · 4 frames · No keeper");
        assert_eq!(burst_head(3, 3, 2), "Burst 3 · 3 frames · 2 keepers");
        assert_eq!(burst_head(4, 1, 1), "Burst 4 · 1 frame");
    }

    #[test]
    fn the_album_head_counts_frames_without_claiming_a_burst() {
        assert_eq!(album_head(31, 2), "31 frames · 2 keepers");
        assert_eq!(album_head(4, 1), "4 frames · 1 keeper");
        assert_eq!(album_head(3, 0), "3 frames · No keeper");
        assert_eq!(album_head(1, 1), "1 frame · 1 keeper");
    }

    #[test]
    fn the_position_line_reads_one_based_and_adds_the_burst_when_known() {
        assert_eq!(position_label(0, 24), "Frame 1 of 24");
        assert_eq!(position_label(23, 24), "Frame 24 of 24");
        assert_eq!(
            burst_position_label(0, 12, 1, 1),
            "Frame 1 of 12 · burst 1 of 1"
        );
        assert_eq!(
            burst_position_label(7, 12, 2, 5),
            "Frame 8 of 12 · burst 2 of 5"
        );
    }

    #[test]
    fn the_strip_scrolls_only_when_the_thumb_is_cut_off() {
        assert_eq!(scroll_to_show(100.0, 80.0, 0.0, 500.0, MARGIN), None);
        assert_eq!(scroll_to_show(20.0, 80.0, 50.0, 500.0, MARGIN), Some(12.0));
        assert_eq!(scroll_to_show(480.0, 80.0, 0.0, 500.0, MARGIN), Some(68.0));
    }
}
