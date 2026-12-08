// SPDX-License-Identifier: GPL-3.0-or-later
// Adapted from greycard crates/greycard-slint/ui/app.slint @0f3e037

//! The frameless window's chrome: the title strip's drag, the edge resize and
//! the maximize toggle, through winit's own window where Slint's backend
//! exposes it; the theme toggle; and the helper that reports the window's
//! maximized state back to the title bar.
//!
//! The callbacks come from `ui/panel/titlebar.slint` and are forwarded by the
//! window (`ui/app.slint`). A backend with no winit window (the headless test
//! backend) falls back to Slint's own `set_maximized`/`is_maximized`, so the
//! same wiring builds and runs under `cargo test`.

use std::cell::RefCell;
use std::rc::Rc;

use slint::{ComponentHandle, SharedString};

use crate::{App, Chrome, Theme};

/// Install the chrome's actions. Call once after the window is shown: the
/// winit window exists from then on, so the first maximize state is real and
/// the resize filter sees every later change.
pub fn install(app: &App) {
    sync_maximized(app);

    {
        let weak = app.as_weak();
        app.on_window_drag(move || {
            let Some(app) = weak.upgrade() else { return };
            use slint::winit_030::WinitWindowAccessor;
            let _ = app.window().with_winit_window(|window| {
                let _ = window.drag_window();
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_maximize_toggle(move || {
            let Some(app) = weak.upgrade() else { return };
            let next = !maximized(&app);
            app.window().set_maximized(next);
            sync_maximized(&app);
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
                quit(&app);
            }
        });
    }
    {
        let weak = app.as_weak();
        app.on_resize_window(move |direction| {
            let Some(app) = weak.upgrade() else { return };
            resize(&app, direction);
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
        use slint::winit_030::WinitWindowAccessor;
        let weak = app.as_weak();
        app.window().on_winit_window_event(move |_window, event| {
            use slint::winit_030::winit::event::WindowEvent;
            if matches!(event, WindowEvent::Resized(_)) {
                if let Some(app) = weak.upgrade() {
                    sync_maximized(&app);
                }
            }
            slint::winit_030::EventResult::Propagate
        });
    }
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

/// One edge or corner: 0..7 clockwise from the north-west, the numbering
/// `WindowEdges` raises.
fn resize(app: &App, direction: i32) {
    use slint::winit_030::winit::window::ResizeDirection;
    use slint::winit_030::WinitWindowAccessor;
    let edge = match direction {
        0 => ResizeDirection::North,
        1 => ResizeDirection::NorthEast,
        2 => ResizeDirection::East,
        3 => ResizeDirection::SouthEast,
        4 => ResizeDirection::South,
        5 => ResizeDirection::SouthWest,
        6 => ResizeDirection::West,
        _ => ResizeDirection::NorthWest,
    };
    let _ = app.window().with_winit_window(|window| {
        let _ = window.drag_resize_window(edge);
    });
}

/// Close the window and end the run, the same end the title bar's Close button
/// and Alt+F4 take.
fn quit(app: &App) {
    let _ = app.hide();
    let _ = slint::quit_event_loop();
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_title_bar_and_its_window_controls_are_found_by_accessible_label() {
        let app = crate::testing::window();
        let bar = i_slint_backend_testing::ElementHandle::find_by_accessible_label(
            &app,
            "You are here",
        )
        .count();
        assert_eq!(bar, 1, "the title bar carries its accessible label");
        let controls = i_slint_backend_testing::ElementHandle::find_by_accessible_label(
            &app,
            "Window controls",
        )
        .count();
        assert_eq!(controls, 1, "the window controls are one named group");
    }
}
