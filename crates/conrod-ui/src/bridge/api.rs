//! Every call `frontend/src/lib/api.ts` made, one typed Rust function each,
//! with the same action strings and the same camelCase argument names.
//!
//! Replies are `Value` for now: the screens' lanes replace each one with the
//! struct they draw. The point here is the surface, complete and in one place,
//! so no screen ever spells an action string itself.
//!
//! The 13 actions the frontend called through raw `call()` (`rename_job`,
//! `rescan`, `group`, `rescore`, `regroup`, the four resets, `reset_all`,
//! `health`, `filling`, `seed_known`, and the `bulk_edit` behind
//! `acceptIdentifications`) are here too.

use std::sync::Arc;

use serde_json::{json, Map, Value};

use super::EngineApi;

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
        self.call("bulk_edit", json!({ "ids": ids, "reviewed": true }))
    }

    pub fn write(&self, job_id: i64, dry_run: bool) -> anyhow::Result<Value> {
        self.call("write", json!({ "jobId": job_id, "dryRun": dry_run }))
    }

    pub fn cancel_operation(&self, key: &str) -> anyhow::Result<Value> {
        self.call("cancel_operation", json!({ "key": key }))
    }

    pub fn filling(&self, job_id: i64) -> anyhow::Result<Value> {
        self.call("filling", json!({ "jobId": job_id }))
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

    pub fn set_include_people(&self, job_id: i64, value: bool) -> anyhow::Result<Value> {
        self.call(
            "set_include_people",
            json!({ "jobId": job_id, "value": value }),
        )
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

    // ---- the folder chooser (not an engine command) ---------------------

    /// The engine's own folder picker, exactly as the Tauri `choose_folder`
    /// command opened it.
    pub fn choose_folder(&self) -> anyhow::Result<Option<String>> {
        Ok(rfd::FileDialog::new()
            .set_title("Choose a photo folder")
            .pick_folder()
            .map(|path| path.to_string_lossy().into_owned()))
    }
}
