//! Background warming of the RAW view files the viewers fall back to
//! thumbnails without.
//!
//! A real library has thumbnails but no `cache/native/view-{id}.jpg` for most
//! frames. The viewers paint the thumbnail meanwhile; this service makes the
//! view for the frames actually on show (the loupe's frame, compare's panes),
//! one at a time, so a later open resolves the sharp file. It is deliberately
//! not an album pass: only frames a viewer asks for are queued, the queue is
//! bounded, and a frame already cached or queued is not asked for twice.
//!
//! The engine call is blocking (a RAW decode and a JPEG write), so one worker
//! thread owns it. `ready` runs on that thread after a new file lands; the
//! shell posts it to the event loop.

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

/// Frames queued at once: the loupe's frame plus compare's four panes, with
/// room for one step ahead. A burst of arrows drops the oldest ask instead of
/// decoding a backlog.
const MAX_QUEUE: usize = 8;

type Exists = Box<dyn Fn(i64) -> bool + Send + Sync>;
type Make = Box<dyn Fn(i64) -> bool + Send + Sync>;
/// A frame's make ended: its id and whether the view file was made.
type Ready = Box<dyn Fn(i64, bool) + Send + Sync>;

#[derive(Default)]
struct State {
    queue: VecDeque<i64>,
    /// Queued and in flight: a repeated ask while the first is still waiting
    /// must not add a second decode.
    known: HashSet<i64>,
    stop: bool,
}

struct Inner {
    state: Mutex<State>,
    wake: Condvar,
    exists: Exists,
    make: Make,
    ready: Ready,
}

/// The one warming worker.
pub struct Warmer {
    inner: Arc<Inner>,
    worker: Option<JoinHandle<()>>,
}

impl Warmer {
    fn start(exists: Exists, make: Make, ready: Ready) -> Warmer {
        let inner = Arc::new(Inner {
            state: Mutex::new(State::default()),
            wake: Condvar::new(),
            exists,
            make,
            ready,
        });
        let worker = {
            let inner = inner.clone();
            std::thread::Builder::new()
                .name("conrod-preview-warm".into())
                .spawn(move || work(inner))
                .expect("a preview warming thread")
        };
        Warmer {
            inner,
            worker: Some(worker),
        }
    }

    /// Ask for `ids` in the background. Cached frames are skipped, a frame
    /// already queued is not queued again, and an over-full queue keeps its
    /// newest asks.
    fn warm(&self, ids: &[i64]) {
        let mut state = lock(&self.inner.state);
        let mut added = false;
        for id in ids {
            if state.known.contains(id) {
                continue;
            }
            if state.queue.len() >= MAX_QUEUE {
                if let Some(old) = state.queue.pop_front() {
                    state.known.remove(&old);
                }
            }
            state.known.insert(*id);
            state.queue.push_back(*id);
            added = true;
        }
        if added {
            self.inner.wake.notify_all();
        }
    }

    /// Queued plus in-flight frames, for the tests.
    #[cfg(test)]
    fn pending(&self) -> usize {
        let state = lock(&self.inner.state);
        state.queue.len() + state.known.len()
    }
}

impl Warmer {
    /// Signal stop without joining: what a late drop (the thread-local's, at
    /// process exit) may do. Joining there panics when the worker is already
    /// gone, and a panic in a thread-local destructor aborts the process.
    fn signal_stop(&mut self) {
        {
            let mut state = lock(&self.inner.state);
            state.stop = true;
        }
        self.inner.wake.notify_all();
    }

    /// Signal stop and join. The window's orderly teardown calls this
    /// through [`shutdown`], before the engine goes away.
    fn shutdown(&mut self) {
        self.signal_stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Warmer {
    fn drop(&mut self) {
        self.signal_stop();
        // The handle is dropped, not joined: the worker was told to stop
        // and ends on its own. Joining is [`Warmer::shutdown`]'s job.
        drop(self.worker.take());
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn work(inner: Arc<Inner>) {
    loop {
        let id = {
            let mut state = lock(&inner.state);
            loop {
                if state.stop {
                    return;
                }
                if let Some(id) = state.queue.pop_front() {
                    break id;
                }
                state = inner.wake.wait(state).unwrap_or_else(|e| e.into_inner());
            }
        };
        // A frame already cached needs nothing; otherwise the viewer hears
        // how the make ended, so a failed one stops waiting for it.
        let made = if (inner.exists)(id) {
            None
        } else {
            Some((inner.make)(id))
        };
        {
            let mut state = lock(&inner.state);
            state.known.remove(&id);
        }
        if let Some(made) = made {
            (inner.ready)(id, made);
        }
    }
}

thread_local! {
    static WARMER: std::cell::RefCell<Option<Warmer>> = const { std::cell::RefCell::new(None) };
}

/// Start the window's one warmer. Closures are the engine's cached check,
/// its make call and the UI hand-over of a landed frame.
pub fn install(
    exists: impl Fn(i64) -> bool + Send + Sync + 'static,
    make: impl Fn(i64) -> bool + Send + Sync + 'static,
    ready: impl Fn(i64, bool) + Send + Sync + 'static,
) {
    let warmer = Warmer::start(Box::new(exists), Box::new(make), Box::new(ready));
    WARMER.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some(mut old) = slot.take() {
            old.shutdown();
        }
        *slot = Some(warmer);
    });
}

/// Ask the window's warmer for frames; a no-op before install (tests, demos
/// and a window with no engine).
pub fn warm(ids: &[i64]) {
    WARMER.with(|slot| {
        if let Some(warmer) = slot.borrow().as_ref() {
            warmer.warm(ids);
        }
    });
}

/// Stop and join the worker before the engine goes away.
pub fn shutdown() {
    WARMER.with(|slot| {
        if let Some(mut warmer) = slot.borrow_mut().take() {
            warmer.shutdown();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// A gate the fake make call waits behind, so the worker is held down
    /// long enough for a burst of asks to arrive.
    #[derive(Default)]
    struct Gate {
        open: Mutex<bool>,
        wake: Condvar,
    }

    impl Gate {
        fn hold(&self) {
            let mut open = lock(&self.open);
            while !*open {
                open = self.wake.wait(open).unwrap_or_else(|e| e.into_inner());
            }
        }

        fn release(&self) {
            *lock(&self.open) = true;
            self.wake.notify_all();
        }
    }

    fn made_warmer() -> (Warmer, Arc<Mutex<Vec<i64>>>, Arc<Gate>) {
        let made = Arc::new(Mutex::new(Vec::new()));
        let gate = Arc::new(Gate::default());
        let pushed = made.clone();
        let held = gate.clone();
        let warmer = Warmer::start(
            Box::new(|_| false),
            Box::new(move |id| {
                held.hold();
                lock(&pushed).push(id);
                true
            }),
            Box::new(|_, _| {}),
        );
        (warmer, made, gate)
    }

    fn wait_until_empty(warmer: &Warmer) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while warmer.pending() > 0 {
            assert!(Instant::now() < deadline, "the warm queue never drained");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_repeated_ask_for_a_queued_frame_decodes_it_once() {
        let (warmer, made, gate) = made_warmer();
        warmer.warm(&[7]);
        // The worker is inside frame 7's make call; the same frame asked
        // again by a second feed must not queue a second decode.
        warmer.warm(&[7]);
        warmer.warm(&[7, 7]);
        gate.release();
        wait_until_empty(&warmer);
        assert_eq!(*lock(&made), vec![7]);
    }

    /// A drop must not join: the thread-local's drop at process exit once
    /// joined a worker Windows had already killed, panicked, and aborted
    /// the process. Dropping a warmer whose worker is held in its make call
    /// returns at once; the signalled worker ends when the call is released.
    #[test]
    fn dropping_a_warmer_signals_stop_without_joining() {
        let (warmer, _made, gate) = made_warmer();
        warmer.warm(&[9]);
        let deadline = Instant::now() + Duration::from_secs(2);
        while warmer.pending() != 1 {
            assert!(Instant::now() < deadline, "the worker never took frame 9");
            std::thread::yield_now();
        }
        let (dropped_tx, dropped_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            drop(warmer);
            let _ = dropped_tx.send(());
        });
        dropped_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("the drop returned without joining the held worker");
        gate.release();
    }

    #[test]
    fn a_burst_of_arrows_keeps_only_the_newest_asks() {
        let (warmer, made, gate) = made_warmer();
        warmer.warm(&[1]);
        // Wait until the worker has taken frame 1 out of the queue. Without
        // this handshake a fast producer could evict it before the worker
        // was scheduled, making the first-frame assertion nondeterministic.
        let deadline = Instant::now() + Duration::from_secs(2);
        while warmer.pending() != 1 {
            assert!(Instant::now() < deadline, "the worker never took frame 1");
            std::thread::yield_now();
        }
        // Frame 1 is held; a fast walk queues ids 2..=20. The queue keeps
        // its newest MAX_QUEUE asks, so the worker cannot decode a backlog.
        warmer.warm(&(2..=20).collect::<Vec<_>>());
        gate.release();
        wait_until_empty(&warmer);
        let made = lock(&made);
        assert_eq!(made[0], 1);
        assert!(
            made.len() <= MAX_QUEUE + 1,
            "bounded queue, got {}",
            made.len()
        );
        assert_eq!(
            made.len(),
            made.iter().copied().collect::<HashSet<_>>().len(),
            "no duplicate decode"
        );
    }
}
