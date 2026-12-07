//! The window's side of the engine.
//!
//! One trait, [`EngineApi`], is all the window knows: the real engine and the
//! mock engine (L26) are interchangeable behind it. `real.rs` wraps the
//! `Desktop`; `exec.rs` runs commands off the UI thread; `api.rs` gives each
//! frontend API method a typed Rust function; `pump.rs` carries the four live
//! snapshots into the Slint globals at 4 Hz.

/// The complete frontend API surface. The screens' lanes call it from L12;
/// until then none of it is reached from `main`.
#[allow(dead_code)]
pub mod api;
pub mod exec;
/// The invented engine `--mock` runs (L26).
pub mod mock;
pub mod pump;
pub mod real;

use conrod_view::review_types::ReviewPayload;
use serde_json::Value;

/// What the window may ask the engine.
pub trait EngineApi: Send + Sync + 'static {
    /// One wire command: the action string the frontend used, and its
    /// camelCase arguments. Replies are `Value` until each screen's lane
    /// replaces its own with a typed struct.
    fn call(&self, action: &str, args: Value) -> anyhow::Result<Value>;

    /// The Review screen's hot path: typed, so six thousand frames do not go
    /// through a JSON round trip. Used by the Review screen from L-screens.
    #[allow(dead_code)]
    fn review(&self, job: i64) -> anyhow::Result<ReviewPayload>;

    /// The live payloads the old Tauri pump emitted, exactly as it emitted
    /// them: `None` for a snapshot that has nothing new to say.
    fn snapshots(&self) -> Snapshots;

    /// The pump's other duty from `conrod-app`: the local model service needs
    /// a regular tick even when no command is running.
    fn tick(&self) {}

    /// Whether the engine has been asked to quit; the pump ends the window.
    fn quit_requested(&self) -> bool {
        false
    }
}

/// One pass of the engine pump. Each field is the JSON the matching Tauri
/// event carried; `None` drops the event for that source this tick.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshots {
    /// `startup-progress` / `startup_status`: where start-up is.
    pub startup: Option<Value>,
    /// `scan-progress`: the running scan.
    pub scan: Option<Value>,
    /// `identify-progress`: the identify lane.
    pub identify: Option<Value>,
    /// `decider-progress`: the decision model's live feed.
    pub decider: Option<Value>,
    /// `status`: tasks, log, queue and revisions.
    pub status: Option<Value>,
    /// The task hub's revision, the number `status` changes on.
    pub revision: u64,
}

impl Snapshots {
    /// Whether this pass has anything to draw.
    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.startup.is_none()
            && self.scan.is_none()
            && self.identify.is_none()
            && self.decider.is_none()
            && self.status.is_none()
    }
}
