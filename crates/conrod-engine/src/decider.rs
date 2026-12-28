//! The decision model as an engine service: install state, VRAM gating, a bounded slot
//! (one request on the GPU at a time), and a live feed for the flowchart's DECIDER node.
//!
//! Everything degrades silently: when the model is off, not installed, or the GPU is too small,
//! [`Service::decide`] returns an `Err` the caller treats as "no opinion", and nothing in a
//! scan waits for it. The moment-judge that asks the questions lives elsewhere; it calls
//! [`service`]`().decide(..)` as one more transport.

use crate::lock;
use conrod_core::model_size::{self, ModelSize, SizeChoice, SizedModel};
use conrod_core::models;
use conrod_core::settings::Settings;
use conrod_core::tasks::TaskHub;
use conrod_decider::gating::{self, GIB};
use conrod_decider::vram::{self, GpuMemory};
use conrod_decider::{
    protocol, Answer, Decider, DeciderPaths, Device, LoadOptions, Question, Request, Response,
    DEFAULT_PIXELS,
};
use conrod_io::assets;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Requests on the GPU at once. One: the model fills the card, and a second request only
/// queues behind the first inside the runtime.
pub const CAPACITY: usize = 1;
/// Give the VRAM back to the detector after this long without a request.
const IDLE_UNLOAD: Duration = Duration::from_secs(45);
/// Finished requests the node remembers.
const RECENT: usize = 8;
/// The manifest assets an install fetches: the runtime and the two Conrod
/// Decider files (Best).
const INSTALL_IDS: [&str; 3] = [
    models::DECIDER_RUNTIME,
    models::DECIDER_2B,
    models::DECIDER_2B_MMPROJ,
];

/// What installing one size fetches: the runtime and that size's two files.
pub fn install_ids(size: ModelSize) -> [&'static str; 3] {
    match size {
        ModelSize::Best => INSTALL_IDS,
        ModelSize::Small => {
            let variant = SizedModel::Decider.variant(ModelSize::Small);
            [models::DECIDER_RUNTIME, variant.weights, variant.mmproj]
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// The user has it turned off.
    Off,
    NoGpu,
    NoVram,
    NotInstalled,
    Installing,
    Ready,
    Loading,
    Running,
    Error,
}

impl State {
    pub fn word(self) -> &'static str {
        match self {
            State::Off => "off",
            State::NoGpu => "no_gpu",
            State::NoVram => "no_vram",
            State::NotInstalled => "not_installed",
            State::Installing => "installing",
            State::Ready => "ready",
            State::Loading => "loading",
            State::Running => "running",
            State::Error => "error",
        }
    }
}

/// What is on disk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Installed {
    pub runtime: bool,
    /// The Conrod Decider weights (Best).
    pub weights: bool,
    /// Its vision projector.
    pub mmproj: bool,
    /// Both files of the Smaller build.
    pub small: bool,
}

impl Installed {
    pub fn probe() -> Installed {
        Installed {
            runtime: models::decider_runtime().is_some(),
            weights: models::find(models::DECIDER_2B).is_some(),
            mmproj: models::find(models::DECIDER_2B_MMPROJ).is_some(),
            small: models::size_installed(SizedModel::Decider, ModelSize::Small),
        }
    }

    /// Both files of one size are on disk.
    pub fn has(&self, size: ModelSize) -> bool {
        match size {
            ModelSize::Best => self.weights && self.mmproj,
            ModelSize::Small => self.small,
        }
    }

    /// The runtime and one whole size are there: the model is ready to load.
    fn complete(&self) -> bool {
        self.runtime && (self.has(ModelSize::Best) || self.has(ModelSize::Small))
    }
}

/// The size the decision model loads (or installs, with nothing on disk) for
/// this setting and this much free video memory. See
/// [`model_size::effective`].
pub fn size_for(installed: Installed, choice: SizeChoice, free: Option<u64>) -> ModelSize {
    model_size::effective(
        SizedModel::Decider,
        choice,
        |size| installed.has(size),
        free,
    )
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub state: State,
    pub message: String,
}

fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / GIB as f64)
}

/// Like [`gb`] but rounded up, so a requirement is never understated.
fn gb_up(bytes: u64) -> String {
    format!("{:.1} GB", (bytes as f64 / GIB as f64 * 10.0).ceil() / 10.0)
}

/// What downloading one size's two Conrod Decider files costs (the runtime
/// is shared).
fn download_bytes(size: ModelSize) -> u64 {
    let files = SizedModel::Decider.variant(size).files();
    assets::manifest()
        .iter()
        .filter(|a| files.contains(&a.id()))
        .map(|a| a.size)
        .sum()
}

/// The state a machine is in, from facts only (testable without a GPU or
/// files), with the size setting at `auto`.
pub fn plan(
    enabled: bool,
    installed: Installed,
    gpu: Option<&GpuMemory>,
    installing: bool,
) -> Plan {
    plan_sized(enabled, installed, gpu, installing, SizeChoice::Auto)
}

/// [`plan`] for a size setting: the size that would load (or install) must
/// fit the free video memory.
pub fn plan_sized(
    enabled: bool,
    installed: Installed,
    gpu: Option<&GpuMemory>,
    installing: bool,
    choice: SizeChoice,
) -> Plan {
    let make = |state, message: &str| Plan {
        state,
        message: message.to_string(),
    };
    let Some(gpu) = gpu else {
        return make(
            State::NoGpu,
            "No graphics card was found for the decision model.",
        );
    };
    let size = size_for(installed, choice, Some(gpu.free));
    let small = size == ModelSize::Small;
    if !gating::fits_size(gpu.free, small) {
        return make(
            State::NoVram,
            &format!(
                "Not enough video memory: {} free, needs {}.",
                gb(gpu.free),
                gb_up(gating::needed(small))
            ),
        );
    }
    if !enabled {
        return make(State::Off, "Turned off in Settings.");
    }
    if installing {
        return make(State::Installing, "Installing the decision model.");
    }
    if !(installed.runtime && installed.has(size)) {
        return make(State::NotInstalled, "Not installed yet.");
    }
    make(State::Ready, "Ready.")
}

#[derive(Debug, Clone)]
struct Ask {
    id: String,
    kind: &'static str,
    text: String,
    options: usize,
}

#[derive(Debug, Clone)]
struct Said {
    id: String,
    kind: &'static str,
    text: String,
    label: String,
    p: f64,
    bars: Vec<(String, f64)>,
}

#[derive(Debug, Clone)]
struct Current {
    label: String,
    thumb: Option<String>,
    asks: Vec<Ask>,
    since: Instant,
    queued: bool,
}

#[derive(Debug, Clone)]
struct Finished {
    label: String,
    thumb: Option<String>,
    said: Vec<Said>,
    ms: u64,
    tokens: u32,
    ok: bool,
}

#[derive(Default)]
struct Live {
    done: u64,
    errors: u64,
    total_ms: u64,
    current: Option<Current>,
    recent: VecDeque<Finished>,
    last_error: Option<String>,
}

struct Loaded {
    decider: Arc<Decider>,
    last_used: Instant,
    /// The size it loaded with.
    size: ModelSize,
}

struct Config {
    enabled: bool,
    /// A developer override: model and mmproj paths, already validated.
    over: Option<(PathBuf, PathBuf)>,
    /// The `model_size` setting.
    size: SizeChoice,
}

/// A counting semaphore for the slot.
struct Slot {
    free: Mutex<usize>,
    cv: Condvar,
}

impl Slot {
    fn acquire(&self) {
        let mut free = lock(&self.free);
        while *free == 0 {
            free = self.cv.wait(free).unwrap_or_else(|e| e.into_inner());
        }
        *free -= 1;
    }
    fn release(&self) {
        *lock(&self.free) += 1;
        self.cv.notify_one();
    }
}

pub struct Service {
    cfg: Mutex<Config>,
    model: Mutex<Option<Loaded>>,
    loading: AtomicBool,
    live: Mutex<Live>,
    version: AtomicU64,
    sent: AtomicU64,
    installing: Mutex<Option<(u64, u64)>>,
    active: AtomicUsize,
    queued: AtomicUsize,
    slot: Slot,
}

impl Default for Service {
    fn default() -> Self {
        Service {
            cfg: Mutex::new(Config {
                enabled: false,
                over: None,
                size: SizeChoice::Auto,
            }),
            model: Mutex::new(None),
            loading: AtomicBool::new(false),
            live: Mutex::new(Live::default()),
            version: AtomicU64::new(1),
            sent: AtomicU64::new(0),
            installing: Mutex::new(None),
            active: AtomicUsize::new(0),
            queued: AtomicUsize::new(0),
            slot: Slot {
                free: Mutex::new(CAPACITY),
                cv: Condvar::new(),
            },
        }
    }
}

/// The process-wide decision-model service.
pub fn service() -> &'static Service {
    static SERVICE: OnceLock<Service> = OnceLock::new();
    SERVICE.get_or_init(Service::default)
}

/// Whether the in-process model is wanted. A settings file with moment
/// services says so through its local card; one from before the list (none at
/// all) still follows the opt-in switch.
pub(crate) fn wants_decider(settings: &Settings) -> bool {
    let local: Vec<bool> = settings
        .moments_services
        .iter()
        .filter(|service| service.provider == "in_process")
        .map(|service| service.enabled)
        .collect();
    if local.is_empty() {
        settings.use_decider
    } else {
        local.into_iter().any(|enabled| enabled)
    }
}

fn summarize(question: &Question, answer: &Answer) -> (String, f64, Vec<(String, f64)>) {
    let top = || {
        let mut all = answer.bars();
        all.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        all.truncate(4);
        all
    };
    if let Some(noul) = answer.noul {
        return (
            if noul >= 0.5 { "yes" } else { "no" }.to_string(),
            noul.max(1.0 - noul),
            vec![("yes".into(), noul), ("no".into(), 1.0 - noul)],
        );
    }
    if let Some(choice) = &answer.choice {
        let bars = top();
        let p = bars.first().map_or(0.0, |b| b.1);
        return (choice.clone(), p, bars);
    }
    if let Some(score) = answer.score {
        let levels = match question {
            Question::Score { criteria, .. } => criteria.len().saturating_sub(1),
            _ => 0,
        };
        let bars = top();
        let p = bars.first().map_or(0.0, |b| b.1);
        return (format!("{score:.1} / {levels}"), p, bars);
    }
    ("no answer".into(), 0.0, Vec::new())
}

fn question_text(question: &Question) -> String {
    match question.instructions() {
        Some(v) if !matches!(v, Value::Null) && !protocol::describe(v).is_empty() => {
            protocol::describe(v)
        }
        _ => protocol::DEFAULT_INSTRUCTIONS.to_string(),
    }
}

impl Service {
    fn bump(&self) {
        self.version.fetch_add(1, Ordering::AcqRel);
    }

    /// Apply the settings (at start-up and after every save). Turning it off frees the GPU now.
    pub fn configure(&self, settings: &Settings) {
        let wanted = wants_decider(settings);
        let (over, warnings) = models::resolve_decider_override(settings);
        for warning in &warnings {
            eprintln!("conrod: {warning}");
        }
        let over = over.map(|o| (o.model, o.mmproj));
        let size = SizeChoice::parse(&settings.model_size);
        {
            let mut cfg = lock(&self.cfg);
            // A new size setting loads the other files on the next request.
            let changed = cfg.over != over || cfg.size != size;
            cfg.enabled = wanted;
            cfg.over = over;
            cfg.size = size;
            drop(cfg);
            if changed {
                self.unload();
            }
        }
        if !wanted {
            self.unload();
        }
        self.bump();
    }

    pub fn enabled(&self) -> bool {
        lock(&self.cfg).enabled
    }

    /// Whether a request would reach the model: turned on, installed, and the card has the
    /// room (or the model is already loaded). The moment judge uses it to choose the
    /// in-process transport.
    pub fn available(&self) -> bool {
        self.enabled() && self.plan_now().state == State::Ready
    }

    fn plan_now(&self) -> Plan {
        let (enabled, over) = {
            let cfg = lock(&self.cfg);
            (cfg.enabled, cfg.over.is_some())
        };
        let installing = lock(&self.installing).is_some();
        if lock(&self.model).is_some() {
            return Plan {
                state: State::Ready,
                message: "Ready.".into(),
            };
        }
        // A developer override bypasses the installed-file plan: the files
        // were validated when the settings were applied.
        if over {
            if !enabled {
                return Plan {
                    state: State::Off,
                    message: "Turned off in Settings.".into(),
                };
            }
            if models::decider_runtime().is_none() {
                return Plan {
                    state: State::NotInstalled,
                    message: "The decision model runtime is not installed.".into(),
                };
            }
            return Plan {
                state: State::Ready,
                message: "Ready (developer override).".into(),
            };
        }
        let gpu = vram::query();
        let choice = lock(&self.cfg).size;
        let installed = Installed::probe();
        plan_sized(enabled, installed, gpu.as_ref(), installing, choice)
    }

    /// The size in use: the loaded one, else the one that would load (or
    /// install) now.
    fn size_now(&self, installed: Installed, gpu: Option<&GpuMemory>) -> ModelSize {
        if let Some(loaded) = lock(&self.model).as_ref() {
            return loaded.size;
        }
        size_for(installed, lock(&self.cfg).size, gpu.map(|g| g.free))
    }

    /// The size the decision model uses on this PC now.
    pub fn size(&self) -> ModelSize {
        self.size_now(Installed::probe(), vram::query().as_ref())
    }

    /// Settings card + Health row: everything the UI needs, in one object.
    pub fn status(&self) -> Value {
        let plan = self.plan_now();
        let installed = Installed::probe();
        let gpu = vram::query();
        let size = self.size_now(installed, gpu.as_ref());
        let choice = lock(&self.cfg).size;
        let ids = install_ids(size);
        let manifest = assets::manifest();
        let missing_bytes: u64 = manifest
            .iter()
            .filter(|a| ids.contains(&a.id()))
            .filter(|a| !crate::setup::present(a))
            .map(|a| a.size)
            .sum();
        let state = self.display_state(&plan);
        let download = *lock(&self.installing);
        json!({
            "state": state.word(),
            "enabled": self.enabled(),
            "message": self.message(state, &plan),
            "installed": installed.complete(),
            "needs_install": !installed.complete(),
            "download_bytes": missing_bytes,
            "gpu": gpu.as_ref().map(|g| json!({"name": g.name, "total": g.total, "free": g.free})),
            "needs": gating::needed(size == ModelSize::Small),
            "size": size.word(),
            "sizeChoice": choice.word(),
            "install": download.map(|(done, total)| json!({"done": done, "total": total})),
        })
    }

    /// The Health/Setup row (`desktop.rs models()`), shaped like the others plus `optional`.
    /// `downloaded` is disk truth (weights + projector + runtime on disk), independent
    /// of whether the model is switched on or the GPU can hold it; `ready` is serving.
    pub fn model_row(&self) -> Value {
        let plan = self.plan_now();
        let state = self.display_state(&plan);
        let installed = Installed::probe();
        let downloaded = installed.complete();
        let ready = matches!(state, State::Ready | State::Loading | State::Running);
        let detail = self.message(state, &plan);
        let size = self.size_now(installed, vram::query().as_ref());
        json!({
            "id": "decider",
            "name": "Decision model",
            "file": SizedModel::Decider.variant(size).weights,
            "ready": ready,
            "downloaded": downloaded,
            "optional": true,
            "available": true,
            "detail": detail,
            "total_bytes": download_bytes(size),
            "vramBytes": gating::needed(size == ModelSize::Small),
            "size": size.word(),
        })
    }

    fn display_state(&self, plan: &Plan) -> State {
        if self.active.load(Ordering::Acquire) > 0 {
            State::Running
        } else if self.loading.load(Ordering::Acquire) {
            State::Loading
        } else if lock(&self.live).last_error.is_some() && plan.state == State::Ready {
            State::Error
        } else {
            plan.state
        }
    }

    fn message(&self, state: State, plan: &Plan) -> String {
        match state {
            State::Error => lock(&self.live)
                .last_error
                .clone()
                .unwrap_or_else(|| "The decision model failed.".into()),
            State::Running => "Answering questions.".into(),
            State::Loading => "Loading the decision model onto the GPU.".into(),
            _ => plan.message.clone(),
        }
    }

    /// Drop the model: the VRAM goes back to the detector.
    pub fn unload(&self) {
        if lock(&self.model).take().is_some() {
            models::hold_size(SizedModel::Decider, None);
            self.bump();
        }
    }

    fn files(size: ModelSize) -> Option<DeciderPaths> {
        let runtime = models::decider_runtime()?;
        let (weights, mmproj) = models::variant_files(SizedModel::Decider.variant(size))?;
        Some(DeciderPaths::new(runtime, weights, mmproj))
    }

    fn load(&self) -> Result<Arc<Decider>, String> {
        let mut model = lock(&self.model);
        if let Some(l) = model.as_mut() {
            l.last_used = Instant::now();
            return Ok(l.decider.clone());
        }
        let over = lock(&self.cfg).over.clone();
        let mut size = ModelSize::Best;
        let (paths, default_temperature) = if let Some((model, mmproj)) = over {
            let runtime =
                models::decider_runtime().ok_or("The decision model runtime is not installed.")?;
            (
                DeciderPaths::new(runtime, model, mmproj),
                // An untrained/foreign GGUF carries no calibration key; its
                // GGUF metadata is read at load, else this neutral value applies.
                1.0,
            )
        } else {
            let plan = {
                let (enabled, choice) = {
                    let cfg = lock(&self.cfg);
                    (cfg.enabled, cfg.size)
                };
                let gpu = vram::query();
                let installed = Installed::probe();
                size = size_for(installed, choice, gpu.as_ref().map(|g| g.free));
                plan_sized(enabled, installed, gpu.as_ref(), false, choice)
            };
            if plan.state != State::Ready {
                return Err(plan.message);
            }
            (
                Self::files(size).ok_or("The decision model files are missing.")?,
                // Both sizes carry the same calibration key in their GGUF.
                conrod_decider::DEFAULT_TEMPERATURE,
            )
        };
        self.loading.store(true, Ordering::Release);
        self.bump();
        let loaded = Decider::load(
            &paths,
            &LoadOptions {
                device: Device::Auto,
                max_pixels: DEFAULT_PIXELS,
                default_temperature,
                ..LoadOptions::default()
            },
        );
        self.loading.store(false, Ordering::Release);
        match loaded {
            Ok(d) => {
                let decider = Arc::new(d);
                lock(&self.live).last_error = None;
                *model = Some(Loaded {
                    decider: decider.clone(),
                    last_used: Instant::now(),
                    size,
                });
                models::hold_size(SizedModel::Decider, Some(size));
                self.bump();
                Ok(decider)
            }
            Err(e) => {
                lock(&self.live).last_error = Some(e.to_string());
                self.bump();
                Err(e.to_string())
            }
        }
    }

    /// Ask the model. `label` and `thumb` are what the DECIDER node shows for this frame.
    /// `Err` means "no opinion" (off, not installed, no VRAM, failed): the caller carries on.
    pub fn decide(
        &self,
        label: &str,
        thumb: Option<&Path>,
        request: &Request,
    ) -> Result<Response, String> {
        if !self.enabled() {
            return Err("The decision model is turned off.".into());
        }
        let asks: Vec<Ask> = request
            .questions
            .iter()
            .map(|(id, q)| Ask {
                id: id.clone(),
                kind: q.kind(),
                text: question_text(q),
                options: protocol::options(q).0.len(),
            })
            .collect();
        let thumb = thumb.map(|p| p.to_string_lossy().into_owned());
        self.queued.fetch_add(1, Ordering::AcqRel);
        lock(&self.live).current = Some(Current {
            label: label.to_string(),
            thumb: thumb.clone(),
            asks,
            since: Instant::now(),
            queued: true,
        });
        self.bump();
        self.slot.acquire();
        self.queued.fetch_sub(1, Ordering::AcqRel);
        self.active.fetch_add(1, Ordering::AcqRel);
        if let Some(c) = lock(&self.live).current.as_mut() {
            c.queued = false;
            c.since = Instant::now();
        }
        self.bump();
        let started = Instant::now();
        let result = self
            .load()
            .and_then(|d| d.decide_timed(request).map_err(|e| e.to_string()));
        self.active.fetch_sub(1, Ordering::AcqRel);
        self.slot.release();
        let ms = started.elapsed().as_millis() as u64;
        {
            let mut live = lock(&self.live);
            let asks = live.current.take().map(|c| c.asks).unwrap_or_default();
            let finished = match &result {
                Ok((response, _)) => {
                    live.done += 1;
                    live.total_ms += ms;
                    let said = request
                        .questions
                        .iter()
                        .zip(asks.iter())
                        .filter_map(|((id, q), ask)| {
                            let answer = response.answers.get(id)?;
                            let (label, p, bars) = summarize(q, answer);
                            Some(Said {
                                id: id.clone(),
                                kind: ask.kind,
                                text: ask.text.clone(),
                                label,
                                p,
                                bars,
                            })
                        })
                        .collect();
                    Finished {
                        label: label.to_string(),
                        thumb,
                        said,
                        ms,
                        tokens: response.usage.map_or(0, |u| u.input_tokens),
                        ok: true,
                    }
                }
                Err(e) => {
                    live.errors += 1;
                    live.last_error = Some(e.clone());
                    Finished {
                        label: label.to_string(),
                        thumb,
                        said: Vec::new(),
                        ms,
                        tokens: 0,
                        ok: false,
                    }
                }
            };
            live.recent.push_front(finished);
            live.recent.truncate(RECENT);
        }
        self.bump();
        result.map(|(r, _)| r)
    }

    /// A new identification run starts. The live page (frames decided, their
    /// answers and timing) belongs to one run: start it clean so a re-run never
    /// shows the previous run's frames as work this run has already done.
    pub fn begin_run(&self) {
        *lock(&self.live) = Live::default();
        self.bump();
    }

    /// Called every tick: free the GPU after a quiet spell.
    pub fn tick(&self) {
        if self.active.load(Ordering::Acquire) > 0 || self.queued.load(Ordering::Acquire) > 0 {
            return;
        }
        let idle = lock(&self.model)
            .as_ref()
            .is_some_and(|l| l.last_used.elapsed() > IDLE_UNLOAD);
        if idle {
            self.unload();
        }
    }

    /// The `decider-progress` payload: `Some` when something changed (and every tick while busy).
    pub fn snapshot(&self) -> Option<Value> {
        self.tick();
        let version = self.version.load(Ordering::Acquire);
        let busy = self.active.load(Ordering::Acquire) + self.queued.load(Ordering::Acquire) > 0;
        if !busy && self.sent.swap(version, Ordering::AcqRel) == version {
            return None;
        }
        Some(self.live_json())
    }

    pub fn live_json(&self) -> Value {
        let plan = self.plan_now();
        let state = self.display_state(&plan);
        let message = self.message(state, &plan);
        let install = (*lock(&self.installing)).map(|(d, t)| json!({"done": d, "total": t}));
        let device = lock(&self.model)
            .as_ref()
            .and_then(|l| l.decider.device.as_ref().map(|d| d.name.clone()));
        let live = lock(&self.live);
        let said = |s: &Said| {
            json!({
                "id": s.id, "kind": s.kind, "text": s.text, "label": s.label, "p": s.p,
                "bars": s.bars.iter().map(|(k, v)| json!({"label": k, "p": v})).collect::<Vec<_>>(),
            })
        };
        json!({
            "state": state.word(),
            "enabled": self.enabled(),
            "message": message,
            "model": "Conrod Decider",
            "device": device,
            "capacity": CAPACITY,
            "busy": self.active.load(Ordering::Acquire),
            "queued": self.queued.load(Ordering::Acquire),
            "done": live.done,
            "errors": live.errors,
            "avg_ms": (live.done > 0).then(|| live.total_ms / live.done),
            "current": live.current.as_ref().map(|c| json!({
                "label": c.label,
                "thumb": c.thumb,
                "queued": c.queued,
                "elapsed_ms": c.since.elapsed().as_millis() as u64,
                "asking": c.asks.iter().map(|a| json!({"id": a.id, "kind": a.kind, "text": a.text, "options": a.options})).collect::<Vec<_>>(),
            })),
            "recent": live.recent.iter().map(|f| json!({
                "label": f.label, "thumb": f.thumb, "ms": f.ms, "tokens": f.tokens, "ok": f.ok,
                "says": f.said.iter().map(&said).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "install": install,
        })
    }

    /// Download what is missing (resumable, hash-checked). Progress is in
    /// `status().install`; the task hub shows each step.
    pub fn install(&self, hub: &TaskHub, stop: &AtomicBool) -> Result<(), String> {
        let gpu = vram::query();
        let Some(gpu) = gpu else {
            let e = "No graphics card was found for the decision model.".to_string();
            crate::setup::progress_error("decider", &e);
            return Err(e);
        };
        // The size the setting asks for, or with `auto` the one this card
        // holds; a PC with neither room is told how much it needs.
        let choice = lock(&self.cfg).size;
        let Some(size) = model_size::install_choice(SizedModel::Decider, choice, Some(gpu.free))
            .filter(|size| gating::fits_size(gpu.free, *size == ModelSize::Small))
        else {
            let e = plan_sized(true, Installed::default(), Some(&gpu), false, choice).message;
            crate::setup::progress_error("decider", &e);
            return Err(e);
        };
        if lock(&self.installing).is_some() {
            let e = "The decision model is already being installed.".to_string();
            crate::setup::progress_error("decider", &e);
            return Err(e);
        }
        *lock(&self.installing) = Some((0, 1));
        self.bump();
        let result = self.install_steps(hub, stop, size);
        *lock(&self.installing) = None;
        self.bump();
        result
    }

    fn install_steps(
        &self,
        hub: &TaskHub,
        stop: &AtomicBool,
        which: ModelSize,
    ) -> Result<(), String> {
        let manifest = assets::manifest();
        let todo: Vec<&assets::Asset> = install_ids(which)
            .iter()
            .filter_map(|id| manifest.iter().find(|a| a.id() == *id))
            .filter(|a| !crate::setup::present(a))
            .collect();
        let total: u64 = todo.iter().map(|a| a.size).sum::<u64>().max(1);
        crate::setup::progress_begin("decider", total);
        let mut before = 0u64;
        for asset in todo {
            // The runtime is the vision model's too: a run already fetching it
            // is waited for, not raced.
            let _claim = crate::setup::claim(&[asset], stop)?;
            if crate::setup::present(asset) {
                before += asset.size;
                continue;
            }
            let task = hub.start(format!("Installing decision model: {}", asset.name), 100);
            let size = asset.size;
            let mut report = |done: u64, all: u64| {
                task.progress(done * 100 / all.max(1), 100);
                *lock(&self.installing) = Some((before + done.min(size), total));
                crate::setup::progress_note("decider", before + done.min(size), total);
            };
            match assets::install(asset, &asset.folder(), stop, &mut report) {
                Ok(_) => {
                    // The update check compares against this verified hash.
                    crate::updates::record_install(asset);
                    task.finish();
                }
                Err(e) => {
                    task.fail(e.clone());
                    crate::setup::progress_error("decider", &e);
                    return Err(e);
                }
            }
            before += size;
        }
        Ok(())
    }
}

/// The Settings button: install in the background; one at a time.
pub fn install_in_background(d: &Arc<crate::desktop::Desktop>) -> Result<Value, String> {
    let key = "Installing decision model".to_string();
    let flag = Arc::new(AtomicBool::new(false));
    {
        let mut ops = lock(&d.operations);
        if ops.contains_key(&key) {
            return Err("The decision model is already being installed".into());
        }
        ops.insert(key.clone(), flag.clone());
    }
    let desktop = d.clone();
    let operation = key.clone();
    std::thread::spawn(move || {
        match service().install(&desktop.hub, &flag) {
            Ok(()) => crate::setup::progress_done(),
            Err(e) => {
                if e != "stopped" {
                    desktop.hub.note(format!("Decision model: {e}"));
                } else {
                    crate::setup::progress_done();
                }
            }
        }
        lock(&desktop.operations).remove(&operation);
    });
    Ok(json!({"operation": key}))
}

/// Where the decision model is expected (for messages).
pub fn model_path() -> PathBuf {
    models::expected(models::DECIDER_2B)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(free_gib: f64) -> GpuMemory {
        GpuMemory {
            name: "Test GPU".into(),
            total: (free_gib * GIB as f64) as u64 + GIB,
            free: (free_gib * GIB as f64) as u64,
        }
    }

    fn all() -> Installed {
        Installed {
            runtime: true,
            weights: true,
            mmproj: true,
            small: false,
        }
    }

    #[test]
    fn it_is_unavailable_without_enough_video_memory_and_says_how_much() {
        let p = plan(true, all(), Some(&gpu(3.0)), false);
        assert_eq!(p.state, State::NoVram);
        assert!(p.message.contains("3.0 GB free"), "{}", p.message);
        assert!(p.message.contains("needs 4.3 GB"), "{}", p.message);
        // Even when turned off, a machine that cannot run it says so.
        assert_eq!(
            plan(false, all(), Some(&gpu(3.0)), false).state,
            State::NoVram
        );
        assert_eq!(plan(true, all(), None, false).state, State::NoGpu);
    }

    #[test]
    fn the_single_model_is_ready_not_installed_or_short_of_memory() {
        // Room, files on disk: ready.
        assert_eq!(
            plan(true, all(), Some(&gpu(8.0)), false).state,
            State::Ready
        );
        // Room, but nothing downloaded yet.
        assert_eq!(
            plan(true, Installed::default(), Some(&gpu(8.0)), false).state,
            State::NotInstalled
        );
        // Not enough video memory wins over everything on disk.
        assert_eq!(
            plan(true, all(), Some(&gpu(4.0)), false).state,
            State::NoVram
        );
        // The fit is the model's own measured requirement, nothing larger.
        assert_eq!(
            plan(true, all(), Some(&gpu(4.3)), false).state,
            State::Ready
        );
    }

    #[test]
    fn every_conrod_decider_file_is_needed() {
        let no_weights = Installed {
            weights: false,
            ..all()
        };
        assert_eq!(
            plan(true, no_weights, Some(&gpu(8.0)), false).state,
            State::NotInstalled
        );
        let no_projector = Installed {
            mmproj: false,
            ..all()
        };
        assert_eq!(
            plan(true, no_projector, Some(&gpu(8.0)), false).state,
            State::NotInstalled
        );
        let no_runtime = Installed {
            runtime: false,
            ..all()
        };
        assert_eq!(
            plan(true, no_runtime, Some(&gpu(8.0)), false).state,
            State::NotInstalled
        );
        assert_eq!(
            INSTALL_IDS,
            [
                models::DECIDER_RUNTIME,
                models::DECIDER_2B,
                models::DECIDER_2B_MMPROJ
            ]
        );
    }

    #[test]
    fn the_smaller_build_runs_where_best_does_not_fit() {
        let gib = |value: f64| Some((value * GIB as f64) as u64);
        let small = Installed {
            weights: false,
            mmproj: false,
            small: true,
            ..all()
        };
        // 3.4 GiB free holds Smaller but not Best.
        let p = plan(true, small, Some(&gpu(3.4)), false);
        assert_eq!(p.state, State::Ready);
        // An installed Best is never swapped for Smaller behind the user's back.
        let p = plan(true, all(), Some(&gpu(3.4)), false);
        assert_eq!(p.state, State::NoVram);
        assert!(p.message.contains("needs 4.3 GB"), "{}", p.message);
        // Nothing installed: Smaller is what this card would install...
        let p = plan(true, Installed::default(), Some(&gpu(3.4)), false);
        assert_eq!(p.state, State::NotInstalled);
        // ...and below that the message names Smaller's need.
        let p = plan(true, Installed::default(), Some(&gpu(2.9)), false);
        assert_eq!(p.state, State::NoVram);
        assert!(p.message.contains("needs 3.3 GB"), "{}", p.message);
        // Both installed: auto loads what fits, Best first.
        let both = Installed {
            small: true,
            ..all()
        };
        let auto = SizeChoice::Auto;
        assert_eq!(size_for(both, auto, gib(12.0)), ModelSize::Best);
        assert_eq!(size_for(both, auto, gib(3.4)), ModelSize::Small);
        let fixed = SizeChoice::Fixed(ModelSize::Small);
        assert_eq!(size_for(both, fixed, gib(12.0)), ModelSize::Small);
        let best = SizeChoice::Fixed(ModelSize::Best);
        let p = plan_sized(true, both, Some(&gpu(3.4)), false, best);
        assert_eq!(p.state, State::NoVram, "a fixed Best says so");
        // An install fetches exactly that size's files and the runtime.
        assert_eq!(
            install_ids(ModelSize::Small),
            [
                models::DECIDER_RUNTIME,
                models::DECIDER_SMALL,
                models::DECIDER_SMALL_MMPROJ
            ]
        );
        assert_eq!(install_ids(ModelSize::Best), INSTALL_IDS);
        // The gate's figures are the variant table's.
        for size in ModelSize::ALL {
            let variant = SizedModel::Decider.variant(size);
            let needed = gating::needed(size == ModelSize::Small);
            assert_eq!(variant.vram_bytes, needed, "{size:?}");
        }
    }

    #[test]
    fn the_user_can_turn_it_off_even_with_room() {
        let p = plan(false, all(), Some(&gpu(12.0)), false);
        assert_eq!(p.state, State::Off);
        assert_eq!(
            plan(true, all(), Some(&gpu(12.0)), false).state,
            State::Ready
        );
    }

    #[test]
    fn installing_and_missing_files_are_told_apart() {
        let none = Installed::default();
        assert_eq!(
            plan(true, none, Some(&gpu(8.0)), false).state,
            State::NotInstalled
        );
        assert_eq!(
            plan(true, none, Some(&gpu(8.0)), true).state,
            State::Installing
        );
    }

    #[test]
    fn a_developer_override_is_ready_without_the_catalogue_files() {
        let _guard = crate::HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("conrod-decider-over-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("models")).unwrap();
        let runtime = dir.join("tools").join(models::DECIDER_RUNTIME);
        std::fs::create_dir_all(&runtime).unwrap();
        #[cfg(windows)]
        std::fs::write(runtime.join("llama.dll"), b"x").unwrap();
        #[cfg(not(windows))]
        std::fs::write(runtime.join("libllama.so"), b"x").unwrap();
        let model = dir.join("models/custom-decider.gguf");
        let mmproj = dir.join("models/custom-mmproj.gguf");
        std::fs::write(&model, b"x").unwrap();
        std::fs::write(&mmproj, b"x").unwrap();
        let old = std::env::var_os("CONROD_HOME");
        std::env::set_var("CONROD_HOME", &dir);
        let svc = Service::default();
        svc.configure(&Settings {
            use_decider: true,
            decider_override_model: model.display().to_string(),
            decider_override_mmproj: mmproj.display().to_string(),
            ..Settings::default()
        });
        // No catalogue file is installed; the override is enough.
        assert_eq!(svc.plan_now().state, State::Ready);
        assert!(svc.cfg.lock().unwrap().over.is_some());
        // Turning the feature off still wins over the override.
        svc.configure(&Settings::default());
        assert!(!svc.enabled());
        match old {
            Some(value) => std::env::set_var("CONROD_HOME", value),
            None => std::env::remove_var("CONROD_HOME"),
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_row_says_downloaded_from_disk_even_when_switched_off() {
        // Moves CONROD_HOME: run in the serial pass, not the parallel suite
        // (the main gate pass skips this test by name).
        let _guard = crate::HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("conrod-decider-row-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("models")).unwrap();
        let runtime = dir.join("tools").join(models::DECIDER_RUNTIME);
        std::fs::create_dir_all(&runtime).unwrap();
        std::fs::write(dir.join("models").join(models::DECIDER_2B), b"x").unwrap();
        std::fs::write(dir.join("models").join(models::DECIDER_2B_MMPROJ), b"x").unwrap();
        #[cfg(windows)]
        std::fs::write(runtime.join("llama.dll"), b"x").unwrap();
        #[cfg(not(windows))]
        std::fs::write(runtime.join("libllama.so"), b"x").unwrap();
        let old = std::env::var_os("CONROD_HOME");
        std::env::set_var("CONROD_HOME", &dir);
        service().configure(&Settings::default()); // use_decider off
        let row = service().model_row();
        match old {
            Some(v) => std::env::set_var("CONROD_HOME", v),
            None => std::env::remove_var("CONROD_HOME"),
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(row["id"], "decider");
        assert_eq!(row["downloaded"], true, "the files are on disk");
        assert_eq!(row["ready"], false, "switched off is not serving");
        // The detail names the state in plain words; which one depends on the
        // machine's free VRAM, so only its presence is pinned here.
        assert!(!row["detail"].as_str().unwrap().is_empty());
    }

    #[test]
    fn a_disabled_service_never_asks_the_model_and_shows_no_activity() {
        let service = Service::default();
        let request = Request::new("x").ask("a", Question::noul("Is it?"));
        let err = service.decide("frame", None, &request).unwrap_err();
        assert!(err.contains("turned off"), "{err}");
        let live = service.live_json();
        assert_eq!(live["busy"], 0);
        assert_eq!(live["done"], 0);
        assert!(live["current"].is_null());
    }

    #[test]
    fn a_call_shows_on_the_node_even_when_the_model_cannot_answer() {
        // Turned on but not installed here (or no card): the call is refused, and the node
        // still records what was asked, under the frame's name, and pushes an update.
        let service = Service::default();
        service.configure(&Settings {
            use_decider: true,
            ..Settings::default()
        });
        let request = Request::new("x")
            .ask("m_kiss", Question::noul("Is the couple kissing?"))
            .ask("strength", Question::score("How strong?", &["low", "high"]));
        let before = service.snapshot();
        assert!(before.is_some(), "a settings change is worth one update");
        let _ = service.decide("IMG_0001.CR3", None, &request);
        let live = service.live_json();
        assert_eq!(live["recent"][0]["label"], "IMG_0001.CR3");
        assert!(live["current"].is_null(), "nothing in flight afterwards");
        assert!(service.snapshot().is_some(), "the finished call is pushed");
        assert_eq!(live["busy"], 0);
    }

    #[test]
    fn answers_are_summarised_for_the_node() {
        let q = Question::choice("Which?", [("a", None), ("b", None), ("c", None)]);
        let answer = Answer {
            choice: Some("b".into()),
            probabilities: Some(json!({"a": 0.1, "b": 0.7, "c": 0.2})),
            confidence: Some(0.5),
            ..Answer::default()
        };
        let (label, p, bars) = summarize(&q, &answer);
        assert_eq!(label, "b");
        assert!((p - 0.7).abs() < 1e-9);
        assert_eq!(bars[0].0, "b");
        let (label, p, _) = summarize(
            &Question::noul("?"),
            &Answer {
                noul: Some(0.2),
                ..Answer::default()
            },
        );
        assert_eq!(label, "no");
        assert!((p - 0.8).abs() < 1e-9);
    }

    #[test]
    fn the_slot_is_bounded() {
        let slot = Slot {
            free: Mutex::new(CAPACITY),
            cv: Condvar::new(),
        };
        slot.acquire();
        assert_eq!(*lock(&slot.free), 0);
        slot.release();
        assert_eq!(*lock(&slot.free), CAPACITY);
    }

    /// The whole path on a real GPU: `CONROD_DECIDER_RUNTIME/_MODEL/_MMPROJ` as in conrod-decider's
    /// parity test are not used here; this needs the models installed in the data folder and
    /// `use_decider` on.
    #[test]
    #[ignore = "needs the decision model installed and a GPU"]
    fn the_service_answers_and_reports_what_it_did() {
        let service = Service::default();
        let settings = Settings {
            use_decider: true,
            ..Settings::default()
        };
        service.configure(&settings);
        let image = image::RgbImage::from_pixel(256, 256, image::Rgb([200, 30, 30]));
        let file = std::env::temp_dir().join("conrod-decider-red.png");
        image.save(&file).unwrap();
        let mut request = Request::new("").ask("red", Question::noul("Is the picture mostly red?"));
        request.images.push(file.to_string_lossy().into_owned());
        let response = service.decide("test frame", None, &request).unwrap();
        assert!(response.noul("red").unwrap() > 0.5);
        let live = service.live_json();
        assert_eq!(live["done"], 1);
        assert_eq!(live["recent"][0]["says"][0]["label"], "yes");
        service.unload();
    }
}
