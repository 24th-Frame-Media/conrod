//! What the statistics of an album or of the whole library show: the figures on
//! top, the sharpness of the subjects, and short lists of what was used.
//!
//! Every function takes the parsed engine payload and returns finished words, so
//! the two sheets lay the same things out.

use crate::i18n::{fmt_number, t, tx, utc_parts, MONTHS};
use crate::shot::{format_aperture, format_bytes, format_focal, format_shutter};
use crate::types::{ShootStats, StatName, StatValue};

/// One figure: what it is, its value, and a line or two on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatsTile {
    pub key: String,
    pub label: String,
    pub value: String,
    pub sub: Option<String>,
}

/// One row of a list: its words, how often, and a bar against the longest.
#[derive(Debug, Clone, PartialEq)]
pub struct StatsRow {
    pub label: String,
    pub count: String,
    /// 0..1.
    pub bar: f64,
}

/// One list: its title, the ends of what was used (or how many rows are not
/// shown), and the rows, longest first.
#[derive(Debug, Clone, PartialEq)]
pub struct StatsList {
    pub title: String,
    pub note: String,
    pub rows: Vec<StatsRow>,
}

/// How many rows a list shows.
const ROWS: usize = 4;

/// How a segment of the sharpness bar is coloured: "good", "warn" or "bad".
pub type SegmentTone = &'static str;

/// One segment of the sharpness bar.
#[derive(Debug, Clone, PartialEq)]
pub struct QualitySegment {
    pub key: &'static str,
    pub label: String,
    pub tone: SegmentTone,
    pub count: String,
    pub percent: i64,
}

fn number(value: i64) -> String {
    fmt_number(value as f64)
}

/// A part of a whole as a whole percent; `None` when the whole is empty.
pub fn share_percent(part: i64, whole: i64) -> Option<i64> {
    (whole > 0).then(|| {
        ((part.max(0) as f64 / whole as f64) * 100.0)
            .round()
            .min(100.0) as i64
    })
}

/// "45 min", "5 h 39 min", "41 h".
pub fn shooting_time(seconds: Option<f64>) -> Option<String> {
    let minutes = (seconds.filter(|seconds| seconds.is_finite())? / 60.0).round() as i64;
    match (minutes / 60, minutes % 60) {
        (0, 0) => None,
        (0, minutes) => Some(format!("{minutes} min")),
        (hours, minutes) if hours < 10 && minutes > 0 => Some(format!("{hours} h {minutes} min")),
        (hours, minutes) => Some(format!("{} h", number(hours + i64::from(minutes >= 30)))),
    }
}

/// When a shoot was: "11 Oct 2026" over "09:34–15:13", or "8–11 Oct 2026" when
/// it took several days.
pub fn taken_when(from: Option<f64>, to: Option<f64>) -> Option<String> {
    let ends = |at: Option<f64>| utc_parts(at.filter(|at| at.is_finite() && *at > 0.0)?);
    let (a, b) = (ends(from)?, ends(to)?);
    let month = |month: u32| MONTHS[month as usize - 1];
    Some(if (a.0, a.1, a.2) == (b.0, b.1, b.2) {
        format!(
            "{} {} {}\n{:02}:{:02}–{:02}:{:02}",
            a.2,
            month(a.1),
            a.0,
            a.3,
            a.4,
            b.3,
            b.4
        )
    } else if (a.0, a.1) == (b.0, b.1) {
        format!("{}–{} {} {}", a.2, b.2, month(b.1), b.0)
    } else if a.0 == b.0 {
        format!("{} {}–{} {} {}", a.2, month(a.1), b.2, month(b.1), b.0)
    } else {
        format!(
            "{} {} {}–{} {} {}",
            a.2,
            month(a.1),
            a.0,
            b.2,
            month(b.1),
            b.0
        )
    })
}

/// A photo's size on average; `None` without photos.
fn average_bytes(size: Option<i64>, photos: i64) -> Option<f64> {
    (photos > 0).then_some(size?.max(0) as f64 / photos as f64)
}

/// The lines under a figure, one below the other.
fn sub(lines: impl IntoIterator<Item = Option<String>>) -> Option<String> {
    let lines: Vec<String> = lines.into_iter().flatten().collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

pub(crate) fn tile(key: &str, label: &str, value: String, sub: Option<String>) -> StatsTile {
    StatsTile {
        key: key.to_string(),
        label: t(label, None, None),
        value,
        sub,
    }
}

/// "{count} hidden copies", when there are some.
pub(crate) fn hidden_copies(count: Option<i64>) -> Option<String> {
    Some(match count.filter(|count| *count > 0)? {
        1 => t("1 hidden copy", None, None),
        count => t(
            "{count} hidden copies",
            Some(&[("count", number(count))]),
            None,
        ),
    })
}

/// "35% of photos".
pub(crate) fn of_photos(count: i64, photos: i64) -> Option<String> {
    let percent = share_percent(count, photos)?;
    Some(t(
        "{percent}% of photos",
        Some(&[("percent", percent.to_string())]),
        None,
    ))
}

/// The figures of an album.
pub fn shoot_tiles(stats: &ShootStats) -> Vec<StatsTile> {
    let photos = stats.frames.unwrap_or(0);
    let mut tiles = Vec::new();
    if photos > 0 {
        let bursts = stats
            .bursts
            .filter(|bursts| *bursts > 0 && *bursts < photos);
        let bursts = bursts.map(|bursts| match bursts {
            1 => t("in 1 burst", None, None),
            _ => t(
                "in {count} bursts",
                Some(&[("count", number(bursts))]),
                None,
            ),
        });
        tiles.push(tile(
            "photos",
            "Photos",
            number(photos),
            sub([bursts, hidden_copies(stats.copies_hidden)]),
        ));
    }
    if let Some(size) = format_bytes(stats.size_bytes.map(|size| size as f64)) {
        let one = format_bytes(average_bytes(stats.size_bytes, photos));
        let one = one.map(|size| t("{size} a photo", Some(&[("size", size)]), None));
        tiles.push(tile("size", "Size", size, one));
    }
    if let Some(time) = shooting_time(stats.shooting_seconds) {
        let when = taken_when(stats.taken_from, stats.taken_to);
        tiles.push(tile("time", "Time shooting", time, when));
    }
    if let Some(keepers) = stats.keepers {
        let rejected = stats.rejected.filter(|rejected| *rejected > 0);
        let rejected =
            rejected.map(|count| t("{count} rejected", Some(&[("count", number(count))]), None));
        tiles.push(tile(
            "keepers",
            "Keepers",
            number(keepers),
            sub([of_photos(keepers, photos), rejected]),
        ));
    }
    tiles.extend(lightroom_tile(stats));
    tiles
}

/// How many of the keepers Lightroom's flags agree with, once an import has
/// read them.
fn lightroom_tile(stats: &ShootStats) -> Option<StatsTile> {
    let found = stats.catalog_match.as_ref()?;
    let percent = share_percent(found.matched, found.compared)?;
    Some(tile(
        "lightroom",
        "Picked in Lightroom",
        format!("{percent}%"),
        Some(t(
            "{matched} of {compared} keepers",
            Some(&[
                ("matched", number(found.matched)),
                ("compared", number(found.compared)),
            ]),
            None,
        )),
    ))
}

/// The biggest rows, longest first, and how many are left out.
fn top<T>(items: &[T], count: impl Fn(&T) -> i64) -> (Vec<&T>, usize) {
    let mut rows: Vec<&T> = items.iter().filter(|item| count(item) > 0).collect();
    rows.sort_by_key(|item| std::cmp::Reverse(count(item)));
    let more = rows.len().saturating_sub(ROWS);
    rows.truncate(ROWS);
    (rows, more)
}

fn list(title: &str, note: String, rows: Vec<(String, i64)>) -> Option<StatsList> {
    let most = rows
        .iter()
        .map(|(_, count)| *count)
        .max()
        .filter(|most| *most > 0)?;
    Some(StatsList {
        title: t(title, None, None),
        note,
        rows: rows
            .into_iter()
            .map(|(label, count)| StatsRow {
                label,
                count: number(count),
                bar: count as f64 / most as f64,
            })
            .collect(),
    })
}

/// Cameras or lenses.
fn names(title: &str, items: &[StatName]) -> Option<StatsList> {
    let (rows, more) = top(items, |item| item.count);
    let note = if more > 0 {
        t(
            "{count} more",
            Some(&[("count", number(more as i64))]),
            None,
        )
    } else {
        String::new()
    };
    list(
        title,
        note,
        rows.iter()
            .map(|item| (item.name.trim().to_string(), item.count))
            .collect(),
    )
}

/// What one setting was put to, and its ends.
fn values(
    title: &str,
    items: &[StatValue],
    words: impl Fn(Option<f64>) -> Option<String>,
) -> Option<StatsList> {
    let (rows, _) = top(items, |item| item.count);
    let used = || {
        items
            .iter()
            .filter(|item| item.count > 0)
            .filter_map(|item| item.value.filter(|value| value.is_finite() && *value > 0.0))
    };
    let note = match (used().reduce(f64::min), used().reduce(f64::max)) {
        (Some(low), Some(high)) if low < high => ends(words(Some(low))?, &words(Some(high))?),
        _ => String::new(),
    };
    let rows = rows
        .iter()
        .filter_map(|item| Some((words(item.value)?, item.count)))
        .collect();
    list(title, note, rows)
}

/// "100–4,000", "ƒ/1.8–ƒ/11", "18–600 mm": a unit both have is said once.
fn ends(low: String, high: &str) -> String {
    let unit = high.find(' ').map_or("", |at| &high[at..]);
    format!("{}–{high}", low.strip_suffix(unit).unwrap_or(&low))
}

/// The cameras by the name of the body, without the serial number some files
/// add, unless it is what tells two of them apart.
pub(crate) fn cameras(items: &[StatName]) -> Vec<StatName> {
    let short: Vec<String> = items
        .iter()
        .map(|item| crate::inspector::without_serial(item.name.trim()))
        .collect();
    items
        .iter()
        .zip(&short)
        .filter(|(item, _)| item.count > 0)
        .map(|(item, name)| StatName {
            name: if short.iter().filter(|other| *other == name).count() > 1 {
                item.name.trim().to_string()
            } else {
                name.clone()
            },
            count: item.count,
        })
        .collect()
}

/// What the sheet is about: the album or how many of them, and the camera when
/// there was one.
pub fn lede(about: &str, stats: &ShootStats) -> String {
    match cameras(&stats.cameras).as_slice() {
        [only] => format!("{about} · {}", only.name),
        _ => about.to_string(),
    }
}

/// What the camera's focus point and the panning say about the photos.
fn focus(stats: &ShootStats) -> Option<StatsList> {
    let af = stats.af.clone().unwrap_or_default();
    let mut rows: Vec<(String, i64)> = [
        ("Panning shots", stats.pans.unwrap_or(0)),
        ("Focus point beside the subject", af.off_subject),
        ("No subject found", af.no_subject),
        ("Soft where the camera focused", af.soft),
        ("No focus point in the file", af.missing),
    ]
    .into_iter()
    .filter(|(_, count)| *count > 0)
    .map(|(words, count)| (t(words, None, None), count))
    .collect();
    rows.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    list("Focus", String::new(), rows)
}

/// The lists, in reading order. One camera needs none: [`lede`] names it.
pub fn lists(stats: &ShootStats) -> Vec<StatsList> {
    let cameras = cameras(&stats.cameras);
    [
        (cameras.len() > 1)
            .then(|| names("Cameras", &cameras))
            .flatten(),
        names("Lenses", &stats.lenses),
        values("Focal length", &stats.focal_lengths, format_focal),
        values("Aperture", &stats.f_numbers, format_aperture),
        values("Shutter speed", &stats.shutters, format_shutter),
        values("ISO", &stats.isos, |iso| Some(number(iso?.round() as i64))),
        focus(stats),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The subjects somebody or something measured the sharpness of.
pub(crate) fn measured(stats: &ShootStats) -> i64 {
    [stats.sharp, stats.soft, stats.blurred]
        .iter()
        .flatten()
        .map(|count| count.max(&0))
        .sum()
}

/// The sharpness bar: how many subjects are sharp, soft and blurred.
pub fn sharpness(stats: &ShootStats) -> Vec<QualitySegment> {
    let all = measured(stats);
    [
        ("sharp", tx("Sharp"), "good", stats.sharp),
        ("soft", tx("Soft"), "warn", stats.soft),
        ("blurred", tx("Blurred"), "bad", stats.blurred),
    ]
    .into_iter()
    .filter_map(|(key, label, tone, count)| {
        let count = count.filter(|count| *count > 0)?;
        Some(QualitySegment {
            key,
            label: label.to_string(),
            tone,
            count: number(count),
            percent: share_percent(count, all)?,
        })
    })
    .collect()
}

/// What the bar is a share of.
pub fn sharpness_note(stats: &ShootStats) -> String {
    match measured(stats) {
        0 => String::new(),
        1 => t("1 subject", None, None),
        count => t("{count} subjects", Some(&[("count", number(count))]), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::__reset_for_tests;
    use crate::types::{AfCounts, CatalogMatch};

    fn name(name: &str, count: i64) -> StatName {
        StatName {
            name: name.to_string(),
            count,
        }
    }

    fn value(value: f64, count: i64) -> StatValue {
        StatValue {
            value: Some(value),
            count,
        }
    }

    fn stats() -> ShootStats {
        ShootStats {
            frames: Some(6912),
            size_bytes: Some(6912 * 20 * 1024 * 1024),
            cameras: vec![name("Canon EOS R7", 6912)],
            lenses: vec![name("RF24-70mm", 1912), name("EF100-400mm", 5000)],
            f_numbers: vec![value(5.6, 3120), value(4.0, 2010)],
            shutters: vec![value(0.001, 2400), value(0.00125, 1200), value(0.05, 12)],
            isos: vec![value(100.0, 3000), value(6400.0, 900), value(400.0, 3012)],
            focal_lengths: vec![value(100.0, 1000), value(400.0, 5000)],
            pans: Some(12),
            bursts: Some(824),
            blurred: Some(246),
            soft: Some(5204),
            sharp: Some(3284),
            af: Some(AfCounts {
                frames: 6912,
                missing: 10,
                off_subject: 123,
                no_subject: 80,
                soft: 0,
            }),
            keepers: Some(1023),
            rejected: Some(123),
            taken_from: Some(1_759_914_720.0),
            taken_to: Some(1_759_938_660.0),
            shooting_seconds: Some(23_940.0),
            ..ShootStats::default()
        }
    }

    fn named<'a>(lists: &'a [StatsList], title: &str) -> &'a StatsList {
        lists.iter().find(|list| list.title == title).unwrap()
    }

    fn labels(list: &StatsList) -> Vec<&str> {
        list.rows.iter().map(|row| row.label.as_str()).collect()
    }

    #[test]
    fn a_share_is_a_whole_percent_and_nothing_when_the_whole_is_empty() {
        assert_eq!(share_percent(3150, 6912), Some(46));
        assert_eq!(share_percent(9000, 6912), Some(100));
        assert_eq!(share_percent(-2, 6912), Some(0));
        assert_eq!(share_percent(10, 0), None);
    }

    #[test]
    fn a_time_is_short_enough_for_a_figure() {
        for (seconds, words) in [
            (45.0 * 60.0, "45 min"),
            (3600.0, "1 h"),
            (20_340.0, "5 h 39 min"),
            (39_000.0, "11 h"),
            (147_000.0, "41 h"),
        ] {
            assert_eq!(shooting_time(Some(seconds)).as_deref(), Some(words));
        }
        assert_eq!(shooting_time(Some(0.0)), None);
        assert_eq!(shooting_time(None), None);
    }

    #[test]
    fn one_day_has_its_hours_and_several_have_their_dates() {
        let day = 86_400.0;
        let at = 1_759_914_720.0;
        let when = |to: f64| taken_when(Some(at), Some(to)).unwrap();
        assert_eq!(when(1_759_938_660.0), "8 Oct 2025\n09:12–15:51");
        assert_eq!(when(at + 3.0 * day), "8–11 Oct 2025");
        assert_eq!(when(at + 30.0 * day), "8 Oct–7 Nov 2025");
        assert_eq!(when(at + 100.0 * day), "8 Oct 2025–16 Jan 2026");
        assert_eq!(taken_when(None, Some(at)), None);
    }

    #[test]
    fn an_album_has_its_figures_with_a_line_on_each() {
        __reset_for_tests();
        let tiles = shoot_tiles(&stats());
        let row: Vec<(&str, &str, &str)> = tiles
            .iter()
            .map(|tile| {
                (
                    tile.label.as_str(),
                    tile.value.as_str(),
                    tile.sub.as_deref().unwrap_or(""),
                )
            })
            .collect();
        assert_eq!(
            row,
            [
                ("Photos", "6,912", "in 824 bursts"),
                ("Size", "135 GB", "20 MB a photo"),
                ("Time shooting", "6 h 39 min", "8 Oct 2025\n09:12–15:51"),
                ("Keepers", "1,023", "15% of photos\n123 rejected"),
            ]
        );
        assert!(shoot_tiles(&ShootStats::default()).is_empty());
    }

    #[test]
    fn lightroom_has_a_figure_only_once_it_was_read() {
        __reset_for_tests();
        let with = |matched, compared| ShootStats {
            catalog_match: Some(CatalogMatch {
                matched,
                compared,
                percent: None,
            }),
            ..stats()
        };
        assert_eq!(shoot_tiles(&with(0, 0)).len(), 4);
        let tiles = shoot_tiles(&with(52, 72));
        assert_eq!(tiles.len(), 5);
        assert_eq!(tiles[4].value, "72%");
        assert_eq!(tiles[4].sub.as_deref(), Some("52 of 72 keepers"));
    }

    #[test]
    fn the_lists_are_longest_first_with_the_ends_of_what_was_used() {
        __reset_for_tests();
        let lists = lists(&stats());
        let titles: Vec<&str> = lists.iter().map(|list| list.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Lenses",
                "Focal length",
                "Aperture",
                "Shutter speed",
                "ISO",
                "Focus"
            ],
            "one camera is named above, not listed"
        );
        let lenses = named(&lists, "Lenses");
        assert_eq!(labels(lenses), ["EF100-400mm", "RF24-70mm"]);
        assert_eq!(lenses.rows[0].count, "5,000");
        assert_eq!(lenses.rows[0].bar, 1.0);
        assert!((lenses.rows[1].bar - 0.3824).abs() < 1e-9);
        let note = |title: &str| named(&lists, title).note.clone();
        assert_eq!(note("Focal length"), "100–400 mm");
        assert_eq!(note("Aperture"), "ƒ/4–ƒ/5.6");
        assert_eq!(note("Shutter speed"), "1/1000–1/20 s");
        assert_eq!(note("ISO"), "100–6,400");
        assert_eq!(labels(named(&lists, "ISO")), ["400", "100", "6,400"]);
        assert_eq!(
            labels(named(&lists, "Focus")),
            [
                "Focus point beside the subject",
                "No subject found",
                "Panning shots",
                "No focus point in the file"
            ]
        );
    }

    #[test]
    fn a_long_list_says_how_many_it_leaves_out() {
        __reset_for_tests();
        let lenses = (1..=6).map(|n| name(&format!("Lens {n}"), n)).collect();
        let lists = lists(&ShootStats {
            lenses,
            ..ShootStats::default()
        });
        assert_eq!(labels(&lists[0]), ["Lens 6", "Lens 5", "Lens 4", "Lens 3"]);
        assert_eq!(lists[0].note, "2 more");
    }

    #[test]
    fn a_value_everybody_used_has_no_ends() {
        __reset_for_tests();
        let lists = lists(&ShootStats {
            isos: vec![value(100.0, 9)],
            ..ShootStats::default()
        });
        assert_eq!(lists[0].note, "");
    }

    #[test]
    fn two_cameras_are_listed_and_one_is_named_above() {
        __reset_for_tests();
        assert_eq!(lede("Sunday", &stats()), "Sunday · Canon EOS R7");
        let two = |a: &str, b: &str| ShootStats {
            cameras: vec![name(a, 30), name(b, 10)],
            ..ShootStats::default()
        };
        let mixed = two("Canon EOS R7 033021001234", "Nikon Z9");
        assert_eq!(lede("Sunday", &mixed), "Sunday");
        assert_eq!(labels(&lists(&mixed)[0]), ["Canon EOS R7", "Nikon Z9"]);
        let twins = two("Canon EOS R7 033021001234", "Canon EOS R7 033021005678");
        assert_eq!(
            labels(&lists(&twins)[0]),
            ["Canon EOS R7 033021001234", "Canon EOS R7 033021005678"],
            "the serial number is all that tells them apart"
        );
    }

    #[test]
    fn the_sharpness_is_a_share_of_the_measured_subjects() {
        __reset_for_tests();
        let bar = sharpness(&stats());
        let row: Vec<(&str, &str, i64)> = bar
            .iter()
            .map(|part| (part.label.as_str(), part.count.as_str(), part.percent))
            .collect();
        assert_eq!(
            row,
            [
                ("Sharp", "3,284", 38),
                ("Soft", "5,204", 60),
                ("Blurred", "246", 3)
            ]
        );
        assert_eq!(sharpness_note(&stats()), "8,734 subjects");
        let none = ShootStats {
            sharp: Some(0),
            ..ShootStats::default()
        };
        assert!(sharpness(&none).is_empty());
        assert_eq!(sharpness_note(&none), "");
    }
}
