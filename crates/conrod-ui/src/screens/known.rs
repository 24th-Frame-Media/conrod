//! The Known vehicles page's controller (`--page known`), split lane L50a.
//!
//! The page is the cross-album registry as an editable table: every cell saves
//! on blur, a plate that collides with another row opens the merge dialog, and
//! the head's four actions import a CSV, export one, rebuild the registry from
//! the albums' detections, or empty it. React's `screens/Known.tsx` is the
//! behaviour reference; the rules themselves (normalisation, search, conflicts,
//! the merge seed and delete plan) live in `conrod_view::known`, and this file
//! keeps the drafts and talks to the engine.
//!
//! The CSV dialogs are the Tauri ones React used (a hidden file input and a
//! Blob download). They are not engine commands: the bridge opens `rfd` on the
//! command pool (`import_known_file` / `export_known_file`) and runs the
//! engine's own `import_known` / `export_known` behind it.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{json, Value};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use conrod_view::i18n::t;
use conrod_view::known::{self as catalog, field_label, KnownVehicle, MergePlan};

use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::models::kept_by;
use crate::{App, KnownRow, KnownState, MergeField, Shell};

/// The merge dialog's two cars and the record being built from them.
#[derive(Clone)]
struct DraftMerge {
    a: KnownVehicle,
    b: KnownVehicle,
    merged: KnownVehicle,
}

/// What the page keeps between events.
struct Page {
    rows: Vec<KnownVehicle>,
    search: String,
    /// The picked plates in the order they were ticked, as React's `Set` is.
    selected: Vec<String>,
    /// The car the banner is picking from (`mergingFrom`).
    merging_from: Option<KnownVehicle>,
    /// The open merge dialog.
    merge: Option<DraftMerge>,
    /// The dialog is waiting for the engine.
    submitting: bool,
    /// The add form and the draft it edits.
    add_open: bool,
    draft: KnownVehicle,
    /// The remove-all confirm is up.
    confirm_remove_all: bool,
}

thread_local! {
    /// The one Known page a window has, for a command pool reply that lands on
    /// the loop with no `Rc` of its own to use.
    static INSTALLED: RefCell<Option<Rc<KnownCtl>>> = const { RefCell::new(None) };
}

fn installed() -> Option<Rc<KnownCtl>> {
    INSTALLED.with(|slot| slot.borrow().clone())
}

/// The page and the engine when one is open.
struct KnownCtl {
    app: slint::Weak<App>,
    exec: Option<Exec>,
    page: RefCell<Page>,
}

/// Install the page. `sample` seeds the browser mock's six cars when the
/// engine has none: only a `--mock` run asks for it.
pub fn install(app: &App, engine: Option<Arc<dyn EngineApi>>, sample: bool) {
    install_with(app, engine, sample, false);
}

/// [`install`] for a running window: the registry is asked for on the pool
/// and lands when it answers, so opening the app never waits on it.
pub fn install_deferred(app: &App, engine: Option<Arc<dyn EngineApi>>, sample: bool) {
    install_with(app, engine, sample, true);
}

fn install_with(app: &App, engine: Option<Arc<dyn EngineApi>>, sample: bool, deferred: bool) {
    let mut rows = if deferred {
        Vec::new()
    } else {
        engine
            .as_ref()
            .and_then(|engine| engine.call("known", json!({})).ok())
            .map(|value| vehicles_from(&value))
            .unwrap_or_default()
    };
    if rows.is_empty() && sample && !deferred {
        rows = vehicles_from(&Value::Array(crate::bridge::mock::mock_known()));
    }
    KnownCtl::sort(&mut rows);
    let ctl = Rc::new(KnownCtl {
        app: app.as_weak(),
        exec: engine.map(Exec::new),
        page: RefCell::new(Page {
            rows,
            search: String::new(),
            selected: Vec::new(),
            merging_from: None,
            merge: None,
            submitting: false,
            add_open: false,
            draft: KnownVehicle::default(),
            confirm_remove_all: false,
        }),
    });
    INSTALLED.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));
    KnownCtl::wire(&ctl);
    ctl.sync();
    if deferred {
        ctl.reload(app);
    }
}

impl KnownCtl {
    /// Push the state into the window's globals: every string and every row.
    fn sync(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let page = self.page.borrow();
        let state = app.global::<KnownState>();
        let total = page.rows.len();
        let shown = catalog::search_rows(&page.rows, &page.search);

        let rows: Vec<KnownRow> = shown
            .iter()
            .enumerate()
            .map(|(index, row)| KnownRow {
                plate: row.plate.clone().into(),
                make: row.make.clone().into(),
                model: row.model.clone().into(),
                colour: row.colour.clone().into(),
                team: row.team.clone().into(),
                race_number: row.race_number.clone().into(),
                driver: row.driver.clone().into(),
                country: row.country.clone().into(),
                selected: page
                    .selected
                    .iter()
                    .any(|plate| catalog::same_plate(plate, &row.plate)),
                merging_source: page
                    .merging_from
                    .as_ref()
                    .is_some_and(|car| catalog::same_plate(&car.plate, &row.plate)),
                zebra: index % 2 == 1,
            })
            .collect();
        // A row stays while the same cars stand in the same order: saving one
        // cell must not take the next one from under the keys.
        state.set_rows(kept_by(state.get_rows(), rows, |row| row.plate.clone(), |_, _| {}));
        state.set_total(total as i32);
        state.set_shown(shown.len() as i32);
        let (count, rest) = catalog::count_parts(shown.len(), total);
        state.set_shown_count(count.into());
        state.set_count_rest(rest.into());
        state.set_count_title(catalog::count_title(total).into());

        state.set_selected(page.selected.len() as i32);
        state.set_clear_label(
            if page.selected.is_empty() {
                String::new()
            } else {
                format!(
                    "{}{})",
                    t("Clear selection (", None, None),
                    page.selected.len()
                )
            }
            .into(),
        );
        state.set_merging(page.merging_from.is_some());
        state.set_merge_banner(
            page.merging_from
                .as_ref()
                .map(|car| catalog::merge_banner(&car.plate))
                .unwrap_or_default()
                .into(),
        );

        state.set_add_open(page.add_open);
        state.set_can_add(!page.draft.plate.trim().is_empty());
        state.set_draft_plate(page.draft.plate.clone().into());
        state.set_draft_make(page.draft.make.clone().into());
        state.set_draft_model(page.draft.model.clone().into());
        state.set_draft_colour(page.draft.colour.clone().into());
        state.set_draft_team(page.draft.team.clone().into());
        state.set_draft_race_number(page.draft.race_number.clone().into());
        state.set_draft_driver(page.draft.driver.clone().into());
        state.set_draft_country(page.draft.country.clone().into());

        let opening = !state.get_merge_open();
        state.set_merge_open(page.merge.is_some());
        if let Some(draft) = &page.merge {
            state
                .set_merge_subtitle(catalog::merge_subtitle(&draft.a.plate, &draft.b.plate).into());
            // The rows hold what is typed until the dialog closes.
            if opening {
                state.set_merge_fields(model(merge_fields(draft)));
            }
            state.set_merge_confirm(
                catalog::merge_button(&draft.merged.plate, page.submitting).into(),
            );
            state.set_merge_can_confirm(
                catalog::merge_can_confirm(&draft.merged) && !page.submitting,
            );
            state.set_merge_submitting(page.submitting);
        }

        state.set_confirm_open(page.confirm_remove_all);
        state.set_confirm_title(catalog::remove_all_title().into());
        state.set_confirm_action(catalog::remove_all_action(total).into());
        state.set_confirm_text(catalog::remove_all_body().into());
    }

    /// The row a plate names, whatever its case.
    fn row(&self, plate: &str) -> Option<KnownVehicle> {
        self.page
            .borrow()
            .rows
            .iter()
            .find(|row| catalog::same_plate(&row.plate, plate))
            .cloned()
    }

    /// By plate, as the engine orders them: a row that is saved stays where it is.
    fn sort(rows: &mut [KnownVehicle]) {
        rows.sort_by(|left, right| left.plate.to_uppercase().cmp(&right.plate.to_uppercase()));
    }

    /// Drop the selection and the banner when their plates are gone.
    fn prune(page: &mut Page) {
        page.selected.retain(|plate| {
            page.rows
                .iter()
                .any(|row| catalog::same_plate(&row.plate, plate))
        });
        if let Some(from) = &page.merging_from {
            if !page
                .rows
                .iter()
                .any(|row| catalog::same_plate(&row.plate, &from.plate))
            {
                page.merging_from = None;
            }
        }
    }

    /// Ask the engine for the registry again and adopt its answer.
    fn reload(&self, app: &App) {
        let Some(exec) = &self.exec else {
            return;
        };
        exec.call(app, "known", json!({}), |app, reply| {
            let Ok(value) = reply else { return };
            if let Some(ctl) = installed() {
                ctl.adopt(&app, vehicles_from(&value));
            }
        });
    }

    fn adopt(&self, _app: &App, mut rows: Vec<KnownVehicle>) {
        Self::sort(&mut rows);
        {
            let mut page = self.page.borrow_mut();
            page.rows = rows;
            Self::prune(&mut page);
        }
        self.sync();
    }

    // ── saving one row ──────────────────────────────────────────────

    /// Save one record: the page applies it at once and the engine is asked
    /// behind it, then the registry is reloaded (`Known.tsx:178-182`). A
    /// renamed plate deletes the old key (`:222`).
    fn save_vehicle(&self, vehicle: KnownVehicle, old: Option<String>, toast: Option<String>) {
        {
            let mut page = self.page.borrow_mut();
            if let Some(old) = &old {
                page.rows
                    .retain(|row| !catalog::same_plate(&row.plate, old));
            }
            page.rows
                .retain(|row| !catalog::same_plate(&row.plate, &vehicle.plate));
            page.rows.push(vehicle.clone());
            Self::sort(&mut page.rows);
            Self::prune(&mut page);
        }
        self.sync();
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if let Some(words) = toast {
            crate::toast(&app, &words, false);
        }
        if let Some(exec) = &self.exec {
            let payload = vehicle.to_json(old.as_deref());
            exec.call(&app, "save_known", payload, |app, _reply| {
                if let Some(ctl) = installed() {
                    ctl.reload(&app);
                }
            });
        }
    }

    /// Remove one row and its selection (`Known.tsx:184-189`).
    fn remove(&self, plate: &str) {
        {
            let mut page = self.page.borrow_mut();
            page.rows
                .retain(|row| !catalog::same_plate(&row.plate, plate));
            Self::prune(&mut page);
        }
        self.sync();
        let Some(app) = self.app.upgrade() else {
            return;
        };
        crate::toast(&app, &catalog::removed_toast(plate), false);
        if let Some(exec) = &self.exec {
            exec.call(
                &app,
                "delete_known",
                json!({ "plate": plate }),
                |app, _reply| {
                    if let Some(ctl) = installed() {
                        ctl.reload(&app);
                    }
                },
            );
        }
    }

    /// A table cell committed: Enter or the field losing focus
    /// (`Known.tsx:209-224,433-444`).
    fn commit_cell(&self, plate: &str, key: &str, words: &str) {
        let Some(vehicle) = self.row(plate) else {
            return;
        };
        if key == "plate" {
            let new = catalog::normalise_plate(words);
            if new.is_empty() || new == vehicle.plate.to_uppercase() {
                return;
            }
            let conflict = {
                let page = self.page.borrow();
                catalog::plate_conflict(&page.rows, &new, &vehicle.plate).cloned()
            };
            if let Some(conflict) = conflict {
                self.open_merge(vehicle, conflict);
                return;
            }
            let mut updated = vehicle.clone();
            updated.plate = new.clone();
            self.save_vehicle(
                updated,
                Some(vehicle.plate.clone()),
                Some(catalog::updated_plate_toast(&new)),
            );
            return;
        }
        let mut updated = vehicle;
        updated.set(key, words);
        self.save_vehicle(updated, None, None);
    }

    // ── the add form ────────────────────────────────────────────────

    /// Add: a new plate is saved; a plate already in the registry opens the
    /// merge dialog with the draft as the second car (`Known.tsx:191-207`).
    fn add(&self) {
        let (clean, existing, draft) = {
            let page = self.page.borrow();
            let clean = catalog::normalise_plate(&page.draft.plate);
            let existing = catalog::existing_for_plate(&page.rows, &clean).cloned();
            (clean, existing, page.draft.clone())
        };
        if clean.is_empty() {
            return;
        }
        if let Some(existing) = existing {
            let mut second = draft;
            second.plate = clean;
            {
                let mut page = self.page.borrow_mut();
                page.draft = KnownVehicle::default();
            }
            self.open_merge(existing, second);
            return;
        }
        let mut vehicle = draft;
        vehicle.plate = clean.clone();
        {
            let mut page = self.page.borrow_mut();
            page.draft = KnownVehicle::default();
            page.add_open = false;
        }
        self.save_vehicle(vehicle, None, Some(catalog::saved_toast(&clean)));
    }

    // ── the merge dialog ────────────────────────────────────────────

    /// Open the dialog on two cars, seeded A then B (`Known.tsx:65-71`).
    fn open_merge(&self, a: KnownVehicle, b: KnownVehicle) {
        let merged = catalog::merge_seed(&a, &b);
        {
            let mut page = self.page.borrow_mut();
            page.merge = Some(DraftMerge { a, b, merged });
            page.submitting = false;
        }
        self.sync();
    }

    /// The dialog's primary (`Known.tsx:246-268`): save the merged record,
    /// delete the old plates that are not its target, toast and close.
    fn execute_merge(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let (a, b, mut merged) = {
            let page = self.page.borrow();
            let Some(draft) = &page.merge else { return };
            if !catalog::merge_can_confirm(&draft.merged) {
                return;
            }
            (draft.a.clone(), draft.b.clone(), draft.merged.clone())
        };
        let MergePlan { target, deletes } = catalog::plan_merge(&a, &b, &merged);
        merged.plate = target.clone();
        {
            let mut page = self.page.borrow_mut();
            // The page shows the merge at once; the engine's answer is the
            // truth and replaces it when it lands.
            page.rows.retain(|row| {
                !catalog::same_plate(&row.plate, &a.plate)
                    && !catalog::same_plate(&row.plate, &b.plate)
            });
            page.rows.push(KnownVehicle {
                plate: target.clone(),
                ..merged.clone()
            });
            Self::sort(&mut page.rows);
            page.submitting = true;
            page.selected.clear();
        }
        self.sync();
        let words = catalog::merged_toast(&a.plate, &b.plate, &target);
        self.merge_save(&app, merged, deletes, words);
    }

    fn merge_save(&self, app: &App, merged: KnownVehicle, deletes: Vec<String>, words: String) {
        if let Some(exec) = &self.exec {
            exec.call(
                app,
                "save_known",
                merged.to_json(None),
                move |app, _reply| {
                    if let Some(ctl) = installed() {
                        ctl.merge_delete(&app, deletes.clone(), 0, words.clone());
                    }
                },
            );
            return;
        }
        self.finish_merge(app, &words);
    }

    fn merge_delete(&self, app: &App, deletes: Vec<String>, at: usize, words: String) {
        if let Some(exec) = &self.exec {
            if let Some(plate) = deletes.get(at).cloned() {
                let next = at + 1;
                let rest = deletes.clone();
                let words = words.clone();
                exec.call(
                    app,
                    "delete_known",
                    json!({ "plate": plate }),
                    move |app, _reply| {
                        if let Some(ctl) = installed() {
                            ctl.merge_delete(&app, rest.clone(), next, words.clone());
                        }
                    },
                );
                return;
            }
        }
        self.finish_merge(app, &words);
    }

    fn finish_merge(&self, app: &App, words: &str) {
        {
            let mut page = self.page.borrow_mut();
            page.merge = None;
            page.merging_from = None;
            page.submitting = false;
        }
        self.sync();
        crate::toast(app, words, false);
        self.reload(app);
    }

    // ── the head's actions ──────────────────────────────────────────

    /// Import CSV: the bridge's file dialog and the engine's `import_known`
    /// (`Known.tsx:286-296`).
    fn import(&self) {
        self.note("import_known_file");
        let (Some(exec), Some(app)) = (&self.exec, self.app.upgrade()) else {
            return;
        };
        exec.call(&app, "import_known_file", json!({}), |app, reply| {
            let Ok(value) = reply else { return };
            if value.is_null() {
                return;
            }
            let written = value
                .get("written")
                .and_then(Value::as_u64)
                .unwrap_or_default() as usize;
            if let Some(ctl) = installed() {
                crate::toast(&app, &catalog::imported_toast(written), false);
                ctl.reload(&app);
            }
        });
    }

    /// Export: the engine's CSV behind the bridge's save dialog
    /// (`Known.tsx:297-311`).
    fn export(&self) {
        self.note("export_known_file");
        let (Some(exec), Some(app)) = (&self.exec, self.app.upgrade()) else {
            return;
        };
        exec.call(&app, "export_known_file", json!({}), |_app, _reply| {});
    }

    /// Rebuild from albums: `seed_known` over every album (`Known.tsx:312-322`).
    fn rebuild(&self) {
        self.note("seed_known");
        let (Some(exec), Some(app)) = (&self.exec, self.app.upgrade()) else {
            return;
        };
        exec.call(&app, "seed_known", json!({}), |app, reply| {
            let Ok(value) = reply else { return };
            let written = value
                .get("written")
                .and_then(Value::as_u64)
                .unwrap_or_default() as usize;
            if let Some(ctl) = installed() {
                crate::toast(&app, &catalog::rebuilt_toast(written), false);
                ctl.reload(&app);
            }
        });
    }

    /// Remove all: the confirm's yes (`Known.tsx:503-522`).
    fn remove_all(&self, yes: bool) {
        if !yes {
            self.page.borrow_mut().confirm_remove_all = false;
            self.sync();
            return;
        }
        let removed = {
            let mut page = self.page.borrow_mut();
            let removed = page.rows.len();
            page.rows.clear();
            page.selected.clear();
            page.merging_from = None;
            page.confirm_remove_all = false;
            removed
        };
        self.sync();
        let Some(app) = self.app.upgrade() else {
            return;
        };
        crate::toast(&app, &catalog::removed_all_toast(removed), false);
        if let Some(exec) = &self.exec {
            exec.call(&app, "delete_all_known", json!({}), |_app, _reply| {});
        }
    }

    fn note(&self, command: &str) {
        if let Some(app) = self.app.upgrade() {
            app.global::<KnownState>()
                .set_last_command(command.to_string().into());
        }
    }

    // ── wiring ─────────────────────────────────────────────────────

    fn wire(ctl: &Rc<KnownCtl>) {
        let app = ctl.app.upgrade().expect("the window is open");
        let state = app.global::<KnownState>();

        {
            let ctl = ctl.clone();
            state.on_back(move || {
                if let Some(app) = ctl.app.upgrade() {
                    app.global::<Shell>().invoke_set_page("settings".into());
                }
            });
        }
        {
            let ctl = ctl.clone();
            state.on_search_edited(move |words| {
                ctl.page.borrow_mut().search = words.to_string();
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_select_row(move |plate| {
                {
                    let mut page = ctl.page.borrow_mut();
                    if let Some(at) = page
                        .selected
                        .iter()
                        .position(|picked| catalog::same_plate(picked, &plate))
                    {
                        page.selected.remove(at);
                    } else {
                        page.selected.push(plate.to_string());
                    }
                }
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_merge_start(move |plate| {
                let car = ctl.row(&plate);
                {
                    let mut page = ctl.page.borrow_mut();
                    page.merging_from = car;
                }
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_merge_with(move |plate| {
                let from = ctl.page.borrow().merging_from.clone();
                let other = ctl.row(&plate);
                if let (Some(from), Some(other)) = (from, other) {
                    ctl.open_merge(from, other);
                }
            });
        }
        {
            let ctl = ctl.clone();
            state.on_cancel_merging(move || {
                ctl.page.borrow_mut().merging_from = None;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_merge_selected(move || {
                let plates = ctl.page.borrow().selected.clone();
                if plates.len() != 2 {
                    return;
                }
                let (Some(a), Some(b)) = (ctl.row(&plates[0]), ctl.row(&plates[1])) else {
                    return;
                };
                ctl.page.borrow_mut().selected.clear();
                ctl.open_merge(a, b);
            });
        }
        {
            let ctl = ctl.clone();
            state.on_clear_selection(move || {
                ctl.page.borrow_mut().selected.clear();
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_remove_row(move |plate| ctl.remove(&plate));
        }
        {
            let ctl = ctl.clone();
            state.on_add_toggled(move || {
                {
                    let mut page = ctl.page.borrow_mut();
                    page.add_open = !page.add_open;
                }
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_add_cancelled(move || {
                {
                    let mut page = ctl.page.borrow_mut();
                    page.add_open = false;
                    page.draft = KnownVehicle::default();
                }
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_draft_edited(move |key, words| {
                ctl.page
                    .borrow_mut()
                    .draft
                    .set(key.as_str(), words.as_str());
                if let Some(app) = ctl.app.upgrade() {
                    app.global::<KnownState>()
                        .set_can_add(!ctl.page.borrow().draft.plate.trim().is_empty());
                }
            });
        }
        {
            let ctl = ctl.clone();
            state.on_add_submitted(move || ctl.add());
        }
        {
            let ctl = ctl.clone();
            state.on_cell_committed(move |plate, key, words| ctl.commit_cell(&plate, &key, &words));
        }
        {
            let ctl = ctl.clone();
            state.on_import_asked(move || ctl.import());
        }
        {
            let ctl = ctl.clone();
            state.on_export_asked(move || ctl.export());
        }
        {
            let ctl = ctl.clone();
            state.on_rebuild_asked(move || ctl.rebuild());
        }
        {
            let ctl = ctl.clone();
            state.on_remove_all_asked(move || {
                ctl.page.borrow_mut().confirm_remove_all = true;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_merge_field_edited(move |key, words| {
                {
                    let mut page = ctl.page.borrow_mut();
                    let Some(draft) = page.merge.as_mut() else {
                        return;
                    };
                    draft.merged.set(key.as_str(), words.as_str());
                }
                if let Some(app) = ctl.app.upgrade() {
                    let page = ctl.page.borrow();
                    let Some(draft) = page.merge.as_ref() else {
                        return;
                    };
                    let state = app.global::<KnownState>();
                    state.set_merge_confirm(
                        catalog::merge_button(&draft.merged.plate, page.submitting).into(),
                    );
                    state.set_merge_can_confirm(
                        catalog::merge_can_confirm(&draft.merged) && !page.submitting,
                    );
                }
            });
        }
        {
            let ctl = ctl.clone();
            state.on_merge_cancelled(move || {
                {
                    let mut page = ctl.page.borrow_mut();
                    page.merge = None;
                    page.submitting = false;
                    page.merging_from = None;
                }
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_merge_submitted(move || ctl.execute_merge());
        }
        {
            let ctl = ctl.clone();
            state.on_remove_all_answered(move |yes| ctl.remove_all(yes));
        }
        {
            let weak = ctl.app.clone();
            state.on_stepped(move |dir| {
                let Some(app) = weak.upgrade() else {
                    return;
                };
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
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn vehicles_from(value: &Value) -> Vec<KnownVehicle> {
    value
        .as_array()
        .map(|rows| rows.iter().map(KnownVehicle::from_json).collect())
        .unwrap_or_default()
}

fn merge_fields(draft: &DraftMerge) -> Vec<MergeField> {
    catalog::ALL_FIELDS
        .iter()
        .map(|key| MergeField {
            key: (*key).into(),
            label: field_label(key).into(),
            a: draft.a.get(key).into(),
            b: draft.b.get(key).into(),
            a_title: catalog::choice_title(&draft.a.plate, draft.a.get(key)).into(),
            b_title: catalog::choice_title(&draft.b.plate, draft.b.get(key)).into(),
            current: draft.merged.get(key).into(),
            placeholder: catalog::merge_placeholder(key).into(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use crate::AppState;
    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize, Model};

    /// The page, shown, with the mock's six cars or nothing.
    fn page(sample: bool) -> App {
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("known".into());
        install(&app, None, sample);
        settle(&app);
        app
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

    /// The row a plate names, however the table has sorted it.
    fn row(app: &App, plate: &str) -> KnownRow {
        let rows = app.global::<KnownState>().get_rows();
        (0..rows.row_count())
            .filter_map(|index| rows.row_data(index))
            .find(|row| row.plate == plate)
            .unwrap_or_else(|| panic!("no row for {plate}"))
    }

    /// The last note at the window's foot.
    fn last_toast(app: &App) -> String {
        let shell = app.global::<Shell>();
        let toasts = shell.get_toasts();
        toasts
            .iter()
            .last()
            .map(|note| note.text.to_string())
            .unwrap_or_default()
    }

    /// Every control the page draws is named for a screen reader: the head's
    /// actions, the search, the table's checkboxes and rows, the add form.
    #[test]
    fn every_control_on_the_page_is_named() {
        let app = page(true);
        assert!(at(&app, "← Back to settings").is_some());
        for label in [
            "Import CSV",
            "Export",
            "Rebuild from albums",
            "Remove all",
            "Search vehicles",
            "+ Add vehicle",
            "Merge",
            "Remove",
            "Select TSM17",
            "Plate TSM17",
            "Make of TSM17",
            "Country of TSM17",
        ] {
            assert!(at(&app, label).is_some(), "no control named {label}");
        }

        click_label(&app, "+ Add vehicle");
        for label in [
            "Plate",
            "Make",
            "Model",
            "Colour",
            "Team",
            "Race number",
            "Driver",
            "Country",
            "Add",
            "Cancel",
        ] {
            assert!(
                at(&app, label).is_some(),
                "no add-form control named {label}"
            );
        }
    }

    /// The page opens on the mock registry, six cars by plate, with the odd
    /// rows' banding.
    #[test]
    fn the_table_lists_the_registry() {
        let app = page(true);
        let state = app.global::<KnownState>();
        assert_eq!(state.get_total(), 6);
        assert_eq!(state.get_shown(), 6);
        assert_eq!(state.get_shown_count(), "6");
        assert_eq!(state.get_count_rest(), "of 6 vehicles");
        assert_eq!(state.get_count_title(), "6 known vehicles");
        assert_eq!(row(&app, "TSM17").make.as_str(), "Ford");
        assert_eq!(row(&app, "TSM17").team.as_str(), "Trackside Motorsport");
        let plates: Vec<String> =
            state.get_rows().iter().map(|row| row.plate.to_string()).collect();
        assert_eq!(plates, ["APX88", "CLB5", "G23911", "NRT7", "PRV23", "TSM17"]);
        assert!(!row(&app, "APX88").zebra);
        assert!(row(&app, "TSM17").zebra);
    }

    /// `Known.tsx:344-351`: typing in the search narrows the rows, and the
    /// count still says how many the registry holds.
    #[test]
    fn the_search_narrows_the_rows() {
        let app = page(true);
        click_label(&app, "Search vehicles");
        type_words(&app, "camaro");
        let state = app.global::<KnownState>();
        assert_eq!(state.get_shown(), 1);
        assert_eq!(state.get_shown_count(), "1");
        assert_eq!(state.get_count_rest(), "of 6 vehicles");
        assert_eq!(state.get_rows().row_data(0).unwrap().plate, "APX88");

        state.invoke_search_edited("".into());
        assert_eq!(state.get_shown(), 6);
    }

    /// `Known.tsx:226-244,355-364`: one tick offers Clear selection, two offer
    /// the merge, and the merge opens on the two cars.
    #[test]
    fn two_ticked_rows_open_the_merge_dialog() {
        let app = page(true);
        let state = app.global::<KnownState>();
        state.invoke_select_row("TSM17".into());
        assert_eq!(state.get_selected(), 1);
        assert_eq!(state.get_clear_label(), "Clear selection (1)");
        assert!(at(&app, "Clear selection (1)").is_some());

        state.invoke_select_row("APX88".into());
        assert_eq!(state.get_selected(), 2);
        assert!(at(&app, "Merge 2 selected vehicles…").is_some());

        click_label(&app, "Merge 2 selected vehicles…");
        assert!(state.get_merge_open());
        assert_eq!(
            state.get_merge_subtitle(),
            "Merging TSM17 and APX88. Pick which values to keep or edit them directly."
        );
        let fields = state.get_merge_fields();
        assert_eq!(fields.row_count(), 8);
        assert_eq!(fields.row_data(0).unwrap().key.as_str(), "plate");
        assert_eq!(fields.row_data(0).unwrap().current.as_str(), "TSM17");
        assert_eq!(fields.row_data(1).unwrap().label.as_str(), "Make");
        assert_eq!(fields.row_data(1).unwrap().current.as_str(), "Ford");
        assert_eq!(
            fields.row_data(1).unwrap().a_title.as_str(),
            "Keep TSM17’s value"
        );
    }

    /// `Known.tsx:73-87,246-268`: the B choice replaces the merged plate,
    /// renames the primary, and the merge saves one row and deletes the other.
    #[test]
    fn a_merge_through_the_dialog_leaves_one_row() {
        let app = page(true);
        let state = app.global::<KnownState>();
        state.invoke_select_row("TSM17".into());
        state.invoke_select_row("APX88".into());
        state.invoke_merge_selected();
        assert!(state.get_merge_open());
        assert_eq!(state.get_merge_confirm(), "Merge into TSM17");

        click_label(&app, "Keep APX88’s value");
        assert_eq!(state.get_merge_confirm(), "Merge into APX88");

        click_label(&app, "Merge into APX88");
        assert!(!state.get_merge_open());
        assert_eq!(state.get_total(), 5);
        let merged = row(&app, "APX88");
        // The dialog opens on A's values, so the surviving row is TSM17's car
        // under APX88's plate.
        assert_eq!(merged.make.as_str(), "Ford");
        assert_eq!(merged.model.as_str(), "Mustang GT");
        assert_eq!(last_toast(&app), "Merged TSM17 and APX88 into APX88");
    }

    /// `Known.tsx:191-207`: a new plate is saved and the form closes; a plate
    /// already in the registry opens the merge with the draft as the second
    /// car.
    #[test]
    fn the_add_form_saves_a_new_plate_and_merges_a_known_one() {
        let app = page(true);
        let state = app.global::<KnownState>();
        click_label(&app, "+ Add vehicle");
        assert!(state.get_add_open());
        click_label(&app, "Plate");
        type_words(&app, "new1");
        assert_eq!(state.get_draft_plate(), "new1");
        assert!(state.get_can_add());
        click_label(&app, "Add");
        assert_eq!(state.get_total(), 7);
        assert!(!state.get_add_open());
        assert_eq!(row(&app, "NEW1").plate.as_str(), "NEW1");
        assert_eq!(last_toast(&app), "NEW1 saved");

        click_label(&app, "+ Add vehicle");
        click_label(&app, "Plate");
        type_words(&app, "tsm17");
        click_label(&app, "Add");
        assert!(state.get_merge_open());
        assert_eq!(
            state.get_merge_subtitle(),
            "Merging TSM17 and TSM17. Pick which values to keep or edit them directly."
        );
    }

    /// `Known.tsx:209-224`: editing a plate onto another row opens the merge
    /// instead of overwriting it; the merge's cars are the edited row and the
    /// row it collided with.
    #[test]
    fn a_plate_edit_onto_another_row_opens_the_merge() {
        let app = page(true);
        let state = app.global::<KnownState>();
        state.invoke_cell_committed("TSM17".into(), "plate".into(), "apx88".into());
        assert!(state.get_merge_open());
        assert_eq!(
            state.get_merge_subtitle(),
            "Merging TSM17 and APX88. Pick which values to keep or edit them directly."
        );
        assert_eq!(
            state.get_merge_fields().row_data(0).unwrap().current,
            "TSM17"
        );
    }

    /// A cell save keeps a race number's letters (`C151`, `103F`): the field
    /// is free text, never a number (`Known.tsx:438-444`).
    #[test]
    fn a_cell_save_keeps_the_letters_in_a_race_number() {
        let app = page(true);
        let state = app.global::<KnownState>();
        state.invoke_cell_committed("TSM17".into(), "race_number".into(), "C151".into());
        assert_eq!(row(&app, "TSM17").race_number.as_str(), "C151");
        state.invoke_cell_committed("TSM17".into(), "race_number".into(), "103F".into());
        assert_eq!(row(&app, "TSM17").race_number.as_str(), "103F");
        assert_eq!(state.get_total(), 6);
    }

    /// `Known.tsx:468-476`: the row's × removes it and says so.
    #[test]
    fn the_remove_button_drops_a_row() {
        let app = page(true);
        let state = app.global::<KnownState>();
        state.invoke_remove_row("CLB5".into());
        assert_eq!(state.get_total(), 5);
        assert_eq!(last_toast(&app), "CLB5 removed");
        assert!(state
            .get_rows()
            .iter()
            .all(|row| row.plate.as_str() != "CLB5"));
    }

    /// `Known.tsx:503-522`: Remove all asks first, with the count in the
    /// action, then empties the registry and shows the empty state.
    #[test]
    fn remove_all_asks_and_then_empties_the_registry() {
        let app = page(true);
        let state = app.global::<KnownState>();
        click_label(&app, "Remove all");
        assert!(state.get_confirm_open());
        assert_eq!(state.get_confirm_title(), "Remove all known vehicles?");
        assert_eq!(state.get_confirm_action(), "Remove 6 vehicles");
        assert!(state
            .get_confirm_text()
            .starts_with("This clears the reusable vehicle registry."));
        assert!(state.get_confirm_text().contains(
            "This cannot be undone. You can rebuild the registry from your albums later."
        ));

        click_label(&app, "Remove 6 vehicles");
        assert!(!state.get_confirm_open());
        assert_eq!(state.get_total(), 0);
        assert_eq!(last_toast(&app), "6 known vehicles removed");
        assert!(at(&app, "No known vehicles yet").is_some());
        assert!(at(&app, "Remove all").is_some());
    }

    /// An empty registry: the empty state, and Remove all cannot be pressed
    /// (`Known.tsx:323-329,482-486`).
    #[test]
    fn an_empty_registry_offers_the_empty_state() {
        let app = page(false);
        let state = app.global::<KnownState>();
        assert_eq!(state.get_total(), 0);
        assert!(at(&app, "No known vehicles yet").is_some());
        assert_eq!(state.get_count_title(), "0 known vehicles");
        let remove =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Remove all")
                .next()
                .expect("the remove-all button");
        assert_eq!(remove.accessible_enabled(), Some(false));
    }

    /// The head's CSV and rebuild buttons send the bridge's commands; the
    /// page records what it asked for (`Known.tsx:286-322`).
    #[test]
    fn the_head_actions_ask_the_bridge() {
        let app = page(true);
        let state = app.global::<KnownState>();
        click_label(&app, "Import CSV");
        assert_eq!(state.get_last_command(), "import_known_file");
        click_label(&app, "Export");
        assert_eq!(state.get_last_command(), "export_known_file");
        click_label(&app, "Rebuild from albums");
        assert_eq!(state.get_last_command(), "seed_known");
    }

    #[test]
    fn saving_one_cell_leaves_the_next_one_with_the_keys() {
        let app = page(true);
        click_label(&app, "Make of TSM17");
        type_words(&app, "x");
        click_label(&app, "Model of TSM17");
        assert!(row(&app, "TSM17").make.contains('x'), "saved as the keys left it");
        assert!(app.global::<crate::Keys>().get_typing(), "the next field has the keys");
        type_words(&app, "yz");
        click_label(&app, "Search vehicles");
        assert!(row(&app, "TSM17").model.contains("yz"));
    }

    #[test]
    fn a_plate_that_is_taken_opens_the_merge_and_the_cell_goes_back() {
        use slint::platform::Key;
        let app = page(true);
        click_label(&app, "Plate TSM17");
        let control = SharedString::from(Key::Control);
        app.window().dispatch_event(WindowEvent::KeyPressed { text: control.clone() });
        type_words(&app, "a");
        app.window().dispatch_event(WindowEvent::KeyReleased { text: control });
        type_words(&app, "APX88");
        let enter = SharedString::from(Key::Return);
        app.window().dispatch_event(WindowEvent::KeyPressed { text: enter });
        settle(&app);
        assert!(app.global::<KnownState>().get_merge_open());
        app.global::<KnownState>().invoke_merge_cancelled();
        settle(&app);
        let cell =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Plate TSM17")
                .next()
                .unwrap();
        assert_eq!(cell.accessible_value().as_deref(), Some("TSM17"));
    }
}
