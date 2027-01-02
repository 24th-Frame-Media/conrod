//! One state per album: what it is doing right now, in one vocabulary.
//!
//! Every surface that talks about an album's job (the sidebar dot and its
//! status counts, the Library card, the activity block and popover, the Scan
//! page and the routing of a click) reads a [`JobState`] from here instead of
//! guessing from the `jobs` row, `Status.activeJob` or "whatever scan is live".
//!
//! The inputs are the album's `jobs` row, the engine's active slot and queue,
//! the background operations (a rescan is one, not a scan job: it never writes
//! `status='scanning'`), and the last scan snapshot. The snapshot only counts
//! for the album whose `job_id` it carries and only while it is not terminal:
//! a finished snapshot lingers on the wire and must never make an album look
//! busy.

use std::collections::HashMap;

use crate::engine_text::engine_text_str;
use crate::health::{EXPORT, WRITE_AFTER_SCAN};
use crate::i18n::{fmt_number, t};
use crate::progress_words::{step_name, StepMode};
use crate::scan_page::{share_percent, time_left};
use crate::types::{Job, ScanWaiting, Task};
use crate::waiting::waiting_words;

/// The snapshot states that mean the run is still going.
const LIVE_STATES: [&str; 3] = ["starting", "running", "paused"];

/// The job statuses the engine writes while a scan is in flight.
const ACTIVE_ROWS: [&str; 5] = ["scanning", "indexing", "grouping", "picking", "identifying"];

/// What an album is doing, from busiest to idle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JobStatus {
    Running,
    Paused,
    Queued,
    Stopped,
    Done,
    DoneErrors,
    Error,
    Indexed,
    Idle,
}

/// The one colour family a status draws in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tone {
    /// Running and paused: the accent amber.
    Accent,
    /// Queued, stopped, indexed: warn yellow.
    Warn,
    /// Done: green.
    Ok,
    /// Done with errors: amber.
    Caution,
    /// Error: red.
    Bad,
    /// Nothing happening.
    Muted,
}

impl Tone {
    pub fn word(self) -> &'static str {
        match self {
            Tone::Accent => "accent",
            Tone::Warn => "warn",
            Tone::Ok => "ok",
            Tone::Caution => "caution",
            Tone::Bad => "bad",
            Tone::Muted => "muted",
        }
    }
}

impl JobStatus {
    /// The word the UI carries (`AlbumRow.status`, the chip's `state`).
    pub fn word(self) -> &'static str {
        match self {
            JobStatus::Running => "running",
            JobStatus::Paused => "paused",
            JobStatus::Queued => "queued",
            JobStatus::Stopped => "stopped",
            JobStatus::Done => "done",
            JobStatus::DoneErrors => "done_errors",
            JobStatus::Error => "error",
            JobStatus::Indexed => "indexed",
            JobStatus::Idle => "idle",
        }
    }

    pub fn tone(self) -> Tone {
        match self {
            JobStatus::Running | JobStatus::Paused => Tone::Accent,
            JobStatus::Queued | JobStatus::Stopped | JobStatus::Indexed => Tone::Warn,
            JobStatus::Done => Tone::Ok,
            JobStatus::DoneErrors => Tone::Caution,
            JobStatus::Error => Tone::Bad,
            JobStatus::Idle => Tone::Muted,
        }
    }

    /// The short chip word.
    pub fn label(self) -> String {
        match self {
            JobStatus::Running => t("Scanning", None, None),
            JobStatus::Paused => t("Paused", None, None),
            JobStatus::Queued => t("Queued", None, None),
            JobStatus::Stopped => t("Stopped", None, None),
            JobStatus::Done => t("Done", None, None),
            JobStatus::DoneErrors => t("Done with errors", None, None),
            JobStatus::Error => t("Error", None, None),
            JobStatus::Indexed => t("Indexed", None, None),
            JobStatus::Idle => t("Idle", None, None),
        }
    }

    /// Parse a word `word()` wrote (the sidebar's `AlbumRow.status`).
    pub fn parse(word: &str) -> JobStatus {
        match word {
            "running" => JobStatus::Running,
            "paused" => JobStatus::Paused,
            "queued" => JobStatus::Queued,
            "stopped" => JobStatus::Stopped,
            "done" => JobStatus::Done,
            "done_errors" => JobStatus::DoneErrors,
            "error" => JobStatus::Error,
            "indexed" => JobStatus::Indexed,
            _ => JobStatus::Idle,
        }
    }
}

/// The last scan snapshot, as the pump published it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiveJob {
    pub job_id: i64,
    pub state: String,
    /// The photographer holds the whole run.
    pub paused: bool,
    /// Only the last pass over the album is left.
    pub finishing: bool,
    pub stage: String,
    /// The step's own counts.
    pub done: i64,
    pub total: i64,
    /// 0..1 of the whole run, and the seconds the rest of it takes.
    pub share: f64,
    pub eta_s: Option<f64>,
    pub eta_confident: bool,
    /// A service holds the run back for now.
    pub waiting: Option<ScanWaiting>,
}

impl LiveJob {
    /// A snapshot counts only while its run is going. A finished one stays on
    /// the wire until the next scan replaces it.
    pub fn is_live(&self) -> bool {
        self.job_id >= 0 && LIVE_STATES.contains(&self.state.as_str())
    }

    fn terminal(&self) -> bool {
        self.job_id >= 0 && !self.state.is_empty() && !LIVE_STATES.contains(&self.state.as_str())
    }
}

/// The operations that read an album's subjects outside a scan. Each has a
/// snapshot of its own, and the Scan page shows it.
const READS: [&str; 3] = ["Identifying", "Rerunning identify", "Rerunning moments"];

/// One background operation on an album (`Rescanning:17`), with its task's
/// counts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OperationLive {
    pub key: String,
    pub kind: String,
    pub job: i64,
    pub done: i64,
    pub total: i64,
    pub paused: bool,
    pub eta_s: Option<f64>,
}

impl OperationLive {
    /// A re-measure rewrites the album's numbers, so the album is locked (no
    /// Review) until it ends. Other operations (identify, a stage rerun,
    /// filling thumbnails) leave it reviewable.
    pub fn locks(&self) -> bool {
        ["Rescanning", "Re-scoring"]
            .iter()
            .any(|kind| self.kind.starts_with(kind))
    }

    pub fn reads(&self) -> bool {
        READS.contains(&self.kind.as_str())
    }

    /// Housekeeping that is not the album's job: nothing to show about it.
    fn quiet(&self) -> bool {
        self.kind.starts_with("Filling thumbnails") || self.kind == WRITE_AFTER_SCAN
    }
}

/// The operations the engine says are running (`Status.operations`, keys like
/// `Rescanning:17`), each joined to its running task (`Rescanning · album 17`)
/// for done / total. Finished tasks stay in the task list; only a running or
/// paused one counts.
pub fn operations_from_status(operations: &[String], tasks: &[Task]) -> Vec<OperationLive> {
    operations
        .iter()
        .filter_map(|key| {
            let (kind, job) = key.rsplit_once(':')?;
            let job: i64 = job.trim().parse().ok()?;
            let label = format!("{kind} · album {job}");
            let task = tasks
                .iter()
                .filter(|task| {
                    task.label == label && (task.state == "running" || task.state == "paused")
                })
                .max_by_key(|task| task.id);
            Some(OperationLive {
                key: key.clone(),
                kind: kind.to_string(),
                job,
                done: task.map_or(0, |task| task.done),
                total: task.map_or(0, |task| task.total),
                paused: task.is_some_and(|task| task.state == "paused"),
                eta_s: task.and_then(|task| task.eta),
            })
        })
        .collect()
}

/// Everything album state is derived from besides the `jobs` rows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JobContext {
    /// The engine's one running scan (`Status.activeJob`).
    pub active_job: Option<i64>,
    /// Albums waiting their turn, next first.
    pub queue: Vec<i64>,
    /// The running scan is paused.
    pub paused: bool,
    pub live: Option<LiveJob>,
    /// The last snapshot of every album that is read by itself. They count
    /// while the operation runs.
    pub readings: Vec<LiveJob>,
    pub operations: Vec<OperationLive>,
    /// Albums whose start the engine just accepted but whose run has not yet
    /// shown in its slot (a few hundred milliseconds): they already read as
    /// running, so the page that opens for them is not a stale "done".
    pub starting: Vec<i64>,
}

impl JobContext {
    /// The place in line, counting from 1.
    pub fn queue_position(&self, id: i64) -> Option<i64> {
        self.queue
            .iter()
            .position(|queued| *queued == id)
            .map(|at| at as i64 + 1)
    }

    fn operation(&self, id: i64) -> Option<&OperationLive> {
        self.operations
            .iter()
            .filter(|op| op.job == id && !op.quiet())
            .max_by_key(|op| op.locks())
    }

    /// The snapshot, only if it is this album's and still going.
    fn live_for(&self, id: i64) -> Option<&LiveJob> {
        self.live
            .as_ref()
            .filter(|live| live.job_id == id && live.is_live())
    }
}

/// What an album is running, when it is running.
#[derive(Debug, Clone, PartialEq)]
pub enum Activity {
    Scan,
    Operation(String),
}

/// The one state of one album.
#[derive(Debug, Clone, PartialEq)]
pub struct JobState {
    pub id: i64,
    pub label: String,
    pub status: JobStatus,
    pub activity: Option<Activity>,
    /// Photos in the album (the `jobs` row).
    pub photos: i64,
    /// Progress counts: the running step's own while it runs (both zero until
    /// they are known), the album's frames read otherwise.
    pub done: i64,
    pub total: i64,
    /// The share of the whole run while it runs, of the album's photos read
    /// otherwise. `None` until there is one to show.
    pub percent: Option<i64>,
    /// The step the run is on, "" when it has none to name.
    pub stage: String,
    /// "about 4 min left", "" when unknown.
    pub eta: String,
    /// "Waiting for OpenCode: ... Trying again at 14:32.", "" when nothing
    /// holds the run back. It stands where the time left would, which is false
    /// while the run waits.
    pub waiting: String,
    /// Place in line counting from 1.
    pub queue_position: Option<i64>,
    /// Review is closed and the Scan view is the album's page: a scan or a
    /// re-measure running or paused, or the album waiting its turn. A run that
    /// leaves the album reviewable (identify, a stage rerun) is running but
    /// not locked.
    pub locked: bool,
    pub errors: i64,
}

fn percent(done: i64, total: i64) -> Option<i64> {
    (total > 0).then(|| crate::format::pct(done.max(0), total))
}

impl JobState {
    pub fn word(&self) -> &'static str {
        self.status.word()
    }

    pub fn tone(&self) -> Tone {
        self.status.tone()
    }

    /// "158 of 2,141", "" while the total is not known.
    pub fn progress_text(&self) -> String {
        if self.total <= 0 {
            return String::new();
        }
        t(
            "{done} of {total}",
            Some(&[
                ("done", fmt_number(self.done.max(0) as f64)),
                ("total", fmt_number(self.total as f64)),
            ]),
            None,
        )
    }

    /// What the run is called: the operation's own name, else "Scanning".
    pub fn activity_word(&self) -> String {
        match &self.activity {
            Some(Activity::Operation(kind)) => engine_text_str(kind),
            _ => t("Scanning", None, None),
        }
    }

    /// Its subjects are being read, outside a scan.
    pub fn reads(&self) -> bool {
        matches!(&self.activity, Some(Activity::Operation(kind)) if READS.contains(&kind.as_str()))
    }

    /// Take the share, the step and the time left from the run's snapshot. Its
    /// last steps come after its own last word.
    fn follow(&mut self, live: &LiveJob) {
        self.percent = Some(share_percent(live.share).min(99));
        self.stage = if live.finishing || live.terminal() {
            (self.done, self.total) = (0, 0);
            t("Finishing up", None, None)
        } else {
            (self.done, self.total) = (live.done, live.total);
            step_name(Some(&live.stage), StepMode::Import)
        };
        if self.status != JobStatus::Paused && !live.terminal() {
            match &live.waiting {
                Some(waiting) => self.waiting = waiting_words(waiting),
                None => self.eta = time_left(live.eta_s, live.eta_confident),
            }
        }
    }

    /// An export runs. It is over in moments and leaves the album as it is, so
    /// where albums are sorted or counted by their state it does not show.
    pub fn exporting(&self) -> bool {
        matches!(&self.activity, Some(Activity::Operation(kind)) if kind == EXPORT)
    }

    /// "Scanning · 42%", "Paused · 42%", "Queued · #2"; the plain status word
    /// for every other state.
    pub fn chip_text(&self) -> String {
        let word = match self.status {
            JobStatus::Running => self.activity_word(),
            JobStatus::Paused => self.status.label(),
            JobStatus::Queued => return queued_text(self.queue_position),
            other => return other.label(),
        };
        match self.percent {
            Some(percent) => format!("{word} · {percent}%"),
            None => word,
        }
    }

    /// The sidebar's right-hand reading: the share while it runs, else none.
    pub fn sidebar_note(&self) -> Option<String> {
        match self.status {
            JobStatus::Running | JobStatus::Paused => {
                self.percent.map(|percent| format!("{percent}%"))
            }
            JobStatus::Queued => self.queue_position.map(|place| format!("#{place}")),
            _ => None,
        }
    }

    /// Why Review is closed, or "" when it is open.
    pub fn lock_reason(&self) -> String {
        if !self.locked {
            return String::new();
        }
        match self.status {
            JobStatus::Queued => t("Queued — review opens when it has been scanned", None, None),
            _ => t("Scanning — review opens when done", None, None),
        }
    }

    /// "‹step› · 158 of 2,141 · about 4 min left", the activity block's second
    /// line.
    pub fn step_line(&self) -> String {
        let step = if self.stage.is_empty() {
            self.activity_word()
        } else {
            self.stage.clone()
        };
        [
            step,
            self.progress_text(),
            self.eta.clone(),
            self.waiting.clone(),
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
    }
}

/// Where a resume picks the pipeline up, in words (`scan_status`'s
/// `resume_stage`): "" for a word it does not know.
pub fn resume_stage_label(word: &str) -> String {
    match word {
        "scan" => t("reading photos", None, None),
        "tag_angles" => t("tagging angles and sides", None, None),
        "read_plates" => t("reading plates", None, None),
        "group" => t("grouping bursts", None, None),
        "pick" => t("picking keepers", None, None),
        "identify" => t("identifying subjects", None, None),
        "taste" => t("scoring taste", None, None),
        _ => String::new(),
    }
}

/// "Queued · #2", plain "Queued" when the place is not known.
pub fn queued_text(position: Option<i64>) -> String {
    match position {
        Some(place) => t(
            "Queued · #{place}",
            Some(&[("place", place.to_string())]),
            None,
        ),
        None => t("Queued", None, None),
    }
}

/// The album's state from its row and the engine's context.
pub fn derive(job: &Job, ctx: &JobContext) -> JobState {
    let queue_position = ctx.queue_position(job.id);
    let row = job.status.to_lowercase();
    let row_active = ACTIVE_ROWS.contains(&row.as_str());
    let scan_running = ctx.active_job == Some(job.id);
    let operation = ctx.operation(job.id);
    let live = ctx.live_for(job.id);
    // A finished snapshot of this album settles a row that is still catching
    // up with it.
    let ended = ctx
        .live
        .as_ref()
        .filter(|live| live.job_id == job.id && live.terminal() && !scan_running)
        .map(|live| live.state.as_str());

    let mut state = JobState {
        id: job.id,
        label: job.label.clone(),
        status: JobStatus::Idle,
        activity: None,
        photos: job.total,
        done: job.done,
        total: job.total,
        percent: percent(job.done, job.total),
        stage: String::new(),
        eta: String::new(),
        waiting: String::new(),
        queue_position,
        locked: false,
        errors: job.errors.unwrap_or(0),
    };

    if scan_running || (row_active && ended.is_none() && operation.is_none()) {
        state.status = if scan_running && ctx.paused {
            JobStatus::Paused
        } else {
            JobStatus::Running
        };
        state.activity = Some(Activity::Scan);
        state.locked = true;
        // The row's counts are of photos, not of this run: without a snapshot
        // there is no share to show yet.
        (state.done, state.total, state.percent) = (0, 0, None);
        if let Some(live) = live {
            state.follow(live);
        }
    } else if let Some(op) = operation {
        let reading = ctx
            .readings
            .iter()
            .find(|reading| op.reads() && reading.job_id == job.id);
        state.status = if op.paused || reading.is_some_and(|reading| reading.paused) {
            JobStatus::Paused
        } else {
            JobStatus::Running
        };
        state.activity = Some(Activity::Operation(op.kind.clone()));
        state.locked = op.locks();
        match reading {
            // Another album's photos are measured first.
            Some(reading) if reading.state == "starting" => {
                (state.done, state.total, state.percent) = (0, 0, None);
                if ctx.active_job.is_some_and(|active| active != job.id) {
                    state.stage = t("Waiting for another scan", None, None);
                }
            }
            Some(reading) => state.follow(reading),
            None => {
                state.done = op.done;
                state.total = op.total;
                state.percent = percent(op.done, op.total);
                if !op.paused {
                    state.eta = time_left(op.eta_s, true);
                }
            }
        }
    } else if queue_position.is_some() || row == "queued" {
        state.status = JobStatus::Queued;
        state.locked = true;
    } else if ctx.starting.contains(&job.id) {
        state.status = JobStatus::Running;
        state.activity = Some(Activity::Scan);
        state.locked = true;
    } else {
        state.status = base_status(job, ended);
    }
    state
}

/// The album's resting status, from its stored row (or the run that just
/// ended and that the row has not caught up with).
pub(crate) fn base_status(job: &Job, ended: Option<&str>) -> JobStatus {
    if let Some(ended) = ended {
        return match ended {
            "done" => JobStatus::Done,
            "done_errors" => JobStatus::DoneErrors,
            "error" => JobStatus::Error,
            _ => JobStatus::Stopped,
        };
    }
    match job.status.to_lowercase().as_str() {
        "done" => JobStatus::Done,
        "done_errors" => JobStatus::DoneErrors,
        "error" => JobStatus::Error,
        "stopped" | "incomplete" => JobStatus::Stopped,
        "indexed" => JobStatus::Indexed,
        _ if job.total == 0 => JobStatus::Idle,
        _ => JobStatus::Done,
    }
}

/// One state per job, in the jobs' own order.
pub fn derive_all(jobs: &[Job], ctx: &JobContext) -> Vec<JobState> {
    jobs.iter().map(|job| derive(job, ctx)).collect()
}

/// The states by album id.
pub fn by_id(states: &[JobState]) -> HashMap<i64, &JobState> {
    states.iter().map(|state| (state.id, state)).collect()
}

/// The album the activity block speaks about: the running scan first, then a
/// locking operation, then any other run, then the next album in line.
pub fn primary(states: &[JobState]) -> Option<&JobState> {
    let rank = |state: &JobState| -> Option<u8> {
        match (&state.status, &state.activity) {
            (JobStatus::Running | JobStatus::Paused, Some(Activity::Scan)) => Some(0),
            (JobStatus::Running | JobStatus::Paused, Some(Activity::Operation(_)))
                if state.locked =>
            {
                Some(1)
            }
            (JobStatus::Running | JobStatus::Paused, _) => Some(2),
            _ => None,
        }
    };
    states
        .iter()
        .filter_map(|state| rank(state).map(|rank| (rank, state)))
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, state)| state)
}

/// The page an album opens on: its progress while it is locked, else the page
/// its own status calls for.
pub fn open_page(state: &JobState) -> &'static str {
    if state.locked {
        return "Scan";
    }
    match state.status {
        // Stopped with frames read opens what those frames are for; stopped
        // with nothing read opens the worker screen.
        JobStatus::Stopped if state.done > 0 => "Review",
        JobStatus::Stopped | JobStatus::Error => "Scan",
        JobStatus::Idle if state.photos == 0 => "Scan",
        _ => "Review",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(id: i64, status: &str, total: i64, done: i64) -> Job {
        Job {
            id,
            label: format!("Album {id}"),
            status: status.into(),
            total,
            done,
            ..Job::default()
        }
    }

    fn live(job_id: i64, state: &str, done: i64, total: i64) -> LiveJob {
        LiveJob {
            job_id,
            state: state.into(),
            stage: "read".into(),
            done,
            total,
            share: 0.42,
            eta_s: Some(240.0),
            eta_confident: true,
            ..LiveJob::default()
        }
    }

    fn task(id: i64, label: &str, state: &str, done: i64, total: i64) -> Task {
        Task {
            id,
            label: label.into(),
            state: state.into(),
            done,
            total,
            ..Task::default()
        }
    }

    #[test]
    fn the_vocabulary_and_tones_are_one_table() {
        let all = [
            (JobStatus::Running, "running", Tone::Accent),
            (JobStatus::Paused, "paused", Tone::Accent),
            (JobStatus::Queued, "queued", Tone::Warn),
            (JobStatus::Stopped, "stopped", Tone::Warn),
            (JobStatus::Indexed, "indexed", Tone::Warn),
            (JobStatus::Done, "done", Tone::Ok),
            (JobStatus::DoneErrors, "done_errors", Tone::Caution),
            (JobStatus::Error, "error", Tone::Bad),
            (JobStatus::Idle, "idle", Tone::Muted),
        ];
        for (status, word, tone) in all {
            assert_eq!(status.word(), word);
            assert_eq!(status.tone(), tone);
            assert_eq!(JobStatus::parse(word), status);
        }
        assert_eq!(JobStatus::DoneErrors.label(), "Done with errors");
    }

    #[test]
    fn a_rescan_of_a_done_album_is_running_and_locked() {
        let ops = operations_from_status(
            &["Rescanning:7".to_string()],
            &[
                task(3, "Rescanning · album 7", "running", 158, 2141),
                task(1, "Rescanning · album 7", "done", 2141, 2141),
            ],
        );
        assert_eq!(ops.len(), 1);
        assert_eq!((ops[0].done, ops[0].total), (158, 2141));
        let ctx = JobContext {
            operations: ops,
            ..JobContext::default()
        };
        // The row still says "done": a rescan never writes `scanning`.
        let state = derive(&job(7, "done", 2141, 2141), &ctx);
        assert_eq!(state.status, JobStatus::Running);
        assert!(state.locked);
        assert_eq!(
            state.activity,
            Some(Activity::Operation("Rescanning".into()))
        );
        assert_eq!(
            (state.done, state.total, state.percent),
            (158, 2141, Some(7))
        );
        assert_eq!(state.chip_text(), "Rescanning · 7%");
        assert_eq!(state.sidebar_note().as_deref(), Some("7%"));
        assert_eq!(open_page(&state), "Scan");
        assert_eq!(state.lock_reason(), "Scanning — review opens when done");
        // Another album with a finished row is untouched.
        let other = derive(&job(8, "done", 10, 10), &ctx);
        assert_eq!(other.status, JobStatus::Done);
        assert!(!other.locked);
    }

    #[test]
    fn an_operation_without_a_running_task_is_running_with_unknown_counts() {
        let ops = operations_from_status(
            &["Rescanning:7".to_string()],
            &[task(1, "Rescanning · album 7", "done", 9, 9)],
        );
        let ctx = JobContext {
            operations: ops,
            ..JobContext::default()
        };
        let state = derive(&job(7, "done", 9, 9), &ctx);
        assert_eq!(state.status, JobStatus::Running);
        assert_eq!(state.progress_text(), "");
        assert_eq!(state.chip_text(), "Rescanning");
        assert_eq!(state.sidebar_note(), None);
    }

    #[test]
    fn a_background_identify_runs_but_does_not_lock_review() {
        let ops = operations_from_status(
            &[
                "Identifying:7".to_string(),
                "Filling thumbnails:7".to_string(),
            ],
            &[task(2, "Identifying · album 7", "running", 4, 40)],
        );
        let ctx = JobContext {
            operations: ops,
            ..JobContext::default()
        };
        let state = derive(&job(7, "done", 100, 100), &ctx);
        assert_eq!(state.status, JobStatus::Running);
        assert_eq!(
            state.activity,
            Some(Activity::Operation("Identifying".into()))
        );
        assert_eq!(state.chip_text(), "Identifying · 10%");
        assert!(!state.locked);
        assert_eq!(open_page(&state), "Review");
        assert_eq!(state.lock_reason(), "");
        // Housekeeping alone shows nothing.
        for kind in ["Filling thumbnails", "Applying stars and picks"] {
            let quiet = derive(
                &job(8, "done", 5, 5),
                &JobContext {
                    operations: operations_from_status(&[format!("{kind}:8")], &[]),
                    ..JobContext::default()
                },
            );
            assert_eq!(quiet.activity, None, "{kind}");
            assert_eq!(quiet.status, JobStatus::Done, "{kind}");
        }
    }

    #[test]
    fn an_album_that_is_read_by_itself_goes_by_its_own_snapshot() {
        let of = |reading: LiveJob, active: Option<i64>| JobContext {
            active_job: active,
            readings: vec![live(9, "running", 1, 2), reading],
            operations: operations_from_status(
                &["Identifying:7".into()],
                &[task(2, "Identifying · album 7", "running", 4, 40)],
            ),
            ..JobContext::default()
        };
        let album = job(7, "done", 100, 100);
        let reading = LiveJob {
            stage: "identify:vision".into(),
            ..live(7, "running", 12, 60)
        };
        let state = derive(&album, &of(reading.clone(), None));
        assert!(state.reads() && !state.locked);
        assert_eq!(
            state.chip_text(),
            "Identifying · 42%",
            "the run's share, not the task's"
        );
        assert_eq!(
            state.step_line(),
            "Naming subjects · 12 of 60 · about 4 min left"
        );
        let held = LiveJob {
            paused: true,
            ..reading.clone()
        };
        assert_eq!(derive(&album, &of(held, None)).chip_text(), "Paused · 42%");
        // Another album is measured first: nobody knows how far this one is.
        let waits = LiveJob {
            state: "starting".into(),
            share: 0.0,
            ..reading.clone()
        };
        let state = derive(&album, &of(waits, Some(3)));
        assert_eq!(
            (state.percent, state.step_line().as_str()),
            (None, "Waiting for another scan")
        );
        // Its last word is out and the operation is about to end.
        let ended = LiveJob {
            state: "done".into(),
            share: 1.0,
            ..reading
        };
        let state = derive(&album, &of(ended.clone(), None));
        assert_eq!(
            (state.percent, state.stage.as_str()),
            (Some(99), "Finishing up")
        );
        let over = JobContext {
            readings: vec![ended],
            ..JobContext::default()
        };
        assert_eq!(derive(&album, &over).status, JobStatus::Done);
    }

    #[test]
    fn an_export_is_seen_and_keeps_nobody_out() {
        let ctx = JobContext {
            operations: operations_from_status(
                &["Writing metadata:7".into()],
                &[task(2, "Writing metadata · album 7", "running", 4, 40)],
            ),
            ..JobContext::default()
        };
        let state = derive(&job(7, "done", 100, 100), &ctx);
        assert!(state.exporting());
        assert_eq!(state.chip_text(), "Exporting · 10%");
        assert_eq!(state.step_line(), "Exporting · 4 of 40");
        assert_eq!(open_page(&state), "Review");
    }

    #[test]
    fn a_start_the_engine_accepted_locks_the_album_before_its_slot_shows_it() {
        let ctx = JobContext {
            starting: vec![7],
            ..JobContext::default()
        };
        let state = derive(&job(7, "done", 100, 100), &ctx);
        assert_eq!(state.status, JobStatus::Running);
        assert!(state.locked);
        assert_eq!(open_page(&state), "Scan");
        assert_eq!(derive(&job(8, "done", 5, 5), &ctx).status, JobStatus::Done);
    }

    #[test]
    fn the_running_scan_reads_its_own_snapshot_by_job_id() {
        let ctx = JobContext {
            active_job: Some(3),
            live: Some(live(3, "running", 158, 2141)),
            ..JobContext::default()
        };
        let state = derive(&job(3, "scanning", 2141, 0), &ctx);
        assert_eq!(state.status, JobStatus::Running);
        assert_eq!((state.done, state.total), (158, 2141));
        // The share is the whole run's, not the step's.
        assert_eq!(state.chip_text(), "Scanning · 42%");
        assert_eq!(state.sidebar_note().as_deref(), Some("42%"));
        assert_eq!(state.eta, "about 4 min left");
        assert!(state.locked);
        // The same snapshot says nothing about another album.
        let other = derive(&job(4, "done", 50, 50), &ctx);
        assert_eq!(other.status, JobStatus::Done);
        assert_eq!((other.done, other.total), (50, 50));
        assert!(!other.locked);
    }

    #[test]
    fn a_scan_that_just_started_is_running_before_the_row_catches_up() {
        let ctx = JobContext {
            active_job: Some(3),
            ..JobContext::default()
        };
        // The row still says "done" and no snapshot has arrived: the album is
        // running, and nobody knows how far.
        let state = derive(&job(3, "done", 100, 100), &ctx);
        assert_eq!(state.status, JobStatus::Running);
        assert!(state.locked);
        assert_eq!(state.chip_text(), "Scanning");
        assert_eq!(state.sidebar_note(), None);
        assert_eq!(state.step_line(), "Scanning");
    }

    #[test]
    fn a_finished_snapshot_is_not_live() {
        for finished in ["done", "done_errors", "stopped", "error"] {
            let snapshot = live(3, finished, 2141, 2141);
            assert!(!snapshot.is_live());
            let ctx = JobContext {
                live: Some(snapshot),
                ..JobContext::default()
            };
            // Whatever the row says, a finished snapshot never makes the
            // album busy and never lends it counts.
            let state = derive(&job(3, "done", 2141, 2141), &ctx);
            assert!(!state.locked, "{finished}");
            assert_eq!(state.activity, None, "{finished}");
        }
        assert!(live(3, "running", 1, 2).is_live());
        assert!(live(3, "paused", 1, 2).is_live());
        assert!(!live(-1, "running", 1, 2).is_live());
    }

    #[test]
    fn a_row_still_scanning_settles_to_its_finished_snapshot() {
        let ctx = JobContext {
            live: Some(live(3, "done", 100, 100)),
            ..JobContext::default()
        };
        let state = derive(&job(3, "scanning", 100, 100), &ctx);
        assert_eq!(state.status, JobStatus::Done);
        assert!(!state.locked);
        let stopped = derive(
            &job(3, "scanning", 100, 40),
            &JobContext {
                live: Some(live(3, "stopped", 40, 100)),
                ..JobContext::default()
            },
        );
        assert_eq!(stopped.status, JobStatus::Stopped);
    }

    #[test]
    fn a_stored_scanning_row_is_running_even_without_a_snapshot() {
        let state = derive(&job(3, "scanning", 120, 62), &JobContext::default());
        assert_eq!(state.status, JobStatus::Running);
        assert!(state.locked);
        assert_eq!(state.percent, None);
    }

    #[test]
    fn a_paused_scan_stays_locked() {
        let ctx = JobContext {
            active_job: Some(3),
            paused: true,
            live: Some(live(3, "running", 10, 20)),
            ..JobContext::default()
        };
        let state = derive(&job(3, "scanning", 20, 10), &ctx);
        assert_eq!(state.status, JobStatus::Paused);
        assert!(state.locked);
        assert_eq!(state.chip_text(), "Paused · 42%");
        assert_eq!(state.eta, "", "no time runs while nothing does");
    }

    #[test]
    fn queued_albums_carry_their_place_and_are_locked() {
        let ctx = JobContext {
            active_job: Some(1),
            queue: vec![5, 6],
            ..JobContext::default()
        };
        let second = derive(&job(6, "done", 10, 10), &ctx);
        assert_eq!(second.status, JobStatus::Queued);
        assert_eq!(second.queue_position, Some(2));
        assert_eq!(second.chip_text(), "Queued · #2");
        assert_eq!(second.sidebar_note().as_deref(), Some("#2"));
        assert!(second.locked);
        assert_eq!(open_page(&second), "Scan");
        // A stored `queued` row the queue does not list yet is still queued.
        let stale = derive(&job(9, "queued", 10, 0), &JobContext::default());
        assert_eq!(stale.status, JobStatus::Queued);
        assert_eq!(stale.chip_text(), "Queued");
    }

    #[test]
    fn a_stopped_album_shows_its_real_share_not_zero() {
        let state = derive(&job(4, "stopped", 340, 119), &JobContext::default());
        assert_eq!(state.status, JobStatus::Stopped);
        assert_eq!(
            (state.done, state.total, state.percent),
            (119, 340, Some(35))
        );
        assert!(!state.locked);
        assert_eq!(open_page(&state), "Review");
        let nothing = derive(&job(4, "stopped", 340, 0), &JobContext::default());
        assert_eq!(open_page(&nothing), "Scan");
    }

    #[test]
    fn waiting_in_the_queue_beats_a_start_that_has_not_shown_yet() {
        let ctx = JobContext {
            active_job: Some(1),
            queue: vec![7],
            starting: vec![7],
            ..JobContext::default()
        };
        let state = derive(&job(7, "done", 10, 10), &ctx);
        assert_eq!(state.status, JobStatus::Queued);
        assert_eq!(state.queue_position, Some(1));
    }

    #[test]
    fn resume_stages_have_words() {
        assert_eq!(resume_stage_label("group"), "grouping bursts");
        assert_eq!(resume_stage_label("nonsense"), "");
    }

    #[test]
    fn resting_rows_map_to_the_vocabulary() {
        let ctx = JobContext::default();
        let word = |status: &str, total: i64| derive(&job(1, status, total, total), &ctx).word();
        assert_eq!(word("done", 10), "done");
        assert_eq!(word("done_errors", 10), "done_errors");
        assert_eq!(word("error", 10), "error");
        assert_eq!(word("incomplete", 10), "stopped");
        assert_eq!(word("indexed", 10), "indexed");
        assert_eq!(word("", 0), "idle");
        assert_eq!(open_page(&derive(&job(1, "error", 10, 3), &ctx)), "Scan");
        assert_eq!(open_page(&derive(&job(1, "done", 10, 10), &ctx)), "Review");
        assert_eq!(
            open_page(&derive(&job(1, "indexed", 10, 10), &ctx)),
            "Review"
        );
    }

    #[test]
    fn the_primary_album_is_the_scan_then_a_locking_operation() {
        let ctx = JobContext {
            active_job: Some(2),
            operations: vec![OperationLive {
                key: "Rescanning:1".into(),
                kind: "Rescanning".into(),
                job: 1,
                done: 5,
                total: 10,
                ..OperationLive::default()
            }],
            ..JobContext::default()
        };
        let states = derive_all(&[job(1, "done", 10, 10), job(2, "done", 10, 10)], &ctx);
        assert_eq!(primary(&states).map(|s| s.id), Some(2));
        let only_op = derive_all(
            &[job(1, "done", 10, 10)],
            &JobContext {
                operations: ctx.operations.clone(),
                ..JobContext::default()
            },
        );
        assert_eq!(primary(&only_op).map(|s| s.id), Some(1));
        assert_eq!(
            primary(&derive_all(
                &[job(1, "done", 10, 10)],
                &JobContext::default()
            )),
            None
        );
    }

    #[test]
    fn the_activity_line_names_step_counts_and_time() {
        let ctx = JobContext {
            active_job: Some(3),
            live: Some(live(3, "running", 158, 2141)),
            ..JobContext::default()
        };
        let state = derive(&job(3, "scanning", 2141, 0), &ctx);
        assert_eq!(
            state.step_line(),
            "Reading photos · 158 of 2,141 · about 4 min left"
        );
        // A service holds the run back: its time left would be false.
        let waits = JobContext {
            live: Some(LiveJob {
                waiting: Some(ScanWaiting {
                    service: "OpenCode".into(),
                    reason: "slow_down".into(),
                    until: 1_760_000_000.0,
                }),
                ..live(3, "running", 158, 2141)
            }),
            ..ctx.clone()
        };
        let state = derive(&job(3, "scanning", 2141, 0), &waits);
        assert_eq!(state.eta, "");
        assert_eq!(
            state.step_line(),
            "Reading photos · 158 of 2,141 · Waiting for OpenCode: it asked Conrod to slow down. Trying again at 08:54."
        );
        // The last pass has no photos to count.
        let ctx = JobContext {
            live: Some(LiveJob {
                finishing: true,
                ..live(3, "running", 158, 2141)
            }),
            ..ctx
        };
        let state = derive(&job(3, "scanning", 2141, 0), &ctx);
        assert_eq!(state.step_line(), "Finishing up · about 4 min left");
    }

    /// The page the Library card of `job` opens.
    fn card_page(job: &Job, ctx: &JobContext) -> &'static str {
        open_page(&derive(job, ctx))
    }

    fn live_context(id: i64) -> JobContext {
        JobContext {
            active_job: Some(id),
            ..JobContext::default()
        }
    }

    #[test]
    fn a_library_card_opens_the_worker_screen_while_its_scan_is_live() {
        let job = Job {
            id: 7,
            status: "done".into(),
            total: 10,
            done: 10,
            ..Job::default()
        };
        let none = JobContext::default();
        assert_eq!(card_page(&job, &live_context(7)), "Scan");
        assert_eq!(card_page(&job, &none), "Review");
        let scanning = Job {
            status: "scanning".into(),
            ..job.clone()
        };
        assert_eq!(card_page(&scanning, &none), "Scan");
        let queued = Job {
            status: "queued".into(),
            ..job.clone()
        };
        assert_eq!(card_page(&queued, &none), "Scan");
        // Waiting in the engine's queue locks Review whatever the row says.
        let waiting = JobContext {
            queue: vec![7],
            ..JobContext::default()
        };
        assert_eq!(card_page(&job, &waiting), "Scan");
    }

    #[test]
    fn a_locked_album_routes_to_scan_even_when_it_is_a_rescan() {
        let done = Job {
            id: 7,
            status: "done".into(),
            total: 2141,
            done: 2141,
            ..Job::default()
        };
        let rescan = JobContext {
            operations: vec![OperationLive {
                key: "Rescanning:7".into(),
                kind: "Rescanning".into(),
                job: 7,
                done: 158,
                total: 2141,
                ..OperationLive::default()
            }],
            ..JobContext::default()
        };
        assert_eq!(card_page(&done, &rescan), "Scan");
        // Another album is untouched.
        let other = Job { id: 8, ..done };
        assert_eq!(card_page(&other, &rescan), "Review");
    }

    #[test]
    fn a_stopped_album_with_frames_opens_review_but_an_empty_one_opens_scan() {
        let read = Job {
            id: 7,
            status: "stopped".into(),
            total: 2141,
            done: 118,
            ..Job::default()
        };
        let none = JobContext::default();
        // The card body and Enter open what the frames are for, not the
        // worker screen again; an album stopped before it read anything
        // still opens Scan, as the explicit "Resume scan" action does.
        assert_eq!(card_page(&read, &none), "Review");
        let unread = Job {
            done: 0,
            ..read.clone()
        };
        assert_eq!(card_page(&unread, &none), "Scan");
        let empty = Job {
            total: 0,
            done: 0,
            ..read.clone()
        };
        assert_eq!(card_page(&empty, &none), "Scan");
        // A stopped album that is scanning again is live, whatever it read.
        assert_eq!(card_page(&read, &live_context(7)), "Scan");
        let queued_read = Job {
            status: "queued".into(),
            ..read
        };
        assert_eq!(card_page(&queued_read, &none), "Scan");
    }
}
