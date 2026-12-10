//! The AI settings card (`--page ai-settings`, lane L52a).
//!
//! The plain view and the built-in model card, filled from the engine's own
//! answers: `bootstrap` for the settings draft and `models_status` for the
//! model rows, reader packs, sizes, updates and the install tracker. The words
//! and the decisions are conrod-view's (`ai_card`, `model_size`,
//! `model_updates`); this module is the controller: it loads, polls while an
//! install runs, sends the install commands, and puts the result on `AiState`.
//!
//! The advanced services body is L52b's; the fold here hosts only the
//! built-in card, which L52a owns.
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
    active_pack_id, brief_reason, builtin_row_id, builtin_row_states, builtin_vision_enabled,
    cards_from_draft, choice_line, choice_state, decision_services, download_all_ids,
    download_all_label, download_progress, helper_view, local_judge_enabled, local_model_needs,
    moments_status, needs_line, online_choice, pack_actions, pack_needs_line, pack_reads,
    pack_state, packs_busy, pc_choice, plain_size, pool_count, reader_options, reader_packs,
    serving_for,
    set_builtin_vision, simple_controls, summary_text, vision_services, vram_notice,
    vram_words, BuiltinRowState, Card, HelperFacts, Install as HelperInstall, OnlineHelper,
    PackInstall, PcChoiceOptions, PcState, PoolContext, Serving, ServingContext, VramFacts,
    VramWarn, HELPERS, PACK_AUTO, PACK_SECTION, BUILTIN,
};
use conrod_view::decider::size_words;
use conrod_view::engine_text::engine_text_str;
use conrod_view::i18n::t;
use conrod_view::model_size::{
    auto_row, largest_need, recommend_for_card, set_size, simple_size_options, size_choice,
    size_download_ids, size_option, size_row, size_state_word, size_to_install,
    other_size_to_remove, SizeRowOptions, SIZES,
};
use conrod_view::model_updates::updates_view;
use conrod_view::types::{
    IdentifyVram, InstallInfo, ModelInfo, ModelSizeModel, ModelSizes,
    ModelUpdates, ModelsStatus, Settings,
};
use serde_json::{json, Value};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::{
    AiHelperRow, AiModelRow, AiPackRow, AiServiceRow, AiSizeRow, AiState, AiUpdateRow, App,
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
    advanced: bool,
}

impl Session {
    fn settings(&self) -> Settings {
        self.draft.clone()
    }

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
            || (self
                .install
                .as_ref()
                .is_some_and(|install| {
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
            || self.updates.as_ref().is_some_and(|updates| updates.checking)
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
        advanced: state == Some("advanced"),
        ..Session::default()
    };
    let ctl = Rc::new(Ctl {
        app: app.as_weak(),
        exec: engine.map(Exec::new),
        session: RefCell::new(session),
        timer: RefCell::new(slint::Timer::default()),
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
            let ids = ctl
                .session
                .borrow()
                .pc_download_ids()
                .unwrap_or_default();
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
            let model = if card == "spotter" { "spotter" } else { "decider" };
            let option = ctl
                .session
                .borrow()
                .sizes
                .as_ref()
                .map(|sizes| if model == "spotter" { &sizes.spotter } else { &sizes.decider })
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
            let model = if card == "spotter" { "spotter" } else { "decider" };
            run_command(
                &ctl,
                "remove_model_size",
                json!({ "model": model, "size": size.to_string() }),
            );
        });
    }
    {
        let ctl = ctl.clone();
        state.on_advanced_toggle(move || {
            let open = {
                let mut session = ctl.session.borrow_mut();
                session.advanced = !session.advanced;
                session.advanced
            };
            if let Some(app) = ctl.app.upgrade() {
                app.global::<AiState>().set_advanced_open(open);
            }
            ctl.show();
        });
    }
    {
        let ctl = ctl.clone();
        state.on_open_advanced(move || {
            ctl.session.borrow_mut().advanced = true;
            if let Some(app) = ctl.app.upgrade() {
                app.global::<AiState>().set_advanced_open(true);
            }
            ctl.show();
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
            _ => {
                ctl.session.borrow_mut().advanced = true;
                if let Some(app) = ctl.app.upgrade() {
                    app.global::<AiState>().set_advanced_open(true);
                }
            }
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
            let size = size_to_install(choice, Some(&sizes.spotter), sizes.free_bytes.map(|b| b as f64))?;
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
            if let Some(size) = size_to_install(choice, Some(&sizes.spotter), sizes.free_bytes.map(|b| b as f64)) {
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
                fill(app, &ctl.session.borrow());
                refresh(ctl);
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
    let draft = session.settings();
    let cards = cards_of(&draft);

    state.set_advanced_open(session.advanced);
    state.set_builtin_name(one(BUILTIN.name).into());
    state.set_builtin_tag(one(BUILTIN.tag).into());
    state.set_builtin_note(one(BUILTIN.note).into());
    state.set_builtin_cost(one("Free. Nothing is uploaded.").into());

    fill_plain(&state, session, &cards);
    fill_builtin(&state, session);
    fill_packs(&state, session);
    fill_updates(&state, session);
    fill_helpers(&state, session, &cards);
    fill_summary(&state, session, &cards);
}

fn cards_of(draft: &Settings) -> Vec<Card> {
    cards_from_draft(draft)
        .into_iter()
        .map(|card| Card {
            key: card.key,
            service_type: card.service_type,
            enabled: card.enabled,
            reasoning: card.reasoning,
            vision_sel: card.vision_sel,
            decision_sel: card.decision_sel,
            api_key: card.api_key,
            host: card.host,
            ..Card::default()
        })
        .collect()
}

fn fill_plain(state: &AiState, session: &Session, cards: &[Card]) {
    let spotter = session.builtin_state("conrod-spotter-2b");
    let pc_running = session.pc_running();
    let pc_prog = session.pc_progress();
    let pc_engine_row = session.engine_row("conrod-spotter-2b");

    let pc_spot = session.sizes.as_ref().and_then(|sizes| {
        let choice = size_choice(Some(&session.draft));
        let size = size_to_install(choice, Some(&sizes.spotter), sizes.free_bytes.map(|b| b as f64))?;
        size_option(Some(&sizes.spotter), size)
    });
    let pc_needs = match pc_spot {
        Some(option) => (
            conrod_view::model_size::size_download_bytes(Some(option)),
            option.vram_bytes as f64,
        ),
        None => local_model_needs(
            "conrod-spotter-2b",
            pc_engine_row.and_then(|row| serde_json::to_value(row).ok()).as_ref(),
        ),
    };
    let pc_size = if pc_needs.0 > 0.0 {
        Some(plain_size(pc_needs.0))
    } else {
        None
    };

    let models = session.sizes.as_ref().map(|sizes| vec![Some(&sizes.spotter), Some(&sizes.decider)]);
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
            recommend_for_card(sizes.free_bytes.map(|b| b as f64), &[Some(&sizes.spotter), Some(&sizes.decider)])
        } else {
            Some(word)
        }
    });
    let both_vram = chosen_size
        .and_then(|size| models.as_ref().map(|models| largest_need(models, size)))
        .unwrap_or(0.0);
    let vram_word = if both_vram > 0.0 { vram_words(both_vram) } else { String::new() };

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
        vram: if vram_word.is_empty() { None } else { Some(vram_word.as_str()) },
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

    state.set_online_in_use(online.active);
    state.set_has_online_services(!online.services.is_empty());
    let services: Vec<AiServiceRow> = online
        .services
        .iter()
        .map(|service| AiServiceRow {
            name: service.name.into(),
            local: service.local,
            cost: service.cost.clone().into(),
            needs_key: service.needs_key,
        })
        .collect();
    state.set_online_services(model(services));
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
                with("Moments are judged by {helper}", "helper", moments.label.clone()),
                one(". The download below is only for this PC's local model.")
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
            recommend_for_card(session.sizes.as_ref().and_then(|s| s.free_bytes).map(|b| b as f64), &[Some(model)])
                .unwrap_or("small")
        } else {
            choice
        }
    });
    let sized = size_target.and_then(|target| size_model.and_then(|model| size_option(Some(model), target)));
    let decisions = card_id == "conrod-decider-local";
    let on_disk = if decisions {
        state.downloaded || sized.is_some_and(|option| option.installed)
    } else {
        state.downloaded
    };
    let in_use = if decisions {
        state.on
            && (size_model.is_none()
                || sized.is_some_and(|option| option.installed))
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
        action = if failed.is_some() { "retry" } else { "download" };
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
    state.set_reader_hint(one("Applies to every album. An album's shoot type still decides unless you pick one here.").into());
    state.set_pack_licence(one("Each under its own licence.").into());

    let options = reader_options(&values);
    let word = session
        .draft
        .get("vlm_pack")
        .and_then(Value::as_str)
        .unwrap_or(PACK_AUTO)
        .trim()
        .to_string();
    let word = if word.is_empty() { PACK_AUTO.to_string() } else { word };
    let current = options.iter().position(|option| option.id == word).unwrap_or(0);
    state.set_reader_options(model(options.iter().map(|option| option.id.clone().into()).collect()));
    state.set_reader_labels(model(options.iter().map(|option| option.name.clone().into()).collect()));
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
            let view = pack_state(Some(row), pack_install.as_ref(), &session.queue, active.as_deref());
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
                name: row
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .into(),
                state: view.state.into(),
                word: view.word.into(),
                reads: pack_reads(Some(row)).into(),
                meta: if known {
                    pack_needs_line(Some(row), row.get("downloaded").and_then(Value::as_bool) == Some(true))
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
            let installing = row.state == "installing" || pending.as_deref() == Some(row.id.as_str());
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
    let summary = summary_text(&ctx);
    state.set_summary_dot(summary.dot.into());
    state.set_summary_text(summary.text.into());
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
            AiHelperRow {
                id: helper.id.into(),
                title: one(helper.title).into(),
                desc: one(helper.desc).into(),
                on,
                word: view.word.into(),
                tone: view.tone.into(),
                reason: view.reason.into(),
                note: view.note,
                action_kind: view.action.as_ref().map(|action| action.kind).unwrap_or("").into(),
                action_label: view.action.map(|action| action.label).unwrap_or_default().into(),
            }
        })
        .collect();
    state.set_helpers(model(rows));
}

fn helper_on(draft: &Settings, id: &str) -> bool {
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
            let size = size_to_install(choice, Some(&sizes.spotter), sizes.free_bytes.map(|b| b as f64))?;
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
        ("cars-people", vec![("detector", "Vehicle detector (YOLO)"), ("person", "Person detector")]),
        ("faces", vec![("face", "Face + eye model")]),
        ("plates", vec![("plate", "Plate reader (OCR)")]),
        ("race-numbers", vec![("text", "Text reader (OCR)"), ("plate", "Number OCR")]),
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
    push(
        "sharpness",
        Serving {
            id: "Edge sharpness".into(),
            ready: true,
        },
    );
    if let Some(quality) = session.rows.iter().find(|row| row.id.as_deref() == Some("quality")) {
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
        let status = engine.call("models_status", json!({})).expect("models_status");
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
        fill(&app, &session);
        app.global::<AiState>().set_advanced_open(false);

        for label in ["Download", "Reader", "Advanced", "Finds cars & people"] {
            let found = i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, label)
                .count();
            assert!(found > 0, "the plain card carries {label:?}");
        }
        let state = app.global::<AiState>();
        assert!(!state.get_state_line().is_empty(), "the state line is filled");
        assert!(!state.get_pc_status().is_empty(), "the PC card has its status");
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
    fn the_advanced_state_opens_the_fold_with_the_builtin_card() {
        testing::backend();
        let app = testing::window();
        install(&app, None, Some("advanced"));
        assert!(app.global::<AiState>().get_advanced_open());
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
        assert!(session.after_status(), "the row is on disk now, so polling can end");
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
            assert_eq!(ctl.session.borrow().draft.get("read_plates"), Some(&json!(false)));
        });
        state.invoke_helper_switch("plates".into(), true);
        with_ctl(|ctl| {
            assert_eq!(ctl.session.borrow().draft.get("read_plates"), Some(&json!(true)));
        });
    }
}
