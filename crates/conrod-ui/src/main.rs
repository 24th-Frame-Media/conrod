//! Conrod's native window.
//!
//! Start-up order, copied from `crates/conrod-app/src/main.rs` where it still
//! matters: one instance per data folder, the command line, a window with the
//! canvas colour before anything can flash, then the engine on a thread feeding
//! the splash, the 250 ms pump, and the event loop. The splash stays until a
//! real page exists (L11 onwards).

#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

slint::include_modules!();

mod bridge;
mod capture;
mod color;
mod images;
mod models;
mod screens;
#[path = "shell/chrome.rs"]
mod chrome;
#[cfg(test)]
mod testing;
mod update;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use conrod_engine::commands::Command;
use conrod_engine::desktop::Desktop;
use slint::ComponentHandle;

use bridge::pump::{apply_startup, Pump};
use bridge::real::Real;
use bridge::EngineApi;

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
    let cli = Cli::parse()?;

    // The isolated development instance, exactly as `conrod-app` resolved it:
    // `--dev` / `CONROD_DEV=1` moves every data path under `~/.conrod-dev`.
    let dev = conrod_core::settings::dev_mode();
    // `--mock` runs the real engine on a scratch library until the mock engine
    // (L26) lands, so the window opens on empty data instead of the user's.
    if cli.mock && std::env::var_os("CONROD_HOME").is_none() {
        let root = std::env::temp_dir().join("conrod-mock");
        // SAFETY: no other thread is running yet to read the environment.
        unsafe { std::env::set_var("CONROD_HOME", &root) };
    }
    let root = conrod_core::settings::data_root();
    let _claim = claim(&root)?;

    let app = App::new().map_err(|error| format!("building the window: {error}"))?;
    {
        let state = app.global::<AppState>();
        state.set_page(cli.page.clone().into());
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

    // The theme and the kit gallery's sample data. `--theme` names one of the
    // three palettes; anything else stays Charcoal. `--state` opens an overlay
    // over the gallery for a snapshot (`sheet`, `confirm`, `toast`).
    let theme = match cli.theme.as_deref() {
        Some("grey") => "grey",
        Some("light") => "light",
        _ => "charcoal",
    };
    app.global::<Theme>().set_name(theme.into());
    screens::kit::install(&app, cli.state.as_deref());
    // Settings starts from the mock engine's own map on a `--mock` run, so a
    // snapshot is whole before the engine thread answers; a real run adopts
    // the engine's settings once it is open.
    let seed = if cli.mock {
        Some(bridge::mock::mock_settings())
    } else {
        None
    };
    let settings = screens::settings::install(&app, cli.tab.as_deref(), seed, exec.clone());
    screens::scan::install(&app, cli.state.as_deref());

    // Frames drawn, for the snapshot's idle test.
    capture::install(&app);

    app.show()
        .map_err(|error| format!("showing the window: {error}"))?;
    // The title strip's drag, the resize border, the window buttons, the
    // breadcrumbs and the theme toggle. After `show` so the winit window exists
    // and the first maximize state is the real one.
    chrome::install(&app);

    // What the engine thread leaves for the window: the latest start-up step,
    // a failure, and the engine itself once it is open.
    let startup_slot: Arc<Mutex<Option<serde_json::Value>>> = Arc::new(Mutex::new(None));
    let error_slot: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let engine_slot: Arc<Mutex<Option<Arc<dyn EngineApi>>>> = Arc::new(Mutex::new(None));
    // Only a real run has a `Desktop` to stop at exit; `--mock` has none.
    let desktop_slot: Arc<Mutex<Option<Arc<Desktop>>>> = Arc::new(Mutex::new(None));
    {
        let startup_slot = startup_slot.clone();
        let error_slot = error_slot.clone();
        let engine_slot = engine_slot.clone();
        let desktop_slot = desktop_slot.clone();
        let root = root.clone();
        // `--mock` opens the invented album instead of the database (L26).
        let mock = cli.mock;
        let mock_frames = cli.frames;
        let mock_page = cli.page.clone();
        std::thread::Builder::new()
            .name("conrod-engine-open".into())
            .spawn(move || {
                if mock {
                    *engine_slot.lock().unwrap_or_else(|e| e.into_inner()) =
                        Some(bridge::mock::Mock::new(mock_frames, &mock_page));
                    return;
                }
                match Desktop::open(root) {
                    Ok(desktop) => {
                        conrod_engine::lightroom::sync_on_start(&desktop);
                        conrod_engine::operations::enable_auto_apply();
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
                        *engine_slot.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some(Real::new(desktop.clone()));
                        *desktop_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(desktop);
                    }
                    Err(error) => {
                        *error_slot.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some(format!("Could not open your library: {error}"));
                    }
                }
            })
            .map_err(|error| format!("starting the engine thread: {error}"))?;
    }

    // The engine is open: start the pump once and keep it for the run's life.
    let pump: std::rc::Rc<std::cell::RefCell<Option<Pump>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));

    // The updater's entry points. The settings sheet that draws `UpdateState`
    // is L51's; this lane wires the launch check and the three calls it makes:
    // "Check now", "Install and restart", and the confirm sheet's yes. The
    // confirm one stops the scan or identify run on the engine's command pool
    // first, because the installer restarts the app.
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
                    exec.call(&app, "stop", serde_json::json!({}), |_, _| {});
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
            update::install::set_channel(channel);
            if let Some(app) = weak.upgrade() {
                app.global::<UpdateState>()
                    .set_channel(channel.word().into());
            }
        });
        let weak = app.as_weak();
        state.on_set_check_enabled(move |enabled| {
            update::install::set_enabled(enabled);
            if let Some(app) = weak.upgrade() {
                app.global::<UpdateState>().set_enabled(enabled);
            }
        });
    }

    // Once a day, off the start-up path: a signed update from the release's
    // manifest (Phase 8.4).
    update::launch_check(&app);

    let adopt = slint::Timer::default();
    let adopted = std::rc::Rc::new(std::cell::Cell::new(false));
    let grid_demo = cli.page == "grid-demo";
    {
        let adopted = adopted.clone();
        let weak = app.as_weak();
        let startup_slot = startup_slot.clone();
        let error_slot = error_slot.clone();
        let engine_slot = engine_slot.clone();
        let pump = pump.clone();
        let exec = exec.clone();
        let settings = settings.clone();
        adopt.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(50),
            move || {
                if adopted.get() {
                    return;
                }
                let Some(app) = weak.upgrade() else {
                    adopted.set(true);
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
                    adopted.set(true);
                }
                if pump.borrow().is_none() {
                    if let Some(engine) = engine_slot
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone()
                    {
                        *exec.borrow_mut() = Some(bridge::exec::Exec::new(engine.clone()));
                        *pump.borrow_mut() = Some(Pump::start(engine.clone(), &app));
                        if let Some(exec) = exec.borrow().as_ref() {
                            settings.load(&app, exec);
                        }
                        // The review grid's demo page: the mock album's
                        // frames over the sheet (`--page grid-demo`).
                        if grid_demo {
                            screens::grid_ctl::install(&app, Some(engine));
                        }
                        adopted.set(true);
                    }
                }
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
    let capture_timer = snapshot.map(|path| capture::schedule(&app, path, keys));

    // From L11 the screens read these; L10 accepts them now so capture scripts
    // keep the same shape between lanes.
    let _ = &cli.sheet;

    slint::run_event_loop().map_err(|error| format!("the event loop: {error}"))?;

    // Drop the pump before the engine, so no thread reads it mid-stop.
    drop(pump.borrow_mut().take());
    drop(exec.borrow_mut().take());
    drop(adopt);
    drop(capture_timer);

    let engine = engine_slot
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    drop(engine);
    let desktop = desktop_slot
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(desktop) = desktop {
        conrod_engine::builtin_vlm::service().shutdown();
        let _ = desktop.run(Command::Stop {});
    }
    if capture::FAILED.load(std::sync::atomic::Ordering::Relaxed) {
        return Err("the snapshot was not written".into());
    }
    Ok(())
}

/// One window per data directory, the rule `conrod-app` enforced through
/// Tauri's single-instance plugin: a run with its own `CONROD_HOME` (an
/// isolated library, a test, `--mock`) is a separate instance, and the dev
/// instance never hands its window to the release app. The lock lives in the
/// data root and is released when this process ends.
fn claim(root: &std::path::Path) -> Result<std::fs::File, String> {
    std::fs::create_dir_all(root)
        .map_err(|error| format!("creating {}: {error}", root.display()))?;
    let path = root.join("conrod-ui.lock");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&path)
        .map_err(|error| format!("opening {}: {error}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(_) => Err(format!(
            "another Conrod is already using {}",
            root.display()
        )),
    }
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
    state: Option<String>,
    theme: Option<String>,
    snapshot: Option<PathBuf>,
    window_size: Option<(f32, f32)>,
    press: Option<String>,
    keys: Option<String>,
    sheet: Option<String>,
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
                "--page" => cli.page = value("--page")?,
                "--tab" => cli.tab = Some(value("--tab")?),
                "--state" => cli.state = Some(value("--state")?),
                "--theme" => cli.theme = Some(value("--theme")?),
                "--snapshot" => cli.snapshot = Some(PathBuf::from(value("--snapshot")?)),
                "--window-size" | "--size" => {
                    let text = value("--window-size")?;
                    cli.window_size = Some(parse_size(&text)?);
                }
                "--press" => cli.press = Some(value("--press")?),
                "--keys" => cli.keys = Some(value("--keys")?),
                "--sheet" => cli.sheet = Some(value("--sheet")?),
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
  --page NAME            the page to open (default: splash)
  --tab NAME             the section a page opens on (Settings)
  --state NAME           open a page in this state (screens from L11)
  --theme NAME           charcoal, grey or light (theme from L11)
  --window-size WxH      open at this logical size, e.g. 1440x920
  --size WxH             the same as --window-size
  --snapshot FILE        write a PNG once the window is idle, then quit
  --sheet NAME           open a sheet before the snapshot (sheets from L13)
  --press KEY            press a key before the snapshot
  --keys \"...\"           send these keys before the snapshot"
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
