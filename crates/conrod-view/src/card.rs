//! What a Review card says about its frame or burst: the state pill, the
//! frame dots, the second line under the subject and the room each part needs.
//!
//! A card is its picture with a shade at the foot. Over the picture: the top
//! left pill (a burst's count and one dot a frame, then one state pill), and at
//! the foot the subject, a quiet line, and the stars. The arithmetic is here so
//! it is tested without a window; `conrod-ui` only turns it into pixels.

use crate::i18n::{t, utc_parts};

/// The most dots a card draws; the rest of a longer burst is "+N".
pub const DOT_WINDOW: usize = 7;

/// A card at least this wide (logical pixels) has its second line.
pub const LINE_TWO_MIN: f32 = 170.0;

/// A card at least this wide has its stars; narrower, the dots stay and the
/// pill shrinks.
pub const STARS_MIN: f32 = 130.0;

/// One frame's dot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dot {
    /// Grey: neither a keeper nor the pick.
    Rest,
    /// Amber: the suggested pick, which is not a keeper yet.
    Pick,
    /// Green: a keeper, by hand or confirmed.
    Keeper,
    /// A hollow soft-red ring: set aside, drawn only when the burst has no
    /// keeper.
    Rejected,
}

impl Dot {
    /// The number the card's drawing switches on.
    pub fn id(self) -> i32 {
        match self {
            Dot::Rest => 0,
            Dot::Pick => 1,
            Dot::Keeper => 2,
            Dot::Rejected => 3,
        }
    }
}

/// What a burst's frame is, to its dot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DotFrame {
    /// A keeper by hand or one the photographer accepted.
    pub keeper: bool,
    /// The engine's pick that has not been accepted.
    pub pick: bool,
}

/// The dots a card draws, and how many frames are past them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dots {
    pub dots: Vec<Dot>,
    pub more: usize,
}

/// One dot a frame, in burst order. A burst with no keeper draws every dot as
/// a hollow ring. A burst longer than [`DOT_WINDOW`] shows that many, windowed
/// to hold as many keepers and picks as fit, around the pick (else the first
/// keeper); the frames past them are `more`.
pub fn dots(frames: &[DotFrame], no_keeper: bool) -> Dots {
    let all: Vec<Dot> = frames
        .iter()
        .map(|frame| {
            if no_keeper {
                Dot::Rejected
            } else if frame.keeper {
                Dot::Keeper
            } else if frame.pick {
                Dot::Pick
            } else {
                Dot::Rest
            }
        })
        .collect();
    if all.len() <= DOT_WINDOW {
        return Dots { dots: all, more: 0 };
    }
    let key = |at: usize| matches!(all[at], Dot::Keeper | Dot::Pick);
    let last_start = all.len() - DOT_WINDOW;
    // The frame the window centres on: the pick, else the first keeper.
    let centre = all
        .iter()
        .position(|dot| *dot == Dot::Pick)
        .or_else(|| all.iter().position(|dot| *dot == Dot::Keeper));
    let mut best = 0;
    let mut best_count = 0;
    let mut best_off = usize::MAX;
    for start in 0..=last_start {
        let count = (start..start + DOT_WINDOW).filter(|at| key(*at)).count();
        let off = centre.map_or(0, |at| (start + DOT_WINDOW / 2).abs_diff(at));
        if count > best_count || (count == best_count && off < best_off) {
            best = start;
            best_count = count;
            best_off = off;
        }
    }
    Dots {
        dots: all[best..best + DOT_WINDOW].to_vec(),
        more: all.len() - DOT_WINDOW,
    }
}

/// The one state a card shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Nothing decided: no pill.
    None,
    /// The engine's suggested pick.
    Pick,
    /// A keeper.
    Keeper,
    /// A burst with no keeper at all.
    NoKeeper,
    /// A frame set aside.
    Rejected,
}

impl State {
    /// The id the card's drawing switches on.
    pub fn id(self) -> &'static str {
        match self {
            State::None => "",
            State::Pick => "pick",
            State::Keeper => "keeper",
            State::NoKeeper => "no-keeper",
            State::Rejected => "rejected",
        }
    }
}

/// A burst's state: no keeper beats a keeper, which beats a pick; a burst with
/// none of them is undecided.
pub fn burst_state(frames: &[DotFrame], no_keeper: bool) -> State {
    if no_keeper {
        State::NoKeeper
    } else if frames.iter().any(|frame| frame.keeper) {
        State::Keeper
    } else if frames.iter().any(|frame| frame.pick) {
        State::Pick
    } else {
        State::None
    }
}

/// A lone frame's state: rejected beats a keeper, which beats a pick.
pub fn frame_state(rejected: bool, keeper: bool, pick: bool) -> State {
    if rejected {
        State::Rejected
    } else if keeper {
        State::Keeper
    } else if pick {
        State::Pick
    } else {
        State::None
    }
}

/// The pill's words for a state; a reason follows a rejection ("Rejected ·
/// soft").
pub fn state_text(state: State, reason: &str) -> String {
    match state {
        State::None => String::new(),
        State::Pick => t("Pick", None, None),
        State::Keeper => t("Keeper", None, None),
        State::NoKeeper => t("No keeper", None, None),
        State::Rejected if reason.is_empty() => t("Rejected", None, None),
        State::Rejected => t(
            "Rejected · {reason}",
            Some(&[("reason", reason.to_string())]),
            None,
        ),
    }
}

/// An engine cull reason in a few words for a pill: a blur or a miss is
/// "soft"; any other reason is its first clause in lower case, cut short. A
/// hand reject, and the plain "culled" the engine says when it names no fault,
/// give nothing.
pub fn reason_word(cull: &str) -> String {
    let lower = cull.trim().to_lowercase();
    if lower.contains("soft") || lower.contains("blur") || lower.contains("defocus") {
        return t("soft", None, None);
    }
    let clause = lower
        .split(['·', ',', '(', ';', ':'])
        .next()
        .unwrap_or_default()
        .trim();
    if matches!(clause, "culled" | "rejected" | "manually rejected") {
        return String::new();
    }
    if clause.chars().count() > 18 {
        let cut: String = clause.chars().take(17).collect();
        return format!("{}…", cut.trim_end());
    }
    clause.to_string()
}

/// Why a burst has no keeper, for its second line: "every photo soft" when none
/// is sharp enough, or "every photo <reason>" when the engine gave all the same
/// reason; empty when there is nothing to add.
pub fn no_keeper_reason(reasons: &[Option<String>], soft: bool) -> String {
    let words: Vec<String> = reasons
        .iter()
        .filter_map(|reason| reason.as_deref().map(reason_word))
        .filter(|word| !word.is_empty())
        .collect();
    let same = words.len() == reasons.len()
        && !words.is_empty()
        && words.iter().all(|word| *word == words[0]);
    let reason = if same {
        words[0].clone()
    } else if soft {
        t("soft", None, None)
    } else {
        return String::new();
    };
    t("every photo {reason}", Some(&[("reason", reason)]), None)
}

/// The clock time of a frame (UTC, "10:14:02"); `None` without an epoch.
pub fn clock(epoch: Option<f64>) -> Option<String> {
    let value = epoch?;
    if value <= 0.0 {
        return None;
    }
    let (_, _, _, hour, minute, second) = utc_parts(value)?;
    Some(format!("{hour:02}:{minute:02}:{second:02}"))
}

/// The pan's words: "panned", or "panned, sharp right end" when one end is
/// sharp.
pub fn pan_words(panned: bool, sharp_end: Option<&str>) -> Option<String> {
    if !panned {
        return None;
    }
    Some(match sharp_end.filter(|end| !end.is_empty()) {
        Some(end) => t(
            "panned, sharp {end} end",
            Some(&[("end", end.to_string())]),
            None,
        ),
        None => t("panned", None, None),
    })
}

/// The quiet line under the subject, in two parts: the time, and after the
/// colour swatch (when the car has a colour) the colour's words, the pan and
/// whatever the card adds ("not judged yet").
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineTwo {
    /// The time, with a "·" after it when more follows.
    pub lead: String,
    /// What follows the swatch: colour, pan, then the extras, joined by "·".
    pub rest: String,
}

/// Build a card's second line.
pub fn line_two(
    time: Option<&str>,
    colour: &str,
    pan: Option<&str>,
    extra: Option<&str>,
) -> LineTwo {
    let rest = [
        Some(colour).filter(|text| !text.is_empty()),
        pan.filter(|text| !text.is_empty()),
        extra.filter(|text| !text.is_empty()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let lead = match (time.filter(|text| !text.is_empty()), rest.is_empty()) {
        (Some(time), true) => time.to_string(),
        (Some(time), false) => format!("{time} ·"),
        (None, _) => String::new(),
    };
    LineTwo { lead, rest }
}

/// The stars a card draws: the lit ones and the dimmed rest, out of five.
pub fn star_words(stars: i64) -> (String, String) {
    let lit = stars.clamp(0, 5) as usize;
    ("★".repeat(lit), "★".repeat(5 - lit))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(spec: &str) -> Vec<DotFrame> {
        spec.chars()
            .map(|c| DotFrame {
                keeper: c == 'k',
                pick: c == 'p',
            })
            .collect()
    }

    #[test]
    fn a_short_burst_has_one_dot_a_frame_in_burst_order() {
        let made = dots(&frames("..p.."), false);
        assert_eq!(
            made.dots,
            vec![Dot::Rest, Dot::Rest, Dot::Pick, Dot::Rest, Dot::Rest]
        );
        assert_eq!(made.more, 0);
    }

    #[test]
    fn keepers_are_green_the_pick_is_amber_and_a_pick_that_is_a_keeper_is_green() {
        let made = dots(&frames("k..kp"), false);
        assert_eq!(
            made.dots,
            vec![Dot::Keeper, Dot::Rest, Dot::Rest, Dot::Keeper, Dot::Pick]
        );
        let both = dots(
            &[DotFrame {
                keeper: true,
                pick: true,
            }],
            false,
        );
        assert_eq!(both.dots, vec![Dot::Keeper]);
    }

    #[test]
    fn no_pick_yet_means_no_amber_dot() {
        let made = dots(&frames("......."), false);
        assert!(made.dots.iter().all(|dot| *dot == Dot::Rest));
    }

    #[test]
    fn a_burst_with_no_keeper_draws_every_dot_as_a_ring() {
        let made = dots(&frames("....."), true);
        assert_eq!(made.dots, vec![Dot::Rejected; 5]);
        let stale = dots(&frames("k.p"), true);
        assert_eq!(stale.dots, vec![Dot::Rejected; 3]);
    }

    #[test]
    fn a_long_burst_shows_seven_dots_and_the_rest_as_plus_n() {
        let made = dots(&frames("...p........"), false);
        assert_eq!(made.dots.len(), DOT_WINDOW);
        assert_eq!(made.more, 5, "12 photos, 7 drawn");
        assert_eq!(
            made.dots[3],
            Dot::Pick,
            "the mockup's pick is the fourth dot"
        );
    }

    #[test]
    fn the_window_follows_the_pick_when_it_is_far_along() {
        let mut spec = ".".repeat(20);
        spec.replace_range(15..16, "p");
        let made = dots(&frames(&spec), false);
        assert_eq!(made.dots.len(), 7);
        assert_eq!(made.more, 13);
        assert_eq!(made.dots[3], Dot::Pick, "centred where the ends allow");
        let mut end = ".".repeat(20);
        end.replace_range(19..20, "p");
        let at_end = dots(&frames(&end), false);
        assert_eq!(at_end.dots[6], Dot::Pick);
    }

    #[test]
    fn the_window_keeps_as_many_keepers_in_view_as_fit() {
        let mut spec = ".".repeat(20);
        for at in [1usize, 2, 18] {
            spec.replace_range(at..at + 1, "k");
        }
        let made = dots(&frames(&spec), false);
        let greens = made.dots.iter().filter(|dot| **dot == Dot::Keeper).count();
        assert_eq!(greens, 2, "the two near each other beat the lone one");
        let mut both = ".".repeat(12);
        both.replace_range(2..3, "k");
        both.replace_range(8..9, "p");
        let made = dots(&frames(&both), false);
        assert!(made.dots.contains(&Dot::Keeper) && made.dots.contains(&Dot::Pick));
    }

    #[test]
    fn a_burst_state_is_no_keeper_then_keeper_then_pick_then_undecided() {
        assert_eq!(burst_state(&frames("kp."), true), State::NoKeeper);
        assert_eq!(burst_state(&frames("kp."), false), State::Keeper);
        assert_eq!(burst_state(&frames(".p."), false), State::Pick);
        assert_eq!(burst_state(&frames("..."), false), State::None);
    }

    #[test]
    fn a_frame_state_is_rejected_then_keeper_then_pick() {
        assert_eq!(frame_state(true, true, true), State::Rejected);
        assert_eq!(frame_state(false, true, true), State::Keeper);
        assert_eq!(frame_state(false, false, true), State::Pick);
        assert_eq!(frame_state(false, false, false), State::None);
    }

    #[test]
    fn the_pill_says_its_state_and_a_rejection_its_reason() {
        assert_eq!(state_text(State::None, ""), "");
        assert_eq!(state_text(State::Pick, ""), "Pick");
        assert_eq!(state_text(State::Keeper, ""), "Keeper");
        assert_eq!(state_text(State::NoKeeper, "soft"), "No keeper");
        assert_eq!(state_text(State::Rejected, ""), "Rejected");
        assert_eq!(state_text(State::Rejected, "soft"), "Rejected · soft");
    }

    #[test]
    fn a_blur_is_soft_and_other_reasons_keep_their_words() {
        assert_eq!(reason_word("Motion blur"), "soft");
        assert_eq!(reason_word("Out of focus (defocused)"), "soft");
        assert_eq!(reason_word("Subject blocked"), "subject blocked");
    }

    #[test]
    fn a_reason_is_its_first_clause_cut_short_and_a_plain_cull_names_none() {
        assert_eq!(reason_word("Rejected · not used to learn your taste"), "");
        assert_eq!(reason_word("Manually rejected"), "");
        assert_eq!(reason_word("overexposed · rating 0.30"), "overexposed");
        assert_eq!(
            reason_word("Subject far too small in the frame"),
            "subject far too s…"
        );
    }

    #[test]
    fn a_no_keeper_burst_says_why() {
        let blur = Some("Motion blur".to_string());
        assert_eq!(
            no_keeper_reason(&[blur.clone(), blur.clone()], false),
            "every photo soft"
        );
        assert_eq!(no_keeper_reason(&[None, None], true), "every photo soft");
        assert_eq!(
            no_keeper_reason(
                &[Some("Overexposed".into()), Some("Overexposed".into())],
                false
            ),
            "every photo overexposed"
        );
        assert_eq!(no_keeper_reason(&[None, blur], false), "");
    }

    #[test]
    fn the_second_line_is_the_time_then_the_colour_pan_and_extras() {
        let line = line_two(
            Some("10:14:02"),
            "black",
            Some("panned, sharp right end"),
            None,
        );
        assert_eq!(line.lead, "10:14:02 ·");
        assert_eq!(line.rest, "black · panned, sharp right end");
        let bare = line_two(Some("10:14:21"), "", None, None);
        assert_eq!(bare.lead, "10:14:21");
        assert_eq!(bare.rest, "");
        let undecided = line_two(Some("10:14:11"), "", None, Some("not judged yet"));
        assert_eq!(undecided.lead, "10:14:11 ·");
        assert_eq!(undecided.rest, "not judged yet");
        let timeless = line_two(None, "red", None, None);
        assert_eq!(timeless.lead, "");
        assert_eq!(timeless.rest, "red");
    }

    #[test]
    fn the_pan_says_which_end_is_sharp() {
        assert_eq!(pan_words(false, Some("left")), None);
        assert_eq!(pan_words(true, None).as_deref(), Some("panned"));
        assert_eq!(pan_words(true, Some("")).as_deref(), Some("panned"));
        assert_eq!(
            pan_words(true, Some("right")).as_deref(),
            Some("panned, sharp right end")
        );
    }

    #[test]
    fn the_clock_is_the_time_of_day() {
        assert_eq!(clock(None), None);
        assert_eq!(clock(Some(0.0)), None);
        assert_eq!(clock(Some(1_760_000_000.0)).as_deref(), Some("08:53:20"));
    }

    #[test]
    fn the_stars_are_lit_and_dimmed_out_of_five() {
        assert_eq!(star_words(3), ("★★★".to_string(), "★★".to_string()));
        assert_eq!(star_words(0), (String::new(), "★★★★★".to_string()));
        assert_eq!(star_words(9), ("★★★★★".to_string(), String::new()));
    }

    #[test]
    fn the_widths_that_drop_a_part_are_in_the_right_order() {
        const { assert!(STARS_MIN < LINE_TWO_MIN) };
    }
}
