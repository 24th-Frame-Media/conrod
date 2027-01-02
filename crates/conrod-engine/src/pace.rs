//! How far a whole scan is and how long it still takes.
//!
//! A scan is one line of work: reading the headers, culling every photo,
//! grouping, picking, reading numbers, spotting moments, naming subjects and a
//! last pass over the album. Most of those steps do not know how much is in
//! front of them until they start, and one naming can cost a hundred culled
//! photos, so a share counted from the steps that have started runs up to the
//! end and back again with every new step.
//!
//! This keeps the whole line in seconds instead. Each step costs what it was
//! measured to cost: in this scan as soon as a few items are through, before
//! that in the last scan (`scan-pace.json`), before that a plain default. A
//! step that has not started is counted with the items the last scan had per
//! photo. The share only ever moves forward: finished work takes its part of
//! what is left, so a wrong guess changes how fast the bar goes, never which way.

use conrod_core::progress::{
    IDENTIFY_DECISION, IDENTIFY_OCR, IDENTIFY_VISION, READ_PLATES, TAG_ANGLES,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::Path;

/// The header pass before the cull.
pub const SEED: &str = "seed";
/// Read, detect and sharpness: one pool takes a photo through all three.
pub const CULL: &str = "cull";
pub const GROUP: &str = "group";
pub const PICK: &str = "pick";
/// Grouping by looks and the final picks, after the subjects are named.
pub const FINISH: &str = "finish";

/// The file the measured speeds are kept in, in the data folder.
pub const FILE: &str = "scan-pace.json";

/// Items a step needs before its own measured speed is worth keeping.
const KEEP_AFTER: f64 = 5.0;
/// Photos an album needs before its items per photo say anything.
const PHOTOS_AFTER: f64 = 10.0;
/// How long a finished item counts towards the speed, and how many always do.
const WINDOW_SECONDS: f64 = 90.0;
const WINDOW_ITEMS: usize = 8;
/// The most a running scan claims: the last hundredth is for the end itself.
const ALMOST: f64 = 0.99;

/// One step's speed, as a scan measured it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Pace {
    /// Seconds from one finished item to the next, all workers together.
    pub seconds: f64,
    /// Items per photo of the album; 0 when it was not measured.
    #[serde(default)]
    pub per_photo: f64,
}

/// What earlier scans measured, by step (and model, where one is named).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Paces(pub BTreeMap<String, Pace>);

impl Paces {
    /// The speeds the last scans left in `root`; none when there are none.
    pub fn load(root: &Path) -> Paces {
        std::fs::read_to_string(root.join(FILE))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Put `measured` over what `root` already has. A failure costs the next
    /// scan a better estimate and nothing else.
    pub fn remember(root: &Path, measured: &Paces) {
        if measured.0.is_empty() {
            return;
        }
        let mut all = Paces::load(root);
        all.0
            .extend(measured.0.iter().map(|(k, v)| (k.clone(), *v)));
        if let Ok(text) = serde_json::to_string_pretty(&all) {
            let _ = std::fs::write(root.join(FILE), text);
        }
    }

    fn get(&self, key: &str) -> Option<Pace> {
        self.0
            .get(key)
            .copied()
            .filter(|pace| pace.seconds.is_finite() && pace.seconds > 0.0)
    }
}

/// The key a step's speed is kept under: another model is another speed.
fn key(step: &str, model: &str) -> String {
    if matches!(step, IDENTIFY_DECISION | IDENTIFY_VISION) && !model.is_empty() {
        format!("{step} {model}")
    } else {
        step.to_string()
    }
}

/// Seconds per item before anything was ever measured, and the seconds a step
/// needs before its first item (its model has to load).
fn default_cost(step: &str) -> (f64, f64) {
    match step {
        SEED => (0.01, 0.0),
        CULL => (0.15, 3.0),
        TAG_ANGLES => (0.05, 1.0),
        READ_PLATES => (0.15, 1.0),
        GROUP | PICK => (0.005, 0.0),
        FINISH => (0.02, 0.0),
        IDENTIFY_OCR => (0.6, 1.0),
        IDENTIFY_DECISION | IDENTIFY_VISION => (3.0, 8.0),
        _ => (0.1, 0.0),
    }
}

/// Items per photo before anything was ever measured.
fn default_per_photo(step: &str) -> f64 {
    match step {
        READ_PLATES => 0.3,
        IDENTIFY_OCR | IDENTIFY_VISION => 0.5,
        IDENTIFY_DECISION => 0.9,
        _ => 1.0,
    }
}

/// A step cheap enough that a wrong guess about it does not show.
fn cheap(step: &str) -> bool {
    matches!(step, SEED | GROUP | PICK | FINISH)
}

/// One step of the line as the scan sees it now.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub id: &'static str,
    /// The model it runs, when it runs one.
    pub model: String,
    pub done: f64,
    /// Items in front of it; `None` while nobody knows yet.
    pub total: Option<f64>,
    /// Somebody is working on it now.
    pub running: bool,
    /// Seconds it was held while other steps went on: not its speed.
    pub held: f64,
}

/// The time between finished items of one step.
#[derive(Debug, Default)]
pub struct Meter {
    /// Finished before this scan looked: a resume's earlier work took no time.
    base: Option<f64>,
    /// `(seconds, done)` each time an item finished.
    marks: VecDeque<(f64, f64)>,
}

impl Meter {
    /// `done` items were through at `at` seconds of working time.
    pub fn observe(&mut self, at: f64, done: f64) {
        let last = *self.base.get_or_insert(done);
        let last = self.marks.back().map_or(last, |mark| mark.1);
        if done < last {
            // The step was reset: what it did before says nothing now.
            *self = Meter {
                base: Some(done),
                marks: VecDeque::new(),
            };
            return;
        }
        if done == last {
            return;
        }
        self.marks.push_back((at, done));
        while self.marks.len() > WINDOW_ITEMS
            && self
                .marks
                .front()
                .is_some_and(|mark| at - mark.0 > WINDOW_SECONDS)
        {
            self.marks.pop_front();
        }
    }

    /// Seconds per item and the items that is measured on. The first item of a
    /// step also paid for its model, so the clock starts when it is through.
    pub fn pace(&self) -> Option<(f64, f64)> {
        let (first, last) = (self.marks.front()?, self.marks.back()?);
        let (seconds, items) = (last.0 - first.0, last.1 - first.1);
        (seconds > 0.0 && items > 0.0).then_some((seconds / items, items))
    }
}

#[derive(Debug, Default)]
struct Line {
    meter: Meter,
    /// Items already in the share.
    seen: f64,
    /// The step's start-up time is in the share too.
    started: bool,
    /// When somebody was first seen working on it.
    began: Option<f64>,
    /// Seconds from there to its end, for a pass that counts only when it is
    /// over and so has no items to time.
    took: Option<f64>,
}

/// The whole scan at one moment.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Reading {
    /// 0..1, never going back.
    pub fraction: f64,
    /// Seconds left, all steps together.
    pub left: Option<f64>,
    /// Every step still ahead has a measured speed, here or in an earlier scan.
    pub confident: bool,
}

/// The whole scan's share and time left.
#[derive(Debug, Default)]
pub struct Gauge {
    remembered: Paces,
    lines: HashMap<&'static str, Line>,
    fraction: f64,
    /// The time left last shown and when, so it counts down instead of jumping.
    shown: Option<(f64, f64)>,
}

impl Gauge {
    pub fn new(remembered: Paces) -> Gauge {
        Gauge {
            remembered,
            ..Gauge::default()
        }
    }

    /// Items `step` will have in an album of `photos`, before it knows itself.
    fn expected(&self, step: &Step, photos: f64) -> f64 {
        let per_photo = self
            .remembered
            .0
            .get(&key(step.id, &step.model))
            .map(|pace| pace.per_photo)
            .filter(|share| share.is_finite() && *share > 0.0)
            .unwrap_or_else(|| default_per_photo(step.id));
        (per_photo * photos).max(step.done)
    }

    /// Seconds per item of `step`, and whether that was ever measured. The
    /// scan's own speed takes over from the remembered one as items finish.
    fn seconds(&self, step: &Step) -> (f64, bool) {
        let known = self.remembered.get(&key(step.id, &step.model));
        let before = known.map_or_else(|| default_cost(step.id).0, |pace| pace.seconds);
        match self.lines.get(step.id).and_then(|line| line.meter.pace()) {
            Some((seconds, items)) => {
                let trust = items / (items + 3.0);
                (
                    seconds * trust + before * (1.0 - trust),
                    known.is_some() || items >= KEEP_AFTER,
                )
            }
            None => (before, known.is_some()),
        }
    }

    /// Look at the line `at` seconds into the scan, in the order it runs.
    /// `photos` is the album's size; `ended` says the scan is over.
    pub fn look(&mut self, at: f64, photos: f64, steps: &[Step], ended: bool) -> Reading {
        for step in steps {
            let line = self.lines.entry(step.id).or_default();
            line.meter.observe(at - step.held, step.done);
            if step.running {
                line.began.get_or_insert(at);
            }
            if let (Some(began), None) = (line.began, line.took) {
                if step.done > 0.0 && step.total.is_some_and(|total| step.done >= total) {
                    line.took = Some(at - began);
                }
            }
        }
        let (mut gained, mut ahead) = (0.0, 0.0);
        let (mut beside, mut in_line) = (0.0, 0.0);
        let mut confident = true;
        let reading_beside = steps
            .iter()
            .any(|step| step.id == IDENTIFY_OCR && step.running)
            && steps
                .iter()
                .any(|step| matches!(step.id, IDENTIFY_DECISION | IDENTIFY_VISION) && step.running);
        for step in steps {
            let total = step
                .total
                .unwrap_or_else(|| self.expected(step, photos))
                .max(step.done);
            let (seconds, measured) = self.seconds(step);
            let start = default_cost(step.id).1;
            let line = self.lines.entry(step.id).or_default();
            gained += (step.done - line.seen).max(0.0) * seconds;
            line.seen = step.done;
            let mut left = (total - step.done) * seconds;
            if total > 0.0 && step.done > 0.0 && !line.started {
                line.started = true;
                gained += start;
            } else if total > 0.0 && step.done <= 0.0 {
                left += start;
            }
            ahead += left;
            // Numbers are read beside the model steps when an album says so:
            // the two take the longer of them, not both.
            if reading_beside && step.id == IDENTIFY_OCR {
                beside += left;
            } else {
                in_line += left;
            }
            if left > 0.0 && !measured && !cheap(step.id) {
                confident = false;
            }
        }
        if gained > 0.0 {
            self.fraction += (1.0 - self.fraction) * gained / (gained + ahead);
        }
        self.fraction = self.fraction.clamp(0.0, ALMOST);
        if ended {
            self.fraction = 1.0;
        }
        let left = in_line.max(beside);
        let left = (!ended && left > 0.0).then(|| self.settle(at, left));
        Reading {
            fraction: self.fraction,
            left,
            confident: confident && left.is_some(),
        }
    }

    /// The time left to show: it counts down by itself and moves towards what
    /// the steps say over some ten seconds.
    fn settle(&mut self, at: f64, left: f64) -> f64 {
        let shown = match self.shown {
            Some((then, before)) if at > then => {
                let passed = at - then;
                let counted = (before - passed).max(0.0);
                counted + (left - counted) * (1.0 - (-passed / 8.0).exp())
            }
            Some((_, before)) => before,
            None => left,
        };
        self.shown = Some((at, shown));
        shown
    }

    /// What this scan measured, for the next one.
    pub fn measured(&self, photos: f64, steps: &[Step]) -> Paces {
        let mut out = Paces::default();
        for step in steps {
            let Some(line) = self.lines.get(step.id) else {
                continue;
            };
            let timed = line
                .meter
                .pace()
                .filter(|(_, items)| *items >= KEEP_AFTER)
                .map(|(seconds, _)| seconds);
            // A whole-album pass is timed as one: its models are loaded already,
            // so nothing but the photos is in that time.
            let whole = || {
                line.took
                    .filter(|took| cheap(step.id) && *took > 0.0 && step.done >= KEEP_AFTER)
                    .map(|took| took / step.done)
            };
            let Some(seconds) = timed.or_else(whole) else {
                continue;
            };
            let per_photo = match step.total {
                Some(total) if photos >= PHOTOS_AFTER => total / photos,
                _ => 0.0,
            };
            out.0
                .insert(key(step.id, &step.model), Pace { seconds, per_photo });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(id: &'static str, done: f64, total: Option<f64>) -> Step {
        Step {
            id,
            model: String::new(),
            done,
            total,
            running: total.is_some_and(|total| done < total) && done > 0.0,
            held: 0.0,
        }
    }

    /// A whole scan of 60 photos, second by second, as the steps really go: each
    /// one learns its size when it starts.
    fn scan(remembered: Paces) -> (Vec<Reading>, Paces) {
        let mut gauge = Gauge::new(remembered);
        let mut out = Vec::new();
        let plan: [(&'static str, f64, f64); 5] = [
            (CULL, 60.0, 0.3),
            (GROUP, 60.0, 0.01),
            (IDENTIFY_OCR, 26.0, 0.5),
            (IDENTIFY_DECISION, 51.0, 7.0),
            (IDENTIFY_VISION, 26.0, 2.5),
        ];
        let mut done = [0.0f64; 5];
        let mut at = 0.0;
        let mut now = 0;
        let mut last = Vec::new();
        while now < plan.len() {
            at += 0.25;
            let (_, total, seconds) = plan[now];
            done[now] = (done[now] + 0.25 / seconds).min(total);
            let steps: Vec<Step> = plan
                .iter()
                .enumerate()
                .map(|(i, &(id, total, _))| {
                    // Only a step that has started knows its size.
                    let known = i <= now || matches!(id, CULL | GROUP);
                    step(id, done[i].floor(), known.then_some(total))
                })
                .collect();
            out.push(gauge.look(at, 60.0, &steps, false));
            last = steps;
            if done[now] >= total {
                now += 1;
            }
        }
        let measured = gauge.measured(60.0, &last);
        out.push(gauge.look(at, 60.0, &last, true));
        (out, measured)
    }

    #[test]
    fn the_share_never_goes_back_and_ends_full() {
        let (seen, _) = scan(Paces::default());
        for pair in seen.windows(2) {
            assert!(
                pair[1].fraction >= pair[0].fraction,
                "{:?} then {:?}",
                pair[0],
                pair[1]
            );
        }
        // The cull is a few seconds of a scan that takes minutes: it must not
        // read as nearly done, whatever was guessed about the rest.
        let after_cull = seen[(18.0 / 0.25) as usize].fraction;
        assert!(after_cull < 0.3, "{after_cull}");
        assert!(seen[seen.len() - 2].fraction > 0.9);
        assert_eq!(seen.last().unwrap().fraction, 1.0);
        assert_eq!(seen.last().unwrap().left, None);
    }

    #[test]
    fn a_second_scan_knows_from_the_start_how_long_it_takes() {
        let (first, measured) = scan(Paces::default());
        assert!(
            !first[8].confident,
            "nothing about the slow steps is known yet"
        );
        assert!(measured.0.contains_key(IDENTIFY_DECISION));
        let (again, _) = scan(measured);
        let whole = again.len() as f64 * 0.25;
        for reading in again.iter().skip(80).step_by(200) {
            assert!(reading.confident);
        }
        let early = again[40].left.unwrap();
        assert!(
            (early - (whole - 10.0)).abs() < whole * 0.2,
            "10 s in, {early:.0} s left of {whole:.0}"
        );
        // The share goes with the time: half way through it reads near half.
        let half = again[again.len() / 2].fraction;
        assert!((half - 0.5).abs() < 0.12, "{half}");
    }

    #[test]
    fn a_resume_starts_where_the_album_was() {
        let mut gauge = Gauge::default();
        let steps = [step(CULL, 500.0, Some(1000.0))];
        let reading = gauge.look(0.0, 1000.0, &steps, false);
        assert!((reading.fraction - 0.5).abs() < 0.02, "{reading:?}");
        // The photos of the earlier run took no time in this one.
        let steps = [step(CULL, 501.0, Some(1000.0))];
        gauge.look(3.0, 1000.0, &steps, false);
        let steps = [step(CULL, 511.0, Some(1000.0))];
        gauge.look(4.0, 1000.0, &steps, false);
        assert_eq!(gauge.lines[CULL].meter.pace(), Some((0.1, 10.0)));
    }

    #[test]
    fn a_pass_that_counts_only_at_its_end_is_timed_as_a_whole() {
        let mut gauge = Gauge::default();
        let finish = |done: f64, running: bool| Step {
            running,
            ..step(FINISH, done, Some(100.0))
        };
        gauge.look(0.0, 100.0, &[finish(0.0, false)], false);
        gauge.look(10.0, 100.0, &[finish(0.0, true)], false);
        gauge.look(15.0, 100.0, &[finish(0.0, true)], false);
        let last = [finish(100.0, false)];
        gauge.look(20.0, 100.0, &last, false);
        assert_eq!(
            gauge.measured(100.0, &last).get(FINISH),
            Some(Pace {
                seconds: 0.1,
                per_photo: 1.0
            })
        );
    }

    #[test]
    fn a_held_step_does_not_look_slow() {
        let mut gauge = Gauge::default();
        let held = |done: f64, held: f64| Step {
            held,
            ..step(IDENTIFY_VISION, done, Some(50.0))
        };
        gauge.look(0.0, 50.0, &[held(0.0, 0.0)], false);
        gauge.look(10.0, 50.0, &[held(1.0, 0.0)], false);
        gauge.look(12.0, 50.0, &[held(2.0, 0.0)], false);
        // Paused for ten minutes while the numbers were read on beside it.
        gauge.look(614.0, 50.0, &[held(3.0, 600.0)], false);
        assert_eq!(gauge.lines[IDENTIFY_VISION].meter.pace(), Some((2.0, 2.0)));
    }

    #[test]
    fn a_step_read_beside_the_models_does_not_add_its_time() {
        let mut gauge = Gauge::default();
        let beside = |ocr: bool| {
            [
                Step {
                    running: ocr,
                    ..step(IDENTIFY_OCR, 1.0, Some(11.0))
                },
                Step {
                    running: true,
                    ..step(IDENTIFY_DECISION, 1.0, Some(11.0))
                },
            ]
        };
        let one_after_the_other = gauge.look(0.0, 20.0, &beside(false), false).left.unwrap();
        let together = Gauge::default()
            .look(0.0, 20.0, &beside(true), false)
            .left
            .unwrap();
        assert!(together < one_after_the_other);
        assert!((together - 30.0).abs() < 1e-6, "the longer one: {together}");
    }

    #[test]
    fn the_time_left_counts_down_between_items() {
        let mut gauge = Gauge::default();
        let steps = [step(IDENTIFY_VISION, 1.0, Some(11.0))];
        let first = gauge.look(0.0, 20.0, &steps, false).left.unwrap();
        let next = gauge.look(1.0, 20.0, &steps, false).left.unwrap();
        assert!(next < first && next > first - 1.0, "{first} then {next}");
    }

    #[test]
    fn the_measured_speeds_survive_a_restart_and_keep_the_others() {
        let root = std::env::temp_dir().join(format!("conrod-pace-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let _ = std::fs::remove_file(root.join(FILE));
        assert_eq!(Paces::load(&root), Paces::default());
        let one = |id: &str, seconds: f64| {
            let mut paces = Paces::default();
            paces.0.insert(
                id.to_string(),
                Pace {
                    seconds,
                    per_photo: 0.5,
                },
            );
            paces
        };
        Paces::remember(&root, &one(CULL, 0.2));
        Paces::remember(&root, &one(IDENTIFY_OCR, 0.7));
        Paces::remember(&root, &one(CULL, 0.3));
        let kept = Paces::load(&root);
        assert_eq!(kept.get(CULL).unwrap().seconds, 0.3);
        assert_eq!(kept.get(IDENTIFY_OCR).unwrap().seconds, 0.7);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn another_model_is_another_speed() {
        let named = |model: &str| Step {
            model: model.into(),
            ..step(IDENTIFY_VISION, 0.0, None)
        };
        let mut paces = Paces::default();
        paces.0.insert(
            key(IDENTIFY_VISION, "big"),
            Pace {
                seconds: 9.0,
                per_photo: 0.0,
            },
        );
        let gauge = Gauge::new(paces);
        assert_eq!(gauge.seconds(&named("big")), (9.0, true));
        assert_eq!(gauge.seconds(&named("small")), (3.0, false));
    }
}
