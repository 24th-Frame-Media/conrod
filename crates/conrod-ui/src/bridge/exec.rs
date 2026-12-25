//! A four-thread worker pool for engine commands, so a scan, a review query or
//! a settings write never runs on the window's thread.
//!
//! The reply is delivered through the window's event loop: the pool knows the
//! `Weak<App>` from the call that asked, upgrades it on the loop and hands the
//! result to the screen's closure there. A window that closed in the meantime
//! simply drops the reply.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use anyhow::Result;
use crossbeam_channel::{unbounded, Receiver, Sender};
use serde_json::Value;
use slint::ComponentHandle;

use crate::App;

use super::EngineApi;

/// Commands in flight at once: review opens, marks and settings writes, with
/// room for one long query without starving the rest.
const WORKERS: usize = 4;

/// One boxed piece of work. The worker calls it with the engine; it posts its
/// own typed reply to the event loop, so a review or a `jobs` write never
/// builds a `slint` value off the window thread.
type Job = Box<dyn FnOnce() + Send + 'static>;

pub struct Exec {
    jobs: Option<Sender<Job>>,
    workers: Vec<JoinHandle<()>>,
    engine: Arc<dyn EngineApi>,
}

impl Exec {
    pub fn new(engine: Arc<dyn EngineApi>) -> Exec {
        Exec::with_workers(engine, WORKERS)
    }

    /// A pool of `workers` threads. One worker runs its jobs strictly in the
    /// order they were sent, which writes that must land in press order need.
    pub fn with_workers(engine: Arc<dyn EngineApi>, workers: usize) -> Exec {
        let (send, receive) = unbounded::<Job>();
        let workers = (0..workers.max(1))
            .map(|n| {
                let receive: Receiver<Job> = receive.clone();
                std::thread::Builder::new()
                    .name(format!("conrod-command-{n}"))
                    .spawn(move || {
                        // A job that panics is its own failure, not the worker's:
                        // a pool (and above all the one-thread writer) that lost
                        // a thread to a panic would stop answering for good.
                        for job in receive {
                            if catch_unwind(AssertUnwindSafe(job)).is_err() {
                                eprintln!("Conrod: a command panicked on a worker thread");
                            }
                        }
                    })
                    .expect("a thread for the command pool")
            })
            .collect();
        Exec {
            jobs: Some(send),
            workers,
            engine,
        }
    }

    /// Run `work` with the engine off the UI thread and hand its typed result
    /// to `done` on the loop. That keeps a whole-album read and its pure
    /// derivation off the window's thread. If `work` panics there is no reply;
    /// use [`Exec::run_or`] where a flag waits on one.
    pub fn run<T: Send + 'static>(
        &self,
        app: &App,
        work: impl FnOnce(Arc<dyn EngineApi>) -> T + Send + 'static,
        done: impl FnOnce(&App, T) + Send + 'static,
    ) -> bool {
        self.run_or(app, work, done, |_| {})
    }

    /// Like [`Exec::run`], and when `work` panics the loop gets `failed`
    /// instead of `done`, so whatever the caller set to say a command is out
    /// (an in-flight mark, a loading plate, a write count) is cleared on every
    /// way the command can end.
    pub fn run_or<T: Send + 'static>(
        &self,
        app: &App,
        work: impl FnOnce(Arc<dyn EngineApi>) -> T + Send + 'static,
        done: impl FnOnce(&App, T) + Send + 'static,
        failed: impl FnOnce(&App) + Send + 'static,
    ) -> bool {
        let weak = app.as_weak();
        let engine = self.engine.clone();
        let (weak_failed, weak_done) = (weak.clone(), weak);
        let job: Job = Box::new(move || {
            settle(
                catch_unwind(AssertUnwindSafe(|| work(engine))),
                move |result| {
                    let _ = weak_done.upgrade_in_event_loop(move |app| done(&app, result));
                },
                move || {
                    eprintln!("Conrod: an engine command panicked; replying with an error");
                    let _ = weak_failed.upgrade_in_event_loop(move |app| failed(&app));
                },
            )
        });
        // A closed pool means the window is going away; the reply has nowhere
        // to land, which is the same as a window that closed mid-command.
        if let Some(jobs) = &self.jobs {
            jobs.send(job).is_ok()
        } else {
            false
        }
    }

    /// Run `action` off the UI thread and hand the reply to `done` on it.
    /// Screen callbacks use this from L12 onwards.
    #[allow(dead_code)]
    pub fn call(
        &self,
        app: &App,
        action: impl Into<String>,
        args: Value,
        done: impl FnOnce(&App, Result<Value>) + Send + 'static,
    ) {
        let action = action.into();
        // One of the two replies lands, so `done` is held where both can reach
        // it: a panic in the engine reaches it as an error.
        let done = Arc::new(Mutex::new(Some(done)));
        let on_failure = done.clone();
        self.run_or(
            app,
            move |engine| engine.call(&action, args),
            move |app, reply| {
                let done = done.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some(done) = done {
                    done(app, reply);
                }
            },
            move |app| {
                let done = on_failure.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some(done) = done {
                    done(
                        app,
                        Err(anyhow::anyhow!("the engine failed on this command")),
                    );
                }
            },
        );
    }
}

/// The two ends of a command: its result goes to `ok`, and a panic in it goes
/// to `failed`, so exactly one of them always runs.
fn settle<T>(outcome: std::thread::Result<T>, ok: impl FnOnce(T), failed: impl FnOnce()) {
    match outcome {
        Ok(result) => ok(result),
        Err(_) => failed(),
    }
}

impl Exec {
    /// Close the pool and join its workers. The window's teardown calls
    /// this; a drop only closes it (below).
    pub fn shutdown(&mut self) {
        // No sender, so each worker finishes its current job and ends.
        drop(self.jobs.take());
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

impl Drop for Exec {
    fn drop(&mut self) {
        // No sender, so each worker finishes its current job and ends.
        // The handles are dropped, not joined: a drop must not join a
        // thread that may already be gone, and this pool is reachable
        // from thread-locals. Joining is [`Exec::shutdown`]'s job.
        drop(self.jobs.take());
        self.workers.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    /// A held worker must not hold the caller: `run` only queues the job.
    #[test]
    fn run_returns_before_a_held_worker_is_released() {
        let app = crate::testing::window();
        let exec = Exec::new(crate::bridge::mock::Mock::new(Some(8), "library"));
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let at = Instant::now();
        let sent = exec.run(
            &app,
            move |_engine| {
                let _ = started_tx.send(());
                let _ = release_rx.recv();
                7
            },
            |_app, _| {},
        );
        assert!(sent, "the pool took the job");
        started_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("the worker started");
        assert!(
            at.elapsed() < Duration::from_secs(2),
            "queueing a held read must return at once"
        );
        let _ = release_tx.send(());
    }

    /// A command that panics does not kill its worker, and it still ends in
    /// exactly one reply: the failure one.
    #[test]
    fn a_panicking_command_ends_in_the_failure_reply_and_the_pool_survives() {
        let app = crate::testing::window();
        let exec = Exec::with_workers(crate::bridge::mock::Mock::new(Some(8), "library"), 1);
        let (alive_tx, alive_rx) = mpsc::channel();
        assert!(exec.run_or(
            &app,
            |_engine| -> u8 { panic!("the engine broke") },
            |_app, _| {},
            |_app| {},
        ));
        assert!(exec.run(
            &app,
            move |_engine| {
                let _ = alive_tx.send(());
            },
            |_app, _| {},
        ));
        alive_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the one worker is still running after the panic");

        let caught = catch_unwind(|| -> u8 { panic!("the engine broke") });
        let (mut ok, mut failed) = (0, 0);
        settle(caught, |_| ok += 1, || failed += 1);
        assert_eq!((ok, failed), (0, 1), "a panic reaches the failure reply");
        let (mut ok, mut failed) = (0, 0);
        settle(Ok(7u8), |_| ok += 1, || failed += 1);
        assert_eq!((ok, failed), (1, 0));
    }
}
