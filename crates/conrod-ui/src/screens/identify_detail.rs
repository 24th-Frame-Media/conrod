//! The Identify page's Details, lane L48b: one subject's full page, the frame
//! detail host, the decision model's lane and the two-local-model seats.
//!
//! Every word comes from the ported conrod-view modules: `identify_flow`
//! (`display_item`, `hash`, `source_label`, `confidence_percent`,
//! `confidence_tone`, `pretty_reply`, `action_label`, `file_name`), `decider`
//! (`decider_active`, `decider_word`, `percent`, `bar_tone`, `ms_words`),
//! `surface` (`concurrency_view`), `vision` (`vision_lane_words`) and
//! `entry_check` (`entry_confidence`, `vehicle_name`). This module only turns
//! those models into the Slint state and sends a seat change to the engine's
//! `save_settings`.
//!
//! `--state running-details` opens the fold on the newest finished subject,
//! so the page can be snapshotted with its detail, decider lane and seats
//! drawn.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde_json::{json, Value};
use slint::{ComponentHandle, ModelRc, VecModel};

use conrod_view::decider::{bar_tone, decider_active, decider_word, ms_words, percent};
use conrod_view::engine_text::engine_text_str;
use conrod_view::entry_check::vehicle_name;
use conrod_view::i18n::{fmt_number, t, tn};
use conrod_view::identify_flow::{
    action_label, confidence_percent, confidence_tone, display_item, display_path, file_name, hash,
    pretty_reply, source_label,
};
use conrod_view::ingest::{box_role, main_vehicle, role_label, stars_text, verdict_text};
use conrod_view::subjects::VEHICLES;
use conrod_view::surface::concurrency_view;
use conrod_view::types::{DeciderLive, IdentifyItem, IdentifyLive, ScanRecentFrame, Settings};
use conrod_view::vision::vision_lane_words;

use crate::bridge::exec::Exec;
use crate::{
    App, ConcurrencySeatRow, DeciderBarRow, DeciderMomentRow, DetailBoxRow, DetailChipRow,
    DetailDetectionRow, DetailFactRow, DetailTraceRow, IdentifyDetailState, IdentifyState,
};

/// The long edge asked of the detail's big picture.
pub(crate) const DETAIL_PX: u32 = 1200;
/// The long edge asked of the decision model's frame.
pub(crate) const DECIDER_PX: u32 = 640;
/// The picture service's key for the decider's frame: not a detection id, so
/// it can never collide with a subject's.
pub(crate) const DECIDER_PICTURE: i64 = -7;

/// Which card the fold holds, across redraws.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Pick {
    #[default]
    None,
    /// A subject, by detection id.
    Subject(i64),
    /// A frame's page, already filled from the scan's recent strip.
    Frame,
}

struct Ctl {
    exec: Rc<RefCell<Option<Exec>>>,
    settings: Settings,
    vram: Option<Value>,
    pick: Pick,
    /// Decoded detail pictures, by detection id.
    images: HashMap<i64, slint::Image>,
    decider_image: Option<slint::Image>,
}

thread_local! {
    static CTL: RefCell<Option<Ctl>> = const { RefCell::new(None) };
}

fn with_ctl<R>(f: impl FnOnce(&mut Ctl) -> R) -> Option<R> {
    CTL.with(|slot| slot.borrow_mut().as_mut().map(f))
}

fn translate(text: &str) -> String {
    t(text, None, None)
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

// ---- the fixture -------------------------------------------------------

/// The resolved settings the seats are drawn against: both models on this PC,
/// as the AI settings page's own concurrency section would show them.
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
    settings.insert("moments_transport".to_string(), json!("in_process"));
    settings.insert(
        "moments_services".to_string(),
        json!([{ "id": "moments-local", "provider": "in_process", "enabled": true }]),
    );
    settings.insert(
        "vlm_services".to_string(),
        json!([{ "id": "vlm-local", "provider": "ollama", "enabled": true }]),
    );
    settings.insert("identify_vision_workers".to_string(), json!(2));
    settings.insert("identify_decision_workers".to_string(), json!(1));
    settings
}

/// The measured model sizes the engine reports when both models sit on one
/// card: 12 GB, decision 4.8 GB, vision 6 GB, both fit.
fn fixture_vram() -> Value {
    json!({
        "cardBytes": 12.0 * 1073741824.0,
        "decisionBytes": 4.8 * 1073741824.0,
        "visionBytes": 6.0 * 1073741824.0,
        "fitsBoth": true,
        "visionFits": true,
        "decisionFits": true,
        "mode": "concurrent",
    })
}

// ---- install -----------------------------------------------------------

/// Wire the Details controls. `fixture` says a `--state` run draws the mock's
/// settings and VRAM numbers; a live run starts with none and hides the seats
/// until the shell hands the page real ones.
pub fn install(app: &App, exec: Rc<RefCell<Option<Exec>>>, fixture: bool) {
    CTL.with(|slot| {
        *slot.borrow_mut() = Some(Ctl {
            exec,
            settings: if fixture {
                fixture_settings()
            } else {
                Settings::new()
            },
            vram: fixture.then(fixture_vram),
            pick: Pick::None,
            images: HashMap::new(),
            decider_image: None,
        });
    });

    let weak = app.as_weak();
    app.global::<IdentifyDetailState>().on_close(move || {
        if let Some(app) = weak.upgrade() {
            with_ctl(|ctl| ctl.pick = Pick::None);
            let state = app.global::<IdentifyDetailState>();
            state.set_picked("".into());
            app.global::<IdentifyState>()
                .set_last_action("close-detail".into());
        }
    });

    let weak = app.as_weak();
    app.global::<IdentifyDetailState>()
        .on_vision_action_clicked(move |action| {
            if let Some(app) = weak.upgrade() {
                app.global::<IdentifyState>().invoke_vision_action(action);
            }
        });

    let weak = app.as_weak();
    app.global::<IdentifyDetailState>()
        .on_seat_changed(move |key, value| {
            let Some(app) = weak.upgrade() else { return };
            let value = value.round().clamp(1.0, 16.0) as i64;
            let key = key.to_string();
            let exec = with_ctl(|ctl| {
                ctl.settings.insert(key.clone(), json!(value));
                ctl.exec.clone()
            });
            fill_concurrency(&app);
            app.global::<IdentifyState>()
                .set_last_action(format!("seats:{key}:{value}").into());
            if let Some(exec) = exec {
                let exec = exec.borrow();
                if let Some(exec) = exec.as_ref() {
                    exec.call(
                        &app,
                        "save_settings",
                        json!({ key: value }),
                        |_app, _reply| {},
                    );
                }
            }
        });
}

// ---- picking -----------------------------------------------------------

/// The snapshot the page last drew, from `identify`, so a pick by worker can
/// find that worker's subject.
fn shown_live() -> Option<IdentifyLive> {
    crate::screens::identify::shown_live()
}

/// Open one worker's subject.
pub fn pick_worker(app: &App, worker: i64) {
    let Some(live) = shown_live() else { return };
    let id = conrod_view::identify_flow::worker_lanes(Some(&live))
        .into_iter()
        .find(|lane| lane.worker == worker)
        .and_then(|lane| lane.item)
        .map(|item| item.detection_id);
    if let Some(id) = id {
        pick_subject(app, id);
    }
}

/// Open one subject by its detection id (a recent-strip card).
pub fn pick_subject(app: &App, detection_id: i64) {
    let _ = with_ctl(|ctl| ctl.pick = Pick::Subject(detection_id));
    app.global::<IdentifyState>().set_details_open(true);
    if let Some(live) = shown_live() {
        fill_subject(app, &live);
    }
}

/// Fill the frame's page from one finished scan frame and its decoded thumb.
/// The Scan page's recent strip calls it; `image` is the strip's picture at
/// the detail's larger size when it has one.
pub fn show_frame(app: &App, frame: &ScanRecentFrame, image: Option<slint::Image>) {
    let _ = with_ctl(|ctl| ctl.pick = Pick::Frame);
    let state = app.global::<IdentifyDetailState>();
    state.set_picked("frame".into());
    state.set_frame_label(translate("Frame").into());
    state.set_frame_file(frame.file.clone().unwrap_or_default().into());
    state.set_frame_badge(translate("Done").into());
    let verdict = verdict_text(Some(frame.verdict.as_str()), frame.panning.unwrap_or(false));
    state.set_frame_verdict(
        (if verdict.is_empty() {
            translate("Not measured")
        } else {
            verdict.clone()
        })
        .into(),
    );
    let stars = stars_text(frame.stars.map(|stars| stars as f64));
    state.set_frame_stars(
        (if stars.is_empty() {
            "☆☆☆☆☆".to_string()
        } else {
            stars.clone()
        })
        .into(),
    );
    state.set_frame_tone(frame.verdict.clone().into());
    state.set_frame_pill(
        (if frame.verdict.is_empty() {
            translate("unrated")
        } else {
            translate(&frame.verdict)
        })
        .into(),
    );
    state.set_frame_reads(
        match frame.label.as_deref().filter(|label| !label.is_empty()) {
            Some(label) => t(
                "Reads as {subject}",
                Some(&[("subject", label.to_string())]),
                None,
            ),
            None => translate("Not identified"),
        }
        .into(),
    );
    state.set_has_image(image.is_some());
    state.set_image(image.unwrap_or_default());
    state.set_empty(translate("No picture for this frame").into());
    let facts = [
        (
            translate("File"),
            frame
                .file
                .clone()
                .filter(|file| !file.is_empty())
                .unwrap_or_else(|| translate("None")),
        ),
        (
            translate("Verdict"),
            if verdict.is_empty() {
                translate("None")
            } else {
                verdict.clone()
            },
        ),
        (
            translate("Stars"),
            match (stars.is_empty(), frame.stars) {
                (false, Some(count)) => format!("{stars} ({count})"),
                (false, None) => stars.clone(),
                _ => translate("None"),
            },
        ),
        (
            translate("Panning"),
            if frame.panning.unwrap_or(false) {
                translate("Yes")
            } else {
                translate("No")
            },
        ),
        (
            translate("Subject"),
            if frame.subject.is_empty() {
                translate("None")
            } else {
                frame.subject.clone()
            },
        ),
        (
            translate("Reads as"),
            frame
                .label
                .clone()
                .filter(|label| !label.is_empty())
                .unwrap_or_else(|| translate("Not identified")),
        ),
    ]
    .into_iter()
    .map(|(key, value)| DetailFactRow {
        key: key.into(),
        value: value.into(),
    })
    .collect::<Vec<_>>();
    state.set_frame_facts(model(facts));
    let boxes = frame.boxes.clone();
    let main = main_vehicle(&boxes, frame.af);
    state.set_boxes(model(
        boxes
            .iter()
            .enumerate()
            .map(|(i, box_)| DetailBoxRow {
                x1: box_.box_[0].clamp(0.0, 1.0) as f32,
                y1: box_.box_[1].clamp(0.0, 1.0) as f32,
                x2: box_.box_[2].clamp(0.0, 1.0) as f32,
                y2: box_.box_[3].clamp(0.0, 1.0) as f32,
                role: box_role(box_, i, &boxes, frame.af)
                    .unwrap_or_default()
                    .into(),
            })
            .collect::<Vec<_>>(),
    ));
    let detections = boxes
        .iter()
        .enumerate()
        .map(|(i, box_)| {
            let role = box_role(box_, i, &boxes, frame.af);
            DetailDetectionRow {
                label: box_.cls.clone().into(),
                role: role
                    .map(|role| role_label(box_, Some(role), main.by_af))
                    .unwrap_or_default()
                    .into(),
                confidence: format!("{}%", (box_.conf * 100.0).round() as i64).into(),
            }
        })
        .collect::<Vec<_>>();
    state.set_detections(model(detections));
    state.set_detections_empty(translate("No boxes were kept for this frame.").into());
    state.set_autofocus(
        (match frame.af {
            Some(_) if frame.af_kind.as_deref() == Some("grid") => translate(
                "The dashed amber box is the union of the focus cells the camera reported in focus.",
            ),
            Some(_) => translate(
                "The dashed amber box on the picture is where the camera focused.",
            ),
            None => translate("No autofocus area was read for this frame."),
        })
        .into(),
    );
}

/// The subject the fold holds, so the recent strip can draw its ring.
pub fn picked_subject() -> Option<i64> {
    with_ctl(|ctl| match ctl.pick {
        Pick::Subject(id) => Some(id),
        _ => None,
    })
    .flatten()
}

// ---- pictures ----------------------------------------------------------

/// One of the detail's pictures decoded: keep it and show it when it is the
/// subject on screen.
pub(crate) fn picture_landed(app: &App, id: i64, image: slint::Image) {
    with_ctl(|ctl| {
        ctl.images.insert(id, image.clone());
    });
    let state = app.global::<IdentifyDetailState>();
    if state.get_picture_id() as i64 == id {
        state.set_image(image);
        state.set_has_image(true);
    }
}

/// The decision model's frame decoded.
pub(crate) fn decider_picture_landed(app: &App, image: slint::Image) {
    with_ctl(|ctl| ctl.decider_image = Some(image.clone()));
    let state = app.global::<IdentifyDetailState>();
    state.set_decider_image(image);
    state.set_decider_has_image(true);
}

// ---- the fill ----------------------------------------------------------

/// Redraw the Details from one identify snapshot and this album's decider
/// feed. `identify::apply` calls it at the end of every redraw.
pub fn fill(app: &App, live: &IdentifyLive, decider: Option<&DeciderLive>, paused: bool) {
    fill_flow(app, live, decider);
    fill_subject(app, live);
    fill_decider(app, decider, paused);
    fill_concurrency(app);
}

/// The flowchart row at the head of the Details fold: the identify-only
/// nodes (`ingest::identify_nodes`) in the run's order, each with its
/// number, name, one sub line and its state word.
fn fill_flow(app: &App, live: &IdentifyLive, decider: Option<&DeciderLive>) {
    let nodes = conrod_view::ingest::identify_nodes(
        Some(live),
        live.model.as_deref().unwrap_or(""),
        decider,
        None,
        &VEHICLES,
        None,
    );
    let rows: Vec<crate::IdentifyFlowRow> = nodes
        .into_iter()
        .map(|node| crate::IdentifyFlowRow {
            number: node.number.into(),
            label: node.label.into(),
            sub: node.sub.into(),
            state: node.state.into(),
            off: node.off,
        })
        .collect();
    app.global::<IdentifyDetailState>()
        .set_flow_nodes(model(rows));
}

fn caption(item: Option<&IdentifyItem>) -> String {
    item.map(|item| {
        item.path
            .split(['\\', '/'])
            .last()
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| file_name(Some(item)))
    })
    .unwrap_or_default()
}

fn vision_off_reason(live: &IdentifyLive) -> Option<&'static str> {
    let value = live
        .vision_off_reason
        .as_ref()
        .map(|reason| json!({ "vision_off_reason": reason }));
    conrod_view::vision::vision_off_reason(value.as_ref())
}

fn fill_subject(app: &App, live: &IdentifyLive) {
    let Some(pick) = with_ctl(|ctl| ctl.pick) else {
        return;
    };
    let state = app.global::<IdentifyDetailState>();
    let id = match pick {
        Pick::Subject(id) => id,
        Pick::None => {
            state.set_picked("".into());
            return;
        }
        // The frame's card is filled by `show_frame`.
        Pick::Frame => return,
    };
    let item = display_item(Some(live), Some(id));
    let vision_off = vision_off_reason(live);
    let subject = &VEHICLES;
    state.set_picked("subject".into());
    state.set_subject_label(
        t(
            "{subject} being read",
            Some(&[("subject", translate(subject.title))]),
            None,
        )
        .into(),
    );
    let file = caption(item.as_ref());
    state.set_file(file.into());
    state.set_picture_id(
        item.as_ref()
            .map(|item| item.detection_id as i32)
            .unwrap_or(0),
    );
    state.set_picture_path(
        item.as_ref()
            .map(|item| display_path(Some(item)))
            .unwrap_or_default()
            .into(),
    );
    let image = item
        .as_ref()
        .and_then(|item| with_ctl(|ctl| ctl.images.get(&item.detection_id).cloned()).flatten());
    state.set_has_image(image.is_some());
    state.set_image(image.unwrap_or_default());
    state.set_empty(
        t(
            "No picture for this {subject} yet.",
            Some(&[("subject", translate(subject.one))]),
            None,
        )
        .into(),
    );
    state.set_live(
        item.as_ref()
            .map(|item| item.stage != "done")
            .unwrap_or(false)
            && live.state == "running",
    );
    state.set_number(hash(item.as_ref().and_then(|item| item.number.as_deref())).into());
    state.set_source(
        item.as_ref()
            .map(|item| source_label(item.number_source.as_deref()))
            .unwrap_or_default()
            .into(),
    );
    let title = match item.as_ref() {
        Some(item) => {
            let named = vehicle_name(item.make.as_deref(), item.model.as_deref());
            if !named.is_empty() {
                named
            } else if let Some(reason) = vision_off {
                t(vision_lane_words(Some(reason)).title, None, None)
            } else {
                translate(subject.fields.not_read)
            }
        }
        None => t(
            "No {subject} read yet",
            Some(&[("subject", translate(subject.one))]),
            None,
        ),
    };
    state.set_title(title.into());
    let team = item
        .as_ref()
        .and_then(|item| item.team.clone())
        .unwrap_or_default();
    state.set_has_team(!team.is_empty());
    state.set_team(team.into());
    let colour_plate = item
        .as_ref()
        .map(|item| {
            [item.colour.as_deref(), item.plate.as_deref()]
                .into_iter()
                .flatten()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · ")
        })
        .filter(|words| !words.is_empty())
        .unwrap_or_else(|| translate("No colour or plate read"));
    state.set_colour_plate(colour_plate.into());
    let failures = item
        .as_ref()
        .map(|item| {
            item.failures
                .iter()
                .map(|line| engine_text_str(line))
                .collect::<Vec<_>>()
                .join(" · ")
        })
        .unwrap_or_default();
    state.set_has_failures(!failures.is_empty());
    state.set_failures(failures.into());

    let entry_words = item
        .as_ref()
        .filter(|item| !item.number.as_deref().unwrap_or("").is_empty())
        .and_then(|item| match item.entry.as_deref() {
            Some("confirmed") => Some(translate("entry list")),
            Some("not_listed") => Some(translate("not sure")),
            _ => None,
        });
    let conf = item
        .as_ref()
        .filter(|item| !item.number.as_deref().unwrap_or("").is_empty())
        .filter(|_| entry_words.is_none())
        .and_then(|item| confidence_percent(item.number_conf));
    let tone = if item.as_ref().and_then(|item| item.entry.as_deref()) == Some("not_listed") {
        "warn"
    } else {
        confidence_tone(item.as_ref().and_then(|item| item.number_conf))
    };
    state.set_confidence_label(translate("Confidence").into());
    state.set_confidence(
        conf.map(|pct| format!("{pct}%"))
            .or(entry_words)
            .unwrap_or_else(|| translate("None"))
            .into(),
    );
    state.set_confidence_tone(tone.into());
    state.set_has_confidence(true);
    state.set_has_confidence_bar(conf.is_some());
    state.set_confidence_percent(conf.unwrap_or(0) as i32);

    state.set_prompt(
        item.as_ref()
            .and_then(|item| item.prompt.clone())
            .unwrap_or_default()
            .into(),
    );
    let prompt_empty = match item.as_ref() {
        Some(_) => match vision_off {
            Some(reason) => t(vision_lane_words(Some(reason)).why, None, None),
            None => t(
                "No prompt for this {subject}.",
                Some(&[("subject", translate(subject.one))]),
                None,
            ),
        },
        None => translate("Waiting…"),
    };
    state.set_prompt_empty(prompt_empty.into());
    state.set_reply(pretty_reply(item.as_ref().and_then(|item| item.reply.as_ref())).into());
    state.set_reply_empty(
        (if item.is_some() {
            translate("OCR and entry list only")
        } else {
            translate("Waiting…")
        })
        .into(),
    );
    let chips = item
        .as_ref()
        .map(|item| {
            [
                ("no", item.number.clone()),
                ("make", item.make.clone()),
                ("model", item.model.clone()),
                ("team", item.team.clone()),
                ("colour", item.colour.clone()),
                ("plate", item.plate.clone()),
            ]
            .into_iter()
            .filter_map(|(key, value)| {
                let value = value?;
                (!value.trim().is_empty()).then(|| DetailChipRow {
                    key: key.into(),
                    value: value.into(),
                })
            })
            .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    state.set_chips(model(chips));
    let tags = item
        .as_ref()
        .map(|item| {
            item.action
                .iter()
                .map(|tag| action_label(Some(tag)).into())
                .collect::<Vec<slint::SharedString>>()
        })
        .unwrap_or_default();
    state.set_action_tags(model(tags));
    let trace = item
        .as_ref()
        .map(|item| {
            item.trace
                .iter()
                .enumerate()
                .map(|(i, line)| DetailTraceRow {
                    number: format!("{:02}", i + 1).into(),
                    line: line.clone().into(),
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    state.set_trace(model(trace));
    state.set_trace_empty(translate("No trace yet").into());
    let action = vision_off.and_then(|reason| vision_lane_words(Some(reason)).action);
    state.set_vision_action(
        action
            .map(|action| translate(action.label))
            .unwrap_or_default()
            .into(),
    );
    state.set_vision_action_id(
        action
            .map(|action| action.id.to_string())
            .unwrap_or_default()
            .into(),
    );
}

fn fill_decider(app: &App, decider: Option<&DeciderLive>, paused: bool) {
    let state = app.global::<IdentifyDetailState>();
    let Some(live) = decider else {
        state.set_decider_visible(false);
        return;
    };
    state.set_decider_visible(decider_active(Some(live)));
    let current = live.current.as_ref();
    let last = live.recent.first();
    let busy = live.busy > 0
        || live.state == "loading"
        || current.map(|current| !current.queued).unwrap_or(false);
    let unavailable = ["off", "not_installed", "installing", "no_gpu", "no_vram"]
        .contains(&live.state.as_str())
        && !busy
        && last.is_none();
    let is_paused = paused && !unavailable;
    let shown_label = current
        .map(|current| current.label.clone())
        .or_else(|| last.map(|last| last.label.clone()))
        .unwrap_or_default();
    state.set_decider_stage(
        (if is_paused {
            translate("paused")
        } else if busy {
            if live.state == "loading" {
                translate("loading")
            } else {
                translate("deciding")
            }
        } else {
            decider_word(&live.state)
        })
        .into(),
    );
    state.set_decider_tone(
        (if is_paused {
            "paused"
        } else if busy {
            "busy"
        } else {
            "idle"
        })
        .into(),
    );
    state.set_decider_busy(busy);
    state.set_decider_dot(busy && !is_paused);
    state.set_decider_has_image(false);
    state.set_decider_image(slint::Image::default());
    if let Some(image) = with_ctl(|ctl| ctl.decider_image.clone()).flatten() {
        state.set_decider_image(image);
        state.set_decider_has_image(true);
    }
    let shown_thumb = current
        .and_then(|current| current.thumb.clone())
        .filter(|thumb| !thumb.is_empty())
        .or_else(|| {
            last.and_then(|last| last.thumb.clone())
                .filter(|thumb| !thumb.is_empty())
        })
        .unwrap_or_default();
    state.set_decider_picture_path(shown_thumb.into());
    state.set_decider_empty(
        (if unavailable {
            engine_text_str(&live.message)
        } else if live.state == "loading" {
            translate("Loading the model onto the GPU…")
        } else {
            translate("Waiting for a frame…")
        })
        .into(),
    );
    state.set_decider_file(
        shown_label
            .split(['\\', '/'])
            .last()
            .unwrap_or(&shown_label)
            .to_string()
            .into(),
    );
    state.set_decider_row_word(decider_word(&live.state).into());
    state.set_decider_row_rate(
        (match live.avg_ms {
            Some(ms) if ms > 0.0 => t(
                "{time} / frame",
                Some(&[("time", ms_words(Some(ms)))]),
                None,
            ),
            _ => translate("no frame yet"),
        })
        .into(),
    );
    let row_last = match last {
        Some(last) => match last.says.first() {
            Some(said) => format!("{}: {} {}", said.text, said.label, percent(said.p)),
            None => tn(
                "{n} frame judged",
                "{n} frames judged",
                live.done as f64,
                Some(&[("n", fmt_number(live.done as f64))]),
                None,
            ),
        },
        None => engine_text_str(&live.message),
    };
    state.set_decider_row_last(row_last.into());
    state.set_decider_frames(fmt_number(live.done as f64).into());
    state.set_decider_failed(fmt_number(live.errors as f64).into());
    state.set_decider_failed_bad(live.errors > 0);
    state.set_decider_per_frame(
        (match live.avg_ms {
            Some(ms) if ms > 0.0 => ms_words(Some(ms)),
            _ => "-".to_string(),
        })
        .into(),
    );
    let mut gpu = format!("{}/{}", live.busy, live.capacity);
    if live.queued > 0 {
        gpu.push_str(&format!(" +{}", live.queued));
    }
    state.set_decider_gpu(gpu.into());

    let asking = current
        .map(|current| current.asking.clone())
        .unwrap_or_default();
    let says = last.map(|last| last.says.clone()).unwrap_or_default();
    let answered: Vec<String> = says.iter().map(|said| said.id.clone()).collect();
    let pending: Vec<_> = asking
        .iter()
        .filter(|ask| !answered.contains(&ask.id))
        .collect();
    state.set_decider_check_count(
        (if asking.is_empty() {
            String::new()
        } else {
            tn(
                "{n} check",
                "{n} checks",
                asking.len() as f64,
                Some(&[("n", fmt_number(asking.len() as f64))]),
                None,
            )
        })
        .into(),
    );
    let mut moments: Vec<DeciderMomentRow> = Vec::new();
    for said in &says {
        let tone = bar_tone(said.p);
        moments.push(DeciderMomentRow {
            question: said.text.clone().into(),
            pick: format!("{} {}", said.label, percent(said.p)).into(),
            tone: tone.into(),
            pending: false,
            bars: model(
                said.bars
                    .iter()
                    .map(|bar| DeciderBarRow {
                        label: bar.label.clone().into(),
                        percent: (bar.probability.clamp(0.0, 1.0) * 100.0).round() as i32,
                        top: bar.label == said.label,
                        tone: tone.into(),
                    })
                    .collect(),
            ),
        });
    }
    for ask in &pending {
        moments.push(DeciderMomentRow {
            question: ask.text.clone().into(),
            pick: translate("deciding…").into(),
            tone: "none".into(),
            pending: true,
            bars: model(Vec::<DeciderBarRow>::new()),
        });
    }
    state.set_decider_moments(model(moments));
    state.set_decider_moments_empty(
        (if unavailable {
            engine_text_str(&live.message)
        } else if busy {
            translate("Deciding…")
        } else {
            translate("Waiting for the first frame…")
        })
        .into(),
    );
    state.set_decider_last_failed(last.map(|last| !last.ok).unwrap_or(false));
    let mut foot = [live.model.clone(), live.device.clone()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    if foot.is_empty() {
        foot = translate("Decision model");
    }
    if let Some(last) = last {
        if last.ms > 0.0 {
            foot.push_str(&format!(
                " · {}",
                t(
                    "{time} · {tokens} tokens",
                    Some(&[
                        ("time", ms_words(Some(last.ms))),
                        ("tokens", fmt_number(last.tokens as f64)),
                    ]),
                    None,
                )
            ));
        }
    }
    state.set_decider_foot(foot.into());
}

fn fill_concurrency(app: &App) {
    let Some((settings, vram)) = with_ctl(|ctl| (ctl.settings.clone(), ctl.vram.clone())) else {
        return;
    };
    let view = concurrency_view(vram.as_ref(), Some(&settings));
    let numbers = view.vram.numbers.clone();
    let state = app.global::<IdentifyDetailState>();
    state.set_concurrency_visible(view.visible || view.vram.show_warning);
    state.set_concurrency_warning(view.vram.show_warning);
    state.set_concurrency_warning_title(view.vram.warning.clone().into());
    state.set_concurrency_serial(view.vram.serial_explanation.clone().into());
    let numbers_line = if view.vram.show_warning {
        t(
            "Card {card} · Decision {decision} · Vision {vision} · together {sum}",
            Some(&[
                ("card", numbers.card.clone().unwrap_or_else(|| "?".into())),
                (
                    "decision",
                    numbers.decision.clone().unwrap_or_else(|| "?".into()),
                ),
                (
                    "vision",
                    numbers.vision.clone().unwrap_or_else(|| "?".into()),
                ),
                ("sum", numbers.sum.clone().unwrap_or_else(|| "?".into())),
            ]),
            None,
        )
    } else if view.vram.present {
        t(
            "Card {card} · Decision {decision} · Vision {vision} · both fit",
            Some(&[
                ("card", numbers.card.clone().unwrap_or_else(|| "?".into())),
                (
                    "decision",
                    numbers.decision.clone().unwrap_or_else(|| "?".into()),
                ),
                (
                    "vision",
                    numbers.vision.clone().unwrap_or_else(|| "?".into()),
                ),
            ]),
            None,
        )
    } else {
        String::new()
    };
    state.set_concurrency_numbers(numbers_line.into());
    state.set_seats_visible(view.visible);
    let seats = if view.visible {
        vec![
            ConcurrencySeatRow {
                key: view.seats.decision_key.into(),
                label: translate("Decision workers").into(),
                hint: translate("Seats for the decision stage").into(),
                value: view.seats.decision.clamp(1, 16) as i32,
            },
            ConcurrencySeatRow {
                key: view.seats.vision_key.into(),
                label: translate("Vision workers").into(),
                hint: translate("Seats for the vision stage").into(),
                value: view.seats.vision.clamp(1, 16) as i32,
            },
        ]
    } else {
        Vec::new()
    };
    state.set_seats(model(seats));
    state.set_seats_empty(translate("Worker seats appear when both models run locally.").into());
    state.set_concurrency_mode(
        (!view.vram.show_warning)
            .then(|| view.explanation.clone())
            .unwrap_or_default()
            .into(),
    );
}
