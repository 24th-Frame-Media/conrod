//! The Scan page's flowchart (`--page scan --state running-details`), lane
//! L47b.
//!
//! It draws the numbered stage nodes the engine's run will take, their six
//! status words, the links between them, the identify sub-nodes' Pause / Skip /
//! Run again controls (with the skip confirmation), the greyed reason of a step
//! that is off and the shoot-type suggestion, plus the worker filter a plain
//! node sets.
//!
//! Every node, word, control and consequence comes from the ported
//! `conrod_view::surface::build_surface`; this module only turns that model into
//! the Slint rows and sends the controls' exact wire calls through the shared
//! engine pool. Nothing is invented here and nothing is local-only: Pause, Skip,
//! Run again and Accept type all reach the engine.

use std::cell::{Cell, RefCell};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

thread_local! {
    static FOLLOW_TIMERS: RefCell<Vec<slint::Timer>> = const { RefCell::new(Vec::new()) };
}

use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use conrod_view::i18n::t;
use conrod_view::surface::{
    build_surface, Control, RunSnapshot, Surface, SurfaceContext, SurfaceNode, TypeSuggestion,
};
use conrod_view::types::Settings;

use crate::bridge::exec::Exec;
use crate::screens::scan;
use crate::{App, AppState, ScanFlowNode, ScanFlowState, ScanLive, ScanState};

/// Fill the flow and wire its controls. `state` is `--state`: the running
/// fixture (`running`), the same page with the Details fold already open
/// (`running-details`), or the fixture with the holds and failures (`holds`).
/// `demo` is a `--mock` run or any explicit `--state` snapshot: only a demo
/// draws the fixture surface. A real run starts with no nodes at all and
/// follows the engine's `ScanLive` stages instead.
/// `exec` is the shared command pool; it stays empty until the engine opens, and
/// every control waits for it.
pub fn install(app: &App, state: Option<&str>, exec: Rc<RefCell<Option<Exec>>>, demo: bool) {
    let accepted = Rc::new(Cell::new(false));
    let filter = Rc::new(RefCell::new(String::new()));
    let surface_cell: Rc<RefCell<Option<Surface>>> = Rc::new(RefCell::new(None));
    if demo {
        let with_more = state == Some("holds");
        let progress = scan::running_progress(with_more);
        let settings = fixture_settings();
        let album = fixture_album();
        let surface = build_surface(
            &RunSnapshot {
                stages: progress.pipeline.stages.clone(),
                paused: false,
                view_state: None,
            },
            &SurfaceContext {
                settings: Some(&settings),
                album: Some(&album),
                identify_vram: None,
                decision_service: None,
                subject: None,
                job_id: Some(progress.job_id),
            },
        );
        *surface_cell.borrow_mut() = Some(surface.clone());
        show(app, &surface);
    } else {
        clear(app);
    }
    wire(app, exec.clone(), surface_cell.clone(), accepted.clone(), filter.clone());

    if !demo && state.is_none() {
        follow_live(app, exec, surface_cell, accepted, filter, Rc::new(Cell::new(0)));
    }
}

/// No run to draw: the flow's globals empty, as `show` leaves them for a
/// surface with no nodes.
fn clear(app: &App) {
    let flow = app.global::<ScanFlowState>();
    flow.set_nodes(model(Vec::new()));
    flow.set_job_id(-1);
    flow.set_parallel(false);
    flow.set_parallel_note("".into());
    flow.set_filter("".into());
    flow.set_filter_label("".into());
    flow.set_confirm_stage("".into());
    flow.set_confirm_action("".into());
    flow.set_confirm_title("".into());
    flow.set_confirm_consequence("".into());
}

/// Mirror the engine's `ScanLive` stages in the fold. A snapshot taken with
/// `--state` (or a `--mock` fixture page) never starts this loop, so its
/// surface is still; a real engine that goes idle clears the fold again.
fn follow_live(
    app: &App,
    exec: Rc<RefCell<Option<Exec>>>,
    surface_cell: Rc<RefCell<Option<Surface>>>,
    accepted: Rc<Cell<bool>>,
    filter: Rc<RefCell<String>>,
    fingerprint: Rc<Cell<u64>>,
) {
    let weak = app.as_weak();
    let settings_cache: Arc<Mutex<Option<Settings>>> = Arc::new(Mutex::new(None));
    let vram_cache: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
    let settings_asked = Arc::new(AtomicBool::new(false));
    let ctx_rev = Arc::new(AtomicU64::new(0));
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(400),
        move || {
            let Some(app) = weak.upgrade() else { return };
            if app.global::<AppState>().get_page() == "scan"
                && !settings_asked.load(Ordering::Relaxed)
            {
                if let Some(exec_ref) = exec.borrow().as_ref() {
                    settings_asked.store(true, Ordering::Relaxed);
                    let settings_out = settings_cache.clone();
                    let vram_out = vram_cache.clone();
                    let rev_out = ctx_rev.clone();
                    exec_ref.call(&app, "bootstrap".to_string(), json!({}), move |_app, reply| {
                        if let Ok(value) = reply {
                            if let Some(settings_val) = value.get("settings") {
                                if let Ok(parsed) =
                                    serde_json::from_value::<Settings>(settings_val.clone())
                                {
                                    *settings_out
                                        .lock()
                                        .unwrap_or_else(|error| error.into_inner()) = Some(parsed);
                                }
                            }
                            if let Some(vram) = value.get("identifyVram").cloned() {
                                if !vram.is_null() {
                                    *vram_out.lock().unwrap_or_else(|error| error.into_inner()) =
                                        Some(vram);
                                }
                            }
                            rev_out.fetch_add(1, Ordering::Relaxed);
                        }
                    });
                }
            }
            let cached_settings = settings_cache
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .clone();
            let cached_vram = vram_cache
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .clone();
            let rev = ctx_rev.load(Ordering::Relaxed);
            follow_tick_inner(
                &app,
                &surface_cell,
                &accepted,
                Some(&filter),
                &fingerprint,
                cached_settings.as_ref(),
                cached_vram.as_ref(),
                rev,
            );
        },
    );
    FOLLOW_TIMERS.with(|timers| timers.borrow_mut().push(timer));
}

/// One follow-loop turn, split out so a test can drive it with a fabricated
/// `ScanLive`. The surface is rebuilt only when the live stages change, and
/// the rebuild keeps the page's filter instead of resetting it within one job.
fn follow_tick(
    app: &App,
    surface_cell: &Rc<RefCell<Option<Surface>>>,
    accepted: &Rc<Cell<bool>>,
    fingerprint: &Cell<u64>,
) {
    follow_tick_inner(app, surface_cell, accepted, None, fingerprint, None, None, 0);
}

#[allow(clippy::too_many_arguments)]
fn follow_tick_inner(
    app: &App,
    surface_cell: &Rc<RefCell<Option<Surface>>>,
    accepted: &Rc<Cell<bool>>,
    filter_cell: Option<&Rc<RefCell<String>>>,
    fingerprint: &Cell<u64>,
    cached_settings: Option<&Settings>,
    cached_vram: Option<&Value>,
    ctx_rev: u64,
) {
    if app.global::<AppState>().get_page() != "scan" {
        return;
    }
    let live = app.global::<ScanLive>();
    if live.get_job_id() < 0 || live.get_state().is_empty() {
        if surface_cell.borrow().is_some() {
            *surface_cell.borrow_mut() = None;
            accepted.set(false);
            if let Some(cell) = filter_cell {
                cell.borrow_mut().clear();
            }
            fingerprint.set(0);
            clear(app);
        }
        return;
    }
    let progress = scan::progress_from_live(&live);
    let flow = app.global::<ScanFlowState>();
    let filter = flow.get_filter().to_string();
    if !filter.is_empty() {
        let finished = match progress.pipeline.stages.iter().find(|stage| stage.id == filter) {
            Some(stage) => matches!(conrod_view::scan::stage_status(Some(stage)), "done" | "off"),
            None => true,
        };
        if finished {
            flow.invoke_set_filter("".into());
        }
    }
    let prev_job = surface_cell.borrow().as_ref().and_then(|s| s.job_id);
    let job_changed = prev_job != Some(progress.job_id);
    if job_changed {
        accepted.set(false);
        if let Some(cell) = filter_cell {
            cell.borrow_mut().clear();
        }
        let flow = app.global::<ScanFlowState>();
        flow.set_filter("".into());
        flow.set_filter_label("".into());
        flow.set_confirm_stage("".into());
        flow.set_confirm_action("".into());
        flow.set_confirm_title("".into());
        flow.set_confirm_consequence("".into());
        let steps = app.global::<ScanState>().get_steps();
        for i in 0..steps.row_count() {
            if let Some(mut row) = steps.row_data(i) {
                if row.selected {
                    row.selected = false;
                    steps.set_row_data(i, row);
                }
            }
        }
    }
    let album_val = app
        .global::<crate::Shell>()
        .get_albums()
        .iter()
        .find(|row| row.id as i64 == progress.job_id)
        .map(|row| {
            json!({
                "id": row.id,
                "label": row.label.as_str(),
                "total": row.total,
                "status": row.status.as_str(),
            })
        });
    let paused = app.global::<ScanState>().get_paused();
    let mut hasher = DefaultHasher::new();
    progress.job_id.hash(&mut hasher);
    progress.state.hash(&mut hasher);
    progress.stage.hash(&mut hasher);
    paused.hash(&mut hasher);
    ctx_rev.hash(&mut hasher);
    album_val
        .as_ref()
        .map(|v| v.to_string())
        .hash(&mut hasher);
    for stage in &progress.pipeline.stages {
        stage.id.hash(&mut hasher);
        stage.label.hash(&mut hasher);
        stage.status.hash(&mut hasher);
        stage.reason.hash(&mut hasher);
        stage.error.hash(&mut hasher);
        stage.done.hash(&mut hasher);
        stage.total.hash(&mut hasher);
        stage.workers_total.hash(&mut hasher);
        stage.workers_busy.hash(&mut hasher);
        stage.parked.hash(&mut hasher);
        stage.failed.hash(&mut hasher);
    }
    let hash = hasher.finish();
    if !job_changed && hash == fingerprint.get() {
        return;
    }
    fingerprint.set(hash);
    let surface = build_surface(
        &RunSnapshot {
            stages: progress.pipeline.stages.clone(),
            paused,
            view_state: Some(progress.state.clone()),
        },
        &SurfaceContext {
            settings: cached_settings,
            album: album_val.as_ref(),
            identify_vram: cached_vram,
            decision_service: None,
            subject: None,
            job_id: Some(progress.job_id),
        },
    );
    *surface_cell.borrow_mut() = Some(surface.clone());
    show_live(app, &surface, accepted.get());
}

/// The resolved settings the fixture's nodes are drawn against: every identify
/// step on, so the chart shows the steps a default vehicle shoot runs, and the
/// shoot type left to the engine's suggestion.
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
    settings.insert("moments_backend".to_string(), json!("decider"));
    settings.insert("scan_profile".to_string(), json!("motorsport"));
    settings.insert("identify_vision_workers".to_string(), json!(2));
    settings.insert("identify_decision_workers".to_string(), json!(1));
    settings
}

/// An `auto` album with the engine's suggestion, so the Decision node carries
/// the offer the screen draws.
fn fixture_album() -> Value {
    json!({
        "scan_profile": "auto",
        "shoot_type_suggested": "motorsport",
        "shoot_type_confidence": 0.87,
    })
}

/// Put one built surface into the global. A sheet or a test can call this with
/// another snapshot without rewiring the controls.
pub(crate) fn show(app: &App, surface: &Surface) {
    render(app, surface, false, true);
}

/// A live surface: the same rows, but the fold's filter (and an accepted
/// suggestion) survive the rebuild instead of resetting every tick.
fn show_live(app: &App, surface: &Surface, accepted: bool) {
    render(app, surface, accepted, false);
}

fn render(app: &App, surface: &Surface, accepted: bool, reset_filter: bool) {
    let flow = app.global::<ScanFlowState>();
    flow.set_nodes(model(rows(surface, accepted)));
    flow.set_job_id(surface.job_id.unwrap_or(-1) as i32);
    flow.set_parallel(surface.parallel);
    flow.set_parallel_note(
        if surface.parallel {
            translate(
                "Parallel identify is on: OCR, Decision and Vision run at the same time, so the order drawn here is layout only.",
            )
        } else {
            String::new()
        }
        .into(),
    );
    if reset_filter {
        flow.set_filter("".into());
        flow.set_filter_label("".into());
        flow.set_confirm_stage("".into());
        flow.set_confirm_action("".into());
        flow.set_confirm_title("".into());
        flow.set_confirm_consequence("".into());
    }
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn translate(text: &str) -> String {
    t(text, None, None)
}

/// `{action} {stage}`, React's title for a control that is not Skip.
fn action_title(action: &str, stage: &str) -> String {
    t(
        "{action} {stage}",
        Some(&[("action", action.to_string()), ("stage", stage.to_string())]),
        None,
    )
}

fn link_tone(node: &SurfaceNode) -> &'static str {
    match node.state {
        "active" => "flow",
        "done" => "done",
        _ => "",
    }
}

fn control_action(control: &Control, fallback: &'static str) -> String {
    control.action.unwrap_or(fallback).to_string()
}

fn suggestion_row(
    suggestion: Option<&TypeSuggestion>,
    accepted: bool,
) -> (bool, String, String, String, bool, String, String, String) {
    let Some(suggestion) = suggestion.filter(|suggestion| suggestion.shown && !accepted) else {
        return (
            false,
            String::new(),
            String::new(),
            String::new(),
            false,
            String::new(),
            String::new(),
            String::new(),
        );
    };
    (
        true,
        t(
            "Suggested: {type}",
            Some(&[("type", suggestion.type_label.clone())]),
            None,
        ),
        t(
            "{percent}% confident · suggestion only",
            Some(&[("percent", suggestion.confidence_pct.to_string())]),
            None,
        ),
        translate("Accept type"),
        suggestion.can_accept,
        translate("Only vision reads still to come change."),
        suggestion.note.clone(),
        suggestion.type_.clone().unwrap_or_default(),
    )
}

/// One node's row: the surface's words laid out for the Slint card.
fn flow_row(node: &SurfaceNode, accepted: bool) -> ScanFlowNode {
    let label = node.label.clone();
    let show_controls = node.key.is_some() && !node.off;
    let controls_label = t("{stage} controls", Some(&[("stage", label.clone())]), None);
    let pause = &node.controls.pause;
    let skip = &node.controls.skip;
    let rerun = &node.controls.rerun;
    let (
        has_suggestion,
        suggestion_title,
        suggestion_confidence,
        suggestion_accept,
        suggestion_accept_available,
        suggestion_note,
        suggestion_tip,
        suggestion_kind,
    ) = suggestion_row(node.suggestion.as_ref(), accepted);

    ScanFlowNode {
        stage: node.id.clone().into(),
        number: node.number.clone().into(),
        label: label.clone().into(),
        sub: node.sub.clone().into(),
        meta: node.meta.clone().into(),
        title: (if node.title.is_empty() {
            node.sub.clone()
        } else {
            node.title.clone()
        })
        .into(),
        word: node.word.clone().into(),
        word_label: node.word_label.clone().into(),
        tone: node.tone.into(),
        state: node.state.into(),
        off: node.off,
        off_reason: node.off_reason.clone().into(),
        shortcut: node
            .off_shortcut
            .as_ref()
            .map(|shortcut| shortcut.label.clone())
            .unwrap_or_else(|| translate("Open Manage shoot"))
            .into(),
        link: link_tone(node).into(),
        first: node.number == "01",
        filter: node.filter.clone().unwrap_or_default().into(),
        filter_title_show: t(
            "Show only the {stage} workers",
            Some(&[("stage", label.clone())]),
            None,
        )
        .into(),
        filter_title_clear: t(
            "Showing {stage} workers. Click to show all.",
            Some(&[("stage", label.clone())]),
            None,
        )
        .into(),
        controls_label: controls_label.into(),
        show_controls,
        pause_label: pause.label.clone().into(),
        pause_action: control_action(pause, "stage_pause").into(),
        pause_available: pause.available,
        pause_paused: pause.args.paused.unwrap_or(false),
        pause_has_paused: pause.args.paused.is_some(),
        pause_title: action_title(&pause.label, &label).into(),
        skip_label: skip.label.clone().into(),
        skip_action: control_action(skip, "stage_skip").into(),
        skip_available: skip.available,
        skip_title: skip.consequence.clone().unwrap_or_default().into(),
        skip_consequence: skip.consequence.clone().unwrap_or_default().into(),
        skip_confirm_label: t("Skip {stage}?", Some(&[("stage", label.clone())]), None).into(),
        rerun_label: rerun.label.clone().into(),
        rerun_action: control_action(rerun, "stage_rerun").into(),
        rerun_available: rerun.available,
        rerun_title: action_title(&rerun.label, &label).into(),
        has_suggestion,
        suggestion_title: suggestion_title.into(),
        suggestion_confidence: suggestion_confidence.into(),
        suggestion_accept: suggestion_accept.into(),
        suggestion_accept_available,
        suggestion_note: suggestion_note.into(),
        suggestion_tip: suggestion_tip.into(),
        suggestion_kind: suggestion_kind.into(),
        card_height: 0.0,
    }
}

/// Wrapped lines `text` needs at the card's inner width (~29 small chars).
fn est_lines(text: &str, cap: usize) -> usize {
    if text.is_empty() {
        return 0;
    }
    ((text.chars().count() + 28) / 29).clamp(1, cap)
}

/// One node's height need, in the card's own rows: fixed head/title/sub/meta
/// slots, then whatever its off-reason, controls and suggestion add.
fn node_height(row: &ScanFlowNode) -> usize {
    // Padding 20 + top row 16 + gaps + title 18 + sub 30 (2 lines) + meta
    // 30 (2 lines): the always-present rows.
    let mut height = 128usize;
    if row.off {
        height += 3 + est_lines(&row.off_reason.to_string(), 3) * 15 + 4 + 28;
    }
    if row.show_controls {
        height += 3 + 28 + 4 + 28;
    }
    if row.has_suggestion {
        height += 6 + est_lines(&row.suggestion_title.to_string(), 2) * 15 + 3 + 15 + 3;
        if row.suggestion_accept_available {
            height += 28 + 3;
        }
        height += est_lines(&row.suggestion_note.to_string(), 2) * 15 + 16;
    }
    height
}

fn rows(surface: &Surface, accepted: bool) -> Vec<ScanFlowNode> {
    let mut out: Vec<ScanFlowNode> = surface
        .nodes
        .iter()
        .map(|node| flow_row(node, accepted))
        .collect();
    // Every card takes the tallest node's height, so the row is one
    // rectangle: no card spills below its neighbours or clips its rows.
    let tallest = out.iter().map(node_height).max().unwrap_or(128);
    for row in &mut out {
        row.card_height = tallest as f32;
    }
    out
}

/// Send one command through the pool and leave a trace on the page for QA.
fn call(app: &App, exec: &Rc<RefCell<Option<Exec>>>, action: &str, args: Value) {
    let trace = format!(
        "{}:{}",
        action,
        args.get("stage")
            .and_then(Value::as_str)
            .or_else(|| args.get("type").and_then(Value::as_str))
            .unwrap_or("")
    );
    app.global::<ScanState>().set_last_action(trace.into());
    if let Some(exec) = exec.borrow().as_ref() {
        exec.call(app, action.to_string(), args, |_, _| {});
    }
}

fn wire(
    app: &App,
    exec: Rc<RefCell<Option<Exec>>>,
    surface: Rc<RefCell<Option<Surface>>>,
    accepted: Rc<Cell<bool>>,
    filter: Rc<RefCell<String>>,
) {
    let weak = app.as_weak();
    {
        let exec = exec.clone();
        app.global::<ScanFlowState>()
            .on_stage_control(move |action, stage, paused, has_paused| {
                let Some(app) = weak.upgrade() else {
                    return;
                };
                let job = app.global::<ScanFlowState>().get_job_id() as i64;
                let mut args = json!({ "jobId": job, "stage": stage.as_str() });
                if has_paused {
                    args["paused"] = json!(paused);
                }
                call(&app, &exec, action.as_str(), args);
            });
    }
    let weak = app.as_weak();
    {
        let exec = exec.clone();
        let accepted = accepted.clone();
        let surface = surface.clone();
        let filter = filter.clone();
        app.global::<ScanFlowState>().on_accept_type(move |kind| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let job = app.global::<ScanFlowState>().get_job_id() as i64;
            let kind = kind.to_string();
            call(
                &app,
                &exec,
                "accept_type_suggestion",
                json!({ "jobId": job, "type": kind }),
            );
            // The engine owns acceptance; the offer is withdrawn for this
            // page as React's refetch withdraws it.
            accepted.set(true);
            let filter_now = filter.borrow().clone();
            let flow = app.global::<ScanFlowState>();
            // Redraw from the surface currently on the page — a live surface
            // the follow loop rebuilt, not the one install captured.
            if let Some(current) = surface.borrow().as_ref() {
                flow.set_nodes(model(rows(current, true)));
            }
            flow.set_filter(filter_now.into());
        });
    }
    let weak = app.as_weak();
    {
        let filter = filter.clone();
        app.global::<ScanFlowState>().on_set_filter(move |stage| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let stage = stage.to_string();
            *filter.borrow_mut() = stage.clone();
            let label = if stage.is_empty() {
                String::new()
            } else {
                let rows = app.global::<ScanFlowState>().get_nodes();
                let word = rows
                    .iter()
                    .find(|row| row.filter == stage)
                    .map(|row| row.label.to_string())
                    .unwrap_or_else(|| stage.clone());
                t("Showing {stage}", Some(&[("stage", word)]), None)
            };
            let flow = app.global::<ScanFlowState>();
            flow.set_filter(stage.clone().into());
            flow.set_filter_label(label.into());
            let scan = app.global::<ScanState>();
            let steps = scan.get_steps();
            for i in 0..steps.row_count() {
                if let Some(mut row) = steps.row_data(i) {
                    let should_select = !row.key.is_empty() && row.key.as_str() == stage.as_str();
                    if row.selected != should_select {
                        row.selected = should_select;
                        steps.set_row_data(i, row);
                    }
                }
            }
            scan.set_last_action(
                if stage.is_empty() {
                    "filter:".to_string()
                } else {
                    format!("filter:{stage}")
                }
                .into(),
            );
        });
    }
    let weak = app.as_weak();
    app.global::<ScanFlowState>().on_open_shoot(move || {
        if let Some(app) = weak.upgrade() {
            app.global::<ScanState>()
                .set_last_action("open-shoot".into());
            crate::open_sheet(&app, "shoot-settings");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize};

    use crate::bridge::{EngineApi, Snapshots};
    use crate::testing::window;
    use crate::AppState;
    use conrod_view::review_types::ReviewPayload;
    use conrod_view::types::PipelineStage;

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

        fn review(&self, _job: i64) -> anyhow::Result<ReviewPayload> {
            Ok(ReviewPayload::default())
        }

        fn snapshots(&self) -> Snapshots {
            Snapshots::default()
        }
    }

    fn page(state: &str) -> (App, Arc<Recorder>, Rc<crate::screens::scan_workers::Ctl>) {
        let app = window();
        app.window().set_size(LogicalSize::new(2200.0, 1400.0));
        app.global::<AppState>().set_page("scan".into());
        let recorder = Arc::new(Recorder::default());
        let exec: Rc<RefCell<Option<Exec>>> =
            Rc::new(RefCell::new(Some(Exec::new(recorder.clone()))));
        crate::screens::scan::install(&app, Some(state), exec.clone(), true);
        install(&app, Some(state), exec.clone(), true);
        let ctl = crate::screens::scan_workers::install(&app, Some(state), exec, true);
        settle(&app);
        (app, recorder, ctl)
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

    fn at_all(app: &App, label: &str) -> Vec<(LogicalPosition, LogicalSize)> {
        settle(app);
        i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label)
            .map(|found| (found.absolute_position(), found.size()))
            .collect()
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

    /// The top bar and the filtered stage header both have a Pause button; the
    /// stage header's is the lower one.
    fn click_bottom_most(app: &App, label: &str) {
        let mut all = at_all(app, label);
        assert!(!all.is_empty(), "no control named {label}");
        all.sort_by(|a, b| {
            a.0.y
                .partial_cmp(&b.0.y)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let (at, size) = *all.last().unwrap();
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

    fn filter_to(
        app: &App,
        ctl: &Rc<crate::screens::scan_workers::Ctl>,
        stage: &str,
    ) {
        app.global::<ScanFlowState>()
            .invoke_set_filter(stage.into());
        ctl.sync(app);
        settle(app);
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

    fn stage(
        id: &str,
        status: &str,
        done: i64,
        total: i64,
        workers: i64,
        busy: i64,
        parked: bool,
        reason: Option<&str>,
    ) -> PipelineStage {
        PipelineStage {
            id: id.into(),
            label: String::new(),
            workers_total: workers,
            workers_busy: busy,
            done,
            total,
            status: Some(status.into()),
            parked: parked.then_some(true),
            failed: reason.map(|_| true),
            reason: reason.map(str::to_string),
            ..Default::default()
        }
    }

    fn surface_with(stages: Vec<PipelineStage>, settings: &Settings) -> Surface {
        let album = fixture_album();
        build_surface(
            &RunSnapshot {
                stages,
                paused: false,
                view_state: None,
            },
            &SurfaceContext {
                settings: Some(settings),
                album: Some(&album),
                job_id: Some(3),
                ..SurfaceContext::default()
            },
        )
    }

    fn all_statuses() -> Surface {
        let stages = vec![
            stage("read", "done", 100, 100, 0, 0, false, None),
            stage("detect", "running", 40, 100, 2, 1, false, None),
            stage(
                "sharpness",
                "failed",
                10,
                100,
                2,
                0,
                false,
                Some("The sharpness model could not be loaded."),
            ),
            stage("identify:ocr", "skipped", 0, 100, 0, 0, false, None),
            stage("identify:decision", "running", 10, 100, 1, 1, true, None),
            stage("identify:vision", "pending", 0, 100, 0, 0, false, None),
            stage("group", "pending", 0, 0, 0, 0, false, None),
            stage("pick", "pending", 0, 0, 0, 0, false, None),
        ];
        surface_with(stages, &fixture_settings())
    }

    #[test]
    fn the_flow_draws_the_stages_in_the_engine_order() {
        let (app, _, _) = page("running-details");
        let flow = app.global::<ScanFlowState>();
        let ids: Vec<String> = flow
            .get_nodes()
            .iter()
            .map(|row| row.stage.to_string())
            .collect();
        let mut expected = conrod_view::surface::flow_order_default();
        expected.retain(|id| id != "done");
        expected.push("done".into());
        assert_eq!(ids, expected, "every stage in wire order, then the finish");
        assert_eq!(flow.get_job_id(), 3);
        assert!(flow
            .get_nodes()
            .iter()
            .all(|row| !row.word_label.is_empty()));
    }

    #[test]
    fn every_flow_card_takes_the_rows_shared_height() {
        let (app, _, _) = page("running-details");
        let nodes = app.global::<ScanFlowState>().get_nodes();
        let heights: Vec<f32> = nodes.iter().map(|row| row.card_height).collect();
        assert!(!heights.is_empty());
        assert!(
            heights.windows(2).all(|pair| pair[0] == pair[1]),
            "all cards one height, got {heights:?}"
        );
        assert!(heights[0] >= 160.0, "the shared height fits controls: {}", heights[0]);
    }

    #[test]
    fn the_six_status_words_all_reach_the_nodes() {
        let (app, _, ctl) = page("running-details");
        show(&app, &all_statuses());
        ctl.sync(&app);
        settle(&app);
        let words: Vec<String> = app
            .global::<ScanFlowState>()
            .get_nodes()
            .iter()
            .map(|row| row.word_label.to_string())
            .collect();
        for word in ["Done", "Running", "Failed", "Paused", "Skipped", "Pending"] {
            assert!(
                words.iter().any(|found| found == word),
                "the status word {word} reaches the nodes: {words:?}"
            );
        }
    }

    #[test]
    fn clicking_a_rail_step_filters_the_stage_header_and_all_workers_clears_it() {
        let (app, _, ctl) = page("running-details");
        click_label(&app, &step_aria(&app, "identify:ocr"));
        ctl.sync(&app);
        let flow = app.global::<ScanFlowState>();
        assert_eq!(flow.get_filter(), "identify:ocr");
        let workers = app.global::<crate::ScanWorkersState>();
        assert!(workers.get_stage_title().contains("04 Reading Numbers (OCR)"), "{}", workers.get_stage_title());
        assert!(workers.get_stage_title().contains("2 Active Workers"), "{}", workers.get_stage_title());
        assert_eq!(workers.get_ocr_cards().row_count(), 2);
        click_label(&app, "All Workers");
        ctl.sync(&app);
        assert_eq!(flow.get_filter(), "");
        assert_eq!(workers.get_ocr_cards().row_count(), 2);
        assert_eq!(workers.get_moment_cards().row_count(), 1);
        assert_eq!(workers.get_vision_cards().row_count(), 2);
    }

    #[test]
    fn pausing_the_running_identify_step_calls_stage_pause_for_that_stage() {
        let (app, recorder, ctl) = page("running-details");
        filter_to(&app, &ctl, "identify:ocr");
        click_bottom_most(&app, "Pause");
        let calls = wait_for(&recorder, "stage_pause");
        let (_, args) = calls
            .iter()
            .find(|(action, _)| action == "stage_pause")
            .expect("the stage header Pause reached the engine");
        assert_eq!(args["stage"], "identify:ocr");
        assert_eq!(args["paused"], true);
        assert_eq!(args["jobId"], 3);
    }

    #[test]
    fn skip_asks_with_its_consequence_and_only_the_confirmation_sends_stage_skip() {
        let (app, recorder, ctl) = page("running-details");
        filter_to(&app, &ctl, "identify:ocr");
        let flow = app.global::<ScanFlowState>();
        let nodes = flow.get_nodes();
        let ocr = nodes
            .iter()
            .find(|row| row.stage == "identify:ocr")
            .expect("the OCR node");
        let consequence = ocr.skip_consequence.to_string();
        let confirm = ocr.skip_confirm_label.to_string();
        assert!(!consequence.is_empty());
        click_label(&app, "Skip");
        assert!(at(&app, &confirm).is_some(), "the dialog is named {confirm}");
        assert!(at(&app, &consequence).is_some(), "the consequence is drawn");
        click_label(&app, "Cancel");
        assert!(at(&app, "Skip this step").is_none());
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            !recorder
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|(action, _)| action == "stage_skip"),
            "Cancel sends nothing"
        );
        click_label(&app, "Skip");
        click_label(&app, "Skip this step");
        let calls = wait_for(&recorder, "stage_skip");
        let (_, args) = calls
            .iter()
            .find(|(action, _)| action == "stage_skip")
            .unwrap_or_else(|| panic!("the confirmation reached the engine; calls {calls:?}"));
        assert_eq!(args["stage"], "identify:ocr");
    }

    #[test]
    fn run_again_is_offered_on_a_finished_step_and_calls_stage_rerun() {
        let (app, recorder, ctl) = page("running-details");
        let surface = surface_with(
            vec![
                stage("read", "done", 100, 100, 0, 0, false, None),
                stage("detect", "done", 100, 100, 0, 0, false, None),
                stage("sharpness", "done", 100, 100, 0, 0, false, None),
                stage("identify:ocr", "done", 100, 100, 0, 0, false, None),
                stage("identify:decision", "done", 100, 100, 0, 0, false, None),
                stage("identify:vision", "done", 100, 100, 0, 0, false, None),
                stage("group", "done", 100, 100, 0, 0, false, None),
                stage("pick", "done", 100, 100, 0, 0, false, None),
            ],
            &fixture_settings(),
        );
        show(&app, &surface);
        filter_to(&app, &ctl, "identify:ocr");
        settle(&app);
        click_label(&app, "Run again");
        let calls = wait_for(&recorder, "stage_rerun");
        let (_, args) = calls
            .iter()
            .find(|(action, _)| action == "stage_rerun")
            .expect("Run again reached the engine");
        assert_eq!(args["stage"], "identify:ocr");
    }

    #[test]
    fn accepting_the_suggestion_calls_the_bridge() {
        let (app, recorder, _) = page("running-details");
        let flow = app.global::<ScanFlowState>();
        flow.invoke_accept_type("motorsport".into());
        let calls = wait_for(&recorder, "accept_type_suggestion");
        let (_, args) = calls
            .iter()
            .find(|(action, _)| action == "accept_type_suggestion")
            .expect("accept_type_suggestion reached the engine");
        assert_eq!(args["type"], "motorsport");
        assert_eq!(args["jobId"], 3);
    }

    #[test]
    fn a_greyed_step_keeps_its_off_reason_and_shortcut_in_the_surface() {
        let (app, _, ctl) = page("running-details");
        let mut settings = fixture_settings();
        settings.insert("use_vlm".to_string(), json!(false));
        show(
            &app,
            &surface_with(
                vec![
                    stage("read", "done", 100, 100, 0, 0, false, None),
                    stage("detect", "running", 40, 100, 2, 1, false, None),
                    stage("identify:ocr", "running", 10, 100, 2, 1, false, None),
                    stage("identify:decision", "running", 5, 100, 1, 1, false, None),
                    stage("identify:vision", "pending", 0, 0, 0, 0, false, None),
                    stage("group", "pending", 0, 0, 0, 0, false, None),
                    stage("pick", "pending", 0, 0, 0, 0, false, None),
                ],
                &settings,
            ),
        );
        filter_to(&app, &ctl, "identify:vision");
        let flow = app.global::<ScanFlowState>();
        let vision = flow
            .get_nodes()
            .iter()
            .find(|row| row.stage == "identify:vision")
            .expect("vision node");
        assert!(vision.off);
        assert!(vision.off_reason.contains("off for this album"), "{}", vision.off_reason);
        assert!(!vision.skip_available);
    }

    #[test]
    fn every_flow_control_carries_a_name() {
        use i_slint_backend_testing::{AccessibleRole, ElementRoot};
        use std::ops::ControlFlow;

        let interactive = [
            AccessibleRole::Button,
            AccessibleRole::Checkbox,
            AccessibleRole::Combobox,
            AccessibleRole::RadioButton,
            AccessibleRole::Slider,
            AccessibleRole::Spinbox,
            AccessibleRole::Switch,
            AccessibleRole::Tab,
            AccessibleRole::TextInput,
        ];
        let (app, _, ctl) = page("running-details");
        for stage in ["", "identify:ocr", "identify:decision", "identify:vision", "group"] {
            filter_to(&app, &ctl, stage);
            let mut unnamed = Vec::new();
            app.root_element().visit_descendants(|element| {
                let Some(role) = element.accessible_role() else {
                    return ControlFlow::<()>::Continue(());
                };
                if !interactive.contains(&role) {
                    return ControlFlow::Continue(());
                }
                let named = element
                    .accessible_label()
                    .is_some_and(|words| !words.trim().is_empty());
                if !named {
                    unnamed.push(format!(
                        "{role:?} at {:.0},{:.0} in {stage:?}",
                        element.absolute_position().x,
                        element.absolute_position().y
                    ));
                }
                ControlFlow::Continue(())
            });
            assert!(unnamed.is_empty(), "controls with no name: {unnamed:#?}");
        }
    }

    #[test]
    fn a_real_run_has_no_fixture_flow_and_follows_live_stages() {
        let app = window();
        app.window().set_size(LogicalSize::new(2200.0, 1400.0));
        app.global::<AppState>().set_page("scan".into());
        let exec: Rc<RefCell<Option<Exec>>> = Rc::new(RefCell::new(None));
        install(&app, None, exec, false);
        settle(&app);
        let flow = app.global::<ScanFlowState>();
        assert_eq!(flow.get_nodes().row_count(), 0);
        assert_eq!(flow.get_job_id(), -1);

        let cell: Rc<RefCell<Option<Surface>>> = Rc::new(RefCell::new(None));
        let accepted = Rc::new(Cell::new(false));
        let fingerprint = Cell::new(0);
        follow_tick(&app, &cell, &accepted, &fingerprint);
        assert_eq!(flow.get_nodes().row_count(), 0);
        assert!(cell.borrow().is_none());

        let live = app.global::<ScanLive>();
        live.set_job_id(7);
        live.set_state("running".into());
        live.set_stage("detect".into());
        live.set_stages(model(vec![
            crate::StageNode {
                id: "read".into(),
                label: "Read".into(),
                model: "".into(),
                device: "".into(),
                workers_total: 6,
                workers_busy: 0,
                queue_len: 0,
                done: 100,
                total: 100,
                errors: 0,
                status: "done".into(),
                error: "".into(),
                skip_consequence: "".into(),
                parked: false,
                rate_per_s: 0.0,
                eta_s: -1.0,
            },
            crate::StageNode {
                id: "detect".into(),
                label: "Detect".into(),
                model: "".into(),
                device: "".into(),
                workers_total: 2,
                workers_busy: 1,
                queue_len: 0,
                done: 25,
                total: 100,
                errors: 0,
                status: "running".into(),
                error: "".into(),
                skip_consequence: "".into(),
                parked: false,
                rate_per_s: 5.0,
                eta_s: -1.0,
            },
        ]));
        drop(live);
        follow_tick(&app, &cell, &accepted, &fingerprint);
        settle(&app);
        assert_eq!(flow.get_job_id(), 7);
        let ids: Vec<String> = flow
            .get_nodes()
            .iter()
            .map(|row| row.stage.to_string())
            .collect();
        assert!(ids.iter().any(|id| id == "detect"), "real stages: {ids:?}");
        assert!(ids.iter().any(|id| id == "read"), "real stages: {ids:?}");
        assert!(cell.borrow().is_some());

        let live = app.global::<ScanLive>();
        live.set_job_id(-1);
        live.set_state("".into());
        drop(live);
        follow_tick(&app, &cell, &accepted, &fingerprint);
        settle(&app);
        assert_eq!(flow.get_nodes().row_count(), 0);
        assert_eq!(flow.get_job_id(), -1);
        assert!(cell.borrow().is_none());
    }

    #[test]
    fn a_live_tick_clears_a_stale_filter_when_its_stage_finishes_or_vanishes() {
        let app = window();
        app.window().set_size(LogicalSize::new(2200.0, 1400.0));
        app.global::<AppState>().set_page("scan".into());
        let exec: Rc<RefCell<Option<Exec>>> = Rc::new(RefCell::new(None));
        install(&app, None, exec, false);
        settle(&app);

        let node = |id: &str, status: &str, done: i32, busy: i32| crate::StageNode {
            id: id.into(),
            label: id.into(),
            model: "".into(),
            device: "".into(),
            workers_total: 2,
            workers_busy: busy,
            queue_len: 0,
            done,
            total: 100,
            errors: 0,
            status: status.into(),
            error: "".into(),
            skip_consequence: "".into(),
            parked: false,
            rate_per_s: 0.0,
            eta_s: -1.0,
        };
        let cell: Rc<RefCell<Option<Surface>>> = Rc::new(RefCell::new(None));
        let accepted = Rc::new(Cell::new(false));
        let fingerprint = Cell::new(0);
        let live = app.global::<ScanLive>();
        live.set_job_id(7);
        live.set_state("running".into());
        live.set_stage("detect".into());
        live.set_stages(model(vec![node("detect", "running", 25, 1)]));
        drop(live);
        follow_tick(&app, &cell, &accepted, &fingerprint);
        settle(&app);

        let flow = app.global::<ScanFlowState>();
        flow.invoke_set_filter("sharpness".into());
        assert_eq!(flow.get_filter(), "sharpness");
        follow_tick(&app, &cell, &accepted, &fingerprint);
        settle(&app);
        assert_eq!(flow.get_filter(), "", "a missing stage clears the filter");

        flow.invoke_set_filter("detect".into());
        assert_eq!(flow.get_filter(), "detect");
        let live = app.global::<ScanLive>();
        live.set_stages(model(vec![node("detect", "done", 100, 0)]));
        drop(live);
        follow_tick(&app, &cell, &accepted, &fingerprint);
        settle(&app);
        assert_eq!(flow.get_filter(), "", "a finished stage clears the filter");
    }

    #[test]
    fn no_slint_string_hardcodes_a_shoot_subject() {
        let source = include_str!("../../ui/panel/scan-flow.slint");
        let mut bad = Vec::new();
        for (number, line) in source.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            let mut rest = code;
            while let Some(start) = rest.find('"') {
                let after = &rest[start + 1..];
                let Some(end) = after.find('"') else {
                    break;
                };
                let words = &after[..end];
                for word in words.split(|ch: char| !ch.is_alphanumeric()) {
                    if matches!(
                        word.to_ascii_lowercase().as_str(),
                        "car" | "cars" | "motorsport" | "vehicle" | "vehicles"
                    ) {
                        bad.push(format!("line {}: {words}", number + 1));
                    }
                }
                rest = &after[end + 1..];
            }
        }
        assert!(
            bad.is_empty(),
            "shoot-subject wording must come from conrod_view subjects:\n{}",
            bad.join("\n")
        );
    }
}
