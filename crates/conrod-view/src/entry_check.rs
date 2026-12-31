//! How a subject's read stands against the album's entry list, in plain words.
//!
//! Port of `frontend/src/lib/entryCheck.mjs`. The engine reconciles every
//! subject with the imported entry list (`conrod_core::reconcile`): a listed
//! number takes the entry's make, model, team and drivers and keeps the model's
//! own read as `read_*`; a number the list does not have is marked
//! `not_listed` and its confidence is capped; a number the list has for more
//! than one car or driver is marked `ambiguous`. This module turns those marks
//! into words.

use std::collections::HashMap;

use crate::i18n::t;
use crate::types::Attributes;

/// A string attribute, trimmed; empty and non-strings read as absent.
pub fn text_of(attrs: &Attributes, key: &str) -> Option<String> {
    let value = attrs.get(key)?.as_str()?.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn text(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// The model string without the make in front of it ("Chevrolet Chevelle" next
/// to a make of "Chevrolet" is "Chevelle").
pub fn model_without_make(make: Option<&str>, model: Option<&str>) -> Option<String> {
    let model = text(model)?;
    let Some(make) = text(make) else {
        return Some(model);
    };
    if model.to_lowercase() == make.to_lowercase() {
        return None;
    }
    if let Some(head) = model.get(..make.len()) {
        if head.to_lowercase() == make.to_lowercase() {
            let rest = &model[make.len()..];
            if rest
                .chars()
                .next()
                .is_some_and(|first| !first.is_alphanumeric())
            {
                let stripped = rest.trim_start_matches(|c: char| !c.is_alphanumeric());
                return if stripped.is_empty() {
                    None
                } else {
                    Some(stripped.to_string())
                };
            }
        }
    }
    Some(model)
}

/// "Make Model", with the make said once even when the model repeats it.
pub fn vehicle_name(make: Option<&str>, model: Option<&str>) -> String {
    [text(make), model_without_make(make, model)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ")
}

/// `confirmed`, `ambiguous`, `not_listed`, or `None` (no list, or no number).
pub fn entry_state(attrs: &Attributes) -> Option<&'static str> {
    match attrs.get("entry").and_then(|entry| entry.as_str()) {
        Some("confirmed") => Some("confirmed"),
        Some("ambiguous") => Some("ambiguous"),
        Some("not_listed") => Some("not_listed"),
        _ => None,
    }
}

/// Whether the entry list filled this subject without the vision model being asked.
pub fn fast_path_taken(attrs: &Attributes) -> bool {
    attrs.get("fast_path") == Some(&serde_json::Value::Bool(true))
}

/// The plain words for one stored fast-path refusal code. Unknown codes have
/// no words: a raw code must never reach the page.
fn fast_path_reason(code: &str) -> Option<&'static str> {
    Some(match code {
        "off" => "the fast path is off",
        "hand_edited" => "the subject was edited by hand",
        "no_number" => "no number was read",
        "whole_crop_off_track" => "the number came from loose text",
        "low_confidence" => "the number read was not sure enough",
        "not_listed" => "the number is not in the entry list",
        "no_car" => "the entry lists no car",
        "ambiguous" => "the number is listed more than once",
        "conflict" => "an earlier reading disagreed with the entry",
        _ => return None,
    })
}

/// Why the vision model was asked although an entry list was loaded; `None`
/// when it was not asked by the fast path's refusal, or no reason was stored.
pub fn fast_path_why(attrs: &Attributes) -> Option<String> {
    if attrs.get("fast_path") != Some(&serde_json::Value::Bool(false)) {
        return None;
    }
    let code = text_of(attrs, "fast_path_why")?;
    let why = fast_path_reason(&code)?;
    Some(t(
        "Vision model asked: {why}.",
        Some(&[("why", t(why, None, None))]),
        None,
    ))
}

/// The fields where the model's read contradicted the entry list.
pub fn entry_conflicts(attrs: &Attributes) -> Vec<String> {
    match attrs.get("entry_conflict") {
        Some(serde_json::Value::Array(fields)) => fields
            .iter()
            .filter_map(|field| field.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

/// The car as the model read it, before the entry list filled it in.
pub fn read_vehicle(attrs: &Attributes) -> String {
    let make = if attrs.contains_key("read_make") {
        text_of(attrs, "read_make")
    } else {
        text_of(attrs, "make")
    };
    let model = if attrs.contains_key("read_model") {
        text_of(attrs, "read_model")
    } else {
        text_of(attrs, "model")
    };
    vehicle_name(make.as_deref(), model.as_deref())
}

/// What the model read for one field, when the entry list replaced it with
/// something else; else `None`.
pub fn read_alternative(attrs: &Attributes, field: &str) -> Option<String> {
    if !entry_conflicts(attrs).iter().any(|known| known == field) {
        return None;
    }
    text_of(attrs, &format!("read_{field}"))
}

/// The small note beside a subject.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryNote {
    /// `confirmed`, `conflict`, `ambiguous` or `not_listed`.
    pub kind: &'static str,
    /// The badge.
    pub label: String,
    /// The tooltip.
    pub title: String,
}

/// The note beside a subject, or `None` when there is no entry list to check against.
pub fn entry_note(attrs: &Attributes) -> Option<EntryNote> {
    let state = entry_state(attrs);
    if state == Some("not_listed") {
        return Some(EntryNote {
            kind: "not_listed",
            label: t("Not in the entry list", None, None),
            title: t(
                "This number is not in the entry list, so the read is unsure. Check it, or correct the number.",
                None,
                None,
            ),
        });
    }
    if state == Some("ambiguous") {
        return Some(EntryNote {
            kind: "ambiguous",
            label: t("Listed more than once", None, None),
            title: t(
                "The entry list has this number for more than one car or driver. Set the album's entry list group or class, or type the driver yourself.",
                None,
                None,
            ),
        });
    }
    if state != Some("confirmed") {
        return None;
    }
    let conflicts = entry_conflicts(attrs);
    if conflicts
        .iter()
        .any(|field| field == "make" || field == "model")
    {
        let read = read_vehicle(attrs);
        return Some(EntryNote {
            kind: "conflict",
            label: t("Entry list", None, None),
            title: if read.is_empty() {
                t("Car from the entry list.", None, None)
            } else {
                t(
                    "Car from the entry list. The model read it as {read}.",
                    Some(&[("read", read)]),
                    None,
                )
            },
        });
    }
    if fast_path_taken(attrs) {
        return Some(EntryNote {
            kind: "confirmed",
            label: t("Entry list", None, None),
            title: t(
                "Read from the number alone and filled from the entry list. The vision model was not asked.",
                None,
                None,
            ),
        });
    }
    if let Some(why) = fast_path_why(attrs) {
        return Some(EntryNote {
            kind: "confirmed",
            label: t("Entry list", None, None),
            title: t(
                "Confirmed by the entry list. {why}",
                Some(&[("why", why)]),
                None,
            ),
        });
    }
    Some(EntryNote {
        kind: "confirmed",
        label: t("Entry list", None, None),
        title: t("Confirmed by the entry list.", None, None),
    })
}

/// The confidence words for a subject: the entry list when it confirms the car,
/// "not sure" when it does not, else `None` (show the percentage).
pub fn entry_confidence(attrs: &Attributes) -> Option<String> {
    match entry_state(attrs) {
        Some("confirmed") => Some(t("entry list", None, None)),
        Some("not_listed") => Some(t("not sure", None, None)),
        _ => None,
    }
}

fn make_key(name: &str) -> String {
    let text = name.trim();
    text.split_whitespace()
        .next()
        .unwrap_or_default()
        .to_lowercase()
}

/// A race number without leading zeros, so a read of 02 and a read of 2 are one number.
pub fn number_key(number: &str) -> Option<String> {
    let number = number.trim();
    if number.is_empty() {
        return None;
    }
    if number.chars().all(|c| c.is_ascii_digit()) {
        let trimmed = number.trim_start_matches('0');
        return Some(if trimmed.is_empty() {
            "0".to_string()
        } else {
            trimmed.to_string()
        });
    }
    Some(number.to_string())
}

/// Every car each race number was seen on in the album.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumberInfo {
    /// The entry-list car, `None` when the number is not in the list.
    pub listed: Option<String>,
    /// The other cars read under the same number, one per make.
    pub others: Vec<String>,
    /// Whether every read under this number is outside the entry list.
    pub unsure: bool,
    /// Whether the entry list has the number for more than one car or driver.
    pub repeated: bool,
}

impl Default for NumberInfo {
    fn default() -> Self {
        NumberInfo {
            listed: None,
            others: Vec::new(),
            unsure: true,
            repeated: false,
        }
    }
}

/// Every car each race number was seen on in the album. `rows` are attribute
/// objects (already parsed), each with `race_number`.
pub fn number_cars(rows: &[Attributes]) -> HashMap<String, NumberInfo> {
    let mut out: HashMap<String, NumberInfo> = HashMap::new();
    for attrs in rows {
        let Some(number) = attrs
            .get("race_number")
            .and_then(|number| number.as_str())
            .and_then(number_key)
        else {
            continue;
        };
        let info = out.entry(number).or_default();
        let state = entry_state(attrs);
        info.repeated |= state == Some("ambiguous");
        if state == Some("confirmed") {
            info.unsure = false;
            if info.listed.is_none() {
                let name = vehicle_name(
                    text_of(attrs, "make").as_deref(),
                    text_of(attrs, "model").as_deref(),
                );
                info.listed = if name.is_empty() { None } else { Some(name) };
            }
        }
        let read = if state == Some("confirmed") {
            if entry_conflicts(attrs).iter().any(|field| field == "make") {
                Some(read_vehicle(attrs))
            } else {
                None
            }
        } else {
            let name = vehicle_name(
                text_of(attrs, "make").as_deref(),
                text_of(attrs, "model").as_deref(),
            );
            if name.is_empty() {
                None
            } else {
                Some(name)
            }
        };
        if state != Some("confirmed") && state != Some("not_listed") {
            info.unsure = false;
        }
        if let Some(read) = read {
            if !info
                .others
                .iter()
                .any(|other| make_key(other) == make_key(&read))
            {
                info.others.push(read);
            }
        }
    }
    // A read of the listed make is the listed car, not another one.
    for info in out.values_mut() {
        if let Some(listed) = &info.listed {
            let listed = make_key(listed);
            info.others.retain(|other| make_key(other) != listed);
        }
    }
    out
}

/// How many different cars a number was seen on.
pub fn car_count(info: &NumberInfo) -> usize {
    usize::from(info.listed.is_some()) + info.others.len()
}

/// The Numbers facet's line for one number: the entry-list car first, then how
/// many others were read under it.
pub fn number_who(info: &NumberInfo) -> String {
    if let Some(listed) = &info.listed {
        return if info.others.is_empty() {
            listed.clone()
        } else {
            t(
                "{car}, +{n} not in the entry list",
                Some(&[
                    ("car", listed.clone()),
                    ("n", info.others.len().to_string()),
                ]),
                None,
            )
        };
    }
    if info.others.is_empty() {
        return String::new();
    }
    if info.others.len() > 1 {
        format!("{} +{}", info.others[0], info.others.len() - 1)
    } else {
        info.others[0].clone()
    }
}

/// The inspector's warning when one number was read on more than one car in
/// this album; else `None`.
pub fn shared_number_note(number: &str, info: &NumberInfo) -> Option<String> {
    let n = car_count(info);
    if n < 2 {
        return None;
    }
    let others = info.others.join(", ");
    Some(match &info.listed {
        Some(listed) => t(
            "#{number} was read on {n} different cars in this album. The entry list has it as {car}; {others} are not in the entry list.",
            Some(&[
                ("number", number.to_string()),
                ("n", n.to_string()),
                ("car", listed.clone()),
                ("others", others),
            ]),
            None,
        ),
        None if info.repeated => t(
            "#{number} was read on {n} different cars in this album, and the entry list has it more than once.",
            Some(&[("number", number.to_string()), ("n", n.to_string())]),
            None,
        ),
        None => t(
            "#{number} was read on {n} different cars in this album, and none is in the entry list.",
            Some(&[("number", number.to_string()), ("n", n.to_string())]),
            None,
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identified::read_of;
    use crate::types::IdentifiedRow;
    use serde_json::{json, Map, Value};

    fn attrs(value: Value) -> Attributes {
        match value {
            Value::Object(map) => map,
            _ => Map::new(),
        }
    }

    #[test]
    fn the_make_is_said_once_even_when_the_model_string_repeats_it() {
        assert_eq!(
            vehicle_name(Some("Chevrolet"), Some("Chevrolet Chevelle")),
            "Chevrolet Chevelle"
        );
        assert_eq!(
            vehicle_name(Some("chevrolet"), Some("Chevrolet Chevelle")),
            "chevrolet Chevelle"
        );
        assert_eq!(vehicle_name(Some("Ford"), Some("Falcon")), "Ford Falcon");
        assert_eq!(
            vehicle_name(Some("Ford"), Some("Fordson Major")),
            "Ford Fordson Major"
        );
        assert_eq!(vehicle_name(Some("Mini"), Some("Mini")), "Mini");
        assert_eq!(vehicle_name(None, Some("Chevelle")), "Chevelle");
        assert_eq!(vehicle_name(Some("Ford"), None), "Ford");
        assert_eq!(vehicle_name(Some(""), Some("")), "");
        assert_eq!(
            model_without_make(Some("Holden"), Some("Holden-Commodore")).as_deref(),
            Some("Commodore")
        );
    }

    #[test]
    fn the_identifications_list_does_not_repeat_the_make_either() {
        let row = IdentifiedRow {
            number: Some("7".into()),
            attributes: Some(
                serde_json::to_string(&json!({
                    "make": "Chevrolet",
                    "model": "Chevrolet Chevelle"
                }))
                .unwrap(),
            ),
            ..IdentifiedRow::default()
        };
        assert_eq!(read_of(&row).vehicle.as_deref(), Some("Chevrolet Chevelle"));
    }

    #[test]
    fn a_listed_car_says_entry_list_and_a_conflict_keeps_the_model_read_in_the_tooltip() {
        let plain = entry_note(&attrs(json!({"entry": "confirmed"}))).unwrap();
        assert_eq!(plain.kind, "confirmed");
        assert_eq!(plain.label, "Entry list");
        assert_eq!(plain.title, "Confirmed by the entry list.");

        let conflict = attrs(json!({
            "entry": "confirmed",
            "entry_conflict": ["make", "model"],
            "make": "Ford",
            "model": "Mustang S650",
            "read_make": "Holden",
            "read_model": "Commodore"
        }));
        let note = entry_note(&conflict).unwrap();
        assert_eq!(note.kind, "conflict");
        assert_eq!(
            note.title,
            "Car from the entry list. The model read it as Holden Commodore."
        );
        assert_eq!(
            read_alternative(&conflict, "make").as_deref(),
            Some("Holden")
        );
        // A field that agreed is not offered as an alternative.
        let agreeing = attrs(json!({
            "entry": "confirmed",
            "entry_conflict": ["model"],
            "read_make": "Holden"
        }));
        assert_eq!(read_alternative(&agreeing, "make"), None);
    }

    #[test]
    fn a_taken_fast_path_says_the_number_alone_filled_the_car() {
        let taken = attrs(json!({"entry": "confirmed", "fast_path": true}));
        assert!(fast_path_taken(&taken));
        assert_eq!(fast_path_why(&taken), None);
        let note = entry_note(&taken).unwrap();
        assert_eq!(note.kind, "confirmed");
        assert_eq!(note.label, "Entry list");
        assert_eq!(
            note.title,
            "Read from the number alone and filled from the entry list. The vision model was not asked."
        );
        // Taken is a fact about the read even with no entry state to show.
        assert!(fast_path_taken(&attrs(json!({"fast_path": true}))));
        assert_eq!(entry_note(&attrs(json!({"fast_path": true}))), None);
    }

    #[test]
    fn every_fast_path_refusal_code_reads_as_a_plain_sentence_never_a_raw_code() {
        let cases = [
            ("off", "the fast path is off"),
            ("hand_edited", "the subject was edited by hand"),
            ("no_number", "no number was read"),
            ("whole_crop_off_track", "the number came from loose text"),
            ("low_confidence", "the number read was not sure enough"),
            ("not_listed", "the number is not in the entry list"),
            ("no_car", "the entry lists no car"),
            ("ambiguous", "the number is listed more than once"),
            ("conflict", "an earlier reading disagreed with the entry"),
        ];
        for (code, words) in cases {
            let refused =
                attrs(json!({"entry": "confirmed", "fast_path": false, "fast_path_why": code}));
            assert!(!fast_path_taken(&refused), "{code}");
            let why = fast_path_why(&refused).unwrap_or_else(|| panic!("{code} has plain words"));
            assert_eq!(why, format!("Vision model asked: {words}."), "{code}");
            assert!(!why.contains('_'), "{code} leaked a raw code: {why}");
            let note = entry_note(&refused).unwrap();
            assert_eq!(note.label, "Entry list", "{code}");
            assert_eq!(
                note.title,
                format!("Confirmed by the entry list. Vision model asked: {words}."),
                "{code}"
            );
        }
        // The brief's example, word for word.
        let unsure = attrs(json!({
            "entry": "confirmed", "fast_path": false, "fast_path_why": "low_confidence"
        }));
        assert_eq!(
            entry_note(&unsure).unwrap().title,
            "Confirmed by the entry list. Vision model asked: the number read was not sure enough."
        );
    }

    #[test]
    fn malformed_fast_path_attrs_never_claim_taken_or_a_reason() {
        for value in [
            json!({"entry": "confirmed", "fast_path": "true"}),
            json!({"entry": "confirmed", "fast_path": 1}),
            json!({"entry": "confirmed", "fast_path": null}),
            json!({"entry": "confirmed"}),
        ] {
            let a = attrs(value);
            assert!(!fast_path_taken(&a), "{a:?}");
            assert_eq!(fast_path_why(&a), None, "{a:?}");
            assert_eq!(
                entry_note(&a).unwrap().title,
                "Confirmed by the entry list.",
                "{a:?}"
            );
        }
        // Refused, but no usable reason: no sentence, plain confirmed title.
        for value in [
            json!({"entry": "confirmed", "fast_path": false}),
            json!({"entry": "confirmed", "fast_path": false, "fast_path_why": ""}),
            json!({"entry": "confirmed", "fast_path": false, "fast_path_why": "bogus_code"}),
            json!({"entry": "confirmed", "fast_path": false, "fast_path_why": 42}),
            json!({"entry": "confirmed", "fast_path": false, "fast_path_why": "taken"}),
        ] {
            let a = attrs(value);
            assert_eq!(fast_path_why(&a), None, "{a:?}");
            assert_eq!(
                entry_note(&a).unwrap().title,
                "Confirmed by the entry list.",
                "{a:?}"
            );
        }
        // Taken wins over a stored refusal code: there is no why to tell.
        let both = attrs(json!({
            "entry": "confirmed", "fast_path": true, "fast_path_why": "low_confidence"
        }));
        assert_eq!(fast_path_why(&both), None);
    }

    #[test]
    fn the_conflict_and_not_listed_branches_stay_first() {
        let conflict = attrs(json!({
            "entry": "confirmed",
            "entry_conflict": ["make"],
            "make": "Ford", "model": "Mustang S650",
            "read_make": "Holden", "read_model": "Commodore",
            "fast_path": false, "fast_path_why": "conflict"
        }));
        let note = entry_note(&conflict).unwrap();
        assert_eq!(note.kind, "conflict");
        assert_eq!(
            note.title,
            "Car from the entry list. The model read it as Holden Commodore."
        );
        let not_listed = attrs(json!({
            "entry": "not_listed", "fast_path": false, "fast_path_why": "not_listed"
        }));
        let note = entry_note(&not_listed).unwrap();
        assert_eq!(note.kind, "not_listed");
        assert_eq!(note.label, "Not in the entry list");
    }

    #[test]
    fn a_number_listed_more_than_once_says_what_to_do() {
        let both = attrs(json!({
            "entry": "ambiguous", "race_number": "78", "make": "Mazda",
            "fast_path": false, "fast_path_why": "ambiguous"
        }));
        let note = entry_note(&both).unwrap();
        assert_eq!(note.kind, "ambiguous");
        assert_eq!(note.label, "Listed more than once");
        assert!(note.title.contains("entry list group or class"));
        // The number was read well: it keeps its percentage.
        assert_eq!(entry_confidence(&both), None);
        // Two cars under it are what the list says, not strangers to it.
        let other = attrs(json!({"entry": "ambiguous", "race_number": "78", "make": "Ford"}));
        let cars = number_cars(&[both, other]);
        let info = &cars["78"];
        assert!(!info.unsure);
        assert_eq!(
            shared_number_note("78", info).as_deref(),
            Some("#78 was read on 2 different cars in this album, and the entry list has it more than once.")
        );
    }

    #[test]
    fn a_number_not_in_the_list_is_plainly_unsure_never_a_percentage() {
        let note = entry_note(&attrs(json!({"entry": "not_listed"}))).unwrap();
        assert_eq!(note.kind, "not_listed");
        assert_eq!(note.label, "Not in the entry list");
        assert_eq!(
            entry_confidence(&attrs(json!({"entry": "not_listed"}))).as_deref(),
            Some("not sure")
        );
        assert_eq!(
            entry_confidence(&attrs(json!({"entry": "confirmed"}))).as_deref(),
            Some("entry list")
        );
        assert_eq!(entry_confidence(&attrs(json!({}))), None);
        assert_eq!(entry_note(&attrs(json!({}))), None);

        let row = IdentifiedRow {
            number: Some("21".into()),
            number_conf: Some(0.98),
            attributes: Some(
                serde_json::to_string(&json!({"entry": "not_listed", "vlm_conf": 0.98})).unwrap(),
            ),
            ..IdentifiedRow::default()
        };
        let read = read_of(&row);
        assert_eq!(read.confidence, 0.5);
    }

    #[test]
    fn one_number_on_several_cars_the_entry_car_first_the_others_named_as_not_in_the_list() {
        let rows = vec![
            attrs(
                json!({"race_number": "1", "entry": "confirmed", "make": "Toyota", "model": "GR Supra"}),
            ),
            attrs(
                json!({"race_number": "1", "entry": "confirmed", "make": "Toyota", "model": "GR Supra", "entry_conflict": ["make", "model"], "read_make": "Ford", "read_model": "Mustang"}),
            ),
            attrs(
                json!({"race_number": "1", "entry": "confirmed", "make": "Toyota", "model": "GR Supra", "entry_conflict": ["make", "model"], "read_make": "Porsche", "read_model": "911 GT3 R"}),
            ),
            attrs(
                json!({"race_number": "1", "entry": "confirmed", "make": "Toyota", "model": "GR Supra", "entry_conflict": ["make", "model"], "read_make": "Subaru", "read_model": "Crosstrek"}),
            ),
            attrs(
                json!({"race_number": "1", "entry": "confirmed", "make": "Toyota", "model": "GR Supra", "entry_conflict": ["model"], "read_make": "Toyota", "read_model": "Corolla"}),
            ),
            attrs(
                json!({"race_number": "021", "entry": "not_listed", "make": "Ford", "model": "Falcon"}),
            ),
            attrs(
                json!({"race_number": "021", "entry": "not_listed", "make": "Holden", "model": "Commodore"}),
            ),
            attrs(
                json!({"race_number": "8", "entry": "confirmed", "make": "Toyota", "model": "GR Supra"}),
            ),
        ];
        let cars = number_cars(&rows);
        let one = &cars["1"];
        assert_eq!(one.listed.as_deref(), Some("Toyota GR Supra"));
        assert_eq!(
            one.others,
            vec!["Ford Mustang", "Porsche 911 GT3 R", "Subaru Crosstrek"]
        );
        assert!(!one.unsure);
        assert_eq!(car_count(one), 4);
        assert_eq!(number_who(one), "Toyota GR Supra, +3 not in the entry list");
        assert_eq!(
            shared_number_note("1", one).unwrap(),
            "#1 was read on 4 different cars in this album. The entry list has it as Toyota GR Supra; Ford Mustang, Porsche 911 GT3 R, Subaru Crosstrek are not in the entry list."
        );

        let unknown = &cars["21"];
        assert_eq!(unknown.listed, None);
        assert!(unknown.unsure);
        assert_eq!(number_who(unknown), "Ford Falcon +1");
        assert_eq!(
            shared_number_note("21", unknown).unwrap(),
            "#21 was read on 2 different cars in this album, and none is in the entry list."
        );

        let eight = &cars["8"];
        assert_eq!(number_who(eight), "Toyota GR Supra");
        assert_eq!(shared_number_note("8", eight), None);
    }

    #[test]
    fn with_no_entry_list_nothing_is_marked_unsure() {
        let cars = number_cars(&[
            attrs(json!({"race_number": "5", "make": "Ford", "model": "Falcon"})),
            attrs(json!({"race_number": "5", "make": "Ford", "model": "Falcon XR8"})),
        ]);
        let five = &cars["5"];
        assert!(!five.unsure);
        assert_eq!(number_who(five), "Ford Falcon");
        assert_eq!(shared_number_note("5", five), None);
    }

    #[test]
    fn a_leading_zero_is_the_same_race_number() {
        assert_eq!(number_key("02").as_deref(), Some("2"));
        assert_eq!(number_key("2").as_deref(), Some("2"));
        assert_eq!(number_key("007").as_deref(), Some("7"));
        assert_eq!(number_key("1A").as_deref(), Some("1A"));
        assert_eq!(number_key(""), None);
        let cars = number_cars(&[
            attrs(
                json!({"race_number": "2", "entry": "confirmed", "make": "Toyota", "model": "GR Supra"}),
            ),
            attrs(
                json!({"race_number": "02", "entry": "confirmed", "make": "Toyota", "model": "GR Supra"}),
            ),
        ]);
        assert_eq!(cars.len(), 1);
        assert_eq!(cars["2"].listed.as_deref(), Some("Toyota GR Supra"));
        assert!(cars["2"].others.is_empty());
    }
}
