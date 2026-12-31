//! Every engine command the frontend sent, one typed Rust function each,
//! with the same action strings and the same camelCase argument names.
//!
//! Replies are `Value` for now: the screens' lanes replace each one with the
//! struct they draw. The point here is the surface, complete and in one place,
//! so no screen ever spells an action string itself.
//!
//! It started as `frontend/src/lib/api.ts` alone. The React screens also called
//! the engine directly (`grep call(` in `frontend/src`), and `mock.ts` answered
//! more actions than `api.ts` named, so the surface here is every
//! [`conrod_engine::commands::Command`] variant the frontend could reach --
//! the whole `90` -- plus the folder chooser. `docs/plans/bridge-inventory.md`
//! maps each one to its React callers and its engine handler.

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

    pub fn health(&self) -> anyhow::Result<Value> {
        self.call("health", json!({}))
    }

    pub fn status(&self) -> anyhow::Result<Value> {
        self.call("status", json!({}))
    }

    pub fn jobs(&self) -> anyhow::Result<Value> {
        self.call("jobs", json!({}))
    }

    pub fn global_stats(&self) -> anyhow::Result<Value> {
        self.call("global_stats", json!({}))
    }

    pub fn review(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("review", json!({ "jobId": job_id }))
    }

    pub fn scan(&self, args: Value) -> anyhow::Result<Value> {
        self.call("scan", args)
    }

    pub fn pause(&self) -> anyhow::Result<Value> {
        self.call("pause", json!({}))
    }

    pub fn resume_scan(&self) -> anyhow::Result<Value> {
        self.call("resume_scan", json!({}))
    }

    pub fn stop(&self) -> anyhow::Result<Value> {
        self.call("stop", json!({}))
    }

    pub fn unqueue(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("unqueue", json!({ "jobId": job_id }))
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

    pub fn edit_detection(&self, detection_id: i64, updates: Value) -> anyhow::Result<Value> {
        self.call(
            "edit_detection",
            Self::with(json!({ "detectionId": detection_id }), updates),
        )
    }

    pub fn preview(&self, image_id: i64) -> anyhow::Result<Value> {
        self.call("preview", json!({ "imageId": image_id }))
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

    /// `stage_pause`, `stage_skip` or `stage_rerun`, with whatever extra the
    /// caller passes (`paused`, `skip`, `full`).
    pub fn stage_control(
        &self,
        action: &str,
        job_id: i64,
        stage: &str,
        extra: Value,
    ) -> anyhow::Result<Value> {
        self.call(
            action,
            Self::with(json!({ "jobId": job_id, "stage": stage }), extra),
        )
    }

    pub fn stage_pause(
        &self,
        job_id: i64,
        stage: &str,
        paused: Option<bool>,
    ) -> anyhow::Result<Value> {
        let args = match paused {
            Some(paused) => json!({ "jobId": job_id, "stage": stage, "paused": paused }),
            None => json!({ "jobId": job_id, "stage": stage }),
        };
        self.call("stage_pause", args)
    }

    pub fn stage_skip(&self, job_id: i64, stage: &str) -> anyhow::Result<Value> {
        self.call("stage_skip", json!({ "jobId": job_id, "stage": stage }))
    }

    pub fn stage_rerun(&self, job_id: i64, stage: &str) -> anyhow::Result<Value> {
        self.call("stage_rerun", json!({ "jobId": job_id, "stage": stage }))
    }

    /// Accept the engine's shoot-type suggestion for an `auto` album.
    pub fn accept_type_suggestion(&self, job_id: i64, kind: &str) -> anyhow::Result<Value> {
        self.call(
            "accept_type_suggestion",
            json!({ "jobId": job_id, "type": kind }),
        )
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

    /// Write what is decided about an album into its photos' files.
    pub fn write(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("write", json!({ "jobId": job_id }))
    }

    /// What `write` would put into each file. `compare` opens the files to say
    /// which of them change; without it the answer is quick.
    pub fn write_preview(&self, job_id: i64, compare: bool) -> anyhow::Result<Value> {
        self.call(
            "write_preview",
            json!({ "jobId": job_id, "compare": compare }),
        )
    }

    pub fn cancel_operation(&self, key: &str) -> anyhow::Result<Value> {
        self.call("cancel_operation", json!({ "key": key }))
    }

    pub fn filling(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("filling", json!({ "jobId": job_id }))
    }

    // ---- the library's cards, the caches and the folder watcher ---------

    pub fn summary(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("summary", json!({ "jobId": job_id }))
    }

    /// The shoot's own statistics card; backfills an old album's shot columns.
    pub fn shoot_stats(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("shoot_stats", json!({ "jobId": job_id }))
    }

    /// The album card's picture. `full` asks for the cached loupe view when
    /// one exists; the thumbnail is always the fallback.
    pub fn cover(&self, job_id: i64, full: bool) -> anyhow::Result<Value> {
        self.call("cover", json!({ "jobId": job_id, "full": full }))
    }

    /// What one album's scan is doing now: running, queued, or how it ended.
    pub fn scan_status(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("scan_status", json!({ "jobId": job_id }))
    }

    /// Where start-up is: the running step and the finished ones.
    pub fn startup_status(&self) -> anyhow::Result<Value> {
        self.call("startup_status", json!({}))
    }

    pub fn cache_info(&self) -> anyhow::Result<Value> {
        self.call("cache_info", json!({}))
    }

    /// `{ orphaned?, previews?, jobId? }`: nothing is dropped unless asked for.
    pub fn cache_clear(&self, args: Value) -> anyhow::Result<Value> {
        self.call("cache_clear", args)
    }

    pub fn watch_status(&self) -> anyhow::Result<Value> {
        self.call("watch_status", json!({}))
    }

    /// `{ active, jobId?, path?, recursive?, interval? }`.
    pub fn set_watch(&self, args: Value) -> anyhow::Result<Value> {
        self.call("set_watch", args)
    }

    // ---- the decision model and the model installer ---------------------

    pub fn decider_status(&self) -> anyhow::Result<Value> {
        self.call("decider_status", json!({}))
    }

    pub fn install_decider(&self) -> anyhow::Result<Value> {
        self.call("install_decider", json!({}))
    }

    pub fn models_status(&self) -> anyhow::Result<Value> {
        self.call("models_status", json!({}))
    }

    pub fn model_overrides(&self) -> anyhow::Result<Value> {
        self.call("model_overrides", json!({}))
    }

    /// No ids installs everything missing; named ids install exactly those.
    pub fn install_models(&self, ids: Option<&[String]>) -> anyhow::Result<Value> {
        match ids.filter(|ids| !ids.is_empty()) {
            Some(ids) => self.call("install_models", json!({ "ids": ids })),
            None => self.call("install_models", json!({})),
        }
    }

    pub fn check_model_updates(&self) -> anyhow::Result<Value> {
        self.call("check_model_updates", json!({}))
    }

    pub fn install_model_update(&self, id: &str) -> anyhow::Result<Value> {
        self.call("install_model_update", json!({ "id": id }))
    }

    pub fn remove_pack(&self, pack: &str) -> anyhow::Result<Value> {
        self.call("remove_pack", json!({ "pack": pack }))
    }

    pub fn remove_model_size(&self, model: &str, size: &str) -> anyhow::Result<Value> {
        self.call("remove_model_size", json!({ "model": model, "size": size }))
    }

    // ---- settings and albums -------------------------------------------

    /// The engine takes the settings object itself as the command's arguments.
    pub fn save_settings(&self, settings: Value) -> anyhow::Result<Value> {
        self.call("save_settings", settings)
    }

    pub fn worker_limits(&self) -> anyhow::Result<Value> {
        self.call("worker_limits", json!({}))
    }

    pub fn known(&self) -> anyhow::Result<Value> {
        self.call("known", json!({}))
    }

    pub fn save_known(&self, vehicle: Value) -> anyhow::Result<Value> {
        self.call("save_known", vehicle)
    }

    pub fn delete_known(&self, plate: &str) -> anyhow::Result<Value> {
        self.call("delete_known", json!({ "plate": plate }))
    }

    pub fn delete_all_known(&self) -> anyhow::Result<Value> {
        self.call("delete_all_known", json!({}))
    }

    /// Load a CSV of known vehicles into the table.
    pub fn import_known(&self, csv: &str) -> anyhow::Result<Value> {
        self.call("import_known", json!({ "csv": csv }))
    }

    /// The known vehicles as CSV text.
    pub fn export_known(&self) -> anyhow::Result<Value> {
        self.call("export_known", json!({}))
    }

    /// What an import of a folder would find.
    pub fn folder_photos(&self, root: &str, recursive: bool) -> anyhow::Result<Value> {
        self.call(
            "folder_photos",
            json!({ "root": root, "recursive": recursive }),
        )
    }

    /// The folders with photos beside the library's albums.
    pub fn import_places(&self) -> anyhow::Result<Value> {
        self.call("import_places", json!({}))
    }

    /// Load an entry list (CSV or JSON) for the album being imported.
    pub fn import_entries(&self, csv: &str) -> anyhow::Result<Value> {
        self.call("import_entries", json!({ "csv": csv }))
    }

    pub fn seed_known(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("seed_known", json!({ "jobId": job_id }))
    }

    pub fn delete_job(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("delete_job", json!({ "jobId": job_id }))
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

    pub fn rescore(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("rescore", json!({ "jobId": job_id }))
    }

    pub fn regroup(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("regroup", json!({ "jobId": job_id }))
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

    /// Measure each frame's composition from its thumbnail.
    pub fn composition(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("composition", json!({ "jobId": job_id }))
    }

    pub fn pick_keepers(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("pick_keepers", json!({ "jobId": job_id }))
    }

    /// Read the camera's autofocus area for every RAW, then rate and group
    /// the frames the detector missed by it.
    pub fn focus_points(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("focus_points", json!({ "jobId": job_id }))
    }

    /// Run the detector again over the frames it found nothing in.
    pub fn redetect(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("redetect", json!({ "jobId": job_id }))
    }

    /// Hide the extra imports of one shot from bursts, picks and counts.
    pub fn collapse_copies(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("collapse_copies", json!({ "jobId": job_id }))
    }

    /// Show the copies `collapse_copies` hid again, then regroup the album.
    pub fn restore_copies(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("restore_copies", json!({ "jobId": job_id }))
    }

    /// Score every frame's cached preview with the learned taste head; a sort
    /// signal only, it never changes a pick. `force` rescores the whole album.
    pub fn taste_rank(&self, job_id: i64, force: bool) -> anyhow::Result<Value> {
        let mut args = json!({ "jobId": job_id });
        if force {
            args["force"] = json!(true);
        }
        self.call("taste_rank", args)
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

    pub fn reset_all(&self) -> anyhow::Result<Value> {
        self.call("reset_all", json!({}))
    }

    /// An album's own copy of the photographer's defaults; absent, the saved
    /// profile's policy applies (the import sheet).
    pub fn preset_policy(
        &self,
        preset: &str,
        overrides: Value,
        user_defaults: Option<Value>,
    ) -> anyhow::Result<Value> {
        let mut args = json!({ "preset": preset, "overrides": overrides });
        if let Some(defaults) = user_defaults {
            args["userDefaults"] = defaults;
        }
        self.call("preset_policy", args)
    }

    pub fn set_feature(
        &self,
        job_id: i64,
        feature: &str,
        value: Option<bool>,
    ) -> anyhow::Result<Value> {
        self.call(
            "set_feature",
            json!({ "jobId": job_id, "feature": feature, "value": value }),
        )
    }

    pub fn update_job_settings(&self, job_id: i64, patch: Value) -> anyhow::Result<Value> {
        self.call(
            "update_job_settings",
            json!({ "jobId": job_id, "patch": patch }),
        )
    }

    // ---- model services -------------------------------------------------

    pub fn ollama_models(&self, host: Option<&str>) -> anyhow::Result<Value> {
        self.call("ollama_models", json!({ "host": host }))
    }

    pub fn provider_models(
        &self,
        provider: &str,
        host: Option<&str>,
        api_key: Option<&str>,
    ) -> anyhow::Result<Value> {
        self.call(
            "provider_models",
            json!({ "provider": provider, "host": host, "apiKey": api_key }),
        )
    }

    /// Live, image-filtered list of decision models a moment service can call.
    pub fn decision_models(
        &self,
        provider: &str,
        host: &str,
        api_key: &str,
        model: &str,
    ) -> anyhow::Result<Value> {
        self.call(
            "decision_models",
            json!({
                "provider": provider,
                "host": host,
                "apiKey": api_key,
                "model": model,
            }),
        )
    }

    pub fn open_router_check(&self, key: &str) -> anyhow::Result<Value> {
        self.call("openrouter_check", json!({ "key": key }))
    }

    pub fn open_code_check(&self, key: &str) -> anyhow::Result<Value> {
        self.call("openCodeCheck", json!({ "key": key }))
    }

    // ---- the bench -------------------------------------------------------

    /// The sample frames to mark up, picked from the library.
    pub fn bench_pick(&self) -> anyhow::Result<Value> {
        self.call("bench_pick", json!({}))
    }

    /// Score `models` over `items`: `items` are `{ path, sharp, truth }`,
    /// `models` are `{ serviceId, model }`.
    pub fn bench_run(&self, items: Value, models: Value) -> anyhow::Result<Value> {
        self.call("bench_run", json!({ "items": items, "models": models }))
    }

    /// One image through the vision model: the fields it reads.
    pub fn describe_image(&self, path: &str) -> anyhow::Result<Value> {
        self.call("describe_image", json!({ "path": path }))
    }

    // ---- the Lightroom bridge -------------------------------------------

    /// Write the album's verdicts to `bridge/out` for the Bridge plug-in.
    pub fn lightroom_export(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("lightroom_export", json!({ "jobId": job_id }))
    }

    /// Packages waiting in the bridge; `dir` is `in` (the default) or `out`.
    pub fn lightroom_pending(&self, dir: Option<&str>) -> anyhow::Result<Value> {
        match dir {
            Some(dir) => self.call("lightroom_pending", json!({ "dir": dir })),
            None => self.call("lightroom_pending", json!({})),
        }
    }

    /// Apply Lightroom's flags from `bridge/in`, or from an `.lrcat` when given.
    pub fn lightroom_import(&self, job_id: i64, catalog: Option<&str>) -> anyhow::Result<Value> {
        let mut args = json!({ "jobId": job_id });
        if let Some(catalog) = catalog {
            args["catalog"] = json!(catalog);
        }
        self.call("lightroom_import", args)
    }

    /// Consume the Lightroom requests waiting in `bridge/in` and say which
    /// albums from Lightroom have their results ready.
    pub fn lightroom_requests(&self) -> anyhow::Result<Value> {
        self.call("lightroom_requests", json!({}))
    }

    /// Confirm the window acted on these taken requests, so they are filed.
    pub fn lightroom_requests_ack(&self, files: &[String]) -> anyhow::Result<Value> {
        self.call("lightroom_requests_ack", json!({ "files": files }))
    }

    /// Is the Conrod Bridge plug-in installed, current, and is Lightroom open?
    pub fn lightroom_plugin_status(&self) -> anyhow::Result<Value> {
        self.call("lightroom_plugin_status", json!({}))
    }

    /// Copy the bundled plug-in into Lightroom Classic's Modules folder.
    pub fn install_lightroom_plugin(&self) -> anyhow::Result<Value> {
        self.call("install_lightroom_plugin", json!({}))
    }

    /// Remove only Conrod's plug-in folder from Lightroom's Modules folder.
    pub fn remove_lightroom_plugin(&self) -> anyhow::Result<Value> {
        self.call("remove_lightroom_plugin", json!({}))
    }

    // ---- the photo programs beside Conrod -------------------------------

    /// Which of them this computer has: Lightroom Classic, Greycard's command
    /// and Greycard's window.
    pub fn programs(&self) -> anyhow::Result<Value> {
        self.call("programs", json!({}))
    }

    /// Open a photo or a folder in Greycard's window.
    pub fn open_in_greycard(&self, path: &str) -> anyhow::Result<Value> {
        self.call("open_in_greycard", json!({ "path": path }))
    }

    /// Every preset on offer: `presets` (each `id`, `name`, `group`, `format`,
    /// `origin`, `path`, `detail`, `programs`, `removable`, `remembered`,
    /// `available`), the photo `programs` (`id`, `name`, `ready`, `note`), the
    /// album's `remembered` preset, `problems`, and `pickedCount` and
    /// `keeperCount` for its scopes. Without an album they are 0.
    pub fn presets_list(&self, job_id: Option<i64>) -> anyhow::Result<Value> {
        match job_id {
            Some(job_id) => self.call("presets_list", json!({ "jobId": job_id })),
            None => self.call("presets_list", json!({})),
        }
    }

    /// Bring preset files and folders into Conrod's library: `imported`,
    /// `unchanged`, `conflicts` and `refused`. A conflict is written over
    /// only when `replace` is true.
    pub fn presets_import(&self, paths: &[String], replace: bool) -> anyhow::Result<Value> {
        self.call(
            "presets_import",
            json!({ "paths": paths, "replace": replace }),
        )
    }

    /// Take one preset out of Conrod's own library, by its `presets_list` id.
    pub fn presets_remove(&self, id: &str) -> anyhow::Result<Value> {
        self.call("presets_remove", json!({ "id": id }))
    }

    /// Lay one preset (`preset_id`, from `presets_list`) over a scope of this
    /// album's photos with one photo program (`program`, from the same
    /// answer), in the background: `scope` is "keepers" (every suggested
    /// keeper), "picked" (the hand picks) or "selected" (exactly
    /// `image_ids`); "single" takes the one id in `image_ids`. Photos that
    /// already carry an edit are skipped unless `include_edited`. `remember`
    /// stores the preset on the album. Runs as an operation task; its
    /// detail or error carries the exact counts (see API.md).
    pub fn preset_apply(
        &self,
        job_id: i64,
        preset_id: &str,
        program: &str,
        scope: &str,
        image_ids: &[i64],
        include_edited: bool,
        remember: bool,
    ) -> anyhow::Result<Value> {
        self.call(
            "preset_apply",
            json!({
                "jobId": job_id,
                "presetId": preset_id,
                "program": program,
                "scope": scope,
                "imageIds": image_ids,
                "includeEdited": include_edited,
                "remember": remember,
            }),
        )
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

    // ---- asset paths: what `asset()` turned into a URL -------------------

    /// A frame's cached thumbnail, for `images::ThumbService`.
    pub fn thumb_path(&self, image_id: i64) -> Option<PathBuf> {
        self.engine.thumb_path(image_id)
    }

    pub fn preview_candidate(&self, image_id: i64) -> Option<PathBuf> {
        self.engine.preview_candidate(image_id)
    }

    /// A frame's loupe preview (made on demand), for `images::PreviewService`.
    pub fn preview_path(&self, image_id: i64) -> Option<PathBuf> {
        self.engine.preview_path(image_id)
    }

    /// A frame's loupe preview when one already exists, without making
    /// one (see the trait's `preview_path_cached`).
    pub fn preview_path_cached(&self, image_id: i64) -> Option<PathBuf> {
        self.engine.preview_path_cached(image_id)
    }

    /// A detection's subject crop, for `images::CropService`.
    pub fn crop_path(&self, detection_id: i64) -> Option<PathBuf> {
        self.engine.crop_path(detection_id)
    }

    /// The album card's picture, the file `cover` names.
    pub fn cover_path(&self, job_id: i64, full: bool) -> Option<PathBuf> {
        self.engine.cover_path(job_id, full)
    }

    /// The card's mosaic: the cover and up to two more crops of other cars.
    pub fn cover_paths(&self, job_id: i64, full: bool) -> Vec<PathBuf> {
        self.engine.cover_paths(job_id, full)
    }

    // ---- the folder chooser (not an engine command) ---------------------

    /// The engine's own folder picker, exactly as the Tauri `choose_folder`
    /// command opened it.
    pub fn choose_folder(&self) -> anyhow::Result<Option<String>> {
        pick_folder()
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

    /// Every action the React frontend could send, from
    /// `docs/plans/bridge-inventory.md`: the engine commands
    /// (`crates/conrod-engine/src/commands.rs`) plus the `choose_folder`
    /// invoke. The Tauri-plugin actions (updater, opener, dialog, version)
    /// are the OS lane and are not the engine's.
    const INVENTORY: &[&str] = &[
        "bootstrap",
        "health",
        "status",
        "startup_status",
        "scan_status",
        "jobs",
        "review",
        "scan",
        "pause",
        "resume_scan",
        "stop",
        "unqueue",
        "delete_job",
        "identify",
        "identified",
        "skip_identify",
        "provider_models",
        "decision_models",
        "openrouter_check",
        "openCodeCheck",
        "write",
        "write_preview",
        "cancel_operation",
        "install_models",
        "remove_pack",
        "remove_model_size",
        "check_model_updates",
        "install_model_update",
        "models_status",
        "model_overrides",
        "decider_status",
        "install_decider",
        "save_settings",
        "mark",
        "edit_detection",
        "preview",
        "known",
        "export_known",
        "import_known",
        "seed_known",
        "folder_photos",
        "import_places",
        "import_entries",
        "save_known",
        "delete_known",
        "delete_all_known",
        "rescore",
        "rescan",
        "pick_keepers",
        "focus_points",
        "redetect",
        "composition",
        "collapse_copies",
        "restore_copies",
        "taste_rank",
        "group",
        "regroup",
        "recull",
        "reject_line",
        "rerun_stage",
        "stage_pause",
        "stage_skip",
        "stage_rerun",
        "accept_type_suggestion",
        "bulk_edit",
        "rename_job",
        "update_job_settings",
        "preset_policy",
        "set_feature",
        "summary",
        "shoot_stats",
        "global_stats",
        "cover",
        "filling",
        "cache_info",
        "cache_clear",
        "reset_identifications",
        "reset_detections",
        "reset_ratings",
        "reset_album",
        "reset_all",
        "ollama_models",
        "watch_status",
        "set_watch",
        "bench_pick",
        "bench_run",
        "worker_limits",
        "describe_image",
        "lightroom_export",
        "lightroom_pending",
        "lightroom_import",
        "lightroom_requests",
        "lightroom_requests_ack",
        "lightroom_plugin_status",
        "install_lightroom_plugin",
        "remove_lightroom_plugin",
        "programs",
        "open_in_greycard",
        "presets_list",
        "presets_import",
        "presets_remove",
        "preset_apply",
        "copy_picks",
        "choose_folder",
    ];

    /// Each inventory action and the bridge function that carries it, with
    /// sample arguments. A command with no function here does not compile;
    /// `every_frontend_command_maps_to_one_bridge_fn` proves the two lists
    /// name the same set.
    #[allow(clippy::type_complexity)]
    const BRIDGE: &[(&str, fn(&Api) -> anyhow::Result<Value>)] = &[
        ("bootstrap", Api::bootstrap),
        ("health", Api::health),
        ("status", Api::status),
        ("startup_status", Api::startup_status),
        ("scan_status", |api| api.scan_status(1)),
        ("jobs", Api::jobs),
        ("review", |api| api.review(1)),
        ("scan", |api| api.scan(json!({}))),
        ("pause", Api::pause),
        ("resume_scan", Api::resume_scan),
        ("stop", Api::stop),
        ("unqueue", |api| api.unqueue(1)),
        ("delete_job", |api| api.delete_job(1)),
        ("identify", |api| api.identify(1, None, false)),
        ("identified", |api| api.identified(1)),
        ("skip_identify", |api| api.skip_identify(1)),
        ("provider_models", |api| {
            api.provider_models("ollama", None, None)
        }),
        ("decision_models", |api| {
            api.decision_models("ollama", "", "", "")
        }),
        ("openrouter_check", |api| api.open_router_check("")),
        ("openCodeCheck", |api| api.open_code_check("")),
        ("write", |api| api.write(1)),
        ("write_preview", |api| api.write_preview(1, true)),
        ("cancel_operation", |api| api.cancel_operation("key")),
        ("install_models", |api| api.install_models(None)),
        ("remove_pack", |api| api.remove_pack("vehicles")),
        ("remove_model_size", |api| {
            api.remove_model_size("spotter", "best")
        }),
        ("check_model_updates", Api::check_model_updates),
        ("install_model_update", |api| api.install_model_update("id")),
        ("models_status", Api::models_status),
        ("model_overrides", Api::model_overrides),
        ("decider_status", Api::decider_status),
        ("install_decider", Api::install_decider),
        ("save_settings", |api| api.save_settings(json!({}))),
        ("mark", |api| api.mark(1, json!({}))),
        ("edit_detection", |api| api.edit_detection(1, json!({}))),
        ("preview", |api| api.preview(1)),
        ("known", Api::known),
        ("export_known", Api::export_known),
        ("import_known", |api| api.import_known("")),
        ("seed_known", |api| api.seed_known(1)),
        ("folder_photos", |api| api.folder_photos("", true)),
        ("import_places", Api::import_places),
        ("import_entries", |api| api.import_entries("")),
        ("save_known", |api| api.save_known(json!({}))),
        ("delete_known", |api| api.delete_known("")),
        ("delete_all_known", Api::delete_all_known),
        ("rescore", |api| api.rescore(1)),
        ("rescan", |api| api.rescan(1)),
        ("pick_keepers", |api| api.pick_keepers(1)),
        ("focus_points", |api| api.focus_points(1)),
        ("redetect", |api| api.redetect(1)),
        ("composition", |api| api.composition(1)),
        ("collapse_copies", |api| api.collapse_copies(1)),
        ("restore_copies", |api| api.restore_copies(1)),
        ("taste_rank", |api| api.taste_rank(1, false)),
        ("group", |api| api.group(1)),
        ("regroup", |api| api.regroup(1)),
        ("recull", |api| api.recull(1, false, false)),
        ("reject_line", |api| api.reject_line(1)),
        ("rerun_stage", |api| {
            api.rerun_stage(1, "detect", false, None)
        }),
        ("stage_pause", |api| api.stage_pause(1, "read", None)),
        ("stage_skip", |api| api.stage_skip(1, "read")),
        ("stage_rerun", |api| api.stage_rerun(1, "read")),
        ("accept_type_suggestion", |api| {
            api.accept_type_suggestion(1, "motorsport")
        }),
        ("bulk_edit", |api| api.bulk_edit(&[1], json!({}))),
        ("rename_job", |api| api.rename_job(1, "label")),
        ("update_job_settings", |api| {
            api.update_job_settings(1, json!({}))
        }),
        ("preset_policy", |api| {
            api.preset_policy("motorsport", json!({}), None)
        }),
        ("set_feature", |api| api.set_feature(1, "feature", None)),
        ("summary", |api| api.summary(1)),
        ("shoot_stats", |api| api.shoot_stats(1)),
        ("global_stats", Api::global_stats),
        ("cover", |api| api.cover(1, false)),
        ("filling", |api| api.filling(1)),
        ("cache_info", Api::cache_info),
        ("cache_clear", |api| api.cache_clear(json!({}))),
        ("reset_identifications", |api| api.reset_identifications(1)),
        ("reset_detections", |api| api.reset_detections(1)),
        ("reset_ratings", |api| api.reset_ratings(1)),
        ("reset_album", |api| api.reset_album(1)),
        ("reset_all", Api::reset_all),
        ("ollama_models", |api| api.ollama_models(None)),
        ("watch_status", Api::watch_status),
        ("set_watch", |api| api.set_watch(json!({}))),
        ("bench_pick", Api::bench_pick),
        ("bench_run", |api| api.bench_run(json!([]), json!([]))),
        ("worker_limits", Api::worker_limits),
        ("describe_image", |api| api.describe_image("")),
        ("lightroom_export", |api| api.lightroom_export(1)),
        ("lightroom_pending", |api| api.lightroom_pending(None)),
        ("lightroom_import", |api| api.lightroom_import(1, None)),
        ("lightroom_requests", Api::lightroom_requests),
        ("lightroom_requests_ack", |api| {
            api.lightroom_requests_ack(&[])
        }),
        ("lightroom_plugin_status", Api::lightroom_plugin_status),
        ("install_lightroom_plugin", Api::install_lightroom_plugin),
        ("remove_lightroom_plugin", Api::remove_lightroom_plugin),
        ("programs", Api::programs),
        ("open_in_greycard", |api| api.open_in_greycard("")),
        ("presets_list", |api| api.presets_list(Some(1))),
        ("presets_import", |api| api.presets_import(&[], false)),
        ("presets_remove", |api| api.presets_remove("xmp:abc")),
        ("preset_apply", |api| {
            api.preset_apply(1, "xmp:abc", "lightroom", "keepers", &[], false, false)
        }),
        ("copy_picks", |api| api.copy_picks(1, "/picks", &[1])),
        ("choose_folder", |api| {
            api.choose_folder().map(|path| json!(path))
        }),
    ];

    /// The surface is complete and every action has exactly one bridge fn:
    /// the inventory names no command twice, and the mapping is neither
    /// missing one nor carrying an extra.
    #[test]
    fn every_frontend_command_maps_to_one_bridge_fn() {
        let mut mapped: Vec<&str> = BRIDGE.iter().map(|(name, _)| *name).collect();
        mapped.sort_unstable();
        let unique = {
            let mut names = mapped.clone();
            names.dedup();
            names
        };
        assert_eq!(unique, mapped, "a bridge fn is mapped twice");

        let mut inventory: Vec<&str> = INVENTORY.to_vec();
        inventory.sort_unstable();
        let unique = {
            let mut names = inventory.clone();
            names.dedup();
            names
        };
        assert_eq!(unique, inventory, "an action is listed twice");
        assert_eq!(mapped, inventory, "the bridge and the inventory differ");
    }
}
