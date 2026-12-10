//! The Known vehicles table's own rules: the plate normalisation, the search,
//! the add form's duplicate and conflict checks, and the merge dialog's
//! choices and delete plan. React's `frontend/src/screens/Known.tsx` is the
//! reference and every function cites the lines it ports; the Slint page only
//! draws these answers.
//!
//! The engine stores the registry in `known_vehicles` (plate is the key, all
//! fields optional). This module never touches the engine: it reads the rows
//! the `known` command returned and says what the page should do next.

use serde_json::{Map, Value};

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

/// The dialog opens on the first value either car has, A before B
/// (`Known.tsx:65-71`).
pub fn merge_seed(a: &KnownVehicle, b: &KnownVehicle) -> KnownVehicle {
    let mut merged = KnownVehicle::default();
    for key in ALL_FIELDS {
        let value = if !a.get(key).is_empty() {
            a.get(key)
        } else {
            b.get(key)
        };
        merged.set(key, value);
    }
    merged
}

/// Which of the two choice buttons is the active one: the merged value equals
/// that car's trimmed value, and the car has one; B is not active when both
/// cars agree (`Known.tsx:113,124`).
pub fn choice_marks(a_value: &str, b_value: &str, current: &str) -> (bool, bool) {
    let a = a_value.trim();
    let b = b_value.trim();
    let current = current.trim();
    let a_active = !a.is_empty() && current == a;
    let b_active = !b.is_empty() && b != a && current == b;
    (a_active, b_active)
}

/// The words under an A/B choice button: the trimmed value, or "None"
/// (`Known.tsx:119,130`).
pub fn choice_words(value: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        t("None", None, None)
    } else {
        value.to_string()
    }
}

/// The tip over a choice button (`Known.tsx:116,127`): the car's plate when it
/// has a value, otherwise "No value".
pub fn choice_title(plate: &str, value: &str) -> String {
    if value.trim().is_empty() {
        t("No value", None, None)
    } else {
        t(
            "Keep {plate}’s value",
            Some(&[("plate", plate.to_string())]),
            None,
        )
    }
}

/// The merged plate the record is saved under (`Known.tsx:249`).
pub fn merge_target(merged: &KnownVehicle) -> String {
    normalise_plate(&merged.plate)
}

/// A merge needs a plate (`Known.tsx:149`).
pub fn merge_can_confirm(merged: &KnownVehicle) -> bool {
    !merged.plate.trim().is_empty()
}

/// What `executeMerge` does after the save (`Known.tsx:246-268`): the plate it
/// saves, and the old plates to delete because they are not that plate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergePlan {
    pub target: String,
    pub deletes: Vec<String>,
}

pub fn plan_merge(a: &KnownVehicle, b: &KnownVehicle, merged: &KnownVehicle) -> MergePlan {
    let target = merge_target(merged);
    let mut deletes = Vec::new();
    if a.plate.to_uppercase() != target {
        deletes.push(a.plate.clone());
    }
    if b.plate.to_uppercase() != target {
        deletes.push(b.plate.clone());
    }
    MergePlan { target, deletes }
}

// ── the page's words ────────────────────────────────────────────────

/// `{plate} saved` (`Known.tsx:204`).
pub fn saved_toast(plate: &str) -> String {
    t("{plate} saved", Some(&[("plate", plate.to_string())]), None)
}

/// `{plate} removed` (`Known.tsx:188`).
pub fn removed_toast(plate: &str) -> String {
    t(
        "{plate} removed",
        Some(&[("plate", plate.to_string())]),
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

/// `Merged A and B into T` (`Known.tsx:264`).
pub fn merged_toast(first: &str, second: &str, target: &str) -> String {
    t(
        "Merged {first} and {second} into {target}",
        Some(&[
            ("first", first.to_string()),
            ("second", second.to_string()),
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

/// `Built registry from 1 subject` / `... {n} subjects` (`Known.tsx:318`).
pub fn rebuilt_toast(written: usize) -> String {
    let n = written as f64;
    tn(
        "Built registry from 1 subject",
        "Built registry from {n} subjects",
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

/// The catalogue bar's count: `{n} known vehicle(s)` (`Settings.tsx:405`).
pub fn count_title(total: usize) -> String {
    let n = total as f64;
    tn(
        "{n} known vehicle",
        "{n} known vehicles",
        n,
        Some(&[("n", fmt_number(n))]),
        None,
    )
}

/// The confirm sheet's title (`Known.tsx:505`).
pub fn remove_all_title() -> String {
    t("Remove all known vehicles?", None, None)
}

/// The confirm sheet's red action: `Remove {count} vehicles`
/// (`Known.tsx:506`); React keeps the plural even for one.
pub fn remove_all_action(count: usize) -> String {
    t(
        "Remove {count} vehicles",
        Some(&[("count", fmt_number(count as f64))]),
        None,
    )
}

/// The text under the remove-all title (`Known.tsx:517-520`), its two
/// paragraphs joined as the one body a confirm has here.
pub fn remove_all_body() -> String {
    let mut body = t(
        "This clears the reusable vehicle registry. Albums, photographs, culling results and manually written metadata are not changed.",
        None,
        None,
    );
    body.push_str("\n\n");
    body.push_str(&t("This cannot be undone.", None, None));
    body.push(' ');
    body.push_str(&t(
        "You can rebuild the registry from your albums later.",
        None,
        None,
    ));
    body
}

/// `{shown} of {rows} vehicles`, with the row count's own plural
/// (`Known.tsx:352-353`).
pub fn count_sentence(shown: usize, total: usize) -> String {
    let (shown, rest) = count_parts(shown, total);
    format!("{shown} {rest}")
}

/// The count line's two halves, because the page sets the shown number in the
/// brighter ink (`Known.tsx:352`).
pub fn count_parts(shown: usize, total: usize) -> (String, String) {
    let noun = if total == 1 {
        t("vehicle", None, None)
    } else {
        t("vehicles", None, None)
    };
    (
        fmt_number(shown as f64),
        format!(
            "{} {} {}",
            t("of", None, None),
            fmt_number(total as f64),
            noun
        ),
    )
}

/// The banner while a second car is being picked (`Known.tsx:336-337`).
pub fn merge_banner(plate: &str) -> String {
    format!(
        "{} {}{} {} {}",
        t("Merging from", None, None),
        plate,
        t(". Click", None, None),
        t("\"Merge with this\"", None, None),
        t("on another vehicle to combine.", None, None)
    )
}

/// The dialog's sub-line: `Merging A and B. Pick which values to keep or edit
/// them directly.` (`Known.tsx:94-96`).
pub fn merge_subtitle(a_plate: &str, b_plate: &str) -> String {
    format!(
        "{} {} {} {}{}",
        t("Merging", None, None),
        a_plate,
        t("and", None, None),
        b_plate,
        t(
            ". Pick which values to keep or edit them directly.",
            None,
            None
        )
    )
}

/// A merged field's placeholder (`Known.tsx:138`).
pub fn merge_placeholder(key: &str) -> String {
    t("Merged {field}", Some(&[("field", field_label(key))]), None)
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

    /// `Known.tsx:65-71`: the merged record starts on A's value, then B's, then
    /// empty, and A's plate wins when both have one.
    #[test]
    fn the_merge_seed_prefers_a_then_b_then_nothing() {
        let a = KnownVehicle {
            plate: "TSM17".into(),
            make: "Ford".into(),
            model: String::new(),
            colour: "red".into(),
            ..KnownVehicle::default()
        };
        let b = KnownVehicle {
            plate: "TSM18".into(),
            make: "Ford Performance".into(),
            model: "Mustang".into(),
            colour: String::new(),
            race_number: "C151".into(),
            ..KnownVehicle::default()
        };
        let merged = merge_seed(&a, &b);
        assert_eq!(merged.plate, "TSM17");
        assert_eq!(merged.make, "Ford");
        assert_eq!(merged.model, "Mustang");
        assert_eq!(merged.colour, "red");
        assert_eq!(merged.race_number, "C151");
        assert_eq!(merged.driver, "");
    }

    /// `Known.tsx:113,124`: a choice is active when the merged value equals
    /// that car's trimmed value; B is inactive when both cars agree.
    #[test]
    fn the_choice_buttons_mark_the_value_they_hold() {
        assert_eq!(
            choice_marks("Ford", "Ford Performance", "Ford"),
            (true, false)
        );
        assert_eq!(
            choice_marks("Ford", "Ford Performance", "Ford Performance"),
            (false, true)
        );
        assert_eq!(choice_marks("Ford", "Ford", "Ford"), (true, false));
        // An empty car never marks a button, and neither does an empty field.
        assert_eq!(choice_marks("", "Mustang", ""), (false, false));
        assert_eq!(choice_marks("", "", "x"), (false, false));
        // The page trims the values it compares, so a padded field still marks.
        assert_eq!(choice_marks(" Ford ", "Chevrolet", "Ford"), (true, false));
    }

    /// `Known.tsx:119,130,116,127`: the words in and over a choice.
    #[test]
    fn a_choice_shows_the_value_or_none_and_names_the_car() {
        assert_eq!(choice_words(" Mustang "), "Mustang");
        assert_eq!(choice_words("  "), "None");
        assert_eq!(choice_title("TSM17", "Ford"), "Keep TSM17’s value");
        assert_eq!(choice_title("TSM17", " "), "No value");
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

    /// `Known.tsx:246-268`: after saving the merged record, the old plates are
    /// deleted unless they already are the target.
    #[test]
    fn a_merge_deletes_only_the_plates_that_are_not_the_target() {
        let a = car("TSM17", "Ford", "Mustang");
        let b = car("APX88", "Chevrolet", "Camaro");
        let into_a = plan_merge(
            &a,
            &b,
            &KnownVehicle {
                plate: "tsm17".into(),
                ..KnownVehicle::default()
            },
        );
        assert_eq!(into_a.target, "TSM17");
        assert_eq!(into_a.deletes, vec!["APX88".to_string()]);

        let new = plan_merge(
            &a,
            &b,
            &KnownVehicle {
                plate: " M1 ".into(),
                ..KnownVehicle::default()
            },
        );
        assert_eq!(new.target, "M1");
        assert_eq!(new.deletes, vec!["TSM17".to_string(), "APX88".to_string()]);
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
        assert_eq!(removed_toast("TSM17"), "TSM17 removed");
        assert_eq!(updated_plate_toast("NEW1"), "Updated plate to NEW1");
        assert_eq!(
            merged_toast("TSM17", "APX88", "M1"),
            "Merged TSM17 and APX88 into M1"
        );
        assert_eq!(imported_toast(1), "Imported 1 vehicle");
        assert_eq!(imported_toast(4), "Imported 4 vehicles");
        assert_eq!(rebuilt_toast(1), "Built registry from 1 subject");
        assert_eq!(rebuilt_toast(12), "Built registry from 12 subjects");
        assert_eq!(removed_all_toast(1), "1 known vehicle removed");
        assert_eq!(removed_all_toast(3), "3 known vehicles removed");
    }

    /// `Known.tsx:352-353,506,517-520`: the count line and the remove-all
    /// confirm's words.
    #[test]
    fn the_count_and_the_remove_all_confirm_carry_the_numbers() {
        assert_eq!(count_sentence(6, 6), "6 of 6 vehicles");
        assert_eq!(count_sentence(1, 1), "1 of 1 vehicle");
        assert_eq!(
            count_parts(3, 6),
            ("3".to_string(), "of 6 vehicles".to_string())
        );
        assert_eq!(count_title(1), "1 known vehicle");
        assert_eq!(count_title(6), "6 known vehicles");
        assert_eq!(remove_all_title(), "Remove all known vehicles?");
        assert_eq!(remove_all_action(1), "Remove 1 vehicles");
        assert_eq!(remove_all_action(1234), "Remove 1,234 vehicles");
        assert!(remove_all_body().starts_with(
            "This clears the reusable vehicle registry. Albums, photographs, culling results and manually written metadata are not changed."
        ));
        assert!(remove_all_body().ends_with(
            "This cannot be undone. You can rebuild the registry from your albums later."
        ));
    }

    /// `Known.tsx:94-96,336-337`: the dialog's and the banner's sentences.
    #[test]
    fn the_merge_sentences_name_both_cars() {
        assert_eq!(
            merge_subtitle("TSM17", "APX88"),
            "Merging TSM17 and APX88. Pick which values to keep or edit them directly."
        );
        assert_eq!(
            merge_banner("TSM17"),
            "Merging from TSM17. Click \"Merge with this\" on another vehicle to combine."
        );
        assert_eq!(merge_placeholder("race_number"), "Merged Race number");
    }
}
