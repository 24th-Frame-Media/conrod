//! The Scan page (`--page scan`), split lane L47a.
//!
//! It draws the notice cards a non-running album gets (queued, stopped, done,
//! failed), the idle empty state before any run exists, and, while a run is
//! live, the Studio header (L80), the vertical stage list, the holds, the
//! queue, the failed stages and the summary, with the worker lanes (L47c) in
//! the centre column and their rail at the right. The flowchart (L47b) is the
//! Details fold at the bottom.
//!
//! Every decision comes from the ported conrod-view modules: `scan_view` picks
//! the notice, `ingest_phase` names the phase, `overall_count`/`estimate_eta`
//! produce the header's count and time left, and `progress_words`/`stage_state`
//! own the wording. The Slint tree only lays the strings out.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use conrod_view::engine_text::engine_text_str;
use conrod_view::import_sheet::write_promise_for;
use conrod_view::ingest::{ingest_phase, IngestMode};
use conrod_view::progress_words::{
    drive_note, hero_sentence, left_words, status_word, step_name, StepMode,
};
use conrod_view::run_snapshot::failed_stages;
use conrod_view::scan::{
    estimate_eta, eta_label, eta_stable, overall_count, percent, push_eta_sample, stage_status,
    summary_line, EtaPoint,
};
use conrod_view::scan_error::scan_failure_for;
use conrod_view::job_state::{resume_stage_label, Activity, JobState, JobStatus};
use conrod_view::scan_status::{scan_view, Hydrate, ScanView};
use conrod_view::stage_state::{parked_stage_ids, skipped_chip, stage_name};
use conrod_view::subjects::VEHICLES;
use conrod_view::types::{
    Job, PipelineStage, ScanFound, ScanOverall, ScanPipeline, ScanProgress, ScanStatus, Status,
    Task,
};

use crate::bridge::exec::Exec;
use crate::{
    App, AppState, ScanFailedRow, ScanFlowState, ScanFoundRow, ScanHoldRow, ScanLive, ScanQueueRow,
    ScanState, ScanStepRow, Shell,
};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

thread_local! {
    static FOLLOW_TIMERS: RefCell<Vec<slint::Timer>> = const { RefCell::new(Vec::new()) };
    static ACTIVE_JOB_ID: Cell<i64> = const { Cell::new(-1) };
    /// The engine, for the `scan_status` reads an album that is not the live
    /// one is drawn from.
    static EXEC: RefCell<Option<Rc<RefCell<Option<Exec>>>>> = const { RefCell::new(None) };
    /// What `scan_status` last said per album, with the state signature it
    /// was asked under, so a changed album is asked again and a still one
    /// is not.
    static HYDRATED: RefCell<HashMap<i64, (u64, ScanStatus)>> = RefCell::new(HashMap::new());
    /// Albums whose `scan_status` is out on a worker, with its signature.
    static ASKING: RefCell<HashMap<i64, u64>> = RefCell::new(HashMap::new());
    /// Bumped when a reply lands, so the page redraws from it.
    static HYDRATE_REV: Cell<u64> = const { Cell::new(0) };
}

/// Fill the page's model and wire its controls. `state` is `--state`: a notice
/// name (`queued`, `stopped`, `done`, `error`), the running fixture (`running`),
/// the idle page (`idle`), or the fixture with the holds/queue/failure blocks
/// (`holds`). `demo` is a `--mock` run (no `--state`) or any explicit `--state`
/// snapshot: only a demo may draw the fixture. A real run (no `--mock`, no
/// `--state`) starts on the idle page and then follows the engine's `ScanLive`.
pub fn install(app: &App, state: Option<&str>, exec: Rc<RefCell<Option<Exec>>>, demo: bool) {
    wire(app, exec);
    if demo {
        match state.unwrap_or("running") {
            "idle" => show_idle(app),
            "queued" => show_queued(app),
            "stopped" => show_stopped_notice(
                app,
                4,
                crate::bridge::mock::FIXTURE_ALBUM_SUMMER,
                119,
                340,
                35,
                222,
                false,
            ),
            "done" => show_done(app),
            "error" => show_error(app),
            "holds" => show_running(app, true),
            _ => show_running(app, false),
        }
    } else {
        show_idle(app);
    }
    if state.is_none() {
        follow_live(app, !demo);
    }
}

/// The idle engine's page: no run at all, so the page is the idle empty state
/// — a title, one sentence and the way back to the Library. No album, no
/// counts, no stages, no worker lanes. The follow loop fills a live page only
/// from a real `ScanLive`.
fn show_idle(app: &App) {
    ACTIVE_JOB_ID.with(|cell| cell.set(-1));
    let scan = app.global::<ScanState>();
    scan.set_mode("idle".into());
    clear_notice(&scan);
    clear_live(&scan);
    clear_idle(&scan);
    scan.set_live(false);
    scan.set_album("".into());
    scan.set_done_count(0);
    scan.set_total_count(0);
}

fn clear_idle(scan: &ScanState) {
    scan.set_idle_title(translate("No scan is running").into());
    scan.set_idle_note(
        conrod_view::i18n::t(
            "Start one from an album with {action}, or open a finished album to review what it measured.",
            Some(&[("action", translate("Scan"))]),
            None,
        )
        .into(),
    );
    scan.set_idle_action(translate("Back to Library").into());
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn photos(count: i64) -> String {
    let n = count.max(0);
    conrod_view::i18n::tn(
        "1 photo",
        "{n} photos",
        n as f64,
        Some(&[("n", conrod_view::i18n::fmt_number(n as f64))]),
        None,
    )
}

fn count_text(n: i64) -> String {
    conrod_view::i18n::fmt_number(n.max(0) as f64)
}

fn translate(text: &str) -> String {
    conrod_view::i18n::t(text, None, None)
}

/// The `scan_status` read for one album, fed through the ported `scan_view` so
/// the notice's state and queue position are the real decision, not a guess.
fn notice_view(
    job: &Job,
    state: &str,
    queue_position: Option<i64>,
    errors: i64,
    error_samples: Vec<String>,
) -> ScanView {
    let hydrate = Hydrate {
        status: Some(ScanStatus {
            state: state.into(),
            queue_position,
            errors,
            error_samples,
            ..Default::default()
        }),
        at: 1.0,
        job_id: Some(job.id),
    };
    scan_view(Some(job), None, Some(&hydrate), None)
}

fn clear_notice(scan: &ScanState) {
    scan.set_notice_tone("queued".into());
    scan.set_notice_title("".into());
    scan.set_notice_note("".into());
    scan.set_notice_job(0);
    scan.set_notice_remove(false);
    scan.set_notice_resume(false);
    scan.set_notice_resume_label(translate("Resume scan").into());
    scan.set_notice_review(false);
    scan.set_notice_review_label(translate("Review").into());
    scan.set_notice_retry(false);
    scan.set_notice_library(false);
    scan.set_notice_progress(false);
    scan.set_notice_meta("".into());
    scan.set_notice_cancel_key("".into());
    scan.set_last_action("".into());
}

fn clear_live(scan: &ScanState) {
    scan.set_eyebrow(translate("Import").into());
    scan.set_sentence("".into());
    scan.set_current_stage("".into());
    scan.set_sub_line("".into());
    scan.set_eta_line("".into());
    scan.set_rate_line("".into());
    scan.set_has_rate(false);
    scan.set_review_note("".into());
    scan.set_vision_note("".into());
    scan.set_shared_note("".into());
    scan.set_drive_note("".into());
    scan.set_state_word("".into());
    scan.set_state_tone("running".into());
    scan.set_paused(false);
    scan.set_stopping(false);
    scan.set_live(true);
    scan.set_fraction(0.0);
    scan.set_percent(0);
    scan.set_starting(false);
    scan.set_found(model(Vec::new()));
    scan.set_steps(model(Vec::new()));
    scan.set_holds(model(Vec::new()));
    scan.set_queue(model(Vec::new()));
    scan.set_queue_line("".into());
    scan.set_has_queue(false);
    scan.set_failed(model(Vec::new()));
    scan.set_failed_note("".into());
    scan.set_has_failed(false);
    scan.set_has_summary(false);
    scan.set_summary_tone("done".into());
    scan.set_summary_title("".into());
    scan.set_summary_note("".into());
    scan.set_inspector_wide(true);
    scan.set_inspected_open(false);
    scan.set_inspected_file("".into());
    scan.set_inspected_verdict("".into());
    scan.set_inspected_verdict_tone("".into());
    scan.set_inspected_score("".into());
    scan.set_inspected_timing("".into());
    scan.set_inspected_has_image(false);
    scan.set_inspected_image(slint::Image::default());
    scan.set_inspected_facts(model(Vec::new()));
}

fn show_queued_notice(app: &App, job: &Job, queue_position: Option<i64>) {
    let view = notice_view(job, "queued", queue_position, 0, Vec::new());
    let scan = app.global::<ScanState>();
    scan.set_mode("notice".into());
    clear_notice(&scan);
    scan.set_notice_tone("queued".into());
    scan.set_notice_job(job.id as i32);
    scan.set_notice_title(
        conrod_view::i18n::t(
            "{album} is waiting its turn",
            Some(&[("album", job.label.clone())]),
            None,
        )
        .into(),
    );
    let note = match view.queue_position {
        Some(place) => conrod_view::i18n::t(
            "Place {n} in line. It starts as soon as the current scan finishes.",
            Some(&[("n", place.to_string())]),
            None,
        ),
        None => translate("It starts as soon as the current scan finishes."),
    };
    scan.set_notice_note(note.into());
    scan.set_notice_remove(true);
    scan.set_notice_library(true);
    scan.set_album(job.label.clone().into());
    scan.set_done_count(job.done as i32);
    scan.set_total_count(job.total as i32);
    scan.set_percent(percent(job.done as f64, job.total as f64) as i32);
}

fn show_queued(app: &App) {
    let job = Job {
        id: 4,
        label: crate::bridge::mock::FIXTURE_ALBUM_SUMMER.into(),
        status: "queued".into(),
        total: 340,
        done: 0,
        ..Default::default()
    };
    show_queued_notice(app, &job, Some(2));
}

#[allow(clippy::too_many_arguments)]
fn show_stopped_notice(
    app: &App,
    job_id: i64,
    album: &str,
    done: i64,
    total: i64,
    percent: i64,
    left: i64,
    indexed: bool,
) {
    let job = Job {
        id: job_id,
        label: album.into(),
        status: if indexed {
            "indexed".into()
        } else {
            "stopped".into()
        },
        total: total.max(0),
        done: done.max(0),
        ..Default::default()
    };
    let scan = app.global::<ScanState>();
    scan.set_mode("notice".into());
    clear_notice(&scan);
    scan.set_notice_tone("stopped".into());
    scan.set_notice_job(job.id as i32);
    let title = if indexed {
        conrod_view::i18n::t(
            "{album} is indexed",
            Some(&[("album", job.label.clone())]),
            None,
        )
    } else {
        conrod_view::i18n::t(
            "{album} stopped at {percent}%",
            Some(&[
                ("album", job.label.clone()),
                ("percent", percent.to_string()),
            ]),
            None,
        )
    };
    let note = if indexed {
        translate("Anything already measured is kept. Resume to suggest culls for this album.")
    } else {
        conrod_view::i18n::t(
            "{photos} left to read. Anything already measured is kept; a resume starts where it stopped.",
            Some(&[("photos", photos(left))]),
            None,
        )
    };
    scan.set_notice_title(title.into());
    scan.set_notice_note(note.into());
    scan.set_notice_resume(true);
    scan.set_notice_review(true);
    scan.set_notice_review_label(translate("Review what is ready").into());
    scan.set_notice_library(true);
    scan.set_album(job.label.into());
    scan.set_done_count(job.done as i32);
    scan.set_total_count(job.total as i32);
    scan.set_percent(percent as i32);
}

fn show_done_notice(app: &App, job: &Job) {
    let view = notice_view(job, "done", None, 0, Vec::new());
    let scan = app.global::<ScanState>();
    scan.set_mode("notice".into());
    clear_notice(&scan);
    let errors = job.errors.unwrap_or(0);
    scan.set_notice_tone("done".into());
    scan.set_notice_job(job.id as i32);
    scan.set_notice_title(
        conrod_view::i18n::t(
            "{album} · {photos} read",
            Some(&[("album", job.label.clone()), ("photos", photos(job.total))]),
            None,
        )
        .into(),
    );
    if errors > 0 {
        scan.set_notice_note(
            conrod_view::i18n::t(
                "{n} could not be read. The rest are ready to review; try the failed photos again.",
                Some(&[("n", count_text(errors))]),
                None,
            )
            .into(),
        );
        scan.set_notice_retry(true);
    } else {
        scan.set_notice_note(write_promise_for(Some(job), None).into());
    }
    scan.set_notice_review(true);
    scan.set_notice_library(true);
    scan.set_album(job.label.clone().into());
    scan.set_done_count(job.done as i32);
    scan.set_total_count(job.total as i32);
    scan.set_percent(if view.terminal { 100 } else { 0 });
}

fn show_done(app: &App) {
    let job = Job {
        id: 1,
        label: crate::bridge::mock::FIXTURE_ALBUM_CHALLENGE.into(),
        status: "done".into(),
        total: 1284,
        done: 1284,
        ..Default::default()
    };
    show_done_notice(app, &job);
}

fn show_error_notice(app: &App, job: &Job, status: Option<&Status>) {
    let failure = scan_failure_for(Some(job), None, status, None);
    let scan = app.global::<ScanState>();
    scan.set_mode("notice".into());
    clear_notice(&scan);
    scan.set_notice_tone("error".into());
    scan.set_notice_job(job.id as i32);
    if let Some(failure) = failure {
        let title = if failure.label.is_empty() {
            failure.title.clone()
        } else {
            format!("{} · {}", failure.title, failure.label)
        };
        scan.set_notice_title(title.into());
        scan.set_notice_note(failure.message.into());
    } else {
        scan.set_notice_title(translate("The scan did not finish").into());
    }
    scan.set_notice_retry(true);
    scan.set_notice_resume(true);
    scan.set_notice_resume_label(translate("Resume").into());
    scan.set_notice_library(true);
    scan.set_album(job.label.clone().into());
    scan.set_done_count(job.done as i32);
    scan.set_total_count(job.total as i32);
    scan.set_percent(percent(job.done as f64, job.total as f64) as i32);
}

fn show_error(app: &App) {
    let job = Job {
        id: 3,
        label: crate::bridge::mock::FIXTURE_ALBUM_HILLCLIMB.into(),
        root: format!("D:\\Photos\\{}", crate::bridge::mock::FIXTURE_ALBUM_HILLCLIMB).into(),
        status: "error".into(),
        total: 120,
        done: 62,
        error_samples: vec!["There is not enough space on the disk. (os error 112)".into()],
        ..Default::default()
    };
    let status = Status {
        tasks: vec![Task {
            id: 9,
            state: "failed".into(),
            error: Some("There is not enough space on the disk. (os error 112)".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    show_error_notice(app, &job, Some(&status));
}

/// "‹Album› is scanning · Open" when some album other than the shown one is
/// the one running; nothing otherwise.
fn set_banner(app: &App, states: &[JobState], shown: i64) {
    let scan = app.global::<ScanState>();
    let other = conrod_view::job_state::primary(states).filter(|lead| lead.id != shown);
    match other {
        Some(lead) => {
            let text = match &lead.activity {
                Some(Activity::Operation(kind)) => conrod_view::i18n::t(
                    "{album} · {activity}",
                    Some(&[("album", lead.label.clone()), ("activity", kind.clone())]),
                    None,
                ),
                _ => conrod_view::i18n::t(
                    "{album} is scanning",
                    Some(&[("album", lead.label.clone())]),
                    None,
                ),
            };
            if scan.get_banner_text() != text.as_str() {
                scan.set_banner_text(text.into());
            }
            scan.set_banner_job(lead.id as i32);
        }
        None => {
            if !scan.get_banner_text().is_empty() {
                scan.set_banner_text("".into());
            }
            scan.set_banner_job(-1);
        }
    }
}

/// What `scan_status` is asked under: anything on the state that should make
/// the answer worth asking for again.
fn state_signature(state: &JobState) -> u64 {
    let mut hasher = DefaultHasher::new();
    state.id.hash(&mut hasher);
    state.word().hash(&mut hasher);
    state.done.hash(&mut hasher);
    state.total.hash(&mut hasher);
    state.queue_position.hash(&mut hasher);
    state.errors.hash(&mut hasher);
    hasher.finish()
}

/// Ask the engine what this album's scan is doing, off the window's thread.
fn request_status(app: &App, id: i64, signature: u64) {
    if ASKING.with(|asking| asking.borrow().get(&id) == Some(&signature)) {
        return;
    }
    let Some(exec) = EXEC.with(|slot| slot.borrow().clone()) else {
        return;
    };
    let borrowed = exec.borrow();
    let Some(exec) = borrowed.as_ref() else {
        return;
    };
    ASKING.with(|asking| asking.borrow_mut().insert(id, signature));
    exec.call(app, "scan_status", json!({ "jobId": id }), move |_, reply| {
        ASKING.with(|asking| asking.borrow_mut().remove(&id));
        let Ok(value) = reply else { return };
        if let Ok(status) = serde_json::from_value::<ScanStatus>(value) {
            HYDRATED.with(|cache| cache.borrow_mut().insert(id, (signature, status)));
            HYDRATE_REV.with(|rev| rev.set(rev.get().wrapping_add(1)));
        }
    });
}

/// Draw the shown album from its own state: the progress of a re-measure, the
/// moment before a run's first snapshot, or the notice for a queued, stopped,
/// finished or failed album with the engine's own numbers. Returns whether it
/// drew (it does nothing while the page already shows exactly this).
fn show_album(app: &App, state: &JobState, fingerprint: &Cell<u64>) -> bool {
    let signature = state_signature(state);
    let wants_status = !matches!(state.status, JobStatus::Running | JobStatus::Paused);
    if wants_status {
        request_status(app, state.id, signature);
    }
    let answered = HYDRATED.with(|cache| {
        cache
            .borrow()
            .get(&state.id)
            .filter(|(asked, _)| *asked == signature)
            .map(|(_, status)| status.clone())
    });
    let scan = app.global::<ScanState>();
    let mut hasher = DefaultHasher::new();
    "album".hash(&mut hasher);
    signature.hash(&mut hasher);
    state.label.hash(&mut hasher);
    state.percent.hash(&mut hasher);
    state.eta.hash(&mut hasher);
    state.stage.hash(&mut hasher);
    scan.get_mode().hash(&mut hasher);
    answered.is_some().hash(&mut hasher);
    HYDRATE_REV.with(|rev| rev.get().hash(&mut hasher));
    let hash = hasher.finish();
    if fingerprint.get() == hash {
        return true;
    }
    fingerprint.set(hash);

    let mut job = crate::job_board::job_of(state.id).unwrap_or_else(|| Job {
        id: state.id,
        label: state.label.clone(),
        total: state.photos,
        done: state.done,
        ..Default::default()
    });
    job.done = if matches!(state.status, JobStatus::Done | JobStatus::DoneErrors | JobStatus::Indexed) {
        job.total
    } else {
        job.done
    };
    if let Some(status) = &answered {
        if status.errors > 0 {
            job.errors = Some(status.errors);
            job.error_samples = status.error_samples.clone();
        }
    }
    match (state.status, &state.activity) {
        (JobStatus::Running | JobStatus::Paused, Some(Activity::Operation(_))) => {
            show_operation_notice(app, state);
        }
        (JobStatus::Running | JobStatus::Paused, _) => show_starting(app, state),
        (JobStatus::Queued, _) => {
            let place = answered
                .as_ref()
                .and_then(|status| status.queue_position)
                .or(state.queue_position);
            show_queued_notice(app, &job, place);
        }
        (JobStatus::Done | JobStatus::DoneErrors, _) => show_done_notice(app, &job),
        (JobStatus::Indexed, _) => {
            show_stopped_notice(app, job.id, &job.label, job.total, job.total, 100, 0, true);
        }
        (JobStatus::Stopped, _) => {
            let resume = answered
                .as_ref()
                .and_then(|status| status.resume_stage.as_deref())
                .map(resume_stage_label)
                .unwrap_or_default();
            show_stopped_notice(
                app,
                job.id,
                &job.label,
                state.done,
                state.total,
                state.percent,
                (state.total - state.done).max(0),
                false,
            );
            if !resume.is_empty() {
                let note = scan.get_notice_note();
                scan.set_notice_note(
                    format!(
                        "{note} {}",
                        conrod_view::i18n::t(
                            "It picks up at {stage}.",
                            Some(&[("stage", resume)]),
                            None,
                        )
                    )
                    .into(),
                );
            }
        }
        (JobStatus::Error, _) => {
            let tasks = crate::job_board::status_tasks(app);
            let status = Status {
                tasks,
                ..Default::default()
            };
            show_error_notice(app, &job, Some(&status));
        }
        (JobStatus::Idle, _) => show_idle(app),
    }
    true
}

/// A re-measure (rescan, re-score) is this album's run: its share, its counts
/// and time left, and the way to cancel it. No worker rail, no other album's.
fn show_operation_notice(app: &App, state: &JobState) {
    let scan = app.global::<ScanState>();
    scan.set_mode("notice".into());
    clear_notice(&scan);
    let activity = state.activity_word();
    scan.set_notice_tone("running".into());
    scan.set_notice_job(state.id as i32);
    scan.set_notice_title(
        conrod_view::i18n::t(
            "{activity} {album}",
            Some(&[("activity", activity), ("album", state.label.clone())]),
            None,
        )
        .into(),
    );
    scan.set_notice_note(
        translate("Review opens when it is done. Anything already measured stays until then.")
            .into(),
    );
    scan.set_notice_progress(true);
    let meta = [state.progress_text(), state.eta.clone()]
        .into_iter()
        .filter(|part| !part.is_empty() && part != "—")
        .collect::<Vec<_>>()
        .join(" · ");
    scan.set_notice_meta(meta.into());
    let key = app
        .global::<crate::Status>()
        .get_operations()
        .iter()
        .map(|key| key.to_string())
        .find(|key| {
            key.rsplit_once(':')
                .is_some_and(|(_, job)| job.trim() == state.id.to_string())
        })
        .unwrap_or_default();
    scan.set_notice_cancel_key(key.into());
    scan.set_notice_library(true);
    scan.set_album(state.label.clone().into());
    scan.set_done_count(state.done as i32);
    scan.set_total_count(state.total as i32);
    scan.set_percent(state.percent as i32);
    scan.set_fraction(state.percent as f32 / 100.0);
}

/// The moment after a start, before the run's first snapshot arrives: the
/// album's own page already, with a spinner where the share will be.
fn show_starting(app: &App, state: &JobState) {
    let scan = app.global::<ScanState>();
    scan.set_mode("live".into());
    clear_notice(&scan);
    clear_live(&scan);
    scan.set_album(state.label.clone().into());
    scan.set_current_stage(state.label.clone().into());
    scan.set_state_word(status_word("starting", false).into());
    scan.set_state_tone("starting".into());
    scan.set_starting(true);
    scan.set_live(true);
    scan.set_review_note(
        translate("Review opens when the scan finishes. Your other albums are in the Library.")
            .into(),
    );
    scan.set_done_count(state.done as i32);
    scan.set_total_count(state.total as i32);
    scan.set_percent(0);
}

/// The fixed eight-step scan pipeline, in display order. The rail always
/// shows these 8 rows even when the engine omits a stage from a snapshot.
pub(crate) const SCAN_STEPS: [(&str, &str); 8] = [
    ("read", "Read Photos"),
    ("detect", "Detect Subjects"),
    ("sharpness", "Checking Sharpness"),
    ("identify:ocr", "Reading Numbers (OCR)"),
    ("identify:decision", "Spotting Moments"),
    ("identify:vision", "Naming Subjects (Vision)"),
    ("group", "Grouping Bursts"),
    ("pick", "Picking Keepers"),
];

/// The photographer-facing label of one fixed pipeline step.
pub(crate) fn scan_step_label(id: &str) -> &'static str {
    SCAN_STEPS
        .iter()
        .find(|(step, _)| *step == id)
        .map(|(_, label)| *label)
        .unwrap_or("")
}

fn stage(
    id: &str,
    label: &str,
    done: i64,
    total: i64,
    workers: i64,
    busy: i64,
    status: &str,
    parked: bool,
    failed_reason: Option<&str>,
) -> PipelineStage {
    PipelineStage {
        id: id.into(),
        label: label.into(),
        workers_total: workers,
        workers_busy: busy,
        done,
        total,
        status: Some(status.into()),
        parked: parked.then_some(true),
        failed: failed_reason.map(|_| true),
        reason: failed_reason.map(str::to_string),
        ..Default::default()
    }
}

/// A running snapshot shaped like the mock engine's: the cull stages in
/// flight, the identify stages queued behind them, then group and pick.
pub(crate) fn running_progress(with_more: bool) -> ScanProgress {
    let failed = with_more.then_some("The sharpness model could not be loaded.");
    let stages = vec![
        stage("read", "Read", 120, 120, 6, 0, "done", false, None),
        stage("detect", "Detect", 104, 120, 2, 2, "running", false, None),
        stage(
            "sharpness",
            "Sharpness",
            88,
            120,
            6,
            4,
            "running",
            false,
            failed,
        ),
        stage(
            "identify:ocr",
            "OCR",
            12,
            61,
            3,
            2,
            "running",
            with_more,
            None,
        ),
        stage(
            "identify:decision",
            "Decision",
            0,
            18,
            1,
            0,
            "pending",
            false,
            None,
        ),
        stage(
            "identify:vision",
            "Vision",
            0,
            61,
            3,
            0,
            "pending",
            false,
            None,
        ),
        stage("group", "Group", 0, 18, 0, 0, "pending", false, None),
        stage("pick", "Pick", 0, 18, 0, 0, "pending", false, None),
    ];
    let mut stages = stages;
    for stage in &mut stages {
        stage.model = crate::bridge::mock::mock_stage_model(&stage.id).to_string();
    }
    ScanProgress {
        job_id: 3,
        state: "running".into(),
        stage: "detect".into(),
        stage_index: 1,
        stage_count: 8,
        done: 62,
        total: 120,
        rate_per_s: 9.0,
        eta_s: Some(80.0),
        recent: Vec::new(),
        found: ScanFound {
            subjects: 61,
            soft: 4,
            numbers: 12,
            plates: 10,
            bursts: 18,
            keepers: 23,
        },
        pipeline: ScanPipeline {
            stages,
            workers: Vec::new(),
        },
        overall: ScanOverall {
            done: 480.0,
            total: 1200.0,
            fraction: 0.4,
            rate_per_s: 9.0,
            eta_s: Some(80.0),
            eta_confident: true,
        },
        drive: None,
    }
}

fn running_job() -> Job {
    Job {
        id: 3,
        label: crate::bridge::mock::FIXTURE_ALBUM_HILLCLIMB.into(),
        status: "scanning".into(),
        total: 120,
        done: 62,
        ..Default::default()
    }
}

/// The ETA history a fresh scan has by the time it has read 15 %: steady
/// samples on the current stage, enough for `estimate_eta` to answer.
fn sample_history() -> Vec<EtaPoint> {
    let mut history = Vec::new();
    for step in 0..=10 {
        let now = step as f64 * 2_000.0;
        let done = 300.0 + step as f64 * 18.0;
        history = push_eta_sample(Some(&history), now, Some(90.0), done, 1200.0, "detect");
    }
    history
}

fn show_running(app: &App, with_more: bool) {
    let progress = running_progress(with_more);
    let job = running_job();
    let history = sample_history();
    let scan = app.global::<ScanState>();
    scan.set_mode("live".into());
    clear_notice(&scan);
    clear_live(&scan);
    apply_progress(
        app,
        &progress,
        false,
        with_more,
        Some(&job),
        Some(&history),
        20_000.0,
        0.0,
    );
}

/// The fixed step's state, from the engine's stage status.
fn fixed_step_state(stage: Option<&PipelineStage>) -> &'static str {
    let Some(stage) = stage else {
        return "pending";
    };
    let base = stage_status(Some(stage));
    let status = stage.status.as_deref().unwrap_or("").to_lowercase();
    if stage.failed == Some(true) || status == "failed" || status == "error" {
        return "failed";
    }
    if stage.parked == Some(true) || status == "paused" || status == "parked" {
        return "paused";
    }
    if status == "skipped" || status == "stopped" || base == "off" {
        return "skipped";
    }
    match (base, status.as_str()) {
        ("done", _) => "done",
        ("active", _) | (_, "running") => "active",
        _ => "pending",
    }
}

fn step_badge(state: &str) -> String {
    match state {
        "done" => format!("{} ✓", translate("Done")),
        "active" => translate("Running"),
        "failed" => translate("Failed"),
        "skipped" => translate("Skipped"),
        "paused" => translate("Paused"),
        _ => translate("Queued"),
    }
}

/// One fixed step's detail line: its counts, busy workers or plain state word.
fn step_detail(stage: Option<&PipelineStage>, state: &str) -> String {
    let Some(stage) = stage else {
        return translate("Queued");
    };
    if state == "skipped" {
        return translate("Skipped · off for this album");
    }
    if state == "pending" {
        return translate("Queued");
    }
    if state == "paused" {
        return translate("Paused");
    }
    let mut parts: Vec<String> = Vec::new();
    if stage.total > 0 {
        parts.push(format!(
            "{} / {}",
            count_text(stage.done),
            count_text(stage.total)
        ));
    }
    let busy = stage.workers_busy.max(0);
    if state == "failed" {
        if busy > 0 {
            parts.push(conrod_view::i18n::tn(
                "1 busy",
                "{n} busy",
                busy as f64,
                Some(&[("n", count_text(busy))]),
                None,
            ));
        }
        parts.push(translate("failed"));
    } else if state == "done" {
        if busy > 0 {
            parts.push(format!("{}w active", count_text(busy)));
        }
    } else if busy > 0 {
        parts.push(conrod_view::i18n::tn(
            "1 busy",
            "{n} busy",
            busy as f64,
            Some(&[("n", count_text(busy))]),
            None,
        ));
    }
    if parts.is_empty() {
        match state {
            "done" => translate("Done"),
            "failed" => translate("Failed"),
            _ => translate("Running"),
        }
    } else {
        parts.join(" · ")
    }
}

/// Shared by the fixture and the live follow: turn one `ScanProgress` into the
/// page's strings and models.
fn apply_progress(
    app: &App,
    progress: &ScanProgress,
    paused: bool,
    with_more: bool,
    job: Option<&Job>,
    history: Option<&[EtaPoint]>,
    now: f64,
    started: f64,
) {
    let phase = ingest_phase(IngestMode::Ingest, Some(progress), None, false);
    let counts = overall_count(Some(progress));
    let current = if phase == "done" {
        "done"
    } else if phase == "starting" {
        "starting"
    } else {
        progress.stage.as_str()
    };
    let current_step = if phase == "done" {
        translate("All photos read")
    } else {
        step_name(Some(current), StepMode::Import)
    };
    // Overall units are weighted estimates, not a count of files.
    let hero_done = progress.done;
    let hero_total = progress.total;
    let eta = estimate_eta(
        history,
        now,
        started,
        counts.done as f64,
        counts.total as f64,
        &progress.stage,
    );
    let stable = eta_stable(history);
    let left = if phase == "done" || phase == "stopped" {
        None
    } else {
        eta.filter(|value| value.is_finite())
            .filter(|_| stable)
            .map(|_| left_words(Some(&eta_label(eta, stable))))
    };
    let sentence = hero_sentence(
        Some(&current_step),
        hero_done as f64,
        hero_total as f64,
        left.as_deref(),
    );
    let review_note = if matches!(phase, "starting" | "scan" | "group" | "pick") {
        translate("Review opens when the scan finishes. Your other albums are in the Library.")
    } else {
        String::new()
    };
    let drive = drive_note(progress.drive.as_deref());

    let found = vec![
        ScanFoundRow {
            label: translate(VEHICLES.title).into(),
            value: count_text(progress.found.subjects).into(),
            zero: progress.found.subjects == 0,
        },
        ScanFoundRow {
            label: translate("Keepers").into(),
            value: count_text(progress.found.keepers).into(),
            zero: progress.found.keepers == 0,
        },
        ScanFoundRow {
            label: translate("Bursts").into(),
            value: count_text(progress.found.bursts).into(),
            zero: progress.found.bursts == 0,
        },
        ScanFoundRow {
            label: translate("Soft").into(),
            value: count_text(progress.found.soft).into(),
            zero: progress.found.soft == 0,
        },
        ScanFoundRow {
            label: translate("Numbers").into(),
            value: count_text(progress.found.numbers).into(),
            zero: progress.found.numbers == 0,
        },
        ScanFoundRow {
            label: translate("Plates").into(),
            value: count_text(progress.found.plates).into(),
            zero: progress.found.plates == 0,
        },
    ];

    if progress.job_id > 0 {
        ACTIVE_JOB_ID.with(|cell| cell.set(progress.job_id));
    }
    let active_filter = app.global::<ScanFlowState>().get_filter().to_string();
    let steps: Vec<ScanStepRow> = SCAN_STEPS
        .iter()
        .enumerate()
        .map(|(i, (key, name))| {
            let matching = progress
                .pipeline
                .stages
                .iter()
                .find(|stage| stage.id == *key);
            let state = fixed_step_state(matching);
            let off = state == "skipped";
            let detail = step_detail(matching, state);
            let selected = active_filter == *key;
            ScanStepRow {
                key: (*key).into(),
                selected,
                number: format!("{:02}", i + 1).into(),
                name: translate(name).into(),
                state: state.into(),
                off,
                badge: step_badge(state).into(),
                detail: detail.into(),
                done: matching.map(|stage| stage.done as i32).unwrap_or(0),
                total: matching.map(|stage| stage.total as i32).unwrap_or(0),
                busy: matching.map(|stage| stage.workers_busy as i32).unwrap_or(0),
                workers: matching
                    .map(|stage| stage.workers_total as i32)
                    .unwrap_or(0),
                model: matching
                    .map(|stage| stage.model.clone())
                    .unwrap_or_default()
                    .into(),
            }
        })
        .collect();

    let mut holds: Vec<ScanHoldRow> = parked_stage_ids(Some(&progress.pipeline.stages), None, true)
        .into_iter()
        .map(|id| {
            let name = stage_name(Some(&id));
            ScanHoldRow {
                kind: "paused".into(),
                text: conrod_view::i18n::t(
                    "{stage} is paused",
                    Some(&[("stage", name.clone())]),
                    None,
                )
                .into(),
                note: "".into(),
                action: conrod_view::i18n::t("Resume {stage}", Some(&[("stage", name)]), None)
                    .into(),
                stage: id.into(),
            }
        })
        .collect();
    if with_more {
        let skipped = skipped_chip("identify:vision");
        holds.push(ScanHoldRow {
            kind: "skipped".into(),
            text: skipped.label.into(),
            note: translate("stays skipped on later runs").into(),
            action: translate("Undo").into(),
            stage: skipped.id.into(),
        });
    }

    let mut queue = Vec::new();
    if with_more {
        queue.push(ScanQueueRow {
            id: 4,
            label: crate::bridge::mock::FIXTURE_ALBUM_SUMMER.into(),
            action: conrod_view::i18n::t(
                "Remove {album}",
                Some(&[("album", crate::bridge::mock::FIXTURE_ALBUM_SUMMER.to_string())]),
                None,
            )
            .into(),
        });
    } else {
        let albums = app.global::<Shell>().get_albums();
        for queued_id in app.global::<crate::Status>().get_queue().iter() {
            let label = albums
                .iter()
                .find(|row| row.id == queued_id)
                .map(|row| row.label.to_string())
                .unwrap_or_else(|| format!("Album {queued_id}"));
            queue.push(ScanQueueRow {
                id: queued_id,
                action: conrod_view::i18n::t(
                    "Remove {album}",
                    Some(&[("album", label.clone())]),
                    None,
                )
                .into(),
                label: label.into(),
            });
        }
    }
    let queue_line = queue.first().map_or_else(String::new, |first| {
        conrod_view::i18n::t(
            "Next: {album}, {count} waiting",
            Some(&[
                ("album", first.label.to_string()),
                ("count", queue.len().to_string()),
            ]),
            None,
        )
    });

    let failed = failed_stages(Some(&progress.pipeline.stages));
    let failed_rows: Vec<ScanFailedRow> = failed
        .iter()
        .map(|stage| ScanFailedRow {
            text: format!(
                "{}: {}",
                engine_text_str(&stage.label),
                engine_text_str(&stage.reason)
            )
            .into(),
        })
        .collect();
    let failed_note = failed_rows
        .iter()
        .map(|row| row.text.to_string())
        .collect::<Vec<_>>()
        .join(" · ");

    let errors = job.and_then(|job| job.errors).unwrap_or(0);
    let total = progress
        .pipeline
        .stages
        .first()
        .map(|stage| stage.total)
        .unwrap_or(progress.total);
    let mut summary_title = String::new();
    let mut summary_note = String::new();
    if phase == "done" {
        summary_title = summary_line(total as f64, Some(&progress.found));
        if errors > 0 {
            summary_title.push_str(" · ");
            summary_title.push_str(&conrod_view::i18n::t(
                "{n} could not be read",
                Some(&[("n", count_text(errors))]),
                None,
            ));
            summary_note = conrod_view::i18n::t(
                "{reason}. The rest are ready to review; try the failed photos again from the Library.",
                Some(&[("reason", translate("Some files could not be read"))]),
                None,
            );
        } else {
            summary_note = write_promise_for(job, None);
        }
    } else if phase == "stopped" {
        summary_title = conrod_view::i18n::t(
            "Stopped at {percent}% · {count} subjects found so far",
            Some(&[
                ("percent", counts.percent.to_string()),
                ("count", count_text(progress.found.subjects)),
            ]),
            None,
        );
        summary_note = translate(
            "Frames that were read can be reviewed now. Resume the scan from the Library to finish grouping and picking.",
        );
    }
    let has_summary = phase == "done" || phase == "stopped";

    // The Studio header's second line and the rail's throughput: the album,
    // how many photos are read of how many, the time left, and how many
    // photos a minute the run is managing. All from the same counts and ETA
    // the sentence already carries.
    let eta_text = left.clone().unwrap_or_default();
    let album_label = job
        .map(|job| job.label.clone())
        .unwrap_or_else(|| app.global::<ScanState>().get_album().to_string());
    let photo_step = matches!(current, "read" | "detect" | "sharpness");
    let counts_phrase = if hero_total > 0 {
        conrod_view::i18n::t(
            if photo_step { "{done} of {total} photos" } else { "{done} of {total} this step" },
            Some(&[
                ("done", count_text(hero_done)),
                ("total", count_text(hero_total)),
            ]),
            None,
        )
    } else {
        String::new()
    };
    let sub_line = [album_label.as_str(), counts_phrase.as_str(), eta_text.as_str()]
        .iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" · ");
    let rate = progress.rate_per_s;
    let per_minute = rate * 60.0;
    let has_rate = photo_step && per_minute >= 0.5 && !matches!(phase, "done" | "stopped" | "idle");

    let scan = app.global::<ScanState>();
    // A live run replaces the idle page and any notice (a queued, stopped or
    // finished album that started again).
    if scan.get_mode() != "live" {
        scan.set_mode("live".into());
    }
    scan.set_album(album_label.into());
    scan.set_eyebrow(translate("Import").into());
    scan.set_sentence(sentence.into());
    scan.set_current_stage(current_step.into());
    scan.set_sub_line(sub_line.into());
    scan.set_eta_line(eta_text.into());
    scan.set_has_rate(has_rate);
    scan.set_rate_line(
        if has_rate {
            conrod_view::i18n::fmt_number(per_minute.round())
        } else {
            String::new()
        }
        .into(),
    );
    scan.set_review_note(review_note.into());
    scan.set_drive_note(drive.into());
    scan.set_state_word(status_word(phase, paused).into());
    scan.set_state_tone(
        match phase {
            "starting" => "starting",
            "done" => "done",
            "stopped" => "stopped",
            "error" => "error",
            _ => "running",
        }
        .into(),
    );
    scan.set_paused(paused);
    scan.set_live(matches!(
        phase,
        "starting" | "scan" | "group" | "pick" | "vision" | "peaks"
    ));
    scan.set_starting(phase == "starting");
    scan.set_fraction(if phase == "done" {
        1.0
    } else {
        counts.percent as f32 / 100.0
    });
    scan.set_percent(if phase == "done" {
        100
    } else {
        counts.percent as i32
    });
    scan.set_done_count(hero_done as i32);
    scan.set_total_count(hero_total as i32);
    super::scan_workers::update_rows(scan.get_found(), found, |rows| scan.set_found(rows));
    // (The found row's column count is the card's own width measure in
    // scan.slint: 7 wide, 4 wrapping to a second row when narrow.)
    super::scan_workers::update_rows(scan.get_steps(), steps, |rows| scan.set_steps(rows));
    super::scan_workers::update_rows(scan.get_holds(), holds, |rows| scan.set_holds(rows));
    super::scan_workers::update_rows(scan.get_queue(), queue, |rows| scan.set_queue(rows));
    scan.set_queue_line(queue_line.into());
    scan.set_has_queue(scan.get_queue().row_count() != 0);
    super::scan_workers::update_rows(scan.get_failed(), failed_rows, |rows| {
        scan.set_failed(rows)
    });
    scan.set_failed_note(failed_note.into());
    scan.set_has_failed(scan.get_failed().row_count() > 0);
    scan.set_has_summary(has_summary);
    scan.set_summary_tone(if phase == "done" { "done" } else { "stopped" }.into());
    scan.set_summary_title(summary_title.into());
    scan.set_summary_note(summary_note.into());
}

/// Mirror the engine's `ScanLive` on the page while it runs. A snapshot taken
/// with `--state` never starts this loop, so its page is still. On a real run
/// (`clear_on_idle`) an engine that goes idle clears the page back to empty
/// and drops the ETA history; on a `--mock` run the fixture stays until the
/// mock engine publishes a run of its own.
fn follow_live(app: &App, clear_on_idle: bool) {
    let weak = app.as_weak();
    let history: Arc<Mutex<Vec<EtaPoint>>> = Arc::new(Mutex::new(Vec::new()));
    let started: Arc<Mutex<Option<f64>>> = Arc::new(Mutex::new(None));
    let applied = Rc::new(Cell::new(false));
    let last_job = Rc::new(Cell::new(-1));
    let fingerprint = Rc::new(Cell::new(0u64));
    let clock = std::time::Instant::now();
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(400),
        move || {
            let Some(app) = weak.upgrade() else { return };
            let now = clock.elapsed().as_secs_f64() * 1000.0;
            let mut applied_flag = applied.get();
            let mut job = last_job.get();
            follow_tick_inner(
                &app,
                &history,
                &started,
                &mut applied_flag,
                &mut job,
                &fingerprint,
                now,
                clear_on_idle,
            );
            applied.set(applied_flag);
            last_job.set(job);
        },
    );
    FOLLOW_TIMERS.with(|timers| timers.borrow_mut().push(timer));
}

/// One follow-loop turn, split out so a test can drive it with a fabricated
/// `ScanLive` instead of waiting on the timer.
#[allow(clippy::too_many_arguments)]
fn follow_tick(
    app: &App,
    history: &Arc<Mutex<Vec<EtaPoint>>>,
    started: &Arc<Mutex<Option<f64>>>,
    applied: &mut bool,
    last_job: &mut i64,
    now: f64,
    clear_on_idle: bool,
) {
    let fingerprint = Cell::new(0u64);
    follow_tick_inner(
        app,
        history,
        started,
        applied,
        last_job,
        &fingerprint,
        now,
        clear_on_idle,
    );
}

/// Internal follow turn with fingerprint caching so unchanged ticks skip
/// rebuilding Slint models.
#[allow(clippy::too_many_arguments)]
fn follow_tick_inner(
    app: &App,
    history: &Arc<Mutex<Vec<EtaPoint>>>,
    started: &Arc<Mutex<Option<f64>>>,
    applied: &mut bool,
    last_job: &mut i64,
    fingerprint: &Cell<u64>,
    now: f64,
    clear_on_idle: bool,
) {
    if app.global::<AppState>().get_page() != "scan" {
        return;
    }
    let shell = app.global::<Shell>();
    let shell_job = shell.get_job() as i64;
    let ctx = crate::job_board::context(app);
    let states = crate::job_board::states_in(&ctx);
    // A snapshot is live only while its run is going: a finished one stays on
    // the wire and is nothing to draw.
    let live_snapshot = ctx.live.as_ref().filter(|live| live.is_live());
    let live_active = live_snapshot.is_some();
    let live_id = live_snapshot.map_or(-1, |live| live.job_id);

    // One line when some other album is the one running.
    set_banner(app, &states, shell_job);

    // A selected album is drawn from its own state and, when it is not the
    // album the snapshot belongs to, from the engine's `scan_status` for it:
    // never from another album's live snapshot.
    if shell_job >= 0 {
        let Some(state) = states.iter().find(|state| state.id == shell_job) else {
            return;
        };
        let running = matches!(state.status, JobStatus::Running | JobStatus::Paused);
        let drawn_from_snapshot = running
            && matches!(state.activity, Some(Activity::Scan))
            && live_active
            && live_id == shell_job;
        if !drawn_from_snapshot {
            if show_album(app, state, fingerprint) {
                *last_job = shell_job;
                *applied = true;
                history
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .clear();
                *started.lock().unwrap_or_else(|error| error.into_inner()) = None;
            }
            return;
        }
    }

    if !live_active {
        if clear_on_idle && *applied {
            *applied = false;
            *last_job = -1;
            fingerprint.set(0);
            history
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .clear();
            *started.lock().unwrap_or_else(|error| error.into_inner()) = None;
            show_idle(app);
        }
        return;
    }
    let live = app.global::<ScanLive>();

    let progress = progress_from_live(&live);
    let album_job = states
        .iter()
        .find(|state| state.id == progress.job_id)
        .map(|state| Job {
            id: state.id,
            label: state.label.clone(),
            ..Default::default()
        });
    let album_label = album_job
        .as_ref()
        .map(|job| job.label.as_str())
        .unwrap_or("");
    let paused = ctx.paused;
    let active_filter = app.global::<ScanFlowState>().get_filter().to_string();
    let mode = app.global::<ScanState>().get_mode().to_string();

    let mut hasher = DefaultHasher::new();
    "live".hash(&mut hasher);
    mode.hash(&mut hasher);
    progress.job_id.hash(&mut hasher);
    progress.state.hash(&mut hasher);
    progress.stage.hash(&mut hasher);
    progress.done.hash(&mut hasher);
    progress.total.hash(&mut hasher);
    progress.rate_per_s.to_bits().hash(&mut hasher);
    progress.eta_s.map(f64::to_bits).hash(&mut hasher);
    progress.drive.hash(&mut hasher);
    progress.found.subjects.hash(&mut hasher);
    progress.found.soft.hash(&mut hasher);
    progress.found.numbers.hash(&mut hasher);
    progress.found.plates.hash(&mut hasher);
    progress.found.bursts.hash(&mut hasher);
    progress.found.keepers.hash(&mut hasher);
    progress.overall.done.to_bits().hash(&mut hasher);
    progress.overall.total.to_bits().hash(&mut hasher);
    progress.overall.fraction.to_bits().hash(&mut hasher);
    progress.overall.rate_per_s.to_bits().hash(&mut hasher);
    progress.overall.eta_s.map(f64::to_bits).hash(&mut hasher);
    progress.overall.eta_confident.hash(&mut hasher);
    for stage in &progress.pipeline.stages {
        stage.id.hash(&mut hasher);
        stage.label.hash(&mut hasher);
        stage.model.hash(&mut hasher);
        stage.status.hash(&mut hasher);
        stage.error.hash(&mut hasher);
        stage.done.hash(&mut hasher);
        stage.total.hash(&mut hasher);
        stage.workers_total.hash(&mut hasher);
        stage.workers_busy.hash(&mut hasher);
        stage.parked.hash(&mut hasher);
    }
    paused.hash(&mut hasher);
    active_filter.hash(&mut hasher);
    album_label.hash(&mut hasher);
    for queued_id in app.global::<crate::Status>().get_queue().iter() {
        queued_id.hash(&mut hasher);
    }
    let hash = hasher.finish();
    if hash == fingerprint.get() && *applied && *last_job == progress.job_id {
        return;
    }
    fingerprint.set(hash);

    let job_changed = *last_job != progress.job_id;
    if job_changed {
        *last_job = progress.job_id;
        history
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
        *started.lock().unwrap_or_else(|error| error.into_inner()) = None;
    }
    let mut started = started.lock().unwrap_or_else(|error| error.into_inner());
    let begin = *started.get_or_insert(now);
    let counts = overall_count(Some(&progress));
    let mut history = history.lock().unwrap_or_else(|error| error.into_inner());
    let cur_done = counts.done as f64;
    let should_push = job_changed
        || match history.last() {
            None => true,
            Some(last) => (last.done - cur_done).abs() > f64::EPSILON || last.stage != progress.stage,
        };
    if should_push {
        let next = push_eta_sample(
            Some(&history),
            now,
            progress.eta_s,
            cur_done,
            counts.total as f64,
            &progress.stage,
        );
        if next.is_empty() {
            history.clear();
        } else {
            *history = next;
        }
    }
    apply_progress(
        app,
        &progress,
        paused,
        false,
        album_job.as_ref(),
        Some(&history),
        now,
        begin,
    );
    *applied = true;
}

pub(crate) fn progress_from_live(live: &ScanLive) -> ScanProgress {
    let stages: Vec<PipelineStage> = live
        .get_stages()
        .iter()
        .map(|stage| PipelineStage {
            id: stage.id.to_string(),
            label: stage.label.to_string(),
            model: stage.model.to_string(),
            device: stage.device.to_string(),
            workers_total: stage.workers_total as i64,
            workers_busy: stage.workers_busy as i64,
            queue_len: stage.queue_len as i64,
            done: stage.done as i64,
            total: stage.total as i64,
            errors: Some(stage.errors as i64),
            rate_per_s: stage.rate_per_s as f64,
            eta_s: (stage.eta_s >= 0.0).then_some(stage.eta_s as f64),
            status: Some(stage.status.to_string()),
            error: (!stage.error.is_empty()).then(|| stage.error.to_string()),
            parked: Some(stage.parked),
            ..Default::default()
        })
        .collect();
    let found = live.get_found();
    let overall = live.get_overall();
    ScanProgress {
        job_id: live.get_job_id() as i64,
        state: live.get_state().to_string(),
        stage: live.get_stage().to_string(),
        stage_index: live.get_stage_index() as i64,
        stage_count: live.get_stage_count() as i64,
        done: live.get_done() as i64,
        total: live.get_total() as i64,
        rate_per_s: live.get_rate_per_s() as f64,
        eta_s: (live.get_eta_s() >= 0.0).then_some(live.get_eta_s() as f64),
        recent: Vec::new(),
        found: ScanFound {
            subjects: found.subjects as i64,
            soft: found.soft as i64,
            numbers: found.numbers as i64,
            plates: found.plates as i64,
            bursts: found.bursts as i64,
            keepers: found.keepers as i64,
        },
        pipeline: ScanPipeline {
            stages,
            workers: Vec::new(),
        },
        overall: ScanOverall {
            done: overall.done as f64,
            total: overall.total as f64,
            fraction: overall.fraction as f64,
            rate_per_s: overall.rate_per_s as f64,
            eta_s: (overall.eta_s >= 0.0).then_some(overall.eta_s as f64),
            eta_confident: overall.eta_confident,
        },
        drive: (!live.get_drive().is_empty()).then(|| live.get_drive().to_string()),
    }
}

/// The album these controls act on: the notice's own job on a notice page,
/// else the shell's open album, else the live run's.
fn target_job(app: &App) -> i64 {
    let scan = app.global::<ScanState>();
    if scan.get_mode() == "notice" && scan.get_notice_job() > 0 {
        return scan.get_notice_job() as i64;
    }
    let shell_job = app.global::<Shell>().get_job();
    if shell_job >= 0 {
        return shell_job as i64;
    }
    let live = app.global::<ScanLive>().get_job_id();
    if live >= 0 {
        return live as i64;
    }
    let active = ACTIVE_JOB_ID.with(|cell| cell.get());
    if active > 0 {
        return active;
    }
    scan.get_notice_job().max(0) as i64
}

/// Send one bridge command. Returns false when no engine is attached, in
/// which case nothing is applied. On a sent command the caller applies the
/// change at once (the acknowledgement React's buttons show) and the reply
/// confirms it; an error reply runs `on_err` to roll the change back, so the
/// visible state never rests on a guess the engine refused. (The headless
/// test backend has no event loop to land replies on, which is why the
/// confirmation is idempotent rather than reply-only.)
fn send(
    app: &App,
    exec: &Rc<RefCell<Option<Exec>>>,
    action: &str,
    args: Value,
    on_ok: impl FnOnce(&App) + Send + 'static,
    on_err: impl FnOnce(&App) + Send + 'static,
) -> bool {
    let borrowed = exec.borrow();
    let Some(exec) = borrowed.as_ref() else {
        return false;
    };
    exec.call(app, action.to_string(), args, move |app, reply| {
        if reply.is_ok() {
            on_ok(app);
        } else {
            on_err(app);
        }
    });
    true
}

fn wire(app: &App, exec: Rc<RefCell<Option<Exec>>>) {
    EXEC.with(|slot| *slot.borrow_mut() = Some(exec.clone()));
    let weak = app.as_weak();
    {
        let exec = exec.clone();
        app.global::<ScanState>().on_pause(move || {
            if let Some(app) = weak.upgrade() {
                fn apply(app: &App) {
                    let scan = app.global::<ScanState>();
                    scan.set_paused(true);
                    scan.set_state_word(status_word("scan", true).into());
                    scan.set_last_action("pause".into());
                }
                if send(&app, &exec, "pause", json!({}), apply, |app| {
                    let scan = app.global::<ScanState>();
                    scan.set_paused(false);
                    scan.set_state_word(status_word("scan", false).into());
                    scan.set_last_action("pause-failed".into());
                }) {
                    apply(&app);
                }
            }
        });
    }
    let weak = app.as_weak();
    {
        let exec = exec.clone();
        app.global::<ScanState>().on_resume(move || {
            if let Some(app) = weak.upgrade() {
                fn apply(app: &App) {
                    let scan = app.global::<ScanState>();
                    scan.set_paused(false);
                    scan.set_state_word(status_word("scan", false).into());
                    scan.set_last_action("resume_scan".into());
                }
                if send(&app, &exec, "resume_scan", json!({}), apply, |app| {
                    let scan = app.global::<ScanState>();
                    scan.set_paused(true);
                    scan.set_state_word(status_word("scan", true).into());
                    scan.set_last_action("resume_scan-failed".into());
                }) {
                    apply(&app);
                }
            }
        });
    }
    let weak = app.as_weak();
    {
        let exec = exec.clone();
        app.global::<ScanState>().on_stop(move || {
            if let Some(app) = weak.upgrade() {
                let scan = app.global::<ScanState>();
                scan.set_stopping(true);
                // The page does not guess where the run stopped: the engine
                // ends it, and the album's own state (its real share, read
                // from `scan_status`) is drawn when it has.
                let sent = send(
                    &app,
                    &exec,
                    "stop",
                    json!({}),
                    |app| {
                        app.global::<ScanState>().set_last_action("stop".into());
                    },
                    |app| {
                        let scan = app.global::<ScanState>();
                        scan.set_stopping(false);
                        scan.set_last_action("stop-failed".into());
                    },
                );
                if sent {
                    scan.set_last_action("stop".into());
                } else {
                    scan.set_stopping(false);
                }
            }
        });
    }
    let weak = app.as_weak();
    {
        let exec = exec.clone();
        app.global::<ScanState>().on_retry(move || {
            if let Some(app) = weak.upgrade() {
                let job = target_job(&app);
                let was_notice = app.global::<ScanState>().get_mode() == "notice";
                fn apply(app: &App, job: i64) {
                    let scan = app.global::<ScanState>();
                    scan.set_mode("live".into());
                    clear_live(&scan);
                    scan.set_last_action(format!("scan:{job}").into());
                }
                if send(
                    &app,
                    &exec,
                    "scan",
                    json!({ "jobId": job }),
                    |_| {},
                    move |app| {
                        crate::job_board::clear_starting(job);
                        if was_notice {
                            app.global::<ScanState>().set_mode("notice".into());
                        }
                        app.global::<ScanState>().set_last_action("scan-failed".into());
                    },
                ) {
                    crate::job_board::note_starting(job);
                    apply(&app, job);
                }
            }
        });
    }
    let weak = app.as_weak();
    app.global::<ScanState>().on_cancel_operation(move |key| {
        if let Some(app) = weak.upgrade() {
            app.global::<ScanState>().set_last_action("cancel-operation".into());
            app.global::<Shell>().invoke_activity_cancel(key);
        }
    });
    let weak = app.as_weak();
    app.global::<ScanState>().on_open_banner(move || {
        if let Some(app) = weak.upgrade() {
            let job = app.global::<ScanState>().get_banner_job();
            if job >= 0 {
                app.global::<ScanState>().set_last_action("open-banner".into());
                app.global::<Shell>().invoke_open_job(job);
            }
        }
    });
    let weak = app.as_weak();
    app.global::<ScanState>().on_review(move || {
        if let Some(app) = weak.upgrade() {
            let job = target_job(&app);
            app.global::<ScanState>().set_last_action("review".into());
            app.global::<Shell>().invoke_open_job(job as i32);
        }
    });
    let weak = app.as_weak();
    app.global::<ScanState>().on_library(move || {
        if let Some(app) = weak.upgrade() {
            app.global::<ScanState>().set_last_action("library".into());
            app.global::<Shell>().invoke_set_page("library".into());
        }
    });
    // The idle page's only control. It leaves the page the same way the
    // notices' Library button does, so a dead end never needs the sidebar.
    let weak = app.as_weak();
    app.global::<ScanState>().on_idle_action_clicked(move || {
        if let Some(app) = weak.upgrade() {
            app.global::<ScanState>().set_last_action("library".into());
            app.global::<Shell>().invoke_set_page("library".into());
        }
    });
    let weak = app.as_weak();
    {
        let exec = exec.clone();
        app.global::<ScanState>().on_unqueue(move |id| {
            if let Some(app) = weak.upgrade() {
                let scan = app.global::<ScanState>();
                let before: Vec<ScanQueueRow> = scan.get_queue().iter().collect();
                fn apply(app: &App, id: i32) {
                    let scan = app.global::<ScanState>();
                    let remaining: Vec<ScanQueueRow> =
                        scan.get_queue().iter().filter(|row| row.id != id).collect();
                    scan.set_queue(model(remaining.clone()));
                    scan.set_has_queue(!remaining.is_empty());
                    if let Some(first) = remaining.first() {
                        scan.set_queue_line(
                            conrod_view::i18n::t(
                                "Next: {album}, {count} waiting",
                                Some(&[
                                    ("album", first.label.to_string()),
                                    ("count", remaining.len().to_string()),
                                ]),
                                None,
                            )
                            .into(),
                        );
                    } else {
                        scan.set_queue_line("".into());
                    }
                    scan.set_last_action(format!("unqueue:{id}").into());
                }
                let before_err = before.clone();
                if send(
                    &app,
                    &exec,
                    "unqueue",
                    json!({ "jobId": id }),
                    move |app| apply(app, id),
                    move |app| {
                        let scan = app.global::<ScanState>();
                        scan.set_queue(model(before_err.clone()));
                        scan.set_has_queue(!before_err.is_empty());
                        scan.set_last_action("unqueue-failed".into());
                    },
                ) {
                    apply(&app, id);
                }
            }
        });
    }
    let weak = app.as_weak();
    {
        let exec = exec.clone();
        app.global::<ScanState>().on_resume_stage(move |stage| {
            if let Some(app) = weak.upgrade() {
                let job = target_job(&app);
                let stage = stage.to_string();
                let before: Vec<ScanHoldRow> = app.global::<ScanState>().get_holds().iter().collect();
                fn apply(app: &App, stage: &str) {
                    let scan = app.global::<ScanState>();
                    let remaining: Vec<ScanHoldRow> = scan
                        .get_holds()
                        .iter()
                        .filter(|row| row.stage != stage)
                        .collect();
                    scan.set_holds(model(remaining));
                    scan.set_last_action(format!("resume-stage:{stage}").into());
                }
                let stage_ok = stage.clone();
                let before_err = before.clone();
                if send(
                    &app,
                    &exec,
                    "stage_pause",
                    json!({ "jobId": job, "stage": stage.as_str(), "paused": false }),
                    move |app| apply(app, &stage_ok),
                    move |app| {
                        let scan = app.global::<ScanState>();
                        scan.set_holds(model(before_err.clone()));
                        scan.set_last_action("resume-stage-failed".into());
                    },
                ) {
                    apply(&app, &stage);
                }
            }
        });
    }
    let weak = app.as_weak();
    {
        let exec = exec.clone();
        app.global::<ScanState>().on_undo_skip(move |stage| {
            if let Some(app) = weak.upgrade() {
                let job = target_job(&app);
                let stage = stage.to_string();
                let before: Vec<ScanHoldRow> = app.global::<ScanState>().get_holds().iter().collect();
                fn apply(app: &App, stage: &str) {
                    let scan = app.global::<ScanState>();
                    let remaining: Vec<ScanHoldRow> = scan
                        .get_holds()
                        .iter()
                        .filter(|row| row.stage != stage)
                        .collect();
                    scan.set_holds(model(remaining));
                    scan.set_last_action(format!("undo-skip:{stage}").into());
                }
                let stage_ok = stage.clone();
                let before_err = before.clone();
                if send(
                    &app,
                    &exec,
                    "stage_skip",
                    json!({ "jobId": job, "stage": stage.as_str(), "skip": false }),
                    move |app| apply(app, &stage_ok),
                    move |app| {
                        let scan = app.global::<ScanState>();
                        scan.set_holds(model(before_err.clone()));
                        scan.set_last_action("undo-skip-failed".into());
                    },
                ) {
                    apply(&app, &stage);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize};

    #[derive(Default)]
    struct Recorder {
        calls: std::sync::Mutex<Vec<(String, Value)>>,
    }

    impl crate::bridge::EngineApi for Recorder {
        fn call(&self, action: &str, args: Value) -> anyhow::Result<Value> {
            self.calls.lock().unwrap().push((action.to_string(), args));
            Ok(Value::Null)
        }
        fn thumb_path(&self, _image: i64) -> Option<std::path::PathBuf> { None }
        fn preview_path(&self, _image: i64) -> Option<std::path::PathBuf> { None }
        fn crop_path(&self, _detection: i64) -> Option<std::path::PathBuf> { None }
        fn cover_path(&self, _job: i64, _full: bool) -> Option<std::path::PathBuf> { None }
        fn review(&self, _job: i64) -> anyhow::Result<conrod_view::review_types::ReviewPayload> {
            Ok(conrod_view::review_types::ReviewPayload::default())
        }
        fn snapshots(&self) -> crate::bridge::Snapshots { crate::bridge::Snapshots::default() }
    }

    fn page(state: &str) -> App {
        page_engine(state).0
    }

    fn page_engine(state: &str) -> (App, std::sync::Arc<Recorder>) {
        let app = window();
        app.global::<AppState>().set_page("scan".into());
        let recorder = std::sync::Arc::new(Recorder::default());
        let exec = Rc::new(RefCell::new(Some(Exec::new(recorder.clone()))));
        install(&app, Some(state), exec, true);
        settle(&app);
        (app, recorder)
    }

    fn wait_until(app: &App, what: &str, mut cond: impl FnMut() -> bool) {
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            settle(app);
            if cond() {
                return;
            }
            assert!(std::time::Instant::now() < limit, "timed out waiting for {what}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    fn wait_for(recorder: &std::sync::Arc<Recorder>, action: &str) -> Vec<(String, Value)> {
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let calls = recorder.calls.lock().unwrap().clone();
            if calls.iter().any(|(sent, _)| sent == action) {
                return calls;
            }
            assert!(std::time::Instant::now() < limit, "no {action} reached the engine");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    fn settle(app: &App) {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
    }

    fn at(app: &App, label: &str) -> Option<(LogicalPosition, LogicalSize)> {
        settle(app);
        let found =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label).next()?;
        Some((found.absolute_position(), found.size()))
    }

    fn click(app: &App, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Left,
            },
            WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            },
        ] {
            app.window().dispatch_event(event);
        }
    }

    fn click_label(app: &App, label: &str) {
        let (at, size) = at(app, label).unwrap_or_else(|| panic!("no control named {label}"));
        click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        settle(app);
    }

    fn step_aria(row: &ScanStepRow) -> String {
        format!(
            "{} {}, {}{}",
            row.number,
            row.name,
            row.badge,
            if row.detail.is_empty() {
                String::new()
            } else {
                format!(", {}", row.detail)
            }
        )
    }

    #[test]
    fn the_scan_page_names_every_control_in_each_state() {
        use i_slint_backend_testing::{AccessibleRole, ElementRoot};
        use std::ops::ControlFlow;

        let interactive = [
            AccessibleRole::Button,
            AccessibleRole::Checkbox,
            AccessibleRole::Combobox,
            AccessibleRole::RadioButton,
            AccessibleRole::Slider,
            AccessibleRole::Spinbox,
            AccessibleRole::Switch,
            AccessibleRole::Tab,
            AccessibleRole::TextInput,
        ];
        for state in ["idle", "running", "holds", "queued", "stopped", "done", "error"] {
            let app = page(state);
            let mut counted = 0;
            let mut unnamed = Vec::new();
            app.root_element().visit_descendants(|element| {
                let Some(role) = element.accessible_role() else {
                    return ControlFlow::<()>::Continue(());
                };
                if !interactive.contains(&role) {
                    return ControlFlow::Continue(());
                }
                counted += 1;
                let named = element
                    .accessible_label()
                    .is_some_and(|words| !words.trim().is_empty());
                if !named {
                    unnamed.push(format!(
                        "{state}: {role:?} at {:.0},{:.0}",
                        element.absolute_position().x,
                        element.absolute_position().y
                    ));
                }
                ControlFlow::Continue(())
            });
            let least = if state == "idle" { 1 } else { 2 };
            assert!(counted >= least, "{state}: only {counted} controls");
            assert!(unnamed.is_empty(), "controls with no name: {unnamed:#?}");
        }
    }

    #[test]
    fn the_running_hero_has_its_actions_and_the_port_filled_the_sentence() {
        let app = page("running");
        let scan = app.global::<ScanState>();
        assert_eq!(scan.get_mode(), "live");
        assert!(
            scan.get_sentence().contains("Finding subjects"),
            "{}",
            scan.get_sentence()
        );
        assert!(
            scan.get_sentence().contains("62 of 120"),
            "{}",
            scan.get_sentence()
        );
        assert!(scan.get_percent() == 40, "{}", scan.get_percent());
        assert_eq!(scan.get_state_word(), "Scanning");
        assert!(at(&app, "Pause").is_some());
        assert!(at(&app, "Stop").is_some());
        assert!(at(&app, "All Workers").is_some());
        assert!(at(&app, "Details").is_none(), "the old Details fold is gone");
    }

    #[test]
    fn the_fixed_eight_step_rail_carries_the_brief_labels_and_status_badges() {
        let app = page("running");
        let steps = app.global::<ScanState>().get_steps();
        assert_eq!(steps.row_count(), 8, "exactly the fixed 8 pipeline steps");
        let names: Vec<String> = steps.iter().map(|row| row.name.to_string()).collect();
        assert_eq!(
            names,
            vec![
                "Read Photos",
                "Detect Subjects",
                "Checking Sharpness",
                "Reading Numbers (OCR)",
                "Spotting Moments",
                "Naming Subjects (Vision)",
                "Grouping Bursts",
                "Picking Keepers",
            ]
        );
        let keys: Vec<String> = steps.iter().map(|row| row.key.to_string()).collect();
        assert_eq!(
            keys,
            vec![
                "read",
                "detect",
                "sharpness",
                "identify:ocr",
                "identify:decision",
                "identify:vision",
                "group",
                "pick",
            ]
        );
        let numbers: Vec<String> = steps.iter().map(|row| row.number.to_string()).collect();
        assert_eq!(numbers, vec!["01", "02", "03", "04", "05", "06", "07", "08"]);
        let states: Vec<String> = steps.iter().map(|row| row.state.to_string()).collect();
        assert_eq!(
            states,
            vec![
                "done", "active", "active", "active", "pending", "pending", "pending", "pending"
            ]
        );
        let badges: Vec<String> = steps.iter().map(|row| row.badge.to_string()).collect();
        assert_eq!(
            badges,
            vec![
                "Done ✓", "Running", "Running", "Running", "Queued", "Queued", "Queued", "Queued"
            ]
        );
        // Every step, including group and pick, is clickable and named.
        for row in steps.iter() {
            assert!(at(&app, &step_aria(&row)).is_some(), "rail row {}", row.name);
        }
        assert!(at(&app, "All Workers").is_some());
        assert!(at(&app, "FOUND SO FAR").is_some());
        assert!(at(&app, "CPU").is_some() && at(&app, "GPU").is_some());
    }

    #[test]
    fn pause_and_resume_flip_the_state_word_and_the_button() {
        let (app, recorder) = page_engine("running");
        click_label(&app, "Pause");
        let calls = wait_for(&recorder, "pause");
        assert_eq!(calls.iter().filter(|(a, _)| a == "pause").count(), 1);
        let scan = app.global::<ScanState>();
        wait_until(&app, "paused after the engine reply", || scan.get_paused());
        assert_eq!(scan.get_state_word(), "Paused");
        assert!(at(&app, "Resume").is_some(), "Pause became Resume");

        click_label(&app, "Resume");
        let _ = wait_for(&recorder, "resume_scan");
        wait_until(&app, "resumed after the engine reply", || !scan.get_paused());
        assert_eq!(scan.get_state_word(), "Scanning");
    }

    #[test]
    fn stop_moves_the_page_to_the_stopped_notice_and_resume_goes_back() {
        let (app, recorder) = page_engine("running");
        click_label(&app, "Stop");
        let _ = wait_for(&recorder, "stop");
        let scan = app.global::<ScanState>();
        assert!(scan.get_stopping());
        assert_eq!(scan.get_last_action(), "stop");
        assert_eq!(scan.get_mode(), "live");
        let album = scan.get_album().to_string();
        show_stopped_notice(&app, 3, &album, 62, 120, 40, 58, false);
        assert_eq!(scan.get_mode(), "notice");
        assert_eq!(scan.get_notice_tone(), "stopped");
        assert_eq!(scan.get_notice_job(), 3);
        assert_eq!(scan.get_total_count(), 120);
        assert!(at(&app, "Resume scan").is_some());
        assert!(at(&app, "Review what is ready").is_some());
        assert!(at(&app, "Library").is_some());

        click_label(&app, "Resume scan");
        let calls = wait_for(&recorder, "scan");
        let (_, args) = calls.iter().find(|(a, _)| a == "scan").unwrap();
        assert_eq!(args["jobId"], 3);
        wait_until(&app, "live page after the engine reply", || {
            scan.get_mode() == "live"
        });
        assert!(at(&app, "Pause").is_some());
    }

    #[test]
    fn the_notices_offer_the_actions_their_state_needs() {
        let (queued, recorder) = page_engine("queued");
        assert!(at(&queued, "Remove from queue").is_some());
        assert!(at(&queued, "Library").is_some());
        click_label(&queued, "Remove from queue");
        let calls = wait_for(&recorder, "unqueue");
        assert_eq!(calls[0].1["jobId"], 4);
        let queued_state = queued.global::<ScanState>();
        wait_until(&queued, "unqueue recorded after the reply", || {
            queued_state.get_last_action().starts_with("unqueue:")
        });
        let queued_text = queued.global::<ScanState>().get_notice_title();
        assert!(queued_text.contains("waiting its turn"), "{queued_text}");

        let stopped = page("stopped");
        assert!(at(&stopped, "Resume scan").is_some());
        assert!(at(&stopped, "Review what is ready").is_some());

        let done = page("done");
        assert!(at(&done, "Review").is_some());
        assert!(at(&done, "Library").is_some());
        click_label(&done, "Review");
        assert_eq!(done.global::<ScanState>().get_last_action(), "review");
        let done_title = done.global::<ScanState>().get_notice_title();
        assert!(done_title.contains("1,284 photos read"), "{done_title}");

        let error = page("error");
        assert!(at(&error, "Resume").is_some());
        assert!(at(&error, "Library").is_some());
    }

    #[test]
    fn a_hold_resumes_by_its_own_stage_control() {
        let (app, recorder) = page_engine("holds");
        let scan = app.global::<ScanState>();
        assert_eq!(scan.get_holds().row_count(), 2);
        assert!(at(&app, "Resume OCR").is_some());
        click_label(&app, "Resume OCR");
        let calls = wait_for(&recorder, "stage_pause");
        let (_, args) = calls.iter().find(|(a, _)| a == "stage_pause").unwrap();
        assert_eq!(args["stage"], "identify:ocr");
        assert_eq!(args["paused"], false);
        wait_until(&app, "hold lifted after the reply", || scan.get_holds().row_count() == 1);
        assert!(scan.get_last_action().starts_with("resume-stage:"));
        assert!(at(&app, "Undo").is_some());
        click_label(&app, "Undo");
        let calls = wait_for(&recorder, "stage_skip");
        let (_, args) = calls.iter().find(|(a, _)| a == "stage_skip").unwrap();
        assert_eq!(args["stage"], "identify:vision");
        assert_eq!(args["skip"], false);
        wait_until(&app, "skip undone after the reply", || scan.get_holds().row_count() == 0);
        assert!(scan.get_last_action().starts_with("undo-skip:"));
    }

    #[test]
    fn the_failed_stages_and_queue_render_their_own_lines() {
        let app = page("holds");
        let scan = app.global::<ScanState>();
        assert!(scan.get_has_failed());
        assert!(scan.get_failed_note().contains("Sharpness"));
        assert!(scan.get_has_queue());
        assert!(scan.get_queue_line().contains("Summer Twilight Meet"));
        assert!(at(&app, "These steps did not finish").is_some());
        assert!(at(&app, "Try again").is_some());
        assert!(at(&app, "Remove Summer Twilight Meet").is_some());
        click_label(&app, "Remove Summer Twilight Meet");
        let scan_now = app.global::<ScanState>();
        wait_until(&app, "queue row removed after the reply", || {
            !scan_now.get_has_queue()
        });
    }

    #[test]
    fn the_page_sits_under_the_bar_and_the_found_stats_live_in_the_right_rail() {
        let app = page("running");
        let header_y = 40.0 + 16.0;
        let steps = app.global::<ScanState>().get_steps();
        let first = steps.row_data(0).expect("first step");
        let first_aria = step_aria(&first);
        for (width, height) in [(1344.0, 756.0), (900.0, 620.0)] {
            app.window().set_size(LogicalSize::new(width, height));
            let (header, _) = at(&app, "Scan progress").expect("the run header");
            assert!(
                (header.y - header_y).abs() < 0.5,
                "{width} px: expected header at y={header_y}, found {}",
                header.y
            );
            let (step, step_size) = at(&app, &first_aria).expect("the first rail step");
            assert!(
                step.y > header.y,
                "{width} px: the rail step at {} must follow the header at {}",
                step.y,
                header.y
            );
            let (plates, _) = at(&app, "Plates").expect("the Plates found figure");
            assert!(
                plates.y > step.y + step_size.height,
                "{width} px: Found stats sit below the step list"
            );
            assert!(
                plates.x > header.x,
                "{width} px: Found stats are in the right-hand rail"
            );
            let (gpu, size) = at(&app, "GPU").expect("GPU load label");
            assert!(gpu.y + size.height < height, "load stays in view");
        }
    }

    #[test]
    fn the_studio_header_and_stage_details_carry_the_runs_counts() {
        let app = page("running");
        let scan = app.global::<ScanState>();
        assert_eq!(scan.get_current_stage().as_str(), "Finding subjects");
        let sub = scan.get_sub_line().to_string();
        assert!(sub.contains("62 of 120 photos"), "{sub}");
        assert!(!scan.get_eta_line().is_empty(), "the ETA line is filled");
        assert!(sub.contains(scan.get_eta_line().as_str()), "{sub}");
        assert!(scan.get_has_rate());
        assert_eq!(scan.get_rate_line().as_str(), "540");
        let steps = scan.get_steps();
        let detail_of = |name: &str| {
            (0..steps.row_count())
                .map(|i| steps.row_data(i).unwrap())
                .find(|row| row.name.as_str() == name)
                .map(|row| row.detail.to_string())
                .expect(name)
        };
        assert_eq!(detail_of("Read Photos"), "120 / 120");
        assert_eq!(detail_of("Detect Subjects"), "104 / 120 · 2 busy");
        assert_eq!(detail_of("Checking Sharpness"), "88 / 120 · 4 busy");
        assert_eq!(detail_of("Reading Numbers (OCR)"), "12 / 61 · 2 busy");
        assert_eq!(detail_of("Spotting Moments"), "Queued");
        assert_eq!(detail_of("Naming Subjects (Vision)"), "Queued");
        assert_eq!(detail_of("Grouping Bursts"), "Queued");
        assert_eq!(detail_of("Picking Keepers"), "Queued");
    }

    #[test]
    fn a_real_run_on_an_idle_engine_shows_no_fixture() {
        let app = window();
        app.global::<AppState>().set_page("scan".into());
        let exec = Rc::new(RefCell::new(None));
        install(&app, None, exec, false);
        settle(&app);
        let scan = app.global::<ScanState>();
        assert_eq!(scan.get_mode(), "idle");
        assert_eq!(scan.get_album(), "", "the idle page names no fixture album");
        assert!(!scan.get_live(), "no Pause/Stop for a run that is not live");
        assert_eq!(scan.get_sentence(), "");
        assert_eq!(scan.get_percent(), 0);
        assert_eq!(scan.get_done_count(), 0);
        assert_eq!(scan.get_total_count(), 0);
        assert_eq!(scan.get_steps().row_count(), 0);
        assert_eq!(scan.get_found().row_count(), 0);
        assert_eq!(scan.get_holds().row_count(), 0);
        assert!(
            at(&app, "Pause").is_none() && at(&app, "Stop").is_none(),
            "the idle page has no run controls"
        );
        assert!(at(&app, "All Workers").is_none(), "no live rail on idle");
        let history = Arc::new(Mutex::new(Vec::new()));
        let started = Arc::new(Mutex::new(None));
        let (mut applied, mut last_job) = (false, -1);
        follow_tick(
            &app,
            &history,
            &started,
            &mut applied,
            &mut last_job,
            1_000.0,
            true,
        );
        assert!(!applied);
        assert_eq!(app.global::<ScanState>().get_album(), "");
        assert_eq!(app.global::<ScanState>().get_steps().row_count(), 0);
    }

    fn job_row(id: i64, label: &str, status: &str, total: i64, done: i64) -> Job {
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

    fn follow_once(app: &App) {
        let history = Arc::new(Mutex::new(Vec::new()));
        let started = Arc::new(Mutex::new(None));
        let (mut applied, mut last_job) = (false, -1);
        follow_tick(app, &history, &started, &mut applied, &mut last_job, 1_000.0, true);
    }

    fn album_page() -> App {
        let app = window();
        app.global::<AppState>().set_page("scan".into());
        install(&app, None, Rc::new(RefCell::new(None)), false);
        settle(&app);
        app
    }

    fn strings(items: Vec<slint::SharedString>) -> slint::ModelRc<slint::SharedString> {
        slint::ModelRc::new(slint::VecModel::from(items))
    }

    #[test]
    fn a_stopped_album_shows_its_own_real_share_not_zero() {
        let app = album_page();
        crate::job_board::set_rows(vec![job_row(4, "Hillclimb", "stopped", 200, 80)]);
        app.global::<Shell>().set_job(4);
        follow_once(&app);
        let scan = app.global::<ScanState>();
        assert_eq!(scan.get_mode(), "notice");
        assert_eq!(scan.get_notice_tone(), "stopped");
        assert_eq!(scan.get_album(), "Hillclimb");
        assert_eq!(scan.get_percent(), 40);
        assert_eq!((scan.get_done_count(), scan.get_total_count()), (80, 200));
    }

    #[test]
    fn another_albums_run_is_a_banner_and_never_this_pages_progress() {
        let app = album_page();
        crate::job_board::set_rows(vec![
            job_row(4, "Hillclimb", "done", 120, 120),
            job_row(7, "Sunday", "scanning", 2141, 158),
        ]);
        let status = app.global::<crate::Status>();
        status.set_active_job(7);
        let live = app.global::<ScanLive>();
        live.set_job_id(7);
        live.set_state("running".into());
        live.set_stage("read".into());
        live.set_done(158);
        live.set_total(2141);
        app.global::<Shell>().set_job(4);
        follow_once(&app);
        let scan = app.global::<ScanState>();
        assert_eq!(scan.get_mode(), "notice", "the done album is not the live page");
        assert_eq!(scan.get_album(), "Hillclimb");
        assert_eq!(scan.get_banner_text(), "Sunday is scanning");
        assert_eq!(scan.get_banner_job(), 7);
        assert_eq!(scan.get_done_count(), 120);

        // Open the running album: its own live page, no banner.
        app.global::<Shell>().set_job(7);
        follow_once(&app);
        assert_eq!(scan.get_mode(), "live");
        assert_eq!(scan.get_album(), "Sunday");
        assert_eq!(scan.get_banner_text(), "");
    }

    #[test]
    fn a_finished_snapshot_is_not_live() {
        let app = album_page();
        crate::job_board::set_rows(vec![job_row(4, "Hillclimb", "done", 120, 120)]);
        let live = app.global::<ScanLive>();
        live.set_job_id(4);
        live.set_state("done".into());
        live.set_done(120);
        live.set_total(120);
        app.global::<Shell>().set_job(-1);
        follow_once(&app);
        let scan = app.global::<ScanState>();
        assert_ne!(scan.get_mode(), "live");
        assert!(!scan.get_live());
    }

    #[test]
    fn a_rescan_is_the_albums_own_run_with_progress_and_cancel() {
        let app = album_page();
        crate::job_board::set_rows(vec![job_row(7, "Sunday", "done", 2141, 2141)]);
        let status = app.global::<crate::Status>();
        status.set_operations(strings(vec!["Rescanning:7".into()]));
        status.set_tasks(slint::ModelRc::new(slint::VecModel::from(vec![crate::Task {
            id: 3,
            label: "Rescanning · album 7".into(),
            detail: "".into(),
            state: "running".into(),
            done: 1000,
            total: 2141,
            elapsed: 1.0,
            eta: 240.0,
            error: "".into(),
        }])));
        app.global::<Shell>().set_job(7);
        follow_once(&app);
        let scan = app.global::<ScanState>();
        assert_eq!(scan.get_mode(), "notice");
        assert_eq!(scan.get_notice_tone(), "running");
        assert!(scan.get_notice_progress());
        assert_eq!(scan.get_notice_cancel_key(), "Rescanning:7");
        assert_eq!(scan.get_percent(), 47);
        assert_eq!(scan.get_album(), "Sunday");
    }

    #[test]
    fn the_idle_page_points_back_to_the_library() {
        let app = page("idle");
        let scan = app.global::<ScanState>();
        assert_eq!(scan.get_mode(), "idle");
        assert!(
            scan.get_idle_title().contains("No scan is running"),
            "{}",
            scan.get_idle_title()
        );
        assert!(
            scan.get_idle_note().contains("album"),
            "{}",
            scan.get_idle_note()
        );
        assert!(at(&app, "Back to Library").is_some());
        assert!(
            at(&app, "All Workers").is_none() && at(&app, "CPU").is_none(),
            "the idle page draws no live rail"
        );
        click_label(&app, "Back to Library");
        assert_eq!(scan.get_last_action(), "library");
    }

    #[test]
    fn a_live_run_replaces_the_idle_page() {
        let app = page("idle");
        assert_eq!(app.global::<ScanState>().get_mode(), "idle");
        let history = Arc::new(Mutex::new(Vec::new()));
        let started = Arc::new(Mutex::new(None));
        let (mut applied, mut last_job) = (false, -1);
        let live = app.global::<ScanLive>();
        live.set_job_id(7);
        live.set_state("running".into());
        live.set_stage("detect".into());
        live.set_stage_index(1);
        live.set_stage_count(2);
        live.set_done(25);
        live.set_total(100);
        drop(live);
        follow_tick(
            &app,
            &history,
            &started,
            &mut applied,
            &mut last_job,
            1_000.0,
            true,
        );
        let scan = app.global::<ScanState>();
        assert!(applied);
        assert_eq!(scan.get_mode(), "live");
        assert!(at(&app, "Pause").is_some());
        assert!(at(&app, "Stop").is_some());
    }

    #[test]
    fn a_live_run_started_while_a_notice_is_up_returns_to_the_live_page() {
        let app = page("stopped");
        let scan = app.global::<ScanState>();
        assert_eq!(scan.get_mode(), "notice");
        assert!(at(&app, "Resume scan").is_some());

        let live = app.global::<ScanLive>();
        live.set_job_id(4);
        live.set_state("running".into());
        live.set_stage("read".into());
        live.set_done(621);
        live.set_total(2141);
        live.set_stages(model(vec![crate::StageNode {
            id: "read".into(),
            status: "running".into(),
            model: "Capture metadata".into(),
            done: 621,
            total: 2141,
            workers_total: 4,
            workers_busy: 2,
            ..Default::default()
        }]));
        drop(live);
        let history = Arc::new(Mutex::new(Vec::new()));
        let started = Arc::new(Mutex::new(None));
        let (mut applied, mut last_job) = (false, -1);
        follow_tick(
            &app,
            &history,
            &started,
            &mut applied,
            &mut last_job,
            1_000.0,
            true,
        );
        assert_eq!(scan.get_mode(), "live");
        assert!(at(&app, "Pause").is_some());
        assert!(at(&app, "Stop").is_some());
        assert!(at(&app, "All Workers").is_some());
        let read = scan.get_steps().row_data(0).expect("Read Photos step");
        assert_eq!(read.state, "active");
        assert_eq!((read.done, read.total, read.busy), (621, 2141, 2));
    }

    #[test]
    fn a_mock_run_still_shows_the_running_fixture() {
        let app = window();
        app.global::<AppState>().set_page("scan".into());
        let exec = Rc::new(RefCell::new(None));
        install(&app, None, exec, true);
        settle(&app);
        let scan = app.global::<ScanState>();
        assert_eq!(
            scan.get_album().as_str(),
            crate::bridge::mock::FIXTURE_ALBUM_HILLCLIMB
        );
        assert!(
            scan.get_sentence().contains("62 of 120"),
            "{}",
            scan.get_sentence()
        );
        assert_eq!(scan.get_steps().row_count(), 8);
    }

    #[test]
    fn follow_live_applies_real_progress_then_clears_on_idle() {
        let app = window();
        app.global::<AppState>().set_page("scan".into());
        let exec = Rc::new(RefCell::new(None));
        install(&app, None, exec, false);
        settle(&app);
        app.global::<Shell>()
            .set_albums(model(vec![crate::AlbumRow {
                id: 7,
                label: "Real Harvest Day".into(),
                total: 100,
                total_label: "100".into(),
                status: "running".into(),
                ..Default::default()
            }]));
        crate::job_board::set_rows(vec![job_row(7, "Real Harvest Day", "scanning", 100, 25)]);
        let live = app.global::<ScanLive>();
        live.set_job_id(7);
        live.set_state("running".into());
        live.set_stage("detect".into());
        live.set_stage_index(1);
        live.set_stage_count(2);
        live.set_done(25);
        live.set_total(100);
        live.set_rate_per_s(5.0);
        live.set_eta_s(75.0);
        live.set_stages(model(vec![
            crate::StageNode {
                id: "read".into(),
                label: "Read".into(),
                model: "".into(),
                device: "".into(),
                workers_total: 6,
                workers_busy: 0,
                queue_len: 0,
                done: 100,
                total: 100,
                errors: 0,
                status: "done".into(),
                error: "".into(),
                skip_consequence: "".into(),
                parked: false,
                rate_per_s: 0.0,
                eta_s: -1.0,
            },
            crate::StageNode {
                id: "detect".into(),
                label: "Detect".into(),
                model: "".into(),
                device: "".into(),
                workers_total: 2,
                workers_busy: 1,
                queue_len: 0,
                done: 25,
                total: 100,
                errors: 0,
                status: "running".into(),
                error: "".into(),
                skip_consequence: "".into(),
                parked: false,
                rate_per_s: 5.0,
                eta_s: -1.0,
            },
        ]));
        live.set_found(crate::Found {
            subjects: 3,
            soft: 1,
            numbers: 0,
            plates: 0,
            bursts: 0,
            keepers: 2,
        });
        live.set_overall(crate::Overall {
            done: 25.0,
            total: 100.0,
            fraction: 0.25,
            rate_per_s: 5.0,
            eta_s: 75.0,
            eta_confident: false,
        });
        drop(live);

        let history = Arc::new(Mutex::new(Vec::new()));
        let started = Arc::new(Mutex::new(None));
        let (mut applied, mut last_job) = (false, -1);
        follow_tick(
            &app,
            &history,
            &started,
            &mut applied,
            &mut last_job,
            1_000.0,
            true,
        );
        assert!(applied);
        settle(&app);
        let scan = app.global::<ScanState>();
        assert_eq!(scan.get_album().as_str(), "Real Harvest Day");
        assert_eq!(scan.get_percent(), 25);
        assert_eq!(scan.get_done_count(), 25);
        assert_eq!(scan.get_total_count(), 100);
        assert!(
            scan.get_sentence().contains("25 of 100"),
            "{}",
            scan.get_sentence()
        );
        assert!(scan.get_steps().row_count() == 8, "the fixed rail renders");
        assert!(!history.lock().unwrap().is_empty(), "samples are measured");

        let live = app.global::<ScanLive>();
        live.set_job_id(-1);
        live.set_state("".into());
        drop(live);
        follow_tick(
            &app,
            &history,
            &started,
            &mut applied,
            &mut last_job,
            2_000.0,
            true,
        );
        assert!(!applied);
        assert!(history.lock().unwrap().is_empty(), "history is dropped");
        let scan = app.global::<ScanState>();
        assert_eq!(scan.get_album(), "");
        assert_eq!(scan.get_percent(), 0);
        assert_eq!(scan.get_done_count(), 0);
        assert_eq!(scan.get_total_count(), 0);
        assert_eq!(scan.get_steps().row_count(), 0);
        assert!(!scan.get_live());
        assert_eq!(scan.get_mode(), "idle");
    }

    #[test]
    fn the_old_details_fold_is_gone_from_the_live_layout() {
        let app = page("running");
        assert!(at(&app, "Details").is_none());
        assert!(at(&app, "All Workers").is_some());
        assert!(at(&app, "PIPELINE STEPS").is_some());
    }
}
