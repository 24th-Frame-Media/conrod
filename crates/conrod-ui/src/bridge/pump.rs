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

use serde::Deserialize;
use serde_json::Value;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::{App, Startup, Status};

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
    readings: Option<Value>,
    status: Option<Value>,
}

impl Changes {
    fn any(&self) -> bool {
        self.startup.is_some()
            || self.scan.is_some()
            || self.readings.is_some()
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
                        readings: changed(&last.readings, &now.readings),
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

impl Pump {
    /// Signal stop and join. The window's teardown calls this before the
    /// engine goes, so no thread reads it mid-stop.
    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Pump {
    fn drop(&mut self) {
        // Signal only, never join: a drop must not join a thread that may
        // already be gone (see `Warmer`).
        self.stop.store(true, Ordering::Release);
        drop(self.worker.take());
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
    if let Some(value) = changes.readings {
        apply_readings(app, &value);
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

fn apply_scan(app: &App, value: &Value) {
    let _span = crate::ui_trace::TraceSpan::new("pump-scan", app);
    if let Ok(scan) = serde_json::from_value(value.clone()) {
        crate::scan_live::set(scan);
    }
}

fn apply_readings(app: &App, value: &Value) {
    let _span = crate::ui_trace::TraceSpan::new("pump-readings", app);
    if let Ok(readings) = serde_json::from_value(value.clone()) {
        crate::scan_live::set_readings(readings);
    }
}
