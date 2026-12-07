// SPDX-License-Identifier: GPL-3.0-or-later
// Adapted from greycard crates/greycard-ui/src/testing.rs @0f3e037

//! The headless backend the window tests run on, and their helpers.
//!
//! Slint can only install a platform once per process, so the tests share one
//! [`Once`]; the software renderer is not needed to find a control, only to
//! draw one.

use std::sync::Once;

use slint::ComponentHandle;

use crate::App;

static BACKEND: Once = Once::new();

/// Install the testing backend, once for the whole test binary.
pub fn backend() {
    BACKEND.call_once(i_slint_backend_testing::init_no_event_loop);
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
