// SPDX-License-Identifier: AGPL-3.0-or-later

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

use conrod_view::i18n::t;
use conrod_view::lightroom::{
    lightroom_error, lightroom_import_line, lightroom_import_percent, package_line, pending_line,
    pending_packages, PendingPackage,
};
use conrod_view::types::LightroomImport;
use serde_json::json;
use slint::ComponentHandle;

use crate::bridge::adoption::Adoption;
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
pub fn attach(ctl: &Rc<LightroomImportCtl>, engine: Arc<dyn EngineApi>, adopt: Option<&Adoption>) {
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
                state.on_source_picked(move |src| ctl.source_picked(&src));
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
                "Optional. Close Lightroom Classic first, because it locks the catalog while it is open. Most people never need this: sending from Lightroom is the usual way.",
                None,
                None,
            )
            .into(),
        );
        state.set_packages_loading(true);
        state.set_import_label(t("Import", None, None).into());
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
                    Err(_error) => {
                        ctl.packages.borrow_mut().clear();
                        fill_packages(&state, &[]);
                        state.set_pending_error(
                            t("Conrod could not read what Lightroom sent.", None, None).into(),
                        );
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

    fn source_picked(&self, source: &str) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = app.global::<LightroomImportState>();
        state.set_source(source.into());
        let (label, placeholder, read_label, hint) = match source {
            "greycard" => (
                t("Optional Greycard library (library.sqlite)", None, None),
                t("library.sqlite", None, None),
                t("Read library", None, None),
                t("Optional. Leave empty to use Greycard's default library on this computer.", None, None),
            ),
            "darktable" => (
                t("Optional darktable library (library.db)", None, None),
                t("library.db", None, None),
                t("Read library", None, None),
                t("Optional. Leave empty to read darktable sidecars and its default library.", None, None),
            ),
            _ => (
                t("Read my Lightroom catalog (.lrcat)", None, None),
                t("Lightroom Catalog.lrcat", None, None),
                t("Read catalog", None, None),
                t("Optional. Close Lightroom Classic first, because it locks the catalog while it is open. Most people never need this: sending from Lightroom is the usual way.", None, None),
            ),
        };
        state.set_catalog_label(label.into());
        state.set_catalog_placeholder(placeholder.into());
        state.set_read_label(read_label.into());
        state.set_catalog_hint(hint.into());
        self.sync_footer(&state);
    }

    fn apply_overwrite(&self, job: i64, source: String) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let exec = self.exec.borrow();
        let Some(exec) = exec.as_ref() else {
            return;
        };
        self.busy.set(true);
        let generation = self.generation.get();
        let state = app.global::<LightroomImportState>();
        state.set_busy(true);
        exec.call(
            &app,
            "apply_catalog_marks",
            json!({ "jobId": job, "overwrite": true }),
            move |app, reply| {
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
                    Ok(val) => {
                        let applied = val["applied"].as_i64().unwrap_or(0);
                        let word = if applied == 1 { "photo" } else { "photos" };
                        state.set_result_line(
                            format!("Updated marks on {applied} {word} from {source}.").into(),
                        );
                        state.set_has_result(true);
                    }
                    Err(error) => {
                        state.set_error_line(lightroom_error(&format!("{error}")).into());
                    }
                }
                ctl.sync_footer(&state);
            },
        );
    }

    /// Import waiting marks from Lightroom, Greycard, or darktable safely.
    /// Existing Conrod marks are never overwritten without asking first.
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
        let state = app.global::<LightroomImportState>();
        let source = state.get_source().to_string();
        let catalog = state.get_catalog_text().to_string();
        if with_catalog && catalog.trim().is_empty() {
            return;
        }
        self.busy.set(true);
        let generation = self.generation.get();
        state.set_busy(true);
        state.set_error_line("".into());
        state.set_last_command(
            if with_catalog {
                "read-catalog".to_string()
            } else if source == "lightroom" {
                format!("import:{}", self.packages.borrow().len())
            } else {
                format!("import:{source}")
            }
            .into(),
        );
        self.sync_footer(&state);
        let mut args = json!({
            "jobId": job,
            "source": source,
            "overwrite": false,
        });
        if with_catalog {
            args["path"] = json!(catalog.trim());
        }
        exec.call(&app, "import_marks", args, move |app, reply| {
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
                Ok(value) => {
                    let conflicts = value["conflicts"].as_i64().unwrap_or(0);
                    match serde_json::from_value::<LightroomImport>(value.clone()) {
                        Ok(result) => {
                            let applied = value["applied"].as_i64().unwrap_or(0);
                            let line = if conflicts > 0 {
                                format!(
                                    "{} · {applied} applied, {conflicts} kept",
                                    lightroom_import_line(Some(&result))
                                )
                            } else {
                                lightroom_import_line(Some(&result))
                            };
                            state.set_result_line(line.into());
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
                    }
                    if conflicts > 0 {
                        let word = if conflicts == 1 { "photo" } else { "photos" };
                        let prompt = format!(
                            "{conflicts} {word} already have marks in Conrod. Replace them?"
                        );
                        let src_copy = source.clone();
                        crate::dialogs::confirm(
                            app,
                            &t("Replace existing marks?", None, None),
                            &prompt,
                            &t("Replace", None, None),
                            false,
                            move |replace| {
                                if replace {
                                    if let Some(ctl) = installed() {
                                        ctl.apply_overwrite(job, src_copy);
                                    }
                                }
                            },
                        );
                    }
                }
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
        let source = state.get_source().to_string();
        let busy = self.busy.get();
        state.set_cancel_label(
            if state.get_has_result() {
                t("Done", None, None)
            } else {
                t("Cancel", None, None)
            }
            .into(),
        );
        state.set_import_label(t("Import", None, None).into());
        state.set_can_import(!busy && (source != "lightroom" || waiting > 0));
        state.set_catalog_ready(!busy && !state.get_catalog_text().trim().is_empty());
    }
}

/// The rows and the sentence under them, from what Lightroom sent. A row's
/// title is the album name, or "Stars and flags" when there is none. Never
/// a file name.
fn fill_packages(state: &LightroomImportState, packages: &[PendingPackage]) {
    state.set_packages(review_sheets::model(
        packages
            .iter()
            .map(|package| PendingPackageView {
                name: package
                    .album
                    .as_deref()
                    .map(str::trim)
                    .filter(|album| !album.is_empty())
                    .unwrap_or("Stars and flags")
                    .to_string()
                    .into(),
                line: package_line(package).into(),
            })
            .collect(),
    ));
    if packages.is_empty() {
        state.set_pending_note("".into());
        let path = t(
            "Library > Plug-in Extras > Send my stars and flags to Conrod",
            None,
            None,
        );
        // The same sentence in pieces, for the bold menu path.
        let pre = format!(
            "{} {}",
            t(&pending_line(packages), None, None),
            t("In Lightroom, choose", None, None)
        );
        state.set_packages_empty_line(format!("{pre} {path}.").into());
        state.set_empty_pre(pre.into());
        // The full stop rides on the bold piece: a separate piece would
        // take the flex row's gap and read as "Conrod .".
        state.set_empty_bold(format!("{path}.").into());
        state.set_empty_post("".into());
    } else {
        state.set_packages_empty_line("".into());
        state.set_empty_pre("".into());
        state.set_empty_bold("".into());
        state.set_empty_post("".into());
        state.set_pending_note(
            format!(
                "{} {}",
                t(&pending_line(packages), None, None),
                t("Conrod reads each one once.", None, None)
            )
            .into(),
        );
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
        attach(&ctl, mock(), None);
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
    fn what_lightroom_sent_is_rows_with_a_sentence_under_them() {
        let app = window();
        let state = app.global::<LightroomImportState>();
        let packages = pending();
        fill_packages(&state, &packages);
        assert_eq!(packages.len(), 2);
        let rows = state.get_packages();
        assert_eq!(rows.row_count(), 2);
        let first = rows.row_data(0).unwrap();
        assert_eq!(first.name, "Challenge Bathurst");
        assert_eq!(first.line, "64 photos · 7 min ago");
        assert_eq!(
            state.get_pending_note(),
            "Sent 2 times from Lightroom. Conrod reads each one once."
        );
        // Nothing there says where to send from.
        fill_packages(&state, &[]);
        assert_eq!(state.get_packages().row_count(), 0);
        assert_eq!(
            state.get_packages_empty_line(),
            "Nothing from Lightroom yet. In Lightroom, choose Library > Plug-in Extras > Send my stars and flags to Conrod."
        );
        assert_eq!(
            state.get_empty_pre(),
            "Nothing from Lightroom yet. In Lightroom, choose"
        );
        assert_eq!(
            state.get_empty_bold(),
            "Library > Plug-in Extras > Send my stars and flags to Conrod."
        );
        assert_eq!(state.get_empty_post(), "");
    }

    #[test]
    fn a_row_with_no_album_name_is_stars_and_flags_never_a_file_name() {
        let app = window();
        let state = app.global::<LightroomImportState>();
        let packages = vec![PendingPackage {
            name: "flags-Bathurst-1000-1763600000".into(),
            album: None,
            photos: Some(3.0),
            age: Some(60.0),
        }];
        fill_packages(&state, &packages);
        let row = state.get_packages().row_data(0).unwrap();
        assert_eq!(row.name, "Stars and flags");
        assert_eq!(row.line, "3 photos · 1 min ago");
        assert_eq!(
            state.get_pending_note(),
            "Sent once from Lightroom. Conrod reads each one once."
        );
    }

    #[test]
    fn what_the_plug_in_writes_lists_in_the_sheet_as_the_engine_lists_it() {
        // `lightroom_pending` over a flags file the plug-in wrote: the
        // engine's summary of `flags-Bathurst-1000-1763600000.json`.
        let app = window();
        let state = app.global::<LightroomImportState>();
        let value = json!({
            "packages": [{
                "name": "flags-Bathurst-1000-1763600000",
                "album": "Bathurst 1000",
                "photos": 2,
                "age_s": 420,
            }],
        });
        let packages = pending_packages(Some(&value));
        fill_packages(&state, &packages);
        let row = state.get_packages().row_data(0).unwrap();
        assert_eq!(row.name, "Bathurst 1000");
        assert_eq!(row.line, "2 photos · 7 min ago");
        assert_eq!(
            state.get_pending_note(),
            "Sent once from Lightroom. Conrod reads each one once."
        );
    }

    #[test]
    fn the_footer_imports_what_is_waiting_and_says_done_after_a_result() {
        let ctl = sheet();
        let app = ctl.app.upgrade().unwrap();
        let state = app.global::<LightroomImportState>();
        *ctl.packages.borrow_mut() = pending();
        ctl.sync_footer(&state);
        assert_eq!(state.get_import_label(), "Import");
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
        assert_eq!(
            state.get_catalog_hint(),
            "Optional. Close Lightroom Classic first, because it locks the catalog while it is open. Most people never need this: sending from Lightroom is the usual way."
        );
        assert_eq!(state.get_import_label(), "Import");
        assert!(state.get_lede().contains("Challenge Bathurst"));
        // Closing drops the read and the sheet's own answers.
        ctl.dismiss();
        assert!(!state.get_packages_loading());
        assert_eq!(ctl.generation.get(), 1);
    }

    #[test]
    fn switching_source_enables_greycard_and_darktable_without_packages() {
        let ctl = sheet();
        let app = ctl.app.upgrade().unwrap();
        let state = app.global::<LightroomImportState>();
        ctl.source_picked("greycard");
        assert_eq!(state.get_source(), "greycard");
        assert!(state.get_can_import());
        assert!(state.get_catalog_label().contains("library.sqlite"));
        ctl.source_picked("darktable");
        assert_eq!(state.get_source(), "darktable");
        assert!(state.get_can_import());
        assert!(state.get_catalog_label().contains("library.db"));
        ctl.source_picked("lightroom");
        assert_eq!(state.get_source(), "lightroom");
        assert!(!state.get_can_import());
    }
}
