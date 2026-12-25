//! What a card says over its picture, as the Slint `CardMeta`: the state pill,
//! the dots, the stars and the quiet second line. The words and the rules are
//! `conrod_view::card`'s; this only gathers a frame's or a burst's facts into
//! them and the result into the struct the cell draws.

use conrod_view::card::{self, DotFrame, State};
use slint::{ModelRc, VecModel};

use crate::CardMeta;

/// What every card has, a frame or a burst's cover.
pub struct Common<'a> {
    /// The file's name, for the tooltip.
    pub name: &'a str,
    pub stars: i64,
    pub taken_at: Option<f64>,
    /// The car's colour in words, empty when it has none.
    pub colour: &'a str,
    pub panned: bool,
    pub sharp_end: Option<&'a str>,
}

fn base(common: &Common<'_>, extra: Option<&str>, tip: String) -> CardMeta {
    let (stars_on, stars_off) = card::star_words(common.stars);
    let pan = card::pan_words(common.panned, common.sharp_end);
    let time = card::clock(common.taken_at);
    let line = card::line_two(time.as_deref(), common.colour, pan.as_deref(), extra);
    CardMeta {
        burst: false,
        count: 0,
        dots: ModelRc::default(),
        dots_more: 0,
        state: Default::default(),
        state_text: Default::default(),
        dim: false,
        stars_on: stars_on.into(),
        stars_off: stars_off.into(),
        line_lead: line.lead.into(),
        line_rest: line.rest.into(),
        tip: tip.into(),
    }
}

/// A card for one frame: its own state, and dimmed when set aside.
pub fn single(common: &Common<'_>, state: State, reason: &str, dim: bool) -> CardMeta {
    let mut meta = base(common, None, common.name.to_string());
    meta.state = state.id().into();
    meta.state_text = card::state_text(state, reason).into();
    meta.dim = dim;
    meta
}

/// A burst's card: the count and one dot a frame, its one state, and a second
/// line that says why a burst has no keeper, or that it is not judged yet.
pub fn burst(
    common: &Common<'_>,
    frames: &[DotFrame],
    no_keeper: bool,
    no_keeper_reason: &str,
    tip: String,
) -> CardMeta {
    let state = card::burst_state(frames, no_keeper);
    let extra = if no_keeper {
        Some(no_keeper_reason)
            .filter(|reason| !reason.is_empty())
            .map(str::to_string)
    } else if state == State::None {
        Some(conrod_view::i18n::t("not judged yet", None, None))
    } else {
        None
    };
    let mut meta = base(common, extra.as_deref(), tip);
    let dots = card::dots(frames, no_keeper);
    meta.burst = true;
    meta.count = frames.len() as i32;
    meta.dots = ModelRc::new(VecModel::from(
        dots.dots.iter().map(|dot| dot.id()).collect::<Vec<_>>(),
    ));
    meta.dots_more = dots.more as i32;
    meta.state = state.id().into();
    meta.state_text = card::state_text(state, "").into();
    meta.dim = no_keeper;
    meta
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Model;

    fn common() -> Common<'static> {
        Common {
            name: "IMG_1000.CR3",
            stars: 3,
            taken_at: Some(1_760_000_000.0),
            colour: "black",
            panned: true,
            sharp_end: Some("right"),
        }
    }

    fn frames(spec: &str) -> Vec<DotFrame> {
        spec.chars()
            .map(|c| DotFrame {
                keeper: c == 'k',
                pick: c == 'p',
            })
            .collect()
    }

    #[test]
    fn a_single_frame_has_its_state_stars_and_line_and_no_count() {
        let meta = single(&common(), State::Keeper, "", false);
        assert!(!meta.burst, "a single has no count pill");
        assert_eq!(meta.dots.row_count(), 0);
        assert_eq!(meta.state.as_str(), "keeper");
        assert_eq!(meta.state_text.as_str(), "Keeper");
        assert_eq!(meta.stars_on.as_str(), "★★★");
        assert_eq!(meta.stars_off.as_str(), "★★");
        assert_eq!(meta.line_lead.as_str(), "08:53:20 ·");
        assert_eq!(meta.line_rest.as_str(), "black · panned, sharp right end");
        assert_eq!(
            meta.tip.as_str(),
            "IMG_1000.CR3",
            "the file's name is the tip"
        );
        assert!(!meta.dim);
    }

    #[test]
    fn a_rejected_frame_dims_and_says_why() {
        let meta = single(&common(), State::Rejected, "soft", true);
        assert_eq!(meta.state.as_str(), "rejected");
        assert_eq!(meta.state_text.as_str(), "Rejected · soft");
        assert!(meta.dim);
    }

    #[test]
    fn a_burst_has_its_count_dots_and_one_state() {
        let meta = burst(&common(), &frames("..p.."), false, "", "tip".into());
        assert!(meta.burst);
        assert_eq!(meta.count, 5);
        let dots: Vec<i32> = meta.dots.iter().collect();
        assert_eq!(dots, vec![0, 0, 1, 0, 0], "the pick is the amber dot");
        assert_eq!(meta.state.as_str(), "pick");
        assert_eq!(meta.state_text.as_str(), "Pick");
        assert!(!meta.dim);
        assert!(!meta.line_rest.contains("not judged"));
    }

    #[test]
    fn an_undecided_burst_has_no_pill_grey_dots_and_says_not_judged_yet() {
        let mut plain = common();
        plain.colour = "";
        plain.panned = false;
        plain.stars = 0;
        let meta = burst(&plain, &frames("...."), false, "", "tip".into());
        assert_eq!(meta.state.as_str(), "");
        assert_eq!(meta.state_text.as_str(), "");
        assert!(meta.dots.iter().all(|dot| dot == 0));
        assert_eq!(meta.line_rest.as_str(), "not judged yet");
        assert_eq!(meta.stars_on.as_str(), "");
        assert_eq!(meta.stars_off.as_str(), "★★★★★", "empty stars are dimmed");
    }

    #[test]
    fn a_burst_with_no_keeper_dims_rings_every_dot_and_gives_its_reason() {
        let meta = burst(
            &common(),
            &frames("....."),
            true,
            "every photo soft",
            "tip".into(),
        );
        assert_eq!(meta.state.as_str(), "no-keeper");
        assert_eq!(meta.state_text.as_str(), "No keeper");
        assert!(meta.dim);
        assert!(meta.dots.iter().all(|dot| dot == 3), "every dot is a ring");
        assert!(meta.line_rest.contains("every photo soft"));
    }

    #[test]
    fn a_burst_keeps_the_precedence_no_keeper_keeper_pick() {
        let keepers = burst(&common(), &frames("k.p"), false, "", "tip".into());
        assert_eq!(keepers.state.as_str(), "keeper");
        let ring = burst(&common(), &frames("k.p"), true, "", "tip".into());
        assert_eq!(ring.state.as_str(), "no-keeper");
        let green: Vec<i32> = keepers.dots.iter().collect();
        assert_eq!(green, vec![2, 0, 1], "green keeper, amber pick");
    }

    #[test]
    fn a_long_burst_windows_its_dots_and_counts_the_rest() {
        let meta = burst(&common(), &frames("...p........"), false, "", "tip".into());
        assert_eq!(meta.count, 12);
        assert_eq!(meta.dots.row_count(), 7);
        assert_eq!(meta.dots_more, 5);
    }
}
