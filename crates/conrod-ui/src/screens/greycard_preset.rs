// SPDX-License-Identifier: GPL-3.0-or-later

//! The Greycard preset sheet (`--sheet greycard-preset`): lay one preset from
//! the user's Greycard store over a scope of this album's photos.
//!
//! `greycard_presets` lists the store, marks the preset this album remembers
//! and counts the scopes. `greycard_apply_preset` runs in the background and
//! answers only an operation and a task id: the task's detail is the exact
//! counts line and its error (any failure) names the first failed file, with
//! every failure also in the hub log. The mock answers the counts at once;
//! both shapes land here, and success is claimed only when the counts say at
//! least one photo was applied or already had the preset. An explicit ask
//! only: nothing here runs during an import or a scan.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use conrod_view::engine_text::engine_text_str;
use conrod_view::i18n::{fmt_number, t};
use conrod_view::programs::Programs as FoundPrograms;
use serde_json::{json, Value};
use slint::{ComponentHandle, Model};

use crate::bridge::adoption::Adoption;
use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::screens::{programs, review_sheets};
use crate::{App, GreycardPresetState, GreycardPresetView, Shell};

thread_local! {
    /// The one Greycard preset sheet a window has, for the command pool's
    /// reply that lands on the loop with no `Rc` of its own to use.
    static INSTALLED: RefCell<Option<Rc<GreycardPresetCtl>>> = const { RefCell::new(None) };
}

fn installed() -> Option<Rc<GreycardPresetCtl>> {
    INSTALLED.with(|slot| slot.borrow().clone())
}

/// One preset as `greycard_presets` listed it.
#[derive(Debug, Clone, PartialEq)]
struct PresetRow {
    name: String,
    path: String,
    sections: String,
    remembered: bool,
    available: bool,
}

impl PresetRow {
    /// The reference the engine takes: the `.gcp` path, or the exact name.
    fn reference(&self) -> &str {
        if self.path.is_empty() {
            &self.name
        } else {
            &self.path
        }
    }
}

/// An apply the real engine is running, by its task id.
struct Running {
    task: i64,
}

/// What one apply press sent, kept for a test: the sheet's own record.
#[derive(Debug, Clone, PartialEq)]
struct ApplyCall {
    preset: String,
    scope: String,
    image_ids: Vec<i64>,
    include_edited: bool,
}

/// The sheet and the command pool when an engine is open.
pub struct GreycardPresetCtl {
    app: slint::Weak<App>,
    exec: RefCell<Option<Exec>>,
    /// The album the sheet speaks of.
    job: Cell<i64>,
    album: RefCell<String>,
    /// Bumped when the sheet closes, so its late read replies are dropped.
    generation: Cell<u64>,
    busy: Cell<bool>,
    /// The presets the store listed at the last read.
    presets: RefCell<Vec<PresetRow>>,
    /// The chosen preset's reference (its path, or its exact name).
    selected: RefCell<String>,
    /// How many photos each scope holds, from the last read.
    scope_counts: RefCell<BTreeMap<String, i64>>,
    /// The Review multi-select captured when the sheet was raised.
    selection: RefCell<Vec<i64>>,
    /// The one photo a single-photo ask would take: the current frame, or
    /// the inspector's photo when raised from there.
    single: Cell<Option<i64>>,
    single_path: RefCell<String>,
    /// Raised from the inspector for this photo: the scope starts there.
    prefer_single: Cell<bool>,
    running: RefCell<Option<Running>>,
    last_apply: RefCell<Option<ApplyCall>>,
}

/// Install the sheet's callbacks. The window draws the sheet from the start,
/// so this is installed for every run; the engine arrives with [`attach`].
pub fn install(app: &App) -> Rc<GreycardPresetCtl> {
    let ctl = Rc::new(GreycardPresetCtl {
        app: app.as_weak(),
        exec: RefCell::new(None),
        job: Cell::new(-1),
        album: RefCell::new(String::new()),
        generation: Cell::new(0),
        busy: Cell::new(false),
        presets: RefCell::new(Vec::new()),
        selected: RefCell::new(String::new()),
        scope_counts: RefCell::new(BTreeMap::new()),
        selection: RefCell::new(Vec::new()),
        single: Cell::new(None),
        single_path: RefCell::new(String::new()),
        prefer_single: Cell::new(false),
        running: RefCell::new(None),
        last_apply: RefCell::new(None),
    });
    INSTALLED.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));
    GreycardPresetCtl::wire(&ctl);
    ctl
}

/// Attach the running engine's command pool. A sheet that is already up
/// (the `--sheet greycard-preset` demo) reads the store now; every later
/// raise reads on open.
pub fn attach(ctl: &Rc<GreycardPresetCtl>, engine: Arc<dyn EngineApi>, adopt: Option<&Adoption>) {
    if let Some(app) = ctl.app.upgrade() {
        let (job, album) = review_sheets::album_of(&app, &review_sheets::jobs(&engine, adopt));
        ctl.job.set(job);
        *ctl.album.borrow_mut() = album;
        ctl.sync_album();
    }
    *ctl.exec.borrow_mut() = Some(Exec::new(engine));
    let open = ctl
        .app
        .upgrade()
        .is_some_and(|app| app.global::<Shell>().get_sheet_greycard_preset());
    if open {
        ctl.load();
    }
}

/// Raise the sheet for the album, with whatever Review has selected (or its
/// current photo) as the extra scope. The Shoot menu calls this.
pub fn open(app: &App) {
    if let Some(ctl) = installed() {
        // An album raise starts from Review's selection and current photo,
        // never from a photo an earlier inspector raise named.
        ctl.prefer_single.set(false);
        ctl.single.set(None);
        ctl.single_path.borrow_mut().clear();
        ctl.capture_album();
    }
    crate::open_sheet(app, "greycard-preset");
}

/// Raise the sheet for one photo. The inspector calls this.
pub fn open_for_photo(app: &App, image_id: i64, path: &str) {
    if let Some(ctl) = installed() {
        ctl.capture_album();
        ctl.single.set(Some(image_id));
        *ctl.single_path.borrow_mut() = path.to_string();
        ctl.prefer_single.set(true);
    }
    crate::open_sheet(app, "greycard-preset");
}

/// The counts in the engine's summary line: applied, unchanged, skipped,
/// failed, of how many files. `Preset "X": 3 applied, 1 unchanged, 2 skipped
/// (already edited), 1 failed of 7 files`.
fn counts_in(line: &str) -> Option<(i64, i64, i64, i64, i64)> {
    let number_before = |marker: &str| -> Option<i64> {
        let at = line.find(marker)?;
        let before = line[..at].trim_end();
        let digits: String = before
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        digits.parse().ok()
    };
    let number_after = |marker: &str| -> Option<i64> {
        let at = line.find(marker)?;
        let after = line[at + marker.len()..].trim_start();
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse().ok()
    };
    Some((
        number_before(" applied")?,
        number_before(" unchanged")?,
        number_before(" skipped")?,
        number_before(" failed")?,
        number_after(" failed of ")?,
    ))
}

/// The preset rows, the store and the scope counts in one
/// `greycard_presets` answer.
struct Listed {
    rows: Vec<PresetRow>,
    store: Option<String>,
    picked: i64,
    keepers: i64,
}

fn listed(value: &Value) -> Listed {
    let rows = value["presets"]
        .as_array()
        .map(|presets| {
            presets
                .iter()
                .map(|preset| PresetRow {
                    name: preset["name"].as_str().unwrap_or_default().to_string(),
                    path: preset["path"].as_str().unwrap_or_default().to_string(),
                    sections: preset["sections"].as_str().unwrap_or_default().to_string(),
                    remembered: preset["remembered"].as_bool().unwrap_or(false),
                    available: preset["available"].as_bool().unwrap_or(true),
                })
                .collect()
        })
        .unwrap_or_default();
    Listed {
        rows,
        store: value["store"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        picked: value["pickedCount"].as_i64().unwrap_or(0),
        keepers: value["keeperCount"].as_i64().unwrap_or(0),
    }
}

/// The preset a fresh read chooses: the one this album remembers, when the
/// store still lists it, else the first the store lists. "" for none.
fn default_preset(rows: &[PresetRow]) -> String {
    rows.iter()
        .filter(|row| row.available)
        .find(|row| row.remembered)
        .or_else(|| rows.iter().find(|row| row.available))
        .map(|row| row.reference().to_string())
        .unwrap_or_default()
}

/// The summary line for counts answered at once (the mock's shape), in the
/// engine's own format, with its first failure named as the engine names it.
fn summary_line(value: &Value) -> String {
    let number = |key: &str| value[key].as_i64().unwrap_or(0);
    let mut line = format!(
        "Preset {:?}: {} applied, {} unchanged, {} skipped (already edited), {} failed of {} files",
        value["preset"].as_str().unwrap_or_default(),
        number("applied"),
        number("unchanged"),
        number("skipped"),
        number("failed"),
        number("total"),
    );
    let failures = value["failures"].as_array().cloned().unwrap_or_default();
    if let Some(first) = failures.first() {
        line.push_str(&format!(
            ". {}: {}",
            first["path"].as_str().unwrap_or_default(),
            first["error"].as_str().unwrap_or_default()
        ));
        if failures.len() > 1 {
            line.push_str(&format!(", and {} more like it", failures.len() - 1));
        }
    }
    line
}

impl GreycardPresetCtl {
    fn wire(ctl: &Rc<GreycardPresetCtl>) {
        if let Some(app) = ctl.app.upgrade() {
            let state = app.global::<GreycardPresetState>();
            {
                let ctl = ctl.clone();
                state.on_opened(move || ctl.load());
            }
            {
                let ctl = ctl.clone();
                state.on_dismissed(move || ctl.dismiss());
            }
            {
                let ctl = ctl.clone();
                state.on_preset_picked(move |reference| ctl.preset_picked(&reference));
            }
            {
                let ctl = ctl.clone();
                state.on_scope_picked(move |scope| ctl.scope_picked(&scope));
            }
            {
                let ctl = ctl.clone();
                state.on_include_edited_toggled(move |value| ctl.include_edited_toggled(value));
            }
            {
                let ctl = ctl.clone();
                state.on_refresh(move || ctl.load());
            }
            {
                let ctl = ctl.clone();
                state.on_apply_preset(move || ctl.apply());
            }
            {
                let ctl = ctl.clone();
                state.on_open_in_greycard(move || ctl.open_in_greycard());
            }
            {
                let weak = ctl.app.clone();
                state.on_stepped(move |dir| {
                    if let Some(app) = weak.upgrade() {
                        crate::dispatch_tab(&app, dir);
                    }
                });
            }
        }
    }

    /// The lede, once the album is known.
    fn sync_album(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let album = self.album.borrow().clone();
        app.global::<GreycardPresetState>().set_lede(
            if album.is_empty() {
                t(
                    "Lay one Greycard preset over this album's photos as a single step in each photo's Greycard history, so it can be undone there. Nothing runs until you apply it here.",
                    None,
                    None,
                )
            } else {
                t(
                    "Lay one Greycard preset over “{album}” as a single step in each photo's Greycard history, so it can be undone there. Nothing runs until you apply it here.",
                    Some(&[("album", album)]),
                    None,
                )
            }
            .into(),
        );
    }

    /// Capture the album and Review's selection for the raise that follows:
    /// the open album, its multi-select, and its current photo.
    fn capture_album(&self) {
        if let Some(app) = self.app.upgrade() {
            let job = review_sheets::current_job(&app, self.job.get());
            self.job.set(job);
            if let Some(album) = review_sheets::album_label(&app, job) {
                let changed = *self.album.borrow() != album;
                if changed {
                    *self.album.borrow_mut() = album;
                    self.sync_album();
                }
            }
            let (selection, current) = super::review::preset_selection();
            *self.selection.borrow_mut() = selection;
            if self.single.get().is_none() || !self.prefer_single.get() {
                self.single.set(current);
                *self.single_path.borrow_mut() = current
                    .and_then(|id| super::review::preset_path(id))
                    .unwrap_or_default();
            }
        }
    }

    /// The sheet closed: a read still in flight is dropped, and the next
    /// raise starts clean. An apply already running keeps its watcher, so it
    /// is still told once when it ends.
    fn dismiss(&self) {
        self.generation.set(self.generation.get() + 1);
        if let Some(app) = self.app.upgrade() {
            let state = app.global::<GreycardPresetState>();
            state.set_loading(false);
            if self.running.borrow().is_none() {
                state.set_busy(false);
                self.busy.set(false);
            }
            state.set_has_result(false);
            state.set_result_line("".into());
            state.set_result_bad(false);
            state.set_can_open(false);
            state.set_status_line("".into());
            self.sync_footer(&state);
        }
    }

    /// Refresh the open album id before acting.
    fn refresh_job(&self, app: &App) -> i64 {
        let job = review_sheets::current_job(app, self.job.get());
        if job != self.job.get() {
            self.job.set(job);
        }
        if let Some(album) = review_sheets::album_label(app, job) {
            let changed = *self.album.borrow() != album;
            if changed {
                *self.album.borrow_mut() = album;
                self.sync_album();
            }
        }
        job
    }

    /// Read the store for this album, once per raise.
    fn load(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        self.capture_album();
        let job = self.refresh_job(&app);
        let exec = self.exec.borrow();
        let Some(exec) = exec.as_ref() else {
            return;
        };
        let generation = self.generation.get();
        {
            let state = app.global::<GreycardPresetState>();
            state.set_loading(true);
            state.set_load_error("".into());
            state.set_empty_line("".into());
            state.set_store_line("".into());
            state.set_presets(slint::ModelRc::default());
            state.set_has_result(false);
            state.set_result_line("".into());
            state.set_result_bad(false);
            state.set_can_open(false);
            state.set_status_line("".into());
            self.sync_footer(&state);
        }
        exec.call(
            &app,
            "greycard_presets",
            json!({ "jobId": job }),
            move |app, reply| {
                let Some(ctl) = installed() else {
                    return;
                };
                if ctl.generation.get() != generation {
                    return;
                }
                ctl.loaded(&app, reply);
            },
        );
    }

    /// One `greycard_presets` answer laid out: the rows with the remembered
    /// preset chosen, the scope choices with their counts, and the store's
    /// empty or error words. Nothing is invented: no answer, no rows.
    fn loaded(&self, app: &App, reply: anyhow::Result<Value>) {
        let state = app.global::<GreycardPresetState>();
        state.set_loading(false);
        match reply {
            Ok(value) => {
                let listed = listed(&value);
                *self.presets.borrow_mut() = listed.rows.clone();
                let mut counts = BTreeMap::new();
                counts.insert("keepers".to_string(), listed.keepers);
                counts.insert("picked".to_string(), listed.picked);
                counts.insert("selected".to_string(), self.selection.borrow().len() as i64);
                counts.insert("single".to_string(), i64::from(self.single.get().is_some()));
                *self.scope_counts.borrow_mut() = counts;
                let chosen = default_preset(&listed.rows);
                *self.selected.borrow_mut() = chosen;
                self.fill_rows(&state);
                if let Some(store) = &listed.store {
                    state.set_store_line(format!("Store: {store}").into());
                }
                if !listed.rows.iter().any(|row| row.available) {
                    state.set_empty_line(
                        match &listed.store {
                            Some(store) => t(
                                "No presets are available in the Greycard store at {store}. Make one in Greycard, then refresh.",
                                Some(&[("store", store.clone())]),
                                None,
                            ),
                            None => t(
                                "No presets are available in the Greycard store yet. Make one in Greycard, then refresh.",
                                None,
                                None,
                            ),
                        }
                        .into(),
                    );
                }
                self.fill_scopes(&state);
            }
            Err(error) => {
                self.presets.borrow_mut().clear();
                *self.selected.borrow_mut() = String::new();
                state.set_presets(slint::ModelRc::default());
                state.set_load_error(engine_text_str(&error.to_string()).into());
            }
        }
        self.sync_footer(&state);
    }

    /// The preset rows with the chosen one marked.
    fn fill_rows(&self, state: &GreycardPresetState) {
        let selected = self.selected.borrow().clone();
        state.set_presets(review_sheets::model(
            self.presets
                .borrow()
                .iter()
                .map(|row| GreycardPresetView {
                    name: row.name.clone().into(),
                    path: row.path.clone().into(),
                    sections: row.sections.clone().into(),
                    remembered: row.remembered,
                    available: row.available,
                    selected: row.reference() == selected,
                })
                .collect(),
        ));
    }

    /// The scope choices from what this raise captured, with their counts,
    /// and the scope the sheet starts on: this photo when raised for one,
    /// else the sheet's current valid choice, else the suggested keepers.
    fn fill_scopes(&self, state: &GreycardPresetState) {
        let counts = self.scope_counts.borrow();
        let count = |scope: &str| fmt_number(counts.get(scope).copied().unwrap_or(0) as f64);
        let mut options: Vec<String> = vec!["keepers".into(), "picked".into()];
        let mut labels: Vec<String> = vec![
            t(
                "Suggested keepers ({count})",
                Some(&[("count", count("keepers"))]),
                None,
            ),
            t(
                "Hand picks ({count})",
                Some(&[("count", count("picked"))]),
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
                Some(&[("count", count("selected"))]),
                None,
            ));
        } else if self.single.get().is_some() {
            options.push("single".into());
            labels.push(t("This photo", None, None));
        }
        state.set_scope_options(review_sheets::model(
            options.clone().into_iter().map(Into::into).collect(),
        ));
        state.set_scope_labels(review_sheets::model(
            labels.into_iter().map(Into::into).collect(),
        ));
        let current = state.get_scope().to_string();
        let next = if self.prefer_single.get() && options.iter().any(|o| o == "single") {
            "single"
        } else if options.iter().any(|o| o == &current) {
            current.as_str()
        } else {
            "keepers"
        };
        state.set_scope(next.into());
    }

    /// A preset row was pressed.
    fn preset_picked(&self, reference: &str) {
        if self.busy.get() {
            return;
        }
        let known = self
            .presets
            .borrow()
            .iter()
            .any(|row| row.available && row.reference() == reference);
        if !known {
            return;
        }
        *self.selected.borrow_mut() = reference.to_string();
        if let Some(app) = self.app.upgrade() {
            let state = app.global::<GreycardPresetState>();
            self.fill_rows(&state);
            self.sync_footer(&state);
        }
    }

    /// A scope was picked.
    fn scope_picked(&self, scope: &str) {
        if self.busy.get() {
            return;
        }
        if let Some(app) = self.app.upgrade() {
            let state = app.global::<GreycardPresetState>();
            if state
                .get_scope_options()
                .iter()
                .any(|option| option.as_str() == scope)
            {
                state.set_scope(scope.into());
                self.sync_footer(&state);
            }
        }
    }

    /// The include-edited tick changed.
    fn include_edited_toggled(&self, value: bool) {
        if let Some(app) = self.app.upgrade() {
            app.global::<GreycardPresetState>()
                .set_include_edited(value);
        }
    }

    /// The photos a scope holds, and whether that scope can be offered at
    /// all (`imageIds` for the exact scopes, empty for the album scopes).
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

    /// Lay the chosen preset over the chosen scope. The preset becomes the
    /// one this album remembers. One apply at a time.
    fn apply(&self) {
        if self.busy.get() {
            return;
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let job = self.refresh_job(&app);
        let state = app.global::<GreycardPresetState>();
        let reference = self.selected.borrow().clone();
        let Some(row) = self
            .presets
            .borrow()
            .iter()
            .find(|row| row.available && row.reference() == reference)
            .cloned()
        else {
            return;
        };
        let scope = state.get_scope().to_string();
        let Some(image_ids) = self.scope_ids(&scope) else {
            return;
        };
        let include_edited = state.get_include_edited();
        *self.last_apply.borrow_mut() = Some(ApplyCall {
            preset: row.reference().to_string(),
            scope: scope.clone(),
            image_ids: image_ids.clone(),
            include_edited,
        });
        self.busy.set(true);
        {
            state.set_busy(true);
            state.set_has_result(false);
            state.set_result_line("".into());
            state.set_result_bad(false);
            state.set_can_open(false);
            state.set_status_line(
                t(
                    "Applying preset {preset}…",
                    Some(&[("preset", row.name.clone())]),
                    None,
                )
                .into(),
            );
            state.set_last_command(
                format!(
                    "apply:{scope}:{}:ids={}:edited={include_edited}:remember=true",
                    row.reference(),
                    image_ids
                        .iter()
                        .map(i64::to_string)
                        .collect::<Vec<_>>()
                        .join(",")
                )
                .into(),
            );
            self.sync_footer(&state);
        }
        let exec_cell = self.exec.borrow();
        let Some(exec) = exec_cell.as_ref() else {
            // No engine to send to: the landing below is the honest answer.
            self.apply_landed(&app, Err(anyhow::anyhow!("the engine is not there")));
            return;
        };
        exec.call(
            &app,
            "greycard_apply_preset",
            json!({
                "jobId": job,
                "preset": row.reference(),
                "scope": scope,
                "imageIds": image_ids,
                "includeEdited": include_edited,
                "remember": true,
            }),
            |app, reply| {
                let Some(ctl) = installed() else {
                    return;
                };
                ctl.apply_landed(&app, reply);
            },
        );
    }

    /// The apply command's own reply. Counts answered at once are the whole
    /// result; an operation and task id alone mean the task's detail or
    /// error, watched by [`settle`], is the result.
    fn apply_landed(&self, app: &App, reply: anyhow::Result<Value>) {
        match reply {
            Ok(value) if value.get("applied").is_some() => {
                self.busy.set(false);
                let applied = value["applied"].as_i64().unwrap_or(0);
                let unchanged = value["unchanged"].as_i64().unwrap_or(0);
                let failed = value["failed"].as_i64().unwrap_or(0);
                let opened = failed == 0 && applied + unchanged > 0;
                self.finish(app, summary_line(&value), failed > 0, opened);
            }
            Ok(value) => match value["task"].as_i64() {
                Some(task) => {
                    *self.running.borrow_mut() = Some(Running { task });
                    // Still busy: settle watches the task to its end.
                }
                None => {
                    self.busy.set(false);
                    self.finish(
                        app,
                        t(
                            "Greycard did not report a result for this preset.",
                            None,
                            None,
                        ),
                        true,
                        false,
                    );
                }
            },
            Err(error) => {
                self.busy.set(false);
                self.finish(app, engine_text_str(&error.to_string()), true, false);
            }
        }
    }

    /// Show how an apply ended: in the sheet while it is up, as a note once
    /// it has gone down. `opened` is earned only by counts that say a photo
    /// took the preset (or already had it).
    fn finish(&self, app: &App, line: String, bad: bool, opened: bool) {
        let may_open = opened && programs::known().greycard.ui_found;
        if app.global::<Shell>().get_sheet_greycard_preset() {
            let state = app.global::<GreycardPresetState>();
            state.set_busy(false);
            state.set_status_line("".into());
            state.set_result_line(line.into());
            state.set_result_bad(bad);
            state.set_has_result(true);
            state.set_can_open(may_open);
            self.sync_footer(&state);
        } else if may_open {
            let album = self.job.get();
            crate::toast_offer(app, &line, &t("Open in Greycard", None, None), move |app| {
                programs::open_album(app, album);
            });
        } else {
            crate::toast(app, &line, bad);
        }
    }

    /// Open the album (or, for a single-photo ask, that photo) in Greycard.
    fn open_in_greycard(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let scope = app.global::<GreycardPresetState>().get_scope().to_string();
        let path = self.single_path.borrow().clone();
        if scope == "single" && !path.is_empty() {
            programs::open(&app, &path);
        } else {
            programs::open_album(&app, self.job.get());
        }
    }

    /// The footer's words: Cancel or Done, and whether the apply can run.
    fn sync_footer(&self, state: &GreycardPresetState) {
        let busy = self.busy.get();
        state.set_cancel_label(
            if state.get_has_result() {
                t("Done", None, None)
            } else {
                t("Cancel", None, None)
            }
            .into(),
        );
        state.set_apply_label(
            if busy {
                t("Applying…", None, None)
            } else {
                t("Apply preset", None, None)
            }
            .into(),
        );
        let scope = state.get_scope().to_string();
        let scope_ready = self
            .scope_counts
            .borrow()
            .get(&scope)
            .copied()
            .is_some_and(|n| n > 0)
            && self.scope_ids(&scope).is_some();
        let preset_ready = self
            .presets
            .borrow()
            .iter()
            .any(|row| row.available && row.reference() == *self.selected.borrow());
        state.set_can_apply(!busy && !state.get_loading() && preset_ready && scope_ready);
    }
}

/// Watch a running apply to its end, as the shell tick calls it. The task's
/// detail while it runs, its error or detail once it ends: those words, and
/// no claim of success the counts do not earn.
pub fn settle(app: &App) {
    let Some(ctl) = installed().filter(|ctl| ctl.running.borrow().is_some()) else {
        return;
    };
    let task_id = ctl.running.borrow().as_ref().map(|running| running.task);
    let Some(task_id) = task_id else {
        return;
    };
    let tasks = crate::job_board::status_tasks(app);
    let task = tasks.iter().find(|task| task.id == task_id);
    let sheet_open = app.global::<Shell>().get_sheet_greycard_preset();
    match task {
        Some(task) if matches!(task.state.as_str(), "running" | "paused") => {
            if sheet_open && !task.detail.is_empty() {
                app.global::<GreycardPresetState>()
                    .set_status_line(task.detail.clone().into());
            }
        }
        Some(task) if matches!(task.state.as_str(), "done" | "failed" | "cancelled") => {
            let (line, bad, opened) = (
                task.error.clone().unwrap_or_else(|| task.detail.clone()),
                task.state != "done",
                task.state == "done"
                    && counts_in(&task.detail)
                        .is_some_and(|(applied, unchanged, _, _, _)| applied + unchanged > 0),
            );
            let line = if line.is_empty() {
                t(
                    "Greycard did not report a result for this preset.",
                    None,
                    None,
                )
            } else {
                line
            };
            ctl.running.borrow_mut().take();
            ctl.busy.set(false);
            ctl.finish(app, line, bad, opened);
        }
        // The engine keeps its last few tasks, and has let go of this one.
        None => {
            let newest = tasks.iter().map(|task| task.id).max();
            if newest.is_some_and(|newest| newest > task_id) {
                return;
            }
            ctl.running.borrow_mut().take();
            ctl.busy.set(false);
            ctl.finish(
                app,
                t(
                    "Greycard did not report a result for this preset.",
                    None,
                    None,
                ),
                true,
                false,
            );
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;

    fn mock() -> Arc<dyn EngineApi> {
        crate::bridge::mock::Mock::new(None, "review")
    }

    fn programs_with(cli: bool, ui: bool) -> FoundPrograms {
        let mut found = FoundPrograms::default();
        found.greycard.cli_found = cli;
        found.greycard.cli_version = "greycard 0.13.1".into();
        found.greycard.ui_found = ui;
        found
    }

    /// The sheet installed over Review, its engine attached, with no event
    /// loop: replies land only where a test hands them in.
    fn sheet() -> (App, Rc<GreycardPresetCtl>, Arc<dyn EngineApi>) {
        let app = window();
        let engine = mock();
        crate::job_board::set_rows(vec![conrod_view::types::Job {
            id: 1,
            ..Default::default()
        }]);
        let ctl = install(&app);
        attach(&ctl, engine.clone(), None);
        (app, ctl, engine)
    }

    /// The mock's store answer, after the mock has remembered a preset the
    /// way its own apply does when `remember` is true.
    fn listed_after_remembering(engine: &Arc<dyn EngineApi>) -> Value {
        engine
            .call(
                "greycard_apply_preset",
                json!({
                    "jobId": 1, "preset": "Warm Negative", "scope": "picked",
                    "includeEdited": false, "remember": true
                }),
            )
            .expect("the mock applies");
        engine
            .call("greycard_presets", json!({ "jobId": 1 }))
            .expect("the mock lists")
    }

    #[test]
    fn the_remembered_preset_is_chosen_and_marked() {
        let (app, ctl, engine) = sheet();
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 920.0));
        // Up first, with a layout pass so the raise's own read has started:
        // its reply is handed in below instead of waiting on the event loop.
        app.global::<Shell>().set_sheet_greycard_preset(true);
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(0.0, 0.0),
            });
        ctl.loaded(&app, Ok(listed_after_remembering(&engine)));
        let state = app.global::<GreycardPresetState>();
        let rows = state.get_presets();
        assert_eq!(rows.row_count(), 2);
        let remembered = rows.row_data(0).unwrap();
        assert_eq!(remembered.name, "Warm Negative");
        assert!(
            remembered.remembered && remembered.selected,
            "{remembered:?}"
        );
        assert_eq!(
            *ctl.selected.borrow(),
            "/mock/greycard/presets/warm-negative.gcp"
        );
        assert!(!state.get_load_error().is_empty() || state.get_can_apply());
        // The scopes carry the album's counts.
        let labels: Vec<String> = state
            .get_scope_labels()
            .iter()
            .map(|label| label.to_string())
            .collect();
        assert!(labels[0].starts_with("Suggested keepers ("), "{labels:?}");
        assert!(labels[1].starts_with("Hand picks ("), "{labels:?}");
        assert_eq!(state.get_scope(), "keepers");
        assert!(state.get_can_apply());
        assert!(!state.get_include_edited(), "edited photos stay protected");
        // The sheet as drawn carries the rows and the apply by their labels.
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(0.0, 0.0),
            });
        let drawn = |label: &str| {
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, label)
                .next()
                .is_some()
        };
        assert!(drawn("Warm Negative"), "the remembered preset is drawn");
        assert!(drawn("Apply preset"), "the apply button is drawn");
    }

    #[test]
    fn a_first_read_with_nothing_remembered_chooses_the_first_preset() {
        let (app, ctl, engine) = sheet();
        let value = engine
            .call("greycard_presets", json!({ "jobId": 1 }))
            .expect("the mock lists");
        ctl.loaded(&app, Ok(value));
        let state = app.global::<GreycardPresetState>();
        assert_eq!(
            *ctl.selected.borrow(),
            "/mock/greycard/presets/warm-negative.gcp"
        );
        assert!(state.get_presets().row_data(0).unwrap().selected);
    }

    #[test]
    fn an_empty_store_says_so_and_disables_the_apply() {
        let (app, ctl, _) = sheet();
        ctl.loaded(
            &app,
            Ok(json!({
                "store": "/tmp/store", "presets": [], "remembered": null,
                "pickedCount": 3, "keeperCount": 5
            })),
        );
        let state = app.global::<GreycardPresetState>();
        assert_eq!(state.get_presets().row_count(), 0);
        assert!(
            state.get_empty_line().contains("/tmp/store"),
            "{}",
            state.get_empty_line()
        );
        assert!(!state.get_can_apply());
        // A read that fails says why, in the engine's words.
        ctl.loaded(
            &app,
            Err(anyhow::anyhow!("The greycard command is not here")),
        );
        assert_eq!(state.get_load_error(), "The greycard command is not here");
        assert!(!state.get_can_apply());
    }

    #[test]
    fn the_edited_tick_starts_off_and_flips_only_when_pressed() {
        let (app, ctl, engine) = sheet();
        let value = engine
            .call("greycard_presets", json!({ "jobId": 1 }))
            .expect("the mock lists");
        ctl.loaded(&app, Ok(value));
        let state = app.global::<GreycardPresetState>();
        assert!(!state.get_include_edited());
        state.invoke_include_edited_toggled(true);
        assert!(state.get_include_edited());
    }

    #[test]
    fn an_apply_sends_the_preset_scope_ids_and_remember_true_once() {
        let (app, ctl, engine) = sheet();
        let value = engine
            .call("greycard_presets", json!({ "jobId": 1 }))
            .expect("the mock lists");
        ctl.loaded(&app, Ok(value));
        *ctl.selection.borrow_mut() = vec![11, 12];
        ctl.fill_scopes(&app.global::<GreycardPresetState>());
        let state = app.global::<GreycardPresetState>();
        assert!(
            state
                .get_scope_options()
                .iter()
                .any(|option| option.as_str() == "selected"),
            "the selection is a scope"
        );
        state.invoke_scope_picked("selected".into());
        assert_eq!(state.get_scope(), "selected");
        ctl.apply();
        let sent = ctl.last_apply.borrow().clone().expect("an apply went out");
        assert_eq!(sent.preset, "/mock/greycard/presets/warm-negative.gcp");
        assert_eq!(sent.scope, "selected");
        assert_eq!(sent.image_ids, vec![11, 12]);
        assert!(!sent.include_edited);
        assert!(ctl.busy.get());
        assert_eq!(
            state.get_last_command(),
            "apply:selected:/mock/greycard/presets/warm-negative.gcp:ids=11,12:edited=false:remember=true"
        );
        // A second press while it runs stacks nothing.
        ctl.apply();
        assert_eq!(
            ctl.last_apply.borrow().clone().unwrap(),
            sent,
            "no second apply while one runs"
        );
    }

    #[test]
    fn a_counted_answer_is_shown_exactly_and_failed_files_block_the_open() {
        let (app, ctl, _) = sheet();
        app.global::<Shell>().set_sheet_greycard_preset(true);
        programs::set(&app, programs_with(true, true));
        ctl.apply_landed(
            &app,
            Ok(json!({
                "preset": "Warm Negative", "applied": 3, "unchanged": 1,
                "skipped": 2, "failed": 1, "total": 7,
                "failures": [{ "path": "/p/a.CR3", "error": "corrupt sidecar" }]
            })),
        );
        let state = app.global::<GreycardPresetState>();
        assert_eq!(
            state.get_result_line(),
            "Preset \"Warm Negative\": 3 applied, 1 unchanged, 2 skipped (already edited), 1 failed of 7 files. /p/a.CR3: corrupt sidecar"
        );
        assert!(state.get_result_bad());
        assert!(!state.get_can_open(), "a failure is not a success to open");
        assert!(!ctl.busy.get());

        ctl.apply_landed(
            &app,
            Ok(json!({
                "preset": "Warm Negative", "applied": 2, "unchanged": 0,
                "skipped": 0, "failed": 0, "total": 2, "failures": []
            })),
        );
        assert!(!state.get_result_bad());
        assert!(state.get_can_open(), "applied photos may open in Greycard");
    }

    #[test]
    fn settle_shows_the_task_words_and_opens_only_on_a_task_that_applied() {
        let (app, ctl, _) = sheet();
        app.global::<Shell>().set_sheet_greycard_preset(true);
        programs::set(&app, programs_with(true, true));
        let state = app.global::<GreycardPresetState>();
        let tasks = |rows: Vec<(i32, &str, &str, &str)>| {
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
        };
        *ctl.running.borrow_mut() = Some(Running { task: 42 });
        ctl.busy.set(true);

        // Running: the task's detail is the status line.
        tasks(vec![(42, "running", "IMG_1.CR3", "")]);
        settle(&app);
        assert_eq!(state.get_status_line(), "IMG_1.CR3");
        assert!(ctl.busy.get());

        // Done, but every photo was skipped: reported as such, no open.
        let skipped = "Preset \"Warm Negative\": 0 applied, 0 unchanged, 3 skipped (already edited), 0 failed of 3 files";
        tasks(vec![(42, "done", skipped, "")]);
        settle(&app);
        assert_eq!(state.get_result_line(), skipped);
        assert!(!state.get_result_bad());
        assert!(!state.get_can_open(), "nothing applied: nothing to open");
        assert!(!ctl.busy.get());
        assert!(ctl.running.borrow().is_none());

        // Failed: the error words, first failed file included.
        *ctl.running.borrow_mut() = Some(Running { task: 43 });
        ctl.busy.set(true);
        let failed = "Preset \"Warm Negative\": 1 applied, 0 unchanged, 0 skipped (already edited), 1 failed of 2 files. /p/a.CR3: corrupt sidecar";
        tasks(vec![(43, "failed", "", failed)]);
        settle(&app);
        assert_eq!(state.get_result_line(), failed);
        assert!(state.get_result_bad());
        assert!(!state.get_can_open());

        // Done with photos applied: the open is offered.
        *ctl.running.borrow_mut() = Some(Running { task: 44 });
        ctl.busy.set(true);
        let done = "Preset \"Warm Negative\": 2 applied, 1 unchanged, 0 skipped (already edited), 0 failed of 3 files";
        tasks(vec![(44, "done", done, "")]);
        settle(&app);
        assert_eq!(state.get_result_line(), done);
        assert!(state.get_can_open());
    }

    #[test]
    fn the_counts_line_parses_the_engine_summary() {
        assert_eq!(
            counts_in(
                "Preset \"Warm Negative\": 3 applied, 1 unchanged, 2 skipped (already edited), 1 failed of 7 files"
            ),
            Some((3, 1, 2, 1, 7))
        );
        assert_eq!(counts_in("Applying preset \"Warm Negative\""), None);
    }
}
