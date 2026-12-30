// SPDX-License-Identifier: AGPL-3.0-or-later
// Adapted from greycard crates/greycard-slint/ui/app.slint @0f3e037

//! The frameless window's chrome: the edge resize, the title strip's move and
//! double-click maximize, the maximize toggle and the window commands; the
//! theme toggle; and the helper that reports the window's maximized state back
//! to the title bar.
//!
//! The edges and the free strip are taken from the raw winit events before
//! Slint sees them (see "The window's edges and the strip's free area"
//! below). Slint's own `resize-border-width` stays off: the backend keeps it
//! live over the window buttons while maximized and holds a stale edge until
//! the pointer moves. Slint's `WindowMoveArea` is gone too: it only started
//! the move once a drag crossed its threshold over the strip. Neither path
//! lets a Slint item hold a press, so the release a Wayland move or resize
//! grab swallows cannot leave a grab stuck (L73).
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
    watch_strip(app);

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
                WindowEvent::Resized(_) | WindowEvent::Focused(true) => {
                    if let Some(app) = weak.upgrade() {
                        sync_maximized(&app);
                    }
                }
                _ => {}
            }
        });
    }
}

/// The pref that names the window buttons' style.
pub const CONTROLS_KEY: &str = "conrod-window-buttons";

/// A stored or picked choice, `auto` for anything unknown.
fn controls_choice(value: Option<&str>) -> &'static str {
    match value {
        Some("windows") => "windows",
        Some("kde") => "kde",
        Some("mac") => "mac",
        _ => "auto",
    }
}

/// The style a choice draws on `os` (`std::env::consts::OS`): automatic is
/// the platform's own, and KDE's on Linux and the BSDs.
fn controls_style(choice: &str, os: &str) -> &'static str {
    match controls_choice(Some(choice)) {
        "auto" => match os {
            "windows" => "windows",
            "macos" => "mac",
            _ => "kde",
        },
        style => style,
    }
}

/// Draw the window buttons `choice` asks for, and say so in Settings.
pub fn set_controls(app: &App, choice: Option<&str>) {
    let choice = controls_choice(choice);
    let chrome = app.global::<Chrome>();
    chrome.set_controls_choice(choice.into());
    chrome.set_controls(controls_style(choice, std::env::consts::OS).into());
}

/// Flip the maximized state and report it to the strip, whoever asked: the
/// middle window button or a double-click on the strip itself.
///
/// The request is asynchronous on Wayland and X11, so the winit window still
/// reports the old state right after it: the strip takes the asked-for state
/// at once (a quick second click then really toggles back), and the next
/// resize reads the real one back.
fn toggle_maximize(app: &App) {
    let next = !app.global::<Chrome>().get_maximized();
    app.window().set_maximized(next);
    app.global::<Chrome>().set_maximized(next);
}

// ── The window's edges and the strip's free area ───────────────────────
//
// Both are handled here, on the raw winit events, before Slint sees them. A
// left press on an edge starts the compositor's resize, a press on the free
// strip starts its move (a second quick one toggles maximize), and Slint
// never gets the press: no Slint item holds a grab the compositor's move or
// resize grab could orphan by swallowing the release (L73), and no Slint
// threshold has to be crossed while the pointer is still over the strip.
//
// Everything is in logical px. The strip's free area comes from the title
// bar itself (`App.strip-*`), so it follows the crumbs and the controls.

/// The edge band: the sides and the bottom, and the top outside the window
/// controls (whose top edge stays theirs, so a flick to the corner reaches
/// Close). Corners reach further along each edge.
const EDGE: f64 = 6.0;
const TOP_EDGE: f64 = 4.0;
const CORNER: f64 = 14.0;
/// The strip's height, as `ui/panel/titlebar.slint` and `Theme.titlebar-height`.
const STRIP: f64 = 40.0;
/// A double-click: the second press this soon and this close to the first.
const DOUBLE_MS: u128 = 500;
const DOUBLE_SLOP: f64 = 6.0;

/// The window measures a press is judged against, in logical px.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    width: f64,
    height: f64,
    /// Maximized or fullscreen: no edge resizes then.
    filled: bool,
    crumbs_x: f64,
    crumbs_end: f64,
    controls_x: f64,
    /// Where leading window buttons (macOS's) end; 0 when they trail.
    lead_end: f64,
}

/// What a left press does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Press {
    Resize(slint::winit_030::winit::window::ResizeDirection),
    Move,
    /// Not chrome: Slint gets it.
    Pass,
}

/// The edge under `pos`, if any.
fn edge_at(pos: (f64, f64), f: &Frame) -> Option<slint::winit_030::winit::window::ResizeDirection> {
    use slint::winit_030::winit::window::ResizeDirection as D;
    if f.filled {
        return None;
    }
    let (x, y) = pos;
    let west = x < EDGE;
    let east = x >= f.width - EDGE;
    let north = y < TOP_EDGE && x >= f.lead_end && x < f.controls_x;
    let south = y >= f.height - EDGE;
    let (near_w, near_e) = (x < CORNER, x >= f.width - CORNER);
    let (near_n, near_s) = (y < CORNER, y >= f.height - CORNER);
    Some(match () {
        _ if (west && near_n) || (north && near_w) => D::NorthWest,
        _ if east && near_n => D::NorthEast,
        _ if (west && near_s) || (south && near_w) => D::SouthWest,
        _ if (east && near_s) || (south && near_e) => D::SouthEast,
        _ if west => D::West,
        _ if east => D::East,
        _ if north => D::North,
        _ if south => D::South,
        _ => return None,
    })
}

/// Whether `pos` is on the strip's free area: not a crumb, not a control.
fn on_free_strip(pos: (f64, f64), f: &Frame) -> bool {
    let (x, y) = pos;
    (0.0..STRIP).contains(&y)
        && x >= f.lead_end
        && (x < f.crumbs_x || (x >= f.crumbs_end && x < f.controls_x))
}

fn press_at(pos: (f64, f64), f: &Frame) -> Press {
    if let Some(edge) = edge_at(pos, f) {
        Press::Resize(edge)
    } else if on_free_strip(pos, f) {
        Press::Move
    } else {
        Press::Pass
    }
}

/// Whether a free-strip press at `pos` now completes a double-click after
/// the press `prev`.
fn double_press(
    prev: Option<(f64, f64, std::time::Instant)>,
    pos: (f64, f64),
    now: std::time::Instant,
) -> bool {
    let Some((px, py, at)) = prev else {
        return false;
    };
    now.duration_since(at).as_millis() <= DOUBLE_MS
        && (pos.0 - px).powi(2) + (pos.1 - py).powi(2) <= DOUBLE_SLOP.powi(2)
}

fn cursor_for(
    edge: Option<slint::winit_030::winit::window::ResizeDirection>,
) -> slint::winit_030::winit::window::CursorIcon {
    use slint::winit_030::winit::window::{CursorIcon as C, ResizeDirection as D};
    match edge {
        Some(D::North) => C::NResize,
        Some(D::South) => C::SResize,
        Some(D::East) => C::EResize,
        Some(D::West) => C::WResize,
        Some(D::NorthEast) => C::NeResize,
        Some(D::NorthWest) => C::NwResize,
        Some(D::SouthEast) => C::SeResize,
        Some(D::SouthWest) => C::SwResize,
        None => C::Default,
    }
}

thread_local! {
    /// The app whose strip this is, refreshed by every `install`.
    static STRIP_APP: RefCell<Option<slint::Weak<App>>> = const { RefCell::new(None) };
    /// Whether the filter is in: a second `install` must not add another copy.
    static STRIP_WATCHING: Cell<bool> = const { Cell::new(false) };
    /// The pointer's last logical position (a press carries none of its own).
    static STRIP_CURSOR: Cell<(f64, f64)> = const { Cell::new((-1.0, -1.0)) };
    /// The edge the cursor icon shows, to set it only when it changes.
    static STRIP_EDGE: Cell<Option<slint::winit_030::winit::window::ResizeDirection>> = const { Cell::new(None) };
    /// The last free-strip press: position and when.
    static STRIP_LAST_PRESS: Cell<Option<(f64, f64, std::time::Instant)>> = const { Cell::new(None) };
}

/// The frame now, read fresh on every use so it is never stale after a
/// maximize, a snap or a move.
fn frame(app: &App, window: &slint::winit_030::winit::window::Window) -> Frame {
    let scale = window.scale_factor();
    let size = window.inner_size().to_logical::<f64>(scale);
    Frame {
        width: size.width,
        height: size.height,
        filled: window.is_maximized() || window.fullscreen().is_some(),
        crumbs_x: app.get_strip_crumbs_x() as f64,
        crumbs_end: app.get_strip_crumbs_end() as f64,
        controls_x: app.get_strip_controls_x() as f64,
        lead_end: app.get_strip_lead_end() as f64,
    }
}

/// Take the edge and free-strip presses, once for this thread.
fn watch_strip(app: &App) {
    STRIP_APP.with(|slot| *slot.borrow_mut() = Some(app.as_weak()));
    if STRIP_WATCHING.with(Cell::get) {
        return;
    }
    STRIP_WATCHING.with(|on| on.set(true));
    crate::window_events::filter_window_event(app, |window, event| {
        use slint::winit_030::winit::event::{ElementState, MouseButton, WindowEvent};
        use slint::winit_030::WinitWindowAccessor;
        let Some(app) = STRIP_APP
            .with(|slot| slot.borrow().clone())
            .and_then(|w| w.upgrade())
        else {
            return false;
        };
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let pos = position.to_logical::<f64>(window.scale_factor() as f64);
                let pos = (pos.x, pos.y);
                STRIP_CURSOR.with(|cursor| cursor.set(pos));
                window.with_winit_window(|w| {
                    let edge = edge_at(pos, &frame(&app, w));
                    if STRIP_EDGE.with(Cell::get) != edge {
                        STRIP_EDGE.with(|slot| slot.set(edge));
                        w.set_cursor(cursor_for(edge));
                    }
                });
                false
            }
            WindowEvent::CursorLeft { .. } => {
                STRIP_CURSOR.with(|cursor| cursor.set((-1.0, -1.0)));
                STRIP_EDGE.with(|slot| slot.set(None));
                false
            }
            WindowEvent::Focused(false) => {
                STRIP_LAST_PRESS.with(|slot| slot.set(None));
                false
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let pos = STRIP_CURSOR.with(Cell::get);
                let press = window
                    .with_winit_window(|w| press_at(pos, &frame(&app, w)))
                    .unwrap_or(Press::Pass);
                match press {
                    Press::Pass => {
                        STRIP_LAST_PRESS.with(|slot| slot.set(None));
                        false
                    }
                    Press::Resize(edge) => {
                        STRIP_LAST_PRESS.with(|slot| slot.set(None));
                        window.with_winit_window(|w| {
                            let _ = w.drag_resize_window(edge);
                        });
                        true
                    }
                    Press::Move => {
                        let now = std::time::Instant::now();
                        if double_press(STRIP_LAST_PRESS.with(Cell::get), pos, now) {
                            STRIP_LAST_PRESS.with(|slot| slot.set(None));
                            toggle_maximize(&app);
                        } else {
                            STRIP_LAST_PRESS.with(|slot| slot.set(Some((pos.0, pos.1, now))));
                            window.with_winit_window(|w| {
                                let _ = w.drag_window();
                            });
                        }
                        true
                    }
                }
            }
            _ => false,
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
        assert_eq!(
            close_action(true, false),
            CloseAction::Quit,
            "no tray, no hiding"
        );
        assert_eq!(
            close_action(false, true),
            CloseAction::Quit,
            "setting off quits"
        );
        assert_eq!(close_action(false, false), CloseAction::Quit);
    }

    #[test]
    fn both_close_paths_take_the_same_decision() {
        let app = crate::testing::window();
        let shell = app.global::<Shell>();
        shell.set_close_to_tray(true);
        shell.set_tray_live(true);
        assert_eq!(
            request_close(&app),
            CloseAction::HideToTray,
            "title-bar/WM close hides"
        );
        assert!(!app.window().is_visible(), "the window hid to the tray");
        // Showing again (tray click / second instance) brings it back.
        let _ = app.show();
        shell.set_close_to_tray(false);
        assert_eq!(
            request_close(&app),
            CloseAction::Quit,
            "with the setting off it quits"
        );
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
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 920.0));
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
        assert!(
            shell.get_sheet_confirm(),
            "closing the window is not a dismissal"
        );
        // Just under the strip is the dim area: it dismisses the sheet.
        click(at.x + size.width / 2.0, 44.0);
        assert!(
            !shell.get_sheet_confirm(),
            "the veil starts under the strip"
        );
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
    fn the_title_bar_and_its_window_controls_are_found_by_accessible_label() {
        let app = crate::testing::window();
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
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 920.0));
        let counts = Rc::new([Cell::new(0), Cell::new(0), Cell::new(0)]);
        let maximise = counts.clone();
        app.on_maximize_toggle(move || maximise[0].set(maximise[0].get() + 1));
        let minimise = counts.clone();
        app.on_minimise(move || minimise[1].set(minimise[1].get() + 1));
        let close = counts.clone();
        app.on_close_window(move || close[2].set(close[2].get() + 1));

        let position = LogicalPosition::new(720.0, 1.0);
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        app.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });

        for (index, label) in ["Maximise", "Minimise", "Close"].into_iter().enumerate() {
            let item = ElementHandle::find_by_accessible_label(&app, label)
                .next()
                .unwrap();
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
            assert_eq!(
                counts[index].get(),
                1,
                "{label} took the click after the lost edge press"
            );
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
            app.window()
                .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            app.window()
                .dispatch_event(WindowEvent::KeyReleased { text });
        };
        let click = |label: &str| {
            let item = ElementHandle::find_by_accessible_label(&app, label)
                .next()
                .unwrap();
            let at = item.absolute_position();
            let size = item.size();
            let position = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
            let button = PointerEventButton::Left;
            for event in [
                WindowEvent::PointerMoved { position },
                WindowEvent::PointerPressed { position, button },
                WindowEvent::PointerReleased { position, button },
                WindowEvent::PointerMoved {
                    position: LogicalPosition::new(300.0, 20.0),
                },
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

    fn frame(filled: bool) -> super::Frame {
        super::Frame {
            width: 1440.0,
            height: 920.0,
            filled,
            crumbs_x: 126.0,
            crumbs_end: 300.0,
            controls_x: 1252.0,
            lead_end: 0.0,
        }
    }

    /// The edges resize, except over the window controls' top edge and never
    /// while maximized: a flick to the top-right corner reaches Close.
    #[test]
    fn edges_resize_but_never_over_the_controls_or_when_maximized() {
        use super::{edge_at, press_at, Press};
        use slint::winit_030::winit::window::ResizeDirection as D;
        let f = frame(false);
        assert_eq!(edge_at((2.0, 400.0), &f), Some(D::West));
        assert_eq!(edge_at((1438.0, 400.0), &f), Some(D::East));
        assert_eq!(edge_at((700.0, 918.0), &f), Some(D::South));
        assert_eq!(edge_at((700.0, 1.0), &f), Some(D::North));
        assert_eq!(edge_at((1.0, 1.0), &f), Some(D::NorthWest));
        assert_eq!(
            edge_at((10.0, 1.0), &f),
            Some(D::NorthWest),
            "the corner reaches along the top"
        );
        assert_eq!(edge_at((1439.0, 919.0), &f), Some(D::SouthEast));
        assert_eq!(
            edge_at((1439.0, 5.0), &f),
            Some(D::NorthEast),
            "the right edge's top corner"
        );
        assert_eq!(
            edge_at((1400.0, 1.0), &f),
            None,
            "Close's top edge is Close's"
        );
        assert_eq!(edge_at((1265.0, 1.0), &f), None, "the theme button's too");
        assert_eq!(edge_at((700.0, 400.0), &f), None);
        let max = frame(true);
        for pos in [
            (1.0, 1.0),
            (700.0, 1.0),
            (1439.0, 400.0),
            (700.0, 919.0),
            (1400.0, 1.0),
        ] {
            assert_eq!(
                edge_at(pos, &max),
                None,
                "no edge at {pos:?} when maximized"
            );
        }
        assert_eq!(press_at((1400.0, 1.0), &max), Press::Pass, "Close takes it");
        assert_eq!(
            press_at((700.0, 1.0), &max),
            Press::Move,
            "a maximized strip drags from its very top"
        );
    }

    /// The free strip moves the window; crumbs, controls and the page do not.
    #[test]
    fn only_the_free_strip_moves_the_window() {
        use super::{press_at, Press};
        let f = frame(false);
        assert_eq!(press_at((60.0, 20.0), &f), Press::Move, "the brand");
        assert_eq!(
            press_at((700.0, 20.0), &f),
            Press::Move,
            "between the crumbs and the controls"
        );
        assert_eq!(press_at((200.0, 20.0), &f), Press::Pass, "a crumb");
        assert_eq!(
            press_at((1265.0, 20.0), &f),
            Press::Pass,
            "the theme button"
        );
        assert_eq!(press_at((1400.0, 20.0), &f), Press::Pass, "Close");
        assert_eq!(press_at((700.0, 41.0), &f), Press::Pass, "below the strip");
    }

    /// macOS's buttons lead the strip: a press on them is theirs, and the
    /// top edge over them too.
    #[test]
    fn leading_buttons_keep_their_presses() {
        use super::{press_at, Press};
        let f = super::Frame {
            lead_end: 68.0,
            crumbs_x: 190.0,
            controls_x: 1300.0,
            ..frame(false)
        };
        assert_eq!(press_at((20.0, 20.0), &f), Press::Pass, "Close");
        assert_eq!(
            press_at((40.0, 1.0), &f),
            Press::Pass,
            "Minimise's top edge"
        );
        assert_eq!(press_at((100.0, 20.0), &f), Press::Move, "the brand");
    }

    #[test]
    fn automatic_window_buttons_follow_the_platform() {
        use super::controls_style;
        assert_eq!(controls_style("auto", "windows"), "windows");
        assert_eq!(controls_style("auto", "macos"), "mac");
        assert_eq!(controls_style("auto", "linux"), "kde");
        assert_eq!(controls_style("nonsense", "linux"), "kde");
        assert_eq!(controls_style("windows", "linux"), "windows");
    }

    /// Every style draws the three buttons where a press reaches them, the
    /// macOS ones at the left with Close first.
    #[test]
    fn every_button_style_answers_its_presses() {
        use i_slint_backend_testing::ElementHandle;
        use slint::platform::{PointerEventButton, WindowEvent};
        use slint::LogicalPosition;
        use std::{cell::Cell, rc::Rc};

        let app = crate::testing::window();
        let closed = Rc::new(Cell::new(0));
        let count = closed.clone();
        app.on_close_window(move || count.set(count.get() + 1));
        for (round, style) in ["windows", "kde", "mac"].into_iter().enumerate() {
            super::set_controls(&app, Some(style));
            let centre = |label: &str| {
                let item = ElementHandle::find_by_accessible_label(&app, label)
                    .next()
                    .unwrap();
                let (at, size) = (item.absolute_position(), item.size());
                LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0)
            };
            let (close, minimise, maximise) =
                (centre("Close"), centre("Minimise"), centre("Maximise"));
            if style == "mac" {
                assert!(close.x < minimise.x && minimise.x < maximise.x && maximise.x < 80.0);
            } else {
                assert!(minimise.x < maximise.x && maximise.x < close.x && minimise.x > 700.0);
            }
            let button = PointerEventButton::Left;
            for event in [
                WindowEvent::PointerMoved { position: close },
                WindowEvent::PointerPressed {
                    position: close,
                    button,
                },
                WindowEvent::PointerReleased {
                    position: close,
                    button,
                },
            ] {
                app.window().dispatch_event(event);
            }
            assert_eq!(closed.get(), round + 1, "{style}: Close took the press");
        }
    }

    /// Two quick, close presses are a double-click; slow or far ones are not.
    #[test]
    fn a_double_click_needs_two_quick_close_presses() {
        use super::double_press;
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let first = Some((720.0, 20.0, t0));
        assert!(!double_press(None, (720.0, 20.0), t0));
        assert!(double_press(
            first,
            (723.0, 21.0),
            t0 + Duration::from_millis(300)
        ));
        assert!(
            !double_press(first, (720.0, 20.0), t0 + Duration::from_millis(600)),
            "too slow"
        );
        assert!(
            !double_press(first, (740.0, 20.0), t0 + Duration::from_millis(100)),
            "too far"
        );
    }
}
