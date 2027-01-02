//! What the Scan page says: the header's one line, the eight steps, what the
//! run has found so far, and the words each step, worker and setting goes by.
//!
//! Pure: the page's controllers hand in the engine's snapshot and draw what
//! comes back. The wall of results has its own module, [`crate::scan_wall`].

use conrod_core::profile::{GroupUnit, ShootPreset};
use conrod_core::progress::{READ_PLATES, TAG_ANGLES};
use conrod_core::settings::Settings as CoreSettings;
use conrod_core::workflow::{DetectMode, FoundKind, StageId, WorkflowSpec};

use crate::album::{album_setting, album_workflow};
use crate::apply::files_line;
use crate::i18n::{fmt_number, t, tn};
use crate::job_state::{resume_stage_label, Activity, JobState, JobStatus};
use crate::progress_words::{step_name_for_workflow, StepMode};
use crate::scan_error::ScanFailure;
use crate::stage_state::skipped_stage_ids;
use crate::types::{
    Job, LaneFrame, PipelineStage, PipelineWorker, ScanProgress, ScanStatus, WorkerLimit,
    WorkerLimits,
};
use crate::waiting::waiting_words;

/// The steps in the order a scan does them.
pub const STEPS: [&str; 8] = [
    "read",
    "detect",
    "sharpness",
    "group",
    "pick",
    "identify:ocr",
    "identify:decision",
    "identify:vision",
];

/// One pool of workers takes a photo through these three before the next one.
const PHOTO_STEPS: [&str; 3] = ["read", "detect", "sharpness"];

/// Where a step is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StepState {
    Waiting,
    Working,
    Paused,
    Done,
    /// The photographer skipped it.
    Skipped,
    /// The album's settings leave it out.
    Off,
    /// This scan had nothing for it to do.
    Unneeded,
    Failed,
}

impl StepState {
    /// The word the window's marks are chosen by.
    pub fn word(self) -> &'static str {
        match self {
            StepState::Waiting => "waiting",
            StepState::Working => "working",
            StepState::Paused => "paused",
            StepState::Done => "done",
            StepState::Skipped => "skipped",
            StepState::Off => "off",
            StepState::Unneeded => "unneeded",
            StepState::Failed => "failed",
        }
    }
}

/// Resolve the declarative [`WorkflowSpec`] for a scan from the snapshot
/// (`workflow_id` / `pipeline.stages`) and the album's settings.
pub fn scan_workflow(progress: &ScanProgress, album: Option<&Job>) -> WorkflowSpec {
    let mut workflow = album_workflow(album, None);
    let stages = &progress.pipeline.stages;
    let is_dealership_snapshot = progress.workflow_id.as_deref() == Some("dealership")
        || (!stages.is_empty()
            && stages
                .iter()
                .any(|stage| stage.id == TAG_ANGLES || stage.id == READ_PLATES)
            && !stages.iter().any(|stage| stage.id == "detect"));
    if workflow.id == "dealership" || is_dealership_snapshot {
        let mut settings = CoreSettings::default();
        if let Some(on) =
            album_setting(album, "use_dealer_tagger", None).and_then(|value| value.as_bool())
        {
            settings.use_dealer_tagger = on;
        } else if !stages.is_empty() && !stages.iter().any(|stage| stage.id == TAG_ANGLES) {
            settings.use_dealer_tagger = false;
        }
        workflow = ShootPreset::AutoDealer.workflow(&settings);
    }
    workflow
}

/// The steps this run is about, driven by its [`WorkflowSpec`]: a subjects
/// workflow keeps the eight rail steps (or the three that name when reading
/// only); a subjectless workflow lists its own declared stages in order.
fn steps_of(progress: &ScanProgress, workflow: &WorkflowSpec) -> Vec<&'static str> {
    if workflow.detect == DetectMode::Subjects {
        STEPS
            .into_iter()
            .filter(|id| !progress.reading || id.starts_with("identify:"))
            .collect()
    } else {
        workflow
            .stages
            .iter()
            .map(StageId::as_str)
            .filter(|id| !progress.reading || id.starts_with("identify:"))
            .collect()
    }
}

/// The key `Job::identify_off` lists a step under.
fn off_key(id: &str) -> &str {
    id.strip_prefix("identify:").unwrap_or(id)
}

fn node<'a>(id: &str, progress: &'a ScanProgress) -> Option<&'a PipelineStage> {
    progress.pipeline.stages.iter().find(|stage| stage.id == id)
}

/// Whether anybody still has a photo or a question in hand.
pub fn at_work(progress: &ScanProgress) -> bool {
    progress
        .pipeline
        .workers
        .iter()
        .any(|worker| worker.state == "working" && worker.waiting_for.as_deref() != Some("paused"))
}

/// Where the step `id` is. `album` is the album's row: it knows whether the
/// photographer skipped a step or its settings leave it out.
pub fn step_state(id: &str, progress: &ScanProgress, album: Option<&Job>) -> StepState {
    let Some(stage) = node(id, progress) else {
        return StepState::Waiting;
    };
    match stage.status.as_deref().unwrap_or("") {
        "failed" | "error" => return StepState::Failed,
        "skipped" | "off" => {
            return if skipped_stage_ids(album).iter().any(|skipped| skipped == id) {
                StepState::Skipped
            } else if album.is_some_and(|job| {
                job.identify_off
                    .iter()
                    .any(|off| off == id || off == off_key(id))
            }) {
                StepState::Off
            } else {
                StepState::Unneeded
            };
        }
        "done" => return StepState::Done,
        "paused" => return StepState::Paused,
        _ => {}
    }
    if stage.parked == Some(true) {
        return StepState::Paused;
    }
    if stage.total > 0 && stage.done >= stage.total && stage.workers_busy == 0 {
        return StepState::Done;
    }
    let begun = stage.workers_busy > 0 || stage.done > 0 || progress.stage == id;
    match (begun, progress.paused) {
        (false, _) => StepState::Waiting,
        (true, true) => StepState::Paused,
        (true, false) => StepState::Working,
    }
}

/// "35 of 60".
fn of_words(done: i64, total: i64) -> String {
    t(
        "{done} of {total}",
        Some(&[
            ("done", fmt_number(done.max(0) as f64)),
            ("total", fmt_number(total.max(0) as f64)),
        ]),
        None,
    )
}

/// One line of the step list.
#[derive(Debug, Clone, PartialEq)]
pub struct StepRow {
    pub id: &'static str,
    pub name: String,
    pub state: StepState,
    /// The reading at the right: a count, or why there is none.
    pub count: String,
    /// Under the name while it works: its workers and how fast it goes. A
    /// step on hold says so there, and the steps below stay where they are.
    pub line: String,
    /// 0..1 while there is a bar to draw.
    pub share: Option<f64>,
    /// True for stages backed by an experimental model.
    pub experimental: bool,
}

pub fn step_rows(progress: &ScanProgress, album: Option<&Job>) -> Vec<StepRow> {
    let workflow = scan_workflow(progress, album);
    steps_of(progress, &workflow)
        .into_iter()
        .map(|id| {
            let state = step_state(id, progress, album);
            let empty = PipelineStage::default();
            let stage = node(id, progress).unwrap_or(&empty);
            let counted = stage.total > 0;
            let count = match state {
                StepState::Working | StepState::Paused if counted => {
                    of_words(stage.done, stage.total)
                }
                StepState::Done if stage.done > 0 => fmt_number(stage.done as f64),
                StepState::Skipped => t("Skipped", None, None),
                StepState::Off => t("Off", None, None),
                StepState::Unneeded => t("Not needed", None, None),
                StepState::Failed => t("Stopped", None, None),
                _ => String::new(),
            };
            // The photo steps share their workers: they are told once, under
            // the step the header names.
            let told = !PHOTO_STEPS.contains(&id) || progress.stage == id;
            let line = match state {
                StepState::Working if told => work_line(crew(id, progress), stage.rate_per_s),
                StepState::Paused if told => t("Paused", None, None),
                _ => String::new(),
            };
            let share = (matches!(state, StepState::Working | StepState::Paused) && counted)
                .then(|| (stage.done as f64 / stage.total as f64).clamp(0.0, 1.0));
            StepRow {
                id,
                name: step_name_for_workflow(Some(id), StepMode::Import, &workflow),
                state,
                count,
                line,
                share,
                experimental: StageId::from_str(id).is_some_and(|stage| stage.experimental()),
            }
        })
        .collect()
}

/// The workers behind the step `id`: how many have something in hand, and how
/// many there are.
pub fn crew(id: &str, progress: &ScanProgress) -> (i64, i64) {
    let lanes: Vec<_> = lanes_of(id, progress).collect();
    if lanes.is_empty() {
        let stage = node(id, progress);
        return stage.map_or((0, 0), |stage| {
            (stage.workers_busy.max(0), stage.workers_total.max(0))
        });
    }
    let busy = lanes.iter().filter(|lane| lane.state == "working").count();
    (busy as i64, lanes.len() as i64)
}

/// "5 of 6 workers · 4.2 a second".
fn work_line((busy, all): (i64, i64), per_second: f64) -> String {
    let workers = if all == 0 || busy == 0 {
        String::new()
    } else if busy < all {
        t(
            "{busy} of {all} workers",
            Some(&[("busy", busy.to_string()), ("all", all.to_string())]),
            None,
        )
    } else {
        tn(
            "1 worker",
            "{n} workers",
            all as f64,
            Some(&[("n", all.to_string())]),
            None,
        )
    };
    [workers, pace_words(per_second)]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn one_decimal(value: f64) -> String {
    let rounded = (value * 10.0).round() / 10.0;
    if rounded >= 10.0 || rounded.fract() == 0.0 {
        fmt_number(rounded.round())
    } else {
        format!("{rounded:.1}")
    }
}

/// How fast a step goes: "12 a second", or for the slow ones "one every 7 s".
/// Empty until it is known.
pub fn pace_words(per_second: f64) -> String {
    if !per_second.is_finite() || per_second <= 0.0 {
        return String::new();
    }
    if per_second >= 1.0 {
        return t(
            "{n} a second",
            Some(&[("n", one_decimal(per_second))]),
            None,
        );
    }
    let seconds = 1.0 / per_second;
    if seconds < 90.0 {
        t(
            "one every {n} s",
            Some(&[("n", one_decimal(seconds))]),
            None,
        )
    } else {
        t(
            "one every {n} min",
            Some(&[("n", one_decimal(seconds / 60.0))]),
            None,
        )
    }
}

/// The time left in the words every surface uses: "about 4 min left", or
/// "roughly" while a step ahead was never timed on this computer. Empty when
/// there is no estimate.
pub fn time_left(seconds: Option<f64>, sure: bool) -> String {
    let Some(seconds) = seconds.filter(|s| s.is_finite() && *s >= 0.0) else {
        return String::new();
    };
    if seconds < 45.0 {
        return t("less than a minute left", None, None);
    }
    let mut minutes = (seconds / 60.0).round().max(1.0) as i64;
    // A guess says no more than it knows; an hour and more needs no single
    // minutes either way.
    if minutes >= 60 || (!sure && minutes > 10) {
        minutes = ((minutes as f64 / 5.0).round() as i64) * 5;
    }
    let time = if minutes >= 60 {
        let (hours, rest) = (minutes / 60, minutes % 60);
        if rest == 0 {
            t("{h} h", Some(&[("h", hours.to_string())]), None)
        } else {
            t(
                "{h} h {m} min",
                Some(&[("h", hours.to_string()), ("m", rest.to_string())]),
                None,
            )
        }
    } else {
        t("{m} min", Some(&[("m", minutes.to_string())]), None)
    };
    let words = if sure {
        "about {time} left"
    } else {
        "roughly {time} left"
    };
    t(words, Some(&[("time", time)]), None)
}

/// 0..100 for a share of 0..1. It is rounded down, so 100 means done.
pub fn share_percent(share: f64) -> i64 {
    if share.is_finite() {
        ((share.clamp(0.0, 1.0) * 100.0) + 1e-6).floor() as i64
    } else {
        0
    }
}

/// What the page's header says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Header {
    /// "Finding subjects · 35 of 60 photos".
    pub line: String,
    /// `None` until there is a share to show.
    pub percent: Option<i64>,
    pub left: String,
    /// "Waiting for OpenCode: ... Trying again at 14:32.", "" when no service
    /// holds the run back. It stands in the place of the time left.
    pub waiting: String,
    /// Nothing goes on until somebody says so: the main button is Resume.
    pub held: bool,
    /// The step that alone holds the run up; its own control lets it go on.
    pub held_step: Option<String>,
}

/// Whether an album's files are written after a scan.
fn writes_itself(album: Option<&Job>) -> bool {
    album_setting(album, "auto_apply", None).and_then(|on| on.as_bool()) != Some(false)
}

/// "35 of 60 photos": what a step counts.
fn counted_words(id: &str, done: i64, total: i64) -> String {
    let words = if matches!(id, "identify:ocr" | "identify:vision") {
        "{done} of {total} subjects"
    } else if id == "identify:decision" {
        // Every photo is judged and then every burst: more than the photos.
        "{done} of {total} checks"
    } else {
        "{done} of {total} photos"
    };
    t(
        words,
        Some(&[
            ("done", fmt_number(done.max(0) as f64)),
            ("total", fmt_number(total.max(0) as f64)),
        ]),
        None,
    )
}

pub fn header(progress: &ScanProgress, album: Option<&Job>) -> Header {
    let workflow = scan_workflow(progress, album);
    let working = at_work(progress);
    let paused_step = steps_of(progress, &workflow)
        .into_iter()
        .find(|id| step_state(id, progress, album) == StepState::Paused);
    let held_step = paused_step.filter(|_| !progress.paused && !working);
    let count = if progress.total > 0 {
        counted_words(&progress.stage, progress.done, progress.total)
    } else {
        String::new()
    };
    let step = step_name_for_workflow(Some(&progress.stage), StepMode::Import, &workflow);
    let parts = if progress.paused && working {
        // Nobody drops a photo half way.
        vec![t("Pausing after what is in hand", None, None)]
    } else if progress.paused {
        vec![t("Paused", None, None), count]
    } else if let Some(id) = held_step {
        vec![t(
            "{step} is paused",
            Some(&[(
                "step",
                step_name_for_workflow(Some(id), StepMode::Import, &workflow),
            )]),
            None,
        )]
    } else if progress.finishing {
        vec![t("Finishing up", None, None)]
    } else if step.is_empty() || progress.state == "starting" {
        vec![t("Getting ready", None, None)]
    } else {
        vec![step, count]
    };
    let held = progress.paused || held_step.is_some();
    let waiting = progress
        .waiting
        .as_ref()
        .filter(|_| !held)
        .map(waiting_words)
        .unwrap_or_default();
    Header {
        line: parts
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · "),
        percent: Some(share_percent(progress.overall.fraction)),
        left: if held || !waiting.is_empty() {
            String::new()
        } else {
            time_left(progress.overall.eta_s, progress.overall.eta_confident)
        },
        waiting,
        held,
        held_step: held_step.map(str::to_string),
    }
}

/// The header while an album waits to be read: `ahead` is the one whose photos
/// are measured first.
pub fn waiting_header(ahead: &str) -> Header {
    Header {
        line: t(
            "Waiting for {album} to be scanned",
            Some(&[("album", ahead.to_string())]),
            None,
        ),
        ..Header::default()
    }
}

/// The header while an album is measured again: the work has no steps to list,
/// only its photos.
pub fn again_header(state: &JobState) -> Header {
    let words = match &state.activity {
        Some(Activity::Operation(kind)) if kind.starts_with("Rescanning") => {
            t("Checking every photo again", None, None)
        }
        Some(Activity::Operation(kind)) if kind.starts_with("Re-scoring") => {
            t("Working out the stars again", None, None)
        }
        _ => state.activity_word(),
    };
    let line = if state.total > 0 && state.done >= state.total {
        t("Finishing up", None, None)
    } else if state.total > 0 {
        format!(
            "{words} · {}",
            counted_words("read", state.done, state.total)
        )
    } else {
        words
    };
    Header {
        line,
        percent: state.percent,
        left: state.eta.clone(),
        waiting: state.waiting.clone(),
        held: state.status == JobStatus::Paused,
        held_step: None,
    }
}

/// Something to do about a notice; the page's controller knows the ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Act {
    pub id: &'static str,
    pub label: String,
    pub main: bool,
}

fn act(id: &'static str, label: &str, main: bool) -> Act {
    Act {
        id,
        label: t(label, None, None),
        main,
    }
}

/// What the page says about an album that is not running.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Notice {
    /// Picks the picture: `queued`, `stopped`, `done`, `error` or `new`.
    pub kind: &'static str,
    /// Under the album's name.
    pub line: String,
    pub title: String,
    pub note: String,
    pub acts: Vec<Act>,
}

/// `status` is the engine's last word on the album, `failure` what went wrong
/// when its scan failed.
pub fn notice(
    state: &JobState,
    album: Option<&Job>,
    status: Option<&ScanStatus>,
    failure: Option<&ScanFailure>,
) -> Notice {
    let read = counted_words("read", state.done, state.photos.max(state.total));
    let some_read = state.done > 0;
    let review = |main: bool| act("review", "Open Review", main);
    match state.status {
        JobStatus::Queued => {
            let place = status
                .and_then(|status| status.queue_position)
                .or(state.queue_position);
            Notice {
                kind: "queued",
                line: t("Waiting its turn", None, None),
                title: match place {
                    Some(1) => t("Next in line", None, None),
                    Some(place) => t(
                        "Number {n} in line",
                        Some(&[("n", place.to_string())]),
                        None,
                    ),
                    None => t("Waiting its turn", None, None),
                },
                note: t("It starts when the scans before it are done.", None, None),
                acts: vec![act("unqueue", "Remove from queue", false)],
            }
        }
        JobStatus::Stopped => {
            let next = status
                .and_then(|status| status.resume_stage.as_deref())
                .map(resume_stage_label)
                .filter(|stage| !stage.is_empty());
            let kept = t("What was found so far is kept.", None, None);
            Notice {
                kind: "stopped",
                line: format!("{} · {read}", t("Stopped", None, None)),
                title: t("This scan was stopped", None, None),
                note: match next {
                    Some(stage) => format!(
                        "{kept} {}",
                        t(
                            "Resume goes on with {stage}.",
                            Some(&[("stage", stage)]),
                            None
                        )
                    ),
                    None => kept,
                },
                acts: [act("scan", "Resume", true)]
                    .into_iter()
                    .chain(some_read.then(|| review(false)))
                    .collect(),
            }
        }
        JobStatus::Done | JobStatus::DoneErrors => {
            let errors = status.map_or(0, |status| status.errors).max(state.errors);
            let photos = tn(
                "1 photo",
                "{n} photos",
                state.photos as f64,
                Some(&[("n", fmt_number(state.photos as f64))]),
                None,
            );
            let mut line = format!("{} · {photos}", t("Scanned", None, None));
            let unread = status.map_or(0, |status| status.identify_skipped);
            if unread > 0 {
                let count = tn(
                    "1 subject not read",
                    "{n} subjects not read",
                    unread as f64,
                    Some(&[("n", fmt_number(unread as f64))]),
                    None,
                );
                line = format!("{line} · {count}");
            }
            if errors == 0 {
                return Notice {
                    kind: "done",
                    line,
                    title: t("Ready to review", None, None),
                    note: files_line(writes_itself(album)),
                    acts: vec![review(true)],
                };
            }
            let sample = status
                .map(|status| &status.error_samples)
                .filter(|samples| !samples.is_empty())
                .or(album.map(|album| &album.error_samples))
                .and_then(|samples| samples.first())
                .map(|sample| crate::engine_text::engine_text_str(sample))
                .unwrap_or_default();
            Notice {
                kind: "error",
                line,
                title: tn(
                    "1 photo could not be read",
                    "{n} photos could not be read",
                    errors as f64,
                    Some(&[("n", fmt_number(errors as f64))]),
                    None,
                ),
                note: [sample, t("The others are ready to review.", None, None)]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n"),
                acts: vec![review(true), act("scan", "Try those again", false)],
            }
        }
        JobStatus::Error => Notice {
            kind: "error",
            line: format!("{} · {read}", t("The scan failed", None, None)),
            title: failure.map_or_else(
                || t("The scan did not finish", None, None),
                |failure| failure.title.clone(),
            ),
            note: failure
                .map(|failure| failure.message.clone())
                .unwrap_or_default(),
            acts: [act("scan", "Resume", true)]
                .into_iter()
                .chain(some_read.then(|| review(false)))
                .collect(),
        },
        // Its photos are listed and nothing looked at them.
        _ => {
            let workflow = album_workflow(album, None);
            let note = if workflow.is_single_vehicle() {
                t(
                    "A scan checks sharpness, tags angles and sides, reads visible plates and picks keepers.",
                    None,
                    None,
                )
            } else {
                t(
                    "A scan rates every photo, puts bursts together and reads the numbers.",
                    None,
                    None,
                )
            };
            Notice {
                kind: "new",
                line: t("Not scanned yet", None, None),
                title: t("Not scanned yet", None, None),
                note,
                acts: [act("scan", "Scan it", true)]
                    .into_iter()
                    .chain((state.status == JobStatus::Indexed).then(|| review(false)))
                    .collect(),
            }
        }
    }
}

/// What a step does, in one line.
pub fn step_purpose(id: &str) -> String {
    let words = match id {
        "read" => "Opens each photo and makes its small picture.",
        "detect" => "Finds the vehicles and people in each photo.",
        "sharpness" => "Checks how sharp each subject is and gives the photo its stars.",
        TAG_ANGLES => "Experimental: tags each photo's angle and side so shots group by view.",
        READ_PLATES => "Reads visible number plates to fill the vehicle's plate.",
        "group" => "Puts photos that were taken in one go together.",
        "pick" => "Suggests the best photos of each burst.",
        "identify:ocr" => "Reads the race numbers and plates.",
        "identify:decision" => "Looks at each photo and says what is happening in it.",
        "identify:vision" => "Says what each subject is: make, model, colour and team.",
        _ => return String::new(),
    };
    t(words, None, None)
}

/// What a step does under a specific [`WorkflowSpec`].
pub fn step_purpose_for_workflow(id: &str, workflow: &WorkflowSpec) -> String {
    match id {
        "sharpness" if workflow.uses_frame_focal_sharpness() => t(
            "Checks how sharp each photo is, keeping crisp detail close-ups sharp.",
            None,
            None,
        ),
        "group" if workflow.grouping == GroupUnit::PerAngle => t(
            "Puts photos of the same angle and side together.",
            None,
            None,
        ),
        "pick" if workflow.grouping == GroupUnit::PerAngle => {
            t("Suggests the sharpest photo of each angle.", None, None)
        }
        _ => step_purpose(id),
    }
}

/// Why this album goes without the step `id`, and whether the AI models page is
/// where that changes. `None` for a step that is not off.
pub fn off_words(id: &str, progress: &ScanProgress, album: Option<&Job>) -> Option<(String, bool)> {
    if step_state(id, progress, album) != StepState::Off {
        return None;
    }
    let why = album?.identify_why.get(id).map_or("", String::as_str);
    let (words, there) = match why {
        "no_service" => ("There is no model switched on that could name them.", true),
        "settings" => ("Switched off in Settings.", true),
        "album" => ("Switched off for this album.", false),
        "lanes" => ("This type of shoot does without it.", false),
        _ => return None,
    };
    Some((t(words, None, None), there))
}

/// What the album goes without when this step is skipped, `None` for a step
/// every later one needs.
pub fn skip_words(id: &str) -> Option<String> {
    let words = match id {
        TAG_ANGLES => "Photos will not receive angle or side suggestions.",
        READ_PLATES => "Visible number plates will not be read automatically.",
        "group" => "Photos stay in the bursts their capture times gave.",
        "pick" => "No keepers are suggested. Your own picks stay.",
        "identify:ocr" => {
            "Numbers and plates are not read. Naming still notes the numbers it sees."
        }
        "identify:decision" => "Moments are not judged, and bursts keep their picks by sharpness.",
        "identify:vision" => "Subjects get no make, model or colour.",
        _ => return None,
    };
    Some(format!(
        "{} {}",
        t(words, None, None),
        t(
            "Later scans of this album skip it too, until you undo it.",
            None,
            None
        )
    ))
}

/// What can be done about a step now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StepActions {
    pub pause: bool,
    pub resume: bool,
    pub skip: bool,
    pub undo_skip: bool,
}

pub fn step_actions(id: &str, progress: &ScanProgress, album: Option<&Job>) -> StepActions {
    let state = step_state(id, progress, album);
    // The whole run on hold is the header's to end, not the step's.
    let alone = !progress.paused;
    StepActions {
        pause: alone && state == StepState::Working && !matches!(id, "group" | "pick"),
        resume: alone && state == StepState::Paused,
        skip: matches!(
            state,
            StepState::Waiting | StepState::Working | StepState::Paused
        ) && skip_words(id).is_some(),
        undo_skip: state == StepState::Skipped,
    }
}

/// A model's name without its file ending: "yolo11s-960".
pub fn model_words(model: &str) -> String {
    model
        .replace(".onnx", "")
        .replace(".gguf", "")
        .trim()
        .to_string()
}

/// Where a step runs, in words.
pub fn device_words(device: &str) -> String {
    let lower = device.to_lowercase();
    let on_card = ["gpu", "directml", "cuda", "coreml", "migraphx", "rocm"]
        .iter()
        .any(|name| lower.contains(name));
    let words = if lower.is_empty() {
        return String::new();
    } else if on_card {
        "Graphics card"
    } else if lower == "cpu" {
        "Processor"
    } else if lower == "cloud" {
        "Online service"
    } else if lower == "ollama" {
        "Ollama"
    } else {
        return device.to_string();
    };
    t(words, None, None)
}

/// The setting a step's worker count is kept in; `None` for a step that has no
/// workers of its own.
pub fn worker_setting(id: &str) -> Option<&'static str> {
    match id {
        "read" | "detect" | "sharpness" => Some("workers"),
        "identify:ocr" => Some("analysis_workers"),
        "identify:decision" => Some("identify_decision_workers"),
        "identify:vision" => Some("identify_vision_workers"),
        _ => None,
    }
}

fn limit_of<'a>(id: &str, limits: &'a mut WorkerLimits) -> Option<&'a mut WorkerLimit> {
    Some(match worker_setting(id)? {
        "workers" => &mut limits.cull,
        "analysis_workers" => &mut limits.identify,
        "identify_decision_workers" => &mut limits.decision,
        _ => &mut limits.naming,
    })
}

/// How many workers the settings give the step `id`, and whether there may be
/// fewer or more.
pub fn workers_set(id: &str, limits: &WorkerLimits) -> Option<(i64, bool, bool)> {
    let mut limits = limits.clone();
    let limit = limit_of(id, &mut limits)?;
    (limit.max > 0).then(|| {
        (
            limit.current,
            limit.current > limit.min.max(1),
            limit.current < limit.max,
        )
    })
}

/// `by` workers more or fewer for the step `id`: the setting to save and its
/// new value, `None` when it stays as it is.
pub fn step_workers(id: &str, limits: &mut WorkerLimits, by: i64) -> Option<(&'static str, i64)> {
    let limit = limit_of(id, limits)?;
    let least = limit.min.max(1);
    let next = (limit.current + by).clamp(least, limit.max.max(least));
    if next == limit.current {
        return None;
    }
    limit.current = next;
    worker_setting(id).map(|setting| (setting, next))
}

/// Said once a step's count is no longer the one this run started with.
pub fn workers_note(set: i64, running: i64) -> String {
    if running == 0 || set == running {
        return String::new();
    }
    t(
        "This scan goes on with {n}. The next one takes {set}.",
        Some(&[("n", running.to_string()), ("set", set.to_string())]),
        None,
    )
}

/// What a worker is doing: the engine's small steps in the page's words.
pub fn worker_words(worker: &PipelineWorker) -> String {
    if worker.state == "paused" || worker.waiting_for.as_deref() == Some("paused") {
        return t("Paused", None, None);
    }
    if worker.state == "failed" {
        return t("Stopped", None, None);
    }
    if worker.state != "working" {
        return t("Ready", None, None);
    }
    let step = worker.step.as_deref().unwrap_or("");
    let words = match step.split(':').next().unwrap_or(step) {
        "read" | "decode" => "Opening",
        "detect" => "Finding subjects",
        "sharpness" => "Checking sharpness",
        TAG_ANGLES => "Tagging angle",
        READ_PLATES => "Reading plate",
        "persist" => "Saving",
        "ocr" => "Reading",
        "judge" => "Looking",
        "compare" => "Comparing a burst",
        "type" => "Working out the shoot type",
        "vision" => "Naming",
        _ => "Working",
    };
    t(words, None, None)
}

/// "0.4 s", "12 s", "2 min": how long a worker has been at it.
pub fn seconds_words(ms: f64) -> String {
    let seconds = if ms.is_finite() {
        ms.max(0.0) / 1000.0
    } else {
        0.0
    };
    if seconds < 10.0 {
        format!("{seconds:.1} s")
    } else if seconds < 120.0 {
        format!("{} s", seconds.floor() as i64)
    } else {
        format!("{} min", (seconds / 60.0).floor() as i64)
    }
}

/// One worker of a step.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkerRow {
    pub number: i64,
    pub words: String,
    pub file: String,
    pub time: String,
    pub working: bool,
    pub frame: Option<LaneFrame>,
}

fn lanes_of<'a>(
    id: &'a str,
    progress: &'a ScanProgress,
) -> impl Iterator<Item = &'a PipelineWorker> {
    let pool = PHOTO_STEPS.contains(&id);
    progress.pipeline.workers.iter().filter(move |worker| {
        worker.stage == id || (pool && PHOTO_STEPS.contains(&worker.stage.as_str()))
    })
}

/// The workers behind the step `id`, by number.
pub fn worker_rows(id: &str, progress: &ScanProgress) -> Vec<WorkerRow> {
    let mut workers: Vec<&PipelineWorker> = lanes_of(id, progress).collect();
    workers.sort_by_key(|worker| worker.worker_index);
    workers
        .into_iter()
        .map(|worker| {
            let working = worker.state == "working";
            WorkerRow {
                number: worker.worker_index + 1,
                words: worker_words(worker),
                file: worker.file.clone().unwrap_or_default(),
                time: if working {
                    seconds_words(worker.ms_in_step)
                } else {
                    String::new()
                },
                working,
                frame: worker.current.clone(),
            }
        })
        .collect()
}

/// One line of what the run has found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundRow {
    pub label: String,
    pub value: String,
    /// Nothing found.
    pub quiet: bool,
}

/// What the run has found so far. A line comes with the step that fills it: a
/// zero before that would be a claim. Driven by the album's [`WorkflowSpec`].
pub fn found_rows(progress: &ScanProgress, album: Option<&Job>) -> Vec<FoundRow> {
    let workflow = scan_workflow(progress, album);
    let found = &progress.found;
    let begun = |id: &str| {
        matches!(
            step_state(id, progress, album),
            StepState::Working | StepState::Paused | StepState::Done | StepState::Failed
        )
    };
    let ended = |id: &str| step_state(id, progress, album) == StepState::Done;
    let read = begun("identify:ocr") || begun("identify:vision");
    // A run that only reads finds nothing else, and one that only judges
    // moments none of it.
    let taken = |id: &str| step_state(id, progress, album) != StepState::Unneeded;
    let reading_reads = taken("identify:ocr") || taken("identify:vision");
    workflow
        .found_kinds
        .iter()
        .filter(|kind| {
            !progress.reading
                || (reading_reads && matches!(kind, FoundKind::Numbers | FoundKind::Plates))
        })
        .map(|kind| match kind {
            FoundKind::Vehicles => ("Vehicles", found.cars, begun("detect")),
            FoundKind::People => ("People", found.people, begun("detect")),
            FoundKind::Soft => ("Soft photos", found.soft, begun("sharpness")),
            FoundKind::Bursts => ("Bursts", found.bursts, ended("group")),
            FoundKind::AngleGroups => ("Angle groups", found.angle_groups, ended("group")),
            FoundKind::Keepers => ("Keepers", found.keepers, ended("pick")),
            FoundKind::Numbers => ("Numbers", found.numbers, read),
            FoundKind::Plates => ("Plates", found.plates, read),
            FoundKind::TaggedAngles => ("Tagged angles", found.tagged_angles, begun(TAG_ANGLES)),
            FoundKind::NeedsCheck => ("Needs check", found.needs_check, begun(TAG_ANGLES)),
            FoundKind::PlatesVisible => (
                "Plates visible",
                found.plates_visible,
                begun(TAG_ANGLES) || begun(READ_PLATES),
            ),
        })
        .filter(|(_, value, known)| *known || *value > 0)
        .map(|(label, value, _)| FoundRow {
            label: t(label, None, None),
            value: fmt_number(value as f64),
            quiet: value == 0,
        })
        .collect()
}

/// The kind of shoot the photos look like, for an album that leaves it to
/// Conrod: the kind's id and "Looks like motorsport (87%)".
pub fn suggestion(album: Option<&Job>) -> Option<(String, String)> {
    let album = album?;
    let chosen = |kind: &Option<String>| kind.as_deref().is_some_and(|kind| !kind.is_empty());
    let left_to_us = album.scan_profile.as_deref() == Some("auto") || !chosen(&album.scan_profile);
    if !left_to_us || chosen(&album.shoot_type_accepted) {
        return None;
    }
    let id = album
        .shoot_type_suggested
        .clone()
        .filter(|id| !id.is_empty())?;
    let kind = ShootPreset::from_name(&id)
        .map_or_else(|| id.clone(), |preset| t(preset.label(), None, None));
    let words = match album.shoot_type_confidence {
        Some(sure) => t(
            "Looks like {type} ({percent}%)",
            Some(&[
                ("type", kind.to_lowercase()),
                ("percent", share_percent(sure).to_string()),
            ]),
            None,
        ),
        None => t(
            "Looks like {type}",
            Some(&[("type", kind.to_lowercase())]),
            None,
        ),
    };
    Some((id, words))
}

/// The steps that stopped by themselves, one line each: "Naming subjects
/// stopped: the model could not be loaded."
pub fn failed_lines(progress: &ScanProgress) -> Vec<String> {
    let workflow = scan_workflow(progress, None);
    progress
        .pipeline
        .stages
        .iter()
        .filter(|stage| {
            matches!(stage.status.as_deref(), Some("failed" | "error"))
                || stage.failed == Some(true)
        })
        .map(|stage| {
            let step = step_name_for_workflow(Some(&stage.id), StepMode::Import, &workflow);
            let reason = stage
                .error
                .as_deref()
                .or(stage.reason.as_deref())
                .map(crate::engine_text::engine_text_str)
                .unwrap_or_default();
            if reason.is_empty() {
                t("{step} stopped.", Some(&[("step", step)]), None)
            } else {
                t(
                    "{step} stopped: {reason}",
                    Some(&[("step", step), ("reason", reason)]),
                    None,
                )
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{ScanFound, ScanOverall, ScanPipeline};

    fn stage(id: &str, status: &str, done: i64, total: i64) -> PipelineStage {
        PipelineStage {
            id: id.into(),
            status: Some(status.into()),
            done,
            total,
            workers_total: 6,
            ..PipelineStage::default()
        }
    }

    fn run(stages: Vec<PipelineStage>, on: &str) -> ScanProgress {
        let (done, total) = stages
            .iter()
            .find(|stage| stage.id == on)
            .map_or((0, 0), |stage| (stage.done, stage.total));
        ScanProgress {
            job_id: 3,
            state: "running".into(),
            stage: on.into(),
            done,
            total,
            pipeline: ScanPipeline {
                stages,
                workers: Vec::new(),
            },
            ..ScanProgress::default()
        }
    }

    fn worker(stage: &str, index: i64, state: &str) -> PipelineWorker {
        PipelineWorker {
            stage: stage.into(),
            worker_index: index,
            state: state.into(),
            ..PipelineWorker::default()
        }
    }

    fn cull() -> ScanProgress {
        let mut progress = run(
            vec![
                stage("read", "done", 60, 60),
                stage("detect", "running", 35, 60),
                stage("sharpness", "running", 33, 60),
                stage("identify:ocr", "pending", 0, 0),
                stage("identify:decision", "pending", 0, 0),
                stage("identify:vision", "skipped", 0, 0),
                stage("group", "pending", 0, 60),
                stage("pick", "pending", 0, 60),
            ],
            "detect",
        );
        progress.pipeline.workers = vec![worker("detect", 0, "working")];
        progress
    }

    #[test]
    fn a_run_that_only_reads_has_the_steps_that_name() {
        let mut progress = run(
            vec![
                stage("read", "skipped", 0, 0),
                stage("detect", "skipped", 0, 0),
                stage("sharpness", "skipped", 0, 0),
                stage("identify:ocr", "running", 9, 60),
                stage("identify:decision", "skipped", 0, 0),
                stage("identify:vision", "skipped", 0, 0),
                stage("group", "skipped", 0, 0),
                stage("pick", "skipped", 0, 0),
            ],
            "identify:ocr",
        );
        progress.reading = true;
        let album = Job {
            identify_off: vec!["identify:decision".into(), "identify:vision".into()],
            identify_why: [
                ("identify:decision".to_string(), "lanes".to_string()),
                ("identify:vision".to_string(), "no_service".to_string()),
            ]
            .into(),
            ..Job::default()
        };
        let rows = step_rows(&progress, Some(&album));
        assert_eq!(
            rows.iter()
                .map(|row| (row.name.as_str(), row.count.as_str()))
                .collect::<Vec<_>>(),
            [
                ("Reading numbers", "9 of 60"),
                ("Spotting moments", "Off"),
                ("Naming subjects", "Off")
            ]
        );
        assert_eq!(
            header(&progress, Some(&album)).line,
            "Reading numbers · 9 of 60 subjects"
        );
        assert_eq!(
            off_words("identify:ocr", &progress, Some(&album)),
            None,
            "it runs"
        );
        assert_eq!(
            off_words("identify:decision", &progress, Some(&album)),
            Some(("This type of shoot does without it.".into(), false))
        );
        assert!(
            off_words("identify:vision", &progress, Some(&album))
                .unwrap()
                .1
        );
        let found: Vec<String> = found_rows(&progress, Some(&album))
            .into_iter()
            .map(|row| row.label)
            .collect();
        assert_eq!(found, ["Numbers", "Plates"]);
        // Only the moments are judged again.
        let mut judged = progress;
        judged.pipeline.stages[3] = stage("identify:ocr", "skipped", 0, 0);
        assert!(found_rows(&judged, None).is_empty());
        assert_eq!(
            waiting_header("Sunday").line,
            "Waiting for Sunday to be scanned"
        );
    }

    #[test]
    fn the_steps_stand_in_the_order_a_scan_does_them() {
        let rows = step_rows(&cull(), None);
        assert_eq!(
            rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
            [
                "Reading photos",
                "Finding subjects",
                "Checking sharpness",
                "Grouping bursts",
                "Picking keepers",
                "Reading numbers",
                "Spotting moments",
                "Naming subjects",
            ]
        );
        assert_eq!(
            rows.iter().map(|row| row.state).collect::<Vec<_>>(),
            [
                StepState::Done,
                StepState::Working,
                StepState::Working,
                StepState::Waiting,
                StepState::Waiting,
                StepState::Waiting,
                StepState::Waiting,
                StepState::Unneeded,
            ]
        );
        assert_eq!(rows[0].count, "60");
        assert_eq!(rows[1].count, "35 of 60");
        assert!((rows[1].share.unwrap() - 35.0 / 60.0).abs() < 1e-9);
        assert_eq!(rows[3].count, "", "a step that waits claims nothing");
        assert_eq!(rows[3].share, None);
    }

    #[test]
    fn a_step_left_out_says_whose_choice_it_was() {
        let progress = cull();
        let by_hand = Job {
            settings_json: Some(r#"{"native_stage_skip":["identify:vision"]}"#.into()),
            ..Job::default()
        };
        let by_settings = Job {
            identify_off: vec!["vision".into()],
            ..Job::default()
        };
        let state = |album| step_state("identify:vision", &progress, album);
        assert_eq!(state(Some(&by_hand)), StepState::Skipped);
        assert_eq!(state(Some(&by_settings)), StepState::Off);
        assert_eq!(state(None), StepState::Unneeded);
        assert!(step_actions("identify:vision", &progress, Some(&by_hand)).undo_skip);
        assert!(!step_actions("identify:vision", &progress, Some(&by_settings)).undo_skip);
    }

    #[test]
    fn the_working_step_says_who_works_and_how_fast() {
        assert_eq!(work_line((5, 6), 4.24), "5 of 6 workers · 4.2 a second");
        assert_eq!(work_line((6, 6), 0.14), "6 workers · one every 7.1 s");
        assert_eq!(work_line((1, 1), 0.0), "1 worker");
        // The photo steps' workers go from step to step: they are one crew,
        // told under the step the header names.
        let mut progress = cull();
        progress.pipeline.workers = vec![
            worker("read", 0, "working"),
            worker("detect", 1, "working"),
            worker("read", 2, "done"),
        ];
        let rows = step_rows(&progress, None);
        assert_eq!(rows[1].line, "2 of 3 workers");
        assert_eq!(rows[2].line, "");
        assert_eq!(crew("identify:ocr", &progress), (0, 6), "none out yet");
        assert_eq!(pace_words(12.4), "12 a second");
        assert_eq!(pace_words(0.005), "one every 3.3 min");
        assert_eq!(pace_words(f64::NAN), "");
    }

    #[test]
    fn a_run_that_waits_says_so_in_place_of_the_time_left() {
        let mut progress = cull();
        progress.stage = "identify:vision".into();
        progress.done = 35;
        progress.total = 63;
        progress.overall = ScanOverall {
            fraction: 0.5,
            eta_s: Some(360.0),
            eta_confident: false,
            ..ScanOverall::default()
        };
        assert_eq!(header(&progress, None).left, "roughly 6 min left");
        progress.waiting = Some(crate::types::ScanWaiting {
            service: "OpenCode".into(),
            reason: "slow_down".into(),
            until: 1_760_000_000.0,
        });
        let head = header(&progress, None);
        assert_eq!(head.line, "Naming subjects · 35 of 63 subjects");
        assert_eq!(head.left, "", "a time left is false while it waits");
        assert_eq!(
            head.waiting,
            "Waiting for OpenCode: it asked Conrod to slow down. Trying again at 08:54."
        );
        // Held by the photographer: the hold says so, not the service.
        progress.paused = true;
        let head = header(&progress, None);
        assert_eq!((head.waiting.as_str(), head.left.as_str()), ("", ""));
    }

    #[test]
    fn the_header_is_one_sentence_with_the_whole_runs_share() {
        let mut progress = cull();
        progress.overall = ScanOverall {
            fraction: 0.429,
            eta_s: Some(250.0),
            eta_confident: true,
            ..ScanOverall::default()
        };
        let head = header(&progress, None);
        assert_eq!(head.line, "Finding subjects · 35 of 60 photos");
        assert_eq!(
            (head.percent, head.left.as_str()),
            (Some(42), "about 4 min left")
        );
        assert!(!head.held);

        progress.paused = true;
        assert_eq!(
            header(&progress, None).line,
            "Pausing after what is in hand",
            "a worker still has a photo"
        );
        progress.pipeline.workers[0].state = "paused".into();
        let head = header(&progress, None);
        assert_eq!(head.line, "Paused · 35 of 60 photos");
        assert_eq!(head.left, "", "no time runs while nothing does");
        assert!(head.held && head.held_step.is_none());
    }

    #[test]
    fn a_paused_step_holds_the_run_only_when_nothing_else_goes_on() {
        let mut progress = run(
            vec![
                stage("identify:ocr", "paused", 3, 26),
                stage("identify:decision", "running", 10, 51),
            ],
            "identify:decision",
        );
        progress.pipeline.workers = vec![
            worker("identify:ocr", 0, "paused"),
            worker("identify:decision", 0, "working"),
        ];
        let head = header(&progress, None);
        assert!(!head.held);
        assert_eq!(head.line, "Spotting moments · 10 of 51 checks");
        progress.pipeline.workers[1].state = "done".into();
        let head = header(&progress, None);
        assert_eq!(head.line, "Reading numbers is paused");
        assert_eq!(head.held_step.as_deref(), Some("identify:ocr"));
        assert!(step_actions("identify:ocr", &progress, None).resume);
    }

    #[test]
    fn the_end_and_the_start_have_no_count() {
        let mut progress = cull();
        progress.finishing = true;
        assert_eq!(header(&progress, None).line, "Finishing up");
        progress.finishing = false;
        progress.state = "starting".into();
        assert_eq!(header(&progress, None).line, "Getting ready");
        let mut names = run(
            vec![stage("identify:vision", "running", 2, 26)],
            "identify:vision",
        );
        names.pipeline.workers = vec![worker("identify:vision", 0, "working")];
        assert_eq!(
            header(&names, None).line,
            "Naming subjects · 2 of 26 subjects"
        );
    }

    #[test]
    fn time_left_says_no_more_than_it_knows() {
        assert_eq!(time_left(None, true), "");
        assert_eq!(time_left(Some(-1.0), true), "");
        assert_eq!(time_left(Some(20.0), true), "less than a minute left");
        assert_eq!(time_left(Some(50.0), true), "about 1 min left");
        assert_eq!(time_left(Some(17.4 * 60.0), true), "about 17 min left");
        assert_eq!(time_left(Some(17.4 * 60.0), false), "roughly 15 min left");
        assert_eq!(time_left(Some(7.0 * 60.0), false), "roughly 7 min left");
        assert_eq!(time_left(Some(3600.0), true), "about 1 h left");
        assert_eq!(time_left(Some(82.0 * 60.0), true), "about 1 h 20 min left");
        assert_eq!(share_percent(0.999), 99);
        assert_eq!(share_percent(1.0), 100);
        assert_eq!(share_percent(0.29), 29);
        assert_eq!(share_percent(f64::NAN), 0);
    }

    #[test]
    fn only_steps_the_rest_can_do_without_are_skipped() {
        for id in ["read", "detect", "sharpness"] {
            assert_eq!(skip_words(id), None);
        }
        let progress = cull();
        let detect = step_actions("detect", &progress, None);
        assert!(detect.pause && !detect.skip && !detect.resume);
        let numbers = step_actions("identify:ocr", &progress, None);
        assert!(numbers.skip && !numbers.pause);
        for id in STEPS {
            assert!(!step_purpose(id).is_empty());
            for words in [Some(step_purpose(id)), skip_words(id)]
                .into_iter()
                .flatten()
            {
                for jargon in ["OCR", "VLM", "Decision", "pipeline", "frame"] {
                    assert!(!words.contains(jargon), "{id}: {words}");
                }
            }
        }
        let mut held = cull();
        held.paused = true;
        assert!(
            !step_actions("detect", &held, None).resume,
            "the header's to end"
        );
    }

    #[test]
    fn models_and_devices_go_by_plain_names() {
        assert_eq!(model_words("yolo11s-960.onnx"), "yolo11s-960");
        assert_eq!(device_words("WebGPU"), "Graphics card");
        assert_eq!(device_words("DirectML"), "Graphics card");
        assert_eq!(device_words("CPU"), "Processor");
        assert_eq!(device_words("cloud"), "Online service");
        assert_eq!(device_words("NPU"), "NPU");
        assert_eq!(device_words(""), "");
    }

    #[test]
    fn the_photo_steps_share_their_workers_and_the_others_have_their_own() {
        let mut progress = cull();
        progress.pipeline.workers = vec![
            worker("sharpness", 1, "working"),
            worker("read", 0, "done"),
            worker("identify:ocr", 0, "working"),
        ];
        progress.pipeline.workers[0].step = Some("sharpness".into());
        progress.pipeline.workers[0].ms_in_step = 420.0;
        progress.pipeline.workers[0].file = Some("A.CR3".into());
        let rows = worker_rows("detect", &progress);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].number, rows[0].words.as_str()), (1, "Ready"));
        assert_eq!(
            (rows[1].words.as_str(), rows[1].time.as_str()),
            ("Checking sharpness", "0.4 s")
        );
        assert_eq!(worker_rows("identify:ocr", &progress).len(), 1);
        assert!(worker_rows("group", &progress).is_empty());
        assert_eq!(seconds_words(12_900.0), "12 s");
        assert_eq!(seconds_words(250_000.0), "4 min");
    }

    #[test]
    fn a_worker_count_is_changed_for_the_next_scan_within_its_limits() {
        let pool = |current: i64, max: i64| WorkerLimit {
            current,
            min: 1,
            max,
            ..WorkerLimit::default()
        };
        let mut limits = WorkerLimits {
            cull: pool(6, 7),
            decision: pool(1, 4),
            ..WorkerLimits::default()
        };
        assert_eq!(workers_set("sharpness", &limits), Some((6, true, true)));
        assert_eq!(step_workers("detect", &mut limits, 1), Some(("workers", 7)));
        assert_eq!(workers_set("read", &limits), Some((7, true, false)));
        assert_eq!(step_workers("read", &mut limits, 1), None);
        assert_eq!(step_workers("identify:decision", &mut limits, -1), None);
        assert_eq!(
            workers_set("group", &limits),
            None,
            "it has none of its own"
        );
        assert_eq!(
            workers_set("identify:vision", &limits),
            None,
            "not known yet"
        );
        assert_eq!(workers_note(6, 6), "");
        assert_eq!(
            workers_note(7, 6),
            "This scan goes on with 6. The next one takes 7."
        );
    }

    fn album(status: JobStatus, done: i64) -> JobState {
        JobState {
            id: 3,
            label: "Sunday".into(),
            status,
            activity: None,
            photos: 60,
            done,
            total: 60,
            percent: None,
            stage: String::new(),
            eta: String::new(),
            waiting: String::new(),
            queue_position: None,
            locked: false,
            errors: 0,
        }
    }

    fn acts(notice: &Notice) -> Vec<&str> {
        notice.acts.iter().map(|act| act.id).collect()
    }

    #[test]
    fn a_rescan_counts_its_photos_and_says_when_it_wraps_up() {
        let mut state = album(JobStatus::Running, 12);
        state.activity = Some(Activity::Operation("Rescanning".into()));
        state.percent = Some(20);
        state.eta = "about 1 min left".into();
        let head = again_header(&state);
        assert_eq!(head.line, "Checking every photo again · 12 of 60 photos");
        assert_eq!(
            (head.percent, head.left.as_str()),
            (Some(20), "about 1 min left")
        );
        state.done = 60;
        assert_eq!(again_header(&state).line, "Finishing up");
        state.activity = Some(Activity::Operation("Re-scoring".into()));
        (state.done, state.total, state.percent) = (0, 0, None);
        assert_eq!(again_header(&state).line, "Working out the stars again");
    }

    #[test]
    fn a_finished_scan_says_how_many_subjects_identify_left_out() {
        let status = serde_json::from_value(serde_json::json!({"identify_skipped":2})).unwrap();
        let said = notice(&album(JobStatus::Done, 60), None, Some(&status), None);
        assert_eq!(said.line, "Scanned · 60 photos · 2 subjects not read");
        // What a stopped run did not reach was not left out.
        let said = notice(&album(JobStatus::Stopped, 35), None, Some(&status), None);
        assert_eq!(said.line, "Stopped · 35 of 60 photos");
    }

    #[test]
    fn a_notice_says_where_the_album_stands_and_what_can_be_done() {
        let mut waiting = album(JobStatus::Queued, 0);
        waiting.queue_position = Some(2);
        let said = notice(&waiting, None, None, None);
        assert_eq!(said.title, "Number 2 in line");
        assert_eq!(acts(&said), ["unqueue"]);
        let first = ScanStatus {
            queue_position: Some(1),
            ..ScanStatus::default()
        };
        assert_eq!(
            notice(&waiting, None, Some(&first), None).title,
            "Next in line"
        );

        let resumes = ScanStatus {
            resume_stage: Some("scan".into()),
            ..ScanStatus::default()
        };
        let said = notice(&album(JobStatus::Stopped, 35), None, Some(&resumes), None);
        assert_eq!(said.line, "Stopped · 35 of 60 photos");
        assert_eq!(
            said.note,
            "What was found so far is kept. Resume goes on with reading photos."
        );
        assert_eq!(acts(&said), ["scan", "review"]);
        assert_eq!(
            acts(&notice(&album(JobStatus::Stopped, 0), None, None, None)),
            ["scan"],
            "nothing to review yet"
        );

        assert_eq!(
            acts(&notice(&album(JobStatus::Done, 60), None, None, None)),
            ["review"]
        );
        let errors = ScanStatus {
            errors: 2,
            error_samples: vec!["A.CR3: not a photo".into()],
            ..ScanStatus::default()
        };
        let said = notice(&album(JobStatus::Done, 60), None, Some(&errors), None);
        assert_eq!(said.title, "2 photos could not be read");
        assert_eq!(
            said.note,
            "A.CR3: not a photo\nThe others are ready to review."
        );
        assert_eq!(acts(&said), ["review", "scan"]);

        let said = notice(&album(JobStatus::Idle, 0), None, None, None);
        assert_eq!(
            (said.title.as_str(), acts(&said)),
            ("Not scanned yet", vec!["scan"])
        );
        for status in [
            JobStatus::Queued,
            JobStatus::Stopped,
            JobStatus::Done,
            JobStatus::Error,
        ] {
            let said = notice(&album(status, 10), None, None, None);
            assert!(!said.title.is_empty() && !said.line.is_empty() && !said.acts.is_empty());
            assert!(said.acts.iter().filter(|act| act.main).count() <= 1);
        }
    }

    #[test]
    fn a_figure_comes_with_the_step_that_fills_it() {
        let mut progress = cull();
        progress.found = ScanFound {
            cars: 41,
            people: 0,
            ..ScanFound::default()
        };
        let rows = found_rows(&progress, None);
        let value = |label: &str| {
            rows.iter()
                .find(|row| row.label == label)
                .map(|row| row.value.as_str())
        };
        assert_eq!(value("Vehicles"), Some("41"));
        assert_eq!(value("People"), Some("0"), "looked for and not there");
        assert_eq!(value("Bursts"), None);
        assert_eq!(value("Numbers"), None);
        progress.pipeline.stages[6] = stage("group", "done", 60, 60);
        assert_eq!(found_rows(&progress, None)[3].value, "0");
    }

    #[test]
    fn a_shoot_type_is_suggested_only_while_the_album_has_none() {
        let album = |profile: Option<&str>, accepted: Option<&str>| Job {
            scan_profile: profile.map(Into::into),
            shoot_type_suggested: Some("motorsport".into()),
            shoot_type_confidence: Some(0.87),
            shoot_type_accepted: accepted.map(Into::into),
            ..Job::default()
        };
        let (id, words) = suggestion(Some(&album(Some("auto"), None))).unwrap();
        assert_eq!(
            (id.as_str(), words.as_str()),
            ("motorsport", "Looks like motorsport (87%)")
        );
        assert!(suggestion(Some(&album(None, None))).is_some());
        assert_eq!(suggestion(Some(&album(Some("bird"), None))), None);
        assert_eq!(
            suggestion(Some(&album(Some("auto"), Some("motorsport")))),
            None
        );
        assert_eq!(suggestion(Some(&Job::default())), None);
        assert_eq!(suggestion(None), None);
    }

    #[test]
    fn a_step_that_stopped_gives_its_reason() {
        let mut progress = cull();
        progress.pipeline.stages[5].status = Some("failed".into());
        assert_eq!(failed_lines(&progress), ["Naming subjects stopped."]);
        progress.pipeline.stages[5].error = Some("The model could not be loaded.".into());
        assert_eq!(
            failed_lines(&progress),
            ["Naming subjects stopped: The model could not be loaded."]
        );
    }

    #[test]
    fn dealership_workflow_rail_lists_only_its_six_steps_and_dealership_found_rows() {
        let mut progress = run(
            vec![
                stage("read", "done", 24, 24),
                stage("sharpness", "done", 24, 24),
                stage("tag_angles", "running", 12, 24),
                stage("read_plates", "pending", 0, 0),
                stage("group", "pending", 0, 24),
                stage("pick", "pending", 0, 24),
            ],
            "tag_angles",
        );
        progress.workflow_id = Some("dealership".into());
        progress.found = ScanFound {
            cars: 9,
            people: 2,
            numbers: 4,
            soft: 3,
            tagged_angles: 10,
            needs_check: 2,
            plates_visible: 5,
            angle_groups: 6,
            keepers: 6,
            ..ScanFound::default()
        };
        let album = Job {
            scan_profile: Some("auto-dealer".into()),
            ..Job::default()
        };
        let rows = step_rows(&progress, Some(&album));
        let ids: Vec<&str> = rows.iter().map(|row| row.id).collect();
        assert_eq!(
            ids,
            [
                "read",
                "sharpness",
                "tag_angles",
                "read_plates",
                "group",
                "pick",
            ]
        );
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Reading photos",
                "Checking sharpness",
                "Tagging angles & sides",
                "Reading plates",
                "Grouping angles",
                "Picking keepers",
            ]
        );
        assert!(rows[2].experimental, "tag_angles is marked experimental");
        assert!(!rows[0].experimental && !rows[3].experimental);
        for banned in [
            "Finding subjects",
            "Reading numbers",
            "Spotting moments",
            "Naming subjects",
        ] {
            assert!(!names.contains(&banned), "dealership leaked {banned}");
        }
        assert!(step_purpose("tag_angles").contains("Experimental"));
        for id in [TAG_ANGLES, READ_PLATES] {
            assert!(!step_purpose(id).is_empty());
            assert!(skip_words(id).is_some());
            for words in [Some(step_purpose(id)), skip_words(id)]
                .into_iter()
                .flatten()
            {
                for jargon in ["OCR", "VLM", "Decision", "pipeline", "frame"] {
                    assert!(!words.contains(jargon), "{id}: {words}");
                }
            }
        }
        assert_eq!(
            header(&progress, Some(&album)).line,
            "Tagging angles & sides · 12 of 24 photos"
        );
        let found = found_rows(&progress, Some(&album));
        let labels: Vec<&str> = found.iter().map(|row| row.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Tagged angles",
                "Needs check",
                "Soft photos",
                "Angle groups",
                "Keepers",
                "Plates visible",
            ]
        );
        for banned in ["Vehicles", "People", "Numbers", "Bursts"] {
            assert!(
                !labels.contains(&banned),
                "dealership found leaked {banned}"
            );
        }
        // Without album row, workflow_id alone still drives the dealership rail.
        assert_eq!(
            step_rows(&progress, None)
                .iter()
                .map(|row| row.id)
                .collect::<Vec<_>>(),
            ids
        );
        // Switching use_dealer_tagger off removes tag_angles and read_plates.
        let no_tagger = Job {
            scan_profile: Some("auto-dealer".into()),
            settings_json: Some(r#"{"use_dealer_tagger":false}"#.into()),
            ..Job::default()
        };
        assert_eq!(
            step_rows(&progress, Some(&no_tagger))
                .iter()
                .map(|row| row.id)
                .collect::<Vec<_>>(),
            ["read", "sharpness", "group", "pick"]
        );
        // Worker words cover dealership steps.
        let mut w = worker(TAG_ANGLES, 0, "working");
        w.step = Some(TAG_ANGLES.into());
        assert_eq!(worker_words(&w), "Tagging angle");
        w.step = Some(READ_PLATES.into());
        assert_eq!(worker_words(&w), "Reading plate");
    }
}
