//! The Import sheet (`--page import`, `--sheet import`), split lanes L46a and
//! L46b.
//!
//! The sheet's frame and its main fields: the honest write promise and its one
//! tick, the folder and the album name that follows it, the shoot type and the
//! collapsed sentence saying what it does (with its policy body behind
//! Change/Hide), then the workflow, the scope identification reads and the
//! strictness slider. L46b adds the Advanced fold under them: subfolders, burst
//! gap, the shared stacking body and the entry list; the footer holds the reason
//! the primary is unavailable and the two actions.
//!
//! Every sentence comes from the ported conrod-view modules, exactly as
//! `frontend/src/screens/Import.tsx` built it: `import_sheet` owns the button's
//! words, the blocked reason and the promise, `preset_policy` the collapsed
//! line and the policy card, `grouping_fields` the stacking choices,
//! `workflow`/`identify` the hints, `wizard` the shoot-type list (the presets
//! the backend still offers). This module keeps the draft the sheet edits and
//! turns it into the `scan` command React sent.
//!
//! The policy card repeats the Shoot settings sheet's rows (L44a builds it
//! inline in `shoot-settings.slint`, not as a reusable component), bound to this
//! sheet's own draft.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Map, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use conrod_view::grouping_fields::{
    grouping_of, sensitivity_id, sensitivity_index, GroupingValues,
};
use conrod_view::i18n::t;
use conrod_view::identify::{identify_scope_of, IDENTIFY_SCOPE_OPTIONS};
use conrod_view::import_sheet::{
    import_action_label, import_blocked_reason, policy_sentence, write_promise, writes_on_import,
    WriteTargets,
};
use conrod_view::preset_policy::{
    apply_overrides, default_summary, is_on, needs_label, next_overrides, note_list, Row, Summary,
};
use conrod_view::review::filename;
use conrod_view::settings::{
    strictness_hint, strictness_id, strictness_index, strictness_stops, DEFAULT_STRICTNESS,
};
use conrod_view::wizard::{profile_of, shoot_type_hint, shoot_type_options};
use conrod_view::workflow::{workflow_hint, workflow_mode_of, WORKFLOW_OPTIONS};

use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::{App, ImportState, PolicyGroupView, PolicyRowView};

/// React's `DEFAULT_GAP`: the burst gap the engine gets when nothing is stored.
const DEFAULT_GAP: f64 = 1.5;

/// The draft the sheet edits and the settings it started from.
struct Draft {
    folder: String,
    album: String,
    /// Whether the album name still follows the folder's own name.
    album_follows: bool,
    /// The shoot type's engine id, e.g. `motorsport-track`.
    shoot: String,
    workflow: &'static str,
    scope: &'static str,
    strictness: &'static str,
    strictness_touched: bool,
    write_xmp: bool,
    burst_gap: f64,
    /// Whether the scan walks into folders inside the chosen one.
    recursive: bool,
    /// The stacking choices, from Settings until the photographer changes one.
    grouping: GroupingValues,
    /// The policy card's own switches for this shoot type, as React's
    /// `overrides`; empty until one is flipped.
    overrides: Map<String, Value>,
    /// The one fold above Advanced, and the policy body's Change/Hide.
    advanced_open: bool,
    policy_open: bool,
    /// "{count} entries loaded", once an entry list is read.
    entries: String,
    /// The engine's settings, for the promise's colour and the shoot list.
    settings: Value,
    /// Whether a scan is running and how many albums wait behind it.
    scanning: bool,
    queue: usize,
    /// The primary was pressed and the engine has not answered yet.
    busy: bool,
    summary: Summary,
}

impl Draft {
    /// The summary with the photographer's defaults for the shoot type and this
    /// draft's own policy switches applied, the way the engine resolves them.
    fn recompute(&mut self) {
        self.summary = apply_overrides(
            &default_summary(Some(&self.shoot)),
            Some(&Value::Object(self.overrides.clone())),
            None,
        );
    }

    fn gap_ok(&self) -> bool {
        self.burst_gap.is_finite() && self.burst_gap > 0.0 && self.burst_gap <= 60.0
    }

    fn targets(&self) -> WriteTargets {
        WriteTargets {
            auto_apply: self.write_xmp,
            rating: self.write_xmp,
            label: self.write_xmp,
            picks: self.write_xmp,
            colour: self
                .settings
                .get("pick_label")
                .and_then(Value::as_str)
                .unwrap_or("Blue")
                .to_string(),
        }
    }

    fn blocked(&self) -> Option<String> {
        import_blocked_reason(&self.folder, self.busy, self.gap_ok())
    }

    /// "This album joins the queue (2 already waiting) and starts when this
    /// import finishes.", joined exactly as React joined it.
    fn queue_note(&self) -> String {
        if !self.scanning {
            return String::new();
        }
        let mut words = t("This album joins the queue", None, None);
        if self.queue > 0 {
            words.push_str(&t(
                " ({count} already waiting)",
                Some(&[("count", self.queue.to_string())]),
                None,
            ));
        }
        words.push(' ');
        words.push_str(&t("and starts when this import finishes.", None, None));
        words
    }

    /// The two words the sheet joins into its one footer line: why the primary
    /// is unavailable, then what pressing it will do to the queue.
    fn foot_note(&self) -> String {
        let reason = self.blocked().unwrap_or_default();
        let note = self.queue_note();
        match (reason.is_empty(), note.is_empty()) {
            (true, true) => String::new(),
            (false, true) => reason,
            (true, false) => note,
            (false, false) => format!("{reason} {note}"),
        }
    }
}

thread_local! {
    /// The one Import sheet a window has, for a command pool reply that lands
    /// on the loop with no `Rc` of its own to use.
    static INSTALLED: RefCell<Option<Rc<ImportCtl>>> = const { RefCell::new(None) };
    /// Which policy folds the photographer has opened, by the heading's words.
    static FOLDS: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
}

fn installed() -> Option<Rc<ImportCtl>> {
    INSTALLED.with(|slot| slot.borrow().clone())
}

/// What the sheet draws, and the engine when one is there to ask.
struct ImportCtl {
    app: slint::Weak<App>,
    draft: RefCell<Draft>,
    exec: Option<Exec>,
    /// The window's own native pickers, called on this thread the moment
    /// their button is pressed — never queued on the command pool behind
    /// engine work, which is what made Browse… appear to do nothing. A
    /// test stands in for the dialog by replacing these.
    pick_folder: RefCell<Rc<dyn Fn() -> Option<PathBuf>>>,
    pick_entry_file: RefCell<Rc<dyn Fn() -> Option<PathBuf>>>,
    /// Opens the picker one turn after the press, so the button's busy
    /// words ("Opening…") are painted before the dialog blocks the loop.
    pick_timer: RefCell<slint::Timer>,
}

pub fn install(app: &App, engine: Option<Arc<dyn EngineApi>>, sample: bool, state: Option<&str>) {
    install_adopting(app, engine, sample, state, None);
}

/// [`install`], reading the settings from the bootstrap the window already
/// holds (`adopt`) instead of asking the engine for it again on the window's
/// thread.
pub fn install_adopting(
    app: &App,
    engine: Option<Arc<dyn EngineApi>>,
    sample: bool,
    state: Option<&str>,
    adopt: Option<&crate::bridge::adoption::Adoption>,
) {
    let ctl = ImportCtl::new(app, engine, adopt);
    if sample {
        ctl.seed_sample_folder();
    }
    // `--state advanced` is the React baseline with the Advanced block open and
    // the body scrolled to its end.
    if state == Some("advanced") {
        let mut draft = ctl.draft.borrow_mut();
        draft.advanced_open = true;
        drop(draft);
        let state = app.global::<ImportState>();
        state.set_pin_end(true);
    }
    INSTALLED.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));
    ImportCtl::wire(&ctl);
    ctl.sync();
    // The demo page opens on its sheet; a real run's sheet stays down until
    // the shell raises it (Import photos, Ctrl+I, a folder drop) (L36a).
    if sample {
        app.global::<ImportState>().set_open(true);
    }
}

/// A folder dropped on the window (the shell's `src/shell/drop.rs`): the
/// sheet opens on it, and the album name follows it exactly as if it had
/// been typed into the folder field. The controller is installed on every
/// run (L36a); before it lands the fields are set directly.
pub fn drop_folder(app: &App, folder: &str) {
    match installed() {
        Some(ctl) => ctl.edit_folder(folder),
        None => {
            let state = app.global::<ImportState>();
            state.set_folder(folder.into());
            if state.get_album().is_empty() {
                state.set_album(filename(folder).into());
            }
        }
    }
    raise(app);
}

/// Raise the sheet on both switches that describe it: the sheet's own
/// `ImportState.open` and the shell's `sheet-import`/`sheet`, so the shell's
/// Escape and sheet bookkeeping see the same sheet the drop opened.
fn raise(app: &App) {
    app.global::<ImportState>().set_open(true);
    let shell = app.global::<crate::Shell>();
    shell.set_sheet("import".into());
    shell.set_sheet_import(true);
}

/// Lower the sheet on both switches (cancel, start, the shell's close).
fn lower(app: &App) {
    app.global::<ImportState>().set_open(false);
    let shell = app.global::<crate::Shell>();
    shell.set_sheet_import(false);
    if shell.get_sheet().as_str() == "import" {
        shell.set_sheet("".into());
    }
}

impl ImportCtl {
    fn new(
        app: &App,
        engine: Option<Arc<dyn EngineApi>>,
        adopt: Option<&crate::bridge::adoption::Adoption>,
    ) -> Rc<ImportCtl> {
        let boot = adopt.map(|adopt| adopt.bootstrap.clone()).or_else(|| {
            engine
                .as_ref()
                .and_then(|engine| engine.call("bootstrap", json!({})).ok())
        });
        let settings = boot
            .as_ref()
            .and_then(|boot| boot.get("settings"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let status = boot
            .as_ref()
            .and_then(|boot| boot.get("status"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let scanning = status.get("activeJob").is_some_and(|job| !job.is_null());
        let queue = status
            .get("queue")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        // The photographer's own level from setup, when they chose one;
        // otherwise the usual default (React's `profileOf(settings).blur`).
        let profile_blur = profile_of(Some(&settings))
            .get("blur")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let stored_strictness = profile_blur.or_else(|| {
            settings
                .get("blur_strictness")
                .and_then(Value::as_str)
                .map(str::to_owned)
        });
        let stored_gap = settings
            .get("burst_gap")
            .and_then(Value::as_f64)
            .filter(|gap| *gap > 0.0)
            .unwrap_or(DEFAULT_GAP);
        let shoot = settings
            .get("scan_profile")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| "mix".to_string());
        let workflow = workflow_static(workflow_mode_of(
            settings.get("workflow_mode").and_then(Value::as_str),
        ));
        let scope = scope_static(identify_scope_of(
            settings.get("identify_scope").and_then(Value::as_str),
        ));
        let strictness = match stored_strictness.as_deref() {
            Some(value) => strictness_id(strictness_index(Some(value)) as i64),
            None => DEFAULT_STRICTNESS,
        };
        let summary = default_summary(Some(&shoot));
        Rc::new(ImportCtl {
            app: app.as_weak(),
            draft: RefCell::new(Draft {
                folder: String::new(),
                album: String::new(),
                album_follows: true,
                shoot,
                workflow,
                scope,
                strictness,
                strictness_touched: false,
                write_xmp: writes_on_import(Some(&settings)),
                burst_gap: stored_gap,
                recursive: true,
                grouping: grouping_of(Some(&settings)),
                overrides: Map::new(),
                advanced_open: false,
                policy_open: false,
                entries: String::new(),
                settings,
                scanning,
                queue,
                busy: false,
                summary,
            }),
            exec: engine.map(Exec::new),
            pick_folder: RefCell::new(Rc::new(crate::dialogs::pick_folder)),
            pick_entry_file: RefCell::new(Rc::new(|| {
                crate::dialogs::pick_file("Import entry list", &[crate::dialogs::CSV_JSON])
            })),
            pick_timer: RefCell::new(slint::Timer::default()),
        })
    }

    /// The folder the demo page opens with: React's baseline is the sheet with a
    /// folder typed and the album name following it. A real opening of the sheet
    /// starts with an empty draft, so only `--page import` seeds one.
    fn seed_sample_folder(&self) {
        let mut draft = self.draft.borrow_mut();
        draft.folder = sample_folder();
        draft.album = filename(&draft.folder).to_string();
        draft.album_follows = true;
    }

    /// Push the draft into the window's globals: every string the sheet draws.
    fn sync(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let draft = self.draft.borrow();
        let state = app.global::<ImportState>();

        state.set_folder(draft.folder.clone().into());
        state.set_album(draft.album.clone().into());

        // Only the presets the engine offers, in the engine's order; the chosen
        // one stays listed even when it was turned off since, so an album keeps
        // showing the type it was imported with.
        let options = shoot_type_options(Some(&draft.settings), Some(&draft.shoot));
        let ids: Vec<SharedString> = options
            .iter()
            .map(|option| option.id.clone().into())
            .collect();
        let labels: Vec<SharedString> = options
            .iter()
            .map(|option| option.label.clone().into())
            .collect();
        let at = options
            .iter()
            .position(|option| option.id == draft.shoot)
            .map(|index| index as i32);
        state.set_shoot_options(model(ids));
        state.set_shoot_labels(model(labels));
        state.set_shoot_current(at.unwrap_or(0));
        state.set_shoot_hint(shoot_type_hint(&draft.shoot).into());
        state.set_policy_line(policy_sentence(Some(&draft.summary)).into());
        state.set_policy_open(draft.policy_open);
        state.set_policy_title(
            t(
                "For {type}, Conrod will",
                Some(&[("type", t(&draft.summary.label, None, None).to_lowercase())]),
                None,
            )
            .into(),
        );
        state.set_policy_groups(model(policy_groups(&draft)));
        state.set_policy_notes(note_list(&draft.summary).join(" · ").into());

        state.set_workflow_labels(model(
            WORKFLOW_OPTIONS
                .iter()
                .map(|option| SharedString::from(t(option.label, None, None)))
                .collect(),
        ));
        state.set_workflow(index_of_workflow(draft.workflow));
        state.set_workflow_hint(
            workflow_hint(Some(draft.workflow), car_shoot(&draft.summary)).into(),
        );

        let scope = index_of_scope(draft.scope) as usize;
        state.set_read_labels(model(
            IDENTIFY_SCOPE_OPTIONS
                .iter()
                .map(|option| SharedString::from(t(option.label, None, None)))
                .collect(),
        ));
        state.set_read(scope as i32);
        state.set_read_hint(t(IDENTIFY_SCOPE_OPTIONS[scope].hint, None, None).into());

        state.set_strictness_labels(model(
            strictness_stops()
                .iter()
                .map(|stop| SharedString::from(t(stop.name, None, None)))
                .collect(),
        ));
        state.set_strictness(strictness_index(Some(draft.strictness)));
        state.set_strictness_hint(strictness_hint(Some(draft.strictness)).into());

        state.set_write_xmp(draft.write_xmp);
        state.set_write_promise(write_promise(Some(&draft.targets())).into());

        // The Advanced block: the fold, its three fields, and the entry list
        // only while the shoot type reads numbers.
        state.set_advanced(draft.advanced_open);
        state.set_subfolders(draft.recursive);
        state.set_burst_gap(draft.burst_gap as f32);
        state.set_grouping_stacks(draft.grouping.stacks);
        state.set_grouping_sensitivity(sensitivity_index(Some(draft.grouping.sensitivity)));
        state.set_grouping_pause(draft.grouping.pause as f32);
        state.set_grouping_keep_pans(draft.grouping.keep_pans);
        state.set_grouping_merge(draft.grouping.merge);
        state.set_grouping_focus_anchor(draft.grouping.focus_anchor);
        state.set_entries_available(is_on(&draft.summary, "numbers"));
        state.set_entries_label(draft.entries.clone().into());

        state.set_blocked_reason(draft.blocked().unwrap_or_default().into());
        state.set_foot_note(draft.foot_note().into());
        state.set_action_label(import_action_label(None, draft.scanning).into());
        state.set_busy(draft.busy);
    }

    /// Wire the sheet's callbacks. Every one edits the draft and re-syncs; the
    /// primary is the only one that talks to the engine.
    fn wire(ctl: &Rc<ImportCtl>) {
        let app = ctl.app.upgrade().expect("the window is open");
        let state = app.global::<ImportState>();

        {
            let ctl = ctl.clone();
            state.on_folder_edited(move |words| ctl.edit_folder(words.as_str()));
        }
        {
            let ctl = ctl.clone();
            state.on_album_edited(move |words| {
                let mut draft = ctl.draft.borrow_mut();
                draft.album = words.to_string();
                draft.album_follows = false;
                drop(draft);
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_browsed(move || ImportCtl::browse(&ctl));
        }
        {
            let ctl = ctl.clone();
            state.on_shoot_picked(move |index| {
                let Some(app) = ctl.app.upgrade() else { return };
                let Some(id) = app
                    .global::<ImportState>()
                    .get_shoot_options()
                    .row_data(index.max(0) as usize)
                else {
                    return;
                };
                let mut draft = ctl.draft.borrow_mut();
                draft.shoot = id.to_string();
                // React's `changeProfile`: a new shoot type starts from its own
                // policy, the photographer's switches cleared.
                draft.overrides.clear();
                draft.recompute();
                drop(draft);
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_workflow_picked(move |index| {
                let mut draft = ctl.draft.borrow_mut();
                draft.workflow = WORKFLOW_OPTIONS[index.clamp(0, 2) as usize].id;
                drop(draft);
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_read_picked(move |index| {
                let mut draft = ctl.draft.borrow_mut();
                draft.scope = IDENTIFY_SCOPE_OPTIONS[index.clamp(0, 1) as usize].id;
                drop(draft);
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_strictness_picked(move |index| {
                let mut draft = ctl.draft.borrow_mut();
                draft.strictness = strictness_id(index as i64);
                draft.strictness_touched = true;
                drop(draft);
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_xmp_toggled(move |on| {
                ctl.draft.borrow_mut().write_xmp = on;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_policy_opened(move |open| {
                ctl.draft.borrow_mut().policy_open = open;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_policy_toggled(move |key, on| {
                let mut draft = ctl.draft.borrow_mut();
                let Some(row) = draft.summary.row(key.as_str()).cloned() else {
                    return;
                };
                let before = Value::Object(draft.overrides.clone());
                draft.overrides = next_overrides(Some(&before), &row, on);
                draft.recompute();
                drop(draft);
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_policy_folded(move |title| {
                let words = title.to_string();
                FOLDS.with(|folds| {
                    let mut folds = folds.borrow_mut();
                    if !folds.remove(&words) {
                        folds.insert(words);
                    }
                });
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_advanced_toggled(move |open| {
                ctl.draft.borrow_mut().advanced_open = open;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_subfolders_toggled(move |on| {
                ctl.draft.borrow_mut().recursive = on;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_burst_gap_changed(move |seconds| {
                // The field's `float` is single precision; the gap is kept to
                // the tenth of a second the field steps by.
                ctl.draft.borrow_mut().burst_gap =
                    (f64::from(seconds).clamp(0.1, 60.0) * 10.0).round() / 10.0;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_grouping_stacks_toggled(move |on| {
                ctl.draft.borrow_mut().grouping.stacks = on;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_grouping_sensitivity_picked(move |index| {
                ctl.draft.borrow_mut().grouping.sensitivity = sensitivity_id(index as i64);
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_grouping_pause_changed(move |seconds| {
                ctl.draft.borrow_mut().grouping.pause =
                    (f64::from(seconds).clamp(0.0, 10.0) * 100.0).round() / 100.0;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_grouping_keep_pans_toggled(move |on| {
                ctl.draft.borrow_mut().grouping.keep_pans = on;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_grouping_merge_toggled(move |on| {
                ctl.draft.borrow_mut().grouping.merge = on;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_grouping_focus_anchor_toggled(move |on| {
                ctl.draft.borrow_mut().grouping.focus_anchor = on;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_entries_picked(move || ImportCtl::pick_entries(&ctl));
        }
        {
            let ctl = ctl.clone();
            state.on_start(move || ctl.start());
        }
        {
            let weak = ctl.app.clone();
            state.on_cancel(move || {
                if let Some(app) = weak.upgrade() {
                    lower(&app);
                }
            });
        }
        {
            let weak = ctl.app.clone();
            state.on_stepped(move |dir| {
                let Some(app) = weak.upgrade() else { return };
                let text: SharedString = if dir < 0 {
                    slint::platform::Key::Backtab.into()
                } else {
                    slint::platform::Key::Tab.into()
                };
                app.window()
                    .dispatch_event(slint::platform::WindowEvent::KeyPressed {
                        text: text.clone(),
                    });
                app.window()
                    .dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
            });
        }
    }

    /// A key typed into the folder field: the album name follows the folder's
    /// own name until the photographer types one of their own.
    fn edit_folder(&self, words: &str) {
        let mut draft = self.draft.borrow_mut();
        let following = draft.album_follows
            && (draft.album.is_empty() || draft.album == filename(&draft.folder));
        draft.folder = words.to_string();
        if following {
            draft.album = if draft.folder.is_empty() {
                String::new()
            } else {
                filename(&draft.folder).to_string()
            };
        }
        drop(draft);
        self.sync();
    }

    /// `Browse…`: the window's own folder dialog, opened at once on this
    /// thread. It used to ride the command pool as the `choose_folder`
    /// action, so the dialog waited behind whatever engine work was
    /// queued ahead of it and the press looked dead. The button says
    /// "Opening…" from the press until the dialog answers; the picker
    /// itself opens one short timer later so those words are painted
    /// before the (blocking) dialog takes the loop.
    fn browse(ctl: &Rc<ImportCtl>) {
        let Some(app) = ctl.app.upgrade() else {
            return;
        };
        let state = app.global::<ImportState>();
        if state.get_picking_folder() || state.get_picking_entries() {
            return;
        }
        state.set_picking_folder(true);
        let weak = Rc::downgrade(ctl);
        ctl.pick_timer.borrow().start(
            slint::TimerMode::SingleShot,
            Duration::ZERO,
            move || {
                if let Some(ctl) = weak.upgrade() {
                    ctl.open_folder_picker();
                }
            },
        );
    }

    /// The folder dialog itself, and what its answer does to the draft.
    fn open_folder_picker(&self) {
        let picker = self.pick_folder.borrow().clone();
        let picked = picker();
        if let Some(app) = self.app.upgrade() {
            app.global::<ImportState>().set_picking_folder(false);
        }
        if let Some(path) = picked {
            self.edit_folder(&path.to_string_lossy());
        }
    }

    /// `Entry list (CSV or JSON)…`: the window's own file dialog at once,
    /// as for the folder; the picked file is then read and handed to the
    /// engine's `import_entries`, which counts it — that counting is
    /// engine work and does ride the pool. The button says "Opening…"
    /// until the count (or a cancellation) lands.
    fn pick_entries(ctl: &Rc<ImportCtl>) {
        let Some(app) = ctl.app.upgrade() else {
            return;
        };
        let state = app.global::<ImportState>();
        if state.get_picking_folder() || state.get_picking_entries() {
            return;
        }
        state.set_picking_entries(true);
        let weak = Rc::downgrade(ctl);
        ctl.pick_timer.borrow().start(
            slint::TimerMode::SingleShot,
            Duration::ZERO,
            move || {
                if let Some(ctl) = weak.upgrade() {
                    ctl.open_entry_picker();
                }
            },
        );
    }

    /// The entry-list dialog itself, and the counting that follows it.
    fn open_entry_picker(&self) {
        fn clear(app: &App) {
            app.global::<ImportState>().set_picking_entries(false);
        }
        let picker = self.pick_entry_file.borrow().clone();
        let Some(path) = picker() else {
            // A cancelled dialog leaves the last count alone.
            if let Some(app) = self.app.upgrade() {
                clear(&app);
            }
            return;
        };
        let (Some(exec), Some(app)) = (&self.exec, self.app.upgrade()) else {
            if let Some(app) = self.app.upgrade() {
                clear(&app);
            }
            return;
        };
        // The entry list is read where the engine is asked, off the window's
        // thread: a long list on a slow disk must not hold the sheet. A file
        // that cannot be read comes back as an error and the count stays.
        exec.run_or(
            &app,
            move |engine| -> anyhow::Result<Value> {
                let csv = std::fs::read_to_string(&path)?;
                engine.call("import_entries", json!({ "csv": csv }))
            },
            |app, reply| {
                clear(app);
                let Ok(value) = reply else { return };
                let Some(words) = entry_count_words(&value) else {
                    return;
                };
                if let Some(ctl) = installed() {
                    ctl.draft.borrow_mut().entries = words;
                    ctl.sync();
                }
            },
            |app| clear(app),
        );
    }

    /// `Import …`: the scan's arguments and the choices it remembers, exactly
    /// as `startScan` sent them; then the sheet closes.
    fn start(&self) {
        let mut draft = self.draft.borrow_mut();
        if draft.blocked().is_some() {
            return;
        }
        draft.busy = true;
        let label = if draft.album.trim().is_empty() {
            filename(&draft.folder).to_string()
        } else {
            draft.album.trim().to_string()
        };
        let grouping = &draft.grouping;
        let mut args = json!({
            "root": draft.folder.trim(),
            "label": label,
            "profile": draft.shoot,
            "recursive": draft.recursive,
            "stage": "all",
            "overrides": Value::Object(draft.overrides.clone()),
            "scanProfile": draft.shoot,
            "burstGap": draft.burst_gap,
            "groupingStacks": grouping.stacks,
            "groupingSensitivity": grouping.sensitivity,
            "groupingPause": grouping.pause,
            "groupingKeepPans": grouping.keep_pans,
            "groupingFocusAnchor": grouping.focus_anchor,
            "groupingMerge": grouping.merge,
            "workflowMode": draft.workflow,
            "identifyScope": draft.scope,
            "writeRating": draft.write_xmp,
            "writeLabel": draft.write_xmp,
            "markBurstPicks": draft.write_xmp,
            "autoApply": draft.write_xmp,
        });
        // The strictness travels only when the photographer chose one.
        if draft.strictness_touched {
            args["blurStrictness"] = json!(draft.strictness);
        }
        drop(draft);
        self.sync();
        let Some(app) = self.app.upgrade() else {
            return;
        };
        app.global::<ImportState>().set_last_command("scan".into());
        if let Some(exec) = &self.exec {
            exec.call(&app, "scan", args, |app, reply| {
                let state = app.global::<ImportState>();
                state.set_busy(false);
                state.set_last_command("scan sent".into());
                // The scan started: React lands on its Scan page (`App.tsx`
                // `startScan`). The reply names the new album when it can.
                let shell = app.global::<crate::Shell>();
                match reply
                    .as_ref()
                    .ok()
                    .and_then(|value| value.get("jobId"))
                    .and_then(Value::as_i64)
                {
                    Some(job) => shell.invoke_open_scan(job as i32),
                    None => shell.invoke_set_page("scan".into()),
                }
            });
        }
        lower(&app);
    }
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

/// The entry list's reply as the line beside its button: "{count} entries
/// loaded", or nothing when the dialog was cancelled.
fn entry_count_words(reply: &Value) -> Option<String> {
    let count = reply.get("count").and_then(Value::as_i64)?;
    Some(t(
        "{count} entries loaded",
        Some(&[("count", count.to_string())]),
        None,
    ))
}

/// A wedding or a bird shoot has no numbers or plates, so the workflow hint
/// says what Conrod can actually see (React's `carShoot`).
fn car_shoot(summary: &Summary) -> bool {
    is_on(summary, "vehicles")
}

/// The policy card's three headings, with each row's own reason and tag, and
/// the rows this shoot type cannot use folded away. The same shape the Shoot
/// settings sheet builds (L44a); this sheet has no album user defaults, so a
/// tag only appears on a switch the photographer flipped here.
fn policy_groups(draft: &Draft) -> Vec<PolicyGroupView> {
    let summary = &draft.summary;
    let folds = FOLDS.with(|folds| folds.borrow().clone());
    let row_view = |row: &Row| PolicyRowView {
        key: row.key.clone().into(),
        label: t(&row.label, None, None).into(),
        ticked: row.on,
        blocked: row.blocked,
        note: if row.blocked {
            t(&needs_label(summary, row), None, None)
        } else {
            String::new()
        }
        .into(),
        tag: if row.overridden && !row.blocked {
            t(
                if row.default {
                    "off for this album"
                } else {
                    "on for this album"
                },
                None,
                None,
            )
        } else {
            String::new()
        }
        .into(),
    };
    let list = |title: &str, rows: Vec<&Row>| -> PolicyGroupView {
        let mut usable = Vec::new();
        let mut blocked = Vec::new();
        for row in rows {
            if row.blocked {
                blocked.push(row_view(row));
            } else {
                usable.push(row_view(row));
            }
        }
        // A two-column grid that fills row by row: a pair shares a line.
        let mut left = Vec::new();
        let mut right = Vec::new();
        for (at, row) in usable.into_iter().enumerate() {
            if at % 2 == 0 {
                left.push(row);
            } else {
                right.push(row);
            }
        }
        let words = t(title, None, None);
        PolicyGroupView {
            title: words.clone().into(),
            left: model(left),
            right: model(right),
            more: if blocked.is_empty() {
                SharedString::default()
            } else {
                t(
                    "More ({count})",
                    Some(&[("count", blocked.len().to_string())]),
                    None,
                )
                .into()
            },
            open: folds.contains(words.as_str()),
            blocked: model(blocked),
            moments: SharedString::default(),
        }
    };

    let mut groups = vec![
        list("Look for", summary.detects.iter().collect()),
        list("Read", summary.reads.iter().collect()),
    ];
    if !summary.moments.vocabulary.is_empty() {
        let mut left = Vec::new();
        let mut right = Vec::new();
        for (at, row) in [&summary.moments.detect, &summary.moments.rank]
            .into_iter()
            .enumerate()
        {
            if at % 2 == 0 {
                left.push(row_view(row));
            } else {
                right.push(row_view(row));
            }
        }
        groups.push(PolicyGroupView {
            title: t("Moments", None, None).into(),
            left: model(left),
            right: model(right),
            blocked: model(Vec::<PolicyRowView>::new()),
            more: SharedString::default(),
            open: false,
            moments: summary
                .moments
                .vocabulary
                .iter()
                .map(|moment| t(&moment.label, None, None))
                .collect::<Vec<_>>()
                .join(" · ")
                .into(),
        });
    }
    groups
}

fn index_of_workflow(mode: &str) -> i32 {
    WORKFLOW_OPTIONS
        .iter()
        .position(|option| option.id == mode)
        .unwrap_or(0) as i32
}

fn index_of_scope(scope: &str) -> i32 {
    IDENTIFY_SCOPE_OPTIONS
        .iter()
        .position(|option| option.id == scope)
        .unwrap_or(0) as i32
}

/// The workflow mode as the `&'static str` the draft keeps.
fn workflow_static(mode: &str) -> &'static str {
    WORKFLOW_OPTIONS
        .iter()
        .find(|option| option.id == mode)
        .map(|option| option.id)
        .unwrap_or("both")
}

fn scope_static(scope: &str) -> &'static str {
    IDENTIFY_SCOPE_OPTIONS
        .iter()
        .find(|option| option.id == scope)
        .map(|option| option.id)
        .unwrap_or("keepers")
}

/// The folder the demo page opens with, in the mock's own style: a shoot folder
/// under the photographer's Pictures.
fn sample_folder() -> String {
    let sep = if cfg!(windows) { '\\' } else { '/' };
    let home = if cfg!(windows) {
        "C:\\Users\\you"
    } else {
        "/home/photographer"
    };
    [home, "Pictures", "2026", "12", "Sydney Dragway"].join(&sep.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::Snapshots;
    use crate::testing::window;
    use crate::AppState;
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize, Model};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    fn page(sample: bool, state: Option<&str>) -> App {
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("import".into());
        install(&app, None, sample, state);
        // `install` opens the sheet only for the demo page now (L36a); these
        // tests drive the sheet itself, so raise it as the old install did.
        app.global::<ImportState>().set_open(true);
        settle(&app);
        app
    }

    /// A window tall enough that the whole sheet, Advanced block open, fits
    /// without scrolling: the clicks below land where they are drawn.
    fn tall(app: &App) {
        app.window().set_size(LogicalSize::new(1440.0, 1800.0));
        settle(app);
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

    fn click_element(app: &App, element: &i_slint_backend_testing::ElementHandle) {
        let at = element.absolute_position();
        let size = element.size();
        click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    }

    /// Type words into whatever field has the keys, one key at a time.
    fn type_words(app: &App, words: &str) {
        for ch in words.chars() {
            let text: SharedString = ch.to_string().into();
            app.window()
                .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            app.window()
                .dispatch_event(WindowEvent::KeyReleased { text });
        }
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

    /// Put the caret at the end of a field and type there.
    fn edit_field(app: &App, label: &str, words: &str) {
        click_label(app, label);
        key(app, Key::End);
        type_words(app, words);
    }

    fn import_button(app: &App) -> i_slint_backend_testing::ElementHandle {
        use i_slint_backend_testing::{AccessibleRole, ElementRoot};
        use std::ops::ControlFlow;
        let mut found = None;
        app.root_element().visit_descendants(|element| {
            if element.accessible_role() == Some(AccessibleRole::Button)
                && element.accessible_label().as_deref() == Some("Import photos")
            {
                found = Some(element.clone());
                return ControlFlow::Break(());
            }
            ControlFlow::<()>::Continue(())
        });
        found.expect("the primary action")
    }

    #[test]
    fn every_control_on_the_sheet_is_named() {
        let app = page(true, None);
        for label in [
            "Folder",
            "Album name",
            "Shoot type",
            "Workflow",
            "Identify",
            "Blur strictness",
            "Write ratings and picks to XMP as it scans",
            "Browse…",
            "Cancel",
            "Close",
        ] {
            assert!(at(&app, label).is_some(), "no control named {label}");
        }
        let primary = import_button(&app);
        assert_eq!(primary.accessible_enabled(), Some(true));
    }

    #[test]
    fn the_album_name_follows_the_folder_until_the_photographer_names_it() {
        let app = page(true, None);
        let state = app.global::<ImportState>();
        assert!(state.get_folder().ends_with("Sydney Dragway"));
        assert_eq!(state.get_album(), "Sydney Dragway");

        edit_field(&app, "Folder", " 2");
        assert!(state.get_folder().ends_with("Sydney Dragway 2"));
        assert_eq!(state.get_album(), "Sydney Dragway 2");

        // A name of the photographer's own stops the following.
        edit_field(&app, "Album name", " finals");
        assert_eq!(state.get_album(), "Sydney Dragway 2 finals");
        edit_field(&app, "Folder", "!");
        assert_eq!(state.get_album(), "Sydney Dragway 2 finals");
    }

    #[test]
    fn a_new_folder_i_choose_becomes_the_root_and_its_name() {
        let app = page(true, None);
        // Browse without an engine leaves the draft alone; with the mock it
        // answers the command with a folder of its own.
        let state = app.global::<ImportState>();
        let before = state.get_folder();
        click_label(&app, "Browse…");
        assert_eq!(state.get_folder(), before);
        // A folder the shell dropped in (L60) arrives as the same edit.
        state.invoke_folder_edited("/photos/2026/12/Winter Nationals".into());
        assert_eq!(state.get_album(), "Winter Nationals");
    }

    #[test]
    fn the_shoot_type_rewrites_the_collapsed_sentence_and_its_hint() {
        use slint::Model;
        let app = page(true, None);
        let state = app.global::<ImportState>();
        let options = state.get_shoot_options();
        let labels = state.get_shoot_labels();
        let at = (0..options.row_count())
            .find(|index| options.row_data(*index).as_deref() == Some("motorsport-meet"))
            .expect("the meet preset is offered");
        assert_eq!(labels.row_data(at).unwrap(), "Vehicles · Meet (Cars)");
        state.invoke_shoot_picked(at as i32);
        assert_eq!(
            state.get_shoot_hint(),
            "Parked cars or bikes, owners and badges"
        );
        let sentence = state.get_policy_line();
        assert!(
            sentence.starts_with("For Meet (Cars), Conrod will "),
            "{sentence}"
        );
        assert!(
            !sentence.to_lowercase().contains("race number"),
            "{sentence}"
        );
    }

    #[test]
    fn the_workflow_and_read_choices_print_their_own_hints() {
        let app = page(true, None);
        let state = app.global::<ImportState>();
        assert_eq!(state.get_workflow(), 0);
        assert_eq!(
            state.get_workflow_hint(),
            "Rate the photos and reject soft ones, then read numbers, plates and vehicle data on the keepers."
        );
        state.invoke_workflow_picked(1);
        assert_eq!(
            state.get_workflow_hint(),
            "Rate the photos and reject soft ones. Nothing is identified."
        );
        state.invoke_workflow_picked(2);
        assert_eq!(
            state.get_workflow_hint(),
            "Keep every photo and identify all subjects. Nothing is rejected for you."
        );

        assert_eq!(state.get_read(), 0);
        assert_eq!(
            state.get_read_hint(),
            "The keeper you picked, or the suggested keeper of each burst."
        );
        state.invoke_read_picked(1);
        assert_eq!(
            state.get_read_hint(),
            "Every subject, including photos you have not kept."
        );
    }

    #[test]
    fn the_strictness_slider_prints_the_reason_for_the_stop_that_is_on() {
        let app = page(true, None);
        let state = app.global::<ImportState>();
        // Nobody chose a level: the slider stands where the scan will.
        assert_eq!(state.get_strictness(), 2);
        assert_eq!(
            state.get_strictness_hint(),
            "Suits long lenses and heat haze. The usual choice. Set by the shoot type."
        );
        assert_eq!(state.get_strictness_labels().row_count(), 4);
        state.invoke_strictness_picked(0);
        assert_eq!(
            state.get_strictness_hint(),
            "Only clearly blurred photos count as soft."
        );
    }

    #[test]
    fn the_one_tick_switches_the_write_promise_between_writing_and_not() {
        let app = page(true, None);
        let state = app.global::<ImportState>();
        assert!(state.get_write_xmp());
        assert!(state
            .get_write_promise()
            .starts_with("Conrod will write a star rating and a blue pick label"));
        click_label(&app, "Write ratings and picks to XMP as it scans");
        assert!(!state.get_write_xmp());
        assert_eq!(
            state.get_write_promise(),
            "Conrod will not write anything to your files as it scans. Your RAW files are never changed."
        );
        click_label(&app, "Write ratings and picks to XMP as it scans");
        assert!(state.get_write_xmp());
    }

    #[test]
    fn a_sheet_with_no_folder_says_why_the_primary_cannot_be_pressed() {
        let app = page(false, None);
        let state = app.global::<ImportState>();
        assert_eq!(state.get_folder(), "");
        assert_eq!(state.get_album(), "");
        assert_eq!(state.get_blocked_reason(), "Choose a folder to import.");
        assert_eq!(state.get_foot_note(), "Choose a folder to import.");
        assert_eq!(import_button(&app).accessible_enabled(), Some(false));

        state.invoke_folder_edited("/photos/2026/12/Bathurst 108".into());
        assert_eq!(state.get_blocked_reason(), "");
        assert_eq!(state.get_foot_note(), "");
        assert_eq!(state.get_album(), "Bathurst 108");
        assert_eq!(import_button(&app).accessible_enabled(), Some(true));
    }

    #[test]
    fn the_primary_sends_the_scan_and_closes_the_sheet() {
        let app = page(true, None);
        let state = app.global::<ImportState>();
        click_element(&app, &import_button(&app));
        assert_eq!(state.get_last_command(), "scan");
        assert!(!state.get_open());
    }

    #[test]
    fn cancel_and_escape_close_the_sheet_without_importing() {
        let app = page(true, None);
        let state = app.global::<ImportState>();
        click_label(&app, "Cancel");
        assert!(!state.get_open());

        state.set_open(true);
        settle(&app);
        key(&app, Key::Escape);
        assert!(!state.get_open());
    }

    /// A stand-in engine that records every command and answers the Import
    /// sheet's own two reads: the settings, and the entry list's count.
    #[derive(Default)]
    struct Stub {
        calls: Mutex<Vec<(String, Value)>>,
        entries: i64,
    }

    impl EngineApi for Stub {
        fn call(&self, action: &str, args: Value) -> anyhow::Result<Value> {
            self.calls.lock().unwrap().push((action.to_string(), args));
            match action {
                "bootstrap" => Ok(json!({
                    "settings": { "scan_profile": "motorsport", "burst_gap": 1.5 },
                    "status": { "activeJob": null, "queue": [] },
                })),
                "import_entries" => Ok(json!({ "count": self.entries })),
                "import_entries_file" => Ok(json!({ "count": self.entries })),
                _ => Ok(Value::Null),
            }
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

        fn review(&self, _job: i64) -> anyhow::Result<conrod_view::review_types::ReviewPayload> {
            Ok(conrod_view::review_types::ReviewPayload::default())
        }

        fn snapshots(&self) -> Snapshots {
            Snapshots::default()
        }
    }

    fn page_engine(state: Option<&str>) -> (App, Arc<Stub>) {
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("import".into());
        let stub = Arc::new(Stub {
            calls: Mutex::default(),
            entries: 12,
        });
        install(&app, Some(stub.clone()), true, state);
        settle(&app);
        (app, stub)
    }

    /// Wait for a command to reach the stub's pool, then hand back every call.
    fn wait_for(stub: &Arc<Stub>, action: &str) -> Vec<(String, Value)> {
        let limit = Instant::now() + Duration::from_secs(5);
        loop {
            let calls = stub.calls.lock().unwrap().clone();
            if calls.iter().any(|(name, _)| name == action) {
                return calls;
            }
            if Instant::now() > limit {
                panic!("no {action} reached the engine: {calls:?}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn the_advanced_block_is_closed_until_asked_for_and_is_named_when_open() {
        let app = page(true, None);
        tall(&app);
        let state = app.global::<ImportState>();
        assert!(!state.get_advanced());
        assert!(at(&app, "Advanced").is_some(), "the fold's summary");
        assert!(at(&app, "Include subfolders").is_none());

        click_label(&app, "Advanced");
        assert!(state.get_advanced());
        for label in [
            "Include subfolders",
            "Burst gap",
            "Group photos into bursts",
            "Sensitivity",
            "Pause",
            "Keep pans together",
            "Join look-alike bursts",
            "Anchor on the focus area",
            "Entry list (CSV or JSON)…",
        ] {
            assert!(at(&app, label).is_some(), "no control named {label}");
        }
    }

    #[test]
    fn the_advanced_fields_edit_the_draft() {
        let app = page(true, None);
        tall(&app);
        let state = app.global::<ImportState>();
        state.invoke_advanced_toggled(true);
        settle(&app);

        assert!(state.get_subfolders());
        click_label(&app, "Include subfolders");
        assert!(!state.get_subfolders());

        assert_eq!(state.get_burst_gap(), 1.5);
        state.invoke_burst_gap_changed(2.0);
        assert_eq!(state.get_burst_gap(), 2.0);

        assert!(state.get_grouping_stacks());
        click_label(&app, "Group photos into bursts");
        assert!(!state.get_grouping_stacks());
        state.invoke_grouping_stacks_toggled(true);
        state.invoke_grouping_sensitivity_picked(3);
        assert_eq!(state.get_grouping_sensitivity(), 3);
        state.invoke_grouping_pause_changed(1.5);
        assert_eq!(state.get_grouping_pause(), 1.5);
        click_label(&app, "Keep pans together");
        assert!(!state.get_grouping_keep_pans());
    }

    #[test]
    fn the_advanced_state_opens_the_fold_for_the_baseline() {
        let app = page(true, Some("advanced"));
        let state = app.global::<ImportState>();
        assert!(state.get_advanced());
        assert!(state.get_pin_end());
        // The fold's own body is in the tree, scrolled by the sheet's timer in
        // the running window (the headless test backend runs no timers). Tall
        // window, so the whole body is on it: the stacked fields made the
        // sheet taller than the test window, and Stack photos fell below.
        tall(&app);
        for label in ["Include subfolders", "Burst gap", "Group photos into bursts"] {
            assert!(at(&app, label).is_some(), "no control named {label}");
        }
    }

    #[test]
    fn the_policy_body_switches_what_the_shoot_type_does() {
        let app = page(true, None);
        tall(&app);
        let state = app.global::<ImportState>();
        assert!(!state.get_policy_open());
        assert!(state.get_policy_line().contains("race numbers"));

        click_label(&app, "Change");
        assert!(state.get_policy_open());
        assert!(state.get_policy_groups().row_count() > 0);
        assert_eq!(state.get_policy_title(), "For mixed, Conrod will");

        // Race numbers on: the entry list is offered.
        assert!(state.get_entries_available());
        click_label(&app, "Race numbers");
        assert!(!state.get_policy_line().contains("race numbers"));
        assert!(!state.get_entries_available(), "no numbers, no entry list");

        // The row that flipped says it is this album's own choice.
        let groups = state.get_policy_groups();
        let mut tag = String::new();
        for at in 0..groups.row_count() {
            let group = groups.row_data(at).unwrap();
            for rows in [group.left, group.right] {
                for at in 0..rows.row_count() {
                    let row = rows.row_data(at).unwrap();
                    if row.key.as_str() == "numbers" {
                        tag = row.tag.to_string();
                    }
                }
            }
        }
        assert_eq!(tag, "off for this album");

        click_label(&app, "Hide");
        assert!(!state.get_policy_open());
    }

    /// Stand-ins for the native dialogs: the folder and entry-list
    /// pickers answer with the given paths instead of opening a window.
    fn stand_in_pickers(folder: Option<PathBuf>, entry: Option<PathBuf>) {
        let ctl = installed().expect("the sheet is installed");
        *ctl.pick_folder.borrow_mut() = Rc::new(move || folder.clone());
        *ctl.pick_entry_file.borrow_mut() = Rc::new(move || entry.clone());
    }

    #[test]
    fn browse_opens_the_dialog_without_the_engine_pool() {
        let (app, stub) = page_engine(None);
        tall(&app);
        let state = app.global::<ImportState>();
        stand_in_pickers(
            Some(PathBuf::from("/photos/2026/12/Bathurst 108")),
            None,
        );
        let before = stub.calls.lock().unwrap().len();

        click_label(&app, "Browse…");
        // The press itself only raises the busy words: the dialog opens
        // one turn later, and nothing has reached the engine.
        assert!(state.get_picking_folder());
        assert_eq!(stub.calls.lock().unwrap().len(), before);

        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));
        settle(&app);
        assert!(!state.get_picking_folder(), "the busy words clear");
        assert_eq!(state.get_folder(), "/photos/2026/12/Bathurst 108");
        assert_eq!(state.get_album(), "Bathurst 108");
        assert_eq!(
            stub.calls.lock().unwrap().len(),
            before,
            "Browse never touches the command pool: {:?}",
            stub.calls.lock().unwrap()
        );
    }

    #[test]
    fn the_entry_list_button_picks_on_the_window_and_counts_on_the_engine() {
        assert_eq!(
            entry_count_words(&json!({ "count": 12 })).as_deref(),
            Some("12 entries loaded")
        );
        assert_eq!(entry_count_words(&Value::Null), None);

        let list = std::env::temp_dir().join(format!(
            "conrod-entry-list-{}.csv",
            std::process::id()
        ));
        std::fs::write(&list, "7,Norris\n8,Smith\n").expect("the entry list file");
        let (app, stub) = page_engine(None);
        tall(&app);
        let state = app.global::<ImportState>();
        state.invoke_advanced_toggled(true);
        settle(&app);
        assert_eq!(state.get_entries_label(), "");
        // The stand-in records that the dialog ran on this thread. The
        // busy words clear when the engine's count lands back on the
        // loop; the no-event-loop test backend drops pool replies, so
        // the clearing itself is proven by the Browse test above, whose
        // whole path stays on the window.
        let picked = Arc::new(Mutex::new(false));
        {
            let ctl = installed().expect("the sheet is installed");
            let seen = picked.clone();
            let file = list.clone();
            *ctl.pick_entry_file.borrow_mut() = Rc::new(move || {
                *seen.lock().unwrap() = true;
                Some(file.clone())
            });
        }

        click_label(&app, "Entry list (CSV or JSON)…");
        assert!(state.get_picking_entries());

        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));
        settle(&app);
        assert!(*picked.lock().unwrap(), "the picker ran on the window");
        // The dialog is the window's own: the file the sheet picked is
        // what the engine is asked to count, never a pool-side picker.
        let calls = wait_for(&stub, "import_entries");
        let (_, args) = calls
            .iter()
            .find(|(name, _)| name == "import_entries")
            .expect("the count");
        assert_eq!(args["csv"], json!("7,Norris\n8,Smith\n"));
        assert!(
            !stub
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|(name, _)| name == "import_entries_file"),
            "no dialog was queued on the pool"
        );

        let _ = std::fs::remove_file(&list);
    }

    #[test]
    fn the_scan_carries_every_choice_the_advanced_block_makes() {
        let (app, stub) = page_engine(None);
        let state = app.global::<ImportState>();
        state.invoke_advanced_toggled(true);
        state.invoke_subfolders_toggled(false);
        state.invoke_burst_gap_changed(2.0);
        state.invoke_grouping_stacks_toggled(false);
        state.invoke_grouping_sensitivity_picked(3);
        state.invoke_grouping_pause_changed(1.5);
        state.invoke_grouping_keep_pans_toggled(false);
        state.invoke_grouping_merge_toggled(false);
        state.invoke_grouping_focus_anchor_toggled(false);
        settle(&app);

        click_element(&app, &import_button(&app));
        let calls = wait_for(&stub, "scan");
        let (_, args) = calls
            .iter()
            .find(|(name, _)| name == "scan")
            .expect("the scan");
        assert_eq!(args["recursive"], json!(false));
        assert_eq!(args["burstGap"], json!(2.0));
        assert_eq!(args["groupingStacks"], json!(false));
        assert_eq!(args["groupingSensitivity"], json!("eager"));
        assert_eq!(args["groupingPause"], json!(1.5));
        assert_eq!(args["groupingKeepPans"], json!(false));
        assert_eq!(args["groupingMerge"], json!(false));
        assert_eq!(args["groupingFocusAnchor"], json!(false));
        assert_eq!(args["stage"], json!("all"));
    }
}
