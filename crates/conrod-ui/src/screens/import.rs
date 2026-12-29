//! The Import sheet (`--page import`, `--sheet import`), split lanes L46a and
//! L46b.
//!
//! The folder at the top; what is in it and which of its photos come along
//! (`import_wall`); and how the album is made of them: the name that follows the
//! folder, the shoot type and the collapsed sentence saying what it does (with
//! its policy body behind Change/Hide), the workflow, the scope identification
//! reads, the strictness slider, the honest write promise and its one tick, and
//! the Advanced fold with the burst gap, the shared stacking body and the entry
//! list. The footer holds the reason the primary is unavailable and the two
//! actions.
//!
//! Every sentence comes from the ported conrod-view modules, exactly as
//! `frontend/src/screens/Import.tsx` built it: `import_sheet` owns the button's
//! words, the blocked reason and the promise, `preset_policy` the collapsed
//! line and the policy card, `grouping_fields` the stacking choices,
//! `workflow`/`identify` the hints, `wizard` the shoot-type list (the presets
//! the backend still offers). This module keeps the draft the sheet edits and
//! turns it into the `scan` command React sent.
//!
//! The policy card is the Shoot settings sheet's own (`policy_card`), over this
//! sheet's draft.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Map, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use conrod_io::drive;
use conrod_view::grouping_fields::{
    grouping_of, sensitivity_id, sensitivity_index, GroupingValues,
};
use conrod_view::i18n::t;
use conrod_view::identify::{identify_scope_of, IDENTIFY_SCOPE_OPTIONS};
use conrod_view::import_sheet::{
    import_action_label, import_blocked_reason, policy_sentence, write_promise, writes_on_import,
    Folder,
};
use conrod_view::import_wall::{Place, Wall};
use conrod_view::preset_policy::{
    apply_overrides, default_summary, is_on, next_overrides, note_list, Summary,
};
use conrod_view::review::filename;
use conrod_view::settings::{
    strictness_hint, strictness_id, strictness_in, strictness_index, strictness_of,
    strictness_stops,
};
use conrod_view::wizard::{profile_defaults, profile_of, shoot_type_options};
use conrod_view::workflow::{
    workflow_hint, workflow_includes_identify, workflow_mode_of, WORKFLOW_OPTIONS,
};

use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::prefs::Prefs;
use crate::screens::import_wall::ImportWall;
use crate::screens::policy_card;
use crate::{App, ImportState, ImportWallState};

/// React's `DEFAULT_GAP`: the burst gap the engine gets when nothing is stored.
const DEFAULT_GAP: f64 = 1.5;
/// How long the folder has to stand still before it is looked into.
const LOOK_AFTER: Duration = Duration::from_millis(250);

/// The draft the sheet edits and the settings it started from.
struct Draft {
    folder: String,
    /// What is in it, once the engine has looked.
    found: Folder,
    album: String,
    /// Whether the album name still follows the folder's own name.
    album_follows: bool,
    /// The shoot type's engine id, e.g. `motorsport-track`.
    shoot: String,
    workflow: &'static str,
    scope: &'static str,
    /// The strictness the photographer chose: here, in setup or in Settings.
    /// `None` leaves it to the shoot type, as the engine does.
    strictness: Option<&'static str>,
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
    /// The line at the top of the sheet when Lightroom sent this folder
    /// (its photo count and the name Lightroom gave it), or empty.
    from_lightroom: String,
    /// The name Lightroom sent with this folder, carried into the scan so
    /// the album keeps it exactly. Cleared when the folder is edited by hand.
    lightroom_origin: String,
    /// Only these photos (Lightroom's collection or selection) are imported,
    /// never the rest of the folder. Cleared with the origin above.
    only_photos: Vec<String>,
}

impl Draft {
    /// The summary with the photographer's defaults for the shoot type and this
    /// draft's own policy switches applied, the way the engine resolves them.
    fn recompute(&mut self) {
        let profile = Value::Object(profile_of(Some(&self.settings)));
        self.summary = apply_overrides(
            &default_summary(Some(&self.shoot)),
            Some(&Value::Object(self.overrides.clone())),
            Some(&Value::Object(profile_defaults(
                Some(&profile),
                &self.shoot,
            ))),
        );
    }

    /// The strictness the scan will use.
    fn strictness(&self) -> &'static str {
        self.strictness
            .unwrap_or_else(|| strictness_of(Some(&self.summary.blur)))
    }

    fn gap_ok(&self) -> bool {
        self.burst_gap.is_finite() && self.burst_gap > 0.0 && self.burst_gap <= 60.0
    }

    /// Why there is nothing to press yet. `ticked` is how many photos would come
    /// along, once that is known.
    fn blocked(&self, ticked: Option<usize>) -> Option<String> {
        import_blocked_reason(&self.folder, &self.found, ticked, self.busy, self.gap_ok())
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
    fn foot_note(&self, ticked: Option<usize>) -> String {
        let reason = self.blocked(ticked).unwrap_or_default();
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
}

fn installed() -> Option<Rc<ImportCtl>> {
    INSTALLED.with(|slot| slot.borrow().clone())
}

/// Some of the wall's pictures are ready.
pub(super) fn pictures_landed() {
    if let Some(ctl) = installed() {
        ctl.wall.drain();
    }
}

/// Other photos would come along than before.
pub(super) fn ticks_changed() {
    if let Some(ctl) = installed() {
        ctl.sync_foot();
    }
}

/// A folder was picked in the list beside the wall.
pub(super) fn choose(folder: &str) {
    if let Some(ctl) = installed() {
        ctl.edit_folder(folder);
    }
}

/// What the sheet draws, and the engine when one is there to ask.
struct ImportCtl {
    app: slint::Weak<App>,
    draft: RefCell<Draft>,
    /// The photos of the folder.
    wall: Rc<ImportWall>,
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
    /// Looks into the folder a moment after its last change, so a path that is
    /// being typed is not asked about letter by letter.
    look_timer: slint::Timer,
    /// Which change of the folder an answer has to belong to.
    looks: Cell<u64>,
}

#[cfg(test)]
pub fn install(app: &App, engine: Option<Arc<dyn EngineApi>>, sample: bool, state: Option<&str>) {
    install_adopting(app, engine, sample, state, None, None);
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
    prefs: Option<Rc<RefCell<Prefs>>>,
) {
    let ctl = ImportCtl::new(app, engine, adopt, prefs);
    if sample {
        ctl.seed_sample_folder();
    }
    // `--state advanced` is the sheet with the Advanced block open and the
    // settings scrolled to their end.
    if state == Some("advanced") {
        let mut draft = ctl.draft.borrow_mut();
        draft.advanced_open = true;
        drop(draft);
        let state = app.global::<ImportState>();
        state.set_pin_end(true);
    }
    INSTALLED.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));
    ImportCtl::wire(&ctl);
    ctl.look_into_folder();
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
                state.set_album(folder_name(folder).into());
            }
        }
    }
    raise(app);
}

/// Whether the photographer has typed into the sheet already: a folder, or
/// an album name of their own. Lightroom's fill asks before replacing either.
pub fn draft_is_typed(app: &App) -> bool {
    let Some(ctl) = installed() else {
        return !app.global::<ImportState>().get_folder().is_empty();
    };
    let draft = ctl.draft.borrow();
    !draft.folder.trim().is_empty() || (!draft.album_follows && !draft.album.trim().is_empty())
}

/// Fill the sheet in for a folder Lightroom sent, and raise it. Nothing is
/// scanned: the photographer picks the shoot type and presses Start. When
/// the sheet already holds typed words, the photographer is asked first and
/// the fill waits for their answer -- their draft is never lost silently.
/// `only_photos` is the exact keep list of a collection or selection (empty
/// for a whole folder): only those photos are looked at, shown and scanned.
/// `done` runs once the question is answered (or at once, when there is no
/// question): the caller confirms the request to the engine with it, so a
/// request is filed away only after the window has acted on it.
pub fn fill_from_lightroom(
    app: &App,
    folder: &str,
    recursive: bool,
    album_name: &str,
    origin: &str,
    only_photos: &[String],
    line: &str,
    done: impl FnOnce() + 'static,
) {
    let done = std::rc::Rc::new(std::cell::RefCell::new(Some(done)));
    let (folder, album_name, origin, line) = (
        folder.to_string(),
        album_name.to_string(),
        origin.to_string(),
        line.to_string(),
    );
    let only_photos: Vec<String> = only_photos.to_vec();
    let fill = {
        let (folder, album_name, origin, line, only_photos) = (
            folder.clone(),
            album_name.clone(),
            origin.clone(),
            line.clone(),
            only_photos.clone(),
        );
        move |app: &App| {
            if let Some(ctl) = installed() {
                ctl.fill_lightroom(
                    &folder,
                    recursive,
                    &album_name,
                    &origin,
                    &only_photos,
                    &line,
                );
            } else {
                let state = app.global::<ImportState>();
                state.set_folder(folder.clone().into());
                state.set_album(album_name.clone().into());
                state.set_from_lightroom(line.clone().into());
            }
            raise(app);
        }
    };
    if draft_is_typed(app) {
        let weak = app.as_weak();
        let done = done.clone();
        crate::dialogs::confirm(
            app,
            &t("Replace this import?", None, None),
            &t(
                "Lightroom sent a folder to cull. Replace what is on this screen with it? What you typed is not kept.",
                None,
                None,
            ),
            &t("Replace", None, None),
            false,
            move |go| {
                if let Some(app) = weak.upgrade() {
                    if go {
                        fill(&app);
                    }
                    if let Some(run) = done.borrow_mut().take() {
                        run();
                    }
                }
            },
        );
        return;
    }
    fill(app);
    let run = done.borrow_mut().take();
    if let Some(run) = run {
        run();
    };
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
        prefs: Option<Rc<RefCell<Prefs>>>,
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
        let strictness = strictness_in(|key| settings.get(key));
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
        let mut draft = Draft {
            folder: String::new(),
            found: Folder::Unknown,
            album: String::new(),
            album_follows: true,
            summary: default_summary(Some(&shoot)),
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
            from_lightroom: String::new(),
            lightroom_origin: String::new(),
            only_photos: Vec::new(),
        };
        draft.recompute();
        Rc::new(ImportCtl {
            app: app.as_weak(),
            draft: RefCell::new(draft),
            wall: ImportWall::new(app, prefs),
            exec: engine.map(Exec::new),
            pick_folder: RefCell::new(Rc::new(crate::dialogs::pick_folder)),
            pick_entry_file: RefCell::new(Rc::new(|| {
                crate::dialogs::pick_file("Import entry list", &[crate::dialogs::CSV_JSON])
            })),
            pick_timer: RefCell::new(slint::Timer::default()),
            look_timer: slint::Timer::default(),
            looks: Cell::new(0),
        })
    }

    /// The folder the demo page opens with: React's baseline is the sheet with a
    /// folder typed and the album name following it. A real opening of the sheet
    /// starts with an empty draft, so only `--page import` seeds one.
    fn seed_sample_folder(&self) {
        let mut draft = self.draft.borrow_mut();
        draft.folder = sample_folder();
        draft.album = folder_name(&draft.folder).to_string();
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
        state.set_from_lightroom(draft.from_lightroom.clone().into());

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
        let identifies = workflow_includes_identify(Some(draft.workflow));
        state.set_policy_line(policy_sentence(Some(&draft.summary), identifies).into());
        state.set_policy_open(draft.policy_open);
        state.set_policy_groups(model(policy_card::groups(&draft.summary)));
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
        state.set_strictness(strictness_index(Some(draft.strictness())));
        let mut reason = strictness_hint(Some(draft.strictness()));
        if draft.strictness.is_none() {
            reason.push(' ');
            reason.push_str(&t("Set by the shoot type.", None, None));
        }
        state.set_strictness_hint(reason.into());

        state.set_write_xmp(draft.write_xmp);
        state.set_write_promise(write_promise(draft.write_xmp, Some(&draft.settings)).into());

        // The Advanced block: the fold, its two fields, and the entry list only
        // while the shoot type reads numbers.
        state.set_advanced(draft.advanced_open);
        state.set_burst_gap(draft.burst_gap as f32);
        state.set_grouping_stacks(draft.grouping.stacks);
        state.set_grouping_sensitivity(sensitivity_index(Some(draft.grouping.sensitivity)));
        state.set_grouping_pause(draft.grouping.pause as f32);
        state.set_grouping_keep_pans(draft.grouping.keep_pans);
        state.set_grouping_merge(draft.grouping.merge);
        state.set_grouping_focus_anchor(draft.grouping.focus_anchor);
        state.set_entries_available(is_on(&draft.summary, "numbers"));
        state.set_entries_label(draft.entries.clone().into());

        state.set_subfolders(draft.recursive);
        // While the folder is read again the switch stays as it was.
        if draft.found != Folder::Counting {
            state.set_has_subfolders(!draft.recursive || self.wall.has_subfolders());
        }
        state.set_joins(draft.found.joins().unwrap_or_default().into());
        let wall = app.global::<ImportWallState>();
        let words = draft.found.no_wall();
        let wall_state = match &draft.found {
            _ if words.is_none() => "",
            Folder::Unknown => "none",
            Folder::Counting => "looking",
            _ => "nothing",
        };
        wall.set_state(wall_state.into());
        let (title, text) = words.unwrap_or_default();
        wall.set_state_title(title.into());
        wall.set_state_text(text.into());
        drop(draft);
        self.sync_foot();
    }

    /// The footer: how many photos come along, and why none can.
    fn sync_foot(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = app.global::<ImportState>();
        let draft = self.draft.borrow();
        let ticked = self.wall.ticked();
        state.set_blocked_reason(draft.blocked(ticked).unwrap_or_default().into());
        state.set_foot_note(draft.foot_note(ticked).into());
        let photos = ticked
            .map(|photos| photos as f64)
            .or(draft.found.fresh().map(|photos| photos as f64));
        let sent = !draft.from_lightroom.is_empty();
        state.set_action_label(import_action_label(photos, draft.scanning, sent).into());
        state.set_busy(draft.busy);
    }

    /// Wire the sheet's callbacks. Every one edits the draft and re-syncs; the
    /// primary is the only one that talks to the engine.
    fn wire(ctl: &Rc<ImportCtl>) {
        let app = ctl.app.upgrade().expect("the window is open");
        let state = app.global::<ImportState>();

        ctl.wall.wire();
        {
            let ctl = ctl.clone();
            app.global::<ImportWallState>().on_shown(move |on| {
                ctl.wall.set_shown(on);
                if on {
                    ctl.ask_places();
                }
            });
        }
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
                draft.strictness = Some(strictness_id(index as i64));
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
                policy_card::fold(&title);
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
                ctl.look_into_folder();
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
        // Editing the folder by hand ends the Lightroom story the sheet was
        // filled in with; the fill below sets both again when it means to.
        draft.lightroom_origin.clear();
        draft.from_lightroom.clear();
        draft.only_photos.clear();
        let following = draft.album_follows
            && (draft.album.is_empty() || draft.album == folder_name(&draft.folder));
        draft.folder = words.to_string();
        if following {
            draft.album = if draft.folder.is_empty() {
                String::new()
            } else {
                folder_name(&draft.folder).to_string()
            };
        }
        drop(draft);
        self.look_into_folder();
        self.sync();
    }

    /// Fill the draft in for a folder Lightroom sent: the folder, whether its
    /// subfolders count, the album name Lightroom named, and the exact keep
    /// list of a collection or selection. The sheet then looks into the
    /// folder as if it had been typed; nothing is started.
    fn fill_lightroom(
        &self,
        folder: &str,
        recursive: bool,
        album_name: &str,
        origin: &str,
        only_photos: &[String],
        line: &str,
    ) {
        self.edit_folder(folder);
        let mut draft = self.draft.borrow_mut();
        draft.recursive = recursive;
        draft.album = album_name.to_string();
        draft.album_follows = false;
        draft.lightroom_origin = origin.to_string();
        draft.only_photos = only_photos.to_vec();
        draft.from_lightroom = line.to_string();
        drop(draft);
        self.look_into_folder();
        self.sync();
    }

    /// Ask the engine what an import of the folder would find.
    fn look_into_folder(&self) {
        let look = self.looks.get() + 1;
        self.looks.set(look);
        self.look_timer.stop();
        if self.exec.is_none() || self.draft.borrow().folder.trim().is_empty() {
            self.set_found(Folder::Unknown, false);
            return;
        }
        self.set_found(Folder::Counting, false);
        self.look_timer
            .start(slint::TimerMode::SingleShot, LOOK_AFTER, move || {
                if let Some(ctl) = installed() {
                    ctl.ask_folder(look);
                }
            });
    }

    fn ask_folder(&self, look: u64) {
        let (Some(exec), Some(app)) = (&self.exec, self.app.upgrade()) else {
            return;
        };
        let (folder, recursive, only) = {
            let draft = self.draft.borrow();
            (
                draft.folder.trim().to_string(),
                draft.recursive,
                draft.only_photos.clone(),
            )
        };
        let landed = move |found: Folder, slow: bool| {
            if let Some(ctl) = installed().filter(|ctl| ctl.looks.get() == look) {
                ctl.set_found(found, slow);
                ctl.sync();
            }
        };
        exec.run_or(
            &app,
            move |engine| {
                let mut args = json!({ "root": folder, "recursive": recursive });
                if !only.is_empty() {
                    args["only"] = json!(only);
                }
                let found = folder_of(engine.call("folder_photos", args));
                (found, drive::classify(Path::new(&folder)).gentle())
            },
            move |_app, (found, slow)| landed(found, slow),
            move |_app| landed(Folder::Unread, false),
        );
    }

    /// What is in the folder, as far as it is known: the wall shows its photos,
    /// all of them ticked.
    fn set_found(&self, mut found: Folder, slow: bool) {
        let mut root = PathBuf::from(self.draft.borrow().folder.trim());
        let mut photos = Wall::default();
        if let Folder::Read(found) = &mut found {
            if !found.root.is_empty() {
                root = PathBuf::from(&found.root);
            }
            let name = folder_name(&self.draft.borrow().folder).to_string();
            photos = match std::mem::take(&mut found.folders) {
                folders if folders.is_empty() => photos,
                folders => Wall::new(&name, folders),
            };
        }
        self.draft.borrow_mut().found = found;
        self.wall.show(photos, root, slow);
    }

    /// Ask for the folders beside the library's albums: where the rest of a
    /// shoot usually is.
    fn ask_places(&self) {
        let (Some(exec), Some(app)) = (&self.exec, self.app.upgrade()) else {
            return;
        };
        exec.call(&app, "import_places", json!({}), |_app, reply| {
            let places = reply
                .ok()
                .and_then(|reply| reply.get("places").cloned())
                .and_then(|places| serde_json::from_value::<Vec<Place>>(places).ok());
            if let (Some(ctl), Some(places)) = (installed(), places) {
                ctl.wall.set_places(places);
            }
        });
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
        ctl.pick_timer
            .borrow()
            .start(slint::TimerMode::SingleShot, Duration::ZERO, move || {
                if let Some(ctl) = weak.upgrade() {
                    ctl.open_folder_picker();
                }
            });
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
        ctl.pick_timer
            .borrow()
            .start(slint::TimerMode::SingleShot, Duration::ZERO, move || {
                if let Some(ctl) = weak.upgrade() {
                    ctl.open_entry_picker();
                }
            });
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
            clear,
        );
    }

    /// `Import …`: the scan's arguments and the choices it remembers, exactly
    /// as `startScan` sent them; then the sheet closes.
    fn start(&self) {
        let mut draft = self.draft.borrow_mut();
        if draft.blocked(self.wall.ticked()).is_some() {
            return;
        }
        draft.busy = true;
        let label = if draft.album.trim().is_empty() {
            folder_name(&draft.folder).to_string()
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
            "autoApply": draft.write_xmp,
            // Untick above and this run also writes nothing into the source
            // files, even for an album that already exists.
            "readOnly": !draft.write_xmp,
        });
        // The strictness travels only when the photographer chose one.
        if draft.strictness_touched {
            args["blurStrictness"] = json!(draft.strictness());
        }
        if !draft.lightroom_origin.trim().is_empty() {
            args["lightroomOrigin"] = json!(draft.lightroom_origin.trim());
        }
        if !draft.only_photos.is_empty() {
            args["onlyPhotos"] = json!(draft.only_photos);
        }
        let left_out = self.wall.left_out();
        if !left_out.is_empty() {
            args["leaveOut"] = json!(left_out);
        }
        drop(draft);
        // The drive is the scan's from here on.
        self.wall.rest();
        self.sync();
        let Some(app) = self.app.upgrade() else {
            return;
        };
        app.global::<ImportState>().set_last_command("scan".into());
        if let Some(exec) = &self.exec {
            exec.call(&app, "scan", args, |app, reply| {
                app.global::<ImportState>()
                    .set_last_command("scan sent".into());
                if let Some(ctl) = installed() {
                    ctl.started(app, reply);
                }
            });
        }
        lower(&app);
    }

    /// The engine's answer to the import: the album's progress opens and the
    /// next import starts with an empty sheet. One that was refused is back on
    /// screen as it was, with the reason.
    fn started(&self, app: &App, reply: anyhow::Result<Value>) {
        self.draft.borrow_mut().busy = false;
        match reply {
            Ok(value) => {
                self.draft.borrow_mut().album_follows = true;
                self.draft.borrow_mut().album.clear();
                self.edit_folder("");
                let shell = app.global::<crate::Shell>();
                match value.get("jobId").and_then(Value::as_i64) {
                    Some(job) => shell.invoke_open_scan(job as i32),
                    None => shell.invoke_set_page("scan".into()),
                }
            }
            Err(error) => {
                self.sync();
                raise(app);
                crate::toast(app, &error.to_string(), true);
            }
        }
    }
}

/// A folder's own name, however its path was typed.
fn folder_name(path: &str) -> &str {
    filename(path.trim().trim_end_matches(['/', '\\']))
}

fn folder_of(reply: anyhow::Result<Value>) -> Folder {
    match reply.map(serde_json::from_value) {
        Ok(Ok(found)) => Folder::Read(found),
        _ => Folder::Unread,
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

    fn pick_shoot(app: &App, id: &str) {
        let state = app.global::<ImportState>();
        let options = state.get_shoot_options();
        let at = (0..options.row_count())
            .find(|index| options.row_data(*index).as_deref() == Some(id))
            .unwrap_or_else(|| panic!("{id} is not offered"));
        state.invoke_shoot_picked(at as i32);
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
        let words = app.global::<ImportState>().get_action_label();
        let mut found = None;
        app.root_element().visit_descendants(|element| {
            if element.accessible_role() == Some(AccessibleRole::Button)
                && element.accessible_label().as_ref() == Some(&words)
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
            "Write the files after the scan",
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
    fn the_shoot_type_rewrites_the_line_under_it() {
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
        let sentence = state.get_policy_line();
        assert!(sentence.starts_with("Looks for cars, bikes"), "{sentence}");
        assert!(sentence.contains("number plates"), "{sentence}");
        assert!(!sentence.contains("race numbers"), "{sentence}");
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
        pick_shoot(&app, "motorsport-track");
        assert_eq!(state.get_strictness(), 0, "track days are critical");
        assert_eq!(
            state.get_strictness_hint(),
            "Stars need visibly crisp edges. For track and race work. Set by the shoot type."
        );
        // A level chosen here stays, whatever the type.
        state.invoke_strictness_picked(3);
        pick_shoot(&app, "motorsport-meet");
        assert_eq!(state.get_strictness(), 3);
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
            .starts_with("Stars, colour labels and keywords go into"));
        click_label(&app, "Write the files after the scan");
        assert!(!state.get_write_xmp());
        assert_eq!(
            state.get_write_promise(),
            "Nothing goes into the files until you export."
        );
        click_label(&app, "Write the files after the scan");
        assert!(state.get_write_xmp());
    }

    const DAY: &str = "/photos/2026/12/Bathurst 108";

    /// What the engine says of a folder. A photo whose name ends in `*` is in
    /// the library already.
    fn reply(root: &str, folders: &[(&str, &[&str])], album: Option<&str>) -> Value {
        let names = || folders.iter().flat_map(|(_, names)| names.iter());
        let photo = |name: &&str| json!({ "name": name.trim_end_matches('*'), "known": name.ends_with('*') });
        let folders: Vec<Value> = folders
            .iter()
            .map(|(path, names)| {
                json!({ "path": path, "photos": names.iter().map(photo).collect::<Vec<_>>() })
            })
            .collect();
        json!({
            "root": root,
            "photos": names().count(),
            "fresh": names().filter(|name| !name.ends_with('*')).count(),
            "album": album,
            "folders": folders,
        })
    }

    fn land(app: &App, ctl: &ImportCtl, reply: anyhow::Result<Value>) {
        ctl.set_found(folder_of(reply), false);
        ctl.sync();
        settle(app);
    }

    /// The sheet over an engine, with a folder in it that was looked into.
    fn looked_into(folders: &[(&str, &[&str])]) -> (App, Rc<ImportCtl>, Arc<Stub>) {
        let (app, stub) = page_engine(None);
        let ctl = installed().unwrap();
        ctl.wall.set_shown(true);
        ctl.edit_folder(DAY);
        land(&app, &ctl, Ok(reply(DAY, folders, None)));
        (app, ctl, stub)
    }

    const THREE: &[(&str, &[&str])] = &[("", &["1.CR3", "2.CR3", "3.CR3"])];
    const DEEP: &[(&str, &[&str])] = &[
        ("", &["1.CR3", "2.CR3"]),
        ("card b/100EOS", &["3.CR3", "4.CR3", "5.CR3"]),
    ];

    /// The names of the photos on the wall, those with a tick first.
    fn on_the_wall(app: &App) -> (Vec<String>, Vec<String>) {
        let tiles = app.global::<ImportWallState>().get_tiles();
        let mut tiles: Vec<_> = tiles.iter().filter(|tile| tile.row >= 0).collect();
        tiles.sort_by_key(|tile| tile.row);
        let names = |ticked: bool| {
            let some = tiles.iter().filter(|tile| tile.ticked == ticked);
            some.map(|tile| tile.name.to_string()).collect()
        };
        (names(true), names(false))
    }

    #[test]
    fn the_sheet_says_what_is_in_the_folder_before_the_import() {
        let (app, ctl, _) = looked_into(THREE);
        let state = app.global::<ImportState>();
        let wall = app.global::<ImportWallState>();
        assert_eq!(wall.get_state(), "");
        assert_eq!(wall.get_line(), "3 photos");
        assert_eq!(on_the_wall(&app).0, ["1.CR3", "2.CR3", "3.CR3"]);
        assert_eq!(state.get_action_label(), "Import 3 photos");

        // Another folder is another question, and it takes a moment.
        ctl.edit_folder("/photos/2026/12/Elsewhere");
        settle(&app);
        assert_eq!(wall.get_state(), "looking");
        assert_eq!(wall.get_state_title(), "Looking for photos…");
        assert_eq!(on_the_wall(&app).0.len(), 0, "the last folder's are gone");
        assert_eq!(state.get_action_label(), "Import photos");
        assert_eq!(
            state.get_blocked_reason(),
            "",
            "a slow drive holds nobody up"
        );

        land(&app, &ctl, Err(anyhow::anyhow!("gone")));
        assert_eq!(wall.get_state(), "nothing");
        assert_eq!(wall.get_state_title(), "This folder cannot be opened");
        assert_eq!(state.get_blocked_reason(), "Nothing new to import.");
        land(&app, &ctl, Ok(reply(DAY, &[], None)));
        assert_eq!(wall.get_state_title(), "No photos in this folder");

        ctl.edit_folder("");
        assert_eq!(wall.get_state(), "none");
        assert_eq!(wall.get_state_title(), "Choose a folder to see its photos");
        assert_eq!(state.get_blocked_reason(), "Choose a folder to import.");
    }

    #[test]
    fn a_photo_without_its_tick_stays_out_of_the_import() {
        let (app, _ctl, stub) = looked_into(DEEP);
        let state = app.global::<ImportState>();
        let wall = app.global::<ImportWallState>();
        click_label(&app, "2.CR3");
        assert_eq!(on_the_wall(&app).1, ["2.CR3"]);
        assert_eq!(wall.get_line(), "4 of 5 selected");
        assert_eq!(state.get_action_label(), "Import 4 photos");
        // The keys go on from the photo that was pressed: right, right, Space.
        key(&app, Key::RightArrow);
        key(&app, Key::RightArrow);
        type_words(&app, " ");
        assert_eq!(on_the_wall(&app).1, ["2.CR3", "4.CR3"]);

        // With some of them ticked it ticks the rest, then it takes them all off.
        click_label(&app, "Select all");
        assert_eq!(state.get_action_label(), "Import 5 photos");
        click_label(&app, "Select all");
        assert_eq!(state.get_blocked_reason(), "Select the photos to import.");
        assert_eq!(import_button(&app).accessible_enabled(), Some(false));
        click_label(&app, "Select all");

        click_label(&app, "1.CR3");
        click_label(&app, "5.CR3");
        click_element(&app, &import_button(&app));
        let calls = wait_for(&stub, "scan");
        let (_, args) = calls.iter().find(|(name, _)| name == "scan").unwrap();
        assert_eq!(args["leaveOut"], json!(["1.CR3", "card b/100EOS/5.CR3"]));
    }

    #[test]
    fn the_folders_inside_it_can_be_looked_at_and_left_out_one_by_one() {
        let (app, _ctl, _) = looked_into(DEEP);
        let state = app.global::<ImportState>();
        let rows = || -> Vec<String> {
            let rows = app.global::<ImportWallState>().get_folders();
            rows.iter()
                .map(|row| format!("{} {}", row.name, row.photos))
                .collect()
        };
        assert_eq!(rows(), ["Bathurst 108 5", "card b/100EOS 3"]);
        click_label(&app, "card b/100EOS");
        assert_eq!(on_the_wall(&app).0, ["3.CR3", "4.CR3", "5.CR3"]);
        click_label(&app, "Import card b/100EOS");
        assert_eq!(on_the_wall(&app).1.len(), 3);
        assert_eq!(state.get_action_label(), "Import 2 photos");
        // The list is one stop for the keys.
        key(&app, Key::UpArrow);
        key(&app, Key::Return);
        assert_eq!(
            on_the_wall(&app).0,
            ["1.CR3", "2.CR3"],
            "the whole folder again"
        );
        assert_eq!(on_the_wall(&app).1.len(), 3);
    }

    #[test]
    fn a_folder_beside_an_album_is_a_click_away() {
        let (app, ctl, _) = looked_into(THREE);
        let place = |name: &str| Place {
            path: format!("/photos/2026/12/{name}"),
            name: name.into(),
            within: "/photos/2026/12".into(),
        };
        ctl.wall
            .set_places(vec![place("Bathurst 108"), place("Bathurst 109")]);
        settle(&app);
        let rows = || -> Vec<String> {
            let rows = app.global::<ImportWallState>().get_folders();
            rows.iter().map(|row| row.name.to_string()).collect()
        };
        assert_eq!(rows(), ["2026/12", "Bathurst 108", "Bathurst 109"]);
        assert_eq!(
            app.global::<ImportWallState>()
                .get_folders()
                .row_data(1)
                .unwrap()
                .photos,
            "3",
            "the chosen one opens where it stands"
        );
        click_label(&app, "Bathurst 109");
        let state = app.global::<ImportState>();
        assert_eq!(state.get_folder(), "/photos/2026/12/Bathurst 109");
        assert_eq!(state.get_album(), "Bathurst 109");
        assert_eq!(
            rows(),
            ["2026/12", "Bathurst 108", "Bathurst 109"],
            "nothing moves"
        );
        let row = app
            .global::<ImportWallState>()
            .get_folders()
            .row_data(2)
            .unwrap();
        assert!(row.current && !row.boxed, "it is being looked into");
    }

    #[test]
    fn a_folder_that_is_an_album_takes_only_its_new_photos() {
        let (app, ctl, _) = looked_into(THREE);
        let state = app.global::<ImportState>();
        assert!(at(&app, "Album name").is_some());
        let some = [("", &["1.CR3*", "2.CR3", "3.CR3*"][..])];
        land(&app, &ctl, Ok(reply(DAY, &some, Some("Bathurst"))));
        assert!(state
            .get_joins()
            .starts_with("This folder is the album “Bathurst” already."));
        assert!(at(&app, "Album name").is_none(), "its settings are its own");
        assert_eq!(
            on_the_wall(&app).0,
            ["2.CR3"],
            "the new ones are shown first"
        );
        assert_eq!(state.get_action_label(), "Import 1 photo");
        app.global::<ImportWallState>()
            .invoke_filter_picked("all".into());
        settle(&app);
        assert_eq!(on_the_wall(&app).1, ["1.CR3", "3.CR3"]);
        click_label(&app, "1.CR3");
        assert_eq!(on_the_wall(&app).0, ["2.CR3"], "it cannot come along twice");

        let all = [("", &["1.CR3*"][..])];
        land(&app, &ctl, Ok(reply(DAY, &all, Some("Bathurst"))));
        assert_eq!(on_the_wall(&app).1, ["1.CR3"]);
        assert_eq!(state.get_blocked_reason(), "Nothing new to import.");
    }

    #[test]
    fn the_photos_are_seen_small_on_the_wall_and_large_on_their_own() {
        let _serial = crate::images::test_serial();
        let dir = std::env::temp_dir().join(format!("conrod-import-wall-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, width) in [("1.jpg", 1800), ("2.jpg", 600)] {
            image::RgbImage::from_pixel(width, 400, image::Rgb([40, 180, 90]))
                .save_with_format(dir.join(name), image::ImageFormat::Jpeg)
                .unwrap();
        }
        std::fs::write(dir.join("3.jpg"), b"not a picture").unwrap();
        let (app, ctl, _) = looked_into(THREE);
        let folder = dir.to_string_lossy().into_owned();
        ctl.edit_folder(&folder);
        let names = [("", &["1.jpg", "2.jpg", "3.jpg"][..])];
        land(&app, &ctl, Ok(reply(&folder, &names, None)));
        let wall = app.global::<ImportWallState>();
        let tile = |row: usize| wall.get_tiles().row_data(row).unwrap();
        let wait = |done: &dyn Fn() -> bool| {
            let limit = Instant::now() + Duration::from_secs(20);
            while !done() {
                assert!(Instant::now() < limit, "the pictures never came");
                ctl.wall.drain();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait(&|| tile(0).landed && tile(1).landed && tile(2).failed);
        assert!(
            tile(0).picture.size().width < 1000,
            "no larger than its tile needs"
        );

        // Enter shows the photo the keys are on; the arrows go on from there.
        click_label(&app, "Look at 1.jpg");
        key(&app, Key::Return);
        assert_eq!(
            (wall.get_look(), wall.get_look_place().as_str()),
            (0, "1 / 3")
        );
        wait(&|| wall.get_look_picture().size().width == 1620);
        key(&app, Key::RightArrow);
        assert_eq!(wall.get_look_name(), "2.jpg");
        wait(&|| wall.get_look_picture().size().width == 600);
        type_words(&app, " ");
        assert_eq!(on_the_wall(&app).1, ["2.jpg"]);
        key(&app, Key::Escape);
        assert_eq!(wall.get_look(), -1);
        assert!(
            app.global::<ImportState>().get_open(),
            "only the photo went away"
        );
        assert_eq!(wall.get_cursor(), 1);
        assert!(tile(0).landed);
        key(&app, Key::Escape);
        assert!(!app.global::<ImportState>().get_open());

        // The sheet is down: it holds no pictures and reads none.
        ctl.wall.set_shown(false);
        assert_eq!(wall.get_tiles().row_count(), 0);
        ctl.wall.set_shown(true);
        assert_eq!(on_the_wall(&app).1, ["2.jpg"], "the ticks are kept");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_narrow_window_keeps_every_part_of_the_sheet() {
        let (app, _ctl, _) = looked_into(DEEP);
        assert!(
            at(&app, "Import card b/100EOS").is_some(),
            "the folders have a column"
        );
        app.window().set_size(LogicalSize::new(900.0, 620.0));
        settle(&app);
        assert!(at(&app, "Import card b/100EOS").is_none());
        for label in [
            "Folder",
            "Browse…",
            "Include subfolders",
            "Select all",
            "1.CR3",
            "Album name",
            "Shoot type",
            "Cancel",
        ] {
            let (place, size) = at(&app, label).unwrap_or_else(|| panic!("no {label}"));
            let (right, foot) = (place.x + size.width, place.y + size.height);
            assert!(
                place.x >= 0.0 && right <= 900.0 && place.y >= 40.0 && foot <= 620.0,
                "{label} at {place:?}, {size:?}"
            );
        }
        // The folders are a menu there.
        app.global::<ImportWallState>().invoke_folder_named(1);
        settle(&app);
        assert_eq!(on_the_wall(&app).0, ["3.CR3", "4.CR3", "5.CR3"]);
    }

    #[test]
    fn folders_inside_are_asked_about_only_where_there_are_any() {
        let (app, ctl, _) = looked_into(THREE);
        let state = app.global::<ImportState>();
        assert!(at(&app, "Include subfolders").is_none());
        land(&app, &ctl, Ok(reply(DAY, DEEP, None)));
        click_label(&app, "Include subfolders");
        assert!(!state.get_subfolders());
        assert!(
            at(&app, "Include subfolders").is_some(),
            "it stays while the folder is read"
        );
        land(&app, &ctl, Ok(reply(DAY, THREE, None)));
        assert!(
            at(&app, "Include subfolders").is_some(),
            "it can be turned on again"
        );
    }

    #[test]
    fn a_refused_import_is_back_on_screen_and_a_started_one_leaves_an_empty_sheet() {
        let (app, ctl, _) = looked_into(THREE);
        let state = app.global::<ImportState>();
        ctl.start();
        assert!(!state.get_open(), "the sheet goes with the press");
        ctl.started(&app, Err(anyhow::anyhow!("Could not open folder")));
        assert!(state.get_open());
        assert_eq!(state.get_folder(), DAY);
        assert_eq!(state.get_blocked_reason(), "", "it can be tried again");

        ctl.start();
        ctl.started(&app, Ok(json!({ "jobId": 3 })));
        assert_eq!(state.get_folder(), "");
        assert_eq!(state.get_album(), "");
    }

    #[test]
    fn a_folder_is_named_by_its_last_part_however_it_was_typed() {
        assert_eq!(folder_name("/photos/Bathurst 108/"), "Bathurst 108");
        assert_eq!(folder_name("D:\\Photos\\Friday\\"), "Friday");
        assert_eq!(folder_name(" /photos/day "), "day");
        assert_eq!(folder_name("/"), "");
    }

    #[test]
    fn a_shoot_that_is_only_culled_is_not_asked_what_to_read() {
        let app = page(true, None);
        assert!(at(&app, "Identify").is_some());
        app.global::<ImportState>().invoke_workflow_picked(1);
        assert!(at(&app, "Identify").is_none());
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
        assert!(at(&app, "Burst gap").is_none());

        click_label(&app, "Advanced");
        assert!(state.get_advanced());
        for label in [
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
        for label in ["Burst gap", "Group photos into bursts"] {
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
        stand_in_pickers(Some(PathBuf::from("/photos/2026/12/Bathurst 108")), None);
        // What the sheet asks of its own accord as it comes up.
        let asked = || -> Vec<String> {
            let calls = stub.calls.lock().unwrap();
            let names = calls.iter().map(|(name, _)| name.clone());
            names
                .filter(|name| !["bootstrap", "import_places"].contains(&name.as_str()))
                .collect()
        };

        click_label(&app, "Browse…");
        // The press itself only raises the busy words: the dialog opens
        // one turn later, and nothing has reached the engine.
        assert!(state.get_picking_folder());
        assert!(asked().is_empty());

        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));
        settle(&app);
        assert!(!state.get_picking_folder(), "the busy words clear");
        assert_eq!(state.get_folder(), "/photos/2026/12/Bathurst 108");
        assert_eq!(state.get_album(), "Bathurst 108");
        assert!(
            asked().is_empty(),
            "Browse never touches the command pool: {:?}",
            asked()
        );
    }

    #[test]
    fn the_entry_list_button_picks_on_the_window_and_counts_on_the_engine() {
        assert_eq!(
            entry_count_words(&json!({ "count": 12 })).as_deref(),
            Some("12 entries loaded")
        );
        assert_eq!(entry_count_words(&Value::Null), None);

        let list =
            std::env::temp_dir().join(format!("conrod-entry-list-{}.csv", std::process::id()));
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
