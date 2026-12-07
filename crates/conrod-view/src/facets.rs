//! Which facet tabs the Review sidebar offers for a shoot.
//!
//! Port of `frontend/src/lib/facets.mjs`. The tabs follow what the shoot's type
//! reads in `conrod-core`'s policy table, with the album's own switches applied.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::BuildHasher;

use conrod_core::profile::{Lanes, Overrides, ShootPreset};

/// Every facet kind, in the order the sidebar lists them.
pub const FACET_KINDS: [&str; 7] = [
    "number", "plate", "make", "team", "person", "subject", "moment",
];

/// The summary rows a facet tab reads, resolved the way the engine resolves them.
fn lanes(preset: &str, overrides: &Overrides) -> Lanes {
    Lanes::resolve(ShootPreset::parse(preset), false, overrides)
}

/// Tabs a shoot may show, in order. An empty list means the sidebar has nothing to offer.
pub fn facets_for(preset: &str, overrides: &Overrides) -> Vec<&'static str> {
    let lanes = lanes(preset, overrides);
    let wanted = [
        ("number", lanes.numbers),
        ("plate", lanes.plates),
        ("make", lanes.make_model),
        ("team", lanes.sponsors),
        ("person", lanes.names || lanes.faces || lanes.people),
        ("subject", lanes.animals),
        ("moment", lanes.moments_detect),
    ];
    FACET_KINDS
        .into_iter()
        .filter(|kind| wanted.iter().any(|(key, on)| key == kind && *on))
        .collect()
}

/// Anything that can say how many entries a facet kind has.
pub trait FacetSource {
    fn count(&self, kind: &str) -> usize;
}

impl<K, V, S> FacetSource for HashMap<K, Vec<V>, S>
where
    K: Borrow<str> + Eq + std::hash::Hash,
    S: BuildHasher,
{
    fn count(&self, kind: &str) -> usize {
        self.get(kind).map(Vec::len).unwrap_or(0)
    }
}

/// `facets_for`, minus the tabs with no entries in this album.
pub fn tabs_with_data(
    preset: &str,
    facets: &impl FacetSource,
    overrides: &Overrides,
) -> Vec<&'static str> {
    facets_for(preset, overrides)
        .into_iter()
        .filter(|kind| facets.count(kind) > 0)
        .collect()
}

/// The tab to show: the wanted one if it is still offered, else the first one left.
pub fn valid_tab<'a>(wanted: Option<&str>, tabs: &[&'a str]) -> Option<&'a str> {
    if let Some(wanted) = wanted {
        if let Some(tab) = tabs.iter().find(|tab| **tab == wanted) {
            return Some(tab);
        }
    }
    tabs.first().copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn overrides(value: serde_json::Value) -> Overrides {
        Overrides::from_map(value.as_object().unwrap())
    }

    fn none() -> Overrides {
        Overrides::default()
    }

    /// The people-and-vehicle tabs; moments have their own test below.
    fn people_facets(id: &str, switches: serde_json::Value) -> Vec<&'static str> {
        facets_for(id, &overrides(switches))
            .into_iter()
            .filter(|kind| *kind != "moment")
            .collect()
    }

    #[test]
    fn rodeo_equestrian_and_portraits_never_offer_numbers_or_plates() {
        for id in [
            "sport-rodeo",
            "sport-equestrian",
            "portrait",
            "portrait-group",
            "portrait-couple",
            "wedding",
            "event",
            "event-shows",
            "event-parties",
            "concert",
            "portrait-pets",
            "wildlife-birds",
        ] {
            let tabs = people_facets(id, json!({}));
            assert!(
                !tabs.contains(&"number") && !tabs.contains(&"plate"),
                "{id}"
            );
        }
        assert_eq!(
            people_facets("sport-rodeo", json!({})),
            ["person", "subject"]
        );
        assert_eq!(people_facets("wedding", json!({})), ["person"]);
        assert_eq!(
            people_facets("portrait-pets", json!({})),
            ["person", "subject"]
        );
    }

    #[test]
    fn tabs_follow_what_each_competition_and_vehicle_type_reads() {
        assert_eq!(
            people_facets("motorsport", json!({})),
            ["number", "make", "team", "person"]
        );
        assert_eq!(
            people_facets("motorsport-rally", json!({})),
            ["number", "plate", "make", "team", "person"]
        );
        assert_eq!(
            people_facets("motorsport-burnouts", json!({})),
            ["number", "plate", "make", "person"]
        );
        assert_eq!(
            people_facets("motorsport-meet", json!({})),
            ["plate", "make", "person"]
        );
        assert_eq!(people_facets("auto-dealer", json!({})), ["plate", "make"]);
        assert_eq!(
            people_facets("sport-cycling", json!({})),
            ["number", "person"]
        );
        assert_eq!(
            people_facets("aviation", json!({})),
            ["plate", "make", "team", "person"]
        );
    }

    #[test]
    fn an_album_switch_changes_the_tabs() {
        assert_eq!(
            people_facets("wedding", json!({"vehicles": true, "plates": true})),
            ["plate", "person"]
        );
        assert_eq!(
            people_facets("motorsport-meet", json!({"vehicles": false})),
            ["person"]
        );
        assert_eq!(
            people_facets("motorsport", json!({"numbers": false})),
            ["make", "team", "person"]
        );
    }

    #[test]
    fn property_landscape_and_astro_have_no_facet_tabs() {
        for id in ["property-listing", "property-report", "landscape", "astro"] {
            assert!(people_facets(id, json!({})).is_empty(), "{id}");
        }
    }

    #[test]
    fn mix_and_unknown_ids_read_everything_so_every_tab_can_have_data() {
        for id in ["mix", "future-preset", "", "constructor", "__proto__"] {
            let tabs = people_facets(id, json!({}));
            assert_eq!(
                tabs,
                ["number", "plate", "make", "team", "person", "subject"],
                "{id}"
            );
            assert!(tabs.iter().all(|kind| FACET_KINDS.contains(kind)));
        }
    }

    #[test]
    fn facets_for_hands_out_a_copy_so_callers_cannot_change_the_table() {
        let mut tabs = people_facets("portrait", json!({}));
        tabs.push("number");
        assert_eq!(people_facets("portrait", json!({})), ["person", "subject"]);
    }

    #[test]
    fn tabs_with_no_entries_are_hidden_even_when_the_preset_allows_them() {
        let mut facets: HashMap<&str, Vec<&str>> = HashMap::new();
        facets.insert("number", Vec::new());
        facets.insert("plate", vec!["A"]);
        facets.insert("make", Vec::new());
        facets.insert("team", Vec::new());
        facets.insert("person", vec!["1"]);
        facets.insert("subject", vec!["horse"]);
        assert_eq!(
            tabs_with_data("motorsport-burnouts", &facets, &none()),
            ["plate", "person"]
        );
        assert_eq!(
            tabs_with_data("sport-rodeo", &facets, &none()),
            ["person", "subject"]
        );
        assert!(tabs_with_data("portrait", &HashMap::<&str, Vec<&str>>::new(), &none()).is_empty());
        assert!(tabs_with_data("landscape", &facets, &none()).is_empty());
    }

    #[test]
    fn the_selected_tab_stays_valid_when_tabs_change() {
        assert_eq!(
            valid_tab(Some("plate"), &["number", "plate"]),
            Some("plate")
        );
        assert_eq!(
            valid_tab(Some("plate"), &["number", "person"]),
            Some("number")
        );
        assert_eq!(valid_tab(None, &["person"]), Some("person"));
        assert_eq!(valid_tab(Some("number"), &[]), None);
    }

    #[test]
    fn moments_get_a_tab_wherever_the_shoot_has_moments_to_judge() {
        for id in [
            "wedding",
            "motorsport-track",
            "sport-rodeo",
            "portrait",
            "astro",
            "mix",
        ] {
            assert!(facets_for(id, &none()).contains(&"moment"), "{id}");
        }
        for id in ["property-listing", "property-report", "auto-dealer"] {
            assert!(!facets_for(id, &none()).contains(&"moment"), "{id}");
        }
        assert!(
            !facets_for("wedding", &overrides(json!({"moments_detect": false})))
                .contains(&"moment")
        );
        assert_eq!(
            facets_for("wedding", &none()).last().copied(),
            Some("moment")
        );
    }
}
