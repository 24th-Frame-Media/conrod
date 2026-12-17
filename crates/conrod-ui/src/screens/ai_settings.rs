//! The AI settings card (`--page ai-settings`, lane L52a).
//!
//! The plain view and the built-in model card, filled from the engine's own
//! answers: `bootstrap` for the settings draft and `models_status` for the
//! model rows, reader packs, sizes, updates and the install tracker. The words
//! and the decisions are conrod-view's (`ai_card`, `model_size`,
//! `model_updates`); this module is the controller: it loads, polls while an
//! install runs, sends the install commands, and puts the result on `AiState`.
//!
//! L52b adds the advanced services body beside the built-in card: the
//! sharing bar, the service cards (live model lists, Test checks, picks,
//! Thinking, add/remove), the Photo helpers' model lines and anchored
//! popup, and the two-local-model worker seats.
//!
//! Hosted in Settings > Photo reading, every edit here is mirrored into the
//! Settings page's draft (`SettingsState.value-set`, L36a), so the page's
//! save bar counts it and Save carries it; a load, save or discard on that
//! page adopts its map back here (`adopt_settings`).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use conrod_view::ai_card::{
    active_pack_id, add_service, brief_reason, builtin_row_id, builtin_row_states,
    builtin_vision_enabled, cards_from_draft, choice_line, choice_state, cost_line,
    decision_candidates, decision_flag, decision_meta, decision_services, download_all_ids,
    download_all_label, download_progress, helper_view, is_picked, local_judge_enabled,
    local_model_needs, model_line, moments_status, needs_line, online_choice, pack_actions,
    pack_needs_line, pack_reads, pack_state, packs_busy, patch_service, pc_choice, plain_size,
    pool_count, reader_options, reader_packs, remove_service, serving_for, set_builtin_vision,
    set_sharing, sharing_value, simple_controls, vision_candidates, vision_services,
    vram_notice, vram_words, BuiltinRowState, Card, CardOptions, DraftCard, HelperFacts,
    Install as HelperInstall, LiveModel, OnlineHelper, PackInstall, PcChoiceOptions, PcState,
    PoolContext, ServicePatch, Serving, ServingContext, VramFacts, VramWarn, ADD_ORDER,
    HELPERS, PACK_AUTO, PACK_SECTION, SERVICE_TYPES, SHARING, SHARING_HINT,
};
use conrod_view::decider::size_words;
use conrod_view::engine_text::engine_text_str;
use conrod_view::i18n::t;
use conrod_view::model_size::{
    auto_row, largest_need, other_size_to_remove, recommend_for_card, set_size,
    simple_size_options, size_choice, size_download_ids, size_option, size_row, size_state_word,
    size_to_install, SizeRowOptions, SIZES,
};
use conrod_view::model_updates::updates_view;
use conrod_view::surface::concurrency_view;
use conrod_view::types::{
    IdentifyVram, InstallInfo, ModelInfo, ModelSizeModel, ModelSizes, ModelUpdates, ModelsStatus,
    Settings,
};
use serde_json::{json, Value};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::{
    AiHelperRow, AiModelRow, AiPackRow, AiSeatRow, AiSizeRow, AiState, AiSvcRow, AiUpdateRow, App,
};

thread_local! {
    /// The page's controller: callbacks and timer ticks run on the window's
    /// thread, so the engine replies reach it through this one slot.
    static CTL: RefCell<Option<Rc<Ctl>>> = const { RefCell::new(None) };
}

fn with_ctl(work: impl FnOnce(&Rc<Ctl>)) {
    let ctl = CTL.with(|slot| slot.borrow().clone());
    if let Some(ctl) = ctl {
        work(&ctl);
    }
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as f64)
        .unwrap_or(0.0)
}

fn one(text: &str) -> String {
    t(text, None, None)
}

fn with(text: &str, key: &str, value: impl Into<String>) -> String {
    t(text, Some(&[(key, value.into())]), None)
}

// ── the controller ─────────────────────────────────────────────────

/// The card's live state: the draft settings, the engine's last models_status
/// and the installs this page asked for.
#[derive(Default)]
struct Session {
    draft: Settings,
    rows: Vec<ModelInfo>,
    packs: Vec<ModelInfo>,
    catalogue: Vec<ModelInfo>,
    queue: Vec<String>,
    install: Option<InstallInfo>,
    updates: Option<ModelUpdates>,
    sizes: Option<ModelSizes>,
    identify_vram: Option<IdentifyVram>,
    /// The built-in card row whose Download was pressed (its engine id).
    downloading: Option<String>,
    dl_error: HashMap<String, String>,
    pack_dl: Option<String>,
    pack_error: HashMap<String, String>,
    size_dl: Option<String>,
    update_pending: Option<String>,
    confirm_del: Option<String>,
    // ── the services (L52b) ────────────────────────────────────
    /// The engine's live model lists per service card key.
    model_lists: HashMap<String, CardModels>,
    /// The lists key the last fetch started from (cards + refresh nonce).
    lists_key: String,
    refresh_nonce: u32,
    /// A card's Test state: "testing", "ok" or "fail".
    testing: HashMap<String, String>,
    test_error: HashMap<String, String>,
    tested: HashMap<String, bool>,
    open_popup: Option<String>,
    /// The add / edit dialog, while it is open.
    dialog: Option<Dialog>,
    /// QA seed for a snapshot (`--state services-0`, `services-3`): the page
    /// with none, or several, services. Applied over the loaded draft.
    qa_services: Option<&'static str>,
    /// QA seed (`--state dialog-add`, `dialog-filled`, `dialog-edit`): the
    /// dialog already open.
    qa_dialog: Option<&'static str>,
    /// QA seed (`qa-services-local`): both models local, so the worker
    /// seats show in a snapshot. Applied over the loaded draft.
    qa_local: bool,
    /// QA seed (`installed`, React's `&aidl=installed`): both built-in
    /// models downloaded, so the card opens on the Use-this-PC switch and
    /// the updates block as the React baseline capture does.
    qa_installed: bool,
}

/// What the add / edit dialog holds while it is open.
struct Dialog {
    /// The service card the dialog is working on; none until a provider is
    /// picked.
    key: Option<String>,
    edit: bool,
    /// The two service lists as they were when it opened: Cancel puts them back.
    before: conrod_view::ai_card::ServiceLists,
    /// Add was pressed on an untested service; the Test it started decides
    /// whether the dialog closes.
    adding: bool,
    /// A test failed once; the next Add goes through anyway.
    force: bool,
}

/// One service card's live lists from the engine: the provider's models and,
/// for OpenCode/OpenRouter, the decision model's own list.
#[derive(Default, Clone)]
struct CardModels {
    live: Vec<LiveModel>,
    decision_live: Vec<LiveModel>,
    engine_free_text: bool,
}

impl Session {
    fn set(&mut self, key: &str, value: Value) {
        self.draft.insert(key.to_string(), value);
    }

    fn bool_key(&self, key: &str, fallback: bool) -> bool {
        self.draft
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(fallback)
    }

    fn pack_rows(&self) -> Vec<Value> {
        self.catalogue
            .iter()
            .filter_map(|row| serde_json::to_value(row).ok())
            .collect()
    }

    fn row_values(&self) -> Vec<Value> {
        self.rows
            .iter()
            .filter_map(|row| serde_json::to_value(row).ok())
            .collect()
    }

    fn engine_row(&self, card_id: &str) -> Option<&ModelInfo> {
        let want = builtin_row_id(card_id);
        self.rows.iter().find(|row| row.id.as_deref() == Some(want))
    }

    fn builtin(&self) -> Vec<(&'static str, BuiltinRowState)> {
        let values = self.row_values();
        builtin_row_states(
            &values,
            self.bool_key("use_decider", false),
            builtin_vision_enabled(&self.draft),
        )
    }

    fn builtin_state(&self, card_id: &str) -> BuiltinRowState {
        self.builtin()
            .into_iter()
            .find(|(id, _)| *id == card_id)
            .map(|(_, state)| state)
            .unwrap_or(BuiltinRowState {
                available: true,
                ..BuiltinRowState::default()
            })
    }

    fn install_active(&self) -> bool {
        self.install
            .as_ref()
            .is_some_and(|install| install.error.as_deref().unwrap_or("").is_empty())
    }

    fn pack_install(&self) -> Option<PackInstall> {
        self.install.as_ref().map(|install| PackInstall {
            id: Some(install.id.clone()),
            done: install.done as f64,
            total: install.total as f64,
            error: install.error.clone(),
        })
    }

    /// The install id a card row downloads under.
    fn install_id(&self, card_id: &str) -> String {
        builtin_row_id(card_id).to_string()
    }

    fn pc_running(&self) -> bool {
        let card = "conrod-spotter-2b";
        self.downloading.as_deref() == Some(card)
            || (self.install.as_ref().is_some_and(|install| {
                install.id == self.install_id(card)
                    && install.error.as_deref().unwrap_or("").is_empty()
            }))
    }

    fn pc_progress(&self) -> Option<conrod_view::ai_card::DownloadProgress> {
        let install = self.install.as_ref()?;
        if install.id != self.install_id("conrod-spotter-2b") {
            return None;
        }
        Some(download_progress(install.done as f64, install.total as f64))
    }

    fn after_status(&mut self) -> bool {
        // A finished install ends its pending row; a failure keeps the engine's
        // reason on the row.
        if let Some(card) = self.downloading.clone() {
            let state = self.builtin_state(&card);
            if state.downloaded {
                self.downloading = None;
                self.dl_error.remove(&card);
            } else if let Some(install) = &self.install {
                if install.id == self.install_id(&card) {
                    if let Some(error) = install.error.as_deref().filter(|e| !e.is_empty()) {
                        self.dl_error.insert(card, brief_reason(error));
                        self.downloading = None;
                    }
                }
            }
        }
        if let Some(id) = self.pack_dl.clone() {
            let done = self
                .catalogue
                .iter()
                .any(|row| row.id.as_deref() == Some(id.as_str()) && row.downloaded == Some(true));
            if done {
                self.pack_dl = None;
                self.pack_error.remove(&id);
            } else if let Some(install) = &self.install {
                if install.id == id {
                    if let Some(error) = install.error.as_deref().filter(|e| !e.is_empty()) {
                        self.pack_error.insert(id, brief_reason(error));
                        self.pack_dl = None;
                    }
                }
            }
        }
        if let Some(id) = self.size_dl.clone() {
            let mut parts = id.split(':');
            let _ = parts.next();
            let model = parts.next().unwrap_or("");
            let size = parts.next().unwrap_or("");
            let done = self
                .sizes
                .as_ref()
                .map(|sizes| match model {
                    "spotter" => &sizes.spotter,
                    _ => &sizes.decider,
                })
                .and_then(|model| size_option(Some(model), size))
                .is_some_and(|option| option.installed);
            if done {
                self.size_dl = None;
            }
        }
        if let Some(id) = self.update_pending.clone() {
            let listed = self
                .updates
                .as_ref()
                .is_some_and(|updates| updates.updates.iter().any(|update| update.id == id));
            let installing = self
                .install
                .as_ref()
                .is_some_and(|install| install.id.starts_with("update:"));
            if !listed && !installing {
                self.update_pending = None;
            }
        }
        let busy = self.install_active()
            || !self.queue.is_empty()
            || self
                .updates
                .as_ref()
                .is_some_and(|updates| updates.checking)
            || self.downloading.is_some()
            || self.pack_dl.is_some()
            || self.size_dl.is_some()
            || self.update_pending.is_some();
        !busy
    }
}

struct Ctl {
    app: slint::Weak<App>,
    exec: Option<Exec>,
    session: RefCell<Session>,
    timer: RefCell<slint::Timer>,
    test_timer: RefCell<slint::Timer>,
}

impl Ctl {
    fn start_poll(&self) {
        self.timer.borrow().start(
            slint::TimerMode::Repeated,
            Duration::from_millis(1000),
            || with_ctl(refresh),
        );
    }

    fn stop_poll(&self) {
        self.timer.borrow().stop();
    }

    /// A finished Test verdict (Ready / Try again) reverts to Test after
    /// React's 3.2 s, so the button never stays a stale answer.
    fn start_test_revert(&self) {
        self.test_timer.borrow().start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(3200),
            || {
                with_ctl(|ctl| {
                    ctl.session
                        .borrow_mut()
                        .testing
                        .retain(|_, state| state == "testing");
                    ctl.show();
                })
            },
        );
    }

    fn show(&self) {
        if let Some(app) = self.app.upgrade() {
            fill(&app, &self.session.borrow());
        }
    }

    /// One draft edit, mirrored into the Settings page's draft (L36a): the
    /// card lives inside Settings > Photo reading, so its writes belong to
    /// the page's save bar, not to a draft only this card remembers.
    fn settings_set(&self, key: &str, value: Value) {
        self.session.borrow_mut().set(key, value.clone());
        if let Some(app) = self.app.upgrade() {
            if let Ok(text) = serde_json::to_string(&value) {
                app.global::<crate::SettingsState>()
                    .invoke_value_set(key.into(), text.into());
            }
        }
    }
}

/// One draft value the Settings page changed (a stage switch in Workflow,
/// say): the card's own draft takes it, so its Photo helpers never show a
/// setting the page has already moved. A page with no card installed is a
/// quiet no-op.
pub fn mirror_value(app: &App, key: &str, value: Value) {
    if !matches!(
        key,
        "identify_ocr" | "identify_decision" | "use_vlm" | "read_plates" | "read_numbers"
            | "read_text"
    ) {
        return;
    }
    with_ctl(|ctl| {
        ctl.session.borrow_mut().set(key, value);
        fill(app, &ctl.session.borrow());
    });
}

/// Adopt a settings map the Settings page loaded, saved or discarded back
/// to (L36a): the map the save bar settled on is the card's draft again.
/// No controller installed (the AI demo's own tests) is a quiet no-op.
pub fn adopt_settings(app: &App, value: &Value) {
    let settings = value.get("settings").unwrap_or(value);
    let Ok(draft) = serde_json::from_value::<Settings>(settings.clone()) else {
        return;
    };
    with_ctl(|ctl| {
        ctl.session.borrow_mut().draft = draft;
        fill(app, &ctl.session.borrow());
    });
}

// ── entry point ────────────────────────────────────────────────────

/// Wire the page and, when the engine is open, load the card's real data.
/// With no engine the page still draws its defaults (the tests use that).
pub fn install(app: &App, engine: Option<Arc<dyn EngineApi>>, state: Option<&str>) {
    let session = Session {
        open_popup: if state == Some("popup") {
            Some("plates".into())
        } else {
            None
        },
        qa_services: match state {
            Some("services-0") => Some("none"),
            Some("services-3") => Some("three"),
            Some("qa-services-local") => None,
            _ => None,
        },
        qa_dialog: match state {
            Some("dialog-add") => Some("add"),
            Some("dialog-filled") => Some("filled"),
            Some("dialog-edit") => Some("edit"),
            _ => None,
        },
        qa_local: state == Some("qa-services-local"),
        qa_installed: state == Some("installed"),
        ..Session::default()
    };
    let ctl = Rc::new(Ctl {
        app: app.as_weak(),
        exec: engine.map(Exec::new),
        session: RefCell::new(session),
        timer: RefCell::new(slint::Timer::default()),
        test_timer: RefCell::new(slint::Timer::default()),
    });
    CTL.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));
    wire(&ctl);
    ctl.show();
    if ctl.exec.is_some() {
        load(&ctl);
    }
}

fn wire(ctl: &Rc<Ctl>) {
    let Some(app) = ctl.app.upgrade() else {
        return;
    };
    let state = app.global::<AiState>();

    {
        let ctl = ctl.clone();
        state.on_size_chosen(move |size| {
            ctl.settings_set("model_size", set_size(&size)["model_size"].clone());
            ctl.show();
        });
    }
    {
        let ctl = ctl.clone();
        state.on_pc_switch(move |on| {
            let services = set_builtin_vision(&ctl.session.borrow().draft, on);
            ctl.settings_set("vlm_services", Value::Array(services));
            ctl.show();
        });
    }
    {
        let ctl = ctl.clone();
        state.on_model_switch(move |id, on| {
            if id == "conrod-spotter-2b" {
                let services = set_builtin_vision(&ctl.session.borrow().draft, on);
                ctl.settings_set("vlm_services", Value::Array(services));
            } else {
                ctl.settings_set("use_decider", json!(on));
            }
            ctl.show();
        });
    }
    {
        let ctl = ctl.clone();
        state.on_pc_download(move || {
            let ids = ctl.session.borrow().pc_download_ids().unwrap_or_default();
            if ids.is_empty() {
                return;
            }
            run_install(&ctl, ids, move |ctl| {
                ctl.session.borrow_mut().downloading = Some("conrod-spotter-2b".into());
            });
        });
    }
    {
        let ctl = ctl.clone();
        state.on_model_download(move |card| {
            let card = card.to_string();
            let decider = card == "conrod-decider-local";
            let ids = ctl.session.borrow().model_download_ids(&card);
            if decider {
                run_command(&ctl, "install_decider", json!({}));
            } else if !ids.is_empty() {
                run_install(&ctl, ids, |_| {});
            }
            ctl.session.borrow_mut().downloading = Some(card);
            ctl.show();
        });
    }
    {
        let ctl = ctl.clone();
        state.on_size_action(move |card, size| {
            let card = card.to_string();
            let size = size.to_string();
            let model = if card == "spotter" {
                "spotter"
            } else {
                "decider"
            };
            let option = ctl
                .session
                .borrow()
                .sizes
                .as_ref()
                .map(|sizes| {
                    if model == "spotter" {
                        &sizes.spotter
                    } else {
                        &sizes.decider
                    }
                })
                .and_then(|model| size_option(Some(model), &size))
                .cloned();
            let ids = size_download_ids(model, option.as_ref());
            if ids.is_empty() {
                // "Use": the radio is the choice.
                ctl.settings_set("model_size", set_size(&size)["model_size"].clone());
                ctl.show();
                return;
            }
            {
                ctl.settings_set("model_size", set_size(&size)["model_size"].clone());
                ctl.session.borrow_mut().size_dl = ids.first().cloned();
            }
            run_install(&ctl, ids, |_| {});
            ctl.show();
        });
    }
    {
        let ctl = ctl.clone();
        state.on_size_remove(move |card, size| {
            let model = if card == "spotter" {
                "spotter"
            } else {
                "decider"
            };
            run_command(
                &ctl,
                "remove_model_size",
                json!({ "model": model, "size": size.to_string() }),
            );
        });
    }
    {
        let ctl = ctl.clone();
        state.on_reader_picked(move |index| {
            let options = reader_options(&ctl.session.borrow().pack_rows());
            let Some(option) = options.get(index.max(0) as usize) else {
                return;
            };
            let id = option.id.clone();
            ctl.settings_set("vlm_pack", json!(id));
            ctl.show();
        });
    }
    {
        let ctl = ctl.clone();
        state.on_pack_action(move |row_id, action| {
            let row_id = row_id.to_string();
            let action = action.to_string();
            if action == "remove" {
                let pack = ctl
                    .session
                    .borrow()
                    .catalogue
                    .iter()
                    .find(|row| row.id.as_deref() == Some(row_id.as_str()))
                    .and_then(|row| row.pack.clone());
                if let Some(pack) = pack {
                    ctl.session.borrow_mut().confirm_del = None;
                    run_command(&ctl, "remove_pack", json!({ "pack": pack }));
                }
                return;
            }
            if action == "use" {
                let pack = ctl
                    .session
                    .borrow()
                    .catalogue
                    .iter()
                    .find(|row| row.id.as_deref() == Some(row_id.as_str()))
                    .and_then(|row| row.pack.clone());
                if let Some(pack) = pack {
                    ctl.settings_set("vlm_pack", json!(pack));
                }
                ctl.show();
                return;
            }
            // download / retry
            ctl.session.borrow_mut().pack_dl = Some(row_id.clone());
            run_install(&ctl, vec![row_id], |_| {});
            ctl.show();
        });
    }
    {
        let ctl = ctl.clone();
        state.on_pack_confirm(move |row_id| {
            let mut session = ctl.session.borrow_mut();
            let key = row_id.to_string();
            session.confirm_del = if session.confirm_del.as_deref() == Some(key.as_str()) {
                None
            } else {
                Some(key)
            };
            drop(session);
            ctl.show();
        });
    }
    {
        let ctl = ctl.clone();
        state.on_download_all(move || {
            let ids = download_all_ids(&ctl.session.borrow().pack_rows());
            if ids.is_empty() {
                return;
            }
            run_install(&ctl, ids, |_| {});
        });
    }
    {
        let ctl = ctl.clone();
        state.on_check_updates(move || {
            {
                let mut session = ctl.session.borrow_mut();
                if let Some(updates) = session.updates.as_mut() {
                    updates.checking = true;
                }
            }
            run_command(&ctl, "check_model_updates", json!({}));
            ctl.start_poll();
            ctl.show();
        });
    }
    {
        let ctl = ctl.clone();
        state.on_install_update(move |id| {
            let id = id.to_string();
            ctl.session.borrow_mut().update_pending = Some(id.clone());
            run_command(&ctl, "install_model_update", json!({ "id": id }));
            ctl.start_poll();
            ctl.show();
        });
    }
    {
        let ctl = ctl.clone();
        state.on_auto_toggled(move |on| {
            ctl.settings_set("check_model_updates", json!(on));
            ctl.show();
        });
    }
    {
        let ctl = ctl.clone();
        state.on_helper_switch(move |id, on| {
            let keys: Vec<&'static str> = simple_controls(id.as_str())
                .iter()
                .map(|control| control.key)
                .collect();
            for key in keys {
                ctl.settings_set(key, json!(on));
            }
            // Turning a reader helper on also puts the OCR stage back on, so
            // the switch never sits on while the stage that runs it is off.
            let ocr_off = ctl
                .session
                .borrow()
                .draft
                .get("identify_ocr")
                .and_then(Value::as_bool)
                == Some(false);
            if on && ocr_off && matches!(id.as_str(), "plates" | "race-numbers") {
                ctl.settings_set("identify_ocr", json!(true));
            }
            ctl.show();
        });
    }
    {
        let ctl = ctl.clone();
        state.on_helper_action(move |id, kind| match kind.as_str() {
            "download" | "retry" => {
                if id == "reads-cars" {
                    let ids = ctl.session.borrow().model_download_ids("conrod-spotter-2b");
                    if !ids.is_empty() {
                        run_install(&ctl, ids, |_| {});
                    }
                } else {
                    run_install(&ctl, Vec::new(), |_| {});
                }
            }
            "use-pc" => {
                let services = set_builtin_vision(&ctl.session.borrow().draft, true);
                ctl.settings_set("vlm_services", Value::Array(services));
                ctl.show();
            }
            _ => open_dialog(&ctl, None),
        });
    }
    // ── advanced services (L52b) ────────────────────────────────────
    {
        let ctl = ctl.clone();
        state.on_sharing_picked(move |option| {
            let mut session = ctl.session.borrow_mut();
            let patch = set_sharing(Some(option.as_str()));
            session.set("vlm_strategy", json!(patch.vlm_strategy));
            session.set("moments_strategy", json!(patch.moments_strategy));
            drop(session);
            ctl.show();
        });
    }
    {
        let ctl = ctl.clone();
        state.on_service_key_edited(move |key, words| {
            let before = presence_key(&ctl.session.borrow());
            patch_service_card(
                &ctl,
                key.as_str(),
                ServicePatch {
                    api_key: Some(words.as_str()),
                    ..ServicePatch::default()
                },
            );
            // A key appearing (or clearing) changes what the engine will
            // list, as React's list key does; a keystroke within one does not.
            if presence_key(&ctl.session.borrow()) != before {
                fetch_lists(&ctl);
            }
        });
    }
    {
        let ctl = ctl.clone();
        state.on_service_host_edited(move |key, words| {
            patch_service_card(
                &ctl,
                key.as_str(),
                ServicePatch {
                    host: Some(words.as_str()),
                    ..ServicePatch::default()
                },
            );
        });
    }
    {
        let ctl = ctl.clone();
        state.on_service_field_accepted(move |_key| {
            fetch_lists(&ctl);
        });
    }
    {
        let ctl = ctl.clone();
        state.on_service_pick_index(move |key, role, index| {
            let picked = {
                let session = ctl.session.borrow();
                let cards = cards_from_draft(&session.draft);
                cards
                    .iter()
                    .find(|card| card.key == key.as_str())
                    .and_then(|card| {
                        pick_view(&session, card, role.as_str())
                            .ids
                            .get(index.max(0) as usize)
                            .cloned()
                    })
            };
            let Some(picked) = picked else { return };
            let patch = if role.as_str() == "vision" {
                ServicePatch {
                    vision_sel: Some(picked.as_str()),
                    ..ServicePatch::default()
                }
            } else {
                ServicePatch {
                    decision_sel: Some(picked.as_str()),
                    ..ServicePatch::default()
                }
            };
            patch_service_card(&ctl, key.as_str(), patch);
        });
    }
    {
        let ctl = ctl.clone();
        state.on_service_free_edited(move |key, role, words| {
            let value = if words.trim().is_empty() {
                "none".to_string()
            } else {
                words.to_string()
            };
            let patch = if role.as_str() == "vision" {
                ServicePatch {
                    vision_sel: Some(value.as_str()),
                    ..ServicePatch::default()
                }
            } else {
                ServicePatch {
                    decision_sel: Some(value.as_str()),
                    ..ServicePatch::default()
                }
            };
            patch_service_card(&ctl, key.as_str(), patch);
        });
    }
    {
        let ctl = ctl.clone();
        state.on_service_enabled(move |key, on| {
            patch_service_card(
                &ctl,
                key.as_str(),
                ServicePatch {
                    enabled: Some(on),
                    ..ServicePatch::default()
                },
            );
        });
    }
    {
        let ctl = ctl.clone();
        state.on_service_thinking(move |key, on| {
            patch_service_card(
                &ctl,
                key.as_str(),
                ServicePatch {
                    reasoning: Some(on),
                    ..ServicePatch::default()
                },
            );
        });
    }
    {
        let ctl = ctl.clone();
        state.on_service_remove(move |key| {
            {
                let mut session = ctl.session.borrow_mut();
                let lists = remove_service(&session.draft, key.as_str());
                apply_service_lists(&mut session, lists);
                session.model_lists.remove(key.as_str());
                session.testing.remove(key.as_str());
                session.test_error.remove(key.as_str());
                session.tested.remove(key.as_str());
            }
            ctl.show();
        });
    }
    {
        let ctl = ctl.clone();
        state.on_service_test(move |key| {
            test_service(&ctl, key.as_str());
        });
    }
    {
        let ctl = ctl.clone();
        state.on_dialog_open_add(move || open_dialog(&ctl, None));
    }
    {
        let ctl = ctl.clone();
        state.on_dialog_open_edit(move |key| open_dialog(&ctl, Some(key.to_string())));
    }
    {
        let ctl = ctl.clone();
        state.on_dialog_provider(move |index| dialog_provider(&ctl, index));
    }
    {
        let ctl = ctl.clone();
        state.on_dialog_confirm(move || dialog_confirm(&ctl));
    }
    {
        let ctl = ctl.clone();
        state.on_dialog_dismissed(move || dialog_dismissed(&ctl));
    }
    {
        let ctl = ctl.clone();
        state.on_helper_more(move |id| {
            let mut session = ctl.session.borrow_mut();
            session.open_popup = if session.open_popup.as_deref() == Some(id.as_str()) {
                None
            } else {
                Some(id.to_string())
            };
            drop(session);
            ctl.show();
        });
    }
    {
        let ctl = ctl.clone();
        state.on_escape_pressed(move || {
            let mut session = ctl.session.borrow_mut();
            session.open_popup = None;
            drop(session);
            ctl.show();
        });
    }
    {
        let ctl = ctl.clone();
        state.on_seat_changed(move |key, value| {
            let seats = (value.round() as i64).clamp(1, 16);
            ctl.session.borrow_mut().set(key.as_str(), json!(seats));
            ctl.show();
        });
    }
}

impl Session {
    /// The ids the PC card's Download sends: the chosen Spotter size when the
    /// engine has sizes, else the manifest's own assets.
    fn pc_download_ids(&self) -> Option<Vec<String>> {
        let card = "conrod-spotter-2b";
        if let Some(sizes) = &self.sizes {
            let choice = size_choice(Some(&self.draft));
            let size = size_to_install(
                choice,
                Some(&sizes.spotter),
                sizes.free_bytes.map(|b| b as f64),
            )?;
            let ids = size_download_ids("spotter", size_option(Some(&sizes.spotter), size));
            if !ids.is_empty() {
                return Some(ids);
            }
        }
        let row = self.engine_row(card)?;
        Some(row.assets.clone())
    }

    fn model_download_ids(&self, card: &str) -> Vec<String> {
        if card == "conrod-decider-local" {
            return Vec::new();
        }
        if let Some(sizes) = &self.sizes {
            let choice = size_choice(Some(&self.draft));
            if let Some(size) = size_to_install(
                choice,
                Some(&sizes.spotter),
                sizes.free_bytes.map(|b| b as f64),
            ) {
                let ids = size_download_ids("spotter", size_option(Some(&sizes.spotter), size));
                if !ids.is_empty() {
                    return ids;
                }
            }
        }
        self.engine_row(card)
            .map(|row| row.assets.clone())
            .unwrap_or_default()
    }
}

// ── advanced services engine calls (L52b) ──────────────────────────

fn presence_key(session: &Session) -> String {
    cards_from_draft(&session.draft)
        .iter()
        .map(|card| {
            format!(
                "{}|{}|{}",
                card.key,
                card.service_type,
                card.api_key.is_empty()
            )
        })
        .collect::<Vec<_>>()
        .join(";")
}

fn lists_key_for(cards: &[DraftCard], nonce: u32) -> String {
    format!(
        "{nonce}::{}",
        cards
            .iter()
            .map(|card| format!(
                "{}|{}|{}|{}",
                card.key,
                card.service_type,
                card.api_key.is_empty(),
                if card.service_type == "ollama" {
                    card.host.clone()
                } else {
                    String::new()
                }
            ))
            .collect::<Vec<_>>()
            .join(";")
    )
}

fn apply_service_lists(session: &mut Session, lists: conrod_view::ai_card::ServiceLists) {
    session.set("vlm_services", Value::Array(lists.vlm_services));
    session.set("moments_services", Value::Array(lists.moments_services));
}

fn patch_service_card(ctl: &Rc<Ctl>, key: &str, patch: ServicePatch<'_>) {
    {
        let mut session = ctl.session.borrow_mut();
        let lists = patch_service(&session.draft, key, patch);
        apply_service_lists(&mut session, lists);
    }
    ctl.show();
}

fn parse_live_models(value: &Value) -> Vec<LiveModel> {
    let Some(rows) = value.get("models").and_then(Value::as_array) else {
        return Vec::new();
    };
    let text = |row: &Value, key: &str| row.get(key).and_then(Value::as_str).map(str::to_string);
    let flag = |row: &Value, key: &str| row.get(key).and_then(Value::as_bool);
    rows.iter()
        .map(|row| LiveModel {
            id: text(row, "id"),
            name: text(row, "name"),
            model: text(row, "model"),
            image: flag(row, "image"),
            unverified: flag(row, "unverified"),
            vision: flag(row, "vision"),
        })
        .collect()
}

/// List every card's live models from the engine, as React's mount effect
/// does: Ollama by host, the rest by provider + key, plus the decision
/// enumeration for OpenCode/OpenRouter. A failed list leaves the card on
/// conrod-view's known-model fallback.
fn fetch_lists(ctl: &Rc<Ctl>) {
    let (Some(_exec), Some(_app)) = (ctl.exec.as_ref(), ctl.app.upgrade()) else {
        return;
    };
    let key = {
        let session = ctl.session.borrow();
        lists_key_for(&cards_from_draft(&session.draft), session.refresh_nonce)
    };
    if ctl.session.borrow().lists_key == key {
        return;
    }
    ctl.session.borrow_mut().lists_key = key;
    let cards = cards_from_draft(&ctl.session.borrow().draft);
    for card in &cards {
        fetch_card(ctl, card);
    }
}

fn fetch_card(ctl: &Rc<Ctl>, card: &DraftCard) {
    let (Some(exec), Some(app)) = (ctl.exec.as_ref(), ctl.app.upgrade()) else {
        return;
    };
    let key = card.key.clone();
    if card.service_type == "ollama" {
        let host = card.host.clone();
        exec.call(
            &app,
            "ollama_models",
            json!({ "host": host }),
            move |_app, result| {
                with_ctl(|ctl| {
                    if let Ok(value) = result {
                        let live = parse_live_models(&value);
                        ctl.session.borrow_mut().model_lists.insert(
                            key,
                            CardModels {
                                live,
                                ..CardModels::default()
                            },
                        );
                    }
                    ctl.show();
                });
            },
        );
        return;
    }
    let ty = card.service_type.clone();
    let api_key = card.api_key.clone();
    let wants_decision = SERVICE_TYPES
        .iter()
        .find(|def| def.id == ty)
        .is_some_and(|def| def.decisions)
        && (ty == "opencode" || ty == "openrouter");
    let ty2 = ty.clone();
    let key2 = key.clone();
    let api2 = api_key.clone();
    exec.call(
        &app,
        "provider_models",
        json!({ "provider": ty, "host": "", "apiKey": api_key }),
        move |_app, result| {
            let live = result.as_ref().map(parse_live_models).unwrap_or_default();
            if wants_decision {
                with_ctl(|ctl| {
                    let (Some(exec), Some(app)) = (ctl.exec.as_ref(), ctl.app.upgrade()) else {
                        return;
                    };
                    let ty3 = ty2.clone();
                    let key3 = key2.clone();
                    let api3 = api2.clone();
                    let live_inner = live.clone();
                    exec.call(
                        &app,
                        "decision_models",
                        json!({ "provider": ty3, "host": "", "apiKey": api3, "model": "" }),
                        move |_app, result| {
                            with_ctl(|ctl| {
                                let (decision_live, engine_free_text) = match &result {
                                    Ok(value) => (
                                        parse_live_models(value),
                                        value
                                            .get("freeText")
                                            .and_then(Value::as_bool)
                                            .unwrap_or(false),
                                    ),
                                    Err(_) => (Vec::new(), false),
                                };
                                ctl.session.borrow_mut().model_lists.insert(
                                    key3,
                                    CardModels {
                                        live: live_inner,
                                        decision_live,
                                        engine_free_text,
                                    },
                                );
                                ctl.show();
                            });
                        },
                    );
                });
            } else {
                with_ctl(|ctl| {
                    ctl.session.borrow_mut().model_lists.insert(
                        key2,
                        CardModels {
                            live,
                            ..CardModels::default()
                        },
                    );
                    ctl.show();
                });
            }
        },
    );
}

/// The outcome of one Test check, on the session: the button's verdict, the
/// tested flag the pool counts on, and the inline reason on failure.
fn apply_test_outcome(
    session: &mut Session,
    key: &str,
    outcome: conrod_view::ai_card::CheckOutcome,
) {
    if outcome.ready {
        session.testing.insert(key.to_string(), "ok".into());
        session.tested.insert(key.to_string(), true);
        session.test_error.remove(key);
        session.refresh_nonce += 1;
    } else {
        session.testing.insert(key.to_string(), "fail".into());
        session.tested.insert(key.to_string(), false);
        session.test_error.insert(key.to_string(), outcome.reason);
    }
}

/// Run one card's real engine check: Ollama lists its host, OpenRouter and
/// OpenCode have their own checks, the rest list through provider_models.
fn test_service(ctl: &Rc<Ctl>, key: &str) {
    let card = {
        let session = ctl.session.borrow();
        cards_from_draft(&session.draft)
            .into_iter()
            .find(|card| card.key == key)
    };
    let Some(card) = card else { return };
    {
        let mut session = ctl.session.borrow_mut();
        session.testing.insert(key.to_string(), "testing".into());
        session.test_error.remove(key);
    }
    ctl.show();
    let (action, args) = match card.service_type.as_str() {
        "ollama" => (
            "ollama_models".to_string(),
            json!({ "host": card.host.clone() }),
        ),
        "openrouter" => (
            "openrouter_check".to_string(),
            json!({ "key": card.api_key.clone() }),
        ),
        "opencode" => (
            "openCodeCheck".to_string(),
            json!({ "key": card.api_key.clone() }),
        ),
        other => (
            "provider_models".to_string(),
            json!({ "provider": other, "host": "", "apiKey": card.api_key.clone() }),
        ),
    };
    let (Some(exec), Some(app)) = (ctl.exec.as_ref(), ctl.app.upgrade()) else {
        return;
    };
    let key_owned = key.to_string();
    exec.call(&app, action, args, move |_app, result| {
        with_ctl(|ctl| {
            let outcome = match &result {
                Ok(value) => conrod_view::ai_card::check_outcome(Some(value), None),
                Err(error) => conrod_view::ai_card::check_outcome(None, Some(&error.to_string())),
            };
            let ready = outcome.ready;
            apply_test_outcome(&mut ctl.session.borrow_mut(), &key_owned, outcome);
            if ready {
                fetch_lists(&ctl);
            }
            // An Add that was waiting on this test: a pass closes the dialog,
            // a failure leaves it up with the reason, and the next Add is
            // the person's answer.
            let adding = {
                let mut session = ctl.session.borrow_mut();
                match session.dialog.as_mut() {
                    Some(dialog) if dialog.adding && dialog.key.as_deref() == Some(&key_owned) => {
                        dialog.adding = false;
                        if !ready {
                            dialog.force = true;
                        }
                        true
                    }
                    _ => false,
                }
            };
            ctl.start_test_revert();
            if adding && ready {
                dialog_commit(&ctl);
            } else {
                ctl.show();
            }
        });
    });
}

/// What one Vision/Decisions pick shows: the select's options and current
/// row, the free-text field's words, or the disabled placeholder.
#[derive(Default)]
struct PickView {
    mode: &'static str,
    ids: Vec<String>,
    labels: Vec<String>,
    current: i32,
    free_text: String,
    meta: String,
}

fn select_build(sel: &str, candidates: &[(String, String)]) -> (Vec<String>, Vec<String>, i32) {
    let mut ids = vec!["none".to_string()];
    let mut labels = vec![one("None")];
    if is_picked(Some(sel)) && !candidates.iter().any(|(id, _)| id == sel) {
        // A saved model the list does not carry stays visible and in use.
        ids.push(sel.to_string());
        labels.push(with("{model} (not in the list)", "model", sel));
    }
    for (id, label) in candidates {
        ids.push(id.clone());
        labels.push(label.clone());
    }
    let current = ids.iter().position(|id| id == sel).unwrap_or(0) as i32;
    (ids, labels, current)
}

fn pick_view(session: &Session, card: &DraftCard, role: &str) -> PickView {
    let empty = CardModels::default();
    let models = session.model_lists.get(&card.key).unwrap_or(&empty);
    if role == "vision" {
        let candidates = vision_candidates(&card.service_type, &models.live);
        if candidates.is_empty() {
            let placeholder = if card.service_type == "ollama" {
                one("Test the host to list its models")
            } else {
                one("None offered")
            };
            return PickView {
                mode: "disabled",
                ids: vec![placeholder.clone()],
                labels: vec![placeholder.clone()],
                current: 0,
                ..PickView::default()
            };
        }
        let pairs: Vec<(String, String)> = candidates
            .iter()
            .map(|candidate| (candidate.id.clone(), candidate.id.clone()))
            .collect();
        let (ids, labels, current) = select_build(&card.vision_sel, &pairs);
        return PickView {
            mode: "select",
            ids,
            labels,
            current,
            ..PickView::default()
        };
    }
    let candidates = decision_candidates(
        &card.service_type,
        &models.live,
        &models.decision_live,
        models.engine_free_text,
    );
    if candidates.free_text || candidates.models.is_empty() {
        return PickView {
            mode: "free",
            free_text: if is_picked(Some(&card.decision_sel)) {
                card.decision_sel.clone()
            } else {
                String::new()
            },
            ..PickView::default()
        };
    }
    let pairs: Vec<(String, String)> = candidates
        .models
        .iter()
        .map(|candidate| {
            (
                candidate.id.clone(),
                format!("{}{}", candidate.id, decision_flag(Some(candidate))),
            )
        })
        .collect();
    let (ids, labels, current) = select_build(&card.decision_sel, &pairs);
    let meta = candidates
        .models
        .iter()
        .find(|candidate| candidate.id == card.decision_sel)
        .map(|candidate| decision_meta(Some(candidate)))
        .unwrap_or_default();
    let meta = if meta.is_empty() { meta } else { one(&meta) };
    PickView {
        mode: "select",
        ids,
        labels,
        current,
        meta,
        ..PickView::default()
    }
}

/// `hostShort` from React: the address without its scheme or trailing slash.
fn host_short(host: &str) -> String {
    let stripped = host
        .strip_prefix("http://")
        .or_else(|| host.strip_prefix("https://"))
        .unwrap_or(host)
        .trim_end_matches('/');
    if stripped.is_empty() {
        one("new host")
    } else {
        stripped.to_string()
    }
}

/// QA seed: both local models on this PC with a card they both fit on,
/// so the worker seats show (the mock's cloud draft hides them, as
/// React's does).
/// QA seed: the built-in models downloaded and ready (their switches stay
/// as the draft has them, off in the mock, as React's `aidl=installed`).
fn seed_installed(session: &mut Session) {
    for row in &mut session.rows {
        if matches!(row.id.as_deref(), Some("builtin-vision" | "decider")) {
            row.downloaded = Some(true);
            row.ready = true;
        }
    }
}

/// The snapshot states that ask for a particular set of services or an open
/// dialog. They shape the draft the engine answered with; they add nothing to
/// a real run.
fn seed_qa(ctl: &Rc<Ctl>) {
    let (services, dialog) = {
        let session = ctl.session.borrow();
        (session.qa_services, session.qa_dialog)
    };
    {
        let mut session = ctl.session.borrow_mut();
        match services {
            Some("none") => {
                session.set("vlm_services", json!([]));
                session.set("moments_services", json!([]));
            }
            Some("three") => {
                for kind in ["openrouter", "ollama"] {
                    if let Some(key) = add_card(&mut session, kind) {
                        let patch = if kind == "ollama" {
                            ServicePatch::default()
                        } else {
                            ServicePatch {
                                api_key: Some("sk-qa-key"),
                                ..ServicePatch::default()
                            }
                        };
                        let lists = patch_service(&session.draft, &key, patch);
                        apply_service_lists(&mut session, lists);
                        session.tested.insert(key, kind == "openrouter");
                    }
                }
            }
            _ => {}
        }
    }
    match dialog {
        Some("add") => open_dialog(ctl, None),
        Some("filled") => {
            open_dialog(ctl, None);
            let mut session = ctl.session.borrow_mut();
            let types = dialog_types(&cards_from_draft(&session.draft), None);
            if let Some(kind) = types.iter().copied().find(|id| *id == "gemini") {
                if let Some(key) = add_card(&mut session, kind) {
                    let lists = patch_service(
                        &session.draft,
                        &key,
                        ServicePatch {
                            api_key: Some("AIza-qa-key"),
                            ..ServicePatch::default()
                        },
                    );
                    apply_service_lists(&mut session, lists);
                    if let Some(dialog) = session.dialog.as_mut() {
                        dialog.key = Some(key);
                    }
                }
            }
        }
        Some("edit") => {
            let first = cards_from_draft(&ctl.session.borrow().draft)
                .into_iter()
                .next()
                .map(|card| card.key);
            open_dialog(ctl, first);
        }
        _ => {}
    }
}

fn seed_both_local(session: &mut Session) {
    session.set(
        "vlm_services",
        json!([{
            "id": "vlm-local", "provider": "ollama", "host": "http://localhost:11434",
            "model": "qwen3-vl:8b", "enabled": true,
        }]),
    );
    session.set(
        "moments_services",
        json!([{
            "id": "moments-local", "provider": "in_process",
            "model": "in_process", "enabled": true,
        }]),
    );
    session.set("use_decider", json!(true));
    session.identify_vram = serde_json::from_value(json!({
        "cardBytes": 12_884_901_888i64, "decisionBytes": 5_153_960_755i64,
        "visionBytes": 6_442_450_944i64, "fitsBoth": true,
        "visionFits": true, "decisionFits": true, "mode": "concurrent",
    }))
    .ok();
}

// ── the add / edit dialog ──────────────────────────────────────────

/// The two service lists as the draft holds them now.
fn current_lists(draft: &Settings) -> conrod_view::ai_card::ServiceLists {
    let list = |key: &str| {
        draft
            .get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    conrod_view::ai_card::ServiceLists {
        vlm_services: list("vlm_services"),
        moments_services: list("moments_services"),
    }
}

/// Put one service of this type on the draft, as the old menu did: Ollama
/// gets the standard local address on its first card and a blank one after.
/// Returns the new card's key.
fn add_card(session: &mut Session, service_type: &str) -> Option<String> {
    let before = cards_from_draft(&session.draft);
    let ollama_count = before
        .iter()
        .filter(|card| card.service_type == "ollama")
        .count();
    let url = if service_type == "ollama" && ollama_count == 0 {
        "http://localhost:11434"
    } else {
        ""
    };
    let lists = add_service(
        &session.draft,
        service_type,
        CardOptions {
            host_index: Some(ollama_count as i64 + 1),
            url: Some(url),
            id: None,
        },
    );
    apply_service_lists(session, lists);
    cards_from_draft(&session.draft)
        .into_iter()
        .map(|card| card.key)
        .find(|key| !before.iter().any(|card| card.key == *key))
}

/// Take a card off the draft with every note kept about it.
fn drop_card(session: &mut Session, key: &str) {
    let lists = remove_service(&session.draft, key);
    apply_service_lists(session, lists);
    session.model_lists.remove(key);
    session.testing.remove(key);
    session.test_error.remove(key);
    session.tested.remove(key);
}

/// Open the dialog: on a new service (no key), or on one that is there.
/// Opens at once; nothing is written until a provider is picked.
fn open_dialog(ctl: &Rc<Ctl>, key: Option<String>) {
    {
        let mut session = ctl.session.borrow_mut();
        let before = current_lists(&session.draft);
        session.dialog = Some(Dialog {
            edit: key.is_some(),
            key,
            before,
            adding: false,
            force: false,
        });
    }
    ctl.show();
}

/// A provider was picked: the dialog's service becomes one of that type, a
/// card of an earlier pick going away first.
fn dialog_provider(ctl: &Rc<Ctl>, index: i32) {
    {
        let mut session = ctl.session.borrow_mut();
        let Some(dialog) = session.dialog.as_ref() else {
            return;
        };
        if dialog.edit {
            return;
        }
        let working = dialog.key.clone();
        let types = dialog_types(&cards_from_draft(&session.draft), working.as_deref());
        let Some(service_type) = types.get(index.max(0) as usize).copied() else {
            return;
        };
        if let Some(old) = working {
            drop_card(&mut session, &old);
        }
        let key = add_card(&mut session, service_type);
        if let Some(dialog) = session.dialog.as_mut() {
            dialog.key = key;
            dialog.force = false;
            dialog.adding = false;
        }
    }
    ctl.show();
    fetch_lists(ctl);
}

/// Add or Save. An edit is kept as it stands. A new service is tested first
/// unless it has been; a failed test stays up with its reason, and the next
/// press adds it anyway.
fn dialog_confirm(ctl: &Rc<Ctl>) {
    let (key, edit, tested, force) = {
        let session = ctl.session.borrow();
        let Some(dialog) = session.dialog.as_ref() else {
            return;
        };
        let Some(key) = dialog.key.clone() else {
            return;
        };
        let tested = session.tested.get(&key).copied().unwrap_or(false);
        (key, dialog.edit, tested, dialog.force)
    };
    if edit || tested || force || ctl.exec.is_none() {
        dialog_commit(ctl);
        return;
    }
    if let Some(dialog) = ctl.session.borrow_mut().dialog.as_mut() {
        dialog.adding = true;
    }
    test_service(ctl, &key);
}

/// Keep the dialog's changes and close it.
fn dialog_commit(ctl: &Rc<Ctl>) {
    ctl.session.borrow_mut().dialog = None;
    ctl.show();
    fetch_lists(ctl);
}

/// The dialog went away without Add or Save: the lists go back as they were.
fn dialog_dismissed(ctl: &Rc<Ctl>) {
    {
        let mut session = ctl.session.borrow_mut();
        let Some(dialog) = session.dialog.take() else {
            return;
        };
        if let Some(key) = dialog.key.as_deref() {
            session.model_lists.remove(key);
            if !dialog.edit {
                session.testing.remove(key);
                session.test_error.remove(key);
                session.tested.remove(key);
            }
        }
        let lists = dialog.before;
        apply_service_lists(&mut session, lists);
    }
    ctl.show();
    fetch_lists(ctl);
}

// ── engine calls ───────────────────────────────────────────────────

fn load(ctl: &Rc<Ctl>) {
    let (Some(exec), Some(app)) = (ctl.exec.as_ref(), ctl.app.upgrade()) else {
        return;
    };
    exec.call(&app, "bootstrap", json!({}), |app, result| {
        if let Ok(value) = result {
            with_ctl(|ctl| {
                if let Some(settings) = value.get("settings").cloned() {
                    if let Ok(draft) = serde_json::from_value::<Settings>(settings) {
                        ctl.session.borrow_mut().draft = draft;
                    }
                }
                if let Some(models) = value.get("models").and_then(Value::as_array) {
                    let rows: Vec<ModelInfo> = models
                        .iter()
                        .filter_map(|row| serde_json::from_value(row.clone()).ok())
                        .collect();
                    ctl.session.borrow_mut().rows = rows;
                }
                if let Some(updates) = value.get("modelUpdates").cloned() {
                    if !updates.is_null() {
                        if let Ok(updates) = serde_json::from_value::<ModelUpdates>(updates) {
                            ctl.session.borrow_mut().updates = Some(updates);
                        }
                    }
                }
                if let Some(vram) = value.get("identifyVram").cloned() {
                    if !vram.is_null() {
                        if let Ok(vram) = serde_json::from_value::<IdentifyVram>(vram) {
                            ctl.session.borrow_mut().identify_vram = Some(vram);
                        }
                    }
                }
                if ctl.session.borrow().qa_local {
                    seed_both_local(&mut ctl.session.borrow_mut());
                }
                if ctl.session.borrow().qa_installed {
                    seed_installed(&mut ctl.session.borrow_mut());
                }
                seed_qa(ctl);
                fill(app, &ctl.session.borrow());
                refresh(ctl);
                fetch_lists(ctl);
            });
        }
    });
}

fn refresh(ctl: &Rc<Ctl>) {
    let (Some(exec), Some(app)) = (ctl.exec.as_ref(), ctl.app.upgrade()) else {
        return;
    };
    exec.call(&app, "models_status", json!({}), |app, result| {
        if let Ok(value) = result {
            if let Ok(status) = serde_json::from_value::<ModelsStatus>(value) {
                with_ctl(|ctl| {
                    apply_status(&mut ctl.session.borrow_mut(), &status);
                    fill(app, &ctl.session.borrow());
                    if ctl.session.borrow_mut().after_status() {
                        ctl.stop_poll();
                    }
                });
            }
        }
    });
}

fn apply_status(session: &mut Session, status: &ModelsStatus) {
    session.rows = status.rows.clone();
    if session.qa_installed {
        seed_installed(session);
    }
    session.packs = status.packs.clone();
    session.catalogue = if status.catalogue.is_empty() {
        status.packs.clone()
    } else {
        status.catalogue.clone()
    };
    session.queue = status.queue.clone();
    session.install = status.install.clone();
    if let Some(updates) = &status.updates {
        session.updates = Some(updates.clone());
    }
    if let Some(sizes) = &status.sizes {
        session.sizes = Some(sizes.clone());
    }
    if status.identify_vram.is_some() {
        session.identify_vram = status.identify_vram.clone();
    }
}

/// One command whose reply just refreshes the card (removals, checks).
fn run_command(ctl: &Rc<Ctl>, action: &'static str, args: Value) {
    let (Some(exec), Some(app)) = (ctl.exec.as_ref(), ctl.app.upgrade()) else {
        return;
    };
    exec.call(&app, action, args, |_app, result| {
        if result.is_ok() {
            with_ctl(|ctl| {
                start_poll(ctl);
                refresh(ctl);
            });
        } else if let Err(error) = result {
            with_ctl(|ctl| {
                let reason = brief_reason(&error.to_string());
                let mut session = ctl.session.borrow_mut();
                if let Some(id) = session.pack_dl.take() {
                    session.pack_error.insert(id, reason.clone());
                } else if session.update_pending.take().is_some() {
                    if let Some(updates) = session.updates.as_mut() {
                        updates.error = Some(reason.clone());
                    }
                } else if let Some(card) = session.downloading.clone() {
                    session.dl_error.insert(card, reason);
                }
                drop(session);
                ctl.show();
            });
        }
    });
}

/// An install: the ids go to `install_models` (none: every missing required
/// model), and the card polls models_status once a second until it settles.
fn run_install(ctl: &Rc<Ctl>, ids: Vec<String>, before: impl FnOnce(&Ctl) + 'static) {
    let (Some(exec), Some(app)) = (ctl.exec.as_ref(), ctl.app.upgrade()) else {
        return;
    };
    before(ctl);
    // Said now, not when the engine answers: the click is acknowledged by the
    // "Downloading…" button and its ring while the command is still out.
    ctl.show();
    let args = if ids.is_empty() {
        json!({})
    } else {
        json!({ "ids": ids })
    };
    exec.call(&app, "install_models", args, |_app, result| {
        with_ctl(|ctl| {
            if let Err(error) = result {
                let reason = brief_reason(&error.to_string());
                let mut session = ctl.session.borrow_mut();
                if let Some(id) = session.pack_dl.take() {
                    session.pack_error.insert(id, reason);
                } else if let Some(card) = session.downloading.take() {
                    session.dl_error.insert(card, reason);
                }
            }
            start_poll(ctl);
            refresh(ctl);
        });
    });
}

fn start_poll(ctl: &Rc<Ctl>) {
    ctl.start_poll();
}

// ── filling the Slint state ────────────────────────────────────────

fn fill(app: &App, session: &Session) {
    let state = app.global::<AiState>();
    let cards = full_cards(session);


    fill_plain(&state, session, &cards);
    fill_builtin(&state, session);
    fill_packs(&state, session);
    fill_updates(&state, session);
    fill_helpers(&state, session, &cards);
    fill_summary(&state, session, &cards);
    fill_services(&state, session);
    fill_concurrency(&state, session);
}

/// The draft's service cards as conrod-view's `Card`s, carrying the tested
/// flags and live Ollama models the pool and helper serving read.
fn full_cards(session: &Session) -> Vec<Card> {
    cards_from_draft(&session.draft)
        .into_iter()
        .map(|card| Card {
            key: card.key.clone(),
            service_type: card.service_type.clone(),
            enabled: card.enabled,
            reasoning: card.reasoning,
            vision_sel: card.vision_sel.clone(),
            decision_sel: card.decision_sel.clone(),
            api_key: card.api_key.clone(),
            host: card.host.clone(),
            tested: session.tested.get(&card.key).copied().unwrap_or(false),
            live_models: session
                .model_lists
                .get(&card.key)
                .map(|models| models.live.clone())
                .unwrap_or_default(),
            ..Card::default()
        })
        .collect()
}

/// The sharing bar, the service cards and the add menu, from the draft and
/// the lists the engine answered with.
fn fill_services(state: &AiState, session: &Session) {
    state.set_sharing_options(model(
        SHARING
            .iter()
            .map(|option| option.id.to_string().into())
            .collect(),
    ));
    state.set_sharing_labels(model(
        SHARING
            .iter()
            .map(|option| one(option.name).into())
            .collect(),
    ));
    state.set_sharing_current(sharing_value(&session.draft).into());
    state.set_sharing_hint(one(SHARING_HINT).into());
    state.set_open_helper_popup(session.open_popup.clone().unwrap_or_default().into());
    state.set_add_hint(add_hint().into());

    let draft_cards = cards_from_draft(&session.draft);

    let mut rows: Vec<AiSvcRow> = Vec::new();
    for card in &draft_cards {
        let Some(def) = SERVICE_TYPES.iter().find(|def| def.id == card.service_type) else {
            continue;
        };
        let title = if card.service_type == "ollama" {
            t(
                "{service} · {host}",
                Some(&[("service", one(def.name)), ("host", host_short(&card.host))]),
                None,
            )
        } else {
            one(def.name)
        };
        let mut picked = Vec::new();
        if is_picked(Some(&card.vision_sel)) {
            picked.push(conrod_view::ai_card::PickedModel::new(
                &card.vision_sel,
                card.service_type == "ollama",
            ));
        }
        if def.decisions && is_picked(Some(&card.decision_sel)) {
            picked.push(conrod_view::ai_card::PickedModel::new(
                &card.decision_sel,
                false,
            ));
        }
        let vision = pick_view(session, card, "vision");
        let decision = if def.decisions {
            pick_view(session, card, "decisions")
        } else {
            PickView::default()
        };
        let testing = session.testing.get(&card.key).cloned().unwrap_or_default();
        let test_label = match testing.as_str() {
            "testing" => one("Testing…"),
            "ok" => one("Ready"),
            "fail" => one("Try again"),
            _ => one("Test"),
        };
        let status = card_status(session, card, def.kind);
        rows.push(AiSvcRow {
            key: card.key.clone().into(),
            service_type: card.service_type.clone().into(),
            title: title.clone().into(),
            tag: one(def.tag).into(),
            dot: status.1.into(),
            note: one(def.note).into(),
            kind: def.kind.into(),
            field_text: if def.kind == "host" {
                card.host.clone()
            } else {
                card.api_key.clone()
            }
            .into(),
            field_placeholder: if def.kind == "host" {
                one("http://host:11434")
            } else {
                one(def.key_placeholder)
            }
            .into(),
            field_label: if def.kind == "host" {
                one("Ollama host address")
            } else {
                t("{service} key", Some(&[("service", one(def.name))]), None)
            }
            .into(),
            cost: cost_line(&picked).into(),
            test_reason: session
                .test_error
                .get(&card.key)
                .map(|reason| {
                    t(
                        "Not connected: {reason}",
                        Some(&[("reason", reason.clone())]),
                        None,
                    )
                })
                .unwrap_or_default()
                .into(),
            test_label: test_label.into(),
            test_testing: testing == "testing",
            enabled: card.enabled,
            enable_label: t(
                "Enable {service}",
                Some(&[("service", title.clone())]),
                None,
            )
            .into(),
            reasoning: card.reasoning,
            has_thinking: def.thinking,
            thinking_label: t(
                "Thinking for {service}",
                Some(&[("service", one(def.name))]),
                None,
            )
            .into(),
            has_decisions: def.decisions,
            vision_mode: vision.mode.into(),
            vision_options: model(vision.ids.iter().map(|id| id.clone().into()).collect()),
            vision_labels: model(
                vision
                    .labels
                    .iter()
                    .map(|label| label.clone().into())
                    .collect(),
            ),
            vision_current: vision.current,
            vision_free_text: vision.free_text.into(),
            vision_pick_label: t("{role} model", Some(&[("role", one("Vision"))]), None).into(),
            decision_mode: decision.mode.into(),
            decision_options: model(decision.ids.iter().map(|id| id.clone().into()).collect()),
            decision_labels: model(
                decision
                    .labels
                    .iter()
                    .map(|label| label.clone().into())
                    .collect(),
            ),
            decision_current: decision.current,
            decision_free_text: decision.free_text.into(),
            decision_pick_label: t("{role} model", Some(&[("role", one("Decisions"))]), None)
                .into(),
            decision_meta: decision.meta.into(),
            status: status.0.into(),
            status_tone: status.1.into(),
        });
    }
    fill_dialog(state, session, &draft_cards, &rows);
    state.set_service_cards(model(rows));
}

/// How a service is doing, in a word, and its tone ("ok", "warn", "off").
fn card_status(session: &Session, card: &DraftCard, kind: &str) -> (String, &'static str) {
    let field = if kind == "host" {
        &card.host
    } else {
        &card.api_key
    };
    if !card.enabled {
        return (one("Off"), "off");
    }
    if field.trim().is_empty() {
        let word = if kind == "host" {
            "Address missing"
        } else {
            "Key missing"
        };
        return (one(word), "warn");
    }
    match session.testing.get(&card.key).map(String::as_str) {
        Some("testing") => return (one("Testing…"), "off"),
        Some("ok") => return (one("Connected"), "ok"),
        Some("fail") => return (one("Not connected"), "warn"),
        _ => {}
    }
    match session.tested.get(&card.key) {
        Some(true) => (one("Connected"), "ok"),
        Some(false) => (one("Not connected"), "warn"),
        None => (one("Not tested"), "off"),
    }
}

/// The tile's line: what can be added, from the real service list.
fn add_hint() -> String {
    let names: Vec<String> = ADD_ORDER
        .iter()
        .filter_map(|id| SERVICE_TYPES.iter().find(|def| def.id == *id).map(|def| (*id, def.name)))
        .map(|(id, name)| {
            if id == "ollama" {
                t("{name} (one card per host)", Some(&[("name", one(name))]), None)
            } else {
                one(name)
            }
        })
        .collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => t(
            "{list} or {last}",
            Some(&[("list", rest.join(", ")), ("last", last.clone())]),
            None,
        ),
        Some((last, _)) => last.clone(),
        None => String::new(),
    }
}

/// The dialog's rows and words, from the dialog's own state and the draft.
fn fill_dialog(state: &AiState, session: &Session, cards: &[DraftCard], rows: &[AiSvcRow]) {
    let Some(dialog) = &session.dialog else {
        state.set_dialog_open(false);
        state.set_dialog_has_card(false);
        return;
    };
    state.set_dialog_open(true);
    state.set_dialog_edit(dialog.edit);
    let row = dialog
        .key
        .as_deref()
        .and_then(|key| rows.iter().find(|row| row.key.as_str() == key));
    state.set_dialog_has_card(row.is_some());
    if let Some(row) = row {
        state.set_dialog_card(row.clone());
    }
    let types = dialog_types(cards, dialog.key.as_deref());
    let current = row
        .and_then(|row| {
            types
                .iter()
                .position(|id| *id == row.service_type.as_str())
        })
        .map_or(-1, |at| at as i32);
    state.set_dialog_types(model(types.iter().map(|id| (*id).into()).collect()));
    state.set_dialog_type_labels(model(
        types
            .iter()
            .map(|id| {
                SERVICE_TYPES
                    .iter()
                    .find(|def| def.id == *id)
                    .map(|def| one(def.name))
                    .unwrap_or_default()
                    .into()
            })
            .collect(),
    ));
    state.set_dialog_type_current(current);
    let testing = row.is_some_and(|row| row.test_testing);
    let filled = row.is_some_and(|row| !row.field_text.trim().is_empty());
    state.set_dialog_can_confirm(filled && !testing);
    let word = if testing && dialog.adding {
        "Adding…"
    } else if dialog.edit {
        "Save"
    } else if dialog.force {
        "Add anyway"
    } else {
        "Add"
    };
    state.set_dialog_confirm_text(one(word).into());
}

/// The services the dialog may add: each once, except Ollama (one per host).
/// The card the dialog is working on does not count as already added.
fn dialog_types(cards: &[DraftCard], working: Option<&str>) -> Vec<&'static str> {
    ADD_ORDER
        .iter()
        .copied()
        .filter(|id| {
            *id == "ollama"
                || !cards
                    .iter()
                    .any(|card| card.service_type == *id && Some(card.key.as_str()) != working)
        })
        .collect()
}

/// The two-local-model seats and VRAM warning, from `concurrency_view`
/// exactly as the Identify page's block reads it.
fn fill_concurrency(state: &AiState, session: &Session) {
    let vram = session
        .identify_vram
        .as_ref()
        .map(|vram| serde_json::to_value(vram).unwrap_or(Value::Null));
    let view = concurrency_view(vram.as_ref(), Some(&session.draft));
    let numbers = view.vram.numbers.clone();
    state.set_concurrency_visible(view.visible || view.vram.show_warning);
    state.set_concurrency_warning(view.vram.show_warning);
    state.set_concurrency_warning_title(view.vram.warning.clone().into());
    state.set_concurrency_serial(view.vram.serial_explanation.clone().into());
    let numbers_line = if view.vram.show_warning {
        t(
            "Card {card} · Decision {decision} · Vision {vision} · together {sum}",
            Some(&[
                ("card", numbers.card.clone().unwrap_or_else(|| "?".into())),
                (
                    "decision",
                    numbers.decision.clone().unwrap_or_else(|| "?".into()),
                ),
                (
                    "vision",
                    numbers.vision.clone().unwrap_or_else(|| "?".into()),
                ),
                ("sum", numbers.sum.clone().unwrap_or_else(|| "?".into())),
            ]),
            None,
        )
    } else if view.vram.present {
        t(
            "Card {card} · Decision {decision} · Vision {vision} · both fit",
            Some(&[
                ("card", numbers.card.clone().unwrap_or_else(|| "?".into())),
                (
                    "decision",
                    numbers.decision.clone().unwrap_or_else(|| "?".into()),
                ),
                (
                    "vision",
                    numbers.vision.clone().unwrap_or_else(|| "?".into()),
                ),
            ]),
            None,
        )
    } else {
        String::new()
    };
    state.set_concurrency_numbers(numbers_line.into());
    state.set_seats_visible(view.visible);
    let seats = if view.visible {
        vec![
            AiSeatRow {
                key: view.seats.decision_key.into(),
                label: one("Decision workers").into(),
                hint: one("Seats for the decision stage").into(),
                value: view.seats.decision.clamp(1, 16) as i32,
            },
            AiSeatRow {
                key: view.seats.vision_key.into(),
                label: one("Vision workers").into(),
                hint: one("Seats for the vision stage").into(),
                value: view.seats.vision.clamp(1, 16) as i32,
            },
        ]
    } else {
        Vec::new()
    };
    state.set_seats(model(seats));
    state.set_seats_empty(one("Worker seats appear when both models run locally.").into());
    state.set_concurrency_mode(
        (!view.vram.show_warning)
            .then(|| view.explanation.clone())
            .unwrap_or_default()
            .into(),
    );
}

fn fill_plain(state: &AiState, session: &Session, cards: &[Card]) {
    let spotter = session.builtin_state("conrod-spotter-2b");
    let pc_running = session.pc_running();
    let pc_prog = session.pc_progress();
    let pc_engine_row = session.engine_row("conrod-spotter-2b");

    let pc_spot = session.sizes.as_ref().and_then(|sizes| {
        let choice = size_choice(Some(&session.draft));
        let size = size_to_install(
            choice,
            Some(&sizes.spotter),
            sizes.free_bytes.map(|b| b as f64),
        )?;
        size_option(Some(&sizes.spotter), size)
    });
    let pc_needs = match pc_spot {
        Some(option) => (
            conrod_view::model_size::size_download_bytes(Some(option)),
            option.vram_bytes as f64,
        ),
        None => local_model_needs(
            "conrod-spotter-2b",
            pc_engine_row
                .and_then(|row| serde_json::to_value(row).ok())
                .as_ref(),
        ),
    };
    let pc_size = if pc_needs.0 > 0.0 {
        Some(plain_size(pc_needs.0))
    } else {
        None
    };

    let models = session
        .sizes
        .as_ref()
        .map(|sizes| vec![Some(&sizes.spotter), Some(&sizes.decider)]);
    let choices = session.sizes.as_ref().map(|sizes| {
        simple_size_options(
            &[Some(&sizes.spotter), Some(&sizes.decider)],
            sizes.free_bytes.map(|b| b as f64),
            size_choice(Some(&session.draft)),
        )
    });
    let chosen_size = session.sizes.as_ref().and_then(|sizes| {
        let word = size_choice(Some(&session.draft));
        if word == "auto" {
            recommend_for_card(
                sizes.free_bytes.map(|b| b as f64),
                &[Some(&sizes.spotter), Some(&sizes.decider)],
            )
        } else {
            Some(word)
        }
    });
    let both_vram = chosen_size
        .and_then(|size| models.as_ref().map(|models| largest_need(models, size)))
        .unwrap_or(0.0);
    let vram_word = if both_vram > 0.0 {
        vram_words(both_vram)
    } else {
        String::new()
    };

    let progress_word = pc_prog
        .as_ref()
        .filter(|prog| prog.known)
        .and_then(|prog| prog.pct)
        .map(|pct| with("{percent}% downloaded", "percent", pct.to_string()));

    let failed = session.dl_error.get("conrod-spotter-2b").cloned();
    let pc_view = pc_choice(PcChoiceOptions {
        downloaded: spotter.downloaded,
        on: spotter.on,
        available: Some(spotter.available),
        running: pc_running,
        failed: failed.as_deref(),
        size: pc_size.as_deref(),
        progress: progress_word.as_deref(),
        vram: if vram_word.is_empty() {
            None
        } else {
            Some(vram_word.as_str())
        },
        both: true,
    });

    let online = online_choice(cards);
    let active_helpers: Vec<conrod_view::ai_card::ActiveHelper> = online
        .services
        .iter()
        .filter(|service| service.active)
        .map(|service| conrod_view::ai_card::ActiveHelper {
            name: service.name.to_string(),
            local: service.local,
        })
        .collect();
    let choice = choice_state(spotter.downloaded && spotter.on, online.active);

    let vram = vram_notice(session.identify_vram.as_ref().map(|vram| VramFacts {
        vision_fits: Some(vram.vision_fits),
        decision_fits: Some(vram.decision_fits),
        card_bytes: Some(vram.card_bytes as f64),
    }));

    state.set_state_line(choice_line(&choice, spotter.downloaded, &active_helpers).into());
    state.set_has_vram(vram.is_some());
    if let Some(vram) = &vram {
        state.set_vram_text(vram.text.clone().into());
        state.set_vram_detail(vram.detail.clone().into());
    }

    state.set_pc_in_use(choice == "pc" || choice == "both");
    state.set_pc_status(pc_view.status.clone().into());
    state.set_pc_detail(engine_text_str(&pc_view.detail).into());
    state.set_pc_action(pc_view.action.into());
    state.set_pc_switch_on(spotter.on);
    state.set_pc_no_room(vram.as_ref().is_some_and(|vram| !vram.vision_fits));
    state.set_pc_busy(session.install_active() || session.downloading.is_some());
    state.set_pc_running(pc_running);
    state.set_pc_progress_known(pc_prog.as_ref().is_some_and(|prog| prog.known));
    state.set_pc_pct(pc_prog.as_ref().and_then(|prog| prog.pct).unwrap_or(0) as i32);

    let plain_rows: Vec<AiSizeRow> = choices
        .unwrap_or_default()
        .into_iter()
        .map(|option| AiSizeRow {
            size: option.size.to_string().into(),
            label: option.label.into(),
            detail: option.detail.into(),
            ready: option.ready,
            selected: option.selected,
            state: String::new().into(),
            pct: 0,
            has_pct: false,
            error: "".into(),
            action: "".into(),
            action_label: "".into(),
            action_disabled: false,
        })
        .collect();
    state.set_has_pc_sizes(session.sizes.is_some());
    state.set_pc_sizes(model(plain_rows));

}

fn fill_builtin(state: &AiState, session: &Session) {
    let sizes = session.sizes.as_ref();
    let choice = size_choice(Some(&session.draft));
    let free = sizes.and_then(|sizes| sizes.free_bytes).map(|b| b as f64);

    let spotter = session.builtin_state("conrod-spotter-2b");
    let decider = session.builtin_state("conrod-decider-local");
    let decider_downloaded = decider.downloaded;

    state.set_spotter_row(model_row(
        session,
        "conrod-spotter-2b",
        &spotter,
        sizes.map(|sizes| &sizes.spotter),
        choice,
    ));
    state.set_decider_row(model_row(
        session,
        "conrod-decider-local",
        &decider,
        sizes.map(|sizes| &sizes.decider),
        choice,
    ));

    let (spotter_rows, has_spotter) = sizes
        .map(|sizes| size_rows(session, &sizes.spotter, true, choice, free))
        .unwrap_or_default();
    let (decider_rows, has_decider) = sizes
        .map(|sizes| {
            size_rows(
                session,
                &sizes.decider,
                session.bool_key("use_decider", false),
                choice,
                free,
            )
        })
        .unwrap_or_default();
    state.set_spotter_sizes(model(spotter_rows));
    state.set_decider_sizes(model(decider_rows));
    state.set_has_spotter_sizes(has_spotter);
    state.set_has_decider_sizes(has_decider);

    let moments = moments_status(&session.draft, decider_downloaded);
    let has_note = moments.path == "cloud";
    state.set_has_moment_note(has_note);
    if has_note {
        state.set_moment_note(
            format!(
                "{}{}",
                with(
                    "{helper} makes the call.",
                    "helper",
                    moments.label.clone()
                ),
                one(" This download is only for this PC's own model.")
            )
            .into(),
        );
    }
}

fn model_row(
    session: &Session,
    card_id: &str,
    state: &BuiltinRowState,
    size_model: Option<&ModelSizeModel>,
    choice: &str,
) -> AiModelRow {
    let engine_row = session.engine_row(card_id);
    let engine_value = engine_row.and_then(|row| serde_json::to_value(row).ok());
    let needs = local_model_needs(card_id, engine_value.as_ref());

    let size_target = size_model.map(|model| {
        if choice == "auto" {
            recommend_for_card(
                session
                    .sizes
                    .as_ref()
                    .and_then(|s| s.free_bytes)
                    .map(|b| b as f64),
                &[Some(model)],
            )
            .unwrap_or("small")
        } else {
            choice
        }
    });
    let sized = size_target
        .and_then(|target| size_model.and_then(|model| size_option(Some(model), target)));
    let decisions = card_id == "conrod-decider-local";
    let on_disk = if decisions {
        state.downloaded || sized.is_some_and(|option| option.installed)
    } else {
        state.downloaded
    };
    let in_use = if decisions {
        state.on && (size_model.is_none() || sized.is_some_and(|option| option.installed))
    } else {
        state.on && state.downloaded
    };
    let missing = !on_disk;
    let engine_id = builtin_row_id(card_id);
    let running = session.downloading.as_deref() == Some(card_id)
        || session.install.as_ref().is_some_and(|install| {
            install.id == engine_id && install.error.as_deref().unwrap_or("").is_empty()
        });
    let any_running = session.downloading.is_some() || session.install_active();
    let failed = if !running && missing {
        session.dl_error.get(card_id).cloned()
    } else {
        None
    };
    let progress = session
        .install
        .as_ref()
        .filter(|install| install.id == engine_id)
        .map(|install| download_progress(install.done as f64, install.total as f64));

    let size = if needs.0 > 0.0 {
        Some(size_words(needs.0))
    } else {
        None
    };
    let meta = if !state.available {
        one("not out yet")
    } else if running {
        progress
            .as_ref()
            .map(|prog| prog.label.clone())
            .unwrap_or_else(|| one("Downloading…"))
    } else if decisions {
        if in_use {
            one("on this PC")
        } else if on_disk {
            one("Downloaded, switched off")
        } else if let Some(size) = &size {
            with("{size} · not downloaded", "size", size.clone())
        } else {
            one("not downloaded")
        }
    } else if missing {
        if let Some(size) = &size {
            with("{size} · not downloaded", "size", size.clone())
        } else {
            one("not downloaded")
        }
    } else {
        one("on this PC · built-in")
    };

    let name = if decisions {
        one("Conrod Decider")
    } else {
        one("Conrod Spotter")
    };
    let mut action = "none";
    let mut action_label = String::new();
    let mut action_disabled = false;
    if !state.available {
        action = "na";
        action_label = one("Not out yet");
    } else if missing && !running {
        action = if failed.is_some() {
            "retry"
        } else {
            "download"
        };
        action_label = if session
            .identify_vram
            .as_ref()
            .is_some_and(|vram| !decisions && !vram.vision_fits)
        {
            one("Not enough video memory")
        } else if failed.is_some() {
            one("Try again")
        } else {
            one("Download")
        };
        action_disabled = any_running
            || session
                .identify_vram
                .as_ref()
                .is_some_and(|vram| !decisions && !vram.vision_fits);
    }
    let show_switch = !missing && !running && state.available;
    let needs_line_text = if state.available {
        needs_line(card_id, engine_value.as_ref(), !missing)
    } else {
        String::new()
    };
    AiModelRow {
        id: card_id.into(),
        name: name.into(),
        meta: meta.into(),
        needs: needs_line_text.into(),
        fail: failed.unwrap_or_default().into(),
        available: state.available,
        switch_on: state.on,
        show_switch,
        running,
        progress_known: progress.as_ref().is_some_and(|prog| prog.known),
        pct: progress.as_ref().and_then(|prog| prog.pct).unwrap_or(0) as i32,
        action: action.into(),
        action_label: action_label.into(),
        action_disabled,
    }
}

/// The size rows under one built-in model: the Automatic row, then Best and
/// Smaller with their own buttons.
fn size_rows(
    session: &Session,
    model: &ModelSizeModel,
    model_on: bool,
    choice: &str,
    free: Option<f64>,
) -> (Vec<AiSizeRow>, bool) {
    let mut rows: Vec<AiSizeRow> = Vec::new();
    let automatic = auto_row(Some(model), Some(choice), free);
    rows.push(AiSizeRow {
        size: automatic.size.into(),
        label: automatic.label.into(),
        detail: automatic.detail.into(),
        ready: true,
        selected: automatic.selected,
        state: "".into(),
        pct: 0,
        has_pct: false,
        error: "".into(),
        action: "".into(),
        action_label: "".into(),
        action_disabled: false,
    });
    for size in SIZES {
        let option = size_option(Some(model), size);
        let row = size_row(
            Some(model),
            option,
            SizeRowOptions {
                choice: Some(choice),
                install: session.install.as_ref(),
                queue: &session.queue,
                recommended: model.recommended.as_deref(),
                active: Some(model_on),
            },
        );
        let word = if row.state == "installed" && !model_on {
            one("Downloaded, switched off")
        } else {
            size_state_word(Some(&row))
        };
        let download = if row.state == "installed" && !model_on {
            String::new()
        } else {
            row.download.clone()
        };
        let detail = [
            download,
            word,
            if row.recommended {
                one("Recommended for your card")
            } else {
                String::new()
            },
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        let (action, action_label, action_disabled) = if row.actions.download {
            ("download", one("Download"), row.actions.disabled)
        } else if row.actions.retry {
            ("download", one("Try again"), row.actions.disabled)
        } else if row.actions.use_ {
            ("use", one("Use"), false)
        } else {
            ("", String::new(), false)
        };
        rows.push(AiSizeRow {
            size: row.size.clone().unwrap_or_default().into(),
            label: row.label.into(),
            detail: detail.into(),
            ready: true,
            selected: row.selected,
            state: row.state.into(),
            pct: row.pct.unwrap_or(0) as i32,
            has_pct: row.state == "downloading" && row.pct.is_some(),
            error: row.error.unwrap_or_default().into(),
            action: action.into(),
            action_label: action_label.into(),
            action_disabled,
        });
    }
    let other = other_size_to_remove(Some(model), session.install.as_ref(), &session.queue);
    if let Some(other) = other {
        rows.push(AiSizeRow {
            size: other.size.into(),
            label: other.label.into(),
            detail: other.hint.into(),
            ready: true,
            selected: false,
            state: "remove".into(),
            pct: 0,
            has_pct: false,
            error: "".into(),
            action: "remove".into(),
            action_label: one("Remove").into(),
            action_disabled: other.disabled,
        });
    }
    (rows, true)
}

fn fill_packs(state: &AiState, session: &Session) {
    let values = session.pack_rows();
    let rows = reader_packs(&values);
    state.set_has_packs(!rows.is_empty());
    state.set_pack_title(one(PACK_SECTION.title).into());
    state.set_pack_sub(one(PACK_SECTION.sub).into());
    state.set_reader_hint(
        one(
            "Applies to every album. An album's shoot type still decides unless you pick one here.",
        )
        .into(),
    );
    state.set_pack_licence(one("Each under its own licence.").into());

    let options = reader_options(&values);
    let word = session
        .draft
        .get("vlm_pack")
        .and_then(Value::as_str)
        .unwrap_or(PACK_AUTO)
        .trim()
        .to_string();
    let word = if word.is_empty() {
        PACK_AUTO.to_string()
    } else {
        word
    };
    let current = options
        .iter()
        .position(|option| option.id == word)
        .unwrap_or(0);
    state.set_reader_options(model(
        options
            .iter()
            .map(|option| option.id.clone().into())
            .collect(),
    ));
    state.set_reader_labels(model(
        options
            .iter()
            .map(|option| option.name.clone().into())
            .collect(),
    ));
    state.set_reader_current(current as i32);

    let active = active_pack_id(&session.draft, &values);
    let pack_install_busy = session.pack_install();
    let busy = session.pack_dl.is_some() || packs_busy(pack_install_busy.as_ref(), &session.queue);
    let ids = download_all_ids(&values);
    state.set_download_all_label(download_all_label(&values).into());
    state.set_download_all_enabled(!ids.is_empty() && !busy);

    let pack_install = session.pack_install();
    let pack_rows: Vec<AiPackRow> = rows
        .into_iter()
        .map(|row| {
            let key = row
                .get("id")
                .and_then(Value::as_str)
                .or_else(|| row.get("pack").and_then(Value::as_str))
                .or_else(|| row.get("name").and_then(Value::as_str))
                .unwrap_or("")
                .to_string();
            let view = pack_state(
                Some(row),
                pack_install.as_ref(),
                &session.queue,
                active.as_deref(),
            );
            let actions = pack_actions(Some(row), view.state, busy);
            let known = row.get("published").and_then(Value::as_bool) != Some(false)
                && row.get("available").and_then(Value::as_bool) != Some(false);
            let failed = if view.state == "failed" {
                session
                    .pack_error
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| view.detail.clone())
            } else {
                String::new()
            };
            let (action, action_label) = if actions.retry {
                ("retry", one("Retry"))
            } else if actions.download {
                ("download", one("Download"))
            } else if actions.use_pack {
                ("use", one("Use this one"))
            } else if actions.remove {
                ("remove", one("Delete"))
            } else {
                ("", String::new())
            };
            let confirm = session.confirm_del.as_deref() == Some(key.as_str());
            AiPackRow {
                id: key.into(),
                name: row.get("name").and_then(Value::as_str).unwrap_or("").into(),
                state: view.state.into(),
                word: view.word.into(),
                reads: pack_reads(Some(row)).into(),
                meta: if known {
                    pack_needs_line(
                        Some(row),
                        row.get("downloaded").and_then(Value::as_bool) == Some(true),
                    )
                    .into()
                } else {
                    Default::default()
                },
                failed: failed.into(),
                pct: view.pct.unwrap_or(0) as i32,
                has_pct: view.state == "downloading" && view.pct.is_some(),
                action: action.into(),
                action_label: action_label.into(),
                action_disabled: actions.disabled,
                confirm,
            }
        })
        .collect();
    state.set_pack_rows(model(pack_rows));
}

fn fill_updates(state: &AiState, session: &Session) {
    let view = updates_view(session.updates.as_ref(), session.install.as_ref(), now_ms());
    let spotter = session.builtin_state("conrod-spotter-2b");
    let decider = session.builtin_state("conrod-decider-local");
    let any_installed = spotter.downloaded
        || decider.downloaded
        || session
            .updates
            .as_ref()
            .is_some_and(|updates| !updates.updates.is_empty());
    let has = session.updates.is_some() && any_installed;
    state.set_has_updates(has);
    if !has {
        return;
    }
    let install_busy = session.install_active();
    let pending = session.update_pending.clone();
    let busy = pending.is_some() || install_busy;
    let rows: Vec<AiUpdateRow> = view
        .rows
        .iter()
        .map(|row| {
            let installing =
                row.state == "installing" || pending.as_deref() == Some(row.id.as_str());
            let variant = row.update.kind == "new_variant";
            let action_label = if installing {
                match row.pct {
                    Some(pct) => with("Updating {pct}%", "pct", pct.to_string()),
                    None => one("Updating…"),
                }
            } else if row.state == "failed" {
                one("Try again")
            } else if variant {
                one("Use this build")
            } else {
                one("Update")
            };
            AiUpdateRow {
                id: row.id.clone().into(),
                headline: row.headline.clone().into(),
                what: row.what.clone().into(),
                state: row.state.into(),
                pct: row.pct.unwrap_or(0) as i32,
                has_pct: installing && row.pct.is_some(),
                error: row.error.clone().unwrap_or_default().into(),
                action_label: action_label.into(),
                disabled: installing || busy,
                variant,
            }
        })
        .collect();
    state.set_update_rows(model(rows));
    state.set_updates_checking(view.checking);
    state.set_updates_checked(
        (if view.checking {
            one("Checking for updates…")
        } else if view.up_to_date && view.updated.is_none() {
            with("Up to date. {checked}", "checked", view.checked.clone())
        } else {
            view.checked.clone()
        })
        .into(),
    );
    state.set_updates_auto(view.enabled);
    state.set_updates_auto_label(one("Check for model updates once a day").into());
    state.set_updates_hint(
        one("Conrod only asks huggingface.co, where its models come from, for the list of model files. Nothing about you or your photos is sent. Check now works even when this is off.")
            .into(),
    );
    state.set_updates_error(view.error.clone().unwrap_or_default().into());
    state.set_updates_updated(view.updated.clone().unwrap_or_default().into());
}

fn fill_summary(state: &AiState, session: &Session, cards: &[Card]) {
    let spotter = session.builtin_state("conrod-spotter-2b");
    let decider = session.builtin_state("conrod-decider-local");
    let ctx = PoolContext {
        builtin_vision: if spotter.on && spotter.downloaded {
            vec!["conrod-spotter-2b".into()]
        } else {
            Vec::new()
        },
        builtin_decisions: if decider.on && decider.downloaded {
            vec!["conrod-decider-local".into()]
        } else {
            Vec::new()
        },
        routing: session
            .draft
            .get("vlm_strategy")
            .and_then(Value::as_str)
            .map(str::to_string),
        cards: cards.to_vec(),
    };
    let pool = pool_count(&ctx);
    state.set_pool_text(
        if pool.n > 0 {
            conrod_view::i18n::t(
                "{models} in the pool · {services}",
                Some(&[
                    (
                        "models",
                        conrod_view::i18n::tn(
                            "{n} model",
                            "{n} models",
                            pool.n as f64,
                            Some(&[("n", pool.n.to_string())]),
                            None,
                        ),
                    ),
                    (
                        "services",
                        conrod_view::i18n::tn(
                            "{n} service",
                            "{n} services",
                            pool.svc as f64,
                            Some(&[("n", pool.svc.to_string())]),
                            None,
                        ),
                    ),
                ]),
                None,
            )
        } else {
            one("Nothing in the pool yet")
        }
        .into(),
    );
}

fn fill_helpers(state: &AiState, session: &Session, cards: &[Card]) {
    let rows = HELPERS
        .iter()
        .map(|helper| {
            let on = helper_on(&session.draft, helper.id);
            let facts = helper_facts(session, cards, helper.id, on);
            let view = helper_view(helper.id, &facts);
            let (model_head, model_empty, model_more_label, rest_count, model_all) =
                helper_model_line(session, cards, helper.id);
            AiHelperRow {
                id: helper.id.into(),
                title: one(helper.title).into(),
                desc: one(helper.desc).into(),
                on,
                word: view.word.into(),
                tone: view.tone.into(),
                reason: view.reason.into(),
                note: view.note,
                action_kind: view
                    .action
                    .as_ref()
                    .map(|action| action.kind)
                    .unwrap_or("")
                    .into(),
                action_label: view
                    .action
                    .map(|action| action.label)
                    .unwrap_or_default()
                    .into(),
                model_head: model_head.into(),
                model_empty: model_empty.into(),
                model_more_label: model_more_label.into(),
                rest_count,
                model_all: model(model_all.into_iter().map(SharedString::from).collect()),
            }
        })
        .collect();
    state.set_helpers(model(rows));
}

/// The model line under a helper's title (shown with Advanced open):
/// the head model, the "+N more" words and count, every model for the
/// popup, and what stands there when no model serves yet. Moments names
/// its judge in words, as React's row does, with no popup.
fn helper_model_line(
    session: &Session,
    cards: &[Card],
    id: &str,
) -> (String, String, String, i32, Vec<String>) {
    if id == "moments" {
        let decider = session.builtin_state("conrod-decider-local");
        let status = moments_status(&session.draft, decider.downloaded);
        if status.path == "cloud" {
            let head = if status.others.is_empty() {
                status.label.clone()
            } else {
                format!("{} +{} more", status.label, status.others.len())
            };
            return (head, String::new(), String::new(), 0, Vec::new());
        }
        if status.ready {
            return (
                one("Conrod Decider"),
                String::new(),
                String::new(),
                0,
                Vec::new(),
            );
        }
        return (
            String::new(),
            one("local decision model"),
            String::new(),
            0,
            Vec::new(),
        );
    }
    let ctx = serving_context(session, cards);
    let line = model_line(&serving_for(id, &ctx));
    match line.head {
        Some(head) => {
            let rest = line.rest.len() as i32;
            let more = if rest > 0 {
                with("+{n} more", "n", rest.to_string())
            } else {
                String::new()
            };
            (head, String::new(), more, rest, line.all)
        }
        None => (
            String::new(),
            one("no model yet"),
            String::new(),
            0,
            Vec::new(),
        ),
    }
}

fn helper_on(draft: &Settings, id: &str) -> bool {
    // The two OCR helpers only serve when the OCR stage runs at all: the
    // stage row in Settings → Workflow is the one switch, so the helper row
    // reads off with it instead of promising a read that will be skipped.
    if matches!(id, "plates" | "race-numbers")
        && draft.get("identify_ocr").and_then(Value::as_bool) == Some(false)
    {
        return false;
    }
    let controls = simple_controls(id);
    if controls.is_empty() {
        return true;
    }
    controls.iter().any(|control| {
        draft
            .get(control.key)
            .map(|value| value.as_bool().unwrap_or(false))
            .unwrap_or(control.key == "use_vlm" || control.key == "identify_decision")
    })
}

fn helper_facts(session: &Session, cards: &[Card], id: &str, on: bool) -> HelperFacts {
    let spotter = session.builtin_state("conrod-spotter-2b");
    let decider = session.builtin_state("conrod-decider-local");
    let pc_running = session.pc_running();
    let pc_prog = session.pc_progress();
    let pc_size = session
        .sizes
        .as_ref()
        .and_then(|sizes| {
            let choice = size_choice(Some(&session.draft));
            let size = size_to_install(
                choice,
                Some(&sizes.spotter),
                sizes.free_bytes.map(|b| b as f64),
            )?;
            size_option(Some(&sizes.spotter), size)
        })
        .map(|option| plain_size(option.missing_bytes.max(0) as f64));
    let pc = if pc_running {
        PcState {
            state: "downloading".into(),
            pct: pc_prog.as_ref().and_then(|prog| prog.pct),
            ..PcState::default()
        }
    } else if spotter.downloaded {
        PcState {
            state: if spotter.on { "ready" } else { "off" }.into(),
            ..PcState::default()
        }
    } else if !spotter.available {
        PcState {
            state: "unavailable".into(),
            ..PcState::default()
        }
    } else if let Some(error) = session.dl_error.get("conrod-spotter-2b") {
        PcState {
            state: "failed".into(),
            error: Some(error.clone()),
            ..PcState::default()
        }
    } else {
        PcState {
            state: "missing".into(),
            size: pc_size,
            ..PcState::default()
        }
    };

    let vram = |fits: bool, bytes: f64| {
        session.identify_vram.as_ref().map(|identify| VramWarn {
            fits: Some(fits),
            bytes: Some(bytes),
            card: Some(identify.card_bytes as f64),
        })
    };
    if id == "reads-cars" {
        let online = vision_services(cards)
            .into_iter()
            .map(|service| OnlineHelper {
                service: service.service,
                ready: service.ready,
            })
            .collect();
        return HelperFacts {
            on,
            pc: Some(pc),
            online,
            vram: session.identify_vram.as_ref().map(|vram_facts| VramWarn {
                fits: Some(vram_facts.vision_fits),
                bytes: Some(vram_facts.vision_bytes as f64),
                card: Some(vram_facts.card_bytes as f64),
            }),
            ..HelperFacts::default()
        };
    }
    if id == "moments" {
        let reads_cars = HELPERS.iter().find(|helper| helper.id == "reads-cars");
        let pc_vision = pc.state == "ready";
        let online_vision = vision_services(cards).iter().any(|service| service.ready);
        let decider_row = session.engine_row("conrod-decider-local");
        let decider_value = decider_row.and_then(|row| serde_json::to_value(row).ok());
        let needs = local_model_needs("conrod-decider-local", decider_value.as_ref());
        let online = decision_services(&session.draft)
            .into_iter()
            .map(|service| OnlineHelper {
                service: service.service,
                ready: service.ready,
            })
            .collect();
        return HelperFacts {
            on,
            pc_judge: decider.on && local_judge_enabled(&session.draft),
            online,
            car_reader: session.bool_key("use_decider", false) != true
                && session.bool_key("moments_vlm_fallback", true)
                && reads_cars.is_some_and(|helper| helper_on(&session.draft, helper.id))
                && (pc_vision || online_vision),
            unreleased: !decider.available && !decider.downloaded,
            vram: vram(
                session
                    .identify_vram
                    .as_ref()
                    .map(|vram| vram.decision_fits)
                    .unwrap_or(true),
                needs.1,
            ),
            ..HelperFacts::default()
        };
    }

    let serving = serving_for(id, &serving_context(session, cards));
    let quality_pending = id == "sharpness"
        && session.bool_key("use_quality_score", false)
        && session
            .rows
            .iter()
            .find(|row| row.id.as_deref() == Some("quality"))
            .is_some_and(|row| row.available == Some(false));
    let running = session.install_active()
        && !serving.iter().any(|served| served.ready)
        && session.install.as_ref().is_some_and(|install| {
            !install.id.starts_with("update:") && !install.id.starts_with("size:")
        });
    HelperFacts {
        on,
        ready: serving.iter().any(|served| served.ready),
        quality_pending,
        install: Some(HelperInstall {
            running,
            failed: None,
            size: None,
            ..HelperInstall::default()
        }),
        ..HelperFacts::default()
    }
}

fn serving_context(session: &Session, cards: &[Card]) -> ServingContext {
    let mut bundled: BTreeMap<String, Vec<Serving>> = BTreeMap::new();
    let find = |needle: &str| {
        session
            .rows
            .iter()
            .find(|row| row.name.to_lowercase().contains(needle))
    };
    let mut push = |key: &str, serving: Serving| {
        bundled.entry(key.to_string()).or_default().push(serving);
    };
    for (key, models) in [
        (
            "cars-people",
            vec![
                ("detector", "Vehicle detector (YOLO)"),
                ("person", "Person detector"),
            ],
        ),
        ("faces", vec![("face", "Face + eye model")]),
        ("plates", vec![("plate", "Plate reader (OCR)")]),
        (
            "race-numbers",
            vec![("text", "Text reader (OCR)"), ("plate", "Number OCR")],
        ),
    ] {
        for (needle, fallback) in models {
            let row = find(needle);
            push(
                key,
                Serving {
                    id: row
                        .map(|row| {
                            if row.file.is_empty() {
                                row.name.clone()
                            } else {
                                row.file.clone()
                            }
                        })
                        .unwrap_or_else(|| fallback.to_string()),
                    ready: row.is_some_and(|row| row.downloaded.unwrap_or(row.ready)),
                },
            );
        }
    }
    // React's bundled rows carry the plate spell-check beside the plate
    // reader; it is Conrod's own check, always here.
    push(
        "plates",
        Serving {
            id: "Plate spell-check".into(),
            ready: true,
        },
    );
    push(
        "sharpness",
        Serving {
            id: "Edge sharpness".into(),
            ready: true,
        },
    );
    if let Some(quality) = session
        .rows
        .iter()
        .find(|row| row.id.as_deref() == Some("quality"))
    {
        push(
            "sharpness",
            Serving {
                id: if quality.available == Some(false) {
                    "Quality tie-break (not available yet)".into()
                } else {
                    "Quality tie-break".into()
                },
                ready: quality.downloaded.unwrap_or(quality.ready),
            },
        );
    }
    let spotter = session.builtin_state("conrod-spotter-2b");
    let decider = session.builtin_state("conrod-decider-local");
    ServingContext {
        builtin_vision: if spotter.on && spotter.downloaded {
            vec!["conrod-spotter-2b".into()]
        } else {
            Vec::new()
        },
        builtin_decisions: if decider.on && decider.downloaded {
            vec!["conrod-decider-local".into()]
        } else {
            Vec::new()
        },
        cards: cards.to_vec(),
        bundled,
    }
}

// ── tests ─────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::mock::Mock;
    use crate::testing;
    use slint::Model;

    fn mock() -> Arc<dyn EngineApi> {
        Mock::new(None, "ai-settings")
    }

    fn loaded() -> Session {
        let engine = mock();
        let boot = engine.call("bootstrap", json!({})).expect("bootstrap");
        let status = engine
            .call("models_status", json!({}))
            .expect("models_status");
        let status: ModelsStatus = serde_json::from_value(status).expect("models_status shape");
        let mut session = Session {
            draft: serde_json::from_value(boot["settings"].clone()).expect("settings"),
            rows: status.rows.clone(),
            ..Session::default()
        };
        apply_status(&mut session, &status);
        session
    }

    #[test]
    fn the_plain_card_names_both_choices_and_their_controls() {
        testing::backend();
        let app = testing::window();
        app.global::<crate::AppState>()
            .set_page("ai-settings".into());
        let session = loaded();
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 4000.0));
        fill(&app, &session);

        for label in ["Download", "Reader", "Add service", "Finds cars & people"] {
            let found =
                i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, label)
                    .count();
            assert!(found > 0, "the plain card carries {label:?}");
        }
        let state = app.global::<AiState>();
        assert!(
            !state.get_state_line().is_empty(),
            "the state line is filled"
        );
        assert!(
            !state.get_pc_status().is_empty(),
            "the PC card has its status"
        );
        assert_eq!(state.get_helpers().row_count(), 7, "seven photo helpers");
    }

    #[test]
    fn the_size_rows_come_from_the_engine_sizes() {
        let session = loaded();
        let sizes = session.sizes.as_ref().expect("the mock sends sizes");
        let options = simple_size_options(
            &[Some(&sizes.spotter), Some(&sizes.decider)],
            sizes.free_bytes.map(|bytes| bytes as f64),
            size_choice(Some(&session.draft)),
        );
        assert_eq!(options.len(), 3, "Automatic, Best and Smaller");
        assert!(options[0].selected, "Automatic is the saved word");
        assert_eq!(options[0].size, "auto");
        assert!(options.iter().any(|option| option.recommended));
    }

    #[test]
    fn a_size_choice_writes_the_model_size_setting() {
        testing::backend();
        let app = testing::window();
        install(&app, None, None);
        let state = app.global::<AiState>();
        state.invoke_size_chosen("small".into());
        with_ctl(|ctl| {
            assert_eq!(
                ctl.session.borrow().draft.get("model_size"),
                Some(&json!("small"))
            );
        });
    }

    #[test]
    fn the_builtin_card_reads_the_engine_rows_and_packs() {
        testing::backend();
        let app = testing::window();
        let session = loaded();
        fill(&app, &session);
        let state = app.global::<AiState>();

        assert!(!state.get_spotter_row().name.is_empty());
        assert_eq!(state.get_spotter_row().id.as_str(), "conrod-spotter-2b");
        assert_eq!(state.get_decider_row().id.as_str(), "conrod-decider-local");
        // The rows are the mock's own names and figures, never ONNX file names.
        assert!(!state.get_spotter_row().needs.is_empty());
        assert!(state.get_has_packs());
        assert!(state.get_pack_rows().row_count() > 0);
        assert_eq!(state.get_pack_title().as_str(), "Reader packs");
        // Nothing the card shows is an ONNX file name.
        for words in [
            state.get_spotter_row().meta.clone(),
            state.get_spotter_row().needs.clone(),
            state.get_decider_row().meta.clone(),
            state.get_decider_row().needs.clone(),
        ] {
            assert!(!words.to_lowercase().contains(".onnx"), "{words}");
        }
    }

    #[test]
    fn the_page_has_no_advanced_fold_and_the_services_are_always_there() {
        testing::backend();
        let app = testing::window();
        app.global::<crate::AppState>()
            .set_page("ai-settings".into());
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 4000.0));
        fill(&app, &loaded());
        for label in ["Advanced", "Other helper"] {
            let found =
                i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, label)
                    .count();
            assert_eq!(found, 0, "{label:?} is gone from the page");
        }
        for label in ["External Inference", "Add service", "On this PC"] {
            let found =
                i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, label)
                    .count();
            assert!(found > 0, "the page carries {label:?}");
        }
    }

    #[test]
    fn a_pack_row_shows_its_state_and_one_action() {
        let session = loaded();
        let values = session.pack_rows();
        let rows = reader_packs(&values);
        assert!(!rows.is_empty());
        let active = active_pack_id(&session.draft, &values);
        let view = pack_state(Some(rows[0]), None, &[], active.as_deref());
        assert_eq!(view.state, "in-use", "the mock's vehicles pack reads now");
        let actions = pack_actions(Some(rows[0]), view.state, false);
        assert!(!actions.download);
        assert!(!actions.remove, "the in-use reader is not removed");
    }

    #[test]
    fn the_updates_block_appears_only_with_an_installed_model_or_an_update() {
        testing::backend();
        let app = testing::window();
        let mut session = loaded();
        fill(&app, &session);
        assert!(
            !app.global::<AiState>().get_has_updates(),
            "nothing installed, no update: the block is hidden"
        );

        let mut updates = session.updates.clone().unwrap_or_default();
        updates.enabled = true;
        updates.checked_at = Some(1_786_000_000.0);
        updates.updates = vec![conrod_view::types::ModelUpdate {
            id: "spotter:newer:v5-q8_0:5e5e".into(),
            model: "spotter".into(),
            kind: "newer_version".into(),
            name: "Conrod Spotter".into(),
            from: "v4-q8_0".into(),
            to: "v5-q8_0".into(),
            total_bytes: 2_750_000_000,
            ..Default::default()
        }];
        session.updates = Some(updates);
        fill(&app, &session);
        let state = app.global::<AiState>();
        assert!(state.get_has_updates());
        assert_eq!(state.get_update_rows().row_count(), 1);
        let row = state.get_update_rows().row_data(0).unwrap();
        assert_eq!(row.action_label.as_str(), "Update");
        assert!(row.headline.as_str().contains("Conrod Spotter"));
    }

    #[test]
    fn the_mock_install_polls_until_the_model_is_on_disk() {
        // The mock advances an install on its clock; this is the controller's
        // own truth rule: the row appearing on disk ends the wait.
        let session = loaded();
        assert!(!session.builtin_state("conrod-spotter-2b").downloaded);
        let mut session = session;
        session.rows.iter_mut().for_each(|row| {
            if row.id.as_deref() == Some("builtin-vision") {
                row.downloaded = Some(true);
            }
        });
        session.downloading = Some("conrod-spotter-2b".into());
        assert!(
            session.after_status(),
            "the row is on disk now, so polling can end"
        );
        assert!(session.downloading.is_none());
    }

    #[test]
    fn a_helper_switch_writes_every_key_it_owns() {
        testing::backend();
        let app = testing::window();
        install(&app, None, None);
        let state = app.global::<AiState>();
        state.invoke_helper_switch("plates".into(), false);
        with_ctl(|ctl| {
            assert_eq!(
                ctl.session.borrow().draft.get("read_plates"),
                Some(&json!(false))
            );
        });
        state.invoke_helper_switch("plates".into(), true);
        with_ctl(|ctl| {
            assert_eq!(
                ctl.session.borrow().draft.get("read_plates"),
                Some(&json!(true))
            );
        });
    }

    #[test]
    fn the_advanced_services_come_from_the_draft() {
        testing::backend();
        let app = testing::window();
        app.global::<crate::AppState>()
            .set_page("ai-settings".into());
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 3200.0));
        let session = loaded();
        fill(&app, &session);
        let state = app.global::<AiState>();

        assert_eq!(state.get_sharing_current().as_str(), "round_robin");
        assert!(
            state.get_sharing_hint().as_str().contains("Switched-off"),
            "the sharing hint is filled"
        );
        assert!(
            state.get_add_hint().as_str().contains("OpenCode")
                && state.get_add_hint().as_str().contains("one card per host"),
            "the tile lists what can be added: {}",
            state.get_add_hint()
        );

        assert_eq!(state.get_service_cards().row_count(), 1);
        let card = state.get_service_cards().row_data(0).unwrap();
        assert_eq!(card.key.as_str(), "opencode");
        assert_eq!(card.title.as_str(), "OpenCode");
        assert_eq!(card.tag.as_str(), "Pay per photo");
        assert!(card.enabled && card.has_thinking && card.has_decisions);
        assert_eq!(card.test_label.as_str(), "Test");
        assert_eq!(card.status.as_str(), "Not tested", "it has a key, no test yet");
        assert_eq!(card.status_tone.as_str(), "off");
        assert!(
            card.cost.as_str().contains("per photo"),
            "the cost line is priced: {}",
            card.cost
        );
        assert_eq!(card.vision_options.row_count(), 2, "None + the known model");
        assert_eq!(
            card.vision_options.row_data(1).unwrap().as_str(),
            "glm-5.3-flash"
        );
        assert_eq!(card.vision_current, 1);
        let picked = card
            .decision_options
            .row_data(card.decision_current.max(0) as usize)
            .unwrap();
        assert_eq!(picked.as_str(), "jev-1.13");
        for label in ["Test", "Edit", "Remove"] {
            let found =
                i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, label)
                    .count();
            assert!(found > 0, "the service card carries {label:?}");
        }
    }

    #[test]
    fn service_edits_write_both_service_lists() {
        testing::backend();
        let app = testing::window();
        install(&app, None, None);
        let seed = loaded();
        with_ctl(|ctl| {
            let mut session = ctl.session.borrow_mut();
            session.draft = seed.draft.clone();
            drop(session);
            ctl.show();
        });
        let state = app.global::<AiState>();

        state.invoke_sharing_picked("least_busy".into());
        with_ctl(|ctl| {
            let draft = &ctl.session.borrow().draft;
            assert_eq!(draft.get("vlm_strategy"), Some(&json!("least_busy")));
            assert_eq!(draft.get("moments_strategy"), Some(&json!("least_busy")));
        });

        state.invoke_service_key_edited("opencode".into(), "sk_new".into());
        state.invoke_service_thinking("opencode".into(), true);
        with_ctl(|ctl| {
            let draft = &ctl.session.borrow().draft;
            assert_eq!(draft["vlm_services"][0]["api_key"], json!("sk_new"));
            assert_eq!(draft["moments_services"][0]["api_key"], json!("sk_new"));
            assert_eq!(draft["vlm_services"][0]["reasoning"], json!(true));
            assert_eq!(draft["moments_services"][0]["reasoning"], json!(true));
        });

        state.invoke_service_pick_index("opencode".into(), "vision".into(), 0);
        with_ctl(|ctl| {
            assert_eq!(
                ctl.session.borrow().draft["vlm_services"][0]["model"],
                json!("none")
            );
        });
        state.invoke_service_pick_index("opencode".into(), "vision".into(), 1);
        with_ctl(|ctl| {
            assert_eq!(
                ctl.session.borrow().draft["vlm_services"][0]["model"],
                json!("glm-5.3-flash")
            );
        });

        state.invoke_dialog_open_add();
        assert!(state.get_dialog_open(), "the tile opens the dialog");
        let ollama_at = (0..state.get_dialog_types().row_count())
            .find(|at| state.get_dialog_types().row_data(*at).as_deref() == Some("ollama"))
            .expect("Ollama can be added");
        state.invoke_dialog_provider(ollama_at as i32);
        with_ctl(|ctl| {
            let draft = &ctl.session.borrow().draft;
            assert_eq!(draft["vlm_services"].as_array().unwrap().len(), 2);
            assert_eq!(
                draft["moments_services"].as_array().unwrap().len(),
                1,
                "Ollama is vision only"
            );
        });
        assert!(state.get_dialog_has_card(), "the dialog now shows its fields");
        state.invoke_dialog_confirm();
        assert!(!state.get_dialog_open(), "Add closes the dialog");
        let ollama_key = (0..state.get_service_cards().row_count())
            .filter_map(|index| state.get_service_cards().row_data(index))
            .find(|card| card.service_type.as_str() == "ollama")
            .map(|card| card.key.clone())
            .expect("the Ollama card");
        state.invoke_service_remove(ollama_key);
        with_ctl(|ctl| {
            let draft = &ctl.session.borrow().draft;
            assert_eq!(draft["vlm_services"].as_array().unwrap().len(), 1);
        });

        state.invoke_helper_more("plates".into());
        assert_eq!(state.get_open_helper_popup().as_str(), "plates");
        state.invoke_escape_pressed();
        assert_eq!(state.get_open_helper_popup().as_str(), "");

        state.invoke_seat_changed("identify_vision_workers".into(), 5.0);
        with_ctl(|ctl| {
            assert_eq!(
                ctl.session.borrow().draft.get("identify_vision_workers"),
                Some(&json!(5))
            );
        });
    }

    fn open_with_the_mock_draft() -> (crate::App, Session) {
        testing::backend();
        let app = testing::window();
        install(&app, None, None);
        let seed = loaded();
        with_ctl(|ctl| {
            ctl.session.borrow_mut().draft = seed.draft.clone();
            ctl.show();
        });
        (app, seed)
    }

    #[test]
    fn cancel_puts_every_service_the_dialog_touched_back() {
        let (app, seed) = open_with_the_mock_draft();
        let state = app.global::<AiState>();
        let before = (
            seed.draft["vlm_services"].clone(),
            seed.draft["moments_services"].clone(),
        );
        state.invoke_dialog_open_add();
        let gemini = (0..state.get_dialog_types().row_count())
            .find(|at| state.get_dialog_types().row_data(*at).as_deref() == Some("gemini"))
            .unwrap();
        state.invoke_dialog_provider(gemini as i32);
        state.invoke_service_key_edited(
            state.get_dialog_card().key,
            "typed-in-the-dialog".into(),
        );
        assert!(state.get_dialog_can_confirm(), "a key makes Add possible");
        with_ctl(|ctl| {
            assert_eq!(ctl.session.borrow().draft["vlm_services"].as_array().unwrap().len(), 2);
        });
        state.invoke_dialog_dismissed();
        assert!(!state.get_dialog_open());
        with_ctl(|ctl| {
            let draft = &ctl.session.borrow().draft;
            assert_eq!((draft["vlm_services"].clone(), draft["moments_services"].clone()), before);
        });
        assert_eq!(state.get_service_cards().row_count(), 1, "no half-added card is left");
    }

    #[test]
    fn edit_opens_on_the_service_and_cancel_undoes_the_edit() {
        let (app, _seed) = open_with_the_mock_draft();
        let state = app.global::<AiState>();
        state.invoke_dialog_open_edit("opencode".into());
        assert!(state.get_dialog_open() && state.get_dialog_edit());
        assert_eq!(state.get_dialog_card().key.as_str(), "opencode");
        assert_eq!(state.get_dialog_confirm_text().as_str(), "Save");
        state.invoke_service_key_edited("opencode".into(), "sk_edit".into());
        with_ctl(|ctl| {
            assert_eq!(ctl.session.borrow().draft["vlm_services"][0]["api_key"], json!("sk_edit"));
        });
        state.invoke_dialog_dismissed();
        with_ctl(|ctl| {
            assert_ne!(
                ctl.session.borrow().draft["vlm_services"][0]["api_key"],
                json!("sk_edit"),
                "Cancel puts the key back"
            );
        });
    }

    #[test]
    fn a_service_with_no_key_cannot_be_added_and_the_picked_one_leaves_the_list() {
        let (app, _seed) = open_with_the_mock_draft();
        let state = app.global::<AiState>();
        state.invoke_dialog_open_add();
        assert!(!state.get_dialog_has_card(), "nothing is picked yet");
        assert!(!state.get_dialog_can_confirm());
        let types: Vec<String> = (0..state.get_dialog_types().row_count())
            .filter_map(|at| state.get_dialog_types().row_data(at))
            .map(|id| id.to_string())
            .collect();
        assert!(!types.contains(&"opencode".to_string()), "OpenCode is already added");
        assert!(types.contains(&"ollama".to_string()), "Ollama is one card per host");
        let openrouter = types.iter().position(|id| id == "openrouter").unwrap();
        state.invoke_dialog_provider(openrouter as i32);
        assert!(state.get_dialog_has_card());
        assert!(!state.get_dialog_can_confirm(), "no key yet");
        assert_eq!(state.get_dialog_card().status.as_str(), "Key missing");
        assert_eq!(state.get_dialog_type_current(), openrouter as i32);
    }

    #[test]
    fn a_card_says_how_it_is_doing_in_a_word() {
        let (app, _seed) = open_with_the_mock_draft();
        let state = app.global::<AiState>();
        let word = |state: &AiState| state.get_service_cards().row_data(0).unwrap().status.to_string();
        assert_eq!(word(&state), "Not tested");
        state.invoke_service_key_edited("opencode".into(), "".into());
        assert_eq!(word(&state), "Key missing");
        state.invoke_service_key_edited("opencode".into(), "sk".into());
        assert_eq!(word(&state), "Not tested");
        with_ctl(|ctl| {
            apply_test_outcome(
                &mut ctl.session.borrow_mut(),
                "opencode",
                conrod_view::ai_card::CheckOutcome { ready: true, reason: String::new() },
            );
            ctl.show();
        });
        assert_eq!(word(&state), "Connected");
        state.invoke_service_enabled("opencode".into(), false);
        assert_eq!(word(&state), "Off");
    }

    #[test]
    fn a_test_outcome_moves_the_button_and_remembers_the_verdict() {
        let mut session = loaded();
        apply_test_outcome(
            &mut session,
            "opencode",
            conrod_view::ai_card::check_outcome(Some(&json!({ "ok": true })), None),
        );
        assert_eq!(
            session.testing.get("opencode").map(String::as_str),
            Some("ok")
        );
        assert_eq!(session.tested.get("opencode"), Some(&true));

        apply_test_outcome(
            &mut session,
            "opencode",
            conrod_view::ai_card::check_outcome(
                Some(&json!({ "ok": false, "error": "bad key" })),
                None,
            ),
        );
        assert_eq!(
            session.testing.get("opencode").map(String::as_str),
            Some("fail")
        );
        assert_eq!(
            session.test_error.get("opencode").map(String::as_str),
            Some("bad key")
        );
        assert_eq!(session.tested.get("opencode"), Some(&false));
    }

    #[test]
    fn helper_rows_carry_their_model_lines_and_popup() {
        testing::backend();
        let app = testing::window();
        let session = loaded();
        fill(&app, &session);
        let state = app.global::<AiState>();
        let helpers = state.get_helpers();
        let row = |id: &str| {
            (0..helpers.row_count())
                .filter_map(|index| helpers.row_data(index))
                .find(|row| row.id.as_str() == id)
                .unwrap_or_else(|| panic!("helper {id}"))
        };
        let plates = row("plates");
        assert!(plates.rest_count >= 1, "plates serves two models");
        assert!(plates.model_more_label.as_str().contains("more"));
        let all: Vec<String> = (0..plates.model_all.row_count())
            .filter_map(|index| plates.model_all.row_data(index))
            .map(|name| name.to_string())
            .collect();
        assert!(
            all.iter().any(|name| name == "Plate spell-check"),
            "the popup lists every model: {all:?}"
        );
        let moments = row("moments");
        assert!(
            moments
                .model_head
                .as_str()
                .contains("jev-1.13 via OpenCode"),
            "moments names its cloud judge: {}",
            moments.model_head
        );
    }

    #[test]
    fn the_ocr_helpers_read_off_when_the_ocr_stage_is_off() {
        testing::backend();
        let app = testing::window();
        let mut session = loaded();
        session
            .draft
            .insert("identify_ocr".into(), serde_json::json!(false));
        fill(&app, &session);
        let state = app.global::<AiState>();
        let helpers = state.get_helpers();
        let row = |id: &str| {
            (0..helpers.row_count())
                .filter_map(|index| helpers.row_data(index))
                .find(|row| row.id.as_str() == id)
                .unwrap_or_else(|| panic!("helper {id}"))
        };
        assert!(!row("plates").on, "the OCR stage is off");
        assert!(!row("race-numbers").on, "the OCR stage is off");
        // A helper outside OCR is untouched.
        assert!(row("sharpness").on);
    }

    #[test]
    fn seats_appear_only_when_both_models_run_locally() {
        testing::backend();
        let app = testing::window();
        let mut session = loaded();
        fill(&app, &session);
        let state = app.global::<AiState>();
        assert!(
            !state.get_concurrency_visible(),
            "a cloud OpenCode card shows no seats"
        );

        seed_both_local(&mut session);
        fill(&app, &session);
        assert!(state.get_concurrency_visible());
        assert!(state.get_seats_visible());
        assert_eq!(state.get_seats().row_count(), 2);
        let decision = state.get_seats().row_data(0).unwrap();
        assert_eq!(decision.key.as_str(), "identify_decision_workers");
        assert_eq!(decision.value, 1);
        let vision = state.get_seats().row_data(1).unwrap();
        assert_eq!(vision.key.as_str(), "identify_vision_workers");
        assert_eq!(vision.value, 2);
    }
}
