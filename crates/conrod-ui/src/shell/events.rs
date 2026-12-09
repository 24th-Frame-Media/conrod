// SPDX-License-Identifier: GPL-3.0-or-later

//! One winit window-event filter, shared by the shell's listeners.
//!
//! `WinitWindowAccessor::on_winit_window_event` holds one callback per
//! window: a second caller replaces the first. The shell has several
//! (the chrome's resize, the capture's frame counter, the file drop), so they
//! register here and this module's one filter calls them in order.

use std::cell::RefCell;

use slint::ComponentHandle;
use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::{EventResult, WinitWindowAccessor};

use crate::App;

type Listener = Box<dyn FnMut(&slint::Window, &WindowEvent) -> EventResult>;

thread_local! {
    static LISTENERS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
    static INSTALLED: RefCell<bool> = const { RefCell::new(false) };
}

/// Add a listener to the window's winit events. The first call installs the
/// filter; a listener must not register another one while it runs.
pub fn listen(
    app: &App,
    listener: impl FnMut(&slint::Window, &WindowEvent) -> EventResult + 'static,
) {
    LISTENERS.with(|listeners| listeners.borrow_mut().push(Box::new(listener)));
    let first = INSTALLED.with(|installed| !installed.replace(true));
    if !first {
        return;
    }
    app.window().on_winit_window_event(|window, event| {
        let mut result = EventResult::Propagate;
        LISTENERS.with(|listeners| {
            for listener in listeners.borrow_mut().iter_mut() {
                if listener(window, event) == EventResult::PreventDefault {
                    result = EventResult::PreventDefault;
                }
            }
        });
        result
    });
}
