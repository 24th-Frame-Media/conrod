//! The real engine behind [`EngineApi`]: `conrod_engine::desktop::Desktop`,
//! exactly as `crates/conrod-app` drove it through Tauri.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use conrod_engine::builtin_vlm;
use conrod_engine::desktop::Desktop;
use conrod_view::review_types::ReviewPayload;
use serde_json::{json, Value};

use super::{EngineApi, Snapshots};

pub struct Real {
    desktop: Arc<Desktop>,
    /// The task hub version the last `status` was taken at, so the pump does
    /// not rebuild tasks, log and queue four times a second.
    seen: Mutex<u64>,
}

impl Real {
    pub fn new(desktop: Arc<Desktop>) -> Arc<Real> {
        let seen = desktop.hub.version();
        Arc::new(Real {
            desktop,
            seen: Mutex::new(seen),
        })
    }

    /// The engine behind the window. `--mock` runs its own, so nothing calls
    /// this from `main` any more; a screen that needs the engine proper does.
    #[allow(dead_code)]
    pub fn desktop(&self) -> &Arc<Desktop> {
        &self.desktop
    }
}

impl EngineApi for Real {
    fn call(&self, action: &str, args: Value) -> anyhow::Result<Value> {
        // The folder chooser is not an engine command (React called it through
        // Tauri's dialog plugin), but it is one of the API's actions and the
        // window asks for it on the command pool like any other.
        if action == "choose_folder" {
            return Ok(json!(super::api::pick_folder()?));
        }
        // The Known page's CSV import and export: React's hidden file input
        // and Blob download, with the engine's own commands behind them.
        if action == "import_known_file" {
            let Some(path) = super::api::pick_known_csv()? else {
                return Ok(Value::Null);
            };
            let csv = std::fs::read_to_string(&path)
                .map_err(|error| anyhow::anyhow!("{}: {error}", path))?;
            return self
                .desktop
                .dispatch("import_known", json!({ "csv": csv }))
                .map_err(anyhow::Error::msg);
        }
        if action == "export_known_file" {
            let csv = self
                .desktop
                .dispatch("export_known", json!({}))
                .map_err(anyhow::Error::msg)?;
            let Some(path) = super::api::save_known_csv()? else {
                return Ok(Value::Null);
            };
            std::fs::write(&path, csv.as_str().unwrap_or_default())
                .map_err(|error| anyhow::anyhow!("{}: {error}", path))?;
            return Ok(json!(path));
        }
        // The Import sheet's entry list: React read a picked file as text and
        // sent it to `import_entries`, which counts the rows it understands.
        if action == "import_entries_file" {
            let Some(path) = super::api::pick_entries_file()? else {
                return Ok(Value::Null);
            };
            let csv = std::fs::read_to_string(&path)
                .map_err(|error| anyhow::anyhow!("{}: {error}", path))?;
            return self
                .desktop
                .dispatch("import_entries", json!({ "csv": csv }))
                .map_err(anyhow::Error::msg);
        }
        self.desktop
            .dispatch(action, args)
            .map_err(anyhow::Error::msg)
    }

    fn thumb_path(&self, image: i64) -> Option<PathBuf> {
        self.desktop.thumb_path(image)
    }

    fn preview_candidate(&self, image: i64) -> Option<PathBuf> {
        Some(self.desktop.preview_candidate(image))
    }

    /// The `preview` command's own file: it makes the loupe view when missing,
    /// exactly as the Tauri handler did before React turned it into a URL.
    fn preview_path(&self, image: i64) -> Option<PathBuf> {
        self.desktop
            .dispatch("preview", json!({ "imageId": image }))
            .ok()
            .and_then(|path| path.as_str().map(PathBuf::from))
    }

    fn preview_path_cached(&self, image: i64) -> Option<PathBuf> {
        self.desktop.preview_cached_path(image)
    }

    fn crop_path(&self, detection: i64) -> Option<PathBuf> {
        self.desktop.crop_path(detection)
    }

    /// The `cover` command's picture: the album card's crop, thumbnail or
    /// cached view, whichever it chose.
    fn cover_path(&self, job: i64, full: bool) -> Option<PathBuf> {
        self.desktop
            .dispatch("cover", json!({ "jobId": job, "full": full }))
            .ok()
            .and_then(|cover| cover.get("path").and_then(Value::as_str).map(PathBuf::from))
    }

    fn cover_paths(&self, job: i64, full: bool) -> Vec<PathBuf> {
        self.desktop
            .dispatch("cover", json!({ "jobId": job, "full": full }))
            .ok()
            .and_then(|cover| {
                cover.get("paths").and_then(Value::as_array).map(|paths| {
                    paths
                        .iter()
                        .filter_map(Value::as_str)
                        .map(PathBuf::from)
                        .collect()
                })
            })
            .unwrap_or_default()
    }

    fn review(&self, job: i64) -> anyhow::Result<ReviewPayload> {
        self.desktop.review_data(job).map_err(anyhow::Error::msg)
    }

    fn library_version(&self) -> Option<i64> {
        self.desktop.library_version()
    }

    fn snapshots(&self) -> Snapshots {
        let revision = self.desktop.hub.version();
        let status = {
            let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
            if *seen == revision {
                None
            } else {
                *seen = revision;
                Some(self.desktop.status())
            }
        };
        Snapshots {
            startup: Some(self.desktop.startup.snapshot()),
            scan: self.desktop.progress_snapshot(),
            readings: self.desktop.reading_snapshots(),
            status,
            revision,
        }
    }

    fn tick(&self) {
        builtin_vlm::service().tick();
        conrod_engine::lightroom_requests::catch_up(&self.desktop);
    }

    fn quit_requested(&self) -> bool {
        self.desktop.quit_requested()
    }
}
