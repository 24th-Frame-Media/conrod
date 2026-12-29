// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Album statistics sheet (`--sheet shoot-stats`),
//! `ui/panel/review-sheets/shoot-stats.slint`.
//!
//! The open album is counted once each time the sheet is raised, on the bridge's
//! command pool ([`Exec`]). What Review counts itself (keepers, rejected photos,
//! bursts) is taken from there, so the sheet and the sidebar behind it agree. A
//! reply that lands after the sheet closed is dropped.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use conrod_view::i18n::t;
use conrod_view::shot_stats::{lede, shoot_tiles};
use conrod_view::types::ShootStats;
use serde_json::json;
use slint::ComponentHandle;

use super::stats_parts::{about, view};
use crate::bridge::adoption::Adoption;
use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::screens::{review, review_sheets};
use crate::{App, Shell, ShootStatsState};

thread_local! {
    /// The one Album statistics sheet a window has, for the command pool's
    /// reply that lands on the loop with no `Rc` of its own to use.
    static INSTALLED: RefCell<Option<Rc<ShootStatsCtl>>> = const { RefCell::new(None) };
}

fn installed() -> Option<Rc<ShootStatsCtl>> {
    INSTALLED.with(|slot| slot.borrow().clone())
}

/// The sheet and the command pool when an engine is open.
pub struct ShootStatsCtl {
    app: slint::Weak<App>,
    exec: RefCell<Option<Exec>>,
    /// The album the sheet speaks of, and its name.
    job: Cell<i64>,
    album: RefCell<String>,
    /// A read is in flight: a second raise does not stack another.
    reading: Cell<bool>,
    /// Bumped when the sheet closes, so its late reply is dropped.
    generation: Cell<u64>,
}

/// Install the sheet's callbacks. The window draws the sheet from the start,
/// so this is installed for every run; the engine arrives with [`attach`].
pub fn install(app: &App) -> Rc<ShootStatsCtl> {
    let ctl = Rc::new(ShootStatsCtl {
        app: app.as_weak(),
        exec: RefCell::new(None),
        job: Cell::new(-1),
        album: RefCell::default(),
        reading: Cell::new(false),
        generation: Cell::new(0),
    });
    INSTALLED.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));
    ShootStatsCtl::wire(&ctl);
    ctl
}

/// Attach the running engine's command pool and the album it speaks of. A
/// sheet that is already up (the `--sheet shoot-stats` demo) reads now;
/// every later raise reads on open.
pub fn attach(ctl: &Rc<ShootStatsCtl>, engine: Arc<dyn EngineApi>, adopt: Option<&Adoption>) {
    if let Some(app) = ctl.app.upgrade() {
        let (job, album) = review_sheets::album_of(&app, &review_sheets::jobs(&engine, adopt));
        ctl.job.set(job);
        *ctl.album.borrow_mut() = album;
    }
    *ctl.exec.borrow_mut() = Some(Exec::new(engine));
    let open = ctl
        .app
        .upgrade()
        .is_some_and(|app| app.global::<Shell>().get_sheet_shoot_stats());
    if open {
        ctl.load();
    }
}

impl ShootStatsCtl {
    fn wire(ctl: &Rc<ShootStatsCtl>) {
        if let Some(app) = ctl.app.upgrade() {
            let state = app.global::<ShootStatsState>();
            {
                let ctl = ctl.clone();
                state.on_opened(move || ctl.load());
            }
            {
                let ctl = ctl.clone();
                state.on_dismissed(move || ctl.dismiss());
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

    /// The sheet closed: a reply still in flight is no longer wanted.
    fn dismiss(&self) {
        self.generation.set(self.generation.get() + 1);
        self.reading.set(false);
        if let Some(app) = self.app.upgrade() {
            app.global::<ShootStatsState>().set_loading(false);
        }
    }

    /// Count the album. A second raise while the first read runs and a run
    /// without an engine do nothing.
    fn load(&self) {
        if self.reading.get() {
            return;
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let job = review_sheets::current_job(&app, self.job.get());
        self.job.set(job);
        if let Some(album) = review_sheets::album_label(&app, job) {
            *self.album.borrow_mut() = album;
        }
        let exec = self.exec.borrow();
        let Some(exec) = exec.as_ref() else {
            return;
        };
        self.reading.set(true);
        let generation = self.generation.get();
        let state = app.global::<ShootStatsState>();
        state.set_loading(true);
        state.set_error("".into());
        state.set_stats(about(&self.album.borrow()));
        exec.call(
            &app,
            "shoot_stats",
            json!({ "jobId": job }),
            move |app, reply| {
                let Some(ctl) = installed() else {
                    return;
                };
                if ctl.generation.get() != generation {
                    return;
                }
                ctl.reading.set(false);
                let state = app.global::<ShootStatsState>();
                state.set_loading(false);
                match reply.and_then(|value| Ok(serde_json::from_value::<ShootStats>(value)?)) {
                    Ok(stats) => ctl.fill(app, stats),
                    Err(error) => state.set_error(format!("{error}").into()),
                }
            },
        );
    }

    fn fill(&self, app: &App, mut stats: ShootStats) {
        if let Some(counts) = review::album_counts(self.job.get()) {
            stats.keepers = Some(counts.keepers);
            stats.rejected = Some(counts.rejected);
            stats.bursts = Some(counts.bursts);
        }
        let tiles = shoot_tiles(&stats);
        let note = if tiles.is_empty() {
            t("There is nothing to count yet.", None, None)
        } else {
            String::new()
        };
        let lede = lede(&self.album.borrow(), &stats);
        app.global::<ShootStatsState>()
            .set_stats(view(&lede, &note, tiles, &stats));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use slint::platform::WindowEvent;
    use slint::{LogicalPosition, Model};

    fn mock() -> Arc<dyn EngineApi> {
        crate::bridge::mock::Mock::new(None, "review")
    }

    fn page(stats: ShootStats) -> App {
        let app = window();
        app.global::<crate::AppState>().set_page("review".into());
        app.global::<Shell>().set_sheet_shoot_stats(true);
        let ctl = install(&app);
        *ctl.album.borrow_mut() = "Challenge Bathurst".into();
        ctl.fill(&app, stats);
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
        app
    }

    #[test]
    fn the_sheet_shows_the_album() {
        let reply = mock().call("shoot_stats", json!({ "jobId": 1 })).unwrap();
        let app = page(serde_json::from_value(reply).unwrap());
        let stats = app.global::<ShootStatsState>().get_stats();
        assert_eq!(stats.lede, "Challenge Bathurst · Canon EOS R7");
        assert_eq!(stats.note, "");
        let labels: Vec<String> = stats
            .tiles
            .iter()
            .map(|tile| tile.label.to_string())
            .collect();
        assert_eq!(
            labels,
            [
                "Photos",
                "Size",
                "Time shooting",
                "Keepers",
                "Picked in Lightroom"
            ]
        );
        let lists: Vec<String> = stats
            .pairs
            .iter()
            .flat_map(|pair| pair.lists.iter().collect::<Vec<_>>())
            .map(|list| list.title.to_string())
            .collect();
        assert_eq!(lists[0], "Lenses");
        assert_eq!(lists.last().map(String::as_str), Some("Focus"));
        assert!(
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(
                &app,
                "Album statistics"
            )
            .count()
                >= 1
        );
    }

    #[test]
    fn an_album_nobody_scanned_says_there_is_nothing_to_count() {
        let app = page(ShootStats::default());
        let stats = app.global::<ShootStatsState>().get_stats();
        assert_eq!(stats.lede, "Challenge Bathurst");
        assert_eq!(stats.note, "There is nothing to count yet.");
    }

    #[test]
    fn keepers_and_rejected_photos_are_the_ones_the_sidebar_counts() {
        let app = window();
        app.global::<crate::AppState>().set_page("review".into());
        let engine = mock();
        let _review = review::install_for_test(&app, engine.clone(), 1);
        let counts = review::album_counts(1).expect("the album is open in Review");
        assert!(review::album_counts(2).is_none(), "another album is not");
        let ctl = install(&app);
        ctl.job.set(1);
        ctl.fill(
            &app,
            ShootStats {
                frames: Some(64),
                keepers: Some(counts.keepers + 5),
                rejected: Some(0),
                ..ShootStats::default()
            },
        );
        let stats = app.global::<ShootStatsState>().get_stats();
        let keepers = stats
            .tiles
            .iter()
            .find(|tile| tile.label == "Keepers")
            .unwrap();
        assert_eq!(keepers.value, counts.keepers.to_string());
        assert!(
            keepers
                .sub
                .contains(&format!("{} rejected", counts.rejected)),
            "{}",
            keepers.sub
        );
    }

    #[test]
    fn opening_the_sheet_starts_one_read_and_closing_drops_it() {
        let app = window();
        app.global::<crate::AppState>().set_page("review".into());
        let ctl = install(&app);
        attach(&ctl, mock(), None);
        let state = app.global::<ShootStatsState>();
        assert!(
            !state.get_loading(),
            "a closed sheet reads nothing on attach"
        );

        app.global::<Shell>().set_sheet_shoot_stats(true);
        ctl.load();
        assert!(state.get_loading(), "the read is in flight");
        ctl.load();
        assert!(ctl.reading.get(), "a second raise does not stack a read");

        ctl.dismiss();
        assert!(!state.get_loading());
        assert!(!ctl.reading.get());
        assert_eq!(ctl.generation.get(), 1, "the late reply is stale now");
    }
}
