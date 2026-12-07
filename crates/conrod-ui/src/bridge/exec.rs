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

struct Job {
    action: String,
    args: Value,
    done: Box<dyn FnOnce(Result<Value>) + Send + 'static>,
}

pub struct Exec {
    jobs: Option<Sender<Job>>,
    workers: Vec<JoinHandle<()>>,
}

impl Exec {
    pub fn new(engine: Arc<dyn EngineApi>) -> Exec {
        let (send, receive) = unbounded::<Job>();
        let workers = (0..WORKERS)
            .map(|n| {
                let receive: Receiver<Job> = receive.clone();
                let engine = engine.clone();
                std::thread::Builder::new()
                    .name(format!("conrod-command-{n}"))
                    .spawn(move || {
                        for job in receive {
                            let result = engine.call(&job.action, job.args);
                            (job.done)(result);
                        }
                    })
                    .expect("a thread for the command pool")
            })
            .collect();
        Exec {
            jobs: Some(send),
            workers,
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
        let weak = app.as_weak();
        let job = Job {
            action: action.into(),
            args,
            done: Box::new(move |result| {
                let _ = weak.upgrade_in_event_loop(move |app| done(&app, result));
            }),
        };
        // A closed pool means the window is going away; the reply has nowhere
        // to land, which is the same as a window that closed mid-command.
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(job);
        }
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
