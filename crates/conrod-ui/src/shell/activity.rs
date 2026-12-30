// SPDX-License-Identifier: AGPL-3.0-or-later
//
//! The sidebar activity block, ported from React's `ActivityBlock.tsx`:
//! the collapsed health line (dot, album or health label, step and counts,
//! thin progress bar) and its expanded panel — Activity (running tasks with
//! Cancel, the scan's Pause/Resume/Stop and per-stage Resume, the Scans
//! list with its own controls, the finished history and the event log) and
//! Setup (model readiness groups).
//!
//! Everything is fed from the engine's `Status` global and `scan_live`, the
//! `jobs` list and a `models_status` read, through the ported conrod-view
//! logic (`health_status`, `dropdown_rows`/`job_chip`, `model_groups`,
//! `parked_stage_ids`, the write-failure split). Every button sends its real
//! bridge command (`pause`, `resume_scan`, `stop`, `cancel_operation`,
//! `unqueue`, `stage_pause`) and the panel redraws from the next status
//! push — no local-only transitions.
//!
//! The jobs list is refetched while a scan runs (throttled, on status
//! revisions): an album created by the running import appears in the
//! sidebar instead of "All albums 0 / No albums yet".

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use slint::{ComponentHandle, Model};

use conrod_view::activity_error::{folder_of, job_id_of_task, split_write_failure, ActivityTask};
use conrod_view::engine_text::engine_text_str;
use conrod_view::export::outcome;
use conrod_view::health::{
    health_status, is_file_write, is_file_write_failure, is_per_file_failure, model_groups,
    model_word, work_label, HealthStatus,
};
use conrod_view::i18n::{fmt_number, t, tn};
use conrod_view::job_state::{derive, primary, Activity, JobContext, JobState, JobStatus};
use conrod_view::scan_page::time_left;
use conrod_view::stage_state::{parked_stage_ids, stage_name};
use conrod_view::types::{Job, ModelInfo, Task};

use crate::bridge::exec::Exec;
use crate::models::{kept, kept_by};
use crate::{
    ActivityJobRow, ActivityModelRow, ActivityParkedRow, ActivityTaskRow, App, ScanState, Shell,
    Status,
};

/// How often the jobs list may refetch while panels change.
const JOBS_REFETCH: Duration = Duration::from_secs(2);
/// How many albums the popover lists below what runs and waits.
const RECENT_ALBUMS: usize = 8;
/// How often the Setup tab's model rows may refetch.
const MODELS_REFETCH: Duration = Duration::from_secs(30);

/// The activity controller: the jobs and models it last fetched, and the
/// stop acknowledgement cleared when the run actually ends.
pub struct Ctl {
    weak: RefCell<slint::Weak<App>>,
    exec: Rc<RefCell<Option<Exec>>>,
    models: Arc<Mutex<Vec<ModelInfo>>>,
    jobs_at: Cell<Option<Instant>>,
    models_at: Cell<Option<Instant>>,
    last_revision: Cell<i32>,
    stopping: Cell<bool>,
    was_open: Cell<bool>,
    /// The panel inputs last published, so an unchanged heartbeat rebuilds
    /// and reassigns nothing.
    published: Cell<Option<u64>>,
    /// Refetched rows landed: the jobs and model panels must follow them.
    jobs_ver: Cell<u64>,
    models_ver: Cell<u64>,
    /// The albums that ran or waited since the app started: Recent lists
    /// only these, so a restart opens on an empty history. A cleared or
    /// dismissed album leaves the set.
    session: RefCell<std::collections::HashSet<i64>>,
    /// Finished tasks up to this id were cleared from Recent.
    cleared_tasks: Cell<i64>,
    #[cfg(test)]
    publishes: Cell<u32>,
}

pub fn install(app: &App, exec: Rc<RefCell<Option<Exec>>>) -> Rc<Ctl> {
    let ctl = Rc::new(Ctl {
        weak: RefCell::new(app.as_weak()),
        exec,
        models: Arc::new(Mutex::new(Vec::new())),
        jobs_at: Cell::new(None),
        models_at: Cell::new(None),
        last_revision: Cell::new(i32::MIN),
        stopping: Cell::new(false),
        was_open: Cell::new(false),
        published: Cell::new(None),
        jobs_ver: Cell::new(0),
        models_ver: Cell::new(0),
        session: RefCell::new(std::collections::HashSet::new()),
        cleared_tasks: Cell::new(i64::MIN),
        #[cfg(test)]
        publishes: Cell::new(0),
    });
    wire(&ctl);
    ctl
}

fn call(app: &App, ctl: &Ctl, action: &str, args: Value) {
    if let Some(exec) = ctl.exec.borrow().as_ref() {
        exec.call(app, action.to_string(), args, |_, _| {});
    }
}

fn wire(ctl: &Rc<Ctl>) {
    let weak = ctl.weak.borrow().clone();
    // Each Shell callback sends its bridge command; state follows Status.
    macro_rules! simple {
        ($method:ident, $action:expr) => {{
            let weak = weak.clone();
            let ctl = ctl.clone();
            move || {
                if let Some(app) = weak.upgrade() {
                    call(&app, &ctl, $action, json!({}));
                }
            }
        }};
    }
    if let Some(app) = weak.upgrade() {
        let shell = app.global::<Shell>();
        shell.on_activity_pause(simple!(pause, "pause"));
        shell.on_activity_resume(simple!(resume, "resume_scan"));
        {
            let weak = weak.clone();
            let ctl = ctl.clone();
            shell.on_activity_stop(move || {
                if let Some(app) = weak.upgrade() {
                    ctl.stopping.set(true);
                    app.global::<Shell>().set_activity_stopping(true);
                    call(&app, &ctl, "stop", json!({}));
                }
            });
        }
        {
            let weak = weak.clone();
            let ctl = ctl.clone();
            shell.on_activity_cancel(move |key| {
                if let Some(app) = weak.upgrade() {
                    call(
                        &app,
                        &ctl,
                        "cancel_operation",
                        json!({ "key": key.as_str() }),
                    );
                }
            });
        }
        {
            let weak = weak.clone();
            let ctl = ctl.clone();
            shell.on_activity_unqueue(move |id| {
                if let Some(app) = weak.upgrade() {
                    call(&app, &ctl, "unqueue", json!({ "jobId": id }));
                }
            });
        }
        {
            let weak = weak.clone();
            let ctl = ctl.clone();
            shell.on_activity_resume_stage(move |stage| {
                if let Some(app) = weak.upgrade() {
                    let job = shell_job(&app);
                    call(
                        &app,
                        &ctl,
                        "stage_pause",
                        json!({ "jobId": job, "stage": stage.as_str(), "paused": false }),
                    );
                }
            });
        }
        {
            let weak = weak.clone();
            let ctl = ctl.clone();
            shell.on_activity_dismiss(move |id| {
                ctl.session.borrow_mut().remove(&(id as i64));
                if let Some(app) = weak.upgrade() {
                    ctl.published.set(None);
                    ctl.publish(&app);
                }
            });
        }
        {
            let weak = weak.clone();
            let ctl = ctl.clone();
            shell.on_activity_clear_recent(move || {
                let Some(app) = weak.upgrade() else { return };
                // What still runs or waits stays; the finished go.
                let live: std::collections::HashSet<i64> = crate::job_board::states(&app)
                    .iter()
                    .filter(|state| {
                        matches!(
                            state.status,
                            JobStatus::Running | JobStatus::Paused | JobStatus::Queued
                        )
                    })
                    .map(|state| state.id)
                    .collect();
                ctl.session.borrow_mut().retain(|id| live.contains(id));
                let newest = status_tasks(&app)
                    .iter()
                    .filter(|task| task.state != "running" && task.state != "paused")
                    .map(|task| task.id)
                    .max();
                if let Some(newest) = newest {
                    ctl.cleared_tasks.set(ctl.cleared_tasks.get().max(newest));
                }
                ctl.published.set(None);
                ctl.publish(&app);
            });
        }
        {
            let weak = weak.clone();
            shell.on_activity_show_file(move |folder| {
                if weak.upgrade().is_some() {
                    show_folder(folder.as_str());
                }
            });
        }
    }
}

/// The album stage controls act on: the live scan's, else the shell's open one.
fn shell_job(app: &App) -> i64 {
    let live = crate::scan_live::get();
    if !live.state.is_empty() {
        return live.job_id;
    }
    app.global::<Shell>().get_job().max(0) as i64
}

/// Open a folder in the desktop's file manager (React's `openPath(folder)`).
fn show_folder(folder: &str) {
    if folder.is_empty() {
        return;
    }
    if let Err(error) = crate::open::open_path(folder) {
        eprintln!("Conrod: could not open {folder}: {error}");
    }
}

impl Ctl {
    /// One heartbeat from the shell tick: redraw the block from `Status`,
    /// refetch the jobs/models when due, and clear the stop acknowledgement
    /// once no run is active.
    pub fn refresh(&self, app: &App) {
        let _span = crate::ui_trace::TraceSpan::new("activity-refresh", app);
        let shell = app.global::<Shell>();
        let status = app.global::<Status>();
        let revision = status.get_revision();
        let open = shell.get_activity_open();
        let opened_now = open && !self.was_open.get();
        self.was_open.set(open);
        if status.get_active_job() < 0 {
            self.stopping.set(false);
        }
        self.maybe_refetch_jobs(app, revision, opened_now);
        self.maybe_refetch_models(app, opened_now);
        let inputs = inputs(app, self);
        if self.published.get() != Some(inputs) {
            self.publish(app);
        }
    }

    fn maybe_refetch_jobs(&self, app: &App, revision: i32, opened_now: bool) {
        let status = app.global::<Status>();
        let open = app.global::<Shell>().get_activity_open();
        let busy = status.get_active_job() >= 0
            || status.get_queue().row_count() > 0
            || status
                .get_tasks()
                .iter()
                .any(|task| task.state == "running" || task.state == "paused");
        let revision_changed = revision != self.last_revision.get();
        if revision_changed {
            self.last_revision.set(revision);
        }
        let due = match self.jobs_at.get() {
            None => true,
            Some(at) => at.elapsed() >= JOBS_REFETCH,
        };
        if !due || !(opened_now || (busy && revision_changed) || (open && revision_changed)) {
            return;
        }
        self.jobs_at.set(Some(Instant::now()));
        if let Some(exec) = self.exec.borrow().as_ref() {
            exec.call(app, "jobs", json!({}), move |app, reply| {
                if let Ok(value) = reply {
                    if let Ok(jobs) = serde_json::from_value::<Vec<Job>>(value) {
                        crate::job_board::set_rows(jobs);
                        crate::job_board::publish(app);
                        // Replies land on the window thread, where the
                        // controller registry lives.
                        if let Some(ctl) = ACTIVITY.with(|slot| slot.borrow().clone()) {
                            ctl.jobs_ver.set(ctl.jobs_ver.get().wrapping_add(1));
                            ctl.publish(app);
                        }
                    }
                }
            });
        }
    }

    fn maybe_refetch_models(&self, app: &App, opened_now: bool) {
        let setup_open = app.global::<Shell>().get_activity_open()
            && app.global::<Shell>().get_activity_tab() == "models";
        let due = match self.models_at.get() {
            None => true,
            Some(at) => at.elapsed() >= MODELS_REFETCH,
        };
        if !due || !(opened_now || setup_open) {
            return;
        }
        self.models_at.set(Some(Instant::now()));
        if let Some(exec) = self.exec.borrow().as_ref() {
            let store = self.models.clone();
            exec.call(app, "models_status", json!({}), move |app, reply| {
                if let Ok(value) = reply {
                    let rows = value
                        .get("rows")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    if let Ok(models) = serde_json::from_value::<Vec<ModelInfo>>(Value::Array(rows))
                    {
                        *store.lock().unwrap_or_else(|e| e.into_inner()) = models;
                        if let Some(ctl) = ACTIVITY.with(|slot| slot.borrow().clone()) {
                            ctl.models_ver.set(ctl.models_ver.get().wrapping_add(1));
                            ctl.publish(app);
                        }
                    }
                }
            });
        }
    }

    fn publish(&self, app: &App) {
        let shell = app.global::<Shell>();
        let status = app.global::<Status>();
        let tasks = status_tasks(app);
        let models = self
            .models
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let health = health_status(
            Some(&tasks),
            if models.is_empty() {
                None
            } else {
                Some(&models)
            },
        );
        let setup_health = health_status(
            Some(&[]),
            if models.is_empty() {
                None
            } else {
                Some(&models)
            },
        );
        let jobs = crate::job_board::rows();
        let states = crate::job_board::states(app);
        let board = crate::job_board::context(app);
        let lead = primary(&states).cloned();
        let active_job = status.get_active_job();
        let queue: Vec<i64> = status.get_queue().iter().map(|id| id as i64).collect();
        let operations: Vec<String> = status
            .get_operations()
            .iter()
            .map(|op| op.to_string())
            .collect();
        let running_tasks: Vec<&Task> = tasks
            .iter()
            .filter(|task| task.state == "running" || task.state == "paused")
            .collect();
        let running = !running_tasks.is_empty()
            || active_job >= 0
            || operations.iter().any(|op| op.starts_with("Identifying:"));
        shell.set_activity_stopping(self.stopping.get());
        shell.set_activity_tone(health.tone.into());
        // The pill follows the open tab, as React's does.
        let setup_tab = shell.get_activity_tab() == "models";
        let pill = if setup_tab { &setup_health } else { &health };
        shell.set_activity_pill_label(pill.label.clone().into());
        shell.set_activity_pill_tone(pill.tone.into());

        let album_label = album_of(&jobs, active_job);
        let page_album = page_album(app);
        let label = if let Some(lead) = &lead {
            lead.label.clone()
        } else if running && !album_label.is_empty() {
            album_label.clone()
        } else if running && active_job >= 0 {
            health.label.clone()
        } else if running && !page_album.is_empty() {
            page_album.clone()
        } else {
            health.label.clone()
        };
        shell.set_activity_label(label.clone().into());

        let open_job_id = if let Some(lead) = &lead {
            lead.id
        } else if active_job >= 0 {
            active_job as i64
        } else {
            identifying_id(&operations).unwrap_or(-1)
        };
        shell.set_activity_open_job_id(open_job_id as i32);

        // Beside the name: what the leading album is at and how far along it
        // is, else the active task's counts, else the waiting count, else a
        // failed album's unreadable-frames line. The panel has the rest.
        let step = match &lead {
            Some(lead) => lead.chip_text(),
            None => step_line(app, &tasks, &health, &label, &queue, &jobs),
        };
        shell.set_activity_step(step.into());

        // Parked stages (by their own control) and the scan's own pause.
        let parked = parked_rows(&jobs);
        let scan_paused = board.paused;
        shell.set_activity_scan_paused(scan_paused);
        shell.set_activity_parked(kept(
            shell.get_activity_parked(),
            parked
                .iter()
                .map(|stage| ActivityParkedRow {
                    stage: stage.clone().into(),
                    label: stage_name(Some(stage)).into(),
                })
                .collect(),
        ));

        let mut active_sorted: Vec<&Task> = running_tasks.clone();
        active_sorted.sort_by_key(|a| std::cmp::Reverse(a.id));
        let active_job_view = jobs.iter().find(|job| job.id == active_job as i64);
        let scan_task_id =
            active_job_view.and_then(|_| scan_task(&tasks, active_job, &jobs).map(|t| t.id));
        let active_in_scans = open_job_id >= 0 && jobs.iter().any(|job| job.id == open_job_id);
        // A task or operation that belongs to an album with a row below is
        // that row's progress, not a second line up here.
        let folded: Vec<(String, String)> = board
            .operations
            .iter()
            .filter(|op| {
                states
                    .iter()
                    .any(|state| state.id == op.job && state.activity.is_some())
            })
            .map(|op| (format!("{} · album {}", op.kind, op.job), op.key.clone()))
            .collect();
        let mut shown: Vec<&Task> = active_sorted
            .iter()
            .filter(|task| !(active_in_scans && Some(task.id) == scan_task_id))
            .filter(|task| !folded.iter().any(|(label, _)| *label == task.label))
            .copied()
            .collect();
        let _ = &mut shown;
        let matched = matched_ops(&shown, &operations);
        let mut running_rows: Vec<ActivityTaskRow> = shown
            .iter()
            .map(|task| task_row(task, matched_op_for(task, &operations), &jobs))
            .collect();
        for op in &operations {
            if !matched.contains(op) && !folded.iter().any(|(_, key)| key == op) {
                running_rows.push(ActivityTaskRow {
                    id: 0,
                    label: op_name(op, &jobs).into(),
                    state: "running".into(),
                    detail: "".into(),
                    meta: "".into(),
                    percent: -1,
                    cancel_key: op.clone().into(),
                    folder: "".into(),
                });
            }
        }
        // Written in place: a button that is pointed at or being pressed stays
        // where it is while the counts go up.
        shell.set_activity_running(kept_by(
            shell.get_activity_running(),
            running_rows,
            |row| (row.id, row.cancel_key.clone()),
            |_, _| {},
        ));

        // Scans group rows: what runs and waits, then this session's
        // finished albums.
        {
            let mut session = self.session.borrow_mut();
            for state in &states {
                if matches!(
                    state.status,
                    JobStatus::Running | JobStatus::Paused | JobStatus::Queued
                ) && !state.exporting()
                {
                    session.insert(state.id);
                }
            }
        }
        let session = self.session.borrow().clone();
        let rows = job_rows(app, &jobs, &states, &board, &tasks, &session);
        let in_section = |name: &str| -> Vec<ActivityJobRow> {
            rows.iter()
                .filter(|row| row.section == name)
                .cloned()
                .collect()
        };
        let albums = |shown, rows| kept_by(shown, rows, |row: &ActivityJobRow| row.id, |_, _| {});
        shell.set_activity_now(albums(shell.get_activity_now(), in_section("now")));
        shell.set_activity_queued(albums(shell.get_activity_queued(), in_section("queued")));
        shell.set_activity_recent(albums(shell.get_activity_recent(), in_section("recent")));
        shell.set_activity_jobs(albums(shell.get_activity_jobs(), rows));

        // Finished history, newest first, with failed-write folders.
        let cleared = self.cleared_tasks.get();
        let mut finished: Vec<&Task> = tasks
            .iter()
            .filter(|task| task.state != "running" && task.state != "paused")
            .filter(|task| task.id > cleared)
            .collect();
        finished.sort_by_key(|a| std::cmp::Reverse(a.id));
        shell.set_activity_finished(kept_by(
            shell.get_activity_finished(),
            finished
                .iter()
                .map(|task| finished_row(task, &jobs))
                .collect(),
            |row| row.id,
            |_, _| {},
        ));

        let log = status.get_log();
        shell.set_activity_log_text(
            log.iter()
                .map(|line| line.to_string())
                .collect::<Vec<_>>()
                .join("\n")
                .into(),
        );

        // Setup groups.
        let groups = model_groups(if models.is_empty() {
            None
        } else {
            Some(&models)
        });
        shell.set_activity_models_local(kept(
            shell.get_activity_models_local(),
            model_rows(&groups.local),
        ));
        shell.set_activity_models_vision(kept(
            shell.get_activity_models_vision(),
            model_rows(&groups.vision),
        ));
        shell.set_activity_models_optional(kept(
            shell.get_activity_models_optional(),
            model_rows(&groups.optional),
        ));
        shell.set_activity_local_ready(groups.local.iter().filter(|m| m.ready).count() as i32);
        shell.set_activity_local_total(groups.local.len() as i32);
        shell.set_activity_vision_ready(groups.vision.iter().filter(|m| m.ready).count() as i32);
        shell.set_activity_vision_total(groups.vision.len() as i32);
        shell
            .set_activity_optional_ready(groups.optional.iter().filter(|m| m.ready).count() as i32);
        shell.set_activity_optional_total(groups.optional.len() as i32);
        #[cfg(test)]
        self.publishes.set(self.publishes.get().wrapping_add(1));
        self.published.set(Some(inputs(app, self)));
    }
}

/// A fingerprint of every input `publish` reads. The heartbeat runs four
/// times a second; an unchanged panel must not rebuild and reassign every
/// model (which dirties the sidebar and repaints the window) for nothing.
fn inputs(app: &App, ctl: &Ctl) -> u64 {
    use std::hash::{Hash, Hasher};

    let mut hash = std::collections::hash_map::DefaultHasher::new();
    let status = app.global::<Status>();
    status.get_revision().hash(&mut hash);
    status.get_active_job().hash(&mut hash);
    status.get_has_scan().hash(&mut hash);
    let scan = status.get_scan();
    scan.job.hash(&mut hash);
    scan.errors.hash(&mut hash);
    for at in 0..scan.error_samples.row_count() {
        scan.error_samples
            .row_data(at)
            .unwrap_or_default()
            .as_str()
            .hash(&mut hash);
    }
    for task in status.get_tasks().iter() {
        task.id.hash(&mut hash);
        task.label.as_str().hash(&mut hash);
        task.state.as_str().hash(&mut hash);
        task.done.hash(&mut hash);
        task.total.hash(&mut hash);
    }
    for id in status.get_queue().iter() {
        id.hash(&mut hash);
    }
    for operation in status.get_operations().iter() {
        operation.as_str().hash(&mut hash);
    }
    for line in status.get_log().iter() {
        line.as_str().hash(&mut hash);
    }
    let shell = app.global::<Shell>();
    shell.get_activity_open().hash(&mut hash);
    shell.get_activity_tab().as_str().hash(&mut hash);
    ctl.stopping.get().hash(&mut hash);
    app.global::<crate::AppState>()
        .get_page()
        .as_str()
        .hash(&mut hash);
    app.global::<ScanState>()
        .get_album()
        .as_str()
        .hash(&mut hash);
    for live in [crate::scan_live::get()]
        .into_iter()
        .chain(crate::scan_live::readings())
    {
        live.job_id.hash(&mut hash);
        live.state.hash(&mut hash);
        live.stage.hash(&mut hash);
        live.done.hash(&mut hash);
        live.total.hash(&mut hash);
        live.paused.hash(&mut hash);
        live.finishing.hash(&mut hash);
        live.overall.fraction.to_bits().hash(&mut hash);
        live.overall.eta_s.map(f64::to_bits).hash(&mut hash);
        live.overall.eta_confident.hash(&mut hash);
        if let Some(waiting) = &live.waiting {
            waiting.service.hash(&mut hash);
            waiting.reason.hash(&mut hash);
            waiting.until.to_bits().hash(&mut hash);
        }
        for stage in &live.pipeline.stages {
            stage.id.hash(&mut hash);
            stage.parked.hash(&mut hash);
        }
    }
    ctl.jobs_ver.get().hash(&mut hash);
    for job in crate::job_board::rows() {
        job.id.hash(&mut hash);
        job.label.hash(&mut hash);
        job.status.hash(&mut hash);
        job.total.hash(&mut hash);
        job.done.hash(&mut hash);
        job.created_at.to_bits().hash(&mut hash);
    }
    ctl.models_ver.get().hash(&mut hash);
    hash.finish()
}

thread_local! {
    static ACTIVITY: RefCell<Option<Rc<Ctl>>> = const { RefCell::new(None) };
}

/// Keep the one controller reachable for the async refetch replies.
pub fn register(ctl: &Rc<Ctl>) {
    ACTIVITY.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));
}

fn status_tasks(app: &App) -> Vec<Task> {
    crate::job_board::status_tasks(app)
}

fn page_album(app: &App) -> String {
    match app.global::<crate::AppState>().get_page().as_str() {
        "scan" => app.global::<ScanState>().get_album().to_string(),
        _ => String::new(),
    }
}

fn album_of(jobs: &[Job], id: i32) -> String {
    jobs.iter()
        .find(|job| job.id == id as i64)
        .map(|job| job.label.clone())
        .unwrap_or_default()
}

fn identifying_id(operations: &[String]) -> Option<i64> {
    operations.iter().find_map(|op| {
        op.strip_prefix("Identifying:")
            .and_then(|rest| rest.trim().parse::<i64>().ok())
    })
}

fn clean_op_label(key: &str) -> String {
    key.strip_suffix(|c: char| c.is_ascii_digit())
        .map(|_| {
            let cut = key.rfind(':').filter(|i| {
                *i + 1 < key.len() && key[*i + 1..].chars().all(|c| c.is_ascii_digit())
            });
            match cut {
                Some(i) => key[..i].to_string(),
                None => key.to_string(),
            }
        })
        .unwrap_or_else(|| key.to_string())
}

/// What a piece of work is called, with its album's name for its number.
fn named(label: &str, jobs: &[Job]) -> String {
    let work = engine_text_str(&work_label(label));
    let id = job_id_of_task(Some(&ActivityTask::new(label)));
    match jobs
        .iter()
        .find(|job| Some(job.id) == id && !job.label.is_empty())
    {
        Some(job) => format!("{work} · {}", job.label),
        None => work,
    }
}

fn op_name(key: &str, jobs: &[Job]) -> String {
    let kind = clean_op_label(key);
    match key[kind.len()..].strip_prefix(':') {
        Some(album) => named(&format!("{kind} · album {album}"), jobs),
        None => engine_text_str(&kind),
    }
}

fn is_scan_task(task: &Task, active_job: i32, jobs: &[Job]) -> bool {
    let Some(job) = jobs.iter().find(|job| job.id == active_job as i64) else {
        return false;
    };
    let label = &task.label;
    if ["Scanning", "Culling", "Grouping", "Loading", "Indexing"]
        .iter()
        .any(|word| label.len() >= word.len() && label[..word.len()].eq_ignore_ascii_case(word))
    {
        return true;
    }
    if !job.label.is_empty() && label.contains(&job.label) {
        return true;
    }
    album_id_in(label) == Some(job.id)
}

fn album_id_in(label: &str) -> Option<i64> {
    let lower = label.to_lowercase();
    let at = lower.find("album ")?;
    lower[at + 6..]
        .trim_start_matches(|c: char| !c.is_ascii_digit())
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .ok()
}

fn scan_task<'a>(tasks: &'a [Task], active_job: i32, jobs: &[Job]) -> Option<&'a Task> {
    tasks
        .iter()
        .filter(|task| task.state == "running" || task.state == "paused")
        .find(|task| is_scan_task(task, active_job, jobs))
        .or_else(|| {
            tasks.iter().find(|task| {
                (task.state == "running" || task.state == "paused")
                    && ![
                        "Writing",
                        "Rerunning",
                        "Exporting",
                        "Importing",
                        "Installing",
                        "Filling",
                    ]
                    .iter()
                    .any(|word| task.label.to_lowercase().starts_with(&word.to_lowercase()))
            })
        })
}

fn matched_op_for(task: &Task, operations: &[String]) -> Option<String> {
    let clean = work_label(&task.label).to_lowercase();
    let raw = task.label.to_lowercase();
    operations
        .iter()
        .find(|key| {
            let base = clean_op_label(key).to_lowercase();
            base == clean || raw.starts_with(&base)
        })
        .cloned()
}

fn matched_ops(tasks: &[&Task], operations: &[String]) -> Vec<String> {
    tasks
        .iter()
        .filter_map(|task| matched_op_for(task, operations))
        .collect()
}

fn is_percent_task(task: &Task) -> bool {
    if task.total != 100 {
        return false;
    }
    let lower = task.label.to_lowercase();
    ["install", "download", "updating", "checking"]
        .iter()
        .any(|word| lower.contains(word))
}

fn format_task_progress(task: &Task, use_of: bool) -> String {
    if is_percent_task(task) {
        return format!("{}%", task.done.clamp(0, 100));
    }
    if use_of {
        t(
            "{done} of {total}",
            Some(&[
                ("done", fmt_number(task.done as f64)),
                ("total", fmt_number(task.total as f64)),
            ]),
            None,
        )
    } else {
        format!(
            "{} / {}",
            fmt_number(task.done as f64),
            fmt_number(task.total as f64)
        )
    }
}

fn task_meta(task: &Task) -> String {
    if let Some(error) = &task.error {
        if !error.is_empty() {
            return engine_text_str(error);
        }
    }
    let mut parts: Vec<String> = Vec::new();
    if task.total > 0 {
        parts.push(format_task_progress(task, false));
    } else if !task.detail.is_empty() {
        parts.push(engine_text_str(&task.detail));
    }
    parts.push(time_left(task.eta, true));
    parts.retain(|part| !part.is_empty());
    parts.join(" · ")
}

fn task_row(task: &Task, op: Option<String>, jobs: &[Job]) -> ActivityTaskRow {
    let percent = if task.total > 0 {
        ((task.done.max(0) * 100) / task.total).clamp(0, 100) as i32
    } else {
        -1
    };
    ActivityTaskRow {
        id: task.id as i32,
        label: named(&task.label, jobs).into(),
        state: task.state.clone().into(),
        detail: task.detail.clone().into(),
        meta: task_meta(task).into(),
        percent,
        cancel_key: op.unwrap_or_default().into(),
        folder: "".into(),
    }
}

fn read_failures(job: Option<&Job>, scan_sample: Option<&str>) -> Option<(i64, String)> {
    let job = job?;
    let count = job.errors.unwrap_or(0);
    if count <= 0 {
        return None;
    }
    let sample = job
        .error_samples
        .first()
        .cloned()
        .or_else(|| scan_sample.map(str::to_string))
        .unwrap_or_default();
    Some((count, engine_text_str(&sample)))
}

fn finished_row(task: &Task, jobs: &[Job]) -> ActivityTaskRow {
    let folder = if is_file_write_failure(task) {
        folder_of(Some(&split_write_failure(task.error.as_deref()).path))
    } else {
        String::new()
    };
    let mut meta = match task.error.as_deref().filter(|error| !error.is_empty()) {
        _ if is_file_write(task) => outcome(task).0,
        Some(error) => engine_text_str(error),
        None if !task.detail.is_empty() => engine_text_str(&task.detail),
        None if task.total > 0 => format_task_progress(task, true),
        None => String::new(),
    };
    if task.state == "failed"
        && task.error.as_deref().unwrap_or("").is_empty()
        && task.detail.is_empty()
    {
        let id = job_id_of_task(Some(&ActivityTask::new(&task.label)));
        if let Some((count, sample)) =
            read_failures(jobs.iter().find(|job| Some(job.id) == id), None)
        {
            let mut line = tn(
                "{count} file could not be read",
                "{count} files could not be read",
                count as f64,
                Some(&[("count", fmt_number(count as f64))]),
                None,
            );
            if !sample.is_empty() {
                line.push_str(" · ");
                line.push_str(&sample);
            }
            meta = line;
        }
    }
    ActivityTaskRow {
        id: task.id as i32,
        label: named(&task.label, jobs).into(),
        state: task.state.clone().into(),
        detail: task.detail.clone().into(),
        meta: meta.into(),
        percent: if task.total > 0 {
            ((task.done.max(0) * 100) / task.total).clamp(0, 100) as i32
        } else {
            -1
        },
        cancel_key: "".into(),
        folder: folder.into(),
    }
}

fn step_line(
    app: &App,
    tasks: &[Task],
    health: &HealthStatus,
    label: &str,
    queue: &[i64],
    jobs: &[Job],
) -> String {
    let status = app.global::<Status>();
    let active_job = status.get_active_job();
    let running = tasks
        .iter()
        .any(|task| task.state == "running" || task.state == "paused")
        || active_job >= 0;
    if running {
        // A running scan whose album the list does not have yet.
        if active_job >= 0 {
            let album = Job {
                id: active_job as i64,
                ..Job::default()
            };
            return derive(&album, &crate::job_board::context(app)).chip_text();
        }
        let task = tasks
            .iter()
            .find(|task| task.state == "running" || task.state == "paused");
        let counts = task
            .filter(|task| task.total > 0)
            .map(|task| format_task_progress(task, true))
            .unwrap_or_default();
        return match (health.label.is_empty(), counts.is_empty()) {
            (false, false) if health.label != label => format!("{} · {}", health.label, counts),
            (false, true) if health.label != label => health.label.clone(),
            (_, false) => counts,
            _ => String::new(),
        };
    }
    if !queue.is_empty() {
        return tn(
            "{count} album waiting",
            "{count} albums waiting",
            queue.len() as f64,
            Some(&[("count", queue.len().to_string())]),
            None,
        );
    }
    // A failed run names its unreadable frames, with the engine's sample.
    let failed = tasks
        .iter()
        .find(|task| task.state == "failed" && !is_per_file_failure(task));
    if let Some(failed) = failed {
        let id = job_id_of_task(Some(&ActivityTask::new(&failed.label)));
        let scan = status.get_scan();
        let sample = if status.get_has_scan() && scan.error_samples.row_count() > 0 {
            Some(
                scan.error_samples
                    .row_data(0)
                    .unwrap_or_default()
                    .to_string(),
            )
        } else {
            None
        };
        if let Some((count, sample_text)) = read_failures(
            jobs.iter().find(|job| Some(job.id) == id),
            sample.as_deref(),
        ) {
            let mut line = tn(
                "{count} file could not be read",
                "{count} files could not be read",
                count as f64,
                Some(&[("count", fmt_number(count as f64))]),
                None,
            );
            if !sample_text.is_empty() {
                line.push_str(" · ");
                line.push_str(&sample_text);
            }
            return line;
        }
    }
    String::new()
}

fn parked_rows(jobs: &[Job]) -> Vec<String> {
    let live = crate::scan_live::get();
    if live.state.is_empty() {
        return Vec::new();
    }
    let album = jobs.iter().find(|job| job.id == live.job_id);
    parked_stage_ids(Some(&live.pipeline.stages), album, true)
}

/// The window's thin progress line: the leading album's share, else the first
/// running task's.
pub fn task_progress(states: &[JobState], tasks: &[Task]) -> f32 {
    if let Some(percent) = primary(states).and_then(|lead| lead.percent) {
        return percent as f32;
    }
    tasks
        .iter()
        .find(|task| (task.state == "running" || task.state == "paused") && task.total > 0)
        .map_or(-1.0, |task| task.done as f32 * 100.0 / task.total as f32)
}

/// The popover's albums: what is running now, what waits, then the rest. Each
/// row names its album and carries its state's word and tone, so a running
/// album can never read "Done".
fn job_rows(
    app: &App,
    jobs: &[Job],
    states: &[JobState],
    board: &JobContext,
    tasks: &[Task],
    session: &std::collections::HashSet<i64>,
) -> Vec<ActivityJobRow> {
    let status = app.global::<Status>();
    let created = |id: i64| {
        jobs.iter()
            .find(|job| job.id == id)
            .map_or(0.0, |job| job.created_at)
    };
    let is_now = |state: &JobState| matches!(state.status, JobStatus::Running | JobStatus::Paused);
    let mut now: Vec<&JobState> = states.iter().filter(|state| is_now(state)).collect();
    now.sort_by_key(|state| (!matches!(state.activity, Some(Activity::Scan)), state.id));
    let mut waiting: Vec<&JobState> = states
        .iter()
        .filter(|state| state.status == JobStatus::Queued)
        .collect();
    waiting.sort_by_key(|state| state.queue_position.unwrap_or(i64::MAX));
    let mut recent: Vec<&JobState> = states
        .iter()
        .filter(|state| !is_now(state) && state.status != JobStatus::Queued)
        .filter(|state| session.contains(&state.id))
        .collect();
    recent.sort_by(|a, b| created(b.id).total_cmp(&created(a.id)));
    recent.truncate(RECENT_ALBUMS);

    // How the last write of an album's files went: one that failed is not held
    // against the next.
    let last_write = |album: i64| {
        tasks
            .iter()
            .filter(|task| is_file_write(task) && task.state != "running" && task.state != "paused")
            .filter(|task| job_id_of_task(Some(&ActivityTask::new(&task.label))) == Some(album))
            .max_by_key(|task| task.id)
    };
    let ordered = now
        .into_iter()
        .map(|state| ("now", state))
        .chain(waiting.into_iter().map(|state| ("queued", state)))
        .chain(recent.into_iter().map(|state| ("recent", state)));
    ordered
        .map(|(section, state)| {
            let job = jobs.iter().find(|job| job.id == state.id);
            let running = is_now(state);
            let failed_write =
                last_write(state.id).filter(|task| !running && task.state == "failed");
            let show_failed = failed_write.is_some()
                && matches!(state.status, JobStatus::Done | JobStatus::DoneErrors);
            let (chip_word, tone) = if show_failed {
                (t("Failed", None, None), "bad".to_string())
            } else {
                let word = match state.status {
                    JobStatus::Running => state.activity_word(),
                    JobStatus::Queued => conrod_view::job_state::queued_text(state.queue_position),
                    other => other.label(),
                };
                (word, state.tone().word().to_string())
            };
            let mut meta_parts: Vec<String> = Vec::new();
            if let Some(task) = failed_write.filter(|_| show_failed) {
                meta_parts.push(outcome(task).0);
            }
            let scan_sample = if status.get_has_scan()
                && status.get_scan().job as i64 == state.id
                && status.get_scan().error_samples.row_count() > 0
            {
                Some(
                    status
                        .get_scan()
                        .error_samples
                        .row_data(0)
                        .unwrap_or_default()
                        .to_string(),
                )
            } else {
                None
            };
            if let Some((count, sample)) = read_failures(job, scan_sample.as_deref()) {
                let mut line = tn(
                    "{count} file could not be read",
                    "{count} files could not be read",
                    count as f64,
                    Some(&[("count", fmt_number(count as f64))]),
                    None,
                );
                if !sample.is_empty() {
                    line.push_str(" · ");
                    line.push_str(&sample);
                }
                meta_parts.push(line);
            }
            if running {
                meta_parts.insert(0, state.step_line());
            }
            let cancel_key = match &state.activity {
                Some(Activity::Operation(_)) => board
                    .operations
                    .iter()
                    .find(|op| op.job == state.id)
                    .map(|op| op.key.clone())
                    .unwrap_or_default(),
                _ => String::new(),
            };
            let percent = state
                .percent
                .filter(|_| running || state.status == JobStatus::Stopped)
                .map_or(-1, |percent| percent as i32);
            ActivityJobRow {
                id: state.id as i32,
                label: state.label.clone().into(),
                chip: chip_word.into(),
                state: state.word().into(),
                tone: tone.into(),
                percent,
                meta: meta_parts.join(" · ").into(),
                active: matches!(state.activity, Some(Activity::Scan)) && running,
                queued: state.status == JobStatus::Queued,
                reads: state.reads(),
                section: section.into(),
                cancel_key: cancel_key.into(),
            }
        })
        .collect()
}

const HEALTH_NAMES: &[(&str, &str)] = &[
    ("in_process", "Local (this PC)"),
    ("opencode-go", "OpenCode (pay-as-you-go credits)"),
    ("opencode", "OpenCode (pay-as-you-go credits)"),
    ("openrouter", "OpenRouter"),
    ("ollama", "Ollama"),
    ("gemini", "Gemini"),
    ("anthropic", "Anthropic"),
    ("openai", "OpenAI"),
];

fn model_rows(models: &[ModelInfo]) -> Vec<ActivityModelRow> {
    models
        .iter()
        .map(|model| {
            let name = HEALTH_NAMES
                .iter()
                .find(|(id, _)| *id == model.name)
                .map(|(_, friendly)| t(friendly, None, None))
                .unwrap_or_else(|| model.name.clone());
            let word = model_word(model);
            let state = if word == "Optional" {
                t("Not downloaded", None, None)
            } else {
                word
            };
            ActivityModelRow {
                name: name.into(),
                state: state.into(),
                ready: model.ready,
                tip: model.detail.clone().unwrap_or_default().into(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use slint::{ModelRc, VecModel};

    fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
        ModelRc::new(VecModel::from(items))
    }

    #[test]
    fn the_panel_is_filled_from_status_with_real_controls() {
        let app = window();
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 920.0));
        let shell0 = app.global::<Shell>();
        shell0.set_side_live(true);
        shell0.set_side_hidden(false);
        let exec_cell: Rc<RefCell<Option<Exec>>> = Rc::new(RefCell::new(None));
        let ctl = install(&app, exec_cell);
        register(&ctl);
        let status = app.global::<Status>();
        status.set_active_job(7);
        status.set_tasks(model(vec![
            crate::Task {
                id: 3,
                label: "Scanning Bathurst".into(),
                detail: "DSC_1.CR3".into(),
                state: "running".into(),
                done: 40,
                total: 100,
                elapsed: 0.0,
                eta: 60.0,
                error: "".into(),
            },
            crate::Task {
                id: 2,
                label: "Writing metadata · album 7".into(),
                detail: "".into(),
                state: "failed".into(),
                done: 0,
                total: 0,
                elapsed: 0.0,
                eta: -1.0,
                error: "/photos/DSC_9.CR3: Permission denied".into(),
            },
        ]));
        status.set_operations(model(vec!["Identifying:7".into()]));
        ctl.publish(&app);
        let shell = app.global::<Shell>();
        assert_eq!(shell.get_activity_open_job_id(), 7);
        assert_eq!(
            shell.get_activity_running().row_count(),
            2,
            "scan task plus unmatched operation"
        );
        let cancel = shell
            .get_activity_running()
            .iter()
            .find(|row| row.cancel_key == "Identifying:7")
            .expect("the operation carries its cancel key");
        assert_eq!(cancel.label, "Identifying");
        let finished = shell.get_activity_finished().row_data(0).unwrap();
        assert_eq!(finished.folder, "/photos");
        assert_eq!(
            finished.meta,
            "0 files written, one could not be: Permission denied"
        );
        assert!(
            shell.get_activity_label().contains("Scanning") || shell.get_activity_tone() == "busy"
        );
        // Opening the panel draws its controls by name, the scan's own even
        // before its album's row is read.
        shell.set_activity_open(true);
        settle(&app);
        for label in [
            "Activity",
            "Checking models…",
            "Pause",
            "Stop",
            "Cancel",
            "Show the file",
        ] {
            assert!(
                i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, label)
                    .count()
                    > 0,
                "no control named {label}"
            );
        }
    }

    #[test]
    fn a_run_that_waits_says_so_on_its_row_in_place_of_the_time_left() {
        let app = window();
        app.window()
            .set_size(slint::LogicalSize::new(1040.0, 720.0));
        let exec_cell: Rc<RefCell<Option<Exec>>> = Rc::new(RefCell::new(None));
        let ctl = install(&app, exec_cell);
        register(&ctl);
        let run = |waiting| conrod_view::types::ScanProgress {
            job_id: 3,
            state: "running".into(),
            stage: "identify:vision".into(),
            done: 35,
            total: 63,
            overall: conrod_view::types::ScanOverall {
                fraction: 0.5,
                eta_s: Some(360.0),
                eta_confident: false,
                ..Default::default()
            },
            waiting,
            ..Default::default()
        };
        crate::job_board::set_rows(vec![crate::job_board::tests::album(
            3,
            "Wakefield",
            "scanning",
            60,
            0,
        )]);
        app.global::<Status>().set_active_job(3);
        let meta = |ctl: &Ctl| {
            ctl.refresh(&app);
            let row = app.global::<Shell>().get_activity_now().row_data(0);
            row.expect("the album's row").meta.to_string()
        };

        crate::scan_live::set(run(None));
        assert_eq!(
            meta(&ctl),
            "Naming subjects · 35 of 63 · roughly 6 min left"
        );
        crate::scan_live::set(run(Some(conrod_view::types::ScanWaiting {
            service: "OpenCode".into(),
            reason: "slow_down".into(),
            until: 1_760_000_000.0,
        })));
        assert_eq!(
            meta(&ctl),
            "Naming subjects · 35 of 63 · Waiting for OpenCode: it asked Conrod to slow down. Trying again at 08:54."
        );
        crate::scan_live::set(run(None));
        assert_eq!(
            meta(&ctl),
            "Naming subjects · 35 of 63 · roughly 6 min left"
        );
    }

    fn settle(app: &App) {
        use slint::platform::WindowEvent;
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(0.0, 0.0),
        });
    }

    /// L83: `refresh` used to rebuild and reassign every model on every
    /// 250 ms heartbeat, even when no engine data had moved, dirtying the
    /// sidebar and its repaint for nothing. Only a real input change may
    /// publish.
    #[test]
    fn an_unchanged_heartbeat_republishes_nothing() {
        let app = window();
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 920.0));
        let shell0 = app.global::<Shell>();
        shell0.set_side_live(true);
        shell0.set_side_hidden(false);
        let exec_cell: Rc<RefCell<Option<Exec>>> = Rc::new(RefCell::new(None));
        let ctl = install(&app, exec_cell);
        register(&ctl);

        ctl.refresh(&app);
        assert_eq!(
            ctl.publishes.get(),
            1,
            "the first heartbeat fills the panel"
        );
        for _ in 0..20 {
            ctl.refresh(&app);
        }
        assert_eq!(
            ctl.publishes.get(),
            1,
            "an unchanged heartbeat rebuilds nothing"
        );

        let status = app.global::<Status>();
        status.set_revision(status.get_revision() + 1);
        ctl.refresh(&app);
        assert_eq!(ctl.publishes.get(), 2, "a status revision republishes");

        crate::scan_live::set(conrod_view::types::ScanProgress {
            job_id: 9,
            state: "running".into(),
            ..Default::default()
        });
        ctl.refresh(&app);
        assert_eq!(ctl.publishes.get(), 3, "a live scan step republishes");
    }

    #[test]
    fn percent_tasks_format_as_percentage_instead_of_count() {
        let install = Task {
            id: 1,
            label: "Installing decision model".into(),
            detail: String::new(),
            state: "running".into(),
            done: 8,
            total: 100,
            elapsed: None,
            eta: None,
            error: None,
            parked: None,
            stage_parked: None,
        };
        assert_eq!(task_meta(&install), "8%");
        assert_eq!(format_task_progress(&install, true), "8%");

        let scan = Task {
            id: 2,
            label: "Scanning Bathurst".into(),
            detail: String::new(),
            state: "running".into(),
            done: 8,
            total: 100,
            elapsed: None,
            eta: None,
            error: None,
            parked: None,
            stage_parked: None,
        };
        assert_eq!(task_meta(&scan), "8 / 100");
        assert_eq!(format_task_progress(&scan, true), "8 of 100");
    }
}
