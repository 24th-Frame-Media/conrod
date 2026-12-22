//! The window's winit event filters, chained.
//!
//! `slint::Window::on_winit_window_event` keeps ONE filter per window: a
//! second registration replaces the first (`i-slint-backend-winit`'s
//! `window_event_filter.set`). The capture counts the frames the window draws,
//! the chrome follows the maximize state, and the colour watch re-reads the
//! monitor's profile - registered one by one, only the last would ever run,
//! and `--snapshot` would wait forever for a frame count that never moves.
//!
//! So this module registers the one filter Slint keeps and hands each event
//! to every subscriber, in the order they asked.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use slint::ComponentHandle;

use crate::App;

type Handler = Rc<RefCell<dyn FnMut(&slint::Window, &slint::winit_030::winit::event::WindowEvent)>>;
type Filter =
    Rc<RefCell<dyn FnMut(&slint::Window, &slint::winit_030::winit::event::WindowEvent) -> bool>>;

thread_local! {
    static HANDLERS: RefCell<Vec<Handler>> = const { RefCell::new(Vec::new()) };
    static FILTERS: RefCell<Vec<Filter>> = const { RefCell::new(Vec::new()) };
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
}

/// Call `handler` for every winit event on the window.
///
/// The first call installs the single filter Slint keeps; every call after it
/// joins the list. Handlers run on the window's thread, in registration order.
pub fn on_window_event(
    app: &App,
    handler: impl FnMut(&slint::Window, &slint::winit_030::winit::event::WindowEvent) + 'static,
) {
    HANDLERS.with(|handlers| handlers.borrow_mut().push(Rc::new(RefCell::new(handler))));
    install(app);
}

/// Like [`on_window_event`], but `filter` may take the event for itself:
/// returning `true` keeps it from Slint (and from later filters). Every
/// plain handler has already seen it by then.
pub fn filter_window_event(
    app: &App,
    filter: impl FnMut(&slint::Window, &slint::winit_030::winit::event::WindowEvent) -> bool + 'static,
) {
    FILTERS.with(|filters| filters.borrow_mut().push(Rc::new(RefCell::new(filter))));
    install(app);
}

fn install(app: &App) {
    if INSTALLED.with(Cell::get) {
        return;
    }
    INSTALLED.with(|installed| installed.set(true));
    use slint::winit_030::WinitWindowAccessor;
    app.window().on_winit_window_event(|window, event| {
        if dispatch(window, event) {
            slint::winit_030::EventResult::PreventDefault
        } else {
            slint::winit_030::EventResult::Propagate
        }
    });
}

/// Hand one event to every subscriber, oldest first, then to the filters
/// until one takes it. Whether one did.
fn dispatch(window: &slint::Window, event: &slint::winit_030::winit::event::WindowEvent) -> bool {
    let handlers = HANDLERS.with(|h| h.borrow().clone());
    for handler in handlers {
        if let Ok(mut f) = handler.try_borrow_mut() {
            f(window, event);
        }
    }
    let filters = FILTERS.with(|f| f.borrow().clone());
    for filter in filters {
        if let Ok(mut f) = filter.try_borrow_mut() {
            if f(window, event) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;

    #[test]
    fn every_handler_sees_the_event_not_only_the_last() {
        // The bug this guards: Slint keeps one filter, so the second
        // registration used to replace the first (the capture's frame count).
        let app = window();
        let seen = Rc::new(RefCell::new(Vec::new()));
        for name in ["capture", "chrome"] {
            let seen = seen.clone();
            on_window_event(&app, move |_window, _event| seen.borrow_mut().push(name));
        }
        let event = slint::winit_030::winit::event::WindowEvent::RedrawRequested;
        assert!(!dispatch(&app.window(), &event), "no filter took it");
        assert_eq!(*seen.borrow(), vec!["capture", "chrome"]);
    }
}
