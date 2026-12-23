// SPDX-License-Identifier: GPL-3.0-or-later

//! The Review toolbar and stepper (`--page review`), split lane L40a.
//!
//! `ui/panel/review-top.slint` draws what this fills: the view switch, the
//! album title and its sub line, the pipeline stepper and its menu, the
//! search, the group and order pickers, the thumbnail size, the primary split
//! and the Shoot menu (`Review.tsx:1059-1132`, items at `:866-1054`).
//!
//! Every word is computed here through the ported conrod-view modules:
//! `workflow` for the steps and the workflow picker, `identify` for the three
//! counts and the action labels, `rerun` for a stage rerun, `apply` for the
//! note, `preset_policy`/`wizard` for the shoot type and its lanes,
//! `subjects` for the album's own noun, `stacks` and `decisions` for the burst
//! counts, and `facets` for whether the album browses by vehicle. The Slint
//! tree only lays those strings out.
//!
//! Boundaries: the decide strip and the filter sections under the bar are
//! L40b (their region stays empty), the grid body is L41's, the sheets are
//! L44's. A menu that asks for a sheet calls `crate::open_sheet`.
//!
//! Two React surfaces are drawn here because their owner has not landed:
//! React's `window.confirm`/`window.prompt` for the album resets and the
//! rename (L60 owns a native confirm/prompt sheet), and the two remembered
//! flags (`conrod.autoAdvance`, `conrod.crossStacks`), whose store is main's.
//! Both are listed under Open in the lane's report.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use conrod_view::apply::{apply_line, ApplyLineInput};
use conrod_view::decisions::reviewed_stacks;
use conrod_view::i18n::{fmt_number, t, tn};
use conrod_view::identify::{
    everything_count, has_readings, identify_action_label, identify_scope_of, keeper_count,
};
use conrod_view::preset_policy;
use conrod_view::rerun::{
    any_rerun_running, rerun_hint, rerun_label, rerun_started_text, running_rerun, RERUN_STAGES,
};
use conrod_view::review::{self, ReviewFrameFacts};
use conrod_view::review_types::ReviewDetection;
use conrod_view::stacks;
use conrod_view::subjects::{subject_words, SubjectWords};
use conrod_view::types::{Review, ReviewFrame};
use conrod_view::wizard::WIZARD_GROUPS;
use conrod_view::workflow::{
    pipeline_steps, workflow_includes_cull, workflow_includes_identify, workflow_label,
    workflow_mode_of, PipelineState, WORKFLOW_OPTIONS,
};
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::bridge::api::Api;
use crate::prefs::Prefs;
use crate::EngineApi;
use crate::{App, ReviewBodyState, ReviewMenuRow, ReviewStepSeg, ReviewTopState, Shell, Status};

/// What the primary split button does when its main half is pressed. React
/// picks one of the five by the album's state (`Review.tsx:838-864`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Primary {
    Cull,
    Identify,
    Accept,
    Export,
}

/// The album and the bar's own choices, shared by the Slint callbacks.
struct State {
    job: Value,
    settings: Value,
    review: Review,
    /// The detections by frame, the shape `identify`'s counts read.
    dets: HashMap<i64, Vec<ReviewDetection>>,
    facts: HashMap<i64, ReviewFrameFacts>,
    keepers: HashSet<i64>,
    grouping: String,
    sort: String,
    search: String,
    cell: usize,
    /// React's `useLocalFlag` pair (`Review.tsx:215-216`).
    auto_advance: bool,
    cross_stacks: bool,
    /// The reset waiting for its confirmation; "" for none.
    reset: String,
    last_action: String,
}

/// The Review bar's controller.
pub struct ReviewCtl {
    app: slint::Weak<App>,
    engine: Arc<dyn EngineApi>,
    api: Api,
    /// The album on show: follows the Review body's switch (one shared
    /// `Shell.job` path for the page), not only the job read at install.
    album: std::cell::Cell<i64>,
    state: RefCell<State>,
    /// The prefs file, for the burst cell size (`conrod.cell.bursts`): the
    /// slider reads it at install and writes it on every step, so the size
    /// survives a restart and stays in step with Settings and `+`/`-`.
    prefs: Option<Rc<RefCell<Prefs>>>,
}

thread_local! {
    /// The installed bar, so the Review body can hand an album switch (and
    /// the payload it already read) over without a second callback owner or
    /// another engine query.
    static LIVE: RefCell<Option<std::rc::Weak<ReviewCtl>>> =
        const { RefCell::new(None) };
}

fn live() -> Option<Rc<ReviewCtl>> {
    LIVE.with(|live| live.borrow().as_ref().and_then(|weak| weak.upgrade()))
}

/// The stored burst cell's index (React's `cellIndex(cell)`), or the
/// default step when no prefs were handed over.
fn stored_cell(prefs: &Option<Rc<RefCell<Prefs>>>) -> usize {
    let default = conrod_view::layout::cell_index("bursts", conrod_view::layout::DEFAULT_CELL_BURSTS);
    prefs.as_ref().map_or(default, |prefs| {
        conrod_view::layout::cell_index("bursts", prefs.borrow().cell("bursts"))
    })
}

// ---- the album's own values ----------------------------------------------

fn album_own(state: &State, key: &str) -> Option<Value> {
    state
        .job
        .get("settings_json")
        .and_then(Value::as_str)
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|value| value.get(key).cloned())
}

/// React's `albumSetting`: the album's own value, else the global one.
fn album_value(state: &State, key: &str) -> Option<Value> {
    album_own(state, key).or_else(|| state.settings.get(key).cloned())
}

fn album_str(state: &State, key: &str) -> Option<String> {
    album_value(state, key).and_then(|value| value.as_str().map(str::to_string))
}

fn album_flag(state: &State, key: &str) -> Option<bool> {
    album_value(state, key).and_then(|value| value.as_bool())
}

fn job_str(state: &State, key: &str) -> String {
    state
        .job
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn job_count(state: &State, key: &str) -> i64 {
    state.job.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn count(n: i64) -> String {
    fmt_number(n as f64)
}

fn preset_of(state: &State) -> String {
    album_str(state, "scan_profile")
        .or_else(|| {
            state
                .settings
                .get("scan_profile")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| "motorsport".to_string())
}

/// The album's resolved lanes, from the shoot type and its own overrides.
fn lanes_of(state: &State) -> conrod_core::profile::Lanes {
    let preset = preset_of(state);
    let summary = preset_policy::default_summary(Some(&preset));
    let overrides = album_own(state, "overrides");
    let user = state.settings.get("user_defaults").cloned();
    preset_policy::lanes_of(&summary, overrides.as_ref(), user.as_ref())
}

/// React's `profileLabel` (`types.ts:517-525`): a group's own title, or
/// "Group · type" for one of its choices. The wizard's `shoot_type_label`
/// names a group "... · general", which is the picker's wording, not the
/// toolbar's; a port of `profileLabel` itself is still a G1 follow-up.
fn profile_label(preset: &str) -> String {
    for group in WIZARD_GROUPS.iter() {
        if group.id == preset {
            return t(group.title, None, None);
        }
        if let Some(choice) = group.choices.iter().find(|choice| choice.id == preset) {
            return t(
                "{group} · {type}",
                Some(&[
                    ("group", t(group.title, None, None)),
                    ("type", t(choice.title, None, None)),
                ]),
                None,
            );
        }
    }
    preset.to_string()
}

fn subject_of(state: &State) -> &'static SubjectWords {
    let lanes = lanes_of(state);
    subject_words(Some(&lanes))
}

/// Whether this album browses by vehicle: the shipped `facetsFor` test, read
/// from the same surfaced lanes (`Review.tsx:374`).
fn vehicle_browse(state: &State) -> bool {
    let lanes = lanes_of(state);
    lanes.numbers || lanes.plates || lanes.make_model
}

fn status_of(state: &State) -> String {
    job_str(state, "status")
}

fn scanning(state: &State) -> bool {
    status_of(state) == "scanning"
}

fn identifying(state: &State) -> bool {
    status_of(state) == "identifying"
}

fn busy(state: &State) -> bool {
    scanning(state) || identifying(state)
}

fn workflow_of(state: &State) -> &'static str {
    let value = album_str(state, "workflow_mode");
    workflow_mode_of(value.as_deref())
}

fn scope_of(state: &State) -> &'static str {
    let value = album_str(state, "identify_scope");
    identify_scope_of(value.as_deref())
}

fn has_read(state: &State) -> bool {
    has_readings(&state.review.frames, Some(&state.dets))
}

fn keeper_eligible(state: &State) -> i64 {
    keeper_count(&state.review.frames, Some(&state.dets), &state.keepers)
}

fn everything_eligible(state: &State) -> i64 {
    everything_count(&state.review.frames, Some(&state.dets))
}

fn scope_eligible(state: &State) -> i64 {
    if scope_of(state) == "everything" {
        everything_eligible(state)
    } else {
        keeper_eligible(state)
    }
}

/// Frames the scan has not measured yet (`Review.tsx:709`).
fn pending(state: &State) -> i64 {
    state
        .review
        .frames
        .iter()
        .filter(|frame| {
            frame.status != "error"
                && frame.status != "done"
                && !state
                    .facts
                    .get(&frame.id)
                    .map(|fact| fact.cull.is_some())
                    .unwrap_or(false)
        })
        .count() as i64
}

fn scanned(state: &State) -> bool {
    job_count(state, "total") > 0
        && job_count(state, "done") >= job_count(state, "total")
        && !scanning(state)
}

/// React's `decisionOf` (`stacks.mjs:9-14`). `conrod-view` has no per-frame
/// port of it yet; the four lines live here until it does.
fn undecided(frame: &ReviewFrame, facts: &HashMap<i64, ReviewFrameFacts>) -> bool {
    conrod_view::stacks::decision_of(frame, facts.get(&frame.id)) == "undecided"
}

// ---- the primary action ---------------------------------------------------

/// The five states, in React's order (`Review.tsx:838-864`). The last field is
/// whether the button may be pressed.
fn primary_of(state: &State) -> (Primary, String, String, bool) {
    let workflow = workflow_of(state);
    let scope = scope_of(state);
    let eligible = scope_eligible(state);
    let read = has_read(state);
    let subject = subject_of(state);
    if !busy(state) && pending(state) > 0 && workflow_includes_cull(Some(workflow)) {
        return (
            Primary::Cull,
            t(
                "Suggest culls ({count})",
                Some(&[("count", count(pending(state)))]),
                None,
            ),
            t(
                "Check sharpness and suggest keepers for the photos not yet decided",
                None,
                None,
            ),
            true,
        );
    }
    if identifying(state) {
        return (
            Primary::Identify,
            t("Identifying…", None, None),
            t("Identification is currently running", None, None),
            false,
        );
    }
    if !busy(state) && eligible > 0 && workflow_includes_identify(Some(workflow)) {
        let tip = if read {
            tn(
                "{n} subject found since this album was identified; read only those",
                "{n} subjects found since this album was identified; read only those",
                eligible as f64,
                Some(&[("n", count(eligible))]),
                None,
            )
        } else if scope == "everything" {
            t(
                "Read {fields} on every subject, culled frames included",
                Some(&[("fields", t(subject.fields.read_data, None, None))]),
                None,
            )
        } else {
            t(
                "Read {fields} on the keeper you picked, or the suggested one",
                Some(&[("fields", t(subject.fields.read_data, None, None))]),
                None,
            )
        };
        return (
            Primary::Identify,
            t(
                "Identify {count}",
                Some(&[("count", count(eligible))]),
                None,
            ),
            tip,
            true,
        );
    }
    let unreviewed = state
        .review
        .detections
        .iter()
        .any(|detection| detection.reviewed == 0);
    if !identifying(state) && workflow_includes_identify(Some(workflow)) && unreviewed {
        return (
            Primary::Accept,
            t("Accept all", None, None),
            t("Accept everything Conrod found and read", None, None),
            true,
        );
    }
    (
        Primary::Export,
        t("Export", None, None),
        t(
            "Write stars, labels and {subject} details to XMP sidecars",
            Some(&[("subject", t(subject.one, None, None))]),
            None,
        ),
        true,
    )
}

// ---- menu rows ------------------------------------------------------------

/// One menu row, in the shape `ReviewMenuRow` takes.
fn row(
    kind: &str,
    label: impl Into<slint::SharedString>,
    hint: impl Into<slint::SharedString>,
    badge: impl Into<slint::SharedString>,
    checked: bool,
    enabled: bool,
    danger: bool,
    id: &str,
) -> ReviewMenuRow {
    ReviewMenuRow {
        kind: kind.into(),
        label: label.into(),
        hint: hint.into(),
        badge: badge.into(),
        checked,
        enabled,
        danger,
        id: id.into(),
    }
}

fn header(label: impl Into<slint::SharedString>) -> ReviewMenuRow {
    row("header", label, "", "", false, true, false, "")
}

fn divider() -> ReviewMenuRow {
    row("divider", "", "", "", false, true, false, "")
}

fn item(
    id: &str,
    label: impl Into<slint::SharedString>,
    hint: impl Into<slint::SharedString>,
    badge: impl Into<slint::SharedString>,
    enabled: bool,
    danger: bool,
) -> ReviewMenuRow {
    row("item", label, hint, badge, false, enabled, danger, id)
}

fn choice(
    kind: &str,
    id: &str,
    label: impl Into<slint::SharedString>,
    hint: impl Into<slint::SharedString>,
    checked: bool,
) -> ReviewMenuRow {
    row(kind, label, hint, "", checked, true, false, id)
}

/// The words under a workflow choice in the stepper's menu: one line each, so
/// they fit the menu. The pickers elsewhere keep the longer sentences.
fn workflow_menu_hint(id: &str) -> String {
    t(
        match id {
            "both" => "Cull soft frames, then read the keepers",
            "cull" => "Cull soft frames; nothing is read",
            _ => "Read every subject; no automatic culls",
        },
        None,
        None,
    )
}

/// The status line over the stepper's menu: what the marks have done to the
/// files.
fn step_status(state: &State) -> String {
    apply_line(&ApplyLineInput {
        auto_apply: album_flag(state, "auto_apply"),
        status: Some(status_of(state)),
        pick_label: album_str(state, "pick_label"),
    })
}

/// Whether the album's job row lists this identify stage as one it does not
/// run (`ocr`, `decision`, `vision`; the engine writes them as
/// `identify:ocr` and so on).
fn stage_off(state: &State, stage: &str) -> bool {
    state
        .job
        .get("identify_off")
        .and_then(Value::as_array)
        .is_some_and(|off| {
            off.iter().filter_map(Value::as_str).any(|key| {
                key == stage || key.strip_prefix("identify:") == Some(stage)
            })
        })
}

/// A rule between two groups of rows, never leading the menu.
fn rule(rows: &mut Vec<ReviewMenuRow>) {
    if !rows.is_empty() {
        rows.push(divider());
    }
}

/// The stepper's menu (`Review.tsx:950-973`). `operations` is the shell's
/// live operation list: a running stage rerun blocks the next one
/// (`rerunBusy` in React).
fn step_items(state: &State, operations: &[String]) -> Vec<ReviewMenuRow> {
    let workflow = workflow_of(state);
    let read = has_read(state);
    let new_to_read = keeper_eligible(state);
    let stale = album_flag(state, "native_identify_stale").unwrap_or(false);
    let subject = subject_of(state);
    let mut rows = Vec::new();
    if identifying(state) {
        rows.push(item(
            "watch_identify",
            t("Watch identification", None, None),
            t("Watch Conrod read this album", None, None),
            "",
            true,
            false,
        ));
    }
    if read && !identifying(state) && (new_to_read > 0 || stale) {
        let mut words = Vec::new();
        if new_to_read > 0 {
            words.push(t(
                "{count} new {subjects} to read",
                Some(&[
                    ("count", count(new_to_read)),
                    (
                        "subjects",
                        t(
                            if new_to_read == 1 {
                                subject.one
                            } else {
                                subject.many
                            },
                            None,
                            None,
                        ),
                    ),
                ]),
                None,
            ));
        }
        if stale {
            words.push(t("reader settings changed", None, None));
        }
        rule(&mut rows);
        rows.push(header(words.join(" · ")));
        if new_to_read > 0 {
            rows.push(item(
                "identify_new",
                t("Identify new only", None, None),
                "",
                "",
                true,
                false,
            ));
        }
        rows.push(item(
            "skip_new",
            t("Skip", None, None),
            t("Keep what is on disk as it stands", None, None),
            "",
            true,
            false,
        ));
    }
    rule(&mut rows);
    rows.push(header(t("Workflow", None, None)));
    for option in WORKFLOW_OPTIONS {
        rows.push(choice(
            "radio",
            &format!("workflow_{}", option.id),
            t(option.label, None, None),
            workflow_menu_hint(option.id),
            workflow == option.id,
        ));
    }
    let rerun = rerun_items(state, operations);
    if !rerun.is_empty() {
        rule(&mut rows);
        rows.push(header(t("Run one step again", None, None)));
        rows.extend(rerun);
    }
    rows
}

/// The stages this album has actually run (`Review.tsx:770-790`).
fn rerun_items(state: &State, operations: &[String]) -> Vec<ReviewMenuRow> {
    let workflow = workflow_of(state);
    let preset = preset_of(state);
    let summary = preset_policy::default_summary(Some(&preset));
    let moments = preset_policy::is_on(&summary, "moments_detect");
    let vehicles = vehicle_browse(state);
    let has_detections = !state.review.detections.is_empty();
    let scan_done = scanned(state);
    // React's `rerunBusy`: this album's work, or any stage rerun anywhere.
    let stopped = busy(state) || any_rerun_running(Some(operations));
    let subject = subject_of(state);
    let mut rows = Vec::new();
    for stage in RERUN_STAGES {
        let offered = match stage {
            "detect" | "rate" | "pick" => scan_done,
            "identify" => workflow_includes_identify(Some(workflow)) && has_detections,
            "moments" => moments,
            _ => false,
        };
        if !offered {
            continue;
        }
        // A stage the album switched off cannot run again: the row says why
        // where its description would be.
        let reason = match stage {
            "identify"
                if stage_off(state, "ocr") && stage_off(state, "decision") && stage_off(state, "vision") =>
            {
                Some(t("OCR, Decision and Vision are off", None, None))
            }
            "moments" if stage_off(state, "decision") => Some(t("Decision is off", None, None)),
            _ => None,
        };
        rows.push(item(
            &format!("rerun_{stage}"),
            rerun_label(Some(stage), vehicles),
            reason.clone().unwrap_or_else(|| rerun_hint(Some(stage))),
            "",
            !stopped && reason.is_none(),
            false,
        ));
    }
    if !rows.is_empty() {
        rows.push(divider());
        rows.push(item(
            "group",
            t(
                "Regroup {subjects}",
                Some(&[("subjects", t(subject_words(None).many, None, None))]),
                None,
            ),
            t(
                "Group the same {subjects} across bursts",
                Some(&[("subjects", t(subject.many, None, None))]),
                None,
            ),
            "",
            !stopped,
            false,
        ));
    }
    rows
}

/// The primary split's menu (`Review.tsx:866-927`).
fn action_items(state: &State) -> Vec<ReviewMenuRow> {
    let workflow = workflow_of(state);
    let keepers = keeper_eligible(state);
    let everything = everything_eligible(state);
    let eligible = scope_eligible(state);
    let read = has_read(state);
    let subject = subject_of(state);
    let stopped = busy(state);
    let working = identifying(state);
    let mut rows = Vec::new();
    if workflow_includes_cull(Some(workflow)) {
        let n = pending(state);
        rows.push(item(
            "cull",
            t("Suggest culls", None, None),
            t(
                "Check sharpness and keepers again for the photos not yet decided",
                None,
                None,
            ),
            if n > 0 { count(n) } else { String::new() },
            !stopped && n > 0,
            false,
        ));
    }
    if workflow_includes_identify(Some(workflow)) {
        rows.push(item(
            "identify_keepers",
            identify_action_label(Some("keepers"), keepers as f64),
            t(
                "Read plates, numbers and the {subject} on your keeper, or the suggested one",
                Some(&[("subject", t(subject.one, None, None))]),
                None,
            ),
            if keepers > 0 {
                count(keepers)
            } else {
                String::new()
            },
            !stopped && !working && keepers > 0,
            false,
        ));
        rows.push(item(
            "identify_everything",
            identify_action_label(Some("everything"), everything as f64),
            t(
                "Read every subject, culled frames included; bystanders skipped",
                None,
                None,
            ),
            if everything > 0 {
                count(everything)
            } else {
                String::new()
            },
            !stopped && !working && everything > 0,
            false,
        ));
        rows.push(item(
            "skip_identify",
            t("Skip identify", None, None),
            t(
                "Accept what is on disk as it stands and go to Review; nothing is read",
                None,
                None,
            ),
            if eligible > 0 {
                count(eligible)
            } else {
                String::new()
            },
            !stopped && !working && read && eligible > 0,
            false,
        ));
        let readable = state.review.detections.iter().any(|detection| {
            detection.number.is_some()
                || detection.plate.is_some()
                || detection
                    .attributes
                    .as_deref()
                    .map(|text| !text.is_empty() && text != "{}")
                    .unwrap_or(false)
        });
        rows.push(item(
            "identified",
            t("Identifications…", None, None),
            t(
                "See what was read on each photo, and accept it one by one",
                None,
                None,
            ),
            "",
            readable,
            false,
        ));
        let unreviewed = state
            .review
            .detections
            .iter()
            .any(|detection| detection.reviewed == 0);
        rows.push(item(
            "accept_all",
            t("Accept all identifications", None, None),
            t(
                "Accept everything found in this album that you have not checked",
                None,
                None,
            ),
            "",
            unreviewed,
            false,
        ));
    }
    rows.push(item(
        "write",
        t("Export…", None, None),
        t(
            "Review what leaves Conrod, then write XMP sidecars",
            None,
            None,
        ),
        "",
        true,
        false,
    ));
    rows.push(item(
        "dry_run",
        t("Preview what would be written", None, None),
        t(
            "List what would be written without touching files on disk",
            None,
            None,
        ),
        "",
        true,
        false,
    ));
    rows
}

/// The Shoot menu (`Review.tsx:976-1054`).
fn manage_items(state: &State) -> Vec<ReviewMenuRow> {
    let profile = profile_label(&preset_of(state));
    vec![
        item(
            "shoot_settings",
            t("Shoot type and settings…", None, None),
            t("Shoot type: {type}", Some(&[("type", t(&profile, None, None))]), None),
            "",
            true,
            false,
        ),
        item("rename", t("Rename album…", None, None), "", "", true, false),
        item(
            "stats",
            t("Album statistics…", None, None),
            t("Frames, gear, exposure and quality", None, None),
            "",
            true,
            false,
        ),
        item(
            "lightroom_import",
            t("Import from Lightroom…", None, None),
            t(
                "Read the flags, stars and colour labels you gave this shoot in Lightroom Classic",
                None,
                None,
            ),
            "",
            true,
            false,
        ),
        divider(),
        header(t("Culling", None, None)),
        choice(
            "check",
            "toggle_auto_advance",
            t("Auto-advance after P and X", None, None),
            t(
                "P goes to the next burst, X to the next undecided frame",
                None,
                None,
            ),
            state.auto_advance,
        ),
        choice(
            "check",
            "toggle_cross_stacks",
            t("Arrow keys continue into the next stack", None, None),
            t(
                "→ on a stack’s last frame opens the next stack; ← on its first goes back",
                None,
                None,
            ),
            state.cross_stacks,
        ),
        divider(),
        header(t("Album resets", None, None)),
        item(
            "reset_ratings",
            t("Remove all ratings…", None, None),
            t("Clears the stars you gave; Conrod's measured stars come back", None, None),
            "",
            true,
            false,
        ),
        item(
            "reset_identifications",
            t("Remove all identifications…", None, None),
            t("Clears plates, numbers, and detected subject names", None, None),
            "",
            true,
            false,
        ),
        item(
            "reset_detections",
            t("Reset detections & crops…", None, None),
            t("Removes the boxes and saved crops", None, None),
            "",
            true,
            false,
        ),
        item(
            "reset_album",
            t("Reset all…", None, None),
            t(
                "Back to the moment this album was created. Deletes every measurement, star, pick and identification here.",
                None,
                None,
            ),
            "",
            true,
            true,
        ),
    ]
}

fn group_choices(state: &State) -> Vec<(&'static str, String)> {
    let mut choices = vec![("bursts", t("Burst stacks", None, None))];
    if stacks::has_dupes(&state.review.frames) {
        choices.push(("dupes", t("Duplicates", None, None)));
    }
    choices.push(("flat", t("Individual photos", None, None)));
    choices
}

fn order_choices(state: &State) -> Vec<(&'static str, String)> {
    let mut choices = vec![
        ("frame", t("Filename order", None, None)),
        ("best", t("Highest rated first", None, None)),
        ("worst", t("Lowest rated first", None, None)),
        ("pick", t("Keepers first", None, None)),
    ];
    let read = |of: fn(&ReviewFrameFacts) -> &Vec<String>| {
        state.facts.values().any(|fact| !of(fact).is_empty())
    };
    if read(|fact| &fact.numbers) {
        choices.push(("car", t("By race number", None, None)));
    } else if read(|fact| &fact.plates) {
        choices.push(("car", t("By number plate", None, None)));
    }
    if state.review.taste_head {
        choices.push(("taste", t("Your taste", None, None)));
    }
    choices
}

/// The group and the order in use. One the album has nothing for gives way to
/// the first of its menu.
fn wall_choices(state: &State) -> (String, String) {
    let offered = |choices: Vec<(&'static str, String)>, now: &str| {
        let at = choices.iter().position(|(id, _)| *id == now).unwrap_or(0);
        choices[at].0.to_string()
    };
    (
        offered(group_choices(state), &state.grouping),
        offered(order_choices(state), &state.sort),
    )
}

/// The View menu (`Review.tsx:929-947`).
fn view_items(state: &State) -> Vec<ReviewMenuRow> {
    let (grouping_now, order_now) = wall_choices(state);
    let mut rows = vec![header(t("Group", None, None))];
    for (id, label) in group_choices(state) {
        rows.push(choice(
            "radio",
            &format!("group_{id}"),
            label,
            "",
            grouping_now == id,
        ));
    }
    rows.push(divider());
    rows.push(header(t("Order", None, None)));
    for (id, label) in order_choices(state) {
        rows.push(choice(
            "radio",
            &format!("order_{id}"),
            label,
            "",
            order_now == id,
        ));
    }
    rows
}

// ---- the controller -------------------------------------------------------

/// What the engine said to an Identify press. Every stage off starts nothing
/// and says why (`skipped`); the photographer is told rather than left to
/// wonder why the button did nothing. Errors are told as they are.
fn identify_said(app: &App, reply: anyhow::Result<Value>) {
    match reply {
        Ok(value) if value.get("skipped").and_then(Value::as_bool) == Some(true) => {
            let reason = value
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("Every identify stage is off, so there is nothing to run.");
            crate::toast(app, &conrod_view::engine_text::engine_text_str(reason), true);
        }
        Ok(_) => {}
        Err(error) => crate::toast(app, &error.to_string(), true),
    }
}

impl ReviewCtl {
    fn state(&self) -> std::cell::RefMut<'_, State> {
        self.state.borrow_mut()
    }

    fn publish<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
        ModelRc::new(VecModel::from(items))
    }

    /// Read the album's payload and the derived facts. L41 owns the refresh
    /// loop; this reads once when the page opens.
    fn analyse(&self, engine: &Arc<dyn EngineApi>) {
        let payload = engine.review(self.album.get()).unwrap_or_default();
        self.analyse_payload(payload);
    }

    /// The derived facts of a payload already in hand (the Review body hands
    /// its switch over this way, so the bar reads nothing twice).
    fn analyse_payload(&self, payload: Review) {
        let mut dets: HashMap<i64, Vec<ReviewDetection>> = HashMap::new();
        for detection in &payload.detections {
            dets.entry(detection.image_id)
                .or_default()
                .push(detection.clone());
        }
        let facts = review::build_facts(&payload);
        let keepers = stacks::keeper_ids(&payload.frames, &facts);
        let mut state = self.state();
        state.review = payload;
        state.dets = dets;
        state.facts = facts;
        state.keepers = keepers;
    }

    /// Follow the Review body to another album: its job row (or none when
    /// the jobs list does not know the album, so no previous album's
    /// overrides linger) and the payload the body just read. Returns the group
    /// and the order the wall keeps: the ones in use, where this album has them
    /// too. A search was for something in the last one.
    fn follow(&self, album: i64, job: Option<Value>, payload: Review) -> (String, String) {
        self.album.set(album);
        self.state().job = job.unwrap_or(Value::Null);
        self.analyse_payload(payload);
        let kept = {
            let mut state = self.state();
            let kept = wall_choices(&state);
            (state.grouping, state.sort) = kept.clone();
            state.search.clear();
            kept
        };
        self.push();
        kept
    }

    /// Re-read the album's row in the jobs list (a rename, a settings save).
    /// An album missing from the list keeps no previous row.
    fn refresh_job(&self) {
        let Ok(jobs) = self.api.jobs() else { return };
        let id = self.album.get();
        let job = jobs.as_array().and_then(|jobs| {
            jobs.iter()
                .find(|job| job.get("id").and_then(Value::as_i64) == Some(id))
                .cloned()
        });
        self.state().job = job.unwrap_or(Value::Null);
    }

    fn set_last(&self, app: &App, action: &str) {
        {
            let mut state = self.state();
            state.last_action = action.to_string();
        }
        app.global::<ReviewTopState>()
            .set_last_action(action.to_string().into());
    }

    /// Tell the Review body (L41) that a toolbar consumer changed: the search,
    /// the grouping, the order or the cell size.
    fn notify_filters(&self, app: &App) {
        let state = self.state();
        app.global::<ReviewTopState>().invoke_filters_changed(
            state.search.clone().into(),
            state.grouping.clone().into(),
            state.sort.clone().into(),
            state.cell as i32,
        );
    }

    /// Fill every property the bar reads, and the four menus' rows.
    fn push(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = self.state();
        let ui = app.global::<ReviewTopState>();
        // The shell's live operation list: a stage rerun shows in the pill and
        // blocks the next one, as React's `runningRerun`/`anyRerunRunning` do.
        let operations: Vec<String> = app
            .global::<Status>()
            .get_operations()
            .iter()
            .map(|key| key.to_string())
            .collect();
        let running = running_rerun(Some(&operations), self.album.get());
        let label = job_str(&state, "label");
        let label = if label.is_empty() {
            t("Album", None, None)
        } else {
            label
        };
        let root = job_str(&state, "root");
        let profile = profile_label(&preset_of(&state));
        let subject = subject_of(&state);
        let workflow = workflow_of(&state);
        let working = identifying(&state);
        let scanning_now = scanning(&state);
        let read = has_read(&state);
        let eligible = scope_eligible(&state);
        let steps = pipeline_steps(
            Some(workflow),
            Some(PipelineState {
                scanned: scanned(&state),
                identified: eligible == 0 && !state.review.detections.is_empty(),
                identifying: working,
                scanning: scanning_now,
            }),
        );
        let segments: Vec<ReviewStepSeg> = steps
            .iter()
            .map(|step| ReviewStepSeg {
                label: step.label.clone().into(),
                state: if step.done {
                    "done".into()
                } else if step.active {
                    "active".into()
                } else {
                    "open".into()
                },
            })
            .collect();
        let new_to_read = if read && !working && eligible > 0 {
            tn(
                "{n} new {subject} to read",
                "{n} new {subjects} to read",
                eligible as f64,
                Some(&[
                    ("n", count(eligible)),
                    ("subject", t(subject.one, None, None)),
                    ("subjects", t(subject.many, None, None)),
                ]),
                None,
            )
        } else {
            String::new()
        };
        let apply = apply_line(&ApplyLineInput {
            auto_apply: album_flag(&state, "auto_apply"),
            status: Some(status_of(&state)),
            pick_label: album_str(&state, "pick_label"),
        });
        // React's burst counter: `reviewedStacks` over the whole album's
        // stacks (`Review.tsx:389-390`).
        let album_frames: Vec<ReviewFrame> = state
            .review
            .frames
            .iter()
            .filter(|frame| frame.status == "done")
            .cloned()
            .collect();
        let groups: Vec<Vec<ReviewFrame>> = stacks::build_stacks(
            &album_frames,
            &state.facts,
            &state.keepers,
            &state.review.frames,
            false,
        )
        .iter()
        .map(|stack| stack.frames.clone())
        .collect();
        let reviewed = reviewed_stacks(&groups, |frame| undecided(frame, &state.facts));
        let groups_now = group_choices(&state);
        let orders_now = order_choices(&state);
        let (grouping_now, order_now) = wall_choices(&state);
        let stacked = grouping_now != "flat";
        let (kind, primary, tip, enabled) = primary_of(&state);

        ui.set_album(label.into());
        ui.set_album_tip(root.into());
        ui.set_shoot_type(profile.clone().into());
        ui.set_shoot_tip(
            t(
                "Shoot type: {type}. Click to change it or the detection options.",
                Some(&[("type", t(&profile, None, None))]),
                None,
            )
            .into(),
        );
        ui.set_reviewed(
            (if stacked && workflow != "identify" {
                t(
                    " · Bursts reviewed: {reviewed} of {total}",
                    Some(&[
                        ("reviewed", count(reviewed.reviewed)),
                        ("total", count(reviewed.total)),
                    ]),
                    None,
                )
            } else {
                String::new()
            })
            .into(),
        );
        ui.set_steps(Self::publish(segments));
        ui.set_running(running.is_some());
        ui.set_running_label(
            running
                .map(|stage| rerun_label(Some(stage), vehicle_browse(&state)))
                .unwrap_or_default()
                .into(),
        );
        ui.set_new_to_read(new_to_read.into());
        ui.set_apply_line(apply.into());
        ui.set_search(state.search.clone().into());
        ui.set_group(state.grouping.clone().into());
        ui.set_order(state.sort.clone().into());
        ui.set_group_options(Self::publish(
            groups_now
                .iter()
                .map(|(id, _)| slint::SharedString::from(*id))
                .collect(),
        ));
        ui.set_group_labels(Self::publish(
            groups_now
                .iter()
                .map(|(_, label)| slint::SharedString::from(label.as_str()))
                .collect(),
        ));
        ui.set_group_index(
            groups_now
                .iter()
                .position(|(id, _)| *id == grouping_now)
                .unwrap_or(0) as i32,
        );
        ui.set_order_options(Self::publish(
            orders_now
                .iter()
                .map(|(id, _)| slint::SharedString::from(*id))
                .collect(),
        ));
        ui.set_order_labels(Self::publish(
            orders_now
                .iter()
                .map(|(_, label)| slint::SharedString::from(label.as_str()))
                .collect(),
        ));
        ui.set_order_index(
            orders_now
                .iter()
                .position(|(id, _)| *id == order_now)
                .unwrap_or(0) as i32,
        );
        ui.set_cell(state.cell as f32);
        ui.set_primary(primary.into());
        ui.set_primary_tip(tip.into());
        ui.set_primary_enabled(enabled);
        ui.set_primary_export(kind == Primary::Export);
        ui.set_step_items(Self::publish(step_items(&state, &operations)));
        ui.set_step_status(step_status(&state).into());
        ui.set_action_items(Self::publish(action_items(&state)));
        ui.set_manage_items(Self::publish(manage_items(&state)));
        ui.set_view_items(Self::publish(view_items(&state)));
        ui.set_last_action(state.last_action.clone().into());
    }

    /// The open menu's keyboard tour: "down"/"up" walk the actionable rows
    /// (items, checks and radios that are enabled), "enter" presses the
    /// row under the cursor exactly as a click would — an item closes its
    /// menu (the Shoot menu's staying rows excepted, as in the plate), a
    /// check or radio flips where it stands.
    fn menu_key(&self, app: &App, key: &str) {
        let ui = app.global::<ReviewTopState>();
        let open = ui.get_open_menu().to_string();
        if open.is_empty() {
            return;
        }
        let items = match open.as_str() {
            "steps" => ui.get_step_items(),
            "actions" => ui.get_action_items(),
            "manage" => ui.get_manage_items(),
            _ => ui.get_view_items(),
        };
        let rows: Vec<ReviewMenuRow> = (0..items.row_count())
            .filter_map(|at| items.row_data(at))
            .collect();
        let actionable: Vec<i32> = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                row.enabled && matches!(row.kind.as_str(), "item" | "check" | "radio")
            })
            .map(|(at, _)| at as i32)
            .collect();
        if actionable.is_empty() {
            return;
        }
        let cursor = ui.get_menu_cursor();
        match key {
            "down" => {
                let next = actionable
                    .iter()
                    .copied()
                    .find(|at| *at > cursor)
                    .unwrap_or(actionable[0]);
                ui.set_menu_cursor(next);
            }
            "up" => {
                let next = actionable
                    .iter()
                    .copied()
                    .rev()
                    .find(|at| *at < cursor)
                    .unwrap_or(*actionable.last().unwrap());
                ui.set_menu_cursor(next);
            }
            "enter" => {
                if !actionable.contains(&cursor) {
                    return;
                }
                let Some(row) = rows.get(cursor.max(0) as usize) else {
                    return;
                };
                let (kind, id, checked) = (
                    row.kind.to_string(),
                    row.id.to_string(),
                    row.checked,
                );
                if kind == "item" {
                    // The Shoot menu keeps its plate up for the rows that
                    // replace it in place, as its plate handler does.
                    let stays = open == "manage"
                        && matches!(
                            id.as_str(),
                            "confirm"
                                | "cancel"
                                | "rename-go"
                                | "rename-cancel"
                                | "rename"
                                | "reset_ratings"
                                | "reset_identifications"
                                | "reset_detections"
                                | "reset_album"
                        );
                    if !stays {
                        ui.set_open_menu("".into());
                    }
                    ui.set_menu_cursor(if stays { cursor } else { -1 });
                    ui.invoke_menu_picked(id.into());
                } else {
                    ui.invoke_menu_toggled(id.into(), !checked);
                }
            }
            _ => {}
        }
    }

    /// A menu row was pressed. `id` is the row's own id.
    fn pick(&self, app: &App, id: &str) {
        let album = self.album.get();
        // What every branch may need, read once so no borrow is held while a
        // command runs.
        let (subject_removed, subject_removed_done) = {
            let state = self.state();
            let subject = subject_of(&state);
            (
                t(subject.fields.removed, None, None),
                t(subject.fields.removed_done, None, None),
            )
        };
        match id {
            "watch_identify" => {
                app.global::<Shell>().invoke_set_page("identify".into());
            }
            "identify_new" => {
                self.set_last(app, "identify_new");
                let scope = self.state();
                let scope = scope_of(&scope);
                identify_said(app, self.api.identify(album, Some(json!(scope)), true));
            }
            "skip_new" => {
                self.set_last(app, "skip_new");
                if let Err(error) = self.api.skip_identify(album) {
                    crate::toast(app, &error.to_string(), true);
                }
            }
            "skip_identify" => {
                self.set_last(app, "skip_identify");
                match self.api.skip_identify(album) {
                    Ok(value) => {
                        let skipped = value.get("skipped").and_then(Value::as_i64).unwrap_or(0);
                        crate::toast(
                            app,
                            &t(
                                "Skipped. {count} subjects accepted as they stand.",
                                Some(&[("count", count(skipped))]),
                                None,
                            ),
                            false,
                        );
                    }
                    Err(error) => crate::toast(app, &error.to_string(), true),
                }
            }
            "cull" => {
                self.set_last(app, "cull");
                if let Err(error) = self.api.scan(json!({ "jobId": album })) {
                    crate::toast(app, &error.to_string(), true);
                }
            }
            "identify_keepers" | "identify_everything" => {
                self.set_last(app, id);
                let scope = if id == "identify_everything" {
                    "everything"
                } else {
                    "keepers"
                };
                identify_said(app, self.api.identify(album, Some(json!(scope)), true));
            }
            "identified" => crate::open_sheet(app, "identifications"),
            "accept_all" => {
                self.set_last(app, "accept_all");
                let ids: Vec<i64> = {
                    let state = self.state();
                    state
                        .review
                        .detections
                        .iter()
                        .filter(|detection| {
                            detection.reviewed == 0
                                && state.review.frames.iter().any(|frame| {
                                    frame.id == detection.image_id
                                        && !review::subject_excluded(frame, detection)
                                })
                        })
                        .map(|detection| detection.id)
                        .collect()
                };
                if !ids.is_empty() {
                    if let Err(error) = self.api.accept_identifications(&ids) {
                        crate::toast(app, &error.to_string(), true);
                        return;
                    }
                }
                if let Err(error) = self.api.seed_known(album) {
                    crate::toast(app, &error.to_string(), true);
                    return;
                }
                crate::toast(
                    app,
                    &t(
                        "{count} subjects accepted. Write XMP when you’re ready.",
                        Some(&[("count", count(ids.len() as i64))]),
                        None,
                    ),
                    false,
                );
            }
            "write" => crate::open_sheet(app, "export"),
            "dry_run" => {
                self.set_last(app, "dry_run");
                match self.api.write(album, true) {
                    Ok(_) => crate::toast(
                        app,
                        &t(
                            "Checking what would be written. The activity menu lists it and no file is touched.",
                            None,
                            None,
                        ),
                        false,
                    ),
                    Err(error) => crate::toast(app, &error.to_string(), true),
                }
            }
            "shoot_settings" => crate::open_sheet(app, "shoot-settings"),
            "stats" => crate::open_sheet(app, "shoot-stats"),
            "lightroom_import" => crate::open_sheet(app, "lightroom-import"),
            "group" => {
                self.set_last(app, "group");
                match self.api.regroup(album) {
                    Ok(_) => {
                        let subject = {
                            let state = self.state();
                            t(subject_of(&state).title, None, None)
                        };
                        crate::toast(
                            app,
                            &t(
                                "{subjects} re-grouped.",
                                Some(&[("subjects", subject)]),
                                None,
                            ),
                            false,
                        );
                    }
                    Err(error) => crate::toast(app, &error.to_string(), true),
                }
            }
            "rename" => {
                let label = job_str(&self.state(), "label");
                let ui = app.global::<ReviewTopState>();
                ui.set_rename_draft(label.into());
                ui.set_renaming(true);
            }
            "rename-cancel" => {
                app.global::<ReviewTopState>().set_renaming(false);
            }
            "rename-go" => {
                let ui = app.global::<ReviewTopState>();
                let draft = ui.get_rename_draft().to_string();
                let current = job_str(&self.state(), "label");
                ui.set_renaming(false);
                let next = draft.trim().to_string();
                if !next.is_empty() && next != current {
                    match self.api.rename_job(album, &next) {
                        Ok(_) => {
                            self.refresh_job();
                            self.push();
                            crate::toast(app, &t("Album renamed.", None, None), false);
                        }
                        Err(error) => crate::toast(app, &error.to_string(), true),
                    }
                }
            }
            "reset_ratings" | "reset_identifications" | "reset_detections" | "reset_album" => {
                let (title, action, body, gate) = match id {
                    "reset_ratings" => (
                        t("Remove all ratings?", None, None),
                        t("Remove ratings", None, None),
                        t("This clears the stars and rejects you set in this album and puts back Conrod's ratings. Your photos are not touched.", None, None),
                        "",
                    ),
                    "reset_identifications" => (
                        t("Remove all identifications?", None, None),
                        t("Remove identifications", None, None),
                        t(
                            "This removes all {fields} detected or assigned in this album. Original photograph files and photo ratings remain untouched.",
                            Some(&[("fields", subject_removed)]),
                            None,
                        ),
                        "",
                    ),
                    "reset_detections" => (
                        t("Reset detections and crops?", None, None),
                        t("Reset detections", None, None),
                        t("This clears the subjects found, their boxes and the saved crops for this album. Your photos are not touched.", None, None),
                        "",
                    ),
                    _ => (
                        t("Reset this album?", None, None),
                        t("Hold to reset album", None, None),
                        t("This puts this album back to the moment it was created. It deletes, here only: every measurement and cull verdict; every star, pick and reject; every identification (numbers, plates, names); the autofocus reads and the grouping. It keeps the album and its settings, ready to scan again. Your photos and XMP sidecars are never touched.", None, None),
                        "hold",
                    ),
                };
                let ui = app.global::<ReviewTopState>();
                ui.set_confirm_kind(id.into());
                ui.set_confirm_title(title.into());
                ui.set_confirm_action(action.into());
                ui.set_confirm_body(body.into());
                ui.set_confirm_gate(gate.into());
                self.state().reset = id.to_string();
            }
            "cancel" => {
                let ui = app.global::<ReviewTopState>();
                ui.set_confirm_kind("".into());
                ui.set_confirm_gate("".into());
                self.state().reset.clear();
            }
            "confirm" => {
                let reset = self.state().reset.clone();
                let ui = app.global::<ReviewTopState>();
                ui.set_confirm_kind("".into());
                ui.set_confirm_gate("".into());
                self.state().reset.clear();
                let result: Option<(anyhow::Result<Value>, String)> = match reset.as_str() {
                    "reset_ratings" => Some((
                        self.api.reset_ratings(album),
                        t("All ratings and rejections cleared.", None, None),
                    )),
                    "reset_identifications" => Some((
                        self.api.reset_identifications(album),
                        subject_removed_done,
                    )),
                    "reset_detections" => Some((
                        self.api.reset_detections(album),
                        t("Detections and cached crops reset.", None, None),
                    )),
                    "reset_album" => Some((
                        self.api.reset_album(album),
                        t("Album reset to its imported state.", None, None),
                    )),
                    _ => None,
                };
                if let Some((reply, done)) = result {
                    match reply {
                        Ok(_) => {
                            self.set_last(app, &reset);
                            ui.set_open_menu("".into());
                            ui.set_menu_cursor(-1);
                            if reset == "reset_album" {
                                crate::screens::review::album_reset(app, album);
                                self.analyse_payload(Review::default());
                                self.refresh_job();
                                self.push();
                                app.global::<Shell>().invoke_open_scan(album as i32);
                            } else {
                                self.analyse(&self.engine);
                                self.refresh_job();
                                self.push();
                                crate::screens::review::invalidate_for_reload(app, album);
                                app.global::<Shell>().invoke_review_entered();
                            }
                            crate::toast(app, &done, false);
                        }
                        Err(error) => crate::toast(app, &error.to_string(), true),
                    }
                }
            }
            _ => {}
        }
    }

    /// A checkbox or radio row was flipped.
    fn toggle(&self, app: &App, id: &str, on: bool) {
        if let Some(mode) = id.strip_prefix("workflow_") {
            self.pick_workflow(app, mode);
        } else if let Some(group) = id.strip_prefix("group_") {
            self.state().grouping = group.to_string();
            self.push();
            self.notify_filters(app);
        } else if let Some(order) = id.strip_prefix("order_") {
            self.state().sort = order.to_string();
            self.push();
            self.notify_filters(app);
        } else {
            match id {
                "toggle_auto_advance" => {
                    self.state().auto_advance = on;
                    self.push();
                    app.global::<ReviewBodyState>().set_auto_advance(on);
                }
                "toggle_cross_stacks" => {
                    self.state().cross_stacks = on;
                    self.push();
                    app.global::<ReviewBodyState>().set_cross_stacks(on);
                }
                _ => self.pick(app, id),
            }
        }
    }

    /// React's `pickWorkflow` (`Review.tsx:824-830`).
    fn pick_workflow(&self, app: &App, mode: &str) {
        match self
            .api
            .update_job_settings(self.album.get(), json!({ "workflow_mode": mode }))
        {
            Ok(_) => {
                self.set_last(app, &format!("workflow_{mode}"));
                self.refresh_job();
                self.push();
                crate::toast(
                    app,
                    &t(
                        "Workflow: {mode}.",
                        Some(&[("mode", workflow_label(Some(mode)))]),
                        None,
                    ),
                    false,
                );
            }
            Err(error) => crate::toast(app, &error.to_string(), true),
        }
    }
}

// ---- install -------------------------------------------------------------

/// Install the bar (on every run, at engine adoption). The album the shell
/// has open is the album on screen, else the engine list's first, as the
/// mock's Library would open it. `prefs` carries the stored burst cell size,
/// when the host has a data root to read it from.
pub fn install(
    app: &App,
    engine: Option<Arc<dyn EngineApi>>,
    prefs: Option<Rc<RefCell<Prefs>>>,
) {
    install_adopting(app, engine, prefs, None);
}

/// [`install`], taking the album rows, the settings and the first album's
/// payload from the read the window already holds (`adopt`): on a real
/// library those are seconds of queries that would otherwise run again on the
/// window's thread.
pub fn install_adopting(
    app: &App,
    engine: Option<Arc<dyn EngineApi>>,
    prefs: Option<Rc<RefCell<Prefs>>>,
    adopt: Option<&crate::bridge::adoption::Adoption>,
) {
    let Some(engine) = engine else {
        return;
    };
    let api = Api::new(engine.clone());
    let jobs = adopt
        .and_then(|adopt| adopt.jobs().map(|jobs| jobs.to_vec()))
        .or_else(|| {
            api.jobs()
                .ok()
                .and_then(|jobs| jobs.as_array().cloned())
        })
        .unwrap_or_default();
    let job = crate::screens::review_sheets::selected_job(app, &jobs).unwrap_or(Value::Null);
    let album = job.get("id").and_then(Value::as_i64).unwrap_or(-1);
    let settings = adopt
        .map(|adopt| adopt.settings())
        .or_else(|| {
            api.bootstrap()
                .ok()
                .and_then(|value| value.get("settings").cloned())
        })
        .unwrap_or(Value::Null);
    let cell = stored_cell(&prefs);
    let ctl = Rc::new(ReviewCtl {
        app: app.as_weak(),
        engine: engine.clone(),
        api,
        album: std::cell::Cell::new(album),
        prefs,
        state: RefCell::new(State {
            job,
            settings,
            review: Review::default(),
            dets: HashMap::new(),
            facts: HashMap::new(),
            keepers: HashSet::new(),
            grouping: "bursts".into(),
            sort: "frame".into(),
            search: String::new(),
            cell,
            auto_advance: true,
            cross_stacks: true,
            reset: String::new(),
            last_action: String::new(),
        }),
    });
    if album >= 0 {
        app.global::<Shell>().set_job(album as i32);
        match adopt {
            Some(adopt) => ctl.analyse_payload(adopt.review_for(album, &engine)),
            None => ctl.analyse(&engine),
        }
    }
    wire(&ctl);
    ctl.push();
    LIVE.with(|live| {
        *live.borrow_mut() = Some(Rc::downgrade(&ctl));
    });
}

/// The Review body moved to another album: hand the bar that album's row and
/// the payload the body already read, so the title, shoot type, crumb and
/// menus follow the same `Shell.job` switch without a second `review-entered`
/// owner or another engine query. Returns the group and the order for its wall.
pub fn album_changed(album: i64, job: Option<Value>, payload: Review) -> Option<(String, String)> {
    Some(live()?.follow(album, job, payload))
}

fn wire(ctl: &Rc<ReviewCtl>) {
    let Some(app) = ctl.app.upgrade() else {
        return;
    };
    let ui = app.global::<ReviewTopState>();
    {
        let ctl = ctl.clone();
        let weak = ctl.app.clone();
        ui.on_search_edited(move |text| {
            ctl.state().search = text.to_string();
            if let Some(app) = weak.upgrade() {
                ctl.notify_filters(&app);
            }
        });
    }
    {
        let ctl = ctl.clone();
        let weak = ctl.app.clone();
        ui.on_grouping_picked(move |id| {
            ctl.state().grouping = id.to_string();
            ctl.push();
            if let Some(app) = weak.upgrade() {
                ctl.notify_filters(&app);
            }
        });
    }
    {
        let ctl = ctl.clone();
        let weak = ctl.app.clone();
        ui.on_sort_picked(move |id| {
            ctl.state().sort = id.to_string();
            ctl.push();
            if let Some(app) = weak.upgrade() {
                ctl.notify_filters(&app);
            }
        });
    }
    {
        let ctl = ctl.clone();
        let weak = ctl.app.clone();
        ui.on_cell_changed(move |index| {
            let at = index.clamp(0, 4) as usize;
            ctl.state().cell = at;
            // Persist the step (`conrod.cell.bursts`), as Settings and the
            // `+`/`-` keys do, so the slider opens where it was left.
            if let Some(prefs) = &ctl.prefs {
                let width = conrod_view::layout::BURST_CELL_STEPS
                    .get(at)
                    .copied()
                    .unwrap_or(conrod_view::layout::DEFAULT_CELL_BURSTS);
                let mut prefs = prefs.borrow_mut();
                prefs.set_cell("bursts", width);
                if let Err(error) = prefs.flush() {
                    eprintln!("Conrod: saving the burst thumbnail size: {error}");
                }
            }
            if let Some(app) = weak.upgrade() {
                ctl.notify_filters(&app);
            }
        });
    }
    // The grid foot bar's size slider: the same step, through the same path.
    if let Some(app) = ctl.app.upgrade() {
        let weak = ctl.app.clone();
        app.global::<crate::ReviewBodyState>().on_cell_changed(move |index| {
            if let Some(app) = weak.upgrade() {
                app.global::<ReviewTopState>().invoke_cell_changed(index);
            }
        });
    }
    {
        let ctl = ctl.clone();
        let weak = ctl.app.clone();
        ui.on_primary_clicked(move || {
            let Some(app) = weak.upgrade() else { return };
            let (kind, scope) = {
                let state = ctl.state();
                (primary_of(&state).0, scope_of(&state))
            };
            match kind {
                Primary::Cull => {
                    ctl.set_last(&app, "cull");
                    if let Err(error) = ctl.api.scan(json!({ "jobId": ctl.album.get() })) {
                        crate::toast(&app, &error.to_string(), true);
                    }
                }
                Primary::Identify => {
                    ctl.set_last(&app, "identify");
                    identify_said(&app, ctl.api.identify(ctl.album.get(), Some(json!(scope)), true));
                }
                Primary::Accept => ctl.pick(&app, "accept_all"),
                Primary::Export => crate::open_sheet(&app, "export"),
            }
        });
    }
    {
        let ctl = ctl.clone();
        let weak = ctl.app.clone();
        ui.on_menu_picked(move |id| {
            let Some(app) = weak.upgrade() else { return };
            let id = id.to_string();
            if let Some(mode) = id.strip_prefix("workflow_") {
                let mode = mode.to_string();
                ctl.pick_workflow(&app, &mode);
            } else if let Some(group) = id.strip_prefix("group_") {
                ctl.state().grouping = group.to_string();
                ctl.push();
                ctl.notify_filters(&app);
            } else if let Some(order) = id.strip_prefix("order_") {
                ctl.state().sort = order.to_string();
                ctl.push();
                ctl.notify_filters(&app);
            } else if let Some(stage) = id.strip_prefix("rerun_") {
                let stage = stage.to_string();
                ctl.set_last(&app, &id);
                match ctl.api.rerun_stage(ctl.album.get(), &stage, false, None) {
                    Ok(_) => crate::toast(&app, &rerun_started_text(&stage), false),
                    // A stage the album switched off is refused with its
                    // reason, not announced as started.
                    Err(error) => crate::toast(&app, &error.to_string(), true),
                }
            } else {
                ctl.pick(&app, &id);
            }
        });
    }
    {
        let ctl = ctl.clone();
        let weak = ctl.app.clone();
        ui.on_menu_key(move |key| {
            let Some(app) = weak.upgrade() else { return };
            ctl.menu_key(&app, &key);
        });
    }
    {
        let ctl = ctl.clone();
        let weak = ctl.app.clone();
        ui.on_menu_toggled(move |id, on| {
            let Some(app) = weak.upgrade() else { return };
            ctl.toggle(&app, &id, on);
        });
    }
    {
        let weak = ctl.app.clone();
        ui.on_shoot_clicked(move || {
            let Some(app) = weak.upgrade() else { return };
            crate::open_sheet(&app, "shoot-settings");
        });
    }
    {
        let weak = ctl.app.clone();
        ui.on_view_picked(move |view| {
            let Some(app) = weak.upgrade() else { return };
            // Through the shell's own switch, so the layout mode and panes
            // follow and G/E/C stay live; then the property itself, for a
            // bare test window with no host handler.
            app.global::<Shell>().invoke_set_review_view(view.clone());
            app.global::<Shell>().set_review_view(view);
            // The loupe and compare must paint the album's frames the moment
            // they show, not the demo's mock burst.
            crate::screens::review::viewers_shown(&app);
        });
    }
    {
        let weak = ctl.app.clone();
        ui.on_rename_edited(move |text| {
            let Some(app) = weak.upgrade() else { return };
            app.global::<ReviewTopState>().set_rename_draft(text);
        });
    }
    {
        let ctl = ctl.clone();
        ui.on_closed(move || {
            ctl.state().reset.clear();
        });
    }
}

/// Install the bar over a given engine, album row and settings, for a test.
#[cfg(test)]
pub fn install_for_test(
    app: &App,
    engine: Arc<dyn EngineApi>,
    job: Value,
    settings: Value,
    prefs: Option<Rc<RefCell<Prefs>>>,
) -> Rc<ReviewCtl> {
    let album = job.get("id").and_then(Value::as_i64).unwrap_or(1);
    let cell = stored_cell(&prefs);
    let ctl = Rc::new(ReviewCtl {
        app: app.as_weak(),
        engine: engine.clone(),
        api: Api::new(engine.clone()),
        album: std::cell::Cell::new(album),
        prefs,
        state: RefCell::new(State {
            job,
            settings,
            review: Review::default(),
            dets: HashMap::new(),
            facts: HashMap::new(),
            keepers: HashSet::new(),
            grouping: "bursts".into(),
            sort: "frame".into(),
            search: String::new(),
            cell,
            auto_advance: true,
            cross_stacks: true,
            reset: String::new(),
            last_action: String::new(),
        }),
    });
    ctl.analyse(&engine);
    wire(&ctl);
    ctl.push();
    LIVE.with(|live| {
        *live.borrow_mut() = Some(Rc::downgrade(&ctl));
    });
    ctl
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::Mutex;

    use conrod_view::review_types::ReviewPayload;
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize, Model, ModelRc, SharedString, VecModel};

    use crate::bridge::Snapshots;
    use crate::testing::window;
    use crate::{AppState, Shell, Status};

    /// An engine that records the commands the bar sends and answers the
    /// album's review payload as it was built.
    struct Recorder {
        album: Mutex<Value>,
        payload: Review,
        calls: Mutex<Vec<(String, Value)>>,
    }

    impl Recorder {
        fn new(album: Value, payload: Review) -> Arc<Recorder> {
            Arc::new(Recorder {
                album: Mutex::new(album),
                payload,
                calls: Mutex::new(Vec::new()),
            })
        }

        fn actions(&self) -> Vec<String> {
            self.calls
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .map(|(action, _)| action.clone())
                .collect()
        }
    }

    impl EngineApi for Recorder {
        fn call(&self, action: &str, args: Value) -> anyhow::Result<Value> {
            self.calls
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((action.to_string(), args.clone()));
            Ok(match action {
                "jobs" => json!([self.album.lock().unwrap_or_else(|e| e.into_inner()).clone()]),
                "bootstrap" => json!({ "settings": {} }),
                "skip_identify" => json!({ "skipped": 3 }),
                // A saved album setting lands in the album's own settings, as
                // the engine stores it, so the bar's next read sees it.
                "update_job_settings" => {
                    let mut album = self.album.lock().unwrap_or_else(|e| e.into_inner());
                    let mut settings = album
                        .get("settings_json")
                        .and_then(Value::as_str)
                        .and_then(|text| serde_json::from_str::<Value>(text).ok())
                        .and_then(|value| value.as_object().cloned())
                        .unwrap_or_default();
                    if let Some(patch) = args.get("patch").and_then(Value::as_object) {
                        for (key, value) in patch {
                            settings.insert(key.clone(), value.clone());
                        }
                    }
                    album["settings_json"] = json!(Value::Object(settings).to_string());
                    json!({})
                }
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
        fn review(&self, _job: i64) -> anyhow::Result<ReviewPayload> {
            Ok(self.payload.clone())
        }
        fn snapshots(&self) -> Snapshots {
            Snapshots::default()
        }
    }

    fn frame(id: i64, status: &str) -> ReviewFrame {
        ReviewFrame {
            id,
            path: format!("/photos/IMG_{id:04}.CR3"),
            status: status.into(),
            width: Some(6000),
            height: Some(4000),
            burst_key: Some(1),
            ..ReviewFrame::default()
        }
    }

    fn detection(id: i64, image_id: i64) -> ReviewDetection {
        ReviewDetection {
            id,
            image_id,
            cls: Some("car".into()),
            number: Some("103F".into()),
            region_type: Some("vehicle".into()),
            ..ReviewDetection::default()
        }
    }

    fn album(status: &str, total: i64, done: i64) -> Value {
        json!({
            "id": 1,
            "label": "Challenge Bathurst",
            "root": "/photos/2026/10/Challenge Bathurst",
            "status": status,
            "total": total,
            "done": done,
        })
    }

    fn settings() -> Value {
        json!({
            "workflow_mode": "both",
            "identify_scope": "keepers",
            "scan_profile": "motorsport",
            "auto_apply": true,
            "pick_label": "Blue",
        })
    }

    /// An album whose two frames the scan has not measured: React offers
    /// "Suggest culls (2)" and no reading at all.
    fn culling_album() -> Review {
        Review {
            frames: vec![frame(1, "pending"), frame(2, "pending")],
            ..Review::default()
        }
    }

    /// An album read but not accepted: React offers "Accept all".
    fn read_album() -> Review {
        Review {
            frames: vec![frame(1, "done"), frame(2, "done")],
            detections: vec![detection(10, 1), detection(11, 2)],
            ..Review::default()
        }
    }

    fn bar(review: Review) -> (App, Arc<Recorder>, Rc<ReviewCtl>) {
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("review".into());
        // The mode tabs (the "View" group) ride in the sidebar's top slot
        // now, so the sidebar must be live for them to exist.
        app.global::<Shell>().set_side_live(true);
        app.global::<Shell>().set_side_hidden(false);
        app.global::<Shell>().set_review_view("grid".into());
        let job = album("done", 2, 2);
        let engine = Recorder::new(album("done", 2, 2), review);
        let ctl = install_for_test(&app, engine.clone(), job, settings(), None);
        settle(&app);
        (app, engine, ctl)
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

    fn key(app: &App, key: Key) {
        let text: SharedString = key.into();
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
        settle(app);
    }

    fn hold_label(app: &App, label: &str, ticks: usize) {
        let (pos, size) = at(app, label).unwrap_or_else(|| panic!("no control named {label}"));
        let position = LogicalPosition::new(pos.x + size.width / 2.0, pos.y + size.height / 2.0);
        app.window().dispatch_event(WindowEvent::PointerMoved { position });
        app.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        for _ in 0..ticks {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
        }
        app.window().dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
        settle(app);
    }

    #[test]
    fn every_control_of_the_bar_is_found_by_its_accessible_label() {
        let (app, _engine, _ctl) = bar(culling_album());
        for label in [
            "Challenge Bathurst",
            "Motorsport",
            "Processing pipeline",
            "Search photos",
            "View",
            "Shoot",
            "More actions",
        ] {
            assert!(
                i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, label)
                    .count()
                    >= 1,
                "the bar carries a control named {label}"
            );
        }
    }

    #[test]
    fn an_unmeasured_album_offers_to_suggest_culls_and_an_unaccepted_read_offers_accept_all() {
        let (app, _engine, _ctl) = bar(culling_album());
        assert_eq!(
            app.global::<ReviewTopState>().get_primary(),
            "Suggest culls (2)"
        );

        let (app, _engine, _ctl) = bar(read_album());
        assert_eq!(app.global::<ReviewTopState>().get_primary(), "Accept all");
    }

    #[test]
    fn the_stepper_menu_carries_the_apply_note_and_saves_a_workflow_choice() {
        let (app, engine, ctl) = bar(read_album());
        click_label(&app, "Processing pipeline");
        let ui = app.global::<ReviewTopState>();
        assert_eq!(ui.get_open_menu(), "steps");
        // React's note is the menu's header, once, and not one of its rows.
        assert!(
            ui.get_step_status().contains("applied to the files"),
            "{}",
            ui.get_step_status()
        );
        let rows = ui.get_step_items();
        assert!(
            (0..rows.row_count())
                .filter_map(|at| rows.row_data(at))
                .all(|row| row.kind != "note"),
            "the status line is not drawn again among the rows"
        );
        assert_eq!(
            rows.row_data(0).unwrap().kind.as_str(),
            "header",
            "no rule leads the menu"
        );
        click_label(&app, "Cull only");
        assert!(engine
            .actions()
            .iter()
            .any(|action| action == "update_job_settings"));
        let state = ctl.state();
        assert_eq!(workflow_of(&state), "cull");
    }

    /// The first row whose id starts with `id`.
    fn row_of(app: &App, id: &str) -> ReviewMenuRow {
        let rows = app.global::<ReviewTopState>().get_step_items();
        (0..rows.row_count())
            .filter_map(|at| rows.row_data(at))
            .find(|row| row.id.starts_with(id))
            .unwrap_or_else(|| panic!("no row {id}"))
    }

    #[test]
    fn a_stage_the_album_switched_off_reads_disabled_with_its_reason() {
        let (app, _engine, ctl) = bar(read_album());
        ctl.push();
        assert!(row_of(&app, "rerun_identify").enabled);
        ctl.state().job["identify_off"] =
            json!(["identify:ocr", "identify:decision", "identify:vision"]);
        ctl.push();
        let identify = row_of(&app, "rerun_identify");
        assert!(!identify.enabled, "every reader is off");
        assert_eq!(identify.hint, "OCR, Decision and Vision are off");
        ctl.state().job["identify_off"] = json!(["decision"]);
        ctl.push();
        assert!(row_of(&app, "rerun_identify").enabled, "one reader is still on");
    }

    #[test]
    fn the_workflow_choices_each_say_themselves_in_one_short_line() {
        let (app, _engine, _ctl) = bar(read_album());
        click_label(&app, "Processing pipeline");
        for id in ["workflow_both", "workflow_cull", "workflow_identify"] {
            let row = row_of(&app, id);
            assert_eq!(row.kind, "radio");
            assert!(
                !row.hint.is_empty() && row.hint.chars().count() <= 44,
                "{id}: {:?} fits a line of the menu",
                row.hint
            );
        }
    }

    #[test]
    fn no_row_of_the_stepper_menu_runs_past_its_row_or_the_plate() {
        use i_slint_backend_testing::ElementHandle;
        for theme in ["charcoal", "light"] {
            let (app, _engine, ctl) = bar(read_album());
            app.global::<crate::Theme>().set_name(theme.into());
            ctl.state().job["identify_off"] = json!(["identify:decision"]);
            ctl.push();
            for size in [(1024.0, 700.0), (1024.0, 480.0), (1440.0, 920.0)] {
                app.window().set_size(LogicalSize::new(size.0, size.1));
                click_label(&app, "Processing pipeline");
                assert_eq!(app.global::<ReviewTopState>().get_open_menu(), "steps");
                settle(&app);
                let plate = ElementHandle::find_by_element_type_name(&app, "MenuPlate")
                    .next()
                    .expect("the open menu's plate");
                let (pat, psize) = (plate.absolute_position(), plate.size());
                assert!(
                    pat.x >= 0.0 && pat.x + psize.width <= size.0 + 0.5,
                    "{theme} {size:?}: the plate is inside the window across: {pat:?} {psize:?}"
                );
                assert!(
                    pat.y >= 0.0 && pat.y + psize.height <= size.1 + 0.5,
                    "{theme} {size:?}: the plate is inside the window down: {pat:?} {psize:?}"
                );
                assert!(psize.width >= 280.0 && psize.width <= 400.5, "{psize:?}");
                assert_eq!(
                    app.global::<crate::Theme>().get_raised().alpha(),
                    255,
                    "{theme}: the plate's fill is opaque"
                );
                let rows: Vec<_> =
                    ElementHandle::find_by_element_type_name(&app, "MenuRowBody").collect();
                assert!(rows.len() > 6, "the menu's rows are drawn");
                for step in 0..2 {
                    let list = ElementHandle::find_by_element_type_name(&app, "MenuList")
                        .next()
                        .expect("the list");
                    let rows: Vec<_> =
                        ElementHandle::find_by_element_type_name(&app, "MenuRowBody").collect();
                    let top = rows
                        .iter()
                        .map(|row| row.absolute_position().y)
                        .fold(f32::MAX, f32::min);
                    assert!(
                        (top - list.absolute_position().y).abs() <= 0.5,
                        "{theme} {size:?}: step {step}: a fresh menu starts at its first row: {top} v {:?}",
                        list.absolute_position()
                    );
                    // A refresh of the model and a pointer over a row leave it
                    // where it was.
                    if step == 0 {
                        ctl.push();
                    } else {
                        app.window().dispatch_event(WindowEvent::PointerMoved {
                            position: LogicalPosition::new(400.0, 100.0),
                        });
                    }
                    settle(&app);
                }
                let rows: Vec<_> =
                    ElementHandle::find_by_element_type_name(&app, "MenuRowBody").collect();
                let line = ElementHandle::find_by_element_id(&app, "MenuRowBody::hint-line")
                    .next()
                    .expect("a hint line")
                    .size()
                    .height;
                for row in &rows {
                    let (at, rsize) = (row.absolute_position(), row.size());
                    assert!(
                        at.x >= pat.x - 0.5 && at.x + rsize.width <= pat.x + psize.width + 0.5,
                        "{theme} {size:?}: a row is wider than its plate: {at:?} {rsize:?}"
                    );
                }
                // The words of a row sit inside it, and a hint is two lines at
                // the most.
                for hint in ElementHandle::find_by_element_id(&app, "MenuRowBody::hint-text") {
                    let (at, hsize) = (hint.absolute_position(), hint.size());
                    if hsize.height <= 0.0 {
                        continue;
                    }
                    assert!(hsize.height <= 2.0 * line + 0.5, "{theme}: a hint over two lines");
                    let owner = rows
                        .iter()
                        .find(|row| {
                            let (r, rs) = (row.absolute_position(), row.size());
                            at.y >= r.y - 0.5
                                && at.y <= r.y + rs.height
                                && at.x >= r.x - 0.5
                                && at.x <= r.x + rs.width
                        })
                        .expect("a hint lies in a row");
                    let (r, rs) = (owner.absolute_position(), owner.size());
                    assert!(
                        at.y + hsize.height <= r.y + rs.height + 0.5
                            && at.x + hsize.width <= r.x + rs.width + 0.5,
                        "{theme} {size:?}: a hint runs past its row: {at:?} {hsize:?} in {r:?} {rs:?}"
                    );
                }
                key(&app, Key::Escape);
                assert_eq!(app.global::<ReviewTopState>().get_open_menu(), "");
            }
        }
    }

    #[test]
    fn the_stepper_menu_is_walked_by_the_arrows_and_pressed_by_enter() {
        let (app, _engine, _ctl) = bar(read_album());
        click_label(&app, "Processing pipeline");
        let ui = app.global::<ReviewTopState>();
        key(&app, Key::DownArrow);
        let first = ui.get_menu_cursor();
        assert!(first >= 0, "the first arrow lands on a row");
        key(&app, Key::DownArrow);
        assert!(ui.get_menu_cursor() > first);
        key(&app, Key::UpArrow);
        assert_eq!(ui.get_menu_cursor(), first);
        key(&app, Key::Escape);
        assert_eq!(ui.get_open_menu(), "", "Esc closes it");
    }

    #[test]
    fn escape_closes_a_menu_and_an_outside_press_closes_it_too() {
        let (app, _engine, _ctl) = bar(read_album());
        click_label(&app, "Processing pipeline");
        assert_eq!(app.global::<ReviewTopState>().get_open_menu(), "steps");
        key(&app, Key::Escape);
        assert_eq!(app.global::<ReviewTopState>().get_open_menu(), "");

        click_label(&app, "Shoot");
        assert_eq!(app.global::<ReviewTopState>().get_open_menu(), "manage");
        // Outside the menu but inside the page (the sidebar is live now,
        // so the window's corner is no longer the page's).
        click(&app, 500.0, 900.0);
        assert_eq!(app.global::<ReviewTopState>().get_open_menu(), "");
    }

    #[test]
    fn a_running_stage_rerun_shows_in_the_pill_and_blocks_the_next() {
        let (app, _engine, ctl) = bar(read_album());
        app.global::<Status>()
            .set_operations(ModelRc::new(VecModel::from(vec![SharedString::from(
                "Rerunning moments:1",
            )])));
        ctl.push();
        let ui = app.global::<ReviewTopState>();
        assert!(ui.get_running());
        assert_eq!(ui.get_running_label(), "Judge moments again");
        // The rerun rows are all off while a rerun runs (React's `rerunBusy`).
        let rows = ui.get_step_items();
        let rerun = (0..rows.row_count())
            .filter_map(|i| rows.row_data(i))
            .find(|row| row.id.starts_with("rerun_"))
            .expect("the album has run a stage to offer again");
        assert!(!rerun.enabled);
    }

    #[test]
    fn the_album_reset_buttons_stay_inside_the_confirmation_plate() {
        let (app, _engine, _ctl) = bar(read_album());
        click_label(&app, "Shoot");
        click_label(&app, "Reset all…");
        for (width, height) in [(1440.0, 920.0), (800.0, 560.0)] {
            app.window().set_size(LogicalSize::new(width, height));
            let (plate, size) = at(&app, "Reset this album?").expect("confirmation plate");
            for label in ["Cancel", "Hold to reset album"] {
                let (button, bounds) = at(&app, label).expect(label);
                assert!(bounds.width > 0.0 && bounds.height > 0.0);
                assert!(button.x > plate.x && button.y > plate.y, "{label} starts inside the plate");
                assert!(button.x + bounds.width < plate.x + size.width, "{label} fits to the right");
                assert!(button.y + bounds.height < plate.y + size.height, "{label} fits at the bottom");
            }
        }
    }

    #[test]
    fn the_shoot_menu_remembers_its_two_toggles_and_asks_before_a_reset() {
        let (app, engine, ctl) = bar(read_album());
        let opened_scan = Rc::new(std::cell::Cell::new(None::<i32>));
        {
            let opened_scan = opened_scan.clone();
            app.global::<Shell>().on_open_scan(move |id| {
                opened_scan.set(Some(id));
            });
        }
        click_label(&app, "Shoot");
        click_label(&app, "Auto-advance after P and X");
        assert!(!ctl.state().auto_advance);
        assert!(ctl.state().cross_stacks);

        click_label(&app, "Reset all…");
        let ui = app.global::<ReviewTopState>();
        assert_eq!(ui.get_confirm_kind(), "reset_album");
        assert_eq!(ui.get_confirm_gate(), "hold");
        assert_eq!(ui.get_confirm_action(), "Hold to reset album");

        // Releasing early does not confirm the reset.
        hold_label(&app, "Hold to reset album", 20);
        assert_eq!(ui.get_confirm_kind(), "reset_album");
        assert!(!engine.actions().iter().any(|action| action == "reset_album"));
        assert_eq!(opened_scan.get(), None);

        // Holding for the full 1.2 s confirms, clears state, and navigates to Scan.
        hold_label(&app, "Hold to reset album", 65);
        assert_eq!(ui.get_confirm_kind(), "");
        assert_eq!(ui.get_open_menu(), "");
        assert!(engine
            .actions()
            .iter()
            .any(|action| action == "reset_album"));
        assert_eq!(opened_scan.get(), Some(1));
    }

    #[test]
    fn a_reset_without_a_gate_runs_at_once_but_only_when_confirmed() {
        let (app, engine, _ctl) = bar(read_album());
        let reloaded = Rc::new(std::cell::Cell::new(0u32));
        {
            let reloaded = reloaded.clone();
            app.global::<Shell>().on_review_entered(move || {
                reloaded.set(reloaded.get() + 1);
            });
        }
        click_label(&app, "Shoot");
        click_label(&app, "Remove all ratings…");
        let ui = app.global::<ReviewTopState>();
        assert_eq!(ui.get_confirm_kind(), "reset_ratings");
        assert_eq!(ui.get_confirm_gate(), "");
        click_label(&app, "Cancel");
        assert_eq!(ui.get_confirm_kind(), "");
        assert!(!engine
            .actions()
            .iter()
            .any(|action| action == "reset_ratings"));
        assert_eq!(reloaded.get(), 0);

        click_label(&app, "Remove all ratings…");
        click_label(&app, "Remove ratings");
        assert_eq!(ui.get_confirm_kind(), "");
        assert_eq!(ui.get_open_menu(), "");
        assert!(engine
            .actions()
            .iter()
            .any(|action| action == "reset_ratings"));
        assert_eq!(reloaded.get(), 1);
    }
    #[test]
    fn the_menu_keys_walk_and_press_rows() {
        let (app, _engine, _ctl) = bar(read_album());
        let ui = app.global::<ReviewTopState>();
        ui.set_open_menu("steps".into());
        ui.set_menu_cursor(-1);
        ui.invoke_menu_key("down".into());
        let first = ui.get_menu_cursor();
        assert!(first >= 0, "down lands on an actionable row");
        let row = ui.get_step_items().row_data(first as usize).unwrap();
        assert!(
            row.enabled && matches!(row.kind.as_str(), "item" | "check" | "radio"),
            "the cursor skips headers and notes: {:?}",
            row.kind
        );
        ui.invoke_menu_key("down".into());
        assert!(ui.get_menu_cursor() > first, "and walks on");
        ui.invoke_menu_key("up".into());
        assert_eq!(ui.get_menu_cursor(), first, "and back");
        // Back on the first actionable row: enter presses it as a click
        // would — an item closes its menu, a check or radio flips in place.
        let pressed = ui.get_step_items().row_data(first as usize).unwrap();
        let (kind, id, was_checked) = (
            pressed.kind.to_string(),
            pressed.id.to_string(),
            pressed.checked,
        );
        ui.invoke_menu_key("enter".into());
        if kind == "item" {
            assert_eq!(
                ui.get_open_menu().as_str(),
                "",
                "enter presses the row and closes its menu"
            );
        } else {
            assert_eq!(ui.get_open_menu().as_str(), "steps", "a {kind} row stays open");
            let now = ui.get_step_items().row_data(first as usize).unwrap();
            assert_eq!(now.id.as_str(), id.as_str());
            if kind == "radio" {
                assert!(now.checked, "a radio pressed again stays checked");
            } else {
                assert_eq!(now.checked, !was_checked, "and the {kind} flipped");
            }
        }
    }

    #[test]
    fn another_album_keeps_the_group_and_the_order_that_it_has_too() {
        let mut twice = read_album();
        twice.frames[0].dupe_key = Some(1);
        twice.frames[1].dupe_key = Some(1);
        let (app, _, ctl) = bar(twice);
        let ui = app.global::<ReviewTopState>();
        ctl.toggle(&app, "group_dupes", true);
        ctl.toggle(&app, "order_car", true);
        ctl.state().search = "0001".into();
        ctl.push();
        assert_eq!((ui.get_group_index(), ui.get_order_index()), (1, 4));

        let kept = ctl.follow(2, None, read_album());
        assert_eq!(kept, ("bursts".into(), "car".into()), "no duplicates here, but numbers");
        assert_eq!((ui.get_group_index(), ui.get_order_index()), (0, 4));
        assert_eq!(ui.get_search(), "");
        let kept = ctl.follow(3, None, culling_album());
        assert_eq!(kept, ("bursts".into(), "frame".into()), "no numbers either");
    }

    #[test]
    fn the_cell_slider_persists_and_reopens_at_the_stored_step() {
        let file = std::env::temp_dir().join(format!(
            "conrod-l77-cell-{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&file);
        let mut prefs = Prefs::load(&file);
        prefs.set_cell("bursts", 420.0);
        prefs.flush().unwrap();
        let prefs = Rc::new(RefCell::new(Prefs::load(&file)));
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("review".into());
        let job = album("done", 2, 2);
        let engine = Recorder::new(album("done", 2, 2), read_album());
        let _ctl = install_for_test(&app, engine, job, settings(), Some(prefs));
        assert_eq!(
            app.global::<ReviewTopState>().get_cell(),
            4.0,
            "the slider opens at the stored step"
        );
        app.global::<ReviewTopState>().invoke_cell_changed(0);
        assert_eq!(
            Prefs::load(&file).cell("bursts"),
            120.0,
            "and a step writes it back (the least burst step)"
        );
        let _ = std::fs::remove_file(&file);
    }

}
