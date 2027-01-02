// SPDX-License-Identifier: AGPL-3.0-or-later

//! Review's top bar: the album's name and how far it is, the status menu, the
//! search, the group and the order, the main button and the Shoot menu.
//!
//! `ui/panel/review-top.slint` draws what this fills. The bar holds no photos.
//! The Review body owns them and hands over what it counted on them after every
//! change ([`counted`], a [`Tally`]); the job board says when the album's row or
//! the work on it is another ([`board_changed`]).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use conrod_core::workflow::WorkflowSpec;
use conrod_view::album::{album_lanes, album_preset, album_setting, album_workflow};
use conrod_view::album_tally::Tally;
use conrod_view::apply::files_line;
use conrod_view::engine_text::engine_text_str;
use conrod_view::i18n::{fmt_number, t, tn};
use conrod_view::identify::identify_scope_of;
use conrod_view::job_state::operations_from_status;
use conrod_view::rerun::{
    any_rerun_running, grouping_cars, rerun_hint, rerun_label, rerun_started_text, running_rerun,
    RERUN_STAGES,
};
use conrod_view::subjects::{subject_words, SubjectWords};
use conrod_view::types::Job;
use conrod_view::wizard::WIZARD_GROUPS;
use conrod_view::workflow::{
    pipeline_steps, workflow_includes_cull, workflow_includes_identify, workflow_mode_of,
    PipelineState,
};
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::bridge::api::Api;
use crate::bridge::exec::Exec;
use crate::models::write_rows;
use crate::prefs::Prefs;
use crate::screens::{identifications, programs};
use crate::EngineApi;
use crate::{App, ReviewBodyState, ReviewMenuRow, ReviewStepSeg, ReviewTopState, Shell, Status};

/// What the main button does: the next thing this album needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Primary {
    Cull,
    Identify,
    /// The Scan page, while the album is read.
    Watch,
    Accept,
    Export,
}

/// The album and the bar's own choices, shared by the Slint callbacks.
struct State {
    /// The album's row, as the job board last had it.
    job: Job,
    settings: Value,
    /// Declarative workflow from `ReviewPayload.workflow`, when in hand.
    workflow: Option<WorkflowSpec>,
    /// What is on its photos, as the body last counted it.
    tally: Tally,
    /// The engine's background work (`Status.operations`).
    operations: Vec<String>,
    grouping: String,
    sort: String,
    search: String,
    cell: usize,
    auto_advance: bool,
    cross_stacks: bool,
    /// The reset waiting for its confirmation; "" for none.
    reset: String,
    last_action: String,
}

/// The lists the bar shows, written in place: a menu that is open while the
/// album changes under it keeps its rows.
#[derive(Default)]
struct Rows {
    steps: Rc<VecModel<ReviewStepSeg>>,
    group_ids: Rc<VecModel<SharedString>>,
    group_labels: Rc<VecModel<SharedString>>,
    order_ids: Rc<VecModel<SharedString>>,
    order_labels: Rc<VecModel<SharedString>>,
    step_items: Rc<VecModel<ReviewMenuRow>>,
    action_items: Rc<VecModel<ReviewMenuRow>>,
    manage_items: Rc<VecModel<ReviewMenuRow>>,
    view_items: Rc<VecModel<ReviewMenuRow>>,
}

/// The Review bar's controller.
pub struct ReviewCtl {
    app: slint::Weak<App>,
    api: Api,
    /// Runs the bar's commands off the window's thread. A test has none: its
    /// window has no loop to bring a reply.
    exec: Option<Exec>,
    /// A command is out: the main button waits for it.
    asking: Cell<bool>,
    /// The album on show: follows the Review body's switch (one shared
    /// `Shell.job` path for the page), not only the job read at install.
    album: Cell<i64>,
    state: RefCell<State>,
    rows: Rows,
    /// The prefs file: the burst cell size (`conrod.cell.bursts`) and the two
    /// switches of the Shoot menu survive a restart in it.
    prefs: Option<Rc<RefCell<Prefs>>>,
}

/// The two switches under "While you review", on until turned off.
const AUTO_ADVANCE: &str = "conrod.autoAdvance";
const CROSS_STACKS: &str = "conrod.crossStacks";

thread_local! {
    /// The installed bar, for the Review body's count, the job board and the
    /// replies of its own commands.
    static LIVE: RefCell<Option<std::rc::Weak<ReviewCtl>>> =
        const { RefCell::new(None) };
}

fn live() -> Option<Rc<ReviewCtl>> {
    LIVE.with(|live| live.borrow().as_ref().and_then(|weak| weak.upgrade()))
}

/// The stored burst cell's index (React's `cellIndex(cell)`), or the
/// default step when no prefs were handed over.
fn stored_cell(prefs: &Option<Rc<RefCell<Prefs>>>) -> usize {
    let default =
        conrod_view::layout::cell_index("bursts", conrod_view::layout::DEFAULT_CELL_BURSTS);
    prefs.as_ref().map_or(default, |prefs| {
        conrod_view::layout::cell_index("bursts", prefs.borrow().cell("bursts"))
    })
}

fn stored_switch(prefs: &Option<Rc<RefCell<Prefs>>>, key: &str) -> bool {
    prefs
        .as_ref()
        .is_none_or(|prefs| prefs.borrow().get(key) != Some("0"))
}

/// The engine's background work, as the window has it.
fn operations_of(app: &App) -> Vec<String> {
    app.global::<Status>()
        .get_operations()
        .iter()
        .map(|key| key.to_string())
        .collect()
}

// ---- the album's own values ----------------------------------------------

/// The album's own value, else the library's.
fn album_value(state: &State, key: &str) -> Option<Value> {
    album_setting(Some(&state.job), key, Some(&state.settings))
}

fn album_str(state: &State, key: &str) -> Option<String> {
    album_value(state, key).and_then(|value| value.as_str().map(str::to_string))
}

fn album_flag(state: &State, key: &str) -> Option<bool> {
    album_value(state, key).and_then(|value| value.as_bool())
}

fn count(n: i64) -> String {
    fmt_number(n as f64)
}

fn preset_of(state: &State) -> String {
    album_preset(&state.job, &state.settings)
}

fn lanes_of(state: &State) -> conrod_core::profile::Lanes {
    album_lanes(&state.job, &state.settings)
}

/// React's `profileLabel` (`types.ts:517-525`): a group's own title, or
/// "Group · type" for one of its choices.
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

fn scanning(state: &State) -> bool {
    state.job.status == "scanning"
}

/// Its subjects are read by themselves: Review stays open meanwhile.
fn identifying(state: &State) -> bool {
    operations_from_status(&state.operations, &[])
        .iter()
        .any(|work| work.job == state.job.id && work.reads())
}

fn busy(state: &State) -> bool {
    scanning(state) || identifying(state)
}

fn workflow_spec(state: &State) -> WorkflowSpec {
    state
        .workflow
        .clone()
        .unwrap_or_else(|| album_workflow(Some(&state.job), Some(&state.settings)))
}

fn workflow_of(state: &State) -> &'static str {
    let value = album_str(state, "workflow_mode");
    workflow_mode_of(value.as_deref())
}

fn scope_of(state: &State) -> &'static str {
    let value = album_str(state, "identify_scope");
    identify_scope_of(value.as_deref())
}

/// The subjects Identify would read next, on the album's own scope.
fn scope_eligible(state: &State) -> i64 {
    if scope_of(state) == "everything" {
        state.tally.unread
    } else {
        state.tally.unread_on_keepers
    }
}

/// Every photo has been through the scan, the ones it could not read included.
fn scanned(state: &State) -> bool {
    state.job.total > 0 && state.tally.pending == 0 && !scanning(state)
}

// ---- the primary action ---------------------------------------------------

/// The main button: what it does, its words, its tip, and whether it can be
/// pressed.
fn primary_of(state: &State) -> (Primary, String, String, bool) {
    let spec = workflow_spec(state);
    let workflow = workflow_of(state);
    let allow_identify = spec.runs_identify() && workflow_includes_identify(Some(workflow));
    let scope = scope_of(state);
    let eligible = scope_eligible(state);
    let subject = subject_of(state);
    if !busy(state) && state.tally.pending > 0 && workflow_includes_cull(Some(workflow)) {
        return (
            Primary::Cull,
            t(
                "Suggest keepers ({count})",
                Some(&[("count", count(state.tally.pending))]),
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
            Primary::Watch,
            t("Show progress", None, None),
            t(
                "Conrod is reading this album. See how far it is.",
                None,
                None,
            ),
            true,
        );
    }
    if !busy(state) && eligible > 0 && allow_identify {
        let tip = if state.tally.read {
            tn(
                "{n} subject found since this album was identified; read only those",
                "{n} subjects found since this album was identified; read only those",
                eligible as f64,
                Some(&[("n", count(eligible))]),
                None,
            )
        } else if scope == "everything" {
            t(
                "Read {fields} on every subject, rejects included",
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
    if allow_identify && state.tally.unaccepted > 0 {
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
        export_hint(),
        true,
    )
}

fn export_hint() -> String {
    t(
        "Put the stars, labels and keywords into the photos' files",
        None,
        None,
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

/// The status line over the stepper's menu: when the files are written.
fn step_status(state: &State) -> String {
    let mut text = files_line(album_flag(state, "auto_apply") != Some(false));
    if state.tally.unreadable > 0 {
        if !text.is_empty() {
            text.push_str(" · ");
        }
        text.push_str(&unreadable_phrase(state.tally.unreadable));
    }
    text
}

/// How many photos the scan could not read, in the short words the steps
/// strip and its menu share.
fn unreadable_phrase(n: i64) -> String {
    t("{count} unreadable", Some(&[("count", count(n))]), None)
}

/// Whether the album's job row lists this identify stage as one it does not
/// run (`ocr`, `decision`, `vision`; the engine writes them as
/// `identify:ocr` and so on).
fn stage_off(state: &State, stage: &str) -> bool {
    state
        .job
        .identify_off
        .iter()
        .any(|key| key == stage || key.strip_prefix("identify:") == Some(stage))
}

/// A rule between two groups of rows, never leading the menu.
fn rule(rows: &mut Vec<ReviewMenuRow>) {
    if !rows.is_empty() {
        rows.push(divider());
    }
}

/// The status menu: what is new, then what can be run again. A step that runs
/// again anywhere blocks the next one.
fn step_items(state: &State) -> Vec<ReviewMenuRow> {
    let spec = workflow_spec(state);
    let new_to_read = state.tally.unread_on_keepers;
    let stale = album_flag(state, "native_identify_stale").unwrap_or(false);
    let subject = subject_of(state);
    let mut rows = Vec::new();
    if identifying(state) {
        rows.push(item(
            "watch_identify",
            t("Show progress", None, None),
            t(
                "Conrod is reading this album. See how far it is.",
                None,
                None,
            ),
            "",
            true,
            false,
        ));
    }
    if spec.runs_identify() && state.tally.read && !identifying(state) && (new_to_read > 0 || stale)
    {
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
                t("Read the new ones", None, None),
                "",
                "",
                true,
                false,
            ));
        }
        rows.push(item(
            "skip_new",
            t("Skip", None, None),
            t(
                "Reads nothing; what was read so far stays as it is",
                None,
                None,
            ),
            "",
            true,
            false,
        ));
    }
    if scanned(state) {
        rule(&mut rows);
        rows.push(item(
            "rescan",
            t("Scan again", None, None),
            t(
                "Measures and rates every photo again. Your stars, picks and edits stay.",
                None,
                None,
            ),
            "",
            !stopped(state),
            false,
        ));
    }
    let rerun = rerun_items(state);
    if !rerun.is_empty() {
        rule(&mut rows);
        rows.push(header(t("Run one step again", None, None)));
        rows.extend(rerun);
    }
    rows
}

/// Whether nothing can be run again now: this album is at work, or a step of
/// any album runs again.
fn stopped(state: &State) -> bool {
    busy(state)
        || any_rerun_running(Some(&state.operations))
        || grouping_cars(&state.operations, state.job.id)
}

/// The steps this album has been through.
fn rerun_items(state: &State) -> Vec<ReviewMenuRow> {
    let spec = workflow_spec(state);
    let workflow = workflow_of(state);
    let moments = lanes_of(state).moments_detect;
    let vehicles = vehicle_browse(state);
    let scan_done = scanned(state);
    let stopped = stopped(state);
    let subject = subject_of(state);
    let mut rows = Vec::new();
    for stage in RERUN_STAGES {
        let offered = match stage {
            "detect" => scan_done && spec.runs_detect(),
            "rate" | "pick" => scan_done,
            "tag_angles" => scan_done && spec.runs_shot_tagger(),
            "read_plates" => scan_done && spec.runs_frame_plates(),
            "identify" => {
                spec.runs_identify()
                    && workflow_includes_identify(Some(workflow))
                    && state.tally.subjects
            }
            "moments" => spec.runs_detect() && moments,
            _ => false,
        };
        if !offered {
            continue;
        }
        // A stage the album switched off cannot run again: the row says why
        // where its description would be.
        let reason = match stage {
            "identify"
                if stage_off(state, "ocr")
                    && stage_off(state, "decision")
                    && stage_off(state, "vision") =>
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
    if spec.runs_detect() && vehicles && !rows.is_empty() {
        rows.push(divider());
        rows.push(item(
            "group",
            regroup_label(state),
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

fn regroup_label(state: &State) -> String {
    t(
        "Regroup {subjects}",
        Some(&[("subjects", t(subject_of(state).many, None, None))]),
        None,
    )
}

/// The menu beside the main button.
fn action_items(state: &State) -> Vec<ReviewMenuRow> {
    let spec = workflow_spec(state);
    let workflow = workflow_of(state);
    let keepers = state.tally.unread_on_keepers;
    let everything = state.tally.unread;
    let eligible = scope_eligible(state);
    let badge = |n: i64| if n > 0 { count(n) } else { String::new() };
    let subject = subject_of(state);
    let stopped = busy(state);
    let working = identifying(state);
    let mut rows = Vec::new();
    if workflow_includes_cull(Some(workflow)) {
        let n = state.tally.pending;
        rows.push(item(
            "cull",
            t("Suggest keepers", None, None),
            t(
                "Check sharpness and keepers again for the photos not yet decided",
                None,
                None,
            ),
            badge(n),
            !stopped && n > 0,
            false,
        ));
    }
    if spec.runs_identify() && workflow_includes_identify(Some(workflow)) {
        rows.push(item(
            "identify_keepers",
            t("Identify keepers", None, None),
            t(
                "Read plates, numbers and the {subject} on your keeper, or the suggested one",
                Some(&[("subject", t(subject.one, None, None))]),
                None,
            ),
            badge(keepers),
            !stopped && !working && keepers > 0,
            false,
        ));
        rows.push(item(
            "identify_everything",
            t("Identify everything", None, None),
            t(
                "Read every subject, rejects included; bystanders skipped",
                None,
                None,
            ),
            badge(everything),
            !stopped && !working && everything > 0,
            false,
        ));
        rows.push(item(
            "skip_identify",
            t("Skip identify", None, None),
            t(
                "Accepts what was found as it stands; nothing is read",
                None,
                None,
            ),
            badge(eligible),
            !stopped && !working && state.tally.read && eligible > 0,
            false,
        ));
        rows.push(item(
            "identified",
            t("Identifications…", None, None),
            t(
                "See what was read on each photo, and accept it one by one",
                None,
                None,
            ),
            "",
            state.tally.readings,
            false,
        ));
        rows.push(item(
            "accept_all",
            t("Accept all identifications", None, None),
            t(
                "Accept everything found in this album that you have not checked",
                None,
                None,
            ),
            badge(state.tally.unaccepted),
            state.tally.unaccepted > 0,
            false,
        ));
    }
    rows.push(item(
        "write",
        t("Export…", None, None),
        export_hint(),
        "",
        true,
        false,
    ));
    rows
}

/// The Shoot menu (`Review.tsx:976-1054`).
fn manage_items(state: &State) -> Vec<ReviewMenuRow> {
    let profile = profile_label(&preset_of(state));
    let programs = programs::known();
    let mut rows = vec![
        item(
            "shoot_settings",
            t("Shoot type and settings…", None, None),
            t(
                "Shoot type: {type}",
                Some(&[("type", t(&profile, None, None))]),
                None,
            ),
            "",
            true,
            false,
        ),
        item(
            "rename",
            t("Rename album…", None, None),
            "",
            "",
            true,
            false,
        ),
        item(
            "stats",
            t("Album statistics…", None, None),
            t("Photos, gear, exposure and quality", None, None),
            "",
            true,
            false,
        ),
    ];
    rows.push(item(
        "apply_preset",
        t("Apply a preset…", None, None),
        t(
            "Look through your presets and apply one to this album's photos",
            None,
            None,
        ),
        "",
        true,
        false,
    ));
    if programs.greycard.ui_found {
        rows.push(item(
            "greycard",
            t("Open in Greycard", None, None),
            t(
                "The album's folder, to work on its photos there",
                None,
                None,
            ),
            "",
            true,
            false,
        ));
    }
    if programs.darktable.ui_found {
        rows.push(item(
            "open_darktable",
            t("Open in darktable", None, None),
            t(
                "The album's folder, to work on its photos there",
                None,
                None,
            ),
            "",
            true,
            false,
        ));
    }
    if programs.lightroom.used() {
        rows.push(item(
            "open_lightroom",
            t("Open in Lightroom", None, None),
            t("Send this album folder to Lightroom Classic", None, None),
            "",
            true,
            false,
        ));
    }
    rows.push(item(
        "lightroom_import",
        t("Bring in stars and flags…", None, None),
        t(
            "Read stars, flags and colour labels from Lightroom, Greycard or darktable",
            None,
            None,
        ),
        "",
        true,
        false,
    ));
    let spec = workflow_spec(state);
    rows.extend([
        divider(),
        header(t("While you review", None, None)),
        choice(
            "check",
            "toggle_auto_advance",
            t("Auto-advance after P and X", None, None),
            t(
                "P goes to the next burst, X to the next undecided photo",
                None,
                None,
            ),
            state.auto_advance,
        ),
        choice(
            "check",
            "toggle_cross_stacks",
            t("Arrow keys continue into the next burst", None, None),
            t(
                "→ on a burst’s last photo opens the next burst; ← on its first goes back",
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
            t(
                "Clears the stars you gave; Conrod's measured stars come back",
                None,
                None,
            ),
            "",
            true,
            false,
        ),
    ]);
    if spec.runs_identify() {
        rows.push(item(
            "reset_identifications",
            t("Remove all identifications…", None, None),
            t(
                "Clears plates, numbers, and detected subject names",
                None,
                None,
            ),
            "",
            true,
            false,
        ));
    }
    if spec.runs_detect() {
        rows.push(item(
            "reset_detections",
            t("Reset detections & crops…", None, None),
            t("Removes the boxes and saved crops", None, None),
            "",
            true,
            false,
        ));
    }
    rows.push(item(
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
    ));
    rows
}

fn group_choices(state: &State) -> Vec<(&'static str, String)> {
    let mut choices = vec![("bursts", t("Bursts", None, None))];
    if state.tally.dupes {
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
    if state.tally.numbers {
        choices.push(("car", t("By race number", None, None)));
    } else if state.tally.plates {
        choices.push(("car", t("By number plate", None, None)));
    }
    if state.tally.taste {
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
/// wonder why the button did nothing.
fn identify_said(app: &App, reply: &Value) {
    if reply.get("skipped").and_then(Value::as_bool) == Some(true) {
        let reason = reply
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("Every identify stage is off, so there is nothing to run.");
        crate::toast(app, &engine_text_str(reason), true);
    }
}

impl ReviewCtl {
    fn new(
        app: &App,
        engine: Arc<dyn EngineApi>,
        exec: Option<Exec>,
        album: i64,
        job: Job,
        settings: Value,
        prefs: Option<Rc<RefCell<Prefs>>>,
    ) -> Rc<ReviewCtl> {
        let ctl = Rc::new(ReviewCtl {
            app: app.as_weak(),
            api: Api::new(engine),
            exec,
            asking: Cell::new(false),
            album: Cell::new(album),
            state: RefCell::new(State {
                job,
                settings,
                workflow: None,
                tally: Tally::default(),
                operations: Vec::new(),
                grouping: "bursts".into(),
                sort: "frame".into(),
                search: String::new(),
                cell: stored_cell(&prefs),
                auto_advance: stored_switch(&prefs, AUTO_ADVANCE),
                cross_stacks: stored_switch(&prefs, CROSS_STACKS),
                reset: String::new(),
                last_action: String::new(),
            }),
            rows: Rows::default(),
            prefs,
        });
        let ui = app.global::<ReviewTopState>();
        let rows = &ctl.rows;
        ui.set_steps(ModelRc::from(rows.steps.clone()));
        ui.set_group_options(ModelRc::from(rows.group_ids.clone()));
        ui.set_group_labels(ModelRc::from(rows.group_labels.clone()));
        ui.set_order_options(ModelRc::from(rows.order_ids.clone()));
        ui.set_order_labels(ModelRc::from(rows.order_labels.clone()));
        ui.set_step_items(ModelRc::from(rows.step_items.clone()));
        ui.set_action_items(ModelRc::from(rows.action_items.clone()));
        ui.set_manage_items(ModelRc::from(rows.manage_items.clone()));
        ui.set_view_items(ModelRc::from(rows.view_items.clone()));
        let body = app.global::<ReviewBodyState>();
        body.set_auto_advance(ctl.state().auto_advance);
        body.set_cross_stacks(ctl.state().cross_stacks);
        wire(&ctl);
        ctl.push();
        LIVE.with(|live| *live.borrow_mut() = Some(Rc::downgrade(&ctl)));
        ctl
    }

    fn state(&self) -> std::cell::RefMut<'_, State> {
        self.state.borrow_mut()
    }

    /// Follow the Review body to another album: its job row (or none when
    /// the jobs list does not know the album, so no previous album's
    /// overrides linger) and what is on its photos. Returns the group and the
    /// order the wall keeps: the ones in use, where this album has them too. A
    /// search was for something in the last one.
    fn follow(
        &self,
        album: i64,
        job: Option<Job>,
        tally: Tally,
        workflow: Option<WorkflowSpec>,
    ) -> (String, String) {
        self.album.set(album);
        let kept = {
            let mut state = self.state();
            state.job = job.unwrap_or_default();
            state.workflow = workflow;
            state.tally = tally;
            let kept = wall_choices(&state);
            (state.grouping, state.sort) = kept.clone();
            state.search.clear();
            kept
        };
        self.push();
        kept
    }

    /// Take the album's row and the engine's work as the job board has them.
    fn look(&self, app: &App) {
        let row = crate::job_board::job_of(self.album.get());
        let operations = operations_of(app);
        let moved = {
            let mut state = self.state();
            let row = row.filter(|row| *row != state.job);
            let moved = row.is_some() || operations != state.operations;
            if let Some(row) = row {
                state.job = row;
                state.workflow = None;
            }
            moved
        };
        if moved {
            self.push();
        }
    }

    /// Send `work` to the engine and hand its answer to `done`, back on the
    /// window's thread; an error is told as it is. The main button waits
    /// meanwhile, and what changed shows without waiting for the next beat.
    fn ask<T: Send + 'static>(
        &self,
        app: &App,
        action: &str,
        work: impl FnOnce(&Api) -> anyhow::Result<T> + Send + 'static,
        done: impl FnOnce(&App, &ReviewCtl, T) + Send + 'static,
    ) {
        self.set_last(app, action);
        let land = move |app: &App, ctl: &ReviewCtl, reply: anyhow::Result<T>| {
            ctl.asking.set(false);
            crate::job_board::read_soon();
            match reply {
                Ok(value) => done(app, ctl, value),
                Err(error) => crate::toast(app, &engine_text_str(&error.to_string()), true),
            }
            ctl.push();
        };
        let Some(exec) = &self.exec else {
            return land(app, self, work(&self.api));
        };
        self.asking.set(true);
        self.push();
        exec.run_or(
            app,
            move |engine| work(&Api::new(engine)),
            move |app, reply| {
                if let Some(ctl) = live() {
                    land(app, &ctl, reply);
                }
            },
            |app| {
                if let Some(ctl) = live() {
                    ctl.asking.set(false);
                    ctl.push();
                }
                crate::toast(
                    app,
                    &t("That did not work. Try it again.", None, None),
                    true,
                );
            },
        );
    }

    /// Read the subjects of `scope` nobody has read yet.
    fn identify(&self, app: &App, action: &str, scope: &'static str) {
        let album = self.album.get();
        self.ask(
            app,
            action,
            move |api| api.identify(album, Some(json!(scope)), true),
            |app, _, reply| identify_said(app, &reply),
        );
    }

    /// Keep a choice for the next start.
    fn remember(&self, change: impl FnOnce(&mut Prefs)) {
        let Some(prefs) = &self.prefs else { return };
        let mut prefs = prefs.borrow_mut();
        change(&mut prefs);
        if let Err(error) = prefs.flush() {
            eprintln!("Conrod: saving a choice of Review's bar: {error}");
        }
    }

    /// Search, group or sort the wall another way; the body does it.
    fn rescope(&self, app: &App, change: impl FnOnce(&mut State)) {
        change(&mut self.state());
        self.push();
        self.notify_filters(app);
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
        let (search, grouping, sort, cell) = {
            let state = self.state();
            (
                state.search.clone(),
                state.grouping.clone(),
                state.sort.clone(),
                state.cell as i32,
            )
        };
        app.global::<ReviewTopState>().invoke_filters_changed(
            search.into(),
            grouping.into(),
            sort.into(),
            cell,
        );
    }

    /// Fill every property the bar reads, and the four menus' rows.
    fn push(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        self.state().operations = operations_of(&app);
        let state = self.state.borrow();
        let ui = app.global::<ReviewTopState>();
        // A step that runs again stands in the pill for all of them.
        let running = running_rerun(Some(&state.operations), self.album.get())
            .map(|stage| rerun_label(Some(stage), vehicle_browse(&state)))
            .or_else(|| {
                grouping_cars(&state.operations, self.album.get()).then(|| regroup_label(&state))
            });
        let label = if state.job.label.is_empty() {
            t("Album", None, None)
        } else {
            state.job.label.clone()
        };
        let profile = profile_label(&preset_of(&state));
        let subject = subject_of(&state);
        let spec = workflow_spec(&state);
        let workflow = workflow_of(&state);
        let step_workflow = if spec.runs_identify() {
            workflow
        } else {
            "cull"
        };
        let working = identifying(&state);
        let eligible = scope_eligible(&state);
        let steps = pipeline_steps(
            Some(step_workflow),
            Some(PipelineState {
                scanned: scanned(&state),
                identified: eligible == 0 && state.tally.subjects,
                identifying: working,
                scanning: scanning(&state),
            }),
        );
        let mut segments: Vec<ReviewStepSeg> = steps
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
        if state.tally.unreadable > 0 {
            segments.push(ReviewStepSeg {
                label: unreadable_phrase(state.tally.unreadable).into(),
                state: "warn".into(),
            });
        }
        let new_to_read = if spec.runs_identify() && state.tally.read && !working && eligible > 0 {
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
        let groups_now = group_choices(&state);
        let orders_now = order_choices(&state);
        let (grouping_now, order_now) = wall_choices(&state);
        let stacked = grouping_now != "flat";
        let (kind, primary, tip, enabled) = primary_of(&state);

        ui.set_album(label.into());
        ui.set_album_tip(state.job.root.as_str().into());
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
                        ("reviewed", count(state.tally.bursts_done)),
                        ("total", count(state.tally.bursts)),
                    ]),
                    None,
                )
            } else {
                String::new()
            })
            .into(),
        );
        write_rows(&self.rows.steps, segments);
        ui.set_running(running.is_some());
        ui.set_running_label(running.unwrap_or_default().into());
        ui.set_new_to_read(new_to_read.into());
        ui.set_apply_line(step_status(&state).into());
        ui.set_search(state.search.clone().into());
        ui.set_group(state.grouping.clone().into());
        ui.set_order(state.sort.clone().into());
        let ids = |choices: &[(&'static str, String)]| {
            choices
                .iter()
                .map(|(id, _)| SharedString::from(*id))
                .collect()
        };
        let labels = |choices: &[(&'static str, String)]| {
            choices.iter().map(|(_, label)| label.into()).collect()
        };
        write_rows(&self.rows.group_ids, ids(&groups_now));
        write_rows(&self.rows.group_labels, labels(&groups_now));
        ui.set_group_index(
            groups_now
                .iter()
                .position(|(id, _)| *id == grouping_now)
                .unwrap_or(0) as i32,
        );
        write_rows(&self.rows.order_ids, ids(&orders_now));
        write_rows(&self.rows.order_labels, labels(&orders_now));
        ui.set_order_index(
            orders_now
                .iter()
                .position(|(id, _)| *id == order_now)
                .unwrap_or(0) as i32,
        );
        ui.set_cell(state.cell as f32);
        ui.set_primary(primary.into());
        ui.set_primary_tip(tip.into());
        ui.set_primary_enabled(enabled && !self.asking.get());
        ui.set_primary_export(kind == Primary::Export);
        ui.set_step_status(step_status(&state).into());
        write_rows(&self.rows.step_items, step_items(&state));
        write_rows(&self.rows.action_items, action_items(&state));
        write_rows(&self.rows.manage_items, manage_items(&state));
        write_rows(&self.rows.view_items, view_items(&state));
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
                let (kind, id, checked) = (row.kind.to_string(), row.id.to_string(), row.checked);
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
                app.global::<Shell>().invoke_open_scan(album as i32);
            }
            "rescan" => self.ask(
                app,
                id,
                move |api| api.rescan(album),
                move |app, _, _| crate::job_board::rescan_started(app, album),
            ),
            "identify_new" => {
                let scope = scope_of(&self.state());
                self.identify(app, id, scope);
            }
            "skip_new" => self.ask(
                app,
                id,
                move |api| api.skip_identify(album),
                |_, _, _| super::review::read_again(),
            ),
            "skip_identify" => self.ask(
                app,
                id,
                move |api| api.skip_identify(album),
                |app, _, reply| {
                    super::review::read_again();
                    let skipped = reply.get("skipped").and_then(Value::as_i64).unwrap_or(0);
                    crate::toast(
                        app,
                        &tn(
                            "Skipped. {n} subject accepted as it stands.",
                            "Skipped. {n} subjects accepted as they stand.",
                            skipped as f64,
                            Some(&[("n", count(skipped))]),
                            None,
                        ),
                        false,
                    );
                },
            ),
            // The photos nobody has measured yet: a scan, with its own page.
            "cull" => self.ask(
                app,
                id,
                move |api| api.scan(json!({ "jobId": album })),
                move |app, _, _| crate::job_board::rescan_started(app, album),
            ),
            "identify_keepers" => self.identify(app, id, "keepers"),
            "identify_everything" => self.identify(app, id, "everything"),
            "identified" => crate::open_sheet(app, "identifications"),
            "accept_all" => {
                let ids = super::review::unaccepted(album);
                let work = ids.clone();
                self.ask(
                    app,
                    id,
                    move |api| identifications::accept(api, album, &work),
                    move |app, _, ()| identifications::accepted(app, album, ids),
                );
            }
            "write" => crate::open_sheet(app, "export"),
            "shoot_settings" => crate::open_sheet(app, "shoot-settings"),
            "stats" => crate::open_sheet(app, "shoot-stats"),
            "lightroom_import" => crate::open_sheet(app, "lightroom-import"),
            "apply_preset" => super::presets::open(app),
            "greycard" => programs::open_album(app, album),
            "open_darktable" => programs::open_album_in(app, "darktable", album),
            "open_lightroom" => programs::open_album_in(app, "lightroom", album),
            "group" => self.ask(
                app,
                id,
                move |api| api.group(album),
                |app, ctl, _| {
                    let label = regroup_label(&ctl.state());
                    crate::toast(
                        app,
                        &t(
                            "{label} started. Progress in Activity.",
                            Some(&[("label", label)]),
                            None,
                        ),
                        false,
                    );
                },
            ),
            "rename" => {
                let label = self.state().job.label.clone();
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
                let current = self.state().job.label.clone();
                ui.set_renaming(false);
                let next = draft.trim().to_string();
                if next.is_empty() || next == current {
                    return;
                }
                let name = next.clone();
                self.ask(
                    app,
                    id,
                    move |api| api.rename_job(album, &next),
                    move |app, ctl, _| {
                        crate::job_board::patch_label(album, &name);
                        crate::job_board::publish(app);
                        ctl.state().job.label = name;
                        crate::toast(app, &t("Album renamed.", None, None), false);
                    },
                );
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
                            "This removes all {fields} read or typed in this album. Your photos and their stars are not touched.",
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
                        t("The album goes back to how it was before its first scan. Every measurement, star, pick, reject and identification in it is deleted, yours too. The album and its settings stay, ready to scan again. Your photos and their XMP files are not touched.", None, None),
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
                let done = match reset.as_str() {
                    "reset_ratings" => t("All ratings and rejections cleared.", None, None),
                    "reset_identifications" => subject_removed_done,
                    "reset_detections" => t("Detections and cached crops reset.", None, None),
                    "reset_album" => t("Album reset to its imported state.", None, None),
                    _ => return,
                };
                ui.set_open_menu("".into());
                ui.set_menu_cursor(-1);
                let action = reset.clone();
                self.ask(
                    app,
                    &action,
                    {
                        let reset = reset.clone();
                        move |api| match reset.as_str() {
                            "reset_ratings" => api.reset_ratings(album),
                            "reset_identifications" => api.reset_identifications(album),
                            "reset_detections" => api.reset_detections(album),
                            _ => api.reset_album(album),
                        }
                    },
                    move |app, ctl, _| {
                        if reset == "reset_album" {
                            super::review::album_reset(app, album);
                            crate::job_board::note_reset(album);
                            ctl.state().tally = Tally::default();
                            app.global::<Shell>().invoke_open_scan(album as i32);
                        } else {
                            super::review::invalidate_for_reload(app, album);
                            app.global::<Shell>().invoke_review_entered();
                        }
                        crate::toast(app, &done, false);
                    },
                );
            }
            _ => {
                if let Some(group) = id.strip_prefix("group_") {
                    self.rescope(app, |state| state.grouping = group.to_string());
                } else if let Some(order) = id.strip_prefix("order_") {
                    self.rescope(app, |state| state.sort = order.to_string());
                } else if let Some(stage) = id.strip_prefix("rerun_") {
                    let (stage, vehicles) = (stage.to_string(), vehicle_browse(&self.state()));
                    let started = rerun_started_text(&stage, vehicles);
                    self.ask(
                        app,
                        id,
                        move |api| api.rerun_stage(album, &stage, false, None),
                        move |app, _, _| crate::toast(app, &started, false),
                    );
                }
            }
        }
    }

    /// A checkbox or radio row was flipped.
    fn toggle(&self, app: &App, id: &str, on: bool) {
        let body = app.global::<ReviewBodyState>();
        let key = match id {
            "toggle_auto_advance" => {
                self.state().auto_advance = on;
                body.set_auto_advance(on);
                AUTO_ADVANCE
            }
            "toggle_cross_stacks" => {
                self.state().cross_stacks = on;
                body.set_cross_stacks(on);
                CROSS_STACKS
            }
            _ => return self.pick(app, id),
        };
        self.remember(|prefs| prefs.set(key, if on { "1" } else { "0" }));
        self.push();
    }
}

// ---- install -------------------------------------------------------------

/// Install the bar (on every run, at engine adoption). The album the shell
/// has open is the album on screen, else the engine list's first, as the
/// mock's Library would open it. `prefs` carries the stored burst cell size,
/// when the host has a data root to read it from.
#[cfg(test)]
pub fn install(app: &App, engine: Option<Arc<dyn EngineApi>>, prefs: Option<Rc<RefCell<Prefs>>>) {
    install_adopting(app, engine, prefs, None);
}

/// [`install`], taking the album rows and the settings from the read the
/// window already holds (`adopt`): on a real library those are seconds of
/// queries that would otherwise run again on the window's thread.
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
        .or_else(|| api.jobs().ok().and_then(|jobs| jobs.as_array().cloned()))
        .unwrap_or_default();
    let job = crate::screens::review_sheets::selected_job(app, &jobs)
        .and_then(|job| serde_json::from_value::<Job>(job).ok());
    let settings = adopt
        .map(|adopt| adopt.settings())
        .or_else(|| {
            api.bootstrap()
                .ok()
                .and_then(|value| value.get("settings").cloned())
        })
        .unwrap_or(Value::Null);
    let album = job.as_ref().map_or(-1, |job| job.id);
    if album >= 0 {
        app.global::<Shell>().set_job(album as i32);
    }
    let exec = Some(Exec::new(engine.clone()));
    ReviewCtl::new(
        app,
        engine,
        exec,
        album,
        job.unwrap_or_default(),
        settings,
        prefs,
    );
}

/// The Review body moved to another album: its row and what is on its photos,
/// so the title, shoot type, crumb and menus follow the same `Shell.job` switch.
/// Returns the group and the order for its wall.
pub(super) fn album_changed(
    album: i64,
    job: Option<Job>,
    tally: Tally,
    workflow: Option<WorkflowSpec>,
) -> Option<(String, String)> {
    Some(live()?.follow(album, job, tally, workflow))
}

/// What the Review body now counts on the album's photos.
pub(super) fn counted(album: i64, tally: Tally) {
    let Some(ctl) = live().filter(|ctl| ctl.album.get() == album) else {
        return;
    };
    if ctl.state().tally != tally {
        ctl.state().tally = tally;
        ctl.push();
    }
}

/// The job board was written: the album's row or the work on it may be another.
pub fn board_changed(app: &App) {
    if let Some(ctl) = live() {
        ctl.look(app);
    }
}

/// Another photo program is known to be here, or none is any more.
pub(super) fn programs_changed() {
    if let Some(ctl) = live() {
        ctl.push();
    }
}

/// The library's settings were saved, which an album falls back on.
pub(super) fn settings_saved(settings: &Value) {
    if let Some(ctl) = live() {
        {
            let mut state = ctl.state();
            state.settings = settings.clone();
            state.workflow = None;
        }
        ctl.push();
    }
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
            if let Some(app) = weak.upgrade() {
                ctl.rescope(&app, |state| state.grouping = id.to_string());
            }
        });
    }
    {
        let ctl = ctl.clone();
        let weak = ctl.app.clone();
        ui.on_sort_picked(move |id| {
            if let Some(app) = weak.upgrade() {
                ctl.rescope(&app, |state| state.sort = id.to_string());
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
            let width = conrod_view::layout::BURST_CELL_STEPS
                .get(at)
                .copied()
                .unwrap_or(conrod_view::layout::DEFAULT_CELL_BURSTS);
            ctl.remember(|prefs| prefs.set_cell("bursts", width));
            if let Some(app) = weak.upgrade() {
                ctl.notify_filters(&app);
            }
        });
    }
    // The grid foot bar's size slider: the same step, through the same path.
    if let Some(app) = ctl.app.upgrade() {
        let weak = ctl.app.clone();
        app.global::<crate::ReviewBodyState>()
            .on_cell_changed(move |index| {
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
            if ctl.asking.get() {
                return;
            }
            let (kind, scope) = {
                let state = ctl.state();
                (primary_of(&state).0, scope_of(&state))
            };
            match kind {
                Primary::Cull => ctl.pick(&app, "cull"),
                Primary::Identify => ctl.identify(&app, "identify", scope),
                Primary::Watch => ctl.pick(&app, "watch_identify"),
                Primary::Accept => ctl.pick(&app, "accept_all"),
                Primary::Export => crate::open_sheet(&app, "export"),
            }
        });
    }
    {
        let ctl = ctl.clone();
        let weak = ctl.app.clone();
        ui.on_menu_picked(move |id| {
            if let Some(app) = weak.upgrade() {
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

/// Install the bar over a given engine, album row and settings, for a test:
/// its commands run in place, and with no body it counts the photos itself.
#[cfg(test)]
pub fn install_for_test(
    app: &App,
    engine: Arc<dyn EngineApi>,
    job: Value,
    settings: Value,
    prefs: Option<Rc<RefCell<Prefs>>>,
) -> Rc<ReviewCtl> {
    let job: Job = serde_json::from_value(job).expect("an album's row");
    let album = job.id;
    let review = engine.review(album).unwrap_or_default();
    let tally = tally_of(&review);
    let workflow = review.workflow.clone();
    let ctl = ReviewCtl::new(app, engine, None, album, job, settings, prefs);
    ctl.state().workflow = workflow;
    counted(album, tally);
    ctl.push();
    ctl
}

#[cfg(test)]
fn tally_of(review: &conrod_view::types::Review) -> Tally {
    let facts = conrod_view::review::build_facts(review);
    let keepers = conrod_view::stacks::keeper_ids(&review.frames, &facts);
    Tally::of(review, &facts, &keepers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::Mutex;

    use conrod_view::types::{Review, ReviewDetection, ReviewFrame, ReviewPayload};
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
    /// "Suggest keepers (2)" and no reading at all.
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

    use crate::testing::{at, click, click_label, settle};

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
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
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
    fn an_unmeasured_album_offers_to_suggest_keepers_and_an_unaccepted_read_offers_accept_all() {
        let (app, _engine, _ctl) = bar(culling_album());
        assert_eq!(
            app.global::<ReviewTopState>().get_primary(),
            "Suggest keepers (2)"
        );

        let (app, _engine, _ctl) = bar(read_album());
        assert_eq!(app.global::<ReviewTopState>().get_primary(), "Accept all");
    }

    #[test]
    fn an_unreadable_photo_is_shown_in_the_step_strip_and_its_menu_status() {
        let (app, _engine, _ctl) = bar(culling_album());
        counted(
            1,
            Tally {
                unreadable: 1,
                ..Tally::default()
            },
        );
        let ui = app.global::<ReviewTopState>();
        let steps = ui.get_steps();
        let last = steps.row_data(steps.row_count() - 1).unwrap();
        assert_eq!(last.label.as_str(), "1 unreadable");
        assert_eq!(last.state.as_str(), "warn");
        assert!(
            ui.get_apply_line().contains("1 unreadable"),
            "{}",
            ui.get_apply_line()
        );
        counted(1, Tally::default());
        assert_eq!(
            app.global::<ReviewTopState>().get_steps().row_count(),
            3,
            "a clean album drops the warning"
        );
    }

    #[test]
    fn the_stepper_menu_carries_the_apply_note_and_scans_the_album_again() {
        let (app, engine, _ctl) = bar(read_album());
        let opened = Rc::new(std::cell::Cell::new(0));
        let seen = opened.clone();
        app.global::<Shell>().on_open_scan(move |job| seen.set(job));
        click_label(&app, "Processing pipeline");
        let ui = app.global::<ReviewTopState>();
        assert_eq!(ui.get_open_menu(), "steps");
        // React's note is the menu's header, once, and not one of its rows.
        assert!(
            ui.get_step_status().contains("written after each scan"),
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
            rows.row_data(0).unwrap().id.as_str(),
            "rescan",
            "no rule leads the menu"
        );
        click_label(&app, "Scan again");
        assert!(engine.actions().iter().any(|action| action == "rescan"));
        assert_eq!(opened.get(), 1, "its progress is its page");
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
        ctl.state().job.identify_off = vec![
            "identify:ocr".into(),
            "identify:decision".into(),
            "identify:vision".into(),
        ];
        ctl.push();
        let identify = row_of(&app, "rerun_identify");
        assert!(!identify.enabled, "every reader is off");
        assert_eq!(identify.hint, "OCR, Decision and Vision are off");
        ctl.state().job.identify_off = vec!["decision".into()];
        ctl.push();
        assert!(
            row_of(&app, "rerun_identify").enabled,
            "one reader is still on"
        );
    }

    #[test]
    fn no_row_of_the_stepper_menu_runs_past_its_row_or_the_plate() {
        use i_slint_backend_testing::ElementHandle;
        for theme in ["charcoal", "light"] {
            let (app, _engine, ctl) = bar(read_album());
            app.global::<crate::Theme>().set_name(theme.into());
            ctl.state().job.identify_off = vec!["identify:decision".into()];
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
                    assert!(
                        hsize.height <= 2.0 * line + 0.5,
                        "{theme}: a hint over two lines"
                    );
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
    fn the_bar_follows_its_album_and_the_work_on_it() {
        let (app, _engine, _ctl) = bar(read_album());
        let ui = app.global::<ReviewTopState>();
        assert_eq!(ui.get_reviewed(), " · Bursts reviewed: 0 of 1");
        let show = |work: &[&str], own: Value| {
            app.global::<Status>()
                .set_operations(ModelRc::new(VecModel::from(
                    work.iter()
                        .map(|key| SharedString::from(*key))
                        .collect::<Vec<_>>(),
                )));
            crate::job_board::set_rows(vec![Job {
                id: 1,
                label: "Wakefield".into(),
                status: "done".into(),
                total: 2,
                done: 2,
                settings_json: Some(own.to_string()),
                ..Job::default()
            }]);
            crate::job_board::publish(&app);
        };
        show(&["Identifying:2"], settings());
        assert_eq!(ui.get_album(), "Wakefield");
        assert_ne!(ui.get_primary(), "Show progress", "another album is read");
        show(&["Identifying:1"], settings());
        assert_eq!(ui.get_primary(), "Show progress");
        let opened = Rc::new(Cell::new(-1));
        let note = opened.clone();
        app.global::<Shell>().on_open_scan(move |job| note.set(job));
        ui.invoke_primary_clicked();
        assert_eq!(opened.get(), 1);
        // Its settings are saved: another shoot type, and nothing to identify.
        show(
            &[],
            json!({ "workflow_mode": "cull", "scan_profile": "wildlife" }),
        );
        assert_eq!(ui.get_primary(), "Export");
        assert!(ui.get_primary_enabled());
        assert_eq!(ui.get_steps().row_count(), 2);
        assert_eq!(ui.get_shoot_type(), profile_label("wildlife"));
        // The photos change under it.
        counted(
            1,
            Tally {
                bursts: 3,
                bursts_done: 2,
                ..Tally::default()
            },
        );
        assert_eq!(ui.get_reviewed(), " · Bursts reviewed: 2 of 3");
        counted(2, Tally::default());
        assert_eq!(
            ui.get_reviewed(),
            " · Bursts reviewed: 2 of 3",
            "another album's"
        );
    }

    #[test]
    fn regrouping_the_cars_is_about_the_cars_and_shows_while_it_runs() {
        let (app, engine, ctl) = bar(read_album());
        ctl.pick(&app, "group");
        assert_eq!(engine.actions().last().map(String::as_str), Some("group"));
        app.global::<Status>()
            .set_operations(ModelRc::new(VecModel::from(vec![SharedString::from(
                "Grouping vehicles:1",
            )])));
        ctl.look(&app);
        let ui = app.global::<ReviewTopState>();
        assert_eq!(ui.get_running_label(), "Regroup vehicles");
        assert!(!row_of(&app, "group").enabled);
        assert!(!row_of(&app, "rescan").enabled);
    }

    #[test]
    fn the_first_click_beside_the_main_button_opens_its_menu() {
        let (app, _engine, _ctl) = bar(read_album());
        click_label(&app, "More actions");
        assert_eq!(app.global::<ReviewTopState>().get_open_menu(), "actions");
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
                assert!(
                    button.x > plate.x && button.y > plate.y,
                    "{label} starts inside the plate"
                );
                assert!(
                    button.x + bounds.width < plate.x + size.width,
                    "{label} fits to the right"
                );
                assert!(
                    button.y + bounds.height < plate.y + size.height,
                    "{label} fits at the bottom"
                );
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
        assert!(!engine
            .actions()
            .iter()
            .any(|action| action == "reset_album"));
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
            assert_eq!(
                ui.get_open_menu().as_str(),
                "steps",
                "a {kind} row stays open"
            );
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

        let kept = ctl.follow(2, None, tally_of(&read_album()), None);
        assert_eq!(
            kept,
            ("bursts".into(), "car".into()),
            "no duplicates here, but numbers"
        );
        assert_eq!((ui.get_group_index(), ui.get_order_index()), (0, 4));
        assert_eq!(ui.get_search(), "");
        let kept = ctl.follow(3, None, tally_of(&culling_album()), None);
        assert_eq!(kept, ("bursts".into(), "frame".into()), "no numbers either");
    }

    #[test]
    fn the_switches_of_the_shoot_menu_survive_a_restart() {
        let file =
            std::env::temp_dir().join(format!("conrod-switches-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let start = || {
            let app = window();
            let ctl = install_for_test(
                &app,
                Recorder::new(album("done", 2, 2), read_album()),
                album("done", 2, 2),
                settings(),
                Some(Rc::new(RefCell::new(Prefs::load(&file)))),
            );
            (app, ctl)
        };
        let (app, ctl) = start();
        ctl.toggle(&app, "toggle_auto_advance", false);
        let (app, ctl) = start();
        let body = app.global::<ReviewBodyState>();
        assert!(!body.get_auto_advance());
        assert!(body.get_cross_stacks(), "on until turned off");
        ctl.toggle(&app, "toggle_auto_advance", true);
        let (app, _ctl) = start();
        assert!(app.global::<ReviewBodyState>().get_auto_advance());
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn the_cell_slider_persists_and_reopens_at_the_stored_step() {
        let file =
            std::env::temp_dir().join(format!("conrod-l77-cell-{}.json", std::process::id()));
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

    #[test]
    fn the_shoot_menu_always_offers_presets_and_greycard_only_with_its_window() {
        let (app, _engine, ctl) = bar(read_album());
        let found = |cli_found: bool, ui_found: bool| {
            serde_json::from_value::<conrod_view::programs::Programs>(json!({
                "lightroom": { "found": false, "asked": false, "plugin": false },
                "greycard": {
                    "cli_found": cli_found, "cli_version": "greycard 0.13.1",
                    "ui_found": ui_found
                },
            }))
            .unwrap()
        };
        let manage = |app: &App| -> Vec<(String, String)> {
            ctl.push();
            let rows = app.global::<ReviewTopState>().get_manage_items();
            (0..rows.row_count())
                .filter_map(|at| rows.row_data(at))
                .map(|row| (row.id.to_string(), row.label.to_string()))
                .collect()
        };

        // The presets work with any program, or none: always there.
        for (cli, ui) in [(false, false), (true, false), (false, true)] {
            programs::set(&app, found(cli, ui));
            let rows = manage(&app);
            assert!(
                rows.iter()
                    .any(|(id, label)| id == "apply_preset" && label == "Apply a preset…"),
                "{rows:?}"
            );
            assert_eq!(
                rows.iter().any(|(id, _)| id == "greycard"),
                ui,
                "Greycard's window opens only where it is: {rows:?}"
            );
            assert!(!rows.iter().any(|(id, _)| id == "open_darktable"));
            assert!(!rows.iter().any(|(id, _)| id == "open_lightroom"));
            assert!(rows.iter().any(|(id, _)| id == "lightroom_import"));
        }
        let all = serde_json::from_value::<conrod_view::programs::Programs>(json!({
            "lightroom": { "found": true, "asked": false, "plugin": true },
            "greycard": { "cli_found": true, "cli_version": "greycard 0.13.1", "ui_found": true },
            "darktable": { "found": true, "ui_found": true, "cli_found": false },
        }))
        .unwrap();
        programs::set(&app, all);
        let rows = manage(&app);
        assert!(
            rows.iter().any(|(id, _)| id == "open_lightroom"),
            "{rows:?}"
        );
        assert!(rows.iter().any(|(id, _)| id == "greycard"), "{rows:?}");
        assert!(
            rows.iter().any(|(id, _)| id == "open_darktable"),
            "{rows:?}"
        );
    }

    #[test]
    fn dealership_workflow_hides_detect_and_identify_and_exposes_angle_and_plate_reruns() {
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("review".into());
        app.global::<Shell>().set_side_live(true);
        app.global::<Shell>().set_side_hidden(false);
        app.global::<Shell>().set_review_view("grid".into());

        let dealer_settings = conrod_core::settings::Settings {
            use_dealer_tagger: true,
            ..Default::default()
        };
        let workflow = conrod_core::profile::ShootPreset::AutoDealer.workflow(&dealer_settings);
        let review = Review {
            frames: vec![frame(1, "done"), frame(2, "done")],
            detections: Vec::new(),
            workflow: Some(workflow),
            ..Review::default()
        };
        let job = json!({
            "id": 1,
            "label": "Stock Unit 1042",
            "root": "/photos/stock-1042",
            "status": "done",
            "total": 2,
            "done": 2,
            "scan_profile": "auto-dealer",
        });
        let engine = Recorder::new(job.clone(), review);
        let ctl = install_for_test(
            &app,
            engine.clone(),
            job,
            json!({
                "workflow_mode": "both",
                "scan_profile": "auto-dealer",
                "use_dealer_tagger": true,
            }),
            None,
        );
        settle(&app);

        let ui = app.global::<ReviewTopState>();
        // Primary button goes straight to Export (no Identify / Accept all).
        assert_eq!(ui.get_primary().as_str(), "Export");
        // Stepper drops Identify -> 2 segments (Scan + Cull).
        assert_eq!(ui.get_steps().row_count(), 2);

        let ids_of = |model: ModelRc<ReviewMenuRow>| -> Vec<String> {
            (0..model.row_count())
                .filter_map(|at| model.row_data(at))
                .map(|row| row.id.to_string())
                .filter(|id| !id.is_empty())
                .collect()
        };

        let step_ids = ids_of(ui.get_step_items());
        assert!(
            !step_ids.iter().any(|id| id == "rerun_detect"),
            "must omit Find subjects: {step_ids:?}"
        );
        assert!(
            !step_ids.iter().any(|id| id == "rerun_identify"),
            "must omit Identify rerun: {step_ids:?}"
        );
        assert!(
            !step_ids.iter().any(|id| id == "group"),
            "must omit Regroup vehicles: {step_ids:?}"
        );
        assert!(
            step_ids.iter().any(|id| id == "rerun_tag_angles"),
            "must expose Tag angles rerun: {step_ids:?}"
        );
        assert!(
            step_ids.iter().any(|id| id == "rerun_read_plates"),
            "must expose Read plates rerun: {step_ids:?}"
        );

        let action_ids = ids_of(ui.get_action_items());
        for forbidden in [
            "identify_keepers",
            "identify_everything",
            "skip_identify",
            "identified",
            "accept_all",
        ] {
            assert!(
                !action_ids.iter().any(|id| id == forbidden),
                "dealership action menu must hide {forbidden}: {action_ids:?}"
            );
        }

        let manage_ids = ids_of(ui.get_manage_items());
        assert!(!manage_ids.iter().any(|id| id == "reset_identifications"));
        assert!(!manage_ids.iter().any(|id| id == "reset_detections"));

        // Clicking Tag angles & Read plates sends rerun_stage with those exact stage IDs.
        ctl.pick(&app, "rerun_tag_angles");
        ctl.pick(&app, "rerun_read_plates");
        let calls = engine.calls.lock().unwrap_or_else(|e| e.into_inner());
        let reruns: Vec<String> = calls
            .iter()
            .filter(|(action, _)| action == "rerun_stage")
            .filter_map(|(_, args)| {
                args.get("stage")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .collect();
        assert_eq!(reruns, vec!["tag_angles", "read_plates"]);
    }
}
