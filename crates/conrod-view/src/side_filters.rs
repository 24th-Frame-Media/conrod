//! The Review sidebar's filters: what can be shown, and the counts behind each
//! choice. Pure, so the arithmetic lives here rather than in a binding.
//!
//! Port of `frontend/src/lib/sideFilters.mjs`.

use std::collections::BTreeSet;

use crate::types::Frame;

/// One entry of the sidebar's Show section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShowOption {
    pub id: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
}

/// The photo views, in the order the Show section lists them. `needsLook` is
/// only offered where there are cars to read. Keepers, Undecided and Rejected
/// are a partition of the album: a frame is in exactly one of them. Keepers
/// includes the engine's suggested burst picks, so Undecided does not count
/// those again. Best of newest session overlaps Keepers: it is the newest
/// import's picks (see `stacks::newest_pick_ids`).
pub const SHOW_VIEWS: [ShowOption; 6] = [
    ShowOption {
        id: "all",
        label: "All photos",
        hint: "Every photo in this album",
    },
    ShowOption {
        id: "keepers",
        label: "Keepers",
        hint: "Photos you kept, and Conrod's pick of each burst",
    },
    ShowOption {
        id: "newest",
        label: "Best of newest session",
        hint: "The sharpest pick from each burst among the newest photos",
    },
    ShowOption {
        id: "undecided",
        label: "Undecided",
        hint: "Not kept, picked or rejected yet",
    },
    ShowOption {
        id: "rejected",
        label: "Rejected",
        hint: "Photos you or Conrod rejected",
    },
    ShowOption {
        id: "top3",
        label: "Top 3 per burst",
        hint: "The three best-ranked photos of every burst",
    },
];

const NEEDS_LOOK: ShowOption = ShowOption {
    id: "needsLook",
    label: "Needs a look",
    hint: "Photos with a vehicle that has no number or plate read, or a shaky group match",
};

/// The Show options for this album: needs-a-look is appended where there are
/// cars to read, or while it is the current filter.
pub fn show_options(vehicle_browse: bool, current: Option<&str>) -> Vec<ShowOption> {
    let mut options = SHOW_VIEWS.to_vec();
    if vehicle_browse || current == Some("needsLook") {
        options.push(NEEDS_LOOK);
    }
    options
}

/// Star chips: Any, 1+, 2+, 3+, 4+, and exactly 5.
pub const STAR_STEPS: [i64; 6] = [0, 1, 2, 3, 4, 5];

/// The chip's word for a star count.
pub fn star_label(n: i64) -> String {
    match n {
        0 => "Any".to_string(),
        5 => "5".to_string(),
        n => format!("{n}+"),
    }
}

/// The five Lightroom colour labels, Conrod's keeper blue first.
pub const LABELS: [&str; 5] = ["blue", "red", "yellow", "green", "purple"];

const LABEL_NAMES: [(&str, &str); 5] = [
    ("blue", "Blue"),
    ("red", "Red"),
    ("yellow", "Yellow"),
    ("green", "Green"),
    ("purple", "Purple"),
];

/// The display name of a label id; an unknown one is capitalised.
pub fn label_name(id: &str) -> String {
    if let Some((_, name)) = LABEL_NAMES.iter().find(|(key, _)| *key == id) {
        return (*name).to_string();
    }
    let mut chars = id.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// The colour a frame carries: the label read back from Lightroom, else the
/// keeper colour Conrod writes for a keeper.
pub fn frame_label(
    catalog_label: Option<&str>,
    keeper: bool,
    pick_label: Option<&str>,
) -> Option<&'static str> {
    let read = catalog_label.unwrap_or("").trim().to_lowercase();
    if let Some(label) = LABELS.iter().find(|label| **label == read) {
        return Some(label);
    }
    let pick = pick_label.unwrap_or("").trim().to_lowercase();
    if keeper {
        return LABELS.iter().find(|label| **label == pick).copied();
    }
    None
}

/// Configurable Lightroom colour-label palette for the four rating bands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LabelPalette<'a> {
    /// Keeper / burst-pick frames (default `"blue"`).
    pub pick: Option<&'a str>,
    /// 4–5 star frames (default `"green"`).
    pub high: Option<&'a str>,
    /// 3 star frames (default `"yellow"`).
    pub mid: Option<&'a str>,
    /// 1–2 star and rejected frames (default `"red"`).
    pub low: Option<&'a str>,
}

impl Default for LabelPalette<'static> {
    fn default() -> Self {
        Self {
            pick: Some("blue"),
            high: Some("green"),
            mid: Some("yellow"),
            low: Some("red"),
        }
    }
}

/// Normalise a single colour label against [`LABELS`], case-insensitively.
/// `"none"`, empty strings, and unknown values return `None`.
pub fn normalize_label(label: Option<&str>) -> Option<&'static str> {
    let raw = label?.trim().to_ascii_lowercase();
    if raw.is_empty() || raw == "none" {
        return None;
    }
    LABELS.iter().find(|candidate| **candidate == raw).copied()
}

impl LabelPalette<'static> {
    /// Build a normalised palette from optional setting strings.
    /// `"none"`, `""`, and unknown values map to `None`.
    pub fn from_options(
        pick: Option<&str>,
        high: Option<&str>,
        mid: Option<&str>,
        low: Option<&str>,
    ) -> Self {
        Self {
            pick: normalize_label(pick),
            high: normalize_label(high),
            mid: normalize_label(mid),
            low: normalize_label(low),
        }
    }
}

/// Rating-driven Lightroom colour label for a frame using a configurable
/// [`LabelPalette`]:
/// - Rejected (`frame.rejected != 0`) or auto-rejected (`culled` or frame flaw
///   when not manually kept and without manual stars): `palette.low`
/// - Keeper (`keeper || frame.picked != 0`): `palette.pick`
/// - 4–5 stars: `palette.high`
/// - 3 stars: `palette.mid`
/// - 1–2 stars: `palette.low`
/// - Unrated (0 stars): `frame.catalog_label` if in [`LABELS`], else `None`.
pub fn rating_label_with_palette(
    frame: &Frame,
    keeper: bool,
    culled: bool,
    palette: LabelPalette<'_>,
) -> Option<&'static str> {
    let auto_rejected = frame.picked == 0
        && frame.manual_stars.is_none()
        && (culled || crate::review::frame_flaw(frame).is_some());
    if frame.rejected != 0 || auto_rejected {
        return normalize_label(palette.low);
    }
    if keeper || frame.picked != 0 {
        return normalize_label(palette.pick);
    }
    let stars = frame
        .manual_stars
        .map(|s| s.clamp(0, 5) as u8)
        .unwrap_or_else(|| crate::review::stars_for(frame.rating) as u8);
    match stars {
        4..=5 => normalize_label(palette.high),
        3 => normalize_label(palette.mid),
        1..=2 => normalize_label(palette.low),
        0 => frame_label(frame.catalog_label.as_deref(), false, None),
        _ => None,
    }
}

/// Rating-driven Lightroom colour label for a frame, with an explicit auto-cull
/// flag for callers that have detection facts:
/// - Rejected (`frame.rejected != 0`) or auto-rejected (`culled` or frame flaw
///   when not manually kept and without manual stars): `"red"`
/// - Keeper (`keeper || frame.picked != 0`): normalized `pick_label` if in
///   [`LABELS`], else `"blue"`
/// - 4–5 stars: `"green"`
/// - 3 stars: `"yellow"`
/// - 1–2 stars: `"red"`
/// - Unrated (0 stars): `frame.catalog_label` if in [`LABELS`], else `None`.
pub fn rating_label_with_cull(
    frame: &Frame,
    keeper: bool,
    culled: bool,
    pick_label: Option<&str>,
) -> Option<&'static str> {
    let palette = LabelPalette {
        pick: normalize_label(pick_label).or(Some("blue")),
        ..LabelPalette::default()
    };
    rating_label_with_palette(frame, keeper, culled, palette)
}

/// Rating-driven Lightroom colour label for a frame.
pub fn rating_label(frame: &Frame, keeper: bool, pick_label: Option<&str>) -> Option<&'static str> {
    rating_label_with_cull(frame, keeper, false, pick_label)
}

/// How many frames carry each colour under `palette`. Only what the data says:
/// a colour nobody set counts 0. The entries stay in [`LABELS`] order.
pub fn label_counts_with_palette(
    frames: &[Frame],
    keepers: Option<&BTreeSet<i64>>,
    palette: LabelPalette<'_>,
) -> Vec<(&'static str, i64)> {
    LABELS
        .iter()
        .map(|label| {
            let count = frames
                .iter()
                .filter(|frame| {
                    let keeper = keepers.is_some_and(|keepers| keepers.contains(&frame.id));
                    rating_label_with_palette(frame, keeper, false, palette) == Some(*label)
                })
                .count() as i64;
            (*label, count)
        })
        .collect()
}

/// How many frames carry each colour. Only what the data says: a colour nobody
/// set counts 0. The entries stay in [`LABELS`] order.
pub fn label_counts(
    frames: &[Frame],
    keepers: Option<&BTreeSet<i64>>,
    pick_label: Option<&str>,
) -> Vec<(&'static str, i64)> {
    let palette = LabelPalette {
        pick: normalize_label(pick_label).or(Some("blue")),
        ..LabelPalette::default()
    };
    label_counts_with_palette(frames, keepers, palette)
}

/// One count per option, from a function that counts the frames an option would
/// show. The options keep their order.
pub fn count_options<T: Copy>(options: &[T], count_for: impl Fn(T) -> i64) -> Vec<(T, i64)> {
    options
        .iter()
        .map(|option| (*option, count_for(*option)))
        .collect()
}

/// The word for a facet value in its list.
pub fn facet_text(kind: &str, value: &str) -> String {
    if kind == "number" {
        return format!("#{value}");
    }
    if kind == "subject" || kind == "moment" {
        let text = value.replace('_', " ");
        let mut chars = text.chars();
        return match chars.next() {
            Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            None => String::new(),
        };
    }
    value.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_show_section_offers_needs_a_look_only_where_there_are_cars_to_read_or_while_it_is_on() {
        assert_eq!(show_options(false, None).len(), SHOW_VIEWS.len());
        assert_eq!(show_options(true, None).last().unwrap().id, "needsLook");
        assert_eq!(
            show_options(false, Some("needsLook")).last().unwrap().id,
            "needsLook"
        );
        assert_eq!(
            SHOW_VIEWS.iter().map(|view| view.id).collect::<Vec<_>>(),
            ["all", "keepers", "newest", "undecided", "rejected", "top3"]
        );
        let newest = SHOW_VIEWS.iter().find(|view| view.id == "newest").unwrap();
        assert_eq!(newest.label, "Best of newest session");
        assert!(
            !newest.label.contains('\u{2014}'),
            "plain words, no em dash"
        );
    }

    #[test]
    fn star_chips_read_any_one_plus_to_four_plus_and_exactly_five() {
        assert_eq!(
            (0..=5).map(star_label).collect::<Vec<_>>(),
            ["Any", "1+", "2+", "3+", "4+", "5"]
        );
        assert_eq!(STAR_STEPS, [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn a_frame_carries_the_colour_lightroom_gave_it_else_the_keeper_colour_conrod_writes() {
        assert_eq!(frame_label(Some("Red"), true, Some("Blue")), Some("red"));
        assert_eq!(frame_label(None, true, Some("Blue")), Some("blue"));
        assert_eq!(frame_label(None, false, Some("Blue")), None);
        assert_eq!(frame_label(None, true, Some("None")), None);
        assert_eq!(frame_label(Some("Pink"), false, None), None);
        assert_eq!(frame_label(None, false, None), None);
        assert_eq!(label_name("blue"), "Blue");
        assert_eq!(label_name("amber"), "Amber");
    }

    #[test]
    fn label_counts_only_what_the_data_says_a_colour_nobody_set_is_zero() {
        let frames = [
            Frame {
                id: 1,
                ..Frame::default()
            },
            Frame {
                id: 2,
                catalog_label: Some("green".into()),
                ..Frame::default()
            },
            Frame {
                id: 3,
                ..Frame::default()
            },
            Frame {
                id: 4,
                catalog_label: Some("Blue".into()),
                ..Frame::default()
            },
        ];
        let keepers = BTreeSet::from([1, 4]);
        let counts = label_counts(&frames, Some(&keepers), Some("Blue"));
        assert_eq!(
            counts,
            vec![
                ("blue", 2),
                ("red", 0),
                ("yellow", 0),
                ("green", 1),
                ("purple", 0)
            ]
        );
        assert_eq!(
            counts.iter().map(|(label, _)| *label).collect::<Vec<_>>(),
            LABELS
        );
        let default_blue = label_counts(&frames, Some(&BTreeSet::from([1])), None);
        assert_eq!(
            default_blue
                .iter()
                .find(|(label, _)| *label == "blue")
                .unwrap()
                .1,
            2
        );
    }

    #[test]
    fn rating_label_maps_keepers_stars_rejects_and_unrated_fallback() {
        // Keeper -> blue by default, or configured valid pick_label.
        let picked = Frame {
            id: 1,
            picked: 1,
            rating: Some(0.96),
            ..Frame::default()
        };
        assert_eq!(rating_label(&picked, false, None), Some("blue"));
        assert_eq!(rating_label(&picked, false, Some("Purple")), Some("purple"));
        assert_eq!(rating_label(&picked, false, Some("None")), Some("blue"));

        let suggested = Frame {
            id: 2,
            rating: Some(0.85),
            ..Frame::default()
        };
        assert_eq!(rating_label(&suggested, true, None), Some("blue"));
        assert_eq!(rating_label(&suggested, true, Some("green")), Some("green"));

        // 4-5 stars (non-keeper, non-rejected) -> green.
        let five_star = Frame {
            id: 3,
            rating: Some(0.96),
            ..Frame::default()
        };
        let four_star = Frame {
            id: 4,
            manual_stars: Some(4),
            ..Frame::default()
        };
        assert_eq!(rating_label(&five_star, false, None), Some("green"));
        assert_eq!(rating_label(&four_star, false, None), Some("green"));

        // 3 stars -> yellow.
        let three_star = Frame {
            id: 5,
            rating: Some(0.75),
            ..Frame::default()
        };
        assert_eq!(rating_label(&three_star, false, None), Some("yellow"));

        // 1-2 stars -> red.
        let two_star = Frame {
            id: 6,
            rating: Some(0.62),
            ..Frame::default()
        };
        let one_star = Frame {
            id: 7,
            manual_stars: Some(1),
            ..Frame::default()
        };
        assert_eq!(rating_label(&two_star, false, None), Some("red"));
        assert_eq!(rating_label(&one_star, false, None), Some("red"));

        // Rejected -> red, even with 5 stars or keeper flag.
        let rejected = Frame {
            id: 8,
            rejected: 1,
            manual_stars: Some(5),
            ..Frame::default()
        };
        assert_eq!(rating_label(&rejected, true, Some("blue")), Some("red"));

        // Auto-rejected (flaw or detection cull) -> red unless picked or manually rated.
        let flawed = Frame {
            id: 9,
            rating: Some(0.85),
            flaw: Some("blurred".into()),
            ..Frame::default()
        };
        assert_eq!(rating_label(&flawed, false, None), Some("red"));
        assert_eq!(
            rating_label_with_cull(&three_star, false, true, None),
            Some("red")
        );
        let rescued_star = Frame {
            manual_stars: Some(4),
            ..flawed.clone()
        };
        assert_eq!(rating_label(&rescued_star, false, None), Some("green"));
        let rescued_pick = Frame {
            picked: 1,
            ..flawed
        };
        assert_eq!(rating_label(&rescued_pick, false, None), Some("blue"));

        // Unrated (0 stars) -> fallback to catalog_label if valid, else None.
        let unrated_purple = Frame {
            id: 10,
            catalog_label: Some("Purple".into()),
            ..Frame::default()
        };
        let unrated_invalid = Frame {
            id: 11,
            catalog_label: Some("Orange".into()),
            ..Frame::default()
        };
        let unrated_none = Frame {
            id: 12,
            ..Frame::default()
        };
        assert_eq!(rating_label(&unrated_purple, false, None), Some("purple"));
        assert_eq!(rating_label(&unrated_invalid, false, None), None);
        assert_eq!(rating_label(&unrated_none, false, None), None);
    }

    #[test]
    fn option_counts_come_from_the_function_that_would_show_them() {
        assert_eq!(
            count_options(&["a", "b"], |option| if option == "a" { 3 } else { 0 }),
            vec![("a", 3), ("b", 0)]
        );
    }

    #[test]
    fn facet_values_read_as_words() {
        assert_eq!(facet_text("number", "17"), "#17");
        assert_eq!(facet_text("moment", "close_racing"), "Close racing");
        assert_eq!(facet_text("plate", "TSM17"), "TSM17");
    }

    #[test]
    fn label_palette_maps_custom_colours_and_none() {
        let custom =
            LabelPalette::from_options(Some("Purple"), Some("Blue"), Some("None"), Some("Yellow"));
        assert_eq!(
            custom,
            LabelPalette {
                pick: Some("purple"),
                high: Some("blue"),
                mid: None,
                low: Some("yellow"),
            }
        );

        let keeper = Frame {
            id: 1,
            picked: 1,
            manual_stars: Some(5),
            ..Frame::default()
        };
        let high = Frame {
            id: 2,
            manual_stars: Some(4),
            ..Frame::default()
        };
        let mid = Frame {
            id: 3,
            manual_stars: Some(3),
            ..Frame::default()
        };
        let low = Frame {
            id: 4,
            manual_stars: Some(2),
            ..Frame::default()
        };
        let rejected = Frame {
            id: 5,
            rejected: 1,
            manual_stars: Some(5),
            ..Frame::default()
        };

        assert_eq!(
            rating_label_with_palette(&keeper, false, false, custom),
            Some("purple")
        );
        assert_eq!(
            rating_label_with_palette(&high, false, false, custom),
            Some("blue")
        );
        assert_eq!(rating_label_with_palette(&mid, false, false, custom), None);
        assert_eq!(
            rating_label_with_palette(&low, false, false, custom),
            Some("yellow")
        );
        assert_eq!(
            rating_label_with_palette(&rejected, true, false, custom),
            Some("yellow")
        );

        let counts = label_counts_with_palette(&[keeper, high, mid, low, rejected], None, custom);
        assert_eq!(
            counts,
            vec![
                ("blue", 1),
                ("red", 0),
                ("yellow", 2),
                ("green", 0),
                ("purple", 1),
            ]
        );
    }
}
