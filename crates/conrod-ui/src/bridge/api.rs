//! Typed Rust wrappers for the engine commands and asset paths the screens
//! call through [`Api`]. Other engine commands are still reachable via
//! `conrod-cli command ACTION` and documented in `API.md`.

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

    // ---- bootstrap, library and review ---------------------------------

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

    pub fn set_dealer_tag(
        &self,
        image_id: i64,
        tag: Option<&str>,
        side: Option<Option<&str>>,
    ) -> anyhow::Result<Value> {
        let mut args = json!({ "imageId": image_id, "tag": tag });
        if let Some(side) = side {
            args["side"] = json!(side);
        }
        self.call("set_dealer_tag", args)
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

    // ---- albums and review actions -------------------------------------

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

    // ---- asset paths ---------------------------------------------------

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
    use super::*;
    use conrod_engine::commands::Command;
    use conrod_view::review_types::ReviewPayload;

    struct Capture {
        last: std::sync::Mutex<Option<(String, Value)>>,
    }

    impl EngineApi for Capture {
        fn call(&self, action: &str, args: Value) -> anyhow::Result<Value> {
            *self.last.lock().unwrap() = Some((action.to_string(), args));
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
        fn snapshots(&self) -> crate::bridge::Snapshots {
            crate::bridge::Snapshots::default()
        }
        fn review(&self, _job: i64) -> anyhow::Result<ReviewPayload> {
            Ok(ReviewPayload::default())
        }
    }

    /// Every remaining command wrapper on `Api`, with sample arguments accepted
    /// by the engine parser.
    #[allow(clippy::type_complexity)]
    const BRIDGE: &[(&str, fn(&Api) -> anyhow::Result<Value>)] = &[
        ("bootstrap", Api::bootstrap),
        ("jobs", Api::jobs),
        ("scan", |api| api.scan(json!({ "root": "/shoot" }))),
        ("mark", |api| api.mark(1, json!({}))),
        ("set_dealer_tag", |api| api.set_dealer_tag(1, None, None)),
        ("identify", |api| api.identify(1, None, false)),
        ("skip_identify", |api| api.skip_identify(1)),
        ("rerun_stage", |api| {
            api.rerun_stage(1, "detect", false, None)
        }),
        ("identified", |api| api.identified(1)),
        ("bulk_edit", |api| api.bulk_edit(&[1], json!({}))),
        ("filling", |api| api.filling(1)),
        ("seed_known", |api| api.seed_known(1)),
        ("rename_job", |api| api.rename_job(1, "label")),
        ("rescan", |api| api.rescan(1)),
        ("group", |api| api.group(1)),
        ("recull", |api| api.recull(1, false, false)),
        ("reject_line", |api| api.reject_line(1)),
        ("reset_ratings", |api| api.reset_ratings(1)),
        ("reset_identifications", |api| api.reset_identifications(1)),
        ("reset_detections", |api| api.reset_detections(1)),
        ("reset_album", |api| api.reset_album(1)),
        ("copy_picks", |api| api.copy_picks(1, "/picks", &[1])),
    ];

    /// Every wrapper in `BRIDGE` names a unique action and sends arguments the
    /// engine's command parser accepts.
    #[test]
    fn every_bridge_command_parses_in_engine() {
        let mut seen = Vec::new();
        for &(name, call) in BRIDGE {
            let cap = Arc::new(Capture {
                last: std::sync::Mutex::new(None),
            });
            let api = Api::new(cap.clone());
            call(&api).expect("capture succeeds");
            let (sent, args) = cap.last.lock().unwrap().take().expect("one call sent");
            assert_eq!(sent, name, "wrapper sent a different action name");
            Command::parse(&sent, args).unwrap_or_else(|e| panic!("{sent}: {e}"));
            seen.push(name);
        }
        seen.sort_unstable();
        let mut unique = seen.clone();
        unique.dedup();
        assert_eq!(unique, seen, "a bridge command is listed twice");
    }
}
