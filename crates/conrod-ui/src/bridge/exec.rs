//! A four-thread worker pool for engine commands, so a scan, a review query or
//! a settings write never runs on the window's thread.
//!
//! The reply is delivered through the window's event loop: the pool knows the
//! `Weak<App>` from the call that asked, upgrades it on the loop and hands the
//! result to the screen's closure there. A window that closed in the meantime
//! simply drops the reply.

use std::sync::Arc;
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
                        for job in receive {
                            job();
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
    /// derivation off the window's thread.
    pub fn run<T: Send + 'static>(
        &self,
        app: &App,
        work: impl FnOnce(Arc<dyn EngineApi>) -> T + Send + 'static,
        done: impl FnOnce(&App, T) + Send + 'static,
    ) -> bool {
        let weak = app.as_weak();
        let engine = self.engine.clone();
        let job: Job = Box::new(move || {
            let result = work(engine);
            let _ = weak.upgrade_in_event_loop(move |app| done(&app, result));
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
        self.run(
            app,
            move |engine| engine.call(&action, args),
            done,
        );
    }
}

impl Drop for Exec {
    fn drop(&mut self) {
        // No sender, so each worker finishes its current job and ends.
        drop(self.jobs.take());
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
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
}
