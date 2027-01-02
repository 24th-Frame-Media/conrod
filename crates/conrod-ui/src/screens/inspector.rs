// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Review inspector (`--page review`'s right pane), split lane L42.
//!
//! `ui/panel/inspector.slint` draws what this fills: the head (car, file,
//! camera, date), the decide buttons and stars, the why note, the three tabs
//! (Photo, Subjects, Burst) and the burst box. React is the reference
//! (`frontend/src/components/Inspector.tsx`); every word is computed here
//! through the ported conrod-view modules: `inspector` for the head and the
//! Photo tab's details, `shot`/`composition`/`moments` for the Photo tab,
//! `review` for the facts (the classifier line included), the excluded test
//! and the why note, `decisions` for the marks and the stack actions, and
//! `stacks` for the burst the frame sits in.
//!
//! The Subjects tab hosts L43's merged detections panel: this controller
//! hands it the kind-filtered review for the frame on show
//! (`detections_ctl::install_review`, the `filterByKind` rule staying here in
//! `conrod_view::inspector::filter_by_kind`) and passes the empty message
//! React passes. A mark is applied locally at once (React's optimistic
//! decide) and sent to the bridge off the UI thread. Where Review is live
//! its press/stack paths own the decision (walls, one undo step, the
//! writer, the re-read on a refused write); the fallback here sends its
//! marks as one job and, when the engine refuses one, puts that frame's
//! marks back and says so instead of leaving the optimistic copy standing.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use conrod_core::moments::vocabulary as moments_vocabulary;
use conrod_core::profile::ShootPreset;
use conrod_core::workflow::WorkflowSpec;

use super::pictures::RetryQueue;
use conrod_view::album::{album_lanes, album_palette, album_preset, album_setting, album_workflow};
use conrod_view::composition::composition_labels;
use conrod_view::decisions::{apply_decision, low_star_badge, stack_decision, KeepId, MarkValues};
use conrod_view::i18n::{t, tn};
use conrod_view::inspector::{
    car_colour, car_detail, car_title, classifier_line, detail_rows, filter_by_kind,
    people_boxes_only, position_line, review_kind, shot_lines, star_source, ReviewKind,
};
use conrod_view::moments::{describe, lift_note, moments_of};
use conrod_view::review::{self, frame_excluded, frame_rejected, ReviewFrameFacts};
use conrod_view::stacks::{self, Stack};
use conrod_view::subjects::VEHICLES;
use conrod_view::types::{Detection, Frame, Job, Review};
use conrod_view::wizard::WIZARD_GROUPS;
use serde_json::{json, Value};
use slint::{ComponentHandle, Image, Model, VecModel};

use crate::bridge::adoption::{self, Adoption};
use crate::bridge::api::Api;
use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::images::thumbs::{ThumbEvent, ThumbService, ThumbSettings, MARGIN};
use crate::images::Pending;
use crate::models::kept;
use crate::screens::detections_ctl;
use crate::{
    App, DealerTagChip, DetectionsState, InspectorBurstFrame, InspectorRow, InspectorState,
    InspectorTag, Shell,
};

/// How often the controller looks for landed burst thumbnails.
const TICK: Duration = Duration::from_millis(33);
/// How long a thumbnail waits for its file to appear before asking again.
const RETRY: Duration = Duration::from_millis(250);
/// How often the payload is re-read on the thumb timer (the Review body's
/// own refresh cadence), so a payload installed empty cannot stay empty.
const PAYLOAD_REFRESH: Duration = Duration::from_secs(4);
/// How many tries a thumbnail gets, a few seconds' worth.
const TRIES: u32 = 40;
/// The burst thumb's long edge: the cell is 54 px wide, two on a high-DPI
/// screen.
const THUMB_PX: f32 = 108.0;
/// Maximum number of decoded burst thumbnail images retained in memory.
const MAX_IMAGES: usize = 256;

/// An album's row, or its id alone when no list has it.
fn row_or_bare(row: Option<&Job>, job_id: i64) -> Job {
    row.cloned().unwrap_or_else(|| Job {
        id: job_id,
        ..Job::default()
    })
}

/// The preset's parent group (`profileParent`, `types.ts:513-515`).
fn parent_of(preset: &str) -> &'static str {
    for group in WIZARD_GROUPS.iter() {
        if group.id == preset || group.choices.iter().any(|choice| choice.id == preset) {
            return group.id;
        }
    }
    "mix"
}

/// The Subjects list kind for this album (`Review.tsx:730-734`).
fn kind_of(job: &Job, settings: &Value) -> ReviewKind {
    let lanes = album_lanes(job, settings);
    review_kind(
        parent_of(&album_preset(job, settings)),
        lanes.vehicles,
        lanes.people,
    )
}

/// Apply a mark patch onto one local `Frame` copy.
fn apply_mark_patch(frame: &mut Frame, patch: &Value) {
    if let Some(picked) = patch.get("picked").and_then(Value::as_bool) {
        frame.picked = i64::from(picked);
    }
    if let Some(rejected) = patch.get("rejected").and_then(Value::as_bool) {
        frame.rejected = i64::from(rejected);
    }
    if let Some(stars) = patch.get("stars") {
        frame.manual_stars = stars.as_i64();
    }
}

/// Re-derive the facts, keepers and stacks from the frames as they now
/// stand in `state` (after a local mark, or a refused one put back).
fn rederive(state: &mut State) {
    let facts = review::build_facts(&state.review);
    state.keepers = stacks::keeper_ids(&state.review.frames, &facts);
    state.facts = facts;
    state.stacks = stacks::build_stacks(
        &state.review.frames,
        &state.facts,
        &state.keepers,
        &state.review.frames,
        false,
    );
}

/// The live inspector controller for `instance`, for a worker reply.
fn live_instance(instance: u64) -> Option<Rc<InspectorCtl>> {
    LIVE.with(|live| {
        live.borrow()
            .as_ref()
            .and_then(|weak| weak.upgrade())
            .filter(|ctl| ctl.instance == instance)
    })
}

/// The mark values as the bridge's `mark` patch (only the fields set).
fn mark_patch(values: &MarkValues, explicit_stars: Option<Option<i64>>) -> Value {
    let mut patch = json!({});
    if let Some(stars) = explicit_stars {
        patch["stars"] = match stars {
            Some(stars) => json!(stars),
            None => Value::Null,
        };
    } else if let Some(stars) = values.stars {
        patch["stars"] = json!(stars);
    }
    if let Some(rejected) = values.rejected {
        patch["rejected"] = json!(rejected);
    }
    if let Some(picked) = values.picked {
        patch["picked"] = json!(picked);
    }
    patch
}

/// The Identify answer as React words it (`Inspector.tsx:81-84`): the make,
/// model, colour and #number joined, "Nothing recognised" when the model
/// saw nothing, or the refusal when the ask failed. A `null` reply (the
/// mock's unmocked default) reads as nothing recognised.
fn format_guess(result: anyhow::Result<Value>) -> String {
    match result {
        Err(error) => t(
            "Could not ask: {error}",
            Some(&[("error", error.to_string())]),
            None,
        ),
        Ok(value) => {
            let word = |key: &str| {
                value
                    .get(key)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|word| !word.is_empty())
                    .map(str::to_string)
            };
            let mut parts: Vec<String> = ["make", "model", "colour"]
                .iter()
                .filter_map(|key| word(key))
                .collect();
            if let Some(number) = word("number") {
                parts.push(format!("#{number}"));
            }
            if parts.is_empty() {
                t("Nothing recognised", None, None)
            } else {
                parts.join(" · ")
            }
        }
    }
}

// ---- the controller ---------------------------------------------------------

struct State {
    job: Job,
    settings: Value,
    review: Review,
    /// `poll::stamp_of` of `review` as the engine last sent it; `None` once
    /// a local mark has changed it or it was read another way.
    stamp: Option<u64>,
    facts: HashMap<i64, ReviewFrameFacts>,
    keepers: HashSet<i64>,
    stacks: Vec<Stack>,
    selected: i64,
    kind: ReviewKind,
}

impl State {
    fn workflow(&self) -> WorkflowSpec {
        self.review
            .workflow
            .clone()
            .unwrap_or_else(|| album_workflow(Some(&self.job), Some(&self.settings)))
    }
}

/// The inspector's controller: the frame on show, its marks and the burst
/// thumbnails, shared between the Slint callbacks and the thumb timer.
static INSTANCE_NEXT: AtomicU64 = AtomicU64::new(1);

fn next_instance() -> u64 {
    INSTANCE_NEXT.fetch_add(1, Ordering::Relaxed)
}

pub struct InspectorCtl {
    app: slint::Weak<App>,
    instance: u64,
    engine: Option<Arc<dyn EngineApi>>,
    exec: Option<Exec>,
    /// Tests read on an album move and for an unknown frame in place: the
    /// testing backend has no event loop to deliver a worker's reply. The
    /// tests of the async path turn this off.
    sync_reads: Cell<bool>,
    state: RefCell<State>,
    /// The detections panel's controller, kept alive while it is hosted.
    detections: RefCell<Option<Rc<detections_ctl::DetectionsCtl>>>,
    identify_busy: Cell<bool>,
    /// Ticks left to re-show the pane on a demo/snapshot run: the shell's
    /// layout applies just after install (its first heartbeat), so one
    /// write would be overwritten before the snapshot.
    force_ticks: Cell<u32>,
    /// When the album payload was last re-read from the engine.
    payload_at: Cell<Instant>,
    poll_wait: Cell<Option<Instant>>,
    seen: Arc<crate::poll::Seen>,
    /// One periodic payload read at a time; a newer request supersedes by
    /// token.
    payload_inflight: Cell<bool>,
    payload_token: Cell<u64>,
    /// The token of the read started last: only its reply ends the wait, so a
    /// reply left behind by an overtaking read cannot clear the newer one.
    reading_token: Cell<u64>,
    /// A frame the host named before the payload holding it landed: shown
    /// when the read that is on its way applies.
    pending_frame: Cell<Option<(i64, i64)>>,
    /// Local marks applied since a periodic read started: a reply older than
    /// one must not overwrite them.
    edit_seq: Cell<u64>,

    // Burst thumbnails.
    thumbs: Arc<ThumbService>,
    events: crossbeam_channel::Receiver<ThumbEvent>,
    held: RefCell<HashMap<i64, Pending>>,
    asked: RefCell<HashSet<i64>>,
    retries: RetryQueue,
    images: RefCell<HashMap<i64, Image>>,
    burst_model: Rc<VecModel<InspectorBurstFrame>>,
    burst_ids: RefCell<Vec<i64>>,
    timer: slint::Timer,
}

// The inspector's controller, for the worker's payload reply.
thread_local! {
    static LIVE: RefCell<Option<std::rc::Weak<InspectorCtl>>> =
        const { RefCell::new(None) };
}

/// The one periodic payload read that ran off the window thread, with its
/// pure facts, keepers and stacks.
struct LoadedPayload {
    row: Option<Job>,
    review: Review,
    facts: HashMap<i64, ReviewFrameFacts>,
    keepers: HashSet<i64>,
    stacks: Vec<Stack>,
    kind: ReviewKind,
    /// The worker found the payload unchanged since the stamp the window
    /// held: `review`, `facts`, `keepers` and `stacks` are empty and unused.
    same: bool,
    stamp: Option<u64>,
}

impl InspectorCtl {
    fn new(
        app: &App,
        job: Job,
        settings: Value,
        review: Review,
        precomputed: Option<(HashMap<i64, ReviewFrameFacts>, HashSet<i64>)>,
        engine: Option<Arc<dyn EngineApi>>,
        state: Option<&str>,
        force_visible: bool,
    ) -> Rc<InspectorCtl> {
        let (facts, keepers) = match precomputed {
            Some(parts) => parts,
            None => {
                let facts = review::build_facts(&review);
                let keepers = stacks::keeper_ids(&review.frames, &facts);
                (facts, keepers)
            }
        };
        let all_stacks =
            stacks::build_stacks(&review.frames, &facts, &keepers, &review.frames, false);
        let selected = review.frames.first().map(|frame| frame.id).unwrap_or(-1);
        let kind = kind_of(&job, &settings);
        let (sender, events) = crossbeam_channel::unbounded();
        let colors = Arc::new(crate::color::ColorState::new(
            crate::color::monitor::MonitorProfile::srgb(),
        ));
        let thumbs = ThumbService::new(ThumbSettings::default(), colors, move |event| {
            let _ = sender.send(event);
        });
        let exec = engine.clone().map(Exec::new);
        let ctl = Rc::new(InspectorCtl {
            app: app.as_weak(),
            instance: next_instance(),
            engine,
            exec,
            sync_reads: Cell::new(cfg!(test)),
            state: RefCell::new(State {
                job,
                settings,
                review,
                stamp: None,
                facts,
                keepers,
                stacks: all_stacks,
                selected,
                kind,
            }),
            detections: RefCell::new(None),
            identify_busy: Cell::new(false),
            force_ticks: Cell::new(0),
            payload_at: Cell::new(Instant::now()),
            poll_wait: Cell::new(None),
            seen: Arc::default(),
            payload_inflight: Cell::new(false),
            payload_token: Cell::new(0),
            reading_token: Cell::new(0),
            pending_frame: Cell::new(None),
            edit_seq: Cell::new(0),
            thumbs,
            events,
            held: RefCell::new(HashMap::new()),
            asked: RefCell::new(HashSet::new()),
            retries: RetryQueue::new(),
            images: RefCell::new(HashMap::new()),
            burst_model: Rc::new(VecModel::from(Vec::<InspectorBurstFrame>::new())),
            burst_ids: RefCell::new(Vec::new()),
            timer: slint::Timer::default(),
        });
        let tab = match state {
            Some("subjects") => "subjects",
            Some("burst") => "burst",
            _ => "photo",
        };
        if let Some(app) = ctl.app.upgrade() {
            app.global::<InspectorState>().set_tab(tab.into());
        }
        if force_visible {
            ctl.force_ticks.set(120);
        }
        ctl.install_detections();
        ctl
    }

    fn state(&self) -> std::cell::Ref<'_, State> {
        self.state.borrow()
    }

    fn frame(&self, id: i64) -> Option<Frame> {
        self.state()
            .review
            .frames
            .iter()
            .find(|frame| frame.id == id)
            .cloned()
    }

    /// The stack (and burst number) holding `id`, if the album stacks it.
    fn stack_at(&self, id: i64) -> Option<(usize, Stack)> {
        let state = self.state();
        state.stacks.iter().enumerate().find_map(|(index, stack)| {
            stack
                .frames
                .iter()
                .any(|frame| frame.id == id)
                .then(|| (index, stack.clone()))
        })
    }

    /// Hand the Subjects tab to the merged detections panel (L43): the
    /// kind-filtered review, for the frame on show.
    fn install_detections(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let (review, frame, kind) = {
            let state = self.state();
            (state.review.clone(), state.selected, state.kind)
        };
        let mut filtered = review;
        filtered.detections = filter_by_kind(&filtered.detections, kind);
        let frame_opt = (frame >= 0).then_some(frame);
        if let Some(ctl) = self.detections.borrow().clone() {
            ctl.set_review(filtered, frame_opt, self.engine.as_ref());
            return;
        }
        let ctl =
            detections_ctl::install_review(&app, filtered, frame_opt, self.engine.clone(), None);
        *self.detections.borrow_mut() = Some(ctl);
    }

    /// The album on show: the shell's open one (`Shell.job`, as every Review
    /// sheet reads it), else the job this controller was installed with.
    fn selected_job(&self) -> Option<i64> {
        let app = self.app.upgrade();
        if let Some(app) = app {
            let shell = app.global::<Shell>().get_job();
            if shell >= 0 {
                return Some(i64::from(shell));
            }
        }
        Some(self.state().job.id).filter(|id| *id > 0)
    }

    /// Whether the shell has opened an album this controller is not showing.
    fn album_moved(&self) -> bool {
        let Some(wanted) = self.selected_job() else {
            return false;
        };
        self.state().job.id != wanted
    }

    /// The row of `job_id`: the job board's, the engine's where that has none
    /// yet, else the one in hand.
    fn job_row(&self, job_id: i64) -> Option<Job> {
        let engine = self.engine.clone()?;
        crate::job_board::row_of(&Api::new(engine), job_id).or_else(|| self.held_row(job_id))
    }

    fn held_row(&self, job_id: i64) -> Option<Job> {
        let state = self.state();
        (state.job.id == job_id).then(|| state.job.clone())
    }

    /// Put the pane's loading plate up or down.
    fn set_loading(&self, on: bool) {
        if let Some(app) = self.app.upgrade() {
            app.global::<InspectorState>().set_loading(on);
        }
    }

    /// Follow another frame (a burst row, or the host's selection).
    fn set_frame(&self, id: i64) {
        if id < 0 {
            return;
        }
        if self.frame(id).is_none() {
            // The pick may belong to the album the shell has just opened,
            // arriving before the re-read noticed the move. Read it off the
            // window's thread and show the frame when the payload lands.
            if self.exec.is_some() && !self.sync_reads.get() {
                // It belongs to the album it was named in: a later album's
                // payload must not take it.
                if let Some(job) = self.selected_job() {
                    self.pending_frame.set(Some((job, id)));
                }
                if !self.payload_inflight.get() {
                    self.refresh_payload_soon();
                }
                self.set_loading(self.payload_inflight.get());
                return;
            }
            self.refresh_payload();
        }
        if self.frame(id).is_none() {
            return;
        }
        self.state.borrow_mut().selected = id;
        if self
            .app
            .upgrade()
            .is_some_and(|app| app.global::<InspectorState>().get_tab() == "subjects")
        {
            self.install_detections();
        }
        self.rebuild();
    }

    /// Apply one mark patch locally at once and send it to the bridge.
    fn decide(&self, id: i64, patch: &Value) {
        let prior: Vec<Frame> = self.frame(id).into_iter().collect();
        self.edit_seq.set(self.edit_seq.get().wrapping_add(1));
        {
            let mut state = self.state.borrow_mut();
            state.stamp = None;
            if let Some(frame) = state.review.frames.iter_mut().find(|frame| frame.id == id) {
                apply_mark_patch(frame, patch);
            }
            rederive(&mut state);
        }
        if let (Some(exec), Some(app)) = (&self.exec, self.app.upgrade()) {
            self.send_marks(&app, exec, vec![(id, patch.clone())], prior);
        }
        self.rebuild();
    }

    /// Send marks off the UI thread as one job, in order. The reply puts
    /// back the marks of every frame the engine refused (see
    /// [`Self::marks_failed`]); a pool that will not take the job is the
    /// same refusal, said at once.
    fn send_marks(&self, app: &App, exec: &Exec, changes: Vec<(i64, Value)>, priors: Vec<Frame>) {
        let instance = self.instance;
        let done_priors = priors.clone();
        let failed_priors = priors.clone();
        let all_ids: Vec<i64> = changes.iter().map(|(id, _)| *id).collect();
        let failed_ids = all_ids.clone();
        let sent = exec.run_or(
            app,
            move |engine| {
                let api = Api::new(engine);
                let mut failed = Vec::new();
                let mut error = String::new();
                for (id, patch) in changes {
                    if let Err(reason) = api.mark(id, patch) {
                        if failed.is_empty() {
                            error = reason.to_string();
                        }
                        failed.push(id);
                    }
                }
                (failed, error)
            },
            move |_app, (failed, error): (Vec<i64>, String)| {
                if !failed.is_empty() {
                    if let Some(ctl) = live_instance(instance) {
                        ctl.marks_failed(&done_priors, &failed, &error);
                    }
                }
            },
            move |_app| {
                if let Some(ctl) = live_instance(instance) {
                    ctl.marks_failed(
                        &failed_priors,
                        &failed_ids,
                        "the engine failed on this command",
                    );
                }
            },
        );
        if !sent {
            self.marks_failed(&priors, &all_ids, "the engine could not be reached");
        }
    }

    /// The engine refused these marks: put each refused frame's marks back
    /// as they were before the optimistic change, redraw, and say so. The
    /// frames the engine took keep their new marks.
    fn marks_failed(&self, priors: &[Frame], failed: &[i64], error: &str) {
        if failed.is_empty() {
            return;
        }
        self.edit_seq.set(self.edit_seq.get().wrapping_add(1));
        {
            let mut state = self.state.borrow_mut();
            state.stamp = None;
            for id in failed {
                let prior = priors.iter().find(|prior| prior.id == *id);
                let frame = state.review.frames.iter_mut().find(|frame| frame.id == *id);
                if let (Some(frame), Some(prior)) = (frame, prior) {
                    frame.picked = prior.picked;
                    frame.rejected = prior.rejected;
                    frame.manual_stars = prior.manual_stars;
                }
            }
            rederive(&mut state);
        }
        if let Some(app) = self.app.upgrade() {
            let words = if failed.len() == 1 {
                error.to_string()
            } else {
                tn(
                    "1 photo could not be marked and was put back",
                    "{n} photos could not be marked and were put back",
                    failed.len() as f64,
                    Some(&[("n", failed.len().to_string())]),
                    None,
                )
            };
            crate::toast(&app, &words, true);
        }
        self.rebuild();
    }

    /// Confirm or override the selected frame's experimental dealership shot tag.
    fn pick_dealer_tag(&self, tag_id: &str) {
        let id = self.state().selected;
        if id <= 0 {
            return;
        }
        let chosen = tag_id.trim();
        if !conrod_core::dealer::is_valid_tag(chosen) {
            return;
        }
        let mut updated_side: Option<Option<String>> = None;
        let prior_raw: Option<String>;
        {
            let mut state = self.state.borrow_mut();
            state.stamp = None;
            let Some(frame) = state.review.frames.iter_mut().find(|f| f.id == id) else {
                return;
            };
            prior_raw = frame.dealer_tag.clone();
            let mut tag = conrod_core::dealer::DealerTag::from_json(frame.dealer_tag.as_deref())
                .unwrap_or(conrod_core::dealer::DealerTag {
                    tag: chosen.to_string(),
                    prob: 1.0,
                    side: None,
                    side_prob: None,
                    flags: conrod_core::dealer::DealerTagFlags::default(),
                    top3: vec![conrod_core::dealer::DealerTagCandidate {
                        tag: chosen.to_string(),
                        prob: 1.0,
                    }],
                    confirmed: true,
                });
            let next_prob = if tag.tag == chosen {
                tag.prob
            } else {
                tag.top3
                    .iter()
                    .find(|c| c.tag == chosen)
                    .map(|c| c.prob)
                    .unwrap_or(1.0)
            };
            tag.tag = chosen.to_string();
            tag.prob = next_prob;
            if !conrod_core::dealer::is_side_required(chosen) {
                tag.side = None;
                tag.side_prob = None;
                updated_side = Some(None);
            }
            tag.confirmed = true;
            frame.dealer_tag = serde_json::to_string(&tag).ok();
            let drive_side =
                album_setting(Some(&state.job), "dealer_drive_side", Some(&state.settings))
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_else(|| "rhd".into());
            let all_tags: Vec<conrod_core::dealer::DealerTag> = state
                .review
                .frames
                .iter()
                .filter_map(|f| conrod_core::dealer::DealerTag::from_json(f.dealer_tag.as_deref()))
                .collect();
            let workflow = state.workflow();
            if state.review.dealer_checklist.is_some()
                || (workflow.runs_shot_tagger() || workflow.is_single_vehicle())
                    && !all_tags.is_empty()
            {
                state.review.dealer_checklist =
                    Some(conrod_core::dealer::checklist(all_tags.iter(), &drive_side));
            }
        }
        self.edit_seq.set(self.edit_seq.get().wrapping_add(1));
        self.rebuild();
        let chosen_owned = chosen.to_string();
        if let (Some(exec), Some(app)) = (&self.exec, self.app.upgrade()) {
            let instance = self.instance;
            let sent = exec.run_or(
                &app,
                move |engine| {
                    let api = Api::new(engine);
                    let side_ref = updated_side.as_ref().map(|o| o.as_deref());
                    api.set_dealer_tag(id, Some(&chosen_owned), side_ref)
                        .map_err(|e| e.to_string())
                },
                move |_app, res: std::result::Result<Value, String>| {
                    if let Err(err) = res {
                        if let Some(ctl) = live_instance(instance) {
                            {
                                let mut state = ctl.state.borrow_mut();
                                if let Some(frame) =
                                    state.review.frames.iter_mut().find(|f| f.id == id)
                                {
                                    frame.dealer_tag = prior_raw.clone();
                                }
                            }
                            if let Some(app) = ctl.app.upgrade() {
                                crate::toast(&app, &err, true);
                            }
                            ctl.rebuild();
                        }
                    } else if let Some(ctl) = live_instance(instance) {
                        ctl.refresh_payload_soon();
                    }
                },
                move |_app| {},
            );
            if !sent {
                self.rebuild();
            }
        }
    }

    /// Save one edited field of the album's single-vehicle details (`DealerCarInfo`).
    fn save_dealer_car_field(&self, field: &str, value: &str) {
        let Some(job_id) = self.selected_job() else {
            return;
        };
        let trimmed = value.trim().to_string();
        let (prior, next) = {
            let mut state = self.state.borrow_mut();
            let prior = state.review.dealer_car_info.clone();
            let mut info = prior.clone().unwrap_or_default();
            match field {
                "plate" => {
                    if info.plate == trimmed {
                        return;
                    }
                    info.plate = trimmed;
                    info.plate_auto = false;
                }
                "odometer_km" => {
                    if info.odometer_km == trimmed {
                        return;
                    }
                    info.odometer_km = trimmed;
                }
                "make" => {
                    if info.make == trimmed {
                        return;
                    }
                    info.make = trimmed;
                }
                "model" => {
                    if info.model == trimmed {
                        return;
                    }
                    info.model = trimmed;
                }
                "year" => {
                    if info.year == trimmed {
                        return;
                    }
                    info.year = trimmed;
                }
                "stock_no" => {
                    if info.stock_no == trimmed {
                        return;
                    }
                    info.stock_no = trimmed;
                }
                _ => return,
            }
            state.stamp = None;
            state.review.dealer_car_info = Some(info.clone());
            (prior, info)
        };
        self.edit_seq.set(self.edit_seq.get().wrapping_add(1));
        self.rebuild();
        let args = json!({ "jobId": job_id, "info": next });
        if let (Some(exec), Some(app)) = (&self.exec, self.app.upgrade()) {
            let instance = self.instance;
            exec.call(&app, "set_dealer_car_info", args, move |app, res| {
                let Some(ctl) = live_instance(instance) else {
                    return;
                };
                match res {
                    Ok(reply) => {
                        if let Some(saved) = reply
                            .get("dealerCarInfo")
                            .cloned()
                            .and_then(|v| serde_json::from_value(v).ok())
                        {
                            ctl.state.borrow_mut().review.dealer_car_info = Some(saved);
                            ctl.rebuild();
                        }
                    }
                    Err(err) => {
                        ctl.state.borrow_mut().review.dealer_car_info = prior;
                        crate::toast(app, &err.to_string(), true);
                        ctl.rebuild();
                    }
                }
            });
        }
    }

    /// Hand a decision on the frame on show to Review, which has the walls and
    /// the history to keep in step with it. `false` where there is none.
    fn press(&self, action: &str) -> bool {
        let id = self.state().selected;
        self.app
            .upgrade()
            .is_some_and(|app| crate::screens::review::press(&app, id, action))
    }

    /// Keeper (`P`): clear the pick, or keep (which clears a reject).
    fn keeper(&self) {
        if self.press("keep") {
            return;
        }
        let Some(frame) = self.frame(self.state().selected) else {
            return;
        };
        let id = frame.id;
        let patch = if frame.picked != 0 {
            json!({ "picked": false })
        } else {
            mark_patch(&apply_decision(Some(&frame), "keep"), None)
        };
        self.decide(id, &patch);
    }

    /// Reject (`X`): toggle the excluded state, as React's button does.
    fn reject(&self) {
        if self.press("cull") {
            return;
        }
        let id = self.state().selected;
        let Some(frame) = self.frame(id) else {
            return;
        };
        let dets = self
            .state()
            .facts
            .get(&id)
            .map(|facts| facts.dets.clone())
            .unwrap_or_default();
        let excluded = frame_rejected(&frame, &dets);
        self.decide(id, &json!({ "rejected": !excluded }));
    }

    /// Ask the Settings model about this frame (`Identify`): shown only,
    /// never stored (React's `describe_image` call).
    fn identify(&self) {
        if self.identify_busy.get() {
            return;
        }
        let Some(frame) = self.frame(self.state().selected) else {
            return;
        };
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let ui = app.global::<InspectorState>();
        self.identify_busy.set(true);
        ui.set_identify_busy(true);
        ui.set_guess(t("Asking…", None, None).into());
        let Some(exec) = &self.exec else {
            self.identify_busy.set(false);
            ui.set_identify_busy(false);
            ui.set_guess(format_guess(Err(anyhow::anyhow!("no engine"))).into());
            return;
        };
        let instance = self.instance;
        exec.call(
            &app,
            "describe_image",
            json!({ "path": frame.path }),
            move |app, result| {
                LIVE.with(|live| {
                    if let Some(ctl) = live.borrow().as_ref().and_then(|weak| weak.upgrade()) {
                        if ctl.instance == instance {
                            ctl.identify_busy.set(false);
                        }
                    }
                });
                let ui = app.global::<InspectorState>();
                ui.set_identify_busy(false);
                ui.set_guess(format_guess(result).into());
            },
        );
    }

    /// Keep this frame, cull the rest of its burst (`B`).
    fn burst_keep(&self) {
        self.burst_action(true);
    }

    /// Apply a preset to the currently inspected photo.
    fn apply_preset(&self) {
        let Some(frame) = self.frame(self.state().selected) else {
            return;
        };
        if let Some(app) = self.app.upgrade().filter(|_| !frame.path.is_empty()) {
            super::presets::open_for_photo(&app, frame.id, &frame.path);
        }
    }

    /// Open the currently inspected photo in Greycard.
    fn open_in_greycard(&self) {
        let Some(frame) = self.frame(self.state().selected) else {
            return;
        };
        if let Some(app) = self.app.upgrade().filter(|_| !frame.path.is_empty()) {
            super::programs::open(&app, &frame.path);
        }
    }

    /// Cull the whole burst (`Shift+B`).
    fn burst_cull(&self) {
        self.burst_action(false);
    }

    fn burst_action(&self, keep_current: bool) {
        let selected = self.state().selected;
        // Review has the walls and the history: its stack decision is one
        // undo step through the serial writer, which re-reads on a refused
        // write. The pane has no history of its own to keep in step.
        if self
            .app
            .upgrade()
            .is_some_and(|app| crate::screens::review::burst_press(&app, selected, keep_current))
        {
            return;
        }
        let Some((_, stack)) = self.stack_at(selected) else {
            return;
        };
        let keep_id = if keep_current {
            KeepId::Frame(selected)
        } else {
            KeepId::Cull
        };
        let changes: Vec<(i64, Value)> = stack_decision(&stack.frames, keep_id)
            .into_iter()
            .map(|change| (change.id, mark_patch(&change.values, None)))
            .collect();
        if changes.is_empty() {
            return;
        }
        let priors: Vec<Frame> = changes
            .iter()
            .filter_map(|(id, _)| self.frame(*id))
            .collect();
        self.edit_seq.set(self.edit_seq.get().wrapping_add(1));
        {
            let mut state = self.state.borrow_mut();
            state.stamp = None;
            for (id, patch) in &changes {
                if let Some(frame) = state.review.frames.iter_mut().find(|frame| frame.id == *id) {
                    apply_mark_patch(frame, patch);
                }
            }
            rederive(&mut state);
        }
        if let (Some(exec), Some(app)) = (&self.exec, self.app.upgrade()) {
            self.send_marks(&app, exec, changes, priors);
        }
        self.rebuild();
    }

    // ── draw ───────────────────────────────────────────────────────────────

    /// Re-read the album payload for the shell's open job and redraw, keeping
    /// the frame on show while it still exists. Called on
    /// `Shell.review-entered`, on a thumb tick that sees `Shell.job` move,
    /// and throttled on the thumb timer: the install payload alone left a live
    /// inspector on "Select a photo" whenever it was read empty, and it kept
    /// the job captured at install (always the first album) after a switch.
    fn refresh_payload(&self) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let Some(job_id) = self.selected_job() else {
            return;
        };
        // A fresh entry read must win over an older periodic read that was
        // still running when this album was reopened.
        self.payload_token
            .set(self.payload_token.get().wrapping_add(1));
        self.set_loading(false);
        let row = self.job_row(job_id);
        let started = Instant::now();
        let Ok(review) = engine.review(job_id) else {
            return;
        };
        // The album can move on while this read runs; a payload for the one
        // that was on show a moment ago must not overwrite the new one.
        if self.selected_job() != Some(job_id) {
            return;
        }
        let facts = review::build_facts(&review);
        let keepers = stacks::keeper_ids(&review.frames, &facts);
        let all_stacks =
            stacks::build_stacks(&review.frames, &facts, &keepers, &review.frames, false);
        let kind = kind_of(
            &row_or_bare(row.as_ref(), job_id),
            &self.state.borrow().settings,
        );
        crate::ui_trace::span("inspector-entry-read+derive", started, "review");
        self.apply_loaded(
            job_id,
            LoadedPayload {
                row,
                review,
                facts,
                keepers,
                stacks: all_stacks,
                kind,
                same: false,
                stamp: None,
            },
        );
    }

    /// One periodic payload read off the window thread; only one at a time and
    /// a stale reply is ignored.
    fn refresh_payload_async(&self) {
        if !self.visible() || self.payload_inflight.get() {
            return;
        }
        self.read_payload_async(false);
    }

    /// A read the pane needs now (the album moved, or a frame of another one
    /// was named): still off the window's thread, and it supersedes any
    /// periodic read already out.
    fn refresh_payload_soon(&self) {
        if self.sync_reads.get() {
            self.refresh_payload();
            return;
        }
        self.read_payload_async(true);
    }

    /// `urgent`: the pane is waiting on this read (another album, or a frame
    /// of one), so it shows its loading plate until the reply.
    fn read_payload_async(&self, urgent: bool) {
        let Some(job_id) = self.selected_job() else {
            return;
        };
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let Some(exec) = self.exec.as_ref() else {
            self.refresh_payload();
            return;
        };
        let on_board = crate::job_board::job_of(job_id);
        let held = self.held_row(job_id);
        let settings = self.state().settings.clone();
        let token = self.payload_token.get().wrapping_add(1);
        self.payload_token.set(token);
        self.reading_token.set(token);
        self.payload_inflight.set(true);
        let instance = self.instance;
        let edit_seq = self.edit_seq.get();
        let known = self.state.borrow().stamp;
        let seen = self.seen.clone();
        let sent = exec.run_or(
            &app,
            move |engine| {
                let started = Instant::now();
                let found = seen.read(&*engine, job_id, known)?;
                let row = on_board
                    .or_else(|| crate::job_board::row_of(&Api::new(engine.clone()), job_id))
                    .or(held);
                // An unchanged payload is not derived or sent: only the job's
                // own row and kind can differ.
                let same = matches!(found, crate::poll::Found::Same);
                let (stamp, review, facts, keepers, all_stacks) = match found {
                    crate::poll::Found::Same => Default::default(),
                    crate::poll::Found::New { stamp, review } => {
                        let facts = review::build_facts(&review);
                        let keepers = stacks::keeper_ids(&review.frames, &facts);
                        let all_stacks = stacks::build_stacks(
                            &review.frames,
                            &facts,
                            &keepers,
                            &review.frames,
                            false,
                        );
                        (Some(stamp), *review, facts, keepers, all_stacks)
                    }
                };
                let kind = kind_of(&row_or_bare(row.as_ref(), job_id), &settings);
                crate::ui_trace::span("inspector-read+derive", started, "review");
                Some(LoadedPayload {
                    row,
                    review,
                    facts,
                    keepers,
                    stacks: all_stacks,
                    kind,
                    same,
                    stamp,
                })
            },
            move |_app, loaded: Option<LoadedPayload>| {
                let Some(ctl) =
                    LIVE.with(|live| live.borrow().as_ref().and_then(|weak| weak.upgrade()))
                else {
                    return;
                };
                let _ = ctl.apply_async_reply(instance, token, job_id, edit_seq, loaded);
            },
            // The engine panicked: the same as a read that failed, so the
            // in-flight mark and the loading plate come back.
            move |_app| {
                let Some(ctl) =
                    LIVE.with(|live| live.borrow().as_ref().and_then(|weak| weak.upgrade()))
                else {
                    return;
                };
                ctl.read_failed(instance, token, job_id, edit_seq);
            },
        );
        if !sent {
            self.payload_inflight.set(false);
        } else if urgent {
            self.set_loading(true);
        }
    }

    /// The engine panicked on a read: it ends as a read that failed.
    fn read_failed(&self, instance: u64, token: u64, job_id: i64, edit_seq: u64) {
        let _ = self.apply_async_reply(instance, token, job_id, edit_seq, None);
    }

    /// A worker reply for this pane instance: clear its single in-flight
    /// mark even when stale, so the next 4 s tick can queue; only the same
    /// instance with a current page/job/edit generation may apply.
    fn apply_async_reply(
        &self,
        instance: u64,
        token: u64,
        job_id: i64,
        edit_seq: u64,
        loaded: Option<LoadedPayload>,
    ) -> bool {
        let _span = crate::ui_trace::Scope::new("inspector-apply");
        if self.instance != instance {
            return false;
        }
        if token == self.reading_token.get() {
            self.payload_inflight.set(false);
        }
        // Whatever the reply holds, an error or a stale one included, the
        // read the plate waited on is over; a reply that was overtaken leaves
        // the plate to the read that overtook it.
        if self.payload_token.get() == token {
            self.set_loading(false);
        }
        let Some(loaded) = loaded else { return false };
        if self.payload_token.get() != token
            || self.selected_job() != Some(job_id)
            || !self.visible()
            || self.edit_seq.get() != edit_seq
        {
            return false;
        }
        self.apply_loaded(job_id, loaded);
        // A frame named for an album the pane has since left is dropped, not
        // applied to this one.
        if let Some((job, id)) = self.pending_frame.take() {
            if job == job_id && self.frame(id).is_some() {
                self.set_frame(id);
            }
        }
        true
    }

    /// Whether the pane is actually on screen: the shell turns `insp-live`
    /// off on every page but Review, and `insp-hidden` can close it there.
    fn visible(&self) -> bool {
        self.app.upgrade().is_some_and(|app| {
            let shell = app.global::<Shell>();
            app.global::<crate::AppState>().get_page().as_str() == "review"
                && shell.get_insp_live()
                && !shell.get_insp_hidden()
        })
    }

    /// Apply one loaded payload. Album metadata (job row, kind) is always
    /// updated: an empty album can have an identical empty review, but the
    /// pane still moved and the next tick must not re-read forever. The
    /// expensive facts/rows rebuild runs only when the payload or metadata
    /// actually changed.
    fn apply_loaded(&self, job_id: i64, loaded: LoadedPayload) {
        if self.selected_job() != Some(job_id) {
            return;
        }
        let job = row_or_bare(loaded.row.as_ref(), job_id);
        let (reinstall, changed, job_id_changed) = {
            let mut state = self.state.borrow_mut();
            let job_id_changed = state.job.id != job_id;
            let kind_changed = loaded.kind != state.kind;
            let mut reinstall = job_id_changed || kind_changed;
            let mut changed = false;
            if job_id_changed || state.job != job {
                state.job = job;
                changed = true;
            }
            if kind_changed {
                state.kind = loaded.kind;
                changed = true;
            }
            if !loaded.same {
                state.stamp = loaded.stamp;
            }
            if !loaded.same && state.review != loaded.review {
                state.facts = loaded.facts;
                state.keepers = loaded.keepers;
                state.stacks = loaded.stacks;
                if !loaded
                    .review
                    .frames
                    .iter()
                    .any(|frame| frame.id == state.selected)
                {
                    state.selected = loaded
                        .review
                        .frames
                        .first()
                        .map(|frame| frame.id)
                        .unwrap_or(-1);
                    reinstall = true;
                }
                state.review = loaded.review;
                changed = true;
            }
            (reinstall, changed, job_id_changed)
        };
        if job_id_changed {
            self.images.borrow_mut().clear();
            self.asked.borrow_mut().clear();
            self.held.borrow_mut().clear();
            self.retries.clear();
        }
        self.payload_at.set(Instant::now());
        if !changed {
            return;
        }
        if reinstall {
            self.install_detections();
        }
        let started = Instant::now();
        self.rebuild();
        crate::ui_trace::span("inspector-rebuild", started, "review");
    }

    /// Fill the global from the frame on show. React recomputes the same
    /// words per render; the call order below follows `Inspector.tsx`.
    fn rebuild(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let ui = app.global::<InspectorState>();
        let state = self.state();
        let Some(frame) = state
            .review
            .frames
            .iter()
            .find(|frame| frame.id == state.selected)
            .cloned()
        else {
            let scanning = state.job.status == "scanning";
            ui.set_has_frame(false);
            ui.set_empty_text(
                if scanning {
                    t("Results appear here while the scan runs", None, None)
                } else {
                    t("Select a photo", None, None)
                }
                .into(),
            );
            return;
        };
        let facts = state.facts.get(&frame.id);
        let file = review::filename(&frame.path).to_string();
        let (stack_index, stack) = self.stack_at(frame.id).unwrap_or((
            0,
            Stack {
                key: String::new(),
                frames: Vec::new(),
                keepers: Vec::new(),
                lead: frame.clone(),
                total: 0,
            },
        ));
        let index = stack
            .frames
            .iter()
            .position(|other| other.id == frame.id)
            .map(|at| at as i64)
            .unwrap_or(-1);
        let position = position_line(
            index,
            stack.frames.len(),
            (stack_index + 1) as i64,
            state.stacks.len() as i64,
        );
        let shot = shot_lines(Some(&frame));
        let dets = facts.map(|facts| facts.dets.clone()).unwrap_or_default();
        let shown = filter_by_kind(&dets, state.kind);
        let excluded = frame_rejected(&frame, &dets);

        ui.set_has_frame(true);
        let title = car_title(facts, &file);
        // With no subject read the title is the file's name already: the
        // line under it then says only where the frame sits.
        let file_shown = title == file;
        ui.set_title(title.into());
        ui.set_title_tip(frame.path.clone().into());
        ui.set_detail(car_detail(facts).into());
        let colour = car_colour(facts);
        ui.set_colour(
            colour
                .as_ref()
                .map(|swatch| swatch.label.clone())
                .unwrap_or_default()
                .into(),
        );
        ui.set_colour_unknown(colour.as_ref().is_some_and(|swatch| swatch.unknown));
        ui.set_colour_parts(slint::ModelRc::new(VecModel::from(
            colour
                .map(|swatch| {
                    swatch
                        .parts
                        .iter()
                        .map(|rgb| slint::Color::from_rgb_u8(rgb[0], rgb[1], rgb[2]))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
        )));
        ui.set_file_line(
            if position.is_empty() {
                if file_shown {
                    String::new()
                } else {
                    file.clone()
                }
            } else if file_shown {
                position.clone()
            } else {
                format!("{file} · {position}")
            }
            .into(),
        );
        // The camera and lens on one line; the settings as their own chips.
        ui.set_shot_line(shot.camera.clone().into());
        let shot_facts: Vec<slint::SharedString> = shot
            .settings
            .split(" · ")
            .filter(|fact| !fact.is_empty())
            .map(Into::into)
            .collect();
        ui.set_shot_facts(kept(ui.get_shot_facts(), shot_facts));
        ui.set_taken_line(shot.taken.clone().into());
        ui.set_status(
            if frame.status != "done" {
                frame.status.clone()
            } else {
                String::new()
            }
            .into(),
        );
        ui.set_keeper_on(frame.picked != 0);
        ui.set_keeper_tip(t("Keeper (P)", None, None).into());
        ui.set_reject_on(excluded);
        ui.set_reject_text(
            if excluded {
                t("Undo reject", None, None)
            } else {
                t("Reject", None, None)
            }
            .into(),
        );
        ui.set_reject_tip(
            if excluded {
                t("Undo reject (X)", None, None)
            } else {
                t("Reject (X)", None, None)
            }
            .into(),
        );
        ui.set_stars(review::frame_stars(&frame) as i32);
        ui.set_star_source(star_source(Some(&frame)).into());
        ui.set_why(
            facts
                .and_then(|facts| facts.why.clone())
                .unwrap_or_default()
                .into(),
        );

        ui.set_subjects_count(shown.len() as i32);

        // Photo: framing chips.
        let framing_tip = t(
            "Composition: measured framing, balance, background and leading lines. Nothing is rejected for it.",
            None,
            None,
        );
        let framing: Vec<InspectorTag> = composition_labels(Some(&frame))
            .into_iter()
            .map(|label| InspectorTag {
                text: label.text.into(),
                tone: label.tone.into(),
                tip: framing_tip.clone().into(),
            })
            .collect();
        ui.set_show_framing(!framing.is_empty());
        ui.set_framing_tags(kept(ui.get_framing_tags(), framing));

        // Photo: moments, when the album judges them.
        let lanes = album_lanes(&state.job, &state.settings);
        let mut moment_tags: Vec<InspectorTag> = Vec::new();
        let mut none_found = false;
        let mut unjudged = false;
        let mut lift = String::new();
        let show_moments = lanes.moments_detect;
        if show_moments {
            let preset = ShootPreset::parse(&album_preset(&state.job, &state.settings));
            let vocabulary = moments_vocabulary(preset);
            let threshold =
                album_setting(Some(&state.job), "moments_threshold", Some(&state.settings))
                    .and_then(|value| value.as_f64());
            let seen = moments_of(frame.moments.as_deref(), vocabulary, threshold);
            let judged = !seen.backend.is_empty();
            none_found = judged && seen.sure.is_empty() && seen.maybe.is_empty() && !seen.peak;
            unjudged = !judged;
            for moment in &seen.sure {
                moment_tags.push(InspectorTag {
                    text: moment.label.clone().into(),
                    tone: "sure".into(),
                    tip: describe(moment).into(),
                });
            }
            for moment in &seen.maybe {
                moment_tags.push(InspectorTag {
                    text: t(
                        "Maybe: {moment}",
                        Some(&[("moment", t(&moment.label, None, None))]),
                        None,
                    )
                    .into(),
                    tone: "maybe".into(),
                    tip: t(
                        "{moment}. Not sure enough to change the order.",
                        Some(&[("moment", describe(moment))]),
                        None,
                    )
                    .into(),
                });
            }
            if seen.peak {
                moment_tags.push(InspectorTag {
                    text: t("Peak of burst", None, None).into(),
                    tone: "sure".into(),
                    tip: t("Conrod judged this the peak of its burst", None, None).into(),
                });
            }
            lift = lift_note(
                frame.moments.as_deref(),
                vocabulary,
                threshold,
                lanes.moments_rank,
            );
        }
        ui.set_show_moments(show_moments);
        ui.set_moments_none(none_found);
        ui.set_moments_unjudged(unjudged);
        ui.set_moment_tags(kept(ui.get_moment_tags(), moment_tags));
        ui.set_lift_note(lift.into());

        // Photo: classifier line, single-vehicle details, dealership shot angle, details, taste, path, error.
        let workflow = state.workflow();
        ui.set_classifier_line(classifier_line(facts).unwrap_or_default().into());
        if workflow.is_single_vehicle() {
            let info = state.review.dealer_car_info.clone().unwrap_or_default();
            ui.set_dealer_car_shown(true);
            ui.set_dealer_car_plate(info.plate.into());
            ui.set_dealer_car_plate_auto(info.plate_auto);
            ui.set_dealer_car_odometer(info.odometer_km.into());
            ui.set_dealer_car_make(info.make.into());
            ui.set_dealer_car_model(info.model.into());
            ui.set_dealer_car_year(info.year.into());
            ui.set_dealer_car_stock_no(info.stock_no.into());
        } else {
            ui.set_dealer_car_shown(false);
            ui.set_dealer_car_plate("".into());
            ui.set_dealer_car_plate_auto(false);
            ui.set_dealer_car_odometer("".into());
            ui.set_dealer_car_make("".into());
            ui.set_dealer_car_model("".into());
            ui.set_dealer_car_year("".into());
            ui.set_dealer_car_stock_no("".into());
        }
        let drive_side =
            album_setting(Some(&state.job), "dealer_drive_side", Some(&state.settings))
                .and_then(|v| {
                    v.as_str()
                        .map(conrod_core::settings::dealer_drive_side_word)
                })
                .unwrap_or(conrod_core::settings::DEALER_DRIVE_RHD);
        if let Some(tag) = conrod_core::dealer::DealerTag::from_json(frame.dealer_tag.as_deref()) {
            let tone =
                if tag.confirmed || tag.raw_band() == conrod_core::dealer::ConfidenceBand::High {
                    "good"
                } else if tag.raw_band() == conrod_core::dealer::ConfidenceBand::Medium {
                    "ok"
                } else {
                    "warn"
                };
            let chips: Vec<DealerTagChip> = tag
                .top3
                .iter()
                .map(|c| DealerTagChip {
                    tag: c.tag.clone().into(),
                    label: conrod_core::dealer::tag_label(&c.tag).into(),
                    prob: format!("{:.0}%", (c.prob * 100.0).round()).into(),
                    selected: c.tag == tag.tag,
                })
                .collect();
            ui.set_dealer_tag_shown(true);
            ui.set_dealer_tag_title(tag.display_title(drive_side).into());
            ui.set_dealer_tag_state(tag.state_label().into());
            ui.set_dealer_tag_tone(tone.into());
            ui.set_dealer_tag_prob(format!("{:.0}%", (tag.prob * 100.0).round()).into());
            ui.set_dealer_plate_visible(tag.flags.plate_visible);
            ui.set_dealer_top3(kept(ui.get_dealer_top3(), chips));
        } else {
            ui.set_dealer_tag_shown(false);
            ui.set_dealer_tag_title("".into());
            ui.set_dealer_tag_state("".into());
            ui.set_dealer_tag_prob("".into());
            ui.set_dealer_plate_visible(false);
            ui.set_dealer_top3(kept(ui.get_dealer_top3(), Vec::new()));
        }
        if let Some(checklist) = &state.review.dealer_checklist {
            ui.set_dealer_checklist_summary(
                format!(
                    "Checklist: {} / {} angles covered",
                    checklist.done, checklist.total
                )
                .into(),
            );
            let missing: Vec<&str> = checklist
                .items
                .iter()
                .filter(|item| !item.covered)
                .map(|item| item.label.as_str())
                .collect();
            let missing_line = if missing.is_empty() {
                "All checklist angles covered.".to_string()
            } else {
                let shown: Vec<&str> = missing.iter().copied().take(5).collect();
                let extra = missing.len().saturating_sub(shown.len());
                if extra > 0 {
                    format!("Missing: {} (+{extra} more)", shown.join(", "))
                } else {
                    format!("Missing: {}", shown.join(", "))
                }
            };
            ui.set_dealer_checklist_missing(missing_line.into());
        } else {
            ui.set_dealer_checklist_summary("".into());
            ui.set_dealer_checklist_missing("".into());
        }
        let rows: Vec<InspectorRow> = detail_rows(Some(&frame), &state.review.frames)
            .into_iter()
            .map(|row| InspectorRow {
                label: row.label.into(),
                value: row.value.into(),
                tip: row.tip.into(),
            })
            .collect();
        ui.set_detail_rows(kept(ui.get_detail_rows(), rows));
        let palette = album_palette(&state.job, &state.settings);
        let label_id = conrod_view::side_filters::rating_label_with_palette(
            &frame,
            state.keepers.contains(&frame.id),
            facts.is_some_and(|f| f.cull.is_some()),
            palette,
        );
        ui.set_label_id(label_id.unwrap_or_default().into());
        ui.set_label_name(
            label_id
                .map(|id| t(&conrod_view::side_filters::label_name(id), None, None))
                .unwrap_or_default()
                .into(),
        );
        ui.set_taste_line(
            frame
                .taste
                .filter(|taste| taste.is_finite())
                .map(|taste| {
                    t(
                        "Taste {score}",
                        Some(&[("score", format!("{taste:.2}"))]),
                        None,
                    )
                })
                .unwrap_or_default()
                .into(),
        );
        ui.set_path(frame.path.clone().into());
        ui.set_error(frame.error.clone().unwrap_or_default().into());

        // Subjects: tab visibility, Identify gate, people note and empty words.
        let show_subjects = workflow.runs_detect();
        ui.set_show_subjects_tab(show_subjects);
        if !show_subjects && ui.get_tab() == "subjects" {
            ui.set_tab("photo".into());
        }
        if show_subjects {
            ui.set_show_identify(state.kind != ReviewKind::Portrait);
            ui.set_people_note_shown(people_boxes_only(state.kind, &shown));
            let det_filter = app.global::<DetectionsState>().get_filter();
            ui.set_empty_message(
                if frame.status != "done" {
                    String::new()
                } else if state.kind.id() == "motorsport" || det_filter.as_str() == "vehicles" {
                    t(
                        "No {subjects} found in this photo",
                        Some(&[("subjects", VEHICLES.many.to_string())]),
                        None,
                    )
                } else {
                    t("No subjects found in this photo", None, None)
                }
                .into(),
            );
        } else {
            ui.set_show_identify(false);
            ui.set_people_note_shown(false);
            ui.set_empty_message("".into());
        }

        // Burst.
        let in_burst = stack.total > 1 && !stack.frames.is_empty();
        ui.set_burst_shown(in_burst);
        if in_burst {
            let count = stack.frames.len();
            let keepers = stack
                .frames
                .iter()
                .filter(|other| state.keepers.contains(&other.id))
                .count();
            let mut head = tn(
                "1 photo",
                "{n} photos",
                count as f64,
                Some(&[("n", count.to_string())]),
                None,
            );
            if count > 1 {
                let keepers_word = if keepers == 0 {
                    t("No keeper", None, None)
                } else {
                    tn(
                        "1 keeper",
                        "{n} keepers",
                        keepers as f64,
                        Some(&[("n", keepers.to_string())]),
                        None,
                    )
                };
                head.push_str(&format!(" · {keepers_word}"));
            }
            ui.set_burst_head(head.into());
            let best = stack
                .frames
                .iter()
                .map(|other| {
                    if frame_excluded(
                        other,
                        state
                            .facts
                            .get(&other.id)
                            .map(|facts| facts.dets.as_slice())
                            .unwrap_or(&[]),
                    ) {
                        0
                    } else {
                        review::frame_stars(other)
                    }
                })
                .max()
                .unwrap_or(0);
            ui.set_low_star(
                if count > 1 {
                    low_star_badge(Some(best)).unwrap_or_default()
                } else {
                    String::new()
                }
                .into(),
            );
            ui.set_burst_actions_shown(count > 1);
            let mut rows: Vec<InspectorBurstFrame> = Vec::new();
            let mut ids: Vec<i64> = Vec::new();
            for other in &stack.frames {
                ids.push(other.id);
                rows.push(InspectorBurstFrame {
                    id: other.id as i32,
                    file: review::filename(&other.path).to_string().into(),
                    stars: "★"
                        .repeat(review::frame_stars(other).max(0) as usize)
                        .into(),
                    keeper: state.keepers.contains(&other.id),
                    keeper_picked: other.picked != 0,
                    current: other.id == frame.id,
                    culled: frame_excluded(
                        other,
                        state
                            .facts
                            .get(&other.id)
                            .map(|facts| facts.dets.as_slice())
                            .unwrap_or(&[]),
                    ),
                    tip: other.path.clone().into(),
                    image: self
                        .images
                        .borrow()
                        .get(&other.id)
                        .cloned()
                        .unwrap_or_default(),
                });
            }
            *self.burst_ids.borrow_mut() = ids.clone();
            self.burst_model.set_vec(rows);
            if ui.get_tab() == "burst" {
                for id in ids {
                    self.request_thumb(id);
                }
            }
        } else {
            ui.set_burst_head("".into());
            ui.set_low_star("".into());
            ui.set_burst_actions_shown(false);
            *self.burst_ids.borrow_mut() = Vec::new();
            self.burst_model.set_vec(Vec::new());
        }
        ui.set_burst_frames(slint::ModelRc::new(self.burst_model.clone()));
    }

    // ── burst thumbnails ───────────────────────────────────────────────────

    fn thumb_path(&self, id: i64) -> Option<PathBuf> {
        self.frame(id)
            .and_then(|frame| frame.thumb_path)
            .map(PathBuf::from)
            .or_else(|| {
                self.engine
                    .as_ref()
                    .and_then(|engine| engine.thumb_path(id))
            })
    }

    fn request_thumb(&self, id: i64) {
        if self.images.borrow().contains_key(&id) || self.held.borrow().contains_key(&id) {
            return;
        }
        let Some(path) = self.thumb_path(id) else {
            return;
        };
        if !self.asked.borrow_mut().insert(id) {
            return;
        }
        self.held.borrow_mut().insert(id, Pending::new());
        self.thumbs.request(
            id,
            path,
            conrod_view::grid::render_size(THUMB_PX),
            MARGIN,
            0,
        );
    }

    fn drain(&self) {
        // The pane is installed on every run and its thumb timer beats on
        // Settings and Library too. Reading the whole album payload there
        // is a synchronous engine/DB read on the window's thread, and it
        // can stall the window every 4 s while the pane is not on screen
        // (L83). `review-entered` re-reads when the pane comes back.
        if self.visible() {
            // Follow the shell's open album at once: waiting for
            // PAYLOAD_REFRESH left the pane on the previous album's first
            // frame for up to 4 s. That switch is rare; the recurring read
            // runs on the command pool.
            if self.album_moved() && !self.payload_inflight.get() {
                self.refresh_payload_soon();
            }
            if self.payload_at.get().elapsed() >= PAYLOAD_REFRESH
                && !crate::poll::hold_poll(&self.poll_wait)
            {
                self.payload_at.set(Instant::now());
                self.refresh_payload_async();
            }
        }
        let left = self.force_ticks.get();
        if left > 0 {
            self.force_ticks.set(left - 1);
            if let Some(app) = self.app.upgrade() {
                let shell = app.global::<Shell>();
                shell.set_insp_live(true);
                shell.set_insp_hidden(false);
            }
        }
        while let Ok(event) = self.events.try_recv() {
            self.deliver(event);
        }
        let now = Instant::now();
        for id in self.retries.take_due(now) {
            self.held.borrow_mut().remove(&id);
            self.asked.borrow_mut().remove(&id);
            self.request_thumb(id);
        }
    }

    fn deliver(&self, event: ThumbEvent) {
        match event {
            ThumbEvent::Ready {
                id,
                picture,
                pending,
                ..
            } => {
                drop(pending);
                self.held.borrow_mut().remove(&id);
                self.retries.succeeded(id);
                if let Some(at) = self
                    .burst_ids
                    .borrow()
                    .iter()
                    .position(|frame| *frame == id)
                {
                    if let Some(mut row) = self.burst_model.row_data(at) {
                        row.image = picture.to_image();
                        self.burst_model.set_row_data(at, row);
                    }
                }
                let mut images = self.images.borrow_mut();
                images.insert(id, picture.to_image());
                if images.len() > MAX_IMAGES {
                    let keep: HashSet<i64> = self.burst_ids.borrow().iter().copied().collect();
                    let excess = images.len() - MAX_IMAGES;
                    let drop_ids: Vec<i64> = images
                        .keys()
                        .copied()
                        .filter(|k| *k != id && !keep.contains(k))
                        .take(excess)
                        .collect();
                    for k in drop_ids {
                        images.remove(&k);
                        self.asked.borrow_mut().remove(&k);
                    }
                }
            }
            ThumbEvent::Failed { id, pending, .. } => {
                if self.retries.fail(id, TRIES, RETRY) {
                    // Keep the ticket while waiting: a snapshot must not
                    // fire before the picture has had its tries.
                    self.held.borrow_mut().insert(id, pending);
                    return;
                }
                drop(pending);
                self.held.borrow_mut().remove(&id);
            }
        }
    }
}

fn wire(ctl: &Rc<InspectorCtl>) {
    let Some(app) = ctl.app.upgrade() else {
        return;
    };
    let ui = app.global::<InspectorState>();
    ui.set_burst_frames(slint::ModelRc::new(ctl.burst_model.clone()));
    {
        // `Shell.review-entered` has one owner at a time: in the shell the
        // Review body's handler is installed after this one and replaces
        // it, so the drain's album-move check and throttled re-read are the
        // live path and this handler covers installs that own the callback
        // (tests, a host without the Review body).
        let ctl = ctl.clone();
        app.global::<Shell>()
            .on_review_entered(move || ctl.refresh_payload());
    }
    {
        let ctl = ctl.clone();
        let weak = ctl.app.clone();
        ui.on_tab_picked(move |word| {
            if let Some(app) = weak.upgrade() {
                if word == "subjects" && !ctl.state().workflow().runs_detect() {
                    app.global::<InspectorState>().set_tab("photo".into());
                    ctl.rebuild();
                    return;
                }
                app.global::<InspectorState>().set_tab(word.clone());
                if word == "subjects" {
                    ctl.install_detections();
                }
                ctl.rebuild();
            }
        });
    }
    {
        let ctl = ctl.clone();
        ui.on_keeper_clicked(move || ctl.keeper());
    }
    {
        let ctl = ctl.clone();
        ui.on_reject_clicked(move || ctl.reject());
    }
    {
        let ctl = ctl.clone();
        ui.on_stars_picked(move |stars| {
            if !ctl.press(&format!("star:{stars}")) {
                let id = ctl.state().selected;
                ctl.decide(id, &json!({ "stars": stars }));
            }
        });
    }
    {
        let ctl = ctl.clone();
        ui.on_clear_clicked(move || {
            if !ctl.press("clear") {
                let id = ctl.state().selected;
                ctl.decide(id, &json!({ "stars": Value::Null, "rejected": false }));
            }
        });
    }
    {
        let ctl = ctl.clone();
        ui.on_identify_clicked(move || ctl.identify());
    }
    {
        let ctl = ctl.clone();
        ui.on_open_in_greycard(move || ctl.open_in_greycard());
    }
    {
        let ctl = ctl.clone();
        ui.on_apply_preset(move || ctl.apply_preset());
    }
    {
        let ctl = ctl.clone();
        ui.on_burst_keep_clicked(move || ctl.burst_keep());
    }
    {
        let ctl = ctl.clone();
        ui.on_burst_cull_clicked(move || ctl.burst_cull());
    }
    {
        let ctl = ctl.clone();
        ui.on_burst_frame_picked(move |id| {
            let id = i64::from(id);
            ctl.set_frame(id);
            // A press in the burst box is a selection in Review too: the
            // grid, the strip and the pane share one cursor, and only this
            // callback used to move the pane (`L82`). Hand it over through
            // Review's existing selection contract, which ignores a frame
            // that album does not show.
            if let Some(app) = ctl.app.upgrade() {
                crate::screens::review::viewer_selected(&app, id);
            }
        });
    }
    {
        let ctl = ctl.clone();
        ui.on_dealer_tag_picked(move |tag| ctl.pick_dealer_tag(&tag));
    }
    {
        let ctl = ctl.clone();
        ui.on_dealer_car_field_saved(move |field, value| {
            ctl.save_dealer_car_field(&field, &value);
        });
    }
    let weak = Rc::downgrade(ctl);
    ctl.timer.start(slint::TimerMode::Repeated, TICK, move || {
        if let Some(ctl) = weak.upgrade() {
            let on_page = ctl
                .app
                .upgrade()
                .is_some_and(|app| app.global::<crate::AppState>().get_page() == "review");
            if on_page {
                ctl.drain();
            }
        }
    });
}

/// Take `frame`'s marks onto `own`, and say whether they were others.
fn take_marks(own: &mut Frame, frame: &Frame) -> bool {
    let same = own.manual_stars == frame.manual_stars
        && own.picked == frame.picked
        && own.rejected == frame.rejected;
    own.manual_stars = frame.manual_stars;
    own.picked = frame.picked;
    own.rejected = frame.rejected;
    !same
}

/// The library's settings were saved, which an album falls back on.
pub(super) fn settings_saved(settings: &Value) {
    if let Some(ctl) = LIVE.with(|live| live.borrow().as_ref().and_then(|weak| weak.upgrade())) {
        ctl.state.borrow_mut().settings = settings.clone();
    }
}

/// Bring the pane on screen with one subject of the photo open in it.
pub(super) fn show_subject(app: &App, id: i64) {
    let shell = app.global::<Shell>();
    let away = if shell.get_floating() {
        !shell.get_insp_out()
    } else {
        shell.get_insp_hidden()
    };
    if away {
        shell.invoke_toggle_panel("insp".into());
    }
    app.global::<InspectorState>()
        .invoke_tab_picked("subjects".into());
    let subjects = app.global::<DetectionsState>();
    subjects.invoke_filter_changed("all".into());
    // A press on the card that is open would close it.
    if i64::from(subjects.get_selected()) != id {
        subjects.invoke_select(id as i32);
    }
}

/// Review changed marks (a key, a pill, an undo) on these frames, each with its
/// subjects: put them on the pane's own copies at once, so its stars, its
/// buttons and its words agree with the cards instead of waiting for the next
/// read of the album.
pub fn follow_marks<'a>(marked: impl IntoIterator<Item = (&'a Frame, &'a [Detection])>) {
    let Some(ctl) = LIVE.with(|live| live.borrow().as_ref().and_then(|weak| weak.upgrade())) else {
        return;
    };
    let mut changed: HashMap<i64, &Frame> = HashMap::new();
    {
        let mut state = ctl.state.borrow_mut();
        let State {
            review: album,
            facts,
            keepers,
            stacks: groups,
            ..
        } = &mut *state;
        let mut subjects: HashMap<i64, &Detection> = HashMap::new();
        for (frame, dets) in marked {
            let own = album.frames.iter_mut().find(|own| own.id == frame.id);
            if own.is_some_and(|own| take_marks(own, frame)) {
                changed.insert(frame.id, frame);
                subjects.extend(dets.iter().map(|det| (det.id, det)));
            }
        }
        if changed.is_empty() {
            return;
        }
        let mut own_dets: HashMap<i64, Vec<Detection>> =
            changed.keys().map(|&id| (id, Vec::new())).collect();
        for own in &mut album.detections {
            if let Some(det) = subjects.get(&own.id) {
                own.rejected = det.rejected;
                own.stars = det.stars;
                own.cull_reason = det.cull_reason.clone();
            }
            if let Some(dets) = own_dets.get_mut(&own.image_id) {
                dets.push(own.clone());
            }
        }
        let mut sizes: HashMap<i64, usize> = HashMap::new();
        for key in album.frames.iter().filter_map(|frame| frame.burst_key) {
            *sizes.entry(key).or_default() += 1;
        }
        for (id, dets) in own_dets {
            let frame = changed[&id];
            let size = frame
                .burst_key
                .and_then(|key| sizes.get(&key))
                .copied()
                .unwrap_or(1);
            facts.insert(id, review::facts_for_frame(frame, &dets, size));
        }
        *keepers = stacks::keeper_ids(&album.frames, facts);
        for group in groups {
            for own in group.frames.iter_mut().chain([&mut group.lead]) {
                if let Some(frame) = changed.get(&own.id) {
                    take_marks(own, frame);
                }
            }
        }
    }
    // A read that started before these marks would put the old ones back.
    ctl.edit_seq.set(ctl.edit_seq.get().wrapping_add(1));
    let shown = ctl.state().selected;
    let burst = ctl
        .stack_at(shown)
        .map(|(_, stack)| stack.frames)
        .unwrap_or_default();
    if changed.contains_key(&shown) || burst.iter().any(|frame| changed.contains_key(&frame.id)) {
        ctl.rebuild();
    }
}

/// Install the inspector over the album the shell opens (the Review page's
/// right pane). `state` is the command line's `--state`: `subjects` or
/// `burst` opens that tab. `force_visible` shows the pane for the demo and
/// snapshot runs (`--mock`, or any `--state`), where the compact-window
/// default would hide it. `adopt` is adoption's shared `bootstrap` and
/// album payload; without it (a direct install) the pane reads its own.
pub fn install(
    app: &App,
    engine: Option<Arc<dyn EngineApi>>,
    state: Option<&str>,
    force_visible: bool,
    adopt: Option<&Adoption>,
) {
    let Some(engine) = engine else {
        return;
    };
    // Only a snapshot with the album list can stand in for `jobs`; a
    // hand-made one without it takes the pane's own read.
    let adopt = adopt.filter(|adopt| adopt.jobs().is_some());
    let jobs: Vec<Value> = match adopt {
        Some(adopt) => adopt.jobs().unwrap_or_default().to_vec(),
        None => Api::new(engine.clone())
            .jobs()
            .ok()
            .and_then(|jobs| jobs.as_array().cloned())
            .unwrap_or_default(),
    };
    // The shell's open album when it names one (the toolbar installs before
    // this and names the first job), else the first. A named album the list
    // no longer holds starts empty and follows the next album switch.
    let open = app.global::<Shell>().get_job();
    let wanted = (open >= 0).then(|| i64::from(open));
    let job =
        adoption::job_row(&jobs, wanted).and_then(|job| serde_json::from_value::<Job>(job).ok());
    let album = job.as_ref().map_or(-1, |job| job.id);
    let settings = match adopt {
        Some(adopt) => adopt.settings(),
        None => Api::new(engine.clone())
            .bootstrap()
            .ok()
            .and_then(|value| value.get("settings").cloned())
            .unwrap_or(Value::Null),
    };
    // The shared payload and its derived facts/keepers; a differing shell
    // job is read and derived here, once.
    let (review, facts, keepers) = match adopt {
        _ if album < 0 => (Review::default(), HashMap::new(), HashSet::new()),
        Some(adopt) => adopt.parts_for(album, &engine),
        None => {
            let review = engine.review(album).unwrap_or_default();
            let facts = review::build_facts(&review);
            let keepers = stacks::keeper_ids(&review.frames, &facts);
            (review, facts, keepers)
        }
    };
    let ctl = install_over_parts(
        app,
        job.unwrap_or_default(),
        settings,
        review,
        Some((facts, keepers)),
        Some(engine),
        state,
        force_visible,
    );
    if force_visible {
        let shell = app.global::<Shell>();
        shell.set_insp_live(true);
        shell.set_insp_hidden(false);
    }
    drop(ctl);
}

/// Install over a review already in hand (the tests, and a host that owns
/// the payload), wired to the window; the controller is returned so the
/// caller can hold it and read its state.
#[cfg(test)]
pub fn install_over(
    app: &App,
    job: Value,
    settings: Value,
    review: Review,
    engine: Option<Arc<dyn EngineApi>>,
    state: Option<&str>,
    force_visible: bool,
) -> Rc<InspectorCtl> {
    install_over_parts(
        app,
        serde_json::from_value(job).unwrap_or_default(),
        settings,
        review,
        None,
        engine,
        state,
        force_visible,
    )
}

/// Install over a review whose facts and keepers were already derived off
/// the window thread (adoption's shared snapshot).
fn install_over_parts(
    app: &App,
    job: Job,
    settings: Value,
    review: Review,
    precomputed: Option<(HashMap<i64, ReviewFrameFacts>, HashSet<i64>)>,
    engine: Option<Arc<dyn EngineApi>>,
    state: Option<&str>,
    force_visible: bool,
) -> Rc<InspectorCtl> {
    let ctl = InspectorCtl::new(
        app,
        job,
        settings,
        review,
        precomputed,
        engine,
        state,
        force_visible,
    );
    wire(&ctl);
    ctl.rebuild();
    LIVE.with(|live| *live.borrow_mut() = Some(Rc::downgrade(&ctl)));
    ctl
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;
    use conrod_view::types::Detection;
    use slint::Model;

    fn done_row(id: i64) -> Job {
        Job {
            id,
            status: "done".into(),
            ..Job::default()
        }
    }

    fn det(id: i64, image: i64, cls: &str, number: Option<&str>) -> Detection {
        Detection {
            id,
            image_id: image,
            cls: Some(cls.into()),
            number: number.map(str::to_string),
            plate: Some(format!("TSM{id}")),
            attributes: Some(
                json!({
                    "make": "Ford", "model": "Mustang GT", "colour": "red",
                    "team": "Trackside Motorsport", "race_number": number.unwrap_or("17"),
                })
                .to_string(),
            ),
            ..Detection::default()
        }
    }

    fn frame(id: i64, burst: i64, picked: i64) -> Frame {
        Frame {
            id,
            path: format!("/photos/IMG_{}.CR3", 4200 + id - 1),
            status: "done".into(),
            width: Some(6000),
            height: Some(4000),
            rating: Some(0.5),
            picked,
            burst_key: Some(burst),
            ..Frame::default()
        }
    }

    /// One burst of five (frame 1 on show, keeper-less) plus a stranger.
    fn review() -> Review {
        Review {
            frames: (1..=5)
                .map(|id| frame(id, 0, 0))
                .chain([frame(9, 3, 0)])
                .collect(),
            detections: vec![
                det(501, 1, "car", Some("17")),
                det(502, 1, "horse", None),
                det(503, 9, "car", Some("23")),
            ],
            taste_head: false,
            newest_after_id: 0,
            dealer_checklist: None,
            dealer_car_info: None,
            workflow: None,
        }
    }

    fn job() -> Value {
        json!({ "id": 1, "label": "Challenge Bathurst", "status": "done", "scan_profile": "motorsport" })
    }

    fn settings() -> Value {
        json!({ "scan_profile": "motorsport" })
    }

    fn install(review: Review) -> (App, Rc<InspectorCtl>) {
        let app = testing::window();
        // The pane on show, as the Review page leaves it.
        let shell = app.global::<Shell>();
        shell.set_insp_live(true);
        shell.set_insp_hidden(false);
        let ctl = install_over(&app, job(), settings(), review, None, None, false);
        (app, ctl)
    }

    #[test]
    fn a_measured_frame_gives_the_photo_tab_its_composition_chips() {
        let mut measured = review();
        let frame = &mut measured.frames[0];
        frame.comp_placement = Some(0.82);
        frame.comp_mode = Some("thirds".into());
        frame.comp_balance_x = Some(0.05);
        frame.comp_balance_y = Some(-0.02);
        frame.comp_clutter = Some(0.2);
        frame.comp_symmetry = Some(0.8);
        frame.comp_lines = Some(2);
        frame.comp_subject_share = Some(0.31);

        let (app, _ctl) = install(measured);
        let ui = app.global::<InspectorState>();
        assert!(ui.get_show_framing(), "the framing row is on the Photo tab");
        let tags = ui.get_framing_tags();
        let texts: Vec<String> = (0..tags.row_count())
            .filter_map(|i| tags.row_data(i))
            .map(|tag| tag.text.to_string())
            .collect();
        assert_eq!(
            texts,
            [
                "Thirds",
                "Balanced",
                "Clean background",
                "Symmetric",
                "2 leading lines"
            ]
        );
    }

    /// A frame measured while its album is already open in Review gets its
    /// chips without a reopen: the engine's quiet pass lands the values, the
    /// library version moves, the poll reads a new payload, and the pane
    /// redraws from it. Driven against a real (temporary) engine library.
    #[test]
    fn a_frame_measured_while_the_album_is_open_gets_its_chips() {
        use conrod_engine::desktop::Desktop;
        use std::sync::atomic::AtomicU64;

        static N: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "conrod-comp-ui-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let desktop = Desktop::open(root.clone()).unwrap();
        let (job, image) = {
            let conn = conrod_store::connect(Some(&root.join("conrod.db"))).unwrap();
            let job = conrod_store::create_job(
                &conn,
                &root,
                Some("Comp UI"),
                &json!(conrod_core::settings::Settings::default()),
            )
            .unwrap();
            conrod_store::add_images(&conn, job, &[root.join("a.jpg")]).unwrap();
            let image: i64 = conn
                .query_row("SELECT id FROM images WHERE job_id=?", [job], |r| r.get(0))
                .unwrap();
            let thumb = root.join(format!("cache/native/thumb-{image}.jpg"));
            conn.execute(
                "UPDATE images SET status='done',width=6000,height=4000,thumb_path=? WHERE id=?",
                rusqlite::params![thumb.to_string_lossy(), image],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO detections(image_id,x1,y1,x2,y2,cls,conf,sharpness,rating,region_type) \
                 VALUES(?,?,?,?,?,?,?,?,?,?)",
                rusqlite::params![image, 1000.0, 1000.0, 3000.0, 2000.0, "car", 0.9, 0.9, 0.9, "vehicle"],
            )
            .unwrap();
            (job, image)
        };
        // The thumbnail the quiet pass decodes: a bright block on a grey road.
        let canonical = root.join(format!("cache/native/thumb-{image}.jpg"));
        std::fs::create_dir_all(canonical.parent().unwrap()).unwrap();
        let (w, h) = (64u32, 64u32);
        let mut data = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                let subject = (10..54).contains(&x) && (18..46).contains(&y);
                data.extend(if subject {
                    [220u8, 210, 60]
                } else {
                    [70, 85, 95]
                });
            }
        }
        image::RgbImage::from_raw(w, h, data)
            .unwrap()
            .save(&canonical)
            .unwrap();

        let real = crate::bridge::real::Real::new(desktop.clone());
        let engine: Arc<dyn EngineApi> = real.clone();
        // Opening the album: the first poll read is the unmeasured payload,
        // and it is what starts the engine's quiet pass.
        let seen = crate::poll::Seen::default();
        let (stamp, review) = match seen.read(&*real, job, None) {
            Some(crate::poll::Found::New { stamp, review }) => (stamp, *review),
            _ => panic!("the opening read found no payload"),
        };
        assert!(review.frames[0].comp_at.is_none(), "not measured yet");

        let app = testing::window();
        let shell = app.global::<Shell>();
        shell.set_insp_live(true);
        shell.set_insp_hidden(false);
        let ctl = install_over(
            &app,
            json!({"id": job, "label": "Comp UI", "status": "done", "scan_profile": "motorsport"}),
            json!({"scan_profile": "motorsport"}),
            review,
            Some(engine),
            None,
            false,
        );
        let ui = app.global::<InspectorState>();
        assert!(!ui.get_show_framing(), "no chips before the measurement");

        // The poll the window runs every few seconds: once the quiet pass
        // writes, the version moves and a new payload arrives; applying its
        // refresh puts the chips on the Photo tab.
        let mut applied = false;
        for _ in 0..600 {
            if let Some(crate::poll::Found::New { review, .. }) =
                seen.read(&*real, job, Some(stamp))
            {
                if review.frames[0].comp_at.is_some() {
                    ctl.refresh_payload_soon();
                    applied = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(applied, "the measured payload arrived without reopening");

        assert!(ui.get_show_framing(), "the chips appear while open");
        let expected: Vec<String> = composition_labels(ctl.frame(image).as_ref())
            .into_iter()
            .map(|label| label.text)
            .collect();
        assert!(!expected.is_empty(), "the measurement earned labels");
        let tags = ui.get_framing_tags();
        let texts: Vec<String> = (0..tags.row_count())
            .filter_map(|i| tags.row_data(i))
            .map(|tag| tag.text.to_string())
            .collect();
        assert_eq!(texts, expected);

        drop(ctl);
        drop(app);
        drop(real);
        drop(desktop);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_head_names_the_car_and_says_where_the_frame_sits() {
        let (app, _ctl) = install(review());
        let ui = app.global::<InspectorState>();
        assert!(ui.get_has_frame());
        assert_eq!(ui.get_title().as_str(), "#17 Ford Mustang GT");
        assert_eq!(ui.get_detail().as_str(), "Trackside Motorsport · TSM501");
        assert_eq!(ui.get_colour().as_str(), "Red");
        assert_eq!(ui.get_colour_parts().row_count(), 1);
        assert!(!ui.get_colour_unknown());
        assert!(ui
            .get_file_line()
            .as_str()
            .contains("IMG_4200.CR3 · Burst 1 of 2, frame 1 of 5"));
        assert_eq!(ui.get_star_source().as_str(), "Measured");
        // Frame 1 is soft (rating .5) with a motion-blur-free read, but the
        // fixture's car is trimmed: the picker must still agree with the view.
        let rows = ui.get_detail_rows();
        assert_eq!(rows.row_count(), 3);
        assert_eq!(rows.row_data(0).unwrap().label.as_str(), "Size");
        assert_eq!(rows.row_data(0).unwrap().value.as_str(), "6000 × 4000");
        assert_eq!(rows.row_data(1).unwrap().value.as_str(), "0.500");
        assert_eq!(rows.row_data(2).unwrap().value.as_str(), "5 photos");
        assert_eq!(ui.get_classifier_line().as_str(), "");
    }

    #[test]
    fn dealer_tag_chips_and_checklist_render_and_confirm() {
        testing::backend();
        let app = testing::window();
        let tag = json!({
            "tag": "ext_front34",
            "prob": 0.68,
            "side": "R",
            "side_prob": 0.92,
            "flags": {"plate_visible": true, "reflection": false, "people": false},
            "top3": [
                {"tag": "ext_front34", "prob": 0.68},
                {"tag": "ext_front", "prob": 0.22},
                {"tag": "ext_side", "prob": 0.06}
            ],
            "confirmed": false
        });
        let frame = Frame {
            id: 7,
            path: "/shoot/01.jpg".into(),
            status: "done".into(),
            dealer_tag: Some(tag.to_string()),
            ..Frame::default()
        };
        let parsed =
            conrod_core::dealer::DealerTag::from_json(frame.dealer_tag.as_deref()).unwrap();
        let review = Review {
            frames: vec![frame],
            detections: Vec::new(),
            taste_head: false,
            newest_after_id: 0,
            dealer_checklist: Some(conrod_core::dealer::checklist(
                std::iter::once(&parsed),
                "rhd",
            )),
            dealer_car_info: None,
            workflow: None,
        };
        let mut job = done_row(42);
        job.scan_profile = Some("auto-dealer".into());
        let ctl = install_over_parts(
            &app,
            job,
            json!({"dealer_drive_side": "rhd"}),
            review,
            None,
            None,
            None,
            true,
        );
        let ui = app.global::<InspectorState>();
        assert!(ui.get_dealer_tag_shown());
        assert_eq!(ui.get_dealer_tag_title().as_str(), "Front 3/4 · Driver");
        assert_eq!(ui.get_dealer_tag_state().as_str(), "Suggested");
        assert!(ui.get_dealer_plate_visible());
        assert_eq!(ui.get_dealer_top3().row_count(), 3);
        assert!(ui
            .get_dealer_checklist_summary()
            .as_str()
            .starts_with("Checklist: 0 / "));

        // Confirm via quick-pick chip updates state + checklist.
        ui.invoke_dealer_tag_picked("ext_front34".into());
        assert_eq!(ui.get_dealer_tag_state().as_str(), "Confirmed");
        assert!(ui
            .get_dealer_checklist_summary()
            .as_str()
            .starts_with("Checklist: 1 / "));
        drop(ctl);
    }

    #[test]
    fn the_subjects_tab_hosts_the_detections_panel_kind_filtered() {
        let (app, ctl) = install(review());
        // Frame 1 carries a car and a horse; a motorsport album with people on
        // keeps every subject.
        let ui = app.global::<InspectorState>();
        assert_eq!(ui.get_subjects_count(), 2);
        assert_eq!(
            ui.get_empty_message().as_str(),
            "No subjects found in this photo"
        );
        let dets = app.global::<DetectionsState>();
        assert_eq!(dets.get_total(), 2);
        assert_eq!(dets.get_rows().row_count(), 2);
        assert_eq!(ctl.state().kind, ReviewKind::MotorsportPeople);
    }

    /// A key pressed on the grid rates the frame in Review's own model: the
    /// pane's copy follows it at once, so its stars agree with the grid chip
    /// and the toolbar instead of showing the old rating for up to 4 s.
    #[test]
    fn a_rating_made_in_review_shows_in_the_pane_at_once() {
        let (app, ctl) = install(review());
        let ui = app.global::<InspectorState>();
        let before = ui.get_stars();
        let mut rated = ctl.frame(1).unwrap();
        let dets = ctl.state().facts[&1].dets.clone();
        let follow = |frame: &Frame| follow_marks([(frame, dets.as_slice())]);
        rated.manual_stars = Some(if before == 3 { 2 } else { 3 });
        let edits = ctl.edit_seq.get();
        follow(&rated);
        assert_eq!(ui.get_stars(), rated.manual_stars.unwrap() as i32);
        assert_eq!(ui.get_star_source().as_str(), "By hand");
        assert_ne!(
            ctl.edit_seq.get(),
            edits,
            "an older read cannot put the old rating back"
        );
        // The same marks again change nothing.
        let edits = ctl.edit_seq.get();
        follow(&rated);
        assert_eq!(ctl.edit_seq.get(), edits);
    }

    /// A reject of another photo of the burst (B, an undo of it) is on its row of
    /// the Burst tab too, and the words of the one on show follow its subjects.
    #[test]
    fn marks_made_in_review_reach_the_burst_and_the_words() {
        let (app, ctl) = install(review());
        let ui = app.global::<InspectorState>();
        ui.set_tab("burst".into());
        let mut other = ctl.frame(2).unwrap();
        other.rejected = 1;
        follow_marks([(&other, &[][..])]);
        assert!(ui.get_burst_frames().row_data(1).unwrap().culled);
        assert!(!ui.get_reject_on(), "the photo on show is another one");

        let mut shown = ctl.frame(1).unwrap();
        let mut dets = ctl.state().facts[&1].dets.clone();
        shown.rejected = 1;
        for det in &mut dets {
            det.rejected = 1;
        }
        follow_marks([(&shown, dets.as_slice())]);
        assert!(ui.get_reject_on());
        assert_eq!(ui.get_why().as_str(), "You rejected this photo.");
    }

    #[test]
    fn keeper_stars_and_clear_move_the_frame_and_its_words() {
        let (app, ctl) = install(review());
        let ui = app.global::<InspectorState>();
        ui.invoke_keeper_clicked();
        assert!(ui.get_keeper_on());
        assert_eq!(ctl.frame(1).unwrap().picked, 1);
        ui.invoke_keeper_clicked();
        assert!(!ui.get_keeper_on());
        ui.invoke_stars_picked(4);
        assert_eq!(ui.get_stars(), 4);
        assert_eq!(ui.get_star_source().as_str(), "By hand");
        ui.invoke_clear_clicked();
        assert_eq!(ctl.frame(1).unwrap().manual_stars, None);
        assert_eq!(ui.get_star_source().as_str(), "Measured");
    }

    #[test]
    fn reject_toggles_and_the_burst_box_lists_the_stack() {
        let (app, ctl) = install(review());
        let ui = app.global::<InspectorState>();
        ui.invoke_reject_clicked();
        assert_eq!(ctl.frame(1).unwrap().rejected, 1);
        assert!(ui.get_reject_on());
        assert_eq!(ui.get_reject_text().as_str(), "Undo reject");
        ui.invoke_reject_clicked();
        assert_eq!(ctl.frame(1).unwrap().rejected, 0);

        assert!(ui.get_burst_shown());
        assert_eq!(ui.get_burst_head().as_str(), "5 photos · No keeper");
        assert!(ui.get_burst_actions_shown());
        let rows = ui.get_burst_frames();
        assert_eq!(rows.row_count(), 5);
        let first = rows.row_data(0).unwrap();
        assert!(first.current);
        assert_eq!(first.file.as_str(), "IMG_4200.CR3");

        ui.invoke_burst_keep_clicked();
        assert_eq!(ctl.frame(1).unwrap().picked, 1);
        assert_eq!(ctl.frame(2).unwrap().rejected, 1);
        assert_eq!(ui.get_burst_head().as_str(), "5 photos · 1 keeper");

        ui.invoke_burst_frame_picked(3);
        assert_eq!(ctl.state().selected, 3);
        assert!(ui.get_burst_frames().row_data(2).unwrap().current);
    }

    /// An engine that takes marks into its payload unless the frame is in
    /// `fail`, where it refuses them ("engine busy"); the reply on the
    /// event loop does not reach a test window, so a test hands the
    /// refusal to `marks_failed` itself, as Review's bulk test hands its
    /// writer reply to `batch_done`.
    struct FailingMarks {
        review: std::sync::Mutex<Review>,
        fail: Vec<i64>,
        calls: std::sync::Mutex<Vec<(String, Value)>>,
    }

    impl FailingMarks {
        fn new(review: Review, fail: Vec<i64>) -> Arc<FailingMarks> {
            Arc::new(FailingMarks {
                review: std::sync::Mutex::new(review),
                fail,
                calls: std::sync::Mutex::new(Vec::new()),
            })
        }

        fn mark_ids(&self) -> Vec<i64> {
            self.calls
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .filter(|(action, _)| action == "mark")
                .map(|(_, args)| args["imageId"].as_i64().unwrap_or(0))
                .collect()
        }

        fn frame(&self, id: i64) -> Frame {
            self.review
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .frames
                .iter()
                .find(|frame| frame.id == id)
                .cloned()
                .unwrap_or_default()
        }
    }

    impl EngineApi for FailingMarks {
        fn call(&self, action: &str, args: Value) -> anyhow::Result<Value> {
            self.calls
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((action.to_string(), args.clone()));
            if action == "jobs" {
                return Ok(
                    json!([{ "id": 1, "label": "Live album", "status": "done", "scan_profile": "motorsport" }]),
                );
            }
            if action == "mark" {
                let id = args["imageId"].as_i64().unwrap_or(0);
                if self.fail.contains(&id) {
                    return Err(anyhow::anyhow!("engine busy"));
                }
                let mut review = self.review.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(frame) = review.frames.iter_mut().find(|frame| frame.id == id) {
                    if let Some(stars) = args.get("stars").and_then(Value::as_i64) {
                        frame.manual_stars = Some(stars);
                    }
                    if let Some(rejected) = args.get("rejected").and_then(Value::as_bool) {
                        frame.rejected = i64::from(rejected);
                        if rejected {
                            frame.picked = 0;
                        }
                    }
                    if let Some(picked) = args.get("picked").and_then(Value::as_bool) {
                        frame.picked = i64::from(picked);
                        if picked {
                            frame.rejected = 0;
                        }
                    }
                }
            }
            Ok(json!({}))
        }
        fn thumb_path(&self, _image: i64) -> Option<PathBuf> {
            None
        }
        fn preview_path(&self, _image: i64) -> Option<PathBuf> {
            None
        }
        fn crop_path(&self, _detection: i64) -> Option<PathBuf> {
            None
        }
        fn cover_path(&self, _job: i64, _full: bool) -> Option<PathBuf> {
            None
        }
        fn review(&self, _job: i64) -> anyhow::Result<Review> {
            Ok(self
                .review
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone())
        }
        fn snapshots(&self) -> crate::bridge::Snapshots {
            crate::bridge::Snapshots::default()
        }
    }

    fn wait_for_marks(engine: &FailingMarks, count: usize) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while engine.mark_ids().len() < count {
            assert!(
                Instant::now() < deadline,
                "the marks never reached the engine"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn toasts(app: &App) -> Vec<(String, bool)> {
        let notes = app.global::<Shell>().get_toasts();
        (0..notes.row_count())
            .filter_map(|at| notes.row_data(at))
            .map(|note| (note.text.to_string(), note.bad))
            .collect()
    }

    /// The fallback decide (no Review body): the optimistic keeper stands
    /// until the engine refuses it, then the frame's marks are put back
    /// and the refusal is said, not swallowed.
    #[test]
    fn a_refused_fallback_decide_puts_the_frame_back_and_says_so() {
        let engine = FailingMarks::new(review(), vec![1]);
        let app = testing::window();
        let shell = app.global::<Shell>();
        shell.set_insp_live(true);
        shell.set_insp_hidden(false);
        let ctl = install_over(
            &app,
            job(),
            settings(),
            review(),
            Some(engine.clone()),
            None,
            false,
        );
        let ui = app.global::<InspectorState>();
        let prior = vec![ctl.frame(1).unwrap()];
        ui.invoke_keeper_clicked();
        assert!(ui.get_keeper_on(), "optimistic at once");
        wait_for_marks(&engine, 1);
        ctl.marks_failed(&prior, &[1], "engine busy");
        assert_eq!(ctl.frame(1).unwrap().picked, 0, "the keeper is put back");
        assert!(!ui.get_keeper_on());
        assert!(
            toasts(&app)
                .iter()
                .any(|(text, bad)| *bad && text == "engine busy"),
            "the refusal is said: {:?}",
            toasts(&app)
        );
    }

    /// The fallback burst action: marks the engine took stand, the one it
    /// refused is put back on its own frame, and the burst words follow.
    #[test]
    fn a_partly_refused_fallback_burst_puts_back_only_the_refused_frame() {
        let engine = FailingMarks::new(review(), vec![3]);
        let app = testing::window();
        let shell = app.global::<Shell>();
        shell.set_insp_live(true);
        shell.set_insp_hidden(false);
        let ctl = install_over(
            &app,
            job(),
            settings(),
            review(),
            Some(engine.clone()),
            None,
            false,
        );
        let ui = app.global::<InspectorState>();
        let priors: Vec<Frame> = (1..=5).map(|id| ctl.frame(id).unwrap()).collect();
        ui.invoke_burst_keep_clicked();
        assert_eq!(ctl.frame(1).unwrap().picked, 1, "optimistic at once");
        assert_eq!(ctl.frame(3).unwrap().rejected, 1, "optimistic at once");
        wait_for_marks(&engine, 5);
        ctl.marks_failed(&priors, &[3], "engine busy");
        assert_eq!(ctl.frame(1).unwrap().picked, 1, "the kept frame stands");
        assert_eq!(ctl.frame(2).unwrap().rejected, 1, "a taken cull stands");
        assert_eq!(
            ctl.frame(3).unwrap().rejected,
            0,
            "the refused frame is put back"
        );
        assert_eq!(ctl.frame(5).unwrap().rejected, 1, "a taken cull stands");
        assert_eq!(ui.get_burst_head().as_str(), "5 photos · 1 keeper");
        assert!(!ui.get_burst_frames().row_data(2).unwrap().culled);
        assert!(
            toasts(&app)
                .iter()
                .any(|(text, bad)| *bad && text == "engine busy"),
            "the refusal is said: {:?}",
            toasts(&app)
        );
    }

    /// With Review live, the pane's burst buttons are Review's stack
    /// decision: one undo step through its writer. A refused mark is
    /// said and the album re-read, so neither the engine's copy nor the
    /// pane's frame on show keeps the optimistic mark; one undo then
    /// reverses the marks that landed, as one step.
    #[test]
    fn a_burst_through_review_is_one_undo_step_and_a_refusal_rereads() {
        let engine = FailingMarks::new(review(), vec![1]);
        let app = testing::window();
        app.global::<crate::AppState>().set_page("review".into());
        let shell = app.global::<Shell>();
        shell.set_insp_live(true);
        shell.set_insp_hidden(false);
        let _review = crate::screens::review::install_for_test(&app, engine.clone(), 1);
        let ctl = install_over(
            &app,
            job(),
            settings(),
            review(),
            Some(engine.clone()),
            None,
            false,
        );
        let ui = app.global::<InspectorState>();
        ui.invoke_burst_keep_clicked();

        assert_eq!(engine.frame(1).picked, 0, "the refused keep never landed");
        assert_eq!(engine.frame(2).rejected, 1, "the taken culls landed");
        assert_eq!(engine.frame(5).rejected, 1, "the taken culls landed");
        assert_eq!(
            ctl.frame(1).unwrap().picked,
            0,
            "the pane's frame on show follows the re-read"
        );
        assert!(
            !ui.get_burst_frames().row_data(0).unwrap().keeper_picked,
            "the burst row takes the refusal back"
        );
        assert!(
            toasts(&app)
                .iter()
                .any(|(text, bad)| *bad && text == "engine busy"),
            "the refusal is said: {:?}",
            toasts(&app)
        );

        app.global::<Shell>().invoke_hotkey("undo".into(), 0);
        assert_eq!(engine.frame(2).rejected, 0, "one undo reverses the burst");
        assert_eq!(engine.frame(5).rejected, 0, "one undo reverses the burst");
    }

    #[test]
    fn an_empty_album_shows_the_select_going_nowhere() {
        let (app, _ctl) = install(Review::default());
        let ui = app.global::<InspectorState>();
        assert!(!ui.get_has_frame());
        assert_eq!(ui.get_empty_text().as_str(), "Select a photo");
    }

    #[test]
    fn the_guess_joins_make_model_colour_and_number_or_says_nothing_recognised() {
        assert_eq!(
            format_guess(Ok(
                json!({ "make": "Ford", "model": "Falcon", "colour": "blue", "number": "7" })
            )),
            "Ford · Falcon · blue · #7"
        );
        assert_eq!(format_guess(Ok(Value::Null)), "Nothing recognised");
        assert_eq!(format_guess(Ok(json!({}))), "Nothing recognised");
        assert!(format_guess(Err(anyhow::anyhow!("boom"))).starts_with("Could not ask:"));
    }

    #[test]
    fn each_decide_and_tab_control_is_found_by_its_accessible_label() {
        let (app, _ctl) = install(review());
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 920.0));
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(0.0, 0.0),
            });
        for label in [
            "Keeper",
            "Reject",
            "Photo",
            "Subjects",
            "Burst",
            "Star rating",
        ] {
            let found =
                i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, label)
                    .count();
            assert!(found >= 1, "{label} must be findable");
        }
    }

    /// An engine that only answers the real first job's id (job 42): job 0
    /// reads empty, as the real engine does live.
    struct RealIdOnly {
        payload: std::sync::Mutex<Review>,
    }

    impl EngineApi for RealIdOnly {
        fn call(&self, action: &str, _args: Value) -> anyhow::Result<Value> {
            Ok(match action {
                "jobs" => json!([{
                    "id": 42, "label": "Live album", "status": "done",
                    "scan_profile": "motorsport"
                }]),
                "bootstrap" => json!({
                    "settings": { "scan_profile": "motorsport" }
                }),
                _ => json!({}),
            })
        }
        fn thumb_path(&self, _image: i64) -> Option<PathBuf> {
            None
        }
        fn preview_path(&self, _image: i64) -> Option<PathBuf> {
            None
        }
        fn crop_path(&self, _detection: i64) -> Option<PathBuf> {
            None
        }
        fn cover_path(&self, _job: i64, _full: bool) -> Option<PathBuf> {
            None
        }
        fn review(&self, job: i64) -> anyhow::Result<Review> {
            if job == 42 {
                Ok(self
                    .payload
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .clone())
            } else {
                Ok(Review::default())
            }
        }
        fn snapshots(&self) -> crate::bridge::Snapshots {
            crate::bridge::Snapshots::default()
        }
    }

    /// An engine with two albums: job 1 is the one install picks, job 42 the
    /// one the shell opens from the sidebar. Their frames share no ids.
    struct TwoAlbums {
        first: Review,
        second: Review,
        first_profile: std::sync::Mutex<String>,
        second_profile: String,
        reviews: std::sync::atomic::AtomicUsize,
        delay: std::sync::Mutex<Option<Duration>>,
    }

    impl EngineApi for TwoAlbums {
        fn call(&self, action: &str, _args: Value) -> anyhow::Result<Value> {
            Ok(match action {
                "jobs" => json!([
                    {
                        "id": 1, "label": "Bathurst", "status": "done",
                        "settings_json": json!({
                            "scan_profile": self.first_profile.lock().unwrap_or_else(|e| e.into_inner()).clone()
                        }).to_string()
                    },
                    {
                        "id": 42, "label": "Night race", "status": "done",
                        "settings_json": json!({
                            "scan_profile": self.second_profile.clone()
                        }).to_string()
                    },
                ]),
                "bootstrap" => json!({
                    "settings": { "scan_profile": "motorsport" }
                }),
                _ => json!({}),
            })
        }
        fn thumb_path(&self, _image: i64) -> Option<PathBuf> {
            None
        }
        fn preview_path(&self, _image: i64) -> Option<PathBuf> {
            None
        }
        fn crop_path(&self, _detection: i64) -> Option<PathBuf> {
            None
        }
        fn cover_path(&self, _job: i64, _full: bool) -> Option<PathBuf> {
            None
        }
        fn review(&self, job: i64) -> anyhow::Result<Review> {
            self.reviews
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if let Some(delay) = *self.delay.lock().unwrap_or_else(|e| e.into_inner()) {
                std::thread::sleep(delay);
            }
            Ok(match job {
                1 => self.first.clone(),
                42 => self.second.clone(),
                _ => Review::default(),
            })
        }
        fn snapshots(&self) -> crate::bridge::Snapshots {
            crate::bridge::Snapshots::default()
        }
    }

    /// The second album: two frames of its own, neither id in the first.
    fn second_album() -> Review {
        Review {
            frames: vec![frame(9, 3, 0), frame(10, 3, 0)],
            detections: vec![det(503, 9, "car", Some("23"))],
            taste_head: false,
            newest_after_id: 0,
            dealer_checklist: None,
            dealer_car_info: None,
            workflow: None,
        }
    }

    /// L83: the inspector timer runs on Settings/Library too. Its 4 s
    /// payload read is a synchronous whole-album engine read on the window
    /// thread; a hidden pane must not do that.
    #[test]
    fn a_hidden_inspector_does_not_poll_the_album() {
        let engine = Arc::new(TwoAlbums {
            first: review(),
            second: second_album(),
            first_profile: std::sync::Mutex::new("motorsport".to_string()),
            second_profile: "motorsport".to_string(),
            reviews: std::sync::atomic::AtomicUsize::new(0),
            delay: std::sync::Mutex::new(None),
        });
        let app = testing::window();
        let ctl = install_over(
            &app,
            job(),
            settings(),
            review(),
            Some(engine.clone()),
            None,
            false,
        );
        app.global::<crate::AppState>().set_page("review".into());
        app.global::<Shell>().set_insp_live(false);
        app.global::<Shell>().set_insp_hidden(false);
        ctl.payload_at.set(Instant::now() - Duration::from_secs(5));
        ctl.drain();
        assert_eq!(
            engine.reviews.load(std::sync::atomic::Ordering::Relaxed),
            0,
            "a hidden pane must not read the album"
        );

        app.global::<Shell>().set_insp_live(true);
        ctl.refresh_payload();
        assert_eq!(
            engine.reviews.load(std::sync::atomic::Ordering::Relaxed),
            1,
            "the visible pane still follows the engine on entry"
        );
    }

    /// Album switch where both albums are empty: the review payload is equal,
    /// so a review-only unchanged guard would leave `state.job` on album 1
    /// and `album_moved` true, re-reading synchronously every 16 ms.
    #[test]
    fn an_identical_empty_review_still_moves_the_album_once() {
        let engine = Arc::new(TwoAlbums {
            first: Review::default(),
            second: Review::default(),
            first_profile: std::sync::Mutex::new("motorsport".to_string()),
            second_profile: "portrait".to_string(),
            reviews: std::sync::atomic::AtomicUsize::new(0),
            delay: std::sync::Mutex::new(None),
        });
        let app = testing::window();
        app.global::<crate::AppState>().set_page("review".into());
        app.global::<Shell>().set_insp_live(true);
        app.global::<Shell>().set_insp_hidden(false);
        let ctl = install_over(
            &app,
            job(),
            settings(),
            Review::default(),
            Some(engine.clone()),
            None,
            false,
        );
        engine
            .reviews
            .store(0, std::sync::atomic::Ordering::Relaxed);

        app.global::<Shell>().set_job(42);
        ctl.drain();
        assert_eq!(
            Some(ctl.state().job.id),
            Some(42),
            "metadata moves even when the payload is identical"
        );
        assert_eq!(ctl.state().kind, ReviewKind::Portrait);

        let after_switch = engine.reviews.load(std::sync::atomic::Ordering::Relaxed);
        ctl.drain();
        assert_eq!(
            engine.reviews.load(std::sync::atomic::Ordering::Relaxed),
            after_switch,
            "the moved album is not re-read again on the next 16 ms tick"
        );
    }

    /// The real inspector periodic path uses its pool: a held review does not
    /// block the 16 ms tick. (No event loop here, so this proves dispatch.)
    #[test]
    fn a_periodic_inspector_review_returns_before_the_engine_releases() {
        let engine = Arc::new(TwoAlbums {
            first: review(),
            second: second_album(),
            first_profile: std::sync::Mutex::new("motorsport".to_string()),
            second_profile: "motorsport".to_string(),
            reviews: std::sync::atomic::AtomicUsize::new(0),
            delay: std::sync::Mutex::new(None),
        });
        let app = testing::window();
        app.global::<crate::AppState>().set_page("review".into());
        app.global::<Shell>().set_insp_live(true);
        app.global::<Shell>().set_insp_hidden(false);
        let ctl = install_over(
            &app,
            job(),
            settings(),
            review(),
            Some(engine.clone()),
            None,
            false,
        );
        *engine.delay.lock().unwrap_or_else(|e| e.into_inner()) = Some(Duration::from_millis(300));
        let at = Instant::now();
        ctl.refresh_payload_async();
        assert!(
            at.elapsed() < Duration::from_millis(150),
            "the 16 ms tick must not wait for the engine"
        );
        assert!(ctl.payload_inflight.get(), "one read is in flight");
        std::thread::sleep(Duration::from_millis(350));
    }

    /// The same album can update its profile while its review payload stays
    /// identical: the periodic read must still take the latest jobs row.
    #[test]
    fn a_same_album_profile_update_applies_with_an_identical_payload() {
        let engine = Arc::new(TwoAlbums {
            first: Review::default(),
            second: Review::default(),
            first_profile: std::sync::Mutex::new("motorsport".to_string()),
            second_profile: "motorsport".to_string(),
            reviews: std::sync::atomic::AtomicUsize::new(0),
            delay: std::sync::Mutex::new(None),
        });
        let app = testing::window();
        app.global::<crate::AppState>().set_page("review".into());
        app.global::<Shell>().set_insp_live(true);
        app.global::<Shell>().set_insp_hidden(false);
        let ctl = install_over(
            &app,
            job(),
            settings(),
            Review::default(),
            Some(engine.clone()),
            None,
            false,
        );
        assert_eq!(ctl.state().kind, ReviewKind::MotorsportPeople);
        *engine
            .first_profile
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = "portrait".to_string();
        ctl.refresh_payload();
        assert_eq!(
            ctl.state().kind,
            ReviewKind::Portrait,
            "metadata follows the latest jobs row even with an equal payload"
        );
    }

    #[test]
    fn an_entry_refresh_invalidates_an_older_periodic_payload() {
        let engine = Arc::new(TwoAlbums {
            first: Review::default(),
            second: Review::default(),
            first_profile: std::sync::Mutex::new("motorsport".to_string()),
            second_profile: "motorsport".to_string(),
            reviews: std::sync::atomic::AtomicUsize::new(0),
            delay: std::sync::Mutex::new(None),
        });
        let app = testing::window();
        app.global::<crate::AppState>().set_page("review".into());
        app.global::<Shell>().set_insp_live(true);
        app.global::<Shell>().set_insp_hidden(false);
        let ctl = install_over(
            &app,
            job(),
            settings(),
            Review::default(),
            Some(engine),
            None,
            false,
        );
        let old_token = ctl.payload_token.get();
        let edit_seq = ctl.edit_seq.get();
        ctl.payload_inflight.set(true);
        ctl.refresh_payload();
        assert_ne!(ctl.payload_token.get(), old_token);

        let stale = review();
        let facts = review::build_facts(&stale);
        let keepers = stacks::keeper_ids(&stale.frames, &facts);
        let all_stacks =
            stacks::build_stacks(&stale.frames, &facts, &keepers, &stale.frames, false);
        assert!(!ctl.apply_async_reply(
            ctl.instance,
            old_token,
            1,
            edit_seq,
            Some(LoadedPayload {
                row: Some(done_row(1)),
                review: stale,
                facts,
                keepers,
                stacks: all_stacks,
                kind: ReviewKind::MotorsportPeople,
                same: false,
                stamp: None,
            }),
        ));
        assert!(
            ctl.state().review.frames.is_empty(),
            "the fresh entry payload wins"
        );
        assert!(
            !ctl.payload_inflight.get(),
            "the old request still releases its marker"
        );
    }

    #[test]
    fn opening_another_album_moves_the_pane_off_the_first_jobs_payload() {
        let engine = Arc::new(TwoAlbums {
            first: review(),
            second: second_album(),
            first_profile: std::sync::Mutex::new("motorsport".to_string()),
            second_profile: "motorsport".to_string(),
            reviews: std::sync::atomic::AtomicUsize::new(0),
            delay: std::sync::Mutex::new(None),
        });
        let app = testing::window();
        app.global::<crate::AppState>().set_page("review".into());
        app.global::<Shell>().set_insp_live(true);
        app.global::<Shell>().set_insp_hidden(false);
        let ctl = install_over(&app, job(), settings(), review(), Some(engine), None, false);
        let ui = app.global::<InspectorState>();
        assert_eq!(ui.get_title().as_str(), "#17 Ford Mustang GT");

        // The sidebar/Library opens the other album: `Shell.job` moves, and
        // the very next thumb tick reads that album, not the install's job.
        ctl.sync_reads.set(false);
        app.global::<Shell>().set_job(42);
        ctl.drain();
        assert!(
            ctl.payload_inflight.get(),
            "the album move is read on the pool, not on the window's thread"
        );
        assert_eq!(
            Some(ctl.state().job.id),
            Some(1),
            "the old album stays up until the reply"
        );
        ctl.drain();
        assert_eq!(
            ctl.payload_token.get(),
            1,
            "one read for the move, not one per tick"
        );
        let moved = second_album();
        let facts = review::build_facts(&moved);
        let keepers = stacks::keeper_ids(&moved.frames, &facts);
        let all_stacks =
            stacks::build_stacks(&moved.frames, &facts, &keepers, &moved.frames, false);
        assert!(ctl.apply_async_reply(
            ctl.instance,
            ctl.payload_token.get(),
            42,
            ctl.edit_seq.get(),
            Some(LoadedPayload {
                row: Some(done_row(42)),
                review: moved,
                facts,
                keepers,
                stacks: all_stacks,
                kind: ReviewKind::MotorsportPeople,
                same: false,
                stamp: None,
            }),
        ));
        assert_eq!(
            Some(ctl.state().job.id),
            Some(42),
            "the pane follows the shell's album"
        );
        assert_eq!(ctl.state().selected, 9);
        assert_eq!(ui.get_title().as_str(), "#23 Ford Mustang GT");
        assert!(ui.get_file_line().as_str().contains("IMG_4208.CR3"));

        // A frame picked on the new album stays picked through the 4 s
        // re-read: a late payload for the old album must not overwrite it.
        ui.invoke_burst_frame_picked(10);
        assert_eq!(ctl.state().selected, 10);
        ctl.refresh_payload();
        assert_eq!(ctl.state().selected, 10);
        assert_eq!(Some(ctl.state().job.id), Some(42));
        // Frame 10 has no detection of its own: its head falls back to the
        // file name. The first album's #17 must not come back either.
        assert_eq!(ui.get_title().as_str(), "IMG_4209.CR3");
        assert!(
            !ui.get_file_line().as_str().contains("IMG_4209.CR3"),
            "the file's name is the title already, not said twice"
        );
    }

    /// The pane puts its loading plate up while the read it waits for is out,
    /// and takes it down on every way the read can end: a reply, an error, a
    /// reply for an album the shell has left. A reply that another read
    /// overtook leaves the plate to that read.
    #[test]
    fn the_loading_plate_clears_on_reply_error_and_a_stale_drop() {
        let engine = Arc::new(TwoAlbums {
            first: review(),
            second: second_album(),
            first_profile: std::sync::Mutex::new("motorsport".to_string()),
            second_profile: "motorsport".to_string(),
            reviews: std::sync::atomic::AtomicUsize::new(0),
            delay: std::sync::Mutex::new(None),
        });
        let app = testing::window();
        app.global::<crate::AppState>().set_page("review".into());
        app.global::<Shell>().set_insp_live(true);
        app.global::<Shell>().set_insp_hidden(false);
        let ctl = install_over(&app, job(), settings(), review(), Some(engine), None, false);
        let ui = app.global::<InspectorState>();
        assert!(!ui.get_loading(), "nothing is out at first");
        ctl.sync_reads.set(false);
        let loaded = |id: i64| {
            let moved = second_album();
            let facts = review::build_facts(&moved);
            let keepers = stacks::keeper_ids(&moved.frames, &facts);
            let all_stacks =
                stacks::build_stacks(&moved.frames, &facts, &keepers, &moved.frames, false);
            Some(LoadedPayload {
                row: Some(done_row(id)),
                review: moved,
                facts,
                keepers,
                stacks: all_stacks,
                kind: ReviewKind::MotorsportPeople,
                same: false,
                stamp: None,
            })
        };

        app.global::<Shell>().set_job(42);
        ctl.drain();
        assert!(ui.get_loading(), "the album move is out");
        let token = ctl.payload_token.get();
        assert!(!ctl.apply_async_reply(
            ctl.instance,
            token.wrapping_sub(1),
            42,
            ctl.edit_seq.get(),
            None
        ));
        assert!(
            ui.get_loading(),
            "an overtaken reply leaves the plate to the newer read"
        );
        assert!(!ctl.apply_async_reply(ctl.instance, token, 42, ctl.edit_seq.get(), None));
        assert!(!ui.get_loading(), "an error ends the wait");

        app.global::<Shell>().set_job(43);
        ctl.drain();
        assert!(ui.get_loading(), "the next move is out");
        app.global::<Shell>().set_job(44);
        assert!(!ctl.apply_async_reply(
            ctl.instance,
            ctl.payload_token.get(),
            43,
            ctl.edit_seq.get(),
            loaded(43),
        ));
        assert!(
            !ui.get_loading(),
            "a reply for an album the shell left ends the wait"
        );

        app.global::<Shell>().set_job(42);
        ctl.drain();
        assert!(ui.get_loading());
        assert!(ctl.apply_async_reply(
            ctl.instance,
            ctl.payload_token.get(),
            42,
            ctl.edit_seq.get(),
            loaded(42),
        ));
        assert!(!ui.get_loading(), "the payload landing ends the wait");
    }

    fn two_albums_pane() -> (App, Rc<InspectorCtl>) {
        let engine = Arc::new(TwoAlbums {
            first: review(),
            second: second_album(),
            first_profile: std::sync::Mutex::new("motorsport".to_string()),
            second_profile: "motorsport".to_string(),
            reviews: std::sync::atomic::AtomicUsize::new(0),
            delay: std::sync::Mutex::new(None),
        });
        let app = testing::window();
        app.global::<crate::AppState>().set_page("review".into());
        app.global::<Shell>().set_insp_live(true);
        app.global::<Shell>().set_insp_hidden(false);
        let ctl = install_over(&app, job(), settings(), review(), Some(engine), None, false);
        ctl.sync_reads.set(false);
        (app, ctl)
    }

    fn second_payload(id: i64) -> Option<LoadedPayload> {
        let moved = second_album();
        let facts = review::build_facts(&moved);
        let keepers = stacks::keeper_ids(&moved.frames, &facts);
        let all_stacks =
            stacks::build_stacks(&moved.frames, &facts, &keepers, &moved.frames, false);
        Some(LoadedPayload {
            row: Some(done_row(id)),
            review: moved,
            facts,
            keepers,
            stacks: all_stacks,
            kind: ReviewKind::MotorsportPeople,
            same: false,
            stamp: None,
        })
    }

    /// A read the worker found unchanged carries no payload: the pane keeps
    /// what it has and its selection, and a read that changed takes the stamp.
    #[test]
    fn an_unchanged_read_keeps_the_pane_as_it_is_and_a_changed_one_takes_its_stamp() {
        let (app, ctl) = two_albums_pane();
        app.global::<Shell>().set_job(42);
        ctl.drain();
        let frames = ctl.state().review.frames.len();
        let mut full = second_payload(42).expect("a payload");
        full.stamp = Some(9);
        ctl.read_payload_async(true);
        assert!(ctl.apply_async_reply(
            ctl.instance,
            ctl.payload_token.get(),
            42,
            ctl.edit_seq.get(),
            Some(full)
        ));
        assert_eq!(ctl.state().stamp, Some(9), "the stamp of what was applied");
        let held = ctl.state().review.frames.len();
        assert_ne!(held, 0);
        let _ = frames;
        ctl.read_payload_async(true);
        let same = LoadedPayload {
            row: Some(done_row(42)),
            review: Review::default(),
            facts: Default::default(),
            keepers: Default::default(),
            stacks: Vec::new(),
            kind: ReviewKind::MotorsportPeople,
            same: true,
            stamp: Some(9),
        };
        ctl.apply_async_reply(
            ctl.instance,
            ctl.payload_token.get(),
            42,
            ctl.edit_seq.get(),
            Some(same),
        );
        assert_eq!(
            ctl.state().review.frames.len(),
            held,
            "nothing was replaced by the empty stand-in"
        );
        assert_eq!(ctl.state().stamp, Some(9));
        let selected = ctl.state().selected;
        ctl.decide(selected, &json!({ "stars": 4 }));
        assert_eq!(ctl.state().stamp, None, "a local mark takes the stamp away");
    }

    /// A panic in the engine ends the pane's read as a failed one.
    #[test]
    fn a_panicked_read_gives_the_pane_its_plate_and_its_in_flight_mark_back() {
        let (app, ctl) = two_albums_pane();
        let ui = app.global::<InspectorState>();
        app.global::<Shell>().set_job(42);
        ctl.drain();
        assert!(ctl.payload_inflight.get() && ui.get_loading());
        ctl.read_failed(
            ctl.instance,
            ctl.payload_token.get(),
            42,
            ctl.edit_seq.get(),
        );
        assert!(!ctl.payload_inflight.get(), "the read is no longer out");
        assert!(!ui.get_loading(), "the plate is down");
    }

    /// A reply the newer read overtook cannot clear the newer read's in-flight
    /// mark, or a second read could start while the first is out.
    #[test]
    fn an_overtaken_reply_keeps_the_newer_reads_in_flight_mark() {
        let (app, ctl) = two_albums_pane();
        app.global::<Shell>().set_job(42);
        ctl.drain();
        let older = ctl.payload_token.get();
        ctl.read_payload_async(true);
        let newer = ctl.payload_token.get();
        assert_ne!(older, newer);
        assert!(!ctl.apply_async_reply(ctl.instance, older, 42, ctl.edit_seq.get(), None));
        assert!(ctl.payload_inflight.get(), "the newer read is still out");
        assert!(!ctl.apply_async_reply(ctl.instance, newer, 42, ctl.edit_seq.get(), None));
        assert!(!ctl.payload_inflight.get());
    }

    /// A frame named for one album is not applied to the next album's payload.
    #[test]
    fn a_pending_frame_is_dropped_when_the_album_changes() {
        let (app, ctl) = two_albums_pane();
        app.global::<Shell>().set_job(42);
        ctl.drain();
        ctl.set_frame(10);
        assert_eq!(
            ctl.pending_frame.get(),
            Some((42, 10)),
            "named for album 42"
        );
        app.global::<Shell>().set_job(43);
        ctl.read_payload_async(true);
        assert!(ctl.apply_async_reply(
            ctl.instance,
            ctl.payload_token.get(),
            43,
            ctl.edit_seq.get(),
            second_payload(43),
        ));
        assert_eq!(ctl.pending_frame.get(), None, "the old pick is forgotten");
        assert_eq!(
            ctl.state().selected,
            9,
            "the new album opens on its own frame"
        );
    }

    #[test]
    fn a_burst_pick_moves_the_review_cursor_with_the_pane() {
        let fake = Arc::new(RealIdOnly {
            payload: std::sync::Mutex::new(review()),
        });
        let app = testing::window();
        let _review = crate::screens::review::install_for_test(&app, fake.clone(), 42);
        let ctl = install_over(&app, job(), settings(), review(), Some(fake), None, false);
        let ui = app.global::<InspectorState>();
        assert_eq!(ctl.state().selected, 1);

        ui.invoke_burst_frame_picked(3);
        assert_eq!(ctl.state().selected, 3);
        // The burst box and the grid share one cursor: Review's strip moved
        // with the press instead of the pane only moving itself.
        assert_eq!(
            app.global::<crate::ReviewBodyState>()
                .get_frame_name()
                .as_str(),
            "IMG_4202.CR3"
        );
    }

    #[test]
    fn install_reads_the_first_jobs_payload_and_refresh_follows_it() {
        let fake = Arc::new(RealIdOnly {
            payload: std::sync::Mutex::new(review()),
        });
        let app = testing::window();
        app.global::<Shell>().set_insp_live(true);
        app.global::<Shell>().set_insp_hidden(false);
        crate::screens::inspector::install(&app, Some(fake.clone()), None, false, None);
        let ui = app.global::<InspectorState>();
        assert!(
            ui.get_has_frame(),
            "job 42's payload, not job 0's empty read"
        );
        assert_eq!(ui.get_title().as_str(), "#17 Ford Mustang GT");
        // The album moves on: entering Review re-reads the payload.
        *fake.payload.lock().unwrap_or_else(|e| e.into_inner()) = Review {
            frames: vec![frame(9, 3, 0)],
            detections: vec![det(503, 9, "car", Some("23"))],
            taste_head: false,
            newest_after_id: 0,
            dealer_checklist: None,
            dealer_car_info: None,
            workflow: None,
        };
        app.global::<Shell>().invoke_review_entered();
        assert!(ui.get_has_frame());
        assert_eq!(ui.get_title().as_str(), "#23 Ford Mustang GT");
    }

    #[test]
    fn dealership_single_vehicle_inspector_shows_vehicle_details_and_hides_subjects_noise() {
        let mock = crate::bridge::mock::Mock::new(Some(8), "review");
        // Put album 1 on Dealership stock with an auto-read plate.
        mock.call(
            "update_job_settings",
            json!({
                "jobId": 1,
                "patch": { "scan_profile": "auto-dealer", "use_dealer_tagger": true }
            }),
        )
        .expect("update job settings");
        mock.call(
            "set_dealer_car_info",
            json!({
                "jobId": 1,
                "info": {
                    "plate": "ABC123",
                    "plateAuto": true,
                    "odometerKm": "42500",
                    "make": "Toyota",
                    "model": "GR Yaris",
                    "year": "2024",
                    "stockNo": "STK-99"
                }
            }),
        )
        .expect("seed dealer car info");

        let app = testing::window();
        app.global::<Shell>().set_job(1);
        app.global::<Shell>().set_insp_live(true);
        app.global::<Shell>().set_insp_hidden(false);

        let tag_json = json!({
            "tag": "ext_front34",
            "prob": 0.94,
            "side": "L",
            "side_prob": 0.91,
            "flags": { "plate_visible": true, "reflection": false, "people": false },
            "top3": [
                { "tag": "ext_front34", "prob": 0.94 },
                { "tag": "ext_front", "prob": 0.04 },
                { "tag": "ext_side", "prob": 0.01 }
            ],
            "confirmed": false
        });
        let mut f = frame(1, 0, 1);
        f.dealer_tag = Some(tag_json.to_string());
        let parsed = conrod_core::dealer::DealerTag::from_json(f.dealer_tag.as_deref()).unwrap();
        let dealer_settings = conrod_core::settings::Settings {
            use_dealer_tagger: true,
            ..Default::default()
        };
        let review = Review {
            frames: vec![f],
            detections: Vec::new(),
            taste_head: false,
            newest_after_id: 0,
            dealer_checklist: Some(conrod_core::dealer::checklist([&parsed], "rhd")),
            dealer_car_info: Some(conrod_core::dealer::DealerCarInfo {
                plate: "ABC123".into(),
                plate_auto: true,
                make: "Toyota".into(),
                model: "GR Yaris".into(),
                year: "2024".into(),
                odometer_km: "42500".into(),
                stock_no: "STK-99".into(),
                notes: String::new(),
            }),
            workflow: Some(ShootPreset::AutoDealer.workflow(&dealer_settings)),
        };
        let job = json!({
            "id": 1,
            "label": "GR Yaris Stock",
            "status": "done",
            "scan_profile": "auto-dealer",
        });
        let ctl = install_over(
            &app,
            job,
            json!({ "scan_profile": "auto-dealer", "dealer_drive_side": "rhd", "use_dealer_tagger": true }),
            review,
            Some(mock.clone()),
            Some("subjects"),
            true,
        );
        let ui = app.global::<InspectorState>();

        // Subjects tab, Identify button, and "No vehicles found" empty-state noise are hidden.
        assert!(!ui.get_show_subjects_tab());
        assert_eq!(ui.get_tab().as_str(), "photo");
        assert!(!ui.get_show_identify());
        assert!(!ui.get_people_note_shown());
        assert_eq!(ui.get_empty_message().as_str(), "");

        // Vehicle details are populated with Auto plate hint.
        assert!(ui.get_dealer_car_shown());
        assert_eq!(ui.get_dealer_car_plate().as_str(), "ABC123");
        assert!(ui.get_dealer_car_plate_auto());
        assert_eq!(ui.get_dealer_car_odometer().as_str(), "42500");
        assert_eq!(ui.get_dealer_car_make().as_str(), "Toyota");
        assert_eq!(ui.get_dealer_car_model().as_str(), "GR Yaris");
        assert_eq!(ui.get_dealer_car_year().as_str(), "2024");
        assert_eq!(ui.get_dealer_car_stock_no().as_str(), "STK-99");

        // Shot angle + Plate visible + checklist stay clean and visible.
        assert!(ui.get_dealer_tag_shown());
        assert_eq!(ui.get_dealer_tag_title().as_str(), "Front 3/4 · Passenger");
        assert!(ui.get_dealer_plate_visible());
        assert!(ui
            .get_dealer_checklist_summary()
            .as_str()
            .starts_with("Checklist: 1 / "));

        // Hand-editing Plate and Odometer updates state, clears Auto hint, and persists via set_dealer_car_info.
        ui.invoke_dealer_car_field_saved("plate".into(), "XYZ987".into());
        ui.invoke_dealer_car_field_saved("odometer_km".into(), "43120".into());
        assert_eq!(ui.get_dealer_car_plate().as_str(), "XYZ987");
        assert!(!ui.get_dealer_car_plate_auto());
        assert_eq!(ui.get_dealer_car_odometer().as_str(), "43120");

        // Wait briefly for the background Exec::call worker to land in Mock.
        let mut persisted = None;
        for _ in 0..40 {
            if let Ok(payload) = mock.review(1) {
                if let Some(info) = payload.dealer_car_info {
                    if info.plate == "XYZ987" && info.odometer_km == "43120" {
                        persisted = Some(info);
                        break;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let info = persisted.expect("set_dealer_car_info persisted to mock engine");
        assert_eq!(info.plate, "XYZ987");
        assert!(!info.plate_auto);
        assert_eq!(info.odometer_km, "43120");
        assert_eq!(info.make, "Toyota");
        assert_eq!(info.stock_no, "STK-99");
        drop(ctl);
    }
}
