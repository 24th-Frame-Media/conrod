//! The shoot statistics dialog's view model: tiles, gear lists, exposure
//! buckets and quality segments.
//!
//! Port of `frontend/src/lib/shotStats.mjs`. Pure, so the reading decisions
//! (shares, top-N tails, stacked percentages) are testable without a window;
//! the dialog only lays the rows out.

use crate::i18n::{fmt_number, tx, utc_parts, MONTHS};
use crate::shot::{
    format_aperture, format_bytes, format_duration, format_focal, format_shutter, format_taken,
    trim1,
};
use crate::types::{ShootStats, StatName, StatValue};

/// One hero or exposure tile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatsTile {
    pub key: String,
    pub label: String,
    pub value: String,
    pub sub: Option<String>,
}

/// One camera or lens row; its share is 0..100 (`None` when the frame count is unknown).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GearRow {
    pub name: String,
    pub count: i64,
    pub count_label: String,
    pub share: Option<i64>,
    pub most_used: bool,
}

/// The visible gear rows plus how many smaller entries the layout hides.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GearRows {
    pub rows: Vec<GearRow>,
    pub more: usize,
}

/// One value bucket: the readable label, its share of frames and its bar
/// against the top value.
#[derive(Debug, Clone, PartialEq)]
pub struct BucketRow {
    pub value: f64,
    pub label: String,
    pub count: i64,
    pub count_label: String,
    pub share: Option<i64>,
    pub bar: Option<i64>,
}

/// A tone is the colour a segment takes.
pub type SegmentTone = &'static str;

/// One stacked quality segment.
#[derive(Debug, Clone, PartialEq)]
pub struct QualitySegment {
    pub key: String,
    pub label: String,
    pub tone: String,
    pub count: f64,
    pub count_label: String,
    pub percent: Option<i64>,
}

/// One input part to a stacked bar.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SegmentPart {
    pub key: String,
    pub label: Option<String>,
    pub tone: Option<String>,
    pub count: Option<f64>,
}

/// The AF split: total misses and only the non-zero causes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AfParts {
    pub misses: i64,
    pub misses_label: String,
    pub items: Vec<AfItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AfItem {
    pub key: String,
    pub label: String,
    pub count: i64,
    pub count_label: String,
}

/// One small stat under the quality bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MiniStat {
    pub key: String,
    pub label: String,
    pub value: String,
}

fn num(value: Option<f64>) -> Option<f64> {
    value.filter(|value| value.is_finite())
}

/// A count as the reader expects it: 6912 -> "6,912".
fn count(value: Option<f64>) -> Option<String> {
    num(value).map(|value| fmt_number(value.round()))
}

/// A part of a whole as a whole percent, 0..100; `None` when the whole is unknown or empty.
pub fn share_percent(part: Option<f64>, total: Option<f64>) -> Option<i64> {
    let part = num(part)?;
    let total = num(total)?;
    if total <= 0.0 {
        return None;
    }
    Some(((part.max(0.0) / total) * 100.0).round().min(100.0) as i64)
}

/// The average frame size in bytes; `None` without a positive frame count.
pub fn average_bytes(size: Option<f64>, frames: Option<f64>) -> Option<i64> {
    let size = num(size)?;
    let frames = num(frames)?;
    if size < 0.0 || frames <= 0.0 {
        return None;
    }
    Some((size / frames).round() as i64)
}

/// Anything with a count the top-N list can sort.
pub trait Counted {
    fn count(&self) -> i64;
}

impl Counted for StatName {
    fn count(&self) -> i64 {
        self.count
    }
}

impl Counted for StatValue {
    fn count(&self) -> i64 {
        self.count
    }
}

/// A named row (camera or lens).
pub trait Named {
    fn name(&self) -> &str;
}

impl Named for StatName {
    fn name(&self) -> &str {
        &self.name
    }
}

/// A valued row (one exposure bucket).
pub trait Valued {
    fn value(&self) -> Option<f64>;
}

impl Valued for StatValue {
    fn value(&self) -> Option<f64> {
        self.value
    }
}

/// The biggest `limit` entries by count, plus how many were left out.
pub fn top_n<T: Counted>(items: &[T], limit: usize) -> (Vec<&T>, usize) {
    let mut list: Vec<&T> = items.iter().filter(|item| item.count() > 0).collect();
    list.sort_by(|a, b| b.count().cmp(&a.count()));
    let rows: Vec<&T> = list.iter().take(limit).copied().collect();
    let more = list.len() - rows.len();
    (rows, more)
}

/// Positive parts of a whole as stacked segments, in the order given.
pub fn stacked_segments(parts: Option<&[SegmentPart]>) -> Vec<QualitySegment> {
    let list: Vec<&SegmentPart> = parts
        .unwrap_or(&[])
        .iter()
        .filter(|part| part.count.is_some_and(|count| count > 0.0))
        .collect();
    let total: f64 = list.iter().filter_map(|part| part.count).sum();
    list.iter()
        .map(|part| {
            let count = part.count.unwrap_or(0.0);
            QualitySegment {
                key: part.key.clone(),
                label: part
                    .label
                    .as_deref()
                    .map(str::trim)
                    .filter(|label| !label.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| part.key.clone()),
                tone: part.tone.clone().unwrap_or_else(|| "good".to_string()),
                count,
                count_label: fmt_number(count.round()),
                percent: share_percent(Some(count), Some(total)),
            }
        })
        .collect()
}

/// A shoot's ends as one compact line: "8 Oct 2025 · 09:12–15:51".
pub fn taken_range(from: Option<f64>, to: Option<f64>) -> Option<String> {
    let from = num(from)?;
    let to = num(to)?;
    if from <= 0.0 || to <= from {
        return None;
    }
    let start = utc_parts(from)?;
    let end = utc_parts(to)?;
    let same_day = start.0 == end.0 && start.1 == end.1 && start.2 == end.2;
    let same_year = start.0 == end.0;
    let same_month = same_day || (same_year && start.1 == end.1);
    let date = if same_day {
        format!("{} {} {}", start.2, MONTHS[(start.1 - 1) as usize], start.0)
    } else if same_month {
        format!(
            "{}–{} {} {}",
            start.2,
            end.2,
            MONTHS[(start.1 - 1) as usize],
            start.0
        )
    } else if same_year {
        format!(
            "{} {}–{} {} {}",
            start.2,
            MONTHS[(start.1 - 1) as usize],
            end.2,
            MONTHS[(end.1 - 1) as usize],
            start.0
        )
    } else {
        let start_text = format_taken(Some(from))?;
        let end_text = format_taken(Some(to))?;
        return Some(format!("{start_text} → {end_text}"));
    };
    Some(format!(
        "{date} · {:02}:{:02}–{:02}:{:02}",
        start.3, start.4, end.3, end.4
    ))
}

/// The "Matched LR picks" tile, present only when an import filled `catalog_match`.
pub fn catalog_tile(stats: Option<&ShootStats>) -> Option<StatsTile> {
    let stats = stats?;
    let matched = stats.catalog_match.as_ref()?;
    let compared = num(Some(matched.compared as f64))?;
    if compared <= 0.0 {
        return None;
    }
    let percent = share_percent(Some(matched.matched as f64), Some(compared));
    Some(StatsTile {
        key: "catalog".to_string(),
        label: tx("Matched LR picks").to_string(),
        value: percent
            .map(|percent| format!("{percent}%"))
            .unwrap_or_else(|| "None".to_string()),
        sub: Some(format!(
            "{} / {}",
            fmt_number(matched.matched as f64),
            fmt_number(compared)
        )),
    })
}

/// The hero tiles: frames, size, duration and keepers, plus the catalog tile.
pub fn shoot_tiles(stats: Option<&ShootStats>) -> Vec<StatsTile> {
    let Some(stats) = stats else {
        return Vec::new();
    };
    let mut tiles = Vec::new();
    let frames = num(stats.frames.map(|frames| frames as f64));

    if let Some(frames) = frames.filter(|frames| *frames > 0.0) {
        let hidden = num(stats.copies_hidden.map(|hidden| hidden as f64));
        tiles.push(StatsTile {
            key: "frames".to_string(),
            label: tx("Frames").to_string(),
            value: count(Some(frames)).unwrap_or_default(),
            sub: hidden
                .filter(|hidden| *hidden > 0.0)
                .and_then(|hidden| count(Some(hidden)))
                .map(|hidden| format!("{hidden} hidden")),
        });
    }

    if let Some(size) = format_bytes(stats.size_bytes.map(|size| size as f64)) {
        let average = average_bytes(stats.size_bytes.map(|size| size as f64), frames);
        tiles.push(StatsTile {
            key: "size".to_string(),
            label: tx("Size").to_string(),
            value: size,
            sub: average
                .and_then(|average| format_bytes(Some(average as f64)))
                .map(|average| format!("{average} average")),
        });
    }

    let from = num(stats.taken_from);
    let to = num(stats.taken_to);
    if let (Some(from), Some(to)) = (from, to) {
        if from > 0.0 && to > from {
            tiles.push(StatsTile {
                key: "duration".to_string(),
                label: tx("Duration").to_string(),
                value: format_duration(Some(to - from)).unwrap_or_default(),
                sub: taken_range(Some(from), Some(to)),
            });
        }
    }

    if let Some(keepers) = stats.keepers {
        let mut sub = Vec::new();
        if let Some(rejected) = stats.rejected {
            sub.push(format!("{} rejected", fmt_number(rejected as f64)));
        }
        if let Some(bursts) = stats.bursts.filter(|bursts| *bursts > 0) {
            sub.push(format!("{} bursts", fmt_number(bursts as f64)));
        }
        tiles.push(StatsTile {
            key: "keepers".to_string(),
            label: tx("Keepers").to_string(),
            value: count(Some(keepers as f64)).unwrap_or_default(),
            sub: (!sub.is_empty()).then(|| sub.join(" · ")),
        });
    }

    if let Some(catalog) = catalog_tile(Some(stats)) {
        tiles.push(catalog);
    }

    tiles
}

/// One camera or lens row set; `more` is the tail the layout hides.
fn gear_rows<T: Counted + Named>(
    items: &[T],
    most_used: Option<&str>,
    total: Option<f64>,
    limit: usize,
) -> GearRows {
    let (rows, more) = top_n(items, limit);
    let most = most_used.map(str::trim).filter(|name| !name.is_empty());
    GearRows {
        rows: rows
            .iter()
            .filter_map(|item| {
                let name = item.name().trim();
                if name.is_empty() {
                    return None;
                }
                Some(GearRow {
                    name: name.to_string(),
                    count: item.count(),
                    count_label: fmt_number(item.count() as f64),
                    share: share_percent(Some(item.count() as f64), total),
                    most_used: most == Some(name),
                })
            })
            .collect(),
        more,
    }
}

/// The camera rows, biggest first; usually one, but a shoot can span two bodies.
pub fn camera_rows(stats: Option<&ShootStats>) -> Vec<GearRow> {
    let Some(stats) = stats else {
        return Vec::new();
    };
    let mut rows = gear_rows(
        &stats.cameras,
        stats.most_used.camera.as_deref(),
        num(stats.frames.map(|frames| frames as f64)),
        stats.cameras.len(),
    )
    .rows;
    // The body's name, without the serial some files append to it.
    for row in &mut rows {
        row.name = crate::inspector::without_serial(&row.name);
    }
    rows
}

/// The lens rows, biggest first, each with its share of the frames.
pub fn lens_rows(stats: Option<&ShootStats>, limit: usize) -> GearRows {
    let Some(stats) = stats else {
        return GearRows::default();
    };
    gear_rows(
        &stats.lenses,
        stats.most_used.lens.as_deref(),
        num(stats.frames.map(|frames| frames as f64)),
        limit,
    )
}

/// The most-used exposure values as tiles: aperture, shutter, ISO and focal length.
pub fn exposure_tiles(stats: Option<&ShootStats>) -> Vec<StatsTile> {
    fn push(tiles: &mut Vec<StatsTile>, key: &str, label: &str, value: Option<String>) {
        if let Some(value) = value {
            tiles.push(StatsTile {
                key: key.to_string(),
                label: label.to_string(),
                value,
                sub: None,
            });
        }
    }
    let used = stats
        .map(|stats| &stats.most_used)
        .cloned()
        .unwrap_or_default();
    let mut tiles = Vec::new();
    push(
        &mut tiles,
        "aperture",
        "Aperture",
        format_aperture(used.f_number),
    );
    push(
        &mut tiles,
        "shutter",
        "Shutter",
        format_shutter(used.shutter),
    );
    push(
        &mut tiles,
        "iso",
        "ISO",
        used.iso.map(|iso| fmt_number(iso.round())),
    );
    push(
        &mut tiles,
        "focal",
        "Focal length",
        format_focal(used.focal_length),
    );
    tiles
}

/// The top values of one bucket as labelled rows with a share bar each.
pub fn bucket_rows<T: Counted + Valued>(
    items: &[T],
    format: impl Fn(Option<f64>) -> Option<String>,
    total: Option<f64>,
    limit: usize,
) -> Vec<BucketRow> {
    let (rows, _) = top_n(items, limit);
    let top = rows.first().map(|row| row.count() as f64);
    rows.iter()
        .filter_map(|item| {
            let value = item.value().filter(|value| value.is_finite())?;
            let label = format(Some(value))?;
            Some(BucketRow {
                value,
                label,
                count: item.count(),
                count_label: fmt_number(item.count() as f64),
                share: share_percent(Some(item.count() as f64), total),
                bar: share_percent(Some(item.count() as f64), top),
            })
        })
        .collect()
}

/// "100–6,400" across a bucket list's values, or the one value they all share.
pub fn range_chip<T: Valued>(items: &[T], format: impl Fn(f64) -> String) -> Option<String> {
    let mut values: Vec<f64> = items
        .iter()
        .filter_map(Valued::value)
        .filter(|value| value.is_finite() && *value > 0.0)
        .collect();
    values.sort_by(|a, b| a.total_cmp(b));
    values.dedup_by(|a, b| a == b);
    if values.is_empty() {
        return None;
    }
    if values.len() == 1 {
        return Some(format(values[0]));
    }
    Some(format!(
        "{}–{}",
        format(values[0]),
        format(values[values.len() - 1])
    ))
}

/// The small muted chips under the exposure rows: "ISO 100–6,400", "100–400 mm".
pub fn exposure_chips(stats: Option<&ShootStats>) -> Vec<String> {
    let Some(stats) = stats else {
        return Vec::new();
    };
    let mut chips = Vec::new();
    if let Some(iso) = range_chip(&stats.isos, |value| fmt_number(value.round())) {
        chips.push(format!("ISO {iso}"));
    }
    if let Some(focal) = range_chip(&stats.focal_lengths, trim1) {
        chips.push(format!("{focal} mm"));
    }
    chips
}

/// Sharp, soft and blurred subjects as stacked segments, biggest story first.
pub fn quality_parts(stats: Option<&ShootStats>) -> Vec<QualitySegment> {
    let stats = stats.cloned().unwrap_or_default();
    stacked_segments(Some(&[
        SegmentPart {
            key: "sharp".to_string(),
            label: Some(tx("Sharp").to_string()),
            tone: Some("good".to_string()),
            count: stats.sharp.map(|count| count as f64),
        },
        SegmentPart {
            key: "soft".to_string(),
            label: Some(tx("Soft").to_string()),
            tone: Some("warn".to_string()),
            count: stats.soft.map(|count| count as f64),
        },
        SegmentPart {
            key: "blurred".to_string(),
            label: Some(tx("Blurred").to_string()),
            tone: Some("bad".to_string()),
            count: stats.blurred.map(|count| count as f64),
        },
    ]))
}

/// The AF misses split the way the detector records them; `None` without an AF pass.
pub fn af_parts(stats: Option<&ShootStats>) -> Option<AfParts> {
    let af = stats?.af.as_ref()?;
    if af.frames <= 0 {
        return None;
    }
    let items: Vec<AfItem> = [
        ("off", tx("off subject"), af.off_subject),
        ("no-subject", tx("no subject"), af.no_subject),
        ("missing", tx("no AF"), af.missing),
        ("soft", tx("soft"), af.soft),
    ]
    .into_iter()
    .filter(|(_, _, count)| *count > 0)
    .map(|(key, label, count)| AfItem {
        key: key.to_string(),
        label: label.to_string(),
        count,
        count_label: fmt_number(count as f64),
    })
    .collect();
    let misses = af.missing + af.off_subject + af.no_subject;
    Some(AfParts {
        misses,
        misses_label: fmt_number(misses as f64),
        items,
    })
}

/// Pans, bursts and AF misses as small stats under the quality bar.
pub fn shoot_mini_stats(stats: Option<&ShootStats>) -> Vec<MiniStat> {
    let Some(stats) = stats else {
        return Vec::new();
    };
    let mut items = Vec::new();
    if let Some(pans) = stats.pans.filter(|pans| *pans > 0) {
        items.push(MiniStat {
            key: "pans".to_string(),
            label: tx("Pans").to_string(),
            value: fmt_number(pans as f64),
        });
    }
    if let Some(bursts) = stats.bursts.filter(|bursts| *bursts > 0) {
        items.push(MiniStat {
            key: "bursts".to_string(),
            label: tx("Bursts").to_string(),
            value: fmt_number(bursts as f64),
        });
    }
    if let Some(af) = af_parts(Some(stats)) {
        if af.misses > 0 {
            items.push(MiniStat {
                key: "af-misses".to_string(),
                label: tx("AF misses").to_string(),
                value: af.misses_label,
            });
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::__reset_for_tests;
    use crate::shot::{format_aperture, format_bytes, format_shutter};
    use crate::types::AfCounts;

    fn stats() -> ShootStats {
        ShootStats {
            frames: Some(6912),
            copies_hidden: Some(2437),
            size_bytes: Some((24.3 * 1024.0f64.powi(2)).round() as i64),
            backfilled: Some(0),
            cameras: vec![
                StatName {
                    name: "Canon EOS R7".to_string(),
                    count: 5000,
                },
                StatName {
                    name: "Canon EOS R5".to_string(),
                    count: 1000,
                },
                StatName {
                    name: "Canon EOS 5D".to_string(),
                    count: 600,
                },
                StatName {
                    name: "Canon EOS M50".to_string(),
                    count: 312,
                },
            ],
            lenses: vec![
                StatName {
                    name: "EF100-400mm".to_string(),
                    count: 5000,
                },
                StatName {
                    name: "RF24-70mm".to_string(),
                    count: 1912,
                },
            ],
            most_used: crate::types::MostUsed {
                camera: Some("Canon EOS R7".to_string()),
                lens: Some("EF100-400mm".to_string()),
                f_number: Some(5.6),
                shutter: Some(0.001),
                iso: Some(400.0),
                focal_length: Some(400.0),
            },
            f_numbers: vec![
                StatValue {
                    value: Some(5.6),
                    count: 3120,
                },
                StatValue {
                    value: Some(4.0),
                    count: 2010,
                },
            ],
            shutters: vec![
                StatValue {
                    value: Some(0.001),
                    count: 2400,
                },
                StatValue {
                    value: Some(0.00125),
                    count: 1200,
                },
            ],
            isos: vec![
                StatValue {
                    value: Some(100.0),
                    count: 3000,
                },
                StatValue {
                    value: Some(6400.0),
                    count: 900,
                },
                StatValue {
                    value: Some(400.0),
                    count: 3012,
                },
            ],
            focal_lengths: vec![
                StatValue {
                    value: Some(100.0),
                    count: 1000,
                },
                StatValue {
                    value: Some(400.0),
                    count: 5000,
                },
            ],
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
            stars: vec![
                StatValue {
                    value: Some(0.0),
                    count: 500,
                },
                StatValue {
                    value: Some(3.0),
                    count: 120,
                },
            ],
            taken_from: Some(1_759_914_720.0),
            taken_to: Some(1_759_921_920.0),
            ..ShootStats::default()
        }
    }

    #[test]
    fn a_share_is_a_whole_percent_of_the_frames_and_nothing_when_the_whole_is_empty() {
        __reset_for_tests();
        assert_eq!(share_percent(Some(3150.0), Some(6912.0)), Some(46));
        assert_eq!(share_percent(Some(0.0), Some(6912.0)), Some(0));
        assert_eq!(share_percent(Some(9000.0), Some(6912.0)), Some(100));
        assert_eq!(share_percent(Some(-2.0), Some(6912.0)), Some(0));
        assert_eq!(share_percent(Some(10.0), Some(0.0)), None);
        assert_eq!(share_percent(None, Some(6912.0)), None);
        assert_eq!(share_percent(Some(10.0), None), None);
    }

    #[test]
    fn the_average_frame_size_is_the_album_bytes_over_its_frames() {
        __reset_for_tests();
        assert_eq!(
            average_bytes(Some(24.0 * 1024.0 * 1024.0), Some(24.0)),
            Some(1_048_576)
        );
        let stats = stats();
        assert_eq!(
            average_bytes(
                stats.size_bytes.map(|size| size as f64),
                stats.frames.map(|frames| frames as f64)
            ),
            Some((stats.size_bytes.unwrap() as f64 / stats.frames.unwrap() as f64).round() as i64)
        );
        assert_eq!(average_bytes(Some(1024.0), Some(0.0)), None);
        assert_eq!(average_bytes(Some(-1.0), Some(10.0)), None);
        assert_eq!(average_bytes(None, Some(10.0)), None);
    }

    #[test]
    fn the_top_entries_are_sorted_by_count_with_the_tail_measured_not_shown() {
        __reset_for_tests();
        let stats = stats();
        let (rows, more) = top_n(&stats.cameras, 2);
        assert_eq!(
            rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
            ["Canon EOS R7", "Canon EOS R5"]
        );
        assert_eq!(more, 2);
        assert_eq!(top_n(&stats.cameras, 10).1, 0);
        let shuffled = [
            StatName {
                name: "b".to_string(),
                count: 2,
            },
            StatName {
                name: "none".to_string(),
                count: 0,
            },
            StatName {
                name: "a".to_string(),
                count: 9,
            },
        ];
        assert_eq!(
            top_n(&shuffled, 2)
                .0
                .iter()
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );
    }

    #[test]
    fn stacked_parts_drop_the_zeros_and_read_as_whole_percentages_of_what_is_left() {
        __reset_for_tests();
        let segments = stacked_segments(Some(&[
            SegmentPart {
                key: "sharp".to_string(),
                label: Some("Sharp".to_string()),
                tone: Some("good".to_string()),
                count: Some(100.0),
            },
            SegmentPart {
                key: "soft".to_string(),
                label: Some("Soft".to_string()),
                tone: Some("warn".to_string()),
                count: Some(50.0),
            },
            SegmentPart {
                key: "blurred".to_string(),
                label: Some("Blurred".to_string()),
                tone: Some("bad".to_string()),
                count: Some(0.0),
            },
        ]));
        assert_eq!(
            segments
                .iter()
                .map(|segment| segment.key.as_str())
                .collect::<Vec<_>>(),
            ["sharp", "soft"]
        );
        assert_eq!(
            segments
                .iter()
                .map(|segment| segment.percent)
                .collect::<Vec<_>>(),
            [Some(67), Some(33)]
        );
        assert_eq!(segments[0].count_label, "100");
        assert!(stacked_segments(None).is_empty());
    }

    #[test]
    fn the_hero_tiles_carry_the_numbers_and_their_one_line_subs() {
        __reset_for_tests();
        let stats = stats();
        let tiles = shoot_tiles(Some(&stats));
        assert_eq!(
            tiles
                .iter()
                .map(|tile| tile.label.as_str())
                .collect::<Vec<_>>(),
            ["Frames", "Size", "Duration", "Keepers"]
        );
        assert_eq!(tiles[0].value, "6,912");
        assert_eq!(tiles[0].sub.as_deref(), Some("2,437 hidden"));
        assert_eq!(tiles[1].value, "24.3 MB");
        assert_eq!(
            tiles[1].sub,
            Some(format!(
                "{} average",
                format_bytes(Some(
                    (stats.size_bytes.unwrap() as f64 / stats.frames.unwrap() as f64).round()
                ))
                .unwrap()
            ))
        );
        assert_eq!(tiles[2].value, "2 h");
        let sub = tiles[2].sub.as_deref().unwrap();
        assert!(sub.contains("· "));
        assert!(sub.contains('–'));
        assert_eq!(tiles[3].value, "1,023");
        assert_eq!(tiles[3].sub.as_deref(), Some("123 rejected · 824 bursts"));
        assert!(shoot_tiles(None).is_empty());
        assert_eq!(
            shoot_tiles(Some(&ShootStats {
                frames: Some(4),
                copies_hidden: Some(0),
                ..ShootStats::default()
            }))[0]
                .sub,
            None
        );
    }

    #[test]
    fn the_catalog_tile_appears_only_when_a_catalog_import_filled_catalog_match() {
        __reset_for_tests();
        let stats = stats();
        assert!(catalog_tile(Some(&stats)).is_none());
        assert_eq!(
            shoot_tiles(Some(&stats))
                .iter()
                .map(|tile| tile.key.as_str())
                .collect::<Vec<_>>(),
            ["frames", "size", "duration", "keepers"]
        );
        let with_catalog = ShootStats {
            catalog_match: Some(crate::types::CatalogMatch {
                matched: 52,
                compared: 72,
                percent: Some(72.0),
            }),
            ..stats
        };
        let tile = catalog_tile(Some(&with_catalog)).unwrap();
        assert_eq!(
            tile,
            StatsTile {
                key: "catalog".to_string(),
                label: "Matched LR picks".to_string(),
                value: "72%".to_string(),
                sub: Some("52 / 72".to_string()),
            }
        );
        assert_eq!(
            shoot_tiles(Some(&with_catalog)).last().unwrap().key,
            "catalog"
        );
        assert!(catalog_tile(Some(&ShootStats {
            catalog_match: Some(crate::types::CatalogMatch {
                matched: 0,
                compared: 0,
                percent: None
            }),
            ..ShootStats::default()
        }))
        .is_none());
        assert_eq!(
            catalog_tile(Some(&ShootStats {
                catalog_match: Some(crate::types::CatalogMatch {
                    matched: 3,
                    compared: 4,
                    percent: None
                }),
                ..ShootStats::default()
            }))
            .unwrap()
            .value,
            "75%"
        );
        assert_eq!(
            catalog_tile(Some(&ShootStats {
                catalog_match: Some(crate::types::CatalogMatch {
                    matched: 3,
                    compared: 4,
                    percent: Some(60.0)
                }),
                ..ShootStats::default()
            }))
            .unwrap()
            .value,
            "75%"
        );
    }

    #[test]
    fn a_one_day_shoot_reads_as_a_compact_date_and_clock_range() {
        __reset_for_tests();
        let from = 1_759_914_720.0;
        let to = 1_759_938_660.0;
        let sub = taken_range(Some(from), Some(to)).unwrap();
        assert!(sub.contains("8 Oct 2025"));
        assert!(sub.contains("09:12–15:51"));
        assert!(sub.contains("· "));
        assert!(sub.contains('–'));
        let overnight = taken_range(Some(1_759_964_400.0), Some(1_759_971_600.0)).unwrap();
        assert!(overnight.contains("8–9 Oct 2025"));
        assert!(!overnight.contains('→'));
        assert_eq!(taken_range(None, Some(1.0)), None);
        assert_eq!(taken_range(Some(10.0), Some(10.0)), None);
    }

    #[test]
    fn camera_and_lens_rows_name_the_biggest_first_and_flag_the_most_used_lens() {
        __reset_for_tests();
        let stats = stats();
        let cameras = camera_rows(Some(&stats));
        assert_eq!(
            cameras
                .iter()
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>(),
            [
                "Canon EOS R7",
                "Canon EOS R5",
                "Canon EOS 5D",
                "Canon EOS M50"
            ]
        );
        assert_eq!(cameras[0].count_label, "5,000");
        assert_eq!(cameras[0].share, Some(72));
        let lenses = lens_rows(Some(&stats), 5);
        assert_eq!(
            lenses
                .rows
                .iter()
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>(),
            ["EF100-400mm", "RF24-70mm"]
        );
        assert!(lenses.rows[0].most_used);
        assert!(!lenses.rows[1].most_used);
        assert_eq!(lenses.rows[1].share, Some(28));
        assert_eq!(lenses.more, 0);
        let six = ShootStats {
            lenses: vec![
                StatName {
                    name: "EF100-400mm".to_string(),
                    count: 5000,
                },
                StatName {
                    name: "RF24-70mm".to_string(),
                    count: 1912,
                },
                StatName {
                    name: "50mm".to_string(),
                    count: 100,
                },
                StatName {
                    name: "85mm".to_string(),
                    count: 90,
                },
                StatName {
                    name: "24mm".to_string(),
                    count: 80,
                },
                StatName {
                    name: "135mm".to_string(),
                    count: 70,
                },
            ],
            ..stats.clone()
        };
        let six = lens_rows(Some(&six), 5);
        assert_eq!(six.rows.len(), 5);
        assert_eq!(six.more, 1);
    }

    #[test]
    fn exposure_tiles_read_the_most_used_aperture_shutter_iso_and_focal_length() {
        __reset_for_tests();
        let stats = stats();
        assert_eq!(
            exposure_tiles(Some(&stats))
                .iter()
                .map(|tile| tile.label.as_str())
                .collect::<Vec<_>>(),
            ["Aperture", "Shutter", "ISO", "Focal length"]
        );
        assert_eq!(
            exposure_tiles(Some(&stats))
                .iter()
                .map(|tile| tile.value.as_str())
                .collect::<Vec<_>>(),
            ["ƒ/5.6", "1/1000 s", "400", "400 mm"]
        );
        assert!(exposure_tiles(Some(&ShootStats {
            most_used: crate::types::MostUsed {
                iso: None,
                ..crate::types::MostUsed::default()
            },
            ..ShootStats::default()
        }))
        .is_empty());
    }

    #[test]
    fn bucket_rows_label_the_top_values_with_bars_against_the_top_and_shares_of_the_frames() {
        __reset_for_tests();
        let stats = stats();
        let apertures = bucket_rows(
            &stats.f_numbers,
            format_aperture,
            stats.frames.map(|frames| frames as f64),
            3,
        );
        assert_eq!(
            apertures
                .iter()
                .map(|row| row.label.as_str())
                .collect::<Vec<_>>(),
            ["ƒ/5.6", "ƒ/4"]
        );
        assert_eq!(
            apertures
                .iter()
                .map(|row| row.count_label.as_str())
                .collect::<Vec<_>>(),
            ["3,120", "2,010"]
        );
        assert_eq!(
            apertures.iter().map(|row| row.share).collect::<Vec<_>>(),
            [Some(45), Some(29)]
        );
        assert_eq!(
            apertures.iter().map(|row| row.bar).collect::<Vec<_>>(),
            [Some(100), Some(64)]
        );
        let shutters = bucket_rows(
            &stats.shutters,
            format_shutter,
            stats.frames.map(|frames| frames as f64),
            1,
        );
        assert_eq!(shutters[0].label, "1/1000 s");
        assert_eq!(shutters[0].share, Some(35));
        assert_eq!(shutters[0].bar, Some(100));
        assert!(bucket_rows(
            &[StatValue {
                value: None,
                count: 2
            }],
            format_aperture,
            Some(4.0),
            3
        )
        .is_empty());
    }

    #[test]
    fn the_ranges_become_small_chips_one_value_when_the_shoot_never_changed_it() {
        __reset_for_tests();
        let stats = stats();
        assert_eq!(
            range_chip(&stats.focal_lengths, |value| value.to_string()).as_deref(),
            Some("100–400")
        );
        assert_eq!(
            range_chip(
                &[StatValue {
                    value: Some(100.0),
                    count: 1
                }],
                |value| value.to_string()
            )
            .as_deref(),
            Some("100")
        );
        assert_eq!(
            range_chip::<StatValue>(&[], |value| value.to_string()),
            None
        );
        assert_eq!(
            exposure_chips(Some(&stats)),
            ["ISO 100–6,400", "100–400 mm"]
        );
        assert_eq!(
            exposure_chips(Some(&ShootStats {
                isos: vec![StatValue {
                    value: Some(400.0),
                    count: 3
                }],
                ..ShootStats::default()
            })),
            ["ISO 400"]
        );
    }

    #[test]
    fn quality_reads_green_amber_and_red_and_the_af_split_only_lists_real_causes() {
        __reset_for_tests();
        let stats = stats();
        let quality = quality_parts(Some(&stats));
        assert_eq!(
            quality
                .iter()
                .map(|segment| segment.key.as_str())
                .collect::<Vec<_>>(),
            ["sharp", "soft", "blurred"]
        );
        assert_eq!(
            quality
                .iter()
                .map(|segment| segment.tone.as_str())
                .collect::<Vec<_>>(),
            ["good", "warn", "bad"]
        );
        assert_eq!(
            quality
                .iter()
                .map(|segment| segment.count_label.as_str())
                .collect::<Vec<_>>(),
            ["3,284", "5,204", "246"]
        );
        assert_eq!(quality[0].percent, Some(38));
        let af = af_parts(Some(&stats)).unwrap();
        assert_eq!(af.misses, 213);
        assert_eq!(af.misses_label, "213");
        assert_eq!(
            af.items
                .iter()
                .map(|item| item.label.as_str())
                .collect::<Vec<_>>(),
            ["off subject", "no subject", "no AF"]
        );
        assert_eq!(
            af.items
                .iter()
                .map(|item| item.count_label.as_str())
                .collect::<Vec<_>>(),
            ["123", "80", "10"]
        );
        assert!(af_parts(Some(&ShootStats {
            af: Some(AfCounts {
                frames: 0,
                missing: 3,
                ..AfCounts::default()
            }),
            ..ShootStats::default()
        }))
        .is_none());
        assert!(af_parts(None).is_none());
        assert_eq!(
            shoot_mini_stats(Some(&stats)),
            [
                MiniStat {
                    key: "pans".to_string(),
                    label: "Pans".to_string(),
                    value: "12".to_string()
                },
                MiniStat {
                    key: "bursts".to_string(),
                    label: "Bursts".to_string(),
                    value: "824".to_string()
                },
                MiniStat {
                    key: "af-misses".to_string(),
                    label: "AF misses".to_string(),
                    value: "213".to_string()
                },
            ]
        );
    }

    #[test]
    fn partially_filled_statistics_leave_the_empty_sections_empty() {
        __reset_for_tests();
        let empty = Some(&ShootStats::default());
        assert!(shoot_tiles(empty).is_empty());
        assert!(camera_rows(empty).is_empty());
        assert!(exposure_tiles(empty).is_empty());
        assert!(quality_parts(empty).is_empty());
        assert!(shoot_mini_stats(empty).is_empty());
        assert!(lens_rows(
            Some(&ShootStats {
                lenses: vec![StatName {
                    name: "  ".to_string(),
                    count: 3
                }],
                ..ShootStats::default()
            }),
            5
        )
        .rows
        .is_empty());
    }
}
