//! The Library statistics sheet (`--page library --sheet global-stats`),
//! split lane L49b.
//!
//! `ui/panel/global-stats.slint` draws the lede, the hero tiles, the
//! completeness note and the gear, exposure and quality sections. This
//! controller reads `global_stats` from the engine once per raise and computes
//! every sentence through the ported `conrod_view::global_stats` and
//! `conrod_view::shot_stats` view models: React's `GlobalStatsModal.tsx` is the
//! behaviour reference and decides nothing here that it does not decide there.
//!
//! The read runs on the bridge's command pool ([`Exec`]), so a big library's
//! query never blocks the window. A reply that lands after the sheet closed is
//! dropped, as React's `live` flag drops it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use conrod_view::format::plural;
use conrod_view::global_stats::{
    complete_note, global_camera_rows, global_lens_rows, global_tiles,
};
use conrod_view::i18n::{fmt_number, t};
use conrod_view::shot::{format_aperture, format_shutter};
use conrod_view::shot_stats::{
    af_parts, bucket_rows, exposure_chips, exposure_tiles, quality_parts, shoot_mini_stats,
    GearRows, StatsTile,
};
use conrod_view::types::{GlobalStats, ShootStats};
use serde_json::json;
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::{
    App, BucketRowView, GearRowView, GlobalStatsState, MiniStatView, QualitySegView, Shell,
    StatsTileView,
};

/// How many exposure buckets each histogram shows (React's `bucketRows`
/// default limit).
const BUCKETS: usize = 3;
/// How many lens rows the gear list shows (React's `lensRows` default).
const LENSES: usize = 5;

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
            let state = app.global::<GlobalStatsState>();
            state.set_loading(false);
            state.set_failed(false);
        }
    }

    /// Read the library once. The first raise of a still-closed sheet, a
    /// second raise while the first read runs, and a run without an engine
    /// all do nothing.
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
        {
            let state = app.global::<GlobalStatsState>();
            // A reopened sheet starts clean, as React's effect does: the old
            // numbers are dropped rather than painted under the new read.
            state.set_loading(true);
            state.set_failed(false);
            state.set_error_detail("".into());
            state.set_has_data(false);
            state.set_empty(false);
        }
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
            match reply {
                Ok(value) => match serde_json::from_value::<GlobalStats>(value) {
                    Ok(stats) => fill(app, &stats),
                    Err(error) => fail(&state, format!("{error}")),
                },
                Err(error) => fail(&state, format!("{error}")),
            }
        });
    }
}

fn fail(state: &GlobalStatsState, error: String) {
    state.set_failed(true);
    state.set_error_detail(error.into());
}

/// The stats-shaped object the shoot-stat builders read: every field the global
/// payload shares with a shoot's, over the complete albums' frames.
fn shoot_view(stats: &GlobalStats) -> ShootStats {
    ShootStats {
        frames: stats.complete_frames,
        most_used: stats.most_used.clone(),
        f_numbers: stats.f_numbers.clone(),
        shutters: stats.shutters.clone(),
        isos: stats.isos.clone(),
        focal_lengths: stats.focal_lengths.clone(),
        pans: stats.pans,
        bursts: stats.bursts,
        blurred: stats.blurred,
        soft: stats.soft,
        sharp: stats.sharp,
        af: stats.af.clone(),
        ..ShootStats::default()
    }
}

fn tiles(items: Vec<StatsTile>) -> Vec<StatsTileView> {
    items
        .into_iter()
        .map(|tile| StatsTileView {
            key: tile.key.into(),
            label: tile.label.into(),
            value: tile.value.into(),
            sub: tile.sub.unwrap_or_default().into(),
        })
        .collect()
}

fn gear_rows(items: Vec<conrod_view::shot_stats::GearRow>) -> Vec<GearRowView> {
    items
        .into_iter()
        .map(|row| GearRowView {
            name: row.name.into(),
            count_label: row.count_label.into(),
            share: row.share.unwrap_or(0) as i32,
            most_used: row.most_used,
        })
        .collect()
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

/// Lay the whole payload out: every string the sheet draws comes from the
/// ported view models, in React's order and with React's guards.
fn fill(app: &App, stats: &GlobalStats) {
    let state = app.global::<GlobalStatsState>();
    let albums = stats.albums.unwrap_or(0);
    state.set_lede(
        t(
            "Across {albums}",
            Some(&[("albums", plural(albums, "album", "albums"))]),
            None,
        )
        .into(),
    );

    let empty = stats.frames.unwrap_or(0) <= 0;
    let hero = global_tiles(Some(stats));
    let complete = stats.complete_albums.unwrap_or(0).max(0);
    let has_complete = complete > 0;
    let view = shoot_view(stats);

    let cameras = if has_complete {
        gear_rows(global_camera_rows(Some(stats)))
    } else {
        Vec::new()
    };
    let lenses = if has_complete {
        global_lens_rows(Some(stats), LENSES)
    } else {
        GearRows::default()
    };
    let lenses_more = if lenses.more > 0 {
        t(
            "{count} more",
            Some(&[("count", fmt_number(lenses.more as f64))]),
            None,
        )
    } else {
        String::new()
    };
    let exposure = if has_complete {
        tiles(exposure_tiles(Some(&view)))
    } else {
        Vec::new()
    };
    let f_stops = if has_complete {
        bucket_rows(
            &stats.f_numbers,
            format_aperture,
            stats.complete_frames.map(|frames| frames as f64),
            BUCKETS,
        )
    } else {
        Vec::new()
    };
    let shutters = if has_complete {
        bucket_rows(
            &stats.shutters,
            format_shutter,
            stats.complete_frames.map(|frames| frames as f64),
            BUCKETS,
        )
    } else {
        Vec::new()
    };
    let chips = if has_complete {
        exposure_chips(Some(&view))
    } else {
        Vec::new()
    };
    let quality = quality_parts(Some(&view));
    let mini = shoot_mini_stats(Some(&view));
    let af = af_parts(Some(&view));

    let has_gear = !cameras.is_empty() || !lenses.rows.is_empty();
    let has_exposure =
        !exposure.is_empty() || !f_stops.is_empty() || !shutters.is_empty() || !chips.is_empty();
    let has_quality = !quality.is_empty()
        || !mini.is_empty()
        || af.as_ref().is_some_and(|af| !af.items.is_empty());
    let has_data = !hero.is_empty() || has_gear || has_exposure || has_quality;

    state.set_empty(empty);
    state.set_has_data(has_data);
    state.set_tiles(model(tiles(hero)));
    state.set_note(complete_note(Some(stats)).unwrap_or_default().into());
    state.set_has_complete(has_complete);

    state.set_cameras(model(cameras));
    state.set_lenses(model(gear_rows(lenses.rows)));
    state.set_lenses_more(lenses_more.into());

    state.set_exposure(model(exposure));
    state.set_f_stops(model(
        f_stops
            .into_iter()
            .map(|row| BucketRowView {
                label: row.label.into(),
                count_label: row.count_label.into(),
                bar: row.bar.unwrap_or(0) as i32,
            })
            .collect(),
    ));
    state.set_shutters(model(
        shutters
            .into_iter()
            .map(|row| BucketRowView {
                label: row.label.into(),
                count_label: row.count_label.into(),
                bar: row.bar.unwrap_or(0) as i32,
            })
            .collect(),
    ));
    state.set_chips(model(chips.into_iter().map(Into::into).collect()));

    state.set_quality(model(
        quality
            .into_iter()
            .map(|seg| QualitySegView {
                key: seg.key.into(),
                label: seg.label.into(),
                tone: seg.tone.into(),
                count_label: seg.count_label.into(),
                percent: seg.percent.unwrap_or(0) as i32,
            })
            .collect(),
    ));
    state.set_mini(model(
        mini.into_iter()
            .map(|item| MiniStatView {
                key: item.key.into(),
                label: item.label.into(),
                value: item.value.into(),
            })
            .collect(),
    ));
    state.set_af_chips(model(
        af.map(|af| {
            af.items
                .into_iter()
                .map(|item| format!("{} {}", item.count_label, item.label).into())
                .collect()
        })
        .unwrap_or_default(),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use slint::platform::WindowEvent;
    use slint::{LogicalPosition, Model, SharedString};

    fn mock() -> Arc<dyn EngineApi> {
        crate::bridge::mock::Mock::new(None, "library")
    }

    /// The mock's `global_stats` reply, read as the controller reads it.
    fn stats() -> GlobalStats {
        let engine = mock();
        let value = engine
            .call("global_stats", json!({}))
            .expect("the mock answers");
        serde_json::from_value(value).expect("the mock's payload is the GlobalStats shape")
    }

    fn page() -> App {
        let app = window();
        app.global::<crate::AppState>().set_page("library".into());
        app.global::<Shell>().set_sheet_global_stats(true);
        install(&app);
        fill(&app, &stats());
        settle(&app);
        app
    }

    fn settle(app: &App) {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
    }

    fn count(app: &App, label: &str) -> usize {
        settle(app);
        i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label).count()
    }

    #[test]
    fn the_sheet_reads_the_library_and_names_every_section() {
        let app = page();
        let state = app.global::<GlobalStatsState>();
        assert!(!state.get_loading());
        assert!(!state.get_failed());
        assert!(state.get_has_data());
        assert!(state.get_has_complete());
        assert_eq!(state.get_lede(), SharedString::from("Across 4 albums"));
        assert_eq!(state.get_tiles().row_count(), 4, "the hero tiles");
        assert!(state.get_cameras().row_count() >= 1, "the camera rows");
        assert_eq!(state.get_lenses().row_count(), 5, "the lens rows");
        assert_eq!(state.get_exposure().row_count(), 4, "the exposure tiles");
        assert_eq!(state.get_f_stops().row_count(), 3, "the f-stop buckets");
        assert_eq!(state.get_shutters().row_count(), 2, "the shutter buckets");
        assert!(state.get_chips().row_count() >= 1, "the exposure ranges");
        assert_eq!(state.get_quality().row_count(), 3, "sharp, soft, blurred");
        assert!(state.get_mini().row_count() >= 1, "the mini stats");
        assert!(state.get_af_chips().row_count() >= 1, "the AF chips");
        // The close plate is named (every sheet slot in the shell carries one,
        // so it is not unique here); the dialog itself is a named group.
        assert!(count(&app, "Close") >= 1);
        assert!(count(&app, "Library statistics") >= 1);
    }

    #[test]
    fn the_hero_tiles_are_the_library_totals() {
        let app = page();
        let state = app.global::<GlobalStatsState>();
        let tiles = state.get_tiles();
        let value = |key: &str| -> String {
            (0..tiles.row_count())
                .filter_map(|at| tiles.row_data(at))
                .find(|tile| tile.key.as_str() == key)
                .map(|tile| tile.value.to_string())
                .unwrap_or_default()
        };
        assert_eq!(value("frames"), "2,356");
        assert_eq!(value("hit-rate"), "38%");
        assert_eq!(value("keepers"), "353");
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

    #[test]
    fn a_library_without_complete_shot_data_says_so_and_drops_the_sections() {
        let app = window();
        app.global::<crate::AppState>().set_page("library".into());
        app.global::<Shell>().set_sheet_global_stats(true);
        install(&app);
        fill(
            &app,
            &GlobalStats {
                albums: Some(2),
                complete_albums: Some(0),
                frames: Some(500),
                sharp: Some(10),
                soft: Some(20),
                ..GlobalStats::default()
            },
        );
        settle(&app);
        let state = app.global::<GlobalStatsState>();
        assert!(!state.get_has_complete());
        assert!(state.get_has_data(), "the totals still draw");
        assert_eq!(state.get_cameras().row_count(), 0);
        assert_eq!(state.get_exposure().row_count(), 0);
        assert!(
            state.get_quality().row_count() > 0,
            "quality is not gated on complete albums"
        );
    }

    #[test]
    fn an_empty_library_says_there_are_no_statistics() {
        let app = window();
        app.global::<crate::AppState>().set_page("library".into());
        app.global::<Shell>().set_sheet_global_stats(true);
        install(&app);
        fill(&app, &GlobalStats::default());
        settle(&app);
        let state = app.global::<GlobalStatsState>();
        assert!(state.get_empty());
        assert!(!state.get_has_data());
        assert_eq!(state.get_tiles().row_count(), 0);
    }
}
