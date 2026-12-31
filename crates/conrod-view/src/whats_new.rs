//! "What's new": version order, which entries to open, and when the sheet shows
//! by itself.
//!
//! Port of `frontend/src/lib/whatsNew.mjs`. Release-note bodies stay English on
//! purpose: they are historical release records.

/// The key the version last seen is remembered under.
pub const SEEN_KEY: &str = "conrod:whats-new-seen";

/// One release entry. `sections` and the other note fields belong to the note
/// renderer; order and visibility only need the version.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    pub version: Option<String>,
    pub unreleased: bool,
}

impl Entry {
    pub fn new(version: &str) -> Entry {
        Entry {
            version: Some(version.to_string()),
            unreleased: false,
        }
    }

    pub fn unreleased(version: &str) -> Entry {
        Entry {
            version: Some(version.to_string()),
            unreleased: true,
        }
    }
}

/// Parse `X.Y.Z` (an optional leading `v`, an optional pre-release suffix).
fn parse_version(text: &str) -> Option<(&str, &str, &str, Option<&str>)> {
    let text = text.strip_prefix('v').unwrap_or(text);
    let mut parts = text.splitn(3, '.');
    let major = parts.next()?;
    let minor = parts.next()?;
    let rest = parts.next()?;
    if !major.chars().all(|c| c.is_ascii_digit()) || major.is_empty() {
        return None;
    }
    if !minor.chars().all(|c| c.is_ascii_digit()) || minor.is_empty() {
        return None;
    }
    let (patch, pre) = match rest.split_once('-') {
        Some((patch, pre)) => (patch, Some(pre)),
        None => (rest, None),
    };
    if !patch.chars().all(|c| c.is_ascii_digit()) || patch.is_empty() {
        return None;
    }
    if let Some(pre) = pre {
        let valid = pre
            .split('.')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric()));
        if !valid {
            return None;
        }
    }
    Some((major, minor, patch, pre))
}

/// Oldest first: numbers, then a pre-release before its stable release
/// (`1.0.0-beta.2 < 1.0.0-beta.10 < 1.0.0`).
pub fn compare_versions(a: &str, b: &str) -> i32 {
    let (Some(pa), Some(pb)) = (parse_version(a), parse_version(b)) else {
        return match a.cmp(b) {
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => 1,
        };
    };
    for index in 0..3 {
        let x: i64 = [pa.0, pa.1, pa.2][index].parse().unwrap_or(0);
        let y: i64 = [pb.0, pb.1, pb.2][index].parse().unwrap_or(0);
        if x != y {
            return if x < y { -1 } else { 1 };
        }
    }
    match (pa.3, pb.3) {
        (None, None) => 0,
        (Some(_), None) => -1,
        (None, Some(_)) => 1,
        (Some(x), Some(y)) => {
            let x = x.split('.').collect::<Vec<_>>();
            let y = y.split('.').collect::<Vec<_>>();
            for index in 0..x.len().max(y.len()) {
                let (Some(xi), Some(yi)) = (x.get(index), y.get(index)) else {
                    return if x.get(index).is_none() { -1 } else { 1 };
                };
                let numeric = xi.chars().all(|c| c.is_ascii_digit())
                    && yi.chars().all(|c| c.is_ascii_digit());
                let diff = if numeric {
                    let xi: i64 = xi.parse().unwrap_or(0);
                    let yi: i64 = yi.parse().unwrap_or(0);
                    xi - yi
                } else {
                    match xi.cmp(yi) {
                        std::cmp::Ordering::Less => -1,
                        std::cmp::Ordering::Equal => 0,
                        std::cmp::Ordering::Greater => 1,
                    }
                };
                if diff != 0 {
                    return diff as i32;
                }
            }
            0
        }
    }
}

pub fn is_version(value: Option<&str>) -> bool {
    value
        .map(|text| parse_version(text).is_some())
        .unwrap_or(false)
}

/// Released entries only (an "Unreleased" entry never reaches a user), newest first.
pub fn order_entries(entries: Option<&[Entry]>) -> Vec<&Entry> {
    let mut kept: Vec<&Entry> = entries
        .unwrap_or(&[])
        .iter()
        .filter(|entry| is_version(entry.version.as_deref()) && !entry.unreleased)
        .collect();
    kept.sort_by(|a, b| {
        compare_versions(
            b.version.as_deref().unwrap_or(""),
            a.version.as_deref().unwrap_or(""),
        )
        .cmp(&0)
    });
    kept
}

/// The clean version (`1.0.0`, no leading `v`) or `None`.
fn clean(version: Option<&str>) -> Option<String> {
    let version = version?;
    parse_version(version)?;
    Some(version.strip_prefix('v').unwrap_or(version).to_string())
}

/// The sheet opens by itself once per new version: when this build has an entry
/// and the version last seen is older (or there is none).
pub fn should_show_whats_new(
    current: Option<&str>,
    last_seen: Option<&str>,
    entries: Option<&[Entry]>,
) -> bool {
    let Some(now) = clean(current) else {
        return false;
    };
    let ordered = order_entries(entries);
    if !ordered
        .iter()
        .any(|entry| clean(entry.version.as_deref()).as_deref() == Some(now.as_str()))
    {
        return false;
    }
    let Some(seen) = clean(last_seen) else {
        return true;
    };
    compare_versions(&now, &seen) > 0
}

/// The storage the version last seen lives in. A blocked store reads as never seen.
pub trait SeenStore {
    fn get_item(&self, key: &str) -> Option<String>;
    fn set_item(&mut self, key: &str, value: &str);
}

/// The version last seen, or `None`.
pub fn read_seen(storage: Option<&dyn SeenStore>) -> Option<String> {
    clean(storage?.get_item(SEEN_KEY).as_deref())
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// "20 Nov 2026" from a `YYYY-MM-DD` date; `None` for anything else.
pub fn format_date(date: Option<&str>) -> Option<String> {
    let date = date?;
    let bytes = date.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let part = |from: usize, to: usize| -> Option<&str> {
        let slice = date.get(from..to)?;
        slice.chars().all(|c| c.is_ascii_digit()).then_some(slice)
    };
    let (year, month, day) = (part(0, 4)?, part(5, 7)?, part(8, 10)?);
    let month: usize = month.parse().ok()?;
    if !(1..=12).contains(&month) {
        return None;
    }
    let day: i64 = day.parse().ok()?;
    Some(format!("{} {} {}", day, MONTHS[month - 1], year))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A store that refuses everything, like a blocked browser store.
    struct Broken;

    impl SeenStore for Broken {
        fn get_item(&self, _key: &str) -> Option<String> {
            None
        }

        fn set_item(&mut self, _key: &str, _value: &str) {}
    }

    fn entry(version: &str) -> Entry {
        Entry::new(version)
    }

    fn versions(entries: &[&Entry]) -> Vec<String> {
        entries
            .iter()
            .map(|entry| entry.version.clone().unwrap_or_default())
            .collect()
    }

    #[test]
    fn compare_versions_orders_by_number_then_puts_a_prerelease_before_its_stable_release() {
        assert!(compare_versions("1.0.0", "1.0.1") < 0);
        assert!(compare_versions("1.1.0", "1.0.9") > 0);
        assert!(compare_versions("1.0.0-beta.2", "1.0.0-beta.10") < 0);
        assert!(compare_versions("1.0.0-beta.9", "1.0.0") < 0);
        assert_eq!(compare_versions("1.0.0", "1.0.0"), 0);
        assert_eq!(compare_versions("1.0.0-beta.1", "1.0.0-beta.1"), 0);
    }

    #[test]
    fn is_version_only_accepts_an_x_y_z_shape_with_or_without_a_leading_v() {
        assert!(is_version(Some("1.0.0")));
        assert!(is_version(Some("v1.0.0-beta.3")));
        assert!(!is_version(Some("Unreleased")));
        assert!(!is_version(None));
        assert!(!is_version(Some("42")));
    }

    #[test]
    fn order_entries_drops_the_unreleased_entry_and_sorts_released_ones_newest_first() {
        let entries = [
            entry("0.6.0"),
            Entry::unreleased("Unreleased"),
            entry("1.0.0-beta.2"),
            entry("1.0.0-beta.10"),
            entry("not-a-version"),
        ];
        assert_eq!(
            versions(&order_entries(Some(&entries))),
            ["1.0.0-beta.10", "1.0.0-beta.2", "0.6.0"]
        );
        assert!(order_entries(None).is_empty());
    }

    #[test]
    fn should_show_opens_once_per_version_bump_never_on_a_downgrade() {
        let entries = [entry("1.0.0"), entry("1.1.0")];
        let show = |current, last_seen| should_show_whats_new(current, last_seen, Some(&entries));
        assert!(show(Some("1.1.0"), None));
        assert!(show(Some("1.1.0"), Some("1.0.0")));
        assert!(!show(Some("1.0.0"), Some("1.1.0")));
        assert!(!show(Some("1.1.0"), Some("1.1.0")));
        assert!(!show(None, None));
        // The running build has no entry of its own: nothing to show.
        assert!(!show(Some("1.2.0"), Some("1.0.0")));
    }

    #[test]
    fn read_seen_degrades_to_never_seen_when_storage_throws_or_is_missing() {
        let broken = Broken;
        assert_eq!(read_seen(Some(&broken)), None);
        assert_eq!(read_seen(None), None);
    }

    #[test]
    fn format_date_turns_a_short_date_into_a_human_one_and_rejects_anything_else() {
        assert_eq!(format_date(Some("2026-11-20")), Some("20 Nov 2026".into()));
        assert_eq!(format_date(Some("2026-01-05")), Some("5 Jan 2026".into()));
        assert_eq!(format_date(None), None);
        assert_eq!(format_date(Some("not a date")), None);
        assert_eq!(format_date(Some("2026-13-01")), None);
    }
}
