//! The Known vehicles table's own rules: the plate normalisation, the search,
//! the add form's duplicate and conflict checks, and the merge dialog's
//! choices and delete plan. React's `frontend/src/screens/Known.tsx` is the
//! reference and every function cites the lines it ports; the Slint page only
//! draws these answers.
//!
//! The engine stores the registry in `known_vehicles` (plate is the key, all
//! fields optional). This module never touches the engine: it reads the rows
//! the `known` command returned and says what the page should do next.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::format::plural;
use crate::i18n::{fmt_number, t, tn};

/// The seven fields beside the plate, in the table's column order
/// (`Known.tsx:8`).
pub const FIELDS: [&str; 7] = [
    "make",
    "model",
    "colour",
    "team",
    "race_number",
    "driver",
    "country",
];

/// The plate and the seven fields, in the merge dialog's row order
/// (`Known.tsx:14`).
pub const ALL_FIELDS: [&str; 8] = [
    "plate",
    "make",
    "model",
    "colour",
    "team",
    "race_number",
    "driver",
    "country",
];

/// One registry row. React's `KnownVehicle` (`types.ts:426`) has optional
/// fields; an absent one is the empty string here, which is what every `?? ''`
/// in the page turned it into.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KnownVehicle {
    pub plate: String,
    pub make: String,
    pub model: String,
    pub colour: String,
    pub team: String,
    pub race_number: String,
    pub driver: String,
    pub country: String,
}

impl KnownVehicle {
    /// A row from the `known` command: `SELECT * FROM known_vehicles`, so the
    /// keys are the engine's snake_case columns.
    pub fn from_json(value: &Value) -> KnownVehicle {
        let text = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        KnownVehicle {
            plate: text("plate"),
            make: text("make"),
            model: text("model"),
            colour: text("colour"),
            team: text("team"),
            race_number: text("race_number"),
            driver: text("driver"),
            country: text("country"),
        }
    }

    /// The payload `save_known` takes: every field, as React spread the row
    /// (`Known.tsx:180,203,222,253`). `old_plate` is only set when a plate is
    /// being renamed (`:222`).
    pub fn to_json(&self, old_plate: Option<&str>) -> Value {
        let mut map = Map::new();
        for key in ALL_FIELDS {
            map.insert(key.to_string(), Value::String(self.get(key).to_string()));
        }
        if let Some(old) = old_plate.filter(|old| !old.is_empty()) {
            map.insert("old_plate".to_string(), Value::String(old.to_string()));
        }
        Value::Object(map)
    }

    /// One field by its React key; an unknown key reads empty.
    pub fn get(&self, key: &str) -> &str {
        match key {
            "plate" => &self.plate,
            "make" => &self.make,
            "model" => &self.model,
            "colour" => &self.colour,
            "team" => &self.team,
            "race_number" => &self.race_number,
            "driver" => &self.driver,
            "country" => &self.country,
            _ => "",
        }
    }

    /// One field by its React key; an unknown key is ignored.
    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        let slot = match key {
            "plate" => &mut self.plate,
            "make" => &mut self.make,
            "model" => &mut self.model,
            "colour" => &mut self.colour,
            "team" => &mut self.team,
            "race_number" => &mut self.race_number,
            "driver" => &mut self.driver,
            "country" => &mut self.country,
            _ => return,
        };
        *slot = value.into();
    }
}

/// The column name in the house Title case (`Known.tsx:10-13`).
pub fn field_label(key: &str) -> String {
    t(
        match key {
            "plate" => "Plate",
            "make" => "Make",
            "model" => "Model",
            "colour" => "Colour",
            "team" => "Team",
            "race_number" => "Race number",
            "driver" => "Driver",
            "country" => "Country",
            _ => "",
        },
        None,
        None,
    )
}

/// A typed plate becomes the registry's key: trimmed and upper case
/// (`Known.tsx:193,210,249`).
pub fn normalise_plate(raw: &str) -> String {
    raw.trim().to_uppercase()
}

/// Whether two plates are the same registry key, ignoring case.
pub fn same_plate(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

/// The search's rows: the needle against every value of the row joined by
/// spaces, case-insensitively (`Known.tsx:270-274`). An empty needle keeps
/// every row.
pub fn search_rows<'a>(rows: &'a [KnownVehicle], search: &str) -> Vec<&'a KnownVehicle> {
    let needle = search.trim().to_lowercase();
    rows.iter()
        .filter(|row| {
            needle.is_empty()
                || ALL_FIELDS
                    .iter()
                    .map(|key| row.get(key))
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_lowercase()
                    .contains(&needle)
        })
        .collect()
}

/// Put a car in where its plate belongs.
pub fn insert(rows: &mut Vec<KnownVehicle>, car: KnownVehicle) {
    let plate = car.plate.to_uppercase();
    let at = rows.iter().position(|row| row.plate.to_uppercase() > plate);
    rows.insert(at.unwrap_or(rows.len()), car);
}

/// The registry as it is now, each car where it stood: a row does not move
/// from under the hand while the page is open. A new one goes in by its plate.
pub fn in_place(before: &[KnownVehicle], now: Vec<KnownVehicle>) -> Vec<KnownVehicle> {
    let mut now: BTreeMap<String, KnownVehicle> = now
        .into_iter()
        .map(|car| (car.plate.to_uppercase(), car))
        .collect();
    let mut rows: Vec<KnownVehicle> = before
        .iter()
        .filter_map(|row| now.remove(&row.plate.to_uppercase()))
        .collect();
    if rows.is_empty() {
        return now.into_values().collect();
    }
    for car in now.into_values() {
        insert(&mut rows, car);
    }
    rows
}

/// The row an added plate already names, case-insensitively
/// (`Known.tsx:196`). Adding over it opens the merge dialog instead of
/// overwriting.
pub fn existing_for_plate<'a>(rows: &'a [KnownVehicle], plate: &str) -> Option<&'a KnownVehicle> {
    let plate = normalise_plate(plate);
    rows.iter().find(|row| row.plate.to_uppercase() == plate)
}

/// The row an edited plate would collide with, ignoring the row being edited
/// (`Known.tsx:213-215`). No conflict with its own current plate, whatever its
/// case.
pub fn plate_conflict<'a>(
    rows: &'a [KnownVehicle],
    new_plate: &str,
    editing: &str,
) -> Option<&'a KnownVehicle> {
    let new_plate = normalise_plate(new_plate);
    let editing = editing.to_uppercase();
    rows.iter().find(|row| {
        let plate = row.plate.to_uppercase();
        plate == new_plate && plate != editing
    })
}

/// The one car the ticked ones become, to begin with: the first value any of
/// them has, in the order they were ticked.
pub fn merge_seed(cars: &[KnownVehicle]) -> KnownVehicle {
    let mut merged = KnownVehicle::default();
    for key in ALL_FIELDS {
        let mut values = cars.iter().map(|car| car.get(key).trim());
        merged.set(
            key,
            values.find(|value| !value.is_empty()).unwrap_or_default(),
        );
    }
    merged
}

/// What the cars say of one field, each value once: nothing to choose from
/// where they agree.
pub fn merge_choices(cars: &[KnownVehicle], key: &str) -> Vec<String> {
    let mut values: Vec<&str> = Vec::new();
    for car in cars {
        let value = car.get(key).trim();
        if !value.is_empty() && !values.contains(&value) {
            values.push(value);
        }
    }
    if values.len() < 2 {
        return Vec::new();
    }
    values.into_iter().map(str::to_string).collect()
}

/// The merged plate the record is saved under (`Known.tsx:249`).
pub fn merge_target(merged: &KnownVehicle) -> String {
    normalise_plate(&merged.plate)
}

/// A merge needs a plate (`Known.tsx:149`).
pub fn merge_can_confirm(merged: &KnownVehicle) -> bool {
    !merged.plate.trim().is_empty()
}

/// The plate a merge saves, and the plates that go into it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergePlan {
    pub target: String,
    pub replaced: Vec<String>,
}

pub fn plan_merge(cars: &[KnownVehicle], merged: &KnownVehicle) -> MergePlan {
    let target = merge_target(merged);
    let mut replaced: Vec<String> = Vec::new();
    for car in cars {
        let known = same_plate(&car.plate, &target)
            || replaced.iter().any(|plate| same_plate(plate, &car.plate));
        if !known {
            replaced.push(car.plate.clone());
        }
    }
    MergePlan { target, replaced }
}

// ── the page's words ────────────────────────────────────────────────

/// `{plate} saved` (`Known.tsx:204`).
pub fn saved_toast(plate: &str) -> String {
    t("{plate} saved", Some(&[("plate", plate.to_string())]), None)
}

/// `{plate} removed` / `{n} vehicles removed`.
pub fn removed_toast(plates: &[&str]) -> String {
    let n = plates.len() as f64;
    tn(
        "{plate} removed",
        "{n} vehicles removed",
        n,
        Some(&[
            (
                "plate",
                plates.first().copied().unwrap_or_default().to_string(),
            ),
            ("n", fmt_number(n)),
        ]),
        None,
    )
}

/// Where the CSV went.
pub fn exported_toast(path: &str) -> String {
    t(
        "Exported to {path}",
        Some(&[("path", path.to_string())]),
        None,
    )
}

/// `Updated plate to {plate}` (`Known.tsx:223`).
pub fn updated_plate_toast(plate: &str) -> String {
    t(
        "Updated plate to {plate}",
        Some(&[("plate", plate.to_string())]),
        None,
    )
}

/// What a merge made.
pub fn merged_toast(cars: usize, target: &str) -> String {
    t(
        "Merged {n} vehicles into {target}",
        Some(&[
            ("n", fmt_number(cars as f64)),
            ("target", target.to_string()),
        ]),
        None,
    )
}

/// `Imported 1 vehicle` / `Imported {n} vehicles` (`Known.tsx:293`).
pub fn imported_toast(written: usize) -> String {
    let n = written as f64;
    tn(
        "Imported 1 vehicle",
        "Imported {n} vehicles",
        n,
        Some(&[("n", fmt_number(n))]),
        None,
    )
}

/// How many cars a rebuild took from the albums.
pub fn rebuilt_toast(written: usize) -> String {
    let n = written as f64;
    tn(
        "Read 1 vehicle from your albums",
        "Read {n} vehicles from your albums",
        n,
        Some(&[("n", fmt_number(n))]),
        None,
    )
}

/// `{n} known vehicle removed` / `{n} known vehicles removed`
/// (`Known.tsx:513`).
pub fn removed_all_toast(removed: usize) -> String {
    let n = removed as f64;
    tn(
        "{n} known vehicle removed",
        "{n} known vehicles removed",
        n,
        Some(&[("n", fmt_number(n))]),
        None,
    )
}

/// The confirm sheet's title (`Known.tsx:505`).
pub fn remove_all_title() -> String {
    t("Remove all known vehicles?", None, None)
}

/// The confirm sheet's red action.
pub fn remove_all_action(count: usize) -> String {
    t(
        "Remove {vehicles}",
        Some(&[("vehicles", plural(count as i64, "vehicle", "vehicles"))]),
        None,
    )
}

/// The text under the remove-all title (`Known.tsx:517-520`), its two
/// paragraphs joined as the one body a confirm has here.
pub fn remove_all_body() -> String {
    let mut body = t(
        "Conrod forgets every car on this page. Your albums and photos stay as they are.",
        None,
        None,
    );
    body.push_str("\n\n");
    body.push_str(&t("This cannot be undone.", None, None));
    body.push(' ');
    body.push_str(&t(
        "You can read the cars from your albums again later.",
        None,
        None,
    ));
    body
}

/// How many cars there are, and how many of them the search leaves.
pub fn count_line(shown: usize, total: usize) -> String {
    if shown == total {
        return plural(total as i64, "vehicle", "vehicles");
    }
    t(
        "{shown} of {vehicles}",
        Some(&[
            ("shown", fmt_number(shown as f64)),
            ("vehicles", plural(total as i64, "vehicle", "vehicles")),
        ]),
        None,
    )
}

/// How many rows are ticked.
pub fn selected_line(count: usize) -> String {
    if count == 0 {
        return String::new();
    }
    t(
        "{count} selected",
        Some(&[("count", fmt_number(count as f64))]),
        None,
    )
}

/// What the merge dialog is about to do with the ticked rows.
pub fn merge_lede(cars: usize) -> String {
    t(
        "These {n} rows become one vehicle. Where they differ, pick what to keep or type it.",
        Some(&[("n", fmt_number(cars as f64))]),
        None,
    )
}

/// The same, when a typed plate turned out to be another row's.
pub fn taken_lede(plate: &str) -> String {
    t(
        "{plate} is in the list already. Make the two one vehicle? Where they differ, pick what to keep or type it.",
        Some(&[("plate", normalise_plate(plate))]),
        None,
    )
}

/// The dialog's primary words (`Known.tsx:150`): the plate upper-cased, or
/// "Merging…" while the engine saves.
pub fn merge_button(plate: &str, submitting: bool) -> String {
    if submitting {
        return t("Merging…", None, None);
    }
    t(
        "Merge into {plate}",
        Some(&[("plate", plate.trim().to_uppercase())]),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn car(plate: &str, make: &str, model: &str) -> KnownVehicle {
        KnownVehicle {
            plate: plate.into(),
            make: make.into(),
            model: model.into(),
            ..KnownVehicle::default()
        }
    }

    fn rows() -> Vec<KnownVehicle> {
        vec![
            car("TSM17", "Ford", "Mustang GT"),
            car("APX88", "Chevrolet", "Camaro ZL1"),
            car("CLB5", "Toyota", "GR Supra"),
        ]
    }

    /// `Known.tsx:193,210`: a typed plate is trimmed and upper-cased before it
    /// becomes the registry's key.
    #[test]
    fn a_plate_is_trimmed_and_upper_cased() {
        assert_eq!(normalise_plate("  tsm17 "), "TSM17");
        assert_eq!(normalise_plate("AbC-123"), "ABC-123");
        assert_eq!(normalise_plate("   "), "");
        assert!(same_plate("tsm17", "TSM17"));
        assert!(!same_plate("TSM17", "TSM18"));
    }

    /// `Known.tsx:270-274`: the needle is trimmed and matched against every
    /// value of the row, so the plate, make, model or team all find it.
    #[test]
    fn the_search_finds_any_column_and_ignores_case() {
        let rows = rows();
        assert_eq!(search_rows(&rows, "").len(), 3);
        assert_eq!(search_rows(&rows, "   ").len(), 3);
        let plate = search_rows(&rows, "tsm");
        assert_eq!(plate.len(), 1);
        assert_eq!(plate[0].plate, "TSM17");
        assert_eq!(search_rows(&rows, "CAMARO")[0].plate, "APX88");
        assert_eq!(search_rows(&rows, "toyota")[0].plate, "CLB5");
        assert!(search_rows(&rows, "porsche").is_empty());
    }

    #[test]
    fn a_row_keeps_its_place_and_a_new_one_goes_in_by_its_plate() {
        let plates =
            |rows: &[KnownVehicle]| rows.iter().map(|row| row.plate.clone()).collect::<Vec<_>>();
        let sorted = in_place(&[], rows());
        assert_eq!(plates(&sorted), ["APX88", "CLB5", "TSM17"]);
        // The first one has just been given another plate.
        let mut shown = sorted;
        shown[0].plate = "ZZ1".into();
        let mut now = rows();
        now[1].plate = "ZZ1".into();
        now.push(car("DD4", "", ""));
        let next = in_place(&shown, now);
        assert_eq!(plates(&next), ["DD4", "ZZ1", "CLB5", "TSM17"]);
        assert_eq!(
            plates(&in_place(&next, vec![car("clb5", "", "")])),
            ["clb5"]
        );
    }

    /// `Known.tsx:196-201`: adding a plate that already exists finds the row,
    /// so the page opens the merge dialog instead of overwriting it.
    #[test]
    fn adding_an_existing_plate_finds_the_row() {
        let rows = rows();
        assert_eq!(
            existing_for_plate(&rows, " apx88 ").map(|r| r.plate.as_str()),
            Some("APX88")
        );
        assert!(existing_for_plate(&rows, "NEW1").is_none());
    }

    /// `Known.tsx:209-224`: an edited plate conflicting with another row opens
    /// the merge dialog; its own plate, any case, is not a conflict.
    #[test]
    fn an_edited_plate_conflicts_with_another_row_only() {
        let rows = rows();
        let conflict = plate_conflict(&rows, "clb5", "TSM17").expect("the Toyota row");
        assert_eq!(conflict.plate, "CLB5");
        assert!(plate_conflict(&rows, "tsm17", "TSM17").is_none());
        assert!(plate_conflict(&rows, "NEW2", "TSM17").is_none());
    }

    #[test]
    fn a_merge_starts_on_the_first_value_there_is() {
        let mut first = car("TSM17", "Ford", "");
        first.colour = "red".into();
        let mut second = car("TSM18", "Ford Performance", "Mustang");
        second.race_number = "C151".into();
        let merged = merge_seed(&[first, second, car("TSM19", "", "Falcon")]);
        assert_eq!(merged.plate, "TSM17");
        assert_eq!(merged.make, "Ford");
        assert_eq!(merged.model, "Mustang");
        assert_eq!(merged.colour, "red");
        assert_eq!(merged.race_number, "C151");
        assert_eq!(merged.driver, "");
    }

    #[test]
    fn a_merge_offers_each_value_once_and_only_where_the_cars_differ() {
        let cars = [
            car("2FK1NH", "Ford", "Ranger"),
            car("2FK1NR", " Ford ", ""),
            car("2FK", "", "Raptor"),
        ];
        assert_eq!(merge_choices(&cars, "plate"), ["2FK1NH", "2FK1NR", "2FK"]);
        assert_eq!(merge_choices(&cars, "model"), ["Ranger", "Raptor"]);
        assert!(merge_choices(&cars, "make").is_empty());
        assert!(merge_choices(&cars, "driver").is_empty());
    }

    /// `Known.tsx:149-150,249`: the record's plate is trimmed and upper-cased
    /// for the save and the button's words; a blank plate cannot be merged.
    #[test]
    fn the_merge_target_is_the_upper_cased_plate() {
        let merged = KnownVehicle {
            plate: "  tsm17 ".into(),
            ..KnownVehicle::default()
        };
        assert_eq!(merge_target(&merged), "TSM17");
        assert!(merge_can_confirm(&merged));
        assert!(!merge_can_confirm(&KnownVehicle {
            plate: "   ".into(),
            ..KnownVehicle::default()
        }));
        assert_eq!(merge_button(" tsm17 ", false), "Merge into TSM17");
        assert_eq!(merge_button("TSM17", true), "Merging…");
    }

    #[test]
    fn a_merge_replaces_every_plate_but_its_own() {
        let cars = [
            car("TSM17", "Ford", "Mustang"),
            car("APX88", "Chevrolet", "Camaro"),
            car("apx88", "", ""),
        ];
        let into = |plate: &str| plan_merge(&cars, &car(plate, "", ""));
        assert_eq!(into("tsm17").target, "TSM17");
        assert_eq!(into("tsm17").replaced, ["APX88"]);
        assert_eq!(into(" M1 ").target, "M1");
        assert_eq!(into(" M1 ").replaced, ["TSM17", "APX88"]);
    }

    /// `Known.tsx:180,203,222,253`: `save_known` gets every field and, when a
    /// plate is renamed, the old one.
    #[test]
    fn a_save_carries_every_field_and_the_old_plate() {
        let mut row = car("TSM17", "Ford", "Mustang GT");
        row.race_number = "103F".into();
        let value = row.to_json(Some("OLD1"));
        assert_eq!(value["plate"], "TSM17");
        assert_eq!(value["make"], "Ford");
        assert_eq!(value["race_number"], "103F");
        assert_eq!(value["driver"], "");
        assert_eq!(value["old_plate"], "OLD1");
        assert!(row.to_json(None).get("old_plate").is_none());
        assert_eq!(KnownVehicle::from_json(&value), row);
    }

    /// The engine's handoff: a race number is free text, so letters survive a
    /// round trip (C151, 103F), never parsed as a number.
    #[test]
    fn race_numbers_keep_their_letters() {
        for number in ["C151", "103F", "911", "12A-7"] {
            let row = KnownVehicle {
                plate: "TSM17".into(),
                race_number: number.into(),
                ..KnownVehicle::default()
            };
            let read = KnownVehicle::from_json(&serde_json::json!({
                "plate": "TSM17",
                "race_number": number,
            }));
            assert_eq!(read.race_number, number);
            assert_eq!(row.to_json(None)["race_number"], number);
        }
    }

    /// `Known.tsx:188,204,223,264,293,318,513`: the toasts join the words React
    /// used, with the plate or the count in them.
    #[test]
    fn the_toasts_join_the_words_react_used() {
        assert_eq!(saved_toast("TSM17"), "TSM17 saved");
        assert_eq!(removed_toast(&["TSM17"]), "TSM17 removed");
        assert_eq!(removed_toast(&["TSM17", "APX88"]), "2 vehicles removed");
        assert_eq!(updated_plate_toast("NEW1"), "Updated plate to NEW1");
        assert_eq!(merged_toast(6, "M1"), "Merged 6 vehicles into M1");
        assert_eq!(imported_toast(1), "Imported 1 vehicle");
        assert_eq!(imported_toast(4), "Imported 4 vehicles");
        assert_eq!(rebuilt_toast(1), "Read 1 vehicle from your albums");
        assert_eq!(rebuilt_toast(12), "Read 12 vehicles from your albums");
        assert_eq!(removed_all_toast(1), "1 known vehicle removed");
        assert_eq!(removed_all_toast(3), "3 known vehicles removed");
    }

    /// `Known.tsx:352-353,506,517-520`: the count line and the remove-all
    /// confirm's words.
    #[test]
    fn the_count_and_the_remove_all_confirm_carry_the_numbers() {
        assert_eq!(count_line(6, 6), "6 vehicles");
        assert_eq!(count_line(1, 1), "1 vehicle");
        assert_eq!(count_line(3, 6), "3 of 6 vehicles");
        assert_eq!(
            (selected_line(0), selected_line(2)),
            (String::new(), "2 selected".into())
        );
        assert_eq!(remove_all_title(), "Remove all known vehicles?");
        assert_eq!(remove_all_action(1), "Remove 1 vehicle");
        assert_eq!(remove_all_action(1234), "Remove 1,234 vehicles");
        assert!(remove_all_body().starts_with(
            "Conrod forgets every car on this page. Your albums and photos stay as they are."
        ));
        assert!(remove_all_body().ends_with(
            "This cannot be undone. You can read the cars from your albums again later."
        ));
    }

    #[test]
    fn the_merge_says_what_it_will_do() {
        assert!(merge_lede(6).starts_with("These 6 rows become one vehicle."));
        assert!(taken_lede("apx88").starts_with("APX88 is in the list already."));
    }
}
