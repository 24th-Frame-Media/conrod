//! The scan's own report of itself: which stage is running, how fast, what is
//! coming out, and what every worker of every pool is doing.
//!
//! The pools call into this from their hot loop, so every method is a short
//! lock and a few assignments -- no formatting, no allocation except the file
//! name a worker is on. The app asks for a snapshot four times a second and
//! sends it as one event; the frontend draws the scan screen from that.

use crate::pace::{self, Gauge, Meter, Paces};
use conrod_core::profile::ShootPreset;
use conrod_core::progress::{
    Found, LiveFrame, Overall, Pipeline, ScanProgress, StageNode, Waiting, WorkerLane,
    IDENTIFY_DECISION, IDENTIFY_OCR, IDENTIFY_VISION, LEGACY_IDENTIFY, READ_PLATES, TAG_ANGLES,
};
use conrod_core::workflow::StageId;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Unix epoch milliseconds, for a worker's `last_report_at`.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

/// One stage node, as the scan lays it out before it starts.
#[derive(Debug, Clone)]
pub struct StageSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub model: String,
    pub device: String,
    pub workers: u32,
    /// Switched off for this album: it starts `skipped`, with no counters.
    pub skipped: bool,
}

impl StageSpec {
    /// A stage of the flowchart, with its model and device filled in
    /// once the session is loaded.
    pub fn new(id: &'static str, workers: u32) -> StageSpec {
        let label = StageId::from_str(id).map_or(id, |stage| stage.label());
        StageSpec {
            id,
            label,
            model: String::new(),
            device: String::new(),
            workers,
            skipped: false,
        }
    }

    /// A sub-stage the album switched off: no workers, no counters.
    pub fn off(mut self) -> StageSpec {
        self.skipped = true;
        self.workers = 0;
        self
    }
}

#[derive(Debug)]
struct StageState {
    id: &'static str,
    label: &'static str,
    model: String,
    device: String,
    workers_total: u32,
    /// The worker count the scan laid this stage out with; an un-skip restores
    /// it after a skip zeroed the live count.
    workers_planned: u32,
    done: u64,
    total: u64,
    /// Somebody said how much this stage has in front of it. Until then a
    /// total of zero means "not known", not "nothing".
    counted: bool,
    errors: u64,
    status: &'static str,
    error: Option<String>,
    /// The plain line skipping this stage would show; `None` when it cannot be
    /// skipped.
    skip_consequence: Option<&'static str>,
    /// Workers of this stage held at its pause point right now.
    parked: u32,
    /// Seconds all of them were held while other stages went on.
    held: f64,
    meter: Meter,
}

/// One item every so many seconds, as items per second.
fn rate_of(meter: &Meter) -> f64 {
    meter.pace().map_or(0.0, |(seconds, _)| 1.0 / seconds)
}

/// Seconds until `total`, at the meter's pace.
fn left_of(meter: &Meter, done: u64, total: u64) -> Option<f64> {
    meter
        .pace()
        .filter(|_| total > done)
        .map(|(seconds, _)| (total - done) as f64 * seconds)
}

/// `state` of a lane, as a number so a lane update never allocates.
const IDLE: u8 = 0;
const BUSY: u8 = 1;
const WAITING: u8 = 2;
const FAILED: u8 = 3;

#[derive(Debug)]
struct LaneState {
    /// The pool this lane belongs to; also where it rests when idle.
    pool: &'static str,
    index: u32,
    /// The stage it is inside right now (or its pool's home stage when idle).
    stage: &'static str,
    state: u8,
    waiting_for: Option<&'static str>,
    file: Option<String>,
    step: Option<&'static str>,
    since: Instant,
    /// Epoch milliseconds of the last report, for the screen's stalled check.
    last_report_at: i64,
    /// The frame the lane holds, filled in by the worker as it learns things.
    /// Dropped whenever the lane moves to another file or goes idle.
    current: Option<LiveFrame>,
}

impl LaneState {
    fn new(pool: &'static str, index: usize) -> Self {
        Self {
            pool,
            index: index as u32,
            stage: pool,
            state: IDLE,
            waiting_for: None,
            file: None,
            step: None,
            since: Instant::now(),
            last_report_at: now_ms(),
            current: None,
        }
    }
}

/// The most lanes one pool can have: a worker that reports beyond the layout
/// gets a lane of its own, a runaway index does not.
const MOST_LANES: usize = 64;

/// The lane of `pool`'s worker `index`. How many workers an identify stage gets
/// is settled only when it starts, so one the layout did not foresee is added.
/// The header pass's lanes are laid out exactly and are gone when it is over.
fn lane_of<'a>(
    lanes: &'a mut Vec<LaneState>,
    pool: &'static str,
    index: usize,
) -> Option<&'a mut LaneState> {
    let found = lanes
        .iter()
        .position(|lane| lane.pool == pool && lane.index as usize == index);
    let at = match found {
        Some(at) => at,
        None if pool == "seed" || index >= MOST_LANES => return None,
        None => {
            lanes.push(LaneState::new(pool, index));
            lanes.len() - 1
        }
    };
    lanes.get_mut(at)
}

/// The header pass before the cull ("Reading capture times"): files read so
/// far, of how many, and how fast.
#[derive(Default)]
struct SeedCount {
    /// Files an earlier run already read headers for. This run's own ticks
    /// are relative to what is left; `done`/`total` here include these.
    base: u64,
    done: u64,
    total: u64,
    /// Its count is known, or it is known not to run.
    counted: bool,
    ended: bool,
    meter: Meter,
}

/// The pass over the whole album once its subjects are named: grouping by
/// looks, re-shot frames, the last picks and the learned order. It has no
/// counter of its own; it is done when it is over.
#[derive(Default)]
struct LastPass {
    planned: bool,
    running: bool,
    done: bool,
}

/// Working time: it stands still while everything is held at a pause.
struct Clock {
    seen: Instant,
    worked: f64,
}

impl Clock {
    /// The seconds since the last look, and the working time with them.
    fn look(&mut self, held: bool) -> (f64, f64) {
        let passed = self.seen.elapsed().as_secs_f64();
        self.seen = Instant::now();
        if !held {
            self.worked += passed;
        }
        (passed, self.worked)
    }
}

pub struct Progress {
    job: i64,
    /// Declarative workflow id (`"subjects"` or `"dealership"`), when laid out
    /// from a [`conrod_core::workflow::WorkflowSpec`].
    workflow_id: Option<String>,
    /// It only reads an album that was scanned before.
    reading: bool,
    clock: Mutex<Clock>,
    stages: Mutex<Vec<StageState>>,
    lanes: Mutex<Vec<LaneState>>,
    found: Mutex<Found>,
    /// Index into `stages` the whole scan is on: the phase, for the header.
    phase: AtomicUsize,
    state: Mutex<&'static str>,
    /// The photographer holds the whole run.
    paused: AtomicBool,
    finished: AtomicBool,
    final_sent: AtomicBool,
    /// The photos this run covers, those of an earlier run included.
    album: AtomicU64,
    seed: Mutex<SeedCount>,
    last_pass: Mutex<LastPass>,
    gauge: Mutex<Gauge>,
    /// The kind of drive the photos are on, once the scan has looked.
    drive: Mutex<Option<&'static str>>,
    /// Services that asked a stage to wait, one entry per stage and service.
    waits: Mutex<Vec<Wait>>,
}

/// One service a stage waits for until `until` (epoch seconds).
struct Wait {
    stage: &'static str,
    service: String,
    reason: String,
    until: f64,
}

impl Progress {
    /// Lay out the pipeline. `stages` is the flowchart, `pools` is
    /// `(home stage, workers)` per worker pool: each pool gets one lane per
    /// worker, which rests on its home stage when idle. `paces` is how fast
    /// earlier scans were.
    pub fn new(
        job: i64,
        stages: Vec<StageSpec>,
        pools: &[(&'static str, usize)],
        paces: Paces,
    ) -> Arc<Progress> {
        Arc::new(Progress::laid_out(job, stages, pools, paces))
    }

    fn laid_out(
        job: i64,
        stages: Vec<StageSpec>,
        pools: &[(&'static str, usize)],
        paces: Paces,
    ) -> Progress {
        let mut lanes = Vec::new();
        for &(pool, workers) in pools {
            for index in 0..workers.max(1) {
                lanes.push(LaneState::new(pool, index));
            }
        }
        Progress {
            job,
            workflow_id: None,
            reading: false,
            clock: Mutex::new(Clock {
                seen: Instant::now(),
                worked: 0.0,
            }),
            stages: Mutex::new(
                stages
                    .into_iter()
                    .map(|s| StageState {
                        id: s.id,
                        label: s.label,
                        model: s.model,
                        device: s.device,
                        workers_total: s.workers,
                        workers_planned: s.workers,
                        done: 0,
                        total: 0,
                        counted: false,
                        errors: 0,
                        status: if s.skipped { "skipped" } else { "pending" },
                        error: None,
                        skip_consequence: conrod_core::progress::skip_consequence(s.id),
                        parked: 0,
                        held: 0.0,
                        meter: Meter::default(),
                    })
                    .collect(),
            ),
            lanes: Mutex::new(lanes),
            found: Mutex::new(Found::default()),
            phase: AtomicUsize::new(0),
            state: Mutex::new("running"),
            paused: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            final_sent: AtomicBool::new(false),
            album: AtomicU64::new(0),
            seed: Mutex::new(SeedCount::default()),
            last_pass: Mutex::new(LastPass::default()),
            gauge: Mutex::new(Gauge::new(paces)),
            drive: Mutex::new(None),
            waits: Mutex::new(Vec::new()),
        }
    }

    /// How many photos this run covers. What a stage will have in front of it
    /// is estimated from this until the stage knows itself.
    pub fn album(&self, photos: u64) {
        self.album.store(photos, Ordering::Relaxed);
    }

    /// The photographer paused or resumed the whole run.
    pub fn paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    /// The run ends with a pass over the whole album after the subjects are
    /// named.
    pub fn plan_last_pass(&self) {
        crate::lock(&self.last_pass).planned = true;
    }

    /// The last pass has begun: the scan is finishing up.
    pub fn begin_last_pass(&self) {
        let mut last = crate::lock(&self.last_pass);
        last.planned = true;
        last.running = true;
    }

    pub fn end_last_pass(&self) {
        let mut last = crate::lock(&self.last_pass);
        last.running = false;
        last.done = last.planned;
    }

    /// Keep what this run measured, for the next scan's time left.
    pub fn remember(&self, root: &std::path::Path) {
        let measured = {
            let stages = crate::lock(&self.stages);
            let steps = self.steps(&stages, &crate::lock(&self.lanes), &crate::lock(&self.seed));
            crate::lock(&self.gauge).measured(self.album.load(Ordering::Relaxed) as f64, &steps)
        };
        Paces::remember(root, &measured);
    }

    /// The stage the header shows, e.g. `detect` while frames are going
    /// through the cull lane.
    pub fn phase(&self, stage: &str) {
        let stages = crate::lock(&self.stages);
        let index = stages.iter().position(|node| node.id == stage).or_else(|| {
            (stage == LEGACY_IDENTIFY)
                .then(|| stages.iter().position(|node| node.id == IDENTIFY_OCR))
                .flatten()
        });
        if let Some(index) = index {
            self.phase.store(index, Ordering::Relaxed);
        }
    }

    /// Whether `stage` is currently marked `skipped` on this progress tracker.
    pub fn is_skipped(&self, stage: &str) -> bool {
        crate::lock(&self.stages)
            .iter()
            .find(|node| node.id == stage)
            .is_some_and(|node| node.status == "skipped")
    }

    /// Set a stage's total: how many items it has in front of it. A stage that
    /// gets work is on, whatever it was laid out as.
    pub fn total(&self, stage: &'static str, total: u64) {
        self.with_node(stage, |node| {
            node.total = total;
            node.counted = true;
            if total > 0 && node.status == "skipped" {
                node.status = "pending";
                node.workers_total = node.workers_planned.max(1);
            }
        });
    }

    /// `items` are still in front of `stage` beside what it has done.
    pub fn left(&self, stage: &'static str, items: u64) {
        self.with_node(stage, |node| {
            node.total = node.done.saturating_add(items);
            node.counted = true;
        });
    }

    /// One more item through `stage`.
    pub fn advance(&self, stage: &'static str, by: u64) {
        self.with_node(stage, |node| node.done = node.done.saturating_add(by));
    }

    /// `items` more frames are in front of `stage`.
    pub fn plan(&self, stage: &'static str, items: u64) {
        self.with_node(stage, |node| {
            node.total = node.total.saturating_add(items);
            node.counted = true;
        });
    }

    /// The header pass has read `done` of its `total` files. While it runs, the
    /// header shows its count as the read stage's, so the first step has a
    /// number from the first second. Workers report out of order, so a count
    /// never goes back.
    pub fn seed(&self, done: u64, total: u64) {
        let mut seed = crate::lock(&self.seed);
        let whole = seed.base.saturating_add(total);
        if seed.total != whole {
            seed.total = whole;
            seed.done = seed.base;
        }
        seed.counted = true;
        seed.done = seed.done.max(seed.base.saturating_add(done.min(total)));
    }

    /// `files` headers an earlier run already read: they are in this pass's
    /// count from the first tick, so a resume's Reading photos step carries on
    /// from where it stopped instead of starting at zero over what is left.
    pub fn carry_seed(&self, files: u64) {
        let mut seed = crate::lock(&self.seed);
        seed.base = seed.base.saturating_add(files);
        seed.done = seed.done.saturating_add(files);
        seed.total = seed.total.saturating_add(files);
        seed.counted = true;
    }

    /// These disk workers are separate from the cull pool, which starts after seeding.
    pub fn seed_workers(&self, workers: usize) {
        crate::lock(&self.lanes).extend((0..workers).map(|index| LaneState::new("seed", index)));
    }

    pub fn seed_worker_file(&self, index: usize, file: &str) {
        self.busy("seed", index, "read", "read:metadata", file);
    }

    pub fn seed_worker_idle(&self, index: usize) {
        self.idle("seed", index);
    }

    /// The header pass is over, or does not run at all.
    pub fn end_seed(&self) {
        crate::lock(&self.lanes).retain(|lane| lane.pool != "seed");
        let mut seed = crate::lock(&self.seed);
        seed.counted = true;
        seed.ended = true;
    }

    /// The kind of drive the photos are on: `fast`, `slow` or `network`.
    pub fn drive(&self, class: &'static str) {
        *crate::lock(&self.drive) = Some(class);
    }

    /// `items` frames went through `stage` in an earlier run of this album: they
    /// are in its total and its done count, so a resume reads `500 / 1000`, not
    /// `0 / 500`.
    pub fn carry(&self, stage: &'static str, items: u64) {
        self.with_node(stage, |node| {
            node.total = node.total.saturating_add(items);
            node.done = node.done.saturating_add(items);
            node.counted = true;
        });
    }

    /// A pass over the whole album (grouping, picking) finished `items` frames.
    pub fn settle(&self, stage: &'static str, items: u64) {
        self.with_node(stage, |node| {
            node.total = items;
            node.done = items;
            node.counted = true;
        });
    }

    /// A frame that will not pass `stages[from]` or anything after it. With
    /// `failed` it came to nothing inside `stages[from]` (counted in that stage's
    /// `errors`); without, it was never going to be read (a hand reject). Either
    /// way it leaves those stages' totals, so a stage's `done` still reaches its
    /// `total`.
    pub fn abandon(&self, stages: &[&'static str], from: usize, failed: bool) {
        let mut nodes = crate::lock(&self.stages);
        for (n, id) in stages.iter().enumerate().skip(from) {
            if let Some(node) = nodes.iter_mut().find(|node| node.id == *id) {
                node.total = node.total.saturating_sub(1);
                if failed && n == from {
                    node.errors += 1;
                }
            }
        }
    }

    /// Fill in what a stage runs on, once its session is loaded.
    pub fn describe(
        &self,
        stage: &'static str,
        model: impl Into<String>,
        device: impl Into<String>,
    ) {
        let (model, device) = (model.into(), device.into());
        self.with_node(stage, |node| {
            node.model = model;
            node.device = device;
        });
    }

    fn with_node(&self, stage: &str, f: impl FnOnce(&mut StageState)) {
        let mut stages = crate::lock(&self.stages);
        if let Some(node) = stages.iter_mut().find(|node| node.id == stage) {
            f(node);
        }
    }

    /// `stage` waits for `service` until `until` (epoch seconds), for `reason`
    /// (`slow_down`, `trouble` or `no_answer`). A service has one wait per
    /// stage: a new one replaces the old.
    pub fn wait(&self, stage: &'static str, service: &str, reason: &str, until: f64) {
        let mut waits = crate::lock(&self.waits);
        waits.retain(|wait| !(wait.stage == stage && wait.service == service));
        waits.push(Wait {
            stage,
            service: service.to_string(),
            reason: reason.to_string(),
            until,
        });
    }

    /// `stage` no longer waits for `service`.
    pub fn wait_over(&self, stage: &'static str, service: &str) {
        crate::lock(&self.waits).retain(|wait| !(wait.stage == stage && wait.service == service));
    }

    fn waits_end(&self, stage: &'static str) {
        crate::lock(&self.waits).retain(|wait| wait.stage != stage);
    }

    /// This stage finished: its node reads `done`, and its counters agree.
    pub fn finish_stage(&self, stage: &'static str) {
        self.waits_end(stage);
        self.with_node(stage, |node| {
            node.status = "done";
            node.done = node.total;
            node.counted = true;
            node.error = None;
        });
    }

    /// This stage was skipped (switched off, or skipped by the photographer):
    /// `skipped`, with no counters pretending there was work.
    pub fn skip_stage(&self, stage: &'static str) {
        self.waits_end(stage);
        self.with_node(stage, |node| {
            node.status = "skipped";
            node.done = 0;
            node.total = 0;
            node.errors = 0;
            node.workers_total = 0;
            node.error = None;
        });
    }

    /// A skipped stage was un-skipped: it is pending again, with the workers it
    /// was laid out with.
    pub fn reset_stage(&self, stage: &'static str) {
        self.waits_end(stage);
        self.with_node(stage, |node| {
            node.status = "pending";
            node.done = 0;
            node.total = 0;
            node.counted = false;
            node.errors = 0;
            node.workers_total = node.workers_planned;
            node.error = None;
        });
    }

    /// This stage failed, with the plain reason the screen shows.
    pub fn fail_stage(&self, stage: &'static str, reason: impl Into<String>) {
        self.waits_end(stage);
        self.with_node(stage, |node| {
            node.status = "failed";
            node.error = Some(reason.into());
        });
    }

    /// This stage is paused between items: it says so instead of looking busy.
    /// A finished stage keeps `done`; pausing it would be a lie about work that
    /// is over.
    pub fn pause_stage(&self, stage: &'static str) {
        self.with_node(stage, |node| {
            if matches!(node.status, "pending" | "running") {
                node.status = "paused";
            }
        });
    }

    /// A worker of `stage` parked at its pause point. The stage says `paused`
    /// and `parked` from the first parked worker until the last one leaves.
    pub fn park_stage(&self, stage: &'static str) {
        self.with_node(stage, |node| {
            node.parked += 1;
            if matches!(node.status, "pending" | "running") {
                node.status = "paused";
            }
        });
    }

    /// A parked worker of `stage` is going on. The stage leaves `paused` only
    /// when no worker is left parked; one worker leaving never un-pauses its
    /// siblings.
    pub fn unpark_stage(&self, stage: &'static str) {
        self.with_node(stage, |node| {
            node.parked = node.parked.saturating_sub(1);
            if node.parked == 0 && node.status == "paused" {
                node.status = if node.done > 0 { "running" } else { "pending" };
            }
        });
    }

    /// A stage left `paused` and is working again. A stage that had not started
    /// goes back to `pending`; the snapshot derives `running` from real work.
    pub fn resume_stage(&self, stage: &'static str) {
        self.with_node(stage, |node| {
            if node.status == "paused" {
                node.status = if node.done > 0 { "running" } else { "pending" };
            }
        });
    }

    /// `pool`'s worker `index` is inside `step` of `stage`, on `file`.
    pub fn busy(
        &self,
        pool: &'static str,
        index: usize,
        stage: &'static str,
        step: &'static str,
        file: &str,
    ) {
        self.lane(pool, index, stage, BUSY, None, Some(step), Some(file));
    }

    /// `pool`'s worker `index` is blocked on `stage`, waiting for `reason`
    /// (`gpu`, `lock`, `ollama` or `paused`).
    pub fn waiting(
        &self,
        pool: &'static str,
        index: usize,
        stage: &'static str,
        reason: &'static str,
        step: &'static str,
        file: &str,
    ) {
        self.lane(
            pool,
            index,
            stage,
            WAITING,
            Some(reason),
            Some(step),
            Some(file),
        );
    }

    /// `pool`'s worker `index` has nothing in hand.
    pub fn idle(&self, pool: &'static str, index: usize) {
        self.lane(pool, index, pool, IDLE, None, None, None);
    }

    /// `pool`'s worker `index` is parked at a stage pause point: it keeps the
    /// stage, step and file it was on, but says `paused` instead of looking
    /// busy. Only a worker that is not already failed changes.
    pub fn worker_paused(&self, pool: &'static str, index: usize) {
        let mut lanes = crate::lock(&self.lanes);
        let Some(lane) = lane_of(&mut lanes, pool, index) else {
            return;
        };
        if lane.state != FAILED {
            lane.state = WAITING;
            lane.waiting_for = Some("paused");
            lane.last_report_at = now_ms();
        }
    }

    /// `pool`'s worker `index` failed: it stays on the stage and step it was on,
    /// with the honest `failed` lifecycle, instead of looking busy forever.
    pub fn worker_failed(&self, pool: &'static str, index: usize) {
        let mut lanes = crate::lock(&self.lanes);
        let Some(lane) = lane_of(&mut lanes, pool, index) else {
            return;
        };
        lane.state = FAILED;
        lane.waiting_for = None;
        lane.last_report_at = now_ms();
    }

    /// `pool`'s worker `index` picked up `file` (database id `image_id`): it is
    /// at the first step, with nothing found on it yet.
    pub fn pickup(&self, pool: &'static str, index: usize, image_id: i64, file: &str) {
        self.lane(pool, index, pool, BUSY, None, Some("read"), Some(file));
        self.publish(pool, index, |_| {}, Some((image_id, file)));
    }

    /// The worker goes on to another subject of the photo it holds: what it does
    /// now is timed from here.
    pub fn subject(&self, pool: &'static str, index: usize, detection: i64) {
        let mut lanes = crate::lock(&self.lanes);
        let Some(lane) = lane_of(&mut lanes, pool, index) else {
            return;
        };
        lane.since = Instant::now();
        lane.last_report_at = now_ms();
        if let Some(current) = lane.current.as_mut() {
            current.detection_id = Some(detection);
            current.crop_url = None;
        }
    }

    /// Record what the worker has learned about the frame it holds. Does
    /// nothing when the lane holds no frame.
    pub fn live(&self, pool: &'static str, index: usize, f: impl FnOnce(&mut LiveFrame)) {
        self.publish(pool, index, f, None);
    }

    fn publish(
        &self,
        pool: &'static str,
        index: usize,
        f: impl FnOnce(&mut LiveFrame),
        start: Option<(i64, &str)>,
    ) {
        let mut lanes = crate::lock(&self.lanes);
        let Some(lane) = lane_of(&mut lanes, pool, index) else {
            return;
        };
        lane.last_report_at = now_ms();
        if let Some((image_id, file)) = start {
            lane.current = Some(LiveFrame::new(image_id, file));
        }
        if let Some(current) = lane.current.as_mut() {
            f(current);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn lane(
        &self,
        pool: &'static str,
        index: usize,
        stage: &'static str,
        state: u8,
        waiting_for: Option<&'static str>,
        step: Option<&'static str>,
        file: Option<&str>,
    ) {
        let mut lanes = crate::lock(&self.lanes);
        let Some(lane) = lane_of(&mut lanes, pool, index) else {
            return;
        };
        // Only the first step of a frame resets the clock: the rest of the
        // steps are the same file moving on.
        if lane.file.as_deref() != file || lane.state == IDLE {
            lane.since = Instant::now();
        }
        // The slot belongs to one file: another file, or none, clears it.
        if file.is_none() || lane.file.as_deref() != file {
            lane.current = None;
        }
        lane.stage = stage;
        lane.state = state;
        lane.waiting_for = waiting_for;
        lane.step = step;
        lane.last_report_at = now_ms();
        if let (Some(current), Some(step)) = (lane.current.as_mut(), step) {
            // `detect:wait` is still the detect step to the step ladder.
            current.step = step.split(':').next().unwrap_or(step).to_string();
        }
        if let Some(file) = file {
            if lane.file.as_deref() != Some(file) {
                lane.file = Some(file.to_owned());
            }
        } else {
            lane.file = None;
        }
    }

    pub fn add_found(&self, f: impl FnOnce(&mut Found)) {
        f(&mut crate::lock(&self.found));
    }

    /// Nothing is in the way of this run any more (see [`for_reading`]).
    pub fn begin(&self) {
        let mut state = crate::lock(&self.state);
        if *state == "starting" {
            *state = "running";
        }
    }

    /// How the scan ended: `done`, `stopped` or `error`. One final snapshot is
    /// still emitted after this.
    pub fn finish(&self, state: &'static str) {
        *crate::lock(&self.state) = state;
        self.finished.store(true, Ordering::Release);
    }

    pub fn finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }

    /// Whether the final snapshot has gone out.
    pub fn said_all(&self) -> bool {
        self.final_sent.load(Ordering::Acquire)
    }

    /// The snapshot for one event, or `None` once the final one has gone out.
    pub fn emit_snapshot(&self) -> Option<ScanProgress> {
        if self.finished() && self.final_sent.swap(true, Ordering::AcqRel) {
            return None;
        }
        Some(self.snapshot())
    }

    /// Whether it only reads an album that was scanned before.
    pub fn is_reading(&self) -> bool {
        self.reading
    }

    /// The album this progress object reports on.
    pub fn job(&self) -> i64 {
        self.job
    }

    pub fn snapshot(&self) -> ScanProgress {
        let phase = self.phase.load(Ordering::Relaxed);
        let mut stages = crate::lock(&self.stages);
        let lanes = crate::lock(&self.lanes);
        let paused = |lane: &LaneState| lane.waiting_for == Some("paused");
        let at_work = |lane: &&LaneState| {
            matches!(lane.state, BUSY | WAITING) && !paused(lane) && lane.pool != "seed"
        };
        // Everything stands still: time passes, but no work does.
        let held = !lanes.iter().any(|lane| at_work(&lane))
            && (stages.iter().any(|node| node.parked > 0) || lanes.iter().any(paused));
        let (passed, now) = crate::lock(&self.clock).look(held);
        for node in stages.iter_mut() {
            let working = lanes
                .iter()
                .any(|lane| lane.stage == node.id && at_work(&lane));
            if !held && node.parked > 0 && !working {
                node.held += passed;
            }
            node.meter.observe(now - node.held, node.done as f64);
        }
        let mut nodes = Vec::with_capacity(stages.len());
        for (index, node) in stages.iter().enumerate() {
            let busy = lanes
                .iter()
                .filter(|lane| lane.pool != "seed" && lane.state == BUSY && lane.stage == node.id)
                .count() as u32;
            // Frames the nearest upstream stage has finished that this one has
            // not taken yet; the first stage is a source and never has a queue.
            let upstream = stages[..index]
                .iter()
                .rev()
                .find(|stage| stage.total > 0)
                .map_or(0, |stage| stage.done);
            let status = match node.status {
                "pending" if node.total > 0 && node.done >= node.total => "done",
                "pending" if node.done > 0 || busy > 0 => "running",
                other => other,
            };
            nodes.push(StageNode {
                id: node.id.to_string(),
                label: node.label.to_string(),
                model: node.model.clone(),
                device: node.device.clone(),
                workers_total: node.workers_total,
                workers_busy: busy,
                queue_len: upstream.saturating_sub(node.done),
                done: node.done,
                total: node.total,
                errors: node.errors,
                status: status.to_string(),
                error: node.error.clone(),
                skip_consequence: node.skip_consequence.map(str::to_owned),
                parked: node.parked > 0,
                rate_per_s: round4(rate_of(&node.meter)),
                eta_s: left_of(&node.meter, node.done, node.total).map(round1),
            });
        }
        let mut seed = crate::lock(&self.seed);
        let headers = seed.done as f64;
        seed.meter.observe(now, headers);
        let reading_headers = !seed.ended && seed.done < seed.total;
        let state = *crate::lock(&self.state);
        let reading = crate::lock(&self.gauge).look(
            now,
            self.album.load(Ordering::Relaxed) as f64,
            &self.steps(&stages, &lanes, &seed),
            matches!(state, "done" | "done_errors"),
        );
        let (stage, done, total, rate, eta) = if reading_headers {
            // Present the metadata pass as Read Photos without adding those
            // reads to the cull counters or counting them twice in overall.
            let (rate, eta) = (
                round4(rate_of(&seed.meter)),
                left_of(&seed.meter, seed.done, seed.total).map(round1),
            );
            if let Some(read) = nodes.iter_mut().find(|node| node.id == "read") {
                read.model = "Capture metadata".into();
                read.device = "CPU".into();
                read.done = seed.done;
                read.total = seed.total;
                read.rate_per_s = rate;
                read.eta_s = eta;
                read.status = "running".into();
                read.parked = false;
                read.workers_total = lanes.iter().filter(|lane| lane.pool == "seed").count() as u32;
                read.workers_busy = lanes
                    .iter()
                    .filter(|lane| lane.pool == "seed" && lane.state == BUSY)
                    .count() as u32;
            }
            ("read".to_string(), seed.done, seed.total, rate, eta)
        } else {
            nodes.get(phase).or_else(|| nodes.first()).map_or(
                ("read".to_string(), 0, 0, 0.0, None),
                |node| {
                    (
                        node.id.clone(),
                        node.done,
                        node.total,
                        node.rate_per_s,
                        node.eta_s,
                    )
                },
            )
        };
        let lane_out: Vec<WorkerLane> = lanes
            .iter()
            .enumerate()
            .filter(|(_, lane)| lane.pool != "seed" || (reading_headers && lane.state == BUSY))
            .map(|(position, lane)| WorkerLane {
                lane: position as u32,
                current: lane.current.clone(),
                stage: if lane.state == IDLE {
                    lane.pool.to_string()
                } else {
                    lane.stage.to_string()
                },
                worker_index: lane.index,
                state: match lane.state {
                    BUSY => "working",
                    WAITING if paused(lane) => "paused",
                    WAITING => "working",
                    FAILED => "failed",
                    _ => "done",
                }
                .into(),
                waiting_for: lane.waiting_for.map(str::to_owned),
                last_report_at: lane.last_report_at,
                file: lane.file.clone(),
                step: lane.step.map(str::to_owned),
                ms_in_step: round1(lane.since.elapsed().as_secs_f64() * 1000.0),
            })
            .collect();
        let fraction = round4(reading.fraction);
        // A time left would be false while a service holds the run back. The
        // wait that ends first is the one to say; nothing is said once the
        // time has passed, while the run is held, or when the run is over.
        let now_epoch = crate::now();
        let waiting = (state == "running" && !held && !self.paused.load(Ordering::Relaxed))
            .then(|| {
                crate::lock(&self.waits)
                    .iter()
                    .filter(|wait| wait.until > now_epoch)
                    .min_by(|a, b| a.until.total_cmp(&b.until))
                    .map(|wait| Waiting {
                        service: wait.service.clone(),
                        reason: wait.reason.clone(),
                        until: wait.until,
                    })
            })
            .flatten();
        ScanProgress {
            job_id: self.job,
            state: state.to_string(),
            reading: self.reading,
            paused: self.paused.load(Ordering::Relaxed),
            finishing: crate::lock(&self.last_pass).running,
            stage,
            stage_index: phase.min(nodes.len().saturating_sub(1)) as u32,
            stage_count: stages.len() as u32,
            done,
            total,
            rate_per_s: rate,
            eta_s: eta,
            found: crate::lock(&self.found).clone(),
            pipeline: Pipeline {
                stages: nodes,
                workers: lane_out,
            },
            overall: Overall {
                done: round1(fraction * 1000.0),
                total: 1000.0,
                fraction,
                eta_s: reading.left.map(round1),
                eta_confident: reading.confident,
            },
            drive: (*crate::lock(&self.drive)).map(str::to_owned),
            waiting,
            workflow_id: self.workflow_id.clone(),
        }
    }

    /// The whole run as the gauge wants it: one line of steps in the order they
    /// run, with what each has done and has in front of it.
    fn steps(
        &self,
        stages: &[StageState],
        lanes: &[LaneState],
        seed: &SeedCount,
    ) -> Vec<pace::Step> {
        let node = |id: &str| stages.iter().find(|node| node.id == id);
        let phase = stages
            .get(self.phase.load(Ordering::Relaxed))
            .map_or("", |node| node.id);
        let step = |id: &'static str, done: f64, total: Option<f64>, running: bool| pace::Step {
            id,
            model: String::new(),
            done,
            total,
            running,
            held: 0.0,
        };
        let mut steps = vec![step(
            pace::SEED,
            seed.done as f64,
            seed.counted.then_some(seed.total as f64),
            seed.counted && !seed.ended,
        )];
        // Read, detect and sharpness are one pool: a photo goes through all three
        // before the next, so they are one step a third of a photo at a time.
        let cull: Vec<&StageState> = crate::CULL_STAGES
            .iter()
            .filter_map(|id| node(id))
            .collect();
        if !cull.is_empty() {
            let share = cull.len() as f64;
            let sum = |of: fn(&StageState) -> u64| {
                cull.iter().map(|node| of(node) as f64).sum::<f64>() / share
            };
            steps.push(step(
                pace::CULL,
                sum(|node| node.done),
                cull.iter()
                    .all(|node| node.counted)
                    .then(|| sum(|node| node.total)),
                crate::CULL_STAGES.contains(&phase),
            ));
        }
        let last = crate::lock(&self.last_pass);
        for (id, short) in [
            (TAG_ANGLES, None),
            (READ_PLATES, None),
            ("group", Some(pace::GROUP)),
            ("pick", Some(pace::PICK)),
            (IDENTIFY_OCR, None),
            (IDENTIFY_DECISION, None),
            (IDENTIFY_VISION, None),
        ] {
            let Some(node) = node(id) else { continue };
            // A stage that is off, or was skipped, has nothing in front of it.
            let total = match node.status {
                "skipped" => Some(0.0),
                _ if node.counted => Some(node.total as f64),
                _ => None,
            };
            steps.push(pace::Step {
                model: node.model.clone(),
                held: node.held,
                ..step(
                    short.unwrap_or(node.id),
                    node.done as f64,
                    total,
                    match short {
                        Some(_) => phase == id && !last.running,
                        None => {
                            phase == id
                                || lanes
                                    .iter()
                                    .any(|lane| lane.stage == node.id && lane.state != IDLE)
                        }
                    },
                )
            });
        }
        let photos = self.album.load(Ordering::Relaxed) as f64;
        steps.push(step(
            pace::FINISH,
            if last.done { photos } else { 0.0 },
            Some(if last.planned { photos } else { 0.0 }),
            last.running,
        ));
        steps
    }
}

/// The wire name of a camera's autofocus area kind.
pub(crate) fn af_kind(kind: conrod_io::af::AreaKind) -> conrod_core::progress::AfKind {
    match kind {
        conrod_io::af::AreaKind::Point => conrod_core::progress::AfKind::Point,
        conrod_io::af::AreaKind::Grid => conrod_core::progress::AfKind::Grid,
    }
}

/// The naming stages, and the lanes each has.
fn naming_pools(settings: &conrod_core::settings::Settings) -> [(&'static str, usize); 3] {
    let seats = crate::vram_fit::seats(settings);
    [
        (
            IDENTIFY_OCR,
            settings.identify_worker_count().clamp(1, 16) as usize,
        ),
        (IDENTIFY_DECISION, seats.decision.clamp(1, 16)),
        (IDENTIFY_VISION, seats.vision.clamp(1, 16)),
    ]
}

/// The pipeline a one-shot scan shows: driven by the preset's declarative
/// [`conrod_core::workflow::WorkflowSpec`], with a pool of lanes for the cull
/// stages and pools for any follow-up stages (`read_plates` or identify).
/// `identifies` is false for a scan that ends at the keepers: its identify
/// stages are laid out skipped.
pub fn for_scan(
    job: i64,
    settings: &conrod_core::settings::Settings,
    identifies: bool,
    paces: Paces,
) -> Arc<Progress> {
    let preset = ShootPreset::parse(&settings.scan_profile);
    let workflow = preset.workflow(settings);
    let cull = settings.cull_workers().clamp(1, 64) as u32;
    let lanes = settings.lanes();
    let reads = settings.read_plates || settings.read_numbers || settings.read_text;
    let naming = naming_pools(settings);
    let ocr_workers = naming[0].1 as u32;
    let dec_workers = naming[1].1 as u32;
    let vis_workers = naming[2].1 as u32;
    let ocr_on = identifies && settings.identify_ocr && reads;
    let dec_on = identifies && settings.identify_decision && lanes.moments_detect;
    let vis_on =
        identifies && settings.use_vlm && lanes.asks_model() && settings.has_vision_service();

    let mut stages = Vec::with_capacity(workflow.stages.len());
    for &stage in &workflow.stages {
        let spec = match stage {
            StageId::Read => StageSpec::new("read", cull),
            StageId::Detect => StageSpec::new("detect", cull),
            StageId::Sharpness => StageSpec::new("sharpness", cull),
            StageId::TagAngles => StageSpec::new(TAG_ANGLES, cull),
            StageId::ReadPlates => StageSpec::new(READ_PLATES, 1),
            StageId::Group => StageSpec::new("group", 1),
            StageId::Pick => StageSpec::new("pick", 1),
            StageId::IdentifyOcr => {
                let s = StageSpec::new(IDENTIFY_OCR, ocr_workers);
                if ocr_on {
                    s
                } else {
                    s.off()
                }
            }
            StageId::IdentifyDecision => {
                let s = StageSpec::new(IDENTIFY_DECISION, dec_workers);
                if dec_on {
                    s
                } else {
                    s.off()
                }
            }
            StageId::IdentifyVision => {
                let s = StageSpec::new(IDENTIFY_VISION, vis_workers);
                if vis_on {
                    s
                } else {
                    s.off()
                }
            }
        };
        stages.push(spec);
    }

    let mut pools = vec![("read", cull as usize)];
    if workflow.runs_identify() {
        pools.extend(naming);
    }
    if workflow.runs_frame_plates() {
        pools.push((READ_PLATES, 1));
    }
    let mut laid = Progress::laid_out(job, stages, &pools, paces);
    laid.workflow_id = Some(workflow.id.clone());
    let progress = Arc::new(laid);
    if identifies && workflow.runs_identify() {
        progress.plan_last_pass();
    }
    progress
}

/// The pipeline of a run that only reads the subjects of an album that was
/// scanned before: the naming stages, those that `takes_part` says, and nothing
/// for the others to do. It is `starting` until [`Progress::begin`].
pub fn for_reading(
    job: i64,
    settings: &conrod_core::settings::Settings,
    takes_part: impl Fn(&str) -> bool,
    paces: Paces,
) -> Arc<Progress> {
    let naming = naming_pools(settings);
    let off = |id: &'static str| StageSpec::new(id, 1).off();
    let mut stages = vec![off("read"), off("detect"), off("sharpness")];
    stages.extend(naming.iter().map(|(id, workers)| {
        if takes_part(id) {
            StageSpec::new(id, *workers as u32)
        } else {
            off(id)
        }
    }));
    stages.extend([off("group"), off("pick")]);
    let pools: Vec<(&'static str, usize)> = naming
        .into_iter()
        .filter(|(id, _)| takes_part(id))
        .collect();
    let mut progress = Progress::laid_out(job, stages, &pools, paces);
    progress.reading = true;
    progress.state = Mutex::new("starting");
    progress.end_seed();
    for stage in crate::CULL_STAGES {
        progress.settle(stage, 0);
    }
    if let Some((first, _)) = pools.first() {
        progress.phase(first);
    }
    Arc::new(progress)
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn round4(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(job: i64) -> Arc<Progress> {
        Progress::new(
            job,
            vec![
                StageSpec::new("read", 2),
                StageSpec::new("detect", 2),
                StageSpec::new("sharpness", 2),
                StageSpec::new(IDENTIFY_OCR, 1),
                StageSpec::new(IDENTIFY_DECISION, 1),
                StageSpec::new(IDENTIFY_VISION, 1),
                StageSpec::new("group", 1),
                StageSpec::new("pick", 1),
            ],
            &[("read", 2), (IDENTIFY_OCR, 1)],
            Paces::default(),
        )
    }

    #[test]
    fn a_run_says_which_service_it_waits_for_and_until_when() {
        let p = fake(1);
        let soon = crate::now() + 600.0;
        p.wait(IDENTIFY_VISION, "OpenCode", "slow_down", soon);
        let waiting = p.snapshot().waiting.expect("waiting");
        assert_eq!(
            (
                waiting.service.as_str(),
                waiting.reason.as_str(),
                waiting.until
            ),
            ("OpenCode", "slow_down", soon)
        );
        p.wait_over(IDENTIFY_VISION, "OpenCode");
        assert_eq!(p.snapshot().waiting, None);
    }

    #[test]
    fn with_several_services_waiting_the_one_tried_first_is_shown() {
        let p = fake(1);
        let now = crate::now();
        p.wait(IDENTIFY_VISION, "OpenCode", "slow_down", now + 900.0);
        p.wait(IDENTIFY_VISION, "OpenRouter", "trouble", now + 300.0);
        assert_eq!(p.snapshot().waiting.unwrap().service, "OpenRouter");
        p.wait(IDENTIFY_VISION, "OpenRouter", "trouble", now + 1200.0);
        assert_eq!(
            p.snapshot().waiting.unwrap().service,
            "OpenCode",
            "one per service"
        );
        p.wait_over(IDENTIFY_VISION, "OpenCode");
        assert_eq!(p.snapshot().waiting.unwrap().service, "OpenRouter");
        p.wait_over(IDENTIFY_VISION, "OpenRouter");
        assert_eq!(p.snapshot().waiting, None);
    }

    #[test]
    fn a_wait_ends_with_its_stage_and_with_the_run() {
        let wait = |p: &Progress| {
            p.wait(
                IDENTIFY_VISION,
                "OpenCode",
                "slow_down",
                crate::now() + 600.0,
            )
        };
        for end in [
            (|p: &Progress| p.finish_stage(IDENTIFY_VISION)) as fn(&Progress),
            |p| p.skip_stage(IDENTIFY_VISION),
            |p| p.fail_stage(IDENTIFY_VISION, "it failed"),
            |p| p.finish("stopped"),
            |p| p.finish("error"),
        ] {
            let p = fake(1);
            wait(&p);
            assert!(p.snapshot().waiting.is_some());
            end(&p);
            assert_eq!(p.snapshot().waiting, None);
        }
        // Another stage ending leaves it alone.
        let p = fake(1);
        wait(&p);
        p.finish_stage(IDENTIFY_DECISION);
        assert!(p.snapshot().waiting.is_some());
    }

    #[test]
    fn a_wait_that_is_over_by_the_clock_is_not_shown_and_a_pause_hides_it() {
        let p = fake(1);
        p.wait(IDENTIFY_VISION, "OpenCode", "slow_down", crate::now() - 1.0);
        assert_eq!(p.snapshot().waiting, None, "the time has passed");
        p.wait(
            IDENTIFY_VISION,
            "OpenCode",
            "slow_down",
            crate::now() + 600.0,
        );
        assert!(p.snapshot().waiting.is_some());
        p.paused(true);
        assert_eq!(p.snapshot().waiting, None, "paused says paused");
        p.paused(false);
        assert!(p.snapshot().waiting.is_some());
    }

    #[test]
    fn the_header_pass_counts_as_reading_photos_until_it_is_done() {
        let p = fake(1);
        p.plan("read", 10);
        p.seed_workers(2);
        p.seed(0, 4);
        let snap = p.snapshot();
        assert_eq!((snap.stage.as_str(), snap.done, snap.total), ("read", 0, 4));
        assert!(snap.overall.total > 0.0);
        let read = &snap.pipeline.stages[0];
        assert_eq!(
            (read.done, read.total, read.status.as_str()),
            (0, 4, "running")
        );
        assert_eq!((read.workers_busy, read.workers_total), (0, 2));

        p.seed_worker_file(0, "IMG_0002.CR3");
        p.seed(3, 4);
        // A worker reporting late never takes the count back.
        p.seed(2, 4);
        let snap = p.snapshot();
        assert_eq!((snap.done, snap.total), (3, 4));
        let read = &snap.pipeline.stages[0];
        assert_eq!((read.done, read.total, read.workers_busy), (3, 4, 1));
        let mut readers = snap
            .pipeline
            .workers
            .iter()
            .filter(|lane| lane.state == "working");
        let worker = readers.next().expect("metadata worker is published");
        assert_eq!(worker.stage, "read");
        assert_eq!(worker.step.as_deref(), Some("read:metadata"));
        assert_eq!(worker.file.as_deref(), Some("IMG_0002.CR3"));
        assert!(readers.next().is_none());
        assert!(
            snap.overall.fraction > 0.0,
            "the bar moves while the headers are read"
        );
        p.seed_worker_idle(0);
        p.seed(4, 4);
        p.end_seed();
        p.busy("read", 0, "read", "read", "IMG_0001.CR3");
        let snap = p.snapshot();
        assert_eq!(
            (snap.stage.as_str(), snap.done, snap.total),
            ("read", 0, 10),
            "then the read stage's own count"
        );
        assert_eq!(snap.pipeline.stages[0].workers_busy, 1);
        assert_eq!(snap.pipeline.workers.len(), 3, "seed workers do not linger");
        assert_eq!(snap.drive, None);
        p.drive("slow");
        assert_eq!(p.snapshot().drive.as_deref(), Some("slow"));
    }

    #[test]
    fn a_fake_scan_reports_its_stage_busy_workers_and_found_counts() {
        let progress = fake(9);
        progress.describe("detect", "yolo11s-960.onnx", "DirectML");
        progress.total("detect", 10);
        progress.phase("detect");
        assert_eq!(progress.emit_snapshot().unwrap().state, "running");
        // Blocked on another worker's detector session.
        progress.waiting("read", 0, "detect", "lock", "detect:wait", "1.CR3");
        let waiting_snap = progress.snapshot();
        let detect = waiting_snap
            .pipeline
            .stages
            .iter()
            .find(|s| s.id == "detect")
            .unwrap();
        assert_eq!(detect.workers_total, 2);
        assert_eq!(detect.workers_busy, 0, "waiting is not inside the stage");
        assert_eq!(waiting_snap.pipeline.workers[0].state, "working");
        assert_eq!(waiting_snap.pipeline.workers[0].stage, "detect");
        assert_eq!(
            waiting_snap.pipeline.workers[0].waiting_for.as_deref(),
            Some("lock")
        );
        assert_eq!(
            waiting_snap.pipeline.workers[1].state, "done",
            "a lane with nothing in hand is not working"
        );
        assert_eq!(
            waiting_snap.pipeline.workers[1].stage, "read",
            "an idle worker rests at its pool's home stage"
        );
        assert_eq!(
            waiting_snap.pipeline.stages[2].workers_busy, 0,
            "nobody is in sharpness"
        );
        // Now inside the detector.
        progress.busy("read", 0, "detect", "detect", "1.CR3");
        let busy = progress.snapshot();
        assert_eq!(
            busy.pipeline.stages[1].workers_busy, 1,
            "one worker is inside detect"
        );
        assert_eq!(busy.pipeline.workers[0].state, "working");
        assert_eq!(
            busy.pipeline.stages[1].queue_len, 0,
            "nothing upstream yet: read has not finished a frame"
        );
        // read hands 10 frames on; detect has taken 4 of them.
        progress.total("read", 10);
        progress.advance("read", 10);
        progress.advance("detect", 4);
        assert_eq!(
            progress.snapshot().pipeline.stages[1].queue_len,
            6,
            "frames finished upstream that detect has not taken"
        );
        progress.advance("detect", 6);
        progress.add_found(|found| found.subjects = 12);
        let snap = progress.snapshot();
        assert_eq!(snap.stage, "detect");
        assert_eq!(snap.stage_index, 1);
        assert_eq!(snap.stage_count, 8);
        assert_eq!((snap.done, snap.total), (10, 10));
        assert_eq!(snap.found.subjects, 12);
        assert_eq!(snap.pipeline.stages[1].model, "yolo11s-960.onnx");
        progress.idle("read", 0);
        assert_eq!(progress.snapshot().pipeline.stages[1].workers_busy, 0);
    }

    /// The identify stages of a snapshot that have a node here.
    fn node(progress: &Progress, id: &str) -> StageNode {
        progress
            .snapshot()
            .pipeline
            .stages
            .into_iter()
            .find(|node| node.id == id)
            .unwrap()
    }

    #[test]
    fn a_stage_that_starts_late_never_takes_the_bar_back() {
        let progress = fake(2);
        progress.album(60);
        progress.end_seed();
        for stage in ["read", "detect", "sharpness"] {
            progress.plan(stage, 60);
        }
        for stage in ["group", "pick"] {
            progress.plan(stage, 60);
        }
        let mut last = 0.0;
        let mut look = |what: &str| {
            let overall = progress.snapshot().overall;
            assert!(
                overall.fraction >= last,
                "{what}: {} after {last}",
                overall.fraction
            );
            assert!(overall.fraction < 1.0, "{what} is not the end");
            last = overall.fraction;
            overall
        };
        for _ in 0..60 {
            for stage in ["read", "detect", "sharpness"] {
                progress.advance(stage, 1);
            }
            look("cull");
        }
        // Every photo is through the first three steps, and the numbers, moments
        // and names are all still ahead.
        assert!(look("cull is over").fraction < 0.5);
        progress.settle("group", 60);
        progress.settle("pick", 60);
        look("grouped");
        // Each of them says how much it has only when it starts.
        for (stage, items) in [
            (IDENTIFY_OCR, 26),
            (IDENTIFY_DECISION, 71),
            (IDENTIFY_VISION, 26),
        ] {
            progress.total(stage, items);
            look(stage);
            for _ in 0..items {
                progress.advance(stage, 1);
                look(stage);
            }
            progress.finish_stage(stage);
        }
        progress.begin_last_pass();
        assert!(progress.snapshot().finishing);
        look("finishing");
        progress.end_last_pass();
        assert!(look("finished").fraction > 0.9);
        progress.finish("done");
        let end = progress.snapshot().overall;
        assert_eq!((end.fraction, end.eta_s), (1.0, None));
    }

    #[test]
    fn a_stopped_scan_keeps_the_share_it_had() {
        let progress = fake(2);
        progress.album(10);
        progress.end_seed();
        for stage in ["read", "detect", "sharpness"] {
            progress.plan(stage, 10);
            progress.advance(stage, 5);
        }
        let before = progress.snapshot().overall.fraction;
        progress.finish("stopped");
        assert_eq!(progress.snapshot().overall.fraction, before);
    }

    #[test]
    fn a_held_scan_does_not_age() {
        let progress = fake(4);
        progress.total(IDENTIFY_VISION, 10);
        progress.advance(IDENTIFY_VISION, 1);
        progress.busy(IDENTIFY_VISION, 0, IDENTIFY_VISION, "vision", "IMG_1.CR3");
        progress.snapshot();
        std::thread::sleep(std::time::Duration::from_millis(20));
        progress.snapshot();
        let worked = || crate::lock(&progress.clock).worked;
        assert!(worked() > 0.0);
        // Its only worker parks: time goes on, the scan does not.
        progress.park_stage(IDENTIFY_VISION);
        progress.worker_paused(IDENTIFY_VISION, 0);
        progress.snapshot();
        let before = worked();
        std::thread::sleep(std::time::Duration::from_millis(20));
        progress.snapshot();
        assert_eq!(worked(), before);
        assert_eq!(node(&progress, IDENTIFY_VISION).status, "paused");
        progress.unpark_stage(IDENTIFY_VISION);
        progress.busy(IDENTIFY_VISION, 0, IDENTIFY_VISION, "vision", "IMG_1.CR3");
        progress.snapshot();
        std::thread::sleep(std::time::Duration::from_millis(5));
        progress.snapshot();
        assert!(worked() > before);
    }

    #[test]
    fn a_worker_the_layout_did_not_foresee_gets_a_lane() {
        let progress = fake(4);
        progress.pickup(IDENTIFY_DECISION, 2, 9, "IMG_9.CR3");
        let snap = progress.snapshot();
        assert_eq!(snap.pipeline.workers.len(), 4);
        let lane = &snap.pipeline.workers[3];
        assert_eq!((lane.lane, lane.worker_index), (3, 2));
        assert_eq!(lane.current.as_ref().map(|frame| frame.image_id), Some(9));
        // A late word from a header reader does not bring its pool back.
        progress.seed_worker_file(0, "IMG_1.CR3");
        assert_eq!(progress.snapshot().pipeline.workers.len(), 4);
    }

    #[test]
    fn a_stage_laid_out_as_off_is_on_when_it_gets_work() {
        let settings = conrod_core::settings::Settings::default();
        let progress = for_scan(3, &settings, false, Paces::default());
        for stage in [IDENTIFY_OCR, IDENTIFY_DECISION, IDENTIFY_VISION] {
            assert_eq!(node(&progress, stage).status, "skipped", "{stage}");
        }
        progress.total(IDENTIFY_OCR, 4);
        let ocr = node(&progress, IDENTIFY_OCR);
        assert_eq!((ocr.status.as_str(), ocr.total), ("pending", 4));
        assert!(ocr.workers_total > 0);
    }

    #[test]
    fn a_run_that_only_reads_is_measured_by_its_naming_steps() {
        let settings = conrod_core::settings::Settings::default();
        let progress = for_reading(3, &settings, |id| id == IDENTIFY_OCR, Paces::default());
        let said = progress.snapshot();
        assert!(said.reading);
        assert_eq!(
            (said.state.as_str(), said.stage.as_str()),
            ("starting", IDENTIFY_OCR)
        );
        let out: Vec<&str> = said
            .pipeline
            .stages
            .iter()
            .filter(|stage| stage.status == "skipped")
            .map(|stage| stage.id.as_str())
            .collect();
        let others = [
            "read",
            "detect",
            "sharpness",
            IDENTIFY_DECISION,
            IDENTIFY_VISION,
            "group",
            "pick",
        ];
        assert_eq!(out, others);
        assert!(said
            .pipeline
            .workers
            .iter()
            .all(|worker| worker.stage == IDENTIFY_OCR));
        progress.begin();
        assert_eq!(progress.snapshot().state, "running");
        progress.album(9);
        progress.total(IDENTIFY_OCR, 4);
        assert!(progress.snapshot().overall.fraction < 0.01);
        progress.advance(IDENTIFY_OCR, 2);
        let half = progress.snapshot();
        assert_eq!((half.done, half.total), (2, 4));
        // By the time it takes, not by the count alone.
        assert!(
            (0.2..0.9).contains(&half.overall.fraction),
            "{}",
            half.overall.fraction
        );
        progress.finish("done");
        progress.begin();
        assert_eq!(progress.snapshot().state, "done", "it does not start again");
    }

    #[test]
    fn one_final_snapshot_is_emitted_after_the_scan_ends() {
        let progress = fake(3);
        assert!(progress.emit_snapshot().is_some());
        progress.finish("done");
        let last = progress.emit_snapshot().unwrap();
        assert_eq!(last.state, "done");
        assert!(progress.emit_snapshot().is_none(), "then it goes quiet");
        let json = serde_json::to_value(last).unwrap();
        assert_eq!(json["state"], "done");
        assert_eq!(json["job_id"], 3);
        assert!(json["eta_s"].is_null());
        assert_eq!(json["pipeline"]["stages"].as_array().unwrap().len(), 8);
        assert_eq!(json["pipeline"]["workers"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn a_lane_publishes_the_frame_it_holds_and_clears_it_when_it_finishes() {
        let progress = fake(5);
        let idle = progress.snapshot();
        assert!(idle.pipeline.workers.iter().all(|w| w.current.is_none()));
        let lanes: Vec<u32> = idle.pipeline.workers.iter().map(|w| w.lane).collect();
        assert_eq!(lanes, [0, 1, 2], "dense ids over every lane");

        progress.pickup("read", 1, 42, "IMG_1.CR3");
        let at_pickup = progress.snapshot().pipeline.workers[1].clone();
        let current = at_pickup.current.expect("the lane holds a frame");
        assert_eq!((current.image_id, current.file.as_str()), (42, "IMG_1.CR3"));
        assert_eq!(current.step, "read");
        assert!(current.boxes.is_none() && current.stars.is_none());
        assert!(progress.snapshot().pipeline.workers[0].current.is_none());

        progress.busy("read", 1, "read", "decode", "IMG_1.CR3");
        progress.live("read", 1, |f| f.thumb_url = Some("thumb-42.jpg".into()));
        progress.waiting("read", 1, "detect", "detector", "detect:wait", "IMG_1.CR3");
        let waiting = progress.snapshot().pipeline.workers[1].clone();
        assert_eq!(
            waiting.state, "working",
            "a blocked worker is still working"
        );
        assert_eq!(waiting.waiting_for.as_deref(), Some("detector"));
        let current = waiting.current.unwrap();
        assert_eq!(current.step, "detect", "the wait is still the detect step");
        assert_eq!(current.thumb_url.as_deref(), Some("thumb-42.jpg"));

        progress.busy("read", 1, "detect", "detect", "IMG_1.CR3");
        progress.live("read", 1, |f| {
            f.boxes = Some(vec![conrod_core::progress::LiveBox::from_pixels(
                "car",
                0.9,
                [10.0, 10.0, 50.0, 30.0],
                100,
                100,
            )]);
            f.af = Some([0.2, 0.2, 0.3, 0.3]);
            f.af_kind = Some(conrod_core::progress::AfKind::Grid);
        });
        progress.busy("read", 1, "sharpness", "sharpness", "IMG_1.CR3");
        progress.live("read", 1, |f| {
            f.stars = Some(4);
            f.verdict = Some("sharp".into());
            f.panning = Some(true);
        });
        let json = serde_json::to_value(progress.snapshot()).unwrap();
        let live = &json["pipeline"]["workers"][1]["current"];
        assert_eq!(live["step"], "sharpness");
        assert_eq!(live["boxes"][0]["cls"], "car");
        assert_eq!(live["boxes"][0]["box"][2], 0.5);
        assert_eq!(live["af_kind"], "grid");
        assert_eq!(live["stars"], 4);
        assert_eq!(live["verdict"], "sharp");
        assert_eq!(live["panning"], true);

        // The next frame starts empty: nothing of the last one is left.
        progress.pickup("read", 1, 43, "IMG_2.CR3");
        let next = progress.snapshot().pipeline.workers[1].current.clone();
        let next = next.unwrap();
        assert_eq!(next.image_id, 43);
        assert!(next.boxes.is_none() && next.af.is_none() && next.stars.is_none());

        // Finishing clears the slot, and a stray update after that is ignored.
        progress.idle("read", 1);
        progress.live("read", 1, |f| f.stars = Some(5));
        let done = progress.snapshot();
        assert!(done.pipeline.workers[1].current.is_none());
        let json = serde_json::to_value(done).unwrap();
        assert!(json["pipeline"]["workers"][1]["current"].is_null());
    }

    #[test]
    fn counters_follow_the_frames_and_add_up_to_the_album() {
        let progress = fake(6);
        // An album of 10 frames, 4 of them read in an earlier run.
        for stage in ["read", "detect", "sharpness"] {
            progress.carry(stage, 4);
            progress.plan(stage, 6);
        }
        for stage in ["group", "pick"] {
            progress.plan(stage, 10);
        }
        let stage = |p: &Arc<Progress>, id: &str| {
            let snap = p.snapshot();
            let node = snap.pipeline.stages.iter().find(|s| s.id == id).unwrap();
            (node.done, node.total, node.errors)
        };
        assert_eq!(stage(&progress, "read"), (4, 10, 0), "a resume starts at 4");

        // Frame 1 gets all the way through; frame 2 is read but the detector fails it.
        let stages = ["read", "detect", "sharpness"];
        for id in stages {
            progress.advance(id, 1);
        }
        progress.advance("read", 1);
        progress.abandon(&stages, 1, true);
        // Frame 3 is a hand reject: never read, it leaves every total.
        progress.abandon(&stages, 0, false);

        assert_eq!(
            stage(&progress, "read"),
            (6, 9, 0),
            "read took 2 of 6 new frames"
        );
        assert_eq!(
            stage(&progress, "detect"),
            (5, 8, 1),
            "the failed frame is the detect stage's error"
        );
        assert_eq!(stage(&progress, "sharpness"), (5, 8, 0));

        // The rest of the album finishes.
        progress.advance("read", 3);
        for id in ["detect", "sharpness"] {
            progress.advance(id, 3);
        }
        for id in stages {
            let (done, total, _) = stage(&progress, id);
            assert_eq!(done, total, "{id} ends with every frame through it");
        }
        // album = frames in the stage + frames that failed in it or before it + hand rejects
        let (_, read_total, _) = stage(&progress, "read");
        assert_eq!(read_total + 1, 10, "10 frames less the one hand reject");

        progress.settle("group", 8);
        progress.settle("pick", 8);
        assert_eq!(stage(&progress, "group"), (8, 8, 0));
        assert_eq!(stage(&progress, "pick"), (8, 8, 0));
    }

    #[test]
    fn a_resumed_header_pass_counts_the_files_an_earlier_run_read() {
        let progress = fake(21);
        progress.album(61);
        // 23 headers were read before the scan stopped; this run has 38 to
        // read beside the earlier ones.
        progress.carry_seed(23);
        progress.seed(0, 38);
        let snap = progress.snapshot();
        assert_eq!((snap.done, snap.total), (23, 61), "not 0 of the 38 left");
        let read = &snap.pipeline.stages[0];
        assert_eq!((read.done, read.total), (23, 61));
        progress.seed(10, 38);
        assert_eq!(
            (progress.snapshot().done, progress.snapshot().total),
            (33, 61)
        );
        progress.seed(38, 38);
        let snap = progress.snapshot();
        assert_eq!(
            (snap.pipeline.stages[0].done, snap.pipeline.stages[0].total),
            (0, 0)
        );
        progress.end_seed();
        // A fresh run's seed counts are untouched by the carry.
        let fresh = fake(22);
        fresh.album(61);
        fresh.seed(0, 61);
        assert_eq!((fresh.snapshot().done, fresh.snapshot().total), (0, 61));
    }

    #[test]
    fn a_resume_part_way_through_the_photos_reads_like_a_fresh_run_there() {
        // The same album at the same place, reached two ways in one look:
        // a fresh run that read 23 of 61 photos, and a resumed one told the
        // 23 are already done.
        let fresh = fake(23);
        fresh.album(61);
        fresh.seed(61, 61);
        fresh.end_seed();
        for stage in ["read", "detect", "sharpness", "group", "pick"] {
            fresh.plan(stage, 61);
        }
        for stage in ["read", "detect", "sharpness"] {
            fresh.advance(stage, 23);
        }
        let resumed = fake(24);
        resumed.album(61);
        resumed.carry_seed(61);
        resumed.seed(0, 0);
        resumed.end_seed();
        for stage in ["read", "detect", "sharpness"] {
            resumed.carry(stage, 23);
            resumed.plan(stage, 38);
        }
        for stage in ["group", "pick"] {
            resumed.plan(stage, 61);
        }
        let (fresh_snap, resumed_snap) = (fresh.snapshot(), resumed.snapshot());
        assert_eq!(
            (resumed_snap.done, resumed_snap.total),
            (23, 61),
            "the photos done earlier are in the count"
        );
        for stage in fresh_snap
            .pipeline
            .stages
            .iter()
            .zip(&resumed_snap.pipeline.stages)
        {
            assert_eq!(
                (stage.0.done, stage.0.total),
                (stage.1.done, stage.1.total),
                "{}",
                stage.0.id
            );
        }
        assert!(
            (resumed_snap.overall.fraction - fresh_snap.overall.fraction).abs() < 1e-9,
            "the bar carries on where the fresh run is: {} against {}",
            resumed_snap.overall.fraction,
            fresh_snap.overall.fraction
        );
        assert!(resumed_snap.overall.fraction > 0.0);
        assert!(resumed_snap.overall.fraction < 1.0, "still running");

        // It never goes backwards, a hand reject leaves every total the same
        // way, and a failed photo is out of the stages it never reached.
        let before = resumed_snap.overall.fraction;
        resumed.abandon(&["read", "detect", "sharpness"], 0, false);
        for stage in ["read", "detect", "sharpness"] {
            resumed.advance(stage, 1);
        }
        let after = resumed.snapshot();
        assert!(
            after.overall.fraction >= before,
            "{} after {before}",
            after.overall.fraction
        );
        for stage in &after.pipeline.stages[..3] {
            assert_eq!(stage.total, 60, "{}", stage.id);
        }
        resumed.advance("read", 1);
        resumed.abandon(&["read", "detect", "sharpness"], 1, true);
        let failed = resumed.snapshot();
        assert_eq!(
            (
                failed.pipeline.stages[1].total,
                failed.pipeline.stages[1].errors
            ),
            (59, 1)
        );
        assert_eq!(failed.pipeline.stages[0].total, 60);
        assert!(failed.overall.fraction >= after.overall.fraction);
    }

    #[test]
    fn a_resume_at_naming_counts_the_subjects_already_read() {
        let progress = fake(25);
        progress.album(61);
        progress.carry_seed(61);
        progress.seed(0, 0);
        progress.end_seed();
        // Every photo is culled and grouped; naming got part way through.
        for stage in ["read", "detect", "sharpness"] {
            progress.carry(stage, 61);
        }
        for stage in ["group", "pick"] {
            progress.settle(stage, 61);
        }
        progress.carry(IDENTIFY_OCR, 20);
        progress.plan(IDENTIFY_OCR, 10);
        progress.carry(IDENTIFY_DECISION, 40);
        progress.plan(IDENTIFY_DECISION, 21);
        progress.carry(IDENTIFY_VISION, 25);
        progress.plan(IDENTIFY_VISION, 5);
        let snap = progress.snapshot();
        for node in snap.pipeline.stages.iter().filter(|node| {
            ["read", "detect", "sharpness", "group", "pick"].contains(&node.id.as_str())
        }) {
            assert_eq!(node.status, "done", "{}", node.id);
        }
        for node in snap
            .pipeline
            .stages
            .iter()
            .filter(|node| node.id.starts_with("identify:"))
        {
            assert_eq!(node.status, "running", "{}", node.id);
            assert!(node.done > 0, "{}", node.id);
        }
        assert!(
            snap.overall.fraction > 0.5,
            "the bar is where the work is, not back at the start: {}",
            snap.overall.fraction
        );
        assert!(snap.overall.fraction < 1.0);
        let before = snap.overall.fraction;
        for stage in [IDENTIFY_OCR, IDENTIFY_DECISION, IDENTIFY_VISION] {
            progress.advance(stage, 1);
        }
        let next = progress.snapshot();
        assert!(next.overall.fraction >= before);
        progress.finish("done");
        assert_eq!(progress.snapshot().overall.fraction, 1.0);
    }

    #[test]
    fn a_resume_with_nothing_left_to_seed_does_not_restart_the_first_step() {
        let progress = fake(26);
        progress.album(61);
        // 56 headers are in; the other 5 never fill a column, so every run
        // reads them again. They are the whole of this run's pass.
        progress.carry_seed(56);
        progress.seed(0, 5);
        let snap = progress.snapshot();
        assert_eq!((snap.done, snap.total), (56, 61));
        progress.seed(5, 5);
        progress.end_seed();
        for stage in ["read", "detect", "sharpness"] {
            progress.carry(stage, 61);
        }
        let snap = progress.snapshot();
        assert_eq!(
            (snap.done, snap.total),
            (61, 61),
            "the seeded files stay counted"
        );
        assert_eq!(snap.pipeline.stages[0].status, "done");
        assert_eq!(
            (snap.pipeline.stages[0].done, snap.pipeline.stages[0].total),
            (61, 61)
        );
    }

    #[test]
    fn a_resumes_time_left_comes_from_this_run_only() {
        let progress = fake(27);
        progress.album(61);
        progress.carry_seed(61);
        progress.seed(0, 0);
        progress.end_seed();
        for stage in ["read", "detect", "sharpness"] {
            progress.carry(stage, 23);
            progress.plan(stage, 38);
        }
        for stage in ["group", "pick"] {
            progress.plan(stage, 61);
        }
        let snap = progress.snapshot();
        let read = &snap.pipeline.stages[0];
        assert_eq!(read.rate_per_s, 0.0, "the 23 carried photos took no time");
        assert_eq!(read.eta_s, None);
        // Two photos this run, a breath apart: the pace is theirs alone.
        progress.snapshot();
        for stage in ["read", "detect", "sharpness"] {
            progress.advance(stage, 1);
        }
        progress.snapshot();
        std::thread::sleep(std::time::Duration::from_millis(30));
        for stage in ["read", "detect", "sharpness"] {
            progress.advance(stage, 1);
        }
        let snap = progress.snapshot();
        let read = &snap.pipeline.stages[0];
        assert!(
            read.rate_per_s > 0.0 && read.rate_per_s < 100.0,
            "{}",
            read.rate_per_s
        );
        let eta = read.eta_s.expect("a pace from this run");
        assert!(eta > 0.0 && eta < 60.0 * 37.0, "{eta}");
        assert!(snap.overall.eta_s.unwrap() > eta, "naming is still ahead");
    }

    #[test]
    fn the_time_left_covers_the_stages_that_have_not_started() {
        let progress = fake(7);
        progress.album(100);
        progress.end_seed();
        for stage in ["read", "detect", "sharpness"] {
            progress.plan(stage, 100);
            progress.advance(stage, 50);
        }
        for stage in ["group", "pick"] {
            progress.plan(stage, 100);
        }
        // A pace needs two finished items; the look before them starts the clock.
        for _ in 0..3 {
            progress.snapshot();
            std::thread::sleep(std::time::Duration::from_millis(20));
            for stage in ["read", "detect", "sharpness"] {
                progress.advance(stage, 1);
            }
        }
        let snap = progress.snapshot();
        let read = snap.pipeline.stages[0].eta_s.expect("this step's own time");
        let overall = snap.overall.eta_s.expect("the whole scan's time");
        assert!(
            overall > read + 60.0,
            "fifty namings are ahead: {overall} against {read}"
        );
        assert!(
            !snap.overall.eta_confident,
            "nobody has timed the numbers, moments or names yet"
        );
    }

    #[test]
    fn the_time_left_is_sure_once_every_slow_stage_was_timed_before() {
        let mut paces = Paces::default();
        for stage in [
            crate::pace::CULL,
            IDENTIFY_OCR,
            IDENTIFY_DECISION,
            IDENTIFY_VISION,
        ] {
            paces.0.insert(
                stage.to_string(),
                crate::pace::Pace {
                    seconds: 0.5,
                    per_photo: 0.5,
                },
            );
        }
        let progress = Progress::new(
            7,
            vec![
                StageSpec::new("read", 2),
                StageSpec::new("detect", 2),
                StageSpec::new("sharpness", 2),
                StageSpec::new(IDENTIFY_OCR, 1),
                StageSpec::new(IDENTIFY_DECISION, 1),
                StageSpec::new(IDENTIFY_VISION, 1),
                StageSpec::new("group", 1),
                StageSpec::new("pick", 1),
            ],
            &[],
            paces,
        );
        progress.album(100);
        progress.end_seed();
        for stage in ["read", "detect", "sharpness", "group", "pick"] {
            progress.plan(stage, 100);
        }
        let overall = progress.snapshot().overall;
        assert!(overall.eta_confident, "{overall:?}");
        // A hundred photos and fifty of each of the three, half a second each,
        // and some seconds for the models to load.
        let left = overall.eta_s.unwrap();
        assert!((125.0..160.0).contains(&left), "{left}");
    }

    #[test]
    fn a_skipped_sub_stage_says_skipped_and_has_no_counters() {
        let progress = fake(11);
        progress.plan(IDENTIFY_OCR, 10);
        progress.advance(IDENTIFY_OCR, 3);
        progress.skip_stage(IDENTIFY_OCR);
        let node = progress
            .snapshot()
            .pipeline
            .stages
            .into_iter()
            .find(|s| s.id == IDENTIFY_OCR)
            .unwrap();
        assert_eq!(node.status, "skipped");
        assert_eq!((node.done, node.total), (0, 0), "no phantom work");
        assert_eq!(node.workers_total, 0);
    }

    #[test]
    fn a_worker_reports_its_lifecycle_and_when_it_last_reported() {
        let progress = fake(12);
        progress.busy(IDENTIFY_OCR, 0, IDENTIFY_OCR, "ocr", "IMG_1.CR3");
        let working = progress.snapshot();
        let lane = &working.pipeline.workers[2];
        assert_eq!(lane.state, "working");
        assert_eq!(lane.step.as_deref(), Some("ocr"));
        assert!(lane.last_report_at > 0, "the screen's heartbeat");
        assert_eq!(lane.stage, IDENTIFY_OCR);

        progress.waiting(
            IDENTIFY_OCR,
            0,
            IDENTIFY_DECISION,
            "paused",
            "wait",
            "IMG_1.CR3",
        );
        assert_eq!(
            progress.snapshot().pipeline.workers[2].state,
            "paused",
            "a paused worker never looks busy"
        );

        progress.worker_failed(IDENTIFY_OCR, 0);
        assert_eq!(
            progress.snapshot().pipeline.workers[2].state,
            "failed",
            "a dead worker says failed, never busy"
        );

        progress.idle(IDENTIFY_OCR, 0);
        assert_eq!(
            progress.snapshot().pipeline.workers[2].state,
            "done",
            "a worker with nothing in hand is not working"
        );

        progress.fail_stage(IDENTIFY_VISION, "The vision service did not answer");
        let node = progress
            .snapshot()
            .pipeline
            .stages
            .into_iter()
            .find(|s| s.id == IDENTIFY_VISION)
            .unwrap();
        assert_eq!(node.status, "failed");
        assert_eq!(
            node.error.as_deref(),
            Some("The vision service did not answer"),
            "a failure carries a plain reason"
        );
    }

    #[test]
    fn a_progress_node_carries_its_skip_consequence_and_can_be_unskipped() {
        let progress = fake(14);
        let node = |id: &str| {
            progress
                .snapshot()
                .pipeline
                .stages
                .into_iter()
                .find(|s| s.id == id)
                .unwrap()
        };
        assert_eq!(
            node(IDENTIFY_VISION).skip_consequence.as_deref(),
            conrod_core::progress::skip_consequence(IDENTIFY_VISION)
        );
        assert_eq!(
            node("read").skip_consequence,
            None,
            "a feed stage cannot be skipped, so it has no consequence"
        );
        progress.skip_stage(IDENTIFY_VISION);
        assert_eq!(node(IDENTIFY_VISION).status, "skipped");
        progress.reset_stage(IDENTIFY_VISION);
        let back = node(IDENTIFY_VISION);
        assert_eq!(back.status, "pending");
        assert_eq!(
            back.workers_total, 1,
            "the laid-out worker count comes back with the un-skip"
        );
    }

    #[test]
    fn a_stage_is_parked_until_its_last_worker_leaves_the_pause_point() {
        let progress = fake(15);
        let node = |p: &Progress| {
            p.snapshot()
                .pipeline
                .stages
                .into_iter()
                .find(|n| n.id == "detect")
                .unwrap()
        };
        assert!(!node(&progress).parked);
        progress.park_stage("detect");
        progress.park_stage("detect");
        let parked = node(&progress);
        assert!(parked.parked, "a worker is holding at the stage pause");
        assert_eq!(parked.status, "paused");
        progress.unpark_stage("detect");
        let parked = node(&progress);
        assert!(parked.parked, "one worker left, one is still held");
        assert_eq!(parked.status, "paused", "a sibling leaving never un-pauses");
        progress.unpark_stage("detect");
        let running = node(&progress);
        assert!(!running.parked);
        assert_ne!(running.status, "paused");
    }

    #[test]
    fn a_paused_worker_reports_paused_even_from_the_cull_pool() {
        let progress = fake(15);
        progress.busy("read", 0, "detect", "detect", "IMG_1.CR3");
        progress.worker_paused("read", 0);
        let lane = &progress.snapshot().pipeline.workers[0];
        assert_eq!(lane.state, "paused");
        assert_eq!(lane.waiting_for.as_deref(), Some("paused"));
        assert_eq!(
            lane.stage, "detect",
            "the lane keeps the stage it was on, but is not busy in it"
        );
    }

    #[test]
    fn a_disabled_sub_stage_is_laid_out_skipped_by_for_scan() {
        let settings = conrod_core::settings::Settings {
            identify_ocr: false,
            ..conrod_core::settings::Settings::default()
        };
        let progress = for_scan(13, &settings, true, Paces::default());
        let snap = progress.snapshot();
        let node = |id: &str| {
            snap.pipeline
                .stages
                .iter()
                .find(|s| s.id == id)
                .unwrap()
                .clone()
        };
        let ocr = node(IDENTIFY_OCR);
        assert_eq!(ocr.status, "skipped", "OCR is off for this album");
        assert_eq!((ocr.workers_total, ocr.total), (0, 0), "no phantom lane");
        assert_ne!(
            node(IDENTIFY_VISION).status,
            "skipped",
            "vision follows use_vlm"
        );
    }

    #[test]
    fn for_scan_gives_every_identify_stage_its_own_lanes_and_gates_decision() {
        let settings = conrod_core::settings::Settings {
            analysis_workers: 1,
            identify_vision_workers: 4,
            identify_decision_workers: 2,
            identify_decision: false,
            ..conrod_core::settings::Settings::default()
        };
        let progress = for_scan(16, &settings, true, Paces::default());
        // Numbers are read beside the naming: worker 1 of each is somebody else.
        progress.busy(IDENTIFY_OCR, 0, IDENTIFY_OCR, "ocr", "IMG_1.CR3");
        progress.busy(IDENTIFY_VISION, 0, IDENTIFY_VISION, "vision", "IMG_2.CR3");
        let snap = progress.snapshot();
        let file = |stage: &str| {
            snap.pipeline
                .workers
                .iter()
                .find(|lane| lane.stage == stage && lane.state == "working")
                .and_then(|lane| lane.file.clone())
        };
        assert_eq!(file(IDENTIFY_OCR).as_deref(), Some("IMG_1.CR3"));
        assert_eq!(file(IDENTIFY_VISION).as_deref(), Some("IMG_2.CR3"));
        let decision = node(&progress, IDENTIFY_DECISION);
        assert_eq!(
            decision.status, "skipped",
            "identify_decision: false starts identify:decision as skipped"
        );
        assert_eq!(decision.workers_total, 0);
    }

    #[test]
    fn dealership_for_scan_emits_workflow_stages_and_tracks_tag_and_plate_progress() {
        let settings = conrod_core::settings::Settings {
            scan_profile: "auto-dealer".into(),
            use_dealer_tagger: true,
            ..conrod_core::settings::Settings::default()
        };
        let progress = for_scan(42, &settings, false, Paces::default());
        let snap = progress.snapshot();
        assert_eq!(snap.workflow_id.as_deref(), Some("dealership"));
        let ids: Vec<&str> = snap.pipeline.stages.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "read",
                "sharpness",
                TAG_ANGLES,
                READ_PLATES,
                "group",
                "pick"
            ]
        );
        assert_eq!(snap.stage_count, 6);
        assert!(
            !ids.contains(&"detect")
                && !ids.contains(&IDENTIFY_OCR)
                && !ids.contains(&IDENTIFY_DECISION)
                && !ids.contains(&IDENTIFY_VISION)
        );
        progress.album(10);
        progress.end_seed();
        progress.plan("read", 10);
        progress.plan("sharpness", 10);
        progress.plan(TAG_ANGLES, 10);
        progress.phase(TAG_ANGLES);
        progress.busy("read", 0, TAG_ANGLES, "tag_angles", "IMG_1.JPG");
        progress.advance(TAG_ANGLES, 4);
        let mid = progress.snapshot();
        assert_eq!(mid.stage, TAG_ANGLES);
        assert_eq!(mid.stage_index, 2);
        assert_eq!((mid.done, mid.total), (4, 10));
        assert_eq!(node(&progress, TAG_ANGLES).workers_busy, 1);
        progress.idle("read", 0);

        progress.phase(READ_PLATES);
        progress.total(READ_PLATES, 3);
        progress.busy(READ_PLATES, 0, READ_PLATES, "read_plates", "IMG_2.JPG");
        progress.advance(READ_PLATES, 2);
        let plate_snap = progress.snapshot();
        assert_eq!(plate_snap.stage, READ_PLATES);
        assert_eq!(plate_snap.stage_index, 3);
        assert_eq!((plate_snap.done, plate_snap.total), (2, 3));
        assert_eq!(node(&progress, READ_PLATES).workers_busy, 1);
        progress.idle(READ_PLATES, 0);
        progress.finish_stage(READ_PLATES);
        assert_eq!(node(&progress, READ_PLATES).status, "done");

        // Switching use_dealer_tagger off removes tag_angles and read_plates.
        let off = conrod_core::settings::Settings {
            scan_profile: "auto-dealer".into(),
            use_dealer_tagger: false,
            ..conrod_core::settings::Settings::default()
        };
        let p_off = for_scan(43, &off, false, Paces::default());
        let off_ids: Vec<String> = p_off
            .snapshot()
            .pipeline
            .stages
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(off_ids, ["read", "sharpness", "group", "pick"]);
    }
}
