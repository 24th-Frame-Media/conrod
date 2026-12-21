// SPDX-License-Identifier: GPL-3.0-or-later
// Adapted from greycard crates/greycard-slint/ui/app.slint @0f3e037

//! The frameless window's chrome: the title strip's double-click maximize,
//! the maximize toggle and the window commands; the theme toggle; and the
//! helper that reports the window's maximized state back to the title bar.
//! The edge resize is Slint's own `resize-border-width` on the Window: the
//! winit backend handles it before Slint input dispatch, so it never leaves a
//! TouchArea holding the pointer grab on Wayland. The strip's drag itself is
//! Slint's `WindowMoveArea` (`ui/panel/titlebar.slint`), which asks the backend
//! to move the window; starting the move from a press-side callback here is
//! what L73 removed, because on Wayland the compositor's move grab takes the
//! pointer device away and the release never comes back, leaving the pressing
//! TouchArea's mouse grab stuck on for good.
//!
//! The callbacks come from `ui/panel/titlebar.slint` and are forwarded by the
//! window (`ui/app.slint`). A backend with no winit window (the headless test
//! backend) falls back to Slint's own `set_maximized`/`is_maximized`, so the
//! same wiring builds and runs under `cargo test`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use slint::{ComponentHandle, SharedString};

use crate::{App, Chrome, Shell, Theme};

/// Install the chrome's actions. Call once after the window is shown: the
/// winit window exists from then on, so the first maximize state is real and
/// the resize filter sees every later change.
pub fn install(app: &App) {
    sync_maximized(app);
    watch_strip_double_click(app);

    {
        let weak = app.as_weak();
        app.on_maximize_toggle(move || {
            let Some(app) = weak.upgrade() else { return };
            toggle_maximize(&app);
        });
    }
    {
        let weak = app.as_weak();
        app.on_minimise(move || {
            let Some(app) = weak.upgrade() else { return };
            app.window().set_minimized(true);
        });
    }
    {
        let weak = app.as_weak();
        app.on_close_window(move || {
            if let Some(app) = weak.upgrade() {
                request_close(&app);
            }
        });
    }
    {
        // The window manager's close (the frameless window still receives
        // it) takes exactly the title bar's path: hide to the tray when the
        // setting is on and a tray icon is up, quit otherwise.
        let weak = app.as_weak();
        app.window().on_close_requested(move || {
            use slint::CloseRequestResponse;
            match weak.upgrade() {
                Some(app) => {
                    request_close(&app);
                    CloseRequestResponse::HideWindow
                }
                None => CloseRequestResponse::HideWindow,
            }
        });
    }
    {
        // The toggle flips the dark theme last chosen in Settings (Charcoal by
        // default) with Light; a selection made in Settings later is picked up
        // on the next toggle, because the current name is read each time.
        let current = app.global::<Theme>().get_name();
        let last_dark = Rc::new(RefCell::new(if current == "light" {
            SharedString::from("charcoal")
        } else {
            current
        }));
        let weak = app.as_weak();
        app.on_theme_toggled(move || {
            let Some(app) = weak.upgrade() else { return };
            let theme = app.global::<Theme>();
            if theme.get_name() == "light" {
                let dark = last_dark.borrow().clone();
                theme.set_name(dark);
            } else {
                *last_dark.borrow_mut() = theme.get_name();
                theme.set_name("light".into());
            }
        });
    }
    // A maximize, restore, or Windows snap changes the window's size without
    // going through the button: read the state back after every resize so the
    // middle button's icon follows it.
    {
        let weak = app.as_weak();
        crate::window_events::on_window_event(app, move |_window, event| {
            use slint::winit_030::winit::event::WindowEvent;
            match event {
                WindowEvent::Resized(_) => {
                    if let Some(app) = weak.upgrade() {
                        sync_maximized(&app);
                    }
                }
                _ => {}
            }
        });
    }
}

/// Flip the maximized state and report it to the strip, whoever asked: the
/// middle window button or a double-click on the strip itself.
fn toggle_maximize(app: &App) {
    let next = !maximized(app);
    app.window().set_maximized(next);
    sync_maximized(app);
}

// ── The strip's double-click ───────────────────────────────────────────
//
// The strip's drag is a `WindowMoveArea`, which has no double-click of its
// own, so the double-click maximize it used to get from its TouchArea is
// watched for here, on the window's winit events: two left presses inside the
// strip, close together in time and place, away from the theme button and
// the window controls. Positions are winit's physical pixels; `scale` and
// `width` (the window's physical width) turn the strip's logical measures
// into them.

thread_local! {
    /// The app the watcher toggles, refreshed by every `install`.
    static STRIP_APP: RefCell<Option<slint::Weak<App>>> = const { RefCell::new(None) };
    /// Whether the winit-event subscription is in. `window_events` keeps one
    /// filter per window and appends handlers, so a second `install` must not
    /// add another copy (two copies would toggle twice, i.e. not at all).
    static STRIP_WATCHING: Cell<bool> = const { Cell::new(false) };
    /// The pointer's last physical position, from `CursorMoved` (a press
    /// carries no position of its own).
    static STRIP_CURSOR: Cell<(f64, f64)> = const { Cell::new((0.0, 0.0)) };
    /// The last press in the strip: physical position and when.
    static STRIP_LAST_PRESS: Cell<Option<(f64, f64, std::time::Instant)>> = const { Cell::new(None) };
}

/// Whether `pos` (physical px) starts the second half of a strip double-click
/// after `prev`, in a window `width` physical px wide at `scale`.
fn strip_double_press(
    prev: Option<(f64, f64, std::time::Instant)>,
    pos: (f64, f64),
    now: std::time::Instant,
    scale: f64,
    width: f64,
) -> bool {
    if !in_strip(pos, scale, width) {
        return false;
    }
    let Some((px, py, at)) = prev else { return false };
    if now.duration_since(at) > std::time::Duration::from_millis(450) {
        return false;
    }
    let dx = pos.0 - px;
    let dy = pos.1 - py;
    dx * dx + dy * dy <= (8.0 * scale).powi(2)
}

/// Whether `pos` is on the strip's free area: the top 40 logical px, clear of
/// the theme button (30 px wide, its right edge 188 px from the window's
/// right edge) and of the window controls (138 px at the right edge).
fn in_strip(pos: (f64, f64), scale: f64, width: f64) -> bool {
    let (x, y) = pos;
    if y >= 40.0 * scale || x >= width - 138.0 * scale {
        return false;
    }
    !(x >= width - 188.0 * scale && x < width - 158.0 * scale)
}

/// Subscribe the strip double-click watcher once for this thread.
fn watch_strip_double_click(app: &App) {
    STRIP_APP.with(|slot| *slot.borrow_mut() = Some(app.as_weak()));
    if STRIP_WATCHING.with(Cell::get) {
        return;
    }
    STRIP_WATCHING.with(|on| on.set(true));
    crate::window_events::on_window_event(app, |window, event| {
        use slint::winit_030::winit::event::{ElementState, MouseButton, WindowEvent};
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                STRIP_CURSOR.with(|cursor| cursor.set((position.x, position.y)));
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let pos = STRIP_CURSOR.with(Cell::get);
                let scale = window.scale_factor() as f64;
                let width = window.size().width as f64;
                let now = std::time::Instant::now();
                let prev = STRIP_LAST_PRESS.with(Cell::get);
                if strip_double_press(prev, pos, now, scale, width) {
                    STRIP_LAST_PRESS.with(|slot| slot.set(None));
                    let app = STRIP_APP
                        .with(|slot| slot.borrow().clone())
                        .and_then(|weak| weak.upgrade());
                    if let Some(app) = app {
                        toggle_maximize(&app);
                    }
                } else if in_strip(pos, scale, width) {
                    STRIP_LAST_PRESS.with(|slot| slot.set(Some((pos.0, pos.1, now))));
                } else {
                    STRIP_LAST_PRESS.with(|slot| slot.set(None));
                }
            }
            _ => {}
        }
    });
}

/// Whether the window is maximized: winit's own view of the window when there
/// is one, Slint's held state otherwise.
pub fn maximized(app: &App) -> bool {
    use slint::winit_030::WinitWindowAccessor;
    app.window()
        .with_winit_window(|window| window.is_maximized())
        .unwrap_or_else(|| app.window().is_maximized())
}

/// Report the window's maximized state back to the title bar.
pub fn sync_maximized(app: &App) {
    app.global::<Chrome>().set_maximized(maximized(app));
}

/// Close the window and end the run, the same end the title bar's Close button
/// and Alt+F4 take. The tray's Quit is the same end.
pub(crate) fn quit(app: &App) {
    let _ = app.hide();
    let _ = slint::quit_event_loop();
}

/// What a close request does: hide to the tray and keep running, or quit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseAction {
    HideToTray,
    Quit,
}

/// The close decision: the engine's `close_to_tray` setting, but only when a
/// tray icon is actually up to bring the window back (the setting's own
/// hint: "Only if your desktop shows a tray icon").
pub fn close_action(close_to_tray: bool, tray_live: bool) -> CloseAction {
    if close_to_tray && tray_live {
        CloseAction::HideToTray
    } else {
        CloseAction::Quit
    }
}

/// One close, whichever path asked (title-bar button or window manager):
/// hide to the tray and keep the event loop alive, or end the run. The
/// tray's Open/left-click and the single-instance focus show it again
/// (`tray::focus`).
pub(crate) fn request_close(app: &App) -> CloseAction {
    let shell = app.global::<Shell>();
    let action = close_action(shell.get_close_to_tray(), shell.get_tray_live());
    match action {
        CloseAction::HideToTray => {
            let _ = app.hide();
        }
        CloseAction::Quit => quit(app),
    }
    action
}

#[cfg(test)]
mod tests {
    use super::{close_action, request_close, CloseAction};
    use crate::Shell;
    use slint::ComponentHandle;

    #[test]
    fn close_hides_to_tray_only_when_the_setting_is_on_and_a_tray_is_live() {
        assert_eq!(close_action(true, true), CloseAction::HideToTray);
        assert_eq!(close_action(true, false), CloseAction::Quit, "no tray, no hiding");
        assert_eq!(close_action(false, true), CloseAction::Quit, "setting off quits");
        assert_eq!(close_action(false, false), CloseAction::Quit);
    }

    #[test]
    fn both_close_paths_take_the_same_decision() {
        let app = crate::testing::window();
        let shell = app.global::<Shell>();
        shell.set_close_to_tray(true);
        shell.set_tray_live(true);
        assert_eq!(request_close(&app), CloseAction::HideToTray, "title-bar/WM close hides");
        assert!(!app.window().is_visible(), "the window hid to the tray");
        // Showing again (tray click / second instance) brings it back.
        let _ = app.show();
        shell.set_close_to_tray(false);
        assert_eq!(request_close(&app), CloseAction::Quit, "with the setting off it quits");
    }

    /// A sheet's veil dims the content below the title strip, never the strip:
    /// with a sheet up the strip's Close takes the press (it hides to the tray
    /// or quits, as with no sheet), and a press on the dim area still closes
    /// the sheet.
    #[test]
    fn the_title_bar_close_is_live_under_a_sheet_and_not_under_its_veil() {
        use i_slint_backend_testing::{AccessibleRole, ElementHandle};
        use slint::platform::{PointerEventButton, WindowEvent};
        use slint::LogicalPosition;
        use std::cell::Cell;
        use std::rc::Rc;
        let app = crate::testing::window();
        app.window().set_size(slint::LogicalSize::new(1440.0, 920.0));
        let shell = app.global::<Shell>();
        shell.set_sheet_confirm(true);
        let closed = Rc::new(Cell::new(0));
        let seen = closed.clone();
        app.on_close_window(move || seen.set(seen.get() + 1));
        let click = |x: f32, y: f32| {
            let position = LogicalPosition::new(x, y);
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
        };
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
        let strip_close = ElementHandle::find_by_accessible_label(&app, "Close")
            .find(|element| {
                element.accessible_role() == Some(AccessibleRole::Button)
                    && element.absolute_position().y < 40.0
            })
            .expect("the title strip's Close is in the window");
        let (at, size) = (strip_close.absolute_position(), strip_close.size());
        click(at.x + size.width / 2.0, at.y + size.height / 2.0);
        assert_eq!(closed.get(), 1, "the press reached Close, not the veil");
        assert!(shell.get_sheet_confirm(), "closing the window is not a dismissal");
        // Just under the strip is the dim area: it dismisses the sheet.
        click(at.x + size.width / 2.0, 44.0);
        assert!(!shell.get_sheet_confirm(), "the veil starts under the strip");
        assert_eq!(closed.get(), 1);
    }

    /// The strip's moon/sun button: Charcoal ⇄ Light, and any other dark
    /// palette (Grey) is the one it returns to from Light.
    #[test]
    fn the_theme_toggle_switches_the_last_dark_palette_with_light() {
        use crate::Theme;
        let app = crate::testing::window();
        super::install(&app);
        let theme = app.global::<Theme>();
        assert_eq!(theme.get_name(), "charcoal");
        app.invoke_theme_toggled();
        assert_eq!(theme.get_name(), "light", "Charcoal toggles to Light");
        app.invoke_theme_toggled();
        assert_eq!(theme.get_name(), "charcoal", "and back again");
        theme.set_name("grey".into());
        app.invoke_theme_toggled();
        assert_eq!(theme.get_name(), "light");
        app.invoke_theme_toggled();
        assert_eq!(
            theme.get_name(),
            "grey",
            "the dark palette last chosen comes back, not Charcoal"
        );
    }

    #[test]
    fn the_title_bar_and_its_window_controls_are_found_by_accessible_label() {        let app = crate::testing::window();
        let bar =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "You are here")
                .count();
        assert_eq!(bar, 1, "the title bar carries its accessible label");
        let controls = i_slint_backend_testing::ElementHandle::find_by_accessible_label(
            &app,
            "Window controls",
        )
        .count();
        assert_eq!(controls, 1, "the window controls are one named group");
    }

    /// A lost release at the window edge (as a compositor resize grab can
    /// cause) must not leave a Slint TouchArea holding the pointer grab and
    /// swallowing the title bar's window controls.
    #[test]
    fn window_controls_stay_clickable_after_a_lost_edge_press() {
        use i_slint_backend_testing::ElementHandle;
        use slint::platform::{PointerEventButton, WindowEvent};
        use slint::LogicalPosition;
        use std::cell::Cell;
        use std::rc::Rc;

        let app = crate::testing::window();
        app.window().set_size(slint::LogicalSize::new(1440.0, 920.0));
        let counts = Rc::new([Cell::new(0), Cell::new(0), Cell::new(0)]);
        let maximise = counts.clone();
        app.on_maximize_toggle(move || maximise[0].set(maximise[0].get() + 1));
        let minimise = counts.clone();
        app.on_minimise(move || minimise[1].set(minimise[1].get() + 1));
        let close = counts.clone();
        app.on_close_window(move || close[2].set(close[2].get() + 1));

        let position = LogicalPosition::new(720.0, 1.0);
        app.window().dispatch_event(WindowEvent::PointerMoved { position });
        app.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });

        for (index, label) in ["Maximise", "Minimise", "Close"].into_iter().enumerate() {
            let item = ElementHandle::find_by_accessible_label(&app, label).next().unwrap();
            let at = item.absolute_position();
            let size = item.size();
            let position = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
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
            assert_eq!(counts[index].get(), 1, "{label} took the click after the lost edge press");
        }
    }

    #[test]
    fn maximise_takes_keyboard_focus_by_tab_but_not_by_mouse() {
        use i_slint_backend_testing::ElementHandle;
        use slint::platform::{Key, PointerEventButton, WindowEvent};
        use slint::{LogicalPosition, SharedString};
        use std::{cell::Cell, rc::Rc};

        let app = crate::testing::window();
        let asks = Rc::new(Cell::new(0));
        let calls = asks.clone();
        app.on_maximize_toggle(move || calls.set(calls.get() + 1));
        let press = |text: SharedString| {
            app.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            app.window().dispatch_event(WindowEvent::KeyReleased { text });
        };
        let click = |label: &str| {
            let item = ElementHandle::find_by_accessible_label(&app, label).next().unwrap();
            let at = item.absolute_position();
            let size = item.size();
            let position = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
            let button = PointerEventButton::Left;
            for event in [
                WindowEvent::PointerMoved { position },
                WindowEvent::PointerPressed { position, button },
                WindowEvent::PointerReleased { position, button },
                WindowEvent::PointerMoved { position: LogicalPosition::new(300.0, 20.0) },
            ] {
                app.window().dispatch_event(event);
            }
        };

        // The border follows keyboard focus. A click must not leave the
        // window command armed for the next Enter in the workbench.
        click("Maximise");
        press(Key::Return.into());
        assert_eq!(asks.get(), 1, "pointer left Maximise focused");

        // Anchor the Tab sequence at the theme toggle, then pass Minimise.
        click("Switch to the light theme");
        press(Key::Tab.into());
        press(Key::Tab.into());
        press(Key::Return.into());
        press(" ".into());
        assert_eq!(asks.get(), 3, "Tab focus must accept both Enter and Space");
        click("Maximise");
        press(" ".into());
        assert_eq!(asks.get(), 4, "a click ends an existing keyboard visit");
    }

    /// The strip's double-click: two quick, close presses on the free strip
    /// count; a slow pair, a far pair, a press below the strip, on the theme
    /// button or on the window controls do not.
    #[test]
    fn strip_double_press_needs_two_quick_close_presses_on_the_free_strip() {
        use super::strip_double_press;
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let (scale, width) = (1.0, 1440.0);
        let first = Some((720.0, 20.0, t0));
        assert!(
            !strip_double_press(None, (720.0, 20.0), t0, scale, width),
            "one press is not a double-click"
        );
        assert!(
            strip_double_press(first, (722.0, 21.0), t0 + Duration::from_millis(200), scale, width),
            "a second press close by, soon after, is"
        );
        assert!(
            !strip_double_press(first, (720.0, 20.0), t0 + Duration::from_millis(600), scale, width),
            "too slow"
        );
        assert!(
            !strip_double_press(first, (760.0, 20.0), t0 + Duration::from_millis(100), scale, width),
            "too far away"
        );
        assert!(
            !strip_double_press(Some((720.0, 60.0, t0)), (720.0, 60.0), t0, scale, width),
            "below the strip"
        );
        assert!(
            !strip_double_press(Some((1400.0, 20.0, t0)), (1400.0, 20.0), t0, scale, width),
            "on the window controls"
        );
        assert!(
            !strip_double_press(Some((1267.0, 20.0, t0)), (1267.0, 20.0), t0, scale, width),
            "on the theme button"
        );
        assert!(
            strip_double_press(
                Some((1440.0, 40.0, t0)),
                (1441.0, 40.0),
                t0 + Duration::from_millis(50),
                2.0,
                2880.0,
            ),
            "the same measures scale with the display (720, 20 logical at 2x)"
        );
    }
}
