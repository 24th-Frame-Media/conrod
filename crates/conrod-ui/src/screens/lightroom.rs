//! The Settings page's Lightroom tab (L53b): the Conrod Bridge plug-in card.
//!
//! React's `LightroomBridge.tsx`. The words are `conrod_view::lightroom_plugin`'s
//! (`plugin_status_line`, `plugin_bundle_line`), and the commands are the bridge's
//! (`lightroom_plugin_status`, `install_lightroom_plugin`,
//! `remove_lightroom_plugin`). The tab's plain rows are still the Settings
//! page's generic cards, as React renders them with `SettingsSection`.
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
use crate::{App, LightroomState, SettingsState};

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

/// Ask the bridge for the plug-in's state and put it on the card. Called when
/// the engine opens and whenever the Lightroom tab is picked.
pub fn load(app: &App) {
    refresh(app);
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
                    // React keeps `status` null on a failed read: the error is
                    // the row's line and Install stays usable.
                    let state = app.global::<LightroomState>();
                    state.set_installed(false);
                    state.set_bundled(true);
                    state.set_status_line(lightroom_error(&error.to_string()).into());
                    state.set_bundle_line("".into());
                }
            }
        });
        exec.call(app, "greycard_status", json!({}), |app, result| {
            match result {
                Ok(value) => fill_greycard(app, Some(&value)),
                Err(error) => {
                    let state = app.global::<LightroomState>();
                    state.set_greycard_status(words("Could not check Greycard status").into());
                    state.set_greycard_detail(error.to_string().into());
                }
            }
        });
    });
}

/// Format Greycard availability onto the External tab's Greycard status card.
fn fill_greycard(app: &App, value: Option<&Value>) {
    let state = app.global::<LightroomState>();
    let Some(value) = value else {
        state.set_greycard_status(words("Checking…").into());
        state.set_greycard_detail("".into());
        return;
    };
    let cli_found = value
        .get("cli_found")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let cli_version = value
        .get("cli_version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let ui_found = value
        .get("ui_found")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let (status, detail) = if cli_found {
        let ver = cli_version
            .strip_prefix("greycard ")
            .unwrap_or(cli_version)
            .trim();
        let status = if ver.is_empty() {
            words("Greycard CLI installed")
        } else {
            t(
                "Greycard CLI installed ({version})",
                Some(&[("version", ver.to_string())]),
                None,
            )
        };
        let detail = if ui_found {
            words("greycard-ui available")
        } else {
            words("greycard-ui not found on PATH")
        };
        (status, detail)
    } else if ui_found {
        (
            words("greycard-ui available"),
            words("greycard CLI not found on PATH"),
        )
    } else {
        (words("Greycard not found on PATH"), String::new())
    };
    state.set_greycard_status(status.into());
    state.set_greycard_detail(detail.into());
}

/// Put a status (or none, while checking) on the card's row and note.
fn fill(app: &App, status: Option<&LightroomPluginStatus>) {
    let state = app.global::<LightroomState>();
    state.set_installed(status.is_some_and(|status| status.installed));
    state.set_bundled(status.map_or(true, |status| status.bundled));
    state.set_status_line(plugin_status_line(status).into());
    state.set_bundle_line(plugin_bundle_line(status).unwrap_or_default().into());
}

fn install_plugin(app: &App) {
    let busy = app.global::<LightroomState>().get_busy();
    if busy {
        return;
    }
    with_exec(|exec| {
        app.global::<LightroomState>().set_busy(true);
        exec.call(app, "install_lightroom_plugin", json!({}), |app, result| {
            app.global::<LightroomState>().set_busy(false);
            match result {
                Ok(value) => {
                    let action: LightroomPluginAction =
                        serde_json::from_value(value).unwrap_or_default();
                    let updated = action.updated.unwrap_or(false);
                    crate::toast(
                        app,
                        &words(if updated {
                            "Plug-in installed in Lightroom Classic."
                        } else {
                            "The plug-in is already up to date."
                        }),
                        false,
                    );
                    // React's `onChange(true)`: the setting is part of the draft,
                    // so the save bar counts it like any other edit.
                    app.global::<SettingsState>()
                        .invoke_toggled("lightroom_bridge".into(), true);
                    refresh(app);
                }
                Err(error) => crate::toast(app, &lightroom_error(&error.to_string()), true),
            }
        });
    });
}

fn remove_plugin(app: &App) {
    let busy = app.global::<LightroomState>().get_busy();
    if busy {
        return;
    }
    with_exec(|exec| {
        app.global::<LightroomState>().set_busy(true);
        exec.call(app, "remove_lightroom_plugin", json!({}), |app, result| {
            app.global::<LightroomState>().set_busy(false);
            match result {
                Ok(_) => {
                    crate::toast(
                        app,
                        &words("Plug-in removed from Lightroom Classic."),
                        false,
                    );
                    app.global::<SettingsState>()
                        .invoke_toggled("lightroom_bridge".into(), false);
                    refresh(app);
                }
                Err(error) => crate::toast(app, &lightroom_error(&error.to_string()), true),
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;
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
            Some(json!({
                "lightroom_bridge": false,
                "auto_apply": true,
                "pick_label": "Blue",
            })),
            Rc::new(RefCell::new(None)),
            Rc::new(RefCell::new(prefs)),
        );
        settle(&app);
        app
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
    fn the_lightroom_tab_shows_the_plugin_card_after_the_plain_rows() {
        let app = page("lightroom", "mount", 920.0);
        assert_eq!(app.global::<SettingsState>().get_active(), "lightroom");
        // The auto-apply card is still the page's generic row card.
        assert!(at_control(&app, "Apply stars and picks automatically").is_some());
        // The plug-in card: the row's action, and the checking line while the
        // bridge has not answered (the mock answers null, as mock.ts does).
        assert!(at_control(&app, "Install plug-in").is_some());
        assert_eq!(
            app.global::<LightroomState>().get_status_line(),
            "Checking…"
        );
        assert_eq!(app.global::<LightroomState>().get_bundle_line(), "");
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

    #[test]
    fn greycard_status_formats_cli_and_ui_availability() {
        let app = page("lightroom", "greycard", 920.0);
        let state = app.global::<LightroomState>();

        fill_greycard(
            &app,
            Some(&json!({
                "cli_found": true,
                "cli_version": "greycard 0.13.1",
                "ui_found": true,
            })),
        );
        assert_eq!(state.get_greycard_status(), "Greycard CLI installed (0.13.1)");
        assert_eq!(state.get_greycard_detail(), "greycard-ui available");

        fill_greycard(
            &app,
            Some(&json!({
                "cli_found": false,
                "cli_version": "",
                "ui_found": false,
            })),
        );
        assert_eq!(state.get_greycard_status(), "Greycard not found on PATH");
        assert_eq!(state.get_greycard_detail(), "");
    }
}
