//! The three non-generic Settings tab bodies (L51b): Maintenance, About
//! Conrod, and Advanced (the Display section, the identify workflow and the
//! developer model overrides).
//!
//! `settings.rs` keeps the page's frame and its draft map; this module keeps
//! what only these tabs have: the health list and cache reading, the update
//! card's library numbers, the stage order's rows, and the display prefs. It
//! fills the globals in `maintenance.slint`, `about.slint` and `advanced.slint`
//! and answers their callbacks; an edit that belongs in the draft is handed
//! back through `SettingsState` so the save bar counts it like any other row.
//!
//! React's sources: `Maintenance.tsx`, and `Settings.tsx`'s update section and
//! `AboutLibrary`, `WorkflowSettings.tsx`, `DeveloperModels.tsx`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use conrod_view::i18n::{fmt_number, t, AUTO, LOCALES, STORAGE_KEY};
use conrod_view::settings::{self as catalog, move_identify_stage, normalize_identify_order};
use conrod_view::updates::updates_view;
use serde_json::{json, Map, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::bridge::exec::Exec;
use crate::prefs::Prefs;
use crate::{
    AboutState, AdvancedState, App, DevFieldRow, HealthRow, MaintenanceState, OverrideRow,
    PresetRow, SettingsState, StageRow,
};

/// The pref that says the developer override rows are shown.
const DEVELOPER_KEY: &str = "conrod-show-developer-options";

/// One identify stage: its key, its words, its badge and its one-line reason.
const STAGES: [(&str, &str, &str, &str); 3] = [
    (
        "ocr",
        "OCR",
        "CPU",
        "Reads numbers, plates, and any visible text locally on CPU.",
    ),
    (
        "decision",
        "Decider",
        "GPU / Cloud",
        "Judges action moments, suggests shoot type, and picks each burst peak.",
    ),
    (
        "vision",
        "Vision",
        "GPU / LAN / Cloud",
        "Reads make, model, colour, team, and action tags with the vision model.",
    ),
];

/// The three one-click orders. React keeps them beside the component; the
/// stage list itself is the draft's, never hardcoded here.
const PRESETS: [(&str, &str, [&str; 3]); 3] = [
    (
        "default",
        "OCR → Decider → Vision",
        ["ocr", "decision", "vision"],
    ),
    (
        "vision-first",
        "Vision → OCR → Decider",
        ["vision", "ocr", "decision"],
    ),
    (
        "decider-first",
        "Decider → Vision → OCR",
        ["decision", "vision", "ocr"],
    ),
];

/// The keys of each developer group, in page order.
const VLM_KEYS: [&str; 4] = [
    "vlm_override_model",
    "vlm_override_mmproj",
    "vlm_override_prompt",
    "vlm_override_name",
];
const DECIDER_KEYS: [&str; 3] = [
    "decider_override_model",
    "decider_override_mmproj",
    "decider_override_name",
];

/// What stays alive between the tabs' callbacks.
struct Extra {
    exec: Rc<RefCell<Option<Exec>>>,
    prefs: Rc<RefCell<Prefs>>,
    root: PathBuf,
    /// The confirm that is up: "orphaned", "previews" or "all".
    confirm: Option<String>,
    /// The graphics card's fit, from the bootstrap (`serial` can run one local
    /// model at a time).
    vram: Option<conrod_view::types::IdentifyVram>,
}

thread_local! {
    static CTL: RefCell<Option<Rc<RefCell<Extra>>>> = const { RefCell::new(None) };
}

fn with_ctl<R>(work: impl FnOnce(&Rc<RefCell<Extra>>) -> R) -> Option<R> {
    let ctl = CTL.with(|slot| slot.borrow().clone());
    ctl.map(|ctl| work(&ctl))
}

/// Run `work` with the page's command pool, if the engine is open. The pool is
/// not `Clone` (it owns its threads), so it is borrowed only while the job is
/// queued; the reply comes back later on the event loop.
fn with_exec(work: impl FnOnce(&Exec)) {
    CTL.with(|slot| {
        if let Some(ctl) = slot.borrow().as_ref() {
            let exec = ctl.borrow().exec.clone();
            let exec_ref = exec.borrow();
            if let Some(exec) = exec_ref.as_ref() {
                work(exec);
            }
        }
    });
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn one(text: &str) -> String {
    t(text, None, None)
}

// ── install ────────────────────────────────────────────────────────

/// Fill the three tabs' globals and wire their actions. `prefs` is the page's
/// own handle on `ui-prefs.json`: the shell has one too, and both merge on
/// write, so neither drops the other's keys.
pub fn install(app: &App, exec: Rc<RefCell<Option<Exec>>>, prefs: Rc<RefCell<Prefs>>) {
    let ctl = Rc::new(RefCell::new(Extra {
        exec,
        prefs,
        root: conrod_core::settings::data_root(),
        confirm: None,
        vram: None,
    }));
    CTL.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));

    // The first paint, before any engine answer: the page's own prefs, the
    // build's version, and the default stage order.
    {
        let ctl = ctl.borrow();
        let prefs = ctl.prefs.borrow();
        let about = app.global::<AboutState>();
        about.set_version(app.global::<crate::Shell>().get_version());
        about.set_library_path(ctl.root.to_string_lossy().into_owned().into());
        fill_language(app, &prefs);
        let advanced = app.global::<AdvancedState>();
        let manage = prefs
            .get(crate::color::MANAGE_PREVIEWS_KEY)
            .map(|value| value != "false")
            .unwrap_or(true);
        advanced.set_manage_previews(manage);
        crate::color::set_manage_previews(manage);
        advanced.set_album_cell(cell_index("albums", prefs.cell("albums")));
        advanced.set_burst_cell(cell_index("bursts", prefs.cell("bursts")));
        advanced.set_developer_shown(prefs.get(DEVELOPER_KEY) == Some("1"));
        advanced.set_parallel_note(conrod_view::i18n::t(catalog::PARALLEL_NOTE, None, None).into());
    }
    sync(app, &Map::new(), &Map::new());

    wire_maintenance(app, &ctl);
    wire_about(app, &ctl);
    wire_advanced(app, &ctl);
}

/// The pref the Display rows write is the page's own; a flush now keeps it
/// even if the shell writes its file later (both merge on write).
fn save_pref(ctl: &Rc<RefCell<Extra>>, key: &str, value: &str) {
    let ctl = ctl.borrow();
    let mut prefs = ctl.prefs.borrow_mut();
    match key {
        "conrod-theme" => prefs.set_theme(value),
        _ => prefs.set(key, value),
    }
    if let Err(error) = prefs.flush() {
        eprintln!("Conrod: saving {key}: {error}");
    }
}

// ── maintenance ───────────────────────────────────────────────────

fn wire_maintenance(app: &App, ctl: &Rc<RefCell<Extra>>) {
    let state = app.global::<MaintenanceState>();

    {
        let weak = app.as_weak();
        state.on_check_setup(move || {
            let Some(app) = weak.upgrade() else { return };
            health(&app);
        });
    }
    {
        let weak = app.as_weak();
        state.on_install_missing(move || {
            let Some(app) = weak.upgrade() else { return };
            with_exec(|exec| {
                app.global::<MaintenanceState>().set_working(true);
                exec.call(&app, "install_models", json!({}), |app, _| {
                    health(app);
                });
            });
        });
    }
    {
        let weak = app.as_weak();
        state.on_refresh_cache(move || {
            let Some(app) = weak.upgrade() else { return };
            refresh_cache(&app);
        });
    }
    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_ask_clear(move |what| {
            let Some(app) = weak.upgrade() else { return };
            ask(&app, &ctl, what.as_str());
        });
    }
    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_ask_reset(move || {
            let Some(app) = weak.upgrade() else { return };
            ask(&app, &ctl, "all");
        });
    }
    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_confirm_answered(move |go| {
            let Some(app) = weak.upgrade() else { return };
            let what = ctl.borrow().confirm.clone();
            app.global::<MaintenanceState>().set_confirm_open(false);
            if !go {
                return;
            }
            match what.as_deref() {
                Some("all") => reset_library(&app),
                Some(what @ ("orphaned" | "previews")) => clear_cache(&app, what),
                _ => {}
            }
        });
    }
    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_confirm_closed(move || {
            let Some(app) = weak.upgrade() else { return };
            ctl.borrow_mut().confirm = None;
            app.global::<MaintenanceState>().set_confirm_open(false);
        });
    }
}

fn health(app: &App) {
    with_exec(|exec| {
        app.global::<MaintenanceState>().set_working(true);
        exec.call(app, "health", json!({}), |app, result| {
            app.global::<MaintenanceState>().set_working(false);
            let Ok(Value::Array(rows)) = result else {
                return;
            };
            let rows: Vec<HealthRow> = rows
                .iter()
                .map(|row| {
                    let ready = row.get("ready").and_then(Value::as_bool).unwrap_or(false);
                    let detail = row
                        .get("detail")
                        .and_then(Value::as_str)
                        .map(conrod_view::engine_text::engine_text_str)
                        .filter(|detail| !detail.is_empty())
                        .unwrap_or_else(|| {
                            if ready {
                                one("Ready")
                            } else {
                                one("Not downloaded")
                            }
                        });
                    HealthRow {
                        name: row
                            .get("name")
                            .and_then(Value::as_str)
                            .map(conrod_view::engine_text::engine_text_str)
                            .unwrap_or_default()
                            .into(),
                        ready,
                        detail: detail.into(),
                    }
                })
                .collect();
            app.global::<MaintenanceState>().set_health(model(rows));
        });
    });
}

/// Refresh cache usage when the Advanced tab (which hosts Maintenance) opens.
pub fn load_maintenance(app: &App) {
    refresh_cache(app);
}

fn refresh_cache(app: &App) {
    with_exec(|exec| {
        exec.call(app, "cache_info", json!({}), |app, result| {
            if let Ok(info) = result {
                fill_cache(app, &info);
            }
        });
    });
}

fn fill_cache(app: &App, info: &Value) {
    let state = app.global::<MaintenanceState>();
    state.set_cache_hint(cache_hint(info).into());
    let files = |name: &str| {
        info.get(name)
            .and_then(|entry| entry.get("files"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    };
    state.set_can_clear_unused(files("orphaned") > 0);
    state.set_can_clear_previews(files("previews") > 0);
}

/// React's cache line: the total first, then each store it knows about.
/// A store the engine did not send is left out rather than shown as zero.
fn cache_hint(info: &Value) -> String {
    let Some(total) = info.get("total") else {
        return one("See how much space thumbnails, previews and temporary files use.");
    };
    let count = |entry: &Value, key: &str| entry.get(key).and_then(Value::as_i64).unwrap_or(0);
    let mb = |bytes: i64| format!("{:.1}", bytes as f64 / (1024.0 * 1024.0));
    let mut line = t(
        "{files} cached files · {size} MB",
        Some(&[
            ("files", fmt_number(count(total, "files") as f64)),
            ("size", mb(count(total, "bytes"))),
        ]),
        None,
    );
    for (key, word) in [
        ("thumbs", "thumbnails"),
        ("previews", "previews"),
        ("crops", "crops"),
        ("orphaned", "unused"),
    ] {
        if let Some(entry) = info.get(key) {
            line.push_str(&format!(
                " · {} {}",
                fmt_number(count(entry, "files") as f64),
                one(word)
            ));
        }
    }
    line
}

fn ask(app: &App, ctl: &Rc<RefCell<Extra>>, what: &str) {
    ctl.borrow_mut().confirm = Some(what.to_string());
    let state = app.global::<MaintenanceState>();
    let all = what == "all";
    state.set_confirm_open(true);
    state.set_confirm_danger(all);
    state.set_confirm_title(
        if all {
            one("Reset the library?")
        } else {
            one("Clear cached files?")
        }
        .into(),
    );
    state.set_confirm_action(
        if all {
            one("Reset everything")
        } else {
            one("Clear cache")
        }
        .into(),
    );
    state.set_confirm_text(
        if all {
            one("All albums, keeper stacks and review markers will be removed. Known vehicles, learned focus models and original photo files will remain untouched.")
        } else {
            one("Cached previews and temporary files will be purged. High-resolution previews are re-created whenever you inspect photos.")
        }
        .into(),
    );
}

fn clear_cache(app: &App, what: &str) {
    let mut args = Map::new();
    args.insert(what.to_string(), Value::Bool(true));
    with_exec(|exec| {
        app.global::<MaintenanceState>().set_working(true);
        exec.call(app, "cache_clear", Value::Object(args), |app, result| {
            app.global::<MaintenanceState>().set_working(false);
            match result {
                Ok(value) => {
                    let removed = value.get("removed").and_then(Value::as_i64).unwrap_or(0);
                    if removed > 0 {
                        let freed = value.get("freed").and_then(Value::as_i64).unwrap_or(0);
                        crate::toast(
                            app,
                            &t(
                                "Removed {files} files · freed {size}",
                                Some(&[
                                    ("files", fmt_number(removed as f64)),
                                    (
                                        "size",
                                        format!("{:.1} MB", freed as f64 / (1024.0 * 1024.0)),
                                    ),
                                ]),
                                None,
                            ),
                            false,
                        );
                    } else {
                        crate::toast(app, &one("Nothing to clear."), false);
                    }
                }
                Err(error) => crate::toast(app, &error.to_string(), true),
            }
            // The usage line follows whatever was removed.
            with_exec(|exec| {
                exec.call(app, "cache_info", json!({}), |app, result| {
                    if let Ok(info) = result {
                        fill_cache(app, &info);
                    }
                });
            });
        });
    });
}

fn reset_library(app: &App) {
    with_exec(|exec| {
        app.global::<MaintenanceState>().set_working(true);
        exec.call(app, "reset_all", json!({}), |app, result| {
            app.global::<MaintenanceState>().set_working(false);
            match result {
                Ok(_) => crate::toast(app, &one("Library reset."), false),
                Err(error) => crate::toast(app, &error.to_string(), true),
            }
            with_exec(|exec| {
                exec.call(app, "cache_info", json!({}), |app, result| {
                    if let Ok(info) = result {
                        fill_cache(app, &info);
                    }
                });
            });
        });
    });
}

// ── about ────────────────────────────────────────────────────────

fn wire_about(app: &App, ctl: &Rc<RefCell<Extra>>) {
    let state = app.global::<AboutState>();
    {
        let weak = app.as_weak();
        state.on_check_updates(move || {
            if let Some(app) = weak.upgrade() {
                app.global::<crate::UpdateState>().invoke_check_now();
            }
        });
    }
    {
        let weak = app.as_weak();
        state.on_install_update(move || {
            if let Some(app) = weak.upgrade() {
                app.global::<crate::UpdateState>().invoke_install();
            }
        });
    }
    {
        let weak = app.as_weak();
        state.on_open_whats_new(move || {
            if let Some(app) = weak.upgrade() {
                app.global::<crate::WhatsNewState>().set_open(true);
            }
        });
    }
    state.on_open_releases(move || {
        let _ = crate::open::open_url("https://github.com/24th-Frame-Media/conrod/releases");
    });
    {
        let weak = app.as_weak();
        state.on_open_download(move || {
            let Some(app) = weak.upgrade() else { return };
            let url = app.global::<crate::UpdateState>().get_download_url();
            if !url.is_empty() {
                let _ = crate::open::open_url(&url);
            }
        });
    }
    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_language_picked(move |index| {
            let Some(app) = weak.upgrade() else { return };
            let options = app.global::<AboutState>().get_language_options();
            let Some(code) = options
                .iter()
                .nth(index.max(0) as usize)
                .map(|code| code.to_string())
            else {
                return;
            };
            conrod_view::i18n::set_locale(&code);
            save_pref(&ctl, STORAGE_KEY, &code);
            app.global::<AboutState>().set_language_index(index);
        });
    }
    {
        let weak = app.as_weak();
        state.on_open_wizard(move || {
            if let Some(app) = weak.upgrade() {
                let shell = app.global::<crate::Shell>();
                shell.set_sheet("wizard".into());
                shell.set_sheet_wizard(true);
            }
        });
    }
    {
        let weak = app.as_weak();
        state.on_open_known(move || {
            if let Some(app) = weak.upgrade() {
                app.global::<crate::Shell>().invoke_set_page("known".into());
            }
        });
    }
    {
        let ctl = ctl.clone();
        state.on_open_library_folder(move || {
            let path = ctl.borrow().root.to_string_lossy().into_owned();
            let _ = crate::open::open_path(&path);
        });
    }
    {
        let weak = app.as_weak();
        state.on_notes_toggled(move || {
            if let Some(app) = weak.upgrade() {
                let about = app.global::<AboutState>();
                about.set_notes_open(!about.get_notes_open());
            }
        });
    }
}

fn fill_language(app: &App, prefs: &Prefs) {
    let choice = prefs.get(STORAGE_KEY).unwrap_or(AUTO).to_string();
    let mut options: Vec<SharedString> = vec![AUTO.into()];
    let mut labels: Vec<SharedString> = vec![one("Automatic").into()];
    for locale in LOCALES {
        options.push(locale.code.into());
        labels.push(locale.name.into());
    }
    let index = options
        .iter()
        .position(|code| code.as_str() == choice)
        .unwrap_or(0) as i32;
    let state = app.global::<AboutState>();
    state.set_language_options(model(options));
    state.set_language_labels(model(labels));
    state.set_language_index(index);
}

/// Bootstrap's jobs and settings: the album and photo counts and how many
/// albums override each default.
fn fill_library(app: &App, jobs: &[Value], settings: &Map<String, Value>) {
    let photos: i64 = jobs
        .iter()
        .map(|job| job.get("total").and_then(Value::as_i64).unwrap_or(0))
        .sum();
    let state = app.global::<AboutState>();
    state.set_album_count(fmt_number(jobs.len() as f64).into());
    state.set_photo_count(fmt_number(photos as f64).into());
    let overrides: Vec<OverrideRow> = catalog::album_override_counts(Some(jobs), settings)
        .into_iter()
        .map(|(_, label, count)| OverrideRow {
            label: label.into(),
            value: if count > 0 {
                conrod_view::format::plural(count, "album", "albums")
            } else {
                one("defaults")
            }
            .into(),
            muted: count == 0,
        })
        .collect();
    state.set_overrides(model(overrides));
}

/// Read what the engine knows when it opens: the install kind (Flatpak or
/// the signed updater), the library numbers, known vehicles and the cache.
pub fn load(app: &App, bootstrap: &Value, draft: &Map<String, Value>, saved: &Map<String, Value>) {
    let kind = bootstrap.get("install_kind").and_then(Value::as_str);
    app.global::<AboutState>()
        .set_flatpak(updates_view(kind) == updates_view(Some("flatpak")));
    if let Some(vram) = bootstrap
        .get("identifyVram")
        .and_then(|value| serde_json::from_value(value.clone()).ok())
    {
        let _ = with_ctl(|ctl| ctl.borrow_mut().vram = Some(vram));
    }
    sync(app, draft, saved);

    let jobs: Vec<Value> = bootstrap
        .get("jobs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let settings = bootstrap
        .get("settings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    fill_library(app, &jobs, &settings);

    with_exec(|exec| {
        exec.call(app, "known", json!({}), |app, result| {
            if let Ok(Value::Array(rows)) = result {
                app.global::<AboutState>()
                    .set_known_count(rows.len() as i32);
            }
        });
        exec.call(app, "cache_info", json!({}), |app, result| {
            if let Ok(info) = result {
                fill_cache(app, &info);
            }
        });
    });
    if app.global::<AdvancedState>().get_developer_shown() {
        load_developer(app);
    }
}

// ── advanced ────────────────────────────────────────────────────

fn wire_advanced(app: &App, ctl: &Rc<RefCell<Extra>>) {
    let state = app.global::<AdvancedState>();
    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_theme_picked(move |name| {
            let Some(app) = weak.upgrade() else { return };
            app.global::<crate::Theme>().set_name(name.clone());
            save_pref(&ctl, "conrod-theme", name.as_str());
        });
    }
    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_controls_picked(move |choice| {
            let Some(app) = weak.upgrade() else { return };
            crate::chrome::set_controls(&app, Some(choice.as_str()));
            save_pref(&ctl, crate::chrome::CONTROLS_KEY, choice.as_str());
        });
    }
    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_previews_toggled(move |on| {
            if let Some(app) = weak.upgrade() {
                app.global::<AdvancedState>().set_manage_previews(on);
            }
            crate::color::set_manage_previews(on);
            save_pref(
                &ctl,
                crate::color::MANAGE_PREVIEWS_KEY,
                if on { "true" } else { "false" },
            );
        });
    }
    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_album_cell_picked(move |index| {
            let Some(app) = weak.upgrade() else { return };
            let width = conrod_view::layout::CELL_STEPS
                .get(index.max(0) as usize)
                .copied()
                .unwrap_or(conrod_view::layout::DEFAULT_CELL_ALBUMS);
            let extra = ctl.borrow();
            let mut prefs = extra.prefs.borrow_mut();
            prefs.set_cell("albums", width);
            if let Err(error) = prefs.flush() {
                eprintln!("Conrod: saving the album thumbnail size: {error}");
            }
            drop(prefs);
            drop(extra);
            app.global::<AdvancedState>().set_album_cell(index);
        });
    }
    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_burst_cell_picked(move |index| {
            let Some(app) = weak.upgrade() else { return };
            let width = conrod_view::layout::BURST_CELL_STEPS
                .get(index.max(0) as usize)
                .copied()
                .unwrap_or(conrod_view::layout::DEFAULT_CELL_BURSTS);
            let extra = ctl.borrow();
            let mut prefs = extra.prefs.borrow_mut();
            prefs.set_cell("bursts", width);
            if let Err(error) = prefs.flush() {
                eprintln!("Conrod: saving the burst thumbnail size: {error}");
            }
            drop(prefs);
            drop(extra);
            app.global::<AdvancedState>().set_burst_cell(index);
        });
    }
    {
        let weak = app.as_weak();
        state.on_parallel_toggled(move |on| {
            if let Some(app) = weak.upgrade() {
                app.global::<SettingsState>()
                    .invoke_toggled("identify_parallel".into(), on);
            }
        });
    }
    {
        let weak = app.as_weak();
        state.on_preset_picked(move |id| {
            let Some(app) = weak.upgrade() else { return };
            let Some((_, _, order)) = PRESETS.iter().find(|(preset, _, _)| id.as_str() == *preset)
            else {
                return;
            };
            let order: Vec<SharedString> = order.iter().map(|stage| (*stage).into()).collect();
            app.global::<SettingsState>()
                .invoke_ordered("identify_order".into(), model(order));
        });
    }
    {
        let weak = app.as_weak();
        state.on_stage_moved(move |id, delta| {
            let Some(app) = weak.upgrade() else { return };
            let stages: Vec<SharedString> = app
                .global::<AdvancedState>()
                .get_stages()
                .iter()
                .map(|stage| stage.id)
                .collect();
            let order: Vec<String> = stages.iter().map(|id| id.to_string()).collect();
            let value = Value::Array(order.iter().map(|id| Value::String(id.clone())).collect());
            let moved = move_identify_stage(Some(&value), id.as_str(), delta as i64);
            app.global::<SettingsState>().invoke_ordered(
                "identify_order".into(),
                model(moved.into_iter().map(SharedString::from).collect()),
            );
        });
    }
    {
        let weak = app.as_weak();
        state.on_stage_toggled(move |id, on| {
            let Some(app) = weak.upgrade() else { return };
            let key = stage_key(id.as_str());
            if key.is_empty() {
                return;
            }
            // The row owns the same setting the Shoot sheet and the Photo
            // helpers switch; one write reaches all three.
            let settings = app.global::<SettingsState>();
            settings.invoke_toggled(key.into(), on);
            // OCR runs only while a reader is on. Ticking the row with every
            // reader off would show a stage that still does nothing, so it
            // puts the plate and number readers back too.
            if on && id.as_str() == "ocr" {
                if app.global::<AdvancedState>().get_ocr_readers_off() {
                    for reader in ["read_plates", "read_numbers"] {
                        settings.invoke_toggled(reader.into(), true);
                    }
                }
            }
        });
    }
    {
        let ctl = ctl.clone();
        let weak = app.as_weak();
        state.on_developer_toggled(move |on| {
            let Some(app) = weak.upgrade() else { return };
            app.global::<AdvancedState>().set_developer_shown(on);
            save_pref(&ctl, DEVELOPER_KEY, if on { "1" } else { "0" });
            if on {
                load_developer(&app);
            }
        });
    }
    {
        let weak = app.as_weak();
        state.on_field_edited(move |key, words| {
            if let Some(app) = weak.upgrade() {
                app.global::<SettingsState>().invoke_edited(key, words);
            }
        });
    }
    {
        let weak = app.as_weak();
        state.on_developer_reset(move |group| {
            let Some(app) = weak.upgrade() else { return };
            let keys: &[&str] = if group == "decider" {
                &DECIDER_KEYS
            } else {
                &VLM_KEYS
            };
            let settings = app.global::<SettingsState>();
            for key in keys {
                settings.invoke_edited((*key).into(), "".into());
            }
        });
    }
}

fn load_developer(app: &App) {
    with_exec(|exec| {
        exec.call(app, "model_overrides", json!({}), |app, result| {
            let advanced = app.global::<AdvancedState>();
            let Ok(value) = result else {
                advanced.set_vlm_status(one("Could not read the override status.").into());
                advanced.set_decider_status(one("Could not read the override status.").into());
                return;
            };
            let group = |key: &str| value.get(key).cloned().unwrap_or(Value::Null);
            let words = |group: &Value| -> (String, Vec<SharedString>) {
                let overridden = group
                    .get("overridden")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let name = group.get("name").and_then(Value::as_str).unwrap_or("");
                let model = group.get("model").and_then(Value::as_str).unwrap_or("");
                let named = if !name.is_empty() { name } else { model };
                let status = if overridden {
                    format!("{}: {named}", one("Overridden"))
                } else if named.is_empty() {
                    one("Default")
                } else {
                    format!("{}: {named}", one("Default"))
                };
                let warnings = group
                    .get("warnings")
                    .and_then(Value::as_array)
                    .map(|rows| {
                        rows.iter()
                            .filter_map(Value::as_str)
                            .map(SharedString::from)
                            .collect()
                    })
                    .unwrap_or_default();
                (status, warnings)
            };
            let (vlm_status, vlm_warnings) = words(&group("vlm"));
            let (decider_status, decider_warnings) = words(&group("decider"));
            advanced.set_vlm_status(vlm_status.into());
            advanced.set_vlm_warnings(model(vlm_warnings));
            advanced.set_decider_status(decider_status.into());
            advanced.set_decider_warnings(model(decider_warnings));
        });
    });
}

fn cell_index(kind: &str, width: f64) -> i32 {
    conrod_view::layout::cell_index(kind, width) as i32
}

fn stage_meta(id: &str) -> (&'static str, &'static str, &'static str) {
    STAGES
        .iter()
        .find(|(key, _, _, _)| *key == id)
        .map(|(_, label, badge, hint)| (*label, *badge, *hint))
        .unwrap_or(("", "", ""))
}

/// The settings key each stage row's run switch owns. OCR and the Decider
/// have had an album switch for a while (the Shoot sheet and the Photo
/// helpers use the same keys); Vision's is the vision model switch. The row
/// is the same setting, never a second one.
fn stage_key(id: &str) -> &'static str {
    match id {
        "ocr" => "identify_ocr",
        "decision" => "identify_decision",
        "vision" => "use_vlm",
        _ => "",
    }
}

/// Whether a stage runs in the draft. Absent means on, as it does in the
/// settings loader, so an older draft never reads as off. OCR also needs a
/// reader: the engine skips the stage when plates, numbers and text are all
/// off, so the row reads off then too, as the Photo helpers do.
fn stage_runs(draft: &Map<String, Value>, id: &str) -> bool {
    let key = stage_key(id);
    if key.is_empty() || !draft.get(key).and_then(Value::as_bool).unwrap_or(true) {
        return false;
    }
    id != "ocr" || ocr_reader_on(draft)
}

/// Whether any OCR reader (plates, race numbers, signs and text) is on.
fn ocr_reader_on(draft: &Map<String, Value>) -> bool {
    ["read_plates", "read_numbers", "read_text"]
        .iter()
        .any(|key| draft.get(*key).and_then(Value::as_bool).unwrap_or(true))
}

/// "OCR", "OCR and Decider", "OCR, Decider and Vision".
fn join_stage_names(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_string(),
        [first, last] => format!("{first} and {last}"),
        _ => {
            let (last, rest) = names.split_last().expect("a non-empty list");
            format!("{} and {last}", rest.join(", "))
        }
    }
}

fn same_order(order: &[String], wanted: &[&str; 3]) -> bool {
    order.len() == wanted.len() && order.iter().map(String::as_str).eq(wanted.iter().copied())
}

/// Redraw the workflow block and the developer fields from the draft: called
/// after every change the page pushes, so the stage list, the presets' ticks,
/// the preview and the dirty dot are the draft's own.
pub fn sync(app: &App, draft: &Map<String, Value>, saved: &Map<String, Value>) {
    let order = normalize_identify_order(draft.get("identify_order"));
    let saved_order = normalize_identify_order(saved.get("identify_order"));
    let parallel = draft
        .get("identify_parallel")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let serial = with_ctl(|ctl| {
        ctl.borrow()
            .vram
            .as_ref()
            .map(|vram| vram.mode == "serial")
            .unwrap_or(false)
    })
    .unwrap_or(false);

    let state = app.global::<AdvancedState>();
    state.set_parallel(parallel);
    // The stage switches are the same settings the Shoot sheet and the Photo
    // helpers own, so a change made anywhere marks the order block dirty too.
    let stage_flags_changed = order.iter().any(|id| {
        let key = stage_key(id);
        if key.is_empty() {
            return false;
        }
        let now = draft.get(key).and_then(Value::as_bool).unwrap_or(true);
        let was = saved.get(key).and_then(Value::as_bool).unwrap_or(true);
        now != was
    });
    state.set_order_dirty(order != saved_order || stage_flags_changed);
    state.set_ocr_readers_off(!ocr_reader_on(draft));

    let on: Vec<bool> = order.iter().map(|id| stage_runs(draft, id)).collect();
    let enabled: Vec<&String> = order
        .iter()
        .zip(&on)
        .filter_map(|(id, on)| on.then_some(id))
        .collect();
    let stages: Vec<StageRow> = order
        .iter()
        .enumerate()
        .map(|(index, id)| {
            let (label, badge, hint) = stage_meta(id);
            StageRow {
                id: id.as_str().into(),
                label: one(label).into(),
                badge: badge.into(),
                hint: one(hint).into(),
                position: index as i32,
                enabled: on[index],
                a11y: t("Run {stage}", Some(&[("stage", one(label))]), None).into(),
            }
        })
        .collect();
    state.set_stages(model(stages));

    let presets: Vec<PresetRow> = PRESETS
        .iter()
        .map(|(id, label, wanted)| PresetRow {
            id: (*id).into(),
            label: one(label).into(),
            active: same_order(&order, wanted),
        })
        .collect();
    state.set_preset_options(model(
        PRESETS
            .iter()
            .map(|(id, _, _)| SharedString::from(*id))
            .collect(),
    ));
    state.set_preset_labels(model(
        PRESETS
            .iter()
            .map(|(_, label, _)| SharedString::from(one(label)))
            .collect(),
    ));
    state.set_preset_current(
        PRESETS
            .iter()
            .find(|(_, _, wanted)| same_order(&order, wanted))
            .map(|(id, _, _)| SharedString::from(*id))
            .unwrap_or_default(),
    );
    state.set_presets(model(presets));

    state.set_order_hint(
        one(if parallel {
            if serial {
                "Sets the handoff order between your local GPU stages and the flowchart layout."
            } else {
                "Sets the flowchart layout and the fallback order when parallel mode is turned off."
            }
        } else {
            "Stages run one after another in this exact order."
        })
        .into(),
    );

    let (kind, pills): (&str, Vec<SharedString>) = if parallel {
        if serial {
            // The GPU handoff names only the stages that run: OCR keeps its
            // CPU pass, then the enabled local model stages take turns.
            let mut pills: Vec<SharedString> = Vec::new();
            if stage_runs(draft, "ocr") {
                pills.push(format!("{} (CPU)", one("OCR")).into());
            }
            let gpu: Vec<&str> = enabled
                .iter()
                .filter(|key| key.as_str() == "decision" || key.as_str() == "vision")
                .map(|key| stage_meta(key).0)
                .collect();
            if !gpu.is_empty() {
                pills.push(format!("{} (GPU)", gpu.join(" → ")).into());
            }
            ("Hybrid parallel", pills)
        } else {
            (
                "Parallel",
                enabled
                    .iter()
                    .map(|key| SharedString::from(one(stage_meta(key).0)))
                    .collect(),
            )
        }
    } else {
        (
            "Sequential",
            enabled
                .iter()
                .enumerate()
                .map(|(index, key)| {
                    SharedString::from(format!("{:02} · {}", index + 1, one(stage_meta(key).0)))
                })
                .collect(),
        )
    };
    state.set_preview_kind(one(kind).into());
    state.set_preview_pills(model(pills));

    // Only the stages that run are numbered; the rest are named in one plain
    // sentence under the preview, so a switched-off stage is never a phantom
    // place in the order.
    let off: Vec<&str> = order
        .iter()
        .zip(&on)
        .filter_map(|(id, on)| (!on).then_some(stage_meta(id).0))
        .collect();
    let off_note = if off.is_empty() {
        String::new()
    } else if off.len() == order.len() {
        one("Every stage is off. Identify has nothing to run.")
    } else if off.len() == 1 {
        t(
            "{stage} is off.",
            Some(&[("stage", off[0].to_string())]),
            None,
        )
    } else {
        t(
            "{stages} are off.",
            Some(&[("stages", join_stage_names(&off))]),
            None,
        )
    };
    state.set_preview_off_note(off_note.into());

    let (warn, note) = if serial {
        (
            true,
            "This graphics card fits one local model at a time. With parallel on, CPU OCR runs alongside Decider and Vision while the two local GPU models take turns in your order below.",
        )
    } else if parallel {
        (
            false,
            "Full parallel active: OCR, Decider, and Vision will run at the same time on the next Identify run.",
        )
    } else {
        (
            false,
            "Your setup can run OCR, Decider, and Vision simultaneously (e.g., CPU OCR + local GPU Decider + LAN/cloud Vision or ample VRAM).",
        )
    };
    state.set_hardware_warn(warn);
    state.set_hardware_note(one(note).into());

    state.set_vlm_rows(model(dev_rows(&VLM_KEYS, draft, saved)));
    state.set_decider_rows(model(dev_rows(&DECIDER_KEYS, draft, saved)));
}

fn dev_rows(
    keys: &[&str],
    draft: &Map<String, Value>,
    saved: &Map<String, Value>,
) -> Vec<DevFieldRow> {
    keys.iter()
        .filter_map(|key| {
            let field = catalog::field_of(key)?;
            let text = draft.get(*key).map(word).unwrap_or_default();
            let changed = !catalog::same_value(draft.get(*key), saved.get(*key));
            Some(DevFieldRow {
                key: (*key).into(),
                label: field.label.into(),
                hint: field.hint.unwrap_or("").into(),
                text: text.into(),
                changed,
            })
        })
        .collect()
}

fn word(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(on) => on.to_string(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;
    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize, Model};

    fn map(value: Value) -> Map<String, Value> {
        match value {
            Value::Object(map) => map,
            _ => panic!("not an object"),
        }
    }

    fn page(tab: &str, name: &str) -> crate::App {
        testing::backend();
        let app = testing::window();
        app.window().set_size(LogicalSize::new(1440.0, 2400.0));
        app.global::<crate::AppState>().set_page("settings".into());
        let prefs = Prefs::load(std::env::temp_dir().join(format!(
            "conrod-settings-extra-{name}-{}.json",
            std::process::id()
        )));
        crate::screens::settings::install(
            &app,
            Some(tab),
            Some(json!({
                "identify_parallel": false,
                "identify_order": ["ocr", "decision", "vision"],
                "identify_ocr": true,
                "identify_decision": true,
                "use_vlm": true,
                "read_plates": true,
                "read_numbers": true,
                "read_text": true,
            })),
            Rc::new(RefCell::new(None)),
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

    fn at_control(app: &crate::App, label: &str) -> Option<(LogicalPosition, LogicalSize)> {
        use i_slint_backend_testing::{AccessibleRole, ElementHandle};
        settle(app);
        let interactive = [
            AccessibleRole::Button,
            AccessibleRole::Switch,
            AccessibleRole::Checkbox,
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

    #[test]
    fn the_save_bar_stays_at_the_window_bottom() {
        testing::backend();
        let app = testing::window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<crate::AppState>().set_page("settings".into());
        let prefs = Prefs::load(
            std::env::temp_dir().join(format!("conrod-settings-bar-{}.json", std::process::id())),
        );
        crate::screens::settings::install(
            &app,
            Some("culling"),
            Some(json!({})),
            Rc::new(RefCell::new(None)),
            Rc::new(RefCell::new(prefs)),
        );
        settle(&app);
        let (at, size) = at_control(&app, "Save changes").expect("the save bar is on the page");
        assert!(
            at.y + size.height > 860.0 && at.y + size.height <= 920.0,
            "the save bar sits at the window's bottom: y {} + {}",
            at.y,
            size.height
        );
    }

    #[test]
    fn the_save_actions_follow_the_form_edge_as_the_window_grows() {
        let app = page("culling", "bar-x");
        for (width, height) in [
            (900.0, 620.0),
            (1440.0, 920.0),
            (1920.0, 1080.0),
            (2560.0, 1440.0),
        ] {
            app.window().set_size(LogicalSize::new(width, height));
            // The fold button spans the full card width: the card's right edge
            // is the form's edge (the right-most card's, when the page lays cards in columns).
            let (fold, fold_size) = at_control(&app, "Detection tuning").expect("the advanced fold");
            let column = fold_size.width;
            // Culling has 3 cards ("Culling" in col 0; "Colour labels" +
            // "Detection tuning" stacked in col 1): 1 col at 900 px, 2 cols
            // from 1440 px up, so the fold always ends at the form's right edge.
            let form_right = fold.x + fold_size.width;
            if width < 1000.0 {
                assert!(
                    (width - form_right - 24.0).abs() < 0.5,
                    "{width} px: the form should leave a 24 px margin"
                );
            } else {
                // A column never grows past a readable measure (860 px alone,
                // 720 px side by side) and the grid stays inside the window.
                assert!(column <= 720.5, "{width} px: a column of {column} px is too wide");
                assert!(form_right <= width - 24.0 + 0.5, "{width} px: the grid leaves the window");
                assert!(
                    fold.x > 600.0,
                    "{width} px: the third card should stand in the right column, not col 0"
                );
            }
            let (discard, discard_size) = at_control(&app, "Discard").expect("Discard on the bar");
            let (save, save_size) = at_control(&app, "Save changes").expect("Save on the bar");
            let save_right = save.x + save_size.width;
            let gap = save.x - (discard.x + discard_size.width);
            assert!(
                (save_right - form_right).abs() < 0.5,
                "{width} px: Save ends at {save_right}, form ends at {form_right}"
            );
            assert!(
                discard.x >= 0.0 && discard.x < save.x && save_right <= width,
                "{width} px: actions must fit from Discard at {} to Save at {save_right}",
                discard.x
            );
            assert!(
                (gap - 12.0).abs() < 0.5,
                "{width} px: expected 12 px between Discard and Save, found {gap}"
            );
        }
    }

    #[test]
    fn the_cache_line_names_the_total_and_only_the_stores_the_engine_sent() {
        let full = json!({
            "total": { "files": 2356, "bytes": 12_582_912 },
            "thumbs": { "files": 2000, "bytes": 1 },
            "previews": { "files": 300, "bytes": 1 },
            "crops": { "files": 56, "bytes": 1 },
            "orphaned": { "files": 0, "bytes": 0 },
        });
        let line = cache_hint(&full);
        assert!(line.starts_with("2,356 cached files · 12.0 MB"), "{line}");
        assert!(line.contains("2,000 thumbnails"), "{line}");
        assert!(line.contains("300 previews"), "{line}");
        assert!(line.contains("56 crops"), "{line}");
        assert!(line.contains("0 unused"), "{line}");
        // The mock sends the total alone: no invented thumbnails line.
        let total = json!({ "total": { "files": 64, "bytes": 3_200_000 } });
        assert_eq!(cache_hint(&total), "64 cached files · 3.1 MB");
        assert_eq!(
            cache_hint(&json!({})),
            "See how much space thumbnails, previews and temporary files use."
        );
    }

    #[test]
    fn the_stage_order_normalises_and_the_presets_compare_by_value() {
        let draft = map(json!({ "identify_order": ["vision", "ocr", "decision"] }));
        assert_eq!(
            normalize_identify_order(draft.get("identify_order")),
            ["vision", "ocr", "decision"]
        );
        assert!(same_order(
            &normalize_identify_order(draft.get("identify_order")),
            &["vision", "ocr", "decision"]
        ));
        assert!(!same_order(
            &normalize_identify_order(draft.get("identify_order")),
            &["ocr", "decision", "vision"]
        ));
        // A bogus order is completed to the default stages.
        assert_eq!(
            normalize_identify_order(Some(&json!(["nonsense", "decision"]))),
            ["decision", "ocr", "vision"]
        );
    }

    #[test]
    fn the_page_starts_on_the_default_stage_order_and_the_display_prefs() {
        let app = page("culling", "starts");
        let advanced = app.global::<AdvancedState>();
        let stages: Vec<String> = advanced
            .get_stages()
            .iter()
            .map(|stage| stage.id.to_string())
            .collect();
        assert_eq!(stages, ["ocr", "decision", "vision"]);
        assert_eq!(advanced.get_preview_kind(), "Sequential");
        assert_eq!(advanced.get_stages().row_count(), 3);
        let presets = advanced.get_presets();
        assert!(presets.row_data(0).unwrap().active, "the default preset");
        assert!(!presets.row_data(1).unwrap().active);
        assert_eq!(advanced.get_vlm_rows().row_count(), 4);
        assert_eq!(advanced.get_decider_rows().row_count(), 3);
    }

    #[test]
    fn every_tab_shows_its_body_and_the_display_theme_switches() {
        let app = page("maintenance", "tabs");
        let nav: Vec<String> = app
            .global::<SettingsState>()
            .get_nav()
            .iter()
            .map(|row| row.label.to_string())
            .collect();
        assert_eq!(
            nav,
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
        assert!(at_control(&app, "Check setup").is_some());
        assert!(at_control(&app, "Reset library…").is_some());
        // The Display theme is the live palette and a pick moves it.
        let theme = app.global::<crate::Theme>();
        theme.set_name("charcoal".into());
        app.global::<AdvancedState>()
            .invoke_theme_picked("light".into());
        assert_eq!(theme.get_name(), "light");
        // General hosts Display and Language.
        app.global::<SettingsState>()
            .invoke_pick_section("general".into());
        settle(&app);
        assert!(at_control(&app, "Language").is_some(), "General shows Language");
        assert_every_control_is_named(&app);
        // About has its update card's controls.
        app.global::<SettingsState>()
            .invoke_pick_section("about".into());
        settle(&app);
        for label in ["Check for updates", "What's new", "Releases"] {
            assert!(at_control(&app, label).is_some(), "About shows {label}");
        }
        assert_every_control_is_named(&app);
        app.global::<SettingsState>()
            .invoke_pick_section("advanced".into());
        settle(&app);
        assert_every_control_is_named(&app);
    }

    /// Every interactive control on the page says what it is: a tab body that
    /// adds a nameless switch or button fails here.
    fn assert_every_control_is_named(app: &crate::App) {
        use i_slint_backend_testing::{AccessibleRole, ElementRoot};
        use std::ops::ControlFlow;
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
        let mut unnamed = Vec::new();
        app.root_element().visit_descendants(|element| {
            let Some(role) = element.accessible_role() else {
                return ControlFlow::<()>::Continue(());
            };
            if !interactive.contains(&role) {
                return ControlFlow::Continue(());
            }
            let named = element
                .accessible_label()
                .is_some_and(|words| !words.trim().is_empty());
            if !named {
                unnamed.push(format!("{role:?} at {:?}", element.absolute_position()));
            }
            ControlFlow::Continue(())
        });
        assert!(unnamed.is_empty(), "controls with no name: {unnamed:#?}");
    }

    #[test]
    fn the_maintenance_tab_asks_before_it_clears_or_resets() {
        let app = page("maintenance", "confirm");
        let state = app.global::<MaintenanceState>();
        assert!(!state.get_confirm_open());
        click_on(&app, "Reset library…");
        assert!(state.get_confirm_open());
        assert_eq!(state.get_confirm_title(), "Reset the library?");
        assert_eq!(state.get_confirm_action(), "Reset everything");
        assert!(state.get_confirm_danger());
        click_on(&app, "Cancel");
        settle(&app);
        assert!(!state.get_confirm_open(), "Cancel closes it");

        click_on(&app, "Clear unused cache");
        assert!(state.get_confirm_open());
        assert_eq!(state.get_confirm_title(), "Clear cached files?");
        assert_eq!(state.get_confirm_action(), "Clear cache");
        assert!(!state.get_confirm_danger());
        click_on(&app, "Clear cache");
        settle(&app);
        assert!(!state.get_confirm_open());
    }

    #[test]
    fn a_stage_move_reorders_the_draft_and_the_preview() {
        let app = page("advanced", "stages");
        let advanced = app.global::<AdvancedState>();
        assert_eq!(advanced.get_preview_kind(), "Sequential");
        advanced.invoke_stage_moved("vision".into(), -1);
        let stages: Vec<String> = app
            .global::<AdvancedState>()
            .get_stages()
            .iter()
            .map(|stage| stage.id.to_string())
            .collect();
        assert_eq!(stages, ["ocr", "vision", "decision"]);
        assert!(app.global::<SettingsState>().get_dirty());
        let preview: Vec<String> = app
            .global::<AdvancedState>()
            .get_preview_pills()
            .iter()
            .map(|pill| pill.to_string())
            .collect();
        assert_eq!(preview, ["01 · OCR", "02 · Vision", "03 · Decider"]);
    }

    #[test]
    fn a_stage_ticked_off_writes_its_setting_renumbers_the_summary_and_makes_its_moves_inert() {
        let app = page("advanced", "stage-off");
        let advanced = app.global::<AdvancedState>();
        let order = || -> Vec<String> {
            app.global::<AdvancedState>()
                .get_stages()
                .iter()
                .map(|stage| stage.id.to_string())
                .collect()
        };
        assert_eq!(order(), vec!["ocr", "decision", "vision"]);
        assert_eq!(
            advanced.get_preview_pills().row_count(),
            3,
            "all three stages are numbered with everything on"
        );
        assert_eq!(advanced.get_preview_off_note(), "");
        // The checkbox exists under its plain spoken name.
        assert!(
            at_control(&app, "Run OCR").is_some(),
            "the OCR row carries a Run OCR checkbox"
        );

        // Unticking OCR turns the stage off in the same setting the Shoot
        // sheet and the Photo helpers own.
        advanced.invoke_stage_toggled("ocr".into(), false);
        settle(&app);
        let advanced = app.global::<AdvancedState>();
        assert!(!advanced.get_stages().row_data(0).unwrap().enabled);
        assert!(
            app.global::<SettingsState>().get_dirty(),
            "the switch is an unsaved draft change"
        );
        let pills: Vec<String> = advanced
            .get_preview_pills()
            .iter()
            .map(|pill| pill.to_string())
            .collect();
        assert_eq!(pills, vec!["01 · Decider", "02 · Vision"]);
        assert_eq!(advanced.get_preview_off_note(), "OCR is off.");

        // A dimmed row's arrows do nothing: the stored order is kept for the
        // day the stage comes back.
        let before = order();
        click_on(&app, "Move OCR later");
        assert_eq!(order(), before, "an off row cannot be moved");

        // Turning it back on restores its place and the full numbering.
        app.global::<AdvancedState>()
            .invoke_stage_toggled("ocr".into(), true);
        settle(&app);
        let advanced = app.global::<AdvancedState>();
        assert!(advanced.get_stages().row_data(0).unwrap().enabled);
        assert_eq!(
            advanced
                .get_preview_pills()
                .iter()
                .map(|pill| pill.to_string())
                .collect::<Vec<_>>(),
            ["01 · OCR", "02 · Decider", "03 · Vision"]
        );
        assert_eq!(advanced.get_preview_off_note(), "");
    }

    #[test]
    fn the_ocr_row_follows_its_readers_and_ticking_it_brings_a_reader_back() {
        // OCR needs a reader: ticked in the draft but with plates, numbers and
        // text all off, the engine skips the stage, so the row reads off.
        let all_on = map(json!({"identify_ocr": true}));
        assert!(stage_runs(&all_on, "ocr"));
        let no_readers = map(json!({
            "identify_ocr": true,
            "read_plates": false,
            "read_numbers": false,
            "read_text": false,
        }));
        assert!(!stage_runs(&no_readers, "ocr"), "no reader: the stage does nothing");
        assert!(stage_runs(&no_readers, "vision"), "other stages are untouched");
        let one_reader = map(json!({"identify_ocr": true, "read_plates": false,
            "read_numbers": true, "read_text": false}));
        assert!(stage_runs(&one_reader, "ocr"));
        assert!(!stage_runs(&map(json!({"identify_ocr": false})), "ocr"));

        // Through the page: with every reader off the row is off, and ticking
        // it turns the stage and the plate and number readers on.
        let app = page("advanced", "ocr-readers");
        let settings = app.global::<SettingsState>();
        for key in ["read_plates", "read_numbers", "read_text"] {
            settings.invoke_toggled(key.into(), false);
        }
        settle(&app);
        let advanced = app.global::<AdvancedState>();
        assert!(!advanced.get_stages().row_data(0).unwrap().enabled);
        assert!(advanced.get_ocr_readers_off());
        advanced.invoke_stage_toggled("ocr".into(), true);
        settle(&app);
        let advanced = app.global::<AdvancedState>();
        assert!(advanced.get_stages().row_data(0).unwrap().enabled, "ticking OCR makes it run");
        assert!(!advanced.get_ocr_readers_off());
    }

    #[test]
    fn a_stage_switched_here_shows_on_the_photo_helpers_at_once() {
        let app = page("advanced", "stage-helpers");
        crate::screens::ai_settings::install(&app, None, None);
        settle(&app);
        // The card's draft is the same saved settings the page holds.
        crate::screens::ai_settings::adopt_settings(
            &app,
            &json!({
                "identify_ocr": true,
                "identify_decision": true,
                "use_vlm": true,
                "read_plates": true,
                "read_numbers": true,
                "read_text": true,
                "moments_detect": true,
                "moments_rank": true,
            }),
        );
        let helper = |app: &crate::App, id: &str| {
            let rows = app.global::<crate::AiState>().get_helpers();
            (0..rows.row_count())
                .filter_map(|index| rows.row_data(index))
                .find(|row| row.id.as_str() == id)
                .unwrap_or_else(|| panic!("helper {id}"))
        };
        assert!(helper(&app, "plates").on, "OCR is on");
        assert!(helper(&app, "moments").on);
        let advanced = app.global::<AdvancedState>();
        advanced.invoke_stage_toggled("ocr".into(), false);
        advanced.invoke_stage_toggled("decision".into(), false);
        settle(&app);
        assert!(!helper(&app, "plates").on, "the plate helper follows the OCR row");
        assert!(!helper(&app, "race-numbers").on);
        assert!(!helper(&app, "moments").on, "the moments helper follows the Decider row");
        // And back: the helper's own switch and the row are one setting.
        advanced.invoke_stage_toggled("ocr".into(), true);
        advanced.invoke_stage_toggled("decision".into(), true);
        settle(&app);
        assert!(helper(&app, "plates").on);
        assert!(helper(&app, "moments").on);
    }

    #[test]
    fn every_stage_off_says_identify_has_nothing_to_run() {
        testing::backend();
        let app = testing::window();
        let draft = map(json!({
            "identify_order": ["ocr", "decision", "vision"],
            "identify_ocr": false,
            "identify_decision": false,
            "use_vlm": false,
        }));
        sync(&app, &draft, &map(json!({})));
        let advanced = app.global::<AdvancedState>();
        assert_eq!(advanced.get_preview_pills().row_count(), 0);
        assert_eq!(
            advanced.get_preview_off_note(),
            "Every stage is off. Identify has nothing to run."
        );
        // A saved map and a draft with all off agree: nothing is dirty.
        sync(&app, &draft, &draft);
        assert!(!app.global::<AdvancedState>().get_order_dirty());
    }

    #[test]
    fn the_bootstrap_fills_the_about_counts_the_flatpak_view_and_the_serial_note() {
        let app = page("about", "bootstrap");
        let bootstrap = json!({
            "install_kind": "flatpak",
            "identifyVram": { "mode": "serial" },
            "settings": { "scan_profile": "motorsport", "blur_strictness": "moderate" },
            "jobs": [
                { "id": 1, "total": 100, "settings_json": "{\"blur_strictness\":\"strict\"}" },
                { "id": 2, "total": 20 },
            ],
        });
        let draft = map(
            json!({ "identify_parallel": true, "identify_order": ["vision", "ocr", "decision"] }),
        );
        let saved = map(json!({ "identify_parallel": false }));
        load(&app, &bootstrap, &draft, &saved);
        let about = app.global::<AboutState>();
        assert!(
            about.get_flatpak(),
            "a Flatpak explains its own update path"
        );
        assert_eq!(about.get_album_count(), "2");
        assert_eq!(about.get_photo_count(), "120");
        let overrides = about.get_overrides();
        assert_eq!(overrides.row_count(), 7);
        assert_eq!(overrides.row_data(0).unwrap().value, "defaults");
        assert!(overrides.row_data(0).unwrap().muted);
        assert_eq!(overrides.row_data(1).unwrap().value, "1 album");
        assert!(!overrides.row_data(1).unwrap().muted);
        // The serial card warns; the parallel draft is shown and dirty.
        let advanced = app.global::<AdvancedState>();
        assert!(advanced.get_hardware_warn());
        assert!(advanced
            .get_hardware_note()
            .contains("one local model at a time"));
        assert!(advanced.get_parallel());
        assert!(advanced.get_order_dirty());
        assert_eq!(advanced.get_preview_kind(), "Hybrid parallel");
        assert_eq!(
            advanced
                .get_preview_pills()
                .iter()
                .map(|pill| pill.to_string())
                .collect::<Vec<_>>(),
            ["OCR (CPU)", "Vision → Decider (GPU)"]
        );
    }
}
