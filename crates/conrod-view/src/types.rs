//! The typed payloads the engine hands the window.
//!
//! `frontend/src/lib/types.ts` declared these as TypeScript shapes; here they
//! are serde structs in the engine's own snake_case, which is what
//! `desktop::dispatch` serialises. The review payload already lives in the
//! engine (it is mapped straight from SQL there), so it is re-exported rather
//! than copied: one definition serves the wire, the UI and the tests.
//!
//! Every struct tolerates missing fields: older engines omit newer columns, and
//! the tests build partial payloads. A number that can be absent is `Option`;
//! ids and counts stay integers.

use serde::{Deserialize, Serialize};

pub use conrod_engine::review_types::{
    KnownMatch, ReviewDetection, ReviewFrame, ReviewPayload,
};

/// The review screen's payload: the album's frames and detections.
pub type Review = ReviewPayload;
/// One frame, as the review grid and the inspector read it.
pub type Frame = ReviewFrame;
/// One detection on a frame.
pub type Detection = ReviewDetection;

/// One album, as `jobs` and `bootstrap` report it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Job {
    pub id: i64,
    pub label: String,
    pub root: String,
    pub status: String,
    pub total: i64,
    pub done: i64,
    /// Byte-identical copies collapsed out of the album.
    pub copies: Option<i64>,
    pub created_at: f64,
    pub scan_profile: Option<String>,
    /// The album's own overrides; JSON text, not an object.
    pub settings_json: Option<String>,
    pub burst_gap: Option<f64>,
    /// The engine's shoot-type suggestion for an `auto` album.
    pub shoot_type_suggested: Option<String>,
    pub shoot_type_confidence: Option<f64>,
    pub shoot_type_accepted: Option<String>,
    /// Frames the scan could not read.
    pub errors: Option<i64>,
    /// Up to three `name: reason` lines for the album card.
    pub error_samples: Vec<String>,
    /// The first identify stage a Continue would do real work in.
    pub identify_resume_stage: Option<String>,
    /// The identify stages this album does not run (`ocr`, `decision`,
    /// `vision`), so a screen can say there is nothing to run.
    pub identify_off: Vec<String>,
}

/// One task on the status channel.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Task {
    pub id: i64,
    pub label: String,
    pub detail: String,
    pub state: String,
    pub done: i64,
    pub total: i64,
    pub elapsed: Option<f64>,
    pub eta: Option<f64>,
    pub error: Option<String>,
    /// A task the engine flagged as belonging to a parked stage (never the
    /// scan's own pause).
    pub parked: Option<bool>,
    #[serde(rename = "stageParked")]
    pub stage_parked: Option<bool>,
}

/// The `status` command's answer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub revision: Option<i64>,
    pub tasks: Vec<Task>,
    pub log: Vec<String>,
    #[serde(rename = "activeJob")]
    pub active_job: Option<i64>,
    pub operations: Vec<String>,
    pub queue: Vec<i64>,
    pub scan: Option<ScanSummary>,
    #[serde(rename = "modelUpdates")]
    pub model_updates: Option<i64>,
}

/// The scan that just ended, as the status channel summarises it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanSummary {
    pub job: i64,
    pub errors: i64,
    pub error_samples: Vec<String>,
}

/// How many frames came from one camera or lens.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatName {
    pub name: String,
    pub count: i64,
}

/// How many frames used one bucket value: an f-stop, shutter, ISO or focal length.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatValue {
    pub value: Option<f64>,
    pub count: i64,
}

/// The most-used exposure values of an album.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MostUsed {
    pub camera: Option<String>,
    pub lens: Option<String>,
    pub f_number: Option<f64>,
    pub shutter: Option<f64>,
    pub iso: Option<f64>,
    pub focal_length: Option<f64>,
}

/// The AF pass of an album: how many subjects it measured and how they missed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AfCounts {
    pub frames: i64,
    pub missing: i64,
    pub off_subject: i64,
    pub no_subject: i64,
    pub soft: i64,
}

/// How many keepers agree with Lightroom's picks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CatalogMatch {
    pub matched: i64,
    pub compared: i64,
    pub percent: Option<f64>,
}

/// The `shoot_stats` command's payload.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShootStats {
    pub frames: Option<i64>,
    pub copies_hidden: Option<i64>,
    pub size_bytes: Option<i64>,
    /// How many frames this call had to read EXIF for.
    pub backfilled: Option<i64>,
    pub cameras: Vec<StatName>,
    pub lenses: Vec<StatName>,
    pub most_used: MostUsed,
    pub f_numbers: Vec<StatValue>,
    pub shutters: Vec<StatValue>,
    pub isos: Vec<StatValue>,
    pub focal_lengths: Vec<StatValue>,
    pub pans: Option<i64>,
    pub bursts: Option<i64>,
    pub blurred: Option<i64>,
    pub soft: Option<i64>,
    pub sharp: Option<i64>,
    pub af: Option<AfCounts>,
    pub keepers: Option<i64>,
    pub rejected: Option<i64>,
    pub catalog_match: Option<CatalogMatch>,
    pub stars: Vec<StatValue>,
    /// Epoch seconds of the album's first and last frame.
    pub taken_from: Option<f64>,
    pub taken_to: Option<f64>,
    /// The time from first to last without the long breaks.
    pub shooting_seconds: Option<f64>,
}

/// The `global_stats` command's payload: the whole library's totals and gear.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GlobalStats {
    pub albums: Option<i64>,
    pub complete_albums: Option<i64>,
    pub frames: Option<i64>,
    /// Frames in the albums whose every visible frame has complete shot data.
    pub complete_frames: Option<i64>,
    pub copies_hidden: Option<i64>,
    pub size_bytes: Option<i64>,
    pub cameras: Vec<StatName>,
    pub lenses: Vec<StatName>,
    pub most_used: MostUsed,
    pub f_numbers: Vec<StatValue>,
    pub shutters: Vec<StatValue>,
    pub isos: Vec<StatValue>,
    pub focal_lengths: Vec<StatValue>,
    pub pans: Option<i64>,
    pub bursts: Option<i64>,
    pub blurred: Option<i64>,
    pub soft: Option<i64>,
    pub sharp: Option<i64>,
    pub af: Option<AfCounts>,
    pub keepers: Option<i64>,
    pub rejected: Option<i64>,
    /// The sum of the albums' [`ShootStats::shooting_seconds`].
    pub shooting_seconds: Option<f64>,
    pub average_shoot_seconds: Option<f64>,
    pub longest_shoot_seconds: Option<f64>,
    pub timed_albums: Option<i64>,
}

/// GPU VRAM fit metadata for the local decision and vision models.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct IdentifyVram {
    pub card_bytes: i64,
    pub decision_bytes: i64,
    pub vision_bytes: i64,
    pub fits_both: bool,
    pub vision_fits: bool,
    pub decision_fits: bool,
    pub mode: String,
}

/// The `scan_status` answer for one album.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanStatus {
    pub state: String,
    pub paused: bool,
    pub progress: Option<ScanProgress>,
    pub queue_position: Option<i64>,
    pub errors: i64,
    pub error_samples: Vec<String>,
    pub resume_stage: Option<String>,
}

/// The global defaults; an album's `settings_json` overrides the same keys.
pub type Settings = std::collections::HashMap<String, serde_json::Value>;

/// One local model row in Settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelInfo {
    pub id: Option<String>,
    pub name: String,
    pub file: String,
    pub ready: bool,
    pub detail: Option<String>,
    pub optional: Option<bool>,
    pub downloaded: Option<bool>,
    pub available: Option<bool>,
    pub assets: Vec<String>,
    pub bytes: Option<i64>,
    pub total_bytes: Option<i64>,
    #[serde(rename = "vramBytes")]
    pub vram_bytes: Option<i64>,
    pub pack: Option<String>,
    pub reads: Vec<String>,
    pub published: Option<bool>,
    #[serde(rename = "isStock")]
    pub is_stock: Option<bool>,
    #[serde(rename = "progressId")]
    pub progress_id: Option<String>,
}

/// The install tracker: one download in flight, or the last one's failure.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InstallInfo {
    pub id: String,
    pub done: i64,
    pub total: i64,
    pub error: Option<String>,
}

/// One size of a built-in model.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ModelSizeOption {
    pub size: String,
    pub installed: bool,
    pub download_bytes: i64,
    pub missing_bytes: i64,
    pub vram_bytes: i64,
    pub fits: Option<bool>,
    pub progress_id: String,
}

/// One built-in model's two sizes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ModelSizeModel {
    pub id: String,
    pub active: Option<String>,
    pub recommended: Option<String>,
    pub install: Option<String>,
    pub options: Vec<ModelSizeOption>,
}

/// `models_status.sizes`: the `model_size` setting and both models.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ModelSizes {
    pub choice: String,
    pub free_bytes: Option<i64>,
    pub spotter: ModelSizeModel,
    pub decider: ModelSizeModel,
}

/// One file a model update fetches.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelUpdateFile {
    pub name: String,
    pub role: String,
    pub size: i64,
    pub sha256: String,
    pub url: String,
}

/// A newer build of the Spotter or the Decider that Conrod can install.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelUpdate {
    pub id: String,
    pub model: String,
    pub kind: String,
    pub name: String,
    pub from: String,
    pub to: String,
    pub files: Vec<ModelUpdateFile>,
    pub total_bytes: i64,
}

/// One installed model update, as the engine remembers it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelUpdated {
    pub model: String,
    pub name: String,
    pub to: String,
    pub at: f64,
}

/// The last model update check.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ModelUpdates {
    pub enabled: bool,
    pub checking: bool,
    pub checked_at: Option<f64>,
    pub error: Option<String>,
    pub updates: Vec<ModelUpdate>,
    pub waiting: i64,
    pub updated: Option<ModelUpdated>,
}

/// The `models_status` answer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ModelsStatus {
    pub rows: Vec<ModelInfo>,
    pub packs: Vec<ModelInfo>,
    pub catalogue: Vec<ModelInfo>,
    pub queue: Vec<String>,
    pub install: Option<InstallInfo>,
    pub identify_vram: Option<IdentifyVram>,
    pub updates: Option<ModelUpdates>,
    pub sizes: Option<ModelSizes>,
}

/// One developer model override slot.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelOverrideSlot {
    pub model: Option<String>,
    pub mmproj: Option<String>,
    pub name: Option<String>,
    pub overridden: bool,
    pub prompt_overridden: Option<bool>,
    pub warnings: Vec<String>,
}

/// `model_overrides`: the effective model per slot and any fallback warnings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelOverrides {
    pub vlm: ModelOverrideSlot,
    pub decider: ModelOverrideSlot,
}

/// One question the decision model is asked about a frame.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeciderAsk {
    pub id: String,
    pub kind: String,
    pub text: String,
    pub options: i64,
}

/// One probability bar under a Decider answer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeciderBar {
    pub label: String,
    #[serde(rename = "p")]
    pub probability: f64,
}

/// One answer the decision model gave.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeciderSaid {
    pub id: String,
    pub kind: String,
    pub text: String,
    pub label: String,
    pub p: f64,
    pub bars: Vec<DeciderBar>,
}

/// One finished decision, as the live feed shows it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeciderResult {
    pub label: String,
    pub thumb: Option<String>,
    pub ms: f64,
    pub tokens: i64,
    pub ok: bool,
    pub says: Vec<DeciderSaid>,
}

/// The frame the decision model holds right now.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeciderCurrent {
    pub label: String,
    pub thumb: Option<String>,
    pub queued: bool,
    pub elapsed_ms: f64,
    pub asking: Vec<DeciderAsk>,
}

/// The payload of the `decider-progress` event.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeciderLive {
    /// The album a global `decider-progress` event names, when it names one.
    pub job_id: Option<i64>,
    pub state: String,
    pub enabled: bool,
    pub message: String,
    pub model: Option<String>,
    pub device: Option<String>,
    pub capacity: i64,
    pub busy: i64,
    pub queued: i64,
    pub done: i64,
    pub errors: i64,
    pub avg_ms: Option<f64>,
    pub current: Option<DeciderCurrent>,
    pub recent: Vec<DeciderResult>,
    pub install: Option<InstallProgress>,
}

/// Bytes done and total for an install in flight.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InstallProgress {
    pub done: i64,
    pub total: i64,
}

/// The GPU the decision model runs on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GpuInfo {
    pub name: String,
    pub total: i64,
    pub free: i64,
}

/// Answer of `decider_status`: the Settings card.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeciderStatus {
    pub state: String,
    pub enabled: bool,
    pub message: String,
    pub installed: bool,
    pub needs_install: bool,
    pub download_bytes: i64,
    pub gpu: Option<GpuInfo>,
    pub needs: i64,
    pub install: Option<InstallProgress>,
}

/// `bootstrap`'s answer: everything the first paint needs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bootstrap {
    pub jobs: Vec<Job>,
    pub settings: Settings,
    pub models: Vec<ModelInfo>,
    pub status: Status,
    pub tray: Option<bool>,
    #[serde(rename = "identifyVram")]
    pub identify_vram: Option<IdentifyVram>,
    #[serde(rename = "modelUpdates")]
    pub model_updates: Option<ModelUpdates>,
    pub install_kind: Option<String>,
    pub dev: Option<bool>,
    #[serde(rename = "devUrl")]
    pub dev_url: Option<String>,
    #[serde(rename = "devServer")]
    pub dev_server: Option<bool>,
    #[serde(rename = "devHome")]
    pub dev_home: Option<String>,
}

/// A model a start-up step is about.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StartupModel {
    pub name: String,
    pub file: String,
    pub bytes: Option<i64>,
}

/// One start-up step the engine ran or is running.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StartupStep {
    pub step: String,
    pub label: String,
    pub detail: Option<String>,
    pub error: Option<String>,
    pub model: Option<StartupModel>,
}

/// Engine start-up so far: `startup-progress` and `startup_status`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StartupStatus {
    pub step: String,
    pub label: String,
    pub detail: Option<String>,
    pub error: Option<String>,
    pub model: Option<StartupModel>,
    pub done: i64,
    pub total: i64,
    pub ready: bool,
    pub completed: Vec<StartupStep>,
}

/// One stage node of the scan pipeline.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PipelineStage {
    pub id: String,
    pub label: String,
    pub model: String,
    pub device: String,
    pub workers_total: i64,
    pub workers_busy: i64,
    pub queue_len: i64,
    pub done: i64,
    pub total: i64,
    pub errors: Option<i64>,
    pub rate_per_s: f64,
    pub eta_s: Option<f64>,
    pub status: Option<String>,
    pub state: Option<String>,
    pub failed: Option<bool>,
    pub reason: Option<String>,
    pub error: Option<String>,
    pub skip_consequence: Option<String>,
    /// The stage is parked (a paused cull stage starts parked, and the engine
    /// says so explicitly via `stage_pause`).
    pub parked: Option<bool>,
}

/// One detection on a lane's frame.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LaneBox {
    pub cls: String,
    pub conf: f64,
    #[serde(rename = "box")]
    pub box_: [f64; 4],
}

/// The frame a scan lane holds right now.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LaneFrame {
    pub image_id: i64,
    /// The subject in hand, for the steps that take one at a time.
    pub detection_id: Option<i64>,
    pub file: String,
    pub thumb_url: Option<String>,
    /// The subject in hand cut out of its photo, once the file is there.
    pub crop_url: Option<String>,
    pub step: String,
    pub boxes: Vec<LaneBox>,
    pub af: Option<[f64; 4]>,
    pub af_kind: Option<String>,
    pub stars: Option<i64>,
    pub verdict: Option<String>,
    pub panning: Option<bool>,
}

/// One worker lane.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PipelineWorker {
    pub stage: String,
    pub worker_index: i64,
    pub state: String,
    pub waiting_for: Option<String>,
    pub file: Option<String>,
    pub step: Option<String>,
    pub ms_in_step: f64,
    pub lane: Option<i64>,
    pub last_report_at: Option<f64>,
    pub current: Option<LaneFrame>,
}

/// What a scan found so far. `subjects` is `cars` and `people` together.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanFound {
    pub subjects: i64,
    pub cars: i64,
    pub people: i64,
    pub soft: i64,
    pub numbers: i64,
    pub plates: i64,
    pub bursts: i64,
    pub keepers: i64,
}

/// The whole scan: how much of its time is behind it, and what is left.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanOverall {
    pub done: f64,
    pub total: f64,
    pub fraction: f64,
    pub eta_s: Option<f64>,
    /// False while a step ahead was never timed on this computer.
    pub eta_confident: bool,
}

/// The `scan-progress` event.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanProgress {
    pub job_id: i64,
    pub state: String,
    /// The photographer holds the whole run.
    pub paused: bool,
    /// Only the last pass over the album is left.
    pub finishing: bool,
    pub stage: String,
    pub stage_index: i64,
    pub stage_count: i64,
    pub done: i64,
    pub total: i64,
    pub rate_per_s: f64,
    pub eta_s: Option<f64>,
    pub found: ScanFound,
    pub pipeline: ScanPipeline,
    pub overall: ScanOverall,
    pub drive: Option<String>,
}

/// The stages and workers of a scan.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanPipeline {
    pub stages: Vec<PipelineStage>,
    pub workers: Vec<PipelineWorker>,
}

/// One subject the identify pass is reading or has read.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IdentifyItem {
    pub detection_id: i64,
    pub image_id: i64,
    pub path: String,
    pub thumb_path: Option<String>,
    pub preview_path: Option<String>,
    pub crop_path: Option<String>,
    pub stage: String,
    pub prompt: Option<String>,
    pub reply: Option<serde_json::Value>,
    pub trace: Vec<String>,
    pub number: Option<String>,
    pub number_source: Option<String>,
    pub number_conf: Option<f64>,
    pub plate: Option<String>,
    pub make: Option<String>,
    pub model: Option<String>,
    pub team: Option<String>,
    pub colour: Option<String>,
    pub worker: Option<i64>,
    pub action: Vec<String>,
    pub entry: Option<String>,
    pub failures: Vec<String>,
    pub ms: Option<f64>,
    pub at: Option<f64>,
}

/// The work after the cars, as the identify snapshot reports it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IdentifyPhase {
    pub name: String,
    pub done: i64,
    pub total: i64,
    pub state: String,
}

/// Per-stage progress sample for the denoised ETA.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EtaSample {
    pub now: f64,
    pub done: f64,
    pub total: f64,
    pub stage: String,
}

/// The payload of the `identify-progress` event.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IdentifyLive {
    pub job_id: i64,
    pub state: String,
    pub done: i64,
    pub total: i64,
    pub started_at: Option<f64>,
    pub elapsed_ms: Option<f64>,
    pub stage: String,
    pub phase: Option<IdentifyPhase>,
    pub model: Option<String>,
    pub vision_off_reason: Option<String>,
    /// The stage keys this run works without (`ocr`, `decision`, `vision`).
    pub off_stages: Vec<String>,
    pub note: Option<String>,
    pub resume_stage: Option<String>,
    #[serde(rename = "phaseSeen")]
    pub phase_seen: Option<i64>,
    #[serde(rename = "phaseDone")]
    pub phase_done: Option<i64>,
    #[serde(rename = "etaHistory")]
    pub eta_history: Vec<EtaSample>,
    #[serde(rename = "etaStage")]
    pub eta_stage: Option<String>,
    #[serde(rename = "etaTotal")]
    pub eta_total: Option<f64>,
    pub workers: Option<i64>,
    pub decider: Option<DeciderLive>,
    pub current: Option<IdentifyItem>,
    pub active: Vec<IdentifyItem>,
    pub recent: Vec<IdentifyItem>,
    pub errors: Vec<String>,
}

/// One detection the identify pass has read.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IdentifiedRow {
    pub id: i64,
    pub image_id: i64,
    pub cls: String,
    pub region_type: Option<String>,
    pub crop_path: Option<String>,
    pub number: Option<String>,
    pub plate: Option<String>,
    pub number_conf: Option<f64>,
    pub plate_conf: Option<f64>,
    pub attributes: Option<String>,
    pub quality: Option<f64>,
    pub reviewed: i64,
    pub rejected: i64,
    pub frame_path: String,
    pub frame_thumb: Option<String>,
}

/// The identifications list's typed answer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Identified {
    pub rows: Vec<IdentifiedRow>,
    pub total: i64,
    pub unreviewed: i64,
    pub shown: i64,
}

/// What `regroup` and an `update_job_settings` patch return.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RegroupCounts {
    pub bursts: i64,
    pub moments: i64,
    pub keepers: i64,
}

/// One pool's worker count and its cap.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkerLimit {
    pub current: i64,
    pub min: i64,
    pub max: i64,
    pub default: i64,
    pub live: bool,
    pub hint: Option<String>,
}

/// The `worker_limits` command.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkerLimits {
    pub cores: i64,
    pub cull: WorkerLimit,
    pub detect: WorkerLimit,
    pub preview: WorkerLimit,
    pub identify: WorkerLimit,
    /// The photos judged and the subjects named at a time.
    pub decision: WorkerLimit,
    pub naming: WorkerLimit,
    pub note: String,
}

/// A model an Ollama host offers.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OllamaModel {
    pub name: String,
    pub size: i64,
    pub vision: bool,
    pub parameter_size: Option<String>,
    pub modified_at: Option<String>,
}

/// The `ollama_models` answer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OllamaModelsResponse {
    pub ok: bool,
    pub host: String,
    pub online: bool,
    pub models: Vec<OllamaModel>,
    pub error: Option<String>,
}

/// One model a provider key can call.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderModel {
    pub id: String,
    pub name: String,
}

/// `provider_models`: the models a provider key can call.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderModelsResponse {
    pub models: Vec<ProviderModel>,
    pub error: Option<String>,
}

/// A decision-capable, photo-capable model a service offers.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DecisionModel {
    pub id: String,
    pub name: String,
    pub image: Option<bool>,
    pub unverified: bool,
}

/// `decision_models`' answer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DecisionModelsResponse {
    pub models: Vec<DecisionModel>,
    #[serde(rename = "freeText")]
    pub free_text: bool,
    pub note: Option<String>,
    pub error: Option<String>,
}

/// `openrouter_check`: who a key belongs to, without a model call.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenRouterCheck {
    pub ok: bool,
    pub label: Option<String>,
    pub limit: Option<f64>,
    pub usage: Option<f64>,
    pub error: Option<String>,
}

/// `openCodeCheck`: the model list a key can call, without a model call.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenCodeCheck {
    pub ok: bool,
    pub label: Option<String>,
    pub error: Option<String>,
}

/// One configured vision service.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VlmService {
    pub id: String,
    pub provider: String,
    pub model: String,
    pub host: Option<String>,
    pub api_key: Option<String>,
    pub key_kind: Option<String>,
    pub enabled: bool,
}

/// `lightroom_export`: the package the bridge plugin will pick up.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LightroomExport {
    pub package: String,
    pub photos: i64,
    pub path: String,
}

/// `lightroom_import`: matched, unmatched and missing frames.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LightroomImport {
    pub matched: i64,
    pub unmatched: i64,
    pub missing: i64,
    pub percent: Option<f64>,
}

/// One package waiting in the Lightroom bridge.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LightroomPackage {
    pub name: String,
    pub album: Option<String>,
    pub photos: Option<i64>,
    pub age_s: Option<f64>,
}

/// `lightroom_plugin_status`: the Conrod Bridge plug-in on disk.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LightroomPluginStatus {
    pub installed: bool,
    pub version: Option<String>,
    pub bundled: bool,
    pub bundled_version: String,
    pub needs_update: bool,
    pub modules: String,
    pub path: String,
    pub running: bool,
    pub enabled: bool,
    /// The engine's own error line (the plug-in card shows it verbatim).
    pub error: Option<String>,
}

/// `install_lightroom_plugin` / `remove_lightroom_plugin`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LightroomPluginAction {
    pub installed: bool,
    pub updated: Option<bool>,
    pub version: Option<String>,
    pub removed: Option<bool>,
    pub path: String,
    pub running: Option<bool>,
}

/// A known car, as the attributes editor shows it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KnownVehicle {
    pub plate: String,
    pub old_plate: Option<String>,
    pub make: Option<String>,
    pub model: Option<String>,
    pub colour: Option<String>,
    pub team: Option<String>,
    pub race_number: Option<String>,
    pub driver: Option<String>,
    pub country: Option<String>,
}

/// A detection's parsed attributes: a free-form JSON object.
pub type Attributes = serde_json::Map<String, serde_json::Value>;

/// The editable subject attributes, in the inspector's order: the fields of
/// the detections drawer's grid and the columns of the known-vehicle table
/// (`ATTRIBUTE_KEYS` in `frontend/src/lib/types.ts:419`). One list for every
/// screen that edits them.
pub const ATTRIBUTE_KEYS: [&str; 10] = [
    "plate",
    "race_number",
    "make",
    "model",
    "colour",
    "team",
    "driver",
    "country",
    "plate_state",
    "body_type",
];
