//! The Settings page (`--page settings`).
//!
//! React's `Settings.tsx` with `SettingsFields.tsx`: the draft settings map,
//! the dirty counts, the tab keys, search, and save/discard. The catalogue of
//! tabs, sections and fields is `conrod_view::settings`; this module only
//! arranges it for the Slint page and holds the draft the person edits.
//!
//! L51a fills the page frame and the ordinary field rows. The Maintenance,
//! About and Advanced tab bodies are L51b's, in `settings_extra.rs`; the AI
//! card (L52) and the Lightroom bridge card (L53) are other lanes'.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use conrod_view::settings as catalog;
use serde_json::{Map, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::bridge::exec::Exec;
use crate::models::{kept, kept_by, kept_list};
use crate::prefs::Prefs;
use crate::screens::{ai_settings, lightroom, programs, settings_extra};
use crate::{
    App, AppState, SettingsCardCol, SettingsCardData, SettingsNavRow, SettingsRowData,
    SettingsState,
};

/// One option of the shoot-type picker: the engine id and the words shown.
struct Preset {
    id: String,
    label: String,
}

thread_local! {
    static LIVE: RefCell<std::sync::Weak<Mutex<Controller>>> =
        const { RefCell::new(std::sync::Weak::new()) };
}

struct Controller {
    saved: Map<String, Value>,
    draft: Map<String, Value>,
    active: String,
    query: String,
    /// Advanced groups the person has opened.
    open: std::collections::BTreeSet<String>,
    dev_home: String,
    dev_path: String,
}

/// The page's handle: what stays alive between its callbacks, and the one
/// call that needs the engine after it opens.
#[derive(Clone)]
pub struct SettingsScreen {
    ctl: Arc<Mutex<Controller>>,
}

/// Fill the page's models and wire its actions. `tab` is `--tab`: a nav id or
/// an old tab id (`identification`, `system`); `seed` is the settings map the
/// page starts from (the mock's, on a `--mock` run); `prefs` is the page's
/// handle on `ui-prefs.json` for the Display rows.
pub fn install(
    app: &App,
    tab: Option<&str>,
    seed: Option<Value>,
    exec: Rc<RefCell<Option<Exec>>>,
    prefs: Rc<RefCell<Prefs>>,
) -> SettingsScreen {
    let seed = seed.unwrap_or_else(|| {
        serde_json::to_value(conrod_core::settings::Settings::default())
            .unwrap_or_else(|_| Value::Object(Map::new()))
    });
    let map = seed.as_object().cloned().unwrap_or_default();
    let active = tab
        .map(catalog::resolve_nav)
        .map(|nav| nav.id)
        .unwrap_or("general")
        .to_string();
    let dev = app.global::<AppState>().get_dev();
    let root = conrod_core::settings::data_root();
    let ctl = Arc::new(Mutex::new(Controller {
        saved: map.clone(),
        draft: map,
        active,
        query: String::new(),
        open: std::collections::BTreeSet::new(),
        dev_home: if dev {
            conrod_view::dev_info::display_home(Some(&root.to_string_lossy()))
        } else {
            String::new()
        },
        dev_path: if dev {
            root.to_string_lossy().into_owned()
        } else {
            String::new()
        },
    }));
    ctl.lock().unwrap_or_else(|e| e.into_inner()).push(app);
    LIVE.with(|live| *live.borrow_mut() = Arc::downgrade(&ctl));

    let state = app.global::<SettingsState>();

    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_pick(move |id| {
            if let Some(app) = weak.upgrade() {
                {
                    let mut ctl = ctl.lock().unwrap_or_else(|e| e.into_inner());
                    ctl.pick(&id);
                    ctl.push(&app);
                }
                shown(&app);
            }
        });
    }
    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_nav_key(move |key| {
            if let Some(app) = weak.upgrade() {
                {
                    let mut ctl = ctl.lock().unwrap_or_else(|e| e.into_inner());
                    ctl.nav_key(&key);
                    ctl.push(&app);
                }
                shown(&app);
            }
        });
    }
    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_search_asked(move |words| {
            if let Some(app) = weak.upgrade() {
                let mut ctl = ctl.lock().unwrap_or_else(|e| e.into_inner());
                ctl.query = words.to_string();
                ctl.push(&app);
            }
        });
    }
    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_clear_search(move || {
            if let Some(app) = weak.upgrade() {
                let mut ctl = ctl.lock().unwrap_or_else(|e| e.into_inner());
                ctl.query.clear();
                ctl.push(&app);
            }
        });
    }
    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_edited(move |key, words| {
            if let Some(app) = weak.upgrade() {
                let mut ctl = ctl.lock().unwrap_or_else(|e| e.into_inner());
                ctl.set_value(&key, Value::String(words.to_string()));
                ctl.push(&app);
            }
        });
    }
    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_numbered(move |key, value| {
            if let Some(app) = weak.upgrade() {
                let value = {
                    let mut ctl = ctl.lock().unwrap_or_else(|e| e.into_inner());
                    ctl.set_number(&key, value);
                    ctl.push(&app);
                    ctl.draft.get(key.as_str()).cloned()
                };
                // Changed from a search, the AI models card shows it too.
                if let Some(value) = value {
                    ai_settings::mirror_value(&app, &key, value);
                }
            }
        });
    }
    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_toggled(move |key, on| {
            if let Some(app) = weak.upgrade() {
                {
                    let mut ctl = ctl.lock().unwrap_or_else(|e| e.into_inner());
                    ctl.set_value(&key, Value::Bool(on));
                    ctl.push(&app);
                }
                // The AI models card keeps its own copy of the draft: a stage
                // switch made here shows on its Photo helpers at once.
                ai_settings::mirror_value(&app, &key, Value::Bool(on));
            }
        });
    }
    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_selected(move |key, option| {
            if let Some(app) = weak.upgrade() {
                let value = {
                    let mut ctl = ctl.lock().unwrap_or_else(|e| e.into_inner());
                    ctl.choose(&key, &option);
                    ctl.push(&app);
                    ctl.draft.get(key.as_str()).cloned()
                };
                if let Some(value) = value {
                    ai_settings::mirror_value(&app, &key, value);
                }
            }
        });
    }
    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_folded(move |id| {
            if let Some(app) = weak.upgrade() {
                let mut ctl = ctl.lock().unwrap_or_else(|e| e.into_inner());
                if !ctl.open.remove(id.as_str()) {
                    ctl.open.insert(id.to_string());
                }
                ctl.push(&app);
            }
        });
    }
    {
        let ctl = ctl.clone();
        let exec = exec.clone();
        let weak = app.as_weak();
        state.on_save(move || {
            let Some(app) = weak.upgrade() else { return };
            let (sent, changes) = {
                let ctl = ctl.lock().unwrap_or_else(|e| e.into_inner());
                let changes = catalog::changes(&ctl.draft, &ctl.saved);
                (ctl.draft.clone(), Value::Object(changes))
            };
            let exec = exec.borrow();
            let Some(exec) = exec.as_ref() else {
                // No engine in this run (the headless page): the draft is the
                // saved map, so the bar still settles.
                let saved = Value::Object(sent.clone());
                return settled(&app, &saved, Some(&sent));
            };
            exec.call(
                &app,
                "save_settings",
                changes,
                move |app, result| match result {
                    Ok(saved) => settled(app, &saved, Some(&sent)),
                    Err(error) => {
                        eprintln!("Conrod: saving settings: {error}");
                        crate::toast(app, &format!("Could not save settings: {error}"), true);
                    }
                },
            );
        });
    }
    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_discard(move || {
            if let Some(app) = weak.upgrade() {
                let mut ctl = ctl.lock().unwrap_or_else(|e| e.into_inner());
                ctl.draft = ctl.saved.clone();
                let saved = Value::Object(ctl.saved.clone());
                ctl.push(&app);
                ai_settings::adopt_settings(&app, &saved);
            }
        });
    }
    {
        let weak = app.as_weak();
        state.on_open_page(move |key| {
            let (Some(app), Some(page)) = (weak.upgrade(), catalog::page_of(&key)) else {
                return;
            };
            app.global::<crate::Shell>().invoke_set_page(page.into());
        });
    }
    {
        let ctl = ctl.clone();
        state.on_open_data_folder(move || {
            let path = ctl
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .dev_path
                .clone();
            if !path.is_empty() {
                let _ = crate::open::open_path(&path);
            }
        });
    }
    {
        // Another view's edit (the AI card's model size, services, packs and
        // helpers): a key and its JSON, merged into the draft like any row,
        // so the save bar counts it and Save carries it (L36a).
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_value_set(move |key, text| {
            let Ok(value) = serde_json::from_str::<Value>(&text) else {
                return;
            };
            if let Some(app) = weak.upgrade() {
                let mut ctl = ctl.lock().unwrap_or_else(|e| e.into_inner());
                ctl.draft.insert(key.to_string(), value);
                ctl.push(&app);
            }
        });
    }
    {
        // The Advanced tab's moves hand a whole order back:
        // it is the same draft field a text row would edit.
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_ordered(move |key, order| {
            if let Some(app) = weak.upgrade() {
                let mut ctl = ctl.lock().unwrap_or_else(|e| e.into_inner());
                let list = order
                    .iter()
                    .map(|stage| Value::String(stage.to_string()))
                    .collect();
                ctl.set_value(&key, Value::Array(list));
                ctl.push(&app);
            }
        });
    }

    // The Maintenance, About and Advanced bodies (L51b), and the Lightroom
    // plug-in card (L53b).
    lightroom::install(app, exec.clone());
    settings_extra::install(app, exec.clone(), prefs);

    SettingsScreen { ctl }
}

/// The page came up, or another of its tabs did: what that tab says about the
/// library and the programs beside Conrod is read again.
pub fn shown(app: &App) {
    let Some(ctl) = LIVE.with(|live| live.borrow().upgrade()) else {
        return;
    };
    let (active, saved) = {
        let ctl = ctl.lock().unwrap_or_else(|e| e.into_inner());
        (ctl.active.clone(), ctl.saved.clone())
    };
    if active == "lightroom" {
        programs::look(app);
        lightroom::load(app);
    } else {
        settings_extra::shown(app, &active, &saved);
    }
}

/// The engine saved the library's settings for another part of the window: the
/// setup, or a count of workers. Every part that keeps a copy takes the new ones.
/// What is changed on this page and not saved yet stays changed.
pub fn saved(app: &App, settings: &Value) {
    settled(app, settings, None);
}

/// The settings as they are saved.
pub fn current() -> Option<Value> {
    let ctl = LIVE.with(|live| live.borrow().upgrade())?;
    let saved = ctl.lock().unwrap_or_else(|e| e.into_inner()).saved.clone();
    Some(Value::Object(saved))
}

/// [`saved`], after this page's own save of `sent` too.
fn settled(app: &App, settings: &Value, sent: Option<&Map<String, Value>>) {
    if let Some(ctl) = LIVE.with(|live| live.borrow().upgrade()) {
        let mut ctl = ctl.lock().unwrap_or_else(|e| e.into_inner());
        ctl.accept_saved(settings, sent);
        ctl.push(app);
        let draft = Value::Object(ctl.draft.clone());
        drop(ctl);
        ai_settings::adopt_settings(app, &draft);
    }
    programs::settings_saved(app, settings);
    crate::screens::review::settings_saved(settings);
}

/// Another photo program is known to be here, or none is any more.
pub(super) fn programs_changed(app: &App) {
    let Some(ctl) = LIVE.with(|live| live.borrow().upgrade()) else {
        return;
    };
    let ctl = ctl.lock().unwrap_or_else(|e| e.into_inner());
    ctl.push(app);
    if ctl.active == "lightroom" {
        lightroom::load(app);
    }
}

/// Whether a setting is about something this computer has. Lightroom that is
/// found here needs nobody to say that it is used.
fn applies(key: &str) -> bool {
    let programs = programs::known();
    match key {
        "greycard_sync" => programs.greycard.cli_found,
        "use_lightroom" => !programs.lightroom.found,
        _ => true,
    }
}

impl SettingsScreen {
    /// Read the engine's settings once it is open and put them on the page.
    /// The mock's seed already matches, so a snapshot is stable either way.
    pub fn load(&self, app: &App, exec: &Exec) {
        let ctl = self.ctl.clone();
        exec.call(
            app,
            "bootstrap",
            Value::Object(Map::new()),
            move |app, result| {
                let Ok(value) = result else { return };
                let Some(settings) = value.get("settings") else {
                    return;
                };
                let shared = ctl.clone();
                {
                    let mut ctl = ctl.lock().unwrap_or_else(|e| e.into_inner());
                    ctl.adopt(settings);
                    ctl.push(app);
                }
                // The Lightroom setting as saved: whether Conrod listens for
                // the plug-in's requests from the first tick.
                programs::settings_saved(app, settings);
                ai_settings::adopt_settings(app, settings);
                // The update card's install kind and library numbers, the known
                // count and the cache reading come from the same answer; the
                // follow-up calls find the command pool through the controller.
                let ctl = shared.lock().unwrap_or_else(|e| e.into_inner());
                settings_extra::load(app, &value, &ctl.draft, &ctl.saved);
                drop(ctl);
                // The Lightroom plug-in's state on disk, now that the engine is open.
                lightroom::load(app);
            },
        );
    }
}

impl Controller {
    fn pick(&mut self, id: &str) {
        self.active = catalog::resolve_nav(id).id.to_string();
        self.query.clear();
    }

    fn nav_key(&mut self, key: &str) {
        let ids = self.visible_ids();
        if ids.is_empty() {
            return;
        }
        let at = ids.iter().position(|id| *id == self.active).unwrap_or(0) as i64;
        let n = ids.len() as i64;
        let next = match key {
            "down" => (at + 1) % n,
            "up" => (at - 1 + n) % n,
            "home" => 0,
            "end" => n - 1,
            _ => return,
        };
        self.active = ids[next as usize].to_string();
        self.query.clear();
    }

    fn visible_ids(&self) -> Vec<&'static str> {
        catalog::NAV.iter().map(|nav| nav.id).collect()
    }

    fn set_value(&mut self, key: &str, value: Value) {
        if self.draft.contains_key(key) {
            self.draft.insert(key.to_string(), value);
        }
    }

    /// One of the choices of the row `key`.
    fn choose(&mut self, key: &str, option: &str) {
        if key == "blur_strictness" {
            let level = (!option.is_empty()).then_some(option);
            catalog::choose_strictness(&mut self.draft, level);
        } else {
            self.set_value(key, Value::String(option.to_string()));
        }
    }

    /// A number as the window holds it. One that counts something stays whole,
    /// and the others are the ones that were typed: 1.1, not 1.10000002.
    fn set_number(&mut self, key: &str, value: f32) {
        let value = (f64::from(value) * 1e4).round() / 1e4;
        let counts = |now: &Value| now.is_i64() || now.is_u64();
        let value = if self.draft.get(key).is_some_and(counts) {
            Value::from(value.round() as i64)
        } else {
            Value::from(value)
        };
        self.set_value(key, value);
    }

    fn adopt(&mut self, value: &Value) {
        if let Some(map) = value.as_object() {
            self.saved = map.clone();
            self.draft = map.clone();
        }
    }

    /// Take the settings the engine saved. An edit made since `sent` went out
    /// stays, as does any edit when it was not this page that saved.
    fn accept_saved(&mut self, value: &Value, sent: Option<&Map<String, Value>>) {
        let edits = catalog::changes(&self.draft, sent.unwrap_or(&self.saved));
        if let Some(map) = value.as_object().filter(|map| !map.is_empty()) {
            self.saved = map.clone();
        }
        self.draft = self.saved.clone();
        self.draft.extend(edits);
    }

    // ---- what the page shows -------------------------------------------

    fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    fn nav_rows(&self) -> Vec<SettingsNavRow> {
        let dirty = catalog::dirty_nav(&self.draft, &self.saved);
        catalog::NAV
            .iter()
            .map(|nav| SettingsNavRow {
                id: nav.id.into(),
                label: nav.label.into(),
                hint: nav.hint.into(),
                dirty: *dirty.get(nav.id).unwrap_or(&0) as i32,
                selected: !self.searching() && self.active == nav.id,
            })
            .collect()
    }

    fn cards(&self) -> Vec<SettingsCardData> {
        if self.searching() {
            return self.search_cards();
        }
        catalog::SECTIONS
            .iter()
            .filter(|section| catalog::nav_of_section(section.id, section.tab) == self.active)
            .filter(|section| self.shown(section.id))
            .map(|section| self.card(section, None))
            .collect()
    }

    /// Sections this lane draws. The AI models card is L52's. The identify
    /// workflow is drawn by the Advanced tab itself (L51b), with the stage
    /// list React has, so it is not one of the generic cards. Lightroom has the
    /// plug-in's card (L53) where it is on this computer.
    fn shown(&self, section: &str) -> bool {
        match section {
            "ai-models" | "identify-workflow" => false,
            "lightroom" => applies("use_lightroom"),
            _ => true,
        }
    }

    fn search_hits(&self) -> Vec<catalog::SearchHit> {
        // The hit type is borrowed from the catalogue; keep the keys only.
        catalog::search_fields(&self.query)
            .into_iter()
            .filter(|hit| {
                catalog::field_of(hit.key).is_some_and(|field| field.is_in(&self.draft))
                    && ai_settings::offers(hit.key)
                    && applies(hit.key)
            })
            .collect()
    }

    fn search_cards(&self) -> Vec<SettingsCardData> {
        let hits = self.search_hits();
        catalog::SECTIONS
            .iter()
            .filter_map(|section| {
                let matches: Vec<&catalog::SearchHit> = hits
                    .iter()
                    .filter(|hit| hit.section == section.id)
                    .collect();
                if matches.is_empty() {
                    return None;
                }
                let home = catalog::resolve_nav(catalog::nav_of_section(section.id, section.tab));
                let mut card = self.card(section, Some(home.label));
                // What was looked for does not hide in a fold.
                card.advanced = false;
                card.opened = true;
                card.rows = ModelRc::new(VecModel::from(
                    matches
                        .iter()
                        .enumerate()
                        .map(|(index, hit)| self.row(hit.key, index == 0))
                        .collect::<Vec<_>>(),
                ));
                Some(card)
            })
            .collect()
    }

    fn card(&self, section: &catalog::Section, hint: Option<&str>) -> SettingsCardData {
        let fields = catalog::fields_of(section.id)
            .into_iter()
            .filter(|field| field.is_in(&self.draft) && applies(field.key))
            .collect::<Vec<_>>();
        let changed = fields
            .iter()
            .filter(|field| catalog::is_dirty(field.key, &self.draft, &self.saved))
            .count() as i32;
        let opened = !section.advanced || self.open.contains(section.id);
        SettingsCardData {
            id: section.id.into(),
            title: section.title.into(),
            hint: hint.unwrap_or(section.hint.unwrap_or("")).into(),
            advanced: section.advanced,
            opened,
            has_changes: changed > 0,
            dirty: changed,
            rows: ModelRc::new(VecModel::from(
                fields
                    .iter()
                    .enumerate()
                    .map(|(index, field)| self.row(field.key, index == 0))
                    .collect::<Vec<_>>(),
            )),
        }
    }

    fn row(&self, key: &str, first: bool) -> SettingsRowData {
        let Some(field) = catalog::field_of(key) else {
            return SettingsRowData::default();
        };
        let value = self.draft.get(key).cloned().unwrap_or(Value::Null);
        let changed = catalog::is_dirty(key, &self.draft, &self.saved);
        let kind = match field.kind {
            catalog::FieldKind::Toggle => "toggle",
            catalog::FieldKind::Number => "number",
            catalog::FieldKind::Segmented => "segmented",
            catalog::FieldKind::Colour => "colour",
            catalog::FieldKind::Profile => "profile",
            catalog::FieldKind::Workflow => "text",
            catalog::FieldKind::Text => "text",
            catalog::FieldKind::Page => "page",
        };
        let text = match key {
            "blur_strictness" => catalog::strictness_in(|key| self.draft.get(key))
                .unwrap_or_default()
                .to_string(),
            _ => word(&value),
        };
        let (options, labels, index): (Vec<SharedString>, Vec<SharedString>, i32) =
            if field.kind == catalog::FieldKind::Profile {
                let presets = presets(&self.draft, &text);
                let options: Vec<SharedString> = presets
                    .iter()
                    .map(|preset| preset.id.clone().into())
                    .collect();
                let labels: Vec<SharedString> = presets
                    .iter()
                    .map(|preset| preset.label.clone().into())
                    .collect();
                let at = presets.iter().position(|preset| preset.id == text);
                (options, labels, at.map_or(0, |at| at as i32))
            } else {
                (
                    field.options.iter().map(|o| o.id.into()).collect(),
                    field.options.iter().map(|o| o.name.into()).collect(),
                    0,
                )
            };
        let number = match &value {
            Value::Number(n) => n.as_f64().unwrap_or(0.0),
            Value::String(s) => s.parse().unwrap_or(0.0),
            _ => 0.0,
        };
        let range = field.range.unwrap_or(catalog::Range {
            least: f64::from(f32::MIN),
            most: f64::from(f32::MAX),
            step: 1.0,
        });
        SettingsRowData {
            key: field.key.into(),
            label: field.label.into(),
            hint: field.hint.unwrap_or("").into(),
            first,
            has_changes: changed,
            album: field.album,
            kind: kind.into(),
            text: text.into(),
            number: number as f32,
            decimals: decimals_for(number),
            least: range.least as f32,
            most: range.most as f32,
            step: range.step as f32,
            checked: value.as_bool().unwrap_or(false),
            unit: field.unit.unwrap_or("").into(),
            options: ModelRc::new(VecModel::from(options)),
            labels: ModelRc::new(VecModel::from(labels)),
            index,
        }
    }

    /// Put it all on the page. What is there already is written in place: the
    /// field somebody types in, the switch the keys are on and an open menu stay.
    fn push(&self, app: &App) {
        // The window's close behaviour follows the saved setting (the draft
        // applies on Save): chrome reads it from Shell on every close.
        app.global::<crate::Shell>().set_close_to_tray(
            self.saved
                .get("close_to_tray")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        );
        let state = app.global::<SettingsState>();
        state.set_nav(kept(state.get_nav(), self.nav_rows()));
        state.set_active(self.active.clone().into());
        state.set_query(self.query.clone().into());
        let searching = self.searching();
        state.set_searching(searching);
        if searching {
            let hits = self.search_hits();
            let query = self.query.trim();
            state.set_heading("Settings".into());
            state.set_lede("".into());
            state.set_search_empty(hits.is_empty());
            state.set_search_title(
                if hits.is_empty() {
                    format!("No settings match “{query}”")
                } else {
                    format!(
                        "{} matching “{query}”",
                        conrod_view::format::plural(hits.len() as i64, "setting", "settings")
                    )
                }
                .into(),
            );
        } else {
            let nav = catalog::resolve_nav(&self.active);
            state.set_heading(nav.label.into());
            // Only culling is something an album has its own of.
            let lede = match nav.id {
                "culling" => "Defaults for new imports. Albums keep their own choices.",
                _ => "",
            };
            state.set_lede(lede.into());
            state.set_search_empty(false);
            state.set_search_title("".into());
        }
        let shown = kept_by(
            state.get_cards(),
            self.cards(),
            |card| card.id.clone(),
            |old, new| new.rows = kept_rows(old.rows, &new.rows),
        );
        let cards: Vec<SettingsCardData> = shown.iter().collect();
        state.set_cards(shown);
        let weights: Vec<f32> = cards.iter().map(card_weight).collect();
        let cols2 = if !searching && self.active == "culling" && cards.len() == 3 {
            culling_columns(&cards)
        } else {
            columns_of(&cards, &weights, 2)
        };
        state.set_card_cols2(kept_by(
            state.get_card_cols2(),
            cols2,
            |column| column.cards.iter().map(|card| card.id).collect::<Vec<_>>(),
            |old, new| new.cards = kept_list(old.cards, &new.cards),
        ));
        state.set_dev_home(self.dev_home.clone().into());

        let changed = catalog::dirty_keys(&self.draft, &self.saved);
        let count = changed.len() as i32;
        let dirty = catalog::dirty_nav(&self.draft, &self.saved);
        let tabs = catalog::NAV
            .iter()
            .filter(|nav| *dirty.get(nav.id).unwrap_or(&0) > 0)
            .map(|nav| nav.label)
            .collect::<Vec<_>>();
        state.set_changed_count(count);
        state.set_dirty(count > 0);
        state.set_save_words(
            if count > 0 {
                conrod_view::format::plural(count as i64, "unsaved change", "unsaved changes")
            } else {
                "All changes saved".to_string()
            }
            .into(),
        );
        state.set_save_where(
            if tabs.is_empty() {
                String::new()
            } else {
                format!("in {}", tabs.join(", "))
            }
            .into(),
        );
        // The Advanced tab's stage list and developer fields are the draft's
        // too: they follow every edit, not just a tab change.
        settings_extra::sync(app, &self.draft, &self.saved);
    }
}

/// The rows a card had, with their new values and choices.
fn kept_rows(
    shown: ModelRc<SettingsRowData>,
    new: &ModelRc<SettingsRowData>,
) -> ModelRc<SettingsRowData> {
    kept_by(
        shown,
        new.iter().collect(),
        |row| row.key.clone(),
        |old, new| {
            new.options = kept_list(old.options, &new.options);
            new.labels = kept_list(old.labels, &new.labels);
        },
    )
}

/// How many digits after the point the field shows: exactly the ones the
/// value needs ("1.5", not "1.50"), so a burst gap reads as React's does.
fn decimals_for(value: f64) -> i32 {
    let words = value.to_string();
    match words.split_once('.') {
        Some((_, digits)) => digits.trim_end_matches('0').len() as i32,
        None => 0,
    }
}

/// A JSON setting as the text a field shows.
fn word(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(on) => on.to_string(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

/// The shoot types the profile row offers: the ones the engine still offers,
/// plus the stored one when it was turned off since, so a Settings file keeps
/// showing the type it scans with. The capability registry decides
/// (`conrod_core::capabilities`), as it does for every picker.
fn presets(settings: &Map<String, Value>, current: &str) -> Vec<Preset> {
    let settings = Value::Object(settings.clone());
    conrod_view::wizard::shoot_type_options(Some(&settings), Some(current))
        .into_iter()
        .map(|option| Preset {
            id: option.id,
            label: option.label,
        })
        .collect()
}

/// How tall a card is about to be, in pixels, to deal the cards into columns:
/// its head, then each row (a row with help text is taller). A fold counts as
/// closed, so opening one moves no card to the other column.
fn card_weight(card: &SettingsCardData) -> f32 {
    if card.advanced {
        return 56.0;
    }
    let head = if card.hint.is_empty() { 64.0 } else { 92.0 };
    head + card
        .rows
        .iter()
        .map(|row| if row.hint.is_empty() { 56.0 } else { 78.0 })
        .sum::<f32>()
}

/// Culling's 3-card masonry split: Culling (col 0) beside Colour labels +
/// Detection tuning stacked tightly (col 1).
fn culling_columns(cards: &[SettingsCardData]) -> Vec<SettingsCardCol> {
    let left = SettingsCardCol {
        cards: ModelRc::new(VecModel::from(vec![cards[0].clone()])),
    };
    let right = SettingsCardCol {
        cards: ModelRc::new(VecModel::from(cards[1..].to_vec())),
    };
    vec![left, right]
}

/// The cards dealt into `n` balanced columns, each keeping its order.
fn columns_of(cards: &[SettingsCardData], weights: &[f32], n: usize) -> Vec<SettingsCardCol> {
    let at = conrod_view::columns::assign_columns(weights, n);
    (0..n)
        .map(|column| SettingsCardCol {
            cards: ModelRc::new(VecModel::from(
                cards
                    .iter()
                    .zip(&at)
                    .filter(|(_, at)| **at == column)
                    .map(|(card, _)| card.clone())
                    .collect::<Vec<_>>(),
            )),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use serde_json::json;
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize, Model};

    fn sample() -> Value {
        let parts = [
            json!({
                "blur_strictness": "moderate", "burst_gap": 1.5,
                "cull_blurred": true, "cull_exposure": true,
                "scan_profile": "motorsport", "sharp_at": 0.8, "blurred_below": 0.5,
                "auto_reject_below_stars": 0, "auto_pick_min_stars": 3, "detect_conf": 0.35,
                "min_box_fraction": 0.04, "max_vehicles_per_frame": 8,
            }),
            json!({
                "read_plates": true, "read_numbers": true, "read_text": true,
                "use_quality_score": true, "use_vlm": true,
                "vlm_reasoning": false, "read_action": true, "vlm_strategy": "round_robin",
                "use_decider": false, "moments_transport": "auto",
                "moments_strategy": "round_robin", "moments_vlm_fallback": true,
                "moments_openrouter_model": "", "moments_openrouter_key": "",
                "moments_opencode_model": "jev-1.13", "moments_opencode_key": "",
            }),
            json!({
                "check_model_updates": true, "moments_threshold": 0.85,
                "use_known_vehicles": true, "normalise_names": true, "entry_list": "",
                "vlm_timeout": 120, "vlm_max_retries": 2, "vlm_input_edge": 1024,
                "use_vehicle_classifier": true,
            }),
            json!({
                "write_rating": true, "write_label": true, "write_caption": true,
                "write_plate_keyword": true, "write_sidecar_for_raw": true,
                "keyword_prefix": "conrod", "overwrite_rating": false,
                "overwrite_label": false, "overwrite_caption": false,
                "close_to_tray": false, "auto_apply": false, "pick_label": "Blue",
                "greycard_sync": false, "use_lightroom": false,
            }),
        ];
        let mut map = Map::new();
        for part in parts {
            if let Value::Object(source) = part {
                for (key, value) in source {
                    map.insert(key, value);
                }
            }
        }
        Value::Object(map)
    }

    fn page() -> crate::App {
        let app = window();
        // The testing backend's own font metrics are not the real ones: give
        // the page room so no row is ever cut and the labels stay findable.
        app.window().set_size(LogicalSize::new(1440.0, 2400.0));
        app.global::<crate::AppState>().set_page("settings".into());
        let exec = Rc::new(RefCell::new(None));
        let prefs = crate::prefs::Prefs::load(
            std::env::temp_dir().join(format!("conrod-settings-page-{}.json", std::process::id())),
        );
        install(
            &app,
            Some("culling"),
            Some(sample()),
            exec,
            Rc::new(RefCell::new(prefs)),
        );
        settle(&app);
        app
    }

    fn settle(app: &crate::App) {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
    }

    fn at(app: &crate::App, label: &str) -> Option<(LogicalPosition, LogicalSize)> {
        settle(app);
        let found =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label).next()?;
        Some((found.absolute_position(), found.size()))
    }

    /// The clickable element carrying `label`: a switch or a button, not the
    /// words beside it.
    fn at_control(app: &crate::App, label: &str) -> Option<(LogicalPosition, LogicalSize)> {
        use i_slint_backend_testing::{AccessibleRole, ElementHandle};
        settle(app);
        let interactive = [
            AccessibleRole::Button,
            AccessibleRole::Switch,
            AccessibleRole::RadioButton,
            AccessibleRole::Spinbox,
            AccessibleRole::TextInput,
            AccessibleRole::Combobox,
            AccessibleRole::Tab,
        ];
        ElementHandle::find_by_accessible_label(app, label)
            .find(|element| {
                element
                    .accessible_role()
                    .is_some_and(|role| interactive.contains(&role))
            })
            .map(|element| (element.absolute_position(), element.size()))
    }

    /// Whether the button named `label` takes a hand.
    fn button_enabled(app: &crate::App, label: &str) -> Option<bool> {
        use i_slint_backend_testing::{AccessibleRole, ElementHandle};
        settle(app);
        ElementHandle::find_by_accessible_label(app, label)
            .find(|element| {
                element
                    .accessible_role()
                    .is_some_and(|role| role == AccessibleRole::Button)
            })
            .and_then(|element| element.accessible_enabled())
    }

    fn click(app: &crate::App, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Left,
            },
            WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            },
        ] {
            app.window().dispatch_event(event);
        }
    }

    fn click_on(app: &crate::App, label: &str) {
        let (at, size) = at_control(app, label).unwrap_or_else(|| panic!("{label} is on the page"));
        click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    }

    fn press(app: &crate::App, key: Key) {
        let text: SharedString = key.into();
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }

    #[test]
    fn a_reader_changed_from_a_search_shows_on_the_ai_models_card() {
        let app = page();
        ai_settings::install(&app, None, None);
        let state = app.global::<crate::SettingsState>();
        let card = app.global::<crate::AiState>();
        // The card's own pick reaches the page's draft, and so the save bar.
        state.invoke_value_set("roundel_threshold".into(), "0.68".into());
        card.invoke_number_reader_picked("roundel".into());
        state.invoke_selected("number_reader".into(), "pp-ocr".into());
        assert_eq!(card.get_number_reader().as_str(), "pp-ocr");
        state.invoke_numbered("roundel_threshold".into(), 0.5);
        assert_eq!(card.get_roundel_threshold(), 0.5);
    }

    /// Every control a hand or a key can work says what it is.
    #[test]
    fn the_page_names_every_control() {
        use i_slint_backend_testing::{AccessibleRole, ElementRoot};
        use std::ops::ControlFlow;

        let app = page();
        let interactive = [
            AccessibleRole::Button,
            AccessibleRole::Checkbox,
            AccessibleRole::Combobox,
            AccessibleRole::RadioButton,
            AccessibleRole::Slider,
            AccessibleRole::Spinbox,
            AccessibleRole::Switch,
            AccessibleRole::Tab,
            AccessibleRole::TextInput,
        ];
        let mut counted = 0;
        let mut unnamed = Vec::new();
        let mut roles = std::collections::BTreeSet::new();
        app.root_element().visit_descendants(|element| {
            let Some(role) = element.accessible_role() else {
                return ControlFlow::<()>::Continue(());
            };
            if !interactive.contains(&role) {
                return ControlFlow::Continue(());
            }
            counted += 1;
            roles.insert(format!("{role:?}"));
            let named = element
                .accessible_label()
                .is_some_and(|words| !words.trim().is_empty());
            if !named {
                unnamed.push(format!(
                    "{role:?} {:?} at {:.0},{:.0}",
                    element.id().unwrap_or_default(),
                    element.absolute_position().x,
                    element.absolute_position().y
                ));
            }
            ControlFlow::Continue(())
        });
        assert!(
            counted >= 15,
            "only {counted} interactive controls on the page"
        );
        assert!(unnamed.is_empty(), "controls with no name: {unnamed:#?}");
        // Every family of control the page uses is built, not just named.
        for role in ["Button", "Switch", "Tab", "TextInput"] {
            assert!(roles.contains(role), "the page has a {role}");
        }
        for label in [
            "Find a setting",
            "General",
            "Culling",
            "AI models",
            "Files and metadata",
            "External",
            "Discard",
            "Save changes",
        ] {
            assert!(
                at(&app, label).is_some(),
                "the page shows a control named {label}"
            );
        }
    }

    #[test]
    fn every_tab_is_in_the_nav() {
        let app = page();
        let nav = app.global::<SettingsState>().get_nav();
        let labels: Vec<String> = nav.iter().map(|row| row.label.to_string()).collect();
        assert_eq!(
            labels,
            [
                "General",
                "Culling",
                "AI models",
                "Files and metadata",
                "External",
                "Advanced",
                "About Conrod",
            ]
        );
        for shown in ["General", "Advanced", "About Conrod"] {
            assert!(at(&app, shown).is_some(), "{shown} has its tab");
        }
    }

    #[test]
    fn the_section_list_moves_with_the_keys_and_wraps() {
        let app = page();
        let state = app.global::<SettingsState>();
        click_on(&app, "General");
        press(&app, Key::DownArrow);
        assert_eq!(state.get_active(), "culling");
        assert_eq!(state.get_heading(), "Culling");
        press(&app, Key::UpArrow);
        assert_eq!(state.get_active(), "general");
        press(&app, Key::End);
        assert_eq!(state.get_active(), "about");
        press(&app, Key::DownArrow);
        assert_eq!(state.get_active(), "general", "the list wraps");
        press(&app, Key::Home);
        assert_eq!(state.get_active(), "general");
    }

    #[test]
    fn a_toggle_dirties_the_draft_and_discard_puts_it_back() {
        let app = page();
        let state = app.global::<SettingsState>();
        assert!(!state.get_dirty());
        click_on(&app, "Reject blurred photos");
        assert!(state.get_dirty());
        assert_eq!(state.get_changed_count(), 1);
        assert!(state.get_save_words().contains("1 unsaved change"));
        assert!(state.get_save_where().contains("Culling"));
        click_on(&app, "Discard");
        assert!(!state.get_dirty());
        assert_eq!(state.get_changed_count(), 0);
        assert_eq!(state.get_save_words(), "All changes saved");
    }

    #[test]
    fn an_ai_card_edit_dirties_the_save_bar_and_save_carries_it() {
        // The AI card lives on this page (Photo reading): its edits mirror
        // into this draft, so the bar counts them and Save settles over them.
        let app = page();
        crate::screens::ai_settings::install(&app, None, None);
        let state = app.global::<SettingsState>();
        assert!(!state.get_dirty());
        app.global::<crate::AiState>()
            .invoke_helper_switch("plates".into(), false);
        settle(&app);
        assert!(state.get_dirty(), "the AI edit counts as a change");
        assert_eq!(state.get_changed_count(), 1);
        assert!(state.get_save_words().contains("1 unsaved change"));
        state.invoke_save();
        settle(&app);
        assert!(!state.get_dirty(), "save carries the AI edit");
        // Flipping it back is a fresh change against what was saved.
        app.global::<crate::AiState>()
            .invoke_helper_switch("plates".into(), true);
        settle(&app);
        assert!(state.get_dirty());
        assert_eq!(state.get_changed_count(), 1);
    }

    #[test]
    fn save_settles_the_bar_with_no_engine() {
        let app = page();
        let state = app.global::<SettingsState>();
        click_on(&app, "Reject blurred photos");
        assert!(state.get_dirty());
        click_on(&app, "Save changes");
        assert!(!state.get_dirty());
        assert_eq!(state.get_save_words(), "All changes saved");
    }

    #[test]
    fn a_save_from_another_page_keeps_the_edits_of_this_one() {
        let app = page();
        let state = app.global::<SettingsState>();
        click_on(&app, "Reject blurred photos");
        let mut other = sample();
        other["burst_gap"] = json!(3.0);
        saved(&app, &other);
        assert_eq!(
            state.get_changed_count(),
            1,
            "the edit is still to be saved"
        );
        assert_eq!(burst_gap(&app), Some((3.0, false)));
        click_on(&app, "Discard");
        assert_eq!(
            burst_gap(&app),
            Some((3.0, false)),
            "not the one before that save"
        );
    }

    /// The number in the row, and whether it is marked as changed.
    fn burst_gap(app: &crate::App) -> Option<(f32, bool)> {
        let cards = app.global::<SettingsState>().get_cards();
        let row = cards
            .iter()
            .flat_map(|card| card.rows.iter().collect::<Vec<_>>())
            .find(|row| row.key == "burst_gap")?;
        Some((row.number, row.has_changes))
    }

    fn type_text(app: &crate::App, words: &str) {
        for letter in words.chars() {
            let text = SharedString::from(letter.to_string());
            for event in [
                WindowEvent::KeyPressed { text: text.clone() },
                WindowEvent::KeyReleased { text },
            ] {
                app.window().dispatch_event(event);
            }
        }
    }

    #[test]
    fn a_typed_number_is_saved_without_enter_and_escape_puts_the_old_one_back() {
        let app = page();
        let state = app.global::<SettingsState>();
        click_on(&app, "Burst gap");
        settle(&app);
        type_text(&app, "2.5");
        assert_eq!(state.get_changed_count(), 1);
        click_on(&app, "Save changes");
        assert!(!state.get_dirty());
        assert_eq!(burst_gap(&app), Some((2.5, false)));

        for field in ["Burst gap", "Suggest picks from"] {
            click_on(&app, field);
            settle(&app);
            type_text(&app, "4");
            assert!(state.get_dirty(), "{field}");
            press(&app, Key::Escape);
            assert!(!state.get_dirty(), "Escape is no edit of {field}");
        }
    }

    #[test]
    fn a_number_stays_in_its_range_and_the_arrows_move_it_by_a_step_that_fits() {
        let app = page();
        let state = app.global::<SettingsState>();
        state.invoke_fold_section("detection-tuning".into());
        let number = |key: &str| {
            let cards = state.get_cards();
            let mut rows = cards
                .iter()
                .flat_map(|card| card.rows.iter().collect::<Vec<_>>());
            rows.find(|row| row.key == key).unwrap().number
        };
        click_on(&app, "Suggest picks from");
        settle(&app);
        type_text(&app, "9");
        assert_eq!(number("auto_pick_min_stars"), 5.0);
        press(&app, Key::DownArrow);
        assert_eq!(number("auto_pick_min_stars"), 4.0);
        press(&app, Key::Return);
        click_on(&app, "Detection confidence");
        settle(&app);
        press(&app, Key::UpArrow);
        assert_eq!(number("detect_conf"), 0.4);
    }

    #[test]
    fn an_edit_leaves_the_page_as_it_stands() {
        let app = page();
        let state = app.global::<SettingsState>();
        let (cards, columns) = (state.get_cards(), state.get_card_cols2());
        let rows = cards.row_data(0).unwrap().rows;
        click_on(&app, "Reject blurred photos");
        click_on(&app, "Lenient");
        click_on(&app, "Burst gap");
        settle(&app);
        type_text(&app, "2.5");
        assert_eq!(state.get_changed_count(), 3);
        saved(&app, &sample());
        assert_eq!(state.get_changed_count(), 3);
        assert_eq!(state.get_cards(), cards, "the same list, written in place");
        assert_eq!(state.get_card_cols2(), columns);
        assert_eq!(cards.row_data(0).unwrap().rows, rows);
        let beside = columns.row_data(0).unwrap().cards.row_data(0).unwrap();
        assert_eq!(beside.rows, rows, "wide or narrow, they are the same rows");
        assert_eq!(beside.dirty, 3);
        // The field is still being typed in.
        type_text(&app, "5");
        assert_eq!(burst_gap(&app), Some((2.55, true)));

        // Another tab is another page.
        state.invoke_pick_section("files".into());
        assert_ne!(state.get_cards(), cards);
    }

    #[test]
    fn opening_a_group_moves_no_card_to_the_other_column() {
        let app = page();
        let state = app.global::<SettingsState>();
        for tab in ["culling", "files", "photo-reading"] {
            state.invoke_pick_section(tab.into());
            let columns = || -> Vec<Vec<SharedString>> {
                let columns = state.get_card_cols2();
                let ids =
                    |column: SettingsCardCol| column.cards.iter().map(|card| card.id).collect();
                columns.iter().map(ids).collect()
            };
            let before = columns();
            for card in state.get_cards().iter().filter(|card| card.advanced) {
                state.invoke_fold_section(card.id.clone());
                assert_eq!(columns(), before, "{tab}: {}", card.id);
            }
        }
    }

    #[test]
    fn the_blur_level_can_be_left_to_the_shoot_types() {
        let app = page();
        let state = app.global::<SettingsState>();
        let level = |app: &crate::App| {
            let cards = app.global::<SettingsState>().get_cards();
            let card = cards.row_data(0).unwrap();
            let row = card.rows.row_data(0).unwrap();
            assert_eq!(row.key, "blur_strictness");
            row.text
        };
        assert_eq!(level(&app), "", "nobody chose one");
        click_on(&app, "Moderate");
        assert_eq!(level(&app), "moderate");
        assert_eq!(state.get_changed_count(), 1);
        assert!(state.get_save_where().contains("Culling"));
        click_on(&app, "By shoot type");
        assert_eq!(level(&app), "");
        assert!(!state.get_dirty());
    }

    #[test]
    fn save_is_disabled_until_the_draft_is_dirty() {
        let app = page();
        let state = app.global::<SettingsState>();
        assert!(!state.get_dirty());
        assert_eq!(button_enabled(&app, "Save changes"), Some(false));
        assert_eq!(button_enabled(&app, "Discard"), Some(false));
        // A click on the greyed-out bar does nothing: nothing is saved,
        // because there is nothing to save.
        click_on(&app, "Save changes");
        assert!(!state.get_dirty());
        click_on(&app, "Reject blurred photos");
        assert!(state.get_dirty());
        assert_eq!(button_enabled(&app, "Save changes"), Some(true));
        assert_eq!(button_enabled(&app, "Discard"), Some(true));
        click_on(&app, "Save changes");
        assert!(!state.get_dirty());
        assert_eq!(button_enabled(&app, "Save changes"), Some(false));
        assert_eq!(button_enabled(&app, "Discard"), Some(false));
    }

    #[test]
    fn the_search_lists_matching_fields_and_clears() {
        let app = page();
        let state = app.global::<SettingsState>();
        state.invoke_find_a_setting("burst".into());
        settle(&app);
        assert!(state.get_searching());
        assert_eq!(state.get_heading(), "Settings");
        assert!(state.get_search_title().contains("matching “burst”"));
        let cards = state.get_cards();
        assert_eq!(cards.row_count(), 1);
        assert_eq!(cards.row_data(0).unwrap().title, "Keep or reject");
        assert!(at(&app, "Burst gap").is_some());

        // A group that is folded on its own page shows what was found in it.
        state.invoke_find_a_setting("overwrite".into());
        let found = state.get_cards().row_data(0).unwrap();
        assert_eq!(found.title, "Overwrite existing metadata");
        assert!(found.opened && !found.advanced);
        assert_eq!(found.rows.row_count(), 3);
        state.invoke_find_a_setting("zzzz".into());
        settle(&app);
        assert!(state.get_search_empty());
        assert_eq!(state.get_cards().row_count(), 0);

        click_on(&app, "Clear search");
        assert!(!state.get_searching());
        assert_eq!(state.get_query(), "");
        assert!(state.get_cards().row_count() > 0);
    }

    #[test]
    fn each_filled_tab_shows_its_own_sections() {
        let app = page();
        let state = app.global::<SettingsState>();
        let titles = |app: &crate::App| -> Vec<String> {
            app.global::<SettingsState>()
                .get_cards()
                .iter()
                .map(|card| card.title.to_string())
                .collect()
        };
        state.invoke_pick_section("general".into());
        assert_eq!(titles(&app), ["New albums", "Desktop"]);
        state.invoke_pick_section("culling".into());
        assert_eq!(
            titles(&app),
            ["Keep or reject", "Colour labels", "Detection tuning"]
        );
        state.invoke_pick_section("files".into());
        assert_eq!(
            titles(&app),
            ["What Conrod writes", "Overwrite existing metadata"]
        );
        state.invoke_pick_section("lightroom".into());
        assert_eq!(titles(&app), ["Greycard", "Other photo programs"]);
        state.invoke_pick_section("photo-reading".into());
        let photo = titles(&app);
        assert!(photo.contains(&"Known vehicles and names".to_string()));
        assert!(photo.contains(&"Vision limits".to_string()));
        assert!(
            !photo.contains(&"Photo helpers".to_string()),
            "the AI card is L52's"
        );
    }

    #[test]
    fn an_advanced_group_folds_and_unfolds() {
        let app = page();
        let state = app.global::<SettingsState>();
        let card = |app: &crate::App, id: &str| {
            app.global::<SettingsState>()
                .get_cards()
                .iter()
                .find(|card| card.id == id)
                .unwrap()
        };
        assert!(!card(&app, "detection-tuning").opened);
        state.invoke_fold_section("detection-tuning".into());
        assert!(card(&app, "detection-tuning").opened);
        state.invoke_fold_section("detection-tuning".into());
        assert!(!card(&app, "detection-tuning").opened);
    }

    #[test]
    fn a_number_is_kept_the_way_the_setting_is() {
        let mut ctl = Controller {
            saved: Map::new(),
            draft: sample().as_object().unwrap().clone(),
            active: "culling".into(),
            query: String::new(),
            open: Default::default(),
            dev_home: String::new(),
            dev_path: String::new(),
        };
        ctl.set_number("burst_gap", 1.1);
        assert_eq!(ctl.draft["burst_gap"], json!(1.1));
        ctl.set_number("burst_gap", 2.0);
        assert_eq!(ctl.draft["burst_gap"], json!(2.0));
        ctl.set_number("detect_conf", 0.35 + 0.05);
        assert_eq!(ctl.draft["detect_conf"], json!(0.4));
        ctl.set_number("auto_pick_min_stars", 4.0);
        assert_eq!(ctl.draft["auto_pick_min_stars"], json!(4));
    }

    /// L70final settings S1: the Culling lede ("Defaults for new imports…")
    /// appeared under every heading. React draws it on the catalogue tabs that
    /// start a new album, and no lede at all on About, Maintenance, Advanced or
    /// the AI models card.
    #[test]
    fn only_the_tab_whose_values_an_album_has_its_own_of_says_so() {
        let app = page();
        let state = app.global::<SettingsState>();
        for tab in [
            "general",
            "files",
            "lightroom",
            "advanced",
            "photo-reading",
            "about",
        ] {
            state.invoke_pick_section(tab.into());
            settle(&app);
            assert_eq!(state.get_lede(), "", "{tab} draws no lede");
        }
        state.invoke_pick_section("culling".into());
        settle(&app);
        assert_eq!(
            state.get_lede(),
            "Defaults for new imports. Albums keep their own choices."
        );
        // A search has its own header and no lede either.
        state.invoke_find_a_setting("burst".into());
        settle(&app);
        assert_eq!(state.get_lede(), "", "a search draws no lede");
    }

    #[test]
    fn wide_pages_deal_the_cards_into_balanced_columns() {
        let card = |id: &str, rows: usize| SettingsCardData {
            id: id.into(),
            hint: "help".into(),
            rows: ModelRc::new(VecModel::from(vec![SettingsRowData::default(); rows])),
            ..Default::default()
        };
        let cards = vec![card("a", 6), card("b", 2), card("c", 2), card("d", 2)];
        let weights: Vec<f32> = cards.iter().map(card_weight).collect();
        for n in 2..=4 {
            let columns = columns_of(&cards, &weights, n);
            assert_eq!(columns.len(), n, "{n} columns");
            let held: usize = columns.iter().map(|c| c.cards.row_count()).sum();
            assert_eq!(held, cards.len(), "every card sits in one column ({n})");
        }
        let two = columns_of(&cards, &weights, 2);
        assert_eq!(two[0].cards.row_count(), 1, "the tall card stands alone");
        assert_eq!(two[1].cards.row_count(), 3);
        let culling = culling_columns(&[card("culling", 6), card("labels", 4), card("tuning", 1)]);
        assert_eq!(culling[0].cards.row_count(), 1);
        assert_eq!(culling[1].cards.row_count(), 2);
        // A folded group is only its summary.
        let folded = SettingsCardData {
            advanced: true,
            opened: false,
            ..card("f", 9)
        };
        assert!(card_weight(&folded) < card_weight(&card("g", 1)));
    }
}
