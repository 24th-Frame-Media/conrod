//! Which vision service is actually answering, and the cloud decision service
//! serving the moments job.
//!
//! Port of `frontend/src/lib/vlm.ts`. The Slint host draws the label; the
//! answers come from the album's settings, as the engine resolves them.

use serde_json::Value;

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
