//! The Identify page (`--page identify`), split lane L48a.
//!
//! It draws the hero (album, one sentence, the vision-off reason, the shared-card
//! note, the state and its actions, the overall bar, the run's counts), the step
//! strip, the stage holds, the identify summary, the recent strip and the grid
//! of identify worker lanes. The Details fold (flowchart, one lane's detail,
//! the Decider lane and the local-model seats) is the handoff with L47c / L48b.
//!
//! Every decision comes from the ported conrod-view modules: `ingest_phase`
//! names the phase, `identify_eta`/`hero_sentence` produce the header's time and
//! sentence, `worker_lanes`/`visible_worker_lanes`/`worker_grid_mode` pick the
//! cards, `identify_flow` owns the card's words, and `vision` says why the model
//! is not asked. `useIdentifyProgress`'s bounded per-album cache is
//! `progress_cache::remember_progress` over the identify payload, with
//! `with_eta_sample` accumulating the pace the ETA reads.
//!
//! `--state` opens a fixed fixture (for a snapshot): `idle`, `running` (the
//! default), `vision-off`, `done`, `stopped`, `error`, `many` or `filtered`.
//! With no `--state` the page follows the engine's `IdentifyLive` and
//! `DeciderLive` globals.

use std::cell::{Cell, RefCell};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use conrod_view::decider::decider_for_job;
use conrod_view::engine_text::engine_text_str;
use conrod_view::entry_check::vehicle_name;
use conrod_view::identify_flow::{
    action_label, confidence_percent, confidence_tone, display_path, elapsed, file_name, hash,
    progress_percent, source_label, visible_worker_lanes, vision_off_reason, worker_grid_mode,
    worker_lanes, GridDensity, WorkerLane,
};
use conrod_view::ingest::{identify_eta, ingest_phase, with_eta_sample, IngestMode};
use conrod_view::progress_cache::{remember_progress, PROGRESS_KEEP};
use conrod_view::progress_words::{
    hero_sentence, left_words, photo_steps, status_word, step_name, step_strip_states, PhotoNode,
    StepMode,
};
use conrod_view::scan::eta_label;
use conrod_view::stage_state::{
    continue_reading_label, parked_stage_ids, skip_button_label, skip_header_note, skipped_chip,
    skipped_stage_ids, stage_name,
};
use conrod_view::subjects::VEHICLES;
use conrod_view::surface::skip_consequence;
use conrod_view::types::{
    DeciderAsk, DeciderBar, DeciderCurrent, DeciderLive as DeciderSnapshot, DeciderResult,
    DeciderSaid, IdentifyItem as IdentifyItemView, IdentifyLive as IdentifySnapshot, IdentifyPhase,
    Job,
};
use conrod_view::vision::{vision_header, vision_lane_words};

use super::identify_detail;
use crate::bridge::exec::Exec;
use crate::models::{kept, kept_by, kept_list};
use crate::{
    App, AppState, DeciderLive as DeciderFeed, IdentifyDetailState, IdentifyFieldRow,
    IdentifyFoundRow, IdentifyHoldRow, IdentifyLaneRow, IdentifyLive as IdentifyFeed,
    IdentifyState, IdentifyStepRow, IdentifyStripRow, Shell, Status,
};

const LANE_PX: u32 = 640;
const STRIP_PX: u32 = 320;

thread_local! {
    /// The decoders behind the lane and strip pictures. One per window; a new
    /// window replaces (and joins) the old one.
    static PICTURES: RefCell<Option<Arc<crate::images::ThumbService>>> =
        const { RefCell::new(None) };
    /// The snapshot the page last drew: a local control (density, overflow,
    /// the filter's Clear) re-runs the same view over it, as React re-renders
    /// on its own state.
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
    /// The album the live run belongs to, as the engine's `bootstrap` reports
    /// it: its stored stage controls (`native_stage_pause` /
    /// `native_stage_skip`) are where the holds come from. A fixture sets it
    /// from its own job; a live page refetches it when the job changes and
    /// after every stage command.
    static ALBUM_JOB: RefCell<Option<Job>> = const { RefCell::new(None) };
    /// The command pool the page's controls send through, kept where an
    /// engine reply (which must be `Send`) can reach it without capturing it.
    static ACTION_EXEC: RefCell<Option<Rc<RefCell<Option<Exec>>>>> = const { RefCell::new(None) };
    /// The repeating timer mirroring `IdentifyLive` / `DeciderLive`.
    static FOLLOW_TIMER: RefCell<Option<slint::Timer>> = const { RefCell::new(None) };
    /// The repeating timer retrying missing lane/strip/detail pictures.
    static RETRY_TIMER: RefCell<Option<slint::Timer>> = const { RefCell::new(None) };
}

#[derive(Clone)]
struct Shown {
    live: IdentifySnapshot,
    decider: Option<DeciderSnapshot>,
    album: String,
    identifying: bool,
    now: f64,
}

/// Redraw the page from the last snapshot, with the current local state.
fn redraw(app: &App) {
    let shown = SHOWN.with(|slot| slot.borrow().clone());
    if let Some(shown) = shown {
        let paused = app.global::<IdentifyState>().get_paused();
        apply(
            app,
            Some(&shown.live),
            shown.decider.as_ref(),
            paused,
            &shown.album,
            shown.identifying,
            shown.now,
        );
    }
}

/// The snapshot the page last drew: the Details reads it to resolve a pick,
/// and the source strip can ring the picked subject.
pub(crate) fn shown_live() -> Option<IdentifySnapshot> {
    SHOWN.with(|slot| slot.borrow().as_ref().map(|shown| shown.live.clone()))
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn translate(text: &str) -> String {
    conrod_view::i18n::t(text, None, None)
}

fn t(text: &str, pairs: &[(&str, String)]) -> String {
    conrod_view::i18n::t(text, Some(pairs), None)
}

/// Install the fixture or wire the page. `state` is `--state`, `mock` is
/// the caller's `--mock` flag.
///
/// The fixture is seeded only on a mock run or under an explicit `--state`.
/// A live run (`state` unset, not mock) starts idle -- "no identification
/// is running" -- and lets the live feed fill the page: seeding the fixture
/// there drew the invented album and subjects over the real library, and
/// the feed's early return on an idle snapshot never cleared it. No
/// `conrod-mock` picture is requested on that path.
pub fn install(
    app: &App,
    state: Option<&str>,
    mock: bool,
    exec: Rc<RefCell<Option<Exec>>>,
) {
    wire(app, exec.clone());
    install_pictures(app);
    crate::screens::identify_detail::install(app, exec, state.is_some());
    {
        let global = app.global::<IdentifyState>();
        global.set_filter("".into());
        global.set_show_all(false);
        global.set_density("auto".into());
    }
    if !mock && state.is_none() {
        show_idle(app);
        follow_live(app);
        return;
    }
    let name = state.unwrap_or("running");
    let fixture = Fixture::of(name);
    app.global::<IdentifyState>()
        .set_filter(fixture.filter.clone().into());
    ALBUM_JOB.with(|slot| *slot.borrow_mut() = fixture.job.clone());
    let identifying = fixture
        .live
        .as_ref()
        .map(|live| live.state == "running")
        .unwrap_or(false);
    match fixture.live.as_ref() {
        Some(live) => apply(
            app,
            Some(live),
            fixture.decider.as_ref(),
            fixture.paused,
            &fixture.album,
            identifying,
            0.0,
        ),
        None => {
            show_idle(app);
            if let Some(job) = fixture.job.as_ref() {
                idle_reason(app, job);
            }
        }
    }
    if state.is_none() {
        follow_live(app);
    } else if fixture.live.is_some() {
        // The Details fold is open in the running fixture, as the React
        // baseline that first shot was compared against has it open (the
        // L70pre shot used the closed fold and hid the whole fold body).
        // `-details` also picks the newest finished subject, so its page
        // draws with the decider lane and the seats. A live page (no
        // `--state`) keeps React's closed default; `apply` never opens it.
        if name == "running" || name.ends_with("-details") {
            app.global::<IdentifyState>().set_details_open(true);
        }
        if name.ends_with("-details") {
            crate::screens::identify_detail::pick_subject(app, 9000);
            redraw(app);
        }
        if has_missing_pictures(app)
            && RETRY_TIMER.with(|slot| slot.borrow().as_ref().is_none_or(|t| !t.running()))
        {
            retry_pictures(app);
        }
    }
}

fn show_idle(app: &App) {
    let state = app.global::<IdentifyState>();
    state.set_mode("idle".into());
    state.set_idle_title(translate("No identification is running").into());
    state.set_idle_note(
        t(
            "Start one from an album with {action}, or watch a finished one from Review.",
            &[("action", translate("Identify"))],
        )
        .into(),
    );
    state.set_idle_action(translate("Back to review").into());
    state.set_idle_kind("".into());
}

/// An album that runs no identify stage has nothing to show here, and the
/// page says so instead of the plain "no identification is running".
fn show_stages_off(app: &App) {
    let state = app.global::<IdentifyState>();
    state.set_idle_title(translate("All identify stages are off").into());
    state.set_idle_note(
        translate(
            "Turn one on in Settings \u{2192} Workflow, or in this album's Shoot settings.",
        )
        .into(),
    );
    state.set_idle_action(translate("Open Workflow settings").into());
    state.set_idle_kind("stages-off".into());
}

/// The idle page's words for this album: every stage off says so, and the
/// plain words come back once one is on again. A page that is not idle is
/// left alone.
fn idle_reason(app: &App, job: &conrod_view::types::Job) {
    let state = app.global::<IdentifyState>();
    if state.get_mode() != "idle" {
        return;
    }
    if job.identify_off.len() >= 3 {
        show_stages_off(app);
    } else if state.get_idle_kind() == "stages-off" {
        show_idle(app);
    }
}

thread_local! {
    /// When the idle page last asked the engine which stages the album runs.
    static IDLE_ASKED: RefCell<Option<(i64, std::time::Instant)>> = const { RefCell::new(None) };
}

/// While the page is idle, keep its reason current: an album with every
/// stage off says so, and says nothing once one is back on. One question to
/// the engine every few seconds, and at once for a new album.
fn idle_check(app: &App) {
    if app.global::<IdentifyState>().get_mode() != "idle" {
        return;
    }
    let job = shown_job_id(app);
    if job < 0 {
        return;
    }
    let due = IDLE_ASKED.with(|slot| {
        let mut slot = slot.borrow_mut();
        let due = match *slot {
            Some((asked, when)) => asked != job || when.elapsed() > Duration::from_secs(3),
            None => true,
        };
        if due {
            *slot = Some((job, std::time::Instant::now()));
        }
        due
    });
    if due {
        refresh_album_job(app);
    }
}

// ---- the fixture -------------------------------------------------------

struct Fixture {
    live: Option<IdentifySnapshot>,
    decider: Option<DeciderSnapshot>,
    album: String,
    paused: bool,
    filter: String,
    /// The album as `bootstrap` would report it, for the holds a fixture
    /// with parked or skipped stages draws.
    job: Option<Job>,
}

fn mock_picture(kind: &str, id: i64) -> String {
    std::env::temp_dir()
        .join("conrod-mock")
        .join("images")
        .join(format!("{kind}-{id}.jpg"))
        .to_string_lossy()
        .into_owned()
}

/// One invented subject, shaped like the browser mock's: the first few cars
/// answered, the rest still being read.
fn fixture_item(k: usize, stage: &str, worker: Option<i64>) -> IdentifyItemView {
    let (make, model, colour, team, no, plate) =
        crate::bridge::mock::FIXTURE_SUBJECTS[k % crate::bridge::mock::FIXTURE_SUBJECTS.len()];
    let answered = stage == "done";
    let lines = match stage {
        "read" => 1,
        "crop" => 2,
        "vision" => 3,
        _ => 4,
    };
    let question = if stage == "vision" {
        "reading the number and make"
    } else {
        "queued"
    };
    let trace = vec![
        format!(
            "read {}{:04}.CR3 · RAW preview 1920 px",
            crate::bridge::mock::FIXTURE_FRAME_PREFIX,
            k + 1
        ),
        format!("crop subject · {model}"),
        format!("vlm 1 ask(s): {question}"),
        format!("entry list: 26 candidates · best match #{no}"),
    ];
    IdentifyItemView {
        detection_id: 9000 + k as i64,
        image_id: 1000 + k as i64,
        path: format!(
            "/photos/meet/{}{:04}.CR3",
            crate::bridge::mock::FIXTURE_FRAME_PREFIX,
            k + 1
        ),
        thumb_path: Some(mock_picture("thumb", 1000 + k as i64)),
        preview_path: Some(mock_picture("view", 1000 + k as i64)),
        crop_path: Some(mock_picture("crop", 1000 + k as i64)),
        stage: stage.into(),
        prompt: Some(
            "You are reading one subject. Read the race number from the windscreen or side window first, then the door board. Take the make and model from badges or the body shape, and the team from the livery."
                .into(),
        ),
        reply: answered.then(|| {
            serde_json::json!({
                "number": no, "make": make, "model": model, "colour": colour,
                "team": team, "plate": plate,
            })
        }),
        trace: trace.into_iter().take(lines).collect(),
        number: answered.then(|| no.to_string()),
        number_source: Some(if k % 5 == 0 { "ocr+entry".into() } else { "vlm".into() }),
        number_conf: Some(0.62 + ((k * 7) % 36) as f64 / 100.0),
        plate: answered.then(|| plate.to_string()),
        make: answered.then(|| make.to_string()),
        model: answered.then(|| model.to_string()),
        team: answered.then(|| team.to_string()),
        colour: answered.then(|| colour.to_string()),
        worker,
        entry: answered.then(|| if k % 4 == 0 { "not_listed" } else { "confirmed" }.to_string()),
        action: if k % 4 == 0 {
            vec!["dust".into()]
        } else if k % 7 == 0 {
            vec!["airborne".into(), "tyre_smoke".into()]
        } else {
            Vec::new()
        },
        failures: Vec::new(),
        ms: Some(1200.0 + ((k * 37) % 900) as f64),
        at: Some((k as f64 + 1.0) * 2.0),
    }
}

impl Fixture {
    fn of(name: &str) -> Fixture {
        let album = crate::bridge::mock::FIXTURE_ALBUM_CHALLENGE.to_string();
        let mut live = IdentifySnapshot {
            job_id: 1,
            state: "running".into(),
            done: 4,
            total: 12,
            elapsed_ms: Some(48_000.0),
            stage: "vision".into(),
            model: Some("qwen2.5vl:7b".into()),
            workers: Some(3),
            ..Default::default()
        };
        live.active = vec![
            fixture_item(3, "read", Some(0)),
            fixture_item(4, "crop", Some(1)),
            fixture_item(5, "vision", Some(2)),
        ];
        live.current = Some(live.active[0].clone());
        live.recent = (0..4)
            .map(|k| fixture_item(k, "done", Some((k % 3) as i64)))
            .collect();
        let mut fixture = Fixture {
            live: Some(live),
            decider: Some(DeciderSnapshot {
                state: "running".into(),
                busy: 1,
                done: 18,
                capacity: 1,
                avg_ms: Some(820.0),
                model: Some("Conrod Decider".into()),
                device: Some("RTX 3070 Ti".into()),
                current: Some(DeciderCurrent {
                    label: format!("{}0006.CR3", crate::bridge::mock::FIXTURE_FRAME_PREFIX).into(),
                    thumb: Some(mock_picture("view", 1005)),
                    queued: false,
                    elapsed_ms: 640.0,
                    asking: vec![DeciderAsk {
                        id: "m_wheel_lift".into(),
                        kind: "noul".into(),
                        text: "Is a wheel off the ground?".into(),
                        options: 2,
                    }],
                }),
                recent: vec![DeciderResult {
                    label: format!("{}0005.CR3", crate::bridge::mock::FIXTURE_FRAME_PREFIX).into(),
                    thumb: Some(mock_picture("view", 1004)),
                    ms: 820.0,
                    tokens: 244,
                    ok: true,
                    says: vec![
                        DeciderSaid {
                            id: "m_wheel_lift".into(),
                            kind: "noul".into(),
                            text: "Is a wheel off the ground?".into(),
                            label: "yes".into(),
                            p: 0.91,
                            bars: vec![
                                DeciderBar {
                                    label: "yes".into(),
                                    probability: 0.91,
                                },
                                DeciderBar {
                                    label: "no".into(),
                                    probability: 0.09,
                                },
                            ],
                        },
                        DeciderSaid {
                            id: "m_panning".into(),
                            kind: "pan".into(),
                            text: "Is the car panning?".into(),
                            label: "sharp".into(),
                            p: 0.72,
                            bars: vec![
                                DeciderBar {
                                    label: "sharp".into(),
                                    probability: 0.72,
                                },
                                DeciderBar {
                                    label: "pan".into(),
                                    probability: 0.28,
                                },
                            ],
                        },
                    ],
                }],
                ..Default::default()
            }),
            album,
            paused: false,
            filter: String::new(),
            job: None,
        };
        match name {
            "idle" => {
                fixture.live = None;
                fixture.decider = None;
            }
            "stages-off" => {
                fixture.live = None;
                fixture.decider = None;
                fixture.job = Some(Job {
                    id: 1,
                    label: crate::bridge::mock::FIXTURE_ALBUM_CHALLENGE.into(),
                    identify_off: vec!["ocr".into(), "decision".into(), "vision".into()],
                    ..Default::default()
                });
            }
            "vision-off" => {
                if let Some(live) = fixture.live.as_mut() {
                    live.vision_off_reason = Some("settings".into());
                    live.model = None;
                }
            }
            "done" => {
                if let Some(live) = fixture.live.as_mut() {
                    live.state = "done".into();
                    live.done = 12;
                    live.stage = "done".into();
                    live.active.clear();
                    live.current = None;
                    live.recent = (0..12)
                        .rev()
                        .map(|k| fixture_item(k, "done", None))
                        .collect();
                    live.phase = Some(IdentifyPhase {
                        name: "peaks".into(),
                        done: 12,
                        total: 12,
                        state: "done".into(),
                    });
                    live.phase_seen = Some(12);
                    live.phase_done = Some(12);
                }
            }
            "stopped" => {
                if let Some(live) = fixture.live.as_mut() {
                    live.state = "stopped".into();
                    live.done = 7;
                    live.active.clear();
                    live.current = None;
                    live.recent = (0..7)
                        .rev()
                        .map(|k| fixture_item(k, "done", None))
                        .collect();
                    live.resume_stage = Some("identify:vision".into());
                }
            }
            "error" => {
                if let Some(live) = fixture.live.as_mut() {
                    live.state = "error".into();
                    live.errors = vec!["The vision model could not be loaded.".into()];
                }
            }
            "many" => {
                if let Some(live) = fixture.live.as_mut() {
                    live.workers = Some(10);
                    live.active = (0..10)
                        .map(|k| fixture_item(k, "vision", Some(k as i64)))
                        .collect();
                    live.current = live.active.first().cloned();
                    live.done = 10;
                    live.total = 20;
                }
            }
            "filtered" => {
                fixture.filter = "vision".to_string();
            }
            "holds" => {
                fixture.job = Some(Job {
                    id: 1,
                    label: crate::bridge::mock::FIXTURE_ALBUM_CHALLENGE.into(),
                    settings_json: Some(
                        r#"{"native_stage_pause":["identify:vision"],"native_stage_skip":["identify:ocr"]}"#
                            .into(),
                    ),
                    ..Default::default()
                });
            }
            _ => {}
        }
        fixture
    }
}

// ---- the live feed -----------------------------------------------------

fn optional(text: slint::SharedString) -> Option<String> {
    (!text.is_empty()).then(|| text.to_string())
}

fn item_from_feed(item: &crate::IdentifyItem) -> IdentifyItemView {
    IdentifyItemView {
        detection_id: item.detection_id as i64,
        image_id: item.image_id as i64,
        path: item.path.to_string(),
        thumb_path: optional(item.thumb_path.clone()),
        preview_path: optional(item.preview_path.clone()),
        crop_path: optional(item.crop_path.clone()),
        stage: item.stage.to_string(),
        prompt: optional(item.prompt.clone()),
        reply: serde_json::from_str(&item.reply).ok(),
        trace: item.trace.iter().map(|line| line.to_string()).collect(),
        number: optional(item.number.clone()),
        number_source: optional(item.number_source.clone()),
        number_conf: (item.number_conf >= 0.0).then_some(item.number_conf as f64),
        plate: optional(item.plate.clone()),
        make: optional(item.make.clone()),
        model: optional(item.model.clone()),
        team: optional(item.team.clone()),
        colour: optional(item.colour.clone()),
        worker: Some(item.worker as i64),
        action: item.action.iter().map(|tag| tag.to_string()).collect(),
        entry: optional(item.entry.clone()),
        failures: item.failures.iter().map(|line| line.to_string()).collect(),
        ms: Some(item.ms as f64),
        at: Some(item.at as f64),
    }
}

fn identify_from_feed(feed: &IdentifyFeed) -> IdentifySnapshot {
    let phase = feed.get_phase();
    IdentifySnapshot {
        job_id: feed.get_job_id() as i64,
        state: feed.get_state().to_string(),
        done: feed.get_done() as i64,
        total: feed.get_total() as i64,
        started_at: (feed.get_started_at() > 0.0).then_some(feed.get_started_at() as f64),
        elapsed_ms: Some(feed.get_elapsed_ms() as f64),
        stage: feed.get_stage().to_string(),
        phase: feed.get_has_phase().then(|| IdentifyPhase {
            name: phase.name.to_string(),
            done: phase.done as i64,
            total: phase.total as i64,
            state: phase.state.to_string(),
        }),
        model: optional(feed.get_model()),
        vision_off_reason: optional(feed.get_vision_off_reason()),
        note: optional(feed.get_note()),
        resume_stage: optional(feed.get_resume_stage()),
        workers: (feed.get_workers() > 0).then_some(feed.get_workers() as i64),
        current: feed
            .get_has_current()
            .then(|| item_from_feed(&feed.get_current())),
        active: feed
            .get_active()
            .iter()
            .map(|item| item_from_feed(&item))
            .collect(),
        recent: feed
            .get_recent()
            .iter()
            .map(|item| item_from_feed(&item))
            .collect(),
        errors: feed
            .get_errors()
            .iter()
            .map(|line| line.to_string())
            .collect(),
        ..Default::default()
    }
}

fn decider_from_feed(feed: &DeciderFeed) -> DeciderSnapshot {
    let current = feed.get_current();
    DeciderSnapshot {
        job_id: None,
        state: feed.get_state().to_string(),
        enabled: feed.get_enabled(),
        message: feed.get_message().to_string(),
        model: optional(feed.get_model()),
        device: optional(feed.get_device()),
        capacity: feed.get_capacity() as i64,
        busy: feed.get_busy() as i64,
        queued: feed.get_queued() as i64,
        done: feed.get_done() as i64,
        errors: feed.get_errors() as i64,
        avg_ms: (feed.get_avg_ms() >= 0.0).then_some(feed.get_avg_ms() as f64),
        current: feed
            .get_has_current()
            .then(|| conrod_view::types::DeciderCurrent {
                label: current.label.to_string(),
                thumb: optional(current.thumb.clone()),
                queued: current.queued,
                elapsed_ms: current.elapsed_ms as f64,
                asking: current
                    .asking
                    .iter()
                    .map(|ask| conrod_view::types::DeciderAsk {
                        id: ask.id.to_string(),
                        kind: ask.kind.to_string(),
                        text: ask.text.to_string(),
                        options: ask.options as i64,
                    })
                    .collect(),
            }),
        recent: feed
            .get_recent()
            .iter()
            .map(|recent| conrod_view::types::DeciderResult {
                label: recent.label.to_string(),
                thumb: optional(recent.thumb.clone()),
                ms: recent.ms as f64,
                tokens: recent.tokens as i64,
                ok: recent.ok,
                says: recent
                    .says
                    .iter()
                    .map(|said| conrod_view::types::DeciderSaid {
                        id: said.id.to_string(),
                        kind: said.kind.to_string(),
                        text: said.text.to_string(),
                        label: said.label.to_string(),
                        p: said.p as f64,
                        bars: said
                            .bars
                            .iter()
                            .map(|bar| conrod_view::types::DeciderBar {
                                label: bar.label.to_string(),
                                probability: bar.p as f64,
                            })
                            .collect(),
                    })
                    .collect(),
            })
            .collect(),
        install: feed
            .get_installing()
            .then(|| conrod_view::types::InstallProgress {
                done: feed.get_install_done() as i64,
                total: feed.get_install_total() as i64,
            }),
    }
}

fn album_label(app: &App, job_id: i64) -> String {
    for row in app.global::<Shell>().get_albums().iter() {
        if row.id as i64 == job_id {
            return row.label.to_string();
        }
    }
    let current = app.global::<IdentifyState>().get_album().to_string();
    if current.is_empty() {
        String::new()
    } else {
        current
    }
}

/// Hash the fields of an identify tick that affect rendered output, skipping
/// pure wall-clock elapsed changes while running so unchanged ticks do not
/// rebuild models and wipe decoded `has_image` flags.
fn feed_fingerprint(
    app: &App,
    live: &IdentifySnapshot,
    decider: Option<&DeciderSnapshot>,
    paused: bool,
    album: &str,
    identifying: bool,
    active_job: Option<i64>,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    live.job_id.hash(&mut hasher);
    live.state.hash(&mut hasher);
    live.done.hash(&mut hasher);
    live.total.hash(&mut hasher);
    live.stage.hash(&mut hasher);
    if live.state != "running" {
        live.elapsed_ms.map(f64::to_bits).hash(&mut hasher);
    }
    if let Some(phase) = &live.phase {
        true.hash(&mut hasher);
        phase.name.hash(&mut hasher);
        phase.done.hash(&mut hasher);
        phase.total.hash(&mut hasher);
        phase.state.hash(&mut hasher);
    } else {
        false.hash(&mut hasher);
    }
    live.model.hash(&mut hasher);
    live.vision_off_reason.hash(&mut hasher);
    live.note.hash(&mut hasher);
    live.resume_stage.hash(&mut hasher);
    live.workers.hash(&mut hasher);
    live.errors.hash(&mut hasher);
    if let Some(cur) = &live.current {
        true.hash(&mut hasher);
        cur.detection_id.hash(&mut hasher);
        cur.stage.hash(&mut hasher);
        cur.number.hash(&mut hasher);
        cur.make.hash(&mut hasher);
        cur.model.hash(&mut hasher);
        cur.plate.hash(&mut hasher);
        cur.colour.hash(&mut hasher);
        cur.team.hash(&mut hasher);
        cur.entry.hash(&mut hasher);
        cur.trace.len().hash(&mut hasher);
    } else {
        false.hash(&mut hasher);
    }
    live.active.len().hash(&mut hasher);
    for item in &live.active {
        item.detection_id.hash(&mut hasher);
        item.image_id.hash(&mut hasher);
        item.stage.hash(&mut hasher);
        item.number.hash(&mut hasher);
        item.number_conf.map(f64::to_bits).hash(&mut hasher);
        item.make.hash(&mut hasher);
        item.model.hash(&mut hasher);
        item.plate.hash(&mut hasher);
        item.colour.hash(&mut hasher);
        item.team.hash(&mut hasher);
        item.entry.hash(&mut hasher);
        item.worker.hash(&mut hasher);
        item.trace.len().hash(&mut hasher);
        item.failures.len().hash(&mut hasher);
        item.action.hash(&mut hasher);
        item.thumb_path.hash(&mut hasher);
        item.preview_path.hash(&mut hasher);
        item.crop_path.hash(&mut hasher);
    }
    live.recent.len().hash(&mut hasher);
    for item in &live.recent {
        item.detection_id.hash(&mut hasher);
        item.number.hash(&mut hasher);
        item.number_conf.map(f64::to_bits).hash(&mut hasher);
        item.make.hash(&mut hasher);
        item.model.hash(&mut hasher);
        item.plate.hash(&mut hasher);
        item.entry.hash(&mut hasher);
        item.thumb_path.hash(&mut hasher);
        item.preview_path.hash(&mut hasher);
    }
    if let Some(dec) = decider {
        true.hash(&mut hasher);
        dec.state.hash(&mut hasher);
        dec.enabled.hash(&mut hasher);
        dec.message.hash(&mut hasher);
        dec.busy.hash(&mut hasher);
        dec.queued.hash(&mut hasher);
        dec.done.hash(&mut hasher);
        dec.errors.hash(&mut hasher);
        dec.current.as_ref().map(|c| (&c.label, &c.thumb, c.queued)).hash(&mut hasher);
        dec.recent.len().hash(&mut hasher);
    } else {
        false.hash(&mut hasher);
    }
    paused.hash(&mut hasher);
    album.hash(&mut hasher);
    identifying.hash(&mut hasher);
    active_job.hash(&mut hasher);
    let state = app.global::<IdentifyState>();
    state.get_filter().hash(&mut hasher);
    state.get_density().hash(&mut hasher);
    state.get_show_all().hash(&mut hasher);
    identify_detail::picked_subject().hash(&mut hasher);
    let shell = app.global::<Shell>();
    shell.get_window_width().to_bits().hash(&mut hasher);
    shell.get_side_width().to_bits().hash(&mut hasher);
    shell.get_side_live().hash(&mut hasher);
    shell.get_side_hidden().hash(&mut hasher);
    hasher.finish()
}

/// Mirror the engine's identify and decider feeds on the page while it runs.
fn follow_live(app: &App) {
    let weak = app.as_weak();
    let fetched = Arc::new(Mutex::new(-1i64));
    let last_hash = Rc::new(Cell::new(None::<u64>));
    let clock = std::time::Instant::now();
    let cache: Arc<Mutex<HashMap<i64, IdentifySnapshot>>> = Arc::new(Mutex::new(HashMap::new()));
    let order: Arc<Mutex<Vec<i64>>> = Arc::new(Mutex::new(Vec::new()));
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(400),
        move || {
            let Some(app) = weak.upgrade() else {
                FOLLOW_TIMER.with(|slot| {
                    if let Some(t) = slot.borrow().as_ref() {
                        t.stop();
                    }
                });
                return;
            };
            if app.global::<AppState>().get_page() != "identify" {
                return;
            }
            let feed = app.global::<IdentifyFeed>();
            if feed.get_job_id() < 0 || feed.get_state().is_empty() {
                idle_check(&app);
                return;
            }
            let raw = identify_from_feed(&feed);
            let now = clock.elapsed().as_secs_f64() * 1000.0;
            let (previous, kept_order) = {
                let cache = cache.lock().unwrap_or_else(|error| error.into_inner());
                let order = order.lock().unwrap_or_else(|error| error.into_inner());
                (cache.get(&raw.job_id).cloned(), order.clone())
            };
            let sampled = with_eta_sample(previous.as_ref(), Some(&raw), now).unwrap_or(raw);
            let (all, next_order) = {
                let cache = cache.lock().unwrap_or_else(|error| error.into_inner());
                (cache.clone(), kept_order)
            };
            let next = remember_progress(&all, &next_order, &sampled, PROGRESS_KEEP);
            {
                let mut cache = cache.lock().unwrap_or_else(|error| error.into_inner());
                let mut order = order.lock().unwrap_or_else(|error| error.into_inner());
                *cache = next.all;
                *order = next.order;
            }
            let decider_feed = app.global::<DeciderFeed>();
            let decider = decider_from_feed(&decider_feed);
            let status = app.global::<Status>();
            let identifying = status
                .get_operations()
                .iter()
                .any(|operation| operation.starts_with("Identifying:"));
            let active_job =
                (status.get_active_job() >= 0).then_some(status.get_active_job() as i64);
            let ended = sampled.state != "running" && !identifying;
            let per_job = sampled.decider.clone();
            let shown = decider_for_job(
                per_job.as_ref(),
                Some(&decider),
                Some(sampled.job_id),
                active_job,
                identifying,
                ended,
            );
            let album = album_label(&app, sampled.job_id);
            // The album's stored stage controls feed the holds; read them
            // once per job (stage commands refresh them themselves).
            let mut fetched = fetched.lock().unwrap_or_else(|error| error.into_inner());
            if *fetched != sampled.job_id {
                *fetched = sampled.job_id;
                drop(fetched);
                refresh_album_job(&app);
            } else {
                drop(fetched);
            }
            let paused = app.global::<IdentifyState>().get_paused();
            let fp = feed_fingerprint(
                &app,
                &sampled,
                shown.as_ref(),
                paused,
                &album,
                identifying,
                active_job,
            );
            if last_hash.get() == Some(fp) {
                return;
            }
            last_hash.set(Some(fp));
            apply(
                &app,
                Some(&sampled),
                shown.as_ref(),
                paused,
                &album,
                identifying,
                now,
            );
        },
    );
    FOLLOW_TIMER.with(|slot| {
        if let Some(old) = slot.borrow().as_ref() {
            old.stop();
        }
        *slot.borrow_mut() = Some(timer);
    });
}

// ---- pictures ----------------------------------------------------------

fn install_pictures(app: &App) {
    let delivered = {
        let weak = app.as_weak();
        move |event: crate::images::ThumbEvent| match event {
            crate::images::ThumbEvent::Ready {
                id,
                px,
                picture,
                pending,
                ..
            } => {
                let weak = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = weak.upgrade() {
                        picture_landed(&app, id, px, &picture);
                    }
                    pending.done();
                });
            }
            crate::images::ThumbEvent::Failed { pending, .. } => {
                pending.done();
            }
        }
    };
    let colors = Arc::new(crate::color::ColorState::new(
        crate::color::monitor::MonitorProfile::srgb(),
    ));
    let service = crate::images::ThumbService::new(
        crate::images::thumbs::ThumbSettings::default(),
        colors,
        delivered,
    );
    PICTURES.with(|slot| {
        *slot.borrow_mut() = Some(service);
    });
}

fn request(id: i64, path: &str, px: u32) {
    if id == 0 || path.is_empty() {
        return;
    }
    PICTURES.with(|slot| {
        if let Some(service) = slot.borrow().as_ref() {
            service.request(id, std::path::PathBuf::from(path), px, 0, 0);
        }
    });
}

fn has_missing_pictures(app: &App) -> bool {
    let state = app.global::<IdentifyState>();
    if state
        .get_lanes()
        .iter()
        .any(|lane| !lane.has_image && !lane.picture_path.is_empty())
    {
        return true;
    }
    if state
        .get_strip()
        .iter()
        .any(|card| !card.has_image && !card.picture_path.is_empty())
    {
        return true;
    }
    let detail = app.global::<IdentifyDetailState>();
    if detail.get_picked() == "subject"
        && !detail.get_has_image()
        && !detail.get_picture_path().is_empty()
    {
        return true;
    }
    if detail.get_decider_visible()
        && !detail.get_decider_has_image()
        && !detail.get_decider_picture_path().is_empty()
    {
        return true;
    }
    false
}

/// Ask for every picture a card shows and does not have yet. Returns whether
/// any missing picture was requested.
fn request_pictures_inner(app: &App) -> bool {
    let mut requested = false;
    let state = app.global::<IdentifyState>();
    for lane in state.get_lanes().iter().filter(|lane| !lane.has_image) {
        if !lane.picture_path.is_empty() && lane.detection_id != 0 {
            request_existing(lane.detection_id as i64, &lane.picture_path, LANE_PX);
            requested = true;
        }
    }
    for card in state.get_strip().iter().filter(|card| !card.has_image) {
        if !card.picture_path.is_empty() && card.id != 0 {
            request(card.id as i64, &card.picture_path, STRIP_PX);
            requested = true;
        }
    }
    // The Details' big picture, and the decision model's frame.
    let detail = app.global::<IdentifyDetailState>();
    if detail.get_picked() == "subject" && !detail.get_has_image() {
        let path = detail.get_picture_path();
        if !path.is_empty() && detail.get_picture_id() != 0 {
            request_existing(
                detail.get_picture_id() as i64,
                &path,
                identify_detail::DETAIL_PX,
            );
            requested = true;
        }
    }
    if detail.get_decider_visible() && !detail.get_decider_has_image() {
        let path = detail.get_decider_picture_path();
        if !path.is_empty() {
            request_existing(
                identify_detail::DECIDER_PICTURE,
                &path,
                identify_detail::DECIDER_PX,
            );
            requested = true;
        }
    }
    requested
}

/// Ask for every picture a card shows and does not have yet. The files a mock
/// run paints appear a moment after the page, so a retry timer re-asks while
/// on `"identify"` with missing pictures (and stops once none are missing or
/// its tries run out).
fn request_pictures(app: &App) {
    let requested = request_pictures_inner(app);
    if requested
        && RETRY_TIMER.with(|slot| slot.borrow().as_ref().is_none_or(|t| !t.running()))
    {
        retry_pictures(app);
    }
}

/// Ask for `path`'s picture, or for its already-painted thumbnail sibling
/// when the file itself is not there yet. The mock album paints thumbnails
/// in its first pass and the full-size crops in its second, seconds later;
/// a card that only ever asks for the crop stays on its placeholder through
/// a whole snapshot. A real engine's crop exists before its item is
/// published, so the first branch is the one it takes.
fn request_existing(id: i64, path: &str, px: u32) {
    if std::path::Path::new(path).exists() {
        request(id, path, px);
        return;
    }
    let path_buf = std::path::Path::new(path);
    let Some(name) = path_buf.file_name().and_then(|name| name.to_str()) else {
        request(id, path, px);
        return;
    };
    let thumb_name = name
        .strip_prefix("crop-")
        .or_else(|| name.strip_prefix("view-"))
        .map(|rest| format!("thumb-{rest}"));
    match thumb_name.and_then(|thumb_name| {
        let sibling = path_buf.with_file_name(thumb_name);
        sibling
            .exists()
            .then(|| sibling.to_string_lossy().into_owned())
    }) {
        Some(sibling) => request(id, &sibling, px),
        None => request(id, path, px),
    }
}

/// Re-ask every 150 ms for a few seconds, while a fixture's files are
/// still being painted. Stops once `left == 0` or no pictures are missing, and
/// skips ticks while off the `"identify"` page.
fn retry_pictures(app: &App) {
    let weak = app.as_weak();
    let left = std::rc::Rc::new(std::cell::Cell::new(40u32));
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(150),
        move || {
            let Some(app) = weak.upgrade() else {
                RETRY_TIMER.with(|slot| {
                    if let Some(t) = slot.borrow().as_ref() {
                        t.stop();
                    }
                });
                return;
            };
            if app.global::<AppState>().get_page() != "identify" {
                return;
            }
            if left.get() == 0 || !has_missing_pictures(&app) {
                RETRY_TIMER.with(|slot| {
                    if let Some(t) = slot.borrow().as_ref() {
                        t.stop();
                    }
                });
                return;
            }
            left.set(left.get() - 1);
            request_pictures_inner(&app);
        },
    );
    RETRY_TIMER.with(|slot| {
        if let Some(old) = slot.borrow().as_ref() {
            old.stop();
        }
        *slot.borrow_mut() = Some(timer);
    });
}

fn picture_landed(app: &App, id: i64, px: u32, picture: &crate::images::Picture) {
    let image = picture.to_image();
    if px == identify_detail::DETAIL_PX {
        identify_detail::picture_landed(app, id, image);
        return;
    }
    // By id, not by size: the decider frame is asked at the lanes' own
    // 640 px, so a size check here sent every lane picture to the decider
    // card and the lanes stayed on their placeholders.
    if id == identify_detail::DECIDER_PICTURE {
        identify_detail::decider_picture_landed(app, image);
        return;
    }
    let state = app.global::<IdentifyState>();
    if px == LANE_PX {
        let mut lanes: Vec<IdentifyLaneRow> = state.get_lanes().iter().collect();
        let mut changed = false;
        for lane in lanes
            .iter_mut()
            .filter(|lane| lane.detection_id as i64 == id)
        {
            lane.image = image.clone();
            lane.has_image = true;
            changed = true;
        }
        if changed {
            state.set_lanes(kept(state.get_lanes(), lanes));
        }
    } else {
        let mut strip: Vec<IdentifyStripRow> = state.get_strip().iter().collect();
        let mut changed = false;
        for card in strip.iter_mut().filter(|card| card.id as i64 == id) {
            card.image = image.clone();
            card.has_image = true;
            changed = true;
        }
        if changed {
            state.set_strip(kept(state.get_strip(), strip));
        }
    }
}

// ---- one application of a snapshot -------------------------------------

fn entry_words(item: &IdentifyItemView) -> Option<String> {
    if item.number.as_deref().unwrap_or("").is_empty() {
        return None;
    }
    match item.entry.as_deref() {
        Some("confirmed") => Some(translate("entry list")),
        Some("not_listed") => Some(translate("not sure")),
        _ => None,
    }
}

fn field(label: &str, value: Option<&str>, pending: bool, muted: bool) -> IdentifyFieldRow {
    IdentifyFieldRow {
        label: translate(label).into(),
        value: value.unwrap_or("").into(),
        pending,
        muted,
    }
}

/// How many lane cards a row holds: the page column's width against one
/// card (360 px) or tile (470 px), as `scan_workers::grid_columns` measures
/// the scan grid. The grid is a GridLayout over this count; a wrapping
/// flexbox under-measured its own height and the strip drew over the cards.
fn grid_columns(app: &App, tile: bool) -> i32 {
    let shell = app.global::<Shell>();
    let side = if shell.get_side_live() && !shell.get_side_hidden() {
        shell.get_side_width()
    } else {
        0.0
    };
    let page = (shell.get_window_width() - side - 56.0).clamp(320.0, 1440.0);
    let least = if tile { 470.0 } else { 360.0 };
    (((page + 12.0) / (least + 12.0)).floor() as i32).max(1)
}

/// The picture a lane card shows: React's `displayPath` order (crop, preview,
/// thumbnail), but the first of those that is actually on disk. A crop file
/// that has not landed yet (the mock album paints crops in its second pass)
/// must not leave the card on its black placeholder when the thumbnail --
/// the same frame -- is already there. No aspect is assumed here: the
/// viewfinder lets Slint's `cover` fit centre from the decoded picture's
/// real size, whatever its shape.
fn picture_of(item: &IdentifyItemView) -> String {
    for path in [
        item.crop_path.as_deref(),
        item.preview_path.as_deref(),
        item.thumb_path.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if !path.is_empty() && std::path::Path::new(path).exists() {
            return path.to_string();
        }
    }
    display_path(Some(item))
}

fn lane_row(
    lane: &WorkerLane,
    vision_off: Option<&str>,
    ocr_phase: bool,
    tile: bool,
) -> IdentifyLaneRow {
    let subject = &VEHICLES;
    let item = lane.item.as_ref();
    let make_model = item
        .map(|item| vehicle_name(item.make.as_deref(), item.model.as_deref()))
        .unwrap_or_default();
    let vision_pending = item.is_some() && lane.live && !ocr_phase && vision_off.is_none();
    let words = vision_lane_words(vision_off);
    let title = if !make_model.is_empty() {
        make_model.clone()
    } else if let Some(_item) = item {
        if ocr_phase {
            if lane.live {
                translate(subject.fields.ocr_live)
            } else {
                translate("OCR complete")
            }
        } else if vision_off.is_some() {
            words.title.to_string()
        } else if lane.live {
            translate("Reading…")
        } else {
            translate(subject.fields.not_read)
        }
    } else {
        t(
            "Waiting for a {subject}",
            &[("subject", translate(subject.one))],
        )
    };
    let answered = item
        .map(|item| !item.number.as_deref().unwrap_or("").is_empty())
        .unwrap_or(false);
    let entry = item.and_then(entry_words);
    let confidence = if let Some(entry) = entry.clone() {
        entry
    } else if answered {
        item.and_then(|item| confidence_percent(item.number_conf))
            .map(|pct| format!("{pct}%"))
            .unwrap_or_else(|| translate("None"))
    } else {
        translate("None")
    };
    let tone = if item.and_then(|item| item.entry.as_deref()) == Some("not_listed") {
        "warn"
    } else if answered {
        confidence_tone(item.and_then(|item| item.number_conf))
    } else {
        "none"
    };
    let detail = item
        .map(|item| {
            let joined = [item.colour.as_deref(), item.plate.as_deref()]
                .into_iter()
                .flatten()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            if !joined.is_empty() {
                joined
            } else {
                let source = source_label(item.number_source.as_deref());
                if !source.is_empty() {
                    source
                } else {
                    translate("None")
                }
            }
        })
        .unwrap_or_else(|| translate("None"));
    let file = item
        .map(|item| {
            item.path
                .split(['\\', '/'])
                .last()
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| file_name(Some(item)))
        })
        .unwrap_or_default();
    let empty = if lane.live {
        translate("Opening the RAW…")
    } else {
        t(
            "This worker has no {subject} yet.",
            &[("subject", translate(subject.one))],
        )
    };
    let plate_pending = item.is_some() && lane.live && ocr_phase;
    let fields = vec![
        field(
            subject.fields.make_model,
            Some(if !make_model.is_empty() {
                make_model.as_str()
            } else if ocr_phase {
                "Waiting for vision"
            } else if vision_off.is_some() {
                "Vision off"
            } else {
                ""
            })
            .filter(|value| !value.is_empty()),
            vision_pending && make_model.is_empty(),
            make_model.is_empty() && (ocr_phase || vision_off.is_some()),
        ),
        field(
            subject.fields.plate,
            item.and_then(|item| item.plate.as_deref()),
            plate_pending
                && item
                    .and_then(|item| item.plate.as_deref())
                    .unwrap_or("")
                    .is_empty(),
            false,
        ),
        field(
            subject.fields.colour,
            Some(
                if let Some(colour) = item.and_then(|item| item.colour.as_deref()) {
                    colour
                } else if ocr_phase {
                    "Waiting for vision"
                } else {
                    ""
                },
            )
            .filter(|value| !value.is_empty()),
            vision_pending && item.and_then(|item| item.colour.as_deref()).is_none(),
            item.and_then(|item| item.colour.as_deref()).is_none() && ocr_phase,
        ),
        field(
            subject.fields.team,
            item.and_then(|item| item.team.as_deref()),
            vision_pending && item.and_then(|item| item.team.as_deref()).is_none(),
            false,
        ),
    ];
    let actions: Vec<slint::SharedString> = item
        .map(|item| {
            item.action
                .iter()
                .map(|tag| action_label(Some(tag)).into())
                .collect()
        })
        .unwrap_or_default();
    let failures = item
        .map(|item| {
            item.failures
                .iter()
                .map(|line| engine_text_str(line))
                .collect::<Vec<_>>()
                .join(" · ")
        })
        .unwrap_or_default();
    let vision_action = item
        .filter(|_| vision_off.is_some())
        .and_then(|_| words.action)
        .map(|action| translate(action.label))
        .unwrap_or_default();
    let vision_action_id = item
        .filter(|_| vision_off.is_some())
        .and_then(|_| words.action)
        .map(|action| action.id.to_string())
        .unwrap_or_default();
    let number = hash(item.and_then(|item| item.number.as_deref()));
    // The card's role name, as React's tile head draws it (`Vision 01`, or
    // `OCR 01` while the OCR phase runs) beside its stage word -- not the
    // item's passing progress stage (`crop`, `read`), which is the filter's
    // vocabulary, not the worker's name.
    let role = if ocr_phase {
        translate("OCR")
    } else {
        translate("Vision")
    };
    IdentifyLaneRow {
        worker: lane.worker as i32,
        label: format!("{} {:02}", role, lane.worker + 1).into(),
        live: lane.live,
        has_item: item.is_some(),
        detection_id: item.map(|item| item.detection_id as i32).unwrap_or(0),
        stage: if item.is_some() {
            role.clone()
        } else {
            translate("idle")
        }
        .into(),
        source: item
            .map(|item| source_label(item.number_source.as_deref()))
            .unwrap_or_default()
            .into(),
        confidence: confidence.into(),
        confidence_tone: tone.into(),
        number: number.into(),
        title: title.into(),
        detail: detail.into(),
        file: file.into(),
        has_image: false,
        image: slint::Image::default(),
        picture_path: item.map(picture_of).unwrap_or_default().into(),
        empty: empty.into(),
        fields: model(fields),
        actions: model(actions),
        failures: failures.into(),
        vision_action: vision_action.into(),
        vision_action_id: vision_action_id.into(),
        clickable: item.is_some(),
        tile,
    }
}

fn density_of(word: &str) -> GridDensity {
    match word {
        "cards" => GridDensity::Cards,
        "tiles" => GridDensity::Tiles,
        _ => GridDensity::Auto,
    }
}

/// Turn one identify snapshot (and this album's decider feed) into the page.
fn apply(
    app: &App,
    live: Option<&IdentifySnapshot>,
    decider: Option<&DeciderSnapshot>,
    paused: bool,
    album: &str,
    identifying: bool,
    now: f64,
) {
    let Some(live) = live else {
        show_idle(app);
        return;
    };
    SHOWN.with(|slot| {
        *slot.borrow_mut() = Some(Shown {
            live: live.clone(),
            decider: decider.cloned(),
            album: album.to_string(),
            identifying,
            now,
        });
    });
    let state = app.global::<IdentifyState>();
    let subject = &VEHICLES;
    let reads = true;
    let phase = ingest_phase(IngestMode::Identify, None, Some(live), identifying);
    let live_phase = matches!(phase, "vision" | "peaks" | "starting");
    let active_phase = live.phase.as_ref().filter(|phase| phase.state == "running");
    let ocr_phase = active_phase
        .map(|phase| phase.name == "ocr")
        .unwrap_or(false);
    let run_level_phase = active_phase
        .map(|phase| phase.name == "moments" || phase.name == "peaks")
        .unwrap_or(false);
    let done = live.done.max(0);
    let total = live.total.max(0);
    let phase_counts = active_phase
        .map(|phase| phase.total > 0 && (done == 0 || phase.name == "peaks" || !reads))
        .unwrap_or(false);
    let shown_done = if phase_counts {
        active_phase.map(|phase| phase.done.max(0)).unwrap_or(0)
    } else {
        done
    };
    let shown_total = if phase_counts {
        active_phase.map(|phase| phase.total.max(0)).unwrap_or(0)
    } else {
        total
    };
    let pct = progress_percent(shown_done as f64, shown_total as f64);
    let judged_frames = if done == 0 {
        live.phase_seen.unwrap_or(0).max(0)
    } else {
        0
    };
    let judged_pct = if judged_frames > 0 && live.phase_done.unwrap_or(0) > 0 {
        (100.0 * live.phase_done.unwrap_or(0) as f64 / judged_frames as f64)
            .round()
            .clamp(0.0, 100.0) as i64
    } else {
        pct
    };

    // The one header sentence: the step in photographer words and the time left.
    let hero_step = if phase == "done" {
        "done"
    } else if phase == "starting" {
        "starting"
    } else {
        match active_phase.map(|phase| phase.name.as_str()) {
            Some("ocr") => "identify:ocr",
            Some("moments") | Some("peaks") => "identify:decision",
            _ if !reads => "identify:decision",
            _ => "identify:vision",
        }
    };
    let hero_done = shown_done as f64;
    let hero_total = shown_total as f64;
    let mut measured = live.clone();
    if phase_counts {
        measured.done = shown_done;
        measured.total = shown_total;
    }
    let eta = identify_eta(Some(&measured), now);
    let stable = shown_done >= 3;
    let left = if phase == "done" || phase == "stopped" {
        None
    } else {
        Some(left_words(Some(&eta_label(eta, stable))))
    };
    let sentence = if phase == "done" {
        let done_step = if judged_frames > 0 {
            translate("All photos judged")
        } else {
            t(
                "All {subjects} named",
                &[("subjects", translate(subject.many))],
            )
        };
        hero_sentence(Some(&done_step), hero_done, hero_total, None)
    } else {
        hero_sentence(
            Some(&step_name(Some(hero_step), StepMode::Identify)),
            hero_done,
            hero_total,
            left.as_deref(),
        )
    };

    let vision_off = vision_off_reason(Some(live));
    let vision_note = if vision_off.is_some() {
        vision_header(vision_off)
    } else {
        String::new()
    };
    let shared_note = if live.note.as_deref() == Some("shared_card") {
        translate("Two models share your graphics card; Conrod reads one stage at a time.")
    } else {
        String::new()
    };
    let frozen = live_phase && paused;
    let state_word = status_word(phase, frozen);
    let state_tone = conrod_view::ingest::phase_tone(phase, frozen);

    // The stage the Skip button would skip: the run-level phase while it works.
    let active_stage = if matches!(phase, "vision" | "peaks") {
        if ocr_phase {
            Some(("identify:ocr", "OCR".to_string()))
        } else if run_level_phase || !reads {
            Some(("identify:decision", translate("Spotting moments")))
        } else {
            Some(("identify:vision", translate("Vision")))
        }
    } else {
        None
    };
    let (skip_stage, skip_label, skip_note) = match active_stage {
        Some((id, label)) => {
            let key = id.trim_start_matches("identify:");
            let remaining = (shown_total - shown_done).max(0) as f64;
            (
                id.to_string(),
                skip_button_label(&label),
                skip_header_note(id, &skip_consequence(key, subject, remaining)),
            )
        }
        None => (String::new(), String::new(), String::new()),
    };

    // The counts line: the subjects read, or the frames judged.
    let found: Vec<IdentifyFoundRow> = if matches!(phase, "vision" | "peaks") && !run_level_phase {
        vec![
            IdentifyFoundRow {
                label: t("{subject} read", &[("subject", translate(subject.title))]).into(),
                value: conrod_view::i18n::fmt_number(shown_done as f64).into(),
                zero: shown_done == 0,
            },
            IdentifyFoundRow {
                label: translate("Still to read").into(),
                value: conrod_view::i18n::fmt_number((shown_total - shown_done).max(0) as f64)
                    .into(),
                zero: shown_total <= shown_done,
            },
        ]
    } else {
        Vec::new()
    };

    // The step strip and its nodes: the identify flow in the user's order.
    let decider_for_flow = live.decider.as_ref().or(decider);
    let nodes: Vec<PhotoNode> = conrod_view::ingest::identify_nodes(
        Some(live),
        live.model.as_deref().unwrap_or(""),
        decider_for_flow,
        None,
        subject,
        None,
    )
    .into_iter()
    .map(|node| PhotoNode {
        id: node.id,
        label: Some(node.label),
        state: Some(node.state.to_string()),
        off: node.off,
    })
    .collect();
    let steps: Vec<IdentifyStepRow> = step_strip_states(
        &photo_steps(Some(&nodes), StepMode::Identify),
        Some(hero_step),
    )
    .into_iter()
    .enumerate()
    .map(|(i, step)| IdentifyStepRow {
        number: format!("{:02}", i + 1).into(),
        name: step.name.into(),
        state: step.state.into(),
        off: step.off,
    })
    .collect();

    // Holds: the stages parked or skipped for this album, from the album's
    // stored stage controls (`native_stage_pause` / `native_stage_skip` in
    // its settings), which the engine re-reads after every stage command.
    let album_job = ALBUM_JOB
        .with(|slot| slot.borrow().clone())
        .filter(|job| live.job_id == 0 || job.id == live.job_id);
    let mut holds: Vec<IdentifyHoldRow> =
        parked_stage_ids(None, album_job.as_ref(), live_phase)
            .into_iter()
            .map(|id| {
                let name = stage_name(Some(&id));
                IdentifyHoldRow {
                    kind: "paused".into(),
                    text: t("{stage} is paused", &[("stage", name.clone())]).into(),
                    note: "".into(),
                    action: t("Resume {stage}", &[("stage", name)]).into(),
                    stage: id.into(),
                }
            })
            .collect();
    for id in skipped_stage_ids(album_job.as_ref()) {
        if holds.iter().any(|row| row.stage == id.as_str()) {
            continue;
        }
        let chip = skipped_chip(&id);
        holds.push(IdentifyHoldRow {
            kind: "skipped".into(),
            text: chip.label.into(),
            note: translate("stays skipped on later runs").into(),
            action: translate("Undo").into(),
            stage: chip.id.into(),
        });
    }

    // The summary a finished, stopped or failed run gets.
    let has_summary = matches!(phase, "done" | "stopped" | "error");
    let (summary_tone, summary_title, summary_note) = if has_summary {
        let title = match phase {
            "done" => {
                let time = {
                    let words = elapsed(live.elapsed_ms);
                    if words.is_empty() {
                        translate("no time at all")
                    } else {
                        words
                    }
                };
                if judged_frames > 0 {
                    conrod_view::i18n::tn(
                        "1 photo judged in {time}",
                        "{n} photos judged in {time}",
                        judged_frames as f64,
                        Some(&[
                            ("n", conrod_view::i18n::fmt_number(judged_frames as f64)),
                            ("time", time),
                        ]),
                        None,
                    )
                } else {
                    t(
                        "{count} {subjects} read in {time}",
                        &[
                            ("count", conrod_view::i18n::fmt_number(done as f64)),
                            ("subjects", translate(subject.many)),
                            ("time", time),
                        ],
                    )
                }
            }
            "stopped" => {
                if judged_frames > 0 {
                    format!(
                        "{} · {}",
                        t(
                            "Stopped at {percent}%",
                            &[("percent", judged_pct.to_string())]
                        ),
                        conrod_view::i18n::tn(
                            "1 photo judged",
                            "{n} photos judged",
                            judged_frames as f64,
                            Some(&[("n", conrod_view::i18n::fmt_number(judged_frames as f64))]),
                            None,
                        )
                    )
                } else {
                    t(
                        "Stopped at {percent}% · {count} {subjects} read",
                        &[
                            ("percent", pct.to_string()),
                            ("count", conrod_view::i18n::fmt_number(done as f64)),
                            ("subjects", translate(subject.many)),
                        ],
                    )
                }
            }
            _ => translate("Reading did not finish"),
        };
        let note = if phase == "error" {
            live.errors
                .first()
                .map(|line| engine_text_str(line))
                .filter(|line| !line.is_empty())
                .unwrap_or_else(|| translate("Check the activity log in the top bar."))
        } else {
            translate("What Conrod read is a suggestion until you accept it.")
        };
        let tone = match phase {
            "done" => "done",
            "stopped" => "stopped",
            _ => "error",
        };
        (tone, title, note)
    } else {
        ("done", String::new(), String::new())
    };
    let can_continue = matches!(phase, "stopped" | "error");
    let continue_label = continue_reading_label(live.resume_stage.as_deref());

    // The workers: one card per lane, filtered and capped as React's grid is.
    let density = state.get_density().to_string();
    let all_lanes = visible_worker_lanes(Some(&worker_lanes(Some(live))), live.phase.as_ref());
    let layout = worker_grid_mode(all_lanes.len() as f64, false, density_of(&density));
    let tile = layout == "tiles";
    let cap = if tile { 6 } else { 8 };
    let show_all = state.get_show_all();
    let filter = state.get_filter().to_string();
    let filtered: Vec<WorkerLane> = if filter.is_empty() {
        all_lanes.clone()
    } else {
        all_lanes
            .iter()
            .filter(|lane| {
                lane.item
                    .as_ref()
                    .map(|item| item.stage == filter)
                    .unwrap_or(false)
            })
            .cloned()
            .collect()
    };
    let shown: Vec<&WorkerLane> = if show_all {
        filtered.iter().collect()
    } else {
        filtered.iter().take(cap).collect()
    };
    let lane_rows: Vec<IdentifyLaneRow> = shown
        .iter()
        .map(|lane| lane_row(lane, vision_off, ocr_phase, tile))
        .collect();
    state.set_columns(grid_columns(app, tile));
    let live_count = lane_rows.iter().filter(|lane| lane.live).count();
    let workers_badge = if lane_rows.is_empty() {
        String::new()
    } else if live_count > 0 {
        format!(
            "{} · {}",
            t("{n} live", &[("n", live_count.to_string())]),
            t("{n} shown", &[("n", lane_rows.len().to_string())])
        )
    } else {
        t("{n} shown", &[("n", lane_rows.len().to_string())])
    };
    let lanes_empty = if phase == "starting" {
        translate("Getting ready and listing the photos. Progress shows in a moment.")
    } else {
        t(
            "Waiting for the workers to pick up the first {subjects}…",
            &[("subjects", translate(subject.many))],
        )
    };
    let has_more = filtered.len() > lane_rows.len() || show_all;
    let overflow_label = if show_all {
        translate("Show the busiest only")
    } else {
        t("Show all {n} workers", &[("n", filtered.len().to_string())])
    };

    // The recent strip, newest first.
    let strip_title = t(
        "Recent {subjects}",
        &[("subjects", translate(subject.many))],
    );
    let strip: Vec<IdentifyStripRow> = live
        .recent
        .iter()
        .take(40)
        .map(|car| {
            let answered = !car.number.as_deref().unwrap_or("").is_empty();
            let entry = entry_words(&car);
            // The strip card's right-hand value is the read's confidence,
            // as React's recent cards draw it; the source words stand in
            // only where no confidence was read.
            let confidence = if let Some(pct) = confidence_percent(car.number_conf) {
                format!("{pct}%")
            } else if let Some(entry) = entry.clone() {
                entry
            } else if answered {
                translate("not sure")
            } else if live.state == "running" {
                translate("Reading…")
            } else {
                translate("No number")
            };
            let make = {
                let named = vehicle_name(car.make.as_deref(), car.model.as_deref());
                if !named.is_empty() {
                    named
                } else if let Some(plate) = car.plate.as_deref().filter(|plate| !plate.is_empty()) {
                    plate.to_string()
                } else if vision_off.is_some() {
                    translate("Vision off")
                } else {
                    translate(subject.fields.not_read)
                }
            };
            IdentifyStripRow {
                id: car.detection_id as i32,
                number: if answered {
                    hash(car.number.as_deref())
                } else if live.state == "running" {
                    translate("Reading…")
                } else {
                    hash(None)
                }
                .into(),
                make: make.into(),
                confidence: confidence.into(),
                tone: if car.entry.as_deref() == Some("not_listed") {
                    "warn"
                } else {
                    confidence_tone(car.number_conf)
                }
                .into(),
                has_image: false,
                image: slint::Image::default(),
                picture_path: {
                    let path = car
                        .thumb_path
                        .as_deref()
                        .filter(|path| !path.is_empty())
                        .or_else(|| car.preview_path.as_deref().filter(|path| !path.is_empty()))
                        .unwrap_or(&car.path);
                    path.to_string()
                }
                .into(),
                selected: identify_detail::picked_subject() == Some(car.detection_id),
            }
        })
        .collect();
    let strip_empty_note = t(
        "Finished {subjects} appear here, with the number Conrod read.",
        &[("subjects", translate(subject.many))],
    );

    // Fill the page.
    state.set_mode("live".into());
    state.set_album(album.into());
    state.set_eyebrow(translate("Identify").into());
    state.set_sentence(sentence.into());
    state.set_vision_note(vision_note.into());
    state.set_shared_note(shared_note.into());
    state.set_state_word(state_word.into());
    state.set_state_tone(state_tone.into());
    state.set_phase_id(phase.into());
    state.set_paused(paused);
    // A stop the engine has carried out (or that failed) settles here: the
    // button must not say "Stopping…" past the run's end.
    if state.get_stopping() && !matches!(phase, "vision" | "peaks") {
        state.set_stopping(false);
    }
    state.set_live(live_phase);
    state.set_percent(pct as i32);
    state.set_fraction(pct as f32 / 100.0);
    state.set_progress_label(translate("Identification progress").into());
    state.set_skip_stage(skip_stage.into());
    state.set_skip_label(skip_label.into());
    state.set_skip_note(skip_note.into());
    state.set_found(kept(state.get_found(), found));
    state.set_steps(kept(state.get_steps(), steps));
    state.set_holds(kept(state.get_holds(), holds));
    state.set_has_summary(has_summary);
    state.set_summary_tone(summary_tone.into());
    state.set_summary_title(summary_title.into());
    state.set_summary_note(summary_note.into());
    state.set_can_continue(can_continue);
    state.set_continue_label(continue_label.into());
    state.set_lanes(kept_by(state.get_lanes(), lane_rows.clone(), |lane| lane.worker, |old, new| {
        new.fields = kept_list(old.fields, &new.fields);
        new.actions = kept_list(old.actions, &new.actions);
    }));
    state.set_lanes_empty(lanes_empty.into());
    state.set_workers_badge(workers_badge.into());
    state.set_has_more(has_more);
    state.set_overflow_label(overflow_label.into());
    let filter_text = if filter.is_empty() {
        String::new()
    } else {
        t(
            "Showing {stage}",
            &[("stage", step_name(Some(&filter), StepMode::Identify))],
        )
    };
    state.set_filter_text(filter_text.into());
    state.set_strip(kept(state.get_strip(), strip.clone()));
    state.set_strip_title(strip_title.into());
    state.set_strip_empty_note(strip_empty_note.into());

    // The Details: one subject's page, the decider lane and the seats.
    super::identify_detail::fill(app, live, decider, paused);

    // Ask for the pictures the cards show.
    request_pictures(app);
}

// ---- the page's controls ------------------------------------------------

/// The job the page's controls speak of: the snapshot last drawn, else the
/// shell's open album.
fn shown_job_id(app: &App) -> i64 {
    let shown = SHOWN.with(|slot| slot.borrow().as_ref().map(|shown| shown.live.job_id));
    match shown {
        Some(job_id) if job_id != 0 => job_id,
        _ => {
            let feed = app.global::<IdentifyFeed>().get_job_id() as i64;
            if feed >= 0 {
                feed
            } else {
                app.global::<Shell>().get_job() as i64
            }
        }
    }
}

/// Re-read the album from `bootstrap` so the holds follow the engine's stored
/// stage controls after a stage command (or when the job changes).
fn refresh_album_job(app: &App) {
    let job_id = shown_job_id(app);
    let pool = ACTION_EXEC.with(|slot| slot.borrow().clone());
    let Some(pool) = pool else {
        return;
    };
    let borrowed = pool.borrow();
    if let Some(exec) = borrowed.as_ref() {
        exec.call(app, "bootstrap", serde_json::json!({}), move |app, reply| {
            if let Ok(value) = reply {
                let jobs = super::review_sheets::jobs_of(Some(&value));
                if let Some(job) = jobs.into_iter().find(|job| job.id == job_id) {
                    idle_reason(app, &job);
                    ALBUM_JOB.with(|slot| *slot.borrow_mut() = Some(job));
                    redraw(app);
                }
            }
        });
    };
}

fn wire(app: &App, exec: Rc<RefCell<Option<Exec>>>) {
    ACTION_EXEC.with(|slot| *slot.borrow_mut() = Some(exec.clone()));
    let weak = app.as_weak();
    {
        let exec = exec.clone();
        app.global::<IdentifyState>().on_pause(move || {
            if let Some(app) = weak.upgrade() {
                let state = app.global::<IdentifyState>();
                state.set_paused(true);
                state.set_state_word(status_word(&state.get_phase_id(), true).into());
                state.set_last_action("pause".into());
                if let Some(exec) = exec.borrow().as_ref() {
                    exec.call(&app, "pause", serde_json::json!({}), move |app, reply| {
                        if reply.is_err() {
                            let state = app.global::<IdentifyState>();
                            state.set_paused(false);
                            state.set_state_word(status_word(&state.get_phase_id(), false).into());
                            state.set_last_action("pause-failed".into());
                        }
                    });
                }
            }
        });
    }
    let weak = app.as_weak();
    {
        let exec = exec.clone();
        app.global::<IdentifyState>().on_resume(move || {
            if let Some(app) = weak.upgrade() {
                let state = app.global::<IdentifyState>();
                state.set_paused(false);
                state.set_state_word(status_word(&state.get_phase_id(), false).into());
                state.set_last_action("resume".into());
                if let Some(exec) = exec.borrow().as_ref() {
                    exec.call(
                        &app,
                        "resume_scan",
                        serde_json::json!({}),
                        move |app, reply| {
                            if reply.is_err() {
                                let state = app.global::<IdentifyState>();
                                state.set_paused(true);
                                state.set_state_word(status_word(&state.get_phase_id(), true).into());
                                state.set_last_action("resume-failed".into());
                            }
                        },
                    );
                }
            }
        });
    }
    let weak = app.as_weak();
    {
        let exec = exec.clone();
        app.global::<IdentifyState>().on_stop(move || {
            if let Some(app) = weak.upgrade() {
                let state = app.global::<IdentifyState>();
                state.set_stopping(true);
                state.set_last_action("stop".into());
                // The engine's `stop`, and its reply settles the button: the
                // run ends at its next snapshot either way (`apply` clears a
                // stopping flag past the live phases too), and a reply that
                // never settles must not leave "Stopping…" up for good.
                if let Some(exec) = exec.borrow().as_ref() {
                    exec.call(&app, "stop", serde_json::json!({}), move |app, reply| {
                        let state = app.global::<IdentifyState>();
                        state.set_stopping(false);
                        if reply.is_err() {
                            state.set_last_action("stop-failed".into());
                        }
                    });
                }
            }
        });
    }
    let weak = app.as_weak();
    app.global::<IdentifyState>().on_skip_toggle(move || {
        if let Some(app) = weak.upgrade() {
            let state = app.global::<IdentifyState>();
            state.set_skip_asking(!state.get_skip_asking());
        }
    });
    let weak = app.as_weak();
    app.global::<IdentifyState>().on_skip_cancel(move || {
        if let Some(app) = weak.upgrade() {
            app.global::<IdentifyState>().set_skip_asking(false);
        }
    });
    let weak = app.as_weak();
    {
        let exec = exec.clone();
        app.global::<IdentifyState>().on_skip_confirm(move || {
            if let Some(app) = weak.upgrade() {
                let state = app.global::<IdentifyState>();
                let stage = state.get_skip_stage().to_string();
                state.set_skip_asking(false);
                state.set_last_action(format!("skip:{stage}").into());
                // The real command, with the stage the header button named:
                // the skip persists on the album, so the holds re-read after
                // its reply (and the page redraws from the fresh job).
                if let Some(exec) = exec.borrow().as_ref() {
                    let job_id = shown_job_id(&app);
                    exec.call(
                        &app,
                        "stage_skip",
                        serde_json::json!({ "jobId": job_id, "stage": stage }),
                        move |app, reply| {
                            if reply.is_ok() {
                                refresh_album_job(app);
                            } else {
                                app.global::<IdentifyState>()
                                    .set_last_action(format!("skip-failed:{stage}").into());
                            }
                        },
                    );
                }
            }
        });
    }
    let weak = app.as_weak();
    {
        let exec = exec.clone();
        app.global::<IdentifyState>().on_resume_stage(move |stage| {
            if let Some(app) = weak.upgrade() {
                let state = app.global::<IdentifyState>();
                let remaining: Vec<IdentifyHoldRow> = state
                    .get_holds()
                    .iter()
                    .filter(|row| row.stage != stage)
                    .collect();
                state.set_holds(kept(state.get_holds(), remaining));
                state.set_last_action(format!("resume-stage:{stage}").into());
                if let Some(exec) = exec.borrow().as_ref() {
                    let job_id = shown_job_id(&app);
                    exec.call(
                        &app,
                        "stage_pause",
                        serde_json::json!({ "jobId": job_id, "stage": stage.as_str(), "paused": false }),
                        move |app, reply| {
                            if reply.is_ok() {
                                refresh_album_job(app);
                            }
                        },
                    );
                }
            }
        });
    }
    let weak = app.as_weak();
    {
        let exec = exec.clone();
        app.global::<IdentifyState>().on_undo_skip(move |stage| {
            if let Some(app) = weak.upgrade() {
                let state = app.global::<IdentifyState>();
                let remaining: Vec<IdentifyHoldRow> = state
                    .get_holds()
                    .iter()
                    .filter(|row| row.stage != stage)
                    .collect();
                state.set_holds(kept(state.get_holds(), remaining));
                state.set_last_action(format!("undo-skip:{stage}").into());
                if let Some(exec) = exec.borrow().as_ref() {
                    let job_id = shown_job_id(&app);
                    exec.call(
                        &app,
                        "stage_skip",
                        serde_json::json!({ "jobId": job_id, "stage": stage.as_str(), "skip": false }),
                        move |app, reply| {
                            if reply.is_ok() {
                                refresh_album_job(app);
                            }
                        },
                    );
                }
            }
        });
    }
    let weak = app.as_weak();
    {
        let exec = exec.clone();
        app.global::<IdentifyState>().on_continue_run(move || {
            if let Some(app) = weak.upgrade() {
                app.global::<IdentifyState>()
                    .set_last_action("continue".into());
                let job_id = shown_job_id(&app);
                if job_id > 0 {
                    if let Some(exec) = exec.borrow().as_ref() {
                        exec.call(
                            &app,
                            "identify",
                            serde_json::json!({ "jobId": job_id }),
                            move |app, reply| {
                                if let Err(error) = reply {
                                    eprintln!("Conrod identify continue: {error}");
                                    crate::toast(app, &error.to_string(), true);
                                    app.global::<IdentifyState>()
                                        .set_last_action("continue-failed".into());
                                }
                            },
                        );
                    }
                }
            }
        });
    }
    let weak = app.as_weak();
    app.global::<IdentifyState>().on_review(move || {
        if let Some(app) = weak.upgrade() {
            app.global::<IdentifyState>()
                .set_last_action("review".into());
            let job_id = shown_job_id(&app);
            let shell = app.global::<Shell>();
            if job_id > 0 {
                shell.invoke_open_job(job_id as i32);
            } else {
                shell.invoke_set_page("review".into());
            }
        }
    });
    let weak = app.as_weak();
    app.global::<IdentifyState>().on_set_density(move |choice| {
        if let Some(app) = weak.upgrade() {
            let state = app.global::<IdentifyState>();
            state.set_density(choice.clone());
            state.set_last_action(format!("density:{choice}").into());
            redraw(&app);
        }
    });
    let weak = app.as_weak();
    app.global::<IdentifyState>().on_overflow_clicked(move || {
        if let Some(app) = weak.upgrade() {
            let state = app.global::<IdentifyState>();
            state.set_show_all(!state.get_show_all());
            state.set_last_action("show-all".into());
            redraw(&app);
        }
    });
    let weak = app.as_weak();
    app.global::<IdentifyState>().on_clear_filter(move || {
        if let Some(app) = weak.upgrade() {
            let state = app.global::<IdentifyState>();
            state.set_filter("".into());
            state.set_filter_text("".into());
            state.set_last_action("clear-filter".into());
            redraw(&app);
        }
    });
    let weak = app.as_weak();
    {
        let exec = exec.clone();
        app.global::<IdentifyState>()
            .on_vision_action(move |action| {
                if let Some(app) = weak.upgrade() {
                    let action = action.to_string();
                    app.global::<IdentifyState>()
                        .set_last_action(format!("vision:{action}").into());
                    let has_exec = exec.borrow().is_some();
                    if has_exec {
                        match action.as_str() {
                            "album" => {
                                let job_id = shown_job_id(&app);
                                if job_id > 0 {
                                    if let Some(exec) = exec.borrow().as_ref() {
                                        exec.call(
                                            &app,
                                            "update_job_settings",
                                            serde_json::json!({
                                                "jobId": job_id,
                                                "patch": { "use_vlm": true },
                                            }),
                                            move |app, reply| {
                                                if reply.is_ok() {
                                                    refresh_album_job(app);
                                                } else if let Err(error) = reply {
                                                    eprintln!("Conrod identify vision: {error}");
                                                    crate::toast(app, &error.to_string(), true);
                                                }
                                            },
                                        );
                                    }
                                }
                            }
                            "service" => {
                                app.global::<Shell>().invoke_set_page("settings".into());
                            }
                            _ => {}
                        }
                    }
                }
            });
    }
    let weak = app.as_weak();
    app.global::<IdentifyState>().on_open_lane(move |worker| {
        if let Some(app) = weak.upgrade() {
            let state = app.global::<IdentifyState>();
            state.set_last_action(format!("open:{worker}").into());
            state.set_details_open(true);
            crate::screens::identify_detail::pick_worker(&app, worker as i64);
            redraw(&app);
        }
    });
    let weak = app.as_weak();
    app.global::<IdentifyState>().on_open_recent(move |id| {
        if let Some(app) = weak.upgrade() {
            let state = app.global::<IdentifyState>();
            state.set_last_action(format!("open-recent:{id}").into());
            state.set_details_open(true);
            crate::screens::identify_detail::pick_subject(&app, id as i64);
            redraw(&app);
        }
    });
    let weak = app.as_weak();
    app.global::<IdentifyState>().on_toggle_details(move || {
        if let Some(app) = weak.upgrade() {
            let state = app.global::<IdentifyState>();
            state.set_details_open(!state.get_details_open());
            state.set_last_action("details".into());
        }
    });
    let weak = app.as_weak();
    app.global::<IdentifyState>()
        .on_idle_action_clicked(move || {
            if let Some(app) = weak.upgrade() {
                let state = app.global::<IdentifyState>();
                if state.get_idle_kind() == "stages-off" {
                    app.global::<crate::Shell>().invoke_set_page("settings".into());
                    app.global::<crate::SettingsState>()
                        .invoke_pick_section("advanced".into());
                    state.set_last_action("workflow-settings".into());
                } else {
                    state.set_last_action("review".into());
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use serde_json::Value;
    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize};

    fn settle(app: &App) {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
    }

    fn page(state: &str) -> App {
        let app = window();
        // The page is taller than the default window: the worker cards and
        // the Details sit below the fold, and a click outside the window
        // lands on nothing (or on whatever the backend clamps to).
        app.window().set_size(LogicalSize::new(1440.0, 3200.0));
        app.global::<AppState>().set_page("identify".into());
        install(&app, Some(state), true, Rc::new(RefCell::new(None)));
        settle(&app);
        app
    }

    #[test]
    fn an_album_with_every_stage_off_says_so_and_offers_the_workflow_settings() {
        let app = page("idle");
        let state = app.global::<IdentifyState>();
        assert_eq!(state.get_mode(), "idle");
        assert_eq!(state.get_idle_kind(), "");
        let pages = std::rc::Rc::new(RefCell::new(Vec::<String>::new()));
        let sink = pages.clone();
        app.global::<crate::Shell>()
            .on_set_page(move |page| sink.borrow_mut().push(page.to_string()));

        // One stage still runs: nothing changes.
        let some = conrod_view::types::Job {
            identify_off: vec!["ocr".into()],
            ..Default::default()
        };
        idle_reason(&app, &some);
        assert_eq!(state.get_idle_kind(), "");
        assert_eq!(state.get_idle_title(), "No identification is running");

        // Every stage off: the plain reason and the way to the switches.
        let none = conrod_view::types::Job {
            identify_off: vec!["ocr".into(), "decision".into(), "vision".into()],
            ..Default::default()
        };
        idle_reason(&app, &none);
        assert_eq!(state.get_idle_kind(), "stages-off");
        assert_eq!(state.get_idle_title(), "All identify stages are off");
        assert!(state.get_idle_note().contains("Shoot settings"));
        assert!(state.get_idle_note().contains("Settings \u{2192} Workflow"));
        assert_eq!(state.get_idle_action(), "Open Workflow settings");
        state.invoke_idle_action_clicked();
        assert_eq!(*pages.borrow(), vec!["settings".to_string()]);
        assert_eq!(state.get_last_action(), "workflow-settings");

        // Turning one back on restores the plain page.
        idle_reason(&app, &some);
        assert_eq!(state.get_idle_kind(), "");
        assert_eq!(state.get_idle_title(), "No identification is running");
        assert_eq!(state.get_idle_action(), "Back to review");
        state.invoke_idle_action_clicked();
        assert_eq!(pages.borrow().len(), 1, "the plain action does not leave the page");
    }

    fn page_with_recorder(state: &str) -> (App, std::sync::Arc<Recorder>) {
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 3200.0));
        app.global::<AppState>().set_page("identify".into());
        let recorder = std::sync::Arc::new(Recorder::default());
        let exec: Rc<RefCell<Option<Exec>>> =
            Rc::new(RefCell::new(Some(Exec::new(recorder.clone()))));
        install(&app, Some(state), true, exec);
        settle(&app);
        (app, recorder)
    }

    fn wait_for(recorder: &std::sync::Arc<Recorder>, action: &str) -> Vec<(String, Value)> {
        for _ in 0..80 {
            let calls = recorder.calls.lock().unwrap().clone();
            if calls.iter().any(|(sent, _)| sent == action) {
                return calls;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        recorder.calls.lock().unwrap().clone()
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

    /// The last control with that name: the confirm's button shares its words
    /// with the header button that opened it.
    fn click_last_label(app: &App, label: &str) {
        settle(app);
        let found = i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label)
            .last()
            .unwrap_or_else(|| panic!("no control named {label}"));
        let (at, size) = (found.absolute_position(), found.size());
        click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        settle(app);
    }

    #[test]
    fn the_identify_page_names_every_control_in_each_state() {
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
        for state in [
            "idle",
            "stages-off",
            "running",
            "running-details",
            "vision-off",
            "done",
            "stopped",
            "error",
            "many",
            "filtered",
            "holds",
        ] {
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
            assert!(counted >= 1, "{state}: only {counted} controls");
            assert!(unnamed.is_empty(), "controls with no name: {unnamed:#?}");
        }
    }

    #[test]
    fn the_running_hero_says_what_is_read_and_fills_the_bar() {
        let app = page("running");
        let state = app.global::<IdentifyState>();
        assert_eq!(state.get_mode(), "live");
        assert!(
            state.get_sentence().contains("Naming subjects"),
            "{}",
            state.get_sentence()
        );
        assert!(
            state.get_sentence().contains("of 12"),
            "{}",
            state.get_sentence()
        );
        assert!(state.get_percent() > 0, "{}", state.get_percent());
        assert_eq!(state.get_state_word(), "Working");
        assert!(at(&app, "Pause").is_some());
        assert!(at(&app, "Stop reading").is_some());
        assert!(at(&app, "Skip Vision").is_some());
        assert_eq!(state.get_lanes().row_count(), 3);
        assert!(at(&app, "Vision 01").is_some());
        assert!(at(&app, "Vision 03").is_some());
        // The lane heads carry the worker's role (Vision), not its passing
        // progress stage, and the confidence word rides every card.
        let first = state.get_lanes().row_data(0).expect("a first lane");
        assert_eq!(first.label, "Vision 01");
        assert_eq!(first.stage, "Vision");
        assert_eq!(first.confidence, "None");
        // The recent strip stands above the worker grid (React's order):
        // its first card is higher on the page than the first lane card.
        let strip = at(&app, "#911 · Porsche 911 GT3").expect("a strip card");
        let lane = at(&app, "Vision 01").expect("a lane card");
        assert!(
            strip.0.y < lane.0.y,
            "strip at y={} must sit above the lanes at y={}",
            strip.0.y,
            lane.0.y
        );
        assert!(state.get_columns() >= 1, "the grid knows its columns");
    }

    #[test]
    fn pause_and_resume_flip_the_state_word_and_the_button() {
        let app = page("running");
        click_label(&app, "Pause");
        let state = app.global::<IdentifyState>();
        assert!(state.get_paused());
        assert_eq!(state.get_state_word(), "Paused");
        assert!(at(&app, "Resume").is_some(), "Pause became Resume");

        click_label(&app, "Resume");
        assert!(!state.get_paused());
        assert_eq!(state.get_state_word(), "Working");
    }

    #[test]
    fn stop_marks_the_button_and_the_action() {
        let app = page("running");
        click_label(&app, "Stop reading");
        let state = app.global::<IdentifyState>();
        assert!(state.get_stopping());
        assert_eq!(state.get_last_action(), "stop");
        assert!(at(&app, "Stopping…").is_some());
    }

    #[test]
    fn stop_asks_the_engine_and_a_stopped_snapshot_settles_the_button() {
        let (app, recorder) = page_with_recorder("running");
        click_label(&app, "Stop reading");
        let state = app.global::<IdentifyState>();
        assert!(state.get_stopping());
        assert!(at(&app, "Stopping…").is_some());
        let calls = wait_for(&recorder, "stop");
        assert!(
            calls.iter().any(|(sent, _)| sent == "stop"),
            "the stop reached the engine: {calls:?}"
        );
        // The pool's reply lands on the window's event loop, which the
        // testing backend does not run; the settle it shares with a reply is
        // the terminal snapshot's: a stopped run clears the flag that used
        // to stick on "Stopping…" for good.
        let stopped = Fixture::of("stopped");
        let live = stopped.live.as_ref().expect("the stopped fixture");
        apply(&app, Some(live), None, false, &stopped.album, false, 0.0);
        assert!(!app.global::<IdentifyState>().get_stopping());
        assert!(at(&app, "Stop reading").is_none());
        assert!(app.global::<IdentifyState>().get_has_summary());
    }

    #[test]
    fn skip_confirmation_sends_stage_skip_for_the_named_stage() {
        let (app, recorder) = page_with_recorder("running");
        click_label(&app, "Skip Vision");
        click_last_label(&app, "Skip Vision");
        let calls = wait_for(&recorder, "stage_skip");
        let (_, args) = calls
            .iter()
            .find(|(sent, _)| sent == "stage_skip")
            .unwrap_or_else(|| panic!("the confirmation reached the engine: {calls:?}"));
        assert_eq!(args["stage"], "identify:vision");
        assert_eq!(args["jobId"], 1);
    }

    #[test]
    fn holds_come_from_the_albums_stored_stage_controls_and_resume() {
        let (app, recorder) = page_with_recorder("holds");
        let state = app.global::<IdentifyState>();
        assert_eq!(state.get_holds().row_count(), 2);
        let paused = state.get_holds().row_data(0).expect("the parked row");
        assert_eq!(paused.kind, "paused");
        assert_eq!(paused.stage, "identify:vision");
        assert_eq!(paused.action, "Resume Vision");
        let skipped = state.get_holds().row_data(1).expect("the skipped row");
        assert_eq!(skipped.kind, "skipped");
        assert_eq!(skipped.stage, "identify:ocr");
        assert!(at(&app, "Resume Vision").is_some());
        assert!(at(&app, "Undo").is_some());

        click_label(&app, "Resume Vision");
        assert_eq!(
            app.global::<IdentifyState>().get_last_action(),
            "resume-stage:identify:vision"
        );
        let calls = wait_for(&recorder, "stage_pause");
        let (_, args) = calls
            .iter()
            .find(|(sent, _)| sent == "stage_pause")
            .unwrap_or_else(|| panic!("Resume reached the engine: {calls:?}"));
        assert_eq!(args["stage"], "identify:vision");
        assert_eq!(args["paused"], false);
        assert_eq!(args["jobId"], 1);
        assert_eq!(app.global::<IdentifyState>().get_holds().row_count(), 1);

        click_label(&app, "Undo");
        let calls = wait_for(&recorder, "stage_skip");
        let (_, args) = calls
            .iter()
            .find(|(sent, _)| sent == "stage_skip")
            .unwrap_or_else(|| panic!("Undo reached the engine: {calls:?}"));
        assert_eq!(args["stage"], "identify:ocr");
        assert_eq!(args["skip"], false);
    }

    #[test]
    fn skip_asks_first_with_the_consequence_then_acts() {
        let app = page("running");
        let state = app.global::<IdentifyState>();
        assert!(!state.get_skip_asking());
        click_label(&app, "Skip Vision");
        assert!(state.get_skip_asking(), "the button opens the confirm");
        assert!(
            state.get_skip_note().contains("Skipping Vision"),
            "{}",
            state.get_skip_note()
        );
        assert!(at(&app, "Cancel").is_some());
        click_label(&app, "Cancel");
        assert!(!state.get_skip_asking(), "Cancel closes it");
        click_label(&app, "Skip Vision");
        assert!(state.get_skip_asking());
        click_last_label(&app, "Skip Vision");
        let state = app.global::<IdentifyState>();
        assert!(!state.get_skip_asking());
        assert!(
            state.get_last_action().starts_with("skip:identify:"),
            "{}",
            state.get_last_action()
        );
    }

    #[test]
    fn the_density_choice_rebuilds_the_grid_as_tiles() {
        let app = page("running");
        let state = app.global::<IdentifyState>();
        assert_eq!(state.get_density(), "auto");
        assert!(
            !state.get_lanes().row_data(0).unwrap().tile,
            "auto is cards for three"
        );
        click_label(&app, "Tiles");
        assert_eq!(state.get_density(), "tiles");
        assert!(state.get_lanes().row_data(0).unwrap().tile);
        click_label(&app, "Cards");
        assert!(!state.get_lanes().row_data(0).unwrap().tile);
    }

    #[test]
    fn the_overflow_pill_shows_the_rest_of_the_workers() {
        let app = page("many");
        let state = app.global::<IdentifyState>();
        assert_eq!(state.get_density(), "auto");
        // Ten lanes in auto mode are tiles, six at a time.
        assert_eq!(
            state.get_lanes().row_count(),
            6,
            "the tile cap holds ten to six"
        );
        click_label(&app, "Cards");
        assert_eq!(
            state.get_lanes().row_count(),
            8,
            "the card cap holds ten to eight"
        );
        assert!(state.get_has_more());
        assert!(at(&app, "Show all 10 workers").is_some());
        click_label(&app, "Show all 10 workers");
        assert_eq!(state.get_lanes().row_count(), 10);
        assert!(at(&app, "Show the busiest only").is_some());
    }

    #[test]
    fn the_filter_chip_clears() {
        let app = page("filtered");
        let state = app.global::<IdentifyState>();
        assert_eq!(state.get_filter(), "vision");
        assert!(at(&app, "Clear").is_some());
        click_label(&app, "Clear");
        assert_eq!(state.get_filter(), "");
        assert!(at(&app, "Clear").is_none());
    }

    #[test]
    fn a_lane_opens_its_detail_by_its_worker_name() {
        let app = page("running");
        click_label(&app, "Vision 01");
        assert_eq!(app.global::<IdentifyState>().get_last_action(), "open:0");
    }

    #[test]
    fn the_recent_strip_lists_the_finished_subjects_and_the_summary_reads_at_the_end() {
        let app = page("running");
        let state = app.global::<IdentifyState>();
        assert_eq!(state.get_strip().row_count(), 4);
        assert_eq!(state.get_strip().row_data(0).unwrap().number, "#911");
        assert!(state.get_strip_title().contains("Recent vehicles"));

        let done = page("done");
        let state = done.global::<IdentifyState>();
        assert!(state.get_has_summary());
        assert_eq!(state.get_summary_tone(), "done");
        assert!(
            state.get_summary_title().contains("vehicles read in"),
            "{}",
            state.get_summary_title()
        );
        assert!(at(&done, "Back to review").is_some());
    }

    #[test]
    fn a_vision_off_run_says_why_and_offers_the_way_to_change_it() {
        let app = page("vision-off");
        let state = app.global::<IdentifyState>();
        assert!(
            state
                .get_vision_note()
                .contains("vision model off in Settings"),
            "{}",
            state.get_vision_note()
        );
        assert!(at(&app, "Turn vision on for this album").is_some());
        click_label(&app, "Turn vision on for this album");
        assert_eq!(
            app.global::<IdentifyState>().get_last_action(),
            "vision:album"
        );
    }

    #[test]
    fn the_idle_page_points_back_to_review() {
        let app = page("idle");
        let state = app.global::<IdentifyState>();
        assert_eq!(state.get_mode(), "idle");
        assert!(at(&app, "No identification is running").is_some());
        click_label(&app, "Back to review");
        assert_eq!(state.get_last_action(), "review");
    }

    #[test]
    fn the_stopped_run_offers_to_continue_where_it_stopped() {
        let app = page("stopped");
        let state = app.global::<IdentifyState>();
        assert!(state.get_has_summary());
        assert_eq!(state.get_summary_tone(), "stopped");
        assert!(state.get_can_continue());
        assert!(at(&app, "Continue reading · Naming subjects").is_some());
        click_label(&app, "Continue reading · Naming subjects");
        assert_eq!(state.get_last_action(), "continue");
    }

    #[test]
    fn a_failed_run_names_the_engine_error() {
        let app = page("error");
        let state = app.global::<IdentifyState>();
        assert_eq!(state.get_summary_tone(), "error");
        assert!(state.get_summary_title().contains("Reading did not finish"));
        assert!(state
            .get_summary_note()
            .contains("vision model could not be loaded"));
    }

    #[test]
    fn the_details_fold_opens_on_a_picked_worker_with_its_page_and_decider() {
        let app = page("running-details");
        let state = app.global::<IdentifyState>();
        assert!(state.get_details_open(), "the fixture opens the fold");
        let detail = app.global::<IdentifyDetailState>();
        assert_eq!(detail.get_picked(), "subject");
        assert!(!detail.get_title().is_empty());
        assert_eq!(detail.get_number(), "#911");
        assert!(detail.get_trace().row_count() > 0);
        assert!(!detail.get_prompt().is_empty());
        assert!(
            detail.get_reply().contains("Porsche"),
            "{}",
            detail.get_reply()
        );
        assert!(detail.get_chips().row_count() > 0);
        // The decider lane reads the global feed's shape.
        assert!(detail.get_decider_visible());
        assert_eq!(detail.get_decider_frames(), "18");
        assert_eq!(
            detail.get_decider_moments().row_count(),
            2,
            "two answered questions"
        );
        // Both models run on this PC: how many photos each reads at once.
        let workers = detail.get_workers();
        assert!(workers.shown);
        assert_eq!(workers.tight, "", "the card holds both");
        assert!(workers.room.contains("graphics card has"), "{}", workers.room);
        assert_eq!(detail.get_worker_rows().row_count(), 2);

        // Back to the grid clears the card, and the fold stays open.
        click_label(&app, "Back to workers");
        assert_eq!(app.global::<IdentifyDetailState>().get_picked(), "");
        assert!(app.global::<IdentifyState>().get_details_open());
    }

    #[test]
    fn the_details_button_toggles_the_fold() {
        let app = page("running");
        // The running fixture opens the fold (the baseline's state, above).
        assert!(app.global::<IdentifyState>().get_details_open());
        click_label(&app, "Details");
        assert!(!app.global::<IdentifyState>().get_details_open());
        click_label(&app, "Details");
        assert!(app.global::<IdentifyState>().get_details_open());
    }

    #[test]
    fn a_recent_card_opens_its_subject_and_rings_it() {
        let app = page("running");
        let detail = app.global::<IdentifyDetailState>();
        assert_eq!(detail.get_picked(), "");
        click_label(&app, "#911 · Porsche 911 GT3");
        assert_eq!(app.global::<IdentifyDetailState>().get_picked(), "subject");
        assert!(app.global::<IdentifyState>().get_details_open());
        let strip = app.global::<IdentifyState>().get_strip();
        assert!(
            strip.iter().any(|card| card.selected),
            "the picked subject's card is ringed"
        );
    }

    #[test]
    fn the_details_vision_action_reaches_the_page() {
        let app = page("vision-off");
        click_label(&app, "Vision 01");
        assert_eq!(app.global::<IdentifyDetailState>().get_picked(), "subject");
        click_label(&app, "Turn vision on for this album");
        assert_eq!(
            app.global::<IdentifyState>().get_last_action(),
            "vision:album"
        );
    }

    #[derive(Default)]
    struct Recorder {
        calls: Mutex<Vec<(String, Value)>>,
    }

    impl crate::bridge::EngineApi for Recorder {
        fn call(&self, action: &str, args: Value) -> anyhow::Result<Value> {
            self.calls.lock().unwrap().push((action.to_string(), args));
            Ok(Value::Null)
        }

        fn thumb_path(&self, _image: i64) -> Option<std::path::PathBuf> {
            None
        }

        fn preview_path(&self, _image: i64) -> Option<std::path::PathBuf> {
            None
        }

        fn crop_path(&self, _detection: i64) -> Option<std::path::PathBuf> {
            None
        }

        fn cover_path(&self, _job: i64, _full: bool) -> Option<std::path::PathBuf> {
            None
        }

        fn review(&self, _job: i64) -> anyhow::Result<conrod_view::review_types::ReviewPayload> {
            Ok(Default::default())
        }

        fn snapshots(&self) -> crate::bridge::Snapshots {
            Default::default()
        }
    }

    #[test]
    fn how_many_photos_are_read_at_once_shows_and_is_saved() {
        let app = window();
        app.global::<AppState>().set_page("identify".into());
        let recorder = Arc::new(Recorder::default());
        let exec = Rc::new(RefCell::new(Some(crate::bridge::exec::Exec::new(
            recorder.clone(),
        ))));
        install(&app, Some("running-details"), true, exec);
        settle(&app);
        app.global::<IdentifyDetailState>()
            .invoke_workers_changed("identify_vision_workers".into(), 3.0);
        assert_eq!(
            app.global::<IdentifyDetailState>()
                .get_worker_rows()
                .row_data(1)
                .unwrap()
                .value,
            3
        );
        let mut saved = None;
        for _ in 0..40 {
            let calls = recorder.calls.lock().unwrap().clone();
            if let Some((_, args)) = calls.iter().find(|(action, _)| action == "save_settings") {
                saved = Some(args.clone());
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(
            saved,
            Some(serde_json::json!({ "identify_vision_workers": 3 }))
        );
    }

    #[test]
    fn the_worker_stage_is_16_9_at_both_window_sizes() {
        // The stage keeps its shape at card widths from both windows: the
        // old 200 px cap squeezed a wide card's stage to a 2.7:1 slice and
        // cut the subject's top and bottom off inside the cover fit.
        let app = page("running");
        let stage = at(&app, "Worker stage").expect("a worker stage");
        assert!(
            (stage.1.height - stage.1.width * 9.0 / 16.0).abs() < 1.5,
            "1440 stage {}x{} is not 16:9",
            stage.1.width,
            stage.1.height
        );
        // Keep the tall height `page` uses: at 620 px the worker grid sits
        // below the ScrollPane fold, so the testing backend finds no stage
        // there at all, though the real page scrolls to it. The 900 px
        // width is what drives the card (and stage) width; redraw
        // recomputes the grid columns for it, as the next live snapshot
        // would after a real resize.
        app.window().set_size(LogicalSize::new(900.0, 3200.0));
        redraw(&app);
        settle(&app);
        let stage = at(&app, "Worker stage").expect("a worker stage");
        assert!(
            (stage.1.height - stage.1.width * 9.0 / 16.0).abs() < 1.5,
            "900 stage {}x{} is not 16:9",
            stage.1.width,
            stage.1.height
        );
    }

    #[test]
    fn the_viewfinder_uses_slint_cover_not_an_assumed_aspect() {
        // Crops are not all square and previews are not all 3:2 (portrait
        // frames exist), so the page must not hand-code a source aspect:
        // Slint's `cover` centres from the decoded picture's real size.
        // The testing backend lays the Image out at the stage size either
        // way, so the fit itself is asserted on the source, the stage
        // shape above on the layout.
        let source = include_str!("../../ui/panel/identify.slint");
        let code: String = source
            .lines()
            .map(|line| line.split("//").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            code.contains("image-fit: cover"),
            "the viewfinder keeps Slint's centred cover fit"
        );
        for assumed in ["picture-aspect", "src-aspect", "fit-w"] {
            assert!(
                !code.contains(assumed),
                "no assumed source aspect ({assumed}) in identify.slint"
            );
        }
    }

    #[test]
    fn the_lane_result_shares_one_baseline_for_number_and_title() {
        let app = page("running");
        let number = at(&app, "No number").expect("the number word");
        let title = at(&app, "Reading…").expect("the reading title");
        // Both sit in the shared baseline box: same height, same bottom.
        assert_eq!(number.1.height, 24.0, "the baseline box height");
        assert_eq!(title.1.height, 24.0, "the baseline box height");
        assert!(
            (number.0.y + number.1.height - (title.0.y + title.1.height)).abs() < 1.0,
            "number bottom {} vs title bottom {}",
            number.0.y + number.1.height,
            title.0.y + title.1.height
        );
    }

    #[test]
    fn the_details_header_has_no_tooltip_to_stray() {
        // The header's label is on screen; a TipArea repeating it put a
        // window-level chip at a captured position, left floating over the
        // workers after a scroll or a fold. The press area must stay plain.
        let source = include_str!("../../ui/panel/identify.slint");
        let code: String = source
            .lines()
            .map(|line| line.split("//").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !code.contains("TipArea"),
            "identify.slint must not bring a tooltip back: the Details \
             header takes a plain TouchArea"
        );
    }

    #[test]
    fn an_open_details_fold_with_nothing_to_show_says_so() {
        let app = page("running");
        let detail = app.global::<IdentifyDetailState>();
        detail.set_flow_nodes(ModelRc::new(VecModel::from(Vec::<
            crate::IdentifyFlowRow,
        >::new())));
        detail.set_decider_visible(false);
        detail.set_workers(crate::ModelWorkersCard::default());
        app.global::<IdentifyState>().set_details_open(true);
        settle(&app);
        assert!(
            at(&app, "Pick a worker card or a recent result to see its read here.").is_some(),
            "the open-but-empty fold names its empty state"
        );
    }

    #[test]
    fn a_live_install_shows_no_fixture_album_or_subjects() {
        // No `--state`, not mock: the fixture must not seed. The page starts
        // idle and empty, whatever the invented album is called.
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("identify".into());
        install(&app, None, false, Rc::new(RefCell::new(None)));
        settle(&app);
        let state = app.global::<IdentifyState>();
        assert_eq!(state.get_mode(), "idle");
        assert!(
            state.get_idle_title().contains("No identification is running"),
            "{}",
            state.get_idle_title()
        );
        assert_eq!(state.get_album(), "", "no fixture album on a live run");
        assert_eq!(state.get_sentence(), "", "no fixture sentence");
        assert_eq!(state.get_lanes().row_count(), 0, "no fixture workers");
        assert_eq!(state.get_strip().row_count(), 0, "no fixture subjects");
    }

    #[test]
    fn a_mock_install_still_seeds_the_fixture() {
        // The gate's other side: `--mock` (no `--state`) keeps the fixture
        // the mock snapshots were taken against.
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("identify".into());
        install(&app, None, true, Rc::new(RefCell::new(None)));
        settle(&app);
        let state = app.global::<IdentifyState>();
        assert_eq!(state.get_mode(), "live");
        assert_eq!(state.get_lanes().row_count(), 3);
        assert!(!state.get_album().is_empty(), "the fixture album draws");
    }
}
