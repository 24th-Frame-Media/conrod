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
/// includes the engine's suggested burst picks, as its label says, so Undecided
/// does not count those again.
pub const SHOW_VIEWS: [ShowOption; 5] = [
    ShowOption {
        id: "all",
        label: "All photos",
        hint: "Every photo in this album",
    },
    ShowOption {
        id: "keepers",
        label: "Keepers (incl. suggested)",
        hint: "Photos you kept, plus the engine's suggested pick in each burst. Undecided does not count either.",
    },
    ShowOption {
        id: "undecided",
        label: "Undecided",
        hint: "No keeper, suggested pick or rejection yet",
    },
    ShowOption {
        id: "rejected",
        label: "Rejected",
        hint: "Photos you rejected, or the engine culled",
    },
    ShowOption {
        id: "top3",
        label: "Top 3 per burst",
        hint: "The three best-ranked frames of every burst",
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

/// How many frames carry each colour. Only what the data says: a colour nobody
/// set counts 0. The entries stay in [`LABELS`] order.
pub fn label_counts(
    frames: &[Frame],
    keepers: Option<&BTreeSet<i64>>,
    pick_label: Option<&str>,
) -> Vec<(&'static str, i64)> {
    LABELS
        .iter()
        .map(|label| {
            let count = frames
                .iter()
                .filter(|frame| {
                    let keeper = keepers.is_some_and(|keepers| keepers.contains(&frame.id));
                    frame_label(frame.catalog_label.as_deref(), keeper, pick_label) == Some(label)
                })
                .count() as i64;
            (*label, count)
        })
        .collect()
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
            ["all", "keepers", "undecided", "rejected", "top3"]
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
        let only_one = label_counts(&frames, Some(&BTreeSet::from([1])), None);
        assert_eq!(
            only_one
                .iter()
                .find(|(label, _)| *label == "blue")
                .unwrap()
                .1,
            1
        );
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
}
