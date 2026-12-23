//! The engine's last word on the running scan.
//!
//! The pump puts every new snapshot here; the Scan page, the sidebar, the
//! activity panel and the router read it. No part of the window is bound to it,
//! so it is plain Rust and not one of the Slint globals.

use std::cell::RefCell;
use std::rc::Rc;

use conrod_view::types::ScanProgress;

thread_local! {
    static LIVE: RefCell<Rc<ScanProgress>> = RefCell::default();
}

/// The last snapshot. Its `state` is "" until a scan was reported, and one
/// that ended stays until the next scan replaces it.
pub fn get() -> Rc<ScanProgress> {
    LIVE.with(|live| live.borrow().clone())
}

pub fn set(progress: ScanProgress) {
    LIVE.with(|live| *live.borrow_mut() = Rc::new(progress));
}
