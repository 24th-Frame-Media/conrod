//! Every identified subject checked against the album's entry list.
//!
//! The vision model will name a car it was never shown: a Supercars field of
//! three makes came back as twenty, and one number as four different cars, all
//! at 95-100 %. The entry list the photographer imported is the truth for the
//! field, so a subject's read is reconciled with it by race number:
//!
//! - The number is in the list: make, model, team and drivers become the
//!   entry's. What the model read is kept under `read_<field>` (never lost),
//!   and a field that contradicts the entry is listed in `entry_conflict`.
//! - The number is not in the list: the read stays as it is, editable, and is
//!   marked `not_listed`; its confidence is capped at [`UNSURE_CEILING`].
//! - No number, or no list: nothing changes.
//!
//! A field a person typed (listed in `hand`) is never replaced. Reconciling is
//! idempotent: an earlier pass's `read_*` values are put back first, so the
//! same attributes reconcile the same way against a newer list or number.

use crate::entrylist::EntryList;
use serde_json::{json, Map, Value};

/// The number is in the entry list; the car's fields come from it.
pub const CONFIRMED: &str = "confirmed";
/// A number was read, but the entry list has no such car.
pub const NOT_LISTED: &str = "not_listed";
/// The highest confidence a read the entry list does not back may show.
pub const UNSURE_CEILING: f64 = 0.5;

/// The fields the entry list owns.
const FIELDS: [&str; 4] = ["make", "model", "team", "driver"];
/// Keys a reconcile pass may overwrite, each saved under `read_<key>` first.
const SAVED: [&str; 8] = [
    "make",
    "model",
    "team",
    "driver",
    "model_evidence",
    "model_suggested",
    "number_conf",
    "vlm_conf",
];

fn read_key(key: &str) -> String {
    format!("read_{key}")
}

fn text(attrs: &Map<String, Value>, key: &str) -> Option<String> {
    attrs
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// The fields a person typed, which no list replaces.
fn hand(attrs: &Map<String, Value>) -> Vec<String> {
    attrs
        .get("hand")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// Lower-case words joined by single spaces, punctuation dropped.
fn words(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The model string without the make in front of it: the model is often read
/// as "Chevrolet Chevelle" next to a make of "Chevrolet".
pub fn model_without_make<'a>(make: Option<&str>, model: &'a str) -> &'a str {
    let Some(make) = make.map(str::trim).filter(|m| !m.is_empty()) else {
        return model.trim();
    };
    let trimmed = model.trim();
    if trimmed.eq_ignore_ascii_case(make) {
        return "";
    }
    match trimmed.get(..make.len()) {
        Some(head)
            if head.eq_ignore_ascii_case(make)
                && trimmed[make.len()..].starts_with(|c: char| !c.is_alphanumeric()) =>
        {
            trimmed[make.len()..].trim_start_matches(|c: char| !c.is_alphanumeric())
        }
        _ => trimmed,
    }
}

/// "Make Model", with the make said once even when the model repeats it.
pub fn vehicle_name(make: Option<&str>, model: Option<&str>) -> String {
    let make = make.map(str::trim).filter(|m| !m.is_empty());
    let model = model
        .map(|m| model_without_make(make, m))
        .filter(|m| !m.is_empty());
    [make, model]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether a read says the same as the entry. A make must match; a model,
/// team or driver line agrees when one names the other ("Supra" and "GR
/// Supra", one driver of a pair).
pub fn agrees(field: &str, read: &str, want: &str) -> bool {
    let (r, w) = (words(read), words(want));
    if r.is_empty() || r == w {
        return true;
    }
    if field == "make" {
        return false;
    }
    let (r, w) = (format!(" {r} "), format!(" {w} "));
    r.contains(&w) || w.contains(&r)
}

/// Writes `value` under `key`, first saving what was there as `read_<key>`.
fn overwrite(attrs: &mut Map<String, Value>, key: &str, value: Value) {
    let saved = read_key(key);
    if !attrs.contains_key(&saved) {
        let old = attrs.get(key).cloned().unwrap_or(Value::Null);
        if old == value {
            return;
        }
        attrs.insert(saved, old);
    }
    attrs.insert(key.into(), value);
}

/// Caps a confidence at the unsure ceiling.
fn cap(attrs: &mut Map<String, Value>, key: &str) {
    if attrs
        .get(key)
        .and_then(Value::as_f64)
        .is_some_and(|v| v > UNSURE_CEILING)
    {
        overwrite(attrs, key, json!(UNSURE_CEILING));
    }
}

/// Puts back what an earlier pass replaced, unless a person has typed the
/// field since.
fn restore(attrs: &mut Map<String, Value>) {
    let hand = hand(attrs);
    for key in SAVED {
        let Some(old) = attrs.remove(&read_key(key)) else {
            continue;
        };
        if hand.iter().any(|h| h == key) {
            continue;
        }
        if old.is_null() {
            attrs.remove(key);
        } else {
            attrs.insert(key.into(), old);
        }
    }
    attrs.remove("entry");
    attrs.remove("entry_conflict");
}

/// Reconciles one subject's attributes with the list; see the module notes.
/// `number` is the stored number column when there is one (it wins over the
/// attributes' copy). Returns [`CONFIRMED`], [`NOT_LISTED`] or `None`.
pub fn reconcile(
    list: &EntryList,
    attrs: &mut Map<String, Value>,
    number: Option<&str>,
) -> Option<&'static str> {
    restore(attrs);
    let number = number
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .or_else(|| text(attrs, "race_number"))?;
    if list.is_empty() {
        return None;
    }
    // A number the list holds in several groups is told apart by the group the
    // run stored beside the read (`entry_group`); without one, the first row.
    let group = text(attrs, "entry_group");
    let Some(entry) = list.get_in(&number, group.as_deref()) else {
        cap(attrs, "number_conf");
        cap(attrs, "vlm_conf");
        attrs.insert("entry".into(), json!(NOT_LISTED));
        return Some(NOT_LISTED);
    };
    let hand = hand(attrs);
    let drivers = (!entry.drivers.is_empty()).then(|| entry.drivers.join(", "));
    let read_make = text(attrs, "make");
    let mut conflicts = Vec::new();
    for (field, want) in FIELDS.into_iter().zip([
        entry.make.clone(),
        entry.model.clone(),
        entry.team.clone(),
        drivers,
    ]) {
        let Some(want) = want else {
            continue;
        };
        if hand.iter().any(|h| h == field) {
            continue;
        }
        let read = text(attrs, field);
        if let Some(read) = &read {
            let read = if field == "model" {
                model_without_make(read_make.as_deref().or(entry.make.as_deref()), read)
            } else {
                read
            };
            if !agrees(field, read, &want) {
                conflicts.push(field);
            }
        }
        if read.as_deref() != Some(want.as_str()) {
            overwrite(attrs, field, json!(want));
        }
    }
    if entry.model.is_some() && !hand.iter().any(|h| h == "model") {
        overwrite(attrs, "model_evidence", json!("entry_list"));
        overwrite(attrs, "model_suggested", json!(false));
    }
    // The model's own confidence was in the car it named, not the entry's.
    if conflicts.iter().any(|f| *f == "make" || *f == "model") {
        cap(attrs, "vlm_conf");
    }
    attrs.insert("entry".into(), json!(CONFIRMED));
    if !conflicts.is_empty() {
        attrs.insert("entry_conflict".into(), json!(conflicts));
    }
    Some(CONFIRMED)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entrylist;

    fn fixture() -> EntryList {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/entry_list_small.json");
        entrylist::load(&path).unwrap()
    }

    fn attrs(raw: &str) -> Map<String, Value> {
        serde_json::from_str(raw).unwrap()
    }

    #[test]
    fn an_exact_match_takes_the_entry_and_keeps_the_read() {
        let list = fixture();
        let mut a = attrs(
            r#"{"race_number":"88","make":"Holden","model":"Commodore","colour":"red","vlm_conf":0.98,"number_conf":0.97}"#,
        );
        assert_eq!(reconcile(&list, &mut a, None), Some(CONFIRMED));
        assert_eq!(a["make"], "Ford");
        assert_eq!(a["model"], "Mustang S650");
        assert_eq!(a["team"], "Delta Engineering");
        assert_eq!(a["driver"], "Hal Hart, Ivy Irwin");
        assert_eq!(a["colour"], "red", "visual fields stay as read");
        assert_eq!(a["read_make"], "Holden");
        assert_eq!(a["read_model"], "Commodore");
        assert_eq!(a["entry_conflict"], json!(["make", "model"]));
        assert_eq!(a["model_evidence"], "entry_list");
        // The read contradicted the list: its 98 % is not shown.
        assert_eq!(a["vlm_conf"], json!(UNSURE_CEILING));
        assert_eq!(a["read_vlm_conf"], json!(0.98));
        // The number itself was right.
        assert_eq!(a["number_conf"], json!(0.97));
    }

    #[test]
    fn a_read_that_agrees_is_not_a_conflict() {
        let list = fixture();
        let mut a = attrs(r#"{"race_number":"1","make":"toyota","model":"Supra","vlm_conf":0.9}"#);
        reconcile(&list, &mut a, None);
        assert_eq!(a["model"], "GR Supra");
        assert!(a.get("entry_conflict").is_none());
        assert_eq!(a["vlm_conf"], json!(0.9));
        // Kept anyway, so a later change of number can put it back.
        assert_eq!(a["read_model"], "Supra");
    }

    #[test]
    fn leading_zeros_a_hash_and_case_do_not_matter() {
        let list = fixture();
        for number in ["7", "07", "007", "#7", "#007"] {
            let mut a = attrs("{}");
            assert_eq!(
                reconcile(&list, &mut a, Some(number)),
                Some(CONFIRMED),
                "{number}"
            );
            assert_eq!(a["team"], "Charlie Team");
        }
        let mut a = attrs("{}");
        assert_eq!(reconcile(&list, &mut a, Some("c151")), Some(CONFIRMED));
        assert_eq!(a["model"], "Chevelle");
    }

    #[test]
    fn a_letter_suffix_stays_as_written() {
        let list = fixture();
        let mut a = attrs(r#"{"race_number":"103F"}"#);
        assert_eq!(reconcile(&list, &mut a, None), Some(CONFIRMED));
        assert_eq!(a["model"], "Falcon");
        // A different class letter is a different car.
        let mut b = attrs(r#"{"race_number":"103G"}"#);
        assert_eq!(reconcile(&list, &mut b, None), Some(NOT_LISTED));
        let mut c = attrs(r#"{"race_number":"D151"}"#);
        assert_eq!(reconcile(&list, &mut c, None), Some(NOT_LISTED));
    }

    #[test]
    fn an_unknown_number_keeps_its_read_and_is_unsure() {
        let list = fixture();
        let mut a = attrs(
            r#"{"race_number":"021","make":"Ford","model":"Falcon","number_conf":0.98,"vlm_conf":0.98}"#,
        );
        assert_eq!(reconcile(&list, &mut a, None), Some(NOT_LISTED));
        assert_eq!(a["entry"], NOT_LISTED);
        assert_eq!(a["make"], "Ford");
        assert_eq!(a["model"], "Falcon");
        assert_eq!(a["number_conf"], json!(UNSURE_CEILING));
        assert_eq!(a["vlm_conf"], json!(UNSURE_CEILING));
        assert!(a.get("read_make").is_none());
    }

    #[test]
    fn one_number_on_several_cars_all_point_at_the_entry_with_their_reads_kept() {
        let list = fixture();
        let reads = [
            ("Toyota", "GR Supra"),
            ("Ford", "Mustang"),
            ("Porsche", "911 GT3 R"),
            ("Subaru", "Crosstrek"),
        ];
        let mut conflicted = 0;
        for (make, model) in reads {
            let mut a = attrs(&format!(
                r#"{{"race_number":"1","make":"{make}","model":"{model}","vlm_conf":0.99}}"#
            ));
            assert_eq!(reconcile(&list, &mut a, None), Some(CONFIRMED));
            assert_eq!(a["make"], "Toyota");
            if a.get("entry_conflict").is_some() {
                conflicted += 1;
                assert_eq!(a["read_make"], make);
                assert!(a["vlm_conf"].as_f64().unwrap() <= UNSURE_CEILING);
            }
        }
        assert_eq!(conflicted, 3);
    }

    #[test]
    fn reconciling_twice_or_after_a_number_change_restores_the_read() {
        let list = fixture();
        let mut a =
            attrs(r#"{"race_number":"2","make":"Holden","model":"Commodore","vlm_conf":0.95}"#);
        reconcile(&list, &mut a, None);
        let once = a.clone();
        reconcile(&list, &mut a, None);
        assert_eq!(a, once, "idempotent");
        // The number is corrected to one the list does not have.
        a.insert("race_number".into(), json!("99"));
        assert_eq!(reconcile(&list, &mut a, None), Some(NOT_LISTED));
        assert_eq!(a["make"], "Holden");
        assert_eq!(a["model"], "Commodore");
        assert!(a.get("team").is_none(), "the entry's team does not linger");
        assert!(a.get("model_evidence").is_none());
        assert_eq!(a["vlm_conf"], json!(UNSURE_CEILING));
        // And with no number at all the read is back as it was.
        a.remove("race_number");
        assert_eq!(reconcile(&list, &mut a, None), None);
        assert_eq!(a["vlm_conf"], json!(0.95));
        assert!(a.get("entry").is_none());
    }

    #[test]
    fn a_typed_field_is_never_replaced() {
        let list = fixture();
        let mut a = attrs(r#"{"race_number":"4","make":"Holden","hand":["make"]}"#);
        reconcile(&list, &mut a, None);
        assert_eq!(a["make"], "Holden");
        assert_eq!(a["model"], "Camaro ZL1");
        assert!(a.get("entry_conflict").is_none());
    }

    #[test]
    fn no_list_or_no_number_changes_nothing() {
        let empty = entrylist::parse("number,team\n").unwrap();
        let raw = r#"{"race_number":"88","make":"Holden","vlm_conf":0.98}"#;
        let mut a = attrs(raw);
        assert_eq!(reconcile(&empty, &mut a, None), None);
        assert_eq!(a, attrs(raw));
        let mut b = attrs(r#"{"make":"Holden","vlm_conf":0.98}"#);
        assert_eq!(reconcile(&fixture(), &mut b, None), None);
        assert_eq!(b["vlm_conf"], json!(0.98));
    }

    #[test]
    fn the_make_is_said_once() {
        assert_eq!(
            vehicle_name(Some("Chevrolet"), Some("Chevrolet Chevelle")),
            "Chevrolet Chevelle"
        );
        assert_eq!(vehicle_name(Some("Ford"), Some("Falcon")), "Ford Falcon");
        assert_eq!(
            vehicle_name(Some("Ford"), Some("Fordson Major")),
            "Ford Fordson Major"
        );
        assert_eq!(vehicle_name(None, Some("Chevelle")), "Chevelle");
        assert_eq!(vehicle_name(Some("Mini"), Some("mini")), "Mini");
        assert_eq!(vehicle_name(Some("Ford"), None), "Ford");
    }
}
