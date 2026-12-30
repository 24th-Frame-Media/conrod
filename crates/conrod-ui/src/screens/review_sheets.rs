// SPDX-License-Identifier: AGPL-3.0-or-later

//! The small things the four Review sheets (L44b) share.
//!
//! `shoot_stats`, `export`, `identifications` and `lightroom_import` are
//! separate controllers with separate Slint globals, but they all speak of the
//! album the shell has open and all take their rows as Slint models. Reading a
//! `bootstrap` payload and choosing the album is written once here.

use std::sync::Arc;

use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use conrod_view::types::Job;

use crate::bridge::adoption::Adoption;
use crate::bridge::EngineApi;
use crate::App;

/// The albums a `bootstrap` (or `jobs`) payload reports.
pub fn jobs_of(payload: Option<&Value>) -> Vec<Job> {
    payload
        .and_then(|boot| boot.get("jobs"))
        .and_then(|jobs| serde_json::from_value::<Vec<Job>>(jobs.clone()).ok())
        .unwrap_or_default()
}

/// The albums as start-up read them; without that the engine is asked.
pub fn jobs(engine: &Arc<dyn EngineApi>, adopt: Option<&Adoption>) -> Vec<Job> {
    match adopt {
        Some(adopt) => jobs_of(Some(&adopt.bootstrap)),
        None => jobs_of(engine.call("bootstrap", json!({})).ok().as_ref()),
    }
}

/// The album a sheet speaks of: the one the shell has open, else the first.
/// `(-1, "")` when there is no album at all, the id the engine treats as none.
pub fn album_of(app: &App, jobs: &[Job]) -> (i64, String) {
    let wanted = app.global::<crate::Shell>().get_job();
    let job = jobs
        .iter()
        .find(|job| job.id == i64::from(wanted))
        .or_else(|| jobs.first());
    (
        job.map(|job| job.id).unwrap_or(-1),
        job.map(|job| job.label.clone()).unwrap_or_default(),
    )
}

/// The raw job row the shell has open, else the first: the one selection rule
/// the Review bar, body and sheets share. `None` for an empty list, and a
/// `Shell.job` the list does not know falls back to the first as `album_of`.
pub fn selected_job(app: &App, jobs: &[Value]) -> Option<Value> {
    let wanted = app.global::<crate::Shell>().get_job();
    if wanted >= 0 {
        let found = jobs
            .iter()
            .find(|job| job.get("id").and_then(Value::as_i64) == Some(i64::from(wanted)));
        if let Some(job) = found {
            return Some(job.clone());
        }
    }
    jobs.first().cloned()
}

/// The album id the shell currently has open, falling back to `fallback`
/// when `Shell.job` is unset (`< 0`).
pub fn current_job(app: &App, fallback: i64) -> i64 {
    let wanted = app.global::<crate::Shell>().get_job();
    if wanted >= 0 {
        i64::from(wanted)
    } else {
        fallback
    }
}

/// The label of `job_id` from `Shell.albums`, when present and non-empty.
pub fn album_label(app: &App, job_id: i64) -> Option<String> {
    app.global::<crate::Shell>()
        .get_albums()
        .iter()
        .find(|row| i64::from(row.id) == job_id)
        .map(|row| row.label.to_string())
        .filter(|label| !label.is_empty())
}

/// A Slint model from a vector.
pub fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}
