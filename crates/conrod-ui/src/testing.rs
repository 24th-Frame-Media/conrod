// SPDX-License-Identifier: GPL-3.0-or-later
// Adapted from greycard crates/greycard-ui/src/testing.rs @0f3e037

//! The headless backend the window tests run on, and their helpers.
//!
//! Slint can only install a platform on a thread that has none yet, and a
//! test binary runs its tests on several threads: each installs the backend
//! for itself, once. The software renderer is not needed to find a control,
//! only to draw one.

use std::cell::Cell;

use slint::ComponentHandle;

use crate::App;

thread_local! {
    static BACKEND: Cell<bool> = const { Cell::new(false) };
}

/// Install the testing backend on this test's thread, once for it.
pub fn backend() {
    BACKEND.with(|set| {
        if !set.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
    });
}

/// A window on the testing backend: built, shown, and ready to be asked for
/// its elements.
pub fn window() -> App {
    backend();
    let app = App::new().expect("the window builds");
    app.show().expect("the window shows");
    app
}

#[test]
fn the_window_builds_and_the_splash_is_found_by_its_accessible_label() {
    let app = window();
    let found =
        i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Starting Conrod")
            .count();
    assert_eq!(found, 1, "the splash carries its accessible label");
}

/// The frameless window has no OS close button, so the splash must not cover
/// the title strip: start-up would otherwise show the window controls but put
/// them out of sight, and the "Starting" crumb would be painted under the
/// splash. The overlay starts at the strip's bottom edge.
#[test]
fn the_splash_starts_under_the_title_strip() {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    let app = window();
    app.window().set_size(slint::LogicalSize::new(1440.0, 920.0));
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(0.0, 0.0),
        });
    let splash = ElementHandle::find_by_accessible_label(&app, "Starting Conrod")
        .find(|element| element.accessible_role() == Some(AccessibleRole::Text))
        .expect("the splash is up");
    let at = splash.absolute_position();
    let size = splash.size();
    assert!((at.y - 40.0).abs() < 0.5, "the splash starts below the strip: y {}", at.y);
    assert!(
        (size.height - 880.0).abs() < 0.5,
        "the splash covers the stage, not the strip: h {}",
        size.height
    );
    let minimise = ElementHandle::find_by_accessible_label(&app, "Minimise")
        .next()
        .expect("the window controls are drawn");
    assert!(
        minimise.absolute_position().y < 40.0,
        "the strip stays above the splash: Minimise y {}",
        minimise.absolute_position().y
    );
}
