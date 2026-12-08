//! The idle timer: true once nothing has moved for `ms`, and `wake` brings it
//! back.
//!
//! Port of `frontend/src/state/useIdle.ts`. The loupe dims its floating
//! controls and hides its step arrows while the pointer rests; any pointer
//! move, press, or a picture landing wakes it again. The timer runs on the
//! Slint event loop ([`slint::Timer`]), so it only fires while the window's
//! loop is running - exactly the hook's `setTimeout`.
//!
//! The change callback runs only on a real flip, as React's `setState` with
//! the same value does not render: a wake on every pointer move would
//! otherwise dirty the window and keep a snapshot from ever seeing two quiet
//! frames.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// A timeout that reports when it goes idle, and again when woken.
pub struct Idle {
    idle: Cell<bool>,
    /// Whether something has happened since the window opened: the timeout
    /// only counts from the first activity, so a window nobody has touched
    /// never reads as idle (and a snapshot of it is the same every run).
    armed: Cell<bool>,
    changed: Box<dyn Fn(bool)>,
    timer: slint::Timer,
}

impl Idle {
    /// Arm the timer for `ms`; `changed` runs with `true` when it fires and
    /// with `false` when a wake ends the idle. Called on the UI thread only.
    pub fn new(ms: u64, changed: impl Fn(bool) + 'static) -> Rc<Idle> {
        let idle = Rc::new(Idle {
            idle: Cell::new(false),
            armed: Cell::new(false),
            changed: Box::new(changed),
            timer: slint::Timer::default(),
        });
        // The timer's closure holds the timer's owner weakly: the window owns
        // this `Idle`, and the timer it owns must not keep it alive.
        let weak = Rc::downgrade(&idle);
        idle.timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(ms),
            move || {
                if let Some(idle) = weak.upgrade() {
                    if idle.armed.get() {
                        idle.elapse();
                    }
                }
            },
        );
        idle
    }

    /// The timeout fired: report the flip once.
    fn elapse(&self) {
        if !self.idle.replace(true) {
            (self.changed)(true);
        }
    }

    /// Something moved: leave the idle state (saying so once) and start the
    /// countdown again.
    pub fn wake(&self) {
        self.armed.set(true);
        if self.idle.replace(false) {
            (self.changed)(false);
        }
        self.timer.restart();
    }

    /// Whether the timeout has elapsed with no wake since. The shell reads
    /// it when a pointer event and a timer both may have changed the state;
    /// the demo's own use is its test.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_idle(&self) -> bool {
        self.idle.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn only_a_real_flip_is_reported() {
        let said = Rc::new(RefCell::new(Vec::new()));
        let words = said.clone();
        let idle = Idle::new(2000, move |now| words.borrow_mut().push(now));
        assert!(!idle.is_idle(), "starts awake");
        idle.elapse();
        assert!(idle.is_idle(), "the timeout makes it idle");
        idle.elapse();
        idle.wake();
        assert!(!idle.is_idle(), "a wake brings it back");
        idle.wake();
        assert_eq!(
            *said.borrow(),
            vec![true, false],
            "each flip said once, repeats silent"
        );
    }
}
