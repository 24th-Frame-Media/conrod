//! The Known vehicles page's controller (`--page known`).
//!
//! The page is the cross-album registry as an editable table: every cell saves
//! when it loses the keys, a plate that is another row's opens the merge dialog,
//! ticked rows are merged or removed, and the head's four actions import
//! a CSV, export one, rebuild the registry from the albums' detections, or empty
//! it. The rules themselves (normalisation, search, conflicts, the merge seed and
//! delete plan) live in `conrod_view::known`; this file keeps the drafts and
//! talks to the engine.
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

use conrod_view::engine_text::engine_text_str;
use conrod_view::i18n::t;
use conrod_view::known::{self as catalog, field_label, KnownVehicle, MergePlan};

use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::models::kept_by;
use crate::{App, KnownRow, KnownState, MergeField, Shell};

/// The merge dialog's cars and the record being built from them.
#[derive(Clone)]
struct DraftMerge {
    cars: Vec<KnownVehicle>,
    merged: KnownVehicle,
    lede: String,
}

/// What the page keeps between events.
struct Page {
    rows: Vec<KnownVehicle>,
    search: String,
    /// The picked plates in the order they were ticked, as React's `Set` is.
    selected: Vec<String>,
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
    let rows = catalog::in_place(&[], rows);
    let ctl = Rc::new(KnownCtl {
        app: app.as_weak(),
        exec: engine.map(Exec::new),
        page: RefCell::new(Page {
            rows,
            search: String::new(),
            selected: Vec::new(),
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

/// The page came up: by plate again, and with what the albums have added since.
pub fn shown(app: &App) {
    let Some(ctl) = installed() else {
        return;
    };
    {
        let mut page = ctl.page.borrow_mut();
        let rows = std::mem::take(&mut page.rows);
        page.rows = catalog::in_place(&[], rows);
    }
    ctl.sync();
    ctl.reload(app);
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
                zebra: index % 2 == 1,
            })
            .collect();
        let ticked = rows.iter().filter(|row| row.selected).count();
        state.set_all_ticked(ticked > 0 && ticked == rows.len());
        state.set_some_ticked(ticked > 0);
        // A row stays while the same cars stand in the same order: saving one
        // cell must not take the next one from under the keys.
        state.set_rows(kept_by(
            state.get_rows(),
            rows,
            |row| row.plate.clone(),
            |_, _| {},
        ));
        state.set_total(total as i32);
        state.set_count_line(catalog::count_line(shown.len(), total).into());
        state.set_selected(page.selected.len() as i32);
        state.set_selected_line(catalog::selected_line(page.selected.len()).into());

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
            state.set_merge_lede(draft.lede.clone().into());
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

    /// A tick goes with its car.
    fn prune(page: &mut Page) {
        page.selected.retain(|plate| {
            page.rows
                .iter()
                .any(|row| catalog::same_plate(&row.plate, plate))
        });
    }

    /// Ask the engine for the registry again and adopt its answer.
    fn reload(&self, app: &App) {
        let Some(exec) = &self.exec else {
            return;
        };
        exec.call(app, "known", json!({}), |_app, reply| {
            let Ok(value) = reply else { return };
            if let Some(ctl) = installed() {
                ctl.adopt(vehicles_from(&value));
            }
        });
    }

    fn adopt(&self, rows: Vec<KnownVehicle>) {
        {
            let mut page = self.page.borrow_mut();
            page.rows = catalog::in_place(&page.rows, rows);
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
            let was = old.as_deref().unwrap_or(&vehicle.plate);
            match page
                .rows
                .iter()
                .position(|row| catalog::same_plate(&row.plate, was))
            {
                Some(at) => page.rows[at] = vehicle.clone(),
                None => catalog::insert(&mut page.rows, vehicle.clone()),
            }
            for plate in &mut page.selected {
                if catalog::same_plate(plate, was) {
                    *plate = vehicle.plate.clone();
                }
            }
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
            exec.call(&app, "save_known", payload, |app, reply| {
                settled(app, &reply)
            });
        }
    }

    /// Remove these cars. The note that says so can put them back.
    fn remove(&self, plates: &[String]) {
        let removed: Vec<KnownVehicle> = {
            let mut page = self.page.borrow_mut();
            let (removed, kept) = std::mem::take(&mut page.rows).into_iter().partition(|row| {
                plates
                    .iter()
                    .any(|plate| catalog::same_plate(&row.plate, plate))
            });
            page.rows = kept;
            Self::prune(&mut page);
            removed
        };
        let Some(app) = self.app.upgrade().filter(|_| !removed.is_empty()) else {
            return;
        };
        self.sync();
        let Some(exec) = &self.exec else {
            let cars = removed.iter().map(|car| car.to_json(None)).collect();
            offer_back(&app, cars);
            return;
        };
        exec.run(
            &app,
            move |engine| {
                let cars = removed
                    .iter()
                    .map(|car| engine.call("delete_known", json!({ "plate": car.plate })));
                cars.collect::<anyhow::Result<Vec<Value>>>()
            },
            |app, reply| {
                settled(app, &reply);
                if let Ok(cars) = reply {
                    offer_back(app, cars);
                }
            },
        );
    }

    /// The cars a remove took, as the engine had them.
    fn put_back(&self, app: &App, cars: Vec<Value>) {
        {
            let mut page = self.page.borrow_mut();
            let back = vehicles_from(&Value::Array(cars.clone()));
            page.rows.retain(|row| {
                !back
                    .iter()
                    .any(|car| catalog::same_plate(&car.plate, &row.plate))
            });
            for car in back {
                catalog::insert(&mut page.rows, car);
            }
        }
        self.sync();
        if let Some(exec) = &self.exec {
            exec.run(
                app,
                move |engine| {
                    let mut cars = cars.into_iter();
                    cars.try_for_each(|car| engine.call("save_known", car).map(drop))
                },
                |app, reply| settled(app, &reply),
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
                self.open_merge(vec![vehicle, conflict], Some(new));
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
            second.plate = clean.clone();
            {
                let mut page = self.page.borrow_mut();
                page.draft = KnownVehicle::default();
            }
            self.open_merge(vec![existing, second], Some(clean));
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

    /// Open the dialog on the cars that are one. `taken` is the plate that was
    /// typed and turned out to be another row's.
    fn open_merge(&self, cars: Vec<KnownVehicle>, taken: Option<String>) {
        let mut merged = catalog::merge_seed(&cars);
        let lede = match taken {
            Some(plate) => {
                merged.plate = plate;
                catalog::taken_lede(&merged.plate)
            }
            None => catalog::merge_lede(cars.len()),
        };
        {
            let mut page = self.page.borrow_mut();
            page.merge = Some(DraftMerge { cars, merged, lede });
            page.submitting = false;
        }
        self.sync();
    }

    /// The dialog's primary: the one car stands where the first of them did.
    fn execute_merge(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let (cars, mut merged) = {
            let page = self.page.borrow();
            let Some(draft) = &page.merge else { return };
            if page.submitting || !catalog::merge_can_confirm(&draft.merged) {
                return;
            }
            (draft.cars.clone(), draft.merged.clone())
        };
        let MergePlan { target, replaced } = catalog::plan_merge(&cars, &merged);
        merged.plate = target.clone();
        {
            let mut page = self.page.borrow_mut();
            // The page shows the merge at once; the engine's answer is the
            // truth and replaces it when it lands.
            let goes = |row: &KnownVehicle| {
                catalog::same_plate(&row.plate, &target)
                    || cars
                        .iter()
                        .any(|car| catalog::same_plate(&car.plate, &row.plate))
            };
            let at = page.rows.iter().position(goes).unwrap_or(0);
            page.rows.retain(|row| !goes(row));
            page.rows.insert(at, merged.clone());
            page.submitting = true;
            page.selected.clear();
        }
        self.sync();
        let words = catalog::merged_toast(cars.len(), &target);
        self.merge_save(&app, merged, replaced, words);
    }

    /// Save the one car in the place of the plates it replaces.
    fn merge_save(&self, app: &App, merged: KnownVehicle, replaced: Vec<String>, words: String) {
        let Some(exec) = &self.exec else {
            self.close_merge();
            crate::toast(app, &words, false);
            return;
        };
        exec.run(
            app,
            move |engine| {
                if replaced.is_empty() {
                    return engine.call("save_known", merged.to_json(None)).map(drop);
                }
                let mut replaced = replaced.iter();
                replaced.try_for_each(|plate| {
                    engine
                        .call("save_known", merged.to_json(Some(plate)))
                        .map(drop)
                })
            },
            move |app, reply| {
                if let Some(ctl) = installed() {
                    ctl.close_merge();
                }
                if reply.is_ok() {
                    crate::toast(app, &words, false);
                }
                settled(app, &reply);
            },
        );
    }

    fn close_merge(&self) {
        {
            let mut page = self.page.borrow_mut();
            page.merge = None;
            page.submitting = false;
        }
        self.sync();
    }

    // ── the head's actions ──────────────────────────────────────────

    /// One of the head's commands: what it answers is told by `done`, a
    /// failure is said, and the registry is read again.
    fn ask(&self, command: &'static str, done: impl FnOnce(&App, &Value) + Send + 'static) {
        self.note(command);
        let (Some(exec), Some(app)) = (&self.exec, self.app.upgrade()) else {
            return;
        };
        exec.call(&app, command, json!({}), move |app, reply| {
            match &reply {
                // The file dialog was closed.
                Ok(Value::Null) => return,
                Ok(value) => done(app, value),
                Err(_) => {}
            }
            settled(app, &reply);
        });
    }

    /// The engine's CSV import behind the bridge's file dialog.
    fn import(&self) {
        self.ask("import_known_file", |app, reply| {
            crate::toast(app, &catalog::imported_toast(written(reply)), false);
        });
    }

    /// The engine's CSV behind the bridge's save dialog, which answers with the
    /// file.
    fn export(&self) {
        self.ask("export_known_file", |app, reply| {
            if let Some(path) = reply.as_str() {
                crate::toast(app, &catalog::exported_toast(path), false);
            }
        });
    }

    /// Every confirmed car of every album, again.
    fn rebuild(&self) {
        self.ask("seed_known", |app, reply| {
            crate::toast(app, &catalog::rebuilt_toast(written(reply)), false);
        });
    }

    /// Remove all: the confirm's answer.
    fn remove_all(&self, yes: bool) {
        let removed = {
            let mut page = self.page.borrow_mut();
            page.confirm_remove_all = false;
            if yes {
                page.selected.clear();
                std::mem::take(&mut page.rows).len()
            } else {
                0
            }
        };
        self.sync();
        let Some(app) = self.app.upgrade().filter(|_| yes) else {
            return;
        };
        let Some(exec) = &self.exec else {
            crate::toast(&app, &catalog::removed_all_toast(removed), false);
            return;
        };
        exec.call(&app, "delete_all_known", json!({}), move |app, reply| {
            if reply.is_ok() {
                crate::toast(app, &catalog::removed_all_toast(removed), false);
            }
            settled(app, &reply);
        });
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
            state.on_select_shown(move || {
                {
                    let mut page = ctl.page.borrow_mut();
                    let shown: Vec<String> = catalog::search_rows(&page.rows, &page.search)
                        .iter()
                        .map(|row| row.plate.clone())
                        .collect();
                    let ticked = |page: &Page, plate: &str| {
                        page.selected
                            .iter()
                            .any(|picked| catalog::same_plate(picked, plate))
                    };
                    let all = shown.iter().all(|plate| ticked(&page, plate));
                    for plate in shown {
                        if all {
                            page.selected
                                .retain(|picked| !catalog::same_plate(picked, &plate));
                        } else if !ticked(&page, &plate) {
                            page.selected.push(plate);
                        }
                    }
                }
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_merge_selected(move || {
                let plates = ctl.page.borrow().selected.clone();
                let cars: Vec<KnownVehicle> =
                    plates.iter().filter_map(|plate| ctl.row(plate)).collect();
                if cars.len() > 1 {
                    ctl.open_merge(cars, None);
                }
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
            state.on_remove_row(move |plate| ctl.remove(&[plate.to_string()]));
        }
        {
            let ctl = ctl.clone();
            state.on_remove_selected(move || {
                let plates = ctl.page.borrow().selected.clone();
                ctl.remove(&plates);
            });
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
            state.on_merge_cancelled(move || ctl.close_merge());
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

/// The engine has answered an edit: a failure is said, and the registry is read
/// again either way, so the table never keeps what was not saved.
fn settled<T>(app: &App, reply: &anyhow::Result<T>) {
    if let Err(error) = reply {
        crate::toast(app, &engine_text_str(&error.to_string()), true);
    }
    if let Some(ctl) = installed() {
        ctl.reload(app);
    }
}

/// Say which cars were removed, with the way back.
fn offer_back(app: &App, cars: Vec<Value>) {
    let removed = vehicles_from(&Value::Array(cars.clone()));
    let plates: Vec<&str> = removed.iter().map(|car| car.plate.as_str()).collect();
    crate::toast_offer(
        app,
        &catalog::removed_toast(&plates),
        &t("Undo", None, None),
        move |app| {
            if let Some(ctl) = installed() {
                ctl.put_back(app, cars);
            }
        },
    );
}

fn written(reply: &Value) -> usize {
    reply
        .get("written")
        .and_then(Value::as_u64)
        .unwrap_or_default() as usize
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
        .map(|key| {
            let choices = catalog::merge_choices(&draft.cars, key);
            MergeField {
                key: (*key).into(),
                label: field_label(key).into(),
                choices: model(choices.into_iter().map(SharedString::from).collect()),
                current: draft.merged.get(key).into(),
            }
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
        for label in [
            "Back to Settings",
            "Import CSV",
            "Export CSV",
            "Rebuild from albums",
            "Remove all",
            "Search vehicles",
            "Add vehicle",
            "Select TSM17",
            "Plate TSM17",
            "Make of TSM17",
            "Country of TSM17",
        ] {
            assert!(at(&app, label).is_some(), "no control named {label}");
        }

        click_label(&app, "Add vehicle");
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
        assert_eq!(state.get_count_line(), "6 vehicles");
        assert_eq!(row(&app, "TSM17").make.as_str(), "Ford");
        assert_eq!(row(&app, "TSM17").team.as_str(), "Trackside Motorsport");
        let plates: Vec<String> = state
            .get_rows()
            .iter()
            .map(|row| row.plate.to_string())
            .collect();
        assert_eq!(
            plates,
            ["APX88", "CLB5", "G23911", "NRT7", "PRV23", "TSM17"]
        );
        assert!(!row(&app, "APX88").zebra);
        assert!(row(&app, "TSM17").zebra);
    }

    /// Typing in the search narrows the rows, and the count still says how many
    /// the registry holds. Nothing found is said, with the way back.
    #[test]
    fn the_search_narrows_the_rows() {
        let app = page(true);
        click_label(&app, "Search vehicles");
        type_words(&app, "camaro");
        let state = app.global::<KnownState>();
        assert_eq!(state.get_rows().row_count(), 1);
        assert_eq!(state.get_count_line(), "1 of 6 vehicles");
        assert_eq!(state.get_rows().row_data(0).unwrap().plate, "APX88");

        type_words(&app, "xyz");
        assert!(at(&app, "No vehicle matches “camaroxyz”").is_some());
        click_label(&app, "Clear search");
        assert_eq!(state.get_search(), "");
        assert_eq!(state.get_rows().row_count(), 6);
    }

    /// The ticked rows can be let go, removed, or made one: the merge opens on
    /// them.
    #[test]
    fn ticked_rows_open_the_merge_dialog() {
        let app = page(true);
        let state = app.global::<KnownState>();
        state.invoke_select_row("TSM17".into());
        assert_eq!(state.get_selected_line(), "1 selected");
        settle(&app);
        let merge = |app: &App| {
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, "Merge…")
                .next()
                .and_then(|button| button.accessible_enabled())
        };
        assert_eq!(merge(&app), Some(false), "one car is nothing to merge");
        click_label(&app, "Clear");
        assert_eq!(state.get_selected(), 0);
        assert_eq!(merge(&app), None);

        state.invoke_select_row("TSM17".into());
        state.invoke_select_row("APX88".into());
        assert_eq!(state.get_selected_line(), "2 selected");
        click_label(&app, "Merge…");
        assert!(state.get_merge_open());
        assert!(state
            .get_merge_lede()
            .starts_with("These 2 rows become one vehicle."));
        let fields = state.get_merge_fields();
        assert_eq!(fields.row_count(), 8);
        let plate = fields.row_data(0).unwrap();
        assert_eq!(
            (plate.key.as_str(), plate.current.as_str()),
            ("plate", "TSM17")
        );
        assert_eq!(plate.choices.iter().collect::<Vec<_>>(), ["TSM17", "APX88"]);
        let make = fields.row_data(1).unwrap();
        assert_eq!(
            (make.label.as_str(), make.current.as_str()),
            ("Make", "Ford")
        );
        assert_eq!(
            make.choices.iter().collect::<Vec<_>>(),
            ["Ford", "Chevrolet"]
        );
    }

    /// Any number of rows can be one car. What is picked in the dialog is what
    /// is saved, and the car stands where the first of them did.
    #[test]
    fn a_merge_through_the_dialog_leaves_one_row() {
        let app = page(true);
        let state = app.global::<KnownState>();
        for plate in ["TSM17", "APX88", "CLB5"] {
            state.invoke_select_row(plate.into());
        }
        state.invoke_merge_selected();
        assert_eq!(state.get_merge_confirm(), "Merge into TSM17");

        click_label(&app, "Plate: CLB5");
        assert_eq!(state.get_merge_confirm(), "Merge into CLB5");
        click_label(&app, "Make: Chevrolet");

        click_label(&app, "Merge into CLB5");
        assert!(!state.get_merge_open());
        assert_eq!((state.get_total(), state.get_selected()), (4, 0));
        assert_eq!(state.get_rows().row_data(0).unwrap().plate, "CLB5");
        let merged = row(&app, "CLB5");
        assert_eq!(merged.make.as_str(), "Chevrolet");
        assert_eq!(merged.model.as_str(), "Mustang GT");
        assert_eq!(last_toast(&app), "Merged 3 vehicles into CLB5");
    }

    /// The head's tick takes the rows the search leaves, and lets them go again.
    #[test]
    fn the_head_ticks_every_row_that_is_shown() {
        let app = page(true);
        let state = app.global::<KnownState>();
        state.invoke_select_row("TSM17".into());
        assert!(state.get_some_ticked() && !state.get_all_ticked());
        click_label(&app, "Select all");
        assert_eq!(state.get_selected(), 6);
        assert!(state.get_all_ticked());
        state.invoke_search_edited("camaro".into());
        click_label(&app, "Select all");
        assert_eq!(state.get_selected(), 5);
        assert!(!state.get_some_ticked());
    }

    /// `Known.tsx:191-207`: a new plate is saved and the form closes; a plate
    /// already in the registry opens the merge with the draft as the second
    /// car.
    #[test]
    fn the_add_form_saves_a_new_plate_and_merges_a_known_one() {
        let app = page(true);
        let state = app.global::<KnownState>();
        click_label(&app, "Add vehicle");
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

        click_label(&app, "Add vehicle");
        click_label(&app, "Plate");
        type_words(&app, "tsm17");
        click_label(&app, "Add");
        assert!(state.get_merge_open());
        assert!(state
            .get_merge_lede()
            .starts_with("TSM17 is in the list already."));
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
        assert!(state
            .get_merge_lede()
            .starts_with("APX88 is in the list already."));
        // The plate that was typed is the one that is wanted.
        assert_eq!(
            state.get_merge_fields().row_data(0).unwrap().current,
            "APX88"
        );
        assert_eq!(
            state.get_merge_fields().row_data(1).unwrap().current,
            "Ford"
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

    /// The × under the pointer removes a row, and the note about it puts the car
    /// back as it was.
    #[test]
    fn a_removed_car_can_be_put_back() {
        let app = page(true);
        crate::wire_notes(&app);
        let state = app.global::<KnownState>();
        assert!(
            at(&app, "Remove CLB5").is_none(),
            "only on the row under the pointer"
        );
        let before = row(&app, "CLB5");
        let (cell, _) = at(&app, "Make of CLB5").unwrap();
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position: cell });
        let cross =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Remove CLB5")
                .next()
                .expect("the row's ×");
        let (at, size) = (cross.absolute_position(), cross.size());
        click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        assert_eq!(state.get_total(), 5);
        assert_eq!(last_toast(&app), "CLB5 removed");

        let note = app.global::<Shell>().get_toasts().iter().last().unwrap();
        assert_eq!(note.action, "Undo");
        app.global::<Shell>().invoke_act_on_toast(note.id);
        assert_eq!(state.get_total(), 6);
        assert!(row(&app, "CLB5") == before);
        assert_eq!(app.global::<Shell>().get_toasts().row_count(), 0);
    }

    #[test]
    fn the_ticked_cars_are_removed_together() {
        let app = page(true);
        let state = app.global::<KnownState>();
        state.invoke_select_row("CLB5".into());
        state.invoke_select_row("APX88".into());
        click_label(&app, "Remove");
        assert_eq!(state.get_total(), 4);
        assert_eq!(state.get_selected(), 0);
        assert_eq!(last_toast(&app), "2 vehicles removed");
    }

    /// An edit the engine refuses is said, and the row goes back to what the
    /// registry holds.
    #[test]
    fn a_save_that_fails_is_said() {
        let app = page(true);
        settled::<Value>(&app, &Err(anyhow::anyhow!("database is locked")));
        let note = app.global::<Shell>().get_toasts().iter().last().unwrap();
        assert!(note.bad, "{}", note.text);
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
            .starts_with("Conrod forgets every car on this page."));
        assert!(state.get_confirm_text().contains(
            "This cannot be undone. You can read the cars from your albums again later."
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
        click_label(&app, "Export CSV");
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
        assert!(
            row(&app, "TSM17").make.contains('x'),
            "saved as the keys left it"
        );
        assert!(
            app.global::<crate::Keys>().get_typing(),
            "the next field has the keys"
        );
        type_words(&app, "yz");
        click_label(&app, "Search vehicles");
        assert!(row(&app, "TSM17").model.contains("yz"));
    }

    /// A new plate does not send the row off while the next field is typed in.
    /// Opening the page again sorts it.
    #[test]
    fn a_row_keeps_its_place_when_its_plate_changes() {
        let app = page(true);
        let state = app.global::<KnownState>();
        let plates = || {
            state
                .get_rows()
                .iter()
                .map(|row| row.plate.to_string())
                .collect::<Vec<_>>()
        };
        click_label(&app, "Plate APX88");
        type_words(&app, "z");
        click_label(&app, "Make of APX88");
        let changed = plates()[0].clone();
        assert!(changed.contains('Z') && changed != "APX88", "{changed}");
        assert!(
            app.global::<crate::Keys>().get_typing(),
            "the next field has the keys"
        );
        let answer = plates().into_iter().rev();
        installed().unwrap().adopt(
            answer
                .map(|plate| KnownVehicle {
                    plate,
                    ..Default::default()
                })
                .collect(),
        );
        assert_eq!(plates()[0], changed);
        state.invoke_cell_committed(changed.as_str().into(), "plate".into(), "ZZ9".into());
        assert_eq!(plates()[0], "ZZ9");
        shown(&app);
        assert_eq!(plates()[5], "ZZ9");
    }

    #[test]
    fn a_plate_that_is_taken_opens_the_merge_and_the_cell_goes_back() {
        use slint::platform::Key;
        let app = page(true);
        click_label(&app, "Plate TSM17");
        let control = SharedString::from(Key::Control);
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: control.clone(),
        });
        type_words(&app, "a");
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text: control });
        type_words(&app, "APX88");
        let enter = SharedString::from(Key::Return);
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: enter });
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
