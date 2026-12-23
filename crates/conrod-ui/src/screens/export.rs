// SPDX-License-Identifier: GPL-3.0-or-later

//! The Export sheet (`--sheet export`), split lane L44b.
//!
//! Everything React's `ExportSheet.tsx:69-128` shows: the counts of what
//! actually lands in the files, the XMP sidecars destination, the dry run,
//! and the Lightroom bridge send. The counts come from the open album's
//! `review` payload through the ported `conrod_view::export` (the summary
//! and its line) with the keepers the Review grid itself computes
//! (`conrod_view::stacks::keeper_ids` over `review::build_facts`); the
//! sentences are `export_rule`'s and `lightroom`'s. Sending runs
//! `lightroom_export` on the command pool and reports inline, never as a
//! toast (React's reason: the Write XMP path already toasts). The footer
//! sends the engine's `write` (dry or real) and closes the sheet, as
//! React's `onWrite(dryRun); onClose()` does.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use conrod_view::export::{export_line, export_rule, export_summary};
use conrod_view::i18n::t;
use conrod_view::lightroom::{lightroom_error, lightroom_export_line};
use conrod_view::review;
use conrod_view::stacks;
use conrod_view::types::LightroomExport;
use serde_json::json;
use slint::ComponentHandle;

use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::screens::review_sheets;
use crate::{App, ExportState, Shell};

thread_local! {
    /// The one Export sheet a window has, for the command pool's reply that
    /// lands on the loop with no `Rc` of its own to use.
    static INSTALLED: RefCell<Option<Rc<ExportCtl>>> = const { RefCell::new(None) };
}

fn installed() -> Option<Rc<ExportCtl>> {
    INSTALLED.with(|slot| slot.borrow().clone())
}

/// The sheet, the command pool and the engine when one is open.
pub struct ExportCtl {
    app: slint::Weak<App>,
    exec: RefCell<Option<Exec>>,
    engine: RefCell<Option<Arc<dyn EngineApi>>>,
    /// The album the sheet speaks of.
    job: Cell<i64>,
    /// Bumped when the sheet closes, so its late replies are dropped.
    generation: Cell<u64>,
    sending: Cell<bool>,
}

/// Install the sheet's callbacks. The window draws the sheet from the start,
/// so this is installed for every run; the engine arrives with [`attach`].
pub fn install(app: &App) -> Rc<ExportCtl> {
    let ctl = Rc::new(ExportCtl {
        app: app.as_weak(),
        exec: RefCell::new(None),
        engine: RefCell::new(None),
        job: Cell::new(-1),
        generation: Cell::new(0),
        sending: Cell::new(false),
    });
    INSTALLED.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));
    ExportCtl::wire(&ctl);
    ctl
}

/// Attach the running engine and the album it speaks of. A sheet that is
/// already up (the `--sheet export` demo) counts the album now; every
/// later raise counts on open.
pub fn attach(ctl: &Rc<ExportCtl>, engine: Arc<dyn EngineApi>) {
    if let Some(app) = ctl.app.upgrade() {
        let boot = engine.call("bootstrap", json!({})).ok();
        let jobs = review_sheets::jobs_of(boot.as_ref());
        let (job, album) = review_sheets::album_of(&app, &jobs);
        ctl.job.set(job);
        sync_lede(&app, &album);
    }
    *ctl.exec.borrow_mut() = Some(Exec::new(engine.clone()));
    *ctl.engine.borrow_mut() = Some(engine);
    let open = ctl
        .app
        .upgrade()
        .is_some_and(|app| app.global::<Shell>().get_sheet_export());
    if open {
        ctl.opened();
    }
}

impl ExportCtl {
    fn wire(ctl: &Rc<ExportCtl>) {
        if let Some(app) = ctl.app.upgrade() {
            let state = app.global::<ExportState>();
            {
                let ctl = ctl.clone();
                state.on_opened(move || ctl.opened());
            }
            {
                let ctl = ctl.clone();
                state.on_dismissed(move || ctl.dismiss());
            }
            {
                let ctl = ctl.clone();
                state.on_dry_run_toggled(move || ctl.dry_run_toggled());
            }
            {
                let ctl = ctl.clone();
                state.on_send_to_lightroom(move || ctl.send());
            }
            {
                let ctl = ctl.clone();
                state.on_export_write(move || ctl.write());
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

    /// The sheet closed: a send still in flight is no longer wanted, and the
    /// next raise starts with no sent line, as React's effect does.
    fn dismiss(&self) {
        self.generation.set(self.generation.get() + 1);
        self.sending.set(false);
        if let Some(app) = self.app.upgrade() {
            let state = app.global::<ExportState>();
            state.set_sending(false);
            state.set_sent_line("".into());
            state.set_sent_path("".into());
            state.set_send_error("".into());
            self.sync_send_label(&state);
        }
    }

    /// Refresh the open album id and lede from `Shell` before acting.
    fn refresh_job(&self, app: &App) -> i64 {
        let job = review_sheets::current_job(app, self.job.get());
        if job != self.job.get() {
            self.job.set(job);
        }
        if let Some(album) = review_sheets::album_label(app, job) {
            sync_lede(app, &album);
        }
        job
    }

    /// The sheet raised: the dry run starts off (Review's `dryRunFirst` is
    /// false) and the album is counted.
    fn opened(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        self.refresh_job(&app);
        {
            let state = app.global::<ExportState>();
            state.set_dry_run(false);
            state.set_confirm_label(t("Export", None, None).into());
            state.set_rule_line(export_rule().into());
        }
        self.count();
    }

    /// Count the album: its frames and keepers through the review payload,
    /// read off the window's thread.
    fn count(&self) {
        let (Some(engine), Some(app)) = (self.engine.borrow().clone(), self.app.upgrade()) else {
            return;
        };
        let job = self.refresh_job(&app);
        let generation = self.generation.get();
        let weak = self.app.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("conrod-export-count".to_string())
            .spawn(move || {
                let payload = match engine.review(job) {
                    Ok(payload) => Some(payload),
                    Err(error) => {
                        eprintln!("Conrod export: {error}");
                        None
                    }
                };
                let _ = weak.upgrade_in_event_loop(move |app| {
                    let Some(ctl) = installed() else {
                        return;
                    };
                    if ctl.generation.get() != generation {
                        return;
                    }
                    match payload {
                        Some(payload) => {
                            let facts = review::build_facts(&payload);
                            let keepers = stacks::keeper_ids(&payload.frames, &facts);
                            let summary = export_summary(Some(&payload.frames), Some(&keepers));
                            app.global::<ExportState>()
                                .set_counts_line(export_line(&summary).into());
                        }
                        None => {
                            app.global::<ExportState>().set_counts_line("".into());
                        }
                    }
                });
            })
        {
            eprintln!("Conrod export: {error}");
        }
    }

    /// The dry run flipped: the footer's primary follows it.
    fn dry_run_toggled(&self) {
        if let Some(app) = self.app.upgrade() {
            let state = app.global::<ExportState>();
            let dry = !state.get_dry_run();
            state.set_dry_run(dry);
            state.set_confirm_label(
                if dry {
                    t("Check what would be written", None, None)
                } else {
                    t("Export", None, None)
                }
                .into(),
            );
        }
    }

    /// Send the verdicts to Lightroom; the answer reports inline.
    fn send(&self) {
        if self.sending.get() {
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
        self.sending.set(true);
        let generation = self.generation.get();
        {
            let state = app.global::<ExportState>();
            state.set_sending(true);
            state.set_send_error("".into());
            state.set_last_command("lightroom_export".into());
            self.sync_send_label(&state);
        }
        exec.call(
            &app,
            "lightroom_export",
            json!({ "jobId": job }),
            move |app, reply| {
                let Some(ctl) = installed() else {
                    return;
                };
                if ctl.generation.get() != generation {
                    return;
                }
                ctl.sending.set(false);
                let state = app.global::<ExportState>();
                state.set_sending(false);
                match reply {
                    Ok(value) => match serde_json::from_value::<LightroomExport>(value) {
                        Ok(sent) => {
                            state.set_sent_line(lightroom_export_line(Some(&sent)).into());
                            state.set_sent_path(sent.path.into());
                        }
                        Err(error) => {
                            state.set_send_error(lightroom_error(&format!("{error}")).into());
                        }
                    },
                    Err(error) => {
                        state.set_send_error(lightroom_error(&format!("{error}")).into());
                    }
                }
                ctl.sync_send_label(&state);
            },
        );
    }

    /// The send button's words: sending, sent again, or the first send.
    fn sync_send_label(&self, state: &ExportState) {
        state.set_send_label(
            if self.sending.get() {
                t("Sending…", None, None)
            } else if !state.get_sent_line().is_empty() {
                t("Send again", None, None)
            } else {
                t("Send verdicts to Lightroom", None, None)
            }
            .into(),
        );
    }

    /// Write the XMP sidecars (or check what would be written), then close,
    /// as React's footer does. The write itself reports through the
    /// shell's toast (Review's `onWrite`), not here.
    fn write(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let job = self.refresh_job(&app);
        let dry_run = app.global::<ExportState>().get_dry_run();
        app.global::<ExportState>().set_last_command(if dry_run {
            "write:dry".into()
        } else {
            "write".into()
        });
        if let Some(exec) = self.exec.borrow().as_ref() {
            exec.call(
                &app,
                "write",
                json!({ "jobId": job, "dryRun": dry_run }),
                move |app, reply| {
                    if let Err(error) = reply {
                        eprintln!("Conrod export write: {error}");
                        crate::toast(app, &error.to_string(), true);
                    }
                },
            );
        }
        let shell = app.global::<Shell>();
        shell.set_sheet_export(false);
        shell.set_sheet("".into());
    }
}

/// The lede: what the sheet writes, next to which album's files.
fn sync_lede(app: &App, album: &str) {
    app.global::<ExportState>().set_lede(
        t(
            "Write what you decided about “{album}” next to the files, so Lightroom reads it.",
            Some(&[("album", album.to_string())]),
            None,
        )
        .into(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use slint::platform::WindowEvent;
    use slint::{LogicalPosition, SharedString};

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

    /// The sheet up over Review with its engine attached and the counts
    /// filled from the mock's review payload, as `count` lays them out.
    fn sheet() -> App {
        let app = window();
        app.global::<crate::AppState>().set_page("review".into());
        app.global::<Shell>().set_sheet_export(true);
        let ctl = install(&app);
        attach(&ctl, mock());
        let payload = mock().review(1).expect("the mock's review");
        let facts = review::build_facts(&payload);
        let keepers = stacks::keeper_ids(&payload.frames, &facts);
        let summary = export_summary(Some(&payload.frames), Some(&keepers));
        let state = app.global::<ExportState>();
        state.set_counts_line(export_line(&summary).into());
        state.set_rule_line(export_rule().into());
        settle(&app);
        app
    }

    #[test]
    fn every_control_on_the_sheet_is_named() {
        let app = sheet();
        for label in [
            "Dry run",
            "Send verdicts to Lightroom",
            "Cancel",
            "Export",
            "Close",
        ] {
            assert!(at(&app, label).is_some(), "no control named {label}");
        }
    }

    #[test]
    fn the_counts_are_the_albums_frames_keepers_rejects_and_the_rest() {
        let app = sheet();
        let line = app.global::<ExportState>().get_counts_line().to_string();
        assert!(line.contains("64 photos"), "{line}");
        assert!(line.contains("keepers"), "{line}");
        assert!(line.contains("rejected"), "{line}");
        assert!(line.contains("undecided"), "{line}");
        let rule = app.global::<ExportState>().get_rule_line().to_string();
        assert!(
            rule.contains("Keepers get their stars and a Pick."),
            "{rule}"
        );
        assert_eq!(
            app.global::<ExportState>().get_lede(),
            SharedString::from(
                "Write what you decided about “Challenge Bathurst” next to the files, so Lightroom reads it."
            )
        );
    }

    #[test]
    fn the_dry_run_relabels_the_primary_and_the_footer_writes_it() {
        let app = sheet();
        let state = app.global::<ExportState>();
        assert!(!state.get_dry_run());
        assert_eq!(state.get_confirm_label(), SharedString::from("Export"));
        state.invoke_dry_run_toggled();
        assert!(state.get_dry_run());
        assert_eq!(
            state.get_confirm_label(),
            SharedString::from("Check what would be written")
        );
        // The footer writes dry and closes, as React's does.
        let ctl = installed().unwrap();
        ctl.write();
        assert_eq!(state.get_last_command(), SharedString::from("write:dry"));
        assert!(!app.global::<Shell>().get_sheet_export());
    }

    #[test]
    fn a_send_reports_inline_and_renames_its_button() {
        let app = sheet();
        let ctl = installed().unwrap();
        let state = app.global::<ExportState>();
        let sent: LightroomExport = serde_json::from_value(
            mock()
                .call("lightroom_export", json!({ "jobId": 1 }))
                .expect("the mock answers"),
        )
        .expect("the mock's payload is the LightroomExport shape");
        state.set_sent_line(lightroom_export_line(Some(&sent)).into());
        state.set_sent_path(sent.path.clone().into());
        ctl.sync_send_label(&state);
        assert_eq!(state.get_send_label(), SharedString::from("Send again"));
        assert!(
            state.get_sent_line().contains("photos for Lightroom"),
            "{}",
            state.get_sent_line()
        );
        assert_eq!(state.get_sent_path(), SharedString::from(sent.path));
        // A fresh send clears the error and takes the sending words.
        ctl.sending.set(true);
        ctl.sync_send_label(&state);
        assert_eq!(state.get_send_label(), SharedString::from("Sending…"));
    }

    #[test]
    fn closing_clears_a_sent_line() {
        let app = sheet();
        let ctl = installed().unwrap();
        let state = app.global::<ExportState>();
        state.set_sent_line("64 frames for Lightroom".into());
        ctl.dismiss();
        assert_eq!(state.get_sent_line(), SharedString::from(""));
        assert_eq!(
            state.get_send_label(),
            SharedString::from("Send verdicts to Lightroom")
        );
    }
}
