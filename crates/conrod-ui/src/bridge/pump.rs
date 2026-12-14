//! The 250 ms engine pump.
//!
//! It copies what `crates/conrod-app` did on its status thread: tick the local
//! model service, take the four live snapshots, and push whatever changed into
//! the Slint globals on the event loop. A snapshot that did not change is not
//! sent, so the window stays idle when the engine does.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use conrod_core::progress::{AfKind, LiveFrame, ScanProgress};
use serde::Deserialize;
use serde_json::Value;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::{App, DeciderLive, IdentifyLive, ScanLive, Startup, Status};

use super::{EngineApi, Snapshots};

/// How often the engine is read, as `conrod-app` read it.
const TICK: Duration = Duration::from_millis(250);

pub struct Pump {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

/// The snapshots that changed since the last pass.
#[derive(Default)]
struct Changes {
    startup: Option<Value>,
    scan: Option<Value>,
    identify: Option<Value>,
    decider: Option<Value>,
    status: Option<Value>,
}

impl Changes {
    fn any(&self) -> bool {
        self.startup.is_some()
            || self.scan.is_some()
            || self.identify.is_some()
            || self.decider.is_some()
            || self.status.is_some()
    }
}

impl Pump {
    pub fn start(engine: Arc<dyn EngineApi>, app: &App) -> Pump {
        let stop = Arc::new(AtomicBool::new(false));
        let weak = app.as_weak();
        let flag = stop.clone();
        let worker = std::thread::Builder::new()
            .name("conrod-pump".into())
            .spawn(move || {
                let mut last = Snapshots::default();
                while !flag.load(Ordering::Acquire) {
                    std::thread::sleep(TICK);
                    engine.tick();
                    if engine.quit_requested() {
                        let _ = slint::invoke_from_event_loop(|| {
                            let _ = slint::quit_event_loop();
                        });
                        return;
                    }
                    let now = engine.snapshots();
                    let changes = Changes {
                        startup: changed(&last.startup, &now.startup),
                        scan: changed(&last.scan, &now.scan),
                        identify: changed(&last.identify, &now.identify),
                        decider: changed(&last.decider, &now.decider),
                        status: changed(&last.status, &now.status),
                    };
                    last = now;
                    if !changes.any() {
                        continue;
                    }
                    let weak = weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(app) = weak.upgrade() {
                            apply(&app, changes);
                        }
                    });
                }
            })
            .expect("a thread for the engine pump");
        Pump {
            stop,
            worker: Some(worker),
        }
    }
}

impl Drop for Pump {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// The value to send for a source: only a present, changed snapshot.
fn changed(last: &Option<Value>, now: &Option<Value>) -> Option<Value> {
    match now {
        Some(now) if last.as_ref() != Some(now) => Some(now.clone()),
        _ => None,
    }
}

fn apply(app: &App, changes: Changes) {
    let _span = crate::ui_trace::TraceSpan::new("pump-apply", app);
    if let Some(value) = changes.startup {
        apply_startup(app, &value);
    }
    if let Some(value) = changes.scan {
        apply_scan(app, &value);
    }
    if let Some(value) = changes.identify {
        apply_identify(app, &value);
    }
    if let Some(value) = changes.decider {
        apply_decider(app, &value);
    }
    if let Some(value) = changes.status {
        apply_status(app, &value);
    }
}

fn list<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn int(value: i64) -> i32 {
    value.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

fn count(value: u64) -> i32 {
    value.min(i32::MAX as u64) as i32
}

// ---- startup ------------------------------------------------------------

#[derive(Deserialize, Default)]
struct StartupJson {
    #[serde(default)]
    step: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    detail: Option<String>,
    #[serde(default)]
    model: Option<ModelJson>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    done: i64,
    #[serde(default)]
    total: i64,
    #[serde(default)]
    ready: bool,
    #[serde(default)]
    completed: Vec<StepJson>,
}

#[derive(Deserialize, Default)]
struct ModelJson {
    #[serde(default)]
    name: String,
    #[serde(default)]
    file: String,
    #[serde(default)]
    bytes: Option<u64>,
}

#[derive(Deserialize, Default)]
struct StepJson {
    #[serde(default)]
    step: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    detail: Option<String>,
    #[serde(default)]
    model: Option<ModelJson>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    ms: u64,
}

/// Put one `startup_status` payload in the splash's global.
pub fn apply_startup(app: &App, value: &Value) {
    let _span = crate::ui_trace::TraceSpan::new("pump-startup", app);
    let Ok(parsed) = serde_json::from_value::<StartupJson>(value.clone()) else {
        return;
    };
    let steps: Vec<crate::StartupStep> = parsed
        .completed
        .into_iter()
        .map(|step| {
            let model = step.model;
            crate::StartupStep {
                step: step.step.into(),
                label: step.label.into(),
                detail: step.detail.unwrap_or_default().into(),
                error: step.error.unwrap_or_default().into(),
                ms: int(step.ms as i64),
                has_model: model.is_some(),
                model_name: model
                    .as_ref()
                    .map(|model| model.name.clone())
                    .unwrap_or_default()
                    .into(),
                model_file: model
                    .as_ref()
                    .map(|model| model.file.clone())
                    .unwrap_or_default()
                    .into(),
                model_bytes: model
                    .as_ref()
                    .and_then(|model| model.bytes)
                    .map_or(-1.0, |bytes| bytes as f32),
            }
        })
        .collect();
    let startup = app.global::<Startup>();
    startup.set_step(parsed.step.into());
    startup.set_label(parsed.label.into());
    startup.set_detail(parsed.detail.unwrap_or_default().into());
    startup.set_error(parsed.error.unwrap_or_default().into());
    match parsed.model {
        Some(model) => {
            startup.set_model_name(model.name.into());
            startup.set_model_file(model.file.into());
            startup.set_model_bytes(model.bytes.map_or(-1.0, |bytes| bytes as f32));
        }
        None => {
            startup.set_model_name("".into());
            startup.set_model_file("".into());
            startup.set_model_bytes(-1.0);
        }
    }
    startup.set_done(int(parsed.done));
    startup.set_total(int(parsed.total));
    startup.set_ready(parsed.ready);
    startup.set_completed(list(steps));
}

// ---- status -------------------------------------------------------------

#[derive(Deserialize, Default)]
struct StatusJson {
    #[serde(default)]
    revision: i64,
    #[serde(default)]
    tasks: Vec<TaskJson>,
    #[serde(default)]
    log: Vec<String>,
    #[serde(default)]
    operations: Vec<String>,
    #[serde(default, rename = "activeJob")]
    active_job: Option<i64>,
    #[serde(default)]
    queue: Vec<i64>,
    #[serde(default, rename = "modelUpdates")]
    model_updates: i64,
    #[serde(default)]
    scan: Option<ScanJson>,
}

#[derive(Deserialize, Default)]
struct TaskJson {
    #[serde(default)]
    id: i64,
    #[serde(default)]
    label: String,
    #[serde(default)]
    detail: Option<String>,
    #[serde(default)]
    state: String,
    #[serde(default)]
    done: u64,
    #[serde(default)]
    total: u64,
    #[serde(default)]
    elapsed: f64,
    #[serde(default)]
    eta: Option<f64>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize, Default)]
struct ScanJson {
    #[serde(default)]
    job: i64,
    #[serde(default)]
    errors: i64,
    #[serde(default, rename = "error_samples")]
    error_samples: Vec<String>,
}

fn apply_status(app: &App, value: &Value) {
    let _span = crate::ui_trace::TraceSpan::new("pump-status", app);
    let Ok(parsed) = serde_json::from_value::<StatusJson>(value.clone()) else {
        return;
    };
    let tasks: Vec<crate::Task> = parsed
        .tasks
        .into_iter()
        .map(|task| crate::Task {
            id: int(task.id),
            label: task.label.into(),
            detail: task.detail.unwrap_or_default().into(),
            state: task.state.into(),
            done: int(task.done as i64),
            total: int(task.total as i64),
            elapsed: task.elapsed as f32,
            eta: task.eta.unwrap_or(-1.0) as f32,
            error: task.error.unwrap_or_default().into(),
        })
        .collect();
    let status = app.global::<Status>();
    status.set_revision(int(parsed.revision));
    status.set_tasks(list(tasks));
    status.set_log(list(parsed.log.into_iter().map(Into::into).collect()));
    status.set_operations(list(
        parsed.operations.into_iter().map(Into::into).collect(),
    ));
    status.set_active_job(parsed.active_job.map_or(-1, int));
    status.set_queue(list(parsed.queue.into_iter().map(int).collect()));
    status.set_model_updates(int(parsed.model_updates));
    match parsed.scan {
        Some(scan) => {
            status.set_has_scan(true);
            let summary = crate::ScanSummary {
                job: int(scan.job),
                errors: int(scan.errors),
                error_samples: list(scan.error_samples.into_iter().map(Into::into).collect()),
            };
            status.set_scan(summary);
        }
        None => status.set_has_scan(false),
    }
}

// ---- scan ---------------------------------------------------------------

fn af_kind(kind: Option<AfKind>) -> &'static str {
    match kind {
        Some(AfKind::Point) => "point",
        Some(AfKind::Grid) => "grid",
        None => "",
    }
}

fn live_frame(frame: &LiveFrame) -> crate::LiveFrame {
    let boxes: Vec<crate::LiveBox> = frame
        .boxes
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|item| crate::LiveBox {
            cls: item.cls.as_str().into(),
            conf: item.conf,
            x1: item.bbox[0],
            y1: item.bbox[1],
            x2: item.bbox[2],
            y2: item.bbox[3],
        })
        .collect();
    let af = frame.af.unwrap_or([-1.0; 4]);
    crate::LiveFrame {
        image_id: int(frame.image_id),
        file: frame.file.as_str().into(),
        step: frame.step.as_str().into(),
        thumb_url: frame.thumb_url.as_deref().unwrap_or_default().into(),
        boxes: list(boxes),
        has_af: frame.af.is_some(),
        af_x1: af[0] as f32,
        af_y1: af[1] as f32,
        af_x2: af[2] as f32,
        af_y2: af[3] as f32,
        af_kind: af_kind(frame.af_kind).into(),
        stars: frame.stars.map_or(0, i32::from),
        verdict: frame.verdict.as_deref().unwrap_or_default().into(),
        panning: frame.panning.unwrap_or(false),
    }
}

fn apply_scan(app: &App, value: &Value) {
    let _span = crate::ui_trace::TraceSpan::new("pump-scan", app);
    let Ok(scan) = serde_json::from_value::<ScanProgress>(value.clone()) else {
        return;
    };
    let recent: Vec<crate::RecentFrame> = scan
        .recent
        .iter()
        .map(|frame| {
            let boxes: Vec<crate::LiveBox> = frame
                .boxes
                .iter()
                .map(|item| crate::LiveBox {
                    cls: item.cls.as_str().into(),
                    conf: item.conf,
                    x1: item.bbox[0],
                    y1: item.bbox[1],
                    x2: item.bbox[2],
                    y2: item.bbox[3],
                })
                .collect();
            let af = frame.af.unwrap_or([-1.0; 4]);
            crate::RecentFrame {
                image_id: int(frame.image_id),
                thumb_url: frame.thumb_url.as_str().into(),
                subject: frame.subject.as_str().into(),
                verdict: frame.verdict.as_str().into(),
                panning: frame.panning,
                label: frame.label.as_deref().unwrap_or_default().into(),
                file: frame.file.as_deref().unwrap_or_default().into(),
                stars: frame.stars.map_or(0, i32::from),
                boxes: list(boxes),
                has_af: frame.af.is_some(),
                af_x1: af[0] as f32,
                af_y1: af[1] as f32,
                af_x2: af[2] as f32,
                af_y2: af[3] as f32,
                af_kind: af_kind(frame.af_kind).into(),
            }
        })
        .collect();
    let stages: Vec<crate::StageNode> = scan
        .pipeline
        .stages
        .iter()
        .map(|stage| crate::StageNode {
            id: stage.id.as_str().into(),
            label: stage.label.as_str().into(),
            model: stage.model.as_str().into(),
            device: stage.device.as_str().into(),
            workers_total: int(stage.workers_total as i64),
            workers_busy: int(stage.workers_busy as i64),
            queue_len: int(stage.queue_len as i64),
            done: count(stage.done),
            total: count(stage.total),
            errors: count(stage.errors),
            status: stage.status.as_str().into(),
            error: stage.error.as_deref().unwrap_or_default().into(),
            skip_consequence: stage.skip_consequence.as_deref().unwrap_or_default().into(),
            parked: stage.parked,
            rate_per_s: stage.rate_per_s as f32,
            eta_s: stage.eta_s.unwrap_or(-1.0) as f32,
        })
        .collect();
    let workers: Vec<crate::WorkerLane> = scan
        .pipeline
        .workers
        .iter()
        .map(|lane| crate::WorkerLane {
            stage: lane.stage.as_str().into(),
            worker_index: int(lane.worker_index as i64),
            lane: int(lane.lane as i64),
            state: lane.state.as_str().into(),
            waiting_for: lane.waiting_for.as_deref().unwrap_or_default().into(),
            last_report_at: lane.last_report_at as f32,
            file: lane.file.as_deref().unwrap_or_default().into(),
            step: lane.step.as_deref().unwrap_or_default().into(),
            ms_in_step: lane.ms_in_step as f32,
            has_current: lane.current.is_some(),
            current: lane
                .current
                .as_ref()
                .map_or_else(crate::LiveFrame::default, live_frame),
        })
        .collect();
    let global = app.global::<ScanLive>();
    global.set_job_id(int(scan.job_id));
    global.set_state(scan.state.as_str().into());
    global.set_stage(scan.stage.as_str().into());
    global.set_stage_index(int(scan.stage_index as i64));
    global.set_stage_count(int(scan.stage_count as i64));
    global.set_done(count(scan.done));
    global.set_total(count(scan.total));
    global.set_rate_per_s(scan.rate_per_s as f32);
    global.set_eta_s(scan.eta_s.unwrap_or(-1.0) as f32);
    global.set_drive(scan.drive.as_deref().unwrap_or_default().into());
    global.set_recent(list(recent));
    global.set_found(crate::Found {
        subjects: count(scan.found.subjects),
        soft: count(scan.found.soft),
        closed_eyes: count(scan.found.closed_eyes),
        numbers: count(scan.found.numbers),
        plates: count(scan.found.plates),
        bursts: count(scan.found.bursts),
        keepers: count(scan.found.keepers),
    });
    global.set_stages(list(stages));
    global.set_workers(list(workers));
    global.set_overall(crate::Overall {
        done: scan.overall.done as f32,
        total: scan.overall.total as f32,
        fraction: scan.overall.fraction as f32,
        rate_per_s: scan.overall.rate_per_s as f32,
        eta_s: scan.overall.eta_s.unwrap_or(-1.0) as f32,
        eta_confident: scan.overall.eta_confident,
    });
}

// ---- identify -----------------------------------------------------------

#[derive(Deserialize, Default)]
struct IdentifyJson {
    #[serde(default)]
    job_id: i64,
    #[serde(default)]
    state: String,
    #[serde(default)]
    done: i64,
    #[serde(default)]
    total: i64,
    #[serde(default)]
    started_at: f64,
    #[serde(default)]
    elapsed_ms: f64,
    #[serde(default)]
    stage: String,
    #[serde(default)]
    phase: Option<PhaseJson>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    vision_off_reason: Option<String>,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    resume_stage: Option<String>,
    #[serde(default)]
    workers: i64,
    #[serde(default)]
    current: Option<ItemJson>,
    #[serde(default)]
    active: Vec<ItemJson>,
    #[serde(default)]
    recent: Vec<ItemJson>,
    #[serde(default)]
    errors: Vec<String>,
}

#[derive(Deserialize, Default)]
struct PhaseJson {
    #[serde(default)]
    name: String,
    #[serde(default)]
    done: i64,
    #[serde(default)]
    total: i64,
    #[serde(default)]
    state: String,
}

#[derive(Deserialize, Default)]
struct ItemJson {
    #[serde(default)]
    detection_id: i64,
    #[serde(default)]
    image_id: i64,
    #[serde(default)]
    path: String,
    #[serde(default)]
    thumb_path: Option<String>,
    #[serde(default)]
    preview_path: Option<String>,
    #[serde(default)]
    crop_path: Option<String>,
    #[serde(default)]
    stage: String,
    #[serde(default)]
    prompt: Option<String>,
    #[serde(default)]
    reply: Value,
    #[serde(default)]
    trace: Vec<String>,
    #[serde(default)]
    number: Option<String>,
    #[serde(default)]
    number_source: Option<String>,
    #[serde(default)]
    number_conf: Option<f64>,
    #[serde(default)]
    plate: Option<String>,
    #[serde(default)]
    make: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    team: Option<String>,
    #[serde(default)]
    colour: Option<String>,
    #[serde(default)]
    action: Vec<String>,
    #[serde(default)]
    entry: Option<String>,
    #[serde(default)]
    failures: Vec<String>,
    #[serde(default)]
    ms: f64,
    #[serde(default)]
    at: f64,
    #[serde(default)]
    worker: i64,
}

fn identify_item(item: ItemJson) -> crate::IdentifyItem {
    crate::IdentifyItem {
        detection_id: int(item.detection_id),
        image_id: int(item.image_id),
        path: item.path.into(),
        thumb_path: item.thumb_path.unwrap_or_default().into(),
        preview_path: item.preview_path.unwrap_or_default().into(),
        crop_path: item.crop_path.unwrap_or_default().into(),
        stage: item.stage.into(),
        prompt: item.prompt.unwrap_or_default().into(),
        reply: serde_json::to_string(&item.reply)
            .unwrap_or_default()
            .into(),
        trace: list(item.trace.into_iter().map(Into::into).collect()),
        number: item.number.unwrap_or_default().into(),
        number_source: item.number_source.unwrap_or_default().into(),
        number_conf: item.number_conf.unwrap_or(-1.0) as f32,
        plate: item.plate.unwrap_or_default().into(),
        make: item.make.unwrap_or_default().into(),
        model: item.model.unwrap_or_default().into(),
        team: item.team.unwrap_or_default().into(),
        colour: item.colour.unwrap_or_default().into(),
        action: list(item.action.into_iter().map(Into::into).collect()),
        entry: item.entry.unwrap_or_default().into(),
        failures: list(item.failures.into_iter().map(Into::into).collect()),
        ms: item.ms as f32,
        at: item.at as f32,
        worker: int(item.worker),
    }
}

fn apply_identify(app: &App, value: &Value) {
    let _span = crate::ui_trace::TraceSpan::new("pump-identify", app);
    let Ok(parsed) = serde_json::from_value::<IdentifyJson>(value.clone()) else {
        return;
    };
    let active: Vec<crate::IdentifyItem> = parsed.active.into_iter().map(identify_item).collect();
    let recent: Vec<crate::IdentifyItem> = parsed.recent.into_iter().map(identify_item).collect();
    let current = parsed.current.map(identify_item);
    let phase = parsed.phase.map(|phase| crate::IdentifyPhase {
        name: phase.name.into(),
        done: int(phase.done),
        total: int(phase.total),
        state: phase.state.into(),
    });
    let global = app.global::<IdentifyLive>();
    global.set_job_id(int(parsed.job_id));
    global.set_state(parsed.state.into());
    global.set_done(int(parsed.done));
    global.set_total(int(parsed.total));
    global.set_started_at(parsed.started_at as f32);
    global.set_elapsed_ms(parsed.elapsed_ms as f32);
    global.set_stage(parsed.stage.into());
    global.set_has_phase(phase.is_some());
    global.set_phase(phase.unwrap_or_default());
    global.set_model(parsed.model.unwrap_or_default().into());
    global.set_vision_off_reason(parsed.vision_off_reason.unwrap_or_default().into());
    global.set_note(parsed.note.unwrap_or_default().into());
    global.set_resume_stage(parsed.resume_stage.unwrap_or_default().into());
    global.set_workers(int(parsed.workers));
    global.set_has_current(current.is_some());
    global.set_current(current.unwrap_or_default());
    global.set_active(list(active));
    global.set_recent(list(recent));
    global.set_errors(list(parsed.errors.into_iter().map(Into::into).collect()));
}

// ---- the decision model -------------------------------------------------

#[derive(Deserialize, Default)]
struct DeciderJson {
    #[serde(default)]
    state: String,
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    message: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    device: Option<String>,
    #[serde(default)]
    capacity: i64,
    #[serde(default)]
    busy: bool,
    #[serde(default)]
    queued: i64,
    #[serde(default)]
    done: i64,
    #[serde(default)]
    errors: i64,
    #[serde(default)]
    avg_ms: Option<f64>,
    #[serde(default)]
    current: Option<CurrentJson>,
    #[serde(default)]
    recent: Vec<RecentJson>,
    #[serde(default)]
    install: Option<InstallJson>,
}

#[derive(Deserialize, Default)]
struct InstallJson {
    #[serde(default)]
    done: i64,
    #[serde(default)]
    total: i64,
}

#[derive(Deserialize, Default)]
struct CurrentJson {
    #[serde(default)]
    label: String,
    #[serde(default)]
    thumb: Option<String>,
    #[serde(default)]
    queued: bool,
    #[serde(default)]
    elapsed_ms: i64,
    #[serde(default)]
    asking: Vec<AskJson>,
}

#[derive(Deserialize, Default)]
struct AskJson {
    #[serde(default)]
    id: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    options: i64,
}

#[derive(Deserialize, Default)]
struct RecentJson {
    #[serde(default)]
    label: String,
    #[serde(default)]
    thumb: Option<String>,
    #[serde(default)]
    ms: i64,
    #[serde(default)]
    tokens: i64,
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    says: Vec<SaidJson>,
}

#[derive(Deserialize, Default)]
struct SaidJson {
    #[serde(default)]
    id: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    p: f64,
    #[serde(default)]
    bars: Vec<BarJson>,
}

#[derive(Deserialize, Default)]
struct BarJson {
    #[serde(default)]
    label: String,
    #[serde(default)]
    p: f64,
}

fn decider_said(said: SaidJson) -> crate::DeciderSaid {
    crate::DeciderSaid {
        id: said.id.into(),
        kind: said.kind.into(),
        text: said.text.into(),
        label: said.label.into(),
        p: said.p as f32,
        bars: list(
            said.bars
                .into_iter()
                .map(|bar| crate::DeciderBar {
                    label: bar.label.into(),
                    p: bar.p as f32,
                })
                .collect(),
        ),
    }
}

fn apply_decider(app: &App, value: &Value) {
    let _span = crate::ui_trace::TraceSpan::new("pump-decider", app);
    let Ok(parsed) = serde_json::from_value::<DeciderJson>(value.clone()) else {
        return;
    };
    let current = parsed.current.map(|current| crate::DeciderCurrent {
        label: current.label.into(),
        thumb: current.thumb.unwrap_or_default().into(),
        queued: current.queued,
        elapsed_ms: current.elapsed_ms as f32,
        asking: list(
            current
                .asking
                .into_iter()
                .map(|ask| crate::DeciderAsk {
                    id: ask.id.into(),
                    kind: ask.kind.into(),
                    text: ask.text.into(),
                    options: int(ask.options),
                })
                .collect(),
        ),
    });
    let recent: Vec<crate::DeciderRecent> = parsed
        .recent
        .into_iter()
        .map(|recent| crate::DeciderRecent {
            label: recent.label.into(),
            thumb: recent.thumb.unwrap_or_default().into(),
            ms: recent.ms as f32,
            tokens: int(recent.tokens),
            ok: recent.ok,
            says: list(recent.says.into_iter().map(decider_said).collect()),
        })
        .collect();
    let global = app.global::<DeciderLive>();
    global.set_state(parsed.state.into());
    global.set_enabled(parsed.enabled);
    global.set_message(parsed.message.into());
    global.set_model(parsed.model.into());
    global.set_device(parsed.device.unwrap_or_default().into());
    global.set_capacity(int(parsed.capacity));
    global.set_busy(parsed.busy);
    global.set_queued(int(parsed.queued));
    global.set_done(int(parsed.done));
    global.set_errors(int(parsed.errors));
    global.set_avg_ms(parsed.avg_ms.unwrap_or(-1.0) as f32);
    global.set_has_current(current.is_some());
    global.set_current(current.unwrap_or_default());
    global.set_recent(list(recent));
    match parsed.install {
        Some(install) => {
            global.set_installing(true);
            global.set_install_done(int(install.done));
            global.set_install_total(int(install.total));
        }
        None => global.set_installing(false),
    }
}
