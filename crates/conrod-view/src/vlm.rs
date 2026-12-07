//! Which vision service is actually answering, and the cloud decision service
//! serving the moments job.
//!
//! Port of `frontend/src/lib/vlm.ts`. The Slint host draws the label; the
//! answers come from the album's settings, as the engine resolves them.

use serde_json::Value;

use crate::ai_card::moments_status;
use crate::types::{Settings, VlmService};

/// Every vision service the album has configured, enabled or not.
pub fn vlm_services(settings: &Settings) -> Vec<VlmService> {
    match settings.get("vlm_services") {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| serde_json::from_value::<VlmService>(item.clone()).ok())
            .collect(),
        _ => Vec::new(),
    }
}

/// The service that will actually answer: the first enabled one, as the engine
/// picks it. `None` when every service is off, so the UI shows nothing rather
/// than a legacy model name the user disabled.
pub fn primary_vlm_service(settings: &Settings) -> Option<VlmService> {
    vlm_services(settings)
        .into_iter()
        .find(|service| service.enabled)
}

/// The enabled service's model, for a label; `None` when none is on.
pub fn vlm_model_label(settings: &Settings) -> Option<String> {
    primary_vlm_service(settings).map(|service| service.model)
}

/// The cloud decision service actually serving the moments job, in plain words
/// (e.g. "jev-1.13 via OpenCode"), or `None` when the local built-in model is
/// the only path.
pub fn decision_service_label(settings: &Settings) -> Option<String> {
    let status = moments_status(settings, false);
    (status.path == "cloud").then_some(status.label)
}
