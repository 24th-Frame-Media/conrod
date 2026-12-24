//! The engine's last word on the running scan, and on every album that is read
//! by itself.
//!
//! The pump puts every new snapshot here; the Scan page, the sidebar, the
//! activity panel and the router read it. No part of the window is bound to it,
//! so it is plain Rust and not one of the Slint globals.

use std::cell::RefCell;
use std::rc::Rc;

use conrod_view::types::ScanProgress;

thread_local! {
    static LIVE: RefCell<Rc<ScanProgress>> = RefCell::default();
    static READINGS: RefCell<Vec<Rc<ScanProgress>>> = RefCell::default();
}

/// The last snapshot. Its `state` is "" until a scan was reported, and one
/// that ended stays until the next scan replaces it.
pub fn get() -> Rc<ScanProgress> {
    LIVE.with(|live| live.borrow().clone())
}

pub fn set(progress: ScanProgress) {
    LIVE.with(|live| *live.borrow_mut() = Rc::new(progress));
}

/// This album starts over: what its last run ended with says nothing about it
/// any more. A run that goes on is left alone.
pub fn forget(job: i64) {
    let last = get();
    if last.job_id == job && !going(&last) {
        set(ScanProgress::default());
    }
}

/// The albums that are read outside a scan, or were a moment ago: one that
/// ended stays until there is another, so whoever asks looks whether the
/// album's operation still runs.
pub fn readings() -> Vec<Rc<ScanProgress>> {
    READINGS.with(|readings| readings.borrow().clone())
}

pub fn reading(job: i64) -> Option<Rc<ScanProgress>> {
    readings().into_iter().find(|reading| reading.job_id == job)
}

pub fn set_readings(progress: Vec<ScanProgress>) {
    READINGS.with(|readings| {
        *readings.borrow_mut() = progress.into_iter().map(Rc::new).collect();
    });
}

/// Whether the run has not said its last word yet.
pub fn going(progress: &ScanProgress) -> bool {
    matches!(progress.state.as_str(), "starting" | "running" | "paused")
}

/// Whether anything is scanned or read right now.
pub fn busy() -> bool {
    going(&get()) || readings().iter().any(|reading| going(reading))
}
