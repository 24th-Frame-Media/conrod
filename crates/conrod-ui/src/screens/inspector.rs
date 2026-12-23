// SPDX-License-Identifier: GPL-3.0-or-later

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
//! decide) and sent to the bridge off the UI thread; burst actions send one
//! mark per frame (there is no mark-many bridge command yet).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use conrod_core::moments::vocabulary as moments_vocabulary;
use conrod_core::profile::{Lanes, ShootPreset};
use conrod_view::composition::composition_labels;
use conrod_view::decisions::{apply_decision, low_star_badge, stack_decision, KeepId, MarkValues};
use conrod_view::i18n::{t, tn};
use conrod_view::inspector::{
    car_colour, car_detail, car_title, classifier_line, detail_rows, filter_by_kind, people_boxes_only,
    position_line, review_kind, shot_lines, star_source, ReviewKind,
};
use conrod_view::moments::{describe, lift_note, moments_of};
use conrod_view::preset_policy;
use conrod_view::review::{self, frame_excluded, frame_rejected, ReviewFrameFacts};
use conrod_view::stacks::{self, Stack};
use conrod_view::subjects::VEHICLES;
use conrod_view::types::{Detection, Frame, Review};
use conrod_view::wizard::WIZARD_GROUPS;
use serde_json::{json, Value};
use slint::{ComponentHandle, Image, Model, VecModel};

use crate::bridge::adoption::{self, Adoption};
use crate::bridge::api::Api;
use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::images::thumbs::{ThumbEvent, ThumbService, ThumbSettings, MARGIN};
use crate::images::Pending;
use crate::screens::detections_ctl;
use crate::{
    App, DetectionsState, InspectorBurstFrame, InspectorRow, InspectorState, InspectorTag, Shell,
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

// ---- the album's own values (as `review_top` reads them) -------------------

fn album_own(job: &Value, key: &str) -> Option<Value> {
    job.get("settings_json")
        .and_then(Value::as_str)
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|value| value.get(key).cloned())
}

/// React's `albumSetting`: the album's own value, else the global one.
fn album_value(job: &Value, settings: &Value, key: &str) -> Option<Value> {
    album_own(job, key).or_else(|| settings.get(key).cloned())
}

fn resolve_label_palette(
    job: &Value,
    settings: &Value,
) -> conrod_view::side_filters::LabelPalette<'static> {
    let resolve = |key: &str, default: &'static str| -> String {
        album_value(job, settings, key)
            .and_then(|value| value.as_str().map(str::to_string))
            .unwrap_or_else(|| default.to_string())
    };
    let pick = resolve("pick_label", "Blue");
    let high = resolve("high_star_label", "Green");
    let mid = resolve("mid_star_label", "Yellow");
    let low = resolve("low_star_label", "Red");
    conrod_view::side_filters::LabelPalette::from_options(
        Some(pick.as_str()),
        Some(high.as_str()),
        Some(mid.as_str()),
        Some(low.as_str()),
    )
}

fn preset_of(job: &Value, settings: &Value) -> String {
    album_value(job, settings, "scan_profile")
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_else(|| "motorsport".to_string())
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

/// The album's resolved lanes, from the shoot type and its own overrides.
fn lanes_of(job: &Value, settings: &Value) -> Lanes {
    let preset = preset_of(job, settings);
    let summary = preset_policy::default_summary(Some(&preset));
    let overrides = album_own(job, "overrides");
    let user = settings.get("user_defaults").cloned();
    preset_policy::lanes_of(&summary, overrides.as_ref(), user.as_ref())
}

/// The Subjects list kind for this album (`Review.tsx:730-734`).
fn kind_of(job: &Value, settings: &Value) -> ReviewKind {
    let lanes = lanes_of(job, settings);
    review_kind(
        parent_of(&preset_of(job, settings)),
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
    job: Value,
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
    tries: RefCell<HashMap<i64, u32>>,
    retry_at: RefCell<HashMap<i64, Instant>>,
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
    row: Option<Value>,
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
        job: Value,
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
            payload_inflight: Cell::new(false),
            payload_token: Cell::new(0),
            reading_token: Cell::new(0),
            pending_frame: Cell::new(None),
            edit_seq: Cell::new(0),
            thumbs,
            events,
            held: RefCell::new(HashMap::new()),
            asked: RefCell::new(HashSet::new()),
            tries: RefCell::new(HashMap::new()),
            retry_at: RefCell::new(HashMap::new()),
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
        let ctl = detections_ctl::install_review(
            &app,
            filtered,
            frame_opt,
            self.engine.clone(),
            None,
        );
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
        self.state().job.get("id").and_then(Value::as_i64)
    }

    /// Whether the shell has opened an album this controller is not showing.
    fn album_moved(&self) -> bool {
        let Some(wanted) = self.selected_job() else {
            return false;
        };
        self.state().job.get("id").and_then(Value::as_i64) != Some(wanted)
    }

    /// The engine's current row for `job_id`: a same-album profile/status
    /// update is metadata even when the review payload is unchanged. The
    /// cached row is the fallback when the jobs read fails.
    fn latest_job_row(&self, job_id: i64) -> Option<Value> {
        let engine = self.engine.clone()?;
        Api::new(engine)
            .jobs()
            .ok()
            .and_then(|jobs| jobs.as_array().cloned())
            .and_then(|jobs| {
                jobs.into_iter()
                    .find(|job| job.get("id").and_then(Value::as_i64) == Some(job_id))
            })
            .or_else(|| self.job_row(job_id))
    }

    /// The engine's row for `job_id`, when the one in hand is another album's.
    fn job_row(&self, job_id: i64) -> Option<Value> {
        let state = self.state();
        if state.job.get("id").and_then(Value::as_i64) == Some(job_id) {
            return Some(state.job.clone());
        }
        drop(state);
        let engine = self.engine.clone()?;
        Api::new(engine)
            .jobs()
            .ok()
            .as_ref()
            .and_then(Value::as_array)
            .and_then(|jobs| {
                jobs.iter()
                    .find(|job| job.get("id").and_then(Value::as_i64) == Some(job_id))
                    .cloned()
            })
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
        if self.app.upgrade().is_some_and(|app| app.global::<InspectorState>().get_tab() == "subjects") {
            self.install_detections();
        }
        self.rebuild();
    }

    /// Apply one mark patch locally at once and send it to the bridge.
    fn decide(&self, id: i64, patch: &Value) {
        self.edit_seq.set(self.edit_seq.get().wrapping_add(1));
        {
            let mut state = self.state.borrow_mut();
            state.stamp = None;
            if let Some(frame) = state.review.frames.iter_mut().find(|frame| frame.id == id) {
                apply_mark_patch(frame, patch);
            }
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
        if let (Some(exec), Some(app)) = (&self.exec, self.app.upgrade()) {
            let (action, args) = Api::mark_call(id, patch.clone());
            exec.call(&app, action, args, |_, _| {});
        }
        self.rebuild();
    }

    /// Hand a decision on the frame on show to Review, which has the walls and
    /// the history to keep in step with it. `false` where there is none.
    fn press(&self, action: &str) -> bool {
        let id = self.state().selected;
        self.app.upgrade().is_some_and(|app| crate::screens::review::press(&app, id, action))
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

    /// Open the currently inspected frame in `greycard-ui`.
    fn open_in_greycard(&self) {
        let Some(frame) = self.frame(self.state().selected) else {
            return;
        };
        if frame.path.is_empty() {
            return;
        }
        if let (Some(exec), Some(app)) = (&self.exec, self.app.upgrade()) {
            exec.call(
                &app,
                "open_in_greycard",
                json!({ "path": frame.path }),
                |app, result| {
                    if let Err(error) = result {
                        crate::toast(app, &error.to_string(), true);
                    }
                },
            );
        }
    }

    /// Cull the whole burst (`Shift+B`).
    fn burst_cull(&self) {
        self.burst_action(false);
    }

    fn burst_action(&self, keep_current: bool) {
        let selected = self.state().selected;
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
        self.edit_seq.set(self.edit_seq.get().wrapping_add(1));
        {
            let mut state = self.state.borrow_mut();
            state.stamp = None;
            for (id, patch) in &changes {
                if let Some(frame) = state.review.frames.iter_mut().find(|frame| frame.id == *id) {
                    apply_mark_patch(frame, patch);
                }
            }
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
        if let (Some(exec), Some(app)) = (&self.exec, self.app.upgrade()) {
            for (id, patch) in changes {
                let (action, args) = Api::mark_call(id, patch);
                exec.call(&app, action, args, |_, _| {});
            }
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
        let row = self.latest_job_row(job_id);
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
        let job = row.clone().unwrap_or_else(|| json!({ "id": job_id }));
        let kind = kind_of(&job, &self.state.borrow().settings);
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
        let Some(app) = self.app.upgrade() else { return };
        let Some(exec) = self.exec.as_ref() else {
            self.refresh_payload();
            return;
        };
        let (row, settings) = {
            let state = self.state();
            let row = (state.job.get("id").and_then(Value::as_i64) == Some(job_id))
                .then(|| state.job.clone());
            (row, state.settings.clone())
        };
        let token = self.payload_token.get().wrapping_add(1);
        self.payload_token.set(token);
        self.reading_token.set(token);
        self.payload_inflight.set(true);
        let instance = self.instance;
        let edit_seq = self.edit_seq.get();
        let known = self.state.borrow().stamp;
        let sent = exec.run_or(
            &app,
            move |engine| {
                let started = Instant::now();
                let review = engine.review(job_id).ok()?;
                let stamp = crate::poll::stamp_of(&review);
                let same = known == Some(stamp);
                let row = Api::new(engine.clone())
                    .jobs()
                    .ok()
                    .and_then(|jobs| jobs.as_array().cloned())
                    .and_then(|jobs| {
                        jobs.into_iter()
                            .find(|job| job.get("id").and_then(Value::as_i64) == Some(job_id))
                    })
                    .or(row);
                // An unchanged payload is not derived or sent: only the job's
                // own row and kind can differ.
                let (review, facts, keepers, all_stacks) = if same {
                    Default::default()
                } else {
                    let facts = review::build_facts(&review);
                    let keepers = stacks::keeper_ids(&review.frames, &facts);
                    let all_stacks = stacks::build_stacks(
                        &review.frames,
                        &facts,
                        &keepers,
                        &review.frames,
                        false,
                    );
                    (review, facts, keepers, all_stacks)
                };
                let job = row.clone().unwrap_or_else(|| json!({ "id": job_id }));
                let kind = kind_of(&job, &settings);
                crate::ui_trace::span("inspector-read+derive", started, "review");
                Some(LoadedPayload {
                    row,
                    review,
                    facts,
                    keepers,
                    stacks: all_stacks,
                    kind,
                    same,
                    stamp: Some(stamp),
                })
            },
            move |_app, loaded: Option<LoadedPayload>| {
                let Some(ctl) = LIVE.with(|live| live.borrow().as_ref().and_then(|weak| weak.upgrade()))
                else {
                    return;
                };
                let _ = ctl.apply_async_reply(instance, token, job_id, edit_seq, loaded);
            },
            // The engine panicked: the same as a read that failed, so the
            // in-flight mark and the loading plate come back.
            move |_app| {
                let Some(ctl) = LIVE.with(|live| live.borrow().as_ref().and_then(|weak| weak.upgrade()))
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
        let job = loaded.row.unwrap_or_else(|| json!({ "id": job_id }));
        let (reinstall, changed, job_id_changed) = {
            let mut state = self.state.borrow_mut();
            let job_id_changed = state.job.get("id").and_then(Value::as_i64) != Some(job_id);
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
                    state.selected =
                        loaded.review.frames.first().map(|frame| frame.id).unwrap_or(-1);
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
            self.tries.borrow_mut().clear();
            self.retry_at.borrow_mut().clear();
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
            let scanning = state.job.get("status").and_then(Value::as_str) == Some("scanning");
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
                if file_shown { String::new() } else { file.clone() }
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
        ui.set_shot_facts(slint::ModelRc::new(VecModel::from(shot_facts)));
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
        ui.set_framing_tags(slint::ModelRc::new(VecModel::from(framing)));

        // Photo: moments, when the album judges them.
        let lanes = lanes_of(&state.job, &state.settings);
        let mut moment_tags: Vec<InspectorTag> = Vec::new();
        let mut none_found = false;
        let mut unjudged = false;
        let mut lift = String::new();
        let show_moments = lanes.moments_detect;
        if show_moments {
            let preset = ShootPreset::parse(&preset_of(&state.job, &state.settings));
            let vocabulary = moments_vocabulary(preset);
            let threshold = album_value(&state.job, &state.settings, "moments_threshold")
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
        ui.set_moment_tags(slint::ModelRc::new(VecModel::from(moment_tags)));
        ui.set_lift_note(lift.into());

        // Photo: classifier line, details, taste, path, error.
        ui.set_classifier_line(classifier_line(facts).unwrap_or_default().into());
        let rows: Vec<InspectorRow> = detail_rows(Some(&frame), &state.review.frames)
            .into_iter()
            .map(|row| InspectorRow {
                label: row.label.into(),
                value: row.value.into(),
                tip: row.tip.into(),
            })
            .collect();
        ui.set_detail_rows(slint::ModelRc::new(VecModel::from(rows)));
        let palette = resolve_label_palette(&state.job, &state.settings);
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

        // Subjects: the Identify gate, the people note and the empty words.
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
                        &state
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
                        &state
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
        let due: Vec<i64> = self
            .retry_at
            .borrow()
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(id, _)| *id)
            .collect();
        for id in due {
            self.retry_at.borrow_mut().remove(&id);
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
                self.tries.borrow_mut().remove(&id);
                self.retry_at.borrow_mut().remove(&id);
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
                let tries = {
                    let mut tries = self.tries.borrow_mut();
                    let count = tries.entry(id).or_insert(0);
                    *count += 1;
                    *count
                };
                if tries < TRIES {
                    // Keep the ticket while waiting: a snapshot must not
                    // fire before the picture has had its tries.
                    self.held.borrow_mut().insert(id, pending);
                    self.retry_at
                        .borrow_mut()
                        .insert(id, Instant::now() + RETRY);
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
    if let Some(exec) = &ctl.exec {
        exec.call(&app, "greycard_status", json!({}), |app, result| {
            let available = result
                .ok()
                .and_then(|value| value.get("ui_found").and_then(Value::as_bool))
                .unwrap_or(false);
            app.global::<InspectorState>()
                .set_greycard_available(available);
        });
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
    let weak = Rc::downgrade(ctl);
    ctl.timer.start(slint::TimerMode::Repeated, TICK, move || {
        if let Some(ctl) = weak.upgrade() {
            let on_page = ctl.app.upgrade().is_some_and(|app| {
                app.global::<crate::AppState>().get_page() == "review"
            });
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
        let State { review: album, facts, keepers, stacks: groups, .. } = &mut *state;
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
            let size = frame.burst_key.and_then(|key| sizes.get(&key)).copied().unwrap_or(1);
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
    let burst = ctl.stack_at(shown).map(|(_, stack)| stack.frames).unwrap_or_default();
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
    let job = adoption::job_row(&jobs, wanted).unwrap_or(Value::Null);
    let album = job.get("id").and_then(Value::as_i64).unwrap_or(-1);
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
        job,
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
        job,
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
    job: Value,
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
    fn the_head_names_the_car_and_says_where_the_frame_sits() {
        let (app, _ctl) = install(review());
        let ui = app.global::<InspectorState>();
        assert!(ui.get_has_frame());
        assert_eq!(ui.get_title().as_str(), "#17 Ford Mustang GT");
        assert_eq!(ui.get_detail().as_str(), "Trackside Motorsport · TSM501");
        assert_eq!(ui.get_colour().as_str(), "red");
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
        assert_ne!(ctl.edit_seq.get(), edits, "an older read cannot put the old rating back");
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
        app.window().set_size(slint::LogicalSize::new(1440.0, 920.0));
        app.window().dispatch_event(slint::platform::WindowEvent::PointerMoved {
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
            ctl.state().job.get("id").and_then(Value::as_i64),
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
        *engine.delay.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(Duration::from_millis(300));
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
        let all_stacks = stacks::build_stacks(&stale.frames, &facts, &keepers, &stale.frames, false);
        assert!(!ctl.apply_async_reply(
            ctl.instance,
            old_token,
            1,
            edit_seq,
            Some(LoadedPayload {
                row: Some(job()),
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
            ctl.state().job.get("id").and_then(Value::as_i64),
            Some(1),
            "the old album stays up until the reply"
        );
        ctl.drain();
        assert_eq!(ctl.payload_token.get(), 1, "one read for the move, not one per tick");
        let moved = second_album();
        let facts = review::build_facts(&moved);
        let keepers = stacks::keeper_ids(&moved.frames, &facts);
        let all_stacks = stacks::build_stacks(&moved.frames, &facts, &keepers, &moved.frames, false);
        assert!(ctl.apply_async_reply(
            ctl.instance,
            ctl.payload_token.get(),
            42,
            ctl.edit_seq.get(),
            Some(LoadedPayload {
                row: Some(json!({ "id": 42, "status": "done" })),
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
            ctl.state().job.get("id").and_then(Value::as_i64),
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
        assert_eq!(
            ctl.state().job.get("id").and_then(Value::as_i64),
            Some(42)
        );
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
                row: Some(json!({ "id": id, "status": "done" })),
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
        assert!(!ctl.apply_async_reply(ctl.instance, token.wrapping_sub(1), 42, ctl.edit_seq.get(), None));
        assert!(ui.get_loading(), "an overtaken reply leaves the plate to the newer read");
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
        assert!(!ui.get_loading(), "a reply for an album the shell left ends the wait");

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
        let all_stacks = stacks::build_stacks(&moved.frames, &facts, &keepers, &moved.frames, false);
        Some(LoadedPayload {
            row: Some(json!({ "id": id, "status": "done" })),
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
        assert!(ctl.apply_async_reply(ctl.instance, ctl.payload_token.get(), 42, ctl.edit_seq.get(), Some(full)));
        assert_eq!(ctl.state().stamp, Some(9), "the stamp of what was applied");
        let held = ctl.state().review.frames.len();
        assert_ne!(held, 0);
        let _ = frames;
        ctl.read_payload_async(true);
        let same = LoadedPayload {
            row: Some(json!({ "id": 42, "status": "done" })),
            review: Review::default(),
            facts: Default::default(),
            keepers: Default::default(),
            stacks: Vec::new(),
            kind: ReviewKind::MotorsportPeople,
            same: true,
            stamp: Some(9),
        };
        ctl.apply_async_reply(ctl.instance, ctl.payload_token.get(), 42, ctl.edit_seq.get(), Some(same));
        assert_eq!(ctl.state().review.frames.len(), held, "nothing was replaced by the empty stand-in");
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
        ctl.read_failed(ctl.instance, ctl.payload_token.get(), 42, ctl.edit_seq.get());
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
        assert_eq!(ctl.pending_frame.get(), Some((42, 10)), "named for album 42");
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
        assert_eq!(ctl.state().selected, 9, "the new album opens on its own frame");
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
        assert!(ui.get_has_frame(), "job 42's payload, not job 0's empty read");
        assert_eq!(ui.get_title().as_str(), "#17 Ford Mustang GT");
        // The album moves on: entering Review re-reads the payload.
        *fake.payload.lock().unwrap_or_else(|e| e.into_inner()) = Review {
            frames: vec![frame(9, 3, 0)],
            detections: vec![det(503, 9, "car", Some("23"))],
            taste_head: false,
        };
        app.global::<Shell>().invoke_review_entered();
        assert!(ui.get_has_frame());
        assert_eq!(ui.get_title().as_str(), "#23 Ford Mustang GT");
    }
}
