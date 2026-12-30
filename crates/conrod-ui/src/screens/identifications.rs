// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Identifications sheet (`--sheet identifications`): what was read on the
//! album's subjects, for somebody to look over and accept.
//!
//! `conrod_view::identified` words each subject and says which of them need a
//! look; those stand first, and without a tick. What the user ticks, where the
//! wall is scrolled and the order of the cards stay while the album is the same,
//! so a card can lead to its photo in the loupe and the sheet can come up again.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use conrod_view::engine_text::engine_text_str;
use conrod_view::i18n::{fmt_number, t, tn};
use conrod_view::identified::{
    action, in_place, lede, readings, ticked_line, view_labels, Reading,
};
use conrod_view::job_state::JobStatus;
use conrod_view::types::Identified;
use serde_json::json;
use slint::{ComponentHandle, Model, ModelRc, TimerMode, VecModel};

use super::pictures::{ListPictures, Pic};
use super::{review, review_sheets};
use crate::bridge::adoption::Adoption;
use crate::bridge::api::Api;
use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::models::write_rows;
use crate::{job_board, App, IdentificationsState, ReadingCard, Shell};

/// How many cards on either side of those in view have their pictures too.
const BESIDE: usize = 8;
/// How often the album is read again while Conrod still adds to it.
const AGAIN: Duration = Duration::from_secs(4);

thread_local! {
    /// The one Identifications sheet a window has, for the command pool's reply
    /// that lands on the loop with no `Rc` of its own to use.
    static INSTALLED: RefCell<Option<Rc<IdentificationsCtl>>> = const { RefCell::new(None) };
}

fn installed() -> Option<Rc<IdentificationsCtl>> {
    INSTALLED.with(|slot| slot.borrow().clone())
}

/// The sheet, and the command pool when an engine is open.
pub struct IdentificationsCtl {
    app: slint::Weak<App>,
    exec: RefCell<Option<Exec>>,
    /// The album the sheet speaks of, and its name.
    job: Cell<i64>,
    album: RefCell<String>,
    /// Bumped when the sheet goes up or down, so late replies are dropped.
    round: Cell<u64>,
    /// The album is being read.
    asking: Cell<bool>,
    /// It has been read, as far as the sheet knows.
    known: Cell<bool>,
    readings: RefCell<Vec<Reading>>,
    /// The ticks set or taken by hand, by subject. Any other has one where
    /// Conrod is sure of it.
    by_hand: RefCell<HashMap<i64, bool>>,
    cards: Rc<VecModel<ReadingCard>>,
    /// The reading on each card, by its place in `readings`.
    shown: RefCell<Vec<usize>>,
    /// The first card in view, and how many fit.
    view: Cell<(usize, usize)>,
    pictures: ListPictures,
    again: slint::Timer,
}

/// Install the sheet's callbacks. The window draws the sheet from the start,
/// so this is installed for every run; the engine arrives with [`attach`].
pub fn install(app: &App) -> Rc<IdentificationsCtl> {
    let ctl = Rc::new(IdentificationsCtl {
        app: app.as_weak(),
        exec: RefCell::new(None),
        job: Cell::new(-1),
        album: RefCell::default(),
        round: Cell::new(0),
        asking: Cell::new(false),
        known: Cell::new(false),
        readings: RefCell::default(),
        by_hand: RefCell::default(),
        cards: Rc::default(),
        shown: RefCell::default(),
        view: Cell::new((0, 24)),
        pictures: ListPictures::default(),
        again: slint::Timer::default(),
    });
    INSTALLED.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));
    app.global::<IdentificationsState>()
        .set_cards(ModelRc::from(ctl.cards.clone()));
    IdentificationsCtl::wire(&ctl);
    ctl
}

/// Attach the running engine and the album it speaks of. A sheet that is
/// already up (the `--sheet identifications` demo) reads now.
pub fn attach(ctl: &Rc<IdentificationsCtl>, engine: Arc<dyn EngineApi>, adopt: Option<&Adoption>) {
    let Some(app) = ctl.app.upgrade() else {
        return;
    };
    let (job, album) = review_sheets::album_of(&app, &review_sheets::jobs(&engine, adopt));
    ctl.job.set(job);
    *ctl.album.borrow_mut() = album;
    *ctl.exec.borrow_mut() = Some(Exec::new(engine));
    if app.global::<Shell>().get_sheet_identifications() {
        ctl.opened();
    }
}

fn close(app: &App) {
    let shell = app.global::<Shell>();
    shell.set_sheet_identifications(false);
    shell.set_sheet("".into());
}

/// Say why a command did not work, and open the button for another go.
fn failed(app: &App, why: &str) {
    crate::toast(app, why, true);
    if let Some(ctl) = installed() {
        ctl.count(app);
    }
}

/// Accept what was read on these subjects of `album`, and have Known vehicles
/// learn its cars.
pub(super) fn accept(api: &Api, album: i64, ids: &[i64]) -> anyhow::Result<()> {
    if !ids.is_empty() {
        api.accept_identifications(ids)?;
    }
    api.seed_known(album)?;
    Ok(())
}

/// These subjects were accepted: show it, and offer the way back.
pub(super) fn accepted(app: &App, album: i64, ids: Vec<i64>) {
    review::read_again();
    if let Some(ctl) = installed() {
        ctl.mark(app, album, &ids, true);
    }
    let text = tn(
        "{n} subject accepted",
        "{n} subjects accepted",
        ids.len() as f64,
        Some(&[("n", fmt_number(ids.len() as f64))]),
        None,
    );
    crate::toast_offer(app, &text, &t("Undo", None, None), move |app| {
        let Some(ctl) = installed() else { return };
        let taken = ids.clone();
        ctl.ask(
            app,
            move |api| {
                api.bulk_edit(&taken, json!({ "reviewed": false }))
                    .map(|_| ())
            },
            move |app, ctl, ()| {
                review::read_again();
                ctl.mark(app, album, &ids, false);
            },
        );
    });
}

impl IdentificationsCtl {
    fn wire(ctl: &Rc<IdentificationsCtl>) {
        let Some(app) = ctl.app.upgrade() else {
            return;
        };
        let state = app.global::<IdentificationsState>();
        // Each callback is one method of the sheet's.
        macro_rules! on {
            ($signal:ident, |$sheet:ident $(, $arg:ident)*| $body:expr) => {{
                let own = ctl.clone();
                state.$signal(move |$($arg),*| {
                    let $sheet = &own;
                    $body;
                });
            }};
        }
        on!(on_opened, |sheet| sheet.opened());
        on!(on_dismissed, |sheet| sheet.dismissed());
        on!(on_view_picked, |sheet, view| sheet.pick_view(&view));
        on!(on_looked, |sheet, first, fits| {
            sheet
                .view
                .set((first.max(0) as usize, fits.max(0) as usize));
            sheet.look();
        });
        on!(on_ticked, |sheet, row| sheet.tick(row));
        on!(on_all_toggled, |sheet| sheet.tick_all());
        on!(on_photo_opened, |sheet, row| sheet.open_photo(row));
        on!(on_accepted, |sheet| sheet.accept_ticked());
        let weak = ctl.app.clone();
        state.on_stepped(move |dir| {
            if let Some(app) = weak.upgrade() {
                crate::dispatch_tab(&app, dir);
            }
        });
    }

    /// The sheet went up: show what is known from the last time, and ask again.
    fn opened(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = app.global::<IdentificationsState>();
        let job = review_sheets::current_job(&app, self.job.get());
        if self.job.replace(job) != job {
            self.known.set(false);
            self.readings.borrow_mut().clear();
            self.by_hand.borrow_mut().clear();
        }
        if !self.known.get() {
            state.set_view("open".into());
            state.set_wall_y(0.0);
            state.set_cursor(-1);
        }
        if let Some(album) = review_sheets::album_label(&app, job) {
            *self.album.borrow_mut() = album;
        }
        self.round.set(self.round.get() + 1);
        self.asking.set(false);
        self.read(&app);
        self.show(&app);
        state.set_called(state.get_called() + 1);
        self.again.start(TimerMode::Repeated, AGAIN, || {
            if let Some(ctl) = installed() {
                if let Some(app) = ctl.app.upgrade().filter(|app| ctl.at_work(app)) {
                    ctl.read(&app);
                }
            }
        });
    }

    fn dismissed(&self) {
        self.round.set(self.round.get() + 1);
        self.again.stop();
        self.view_pictures(0..0);
    }

    /// Whether Conrod is still reading the album's subjects.
    fn at_work(&self, app: &App) -> bool {
        job_board::state_of(app, self.job.get())
            .is_some_and(|state| state.status == JobStatus::Running && !state.exporting())
    }

    /// Run `work` with the engine, then `done` on the window's thread. What goes
    /// wrong is said in a note.
    fn ask<T: Send + 'static>(
        &self,
        app: &App,
        work: impl FnOnce(&Api) -> anyhow::Result<T> + Send + 'static,
        done: impl FnOnce(&App, &IdentificationsCtl, T) + Send + 'static,
    ) {
        let exec = self.exec.borrow();
        let Some(exec) = exec.as_ref() else {
            return;
        };
        exec.run_or(
            app,
            move |engine| work(&Api::new(engine)),
            move |app, reply| match (reply, installed()) {
                (Ok(value), Some(ctl)) => done(app, &ctl, value),
                (Err(error), _) => failed(app, &engine_text_str(&error.to_string())),
                _ => {}
            },
            |app| failed(app, &t("That did not work. Try it again.", None, None)),
        );
    }

    /// Ask what was read on the album. One question at a time.
    fn read(&self, app: &App) {
        let exec = self.exec.borrow();
        let Some(exec) = exec.as_ref().filter(|_| !self.asking.get()) else {
            return;
        };
        self.asking.set(true);
        let (job, round) = (self.job.get(), self.round.get());
        let land = move |app: &App, reply| {
            if let Some(ctl) = installed().filter(|ctl| ctl.round.get() == round) {
                ctl.landed(app, reply);
            }
        };
        exec.run_or(
            app,
            move |engine| -> anyhow::Result<Vec<Reading>> {
                let found: Identified = serde_json::from_value(Api::new(engine).identified(job)?)?;
                Ok(readings(&found.rows))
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

    fn landed(&self, app: &App, reply: anyhow::Result<Vec<Reading>>) {
        self.asking.set(false);
        let state = app.global::<IdentificationsState>();
        match reply {
            Ok(now) => {
                let now = in_place(&self.readings.borrow(), now);
                // With nothing left to check, what there is to see is all of it.
                if !self.known.replace(true) && now.iter().all(|reading| reading.accepted) {
                    state.set_view("all".into());
                }
                *self.readings.borrow_mut() = now;
            }
            // What is on the wall stays; the next look may work.
            Err(_) if self.known.get() => return,
            Err(error) => {
                state.set_reading(false);
                state.set_empty_title(t("What was read could not be loaded", None, None).into());
                state.set_empty_text(engine_text_str(&error.to_string()).into());
                return;
            }
        }
        self.show(app);
    }

    /// Whether a subject has its tick.
    fn ticked(&self, reading: &Reading) -> bool {
        let by_hand = self.by_hand.borrow().get(&reading.id).copied();
        !reading.accepted && by_hand.unwrap_or(reading.doubt.is_empty())
    }

    /// Put the subjects of the view that is picked on the wall.
    fn show(&self, app: &App) {
        let state = app.global::<IdentificationsState>();
        let all = state.get_view() == "all";
        {
            let readings = self.readings.borrow();
            let shown: Vec<usize> = (0..readings.len())
                .filter(|at| all || !readings[*at].accepted)
                .collect();
            write_rows(
                &self.cards,
                shown.iter().map(|at| self.card(&readings[*at])).collect(),
            );
            state.set_cursor(state.get_cursor().min(shown.len() as i32 - 1));
            state.set_reading(!self.known.get() && self.asking.get());
            state.set_total(readings.len() as i32);
            let (title, text) = if readings.is_empty() {
                (
                    t("Nothing read yet", None, None),
                    t(
                        "Numbers, plates and cars show up here once Conrod has read them.",
                        None,
                        None,
                    ),
                )
            } else {
                (t("Everything is accepted", None, None), String::new())
            };
            state.set_empty_title(title.into());
            state.set_empty_text(text.into());
            *self.shown.borrow_mut() = shown;
        }
        self.count(app);
        self.look();
    }

    fn card(&self, reading: &Reading) -> ReadingCard {
        let pics = [Pic::Crop(reading.id), Pic::Photo(reading.photo)];
        let picture = pics.into_iter().find_map(|pic| self.pictures.get(pic));
        ReadingCard {
            id: reading.id as i32,
            name: reading.name.as_str().into(),
            more: reading.more.as_str().into(),
            sure: reading.sure.as_str().into(),
            doubt: reading.doubt.as_str().into(),
            ticked: self.ticked(reading),
            accepted: reading.accepted,
            has_picture: picture.is_some(),
            picture: picture.unwrap_or_default(),
        }
    }

    /// The words round the wall, which count the subjects and their ticks.
    fn count(&self, app: &App) {
        let state = app.global::<IdentificationsState>();
        let readings = self.readings.borrow();
        let open = readings.iter().filter(|reading| !reading.accepted).count();
        let on = readings
            .iter()
            .filter(|reading| self.ticked(reading))
            .count();
        state.set_lede(lede(&self.album.borrow(), readings.len(), self.at_work(app)).into());
        let labels = view_labels(open, readings.len());
        state.set_view_labels(review_sheets::model(
            labels.into_iter().map(Into::into).collect(),
        ));
        state.set_line(ticked_line(on, open).into());
        state.set_can_tick(open > 0);
        state.set_all_ticked(open > 0 && on == open);
        state.set_some_ticked(on > 0 && on < open);
        state.set_action(action(on).into());
        state.set_can_accept(on > 0);
    }

    fn pick_view(&self, view: &str) {
        if let Some(app) = self.app.upgrade() {
            let state = app.global::<IdentificationsState>();
            state.set_view(view.into());
            state.set_wall_y(0.0);
            state.set_cursor(-1);
            self.show(&app);
        }
    }

    fn tick(&self, row: i32) {
        let (Some(app), Some(at)) = (self.app.upgrade(), self.reading_at(row)) else {
            return;
        };
        {
            let readings = self.readings.borrow();
            let reading = &readings[at];
            if reading.accepted {
                return;
            }
            let on = !self.ticked(reading);
            self.by_hand.borrow_mut().insert(reading.id, on);
            self.cards.set_row_data(row as usize, self.card(reading));
        }
        self.count(&app);
    }

    fn tick_all(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        {
            let readings = self.readings.borrow();
            let open = || readings.iter().filter(|reading| !reading.accepted);
            let on = !open().all(|reading| self.ticked(reading));
            let ids: Vec<i64> = open().map(|reading| reading.id).collect();
            self.by_hand
                .borrow_mut()
                .extend(ids.into_iter().map(|id| (id, on)));
        }
        self.show(&app);
    }

    fn reading_at(&self, row: i32) -> Option<usize> {
        usize::try_from(row)
            .ok()
            .and_then(|row| self.shown.borrow().get(row).copied())
    }

    /// Go to a subject's photo, with the subject open in the inspector.
    fn open_photo(&self, row: i32) {
        let (Some(app), Some(at)) = (self.app.upgrade(), self.reading_at(row)) else {
            return;
        };
        let (photo, subject) = {
            let reading = &self.readings.borrow()[at];
            (reading.photo, reading.id)
        };
        close(&app);
        review::open_subject(&app, photo, subject);
    }

    fn accept_ticked(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let ids: Vec<i64> = {
            let readings = self.readings.borrow();
            let ticked = readings.iter().filter(|reading| self.ticked(reading));
            ticked.map(|reading| reading.id).collect()
        };
        if ids.is_empty() {
            return;
        }
        // One press is one acceptance: the next count opens the button again.
        app.global::<IdentificationsState>().set_can_accept(false);
        let album = self.job.get();
        let work = ids.clone();
        self.ask(
            &app,
            move |api| accept(api, album, &work),
            move |app, ctl, ()| ctl.took(app, album, ids),
        );
    }

    /// The ticked ones are accepted. The sheet stays for as long as there is
    /// something left to look at.
    fn took(&self, app: &App, album: i64, ids: Vec<i64>) {
        accepted(app, album, ids);
        if self.job.get() != album {
            return;
        }
        if self
            .readings
            .borrow()
            .iter()
            .all(|reading| reading.accepted)
        {
            close(app);
        } else {
            app.global::<IdentificationsState>().set_wall_y(0.0);
        }
    }

    /// These subjects of `album` were accepted, or are not any more.
    fn mark(&self, app: &App, album: i64, ids: &[i64], accepted: bool) {
        if self.job.get() != album {
            return;
        }
        let ids: HashSet<i64> = ids.iter().copied().collect();
        for reading in self.readings.borrow_mut().iter_mut() {
            if ids.contains(&reading.id) {
                reading.accepted = accepted;
            }
        }
        self.show(app);
    }

    /// Give the cards in view their pictures, and let go of all others.
    fn look(&self) {
        let (first, fits) = self.view.get();
        let count = self.shown.borrow().len();
        let open = self
            .app
            .upgrade()
            .is_some_and(|app| app.global::<Shell>().get_sheet_identifications());
        self.view_pictures(if open {
            first.saturating_sub(BESIDE).min(count)..(first + fits + BESIDE).min(count)
        } else {
            0..0
        });
    }

    fn view_pictures(&self, view: std::ops::Range<usize>) {
        let readings = self.readings.borrow();
        let shown = self.shown.borrow();
        self.pictures.look(
            view,
            |at| pics(&readings[shown[at]]),
            |at, picture| {
                let Some(mut card) = self.cards.row_data(at) else {
                    return;
                };
                if card.has_picture != picture.is_some() {
                    card.has_picture = picture.is_some();
                    card.picture = picture.unwrap_or_default();
                    self.cards.set_row_data(at, card);
                }
            },
            || {
                if let Some(ctl) = installed() {
                    ctl.look();
                }
            },
        );
    }
}

/// What a card shows: the subject's close-up, or its photo where there is none.
fn pics(reading: &Reading) -> Vec<(Pic, PathBuf)> {
    let crop = (!reading.crop.is_empty()).then_some((Pic::Crop(reading.id), reading.crop.as_str()));
    let photo =
        (!reading.thumb.is_empty()).then_some((Pic::Photo(reading.photo), reading.thumb.as_str()));
    crop.into_iter()
        .chain(photo)
        .map(|(pic, file)| (pic, PathBuf::from(file)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use crate::{DetectionsState, InspectorState};
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, SharedString};

    fn settle(app: &App) {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
    }

    fn at(app: &App, label: &str) -> Option<LogicalPosition> {
        settle(app);
        let found =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label).next()?;
        let (place, size) = (found.absolute_position(), found.size());
        Some(LogicalPosition::new(
            place.x + size.width / 2.0,
            place.y + size.height / 2.0,
        ))
    }

    fn click(app: &App, label: &str) {
        let position = at(app, label).unwrap_or_else(|| panic!("no control named {label}"));
        let button = PointerEventButton::Left;
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        app.window()
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        app.window()
            .dispatch_event(WindowEvent::PointerReleased { position, button });
        settle(app);
    }

    fn press(app: &App, key: impl Into<SharedString>) {
        let text: SharedString = key.into();
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
        settle(app);
    }

    fn said(engine: &Arc<dyn EngineApi>) -> anyhow::Result<Vec<Reading>> {
        let found: Identified =
            serde_json::from_value(engine.call("identified", json!({ "jobId": 1 }))?)?;
        Ok(readings(&found.rows))
    }

    /// The sheet over Review, with the mock's 48 subjects on its wall. With no
    /// event loop a reply lands only where a test hands it in.
    fn sheet() -> (App, Rc<IdentificationsCtl>, Arc<dyn EngineApi>) {
        let app = window();
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 1000.0));
        app.global::<crate::AppState>().set_page("review".into());
        crate::wire_notes(&app);
        let engine: Arc<dyn EngineApi> = crate::bridge::mock::Mock::new(None, "review");
        let ctl = install(&app);
        attach(&ctl, engine.clone(), None);
        raise(&app);
        assert!(app.global::<IdentificationsState>().get_reading());
        ctl.landed(&app, said(&engine));
        settle(&app);
        (app, ctl, engine)
    }

    fn raise(app: &App) {
        app.global::<Shell>().set_sheet_identifications(true);
        settle(app);
        settle(app);
    }

    fn cards(app: &App) -> Vec<ReadingCard> {
        app.global::<IdentificationsState>()
            .get_cards()
            .iter()
            .collect()
    }

    #[test]
    fn what_conrod_is_not_sure_of_comes_first_and_without_a_tick() {
        let (app, _ctl, _engine) = sheet();
        let state = app.global::<IdentificationsState>();
        let cards = cards(&app);
        assert_eq!(cards.len(), 48);
        assert!(cards[..8]
            .iter()
            .all(|card| !card.ticked && !card.doubt.is_empty() && card.sure == "55%"));
        assert!(cards[8..]
            .iter()
            .all(|card| card.ticked && card.doubt.is_empty()));
        assert_eq!(state.get_lede(), "Challenge Bathurst · 48 subjects read");
        assert_eq!(state.get_line(), "40 of 48 selected");
        assert!(state.get_some_ticked() && !state.get_all_ticked());
        for label in ["To check 48", "All 48", "Select all", "Accept 40", "Close"] {
            assert!(at(&app, label).is_some(), "no control named {label}");
        }
    }

    #[test]
    fn a_press_on_a_card_sets_or_takes_its_tick() {
        let (app, _ctl, _engine) = sheet();
        let state = app.global::<IdentificationsState>();
        let name = cards(&app)[0].name.clone();
        click(&app, &name);
        assert!(cards(&app)[0].ticked);
        assert_eq!(state.get_action(), "Accept 41");
        click(&app, &name);
        assert!(!cards(&app)[0].ticked);
        assert_eq!(state.get_action(), "Accept 40");

        click(&app, "Select all");
        assert_eq!(state.get_line(), "48 subjects selected");
        assert!(state.get_all_ticked() && !state.get_some_ticked());
        click(&app, "Select all");
        assert_eq!(state.get_line(), "0 of 48 selected");
        assert_eq!(state.get_action(), "Accept");
        assert!(!state.get_can_accept(), "there is nothing to accept");
    }

    #[test]
    fn the_keys_walk_the_wall_as_soon_as_it_is_up() {
        let (app, _ctl, _engine) = sheet();
        let state = app.global::<IdentificationsState>();
        assert_eq!(state.get_cursor(), -1);
        press(&app, Key::RightArrow);
        assert_eq!(
            state.get_cursor(),
            0,
            "the first key only shows where they are"
        );
        press(&app, Key::RightArrow);
        press(&app, " ");
        assert!(cards(&app)[1].ticked && !cards(&app)[0].ticked);
        press(&app, Key::DownArrow);
        assert_eq!(state.get_cursor(), 5, "four beside each other");
        press(&app, Key::UpArrow);
        press(&app, Key::UpArrow);
        assert_eq!(state.get_cursor(), 1, "nothing is above it");
        press(&app, Key::End);
        assert_eq!(state.get_cursor(), 47);
        assert!(state.get_wall_y() < 0.0, "the wall went along");
        press(&app, Key::DownArrow);
        assert_eq!(state.get_cursor(), 47);
        press(&app, Key::Home);
        assert_eq!((state.get_cursor(), state.get_wall_y()), (0, 0.0));
        press(&app, Key::Escape);
        assert!(!app.global::<Shell>().get_sheet_identifications());
    }

    #[test]
    fn only_the_cards_in_view_are_built() {
        let (app, _ctl, _engine) = sheet();
        let some =
            i_slint_backend_testing::ElementHandle::find_by_element_type_name(&app, "Card").count();
        assert!((8..48).contains(&some), "{some} of them");
        let all = cards(&app);
        app.global::<IdentificationsState>().set_wall_y(-900.0);
        settle(&app);
        assert!(
            at(&app, &all[0].name).is_none()
                || all[20..30].iter().any(|card| card.name == all[0].name)
        );
        assert!(at(&app, &all[24].name).is_some());
    }

    #[test]
    fn accepting_takes_the_ticked_ones_and_leaves_the_others_to_be_looked_at() {
        let (app, ctl, engine) = sheet();
        let state = app.global::<IdentificationsState>();
        let ticked: Vec<i64> = {
            let readings = ctl.readings.borrow();
            readings
                .iter()
                .filter(|one| ctl.ticked(one))
                .map(|one| one.id)
                .collect()
        };
        assert_eq!(ticked.len(), 40);
        state.invoke_accepted();
        assert!(!state.get_can_accept(), "one press is one acceptance");

        accept(&Api::new(engine.clone()), 1, &ticked).expect("the mock accepts");
        ctl.took(&app, 1, ticked.clone());
        settle(&app);
        assert!(
            app.global::<Shell>().get_sheet_identifications(),
            "eight are left"
        );
        assert_eq!(cards(&app).len(), 8);
        assert_eq!(state.get_line(), "0 of 8 selected");
        assert!(at(&app, "To check 8").is_some());
        let note = app.global::<Shell>().get_toasts().iter().last().unwrap();
        assert_eq!(
            (note.text.as_str(), note.action.as_str()),
            ("40 subjects accepted", "Undo")
        );
        // The engine says the same.
        ctl.landed(&app, said(&engine));
        assert_eq!(cards(&app).len(), 8);

        // All of them show which are accepted, and those have no tick to set.
        click(&app, "All 48");
        let all = cards(&app);
        assert_eq!(all.iter().filter(|card| card.accepted).count(), 40);
        ctl.tick(all.iter().position(|card| card.accepted).unwrap() as i32);
        assert_eq!(state.get_line(), "0 of 8 selected");

        // With the last ones the sheet has done its work.
        click(&app, "Select all");
        let rest: Vec<i64> = cards(&app)
            .iter()
            .filter(|card| card.ticked)
            .map(|card| card.id.into())
            .collect();
        assert_eq!(rest.len(), 8);
        ctl.took(&app, 1, rest);
        assert!(!app.global::<Shell>().get_sheet_identifications());

        // A mistake is taken back from the note.
        ctl.mark(&app, 1, &ticked, false);
        raise(&app);
        click(&app, "To check 40");
        assert_eq!(cards(&app).len(), 40);
    }

    #[test]
    fn the_sheet_comes_up_again_as_it_was_left() {
        let (app, ctl, engine) = sheet();
        let state = app.global::<IdentificationsState>();
        let first = cards(&app)[0].id;
        ctl.tick(0);
        state.set_wall_y(-300.0);
        settle(&app);
        close(&app);
        settle(&app);
        raise(&app);
        assert!(!state.get_reading(), "what is known is there at once");
        assert_eq!(state.get_wall_y(), -300.0);
        // Conrod has read more meanwhile, and is sure now of what it was not.
        let mut now = said(&engine).unwrap();
        for reading in &mut now {
            reading.confidence = 0.95;
        }
        now.insert(
            0,
            Reading {
                id: 9,
                name: "#9 Mazda RX-7".into(),
                confidence: 0.2,
                ..Reading::default()
            },
        );
        ctl.landed(&app, Ok(now));
        let cards = cards(&app);
        assert_eq!((cards[0].id, cards[0].ticked), (first, true));
        assert_eq!(
            cards[48].name, "#9 Mazda RX-7",
            "at the end, where it moves nothing"
        );

        // Another album is another wall.
        close(&app);
        settle(&app);
        app.global::<Shell>().set_job(2);
        raise(&app);
        assert!(state.get_reading());
        assert_eq!((state.get_total(), state.get_wall_y()), (0, 0.0));
        assert!(ctl.by_hand.borrow().is_empty());
    }

    #[test]
    fn a_card_leads_to_its_photo_with_the_subject_open() {
        let (app, ctl, engine) = sheet();
        let _review = review::install_for_test(&app, engine.clone(), 1);
        super::super::inspector::install(&app, Some(engine), None, true, None);
        // The search leaves none of the photos on the wall behind the sheet.
        let top = app.global::<crate::ReviewTopState>();
        top.set_search("nothing is called this".into());
        top.invoke_filters_changed(
            "nothing is called this".into(),
            "off".into(),
            "frame".into(),
            200,
        );
        let (photo, subject) = {
            let readings = ctl.readings.borrow();
            (readings[3].photo, readings[3].id)
        };
        app.global::<IdentificationsState>().invoke_photo_opened(3);
        settle(&app);
        let shell = app.global::<Shell>();
        assert!(!shell.get_sheet_identifications());
        assert_eq!(shell.get_review_view(), "loupe");
        assert_eq!(top.get_search(), "", "it hid the photo");
        assert_eq!(app.global::<InspectorState>().get_tab(), "subjects");
        let subjects = app.global::<DetectionsState>();
        assert_eq!(i64::from(subjects.get_selected()), subject);
        assert!(subjects.get_drawer_open());
        assert!(
            subjects
                .get_rows()
                .iter()
                .any(|row| i64::from(row.id) == subject),
            "of photo {photo}"
        );
    }

    #[test]
    fn an_album_with_nothing_to_check_says_why() {
        let (app, ctl, engine) = sheet();
        let state = app.global::<IdentificationsState>();
        ctl.landed(&app, Ok(Vec::new()));
        assert!(at(&app, "Nothing read yet").is_some());
        assert_eq!(state.get_total(), 0);

        let accepted = || {
            let mut all = said(&engine).unwrap();
            all.iter_mut().for_each(|reading| reading.accepted = true);
            all
        };
        ctl.landed(&app, Ok(accepted()));
        assert!(at(&app, "Everything is accepted").is_some());
        assert!(!state.get_can_tick() && !state.get_can_accept());
        // An album that is accepted from the start shows what was read.
        ctl.known.set(false);
        ctl.landed(&app, Ok(accepted()));
        assert_eq!((state.get_view().as_str(), cards(&app).len()), ("all", 48));
    }

    #[test]
    fn a_look_that_fails_says_so_once_and_takes_nothing_off_the_wall() {
        let (app, ctl, _engine) = sheet();
        ctl.landed(&app, Err(anyhow::anyhow!("The disk is gone")));
        assert_eq!(cards(&app).len(), 48);
        ctl.known.set(false);
        ctl.cards.set_vec(Vec::new());
        ctl.landed(&app, Err(anyhow::anyhow!("The disk is gone")));
        assert!(!app.global::<IdentificationsState>().get_reading());
        assert!(at(&app, "What was read could not be loaded").is_some());
        assert_eq!(
            app.global::<IdentificationsState>().get_empty_text(),
            "The disk is gone"
        );
    }
}
