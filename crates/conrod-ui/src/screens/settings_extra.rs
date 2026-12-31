//! The three non-generic Settings tab bodies (L51b): Maintenance, About
//! Conrod, and Advanced (the Display section, the reading order and the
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

use conrod_view::format::plural;
use conrod_view::i18n::{fmt_number, t, AUTO, STORAGE_KEY};
use conrod_view::scan_page::step_purpose;
use conrod_view::settings::{self as catalog, move_identify_stage, normalize_identify_order};
use conrod_view::stage_state::stage_name;
use conrod_view::updates::updates_view;
use serde_json::{json, Map, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::bridge::exec::Exec;
use crate::models::kept;
use crate::prefs::Prefs;
use crate::{
    AboutState, AdvancedState, App, DevFieldRow, HealthRow, MaintenanceState, OverrideRow,
    SettingsState, StageRow,
};

/// The pref that says the developer override rows are shown.
const DEVELOPER_KEY: &str = "conrod-show-developer-options";

/// The reading steps, each with the scan step it is: the Scan page and this
/// one call them the same.
const STAGES: [(&str, &str); 3] = [
    ("ocr", "identify:ocr"),
    ("decision", "identify:decision"),
    ("vision", "identify:vision"),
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
        let version = app.global::<crate::Shell>().get_version();
        about.set_running_beta(crate::update::is_pre_release(&version));
        about.set_version(version);
        about.set_library_path(ctl.root.to_string_lossy().into_owned().into());
        fill_language(app, &prefs);
        let advanced = app.global::<AdvancedState>();
        let manage = prefs
            .get(crate::color::MANAGE_PREVIEWS_KEY)
            .map(|value| value != "false")
            .unwrap_or(true);
        advanced.set_manage_previews(manage);
        crate::color::set_manage_previews(manage);
        advanced.set_developer_shown(prefs.get(DEVELOPER_KEY) == Some("1"));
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
            // What nobody can have yet is not something this computer lacks.
            let missing = |row: &&Value| {
                row.get("available") == Some(&Value::Bool(false))
                    && row.get("ready") != Some(&Value::Bool(true))
            };
            let rows: Vec<HealthRow> = rows
                .iter()
                .filter(|row| !missing(row))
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

/// A tab came up: what it says about the library is read again, since albums
/// and saved previews come and go between two looks at it.
pub fn shown(app: &App, tab: &str, saved: &Map<String, Value>) {
    match tab {
        "advanced" => refresh_cache(app),
        "about" => {
            let saved = saved.clone();
            with_exec(|exec| {
                exec.call(app, "jobs", json!({}), move |app, result| {
                    if let Ok(Value::Array(jobs)) = result {
                        fill_library(app, &jobs, &saved);
                    }
                });
            });
            count_known(app);
        }
        _ => {}
    }
}

fn count_known(app: &App) {
    with_exec(|exec| {
        exec.call(app, "known", json!({}), |app, result| {
            if let Ok(Value::Array(rows)) = result {
                app.global::<AboutState>()
                    .set_known_count(rows.len() as i32);
            }
        });
    });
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

/// The space the saved pictures take, and what they are.
fn cache_hint(info: &Value) -> String {
    let Some(total) = info.get("total") else {
        return String::new();
    };
    let count = |entry: &Value, key: &str| entry.get(key).and_then(Value::as_i64).unwrap_or(0);
    let files = count(total, "files");
    if files == 0 {
        return one("Nothing is stored.");
    }
    let line = t(
        "{size} in {files}",
        Some(&[
            ("size", megabytes(count(total, "bytes"))),
            ("files", plural(files, "file", "files")),
        ]),
        None,
    );
    let parts: Vec<String> = [
        ("thumbs", "thumbnails"),
        ("previews", "previews"),
        ("crops", "crops"),
        ("orphaned", "unused"),
    ]
    .into_iter()
    .filter_map(|(key, word)| {
        let files = count(info.get(key)?, "files");
        (files > 0).then(|| format!("{} {}", fmt_number(files as f64), one(word)))
    })
    .collect();
    if parts.is_empty() {
        format!("{line}.")
    } else {
        format!("{line}: {}.", parts.join(", "))
    }
}

fn megabytes(bytes: i64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb < 1024.0 {
        format!("{mb:.1} MB")
    } else {
        format!("{:.1} GB", mb / 1024.0)
    }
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
            one("All albums go, with their bursts, keepers and marks. Known vehicles, learned focus models and your photo files stay.")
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
                                    ("size", megabytes(freed)),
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
        state.on_open_new_version(move || {
            let Some(app) = weak.upgrade() else { return };
            let version = app.global::<crate::UpdateState>().get_version();
            let _ = crate::open::open_url(&crate::update::check::release_page(&version));
        });
    }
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
    for locale in conrod_view::i18n::spoken() {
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
        .filter(|(_, _, count)| *count > 0)
        .map(|(_, label, count)| OverrideRow {
            label: one(label).into(),
            value: conrod_view::format::plural(count, "album", "albums").into(),
        })
        .collect();
    state.set_overrides(kept(state.get_overrides(), overrides));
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

    count_known(app);
    refresh_cache(app);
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
        state.on_order_reset(move || {
            let Some(app) = weak.upgrade() else { return };
            let order = normalize_identify_order(None);
            app.global::<SettingsState>().invoke_ordered(
                "identify_order".into(),
                model(order.into_iter().map(SharedString::from).collect()),
            );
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
            if on && id.as_str() == "ocr" && app.global::<AdvancedState>().get_ocr_readers_off() {
                for reader in ["read_plates", "read_numbers"] {
                    settings.invoke_toggled(reader.into(), true);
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

/// What the scan calls a reading step, and what it does.
fn stage_words(id: &str) -> (String, String) {
    let step = STAGES
        .iter()
        .find(|(key, _)| *key == id)
        .map_or("", |(_, step)| *step);
    (stage_name(Some(step)), step_purpose(step))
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

/// Redraw the reading order and the developer fields from the draft: called
/// after every change the page pushes.
pub fn sync(app: &App, draft: &Map<String, Value>, saved: &Map<String, Value>) {
    let order = normalize_identify_order(draft.get("identify_order"));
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
    state.set_ocr_readers_off(!ocr_reader_on(draft));
    let stages: Vec<StageRow> = order
        .iter()
        .enumerate()
        .map(|(index, id)| {
            let (label, hint) = stage_words(id);
            StageRow {
                id: id.as_str().into(),
                label: label.into(),
                hint: hint.into(),
                position: index as i32,
                enabled: stage_runs(draft, id),
            }
        })
        .collect();
    let nothing = stages.iter().all(|stage| !stage.enabled);
    state.set_nothing_note(
        if nothing {
            one("With no step ticked, photos get their stars and nothing is read from them.")
        } else {
            String::new()
        }
        .into(),
    );
    state.set_stages(kept(state.get_stages(), stages));
    state.set_ordered(!parallel || serial);
    state.set_usual_order(order == normalize_identify_order(None));
    state.set_parallel(parallel);
    state.set_parallel_hint(
        one(if serial {
            "Your graphics card holds one model at a time: OCR runs beside them, and the two models still take turns."
        } else {
            "Quicker when your computer can hold every model at once. Results can differ a little."
        })
        .into(),
    );

    let rows = dev_rows(&VLM_KEYS, draft, saved);
    state.set_vlm_rows(kept(state.get_vlm_rows(), rows));
    let rows = dev_rows(&DECIDER_KEYS, draft, saved);
    state.set_decider_rows(kept(state.get_decider_rows(), rows));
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
            let (fold, fold_size) =
                at_control(&app, "Detection tuning").expect("the advanced fold");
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
                assert!(
                    column <= 720.5,
                    "{width} px: a column of {column} px is too wide"
                );
                assert!(
                    form_right <= width - 24.0 + 0.5,
                    "{width} px: the grid leaves the window"
                );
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
        assert_eq!(
            line,
            "12.0 MB in 2,356 files: 2,000 thumbnails, 300 previews, 56 crops."
        );
        // The mock sends the total alone: no invented thumbnails line.
        let total = json!({ "total": { "files": 64, "bytes": 3_200_000 } });
        assert_eq!(cache_hint(&total), "3.1 MB in 64 files.");
        assert_eq!(
            cache_hint(&json!({ "total": { "files": 0, "bytes": 0 } })),
            "Nothing is stored."
        );
        assert_eq!(cache_hint(&json!({})), "", "not read yet");
    }

    #[test]
    fn a_copy_updated_by_hand_is_offered_the_page_and_never_an_install() {
        use i_slint_backend_testing::ElementHandle;
        let app = page("about", "by-hand");
        app.global::<AboutState>().set_flatpak(false);
        let update = app.global::<crate::UpdateState>();
        update.set_version("2.0.0-beta.5".into());
        update.set_available(true);
        update.set_by_hand(true);
        settle(&app);
        assert!(at_control(&app, "Open download page").is_some());
        assert!(at_control(&app, "Install update and restart").is_none());
        assert!(
            ElementHandle::find_by_accessible_label(&app, "Version 2.0.0-beta.5 is out")
                .next()
                .is_some(),
            "the card names the new version"
        );
        update.set_by_hand(false);
        settle(&app);
        assert!(at_control(&app, "Open download page").is_none());
        assert!(at_control(&app, "Install update and restart").is_some());
    }

    #[test]
    fn about_shows_the_update_channel_choice_unless_flatpak_decides() {
        use i_slint_backend_testing::ElementHandle;
        let app = page("about", "channel");
        let about = app.global::<AboutState>();
        about.set_flatpak(false);
        about.set_version("2.0.0-beta.2".into());
        about.set_running_beta(true);
        let update = app.global::<crate::UpdateState>();
        update.set_channel("beta".into());
        update.set_portable(true);
        settle(&app);
        for label in ["Stable releases", "Beta releases"] {
            assert!(
                at_control(&app, label).is_some(),
                "About shows the {label} choice, portable copy included"
            );
        }
        let beta = ElementHandle::find_by_accessible_label(&app, "Beta releases")
            .find(|element| element.accessible_checked().unwrap_or(false))
            .expect("the beta choice is the checked one");
        assert_eq!(beta.accessible_enabled(), Some(true));
        assert!(
            ElementHandle::find_by_accessible_label(
                &app,
                "Beta versions come sooner and may have faults."
            )
            .next()
            .is_some(),
            "the beta hint shows while beta is chosen"
        );
        // While a check runs the choice cannot move.
        update.set_checking(true);
        settle(&app);
        let beta = ElementHandle::find_by_accessible_label(&app, "Beta releases")
            .find(|element| element.accessible_checked().unwrap_or(false))
            .expect("the beta choice is still there while checking");
        assert_eq!(beta.accessible_enabled(), Some(false));
        update.set_checking(false);
        // A failed save shows in the card instead of swallowing the choice.
        update.set_save_error("disk full".into());
        settle(&app);
        assert!(
            ElementHandle::find_by_accessible_label(&app, "Could not save that choice: disk full")
                .next()
                .is_some(),
            "the save failure is shown in the App updates card"
        );
        update.set_save_error("".into());
        // The control is host-controlled: the handler stores the choice and
        // only then moves the checked segment.
        {
            let weak = app.as_weak();
            update.on_set_channel(move |word| {
                if let Some(app) = weak.upgrade() {
                    app.global::<crate::UpdateState>().set_channel(word);
                }
            });
        }
        click_on(&app, "Stable releases");
        settle(&app);
        let stable = ElementHandle::find_by_accessible_label(&app, "Stable releases")
            .find(|element| element.accessible_checked().unwrap_or(false))
            .expect("picking Stable releases checks it");
        assert_eq!(stable.accessible_enabled(), Some(true));
        // On stable while running a beta, the hint says the beta is kept.
        update.set_channel("stable".into());
        settle(&app);
        assert!(
            ElementHandle::find_by_accessible_label(
                &app,
                "You keep this beta until a newer stable version is out."
            )
            .next()
            .is_some(),
            "the stable hint shows while running a beta"
        );
        // Flatpak decides there: no choice row at all.
        about.set_flatpak(true);
        settle(&app);
        assert!(
            at_control(&app, "Stable releases").is_none(),
            "a Flatpak shows no channel choice"
        );
    }

    #[test]
    fn a_stored_order_with_nonsense_in_it_is_made_whole() {
        let order = |value: Value| normalize_identify_order(Some(&value));
        assert_eq!(
            order(json!(["vision", "ocr", "decision"])),
            ["vision", "ocr", "decision"]
        );
        assert_eq!(
            order(json!(["nonsense", "decision"])),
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
        assert!(advanced.get_ordered() && advanced.get_usual_order());
        // The steps have the names the Scan page has for them.
        let names: Vec<String> = advanced
            .get_stages()
            .iter()
            .map(|stage| stage.label.to_string())
            .collect();
        assert_eq!(names, ["OCR", "Spotting moments", "Vision"]);
        assert!(advanced
            .get_stages()
            .iter()
            .all(|stage| !stage.hint.is_empty()));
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
        // General hosts Display, and Language only where there is a second one.
        app.global::<SettingsState>()
            .invoke_pick_section("general".into());
        settle(&app);
        assert!(
            at_control(&app, "Language").is_none(),
            "English is all there is"
        );
        let about = app.global::<AboutState>();
        let options = about.get_language_options();
        about.set_language_options(model(vec!["auto".into(), "en".into(), "de".into()]));
        settle(&app);
        assert!(
            at_control(&app, "Language").is_some(),
            "General shows Language"
        );
        about.set_language_options(options);
        settle(&app);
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

    fn stage_ids(app: &crate::App) -> Vec<String> {
        app.global::<AdvancedState>()
            .get_stages()
            .iter()
            .map(|stage| stage.id.to_string())
            .collect()
    }

    #[test]
    fn the_steps_move_and_go_back_to_the_usual_order() {
        let app = page("advanced", "stages");
        click_on(&app, "Move Vision earlier");
        assert_eq!(stage_ids(&app), ["ocr", "vision", "decision"]);
        assert!(app.global::<SettingsState>().get_dirty());
        assert!(!app.global::<AdvancedState>().get_usual_order());
        click_on(&app, "Usual order");
        assert_eq!(stage_ids(&app), ["ocr", "decision", "vision"]);
        assert!(
            !app.global::<SettingsState>().get_dirty(),
            "back where it was"
        );
    }

    #[test]
    fn accessible_switch_follows_the_setting_after_a_press() {
        use i_slint_backend_testing::{AccessibleRole, ElementHandle};
        let app = page("advanced", "accessible-switch");
        let state = app.global::<AdvancedState>();
        let switch =
            ElementHandle::find_by_accessible_label(&app, "Run the steps at the same time")
                .find(|element| element.accessible_role() == Some(AccessibleRole::Switch))
                .expect("the parallel switch");
        assert_eq!(switch.accessible_checked(), Some(false));
        switch.invoke_accessible_default_action();
        assert!(state.get_parallel());
        assert_eq!(switch.accessible_checked(), Some(true));
        state.set_parallel(false);
        assert_eq!(switch.accessible_checked(), Some(false));
    }

    #[test]
    fn at_the_same_time_there_is_no_order_to_choose() {
        let app = page("advanced", "same-time");
        assert!(at_control(&app, "Move Vision earlier").is_some());
        click_on(&app, "Run the steps at the same time");
        assert!(app.global::<AdvancedState>().get_parallel());
        for label in ["Move Vision earlier", "Usual order"] {
            assert!(
                at_control(&app, label).is_none(),
                "{label} means nothing now"
            );
        }
        assert!(
            at_control(&app, "Vision").is_some(),
            "a step can still be left out"
        );
    }

    #[test]
    fn a_step_ticked_off_writes_its_setting_and_keeps_its_place() {
        let app = page("advanced", "stage-off");
        click_on(&app, "OCR");
        let advanced = app.global::<AdvancedState>();
        assert!(!advanced.get_stages().row_data(0).unwrap().enabled);
        assert!(
            app.global::<SettingsState>().get_dirty(),
            "the tick is an unsaved draft change"
        );
        assert_eq!(advanced.get_nothing_note(), "", "two of them still run");
        // Its arrows do nothing: the place is kept for when it comes back.
        click_on(&app, "Move OCR later");
        assert_eq!(stage_ids(&app), ["ocr", "decision", "vision"]);
        click_on(&app, "OCR");
        assert!(
            app.global::<AdvancedState>()
                .get_stages()
                .row_data(0)
                .unwrap()
                .enabled
        );
        assert!(!app.global::<SettingsState>().get_dirty());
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
        assert!(
            !stage_runs(&no_readers, "ocr"),
            "no reader: the stage does nothing"
        );
        assert!(
            stage_runs(&no_readers, "vision"),
            "other stages are untouched"
        );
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
        assert!(
            advanced.get_stages().row_data(0).unwrap().enabled,
            "ticking OCR makes it run"
        );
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
        assert!(
            !helper(&app, "plates").on,
            "the plate helper follows the OCR row"
        );
        assert!(!helper(&app, "race-numbers").on);
        assert!(
            !helper(&app, "moments").on,
            "the moments helper follows the Decider row"
        );
        // And back: the helper's own switch and the row are one setting.
        advanced.invoke_stage_toggled("ocr".into(), true);
        advanced.invoke_stage_toggled("decision".into(), true);
        settle(&app);
        assert!(helper(&app, "plates").on);
        assert!(helper(&app, "moments").on);
    }

    #[test]
    fn with_every_step_off_the_card_says_what_an_album_still_gets() {
        testing::backend();
        let app = testing::window();
        let draft = map(json!({
            "identify_order": ["ocr", "decision", "vision"],
            "identify_ocr": false,
            "identify_decision": false,
            "use_vlm": false,
        }));
        sync(&app, &draft, &map(json!({})));
        assert!(app
            .global::<AdvancedState>()
            .get_nothing_note()
            .contains("nothing is read"));
    }

    #[test]
    fn the_bootstrap_fills_the_about_counts_the_flatpak_view_and_the_reading_order() {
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
        assert_eq!(
            overrides.row_count(),
            1,
            "only what some album has its own value for"
        );
        assert_eq!(overrides.row_data(0).unwrap().label, "Blur strictness");
        assert_eq!(overrides.row_data(0).unwrap().value, "1 album");
        // On a card that holds one model the two still take turns with the
        // switch on, so their order stays in reach.
        let advanced = app.global::<AdvancedState>();
        assert!(advanced.get_parallel());
        assert!(advanced.get_ordered());
        assert!(advanced.get_parallel_hint().contains("one model at a time"));
        assert!(!advanced.get_usual_order());
    }
}
