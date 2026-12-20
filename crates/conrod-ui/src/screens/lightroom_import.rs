// SPDX-License-Identifier: GPL-3.0-or-later

//! The Lightroom import sheet (`--page lightroom-import`, `--sheet
//! lightroom-import`), split lane L44b.
//!
//! Everything React's `LightroomImport.tsx:86-148` shows: the packages waiting
//! in the bridge, an optional `.lrcat` path, the import's counts, and the
//! footer that runs it. `lightroom_pending` is read once per raise;
//! `lightroom_import` reads the packages or the catalog the photographer
//! typed. Every sentence comes from the ported `conrod_view::lightroom`
//! (package line, pending line, import line and percent, the error line); this
//! module holds the state the sheet edits and sends the commands React sent.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use conrod_view::i18n::{t, tn};
use conrod_view::lightroom::{
    lightroom_error, lightroom_import_line, lightroom_import_percent, package_line, pending_line,
    pending_packages, PendingPackage,
};
use conrod_view::types::LightroomImport;
use serde_json::json;
use slint::ComponentHandle;

use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::screens::review_sheets;
use crate::{App, LightroomImportState, PendingPackageView, Shell};

thread_local! {
    /// The one Lightroom import sheet a window has, for the command pool's
    /// reply that lands on the loop with no `Rc` of its own to use.
    static INSTALLED: RefCell<Option<Rc<LightroomImportCtl>>> = const { RefCell::new(None) };
}

fn installed() -> Option<Rc<LightroomImportCtl>> {
    INSTALLED.with(|slot| slot.borrow().clone())
}

/// The sheet and the command pool when an engine is open.
pub struct LightroomImportCtl {
    app: slint::Weak<App>,
    exec: RefCell<Option<Exec>>,
    /// The album the sheet speaks of.
    job: Cell<i64>,
    album: RefCell<String>,
    /// Bumped when the sheet closes, so its late replies are dropped.
    generation: Cell<u64>,
    /// The packages the bridge listed: what the primary imports.
    packages: RefCell<Vec<PendingPackage>>,
    busy: Cell<bool>,
}

/// Install the sheet's callbacks. The window draws the sheet from the start,
/// so this is installed for every run; the engine arrives with [`attach`].
pub fn install(app: &App) -> Rc<LightroomImportCtl> {
    let ctl = Rc::new(LightroomImportCtl {
        app: app.as_weak(),
        exec: RefCell::new(None),
        job: Cell::new(-1),
        album: RefCell::new(String::new()),
        generation: Cell::new(0),
        packages: RefCell::new(Vec::new()),
        busy: Cell::new(false),
    });
    INSTALLED.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));
    LightroomImportCtl::wire(&ctl);
    LightroomImportCtl::sync_static(&ctl);
    ctl
}

/// Attach the running engine's command pool. A sheet that is already up (the
/// `--sheet lightroom-import` demo) reads the bridge now; every later raise
/// reads on open.
pub fn attach(ctl: &Rc<LightroomImportCtl>, engine: Arc<dyn EngineApi>) {
    if let Some(app) = ctl.app.upgrade() {
        let boot = engine.call("bootstrap", json!({})).ok();
        let jobs = review_sheets::jobs_of(boot.as_ref());
        let (job, album) = review_sheets::album_of(&app, &jobs);
        ctl.job.set(job);
        *ctl.album.borrow_mut() = album;
        ctl.sync_album();
    }
    *ctl.exec.borrow_mut() = Some(Exec::new(engine));
    let open = ctl
        .app
        .upgrade()
        .is_some_and(|app| app.global::<Shell>().get_sheet_lightroom_import());
    if open {
        ctl.load();
    }
}

impl LightroomImportCtl {
    fn wire(ctl: &Rc<LightroomImportCtl>) {
        if let Some(app) = ctl.app.upgrade() {
            let state = app.global::<LightroomImportState>();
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
                state.on_catalog_edited(move |text| ctl.catalog_edited(&text));
            }
            {
                let ctl = ctl.clone();
                state.on_read_catalog(move || ctl.run(true));
            }
            {
                let ctl = ctl.clone();
                state.on_import_packages(move || ctl.run(false));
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

    /// The words that do not depend on an engine: the catalog block, its hint,
    /// and the footer's first labels.
    fn sync_static(ctl: &Rc<LightroomImportCtl>) {
        let Some(app) = ctl.app.upgrade() else {
            return;
        };
        let state = app.global::<LightroomImportState>();
        state.set_catalog_hint(
            t(
                "Optional. Close Lightroom Classic first: it locks the catalog while it is open. The plugin’s packages are the usual way and need no path.",
                None,
                None,
            )
            .into(),
        );
        state.set_packages_loading(true);
        state.set_import_label(
            tn(
                "Import 1 package",
                "Import {n} packages",
                0.0,
                Some(&[("n", "0".to_string())]),
                None,
            )
            .into(),
        );
    }

    /// The lede, once the album is known.
    fn sync_album(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let album = self.album.borrow().clone();
        app.global::<LightroomImportState>().set_lede(
            t(
                "Read the flags, stars and colour labels you gave “{album}” in Lightroom Classic. Conrod’s own decisions stay as they are; the catalog is a second opinion.",
                Some(&[("album", album)]),
                None,
            )
            .into(),
        );
    }

    /// The sheet closed: a reply still in flight is no longer wanted, and the
    /// next raise starts clean as React's effect does.
    fn dismiss(&self) {
        self.generation.set(self.generation.get() + 1);
        self.busy.set(false);
        self.packages.borrow_mut().clear();
        if let Some(app) = self.app.upgrade() {
            let state = app.global::<LightroomImportState>();
            state.set_busy(false);
            state.set_packages_loading(false);
            state.set_has_result(false);
            state.set_result_line("".into());
            state.set_result_percent("".into());
            state.set_error_line("".into());
            self.sync_footer(&state);
        }
    }

    /// Refresh the open album id and lede from `Shell` before acting.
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

    /// Read the packages waiting in the bridge, once.
    fn load(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        self.refresh_job(&app);
        let exec = self.exec.borrow();
        let Some(exec) = exec.as_ref() else {
            return;
        };
        let generation = self.generation.get();
        {
            let state = app.global::<LightroomImportState>();
            state.set_packages_loading(true);
            state.set_packages_empty_line("".into());
            state.set_packages(slint::ModelRc::default());
            state.set_pending_note("".into());
            state.set_pending_error("".into());
        }
        exec.call(
            &app,
            "lightroom_pending",
            json!({ "dir": "in" }),
            move |app, reply| {
                let Some(ctl) = installed() else {
                    return;
                };
                if ctl.generation.get() != generation {
                    return;
                }
                let state = app.global::<LightroomImportState>();
                state.set_packages_loading(false);
                match reply {
                    Ok(value) => {
                        let packages = pending_packages(Some(&value));
                        fill_packages(&state, &packages);
                        *ctl.packages.borrow_mut() = packages;
                    }
                    Err(error) => {
                        ctl.packages.borrow_mut().clear();
                        fill_packages(&state, &[]);
                        state.set_pending_error(lightroom_error(&format!("{error}")).into());
                    }
                }
                ctl.sync_footer(&state);
            },
        );
    }

    /// A catalog path was typed: the read button follows it.
    fn catalog_edited(&self, text: &str) {
        if let Some(app) = self.app.upgrade() {
            let state = app.global::<LightroomImportState>();
            state.set_catalog_ready(!text.trim().is_empty() && !self.busy.get());
        }
    }

    /// Import the waiting packages, or read the catalog the field names.
    fn run(&self, with_catalog: bool) {
        if self.busy.get() {
            return;
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let job = self.refresh_job(&app);
        let exec = self.exec.borrow();
        let Some(exec) = exec.as_ref() else {
            return;
        };
        let catalog = app
            .global::<LightroomImportState>()
            .get_catalog_text()
            .to_string();
        if with_catalog && catalog.trim().is_empty() {
            return;
        }
        self.busy.set(true);
        let generation = self.generation.get();
        {
            let state = app.global::<LightroomImportState>();
            state.set_busy(true);
            state.set_error_line("".into());
            state.set_last_command(
                if with_catalog {
                    "read-catalog".to_string()
                } else {
                    format!("import:{}", self.packages.borrow().len())
                }
                .into(),
            );
            self.sync_footer(&state);
        }
        let args = if with_catalog {
            json!({ "jobId": job, "catalog": catalog.trim() })
        } else {
            json!({ "jobId": job })
        };
        exec.call(&app, "lightroom_import", args, move |app, reply| {
            let Some(ctl) = installed() else {
                return;
            };
            if ctl.generation.get() != generation {
                return;
            }
            ctl.busy.set(false);
            let state = app.global::<LightroomImportState>();
            state.set_busy(false);
            match reply {
                Ok(value) => match serde_json::from_value::<LightroomImport>(value) {
                    Ok(result) => {
                        state.set_result_line(lightroom_import_line(Some(&result)).into());
                        state.set_result_percent(
                            lightroom_import_percent(Some(&result))
                                .unwrap_or_default()
                                .into(),
                        );
                        state.set_has_result(true);
                    }
                    Err(error) => {
                        state.set_error_line(lightroom_error(&format!("{error}")).into());
                    }
                },
                Err(error) => {
                    state.set_error_line(lightroom_error(&format!("{error}")).into());
                }
            }
            ctl.sync_footer(&state);
        });
    }

    /// The footer's words: Cancel or Done, and the primary's own label.
    fn sync_footer(&self, state: &LightroomImportState) {
        let waiting = self.packages.borrow().len();
        let busy = self.busy.get();
        state.set_cancel_label(
            if state.get_has_result() {
                t("Done", None, None)
            } else {
                t("Cancel", None, None)
            }
            .into(),
        );
        state.set_import_label(
            if busy {
                t("Reading…", None, None)
            } else {
                tn(
                    "Import 1 package",
                    "Import {n} packages",
                    waiting as f64,
                    Some(&[("n", waiting.to_string())]),
                    None,
                )
            }
            .into(),
        );
        state.set_can_import(!busy && waiting > 0);
        state.set_catalog_ready(!busy && !state.get_catalog_text().trim().is_empty());
    }
}

/// The package rows and the sentence under them, from the bridge's list.
fn fill_packages(state: &LightroomImportState, packages: &[PendingPackage]) {
    state.set_packages(review_sheets::model(
        packages
            .iter()
            .map(|package| PendingPackageView {
                name: package.name.clone().into(),
                line: package_line(package).into(),
            })
            .collect(),
    ));
    if packages.is_empty() {
        state.set_pending_note("".into());
        state.set_pending_pre("".into());
        state.set_pending_bold("".into());
        state.set_pending_post("".into());
        let path = t(
            "Library → Plug-in Extras → Send flags to Conrod",
            None,
            None,
        );
        state.set_packages_empty_line(
            format!(
                "{}. {} {}.",
                t(&pending_line(packages), None, None),
                t("In Lightroom:", None, None),
                path
            )
            .into(),
        );
        // The same sentence in pieces, for the bold menu path.
        state.set_empty_pre(
            format!(
                "{}. {}",
                t(&pending_line(packages), None, None),
                t("In Lightroom:", None, None)
            )
            .into(),
        );
        state.set_empty_bold(path.into());
        state.set_empty_post(".".into());
    } else {
        state.set_packages_empty_line("".into());
        state.set_empty_pre("".into());
        state.set_empty_bold("".into());
        state.set_empty_post("".into());
        state.set_pending_note(
            format!(
                "{}; {} {} {}",
                t(&pending_line(packages), None, None),
                t("Conrod moves each one to", None, None),
                t("done", None, None),
                t("after it reads it.", None, None)
            )
            .into(),
        );
        // The same sentence in pieces, for the bold "done".
        state.set_pending_pre(
            format!(
                "{}; {}",
                t(&pending_line(packages), None, None),
                t("Conrod moves each one to", None, None)
            )
            .into(),
        );
        state.set_pending_bold(t("done", None, None).into());
        state.set_pending_post(t("after it reads it.", None, None).into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use slint::Model;

    fn mock() -> Arc<dyn EngineApi> {
        crate::bridge::mock::Mock::new(None, "review")
    }

    /// The sheet up over Review, its engine attached, with no event loop: the
    /// reads' replies cannot land, so each test fills or drives what it checks.
    fn sheet() -> Rc<LightroomImportCtl> {
        let app = window();
        app.global::<Shell>().set_sheet_lightroom_import(true);
        let ctl = install(&app);
        attach(&ctl, mock());
        ctl
    }

    /// The mock's `lightroom_pending` answer, laid out as the sheet lays it.
    fn pending() -> Vec<PendingPackage> {
        let engine = mock();
        let value = engine
            .call("lightroom_pending", json!({ "dir": "in" }))
            .expect("the mock answers");
        pending_packages(Some(&value))
    }

    #[test]
    fn the_bridge_s_packages_are_rows_with_a_sentence_under_them() {
        let app = window();
        let state = app.global::<LightroomImportState>();
        let packages = pending();
        fill_packages(&state, &packages);
        assert_eq!(packages.len(), 2);
        let rows = state.get_packages();
        assert_eq!(rows.row_count(), 2);
        let first = rows.row_data(0).unwrap();
        assert_eq!(first.name, "challenge-bathurst-1763600000");
        assert!(first.line.contains("Challenge Bathurst"), "{}", first.line);
        assert_eq!(
            state.get_pending_note(),
            "2 packages waiting; Conrod moves each one to done after it reads it."
        );
        assert_eq!(
            state.get_pending_pre(),
            "2 packages waiting; Conrod moves each one to"
        );
        assert_eq!(state.get_pending_bold(), "done");
        assert_eq!(state.get_pending_post(), "after it reads it.");
        // The empty bridge says where to send packages from.
        fill_packages(&state, &[]);
        assert_eq!(state.get_packages().row_count(), 0);
        assert_eq!(
            state.get_packages_empty_line(),
            "No packages waiting. In Lightroom: Library → Plug-in Extras → Send flags to Conrod."
        );
        assert_eq!(state.get_empty_pre(), "No packages waiting. In Lightroom:");
        assert_eq!(
            state.get_empty_bold(),
            "Library → Plug-in Extras → Send flags to Conrod"
        );
        assert_eq!(state.get_empty_post(), ".");
    }

    #[test]
    fn the_footer_imports_what_is_waiting_and_says_done_after_a_result() {
        let ctl = sheet();
        let app = ctl.app.upgrade().unwrap();
        let state = app.global::<LightroomImportState>();
        *ctl.packages.borrow_mut() = pending();
        ctl.sync_footer(&state);
        assert_eq!(state.get_import_label(), "Import 2 packages");
        assert!(state.get_can_import());
        assert_eq!(state.get_cancel_label(), "Cancel");
        // A result turns the cancel into Done.
        state.set_has_result(true);
        ctl.sync_footer(&state);
        assert_eq!(state.get_cancel_label(), "Done");
    }

    #[test]
    fn an_import_result_is_the_count_line_and_the_percent() {
        let app = window();
        let state = app.global::<LightroomImportState>();
        let result: LightroomImport = serde_json::from_value(
            mock()
                .call("lightroom_import", json!({ "jobId": 1 }))
                .expect("the mock answers"),
        )
        .expect("the mock's payload is the LightroomImport shape");
        state.set_result_line(lightroom_import_line(Some(&result)).into());
        state.set_result_percent(
            lightroom_import_percent(Some(&result))
                .unwrap_or_default()
                .into(),
        );
        assert!(
            state.get_result_line().contains("matched"),
            "{}",
            state.get_result_line()
        );
        assert!(state.get_result_percent().ends_with("% matched your picks"));
    }

    #[test]
    fn running_the_import_sends_the_album_and_the_catalog_it_names() {
        let ctl = sheet();
        let app = ctl.app.upgrade().unwrap();
        let state = app.global::<LightroomImportState>();
        state.set_catalog_text("/photos/Lightroom Catalog.lrcat".into());
        ctl.catalog_edited(&state.get_catalog_text());
        assert!(state.get_catalog_ready());
        ctl.run(true);
        assert_eq!(state.get_last_command(), "read-catalog");
        assert!(state.get_busy());
        // A second press while it runs does not stack another.
        ctl.run(true);
        assert_eq!(state.get_last_command(), "read-catalog");
    }

    #[test]
    fn the_open_sheet_reads_the_bridge_once_its_engine_is_there() {
        let ctl = sheet();
        let app = ctl.app.upgrade().unwrap();
        let state = app.global::<LightroomImportState>();
        // `attach` saw the open sheet and asked; with no event loop the reply
        // is pending, which is exactly what the loading line says.
        assert!(state.get_packages_loading());
        assert!(state.get_lede().contains("Challenge Bathurst"));
        // Closing drops the read and the sheet's own answers.
        ctl.dismiss();
        assert!(!state.get_packages_loading());
        assert_eq!(ctl.generation.get(), 1);
    }
}
