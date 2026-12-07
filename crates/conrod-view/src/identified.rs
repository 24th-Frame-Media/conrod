//! The identifications list: what a detection was read as, in plain words.
//!
//! Port of `frontend/src/lib/identified.mjs`. The row is the engine's
//! `identified` payload row; the attributes are its JSON text column.

use serde_json::Value;

use crate::entry_check::{entry_state, vehicle_name};
use crate::types::{Attributes, IdentifiedRow};

/// Parse the `attributes` column (a JSON string) without throwing; missing or
/// bad JSON is an empty object.
pub fn attributes_of(raw: Option<&str>) -> Attributes {
    let Some(raw) = raw.filter(|raw| !raw.trim().is_empty()) else {
        return Attributes::new();
    };
    match serde_json::from_str::<Value>(raw) {
        Ok(value) => attributes_of_json(&value),
        Err(_) => Attributes::new(),
    }
}

/// The object an already-parsed attribute value carries; an array or scalar is
/// not an attribute row and reads as empty.
pub fn attributes_of_json(value: &Value) -> Attributes {
    match value {
        Value::Object(map) => map.clone(),
        _ => Attributes::new(),
    }
}

fn clean(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn text_of(attrs: &Attributes, key: &str) -> Option<String> {
    clean(attrs.get(key).and_then(Value::as_str))
}

fn number_of(value: Option<f64>) -> f64 {
    value.filter(|value| value.is_finite()).unwrap_or(0.0)
}

/// The fields worth showing for one detection, strongest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReadRow {
    pub number: Option<String>,
    pub plate: Option<String>,
    pub vehicle: Option<String>,
    pub team: Option<String>,
    pub driver: Option<String>,
    pub colour: Option<String>,
    pub confidence: f64,
    /// `confirmed`, `not_listed`, or `None` (no list, or no number).
    pub entry: Option<&'static str>,
    pub reviewed: bool,
    pub rejected: bool,
    pub person: Option<String>,
}

/// The fields worth showing for one detection, strongest first, each already a
/// string or `None`.
pub fn read_of(row: &IdentifiedRow) -> ReadRow {
    let attrs = attributes_of(row.attributes.as_deref());
    let number = clean(row.number.as_deref()).or_else(|| text_of(&attrs, "race_number"));
    let plate = clean(row.plate.as_deref()).or_else(|| text_of(&attrs, "plate"));
    let make = text_of(&attrs, "make").or_else(|| text_of(&attrs, "group_make"));
    let model = text_of(&attrs, "model").or_else(|| text_of(&attrs, "group_model"));
    let vehicle = {
        let name = vehicle_name(make.as_deref(), model.as_deref());
        if name.is_empty() {
            None
        } else {
            Some(name)
        }
    };
    let entry = entry_state(&attrs);
    let read = number_of(row.number_conf)
        .max(number_of(row.plate_conf))
        .max(number_of(attrs.get("vlm_conf").and_then(Value::as_f64)));
    // A number the entry list does not have is never shown as a near-certain read.
    let confidence = if entry == Some("not_listed") {
        read.min(0.5)
    } else {
        read
    };
    ReadRow {
        number,
        plate,
        vehicle,
        team: text_of(&attrs, "team"),
        driver: text_of(&attrs, "driver"),
        colour: text_of(&attrs, "colour"),
        confidence,
        entry,
        reviewed: row.reviewed == 1,
        rejected: row.rejected == 1,
        person: text_of(&attrs, "person_name").or_else(|| text_of(&attrs, "name")),
    }
}

/// "No. 23 · MNT911 · Manthey · Dick Johnson" — the one line the list shows
/// under the frame name.
pub fn summary_of(row: &IdentifiedRow) -> String {
    let read = read_of(row);
    let parts: Vec<String> = [
        read.number.map(|number| format!("No. {number}")),
        read.plate,
        read.vehicle,
        read.team,
        read.driver,
        read.person,
    ]
    .into_iter()
    .flatten()
    .collect();
    if !parts.is_empty() {
        return parts.join(" · ");
    }
    // A livery with no number or plate still has words worth showing.
    let attrs = attributes_of(row.attributes.as_deref());
    let words: Vec<String> = match attrs.get("text") {
        Some(Value::Array(text)) => text
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|word| !word.is_empty())
            .take(2)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    };
    if words.is_empty() {
        "Nothing readable".to_string()
    } else {
        words.join(" · ")
    }
}

/// Counts for the header: how much is done, and how much still needs a look.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub total: usize,
    pub reviewed: usize,
    pub unreviewed: usize,
    pub rejected: usize,
}

/// Counts for the header, skipping the rows a filter left empty.
pub fn counts_of<'a>(rows: impl IntoIterator<Item = Option<&'a IdentifiedRow>>) -> Counts {
    let list: Vec<&IdentifiedRow> = rows.into_iter().flatten().collect();
    let reviewed = list.iter().filter(|row| row.reviewed == 1).count();
    Counts {
        total: list.len(),
        reviewed,
        unreviewed: list.len() - reviewed,
        rejected: list.iter().filter(|row| row.rejected == 1).count(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> IdentifiedRow {
        IdentifiedRow {
            number: Some("23".into()),
            plate: Some("MNT911".into()),
            number_conf: Some(0.9),
            plate_conf: Some(0.8),
            reviewed: 0,
            attributes: Some(
                serde_json::to_string(&serde_json::json!({
                    "make": "Porsche",
                    "model": "911 GT3 R",
                    "team": "Manthey",
                    "driver": "Dick Johnson",
                    "vlm_conf": 0.95
                }))
                .unwrap(),
            ),
            ..IdentifiedRow::default()
        }
    }

    #[test]
    fn attributes_survive_bad_json_and_missing_values() {
        assert!(attributes_of(Some("")).is_empty());
        assert!(attributes_of(Some("{not json")).is_empty());
        assert!(attributes_of(None).is_empty());
        assert_eq!(
            attributes_of_json(&serde_json::json!({"a": 1}))
                .get("a")
                .and_then(Value::as_i64),
            Some(1)
        );
        assert!(attributes_of(Some("[1,2]")).is_empty());
    }

    #[test]
    fn the_read_fields_come_from_the_row_first_then_the_attributes() {
        let read = read_of(&row());
        assert_eq!(read.number.as_deref(), Some("23"));
        assert_eq!(read.plate.as_deref(), Some("MNT911"));
        assert_eq!(read.vehicle.as_deref(), Some("Porsche 911 GT3 R"));
        assert_eq!(read.team.as_deref(), Some("Manthey"));
        assert_eq!(read.driver.as_deref(), Some("Dick Johnson"));
        assert_eq!(read.confidence, 0.95);
        assert!(!read.reviewed);
        assert_eq!(
            read_of(&IdentifiedRow {
                attributes: Some("{}".into()),
                ..IdentifiedRow::default()
            })
            .vehicle,
            None
        );
    }

    #[test]
    fn the_one_line_summary_skips_what_is_not_there() {
        assert_eq!(
            summary_of(&row()),
            "No. 23 · MNT911 · Porsche 911 GT3 R · Manthey · Dick Johnson"
        );
        assert_eq!(
            summary_of(&IdentifiedRow {
                attributes: Some("{}".into()),
                ..IdentifiedRow::default()
            }),
            "Nothing readable"
        );
        assert_eq!(
            summary_of(&IdentifiedRow {
                plate: Some("ABC123".into()),
                attributes: Some("{}".into()),
                ..IdentifiedRow::default()
            }),
            "ABC123"
        );
        // A livery with no number still shows its words.
        assert_eq!(
            summary_of(&IdentifiedRow {
                attributes: Some(
                    serde_json::to_string(&serde_json::json!({
                        "kind": "car",
                        "text": ["PIRTEK", "TOURINGCAR", "THIRD"]
                    }))
                    .unwrap()
                ),
                ..IdentifiedRow::default()
            }),
            "PIRTEK · TOURINGCAR"
        );
    }

    #[test]
    fn counts_say_how_much_still_needs_a_look() {
        let done = IdentifiedRow {
            reviewed: 1,
            ..IdentifiedRow::default()
        };
        let rejected = IdentifiedRow {
            reviewed: 1,
            rejected: 1,
            ..IdentifiedRow::default()
        };
        let counts = counts_of([Some(&row()), Some(&done), Some(&rejected), None]);
        assert_eq!(counts.total, 3, "a missing row is not a row");
        assert_eq!(counts.reviewed, 2);
        assert_eq!(counts.unreviewed, 1);
        assert_eq!(counts.rejected, 1);
    }
}
