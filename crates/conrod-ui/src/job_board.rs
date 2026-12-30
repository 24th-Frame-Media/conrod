//! The one place album state is gathered for the window.
//!
//! The `jobs` rows arrive from several readers (the sidebar's throttled read,
//! the activity panel's refetch, a forced read before routing); they all land
//! in [`set_rows`]. What the engine is doing (`Status`: the active slot, the
//! queue, the background operations and their tasks; `scan_live`: the running
//! scan) is read when a state is wanted. `conrod_view::job_state` turns both
//! into one `JobState` per album, and the sidebar, the Library, the activity
//! block, the Scan page and the router all read that, never `Job.status` alone.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use conrod_view::job_state::{
    derive, derive_all, operations_from_status, JobContext, JobState, LiveJob,
};
use conrod_view::types::{Job, ScanProgress, Task};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::bridge::api::Api;
use crate::{AlbumRow, App, Shell, Status};

thread_local! {
    static ROWS: RefCell<Vec<Job>> = const { RefCell::new(Vec::new()) };
    static FED: Cell<bool> = const { Cell::new(false) };
    static ALBUMS: RefCell<Option<Rc<VecModel<AlbumRow>>>> = const { RefCell::new(None) };
    static STARTING: RefCell<Vec<(i64, Instant)>> = const { RefCell::new(Vec::new()) };
    static DUE: Cell<bool> = const { Cell::new(false) };
}

/// Something here changed an album's row: the next heartbeat reads the rows
/// again without waiting for its turn.
pub fn read_soon() {
    DUE.with(|due| due.set(true));
}

/// Whether that read is still owed.
pub fn due() -> bool {
    DUE.with(Cell::get)
}

/// A read of the rows begins now, after every change made so far.
pub fn read_started() {
    DUE.with(|due| due.set(false));
}

/// How long a start the engine accepted counts before its slot shows it.
const STARTING_FOR: Duration = Duration::from_secs(3);

/// A start (`scan`, `rescan`) the engine just accepted for this album: it reads
/// as running until the engine's own view says so (or a few seconds pass).
pub fn note_starting(id: i64) {
    crate::scan_live::forget(id);
    STARTING.with(|starting| {
        let mut starting = starting.borrow_mut();
        starting.retain(|(album, _)| *album != id);
        starting.push((id, Instant::now()));
    });
}

/// The engine took a rescan of this album. It is locked from now, so its
/// progress is its page.
pub fn rescan_started(app: &App, id: i64) {
    note_starting(id);
    app.global::<Shell>().invoke_open_scan(id as i32);
}

/// The engine reset this album: it is as it was before its first scan.
pub fn note_reset(id: i64) {
    crate::scan_live::forget(id);
    ROWS.with(|rows| {
        if let Some(job) = rows.borrow_mut().iter_mut().find(|job| job.id == id) {
            job.status = "indexed".into();
            (job.done, job.errors) = (0, None);
        }
    });
    read_soon();
}

/// The start did not happen (the engine refused it).
pub fn clear_starting(id: i64) {
    STARTING.with(|starting| starting.borrow_mut().retain(|(album, _)| *album != id));
}

/// Store a fresh `jobs` read. Returns whether anything changed.
pub fn set_rows(jobs: Vec<Job>) -> bool {
    FED.with(|fed| fed.set(true));
    ROWS.with(|rows| {
        let mut rows = rows.borrow_mut();
        if *rows == jobs {
            false
        } else {
            *rows = jobs;
            true
        }
    })
}

/// The last `jobs` read.
pub fn rows() -> Vec<Job> {
    ROWS.with(|rows| rows.borrow().clone())
}

/// Whether a `jobs` read has landed at all (a test or the first frames have
/// none, and must not wipe a screen's own seeded albums).
pub fn fed() -> bool {
    FED.with(Cell::get)
}

/// An album renamed here, ahead of the next read.
pub fn patch_label(id: i64, label: &str) {
    ROWS.with(|rows| {
        if let Some(job) = rows.borrow_mut().iter_mut().find(|job| job.id == id) {
            job.label = label.to_string();
        }
    });
}

/// An album forgotten here, ahead of the next read.
pub fn remove(id: i64) {
    ROWS.with(|rows| rows.borrow_mut().retain(|job| job.id != id));
}

/// The tasks on the status channel, as the pure logic reads them.
pub fn status_tasks(app: &App) -> Vec<Task> {
    app.global::<Status>()
        .get_tasks()
        .iter()
        .map(|task| Task {
            id: task.id as i64,
            label: task.label.to_string(),
            detail: task.detail.to_string(),
            state: task.state.to_string(),
            done: task.done as i64,
            total: task.total as i64,
            elapsed: Some(task.elapsed as f64),
            eta: (task.eta >= 0.0).then_some(task.eta as f64),
            error: (!task.error.is_empty()).then(|| task.error.to_string()),
            ..Task::default()
        })
        .collect()
}

fn live_of(live: &ScanProgress) -> LiveJob {
    LiveJob {
        job_id: live.job_id,
        state: live.state.clone(),
        paused: live.paused,
        finishing: live.finishing,
        stage: live.stage.clone(),
        done: live.done,
        total: live.total,
        share: live.overall.fraction,
        eta_s: live.overall.eta_s,
        eta_confident: live.overall.eta_confident,
        waiting: live.waiting.clone(),
    }
}

/// The scan snapshot the pump last took, whoever's it is.
pub fn live_job() -> Option<LiveJob> {
    let live = crate::scan_live::get();
    (!live.state.is_empty()).then(|| live_of(&live))
}

/// What the engine is doing right now: the active slot, the queue, the
/// background operations with their tasks, the scan's snapshot and those of the
/// albums that are read by themselves.
pub fn context(app: &App) -> JobContext {
    let status = app.global::<Status>();
    let tasks = status_tasks(app);
    let operations: Vec<String> = status
        .get_operations()
        .iter()
        .map(|key| key.to_string())
        .collect();
    let operations = operations_from_status(&operations, &tasks);
    let active = status.get_active_job();
    let live = live_job();
    JobContext {
        active_job: (active >= 0).then_some(active as i64),
        queue: status.get_queue().iter().map(|id| id as i64).collect(),
        paused: live
            .as_ref()
            .is_some_and(|live| live.is_live() && live.paused && live.job_id == active as i64),
        live,
        readings: crate::scan_live::readings()
            .iter()
            .map(|reading| live_of(reading))
            .collect(),
        operations,
        starting: STARTING.with(|starting| {
            starting
                .borrow()
                .iter()
                .filter(|(_, at)| at.elapsed() < STARTING_FOR)
                .map(|(id, _)| *id)
                .collect()
        }),
    }
}

/// One state per album, from the last `jobs` read.
pub fn states(app: &App) -> Vec<JobState> {
    states_in(&context(app))
}

/// One state per album in a context already read.
pub fn states_in(ctx: &JobContext) -> Vec<JobState> {
    ROWS.with(|rows| derive_all(&rows.borrow(), ctx))
}

/// One album's last `jobs` row.
pub fn job_of(id: i64) -> Option<Job> {
    ROWS.with(|rows| rows.borrow().iter().find(|job| job.id == id).cloned())
}

/// One album's row: the last one read, or read now where that has none.
pub fn row_of(api: &Api, id: i64) -> Option<Job> {
    job_of(id).or_else(|| {
        serde_json::from_value::<Vec<Job>>(api.jobs().ok()?)
            .ok()?
            .into_iter()
            .find(|job| job.id == id)
    })
}

/// One album's state, if the last read lists it.
pub fn state_of(app: &App, id: i64) -> Option<JobState> {
    let ctx = context(app);
    ROWS.with(|rows| {
        rows.borrow()
            .iter()
            .find(|job| job.id == id)
            .map(|job| derive(job, &ctx))
    })
}

/// The sidebar's Albums list, newest first, one dot per state.
fn album_rows(jobs: &[Job], states: &[JobState]) -> Vec<AlbumRow> {
    let mut rows: Vec<(f64, AlbumRow)> = jobs
        .iter()
        .zip(states)
        .map(|(job, state)| {
            let total_label = conrod_view::i18n::fmt_number(job.total as f64);
            (
                job.created_at,
                AlbumRow {
                    id: job.id.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                    label: job.label.clone().into(),
                    total: job.total.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                    note: state
                        .sidebar_note()
                        .unwrap_or_else(|| total_label.clone())
                        .into(),
                    total_label: total_label.into(),
                    status: state.word().into(),
                    locked: state.locked,
                },
            )
        })
        .collect();
    rows.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    rows.into_iter().map(|(_, row)| row).collect()
}

/// Write the sidebar's albums from the rows and the engine's live view, and
/// tell Review, whose album is one of them. Only what changed is touched, so the
/// 250 ms heartbeat can call this.
pub fn publish(app: &App) {
    if !fed() {
        return;
    }
    crate::screens::review::board_changed();
    crate::screens::review_top::board_changed(app);
    let states = states(app);
    let jobs = rows();
    let fresh = album_rows(&jobs, &states);
    let shell = app.global::<Shell>();
    shell.set_album_count(fresh.len() as i32);
    let model = ALBUMS.with(|slot| {
        let mut slot = slot.borrow_mut();
        let model = slot
            .get_or_insert_with(|| Rc::new(VecModel::default()))
            .clone();
        model
    });
    // The Shell's property may hold a model a test or another writer set.
    let ours = shell.get_albums();
    let owned = ours
        .as_any()
        .downcast_ref::<VecModel<AlbumRow>>()
        .is_some_and(|vec| std::ptr::eq(vec, Rc::as_ptr(&model)));
    if !owned {
        model.set_vec(fresh);
        shell.set_albums(ModelRc::from(model));
        return;
    }
    let same_shape = model.row_count() == fresh.len()
        && fresh
            .iter()
            .enumerate()
            .all(|(at, row)| model.row_data(at).is_some_and(|have| have.id == row.id));
    if !same_shape {
        model.set_vec(fresh);
        return;
    }
    for (at, row) in fresh.into_iter().enumerate() {
        if model.row_data(at).as_ref() != Some(&row) {
            model.set_row_data(at, row);
        }
    }
}

/// A `jobs` reply, parsed and stored, then the sidebar written.
pub fn apply_reply(app: &App, reply: &serde_json::Value) {
    if let Ok(jobs) = serde_json::from_value::<Vec<Job>>(reply.clone()) {
        set_rows(jobs);
        publish(app);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testing::window;
    use conrod_view::types::ScanOverall;

    pub(crate) fn album(id: i64, label: &str, status: &str, total: i64, done: i64) -> Job {
        Job {
            id,
            label: label.into(),
            status: status.into(),
            total,
            done,
            created_at: id as f64,
            ..Job::default()
        }
    }

    pub(crate) fn model_of<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
        ModelRc::new(VecModel::from(items))
    }

    pub(crate) fn rescan_task(done: i32, total: i32) -> crate::Task {
        crate::Task {
            id: 3,
            label: "Rescanning · album 7".into(),
            detail: "".into(),
            state: "running".into(),
            done,
            total,
            elapsed: 1.0,
            eta: 240.0,
            error: "".into(),
        }
    }

    fn row(app: &App, id: i32) -> AlbumRow {
        app.global::<Shell>()
            .get_albums()
            .iter()
            .find(|row| row.id == id)
            .expect("the album is in the sidebar")
    }

    #[test]
    fn a_rescan_flips_the_sidebar_row_to_running_and_locked_then_back() {
        let app = window();
        set_rows(vec![
            album(7, "2026-10-11_Sunday", "done", 2141, 2141),
            album(8, "Saturday", "done", 100, 100),
        ]);
        publish(&app);
        assert_eq!(row(&app, 7).status, "done");
        assert!(!row(&app, 7).locked);

        // A rescan is an operation: the row still says "done".
        let status = app.global::<Status>();
        status.set_operations(model_of(vec!["Rescanning:7".into()]));
        status.set_tasks(model_of(vec![rescan_task(158, 2141)]));
        publish(&app);
        let sunday = row(&app, 7);
        assert_eq!(sunday.status, "running");
        assert!(sunday.locked);
        assert_eq!(sunday.note, "7%");
        let saturday = row(&app, 8);
        assert_eq!(saturday.status, "done");
        assert!(!saturday.locked);
        assert_eq!(saturday.note, "100");

        status.set_tasks(model_of(vec![rescan_task(1000, 2141)]));
        publish(&app);
        assert_eq!(row(&app, 7).note, "47%");

        status.set_operations(model_of(Vec::new()));
        publish(&app);
        assert_eq!(row(&app, 7).status, "done");
        assert!(!row(&app, 7).locked);
    }

    #[test]
    fn a_finished_snapshot_and_a_running_one_are_told_apart_by_job_id() {
        let app = window();
        set_rows(vec![
            album(3, "Hillclimb", "done", 120, 120),
            album(4, "Summer", "done", 50, 50),
        ]);
        crate::scan_live::set(ScanProgress {
            job_id: 3,
            state: "done".into(),
            done: 120,
            total: 120,
            ..Default::default()
        });
        publish(&app);
        assert!(!row(&app, 3).locked, "a finished snapshot locks nothing");

        // Album 4 is the engine's running scan; the snapshot is its own.
        app.global::<Status>().set_active_job(4);
        crate::scan_live::set(ScanProgress {
            job_id: 4,
            state: "running".into(),
            stage: "read".into(),
            done: 10,
            total: 50,
            overall: ScanOverall {
                fraction: 0.129,
                ..Default::default()
            },
            ..Default::default()
        });
        publish(&app);
        assert_eq!(row(&app, 4).status, "running");
        assert_eq!(
            row(&app, 4).note,
            "12%",
            "the whole run's share, not the step's"
        );
        assert_eq!(row(&app, 3).status, "done");
    }

    #[test]
    fn an_album_that_was_reset_is_not_done_because_its_last_scan_was() {
        let app = window();
        set_rows(vec![album(3, "Hillclimb", "done", 120, 120)]);
        let last = ScanProgress {
            job_id: 3,
            state: "done".into(),
            ..Default::default()
        };
        crate::scan_live::set(last.clone());
        note_reset(3);
        publish(&app);
        let status = |app: &App| states(app)[0].status;
        assert_eq!(status(&app), conrod_view::job_state::JobStatus::Indexed);
        // Scanned once more: neither the row nor the slot has caught up yet.
        crate::scan_live::set(last);
        note_starting(3);
        assert_eq!(status(&app), conrod_view::job_state::JobStatus::Running);
        clear_starting(3);
        assert_eq!(status(&app), conrod_view::job_state::JobStatus::Indexed);
        // What is going on is never forgotten.
        crate::scan_live::set(ScanProgress {
            job_id: 3,
            state: "running".into(),
            ..Default::default()
        });
        note_starting(3);
        assert_eq!(crate::scan_live::get().state, "running");
        clear_starting(3);
    }

    #[test]
    fn an_album_read_by_itself_has_its_share_and_stays_open() {
        let app = window();
        set_rows(vec![
            album(3, "Hillclimb", "scanning", 120, 0),
            album(4, "Summer", "done", 50, 50),
        ]);
        let status = app.global::<Status>();
        status.set_active_job(3);
        status.set_operations(model_of(vec!["Identifying:4".into()]));
        crate::scan_live::set_readings(vec![ScanProgress {
            job_id: 4,
            state: "running".into(),
            reading: true,
            stage: "identify:ocr".into(),
            done: 10,
            total: 50,
            overall: ScanOverall {
                fraction: 0.31,
                ..Default::default()
            },
            ..Default::default()
        }]);
        publish(&app);
        let summer = row(&app, 4);
        assert_eq!(
            (summer.status.as_str(), summer.note.as_str()),
            ("running", "31%")
        );
        assert!(!summer.locked && row(&app, 3).locked);
        assert!(crate::scan_live::busy());
        status.set_operations(model_of(Vec::new()));
        publish(&app);
        assert_eq!(
            row(&app, 4).status,
            "done",
            "its last snapshot stays behind"
        );
    }

    #[test]
    fn a_start_the_engine_accepted_locks_the_row_at_once_and_a_refusal_unlocks_it() {
        let app = window();
        set_rows(vec![album(7, "Sunday", "stopped", 100, 40)]);
        publish(&app);
        assert_eq!(row(&app, 7).status, "stopped");
        note_starting(7);
        publish(&app);
        assert_eq!(row(&app, 7).status, "running");
        assert!(row(&app, 7).locked);
        clear_starting(7);
        publish(&app);
        assert_eq!(row(&app, 7).status, "stopped");
    }

    #[test]
    fn queued_rows_carry_their_place() {
        let app = window();
        set_rows(vec![
            album(1, "Running", "scanning", 10, 5),
            album(2, "Next", "done", 10, 10),
            album(3, "After", "done", 10, 10),
        ]);
        let status = app.global::<Status>();
        status.set_active_job(1);
        status.set_queue(model_of(vec![2, 3]));
        publish(&app);
        assert_eq!(row(&app, 2).status, "queued");
        assert_eq!(row(&app, 2).note, "#1");
        assert_eq!(row(&app, 3).note, "#2");
        assert!(row(&app, 3).locked);
    }
}
