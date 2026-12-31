//! Race entry list: car number to team, drivers, car and sponsors.
//!
//! Optional per album. Loaded from a CSV with a header row, or a JSON list
//! (bare, or under `"entries"`). Lookup ignores leading zeros, so "007"
//! and "7" name the same car.
//!
//! One number may be listed more than once: a club day runs the same car
//! number in several groups or classes. `get` returns the first such row, for
//! callers that only ask whether a number is listed; `lookup` says when a
//! number is ambiguous, and settles it by the album's group or class when that
//! is known. [`EntryList::resolve`] is what fills a car in: it never picks a
//! row for a number nothing settles.

use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    pub number: String,
    pub team: Option<String>,
    pub drivers: Vec<String>,
    pub make: Option<String>,
    pub model: Option<String>,
    pub sponsors: Vec<String>,
    /// The race class ("FB", "2R Prod Sports 0 - 2000cc"), when the list has one.
    pub class: Option<String>,
    /// The session or group the car runs in ("Supersprint A"), when the list has one.
    pub group: Option<String>,
}

impl Entry {
    /// Whether `wanted` names this car's group or class, ignoring case and
    /// punctuation.
    pub fn in_group(&self, wanted: &str) -> bool {
        let wanted = words(wanted);
        !wanted.is_empty()
            && [self.group.as_deref(), self.class.as_deref()]
                .into_iter()
                .flatten()
                .any(|g| words(g) == wanted)
    }
}

/// A unique driver-evidence match and how strongly it matched: a full
/// driver name scores 3, a surname of four or more letters scores 2, and
/// scores add across a car's drivers. A single surname (2) is weak evidence
/// -- sponsor words such as Best, Wood and King are also surnames -- while
/// a full name or two drivers' surnames (3 or more) is strong.
#[derive(Debug, Clone, PartialEq)]
pub struct EvidenceMatch<'a> {
    pub entry: &'a Entry,
    pub score: usize,
}

/// What a car number resolves to in the list.
#[derive(Debug, Clone, PartialEq)]
pub enum Lookup<'a> {
    /// Exactly one entry: the number is listed once, or once in the group.
    Unique(&'a Entry),
    /// More than one entry carries the number and the group does not pick one.
    Ambiguous(Vec<&'a Entry>),
    /// No such number, or none in the group asked for.
    Missing,
}

/// The car a number stands for, as far as the list can say.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    /// The entry, or only what every candidate row agrees on.
    pub entry: Entry,
    /// Whether that is one car. False when the rows name different cars,
    /// teams or drivers and the group does not say which.
    pub settled: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EntryList {
    entries: Vec<Entry>,
}

pub fn load(path: &Path) -> Result<EntryList, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&text)
}

/// JSON when the text opens with a bracket, CSV otherwise.
pub fn parse(text: &str) -> Result<EntryList, String> {
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if text.starts_with('{') || text.starts_with('[') {
        parse_json(text)
    } else {
        parse_csv(text)
    }
}

pub fn parse_csv(text: &str) -> Result<EntryList, String> {
    let mut reader = csv::ReaderBuilder::new()
        .trim(csv::Trim::All)
        .flexible(true)
        .from_reader(text.as_bytes());
    let headers = reader.headers().map_err(|e| e.to_string())?.clone();
    let column = |name: &str| headers.iter().position(|h| h.eq_ignore_ascii_case(name));
    // The same number headings the keyword map accepts ("No.", "Car"), so one
    // imported file serves both.
    let number_col = [
        "number",
        "no",
        "no.",
        "num",
        "car",
        "race number",
        "racenumber",
    ]
    .into_iter()
    .find_map(column)
    .ok_or("CSV needs a 'number' column")?;
    // The same list arrives under different headings: a club list has
    // `driver` and `club`, a race list `drivers` and `sponsors`.
    let any = |names: &[&str]| names.iter().find_map(|n| column(n));
    let (team_col, drivers_col, make_col, model_col, sponsors_col, class_col, group_col) = (
        any(&["team", "entrant", "club"]),
        any(&["drivers", "driver"]),
        column("make"),
        column("model"),
        any(&["sponsors", "sponsor"]),
        any(&["class", "category"]),
        any(&["group", "session"]),
    );
    let mut entries = Vec::new();
    for record in reader.records() {
        let record = record.map_err(|e| e.to_string())?;
        let number = cell(&record, Some(number_col));
        // A blank line, a note or a repeated heading is not a car, as in the
        // keyword map that reads the same file.
        if crate::race_number::digits(number).is_empty() {
            continue;
        }
        entries.push(Entry {
            number: number.to_string(),
            team: non_empty(cell(&record, team_col)),
            drivers: split_drivers(cell(&record, drivers_col)),
            make: non_empty(cell(&record, make_col)),
            model: non_empty(cell(&record, model_col)),
            sponsors: split_list(cell(&record, sponsors_col)),
            class: non_empty(cell(&record, class_col)),
            group: non_empty(cell(&record, group_col)),
        });
    }
    Ok(EntryList { entries })
}

pub fn parse_json(text: &str) -> Result<EntryList, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| format!("bad JSON: {e}"))?;
    let items = match &value {
        Value::Array(items) => items,
        Value::Object(obj) => obj
            .get("entries")
            .and_then(Value::as_array)
            .ok_or("JSON object needs an \"entries\" list")?,
        _ => return Err("JSON must be a list of entries or an object with \"entries\"".into()),
    };
    let entries = items
        .iter()
        .enumerate()
        .map(|(i, item)| json_entry(item).map_err(|e| format!("entry {}: {e}", i + 1)))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(EntryList { entries })
}

fn json_entry(item: &Value) -> Result<Entry, String> {
    let obj = item.as_object().ok_or("not an object")?;
    let number = match obj.get("number") {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    if number.is_empty() {
        return Err("no car number".into());
    }
    let car = obj.get("car").and_then(Value::as_object);
    let make = str_of(car.and_then(|c| c.get("make")).or_else(|| obj.get("make")));
    let model = str_of(
        car.and_then(|c| c.get("model"))
            .or_else(|| obj.get("model")),
    );
    let sponsors = match obj.get("sponsors") {
        Some(Value::Array(_)) => strings(obj.get("sponsors")),
        _ => str_of(obj.get("primary_sponsor"))
            .into_iter()
            .chain(strings(obj.get("livery_sponsors")))
            .collect(),
    };
    Ok(Entry {
        number,
        team: str_of(obj.get("team")),
        drivers: strings(obj.get("drivers")),
        make,
        model,
        sponsors,
        class: str_of(obj.get("class")),
        group: str_of(obj.get("group")),
    })
}

impl EntryList {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entry for a car number. Leading zeros do not matter, and a class
    /// letter painted with the number (`C151`) may be missing from the list
    /// (`151`) or the other way round; two different letters never match.
    ///
    /// An exact key match wins over a class-letter fallback: when the list
    /// holds both `C151` and `151`, a frame reading `151` is the `151` entry,
    /// not whichever row came first.
    pub fn get(&self, number: &str) -> Option<&Entry> {
        let key = crate::race_number::key(number);
        if key.is_empty() {
            return None;
        }
        self.entries
            .iter()
            .find(|e| crate::race_number::key(&e.number) == key)
            .or_else(|| {
                self.entries
                    .iter()
                    .find(|e| crate::race_number::same(&e.number, number))
            })
    }

    /// Every entry a car number names: the exact key matches, else the ones
    /// that differ only by a class letter (see [`EntryList::get`]).
    fn matching(&self, number: &str) -> Vec<&Entry> {
        let key = crate::race_number::key(number);
        if key.is_empty() {
            return Vec::new();
        }
        let exact: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| crate::race_number::key(&e.number) == key)
            .collect();
        if !exact.is_empty() {
            return exact;
        }
        self.entries
            .iter()
            .filter(|e| crate::race_number::same(&e.number, number))
            .collect()
    }

    /// The entry for a number, with a number listed in several groups told
    /// apart. `group` is the album's group or class; with it, only entries in
    /// that group count, so a number listed once there is [`Lookup::Unique`]
    /// and a number that is not listed there is [`Lookup::Missing`]. Without
    /// it, a number listed more than once is [`Lookup::Ambiguous`].
    pub fn lookup(&self, number: &str, group: Option<&str>) -> Lookup<'_> {
        let mut found = self.matching(number);
        if let Some(group) = group.map(str::trim).filter(|g| !g.is_empty()) {
            found.retain(|e| e.in_group(group));
        }
        match found.len() {
            0 => Lookup::Missing,
            1 => Lookup::Unique(found[0]),
            _ => Lookup::Ambiguous(found),
        }
    }

    /// What a number says about a car. One row, or several that agree on the
    /// car, team and drivers, is that car. Rows that differ give only what
    /// they share, unsettled: the first row would be a guess, and a wrong
    /// driver looks as sure as a right one.
    ///
    /// A `group` no row of the list belongs to is a slip of the pen, not a
    /// group without cars, so it is ignored. In a group the list does have, a
    /// number that is only listed elsewhere is not this group's car: `None`.
    pub fn resolve(&self, number: &str, group: Option<&str>) -> Option<Resolved> {
        let group = group.filter(|g| self.entries.iter().any(|e| e.in_group(g)));
        match self.lookup(number, group) {
            Lookup::Unique(entry) => Some(Resolved {
                entry: entry.clone(),
                settled: true,
            }),
            Lookup::Ambiguous(rows) => Some(shared(&rows)),
            Lookup::Missing => None,
        }
    }

    /// Whether `entry` is one of the rows `number` names.
    pub fn names(&self, number: &str, entry: &Entry) -> bool {
        self.matching(number).contains(&entry)
    }

    /// The one entry whose driver names appear in `evidence`, if the match is
    /// unique. Team names alone never decide: one team runs two cars. Driver
    /// surnames of four letters or more and full names count; two entries
    /// sharing a surname tie and return nothing.
    pub fn from_evidence(&self, evidence: &[String]) -> Option<&Entry> {
        self.evidence_match(evidence).map(|m| m.entry)
    }

    /// [`EntryList::from_evidence`] with the match's score, for callers that
    /// must weigh a weak surname-only match differently from a full name.
    pub fn evidence_match(&self, evidence: &[String]) -> Option<EvidenceMatch<'_>> {
        let all: Vec<String> = evidence.iter().flat_map(|line| words(line)).collect();
        let text = all.join(" ");
        let mut scored: Vec<(&Entry, usize)> = Vec::new();
        for entry in &self.entries {
            let mut score = 0;
            let mut surnames = BTreeSet::new();
            for driver in &entry.drivers {
                let parts = words(driver);
                let Some(surname) = parts.last() else {
                    continue;
                };
                let full = parts.join(" ");
                if parts.len() > 1 && contains_phrase(&text, &full) {
                    score += 3;
                } else if surname.len() >= 4
                    && contains_phrase(&text, surname)
                    && surnames.insert(surname.clone())
                {
                    score += 2;
                }
            }
            if score > 0 {
                scored.push((entry, score));
            }
        }
        scored.sort_by_key(|a| std::cmp::Reverse(a.1));
        let (best, top) = *scored.first()?;
        if scored.iter().skip(1).any(|(_, score)| *score == top) {
            return None;
        }
        Some(EvidenceMatch {
            entry: best,
            score: top,
        })
    }

    /// The list as CSV with the columns [`parse_csv`] reads, so a JSON entry
    /// list can be stored where a CSV one is expected.
    pub fn to_csv(&self) -> String {
        let mut writer = csv::Writer::from_writer(Vec::new());
        let _ = writer.write_record([
            "number", "team", "drivers", "make", "model", "sponsors", "class", "group",
        ]);
        for e in &self.entries {
            let _ = writer.write_record([
                e.number.as_str(),
                e.team.as_deref().unwrap_or(""),
                &e.drivers.join(";"),
                e.make.as_deref().unwrap_or(""),
                e.model.as_deref().unwrap_or(""),
                &e.sponsors.join(";"),
                e.class.as_deref().unwrap_or(""),
                e.group.as_deref().unwrap_or(""),
            ]);
        }
        String::from_utf8(writer.into_inner().unwrap_or_default()).unwrap_or_default()
    }

    /// Distinct "Make Model" strings, sorted.
    pub fn candidates(&self) -> Vec<String> {
        let set: BTreeSet<String> = self
            .entries
            .iter()
            .filter_map(|e| {
                let text = [e.make.as_deref(), e.model.as_deref()]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" ");
                (!text.is_empty()).then_some(text)
            })
            .collect();
        set.into_iter().collect()
    }

    /// Distinct sponsor names across every entry, sorted.
    pub fn sponsors(&self) -> Vec<String> {
        let set: BTreeSet<&str> = self
            .entries
            .iter()
            .flat_map(|e| e.sponsors.iter().map(String::as_str))
            .collect();
        set.into_iter().map(str::to_string).collect()
    }
}

/// What rows for one number have in common; see [`EntryList::resolve`].
fn shared(rows: &[&Entry]) -> Resolved {
    let first = rows[0];
    fn same<T: PartialEq + Clone + Default>(rows: &[&Entry], of: fn(&Entry) -> &T) -> T {
        let value = of(rows[0]);
        if rows.iter().all(|row| of(row) == value) {
            value.clone()
        } else {
            T::default()
        }
    }
    let car = |e: &Entry| {
        (
            e.make.clone(),
            e.model.clone(),
            e.team.clone(),
            e.drivers.clone(),
        )
    };
    Resolved {
        entry: Entry {
            number: first.number.clone(),
            team: same(rows, |e| &e.team),
            drivers: same(rows, |e| &e.drivers),
            make: same(rows, |e| &e.make),
            model: same(rows, |e| &e.model),
            sponsors: same(rows, |e| &e.sponsors),
            class: same(rows, |e| &e.class),
            group: same(rows, |e| &e.group),
        },
        settled: rows.iter().all(|row| car(row) == car(first)),
    }
}

/// A line's words, uppercased and stripped of punctuation.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_uppercase)
        .collect()
}

/// Whether `phrase` appears as a whole-word run in `text`.
fn contains_phrase(text: &str, phrase: &str) -> bool {
    !phrase.is_empty() && format!(" {text} ").contains(&format!(" {phrase} "))
}

fn cell(record: &csv::StringRecord, col: Option<usize>) -> &str {
    col.and_then(|c| record.get(c)).map_or("", str::trim)
}

fn non_empty(s: &str) -> Option<String> {
    (!s.is_empty()).then(|| s.to_string())
}

fn str_of(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).map(str::trim).and_then(non_empty)
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|items| items.iter().filter_map(|i| str_of(Some(i))).collect())
        .unwrap_or_default()
}

/// Drivers are separated by ';', '/' or " & ".
fn split_drivers(s: &str) -> Vec<String> {
    split_list(&s.replace(" & ", ";").replace('/', ";"))
}

/// Sponsors, or any other ';'-separated list.
fn split_list(s: &str) -> Vec<String> {
    s.split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BATHURST_EXCERPT: &str = r#"{
  "event": "2026 Repco Bathurst 1000",
  "entries": [
    {"number": "1", "team": "Walkinshaw TWG Racing", "drivers": ["Chaz Mostert", "Fabian Coulthard"], "car": {"make": "Toyota", "model": "GR Supra"}, "primary_sponsor": "Mobil 1", "livery_sponsors": ["Optus"]},
    {"number": "2", "team": "Walkinshaw TWG Racing", "drivers": ["Ryan Wood", "Jaxon Evans"], "car": {"make": "Toyota", "model": "GR Supra"}, "primary_sponsor": "Mobil 1", "livery_sponsors": ["Truck Assist"]},
    {"number": "3", "team": "Blanchard Racing Team", "drivers": ["Aaron Cameron", "Zak Best"], "car": {"make": "Ford", "model": "Mustang S650"}, "primary_sponsor": "Liqui Moly", "livery_sponsors": ["Blahst"]}
  ]
}"#;

    #[test]
    fn driver_evidence_finds_one_entry_but_a_shared_team_does_not() {
        let list = parse(BATHURST_EXCERPT).unwrap();
        assert_eq!(
            list.from_evidence(&["Wood".into()])
                .map(|e| e.number.as_str()),
            Some("2")
        );
        assert_eq!(
            list.from_evidence(&["Mostert".into()])
                .map(|e| e.number.as_str()),
            Some("1")
        );
        assert_eq!(
            list.from_evidence(&["Ryan Wood".into(), "Evans".into()])
                .map(|e| e.number.as_str()),
            Some("2")
        );
        // Two Walkinshaw cars: the team alone does not pick one.
        assert!(list.from_evidence(&["Walkinshaw".into()]).is_none());
        assert!(list.from_evidence(&["a sponsor".into()]).is_none());
    }

    #[test]
    fn evidence_match_reports_a_weak_surname_and_a_strong_full_name() {
        let list = parse(BATHURST_EXCERPT).unwrap();
        // One surname word: weak (2). The same word could be a sponsor.
        let weak = list.evidence_match(&["Best".into()]).unwrap();
        assert_eq!((weak.entry.number.as_str(), weak.score), ("3", 2));
        // A full name: strong (3).
        let strong = list.evidence_match(&["Zak Best".into()]).unwrap();
        assert_eq!((strong.entry.number.as_str(), strong.score), ("3", 3));
        // Two drivers' surnames naming one entry: strong (4).
        let two = list
            .evidence_match(&["Wood".into(), "Evans".into()])
            .unwrap();
        assert_eq!((two.entry.number.as_str(), two.score), ("2", 4));
    }

    #[test]
    fn a_multi_letter_label_does_not_find_the_letterless_entry() {
        let list = parse("number,team\n3,Three\n32,Thirty-two\n").unwrap();
        assert!(list.get("GT3").is_none());
        assert!(list.get("RS3").is_none());
        assert_eq!(list.get("3").unwrap().team.as_deref(), Some("Three"));
        // An identical multi-letter entry is still found exactly, and a
        // one-letter class prefix still matches a letterless list entry.
        let labelled = parse("number,team\nGT3,Labelled\n").unwrap();
        assert_eq!(
            labelled.get("GT3").unwrap().team.as_deref(),
            Some("Labelled")
        );
        assert!(labelled.get("3").is_none());
        let plain = parse("number,team\n151,Plain\n").unwrap();
        assert_eq!(plain.get("C151").unwrap().team.as_deref(), Some("Plain"));
    }

    #[test]
    fn a_surname_shared_by_two_entries_is_not_a_match() {
        let json = r#"[
          {"number":"1","drivers":["Alex Jones"]},
          {"number":"2","drivers":["Sam Jones"]}
        ]"#;
        let list = parse(json).unwrap();
        assert!(list.from_evidence(&["Jones".into()]).is_none());
        assert_eq!(
            list.from_evidence(&["Alex Jones".into()])
                .map(|e| e.number.as_str()),
            Some("1")
        );
    }

    #[test]
    fn csv_handles_quotes_commas_and_any_column_order() {
        let csv = "Model,number,TEAM,drivers,make,sponsors\n\
                   \"Mustang, S650\",7,\"Team, Inc.\",Chaz Mostert & Fabian Coulthard,Ford,\"Mobil 1;Optus\"\n\
                   GR Supra,\"0042\",Solo,Ryan Wood / Jaxon Evans,Toyota,\n";
        let list = parse(csv).unwrap();
        let seven = list.get("7").unwrap();
        assert_eq!(seven.team.as_deref(), Some("Team, Inc."));
        assert_eq!(seven.drivers, ["Chaz Mostert", "Fabian Coulthard"]);
        assert_eq!(seven.make.as_deref(), Some("Ford"));
        assert_eq!(seven.model.as_deref(), Some("Mustang, S650"));
        assert_eq!(seven.sponsors, ["Mobil 1", "Optus"]);
        let forty_two = list.get("42").unwrap();
        assert_eq!(forty_two.drivers, ["Ryan Wood", "Jaxon Evans"]);
        assert!(forty_two.sponsors.is_empty());
    }

    #[test]
    fn a_json_list_round_trips_through_csv() {
        let list = parse(BATHURST_EXCERPT).unwrap();
        let again = parse(&list.to_csv()).unwrap();
        assert_eq!(again, list);
    }

    #[test]
    fn csv_number_headings_match_the_keyword_map() {
        let list = parse("No.,Driver,Make\n7,Ann Archer,Ford\n").unwrap();
        let seven = list.get("7").unwrap();
        assert_eq!(seven.drivers, ["Ann Archer"]);
        assert_eq!(seven.make.as_deref(), Some("Ford"));
    }

    #[test]
    fn csv_without_number_column_is_an_error() {
        assert!(parse("team,drivers\nA,B\n").is_err());
    }

    #[test]
    fn json_object_shape() {
        let list = parse(BATHURST_EXCERPT).unwrap();
        let one = list.get("1").unwrap();
        assert_eq!(one.team.as_deref(), Some("Walkinshaw TWG Racing"));
        assert_eq!(one.drivers, ["Chaz Mostert", "Fabian Coulthard"]);
        assert_eq!(one.make.as_deref(), Some("Toyota"));
        assert_eq!(one.model.as_deref(), Some("GR Supra"));
        assert_eq!(one.sponsors, ["Mobil 1", "Optus"]);
        assert_eq!(
            list.get("3").unwrap().model.as_deref(),
            Some("Mustang S650")
        );
    }

    #[test]
    fn json_bare_list_with_flat_make_and_sponsors_array() {
        let text = r#"[
            {"number": 9, "team": "Erebus", "drivers": ["A", "B"], "make": "Chevrolet", "model": "Camaro ZL1", "sponsors": ["Chiko", "Bendix"]},
            {"number": "10", "drivers": [], "primary_sponsor": "Bendix"}
        ]"#;
        let list = parse(text).unwrap();
        let nine = list.get("9").unwrap();
        assert_eq!(nine.make.as_deref(), Some("Chevrolet"));
        assert_eq!(nine.sponsors, ["Chiko", "Bendix"]);
        assert_eq!(list.get("10").unwrap().sponsors, ["Bendix"]);
        assert_eq!(list.get("10").unwrap().make, None);
    }

    #[test]
    fn json_entry_without_number_is_an_error() {
        assert!(parse(r#"{"entries": [{"team": "X"}]}"#).is_err());
    }

    #[test]
    fn lookup_ignores_leading_zeros() {
        let list = parse("number\n007\nA1\n").unwrap();
        assert!(list.get("7").is_some());
        assert!(list.get("0007").is_some());
        assert!(list.get("07").is_some());
        assert!(list.get("8").is_none());
        assert!(list.get("").is_none());
        assert!(list.get("a1").is_some());
    }

    #[test]
    fn an_exact_number_beats_a_class_letter_match() {
        let list = parse("number,team\nC151,Class Car\n151,Plain Car\n").unwrap();
        assert_eq!(list.get("151").unwrap().team.as_deref(), Some("Plain Car"));
        assert_eq!(list.get("0151").unwrap().team.as_deref(), Some("Plain Car"));
        assert_eq!(list.get("C151").unwrap().team.as_deref(), Some("Class Car"));
        // With only the class entry, a plain read still finds it.
        let only = parse("number,team\nC151,Class Car\n").unwrap();
        assert_eq!(only.get("151").unwrap().team.as_deref(), Some("Class Car"));
    }

    #[test]
    fn all_zero_numbers_are_distinct_entries() {
        let list = parse("number,team\n0,Zero\n00,Double zero\n").unwrap();
        assert_eq!(list.get("0").unwrap().team.as_deref(), Some("Zero"));
        assert_eq!(list.get("00").unwrap().team.as_deref(), Some("Double zero"));
        // Kept as written: three zeros are not the same plate as two.
        assert!(list.get("000").is_none());
    }

    #[test]
    fn candidates_and_sponsors_are_distinct_and_sorted() {
        let list = parse(BATHURST_EXCERPT).unwrap();
        assert_eq!(list.candidates(), ["Ford Mustang S650", "Toyota GR Supra"]);
        assert_eq!(
            list.sponsors(),
            ["Blahst", "Liqui Moly", "Mobil 1", "Optus", "Truck Assist"]
        );
    }

    const BATHURST_CSV: &str = "number,team,drivers,make,model,sponsors\n\
        1,Walkinshaw TWG Racing,Chaz Mostert; Fabian Coulthard,Toyota,GR Supra,Mobil 1; Optus\n\
        3,Blanchard Racing Team,Aaron Cameron; Zak Best,Ford,Mustang S650,Liqui Moly; Blahst\n";

    const CHALLENGE_CSV: &str = "number,driver,sponsor,state,make,model,class,cc,group\n\
        78,Garnet Patterson,VB & Duggan Family Racing,SA,Aston Martin,DBR9SS,FC,6000,Supersprint A\n\
        10,David Krusza,Parramatta Vehicle Services,NSW,Toyota,86,IB,2000,Supersprint B\n\
        78,Mark Duggan,Victoria Bitter/Duggan Family Racing,NSW,Aston Martin,DBR9SS,FC,6000,Supersprint B\n\
        10,Marcus Rummler,RETSA Group,NSW,Toyota,86,IB,2000,Supersprint D\n\
        5,Daniel Quimby,FCL Transport Services/MIR Raceline,NSW,Porsche,991.2 GT3 Cup Car,FB,4000,Supersprint A\n";

    const FLYER_CSV: &str = "number,driver,club,junior,year,make,model,class\n\
        16,Andrew Buttriss,Rally Car Club Inc,,2001,Proton,Satria GTI,2R Prod Sports 0 - 2000cc\n\
        289,Stan Nikitaras,The Grand Tour,,2025,Ford,Mustang,2R Prod Sports 4001cc and over\n";

    #[test]
    fn the_bathurst_csv_reads_every_column_and_two_drivers() {
        let list = parse(BATHURST_CSV).unwrap();
        let one = list.get("1").unwrap();
        assert_eq!(one.team.as_deref(), Some("Walkinshaw TWG Racing"));
        assert_eq!(one.drivers, ["Chaz Mostert", "Fabian Coulthard"]);
        assert_eq!(one.make.as_deref(), Some("Toyota"));
        assert_eq!(one.model.as_deref(), Some("GR Supra"));
        assert_eq!(one.sponsors, ["Mobil 1", "Optus"]);
        assert_eq!((one.class.as_deref(), one.group.as_deref()), (None, None));
    }

    #[test]
    fn the_challenge_csv_reads_sponsor_class_and_group() {
        let list = parse(CHALLENGE_CSV).unwrap();
        let five = list.get("5").unwrap();
        assert_eq!(five.drivers, ["Daniel Quimby"]);
        assert_eq!(five.make.as_deref(), Some("Porsche"));
        assert_eq!(five.model.as_deref(), Some("991.2 GT3 Cup Car"));
        // A slash in a sponsor is not a list separator, unlike in drivers.
        assert_eq!(five.sponsors, ["FCL Transport Services/MIR Raceline"]);
        assert_eq!(five.class.as_deref(), Some("FB"));
        assert_eq!(five.group.as_deref(), Some("Supersprint A"));
        assert_eq!(five.team, None);
    }

    #[test]
    fn the_flyer_csv_reads_the_club_as_the_team() {
        let list = parse(FLYER_CSV).unwrap();
        let sixteen = list.get("16").unwrap();
        assert_eq!(sixteen.drivers, ["Andrew Buttriss"]);
        assert_eq!(sixteen.team.as_deref(), Some("Rally Car Club Inc"));
        assert_eq!(sixteen.make.as_deref(), Some("Proton"));
        assert_eq!(sixteen.model.as_deref(), Some("Satria GTI"));
        assert_eq!(sixteen.class.as_deref(), Some("2R Prod Sports 0 - 2000cc"));
        assert_eq!(sixteen.group, None);
    }

    #[test]
    fn a_number_listed_in_two_groups_is_ambiguous_until_the_group_picks_one() {
        let list = parse(CHALLENGE_CSV).unwrap();
        for number in ["78", "10", "078"] {
            assert!(matches!(list.lookup(number, None), Lookup::Ambiguous(f) if f.len() == 2));
        }
        let b = list.lookup("78", Some("Supersprint B"));
        assert!(matches!(&b, Lookup::Unique(e) if e.drivers == ["Mark Duggan"]));
        // The group is matched whatever the case or punctuation.
        assert!(matches!(
            list.lookup("10", Some(" supersprint-d ")),
            Lookup::Unique(e) if e.drivers == ["Marcus Rummler"]
        ));
        // The class also names a group, but two cars in it still tie.
        assert!(matches!(
            list.lookup("78", Some("FC")),
            Lookup::Ambiguous(_)
        ));
        assert!(matches!(list.lookup("5", Some("FB")), Lookup::Unique(_)));
        // Listed once overall, but not in this group: not this group's car.
        assert_eq!(list.lookup("5", Some("Supersprint B")), Lookup::Missing);
        assert_eq!(list.lookup("99", None), Lookup::Missing);
        assert!(matches!(list.lookup("5", None), Lookup::Unique(_)));
    }

    #[test]
    fn a_number_nothing_settles_gives_only_what_its_rows_share() {
        let list = parse(CHALLENGE_CSV).unwrap();
        // Two groups, two drivers: neither is chosen.
        let open = list.resolve("78", None).unwrap();
        assert!(!open.settled);
        assert!(open.entry.drivers.is_empty(), "{:?}", open.entry.drivers);
        // The group settles it, and then the whole entry counts.
        let settled = list.resolve("78", Some("Supersprint B")).unwrap();
        assert!(settled.settled);
        assert_eq!(settled.entry.drivers, ["Mark Duggan"]);
        // Listed, but not in the album's group: another group's car.
        assert_eq!(list.resolve("5", Some("Supersprint B")), None);
        assert_eq!(list.resolve("99", None), None);
        // A group the list does not know is no group at all.
        assert!(list.resolve("5", Some("Superspirnt B")).unwrap().settled);
        assert!(!list.resolve("78", Some("Superspirnt B")).unwrap().settled);
    }

    #[test]
    fn one_car_entered_twice_is_one_car() {
        let list = parse(
            "number,driver,make,model,group\n\
             7,Ann Ash,Ford,Falcon,Race 1\n7,Ann Ash,Ford,Falcon,Race 2\n\
             8,Ben Birch,Ford,Falcon,Race 1\n8,Cal Cook,Ford,Falcon,Race 2\n",
        )
        .unwrap();
        let seven = list.resolve("7", None).unwrap();
        assert!(seven.settled);
        assert_eq!(seven.entry.drivers, ["Ann Ash"]);
        assert_eq!(seven.entry.group, None);
        // Two drivers share car 8: the car is known, the driver is not.
        let eight = list.resolve("8", None).unwrap();
        assert!(!eight.settled);
        assert_eq!(eight.entry.model.as_deref(), Some("Falcon"));
        assert!(eight.entry.drivers.is_empty());
    }

    #[test]
    fn class_and_group_survive_the_csv_round_trip() {
        let list = parse(CHALLENGE_CSV).unwrap();
        assert_eq!(parse(&list.to_csv()).unwrap(), list);
        let json = r#"[{"number":"3","make":"Ford","class":"A","group":"G1"}]"#;
        let list = parse(json).unwrap();
        assert_eq!(list.get("3").unwrap().group.as_deref(), Some("G1"));
        assert_eq!(parse(&list.to_csv()).unwrap(), list);
    }

    #[test]
    fn empty_list() {
        let list = parse("number,team\n").unwrap();
        assert!(list.is_empty());
        assert!(list.candidates().is_empty());
    }
}
