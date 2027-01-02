//! The Scan page's wall of results: how many tiles fit, which tile a new
//! result goes to, and what a tile says.
//!
//! The wall never scrolls and nothing on it moves. A result takes the place of
//! the oldest one, and a slow question has its tile from the moment it is asked,
//! so the answer appears where the question stood.

use conrod_core::workflow::WallMode;
use serde::Deserialize;

use crate::i18n::{t, tn};
use crate::types::{PipelineWorker, ScanProgress};

/// Between two tiles, and what stands under every tile's picture: the strip of
/// facts and the line with the file's name (`ui/panel/scan-wall.slint`).
pub const GAP: f64 = 12.0;
pub const WORDS: f64 = 56.0 + 28.0;
/// The shape of a tile's picture: between a photograph's and a car's.
pub const PICTURE: f64 = 16.0 / 9.0;
/// The width a tile is easy to read at, and the least two side by side need.
const EASY: f64 = 420.0;
const LEAST: f64 = 280.0;

/// The wall's rows and columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    pub columns: usize,
    pub rows: usize,
}

impl Grid {
    pub fn tiles(self) -> usize {
        self.columns * self.rows
    }

    /// The grid that fills `width` x `height` with tiles near their natural
    /// shape and an easy size.
    pub fn fitting(width: f64, height: f64) -> Grid {
        let mut best = (
            f64::INFINITY,
            Grid {
                columns: 1,
                rows: 1,
            },
        );
        for columns in 1..=10_usize {
            let across = columns as f64;
            let tile = (width - GAP * (across - 1.0)) / across;
            if columns > 1 && tile < LEAST {
                break;
            }
            let natural = tile.max(1.0) / PICTURE + WORDS;
            let fits = ((height + GAP) / (natural + GAP)).max(1.0);
            for rows in [fits.floor(), fits.ceil()] {
                let tall = (height - GAP * (rows - 1.0)) / rows;
                if tall < WORDS * 1.5 && rows > 1.0 {
                    continue;
                }
                let shape = (tall.max(1.0) / natural).ln().abs();
                let size = if tile > EASY {
                    1.6 * (tile / EASY).ln()
                } else {
                    (EASY / tile.max(1.0)).ln()
                };
                let cost = 1.5 * shape + size;
                if cost < best.0 {
                    best = (
                        cost,
                        Grid {
                            columns,
                            rows: rows as usize,
                        },
                    );
                }
            }
        }
        best.1
    }
}

/// The kinds of result, by the feed's own words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A photo that was read, searched and rated.
    Photo,
    /// A subject whose number and plate were looked for.
    Number,
    /// A photo that was looked at for moments.
    Moment,
    /// A subject that was named.
    Name,
    /// A dealership photo tagged with shot angle and side.
    Angle,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Photo => "photo",
            Kind::Number => "number",
            Kind::Moment => "moment",
            Kind::Name => "name",
            Kind::Angle => "angle",
        }
    }
}

/// What the wall shows while the step `id` is picked in the list, `None` for a
/// step that has no results of its own.
pub fn kind_of(id: &str) -> Option<Kind> {
    Some(match id {
        "read" | "detect" | "sharpness" => Kind::Photo,
        "tag_angles" | "read_plates" => Kind::Angle,
        "identify:ocr" => Kind::Number,
        "identify:decision" => Kind::Moment,
        "identify:vision" => Kind::Name,
        _ => return None,
    })
}

/// What a tile is about: a photo's row for photos and moments, a subject's for
/// numbers and names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    pub kind: Kind,
    pub id: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    Empty,
    /// The question is out; its tile stays until the answer is there.
    Working,
    /// Nobody works on it any more, since then: the answer is on its way, or
    /// it failed and none comes.
    Left(u64),
    Result,
}

#[derive(Debug, Clone, Copy)]
struct Slot {
    key: Option<Key>,
    held: Held,
    order: u64,
}

const EMPTY: Slot = Slot {
    key: None,
    held: Held::Empty,
    order: 0,
};

/// How long an answer may take to arrive after its worker went on.
const ON_ITS_WAY_MS: u64 = 2_500;

/// Which tile each result is in.
#[derive(Debug, Default)]
pub struct Ring {
    slots: Vec<Slot>,
    order: u64,
}

impl Ring {
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn key(&self, slot: usize) -> Option<Key> {
        self.slots.get(slot).and_then(|slot| slot.key)
    }

    pub fn clear(&mut self) {
        self.slots.fill(EMPTY);
    }

    /// Another number of tiles. Questions and the newest results keep a
    /// place, their own where it is still there; what comes back is the old
    /// slot of each new one.
    pub fn resize(&mut self, tiles: usize) -> Vec<Option<usize>> {
        let mut kept: Vec<usize> = (0..self.slots.len())
            .filter(|&at| self.slots[at].key.is_some())
            .collect();
        kept.sort_by_key(|&at| {
            let slot = &self.slots[at];
            (slot.held == Held::Result, u64::MAX - slot.order)
        });
        kept.truncate(tiles);
        let mut from: Vec<Option<usize>> = vec![None; tiles];
        let (stay, mut moved): (Vec<usize>, Vec<usize>) =
            kept.into_iter().partition(|&at| at < tiles);
        for at in stay {
            from[at] = Some(at);
        }
        moved.sort_by_key(|&at| self.slots[at].order);
        let mut moved = moved.into_iter();
        for place in from.iter_mut().filter(|place| place.is_none()) {
            *place = moved.next();
        }
        self.slots = from
            .iter()
            .map(|at| at.map_or(EMPTY, |at| self.slots[at]))
            .collect();
        from
    }

    fn slot_of(&self, key: Key) -> Option<usize> {
        self.slots.iter().position(|slot| slot.key == Some(key))
    }

    /// The tile that is given away next: an empty one, else the oldest result.
    fn free(&self) -> Option<usize> {
        self.slots
            .iter()
            .position(|slot| slot.held == Held::Empty)
            .or_else(|| {
                (0..self.slots.len())
                    .filter(|&at| self.slots[at].held == Held::Result)
                    .min_by_key(|&at| self.slots[at].order)
            })
    }

    /// Take down the questions that came to nothing: nobody works on them and
    /// no answer came. Returns the tiles that are empty now.
    pub fn expire(&mut self, now: u64) -> Vec<usize> {
        let mut gone = Vec::new();
        for (at, slot) in self.slots.iter_mut().enumerate() {
            if matches!(slot.held, Held::Left(since) if now.saturating_sub(since) >= ON_ITS_WAY_MS)
            {
                *slot = EMPTY;
                gone.push(at);
            }
        }
        gone
    }

    fn hold(&mut self, slot: usize, key: Key, held: Held) {
        self.order += 1;
        self.slots[slot] = Slot {
            key: Some(key),
            held,
            order: self.order,
        };
    }

    /// The tile a finished result goes to: where its question stands, else the
    /// next one free. `None` while every tile holds a question.
    pub fn place(&mut self, key: Key) -> Option<usize> {
        let slot = self.slot_of(key).or_else(|| self.free())?;
        self.hold(slot, key, Held::Result);
        Some(slot)
    }

    /// The questions out now. Returns the ones that just got a tile. At most
    /// half the wall is given to them, so results always have room.
    pub fn working(&mut self, keys: &[Key], now: u64) -> Vec<(usize, Key)> {
        for slot in &mut self.slots {
            if slot.held == Held::Working && !slot.key.is_some_and(|key| keys.contains(&key)) {
                slot.held = Held::Left(now);
            }
        }
        let mut given = Vec::new();
        for &key in keys {
            let out = self
                .slots
                .iter()
                .filter(|slot| slot.held == Held::Working)
                .count();
            if let Some(slot) = self.slot_of(key) {
                // Asked again, or a worker came back to it.
                if matches!(self.slots[slot].held, Held::Left(_)) {
                    self.slots[slot].held = Held::Working;
                }
                continue;
            }
            if out >= (self.slots.len() / 2).max(1) {
                break;
            }
            let Some(slot) = self.free() else { break };
            self.hold(slot, key, Held::Working);
            given.push((slot, key));
        }
        given
    }

    /// The tile where `key` is still a question.
    pub fn question(&self, key: Key) -> Option<usize> {
        self.slot_of(key)
            .filter(|&slot| self.slots[slot].held == Held::Working)
    }
}

/// One subject on a photo, as the feed sends it: the box is in fractions of the
/// frame, left, top, right, bottom.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Subject {
    pub id: i64,
    pub cls: Option<String>,
    pub person: bool,
    pub conf: Option<f64>,
    #[serde(rename = "box")]
    pub box_: Option<[f64; 4]>,
}

/// One thing a photo was judged to show, and how likely it is.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Reading {
    pub label: String,
    pub p: f64,
}

/// One entry of the engine's `scan_feed`. Each kind fills its own fields.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub seq: u64,
    pub kind: Kind,
    pub image_id: i64,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub thumb_path: Option<String>,
    /// The subject, for numbers and names.
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub cls: Option<String>,
    #[serde(default)]
    pub person: bool,
    #[serde(default, rename = "box")]
    pub box_: Option<[f64; 4]>,
    #[serde(default)]
    pub crop_path: Option<String>,
    #[serde(default)]
    pub stars: Option<f64>,
    #[serde(default)]
    pub verdict: Option<String>,
    #[serde(default)]
    pub panning: bool,
    #[serde(default)]
    pub subjects: Vec<Subject>,
    #[serde(default)]
    pub number: Option<String>,
    #[serde(default)]
    pub number_conf: Option<f64>,
    #[serde(default)]
    pub plate: Option<String>,
    #[serde(default)]
    pub plate_conf: Option<f64>,
    #[serde(default)]
    pub readings: Vec<Reading>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub colour: Option<String>,
    #[serde(default)]
    pub team: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub side: Option<String>,
    #[serde(default)]
    pub side_role: Option<String>,
    #[serde(default)]
    pub prob: Option<f64>,
    #[serde(default)]
    pub band: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub confirmed: bool,
    #[serde(default)]
    pub plate_visible: bool,
    #[serde(default)]
    pub reflection: bool,
    #[serde(default)]
    pub people: bool,
}

impl Item {
    pub fn key(&self) -> Key {
        Key {
            kind: self.kind,
            id: self.id.unwrap_or(self.image_id),
        }
    }
}

/// A `scan_feed` reply.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Feed {
    pub job_id: i64,
    pub items: Vec<Item>,
    /// What the next read asks after.
    pub last: u64,
}

/// One reading's bar.
#[derive(Debug, Clone, PartialEq)]
pub struct Bar {
    pub label: String,
    pub percent: String,
    pub share: f64,
    /// More likely than not.
    pub strong: bool,
}

/// The words on a tile.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Words {
    /// The big line beside the picture: a number, a name.
    pub title: String,
    /// The small lines under it.
    pub lines: Vec<String>,
    pub bars: Vec<Bar>,
    /// Nothing was found: the title steps back.
    pub quiet: bool,
    /// At the right end of the caption: "Sharp", "Number".
    pub corner: String,
    /// The corner's colour: `soft`, `blurred`, or "" for a plain word.
    pub tone: &'static str,
    /// Lit stars beside it, 0 for none.
    pub stars: i32,
}

impl Words {
    /// The tile in one sentence, for a screen reader.
    pub fn spoken(&self, file: &str) -> String {
        let stars = match self.stars {
            0 => String::new(),
            n => tn(
                "1 star",
                "{n} stars",
                n as f64,
                Some(&[("n", n.to_string())]),
                None,
            ),
        };
        [file, &self.title]
            .into_iter()
            .map(str::to_string)
            .chain(self.lines.iter().cloned())
            .chain(
                self.bars
                    .iter()
                    .map(|bar| format!("{} {}", bar.label, bar.percent)),
            )
            .chain([self.corner.clone(), stars])
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn percent(share: f64) -> String {
    format!("{:.0}%", share.clamp(0.0, 1.0) * 100.0)
}

fn sure(share: Option<f64>) -> Option<String> {
    share.map(|share| t("{percent} sure", Some(&[("percent", percent(share))]), None))
}

fn capitalised(word: &str) -> String {
    let mut chars = word.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The word at the end of a tile's caption, for a kind that needs one said.
fn kind_word(kind: Kind) -> String {
    match kind {
        Kind::Photo => String::new(),
        Kind::Number => t("Number", None, None),
        Kind::Moment => t("Moment", None, None),
        Kind::Name => t("Name", None, None),
        Kind::Angle => t("Angle", None, None),
    }
}

fn apply_sharpness(item: &Item, out: &mut Words) {
    (out.corner, out.tone) = match item.verdict.as_deref() {
        Some("sharp") if item.panning => (t("Sharp pan", None, None), ""),
        Some("sharp") => (t("Sharp", None, None), ""),
        Some("soft") => (t("Soft", None, None), "soft"),
        Some("blurred") => (t("Blurred", None, None), "blurred"),
        _ => (String::new(), ""),
    };
    out.stars = item
        .stars
        .filter(|stars| stars.is_finite())
        .map_or(0, |stars| stars.round().clamp(0.0, 5.0) as i32);
}

/// What a finished result says (defaulting to [`WallMode::Subjects`]).
pub fn words(item: &Item) -> Words {
    words_for_mode(item, WallMode::Subjects)
}

/// What a finished result says under the album's [`WallMode`].
pub fn words_for_mode(item: &Item, mode: WallMode) -> Words {
    let mut out = Words {
        corner: kind_word(item.kind),
        ..Words::default()
    };
    match item.kind {
        Kind::Photo => {
            apply_sharpness(item, &mut out);
            if mode == WallMode::Subjects && item.subjects.is_empty() {
                out.title = t("No vehicles or people", None, None);
                out.quiet = true;
            }
        }
        Kind::Angle => {
            apply_sharpness(item, &mut out);
            if out.corner.is_empty() {
                out.corner = t("Angle", None, None);
            }
            let base = item
                .title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| {
                    item.label
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
                .or_else(|| {
                    item.tag
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(conrod_core::dealer::tag_label)
                });
            let side_role = item
                .side_role
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            match base {
                Some(base) => {
                    out.title = match side_role {
                        Some(role) if !base.contains(role) => format!("{base} · {role}"),
                        _ => base,
                    };
                }
                None => {
                    out.title = t("Untagged angle", None, None);
                    out.quiet = true;
                }
            }
            let low_band = item.band.as_deref() == Some("low")
                || (item.band.is_none()
                    && item.prob.is_some_and(|p| {
                        p.is_finite() && (p as f32) < conrod_core::dealer::MEDIUM_CONF
                    }));
            if item.confirmed {
                out.lines.push(t("Confirmed", None, None));
            } else if low_band {
                out.lines.push(t("Needs check", None, None));
            } else if let Some(conf) = sure(item.prob.filter(|p| p.is_finite())) {
                out.lines.push(conf);
            }
            if let Some(plate) = item
                .plate
                .as_deref()
                .map(str::trim)
                .filter(|plate| !plate.is_empty())
            {
                out.lines.push(t(
                    "Plate {plate}",
                    Some(&[("plate", plate.to_string())]),
                    None,
                ));
            } else if item.plate_visible {
                out.lines.push(t("Plate visible", None, None));
            }
        }
        Kind::Number => match (&item.number, &item.plate) {
            (Some(number), plate) => {
                out.title = number.clone();
                out.lines.extend(sure(item.number_conf));
                out.lines.extend(
                    plate
                        .as_ref()
                        .map(|plate| t("Plate {plate}", Some(&[("plate", plate.clone())]), None)),
                );
            }
            (None, Some(plate)) => {
                out.title = plate.clone();
                out.corner = t("Plate", None, None);
                out.lines.extend(sure(item.plate_conf));
            }
            (None, None) => {
                out.title = t("No number", None, None);
                out.quiet = true;
            }
        },
        Kind::Moment => {
            out.bars = item
                .readings
                .iter()
                .map(|reading| Bar {
                    label: reading.label.clone(),
                    percent: percent(reading.p),
                    share: reading.p.clamp(0.0, 1.0),
                    strong: reading.p >= 0.5,
                })
                .collect();
            if out.bars.is_empty() {
                out.title = t("Nothing special", None, None);
                out.quiet = true;
            }
        }
        Kind::Name => {
            let described = item.description.clone().filter(|said| !said.is_empty());
            let number = item.number.as_ref().map(|number| format!("#{number}"));
            let name = item.title.clone().or_else(|| described.clone());
            out.quiet = name.is_none() && number.is_none();
            out.title = if out.quiet {
                t("Not recognised", None, None)
            } else {
                [number, name]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            // The description names the colour and the team where it is there.
            out.lines = match described {
                Some(said) if item.title.is_some() => vec![said],
                Some(_) => Vec::new(),
                None => [item.colour.as_deref().map(capitalised), item.team.clone()]
                    .into_iter()
                    .flatten()
                    .collect(),
            };
        }
    }
    out
}

/// A question that is out now, for the steps slow enough to watch.
#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    pub key: Key,
    pub image_id: i64,
    pub file: String,
    pub thumb: Option<String>,
    /// The subject cut out of the photo, for a question about one.
    pub crop: Option<String>,
    /// "Looking" or "Naming".
    pub words: String,
    /// "4 s".
    pub time: String,
}

/// The questions the workers are on: photos that are judged and subjects that
/// are named. The quick steps have none: their photos show when they are done.
pub fn questions(progress: &ScanProgress, only: Option<Kind>) -> Vec<Question> {
    progress
        .pipeline
        .workers
        .iter()
        .filter_map(question)
        .filter(|question| only.is_none_or(|kind| kind == question.key.kind))
        .collect()
}

fn question(worker: &PipelineWorker) -> Option<Question> {
    if worker.state != "working" {
        return None;
    }
    let frame = worker.current.as_ref()?;
    let (key, words) = match worker.step.as_deref()? {
        "judge" => (
            Key {
                kind: Kind::Moment,
                id: frame.image_id,
            },
            "Looking",
        ),
        "vision" => (
            Key {
                kind: Kind::Name,
                id: frame.detection_id?,
            },
            "Naming",
        ),
        _ => return None,
    };
    Some(Question {
        key,
        image_id: frame.image_id,
        file: frame.file.clone(),
        thumb: frame.thumb_url.clone(),
        crop: frame.crop_url.clone(),
        words: t(words, None, None),
        time: whole_seconds(worker.ms_in_step),
    })
}

/// "4 s", "2 min": it stands beside a question and moves once a second.
fn whole_seconds(ms: f64) -> String {
    let seconds = if ms.is_finite() {
        (ms.max(0.0) / 1000.0) as i64
    } else {
        0
    };
    if seconds < 120 {
        format!("{seconds} s")
    } else {
        format!("{} min", seconds / 60)
    }
}

/// A part of a photo in fractions of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Part {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

pub const WHOLE: Part = Part {
    x: 0.0,
    y: 0.0,
    w: 1.0,
    h: 1.0,
};

/// The part of a photo that shows the subject in `box_`, with some air around
/// it, for a frame of the shape `frame` (width over height). `photo` is the
/// photo's own shape. No part is narrower than `least` of the photo: cut out
/// any closer, the small picture it comes from turns to mush.
pub fn close_up(box_: [f64; 4], photo: f64, frame: f64, least: f64) -> Part {
    const AIR: f64 = 1.16;
    let [x1, y1, x2, y2] = box_;
    // In photo heights, so both directions count the same.
    let (wide, tall) = ((x2 - x1).max(0.0) * photo * AIR, (y2 - y1).max(0.0) * AIR);
    let w = wide.max(tall * frame).max(least * photo);
    let (w, h) = (w.min(photo), (w / frame).min(1.0));
    let at = |middle: f64, size: f64, room: f64| (middle - size / 2.0).clamp(0.0, room - size);
    Part {
        x: at((x1 + x2) / 2.0 * photo, w, photo) / photo,
        y: at((y1 + y2) / 2.0, h, 1.0),
        w: w / photo,
        h,
    }
}

/// "Car 91%".
pub fn subject_words(subject: &Subject) -> String {
    let name = subject.cls.as_deref().map(capitalised).unwrap_or_default();
    let name = if name.is_empty() {
        t(
            if subject.person { "Person" } else { "Vehicle" },
            None,
            None,
        )
    } else {
        t(&name, None, None)
    };
    match subject.conf {
        Some(conf) => format!("{name} {}", percent(conf)),
        None => name,
    }
}

/// How many of the results that wait go up on this tick, so a burst of them
/// comes in one after another, and what a fast computer finishes faster than
/// anybody can look at is let go: the oldest first.
pub fn next_up(waiting: usize, tiles: usize) -> (usize, usize) {
    let most = (tiles / 2).max(1);
    let dropped = waiting.saturating_sub(most);
    ((waiting - dropped).div_ceil(4), dropped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{LaneFrame, ScanPipeline};
    use serde_json::json;

    fn grid(width: f64, height: f64) -> (usize, usize) {
        let grid = Grid::fitting(width, height);
        (grid.columns, grid.rows)
    }

    #[test]
    fn the_wall_fills_its_room_with_tiles_of_a_size_to_look_at() {
        assert_eq!(grid(1964.0, 1317.0), (5, 4), "2560 with the step list");
        assert_eq!(grid(1324.0, 957.0), (3, 3), "1920");
        assert_eq!(grid(844.0, 777.0), (2, 2), "1440");
        assert_eq!(grid(604.0, 777.0), (2, 3), "900");
        assert_eq!(grid(300.0, 120.0), (1, 1));
        assert_eq!(grid(0.0, 0.0), (1, 1), "before the first layout");
        for (width, height) in [
            (1964.0, 1317.0),
            (844.0, 777.0),
            (604.0, 777.0),
            (3244.0, 2037.0),
        ] {
            let grid = Grid::fitting(width, height);
            let tall = (height - GAP * (grid.rows as f64 - 1.0)) / grid.rows as f64;
            let wide = (width - GAP * (grid.columns as f64 - 1.0)) / grid.columns as f64;
            let shape = wide / (tall - WORDS);
            assert!((1.35..=2.1).contains(&shape), "{width}x{height}: {shape}");
        }
    }

    fn photo(id: i64) -> Key {
        Key {
            kind: Kind::Photo,
            id,
        }
    }

    fn moment(id: i64) -> Key {
        Key {
            kind: Kind::Moment,
            id,
        }
    }

    #[test]
    fn a_new_result_takes_the_oldest_ones_place_and_nothing_else_moves() {
        let mut ring = Ring::default();
        ring.resize(3);
        let slots: Vec<_> = (1..=5).map(|id| ring.place(photo(id))).collect();
        assert_eq!(slots, [Some(0), Some(1), Some(2), Some(0), Some(1)]);
        assert_eq!(ring.key(2), Some(photo(3)));
        // The same photo again (a rescan) stays where it is.
        assert_eq!(ring.place(photo(3)), Some(2));
        assert_eq!(ring.place(photo(6)), Some(0), "and is the newest now");
    }

    #[test]
    fn an_answer_appears_where_its_question_stood() {
        let mut ring = Ring::default();
        ring.resize(4);
        for id in 1..=4 {
            ring.place(photo(id));
        }
        assert_eq!(ring.working(&[moment(10)], 0), [(0, moment(10))]);
        assert_eq!(ring.question(moment(10)), Some(0));
        assert!(
            ring.working(&[moment(10)], 500).is_empty(),
            "it has its tile"
        );
        // The next question does not take the tile an answer is on its way to.
        assert_eq!(ring.working(&[moment(11)], 1_000), [(1, moment(11))]);
        assert_eq!(ring.question(moment(10)), None);
        assert_eq!(ring.place(moment(10)), Some(0));
        // A question that came to nothing is taken down after a while.
        ring.working(&[], 2_000);
        assert!(ring.expire(2_100).is_empty());
        assert_eq!(ring.place(photo(5)), Some(2));
        assert_eq!(ring.expire(9_000), [1]);
        assert_eq!(ring.place(photo(6)), Some(1));
    }

    #[test]
    fn questions_leave_room_for_results() {
        let mut ring = Ring::default();
        ring.resize(4);
        let given = ring.working(&[moment(1), moment(2), moment(3), moment(4)], 0);
        assert_eq!(given.len(), 2);
        assert_eq!(ring.place(photo(1)), Some(2));
        assert_eq!(ring.place(photo(2)), Some(3));
        assert_eq!(ring.place(photo(3)), Some(2), "never a question's tile");
        let mut one = Ring::default();
        one.resize(1);
        one.working(&[moment(1)], 0);
        assert_eq!(one.place(photo(1)), None);
        assert_eq!(Ring::default().place(photo(1)), None, "no wall yet");
    }

    #[test]
    fn a_resized_wall_keeps_the_newest_and_moves_what_it_must() {
        let mut ring = Ring::default();
        ring.resize(4);
        for id in 1..=6 {
            ring.place(photo(id));
        }
        // The tiles hold 5, 6, 3, 4; photo 3 goes and 4 takes its place.
        assert_eq!(ring.resize(3), [Some(0), Some(1), Some(3)]);
        assert_eq!(ring.key(2), Some(photo(4)));
        assert_eq!(ring.resize(5), [Some(0), Some(1), Some(2), None, None]);
        assert_eq!(ring.place(photo(7)), Some(3), "the empty ones fill first");
        // A question outlives newer results.
        let mut asked = Ring::default();
        asked.resize(3);
        asked.working(&[moment(1)], 0);
        asked.place(photo(1));
        asked.place(photo(2));
        assert_eq!(asked.resize(2), [Some(0), Some(2)]);
        assert_eq!(asked.question(moment(1)), Some(0));
    }

    #[test]
    fn a_close_up_has_air_around_the_subject_and_stays_in_the_photo() {
        let near = |part: Part, x: f64, y: f64, w: f64, h: f64| {
            for (a, b) in [(part.x, x), (part.y, y), (part.w, w), (part.h, h)] {
                assert!((a - b).abs() < 1e-6, "{part:?}");
            }
        };
        // Half the photo's width, a square frame of a 3:2 photo: 0.87 heights.
        near(
            close_up([0.25, 0.4, 0.75, 0.6], 1.5, 1.0, 0.1),
            0.21,
            0.065,
            0.58,
            0.87,
        );
        // In a corner, and too small to be cut out any closer.
        near(
            close_up([0.0, 0.0, 0.02, 0.02], 1.5, 1.5, 0.25),
            0.0,
            0.0,
            0.25,
            0.25,
        );
        // A subject as large as the photo is the whole photo.
        near(
            close_up([0.0, 0.0, 1.0, 1.0], 1.5, 1.5, 0.25),
            0.0,
            0.0,
            1.0,
            1.0,
        );
        // An upright photo of a wide car: the frame's sides show no more of it.
        let part = close_up([0.0, 0.4, 1.0, 0.6], 0.667, 1.5, 0.25);
        assert!(part.w <= 1.0 && part.h <= 1.0 && part.x == 0.0, "{part:?}");
    }

    fn item(value: serde_json::Value) -> Item {
        let mut all =
            json!({"seq": 1_000_001, "imageId": 7, "file": "a.CR3", "thumbPath": "t.jpg"});
        all.as_object_mut()
            .unwrap()
            .extend(value.as_object().unwrap().clone());
        serde_json::from_value(all).unwrap()
    }

    #[test]
    fn a_photo_says_its_verdict_and_what_is_on_it() {
        let photo = item(
            json!({"kind": "photo", "stars": 4, "verdict": "sharp", "panning": true,
            "subjects": [{"id": 3, "cls": "car", "person": false, "conf": 0.9, "box": [0.1, 0.2, 0.5, 0.6]}]}),
        );
        assert_eq!(photo.key(), super::tests::photo(7));
        assert_eq!(photo.subjects[0].box_, Some([0.1, 0.2, 0.5, 0.6]));
        assert_eq!(subject_words(&photo.subjects[0]), "Car 90%");
        let said = words(&photo);
        assert_eq!((said.corner.as_str(), said.stars), ("Sharp pan", 4));
        assert_eq!(said.title, "");
        assert_eq!(said.spoken(&photo.file), "a.CR3, Sharp pan, 4 stars");
        let empty = words(&item(
            json!({"kind": "photo", "stars": null, "verdict": null}),
        ));
        assert_eq!(
            (empty.title.as_str(), empty.quiet, empty.stars),
            ("No vehicles or people", true, 0)
        );
    }

    #[test]
    fn a_number_says_how_sure_it_is() {
        let both = words(&item(json!({"kind": "number", "id": 3, "number": "42",
            "numberConf": 0.913, "plate": "ABC123", "plateConf": 0.8})));
        assert_eq!(both.title, "42");
        assert_eq!(both.lines, ["91% sure", "Plate ABC123"]);
        assert_eq!(both.corner, "Number");
        let plate = words(&item(json!({"kind": "number", "id": 3, "plate": "ABC123"})));
        assert_eq!(
            (plate.title.as_str(), plate.corner.as_str()),
            ("ABC123", "Plate")
        );
        let none = words(&item(json!({"kind": "number", "id": 3})));
        assert!(none.quiet);
        assert_eq!(none.title, "No number");
    }

    #[test]
    fn a_judged_photo_shows_its_readings_even_below_even_odds() {
        let judged = words(&item(json!({"kind": "moment", "readings": [
            {"tag": "drift", "label": "Drifting", "p": 0.82}, {"tag": "dust", "label": "Dust", "p": 0.31}]})));
        assert_eq!(judged.bars.len(), 2);
        assert_eq!(judged.bars[0].percent, "82%");
        assert!(judged.bars[0].strong && !judged.bars[1].strong);
        assert_eq!(
            words(&item(json!({"kind": "moment"}))).title,
            "Nothing special"
        );
    }

    #[test]
    fn a_name_leaves_out_what_was_not_read() {
        let named = words(&item(
            json!({"kind": "name", "id": 3, "title": "Ford Falcon",
            "description": "A red touring car", "colour": "red", "number": "7", "team": null}),
        ));
        assert_eq!(named.title, "#7 Ford Falcon");
        assert_eq!(named.lines, ["A red touring car"]);
        let seen = words(&item(
            json!({"kind": "name", "id": 3, "description": "A rider on a horse"}),
        ));
        assert_eq!(seen.title, "A rider on a horse");
        assert!(seen.lines.is_empty() && !seen.quiet);
        let bare = words(&item(
            json!({"kind": "name", "id": 3, "title": "Ford Falcon",
            "colour": "red", "team": "Shell V-Power"}),
        ));
        assert_eq!(bare.title, "Ford Falcon");
        assert_eq!(bare.lines, ["Red", "Shell V-Power"]);
        assert!(words(&item(json!({"kind": "name", "id": 3}))).quiet);
    }

    #[test]
    fn only_the_slow_steps_are_watched_while_they_work() {
        let worker = |step: &str, state: &str, subject: Option<i64>| PipelineWorker {
            state: state.into(),
            step: Some(step.into()),
            ms_in_step: 4_700.0,
            current: Some(LaneFrame {
                image_id: 7,
                detection_id: subject,
                file: "a.CR3".into(),
                ..LaneFrame::default()
            }),
            ..PipelineWorker::default()
        };
        let progress = ScanProgress {
            pipeline: ScanPipeline {
                workers: vec![
                    worker("detect", "working", None),
                    worker("ocr", "working", Some(3)),
                    worker("judge", "working", None),
                    worker("vision", "working", Some(3)),
                    worker("vision", "done", Some(4)),
                ],
                ..ScanPipeline::default()
            },
            ..ScanProgress::default()
        };
        let all = questions(&progress, None);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].key, moment(7));
        assert_eq!(
            (all[0].words.as_str(), all[0].time.as_str()),
            ("Looking", "4 s")
        );
        assert_eq!(whole_seconds(130_000.0), "2 min");
        assert_eq!(
            all[1].key,
            Key {
                kind: Kind::Name,
                id: 3
            }
        );
        assert_eq!(questions(&progress, Some(Kind::Name)).len(), 1);
    }

    #[test]
    fn results_go_up_a_few_at_a_time() {
        assert_eq!(next_up(0, 20), (0, 0));
        assert_eq!(next_up(1, 20), (1, 0));
        assert_eq!(next_up(6, 20), (2, 0));
        assert_eq!(next_up(40, 20), (3, 30), "half the wall waits at most");
        assert_eq!(next_up(3, 1), (1, 2));
    }

    #[test]
    fn a_picked_step_pins_the_wall_to_what_it_makes() {
        assert_eq!(kind_of("read"), Some(Kind::Photo));
        assert_eq!(kind_of("tag_angles"), Some(Kind::Angle));
        assert_eq!(kind_of("read_plates"), Some(Kind::Angle));
        assert_eq!(kind_of("identify:vision"), Some(Kind::Name));
        assert_eq!(kind_of("group"), None);
    }

    #[test]
    fn dealership_wall_renders_angle_cards_and_never_says_no_vehicles_or_people() {
        let angle = item(json!({
            "kind": "angle",
            "title": "Front 3/4 · Driver",
            "side": "R",
            "sideRole": "Driver",
            "prob": 0.96,
            "band": "high",
            "plateVisible": true,
            "plate": "ABC123",
            "verdict": "sharp",
            "stars": 4
        }));
        let said = words_for_mode(&angle, WallMode::DealershipAngles);
        assert_eq!(said.title, "Front 3/4 · Driver");
        assert_eq!(said.lines, ["96% sure", "Plate ABC123"]);
        assert_eq!((said.corner.as_str(), said.stars), ("Sharp", 4));
        assert!(!said.quiet);

        let plate_only = item(json!({
            "kind": "angle",
            "title": "Front 3/4",
            "side": "L",
            "sideRole": "Passenger",
            "prob": 0.82,
            "band": "high",
            "plateVisible": true
        }));
        let said = words_for_mode(&plate_only, WallMode::DealershipAngles);
        assert_eq!(said.title, "Front 3/4 · Passenger");
        assert_eq!(said.lines, ["82% sure", "Plate visible"]);
        assert_eq!(said.corner, "Angle");

        let low = item(json!({
            "kind": "angle",
            "title": "Detail · Wheel",
            "prob": 0.44,
            "band": "low",
            "verdict": "soft",
            "stars": 2
        }));
        let said = words_for_mode(&low, WallMode::DealershipAngles);
        assert_eq!(said.title, "Detail · Wheel");
        assert_eq!(said.lines, ["Needs check"]);
        assert_eq!(
            (said.corner.as_str(), said.tone, said.stars),
            ("Soft", "soft", 2)
        );

        // Pre-tagging dealership photo shows clean frame sharpness, never subjectless warning.
        let photo = item(json!({
            "kind": "photo",
            "verdict": "sharp",
            "stars": 4,
            "subjects": []
        }));
        let dealer_photo = words_for_mode(&photo, WallMode::DealershipAngles);
        assert_eq!(dealer_photo.title, "");
        assert!(!dealer_photo.quiet);
        assert_eq!(
            (dealer_photo.corner.as_str(), dealer_photo.stars),
            ("Sharp", 4)
        );
        assert_ne!(dealer_photo.title, "No vehicles or people");

        // Subjects mode preserves the existing message unchanged.
        let subject_photo = words_for_mode(&photo, WallMode::Subjects);
        assert_eq!(subject_photo.title, "No vehicles or people");
        assert!(subject_photo.quiet);
    }
}
