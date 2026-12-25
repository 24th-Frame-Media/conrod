//! The window's side of the engine.
//!
//! One trait, [`EngineApi`], is all the window knows: the real engine and the
//! mock engine (L26) are interchangeable behind it. `real.rs` wraps the
//! `Desktop`; `exec.rs` runs commands off the UI thread; `api.rs` gives each
//! frontend API method a typed Rust function; `adoption.rs` holds the reads
//! start-up makes once and shares; `pump.rs` carries the four live
//! snapshots into the Slint globals at 4 Hz.

/// What adoption reads once (bootstrap and the first album's review) and
/// hands to every screen installed with the engine.
pub mod adoption;
/// The complete frontend API surface. The screens' lanes call it from L12;
/// until then none of it is reached from `main`.
#[allow(dead_code)]
pub mod api;
pub mod exec;
/// The invented engine `--mock` runs (L26).
pub mod mock;
pub mod pump;
pub mod real;

use std::path::PathBuf;

use conrod_view::review_types::ReviewPayload;
use serde_json::Value;

/// What the window may ask the engine.
pub trait EngineApi: Send + Sync + 'static {
    /// One wire command: the action string the frontend used, and its
    /// camelCase arguments. Replies are `Value` until each screen's lane
    /// replaces its own with a typed struct.
    fn call(&self, action: &str, args: Value) -> anyhow::Result<Value>;

    // The files the image services in `images/` decode, by id. React built
    // these into URLs with `asset()`; the native window hands the path to
    // `ThumbService`, `PreviewService`, `CropService` instead. `None` when the
    // library has no such asset (yet).

    /// A frame's cached thumbnail.
    fn thumb_path(&self, image: i64) -> Option<PathBuf>;
    /// Native cache location without a database read or existence check.
    fn preview_candidate(&self, _image: i64) -> Option<PathBuf> {
        None
    }
    /// A frame's loupe preview, made on demand when missing.
    fn preview_path(&self, image: i64) -> Option<PathBuf>;
    /// A frame's loupe preview when one already exists, without making
    /// one. Row builders use this on the window's thread; the default is
    /// no cached preview.
    fn preview_path_cached(&self, _image: i64) -> Option<PathBuf> {
        None
    }
    /// A detection's subject crop.
    fn crop_path(&self, detection: i64) -> Option<PathBuf>;
    /// An album card's picture; `full` prefers the cached loupe view.
    fn cover_path(&self, job: i64, full: bool) -> Option<PathBuf>;
    /// The card's mosaic: the cover first, then up to two more crops of other
    /// cars. One entry when the album has no such crops.
    fn cover_paths(&self, job: i64, full: bool) -> Vec<PathBuf> {
        self.cover_path(job, full).into_iter().collect()
    }

    /// The Review screen's hot path: typed, so six thousand frames do not go
    /// through a JSON round trip. Used by the Review screen from L-screens.
    #[allow(dead_code)]
    fn review(&self, job: i64) -> anyhow::Result<ReviewPayload>;

    /// A number that moves with every write to the library; none when the
    /// engine cannot tell.
    fn library_version(&self) -> Option<i64> {
        None
    }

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
    /// The albums that are read by themselves, one `scan-progress` each.
    pub readings: Option<Value>,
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
            && self.readings.is_none()
            && self.status.is_none()
    }
}
