// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Presets window (`--sheet presets`): every preset Conrod knows, for any
//! photo program that can use it.
//!
//! `presets_list` lists the whole catalogue with the programs that can apply
//! it; `presets_import` and `presets_remove` look after Conrod's own library;
//! `preset_apply` lays one preset over a scope of an album's photos with one
//! program, in the background. It answers only an operation and a task id:
//! the task's own detail (done) or error (failed) is the result, shown as it
//! is, and success is never claimed that those words do not make. Nothing here
//! runs during an import or a scan: an explicit press only.
//!
//! The window works with no album open: the list, search, import and remove
//! need none. Only the apply part does, and it says so.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use conrod_view::engine_text::engine_text_str;
use conrod_view::i18n::{fmt_number, t, tn};
use serde_json::{json, Value};
use slint::{ComponentHandle, Model};

use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::dialogs;
use crate::screens::{programs, review_sheets};
use crate::{App, ImportLine, PresetView, PresetsState, ProgramChoice, Shell};

thread_local! {
    /// The one Presets window there is, for the command pool's replies that
    /// land on the loop with no `Rc` of their own to use.
    static INSTALLED: RefCell<Option<Rc<PresetsCtl>>> = const { RefCell::new(None) };
}

fn installed() -> Option<Rc<PresetsCtl>> {
    INSTALLED.with(|slot| slot.borrow().clone())
}

/// The program the Lightroom next step belongs to, and the one whose own
/// window can be opened: the only two names this screen knows.
const LIGHTROOM: &str = "lightroom";
const GREYCARD: &str = "greycard";

/// One preset as `presets_list` listed it.
#[derive(Debug, Clone, PartialEq, Default)]
struct Preset {
    id: String,
    name: String,
    group: String,
    origin: String,
    detail: String,
    programs: Vec<String>,
    removable: bool,
    remembered: bool,
    available: bool,
}

/// One photo program as `presets_list` listed it.
#[derive(Debug, Clone, PartialEq, Default)]
struct Program {
    id: String,
    name: String,
    ready: bool,
    note: String,
}

/// What an album last had applied to it.
#[derive(Debug, Clone, PartialEq, Default)]
struct Remembered {
    id: String,
    program: String,
}

/// One line of the list: a group's name, or the preset at this index.
#[derive(Debug, Clone, PartialEq)]
enum Line {
    Header(String),
    Preset(usize),
}

/// How a run ended, as far as its own words say: failed, finished, or gone
/// from the engine's list with nothing known of its result.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Ended {
    Bad,
    Neutral,
    Done,
}

/// An apply the real engine is running, by its task id.
struct Running {
    task: i64,
}

/// What one apply press sent, kept for a test and for the words that follow.
#[derive(Debug, Clone, PartialEq, Default)]
struct ApplyCall {
    job: i64,
    preset_id: String,
    preset_name: String,
    program: String,
    scope: String,
    image_ids: Vec<i64>,
    include_edited: bool,
}

/// What the last import did, and what is left to decide.
#[derive(Debug, Clone, PartialEq, Default)]
struct ImportView {
    summary: String,
    /// The names and paths of the presets that were not replaced.
    conflicts: Vec<(String, String)>,
    decision: String,
    /// The file the photographer chose and the reason it was not taken.
    refused: Vec<(String, String)>,
}

/// The window and the command pool when an engine is open.
pub struct PresetsCtl {
    app: slint::Weak<App>,
    exec: RefCell<Option<Exec>>,
    /// The album the window speaks of: -1 with none.
    job: Cell<i64>,
    album: RefCell<String>,
    /// Bumped on every list and every close, so a late reply is dropped.
    generation: Cell<u64>,
    busy: Cell<bool>,
    presets: RefCell<Vec<Preset>>,
    programs: RefCell<Vec<Program>>,
    remembered: RefCell<Option<Remembered>>,
    problems: RefCell<Vec<String>>,
    load_error: RefCell<String>,
    loading: Cell<bool>,
    /// The chosen preset's id, and the chosen program's id.
    selected: RefCell<String>,
    program: RefCell<String>,
    query: RefCell<String>,
    /// Keep the choice over the next list (after an import or a remove).
    keep_choice: Cell<bool>,
    /// What to choose once the next list is in: an id, then a name.
    want: RefCell<Option<(String, String)>>,
    picked_count: Cell<i64>,
    keeper_count: Cell<i64>,
    /// The Review multi-select captured when the window was raised.
    selection: RefCell<Vec<i64>>,
    /// The one photo a single-photo ask would take.
    single: Cell<Option<i64>>,
    single_path: RefCell<String>,
    /// Raised from the inspector for this photo: the scope starts there.
    prefer_single: Cell<bool>,
    running: RefCell<Option<Running>>,
    last_apply: RefCell<Option<ApplyCall>>,
    import: RefCell<Option<ImportView>>,
    /// The native pickers, one turn after the press so the buttons are
    /// painted busy first; a test stands in for them.
    pick_timer: slint::Timer,
    pick_files: RefCell<Rc<dyn Fn() -> Vec<PathBuf>>>,
    pick_folder: RefCell<Rc<dyn Fn() -> Option<PathBuf>>>,
    /// A `--state` demo to put the window in once its first list is in.
    demo: RefCell<Option<String>>,
    /// Every command the window sent the engine, for a test.
    #[cfg(test)]
    sent: RefCell<Vec<(String, Value)>>,
}

/// Install the window's callbacks. The window draws the sheet from the start,
/// so this is installed for every run; the engine arrives with [`attach`].
pub fn install(app: &App, state: Option<&str>) -> Rc<PresetsCtl> {
    let ctl = Rc::new(PresetsCtl {
        app: app.as_weak(),
        exec: RefCell::new(None),
        job: Cell::new(-1),
        album: RefCell::new(String::new()),
        generation: Cell::new(0),
        busy: Cell::new(false),
        presets: RefCell::new(Vec::new()),
        programs: RefCell::new(Vec::new()),
        remembered: RefCell::new(None),
        problems: RefCell::new(Vec::new()),
        load_error: RefCell::new(String::new()),
        loading: Cell::new(false),
        selected: RefCell::new(String::new()),
        program: RefCell::new(String::new()),
        query: RefCell::new(String::new()),
        keep_choice: Cell::new(false),
        want: RefCell::new(None),
        picked_count: Cell::new(0),
        keeper_count: Cell::new(0),
        selection: RefCell::new(Vec::new()),
        single: Cell::new(None),
        single_path: RefCell::new(String::new()),
        prefer_single: Cell::new(false),
        running: RefCell::new(None),
        last_apply: RefCell::new(None),
        import: RefCell::new(None),
        pick_timer: slint::Timer::default(),
        pick_files: RefCell::new(Rc::new(|| {
            dialogs::pick_files(&t("Choose preset files", None, None))
        })),
        pick_folder: RefCell::new(Rc::new(|| {
            dialogs::pick_folder_titled(&t("Choose a folder of presets", None, None))
        })),
        demo: RefCell::new(state.map(str::to_string)),
        #[cfg(test)]
        sent: RefCell::new(Vec::new()),
    });
    INSTALLED.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));
    PresetsCtl::wire(&ctl);
    ctl.render_lede(app);
    ctl
}

/// Attach the running engine's command pool. A window that is already up
/// (the `--sheet presets` demo) lists now; every later raise lists on open.
pub fn attach(ctl: &Rc<PresetsCtl>, engine: Arc<dyn EngineApi>) {
    *ctl.exec.borrow_mut() = Some(Exec::new(engine));
    let open = ctl
        .app
        .upgrade()
        .is_some_and(|app| app.global::<Shell>().get_sheet_presets());
    if open {
        ctl.load();
    }
}

/// Raise the window for the open album (or none), with whatever Review has
/// selected as the extra scope. The Shoot menu and Settings call this.
pub fn open(app: &App) {
    if let Some(ctl) = installed() {
        ctl.prefer_single.set(false);
        ctl.single.set(None);
        ctl.single_path.borrow_mut().clear();
    }
    app.global::<PresetsState>().set_include_edited(false);
    crate::open_sheet(app, "presets");
}

/// Raise the window for one photo. The inspector calls this.
pub fn open_for_photo(app: &App, image_id: i64, path: &str) {
    if let Some(ctl) = installed() {
        ctl.single.set(Some(image_id));
        *ctl.single_path.borrow_mut() = path.to_string();
        ctl.prefer_single.set(true);
        app.global::<PresetsState>().set_include_edited(false);
    }
    crate::open_sheet(app, "presets");
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_string()
}

fn listed_presets(value: &Value) -> Vec<Preset> {
    value["presets"]
        .as_array()
        .map(|all| {
            all.iter()
                .map(|row| Preset {
                    id: text(row, "id"),
                    name: text(row, "name"),
                    group: text(row, "group"),
                    origin: text(row, "origin"),
                    detail: text(row, "detail"),
                    programs: row["programs"]
                        .as_array()
                        .map(|all| {
                            all.iter()
                                .filter_map(|id| id.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default(),
                    removable: row["removable"].as_bool().unwrap_or(false),
                    remembered: row["remembered"].as_bool().unwrap_or(false),
                    available: row["available"].as_bool().unwrap_or(true),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn listed_programs(value: &Value) -> Vec<Program> {
    value["programs"]
        .as_array()
        .map(|all| {
            all.iter()
                .map(|row| Program {
                    id: text(row, "id"),
                    name: text(row, "name"),
                    ready: row["ready"].as_bool().unwrap_or(false),
                    note: text(row, "note"),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The last part of a path, whichever way its folders are split.
fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or(path)
        .to_string()
}

/// Where a preset comes from, in a photographer's words.
fn origin_label(origin: &str, programs: &[Program]) -> String {
    match origin {
        "library" => t("Imported", None, None),
        LIGHTROOM => "Lightroom".to_string(),
        GREYCARD => "Greycard".to_string(),
        "darktable" => "darktable".to_string(),
        other => programs
            .iter()
            .find(|program| program.id == other)
            .map(|program| program.name.clone())
            .unwrap_or_else(|| other.to_string()),
    }
}

/// Whether the words of a search are all in a preset's name or group.
fn matches(preset: &Preset, words: &[String]) -> bool {
    let name = preset.name.to_lowercase();
    let group = preset.group.to_lowercase();
    words
        .iter()
        .all(|word| name.contains(word.as_str()) || group.contains(word.as_str()))
}

fn search_words(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .map(|word| word.to_lowercase())
        .collect()
}

/// A short, quoted list of names for a sentence: three, then "and N more".
fn name_list(names: &[String]) -> String {
    let shown: Vec<String> = names
        .iter()
        .take(3)
        .map(|name| format!("“{name}”"))
        .collect();
    let mut line = shown.join(", ");
    if names.len() > 3 {
        line.push_str(&t(
            " and {count} more",
            Some(&[("count", fmt_number((names.len() - 3) as f64))]),
            None,
        ));
    }
    line
}

impl PresetsCtl {
    fn wire(ctl: &Rc<PresetsCtl>) {
        let Some(app) = ctl.app.upgrade() else {
            return;
        };
        let state = app.global::<PresetsState>();
        macro_rules! on {
            ($register:ident, |$ctl:ident $(, $arg:ident)*| $body:expr) => {{
                let $ctl = ctl.clone();
                state.$register(move |$($arg),*| $body);
            }};
        }
        on!(on_opened, |ctl| ctl.load());
        on!(on_dismissed, |ctl| ctl.dismiss());
        on!(on_search_edited, |ctl, words| ctl.search(&words));
        on!(on_preset_picked, |ctl, id| ctl.preset_picked(&id));
        on!(on_step_preset, |ctl, by| ctl.step(by));
        on!(on_program_picked, |ctl, id| ctl.program_picked(&id));
        on!(on_scope_picked, |ctl, scope| ctl.scope_picked(&scope));
        on!(on_include_edited_toggled, |ctl, value| {
            if let Some(app) = ctl.app.upgrade() {
                app.global::<PresetsState>().set_include_edited(value);
            }
        });
        on!(on_import_files, |ctl| PresetsCtl::pick(&ctl, false));
        on!(on_import_folder, |ctl| PresetsCtl::pick(&ctl, true));
        on!(on_replace_conflicts, |ctl| ctl.replace_conflicts());
        on!(on_keep_mine, |ctl| ctl.keep_mine());
        on!(on_hide_import, |ctl| ctl.hide_import());
        on!(on_remove_asked, |ctl| ctl.remove_asked());
        on!(on_keep_asked, |ctl| ctl.keep_asked());
        on!(on_add_to_lightroom, |ctl| ctl.add_to("lightroom", false));
        on!(on_add_to_greycard, |ctl| ctl.add_to("greycard", false));
        on!(on_save_darktable_copy, |ctl| ctl.add_to("darktable", false));
        on!(on_refresh, |ctl| ctl.load());
        on!(on_apply_preset, |ctl| ctl.apply());
        on!(on_open_in_greycard, |ctl| ctl.open_in_greycard());
        on!(on_raise, |ctl| {
            if let Some(app) = ctl.app.upgrade() {
                open(&app);
            }
        });
        {
            let weak = ctl.app.clone();
            state.on_stepped(move |dir| {
                if let Some(app) = weak.upgrade() {
                    crate::dispatch_tab(&app, dir);
                }
            });
        }
    }

    /// Send one command to the engine; `false` when there is no engine yet.
    fn send(
        &self,
        app: &App,
        action: &str,
        args: Value,
        done: impl FnOnce(&App, anyhow::Result<Value>) + Send + 'static,
    ) -> bool {
        #[cfg(test)]
        self.sent
            .borrow_mut()
            .push((action.to_string(), args.clone()));
        let exec = self.exec.borrow();
        match exec.as_ref() {
            Some(exec) => {
                exec.call(app, action, args, done);
                true
            }
            None => false,
        }
    }

    /// The album the shell has open, or the one Review shows while the shell
    /// names none; -1 on any other page: Settings and the library have none.
    fn job_now(app: &App) -> i64 {
        let page = app.global::<crate::AppState>().get_page();
        // On the library and in Settings no album is the one being worked on,
        // whichever the shell opened last.
        if matches!(page.as_str(), "library" | "settings") {
            return -1;
        }
        let job = app.global::<Shell>().get_job();
        if job >= 0 {
            return i64::from(job);
        }
        if matches!(page.as_str(), "review" | "loupe") {
            super::review::shown_album().unwrap_or(-1)
        } else {
            -1
        }
    }

    fn album_name(app: &App, job: i64) -> String {
        review_sheets::album_label(app, job)
            .or_else(|| {
                crate::job_board::rows()
                    .into_iter()
                    .find(|row| row.id == job)
                    .map(|row| row.label)
                    .filter(|label| !label.is_empty())
            })
            .unwrap_or_default()
    }

    fn render_lede(&self, app: &App) {
        let album = self.album.borrow().clone();
        let line = if self.job.get() < 0 {
            t(
                "Look through your presets, add the ones you already have, or take out the ones you added. Open an album to apply a preset to its photos.",
                None,
                None,
            )
        } else if album.is_empty() {
            t(
                "Choose a preset and a photo program to apply it with. Nothing changes until you press Apply.",
                None,
                None,
            )
        } else {
            t(
                "Choose a preset and a photo program to apply it to “{album}”. Nothing changes until you press Apply.",
                Some(&[("album", album)]),
                None,
            )
        };
        app.global::<PresetsState>().set_lede(line.into());
    }

    /// Take the album and Review's selection for the raise that follows. The
    /// selection and the current photo are Review's only: any other page has
    /// none to give.
    fn capture(&self, app: &App) {
        let job = Self::job_now(app);
        self.job.set(job);
        *self.album.borrow_mut() = if job >= 0 {
            Self::album_name(app, job)
        } else {
            String::new()
        };
        let page = app.global::<crate::AppState>().get_page();
        let on_review = job >= 0 && matches!(page.as_str(), "review" | "loupe");
        let (selection, current) = if on_review {
            super::review::preset_selection()
        } else {
            (Vec::new(), None)
        };
        *self.selection.borrow_mut() = selection;
        if !self.prefer_single.get() || self.single.get().is_none() {
            self.single.set(current);
            *self.single_path.borrow_mut() = current
                .and_then(super::review::preset_path)
                .unwrap_or_default();
        }
        self.render_lede(app);
    }

    /// The window closed: a reply still in flight is dropped, and the next
    /// raise starts clean. An apply already running keeps its watcher, so it
    /// is still told once when it ends.
    fn dismiss(&self) {
        self.generation.set(self.generation.get() + 1);
        self.loading.set(false);
        *self.import.borrow_mut() = None;
        self.query.borrow_mut().clear();
        self.want.borrow_mut().take();
        self.keep_choice.set(false);
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = app.global::<PresetsState>();
        state.set_include_edited(false);
        state.set_query("".into());
        state.set_has_result(false);
        state.set_result_line("".into());
        state.set_result_bad(false);
        state.set_next_line("".into());
        state.set_can_open(false);
        if self.running.borrow().is_none() {
            self.busy.set(false);
            state.set_status_line("".into());
        }
        self.render(&app);
    }

    /// List every preset for this raise.
    fn load(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        self.capture(&app);
        let running = self.running.borrow().is_some();
        if !running {
            self.busy.set(false);
        }
        let job = self.job.get();
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        {
            let state = app.global::<PresetsState>();
            if running {
                // Raised again over a run that is still going: it is shown,
                // not blanked.
                state.set_status_line(self.running_words().into());
            } else {
                state.set_has_result(false);
                state.set_result_line("".into());
                state.set_result_bad(false);
                state.set_next_line("".into());
                state.set_can_open(false);
                state.set_status_line("".into());
            }
        }
        if self.exec.borrow().is_none() {
            self.render(&app);
            return;
        }
        self.loading.set(true);
        self.load_error.borrow_mut().clear();
        self.render(&app);
        let args = if job >= 0 {
            json!({ "jobId": job })
        } else {
            json!({})
        };
        self.send(&app, "presets_list", args, move |app, reply| {
            if let Some(ctl) = installed() {
                ctl.loaded(app, job, generation, reply);
            }
        });
    }

    /// The words of the run in flight, for the status line.
    fn running_words(&self) -> String {
        match self.last_apply.borrow().as_ref() {
            Some(call) if !call.preset_name.is_empty() => t(
                "Applying “{preset}”…",
                Some(&[("preset", call.preset_name.clone())]),
                None,
            ),
            _ => t("Applying…", None, None),
        }
    }

    /// One `presets_list` answer, for the album and the raise that asked for
    /// it. An answer for another album, or from before the window went down,
    /// is dropped: nothing is invented.
    fn loaded(&self, app: &App, job: i64, generation: u64, reply: anyhow::Result<Value>) {
        if generation != self.generation.get() {
            return;
        }
        if job != Self::job_now(app) {
            // The album changed under the request: ask again for this one.
            if app.global::<Shell>().get_sheet_presets() {
                self.load();
            }
            return;
        }
        self.loading.set(false);
        let keep = self.keep_choice.replace(false) || self.running.borrow().is_some();
        match reply {
            Ok(value) => {
                *self.presets.borrow_mut() = listed_presets(&value);
                *self.programs.borrow_mut() = listed_programs(&value);
                *self.remembered.borrow_mut() = value["remembered"]
                    .as_object()
                    .map(|_| Remembered {
                        id: text(&value["remembered"], "id"),
                        program: text(&value["remembered"], "program"),
                    })
                    .filter(|remembered| !remembered.id.is_empty());
                *self.problems.borrow_mut() = value["problems"]
                    .as_array()
                    .map(|all| {
                        all.iter()
                            .filter_map(|line| line.as_str())
                            .map(engine_text_str)
                            .collect()
                    })
                    .unwrap_or_default();
                self.picked_count
                    .set(value["pickedCount"].as_i64().unwrap_or(0));
                self.keeper_count
                    .set(value["keeperCount"].as_i64().unwrap_or(0));
                self.load_error.borrow_mut().clear();
                self.choose_after_load(keep);
            }
            Err(error) => {
                self.presets.borrow_mut().clear();
                self.programs.borrow_mut().clear();
                self.problems.borrow_mut().clear();
                *self.selected.borrow_mut() = String::new();
                *self.program.borrow_mut() = String::new();
                *self.load_error.borrow_mut() = engine_text_str(&error.to_string());
            }
        }
        self.render(app);
        self.reveal(app);
        let demo = self.demo.borrow_mut().take();
        if let Some(demo) = demo {
            self.demo_state(app, &demo);
        }
    }

    /// The preset and program a fresh list starts on: what an import asked to
    /// see, else (on a re-list) what was chosen, else the album's remembered
    /// preset. No preset is chosen for the photographer otherwise: with
    /// hundreds of them, the first would be a guess.
    fn choose_after_load(&self, keep: bool) {
        let presets = self.presets.borrow().clone();
        let wanted = self.want.borrow_mut().take();
        let by_want = wanted.and_then(|(id, name)| {
            presets
                .iter()
                .find(|preset| preset.available && preset.id == id)
                .or_else(|| {
                    presets
                        .iter()
                        .find(|preset| preset.available && preset.name == name)
                })
                .map(|preset| preset.id.clone())
        });
        let current = self.selected.borrow().clone();
        let kept = keep.then_some(current).filter(|id| {
            presets
                .iter()
                .any(|preset| preset.available && &preset.id == id)
        });
        let remembered = self
            .remembered
            .borrow()
            .as_ref()
            .map(|remembered| remembered.id.clone())
            .filter(|id| {
                presets
                    .iter()
                    .any(|preset| preset.available && &preset.id == id)
            });
        let chosen = by_want.or(kept).or(remembered).unwrap_or_default();
        if !keep {
            self.program.borrow_mut().clear();
        }
        *self.selected.borrow_mut() = chosen.clone();
        // A search that hides what was asked for would hide the answer.
        if !chosen.is_empty() && !self.lines().iter().any(|line| self.line_is(line, &chosen)) {
            self.query.borrow_mut().clear();
            if let Some(app) = self.app.upgrade() {
                app.global::<PresetsState>().set_query("".into());
            }
        }
        self.fix_program();
    }

    fn line_is(&self, line: &Line, id: &str) -> bool {
        match line {
            Line::Preset(at) => self.presets.borrow().get(*at).is_some_and(|p| p.id == id),
            Line::Header(_) => false,
        }
    }

    fn preset_of(&self, id: &str) -> Option<Preset> {
        self.presets.borrow().iter().find(|p| p.id == id).cloned()
    }

    /// Whether a program can lay a preset over photos now.
    fn usable(program: &Program, preset: &Preset) -> bool {
        program.ready && preset.programs.iter().any(|id| id == &program.id)
    }

    /// Keep the program if it can still be used for the chosen preset; else
    /// the album's remembered one for that preset, else the first that can.
    fn fix_program(&self) {
        let Some(preset) = self.preset_of(&self.selected.borrow()) else {
            self.program.borrow_mut().clear();
            return;
        };
        let programs = self.programs.borrow().clone();
        let can = |id: &str| {
            programs
                .iter()
                .any(|program| program.id == id && Self::usable(program, &preset))
        };
        let current = self.program.borrow().clone();
        if !current.is_empty() && can(&current) {
            return;
        }
        let remembered = self
            .remembered
            .borrow()
            .as_ref()
            .filter(|remembered| remembered.id == preset.id)
            .map(|remembered| remembered.program.clone())
            .filter(|id| can(id));
        let first = programs
            .iter()
            .find(|program| Self::usable(program, &preset))
            .map(|program| program.id.clone());
        *self.program.borrow_mut() = remembered.or(first).unwrap_or_default();
    }

    /// The list as shown: the presets that match the search, grouped. A group
    /// header only when some preset has a group; the ungrouped come last.
    fn lines(&self) -> Vec<Line> {
        let words = search_words(&self.query.borrow());
        let presets = self.presets.borrow();
        let shown: Vec<usize> = (0..presets.len())
            .filter(|at| matches(&presets[*at], &words))
            .collect();
        let grouped = presets.iter().any(|preset| !preset.group.is_empty());
        if !grouped {
            return shown.into_iter().map(Line::Preset).collect();
        }
        let mut order: Vec<usize> = shown;
        order.sort_by_key(|at| {
            (
                presets[*at].group.is_empty(),
                presets[*at].group.to_lowercase(),
            )
        });
        let mut lines = Vec::new();
        let mut last: Option<&str> = None;
        for at in order {
            let group = presets[at].group.as_str();
            if last != Some(group) {
                lines.push(Line::Header(if group.is_empty() {
                    t("Other", None, None)
                } else {
                    group.to_string()
                }));
                last = Some(group);
            }
            lines.push(Line::Preset(at));
        }
        lines
    }

    /// Everything the window draws, from what this controller holds.
    fn render(&self, app: &App) {
        let state = app.global::<PresetsState>();
        let lines = self.lines();
        let selected = self.selected.borrow().clone();
        let programs = self.programs.borrow().clone();
        let presets = self.presets.borrow().clone();
        let rows: Vec<PresetView> = lines
            .iter()
            .map(|line| match line {
                Line::Header(title) => PresetView {
                    header: true,
                    title: title.clone().into(),
                    ..Default::default()
                },
                Line::Preset(at) => {
                    let preset = &presets[*at];
                    PresetView {
                        header: false,
                        id: preset.id.clone().into(),
                        title: preset.name.clone().into(),
                        sub: if preset.available {
                            preset.detail.clone()
                        } else {
                            t("Not available any more", None, None)
                        }
                        .into(),
                        origin: origin_label(&preset.origin, &programs).into(),
                        remembered: preset.remembered,
                        available: preset.available,
                        selected: preset.id == selected,
                    }
                }
            })
            .collect();
        let shown = lines
            .iter()
            .filter(|line| matches!(line, Line::Preset(_)))
            .count();
        state.set_rows(review_sheets::model(rows));
        state.set_loading(self.loading.get());
        state.set_load_error(self.load_error.borrow().clone().into());
        state.set_query(self.query.borrow().clone().into());
        state.set_count_line(self.count_line(shown, presets.len()).into());
        state.set_empty_line(
            if !self.loading.get() && self.load_error.borrow().is_empty() && presets.is_empty() {
                t(
                    "No presets yet. Use “Import files…” or “Import a folder…” to add the ones you have.",
                    None,
                    None,
                )
            } else {
                String::new()
            }
            .into(),
        );
        let problems = self.problems.borrow().clone();
        state.set_problems_head(
            if problems.is_empty() {
                String::new()
            } else {
                tn(
                    "One preset file or folder could not be read. The others are listed.",
                    "Some preset files or folders could not be read. The others are listed.",
                    problems.len() as f64,
                    None,
                    None,
                )
            }
            .into(),
        );
        state.set_problems(review_sheets::model(
            problems.into_iter().map(Into::into).collect(),
        ));
        self.render_chosen(&state, &presets, &programs);
        self.render_programs(&state, &presets, &programs);
        self.render_scopes(&state);
        self.render_import(&state);
        self.render_footer(&state);
    }

    fn count_line(&self, shown: usize, all: usize) -> String {
        let query = self.query.borrow().trim().to_string();
        if all == 0 {
            String::new()
        } else if query.is_empty() {
            tn(
                "{count} preset",
                "{count} presets",
                all as f64,
                Some(&[("count", fmt_number(all as f64))]),
                None,
            )
        } else if shown == 0 {
            t(
                "No preset matches “{query}”.",
                Some(&[("query", query)]),
                None,
            )
        } else {
            tn(
                "{shown} of {count} preset",
                "{shown} of {count} presets",
                all as f64,
                Some(&[
                    ("shown", fmt_number(shown as f64)),
                    ("count", fmt_number(all as f64)),
                ]),
                None,
            )
        }
    }

    fn render_chosen(&self, state: &PresetsState, presets: &[Preset], programs: &[Program]) {
        let chosen = presets.iter().find(|p| p.id == *self.selected.borrow());
        state.set_chosen_line(
            match chosen {
                Some(preset) => t(
                    "Chosen: “{name}” from {origin}",
                    Some(&[
                        ("name", preset.name.clone()),
                        ("origin", origin_label(&preset.origin, programs)),
                    ]),
                    None,
                ),
                None if presets.is_empty() => String::new(),
                None => t("No preset chosen yet.", None, None),
            }
            .into(),
        );
        state.set_can_remove(chosen.is_some_and(|preset| preset.removable) && !self.busy.get());
        let idle = !self.busy.get();
        let can_keep =
            idle && chosen.is_some_and(|preset| preset.origin != "library" && preset.available);
        let has_lr = chosen.is_some_and(|preset| {
            preset.available
                && preset.programs.iter().any(|p| p == LIGHTROOM)
                && programs.iter().any(|p| p.id == LIGHTROOM && p.ready)
        });
        let has_gc = chosen.is_some_and(|preset| {
            preset.available
                && preset.programs.iter().any(|p| p == GREYCARD)
                && programs.iter().any(|p| p.id == GREYCARD && p.ready)
        });
        let has_dt = chosen.is_some_and(|preset| {
            preset.available && preset.programs.iter().any(|p| p == "darktable")
        });
        state.set_can_keep(can_keep);
        state.set_can_add_lightroom(idle && has_lr);
        state.set_can_add_greycard(idle && has_gc);
        state.set_can_save_darktable(idle && has_dt);
    }

    fn render_programs(&self, state: &PresetsState, presets: &[Preset], programs: &[Program]) {
        let chosen = presets.iter().find(|p| p.id == *self.selected.borrow());
        let current = self.program.borrow().clone();
        state.set_programs(review_sheets::model(
            programs
                .iter()
                .map(|program| {
                    let usable = chosen.is_some_and(|preset| Self::usable(program, preset));
                    let note = if !program.ready {
                        if program.note.is_empty() {
                            t(
                                "{program} is not ready to apply presets.",
                                Some(&[("program", program.name.clone())]),
                                None,
                            )
                        } else {
                            engine_text_str(&program.note)
                        }
                    } else if chosen.is_some() && !usable {
                        t(
                            "{program} cannot use this preset.",
                            Some(&[("program", program.name.clone())]),
                            None,
                        )
                    } else {
                        String::new()
                    };
                    ProgramChoice {
                        id: program.id.clone().into(),
                        name: program.name.clone().into(),
                        note: note.into(),
                        usable,
                        chosen: usable && program.id == current,
                    }
                })
                .collect(),
        ));
    }

    /// The scope choices from what this raise captured, with their counts,
    /// and the scope the window starts on: this photo when raised for one,
    /// else the current valid choice, else the suggested keepers.
    fn render_scopes(&self, state: &PresetsState) {
        let album = self.job.get() >= 0;
        state.set_album_open(album);
        state.set_album_line(
            t(
                "Open an album to apply a preset to its photos. Searching, importing and removing presets work without one.",
                None,
                None,
            )
            .into(),
        );
        let count = |n: i64| fmt_number(n as f64);
        let mut options: Vec<String> = vec!["keepers".into(), "picked".into()];
        let mut labels: Vec<String> = vec![
            t(
                "Suggested keepers ({count})",
                Some(&[("count", count(self.keeper_count.get()))]),
                None,
            ),
            t(
                "Hand picks ({count})",
                Some(&[("count", count(self.picked_count.get()))]),
                None,
            ),
        ];
        if self.prefer_single.get() && self.single.get().is_some() {
            options.push("single".into());
            labels.push(t("This photo", None, None));
        } else if !self.selection.borrow().is_empty() {
            options.push("selected".into());
            labels.push(t(
                "Current selection ({count})",
                Some(&[("count", count(self.selection.borrow().len() as i64))]),
                None,
            ));
        } else if self.single.get().is_some() {
            options.push("single".into());
            labels.push(t("This photo", None, None));
        }
        let current = state.get_scope().to_string();
        let next = if self.prefer_single.get() && options.iter().any(|o| o == "single") {
            "single".to_string()
        } else if options.contains(&current) {
            current
        } else {
            "keepers".to_string()
        };
        state.set_scope_options(review_sheets::model(
            options.into_iter().map(Into::into).collect(),
        ));
        state.set_scope_labels(review_sheets::model(
            labels.into_iter().map(Into::into).collect(),
        ));
        state.set_scope(next.into());
    }

    fn render_import(&self, state: &PresetsState) {
        let import = self.import.borrow();
        state.set_has_import(import.is_some());
        let Some(import) = import.as_ref() else {
            state.set_import_summary("".into());
            state.set_conflict_line("".into());
            state.set_conflicts_open(false);
            state.set_decision_line("".into());
            state.set_import_lines(slint::ModelRc::default());
            return;
        };
        state.set_import_summary(import.summary.clone().into());
        let open = !import.conflicts.is_empty() && import.decision.is_empty();
        state.set_conflicts_open(open);
        state.set_conflict_line(
            if open {
                let names: Vec<String> = import.conflicts.iter().map(|c| c.0.clone()).collect();
                tn(
                    "{names} has the same name as one of yours. Replace yours with the new one, or keep yours?",
                    "{names} have the same names as ones of yours. Replace yours with the new ones, or keep yours?",
                    names.len() as f64,
                    Some(&[("names", name_list(&names))]),
                    None,
                )
            } else {
                String::new()
            }
            .into(),
        );
        state.set_decision_line(import.decision.clone().into());
        state.set_import_lines(review_sheets::model(
            import
                .refused
                .iter()
                .map(|(path, reason)| ImportLine {
                    title: file_name(path).into(),
                    reason: reason.clone().into(),
                })
                .collect(),
        ));
    }

    /// The footer's words, whether Apply can be pressed, and if not, why.
    fn render_footer(&self, state: &PresetsState) {
        let busy = self.busy.get();
        state.set_busy(busy);
        state.set_cancel_label(
            if state.get_has_result() {
                t("Done", None, None)
            } else {
                t("Close", None, None)
            }
            .into(),
        );
        state.set_apply_label(
            if busy {
                t("Applying…", None, None)
            } else {
                t("Apply", None, None)
            }
            .into(),
        );
        let scope = state.get_scope().to_string();
        let scope_has = match scope.as_str() {
            "keepers" => self.keeper_count.get() > 0,
            "picked" => self.picked_count.get() > 0,
            "selected" => !self.selection.borrow().is_empty(),
            "single" => self.single.get().is_some(),
            _ => false,
        };
        let chosen = self
            .preset_of(&self.selected.borrow())
            .filter(|p| p.available);
        let program_ok = chosen.as_ref().is_some_and(|preset| {
            self.programs
                .borrow()
                .iter()
                .any(|p| p.id == *self.program.borrow() && Self::usable(p, preset))
        });
        let why = if busy || self.loading.get() {
            String::new()
        } else if self.job.get() < 0 {
            t("Open an album to apply a preset.", None, None)
        } else if chosen.is_none() {
            t("Choose a preset first.", None, None)
        } else if !program_ok {
            t(
                "None of your photo programs can apply this preset yet.",
                None,
                None,
            )
        } else if !scope_has {
            match scope.as_str() {
                "keepers" => t("This album has no suggested keepers yet.", None, None),
                "picked" => t("No photos are picked in this album yet.", None, None),
                "selected" => t("No photos are selected.", None, None),
                _ => t("Select a photo first.", None, None),
            }
        } else {
            String::new()
        };
        state.set_can_apply(!busy && !self.loading.get() && why.is_empty() && chosen.is_some());
        state.set_why_not(why.into());
    }

    /// Bring the chosen line into view.
    fn reveal(&self, app: &App) {
        let selected = self.selected.borrow().clone();
        if selected.is_empty() {
            return;
        }
        if let Some(at) = self
            .lines()
            .iter()
            .position(|line| self.line_is(line, &selected))
        {
            let state = app.global::<PresetsState>();
            // Far from the top, the list is put there at once; the tick
            // then lets the list bring just the line into view.
            let top = (at.saturating_sub(1) as f32) * 44.0;
            if state.get_list_y() > -top + 300.0 || state.get_list_y() < -top - 300.0 {
                state.set_list_y(-top);
            }
            state.set_reveal_at(at as i32);
            state.set_reveal_tick(state.get_reveal_tick() + 1);
        }
    }

    fn search(&self, words: &str) {
        *self.query.borrow_mut() = words.to_string();
        if let Some(app) = self.app.upgrade() {
            app.global::<PresetsState>().set_list_y(0.0);
            self.render(&app);
        }
    }

    fn preset_picked(&self, id: &str) {
        if self.busy.get() {
            return;
        }
        if !self.preset_of(id).is_some_and(|preset| preset.available) {
            return;
        }
        *self.selected.borrow_mut() = id.to_string();
        self.fix_program();
        if let Some(app) = self.app.upgrade() {
            self.render(&app);
        }
    }

    /// The arrow keys: move the choice over the presets shown, skipping the
    /// group names and the ones that cannot be chosen.
    fn step(&self, by: i32) {
        if self.busy.get() {
            return;
        }
        let presets = self.presets.borrow().clone();
        let choices: Vec<String> = self
            .lines()
            .iter()
            .filter_map(|line| match line {
                Line::Preset(at) if presets[*at].available => Some(presets[*at].id.clone()),
                _ => None,
            })
            .collect();
        if choices.is_empty() {
            return;
        }
        let here = choices.iter().position(|id| *id == *self.selected.borrow());
        let last = choices.len() as i64 - 1;
        let to = match here {
            Some(at) => (at as i64 + i64::from(by)).clamp(0, last),
            None if by < 0 => last,
            None => 0,
        };
        *self.selected.borrow_mut() = choices[to as usize].clone();
        self.fix_program();
        if let Some(app) = self.app.upgrade() {
            self.render(&app);
            self.reveal(&app);
        }
    }

    fn program_picked(&self, id: &str) {
        if self.busy.get() {
            return;
        }
        let Some(preset) = self.preset_of(&self.selected.borrow()) else {
            return;
        };
        let ok = self
            .programs
            .borrow()
            .iter()
            .any(|program| program.id == id && Self::usable(program, &preset));
        if ok {
            *self.program.borrow_mut() = id.to_string();
            if let Some(app) = self.app.upgrade() {
                self.render(&app);
            }
        }
    }

    fn scope_picked(&self, scope: &str) {
        if self.busy.get() {
            return;
        }
        if let Some(app) = self.app.upgrade() {
            let state = app.global::<PresetsState>();
            if state
                .get_scope_options()
                .iter()
                .any(|option| option.as_str() == scope)
            {
                state.set_scope(scope.into());
                self.render_footer(&state);
            }
        }
    }

    // ── Importing ─────────────────────────────────────────────────────

    /// `Import files…` or `Import a folder…`: the window's own picker, one
    /// turn after the press so the buttons are painted busy first.
    fn pick(ctl: &Rc<PresetsCtl>, folder: bool) {
        let Some(app) = ctl.app.upgrade() else {
            return;
        };
        let state = app.global::<PresetsState>();
        if state.get_importing() {
            return;
        }
        state.set_importing(true);
        let weak = Rc::downgrade(ctl);
        ctl.pick_timer
            .start(slint::TimerMode::SingleShot, Duration::ZERO, move || {
                if let Some(ctl) = weak.upgrade() {
                    ctl.picked(folder);
                }
            });
    }

    fn picked(&self, folder: bool) {
        let paths: Vec<String> = if folder {
            let picker = self.pick_folder.borrow().clone();
            picker().into_iter().collect()
        } else {
            let picker = self.pick_files.borrow().clone();
            picker()
        }
        .into_iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
        if paths.is_empty() {
            if let Some(app) = self.app.upgrade() {
                app.global::<PresetsState>().set_importing(false);
            }
            return;
        }
        self.run_import(paths, false, None);
    }

    /// Send paths to `presets_import`. `replace` is true only for the paths of
    /// conflicts the photographer chose to replace; `first` carries the earlier
    /// counts that those paths came from.
    fn run_import(&self, paths: Vec<String>, replace: bool, first: Option<ImportView>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        app.global::<PresetsState>().set_importing(true);
        let again = first.clone();
        let sent = self.send(
            &app,
            "presets_import",
            json!({ "paths": paths, "replace": replace }),
            move |app, reply| {
                if let Some(ctl) = installed() {
                    ctl.imported(app, first, replace, reply);
                }
            },
        );
        if !sent {
            self.imported(
                &app,
                again,
                replace,
                Err(anyhow::anyhow!("the engine is not there")),
            );
        }
    }

    /// One `presets_import` answer: the exact counts, what each refusal
    /// said, and what is left to decide. What came in is listed and chosen.
    fn imported(
        &self,
        app: &App,
        first: Option<ImportView>,
        replaced: bool,
        reply: anyhow::Result<Value>,
    ) {
        let state = app.global::<PresetsState>();
        state.set_importing(false);
        let value = match reply {
            Ok(value) => value,
            Err(error) => {
                *self.import.borrow_mut() = Some(ImportView {
                    summary: engine_text_str(&error.to_string()),
                    ..Default::default()
                });
                self.render(app);
                return;
            }
        };
        let rows = |key: &str| value[key].as_array().cloned().unwrap_or_default();
        let imported = rows("imported");
        let unchanged = rows("unchanged");
        let conflicts: Vec<(String, String)> = rows("conflicts")
            .iter()
            .map(|row| (text(row, "name"), text(row, "path")))
            .collect();
        let refused: Vec<(String, String)> = rows("refused")
            .iter()
            .map(|row| (text(row, "path"), engine_text_str(&text(row, "reason"))))
            .collect();
        let mut view = match (&first, replaced) {
            (Some(first), true) => {
                // The counts of the first import stay; this answer is what
                // pressing Replace did.
                let mut view = first.clone();
                view.conflicts = conflicts.clone();
                view.decision = t(
                    "Replaced {count} of your presets with the new ones.",
                    Some(&[("count", fmt_number(imported.len() as f64))]),
                    None,
                );
                view.refused.extend(refused.clone());
                view
            }
            _ => ImportView {
                summary: Self::summary(
                    imported.len(),
                    unchanged.len(),
                    conflicts.len(),
                    refused.len(),
                ),
                conflicts: conflicts.clone(),
                decision: String::new(),
                refused: refused.clone(),
            },
        };
        if replaced && !view.conflicts.is_empty() {
            view.decision.clear();
        }
        *self.import.borrow_mut() = Some(view);
        let first_in = imported
            .first()
            .map(|row| (text(row, "id"), text(row, "name")));
        if let Some(first_in) = first_in {
            *self.want.borrow_mut() = Some(first_in);
        }
        self.keep_choice.set(true);
        if app.global::<Shell>().get_sheet_presets() {
            self.load();
        } else {
            self.render(app);
        }
    }

    /// The four exact counts of an import, as one sentence.
    fn summary(imported: usize, unchanged: usize, conflicts: usize, refused: usize) -> String {
        let count = |n: usize| [("count", fmt_number(n as f64))];
        let mut parts: Vec<String> = Vec::new();
        if imported > 0 {
            parts.push(tn(
                "{count} preset imported",
                "{count} presets imported",
                imported as f64,
                Some(&count(imported)[..]),
                None,
            ));
        }
        if unchanged > 0 {
            parts.push(tn(
                "{count} already in Conrod",
                "{count} already in Conrod",
                unchanged as f64,
                Some(&count(unchanged)[..]),
                None,
            ));
        }
        if conflicts > 0 {
            parts.push(tn(
                "{count} with a name you already use",
                "{count} with names you already use",
                conflicts as f64,
                Some(&count(conflicts)[..]),
                None,
            ));
        }
        if refused > 0 {
            parts.push(tn(
                "{count} not imported",
                "{count} not imported",
                refused as f64,
                Some(&count(refused)[..]),
                None,
            ));
        }
        if parts.is_empty() {
            t("No presets were found to import.", None, None)
        } else {
            format!("{}.", parts.join(", "))
        }
    }

    /// `Replace`: send only the conflicting files, with `replace` on.
    fn replace_conflicts(&self) {
        let Some(import) = self.import.borrow().clone() else {
            return;
        };
        if import.conflicts.is_empty() {
            return;
        }
        let mut paths: Vec<String> = import.conflicts.iter().map(|c| c.1.clone()).collect();
        paths.dedup();
        self.run_import(paths, true, Some(import));
    }

    /// `Keep mine`: nothing is written; the choice is written down.
    fn keep_mine(&self) {
        let mut import = self.import.borrow_mut();
        if let Some(import) = import.as_mut() {
            import.decision = tn(
                "Kept your preset. The new one was not imported.",
                "Kept your {count} presets. The new ones were not imported.",
                import.conflicts.len() as f64,
                Some(&[("count", fmt_number(import.conflicts.len() as f64))]),
                None,
            );
        }
        drop(import);
        if let Some(app) = self.app.upgrade() {
            self.render(&app);
        }
    }

    fn hide_import(&self) {
        *self.import.borrow_mut() = None;
        if let Some(app) = self.app.upgrade() {
            self.render(&app);
        }
    }

    // ── Removing ──────────────────────────────────────────────────────

    /// `Remove`: only for a preset Conrod itself holds, and only after the
    /// app's usual confirmation.
    fn remove_asked(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let Some(preset) = self
            .preset_of(&self.selected.borrow())
            .filter(|preset| preset.removable)
        else {
            return;
        };
        dialogs::confirm(
            &app,
            &t("Remove this preset?", None, None),
            &t(
                "“{name}” will be taken out of Conrod. The file you imported it from stays where it is.",
                Some(&[("name", preset.name.clone())]),
                None,
            ),
            &t("Remove", None, None),
            true,
            move |yes| {
                if yes {
                    if let Some(ctl) = installed() {
                        ctl.remove(&preset.id);
                    }
                }
            },
        );
    }

    fn remove(&self, id: &str) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if !self.preset_of(id).is_some_and(|preset| preset.removable) {
            return;
        }
        let id = id.to_string();
        let asked = id.clone();
        self.send(
            &app,
            "presets_remove",
            json!({ "id": asked }),
            move |app, reply| {
                if let Some(ctl) = installed() {
                    ctl.removed(app, &id, reply);
                }
            },
        );
    }

    fn removed(&self, app: &App, id: &str, reply: anyhow::Result<Value>) {
        match reply {
            Ok(_) => {
                if *self.selected.borrow() == id {
                    self.selected.borrow_mut().clear();
                }
                self.keep_choice.set(true);
                if app.global::<Shell>().get_sheet_presets() {
                    self.load();
                }
            }
            Err(error) => crate::toast(app, &engine_text_str(&error.to_string()), true),
        }
    }

    // ── Applying ──────────────────────────────────────────────────────

    /// The photos a scope holds, as ids (empty for the album scopes).
    fn scope_ids(&self, scope: &str) -> Option<Vec<i64>> {
        match scope {
            "keepers" | "picked" => Some(Vec::new()),
            "selected" => {
                let ids = self.selection.borrow().clone();
                (!ids.is_empty()).then_some(ids)
            }
            "single" => self.single.get().map(|id| vec![id]),
            _ => None,
        }
    }

    /// Lay the chosen preset over the chosen scope with the chosen program.
    /// The preset becomes the one this album remembers. One apply at a time.
    fn apply(&self) {
        if self.busy.get() {
            return;
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let job = Self::job_now(&app);
        if job < 0 {
            return;
        }
        let state = app.global::<PresetsState>();
        let Some(preset) = self
            .preset_of(&self.selected.borrow())
            .filter(|preset| preset.available)
        else {
            return;
        };
        let program = self.program.borrow().clone();
        let program_ok = self
            .programs
            .borrow()
            .iter()
            .any(|p| p.id == program && Self::usable(p, &preset));
        if !program_ok {
            return;
        }
        let scope = state.get_scope().to_string();
        let Some(image_ids) = self.scope_ids(&scope) else {
            return;
        };
        let include_edited = state.get_include_edited();
        let call = ApplyCall {
            job,
            preset_id: preset.id.clone(),
            preset_name: preset.name.clone(),
            program: program.clone(),
            scope: scope.clone(),
            image_ids: image_ids.clone(),
            include_edited,
        };
        *self.last_apply.borrow_mut() = Some(call.clone());
        self.busy.set(true);
        state.set_has_result(false);
        state.set_result_line("".into());
        state.set_result_bad(false);
        state.set_next_line("".into());
        state.set_can_open(false);
        state.set_status_line(self.running_words().into());
        state.set_last_command(
            format!(
                "apply:{scope}:{}:{program}:ids={}:edited={include_edited}:remember=true",
                preset.id,
                image_ids
                    .iter()
                    .map(i64::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            )
            .into(),
        );
        self.render(&app);
        let sent = self.send(
            &app,
            "preset_apply",
            json!({
                "jobId": job,
                "presetId": preset.id,
                "program": program,
                "scope": scope,
                "imageIds": image_ids,
                "includeEdited": include_edited,
                "remember": true,
            }),
            |app, reply| {
                if let Some(ctl) = installed() {
                    ctl.apply_landed(app, reply);
                }
            },
        );
        if !sent {
            self.apply_landed(&app, Err(anyhow::anyhow!("the engine is not there")));
        }
    }

    /// The apply command's own reply: an operation and a task id, never
    /// counts. The task's detail or error, watched by [`settle`], is the
    /// result.
    fn apply_landed(&self, app: &App, reply: anyhow::Result<Value>) {
        match reply {
            Ok(value) => match value["task"].as_i64() {
                Some(task) => {
                    *self.running.borrow_mut() = Some(Running { task });
                }
                None => {
                    self.busy.set(false);
                    self.finish(
                        app,
                        t(
                            "Conrod did not get an answer, so it does not know if anything changed. Look at the activity log.",
                            None,
                            None,
                        ),
                        Ended::Bad,
                    );
                }
            },
            Err(error) => {
                self.busy.set(false);
                self.finish(app, engine_text_str(&error.to_string()), Ended::Bad);
            }
        }
    }

    /// Show how an apply ended: in the window while it is up, as a note once
    /// it has gone down or the album has changed. What a program needs next
    /// is said only after a run that finished.
    fn finish(&self, app: &App, line: String, ended: Ended) {
        let call = self.last_apply.borrow().clone();
        let here = call
            .as_ref()
            .is_none_or(|call| call.job == Self::job_now(app));
        let program = call.as_ref().map(|call| call.program.as_str());
        let done = ended == Ended::Done;
        let next = if done && program == Some(LIGHTROOM) {
            t(
                "Now open Lightroom and choose “Apply a preset from Conrod” under Library, Plug-in Extras.",
                None,
                None,
            )
        } else {
            String::new()
        };
        let may_open = done && program == Some(GREYCARD) && programs::known().greycard.ui_found;
        let bad = ended == Ended::Bad;
        if here && app.global::<Shell>().get_sheet_presets() {
            let state = app.global::<PresetsState>();
            state.set_status_line("".into());
            state.set_result_line(line.into());
            state.set_result_bad(bad);
            state.set_has_result(true);
            state.set_next_line(next.into());
            state.set_can_open(may_open);
            self.render(app);
        } else if may_open && here {
            let album = self.job.get();
            crate::toast_offer(app, &line, &t("Open in Greycard", None, None), move |app| {
                programs::open_album(app, album);
            });
        } else {
            crate::toast(app, &line, bad);
            if !next.is_empty() {
                crate::toast(app, &next, false);
            }
        }
    }

    /// Open the album (or, for a single-photo ask, that photo) in Greycard.
    fn open_in_greycard(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let call = self.last_apply.borrow().clone().unwrap_or_default();
        let path = self.single_path.borrow().clone();
        if call.scope == "single" && !path.is_empty() {
            programs::open(&app, &path);
        } else {
            programs::open_album(&app, call.job);
        }
    }

    fn keep_asked(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let id = self.selected.borrow().clone();
        if id.is_empty() || self.busy.get() {
            return;
        }
        let sent = self.send(
            &app,
            "presets_keep",
            json!({ "id": id, "replace": false }),
            |app, reply| {
                let Some(ctl) = installed() else {
                    return;
                };
                let state = app.global::<PresetsState>();
                match reply {
                    Ok(val) if val["clash"] == true => {
                        let name = val["name"].as_str().unwrap_or("This preset").to_string();
                        let rid = val["id"].as_str().unwrap_or("").to_string();
                        crate::dialogs::confirm(
                            app,
                            &t("Replace preset in Conrod?", None, None),
                            &format!("Conrod already has a preset called “{name}”. Replace it?"),
                            &t("Replace", None, None),
                            false,
                            move |replace| {
                                if replace {
                                    if let Some(ctl) = installed() {
                                        if let Some(app) = ctl.app.upgrade() {
                                            ctl.send(
                                                &app,
                                                "presets_keep",
                                                json!({ "id": rid, "replace": true }),
                                                |app, reply| {
                                                    if let Some(ctl) = installed() {
                                                        if reply.is_ok() {
                                                            app.global::<PresetsState>()
                                                                .set_roundtrip_line(
                                                                t(
                                                                    "Saved in Conrod's library.",
                                                                    None,
                                                                    None,
                                                                )
                                                                .into(),
                                                            );
                                                            ctl.keep_choice.set(true);
                                                            ctl.load();
                                                        }
                                                    }
                                                },
                                            );
                                        }
                                    }
                                }
                            },
                        );
                    }
                    Ok(val) => {
                        let msg = if val["alreadyKept"] == true {
                            t("This preset is already in Conrod's library.", None, None)
                        } else {
                            t("Saved in Conrod's library.", None, None)
                        };
                        state.set_roundtrip_line(msg.into());
                        ctl.keep_choice.set(true);
                        ctl.load();
                    }
                    Err(error) => {
                        state.set_roundtrip_line(engine_text_str(&error.to_string()).into());
                    }
                }
            },
        );
        if !sent {
            app.global::<PresetsState>()
                .set_roundtrip_line(t("Engine is not ready yet.", None, None).into());
        }
    }

    fn add_to(&self, target: &'static str, replace: bool) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let id = self.selected.borrow().clone();
        if id.is_empty() || self.busy.get() {
            return;
        }
        let id_clone = id.clone();
        self.send(
            &app,
            "presets_add_to",
            json!({ "id": id, "target": target, "replace": replace }),
            move |app, reply| {
                let state = app.global::<PresetsState>();
                match reply {
                    Ok(val) if val["clash"] == true && !replace => {
                        let name = val["name"].as_str().unwrap_or("This preset").to_string();
                        let prog = match target {
                            "lightroom" => "Lightroom",
                            "greycard" => "Greycard",
                            _ => "darktable",
                        };
                        let prompt =
                            format!("{prog} already has a preset called “{name}”. Replace it?");
                        let rid = id_clone.clone();
                        crate::dialogs::confirm(
                            app,
                            &format!("Replace preset in {prog}?"),
                            &prompt,
                            &t("Replace", None, None),
                            false,
                            move |ok| {
                                if ok {
                                    if let Some(ctl) = installed() {
                                        let _ = rid;
                                        ctl.add_to(target, true);
                                    }
                                }
                            },
                        );
                    }
                    Ok(val) => {
                        let path = val["path"].as_str().unwrap_or("");
                        let instructions = val["instructions"].as_str().unwrap_or("");
                        let line = match (path.is_empty(), instructions.is_empty()) {
                            (false, false) => format!("{path}. {instructions}"),
                            (false, true) => path.to_string(),
                            (true, false) => instructions.to_string(),
                            (true, true) => t("Done.", None, None),
                        };
                        state.set_roundtrip_line(line.into());
                    }
                    Err(error) => {
                        state.set_roundtrip_line(engine_text_str(&error.to_string()).into());
                    }
                }
            },
        );
    }

    // ── Demo states (`--sheet presets --state ...`) ───────────────────

    fn demo_state(&self, app: &App, demo: &str) {
        match demo {
            "search" => self.search("warm"),
            "imported" => self.run_import(
                crate::bridge::mock::FIXTURE_PRESET_IMPORT
                    .iter()
                    .map(|path| path.to_string())
                    .collect(),
                false,
                None,
            ),
            "darktable" => self.preset_picked("dtstyle:mock-autumn-colours"),
            _ => {}
        }
        self.reveal(app);
    }
}

/// Watch a running apply to its end, as the shell tick calls it. The task's
/// own detail while it runs, its error or detail once it ends: those words,
/// and no claim of success they do not make.
pub fn settle(app: &App) {
    let Some(ctl) = installed().filter(|ctl| ctl.running.borrow().is_some()) else {
        return;
    };
    let Some(task_id) = ctl.running.borrow().as_ref().map(|running| running.task) else {
        return;
    };
    let tasks = crate::job_board::status_tasks(app);
    let task = tasks.iter().find(|task| task.id == task_id);
    let sheet_open = app.global::<Shell>().get_sheet_presets();
    match task {
        Some(task) if matches!(task.state.as_str(), "running" | "paused") => {
            if sheet_open && !task.detail.is_empty() {
                app.global::<PresetsState>()
                    .set_status_line(task.detail.clone().into());
            }
        }
        Some(task) if matches!(task.state.as_str(), "done" | "failed" | "cancelled") => {
            let done = task.state == "done";
            let words = task.error.clone().unwrap_or_else(|| task.detail.clone());
            let words = if !words.is_empty() {
                words
            } else if done {
                t("The run is finished.", None, None)
            } else if task.state == "cancelled" {
                t("This run was stopped.", None, None)
            } else {
                t("The run did not finish.", None, None)
            };
            ctl.running.borrow_mut().take();
            ctl.busy.set(false);
            ctl.finish(app, words, if done { Ended::Done } else { Ended::Bad });
        }
        // The engine keeps only its last few tasks. Newer ones listed and
        // ours gone: it has ended, and the activity log holds what it said.
        // None newer: it has not been listed yet, so wait.
        None if tasks.iter().any(|task| task.id > task_id) => {
            ctl.running.borrow_mut().take();
            ctl.busy.set(false);
            ctl.finish(
                app,
                t(
                    "This run has ended. Its result is in the activity log.",
                    None,
                    None,
                ),
                Ended::Neutral,
            );
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use conrod_view::programs::Programs as FoundPrograms;

    fn mock() -> Arc<dyn EngineApi> {
        crate::bridge::mock::Mock::new(None, "review")
    }

    fn greycard_found(ui: bool) -> FoundPrograms {
        let mut found = FoundPrograms::default();
        found.greycard.cli_found = true;
        found.greycard.cli_version = "greycard 0.13.1".into();
        found.greycard.ui_found = ui;
        found
    }

    /// The window installed over an open album, its engine attached, with no
    /// event loop: replies land only where a test hands them in.
    fn sheet() -> (App, Rc<PresetsCtl>, Arc<dyn EngineApi>) {
        let app = window();
        let engine = mock();
        crate::job_board::set_rows(vec![conrod_view::types::Job {
            id: 1,
            label: "Bathurst 12 Hour".into(),
            ..Default::default()
        }]);
        app.global::<Shell>().set_job(1);
        dialogs::install(&app);
        let ctl = install(&app, None);
        attach(&ctl, engine.clone());
        (app, ctl, engine)
    }

    fn listed(engine: &Arc<dyn EngineApi>, job: Option<i64>) -> Value {
        let args = job.map_or(json!({}), |job| json!({ "jobId": job }));
        engine.call("presets_list", args).expect("the mock lists")
    }

    /// An answer lands for the raise that asked for it.
    fn land(app: &App, ctl: &PresetsCtl, reply: Value) {
        ctl.loaded(
            app,
            PresetsCtl::job_now(app),
            ctl.generation.get(),
            Ok(reply),
        );
    }

    /// The window goes down, and the layout pass sees it go.
    fn put_down(app: &App, ctl: &PresetsCtl) {
        app.global::<Shell>().set_sheet_presets(false);
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(0.0, 0.0),
            });
        ctl.dismiss();
    }

    fn raise(app: &App, ctl: &PresetsCtl, engine: &Arc<dyn EngineApi>) {
        open(app);
        // A layout pass, so the raise's own list request has gone out: its
        // reply is handed in below instead of waiting on an event loop.
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(0.0, 0.0),
            });
        let job = PresetsCtl::job_now(app);
        land(app, ctl, listed(engine, (job >= 0).then_some(job)));
    }

    fn names(app: &App) -> Vec<String> {
        app.global::<PresetsState>()
            .get_rows()
            .iter()
            .filter(|row| !row.header)
            .map(|row| row.title.to_string())
            .collect()
    }

    fn set_tasks(app: &App, rows: Vec<(i32, &str, &str, &str)>) {
        app.global::<crate::Status>()
            .set_tasks(review_sheets::model(
                rows.into_iter()
                    .map(|(id, state, detail, error)| crate::Task {
                        id,
                        state: state.into(),
                        detail: detail.into(),
                        error: error.into(),
                        eta: -1.0,
                        ..Default::default()
                    })
                    .collect(),
            ));
    }

    fn pick(app: &App, id: &str) {
        app.global::<PresetsState>().invoke_preset_picked(id.into());
    }

    fn programs_of(app: &App) -> Vec<(String, bool, bool, String)> {
        app.global::<PresetsState>()
            .get_programs()
            .iter()
            .map(|p| (p.id.to_string(), p.usable, p.chosen, p.note.to_string()))
            .collect()
    }

    #[test]
    fn audit_a_task_not_in_the_status_list_yet_is_waited_for() {
        let (app, ctl, _) = sheet();
        app.global::<Shell>().set_sheet_presets(true);
        let state = app.global::<PresetsState>();
        app.global::<crate::Status>()
            .set_tasks(slint::ModelRc::default());
        *ctl.running.borrow_mut() = Some(Running { task: 42 });
        ctl.busy.set(true);
        settle(&app);
        assert!(ctl.busy.get(), "result: {}", state.get_result_line());
        // Older tasks only: ours is still to come.
        set_tasks(&app, vec![(7, "done", "", "")]);
        settle(&app);
        assert!(ctl.busy.get());
        assert!(!state.get_has_result());
    }

    #[test]
    fn audit_a_task_the_engine_let_go_of_ends_the_wait_with_no_claim() {
        let (app, ctl, _) = sheet();
        app.global::<Shell>().set_sheet_presets(true);
        set_tasks(&app, vec![(99, "done", "", "")]);
        *ctl.running.borrow_mut() = Some(Running { task: 42 });
        ctl.busy.set(true);
        for _ in 0..20 {
            settle(&app);
        }
        assert!(!ctl.busy.get(), "the sheet stays busy for ever");
        let state = app.global::<PresetsState>();
        assert_eq!(
            state.get_result_line(),
            "This run has ended. Its result is in the activity log."
        );
        assert!(!state.get_result_bad(), "no failure is claimed");
        assert!(!state.get_can_open(), "no success is claimed");
        assert_eq!(state.get_next_line(), "");
    }

    #[test]
    fn audit_the_edited_tick_does_not_carry_to_the_next_raise() {
        let (app, ctl, _) = sheet();
        let state = app.global::<PresetsState>();
        state.invoke_include_edited_toggled(true);
        ctl.dismiss();
        open(&app);
        assert!(!state.get_include_edited());
        // Nor does it survive a raise with no dismiss between.
        state.invoke_include_edited_toggled(true);
        open_for_photo(&app, 5, "/p/a.CR3");
        assert!(!state.get_include_edited());
    }

    #[test]
    fn the_whole_catalogue_is_listed_grouped_with_the_remembered_one_chosen() {
        let (app, ctl, engine) = sheet();
        raise(&app, &ctl, &engine);
        let state = app.global::<PresetsState>();
        let rows = state.get_rows();
        assert!(rows.row_count() > 100, "{}", rows.row_count());
        assert!(rows.row_data(0).unwrap().header, "groups have headers");
        let chosen: Vec<PresetView> = rows.iter().filter(|row| row.selected).collect();
        assert_eq!(chosen.len(), 1);
        assert_eq!(chosen[0].title, "Track Warm");
        assert_eq!(chosen[0].origin, "Lightroom");
        assert!(chosen[0].remembered);
        assert_eq!(
            state.get_chosen_line(),
            "Chosen: “Track Warm” from Lightroom"
        );
        // The remembered program is the one chosen.
        let programs = programs_of(&app);
        assert_eq!(programs[0].0, "lightroom");
        assert!(programs[0].2, "{programs:?}");
        assert!(state.get_can_apply());
        assert_eq!(state.get_why_not(), "");
        assert!(!state.get_include_edited());
        // The scope words carry the album's counts.
        let labels: Vec<String> = state
            .get_scope_labels()
            .iter()
            .map(|l| l.to_string())
            .collect();
        assert!(labels[0].starts_with("Suggested keepers ("), "{labels:?}");
        assert!(labels[1].starts_with("Hand picks ("), "{labels:?}");
        // Origins read as a photographer would say them.
        let origins: std::collections::BTreeSet<String> = rows
            .iter()
            .filter(|row| !row.header)
            .map(|row| row.origin.to_string())
            .collect();
        assert_eq!(
            origins.into_iter().collect::<Vec<_>>(),
            ["Greycard", "Imported", "Lightroom", "darktable"]
        );
    }

    #[test]
    fn nothing_is_chosen_for_you_when_nothing_is_remembered() {
        let (app, ctl, engine) = sheet();
        let mut value = listed(&engine, Some(1));
        value["remembered"] = Value::Null;
        for preset in value["presets"].as_array_mut().unwrap() {
            preset["remembered"] = json!(false);
        }
        open(&app);
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(0.0, 0.0),
            });
        land(&app, &ctl, value);
        let state = app.global::<PresetsState>();
        assert!(state.get_rows().iter().all(|row| !row.selected));
        assert!(!state.get_can_apply());
        assert_eq!(state.get_why_not(), "Choose a preset first.");
        assert_eq!(state.get_chosen_line(), "No preset chosen yet.");
    }

    #[test]
    fn a_program_that_cannot_use_the_preset_cannot_be_chosen_and_says_why() {
        let (app, ctl, engine) = sheet();
        raise(&app, &ctl, &engine);
        pick(&app, "gcp:mock-warm-negative");
        let programs = programs_of(&app);
        let (lightroom, greycard) = (&programs[0], &programs[1]);
        assert!(!lightroom.1 && !lightroom.2, "{programs:?}");
        assert_eq!(lightroom.3, "Lightroom Classic cannot use this preset.");
        assert!(greycard.1 && greycard.2, "the program that can is chosen");
        assert_eq!(greycard.3, "");
        // Pressing the one that cannot changes nothing.
        let state = app.global::<PresetsState>();
        state.invoke_program_picked("lightroom".into());
        assert_eq!(*ctl.program.borrow(), "greycard");
        // A preset both can use goes back to the first usable program.
        pick(&app, "xmp:mock-track-warm");
        assert_eq!(*ctl.program.borrow(), "greycard", "still usable: kept");
        state.invoke_program_picked("lightroom".into());
        assert_eq!(*ctl.program.borrow(), "lightroom");
    }

    #[test]
    fn a_program_that_is_not_ready_shows_its_note_and_cannot_be_used() {
        let (app, ctl, engine) = sheet();
        raise(&app, &ctl, &engine);
        pick(&app, "dtstyle:mock-autumn-colours");
        let state = app.global::<PresetsState>();
        let programs = programs_of(&app);
        let darktable = &programs[2];
        assert_eq!(darktable.0, "darktable");
        assert!(!darktable.1 && !darktable.2, "{programs:?}");
        assert_eq!(darktable.3, "darktable was not found on this computer");
        assert!(!state.get_can_apply());
        assert_eq!(
            state.get_why_not(),
            "None of your photo programs can apply this preset yet."
        );
        state.invoke_program_picked("darktable".into());
        assert_eq!(*ctl.program.borrow(), "");
        ctl.apply();
        assert!(
            ctl.sent
                .borrow()
                .iter()
                .all(|(name, _)| name != "preset_apply"),
            "nothing is sent for a program that is not ready"
        );
    }

    #[test]
    fn the_library_and_settings_pages_have_no_album_whatever_the_shell_opened_last() {
        let (app, ctl, engine) = sheet();
        for page in ["library", "settings"] {
            app.global::<crate::AppState>().set_page(page.into());
            put_down(&app, &ctl);
            raise(&app, &ctl, &engine);
            let state = app.global::<PresetsState>();
            assert!(!state.get_album_open(), "{page}");
            assert!(!state.get_can_apply(), "{page}");
            assert_eq!(state.get_why_not(), "Open an album to apply a preset.");
        }
        app.global::<crate::AppState>().set_page("review".into());
        put_down(&app, &ctl);
        raise(&app, &ctl, &engine);
        assert!(app.global::<PresetsState>().get_album_open());
    }

    #[test]
    fn with_no_album_the_list_and_the_import_work_and_the_apply_says_why_not() {
        let (app, ctl, engine) = sheet();
        app.global::<Shell>().set_job(-1);
        raise(&app, &ctl, &engine);
        let state = app.global::<PresetsState>();
        assert!(!state.get_album_open());
        assert!(state.get_rows().row_count() > 100);
        assert!(!state.get_can_apply());
        assert_eq!(state.get_why_not(), "Open an album to apply a preset.");
        assert!(state.get_album_line().contains("Open an album"));
        assert!(
            ctl.sent
                .borrow()
                .iter()
                .any(|(name, args)| name == "presets_list" && args.get("jobId").is_none()),
            "the list is asked for with no album"
        );
        // Nothing remembered without an album: no preset is chosen.
        assert!(state.get_rows().iter().all(|row| !row.selected));
        // Search works.
        state.invoke_search_edited("autumn".into());
        assert_eq!(names(&app), ["Autumn Colours"]);
        // An apply press sends nothing.
        pick(&app, "dtstyle:mock-autumn-colours");
        ctl.apply();
        assert!(ctl
            .sent
            .borrow()
            .iter()
            .all(|(name, _)| name != "preset_apply"));
        // Importing works.
        *ctl.pick_files.borrow_mut() = Rc::new(|| vec![PathBuf::from("/in/Fresh Look.gcp")]);
        state.invoke_import_files();
        assert!(state.get_importing());
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));
        assert!(ctl
            .sent
            .borrow()
            .iter()
            .any(|(name, args)| name == "presets_import"
                && args["paths"] == json!(["/in/Fresh Look.gcp"])
                && args["replace"] == json!(false)));
    }

    #[test]
    fn importing_with_a_conflict_replaces_only_on_the_replace_press() {
        let (app, ctl, engine) = sheet();
        raise(&app, &ctl, &engine);
        let state = app.global::<PresetsState>();
        let paths = [
            "/in/Pit Lane Punch.xmp",
            "/in/IMG_4021.xmp",
            "/in/Fresh Look.gcp",
            "/in/same/Night Neon.dtstyle",
        ];
        let reply = engine
            .call(
                "presets_import",
                json!({ "paths": paths, "replace": false }),
            )
            .unwrap();
        ctl.imported(&app, None, false, Ok(reply));
        assert_eq!(
            state.get_import_summary(),
            "1 preset imported, 1 already in Conrod, 1 with a name you already use, 1 not imported."
        );
        assert!(state.get_conflicts_open());
        assert!(
            state.get_conflict_line().contains("“Pit Lane Punch”"),
            "{}",
            state.get_conflict_line()
        );
        // The list is asked for again, and what came in is chosen.
        assert!(
            ctl.sent
                .borrow()
                .iter()
                .filter(|(n, _)| n == "presets_list")
                .count()
                >= 2
        );
        land(&app, &ctl, listed(&engine, Some(1)));
        let chosen: Vec<_> = state.get_rows().iter().filter(|r| r.selected).collect();
        assert_eq!(chosen.len(), 1);
        assert_eq!(chosen[0].title, "Fresh Look");
        assert_eq!(chosen[0].origin, "Imported");
        // Nothing was written over yet: only one import went out.
        let sent_imports = || -> Vec<Value> {
            ctl.sent
                .borrow()
                .iter()
                .filter(|(n, _)| n == "presets_import")
                .map(|(_, a)| a.clone())
                .collect()
        };
        assert!(sent_imports().is_empty(), "the test fed the reply itself");

        // Replace sends only the conflicting file, with replace on.
        state.invoke_replace_conflicts();
        let sent = sent_imports();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["paths"], json!(["/in/Pit Lane Punch.xmp"]));
        assert_eq!(sent[0]["replace"], json!(true));
        let first = ctl.import.borrow().clone();
        let reply = engine.call("presets_import", sent[0].clone()).unwrap();
        ctl.imported(&app, first, true, Ok(reply));
        assert!(!state.get_conflicts_open());
        assert_eq!(
            state.get_decision_line(),
            "Replaced 1 of your presets with the new ones."
        );
        // The counts of the first import stay in view.
        assert!(state.get_import_summary().starts_with("1 preset imported"));
    }

    #[test]
    fn keep_mine_writes_nothing_and_says_so() {
        let (app, ctl, engine) = sheet();
        raise(&app, &ctl, &engine);
        let state = app.global::<PresetsState>();
        let reply = engine
            .call(
                "presets_import",
                json!({ "paths": ["/in/Pit Lane Punch.xmp"], "replace": false }),
            )
            .unwrap();
        ctl.imported(&app, None, false, Ok(reply));
        assert!(state.get_conflicts_open());
        state.invoke_keep_mine();
        assert!(!state.get_conflicts_open());
        assert_eq!(
            state.get_decision_line(),
            "Kept your preset. The new one was not imported."
        );
        assert!(
            ctl.sent
                .borrow()
                .iter()
                .all(|(name, args)| name != "presets_import" || args["replace"] == json!(false)),
            "Keep mine never replaces"
        );
        state.invoke_hide_import();
        assert!(!state.get_has_import());
    }

    #[test]
    fn each_refusal_shows_the_file_and_the_reason() {
        let (app, ctl, engine) = sheet();
        raise(&app, &ctl, &engine);
        let state = app.global::<PresetsState>();
        ctl.imported(
            &app,
            None,
            false,
            Ok(json!({
                "imported": [], "unchanged": [], "conflicts": [],
                "refused": [
                    { "path": "/in/IMG_4021.xmp", "reason": "This file holds the edits of one photo. It is not a preset" },
                    { "path": "C:\\in\\notes.txt", "reason": "Conrod does not know this kind of file" },
                ],
            })),
        );
        assert_eq!(state.get_import_summary(), "2 not imported.");
        let lines: Vec<(String, String)> = state
            .get_import_lines()
            .iter()
            .map(|line| (line.title.to_string(), line.reason.to_string()))
            .collect();
        assert_eq!(
            lines,
            [
                (
                    "IMG_4021.xmp".to_string(),
                    "This file holds the edits of one photo. It is not a preset".to_string()
                ),
                (
                    "notes.txt".to_string(),
                    "Conrod does not know this kind of file".to_string()
                ),
            ]
        );
        assert!(!state.get_conflicts_open());
        // Nothing to import says so.
        ctl.imported(
            &app,
            None,
            false,
            Ok(json!({ "imported": [], "unchanged": [], "conflicts": [], "refused": [] })),
        );
        assert_eq!(
            state.get_import_summary(),
            "No presets were found to import."
        );
        // An import the engine itself refuses says why, in its words.
        ctl.imported(
            &app,
            None,
            false,
            Err(anyhow::anyhow!("Conrod cannot save presets here")),
        );
        assert_eq!(
            state.get_import_summary(),
            "Conrod cannot save presets here"
        );
    }

    #[test]
    fn remove_is_offered_only_for_presets_conrod_holds_and_asks_first() {
        let (app, ctl, engine) = sheet();
        raise(&app, &ctl, &engine);
        let state = app.global::<PresetsState>();
        // A program's own preset: no Remove, and the press does nothing.
        pick(&app, "xmp:mock-track-warm");
        assert!(!state.get_can_remove());
        state.invoke_remove_asked();
        assert!(!app.get_confirm_open());
        ctl.remove("xmp:mock-track-warm");
        assert!(ctl
            .sent
            .borrow()
            .iter()
            .all(|(name, _)| name != "presets_remove"));
        // An imported one: Remove asks, and only a yes sends the command.
        pick(&app, "dtstyle:lib-night-neon");
        assert!(state.get_can_remove());
        state.invoke_remove_asked();
        assert!(app.get_confirm_open());
        assert!(app.get_confirm_text().contains("“Night Neon”"));
        app.invoke_confirm_answered(false);
        assert!(ctl
            .sent
            .borrow()
            .iter()
            .all(|(name, _)| name != "presets_remove"));
        state.invoke_remove_asked();
        app.invoke_confirm_answered(true);
        assert!(ctl
            .sent
            .borrow()
            .iter()
            .any(|(name, args)| name == "presets_remove"
                && args["id"] == json!("dtstyle:lib-night-neon")));
        // Gone: nothing is chosen, and the list is read again.
        ctl.removed(
            &app,
            "dtstyle:lib-night-neon",
            Ok(json!({ "removed": true })),
        );
        assert_eq!(*ctl.selected.borrow(), "");
    }

    fn five_hundred() -> Value {
        let groups = ["Racing", "Portraits", "Street", "Night", "Film"];
        let presets: Vec<Value> = (0..500)
            .map(|n| {
                json!({
                    "id": format!("xmp:{n}"), "name": format!("Preset {n:03}"),
                    "group": groups[n % groups.len()], "format": "xmp",
                    "origin": "lightroom", "path": "", "detail": "Light",
                    "programs": ["lightroom"], "removable": false,
                    "remembered": false, "available": true,
                })
            })
            .collect();
        json!({
            "presets": presets,
            "programs": [{ "id": "lightroom", "name": "Lightroom Classic", "ready": true, "note": "" }],
            "remembered": null, "problems": [], "pickedCount": 0, "keeperCount": 4,
        })
    }

    #[test]
    fn searching_five_hundred_presets_matches_name_and_group() {
        let (app, ctl, _) = sheet();
        open(&app);
        land(&app, &ctl, five_hundred());
        let state = app.global::<PresetsState>();
        assert_eq!(state.get_count_line(), "500 presets");
        // 500 presets and 5 group headers.
        assert_eq!(state.get_rows().row_count(), 505);
        state.invoke_search_edited("preset 04".into());
        // 040 to 049, and 104, 204, 304 and 404.
        assert_eq!(names(&app).len(), 15);
        assert_eq!(state.get_count_line(), "15 of 500 presets");
        // By group, in any case.
        state.invoke_search_edited("NIGHT".into());
        assert_eq!(names(&app).len(), 100);
        let rows = state.get_rows();
        assert!(rows.row_data(0).unwrap().header);
        assert_eq!(rows.row_data(0).unwrap().title, "Night");
        assert_eq!(rows.row_count(), 101, "one header for one group");
        // A group word and a name word together.
        state.invoke_search_edited("night 0".into());
        assert!(!names(&app).is_empty() && names(&app).len() < 100);
        assert!(names(&app).iter().all(|n| n.contains('0')));
        // Nothing matches: it says so, and the list is empty.
        state.invoke_search_edited("zzz".into());
        assert_eq!(state.get_count_line(), "No preset matches “zzz”.");
        assert_eq!(state.get_rows().row_count(), 0);
        state.invoke_search_edited("".into());
        assert_eq!(state.get_rows().row_count(), 505);
        // The keys move over the presets, never onto a group's name.
        state.invoke_step_preset(1);
        assert_eq!(*ctl.selected.borrow(), "xmp:4");
        state.invoke_step_preset(-1);
        assert_eq!(*ctl.selected.borrow(), "xmp:4", "the first stays first");
        state.invoke_step_preset(1);
        assert_eq!(*ctl.selected.borrow(), "xmp:9");
        state.invoke_step_preset(1_000_000);
        assert_eq!(*ctl.selected.borrow(), "xmp:497", "End: the last one");
        state.invoke_step_preset(-1_000_000);
        assert_eq!(*ctl.selected.borrow(), "xmp:4", "Home: the first one");
    }

    #[test]
    fn an_apply_sends_the_ids_the_program_and_remember_true_once() {
        let (app, ctl, engine) = sheet();
        raise(&app, &ctl, &engine);
        *ctl.selection.borrow_mut() = vec![11, 12];
        let state = app.global::<PresetsState>();
        ctl.render(&app);
        assert!(
            state
                .get_scope_options()
                .iter()
                .any(|option| option.as_str() == "selected"),
            "the selection is a scope"
        );
        state.invoke_scope_picked("selected".into());
        state.invoke_include_edited_toggled(true);
        state.invoke_apply_preset();
        let sent: Vec<Value> = ctl
            .sent
            .borrow()
            .iter()
            .filter(|(name, _)| name == "preset_apply")
            .map(|(_, args)| args.clone())
            .collect();
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0],
            json!({
                "jobId": 1, "presetId": "xmp:mock-track-warm", "program": "lightroom",
                "scope": "selected", "imageIds": [11, 12], "includeEdited": true,
                "remember": true,
            })
        );
        assert!(ctl.busy.get());
        assert_eq!(state.get_apply_label(), "Applying…");
        assert_eq!(state.get_status_line(), "Applying “Track Warm”…");
        // A second press while it runs stacks nothing.
        state.invoke_apply_preset();
        let count = ctl
            .sent
            .borrow()
            .iter()
            .filter(|(name, _)| name == "preset_apply")
            .count();
        assert_eq!(count, 1, "no second apply while one runs");
        // The program, preset and scope are fixed while it runs.
        pick(&app, "xmp:mock-0-0");
        assert_eq!(*ctl.selected.borrow(), "xmp:mock-track-warm");
    }

    #[test]
    fn lightroom_waiting_words_are_shown_unchanged_with_the_next_step() {
        let (app, ctl, _) = sheet();
        app.global::<Shell>().set_sheet_presets(true);
        let state = app.global::<PresetsState>();
        *ctl.last_apply.borrow_mut() = Some(ApplyCall {
            job: 1,
            program: "lightroom".into(),
            preset_name: "Track Warm".into(),
            ..Default::default()
        });
        *ctl.running.borrow_mut() = Some(Running { task: 42 });
        ctl.busy.set(true);
        let waiting = "“Track Warm” is ready for 12 photos in Lightroom Classic. 2 were left alone because they already have an edit.";
        set_tasks(&app, vec![(42, "running", "Writing the list", "")]);
        settle(&app);
        assert_eq!(state.get_status_line(), "Writing the list");
        set_tasks(&app, vec![(42, "done", waiting, "")]);
        settle(&app);
        assert_eq!(state.get_result_line(), waiting);
        assert!(!state.get_result_bad());
        assert!(!state.get_result_line().contains("applied"));
        assert_eq!(
            state.get_next_line(),
            "Now open Lightroom and choose “Apply a preset from Conrod” under Library, Plug-in Extras."
        );
        assert!(!state.get_can_open(), "Greycard's window is not offered");
        assert!(!ctl.busy.get());
        assert!(ctl.running.borrow().is_none());
    }

    /// On a laptop the sheet is longer than the screen: what to do next in
    /// Lightroom must not stand below its foot.
    #[test]
    fn the_next_step_is_in_sight_on_a_laptop_screen() {
        let (app, ctl, engine) = sheet();
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 920.0));
        app.global::<Shell>().set_sheet_presets(true);
        app.show().unwrap();
        land(&app, &ctl, listed(&engine, Some(1)));
        let next = "Now open Lightroom and choose “Apply a preset from Conrod” under Library, Plug-in Extras.";
        *ctl.last_apply.borrow_mut() = Some(ApplyCall {
            job: 1,
            program: "lightroom".into(),
            ..Default::default()
        });
        ctl.finish(&app, "Ready for 3 photos.".into(), Ended::Done);
        let place = || {
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, next)
                .next()
                .map(|line| line.absolute_position().y + line.size().height)
        };
        for _ in 0..20 {
            place();
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(40));
        }
        let foot = i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Apply")
            .next()
            .expect("the button")
            .absolute_position()
            .y;
        let end = place().expect("the next step is there, for a screen reader too");
        assert!(end <= foot, "it ends at {end}, the buttons begin at {foot}");
    }

    #[test]
    fn a_failed_task_shows_its_error_and_a_greycard_run_offers_its_window() {
        let (app, ctl, _) = sheet();
        app.global::<Shell>().set_sheet_presets(true);
        crate::screens::programs::set(&app, greycard_found(true));
        let state = app.global::<PresetsState>();
        let run = |task: i32, program: &str| {
            *ctl.last_apply.borrow_mut() = Some(ApplyCall {
                job: 1,
                program: program.into(),
                ..Default::default()
            });
            *ctl.running.borrow_mut() = Some(Running {
                task: i64::from(task),
            });
            ctl.busy.set(true);
        };
        let failed = "“Track Warm” is ready for 0 photos in Lightroom Classic. 1 failed. /p/a.CR3: Lightroom Classic already has a different preset with this name in the same group. Rename one of them, then try again";
        run(43, "lightroom");
        set_tasks(&app, vec![(43, "failed", "", failed)]);
        settle(&app);
        assert_eq!(state.get_result_line(), failed);
        assert!(state.get_result_bad());
        assert_eq!(state.get_next_line(), "", "no next step after a failure");
        assert!(!state.get_can_open());

        let done = "“Warm Negative” was applied to 2 photos. 1 already had it.";
        run(44, "greycard");
        set_tasks(&app, vec![(44, "done", done, "")]);
        settle(&app);
        assert_eq!(state.get_result_line(), done);
        assert_eq!(state.get_next_line(), "");
        assert!(
            state.get_can_open(),
            "Greycard ran it and its window is here"
        );

        // Greycard's window is not installed: no button.
        crate::screens::programs::set(&app, greycard_found(false));
        run(45, "greycard");
        set_tasks(&app, vec![(45, "done", done, "")]);
        settle(&app);
        assert!(!state.get_can_open());

        // A stopped run says so, in its own words when it has them.
        run(46, "greycard");
        set_tasks(&app, vec![(46, "cancelled", "", "")]);
        settle(&app);
        assert_eq!(state.get_result_line(), "This run was stopped.");
        assert!(state.get_result_bad());
    }

    #[test]
    fn a_reply_for_another_album_or_an_old_raise_is_dropped() {
        let (app, ctl, engine) = sheet();
        open(&app);
        let generation = ctl.generation.get();
        // The list that was asked for album 2 lands while album 1 is open.
        ctl.loaded(&app, 2, generation, Ok(listed(&engine, Some(1))));
        assert_eq!(app.global::<PresetsState>().get_rows().row_count(), 0);
        // A list from before the window went down and came up again.
        ctl.dismiss();
        ctl.loaded(&app, 1, generation, Ok(listed(&engine, Some(1))));
        assert_eq!(app.global::<PresetsState>().get_rows().row_count(), 0);
        // The right one lands.
        ctl.loaded(&app, 1, ctl.generation.get(), Ok(listed(&engine, Some(1))));
        assert!(app.global::<PresetsState>().get_rows().row_count() > 100);
    }

    #[test]
    fn raising_the_window_again_over_a_running_apply_shows_that_apply() {
        let (app, ctl, engine) = sheet();
        raise(&app, &ctl, &engine);
        let state = app.global::<PresetsState>();
        state.invoke_apply_preset();
        *ctl.running.borrow_mut() = Some(Running { task: 42 });
        assert!(ctl.busy.get());
        let rows = state.get_rows().row_count();
        // Down and up again while it runs.
        ctl.dismiss();
        assert!(ctl.busy.get(), "going down does not end the run");
        raise(&app, &ctl, &engine);
        assert!(state.get_busy());
        assert_eq!(state.get_status_line(), "Applying “Track Warm”…");
        assert_eq!(state.get_rows().row_count(), rows, "not a blank sheet");
        assert!(state.get_rows().iter().any(|row| row.selected));
        assert!(!state.get_can_apply(), "one at a time");
    }

    #[test]
    fn a_problem_line_does_not_hide_the_presets_that_were_read() {
        let (app, ctl, engine) = sheet();
        let mut value = listed(&engine, Some(1));
        value["problems"] = json!(["Lightroom presets could not be read: Access was denied"]);
        open(&app);
        land(&app, &ctl, value);
        let state = app.global::<PresetsState>();
        assert!(state.get_rows().row_count() > 100);
        assert_eq!(state.get_problems().row_count(), 1);
        assert_eq!(
            state.get_problems_head(),
            "One preset file or folder could not be read. The others are listed."
        );
    }

    #[test]
    fn a_remembered_preset_that_is_gone_says_so_and_cannot_be_chosen() {
        let (app, ctl, engine) = sheet();
        let mut value = listed(&engine, Some(1));
        let presets = value["presets"].as_array_mut().unwrap();
        presets.retain(|p| p["id"] != json!("xmp:mock-track-warm"));
        presets.push(json!({
            "id": "xmp:mock-track-warm", "name": "Track Warm", "group": "Racing",
            "format": "xmp", "origin": "lightroom", "path": "", "detail": "",
            "programs": ["lightroom"], "removable": false, "remembered": true,
            "available": false,
        }));
        open(&app);
        land(&app, &ctl, value);
        let state = app.global::<PresetsState>();
        let row = state
            .get_rows()
            .iter()
            .find(|row| row.title == "Track Warm")
            .unwrap();
        assert_eq!(row.sub, "Not available any more");
        assert!(!row.available && !row.selected);
        assert!(!state.get_can_apply());
        pick(&app, "xmp:mock-track-warm");
        assert_eq!(*ctl.selected.borrow(), "");
    }

    #[test]
    fn the_engines_plain_refusals_are_shown_as_they_are_and_empty_scopes_say_why() {
        let (app, ctl, engine) = sheet();
        raise(&app, &ctl, &engine);
        let state = app.global::<PresetsState>();
        // A refusal at once, by the command.
        ctl.busy.set(true);
        ctl.apply_landed(
            &app,
            Err(anyhow::anyhow!(
                "This preset is no longer there. Close this window and open it again"
            )),
        );
        assert_eq!(
            state.get_result_line(),
            "This preset is no longer there. Close this window and open it again"
        );
        assert!(state.get_result_bad());
        assert!(!ctl.busy.get());
        // A task that fails before touching a photo.
        for words in [
            "This album has no suggested keepers yet",
            "No photos are picked in this album yet",
            "No photos are selected",
            "Select a photo first",
            "This album is still being scanned. Wait until it is done, or stop the scan, then try again",
        ] {
            *ctl.running.borrow_mut() = Some(Running { task: 60 });
            ctl.busy.set(true);
            set_tasks(&app, vec![(60, "failed", "", words)]);
            settle(&app);
            assert_eq!(state.get_result_line(), words);
            assert!(state.get_result_bad());
        }
        // The window's own words for an empty choice follow the engine's.
        let mut value = listed(&engine, Some(1));
        value["keeperCount"] = json!(0);
        value["pickedCount"] = json!(0);
        land(&app, &ctl, value);
        assert_eq!(
            state.get_why_not(),
            "This album has no suggested keepers yet."
        );
        state.invoke_scope_picked("picked".into());
        assert_eq!(
            state.get_why_not(),
            "No photos are picked in this album yet."
        );
    }

    #[test]
    fn a_list_that_failed_says_so_in_the_engines_words() {
        let (app, ctl, _) = sheet();
        open(&app);
        ctl.loaded(
            &app,
            1,
            ctl.generation.get(),
            Err(anyhow::anyhow!("Conrod could not look for presets")),
        );
        let state = app.global::<PresetsState>();
        assert_eq!(state.get_load_error(), "Conrod could not look for presets");
        assert_eq!(state.get_rows().row_count(), 0);
        assert!(!state.get_can_apply());
    }

    #[test]
    fn the_window_draws_its_controls_with_labels() {
        let (app, ctl, engine) = sheet();
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 920.0));
        raise(&app, &ctl, &engine);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(600));
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(1.0, 1.0),
            });
        let drawn = |label: &str| {
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, label)
                .next()
                .is_some()
        };
        for label in [
            "Search presets",
            "Import files…",
            "Import a folder…",
            "Presets",
            "Apply",
            "Lightroom Classic",
            "Greycard",
            "Track Warm",
        ] {
            assert!(drawn(label), "{label} is drawn");
        }
    }

    /// The text literals the window passes to `t()`, `tn()` and `@tr()`.
    fn window_texts() -> Vec<String> {
        fn literals(source: &str, calls: &[&str]) -> Vec<String> {
            let bytes = source.as_bytes();
            let mut found = Vec::new();
            let mut at = 0;
            while at < source.len() {
                let rest = &source[at..];
                let hit = calls.iter().find(|call| {
                    rest.starts_with(**call)
                        && (call.starts_with('@')
                            || at == 0
                            || !(bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_'))
                });
                let Some(call) = hit else {
                    at += rest.chars().next().map_or(1, char::len_utf8);
                    continue;
                };
                let mut cursor = at + call.len();
                // The first literal, then a second one for a plural.
                for _ in 0..if call.starts_with("tn") { 2 } else { 1 } {
                    while cursor < source.len()
                        && (bytes[cursor].is_ascii_whitespace() || bytes[cursor] == b',')
                    {
                        cursor += 1;
                    }
                    if bytes.get(cursor) != Some(&b'"') {
                        break;
                    }
                    cursor += 1;
                    let mut literal = String::new();
                    let mut chars = source[cursor..].chars();
                    while let Some(c) = chars.next() {
                        cursor += c.len_utf8();
                        match c {
                            '\\' => {
                                if let Some(next) = chars.next() {
                                    cursor += next.len_utf8();
                                    literal.push(next);
                                }
                            }
                            '"' => break,
                            c => literal.push(c),
                        }
                    }
                    found.push(literal);
                }
                at = cursor;
            }
            found
        }
        let code = include_str!("presets.rs");
        let code = code.split("#[cfg(test)]\nmod tests").next().unwrap();
        let mut all = literals(code, &["t(", "tn("]);
        all.extend(literals(
            include_str!("../../ui/panel/review-sheets/presets.slint"),
            &["@tr("],
        ));
        all
    }

    #[test]
    fn no_text_of_the_window_uses_a_technical_word_or_an_em_dash() {
        let texts = window_texts();
        assert!(
            texts.len() > 60,
            "the scan found the texts: {}",
            texts.len()
        );
        let banned = [
            "xmp",
            "lrtemplate",
            "gcp",
            "dtstyle",
            ".json",
            "json",
            "sidecar",
            "uuid",
            "package",
            "packet",
            "bridge",
            "verdict",
            "metadata",
            "chunk",
            "timeout",
            "lua",
            "invalid",
            "greycard history",
            "greycard store",
            "—",
            "–",
            " id ",
        ];
        for text in &texts {
            let lower = text.to_lowercase();
            for word in banned {
                assert!(!lower.contains(word), "{word:?} in {text:?}");
            }
            assert!(!text.contains("..."), "use the ellipsis: {text:?}");
        }
        // The names of programs appear only where the brief allows them.
        for text in &texts {
            if text.contains("Greycard") {
                assert!(
                    text == "Open in Greycard"
                        || text == "Add to Greycard"
                        || text == "For Lightroom Classic, Greycard and darktable.",
                    "{text:?}"
                );
            }
        }
    }

    #[test]
    fn roundtrip_actions_follow_selected_preset_origin_and_programs() {
        let (app, ctl, _) = sheet();
        let state = app.global::<PresetsState>();
        let all_programs = vec![
            Program {
                id: "lightroom".into(),
                name: "Lightroom Classic".into(),
                ready: true,
                note: String::new(),
            },
            Program {
                id: "greycard".into(),
                name: "Greycard".into(),
                ready: true,
                note: String::new(),
            },
            Program {
                id: "darktable".into(),
                name: "darktable".into(),
                ready: true,
                note: String::new(),
            },
        ];
        let presets = vec![
            Preset {
                id: "xmp:lr".into(),
                name: "Track".into(),
                group: String::new(),
                origin: "lightroom".into(),
                detail: String::new(),
                programs: vec!["lightroom".into(), "greycard".into()],
                removable: false,
                remembered: false,
                available: true,
            },
            Preset {
                id: "dtstyle:dt".into(),
                name: "Autumn".into(),
                group: String::new(),
                origin: "darktable".into(),
                detail: String::new(),
                programs: vec!["darktable".into()],
                removable: false,
                remembered: false,
                available: true,
            },
        ];
        *ctl.selected.borrow_mut() = "xmp:lr".into();
        ctl.render_chosen(&state, &presets, &all_programs);
        assert!(state.get_can_keep());
        assert!(state.get_can_add_lightroom());
        assert!(state.get_can_add_greycard());
        assert!(!state.get_can_save_darktable());

        *ctl.selected.borrow_mut() = "dtstyle:dt".into();
        ctl.render_chosen(&state, &presets, &all_programs);
        assert!(state.get_can_keep());
        assert!(!state.get_can_add_lightroom());
        assert!(!state.get_can_add_greycard());
        assert!(state.get_can_save_darktable());
    }
}
