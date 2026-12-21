//! The Scan page's worker cards, pipeline pool, stage header and recent strip.
//!
//! It turns the active scan workers, the identify live feed and the decision
//! model's live feed into the specialized OCR / Moments / Vision cards, the
//! grouped high-throughput cull pool, the stage-filtered header and the
//! collapsible "Just finished" filmstrip. The demo fixture derives its card
//! metadata from the mock engine's own cars and decider probabilities; a live
//! run maps what the engine actually reports and leaves missing fields honest.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};

use conrod_view::i18n::{fmt_number, t, tn};
use conrod_view::ingest::{
    lane_frame, lane_key, lane_number, lane_state, lane_text, stars_text, strip_items,
    verdict_text,
};
use conrod_view::progress_words::waiting_line;
use conrod_view::run_snapshot::{active_workers, ActiveWorkersOptions, STALL_MS};
use conrod_view::scan::clamp_workers;
use conrod_view::stage_state::stage_name;
use conrod_view::types::{
    LaneBox, LaneFrame, PipelineWorker, ScanRecentFrame, Settings, WorkerLimits,
};

use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::images::thumbs::{ThumbEvent, ThumbService, ThumbSettings, VISIBLE};
use crate::images::Pending;
use crate::screens::scan::scan_step_label;
use crate::{
    App, AppState, DeciderLive, IdentifyLive, ScanFlowState, ScanFoundRow, ScanLive,
    ScanMetaRow, ScanMomentBar, ScanMomentCard, ScanOcrBox, ScanOcrCard, ScanOcrDetection,
    ScanPoolWorkerRow, ScanRecentRow, ScanState, ScanVisionBox, ScanVisionCard, ScanWorkersState,
    Shell, WorkerLane,
};

/// How many finished frames the strip keeps.
const STRIP: usize = 12;
/// The most cull-pool rows drawn at once; further threads are summarized by
/// the count line so a large read pool never floods the page.
const POOL_CAP: usize = 8;
/// The All Workers card is shorter and fits six compact pool rows.
const POOL_COMPACT_CAP: usize = 6;
/// The long edge asked of a frame or strip thumbnail.
const THUMB_PX: u32 = 480;
/// The long edge asked of the Scan-scoped frame inspector preview.
const PREVIEW_PX: u32 = 1200;
/// Maximum decoded thumbnails cached in memory across a live run.
const MAX_IMAGES: usize = 64;
/// The fixture clock: the workers' `last_report_at` are relative to it.
const FIXTURE_NOW: f64 = 20_000.0;

/// The controller: the run's raw lanes and frames, what the engine answers about
/// its pools, the decoded thumbnails and the controls the stage header owns.
pub struct Ctl {
    app: slint::Weak<App>,
    exec: Rc<RefCell<Option<Exec>>>,
    engine: RefCell<Option<Arc<dyn EngineApi>>>,
    thumbs: Arc<ThumbService>,
    events: crossbeam_channel::Receiver<ThumbEvent>,
    images: RefCell<HashMap<i64, Image>>,
    image_order: RefCell<VecDeque<i64>>,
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

/// Fill the page's models and wire its controls.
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

/// Attach the opened engine: worker limits and resolved settings come from its
/// answers, and the fixture's frames decode through its `thumb_path`.
pub fn attach(app: &App, ctl: &Rc<Ctl>, engine: Arc<dyn EngineApi>) {
    *ctl.engine.borrow_mut() = Some(engine.clone());
    if let Ok(value) = engine.call("worker_limits", json!({})) {
        if let Ok(limits) = serde_json::from_value::<WorkerLimits>(value) {
            if limits.cores > 0 {
                *ctl.limits.borrow_mut() = Some(limits);
            }
        }
    }
    if let Ok(value) = engine.call("bootstrap", json!({})) {
        if let Some(settings_val) = value.get("settings") {
            if let Ok(settings) = serde_json::from_value::<Settings>(settings_val.clone()) {
                *ctl.settings.borrow_mut() = settings;
            }
        }
    }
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

fn fixture_limits() -> WorkerLimits {
    let pool = |current: i64, max: i64, default: i64| conrod_view::types::WorkerLimit {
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

#[allow(clippy::too_many_arguments)]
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

/// Active fixture lanes across the cull pool and the three ML stages, plus one
/// finished cull lane that must leave the active cards.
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
            "sharpness",
            3,
            "busy",
            None,
            Some(frame_at(
                1002,
                "DSC_1043.CR3",
                "sharpness",
                vec![box_of("car", 0.87, [0.45, 0.30, 0.58, 0.42])],
                Some([0.38, 0.22, 0.70, 0.58]),
                Some("grid"),
                Some(3),
                Some("soft"),
            )),
            Some(FIXTURE_NOW - 900.0),
        ),
        worker(
            "sharpness",
            4,
            "paused",
            Some("paused"),
            Some(frame_at(
                1003,
                "DSC_1044.CR3",
                "sharpness",
                vec![box_of("car", 0.83, [0.26, 0.34, 0.58, 0.74])],
                None,
                None,
                Some(2),
                Some("blurred"),
            )),
            Some(FIXTURE_NOW - 1_400.0),
        ),
        worker("read", 5, "busy", None, None, Some(FIXTURE_NOW - 120.0)),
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
            "detect",
            7,
            "busy",
            None,
            Some(frame_at(
                1006,
                "DSC_1047.CR3",
                "detect",
                vec![box_of("car", 0.90, [0.28, 0.34, 0.64, 0.74])],
                None,
                None,
                Some(4),
                Some("sharp"),
            )),
            Some(FIXTURE_NOW - 500.0),
        ),
        worker(
            "sharpness",
            8,
            "busy",
            None,
            Some(frame_at(
                1008,
                "DSC_1049.CR3",
                "sharpness",
                vec![box_of("car", 0.92, [0.20, 0.32, 0.58, 0.74])],
                None,
                None,
                Some(4),
                Some("sharp"),
            )),
            Some(FIXTURE_NOW - 420.0),
        ),
        worker(
            "identify:ocr",
            9,
            "busy",
            None,
            Some(frame_at(
                1005,
                "DSC_1046.CR3",
                "ocr",
                vec![
                    box_of("number", 0.97, [0.32, 0.34, 0.45, 0.44]),
                    box_of("text", 0.92, [0.22, 0.18, 0.56, 0.28]),
                    box_of("plate", 0.90, [0.28, 0.55, 0.46, 0.63]),
                ],
                Some([0.28, 0.52, 0.48, 0.66]),
                Some("point"),
                Some(5),
                Some("sharp"),
            )),
            Some(FIXTURE_NOW - 240.0),
        ),
        worker(
            "identify:ocr",
            10,
            "busy",
            None,
            Some(frame_at(
                1007,
                "DSC_1048.CR3",
                "ocr",
                vec![
                    box_of("number", 0.88, [0.50, 0.32, 0.64, 0.42]),
                    box_of("text", 0.84, [0.34, 0.20, 0.68, 0.30]),
                    box_of("plate", 0.86, [0.46, 0.56, 0.66, 0.64]),
                ],
                None,
                None,
                Some(4),
                Some("sharp"),
            )),
            Some(FIXTURE_NOW - 180.0),
        ),
        worker(
            "identify:decision",
            11,
            "busy",
            None,
            Some(frame_at(
                1009,
                "DSC_1050.CR3",
                "decision",
                vec![box_of("car", 0.88, [0.30, 0.36, 0.62, 0.72])],
                None,
                None,
                Some(4),
                Some("sharp"),
            )),
            Some(FIXTURE_NOW - 300.0),
        ),
        worker(
            "identify:vision",
            12,
            "busy",
            None,
            Some(frame_at(
                1010,
                "DSC_1051.CR3",
                "vision",
                vec![box_of("car", 0.94, [0.18, 0.30, 0.55, 0.78])],
                None,
                None,
                Some(4),
                Some("sharp"),
            )),
            Some(FIXTURE_NOW - 220.0),
        ),
        worker(
            "identify:vision",
            13,
            "busy",
            None,
            Some(frame_at(
                1011,
                "DSC_1052.CR3",
                "vision",
                vec![box_of("car", 0.91, [0.32, 0.32, 0.66, 0.72])],
                None,
                None,
                Some(4),
                Some("sharp"),
            )),
            Some(FIXTURE_NOW - 200.0),
        ),
        worker(
            "read",
            14,
            "done",
            None,
            Some(frame_at(
                1012,
                "DSC_1053.CR3",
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

// ---- Small helpers ---------------------------------------------------------

fn frac_box(box_: &[f64; 4]) -> (f32, f32, f32, f32) {
    let clamp = |value: f64| value.clamp(0.0, 1.0) as f32;
    (
        clamp(box_[0].min(box_[2])),
        clamp(box_[1].min(box_[3])),
        clamp(box_[0].max(box_[2])),
        clamp(box_[1].max(box_[3])),
    )
}

fn percent0(value: f64) -> String {
    format!("{:.0}%", value.clamp(0.0, 1.0) * 100.0)
}

fn percent1(value: f64) -> String {
    format!("{:.1}%", value.clamp(0.0, 1.0) * 100.0)
}

fn filename_from_path(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

fn humanize_id(id: &str) -> String {
    let words = id
        .split(['_', '-', ' '])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>();
    words.join(" ")
}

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

fn worker_image_id(worker: &PipelineWorker, recent: &[ScanRecentFrame]) -> i64 {
    worker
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
        .unwrap_or(0)
}

fn card_image(
    image_id: i64,
    images: &HashMap<i64, Image>,
) -> (Image, bool) {
    let image = images.get(&image_id).cloned().unwrap_or_default();
    let has_image = image_id > 0 && images.contains_key(&image_id);
    (image, has_image)
}

fn meta_row(label: String, value: String, tag: String) -> ScanMetaRow {
    let spoken = if tag.is_empty() {
        format!("{label}: {value}")
    } else {
        format!("{label}: {value} ({tag})")
    };
    ScanMetaRow {
        label: label.into(),
        value: value.into(),
        tag: tag.into(),
        aria: spoken.into(),
    }
}

fn lane_card_stage(worker: &PipelineWorker, paused: bool) -> (&'static str, String) {
    (
        lane_state(Some(worker), paused),
        lane_text(Some(worker), paused),
    )
}

fn fixture_worker_label(worker: &PipelineWorker) -> String {
    t(
        "Worker {n}",
        Some(&[("n", format!("{:02}", lane_number(worker)))]),
        None,
    )
}

fn car_ocr_rows(boxes: &[LaneBox], car: [&str; 6]) -> (Vec<ScanOcrBox>, Vec<ScanOcrDetection>) {
    let mut out_boxes = Vec::new();
    let mut out_dets = Vec::new();
    for box_ in boxes {
        let (x1, y1, x2, y2) = frac_box(&box_.box_);
        if x2 <= x1 || y2 <= y1 {
            continue;
        }
        let cls = box_.cls.to_lowercase();
        let (text, class, tone) = if cls.contains("number")
            || cls.contains("door")
            || cls.contains("race")
        {
            (
                car[4].to_string(),
                translate("Race Number (Door)"),
                "amber",
            )
        } else if cls.contains("plate") {
            (car[5].to_string(), translate("License Plate"), "blue")
        } else if cls.contains("text") || cls.contains("banner") {
            (
                car[3].to_string(),
                translate("Windscreen Banner"),
                "green",
            )
        } else {
            (box_.cls.clone(), box_.cls.clone(), "muted")
        };
        let conf = percent0(box_.conf);
        out_boxes.push(ScanOcrBox {
            x1,
            y1,
            x2,
            y2,
            tone: tone.into(),
            label: format!("{text} {conf}").into(),
        });
        out_dets.push(ScanOcrDetection {
            x1,
            y1,
            x2,
            y2,
            tone: tone.into(),
            text: text.clone().into(),
            class: class.clone().into(),
            conf: conf.clone().into(),
            aria: format!("{text}, {class}, {conf}").into(),
        });
    }
    (out_boxes, out_dets)
}

fn fixture_ocr_card(
    worker: &PipelineWorker,
    recent: &[ScanRecentFrame],
    images: &HashMap<i64, Image>,
    pending: &HashSet<i64>,
    paused: bool,
) -> ScanOcrCard {
    let frame = lane_frame(worker, Some(recent));
    let (state, status_text) = lane_card_stage(worker, paused);
    let image_id = worker_image_id(worker, recent);
    let (image, has_image) = card_image(image_id, images);
    let car = crate::bridge::mock::mock_car_for_image(image_id);
    let (boxes, detections) = car_ocr_rows(&frame.boxes, car);
    let header = format!("{} · 04 OCR", fixture_worker_label(worker));
    let mut footer_parts = Vec::new();
    if worker.ms_in_step > 0.0 {
        footer_parts.push(t(
            "Inference: {ms} ms",
            Some(&[("ms", fmt_number(worker.ms_in_step.round()))]),
            None,
        ));
    }
    let count_line = detections_line(detections.len());
    if !count_line.is_empty() {
        footer_parts.push(count_line);
    }
    let footer = footer_parts.join(" · ");
    let aria = format!("{header}, {status_text}, {}", frame.file);
    ScanOcrCard {
        key: lane_key(worker).into(),
        header: header.into(),
        state: state.into(),
        status_text: status_text.clone().into(),
        file: frame.file.clone().into(),
        image,
        image_id: image_id as i32,
        has_image,
        empty_preview: empty_line(state, &status_text, &frame.file, pending.contains(&image_id))
            .into(),
        boxes: model(boxes),
        has_detections: !detections.is_empty(),
        detections: model(detections),
        detections_title: translate("OCR DETECTIONS & BOUNDING BOXES").into(),
        has_footer: !footer.is_empty(),
        footer: footer.into(),
        aria: aria.into(),
    }
}

fn moments_threshold(settings: &Settings) -> f64 {
    settings
        .get("moments_threshold")
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite() && (0.5..=1.0).contains(value))
        .unwrap_or(conrod_core::moments::DEFAULT_THRESHOLD)
}

#[allow(clippy::too_many_arguments)]
fn fixture_moment_card(
    worker: &PipelineWorker,
    recent: &[ScanRecentFrame],
    images: &HashMap<i64, Image>,
    _pending: &HashSet<i64>,
    paused: bool,
    threshold: f64,
    decider_model: &str,
) -> ScanMomentCard {
    let frame = lane_frame(worker, Some(recent));
    let (state, status_text) = lane_card_stage(worker, paused);
    let image_id = worker_image_id(worker, recent);
    let (image, has_image) = card_image(image_id, images);
    let header = format!("{} · 05 Moments", fixture_worker_label(worker));
    let mut scored = crate::bridge::mock::mock_moment_bars(worker.worker_index.max(0) as usize);
    scored.sort_by(|a, b| b.2.total_cmp(&a.2));
    let bars: Vec<ScanMomentBar> = scored
        .iter()
        .enumerate()
        .map(|(index, (id, _, p))| {
            let label = humanize_id(id);
            let percent = percent0(*p);
            ScanMomentBar {
                aria: format!("{label}: {percent}").into(),
                label: label.into(),
                percent: percent.into(),
                fraction: p.clamp(0.0, 1.0) as f32,
                highlight: index == 0 || *p >= threshold,
            }
        })
        .collect();
    let top = scored.first();
    let recommendation = match top {
        Some((_, _, p)) if *p >= threshold => translate("KEEP RECOMMENDED"),
        Some(_) => translate("REVIEW"),
        None => String::new(),
    };
    let match_line = top
        .map(|(_, _, p)| {
            t(
                "{percent} Match ({recommendation})",
                Some(&[
                    ("percent", percent0(*p)),
                    ("recommendation", recommendation.clone()),
                ]),
                None,
            )
        })
        .unwrap_or_default();
    let confidence_line = top
        .map(|(_, _, p)| {
            let word = if *p >= threshold {
                translate("High Confidence")
            } else {
                translate("Low Confidence")
            };
            format!("{word} ({})", percent1(*p))
        })
        .unwrap_or_default();
    let badge = match top {
        Some((id, _, p)) if *p >= threshold => t(
            "MOMENT DETECTED: {percent} {label}",
            Some(&[("percent", percent0(*p)), ("label", humanize_id(id))]),
            None,
        ),
        _ => String::new(),
    };
    let tags: Vec<slint::SharedString> = bars
        .iter()
        .zip(scored.iter())
        .filter(|(_, (_, _, p))| *p >= threshold)
        .take(3)
        .map(|(bar, _)| slint::SharedString::from(bar.label.clone()))
        .collect();
    let mut details: Vec<ScanMetaRow> = Vec::new();
    if let Some((_, text, _)) = top {
        details.push(meta_row(
            translate("Detected text"),
            text.clone(),
            String::new(),
        ));
    }
    if !recommendation.is_empty() {
        details.push(meta_row(
            translate("Recommendation"),
            recommendation.clone(),
            String::new(),
        ));
    }
    if worker.ms_in_step > 0.0 {
        details.push(meta_row(
            translate("Inference time"),
            format!("{} ms", fmt_number(worker.ms_in_step.round())),
            String::new(),
        ));
    }
    if !frame.file.is_empty() {
        details.push(meta_row(
            translate("Batch frame"),
            frame.file.clone(),
            String::new(),
        ));
    }
    details.push(meta_row(
        translate("Decider model"),
        if decider_model.is_empty() {
            "—".to_string()
        } else {
            decider_model.to_string()
        },
        String::new(),
    ));
    let aria = format!("{header}, {status_text}, {}", match_line);
    ScanMomentCard {
        key: lane_key(worker).into(),
        header: header.into(),
        state: state.into(),
        status_text: status_text.into(),
        file: frame.file.clone().into(),
        image,
        image_id: image_id as i32,
        has_image,
        badge: badge.clone().into(),
        has_badge: !badge.is_empty(),
        frame_counter: "".into(),
        has_frame_counter: false,
        tags: model(tags),
        match_line: match_line.into(),
        confidence_line: confidence_line.into(),
        bars_title: translate("DECIDER MODEL · MOMENT PROBABILITY BREAKDOWN").into(),
        has_bars: !bars.is_empty(),
        bars: model(bars),
        threshold_fraction: threshold.clamp(0.0, 1.0) as f32,
        threshold_label: t(
            "Decision Threshold ({percent}%)",
            Some(&[("percent", format!("{:.0}", threshold * 100.0))]),
            None,
        )
        .into(),
        has_threshold: !scored.is_empty(),
        details_title: translate("MOMENT DETAILS & CONTEXT").into(),
        has_details: !details.is_empty(),
        details: model(details),
        aria: aria.into(),
    }
}

#[allow(clippy::too_many_arguments)]
fn fixture_vision_card(
    worker: &PipelineWorker,
    recent: &[ScanRecentFrame],
    images: &HashMap<i64, Image>,
    _pending: &HashSet<i64>,
    paused: bool,
) -> ScanVisionCard {
    let frame = lane_frame(worker, Some(recent));
    let (state, status_text) = lane_card_stage(worker, paused);
    let image_id = worker_image_id(worker, recent);
    let (image, has_image) = card_image(image_id, images);
    let car = crate::bridge::mock::mock_car_for_image(image_id);
    let header = format!("{} · 06 Vision", fixture_worker_label(worker));
    let confidence = frame.boxes.first().map(|box_| box_.conf);
    let confidence_text = confidence.map(percent1).unwrap_or_else(|| "—".into());
    let subject_chip = {
        let mut parts = vec![format!("Vehicle #{}", car[4])];
        parts.push(format!("{} {}", car[0], car[1]));
        if let Some(conf) = confidence {
            parts.push(format!("{}: {}", translate("Conf"), percent1(conf)));
        }
        format!("{}: {}", translate("Subject"), parts.join(" · "))
    };
    let boxes: Vec<ScanVisionBox> = frame
        .boxes
        .iter()
        .filter_map(|box_| {
            let (x1, y1, x2, y2) = frac_box(&box_.box_);
            if x2 <= x1 || y2 <= y1 {
                return None;
            }
            Some(ScanVisionBox {
                x1,
                y1,
                x2,
                y2,
                label: "".into(),
            })
        })
        .collect();
    let rows = vec![
        meta_row(translate("Class"), "—".into(), "".into()),
        meta_row(translate("Make"), car[0].into(), "".into()),
        meta_row(translate("Model"), car[1].into(), "".into()),
        meta_row(translate("Race Number"), car[4].into(), "".into()),
        meta_row(
            translate("Livery"),
            format!("{} ({})", car[3], car[2]),
            "".into(),
        ),
        meta_row(translate("Body Style"), "—".into(), "".into()),
        meta_row(translate("Confidence"), confidence_text.clone(), "".into()),
        meta_row(
            translate("Detections in frame"),
            fmt_number(frame.boxes.len() as f64),
            "".into(),
        ),
        meta_row(translate("Features"), "—".into(), "".into()),
    ];
    let summary: Vec<slint::SharedString> = rows
        .iter()
        .filter(|row| row.value.as_str() != "—")
        .take(5)
        .map(|row| slint::SharedString::from(format!("{}: {}", row.label, row.value)))
        .collect();
    let footer = if worker.state.eq_ignore_ascii_case("done") {
        translate("Naming completed · Saved to metadata")
    } else {
        translate("Naming in progress")
    };
    let inference = if worker.ms_in_step > 0.0 {
        t(
            "Inference: {ms} ms",
            Some(&[("ms", fmt_number(worker.ms_in_step.round()))]),
            None,
        )
    } else {
        String::new()
    };
    let aria = format!("{header}, {status_text}, {subject_chip}");
    ScanVisionCard {
        key: lane_key(worker).into(),
        header: header.into(),
        state: state.into(),
        status_text: status_text.into(),
        file: frame.file.clone().into(),
        image,
        image_id: image_id as i32,
        has_image,
        boxes: model(boxes),
        subject_chip: subject_chip.into(),
        has_subject_chip: true,
        title: translate("VISION MODEL CLASSIFICATION").into(),
        has_rows: !rows.is_empty(),
        rows: model(rows),
        summary: model(summary),
        feature_tags: model(Vec::new()),
        footer: footer.clone().into(),
        inference: inference.clone().into(),
        has_footer: !footer.is_empty() || !inference.is_empty(),
        aria: aria.into(),
    }
}

// ---- Live mapping ----------------------------------------------------------

fn stage_item_text(stage: &str, paused: bool) -> String {
    if paused {
        return translate("Paused");
    }
    match stage.to_lowercase().as_str() {
        "read" => translate("Reading"),
        "crop" => translate("Cropping"),
        "ocr" => translate("Reading numbers"),
        "vision" => translate("Naming"),
        "merge" => translate("Saving"),
        "done" => translate("Done"),
        "queued" => translate("Queued"),
        other if other.is_empty() => translate("working"),
        other => humanize_id(other),
    }
}

fn item_kind(
    item: &crate::IdentifyItem,
    stage: &str,
    phase_name: &str,
    parallel_vision: bool,
    vision_workers: i32,
) -> &'static str {
    if parallel_vision {
        // Parallel OCR lanes sit after the Vision seats in the shared feed
        // (`operations.rs` offsets OCR lanes by `vision_workers`).
        return if item.worker >= vision_workers.max(1) {
            "ocr"
        } else {
            "vision"
        };
    }
    let phase = phase_name.to_lowercase();
    if phase == "ocr" {
        // The engine moves OCR items through its "vision" model-call stage
        // before the run-level OCR phase ends, so the phase wins.
        return "ocr";
    }
    if phase == "moments" || phase == "peaks" {
        return "";
    }
    let s = item.stage.to_lowercase();
    if matches!(s.as_str(), "read" | "crop" | "ocr") {
        return "ocr";
    }
    if matches!(s.as_str(), "vision" | "merge" | "vlm") {
        return "vision";
    }
    let probe = format!("{} {}", stage.to_lowercase(), phase);
    if probe.contains("vision") || probe.contains("vlm") || probe.contains("merge") {
        "vision"
    } else if probe.contains("ocr") || probe.contains("read") || probe.contains("crop") {
        "ocr"
    } else {
        ""
    }
}

fn frame_boxes_for_image(
    workers: &[PipelineWorker],
    recent: &[ScanRecentFrame],
    image_id: i32,
) -> Option<Vec<LaneBox>> {
    let id = image_id as i64;
    for worker in workers {
        if let Some(current) = &worker.current {
            if current.image_id == id {
                return Some(current.boxes.clone());
            }
        }
    }
    recent
        .iter()
        .find(|frame| frame.image_id == id)
        .map(|frame| frame.boxes.clone())
}

fn box_tone(cls: &str) -> &'static str {
    let cls = cls.to_lowercase();
    if cls.contains("plate") {
        "blue"
    } else if cls.contains("text") || cls.contains("banner") {
        "green"
    } else if cls.contains("number")
        || cls.contains("door")
        || cls.contains("race")
        || cls.contains("car")
        || cls.contains("vehicle")
    {
        "amber"
    } else {
        "muted"
    }
}

fn find_box_coords(boxes: &[LaneBox], keys: &[&str]) -> Option<(f32, f32, f32, f32)> {
    boxes.iter().find_map(|box_| {
        let cls = box_.cls.to_lowercase();
        if keys.iter().any(|key| cls.contains(key)) {
            let coords = frac_box(&box_.box_);
            if coords.2 > coords.0 && coords.3 > coords.1 {
                return Some(coords);
            }
        }
        None
    })
}

fn live_box_overlays(boxes: &[LaneBox]) -> Vec<ScanOcrBox> {
    boxes
        .iter()
        .filter_map(|box_| {
            let (x1, y1, x2, y2) = frac_box(&box_.box_);
            if x2 <= x1 || y2 <= y1 {
                return None;
            }
            Some(ScanOcrBox {
                x1,
                y1,
                x2,
                y2,
                tone: box_tone(&box_.cls).into(),
                label: format!("{} {}", box_.cls, percent0(box_.conf)).into(),
            })
        })
        .collect()
}

fn live_vision_boxes(boxes: &[LaneBox]) -> Vec<ScanVisionBox> {
    boxes
        .iter()
        .filter_map(|box_| {
            let (x1, y1, x2, y2) = frac_box(&box_.box_);
            if x2 <= x1 || y2 <= y1 {
                return None;
            }
            Some(ScanVisionBox {
                x1,
                y1,
                x2,
                y2,
                label: "".into(),
            })
        })
        .collect()
}

fn reply_str(reply: &Value, key: &str) -> String {
    reply
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("")
        .to_string()
}

#[allow(clippy::too_many_arguments)]
fn live_ocr_card(
    item: &crate::IdentifyItem,
    identify_state: &str,
    paused: bool,
    images: &HashMap<i64, Image>,
    pending: &HashSet<i64>,
    workers: &[PipelineWorker],
    recent: &[ScanRecentFrame],
) -> ScanOcrCard {
    let image_id = item.image_id;
    let (image, has_image) = card_image(image_id as i64, images);
    let boxes_src = frame_boxes_for_image(workers, recent, image_id).unwrap_or_default();
    let file = {
        let from_path = filename_from_path(&item.path);
        if from_path.is_empty() {
            recent
                .iter()
                .find(|frame| frame.image_id == image_id as i64)
                .and_then(|frame| frame.file.clone())
                .unwrap_or_default()
        } else {
            from_path
        }
    };
    let number = item.number.to_string();
    let plate = item.plate.to_string();
    let mut detections: Vec<ScanOcrDetection> = Vec::new();
    if !number.is_empty() {
        let coords = find_box_coords(&boxes_src, &["number", "door", "race"]).unwrap_or((0.0, 0.0, 0.0, 0.0));
        let conf = if item.number_conf >= 0.0 {
            percent0(item.number_conf as f64)
        } else {
            "—".into()
        };
        let class = translate("Race Number (Door)");
        detections.push(ScanOcrDetection {
            x1: coords.0,
            y1: coords.1,
            x2: coords.2,
            y2: coords.3,
            tone: "amber".into(),
            text: number.clone().into(),
            class: class.clone().into(),
            conf: conf.clone().into(),
            aria: format!("{number}, {class}, {conf}").into(),
        });
    }
    if !plate.is_empty() {
        let coords = find_box_coords(&boxes_src, &["plate"]).unwrap_or((0.0, 0.0, 0.0, 0.0));
        let class = translate("License Plate");
        detections.push(ScanOcrDetection {
            x1: coords.0,
            y1: coords.1,
            x2: coords.2,
            y2: coords.3,
            tone: "blue".into(),
            text: plate.clone().into(),
            class: class.clone().into(),
            conf: "—".into(),
            aria: format!("{plate}, {class}, —").into(),
        });
    }
    if detections.is_empty() {
        for box_ in &boxes_src {
            let (x1, y1, x2, y2) = frac_box(&box_.box_);
            if x2 <= x1 || y2 <= y1 {
                continue;
            }
            let class = box_.cls.clone();
            let conf = percent0(box_.conf);
            detections.push(ScanOcrDetection {
                x1,
                y1,
                x2,
                y2,
                tone: box_tone(&box_.cls).into(),
                text: "—".into(),
                class: class.clone().into(),
                conf: conf.clone().into(),
                aria: format!("{class}, {conf}").into(),
            });
        }
    }
    let boxes = live_box_overlays(&boxes_src);
    let number_label = item.worker.max(0) + 1;
    let header = format!(
        "{} · 04 OCR",
        t("Worker {n}", Some(&[("n", format!("{number_label:02}"))]), None)
    );
    let paused_now = paused || identify_state == "paused";
    let state = if paused_now {
        "paused"
    } else if identify_state == "running" {
        "busy"
    } else {
        "working"
    };
    let status_text = stage_item_text(&item.stage, paused_now);
    let mut footer_parts = Vec::new();
    if item.ms > 0.0 {
        footer_parts.push(t(
            "Inference: {ms} ms",
            Some(&[("ms", fmt_number(item.ms.round() as f64))]),
            None,
        ));
    }
    let count_line = detections_line(detections.len());
    if !count_line.is_empty() {
        footer_parts.push(count_line);
    }
    let footer = footer_parts.join(" · ");
    let aria = format!("{header}, {status_text}, {file}");
    ScanOcrCard {
        key: format!("identify:ocr:{}:{}", item.detection_id, item.image_id).into(),
        header: header.into(),
        state: state.into(),
        status_text: status_text.clone().into(),
        file: file.clone().into(),
        image,
        image_id,
        has_image,
        empty_preview: empty_line(state, &status_text, &file, pending.contains(&(image_id as i64)))
            .into(),
        boxes: model(boxes),
        has_detections: !detections.is_empty(),
        detections: model(detections),
        detections_title: translate("OCR DETECTIONS & BOUNDING BOXES").into(),
        has_footer: !footer.is_empty(),
        footer: footer.into(),
        aria: aria.into(),
    }
}

#[allow(clippy::too_many_arguments)]
fn live_vision_card(
    item: &crate::IdentifyItem,
    identify_state: &str,
    paused: bool,
    images: &HashMap<i64, Image>,
    _pending: &HashSet<i64>,
    workers: &[PipelineWorker],
    recent: &[ScanRecentFrame],
) -> ScanVisionCard {
    let image_id = item.image_id;
    let (image, has_image) = card_image(image_id as i64, images);
    let boxes_src = frame_boxes_for_image(workers, recent, image_id).unwrap_or_default();
    let file = {
        let from_path = filename_from_path(&item.path);
        if from_path.is_empty() {
            recent
                .iter()
                .find(|frame| frame.image_id == image_id as i64)
                .and_then(|frame| frame.file.clone())
                .unwrap_or_default()
        } else {
            from_path
        }
    };
    let reply: Value = serde_json::from_str(&item.reply).unwrap_or(Value::Null);
    let pick = |field: &str, key: &str| -> String {
        let direct = match field {
            "make" => item.make.to_string(),
            "model" => item.model.to_string(),
            "number" => item.number.to_string(),
            "team" => item.team.to_string(),
            "colour" => item.colour.to_string(),
            "plate" => item.plate.to_string(),
            _ => String::new(),
        };
        if !direct.is_empty() {
            direct
        } else {
            reply_str(&reply, key)
        }
    };
    let make = pick("make", "make");
    let model_name = pick("model", "model");
    let number = pick("number", "number");
    let team = pick("team", "team");
    let colour = pick("colour", "colour");
    let class_value = reply_str(&reply, "class");
    let class_tag = reply_str(&reply, "class_tag");
    let body_style = {
        let value = reply_str(&reply, "body_style");
        if value.is_empty() {
            reply_str(&reply, "bodyStyle")
        } else {
            value
        }
    };
    let features = {
        let value = reply_str(&reply, "features");
        if !value.is_empty() {
            value
        } else if item.action.row_count() > 0 {
            item.action
                .iter()
                .map(|word| word.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            String::new()
        }
    };
    let livery = {
        let joined = match (team.as_str(), colour.as_str()) {
            ("", "") => String::new(),
            (team, "") => team.to_string(),
            ("", colour) => colour.to_string(),
            (team, colour) => format!("{team} ({colour})"),
        };
        if joined.is_empty() {
            reply_str(&reply, "livery")
        } else {
            joined
        }
    };
    let confidence = if item.number_conf >= 0.0 {
        Some(item.number_conf as f64)
    } else {
        reply
            .get("confidence")
            .or_else(|| reply.get("conf"))
            .and_then(Value::as_f64)
    };
    let dashes = "—".to_string();
    let rows = vec![
        meta_row(
            translate("Class"),
            if class_value.is_empty() {
                dashes.clone()
            } else {
                class_value
            },
            class_tag,
        ),
        meta_row(
            translate("Make"),
            if make.is_empty() { dashes.clone() } else { make.clone() },
            String::new(),
        ),
        meta_row(
            translate("Model"),
            if model_name.is_empty() {
                dashes.clone()
            } else {
                model_name.clone()
            },
            String::new(),
        ),
        meta_row(
            translate("Race Number"),
            if number.is_empty() {
                dashes.clone()
            } else {
                number.clone()
            },
            String::new(),
        ),
        meta_row(
            translate("Livery"),
            if livery.is_empty() {
                dashes.clone()
            } else {
                livery.clone()
            },
            String::new(),
        ),
        meta_row(
            translate("Body Style"),
            if body_style.is_empty() {
                dashes.clone()
            } else {
                body_style
            },
            String::new(),
        ),
        meta_row(
            translate("Confidence"),
            confidence.map(percent1).unwrap_or_else(|| dashes.clone()),
            String::new(),
        ),
        meta_row(
            translate("Detections in frame"),
            if boxes_src.is_empty() && image_id <= 0 {
                dashes.clone()
            } else {
                fmt_number(boxes_src.len() as f64)
            },
            String::new(),
        ),
        meta_row(
            translate("Features"),
            if features.is_empty() {
                dashes
            } else {
                features.clone()
            },
            String::new(),
        ),
    ];
    let subject_parts: Vec<String> = [
        (!number.is_empty()).then(|| format!("Vehicle #{number}")),
        (!make.is_empty() || !model_name.is_empty())
            .then(|| format!("{} {}", make, model_name).trim().to_string()),
        confidence.map(|value| format!("{}: {}", translate("Conf"), percent1(value))),
    ]
    .into_iter()
    .flatten()
    .collect();
    let subject_chip = if subject_parts.is_empty() {
        String::new()
    } else {
        format!("{}: {}", translate("Subject"), subject_parts.join(" · "))
    };
    let summary: Vec<slint::SharedString> = rows
        .iter()
        .filter(|row| row.value.as_str() != "—")
        .take(5)
        .map(|row| slint::SharedString::from(format!("{}: {}", row.label, row.value)))
        .collect();
    let feature_tags: Vec<slint::SharedString> = item
        .action
        .iter()
        .map(|word| slint::SharedString::from(humanize_id(&word.to_string())))
        .collect();
    let number_label = item.worker.max(0) + 1;
    let header = format!(
        "{} · 06 Vision",
        t("Worker {n}", Some(&[("n", format!("{number_label:02}"))]), None)
    );
    let paused_now = paused || identify_state == "paused";
    let state = if paused_now {
        "paused"
    } else if identify_state == "running" {
        "busy"
    } else {
        "working"
    };
    let status_text = stage_item_text(&item.stage, paused_now);
    let footer = if item.failures.row_count() > 0 {
        format!("{}: {}", translate("Naming failed"), item.failures.iter().next().unwrap_or_default())
    } else if matches!(item.stage.to_lowercase().as_str(), "merge" | "done") && !reply.is_null() {
        translate("Naming completed · Saved to metadata")
    } else {
        translate("Naming in progress")
    };
    let inference = if item.ms > 0.0 {
        t(
            "Inference: {ms} ms",
            Some(&[("ms", fmt_number(item.ms.round() as f64))]),
            None,
        )
    } else {
        String::new()
    };
    let aria = format!("{header}, {status_text}, {subject_chip}");
    ScanVisionCard {
        key: format!("identify:vision:{}:{}", item.detection_id, item.image_id).into(),
        header: header.into(),
        state: state.into(),
        status_text: status_text.clone().into(),
        file: file.clone().into(),
        image,
        image_id,
        has_image,
        boxes: model(live_vision_boxes(&boxes_src)),
        subject_chip: subject_chip.clone().into(),
        has_subject_chip: !subject_chip.is_empty(),
        title: translate("VISION MODEL CLASSIFICATION").into(),
        has_rows: !rows.is_empty(),
        rows: model(rows),
        summary: model(summary),
        feature_tags: model(feature_tags),
        footer: footer.clone().into(),
        inference: inference.clone().into(),
        has_footer: !footer.is_empty() || !inference.is_empty(),
        aria: aria.into(),
    }
}

fn fallback_live_ocr_card(
    worker: &PipelineWorker,
    images: &HashMap<i64, Image>,
    pending: &HashSet<i64>,
    paused: bool,
) -> ScanOcrCard {
    let frame = worker.current.clone().unwrap_or_default();
    let image_id = frame.image_id;
    let (image, has_image) = card_image(image_id, images);
    let (state, status_text) = lane_card_stage(worker, paused);
    let (boxes, mut detections) = {
        let mut boxes = Vec::new();
        let mut detections = Vec::new();
        for box_ in &frame.boxes {
            let (x1, y1, x2, y2) = frac_box(&box_.box_);
            if x2 <= x1 || y2 <= y1 {
                continue;
            }
            let tone = box_tone(&box_.cls);
            let conf = percent0(box_.conf);
            boxes.push(ScanOcrBox {
                x1,
                y1,
                x2,
                y2,
                tone: tone.into(),
                label: format!("{} {}", box_.cls, conf).into(),
            });
            detections.push(ScanOcrDetection {
                x1,
                y1,
                x2,
                y2,
                tone: tone.into(),
                text: "—".into(),
                class: box_.cls.clone().into(),
                conf: conf.clone().into(),
                aria: format!("{}, {conf}", box_.cls).into(),
            });
        }
        (boxes, detections)
    };
    detections.truncate(8);
    let header = format!("{} · 04 OCR", fixture_worker_label(worker));
    let file = frame.file.clone();
    let footer = if worker.ms_in_step > 0.0 {
        t(
            "Inference: {ms} ms",
            Some(&[("ms", fmt_number(worker.ms_in_step.round()))]),
            None,
        )
    } else {
        String::new()
    };
    ScanOcrCard {
        key: lane_key(worker).into(),
        header: header.clone().into(),
        state: state.into(),
        status_text: status_text.clone().into(),
        file: file.clone().into(),
        image,
        image_id: image_id as i32,
        has_image,
        empty_preview: empty_line(state, &status_text, &file, pending.contains(&image_id)).into(),
        boxes: model(boxes),
        has_detections: !detections.is_empty(),
        detections: model(detections),
        detections_title: translate("OCR DETECTIONS & BOUNDING BOXES").into(),
        has_footer: !footer.is_empty(),
        footer: footer.into(),
        aria: format!("{header}, {status_text}, {file}").into(),
    }
}

fn fallback_live_vision_card(
    worker: &PipelineWorker,
    images: &HashMap<i64, Image>,
    _pending: &HashSet<i64>,
    paused: bool,
) -> ScanVisionCard {
    let frame = worker.current.clone().unwrap_or_default();
    let image_id = frame.image_id;
    let (image, has_image) = card_image(image_id, images);
    let (state, status_text) = lane_card_stage(worker, paused);
    let header = format!("{} · 06 Vision", fixture_worker_label(worker));
    let file = frame.file.clone();
    let boxes = live_vision_boxes(&frame.boxes);
    let rows = vec![
        meta_row(translate("Class"), "—".into(), "".into()),
        meta_row(translate("Make"), "—".into(), "".into()),
        meta_row(translate("Model"), "—".into(), "".into()),
        meta_row(translate("Race Number"), "—".into(), "".into()),
        meta_row(translate("Livery"), "—".into(), "".into()),
        meta_row(translate("Body Style"), "—".into(), "".into()),
        meta_row(translate("Confidence"), "—".into(), "".into()),
        meta_row(
            translate("Detections in frame"),
            fmt_number(frame.boxes.len() as f64),
            "".into(),
        ),
        meta_row(translate("Features"), "—".into(), "".into()),
    ];
    let footer = translate("Naming in progress");
    let inference = if worker.ms_in_step > 0.0 {
        t(
            "Inference: {ms} ms",
            Some(&[("ms", fmt_number(worker.ms_in_step.round()))]),
            None,
        )
    } else {
        String::new()
    };
    ScanVisionCard {
        key: lane_key(worker).into(),
        header: header.clone().into(),
        state: state.into(),
        status_text: status_text.clone().into(),
        file: file.clone().into(),
        image,
        image_id: image_id as i32,
        has_image,
        boxes: model(boxes),
        subject_chip: "".into(),
        has_subject_chip: false,
        title: translate("VISION MODEL CLASSIFICATION").into(),
        has_rows: true,
        rows: model(rows),
        summary: model(Vec::new()),
        feature_tags: model(Vec::new()),
        footer: footer.clone().into(),
        inference: inference.clone().into(),
        has_footer: true,
        aria: format!("{header}, {status_text}, {file}").into(),
    }
}

fn find_decider_image(
    label: &str,
    recent: &[ScanRecentFrame],
    workers: &[PipelineWorker],
) -> Option<(i64, String)> {
    let base = filename_from_path(label);
    if base.is_empty() {
        return None;
    }
    for frame in recent {
        if let Some(file) = frame.file.as_deref() {
            if filename_from_path(file) == base || file == label {
                return Some((frame.image_id, file.to_string()));
            }
        }
        if filename_from_path(&frame.thumb_url) == base {
            return Some((frame.image_id, base.clone()));
        }
    }
    for worker in workers {
        if let Some(current) = &worker.current {
            if filename_from_path(&current.file) == base || current.file == label {
                return Some((current.image_id, current.file.clone()));
            }
        }
    }
    None
}

fn bar_rows(
    mut bars: Vec<(String, f64)>,
    threshold: f64,
) -> Vec<ScanMomentBar> {
    bars.sort_by(|a, b| b.1.total_cmp(&a.1));
    bars.into_iter()
        .enumerate()
        .map(|(index, (label, p))| {
            let shown = humanize_id(&label);
            let percent = percent0(p);
            ScanMomentBar {
                aria: format!("{shown}: {percent}").into(),
                label: shown.into(),
                percent: percent.into(),
                fraction: p.clamp(0.0, 1.0) as f32,
                highlight: index == 0 || p >= threshold,
            }
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn live_moment_cards(
    app: &App,
    images: &HashMap<i64, Image>,
    recent: &[ScanRecentFrame],
    workers: &[PipelineWorker],
    paused: bool,
    threshold: f64,
) -> (Vec<ScanMomentCard>, Vec<i64>) {
    let mut cards = Vec::new();
    let mut ids = Vec::new();
    let decider = app.global::<DeciderLive>();
    if !decider.get_busy() && !decider.get_has_current() {
        return (cards, ids);
    }
    let decider_model_name = decider.get_model().to_string();
    let decider_state = decider.get_state().to_string();
    let message = decider.get_message().to_string();
    let busy = decider.get_busy();
    let recent_rows = decider.get_recent();
    if recent_rows.row_count() > 0 {
        if let Some(frame) = recent_rows.row_data(0) {
            let label = frame.label.to_string();
            let matched = find_decider_image(&label, recent, workers);
            let image_id = matched.as_ref().map(|(id, _)| *id).unwrap_or(0);
            if image_id > 0 {
                ids.push(image_id);
            }
            let (image, has_image) = card_image(image_id, images);
            let file = matched
                .as_ref()
                .map(|(_, file)| file.clone())
                .unwrap_or_else(|| filename_from_path(&label));
            let mut chosen_bars: Vec<(String, f64)> = Vec::new();
            let mut chosen_text = String::new();
            let mut chosen_label = String::new();
            let says = frame.says;
            for say in says.iter() {
                let count = say.bars.row_count();
                if count == 0 {
                    continue;
                }
                let candidate: Vec<(String, f64)> = say
                    .bars
                    .iter()
                    .map(|bar| (bar.label.to_string(), bar.p as f64))
                    .collect();
                if candidate.len() > chosen_bars.len() {
                    chosen_bars = candidate;
                    chosen_text = say.text.to_string();
                    chosen_label = say.label.to_string();
                }
            }
            if chosen_bars.is_empty() {
                for say in says.iter() {
                    if !say.label.is_empty() && say.p > 0.0 {
                        chosen_bars = vec![(say.label.to_string(), say.p as f64)];
                        chosen_text = say.text.to_string();
                        chosen_label = say.label.to_string();
                        break;
                    }
                }
            }
            let bars = bar_rows(chosen_bars.clone(), threshold);
            let top_raw = chosen_bars
                .iter()
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .cloned();
            let top = top_raw.map(|(label, p)| (humanize_id(&label), percent0(p), p));
            let recommendation = match top {
                Some((_, _, p)) if p >= threshold => translate("KEEP RECOMMENDED"),
                Some(_) => translate("REVIEW"),
                None => String::new(),
            };
            let match_line = top
                .as_ref()
                .map(|(_, percent, _)| {
                    t(
                        "{percent} Match ({recommendation})",
                        Some(&[
                            ("percent", percent.clone()),
                            ("recommendation", recommendation.clone()),
                        ]),
                        None,
                    )
                })
                .unwrap_or_default();
            let confidence_line = top
                .as_ref()
                .map(|(_, _, p)| {
                    let word = if *p >= threshold {
                        translate("High Confidence")
                    } else {
                        translate("Low Confidence")
                    };
                    format!("{word} ({})", percent1(*p))
                })
                .unwrap_or_default();
            let badge = top
                .as_ref()
                .filter(|(_, _, p)| *p >= threshold)
                .map(|(label, percent, _)| {
                    t(
                        "MOMENT DETECTED: {percent} {label}",
                        Some(&[("percent", percent.clone()), ("label", label.clone())]),
                        None,
                    )
                })
                .unwrap_or_default();
            let tags: Vec<slint::SharedString> = chosen_bars
                .iter()
                .filter(|(_, p)| *p >= threshold)
                .take(3)
                .map(|(label, _)| slint::SharedString::from(humanize_id(label)))
                .collect();
            let mut details = Vec::new();
            if !chosen_text.is_empty() {
                details.push(meta_row(
                    translate("Detected text"),
                    chosen_text.clone(),
                    String::new(),
                ));
            }
            if !chosen_label.is_empty() && chosen_label != "choice" {
                details.push(meta_row(
                    translate("Label"),
                    humanize_id(&chosen_label),
                    String::new(),
                ));
            }
            if !recommendation.is_empty() {
                details.push(meta_row(
                    translate("Recommendation"),
                    recommendation,
                    String::new(),
                ));
            }
            if frame.ms > 0.0 {
                details.push(meta_row(
                    translate("Inference time"),
                    format!("{} ms", fmt_number(frame.ms.round() as f64)),
                    String::new(),
                ));
            }
            if !file.is_empty() {
                details.push(meta_row(
                    translate("Batch frame"),
                    filename_from_path(&file),
                    String::new(),
                ));
            }
            details.push(meta_row(
                translate("Decider model"),
                if decider_model_name.is_empty() {
                    "—".to_string()
                } else {
                    decider_model_name.clone()
                },
                String::new(),
            ));
            let state = if paused {
                "paused"
            } else if busy || decider_state == "running" {
                "busy"
            } else {
                "working"
            };
            let status_text = if !message.is_empty() {
                message.clone()
            } else {
                decider_state.clone()
            };
            let header = format!("{} · 05 Moments", translate("Decider"));
            let aria = format!("{header}, {file}, {match_line}");
            cards.push(ScanMomentCard {
                key: format!("decider:{label}").into(),
                header: header.into(),
                state: state.into(),
                status_text: status_text.into(),
                file: file.clone().into(),
                image,
                image_id: image_id as i32,
                has_image,
                badge: badge.clone().into(),
                has_badge: !badge.is_empty(),
                frame_counter: "".into(),
                has_frame_counter: false,
                tags: model(tags),
                match_line: match_line.into(),
                confidence_line: confidence_line.into(),
                bars_title: translate("DECIDER MODEL · MOMENT PROBABILITY BREAKDOWN").into(),
                has_bars: !bars.is_empty(),
                bars: model(bars),
                threshold_fraction: threshold.clamp(0.0, 1.0) as f32,
                threshold_label: t(
                    "Decision Threshold ({percent}%)",
                    Some(&[("percent", format!("{:.0}", threshold * 100.0))]),
                    None,
                )
                .into(),
                has_threshold: !chosen_bars.is_empty(),
                details_title: translate("MOMENT DETAILS & CONTEXT").into(),
                has_details: !details.is_empty(),
                details: model(details),
                aria: aria.into(),
            });
        }
    } else if decider.get_has_current() {
        let current = decider.get_current();
        let label = current.label.to_string();
        let matched = find_decider_image(&label, recent, workers);
        let image_id = matched.as_ref().map(|(id, _)| *id).unwrap_or(0);
        if image_id > 0 {
            ids.push(image_id);
        }
        let (image, has_image) = card_image(image_id, images);
        let file = matched
            .as_ref()
            .map(|(_, file)| file.clone())
            .unwrap_or_else(|| filename_from_path(&label));
        let state = if paused {
            "paused"
        } else if current.queued {
            "waiting"
        } else {
            "working"
        };
        let status_text = if !message.is_empty() {
            message.clone()
        } else if current.queued {
            translate("Queued")
        } else {
            translate("Answering questions")
        };
        let mut details = Vec::new();
        if current.asking.row_count() > 0 {
            details.push(meta_row(
                translate("Questions in this pass"),
                fmt_number(current.asking.row_count() as f64),
                String::new(),
            ));
        }
        if current.elapsed_ms > 0.0 {
            details.push(meta_row(
                translate("Elapsed"),
                format!("{} ms", fmt_number(current.elapsed_ms.round() as f64)),
                String::new(),
            ));
        }
        details.push(meta_row(
            translate("Decider model"),
            if decider_model_name.is_empty() {
                "—".to_string()
            } else {
                decider_model_name.clone()
            },
            String::new(),
        ));
        let header = format!("{} · 05 Moments", translate("Decider"));
        let aria = format!("{header}, {file}, {status_text}");
        cards.push(ScanMomentCard {
            key: format!("decider:{}", file).into(),
            header: header.into(),
            state: state.into(),
            status_text: status_text.clone().into(),
            file: file.clone().into(),
            image,
            image_id: image_id as i32,
            has_image,
            badge: "".into(),
            has_badge: false,
            frame_counter: "".into(),
            has_frame_counter: false,
            tags: model(Vec::new()),
            match_line: status_text.clone().into(),
            confidence_line: "".into(),
            bars_title: translate("DECIDER MODEL · MOMENT PROBABILITY BREAKDOWN").into(),
            has_bars: false,
            bars: model(Vec::new()),
            threshold_fraction: threshold.clamp(0.0, 1.0) as f32,
            threshold_label: t(
                "Decision Threshold ({percent}%)",
                Some(&[("percent", format!("{:.0}", threshold * 100.0))]),
                None,
            )
            .into(),
            has_threshold: false,
            details_title: translate("MOMENT DETAILS & CONTEXT").into(),
            has_details: !details.is_empty(),
            details: model(details),
            aria: aria.into(),
        });
    }
    (cards, ids)
}

fn pool_task(worker: &PipelineWorker, paused: bool) -> String {
    if paused {
        return translate("Paused");
    }
    let step = worker
        .current
        .as_ref()
        .map(|frame| frame.step.to_lowercase())
        .or_else(|| worker.step.clone())
        .unwrap_or_default();
    match worker.stage.as_str() {
        "read" if step == "read:metadata" => translate("Reading capture metadata"),
        "read" => translate("Reading RAW"),
        "detect" => translate("Detecting subjects"),
        "sharpness" => translate("Checking sharpness"),
        _ => {
            if step.is_empty() {
                translate("Working")
            } else {
                humanize_id(&step)
            }
        }
    }
}

fn pool_rows_for(
    lanes: &[PipelineWorker],
    recent: &[ScanRecentFrame],
    stage_filter: Option<&str>,
    paused: bool,
    cap: usize,
) -> (Vec<ScanPoolWorkerRow>, usize) {
    let mut matching: Vec<&PipelineWorker> = lanes
        .iter()
        .filter(|worker| matches!(worker.stage.as_str(), "read" | "detect" | "sharpness"))
        .filter(|worker| stage_filter.is_none_or(|stage| worker.stage == stage))
        .collect();
    matching.sort_by_key(|worker| lane_number(worker));
    let total = matching.len();
    let rows = matching
        .into_iter()
        .take(cap)
        .map(|worker| {
            let frame = lane_frame(worker, Some(recent));
            let number = lane_number(worker);
            let worker_short = format!("{number:02}");
            let state = lane_state(Some(worker), paused);
            let file = frame.file.clone();
            let task = pool_task(worker, paused);
            let aria = t(
                "Worker {n}, {file}, {task}",
                Some(&[
                    ("n", worker_short.clone()),
                    ("file", file.clone()),
                    ("task", task.clone()),
                ]),
                None,
            );
            ScanPoolWorkerRow {
                key: lane_key(worker).into(),
                worker: worker_short.into(),
                file: file.into(),
                task: task.into(),
                state: state.into(),
                stage: worker.stage.clone().into(),
                aria: aria.into(),
            }
        })
        .collect();
    (rows, total)
}

fn recent_rows(
    recent: &[ScanRecentFrame],
    images: &HashMap<i64, Image>,
) -> Vec<ScanRecentRow> {
    strip_items(&[], recent, STRIP)
        .into_iter()
        .filter_map(|item| item.frame)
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
                image,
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

// ---- The state -------------------------------------------------------------

impl Ctl {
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

    #[cfg(test)]
    pub(crate) fn sync(&self, app: &App) {
        self.refresh(app);
    }

    fn refresh(&self, app: &App) {
        let scan = app.global::<ScanWorkersState>();
        let flow = app.global::<ScanFlowState>();
        let filter = flow.get_filter().to_string();
        *self.last_filter.borrow_mut() = filter.clone();
        let now = self.clock.get().unwrap_or_else(now_ms);
        let workers = self.workers.borrow();
        let recent = self.recent.borrow();
        let active = active_workers(
            Some(&workers),
            ActiveWorkersOptions {
                now,
                stall_ms: STALL_MS,
                filter: None,
                cap: 512,
                all: true,
                paused: self.paused.get(),
                identify: false,
                run_active: self.run_active.get(),
            },
        );
        let images = self.images.borrow();
        let pending: HashSet<i64> = self.held.borrow().keys().copied().collect();
        let paused = self.paused.get();
        let threshold = moments_threshold(&self.settings.borrow());
        let decider = app.global::<DeciderLive>();
        let identify = app.global::<IdentifyLive>();
        let live = app.global::<ScanLive>();
        let decider_model = decider.get_model().to_string();

        let mut ocr_cards: Vec<ScanOcrCard> = Vec::new();
        let mut moment_cards: Vec<ScanMomentCard> = Vec::new();
        let mut vision_cards: Vec<ScanVisionCard> = Vec::new();
        let mut extra_ids: Vec<i64> = Vec::new();

        if self.demo {
            for worker in &active.lanes {
                match worker.stage.as_str() {
                    "identify:ocr" => ocr_cards.push(fixture_ocr_card(
                        worker, &recent, &images, &pending, paused,
                    )),
                    "identify:decision" => moment_cards.push(fixture_moment_card(
                        worker,
                        &recent,
                        &images,
                        &pending,
                        paused,
                        threshold,
                        &decider_model,
                    )),
                    "identify:vision" => vision_cards.push(fixture_vision_card(
                        worker, &recent, &images, &pending, paused,
                    )),
                    _ => {}
                }
            }
        } else if self.run_active.get() {
            let identify_state = identify.get_state().to_string();
            let phase_name = if identify.get_has_phase() {
                identify.get_phase().name.to_string()
            } else {
                String::new()
            };
            let identify_stage = identify.get_stage().to_string();
            let mut items: Vec<crate::IdentifyItem> = identify.get_active().iter().collect();
            if identify.get_has_current() {
                let current = identify.get_current();
                if !items.iter().any(|item| {
                    item.detection_id == current.detection_id && item.image_id == current.image_id
                }) {
                    items.push(current);
                }
            }
            let parallel_vision = {
                let settings = self.settings.borrow();
                settings
                    .get("identify_parallel")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    && identify.get_vision_off_reason().is_empty()
            };
            let vision_workers = {
                let raw = self
                    .settings
                    .borrow()
                    .get("identify_vision_workers")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let resolved = if raw > 0 {
                    raw
                } else {
                    self.limits
                        .borrow()
                        .as_ref()
                        .map(|limits| limits.identify.current)
                        .unwrap_or(2)
                };
                resolved.max(1) as i32
            };
            for item in items.iter() {
                if item.image_id > 0 {
                    extra_ids.push(item.image_id as i64);
                    let path = if !item.thumb_path.is_empty() {
                        Some(item.thumb_path.to_string())
                    } else if !item.preview_path.is_empty() {
                        Some(item.preview_path.to_string())
                    } else {
                        None
                    };
                    if let Some(path) = path {
                        self.thumb_paths
                            .borrow_mut()
                            .insert(item.image_id as i64, PathBuf::from(path));
                    }
                }
                match item_kind(
                    item,
                    &identify_stage,
                    &phase_name,
                    parallel_vision,
                    vision_workers,
                ) {
                    "ocr" => ocr_cards.push(live_ocr_card(
                        item,
                        &identify_state,
                        paused,
                        &images,
                        &pending,
                        &active.lanes,
                        &recent,
                    )),
                    "vision" => vision_cards.push(live_vision_card(
                        item,
                        &identify_state,
                        paused,
                        &images,
                        &pending,
                        &active.lanes,
                        &recent,
                    )),
                    _ => {}
                }
            }
            if ocr_cards.is_empty() {
                for worker in active
                    .lanes
                    .iter()
                    .filter(|worker| worker.stage == "identify:ocr")
                {
                    if let Some(current) = &worker.current {
                        extra_ids.push(current.image_id);
                    }
                    ocr_cards.push(fallback_live_ocr_card(
                        worker, &images, &pending, paused,
                    ));
                }
            }
            if vision_cards.is_empty() {
                for worker in active
                    .lanes
                    .iter()
                    .filter(|worker| worker.stage == "identify:vision")
                {
                    if let Some(current) = &worker.current {
                        extra_ids.push(current.image_id);
                    }
                    vision_cards.push(fallback_live_vision_card(
                        worker, &images, &pending, paused,
                    ));
                }
            }
            let (live_moments, moment_ids) = live_moment_cards(
                app,
                &images,
                &recent,
                &active.lanes,
                paused,
                threshold,
            );
            moment_cards.extend(live_moments);
            extra_ids.extend(moment_ids);
        }

        // Stable order: by worker label/header then file.
        ocr_cards.sort_by(|a, b| a.header.cmp(&b.header).then_with(|| a.file.cmp(&b.file)));
        moment_cards.sort_by(|a, b| a.header.cmp(&b.header).then_with(|| a.file.cmp(&b.file)));
        vision_cards.sort_by(|a, b| a.header.cmp(&b.header).then_with(|| a.file.cmp(&b.file)));

        let pool_stage = matches!(filter.as_str(), "read" | "detect" | "sharpness");
        let pool_visible = filter.is_empty() || pool_stage;
        let pool_filter = pool_stage.then_some(filter.as_str());
        let (pool_rows, pool_total) = if pool_visible {
            pool_rows_for(
                &active.lanes,
                &recent,
                pool_filter,
                paused,
                if filter.is_empty() {
                    POOL_COMPACT_CAP
                } else {
                    POOL_CAP
                },
            )
        } else {
            (Vec::new(), 0)
        };
        let cull_active = active
            .lanes
            .iter()
            .filter(|worker| matches!(worker.stage.as_str(), "read" | "detect" | "sharpness"))
            .count();
        let total_cull_active = if pool_stage { pool_total } else { cull_active };
        let all_active = cull_active + ocr_cards.len() + moment_cards.len() + vision_cards.len();

        let stage_kind = match filter.as_str() {
            "" => "",
            "read" | "detect" | "sharpness" => "pool",
            "identify:ocr" => "ocr",
            "identify:decision" => "moments",
            "identify:vision" => "vision",
            "group" | "pick" => "barrier",
            _ => "",
        };
        let stage_label = if filter.is_empty() {
            String::new()
        } else {
            translate(scan_step_label(&filter))
        };

        // Filter the visible lists to the selected stage; the All Workers view
        // shows every ML kind.
        let (visible_ocr, visible_moments, visible_vision) = match stage_kind {
            "ocr" => (ocr_cards, Vec::new(), Vec::new()),
            "moments" => (Vec::new(), moment_cards, Vec::new()),
            "vision" => (Vec::new(), Vec::new(), vision_cards),
            "" => (ocr_cards, moment_cards, vision_cards),
            _ => (Vec::new(), Vec::new(), Vec::new()),
        };

        let selected_step = {
            let steps = app.global::<ScanState>().get_steps();
            let mut found = None;
            for i in 0..steps.row_count() {
                if let Some(row) = steps.row_data(i) {
                    if row.key.as_str() == filter.as_str() {
                        found = Some(row);
                        break;
                    }
                }
            }
            found
        };
        let selected_count = match stage_kind {
            "pool" => total_cull_active,
            "ocr" => visible_ocr.len(),
            "moments" => visible_moments.len(),
            "vision" => visible_vision.len(),
            _ => 0,
        };

        // Stage header.
        let stage_title = if filter.is_empty() {
            String::new()
        } else {
            let number = crate::screens::scan::SCAN_STEPS
                .iter()
                .position(|(key, _)| *key == filter)
                .map(|index| format!("{:02}", index + 1))
                .unwrap_or_default();
            let title = if number.is_empty() {
                stage_label.clone()
            } else {
                format!("{number} {stage_label}")
            };
            tn(
                "{title} — {n} Active Worker",
                "{title} — {n} Active Workers",
                selected_count as f64,
                Some(&[
                    ("title", title),
                    ("n", fmt_number(selected_count as f64)),
                ]),
                None,
            )
        };
        let step_model = selected_step
            .as_ref()
            .map(|row| row.model.to_string())
            .unwrap_or_default();
        let fallback_model = match stage_kind {
            "moments" => decider.get_model().to_string(),
            "vision" => identify.get_model().to_string(),
            _ => String::new(),
        };
        let stage_model = if !step_model.is_empty() {
            step_model
        } else if !fallback_model.is_empty() {
            fallback_model
        } else if self.demo && !filter.is_empty() {
            crate::bridge::mock::mock_stage_model(&filter).to_string()
        } else if !filter.is_empty() {
            app.global::<ScanLive>()
                .get_stages()
                .iter()
                .find(|stage| stage.id.as_str() == filter.as_str())
                .map(|stage| stage.model.to_string())
                .unwrap_or_default()
        } else {
            String::new()
        };
        let stage_model = if stage_model.is_empty() {
            "—".to_string()
        } else {
            stage_model
        };
        let stage_progress = if filter.is_empty() {
            String::new()
        } else if let Some(step) = &selected_step {
            let mut parts = Vec::new();
            if step.total > 0 {
                parts.push(format!(
                    "{} / {}",
                    fmt_number(step.done.max(0) as f64),
                    fmt_number(step.total as f64)
                ));
            }
            if step.busy > 0 {
                parts.push(tn(
                    "1 busy",
                    "{n} busy",
                    step.busy as f64,
                    Some(&[("n", fmt_number(step.busy as f64))]),
                    None,
                ));
            }
            if step.total > 0 {
                let pct = ((step.done.max(0) as f64 / step.total as f64) * 100.0)
                    .round()
                    .clamp(0.0, 100.0) as i64;
                parts.push(t(
                    "{percent}% complete",
                    Some(&[("percent", pct.to_string())]),
                    None,
                ));
            }
            if parts.is_empty() {
                step.detail.to_string()
            } else {
                parts.join(" · ")
            }
        } else {
            translate("Queued")
        };

        let nodes = flow.get_nodes();
        let node = nodes
            .iter()
            .find(|node| node.stage.as_str() == filter.as_str() && !filter.is_empty());
        let (
            pause_label,
            pause_action,
            pause_available,
            pause_paused,
            pause_has_paused,
            pause_title,
            skip_label,
            skip_action,
            skip_available,
            skip_title,
            skip_consequence,
            skip_confirm_label,
            rerun_label,
            rerun_action,
            rerun_available,
            rerun_title,
        ) = if let Some(node) = node {
            (
                node.pause_label.to_string(),
                node.pause_action.to_string(),
                node.pause_available,
                node.pause_paused,
                node.pause_has_paused,
                node.pause_title.to_string(),
                node.skip_label.to_string(),
                node.skip_action.to_string(),
                node.skip_available,
                node.skip_title.to_string(),
                node.skip_consequence.to_string(),
                node.skip_confirm_label.to_string(),
                node.rerun_label.to_string(),
                node.rerun_action.to_string(),
                node.rerun_available,
                node.rerun_title.to_string(),
            )
        } else {
            (
                translate("Pause"),
                "stage_pause".into(),
                false,
                false,
                true,
                String::new(),
                translate("Skip"),
                "stage_skip".into(),
                false,
                String::new(),
                String::new(),
                String::new(),
                translate("Run again"),
                "stage_rerun".into(),
                false,
                String::new(),
            )
        };

        let (worker_key, stepper) = match filter.as_str() {
            "read" | "sharpness" => ("workers", stepper_info(self, "workers")),
            "detect" => ("detect_workers", stepper_info(self, "detect_workers")),
            "identify:ocr" => ("analysis_workers", stepper_info(self, "analysis_workers")),
            "identify:decision" => (
                "identify_decision_workers",
                stepper_info(self, "identify_decision_workers"),
            ),
            "identify:vision" => (
                "identify_vision_workers",
                stepper_info(self, "identify_vision_workers"),
            ),
            _ => ("", None),
        };
        let (has_stepper, worker_count, can_less, can_more) = match stepper {
            Some((count, less, more)) => (true, count as i32, less, more),
            None => (false, 0, false, false),
        };
        let stage_fewer_label = t(
            "Fewer {stage} workers",
            Some(&[("stage", stage_label.to_lowercase())]),
            None,
        );
        let stage_more_label = t(
            "More {stage} workers",
            Some(&[("stage", stage_label.to_lowercase())]),
            None,
        );

        // Rail totals and the all-workers section head.
        let rate = {
            let live_rate = live.get_rate_per_s() as f64;
            if live_rate > 0.0 {
                live_rate
            } else {
                let scan_state = app.global::<ScanState>();
                if scan_state.get_has_rate() {
                    scan_state
                        .get_rate_line()
                        .to_string()
                        .replace(',', "")
                        .parse::<f64>()
                        .map(|per_minute| per_minute / 60.0)
                        .unwrap_or(0.0)
                } else {
                    0.0
                }
            }
        };
        let rate_text = if rate > 0.0 {
            t(
                "{rate} frames/sec",
                Some(&[("rate", fmt_number(rate.round()))]),
                None,
            )
        } else {
            t("— frames/sec", None, None)
        };
        let steps_global = app.global::<ScanState>().get_steps();
        let active_stage_count = (0..steps_global.row_count())
            .filter_map(|i| steps_global.row_data(i))
            .filter(|row| row.state.as_str() == "active")
            .count();
        let stages_text = tn(
            "1 Active Stage",
            "{n} Active Stages",
            active_stage_count as f64,
            Some(&[("n", fmt_number(active_stage_count as f64))]),
            None,
        );
        let all_metrics = format!("{rate_text} · {stages_text}");
        let all_count = tn(
            "1 Active",
            "{n} Active",
            all_active as f64,
            Some(&[("n", fmt_number(all_active as f64))]),
            None,
        );
        let threads_text = tn(
            "1 Thread",
            "{n} Threads",
            all_active as f64,
            Some(&[("n", fmt_number(all_active as f64))]),
            None,
        );
        let all_title = t(
            "All Active Workers ({threads} Running)",
            Some(&[("threads", threads_text)]),
            None,
        );
        let workers_total = if filter.is_empty() {
            tn(
                "1 thread",
                "{n} threads",
                all_active as f64,
                Some(&[("n", fmt_number(all_active as f64))]),
                None,
            )
        } else {
            let rail_stage = match stage_kind {
                "ocr" => translate("OCR"),
                "moments" => translate("Moments"),
                "vision" => translate("Vision"),
                _ => stage_label.clone(),
            };
            t(
                "{n} active on {stage}",
                Some(&[
                    ("n", fmt_number(selected_count as f64)),
                    ("stage", rail_stage),
                ]),
                None,
            )
        };
        let workers_note = if filter.is_empty() {
            String::new()
        } else {
            t(
                "({n} total)",
                Some(&[("n", fmt_number(all_active as f64))]),
                None,
            )
        };

        // Grouping / picking barrier.
        let phase_now = self.phase.borrow().clone();
        let selected_barrier = matches!(filter.as_str(), "group" | "pick");
        let phase_barrier = filter.is_empty()
            && all_active == 0
            && matches!(phase_now.as_str(), "group" | "pick");
        let barrier = selected_barrier || phase_barrier;
        let barrier_title = if selected_barrier || phase_barrier {
            let word = if filter == "pick" || (filter.is_empty() && phase_now == "pick") {
                "Picking"
            } else {
                "Grouping"
            };
            translate(word)
        } else {
            String::new()
        };
        let frame_count = {
            let live_total = live.get_total();
            if live_total > 0 {
                live_total as f64
            } else {
                app.global::<ScanState>().get_total_count().max(0) as f64
            }
        };
        let barrier_note = if barrier {
            let word = barrier_title.as_str();
            if word == translate("Grouping").as_str() {
                t(
                    "Matching {count} frames into bursts. This step has no workers to show.",
                    Some(&[("count", fmt_number(frame_count))]),
                    None,
                )
            } else {
                translate(
                    "Ranking each burst for a suggested keeper. This step has no workers to show.",
                )
            }
        } else {
            String::new()
        };

        let has_pool = if filter.is_empty() {
            !barrier && cull_active > 0
        } else {
            pool_visible
        };
        let empty = if barrier {
            false
        } else if filter.is_empty() {
            all_active == 0
        } else if pool_stage {
            false
        } else if stage_kind == "ocr" {
            visible_ocr.is_empty()
        } else if stage_kind == "moments" {
            visible_moments.is_empty()
        } else if stage_kind == "vision" {
            visible_vision.is_empty()
        } else {
            true
        };
        let empty_note = if !filter.is_empty() {
            translate("No workers on this stage right now.")
        } else {
            let waiting = self.waiting.borrow().clone();
            if waiting.is_empty() {
                if self.phase.borrow().is_empty() {
                    String::new()
                } else {
                    waiting_line(Some(&self.phase.borrow()), 0.0, 0.0)
                }
            } else {
                waiting
            }
        };
        let pool_empty_note = if pool_rows.is_empty() {
            if pool_stage {
                translate("No workers on this stage right now.")
            } else {
                translate("No CPU pool threads active right now.")
            }
        } else {
            String::new()
        };
        let pool_subtitle = if pool_stage {
            stage_label.clone()
        } else {
            translate("Read, Detect & Sharpness threads")
        };
        let pool_more = if total_cull_active > pool_rows.len() {
            let hidden = total_cull_active - pool_rows.len();
            tn(
                "+{n} more active thread",
                "+{n} more active threads",
                hidden as f64,
                Some(&[("n", fmt_number(hidden as f64))]),
                None,
            )
        } else {
            String::new()
        };
        let pool_more_flag = !pool_more.is_empty();

        let recent_rows = recent_rows(&recent, &images);
        let recent_count_text = tn(
            "1 frame",
            "{n} frames",
            recent_rows.len() as f64,
            Some(&[("n", fmt_number(recent_rows.len() as f64))]),
            None,
        );

        let full_cards = !filter.is_empty()
            && !matches!(
                filter.as_str(),
                "read" | "detect" | "sharpness" | "group" | "pick"
            );
        let (columns, pool_columns) = grid_columns(app, full_cards);
        app.global::<ScanState>()
            .set_inspector_wide(bench_width(app) >= 700.0);
        let step_fraction = if filter.is_empty() && live.get_total() > 0 && self.run_active.get() {
            (live.get_done() as f32 / live.get_total() as f32).clamp(0.0, 1.0)
        } else {
            -1.0
        };

        // Update the globals.
        scan.set_all_count(all_count.into());
        scan.set_all_title(all_title.into());
        scan.set_all_metrics(all_metrics.into());
        scan.set_workers_total(workers_total.into());
        scan.set_workers_note(workers_note.into());
        scan.set_cpu_text("—".into());
        scan.set_gpu_text("—".into());

        scan.set_stage_kind(stage_kind.into());
        scan.set_stage_id(filter.clone().into());
        scan.set_stage_title(stage_title.into());
        scan.set_stage_model_label(translate("Active Model").into());
        scan.set_stage_model(stage_model.into());
        scan.set_stage_progress(stage_progress.into());
        scan.set_stage_has_stepper(has_stepper);
        scan.set_stage_worker_key(worker_key.into());
        scan.set_stage_worker_count(worker_count);
        scan.set_stage_can_less(can_less);
        scan.set_stage_can_more(can_more);
        scan.set_stage_fewer_label(stage_fewer_label.into());
        scan.set_stage_more_label(stage_more_label.into());
        scan.set_stage_pause_label(pause_label.into());
        scan.set_stage_pause_action(pause_action.into());
        scan.set_stage_pause_available(pause_available);
        scan.set_stage_pause_paused(pause_paused);
        scan.set_stage_pause_has_paused(pause_has_paused);
        scan.set_stage_pause_title(pause_title.into());
        scan.set_stage_skip_label(skip_label.into());
        scan.set_stage_skip_action(skip_action.into());
        scan.set_stage_skip_available(skip_available);
        scan.set_stage_skip_title(skip_title.into());
        scan.set_stage_skip_consequence(skip_consequence.into());
        scan.set_stage_skip_confirm_label(skip_confirm_label.into());
        scan.set_stage_rerun_label(rerun_label.into());
        scan.set_stage_rerun_action(rerun_action.into());
        scan.set_stage_rerun_available(rerun_available);
        scan.set_stage_rerun_title(rerun_title.into());

        scan.set_has_pool(has_pool);
        scan.set_pool_title(translate("High-Throughput Pool (01-03)").into());
        scan.set_pool_subtitle(pool_subtitle.into());
        scan.set_pool_more(pool_more.into());
        scan.set_has_pool_more(pool_more_flag);
        scan.set_pool_empty_note(pool_empty_note.into());
        update_rows(scan.get_pool_workers(), pool_rows, |rows| {
            scan.set_pool_workers(rows)
        });
        update_rows(scan.get_ocr_cards(), visible_ocr, |rows| {
            scan.set_ocr_cards(rows)
        });
        update_rows(scan.get_moment_cards(), visible_moments, |rows| {
            scan.set_moment_cards(rows)
        });
        update_rows(scan.get_vision_cards(), visible_vision, |rows| {
            scan.set_vision_cards(rows)
        });

        scan.set_barrier(barrier);
        scan.set_barrier_title(barrier_title.into());
        scan.set_barrier_note(barrier_note.into());
        scan.set_empty(empty);
        scan.set_empty_note(empty_note.into());
        scan.set_step_fraction(step_fraction);
        scan.set_columns(columns);
        scan.set_pool_columns(pool_columns);

        update_rows(scan.get_recent(), recent_rows.clone(), |rows| {
            scan.set_recent(rows)
        });
        scan.set_has_recent(!recent_rows.is_empty());
        scan.set_recent_note(
            if recent_rows.is_empty() {
                String::new()
            } else {
                translate("newest first")
            }
            .into(),
        );
        scan.set_recent_count_text(recent_count_text.into());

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
            .chain(extra_ids.into_iter())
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

    fn request_thumb(&self, id: i64) {
        if self.images.borrow().contains_key(&id)
            || self.held.borrow().contains_key(&id)
            || self.retry_at.borrow().contains_key(&id)
        {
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

    fn cache_image(&self, id: i64, image: Image) {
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
        let paused = app.global::<ScanState>().get_paused();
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
        live.get_rate_per_s().to_bits().hash(&mut hasher);
        live.get_workers().row_count().hash(&mut hasher);
        for worker in live.get_workers().iter() {
            worker.stage.hash(&mut hasher);
            worker.state.hash(&mut hasher);
            worker.file.hash(&mut hasher);
            worker.step.hash(&mut hasher);
            worker.waiting_for.hash(&mut hasher);
            worker.lane.hash(&mut hasher);
            worker.has_current.hash(&mut hasher);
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
        // Live identify and decider feeds drive the ML cards.
        let identify = app.global::<IdentifyLive>();
        identify.get_state().hash(&mut hasher);
        identify.get_stage().hash(&mut hasher);
        identify.get_has_phase().hash(&mut hasher);
        identify.get_phase().name.hash(&mut hasher);
        identify.get_vision_off_reason().hash(&mut hasher);
        identify.get_model().hash(&mut hasher);
        identify.get_has_current().hash(&mut hasher);
        identify.get_active().row_count().hash(&mut hasher);
        if identify.get_has_current() {
            let item = identify.get_current();
            item.detection_id.hash(&mut hasher);
            item.image_id.hash(&mut hasher);
            item.stage.hash(&mut hasher);
            item.worker.hash(&mut hasher);
            item.path.hash(&mut hasher);
            item.thumb_path.hash(&mut hasher);
            item.number.hash(&mut hasher);
            item.plate.hash(&mut hasher);
            item.make.hash(&mut hasher);
            item.model.hash(&mut hasher);
            item.team.hash(&mut hasher);
            item.colour.hash(&mut hasher);
            item.number_conf.to_bits().hash(&mut hasher);
            item.reply.hash(&mut hasher);
            item.ms.to_bits().hash(&mut hasher);
            item.failures.row_count().hash(&mut hasher);
            item.action.row_count().hash(&mut hasher);
            for action in item.action.iter() {
                action.hash(&mut hasher);
            }
        }
        for item in identify.get_active().iter() {
            item.detection_id.hash(&mut hasher);
            item.image_id.hash(&mut hasher);
            item.stage.hash(&mut hasher);
            item.worker.hash(&mut hasher);
            item.path.hash(&mut hasher);
            item.thumb_path.hash(&mut hasher);
            item.number.hash(&mut hasher);
            item.plate.hash(&mut hasher);
            item.make.hash(&mut hasher);
            item.model.hash(&mut hasher);
            item.team.hash(&mut hasher);
            item.colour.hash(&mut hasher);
            item.number_conf.to_bits().hash(&mut hasher);
            item.reply.hash(&mut hasher);
            item.ms.to_bits().hash(&mut hasher);
            item.failures.row_count().hash(&mut hasher);
            item.action.row_count().hash(&mut hasher);
            for action in item.action.iter() {
                action.hash(&mut hasher);
            }
        }
        let decider = app.global::<DeciderLive>();
        decider.get_state().hash(&mut hasher);
        decider.get_model().hash(&mut hasher);
        decider.get_busy().hash(&mut hasher);
        decider.get_message().hash(&mut hasher);
        decider.get_has_current().hash(&mut hasher);
        decider.get_recent().row_count().hash(&mut hasher);
        if decider.get_has_current() {
            let current = decider.get_current();
            current.label.hash(&mut hasher);
            current.thumb.hash(&mut hasher);
            current.queued.hash(&mut hasher);
            current.elapsed_ms.to_bits().hash(&mut hasher);
            current.asking.row_count().hash(&mut hasher);
        }
        for recent_dec in decider.get_recent().iter() {
            recent_dec.label.hash(&mut hasher);
            recent_dec.thumb.hash(&mut hasher);
            recent_dec.ms.to_bits().hash(&mut hasher);
            recent_dec.says.row_count().hash(&mut hasher);
            for say in recent_dec.says.iter() {
                say.id.hash(&mut hasher);
                say.label.hash(&mut hasher);
                say.p.to_bits().hash(&mut hasher);
                say.bars.row_count().hash(&mut hasher);
                for bar in say.bars.iter() {
                    bar.label.hash(&mut hasher);
                    bar.p.to_bits().hash(&mut hasher);
                }
            }
        }
        // Gate on the same state the header rail reads.
        let flow_nodes = app.global::<ScanFlowState>().get_nodes();
        flow_nodes.row_count().hash(&mut hasher);
        for node in flow_nodes.iter() {
            node.stage.hash(&mut hasher);
            node.pause_label.hash(&mut hasher);
            node.pause_available.hash(&mut hasher);
            node.skip_available.hash(&mut hasher);
            node.rerun_available.hash(&mut hasher);
            node.off.hash(&mut hasher);
        }
        let scan_state = app.global::<ScanState>();
        scan_state.get_has_rate().hash(&mut hasher);
        scan_state.get_rate_line().hash(&mut hasher);
        let steps = scan_state.get_steps();
        steps.row_count().hash(&mut hasher);
        for row in steps.iter() {
            row.key.hash(&mut hasher);
            row.state.hash(&mut hasher);
            row.detail.hash(&mut hasher);
            row.badge.hash(&mut hasher);
            row.done.hash(&mut hasher);
            row.total.hash(&mut hasher);
            row.busy.hash(&mut hasher);
            row.model.hash(&mut hasher);
        }
        if !paused && run_active {
            (((now / 1_000.0) as u64) * 31).hash(&mut hasher);
        }
        let fingerprint = hasher.finish();
        if fingerprint == self.fingerprint.get() {
            return;
        }
        self.fingerprint.set(fingerprint);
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

fn on_scan(app: &App) -> bool {
    app.global::<AppState>().get_page() == "scan"
}

fn page_width(app: &App) -> f64 {
    let shell = app.global::<Shell>();
    if !shell.get_side_live() {
        return shell.get_window_width() as f64;
    }
    let side = if shell.get_side_hidden() {
        0.0
    } else {
        shell.get_side_width() as f64
    };
    (shell.get_window_width() as f64 - side - 16.0).max(0.0)
}

fn grid_key(app: &App) -> f64 {
    page_width(app)
}

/// The bench leaves room for the scan's 244 px rail and 16 px outer padding.
fn bench_width(app: &App) -> f64 {
    (page_width(app) - 244.0 - 32.0).max(0.0)
}

fn grid_columns(app: &App, full_cards: bool) -> (i32, i32) {
    let main = bench_width(app);
    let (least, most) = if full_cards { (380.0, 2) } else { (320.0, 3) };
    let gap = 12.0;
    let columns = (((main + gap) / (least + gap)).floor() as i32).clamp(1, most);
    let pool_columns = if main >= 700.0 { 2 } else { 1 };
    (columns, pool_columns)
}

fn stepper_info(ctl: &Ctl, key: &str) -> Option<(i64, bool, bool)> {
    let limits = ctl.limits.borrow();
    let limits = limits.as_ref()?;
    if key == "identify_decision_workers" || key == "identify_vision_workers" {
        let settings = ctl.settings.borrow();
        let fallback = if key == "identify_decision_workers" { 1 } else { 2 };
        let current = settings
            .get(key)
            .and_then(Value::as_i64)
            .filter(|value| *value > 0)
            .unwrap_or(fallback);
        let max = limits.identify.max.max(1);
        Some((current, current > 1, current < max))
    } else {
        let limit = match key {
            "workers" => &limits.cull,
            "detect_workers" => &limits.detect,
            "analysis_workers" => &limits.identify,
            "preview_workers" => &limits.preview,
            _ => return None,
        };
        Some((
            limit.current,
            limit.current > limit.min,
            limit.current < limit.max,
        ))
    }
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
        last_report_at: worker
            .last_report_at
            .parse::<i64>()
            .ok()
            .filter(|at| *at > 0)
            .map(|at| at as f64),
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
        scan.set_inspected_image(Image::default());
        scan.set_inspected_facts(model(Vec::new()));
    }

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
        let identify_match = if recent_match.is_none() && worker_match.is_none() {
            let identify = app.global::<IdentifyLive>();
            let active = identify.get_active();
            let found = active
                .iter()
                .find(|item| item.image_id as i64 == image_id);
            if let Some(item) = found {
                Some(item)
            } else if identify.get_has_current()
                && identify.get_current().image_id as i64 == image_id
            {
                Some(identify.get_current())
            } else {
                None
            }
        } else {
            None
        };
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
            } else if let Some(item) = identify_match {
                let file = filename_from_path(&item.path);
                let timing = if item.ms > 0.0 {
                    format!("{:.0} ms", item.ms)
                } else {
                    String::new()
                };
                let boxes = frame_boxes_for_image(
                    &self.workers.borrow(),
                    &self.recent.borrow(),
                    item.image_id,
                )
                .unwrap_or_default();
                (
                    file,
                    String::new(),
                    false,
                    None,
                    boxes,
                    None,
                    None,
                    (translate("Stage"), stage_item_text(&item.stage, false)),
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

    fn step_pool(&self, app: &App, key: &str, delta: i64) {
        let next = match key {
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
                    .and_then(Value::as_i64)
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
        let mut patch = serde_json::Map::new();
        patch.insert(key.to_string(), json!(next));
        if let Some(exec) = exec.as_ref() {
            exec.call(app, "save_settings", Value::Object(patch), |_app, _reply| {});
        }
    }
}

fn limit_mut<'a>(limits: &'a mut WorkerLimits, key: &str) -> Option<&'a mut conrod_view::types::WorkerLimit> {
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

    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize, Model};

    use crate::bridge::{EngineApi, Snapshots};
    use crate::testing::window;
    use crate::{AppState, IdentifyItem};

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

        fn review(&self, _job: i64) -> anyhow::Result<conrod_view::review_types::ReviewPayload> {
            Ok(conrod_view::review_types::ReviewPayload::default())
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

    fn live_page() -> (App, Rc<Ctl>, Arc<Recorder>) {
        let app = window();
        app.window().set_size(LogicalSize::new(2600.0, 4200.0));
        app.global::<AppState>().set_page("scan".into());
        let shell = app.global::<Shell>();
        shell.set_window_width(2600.0);
        shell.set_side_live(true);
        shell.set_side_hidden(false);
        shell.set_side_width(248.0);
        let recorder = Arc::new(Recorder::default());
        let exec: Rc<RefCell<Option<Exec>>> =
            Rc::new(RefCell::new(Some(Exec::new(recorder.clone()))));
        crate::screens::scan::install(&app, None, exec.clone(), false);
        crate::screens::scan_flow::install(&app, None, exec.clone(), false);
        let ctl = install(&app, None, exec, false);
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

    fn step_aria(app: &App, key: &str) -> String {
        let steps = app.global::<crate::ScanState>().get_steps();
        let row = (0..steps.row_count())
            .filter_map(|i| steps.row_data(i))
            .find(|row| row.key.as_str() == key)
            .expect("rail row");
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

    fn filter_to(app: &App, ctl: &Ctl, key: &str) {
        app.global::<ScanFlowState>().invoke_set_filter(key.into());
        ctl.sync(app);
        settle(app);
    }

    fn row_value(card: &ScanVisionCard, label: &str) -> String {
        card.rows
            .iter()
            .find(|row| row.label.as_str() == label)
            .map(|row| row.value.to_string())
            .unwrap_or_default()
    }

    #[test]
    fn the_fixture_cards_are_derived_from_the_mock_cars_and_decider() {
        let (app, _ctl, _) = page("running-details");
        settle(&app);
        let state = app.global::<ScanWorkersState>();

        // 9 active cull lanes + 2 OCR + 1 Moments + 2 Vision = 14 active threads.
        assert_eq!(state.get_all_count().as_str(), "14 Active");
        assert_eq!(
            state.get_all_title().as_str(),
            "All Active Workers (14 Threads Running)"
        );
        assert_eq!(state.get_all_metrics().as_str(), "9 frames/sec · 3 Active Stages");
        assert_eq!(state.get_workers_total().as_str(), "14 threads");
        assert_eq!(state.get_cpu_text().as_str(), "—", "no load telemetry is invented");
        assert_eq!(state.get_gpu_text().as_str(), "—", "no load telemetry is invented");

        // One compact CPU pool card, capped at 6 rows and summarized honestly.
        assert!(state.get_has_pool());
        assert_eq!(state.get_pool_title().as_str(), "High-Throughput Pool (01-03)");
        assert_eq!(state.get_pool_workers().row_count(), 6);
        assert!(state.get_has_pool_more());
        assert_eq!(state.get_pool_more().as_str(), "+3 more active threads");
        let first_pool = state.get_pool_workers().row_data(0).unwrap();
        assert_eq!(first_pool.worker.as_str(), "01");
        assert_eq!(first_pool.file.as_str(), "DSC_1041.CR3");
        assert_eq!(first_pool.stage.as_str(), "detect");
        assert!(state
            .get_pool_workers()
            .iter()
            .all(|row| matches!(row.stage.as_str(), "read" | "detect" | "sharpness")));

        // OCR cards carry detections derived from CARS for their frames.
        assert_eq!(state.get_ocr_cards().row_count(), 2);
        let ocr = state.get_ocr_cards().row_data(0).unwrap();
        assert_eq!(ocr.header.as_str(), "Worker 10 · 04 OCR");
        assert!(ocr.file.as_str() == "DSC_1046.CR3");
        assert_eq!(ocr.detections.row_count(), 3);
        let classes: Vec<String> = ocr
            .detections
            .iter()
            .map(|row| row.class.to_string())
            .collect();
        assert!(classes.contains(&translate("Race Number (Door)")));
        assert!(classes.contains(&translate("Windscreen Banner")));
        assert!(classes.contains(&translate("License Plate")));
        let car = crate::bridge::mock::mock_car_for_image(1005);
        let texts: Vec<String> = ocr.detections.iter().map(|row| row.text.to_string()).collect();
        assert!(texts.contains(&car[4].to_string()));
        assert!(texts.contains(&car[5].to_string()));
        assert!(texts.contains(&car[3].to_string()));
        assert!(ocr.footer.as_str().contains("3 detections"), "{}", ocr.footer);

        // Moments card carries the 7 mock decider probabilities, sorted.
        assert_eq!(state.get_moment_cards().row_count(), 1);
        let moments = state.get_moment_cards().row_data(0).unwrap();
        assert_eq!(moments.header.as_str(), "Worker 12 · 05 Moments");
        assert!(moments.bars.row_count() >= 7);
        let fractions: Vec<f32> = moments.bars.iter().map(|bar| bar.fraction).collect();
        assert!(
            fractions.windows(2).all(|pair| pair[0] >= pair[1]),
            "bars sorted high to low: {fractions:?}"
        );
        assert!(fractions[0] >= 0.0 && fractions[0] <= 1.0);
        assert!(moments.threshold_label.as_str().contains("Decision Threshold"));
        assert!(moments.has_threshold);
        assert!(moments.match_line.as_str().contains("Match"));
        assert!(moments.details.row_count() > 0);

        // Vision cards carry the CARS metadata and honest unavailable rows.
        assert_eq!(state.get_vision_cards().row_count(), 2);
        let vision = state.get_vision_cards().row_data(0).unwrap();
        assert_eq!(vision.header.as_str(), "Worker 13 · 06 Vision");
        let car = crate::bridge::mock::mock_car_for_image(1010);
        assert_eq!(row_value(&vision, &translate("Make")), car[0]);
        assert_eq!(row_value(&vision, &translate("Model")), car[1]);
        assert_eq!(row_value(&vision, &translate("Race Number")), car[4]);
        assert_eq!(row_value(&vision, &translate("Class")), "—");
        assert!(vision.subject_chip.as_str().contains(&car[4]));
        assert!(vision.summary.row_count() > 0);
        assert!(vision.boxes.row_count() > 0);

        // The old left rail and Details cards are gone from the live layout.
        assert!(at(&app, "All Workers").is_some());
        assert!(at(&app, "Details").is_none());
    }

    #[test]
    fn the_rail_and_stage_header_filter_and_clear_all_workers() {
        let (app, ctl, recorder) = page("running-details");
        settle(&app);
        let state = app.global::<ScanWorkersState>();

        // Filter to OCR by clicking its rail row.
        click_label(&app, &step_aria(&app, "identify:ocr"));
        ctl.sync(&app);
        settle(&app);
        assert_eq!(app.global::<ScanFlowState>().get_filter(), "identify:ocr");
        assert_eq!(state.get_stage_kind().as_str(), "ocr");
        assert_eq!(
            state.get_stage_title().as_str(),
            "04 Reading Numbers (OCR) — 2 Active Workers"
        );
        assert_eq!(state.get_stage_model().as_str(), "plate + OCR readers");
        assert_eq!(state.get_stage_progress().as_str(), "12 / 61 · 2 busy · 20% complete");
        assert_eq!(state.get_stage_worker_key().as_str(), "analysis_workers");
        assert!(state.get_stage_has_stepper());
        assert_eq!(state.get_stage_worker_count(), 3);
        assert!(state.get_stage_can_less());
        assert!(state.get_stage_can_more());
        assert!(state.get_stage_pause_available());
        assert!(state.get_stage_skip_available());
        assert!(!state.get_stage_rerun_available());
        assert_eq!(state.get_ocr_cards().row_count(), 2);
        assert_eq!(state.get_moment_cards().row_count(), 0);
        assert_eq!(state.get_vision_cards().row_count(), 0);
        assert!(!state.get_has_pool());

        // The header's worker stepper saves the matching identify pool key.
        click_label(&app, "Fewer reading numbers (ocr) workers");
        let calls = wait_for(&recorder, "save_settings");
        let (_, args) = calls
            .iter()
            .find(|(action, _)| action == "save_settings")
            .expect("the header stepper reached the engine");
        assert_eq!(args["analysis_workers"], 2);
        assert_eq!(state.get_stage_worker_count(), 2);

        // All Workers clears the filter and shows every card again.
        click_label(&app, "All Workers");
        ctl.sync(&app);
        settle(&app);
        assert_eq!(app.global::<ScanFlowState>().get_filter(), "");
        assert_eq!(state.get_stage_kind().as_str(), "");
        assert_eq!(state.get_ocr_cards().row_count(), 2);
        assert_eq!(state.get_moment_cards().row_count(), 1);
        assert_eq!(state.get_vision_cards().row_count(), 2);

        // Group / pick are clickable filters with an honest barrier.
        filter_to(&app, &ctl, "group");
        assert_eq!(state.get_stage_kind().as_str(), "barrier");
        assert!(state.get_barrier());
        assert_eq!(state.get_barrier_title().as_str(), "Grouping");
        assert!(state.get_barrier_note().as_str().contains("no workers"));
        assert_eq!(
            state.get_stage_title().as_str(),
            "07 Grouping Bursts — 0 Active Workers"
        );
        assert!(at(&app, "Grouping").is_some());
        filter_to(&app, &ctl, "pick");
        assert_eq!(state.get_barrier_title().as_str(), "Picking");
        assert_eq!(
            state.get_stage_title().as_str(),
            "08 Picking Keepers — 0 Active Workers"
        );
    }

    #[test]
    fn pool_stages_show_the_filtered_pool_and_its_stepper() {
        let (app, ctl, recorder) = page("running-details");
        click_label(&app, &step_aria(&app, "sharpness"));
        ctl.sync(&app);
        settle(&app);
        let state = app.global::<ScanWorkersState>();
        assert_eq!(state.get_stage_kind().as_str(), "pool");
        assert!(state.get_has_pool());
        assert_eq!(state.get_pool_subtitle().as_str(), "Checking Sharpness");
        assert_eq!(
            state.get_stage_title().as_str(),
            "03 Checking Sharpness — 5 Active Workers"
        );
        assert!(state
            .get_pool_workers()
            .iter()
            .all(|row| row.stage == "sharpness"));
        assert!(state.get_pool_workers().row_count() > 0);
        assert_eq!(state.get_stage_worker_key().as_str(), "workers");
        assert_eq!(state.get_stage_worker_count(), 6);
        click_label(&app, "Fewer checking sharpness workers");
        let calls = wait_for(&recorder, "save_settings");
        let (_, args) = calls
            .iter()
            .find(|(action, _)| action == "save_settings")
            .expect("the pool stepper reached the engine");
        assert_eq!(args["workers"], 5);
        assert_eq!(state.get_stage_worker_count(), 5);
    }

    #[test]
    fn moments_and_vision_filters_show_their_specialized_cards_and_seat_steppers() {
        let (app, ctl, recorder) = page("running-details");
        filter_to(&app, &ctl, "identify:decision");
        let state = app.global::<ScanWorkersState>();
        assert_eq!(state.get_stage_kind().as_str(), "moments");
        assert_eq!(
            state.get_stage_title().as_str(),
            "05 Spotting Moments — 1 Active Worker"
        );
        assert_eq!(state.get_moment_cards().row_count(), 1);
        assert_eq!(state.get_ocr_cards().row_count(), 0);
        assert_eq!(state.get_stage_model().as_str(), "local decision model");
        assert_eq!(state.get_stage_worker_key().as_str(), "identify_decision_workers");
        assert_eq!(state.get_stage_worker_count(), 1);
        assert!(state.get_stage_skip_available());
        click_label(&app, "More spotting moments workers");
        let calls = wait_for(&recorder, "save_settings");
        let (_, args) = calls
            .iter()
            .find(|(action, _)| action == "save_settings")
            .expect("decision seat stepper reached the engine");
        assert_eq!(args["identify_decision_workers"], 2);

        filter_to(&app, &ctl, "identify:vision");
        assert_eq!(state.get_stage_kind().as_str(), "vision");
        assert_eq!(
            state.get_stage_title().as_str(),
            "06 Naming Subjects (Vision) — 2 Active Workers"
        );
        assert_eq!(state.get_vision_cards().row_count(), 2);
        assert_eq!(state.get_stage_model().as_str(), "qwen2.5vl:7b via Ollama");
        assert_eq!(state.get_stage_worker_key().as_str(), "identify_vision_workers");
        assert_eq!(state.get_stage_worker_count(), 2);
        assert!(state.get_stage_can_less());
        click_label(&app, "Fewer naming subjects (vision) workers");
        let calls = wait_for(&recorder, "save_settings");
        let (_, args) = calls
            .iter()
            .rev()
            .find(|(action, _)| action == "save_settings")
            .expect("vision seat stepper reached the engine");
        assert_eq!(args["identify_vision_workers"], 1);
        assert_eq!(state.get_stage_worker_count(), 1);
    }

    #[test]
    fn the_filmstrip_collapses_and_a_thumbnail_opens_the_inspector() {
        let (app, ctl, _) = page("running-details");
        let state = app.global::<ScanWorkersState>();
        assert!(!state.get_has_recent());
        for frame in fixture_recent() {
            ctl.images
                .borrow_mut()
                .insert(frame.image_id, Image::default());
        }
        ctl.sync(&app);
        settle(&app);
        assert!(state.get_has_recent());
        assert_eq!(state.get_recent().row_count(), 6);
        assert_eq!(state.get_recent_count_text().as_str(), "6 frames");
        assert_eq!(state.get_recent_note().as_str(), "newest first");
        assert!(at(&app, "Just finished").is_some());

        assert!(state.get_recent_open());
        click_label(&app, "Just finished");
        assert!(!state.get_recent_open(), "the header collapses the strip");
        assert!(state.get_recent().row_count() == 6, "the stored frames stay");
        click_label(&app, "Just finished");
        assert!(state.get_recent_open(), "and expands it again");

        let first = state.get_recent().row_data(0).unwrap();
        assert_eq!(first.aria.as_str(), "DSC_1046.CR3 · Sharp");
        assert!(at(&app, &first.aria).is_some());
        click_label(&app, &first.aria);
        let scan = app.global::<ScanState>();
        assert!(scan.get_inspected_open());
        assert_eq!(scan.get_inspected_file().as_str(), "DSC_1046.CR3");
        assert!(scan.get_inspected_facts().row_count() >= 5);
        assert!(at(&app, "Back to workers").is_some());
        click_label(&app, "Back to workers");
        assert!(!scan.get_inspected_open());

        // Narrow layouts stack the inspector; wide layouts keep two columns.
        app.global::<Shell>().set_window_width(900.0);
        app.global::<Shell>().set_side_live(true);
        app.global::<Shell>().set_side_hidden(false);
        app.global::<Shell>().set_side_width(248.0);
        ctl.sync(&app);
        assert!(!scan.get_inspector_wide());
        app.global::<Shell>().set_window_width(2600.0);
        ctl.sync(&app);
        assert!(scan.get_inspector_wide());
    }

    #[test]
    fn the_shared_grid_and_docked_rail_and_strip_match_the_reference_geometry() {
        let app = window();
        app.window().set_size(LogicalSize::new(1344.0, 756.0));
        app.global::<AppState>().set_page("scan".into());
        let shell = app.global::<Shell>();
        shell.set_window_width(1344.0);
        shell.set_side_live(true);
        shell.set_side_hidden(false);
        shell.set_side_width(248.0);
        let exec: Rc<RefCell<Option<Exec>>> = Rc::new(RefCell::new(None));
        crate::screens::scan::install(&app, Some("running-details"), exec.clone(), true);
        crate::screens::scan_flow::install(&app, Some("running-details"), exec.clone(), true);
        let ctl = install(&app, Some("running-details"), exec, true);
        for frame in fixture_recent() {
            ctl.images
                .borrow_mut()
                .insert(frame.image_id, Image::default());
        }
        ctl.sync(&app);
        settle(&app);
        let state = app.global::<ScanWorkersState>();
        assert_eq!(state.get_columns(), 2, "the sidebar leaves room for two cards");
        assert_eq!(state.get_pool_columns(), 2);
        let first = state.get_ocr_cards().row_data(0).unwrap();
        let (card_at, _) = at(&app, &first.aria).expect("first OCR card drawn");
        let second = state.get_ocr_cards().row_data(1).unwrap();
        let (second_at, _) = at(&app, &second.aria).expect("second OCR card drawn");
        assert!(second_at.x > card_at.x && (second_at.y - card_at.y).abs() < 1.0);
        let moment = state.get_moment_cards().row_data(0).unwrap();
        let (moment_at, _) = at(&app, &moment.aria).expect("Moments card drawn");
        assert!(moment_at.y > card_at.y);
        assert!(at(&app, "Albums and filters").is_some(), "the scan keeps its sidebar");
        let rail_label = step_aria(&app, "identify:ocr");
        let (rail_at, _) = at(&app, &rail_label).expect("rail OCR row drawn");
        assert!(
            rail_at.x > card_at.x,
            "rail is right of the main stage: rail {}, card {}",
            rail_at.x,
            card_at.x
        );

        let (strip_open, _) = at(&app, "Just finished").expect("docked filmstrip");
        assert!(strip_open.y > 550.0 && strip_open.y < 650.0);

        app.window().set_size(LogicalSize::new(900.0, 620.0));
        app.global::<Shell>().set_window_width(900.0);
        ctl.sync(&app);
        settle(&app);
        assert_eq!(state.get_columns(), 1);
        assert_eq!(state.get_pool_columns(), 1);
        let (rail_at, _) = at(&app, &rail_label).expect("rail drawn narrow");
        assert!(rail_at.x > 650.0, "rail stays on the right at the minimum window size");

        // Filtered OCR previews sit side by side in the reference window.
        app.window().set_size(LogicalSize::new(1344.0, 756.0));
        app.global::<Shell>().set_window_width(1344.0);
        app.global::<ScanFlowState>().invoke_set_filter("identify:ocr".into());
        ctl.sync(&app);
        assert_eq!(state.get_columns(), 2);
        let second = state.get_ocr_cards().row_data(1).unwrap();
        let (left, _) = at(&app, &first.aria).expect("first filtered OCR card");
        let (right, _) = at(&app, &second.aria).expect("second filtered OCR card");
        assert!(right.x > left.x && (right.y - left.y).abs() < 1.0);
    }

    #[test]
    fn live_metadata_reads_show_the_real_file_and_task_in_the_pool() {
        let (app, ctl, _) = live_page();
        let live = app.global::<ScanLive>();
        live.set_job_id(7);
        live.set_state("running".into());
        live.set_stage("read".into());
        live.set_done(114);
        live.set_total(2141);
        live.set_workers(model(vec![crate::WorkerLane {
            stage: "read".into(),
            state: "working".into(),
            file: "IMG_0115.CR3".into(),
            step: "read:metadata".into(),
            last_report_at: (now_ms() as i64).to_string().into(),
            ..Default::default()
        }]));
        ctl.tick(&app);
        let state = app.global::<ScanWorkersState>();
        assert_eq!(state.get_workers_total(), "1 thread");
        assert!(!state.get_empty());
        let worker = state
            .get_pool_workers()
            .row_data(0)
            .expect("metadata worker");
        assert_eq!(worker.file, "IMG_0115.CR3");
        assert_eq!(worker.task, "Reading capture metadata");
        assert_eq!(worker.state, "busy");
        assert!(!state.get_has_recent(), "metadata reads are not finished photos");
    }

    #[test]
    fn a_real_run_maps_live_workers_identify_and_decider_then_clears() {
        let (app, ctl, _) = live_page();
        let state = app.global::<ScanWorkersState>();
        assert_eq!(state.get_ocr_cards().row_count(), 0, "no fixture cards");
        assert_eq!(state.get_moment_cards().row_count(), 0);
        assert_eq!(state.get_pool_workers().row_count(), 0);
        assert!(!state.get_has_pool());
        assert!(ctl.limits.borrow().is_none());

        let live = app.global::<ScanLive>();
        live.set_job_id(7);
        live.set_state("running".into());
        live.set_stage("identify:vision".into());
        live.set_done(25);
        live.set_total(100);
        live.set_rate_per_s(12.0);
        let mut frame = crate::LiveFrame::default();
        frame.image_id = 9001;
        frame.file = "REAL_9001.CR3".into();
        frame.step = "detect".into();
        frame.verdict = "sharp".into();
        frame.boxes = model(vec![crate::LiveBox {
            cls: "car".into(),
            conf: 0.9,
            x1: 0.2,
            y1: 0.3,
            x2: 0.6,
            y2: 0.7,
        }]);
        live.set_workers(model(vec![
            crate::WorkerLane {
                stage: "detect".into(),
                worker_index: 0,
                lane: 0,
                state: "busy".into(),
                waiting_for: "".into(),
                last_report_at: (now_ms() as i64).to_string().into(),
                file: "REAL_9001.CR3".into(),
                step: "detect".into(),
                ms_in_step: 10.0,
                has_current: true,
                current: frame.clone(),
            },
            crate::WorkerLane {
                stage: "identify:ocr".into(),
                worker_index: 1,
                lane: 1,
                state: "busy".into(),
                waiting_for: "".into(),
                last_report_at: (now_ms() as i64).to_string().into(),
                file: "REAL_9002.CR3".into(),
                step: "ocr".into(),
                ms_in_step: 25.0,
                has_current: true,
                current: crate::LiveFrame {
                    image_id: 9002,
                    file: "REAL_9002.CR3".into(),
                    step: "ocr".into(),
                    boxes: model(Vec::new()),
                    ..Default::default()
                },
            },
        ]));
        drop(live);

        let identify = app.global::<IdentifyLive>();
        identify.set_state("running".into());
        identify.set_stage("vision".into());
        identify.set_model("qwen2.5vl:7b".into());
        identify.set_has_current(false);
        let mut item = IdentifyItem::default();
        item.detection_id = 501;
        item.image_id = 9001;
        item.path = "/photos/REAL_9001.CR3".into();
        item.stage = "vision".into();
        item.number = "42".into();
        item.number_conf = 0.91;
        item.make = "Testmake".into();
        item.model = "Testmodel".into();
        item.team = "Testteam".into();
        item.colour = "Red".into();
        item.reply = "{\"class\":\"GT\",\"body_style\":\"Coupe\"}".into();
        item.ms = 123.0;
        item.worker = 1;
        identify.set_active(model(vec![item]));
        drop(identify);

        let decider = app.global::<DeciderLive>();
        decider.set_state("running".into());
        decider.set_enabled(true);
        decider.set_busy(true);
        decider.set_model("Test Decider".into());
        decider.set_message("Answering questions".into());
        decider.set_has_current(false);
        decider.set_recent(model(vec![crate::DeciderRecent {
            label: "/photos/REAL_9001.CR3".into(),
            thumb: "".into(),
            ms: 250.0,
            tokens: 10,
            ok: true,
            says: model(vec![crate::DeciderSaid {
                id: "moment".into(),
                kind: "choice".into(),
                text: "Which moment is this?".into(),
                label: "overtake".into(),
                p: 0.92,
                bars: model(vec![
                    crate::DeciderBar { label: "overtake".into(), p: 0.92 },
                    crate::DeciderBar { label: "apex".into(), p: 0.08 },
                ]),
            }]),
        }]));
        drop(decider);

        ctl.images.borrow_mut().insert(9001, Image::default());
        ctl.tick(&app);
        settle(&app);

        assert_eq!(state.get_all_title().as_str(), "All Active Workers (4 Threads Running)");
        assert!(state.get_all_metrics().as_str().starts_with("12 frames/sec"));
        assert_eq!(state.get_ocr_cards().row_count(), 1, "OCR fallback from ScanLive lane");
        assert_eq!(state.get_vision_cards().row_count(), 1, "Vision card from IdentifyLive");
        assert_eq!(state.get_moment_cards().row_count(), 1, "Moments card from DeciderLive");
        assert_eq!(state.get_pool_workers().row_count(), 1);
        let vision = state.get_vision_cards().row_data(0).unwrap();
        assert_eq!(vision.header.as_str(), "Worker 02 · 06 Vision");
        assert_eq!(row_value(&vision, &translate("Class")), "GT");
        assert_eq!(row_value(&vision, &translate("Body Style")), "Coupe");
        assert_eq!(row_value(&vision, &translate("Race Number")), "42");
        assert!(vision.subject_chip.as_str().contains("Vehicle #42"));
        let moments = state.get_moment_cards().row_data(0).unwrap();
        assert_eq!(moments.bars.row_count(), 2);
        assert!(moments.has_badge);
        assert!(moments.badge.as_str().contains("MOMENT DETECTED"));
        assert!(moments.match_line.as_str().contains("KEEP RECOMMENDED"));
        assert!(row_value_meta(&moments, &translate("Decider model")) == "Test Decider");
        let ocr = state.get_ocr_cards().row_data(0).unwrap();
        assert_eq!(ocr.file.as_str(), "REAL_9002.CR3");

        // An idle engine clears every live card again.
        let live = app.global::<ScanLive>();
        live.set_job_id(-1);
        live.set_state("".into());
        drop(live);
        ctl.tick(&app);
        settle(&app);
        assert_eq!(state.get_ocr_cards().row_count(), 0);
        assert_eq!(state.get_vision_cards().row_count(), 0);
        assert_eq!(state.get_moment_cards().row_count(), 0);
        assert_eq!(state.get_pool_workers().row_count(), 0);
        assert!(!state.get_has_pool());
        assert!(state.get_empty());
    }

    #[test]
    fn live_ocr_phase_wins_over_item_stage_and_idle_decider_does_not_linger() {
        let (app, ctl, _) = live_page();
        let state = app.global::<ScanWorkersState>();
        let live = app.global::<ScanLive>();
        live.set_job_id(8);
        live.set_state("running".into());
        live.set_stage("identify:ocr".into());
        live.set_done(1);
        live.set_total(2);
        live.set_rate_per_s(4.0);
        live.set_workers(model(Vec::new()));
        drop(live);

        let identify = app.global::<IdentifyLive>();
        identify.set_state("running".into());
        identify.set_stage("read".into());
        identify.set_model("ocr-model".into());
        identify.set_has_phase(true);
        identify.set_phase(crate::IdentifyPhase {
            name: "ocr".into(),
            done: 1,
            total: 2,
            state: "running".into(),
        });
        let mut item = IdentifyItem::default();
        item.detection_id = 601;
        item.image_id = 9003;
        item.path = "/photos/OCR_9003.CR3".into();
        item.stage = "vision".into();
        item.worker = 1;
        item.number = "88".into();
        item.number_conf = 0.98;
        identify.set_active(model(vec![item]));
        identify.set_has_current(false);
        drop(identify);

        let decider = app.global::<DeciderLive>();
        decider.set_state("ready".into());
        decider.set_busy(false);
        decider.set_has_current(false);
        decider.set_recent(model(vec![crate::DeciderRecent {
            label: "/photos/OLD.CR3".into(),
            thumb: "".into(),
            ms: 200.0,
            tokens: 10,
            ok: true,
            says: model(vec![crate::DeciderSaid {
                id: "moment".into(),
                kind: "choice".into(),
                text: "Which moment is this?".into(),
                label: "apex".into(),
                p: 0.9,
                bars: model(vec![crate::DeciderBar { label: "apex".into(), p: 0.9 }]),
            }]),
        }]));
        drop(decider);

        ctl.images.borrow_mut().insert(9003, Image::default());
        ctl.tick(&app);
        settle(&app);

        assert_eq!(state.get_ocr_cards().row_count(), 1);
        assert_eq!(state.get_vision_cards().row_count(), 0);
        assert_eq!(state.get_moment_cards().row_count(), 0);
        let ocr = state.get_ocr_cards().row_data(0).unwrap();
        assert_eq!(ocr.header.as_str(), "Worker 02 · 04 OCR");
        assert_eq!(ocr.detections.row_count(), 1);
        assert_eq!(ocr.detections.row_data(0).unwrap().text.as_str(), "88");
    }

    fn row_value_meta(card: &ScanMomentCard, label: &str) -> String {
        card.details
            .iter()
            .find(|row| row.label.as_str() == label)
            .map(|row| row.value.to_string())
            .unwrap_or_default()
    }

    #[test]
    fn the_scan_slint_sources_have_no_hardcoded_mockup_numbers_or_faces() {
        for (name, source) in [
            ("scan.slint", include_str!("../../ui/panel/scan.slint")),
            ("scan-workers.slint", include_str!("../../ui/panel/scan-workers.slint")),
            ("scan-flow.slint", include_str!("../../ui/panel/scan-flow.slint")),
        ] {
            for forbidden in [
                concat!("18", " Active"),
                concat!("91", "%"),
                concat!("4,", "463"),
                concat!("Wheel-to-", "Wheel"),
                concat!("20261011_", "B1000"),
                concat!("Ford", " Mustang"),
                concat!("Finding", " Faces"),
                concat!("closed", "_eyes"),
                concat!("include", "_people"),
            ] {
                assert!(
                    !source.contains(forbidden),
                    "{name} contains the forbidden literal {forbidden:?}"
                );
            }
        }
    }

    #[test]
    fn no_active_workers_keeps_an_honest_empty_state() {
        let (app, ctl, _) = page("running-details");
        ctl.set_run(&app, Vec::new(), Vec::new(), false, true, "detect".into(), String::new());
        settle(&app);
        let state = app.global::<ScanWorkersState>();
        assert!(state.get_empty());
        assert!(!state.get_has_pool());
        assert!(!state.get_barrier());
        assert_eq!(state.get_all_count().as_str(), "0 Active");
    }
}
