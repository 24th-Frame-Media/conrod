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
