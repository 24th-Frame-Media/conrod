//! What was read on an album's photos, for the Identifications sheet: each
//! subject in words, and those Conrod was least sure of first.

use serde_json::Value;

use crate::entry_check::{entry_note, entry_state, vehicle_name};
use crate::format::capitalised;
use crate::i18n::{fmt_number, t, tn};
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
    /// `confirmed`, `ambiguous`, `not_listed`, or `None` (no list, or no number).
    pub entry: Option<&'static str>,
    pub reviewed: bool,
    pub rejected: bool,
}

/// The fields worth showing for one detection, strongest first, each already a
/// string or `None`.
pub fn read_of(row: &IdentifiedRow) -> ReadRow {
    read_with(row, &attributes_of(row.attributes.as_deref()))
}

fn read_with(row: &IdentifiedRow, attrs: &Attributes) -> ReadRow {
    let number = clean(row.number.as_deref()).or_else(|| text_of(attrs, "race_number"));
    let plate = clean(row.plate.as_deref()).or_else(|| text_of(attrs, "plate"));
    let make = text_of(attrs, "make").or_else(|| text_of(attrs, "group_make"));
    let model = text_of(attrs, "model").or_else(|| text_of(attrs, "group_model"));
    let vehicle = clean(Some(&vehicle_name(make.as_deref(), model.as_deref())));
    let entry = entry_state(attrs);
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
        team: text_of(attrs, "team"),
        driver: text_of(attrs, "driver"),
        colour: text_of(attrs, "colour"),
        confidence,
        entry,
        reviewed: row.reviewed == 1,
        rejected: row.rejected == 1,
    }
}

/// From here up a reading can be taken as it is; below, somebody should look.
const SURE: f64 = 0.8;

/// One subject of the sheet.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reading {
    pub id: i64,
    pub photo: i64,
    pub file: String,
    /// What it is: "#27 Holden Torana SS", "ABC123", "Red and white car".
    pub name: String,
    /// What else was read: "Purple · Manthey · Dick Johnson".
    pub more: String,
    pub confidence: f64,
    /// How sure Conrod is of it, "90%", or that the entry list does not have it.
    /// Empty where nobody said.
    pub sure: String,
    /// Why somebody should look at it; empty when nobody has to.
    pub doubt: String,
    pub accepted: bool,
    /// Its close-up, and the whole photo for one without.
    pub crop: String,
    pub thumb: String,
}

impl Reading {
    fn of(row: &IdentifiedRow) -> Reading {
        let attrs = attributes_of(row.attributes.as_deref());
        let read = read_with(row, &attrs);
        let colour = read.colour.filter(|colour| colour != "multi");
        let number = read.number.map(|number| format!("#{number}"));
        let named = [number, read.vehicle]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        let (name, mut more) = if !named.is_empty() {
            (named, vec![colour.as_deref().map(capitalised), read.plate])
        } else if let Some(plate) = read.plate {
            (plate, vec![colour.as_deref().map(capitalised)])
        } else {
            let kind = text_of(&attrs, "kind").or_else(|| clean(Some(&row.cls)));
            let seen = [colour, kind]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ");
            (capitalised(&seen), vec![livery(&attrs)])
        };
        more.extend([read.team, read.driver]);
        let share = (read.confidence * 100.0).round() as i64;
        let (sure, doubt) = match entry_note(&attrs) {
            Some(note) if note.kind == "not_listed" => (t("Not listed", None, None), note.title),
            Some(note) if note.kind == "ambiguous" => (note.label, note.title),
            _ if read.confidence < SURE => (
                if share > 0 {
                    format!("{share}%")
                } else {
                    String::new()
                },
                t(
                    "Conrod is not sure of this one. Look at it before you accept it.",
                    None,
                    None,
                ),
            ),
            _ => (format!("{share}%"), String::new()),
        };
        Reading {
            id: row.id,
            photo: row.image_id,
            file: row
                .frame_path
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default()
                .to_string(),
            name: if name.is_empty() {
                t("Nothing readable", None, None)
            } else {
                name
            },
            more: more.into_iter().flatten().collect::<Vec<_>>().join(" · "),
            confidence: read.confidence,
            sure,
            doubt,
            accepted: read.reviewed,
            crop: row.crop_path.clone().unwrap_or_default(),
            thumb: row.frame_thumb.clone().unwrap_or_default(),
        }
    }
}

/// Two of the words on a car that has no other name.
fn livery(attrs: &Attributes) -> Option<String> {
    let words = attrs.get("sponsors").and_then(Value::as_array)?;
    let words = words.iter().filter_map(|word| clean(word.as_str())).take(2);
    clean(Some(&words.collect::<Vec<_>>().join(" · ")))
}

/// The subjects of an album: those nobody has accepted first, and of them the
/// least certain ones.
pub fn readings(rows: &[IdentifiedRow]) -> Vec<Reading> {
    let mut list: Vec<Reading> = rows.iter().map(Reading::of).collect();
    list.sort_by(|a, b| (a.accepted.cmp(&b.accepted)).then(a.confidence.total_cmp(&b.confidence)));
    list
}

/// The same subjects read again while they are on the wall: each keeps its
/// place, and what is new comes after them.
pub fn in_place(before: &[Reading], mut now: Vec<Reading>) -> Vec<Reading> {
    let place: std::collections::HashMap<i64, usize> = before
        .iter()
        .enumerate()
        .map(|(at, reading)| (reading.id, at))
        .collect();
    now.sort_by_key(|reading| place.get(&reading.id).copied().unwrap_or(usize::MAX));
    now
}

/// "Bathurst · 26 subjects read", and that Conrod is still at it.
pub fn lede(album: &str, read: usize, at_work: bool) -> String {
    let n = Some(&[("n", fmt_number(read as f64))][..]);
    let read = if at_work {
        tn(
            "{n} subject read so far",
            "{n} subjects read so far",
            read as f64,
            n,
            None,
        )
    } else {
        tn(
            "{n} subject read",
            "{n} subjects read",
            read as f64,
            n,
            None,
        )
    };
    if album.is_empty() {
        read
    } else {
        format!("{album} · {read}")
    }
}

/// The two views of the wall and how many subjects each has.
pub fn view_labels(open: usize, all: usize) -> [String; 2] {
    let label = |key, n: usize| t(key, Some(&[("n", fmt_number(n as f64))]), None);
    [label("To check {n}", open), label("All {n}", all)]
}

/// How many are ticked of those that can be.
pub fn ticked_line(on: usize, open: usize) -> String {
    let count = |n: usize| fmt_number(n as f64);
    if on < open {
        let some = [("on", count(on)), ("n", count(open))];
        return t("{on} of {n} selected", Some(&some), None);
    }
    tn(
        "{n} subject selected",
        "{n} subjects selected",
        open as f64,
        Some(&[("n", count(open))]),
        None,
    )
}

/// "Accept 22"
pub fn action(ticked: usize) -> String {
    match ticked {
        0 => t("Accept", None, None),
        n => t("Accept {n}", Some(&[("n", fmt_number(n as f64))]), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(attributes: Value) -> IdentifiedRow {
        IdentifiedRow {
            cls: "car".into(),
            attributes: Some(attributes.to_string()),
            ..IdentifiedRow::default()
        }
    }

    fn row() -> IdentifiedRow {
        IdentifiedRow {
            number: Some("23".into()),
            plate: Some("MNT911".into()),
            number_conf: Some(0.9),
            plate_conf: Some(0.8),
            ..read(json!({
                "make": "Porsche",
                "model": "911 GT3 R",
                "team": "Manthey",
                "driver": "Dick Johnson",
                "colour": "green and yellow",
                "vlm_conf": 0.95
            }))
        }
    }

    #[test]
    fn attributes_survive_bad_json_and_missing_values() {
        assert!(attributes_of(Some("")).is_empty());
        assert!(attributes_of(Some("{not json")).is_empty());
        assert!(attributes_of(None).is_empty());
        assert_eq!(
            attributes_of_json(&json!({"a": 1}))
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
        assert_eq!(read_of(&IdentifiedRow::default()).vehicle, None);
    }

    #[test]
    fn a_subject_has_the_name_the_rest_of_the_app_gives_it() {
        let said = |row: &IdentifiedRow| {
            let reading = Reading::of(row);
            (reading.name, reading.more)
        };
        let words = |name: &str, more: &str| (name.to_string(), more.to_string());
        assert_eq!(
            said(&row()),
            words(
                "#23 Porsche 911 GT3 R",
                "Green and yellow · MNT911 · Manthey · Dick Johnson"
            )
        );
        let plate = IdentifiedRow {
            plate: Some("ABC123".into()),
            ..read(json!({"colour": "red"}))
        };
        assert_eq!(said(&plate), words("ABC123", "Red"));
        // Without a name it is what it looks like, with words from its sides.
        let livery = json!({
            "kind": "truck", "colour": "red and yellow", "sponsors": ["MAKE IT SUPER", " ", "Penrite", "VICTA"]
        });
        assert_eq!(
            said(&read(livery)),
            words("Red and yellow truck", "MAKE IT SUPER · Penrite")
        );
        assert_eq!(said(&read(json!({"colour": "multi"}))), words("Car", ""));
        assert_eq!(
            said(&IdentifiedRow::default()),
            words("Nothing readable", "")
        );
    }

    #[test]
    fn what_nobody_is_sure_of_says_why_and_comes_first() {
        let of = |id: i64, conf: f64, reviewed: i64, entry: Value| IdentifiedRow {
            id,
            number: Some("5".into()),
            number_conf: Some(conf),
            reviewed,
            ..read(json!({ "entry": entry }))
        };
        let list = readings(&[
            of(1, 0.9, 1, Value::Null),
            of(2, 0.9, 0, Value::Null),
            of(3, 0.7, 0, Value::Null),
            of(4, 0.95, 0, json!("not_listed")),
            of(5, 0.8, 0, json!("confirmed")),
            of(6, 0.8, 0, Value::Null),
        ]);
        let ids: Vec<i64> = list.iter().map(|reading| reading.id).collect();
        assert_eq!(
            ids,
            [4, 3, 5, 6, 2, 1],
            "ties stay as the photos were taken"
        );
        let sure: Vec<&str> = list.iter().map(|reading| reading.sure.as_str()).collect();
        assert_eq!(sure, ["Not listed", "70%", "80%", "80%", "90%", "90%"]);
        assert!(list[0]
            .doubt
            .starts_with("This number is not in the entry list"));
        assert!(list[1].doubt.starts_with("Conrod is not sure"));
        assert!(list[2..].iter().all(|reading| reading.doubt.is_empty()));
        assert!(list[5].accepted);
        assert_eq!(
            Reading::of(&IdentifiedRow::default()).sure,
            "",
            "nobody said"
        );
    }

    #[test]
    fn subjects_read_again_stay_where_they_are() {
        let of = |id: i64, confidence: f64| Reading {
            id,
            confidence,
            ..Reading::default()
        };
        let before = [of(4, 0.5), of(2, 0.9)];
        let now = in_place(
            &before,
            vec![of(9, 0.3), of(2, 0.4), of(4, 0.95), of(7, 0.6)],
        );
        let ids: Vec<i64> = now.iter().map(|reading| reading.id).collect();
        assert_eq!(ids, [4, 2, 9, 7]);
        assert_eq!(now[1].confidence, 0.4, "with what was read now");
    }

    #[test]
    fn the_words_around_the_wall_count_the_subjects() {
        assert_eq!(lede("Bathurst", 1, false), "Bathurst · 1 subject read");
        assert_eq!(
            lede("Bathurst", 1200, true),
            "Bathurst · 1,200 subjects read so far"
        );
        assert_eq!(lede("", 3, false), "3 subjects read");
        assert_eq!(view_labels(263, 1285), ["To check 263", "All 1,285"]);
        assert_eq!(ticked_line(3, 26), "3 of 26 selected");
        assert_eq!(ticked_line(26, 26), "26 subjects selected");
        assert_eq!(action(0), "Accept");
        assert_eq!(action(22), "Accept 22");
    }
}
