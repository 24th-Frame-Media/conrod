//! The engine commands the screens send, one Rust function each, so a screen
//! never spells an action string or an argument name itself. A screen that
//! needs another command adds its function here.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Map, Value};

use super::EngineApi;

#[derive(Clone)]
pub struct Api {
    engine: Arc<dyn EngineApi>,
}

impl Api {
    pub fn new(engine: Arc<dyn EngineApi>) -> Api {
        Api { engine }
    }

    fn call(&self, action: &str, args: Value) -> anyhow::Result<Value> {
        self.engine.call(action, args)
    }

    fn with(base: Value, extra: Value) -> Value {
        let mut object = match base {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        if let Value::Object(extra) = extra {
            object.extend(extra);
        }
        Value::Object(object)
    }

    pub fn bootstrap(&self) -> anyhow::Result<Value> {
        self.call("bootstrap", json!({}))
    }

    pub fn jobs(&self) -> anyhow::Result<Value> {
        self.call("jobs", json!({}))
    }

    pub fn scan(&self, args: Value) -> anyhow::Result<Value> {
        self.call("scan", args)
    }

    pub fn mark(&self, image_id: i64, values: Value) -> anyhow::Result<Value> {
        let (action, args) = Self::mark_call(image_id, values);
        self.call(action, args)
    }

    /// `mark`'s action and arguments, for a caller that runs it off the UI
    /// thread (the grid's keep/cull does).
    pub fn mark_call(image_id: i64, values: Value) -> (&'static str, Value) {
        ("mark", Self::with(json!({ "imageId": image_id }), values))
    }

    pub fn identify(
        &self,
        job_id: i64,
        scope: Option<Value>,
        only_new: bool,
    ) -> anyhow::Result<Value> {
        let mut args = json!({ "jobId": job_id });
        if let Some(scope) = scope {
            args["scope"] = scope;
        }
        if only_new {
            args["onlyNew"] = json!(true);
        }
        self.call("identify", args)
    }

    /// Accept the album's readings as they stand, so Review opens without a
    /// model run.
    pub fn skip_identify(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("skip_identify", json!({ "jobId": job_id }))
    }

    /// Run one pipeline stage again; `full` and `scope` apply to identify only.
    pub fn rerun_stage(
        &self,
        job_id: i64,
        stage: &str,
        full: bool,
        scope: Option<Value>,
    ) -> anyhow::Result<Value> {
        let mut args = json!({ "jobId": job_id, "stage": stage });
        if full {
            args["full"] = json!(true);
        }
        if let Some(scope) = scope {
            args["scope"] = scope;
        }
        self.call("rerun_stage", args)
    }

    pub fn identified(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("identified", json!({ "jobId": job_id }))
    }

    pub fn accept_identifications(&self, ids: &[i64]) -> anyhow::Result<Value> {
        self.bulk_edit(ids, json!({ "reviewed": true }))
    }

    /// One change applied to many detections at once: `number`, `rejected`,
    /// `bystander` and `reviewed`, each left out when absent.
    pub fn bulk_edit(&self, ids: &[i64], values: Value) -> anyhow::Result<Value> {
        self.call("bulk_edit", Self::with(json!({ "ids": ids }), values))
    }

    pub fn filling(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("filling", json!({ "jobId": job_id }))
    }

    pub fn seed_known(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("seed_known", json!({ "jobId": job_id }))
    }

    pub fn rename_job(&self, job_id: i64, label: &str) -> anyhow::Result<Value> {
        self.call("rename_job", json!({ "jobId": job_id, "label": label }))
    }

    pub fn rescan(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("rescan", json!({ "jobId": job_id }))
    }

    pub fn group(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("group", json!({ "jobId": job_id }))
    }

    /// What the library's reject line would change in this album (`apply`
    /// false), or change it; `restore` goes back to the album's earlier line.
    pub fn recull(&self, job_id: i64, apply: bool, restore: bool) -> anyhow::Result<Value> {
        self.call(
            "recull",
            json!({ "jobId": job_id, "apply": apply, "restore": restore }),
        )
    }

    /// The album's reject line beside the library's.
    pub fn reject_line(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("reject_line", json!({ "jobId": job_id }))
    }

    pub fn reset_ratings(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("reset_ratings", json!({ "jobId": job_id }))
    }

    pub fn reset_identifications(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("reset_identifications", json!({ "jobId": job_id }))
    }

    pub fn reset_detections(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("reset_detections", json!({ "jobId": job_id }))
    }

    pub fn reset_album(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("reset_album", json!({ "jobId": job_id }))
    }

    /// Copy the original files of these picks of one album to a folder,
    /// keeping each file's place from the album root down. Sources are
    /// only read; nothing at the destination is overwritten.
    pub fn copy_picks(&self, job_id: i64, destination: &str, ids: &[i64]) -> anyhow::Result<Value> {
        self.call(
            "copy_picks",
            json!({ "jobId": job_id, "destination": destination, "ids": ids }),
        )
    }

    /// A frame's cached thumbnail, for `images::ThumbService`.
    pub fn thumb_path(&self, image_id: i64) -> Option<PathBuf> {
        self.engine.thumb_path(image_id)
    }

    pub fn preview_candidate(&self, image_id: i64) -> Option<PathBuf> {
        self.engine.preview_candidate(image_id)
    }

    /// A frame's loupe preview when one already exists, without making
    /// one (see the trait's `preview_path_cached`).
    pub fn preview_path_cached(&self, image_id: i64) -> Option<PathBuf> {
        self.engine.preview_path_cached(image_id)
    }
}

/// The folder picker behind `choose_folder`. The window reaches it as the one
/// `choose_folder` action, so a screen can ask for a folder from the command
/// pool, and `--mock` can answer without opening a dialog. The dialog itself
/// is the shell's (`src/shell/dialogs.rs`), shared with the file pickers.
pub fn pick_folder() -> anyhow::Result<Option<String>> {
    Ok(crate::dialogs::pick_folder().map(|path| path.to_string_lossy().into_owned()))
}

/// The CSV picker behind the Known page's Import CSV. React used a hidden
/// `<input type="file">`; the native window opens the shell's file dialog on
/// the command pool, like `choose_folder`.
pub fn pick_known_csv() -> anyhow::Result<Option<String>> {
    Ok(
        crate::dialogs::pick_file("Import known vehicles", &[crate::dialogs::CSV])
            .map(|path| path.to_string_lossy().into_owned()),
    )
}

/// The picker behind the Import sheet's `Entry list (CSV or JSON)…`. React used
/// a hidden `<input type="file" accept=".csv,.json">`; the native window opens
/// `rfd` on the command pool, like the Known page's CSV import.
pub fn pick_entries_file() -> anyhow::Result<Option<String>> {
    Ok(rfd::FileDialog::new()
        .set_title("Import entry list")
        .add_filter("Entry list", &["csv", "json"])
        .pick_file()
        .map(|path| path.to_string_lossy().into_owned()))
}

/// The save dialog behind the Known page's Export. React made a Blob URL and
/// clicked an anchor named `known-vehicles.csv`; the native window asks for a
/// path and writes the engine's CSV there.
pub fn save_known_csv() -> anyhow::Result<Option<String>> {
    Ok(crate::dialogs::save_file(
        "Export known vehicles",
        "known-vehicles.csv",
        &[crate::dialogs::CSV],
    )
    .map(|path| path.to_string_lossy().into_owned()))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Mutex;

    use conrod_engine::commands::Command;
    use conrod_view::review_types::ReviewPayload;

    use super::*;
    use crate::bridge::Snapshots;

    /// Each action and the function that sends it, with sample arguments.
    #[allow(clippy::type_complexity)]
    const BRIDGE: &[(&str, fn(&Api) -> anyhow::Result<Value>)] = &[
        ("bootstrap", Api::bootstrap),
        ("jobs", Api::jobs),
        ("scan", |api| api.scan(json!({}))),
        ("identify", |api| api.identify(1, None, false)),
        ("identified", |api| api.identified(1)),
        ("skip_identify", |api| api.skip_identify(1)),
        ("mark", |api| api.mark(1, json!({}))),
        ("seed_known", |api| api.seed_known(1)),
        ("rescan", |api| api.rescan(1)),
        ("group", |api| api.group(1)),
        ("recull", |api| api.recull(1, false, false)),
        ("reject_line", |api| api.reject_line(1)),
        ("rerun_stage", |api| {
            api.rerun_stage(1, "detect", false, None)
        }),
        ("bulk_edit", |api| api.bulk_edit(&[1], json!({}))),
        ("rename_job", |api| api.rename_job(1, "label")),
        ("filling", |api| api.filling(1)),
        ("reset_identifications", |api| api.reset_identifications(1)),
        ("reset_detections", |api| api.reset_detections(1)),
        ("reset_ratings", |api| api.reset_ratings(1)),
        ("reset_album", |api| api.reset_album(1)),
        ("copy_picks", |api| api.copy_picks(1, "/picks", &[1])),
    ];

    /// Takes every command the real engine would take, and remembers it.
    #[derive(Default)]
    struct Recorder(Mutex<Vec<String>>);

    impl EngineApi for Recorder {
        fn call(&self, action: &str, args: Value) -> anyhow::Result<Value> {
            Command::parse(action, args).map_err(anyhow::Error::msg)?;
            self.0.lock().unwrap().push(action.to_string());
            Ok(Value::Null)
        }
        fn thumb_path(&self, _image: i64) -> Option<PathBuf> {
            None
        }
        fn preview_path(&self, _image: i64) -> Option<PathBuf> {
            None
        }
        fn crop_path(&self, _detection: i64) -> Option<PathBuf> {
            None
        }
        fn cover_path(&self, _job: i64, _full: bool) -> Option<PathBuf> {
            None
        }
        fn review(&self, _job: i64) -> anyhow::Result<ReviewPayload> {
            anyhow::bail!("not asked")
        }
        fn snapshots(&self) -> Snapshots {
            Snapshots::default()
        }
    }

    #[test]
    fn every_function_sends_the_command_it_is_named_for_with_arguments_the_engine_takes() {
        for (action, send) in BRIDGE {
            let engine = Arc::new(Recorder::default());
            let api = Api::new(engine.clone());
            if let Err(error) = send(&api) {
                panic!("{action}: {error}");
            }
            assert_eq!(*engine.0.lock().unwrap(), [*action]);
        }
    }
}
