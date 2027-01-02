//! Conrod's native window.
//!
//! Start-up order, copied from `crates/conrod-app/src/main.rs` where it still
//! matters: one instance per data folder, the command line, a window with the
//! canvas colour before anything can flash, then the engine on a thread feeding
//! the splash, the 250 ms pump, and the event loop.
//!
//! Around that, this file is the shell's host: which page is open
//! (`navigation::Page`), what the title bar's crumbs say, which panes show and
//! how wide they are (`conrod_view::layout`, remembered in `prefs`), which
//! sheet is up, the toasts, start-up's hand-over to the first page, and the
//! `review_after_scan` promise the Import screen makes.

#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

slint::include_modules!();

#[path = "shell/activity.rs"]
mod activity;
mod bridge;
mod capture;
#[path = "shell/chrome.rs"]
mod chrome;
mod color;
#[path = "shell/dialogs.rs"]
mod dialogs;
#[path = "shell/drop.rs"]
mod drop;
mod hotkeys;
mod idle;
mod images;
mod job_board;
mod local_clock;
mod logfile;
mod models;
mod navigation;
#[path = "shell/open.rs"]
mod open;
mod poll;
mod prefs;
#[path = "shell/resources.rs"]
mod resources;
#[path = "shell/rings.rs"]
mod rings;
mod scan_live;
mod screens;
#[path = "shell/single_instance.rs"]
mod single_instance;
#[path = "shell/taskbar.rs"]
mod taskbar;
#[cfg(test)]
mod testing;
#[path = "shell/tips.rs"]
mod tips;
#[path = "shell/tray.rs"]
mod tray;
mod ui_trace;
mod update;
mod window_events;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use conrod_engine::commands::Command;
use conrod_engine::desktop::Desktop;
use conrod_view::layout::{
    clamp_insp, clamp_side, clamp_strip, layout_mode, panels_of, resolve_layout, toggle_all,
    toggle_panel, LayoutMode, Panel, Stored,
};
use serde::Deserialize;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use bridge::pump::{apply_startup, Pump};
use bridge::real::Real;
use bridge::EngineApi;
use navigation::{AfterScan, Landing, Page};
use prefs::Prefs;

/// The pref the version whose release notes were last opened lives in.
const WHATS_NEW_SEEN: &str = conrod_view::whats_new::SEEN_KEY;

/// Set by the Unix `SIGTERM`/`SIGINT` handler so the event loop exits
/// cleanly through `slint::quit_event_loop()` instead of dying mid-present.
#[cfg(unix)]
static SHUTDOWN_REQUESTED: AtomicBool = AtomicBool::new(false);

/// Marks shutdown as requested and reports whether a shutdown signal had
/// already been recorded (meaning a second signal arrived).
#[cfg(any(unix, test))]
fn record_shutdown_signal(flag: &AtomicBool) -> bool {
    flag.swap(true, Ordering::SeqCst)
}

#[cfg(all(unix, not(test)))]
mod unix_shutdown {
    use super::{record_shutdown_signal, SHUTDOWN_REQUESTED};

    const SIGINT: i32 = 2;
    const SIGTERM: i32 = 15;
    const SIG_DFL: usize = 0;

    extern "C" {
        fn signal(sig: i32, handler: usize) -> usize;
        fn raise(sig: i32) -> i32;
    }

    extern "C" fn handle_shutdown_signal(sig: i32) {
        if record_shutdown_signal(&SHUTDOWN_REQUESTED) {
            // Second signal: restore the default handler and re-raise so a
            // genuinely stuck process still terminates.
            // SAFETY: `signal` and `raise` are async-signal-safe POSIX functions
            // and `SIG_DFL` (0) is the standard default disposition.
            unsafe {
                signal(sig, SIG_DFL);
                raise(sig);
            }
        }
    }

    /// Install async-signal-safe handlers for `SIGINT` and `SIGTERM`.
    pub(super) fn install() {
        let handler: extern "C" fn(i32) = handle_shutdown_signal;
        let handler = handler as *const () as usize;
        // SAFETY: `handle_shutdown_signal` only performs an atomic swap and,
        // on repeat signal, async-signal-safe `signal`/`raise`.
        unsafe {
            signal(SIGINT, handler);
            signal(SIGTERM, handler);
        }
    }
}

/// The window was shown: an error from here on is told to the person (a
/// box on Windows, where the release app has no console), not only logged.
static WINDOW_SHOWN: AtomicBool = AtomicBool::new(false);

/// Little commit was left when the event loop failed, before teardown
/// freed any: the notice may then name memory.
static LOW_MEMORY: AtomicBool = AtomicBool::new(false);

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("Conrod: {message}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let result = run_inner();
    match &result {
        Ok(()) => logfile::finish(),
        Err(message) => {
            logfile::ensure_installed();
            logfile::error(message);
            logfile::finish();
            if WINDOW_SHOWN.load(Ordering::Relaxed) {
                logfile::show_notice(message, LOW_MEMORY.load(Ordering::Relaxed));
            }
        }
    }
    result
}

/// Run the event loop, trying again after a failure: the winit backend
/// keeps its loop for the next `run_event_loop()` and hands it fresh
/// state, so a renderer that failed once (out of memory, say) may run
/// again. At most twice, and only within a minute of the first failure.
fn run_event_loop_with_retries() -> Option<String> {
    let mut failures = 0u32;
    let mut first: Option<Instant> = None;
    loop {
        match slint::run_event_loop() {
            Ok(()) => return None,
            Err(error) => {
                let message = format!("the event loop: {error}");
                if logfile::low_commit_left() {
                    LOW_MEMORY.store(true, Ordering::Relaxed);
                }
                let now = Instant::now();
                let first = *first.get_or_insert(now);
                if !should_retry(failures, first, now) {
                    return Some(message);
                }
                failures += 1;
                logfile::retry(failures, &message);
            }
        }
    }
}

fn should_retry(failures: u32, first: Instant, now: Instant) -> bool {
    failures < 2 && now.duration_since(first) < Duration::from_secs(60)
}

fn run_inner() -> Result<(), String> {
    let cli = Cli::parse()?;

    // The isolated development instance, exactly as `conrod-app` resolved it:
    // `--dev` / `CONROD_DEV=1` moves every data path under `~/.conrod-dev`.
    let dev = conrod_core::settings::dev_mode();
    // `--mock` runs on a scratch library.
    if cli.mock && std::env::var_os("CONROD_HOME").is_none() {
        let root = std::env::temp_dir().join("conrod-mock");
        // SAFETY: no other thread is running yet to read the environment.
        unsafe { std::env::set_var("CONROD_HOME", &root) };
    }
    let root = conrod_core::settings::data_root();
    logfile::install(&root);
    local_clock::install();
    // One window per data folder: a second launch asks the first to focus and
    // leaves (Tauri's single-instance plugin, kept by hand). A snapshot run
    // says so instead of exiting with no PNG.
    let instance = match single_instance::claim(&root)? {
        single_instance::Claim::First(instance) => instance,
        single_instance::Claim::Second => {
            if cli.snapshot.is_some() {
                return Err(format!(
                    "another Conrod is already using {}: the snapshot was not taken",
                    root.display()
                ));
            }
            return Ok(());
        }
    };

    // The shell's own choices, and the page the command line asked for. A
    // named `--page` is obeyed and stays put; with none, start-up lands the
    // window on Library (or the wizard) by itself.
    let route =
        navigation::route(&cli.page).ok_or_else(|| format!("--page {}: no such page", cli.page))?;
    // `--page ai-settings` is the Settings page's AI models tab (React has
    // no page of its own for the card): the shell, the settings nav and the
    // save bar come with it, and the tab preset below opens Photo reading.
    let ai_settings_page = route.page == Page::AiSettings;
    let shell_page = if ai_settings_page {
        Page::Settings
    } else {
        route.page
    };
    let shell = Rc::new(RefCell::new(ShellState::new(
        shell_page,
        route.view,
        !cli.page_given,
        cli.page.eq_ignore_ascii_case("splash"),
        Prefs::in_root(&root),
    )));

    let app = App::new().map_err(|error| format!("building the window: {error}"))?;
    // The window exists: a second launch's focus request can now be answered,
    // and the OS pieces below can reach their Slint properties.
    instance.listen(&app);
    dialogs::install(&app);
    drop::install(&app);
    tips::install(&app);
    rings::install(&app);
    // A sheet is a page here, so `--sheet import` and `--page import` both open
    // the Import sheet over the window; the shell will raise it over any page.
    let page = if cli.sheet.as_deref() == Some("import") {
        "import".to_string()
    } else {
        cli.page.clone()
    };
    // The Review body (L41) is installed at engine adoption on every run,
    // like the bar and inspector: a Library card, a crumb or the sidebar
    // can land on Review without the window having started there.
    {
        let state = app.global::<AppState>();
        // `--sheet import` / `--page import` show the Import sheet's demo page;
        // every other page id comes from the shell's routing.
        if page == "import" {
            state.set_page(page.clone().into());
        } else {
            state.set_page(shell.borrow().page.id().into());
        }
        state.set_dev(dev);
        state.set_title(if dev { "Conrod [DEV]" } else { "Conrod" }.into());
    }
    if let Some((width, height)) = cli.window_size {
        app.window()
            .set_size(slint::LogicalSize::new(width, height));
    }
    // The engine's command pool is shared with the screens: Settings sends its
    // saves through it once the engine is open.
    let exec: std::rc::Rc<std::cell::RefCell<Option<bridge::exec::Exec>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));

    // The palette. `--theme` names one for a snapshot and wins; with none the
    // stored pref is read, and Charcoal is the default.
    let theme = match cli.theme.as_deref() {
        Some(name) => prefs::theme_name(Some(name)),
        None => shell.borrow().prefs.theme(),
    };
    app.global::<Theme>().set_name(theme.into());
    chrome::set_controls(&app, shell.borrow().prefs.get(chrome::CONTROLS_KEY));
    shell.borrow_mut().theme = theme.to_string();
    {
        let globals = app.global::<Shell>();
        globals.set_version(env!("CARGO_PKG_VERSION").into());
        let state = shell.borrow();
        globals.set_review_view(state.view.into());
        globals.set_splash(state.splash);
        globals.set_job(-1);
    }

    install_dev_status(&app, &root, dev);
    install_whats_new(&app, &shell, cli.snapshot.is_some());
    install_shell(&app, shell.clone());
    screens::kit::install(&app, cli.state.as_deref());
    // Settings starts from the mock engine's own map on a `--mock` run, so a
    // snapshot is whole before the engine thread answers; a real run adopts
    // the engine's settings once it is open.
    if cli.mock {
        bridge::mock::set_settings_override(cli.set.clone());
    }
    let seed = if cli.mock {
        Some(bridge::mock::mock_settings())
    } else {
        None
    };
    let settings_tab = cli.tab.as_deref().or(if ai_settings_page {
        Some("photo-reading")
    } else {
        None
    });
    let settings = screens::settings::install(
        &app,
        settings_tab,
        seed,
        exec.clone(),
        // The page's own handle on the prefs file, for the Display rows; the
        // shell has one too and both merge on write.
        std::rc::Rc::new(std::cell::RefCell::new(prefs::Prefs::in_root(&root))),
    );
    screens::programs::install(&app, exec.clone());
    // Lightroom's requests: fetched at start, on a second launch's focus,
    // and every 2 s while the Lightroom setting is on.
    screens::lightroom_requests::install(&app, exec.clone());
    // The wizard is a sheet: `--sheet wizard` (or `--page wizard`) opens it over
    // the page the shell routes to, on the mock's settings and card. Install
    // it now, before the window shows, so the sheet is whole on the first
    // frame (the engine-adopt timer below refreshes its pool then, without
    // a second install); the pool cell it holds fills in
    // when the engine opens, so its save finds it.
    let wizard_demo =
        cli.sheet.as_deref() == Some("wizard") || cli.page.eq_ignore_ascii_case("wizard");
    if wizard_demo {
        screens::wizard::install(&app, Some(exec.clone()), cli.step.unwrap_or(0));
        open_sheet(&app, "wizard");
    }
    // The filmstrip and the loupe demo (L33): its own mock frames and image
    // services. The services live until the window closes.
    let mut loupe: Option<screens::loupe_ctl::Services> = None;
    if cli.page == "loupe-demo" || cli.page == "loupe" {
        loupe = Some(screens::loupe_ctl::install(
            &app,
            cli.frames,
            cli.zoom.as_deref(),
            true,
        ));
    }
    // The Scan page follows the engine, the mock one too; `--state` holds it at
    // one of its notices.
    screens::scan::install(&app, cli.state.as_deref(), exec.clone());
    // The Library page (L49a) is installed on every run (L36a): start-up
    // lands there without `--page`, and its cards navigate from there.
    // Only a demo run (`--mock`, or an explicit library demo state) seeds
    // the mock albums; a live page starts with the real empty library and
    // the engine thread's attach fills it a few ticks below, so no fake
    // album is ever actionable on a live page.
    let library_demo = cli.mock
        || matches!(
            cli.state.as_deref(),
            Some("confirm" | "forget" | "rename" | "prompt" | "menu")
        );
    let library = Some(screens::library::install(
        &app,
        cli.state.as_deref(),
        cli.sheet.as_deref(),
        library_demo,
    ));
    if let Some(library) = &library {
        screens::library::attach_prefs(
            library,
            std::rc::Rc::new(std::cell::RefCell::new(prefs::Prefs::in_root(&root))),
        );
    }
    // The Library statistics sheet (L49b) is part of the window from the start;
    // its engine arrives below.
    let global_stats = screens::global_stats::install(&app);
    // The Review sheets (L44b) are part of the window from the start too; their
    // engines and the album they speak of arrive below.
    let lightroom_import = screens::lightroom_import::install(&app);
    let presets = screens::presets::install(&app, cli.state.as_deref());
    let shoot_stats = screens::shoot_stats::install(&app);
    let export = screens::export::install(&app);
    let identifications = screens::identifications::install(&app);
    // The sidebar activity block: fed from Status every tick by the shell
    // heartbeat below.
    let activity_ctl = activity::install(&app, exec.clone());
    activity::register(&activity_ctl);

    // Frames drawn, for the snapshot's idle test.
    capture::install(&app);

    app.show()
        .map_err(|error| format!("showing the window: {error}"))?;
    WINDOW_SHOWN.store(true, Ordering::Relaxed);
    // The title strip's drag, the resize border, the window buttons, the
    // breadcrumbs and the theme toggle. After `show` so the winit window exists
    // and the first maximize state is the real one.
    chrome::install(&app);
    // The OS pieces that need the window: the notification-area icon and the
    // taskbar button, and the drop overlay's demo state. Kept for the run. A
    // snapshot writes one PNG and leaves, so it takes no tray icon in the
    // photographer's panel and no taskbar button. The tray and taskbar are
    // installed once the winit window exists, not here: creating the tray
    // before that wedges the winit backend's appearance query on Linux and
    // the window above is then never created at all (L81; see
    // `tray::install_deferred`).
    let _os_pieces = if cli.snapshot.is_none() {
        tray::install_deferred(&app)
    } else {
        tray::DeferredInstall::empty()
    };
    if cli.drop_overlay {
        app.set_drop_over(true);
    }

    // The root key scope takes the window's keys now that the window is up;
    // a page that owns keys focuses its own scope over it (the demos do).
    install_hotkeys(&app, shell.clone());
    // `--sheet ID` puts a sheet up before the first frame: a snapshot of a
    // sheet needs it up without a click. `--page ID` names a sheet the same
    // way, so both the sheet and its page route to the same place.
    let demo_sheet = cli
        .sheet
        .clone()
        .or_else(|| navigation::sheet_exists(&cli.page).then(|| cli.page.clone()));
    if let Some(sheet) = demo_sheet.as_deref() {
        open_sheet(&app, sheet);
    }

    // What the engine thread leaves for the window: the latest start-up step,
    // a failure, and the engine itself once it is open.
    let startup_slot: Arc<Mutex<Option<serde_json::Value>>> = Arc::new(Mutex::new(None));
    let error_slot: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let engine_slot: Arc<Mutex<Option<Arc<dyn EngineApi>>>> = Arc::new(Mutex::new(None));
    // Adoption's shared reads, taken on the engine-opening worker before the
    // engine is published: one `bootstrap` and the first album's review. The
    // window's thread never runs that query and adoption cannot race the
    // worker, because nothing can read this until `engine_slot` is set too.
    // `None` (a refused bootstrap) makes adoption take its old synchronous
    // path.
    let adopt_slot: Arc<Mutex<Option<bridge::adoption::Adoption>>> = Arc::new(Mutex::new(None));
    // Only a real run has a `Desktop` to stop at exit; `--mock` has none.
    let desktop_slot: Arc<Mutex<Option<Arc<Desktop>>>> = Arc::new(Mutex::new(None));
    let closing = Arc::new(AtomicBool::new(false));
    let open_handle_result = {
        let startup_slot = startup_slot.clone();
        let error_slot = error_slot.clone();
        let engine_slot = engine_slot.clone();
        let adopt_slot = adopt_slot.clone();
        let desktop_slot = desktop_slot.clone();
        let closing = closing.clone();
        let root = root.clone();
        // `--mock` opens the invented album instead of the database (L26).
        let mock = cli.mock;
        // A `--dev` run announces itself to its own bridge root only, never
        // the real home's (both share the value below; the root differs).
        let announce = !dev;
        let mock_frames = cli.frames;
        let mock_page = cli.page.clone();
        std::thread::Builder::new()
            .name("conrod-engine-open".into())
            .spawn(move || {
                if mock {
                    if closing.load(Ordering::Acquire) {
                        return;
                    }
                    let engine: Arc<dyn EngineApi> =
                        bridge::mock::Mock::new(mock_frames, &mock_page);
                    *adopt_slot.lock().unwrap_or_else(|e| e.into_inner()) =
                        bridge::adoption::Adoption::prefetch(&engine, None);
                    if closing.load(Ordering::Acquire) {
                        return;
                    }
                    *engine_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(engine);
                    return;
                }
                match Desktop::open(root) {
                    Ok(desktop) => {
                        if closing.load(Ordering::Acquire) {
                            conrod_engine::builtin_vlm::service().shutdown();
                            let _ = desktop.run(Command::Stop {});
                            return;
                        }
                        // The bundled bridge plug-in: `resources/` beside the
                        // executable (the Tauri resource dir is gone).
                        conrod_engine::lightroom::set_plugin_source(
                            resources::lightroom_plugin_dir(),
                        );
                        conrod_engine::lightroom::sync_on_start(&desktop);
                        // Where this build is, for the plug-in in Lightroom,
                        // and the albums as they stand. A real start only:
                        // the mock returned above, and `--dev` runs under
                        // its own home, so neither touches the real bridge.
                        if announce {
                            if let Ok(exe) = std::env::current_exe() {
                                let _ = conrod_engine::lightroom_requests::write_app_json(
                                    &desktop,
                                    &exe.to_string_lossy(),
                                    env!("CARGO_PKG_VERSION"),
                                );
                            }
                            conrod_engine::lightroom_requests::maybe_write(&desktop, true);
                        }
                        conrod_engine::metadata::enable_auto_apply();
                        // Once a day, off the start-up path: newer builds of
                        // Conrod's own models.
                        conrod_engine::updates::start_background(&desktop);
                        // The splash listens from here on; the first two steps ran
                        // inside `Desktop::open`, and the tracker sends its current
                        // state as soon as the sink is set.
                        let slot = startup_slot.clone();
                        desktop.startup.set_sink(move |status| {
                            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(status);
                        });
                        let steps = desktop.clone();
                        std::thread::Builder::new()
                            .name("conrod-startup".into())
                            .spawn(move || conrod_engine::startup::run(&steps, true))
                            .expect("a thread for the start-up steps");
                        let engine: Arc<dyn EngineApi> = Real::new(desktop.clone());
                        // Start-up reads before the engine is handed over:
                        // the boot thread only checks models and never writes
                        // the album rows this reads, so this does not race it.
                        *adopt_slot.lock().unwrap_or_else(|e| e.into_inner()) =
                            bridge::adoption::Adoption::prefetch(&engine, None);
                        if closing.load(Ordering::Acquire) {
                            drop(engine);
                            conrod_engine::builtin_vlm::service().shutdown();
                            let _ = desktop.run(Command::Stop {});
                            return;
                        }
                        *engine_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(engine);
                        *desktop_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(desktop);
                    }
                    Err(error) => {
                        *error_slot.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some(format!("Could not open your library: {error}"));
                    }
                }
            })
            .map_err(|error| format!("starting the engine thread: {error}"))
    };
    let open_handle = match open_handle_result {
        Ok(handle) => handle,
        Err(error) => {
            // The pump, timers and engine slots have not started: stop what
            // has (the loupe's services, the warmer) and save the prefs
            // before the error goes back, as the teardown below does.
            closing.store(true, Ordering::Release);
            images::warm::shutdown();
            if let Some(services) = loupe.take() {
                services.shutdown();
            }
            if let Err(flush) = shell.borrow_mut().prefs.flush() {
                eprintln!("Conrod: {flush}");
            }
            return Err(error);
        }
    };

    // The engine is open: start the pump once and keep it for the run's life.
    let pump: std::rc::Rc<std::cell::RefCell<Option<Pump>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));

    // The updater's entry points. The settings sheet that draws `UpdateState`
    // is L51's; this lane wires the launch check and the three calls it makes:
    // "Check now", "Install and restart", and the confirm sheet's yes.
    {
        let state = app.global::<UpdateState>();

        let weak = app.as_weak();
        state.on_check_now(move || {
            if let Some(app) = weak.upgrade() {
                update::check_now(&app);
            }
        });

        let stop = {
            let weak = app.as_weak();
            let exec = exec.clone();
            move || {
                let Some(app) = weak.upgrade() else {
                    return;
                };
                if let Some(exec) = exec.borrow().as_ref() {
                    exec.call(&app, "stop", serde_json::json!({}), |_, result| {
                        if let Err(error) = result {
                            eprintln!("Conrod: stopping before update: {error}");
                        }
                    });
                }
            }
        };
        let weak = app.as_weak();
        let stop_install = stop.clone();
        state.on_install(move || {
            if let Some(app) = weak.upgrade() {
                update::install::request(&app, &stop_install);
            }
        });
        let weak = app.as_weak();
        state.on_confirm_install(move || {
            if let Some(app) = weak.upgrade() {
                update::install::confirmed(&app, &stop);
            }
        });

        // The settings sheet's two preferences. Both are stored for the next
        // launch's check and mirrored into the global it draws.
        let weak = app.as_weak();
        state.on_set_channel(move |word| {
            let channel = update::Channel::parse(&word);
            if let Some(app) = weak.upgrade() {
                update::change_channel(&app, channel);
            }
        });
        let weak = app.as_weak();
        state.on_set_check_enabled(move |enabled| {
            let saved = update::install::set_enabled(enabled);
            if let Some(app) = weak.upgrade() {
                let state = app.global::<UpdateState>();
                match saved {
                    Ok(()) => {
                        state.set_enabled(enabled);
                        state.set_save_error("".into());
                    }
                    Err(error) => {
                        state.set_enabled(!enabled);
                        state.set_save_error(format!("{error}").into());
                    }
                }
            }
        });
    }

    // Once a day, off the start-up path: a signed update from the release's
    // manifest (Phase 8.4). A `--mock` run makes no network call: its
    // snapshots stay deterministic and offline, but still show the stored
    // update choices.
    if !cli.mock {
        update::launch_check(&app);
    } else {
        update::prime(&app);
    }

    let wizard_step = cli.step.unwrap_or(0);
    let adopt = std::rc::Rc::new(slint::Timer::default());
    let adopted = std::rc::Rc::new(std::cell::Cell::new(false));
    // The snapshot gate's other half: `adopted` is also set on the
    // start-up error path below, so a failed engine open needs its own
    // signal for scripted steps to fail on instead of being sent.
    let startup_failed = std::rc::Rc::new(std::cell::Cell::new(false));
    let grid_demo = cli.page == "grid-demo";
    let ai_state = cli.state.clone();
    let import_demo = page == "import";
    let import_state = cli.state.clone();
    let stacks_demo = cli.page == "stacks-demo";
    let stacks_state = cli.state.clone();
    let detections_demo = cli.page == "detections";
    let detections_state = cli.state.clone();
    // The Review inspector (L42) rides in the shell's right pane on the same
    // page; `--state subjects|burst` opens its tab, and a demo or snapshot
    // run (`--mock`, or any `--state`) shows the pane the compact default
    // would hide.
    let inspector_state = cli.state.clone();
    // The forced pane is a Review snapshot aid only (L36a): forcing it on a
    // Library or Settings start would leave the inspector up on pages that
    // have none in React.
    let inspector_force =
        (cli.mock || cli.state.is_some()) && (cli.page == "review" || cli.page == "loupe");
    let review_state = cli.state.clone();
    let shoot_settings_demo = cli.sheet.as_deref() == Some("shoot-settings")
        || cli.page.eq_ignore_ascii_case("shoot-settings");
    let known_sample = cli.mock;
    // The Benchmark page's own demo and truth record: `--mock` seeds a whole
    // page, and the record React kept in localStorage is read from the prefs.
    let benchmark_sample = cli.mock;
    let benchmark_truth = shell
        .borrow()
        .prefs
        .get(conrod_view::benchmark::TRUTH_KEY)
        .map(str::to_string);
    // The loupe subview inside Review (E): its controller is installed at
    // adoption on every run, so reaching it from the Review grid finds its
    // data and callbacks wired, not only a `--page loupe` start. The demo
    // page keeps its own install above (whole on the first frame); this slot
    // lives for the run.
    let loupe_live: std::rc::Rc<std::cell::RefCell<Option<screens::loupe_ctl::Services>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));
    let loupe_demo_page = cli.page == "loupe-demo" || cli.page == "loupe";
    let loupe_frames = cli.frames;
    let loupe_zoom = cli.zoom.clone();
    let review_root = root.clone();
    // Embedded loupe never seeds demo frames (finding D): the Review feed
    // below supplies the album's frames, on a mock run too. Only the
    // explicit `--page loupe` demo branch above passes `true`.
    let embedded_demo = false;
    {
        let adopted = adopted.clone();
        let adopt_stop = adopt.clone();
        let startup_failed = startup_failed.clone();
        let weak = app.as_weak();
        let startup_slot = startup_slot.clone();
        let error_slot = error_slot.clone();
        let engine_slot = engine_slot.clone();
        let adopt_slot = adopt_slot.clone();
        let pump = pump.clone();
        let exec = exec.clone();
        let settings = settings.clone();
        let ai_state = ai_state.clone();
        let library = library.clone();
        let benchmark_truth = benchmark_truth.clone();
        let global_stats = global_stats.clone();
        let lightroom_import = lightroom_import.clone();
        let presets = presets.clone();
        let shoot_stats = shoot_stats.clone();
        let export = export.clone();
        let identifications = identifications.clone();
        let inspector_state = inspector_state.clone();
        let loupe_live = loupe_live.clone();
        let loupe_zoom = loupe_zoom.clone();
        let review_root = review_root.clone();
        let shell_state = shell.clone();
        adopt.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(50),
            move || {
                if adopted.get() {
                    adopt_stop.stop();
                    return;
                }
                let Some(app) = weak.upgrade() else {
                    adopted.set(true);
                    adopt_stop.stop();
                    return;
                };
                if let Some(status) = startup_slot
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take()
                {
                    apply_startup(&app, &status);
                }
                if let Some(error) = error_slot.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    eprintln!("Conrod: {error}");
                    let startup = app.global::<Startup>();
                    startup.set_label("Could not start".into());
                    startup.set_error(error.into());
                    // Adoption on this path is a failure, not a hand-over:
                    // the snapshot gate fails bounded on this signal
                    // instead of sending scripted steps at a splash
                    // that never lands.
                    startup_failed.set(true);
                    adopted.set(true);
                    adopt_stop.stop();
                }
                if pump.borrow().is_none() {
                    if let Some(engine) = engine_slot
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone()
                    {
                        // The attaches below run synchronously on this
                        // thread and can take seconds on a real library;
                        // running them before the winit window exists
                        // starves the backend's first-window creation (its
                        // 500 ms appearance timer only fires between loop
                        // turns), so the window would not map until they
                        // finish — minutes on the photographer's library,
                        // and not at all if one ever blocks (L81). Wait
                        // for the window first: this timer retries in
                        // 50 ms, and window creation needs nothing from
                        // the engine.
                        {
                            use slint::winit_030::WinitWindowAccessor;
                            if app.window().with_winit_window(|_| ()).is_none() {
                                return;
                            }
                        }
                        *exec.borrow_mut() = Some(bridge::exec::Exec::new(engine.clone()));
                        // The sidebar's album list re-reads from this engine
                        // on the tick and before an album opens.
                        shell_state.borrow_mut().engine = Some(engine.clone());
                        *pump.borrow_mut() = Some(Pump::start(engine.clone(), &app));
                        {
                            // The one background warmer for the frames the
                            // viewers actually show. It holds its own engine
                            // clone until `shutdown` after the event loop.
                            let cached = engine.clone();
                            let make = engine.clone();
                            let weak = app.as_weak();
                            images::warm::install(
                                move |id| cached.preview_path_cached(id).is_some(),
                                move |id| make.preview_path(id).is_some_and(|path| path.is_file()),
                                move |id, made| {
                                    let weak = weak.clone();
                                    let _ = slint::invoke_from_event_loop(move || {
                                        if let Some(app) = weak.upgrade() {
                                            frame_warmed(&app, id, made);
                                        }
                                    });
                                },
                            );
                        }
                        if let Some(exec) = exec.borrow().as_ref() {
                            settings.load(&app, exec);
                        }
                        screens::programs::look(&app);
                        // The same bootstrap `settings.load` asks for
                        // asynchronously: take the engine-opening worker's
                        // shared read (one `bootstrap` and the first album's
                        // whole review) when it landed, or read bootstrap here
                        // as the attaches below do, so the stored profile is
                        // in hand before the tick may decide on the wizard
                        // (finding 1: deciding with an unloaded `None`
                        // reopened it for anyone who had finished it but had
                        // no albums yet). A refused bootstrap leaves no
                        // snapshot, and the sync read below then behaves
                        // exactly as it always did.
                        let prefetched =
                            adopt_slot.lock().unwrap_or_else(|e| e.into_inner()).take();
                        let boot = prefetched
                            .as_ref()
                            .map(|adopt| adopt.bootstrap.clone())
                            .or_else(|| engine.call("bootstrap", serde_json::json!({})).ok());
                        if let Some(boot) = &boot {
                            let profile = boot
                                .get("settings")
                                .and_then(|settings| settings.get("user_profile"))
                                .cloned();
                            let mut state = shell_state.borrow_mut();
                            state.user_profile = profile;
                            state.settings_loaded = true;
                        }
                        // One snapshot of that bootstrap and the first album's
                        // review, shared below by the Library page, the Review
                        // body and the inspector. Each used to ask again for
                        // `jobs`, `status` and `bootstrap` (which itself reads
                        // `jobs`), and the body and inspector each read the
                        // album's whole `review` payload; on a real library
                        // that repeated the same seconds-long queries on this
                        // thread. The worker's read is used when it landed; a
                        // failed bootstrap falls back to one sync read, and a
                        // failure there leaves the screens their own reads.
                        let adopt_reads = match prefetched {
                            Some(adopt) => Some(adopt),
                            None => boot
                                .filter(|boot| {
                                    boot.get("jobs").is_some_and(serde_json::Value::is_array)
                                })
                                .map(|boot| {
                                    bridge::adoption::Adoption::from_bootstrap(boot, &engine, None)
                                }),
                        };
                        // The wizard's controller: its answers, the card it
                        // asks about, and the one save. Installed exactly
                        // once per window (finding 4): a demo install above
                        // already wired it (with this same pool cell, still
                        // empty then), so adoption only refreshes the pool
                        // and re-asks for the settings.
                        if wizard_demo {
                            screens::wizard::refresh(&app, Some(exec.clone()));
                        } else {
                            screens::wizard::install(&app, Some(exec.clone()), wizard_step);
                        }
                        // The Library page's real album list and covers
                        // (L49a); `--state empty` keeps it empty.
                        if let Some(ctl) = &library {
                            screens::library::attach(ctl, engine.clone(), adopt_reads.as_ref());
                        }
                        // The Library statistics sheet reads once its engine is here.
                        screens::global_stats::attach(&global_stats, engine.clone());
                        // The Review sheets read once their engine is here too.
                        let adopt = adopt_reads.as_ref();
                        screens::lightroom_import::attach(&lightroom_import, engine.clone(), adopt);
                        screens::presets::attach(&presets, engine.clone());
                        screens::shoot_stats::attach(&shoot_stats, engine.clone(), adopt);
                        screens::export::attach(&export, engine.clone(), adopt);
                        screens::identifications::attach(&identifications, engine.clone(), adopt);
                        // The review grid's demo page: the mock album's
                        // frames over the sheet (`--page grid-demo`).
                        if grid_demo {
                            screens::grid_ctl::install(&app, Some(engine.clone()));
                        }
                        // The Review bar and stepper (L40a) and inspector
                        // (L42) are installed on every run (L36a): a Library
                        // card, a crumb or the sidebar can land on Review
                        // without the window having started there.
                        screens::review_top::install_adopting(
                            &app,
                            Some(engine.clone()),
                            Some(std::rc::Rc::new(std::cell::RefCell::new(
                                prefs::Prefs::in_root(&review_root),
                            ))),
                            adopt_reads.as_ref(),
                        );
                        let inspector_span = ui_trace::TraceSpan::new("inspector-install", &app);
                        screens::inspector::install(
                            &app,
                            Some(engine.clone()),
                            inspector_state.as_deref(),
                            inspector_force,
                            adopt_reads.as_ref(),
                        );
                        drop(inspector_span);
                        // The loupe subview of Review BEFORE the Review body
                        // (finding E): `review::install` publishes the viewer
                        // feed at once, and its `feed` early-returns while
                        // its live slot is `None` — after which the
                        // publisher's signature is already marked seen and
                        // the first real feed is dropped for good. Installed
                        // here on every run (the demo page already has its
                        // own above), unseeded (finding D): the feed from
                        // `review::install` below fills it, so E from the
                        // grid reaches a wired viewer showing the album, not
                        // the demo burst.
                        if !loupe_demo_page {
                            *loupe_live.borrow_mut() = Some(screens::loupe_ctl::install(
                                &app,
                                loupe_frames,
                                loupe_zoom.as_deref(),
                                embedded_demo,
                            ));
                        }
                        // The Review body (L41): the useReview loop, the decide
                        // strip and the filtered grid, on every run (L36a).
                        // Landing on Review from a Library card, a crumb or
                        // the sidebar (`set_page`'s review-entered) then
                        // re-reads and republishes over this model.
                        let review_span = ui_trace::TraceSpan::new("review-install", &app);
                        screens::review::install(
                            &app,
                            Some(engine.clone()),
                            review_state.as_deref(),
                            adopt_reads.as_ref(),
                        );
                        drop(review_span);
                        // The stack grid's demo page: the mock album as
                        // bursts, with the drawer (`--page stacks-demo`).
                        if stacks_demo {
                            screens::stacks_ctl::install(
                                &app,
                                Some(engine.clone()),
                                stacks_state.as_deref(),
                            );
                        }
                        // The detections panel's demo page (L43): the Review
                        // inspector's Subjects tab over the mock album.
                        if detections_demo {
                            screens::detections_ctl::install(
                                &app,
                                Some(engine.clone()),
                                detections_state.as_deref(),
                            );
                        }
                        // The AI card (L52a) is installed on every run (L36a):
                        // Settings > Photo reading hosts it, and its edits
                        // mirror into that page's draft.
                        screens::ai_settings::install(
                            &app,
                            Some(engine.clone()),
                            ai_state.as_deref(),
                        );
                        // The Known vehicles page's controller: the page is
                        // reachable from Settings as well as by `--page
                        // known`, so it is ready for the shell's slot.
                        // Its rows are asked for on the pool unless the mock's
                        // sample must be chosen by what the engine holds.
                        if known_sample {
                            screens::known::install(&app, Some(engine.clone()), true);
                        } else {
                            screens::known::install_deferred(&app, Some(engine.clone()), false);
                        }
                        // The Benchmark page's controller, for the way in from
                        // Settings and for `--page benchmark`.
                        screens::benchmark::install_adopting(
                            &app,
                            Some(engine.clone()),
                            benchmark_sample,
                            benchmark_truth.clone(),
                            adopt_reads.as_ref(),
                        );
                        // The Import sheet's controller is installed on every
                        // run (L36a), so the shell's Import photos button, Ctrl+I
                        // and a folder drop reach a live draft; only the demo
                        // page (`--page import`) opens on it with a typed folder.
                        screens::import::install_adopting(
                            &app,
                            Some(engine.clone()),
                            import_demo,
                            import_state.as_deref(),
                            adopt_reads.as_ref(),
                            Some(std::rc::Rc::new(std::cell::RefCell::new(
                                prefs::Prefs::in_root(&review_root),
                            ))),
                        );
                        // The Shoot settings sheet, raised from Review's Shoot
                        // menu; its demo page (`--page shoot-settings`,
                        // `--sheet shoot-settings`) opens on it.
                        screens::shoot_settings::install(&app, Some(engine), shoot_settings_demo);
                        adopted.set(true);
                        adopt_stop.stop();
                        // The album count decides the first-run wizard, as
                        // `useWizard`'s `albums` does: no albums, no finished
                        // profile, release notes never seen. The real profile
                        // was stored from bootstrap above; the tick computes
                        // `wizard_needed` from it only once settings loaded.
                        if let Some(exec) = exec.borrow().as_ref() {
                            exec.call(&app, "jobs", serde_json::json!({}), move |app, reply| {
                                if let Ok(reply) = reply {
                                    job_board::apply_reply(app, &reply);
                                }
                            });
                        }
                    }
                }
            },
        );
    }

    // The shell's heartbeat: the window's size for the panes' drag ceilings,
    // start-up's hand-over, the finished-scan promise, the updater's confirm
    // sheet, and the prefs' debounce.
    let tick = slint::Timer::default();
    {
        let weak = app.as_weak();
        let shell = shell.clone();
        let adopted = adopted.clone();
        let activity_ctl = activity_ctl.clone();
        tick.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(250),
            move || {
                let Some(app) = weak.upgrade() else {
                    return;
                };
                let _tick_span = ui_trace::TraceSpan::new("shell-tick", &app);
                let mut state = shell.borrow_mut();
                // The truth record the Benchmark page publishes, as React kept
                // `conrod.bench.truth` in localStorage (L50 doc §7).
                let truth = app.global::<BenchmarkState>().get_truth_json();
                if !truth.is_empty() {
                    state
                        .prefs
                        .set(conrod_view::benchmark::TRUTH_KEY, truth.to_string());
                }
                let (vw, vh) = window_box(&app);
                if (vw - state.width).abs() > 0.5 || (vh - state.height).abs() > 0.5 {
                    state.width = vw;
                    state.height = vh;
                    apply_layout(&app, &mut state);
                }
                if state.wizard_needed.is_none() {
                    let albums = app.global::<Shell>().get_album_count();
                    if albums >= 0 {
                        let seen = state.prefs.get(WHATS_NEW_SEEN).map(str::to_string);
                        state.wizard_needed = wizard_decision(
                            state.settings_loaded,
                            state.user_profile.as_ref(),
                            albums as i64,
                            seen.as_deref(),
                        );
                    }
                }
                // The wizard raise goes through `open_sheet`, whose sheet
                // closing may borrow the shell state (the What's new close,
                // a dialog answer): it runs with the tick's borrow dropped.
                let raise_wizard = land(&app, &mut state, adopted.get());
                if raise_wizard {
                    drop(state);
                    open_sheet(&app, "wizard");
                    state = shell.borrow_mut();
                }
                drop(state);
                watch_scans(&shell);
                watch_again(&app, &shell);
                settle_finish(&app, &shell);
                screens::export::settle(&app);
                screens::presets::settle(&app);
                state = shell.borrow_mut();
                if app.global::<UpdateState>().get_confirm_needed()
                    && !app.global::<Shell>().get_sheet_confirm()
                {
                    drop(state);
                    open_sheet(&app, "confirm");
                    state = shell.borrow_mut();
                }
                // The title bar's toggle is chrome.rs's; the choice is this
                // lane's to remember (`conrod-theme`).
                let theme = app.global::<Theme>().get_name().to_string();
                if theme != state.theme {
                    state.theme = theme.clone();
                    state.prefs.set_theme(&theme);
                }
                // React's topbar hairline: the leading album's share done,
                // else the running task's.
                app.set_task_progress(activity::task_progress(
                    &job_board::states(&app),
                    &job_board::status_tasks(&app),
                ));
                // The title bar's album and photo words follow the screens
                // that own them, and the sidebar activity block follows the
                // engine's tasks (`health_status`, as React's badge does;
                // model readiness is not in `Status`, so an idle badge
                // reads Ready until a setup lane feeds it the model rows).
                refresh_crumbs(&app, &mut state);
                // The sidebar's albums are live data, not the start-up
                // snapshot: re-read them (throttled) so new, renamed and
                // forgotten albums and their status dots stay current.
                refresh_albums(&app, &mut state, false);
                job_board::publish(&app);
                sync_loupe_strip(&app, &mut state);
                activity_ctl.refresh(&app);
                state.prefs.flush_if_due(Instant::now());
            },
        );
    }

    let snapshot = cli.snapshot.clone();
    let mut keys: Vec<String> = cli
        .keys
        .as_deref()
        .map(|keys| keys.split_whitespace().map(str::to_owned).collect())
        .unwrap_or_default();
    if let Some(press) = &cli.press {
        keys.push(press.clone());
    }
    // The snapshot gate: scripted steps wait until this run's engine and
    // controllers are adopted (and, on Library, its key grab has fired),
    // so a step cannot land on the empty pre-adoption window. The demo
    // pages installed whole before the window showed, the loupe and
    // compare demos with their mock frames, the held splash, and the
    // shell/kit gallery, take no engine: their steps wait only for
    // layout and focus, and a failed library open does not fail them.
    let no_engine_demo = {
        let page = cli.page.to_ascii_lowercase();
        matches!(
            page.as_str(),
            "loupe-demo" | "loupe" | "splash" | "kit" | "shell"
        )
    };
    let gate = capture::Gate::new(adopted.clone(), startup_failed.clone(), !no_engine_demo);
    let capture_timer = snapshot.map(|path| capture::schedule(&app, path, keys, gate));

    let ui_trace = ui_trace::install(&app);

    #[cfg(all(unix, not(test)))]
    unix_shutdown::install();
    #[cfg(unix)]
    let shutdown_timer = {
        let timer = slint::Timer::default();
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(250),
            || {
                if SHUTDOWN_REQUESTED.load(Ordering::Relaxed) {
                    let _ = slint::quit_event_loop();
                }
            },
        );
        timer
    };

    // The teardown below runs whatever the loop returned: its error goes
    // back only after the pump, the pool, the warmer, the prefs and the
    // engine have stopped in order.
    let loop_error = run_event_loop_with_retries();

    // Signal the engine-open worker before tearing down so an early close
    // skips post-open background work and stops `Desktop` immediately.
    closing.store(true, Ordering::Release);
    // Stop the pump before the engine, so no thread reads it mid-stop.
    if let Some(mut pump) = pump.borrow_mut().take() {
        pump.shutdown();
    }
    if let Some(mut exec) = exec.borrow_mut().take() {
        exec.shutdown();
    }
    drop(adopt);
    drop(tick);
    #[cfg(unix)]
    drop(shutdown_timer);
    drop(capture_timer);
    drop(ui_trace);
    // Stop the preview warmer before the engine handle and the viewers it
    // re-opens go: its worker can be inside a RAW decode.
    images::warm::shutdown();
    drop(_os_pieces);
    // The loupe's image threads stop with the window's services.
    if let Some(services) = loupe.take() {
        services.shutdown();
    }

    // The last choices a drag made, written whole.
    if let Err(error) = shell.borrow_mut().prefs.flush() {
        eprintln!("Conrod: {error}");
    }
    shell.borrow_mut().engine = None;

    let engine = engine_slot.lock().unwrap_or_else(|e| e.into_inner()).take();
    drop(engine);
    let _ = open_handle.join();
    drop(engine_slot.lock().unwrap_or_else(|e| e.into_inner()).take());
    let desktop = desktop_slot
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(desktop) = desktop {
        conrod_engine::builtin_vlm::service().shutdown();
        let _ = desktop.run(Command::Stop {});
    }
    if let Some(error) = loop_error {
        return Err(error);
    }
    if capture::FAILED.load(std::sync::atomic::Ordering::Relaxed) {
        return Err("the snapshot was not written".into());
    }
    Ok(())
}

/// A warm ended: re-open the frame in whichever viewer still shows it,
/// replacing the thumbnail fallback with the sharp view, or stop waiting for
/// one that could not be made.
fn frame_warmed(app: &App, id: i64, made: bool) {
    screens::loupe_ctl::frame_warmed(app, id, made);
}

// ── The shell's state and its helpers ──────────────────────────────

/// What the shell remembers between events: which page and mode, what Tab put
/// away, the last live scan state, and the prefs.
struct ShellState {
    page: Page,
    back: Vec<Page>,
    /// React's Review view: "grid" or "loupe".
    view: &'static str,
    mode: LayoutMode,
    /// What the backslash key put away, to bring back.
    away: Option<Vec<Panel>>,
    /// The crumb trail, and where each clickable word goes.
    crumbs: Vec<navigation::Crumb>,
    crumb_targets: Vec<Option<Page>>,
    /// The album on screen, when a screen has opened one.
    job: Option<i64>,
    /// The palette last written, so a change from the title bar is stored.
    theme: String,
    /// The window's logical size, as last read.
    width: f64,
    height: f64,
    prefs: Prefs,
    /// `--page` was not given: start-up chooses the first page itself.
    auto_page: bool,
    /// The splash overlay shows (a QA snapshot of it holds it up).
    splash: bool,
    /// Start-up has chosen the page; never again.
    landed: bool,
    /// The first-run wizard's decision, once the album count is in.
    wizard_needed: Option<bool>,
    /// Bootstrap settings have been read at adoption: only then may
    /// `wizard_needed` be computed, from the real stored profile.
    settings_loaded: bool,
    /// `settings.user_profile` from that read; `None` when the stored
    /// profile is absent or empty (not the same as "not loaded yet").
    user_profile: Option<serde_json::Value>,
    /// The last live scan the tick saw: its album and state.
    last_scan: Option<(i64, String)>,
    /// The album that is measured again while its Scan page is up.
    again: Option<i64>,
    /// A scan that ended while its album was still being finished (grouping,
    /// picking): what to do once the album is no longer locked.
    pending_finish: Option<(i64, AfterScan, Instant)>,
    /// The running engine, once start-up attaches it: the sidebar's album
    /// list is re-read from it (`refresh_albums`), never left a snapshot.
    engine: Option<Arc<dyn EngineApi>>,
    /// When the album list was last re-read, for the tick's throttle.
    albums_at: Option<Instant>,
    /// The coalesced jobs worker's channels (`refresh_albums`): one read in
    /// flight at a time, replies drained on the window thread.
    albums_tx: Option<crossbeam_channel::Sender<u64>>,
    albums_rx: Option<crossbeam_channel::Receiver<AlbumsReply>>,
    albums_inflight: bool,
    /// Bumped per dispatch and per synchronous forced read; replies carrying
    /// an older generation are dropped.
    albums_gen: u64,
    /// The filmstrip hide state last agreed between the shell (F6) and
    /// the loupe's own collapse, while Review's loupe is up.
    strip_hidden_sync: Option<bool>,
}

impl ShellState {
    fn new(
        page: Page,
        view: &'static str,
        auto_page: bool,
        splash_hold: bool,
        prefs: Prefs,
    ) -> ShellState {
        ShellState {
            page,
            back: Vec::new(),
            view,
            mode: layout_mode(page.id(), view),
            away: None,
            crumbs: Vec::new(),
            crumb_targets: Vec::new(),
            job: None,
            theme: "charcoal".to_string(),
            width: 1440.0,
            height: 920.0,
            prefs,
            auto_page,
            splash: splash_hold || auto_page,
            landed: !auto_page,
            wizard_needed: None,
            settings_loaded: false,
            user_profile: None,
            last_scan: None,
            again: None,
            pending_finish: None,
            engine: None,
            albums_at: None,
            albums_tx: None,
            albums_rx: None,
            albums_inflight: false,
            albums_gen: 0,
            strip_hidden_sync: None,
        }
    }
}

/// One coalesced jobs read's reply, from the albums worker.
struct AlbumsReply {
    gen: u64,
    reply: anyhow::Result<serde_json::Value>,
}

/// Start the one jobs worker if it is not running: it reads `jobs` off the
/// window thread, one request at a time, and the window thread drains its
/// bounded reply channel at the top of `refresh_albums`.
fn ensure_albums_worker(state: &mut ShellState, engine: Arc<dyn EngineApi>) {
    if state.albums_tx.is_some() {
        return;
    }
    let (tx, rx) = crossbeam_channel::bounded::<u64>(1);
    let (reply_tx, reply_rx) = crossbeam_channel::bounded::<AlbumsReply>(1);
    let spawned = std::thread::Builder::new()
        .name("conrod-albums".into())
        .spawn(move || {
            while let Ok(gen) = rx.recv() {
                let reply = engine.call("jobs", serde_json::json!({}));
                if reply_tx.send(AlbumsReply { gen, reply }).is_err() {
                    break;
                }
            }
        });
    if spawned.is_ok() {
        state.albums_tx = Some(tx);
        state.albums_rx = Some(reply_rx);
    }
}

/// Queue one worker read with a fresh generation. Caller holds no read in
/// flight and has the engine.
fn dispatch_albums(state: &mut ShellState, engine: Arc<dyn EngineApi>, now: Instant) -> bool {
    ensure_albums_worker(state, engine);
    let Some(tx) = state.albums_tx.clone() else {
        return false;
    };
    state.albums_gen = state.albums_gen.wrapping_add(1);
    let gen = state.albums_gen;
    state.albums_at = Some(now);
    state.albums_inflight = true;
    if tx.send(gen).is_err() {
        state.albums_inflight = false;
        state.albums_tx = None;
        state.albums_rx = None;
        return false;
    }
    true
}

/// Apply one completed jobs reply: the rows go to the job board, which writes
/// the sidebar's albums from them and the engine's live view.
fn apply_albums(app: &App, reply: &serde_json::Value) {
    job_board::apply_reply(app, reply);
}

/// Drain completed worker replies on the window thread. A reply whose
/// generation was superseded (a forced read landed meanwhile) is dropped:
/// stale rows never resurrect over the fresh ones.
fn drain_albums(app: &App, state: &mut ShellState) {
    let Some(rx) = state.albums_rx.clone() else {
        return;
    };
    while let Ok(reply) = rx.try_recv() {
        state.albums_inflight = false;
        if reply.gen != state.albums_gen {
            continue;
        }
        if let Ok(value) = reply.reply {
            apply_albums(app, &value);
        }
    }
}

/// The first-run decision, once settings have loaded: `None` until then (or
/// until the album count is in), so an unloaded profile can never read as
/// "not finished". `profile` is the stored `user_profile` itself.
fn wizard_decision(
    settings_loaded: bool,
    profile: Option<&serde_json::Value>,
    albums: i64,
    seen: Option<&str>,
) -> Option<bool> {
    if !settings_loaded || albums < 0 {
        return None;
    }
    Some(conrod_view::wizard::should_auto_open_wizard(
        profile, albums, seen,
    ))
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

/// The window's logical size.
fn window_box(app: &App) -> (f64, f64) {
    let window = app.window();
    let scale = window.scale_factor() as f64;
    let size = window.size();
    (
        (size.width as f64 / scale).max(1.0),
        (size.height as f64 / scale).max(1.0),
    )
}

/// The open album's label and the selected frame's file name, for the
/// title bar's crumbs (`Library › Album › Photo`, `App.tsx`). Review takes
/// both from the screens that own them — the toolbar's album label and the
/// body decide strip's frame — because the shell's job is unset on a
/// `--page review` start; the worker pages take the shell's open album.
fn crumb_parts(app: &App, state: &ShellState) -> (Option<String>, Option<String>) {
    let from_shell = state.job.and_then(|id| {
        app.global::<Shell>()
            .get_albums()
            .iter()
            .find(|album| album.id as i64 == id)
            .map(|album| album.label.to_string())
    });
    // The page that owns the album words them: Review's toolbar, the
    // worker pages' own globals, and the loupe/compare demos' review
    // toolbar. The shell's open album is only the fallback — on a
    // `--page scan` start the shell job is unset, and the crumb used
    // to fall back to the literal "Album".
    let own = match state.page {
        Page::Review | Page::LoupeDemo => app.global::<ReviewTopState>().get_album().to_string(),
        Page::Scan => app.global::<ScanState>().get_album().to_string(),
        _ => String::new(),
    };
    // While Review reads the album it is moving to, the toolbar's words and
    // the decide strip's frame still name the album it left: the trail then
    // says the album the shell opened, and no photo.
    let switching = state.page == Page::Review
        && app.global::<ReviewBodyState>().get_loading()
        && from_shell.is_some();
    let album = if own.is_empty() || switching {
        from_shell
    } else {
        Some(own)
    };
    let photo = match state.page {
        Page::Review if switching => None,
        Page::Review => {
            let name = app.global::<ReviewBodyState>().get_frame_name().to_string();
            if name.is_empty() {
                None
            } else {
                Some(name)
            }
        }
        Page::LoupeDemo => {
            let name = app.global::<LoupeState>().get_caption().to_string();
            if name.is_empty() {
                None
            } else {
                Some(name)
            }
        }
        _ => None,
    };
    (album, photo)
}

/// Rewrite the title bar's crumbs when the open album or the selected
/// frame has moved since `set_page` read them (the shell tick calls this,
/// so a frame change reaches the strip within a beat).
fn refresh_crumbs(app: &App, state: &mut ShellState) {
    let (album, photo) = crumb_parts(app, state);
    let want = navigation::crumbs(state.page, album.as_deref(), photo.as_deref());
    if want == state.crumbs {
        return;
    }
    state.crumbs = want;
    state.crumb_targets = crumb_targets(state.page);
    let rows: Vec<Breadcrumb> = state
        .crumbs
        .iter()
        .map(|crumb| Breadcrumb {
            label: crumb.label.as_str().into(),
            clickable: crumb.clickable,
            mono: crumb.mono,
        })
        .collect();
    app.set_crumbs(model(rows));
}

/// Show a page: the slot's id in `AppState`, the title bar's crumbs, and the
/// panes that mode can have.
fn set_page(app: &App, shell: &Rc<RefCell<ShellState>>, page: Page) {
    // A locked album (scanning, paused, waiting, re-measuring) has no Review:
    // whatever asked for it (a crumb, the nav, a hotkey), its Scan page is
    // what opens.
    let page = if page == Page::Review {
        let job = shell.borrow().job;
        match job.and_then(|job| job_board::state_of(app, job)) {
            Some(album) if album.locked => Page::Scan,
            _ => page,
        }
    } else {
        page
    };
    {
        let mut state = shell.borrow_mut();
        if state.page != page {
            let previous = state.page;
            state.back.push(previous);
        }
        state.page = page;
    }
    // The page's fields are gone with the old screen: no text field holds the
    // keyboard any more. A modal prompt or confirm standing over the old page
    // goes down with it (answered as a no), or it would keep the keyboard
    // taken over a page it was never asked about. Dialog answers may borrow
    // the shell state, so no `RefMut` is held across this call.
    dialogs::dismiss_all(app);
    app.global::<Keys>().set_typing(false);
    {
        let mut state = shell.borrow_mut();
        // A page that is not a Review view leaves the view at the grid, as
        // `useEffect` in App.tsx resets it.
        if page != Page::Review {
            state.view = "grid";
        }
        state.mode = layout_mode(page.id(), state.view);
        app.global::<AppState>().set_page(page.id().into());
        app.global::<Shell>().set_review_view(state.view.into());
    }
    // Before the first frame of it, or the page would show the album it was
    // left on.
    if page == Page::Scan {
        screens::scan::refresh(app);
    }
    if page == Page::Settings {
        screens::settings::shown(app);
    }
    if page == Page::Known {
        screens::known::shown(app);
    }
    if page == Page::Benchmark {
        screens::benchmark::shown();
    }
    // Review's body re-reads and republishes on landing, however the page
    // was reached; before adoption there is no handler and it is a no-op.
    // Drop the shell borrow before invoking the callback in case a handler
    // re-enters the shell.
    if page == Page::Review {
        app.global::<Shell>().invoke_review_entered();
    }
    if page != Page::Review && page != Page::LoupeDemo {
        screens::loupe_ctl::left(app);
    }
    // An open Library overflow menu does not survive leaving the page.
    if page != Page::Library {
        app.global::<LibraryState>().set_menu_for(-1);
    }
    let mut state = shell.borrow_mut();
    // The loupe's Grid pill on the demo page and on Review's loupe view.
    app.global::<LoupeState>()
        .set_closable(page == Page::LoupeDemo || (page == Page::Review && state.view == "loupe"));
    let (crumb_album, crumb_photo) = crumb_parts(app, &state);
    state.crumbs = navigation::crumbs(page, crumb_album.as_deref(), crumb_photo.as_deref());
    state.crumb_targets = crumb_targets(page);
    let rows: Vec<Breadcrumb> = state
        .crumbs
        .iter()
        .map(|crumb| Breadcrumb {
            label: crumb.label.as_str().into(),
            clickable: crumb.clickable,
            mono: crumb.mono,
        })
        .collect();
    app.set_crumbs(model(rows));
    // The Albums section stays open until it is folded by hand, at any width:
    // opening an album must not take the list from under the pointer.
    let open = state.prefs.section_open(state.mode, "albums", true);
    app.global::<Shell>().set_albums_folded(!open);
    apply_layout(app, &mut state);
    drop(state);
    // The keys come along: the control that was pressed for this page, or the
    // old page's own scope, would keep them from under it.
    if !keys_held(app) {
        app.invoke_take_hotkeys();
    }
}

/// The panes for the page's mode, from the stored choices over the defaults.
fn apply_layout(app: &App, state: &mut ShellState) {
    let (vw, vh) = window_box(app);
    state.width = vw;
    state.height = vh;
    let shell = app.global::<Shell>();
    shell.set_window_width(vw as f32);
    shell.set_window_height(vh as f32);

    // The control gallery is full-window, as it was before the shell.
    if state.page == Page::Kit {
        shell.set_side_live(false);
        shell.set_insp_live(false);
        shell.set_strip_live(false);
        return;
    }

    // The bare shell (`--page shell`) shows every pane and the strip, so a
    // structure snapshot has all four regions in it.
    if state.page == Page::Shell {
        let grid = resolve_layout(
            LayoutMode::Grid,
            vw,
            vh,
            &state.prefs.layout(LayoutMode::Grid),
        );
        let strip = resolve_layout(
            LayoutMode::Loupe,
            vw,
            vh,
            &state.prefs.layout(LayoutMode::Loupe),
        );
        shell.set_side_live(true);
        shell.set_insp_live(true);
        shell.set_strip_live(true);
        shell.set_side_hidden(false);
        shell.set_insp_hidden(false);
        shell.set_strip_hidden(false);
        shell.set_side_width(grid.side_w as f32);
        shell.set_insp_width(grid.insp_w as f32);
        shell.set_strip_height(strip.strip_h as f32);
        return;
    }

    let panels = panels_of(state.mode);
    let mut stored = state.prefs.layout(state.mode);
    // The sidebar's width is one choice for the whole app, not per mode.
    stored.side_w = state.prefs.side_width().or(stored.side_w);
    let resolved = resolve_layout(state.mode, vw, vh, &stored);
    shell.set_side_live(panels.contains(&Panel::Side));
    shell.set_insp_live(panels.contains(&Panel::Insp));
    shell.set_strip_live(panels.contains(&Panel::Strip));
    shell.set_side_hidden(resolved.side_hidden || !panels.contains(&Panel::Side));
    shell.set_insp_hidden(resolved.insp_hidden || !panels.contains(&Panel::Insp));
    shell.set_strip_hidden(resolved.strip_hidden || !panels.contains(&Panel::Strip));
    shell.set_side_width(resolved.side_w as f32);
    shell.set_insp_width(resolved.insp_w as f32);
    shell.set_strip_height(resolved.strip_h as f32);
    // Review's loupe carries the one filmstrip (the shell's region stands
    // down there, `app.slint`): the loupe's strip follows the shell's
    // agreed hide state and height, so F6 and its own collapse are one.
    if state.page == Page::Review && state.view == "loupe" {
        let loupe = app.global::<LoupeState>();
        loupe.set_strip_hidden(shell.get_strip_hidden());
        loupe.set_strip_height(shell.get_strip_height());
        screens::loupe_ctl::sync_strip_height(app, shell.get_strip_height());
        state.strip_hidden_sync = Some(shell.get_strip_hidden());
    }
}

/// Re-read the sidebar's album list from the engine. The periodic tick path
/// (`force == false`) always runs the (measured ~190 ms) `jobs` read on the
/// one coalesced worker and applies the reply here, drained at the top of
/// every call. Forced callers (`open_job` and friends) keep their read-now
/// routing contract: a synchronous fresh read, even while a periodic read
/// is in flight — the in-flight reply's generation is invalidated first and
/// dropped when drained, and the in-flight marker stays until then so no
/// overlapping periodic read queues. That rare forced entry read can still
/// block the window; it is the remaining entry path, not the recurring one.
/// Without the engine (tests, the first frames) this is a no-op and the
/// seeded list stands.
fn refresh_albums(app: &App, state: &mut ShellState, force: bool) {
    let _span = ui_trace::TraceSpan::new("refresh-albums", app);
    drain_albums(app, state);
    let now = Instant::now();
    if !force && !job_board::due() {
        if let Some(at) = state.albums_at {
            if now.duration_since(at) < Duration::from_millis(1500) {
                return;
            }
        }
    }
    let Some(engine) = state.engine.clone() else {
        return;
    };
    if force {
        job_board::read_started();
        // Invalidate any in-flight worker reply before reading fresh, so it
        // can never overwrite these rows when drained.
        state.albums_gen = state.albums_gen.wrapping_add(1);
        state.albums_at = Some(now);
        let Ok(reply) = engine.call("jobs", serde_json::json!({})) else {
            return;
        };
        apply_albums(app, &reply);
        return;
    }
    if state.albums_inflight {
        return;
    }
    job_board::read_started();
    dispatch_albums(state, engine, now);
}

/// One filmstrip hide state while Review's loupe is up. F6 reaches the
/// shell's panel (`toggle_one_panel` -> `apply_layout`, which writes the
/// loupe's state); the loupe's own collapse reaches `LoupeState` first
/// when the demo wiring installed its handler (`--page loupe`), so the
/// tick pushes a loupe-only change back into the shell's stored layout.
/// The last agreed value tells the two directions apart.
fn sync_loupe_strip(app: &App, state: &mut ShellState) {
    if state.page != Page::Review || state.view != "loupe" {
        return;
    }
    let loupe_hidden = app.global::<LoupeState>().get_strip_hidden();
    let shell_hidden = app.global::<Shell>().get_strip_hidden();
    match state.strip_hidden_sync {
        Some(last) if loupe_hidden != last && shell_hidden == last => {
            commit_patch(
                state,
                Stored {
                    strip_hidden: Some(loupe_hidden),
                    ..Stored::default()
                },
            );
            apply_layout(app, state);
        }
        _ => {
            if loupe_hidden != shell_hidden {
                app.global::<LoupeState>().set_strip_hidden(shell_hidden);
            }
            state.strip_hidden_sync = Some(shell_hidden);
        }
    }
    let height = app.global::<Shell>().get_strip_height();
    if app.global::<LoupeState>().get_strip_height() != height {
        app.global::<LoupeState>().set_strip_height(height);
    }
    screens::loupe_ctl::sync_strip_height(app, height);
}

/// Put a sheet up: its id, its own switch, and the ones that were up away.
pub(crate) fn open_sheet(app: &App, id: &str) {
    if !navigation::sheet_exists(id) {
        return;
    }
    close_sheets(app);
    let shell = app.global::<Shell>();
    shell.set_sheet(id.into());
    match id {
        // The Import sheet's own switch is `ImportState.open`; both move
        // together so a drop, the sidebar button and Ctrl+I raise one sheet.
        "import" => {
            shell.set_sheet_import(true);
            app.global::<ImportState>().set_open(true);
        }
        "export" => shell.set_sheet_export(true),
        "shoot-settings" => shell.set_sheet_shoot_settings(true),
        "shoot-stats" => shell.set_sheet_shoot_stats(true),
        "global-stats" => shell.set_sheet_global_stats(true),
        "identifications" => shell.set_sheet_identifications(true),
        "lightroom-import" => shell.set_sheet_lightroom_import(true),
        "presets" => shell.set_sheet_presets(true),
        "wizard" => shell.set_sheet_wizard(true),
        "whats-new" => app.global::<WhatsNewState>().set_open(true),
        "shortcuts" => shell.set_sheet_shortcuts(true),
        "confirm" => shell.set_sheet_confirm(true),
        _ => {}
    }
}

fn close_sheets(app: &App) {
    // The modal prompt and confirm are drawn over every sheet, so they are
    // the top layer: they go down first, answered as a no, or they would
    // stand over whatever comes next with their answers never called and
    // (for the prompt) `typing` cleared under a still-focused field.
    // Callers must not hold the shell state here: the answers and the
    // What's new close below may borrow it (see `install_hotkeys` and the
    // shell tick, which drop their borrow around `open_sheet`).
    dialogs::dismiss_all(app);
    // What's new's own close marks this build's notes as seen and flushes
    // the prefs; setting `open` false here directly would skip that on
    // every path that reaches this function (a root Escape, another sheet
    // raised over it) instead of only the sheet's own buttons. A sheet that
    // never opened (a snapshot's quiet run) is not marked.
    if app.global::<WhatsNewState>().get_open() {
        app.global::<WhatsNewState>().invoke_close();
    }
    let shell = app.global::<Shell>();
    shell.set_sheet("".into());
    shell.set_sheet_import(false);
    app.global::<ImportState>().set_open(false);
    shell.set_sheet_export(false);
    shell.set_sheet_shoot_settings(false);
    shell.set_sheet_shoot_stats(false);
    shell.set_sheet_global_stats(false);
    shell.set_sheet_identifications(false);
    shell.set_sheet_lightroom_import(false);
    shell.set_sheet_presets(false);
    shell.set_sheet_wizard(false);
    shell.set_sheet_confirm(false);
    shell.set_sheet_shortcuts(false);
    app.global::<WhatsNewState>().set_open(false);
    // A field in the closed sheet no longer holds the keyboard.
    app.global::<Keys>().set_typing(false);
}

/// One note at the window's foot: a repeated message replaces itself, and at
/// most three wait there.
pub(crate) fn toast(app: &App, text: &str, bad: bool) {
    note(app, text, bad, "");
}

type Offer = Box<dyn FnOnce(&App)>;

thread_local! {
    /// What the buttons of the notes on screen do, by note.
    static OFFERS: RefCell<HashMap<i32, Offer>> = RefCell::default();
}

/// A note with a button: `action` is its word and `run` what a press does.
pub(crate) fn toast_offer(app: &App, text: &str, action: &str, run: impl FnOnce(&App) + 'static) {
    let id = note(app, text, false, action);
    OFFERS.with(|offers| offers.borrow_mut().insert(id, Box::new(run)));
}

pub(crate) fn wire_notes(app: &App) {
    let shell = app.global::<Shell>();
    let weak = app.as_weak();
    shell.on_dismiss_toast(move |id| {
        if let Some(app) = weak.upgrade() {
            drop_note(&app, id);
        }
    });
    let weak = app.as_weak();
    shell.on_act_on_toast(move |id| {
        if let Some(app) = weak.upgrade() {
            if let Some(run) = drop_note(&app, id) {
                run(&app);
            }
        }
    });
}

/// Take a note down, and what its button would have done with it.
fn drop_note(app: &App, id: i32) -> Option<Offer> {
    let shell = app.global::<Shell>();
    let notes: Vec<ToastNote> = shell
        .get_toasts()
        .iter()
        .filter(|note| note.id != id)
        .collect();
    shell.set_toasts(model(notes));
    OFFERS.with(|offers| offers.borrow_mut().remove(&id))
}

fn note(app: &App, text: &str, bad: bool, action: &str) -> i32 {
    let shell = app.global::<Shell>();
    let mut notes: Vec<ToastNote> = shell
        .get_toasts()
        .iter()
        .filter(|note| note.text.as_str() != text)
        .collect();
    while notes.len() >= 3 {
        notes.remove(0);
    }
    // Minted, never an index: a dismissal names its note by id, so a note
    // arriving while another's timer runs cannot dismiss the wrong one.
    let id = notes.iter().map(|note| note.id).max().unwrap_or(0) + 1;
    notes.push(ToastNote {
        id,
        text: text.into(),
        bad,
        action: action.into(),
    });
    OFFERS.with(|offers| {
        offers
            .borrow_mut()
            .retain(|id, _| notes.iter().any(|note| note.id == *id));
    });
    shell.set_toasts(model(notes));
    id
}

/// Start-up's hand-over: splash until the engine is ready, then the wizard on
/// a first run, then Library. Returns true when the caller should raise the
/// wizard next: raising goes through `open_sheet`, whose closing paths may
/// borrow the shell state this function is called with, so the tick drops
/// its borrow first (see the tick in `run`).
fn land(app: &App, state: &mut ShellState, settled: bool) -> bool {
    if !state.auto_page || state.landed {
        return false;
    }
    let Some(needed) = state.wizard_needed else {
        return false;
    };
    if !settled || !app.global::<Startup>().get_ready() {
        return false;
    }
    let seen = state.prefs.get(WHATS_NEW_SEEN).is_some();
    match navigation::landing(true, true, needed, seen) {
        Landing::Splash => false,
        Landing::Library => {
            state.landed = true;
            app.global::<Shell>().set_splash(false);
            false
        }
        Landing::Wizard => {
            state.landed = true;
            app.global::<Shell>().set_splash(false);
            // The wizard takes this build's release notes' place, as
            // `useWizard`'s `markSeen` does: the sheet stays quiet after.
            mark_seen(app, state);
            true
        }
    }
}

/// A scan's live state turned terminal: open its Review from its own Scan
/// screen, or offer the note elsewhere. This is the promise the Import sheet
/// makes ("Review opens when the scan finishes").
fn watch_scans(shell: &Rc<RefCell<ShellState>>) {
    let live = scan_live::get();
    let (live_job, scan_state) = (live.job_id, live.state.clone());
    if scan_state.is_empty() {
        return;
    }
    let page = {
        let mut state = shell.borrow_mut();
        let previous = state.last_scan.replace((live_job, scan_state.clone()));
        let Some((previous_job, previous_state)) = previous else {
            return;
        };
        let is_active = |s: &str| matches!(s, "starting" | "running" | "paused");
        let is_done = |s: &str| matches!(s, "done" | "done_errors");
        let transitioned_done = is_done(&scan_state)
            && if previous_job == live_job {
                is_active(&previous_state)
            } else {
                !is_done(&previous_state)
            };
        if !transitioned_done {
            return;
        }
        state.page
    };
    // Being on Scan means watching this album's run in this shell, since the
    // live payload carries one album at a time.
    let job = if page == Page::Scan {
        Some(live_job)
    } else {
        None
    };
    let after = navigation::after_scan(page, job, Some(live_job), &scan_state);
    if after != AfterScan::None {
        // The engine keeps the album in its scan slot while it groups and
        // picks: Review opens once it is let go, not before.
        shell.borrow_mut().pending_finish = Some((live_job, after, Instant::now()));
    }
}

/// The same promise for an album that is measured again: it is no scan, so no
/// live state ends. While its Scan page is up, the album being let go is what
/// says that it is done, or was called off; either way it has its Review back.
fn watch_again(app: &App, shell: &Rc<RefCell<ShellState>>) {
    use conrod_view::job_state::{open_page, Activity};
    let shown = {
        let state = shell.borrow();
        state.job.filter(|_| state.page == Page::Scan)
    };
    let album = shown.and_then(|job| job_board::state_of(app, job));
    let again = album
        .as_ref()
        .filter(|album| album.locked && matches!(album.activity, Some(Activity::Operation(_))))
        .map(|album| album.id);
    let mut state = shell.borrow_mut();
    let before = std::mem::replace(&mut state.again, again);
    if let Some(album) = album {
        if before == Some(album.id) && !album.locked && open_page(&album) == "Review" {
            state.pending_finish = Some((album.id, AfterScan::Open, Instant::now()));
        }
    }
}

fn open_review(app: &App, shell: &Rc<RefCell<ShellState>>, job: i64) {
    shell.borrow_mut().job = Some(job);
    app.global::<Shell>().set_job(job as i32);
    set_page(app, shell, Page::Review);
}

/// Carry out a finished scan's promise once its album is open to Review: the
/// Review page when the user was watching its Scan page, otherwise a toast
/// that names the album.
fn settle_finish(app: &App, shell: &Rc<RefCell<ShellState>>) {
    let Some((job, after, since)) = shell.borrow().pending_finish else {
        return;
    };
    let album = job_board::state_of(app, job);
    if album.as_ref().is_some_and(|album| album.locked)
        && since.elapsed() < Duration::from_secs(120)
    {
        return;
    }
    let page = {
        let mut state = shell.borrow_mut();
        state.pending_finish = None;
        state.page
    };
    let label = album
        .map(|album| album.label)
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| conrod_view::i18n::t("This album", None, None));
    match after {
        AfterScan::Open if page == Page::Scan => open_review(app, shell, job),
        AfterScan::Open | AfterScan::Toast => {
            let words = conrod_view::i18n::t(
                "{album} is ready to review.",
                Some(&[("album", label)]),
                None,
            );
            let shell = Rc::downgrade(shell);
            toast_offer(
                app,
                &words,
                &conrod_view::i18n::t("Open", None, None),
                move |app| {
                    if let Some(shell) = shell.upgrade() {
                        open_review(app, &shell, job);
                    }
                },
            );
        }
        AfterScan::None => {}
    }
}

/// Remember this build's release notes as opened.
fn mark_seen(app: &App, state: &mut ShellState) {
    let version = env!("CARGO_PKG_VERSION");
    state.prefs.set(WHATS_NEW_SEEN, version);
    app.global::<WhatsNewState>().set_seen(version.into());
}

/// The dev chrome's data, or none of it in a normal run. L34a's title strip
/// has the dev slot (`dev-text`); the splash shows the data home in its strip.
fn install_dev_status(app: &App, root: &Path, dev: bool) {
    if !dev {
        return;
    }
    let path = root.to_string_lossy().to_string();
    let info = conrod_view::dev_info::make_dev_info(conrod_view::dev_info::DevInfoOptions {
        home: None,
        path: Some(&path),
        url: None,
        version: Some(env!("CARGO_PKG_VERSION")),
        commit: Some(""),
    });
    app.global::<Shell>().set_dev_home(info.home.clone().into());
    app.set_dev_text(conrod_view::dev_info::build_label(&info.version, &info.commit).into());
}

/// Where each of a page's clickable crumbs goes: the same places React's
/// `onClick`s do. A page with a photo has Library, album, photo; the worker
/// pages link their album back to Review.
fn crumb_targets(page: Page) -> Vec<Option<Page>> {
    match page {
        Page::Review | Page::LoupeDemo => {
            vec![Some(Page::Library), Some(Page::Review), None]
        }
        Page::Scan => {
            vec![Some(Page::Library), Some(Page::Review), None]
        }
        Page::Known | Page::Benchmark => {
            vec![Some(Page::Library), Some(Page::Settings), None]
        }
        Page::Settings => vec![Some(Page::Library), None],
        Page::AiSettings => vec![Some(Page::Library), None],
        Page::Splash
        | Page::Shell
        | Page::Library
        | Page::Kit
        | Page::StacksDemo
        | Page::GridDemo
        | Page::Import
        | Page::Detections => vec![None],
    }
}

/// The What's new sheet's models, and whether it opens by itself: once per
/// version bump, or when Settings asks. The entries are the release notes the
/// React app shipped, from the JSON the release script writes. A snapshot run
/// keeps the first-run sheet away unless `--sheet whats-new` asked for it, so a
/// screen's picture is the screen and not a dialog over it.
fn install_whats_new(app: &App, shell: &Rc<RefCell<ShellState>>, snapshot: bool) {
    let version = env!("CARGO_PKG_VERSION");
    let seen = shell.borrow().prefs.get(WHATS_NEW_SEEN).map(str::to_string);
    let raw = whats_new_entries();
    let mut ordered = raw.clone();
    ordered
        .sort_by(|a, b| conrod_view::whats_new::compare_versions(&b.version, &a.version).cmp(&0));
    let mut fresh = Vec::new();
    let mut earlier = Vec::new();
    for (index, entry) in ordered.iter().enumerate() {
        let newer = seen
            .as_deref()
            .map(|seen| conrod_view::whats_new::compare_versions(&entry.version, seen) > 0)
            .unwrap_or(false);
        if index == 0 || newer {
            fresh.push(entry.clone());
        } else {
            earlier.push(entry.clone());
        }
    }
    // "This build's notes are newer than the version last opened": the same
    // rule as `shouldShowWhatsNew` in the React hook.
    let versions: Vec<conrod_view::whats_new::Entry> = raw
        .iter()
        .map(|entry| conrod_view::whats_new::Entry::new(&entry.version))
        .collect();
    let open = conrod_view::whats_new::should_show_whats_new(
        Some(version),
        seen.as_deref(),
        Some(&versions),
    );
    let sheet = app.global::<WhatsNewState>();
    sheet.set_fresh(model(fresh.into_iter().map(entry_row).collect()));
    sheet.set_earlier(model(earlier.into_iter().map(entry_row).collect()));
    sheet.set_seen(seen.unwrap_or_default().into());
    // A structure snapshot (`--page shell`) or the gallery wants the bare
    // window, not the first-run sheet over it; so does any snapshot, unless
    // the sheet itself was asked for.
    let quiet = matches!(shell.borrow().page, Page::Shell | Page::Kit) || snapshot;
    if open && !quiet {
        open_sheet(app, "whats-new");
    }
    // Closing the sheet marks this build's notes as read, as React's `close`
    // writes the seen version.
    let weak = app.as_weak();
    let state = shell.clone();
    sheet.on_close(move || {
        let Some(app) = weak.upgrade() else {
            return;
        };
        let mut state = state.borrow_mut();
        mark_seen(&app, &mut state);
        if let Err(error) = state.prefs.flush() {
            eprintln!("Conrod: {error}");
        }
        app.global::<WhatsNewState>().set_open(false);
        // Every close path clears the shell's claim too, or the window keeps
        // believing a sheet is up (and its hotkeys stay out) for good.
        if app.global::<Shell>().get_sheet() == "whats-new" {
            app.global::<Shell>().set_sheet("".into());
        }
    });
    let weak = app.as_weak();
    sheet.on_stepped(move |dir| {
        if let Some(app) = weak.upgrade() {
            dispatch_tab(&app, dir);
        }
    });
}

/// Wire the shell's callbacks: the panes' edges and arrow, the title bar's
/// theme and window controls, the crumbs and the toasts.
fn install_shell(app: &App, shell: Rc<RefCell<ShellState>>) {
    {
        let page = shell.borrow().page;
        set_page(app, &shell, page);
        let _ = shell.borrow_mut().prefs.flush();
    }

    {
        let weak = app.as_weak();
        let shell = shell.clone();
        app.on_crumb_clicked(move |index| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let (page, current) = {
                let state = shell.borrow();
                let Some(Some(page)) = state.crumb_targets.get(index.max(0) as usize).copied()
                else {
                    return;
                };
                (page, state.page)
            };
            if page == Page::Review && current == Page::Review {
                set_review_view(&app, &shell, hotkeys::View::Grid);
                app.invoke_take_hotkeys();
                return;
            }
            set_page(&app, &shell, page);
        });
    }

    {
        // React's `openJob`: the page comes from `openJobPage`. A live,
        // waiting or empty album opens its worker screen; a stopped album
        // with frames already read opens what those frames are for, Review.
        // Its "Resume scan" action still goes to Scan (`on_open_scan`).
        let weak = app.as_weak();
        let shell = shell.clone();
        app.global::<Shell>().on_open_job(move |id| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            // Fresh rows first: the state this routing reads must be the
            // engine's now, not the list as it stood at start-up. A locked
            // album (scanning, paused, waiting, re-measuring) opens its Scan
            // page: its Review stays shut until it is done.
            let target = {
                let mut state = shell.borrow_mut();
                refresh_albums(&app, &mut state, true);
                let target = job_board::state_of(&app, id as i64)
                    .map_or("Review", |album| conrod_view::job_state::open_page(&album));
                state.job = Some(id as i64);
                state.view = "grid";
                state.auto_page = false;
                state.landed = true;
                target
            };
            app.global::<Shell>().set_job(id);
            set_page(
                &app,
                &shell,
                if target == "Scan" {
                    Page::Scan
                } else {
                    Page::Review
                },
            );
        });
    }

    {
        // An album's progress: a Library resume, an import that just started,
        // an album that is read. It becomes the shell's job.
        let weak = app.as_weak();
        let shell = shell.clone();
        app.global::<Shell>().on_open_scan(move |id| {
            let Some(app) = weak.upgrade() else { return };
            {
                let mut state = shell.borrow_mut();
                refresh_albums(&app, &mut state, true);
                state.job = Some(id as i64);
                state.auto_page = false;
                state.landed = true;
            }
            app.global::<Shell>().set_job(id);
            set_page(&app, &shell, Page::Scan);
        });
    }

    {
        let weak = app.as_weak();
        app.global::<Shell>().on_open_import(move || {
            if let Some(app) = weak.upgrade() {
                open_sheet(&app, "import");
            }
        });
    }

    {
        let weak = app.as_weak();
        app.global::<Shell>().on_open_sheet(move |id| {
            if let Some(app) = weak.upgrade() {
                open_sheet(&app, &id);
            }
        });
    }

    {
        let weak = app.as_weak();
        let shell = shell.clone();
        app.global::<Shell>().on_open_settings(move || {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let clear_job = {
                let mut state = shell.borrow_mut();
                state.auto_page = false;
                state.landed = true;
                if state.page != Page::Settings {
                    state.job = None;
                    true
                } else {
                    false
                }
            };
            if clear_job {
                app.global::<Shell>().set_job(-1);
            }
            set_page(&app, &shell, Page::Settings);
        });
    }

    {
        let weak = app.as_weak();
        let state = shell.clone();
        app.global::<Shell>().on_toggle_albums(move || {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let mut state = state.borrow_mut();
            let folded = !app.global::<Shell>().get_albums_folded();
            app.global::<Shell>().set_albums_folded(folded);
            let mode = state.mode;
            state.prefs.set_section_open(mode, "albums", !folded);
        });
    }

    {
        let weak = app.as_weak();
        let shell = shell.clone();
        app.global::<Shell>().on_set_page(move |id| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let Some(page) = Page::parse(&id) else {
                return;
            };
            {
                let mut state = shell.borrow_mut();
                state.auto_page = false;
                state.landed = true;
            }
            set_page(&app, &shell, page);
        });
    }

    {
        let weak = app.as_weak();
        let state = shell.clone();
        app.global::<Shell>().on_toggle_panel(move |id| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let Some(panel) = Panel::parse(&id) else {
                return;
            };
            let mut state = state.borrow_mut();
            toggle_one_panel(&app, &mut state, panel);
        });
    }

    {
        let weak = app.as_weak();
        let state = shell.clone();
        app.global::<Shell>().on_toggle_all(move || {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let mut state = state.borrow_mut();
            toggle_every_panel(&app, &mut state);
        });
    }

    {
        let weak = app.as_weak();
        let state = shell.clone();
        app.global::<Shell>().on_pane_size(move |id, pixels| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let mut state = state.borrow_mut();
            let (vw, vh) = window_box(&app);
            let shell = app.global::<Shell>();
            match id.as_str() {
                "side" => {
                    let width = clamp_side(pixels as f64, vw);
                    shell.set_side_width(width as f32);
                    state.prefs.set_side_width(Some(width));
                }
                "insp" => {
                    let width = clamp_insp(pixels as f64, vw);
                    shell.set_insp_width(width as f32);
                    let mut stored = state.prefs.layout(state.mode);
                    stored.insp_w = Some(width);
                    let mode = state.mode;
                    state.prefs.store_layout(mode, &stored);
                }
                "strip" => {
                    let height = clamp_strip(pixels as f64, vh);
                    shell.set_strip_height(height as f32);
                    let mut stored = state.prefs.layout(state.mode);
                    stored.strip_h = Some(height);
                    let mode = state.mode;
                    state.prefs.store_layout(mode, &stored);
                }
                _ => {}
            }
        });
    }

    {
        let weak = app.as_weak();
        let state = shell.clone();
        app.global::<Shell>().on_pane_reset(move |id| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let mut state = state.borrow_mut();
            match id.as_str() {
                "side" => state.prefs.set_side_width(None),
                "insp" => {
                    let mut stored = state.prefs.layout(state.mode);
                    stored.insp_w = None;
                    let mode = state.mode;
                    state.prefs.store_layout(mode, &stored);
                }
                "strip" => {
                    let mut stored = state.prefs.layout(state.mode);
                    stored.strip_h = None;
                    let mode = state.mode;
                    state.prefs.store_layout(mode, &stored);
                }
                _ => {}
            }
            apply_layout(&app, &mut state);
        });
    }

    wire_notes(app);

    {
        // The sidebar's View segmented control changes the view through
        // the shell's own switch: `set_review_view` moves the layout
        // mode and panes with it, so G/E/C and F6 keep working after.
        let weak = app.as_weak();
        let shell = shell.clone();
        app.global::<Shell>().on_set_review_view(move |choice| {
            let Some(app) = weak.upgrade() else { return };
            let chosen = match choice.as_str() {
                "loupe" => hotkeys::View::Loupe,
                _ => hotkeys::View::Grid,
            };
            set_review_view(&app, &shell, chosen);
        });
    }

    {
        // The loupe's own strip collapse, while Review's loupe is up, is
        // the shell's strip toggle: one hide state for F6 and the chevron.
        // (The loupe demo page installs its own handler over this one.)
        let weak = app.as_weak();
        let state = shell.clone();
        app.global::<LoupeState>().on_strip_collapse(move || {
            let Some(app) = weak.upgrade() else { return };
            let mut state = state.borrow_mut();
            if state.page == Page::Review && state.view == "loupe" {
                toggle_one_panel(&app, &mut state, Panel::Strip);
            }
        });
    }
}

/// The one-panel toggle as a patch: the QA shell page has all three panels
/// whatever its mode's list says.
fn pane_patch(app: &App, state: &ShellState, panel: Panel) -> Stored {
    let shell = app.global::<Shell>();
    if state.page == Page::Shell {
        return match panel {
            Panel::Side => Stored {
                side_hidden: Some(!shell.get_side_hidden()),
                ..Stored::default()
            },
            Panel::Insp => Stored {
                insp_hidden: Some(!shell.get_insp_hidden()),
                ..Stored::default()
            },
            Panel::Strip => Stored {
                strip_hidden: Some(!shell.get_strip_hidden()),
                ..Stored::default()
            },
        };
    }
    let (vw, vh) = window_box(app);
    let mut stored = state.prefs.layout(state.mode);
    stored.side_w = state.prefs.side_width().or(stored.side_w);
    let resolved = resolve_layout(state.mode, vw, vh, &stored);
    toggle_panel(state.mode, &resolved, panel)
}

/// Lay a patch over what is stored and write it.
fn commit_patch(state: &mut ShellState, patch: Stored) {
    let mut stored = state.prefs.layout(state.mode);
    if let Some(value) = patch.side_hidden {
        stored.side_hidden = Some(value);
    }
    if let Some(value) = patch.insp_hidden {
        stored.insp_hidden = Some(value);
    }
    if let Some(value) = patch.strip_hidden {
        stored.strip_hidden = Some(value);
    }
    if let Some(value) = patch.side_w {
        stored.side_w = Some(value);
    }
    if let Some(value) = patch.insp_w {
        stored.insp_w = Some(value);
    }
    if let Some(value) = patch.strip_h {
        stored.strip_h = Some(value);
    }
    let mode = state.mode;
    state.prefs.store_layout(mode, &stored);
}

/// Flip one panel through the same patch a pane edge's chevron sends, and
/// persist it: F6/F7/F8 answer here.
fn toggle_one_panel(app: &App, state: &mut ShellState, panel: Panel) {
    // In a small window the side panes float: they slide out and back
    // without touching the docked choice that is stored.
    let shell = app.global::<Shell>();
    if shell.get_floating() {
        match panel {
            Panel::Side if shell.get_side_live() => {
                let out = !shell.get_side_out();
                shell.set_side_out(out);
                shell.set_insp_out(shell.get_insp_out() && !(out && panes_crowd(&shell)));
                return;
            }
            Panel::Insp if shell.get_insp_live() => {
                let out = !shell.get_insp_out();
                shell.set_insp_out(out);
                shell.set_side_out(shell.get_side_out() && !(out && panes_crowd(&shell)));
                return;
            }
            _ => {}
        }
    }
    let patch = pane_patch(app, state, panel);
    commit_patch(state, patch);
    apply_layout(app, state);
}

/// Both side panes out would leave too little of the photos between them.
fn panes_crowd(shell: &Shell) -> bool {
    shell.get_window_width() - shell.get_side_width() - shell.get_insp_width() < 480.0
}

/// `\`: every panel away and the same set back, as `toggle_all` has it.
fn toggle_every_panel(app: &App, state: &mut ShellState) {
    let shell = app.global::<Shell>();
    if shell.get_floating() && (shell.get_side_live() || shell.get_insp_live()) {
        let out = !(shell.get_side_out() || shell.get_insp_out());
        shell.set_side_out(out && !(shell.get_insp_live() && panes_crowd(&shell)));
        shell.set_insp_out(out);
        return;
    }
    if state.page == Page::Shell {
        // The QA shell shows all three whatever the mode says.
        let shell = app.global::<Shell>();
        let hidden =
            !(shell.get_side_hidden() && shell.get_insp_hidden() && shell.get_strip_hidden());
        shell.set_side_hidden(hidden);
        shell.set_insp_hidden(hidden);
        shell.set_strip_hidden(hidden);
        return;
    }
    let (vw, vh) = window_box(app);
    let mut stored = state.prefs.layout(state.mode);
    stored.side_w = state.prefs.side_width().or(stored.side_w);
    let resolved = resolve_layout(state.mode, vw, vh, &stored);
    let out = toggle_all(state.mode, &resolved, state.away.as_deref());
    state.away = out.away;
    commit_patch(state, out.patch);
    apply_layout(app, state);
}

// ── The window's hotkeys ───────────────────────────────────────────

/// Whether a sheet, a modal prompt/confirm, What's new or a text field owns
/// the keyboard right now. The window's root scope must not take the keys
/// while one does, or the top layer stops hearing Escape and the field
/// stops taking letters.
fn keys_held(app: &App) -> bool {
    app.global::<Keys>().get_typing() || sheet_up(app)
}

/// A sheet, a modal prompt or confirm, or What's new stands over the page.
fn sheet_up(app: &App) -> bool {
    !app.global::<Shell>().get_sheet().is_empty()
        || app.get_confirm_open()
        || app.get_prompt_open()
        || app.global::<WhatsNewState>().get_open()
}

/// One of the pages' own menus is open: it has the keys until it closes.
fn menu_up(app: &App) -> bool {
    !app.global::<ReviewTopState>().get_open_menu().is_empty()
        || app.global::<LibraryState>().get_menu_for() != -1
}

/// The window's first hand-over of the keys, once it is up. A confirm already
/// open here was raised before the window showed its first frame (a
/// `--state confirm` snapshot), so its sheet's `changed visible` had no change
/// to see and its own scope never took the keys: Escape was swallowed by the
/// runtime. Give the sheet them back; the root scope still stands down under
/// it. With nothing holding them, the root scope takes them, as it always
/// has. A prompt is left to its field, which owns the keys itself.
fn take_startup_keys(app: &App) {
    if app.get_confirm_open() {
        app.invoke_retake_modal_keys();
    } else if !keys_held(app) {
        app.invoke_take_hotkeys();
    }
}

/// Wire the root `FocusScope` (`ui/app.slint`) to [`hotkeys`]: ask the table
/// what the key means and perform the answer. The scope only sends a key that
/// no page or sheet took; this is React's `useHotkeys` and nothing else.
fn install_hotkeys(app: &App, shell: Rc<RefCell<ShellState>>) {
    let weak = app.as_weak();
    app.on_hotkey(move |text, control, shift, alt, repeat| {
        let Some(app) = weak.upgrade() else {
            return;
        };
        let backtab: SharedString = slint::platform::Key::Backtab.into();
        let key = hotkeys::key_name(&text);
        let press = hotkeys::Press {
            key: &key,
            control,
            meta: false,
            shift: shift || text == backtab,
            alt,
            repeat,
        };
        let typing = app.global::<Keys>().get_typing();
        let page = app.global::<AppState>().get_page();
        let view = app.global::<Shell>().get_review_view();
        let scope = hotkeys::Scope {
            page: page.as_str(),
            view: view.as_str(),
            // The prompt and confirm dialogs are sheets too, and the topmost:
            // the decision keys stand down while one is up, not only while a
            // shell sheet is.
            sheet_open: sheet_up(&app),
            typing,
            // A chrome control presses itself on Enter and Space before the
            // key ever reaches the root scope, as `ownsActivationKeys` says.
            chrome: false,
        };
        let Some(action) = hotkeys::action(&press, &scope) else {
            return;
        };
        app.global::<Shell>().set_key_taken(true);
        match action {
            // No `shell` borrow is held across Slint `invoke_*` callbacks or
            // sheet/page transitions, so re-entrant handlers cannot panic.
            hotkeys::Action::OpenImport => open_sheet(&app, "import"),
            hotkeys::Action::SelectAll => app.global::<GridState>().invoke_select_all(),
            hotkeys::Action::CloseOverlays => close_overlays(&app, &shell),
            hotkeys::Action::ToggleHelp => toggle_shortcuts(&app),
            hotkeys::Action::StepSize(delta) => step_size(&app, &shell, &page, &view, delta),
            hotkeys::Action::TogglePanel(panel) => {
                let mut state = shell.borrow_mut();
                toggle_one_panel(&app, &mut state, panel);
            }
            hotkeys::Action::ToggleAllPanels => {
                let mut state = shell.borrow_mut();
                toggle_every_panel(&app, &mut state);
            }
            // The cursor keys step from Review's selected frame, on whichever
            // surface shows: the same moves the grids' own scopes make. With
            // Shift they pick along the way, where photos can be picked.
            hotkeys::Action::StepFrame { delta, repeat } => {
                let verb = match (shift, repeat) {
                    (true, _) => "extend-frame",
                    (_, true) => "step-frame-held",
                    _ => "step-frame",
                };
                app.global::<Shell>().invoke_hotkey(verb.into(), delta);
            }
            hotkeys::Action::StepRow(delta) => {
                let verb = if shift { "extend-row" } else { "step-row" };
                app.global::<Shell>().invoke_hotkey(verb.into(), delta);
            }
            hotkeys::Action::Jump(end) => {
                let verb = if shift { "extend-jump" } else { "jump" };
                app.global::<Shell>().invoke_hotkey(verb.into(), end as i32);
            }
            hotkeys::Action::Page(dir) => {
                let verb = if shift { "extend-page" } else { "page" };
                app.global::<Shell>().invoke_hotkey(verb.into(), dir);
            }
            hotkeys::Action::Mark(mark) => apply_mark(&app, mark),
            hotkeys::Action::ToggleSelection => {
                app.global::<GridState>().invoke_toggle_selecting();
            }
            hotkeys::Action::Enter => {
                app.global::<Shell>().invoke_hotkey("enter".into(), 0);
            }
            hotkeys::Action::OpenViewer => open_viewer(&app, &shell),
            hotkeys::Action::SetView(chosen) => set_review_view(&app, &shell, chosen),
            hotkeys::Action::Loupe(key) => {
                let loupe = app.global::<LoupeState>();
                match key {
                    hotkeys::LoupeKey::Boxes => loupe.invoke_toggle_boxes(),
                }
            }
            // The Review surface's own verbs: forwarded with the row's name and
            // argument, for the screen that owns the frames.
            hotkeys::Action::NextBurst(delta) => {
                app.global::<Shell>()
                    .invoke_hotkey("next-burst".into(), delta);
            }
            hotkeys::Action::NextUndecided => {
                app.global::<Shell>()
                    .invoke_hotkey("next-undecided".into(), 0);
            }
            hotkeys::Action::Undo => {
                app.global::<Shell>().invoke_hotkey("undo".into(), 0);
            }
            hotkeys::Action::Redo => {
                app.global::<Shell>().invoke_hotkey("redo".into(), 0);
            }
        }
    });
    take_startup_keys(app);

    let weak = app.as_weak();
    app.global::<ChromeKeys>()
        .on_forward_key(move |text, control, shift, alt, repeat| {
            let Some(app) = weak.upgrade() else {
                return false;
            };
            let escape: SharedString = slint::platform::Key::Escape.into();
            if keys_held(&app) && text != escape {
                return false;
            }
            app.global::<Shell>().set_key_taken(false);
            app.invoke_hotkey(text, control, shift, alt, repeat);
            let taken = app.global::<Shell>().get_key_taken();
            app.global::<Shell>().set_key_taken(false);
            taken
        });

    // A sheet holding the keyboard asks for `?` (`ChromeKeys`): the same
    // toggle the root scope's own `?` row performs, so the shortcuts sheet
    // closes on `?` while it (or any sheet) is up instead of swallowing it.
    let weak = app.as_weak();
    app.global::<ChromeKeys>().on_toggle_help(move || {
        if let Some(app) = weak.upgrade() {
            toggle_shortcuts(&app);
        }
    });
    // A sheet or a menu went down: its scope went with it, so the keys go back
    // to the page or every one of its keys stays dead.
    let weak = app.as_weak();
    app.global::<ChromeKeys>().on_give_back(move || {
        if let Some(app) = weak.upgrade() {
            if !keys_held(&app) {
                app.invoke_take_hotkeys();
            }
        }
    });
    // A control on a page with a wall was clicked. A text field left by the
    // click lets the keys go before its focus does.
    let weak = app.as_weak();
    app.global::<ChromeKeys>().on_to_wall(move || {
        let Some(app) = weak.upgrade() else {
            return false;
        };
        let page = app.global::<AppState>().get_page();
        let wall = hotkeys::is_review(&page) || hotkeys::is_library(&page);
        if !wall || sheet_up(&app) || menu_up(&app) {
            return false;
        }
        app.global::<Keys>().set_typing(false);
        app.invoke_take_hotkeys();
        true
    });
    // The sheets without a state global of their own (shortcuts, the two
    // confirms, the prompt) step through the window.
    let weak = app.as_weak();
    app.on_sheet_stepped(move |dir| {
        if let Some(app) = weak.upgrade() {
            dispatch_tab(&app, dir);
        }
    });
}

/// Escape: the topmost layer first (a modal prompt or confirm, then a
/// sheet), then the loupe/compare back to the grid. The shell state is
/// borrowed only for the view fallback, after every closing path has run:
/// those paths' dialog answers and the What's new close borrow it too, so
/// holding it across them would panic.
fn close_overlays(app: &App, shell: &Rc<RefCell<ShellState>>) {
    if app.get_prompt_open() {
        dialogs::dismiss_prompt(app);
        return;
    }
    if app.get_confirm_open() {
        dialogs::dismiss_confirm(app);
        return;
    }
    let open_sheet =
        !app.global::<Shell>().get_sheet().is_empty() || app.global::<WhatsNewState>().get_open();
    if open_sheet {
        close_sheets(app);
        return;
    }
    if app.global::<AppState>().get_page() == "library"
        && app.global::<LibraryState>().get_menu_for() != -1
    {
        app.global::<LibraryState>().set_menu_for(-1);
        return;
    }
    if app.global::<Shell>().get_review_view() == "grid"
        && !app.global::<ReviewTopState>().get_open_menu().is_empty()
    {
        app.global::<ReviewTopState>().set_open_menu("".into());
        app.invoke_take_hotkeys();
        return;
    }
    if app.global::<Shell>().get_activity_open() {
        app.global::<Shell>().set_activity_open(false);
        return;
    }
    // A sidebar slid out over the page lies on top of it.
    let panes = app.global::<Shell>();
    if panes.get_floating() && panes.get_side_live() && panes.get_side_out() {
        panes.set_side_out(false);
        return;
    }
    // Photos picked on the grid: letting them go comes before leaving it.
    let body = app.global::<ReviewBodyState>();
    if hotkeys::is_review(&app.global::<AppState>().get_page())
        && app.global::<Shell>().get_review_view() == "grid"
        && (body.get_picking() || body.get_picked_count() > 0)
    {
        body.invoke_bulk("clear-selection".into());
        return;
    }
    enum CloseAction {
        Grid,
        StackEscape,
        Details,
        Back(Page, Vec<Page>),
        None,
    }
    let action = {
        let mut state = shell.borrow_mut();
        if state.page == Page::Review
            && (state.view != "grid" || app.global::<Shell>().get_review_view() != "grid")
        {
            CloseAction::Grid
        } else if state.page == Page::Review
            && app.global::<ReviewBodyState>().get_stacked()
            && app.global::<StacksState>().get_strip().row_count() > 0
        {
            CloseAction::StackEscape
        } else if panes.get_floating() && panes.get_insp_live() && panes.get_insp_out() {
            CloseAction::Details
        } else if let Some(previous) = state
            .back
            .pop()
            .or_else(|| (state.page != Page::Library).then_some(Page::Library))
        {
            // Do not put the page we just left back on the back stack.
            let history = std::mem::take(&mut state.back);
            CloseAction::Back(previous, history)
        } else {
            CloseAction::None
        }
    };
    match action {
        CloseAction::Grid => {
            set_review_view(app, shell, hotkeys::View::Grid);
            app.invoke_take_hotkeys();
        }
        CloseAction::StackEscape => {
            app.global::<StacksState>().invoke_escape();
        }
        CloseAction::Details => panes.set_insp_out(false),
        CloseAction::Back(previous, history) => {
            set_page(app, shell, previous);
            shell.borrow_mut().back = history;
        }
        CloseAction::None => {}
    }
}

/// One step of a sheet's focus ring: send the Tab (or Shift+Tab) the ring
/// asked for, from the head or the tail. The sheet hosts that bind
/// `stepped` with nothing (the kit gallery) still get the walk.
pub(crate) fn dispatch_tab(app: &App, dir: i32) {
    let text: SharedString = if dir < 0 {
        slint::platform::Key::Backtab.into()
    } else {
        slint::platform::Key::Tab.into()
    };
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
}

/// `?`: the shortcuts sheet, or away if it is already up.
fn toggle_shortcuts(app: &App) {
    if app.global::<Shell>().get_sheet_shortcuts() {
        close_sheets(app);
    } else {
        open_sheet(app, "shortcuts");
    }
}

/// `+`, `=`, `-`, `_`: the album grid on Library, the burst grid in Review,
/// stored like the size slider's own steps (`conrod.cell.<kind>`) and
/// published to the page that draws the grid, so the press is visible and
/// not only remembered.
fn step_size(app: &App, shell: &Rc<RefCell<ShellState>>, page: &str, view: &str, delta: i32) {
    let library = hotkeys::is_library(page);
    let kind = if library {
        "albums"
    } else if hotkeys::is_review(page) && view == "grid" {
        "bursts"
    } else {
        return;
    };
    let index = {
        let mut state = shell.borrow_mut();
        let width = conrod_view::layout::step_cell(kind, state.prefs.cell(kind), delta as f64);
        state.prefs.set_cell(kind, width);
        conrod_view::layout::cell_index(kind, width)
    };
    if library {
        app.global::<LibraryState>()
            .invoke_cell_changed(index as f32);
    } else {
        let ui = app.global::<ReviewTopState>();
        ui.set_cell(index as f32);
        ui.invoke_cell_changed(index as i32);
        ui.invoke_filters_changed(
            ui.get_search(),
            ui.get_group(),
            ui.get_order(),
            index as i32,
        );
    }
}

/// P, X and Delete: the focused frame's mark. On Review the body answers
/// for its current frame — the flat row or the visible stack's frame — as
/// one undoable decision with the auto-advance; the flat grid's own mark
/// would act on its hidden row while the stacks show. Elsewhere (the grid
/// demo) the grid answers keep and cull itself; the stars and the stack
/// action go to the Review surface.
fn apply_mark(app: &App, mark: hotkeys::Mark) {
    if let hotkeys::Mark::Keep | hotkeys::Mark::Cull = mark {
        if hotkeys::is_review(&app.global::<AppState>().get_page()) {
            let name = if matches!(mark, hotkeys::Mark::Keep) {
                "keep"
            } else {
                "cull"
            };
            app.global::<Shell>().invoke_hotkey(name.into(), 0);
            return;
        }
        let grid = app.global::<GridState>();
        let row = grid.get_selected();
        if row < 0 {
            return;
        }
        match mark {
            hotkeys::Mark::Keep => grid.invoke_frame_kept(row),
            _ => grid.invoke_frame_culled(row),
        }
        return;
    }
    let (name, arg) = match mark {
        hotkeys::Mark::Stars(stars) => ("stars", stars),
        hotkeys::Mark::Clear => ("clear", 0),
        hotkeys::Mark::KeepStack => ("stack-keep", 0),
        hotkeys::Mark::CullStack => ("stack-cull", 0),
        hotkeys::Mark::Keep | hotkeys::Mark::Cull => return,
    };
    app.global::<Shell>().invoke_hotkey(name.into(), arg);
}

/// `G`/`E`/`C` and Space: React's Review view switch, with the layout mode
/// that follows it.
fn set_review_view(app: &App, shell: &Rc<RefCell<ShellState>>, chosen: hotkeys::View) {
    let view = chosen.id();
    {
        let mut state = shell.borrow_mut();
        if state.page != Page::Review {
            return;
        }
        if state.view == view && app.global::<Shell>().get_review_view() == view {
            return;
        }
        app.global::<ReviewTopState>().set_open_menu("".into());
        state.view = view;
        state.mode = layout_mode(state.page.id(), view);
        app.global::<Shell>().set_review_view(view.into());
        // The toolbar's View menu reads the same word, so it cannot lag the
        // segmented control (or G/E/C) behind.
        app.global::<ReviewTopState>().set_view(view.into());
        // The loupe's Grid pill shows whenever the loupe is the open view.
        app.global::<LoupeState>().set_closable(view == "loupe");
    }
    // The loupe and compare paint the album's frames, not the demo's burst:
    // a key (E/C) switches the view without a publish in between.
    if view != "grid" {
        screens::review::viewers_shown(app);
    }
    // Back on the grid, the grid's cursor returns to the committed frame:
    // the grid element is rebuilt by the switch and must not resurrect the
    // row it held before the viewer was opened (R1).
    if view == "grid" {
        screens::loupe_ctl::left(app);
        screens::review::grid_shown(app);
    }
    {
        let mut state = shell.borrow_mut();
        apply_layout(app, &mut state);
    }
    app.invoke_take_hotkeys();
}

/// Space: the loupe over the grid, when the grid is what shows.
fn open_viewer(app: &App, shell: &Rc<RefCell<ShellState>>) {
    let should_open = {
        let state = shell.borrow();
        state.page == Page::Review && state.view == "grid"
    };
    if should_open {
        set_review_view(app, shell, hotkeys::View::Loupe);
    }
}

/// One release note as the sheet draws it.
fn entry_row(entry: RawEntry) -> WhatsNewEntry {
    WhatsNewEntry {
        version: entry.version.into(),
        date: conrod_view::whats_new::format_date(Some(&entry.date))
            .unwrap_or_default()
            .into(),
        highlights: entry.highlights.into(),
        points: model(entry.points.into_iter().map(SharedString::from).collect()),
        sections: model(
            entry
                .sections
                .into_iter()
                .map(|section| WhatsNewSection {
                    title: section.title.into(),
                    items: model(section.items.into_iter().map(SharedString::from).collect()),
                })
                .collect(),
        ),
    }
}

/// One release in `data/whats-new.json`, the file the release script writes
/// (`scripts/release-notes.py`); it is embedded at compile time.
fn whats_new_entries() -> Vec<RawEntry> {
    serde_json::from_str::<Vec<RawEntry>>(include_str!("../data/whats-new.json"))
        .unwrap_or_default()
}

#[derive(Debug, Clone, Deserialize)]
struct RawSection {
    title: String,
    #[serde(default)]
    items: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawEntry {
    version: String,
    #[serde(default)]
    date: String,
    #[serde(default)]
    highlights: String,
    #[serde(default)]
    points: Vec<String>,
    #[serde(default)]
    sections: Vec<RawSection>,
}

/// What the command line asks for.
///
/// The flags mirror Phase 1 §1A item 3 and greycard's capture set, so the
/// snapshot runs every lane writes look the same.
#[derive(Debug, Default)]
struct Cli {
    mock: bool,
    /// `--mock` album size; L26's mock engine reads it.
    frames: Option<usize>,
    page: String,
    /// `--tab`: which section of the page opens (Settings).
    tab: Option<String>,
    /// `--set key=value`: override a mock settings value before the page is
    /// built (a snapshot aid; `--mock` only).
    set: Vec<String>,
    /// Whether `--page` was given: with none, start-up lands the window.
    page_given: bool,
    state: Option<String>,
    theme: Option<String>,
    snapshot: Option<PathBuf>,
    window_size: Option<(f32, f32)>,
    /// The loupe demo's zoom: `fit`, `1:1`, `2:1`, or a scale number.
    zoom: Option<String>,
    press: Option<String>,
    keys: Option<String>,
    sheet: Option<String>,
    /// The wizard screen `--page wizard` opens on.
    step: Option<usize>,
    /// Hold the file-drop overlay open for a snapshot.
    drop_overlay: bool,
    help: bool,
}

impl Cli {
    fn parse() -> Result<Cli, String> {
        let mut cli = Cli {
            page: "splash".into(),
            ..Cli::default()
        };
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            let mut value = |what: &str| -> Result<String, String> {
                args.next().ok_or_else(|| format!("{what} needs a value"))
            };
            match arg.as_str() {
                "--mock" => cli.mock = true,
                "--dev" => {
                    // `settings::dev_mode` reads the argument itself.
                }
                "--frames" => {
                    let text = value("--frames")?;
                    cli.frames = Some(
                        text.parse()
                            .map_err(|error| format!("--frames {text}: {error}"))?,
                    );
                }
                "--page" => {
                    cli.page = value("--page")?;
                    cli.page_given = true;
                }
                "--tab" => cli.tab = Some(value("--tab")?),
                "--set" => cli.set.push(value("--set")?),
                "--state" => cli.state = Some(value("--state")?),
                "--theme" => cli.theme = Some(value("--theme")?),
                "--snapshot" => cli.snapshot = Some(PathBuf::from(value("--snapshot")?)),
                "--window-size" | "--size" => {
                    let text = value(arg.as_str())?;
                    cli.window_size = Some(parse_size(&text)?);
                }
                "--press" => cli.press = Some(value("--press")?),
                "--keys" => cli.keys = Some(value("--keys")?),
                "--sheet" => cli.sheet = Some(value("--sheet")?),
                "--step" => {
                    let text = value("--step")?;
                    cli.step = Some(
                        text.parse()
                            .map_err(|error| format!("--step {text}: {error}"))?,
                    );
                }
                "--zoom" => cli.zoom = Some(value("--zoom")?),
                "--drop-overlay" => cli.drop_overlay = true,
                "--help" | "-h" => cli.help = true,
                other => return Err(format!("unknown argument {other}\n{}", usage())),
            }
        }
        if cli.help {
            println!("{}", usage());
            std::process::exit(0);
        }
        Ok(cli)
    }
}

fn usage() -> &'static str {
    "usage: Conrod [options]

  --mock                 open on a scratch library, empty until L26's mock engine
  --frames N             the mock album's frame count (L26)
  --dev                  the isolated development instance (~/.conrod-dev, [DEV] title)
  --page NAME            the page to open: splash, shell, library, review, loupe,
                         scan, known, benchmark, settings, kit,
                         grid-demo, stacks-demo, loupe-demo,
                         ai-settings, import, detections, wizard
                         (default: start-up lands on library, or the wizard)
  --tab NAME             the section a page opens on (Settings)
  --set KEY=VALUE        override a mock settings value (a snapshot aid)
  --state NAME           open a page in this state (screens from L11)
  --theme NAME           charcoal, grey or light
  --window-size WxH      open at this logical size, e.g. 1440x920 (--size works too)
  --snapshot FILE        write a PNG once the window is idle, then quit
  --sheet NAME           open a sheet before the snapshot (sheets from L13)
  --step N               the wizard screen to open on, 0 to 4 (L53a)
  --zoom NAME            the loupe demo's zoom: fit, 1:1, 2:1, or a number
  --press KEY            press a key before the snapshot
  --keys \"...\"           send these keys before the snapshot
  --drop-overlay         hold the file-drop overlay open for the snapshot"
}

/// `WxH` in logical pixels, each 200 to 16384.
fn parse_size(text: &str) -> Result<(f32, f32), String> {
    let (width, height) = text
        .split_once(['x', 'X'])
        .ok_or_else(|| format!("--window-size {text}: want WxH, such as 1440x920"))?;
    let read = |part: &str| -> Result<f32, String> {
        let value: f32 = part
            .trim()
            .parse()
            .map_err(|error| format!("--window-size {part}: {error}"))?;
        if !(200.0..=16384.0).contains(&value) {
            return Err(format!("--window-size {value} is outside 200 to 16384"));
        }
        Ok(value)
    };
    Ok((read(width)?, read(height)?))
}

// ── L36a joins ─────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{EngineApi, Snapshots};
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize, SharedString};

    /// The event loop may be tried again at most twice, and only within a
    /// minute of its first failure.
    #[test]
    fn the_loop_retry_is_bounded_in_count_and_time() {
        let first = Instant::now();
        assert!(should_retry(0, first, first));
        assert!(should_retry(1, first, first + Duration::from_secs(59)));
        assert!(!should_retry(2, first, first + Duration::from_secs(1)));
        assert!(!should_retry(1, first, first + Duration::from_secs(61)));
    }

    fn shell_window() -> App {
        let app = testing::window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        let prefs = Prefs::load(
            std::env::temp_dir().join(format!("conrod-l36a-{}.json", std::process::id())),
        );
        let state = Rc::new(RefCell::new(ShellState::new(
            Page::Library,
            "grid",
            false,
            false,
            prefs,
        )));
        install_shell(&app, state);
        dialogs::install(&app);
        settle(&app);
        app
    }

    fn settle(app: &App) {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
    }

    fn click_label(app: &App, label: &str) {
        settle(app);
        let found = i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label)
            .next()
            .unwrap_or_else(|| panic!("no control named {label}"));
        click_element(app, &found);
    }

    fn click_element(app: &App, found: &i_slint_backend_testing::ElementHandle) {
        let (at, size) = (found.absolute_position(), found.size());
        let position = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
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
        settle(app);
    }

    fn press_key(app: &App, key: Key) {
        let text: SharedString = key.into();
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
        settle(app);
    }

    /// Whether a control with `label` is drawn, after a settle.
    fn shown(app: &App, label: &str) -> bool {
        settle(app);
        i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label)
            .next()
            .is_some()
    }

    /// An engine whose `jobs` answer the test can change between reads:
    /// the sidebar list must follow it, not the first answer.
    struct FakeJobs {
        jobs: std::sync::Mutex<Vec<serde_json::Value>>,
        /// Held-read delay for the async dispatch regression.
        delay: std::sync::Mutex<Option<std::time::Duration>>,
        calls: std::sync::atomic::AtomicUsize,
    }

    impl EngineApi for FakeJobs {
        fn call(
            &self,
            action: &str,
            _args: serde_json::Value,
        ) -> anyhow::Result<serde_json::Value> {
            Ok(match action {
                "jobs" => {
                    // Capture the answer first, then count and hold: seeing
                    // `calls >= 1` proves this read holds the old answer.
                    let jobs = serde_json::Value::Array(
                        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).clone(),
                    );
                    self.calls
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if let Some(delay) = *self.delay.lock().unwrap_or_else(|e| e.into_inner()) {
                        std::thread::sleep(delay);
                    }
                    jobs
                }
                _ => serde_json::json!({}),
            })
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
        fn review(&self, _job: i64) -> anyhow::Result<conrod_view::review_types::ReviewPayload> {
            Ok(conrod_view::review_types::ReviewPayload::default())
        }
        fn snapshots(&self) -> Snapshots {
            Snapshots::default()
        }
    }

    /// The journey engine: two albums, so a Library card for either can open
    /// its Review. Album 2 (the Library fixture's Island Classic) is frames
    /// 41..47 in three bursts, album 1 (Challenge Bathurst) is frames 51..53
    /// in two, so a viewer fed from anywhere else (the demo burst is 1000+)
    /// cannot pass by accident. Every `review` call's album is recorded.
    struct JourneyEngine {
        albums: std::sync::Mutex<Vec<i64>>,
    }

    fn journey_frame(id: i64, burst: i64) -> conrod_view::types::Frame {
        conrod_view::types::Frame {
            id,
            path: format!("/photos/journey/IMG_{id:04}.CR3"),
            status: "done".into(),
            width: Some(6000),
            height: Some(4000),
            rating: Some(0.9),
            burst_key: Some(burst),
            ..conrod_view::types::Frame::default()
        }
    }

    /// The payload of the album a Library card opens in the journey test.
    fn journey_payload(album: i64) -> conrod_view::review_types::ReviewPayload {
        let frames = match album {
            1 => vec![
                journey_frame(51, 1),
                journey_frame(52, 1),
                journey_frame(53, 2),
            ],
            2 => vec![
                journey_frame(41, 1),
                journey_frame(42, 1),
                journey_frame(43, 1),
                journey_frame(44, 2),
                journey_frame(45, 2),
                journey_frame(46, 2),
                journey_frame(47, 7),
            ],
            _ => Vec::new(),
        };
        conrod_view::review_types::ReviewPayload {
            frames,
            detections: Vec::new(),
            taste_head: false,
            newest_after_id: 0,
            dealer_checklist: None,
            dealer_car_info: None,
            workflow: None,
        }
    }

    impl JourneyEngine {
        fn new() -> Arc<Self> {
            Arc::new(JourneyEngine {
                albums: std::sync::Mutex::new(Vec::new()),
            })
        }

        fn reviewed(&self) -> Vec<i64> {
            self.albums
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        }
    }

    impl EngineApi for JourneyEngine {
        fn call(
            &self,
            action: &str,
            _args: serde_json::Value,
        ) -> anyhow::Result<serde_json::Value> {
            // The toolbar and the Library's fresh routing read this list; the
            // first row is the album Review installs over (2). Album 4 is an
            // empty, done album, so a card for it still opens Review.
            Ok(match action {
                "jobs" => serde_json::json!([
                    job_json(2, "Island Classic", "done", 7, 2.0),
                    job_json(1, "Challenge Bathurst", "done", 3, 1.0),
                    job_json(4, "Summer Twilight Meet", "done", 0, 0.0),
                ]),
                "bootstrap" => serde_json::json!({
                    "settings": { "scan_profile": "motorsport" }
                }),
                _ => serde_json::json!({}),
            })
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
        fn review(&self, job: i64) -> anyhow::Result<conrod_view::review_types::ReviewPayload> {
            self.albums
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(job);
            Ok(journey_payload(job))
        }
        fn snapshots(&self) -> Snapshots {
            Snapshots::default()
        }
    }

    fn job_json(id: i64, label: &str, status: &str, total: i64, created: f64) -> serde_json::Value {
        serde_json::json!({
            "id": id, "label": label, "root": "/photos/x", "status": status,
            "total": total, "done": total, "created_at": created,
        })
    }

    fn shell_with_jobs(
        jobs: Vec<serde_json::Value>,
    ) -> (App, Rc<RefCell<ShellState>>, Arc<FakeJobs>) {
        let app = testing::window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        let prefs = Prefs::load(
            std::env::temp_dir().join(format!("conrod-l36a-{}.json", std::process::id())),
        );
        let fake = Arc::new(FakeJobs {
            jobs: std::sync::Mutex::new(jobs),
            delay: std::sync::Mutex::new(None),
            calls: std::sync::atomic::AtomicUsize::new(0),
        });
        let mut state = ShellState::new(Page::Library, "grid", false, false, prefs);
        state.engine = Some(fake.clone());
        let state = Rc::new(RefCell::new(state));
        install_shell(&app, state.clone());
        dialogs::install(&app);
        settle(&app);
        (app, state, fake)
    }

    #[test]
    fn changing_page_takes_down_an_open_tooltip() {
        let app = shell_window();
        app.global::<Tips>()
            .invoke_show("#24 · 8 photos".into(), 400.0, 300.0, 90.0, 60.0);
        settle(&app);
        assert_eq!(
            app.global::<Tips>().get_text(),
            "#24 · 8 photos",
            "the tip is up"
        );
        app.global::<AppState>().set_page("settings".into());
        settle(&app);
        assert_eq!(
            app.global::<Tips>().get_text(),
            "",
            "leaving the page took the tip down"
        );
        app.global::<Tips>()
            .invoke_show("again".into(), 400.0, 300.0, 90.0, 60.0);
        app.global::<Shell>().set_review_view("loupe".into());
        settle(&app);
        assert_eq!(app.global::<Tips>().get_text(), "", "so did a view change");
    }

    #[test]
    fn a_library_card_click_navigates_to_review() {
        let app = shell_window();
        let _ctl = screens::library::install(&app, None, None, true);
        // The fixture's done album opens its Review (`openJobPage`).
        click_label(&app, "Island Classic");
        assert_eq!(app.global::<AppState>().get_page(), "review");
        assert_eq!(app.global::<Shell>().get_job(), 2);
    }

    #[test]
    fn a_stopped_album_with_frames_opens_review_from_its_card() {
        // The engine says album 2 is stopped but has read 2141 frames; the
        // demo wall's card for it must open Review, where the frames are,
        // not the idle Scan screen. The explicit Resume scan action still
        // goes to Scan.
        let (app, _, _) =
            shell_with_jobs(vec![job_json(2, "Island Classic", "stopped", 2141, 1.0)]);
        let _ctl = screens::library::install(&app, None, None, true);
        click_label(&app, "Island Classic");
        assert_eq!(app.global::<AppState>().get_page(), "review");
        assert_eq!(app.global::<Shell>().get_job(), 2);
    }

    #[test]
    fn a_confirm_raised_before_the_window_shows_still_answers_escape() {
        // `--state confirm` raises the sheet during install, before
        // `App::show()`: the sheet's `changed visible` saw no change, so its
        // key scope never took the keys, and Escape was swallowed instead of
        // cancelling the forget. The window's hand-over gives it the keys.
        testing::backend();
        let app = App::new().expect("the window builds");
        dialogs::install(&app);
        app.global::<AppState>().set_page("library".into());
        let _ctl = screens::library::install(&app, Some("confirm"), None, true);
        app.show().expect("the window shows");
        take_startup_keys(&app);
        assert!(shown(&app, "Forget this album?"), "the sheet is up");
        press_key(&app, Key::Escape);
        assert!(
            !shown(&app, "Forget this album?"),
            "Escape puts the sheet down"
        );
        assert_eq!(app.global::<LibraryState>().get_menu_for(), -1);
    }

    /// L82 journey: Library card (real pointer input) -> Review grid ->
    /// Loupe (stepped to its second frame) -> back to the grid,
    /// a Library card for another album through the same open path, then a
    /// done but empty album. The toolbar, crumb and every Review surface must
    /// follow each switch, the old album's selection, undo history and feed
    /// must not survive, and the viewer may never show the demo burst. It
    /// rides this harness rather than a second one.
    #[test]
    fn library_to_review_to_loupe_to_grid_keeps_one_album_and_frame() {
        let app = shell_window();
        // Live viewer, installed empty exactly as a live run installs it.
        let _loupe = screens::loupe_ctl::install(&app, None, None, false);
        let loupe = app.global::<LoupeState>();
        assert_eq!(
            loupe.get_frames().row_count(),
            0,
            "a live loupe starts empty: no demo burst"
        );

        let engine = JourneyEngine::new();
        let engine_api: Arc<dyn EngineApi> = engine.clone();
        // The live order: toolbar (names the first job), then the pane, then
        // the body that owns `review-entered` and hands switches back to the
        // bar.
        screens::review_top::install(&app, Some(engine_api.clone()), None);
        // Same install order as the live shell: the pane takes
        // `review-entered` first, then the Review body replaces it, so the
        // body owns the callback and the pane rides its publish.
        let _insp = screens::inspector::install_over(
            &app,
            serde_json::json!({ "id": 2, "label": "Island Classic", "status": "done" }),
            serde_json::json!({}),
            journey_payload(2),
            Some(engine_api.clone()),
            None,
            false,
        );
        let review = screens::review::install_for_test(&app, engine_api, 2);
        let _library = screens::library::install(&app, None, None, true);
        settle(&app);

        let strip_ids = |loupe: &LoupeState| -> Vec<i64> {
            (0..loupe.get_frames().row_count())
                .filter_map(|at| loupe.get_frames().row_data(at))
                .map(|frame| frame.id as i64)
                .collect()
        };
        let assert_album_frames = |strip: &[i64]| {
            assert_eq!(
                strip,
                [41, 42, 43, 44, 45, 46, 47],
                "the strip walks album 2 only"
            );
        };

        // Library -> Review: a real pointer press on the Island Classic card.
        click_label(&app, "Island Classic");
        assert_eq!(app.global::<AppState>().get_page(), "review");
        assert_eq!(app.global::<Shell>().get_job(), 2);
        assert_eq!(app.global::<LibraryState>().get_last_action(), "open:2");
        let body = app.global::<ReviewBodyState>();
        assert_eq!(
            body.get_frame_name(),
            "IMG_0041.CR3",
            "the grid's first frame"
        );
        assert_eq!(app.global::<Shell>().get_review_view(), "grid");
        assert_eq!(
            app.global::<ReviewTopState>().get_album(),
            "Island Classic",
            "the toolbar names the album Review shows"
        );
        assert_album_frames(&strip_ids(&loupe));

        // Review -> Loupe through the shell's view switch, then one step
        // in the loupe: the strip, the loupe and the decide strip follow.
        app.global::<Shell>().invoke_set_review_view("loupe".into());
        settle(&app);
        assert_eq!(app.global::<Shell>().get_review_view(), "loupe");
        assert_eq!(app.global::<Shell>().get_job(), 2, "the loupe is album 2");
        assert_eq!(loupe.get_caption(), "IMG_0041.CR3");
        assert_eq!(loupe.get_selected(), 0);
        assert_eq!(body.get_frame_name(), "IMG_0041.CR3");
        loupe.invoke_step_frame(1);
        settle(&app);
        assert_eq!(
            loupe.get_caption(),
            "IMG_0042.CR3",
            "the loupe stepped to frame 42"
        );
        assert_eq!(loupe.get_selected(), 1);
        assert_eq!(
            body.get_frame_name(),
            "IMG_0042.CR3",
            "the strip followed the loupe"
        );
        assert_album_frames(&strip_ids(&loupe));

        // Loupe -> grid through the same switch: back on the grid, the
        // cursor is still frame 42 of album 2, and no surface ever showed
        // a demo frame.
        app.global::<Shell>().invoke_set_review_view("grid".into());
        settle(&app);
        assert_eq!(app.global::<AppState>().get_page(), "review");
        assert_eq!(app.global::<Shell>().get_review_view(), "grid");
        assert_eq!(
            app.global::<Shell>().get_job(),
            2,
            "the grid is album 2 again"
        );
        assert_eq!(
            body.get_frame_name(),
            "IMG_0042.CR3",
            "the grid kept frame 42"
        );
        assert_album_frames(&strip_ids(&loupe));
        let reviewed = engine.reviewed();
        assert!(
            !reviewed.is_empty(),
            "Review read its album from the engine"
        );
        assert!(
            reviewed.iter().all(|album| *album == 2),
            "every Review read was album 2: {reviewed:?}"
        );

        // Library -> another album through the real `open_job` ->
        // `review_entered` path: the body, both viewers and the pane move to
        // album 1, and none of album 2's selection, undo history or feed
        // survives.
        let ui = app.global::<InspectorState>();
        // The file's name is the title when no car was read, else the line
        // under it: either way the pane names the frame once.
        assert!(
            ui.get_title().as_str().contains("IMG_0042.CR3")
                || ui.get_file_line().as_str().contains("IMG_0042.CR3"),
            "the pane still names album 2's frame: {} / {}",
            ui.get_title().as_str(),
            ui.get_file_line().as_str()
        );
        // Back to Library through the shell, then the other album's card: a
        // real pointer press whose click runs `open_job` -> `review_entered`.
        app.global::<Shell>().invoke_set_page("library".into());
        settle(&app);
        assert_eq!(app.global::<AppState>().get_page(), "library");
        click_label(&app, "Challenge Bathurst");
        assert_eq!(app.global::<AppState>().get_page(), "review");
        assert_eq!(app.global::<Shell>().get_job(), 1, "album 1 is open");
        assert_eq!(app.global::<LibraryState>().get_last_action(), "open:1");
        assert_eq!(
            body.get_frame_name(),
            "IMG_0051.CR3",
            "album 1's first frame"
        );
        assert_eq!(loupe.get_caption(), "IMG_0051.CR3", "the loupe followed");
        assert_eq!(
            strip_ids(&loupe),
            [51, 52, 53],
            "the strip walks album 1 only"
        );
        assert!(
            ui.get_title().as_str().contains("IMG_0051.CR3")
                || ui.get_file_line().as_str().contains("IMG_0051.CR3"),
            "the pane followed the album: {} / {}",
            ui.get_title().as_str(),
            ui.get_file_line().as_str()
        );
        assert_eq!(
            app.global::<ReviewTopState>().get_album(),
            "Challenge Bathurst",
            "the toolbar followed the switch"
        );
        assert_eq!(
            app.get_crumbs()
                .row_data(1)
                .map(|crumb| crumb.label.to_string()),
            Some("Challenge Bathurst".to_string()),
            "the title bar's album crumb followed too"
        );
        let (album, selected, past, future, picked, picking) = review.album_state();
        assert_eq!(album, 1);
        assert_eq!(selected, Some(51));
        assert_eq!(
            (past, future, picked),
            (0, 0, 0),
            "album 2's history is gone"
        );
        assert!(!picking, "album 2's multi-select is gone");

        // A done but empty album: Review opens it, the bar names it, and no
        // surface keeps the previous album's frame or history.
        app.global::<Shell>().invoke_set_page("library".into());
        settle(&app);
        click_label(&app, "Summer Twilight Meet");
        assert_eq!(app.global::<Shell>().get_job(), 4, "album 4 is open");
        assert_eq!(
            app.global::<ReviewTopState>().get_album(),
            "Summer Twilight Meet",
            "the toolbar names the empty album"
        );
        assert!(!body.get_has_frame(), "no frame on show");
        assert_eq!(body.get_frame_name(), "", "the strip is empty");
        assert_eq!(
            loupe.get_frames().row_count(),
            0,
            "the loupe dropped album 1's strip"
        );
        assert_eq!(loupe.get_caption(), "", "the loupe has no frame");
        let (album, selected, past, future, picked, _) = review.album_state();
        assert_eq!(album, 4);
        assert_eq!(selected, None, "the empty album has no cursor");
        assert_eq!((past, future, picked), (0, 0, 0));

        let reviewed = engine.reviewed();
        assert!(
            reviewed.contains(&1),
            "the switch read album 1: {reviewed:?}"
        );
        assert_eq!(
            reviewed.last().copied(),
            Some(4),
            "the last read was the empty album: {reviewed:?}"
        );
    }

    #[test]
    fn the_shells_import_photos_button_raises_the_import_sheet() {
        let app = shell_window();
        screens::import::install(&app, None, false, None);
        assert!(!app.global::<ImportState>().get_open());
        // The Library's own button has the same name.
        let row =
            i_slint_backend_testing::ElementHandle::find_by_element_type_name(&app, "SideRow")
                .find(|row| row.accessible_label().as_deref() == Some("Import photos"))
                .expect("the sidebar's import row");
        click_element(&app, &row);
        assert!(app.global::<Shell>().get_sheet_import());
        assert!(app.global::<ImportState>().get_open());
    }

    #[test]
    fn a_folder_drop_opens_the_import_sheet_on_its_folder() {
        let app = shell_window();
        screens::import::install(&app, None, false, None);
        screens::import::drop_folder(&app, "/shoots/day");
        let import = app.global::<ImportState>();
        assert!(import.get_open());
        assert!(app.global::<Shell>().get_sheet_import());
        assert_eq!(import.get_folder(), "/shoots/day");
        assert_eq!(import.get_album(), "day");
    }

    #[test]
    fn notes_land_in_the_shells_toast_host() {
        let app = shell_window();
        toast(&app, "Album renamed.", false);
        let notes = app.global::<Shell>().get_toasts();
        assert_eq!(notes.row_count(), 1);
        assert_eq!(
            notes.row_data(0).map(|note| note.text.to_string()),
            Some("Album renamed.".into())
        );
        assert!(
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(
                &app,
                "Album renamed."
            )
            .count()
                > 0,
            "the shell host draws the note"
        );
    }

    #[test]
    fn the_sidebar_albums_are_reread_not_a_start_up_snapshot() {
        let (app, state, fake) = shell_with_jobs(vec![
            job_json(1, "One", "done", 10, 1.0),
            job_json(2, "Two", "done", 20, 2.0),
        ]);
        refresh_albums(&app, &mut state.borrow_mut(), false);
        let labels = |app: &App| {
            app.global::<Shell>()
                .get_albums()
                .iter()
                .map(|album| album.label.to_string())
                .collect::<Vec<_>>()
        };
        // The periodic read runs on the worker now: drain it on this thread
        // until it lands.
        let deadline = Instant::now() + Duration::from_secs(2);
        while labels(&app) != ["Two", "One"] {
            refresh_albums(&app, &mut state.borrow_mut(), false);
            assert!(Instant::now() < deadline, "the worker read never landed");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(labels(&app), ["Two", "One"], "newest first");
        // Renamed, rescanned, forgotten, and a new album arrives.
        *fake.jobs.lock().unwrap_or_else(|e| e.into_inner()) = vec![
            job_json(2, "Two renamed", "scanning", 25, 2.0),
            job_json(3, "Three", "queued", 5, 3.0),
        ];
        // The tick's throttle holds the fresh read back for a beat...
        refresh_albums(&app, &mut state.borrow_mut(), false);
        assert_eq!(labels(&app), ["Two", "One"]);
        // ...but opening an album forces it, and routes on the fresh
        // status: "scanning" goes to Scan, not the stale "done" to Review.
        app.global::<Shell>().invoke_open_job(2);
        assert_eq!(labels(&app), ["Three", "Two renamed"]);
        assert_eq!(app.global::<Shell>().get_album_count(), 2);
        assert_eq!(app.global::<AppState>().get_page(), "scan");
    }

    /// A held periodic read must not hold the tick, and a forced routing
    /// read during it must still route on fresh rows — then the late held
    /// reply must not revert them.
    #[test]
    fn a_forced_open_routes_fresh_while_a_periodic_read_is_held() {
        let (app, state, fake) = shell_with_jobs(vec![job_json(2, "Two", "done", 20, 2.0)]);
        *fake.delay.lock().unwrap_or_else(|e| e.into_inner()) = Some(Duration::from_millis(300));
        let labels = |app: &App| {
            app.global::<Shell>()
                .get_albums()
                .iter()
                .map(|album| album.label.to_string())
                .collect::<Vec<_>>()
        };

        let at = Instant::now();
        refresh_albums(&app, &mut state.borrow_mut(), false);
        assert!(
            at.elapsed() < Duration::from_millis(150),
            "the periodic tick queues the read, it does not wait for it"
        );
        // Handshake: the worker has captured the old ("done") answer.
        let deadline = Instant::now() + Duration::from_secs(2);
        while fake.calls.load(std::sync::atomic::Ordering::Relaxed) < 1 {
            assert!(Instant::now() < deadline, "the worker never started");
            std::thread::sleep(Duration::from_millis(5));
        }

        // The album starts scanning under the held read. Opening it forces
        // a synchronous fresh read and must route to Scan on the new status.
        *fake.jobs.lock().unwrap_or_else(|e| e.into_inner()) =
            vec![job_json(2, "Two", "scanning", 25, 2.0)];
        app.global::<Shell>().invoke_open_job(2);
        assert_eq!(
            app.global::<AppState>().get_page(),
            "scan",
            "forced routing reads the fresh status, not the held read's"
        );

        // Release and drain the held reply: its generation was invalidated
        // by the forced read, so it drops without reverting rows or page.
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            refresh_albums(&app, &mut state.borrow_mut(), false);
            if !state.borrow().albums_inflight {
                break;
            }
            assert!(Instant::now() < deadline, "the held reply never drained");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(labels(&app), ["Two"]);
        assert_eq!(app.global::<AppState>().get_page(), "scan");
        assert!(
            fake.calls.load(std::sync::atomic::Ordering::Relaxed) >= 2,
            "the forced read reached the engine"
        );
    }

    #[test]
    fn a_rescanned_done_album_is_locked_opens_scan_and_has_no_review() {
        let (app, state, _fake) = shell_with_jobs(vec![job_json(2, "Two", "done", 20, 2.0)]);
        // The engine's row still says "done": a rescan is an operation.
        let status = app.global::<Status>();
        status.set_operations(slint::ModelRc::new(slint::VecModel::from(vec![
            "Rescanning:2".into(),
        ])));
        app.global::<Shell>().invoke_open_job(2);
        assert_eq!(app.global::<AppState>().get_page(), "scan");
        assert_eq!(app.global::<Shell>().get_job(), 2);
        let album = app
            .global::<Shell>()
            .get_albums()
            .iter()
            .find(|row| row.id == 2)
            .expect("the album is in the sidebar");
        assert_eq!(album.status, "running");
        assert!(album.locked);
        set_page(&app, &state, Page::Review);
        assert_eq!(
            app.global::<AppState>().get_page(),
            "scan",
            "no Review while locked"
        );

        // Done: the same album opens its Review again.
        status.set_operations(slint::ModelRc::new(slint::VecModel::from(Vec::<
            slint::SharedString,
        >::new())));
        app.global::<Shell>().invoke_open_job(2);
        assert_eq!(app.global::<AppState>().get_page(), "review");
    }

    #[test]
    fn a_toast_dismissal_names_the_toast_not_its_place() {
        let app = shell_window();
        toast(&app, "First", false);
        toast(&app, "Second", false);
        toast(&app, "Third", false);
        toast(&app, "Fourth", false);
        let shell = app.global::<Shell>();
        let texts = |shell: &Shell| {
            shell
                .get_toasts()
                .iter()
                .map(|note| note.text.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(texts(&shell), ["Second", "Third", "Fourth"]);
        let second = shell.get_toasts().iter().next().unwrap();
        let (second_id, second_text) = (second.id, second.text.to_string());
        assert!(second_id > 0);
        shell.invoke_dismiss_toast(second_id);
        settle(&app);
        assert_eq!(texts(&shell), ["Third", "Fourth"]);
        assert_ne!(texts(&shell)[0], second_text);
        // An unknown id dismisses nothing.
        shell.invoke_dismiss_toast(999);
        settle(&app);
        assert_eq!(texts(&shell).len(), 2);
    }

    #[test]
    fn the_view_segmented_switches_through_the_shell_and_g_lives_after() {
        let (app, state, _) = shell_with_jobs(vec![]);
        set_page(&app, &state, Page::Review);
        app.global::<Shell>().invoke_set_review_view("loupe".into());
        settle(&app);
        assert_eq!(app.global::<Shell>().get_review_view(), "loupe");
        assert_eq!(
            app.global::<ReviewTopState>().get_view(),
            "loupe",
            "the toolbar reads the same word"
        );
        assert_eq!(state.borrow().mode, LayoutMode::Loupe);
        assert!(app.global::<Shell>().get_strip_live());
        // G after the segmented pick: the old route left the layout mode
        // on Grid, so this press was dead. Now it returns to the grid.
        set_review_view(&app, &state, hotkeys::View::Grid);
        assert_eq!(app.global::<Shell>().get_review_view(), "grid");
        assert_eq!(app.global::<ReviewTopState>().get_view(), "grid");
        assert_eq!(state.borrow().mode, LayoutMode::Grid);
        let window = include_str!("../ui/app.slint");
        assert!(
            window.contains("current <=> Shell.review-view"),
            "the segmented control binds the shell's view"
        );
        assert!(window.contains("Shell.set-review-view(option)"));
    }

    #[test]
    fn review_loupe_has_one_filmstrip_hide_state() {
        let (app, state, _) = shell_with_jobs(vec![]);
        set_page(&app, &state, Page::Review);
        set_review_view(&app, &state, hotkeys::View::Loupe);
        sync_loupe_strip(&app, &mut state.borrow_mut());
        let loupe = app.global::<LoupeState>();
        let shell = app.global::<Shell>();
        assert!(shell.get_strip_live());
        assert!(!shell.get_strip_hidden());
        assert!(!loupe.get_strip_hidden());
        // The loupe's own collapse is the shell's strip toggle.
        loupe.invoke_strip_collapse();
        settle(&app);
        assert!(shell.get_strip_hidden(), "F6's panel hid");
        assert!(loupe.get_strip_hidden(), "and the loupe followed");
        // F6 brings both back.
        toggle_one_panel(&app, &mut state.borrow_mut(), Panel::Strip);
        settle(&app);
        assert!(!shell.get_strip_hidden());
        assert!(!loupe.get_strip_hidden());
        // A loupe-side change (the demo wiring's handler) is pushed back
        // into the shell by the tick's sync, stored layout included.
        loupe.set_strip_hidden(true);
        sync_loupe_strip(&app, &mut state.borrow_mut());
        assert!(shell.get_strip_hidden());
        let window = include_str!("../ui/app.slint");
        assert!(
            !window.contains("FilmstripRegion"),
            "the loupe's strip is the only one"
        );
    }

    #[test]
    fn the_sidebar_footer_stays_pinned_at_900x620() {
        let app = testing::window();
        app.window().set_size(LogicalSize::new(900.0, 620.0));
        let prefs = Prefs::load(
            std::env::temp_dir().join(format!("conrod-l36a-{}.json", std::process::id())),
        );
        let state = Rc::new(RefCell::new(ShellState::new(
            Page::Library,
            "grid",
            false,
            false,
            prefs,
        )));
        install_shell(&app, state);
        dialogs::install(&app);
        let rows: Vec<AlbumRow> = (0..40)
            .map(|i| AlbumRow {
                id: i,
                label: format!("Album {i}").into(),
                total: 10,
                total_label: "10".into(),
                note: "10".into(),
                status: "done".into(),
                ..Default::default()
            })
            .collect();
        app.global::<Shell>().set_albums(model(rows));
        settle(&app);
        for label in ["Import photos", "Settings", "Shortcuts"] {
            let found =
                i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, label)
                    .next()
                    .unwrap_or_else(|| panic!("no control named {label}"));
            let (at, size) = (found.absolute_position(), found.size());
            assert!(
                at.y >= 0.0 && at.y + size.height <= 620.0,
                "{label} pinned inside the window: y={} h={}",
                at.y,
                size.height
            );
        }
        // The list's head is there (the fortieth row sits in the scrolled
        // content below the fold, outside the test tree's viewport).
        assert!(
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Album 0")
                .count()
                > 0
        );
    }

    #[test]
    fn a_fold_answers_enter_and_a_new_page_takes_the_keys_from_the_sidebar() {
        let app = shell_window();
        let shell = app.global::<Shell>();
        shell.invoke_set_page("settings".into());
        settle(&app);
        // The Albums fold, on a page with no wall to give the keys to: click
        // focuses and folds, Enter folds back.
        assert!(!shell.get_albums_folded());
        click_label(&app, "Albums");
        assert!(shell.get_albums_folded());
        press_key(&app, Key::Return);
        assert!(!shell.get_albums_folded(), "Enter reached the focused fold");
        // A footer row pressed on the way out does not keep the keys: back on
        // Library, Enter is the albums' own.
        shell.invoke_set_page("library".into());
        settle(&app);
        click_label(&app, "Settings");
        assert_eq!(app.global::<AppState>().get_page(), "settings");
        shell.invoke_set_page("library".into());
        settle(&app);
        press_key(&app, Key::Return);
        assert_eq!(
            app.global::<AppState>().get_page(),
            "library",
            "Enter did not go back to Settings"
        );
        // The title bar's status button opens the activity panel, which
        // takes the keys: Escape puts it away.
        shell.invoke_set_page("library".into());
        settle(&app);
        click_label(&app, &shell.get_activity_label());
        assert!(shell.get_activity_open());
        press_key(&app, Key::Escape);
        assert!(!shell.get_activity_open());
    }

    #[test]
    fn titlebar_crumb_and_theme_toggle_answer_enter() {
        let app = shell_window();
        let shell = app.global::<Shell>();
        shell.invoke_set_page("review".into());
        settle(&app);
        assert_eq!(app.global::<AppState>().get_page(), "review");
        // Tab reaches the first crumb link (the title strip is first in
        // the tree); Enter follows it back to Library.
        press_key(&app, Key::Tab);
        settle(&app);
        press_key(&app, Key::Return);
        assert_eq!(app.global::<AppState>().get_page(), "library");
        // The theme toggle likewise. Its real handler is chrome.rs's,
        // not installed here; count the asks instead.
        let asks = Rc::new(std::cell::Cell::new(0));
        {
            let asks = asks.clone();
            app.on_theme_toggled(move || asks.set(asks.get() + 1));
        }
        let theme = app.global::<Theme>();
        let label = if theme.get_light() {
            "Switch to the dark theme"
        } else {
            "Switch to the light theme"
        };
        click_label(&app, label);
        assert_eq!(asks.get(), 1, "the click asked once");
        press_key(&app, Key::Return);
        assert_eq!(asks.get(), 2, "Enter reached the focused toggle");
    }

    #[test]
    fn leaving_library_closes_an_open_album_menu() {
        let app = shell_window();
        let _ctl = screens::library::install(&app, None, None, true);
        app.global::<LibraryState>().set_menu_for(3);
        app.global::<Shell>().invoke_set_page("settings".into());
        settle(&app);
        assert_eq!(app.global::<LibraryState>().get_menu_for(), -1);
    }

    #[test]
    fn progress_fills_start_at_the_left() {
        // Slint centres a rect with no x; both fills name x: 0 (the
        // snapshots show the bars growing from the left edge).
        let splash = include_str!("../ui/panel/splash.slint");
        let library = include_str!("../ui/panel/library.slint");
        for (name, text) in [("splash", splash), ("library", library)] {
            assert!(
                text.contains("Slint centres a rectangle with no x"),
                "{name} names the centred-fill trap at its bar"
            );
            assert!(text.contains("x: 0;"), "{name} pins its fill to the left");
        }
    }

    /// In a window under 1600 px, opening an album folded the list away.
    #[test]
    fn opening_an_album_leaves_the_album_list_open() {
        let app = shell_window();
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 900.0));
        let shell = app.global::<Shell>();
        for page in ["library", "review", "scan", "settings"] {
            shell.invoke_set_page(page.into());
            settle(&app);
            assert!(!shell.get_albums_folded(), "{page} keeps the albums");
        }
    }

    #[test]
    fn sidebar_rows_put_their_count_at_the_right_edge() {
        let app = shell_window();
        app.global::<Shell>().set_albums(model(vec![AlbumRow {
            id: 1,
            label: "Bathurst".into(),
            total: 1284,
            total_label: "1,284".into(),
            note: "1,284".into(),
            status: "done".into(),
            ..Default::default()
        }]));
        settle(&app);
        // The row's label stretches and the reading sits at the row's inner
        // right edge (232 px: a 248 px pane, its 8 px padding either side).
        // With `alignment: start` on the row, every count crowded the label
        // and the notes did not share one right edge (L74).
        let notes: Vec<_> =
            i_slint_backend_testing::ElementHandle::find_by_element_id(&app, "SideRow::note-words")
                .collect();
        assert!(!notes.is_empty(), "the rows draw their readings");
        let right = |note: &i_slint_backend_testing::ElementHandle| {
            note.absolute_position().x + note.size().width
        };
        let edge = right(&notes[0]);
        for note in &notes {
            assert!(
                (right(note) - edge).abs() < 0.5,
                "every reading ends on one edge: {edge} vs {}",
                right(note)
            );
            assert!(
                note.absolute_position().x > 180.0,
                "the reading is at the row's right, not after its label: x {}",
                note.absolute_position().x
            );
        }
        // The sidebar's pane keeps a gutter clear for its scroll bar, so the
        // rows end before the bar's track: the inner right is the pane's
        // viewport (not the whole pane) less the row's own 8 px.
        let first = notes[0].absolute_position();
        let viewport =
            i_slint_backend_testing::ElementHandle::find_by_element_id(&app, "ScrollPane::flick")
                .find(|flick| {
                    let at = flick.absolute_position();
                    first.x >= at.x
                        && first.x <= at.x + flick.size().width
                        && first.y >= at.y
                        && first.y <= at.y + flick.size().height
                })
                .expect("the notes sit in a scroll pane");
        let viewport_right = viewport.absolute_position().x + viewport.size().width;
        assert!(
            (edge - (viewport_right - 8.0)).abs() <= 1.0,
            "the edge is the viewport's inner right: {edge} in a viewport ending at {viewport_right}"
        );
        assert!(
            viewport_right <= 248.0 - 8.0,
            "the viewport leaves room for the bar: it ends at {viewport_right}"
        );
    }

    #[test]
    fn the_activity_block_is_a_named_button_that_opens_its_panel() {
        let app = shell_window();
        let shell = app.global::<Shell>();
        shell.set_activity_label("Bathurst".into());
        shell.set_activity_step("Scanning · 52%".into());
        settle(&app);
        let named =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Bathurst")
                .find(|element| {
                    element.accessible_role()
                        == Some(i_slint_backend_testing::AccessibleRole::Button)
                });
        assert!(
            named.is_some(),
            "the collapsed block is a button named by its health line"
        );
        assert!(!shell.get_activity_open());
        click_label(&app, "Bathurst");
        assert!(shell.get_activity_open(), "its main press opens the panel");
    }

    #[test]
    fn a_small_window_floats_the_side_panes_and_keeps_the_docked_choice() {
        let app = shell_window();
        let shell = app.global::<Shell>();
        shell.invoke_set_page("review".into());
        settle(&app);
        assert!(!shell.get_floating(), "1440 px seats both panes");
        let docked = (shell.get_side_hidden(), shell.get_insp_hidden());

        app.window().set_size(LogicalSize::new(900.0, 620.0));
        shell.set_window_width(900.0);
        settle(&app);
        assert!(shell.get_floating());
        assert!(
            !shell.get_side_out() && !shell.get_insp_out(),
            "both start tucked away"
        );
        shell.invoke_toggle_panel("side".into());
        assert!(shell.get_side_out());
        shell.invoke_toggle_panel("insp".into());
        assert!(
            !shell.get_side_out() && shell.get_insp_out(),
            "there is room for one of them"
        );
        shell.invoke_toggle_panel("insp".into());
        shell.set_window_width(1300.0);
        shell.invoke_toggle_panel("side".into());
        shell.invoke_toggle_panel("insp".into());
        assert!(
            shell.get_side_out() && shell.get_insp_out(),
            "a wider one has room for both"
        );
        shell.invoke_toggle_all();
        assert!(!shell.get_side_out() && !shell.get_insp_out());
        assert_eq!(
            (shell.get_side_hidden(), shell.get_insp_hidden()),
            docked,
            "floating never touches the docked choice"
        );
    }

    #[test]
    fn the_pane_arrow_shows_and_hides_the_pane() {
        let app = shell_window();
        let shell = app.global::<Shell>();
        assert!(!shell.get_side_hidden());
        // The arrow is drawn over the pane's drag edge: with the drag declared
        // last it took every press on the 16 px strip, so the arrow only ever
        // started a drag and F7 was the only way to put the pane away.
        click_label(&app, "Hide the sidebar");
        assert!(shell.get_side_hidden(), "the arrow put the sidebar away");
        click_label(&app, "Show the sidebar");
        assert!(!shell.get_side_hidden(), "and brought it back");
    }

    #[test]
    fn every_sheet_is_drawn_after_every_page_slot() {
        // Slint draws later siblings on top: a sheet slot before a page is
        // covered by it (the global-stats bug, L49b). The window's own
        // declaration order is the z-order contract the screenshots check.
        let window = include_str!("../ui/app.slint");
        let sheet_layer = window
            .find("// ── Sheets ─")
            .expect("the sheet layer is marked");
        for marker in [
            "// PAGE:library",
            "// PAGE:review",
            "// SUBVIEW:loupe",
            "// PAGE:scan",
            "// PAGE:known",
            "// PAGE:benchmark",
            "// PAGE:settings",
            "// PAGE:inspector",
            "// PAGE:detections",
            "// PAGE:stacks-demo",
            "KitPage {",
            "PhotoGrid {",
            "AiSettingsView {",
        ] {
            let at = window
                .find(marker)
                .unwrap_or_else(|| panic!("missing {marker}"));
            assert!(at < sheet_layer, "{marker} is drawn after the sheet layer");
        }
        for marker in [
            "// SHEET:import",
            "// SHEET:export",
            "// SHEET:shoot-settings",
            "// SHEET:shoot-stats",
            "// SHEET:global-stats",
            "// SHEET:identifications",
            "// SHEET:lightroom-import",
            "// SHEET:presets",
            "// SHEET:wizard",
            "// SHEET:whats-new",
            "// SHEET:shortcuts",
            "// SHEET:confirm",
        ] {
            let at = window
                .find(marker)
                .unwrap_or_else(|| panic!("missing {marker}"));
            assert!(at > sheet_layer, "{marker} is drawn before the sheet layer");
        }
        // One component per slot: no page is also mounted outside its slot.
        for component in [
            "LibraryPage {",
            "SettingsPage {",
            "LoupePage {",
            // Four spaces first: "LightroomImportSheet {" contains "ImportSheet {".
            "    ImportSheet {",
            "    GlobalStatsSheet {",
            "ScanPage {",
            "KnownPage {",
            "BenchmarkPage {",
            "DetectionsPage {",
        ] {
            assert_eq!(
                window.matches(component).count(),
                1,
                "{component} is mounted {n} times",
                n = window.matches(component).count()
            );
        }
    }

    #[test]
    fn wizard_decision_waits_for_the_loaded_profile() {
        let done = serde_json::json!({ "done": true });
        // Finished profile, no albums, What's New missing: stays closed.
        assert_eq!(wizard_decision(true, Some(&done), 0, None), Some(false));
        assert_eq!(wizard_decision(true, Some(&done), 0, Some("")), Some(false));
        // Not done (or no profile stored): opens.
        let undone = serde_json::json!({ "done": false });
        assert_eq!(wizard_decision(true, Some(&undone), 0, None), Some(true));
        assert_eq!(wizard_decision(true, None, 0, None), Some(true));
        // Before settings load (or the album count), no decision at all.
        assert_eq!(wizard_decision(false, Some(&done), 0, None), None);
        assert_eq!(wizard_decision(true, Some(&done), -1, None), None);
    }

    /// Item 5: Escape dismisses the first-run wizard for this session
    /// without saving completion, so `wizard_needed` stays true — but the
    /// auto-raise is spent by the first `land`, so the shell tick must not
    /// raise it again straight away. A manual launch sets the sheet slot
    /// directly and is unaffected.
    #[test]
    fn land_raises_the_first_run_wizard_only_once() {
        let app = testing::window();
        app.global::<Startup>().set_ready(true);
        let path =
            std::env::temp_dir().join(format!("conrod-wizard-land-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let prefs = Prefs::load(path);
        let mut state = ShellState::new(Page::Library, "grid", true, false, prefs);
        state.wizard_needed = Some(true);
        assert!(
            land(&app, &mut state, true),
            "first landing raises the wizard"
        );
        assert!(state.landed);
        assert!(
            state.prefs.get(WHATS_NEW_SEEN).is_some(),
            "raising it marks What's New seen, as before"
        );
        assert!(
            !land(&app, &mut state, true),
            "later ticks do not re-raise a dismissed wizard"
        );
        assert!(!land(&app, &mut state, true), "nor on any later tick");
    }

    #[test]
    fn shutdown_signal_flag_tracks_first_and_second_signal() {
        let flag = AtomicBool::new(false);
        assert!(
            !record_shutdown_signal(&flag),
            "first signal requests graceful shutdown without prior request"
        );
        assert!(flag.load(Ordering::Relaxed));
        assert!(
            record_shutdown_signal(&flag),
            "second signal observes shutdown was already requested"
        );
        assert!(flag.load(Ordering::Relaxed));
    }
}
