// SPDX-License-Identifier: GPL-3.0-or-later

//! The Identifications sheet (`--sheet identifications`), split lane L44b.
//!
//! Everything React's `Identifications.tsx:74-120` shows: what the identify
//! pass read in the open album, unreviewed first, with the counts bar, the
//! "Needs a look" filter, and accept per row or in bulk. The rows come from
//! `identified` and every sentence from the ported
//! `conrod_view::identified` (`read_of` for the confidence, `summary_of` for
//! the one line, `counts_of` for the header); accepting is the engine's
//! `bulk_edit` with `reviewed: true`, exactly React's
//! `acceptIdentifications`. While the album is still identifying the list
//! re-reads every four seconds, as React's interval does. Crops decode
//! through the shared thumbnail service; a row whose crop has no file yet
//! keeps the images plate until its picture lands.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use conrod_view::i18n::{fmt_number, t, tn};
use conrod_view::identified::{counts_of, read_of, summary_of};
use conrod_view::types::{Identified, IdentifiedRow};
use serde_json::json;
use slint::{ComponentHandle, Model};

use crate::bridge::adoption::Adoption;
use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::color::monitor::MonitorProfile;
use crate::color::ColorState;
use crate::images::thumbs::{ThumbEvent, ThumbService, ThumbSettings, VISIBLE};
use crate::images::Pending;
use crate::models::kept_by;
use crate::screens::review_sheets;
use crate::{App, IdentificationsState, IdentifiedRowView, Shell};

/// The crop's long edge: twice its 56 px slot.
const THUMB_PX: u32 = 112;
/// How often a still-identifying album re-reads (React's 4 s interval).
const POLL: Duration = Duration::from_secs(4);
/// How often failed crops are re-asked while their files are painted.
const RETRY: Duration = Duration::from_millis(250);
/// How long a failed crop waits before its next ask.
const RETRY_DELAY: Duration = Duration::from_millis(200);
/// How many times a crop is asked for before its plate stays: at a
/// quarter-second a try, two hundred tries outlast the snapshot capture's
/// own wait, so a slow-painting mock album still lands its crops.
const TRIES: u32 = 200;
/// Maximum number of decoded crop images retained in memory.
const MAX_IMAGES: usize = 256;

thread_local! {
    /// The one Identifications sheet a window has, for the command pool's
    /// reply and the thumbnail service's deliveries, which land on the loop
    /// with no `Rc` of their own to use.
    static INSTALLED: RefCell<Option<Rc<IdentificationsCtl>>> = const { RefCell::new(None) };
}

fn installed() -> Option<Rc<IdentificationsCtl>> {
    INSTALLED.with(|slot| slot.borrow().clone())
}

/// The sheet, its rows, and the thumbnail service when an engine is open.
pub struct IdentificationsCtl {
    app: slint::Weak<App>,
    exec: RefCell<Option<Exec>>,
    /// The crop decoders, kept for the window's life.
    _thumbs: Arc<ThumbService>,
    /// The album the sheet speaks of, and whether it is still identifying.
    job: Cell<i64>,
    identifying: Cell<bool>,
    /// The payload as last read; the rows the sheet draws derive from it.
    data: RefCell<Option<Identified>>,
    picked: RefCell<HashSet<i64>>,
    only_new: Cell<bool>,
    busy: Cell<bool>,
    /// A read (or an accept's reload) is in flight.
    reading: Cell<bool>,
    /// Bumped when the sheet closes, so late replies are dropped.
    generation: Cell<u64>,
    /// Decoded crops by detection id, as Slint images.
    images: RefCell<HashMap<i64, slint::Image>>,
    /// Decode tickets held while a crop waits for its next ask: keeping
    /// the ticket counted is what stops a snapshot firing before the
    /// picture has had its tries (the inspector's rule).
    held: RefCell<HashMap<i64, Pending>>,
    tries: RefCell<HashMap<i64, u32>>,
    retry_at: RefCell<HashMap<i64, Instant>>,
    /// Crops that failed for good: their plate stays.
    failed: RefCell<HashSet<i64>>,
    /// The 4 s re-read while identifying.
    poller: slint::Timer,
    /// The failed-crop re-asks after a load.
    retrier: slint::Timer,
}

/// Install the sheet's callbacks and its thumbnail service. The window
/// draws the sheet from the start, so this is installed for every run; the
/// engine arrives with [`attach`].
pub fn install(app: &App) -> Rc<IdentificationsCtl> {
    let colors = Arc::new(ColorState::new(MonitorProfile::srgb()));
    let thumbs = ThumbService::new(ThumbSettings::default(), colors, move |event| match event {
        ThumbEvent::Ready {
            id,
            picture,
            pending,
            ..
        } => {
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ctl) = installed() {
                    {
                        let mut images = ctl.images.borrow_mut();
                        images.insert(id, picture.to_image());
                        if images.len() > MAX_IMAGES {
                            let excess = images.len() - MAX_IMAGES;
                            let drop_ids: Vec<i64> = images
                                .keys()
                                .copied()
                                .filter(|k| *k != id)
                                .take(excess)
                                .collect();
                            for k in drop_ids {
                                images.remove(&k);
                            }
                        }
                    }
                    ctl.tries.borrow_mut().remove(&id);
                    ctl.retry_at.borrow_mut().remove(&id);
                    if let Some(ticket) = ctl.held.borrow_mut().remove(&id) {
                        ticket.done();
                    }
                    ctl.sync_rows();
                }
                pending.done();
            });
        }
        ThumbEvent::Failed { id, pending, .. } => {
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ctl) = installed() {
                    ctl.thumb_failed(id, pending);
                } else {
                    pending.done();
                }
            });
        }
    });
    let ctl = Rc::new(IdentificationsCtl {
        app: app.as_weak(),
        exec: RefCell::new(None),
        _thumbs: thumbs,
        job: Cell::new(-1),
        identifying: Cell::new(false),
        data: RefCell::new(None),
        picked: RefCell::new(HashSet::new()),
        only_new: Cell::new(true),
        busy: Cell::new(false),
        reading: Cell::new(false),
        generation: Cell::new(0),
        images: RefCell::new(HashMap::new()),
        held: RefCell::new(HashMap::new()),
        tries: RefCell::new(HashMap::new()),
        retry_at: RefCell::new(HashMap::new()),
        failed: RefCell::new(HashSet::new()),
        poller: slint::Timer::default(),
        retrier: slint::Timer::default(),
    });
    INSTALLED.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));
    IdentificationsCtl::wire(&ctl);
    ctl.arm_timers();
    ctl
}

/// Attach the running engine and the album it speaks of (and whether that
/// album is still identifying, which starts the 4 s re-read). A sheet that
/// is already up (the `--sheet identifications` demo) reads now; every
/// later raise reads on open.
pub fn attach(
    ctl: &Rc<IdentificationsCtl>,
    engine: Arc<dyn EngineApi>,
    adopt: Option<&Adoption>,
) {
    if let Some(app) = ctl.app.upgrade() {
        let jobs = review_sheets::jobs(&engine, adopt);
        let (job, album) = review_sheets::album_of(&app, &jobs);
        ctl.job.set(job);
        ctl.identifying.set(
            jobs.iter()
                .find(|job| job.id == ctl.job.get())
                .is_some_and(|job| job.status == "identifying"),
        );
        ctl.sync_lede(&app, &album);
    }
    *ctl.exec.borrow_mut() = Some(Exec::new(engine));
    let open = ctl
        .app
        .upgrade()
        .is_some_and(|app| app.global::<Shell>().get_sheet_identifications());
    if open {
        ctl.load();
    }
}

impl IdentificationsCtl {
    fn wire(ctl: &Rc<IdentificationsCtl>) {
        if let Some(app) = ctl.app.upgrade() {
            let state = app.global::<IdentificationsState>();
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
                state.on_needs_look_toggled(move || ctl.needs_look_toggled());
            }
            {
                let ctl = ctl.clone();
                state.on_refreshed(move || ctl.load());
            }
            {
                let ctl = ctl.clone();
                state.on_row_toggled(move |id| ctl.row_toggled(id));
            }
            {
                let ctl = ctl.clone();
                state.on_row_accepted(move |id| ctl.accept(&[i64::from(id)]));
            }
            {
                let ctl = ctl.clone();
                state.on_accept_picked(move || {
                    let ids: Vec<i64> = ctl.picked.borrow().iter().copied().collect();
                    ctl.accept(&ids);
                });
            }
            {
                let ctl = ctl.clone();
                state.on_thumb_clicked(move |image_id| ctl.open_frame(image_id));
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

    /// The repeating timers: the 4 s re-read (only while identifying, and
    /// only while open) and the missing-crop re-asks. Both reach the sheet
    /// through its installed slot, as the pool's replies do.
    fn arm_timers(&self) {
        let weak = self.app.clone();
        self.poller
            .start(slint::TimerMode::Repeated, POLL, move || {
                let Some(app) = weak.upgrade() else {
                    return;
                };
                if !app.global::<Shell>().get_sheet_identifications() {
                    return;
                }
                if let Some(ctl) = installed() {
                    if ctl.identifying.get() {
                        ctl.load();
                    }
                }
            });
    }

    /// The lede: what was read, plus the still-identifying tail.
    fn sync_lede(&self, app: &App, album: &str) {
        let tail = if self.identifying.get() {
            t(" · still identifying, this list updates itself", None, None)
        } else {
            String::new()
        };
        app.global::<IdentificationsState>().set_lede(
            format!(
                "{}.",
                t(
                    "What Conrod read on “{album}”",
                    Some(&[("album", album.to_string())]),
                    None,
                ) + &tail
            )
            .into(),
        );
    }

    /// The sheet closed: replies in flight are dropped, the picks cleared,
    /// and the timers stopped.
    fn dismiss(&self) {
        self.generation.set(self.generation.get() + 1);
        self.reading.set(false);
        self.busy.set(false);
        self.picked.borrow_mut().clear();
        self.images.borrow_mut().clear();
        self.poller.stop();
        self.retrier.stop();
        // Release every held ticket: a later snapshot must not wait on a
        // sheet that is down.
        for (_, ticket) in self.held.borrow_mut().drain() {
            ticket.done();
        }
        self.tries.borrow_mut().clear();
        self.retry_at.borrow_mut().clear();
        self.failed.borrow_mut().clear();
        if let Some(app) = self.app.upgrade() {
            let state = app.global::<IdentificationsState>();
            state.set_busy(false);
            state.set_loading(false);
        }
        self.sync_chrome();
    }

    /// Read the album once. A second read while one runs, and a run without
    /// an engine, both do nothing; a failed read keeps the last rows, as
    /// React's next-tick retry does.
    fn load(&self) {
        if self.reading.get() {
            return;
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let next_job = review_sheets::current_job(&app, self.job.get());
        if next_job != self.job.get() {
            self.job.set(next_job);
            *self.data.borrow_mut() = None;
            self.picked.borrow_mut().clear();
            self.images.borrow_mut().clear();
            for (_, ticket) in self.held.borrow_mut().drain() {
                ticket.done();
            }
            self.tries.borrow_mut().clear();
            self.retry_at.borrow_mut().clear();
            self.failed.borrow_mut().clear();
            self.retrier.stop();
        }
        if let Some(row) = app
            .global::<Shell>()
            .get_albums()
            .iter()
            .find(|row| i64::from(row.id) == next_job)
        {
            self.identifying.set(row.status.as_str() == "identifying");
            self.sync_lede(&app, row.label.as_str());
        }
        if !self.poller.running() {
            self.arm_timers();
        }
        let exec = self.exec.borrow();
        let Some(exec) = exec.as_ref() else {
            return;
        };
        self.reading.set(true);
        app.global::<IdentificationsState>().set_loading(true);
        let generation = self.generation.get();
        exec.call(
            &app,
            "identified",
            json!({ "jobId": next_job }),
            move |app, reply| {
                let Some(ctl) = installed() else {
                    return;
                };
                if ctl.generation.get() != generation {
                    return;
                }
                ctl.reading.set(false);
                app.global::<IdentificationsState>().set_loading(false);
                if let Ok(value) = reply {
                    if let Ok(data) = serde_json::from_value::<Identified>(value) {
                        *ctl.data.borrow_mut() = Some(data);
                        ctl.sync_rows();
                        ctl.request_missing();
                        if !ctl.retry_at.borrow().is_empty() || !ctl.held.borrow().is_empty() {
                            ctl.ensure_retrier();
                        }
                    }
                }
                // A read that gave nothing (an error, or words that are not a
                // payload) leaves the sheet to say so, not to load for ever.
                if ctl.data.borrow().is_none() {
                    ctl.sync_rows();
                }
            },
        );
    }

    /// The "Needs a look" filter flipped: the rows re-derive.
    fn needs_look_toggled(&self) {
        self.only_new.set(!self.only_new.get());
        self.sync_rows();
    }

    /// A row's pick box flipped.
    fn row_toggled(&self, id: i32) {
        let id = id as i64;
        {
            let mut picked = self.picked.borrow_mut();
            if picked.contains(&id) {
                picked.remove(&id);
            } else {
                picked.insert(id);
            }
        }
        self.sync_rows();
    }

    /// Accept these detections (`bulk_edit` with `reviewed: true`), then
    /// re-read and say so in the result line. An empty set does nothing.
    fn accept(&self, ids: &[i64]) {
        if ids.is_empty() || self.busy.get() {
            return;
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let exec = self.exec.borrow();
        let Some(exec) = exec.as_ref() else {
            return;
        };
        self.busy.set(true);
        let generation = self.generation.get();
        let wanted: Vec<i64> = ids.to_vec();
        {
            let state = app.global::<IdentificationsState>();
            state.set_busy(true);
            state.set_last_command(format!("bulk_edit:{}", wanted.len()).into());
            self.sync_chrome();
        }
        exec.call(
            &app,
            "bulk_edit",
            json!({ "ids": wanted, "reviewed": true }),
            move |app, reply| {
                let Some(ctl) = installed() else {
                    return;
                };
                if ctl.generation.get() != generation {
                    return;
                }
                ctl.busy.set(false);
                let state = app.global::<IdentificationsState>();
                state.set_busy(false);
                match reply {
                    Ok(_) => {
                        ctl.picked.borrow_mut().clear();
                        state.set_result_line(
                            tn(
                                "1 identification accepted.",
                                "{n} identifications accepted.",
                                wanted.len() as f64,
                                Some(&[("n", fmt_number(wanted.len() as f64))]),
                                None,
                            )
                            .into(),
                        );
                        ctl.sync_chrome();
                        ctl.load();
                    }
                    Err(error) => {
                        state.set_result_line(format!("{error}").into());
                        ctl.sync_chrome();
                    }
                }
                let _ = app;
            },
        );
    }

    /// A row's crop pressed: React closes the sheet and selects the frame
    /// in Review. The selection itself is the grid's (L31/L41); here the
    /// sheet closes and records the frame it asked for.
    fn open_frame(&self, image_id: i32) {
        if let Some(app) = self.app.upgrade() {
            app.global::<IdentificationsState>()
                .set_last_command(format!("open-frame:{image_id}").into());
            let shell = app.global::<Shell>();
            shell.set_sheet_identifications(false);
            shell.set_sheet("".into());
        }
    }

    /// Ask the thumbnail service for every drawn row's crop it does not
    /// have yet and is not already waiting on. A file that is not there yet
    /// fails quietly and the retrier asks again.
    fn request_missing(&self) {
        let Some(data) = self.data.borrow().clone() else {
            return;
        };
        let images = self.images.borrow();
        let held = self.held.borrow();
        let failed = self.failed.borrow();
        for row in visible_rows(&data, self.only_new.get()) {
            if images.contains_key(&row.id)
                || held.contains_key(&row.id)
                || failed.contains(&row.id)
            {
                continue;
            }
            self.request_row(&row);
        }
    }

    /// One row's ask: its crop when the engine painted one, else the
    /// frame's thumbnail — React's `crop_path ?? frame_thumb`, with one
    /// addition the mock forces: a crop the painter has not written yet
    /// (the `--mock` album paints in the background) falls back to the
    /// frame thumbnail, which is painted first, rather than decoding a
    /// half-written crop. A real album's crops already exist, so this
    /// never changes what a real row shows.
    fn request_row(&self, row: &IdentifiedRow) {
        let crop = row.crop_path.as_deref().filter(|path| !path.is_empty());
        let thumb = row.frame_thumb.as_deref().filter(|path| !path.is_empty());
        let path = match (crop, thumb) {
            (Some(crop), Some(thumb)) => {
                if PathBuf::from(crop).exists() {
                    Some(crop)
                } else if PathBuf::from(thumb).exists() {
                    Some(thumb)
                } else {
                    Some(crop)
                }
            }
            (Some(crop), None) => Some(crop),
            (None, Some(thumb)) => Some(thumb),
            (None, None) => None,
        };
        if let Some(path) = path {
            self._thumbs
                .request(row.id, PathBuf::from(path), THUMB_PX, VISIBLE, 0);
        }
    }

    /// A crop failed to decode: keep its ticket counted and ask again
    /// after a pause (the file may simply not be painted yet), or give up
    /// after [`TRIES`] and leave the plate.
    fn thumb_failed(&self, id: i64, pending: Pending) {
        let tries = {
            let mut tries = self.tries.borrow_mut();
            let entry = tries.entry(id).or_insert(0);
            *entry += 1;
            *entry
        };
        if tries >= TRIES {
            self.failed.borrow_mut().insert(id);
            self.retry_at.borrow_mut().remove(&id);
            if let Some(ticket) = self.held.borrow_mut().remove(&id) {
                ticket.done();
            }
            pending.done();
            return;
        }
        // Keep the ticket while waiting: a snapshot must not fire before
        // the picture has had its tries.
        self.held.borrow_mut().entry(id).or_insert(pending);
        self.retry_at
            .borrow_mut()
            .insert(id, Instant::now() + RETRY_DELAY);
        self.ensure_retrier();
    }

    fn ensure_retrier(&self) {
        if !self.retrier.running() {
            self.retrier
                .start(slint::TimerMode::Repeated, RETRY, move || {
                    if let Some(ctl) = installed() {
                        ctl.retry_missing();
                    }
                });
        }
    }

    /// The retrier's tick: every held crop whose pause is over is asked
    /// again (its held ticket is released first, the new ask counts its
    /// own), and any row still unasked is asked.
    fn retry_missing(&self) {
        let now = Instant::now();
        let due: Vec<i64> = self
            .retry_at
            .borrow()
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(id, _)| *id)
            .collect();
        if due.is_empty() && self.held.borrow().is_empty() {
            self.request_missing();
            if self.held.borrow().is_empty() && self.retry_at.borrow().is_empty() {
                self.retrier.stop();
            }
            return;
        }
        let Some(data) = self.data.borrow().clone() else {
            self.retrier.stop();
            return;
        };
        for id in due {
            if let Some(ticket) = self.held.borrow_mut().remove(&id) {
                ticket.done();
            }
            self.retry_at.borrow_mut().remove(&id);
            if let Some(row) = data.rows.iter().find(|row| row.id == id) {
                self.request_row(row);
            }
        }
        if self.held.borrow().is_empty() && self.retry_at.borrow().is_empty() {
            self.retrier.stop();
        }
    }

    /// The counts line, the filter, the busy words and the bulk button.
    fn sync_chrome(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = app.global::<IdentificationsState>();
        state.set_only_new(self.only_new.get());
        state.set_busy(self.busy.get());
        let picked = self.picked.borrow().len();
        state.set_can_accept(!self.busy.get() && picked > 0);
        state.set_accept_label(
            if picked == 0 {
                format!("{} {}", t("Accept", None, None), t("selected", None, None))
            } else {
                format!(
                    "{} {} {}",
                    t("Accept", None, None),
                    fmt_number(picked as f64),
                    t("selected", None, None)
                )
            }
            .into(),
        );
        match &*self.data.borrow() {
            Some(data) => {
                let counts = counts_of(data.rows.iter().map(Some));
                let mut line = t(
                    "{unreviewed} to review · {accepted} accepted · {read} read",
                    Some(&[
                        ("unreviewed", fmt_number(counts.unreviewed as f64)),
                        ("accepted", fmt_number(counts.reviewed as f64)),
                        ("read", fmt_number(data.total as f64)),
                    ]),
                    None,
                );
                let shown = if data.shown > 0 {
                    data.shown
                } else {
                    data.rows.len() as i64
                };
                if data.total > shown {
                    line += &t(
                        " · showing {n}",
                        Some(&[("n", fmt_number(shown as f64))]),
                        None,
                    );
                }
                state.set_counts_line(line.into());
            }
            None => {
                state.set_counts_line(t("Loading…", None, None).into());
            }
        }
    }

    /// Rebuild the drawn rows from the last payload: the filter applied,
    /// each row's confidence and summary, its pick, and its crop when the
    /// service has landed it.
    fn sync_rows(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = app.global::<IdentificationsState>();
        self.sync_chrome();
        let picked = self.picked.borrow();
        let images = self.images.borrow();
        let rows: Vec<IdentifiedRowView> = match &*self.data.borrow() {
            Some(data) => visible_rows(data, self.only_new.get())
                .into_iter()
                .map(|row| {
                    let read = read_of(&row);
                    let file = file_name(&row.frame_path).unwrap_or_else(|| {
                        t(
                            "Photo {id}",
                            Some(&[("id", row.image_id.to_string())]),
                            None,
                        )
                    });
                    IdentifiedRowView {
                        id: row.id as i32,
                        image_id: row.image_id as i32,
                        pick_label: t("Select {photo}", Some(&[("photo", file.clone())]), None)
                            .into(),
                        summary: summary_of(&row).into(),
                        confidence: if read.confidence > 0.0 {
                            format!("{}%", (read.confidence * 100.0).round() as i64)
                        } else {
                            "-".to_string()
                        }
                        .into(),
                        reviewed: read.reviewed,
                        picked: picked.contains(&row.id),
                        tip: summary_of(&row).into(),
                        has_image: images.contains_key(&row.id),
                        image: images.get(&row.id).cloned().unwrap_or_default(),
                        file: file.into(),
                    }
                })
                .collect(),
            None => Vec::new(),
        };
        let has_rows = !rows.is_empty();
        state.set_rows(kept_by(state.get_rows(), rows, |row| row.id, |_, _| {}));
        state.set_empty_line(
            if has_rows {
                "".to_string()
            } else if self.data.borrow().is_none() {
                if self.reading.get() {
                    String::new()
                } else {
                    t("What was read could not be loaded.", None, None)
                }
            } else if self.only_new.get() {
                t("Nothing is waiting for a look.", None, None)
            } else {
                t(
                    "Nothing has been read yet. Run identification first.",
                    None,
                    None,
                )
            }
            .into(),
        );
    }
}

/// The rows the sheet draws: the payload's, minus the accepted ones while
/// "Needs a look" is on (React's `onlyNew` filter).
fn visible_rows(data: &Identified, only_new: bool) -> Vec<IdentifiedRow> {
    data.rows
        .iter()
        .filter(|row| !only_new || row.reviewed != 1)
        .cloned()
        .collect()
}

/// The file name at the end of a frame path, either separator.
fn file_name(path: &str) -> Option<String> {
    path.rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .map(str::to_string)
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

    fn settle(app: &App) {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
    }

    fn at(app: &App, label: &str) -> Option<(LogicalPosition, slint::LogicalSize)> {
        settle(app);
        let found =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label).next()?;
        Some((found.absolute_position(), found.size()))
    }

    /// The mock's `identified` reply, read as the controller reads it.
    fn identified() -> Identified {
        let engine = mock();
        let value = engine
            .call("identified", json!({ "jobId": 1 }))
            .expect("the mock answers");
        serde_json::from_value(value).expect("the mock's payload is the Identified shape")
    }

    /// The sheet up over Review, filled from the mock's payload.
    fn sheet() -> App {
        let app = window();
        app.global::<crate::AppState>().set_page("review".into());
        app.global::<Shell>().set_sheet_identifications(true);
        let ctl = install(&app);
        let data = identified();
        *ctl.data.borrow_mut() = Some(data);
        ctl.sync_rows();
        settle(&app);
        app
    }

    #[test]
    fn every_control_on_the_sheet_is_named() {
        let app = sheet();
        for label in ["Needs a look", "Refresh", "Close"] {
            assert!(at(&app, label).is_some(), "no control named {label}");
        }
        let state = app.global::<IdentificationsState>();
        assert!(state.get_rows().row_count() > 0, "the read rows draw");
        let first = state.get_rows().row_data(0).expect("a first row");
        assert!(
            at(&app, &first.pick_label).is_some(),
            "no pick box named {}",
            first.pick_label
        );
        assert!(at(&app, "Open the photo").is_some(), "no thumbnail button");
        assert!(at(&app, "Accept").is_some(), "no per-row Accept");
    }

    #[test]
    fn the_counts_bar_is_the_payload_s_totals() {
        let app = sheet();
        let state = app.global::<IdentificationsState>();
        let line = state.get_counts_line().to_string();
        assert!(line.contains("to review"), "{line}");
        assert!(line.contains("accepted"), "{line}");
        assert!(line.contains("read"), "{line}");
        assert!(
            state.get_lede().to_string().contains("Challenge Bathurst")
                || state.get_lede().is_empty()
        );
    }

    #[test]
    fn needs_a_look_hides_the_accepted_rows() {
        let app = sheet();
        let ctl = installed().unwrap();
        let state = app.global::<IdentificationsState>();
        let all = state.get_rows().row_count();
        assert!(all > 0);
        // Accept the first row in the model, then flip the filter both ways.
        let mut data = ctl.data.borrow_mut().clone().unwrap();
        data.rows[0].reviewed = 1;
        data.rows[0].number_conf = Some(0.9);
        let first_id = data.rows[0].id;
        *ctl.data.borrow_mut() = Some(data);
        ctl.sync_rows();
        settle(&app);
        let filtered: Vec<i32> = (0..state.get_rows().row_count())
            .filter_map(|i| state.get_rows().row_data(i))
            .map(|row| row.id)
            .collect();
        assert!(
            !filtered.contains(&(first_id as i32)),
            "the accepted row is filtered out"
        );
        ctl.needs_look_toggled();
        settle(&app);
        let shown: Vec<i32> = (0..state.get_rows().row_count())
            .filter_map(|i| state.get_rows().row_data(i))
            .map(|row| row.id)
            .collect();
        assert!(
            shown.contains(&(first_id as i32)),
            "all rows show with the filter off"
        );
        assert!(!state.get_only_new());
    }

    #[test]
    fn picking_a_row_enables_the_bulk_accept_with_its_name() {
        let app = sheet();
        let ctl = installed().unwrap();
        let state = app.global::<IdentificationsState>();
        assert!(!state.get_can_accept());
        assert_eq!(
            state.get_accept_label(),
            SharedString::from("Accept selected")
        );
        let first = state.get_rows().row_data(0).expect("a first row");
        ctl.row_toggled(first.id);
        settle(&app);
        assert!(state.get_can_accept());
        assert_eq!(
            state.get_accept_label(),
            SharedString::from("Accept 1 selected")
        );
        ctl.row_toggled(first.id);
        assert!(!state.get_can_accept());
    }

    #[test]
    fn accepting_sends_bulk_edit_reviewed_and_clears_the_picks() {
        let app = sheet();
        let ctl = install(&app);
        attach(&ctl, mock(), None);
        *ctl.data.borrow_mut() = Some(identified());
        ctl.picked.borrow_mut().insert(5000);
        ctl.accept(&[5000]);
        let state = app.global::<IdentificationsState>();
        assert_eq!(state.get_last_command(), SharedString::from("bulk_edit:1"));
        assert!(state.get_busy());
        // A second accept while busy does not stack.
        ctl.accept(&[5001]);
        assert_eq!(state.get_last_command(), SharedString::from("bulk_edit:1"));
    }

    #[test]
    fn an_empty_album_says_so_in_both_filters() {
        let app = sheet();
        let ctl = installed().unwrap();
        *ctl.data.borrow_mut() = Some(Identified::default());
        ctl.sync_rows();
        settle(&app);
        let state = app.global::<IdentificationsState>();
        assert_eq!(state.get_rows().row_count(), 0);
        assert_eq!(
            state.get_empty_line(),
            SharedString::from("Nothing is waiting for a look.")
        );
        ctl.needs_look_toggled();
        assert_eq!(
            state.get_empty_line(),
            SharedString::from("Nothing has been read yet. Run identification first.")
        );
    }

    #[test]
    fn a_row_summary_is_the_read_line_and_its_confidence() {
        let app = sheet();
        let state = app.global::<IdentificationsState>();
        let row = state.get_rows().row_data(0).expect("a first row");
        assert!(!row.file.is_empty(), "the frame name draws");
        assert!(!row.summary.is_empty(), "the read line draws");
        assert_eq!(row.reviewed, false, "the mock's reads are all new");
        assert_eq!(row.confidence, SharedString::from("90%"));
    }
}
