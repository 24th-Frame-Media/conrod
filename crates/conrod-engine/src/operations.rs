//! The slower identification lanes. Work is visible and cancellable.
use crate::analyze::{self, Context, Readers};
use crate::desktop::{rows, Desktop, Result};
use crate::err;
use crate::identify_live::{self, IdentifyLive};
use crate::lock;
use crate::ocr_gate::{CloseOnDrop, DoneOnDrop, OcrGate};
use crate::setup;
use conrod_core::{
    analysis::VehicleAnalysis,
    models,
    profile::ShootPreset,
    progress::{IDENTIFY_DECISION, IDENTIFY_OCR, IDENTIFY_VISION},
    registry::{self, KnownVehicle},
    settings::{Settings, VisionOff},
};
use conrod_io::{settings::Settings as IoSettings, vlm};
use conrod_vision::{
    colour,
    detect::{self, Device},
    imageops::Rgb,
    ocr, plates, similarity, vehicle,
};
use rusqlite::params;
use serde_json::{json, Map, Value};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

// Keepers and embedding share this rule. A manual
// rating can rescue an automatic cull, but never a deliberate reject.
pub(crate) const ML_ELIGIBLE: &str = "COALESCE(i.rejected,0)=0 AND COALESCE(d.rejected,0)=0 AND COALESCE(d.bystander,0)=0 AND (COALESCE(d.cull_reason,'')='' OR d.stars IS NOT NULL OR i.stars IS NOT NULL)";

pub(crate) fn ml_eligible(d: &Desktop, id: i64) -> Result<bool> {
    lock(&d.reader).query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM detections d JOIN images i ON i.id=d.image_id WHERE d.id=? AND {ML_ELIGIBLE})"),
        [id], |r| r.get(0),
    ).map_err(err)
}

/// The eligibility rule the identify lane's pending query appends, by scope.
/// "keepers" is the *effective* keeper the UI shows (`keepersOf`): a frame the
/// photographer picked by hand (`images.picked`) identifies its own subjects
/// and suppresses the engine's suggestion for its burst; with no hand pick in
/// the burst, the suggestion (`burst_pick` on the detection or its frame) is
/// the keeper. A hand pick on a frame with no burst is still a keeper, and a
/// hand star alone is not. "everything" is every unreviewed, non-bystander
/// subject, culled or not, so a cull measured by an earlier scan cannot hide
/// one. The base filters (`job_id`, `region_type`, `reviewed`, `copy_of`) are
/// in the query itself.
const KEEPER_PICK: &str = "(COALESCE(i.picked,0)=1 \
     OR (NOT EXISTS (SELECT 1 FROM images p WHERE p.job_id=i.job_id \
     AND p.burst_key=i.burst_key AND COALESCE(p.copy_of,0)=0 AND COALESCE(p.picked,0)=1) \
     AND (COALESCE(d.burst_pick,0)=1 OR COALESCE(i.burst_pick,0)=1)))";
pub(crate) const EVERYTHING_ELIGIBLE: &str = "COALESCE(d.bystander,0)=0";

pub(crate) fn identify_eligibility(scope: &str) -> &'static str {
    if conrod_core::settings::identify_scope_word(scope)
        == conrod_core::settings::IDENTIFY_EVERYTHING
    {
        EVERYTHING_ELIGIBLE
    } else {
        static KEEPERS: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        KEEPERS.get_or_init(|| format!("{ML_ELIGIBLE} AND {KEEPER_PICK}"))
    }
}

/// The rows an identify run reads, in frame order: the scope's subjects, never
/// one the photographer settled by hand (`reviewed`), and -- for an incremental
/// run -- never one already read (`read_at`).
///
/// Both halves are needed. A hand edit writes `read_at` and `reviewed=1`, so it
/// is neither offered again nor counted as unread; a row a hand edit of an
/// older build touched may carry `reviewed=1` without `read_at`, and the
/// `reviewed` filter keeps it out all the same. `reviewed` is nullable on
/// libraries the legacy app wrote, hence the `COALESCE`.
pub(crate) fn pending_detections(region: &str, eligibility: &str, only_new: bool) -> String {
    let fresh = if only_new {
        " AND d.read_at IS NULL"
    } else {
        ""
    };
    format!(
        "SELECT d.*,i.path,i.thumb_path,i.preview_path,i.burst_key,i.rejected AS frame_rejected FROM detections d JOIN images i ON i.id=d.image_id WHERE i.job_id=? AND COALESCE(d.region_type,'vehicle')='{region}' AND COALESCE(d.reviewed,0)=0 AND COALESCE(i.copy_of,0)=0 AND {eligibility}{fresh} ORDER BY i.id,d.id"
    )
}

/// Everything includes existing rejects. A new mark on either the photo or
/// the subject wins, even when the other was already rejected at selection.
fn still_wanted(db: &rusqlite::Connection, row: &Value, everything: bool) -> Result<bool> {
    let id = row["id"].as_i64().ok_or("Invalid detection")?;
    let rule = if everything {
        "COALESCE(d.bystander,0)=0 AND (COALESCE(d.rejected,0)=0 OR ?2) AND (COALESCE(i.rejected,0)=0 OR ?3)"
    } else {
        ML_ELIGIBLE
    };
    let mut stmt = db.prepare_cached(&format!("SELECT EXISTS(SELECT 1 FROM detections d JOIN images i ON i.id=d.image_id WHERE d.id=?1 AND COALESCE(d.reviewed,0)=0 AND {rule})")).map_err(err)?;
    if everything {
        stmt.query_row(
            params![id, row["rejected"].as_i64(), row["frame_rejected"].as_i64()],
            |r| r.get(0),
        )
    } else {
        stmt.query_row([id], |r| r.get(0))
    }
    .map_err(err)
}

/// How many subjects the pending query's universe holds with `extra` added:
/// what an incremental run has already done at a stage, counted the same way
/// the run itself counts what is left.
fn detections_count(
    d: &Desktop,
    job: i64,
    region: &str,
    eligibility: &str,
    extra: &str,
) -> Result<u64> {
    let count: i64 = lock(&d.reader)
        .query_row(
            &format!(
                "SELECT count(*) FROM detections d JOIN images i ON i.id=d.image_id WHERE i.job_id=? AND COALESCE(d.region_type,'vehicle')='{region}' AND COALESCE(d.reviewed,0)=0 AND COALESCE(i.copy_of,0)=0 AND {eligibility}{extra}"
            ),
            [job],
            |r| r.get(0),
        )
        .map_err(err)?;
    Ok(count.max(0) as u64)
}

/// The scope one identify run uses: the command's own argument when it has
/// one, otherwise the album's stored setting (keepers by default).
pub(crate) fn run_scope(album_scope: &str, arg: Option<&str>) -> &'static str {
    conrod_core::settings::identify_scope_word(arg.unwrap_or(album_scope))
}
pub(crate) fn settings(d: &Desktop, job: i64) -> Result<Settings> {
    // The lanes the album (or its preset) leaves off are off for every reader.
    let mut s = merged(d, job)?.0.resolved();
    // The entry list the photographer imported is the album's list unless the
    // album names its own: identify checks every number against it.
    if s.entry_list.trim().is_empty() {
        // The import writes the library's settings; an album keeps its own
        // copy of `extra`, which may predate the import. An empty album value
        // must not hide the path the photographer set globally.
        let global = lock(&d.settings);
        if !global.entry_list.trim().is_empty() {
            s.entry_list = global.entry_list.clone();
        } else if let Some(path) = crate::catalog::imported_list(&d.root, &s)
            .or_else(|| crate::catalog::imported_list(&d.root, &global))
        {
            s.entry_list = path.to_string_lossy().into_owned();
        }
    }
    Ok(s)
}

/// The album's settings laid over the current global ones, before the lane
/// switches are folded in, and the album's own vision choice (`None`: it
/// follows the global switch).
fn merged(d: &Desktop, job: i64) -> Result<(Settings, Option<bool>)> {
    crate::library::require_job(d, job)?; // "No such album", not a bare "Query returned no rows"
    let raw: Option<String> = lock(&d.reader)
        .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
            r.get(0)
        })
        .map_err(err)?;
    let current = lock(&d.settings).clone();
    Ok(merge_album(&current, raw.as_deref()))
}

/// An album's stored settings text laid over the global ones: [`merged`]
/// without the database, so a snapshot that already holds the text reads the
/// same answer the run will.
pub(crate) fn merge_album(current: &Settings, raw: Option<&str>) -> (Settings, Option<bool>) {
    let mut choice = None;
    let mut s = raw
        .and_then(|s| serde_json::from_str::<Map<String, Value>>(s).ok())
        .map(|mut map| {
            // An album stored before per-album gaps keeps grouping at the old
            // effective default, not at its stored 4.0 sentinel.
            conrod_core::settings::migrate_burst_gap(&mut map);
            // An album stored before vision had a per-album switch holds only a
            // stale copy of the global one: it follows the global.
            conrod_core::settings::follow_global_vlm(&mut map);
            // An album from before moment services holds the retired transport
            // fields; synthesise the list once so the rest of the read is the
            // same shape as a new album's.
            conrod_core::settings::migrate_moments_services(&mut map);
            choice = conrod_core::settings::album_vlm_choice(&map);
            current.clone().apply(&map)
        })
        .unwrap_or(current.clone());
    // Credentials and host availability are current; analysis choices belong to the job.
    s.vlm_api_key = current.vlm_api_key.clone();
    s.vlm_host = current.vlm_host.clone();
    s.vlm_extra_hosts = current.vlm_extra_hosts.clone();
    s.vlm_services = current.vlm_services.clone();
    s.vlm_strategy = current.vlm_strategy.clone();
    // Moment services, their keys and their strategy are current too: an
    // album's copy is only ever stale. Its threshold stays its own.
    s.moments_services = current.moments_services.clone();
    s.moments_strategy = current.moments_strategy.clone();
    s.moments_vlm_fallback = current.moments_vlm_fallback;
    s.moments_services_scale = current.moments_services_scale;
    (s, choice)
}

/// Which identify stages an album runs, as its settings stand (readers,
/// lanes and the vision reasons folded in). Continue and the album card read
/// it, so neither offers a stage the album has switched off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StagesOn {
    pub ocr: bool,
    pub decision: bool,
    pub vision: bool,
}

impl StagesOn {
    /// The stage keys that do not run, in default order.
    pub(crate) fn off(self) -> Vec<&'static str> {
        [
            (IDENTIFY_OCR, self.ocr),
            (IDENTIFY_DECISION, self.decision),
            (IDENTIFY_VISION, self.vision),
        ]
        .into_iter()
        .filter_map(|(stage, on)| (!on).then_some(stage))
        .collect()
    }
}

/// Whether a one-shot scan should run the identification lane (`identify:ocr`,
/// `identify:decision`, `identify:vision`) at its end: gated first by the
/// preset's declarative [`conrod_core::workflow::WorkflowSpec`], so workflows
/// like Dealership stock never enter identify stages.
pub(crate) fn scan_identifies(cfg: &Settings) -> bool {
    let preset = ShootPreset::parse(&cfg.scan_profile);
    let workflow = preset.workflow(cfg);
    if !workflow.runs_identify() {
        return false;
    }
    let lanes = cfg.lanes();
    let decision = workflow.has_stage(conrod_core::workflow::StageId::IdentifyDecision)
        && lanes.moments_detect;
    conrod_core::settings::workflow_mode_word(cfg.workflow())
        != conrod_core::settings::WORKFLOW_CULL
        && (lanes.identifies() || decision)
        && (cfg.read_plates || cfg.read_numbers || decision)
        && cfg.identify_any_stage()
}

/// [`StagesOn`] from an album's stored settings text and the global settings.
pub(crate) fn stages_on(current: &Settings, raw: Option<&str>) -> StagesOn {
    let (merged, choice) = merge_album(current, raw);
    let workflow = ShootPreset::parse(&merged.scan_profile).workflow(&merged);
    if !workflow.runs_identify() {
        return StagesOn {
            ocr: false,
            decision: false,
            vision: false,
        };
    }
    let vision = merged.vision_off(choice).is_none();
    let resolved = merged.resolved();
    StagesOn {
        ocr: resolved.identify_ocr
            && workflow.has_stage(conrod_core::workflow::StageId::IdentifyOcr),
        decision: resolved.identify_decision
            && workflow.has_stage(conrod_core::workflow::StageId::IdentifyDecision),
        vision: vision && workflow.has_stage(conrod_core::workflow::StageId::IdentifyVision),
    }
}

/// Why each stage of [`StagesOn::off`] does not run: `lanes` when the shoot type
/// has no use for it, `album` or `settings` for the switch that is off, and
/// `no_service` when there is no model to ask.
pub(crate) fn stages_why(current: &Settings, raw: Option<&str>) -> Map<String, Value> {
    let (merged, choice) = merge_album(current, raw);
    let workflow = ShootPreset::parse(&merged.scan_profile).workflow(&merged);
    if !workflow.runs_identify() {
        return [
            (IDENTIFY_OCR.to_string(), json!("lanes")),
            (IDENTIFY_DECISION.to_string(), json!("lanes")),
            (IDENTIFY_VISION.to_string(), json!("lanes")),
        ]
        .into_iter()
        .collect();
    }
    let vision = merged.vision_off(choice).map(VisionOff::word);
    let resolved = merged.clone().resolved();
    let why = |runs: bool, album: bool, library: bool| {
        (!runs).then_some(match (album, library) {
            (true, _) => "lanes",
            (false, true) => "album",
            (false, false) => "settings",
        })
    };
    [
        (
            IDENTIFY_OCR,
            why(
                resolved.identify_ocr
                    && workflow.has_stage(conrod_core::workflow::StageId::IdentifyOcr),
                merged.identify_ocr,
                current.identify_ocr,
            ),
        ),
        (
            IDENTIFY_DECISION,
            why(
                resolved.identify_decision
                    && workflow.has_stage(conrod_core::workflow::StageId::IdentifyDecision),
                merged.identify_decision,
                current.identify_decision,
            ),
        ),
        (
            IDENTIFY_VISION,
            if workflow.has_stage(conrod_core::workflow::StageId::IdentifyVision) {
                vision
            } else {
                Some("lanes")
            },
        ),
    ]
    .into_iter()
    .filter_map(|(stage, why)| Some((stage.to_string(), json!(why?))))
    .collect()
}

/// Why this album's identify run does not ask the vision model, or `None`
/// when it does.
pub(crate) fn vision_off(d: &Desktop, job: i64) -> Result<Option<VisionOff>> {
    let (settings, choice) = merged(d, job)?;
    Ok(settings.vision_off(choice))
}

pub(crate) fn launch(
    d: &Arc<Desktop>,
    job: i64,
    kind: &str,
    work: impl FnOnce(&Desktop, &Arc<AtomicBool>, &conrod_core::tasks::Task) -> Result<()>
        + Send
        + 'static,
) -> Result<Value> {
    let key = format!("{kind}:{job}");
    let flag = Arc::new(AtomicBool::new(false));
    {
        let mut ops = lock(&d.operations);
        if ops.keys().any(|k| k.ends_with(&format!(":{job}"))) {
            return Err("This album already has a background operation".into());
        }
        ops.insert(key.clone(), flag.clone());
    }
    let task = d.hub.start(format!("{kind} · album {job}"), 0);
    let id = task.id();
    let desktop = d.clone();
    let operation = key.clone();
    std::thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            work(&desktop, &flag, &task)
        }));
        if flag.load(Ordering::Relaxed) {
            // The user stopped it. Whatever the worker was in the middle of is
            // not an error, and the status area should not light up red.
            task.cancel();
        } else {
            match result {
                Ok(Ok(())) => task.finish(),
                Ok(Err(e)) => task.fail(e),
                Err(_) => task.fail("Worker stopped unexpectedly; this operation can be retried"),
            }
        }
        lock(&desktop.operations).remove(&operation);
    });
    Ok(json!({"operation":key,"task":id}))
}
pub(crate) fn wait_for_cull(
    d: &Desktop,
    stop: &AtomicBool,
    task: &conrod_core::tasks::Task,
) -> bool {
    // Wait only for the cull lane (Stage A) — not for the post-scan wrapper
    // (`self.finishing`) that invokes `identify` itself.
    while d.cull_running() {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        task.detail("Waiting for the cull lane");
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    task.detail("");
    !stop.load(Ordering::Relaxed)
}
/// A model the identify run cannot go without, named where to put it if absent.
fn required(name: &str) -> Result<PathBuf> {
    models::find(name).ok_or_else(|| {
        format!(
            "Missing model {name}. Install it into {}",
            models::expected(name)
                .parent()
                .unwrap_or(Path::new(""))
                .display()
        )
    })
}

/// How many frames are identified at once. Each worker owns its plate models and
/// embedder; the OCR engine is shared. The sessions run on the CPU, so this is
/// about a fifth of the cores; the album's `analysis_workers` setting moves it
/// within Ollama's own parallelism.
fn identify_workers(settings: &Settings) -> usize {
    settings.identify_worker_count() as usize
}

/// Which identify stages this run actually works in. Every switch is applied
/// once, here: the album's stage toggles (already folded with its readers and
/// lanes by `Settings::resolved`), the reason Vision may be off, a per-stage
/// rerun, and the photographer's pause or skip. The worker loops then read
/// these flags instead of repeating the conditions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StagePlan {
    ocr: bool,
    decision: bool,
    vision: bool,
}

impl StagePlan {
    fn any(self) -> bool {
        self.ocr || self.decision || self.vision
    }

    fn for_stage(self, stage: &str) -> bool {
        match stage {
            IDENTIFY_OCR => self.ocr,
            IDENTIFY_DECISION => self.decision,
            IDENTIFY_VISION => self.vision,
            _ => false,
        }
    }

    /// The stage keys that are off, in default order, for the live feed.
    fn off_stages(self) -> Vec<&'static str> {
        [
            (IDENTIFY_OCR, self.ocr),
            (IDENTIFY_DECISION, self.decision),
            (IDENTIFY_VISION, self.vision),
        ]
        .into_iter()
        .filter_map(|(stage, on)| (!on).then_some(stage))
        .collect()
    }
}

fn stage_plan(
    settings: &Settings,
    vision_off: Option<VisionOff>,
    only_stage: Option<&'static str>,
    control: &crate::stage_control::StageControl,
) -> StagePlan {
    let workflow = ShootPreset::parse(&settings.scan_profile).workflow(settings);
    let only = |stage: &str| only_stage.is_none_or(|wanted| wanted == stage);
    StagePlan {
        ocr: workflow.has_stage(conrod_core::workflow::StageId::IdentifyOcr)
            && settings.identify_ocr
            && only(IDENTIFY_OCR)
            && !control.is_skipped(IDENTIFY_OCR),
        // Decision is a run-level stage: a per-stage rerun never folds it in.
        decision: workflow.has_stage(conrod_core::workflow::StageId::IdentifyDecision)
            && settings.identify_decision
            && only_stage.is_none()
            && !control.is_skipped(IDENTIFY_DECISION),
        vision: workflow.has_stage(conrod_core::workflow::StageId::IdentifyVision)
            && vision_off.is_none()
            && only(IDENTIFY_VISION)
            && !control.is_skipped(IDENTIFY_VISION),
    }
}

/// The Vision stage's model line: the service that will actually answer.
fn vision_models(settings: &Settings) -> (String, &'static str) {
    match settings.enabled_vlm_service() {
        Some(service) if service.provider.eq_ignore_ascii_case("builtin") => {
            let preset = ShootPreset::parse(&settings.scan_profile);
            let pack = conrod_core::packs::choose(settings, preset).pack;
            (pack.name.into(), "GPU")
        }
        Some(service) if service.provider.eq_ignore_ascii_case("ollama") => (
            format!("{} via {}", service.model, service.provider),
            "ollama",
        ),
        Some(service) => (
            format!("{} via {}", service.model, service.provider),
            "cloud",
        ),
        None => ("no vision service".into(), "CPU"),
    }
}

/// The OCR stage's model line: no vision service is loaded here.
fn ocr_models(settings: &Settings) -> (String, &'static str) {
    let mut parts: Vec<String> = Vec::new();
    if settings.read_plates {
        parts.push(format!("plate {}", models::PLATE_DETECTOR));
    }
    if settings.read_numbers || settings.read_text {
        parts.push("PP-OCRv4".into());
    }
    (parts.join(" + "), "CPU")
}

/// The Decision stage's model line: whichever service will answer.
fn decision_models(settings: &Settings) -> (String, &'static str) {
    if settings.use_decider {
        ("Conrod Decider".into(), "GPU")
    } else if let Some(service) = settings
        .moments_services
        .iter()
        .find(|service| service.enabled)
    {
        (
            format!("{} via {}", service.model, service.provider),
            "cloud",
        )
    } else {
        ("no decision service".into(), "CPU")
    }
}

/// Name what each identify stage runs on. The scan says it before the first
/// photo: the page shows it, and the time left is remembered per model.
pub(crate) fn describe_stages(progress: &crate::progress::Progress, settings: &Settings) {
    let workflow = ShootPreset::parse(&settings.scan_profile).workflow(settings);
    if workflow.runs_identify() {
        for (stage, (model, device)) in [
            (IDENTIFY_OCR, ocr_models(settings)),
            (IDENTIFY_DECISION, decision_models(settings)),
            (IDENTIFY_VISION, vision_models(settings)),
        ] {
            progress.describe(stage, model, device);
        }
    }
    if workflow.runs_shot_tagger() {
        progress.describe(
            conrod_core::progress::TAG_ANGLES,
            models::DEALER_TAGGER_MODEL,
            "Auto",
        );
    }
    if workflow.runs_frame_plates() {
        progress.describe(
            conrod_core::progress::READ_PLATES,
            format!("{} + {}", models::PLATE_DETECTOR, models::PLATE_READER),
            "CPU",
        );
    }
}

/// The settings and prompt guidance the vision stage uses. An accepted type
/// governs the vision reads still to come, whether the album started as `auto`
/// or with a hand-set type: the suggestion itself is never applied, only the
/// photographer's explicit accept. Without an accept, a typed album keeps its
/// own settings and an `auto` album keeps the neutral mix policy, because
/// nothing was applied silently.
pub(crate) fn resolved_vision_settings(
    d: &Desktop,
    job: i64,
    settings: &Settings,
) -> (Settings, Option<&'static str>) {
    let accepted: Option<String> = lock(&d.db)
        .query_row(
            "SELECT shoot_type_accepted FROM jobs WHERE id=?",
            [job],
            |row| row.get(0),
        )
        .ok()
        .flatten();
    let Some(preset) = accepted
        .as_deref()
        .and_then(|name| ShootPreset::ALL.iter().copied().find(|p| p.name() == name))
    else {
        return (settings.clone(), None);
    };
    let mut resolved = settings.clone();
    resolved.scan_profile = preset.name().into();
    (resolved.resolved(), Some(preset.prompt_context()))
}

/// Which calibration the vehicle head should use for an album's shoot type.
/// A motorsport meet reads like a paddock, a race like a pack of cars at speed,
/// everything else like a road car. Both meet presets (`motorsport-meet` and
/// `motorsport-bike-meet`) are meets: the bike meet used to fall through to
/// the motorsport calibration because the check named only the car meet.
pub(crate) fn classifier_domain(profile: &str) -> &'static str {
    let profile = profile.trim().to_ascii_lowercase();
    if profile.ends_with("-meet") {
        "meet"
    } else if profile.starts_with("motorsport") {
        "motorsport"
    } else {
        "road"
    }
}

/// A motorsport shoot type (any `motorsport…` preset, meets included): the
/// albums the fine-tuned race pair was trained for, and so the legacy
/// fallback behind the unified pair.
fn is_motorsport_profile(profile: &str) -> bool {
    profile
        .trim()
        .to_ascii_lowercase()
        .starts_with("motorsport")
}

/// Which local vehicle classifier pair is on disk. The unified v3.1.0 pair
/// ([`models::VEHICLE_UNIFIED_TOWER`]) serves every vehicle shoot type; the
/// race and road pairs are the legacy fallbacks when it is absent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClassifierKind {
    Unified,
    Race,
    Road,
}

impl ClassifierKind {
    /// The name a failure report uses, so a broken pair is blamed by name.
    fn label(self) -> &'static str {
        match self {
            ClassifierKind::Unified => "unified v3.1.0",
            ClassifierKind::Race => "motorsport",
            ClassifierKind::Road => "road",
        }
    }

    /// Whether this pair's answer may displace a vision-model make/model.
    /// Only the unified classifier, trained to beat the vision reader on
    /// family and make, earns that; the legacy heads only fill blanks.
    pub(crate) fn prefers_over_vlm(self) -> bool {
        matches!(self, ClassifierKind::Unified)
    }
}

/// One complete classifier pair on disk: tower and head together, never one
/// file of the two.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClassifierPair {
    pub(crate) kind: ClassifierKind,
    tower: PathBuf,
    head: PathBuf,
}

/// The pairs to try, best first: the complete unified pair for every vehicle
/// profile, then (motorsport albums only) the fine-tuned race pair, then the
/// road pair. An absent unified pair leaves the legacy order untouched. A
/// pair that fails to load is reported and the next one is tried.
pub(crate) fn classifier_candidates(
    profile: &str,
    unified: Option<(PathBuf, PathBuf)>,
    race: Option<(PathBuf, PathBuf)>,
    road: Option<(PathBuf, PathBuf)>,
) -> Vec<ClassifierPair> {
    let mut candidates = Vec::new();
    let mut push = |kind: ClassifierKind, pair: Option<(PathBuf, PathBuf)>| {
        if let Some((tower, head)) = pair {
            candidates.push(ClassifierPair { kind, tower, head });
        }
    };
    push(ClassifierKind::Unified, unified);
    if is_motorsport_profile(profile) {
        push(ClassifierKind::Race, race);
    }
    push(ClassifierKind::Road, road);
    candidates
}

/// The classifier one vision worker loaded, and which pair it came from: the
/// kind decides whether its answer may displace the vision model's make and
/// model (see [`ClassifierKind::prefers_over_vlm`]).
pub(crate) struct LoadedClassifier {
    classifier: vehicle::VehicleClassifier,
    kind: ClassifierKind,
}

/// OCR workers need the plate models and the shared OCR engine, never the
/// vision client: this stage asks no model.
fn load_ocr_readers(
    settings: &Settings,
    ocr: &Option<Arc<ocr::Ocr>>,
    roundel: &Option<Arc<Mutex<conrod_vision::roundel::RoundelReader>>>,
) -> Result<Readers> {
    let plates = if settings.read_plates {
        Some((
            plates::PlateDetector::load(&required(models::PLATE_DETECTOR)?, Device::Cpu)?,
            plates::PlateReader::load(&required(models::PLATE_READER)?, Device::Cpu)?,
        ))
    } else {
        None
    };
    Ok(Readers {
        plates,
        ocr: ocr.clone(),
        roundel: roundel.clone(),
        vlm: None,
    })
}

/// What every worker of one identify run shares.
struct Run<'a> {
    d: &'a Desktop,
    job: i64,
    settings: &'a Settings,
    plates: &'a plates::PlateOptions,
    crop: &'a detect::DetectOptions,
    known: &'a HashMap<String, KnownVehicle>,
    task: &'a conrod_core::tasks::Task,
    done: &'a AtomicUsize,
    total: usize,
    reported: &'a Mutex<HashSet<String>>,
    progress: Option<&'a crate::progress::Progress>,
    /// The live feed the identify screen draws; shared by all workers.
    live: Option<&'a Arc<IdentifyLive>>,
    /// How often each number was read in each burst, for the tiebreak that
    /// settles two equally prominent panels. Keyed by `images.burst_key`.
    burst_numbers: Mutex<HashMap<i64, HashMap<String, u32>>>,
    /// The album's stage controls: pause parks between asks, never inside one.
    control: &'a crate::stage_control::StageControl,
    /// The run's stop flag, so a park is released by a Stop.
    stop: &'a AtomicBool,
    /// A full re-read (`!only_new`): what OCR reads now replaces what an
    /// earlier run stored, so a wrong plate or number can be cleared.
    full: bool,
    everything: bool,
    saved: AtomicUsize,
    /// The Vision stage runs after OCR in this run and consumes OCR's pass.
    ocr_feeds_vision: bool,
    /// The album's OCR stage is on. Off, Vision never draws on a stored plate
    /// or number: its reading starts from an empty pass, so a disabled stage
    /// leaves no hint behind. A vision-only rerun keeps the stored pass: OCR
    /// is off for that run, not for the album.
    ocr_enabled: bool,
    /// The Vision stage runs in this run, so it will read the number again.
    vision_on: bool,
    /// What Vision waits on when OCR runs beside it: open (never blocks) in a
    /// sequential run, closed by the OCR stage when it ends.
    ocr_gate: &'a OcrGate,
}

/// The OCR pass an earlier run already stored on a subject, if any. OCR writes
/// its reading to `attributes` before naming runs, so an unread subject with
/// attributes does not need its numbers read again; a resume hands the stored
/// pass straight to naming. Empty/default JSON is not a pass.
///
/// `number_reader` is the reader in force for this run: a stored pass is
/// reused only when the reader that wrote it (the `number_reader` marker the
/// OCR stage stamps beside `ocr_read`) is still in force. A row from before
/// the marker predates Roundel, so it counts only for the legacy reader.
/// Either way a switched reader re-reads the number rather than trusting the
/// other reader's stored read.
fn stored_ocr_pass(row: &Value, number_reader: &str) -> Option<analyze::OcrPass> {
    let raw = row.get("attributes").and_then(Value::as_str)?.trim();
    if raw.is_empty() || raw == "{}" || raw == "null" {
        return None;
    }
    // Only a row the OCR stage itself wrote carries this marker. Other
    // detector attributes are not an OCR pass.
    let stored: Value = serde_json::from_str(raw).ok()?;
    if stored.get("ocr_read").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let wanted = conrod_core::settings::number_reader_word(number_reader);
    let written = stored
        .get("number_reader")
        .and_then(Value::as_str)
        .map(conrod_core::settings::number_reader_word);
    let reusable = match written {
        Some(word) => word == wanted,
        None => wanted == conrod_core::settings::NUMBER_READER_PPOCR,
    };
    if !reusable {
        return None;
    }
    Some(analyze::OcrPass::from_stored_for_reader(
        VehicleAnalysis::from_json(Some(raw)),
        wanted,
    ))
}

/// Merge one local classifier answer into a detection's attributes. The class
/// is stored as its own measurement even when the VLM read a make/model, so
/// Review can show both. With `prefer` unset (the legacy heads) a blank field
/// is filled only, a present one is never overwritten, and a model is filled
/// only when the makes agree. With the unified v3.1.0 rule (`prefer` set):
/// (the answer came from the unified pair, which out-reads the vision model
/// on make and family), its make and model displace the vision model's —
/// but never a field a person typed (`hand`, or a manual model) and never
/// one the entry list confirmed, and a model is displaced only under a make
/// the classifier also claims. A displaced reading is kept as `read_make` /
/// `read_model` (once, as the entry reconcile keeps its reads), and nothing
/// else changes: plates, numbers, colours, team, captions and every other
/// vision-model field stay exactly as read. When the classifier abstains
/// there is no prediction and this is never called, so the vision reading
/// stands untouched.
fn apply_classifier_pref(
    attributes: &mut Map<String, Value>,
    pred: &vehicle::Prediction,
    prefer: bool,
) {
    let text = |key: &str| {
        attributes
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    // A person's typed fields and an entry-list confirmation are the
    // photographer's word over every reader in this stage.
    let hand: Vec<String> = attributes
        .get("hand")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let hand_make = hand.iter().any(|h| h == "make");
    let hand_model = hand.iter().any(|h| h == "model")
        || attributes.get("model_evidence").and_then(Value::as_str) == Some("manual");
    let entry_confirmed = attributes.get("entry").and_then(Value::as_str) == Some("confirmed");
    let make = text("make");
    let model = text("model");
    let same_make = make
        .as_deref()
        .is_none_or(|m| m.eq_ignore_ascii_case(&pred.make));
    // Displace a present value only when this answer may prefer, the field
    // is the classifier's to take, and it actually disagrees. The model
    // follows the make: under a make that stays (a hand-typed one the
    // classifier disputes) a displaced model would name the wrong car.
    let take_make = prefer
        && !entry_confirmed
        && !hand_make
        && make
            .as_deref()
            .is_some_and(|m| !m.eq_ignore_ascii_case(&pred.make));
    let take_model = prefer
        && !entry_confirmed
        && !hand_model
        && (take_make || same_make)
        && model
            .as_deref()
            .is_some_and(|m| !m.eq_ignore_ascii_case(&pred.model));
    // Keep the displaced vision reading beside the classifier's, once, the
    // way the entry reconcile keeps its reads (see `conrod_core::reconcile`).
    let keep_read = |attributes: &mut Map<String, Value>, key: &str, old: &str| {
        let saved = format!("read_{key}");
        if !attributes.contains_key(&saved) {
            attributes.insert(saved, json!(old));
        }
    };
    if take_make {
        if let Some(old) = &make {
            keep_read(attributes, "make", old);
        }
        attributes.insert("make".into(), json!(pred.make));
        attributes.insert("make_source".into(), json!("classifier"));
    } else if make.is_none() && !hand_make {
        attributes.insert("make".into(), json!(pred.make));
        attributes.insert("make_source".into(), json!("classifier"));
    }
    let classifier_model_evidence = |attributes: &mut Map<String, Value>, displaced: bool| {
        if displaced {
            for key in ["model_evidence", "model_suggested"] {
                let saved = format!("read_{key}");
                if !attributes.contains_key(&saved) {
                    let old = attributes.get(key).cloned().unwrap_or(Value::Null);
                    attributes.insert(saved, old);
                }
            }
        }
        attributes.insert("model_evidence".into(), json!("classifier"));
        attributes.insert("model_suggested".into(), json!(false));
    };
    if take_model {
        if let Some(old) = &model {
            keep_read(attributes, "model", old);
        }
        classifier_model_evidence(attributes, true);
        attributes.insert("model".into(), json!(pred.model));
        attributes.insert("model_source".into(), json!("classifier"));
    } else if model.is_none() && (same_make || take_make) && !hand_model {
        classifier_model_evidence(attributes, false);
        attributes.insert("model".into(), json!(pred.model));
        attributes.insert("model_source".into(), json!("classifier"));
    }
    attributes.insert("class_id".into(), json!(pred.class_id));
    attributes.insert("class_label".into(), json!(pred.label));
    attributes.insert("class_make".into(), json!(pred.make));
    attributes.insert("class_model".into(), json!(pred.model));
    if let Some(generation) = &pred.generation {
        attributes.insert("class_generation".into(), json!(generation));
    }
    attributes.insert(
        "class_conf".into(),
        json!((f64::from(pred.confidence) * 1000.0).round() / 1000.0),
    );
    attributes.insert("class_source".into(), json!("local"));
}

impl Run<'_> {
    /// Park at an ask boundary: the lane says `paused`, never busy, until the
    /// photographer resumes or the run stops. Called between asks only, so a
    /// model call already in flight always finishes. False when stopped.
    fn park(&self, stage: &'static str, lane: usize, file: &str, step: &'static str) -> bool {
        // A skip pressed while the stage runs takes effect at this boundary:
        // the worker stops taking units, and the stage's finish path says
        // `skipped` instead of `done`.
        if self.control.is_skipped(stage) {
            return false;
        }
        if !self.control.is_paused(stage) {
            return !self.stop.load(Ordering::Relaxed);
        }
        self.control.enter_park(self.task);
        if let Some(p) = self.progress {
            p.park_stage(stage);
            p.waiting(stage, lane, stage, "paused", "paused", file);
        }
        let go = self.control.park(stage, self.stop);
        if let Some(p) = self.progress {
            p.unpark_stage(stage);
            p.busy(stage, lane, stage, step, file);
        }
        self.control.leave_park(self.task);
        go && !self.control.is_skipped(stage)
    }

    /// Say which photo this worker of `stage` has picked up.
    fn pickup(
        &self,
        stage: &'static str,
        lane: usize,
        file: &str,
        row: &Value,
        step: &'static str,
    ) {
        if let (Some(progress), Some(id)) = (self.progress, row["image_id"].as_i64()) {
            progress.pickup(stage, lane, id, file);
            progress.live(stage, lane, |frame| {
                frame.thumb_url = row["thumb_path"].as_str().map(str::to_owned);
            });
            progress.busy(stage, lane, stage, step, file);
        }
    }

    /// Say which of the photo's subjects this worker is on now.
    fn subject(&self, stage: &'static str, lane: usize, detection: i64) {
        if let Some(p) = self.progress {
            p.subject(stage, lane, detection);
        }
    }

    /// The subject's close-up is on disk: the scan page shows it beside the
    /// work on it.
    fn close_up(&self, stage: &'static str, lane: usize, crop: &Path) {
        if let Some(p) = self.progress {
            let url = crop.to_string_lossy().into_owned();
            p.live(stage, lane, |frame| frame.crop_url = Some(url));
        }
    }

    /// One subject is read or named: it goes on the scan page's wall, and what
    /// it says may be a number nobody had yet.
    fn finished(&self, kind: crate::worklog::Kind, detection: i64) {
        self.d.finished(self.job, kind, detection, Value::Null);
        if self.progress.is_some() {
            self.d.recount_found(self.job);
        }
    }

    /// Say a failure once: a vision model that is down would otherwise put one
    /// line per detection in the status log.
    /// A per-crop reader problem: shown in the run's own details and said once in
    /// the log. It never becomes a failed task, because the run carries on and
    /// most subjects still get a full reading.
    fn report(&self, failure: String) {
        if let Some(live) = self.live {
            live.error(failure.clone());
        }
        if lock(self.reported).insert(failure.clone()) {
            self.d.hub.note(format!("Identify: {failure}"));
        }
    }

    /// One frame's detections for the OCR stage: read the plate, roundels and
    /// text once, store the partial reading, and hand the pass to the vision
    /// stage. The wavelet is not asked and read_at waits for the vision stage
    /// (or for this stage when vision is off).
    #[allow(clippy::too_many_arguments)]
    fn ocr_frame(
        &self,
        rows: &[Value],
        readers: &mut Readers,
        lane: usize,
        live_lane: usize,
        mark_read: bool,
        advance_task: bool,
        track_live_phase: bool,
        ocr_done: &AtomicUsize,
        passes: &Mutex<HashMap<i64, analyze::OcrPass>>,
    ) -> Result<()> {
        let s = self.settings;
        let mut wanted = Vec::new();
        for row in rows {
            let id = row["id"].as_i64().ok_or("Invalid detection")?;
            if still_wanted(&lock(&self.d.reader), row, self.everything)? {
                wanted.push(row);
            } else {
                // Nothing to read here; Vision must not wait for it.
                self.ocr_gate.done(id);
            }
        }
        let advance = |count| {
            self.stage_advance(IDENTIFY_OCR, count);
            if advance_task {
                self.task_advance(count);
            }
            let n = ocr_done.fetch_add(count, Ordering::Relaxed) + count;
            if track_live_phase {
                if let Some(live) = self.live {
                    live.phase_progress(n);
                }
            }
        };
        if wanted.len() < rows.len() {
            advance(rows.len() - wanted.len());
        }
        // A resumed run picks every subject's first unfinished stage. OCR that
        // an earlier run already stored is handed straight to naming, so a
        // Continue at "Naming subjects 13 of 174" does not read 161 numbers
        // again.
        if !self.full && self.ocr_feeds_vision {
            let mut todo = Vec::new();
            let mut resumed = 0usize;
            for row in wanted {
                let Some(pass) = stored_ocr_pass(row, s.number_reader()) else {
                    todo.push(row);
                    continue;
                };
                let id = row["id"].as_i64().ok_or("Invalid detection")?;
                lock(passes).insert(id, pass);
                self.ocr_gate.done(id);
                resumed += 1;
            }
            if resumed > 0 {
                self.stage_advance(IDENTIFY_OCR, resumed);
                let n = ocr_done.fetch_add(resumed, Ordering::Relaxed) + resumed;
                if track_live_phase {
                    if let Some(live) = self.live {
                        live.phase_progress(n);
                    }
                }
            }
            wanted = todo;
        }
        if wanted.is_empty() {
            return Ok(());
        }
        let path = wanted[0]["path"].as_str().ok_or("Missing image path")?;
        let filename = Path::new(path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.pickup(IDENTIFY_OCR, lane, &filename, wanted[0], "ocr");
        let raw = conrod_io::raw::read(Path::new(path))?;
        let image = Rgb::decode_jpeg(&raw.preview, 1)?.orient(raw.orientation);
        for row in wanted {
            // Between asks: a paused OCR stage parks here, never inside a read.
            if !self.park(IDENTIFY_OCR, lane, &filename, "ocr") {
                return Ok(());
            }
            let id = row["id"].as_i64().ok_or("Invalid detection")?;
            // However this iteration ends, the subject is OCR's no longer: a
            // Vision worker waiting on it goes on with the stored pass.
            let _handed_over = DoneOnDrop {
                gate: self.ocr_gate,
                id,
            };
            let image_id = row["image_id"].as_i64().unwrap_or_default();
            if !still_wanted(&lock(&self.d.reader), row, self.everything)? {
                advance(1);
                continue;
            }
            let item_start = Instant::now();
            self.subject(IDENTIFY_OCR, lane, id);
            if let Some(live) = self.live {
                live.start_item(
                    live_lane,
                    id,
                    image_id,
                    path,
                    row["thumb_path"].as_str(),
                    row["preview_path"].as_str(),
                );
                live.phase(id, identify_live::CROP);
            }
            let subject = ["x1", "y1", "x2", "y2"].map(|k| row[k].as_f64().unwrap_or(0.0).max(0.0));
            let bbox = subject.map(|v| v as usize);
            let tight = image.crop(
                bbox[0].min(image.width),
                bbox[1].min(image.height),
                bbox[2].min(image.width),
                bbox[3].min(image.height),
            );
            if tight.width == 0 || tight.height == 0 {
                let message = format!("detection {id} has an empty box and was skipped");
                self.report(message.clone());
                if let Some(live) = self.live {
                    live.finish_error(id, message);
                }
                advance(1);
                continue;
            }
            let crop = crate::cut(
                &image,
                detect::expand_box(subject, image.width, image.height, self.crop),
                s,
            );
            let native = (s.plate_native_search && s.read_plates).then_some(&tight);
            // The scan page shows the subject at the size it is read at. The
            // file is not recorded on the subject: `crop_path` says the naming
            // step has seen it, and the moments judge is given what it names.
            if self.progress.is_some() {
                let close_up = self.d.root.join(format!("cache/native/crop-{id}.jpg"));
                if crate::desktop::save_jpeg(&crop, &close_up).is_ok() {
                    self.close_up(IDENTIFY_OCR, lane, &close_up);
                }
            }
            let kind = row["cls"].as_str().unwrap_or("car");
            let seen_numbers = lock(&self.burst_numbers)
                .get(&row["burst_key"].as_i64().unwrap_or_default())
                .cloned()
                .unwrap_or_default();
            let ctx = Context {
                settings: s,
                plates: self.plates,
                known: self.known,
                seen_numbers: &seen_numbers,
                prompt_context: None,
            };
            self.task.detail(format!("OCR · {filename}"));
            if let Some(live) = self.live {
                live.phase(id, identify_live::VISION);
            }
            let pass = analyze::read_ocr(&crop, native, kind, kind == "motorcycle", &ctx, readers)?;
            for failure in &pass.failures {
                self.report(failure.clone());
            }
            // Atomic read-merge-write under `self.d.db` so OCR can run safely in
            // parallel with (or after) Vision without clobbering Vision's fields.
            let merged = {
                let db = lock(&self.d.db);
                if !still_wanted(&db, row, self.everything)? {
                    if let Some(live) = self.live {
                        live.finish_error(id, "Subject skipped after a change in Review");
                    }
                    advance(1);
                    continue;
                }
                let stored: Option<String> = db
                    .query_row(
                        "SELECT attributes FROM detections WHERE id=? AND COALESCE(reviewed,0)=0",
                        [id],
                        |r| r.get(0),
                    )
                    .ok();
                // A full re-read replaces OCR's earlier plate and number; an
                // incremental run only fills in. `reviewed` rows never get here.
                let merged = analyze::merge_ocr_pass(
                    VehicleAnalysis::from_json(stored.as_deref()),
                    &pass.analysis,
                    analyze::OcrMerge {
                        full: self.full,
                        reads_plates: s.read_plates,
                        vision_follows: self.vision_on,
                    },
                );
                let read_now = if mark_read {
                    "unixepoch('now')"
                } else {
                    "NULL"
                };
                // Mark the row as OCR-read even when the pass is empty, so a
                // resume can hand it straight to naming instead of reading the
                // same numbers again. Vision's final write replaces this JSON.
                let mut stored_attributes = serde_json::to_value(&merged).map_err(err)?;
                if let Some(object) = stored_attributes.as_object_mut() {
                    object.insert("ocr_read".into(), Value::Bool(true));
                    // Which reader wrote this pass, so a resume under the
                    // other reader re-reads instead of reusing it.
                    object.insert(
                        "number_reader".into(),
                        Value::String(s.number_reader().to_string()),
                    );
                }
                db.execute(
                    &format!(
                        "UPDATE detections SET attributes=?,plate=?,plate_state=?,plate_conf=?,number=?,number_source=?,number_conf=?,read_at=COALESCE(read_at,{read_now}) WHERE id=? AND COALESCE(reviewed,0)=0"
                    ),
                    params![
                        serde_json::to_string(&stored_attributes).map_err(err)?,
                        merged.plate,
                        merged.plate_state,
                        merged.plate_conf,
                        merged.race_number,
                        merged.number_source,
                        merged.number_conf,
                        id
                    ],
                )
                .map_err(err)?;
                merged
            };
            if !self.vision_on {
                self.saved.fetch_add(1, Ordering::Relaxed);
            }
            let ocr_failures = pass.failures.clone();
            // Only a stage that will consume the pass gets it: an entry nobody
            // removes would sit in the map for the rest of the run.
            if self.ocr_feeds_vision {
                lock(passes).insert(id, pass);
            }
            if let Some(live) = self.live {
                live.finish_ocr_item(
                    id,
                    &merged,
                    ocr_failures,
                    item_start.elapsed().as_secs_f64() * 1000.0,
                );
            }
            self.finished(crate::worklog::Kind::Number, id);
            advance(1);
        }
        Ok(())
    }

    /// One frame's detections for the vision stage: merge the stored OCR pass
    /// with the model's read, resolve the number at the end of the stage, and
    /// write the final reading. The live re-read guard is the `reviewed=0`
    /// condition on the one write; a hand-set reading is never overwritten.
    #[allow(clippy::too_many_arguments)]
    fn vision_frame(
        &self,
        rows: &[Value],
        vision_settings: &Settings,
        prompt_context: Option<&str>,
        readers: &mut Readers,
        embedder: Option<&Mutex<similarity::Embedder>>,
        classifier: &mut Option<LoadedClassifier>,
        lane: usize,
        passes: &Mutex<HashMap<i64, analyze::OcrPass>>,
    ) -> Result<()> {
        let s = vision_settings;
        let mut wanted = Vec::new();
        for row in rows {
            if still_wanted(&lock(&self.d.reader), row, self.everything)? {
                wanted.push(row);
            }
        }
        for _ in 0..(rows.len() - wanted.len()) {
            self.stage_advance(IDENTIFY_VISION, 1);
            self.task_advance(1);
        }
        if wanted.is_empty() {
            return Ok(());
        }
        let path = wanted[0]["path"].as_str().ok_or("Missing image path")?;
        let filename = Path::new(path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.pickup(IDENTIFY_VISION, lane, &filename, wanted[0], "vision");
        let raw = conrod_io::raw::read(Path::new(path))?;
        let image = Rgb::decode_jpeg(&raw.preview, 1)?.orient(raw.orientation);
        for row in wanted {
            // Between asks: a paused vision stage parks here, so the model call
            // already in flight finishes and the worker then holds.
            if !self.park(IDENTIFY_VISION, lane, &filename, "vision") {
                return Ok(());
            }
            let id = row["id"].as_i64().ok_or("Invalid detection")?;
            let image_id = row["image_id"].as_i64().unwrap_or_default();
            // With OCR running beside this stage, the number is resolved only
            // once OCR has finished this subject, so the resolver always sees
            // OCR's evidence and the stored number never depends on timing.
            let ocr_settled = self.ocr_gate.wait(id, || {
                self.stop.load(Ordering::Relaxed) || self.control.is_skipped(IDENTIFY_VISION)
            });
            if !ocr_settled {
                return Ok(());
            }
            if !still_wanted(&lock(&self.d.reader), row, self.everything)? {
                self.stage_advance(IDENTIFY_VISION, 1);
                self.task_advance(1);
                continue;
            }
            let pass = if self.ocr_enabled {
                lock(passes).remove(&id).unwrap_or_else(|| {
                    let stored: Option<String> = lock(&self.d.reader)
                        .query_row(
                            "SELECT attributes FROM detections WHERE id=? AND COALESCE(reviewed,0)=0",
                            [id],
                            |r| r.get(0),
                        )
                        .ok();
                    analyze::OcrPass::from_stored_for_reader(
                        VehicleAnalysis::from_json(stored.as_deref()),
                        s.number_reader(),
                    )
                })
            } else {
                // OCR is off for this album: no stored plate, number or text
                // crosses into the vision prompt, and nothing waits for a
                // stage that will not run.
                analyze::OcrPass::default()
            };
            if let Some(live) = self.live {
                live.start_item(
                    lane,
                    id,
                    image_id,
                    path,
                    row["thumb_path"].as_str(),
                    row["preview_path"].as_str(),
                );
                live.phase(id, identify_live::VISION);
            }
            let item_start = Instant::now();
            let subject = ["x1", "y1", "x2", "y2"].map(|k| row[k].as_f64().unwrap_or(0.0).max(0.0));
            let bbox = subject.map(|v| v as usize);
            let crop = crate::cut(
                &image,
                detect::expand_box(subject, image.width, image.height, self.crop),
                s,
            );
            let kind = row["cls"].as_str().unwrap_or("car");
            // The local head reads the same crop, before the VLM prompt. A
            // failure leaves the frame to the VLM: the classifier never blocks
            // a scan and never replaces a stronger reading.
            let classified = if kind == "person" {
                None
            } else {
                classifier.as_mut().and_then(|loaded| {
                    loaded
                        .classifier
                        .classify(&crop)
                        .ok()
                        .flatten()
                        .map(|pred| (pred, loaded.kind))
                })
            };
            let burst = row["burst_key"].as_i64().unwrap_or_default();
            let seen_numbers = lock(&self.burst_numbers)
                .get(&burst)
                .cloned()
                .unwrap_or_default();
            self.task.detail(format!("{filename} · {kind}"));
            self.subject(IDENTIFY_VISION, lane, id);
            let crop_path = self.d.root.join(format!("cache/native/crop-{id}.jpg"));
            crate::desktop::save_jpeg(&crop, &crop_path)?;
            self.close_up(IDENTIFY_VISION, lane, &crop_path);
            let prompt_sink = self.live.as_ref().map(|live| {
                let live = Arc::clone(live);
                move |prompt: &str| live.set_prompt(id, prompt)
            });
            let ctx = Context {
                settings: s,
                plates: self.plates,
                known: self.known,
                seen_numbers: &seen_numbers,
                prompt_context,
            };
            let outcome = analyze::read_vision(
                &crop,
                kind,
                kind == "motorcycle",
                &ctx,
                readers,
                pass,
                prompt_sink.as_ref().map(|sink| sink as &dyn Fn(&str)),
            )?;
            if let Some(live) = self.live {
                live.phase(id, identify_live::MERGE);
                if let Some(prompt) = outcome.vlm_prompt.as_deref() {
                    live.set_prompt(id, prompt);
                }
            }
            for failure in &outcome.failures {
                self.report(failure.clone());
            }
            let mut analysis = outcome.analysis;
            let mut attributes = analyze::stored_attributes(
                &outcome.read,
                &outcome.extra,
                &analysis,
                outcome.entries.as_deref(),
            );
            if let Some((pred, kind)) = &classified {
                apply_classifier_pref(&mut attributes, pred, kind.prefers_over_vlm());
            }
            if let Some(number) = analysis.race_number.clone() {
                lock(&self.burst_numbers)
                    .entry(burst)
                    .or_default()
                    .entry(conrod_core::race_number::key(&number))
                    .and_modify(|count| *count += 1)
                    .or_insert(1);
            }
            // `plate_bbox` (when set) is in the native tight-crop's own pixels; `bbox` is that
            // crop's origin in the full frame, so offsetting gives full-frame pixels directly -
            // the same coordinate space the frontend already reads vehicle boxes in.
            if let Some([x1, y1, x2, y2]) = analysis.plate_bbox {
                let (ox, oy) = (bbox[0] as i64, bbox[1] as i64);
                analysis.plate_bbox = Some([ox + x1, oy + y1, ox + x2, oy + y2]);
            }
            let swatch = colour::dominant(&crop);
            let embedding = embedder
                .map(|e| lock(e).embed(&crop).map(|v| similarity::pack(&v)))
                .transpose()?;
            // The reading is final: it already carries OCR's pass (this run's,
            // or the stored one when OCR did not run), and the resolver may have
            // cleared a number on purpose. Nothing is merged back from the
            // database, so a stale earlier number cannot return. `reviewed=0` is
            // the guard: a hand-set reading is never overwritten.
            {
                let db = lock(&self.d.db);
                if !still_wanted(&db, row, self.everything)? {
                    if let Some(live) = self.live {
                        live.finish_error(id, "Subject skipped after a change in Review");
                    }
                    self.stage_advance(IDENTIFY_VISION, 1);
                    self.task_advance(1);
                    continue;
                }
                db.execute(
                    "UPDATE detections SET attributes=?,plate=?,plate_state=?,plate_conf=?,number=?,number_source=?,number_conf=?,embedding=?,colour_hex=?,crop_path=?,read_at=unixepoch('now') WHERE id=? AND COALESCE(reviewed,0)=0",
                    params![
                        serde_json::to_string(&attributes).map_err(err)?,
                        analysis.plate,
                        analysis.plate_state,
                        analysis.plate_conf,
                        analysis.race_number,
                        analysis.number_source,
                        analysis.number_conf,
                        embedding,
                        swatch,
                        crop_path.to_string_lossy(),
                        id
                    ],
                )
                .map_err(err)?;
            }
            self.saved.fetch_add(1, Ordering::Relaxed);
            if let Some(live) = self.live {
                live.finish_item(
                    id,
                    &analysis,
                    outcome.vlm_reply,
                    outcome.trace,
                    outcome.failures,
                    item_start.elapsed().as_secs_f64() * 1000.0,
                    Some(&crop_path),
                );
                live.set_entry(id, attributes.get("entry").and_then(Value::as_str));
            }
            self.finished(crate::worklog::Kind::Name, id);
            self.stage_advance(IDENTIFY_VISION, 1);
            self.task_advance(1);
        }
        Ok(())
    }

    /// One subject through the OCR stage's counter only.
    fn stage_advance(&self, stage: &'static str, by: usize) {
        if let Some(p) = self.progress {
            p.advance(stage, by as u64);
        }
    }

    /// One subject finished for the run's own bar and the live feed.
    fn task_advance(&self, by: usize) {
        let n = self.done.fetch_add(by, Ordering::Relaxed) + by;
        self.task.progress(n as u64, self.total as u64);
        if let Some(live) = self.live {
            live.advance_by(by);
        }
    }
}

/// A model client for one stage of one run: its waits and requests end when
/// the run is stopped or the stage skipped, and the run's progress says which
/// service it waits for while it does.
pub(crate) fn stage_client(
    d: &Desktop,
    job: i64,
    stop: &Arc<AtomicBool>,
    stage: &'static str,
) -> vlm::VlmClient {
    let (stop, control, progress) = (Arc::clone(stop), d.stage_control(job), d.run_progress(job));
    vlm::VlmClient::new(Arc::new(vlm::RealClock::default())).for_run(
        Arc::new(move || stop.load(Ordering::Relaxed) || control.is_skipped(stage)),
        Arc::new(move |service, wait| {
            let Some(progress) = &progress else { return };
            match wait {
                Some(wait) => progress.wait(stage, service, wait.reason.id(), wait.until),
                None => progress.wait_over(stage, service),
            }
        }),
    )
}

/// Vision workers need only the vision client: the OCR stage already read the
/// plate, number and text, and the pass travels with the subject. The client
/// is the stage's own, shared by every worker.
fn load_vision_readers(settings: &Settings, client: &Option<Arc<vlm::VlmClient>>) -> Readers {
    Readers {
        plates: None,
        ocr: None,
        roundel: None,
        vlm: client
            .as_ref()
            .map(|client| (Arc::clone(client), IoSettings::from_core(settings))),
    }
}

/// The album setting that says its last identification is out of date because
/// a reader setting changed. Identification itself stays done; the review
/// screen only offers to read the album again.
pub(crate) const IDENTIFY_STALE: &str = "native_identify_stale";

/// The settings whose change makes an old reading incomplete. A grouping or
/// culling setting is not here: only what Identify itself reads.
pub(crate) fn identify_setting_key(key: &str) -> bool {
    matches!(
        key,
        "read_numbers"
            | "number_reader"
            | "roundel_threshold"
            | "entry_fast_path"
            | "entry_fast_path_confidence"
            | "entry_group"
            | "read_plates"
            | "read_text"
            | "read_action"
            | "identify_make_model"
            | "identify_colour"
            | "identify_team"
            | "group_vehicles"
            | "use_vehicle_classifier"
            | "include_cars"
            | "include_trucks"
            | "include_bikes"
            | "use_vlm"
            | "identify_ocr"
            | "identify_decision"
            | "scan_profile"
            | "identify_scope"
    )
}

/// Set or clear the album's "identification is stale" note, best effort.
fn note_identify_stale(d: &Desktop, job: i64, stale: bool) {
    let db = lock(&d.db);
    let Ok(stored) = db.query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
        r.get::<_, String>(0)
    }) else {
        return;
    };
    let mut map: Map<String, Value> = serde_json::from_str(&stored).unwrap_or_default();
    if stale {
        map.insert(IDENTIFY_STALE.into(), Value::Bool(true));
    } else if map.remove(IDENTIFY_STALE).is_none() {
        return;
    }
    if let Ok(saved) = serde_json::to_string(&map) {
        let _ = db.execute(
            "UPDATE jobs SET settings_json=? WHERE id=?",
            params![saved, job],
        );
    }
}

/// Accept every unread subject as it stands: the album is identified without
/// a model call, and Review opens. New subjects found later still count as
/// unread, so they can be offered as an incremental run.
pub fn skip_identify(d: &Desktop, job: i64) -> Result<Value> {
    settings(d, job)?;
    if lock(&d.operations)
        .keys()
        .any(|k| k.ends_with(&format!(":{job}")))
    {
        return Err("This album has a background operation running".into());
    }
    let skipped = lock(&d.db)
        .execute(
            "UPDATE detections SET read_at=unixepoch('now')
             WHERE read_at IS NULL
               AND COALESCE(region_type,'vehicle') IN ('vehicle','person')
               AND image_id IN (SELECT id FROM images WHERE job_id=? AND COALESCE(copy_of,0)=0)",
            [job],
        )
        .map_err(err)?;
    note_identify_stale(d, job, false);
    Ok(json!({"ok": true, "skipped": skipped}))
}

pub fn identify(d: &Arc<Desktop>, job: i64, scope: Option<&str>, only_new: bool) -> Result<Value> {
    identify_with_kind(d, job, scope, only_new, "Identifying")
}

/// [`identify`] under a chosen operation name. The scan and the Identify command
/// use "Identifying"; a manual stage rerun uses "Rerunning identify" so the busy
/// guard and the screen can tell a rerun from the first read.
pub(crate) fn identify_with_kind(
    d: &Arc<Desktop>,
    job: i64,
    scope: Option<&str>,
    only_new: bool,
    kind: &str,
) -> Result<Value> {
    identify_stage(d, job, scope, only_new, kind, None)
}

/// [`identify_with_kind`], optionally restricted to a single identify sub-stage
/// (`IDENTIFY_OCR` or `IDENTIFY_VISION`) for per-stage reruns. `None` runs all
/// enabled stages in order: OCR -> Decision -> Vision.
pub(crate) fn identify_stage(
    d: &Arc<Desktop>,
    job: i64,
    scope: Option<&str>,
    only_new: bool,
    kind: &str,
    only_stage: Option<&'static str>,
) -> Result<Value> {
    let settings = settings(d, job)?;
    let workflow = ShootPreset::parse(&settings.scan_profile).workflow(&settings);
    if !workflow.runs_identify() {
        return Err("There are no identifiable subjects in this shoot preset".into());
    }
    let vision_off = vision_off(d, job)?;
    // The photographer's per-stage controls: a skipped stage does not run even
    // when the album has it on, and a paused one parks between asks.
    let control = d.stage_control(job);
    let lanes = settings.lanes();
    let moments_allowed = workflow.has_stage(conrod_core::workflow::StageId::IdentifyDecision)
        && lanes.moments_detect;
    // Which stages this run works in: the album's own switches, its readers,
    // Vision's reason, a rerun's one stage, and the photographer's holds.
    let plan = stage_plan(&settings, vision_off, only_stage, &control);
    // A rerun of a stage the album switched off would ask nothing and still
    // report success. Say so plainly instead.
    if let Some(stage) = only_stage {
        if !plan.for_stage(stage) {
            let name = match stage {
                IDENTIFY_OCR => "OCR",
                IDENTIFY_VISION => "Vision",
                _ => "Decision",
            };
            return Err(format!(
                "{name} is off for this album. Turn it back on in Settings, then run it again."
            ));
        }
    }
    // The album's resolved shoot type decides which reader reads. Resolve it
    // before the fit check, so VRAM reserves the pack the run will use.
    let run_preset =
        ShootPreset::parse(&resolved_vision_settings(d, job, &settings).0.scan_profile);
    let vision_choice = conrod_core::packs::choose(&settings, run_preset);
    // The card: whether the decision model and a local vision model can be
    // resident at once (plan §5). The fit check never blocks: a card that holds
    // one runs the stages serially by stage, each model released before the
    // next loads; the album's seats shape the workers within each stage.
    let card = crate::vram_fit::plan_for(&settings, run_preset);
    // The moments judge can be a second local vision model. It is not part of
    // the decider/naming fit, so when it is local the two model stages take
    // turns and the moments one is unloaded before naming loads.
    let moments_card = crate::vram_fit::moments_share_card(&settings);
    let gpu_mode = crate::vram_fit::effective_gpu_mode(card.mode, moments_card);
    let seats = crate::vram_fit::seats_for(&settings, card.both_local());
    let iosettings = IoSettings::from_core(&settings);
    // Serial card: the Decision stage needs the whole card, so release any
    // vision model an earlier run left resident before the decider loads.
    if gpu_mode == crate::vram_fit::Mode::Serial
        && card.both_local()
        && plan.decision
        && moments_allowed
        && only_stage.is_none()
    {
        vlm::release_local_models(&iosettings);
    }
    // The reader this run resolved: swap the lazy server's pair now, before a
    // frame is read. The same pack keeps a warm server; a different one is
    // released first so two readers are never resident.
    if vlm::uses_builtin_vision(&iosettings)
        && vision_off.is_none()
        && vision_choice.reads_locally()
        && matches!(only_stage, None | Some(IDENTIFY_VISION))
        && !control.is_skipped(IDENTIFY_VISION)
    {
        crate::builtin_vlm::use_pack(vision_choice.pack)?;
    }
    if !lanes.identifies() && !moments_allowed {
        return Err("There are no identifiable subjects in this shoot preset".into());
    }
    // The command's scope overrides the album's setting for this run only;
    // the scan's own auto-identify passes none and follows the album.
    let scope = run_scope(&settings.identify_scope, scope);
    let eligibility = identify_eligibility(scope);
    // Whether this run reads vehicles at all: the preset identifies and at
    // least one stage runs. Otherwise only the stage-free work is left.
    let reads = lanes.identifies() && plan.any();
    // All three stages off: there is nothing to ask, so no empty job starts.
    // The album keeps its readings and the screen is told why nothing ran.
    if lanes.identifies() && !plan.any() {
        let reason = "Every identify stage is off, so there is nothing to run. Turn one back on in Settings.";
        d.hub.note(format!("Identify: {reason}"));
        return Ok(json!({
            "operation": Value::Null,
            "skipped": true,
            "reason": reason,
        }));
    }
    let for_page = settings.clone();
    let lay_out = move |paces| {
        crate::progress::for_reading(job, &for_page, |stage| plan.for_stage(stage), paces)
    };
    // An incremental run leaves every subject that has already been read
    // alone; a full run reads them again (the photographer asked for it).
    let read = move |d: &Desktop,
                     stop: &Arc<AtomicBool>,
                     task: &conrod_core::tasks::Task|
          -> Result<()> {
        // This run's decision record starts empty: the screen shows the frames
        // this run decides, never the previous run's answers as if it were
        // working through them again.
        crate::decider::service().begin_run();
        // A built-in server that failed to start in an earlier run is tried
        // again now: the photographer may have fixed the cause.
        crate::builtin_vlm::service().clear_failure();
        if !wait_for_cull(d, stop, task) {
            return Ok(());
        }
        if let Some(p) = d.run_progress(job) {
            p.begin();
        }
        if !reads {
            if only_stage.is_some() {
                return Ok(());
            }
            let judges = settings.identify_decision
                && moments_allowed
                && !control.is_skipped(IDENTIFY_DECISION);
            if let Some(p) = d.run_progress(job) {
                p.skip_stage(IDENTIFY_OCR);
                p.skip_stage(IDENTIFY_VISION);
                if !judges {
                    p.skip_stage(IDENTIFY_DECISION);
                }
            }
            // No vehicles to read, but the shoot may still have moments to judge.
            if judges {
                let progress = d.run_progress(job);
                if let Some(p) = &progress {
                    p.phase(IDENTIFY_DECISION);
                }
                let judged = crate::moments::run_decision(
                    d,
                    job,
                    stop,
                    task,
                    &settings,
                    &lanes,
                    scope,
                    seats.decision,
                    progress.as_deref(),
                )?;
                if let Some(p) = &progress {
                    match judged {
                        Some(_) if control.is_skipped(IDENTIFY_DECISION) => {
                            p.skip_stage(IDENTIFY_DECISION);
                        }
                        Some(_) if !stop.load(Ordering::Relaxed) => {
                            p.finish_stage(IDENTIFY_DECISION)
                        }
                        Some(_) => {}
                        None => p.skip_stage(IDENTIFY_DECISION),
                    }
                }
                if judged.unwrap_or(0) > 0
                    && !stop.load(Ordering::Relaxed)
                    && !control.is_skipped(IDENTIFY_DECISION)
                {
                    pick_keepers_controlled(d, job, stop, &control)?;
                }
            }
            return Ok(());
        }
        // Field and court sport read jerseys off the people; everything else
        // reads vehicles.
        let region = if lanes.reads_players() {
            "person"
        } else {
            "vehicle"
        };
        let pending = rows(
            &lock(&d.reader),
            &pending_detections(region, eligibility, only_new),
            [job],
        )?;
        // What an earlier run already did at the naming stages, in the same
        // universe: subjects this incremental run will not visit, because
        // they are already read, or their numbers are already stored. A full
        // re-read does the work again and carries nothing.
        let (ocr_carried, vision_carried) = if only_new {
            let eligible = detections_count(d, job, region, eligibility, "")?;
            let stored =
                detections_count(
                    d,
                    job,
                    region,
                    eligibility,
                    " AND d.read_at IS NOT NULL AND INSTR(COALESCE(d.attributes,''),'\"ocr_read\":true')>0",
                )?;
            (stored, eligible.saturating_sub(pending.len() as u64))
        } else {
            (0, 0)
        };
        // The stage flags this run works with: one plan, applied everywhere.
        let ocr_on = plan.ocr;
        let decision_on = plan.decision;
        let vision_on = plan.vision;
        // A stage the album switched off is drawn off, never pending: the
        // screen reads these keys and dims the node. The live feed is
        // replaced by the next run and kept after this one so its summary
        // stays on screen; the guard ends an early return (`?`) as an error
        // rather than leaving the feed running.
        let live = Arc::new(IdentifyLive::new(job, pending.len()));
        live.set_off_stages(&plan.off_stages());
        // The model the VISION node should name: the enabled service that will
        // actually answer, not the album's unused fallback.
        // Off is never a model name: the screen is told why instead. The name
        // comes from the enabled service, never the old fallback fields.
        match vision_off {
            Some(reason) => live.set_vision_off(reason.word()),
            None => live.set_model(&settings.vision_model()),
        }
        // Both model stages are wanted and one card holds them one at a time:
        // say so while the run works, not only through a long ETA.
        if (moments_card || card.mode == crate::vram_fit::Mode::Serial) && decision_on && vision_on
        {
            live.set_note(Some(identify_live::SHARED_CARD));
        } else {
            live.set_note(None);
        }
        *lock(&d.identify) = Some(live.clone());
        let mut end = LiveRun(live.clone());
        // What the summary's Continue button will do first, from the subjects'
        // own unfinished stages. Captured at stop time, never from a stale job.
        let on = StagesOn {
            ocr: settings.identify_ocr,
            decision: settings.identify_decision,
            vision: vision_off.is_none(),
        };
        let resume_stage_now = || crate::desktop::identify_resume_stage(&lock(&d.reader), job, on);
        if pending.is_empty() {
            task.detail(if scope == conrod_core::settings::IDENTIFY_EVERYTHING {
                "No subjects need identification"
            } else {
                "No keepers need identification"
            });
            let progress = d.run_progress(job);
            if let Some(p) = &progress {
                // Nothing is left to read: a stage an earlier run finished
                // says done, with its subjects in it, not skipped.
                for (stage, on, carried) in [
                    (IDENTIFY_OCR, ocr_on, ocr_carried),
                    (IDENTIFY_VISION, vision_on, vision_carried),
                ] {
                    if on && carried > 0 {
                        p.carry(stage, carried);
                        p.finish_stage(stage);
                    } else {
                        p.skip_stage(stage);
                    }
                }
            }
            if decision_on && !stop.load(Ordering::Relaxed) {
                if let Some(p) = &progress {
                    p.phase(IDENTIFY_DECISION);
                }
                let judged = crate::moments::run_decision(
                    d,
                    job,
                    stop,
                    task,
                    &settings,
                    &lanes,
                    scope,
                    seats.decision,
                    progress.as_deref(),
                )?;
                if let Some(p) = &progress {
                    match judged {
                        Some(_) if control.is_skipped(IDENTIFY_DECISION) => {
                            p.skip_stage(IDENTIFY_DECISION);
                        }
                        Some(_) if !stop.load(Ordering::Relaxed) => {
                            p.finish_stage(IDENTIFY_DECISION)
                        }
                        Some(_) => {}
                        None => p.skip_stage(IDENTIFY_DECISION),
                    }
                }
                if judged.unwrap_or(0) > 0
                    && !stop.load(Ordering::Relaxed)
                    && !control.is_skipped(IDENTIFY_DECISION)
                {
                    pick_keepers_controlled(d, job, stop, &control)?;
                }
            } else if let Some(p) = &progress {
                p.skip_stage(IDENTIFY_DECISION);
            }
            if only_stage.is_none() && !stop.load(Ordering::Relaxed) {
                note_identify_stale(d, job, false);
            }
            let stopped = stop.load(Ordering::Relaxed);
            live.set_resume_stage(stopped.then(resume_stage_now).flatten());
            end.finish(if stopped { "stopped" } else { "done" });
            return Ok(());
        }
        // PP-OCR serves plates and visible text always, and race numbers only
        // in legacy mode. A Roundel run that reads only numbers needs no
        // PP-OCR models at all.
        let ppocr_numbers = settings.read_numbers
            && settings.number_reader() == conrod_core::settings::NUMBER_READER_PPOCR;
        let mut needs: Vec<&str> = Vec::new();
        if ocr_on && settings.read_plates {
            needs.extend(setup::IDENTIFY_PLATES);
        }
        if ocr_on && (settings.read_plates || settings.read_text || ppocr_numbers) {
            needs.extend(setup::TEXT);
        }
        if ocr_on
            && settings.read_numbers
            && settings.number_reader() == conrod_core::settings::NUMBER_READER_ROUNDEL
        {
            needs.extend(setup::ROUNDEL);
        }
        if vision_on && settings.group_vehicles {
            needs.extend(setup::SIMILARITY);
        }
        if vision_on && vlm::uses_builtin_vision(&iosettings) && vision_choice.reads_locally() {
            // Install what this run's reader needs: the resolved pack's pair
            // (the stock pair when the choice fell back to it).
            needs.extend(setup::pack_assets(vision_choice.pack));
            if models::vision_server().is_none() {
                needs.push(models::DECIDER_RUNTIME);
            }
        }
        setup::ensure(&d.hub, stop, &needs)?;
        let ocr_engine = if ocr_on && (settings.read_plates || settings.read_text || ppocr_numbers)
        {
            let dir = models::ocr_dir().ok_or_else(|| {
                format!(
                    "Missing OCR models ({} and its recogniser)",
                    models::OCR_DETECTOR
                )
            })?;
            Some(Arc::new(ocr::Ocr::load(&dir)?))
        } else {
            None
        };
        // Roundel is loaded from the same existing models root, both files
        // together, CPU only. Missing files stop the run and say so: there
        // is no silent fallback to PP-OCR race numbers.
        let roundel_engine = if ocr_on
            && settings.read_numbers
            && settings.number_reader() == conrod_core::settings::NUMBER_READER_ROUNDEL
        {
            let dir = models::roundel_dir().ok_or_else(|| {
                format!(
                    "Missing Roundel models ({} and {})",
                    models::NUMBER_DETECTOR,
                    models::NUMBER_READER
                )
            })?;
            Some(Arc::new(Mutex::new(
                conrod_vision::roundel::RoundelReader::load(&dir)?,
            )))
        } else {
            None
        };
        let known = if settings.use_known_vehicles {
            known_vehicles(d)?
        } else {
            HashMap::new()
        };
        let opts = plates::PlateOptions {
            plate_conf: settings.plate_conf as f32,
            plate_reader: settings.plate_reader,
            plate_reader_min_conf: settings.plate_reader_min_conf as f32,
            plate_native_search: settings.plate_native_search,
            plate_native_lower: settings.plate_native_lower,
            plate_tile_edge: settings.plate_tile_edge.max(32) as usize,
            plate_tile_overlap: settings.plate_tile_overlap,
            plate_pad_x: settings.plate_pad_x,
            plate_pad_y: settings.plate_pad_y,
            plate_ocr_edge: settings.plate_ocr_edge.max(32) as usize,
            plate_min_len: settings.plate_min_len.max(1) as usize,
            plate_max_len: settings.plate_max_len.max(1) as usize,
            max_plates_per_vehicle: settings.max_plates_per_vehicle.max(1) as usize,
            number_min_len: settings.number_min_len.max(1) as usize,
            number_max_len: settings.number_max_len.max(1) as usize,
        };
        let crop_opts = detect::DetectOptions {
            crop_padding: settings.crop_padding,
            dominant_subject_fraction: settings.dominant_subject_fraction,
            ..detect::DetectOptions::default()
        };
        // Rows come ordered by frame; a frame's detections are one unit of work.
        let mut frames: Vec<std::ops::Range<usize>> = Vec::new();
        for (i, row) in pending.iter().enumerate() {
            match frames.last_mut() {
                Some(f) if pending[f.start]["image_id"] == row["image_id"] => f.end = i + 1,
                _ => frames.push(i..i + 1),
            }
        }
        let (done, reported) = (AtomicUsize::new(0), Mutex::new(HashSet::new()));
        // The scan screen shows these lanes when the one-shot scan gets here.
        let progress = d.run_progress(job);
        if let Some(p) = &progress {
            if p.is_reading() {
                p.album(frames.len() as u64);
            }
            describe_stages(p, &settings);
            // The subjects are counted now: both stages say how many they have
            // before either starts, this run's earlier work included, so a
            // resume's bar carries on from where the last run stopped.
            for (stage, on, carried) in [
                (IDENTIFY_OCR, ocr_on, ocr_carried),
                (IDENTIFY_VISION, vision_on, vision_carried),
            ] {
                if on {
                    if carried > 0 {
                        p.carry(stage, carried);
                    }
                    p.plan(stage, pending.len() as u64);
                }
            }
        }
        let workers = identify_workers(&settings).min(frames.len().max(1)).max(1);
        // The Vision stage's own seats: the album's preference when both models
        // run locally, else today's identify count. OCR keeps `workers`.
        let vision_workers = seats.vision.min(frames.len().max(1)).max(1);
        // Each identify worker carries its own readers: little memory to
        // spare means fewer of them, said in the activity log.
        let (workers, shrunk) = crate::memory::shrink(workers, 2);
        let (vision_workers, shrunk_vision) = crate::memory::shrink(vision_workers, 2);
        if let Some(from) = shrunk {
            d.hub.note(format!(
                "Low memory: {from} identify workers became {workers}"
            ));
        }
        if let Some(from) = shrunk_vision {
            d.hub.note(format!(
                "Low memory: {from} vision workers became {vision_workers}"
            ));
        }
        live.set_workers(workers);
        let passes: Mutex<HashMap<i64, analyze::OcrPass>> = Mutex::new(HashMap::new());
        let stage_order = settings.identify_stage_order();
        let parallel_run = settings.identify_parallel && only_stage.is_none();
        // OCR hands its pass to Vision only when both run and OCR comes first
        // (or they run side by side); in a Vision-first order OCR patches the
        // stored reading afterwards and nothing waits for it.
        let stage_pos = |name: &str| stage_order.iter().position(|s| s == name);
        let ocr_feeds_vision =
            ocr_on && vision_on && (parallel_run || stage_pos("ocr") < stage_pos("vision"));
        // Vision waits on OCR per subject only when the two run side by side.
        let ocr_gate = if parallel_run && ocr_on && vision_on {
            OcrGate::default()
        } else {
            OcrGate::closed()
        };
        let run = Run {
            d,
            job,
            settings: &settings,
            plates: &opts,
            crop: &crop_opts,
            known: &known,
            task,
            done: &done,
            total: pending.len(),
            reported: &reported,
            progress: progress.as_deref(),
            live: Some(&live),
            burst_numbers: Mutex::new(HashMap::new()),
            control: &control,
            stop,
            full: !only_new,
            everything: scope == conrod_core::settings::IDENTIFY_EVERYTHING,
            saved: AtomicUsize::new(0),
            ocr_enabled: settings.identify_ocr,
            ocr_feeds_vision,
            vision_on,
            ocr_gate: &ocr_gate,
        };

        let run_ocr_stage = |lane_offset: usize, track_live_phase: bool| -> Result<()> {
            // However this stage ends, Vision stops waiting on it.
            let _gate = CloseOnDrop(&ocr_gate);
            if ocr_on {
                if let Some(p) = &progress {
                    p.phase(IDENTIFY_OCR);
                    p.left(IDENTIFY_OCR, pending.len() as u64);
                }
                if track_live_phase {
                    live.begin_phase(identify_live::OCR_PHASE, pending.len());
                }
                // Mark `read_at` in OCR only when Vision is off/skipped for the
                // album (so an OCR-only rerun on a Vision-enabled album leaves
                // unread subjects available to a subsequent incremental Vision
                // rerun). Advance the task bar whenever Vision won't run here.
                let mark_read = vision_off.is_some() || control.is_skipped(IDENTIFY_VISION);
                let advance_task = !vision_on;
                let ocr_done = AtomicUsize::new(0);
                let (next, failure) = (AtomicUsize::new(0), Mutex::new(None));
                std::thread::scope(|s| {
                    for lane in 0..workers {
                        let (
                            settings,
                            ocr_engine,
                            roundel_engine,
                            stop,
                            next,
                            failure,
                            frames,
                            pending,
                            run,
                        ) = (
                            &settings,
                            &ocr_engine,
                            &roundel_engine,
                            stop,
                            &next,
                            &failure,
                            &frames,
                            &pending,
                            &run,
                        );
                        let (progress, passes, ocr_done) = (&progress, &passes, &ocr_done);
                        let live_lane = lane_offset + lane;
                        s.spawn(move || {
                            let mut readers =
                                match load_ocr_readers(settings, ocr_engine, roundel_engine) {
                                    Ok(readers) => readers,
                                    Err(e) => {
                                        lock(failure).get_or_insert(e);
                                        if let Some(p) = progress.as_ref() {
                                            p.worker_failed(IDENTIFY_OCR, lane);
                                        }
                                        return;
                                    }
                                };
                            while !stop.load(Ordering::Relaxed)
                                && !run.control.is_skipped(IDENTIFY_OCR)
                                && lock(failure).is_none()
                            {
                                let Some(frame) = frames.get(next.fetch_add(1, Ordering::Relaxed))
                                else {
                                    break;
                                };
                                if let Err(e) = run.ocr_frame(
                                    &pending[frame.clone()],
                                    &mut readers,
                                    lane,
                                    live_lane,
                                    mark_read,
                                    advance_task,
                                    track_live_phase,
                                    ocr_done,
                                    passes,
                                ) {
                                    lock(failure).get_or_insert(e);
                                    if let Some(p) = progress.as_ref() {
                                        p.worker_failed(IDENTIFY_OCR, lane);
                                    }
                                    return;
                                }
                            }
                            if let Some(p) = progress.as_ref() {
                                p.idle(IDENTIFY_OCR, lane);
                            }
                        });
                    }
                });
                let failure = failure.into_inner().unwrap_or_else(|e| e.into_inner());
                if let Some(e) = failure {
                    if let Some(p) = &progress {
                        p.fail_stage(IDENTIFY_OCR, &e);
                    }
                    return Err(e);
                }
                if track_live_phase
                    && !control.is_skipped(IDENTIFY_OCR)
                    && !stop.load(Ordering::Relaxed)
                {
                    live.end_phase();
                }
                if let Some(p) = &progress {
                    if control.is_skipped(IDENTIFY_OCR) {
                        p.skip_stage(IDENTIFY_OCR);
                    } else if !stop.load(Ordering::Relaxed) {
                        p.finish_stage(IDENTIFY_OCR);
                    }
                }
            } else if let Some(p) = &progress {
                p.skip_stage(IDENTIFY_OCR);
            }
            Ok(())
        };

        let run_decision_stage = || -> Result<()> {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            let decision_now = plan.decision;
            if decision_now {
                if let Some(p) = &progress {
                    p.phase(IDENTIFY_DECISION);
                }
                let judged = crate::moments::run_decision(
                    d,
                    job,
                    stop,
                    task,
                    &settings,
                    &lanes,
                    scope,
                    seats.decision,
                    progress.as_deref(),
                )
                .inspect_err(|e| {
                    if let Some(p) = &progress {
                        p.fail_stage(IDENTIFY_DECISION, e);
                    }
                })?;
                if let Some(p) = &progress {
                    match judged {
                        Some(_) if control.is_skipped(IDENTIFY_DECISION) => {
                            p.skip_stage(IDENTIFY_DECISION);
                        }
                        Some(_) if !stop.load(Ordering::Relaxed) => {
                            p.finish_stage(IDENTIFY_DECISION)
                        }
                        Some(_) => {}
                        None => p.skip_stage(IDENTIFY_DECISION),
                    }
                }
                // A skipped stage never leaves a helper resident or generating
                // into the next stage: release it as soon as its workers return.
                if control.is_skipped(IDENTIFY_DECISION) || stop.load(Ordering::Relaxed) {
                    crate::decider::service().unload();
                    vlm::release_local_models(&iosettings);
                }
            } else if let Some(p) = &progress {
                p.skip_stage(IDENTIFY_DECISION);
            }
            Ok(())
        };

        let gpu_handoff = || {
            crate::decider::service().unload();
            vlm::release_local_models(&iosettings);
            // The next model needs the card the previous one just left. An
            // unload is a hint: wait, bounded, for the room rather than loading
            // into a resident helper. A busy card does not fail the run: the
            // stages run one after the other and the note says why.
            crate::vram_fit::wait_for_card_room(card.vision_bytes, Duration::from_secs(8));
        };

        let run_vision_stage = |clear_phase: bool, set_worker_count: bool| -> Result<()> {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            let vision_now = plan.vision;
            if vision_now {
                if clear_phase {
                    live.clear_phase();
                }
                let (vision_settings, prompt_context) = resolved_vision_settings(d, job, &settings);
                live.set_model(&vision_settings.vision_model());
                let _gpu = (gpu_mode == crate::vram_fit::Mode::Serial).then(crate::gpu::stage);
                if let Some(p) = &progress {
                    let (vision_model, vision_device) = vision_models(&vision_settings);
                    p.describe(IDENTIFY_VISION, vision_model, vision_device);
                    p.phase(IDENTIFY_VISION);
                    p.left(IDENTIFY_VISION, pending.len() as u64);
                }
                if set_worker_count {
                    live.set_workers(vision_workers);
                }
                let embedder: Option<Mutex<similarity::Embedder>> =
                    if vision_settings.group_vehicles {
                        match similarity::Embedder::load(
                            &conrod_core::models::expected(conrod_core::models::SIMILARITY),
                            Device::Cpu,
                        ) {
                            Ok(e) => Some(Mutex::new(e)),
                            Err(e) => {
                                if let Some(p) = &progress {
                                    p.fail_stage(IDENTIFY_VISION, &e);
                                }
                                return Err(e);
                            }
                        }
                    } else {
                        None
                    };
                // Which classifier pairs are on disk, best first, resolved
                // once for every lane: the complete unified v3.1.0 pair for
                // any vehicle profile, then the legacy race/road pairs. A
                // lone unified file is said once here, not per lane.
                let classifier_pairs: Vec<ClassifierPair> = if vision_settings
                    .use_vehicle_classifier
                {
                    if let Some(lonely) = models::vehicle_unified_lonely_file() {
                        let mate = if lonely == models::VEHICLE_UNIFIED_TOWER {
                            models::VEHICLE_UNIFIED_HEAD
                        } else {
                            models::VEHICLE_UNIFIED_TOWER
                        };
                        run.report(format!(
                                "Unified vehicle classifier v3.1.0 is incomplete: {lonely} is here without {mate}; using the previous classifier."
                            ));
                    }
                    classifier_candidates(
                        &vision_settings.scan_profile,
                        models::vehicle_unified_pair(),
                        models::vehicle_race_pair(),
                        match (
                            models::find(models::SIMILARITY),
                            models::find(models::VEHICLE_HEAD),
                        ) {
                            (Some(tower), Some(head)) => Some((tower, head)),
                            _ => None,
                        },
                    )
                } else {
                    Vec::new()
                };
                let (next, failure) = (AtomicUsize::new(0), Mutex::new(None));
                let client = vision_settings
                    .use_vlm
                    .then(|| Arc::new(stage_client(d, job, stop, IDENTIFY_VISION)));
                std::thread::scope(|s| {
                    for lane in 0..vision_workers {
                        let (
                            vision_settings,
                            stop,
                            next,
                            failure,
                            frames,
                            pending,
                            run,
                            classifier_pairs,
                            client,
                        ) = (
                            &vision_settings,
                            stop,
                            &next,
                            &failure,
                            &frames,
                            &pending,
                            &run,
                            &classifier_pairs,
                            &client,
                        );
                        let (progress, passes, embedder) = (&progress, &passes, &embedder);
                        s.spawn(move || {
                            let mut readers = load_vision_readers(vision_settings, client);
                            // Optional local reader, best pair first (see
                            // `classifier_candidates`): a pair that fails to
                            // load is reported by name and the next legacy
                            // pair is tried rather than skipping the feature.
                            let mut classifier = None;
                            for pair in classifier_pairs {
                                match vehicle::VehicleClassifier::load(
                                    &pair.tower,
                                    &pair.head,
                                    Device::Cpu,
                                ) {
                                    Ok(mut c) => {
                                        // A race album and a road album want
                                        // different abstain points; the head
                                        // carries one calibration per domain.
                                        c.set_domain(classifier_domain(
                                            &vision_settings.scan_profile,
                                        ));
                                        // The long tail lives in an optional
                                        // prototype index; a bad file must not
                                        // take the trained head down with it.
                                        // The index is embedded with the race
                                        // tower, so it only belongs to that
                                        // pair: the unified SigLIP tower is a
                                        // different embedding space, and the
                                        // frozen road tower is not the race
                                        // tower either. Never attach it to
                                        // either.
                                        if pair.kind == ClassifierKind::Race {
                                            if let Some(index) =
                                                models::find(models::VEHICLE_PROTOTYPES)
                                            {
                                                if let Err(e) = c.attach_prototypes(&index) {
                                                    run.report(format!(
                                                        "Prototype index is off: {e}"
                                                    ));
                                                }
                                            }
                                        }
                                        classifier = Some(LoadedClassifier {
                                            classifier: c,
                                            kind: pair.kind,
                                        });
                                        break;
                                    }
                                    Err(e) => {
                                        run.report(format!(
                                            "Vehicle classifier ({}) is off: {e}",
                                            pair.kind.label()
                                        ));
                                    }
                                }
                            }
                            while !stop.load(Ordering::Relaxed)
                                && !run.control.is_skipped(IDENTIFY_VISION)
                                && lock(failure).is_none()
                            {
                                let Some(frame) = frames.get(next.fetch_add(1, Ordering::Relaxed))
                                else {
                                    break;
                                };
                                if let Err(e) = run.vision_frame(
                                    &pending[frame.clone()],
                                    vision_settings,
                                    prompt_context,
                                    &mut readers,
                                    embedder.as_ref(),
                                    &mut classifier,
                                    lane,
                                    passes,
                                ) {
                                    // A Stop or a skip that lands inside the model
                                    // call is the run ending, not this frame
                                    // failing: the car stays unread.
                                    if stop.load(Ordering::Relaxed)
                                        || run.control.is_skipped(IDENTIFY_VISION)
                                    {
                                        break;
                                    }
                                    lock(failure).get_or_insert(e);
                                    if let Some(p) = progress.as_ref() {
                                        p.worker_failed(IDENTIFY_VISION, lane);
                                    }
                                    return;
                                }
                            }
                            if let Some(p) = progress.as_ref() {
                                p.idle(IDENTIFY_VISION, lane);
                            }
                        });
                    }
                });
                let failure = failure.into_inner().unwrap_or_else(|e| e.into_inner());
                if let Some(e) = failure {
                    if let Some(p) = &progress {
                        p.fail_stage(IDENTIFY_VISION, &e);
                    }
                    return Err(e);
                }
                if let Some(p) = &progress {
                    if control.is_skipped(IDENTIFY_VISION) {
                        p.skip_stage(IDENTIFY_VISION);
                    } else if !stop.load(Ordering::Relaxed) {
                        p.finish_stage(IDENTIFY_VISION);
                    }
                }
            } else if let Some(p) = &progress {
                p.skip_stage(IDENTIFY_VISION);
            }
            Ok(())
        };

        let stage_run: Result<()> = if parallel_run {
            let ocr_lane_offset = if vision_on { vision_workers } else { 0 };
            if ocr_on && vision_on {
                live.set_workers(vision_workers + workers);
            }
            let first_err: Mutex<Option<String>> = Mutex::new(None);
            let record_err = |res: Result<()>| {
                if let Err(e) = res {
                    lock(&first_err).get_or_insert(e);
                }
            };
            // The first stage to fail stops its siblings at their next unit
            // boundary: Decision and Vision must not keep spending GPU time or
            // cloud credit on an album whose run is already over.
            let abort_on_err = |res: Result<()>| -> Result<()> {
                if res.is_err() {
                    stop.store(true, Ordering::Relaxed);
                    control.wake_all();
                }
                res
            };
            if gpu_mode == crate::vram_fit::Mode::Concurrent {
                // Hardware can hold Decision and Vision together (e.g. LAN/cloud Vision or
                // ample VRAM): run OCR, Decision, and Vision all concurrently.
                std::thread::scope(|s| {
                    let h_ocr =
                        s.spawn(|| abort_on_err(run_ocr_stage(ocr_lane_offset, !vision_on)));
                    let h_dec = s.spawn(|| abort_on_err(run_decision_stage()));
                    let h_vis = s.spawn(|| abort_on_err(run_vision_stage(false, !ocr_on)));
                    record_err(
                        h_ocr
                            .join()
                            .unwrap_or_else(|_| Err("OCR thread panicked".into())),
                    );
                    record_err(
                        h_dec
                            .join()
                            .unwrap_or_else(|_| Err("Decision thread panicked".into())),
                    );
                    record_err(
                        h_vis
                            .join()
                            .unwrap_or_else(|_| Err("Vision thread panicked".into())),
                    );
                });
            } else {
                // Both local models compete for the same card: run CPU OCR concurrently
                // alongside the serial GPU sequence (in the user's configured relative order).
                let vision_first = stage_order.iter().position(|s| s == "vision").unwrap_or(2)
                    < stage_order
                        .iter()
                        .position(|s| s == "decision")
                        .unwrap_or(1);
                std::thread::scope(|s| {
                    let h_ocr =
                        s.spawn(|| abort_on_err(run_ocr_stage(ocr_lane_offset, !vision_on)));
                    let h_gpu = s.spawn(|| -> Result<()> {
                        let gpu_run = || -> Result<()> {
                            if vision_first {
                                crate::vram_fit::try_run_in_order(
                                    gpu_mode,
                                    stop,
                                    || run_vision_stage(false, !ocr_on),
                                    gpu_handoff,
                                    run_decision_stage,
                                )?;
                            } else {
                                crate::vram_fit::try_run_in_order(
                                    gpu_mode,
                                    stop,
                                    run_decision_stage,
                                    gpu_handoff,
                                    || run_vision_stage(false, !ocr_on),
                                )?;
                            }
                            Ok(())
                        };
                        abort_on_err(gpu_run())
                    });
                    record_err(
                        h_ocr
                            .join()
                            .unwrap_or_else(|_| Err("OCR thread panicked".into())),
                    );
                    record_err(
                        h_gpu
                            .join()
                            .unwrap_or_else(|_| Err("GPU stage thread panicked".into())),
                    );
                });
            }
            match first_err.into_inner().unwrap_or_else(|e| e.into_inner()) {
                Some(e) => Err(e),
                None => Ok(()),
            }
        } else {
            // Sequential execution in the user's configured stage order.
            let mut ran_gpu = false;
            let mut res = Ok(());
            for stage in &stage_order {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                match stage.as_str() {
                    "ocr" => {
                        live.set_workers(workers);
                        res = run_ocr_stage(0, true);
                    }
                    "decision" => {
                        if ran_gpu && gpu_mode == crate::vram_fit::Mode::Serial {
                            gpu_handoff();
                            if stop.load(Ordering::Relaxed) {
                                break;
                            }
                        }
                        res = run_decision_stage();
                        ran_gpu = true;
                    }
                    "vision" => {
                        if ran_gpu && gpu_mode == crate::vram_fit::Mode::Serial {
                            gpu_handoff();
                            if stop.load(Ordering::Relaxed) {
                                break;
                            }
                        }
                        res = run_vision_stage(true, true);
                        ran_gpu = true;
                    }
                    _ => {}
                }
                if res.is_err() {
                    break;
                }
            }
            res
        };
        if ocr_on || vision_on {
            let skipped = pending
                .len()
                .saturating_sub(run.saved.load(Ordering::Relaxed));
            lock(&d.worklog).set_identify_skipped(job, skipped);
        }
        if let Err(e) = stage_run {
            live.set_resume_stage(None);
            end.finish("error");
            return Err(e);
        }
        if stop.load(Ordering::Relaxed) {
            live.set_resume_stage(resume_stage_now());
            end.finish("stopped");
            return Ok(());
        }

        if !stop.load(Ordering::Relaxed) {
            if only_stage.is_none() {
                if let Some(p) = &progress {
                    p.begin_last_pass();
                }
                // Grouping is one whole-album pass: its pause and skip act at its
                // edge, before any burst is re-keyed.
                if control.is_skipped("group") {
                    if let Some(p) = &progress {
                        p.skip_stage("group");
                    }
                } else {
                    if let Some(p) = &progress {
                        p.phase("group");
                    }
                    if control.park_with("group", stop, progress.as_deref()) {
                        task.detail("Grouping similar vehicles");
                        crate::passes::consolidate(d, job, task)?;
                        task.detail("Finding re-shot frames");
                        crate::passes::near_duplicates(d, job, stop)?;
                    }
                }
                // The cross-album registry is not grouping: it is filled even when
                // the photographer kept the seed units.
                crate::catalog::seed(d, Some(job))?;
                // Groups are now known, so the keeper of each pass can be chosen
                // properly: the one-shot scan ends on this stage.
                if let Some(p) = &progress {
                    p.phase("pick");
                }
                // Moments were joined above, while the cars were read, so the pick ranks on them.
                task.detail("Picking keepers");
                pick_keepers_controlled(d, job, stop, &control)?;
                note_identify_stale(d, job, false);
            }
            end.finish("done");
        } else {
            live.set_resume_stage(resume_stage_now());
            end.finish("stopped");
        }
        Ok(())
    };
    launch(d, job, kind, move |d, stop, task| {
        d.as_reading(job, stop, lay_out, || read(d, stop, task))
    })
}

/// Pick keepers unless the photographer skipped the Pick stage. A skip leaves
/// every hand pick and every reviewed frame exactly as it is: the stage only
/// ever wrote suggestions. A pause takes effect before the pass starts.
fn pick_keepers_controlled(
    d: &Desktop,
    job: i64,
    stop: &AtomicBool,
    control: &crate::stage_control::StageControl,
) -> Result<()> {
    let progress = d.run_progress(job);
    if control.is_skipped("pick") {
        if let Some(p) = &progress {
            p.skip_stage("pick");
        }
        return Ok(());
    }
    if control.park_with("pick", stop, progress.as_deref()) {
        crate::passes::pick_keepers(d, job)?;
        if let Some(p) = &progress {
            p.finish_stage("pick");
        }
        d.recount_found(job);
    }
    Ok(())
}

/// Ends a live identify feed exactly once. The explicit paths say `done`,
/// `stopped` or `error`; an early `?` or a panic drops this as an error, so a
/// feed can never be left "running" and emitted forever.
struct LiveRun(Arc<IdentifyLive>);

impl LiveRun {
    fn finish(&mut self, state: &'static str) {
        self.0.finish(state);
    }
}

impl Drop for LiveRun {
    fn drop(&mut self) {
        if !self.0.finished() {
            self.0.finish("error");
        }
    }
}

/// The plate registry as `registry::fill` wants it: keyed by normalised plate.
fn known_vehicles(d: &Desktop) -> Result<HashMap<String, KnownVehicle>> {
    let mut known = HashMap::new();
    let data = rows(
        &lock(&d.db),
        "SELECT * FROM known_vehicles ORDER BY plate",
        [],
    )?;
    for v in &data {
        let text = |k: &str| v[k].as_str().map(str::to_owned);
        let row = registry::Row {
            plate: text("plate").unwrap_or_default(),
            make: text("make"),
            model: text("model"),
            colour: text("colour"),
            body_type: text("body_type"),
            team: text("team"),
            sponsors: text("sponsors"),
            race_number: text("race_number"),
        };
        known.insert(
            registry::normalise(Some(&row.plate)),
            KnownVehicle::from_row(&row),
        );
    }
    for v in &data {
        if let Some(vehicle) = known
            .get(&registry::normalise(v["plate"].as_str()))
            .cloned()
        {
            for alias in v["aliases"].as_str().unwrap_or_default().split(',') {
                let key = registry::normalise(Some(alias));
                if !key.is_empty() {
                    known.entry(key).or_insert_with(|| vehicle.clone());
                }
            }
        }
    }
    Ok(known)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{until, Lib, RateLimited};

    #[test]
    fn a_stage_switch_plans_only_the_stages_that_run() {
        let lib = Lib::new("stage-plan");
        let plan_now = || {
            let settings = settings(lib.d(), lib.job).unwrap();
            let off = vision_off(lib.d(), lib.job).unwrap();
            let control = lib.d().stage_control(lib.job);
            let lanes = settings.lanes();
            assert!(lanes.identifies(), "the test album identifies cars");
            stage_plan(&settings, off, None, &control)
        };
        // Everything on (today's default, and what an older album loads as).
        let all = plan_now();
        assert_eq!(
            all,
            StagePlan {
                ocr: true,
                decision: true,
                vision: true
            }
        );
        assert!(all.off_stages().is_empty());

        // OCR off: no OCR model is loaded and no OCR worker is planned, and
        // Vision reads with an empty pass instead of a stored number.
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {"identify_ocr": false}}),
        )
        .unwrap();
        let no_ocr = plan_now();
        assert!(!no_ocr.ocr && no_ocr.decision && no_ocr.vision);
        assert_eq!(no_ocr.off_stages(), vec![IDENTIFY_OCR]);

        // All three off: nothing to plan, and identify starts no empty job.
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {
                "identify_decision": false,
                "use_vlm": false,
            }}),
        )
        .unwrap();
        let nothing = plan_now();
        assert!(!nothing.any());
        assert_eq!(
            nothing.off_stages(),
            vec![IDENTIFY_OCR, IDENTIFY_DECISION, IDENTIFY_VISION]
        );
        let out = identify_stage(lib.d(), lib.job, None, false, "Identifying", None).unwrap();
        assert_eq!(out["skipped"], json!(true), "{out}");
        assert_eq!(out["operation"], Value::Null, "{out}");
        assert!(lock(&lib.d().operations).is_empty(), "no empty job runs");

        // A per-stage rerun of a stage that is off says so instead of
        // reporting a success that asked nothing.
        let err = identify_stage(
            lib.d(),
            lib.job,
            None,
            false,
            "Rerun identify",
            Some(IDENTIFY_OCR),
        )
        .unwrap_err();
        assert!(err.contains("OCR is off"), "{err}");
    }

    #[test]
    fn an_album_card_and_a_continue_name_only_the_stages_that_run() {
        let current = Settings::default();
        let on = stages_on(&current, None);
        assert_eq!(
            on,
            StagesOn {
                ocr: true,
                decision: true,
                vision: true
            }
        );
        assert!(on.off().is_empty());
        // The album's own switches beat the global ones; Vision follows the
        // global switch until the album chooses.
        let album = json!({"identify_ocr": false, "identify_decision": false, "vlm_inherit": 1})
            .to_string();
        let on = stages_on(&current, Some(&album));
        assert_eq!(on.off(), vec![IDENTIFY_OCR, IDENTIFY_DECISION]);
        let off_globally = Settings {
            use_vlm: false,
            ..Settings::default()
        };
        assert_eq!(stages_on(&off_globally, None).off(), vec![IDENTIFY_VISION]);
        let album_on = json!({"use_vlm": true, "vlm_inherit": 1}).to_string();
        assert!(
            stages_on(&off_globally, Some(&album_on)).vision,
            "an album's own choice beats the global one"
        );
    }

    #[test]
    fn the_pipeline_names_the_enabled_service_not_the_legacy_model() {
        let service = |id: &str, provider: &str, model: &str, enabled: bool| {
            conrod_core::settings::VlmService {
                id: id.into(),
                provider: provider.into(),
                model: model.into(),
                enabled,
                ..conrod_core::settings::VlmService::default()
            }
        };
        let settings = Settings {
            read_plates: false,
            read_numbers: false,
            read_text: false,
            use_vlm: true,
            vlm_provider: "ollama".into(),
            vlm_model: "qwen2.5vl:7b".into(),
            vlm_services: vec![
                service("off", "ollama", "qwen2.5vl:7b", false),
                service("on", "opencode-go", "glm-5.3-flash", true),
            ],
            ..Settings::default()
        };
        let (model, _) = vision_models(&settings);
        assert!(model.contains("glm-5.3-flash via opencode-go"), "{model}");
        assert!(!model.contains("qwen2.5vl"), "{model}");

        let all_off = Settings {
            vlm_services: vec![service("off", "ollama", "qwen2.5vl:7b", false)],
            ..settings
        };
        let (model, device) = vision_models(&all_off);
        assert_eq!(model, "no vision service");
        assert_eq!(device, "CPU");
    }

    /// The identify lane's pending query, with only the scope rule swapped.
    fn pending(db: &rusqlite::Connection, job: i64, scope: &str) -> Vec<i64> {
        let mut stmt = db
            .prepare(&format!(
                "SELECT d.id FROM detections d JOIN images i ON i.id=d.image_id WHERE i.job_id=? AND COALESCE(d.region_type,'vehicle')='vehicle' AND d.reviewed=0 AND COALESCE(i.copy_of,0)=0 AND {} ORDER BY d.id",
                identify_eligibility(scope)
            ))
            .unwrap();
        let ids = stmt
            .query_map([job], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        ids
    }

    #[test]
    fn keepers_are_the_suggested_pick_and_everything_takes_the_rest() {
        use crate::testkit::Lib;
        let lib = Lib::new("identify-scope");
        // One frame each, so a frame's pick and a detection's pick never
        // collide and the query's order is just the order they were seeded.
        let suggested = lib.detection(lib.frame("1.jpg", None), "vehicle", 0.9);
        let frame_pick = lib.detection(lib.frame("2.jpg", None), "vehicle", 0.9);
        let picked = lib.detection(lib.frame("3.jpg", None), "vehicle", 0.9);
        let starred = lib.detection(lib.frame("4.jpg", None), "vehicle", 0.9);
        let plain = lib.detection(lib.frame("5.jpg", None), "vehicle", 0.9);
        let culled = lib.detection(lib.frame("6.jpg", None), "vehicle", 0.2);
        let reviewed = lib.detection(lib.frame("7.jpg", None), "vehicle", 0.9);
        let bystander = lib.detection(lib.frame("8.jpg", None), "vehicle", 0.9);
        // The engine's suggested pick: on the detection or on its frame.
        lib.sql("UPDATE detections SET burst_pick=1 WHERE id=?", [suggested]);
        lib.sql(
            "UPDATE images SET burst_pick=1 WHERE id=(SELECT image_id FROM detections WHERE id=?)",
            [frame_pick],
        );
        // Hand choices: a pick on a frame with no burst is a keeper of its own,
        // a hand star alone is not.
        lib.sql(
            "UPDATE images SET picked=1 WHERE id=(SELECT image_id FROM detections WHERE id=?)",
            [picked],
        );
        lib.sql("UPDATE detections SET stars=5 WHERE id=?", [starred]);
        lib.sql(
            "UPDATE detections SET cull_reason='too blurred' WHERE id=?",
            [culled],
        );
        lib.sql("UPDATE detections SET reviewed=1 WHERE id=?", [reviewed]);
        lib.sql("UPDATE detections SET bystander=1 WHERE id=?", [bystander]);

        let query = |scope: &str| pending(&lib.db(), lib.job, scope);
        assert_eq!(
            query("keepers"),
            vec![suggested, frame_pick, picked],
            "a keeper is the engine's pick, plus a hand pick that is in no burst"
        );
        assert_eq!(
            query(" EVERYTHING "),
            vec![suggested, frame_pick, picked, starred, plain, culled],
            "everything takes every unreviewed subject, culled too, but never a bystander"
        );
        assert_eq!(
            query("nonsense"),
            query("keepers"),
            "an unknown word is keepers"
        );
    }

    #[test]
    fn the_command_scope_overrides_the_albums_setting_for_one_run() {
        use crate::testkit::Lib;
        let lib = Lib::new("identify-override");
        let plain = lib.detection(lib.frame("a.jpg", None), "vehicle", 0.9);
        let culled = lib.detection(lib.frame("b.jpg", None), "vehicle", 0.2);
        let suggested = lib.detection(lib.frame("c.jpg", None), "vehicle", 0.9);
        lib.sql("UPDATE detections SET burst_pick=1 WHERE id=?", [suggested]);
        lib.sql(
            "UPDATE detections SET cull_reason='too blurred' WHERE id=?",
            [culled],
        );

        // A new album carries the default: keepers.
        let album = crate::operations::settings(lib.d(), lib.job).unwrap();
        assert_eq!(album.identify_scope(), "keepers");
        let query = |scope: &str| pending(&lib.db(), lib.job, scope);
        assert_eq!(
            query(run_scope(&album.identify_scope, None)),
            vec![suggested],
            "with no argument the album's setting applies"
        );
        assert_eq!(
            query(run_scope(&album.identify_scope, Some("everything"))),
            vec![plain, culled, suggested],
            "the command's scope overrides keepers for this run"
        );

        // The other way round: an "everything" album, and an argument of
        // keepers narrows one run.
        lib.run(
            "update_job_settings",
            serde_json::json!({"jobId": lib.job, "patch": {"identify_scope": "everything"}}),
        )
        .unwrap();
        let album = crate::operations::settings(lib.d(), lib.job).unwrap();
        assert_eq!(album.identify_scope(), "everything");
        assert_eq!(
            query(run_scope(&album.identify_scope, None)),
            vec![plain, culled, suggested]
        );
        assert_eq!(
            query(run_scope(&album.identify_scope, Some("keepers"))),
            vec![suggested]
        );
    }

    #[test]
    fn a_hand_pick_takes_over_the_suggestion_for_its_burst() {
        use crate::testkit::Lib;
        let lib = Lib::new("identify-keeper-override");
        // One burst: A carries the engine's suggestion, B is its burstmate.
        let a = lib.frame("a.jpg", Some(7));
        let b = lib.frame("b.jpg", Some(7));
        let suggested = lib.detection(a, "vehicle", 0.9);
        let manual = lib.detection(b, "vehicle", 0.9);
        lib.sql("UPDATE detections SET burst_pick=1 WHERE id=?", [suggested]);
        let query = |scope: &str| pending(&lib.db(), lib.job, scope);
        assert_eq!(
            query("keepers"),
            vec![suggested],
            "with no hand pick the engine's suggestion is the keeper"
        );
        lib.sql("UPDATE images SET picked=1 WHERE id=?", [b]);
        assert_eq!(
            query("keepers"),
            vec![manual],
            "a hand pick on any frame of the burst replaces the suggestion"
        );
        assert_eq!(
            query("everything"),
            vec![suggested, manual],
            "everything still takes both frames"
        );
    }

    #[test]
    fn an_incremental_run_reads_only_the_subjects_nobody_has_read() {
        use crate::testkit::Lib;
        let lib = Lib::new("identify-only-new");
        let read = lib.detection(lib.frame("a.jpg", None), "vehicle", 0.9);
        let fresh = lib.detection(lib.frame("b.jpg", None), "vehicle", 0.9);
        lib.sql(
            "UPDATE detections SET attributes='{\"make\":\"BMW\"}',read_at=1 WHERE id=?",
            [read],
        );
        let only_new = |lib: &Lib| -> Vec<i64> {
            let db = lib.db();
            let mut stmt = db
                .prepare(
                    "SELECT d.id FROM detections d JOIN images i ON i.id=d.image_id \
                     WHERE i.job_id=? AND COALESCE(d.region_type,'vehicle')='vehicle' \
                     AND d.reviewed=0 AND d.read_at IS NULL ORDER BY d.id",
                )
                .unwrap();
            let ids = stmt
                .query_map([lib.job], |r| r.get(0))
                .unwrap()
                .map(|r| r.unwrap())
                .collect();
            ids
        };
        assert_eq!(
            only_new(&lib),
            vec![fresh],
            "the old reading is not read again"
        );

        // A full run reads every unaccepted subject, read or not.
        let db = lib.db();
        let mut stmt = db
            .prepare(
                "SELECT d.id FROM detections d JOIN images i ON i.id=d.image_id \
                 WHERE i.job_id=? AND COALESCE(d.region_type,'vehicle')='vehicle' \
                 AND d.reviewed=0 ORDER BY d.id",
            )
            .unwrap();
        let all: Vec<i64> = stmt
            .query_map([lib.job], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(all, vec![read, fresh]);
    }

    #[test]
    fn a_resume_counts_the_subjects_an_earlier_run_already_read() {
        use crate::testkit::Lib;
        let lib = Lib::new("identify-carried");
        // One subject read and numbered before, one read without numbers,
        // one still unread, and one unread whose numbers are already stored.
        let read_numbered = lib.detection(lib.frame("a.jpg", None), "vehicle", 0.9);
        let read_plain = lib.detection(lib.frame("b.jpg", None), "vehicle", 0.9);
        let _unread = lib.detection(lib.frame("c.jpg", None), "vehicle", 0.9);
        let stored_only = lib.detection(lib.frame("d.jpg", None), "vehicle", 0.9);
        lib.sql(
            "UPDATE detections SET read_at=1,attributes='{\"ocr_read\":true}' WHERE id=?",
            [read_numbered],
        );
        lib.sql("UPDATE detections SET read_at=1 WHERE id=?", [read_plain]);
        lib.sql(
            "UPDATE detections SET attributes='{\"ocr_read\":true}' WHERE id=?",
            [stored_only],
        );
        let everything = identify_eligibility("everything");
        let eligible = detections_count(lib.d(), lib.job, "vehicle", everything, "").unwrap();
        assert_eq!(eligible, 4);
        // Only the numbered subject the run will not visit counts for OCR:
        // the stored-but-unread one is visited, and counted as it goes.
        let ocr = detections_count(
            lib.d(),
            lib.job,
            "vehicle",
            everything,
            " AND d.read_at IS NOT NULL AND INSTR(COALESCE(d.attributes,''),'\"ocr_read\":true')>0",
        )
        .unwrap();
        assert_eq!(ocr, 1);
        // Naming is done for the two read subjects, whatever their numbers.
        let pending = rows(
            &lib.db(),
            &pending_detections("vehicle", everything, true),
            [lib.job],
        )
        .unwrap();
        assert_eq!(eligible - pending.len() as u64, 2);
    }

    #[test]
    fn beta_two_numbers_resume_at_naming_once_and_spare_finished_and_hand_readings() {
        let lib = Lib::new("identify-beta-two");
        let service = RateLimited::start();
        let car = one_car_for_vision(&lib, &service);
        let frame: i64 = lib.one("SELECT image_id FROM detections WHERE id=?", [car]);
        let second = lib.detection(frame, "vehicle", 0.9);
        let named = lib.detection(frame, "vehicle", 0.9);
        let reviewed = lib.detection(frame, "vehicle", 0.9);
        let manual = lib.detection(frame, "vehicle", 0.9);
        let hand = lib.detection(frame, "vehicle", 0.9);
        let final_pass = lib.detection(frame, "vehicle", 0.9);
        // Stop between the persisted number pass and naming, then simulate
        // beta 2 opening the file and stamping all the partial rows.
        lib.sql("UPDATE detections SET x1=8,y1=8,x2=56,y2=56,number='23',attributes='{\"race_number\":\"23\",\"ocr_read\":true,\"number_reader\":\"roundel\"}' WHERE image_id=?", [frame]);
        lib.sql(
            "UPDATE detections SET attributes='{\"make\":\"Ford\"}' WHERE id=?",
            [named],
        );
        lib.sql("UPDATE detections SET reviewed=1 WHERE id=?", [reviewed]);
        lib.sql(
            "UPDATE detections SET number_source='manual' WHERE id=?",
            [manual],
        );
        lib.sql(
            "UPDATE detections SET attributes='{\"ocr_read\":true,\"hand\":[\"team\"]}' WHERE id=?",
            [hand],
        );
        lib.sql(
            "UPDATE detections SET crop_path='crop.jpg' WHERE id=?",
            [final_pass],
        );
        lib.sql(
            "UPDATE detections SET read_at=123 WHERE id NOT IN (?,?)",
            [car, second],
        );
        identify(lib.d(), lib.job, Some("everything"), true).unwrap();
        lib.until_waiting();
        lib.run(
            "cancel_operation",
            json!({"key":format!("Identifying:{}",lib.job)}),
        )
        .unwrap();
        lib.wait_idle();
        assert_eq!(lib.task("Identifying")["state"], "cancelled");
        let asked_before = service.asked.load(Ordering::SeqCst);
        lib.sql(
            "UPDATE detections SET read_at=123 WHERE read_at IS NULL AND attributes IS NOT NULL",
            [],
        );
        lib.sql("UPDATE jobs SET status='done' WHERE id=?", [lib.job]);
        lib.sql(
            "DELETE FROM library_migrations WHERE name='beta2_ocr_read_v1'",
            [],
        );
        let next = lib.root.join("next-start");
        std::fs::create_dir_all(&next).unwrap();
        lib.sql(
            "VACUUM INTO ?",
            [next.join("conrod.db").to_string_lossy().as_ref()],
        );
        std::fs::copy(lib.root.join("settings.json"), next.join("settings.json")).unwrap();
        let opened = Desktop::open(next).unwrap();
        let pending = rows(
            &lock(&opened.db),
            &pending_detections("vehicle", EVERYTHING_ELIGIBLE, true),
            [lib.job],
        )
        .unwrap();
        assert_eq!(
            pending
                .iter()
                .map(|r| r["id"].as_i64().unwrap())
                .collect::<Vec<_>>(),
            [car, second]
        );
        assert!(pending
            .iter()
            .all(|r| stored_ocr_pass(r, "roundel").is_some()));
        service.limited.store(false, Ordering::SeqCst);
        opened
            .dispatch("stage_skip", json!({"jobId":lib.job,"stage":"group"}))
            .unwrap();
        identify(&opened, lib.job, Some("everything"), true).unwrap();
        until("naming finishes", || lock(&opened.operations).is_empty());
        assert_eq!(service.asked.load(Ordering::SeqCst) - asked_before, 2);
        for id in [car, second] {
            let attributes: String = lock(&opened.db)
                .query_row(
                    "SELECT attributes FROM detections WHERE id=? AND read_at IS NOT NULL",
                    [id],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(attributes.contains("Porsche"), "{attributes}");
        }
    }

    #[test]
    fn a_car_with_only_its_number_read_is_still_named_after_a_restart() {
        use crate::testkit::Lib;
        let lib = Lib::new("identify-half-read");
        // Conrod closed between the numbers and the naming: this is what the
        // number reading leaves behind.
        let half = lib.detection(lib.frame("a.jpg", None), "vehicle", 0.9);
        lib.sql(
            "UPDATE detections SET read_at=NULL,number='23',attributes='{\"race_number\":\"23\",\"ocr_read\":true}' WHERE id=?",
            [half],
        );
        // An album finished before `read_at` existed.
        let old = lib.detection(lib.frame("b.jpg", None), "vehicle", 0.9);
        lib.sql(
            "UPDATE detections SET read_at=NULL,attributes='{\"make\":\"Ford\"}' WHERE id=?",
            [old],
        );
        // A library is migrated once per file and process, so the next start
        // is played with a copy under a new path.
        let next = lib.root.join("next-start");
        std::fs::create_dir_all(&next).unwrap();
        lib.db()
            .execute(
                "VACUUM INTO ?",
                [next.join("conrod.db").to_string_lossy().as_ref()],
            )
            .unwrap();
        let opened = Desktop::open(next).unwrap();
        let pending = rows(
            &lock(&opened.db),
            &pending_detections("vehicle", identify_eligibility("everything"), true),
            [lib.job],
        )
        .unwrap();
        let ids: Vec<i64> = pending.iter().filter_map(|r| r["id"].as_i64()).collect();
        assert_eq!(ids, vec![half], "the half read car, and only that one");
    }

    #[test]
    fn a_hand_edited_car_is_never_offered_to_identify_again() {
        use crate::testkit::Lib;
        let lib = Lib::new("identify-hand-edited");
        let car = lib.detection(lib.frame("a.jpg", Some(1)), "vehicle", 0.9);
        lib.sql("UPDATE detections SET burst_pick=1 WHERE id=?", [car]);
        lib.run(
            "edit_detection",
            serde_json::json!({"detectionId": car, "make": "Hand"}),
        )
        .unwrap();
        let (read_at, reviewed): (Option<f64>, i64) = lib
            .db()
            .query_row(
                "SELECT read_at,reviewed FROM detections WHERE id=?",
                [car],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert!(
            read_at.is_some(),
            "a hand edit settles the box: it is not left unread"
        );
        assert_eq!(reviewed, 1);
        let offered = |only_new: bool| -> Vec<i64> {
            let db = lib.db();
            let mut stmt = db
                .prepare(&pending_detections(
                    "vehicle",
                    identify_eligibility("everything"),
                    only_new,
                ))
                .unwrap();
            stmt.query_map([lib.job], |r| r.get(0))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };
        assert!(
            offered(true).is_empty(),
            "an incremental run does not offer a car the person already settled"
        );
        assert!(
            offered(false).is_empty(),
            "nor does a full run: reviewed keeps the hand reading"
        );
        // A row an older build's hand edit left without `read_at` is still not
        // offered: `reviewed`, not `read_at`, is the settled-box test.
        lib.sql(
            "UPDATE detections SET read_at=NULL,reviewed=1 WHERE id=?",
            [car],
        );
        assert!(offered(false).is_empty(), "reviewed alone is enough");
        assert!(offered(true).is_empty());
        // A car found later is still offered.
        let fresh = lib.detection(lib.frame("b.jpg", Some(1)), "vehicle", 0.9);
        assert_eq!(offered(true), vec![fresh]);
    }

    #[test]
    fn an_identified_album_shows_its_readings_and_asks_only_for_new_cars() {
        use crate::testkit::Lib;
        let lib = Lib::new("identify-no-reask");
        // Two cars, both read long ago but not yet accepted: the album is identified.
        let a = lib.detection(lib.frame("a.jpg", None), "vehicle", 0.9);
        let b = lib.detection(lib.frame("b.jpg", None), "vehicle", 0.9);
        for id in [a, b] {
            lib.sql(
                "UPDATE detections SET attributes='{\"make\":\"BMW\"}',read_at=1700000000,burst_pick=1 WHERE id=?",
                [id],
            );
        }
        // The review payload must carry `read_at`, or the screen cannot tell that
        // these were read and keeps asking to identify them again.
        let review = lib
            .run("review", serde_json::json!({"jobId": lib.job}))
            .unwrap();
        for d in review["detections"].as_array().unwrap() {
            assert!(
                d["read_at"].as_f64().is_some(),
                "a read subject carries read_at: {d}"
            );
        }
        // Nothing is pending: an incremental run reads no subject again.
        let pending = |lib: &Lib| -> Vec<i64> {
            let db = lib.db();
            let mut stmt = db
                .prepare(
                    "SELECT d.id FROM detections d JOIN images i ON i.id=d.image_id \
                     WHERE i.job_id=? AND COALESCE(d.region_type,'vehicle')='vehicle' \
                     AND d.reviewed=0 AND d.read_at IS NULL ORDER BY d.id",
                )
                .unwrap();
            stmt.query_map([lib.job], |r| r.get(0))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };
        assert!(
            pending(&lib).is_empty(),
            "an identified album asks for nothing"
        );

        // A new car turns up: only it is offered, and the payload leaves it unread.
        let fresh = lib.detection(lib.frame("c.jpg", None), "vehicle", 0.9);
        lib.sql("UPDATE detections SET burst_pick=1 WHERE id=?", [fresh]);
        assert_eq!(pending(&lib), vec![fresh], "only the new car is pending");
        let review = lib
            .run("review", serde_json::json!({"jobId": lib.job}))
            .unwrap();
        let new = review["detections"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["id"].as_i64() == Some(fresh))
            .unwrap();
        assert!(new["read_at"].is_null(), "the new car has not been read");
    }

    #[test]
    fn skipping_identify_marks_the_unread_subjects_read_and_keeps_the_readings() {
        use crate::testkit::Lib;
        let lib = Lib::new("skip-identify");
        let read = lib.detection(lib.frame("a.jpg", None), "vehicle", 0.9);
        let unread = lib.detection(lib.frame("b.jpg", None), "vehicle", 0.9);
        lib.sql(
            "UPDATE detections SET attributes='{\"make\":\"BMW\"}',read_at=1 WHERE id=?",
            [read],
        );
        lib.sql(
            "UPDATE jobs SET settings_json=json_set(settings_json,'$.native_identify_stale',1) WHERE id=?",
            [lib.job],
        );

        let out = lib
            .run("skip_identify", serde_json::json!({"jobId": lib.job}))
            .unwrap();
        assert_eq!(out, serde_json::json!({"ok": true, "skipped": 1}));
        let (attributes, read_at): (Option<String>, Option<f64>) = lib
            .db()
            .query_row(
                "SELECT attributes,read_at FROM detections WHERE id=?",
                [unread],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert!(attributes.is_none(), "skipping invents no reading");
        assert!(
            read_at.is_some(),
            "but the album no longer asks to identify it"
        );
        let kept: String = lib.one("SELECT attributes FROM detections WHERE id=?", [read]);
        assert_eq!(
            kept, "{\"make\":\"BMW\"}",
            "an existing reading is untouched"
        );
        let stale: Option<bool> = lib
            .db()
            .query_row(
                "SELECT json_extract(settings_json,'$.native_identify_stale') FROM jobs WHERE id=?",
                [lib.job],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stale, None, "skip clears the stale note");
    }
    #[test]
    fn accepting_a_type_suggestion_mid_run_reaches_vision_resolution() {
        use crate::testkit::Lib;
        let lib = Lib::new("mid-run-accept-type");
        lib.sql(
            "UPDATE jobs SET settings_json='{\"scan_profile\":\"auto\"}', shoot_type_suggested='sport-rodeo', shoot_type_confidence=0.88 WHERE id=?",
            [lib.job],
        );
        // Snapshot the album settings as identify_stage does when it launches,
        // before OCR or Decision runs.
        let started_settings = settings(lib.d(), lib.job).unwrap();
        let (before, ctx_before) = resolved_vision_settings(lib.d(), lib.job, &started_settings);
        assert_eq!(before.scan_profile, "auto");
        assert_eq!(ctx_before, None);

        // Photographer accepts the suggestion mid-run (after Decision, before
        // Vision resolves its settings).
        let out = lib
            .run(
                "accept_type_suggestion",
                json!({"jobId": lib.job, "type": "sport-rodeo"}),
            )
            .unwrap();
        assert_eq!(out["accepted"], true);

        // Vision resolves freshly against the same run-start settings and sees
        // the accepted preset and its prompt guidance immediately.
        let (after, ctx_after) = resolved_vision_settings(lib.d(), lib.job, &started_settings);
        assert_eq!(after.scan_profile, "sport-rodeo");
        assert_eq!(ctx_after, Some(ShootPreset::SportRodeo.prompt_context()));
        assert!(identify_setting_key("identify_decision"));
    }

    #[test]
    fn an_unread_subject_with_a_stored_ocr_pass_resumes_at_naming() {
        let row = |attributes: Value| json!({"attributes": attributes});
        assert!(stored_ocr_pass(&row(Value::Null), "pp-ocr").is_none());
        assert!(stored_ocr_pass(&row(json!("")), "pp-ocr").is_none());
        assert!(stored_ocr_pass(&row(json!("{}")), "pp-ocr").is_none());
        assert!(stored_ocr_pass(&row(json!("null")), "pp-ocr").is_none());
        let pass = stored_ocr_pass(
            &row(json!(
                "{\"race_number\":\"12\",\"number_source\":\"ocr\",\"number_conf\":0.9,\"ocr_read\":true}"
            )),
            "pp-ocr",
        )
        .expect("a stored OCR reading is handed to naming");
        assert_eq!(pass.analysis.race_number.as_deref(), Some("12"));
        assert_eq!(pass.analysis.number_source.as_deref(), Some("ocr"));
        // A detector's own `attributes` (legacy face reads) are not an OCR pass.
        assert!(stored_ocr_pass(&row(json!("{\"eyes_open\":[0.9,0.8]}")), "pp-ocr").is_none());
        assert!(stored_ocr_pass(
            &row(json!("{\"race_number\":\"12\",\"ocr_read\":false}")),
            "pp-ocr"
        )
        .is_none());

        // A pass written by the other number reader is re-read, not resumed:
        // the marker the OCR stage stamps decides, and a pre-marker row
        // counts only for the legacy reader.
        let roundel_row = row(json!(
            "{\"race_number\":\"12\",\"number_source\":\"roundel-v5\",\"number_conf\":0.9,\"ocr_read\":true,\"number_reader\":\"roundel\"}"
        ));
        let pass =
            stored_ocr_pass(&roundel_row, "roundel").expect("a Roundel pass resumes under Roundel");
        assert_eq!(pass.ocr_reading.number.as_deref(), Some("12"));
        assert_eq!(pass.ocr_reading.source, "roundel-v5");
        assert!(stored_ocr_pass(&roundel_row, "pp-ocr").is_none());
        let legacy_row = row(json!(
            "{\"race_number\":\"12\",\"number_source\":\"ocr\",\"number_conf\":0.9,\"ocr_read\":true}"
        ));
        assert!(stored_ocr_pass(&legacy_row, "roundel").is_none());
        assert!(stored_ocr_pass(&legacy_row, "pp-ocr").is_some());
    }

    fn class_prediction(make: &str, model: &str) -> vehicle::Prediction {
        vehicle::Prediction {
            class_id: format!("{make}.{model}"),
            kind: "car".into(),
            make: make.into(),
            model: model.into(),
            generation: Some("FG".into()),
            label: format!("{make} {model} FG"),
            confidence: 0.91,
            raw_confidence: 0.94,
        }
    }

    #[test]
    fn each_shoot_type_picks_its_own_classifier_calibration() {
        assert_eq!(classifier_domain("motorsport"), "motorsport");
        assert_eq!(classifier_domain("motorsport-meet"), "meet");
        assert_eq!(classifier_domain("auto"), "road");
        assert_eq!(classifier_domain("portrait"), "road");
        assert_eq!(classifier_domain("heavy-vehicle"), "road");
        // Both meet presets are meets, not races; a bike on a road circuit
        // is still motorsport, and dealership/heavy albums read as road.
        assert_eq!(classifier_domain("motorsport-bike-meet"), "meet");
        assert_eq!(classifier_domain("motorsport-bike-road"), "motorsport");
        assert_eq!(classifier_domain("motorsport-track"), "motorsport");
        assert_eq!(classifier_domain("auto-dealer"), "road");
        assert_eq!(classifier_domain("mix"), "road");
        assert_eq!(classifier_domain(" Motorsport-Meet "), "meet");
    }

    fn pair(tag: &str) -> (PathBuf, PathBuf) {
        (
            PathBuf::from(format!("{tag}-tower.onnx")),
            PathBuf::from(format!("{tag}-head.json")),
        )
    }

    fn kinds(candidates: &[ClassifierPair]) -> Vec<ClassifierKind> {
        candidates.iter().map(|p| p.kind).collect()
    }

    #[test]
    fn the_complete_unified_pair_is_first_for_every_vehicle_profile() {
        use ClassifierKind::*;
        for profile in [
            "motorsport",
            "motorsport-meet",
            "motorsport-bike-meet",
            "motorsport-bike-road",
            "auto-dealer",
            "heavy-vehicle",
            "auto",
            "mix",
        ] {
            let got = classifier_candidates(
                profile,
                Some(pair("unified")),
                Some(pair("race")),
                Some(pair("road")),
            );
            assert_eq!(got[0].kind, Unified, "{profile}");
            assert_eq!(
                got[0].tower,
                PathBuf::from("unified-tower.onnx"),
                "{profile}"
            );
            assert_eq!(got[0].head, PathBuf::from("unified-head.json"), "{profile}");
        }
        // Only the unified pair earns the right to displace a vision read.
        assert!(Unified.prefers_over_vlm());
        assert!(!Race.prefers_over_vlm());
        assert!(!Road.prefers_over_vlm());
    }

    #[test]
    fn without_the_unified_pair_the_legacy_order_is_unchanged() {
        use ClassifierKind::*;
        // Motorsport (meets included): race pair first, road behind it.
        for profile in ["motorsport", "motorsport-meet", "motorsport-bike-meet"] {
            assert_eq!(
                kinds(&classifier_candidates(
                    profile,
                    None,
                    Some(pair("race")),
                    Some(pair("road"))
                )),
                vec![Race, Road],
                "{profile}"
            );
        }
        // Everything else: the road pair only, race never consulted.
        for profile in ["auto-dealer", "auto", "heavy-vehicle", "portrait"] {
            assert_eq!(
                kinds(&classifier_candidates(
                    profile,
                    None,
                    Some(pair("race")),
                    Some(pair("road"))
                )),
                vec![Road],
                "{profile}"
            );
        }
        // Nothing complete on disk: nothing to load, and no half pair.
        assert!(classifier_candidates("motorsport", None, None, None).is_empty());
        assert_eq!(
            kinds(&classifier_candidates(
                "motorsport",
                Some(pair("unified")),
                None,
                None
            )),
            vec![Unified]
        );
    }

    #[test]
    fn a_blank_reading_takes_the_classifier_and_keeps_the_class_evidence() {
        let mut attrs = Map::new();
        apply_classifier_pref(&mut attrs, &class_prediction("Ford", "Falcon"), false);
        assert_eq!(attrs["make"], "Ford");
        assert_eq!(attrs["model"], "Falcon");
        assert_eq!(attrs["make_source"], "classifier");
        assert_eq!(attrs["class_label"], "Ford Falcon FG");
        assert_eq!(attrs["class_generation"], "FG");
        assert_eq!(attrs["class_conf"], 0.91);
    }

    #[test]
    fn a_read_make_and_model_are_never_overwritten() {
        let mut attrs = Map::new();
        attrs.insert("make".into(), json!("Holden"));
        attrs.insert("model".into(), json!("Commodore"));
        apply_classifier_pref(&mut attrs, &class_prediction("Ford", "Falcon"), false);
        assert_eq!(attrs["make"], "Holden");
        assert_eq!(attrs["model"], "Commodore");
        assert_eq!(attrs["class_model"], "Falcon");
        assert!(attrs.get("model_source").is_none());
    }

    #[test]
    fn a_matching_make_fills_its_blank_model_and_a_conflicting_one_does_not() {
        let mut same = Map::new();
        same.insert("make".into(), json!("ford"));
        apply_classifier_pref(&mut same, &class_prediction("Ford", "Falcon"), false);
        assert_eq!(same["model"], "Falcon");
        let mut other = Map::new();
        other.insert("make".into(), json!("Holden"));
        apply_classifier_pref(&mut other, &class_prediction("Ford", "Falcon"), false);
        assert!(other.get("model").is_none());
    }

    #[test]
    fn the_unified_answer_displaces_the_vision_make_and_model_only() {
        let mut attrs: Map<String, Value> = serde_json::from_value(json!({
            "make": "Holden", "model": "Commodore",
            "plate": "ABC123", "colour": "red", "race_number": "7",
            "team": "Team X", "description": "a red car", "vlm_conf": 0.9
        }))
        .unwrap();
        apply_classifier_pref(&mut attrs, &class_prediction("Ford", "Falcon"), true);
        assert_eq!(attrs["make"], "Ford");
        assert_eq!(attrs["model"], "Falcon");
        assert_eq!(attrs["make_source"], "classifier");
        assert_eq!(attrs["model_source"], "classifier");
        // The displaced vision reading is kept, not lost.
        assert_eq!(attrs["read_make"], "Holden");
        assert_eq!(attrs["read_model"], "Commodore");
        // Everything the vision model alone read stays exactly as read.
        assert_eq!(attrs["plate"], "ABC123");
        assert_eq!(attrs["colour"], "red");
        assert_eq!(attrs["race_number"], "7");
        assert_eq!(attrs["team"], "Team X");
        assert_eq!(attrs["description"], "a red car");
        assert_eq!(attrs["vlm_conf"], 0.9);
        // And the class evidence is still recorded beside the reading.
        assert_eq!(attrs["class_label"], "Ford Falcon FG");
        assert_eq!(attrs["class_make"], "Ford");
    }

    #[test]
    fn the_unified_answer_never_displaces_a_hand_edit_or_an_entry() {
        // Entry list confirmed the car: its make/model stand, however
        // strongly the classifier disagrees.
        let mut entry: Map<String, Value> = serde_json::from_value(json!({
            "make": "Toyota", "model": "GR Supra", "entry": "confirmed"
        }))
        .unwrap();
        apply_classifier_pref(&mut entry, &class_prediction("Ford", "Falcon"), true);
        assert_eq!(entry["make"], "Toyota");
        assert_eq!(entry["model"], "GR Supra");
        assert!(entry.get("read_make").is_none());
        assert_eq!(entry["class_make"], "Ford", "the class is still evidence");

        // A hand-typed make stands, and a model from a different make is
        // not put under it.
        let mut hand: Map<String, Value> = serde_json::from_value(json!({
            "make": "Holden", "model": "Commodore", "hand": ["make"]
        }))
        .unwrap();
        apply_classifier_pref(&mut hand, &class_prediction("Ford", "Falcon"), true);
        assert_eq!(hand["make"], "Holden");
        assert_eq!(hand["model"], "Commodore");
        assert!(hand.get("make_source").is_none());

        // A hand-typed (manual) model stands even when the makes agree.
        let mut manual: Map<String, Value> = serde_json::from_value(json!({
            "make": "Ford", "model": "Focus", "model_evidence": "manual"
        }))
        .unwrap();
        apply_classifier_pref(&mut manual, &class_prediction("Ford", "Falcon"), true);
        assert_eq!(manual["make"], "Ford");
        assert_eq!(manual["model"], "Focus");
        assert!(manual.get("model_source").is_none());
        assert_eq!(manual["class_model"], "Falcon");
    }

    #[test]
    fn a_classifier_model_is_not_left_marked_as_a_design_suggestion() {
        let mut attrs: Map<String, Value> = serde_json::from_value(json!({
            "make": "Holden", "model": "Commodore",
            "model_evidence": "design", "model_suggested": true,
            "vlm_conf": 0.42
        }))
        .unwrap();
        apply_classifier_pref(&mut attrs, &class_prediction("Ford", "Falcon"), true);
        assert_eq!(attrs["model"], "Falcon");
        assert_eq!(attrs["model_evidence"], "classifier");
        assert_eq!(attrs["model_suggested"], false);
        assert_eq!(attrs["read_model_evidence"], "design");
        assert_eq!(attrs["read_model_suggested"], true);
        assert_eq!(attrs["vlm_conf"], 0.42);

        // If the vision model gave no model, only the new evidence is stored.
        let mut blank: Map<String, Value> = serde_json::from_value(json!({
            "make": "Ford", "model_suggested": true
        }))
        .unwrap();
        apply_classifier_pref(&mut blank, &class_prediction("Ford", "Falcon"), true);
        assert_eq!(blank["model"], "Falcon");
        assert_eq!(blank["model_evidence"], "classifier");
        assert_eq!(blank["model_suggested"], false);
        assert!(blank.get("read_model_suggested").is_none());
    }

    #[test]
    fn the_unified_answer_fills_blanks_and_keeps_agreeing_reads() {
        // No vision reading: the classifier fills both fields.
        let mut blank = Map::new();
        apply_classifier_pref(&mut blank, &class_prediction("Ford", "Falcon"), true);
        assert_eq!(blank["make"], "Ford");
        assert_eq!(blank["model"], "Falcon");
        assert!(blank.get("read_make").is_none(), "nothing was displaced");

        // Same reading (case aside): nothing displaced, nothing saved.
        let mut same: Map<String, Value> =
            serde_json::from_value(json!({"make": "ford", "model": "falcon"})).unwrap();
        apply_classifier_pref(&mut same, &class_prediction("Ford", "Falcon"), true);
        assert_eq!(same["make"], "ford");
        assert!(same.get("read_make").is_none());
        assert!(same.get("make_source").is_none());

        // A blank model under a displaced make still gets the classifier's.
        let mut no_model: Map<String, Value> =
            serde_json::from_value(json!({"make": "Holden"})).unwrap();
        apply_classifier_pref(&mut no_model, &class_prediction("Ford", "Falcon"), true);
        assert_eq!(no_model["make"], "Ford");
        assert_eq!(no_model["model"], "Falcon");
        assert_eq!(no_model["read_make"], "Holden");
    }

    #[test]
    fn every_vision_worker_reads_through_the_stages_one_client() {
        let client = Some(Arc::new(vlm::VlmClient::new(Arc::new(
            vlm::RealClock::default(),
        ))));
        let settings = Settings::default();
        let first = load_vision_readers(&settings, &client).vlm.unwrap().0;
        let second = load_vision_readers(&settings, &client).vlm.unwrap().0;
        assert!(Arc::ptr_eq(&first, &second));
        assert!(load_vision_readers(&settings, &None).vlm.is_none());
    }

    /// An album with one car, read by the vision model alone through `service`.
    fn one_car_for_vision(lib: &Lib, service: &RateLimited) -> i64 {
        let frame = lib.frame("car.jpg", None);
        let car = lib.detection(frame, "vehicle", 0.9);
        lib.sql(
            "UPDATE detections SET x1=8,y1=8,x2=56,y2=56 WHERE id=?",
            [car],
        );
        let picture = Rgb {
            width: 64,
            height: 64,
            data: vec![128; 64 * 64 * 3],
        };
        crate::desktop::save_jpeg(&picture, &lib.root.join("car.jpg")).unwrap();
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {
                "use_vlm": true,
                "vlm_inherit": 1,
                "identify_ocr": false,
                "identify_decision": false,
                "group_vehicles": false,
                "use_vehicle_classifier": false,
                "read_plates": false,
                "read_text": false,
                "read_numbers": false,
                "identify_scope": "everything",
            }}),
        )
        .unwrap();
        service.serve(lib);
        car
    }

    fn unread(lib: &Lib, car: i64) -> bool {
        let (read_at, attributes): (Option<f64>, Option<String>) = lib
            .db()
            .query_row(
                "SELECT read_at,attributes FROM detections WHERE id=?",
                [car],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        read_at.is_none() && attributes.is_none()
    }

    #[test]
    fn everything_reads_culls_and_prior_rejects_but_never_bystanders() {
        let lib = Lib::new("identify-rejects");
        let service = RateLimited::start();
        service.limited.store(false, Ordering::SeqCst);
        let car = one_car_for_vision(&lib, &service);
        let frame: i64 = lib.one("SELECT image_id FROM detections WHERE id=?", [car]);
        let rejected = lib.detection(frame, "vehicle", 0.9);
        let bystander = lib.detection(frame, "vehicle", 0.9);
        lib.sql("UPDATE detections SET cull_reason='blur' WHERE id=?", [car]);
        lib.sql(
            "UPDATE detections SET rejected=1,x1=8,y1=8,x2=56,y2=56 WHERE id=?",
            [rejected],
        );
        lib.sql("UPDATE detections SET bystander=1 WHERE id=?", [bystander]);
        lib.sql("UPDATE images SET burst_pick=1 WHERE id=?", [frame]);
        assert!(pending(&lib.db(), lib.job, "keepers").is_empty());
        assert_eq!(pending(&lib.db(), lib.job, "everything"), [car, rejected]);
        lib.run("stage_skip", json!({"jobId": lib.job, "stage": "group"}))
            .unwrap();
        lib.run(
            "identify",
            json!({"jobId": lib.job,"scope":"everything","onlyNew":true}),
        )
        .unwrap();
        lib.wait_idle();
        assert_eq!(service.asked.load(Ordering::SeqCst), 2);
        assert!(unread(&lib, bystander));
        assert_eq!(
            lib.one::<i64>(
                "SELECT count(*) FROM detections WHERE image_id=? AND read_at IS NOT NULL",
                [frame]
            ),
            2
        );
    }

    #[test]
    fn everything_honours_a_new_reject_on_either_the_photo_or_the_car() {
        let lib = Lib::new("identify-live-reject");
        let frame = lib.frame("car.jpg", None);
        let car = lib.detection(frame, "vehicle", 0.9);
        let select = || {
            rows(
                &lib.db(),
                &pending_detections("vehicle", EVERYTHING_ELIGIBLE, true),
                [lib.job],
            )
            .unwrap()
            .remove(0)
        };
        let wanted = |row: &Value| still_wanted(&lib.db(), row, true).unwrap();
        let initial = select();
        lib.sql("UPDATE images SET rejected=1 WHERE id=?", [frame]);
        assert!(!wanted(&initial));
        let prior_frame = select();
        assert!(wanted(&prior_frame));
        lib.sql("UPDATE detections SET rejected=1 WHERE id=?", [car]);
        assert!(!wanted(&prior_frame));
        assert!(wanted(&select()));
        lib.sql("UPDATE images SET rejected=0 WHERE id=?", [frame]);
        let prior_car = select();
        assert!(wanted(&prior_car));
        lib.sql("UPDATE images SET rejected=1 WHERE id=?", [frame]);
        assert!(!wanted(&prior_car));
    }

    #[test]
    fn skipping_naming_reports_the_unread_car_on_the_scan_page() {
        let lib = Lib::new("identify-new-reject");
        let service = RateLimited::start();
        let car = one_car_for_vision(&lib, &service);
        lib.run("stage_skip", json!({"jobId": lib.job, "stage": "group"}))
            .unwrap();
        lib.run("identify", json!({"jobId": lib.job})).unwrap();
        lib.until_waiting();
        lib.run(
            "stage_skip",
            json!({"jobId": lib.job, "stage": IDENTIFY_VISION}),
        )
        .unwrap();
        lib.wait_idle();
        assert!(unread(&lib, car));
        assert_eq!(lib.d().scan_status(lib.job).unwrap()["identify_skipped"], 1);
    }

    #[test]
    fn stop_ends_a_wait_for_a_rate_limit_and_the_car_is_read_on_the_next_run() {
        let lib = Lib::new("identify-wait-stop");
        let service = RateLimited::start();
        let car = one_car_for_vision(&lib, &service);
        lib.run("identify", json!({"jobId": lib.job})).unwrap();
        let progress = lib.until_waiting();
        let seen = progress.snapshot();
        let waiting = seen.waiting.expect("it says what it waits for");
        assert_eq!(waiting.service, "OpenCode");
        assert_eq!(waiting.reason, "slow_down");
        let in_s = waiting.until - crate::now();
        assert!((3590.0..=3601.0).contains(&in_s), "{in_s}");
        assert_eq!(seen.state, "running");
        let key = format!("Identifying:{}", lib.job);
        assert!(
            lock(&lib.d().operations).contains_key(&key),
            "still waiting"
        );

        let pressed = Instant::now();
        lib.run("cancel_operation", json!({"key": key})).unwrap();
        until("Stop ends the run", || lock(&lib.d().operations).is_empty());
        assert!(
            pressed.elapsed() < Duration::from_secs(3),
            "{:?}",
            pressed.elapsed()
        );

        assert!(unread(&lib, car), "a car Stop ended stays unread");
        assert_eq!(service.asked.load(Ordering::SeqCst), 1);
        assert_eq!(lib.task("Identifying")["state"], "cancelled");
        let live = lib.d().identify_live().unwrap().snapshot();
        assert_eq!(live["state"], "stopped");
        assert_eq!(live["errors"], json!([]), "not shown as a failure");
        let ended = progress.snapshot();
        assert_eq!(ended.state, "stopped");
        assert_eq!(ended.waiting, None, "a wait never outlives the run");

        service.limited.store(false, Ordering::SeqCst);
        lib.run("identify", json!({"jobId": lib.job})).unwrap();
        lib.wait_idle();
        let (read_at, attributes): (Option<f64>, String) = lib
            .db()
            .query_row(
                "SELECT read_at,attributes FROM detections WHERE id=?",
                [car],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert!(read_at.is_some());
        assert!(attributes.contains("Porsche"), "{attributes}");
    }

    #[test]
    fn skipping_vision_ends_the_wait_without_failing_the_stage() {
        let lib = Lib::new("identify-wait-skip");
        let service = RateLimited::start();
        let car = one_car_for_vision(&lib, &service);
        // The grouping that follows needs a model this test does not have.
        lib.run("stage_skip", json!({"jobId": lib.job, "stage": "group"}))
            .unwrap();
        lib.run("identify", json!({"jobId": lib.job})).unwrap();
        let progress = lib.until_waiting();

        let pressed = Instant::now();
        lib.run(
            "stage_skip",
            json!({"jobId": lib.job, "stage": IDENTIFY_VISION}),
        )
        .unwrap();
        until("the skip ends the stage", || {
            lock(&lib.d().operations).is_empty()
        });
        assert!(pressed.elapsed() < Duration::from_secs(3));
        assert!(unread(&lib, car));
        let task = lib.task("Identifying");
        assert_ne!(task["state"], "failed", "{task}");
        let live = lib.d().identify_live().unwrap().snapshot();
        assert_eq!(live["errors"], json!([]));
        assert_eq!(
            progress.snapshot().waiting,
            None,
            "a skipped stage waits for nothing"
        );
    }
}
