// SPDX-License-Identifier: GPL-3.0-or-later

//! The Shoot statistics sheet (`--sheet shoot-stats`), split lane L44b.
//!
//! `ui/panel/review-sheets/shoot-stats.slint` draws the lede, the hero
//! tiles, and the gear, exposure and quality sections (importing
//! `Distribution` from the Library statistics sheet, L49b). This controller
//! reads `shoot_stats` for the open album once per raise and computes every
//! sentence through the ported `conrod_view::shot_stats` view model:
//! React's `ShootStatsModal.tsx` is the behaviour reference. A first read
//! that backfilled EXIF (`backfilled > 0`) says so under the numbers; the
//! Review refresh that React couples to it (`onStatsLoaded`) is the
//! shell's album reload, noted under Open in the lane report.
//!
//! The read runs on the bridge's command pool ([`Exec`]), so a big album's
//! query never blocks the window. A reply that lands after the sheet
//! closed is dropped, as React's `live` flag drops it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use conrod_view::i18n::{fmt_number, t};
use conrod_view::shot::{format_aperture, format_shutter};
use conrod_view::shot_stats::{
    af_parts, bucket_rows, camera_rows, exposure_chips, exposure_tiles, lens_rows, quality_parts,
    shoot_mini_stats, shoot_tiles, GearRow, StatsTile,
};
use conrod_view::types::ShootStats;
use serde_json::json;
use slint::ComponentHandle;

use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::screens::review_sheets;
use crate::{
    App, BucketRowView, GearRowView, MiniStatView, QualitySegView, Shell, ShootStatsState,
    StatsTileView,
};

/// How many exposure buckets each histogram shows (React's `bucketRows`
/// default limit).
const BUCKETS: usize = 3;
/// How many lens rows the gear list shows (React's `lensRows` default).
const LENSES: usize = 5;

thread_local! {
    /// The one Shoot statistics sheet a window has, for the command pool's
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
    /// The album the sheet speaks of.
    job: Cell<i64>,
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
pub fn attach(ctl: &Rc<ShootStatsCtl>, engine: Arc<dyn EngineApi>) {
    if let Some(app) = ctl.app.upgrade() {
        let boot = engine.call("bootstrap", json!({})).ok();
        let jobs = review_sheets::jobs_of(boot.as_ref());
        let (job, album) = review_sheets::album_of(&app, &jobs);
        ctl.job.set(job);
        sync_lede(&app, &album);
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
            let state = app.global::<ShootStatsState>();
            state.set_loading(false);
            state.set_failed(false);
        }
    }

    /// Read the shoot once. The first raise of a still-closed sheet, a
    /// second raise while the first read runs, and a run without an engine
    /// all do nothing.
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
            sync_lede(&app, &album);
        }
        let exec = self.exec.borrow();
        let Some(exec) = exec.as_ref() else {
            return;
        };
        self.reading.set(true);
        let generation = self.generation.get();
        {
            let state = app.global::<ShootStatsState>();
            // A reopened sheet starts clean, as React's effect does: the old
            // numbers are dropped rather than painted under the new read.
            state.set_loading(true);
            state.set_failed(false);
            state.set_error_detail("".into());
            state.set_has_data(false);
            state.set_read(false);
            state.set_backfilled_note("".into());
        }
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
                match reply {
                    Ok(value) => match serde_json::from_value::<ShootStats>(value) {
                        Ok(stats) => fill(&app, &stats),
                        Err(error) => fail(&state, format!("{error}")),
                    },
                    Err(error) => fail(&state, format!("{error}")),
                }
            },
        );
    }
}

fn fail(state: &ShootStatsState, error: String) {
    state.set_failed(true);
    state.set_error_detail(error.into());
}

/// The lede: which shoot these numbers cover.
fn sync_lede(app: &App, album: &str) {
    let state = app.global::<ShootStatsState>();
    state.set_lede(
        if album.is_empty() {
            t("This shoot", None, None)
        } else {
            t("For “{album}”", Some(&[("album", album.to_string())]), None)
        }
        .into(),
    );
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

fn gear_rows(items: Vec<GearRow>) -> Vec<GearRowView> {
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

fn buckets(rows: Vec<conrod_view::shot_stats::BucketRow>) -> Vec<BucketRowView> {
    rows.into_iter()
        .map(|row| BucketRowView {
            label: row.label.into(),
            count_label: row.count_label.into(),
            bar: row.bar.unwrap_or(0) as i32,
        })
        .collect()
}

/// Lay the whole payload out: every string the sheet draws comes from the
/// ported view models, in React's order and with React's guards.
fn fill(app: &App, stats: &ShootStats) {
    let state = app.global::<ShootStatsState>();
    state.set_read(true);

    let hero = shoot_tiles(Some(stats));
    let cameras = gear_rows(camera_rows(Some(stats)));
    let lenses = lens_rows(Some(stats), LENSES);
    let lenses_more = if lenses.more > 0 {
        t(
            "{count} more",
            Some(&[("count", fmt_number(lenses.more as f64))]),
            None,
        )
    } else {
        String::new()
    };
    let exposure = tiles(exposure_tiles(Some(stats)));
    let frames = stats.frames.map(|frames| frames as f64);
    let f_stops = buckets(bucket_rows(
        &stats.f_numbers,
        format_aperture,
        frames,
        BUCKETS,
    ));
    let shutters = buckets(bucket_rows(
        &stats.shutters,
        format_shutter,
        frames,
        BUCKETS,
    ));
    let chips = exposure_chips(Some(stats));
    let quality = quality_parts(Some(stats));
    let mini = shoot_mini_stats(Some(stats));
    let af = af_parts(Some(stats));

    let has_gear = !cameras.is_empty() || !lenses.rows.is_empty();
    let has_exposure =
        !exposure.is_empty() || !f_stops.is_empty() || !shutters.is_empty() || !chips.is_empty();
    let has_quality = !quality.is_empty()
        || !mini.is_empty()
        || af.as_ref().is_some_and(|af| !af.items.is_empty());
    let has_data = !hero.is_empty() || has_gear || has_exposure || has_quality;

    state.set_has_data(has_data);
    state.set_tiles(review_sheets::model(tiles(hero)));
    state.set_cameras(review_sheets::model(cameras));
    state.set_lenses(review_sheets::model(gear_rows(lenses.rows)));
    state.set_lenses_more(lenses_more.into());
    state.set_exposure(review_sheets::model(exposure));
    state.set_f_stops(review_sheets::model(f_stops));
    state.set_shutters(review_sheets::model(shutters));
    state.set_chips(review_sheets::model(
        chips.into_iter().map(Into::into).collect(),
    ));
    state.set_quality(review_sheets::model(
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
    state.set_mini(review_sheets::model(
        mini.into_iter()
            .map(|item| MiniStatView {
                key: item.key.into(),
                label: item.label.into(),
                value: item.value.into(),
            })
            .collect(),
    ));
    state.set_af_chips(review_sheets::model(
        af.map(|af| {
            af.items
                .into_iter()
                .map(|item| format!("{} {}", item.count_label, item.label).into())
                .collect()
        })
        .unwrap_or_default(),
    ));

    // The backfill note React prints under the numbers, in its two pieces.
    let backfilled = stats.backfilled.unwrap_or(0);
    state.set_backfilled_note(
        if backfilled > 0 {
            format!(
                "{} {} {}",
                t("Read shot data for", None, None),
                fmt_number(backfilled as f64),
                t("frames.", None, None)
            )
        } else {
            String::new()
        }
        .into(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use slint::platform::WindowEvent;
    use slint::{LogicalPosition, Model, SharedString};

    fn mock() -> Arc<dyn EngineApi> {
        crate::bridge::mock::Mock::new(None, "review")
    }

    /// The mock's `shoot_stats` reply, read as the controller reads it.
    fn stats() -> ShootStats {
        let engine = mock();
        let value = engine
            .call("shoot_stats", json!({ "jobId": 1 }))
            .expect("the mock answers");
        serde_json::from_value(value).expect("the mock's payload is the ShootStats shape")
    }

    fn page() -> App {
        let app = window();
        app.global::<crate::AppState>().set_page("review".into());
        app.global::<Shell>().set_sheet_shoot_stats(true);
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
    fn the_sheet_reads_the_shoot_and_names_every_section() {
        let app = page();
        let state = app.global::<ShootStatsState>();
        assert!(!state.get_loading());
        assert!(!state.get_failed());
        assert!(state.get_read());
        assert!(state.get_has_data());
        assert_eq!(state.get_tiles().row_count(), 5, "the hero tiles");
        assert_eq!(state.get_cameras().row_count(), 1, "the camera rows");
        assert_eq!(state.get_lenses().row_count(), 2, "the lens rows");
        assert_eq!(state.get_exposure().row_count(), 4, "the exposure tiles");
        assert_eq!(state.get_f_stops().row_count(), 2, "the f-stop buckets");
        assert_eq!(state.get_shutters().row_count(), 2, "the shutter buckets");
        assert!(state.get_chips().row_count() >= 1, "the exposure ranges");
        assert_eq!(state.get_quality().row_count(), 3, "sharp, soft, blurred");
        assert!(state.get_mini().row_count() >= 1, "the mini stats");
        assert!(state.get_af_chips().row_count() >= 1, "the AF chips");
        assert_eq!(state.get_backfilled_note(), SharedString::from(""));
        assert!(count(&app, "Close") >= 1);
        assert!(count(&app, "Shoot statistics") >= 1);
        assert!(count(&app, "Subject sharpness") >= 1);
    }

    #[test]
    fn a_backfilled_read_says_how_many_frames_it_read() {
        let app = window();
        install(&app);
        fill(
            &app,
            &ShootStats {
                frames: Some(64),
                backfilled: Some(64),
                ..ShootStats::default()
            },
        );
        settle(&app);
        assert_eq!(
            app.global::<ShootStatsState>().get_backfilled_note(),
            SharedString::from("Read shot data for 64 frames.")
        );
    }

    #[test]
    fn an_empty_shoot_says_there_is_no_shot_data_yet() {
        let app = window();
        install(&app);
        fill(&app, &ShootStats::default());
        settle(&app);
        let state = app.global::<ShootStatsState>();
        assert!(state.get_read());
        assert!(!state.get_has_data());
        assert_eq!(state.get_tiles().row_count(), 0);
    }

    #[test]
    fn opening_the_sheet_starts_one_read_and_closing_drops_it() {
        let app = window();
        app.global::<crate::AppState>().set_page("review".into());
        let ctl = install(&app);
        attach(&ctl, mock());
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

    #[test]
    fn the_lede_names_the_album_or_falls_back_to_this_shoot() {
        let app = window();
        install(&app);
        sync_lede(&app, "Challenge Bathurst");
        assert_eq!(
            app.global::<ShootStatsState>().get_lede(),
            SharedString::from("For “Challenge Bathurst”")
        );
        sync_lede(&app, "");
        assert_eq!(
            app.global::<ShootStatsState>().get_lede(),
            SharedString::from("This shoot")
        );
    }
}
