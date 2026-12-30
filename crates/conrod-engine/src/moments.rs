//! The moment lane: ask the album's judge what is clearly visible in each
//! keeper frame (and, for a judge that can say, which frame of a burst is the
//! peak), and store it on the frame. Ranking reads it back in `passes`.
//!
//! A failed or missing answer leaves the frame as it was: no moment, no
//! demotion, and the scan never waits on it.

use crate::desktop::{rows, Desktop, Result};
use crate::identify_live::{IdentifyLive, MOMENTS_PHASE, PEAKS_PHASE};
use crate::progress::Progress;
use crate::stage_control::StageControl;
use crate::worklog::Kind;
use crate::{err, lock};
use conrod_core::decision::{peak_frame, InProcess};
use conrod_core::moments::{Moment, MomentReading, MomentVerdict};
use conrod_core::profile::{Lanes, ShootPreset};
use conrod_core::progress::IDENTIFY_DECISION;
use conrod_core::settings::{self, Settings};
use conrod_io::moments::{judge_for, MomentJudge};
use conrod_io::{settings::Settings as IoSettings, vlm};
use conrod_vision::imageops::Rgb;
use rusqlite::params;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

/// Frames of one burst the type round asks about: enough to see the action
/// without asking about the whole burst.
const TYPE_FRAMES_PER_BURST: usize = 3;
/// Frames of the album the `auto` type question sees, spread evenly.
const TYPE_SAMPLE: usize = 8;
/// The concrete v4 shoot groups an `auto` album can be told it fits, in the
/// order the vocabulary lists them. A suggestion only; the photographer still
/// accepts it, and it opens [`suggested_preset`]'s preset when they do.
const TYPE_CHOICES: [(&str, &str); 24] = [
    (
        "motorsport-car",
        "Car racing, track day, rally, drift, drag or burnouts: competition cars in action",
    ),
    (
        "motorsport-bike",
        "Motorcycle racing, motocross, track day or stunt riding: bikes and riders in action",
    ),
    (
        "motorsport-meet",
        "A car or bike meet, show or dealership lot: parked and posed vehicles",
    ),
    (
        "aviation",
        "Aviation or an airshow: aircraft in flight, taxiing or on static display",
    ),
    (
        "rail",
        "Trains and railways: locomotives, passenger rolling stock or freight consists",
    ),
    (
        "maritime",
        "Maritime and ships: commercial vessels, yachts, ferries or naval craft on water",
    ),
    (
        "heavy-vehicle",
        "Buses, coaches, commercial trucks or heavy working machinery",
    ),
    (
        "sport-field",
        "Field sports: football, rugby, cricket, hockey or baseball on grass or turf",
    ),
    (
        "sport-court",
        "Court sports: basketball, tennis, volleyball, netball or badminton",
    ),
    (
        "sport-cycling",
        "Cycling: road racing, criterium, track, gravel or mountain biking",
    ),
    (
        "sport-action",
        "Action sports: surfing, skateboarding, snowboarding, skiing or BMX",
    ),
    (
        "sport-rodeo",
        "A rodeo: riders on bucking bulls or broncs, and roping events",
    ),
    (
        "sport-equestrian",
        "Equestrian: horses and riders over fences, dressage or flat racing",
    ),
    (
        "wildlife-birds",
        "Wild birds: birds in flight, perched or hunting in nature",
    ),
    (
        "wildlife-mammals",
        "Wild mammals: wild land or marine mammals in their natural habitat",
    ),
    (
        "portrait-pets",
        "Pets: dogs, cats and domestic animals at home or outdoors",
    ),
    (
        "wedding",
        "A wedding: the couple, ceremony, vows and reception guests",
    ),
    (
        "portrait",
        "A portrait session: individuals, couples or groups posed for the camera",
    ),
    (
        "event",
        "An event or party: conferences, shows, parades, crowds and celebrations",
    ),
    (
        "concert",
        "A concert or gig: performers, musicians and stage lighting",
    ),
    (
        "landscape",
        "Landscape or property: scenic vistas, horizons, architecture and rooms",
    ),
    (
        "astro",
        "Astrophotography: Milky Way, aurora, star trails, meteors, moon or deep sky",
    ),
    (
        "street",
        "Street photography: candid urban scenes, passers-by, shadows and reflections",
    ),
    (
        "nature-macro",
        "Nature macro: close-up insects, flowers, dew droplets and small natural textures",
    ),
];

/// The preset an `auto` album opens with when the judge suggests `group`: the
/// car and bike groups open their capture-first preset, a meet its meet preset,
/// and every other group the preset of the same name. An unknown group has no
/// preset, and a group whose preset this build does not offer has none either
/// (see `capabilities::preset_enabled`), so a suggestion can never open
/// something that does not exist or is switched off.
fn suggested_preset(group: &str, settings: &Settings) -> Option<ShootPreset> {
    let preset = match group {
        "motorsport-car" => Some(ShootPreset::Motorsport),
        "motorsport-bike" => Some(ShootPreset::MotorsportBikeRoad),
        "motorsport-meet" => Some(ShootPreset::MotorsportMeet),
        group => ShootPreset::from_name(group),
    };
    preset.filter(|preset| conrod_core::capabilities::preset_enabled(*preset, settings))
}

/// Longest side of a frame sent to the judge: well inside the decider's 1.6 MP.
const FRAME_EDGE: u32 = 1280;
/// Longest side of each frame of a burst, so about eight fit a request.
const PEAK_EDGE: u32 = 640;
const PEAK_FRAMES: usize = 8;
/// A peak must be at least this likely, and beat the runner-up, to count.
const PEAK_FLOOR: f64 = 0.5;

thread_local! {
    /// What the DECIDER node shows for the call this thread is making: the frame's
    /// name and its picture. Set around each judge call by [`shown_as`].
    static SHOWN: RefCell<Option<(String, Option<PathBuf>)>> = const { RefCell::new(None) };
}

/// Run `f` with the decision model's calls labelled for the DECIDER node.
fn shown_as<T>(label: &str, thumb: Option<PathBuf>, f: impl FnOnce() -> T) -> T {
    SHOWN.with(|s| *s.borrow_mut() = Some((label.to_string(), thumb)));
    let out = f();
    SHOWN.with(|s| *s.borrow_mut() = None);
    out
}

/// The in-process model's seat: the decider service when it is turned on and ready
/// (installed, with room on the card), else an unavailable seat, so the judge
/// falls back to OpenRouter by its transport setting or to no judgement at all.
/// Every call goes through [`crate::decider::Service::decide`], so it is queued on the
/// single GPU slot, shown on the DECIDER node (`decider-progress`), and gated against the
/// scan's GPU stages on a small card.
pub(crate) fn in_process_seat() -> InProcess {
    seat(crate::decider::service())
}

fn seat(service: &'static crate::decider::Service) -> InProcess {
    if !service.available() {
        return InProcess::unavailable();
    }
    InProcess::with(move |request| {
        let (label, thumb) = SHOWN
            .with(|s| s.borrow().clone())
            .unwrap_or_else(|| ("Moments".to_string(), None));
        service.decide(&label, thumb.as_deref(), request)
    })
}

/// The frame's file name, for the DECIDER node.
fn frame_label(path: &str) -> String {
    // Albums carry the path as the scanning machine wrote it, so either separator.
    path.rsplit(['/', '\\'])
        .next()
        .filter(|n| !n.is_empty())
        .map_or_else(|| path.to_string(), str::to_string)
}

/// The cached preview or thumbnail of a frame, when one exists on disk.
/// Most freshly scanned frames only have a thumbnail until opened in Review,
/// so falling back to `thumb_path` lets the DECIDER lane show the photo live.
fn thumb_of(preview: Option<&str>, thumb: Option<&str>) -> Option<PathBuf> {
    [preview, thumb]
        .into_iter()
        .flatten()
        .map(PathBuf::from)
        .find(|p| p.is_file())
}

fn data_url(image: &Rgb, edge: u32) -> String {
    format!(
        "data:image/jpeg;base64,{}",
        vlm::encode_for_model(image, edge)
    )
}

/// The frame as the judge sees it: the cached preview when there is one,
/// else the file's own embedded preview.
fn picture(preview: Option<&str>, path: &str) -> Result<Rgb> {
    if let Some(cached) = preview.filter(|p| Path::new(p).is_file()) {
        if let Ok(bytes) = std::fs::read(cached) {
            if let Ok(image) = Rgb::decode_jpeg(&bytes, 1) {
                return Ok(image);
            }
        }
    }
    let raw = conrod_io::raw::read(Path::new(path))?;
    Ok(Rgb::decode_jpeg(&raw.preview, 1)?.orient(raw.orientation))
}

/// Keepers of the album, or every frame, that have not been judged yet. A
/// `rejudge` run looks at every frame again, judged or not: the photographer
/// asked for the decisions to be made again, and a failed answer still leaves
/// the frame's old verdict in place.
fn pending(d: &Desktop, job: i64, everything: bool, rejudge: bool) -> Result<Vec<Value>> {
    let keepers = if everything {
        String::new()
    } else {
        "AND (COALESCE(i.picked,0)=1 OR COALESCE(i.burst_pick,0)=1 OR COALESCE((SELECT max(d.burst_pick) FROM detections d WHERE d.image_id=i.id),0)=1)".to_string()
    };
    let unread = if rejudge { "" } else { "AND i.moments IS NULL" };
    rows(
        &lock(&d.reader),
        &format!("SELECT i.id,i.path,i.preview_path,i.thumb_path,i.moments,(SELECT d.crop_path FROM detections d WHERE d.image_id=i.id AND d.crop_path IS NOT NULL AND d.crop_path!='' ORDER BY COALESCE(d.sharpness,0) DESC,d.id LIMIT 1) AS crop_path,(SELECT d.cls FROM detections d WHERE d.image_id=i.id AND d.crop_path IS NOT NULL AND d.crop_path!='' ORDER BY COALESCE(d.sharpness,0) DESC,d.id LIMIT 1) AS crop_cls FROM images i WHERE i.job_id=? AND i.status='done' AND COALESCE(i.rejected,0)=0 AND COALESCE(i.copy_of,0)=0 {unread} {keepers} ORDER BY i.id"),
        [job],
    )
}

/// Frames of the pending universe an earlier run already judged: the same
/// rows [`pending`] without its unjudged filter, counted.
fn judged_count(d: &Desktop, job: i64, everything: bool) -> Result<u64> {
    let keepers = if everything {
        String::new()
    } else {
        "AND (COALESCE(i.picked,0)=1 OR COALESCE(i.burst_pick,0)=1 OR COALESCE((SELECT max(d.burst_pick) FROM detections d WHERE d.image_id=i.id),0)=1)".to_string()
    };
    let count: i64 = lock(&d.reader)
        .query_row(
            &format!("SELECT count(*) FROM images i WHERE i.job_id=? AND i.status='done' AND COALESCE(i.rejected,0)=0 AND COALESCE(i.copy_of,0)=0 AND i.moments IS NOT NULL {keepers}"),
            [job],
            |r| r.get(0),
        )
        .map_err(err)?;
    Ok(count.max(0) as u64)
}

/// What a frame's main subject is, for routing between the car and bike
/// vocabularies: the detector's own class, or `Unknown` when it cannot say
/// (a motorcycle it called `bicycle`, or no vehicle box at all).
fn vehicle_kind(class: &str) -> conrod_core::profile::VehicleKind {
    use conrod_core::profile::VehicleKind;
    match class {
        "motorcycle" => VehicleKind::Motorcycle,
        "car" | "truck" | "bus" => VehicleKind::Car,
        _ => VehicleKind::Unknown,
    }
}

/// What an incremental Decision run would still do: frames nobody has judged,
/// plus bursts still to compare for a peak. Zero means "nothing new to judge".
pub(crate) fn unjudged_work(d: &Desktop, job: i64, lanes: &Lanes, scope: &str) -> Result<usize> {
    if lanes.moments().is_empty() {
        return Ok(0);
    }
    let everything = scope == settings::IDENTIFY_EVERYTHING;
    let frames = pending(d, job, everything, false)?.len();
    let bursts = if lanes.moments_rank {
        remaining_bursts(d, job)?
    } else {
        0
    };
    Ok(frames + bursts)
}

/// How many bursts still need comparing for their peak: at least two frames
/// and no frame carrying a peak from an earlier pass.
fn remaining_bursts(d: &Desktop, job: i64) -> Result<usize> {
    let frames = rows(
        &lock(&d.reader),
        "SELECT i.id,i.burst_key,i.moments FROM images i WHERE i.job_id=? AND i.burst_key IS NOT NULL AND i.status='done' AND COALESCE(i.rejected,0)=0 AND COALESCE(i.copy_of,0)=0 ORDER BY i.burst_key,i.id",
        [job],
    )?;
    let mut bursts: BTreeMap<i64, Vec<&Value>> = BTreeMap::new();
    for frame in &frames {
        bursts
            .entry(frame["burst_key"].as_i64().unwrap_or_default())
            .or_default()
            .push(frame);
    }
    Ok(bursts
        .values()
        .filter(|b| b.len() >= 2)
        .filter(|b| !judged_burst(b.as_slice()))
        .count())
}

/// The live identify feed this run narrates its post-cars phases to, when one
/// is still running. A standalone judge run has none: the album's feed belongs
/// to an earlier run that has already finished.
fn live_feed(d: &Desktop) -> Option<Arc<IdentifyLive>> {
    lock(&d.identify).clone().filter(|live| !live.finished())
}

fn store(d: &Desktop, image: i64, verdict: &MomentVerdict) -> Result<()> {
    lock(&d.db)
        .execute(
            "UPDATE images SET moments=? WHERE id=?",
            params![verdict.to_json(), image],
        )
        .map_err(err)?;
    Ok(())
}

/// One worker of the moments stage, as the scan page shows it.
struct Seat<'a> {
    progress: Option<&'a Progress>,
    index: usize,
}

impl Seat<'_> {
    /// It looks at this photo now, or at the burst this photo opens.
    fn on(&self, frame: &Value, step: &'static str) {
        let (Some(progress), Some(id)) = (self.progress, frame["id"].as_i64()) else {
            return;
        };
        let file = frame_label(frame["path"].as_str().unwrap_or_default());
        progress.pickup(IDENTIFY_DECISION, self.index, id, &file);
        progress.live(IDENTIFY_DECISION, self.index, |live| {
            live.thumb_url = frame["thumb_path"].as_str().map(str::to_owned);
        });
        progress.busy(
            IDENTIFY_DECISION,
            self.index,
            IDENTIFY_DECISION,
            step,
            &file,
        );
    }

    /// Between asks: a held stage stops here, never inside a call. False when
    /// the run ended or the stage was skipped while it waited.
    fn park(
        &self,
        control: &StageControl,
        stop: &AtomicBool,
        task: &conrod_core::tasks::Task,
    ) -> bool {
        if let Some(progress) = self.progress {
            if control.is_paused(IDENTIFY_DECISION) {
                progress.worker_paused(IDENTIFY_DECISION, self.index);
            }
        }
        control.park_task(IDENTIFY_DECISION, stop, self.progress, task)
            && !control.is_skipped(IDENTIFY_DECISION)
    }

    /// Counts one item of the stage when it goes out of scope, however the
    /// item's turn ended.
    fn counts(&self) -> Counted<'_> {
        Counted(self.progress)
    }
}

impl Drop for Seat<'_> {
    fn drop(&mut self) {
        if let Some(progress) = self.progress {
            progress.idle(IDENTIFY_DECISION, self.index);
        }
    }
}

struct Counted<'a>(Option<&'a Progress>);

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        if let Some(progress) = self.0 {
            progress.advance(IDENTIFY_DECISION, 1);
        }
    }
}

/// The action tags the car reader already stored for this frame, as unverified
/// moments. This is a real read of the subject crop, not a made-up answer: only
/// tags the reader actually named are kept, and only those in the album's
/// vocabulary. An empty `action` list leaves the verdict empty, so a frame with
/// no moment never gains one here.
fn detector_action_readings(
    d: &Desktop,
    image: i64,
    vocab: &[Moment],
) -> Result<(Vec<MomentReading>, bool)> {
    let detections = rows(
        &lock(&d.reader),
        "SELECT cls,COALESCE(region_type,'vehicle') AS region_type,COALESCE(rejected,0) AS rejected,attributes FROM detections WHERE image_id=? AND attributes IS NOT NULL AND attributes!=''",
        [image],
    )?;
    let mut readings: Vec<MomentReading> = Vec::new();
    // A `tyre_smoke` tag the vocabulary asked for but no road vehicle supplied.
    let mut rejected_tyre_smoke = false;
    for detection in detections {
        // `tyre_smoke` counts only when this very detection is a road vehicle
        // the detector kept: a person, an airplane or a rejected box in the
        // same photo does not supply it, whatever else sits in frame.
        let road_vehicle = detection["rejected"].as_i64().unwrap_or(0) == 0
            && detection["region_type"].as_str() == Some("vehicle")
            && vehicle_kind(detection["cls"].as_str().unwrap_or_default())
                != conrod_core::profile::VehicleKind::Unknown;
        let Some(text) = detection["attributes"].as_str() else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            continue;
        };
        for tag in value
            .get("action")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(tag) = tag
                .as_str()
                .map(|tag| tag.trim().to_lowercase().replace([' ', '-'], "_"))
            else {
                continue;
            };
            if !vocab.iter().any(|m| m.key == tag.as_str()) {
                continue;
            }
            if tag == "tyre_smoke" && !road_vehicle {
                rejected_tyre_smoke = true;
                continue;
            }
            if readings.iter().any(|r| r.tag == tag) {
                continue;
            }
            readings.push(MomentReading {
                tag,
                p: conrod_io::moments::VLM_CONFIDENT_P,
                calibrated: false,
            });
        }
    }
    let rejected_only = rejected_tyre_smoke && readings.is_empty();
    Ok((readings, rejected_only))
}

/// Fill a vision-model verdict that found nothing from the action tags its own
/// car read stored. A decision model's calibrated "none" is never overridden.
fn add_detector_actions(
    d: &Desktop,
    image: i64,
    vocab: &[Moment],
    verdict: &mut MomentVerdict,
) -> Result<()> {
    if verdict.backend == "vlm" && verdict.readings.is_empty() {
        let (readings, rejected_only) = detector_action_readings(d, image, vocab)?;
        verdict.readings = readings;
        // The fill supplied nothing because its only candidate was a
        // `tyre_smoke` no road vehicle could own: the strength that went
        // with that candidate goes too. A truly empty fill (no such
        // candidate) keeps the verdict's strength, as before.
        if rejected_only {
            verdict.strength = None;
        }
    }
    Ok(())
}

/// Moments that take two vehicles.
const NEEDS_TWO: [&str; 3] = ["close_racing", "overtake", "drift_tandem"];

/// Models like to see racing in a photo of one car. A moment that takes two
/// vehicles needs two of them found in the photo; without them it is dropped,
/// and with it the strength it may have given the frame.
fn drop_lone_car_moments(d: &Desktop, image: i64, verdict: &mut MomentVerdict) -> Result<()> {
    let needs_two = |reading: &MomentReading| NEEDS_TWO.contains(&reading.tag.as_str());
    if !verdict.readings.iter().any(needs_two) {
        return Ok(());
    }
    let found: rusqlite::Result<i64> = lock(&d.reader).query_row(
        "SELECT COUNT(*) FROM detections WHERE image_id=? AND region_type='vehicle' AND COALESCE(rejected,0)=0",
        [image],
        |row| row.get(0),
    );
    if found.map_err(err)? >= 2 {
        return Ok(());
    }
    verdict.readings.retain(|reading| !needs_two(reading));
    if verdict.readings.is_empty() {
        verdict.strength = None;
    }
    Ok(())
}

/// Models like to see tyre smoke in a blurred fence or an aeroplane. A whole
/// frame claiming `tyre_smoke` needs a road vehicle the detector actually
/// kept in the photo (car, truck, bus or motorcycle); without one the reading
/// is dropped, and with it the strength only when nothing is left. Every
/// other tag -- aviation's `touchdown_smoke` included -- is untouched.
fn drop_unvehicled_tyre_smoke(d: &Desktop, image: i64, verdict: &mut MomentVerdict) -> Result<()> {
    if !verdict.readings.iter().any(|r| r.tag == "tyre_smoke") {
        return Ok(());
    }
    let detections = rows(
        &lock(&d.reader),
        "SELECT cls FROM detections WHERE image_id=? AND COALESCE(region_type,'vehicle')='vehicle' AND COALESCE(rejected,0)=0",
        [image],
    )?;
    let road_vehicle = detections.iter().any(|det| {
        vehicle_kind(det["cls"].as_str().unwrap_or_default())
            != conrod_core::profile::VehicleKind::Unknown
    });
    if road_vehicle {
        return Ok(());
    }
    verdict
        .readings
        .retain(|reading| reading.tag != "tyre_smoke");
    if verdict.readings.is_empty() {
        verdict.strength = None;
    }
    Ok(())
}

/// Everything a fresh verdict goes through before it is stored: the detector
/// fill for an empty vision-model answer, then the vehicle-presence guards.
/// A database failure propagates to the caller, never a silently stored verdict.
fn guard_verdict(
    d: &Desktop,
    image: i64,
    vocab: &[Moment],
    verdict: &mut MomentVerdict,
) -> Result<()> {
    add_detector_actions(d, image, vocab, verdict)?;
    drop_unvehicled_tyre_smoke(d, image, verdict)?;
    drop_lone_car_moments(d, image, verdict)
}

/// Guard a verdict and store it, keeping an earlier burst-pass `peak` when
/// the judge gave none.
fn guard_and_store(
    d: &Desktop,
    job: i64,
    image: i64,
    vocab: &[Moment],
    verdict: &mut MomentVerdict,
    peak: Option<f64>,
) -> Result<()> {
    guard_verdict(d, image, vocab, verdict)?;
    if verdict.peak.is_none() {
        verdict.peak = peak;
    }
    store(d, image, verdict)?;
    d.finished(job, Kind::Moment, image, Value::Null);
    Ok(())
}

/// Judge the album's frames. Returns how many frames were judged. `rejudge`
/// looks at frames that already carry a verdict too (a manual "judge again");
/// otherwise only frames nobody has judged are asked.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run(
    d: &Desktop,
    job: i64,
    stop: &Arc<AtomicBool>,
    task: &conrod_core::tasks::Task,
    cfg: &Settings,
    lanes: &Lanes,
    scope: &str,
    rejudge: bool,
) -> Result<usize> {
    if lanes.moments().is_empty() {
        return Ok(0);
    }
    let vlm_judge = cfg.use_vlm.then(|| {
        (
            crate::operations::stage_client(d, job, stop, IDENTIFY_DECISION),
            IoSettings::from_core(cfg),
        )
    });
    let judge = match judge_for(cfg, vlm_judge, in_process_seat()) {
        Ok(judge) => judge,
        Err(why) => {
            // Not a failure of the scan: say why nothing was judged.
            task.detail(format!("Moments skipped: {why}"));
            return Ok(0);
        }
    };
    let progress = d.run_progress(job);
    if let Some(p) = &progress {
        p.phase(IDENTIFY_DECISION);
    }
    run_with(
        d,
        job,
        stop,
        task,
        cfg,
        lanes,
        scope,
        rejudge,
        cfg.identify_worker_count().max(1) as usize,
        judge.as_ref(),
        progress.as_deref(),
    )
}

/// The whole Decision stage: the type round, then the frame/peak round, on one
/// judge and one set of counters. `None` means no decision service could be
/// chosen, so the stage is skipped rather than failed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_decision(
    d: &Desktop,
    job: i64,
    stop: &Arc<AtomicBool>,
    task: &conrod_core::tasks::Task,
    cfg: &Settings,
    lanes: &Lanes,
    scope: &str,
    seats: usize,
    progress: Option<&Progress>,
) -> Result<Option<usize>> {
    if lanes.moments().is_empty() {
        return Ok(None);
    }
    let control = d.stage_control(job);
    if stop.load(Ordering::Relaxed) || control.is_skipped(IDENTIFY_DECISION) {
        return Ok(Some(0));
    }
    let vlm_judge = cfg.use_vlm.then(|| {
        (
            crate::operations::stage_client(d, job, stop, IDENTIFY_DECISION),
            IoSettings::from_core(cfg),
        )
    });
    let judge = match judge_for(cfg, vlm_judge, in_process_seat()) {
        Ok(judge) => judge,
        Err(why) => {
            task.detail(format!("Moments skipped: {why}"));
            return Ok(None);
        }
    };
    if let Some(p) = progress {
        // Frames judged by an earlier run are in the stage's done count: a
        // resume carries on from them instead of counting only what is left.
        let judged = judged_count(d, job, scope == settings::IDENTIFY_EVERYTHING)?;
        if judged > 0 {
            p.carry(IDENTIFY_DECISION, judged);
        }
        p.total(
            IDENTIFY_DECISION,
            to_ask(d, job, lanes, scope)? as u64 + judged,
        );
    }
    run_type_round(d, job, stop, task, cfg, lanes, judge.as_ref(), progress)?;
    if stop.load(Ordering::Relaxed) || control.is_skipped(IDENTIFY_DECISION) {
        return Ok(Some(0));
    }
    let judged = run_with(
        d,
        job,
        stop,
        task,
        cfg,
        lanes,
        scope,
        false,
        seats,
        judge.as_ref(),
        progress,
    )?;
    Ok(Some(judged))
}

/// Everything the whole stage has in front of it: the photos the opening round
/// samples and those the frame round judges, each once, the album's own type
/// question, and the bursts to compare.
fn to_ask(d: &Desktop, job: i64, lanes: &Lanes, scope: &str) -> Result<usize> {
    let mut photos: BTreeSet<i64> = pending(d, job, scope == settings::IDENTIFY_EVERYTHING, false)?
        .iter()
        .filter_map(|frame| frame["id"].as_i64())
        .collect();
    let mut asks = 0;
    if lanes.preset == ShootPreset::Auto {
        asks += 1;
    } else if lanes.moments_detect {
        photos.extend(
            type_sample(d, job)?
                .iter()
                .flatten()
                .filter_map(|frame| frame["id"].as_i64()),
        );
    }
    if lanes.moments_rank {
        asks += remaining_bursts(d, job)?;
    }
    Ok(photos.len() + asks)
}

/// [`run`] with the judge already chosen: the seam the tests use to count who
/// was asked, without a model on the card. Everything below is the run itself;
/// a frame that already carries a verdict is never asked again (unless the
/// photographer asked for a rejudge).
#[allow(clippy::too_many_arguments)]
fn run_with(
    d: &Desktop,
    job: i64,
    stop: &AtomicBool,
    task: &conrod_core::tasks::Task,
    _cfg: &Settings,
    lanes: &Lanes,
    scope: &str,
    rejudge: bool,
    seats: usize,
    judge: &dyn MomentJudge,
    progress: Option<&Progress>,
) -> Result<usize> {
    let control = d.stage_control(job);
    if stop.load(Ordering::Relaxed) || control.is_skipped(IDENTIFY_DECISION) {
        return Ok(0);
    }
    let everything = scope == settings::IDENTIFY_EVERYTHING;
    let frames = pending(d, job, everything, rejudge)?;
    // The stage's counters: every frame still to judge plus every burst still
    // to compare. A judged burst is not planned again, so a re-run's header
    // shows the real remaining work; one the opening round could not judge is
    // asked again, and counts again.
    let burst_total = if lanes.moments_rank {
        remaining_bursts(d, job)?
    } else {
        0
    };
    if let Some(p) = progress {
        p.left(IDENTIFY_DECISION, (frames.len() + burst_total) as u64);
    }
    let context = lanes.preset.prompt_context();
    task.detail(format!("Judging moments with the {} backend", judge.name()));
    // The identify screen names this work: judging frames, then the bursts.
    let feed = live_feed(d);
    if let Some(feed) = &feed {
        feed.begin_phase(MOMENTS_PHASE, frames.len());
    }
    let (next, judged) = (AtomicUsize::new(0), AtomicUsize::new(0));
    // The album's decision seats (both models local) or today's identify count;
    // the decision model answers one request at a time, so these are queues.
    let workers = seats.clamp(1, 4).min(frames.len().max(1));
    std::thread::scope(|scope| -> Result<()> {
        let mut handles = Vec::new();
        for index in 0..workers {
            let seat = Seat { progress, index };
            let (frames, next, judged) = (&frames, &next, &judged);
            let (control, feed) = (&control, &feed);
            handles.push(scope.spawn(move || -> Result<()> {
                loop {
                    if stop.load(Ordering::Relaxed) || control.is_skipped(IDENTIFY_DECISION) {
                        break;
                    }
                    let Some(frame) = frames.get(next.fetch_add(1, Ordering::Relaxed)) else {
                        break;
                    };
                    if !seat.park(control, stop, task) {
                        break;
                    }
                    let _counted = seat.counts();
                    seat.on(frame, "judge");
                    let id = frame["id"].as_i64().unwrap_or_default();
                    // A meet album holds cars and bikes, so the questions are the ones for
                    // the vehicle in this frame; every other preset is its own answer.
                    let kind = vehicle_kind(frame["crop_cls"].as_str().unwrap_or_default());
                    let resolved = lanes.preset.resolve(kind);
                    let (context, vocab) = (
                        resolved.prompt_context(),
                        conrod_core::moments::vocabulary(resolved),
                    );
                    let label = frame_label(frame["path"].as_str().unwrap_or_default());
                    let thumb =
                        thumb_of(frame["preview_path"].as_str(), frame["thumb_path"].as_str());
                    let Ok(image) = picture(
                        frame["preview_path"].as_str(),
                        frame["path"].as_str().unwrap_or_default(),
                    ) else {
                        continue;
                    };
                    // A failed answer leaves the frame unjudged; a retry judges it later.
                    let url = data_url(&image, FRAME_EDGE);
                    // The car up close rides second: the whole frame must stay first so the
                    // ground line (and a wheel off it) is visible.
                    let crop = frame["crop_path"]
                        .as_str()
                        .filter(|path| Path::new(path).is_file())
                        .and_then(|path| std::fs::read(path).ok())
                        .and_then(|bytes| Rgb::decode_jpeg(&bytes, 1).ok())
                        .map(|image| data_url(&image, FRAME_EDGE));
                    let verdict = shown_as(&label, thumb, || {
                        judge.judge_pair(context, vocab, &url, crop.as_deref())
                    });
                    if let Ok(mut verdict) = verdict {
                        // The burst pass owns `peak`: reading a frame again (a
                        // rejudge) must not wipe the peak an earlier pass stored.
                        guard_and_store(d, job, id, vocab, &mut verdict, stored_peak(frame))?;
                        judged.fetch_add(1, Ordering::Relaxed);
                    }
                    let read = next.load(Ordering::Relaxed).min(frames.len());
                    task.progress(read as u64, frames.len() as u64);
                    if let Some(feed) = feed {
                        feed.phase_progress(read);
                    }
                }
                Ok(())
            }));
        }
        for handle in handles {
            handle
                .join()
                .map_err(|_| "moments worker panicked".to_string())??;
        }
        Ok(())
    })
    .inspect_err(|_| {
        if let Some(feed) = &feed {
            feed.clear_phase();
        }
    })?;
    let ranked = if lanes.moments_rank
        && !stop.load(Ordering::Relaxed)
        && !control.is_skipped(IDENTIFY_DECISION)
    {
        peaks(
            d,
            job,
            stop,
            task,
            judge,
            context,
            feed.as_deref(),
            progress,
        )
    } else {
        Ok(())
    };
    if let Some(feed) = &feed {
        if ranked.is_ok() {
            feed.end_phase();
        } else {
            feed.clear_phase();
        }
    }
    ranked?;
    Ok(judged.load(Ordering::Relaxed))
}

/// The type round that opens the Decision stage.
///
/// A typed album asks its own finetuned questions on a small sample of each
/// burst. An `auto` album instead asks one choice question over a spread sample
/// of the album and stores the suggested type (and confidence) on the job:
/// a suggestion only, never applied, so the photographer's own type always
/// wins. A failed ask is no opinion, never a failed scan.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_type_round(
    d: &Desktop,
    job: i64,
    stop: &AtomicBool,
    task: &conrod_core::tasks::Task,
    cfg: &Settings,
    lanes: &Lanes,
    judge: &dyn MomentJudge,
    progress: Option<&Progress>,
) -> Result<Option<(String, f64)>> {
    if lanes.preset == ShootPreset::Auto {
        return auto_type_round(d, job, stop, task, cfg, judge, progress);
    }
    if !lanes.moments_detect {
        return Ok(None);
    }
    // A request asks one preset's own list and order, never the ranking union a
    // meet album ranks on. Which preset is the frame's: a meet routes it per
    // frame just as the frame round does, so a sampled bike gets bike questions.
    let album_vocab = conrod_core::moments::vocabulary(lanes.preset);
    if album_vocab.is_empty() {
        return Ok(None);
    }
    let control = d.stage_control(job);
    if stop.load(Ordering::Relaxed) || control.is_skipped(IDENTIFY_DECISION) {
        return Ok(None);
    }
    let sampled = type_sample(d, job)?;
    let total: usize = sampled.iter().map(Vec::len).sum();
    if total == 0 {
        return Ok(None);
    }
    let feed = live_feed(d);
    if let Some(feed) = &feed {
        feed.begin_phase(MOMENTS_PHASE, total);
    }
    let seat = Seat { progress, index: 0 };
    let mut done = 0usize;
    for members in &sampled {
        for frame in members {
            if stop.load(Ordering::Relaxed) || control.is_skipped(IDENTIFY_DECISION) {
                break;
            }
            if !seat.park(&control, stop, task) {
                break;
            }
            let _counted = seat.counts();
            seat.on(frame, "judge");
            let id = frame["id"].as_i64().unwrap_or_default();
            // A meet album holds cars and bikes, so the questions are the ones for
            // the vehicle in this frame; every other preset is its own answer.
            let kind = vehicle_kind(frame["crop_cls"].as_str().unwrap_or_default());
            let resolved = lanes.preset.resolve(kind);
            let context = resolved.prompt_context();
            let vocab = conrod_core::moments::vocabulary(resolved);
            if vocab.is_empty() {
                done += 1;
                continue;
            }
            let Ok(image) = picture(
                frame["preview_path"].as_str(),
                frame["path"].as_str().unwrap_or_default(),
            ) else {
                done += 1;
                continue;
            };
            let url = data_url(&image, FRAME_EDGE);
            let crop = frame["crop_path"]
                .as_str()
                .filter(|path| Path::new(path).is_file())
                .and_then(|path| std::fs::read(path).ok())
                .and_then(|bytes| Rgb::decode_jpeg(&bytes, 1).ok())
                .map(|image| data_url(&image, PEAK_EDGE));
            let label = frame_label(frame["path"].as_str().unwrap_or_default());
            let thumb = thumb_of(frame["preview_path"].as_str(), frame["thumb_path"].as_str());
            let verdict = shown_as(&label, thumb, || {
                judge.judge_pair(context, vocab, &url, crop.as_deref())
            });
            if let Ok(mut verdict) = verdict {
                guard_and_store(d, job, id, vocab, &mut verdict, None).inspect_err(|_| {
                    if let Some(feed) = &feed {
                        feed.clear_phase();
                    }
                })?;
            }
            done += 1;
            if let Some(feed) = &feed {
                feed.phase_progress(done);
            }
        }
        if stop.load(Ordering::Relaxed) || control.is_skipped(IDENTIFY_DECISION) {
            break;
        }
    }
    if let Some(feed) = &feed {
        feed.end_phase();
    }
    task.detail(format!("Asked the {total} sampled frames about this shoot"));
    Ok(None)
}

/// The photos the opening round asks about, burst by burst.
fn type_sample(d: &Desktop, job: i64) -> Result<Vec<Vec<Value>>> {
    let frames = rows(
        &lock(&d.reader),
        "SELECT i.id,i.burst_key,i.path,i.preview_path,i.thumb_path,(SELECT d.crop_path FROM detections d WHERE d.image_id=i.id AND d.crop_path IS NOT NULL AND d.crop_path!='' ORDER BY COALESCE(d.sharpness,0) DESC,d.id LIMIT 1) AS crop_path,(SELECT d.cls FROM detections d WHERE d.image_id=i.id AND d.crop_path IS NOT NULL AND d.crop_path!='' ORDER BY COALESCE(d.sharpness,0) DESC,d.id LIMIT 1) AS crop_cls FROM images i WHERE i.job_id=? AND i.burst_key IS NOT NULL AND i.status='done' AND COALESCE(i.rejected,0)=0 AND COALESCE(i.copy_of,0)=0 AND i.moments IS NULL ORDER BY i.burst_key,i.id",
        [job],
    )?;
    let mut bursts: BTreeMap<i64, Vec<Value>> = BTreeMap::new();
    for frame in frames {
        bursts
            .entry(frame["burst_key"].as_i64().unwrap_or_default())
            .or_default()
            .push(frame);
    }
    // A small, even sample per burst: enough to see the action, not the whole
    // burst. A burst an earlier pass already judged is left alone.
    Ok(bursts
        .into_values()
        .map(|members| {
            let step = (members.len() / TYPE_FRAMES_PER_BURST).max(1);
            members
                .into_iter()
                .step_by(step)
                .take(TYPE_FRAMES_PER_BURST)
                .collect()
        })
        .collect())
}

/// The `auto` album's type question: a spread sample of the whole album, one
/// choice answer, stored as a suggestion on the job.
fn auto_type_round(
    d: &Desktop,
    job: i64,
    stop: &AtomicBool,
    task: &conrod_core::tasks::Task,
    cfg: &Settings,
    judge: &dyn MomentJudge,
    progress: Option<&Progress>,
) -> Result<Option<(String, f64)>> {
    let frames = rows(
        &lock(&d.reader),
        "SELECT i.id,i.path,i.preview_path,i.thumb_path FROM images i WHERE i.job_id=? AND i.status='done' AND COALESCE(i.rejected,0)=0 AND COALESCE(i.copy_of,0)=0 ORDER BY i.id",
        [job],
    )?;
    let control = d.stage_control(job);
    if frames.is_empty() || stop.load(Ordering::Relaxed) || control.is_skipped(IDENTIFY_DECISION) {
        return Ok(None);
    }
    let step = frames.len().div_ceil(TYPE_SAMPLE);
    let chosen: Vec<&Value> = frames
        .iter()
        .step_by(step.max(1))
        .take(TYPE_SAMPLE)
        .collect();
    let mut images = Vec::new();
    let seat = Seat { progress, index: 0 };
    if !seat.park(&control, stop, task) {
        return Ok(None);
    }
    let _counted = seat.counts();
    if let Some(first) = chosen.first() {
        seat.on(first, "type");
    }
    for frame in &chosen {
        if stop.load(Ordering::Relaxed) || control.is_skipped(IDENTIFY_DECISION) {
            return Ok(None);
        }
        let Ok(image) = picture(
            frame["preview_path"].as_str(),
            frame["path"].as_str().unwrap_or_default(),
        ) else {
            continue;
        };
        images.push(data_url(&image, PEAK_EDGE));
    }
    if images.is_empty() || stop.load(Ordering::Relaxed) || control.is_skipped(IDENTIFY_DECISION) {
        return Ok(None);
    }
    let label = format!("Album type ({} frames)", images.len());
    let thumb = chosen
        .first()
        .and_then(|frame| thumb_of(frame["preview_path"].as_str(), frame["thumb_path"].as_str()));
    // Only types this build offers are put to the judge: a disabled group is
    // never suggested, and the model cannot pick one it was not shown.
    let choices: Vec<(&str, &str)> = TYPE_CHOICES
        .iter()
        .copied()
        .filter(|(group, _)| suggested_preset(group, cfg).is_some())
        .collect();
    let answer = shown_as(&label, thumb, || {
        judge.choose(
            ShootPreset::Auto.prompt_context(),
            &choices,
            images.as_slice(),
        )
    });
    let Ok(Some((choice, confidence))) = answer else {
        task.detail("No type suggestion: the decision model gave no opinion");
        return Ok(None);
    };
    if !choices.iter().any(|(name, _)| *name == choice) {
        task.detail(format!("No type suggestion: the model named {choice}"));
        return Ok(None);
    }
    // The job stores the preset the album would open with, not the group name:
    // accepting a suggestion resolves it through the preset list.
    let Some(preset) = suggested_preset(&choice, cfg) else {
        task.detail(format!(
            "No type suggestion: {choice} is not available in this build"
        ));
        return Ok(None);
    };
    lock(&d.db)
        .execute(
            "UPDATE jobs SET shoot_type_suggested=?, shoot_type_confidence=? WHERE id=?",
            params![preset.name(), confidence, job],
        )
        .map_err(err)?;
    task.detail(format!(
        "Suggested shoot type: {} ({:.0}% sure)",
        preset.name(),
        confidence * 100.0
    ));
    let _ = cfg;
    Ok(Some((preset.name().to_string(), confidence)))
}

/// `accept_type_suggestion {jobId, type}`: the photographer accepting the
/// suggestion the Decision stage showed. The accepted type is stored on the
/// job and governs only the vision reads still to come; already-read subjects,
/// judged bursts and every hand-set reading stay exactly as they are. An album
/// whose vision stage already finished has nothing left to affect, so it is a
/// plain no-op.
pub(crate) fn accept_type_suggestion(d: &Desktop, job: i64, name: &str) -> Result<Value> {
    let wanted = name.trim();
    let preset = ShootPreset::ALL
        .iter()
        .copied()
        .find(|p| *p != ShootPreset::Auto && p.name().eq_ignore_ascii_case(wanted))
        .ok_or_else(|| format!("Unknown shoot type `{wanted}`"))?;
    crate::library::require_job(d, job)?;
    let status: String = lock(&d.db)
        .query_row("SELECT status FROM jobs WHERE id=?", [job], |r| r.get(0))
        .map_err(err)?;
    if matches!(status.as_str(), "done" | "done_errors") {
        return Ok(json!({
            "accepted": false,
            "type": preset.name(),
            "note": "The vision stage has already run; the type only changes reads still to come.",
        }));
    }
    lock(&d.db)
        .execute(
            "UPDATE jobs SET shoot_type_accepted=? WHERE id=?",
            params![preset.name(), job],
        )
        .map_err(err)?;
    Ok(json!({"accepted": true, "type": preset.name()}))
}

/// The peak a frame's stored verdict already carries, if any: the burst pass
/// writes it on the one frame it picks, and a re-read must keep it.
fn stored_peak(frame: &Value) -> Option<f64> {
    frame["moments"]
        .as_str()
        .map(MomentVerdict::from_json)
        .and_then(|verdict| verdict.peak)
}

/// Whether a burst has already been judged for its peak: one of its frames
/// carries the peak an earlier pass stored. Asking again would only spend GPU
/// time on the answer the album already has.
fn judged_burst(members: &[&Value]) -> bool {
    members.iter().any(|frame| stored_peak(frame).is_some())
}

/// For each burst, ask a judge that can say which frame shows the peak, and
/// mark the one it picks clearly. Everything else in the burst loses any
/// earlier mark. A burst an earlier pass already judged is left alone, so a
/// re-run only asks about the bursts nobody has compared yet.
#[allow(clippy::too_many_arguments)]
fn peaks(
    d: &Desktop,
    job: i64,
    stop: &AtomicBool,
    task: &conrod_core::tasks::Task,
    judge: &dyn MomentJudge,
    context: &str,
    feed: Option<&IdentifyLive>,
    progress: Option<&Progress>,
) -> Result<()> {
    let control = d.stage_control(job);
    if stop.load(Ordering::Relaxed) || control.is_skipped(IDENTIFY_DECISION) {
        return Ok(());
    }
    let frames = rows(
        &lock(&d.reader),
        "SELECT i.id,i.path,i.preview_path,i.thumb_path,i.burst_key,i.moments FROM images i WHERE i.job_id=? AND i.burst_key IS NOT NULL AND i.status='done' AND COALESCE(i.rejected,0)=0 AND COALESCE(i.copy_of,0)=0 ORDER BY i.burst_key,i.id",
        [job],
    )?;
    let mut bursts: BTreeMap<i64, Vec<&Value>> = BTreeMap::new();
    for frame in &frames {
        bursts
            .entry(frame["burst_key"].as_i64().unwrap_or_default())
            .or_default()
            .push(frame);
    }
    // The bursts nobody has compared yet: a re-run counts and asks only those,
    // so its header, task and DECIDER node show the real remaining work instead
    // of the whole album again.
    let bursts: Vec<&Vec<&Value>> = bursts
        .values()
        .filter(|b| b.len() >= 2)
        .filter(|b| !judged_burst(b.as_slice()))
        .collect();
    let total = bursts.len();
    // The header and the DECIDER node follow this pass by its own count.
    if let Some(feed) = feed {
        feed.begin_phase(PEAKS_PHASE, total);
    }
    task.progress(0, total as u64);
    let seat = Seat { progress, index: 0 };
    for (i, members) in bursts.iter().enumerate() {
        if stop.load(Ordering::Relaxed) || control.is_skipped(IDENTIFY_DECISION) {
            break;
        }
        // A held stage stops before the next burst; a judged one was never
        // planned.
        if !seat.park(&control, stop, task) {
            break;
        }
        let _counted = seat.counts();
        seat.on(members[0], "compare");
        task.progress(i as u64, total as u64);
        task.detail(format!("Comparing bursts {}/{}", i + 1, total));
        if let Some(feed) = feed {
            feed.phase_progress(i);
        }
        // At most eight, evenly spread, so the request stays small.
        let step = members.len().div_ceil(PEAK_FRAMES);
        let chosen: Vec<&Value> = members
            .iter()
            .copied()
            .step_by(step)
            .take(PEAK_FRAMES)
            .collect();
        let mut images = Vec::new();
        for frame in &chosen {
            match picture(
                frame["preview_path"].as_str(),
                frame["path"].as_str().unwrap_or_default(),
            ) {
                Ok(image) => images.push(data_url(&image, PEAK_EDGE)),
                Err(_) => break,
            }
        }
        if images.len() != chosen.len() {
            continue;
        }
        // A broken answer is no opinion: the burst keeps its order.
        let label = format!("Burst of {} frames", chosen.len());
        let thumb = thumb_of(
            chosen[0]["preview_path"].as_str(),
            chosen[0]["thumb_path"].as_str(),
        );
        let Ok(Some(ps)) = shown_as(&label, thumb, || judge.peak(context, &images)) else {
            continue;
        };
        let winner = peak_frame(&ps, PEAK_FLOOR);
        for (at, frame) in chosen.iter().enumerate() {
            let id = frame["id"].as_i64().unwrap_or_default();
            let mut verdict = frame["moments"]
                .as_str()
                .map(MomentVerdict::from_json)
                .unwrap_or_default();
            let was = verdict.peak;
            verdict.peak = (winner == Some(at)).then(|| ps[at]);
            if verdict.peak != was {
                if verdict.backend.is_empty() {
                    verdict.backend = judge.name().to_string();
                }
                store(d, id, &verdict)?;
            }
        }
    }
    task.progress(total as u64, total as u64);
    task.detail(format!("Compared {total} bursts for their peak"));
    if let Some(feed) = feed {
        feed.phase_progress(total);
        feed.end_phase();
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use conrod_core::decision::{DecisionTransport, Request};
    use conrod_core::moments::{vocabulary, Moment};
    use conrod_core::profile::ShootPreset;

    fn leaked_service() -> &'static crate::decider::Service {
        Box::leak(Box::default())
    }

    /// A real 16x16 JPEG in the album's folder, so the frame decodes.
    fn preview(lib: &crate::testkit::Lib, name: &str) -> String {
        use image::ImageEncoder;
        let path = lib.root.join(name);
        let pixels: Vec<u8> = (0..16 * 16).flat_map(|i| [i as u8, 200, 30]).collect();
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 80)
            .write_image(&pixels, 16, 16, image::ExtendedColorType::Rgb8)
            .unwrap();
        std::fs::write(&path, bytes).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn the_seat_is_empty_unless_the_decision_model_is_on_and_ready() {
        // A fresh service is switched off: the judge falls back (OpenRouter, or nothing).
        let seat = seat(leaked_service());
        assert!(!seat.is_available());
        let request = Request::new("x");
        assert!(seat.decide(&request).unwrap_err().contains("not installed"));
    }

    #[test]
    fn a_resume_counts_the_frames_an_earlier_run_already_judged() {
        use crate::testkit::Lib;
        let lib = Lib::new("moments-judged");
        let judged = lib.frame("a.jpg", None);
        let _unjudged = lib.frame("b.jpg", None);
        let rejected = lib.frame("c.jpg", None);
        lib.sql("UPDATE images SET moments='{}' WHERE id=?", [judged]);
        lib.sql(
            "UPDATE images SET moments='{}',rejected=1 WHERE id=?",
            [rejected],
        );
        assert_eq!(judged_count(lib.d(), lib.job, true).unwrap(), 1);
        // Keepers only: the judged frame is no keeper until it is picked.
        assert_eq!(judged_count(lib.d(), lib.job, false).unwrap(), 0);
        lib.sql("UPDATE images SET picked=1 WHERE id=?", [judged]);
        assert_eq!(judged_count(lib.d(), lib.job, false).unwrap(), 1);
    }

    #[test]
    fn peaks_skips_bursts_that_already_have_a_peak_and_counts_its_progress() {
        use crate::testkit::Lib;

        /// A judge that always picks the first frame, and counts the bursts it was asked about.
        struct Fake(AtomicUsize);
        impl MomentJudge for Fake {
            fn name(&self) -> &'static str {
                "fake"
            }
            fn judge(
                &self,
                _context: &str,
                _vocab: &[Moment],
                _image: &str,
            ) -> std::result::Result<MomentVerdict, String> {
                Ok(MomentVerdict::default())
            }
            fn peak(
                &self,
                _context: &str,
                images: &[String],
            ) -> std::result::Result<Option<Vec<f64>>, String> {
                self.0.fetch_add(1, Ordering::Relaxed);
                Ok(Some(
                    (0..images.len())
                        .map(|at| if at == 0 { 0.9 } else { 0.1 })
                        .collect(),
                ))
            }
        }

        let lib = Lib::new("peaks-skip");
        let shot = preview(&lib, "burst.jpg");
        // Two bursts of two frames; the first has already been compared.
        let judged = [lib.frame("a1.jpg", Some(3)), lib.frame("a2.jpg", Some(3))];
        let fresh = [lib.frame("b1.jpg", Some(4)), lib.frame("b2.jpg", Some(4))];
        for id in judged.iter().chain(fresh.iter()) {
            lib.sql(
                "UPDATE images SET preview_path=? WHERE id=?",
                rusqlite::params![shot, id],
            );
        }
        lib.sql(
            "UPDATE images SET moments='{\"backend\":\"fake\",\"peak\":0.9}' WHERE id=?",
            [judged[0]],
        );

        let feed = Arc::new(IdentifyLive::new(lib.job, 0));
        *lock(&lib.d().identify) = Some(feed.clone());
        let task = lib.d().hub.start("Judging moments", 0);
        let judge = Fake(AtomicUsize::new(0));
        let peaks_now = || {
            peaks(
                lib.d(),
                lib.job,
                &AtomicBool::new(false),
                &task,
                &judge,
                "Weddings.",
                Some(&feed),
                None,
            )
            .unwrap()
        };

        peaks_now();
        assert_eq!(
            judge.0.load(Ordering::Relaxed),
            1,
            "only the burst with no peak is asked"
        );
        let stored = |id: i64| -> MomentVerdict {
            let text: Option<String> = lib.one("SELECT moments FROM images WHERE id=?", [id]);
            MomentVerdict::from_json(text.as_deref().unwrap_or_default())
        };
        assert_eq!(stored(fresh[0]).peak, Some(0.9), "the first frame wins");
        assert_eq!(stored(fresh[1]).peak, None);
        assert_eq!(
            stored(judged[0]).peak,
            Some(0.9),
            "an already judged burst keeps its peak"
        );
        // The task and the DECIDER phase count only the bursts this pass will
        // compare, so a re-run never claims the album's whole burst count again.
        let task = lib.task("Judging moments");
        assert_eq!(
            (task["done"].as_u64(), task["total"].as_u64()),
            (Some(1), Some(1)),
            "the status area shows bursts compared, not frames judged"
        );
        assert_eq!(task["detail"], "Compared 1 bursts for their peak");
        let phase = feed.snapshot()["phase"].clone();
        assert_eq!(phase["name"], "peaks");
        assert_eq!(
            phase["state"], "done",
            "the DECIDER may check off only at its end"
        );
        assert_eq!(phase["total"], 1);

        // A second pass asks nobody and counts nobody: every burst now carries a peak.
        peaks_now();
        assert_eq!(
            judge.0.load(Ordering::Relaxed),
            1,
            "a re-run asks no burst again"
        );
        let task = lib.task("Judging moments");
        assert_eq!(
            (task["done"].as_u64(), task["total"].as_u64()),
            (Some(0), Some(0)),
            "a re-run's real remaining work is none"
        );
        assert_eq!(task["detail"], "Compared 0 bursts for their peak");
        assert_eq!(feed.snapshot()["phase"]["total"], 0);
    }

    #[test]
    fn a_moment_that_takes_two_vehicles_needs_two_in_the_photo() {
        use crate::testkit::Lib;

        let lib = Lib::new("moments-two-cars");
        let frame = lib.frame("racing.jpg", Some(1));
        let reading = |tag: &str| MomentReading {
            tag: tag.into(),
            p: 0.9,
            calibrated: false,
        };
        let judged = |tags: &[&str]| {
            let mut verdict = MomentVerdict {
                backend: "vlm".into(),
                readings: tags.iter().map(|tag| reading(tag)).collect(),
                strength: Some(0.8),
                ..MomentVerdict::default()
            };
            drop_lone_car_moments(lib.d(), frame, &mut verdict).unwrap();
            let left: Vec<String> = verdict.readings.into_iter().map(|r| r.tag).collect();
            (left, verdict.strength)
        };
        lib.detection(frame, "vehicle", 0.9);
        lib.detection(frame, "person", 0.9);
        assert_eq!(judged(&["close_racing", "overtake"]), (vec![], None));
        assert_eq!(
            judged(&["overtake", "tyre_smoke"]),
            (vec!["tyre_smoke".to_string()], Some(0.8)),
            "what one car can do stays"
        );
        let second = lib.detection(frame, "vehicle", 0.9);
        assert_eq!(judged(&["close_racing"]).0, ["close_racing"]);
        lib.sql("UPDATE detections SET rejected=1 WHERE id=?", [second]);
        assert_eq!(judged(&["close_racing"]).0, Vec::<String>::new());
    }

    #[test]
    fn a_vision_verdict_with_no_moment_keeps_the_readers_populated_action_tags() {
        use crate::testkit::Lib;

        let lib = Lib::new("moments-actions");
        let shot = preview(&lib, "action.jpg");
        let frame = lib.frame("action.jpg", Some(1));
        lib.sql(
            "UPDATE images SET preview_path=?,burst_pick=1 WHERE id=?",
            rusqlite::params![shot, frame],
        );
        let detection = lib.detection(frame, "vehicle", 0.9);
        lib.sql(
            "UPDATE detections SET attributes=? WHERE id=?",
            rusqlite::params![
                json!({"action": ["tyre smoke", "wheel_lift"]}).to_string(),
                detection
            ],
        );
        let vocab = vocabulary(ShootPreset::MotorsportTrack);
        let mut verdict = MomentVerdict {
            backend: "vlm".into(),
            ..MomentVerdict::default()
        };
        add_detector_actions(lib.d(), frame, vocab, &mut verdict).unwrap();
        let tags: Vec<&str> = verdict.readings.iter().map(|r| r.tag.as_str()).collect();
        assert_eq!(tags, ["tyre_smoke", "wheel_lift"]);
        assert!(verdict.readings.iter().all(|r| !r.calibrated));

        // The same frame with an empty action list stays a judged "none", not a moment.
        lib.sql(
            "UPDATE detections SET attributes='{\"action\":[]}' WHERE id=?",
            [detection],
        );
        let mut empty = MomentVerdict {
            backend: "vlm".into(),
            ..MomentVerdict::default()
        };
        add_detector_actions(lib.d(), frame, vocab, &mut empty).unwrap();
        assert!(empty.readings.is_empty());

        // A calibrated decision model's answer is never replaced by the car reader.
        let mut decider = MomentVerdict {
            backend: "decider".into(),
            ..MomentVerdict::default()
        };
        lib.sql(
            "UPDATE detections SET attributes=? WHERE id=?",
            rusqlite::params![json!({"action": ["tyre_smoke"]}).to_string(), detection],
        );
        add_detector_actions(lib.d(), frame, vocab, &mut decider).unwrap();
        assert!(decider.readings.is_empty());
    }

    #[test]
    fn a_re_run_decides_only_the_frames_nobody_has_judged() {
        use crate::testkit::Lib;
        use conrod_core::profile::{Feature, Lanes, Overrides};

        /// Counts the frames it is shown, and fails its first `fail` calls: an
        /// interrupted run leaves exactly those frames without a verdict.
        struct Fake {
            asked: AtomicUsize,
            fail: usize,
        }
        impl MomentJudge for Fake {
            fn name(&self) -> &'static str {
                "fake"
            }
            fn judge(
                &self,
                _context: &str,
                _vocab: &[Moment],
                _image: &str,
            ) -> std::result::Result<MomentVerdict, String> {
                let at = self.asked.fetch_add(1, Ordering::Relaxed);
                if at < self.fail {
                    Err("interrupted".into())
                } else {
                    Ok(MomentVerdict::default())
                }
            }
        }

        let lib = Lib::new("moments-resume");
        let shot = preview(&lib, "frame.jpg");
        // Three keepers; the judge answers two and is cut off at the third.
        for name in ["a1.jpg", "a2.jpg", "a3.jpg"] {
            let id = lib.frame(name, None);
            lib.sql(
                "UPDATE images SET preview_path=?,burst_pick=1 WHERE id=?",
                rusqlite::params![shot, id],
            );
        }
        let mut overrides = Overrides::default();
        overrides.set(Feature::MomentsDetect, Some(true));
        overrides.set(Feature::MomentsRank, Some(false));
        let lanes = Lanes::resolve(ShootPreset::Motorsport, &overrides);
        assert!(lanes.moments_detect, "the run has moments to judge");
        let cfg = Settings::default();
        let feed = Arc::new(IdentifyLive::new(lib.job, 0));
        *lock(&lib.d().identify) = Some(feed.clone());
        let task = lib.d().hub.start("Judging moments", 0);
        let stop = AtomicBool::new(false);
        let judge = Fake {
            asked: AtomicUsize::new(0),
            fail: 1,
        };
        let judged = run_with(
            lib.d(),
            lib.job,
            &stop,
            &task,
            &cfg,
            &lanes,
            "keepers",
            false,
            1,
            &judge,
            None,
        )
        .unwrap();
        assert_eq!(judged, 2, "two frames were decided before the cut-off");
        assert_eq!(judge.asked.load(Ordering::Relaxed), 3);
        let decided: i64 = lib.one(
            "SELECT count(*) FROM images WHERE job_id=? AND moments IS NOT NULL",
            [lib.job],
        );
        assert_eq!(decided, 2, "the answers that came back are kept");

        // The re-run asks only the frame the interrupted pass left undecided,
        // and the DECIDER phase counts that frame, not the whole album.
        let judged = run_with(
            lib.d(),
            lib.job,
            &stop,
            &task,
            &cfg,
            &lanes,
            "keepers",
            false,
            1,
            &judge,
            None,
        )
        .unwrap();
        assert_eq!(judged, 1);
        assert_eq!(
            judge.asked.load(Ordering::Relaxed),
            4,
            "only the undecided frame is asked again"
        );
        let phase = feed.snapshot()["phase"].clone();
        assert_eq!(phase["name"], "moments");
        assert_eq!(
            phase["total"], 1,
            "the DECIDER shows the remaining frames, not the album again"
        );
        assert_eq!(phase["state"], "done");
        let undecided: i64 = lib.one(
            "SELECT count(*) FROM images WHERE job_id=? AND moments IS NULL",
            [lib.job],
        );
        assert_eq!(undecided, 0);
    }

    #[test]
    fn a_frame_names_the_calls_made_for_it_and_only_for_it() {
        assert_eq!(frame_label("D:\\shoot\\IMG_0042.CR3"), "IMG_0042.CR3");
        assert!(thumb_of(None, None).is_none());
        assert!(thumb_of(Some("Z:\\nowhere\\p.jpg"), None).is_none());
        let seen = shown_as("IMG_1.CR3", None, || SHOWN.with(|s| s.borrow().clone()));
        assert_eq!(seen.unwrap().0, "IMG_1.CR3");
        assert!(SHOWN.with(|s| s.borrow().is_none()), "cleared afterwards");
    }

    #[test]
    fn an_auto_album_stores_the_type_suggestion_without_applying_it() {
        use crate::testkit::Lib;
        use conrod_core::profile::{Lanes, Overrides, ShootPreset};

        struct Typer;
        impl MomentJudge for Typer {
            fn name(&self) -> &'static str {
                "fake"
            }
            fn judge(
                &self,
                _context: &str,
                _vocab: &[Moment],
                _image: &str,
            ) -> std::result::Result<MomentVerdict, String> {
                Ok(MomentVerdict::default())
            }
            fn choose(
                &self,
                _context: &str,
                options: &[(&str, &str)],
                _images: &[String],
            ) -> std::result::Result<Option<(String, f64)>, String> {
                assert!(options.iter().any(|(name, _)| *name == "motorsport-meet"));
                Ok(Some(("motorsport-meet".into(), 0.83)))
            }
        }

        let lib = Lib::new("auto-type");
        let shot = preview(&lib, "spread.jpg");
        for name in ["a.jpg", "b.jpg", "c.jpg", "d.jpg"] {
            let id = lib.frame(name, Some(1));
            lib.sql(
                "UPDATE images SET preview_path=? WHERE id=?",
                rusqlite::params![shot, id],
            );
        }
        lib.sql(
            "UPDATE jobs SET settings_json='{\"scan_profile\":\"auto\"}' WHERE id=?",
            [lib.job],
        );
        let lanes = Lanes::resolve(ShootPreset::Auto, &Overrides::default());
        let task = lib.d().hub.start("Judging moments", 0);
        let stop = AtomicBool::new(false);
        let judge = Typer;
        let got = run_type_round(
            lib.d(),
            lib.job,
            &stop,
            &task,
            &Settings::default(),
            &lanes,
            &judge,
            None,
        )
        .unwrap();
        assert_eq!(got, Some(("motorsport-meet".into(), 0.83)));
        let suggested: String = lib.one(
            "SELECT shoot_type_suggested FROM jobs WHERE id=?",
            [lib.job],
        );
        assert_eq!(suggested, "motorsport-meet");
        let confidence: f64 = lib.one(
            "SELECT shoot_type_confidence FROM jobs WHERE id=?",
            [lib.job],
        );
        assert!((confidence - 0.83).abs() < 1e-9);
        // A suggestion is not an application: the album's own type is untouched.
        let profile: String = lib.one(
            "SELECT json_extract(settings_json,'$.scan_profile') FROM jobs WHERE id=?",
            [lib.job],
        );
        assert_eq!(profile, "auto", "the suggestion is shown, never applied");
        let accepted: Option<String> =
            lib.one("SELECT shoot_type_accepted FROM jobs WHERE id=?", [lib.job]);
        assert_eq!(
            accepted, None,
            "nothing was accepted on the photographer's behalf"
        );
    }

    #[test]
    fn a_frames_detector_class_says_whether_it_is_a_car_or_a_bike() {
        use conrod_core::profile::VehicleKind;
        assert_eq!(super::vehicle_kind("car"), VehicleKind::Car);
        assert_eq!(super::vehicle_kind("truck"), VehicleKind::Car);
        assert_eq!(super::vehicle_kind("bus"), VehicleKind::Car);
        assert_eq!(super::vehicle_kind("motorcycle"), VehicleKind::Motorcycle);
        // YOLO calls a lot of motorcycles bicycles; do not guess from that.
        assert_eq!(super::vehicle_kind("bicycle"), VehicleKind::Unknown);
        assert_eq!(super::vehicle_kind(""), VehicleKind::Unknown);
    }

    #[test]
    fn the_type_choices_are_the_v4_groups_in_vocabulary_order() {
        let names: Vec<&str> = TYPE_CHOICES.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            [
                "motorsport-car",
                "motorsport-bike",
                "motorsport-meet",
                "aviation",
                "rail",
                "maritime",
                "heavy-vehicle",
                "sport-field",
                "sport-court",
                "sport-cycling",
                "sport-action",
                "sport-rodeo",
                "sport-equestrian",
                "wildlife-birds",
                "wildlife-mammals",
                "portrait-pets",
                "wedding",
                "portrait",
                "event",
                "concert",
                "landscape",
                "astro",
                "street",
                "nature-macro",
            ]
        );
    }

    #[test]
    fn every_v4_group_maps_to_an_offered_preset_or_none() {
        let settings = Settings::default();
        assert_eq!(
            suggested_preset("motorsport-car", &settings),
            Some(ShootPreset::Motorsport)
        );
        assert_eq!(
            suggested_preset("motorsport-bike", &settings),
            Some(ShootPreset::MotorsportBikeRoad)
        );
        assert_eq!(
            suggested_preset("motorsport-meet", &settings),
            Some(ShootPreset::MotorsportMeet)
        );
        for (group, _) in TYPE_CHOICES {
            if let Some(preset) = suggested_preset(group, &settings) {
                assert_eq!(
                    ShootPreset::from_name(preset.name()),
                    Some(preset),
                    "{group} maps to a preset that is not in the preset list"
                );
                assert!(
                    conrod_core::capabilities::preset_enabled(preset, &settings),
                    "{group} maps to a disabled preset"
                );
            }
        }
        // A non-vehicle group is unsupported by default, and the override is
        // what turns it back into a suggestion.
        assert_eq!(suggested_preset("wedding", &settings), None);
        assert_eq!(suggested_preset("aviation", &settings), None);
        let mut weddings_on = Settings::default();
        weddings_on.preset_overrides.insert("wedding".into(), true);
        assert_eq!(
            suggested_preset("wedding", &weddings_on),
            Some(ShootPreset::Wedding)
        );
        assert_eq!(suggested_preset("not-a-shoot", &settings), None);
    }

    #[test]
    fn an_auto_album_stores_the_preset_the_suggested_group_opens() {
        use crate::testkit::Lib;
        use conrod_core::profile::{Lanes, Overrides};

        struct Typer(&'static str);
        impl MomentJudge for Typer {
            fn name(&self) -> &'static str {
                "fake"
            }
            fn judge(
                &self,
                _context: &str,
                _vocab: &[Moment],
                _image: &str,
            ) -> std::result::Result<MomentVerdict, String> {
                Ok(MomentVerdict::default())
            }
            fn choose(
                &self,
                _context: &str,
                options: &[(&str, &str)],
                _images: &[String],
            ) -> std::result::Result<Option<(String, f64)>, String> {
                assert!(
                    options.iter().any(|(name, _)| *name == self.0),
                    "{} is not offered",
                    self.0
                );
                Ok(Some((self.0.into(), 0.9)))
            }
        }

        let lib = Lib::new("auto-type-group");
        let id = lib.frame("a.jpg", Some(1));
        lib.sql(
            "UPDATE images SET preview_path=? WHERE id=?",
            rusqlite::params![preview(&lib, "spread.jpg"), id],
        );
        lib.sql(
            "UPDATE jobs SET settings_json='{\"scan_profile\":\"auto\"}' WHERE id=?",
            [lib.job],
        );
        let lanes = Lanes::resolve(ShootPreset::Auto, &Overrides::default());
        let task = lib.d().hub.start("Judging moments", 0);
        let got = run_type_round(
            lib.d(),
            lib.job,
            &AtomicBool::new(false),
            &task,
            &Settings::default(),
            &lanes,
            &Typer("motorsport-car"),
            None,
        )
        .unwrap();
        assert_eq!(got, Some(("motorsport".into(), 0.9)));
        let suggested: String = lib.one(
            "SELECT shoot_type_suggested FROM jobs WHERE id=?",
            [lib.job],
        );
        assert_eq!(
            suggested, "motorsport",
            "the job stores the preset the album would open with, not the group"
        );
    }

    #[test]
    fn an_auto_album_rejects_a_name_it_does_not_offer() {
        use crate::testkit::Lib;
        use conrod_core::profile::{Lanes, Overrides};

        struct Typer;
        impl MomentJudge for Typer {
            fn name(&self) -> &'static str {
                "fake"
            }
            fn judge(
                &self,
                _context: &str,
                _vocab: &[Moment],
                _image: &str,
            ) -> std::result::Result<MomentVerdict, String> {
                Ok(MomentVerdict::default())
            }
            fn choose(
                &self,
                _context: &str,
                _options: &[(&str, &str)],
                _images: &[String],
            ) -> std::result::Result<Option<(String, f64)>, String> {
                Ok(Some(("not-a-group".into(), 0.9)))
            }
        }

        let lib = Lib::new("auto-type-unknown");
        let id = lib.frame("a.jpg", Some(1));
        lib.sql(
            "UPDATE images SET preview_path=? WHERE id=?",
            rusqlite::params![preview(&lib, "spread.jpg"), id],
        );
        lib.sql(
            "UPDATE jobs SET settings_json='{\"scan_profile\":\"auto\"}' WHERE id=?",
            [lib.job],
        );
        let lanes = Lanes::resolve(ShootPreset::Auto, &Overrides::default());
        let task = lib.d().hub.start("Judging moments", 0);
        let got = run_type_round(
            lib.d(),
            lib.job,
            &AtomicBool::new(false),
            &task,
            &Settings::default(),
            &lanes,
            &Typer,
            None,
        )
        .unwrap();
        assert_eq!(got, None, "a name the album never offered is refused");
        let suggested: Option<String> = lib.one(
            "SELECT shoot_type_suggested FROM jobs WHERE id=?",
            [lib.job],
        );
        assert_eq!(suggested, None, "nothing is stored on a refusal");
    }

    #[test]
    fn accepting_the_type_marks_it_and_resolves_the_vision_prompts() {
        use crate::testkit::Lib;
        let lib = Lib::new("accept-type-applies");
        lib.sql(
            "UPDATE jobs SET settings_json='{\"scan_profile\":\"auto\"}', shoot_type_suggested='sport-rodeo', shoot_type_confidence=0.83 WHERE id=?",
            [lib.job],
        );
        let out = lib
            .run(
                "accept_type_suggestion",
                json!({"jobId": lib.job, "type": "sport-rodeo"}),
            )
            .unwrap();
        assert_eq!(out["accepted"], true);
        assert_eq!(out["type"], "sport-rodeo");
        let accepted: String =
            lib.one("SELECT shoot_type_accepted FROM jobs WHERE id=?", [lib.job]);
        assert_eq!(accepted, "sport-rodeo");
        let settings = crate::operations::settings(lib.d(), lib.job).unwrap();
        let (vision, context) =
            crate::operations::resolved_vision_settings(lib.d(), lib.job, &settings);
        assert_eq!(vision.scan_profile, "sport-rodeo");
        assert_eq!(context, Some(ShootPreset::SportRodeo.prompt_context()));
    }

    #[test]
    fn accepting_the_type_leaves_read_subjects_and_judged_bursts_alone() {
        use crate::testkit::Lib;
        let lib = Lib::new("accept-type-unrun");
        let read = lib.detection(lib.frame("read.jpg", Some(3)), "vehicle", 0.9);
        lib.sql(
            "UPDATE detections SET attributes='{\"make\":\"Honda\"}',plate='ABC123',read_at=1,reviewed=1 WHERE id=?",
            [read],
        );
        let judged = lib.frame("judged.jpg", Some(4));
        lib.sql(
            "UPDATE images SET moments='{\"peak\":0.9}' WHERE id=?",
            [judged],
        );
        lib.sql(
            "UPDATE jobs SET settings_json='{\"scan_profile\":\"auto\"}' WHERE id=?",
            [lib.job],
        );
        lib.run(
            "accept_type_suggestion",
            json!({"jobId": lib.job, "type": "wedding"}),
        )
        .unwrap();
        let attributes: String = lib.one("SELECT attributes FROM detections WHERE id=?", [read]);
        assert_eq!(attributes, "{\"make\":\"Honda\"}");
        let plate: String = lib.one("SELECT plate FROM detections WHERE id=?", [read]);
        assert_eq!(plate, "ABC123");
        let reviewed: i64 = lib.one("SELECT reviewed FROM detections WHERE id=?", [read]);
        assert_eq!(reviewed, 1, "a reviewed subject is never read again");
        let moments: String = lib.one("SELECT moments FROM images WHERE id=?", [judged]);
        assert_eq!(
            moments, "{\"peak\":0.9}",
            "a judged burst is not re-decided"
        );
    }

    #[test]
    fn an_unknown_shoot_type_is_refused() {
        use crate::testkit::Lib;
        let lib = Lib::new("accept-type-invalid");
        lib.sql(
            "UPDATE jobs SET settings_json='{\"scan_profile\":\"auto\"}' WHERE id=?",
            [lib.job],
        );
        let err = lib
            .run(
                "accept_type_suggestion",
                json!({"jobId": lib.job, "type": "not-a-shoot"}),
            )
            .unwrap_err();
        assert!(err.contains("Unknown shoot type"), "{err}");
        let err = lib
            .run(
                "accept_type_suggestion",
                json!({"jobId": lib.job, "type": "auto"}),
            )
            .unwrap_err();
        assert!(err.contains("Unknown shoot type"), "{err}");
        let accepted: Option<String> =
            lib.one("SELECT shoot_type_accepted FROM jobs WHERE id=?", [lib.job]);
        assert_eq!(accepted, None, "nothing is accepted on a refusal");
    }

    #[test]
    fn a_finished_album_has_no_vision_left_to_affect() {
        use crate::testkit::Lib;
        let lib = Lib::new("accept-type-finished");
        lib.sql(
            "UPDATE jobs SET status='done', settings_json='{\"scan_profile\":\"auto\"}', shoot_type_suggested='wedding' WHERE id=?",
            [lib.job],
        );
        let out = lib
            .run(
                "accept_type_suggestion",
                json!({"jobId": lib.job, "type": "wedding"}),
            )
            .unwrap();
        assert_eq!(out["accepted"], false);
        assert!(
            out["note"].as_str().unwrap().contains("already run"),
            "{out}"
        );
        let accepted: Option<String> =
            lib.one("SELECT shoot_type_accepted FROM jobs WHERE id=?", [lib.job]);
        assert_eq!(accepted, None, "a finished album is a no-op");
    }

    #[test]
    fn a_hand_set_type_wins_until_the_photographer_accepts() {
        use crate::testkit::Lib;
        let lib = Lib::new("accept-type-hand-set");
        lib.sql(
            "UPDATE jobs SET settings_json='{\"scan_profile\":\"portrait\"}', shoot_type_suggested='motorsport' WHERE id=?",
            [lib.job],
        );
        let settings = crate::operations::settings(lib.d(), lib.job).unwrap();
        let (before, context) =
            crate::operations::resolved_vision_settings(lib.d(), lib.job, &settings);
        assert_eq!(before.scan_profile, "portrait");
        assert_eq!(
            context, None,
            "the shown suggestion is never applied silently"
        );

        lib.run(
            "accept_type_suggestion",
            json!({"jobId": lib.job, "type": "motorsport"}),
        )
        .unwrap();
        let settings = crate::operations::settings(lib.d(), lib.job).unwrap();
        let (after, context) =
            crate::operations::resolved_vision_settings(lib.d(), lib.job, &settings);
        assert_eq!(
            after.scan_profile, "motorsport",
            "the explicit accept replaces the hand-set type for vision"
        );
        assert_eq!(context, Some(ShootPreset::Motorsport.prompt_context()));
    }

    #[test]
    fn a_typed_album_asks_a_sample_of_each_burst_and_skips_judged_frames() {
        use crate::testkit::Lib;
        use conrod_core::profile::{Lanes, Overrides, ShootPreset};

        struct Counter(AtomicUsize);
        impl MomentJudge for Counter {
            fn name(&self) -> &'static str {
                "fake"
            }
            fn judge(
                &self,
                _context: &str,
                _vocab: &[Moment],
                _image: &str,
            ) -> std::result::Result<MomentVerdict, String> {
                self.0.fetch_add(1, Ordering::Relaxed);
                Ok(MomentVerdict::default())
            }
        }

        let lib = Lib::new("type-round-sample");
        let shot = preview(&lib, "frame.jpg");
        // Four frames in one burst; the first already carries a verdict.
        let ids: Vec<i64> = ["a1.jpg", "a2.jpg", "a3.jpg", "a4.jpg"]
            .iter()
            .map(|name| lib.frame(name, Some(7)))
            .collect();
        for id in &ids {
            lib.sql(
                "UPDATE images SET preview_path=? WHERE id=?",
                rusqlite::params![shot, id],
            );
        }
        lib.sql(
            "UPDATE images SET moments='{\"backend\":\"fake\"}' WHERE id=?",
            [ids[0]],
        );
        let lanes = Lanes::resolve(ShootPreset::Motorsport, &Overrides::default());
        let task = lib.d().hub.start("Judging moments", 0);
        let stop = AtomicBool::new(false);
        let judge = Counter(AtomicUsize::new(0));
        run_type_round(
            lib.d(),
            lib.job,
            &stop,
            &task,
            &Settings::default(),
            &lanes,
            &judge,
            None,
        )
        .unwrap();
        assert_eq!(
            judge.0.load(Ordering::Relaxed),
            3,
            "the judged frame is skipped; the other three are asked"
        );
        let judged: i64 = lib.one(
            "SELECT count(*) FROM images WHERE job_id=? AND moments IS NOT NULL",
            [lib.job],
        );
        assert_eq!(judged, 4, "every sampled frame now carries its verdict");
    }

    #[test]
    fn the_type_round_asks_a_meets_frames_with_the_vocabulary_for_their_vehicle() {
        use crate::testkit::Lib;
        use conrod_core::profile::{Lanes, Overrides, ShootPreset};
        use std::sync::Mutex;

        /// Records each request's context and question keys, in the order asked.
        struct Recorder(Mutex<Vec<(String, Vec<&'static str>)>>);
        impl MomentJudge for Recorder {
            fn name(&self) -> &'static str {
                "fake"
            }
            fn judge(
                &self,
                context: &str,
                vocab: &[Moment],
                _image: &str,
            ) -> std::result::Result<MomentVerdict, String> {
                let keys = vocab.iter().map(|m| m.key).collect();
                lock(&self.0).push((context.to_string(), keys));
                Ok(MomentVerdict::default())
            }
        }

        let lib = Lib::new("type-round-meet-route");
        let shot = preview(&lib, "frame.jpg");
        // One car and one motorcycle, each in its own burst so both are sampled.
        let car = lib.frame("car.jpg", Some(11));
        let bike = lib.frame("bike.jpg", Some(12));
        for id in [car, bike] {
            lib.sql(
                "UPDATE images SET preview_path=? WHERE id=?",
                rusqlite::params![shot, id],
            );
        }
        let car_box = lib.detection(car, "vehicle", 0.9);
        let bike_box = lib.detection(bike, "motorcycle", 0.9);
        for id in [car_box, bike_box] {
            lib.sql(
                "UPDATE detections SET crop_path='Z:\\crop.jpg' WHERE id=?",
                [id],
            );
        }
        let lanes = Lanes::resolve(ShootPreset::MotorsportMeet, &Overrides::default());
        let task = lib.d().hub.start("Judging moments", 0);
        let judge = Recorder(Mutex::new(Vec::new()));
        run_type_round(
            lib.d(),
            lib.job,
            &AtomicBool::new(false),
            &task,
            &Settings::default(),
            &lanes,
            &judge,
            None,
        )
        .unwrap();

        let asked = lock(&judge.0);
        assert_eq!(asked.len(), 2, "one request per sampled frame");
        let (car_context, car_keys) = &asked[0];
        let (bike_context, bike_keys) = &asked[1];
        assert_eq!(*car_context, ShootPreset::MotorsportMeet.prompt_context());
        assert!(car_keys.contains(&"engine_bay"), "{car_keys:?}");
        assert!(!car_keys.contains(&"bike_detail"), "{car_keys:?}");
        assert_eq!(
            *bike_context,
            ShootPreset::MotorsportBikeMeet.prompt_context()
        );
        assert!(bike_keys.contains(&"bike_detail"), "{bike_keys:?}");
        assert!(!bike_keys.contains(&"engine_bay"), "{bike_keys:?}");
    }

    #[test]
    fn a_rejudge_asks_frames_that_already_carry_a_verdict() {
        use crate::testkit::Lib;
        let lib = Lib::new("moments-rejudge");
        let judged = lib.frame("a.jpg", Some(1));
        let fresh = lib.frame("b.jpg", Some(1));
        lib.sql(
            "UPDATE images SET burst_pick=1,moments='{\"backend\":\"x\",\"readings\":[]}' WHERE id=?",
            [judged],
        );
        lib.sql("UPDATE images SET burst_pick=1 WHERE id=?", [fresh]);
        let ids = |rows: Vec<Value>| -> Vec<i64> {
            rows.iter().map(|r| r["id"].as_i64().unwrap()).collect()
        };
        assert_eq!(
            ids(pending(lib.d(), lib.job, false, false).unwrap()),
            vec![fresh],
            "a first run leaves the judged frame alone"
        );
        assert_eq!(
            ids(pending(lib.d(), lib.job, false, true).unwrap()),
            vec![judged, fresh],
            "a rejudge asks every keeper frame again"
        );
    }

    #[test]
    fn a_moment_request_reaches_the_service_with_its_questions_in_order() {
        // A turned-off service refuses without touching the GPU, but only after the
        // request is built exactly as the judge builds it: tags in vocabulary order.
        let vocab = vocabulary(ShootPreset::Wedding);
        let request = conrod_core::decision::moment_request("Weddings.", vocab, vec![]);
        let first = request.questions.keys().next().unwrap();
        assert_eq!(first, &conrod_core::decision::moment_id(vocab[0].key));
        let err = leaked_service()
            .decide("IMG_1", None, &request)
            .unwrap_err();
        assert!(err.contains("turned off"), "{err}");
    }

    #[test]
    fn skipping_decision_stops_type_round_moments_and_peaks_without_asking_the_judge() {
        use crate::testkit::Lib;
        use conrod_core::profile::{Lanes, Overrides};

        struct CountingJudge {
            asked: AtomicUsize,
            skip_after_first: Option<Arc<crate::stage_control::StageControl>>,
        }
        impl MomentJudge for CountingJudge {
            fn name(&self) -> &'static str {
                "fake"
            }
            fn judge(
                &self,
                _context: &str,
                _vocab: &[Moment],
                _image: &str,
            ) -> std::result::Result<MomentVerdict, String> {
                self.asked.fetch_add(1, Ordering::Relaxed);
                if let Some(control) = &self.skip_after_first {
                    control.set_skipped(IDENTIFY_DECISION, true);
                }
                Ok(MomentVerdict::default())
            }
            fn choose(
                &self,
                _context: &str,
                _options: &[(&str, &str)],
                _images: &[String],
            ) -> std::result::Result<Option<(String, f64)>, String> {
                self.asked.fetch_add(1, Ordering::Relaxed);
                Ok(Some(("motorsport".into(), 0.9)))
            }
            fn peak(
                &self,
                _context: &str,
                images: &[String],
            ) -> std::result::Result<Option<Vec<f64>>, String> {
                self.asked.fetch_add(1, Ordering::Relaxed);
                Ok(Some(vec![0.9; images.len()]))
            }
        }

        let lib = Lib::new("decision-skip");
        let shot = preview(&lib, "shot.jpg");
        for (name, burst) in [
            ("a1.jpg", 1),
            ("a2.jpg", 1),
            ("a3.jpg", 1),
            ("b1.jpg", 2),
            ("b2.jpg", 2),
        ] {
            let id = lib.frame(name, Some(burst));
            lib.sql(
                "UPDATE images SET preview_path=?, burst_pick=1 WHERE id=?",
                rusqlite::params![shot, id],
            );
        }
        let control = lib.d().stage_control(lib.job);
        control.set_skipped(IDENTIFY_DECISION, true);

        let cfg = Settings::default();
        let motorsport = Lanes::resolve(ShootPreset::Motorsport, &Overrides::default());
        let auto = Lanes::resolve(ShootPreset::Auto, &Overrides::default());
        let task = lib.d().hub.start("Judging moments", 0);
        let stop = AtomicBool::new(false);
        let judge = CountingJudge {
            asked: AtomicUsize::new(0),
            skip_after_first: None,
        };

        assert!(run_type_round(
            lib.d(),
            lib.job,
            &stop,
            &task,
            &cfg,
            &motorsport,
            &judge,
            None,
        )
        .unwrap()
        .is_none());
        assert!(
            run_type_round(lib.d(), lib.job, &stop, &task, &cfg, &auto, &judge, None,)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            run_with(
                lib.d(),
                lib.job,
                &stop,
                &task,
                &cfg,
                &motorsport,
                "keepers",
                false,
                1,
                &judge,
                None,
            )
            .unwrap(),
            0
        );
        peaks(
            lib.d(),
            lib.job,
            &stop,
            &task,
            &judge,
            "Motorsport.",
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            judge.asked.load(Ordering::Relaxed),
            0,
            "a skipped Decision stage never asks the judge"
        );

        // Live skip between asks: after the first frame in run_type_round sets
        // skip, the remaining sampled frames are not asked.
        control.set_skipped(IDENTIFY_DECISION, false);
        let live_judge = CountingJudge {
            asked: AtomicUsize::new(0),
            skip_after_first: Some(control.clone()),
        };
        run_type_round(
            lib.d(),
            lib.job,
            &stop,
            &task,
            &cfg,
            &motorsport,
            &live_judge,
            None,
        )
        .unwrap();
        assert_eq!(
            live_judge.asked.load(Ordering::Relaxed),
            1,
            "skipping mid-round stops at the next ask boundary"
        );
    }

    #[test]
    fn thumb_of_falls_back_to_thumbnail_when_preview_is_missing() {
        let lib = crate::testkit::Lib::new("moments_thumb_fallback");
        let thumb_path = preview(&lib, "thumb-1.jpg");
        let preview_path = preview(&lib, "preview-1.jpg");
        assert_eq!(
            thumb_of(None, Some(&thumb_path)),
            Some(PathBuf::from(&thumb_path)),
            "freshly scanned frames only have thumb_path on disk"
        );
        assert_eq!(
            thumb_of(Some("does-not-exist.jpg"), Some(&thumb_path)),
            Some(PathBuf::from(&thumb_path))
        );
        assert_eq!(
            thumb_of(Some(&preview_path), Some(&thumb_path)),
            Some(PathBuf::from(&preview_path)),
            "preview_path wins when it exists on disk"
        );
        assert_eq!(thumb_of(None, None), None);
    }

    /// Regression for #17: `tyre_smoke` may only survive when a road vehicle
    /// (car/truck/bus/motorcycle) was actually detected, on both the
    /// whole-frame judge path and the detector-action fill path. Controlled
    /// fake judges on a scratch library; no model evaluation claimed.
    #[test]
    fn tyre_smoke_requires_a_detected_road_vehicle_in_both_paths() {
        use crate::testkit::Lib;
        use conrod_core::moments::{lift, vocabulary};
        use conrod_core::profile::{Feature, Lanes, Overrides, ShootPreset};

        struct FixedJudge(MomentVerdict);
        impl MomentJudge for FixedJudge {
            fn name(&self) -> &'static str {
                "fake"
            }
            fn judge(
                &self,
                _context: &str,
                _vocab: &[Moment],
                _image: &str,
            ) -> std::result::Result<MomentVerdict, String> {
                Ok(self.0.clone())
            }
        }
        fn verdict(tags: &[&str]) -> MomentVerdict {
            MomentVerdict {
                backend: "vlm".into(),
                readings: tags
                    .iter()
                    .map(|tag| MomentReading {
                        tag: (*tag).into(),
                        p: 0.95,
                        calibrated: true,
                    })
                    .collect(),
                strength: Some(0.8),
                peak: None,
            }
        }
        fn frame(lib: &Lib, shot: &str, name: &str, burst: i64) -> i64 {
            let id = lib.frame(name, Some(burst));
            lib.sql(
                "UPDATE images SET preview_path=?,burst_pick=1 WHERE id=?",
                rusqlite::params![shot, id],
            );
            id
        }
        fn det(lib: &Lib, frame: i64, region: &str, cls: &str, actions: &[&str], rejected: i64) {
            let id = lib.detection(frame, region, 0.9);
            lib.sql(
                "UPDATE detections SET cls=?,attributes=?,rejected=? WHERE id=?",
                rusqlite::params![cls, json!({"action": actions}).to_string(), rejected, id],
            );
        }

        let lib = Lib::new("smoke17-tyre-smoke-guard");
        let shot = preview(&lib, "shot.jpg");
        let none = frame(&lib, &shot, "none.jpg", 1);
        let person = frame(&lib, &shot, "person.jpg", 2);
        det(
            &lib,
            person,
            "person",
            "person",
            &["tyre_smoke", "wheel_lift"],
            0,
        );
        let aircraft = frame(&lib, &shot, "aircraft.jpg", 3);
        det(&lib, aircraft, "vehicle", "airplane", &["tyre_smoke"], 0);
        let rejected = frame(&lib, &shot, "rejected.jpg", 4);
        det(&lib, rejected, "vehicle", "car", &["tyre_smoke"], 1);
        let car = frame(&lib, &shot, "car.jpg", 5);
        det(&lib, car, "vehicle", "car", &["tyre_smoke"], 0);
        let moto = frame(&lib, &shot, "moto.jpg", 6);
        det(&lib, moto, "vehicle", "motorcycle", &["tyre_smoke"], 0);
        // `tyre_smoke` was read off the person; an unrelated car is also present.
        let mixed = frame(&lib, &shot, "mixed.jpg", 7);
        det(&lib, mixed, "person", "person", &["tyre_smoke"], 0);
        det(&lib, mixed, "vehicle", "car", &["wheel_lift"], 0);
        // No tyre_smoke anywhere: a truly empty fill keeps the judge strength.
        let unrelated = frame(&lib, &shot, "unrelated.jpg", 8);
        det(&lib, unrelated, "vehicle", "car", &["bogus_tag"], 0);

        let mut overrides = Overrides::default();
        overrides.set(Feature::MomentsDetect, Some(true));
        overrides.set(Feature::MomentsRank, Some(false));
        let lanes = Lanes::resolve(ShootPreset::MotorsportTrack, &overrides);
        let cfg = Settings::default();
        let stop = AtomicBool::new(false);
        let track = vocabulary(ShootPreset::MotorsportTrack);
        let stored = |id: i64| -> MomentVerdict {
            let text: Option<String> = lib.one("SELECT moments FROM images WHERE id=?", [id]);
            MomentVerdict::from_json(text.as_deref().unwrap_or_default())
        };
        fn tags(v: &MomentVerdict) -> Vec<&str> {
            v.readings.iter().map(|r| r.tag.as_str()).collect()
        }
        let run = |judge: &FixedJudge, rejudge: bool| {
            let task = lib.d().hub.start("Judging moments", 0);
            run_with(
                lib.d(),
                lib.job,
                &stop,
                &task,
                &cfg,
                &lanes,
                "keepers",
                rejudge,
                1,
                judge,
                None,
            )
            .unwrap()
        };

        // Detector-fill path: an empty verdict is filled from stored action
        // tags. `tyre_smoke` counts only from its own road-vehicle detection.
        assert_eq!(run(&FixedJudge(verdict(&[])), false), 8);
        assert!(tags(&stored(none)).is_empty(), "no detections");
        assert_eq!(
            stored(none).strength,
            Some(0.8),
            "truly empty input: strength kept as before"
        );
        assert!(
            tags(&stored(unrelated)).is_empty(),
            "non-smoke tags only: nothing fills"
        );
        assert_eq!(
            stored(unrelated).strength,
            Some(0.8),
            "no tyre_smoke was rejected: strength kept"
        );
        assert_eq!(
            tags(&stored(person)),
            ["wheel_lift"],
            "person tyre_smoke dropped, unrelated tag kept"
        );
        assert_eq!(
            stored(person).strength,
            Some(0.8),
            "not emptied: strength kept"
        );
        assert!(
            tags(&stored(aircraft)).is_empty(),
            "airplane is not a road vehicle"
        );
        assert_eq!(
            stored(aircraft).strength,
            None,
            "only tyre_smoke was supplied and rejected: strength cleared"
        );
        assert!(
            tags(&stored(rejected)).is_empty(),
            "rejected car does not count"
        );
        assert_eq!(
            stored(rejected).strength,
            None,
            "only tyre_smoke was supplied and rejected: strength cleared"
        );
        assert_eq!(tags(&stored(car)), ["tyre_smoke"]);
        assert_eq!(tags(&stored(moto)), ["tyre_smoke"]);
        assert_eq!(
            tags(&stored(mixed)),
            ["wheel_lift"],
            "tyre_smoke read off the person is not rescued by the unrelated car"
        );
        assert_eq!(
            stored(mixed).strength,
            Some(0.8),
            "wheel_lift kept the verdict non-empty: strength kept"
        );
        assert!(lift(&stored(car), track, 0.85).is_some());
        assert!(lift(&stored(aircraft), track, 0.85).is_none());

        // Whole-frame judge path: the judge says `tyre_smoke` outright.
        assert_eq!(run(&FixedJudge(verdict(&["tyre_smoke"])), true), 8);
        for id in [none, person, aircraft, rejected] {
            let v = stored(id);
            assert!(
                v.readings.is_empty(),
                "tyre_smoke dropped without a road vehicle"
            );
            assert_eq!(
                v.strength, None,
                "filtering emptied readings: strength cleared"
            );
            assert!(lift(&v, track, 0.85).is_none());
        }
        for id in [car, moto, mixed, unrelated] {
            let v = stored(id);
            assert_eq!(tags(&v), ["tyre_smoke"], "a road vehicle is present");
            assert_eq!(v.strength, Some(0.8));
            assert!(v.readings[0].calibrated, "calibrated reading preserved");
        }

        // Aviation's own tag is untouched by this guard.
        assert_eq!(
            run(
                &FixedJudge(verdict(&["tyre_smoke", "touchdown_smoke"])),
                true
            ),
            8
        );
        assert_eq!(tags(&stored(none)), ["touchdown_smoke"]);
        assert_eq!(
            stored(none).strength,
            Some(0.8),
            "not emptied: strength kept"
        );
        assert_eq!(tags(&stored(car)), ["tyre_smoke", "touchdown_smoke"]);

        // A failed rejudge must report the write error and leave the previous
        // verdict intact, without leaving a live phase on screen.
        lib.sql(
            "CREATE TRIGGER block_moments BEFORE UPDATE OF moments ON images
             BEGIN SELECT RAISE(ABORT, 'blocked moment write'); END",
            [],
        );
        let feed = Arc::new(IdentifyLive::new(lib.job, 0));
        *lock(&lib.d().identify) = Some(feed.clone());
        let task = lib.d().hub.start("Judging moments", 0);
        let error = run_with(
            lib.d(),
            lib.job,
            &stop,
            &task,
            &cfg,
            &lanes,
            "keepers",
            true,
            2,
            &FixedJudge(verdict(&["tyre_smoke"])),
            None,
        )
        .unwrap_err();
        assert!(error.contains("blocked moment write"), "{error}");
        assert_eq!(tags(&stored(none)), ["touchdown_smoke"]);
        assert!(feed.snapshot()["phase"].is_null());
    }

    #[test]
    fn stop_ends_the_decision_stage_while_it_waits_for_a_rate_limit() {
        use crate::testkit::{until, Lib, RateLimited};
        let lib = Lib::new("moments-wait");
        let service = RateLimited::start();
        service.serve(&lib);
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {
                "scan_profile": "wedding",
                "use_vlm": true,
                "vlm_inherit": 1,
                "use_decider": false,
            }}),
        )
        .unwrap();
        let frame = lib.frame("a.jpg", Some(1));
        lib.sql(
            "UPDATE images SET burst_pick=1,preview_path=? WHERE id=?",
            rusqlite::params![preview(&lib, "a.jpg"), frame],
        );
        let cfg = crate::operations::settings(lib.d(), lib.job).unwrap();
        let task = lib.d().hub.start("moments", 0);
        let stop = Arc::new(AtomicBool::new(false));
        let run = {
            let (d, job, stop, cfg) = (lib.d().clone(), lib.job, stop.clone(), cfg.clone());
            std::thread::spawn(move || {
                let mut counted = Ok(0);
                d.as_reading(
                    job,
                    &stop,
                    |paces| {
                        let progress = crate::progress::for_reading(job, &cfg, |_| true, paces);
                        progress.begin();
                        progress
                    },
                    || {
                        counted =
                            super::run(&d, job, &stop, &task, &cfg, &cfg.lanes(), "keepers", false);
                        Ok(())
                    },
                )
                .unwrap();
                counted
            })
        };
        let progress = lib.until_waiting();
        assert_eq!(progress.snapshot().waiting.unwrap().service, "OpenCode");
        assert!(!run.is_finished(), "still waiting");

        let pressed = std::time::Instant::now();
        stop.store(true, Ordering::Relaxed);
        until("Stop ends the Decision stage", || run.is_finished());
        assert!(pressed.elapsed() < std::time::Duration::from_secs(3));
        assert_eq!(run.join().unwrap().unwrap(), 0, "nothing was judged");
        let stored: Option<String> = lib.one("SELECT moments FROM images WHERE id=?", [frame]);
        assert!(stored.is_none(), "the frame stays unjudged");
        assert_eq!(progress.snapshot().waiting, None, "Stop ends the wait");
    }
}
