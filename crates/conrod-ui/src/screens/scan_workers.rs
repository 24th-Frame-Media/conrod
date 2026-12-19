//! The Scan page's worker grid, worker-count rail and recent strip, lane L47c.
//!
//! It draws the active scan workers (`active_workers`: a finished worker leaves
//! the grid, a worker past its report window is honestly stalled), each lane's
//! frame with its detection boxes and autofocus area, the step bar, stars,
//! verdict and box legend, the grouping / picking barrier, the density switch,
//! the overflow cue, the "Just finished" frame strip and the worker-count rail.
//!
//! Every word and every decision comes from the ported conrod-view modules:
//! `run_snapshot::active_workers`, `ingest::{lane_state, lane_text, lane_frame,
//! step_progress, box_legend, verdict_text, stars_text, strip_items}`,
//! `identify_flow::worker_grid_mode`, `progress_words::waiting_line`, and
//! `scan::{clamp_workers, WORKER_POOLS}`. This module only turns those models
//! into Slint rows and sends the pool changes to the engine's `save_settings`.
//!
//! Frame thumbnails go through the bridge's `thumb_path` and L30's
//! `ThumbService`, exactly as the review grid does, with the payload's own
//! on-disk thumbnail preferred when the engine has written it ahead of its
//! database row. A lane says "Preparing the frame…" only while that decode is
//! genuinely pending, and the recent strip carries a frame only once its
//! picture has landed — no placeholder plates.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::json;
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use conrod_view::engine_text::engine_text_str;
use conrod_view::i18n::{fmt_number, t, tn};
use conrod_view::identify_flow::{worker_grid_mode, GridDensity};
use conrod_view::ingest::{
    box_legend, box_role, lane_frame, lane_key, lane_number, lane_state, lane_text, stars_text,
    step_progress, strip_items, verdict_text,
};
use conrod_view::progress_words::waiting_line;
use conrod_view::run_snapshot::{active_workers, ActiveWorkersOptions, STALL_MS};
use conrod_view::scan::{clamp_workers, WORKER_POOLS};
use conrod_view::stage_state::stage_name;
use conrod_view::surface::concurrency_view;
use conrod_view::types::{
    LaneBox, LaneFrame, PipelineWorker, ScanRecentFrame, Settings, WorkerLimit, WorkerLimits,
};

use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::images::thumbs::{ThumbEvent, ThumbService, ThumbSettings, VISIBLE};
use crate::images::Pending;
use crate::{
    App, AppState, ScanFlowState, ScanFoundRow, ScanLaneRow, ScanLegendRow, ScanLive, ScanPoolRow,
    ScanRecentRow, ScanState, ScanStepSeg, ScanWorkersState, Shell, WorkerLane,
};

/// The grid's lane budget before the overflow cue asks "Show all".
const CAP: usize = 8;
/// How many finished frames the strip keeps, as React's `strip` slice does.
const STRIP: usize = 12;
/// The long edge asked of a lane or strip thumbnail.
const THUMB_PX: u32 = 480;
/// The long edge asked of the Scan-scoped frame inspector preview.
const PREVIEW_PX: u32 = 1200;
/// Maximum decoded thumbnails cached in memory across a live run.
const MAX_IMAGES: usize = 64;
/// The fixture clock: the workers' `last_report_at` are relative to it, so the
/// stalled lane is honestly past the window without inventing an epoch.
const FIXTURE_NOW: f64 = 20_000.0;

/// The controller: the run's raw lanes and frames, what the engine answers about
/// its pools, the decoded thumbnails, and the two controls the head owns.
pub struct Ctl {
    app: slint::Weak<App>,
    exec: Rc<RefCell<Option<Exec>>>,
    engine: RefCell<Option<Arc<dyn EngineApi>>>,
    thumbs: Arc<ThumbService>,
    events: crossbeam_channel::Receiver<ThumbEvent>,
    images: RefCell<HashMap<i64, slint::Image>>,
    image_order: RefCell<VecDeque<i64>>,
    /// The payload's own thumbnail path per frame, when that file is already
    /// on disk: the engine writes the live thumb before the database row
    /// names it, so the lane need not wait for the row.
    thumb_paths: RefCell<HashMap<i64, PathBuf>>,
    held: RefCell<HashMap<i64, Pending>>,
    asked: RefCell<HashSet<i64>>,
    tries: RefCell<HashMap<i64, u32>>,
    retry_at: RefCell<HashMap<i64, Instant>>,
    generation: Cell<u64>,
    last_job_id: Cell<i64>,
    inspected_id: Cell<Option<i64>>,
    workers: RefCell<Vec<PipelineWorker>>,
    recent: RefCell<Vec<ScanRecentFrame>>,
    paused: Cell<bool>,
    /// A `--mock` run or an explicit `--state` snapshot: only then may the
    /// fixture lanes, frames and pool caps be drawn.
    demo: bool,
    run_active: Cell<bool>,
    phase: RefCell<String>,
    waiting: RefCell<String>,
    limits: RefCell<Option<WorkerLimits>>,
    settings: RefCell<Settings>,
    follow: Cell<bool>,
    clock: Cell<Option<f64>>,
    fingerprint: Cell<u64>,
    width: Cell<f64>,
    last_filter: RefCell<String>,
    timer: slint::Timer,
}

/// Fill the page's models and wire its controls. `state` is `--state`: the
/// running fixture (`running`, `running-details`, `holds`) draws the fixture and
/// stays still; with no state the grid follows `ScanLive`. `demo` is a
/// `--mock` run or any explicit `--state` snapshot: only a demo draws the
/// fixture lanes, recent frames, settings and pool caps. A real run starts
/// empty — no fake workers, no fixture clock — and the rail fills only from
/// the engine's own `worker_limits` answer in `attach`.
pub fn install(
    app: &App,
    state: Option<&str>,
    exec: Rc<RefCell<Option<Exec>>>,
    demo: bool,
) -> Rc<Ctl> {
    let (sender, events) = crossbeam_channel::unbounded();
    let colors = Arc::new(crate::color::ColorState::new(
        crate::color::monitor::MonitorProfile::srgb(),
    ));
    let thumbs = ThumbService::new(ThumbSettings::default(), colors, move |event| {
        let _ = sender.send(event);
    });
    let settings = if demo {
        fixture_settings()
    } else {
        Settings::new()
    };
    let limits = if demo { Some(fixture_limits()) } else { None };
    let ctl = Rc::new(Ctl {
        app: app.as_weak(),
        exec,
        engine: RefCell::new(None),
        thumbs,
        events,
        images: RefCell::new(HashMap::new()),
        image_order: RefCell::new(VecDeque::new()),
        thumb_paths: RefCell::new(HashMap::new()),
        held: RefCell::new(HashMap::new()),
        asked: RefCell::new(HashSet::new()),
        tries: RefCell::new(HashMap::new()),
        retry_at: RefCell::new(HashMap::new()),
        generation: Cell::new(0),
        last_job_id: Cell::new(if demo { 3 } else { -1 }),
        inspected_id: Cell::new(None),
        workers: RefCell::new(Vec::new()),
        recent: RefCell::new(Vec::new()),
        paused: Cell::new(false),
        demo,
        run_active: Cell::new(demo),
        phase: RefCell::new(if demo { "detect".into() } else { String::new() }),
        waiting: RefCell::new(String::new()),
        limits: RefCell::new(limits),
        settings: RefCell::new(settings),
        follow: Cell::new(state.is_none()),
        clock: Cell::new(demo.then_some(FIXTURE_NOW)),
        fingerprint: Cell::new(0),
        width: Cell::new(-1.0),
        last_filter: RefCell::new(String::new()),
        timer: slint::Timer::default(),
    });
    wire(&ctl);
    if demo {
        ctl.set_run(
            app,
            fixture_workers(),
            fixture_recent(),
            false,
            true,
            "detect".into(),
            String::new(),
        );
    } else {
        ctl.refresh(app);
    }
    start_timer(&ctl);
    ctl
}

/// Attach the opened engine: the worker limits come from its `worker_limits`
/// answer and the fixture's frames decode through its `thumb_path`.
pub fn attach(app: &App, ctl: &Rc<Ctl>, engine: Arc<dyn EngineApi>) {
    *ctl.engine.borrow_mut() = Some(engine.clone());
    // The command is a settings read: answer it here so the rail is whole when
    // the page is drawn, rather than on the command pool's next turn.
    if let Ok(value) = engine.call("worker_limits", json!({})) {
        if let Ok(limits) = serde_json::from_value::<WorkerLimits>(value) {
            // The mock engine answers with the same pools the fixture drew; a
            // real engine replaces them and the rail shows its own caps.
            if limits.cores > 0 {
                *ctl.limits.borrow_mut() = Some(limits);
            }
        }
    }
    // Fetch resolved settings from bootstrap so WorkerPanel displays real
    // Decision/Vision seat controls on live runs.
    if let Ok(value) = engine.call("bootstrap", json!({})) {
        if let Some(settings_val) = value.get("settings") {
            if let Ok(settings) = serde_json::from_value::<Settings>(settings_val.clone()) {
                *ctl.settings.borrow_mut() = settings;
            }
        }
    }
    // The fixture's frames have ids in the mock album's own range, so the
    // attach asks for their pictures here; a live run asks in `refresh`.
    // Only the Scan page draws them: another page's snapshot must not wait on
    // a lane thumbnail. A real run never asks: those ids are the mock
    // album's, and a real engine's frames 1000+ are its own.
    if ctl.demo && on_scan(app) {
        for id in fixture_image_ids() {
            ctl.request_thumb(id);
        }
    }
    ctl.refresh(app);
}

fn fixture_image_ids() -> Vec<i64> {
    let mut ids: Vec<i64> = fixture_workers()
        .iter()
        .filter_map(|worker| worker.current.as_ref().map(|frame| frame.image_id))
        .collect();
    ids.extend(fixture_recent().iter().map(|frame| frame.image_id));
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn start_timer(ctl: &Rc<Ctl>) {
    let weak = ctl.app.clone();
    let controller = Rc::downgrade(ctl);
    ctl.timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(120),
        move || {
            let Some(app) = weak.upgrade() else { return };
            let Some(ctl) = controller.upgrade() else {
                return;
            };
            ctl.tick(&app);
        },
    );
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

// Preserve repeater instances (and their image textures) across live ticks.
pub(super) fn update_rows<T: Clone + PartialEq + 'static>(
    current: ModelRc<T>,
    rows: Vec<T>,
    replace: impl FnOnce(ModelRc<T>),
) {
    if current.row_count() != rows.len() {
        replace(model(rows));
        return;
    }
    for (i, row) in rows.into_iter().enumerate() {
        if current.row_data(i).as_ref() != Some(&row) {
            current.set_row_data(i, row);
        }
    }
}

fn translate(text: &str) -> String {
    t(text, None, None)
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as f64)
        .unwrap_or(0.0)
}

// ---- The fixture -----------------------------------------------------------

/// The resolved settings the rail's seats are drawn against: the same map the
/// flowchart fixture uses, so both halves of the Details fold agree.
fn fixture_settings() -> Settings {
    let mut settings = Settings::new();
    for key in [
        "identify_ocr",
        "read_plates",
        "read_numbers",
        "read_text",
        "identify_decision",
        "moments_detect",
        "use_decider",
        "use_vlm",
    ] {
        settings.insert(key.to_string(), json!(true));
    }
    settings.insert("identify_vision_workers".to_string(), json!(2));
    settings.insert("identify_decision_workers".to_string(), json!(1));
    settings
}

/// The mock engine's `worker_limits` answer (12 cores, the four pools at their
/// defaults), so a snapshot is whole before startup finishes.
fn fixture_limits() -> WorkerLimits {
    let pool = |current: i64, max: i64, default: i64| WorkerLimit {
        current: current.clamp(1, max),
        min: 1,
        max,
        default,
        live: false,
        hint: None,
    };
    WorkerLimits {
        cores: 12,
        cull: pool(6, 10, 6),
        detect: pool(1, 2, 1),
        identify: pool(3, 4, 3),
        preview: pool(4, 8, 4),
        note: "Worker counts apply to the next scan; a running pool cannot be resized.".to_string(),
    }
}

fn box_of(cls: &str, conf: f64, box_: [f64; 4]) -> LaneBox {
    LaneBox {
        cls: cls.to_string(),
        conf,
        box_,
    }
}

/// A frame at the fixture's own progress: two cars, or one with a grid
/// autofocus area, so the boxes and the AF box both reach the lane.
fn frame_at(
    image_id: i64,
    file: &str,
    step: &str,
    boxes: Vec<LaneBox>,
    af: Option<[f64; 4]>,
    af_kind: Option<&str>,
    stars: Option<i64>,
    verdict: Option<&str>,
) -> LaneFrame {
    LaneFrame {
        image_id,
        file: file.to_string(),
        thumb_url: Some(format!("/thumbs/{image_id}.jpg")),
        step: step.to_string(),
        boxes,
        af,
        af_kind: af_kind.map(str::to_string),
        stars,
        verdict: verdict.map(str::to_string),
        panning: None,
    }
}

/// Nine active lanes (one past the grid's budget, so the overflow cue is real),
/// one stalled lane, and one finished lane that must leave the grid.
fn fixture_workers() -> Vec<PipelineWorker> {
    let worker = |stage: &str,
                  index: i64,
                  state: &str,
                  waiting_for: Option<&str>,
                  current: Option<LaneFrame>,
                  last_report_at: Option<f64>| PipelineWorker {
        stage: stage.to_string(),
        worker_index: index,
        state: state.to_string(),
        waiting_for: waiting_for.map(str::to_string),
        file: current.as_ref().map(|frame| frame.file.clone()),
        step: current.as_ref().map(|frame| frame.step.clone()),
        ms_in_step: 480.0,
        lane: Some(index),
        last_report_at,
        current,
    };
    vec![
        worker(
            "detect",
            0,
            "busy",
            None,
            Some(frame_at(
                1000,
                "DSC_1041.CR3",
                "detect",
                vec![
                    box_of("car", 0.94, [0.18, 0.30, 0.55, 0.78]),
                    box_of("car", 0.61, [0.66, 0.36, 0.92, 0.69]),
                ],
                Some([0.22, 0.32, 0.50, 0.66]),
                Some("point"),
                None,
                None,
            )),
            Some(FIXTURE_NOW - 600.0),
        ),
        worker(
            "sharpness",
            1,
            "busy",
            None,
            Some(frame_at(
                1001,
                "DSC_1042.CR3",
                "sharpness",
                vec![box_of("car", 0.91, [0.30, 0.22, 0.72, 0.76])],
                Some([0.34, 0.26, 0.66, 0.60]),
                Some("point"),
                Some(4),
                Some("sharp"),
            )),
            Some(FIXTURE_NOW - 380.0),
        ),
        worker("sharpness", 2, "waiting", Some("detector"), None, None),
        worker(
            "faces",
            3,
            "busy",
            None,
            Some(frame_at(
                1002,
                "DSC_1043.CR3",
                "faces",
                vec![box_of("face", 0.87, [0.45, 0.30, 0.58, 0.42])],
                Some([0.38, 0.22, 0.70, 0.58]),
                Some("grid"),
                Some(3),
                Some("soft"),
            )),
            Some(FIXTURE_NOW - 900.0),
        ),
        worker(
            "faces",
            4,
            "paused",
            Some("paused"),
            Some(frame_at(
                1003,
                "DSC_1044.CR3",
                "faces",
                vec![box_of("car", 0.83, [0.26, 0.34, 0.58, 0.74])],
                None,
                None,
                Some(2),
                Some("blurred"),
            )),
            Some(FIXTURE_NOW - 1_400.0),
        ),
        worker("read", 5, "busy", None, None, Some(FIXTURE_NOW - 120.0)),
        // Past the report window: the lane says its last step, never "live".
        worker(
            "read",
            6,
            "working",
            None,
            Some(frame_at(
                1004,
                "DSC_1045.CR3",
                "read",
                vec![],
                None,
                None,
                None,
                None,
            )),
            Some(FIXTURE_NOW - STALL_MS - 10_000.0),
        ),
        worker(
            "identify:ocr",
            7,
            "busy",
            None,
            Some(frame_at(
                1005,
                "DSC_1046.CR3",
                "ocr",
                vec![box_of("plate", 0.90, [0.28, 0.55, 0.46, 0.63])],
                Some([0.28, 0.52, 0.48, 0.66]),
                Some("point"),
                Some(5),
                Some("sharp"),
            )),
            Some(FIXTURE_NOW - 240.0),
        ),
        // Idle: it belongs to the run but has no frame yet, so the cap hides
        // it first (busy and paused, then waiting, then idle).
        worker("detect", 8, "idle", None, None, None),
        // Finished: it leaves the grid (its result is in the strip).
        worker(
            "read",
            9,
            "done",
            None,
            Some(frame_at(
                1007,
                "DSC_1048.CR3",
                "read",
                vec![],
                None,
                None,
                Some(3),
                Some("sharp"),
            )),
            Some(FIXTURE_NOW - 2_000.0),
        ),
    ]
}

fn fixture_recent() -> Vec<ScanRecentFrame> {
    let frame = |image_id: i64,
                 file: &str,
                 verdict: &str,
                 stars: Option<i64>,
                 label: &str,
                 box_: Option<LaneBox>| ScanRecentFrame {
        image_id,
        thumb_url: format!("/thumbs/{image_id}.jpg"),
        subject: label.to_string(),
        verdict: verdict.to_string(),
        panning: None,
        label: Some(label.to_string()),
        file: Some(file.to_string()),
        stars,
        boxes: box_.into_iter().collect(),
        af: None,
        af_kind: None,
    };
    vec![
        frame(
            1005,
            "DSC_1046.CR3",
            "sharp",
            Some(5),
            crate::bridge::mock::FIXTURE_ALBUM_HILLCLIMB,
            Some(box_of("plate", 0.90, [0.28, 0.55, 0.46, 0.63])),
        ),
        frame(
            1004,
            "DSC_1045.CR3",
            "sharp",
            Some(4),
            crate::bridge::mock::FIXTURE_ALBUM_HILLCLIMB,
            None,
        ),
        frame(1003, "DSC_1044.CR3", "blurred", None, "Not read", None),
        frame(
            1002,
            "DSC_1043.CR3",
            "soft",
            Some(3),
            crate::bridge::mock::FIXTURE_ALBUM_HILLCLIMB,
            None,
        ),
        frame(
            1001,
            "DSC_1042.CR3",
            "sharp",
            Some(4),
            crate::bridge::mock::FIXTURE_ALBUM_HILLCLIMB,
            None,
        ),
        frame(
            1000,
            "DSC_1041.CR3",
            "sharp",
            Some(4),
            crate::bridge::mock::FIXTURE_ALBUM_HILLCLIMB,
            None,
        ),
    ]
}

// ---- The rows --------------------------------------------------------------

fn frac_box(box_: &[f64; 4]) -> (f32, f32, f32, f32) {
    let clamp = |value: f64| value.clamp(0.0, 1.0) as f32;
    (
        clamp(box_[0].min(box_[2])),
        clamp(box_[1].min(box_[3])),
        clamp(box_[0].max(box_[2])),
        clamp(box_[1].max(box_[3])),
    )
}

/// The one line centred in a lane with no picture yet. "Preparing the frame…"
/// is said only while a decode is genuinely pending (the payload named a
/// thumbnail, or the decoder holds the frame); a lane whose picture failed to
/// land says the file it holds — real data, never a guessed state.
fn empty_line(state: &str, text: &str, file: &str, thumb_pending: bool) -> String {
    if state == "idle" {
        translate("No frame yet")
    } else if state == "paused" {
        translate("Paused")
    } else if state == "waiting" {
        text.to_string()
    } else if thumb_pending {
        translate("Preparing the frame…")
    } else if !file.is_empty() {
        file.to_string()
    } else {
        translate("Waiting for a frame…")
    }
}

fn detections_line(count: usize) -> String {
    if count == 0 {
        return String::new();
    }
    tn(
        "1 detection",
        "{n} detections",
        count as f64,
        Some(&[("n", fmt_number(count as f64))]),
        None,
    )
}

fn stars_aria(stars: Option<i64>) -> String {
    match stars {
        Some(stars) => t(
            "{stars} stars",
            Some(&[("stars", stars.clamp(0, 5).to_string())]),
            None,
        ),
        None => translate("Not rated yet"),
    }
}

fn lane_rows(
    lanes: &[PipelineWorker],
    recent: &[ScanRecentFrame],
    images: &HashMap<i64, slint::Image>,
    pending: &HashSet<i64>,
    paused: bool,
) -> Vec<ScanLaneRow> {
    lanes
        .iter()
        .map(|worker| {
            let lane_state = lane_state(Some(worker), paused);
            let lane_text = lane_text(Some(worker), paused);
            let frame = lane_frame(worker, Some(recent));
            let number = lane_number(worker);
            let image_id = worker
                .current
                .as_ref()
                .map(|current| current.image_id)
                .or_else(|| {
                    let file = worker.file.as_deref()?;
                    recent
                        .iter()
                        .find(|recent| recent.file.as_deref() == Some(file))
                        .map(|recent| recent.image_id)
                })
                .unwrap_or(0);
            let image = images.get(&image_id).cloned().unwrap_or_default();
            // A decoded picture stands on its own: the payload's `thumb_url`
            // is empty through the early steps, but the decoder only lands a
            // picture it was handed a real path for.
            let has_image = image_id > 0 && images.contains_key(&image_id);
            let thumb_pending =
                image_id > 0 && (pending.contains(&image_id) || !frame.thumb_url.is_empty());
            let boxes: Vec<ScanBoxRowLocal> = frame
                .boxes
                .iter()
                .enumerate()
                .filter_map(|(index, box_)| {
                    let (x1, y1, x2, y2) = frac_box(&box_.box_);
                    if x2 <= x1 || y2 <= y1 {
                        return None;
                    }
                    Some(ScanBoxRowLocal {
                        x1,
                        y1,
                        x2,
                        y2,
                        role: box_role(box_, index, &frame.boxes, frame.af)
                            .unwrap_or("")
                            .to_string(),
                    })
                })
                .collect();
            let (af_x1, af_y1, af_x2, af_y2) = match frame.af {
                Some(af) => {
                    let (x1, y1, x2, y2) = frac_box(&af);
                    (x1, y1, x2, y2)
                }
                None => (0.0, 0.0, 0.0, 0.0),
            };
            let progress = step_progress(frame.step.as_deref(), &worker.stage);
            let (has_steps, steps, step_label) = match progress {
                Some(progress) => (
                    true,
                    progress
                        .steps
                        .iter()
                        .map(|step| ScanStepSeg {
                            state: step.state.into(),
                        })
                        .collect::<Vec<_>>(),
                    progress.label,
                ),
                None => (false, Vec::new(), String::new()),
            };
            // The legend keys the outlines on the picture: with no picture
            // drawn there is nothing to key, and with no boxes or AF area
            // there is nothing to say.
            let show_legend = has_image && (!frame.boxes.is_empty() || frame.af.is_some());
            let legend = if show_legend {
                box_legend(&frame.boxes, frame.af)
                    .into_iter()
                    .map(|item| ScanLegendRow {
                        kind: item.kind.into(),
                        label: item.label.into(),
                    })
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            let stage = stage_name(Some(&worker.stage));
            let worker_label = t("Worker {n}", Some(&[("n", format!("{number:02}"))]), None);
            let file_part = if frame.file.is_empty() {
                String::new()
            } else {
                format!(", {}", frame.file)
            };
            let aria = t(
                "Worker {n}, {stage}, {state}{file}",
                Some(&[
                    ("n", number.to_string()),
                    ("stage", stage.clone()),
                    ("state", lane_text.clone()),
                    ("file", file_part),
                ]),
                None,
            );
            // No verdict yet is shown as no verdict (the row keeps its fixed
            // height, blank): a guessed "Not measured yet" read as a result.
            let verdict = verdict_text(frame.verdict.as_deref(), frame.panning);
            let has_verdict = !verdict.is_empty();
            ScanLaneRow {
                key: lane_key(worker).into(),
                worker_label: worker_label.into(),
                stage: stage.into(),
                state: lane_state.into(),
                text: lane_text.clone().into(),
                file: frame.file.clone().into(),
                image: image.clone(),
                image_id: image_id as i32,
                has_image,
                boxes: model(boxes.into_iter().map(|row| row.into()).collect()),
                has_af: frame.af.is_some(),
                af_x1,
                af_y1,
                af_x2,
                af_y2,
                af_kind: frame.af_kind.clone().unwrap_or_default().into(),
                has_steps,
                steps: model(steps),
                step_label: step_label.into(),
                stars: stars_text(frame.stars.map(|stars| stars as f64)).into(),
                has_stars: frame.stars.is_some(),
                stars_aria: stars_aria(frame.stars).into(),
                verdict: verdict.into(),
                has_verdict,
                detections: detections_line(frame.boxes.len()).into(),
                has_detections: !frame.boxes.is_empty(),
                thumb_pending,
                show_legend,
                legend: model(legend),
                empty: if has_image {
                    String::new()
                } else {
                    empty_line(lane_state, &lane_text, &frame.file, thumb_pending)
                }
                .into(),
                aria: aria.into(),
            }
        })
        .collect()
}

/// The row before it becomes a Slint struct, so the box conversion can build it
/// without naming the generated type early.
struct ScanBoxRowLocal {
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    role: String,
}

impl From<ScanBoxRowLocal> for crate::ScanBoxRow {
    fn from(row: ScanBoxRowLocal) -> Self {
        crate::ScanBoxRow {
            x1: row.x1,
            y1: row.y1,
            x2: row.x2,
            y2: row.y2,
            role: row.role.into(),
        }
    }
}

fn recent_rows(
    recent: &[ScanRecentFrame],
    images: &HashMap<i64, slint::Image>,
) -> Vec<ScanRecentRow> {
    strip_items(&[], recent, STRIP)
        .into_iter()
        .filter_map(|item| item.frame)
        // A finished frame joins the strip only once its picture has decoded:
        // a "Making the thumbnail" plate would sit there for the whole scan
        // whenever the decode lagged, so the slot waits for the frame itself.
        .filter(|frame| images.contains_key(&frame.image_id))
        .map(|frame| {
            let image = images.get(&frame.image_id).cloned().unwrap_or_default();
            let verdict = verdict_text(Some(&frame.verdict), frame.panning.unwrap_or(false));
            let verdict_line = if verdict.is_empty() {
                translate("Frame")
            } else {
                verdict
            };
            let aria = [frame.file.clone().unwrap_or_default(), verdict_line.clone()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            let aria = if aria.is_empty() {
                translate("Frame")
            } else {
                aria
            };
            ScanRecentRow {
                image_id: frame.image_id as i32,
                image: image.clone(),
                has_image: images.contains_key(&frame.image_id),
                verdict: verdict_line.into(),
                label: frame
                    .label
                    .clone()
                    .filter(|label| !label.is_empty())
                    .unwrap_or_else(|| translate("Not read"))
                    .into(),
                stars: stars_text(frame.stars.map(|stars| stars as f64)).into(),
                file: frame.file.clone().unwrap_or_default().into(),
                tone: frame.verdict.clone().into(),
                aria: aria.into(),
            }
        })
        .collect()
}

// ---- The worker-count rail -------------------------------------------------

fn pool_limit<'a>(limits: &'a WorkerLimits, id: &str) -> &'a WorkerLimit {
    match id {
        "detect" => &limits.detect,
        "preview" => &limits.preview,
        "identify" => &limits.identify,
        _ => &limits.cull,
    }
}

fn pool_rows(ctl: &Ctl) -> Vec<ScanPoolRow> {
    let limits = ctl.limits.borrow();
    let Some(limits) = limits.as_ref() else {
        return Vec::new();
    };
    let settings = ctl.settings.borrow();
    let concurrency = concurrency_view(None, Some(&settings));
    // When both models run locally, the identify pool is replaced by the
    // decision and vision seats, exactly as React's WorkerPanel filters it.
    let mut rows: Vec<ScanPoolRow> = WORKER_POOLS
        .iter()
        .filter(|pool| !(concurrency.visible && pool.id == "identify"))
        .map(|pool| {
            let limit = pool_limit(limits, pool.id);
            let label = translate(pool.label);
            let hint = limit
                .hint
                .as_deref()
                .filter(|hint| !hint.is_empty())
                .map(engine_text_str)
                .unwrap_or_else(|| translate(pool.hint));
            let fewer = t(
                "Fewer {pool} workers",
                Some(&[("pool", label.to_lowercase())]),
                None,
            );
            let more = t(
                "More {pool} workers",
                Some(&[("pool", label.to_lowercase())]),
                None,
            );
            ScanPoolRow {
                id: pool.key.into(),
                label: label.into(),
                hint: hint.into(),
                count: limit.current.to_string().into(),
                fewer: fewer.into(),
                more: more.into(),
                can_less: limit.current > limit.min,
                can_more: limit.current < limit.max,
            }
        })
        .collect();
    // The decision and vision seats share the identify cap and are only shown
    // when both models run locally, as React's WorkerPanel does.
    if concurrency.visible {
        let max_identify = limits.identify.max.max(1);
        for (label, hint, key, current, fallback) in [
            (
                "Decision",
                "Decision model queue",
                concurrency.seats.decision_key,
                concurrency.seats.decision,
                1,
            ),
            (
                "Vision",
                "Vision model workers",
                concurrency.seats.vision_key,
                concurrency.seats.vision,
                2,
            ),
        ] {
            let limit = WorkerLimit {
                current: current.clamp(1, max_identify),
                min: 1,
                max: max_identify,
                default: fallback,
                live: limits.identify.live,
                hint: None,
            };
            let label = translate(label);
            let fewer = t(
                "Fewer {pool} workers",
                Some(&[("pool", label.to_lowercase())]),
                None,
            );
            let more = t(
                "More {pool} workers",
                Some(&[("pool", label.to_lowercase())]),
                None,
            );
            rows.push(ScanPoolRow {
                id: key.into(),
                label: label.into(),
                hint: translate(hint).into(),
                count: limit.current.to_string().into(),
                fewer: fewer.into(),
                more: more.into(),
                can_less: limit.current > 1,
                can_more: limit.current < max_identify,
            });
        }
    }
    rows
}

fn panel_note(ctl: &Ctl) -> String {
    let limits = ctl.limits.borrow();
    let Some(limits) = limits.as_ref() else {
        return String::new();
    };
    let later = WORKER_POOLS
        .iter()
        .any(|pool| !pool_limit(limits, pool.id).live);
    let scanning = ctl.run_active.get();
    let note = if later {
        if scanning {
            translate("Applies next scan. This one keeps the pools it started with.")
        } else {
            translate("Applies to the next scan.")
        }
    } else {
        translate("Changes apply right away.")
    };
    let cores = t(
        "{n} cores",
        Some(&[("n", fmt_number(limits.cores as f64))]),
        None,
    );
    format!("{note} {cores}.")
}

// ---- The state -------------------------------------------------------------

impl Ctl {
    /// Store one run and redraw every row it feeds.
    pub(crate) fn set_run(
        &self,
        app: &App,
        workers: Vec<PipelineWorker>,
        recent: Vec<ScanRecentFrame>,
        paused: bool,
        run_active: bool,
        phase: String,
        waiting: String,
    ) {
        // Live paths are published after the JPEG is written. The demo's
        // placeholder URLs are not real files; use its engine instead.
        if !self.demo {
            let mut paths = self.thumb_paths.borrow_mut();
            for worker in &workers {
                if let Some(current) = &worker.current {
                    if let Some(url) = current.thumb_url.as_deref() {
                        let path = PathBuf::from(url);
                        if current.image_id > 0 && !url.is_empty() {
                            paths.insert(current.image_id, path);
                        }
                    }
                }
            }
            for frame in &recent {
                let path = PathBuf::from(&frame.thumb_url);
                if frame.image_id > 0 && !frame.thumb_url.is_empty() {
                    paths.insert(frame.image_id, path);
                }
            }
        }
        *self.workers.borrow_mut() = workers;
        *self.recent.borrow_mut() = recent;
        self.paused.set(paused);
        self.run_active.set(run_active);
        *self.phase.borrow_mut() = phase;
        *self.waiting.borrow_mut() = waiting;
        self.refresh(app);
    }

    /// Redraw the rows from the state a test or a screen set directly.
    #[cfg(test)]
    pub(crate) fn sync(&self, app: &App) {
        self.refresh(app);
    }

    /// The filter the flow sets, the density the head sets, and what is drawn.
    fn refresh(&self, app: &App) {
        let scan = app.global::<ScanWorkersState>();
        let flow = app.global::<ScanFlowState>();
        let filter = flow.get_filter().to_string();
        *self.last_filter.borrow_mut() = filter.clone();
        let density = match scan.get_density().as_str() {
            "cards" => GridDensity::Cards,
            "tiles" => GridDensity::Tiles,
            _ => GridDensity::Auto,
        };
        let show_all = scan.get_show_all();
        let now = self.clock.get().unwrap_or_else(now_ms);
        let workers = self.workers.borrow();
        let recent = self.recent.borrow();
        let active = active_workers(
            Some(&workers),
            ActiveWorkersOptions {
                now,
                stall_ms: STALL_MS,
                filter: (!filter.is_empty()).then_some(filter.as_str()),
                cap: CAP,
                all: show_all,
                paused: self.paused.get(),
                identify: false,
                run_active: self.run_active.get(),
            },
        );
        let images = self.images.borrow();
        let pending: HashSet<i64> = self.held.borrow().keys().copied().collect();
        let rows = lane_rows(&active.lanes, &recent, &images, &pending, self.paused.get());
        let recent_rows = recent_rows(&recent, &images);
        let tiles = worker_grid_mode(rows.len() as f64, false, density) == "tiles";
        let (columns, rail_under) = grid_columns(app, tiles);
        scan.set_tiles(tiles);
        scan.set_columns(columns);
        scan.set_rail_under(rail_under);
        update_rows(scan.get_lanes(), rows, |rows| scan.set_lanes(rows));
        update_rows(scan.get_recent(), recent_rows.clone(), |rows| scan.set_recent(rows));
        scan.set_has_recent(!recent_rows.is_empty());
        scan.set_recent_note(
            if recent_rows.is_empty() {
                String::new()
            } else {
                translate("newest first")
            }
            .into(),
        );
        let shown = active.lanes.len();
        let live = active
            .lanes
            .iter()
            .filter(|worker| lane_state(Some(*worker), self.paused.get()) == "busy")
            .count();
        scan.set_shown_count(shown as i32);
        scan.set_live_count(live as i32);
        let stalled = active
            .lanes
            .iter()
            .filter(|worker| lane_state(Some(*worker), self.paused.get()) == "stalled")
            .count();
        scan.set_stalled_count(stalled as i32);
        scan.set_counts_text(
            if live > 0 {
                format!(
                    "{} · {} {}",
                    t("{n} live", Some(&[("n", live.to_string())]), None),
                    shown,
                    translate("shown")
                )
            } else {
                format!("{} {}", shown, translate("shown"))
            }
            .into(),
        );
        scan.set_hidden(active.hidden as i32);
        let total = shown + active.hidden;
        scan.set_show_more(show_all || active.hidden > 0);
        scan.set_has_overflow(active.hidden > 0 && !show_all);
        let more_label = if show_all {
            translate("Show the busiest only")
        } else {
            tn(
                "Show all {n} scan worker",
                "Show all {n} scan workers",
                total as f64,
                Some(&[("n", fmt_number(total as f64))]),
                None,
            )
        };
        scan.set_more_label(more_label.clone().into());
        scan.set_overflow_aria(more_label.into());
        scan.set_overflow_label(
            if active.hidden > 0 {
                t(
                    "+{n} more {workers} below",
                    Some(&[
                        ("n", active.hidden.to_string()),
                        (
                            "workers",
                            tn(
                                "worker",
                                "workers",
                                active.hidden as f64,
                                Some(&[("n", fmt_number(active.hidden as f64))]),
                                None,
                            ),
                        ),
                    ]),
                    None,
                )
            } else {
                translate("More below")
            }
            .into(),
        );
        let barrier = active.lanes.is_empty() && filter.is_empty() && {
            let phase = self.phase.borrow();
            phase.as_str() == "group" || phase.as_str() == "pick"
        };
        scan.set_barrier(barrier);
        if barrier {
            let phase = self.phase.borrow().clone();
            let total_frames = app.global::<ScanLive>().get_total();
            scan.set_barrier_title(
                if phase == "group" {
                    translate("Grouping")
                } else {
                    translate("Picking")
                }
                .into(),
            );
            scan.set_barrier_note(
                if phase == "group" {
                    t(
                        "Matching {count} frames into bursts. This step has no workers to show.",
                        Some(&[("count", fmt_number(total_frames as f64))]),
                        None,
                    )
                } else {
                    translate(
                        "Ranking each burst for a suggested keeper. This step has no workers to show.",
                    )
                }
                .into(),
            );
        }
        scan.set_empty(!barrier && active.lanes.is_empty());
        let live = app.global::<ScanLive>();
        scan.set_step_fraction(if filter.is_empty() && live.get_total() > 0 && self.run_active.get() {
            (live.get_done() as f32 / live.get_total() as f32).clamp(0.0, 1.0)
        } else {
            -1.0
        });
        scan.set_empty_note(
            if !filter.is_empty() {
                translate("No workers on this stage right now.")
            } else {
                let waiting = self.waiting.borrow().clone();
                if waiting.is_empty() {
                    // No phase names no waiting run (the idle real page):
                    // the waiting sentence belongs to a run in flight.
                    if self.phase.borrow().is_empty() {
                        String::new()
                    } else {
                        waiting_line(Some(&self.phase.borrow()), 0.0, 0.0)
                    }
                } else {
                    waiting
                }
            }
            .into(),
        );
        update_rows(scan.get_pools(), pool_rows(self), |rows| scan.set_pools(rows));
        scan.set_panel_note(panel_note(self).into());
        let cores = self
            .limits
            .borrow()
            .as_ref()
            .map(|limits| limits.cores)
            .unwrap_or(0);
        scan.set_cores(cores as i32);
        scan.set_has_limits(cores > 0);
        // Ask for every frame the run holds — from the raw lanes and recent
        // list, not the drawn rows: the strip now waits for decoded frames,
        // and its decoders must still be fed.
        let mut ids: Vec<i64> = active
            .lanes
            .iter()
            .filter_map(|worker| {
                worker.current.as_ref().map(|current| current.image_id).or_else(|| {
                    let file = worker.file.as_deref()?;
                    recent
                        .iter()
                        .find(|frame| frame.file.as_deref() == Some(file))
                        .map(|frame| frame.image_id)
                })
            })
            .chain(recent.iter().map(|frame| frame.image_id))
            .filter(|id| *id > 0)
            .collect();
        drop(images);
        drop(recent);
        drop(workers);
        ids.sort_unstable();
        ids.dedup();
        if on_scan(app) {
            for id in ids {
                self.request_thumb(id);
            }
        }
    }

    /// Ask for a frame's picture unless it has one, failed out, or waits.
    fn request_thumb(&self, id: i64) {
        if self.images.borrow().contains_key(&id) || self.held.borrow().contains_key(&id)
            || self.retry_at.borrow().contains_key(&id) {
            return;
        }
        let Some(path) = self.thumb_path(id) else {
            return;
        };
        if !self.asked.borrow_mut().insert(id) {
            return;
        }
        self.held.borrow_mut().insert(id, Pending::new());
        self.thumbs
            .request(id, path, THUMB_PX, VISIBLE, self.generation.get());
    }

    fn clear_caches(&self, app: &App) {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.images.borrow_mut().clear();
        self.image_order.borrow_mut().clear();
        self.thumb_paths.borrow_mut().clear();
        self.held.borrow_mut().clear();
        self.asked.borrow_mut().clear();
        self.tries.borrow_mut().clear();
        self.retry_at.borrow_mut().clear();
        if self.inspected_id.get().is_some() {
            self.close_inspected(app);
        }
    }

    fn visible_ids(&self) -> HashSet<i64> {
        let mut visible = HashSet::new();
        for worker in self.workers.borrow().iter() {
            if let Some(current) = &worker.current {
                if current.image_id > 0 {
                    visible.insert(current.image_id);
                }
            }
        }
        for frame in self.recent.borrow().iter() {
            if frame.image_id > 0 {
                visible.insert(frame.image_id);
            }
        }
        visible
    }

    fn cache_image(&self, id: i64, image: slint::Image) {
        let mut images = self.images.borrow_mut();
        let mut order = self.image_order.borrow_mut();
        images.insert(id, image);
        order.retain(|existing| *existing != id);
        order.push_back(id);
        if images.len() > MAX_IMAGES {
            let visible = self.visible_ids();
            let mut idx = 0;
            while images.len() > MAX_IMAGES && idx < order.len() {
                let candidate = order[idx];
                if !visible.contains(&candidate) {
                    order.remove(idx);
                    images.remove(&candidate);
                    self.asked.borrow_mut().remove(&candidate);
                } else {
                    idx += 1;
                }
            }
            while images.len() > MAX_IMAGES {
                if let Some(oldest) = order.pop_front() {
                    images.remove(&oldest);
                    self.asked.borrow_mut().remove(&oldest);
                } else {
                    break;
                }
            }
        }
    }

    fn thumb_path(&self, id: i64) -> Option<PathBuf> {
        // Never wait for the catalog reader while a scan holds its lock.
        if let Some(path) = self.thumb_paths.borrow().get(&id) {
            if path.is_file() {
                return Some(path.clone());
            }
        }
        let engine = self.engine.borrow();
        let engine = engine.as_ref()?;
        engine
            .preview_candidate(id)
            .map(|p| p.with_file_name(format!("thumb-{id}.jpg")))
            .filter(|p| p.is_file())
            .or_else(|| engine.thumb_path(id))
    }

    /// Take what the decoders left: a landed picture, or a retry with backoff
    /// while the scan is running.
    fn drain(&self, app: &App) {
        let mut landed = false;
        while let Ok(event) = self.events.try_recv() {
            match event {
                ThumbEvent::Ready {
                    id,
                    px,
                    generation,
                    picture,
                    pending,
                    ..
                } => {
                    drop(pending);
                    if px == PREVIEW_PX {
                        if generation >= self.generation.get()
                            && self.inspected_id.get() == Some(id)
                        {
                            let scan = app.global::<ScanState>();
                            scan.set_inspected_image(picture.to_image());
                            scan.set_inspected_has_image(true);
                        }
                        continue;
                    }
                    self.held.borrow_mut().remove(&id);
                    self.tries.borrow_mut().remove(&id);
                    self.retry_at.borrow_mut().remove(&id);
                    if generation < self.generation.get() {
                        continue;
                    }
                    self.cache_image(id, picture.to_image());
                    landed = true;
                }
                ThumbEvent::Failed {
                    id, px, pending, ..
                } => {
                    drop(pending);
                    if px == PREVIEW_PX {
                        continue;
                    }
                    self.held.borrow_mut().remove(&id);
                    let tries = self.tries.borrow().get(&id).copied().unwrap_or(0) + 1;
                    self.tries.borrow_mut().insert(id, tries);
                    self.asked.borrow_mut().remove(&id);
                    if !self.run_active.get() && tries >= 3 {
                        continue;
                    }
                    let delay_ms =
                        (1_500u64.saturating_mul(1u64 << tries.saturating_sub(1).min(2))).min(6_000);
                    self.retry_at
                        .borrow_mut()
                        .insert(id, Instant::now() + Duration::from_millis(delay_ms));
                }
            }
        }
        if landed {
            self.refresh(app);
        }
        let now = Instant::now();
        let due: Vec<i64> = self
            .retry_at
            .borrow()
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(id, _)| *id)
            .collect();
        for id in due {
            self.retry_at.borrow_mut().remove(&id);
            self.request_thumb(id);
        }
    }

    fn tick(&self, app: &App) {
        if !on_scan(app) {
            return;
        }
        self.drain(app);
        let width = grid_key(app);
        if (width - self.width.get()).abs() > 0.5 {
            self.width.set(width);
            self.refresh(app);
            return;
        }
        let flow = app.global::<ScanFlowState>();
        if flow.get_filter() != *self.last_filter.borrow() {
            self.refresh(app);
            return;
        }
        if !self.follow.get() {
            return;
        }
        let live = app.global::<ScanLive>();
        if live.get_job_id() < 0 || live.get_state().is_empty() {
            // Idle engine. A demo page keeps its fixture (a `--mock` run has
            // no live run of its own to show); a real run that had one clears
            // its lanes and recent frames instead of leaving the last — or
            // any fixture — workers on screen.
            if !self.demo && self.run_active.get() {
                self.last_job_id.set(-1);
                self.fingerprint.set(0);
                self.clock.set(None);
                self.clear_caches(app);
                self.set_run(
                    app,
                    Vec::new(),
                    Vec::new(),
                    false,
                    false,
                    String::new(),
                    String::new(),
                );
            }
            return;
        }
        let live_job_id = live.get_job_id() as i64;
        if live_job_id != self.last_job_id.get() {
            self.last_job_id.set(live_job_id);
            self.fingerprint.set(0);
            self.clear_caches(app);
        }
        let state = live.get_state().to_string();
        let paused = app.global::<crate::ScanState>().get_paused();
        let run_active = !state.is_empty()
            && !matches!(
                state.as_str(),
                "done" | "done_errors" | "stopped" | "error" | "failed"
            );
        let now = now_ms();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        live_job_id.hash(&mut hasher);
        state.hash(&mut hasher);
        paused.hash(&mut hasher);
        live.get_stage().hash(&mut hasher);
        live.get_done().hash(&mut hasher);
        live.get_total().hash(&mut hasher);
        live.get_workers().row_count().hash(&mut hasher);
        for worker in live.get_workers().iter() {
            worker.stage.hash(&mut hasher);
            worker.state.hash(&mut hasher);
            worker.file.hash(&mut hasher);
            worker.step.hash(&mut hasher);
            worker.waiting_for.hash(&mut hasher);
            worker.lane.hash(&mut hasher);
            worker.has_current.hash(&mut hasher);
            // The frame the lane holds: thumb, boxes, AF and verdict land
            // within one step while stage/file/step stand still, and the old
            // fingerprint missed every one of them — lanes sat on
            // "Preparing the frame…" with the thumbnail already on disk.
            let current = &worker.current;
            current.image_id.hash(&mut hasher);
            current.file.hash(&mut hasher);
            current.step.hash(&mut hasher);
            current.thumb_url.hash(&mut hasher);
            current.boxes.row_count().hash(&mut hasher);
            for land_box in current.boxes.iter() {
                land_box.cls.hash(&mut hasher);
                land_box.conf.to_bits().hash(&mut hasher);
                land_box.x1.to_bits().hash(&mut hasher);
                land_box.y1.to_bits().hash(&mut hasher);
                land_box.x2.to_bits().hash(&mut hasher);
                land_box.y2.to_bits().hash(&mut hasher);
            }
            current.has_af.hash(&mut hasher);
            current.af_x1.to_bits().hash(&mut hasher);
            current.af_y1.to_bits().hash(&mut hasher);
            current.af_x2.to_bits().hash(&mut hasher);
            current.af_y2.to_bits().hash(&mut hasher);
            current.af_kind.hash(&mut hasher);
            current.stars.hash(&mut hasher);
            current.verdict.hash(&mut hasher);
            current.panning.hash(&mut hasher);
        }
        live.get_recent().row_count().hash(&mut hasher);
        for frame in live.get_recent().iter() {
            frame.image_id.hash(&mut hasher);
            frame.thumb_url.hash(&mut hasher);
            frame.file.hash(&mut hasher);
            frame.label.hash(&mut hasher);
            frame.verdict.hash(&mut hasher);
            frame.stars.hash(&mut hasher);
            frame.boxes.row_count().hash(&mut hasher);
        }
        if !paused && run_active {
            (((now / 1_000.0) as u64) * 31).hash(&mut hasher);
        }
        let fingerprint = hasher.finish();
        if fingerprint == self.fingerprint.get() {
            return;
        }
        self.fingerprint.set(fingerprint);
        // Keep live waiting workers visible; hide only truly unused idle ones.
        let workers = live
            .get_workers()
            .iter()
            .filter(|worker| {
                !(worker.state == "idle" && !worker.has_current && worker.file.is_empty())
            })
            .map(|worker| from_live_worker(&worker))
            .collect();
        let recent = live
            .get_recent()
            .iter()
            .map(|frame| from_live_frame(&frame))
            .collect();
        let phase = live.get_stage().to_string();
        let waiting = waiting_line(
            Some(&phase),
            live.get_done() as f64,
            live.get_total() as f64,
        );
        self.clock.set(None);
        self.set_run(app, workers, recent, paused, run_active, phase, waiting);
    }
}

/// The width key the fold's card columns are measured against: the window, the
/// sidebar and whether it shows. Rust holds it so the grid asks no layout for
/// its own width (which would be a binding loop in Slint).
/// Whether the page that draws the lanes is the one on screen.
fn on_scan(app: &App) -> bool {
    app.global::<AppState>().get_page() == "scan"
}

fn grid_key(app: &App) -> f64 {
    let shell = app.global::<Shell>();
    let side = if shell.get_side_live() && !shell.get_side_hidden() {
        shell.get_side_width() as f64
    } else {
        0.0
    };
    shell.get_window_width() as f64 * 10_000.0
        + side
        + if shell.get_side_hidden() {
            100_000_000.0
        } else {
            0.0
        }
}

/// How many cards a row holds and where the rail sits, for the two-column
/// Studio Bench body: from 960 px of page width the 224 px left column carries
/// the stage list and rail cards together (`rail = 0`); below 960 px the rail
/// stacks underneath while the stage column is 176 px (or 48 px under 548 px).
/// Mirrors `scan.slint`'s breakpoints exactly.
fn grid_columns(app: &App, tiles: bool) -> (i32, bool) {
    let shell = app.global::<Shell>();
    let side = if shell.get_side_live() && !shell.get_side_hidden() {
        shell.get_side_width()
    } else {
        0.0
    };
    let page = (shell.get_window_width() - side - 56.0).clamp(320.0, 1680.0);
    let rail_under = page < 960.0;
    let stages = if page >= 960.0 {
        224.0
    } else if page >= 548.0 {
        176.0
    } else {
        48.0
    };
    let gap = if rail_under { 12.0 } else { 16.0 };
    let workers = (page - stages - gap).max(280.0);
    let least = if tiles { 320.0 } else { 280.0 };
    (
        (((workers + 12.0) / (least + 12.0)).floor() as i32).max(1),
        rail_under,
    )
}

fn from_live_worker(worker: &WorkerLane) -> PipelineWorker {
    PipelineWorker {
        stage: worker.stage.to_string(),
        worker_index: worker.worker_index as i64,
        state: worker.state.to_string(),
        waiting_for: Some(worker.waiting_for.to_string()).filter(|value| !value.is_empty()),
        file: Some(worker.file.to_string()).filter(|value| !value.is_empty()),
        step: Some(worker.step.to_string()).filter(|value| !value.is_empty()),
        ms_in_step: worker.ms_in_step as f64,
        lane: Some(worker.lane as i64),
        last_report_at: (worker.last_report_at > 0.0).then_some(worker.last_report_at as f64),
        current: worker.has_current.then(|| LaneFrame {
            image_id: worker.current.image_id as i64,
            file: worker.current.file.to_string(),
            thumb_url: Some(worker.current.thumb_url.to_string()).filter(|value| !value.is_empty()),
            step: worker.current.step.to_string(),
            boxes: worker
                .current
                .boxes
                .iter()
                .map(|box_| LaneBox {
                    cls: box_.cls.to_string(),
                    conf: box_.conf as f64,
                    box_: [
                        box_.x1 as f64,
                        box_.y1 as f64,
                        box_.x2 as f64,
                        box_.y2 as f64,
                    ],
                })
                .collect(),
            af: worker.current.has_af.then_some([
                worker.current.af_x1 as f64,
                worker.current.af_y1 as f64,
                worker.current.af_x2 as f64,
                worker.current.af_y2 as f64,
            ]),
            af_kind: Some(worker.current.af_kind.to_string()).filter(|value| !value.is_empty()),
            stars: (worker.current.stars > 0).then_some(worker.current.stars as i64),
            verdict: Some(worker.current.verdict.to_string()).filter(|value| !value.is_empty()),
            panning: Some(worker.current.panning),
        }),
    }
}

fn from_live_frame(frame: &crate::RecentFrame) -> ScanRecentFrame {
    ScanRecentFrame {
        image_id: frame.image_id as i64,
        thumb_url: frame.thumb_url.to_string(),
        subject: frame.subject.to_string(),
        verdict: frame.verdict.to_string(),
        panning: Some(frame.panning),
        label: Some(frame.label.to_string()).filter(|value| !value.is_empty()),
        file: Some(frame.file.to_string()).filter(|value| !value.is_empty()),
        stars: (frame.stars > 0).then_some(frame.stars as i64),
        boxes: frame
            .boxes
            .iter()
            .map(|box_| LaneBox {
                cls: box_.cls.to_string(),
                conf: box_.conf as f64,
                box_: [
                    box_.x1 as f64,
                    box_.y1 as f64,
                    box_.x2 as f64,
                    box_.y2 as f64,
                ],
            })
            .collect(),
        af: frame.has_af.then_some([
            frame.af_x1 as f64,
            frame.af_y1 as f64,
            frame.af_x2 as f64,
            frame.af_y2 as f64,
        ]),
        af_kind: Some(frame.af_kind.to_string()).filter(|value| !value.is_empty()),
    }
}

fn wire(ctl: &Rc<Ctl>) {
    let weak = ctl.app.clone();
    let controller = ctl.clone();
    if let Some(app) = weak.upgrade() {
        app.global::<ScanWorkersState>()
            .on_set_density(move |density| {
                let Some(app) = weak.upgrade() else { return };
                app.global::<ScanWorkersState>().set_density(density);
                controller.refresh(&app);
            });
    }
    let weak = ctl.app.clone();
    let controller = ctl.clone();
    if let Some(app) = weak.upgrade() {
        app.global::<ScanWorkersState>()
            .on_show_all_now(move |all| {
                let Some(app) = weak.upgrade() else { return };
                app.global::<ScanWorkersState>().set_show_all(all);
                controller.refresh(&app);
            });
    }
    let weak = ctl.app.clone();
    let controller = ctl.clone();
    if let Some(app) = weak.upgrade() {
        app.global::<ScanWorkersState>().on_fewer(move |key| {
            let Some(app) = weak.upgrade() else { return };
            controller.step_pool(&app, key.as_str(), -1);
        });
    }
    let weak = ctl.app.clone();
    let controller = ctl.clone();
    if let Some(app) = weak.upgrade() {
        app.global::<ScanWorkersState>().on_more(move |key| {
            let Some(app) = weak.upgrade() else { return };
            controller.step_pool(&app, key.as_str(), 1);
        });
    }
    let weak = ctl.app.clone();
    let controller = ctl.clone();
    if let Some(app) = weak.upgrade() {
        app.global::<ScanWorkersState>()
            .on_open_frame(move |image_id| {
                let Some(app) = weak.upgrade() else { return };
                controller.open_frame(&app, image_id as i64);
            });
    }
    let weak = ctl.app.clone();
    let controller = ctl.clone();
    if let Some(app) = weak.upgrade() {
        app.global::<ScanState>().on_close_inspected(move || {
            let Some(app) = weak.upgrade() else { return };
            controller.close_inspected(&app);
        });
    }
}

impl Ctl {
    fn close_inspected(&self, app: &App) {
        self.inspected_id.set(None);
        let scan = app.global::<ScanState>();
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

    /// Open a worker or recent frame in the Scan-scoped frame inspector
    /// without mutating IdentifyDetailState, IdentifyState, or DetailsFold.
    fn open_frame(&self, app: &App, image_id: i64) {
        let recent_match = self
            .recent
            .borrow()
            .iter()
            .find(|frame| frame.image_id == image_id)
            .cloned();
        let worker_match = self
            .workers
            .borrow()
            .iter()
            .find(|worker| {
                worker
                    .current
                    .as_ref()
                    .is_some_and(|frame| frame.image_id == image_id)
            })
            .cloned();
        let (file, verdict_raw, panning, stars, boxes, af, af_kind, context_label, timing) =
            if let Some(frame) = recent_match {
                (
                    frame.file.unwrap_or_default(),
                    frame.verdict,
                    frame.panning.unwrap_or(false),
                    frame.stars,
                    frame.boxes,
                    frame.af,
                    frame.af_kind,
                    (
                        translate("Subject"),
                        frame
                            .label
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| translate("Not read")),
                    ),
                    String::new(),
                )
            } else if let Some(worker) = worker_match {
                let frame = worker.current.unwrap();
                let timing = if worker.ms_in_step > 0.0 {
                    format!("{:.0} ms", worker.ms_in_step)
                } else {
                    String::new()
                };
                (
                    frame.file,
                    frame.verdict.unwrap_or_default(),
                    frame.panning.unwrap_or(false),
                    frame.stars,
                    frame.boxes,
                    frame.af,
                    frame.af_kind,
                    (translate("Stage"), stage_name(Some(&worker.stage))),
                    timing,
                )
            } else {
                return;
            };

        let verdict = verdict_text(Some(verdict_raw.as_str()), panning);
        let verdict_display = if verdict.is_empty() {
            translate("Not measured")
        } else {
            verdict
        };
        let score = stars_text(stars.map(|s| s as f64));
        let af_text = match (af, af_kind.as_deref()) {
            (Some(_), Some("point")) => translate("Point"),
            (Some(_), Some("grid")) => translate("Grid"),
            (Some(_), _) => translate("Recorded"),
            (None, _) => translate("None"),
        };
        let detections_text = if boxes.is_empty() {
            translate("0")
        } else {
            fmt_number(boxes.len() as f64)
        };
        let facts = vec![
            ScanFoundRow {
                label: translate("File").into(),
                value: file.clone().into(),
                zero: file.is_empty(),
            },
            ScanFoundRow {
                label: translate("Verdict").into(),
                value: verdict_display.clone().into(),
                zero: verdict_raw.is_empty(),
            },
            ScanFoundRow {
                label: translate("Rating").into(),
                value: if score.is_empty() {
                    translate("Unrated")
                } else {
                    score.clone()
                }
                .into(),
                zero: stars.is_none(),
            },
            ScanFoundRow {
                label: translate("Detections").into(),
                value: detections_text.into(),
                zero: boxes.is_empty(),
            },
            ScanFoundRow {
                label: translate("Autofocus").into(),
                value: af_text.into(),
                zero: af.is_none(),
            },
            ScanFoundRow {
                label: context_label.0.into(),
                value: context_label.1.into(),
                zero: false,
            },
        ];

        self.inspected_id.set(Some(image_id));
        let cached_image = self.images.borrow().get(&image_id).cloned();
        let has_cached = cached_image.is_some();
        let scan = app.global::<ScanState>();
        scan.set_inspected_open(true);
        scan.set_inspected_file(file.into());
        scan.set_inspected_verdict(verdict_display.into());
        scan.set_inspected_verdict_tone(verdict_raw.into());
        scan.set_inspected_score(score.into());
        scan.set_inspected_timing(timing.into());
        scan.set_inspected_has_image(has_cached);
        scan.set_inspected_image(cached_image.unwrap_or_default());
        scan.set_inspected_facts(model(facts));

        // Request a 1200 px preview asynchronously (falling back to thumb).
        let preview_path = {
            let engine = self.engine.borrow();
            engine.as_ref().and_then(|engine| {
                engine
                    .preview_path_cached(image_id)
                    .or_else(|| engine.preview_candidate(image_id).filter(|p| p.is_file()))
                    .or_else(|| engine.thumb_path(image_id))
            })
        };
        if let Some(path) = preview_path {
            self.thumbs
                .request(image_id, path, PREVIEW_PX, VISIBLE, self.generation.get());
        }
    }

    /// One press of a pool's − or +: clamp into the pool's own range, show it
    /// at once (React does the same), then save the one key the pool owns.
    fn step_pool(&self, app: &App, key: &str, delta: i64) {
        let next = match key {
            // The seats are settings keys, not pool caps: clamp them into the
            // identify pool's range and write the preference back.
            "identify_decision_workers" | "identify_vision_workers" => {
                let max = self
                    .limits
                    .borrow()
                    .as_ref()
                    .map(|limits| limits.identify.max.max(1))
                    .unwrap_or(4);
                let fallback = if key == "identify_decision_workers" {
                    1
                } else {
                    2
                };
                let current = self
                    .settings
                    .borrow()
                    .get(key)
                    .and_then(serde_json::Value::as_i64)
                    .filter(|value| *value > 0)
                    .unwrap_or(fallback);
                let next = (current + delta).clamp(1, max);
                if next == current {
                    return;
                }
                self.settings
                    .borrow_mut()
                    .insert(key.to_string(), json!(next));
                next
            }
            _ => {
                let mut limits = self.limits.borrow_mut();
                let Some(limits) = limits.as_mut() else {
                    return;
                };
                let Some(limit) = limit_mut(limits, key) else {
                    return;
                };
                let next = clamp_workers((limit.current + delta) as f64, limit);
                if next == limit.current {
                    return;
                }
                limit.current = next;
                next
            }
        };
        self.refresh(app);
        let exec = self.exec.borrow();
        if let Some(exec) = exec.as_ref() {
            let args = json!({ key: next });
            exec.call(app, "save_settings", args, |_app, _reply| {});
        }
    }
}

/// The limit a settings key names.
fn limit_mut<'a>(limits: &'a mut WorkerLimits, key: &str) -> Option<&'a mut WorkerLimit> {
    Some(match key {
        "detect_workers" => &mut limits.detect,
        "preview_workers" => &mut limits.preview,
        "analysis_workers" => &mut limits.identify,
        _ => &mut limits.cull,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use serde_json::Value;

    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize};

    use crate::bridge::{EngineApi, Snapshots};
    use crate::testing::window;
    use crate::{AppState, IdentifyDetailState, Shell};
    use conrod_view::review_types::ReviewPayload;

    #[derive(Default)]
    struct Recorder {
        calls: Mutex<Vec<(String, Value)>>,
    }

    impl EngineApi for Recorder {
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

        fn review(&self, _job: i64) -> anyhow::Result<ReviewPayload> {
            Ok(ReviewPayload::default())
        }

        fn snapshots(&self) -> Snapshots {
            Snapshots::default()
        }
    }

    fn page(state: &str) -> (App, Rc<Ctl>, Arc<Recorder>) {
        let app = window();
        app.window().set_size(LogicalSize::new(2600.0, 4200.0));
        app.global::<AppState>().set_page("scan".into());
        let recorder = Arc::new(Recorder::default());
        let exec: Rc<RefCell<Option<Exec>>> =
            Rc::new(RefCell::new(Some(Exec::new(recorder.clone()))));
        crate::screens::scan::install(&app, Some(state), exec.clone(), true);
        crate::screens::scan_flow::install(&app, Some(state), exec.clone(), true);
        let ctl = install(&app, Some(state), exec, true);
        settle(&app);
        (app, ctl, recorder)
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

    fn wait_for(recorder: &Arc<Recorder>, action: &str) -> Vec<(String, Value)> {
        for _ in 0..40 {
            let calls = recorder.calls.lock().unwrap().clone();
            if calls.iter().any(|(sent, _)| sent == action) {
                return calls;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        recorder.calls.lock().unwrap().clone()
    }

    #[test]
    fn the_rail_sits_beside_the_grid_on_a_wide_page_and_below_it_on_a_narrow_one() {
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 1400.0));
        app.global::<AppState>().set_page("scan".into());
        let shell = app.global::<Shell>();
        shell.set_window_width(1440.0);
        shell.set_side_live(true);
        shell.set_side_hidden(false);
        shell.set_side_width(248.0);
        let exec: Rc<RefCell<Option<Exec>>> = Rc::new(RefCell::new(None));
        crate::screens::scan::install(&app, Some("running-details"), exec.clone(), true);
        crate::screens::scan_flow::install(&app, Some("running-details"), exec.clone(), true);
        let ctl = install(&app, Some("running-details"), exec, true);
        ctl.sync(&app);
        settle(&app);
        let scan = app.global::<ScanWorkersState>();
        assert!(
            !scan.get_rail_under(),
            "a 1440 page keeps the rail beside the grid"
        );
        assert!(
            scan.get_columns() >= 2,
            "two or more cards a row: {}",
            scan.get_columns()
        );
        let lane = scan.get_lanes().row_data(0).unwrap();
        let (lane_at, lane_size) = at(&app, &lane.aria).expect("the first lane is drawn");
        assert!(
            lane_size.width < 800.0,
            "a lane takes a column: {}",
            lane_size.width
        );
        let (rail_at, rail_size) = at(&app, "Fewer previews workers").expect("the rail's stepper");
        assert!(
            rail_at.x + rail_size.width <= lane_at.x + 1.0,
            "the rail is left of the lanes: rail end {}, lane {}",
            rail_at.x + rail_size.width,
            lane_at.x
        );

        // 900x620: the rail stacks under the lanes, as React does under 1400.
        app.window().set_size(LogicalSize::new(900.0, 4200.0));
        app.global::<Shell>().set_window_width(900.0);
        ctl.sync(&app);
        settle(&app);
        assert!(scan.get_rail_under(), "a 900 page stacks the rail");
        assert_eq!(scan.get_columns(), 1);
        let (lane_at, lane_size) = at(&app, &lane.aria).expect("the lane is still drawn");
        let (rail_at, _) = at(&app, "Fewer previews workers").expect("the rail's stepper");
        assert!(
            rail_at.y > lane_at.y + lane_size.height - 16.0,
            "the rail is below the lanes: rail {}, lane end {}",
            rail_at.y,
            lane_at.y + lane_size.height
        );
    }

    #[test]
    fn the_grid_draws_only_active_workers() {
        let (app, ctl, _) = page("running-details");
        let scan = app.global::<ScanWorkersState>();
        assert_eq!(
            scan.get_lanes().row_count(),
            8,
            "the ninth active worker is over the budget"
        );
        assert_eq!(scan.get_shown_count(), 8);
        assert_eq!(scan.get_hidden(), 1);
        // The finished worker (worker 10) left the grid.
        assert!(
            !scan
                .get_lanes()
                .iter()
                .any(|lane| lane.aria.contains("Worker 10")),
            "a done worker is not a live lane"
        );
        let states: Vec<String> = scan
            .get_lanes()
            .iter()
            .map(|lane| lane.state.to_string())
            .collect();
        assert!(states.iter().any(|state| state == "busy"));
        assert!(states.iter().any(|state| state == "waiting"));
        assert!(states.iter().any(|state| state == "paused"));
        assert!(states.iter().any(|state| state == "stalled"));
        // Every card is reachable by its own name.
        let first = scan.get_lanes().row_data(0).unwrap();
        assert!(at(&app, &first.aria).is_some(), "the first lane is named");
        assert!(ctl.limits.borrow().is_some());
    }

    #[test]
    fn unmeasured_lanes_carry_no_placeholder_verdict_stars_or_legend() {
        let (app, ctl, _) = page("running-details");
        let scan = app.global::<ScanWorkersState>();
        // Worker 06 (read, busy, no frame picked up yet): no verdict, no
        // stars, no detections and no legend — blank fixed rows, never
        // guessed results.
        let first = scan
            .get_lanes()
            .iter()
            .find(|lane| lane.worker_label == "Worker 06")
            .expect("the read lane with no frame yet");
        assert!(!first.has_verdict);
        assert_eq!(first.verdict, "");
        assert!(!first.has_stars);
        assert_eq!(first.stars, "");
        assert!(!first.has_detections);
        assert_eq!(first.detections, "");
        assert!(!first.show_legend, "no picture, no legend");
        assert_eq!(first.legend.row_count(), 0);
        assert!(!first.has_image);
        // The waiting lane holds no frame at all.
        let waiting = scan
            .get_lanes()
            .iter()
            .find(|lane| lane.state == "waiting")
            .expect("the fixture has a waiting lane");
        assert_eq!(waiting.file, "");
        assert!(!waiting.has_detections);
        assert_eq!(waiting.detections, "");
        // Once Worker 01's picture lands (it has boxes), its legend appears.
        let detect = scan
            .get_lanes()
            .iter()
            .find(|lane| lane.worker_label == "Worker 01")
            .expect("the detect lane");
        assert!(detect.has_detections);
        assert!(!detect.show_legend, "still no picture, still no legend");
        ctl.images
            .borrow_mut()
            .insert(detect.image_id as i64, slint::Image::default());
        ctl.sync(&app);
        settle(&app);
        let decoded = scan
            .get_lanes()
            .iter()
            .find(|lane| lane.worker_label == "Worker 01")
            .expect("the detect lane");
        assert!(decoded.has_image);
        assert!(decoded.show_legend);
        assert!(decoded.legend.row_count() > 0);
    }

    /// Alignment audit: every lane card in a grid row shares one height and
    /// one set of sub-row offsets (stars row measured here), so the file,
    /// step bar and result rows line up card to card.
    #[test]
    fn lane_cards_share_one_height_and_sub_row_offsets() {
        use i_slint_backend_testing::ElementRoot;
        use std::ops::ControlFlow;
        let (app, ctl, _) = page("running-details");
        // Tiles at 8 lanes; give every lane a picture so all rows draw.
        for lane in app.global::<ScanWorkersState>().get_lanes().iter() {
            if lane.image_id > 0 {
                ctl.images
                    .borrow_mut()
                    .insert(lane.image_id as i64, slint::Image::default());
            }
        }
        ctl.sync(&app);
        settle(&app);
        let scan = app.global::<ScanWorkersState>();
        let cards: Vec<(String, (LogicalPosition, LogicalSize))> = scan
            .get_lanes()
            .iter()
            .map(|lane| (lane.worker_label.to_string(), at(&app, &lane.aria).unwrap()))
            .collect();
        let heights: Vec<f32> = cards.iter().map(|(_, (_, size))| size.height).collect();
        assert!(
            heights.windows(2).all(|pair| (pair[0] - pair[1]).abs() < 0.5),
            "every card one height, got {heights:?} for {cards:?}"
        );
        // Stars rows: accessible label is the stars word or "Not rated yet".
        let mut star_offsets: Vec<(String, f32, f32)> = Vec::new();
        app.root_element().visit_descendants(|element| {
            if let Some(label) = element.accessible_label() {
                if label == "Not rated yet" || label.ends_with(" stars") {
                    let pos = element.absolute_position();
                    // Offset from the card that contains it (nearest card top <= pos.y).
                    let card = cards
                        .iter()
                        .filter(|(_, (top, size))| {
                            pos.x >= top.x - 1.0
                                && pos.x <= top.x + size.width
                                && pos.y >= top.y - 1.0
                                && pos.y <= top.y + size.height
                        })
                        .max_by_key(|(_, (top, _))| (top.y * 1000.0) as i64);
                    if let Some((name, (top, _))) = card {
                        star_offsets.push((name.clone(), pos.x - top.x, pos.y - top.y));
                    }
                }
            }
            ControlFlow::<()>::Continue(())
        });
        assert!(star_offsets.len() >= 4, "star rows found: {star_offsets:?}");
        let y0 = star_offsets[0].2;
        let x0 = star_offsets[0].1;
        for (name, dx, dy) in &star_offsets {
            assert!(
                (dy - y0).abs() < 0.5 && (dx - x0).abs() < 0.5,
                "{name} stars at offset ({dx},{dy}), expected ({x0},{y0}); all {star_offsets:?}"
            );
        }
        eprintln!("ALIGN heights={heights:?} stars={star_offsets:?}");
    }

    #[test]
    fn a_stalled_worker_shows_its_last_step_not_busy() {
        let (app, _, _) = page("running-details");
        let scan = app.global::<ScanWorkersState>();
        let stalled = scan
            .get_lanes()
            .iter()
            .find(|lane| lane.state == "stalled")
            .expect("the fixture has one worker past the report window");
        assert_eq!(stalled.text, "read", "the last step is shown honestly");
        assert!(stalled.aria.contains(", read"), "the aria names the step");
    }

    #[test]
    fn the_filter_narrows_the_lanes_and_is_cleared_from_the_flow() {
        let (app, ctl, _) = page("running-details");
        click_label(&app, "Show only the Detect workers");
        ctl.sync(&app);
        let scan = app.global::<ScanWorkersState>();
        assert_eq!(app.global::<ScanFlowState>().get_filter(), "detect");
        assert!(scan.get_lanes().row_count() > 0);
        assert!(
            scan.get_lanes().iter().all(|lane| lane.stage == "Detect"),
            "only the Detect lanes are drawn"
        );
        click_label(&app, "Clear");
        ctl.sync(&app);
        assert_eq!(scan.get_lanes().row_count(), 8);
    }

    #[test]
    fn a_filter_with_no_lanes_says_so() {
        let (app, ctl, _) = page("running-details");
        app.global::<ScanFlowState>().set_filter("pick".into());
        ctl.sync(&app);
        let scan = app.global::<ScanWorkersState>();
        assert!(scan.get_empty());
        assert_eq!(scan.get_empty_note(), "No workers on this stage right now.");
    }

    #[test]
    fn the_density_switch_sets_cards_tiles_and_auto() {
        let (app, _, _) = page("running-details");
        let scan = app.global::<ScanWorkersState>();
        assert_eq!(scan.get_density(), "auto");
        assert!(scan.get_tiles(), "four or more lanes draw as tiles");
        click_label(&app, "Cards");
        assert_eq!(scan.get_density(), "cards");
        assert!(!scan.get_tiles());
        click_label(&app, "Tiles");
        assert_eq!(scan.get_density(), "tiles");
        assert!(scan.get_tiles());
        click_label(&app, "Auto");
        assert_eq!(scan.get_density(), "auto");
    }

    #[test]
    fn the_overflow_cue_shows_every_worker() {
        let (app, _, _) = page("running-details");
        let scan = app.global::<ScanWorkersState>();
        assert!(scan.get_has_overflow());
        assert_eq!(scan.get_overflow_label(), "+1 more worker below");
        click_label(&app, "Show all 9 scan workers");
        assert!(scan.get_show_all());
        assert_eq!(
            scan.get_lanes().row_count(),
            9,
            "every active worker is drawn"
        );
        assert_eq!(scan.get_hidden(), 0);
        assert!(!scan.get_has_overflow());
        assert_eq!(scan.get_more_label(), "Show the busiest only");
        click_label(&app, "Show the busiest only");
        assert!(!scan.get_show_all());
        assert_eq!(scan.get_lanes().row_count(), 8);
    }

    #[test]
    fn the_worker_rail_steps_a_pool_and_saves_the_one_key() {
        let (app, _, recorder) = page("running-details");
        let scan = app.global::<ScanWorkersState>();
        assert_eq!(
            scan.get_pools().row_count(),
            4,
            "the four scan pools are drawn"
        );
        assert!(scan.get_panel_note().contains("12 cores"));
        assert!(at(&app, "Fewer previews workers").is_some());
        click_label(&app, "Fewer previews workers");
        let calls = wait_for(&recorder, "save_settings");
        let (_, args) = calls
            .iter()
            .find(|(action, _)| action == "save_settings")
            .expect("the pool's − reached the engine");
        assert_eq!(args["preview_workers"], 3);
        let previews = scan
            .get_pools()
            .iter()
            .find(|pool| pool.id == "preview_workers")
            .expect("the previews row");
        assert_eq!(previews.count, "3", "the row shows the new count at once");
    }

    #[test]
    fn the_recent_strip_lists_the_finished_frames_newest_first() {
        let (app, ctl, _) = page("running-details");
        let scan = app.global::<ScanWorkersState>();
        // Frames join the strip only once their picture has decoded: with
        // no thumbnails landed the strip is absent, not a row of plates.
        assert!(!scan.get_has_recent(), "undecoded frames leave the slot out");
        for frame in fixture_recent() {
            ctl.images
                .borrow_mut()
                .insert(frame.image_id, slint::Image::default());
        }
        ctl.sync(&app);
        settle(&app);
        assert!(scan.get_has_recent());
        assert_eq!(scan.get_recent().row_count(), 6);
        assert_eq!(scan.get_recent_note(), "newest first");
        assert!(at(&app, "Just finished").is_some());
        let first = scan.get_recent().row_data(0).unwrap();
        assert_eq!(first.aria, "DSC_1046.CR3 · Sharp");
        assert!(at(&app, &first.aria).is_some(), "the newest frame is named");
        assert_eq!(scan.get_recent().row_data(2).unwrap().verdict, "Blurred");
    }

    #[test]
    fn a_recent_card_opens_the_frames_page_in_the_fold() {
        let (app, _, _) = page("running");
        let frame = fixture_recent().into_iter().next().expect("a recent frame");
        app.global::<ScanWorkersState>()
            .invoke_open_frame(frame.image_id as i32);
        let scan = app.global::<ScanState>();
        assert!(
            !scan.get_details_open(),
            "picking a card must not auto-expand DetailsFold"
        );
        assert_eq!(
            app.global::<IdentifyDetailState>().get_picked(),
            "",
            "picking a card must not mutate IdentifyDetailState"
        );
        assert!(scan.get_inspected_open());
        assert_eq!(
            scan.get_inspected_file(),
            frame.file.clone().unwrap_or_default().as_str()
        );
        assert!(scan.get_inspected_facts().row_count() >= 5);
        assert!(at(&app, "Back to workers").is_some());
        click_label(&app, "Back to workers");
        assert!(!scan.get_inspected_open());
    }

    /// A real run on an idle engine draws no fixture lanes, frames, settings
    /// or pool caps; the follow tick draws the engine's own worker, and an
    /// engine that goes idle again clears the grid.
    #[test]
    fn a_real_run_has_no_fixture_workers_and_follows_live_then_clears() {
        let app = window();
        app.window().set_size(LogicalSize::new(2600.0, 4200.0));
        app.global::<AppState>().set_page("scan".into());
        let exec: Rc<RefCell<Option<Exec>>> = Rc::new(RefCell::new(None));
        let ctl = install(&app, None, exec, false);
        settle(&app);
        let scan = app.global::<ScanWorkersState>();
        assert_eq!(scan.get_lanes().row_count(), 0, "no fixture lanes");
        assert_eq!(scan.get_recent().row_count(), 0);
        assert_eq!(scan.get_pools().row_count(), 0, "no fixture pool caps");
        assert!(!scan.get_has_limits());
        assert_eq!(scan.get_panel_note(), "");
        assert!(ctl.limits.borrow().is_none());
        assert!(ctl.clock.get().is_none(), "no fixture clock");
        assert!(scan.get_empty());
        assert_eq!(scan.get_empty_note(), "", "no waiting run to describe");

        // Idle ticks settle the width key and still draw nothing.
        ctl.tick(&app);
        ctl.tick(&app);
        settle(&app);
        assert_eq!(scan.get_lanes().row_count(), 0);

        let live = app.global::<ScanLive>();
        live.set_job_id(7);
        live.set_state("running".into());
        live.set_stage("detect".into());
        live.set_done(25);
        live.set_total(100);
        live.set_workers(model(vec![crate::WorkerLane {
            stage: "detect".into(),
            worker_index: 0,
            lane: 0,
            state: "busy".into(),
            waiting_for: "".into(),
            last_report_at: now_ms() as f32,
            file: "REAL_9001.CR3".into(),
            step: "detect".into(),
            ms_in_step: 10.0,
            has_current: true,
            current: crate::LiveFrame {
                image_id: 9001,
                file: "REAL_9001.CR3".into(),
                step: "detect".into(),
                thumb_url: "".into(),
                boxes: model(Vec::new()),
                has_af: false,
                af_x1: 0.0,
                af_y1: 0.0,
                af_x2: 0.0,
                af_y2: 0.0,
                af_kind: "".into(),
                stars: 0,
                verdict: "".into(),
                panning: false,
            },
        }]));
        drop(live);
        ctl.tick(&app);
        settle(&app);
        assert_eq!(scan.get_lanes().row_count(), 1, "the real worker is drawn");
        let lane = scan.get_lanes().row_data(0).unwrap();
        assert_eq!(lane.file.as_str(), "REAL_9001.CR3");
        assert!(
            lane.aria.contains("REAL_9001.CR3"),
            "no fixture frame: {}",
            lane.aria
        );
        assert!(ctl.run_active.get());

        let live = app.global::<ScanLive>();
        live.set_job_id(-1);
        live.set_state("".into());
        drop(live);
        ctl.tick(&app);
        settle(&app);
        assert_eq!(scan.get_lanes().row_count(), 0, "idle clears the grid");
        assert!(ctl.workers.borrow().is_empty());
        assert!(!ctl.run_active.get());
        ctl.tick(&app);
        assert_eq!(scan.get_lanes().row_count(), 0);
    }

    #[test]
    fn the_grouping_barrier_takes_the_grids_place() {
        let (app, ctl, _) = page("running-details");
        ctl.set_run(
            &app,
            Vec::new(),
            Vec::new(),
            false,
            true,
            "group".into(),
            String::new(),
        );
        let scan = app.global::<ScanWorkersState>();
        assert!(scan.get_barrier());
        assert_eq!(scan.get_barrier_title(), "Grouping");
        assert!(scan
            .get_barrier_note()
            .contains("This step has no workers to show."));
        assert!(!scan.get_empty());
        assert!(at(&app, "Grouping").is_some());
    }
}
