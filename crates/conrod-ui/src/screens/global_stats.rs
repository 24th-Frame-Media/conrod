// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Library statistics sheet (`--page library --sheet global-stats`),
//! `ui/panel/global-stats.slint`.
//!
//! The library is counted once each time the sheet is raised, on the bridge's
//! command pool ([`Exec`]), so a big one never blocks the window. A reply that
//! lands after the sheet closed is dropped.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use conrod_view::global_stats::{albums, as_shoot, complete_note, global_tiles};
use conrod_view::i18n::t;
use conrod_view::shot_stats::lede;
use conrod_view::types::GlobalStats;
use serde_json::json;
use slint::ComponentHandle;

use super::stats_parts::{about, view};
use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::{App, GlobalStatsState, Shell};

thread_local! {
    /// The one Library statistics sheet a window has, for the command pool's
    /// reply that lands on the loop with no `Rc` of its own to use.
    static INSTALLED: RefCell<Option<Rc<GlobalStatsCtl>>> = const { RefCell::new(None) };
}

fn installed() -> Option<Rc<GlobalStatsCtl>> {
    INSTALLED.with(|slot| slot.borrow().clone())
}

/// The sheet and the command pool when an engine is open.
pub struct GlobalStatsCtl {
    app: slint::Weak<App>,
    exec: RefCell<Option<Exec>>,
    /// A read is in flight: a second raise does not stack another.
    reading: Cell<bool>,
    /// Bumped when the sheet closes, so its late reply is dropped.
    generation: Cell<u64>,
}

/// Install the sheet's callbacks. The window draws the sheet from the start,
/// so this is installed for every run; the engine arrives with [`attach`].
pub fn install(app: &App) -> Rc<GlobalStatsCtl> {
    let ctl = Rc::new(GlobalStatsCtl {
        app: app.as_weak(),
        exec: RefCell::new(None),
        reading: Cell::new(false),
        generation: Cell::new(0),
    });
    INSTALLED.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));
    GlobalStatsCtl::wire(&ctl);
    ctl
}

/// Attach the running engine's command pool. A sheet that is already up (the
/// `--sheet global-stats` demo) reads now; every later raise reads on open.
pub fn attach(ctl: &Rc<GlobalStatsCtl>, engine: Arc<dyn EngineApi>) {
    *ctl.exec.borrow_mut() = Some(Exec::new(engine));
    let open = ctl
        .app
        .upgrade()
        .is_some_and(|app| app.global::<Shell>().get_sheet_global_stats());
    if open {
        ctl.load();
    }
}

impl GlobalStatsCtl {
    fn wire(ctl: &Rc<GlobalStatsCtl>) {
        if let Some(app) = ctl.app.upgrade() {
            let state = app.global::<GlobalStatsState>();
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
            app.global::<GlobalStatsState>().set_loading(false);
        }
    }

    /// Count the library. A second raise while the first read runs and a run
    /// without an engine do nothing.
    fn load(&self) {
        if self.reading.get() {
            return;
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let exec = self.exec.borrow();
        let Some(exec) = exec.as_ref() else {
            return;
        };
        self.reading.set(true);
        let generation = self.generation.get();
        let state = app.global::<GlobalStatsState>();
        state.set_loading(true);
        state.set_error("".into());
        state.set_stats(about(""));
        exec.call(&app, "global_stats", json!({}), move |app, reply| {
            let Some(ctl) = installed() else {
                return;
            };
            if ctl.generation.get() != generation {
                return;
            }
            ctl.reading.set(false);
            let state = app.global::<GlobalStatsState>();
            state.set_loading(false);
            match reply.and_then(|value| Ok(serde_json::from_value::<GlobalStats>(value)?)) {
                Ok(stats) => fill(app, &stats),
                Err(error) => state.set_error(format!("{error}").into()),
            }
        });
    }
}

fn fill(app: &App, stats: &GlobalStats) {
    let shoot = as_shoot(stats);
    let tiles = global_tiles(stats);
    let note = if tiles.is_empty() {
        t("There is nothing to count yet.", None, None)
    } else {
        complete_note(stats)
    };
    let lede = lede(&albums(stats.albums.unwrap_or(0)), &shoot);
    app.global::<GlobalStatsState>()
        .set_stats(view(&lede, &note, tiles, &shoot));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use slint::platform::WindowEvent;
    use slint::{LogicalPosition, Model};

    fn mock() -> Arc<dyn EngineApi> {
        crate::bridge::mock::Mock::new(None, "library")
    }

    fn page(stats: &GlobalStats) -> App {
        let app = window();
        app.global::<crate::AppState>().set_page("library".into());
        app.global::<Shell>().set_sheet_global_stats(true);
        install(&app);
        fill(&app, stats);
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
        app
    }

    #[test]
    fn the_sheet_shows_the_library() {
        let reply = mock().call("global_stats", json!({})).unwrap();
        let app = page(&serde_json::from_value(reply).unwrap());
        let stats = app.global::<GlobalStatsState>().get_stats();
        assert_eq!(
            stats.lede, "4 albums",
            "two cameras, so neither is named up here"
        );
        let figures: Vec<(String, String)> = stats
            .tiles
            .iter()
            .map(|tile| (tile.label.to_string(), tile.value.to_string()))
            .collect();
        assert_eq!(figures[0], ("Photos".into(), "2,356".into()));
        assert_eq!(figures[2], ("Hit rate".into(), "38%".into()));
        assert_eq!(figures[3], ("Keepers".into(), "353".into()));
        assert_eq!(stats.sharpness.row_count(), 3);
        assert!(stats.pairs.row_count() >= 3, "the lists stand in pairs");
        let first = stats
            .pairs
            .row_data(0)
            .and_then(|pair| pair.lists.row_data(0));
        assert_eq!(first.map(|list| list.title), Some("Cameras".into()));
        for label in ["Close", "Library statistics", "Sharpness"] {
            assert!(
                i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, label)
                    .count()
                    >= 1,
                "{label}"
            );
        }
    }

    #[test]
    fn a_library_without_complete_shot_data_says_so_and_has_no_lists() {
        let app = page(&GlobalStats {
            albums: Some(2),
            complete_albums: Some(0),
            frames: Some(500),
            sharp: Some(10),
            soft: Some(20),
            ..GlobalStats::default()
        });
        let stats = app.global::<GlobalStatsState>().get_stats();
        assert!(stats
            .note
            .starts_with("Lenses and settings are not counted yet"));
        assert_eq!(stats.pairs.row_count(), 0);
        assert_eq!(
            stats.sharpness.row_count(),
            2,
            "sharpness needs no shot data"
        );
    }

    #[test]
    fn an_empty_library_says_there_is_nothing_to_count() {
        let app = page(&GlobalStats::default());
        let stats = app.global::<GlobalStatsState>().get_stats();
        assert_eq!(stats.note, "There is nothing to count yet.");
        assert_eq!(stats.tiles.row_count(), 0);
    }

    #[test]
    fn opening_the_sheet_starts_one_read_and_closing_drops_it() {
        let app = window();
        app.global::<crate::AppState>().set_page("library".into());
        let ctl = install(&app);
        attach(&ctl, mock());
        let state = app.global::<GlobalStatsState>();
        assert!(
            !state.get_loading(),
            "a closed sheet reads nothing on attach"
        );

        app.global::<Shell>().set_sheet_global_stats(true);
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
