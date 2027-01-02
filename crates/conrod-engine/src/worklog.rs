//! What a run has produced, in the order it came out.
//!
//! The steps store their results in the album's tables, but a table says what is
//! there and not when it arrived: with several workers the ids do not finish in
//! order, and a window that asks for "everything after id N" misses the slow
//! ones. The scan, a rescan and the identify stages note each finished photo and
//! subject here instead, and the Scan page's wall follows the notes by number.
//! Only ids are kept; `scan_feed` reads the rest from the tables.

use serde_json::Value;
use std::collections::VecDeque;

/// The most results kept of each kind: more than any window shows.
const KEEP: usize = 120;
/// Albums kept at a time: one scans, and another can be identified beside it.
const RUNS: usize = 4;
/// The first number handed out. Lower numbers are free for results read back
/// from the tables, which come before anything this run produced.
pub const FIRST: u64 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A photo that was read, searched for subjects and rated.
    Photo,
    /// A subject whose number and plate were read.
    Number,
    /// A photo whose moments were judged.
    Moment,
    /// A subject that was named.
    Name,
    /// A dealership photo whose angle/side was tagged (or whose plate was read).
    Angle,
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::Photo,
        Kind::Number,
        Kind::Moment,
        Kind::Name,
        Kind::Angle,
    ];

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

/// One finished result.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub seq: u64,
    pub kind: Kind,
    /// An image for photos and moments, a detection for numbers and names.
    pub id: i64,
    /// What the step knows and the tables do not hold yet; `null` when nothing.
    pub note: Value,
}

#[derive(Debug, Default)]
struct Run {
    job: i64,
    identify_skipped: usize,
    kept: [VecDeque<Entry>; 5],
}

#[derive(Debug)]
pub struct WorkLog {
    next: u64,
    /// The album worked on last is at the back.
    runs: VecDeque<Run>,
}

impl Default for WorkLog {
    fn default() -> Self {
        WorkLog {
            next: FIRST,
            runs: VecDeque::new(),
        }
    }
}

impl WorkLog {
    /// A new run on `job`: what the last one produced is not its news. The
    /// numbers go on, so a window that is behind never takes old for new.
    pub fn begin(&mut self, job: i64) {
        self.runs.retain(|run| run.job != job);
        self.runs.push_back(Run {
            job,
            ..Run::default()
        });
        if self.runs.len() > RUNS {
            self.runs.pop_front();
        }
    }

    fn run(&self, job: i64) -> Option<&Run> {
        self.runs.iter().find(|run| run.job == job)
    }

    pub fn set_identify_skipped(&mut self, job: i64, count: usize) {
        if let Some(run) = self.runs.iter_mut().find(|run| run.job == job) {
            run.identify_skipped = count;
        }
    }

    pub fn identify_skipped(&self, job: i64) -> usize {
        self.run(job).map_or(0, |run| run.identify_skipped)
    }

    pub fn note(&mut self, job: i64, kind: Kind, id: i64, note: Value) {
        if self.run(job).is_none() {
            self.begin(job);
        }
        let entry = Entry {
            seq: self.next,
            kind,
            id,
            note,
        };
        self.next += 1;
        let Some(run) = self.runs.iter_mut().find(|run| run.job == job) else {
            return;
        };
        let kept = &mut run.kept[kind as usize];
        // The same subject again (read, then read once more) is one result.
        kept.retain(|old| old.id != id);
        kept.push_back(entry);
        if kept.len() > KEEP {
            kept.pop_front();
        }
    }

    /// The newest `limit` results of these kinds past `after`, oldest first.
    pub fn after(&self, job: i64, kinds: &[Kind], after: u64, limit: usize) -> Vec<Entry> {
        let Some(run) = self.run(job) else {
            return Vec::new();
        };
        let mut found: Vec<Entry> = kinds
            .iter()
            .flat_map(|kind| run.kept[*kind as usize].iter())
            .filter(|entry| entry.seq > after)
            .cloned()
            .collect();
        found.sort_by_key(|entry| entry.seq);
        let skip = found.len().saturating_sub(limit);
        found.split_off(skip)
    }

    /// Whether this run has produced anything of these kinds on `job`.
    pub fn has(&self, job: i64, kinds: &[Kind]) -> bool {
        self.run(job).is_some_and(|run| {
            kinds
                .iter()
                .any(|kind| !run.kept[*kind as usize].is_empty())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(entries: &[Entry]) -> Vec<i64> {
        entries.iter().map(|entry| entry.id).collect()
    }

    #[test]
    fn results_come_in_the_order_they_finished_whatever_their_ids() {
        let mut log = WorkLog::default();
        for id in [7, 5, 6] {
            log.note(1, Kind::Photo, id, Value::Null);
        }
        log.note(1, Kind::Number, 90, Value::Null);
        let all = log.after(1, &Kind::ALL, 0, 10);
        assert_eq!(ids(&all), [7, 5, 6, 90]);
        assert_eq!(all[0].seq, FIRST);
        // The slow one with the low id is not missed.
        let later = log.after(1, &Kind::ALL, all[1].seq, 10);
        assert_eq!(ids(&later), [6, 90]);
        assert_eq!(ids(&log.after(1, &[Kind::Photo], 0, 2)), [5, 6]);
    }

    #[test]
    fn a_new_run_starts_empty_and_goes_on_counting() {
        let mut log = WorkLog::default();
        log.note(1, Kind::Photo, 3, Value::Null);
        let before = log.after(1, &Kind::ALL, 0, 10)[0].seq;
        log.begin(1);
        assert!(!log.has(1, &Kind::ALL));
        log.note(1, Kind::Photo, 3, Value::Null);
        assert!(log.after(1, &Kind::ALL, 0, 10)[0].seq > before);
        // Another album's result never lands among this one's.
        log.note(2, Kind::Photo, 9, Value::Null);
        assert_eq!(ids(&log.after(1, &Kind::ALL, 0, 10)), [3]);
        assert_eq!(ids(&log.after(2, &Kind::ALL, 0, 10)), [9]);
        for job in 3..20 {
            log.note(job, Kind::Photo, 1, Value::Null);
        }
        assert_eq!(log.runs.len(), RUNS);
    }

    #[test]
    fn a_subject_read_twice_is_one_result_and_the_log_is_bounded() {
        let mut log = WorkLog::default();
        for id in 0..(KEEP as i64 + 30) {
            log.note(1, Kind::Moment, id, Value::Null);
        }
        assert_eq!(log.after(1, &[Kind::Moment], 0, 1000).len(), KEEP);
        log.note(1, Kind::Moment, KEEP as i64, Value::Null);
        let now = log.after(1, &[Kind::Moment], 0, 1000);
        assert_eq!(now.len(), KEEP);
        assert_eq!(now.last().unwrap().id, KEEP as i64);
    }
}
