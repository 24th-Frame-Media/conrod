//! The Conrod Bridge plug-in card of Settings → External (L53b), shown where
//! Lightroom Classic is on this computer.
//!
//! React's `LightroomBridge.tsx`. The words are `conrod_view::lightroom_plugin`'s
//! (`plugin_status_line`, `plugin_bundle_line`), and the commands are the bridge's
//! (`lightroom_plugin_status`, `install_lightroom_plugin`,
//! `remove_lightroom_plugin`). A plug-in that is put in or taken out is the
//! setting `lightroom_bridge` too, saved with it.
//!
//! `window.confirm` in the remove path is the shell's confirm sheet
//! (`dialogs::confirm`, L36a), with React's same sentence.

use std::cell::RefCell;
use std::rc::Rc;

use conrod_view::i18n::t;
use conrod_view::lightroom::lightroom_error;
use conrod_view::lightroom_plugin::{plugin_bundle_line, plugin_status_line};
use conrod_view::types::{LightroomPluginAction, LightroomPluginStatus};
use serde_json::{json, Value};
use slint::ComponentHandle;

use crate::bridge::exec::Exec;
use crate::screens::{programs, settings};
use crate::{App, LightroomState};

/// What stays alive between the card's callbacks.
struct Lightroom {
    exec: Rc<RefCell<Option<Exec>>>,
}

thread_local! {
    static CTL: RefCell<Option<Rc<RefCell<Lightroom>>>> = const { RefCell::new(None) };
}

fn with_ctl<R>(work: impl FnOnce(&Rc<RefCell<Lightroom>>) -> R) -> Option<R> {
    let ctl = CTL.with(|slot| slot.borrow().clone());
    ctl.map(|ctl| work(&ctl))
}

/// Run `work` with the page's command pool, if the engine is open. The pool is
/// not `Clone` (it owns its threads), so it is borrowed only while the job is
/// queued; the reply comes back later on the event loop.
fn with_exec(work: impl FnOnce(&Exec)) {
    with_ctl(|ctl| {
        let exec = ctl.borrow().exec.clone();
        let exec_ref = exec.borrow();
        if let Some(exec) = exec_ref.as_ref() {
            work(exec);
        }
    });
}

fn words(text: &str) -> String {
    t(text, None, None)
}

/// Wire the plug-in card. The engine's command pool may not be open yet; the
/// calls wait for it inside `with_exec`.
pub fn install(app: &App, exec: Rc<RefCell<Option<Exec>>>) {
    let ctl = Rc::new(RefCell::new(Lightroom { exec }));
    CTL.with(|slot| *slot.borrow_mut() = Some(ctl));

    let state = app.global::<LightroomState>();
    {
        let weak = app.as_weak();
        state.on_install_asked(move || {
            if let Some(app) = weak.upgrade() {
                install_plugin(&app);
            }
        });
    }
    {
        let weak = app.as_weak();
        state.on_remove_asked(move || {
            let Some(app) = weak.upgrade() else { return };
            let weak = app.as_weak();
            crate::dialogs::confirm(
                &app,
                &words("Remove the plug-in?"),
                &words(
                    "Remove the Conrod Bridge from Lightroom Classic? Your photos and catalog are not touched.",
                ),
                &words("Remove plug-in"),
                false,
                move |go| {
                    if go {
                        if let Some(app) = weak.upgrade() {
                            remove_plugin(&app);
                        }
                    }
                },
            );
        });
    }
}

/// The tab came up: ask the bridge for the plug-in's state.
pub fn load(app: &App) {
    if programs::known().lightroom.found {
        refresh(app);
    }
}

fn refresh(app: &App) {
    with_exec(|exec| {
        exec.call(app, "lightroom_plugin_status", json!({}), |app, result| {
            match result {
                Ok(value) => {
                    let status: Option<LightroomPluginStatus> = serde_json::from_value(value).ok();
                    fill(app, status.as_ref());
                }
                Err(error) => {
                    // The error is the row's line. Install stays usable.
                    let state = app.global::<LightroomState>();
                    state.set_installed(false);
                    state.set_bundled(true);
                    state.set_status_line(lightroom_error(&error.to_string()).into());
                    state.set_bundle_line("".into());
                }
            }
        });
    });
}

/// Put a status (or none, while checking) on the card's row and note.
fn fill(app: &App, status: Option<&LightroomPluginStatus>) {
    let state = app.global::<LightroomState>();
    state.set_installed(status.is_some_and(|status| status.installed));
    state.set_bundled(status.map_or(true, |status| status.bundled));
    state.set_status_line(plugin_status_line(status).into());
    state.set_bundle_line(plugin_bundle_line(status).unwrap_or_default().into());
}

/// Put the plug-in in or take it out, and save that it is so: the engine keeps
/// an installed one current and has a package ready for it after every write.
fn carry_out(app: &App, install: bool, done: fn(&App, Value)) {
    if app.global::<LightroomState>().get_busy() {
        return;
    }
    let action = if install {
        "install_lightroom_plugin"
    } else {
        "remove_lightroom_plugin"
    };
    with_exec(|exec| {
        app.global::<LightroomState>().set_busy(true);
        exec.run_or(
            app,
            move |engine| -> anyhow::Result<(Value, Value)> {
                let reply = engine.call(action, json!({}))?;
                let saved = engine.call("save_settings", json!({ "lightroom_bridge": install }))?;
                Ok((reply, saved))
            },
            move |app, result| {
                app.global::<LightroomState>().set_busy(false);
                match result {
                    Ok((reply, saved)) => {
                        settings::saved(app, &saved);
                        done(app, reply);
                        refresh(app);
                    }
                    Err(error) => crate::toast(app, &lightroom_error(&error.to_string()), true),
                }
            },
            |app| app.global::<LightroomState>().set_busy(false),
        );
    });
}

fn install_plugin(app: &App) {
    carry_out(app, true, |app, reply| {
        let action: LightroomPluginAction = serde_json::from_value(reply).unwrap_or_default();
        let said = if action.updated.unwrap_or(false) {
            "Plug-in installed in Lightroom Classic."
        } else {
            "The plug-in is already up to date."
        };
        crate::toast(app, &words(said), false);
    });
}

fn remove_plugin(app: &App) {
    carry_out(app, false, |app, _| {
        crate::toast(
            app,
            &words("Plug-in removed from Lightroom Classic."),
            false,
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{testing, SettingsState};
    use slint::LogicalSize;

    fn page(tab: &str, name: &str, height: f32) -> crate::App {
        testing::backend();
        let app = testing::window();
        crate::dialogs::install(&app);
        app.window().set_size(LogicalSize::new(1440.0, height));
        app.global::<crate::AppState>().set_page("settings".into());
        let prefs = crate::prefs::Prefs::load(std::env::temp_dir().join(format!(
            "conrod-lightroom-{name}-{}.json",
            std::process::id()
        )));
        crate::screens::settings::install(
            &app,
            Some(tab),
            Some(json!({ "greycard_sync": true, "use_lightroom": false })),
            Rc::new(RefCell::new(None)),
            Rc::new(RefCell::new(prefs)),
        );
        found(&app, true, true);
        settle(&app);
        app
    }

    /// What of the other photo programs is on this computer.
    fn found(app: &crate::App, lightroom: bool, greycard: bool) {
        let mut here = conrod_view::programs::Programs::default();
        here.lightroom.found = lightroom;
        here.lightroom.plugin = lightroom;
        here.greycard.cli_found = greycard;
        here.greycard.ui_found = greycard;
        programs::set(app, here);
    }

    fn settle(app: &crate::App) {
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(0.0, 0.0),
            });
    }

    fn at_control(app: &crate::App, label: &str) -> Option<(slint::LogicalPosition, LogicalSize)> {
        use i_slint_backend_testing::{AccessibleRole, ElementHandle};
        settle(app);
        let interactive = [
            AccessibleRole::Button,
            AccessibleRole::Switch,
            AccessibleRole::TextInput,
            AccessibleRole::Tab,
        ];
        // The last match is the one drawn on top: an open confirm's Cancel
        // comes after a closed sheet's.
        let matches: Vec<_> = ElementHandle::find_by_accessible_label(app, label)
            .filter(|element| {
                element
                    .accessible_role()
                    .is_some_and(|role| interactive.contains(&role))
            })
            .collect();
        matches
            .last()
            .map(|element| (element.absolute_position(), element.size()))
    }

    fn click(app: &crate::App, x: f32, y: f32) {
        use slint::platform::{PointerEventButton, WindowEvent};
        let position = slint::LogicalPosition::new(x, y);
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Left,
            },
            WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            },
        ] {
            app.window().dispatch_event(event);
        }
    }

    fn click_on(app: &crate::App, label: &str) {
        let (at, size) = at_control(app, label).unwrap_or_else(|| panic!("{label} is on the page"));
        click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    }

    fn status(installed: bool) -> LightroomPluginStatus {
        LightroomPluginStatus {
            installed,
            bundled: true,
            bundled_version: "1.0.0".into(),
            ..LightroomPluginStatus::default()
        }
    }

    #[test]
    fn the_tab_speaks_of_the_programs_that_are_here() {
        let app = page("lightroom", "mount", 920.0);
        assert_eq!(app.global::<SettingsState>().get_active(), "lightroom");
        // Lightroom is here: its plug-in's card, with the checking line while
        // the bridge has not answered, and nobody is asked whether they use it.
        assert!(at_control(&app, "Install plug-in").is_some());
        assert!(at_control(&app, "I use Lightroom Classic").is_none());
        assert!(at_control(&app, "Keep the Greycard library up to date").is_some());
        assert!(at_control(&app, "Get Greycard").is_none());
        let state = app.global::<LightroomState>();
        assert_eq!(state.get_status_line(), "Checking…");
        assert_eq!(state.get_bundle_line(), "");

        found(&app, false, false);
        assert!(at_control(&app, "Install plug-in").is_none());
        assert!(at_control(&app, "Keep the Greycard library up to date").is_none());
        assert!(at_control(&app, "Get Greycard").is_some());
        // Without Lightroom its name is read only by those who open the fold.
        assert!(at_control(&app, "I use Lightroom Classic").is_none());
        app.global::<SettingsState>()
            .invoke_fold_section("lightroom".into());
        assert!(at_control(&app, "I use Lightroom Classic").is_some());
    }

    #[test]
    fn the_card_follows_the_status_it_is_given() {
        let app = page("lightroom", "fill", 920.0);
        let mut installed = status(true);
        installed.version = Some("1.0.0".into());
        installed.running = true;
        fill(&app, Some(&installed));
        let state = app.global::<LightroomState>();
        assert!(state.get_installed());
        assert_eq!(
            state.get_status_line(),
            "Installed v1.0.0: restart Lightroom to load it"
        );

        let mut missing = status(false);
        missing.bundled = false;
        fill(&app, Some(&missing));
        assert!(!state.get_installed());
        assert!(!state.get_bundled());
        assert_eq!(state.get_status_line(), "Not installed");
        assert_eq!(
            state.get_bundle_line(),
            "This build does not carry the plug-in."
        );

        // No answer yet: the checking line, and Install stays usable.
        fill(&app, None);
        assert!(!state.get_installed());
        assert!(state.get_bundled());
        assert_eq!(state.get_status_line(), "Checking…");
    }

    #[test]
    fn removing_the_plug_in_asks_first_and_cancel_keeps_it() {
        let app = page("lightroom", "confirm", 2400.0);
        fill(&app, Some(&status(true)));
        settle(&app);
        click_on(&app, "Remove plug-in");
        let state = app.global::<LightroomState>();
        assert!(
            app.get_confirm_open(),
            "Remove asks on the shell's confirm sheet"
        );
        click_on(&app, "Cancel");
        assert!(!app.get_confirm_open(), "Cancel closes the confirm");
        assert!(state.get_installed(), "nothing was removed");
    }

    #[test]
    fn installing_with_no_engine_is_quiet_and_leaves_the_draft_alone() {
        let app = page("lightroom", "noengine", 2400.0);
        click_on(&app, "Install plug-in");
        settle(&app);
        assert!(!app.global::<LightroomState>().get_busy());
        assert!(!app.global::<SettingsState>().get_dirty());
    }
}
