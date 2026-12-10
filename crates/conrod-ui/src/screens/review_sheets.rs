// SPDX-License-Identifier: GPL-3.0-or-later

//! The small things the four Review sheets (L44b) share.
//!
//! `shoot_stats`, `export`, `identifications` and `lightroom_import` are
//! separate controllers with separate Slint globals, but they all speak of the
//! album the shell has open and all take their rows as Slint models. Reading a
//! `bootstrap` payload and choosing the album is written once here.

use serde_json::Value;
use slint::{ComponentHandle, ModelRc, VecModel};

use conrod_view::types::Job;

use crate::App;

/// The albums a `bootstrap` (or `jobs`) payload reports.
pub fn jobs_of(payload: Option<&Value>) -> Vec<Job> {
    payload
        .and_then(|boot| boot.get("jobs"))
        .and_then(|jobs| serde_json::from_value::<Vec<Job>>(jobs.clone()).ok())
        .unwrap_or_default()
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

/// A Slint model from a vector.
pub fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}
