//! The browser's rows: one cheap view-model a frame.
//!
//! The review payload is the album's frames and detections; the facts and the
//! burst arithmetic are `conrod_view::review`'s (a port of the React review
//! model). This module only collects them into what a cell draws: its stars
//! and verdict, its keep/cull, whether it is its burst's keeper or the
//! engine's suggestion, the burst's size and the frame's place in it, the
//! car chips under it, and the shape its picture is laid out at. No picture
//! is decoded here: the image is filled in as the thumbnail service lands it.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use conrod_view::review::{self, ReviewFrameFacts};
use conrod_view::side_filters::{self, LabelPalette};
use conrod_view::stacks;
use conrod_view::types::{Review, ReviewFrame};

use conrod_view::card;

use crate::models::card_meta;
use crate::{Thumb, ThumbChips};

/// The Lightroom colour bar tint for a label id, or transparent for none.
/// Matches `Theme.label-*` in `ui/theme.slint`.
pub fn label_color(label: Option<&str>) -> slint::Color {
    match label {
        Some("blue") => slint::Color::from_rgb_u8(0x6e, 0xa8, 0xff),
        Some("green") => slint::Color::from_rgb_u8(0x55, 0xb4, 0x6e),
        Some("yellow") => slint::Color::from_rgb_u8(0xdc, 0xb6, 0x3c),
        Some("red") => slint::Color::from_rgb_u8(0xe0, 0x64, 0x5c),
        Some("purple") => slint::Color::from_rgb_u8(0x9a, 0x6f, 0xd0),
        _ => slint::Color::default(),
    }
}

/// The stars a burst must reach for the engine to keep one of its frames:
/// `softBursts`' KEEPER_STARS, mirroring the engine's own bound.
const KEEPER_STARS: i64 = 3;

/// One frame as the grid draws it.
#[derive(Clone)]
pub struct Row {
    pub id: i64,
    /// The 320 px thumbnail, when the engine has written one.
    pub thumb_path: Option<PathBuf>,
    /// The picture's shape, height over width; 0 when the payload has none.
    pub aspect: f32,
    /// The cell's data; `thumb.image` is empty until the thumbnail lands.
    pub thumb: Thumb,
}

/// Every frame of `review`, in its order, as rows.
pub fn from_review(review: &Review) -> Vec<Row> {
    let facts = review::build_facts(review);
    from_review_with_facts(review, &facts)
}

/// The same rows with the facts a background read already built: the row
/// pass never repeats the album-wide fact build on the window's thread.
pub fn from_review_with_facts(review: &Review, facts: &HashMap<i64, ReviewFrameFacts>) -> Vec<Row> {
    from_review_with_facts_and_palette(review, facts, LabelPalette::default())
}

/// The same rows with an explicit Lightroom 4-band [`LabelPalette`].
pub fn from_review_with_facts_and_palette(
    review: &Review,
    facts: &HashMap<i64, ReviewFrameFacts>,
    palette: LabelPalette<'_>,
) -> Vec<Row> {
    let groups = bursts(&review.frames);
    let mut sizes: HashMap<i64, usize> = HashMap::new();
    let mut places: HashMap<i64, usize> = HashMap::new();
    let mut keepers: HashSet<i64> = HashSet::new();
    let mut soft: HashSet<i64> = HashSet::new();
    for group in groups.values() {
        let kept = keepers_of(group, facts);
        keepers.extend(kept.iter().copied());
        for (at, frame) in group.iter().enumerate() {
            sizes.insert(frame.id, group.len());
            places.insert(frame.id, at + 1);
        }
        // Nothing worth keeping: every live frame is under three stars and
        // the engine picked none, so the grid says "No keeper" rather than
        // leaving a gap where a green suggestion would be.
        if group.len() > 1 && kept.is_empty() {
            let live: Vec<&ReviewFrame> = group
                .iter()
                .copied()
                .filter(|frame| !rejected(frame, facts))
                .collect();
            if !live.is_empty()
                && live
                    .iter()
                    .map(|f| review::frame_stars(f))
                    .max()
                    .unwrap_or(0)
                    < KEEPER_STARS
            {
                soft.extend(group.iter().map(|frame| frame.id));
            }
        }
    }
    let ranks = review::burst_rank_map(&review.frames, &keepers, facts);
    review
        .frames
        .iter()
        .map(|frame| {
            row(
                frame, facts, &sizes, &places, &keepers, &soft, &ranks, palette,
            )
        })
        .collect()
}

/// The frames grouped by burst; a frame with no burst is its own group.
fn bursts(frames: &[ReviewFrame]) -> HashMap<i64, Vec<&ReviewFrame>> {
    let mut groups: HashMap<i64, Vec<&ReviewFrame>> = HashMap::new();
    for frame in frames {
        let key = frame.burst_key.unwrap_or(-frame.id - 1);
        groups.entry(key).or_default().push(frame);
    }
    groups
}

/// The burst's keepers, as React's `keepersOf`: the hand picks first, else
/// the engine's pick on a frame that is not rejected.
fn keepers_of(group: &[&ReviewFrame], facts: &HashMap<i64, ReviewFrameFacts>) -> Vec<i64> {
    let picked: Vec<i64> = group
        .iter()
        .filter(|frame| frame.picked != 0 && frame.rejected == 0)
        .map(|frame| frame.id)
        .collect();
    if !picked.is_empty() {
        return picked;
    }
    group
        .iter()
        .filter(|frame| {
            !rejected(frame, facts) && facts.get(&frame.id).is_some_and(|facts| facts.pick)
        })
        .map(|frame| frame.id)
        .collect()
}

/// A frame is set aside by a hand reject or the engine's cull, unless a hand
/// pick or hand rating overrides the cull.
fn rejected(frame: &ReviewFrame, facts: &HashMap<i64, ReviewFrameFacts>) -> bool {
    stacks::is_rejected(frame, facts.get(&frame.id))
}

#[allow(clippy::too_many_arguments)]
fn row(
    frame: &ReviewFrame,
    facts: &HashMap<i64, ReviewFrameFacts>,
    sizes: &HashMap<i64, usize>,
    places: &HashMap<i64, usize>,
    keepers: &HashSet<i64>,
    soft: &HashSet<i64>,
    ranks: &HashMap<i64, i64>,
    palette: LabelPalette<'_>,
) -> Row {
    let fact = facts.get(&frame.id);
    let stars = review::frame_stars(frame);
    let rejected = frame.rejected != 0;
    let set_aside = stacks::is_rejected(frame, fact);
    let cull = fact.and_then(|f| f.cull.clone()).unwrap_or_default();
    let keeper = keepers.contains(&frame.id);
    let size = sizes.get(&frame.id).copied().unwrap_or(1);
    let suggested = keeper && frame.picked == 0 && !set_aside && size > 1;
    let soft = soft.contains(&frame.id) && !keeper;
    let cull_words = cull.to_lowercase();
    let soft_frame = cull_words.contains("soft")
        || cull_words.contains("blur")
        || cull_words.contains("defocus");
    let af_miss = frame.af_x1.is_some() && frame.af_sharpness.is_some_and(|sharp| sharp < 0.6);
    let aspect = match (frame.width, frame.height) {
        (Some(width), Some(height)) if width > 0 && height > 0 => height as f32 / width as f32,
        _ => 0.0,
    };
    let chips = fact.map(chips_of).unwrap_or_default();
    // What the card says over the picture: one state, the stars, the quiet
    // line. A frame in the flat grid is a card of its own, so a burst's count
    // and dots are not drawn here.
    let state = card::frame_state(set_aside, frame.picked != 0, suggested);
    let detail = fact.and_then(|f| f.cull_detail.clone()).unwrap_or_default();
    let reason = if rejected || !set_aside {
        String::new()
    } else {
        card::reason_word(&detail)
    };
    let name = review::filename(&frame.path).to_string();
    let meta = card_meta::single(
        &card_meta::Common {
            name: &name,
            stars,
            taken_at: frame.taken_at,
            colour: chips.colour.as_str(),
            panned: fact.is_some_and(|f| f.panned),
            sharp_end: fact.and_then(|f| f.sharp_end.as_deref()),
        },
        state,
        &reason,
        set_aside,
    );
    let thumb = Thumb {
        image: slint::Image::default(),
        name: review::filename(&frame.path).into(),
        stars: stars as i32,
        stars_text: if stars > 0 {
            "★".repeat(stars as usize).into()
        } else {
            "-".into()
        },
        verdict: review::verdict_of(stars).into(),
        by_hand: frame.manual_stars.is_some(),
        picked: frame.picked != 0,
        rejected,
        chosen: false,
        keeper,
        suggested,
        no_keeper: soft,
        rank: if keeper {
            0
        } else {
            ranks.get(&frame.id).copied().unwrap_or(0) as i32
        },
        panning: fact.is_some_and(|f| f.panned),
        sharp_end: fact
            .and_then(|f| f.sharp_end.clone())
            .unwrap_or_default()
            .into(),
        soft: soft_frame,
        af_miss,
        set_kind: frame.set_kind.clone().unwrap_or_default().into(),
        stack: if size > 1 { size as i32 } else { 0 },
        stack_place: places.get(&frame.id).copied().unwrap_or(1) as i32,
        stack_open: false,
        cull: cull.as_str().into(),
        failed: frame.status == "error" || frame.error.is_some(),
        offline: false,
        status: frame.status.clone().into(),
        chips,
        card: meta,
        label_color: label_color(side_filters::rating_label_with_palette(
            frame,
            keeper,
            !cull.is_empty(),
            palette,
        )),
    };
    Row {
        id: frame.id,
        thumb_path: frame.thumb_path.as_ref().map(PathBuf::from),
        aspect,
        thumb,
    }
}

/// What the loupe's state pill says about a frame: `(kept, rejected)`. It
/// reads the card's own state, so the loupe, the card pill and the Show counts
/// agree: a frame set aside (by hand or by the engine, unless hand-picked or
/// hand-rated) is rejected and never also a keeper, whatever the engine
/// suggested.
pub fn loupe_flags(thumb: &Thumb) -> (bool, bool) {
    let rejected = thumb.card.state.as_str() == card::State::Rejected.id();
    (
        !rejected && (thumb.keeper || thumb.suggested || thumb.picked),
        rejected,
    )
}

/// A frame's state pill and dimming from its own flags: for a mark that moved
/// the row's flags in place (a keep, a reject, an accepted pick), so its card
/// says what the flags now say.
pub fn refresh_state(thumb: &mut Thumb) {
    refresh_state_with_palette(thumb, LabelPalette::default());
}

/// [`refresh_state`] using an explicit 4-band [`LabelPalette`].
pub fn refresh_state_with_palette(thumb: &mut Thumb, palette: LabelPalette<'_>) {
    let auto_rejected = !thumb.picked && !thumb.by_hand && !thumb.cull.is_empty();
    let set_aside = thumb.rejected || auto_rejected;
    let state = card::frame_state(set_aside, thumb.picked, thumb.suggested);
    // An engine cull keeps the reason its card was built with.
    let reason = if thumb.rejected || !auto_rejected {
        String::new()
    } else {
        let said = thumb.card.state_text.to_string();
        said.rsplit_once(" · ")
            .map(|(_, why)| why.to_string())
            .unwrap_or_default()
    };
    thumb.card.state = state.id().into();
    thumb.card.state_text = card::state_text(state, &reason).into();
    thumb.card.dim = set_aside;
    thumb.label_color = if thumb.rejected || auto_rejected {
        label_color(side_filters::normalize_label(palette.low))
    } else if thumb.picked || thumb.keeper {
        label_color(side_filters::normalize_label(palette.pick))
    } else {
        match thumb.stars {
            4..=5 => label_color(side_filters::normalize_label(palette.high)),
            3 => label_color(side_filters::normalize_label(palette.mid)),
            1..=2 => label_color(side_filters::normalize_label(palette.low)),
            _ => slint::Color::default(),
        }
    };
}

/// The car facts under a frame, as `FrameChips` shows them.
fn chips_of(facts: &ReviewFrameFacts) -> ThumbChips {
    let swatch = conrod_view::swatch::swatch_of(facts.colour.as_deref().unwrap_or_default());
    let part = |rgb: &[u8; 3]| slint::Color::from_rgb_u8(rgb[0], rgb[1], rgb[2]);
    ThumbChips {
        plate: facts.plate.clone().unwrap_or_default().into(),
        number: facts.number.clone().unwrap_or_default().into(),
        vehicle: facts.vehicle.clone().unwrap_or_default().into(),
        colour: swatch.label.clone().into(),
        swatches: slint::ModelRc::new(slint::VecModel::from(
            swatch.parts.iter().map(part).collect::<Vec<_>>(),
        )),
        swatch_unknown: swatch.unknown,
        team: facts.team.clone().unwrap_or_default().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use conrod_view::types::ReviewDetection;
    use slint::Model;

    fn frame(id: i64, burst: i64, rating: Option<f64>) -> ReviewFrame {
        ReviewFrame {
            id,
            path: format!("/photos/frame-{id}.CR3"),
            status: "done".into(),
            width: Some(6000),
            height: Some(4000),
            rating,
            burst_key: Some(burst),
            thumb_path: Some(format!("/thumbs/{id}.jpg")),
            ..ReviewFrame::default()
        }
    }

    fn flawed_best(picked: bool) -> Review {
        let mut best = frame(1, 10, Some(0.9));
        best.burst_pick = Some(1);
        best.flaw = Some("blurred".into());
        best.picked = i64::from(picked);
        Review {
            frames: vec![best, frame(2, 10, Some(0.6))],
            ..Review::default()
        }
    }

    #[test]
    fn an_engine_culled_frame_is_rejected_on_the_card_and_in_the_loupe_never_a_keeper() {
        let rows = from_review(&flawed_best(false));
        let culled = &rows[0].thumb;
        assert!(!culled.cull.is_empty(), "the engine culled it");
        assert_eq!(culled.card.state.as_str(), "rejected");
        assert!(!culled.keeper && !culled.suggested);
        assert_eq!(loupe_flags(culled), (false, true));
        // The other frame of the burst is untouched.
        assert_eq!(loupe_flags(&rows[1].thumb), (false, false));
    }

    #[test]
    fn a_hand_picked_culled_frame_is_a_keeper_on_the_card_and_in_the_loupe() {
        let rows = from_review(&flawed_best(true));
        let picked = &rows[0].thumb;
        assert_eq!(picked.card.state.as_str(), "keeper");
        assert_eq!(loupe_flags(picked), (true, false));
    }

    #[test]
    fn a_hand_reject_is_rejected_in_the_loupe_even_when_picked_or_suggested() {
        let mut review = flawed_best(false);
        review.frames[0].rejected = 1;
        let rows = from_review(&review);
        assert_eq!(loupe_flags(&rows[0].thumb), (false, true));
    }

    #[test]
    fn a_burst_keeps_its_best_frame_and_suggests_it_until_picked() {
        // The engine's pick rides on the frame as `burst_pick`.
        let mut best = frame(1, 10, Some(0.9));
        best.burst_pick = Some(1);
        let review = Review {
            frames: vec![best, frame(2, 10, Some(0.6)), frame(3, 10, Some(0.3))],
            ..Review::default()
        };
        let rows = from_review(&review);
        assert_eq!(rows.len(), 3);
        let keeper = &rows[0];
        assert!(keeper.thumb.keeper, "the best of the burst is its keeper");
        assert!(
            keeper.thumb.suggested,
            "an unaccepted keeper is the suggestion"
        );
        assert_eq!(keeper.thumb.stack, 3, "the burst's size");
        assert_eq!(keeper.thumb.stack_place, 1);
        assert_eq!(keeper.thumb.rank, 0, "the keeper carries no rank badge");
        assert_eq!(rows[1].thumb.rank, 2, "the runner-up is #2");
        assert_eq!(rows[2].thumb.rank, 3);
        assert!(!rows[1].thumb.keeper && !rows[1].thumb.suggested);
        assert_eq!(keeper.thumb.stars, 4, "0.9 is four stars");
        assert_eq!(keeper.thumb.verdict, "good");
        assert_eq!(keeper.aspect, 4000.0 / 6000.0);
        assert_eq!(keeper.thumb.name, "frame-1.CR3");
        assert_eq!(
            keeper.thumb_path.as_deref(),
            Some(std::path::Path::new("/thumbs/1.jpg"))
        );
    }

    #[test]
    fn a_hand_pick_wins_and_a_picked_burst_is_no_suggestion() {
        let mut second = frame(2, 10, Some(0.6));
        second.picked = 1;
        let review = Review {
            frames: vec![frame(1, 10, Some(0.9)), second],
            ..Review::default()
        };
        let rows = from_review(&review);
        assert!(rows[1].thumb.keeper, "the hand pick is the keeper");
        assert!(!rows[1].thumb.suggested, "a picked keeper is no suggestion");
        assert!(!rows[0].thumb.keeper);
        assert_eq!(rows[0].thumb.rank, 2);
    }

    #[test]
    fn a_burst_under_three_stars_says_no_keeper() {
        let review = Review {
            frames: vec![frame(1, 10, Some(0.5)), frame(2, 10, Some(0.4))],
            ..Review::default()
        };
        let rows = from_review(&review);
        for row in &rows {
            assert!(!row.thumb.keeper);
            assert!(row.thumb.no_keeper, "nothing is worth keeping");
        }
    }

    #[test]
    fn a_lone_frame_has_no_stack_chrome() {
        let review = Review {
            frames: vec![frame(7, 70, Some(0.9))],
            ..Review::default()
        };
        let rows = from_review(&review);
        assert_eq!(rows[0].thumb.stack, 0);
        assert!(!rows[0].thumb.suggested);
    }

    #[test]
    fn the_chips_name_the_car_and_its_colour_swatch() {
        let mut detection = ReviewDetection {
            id: 1,
            image_id: 1,
            ..ReviewDetection::default()
        };
        detection.attributes = Some(
            r##"{"make":"Porsche","model":"911","colour":"Red","colour_hex":"#cc2222","team":"Falcon","race_number":"44","plate":"AB12CD"}"##
                .into(),
        );
        let review = Review {
            frames: vec![frame(1, 10, Some(0.9))],
            detections: vec![detection],
            ..Review::default()
        };
        let rows = from_review(&review);
        let chips = &rows[0].thumb.chips;
        assert_eq!(chips.plate.as_str(), "AB12CD");
        assert_eq!(chips.number.as_str(), "44");
        assert_eq!(chips.team.as_str(), "Falcon");
        assert_eq!(chips.colour.as_str(), "Red");
        assert_eq!(chips.swatches.row_count(), 1);
        assert!(!chips.swatch_unknown);
    }

    #[test]
    fn the_chips_split_the_swatch_by_colour_and_flag_an_unknown_word() {
        let chips = |colour: &str| {
            let mut detection = ReviewDetection {
                id: 1,
                image_id: 1,
                ..ReviewDetection::default()
            };
            detection.attributes = Some(format!(r#"{{"colour":"{colour}"}}"#));
            let review = Review {
                frames: vec![frame(1, 10, Some(0.9))],
                detections: vec![detection],
                ..Review::default()
            };
            from_review(&review).remove(0).thumb.chips
        };
        let white = chips("white");
        assert_eq!(white.swatches.row_count(), 1);
        assert!(
            white.swatches.row_data(0).unwrap().red() > 200,
            "a white car is not black"
        );
        let two = chips("white and red");
        assert_eq!(two.swatches.row_count(), 2);
        assert_eq!(two.colour.as_str(), "white / red");
        let unknown = chips("holographic");
        assert_eq!(unknown.swatches.row_count(), 0);
        assert!(unknown.swatch_unknown);
    }
}
