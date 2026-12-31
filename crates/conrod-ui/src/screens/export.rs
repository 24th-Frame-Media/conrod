// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Export sheet (`--sheet export`): what an export puts into each photo's
//! file, before it does.
//!
//! The engine is asked twice when the sheet goes up. The first answer opens no
//! file and is there at once; the second compares each photo with its file and
//! says which of them change, which takes a while on a slow drive. The list
//! holds a row for every photo and pictures only for those in view. The words
//! are `conrod_view::export`'s.
//!
//! An export runs on after the sheet has closed. [`settle`] waits for its end
//! and says how it went.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use conrod_view::engine_text::engine_text_str;
use conrod_view::export::{outcome, readers, view_labels, Photo, Preview, View};
use conrod_view::i18n::t;
use conrod_view::types::Task;
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use super::pictures::{ListPictures, Pic};
use super::{programs, review_sheets, settings};
use crate::bridge::adoption::Adoption;
use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::models::rows::label_color;
use crate::models::write_rows;
use crate::{job_board, App, ExportReader, ExportRow, ExportState, SettingsState, Shell};

/// A row's height in the list, as `export.slint` draws it.
const ROW: f32 = 44.0;
/// The rows that have their pictures: those the list can show at once, and some
/// on either side for the wheel.
const IN_VIEW: usize = 18;
const BESIDE: usize = 6;

thread_local! {
    /// The one Export sheet a window has, for the command pool's reply that
    /// lands on the loop with no `Rc` of its own to use.
    static INSTALLED: RefCell<Option<Rc<ExportCtl>>> = const { RefCell::new(None) };
}

fn installed() -> Option<Rc<ExportCtl>> {
    INSTALLED.with(|slot| slot.borrow().clone())
}

/// An export that runs.
struct Running {
    task: i64,
    album: i64,
}

/// The sheet, and the command pool when an engine is open.
pub struct ExportCtl {
    app: slint::Weak<App>,
    exec: RefCell<Option<Exec>>,
    /// The album the sheet speaks of, and its name.
    job: Cell<i64>,
    album: RefCell<String>,
    /// Bumped when the sheet goes up or down, so late replies are dropped.
    round: Cell<u64>,
    preview: RefCell<Preview>,
    /// The photo behind each row, by its place in the preview.
    shown: RefCell<Vec<usize>>,
    rows: Rc<VecModel<ExportRow>>,
    pictures: ListPictures,
    running: RefCell<Vec<Running>>,
}

/// Install the sheet's callbacks. The window draws the sheet from the start,
/// so this is installed for every run; the engine arrives with [`attach`].
pub fn install(app: &App) -> Rc<ExportCtl> {
    let ctl = Rc::new(ExportCtl {
        app: app.as_weak(),
        exec: RefCell::new(None),
        job: Cell::new(-1),
        album: RefCell::default(),
        round: Cell::new(0),
        preview: RefCell::default(),
        shown: RefCell::default(),
        rows: Rc::default(),
        pictures: ListPictures::default(),
        running: RefCell::default(),
    });
    INSTALLED.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));
    app.global::<ExportState>()
        .set_rows(ModelRc::from(ctl.rows.clone()));
    ExportCtl::wire(&ctl);
    ctl
}

/// Attach the running engine and the album it speaks of. A sheet that is
/// already up (the `--sheet export` demo) looks now.
pub fn attach(ctl: &Rc<ExportCtl>, engine: Arc<dyn EngineApi>, adopt: Option<&Adoption>) {
    let Some(app) = ctl.app.upgrade() else {
        return;
    };
    let (job, album) = review_sheets::album_of(&app, &review_sheets::jobs(&engine, adopt));
    ctl.job.set(job);
    *ctl.album.borrow_mut() = album;
    *ctl.exec.borrow_mut() = Some(Exec::new(engine));
    if app.global::<Shell>().get_sheet_export() {
        ctl.opened();
    }
}

fn close(app: &App) {
    let shell = app.global::<Shell>();
    shell.set_sheet_export(false);
    shell.set_sheet("".into());
}

impl ExportCtl {
    fn wire(ctl: &Rc<ExportCtl>) {
        let Some(app) = ctl.app.upgrade() else {
            return;
        };
        let state = app.global::<ExportState>();
        let own = ctl.clone();
        state.on_opened(move || own.opened());
        let own = ctl.clone();
        state.on_dismissed(move || own.dismissed());
        let own = ctl.clone();
        state.on_view_picked(move |view| own.view_picked(&view));
        let own = ctl.clone();
        state.on_lightroom_car_collections_toggled(move |on| own.toggle_car_collections(on));
        let own = ctl.clone();
        state.on_looked(move || own.look());
        let own = ctl.clone();
        state.on_export_files(move || own.export());
        let weak = ctl.app.clone();
        state.on_settings_asked(move || {
            if let Some(app) = weak.upgrade() {
                close(&app);
                app.global::<Shell>().invoke_set_page("settings".into());
                app.global::<SettingsState>()
                    .invoke_pick_section("files".into());
            }
        });
        let weak = ctl.app.clone();
        state.on_stepped(move |dir| {
            if let Some(app) = weak.upgrade() {
                crate::dispatch_tab(&app, dir);
            }
        });
    }

    fn opened(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let job = review_sheets::current_job(&app, self.job.get());
        self.job.set(job);
        if let Some(album) = review_sheets::album_label(&app, job) {
            *self.album.borrow_mut() = album;
        }
        self.start_over();
        // What is known without asking: the sheet has its size from the start.
        let state = app.global::<ExportState>();
        let photos = job_board::job_of(job).map_or(0, |job| job.total);
        state.set_lede(self.album.borrow().as_str().into());
        state.set_total(photos as i32);
        state.set_view(View::Changes.id().into());
        state.set_list_y(0.0);
        state.set_error("".into());
        state.set_checking(self.exec.borrow().is_some());
        state.set_can_export(false);
        state.set_action(Preview::default().action().into());
        self.name_views(&state);
        self.show_readers(&app);
        self.ask(&app, false);
        self.ask(&app, true);
    }

    fn dismissed(&self) {
        self.start_over();
    }

    /// Another round with an empty list: replies and pictures of the last one
    /// are not wanted any more.
    fn start_over(&self) {
        self.round.set(self.round.get() + 1);
        *self.preview.borrow_mut() = Preview::default();
        self.shown.borrow_mut().clear();
        self.rows.set_vec(Vec::new());
        self.pictures.rest();
    }

    /// Have the engine say what an export would write, and with `compare` what
    /// of it is not in the files yet.
    fn ask(&self, app: &App, compare: bool) {
        let exec = self.exec.borrow();
        let Some(exec) = exec.as_ref() else {
            return;
        };
        let args = json!({ "jobId": self.job.get(), "compare": compare });
        let round = self.round.get();
        let land = move |app: &App, reply| {
            if let Some(ctl) = installed().filter(|ctl| ctl.round.get() == round) {
                ctl.landed(app, compare, reply);
            }
        };
        exec.run_or(
            app,
            move |engine| -> anyhow::Result<Preview> {
                Ok(serde_json::from_value(engine.call("write_preview", args)?)?)
            },
            land,
            move |app| {
                land(
                    app,
                    Err(anyhow::anyhow!("the engine failed on this command")),
                )
            },
        );
    }

    fn landed(&self, app: &App, compared: bool, reply: anyhow::Result<Preview>) {
        let state = app.global::<ExportState>();
        if compared {
            state.set_checking(false);
        }
        match reply {
            // The quick answer says nothing new after the thorough one.
            Ok(_) if !compared && !state.get_checking() => return,
            Ok(preview) => *self.preview.borrow_mut() = preview,
            Err(error) if compared => {
                state.set_error(engine_text_str(&error.to_string()).into());
            }
            Err(_) => return,
        }
        self.show(app);
    }

    fn show(&self, app: &App) {
        let state = app.global::<ExportState>();
        {
            let preview = self.preview.borrow();
            state.set_lede(preview.lede(&self.album.borrow()).into());
            state.set_total(preview.photos.len() as i32);
            state.set_stars(preview.stars);
            state.set_labels(preview.label);
            state.set_place(if preview.photos.is_empty() {
                Default::default()
            } else {
                preview.place().into()
            });
            state.set_action(preview.action().into());
            state.set_can_export(preview.worth_it());
        }
        self.name_views(&state);
        self.show_readers(app);
        self.fill(&state);
    }

    fn name_views(&self, state: &ExportState) {
        let labels = view_labels(self.preview.borrow().changed, state.get_total() as usize);
        state.set_view_labels(review_sheets::model(
            labels.into_iter().map(Into::into).collect(),
        ));
    }

    fn show_readers(&self, app: &App) {
        let saved = settings::current().unwrap_or_default();
        let on = |key: &str| saved.get(key).and_then(Value::as_bool).unwrap_or(false);
        let readers = readers(
            &programs::known(),
            on("greycard_sync"),
            on("lightroom_bridge"),
        );
        let state = app.global::<ExportState>();
        state.set_lightroom_car_collections(on("lightroom_car_collections"));
        state.set_readers(review_sheets::model(
            readers
                .into_iter()
                .map(|(name, line)| ExportReader {
                    name: name.into(),
                    line: line.into(),
                })
                .collect(),
        ));
    }

    fn toggle_car_collections(&self, on: bool) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        app.global::<ExportState>()
            .set_lightroom_car_collections(on);
        let exec = self.exec.borrow();
        let Some(exec) = exec.as_ref() else {
            return;
        };
        exec.call(
            &app,
            "save_settings",
            json!({ "lightroom_car_collections": on }),
            |app, reply| {
                if let Ok(saved) = reply {
                    settings::saved(app, &saved);
                }
            },
        );
    }

    /// Write the list for the view that is up.
    fn fill(&self, state: &ExportState) {
        {
            let preview = self.preview.borrow();
            let shown = preview.shown(View::parse(&state.get_view()));
            write_rows(
                &self.rows,
                shown
                    .iter()
                    .map(|at| self.row(&preview.photos[*at]))
                    .collect(),
            );
            *self.shown.borrow_mut() = shown;
        }
        self.look();
    }

    fn row(&self, photo: &Photo) -> ExportRow {
        let line = photo.line();
        let label = photo.label.as_deref().map(str::to_lowercase);
        let picture = self.pictures.get(Pic::Photo(photo.id));
        ExportRow {
            id: photo.id as i32,
            file: line.file.into(),
            lit: line.lit.into(),
            unlit: line.unlit.into(),
            rejected: line.rejected,
            stars_kept: line.stars_kept,
            label: line.label.into(),
            label_color: label_color(label.as_deref()),
            label_kept: line.label_kept,
            words: line.words.into(),
            standing: match photo.change {
                Some(true) => t("To write", None, None),
                Some(false) => t("Up to date", None, None),
                None => String::new(),
            }
            .into(),
            changes: photo.change == Some(true),
            tip: line.tip.into(),
            has_picture: picture.is_some(),
            picture: picture.unwrap_or_default(),
        }
    }

    fn view_picked(&self, view: &str) {
        if let Some(app) = self.app.upgrade() {
            let state = app.global::<ExportState>();
            state.set_view(View::parse(view).id().into());
            state.set_list_y(0.0);
            self.fill(&state);
        }
    }

    /// Give the rows in view their pictures, and let go of all others.
    fn look(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let preview = self.preview.borrow();
        let shown = self.shown.borrow();
        let first = (-app.global::<ExportState>().get_list_y() / ROW).max(0.0) as usize;
        let view = first.saturating_sub(BESIDE).min(shown.len())
            ..(first + IN_VIEW + BESIDE).min(shown.len());
        self.pictures.look(
            view,
            |at| {
                let photo = &preview.photos[shown[at]];
                let thumb = photo.thumb.as_ref().map(PathBuf::from);
                thumb
                    .map(|thumb| (Pic::Photo(photo.id), thumb))
                    .into_iter()
                    .collect()
            },
            |at, picture| self.picture(at, picture),
            || {
                if let Some(ctl) = installed() {
                    ctl.look();
                }
            },
        );
    }

    fn picture(&self, at: usize, picture: Option<slint::Image>) {
        let Some(mut row) = self.rows.row_data(at) else {
            return;
        };
        if row.has_picture != picture.is_some() {
            row.has_picture = picture.is_some();
            row.picture = picture.unwrap_or_default();
            self.rows.set_row_data(at, row);
        }
    }

    /// Write the files. The sheet closes and the export runs on.
    fn export(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let album = self.job.get();
        if let Some(exec) = self.exec.borrow().as_ref() {
            exec.call(
                &app,
                "write",
                json!({ "jobId": album }),
                move |app, reply| match reply {
                    Ok(reply) => {
                        if let (Some(ctl), Some(task)) = (installed(), reply["task"].as_i64()) {
                            ctl.running.borrow_mut().push(Running { task, album });
                        }
                    }
                    Err(error) => crate::toast(app, &engine_text_str(&error.to_string()), true),
                },
            );
        }
        close(&app);
    }
}

/// Say how an export went once it is over. The shell calls this on its tick.
pub fn settle(app: &App) {
    let Some(ctl) = installed().filter(|ctl| !ctl.running.borrow().is_empty()) else {
        return;
    };
    let tasks = job_board::status_tasks(app);
    let newest = tasks.iter().map(|task| task.id).max();
    let mut over = Vec::new();
    ctl.running.borrow_mut().retain(|export| {
        match tasks.iter().find(|task| task.id == export.task) {
            Some(task) if matches!(task.state.as_str(), "done" | "failed" | "cancelled") => {
                over.push((export.album, task.clone()));
                false
            }
            Some(_) => true,
            // The engine keeps its last few, and has let go of this one.
            None => newest.is_none_or(|newest| newest <= export.task),
        }
    });
    for (album, task) in over {
        tell(app, album, &task);
    }
}

fn tell(app: &App, album: i64, task: &Task) {
    let (mut words, bad) = outcome(task);
    if review_sheets::current_job(app, album) != album {
        if let Some(name) = review_sheets::album_label(app, album) {
            words = format!("{name}: {words}");
        }
    }
    if task.state == "done" && programs::known().greycard.ui_found {
        crate::toast_offer(
            app,
            &words,
            &t("Open in Greycard", None, None),
            move |app| {
                programs::open_album(app, album);
            },
        );
    } else {
        crate::toast(app, &words, bad);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use slint::platform::WindowEvent;
    use slint::LogicalPosition;
    use std::time::{Duration, Instant};

    fn mock() -> Arc<dyn EngineApi> {
        crate::bridge::mock::Mock::new(None, "review")
    }

    fn settle_layout(app: &App) {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
    }

    fn at(app: &App, label: &str) -> bool {
        settle_layout(app);
        i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label)
            .next()
            .is_some()
    }

    fn said(engine: &Arc<dyn EngineApi>, compare: bool) -> anyhow::Result<Preview> {
        let args = json!({ "jobId": 1, "compare": compare });
        Ok(serde_json::from_value(engine.call("write_preview", args)?)?)
    }

    /// The sheet up over Review, before the engine has said anything: with no
    /// event loop a reply lands only where a test hands it in.
    fn sheet() -> (App, Rc<ExportCtl>, Arc<dyn EngineApi>) {
        let app = window();
        app.global::<crate::AppState>().set_page("review".into());
        let engine = mock();
        job_board::set_rows(vec![conrod_view::types::Job {
            id: 1,
            label: "Challenge Bathurst".into(),
            total: 64,
            ..Default::default()
        }]);
        let ctl = install(&app);
        attach(&ctl, engine.clone(), None);
        app.global::<Shell>().set_sheet_export(true);
        settle_layout(&app);
        assert_eq!(
            ctl.round.get(),
            1,
            "the sheet looks as it comes up, and once"
        );
        (app, ctl, engine)
    }

    fn files(app: &App) -> Vec<String> {
        let rows = app.global::<ExportState>().get_rows();
        rows.iter().map(|row| row.file.to_string()).collect()
    }

    #[test]
    fn the_sheet_opens_at_once_and_then_lists_the_files_that_change() {
        let (app, ctl, engine) = sheet();
        let state = app.global::<ExportState>();
        assert!(state.get_checking() && !state.get_can_export());
        assert_eq!(state.get_lede(), "Challenge Bathurst");
        assert_eq!(state.get_total(), 64, "known from the album list");

        ctl.landed(&app, false, said(&engine, false));
        assert!(state.get_checking(), "the files are still being compared");
        assert!(state.get_can_export(), "nobody has to wait for that");
        assert_eq!(state.get_total(), 64);
        assert!(files(&app).is_empty());
        for label in [
            "To write",
            "All 64",
            "Change what is written",
            "Cancel",
            "Export",
            "Close",
        ] {
            assert!(at(&app, label), "no control named {label}");
        }

        ctl.landed(&app, true, said(&engine, true));
        assert!(!state.get_checking());
        let changes = files(&app);
        assert_eq!(
            state.get_action(),
            format!("Export {} files", changes.len())
        );
        assert!(at(&app, &format!("To write {}", changes.len())));
        assert!(!changes.is_empty() && changes.len() < 64);
        assert!(state.get_rows().iter().all(|row| row.changes));
        assert!(
            state.get_lede().starts_with("Challenge Bathurst · "),
            "{}",
            state.get_lede()
        );

        // A quick answer that comes late does not take that back.
        ctl.landed(&app, false, said(&engine, false));
        assert_eq!(files(&app), changes);

        state.invoke_view_picked("all".into());
        assert_eq!(files(&app).len(), 64);
        let rows = state.get_rows();
        assert!(rows.iter().any(|row| row.standing == "Up to date"));
        assert!(rows.iter().any(|row| row.standing == "To write"));
    }

    #[test]
    fn only_the_rows_in_view_are_built() {
        let (app, ctl, engine) = sheet();
        ctl.landed(&app, true, said(&engine, true));
        let state = app.global::<ExportState>();
        state.invoke_view_picked("all".into());
        let all = files(&app);
        assert!(at(&app, &all[0]));
        assert!(!at(&app, &all[60]), "far below the list's foot");
        state.set_list_y(-ROW * 48.0);
        assert!(at(&app, &all[50]));
        assert!(!at(&app, &all[0]));
        // Another view starts at its top.
        state.invoke_view_picked("changes".into());
        assert_eq!(state.get_list_y(), 0.0);
    }

    #[test]
    fn an_album_that_is_written_has_nothing_to_export() {
        let (app, ctl, engine) = sheet();
        engine
            .call("write", json!({ "jobId": 1 }))
            .expect("the mock writes");
        ctl.landed(&app, true, said(&engine, true));
        let state = app.global::<ExportState>();
        assert!(!state.get_can_export());
        assert_eq!(state.get_action(), "Export");
        assert!(files(&app).is_empty());
        assert!(at(&app, "Every file is up to date"));
        state.invoke_view_picked("all".into());
        assert_eq!(files(&app).len(), 64);
    }

    #[test]
    fn a_look_that_fails_says_why_and_leaves_the_export_open() {
        let (app, ctl, engine) = sheet();
        ctl.landed(&app, false, said(&engine, false));
        ctl.landed(&app, true, Err(anyhow::anyhow!("The disk is gone")));
        let state = app.global::<ExportState>();
        assert!(!state.get_checking());
        assert!(at(&app, "The disk is gone"));
        assert!(state.get_can_export());
    }

    #[test]
    fn closing_lets_go_of_the_list_and_of_late_replies() {
        let (app, ctl, engine) = sheet();
        ctl.landed(&app, true, said(&engine, true));
        let round = ctl.round.get();
        ctl.dismissed();
        assert_ne!(ctl.round.get(), round, "what comes now is another round's");
        assert!(files(&app).is_empty());
        assert!(!ctl.pictures.waiting());
    }

    #[test]
    fn a_picture_is_held_only_while_its_row_is_near() {
        let _serial = crate::images::test_serial();
        let (app, ctl, engine) = sheet();
        let dir = std::env::temp_dir().join(format!("conrod-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("thumb.jpg");
        image::RgbImage::from_pixel(90, 60, image::Rgb([40, 180, 90]))
            .save_with_format(&file, image::ImageFormat::Jpeg)
            .unwrap();
        let mut preview = said(&engine, true).unwrap();
        for photo in &mut preview.photos {
            photo.thumb = Some(file.to_string_lossy().into());
        }
        ctl.landed(&app, true, Ok(preview));
        let state = app.global::<ExportState>();
        state.invoke_view_picked("all".into());
        assert!(ctl.pictures.waiting(), "the pictures are on their way");
        let has = |at: usize| state.get_rows().row_data(at).unwrap().has_picture;
        let wait = |at: usize| {
            let until = Instant::now() + Duration::from_secs(20);
            while !has(at) {
                assert!(Instant::now() < until, "no picture for row {at}");
                ctl.look();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait(0);
        wait(IN_VIEW);
        assert!(!has(60));
        state.set_list_y(-ROW * 46.0);
        ctl.look();
        wait(60);
        assert!(!has(0), "long out of view");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_export_says_how_it_ended_and_offers_the_album_to_greycard() {
        let (app, ctl, _) = sheet();
        crate::wire_notes(&app);
        let shell = app.global::<Shell>();
        shell.set_job(1);
        shell.set_albums(review_sheets::model(vec![
            crate::AlbumRow {
                id: 1,
                label: "Bathurst".into(),
                ..Default::default()
            },
            crate::AlbumRow {
                id: 2,
                label: "Island".into(),
                ..Default::default()
            },
        ]));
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
        let notes = || -> Vec<(String, bool, String)> {
            let notes = shell.get_toasts();
            notes
                .iter()
                .map(|note| (note.text.to_string(), note.bad, note.action.to_string()))
                .collect()
        };
        let mut found = conrod_view::programs::Programs::default();
        found.greycard.ui_found = true;
        programs::set(&app, found);

        for (task, album) in [(7, 1), (8, 2), (9, 1)] {
            ctl.running.borrow_mut().push(Running { task, album });
        }
        // The status has not heard of them yet, then they run.
        tasks(vec![(3, "done", "", "")]);
        settle(&app);
        tasks(vec![
            (7, "running", "", ""),
            (8, "running", "", ""),
            (9, "running", "", ""),
        ]);
        settle(&app);
        assert!(notes().is_empty());
        assert_eq!(ctl.running.borrow().len(), 3);

        tasks(vec![
            (7, "done", "3 of 64 files written", ""),
            (
                8,
                "failed",
                "0 of 9 files written",
                "/p/a.CR3: Permission denied (os error 13)",
            ),
            (9, "running", "", ""),
        ]);
        settle(&app);
        assert_eq!(
            notes(),
            [
                (
                    "3 files written".to_string(),
                    false,
                    "Open in Greycard".to_string()
                ),
                (
                    "Island: 0 files written, one could not be: Permission denied".to_string(),
                    true,
                    String::new()
                ),
            ]
        );
        settle(&app);
        assert_eq!(notes().len(), 2, "each is told once");

        // One the engine has let go of is not waited for.
        tasks(vec![(31, "done", "", "")]);
        settle(&app);
        assert!(ctl.running.borrow().is_empty());
        assert_eq!(notes().len(), 2);
    }

    #[test]
    fn the_way_to_what_is_written_closes_the_sheet() {
        let (app, _ctl, _) = sheet();
        let asked = Rc::new(RefCell::new(String::new()));
        let page = asked.clone();
        app.global::<Shell>()
            .on_set_page(move |id| *page.borrow_mut() = id.to_string());
        app.global::<ExportState>().invoke_settings_asked();
        assert_eq!(*asked.borrow(), "settings");
        assert!(!app.global::<Shell>().get_sheet_export());
    }
}
