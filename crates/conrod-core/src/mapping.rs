//! Race number -> driver / team / class keywords, from an entry list CSV.
//!
//! The CSV needs a number column; every other column becomes a keyword, so
//! a two-column grid and a full entry list both load with no configuration.
//!
//! A club day lists one number in several groups, with a different driver in
//! each. Those rows give the keywords they share; the rest only where the car
//! is known by its driver, so no file is given another car's driver.

use std::collections::HashMap;

/// Column names accepted as the number column, in order of preference.
const NUMBER_FIELDS: [&str; 7] = [
    "number",
    "no",
    "no.",
    "num",
    "car",
    "race number",
    "racenumber",
];

/// (column, value) in column order.
type Row = Vec<(String, String)>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NumberMap {
    /// Canonical number -> its row, or what its rows share.
    pub rows: HashMap<String, Row>,
    /// The numbers whose rows differ, with every one of them.
    several: HashMap<String, Vec<Row>>,
}

impl NumberMap {
    /// The row for a car number: the exact key first, then any row whose number
    /// names the same competitor (a class letter may be on one side only).
    /// Where a number has several rows, the one that names `driver`.
    fn row(&self, number: &str, driver: Option<&str>) -> Option<&Row> {
        let key = canonical(number);
        let (key, shared) = match self.rows.get_key_value(&key) {
            Some(found) => found,
            None => self
                .rows
                .iter()
                .find(|(n, _)| crate::race_number::same(n, number))?,
        };
        let named = driver.map(words).filter(|d| !d.is_empty());
        let (Some(rows), Some(driver)) = (self.several.get(key), named) else {
            return Some(shared);
        };
        let mut of_driver = rows
            .iter()
            .filter(|row| row.iter().any(|(_, value)| words(value) == driver));
        match (of_driver.next(), of_driver.next()) {
            (Some(row), None) => Some(row),
            _ => Some(shared),
        }
    }

    /// Parse entry-list CSV text. Errors only when there is a header but no
    /// number column; an empty file is an empty map.
    pub fn parse(text: &str) -> Result<NumberMap, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut reader = csv::ReaderBuilder::new()
            .has_headers(false)
            .flexible(true)
            .from_reader(text.as_bytes());
        let mut records = reader.records();
        let header: Vec<String> = match records.next() {
            Some(Ok(record)) => record.iter().map(str::to_string).collect(),
            Some(Err(e)) => return Err(e.to_string()),
            None => return Ok(NumberMap::default()),
        };
        let Some(number_field) = find_number_field(&header) else {
            return Err(format!("no 'number' column (found: {header:?})"));
        };

        let mut listed: HashMap<String, Vec<Row>> = HashMap::new();
        for record in records {
            let record = record.map_err(|e| e.to_string())?;
            if record.len() == 1 && record.get(0) == Some("") {
                continue; // a blank line -- nothing to read
            }
            // dict(zip(header, record)): a repeated column name keeps its
            // first position and its last value; surplus cells are dropped.
            let mut cells: Vec<(&str, &str)> = Vec::new();
            for (name, value) in header.iter().zip(record.iter()) {
                match cells.iter_mut().find(|(n, _)| *n == name.as_str()) {
                    Some(cell) => cell.1 = value,
                    None => cells.push((name, value)),
                }
            }
            let number = cells
                .iter()
                .find(|(n, _)| *n == number_field)
                .map_or("", |c| c.1);
            let key = canonical(number);
            // A number cell with no digit at all is text (a header repeat, a
            // note), not a competitor: keep it out of the map. `key` itself
            // returns the text as typed so comparisons still work elsewhere.
            if key.is_empty() || crate::race_number::digits(&key).is_empty() {
                continue;
            }
            let mut row = Row::new();
            for (name, value) in cells {
                let value = value.trim();
                if name.is_empty() || name == number_field || value.is_empty() {
                    continue;
                }
                let name = name.trim().to_string();
                match row.iter_mut().find(|(n, _)| *n == name) {
                    Some(cell) => cell.1 = value.to_string(),
                    None => row.push((name, value.to_string())),
                }
            }
            let same_number = listed.entry(key).or_default();
            if !same_number.contains(&row) {
                same_number.push(row);
            }
        }
        let mut map = NumberMap::default();
        for (key, mut rows) in listed {
            if rows.len() > 1 {
                let mut shared = rows[0].clone();
                shared.retain(|cell| rows.iter().all(|row| row.contains(cell)));
                map.rows.insert(key.clone(), shared);
                map.several.insert(key, rows);
            } else {
                map.rows.insert(key, rows.remove(0));
            }
        }
        Ok(map)
    }

    /// Keywords to write for one detected number. `driver` is who the car is
    /// known to belong to, which tells rows for one number apart.
    pub fn keywords_for(&self, number: &str, prefix: &str, driver: Option<&str>) -> Vec<String> {
        let mut out = vec![
            format!("{prefix}{number}"),
            format!("{prefix}#{number}"),
            format!("{prefix}Car {number}"),
        ];
        if let Some(row) = self.row(number, driver) {
            for (_, value) in row {
                // A cell may hold several values, e.g. "Repco;Castrol".
                for part in value.replace(';', ",").split(',') {
                    let part = part.trim();
                    if !part.is_empty() {
                        out.push(format!("{prefix}{part}"));
                    }
                }
            }
        }
        let mut seen = std::collections::HashSet::new();
        out.retain(|k| seen.insert(k.clone()));
        out
    }

    pub fn describe(&self, number: &str) -> String {
        self.row(number, None)
            .map(|row| {
                row.iter()
                    .map(|(_, v)| v.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

fn find_number_field(fields: &[String]) -> Option<&str> {
    NUMBER_FIELDS.iter().find_map(|candidate| {
        fields
            .iter()
            .find(|f| !f.is_empty() && f.trim().to_lowercase() == *candidate)
            .map(String::as_str)
    })
}

/// "#07 " and "7" are the same competitor as far as lookup is concerned, and a
/// class letter (`C151`) is optional when the other side omits it.
pub fn canonical(value: &str) -> String {
    crate::race_number::key(value)
}

/// Lower-case words joined by single spaces, punctuation dropped, so
/// "Ann Ash;Ben Birch" in a cell is "Ann Ash, Ben Birch" on a car.
fn words(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_with_two_drivers_gives_neither_until_the_driver_is_known() {
        let map = NumberMap::parse(
            "number,driver,make,group\n\
             78,Garnet Gray,Mazda,Group A\n\
             78,Mark Moss;Nia Nash,Mazda,Group B\n\
             5,Dan Dale,Ford,Group A\n\
             5,Dan Dale,Ford,Group A\n",
        )
        .unwrap();
        assert_eq!(
            map.keywords_for("78", "", None),
            ["78", "#78", "Car 78", "Mazda"]
        );
        assert_eq!(map.describe("78"), "Mazda");
        // The car's own entry says who drives it, however the cell joins them.
        let words = map.keywords_for("078", "", Some("Mark Moss, Nia Nash"));
        assert!(words.contains(&"Mark Moss".into()) && words.contains(&"Group B".into()));
        assert!(!words.contains(&"Garnet Gray".into()));
        // A driver no row has settles nothing.
        assert!(!map
            .keywords_for("78", "", Some("Moss"))
            .contains(&"Mark Moss".into()));
        // The same row twice is one car.
        assert_eq!(map.describe("5"), "Dan Dale, Ford, Group A");
    }
}
