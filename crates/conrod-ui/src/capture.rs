// SPDX-License-Identifier: GPL-3.0-or-later
// Adapted from greycard crates/greycard-ui/src/capture.rs @0f3e037

//! `--snapshot`: the window as drawn, written as a PNG once it is idle.
//!
//! The rule is greycard's: wait until no image is being decoded
//! ([`crate::images::PENDING`]) and two frames have gone by with nothing
//! redrawn, then take the window's own pixels. A run that never settles still
//! writes at 20 s so a broken screen reports rather than hangs.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use slint::ComponentHandle;

use crate::App;

/// Frames drawn, counted from winit's redraw requests.
pub static RENDERED: AtomicUsize = AtomicUsize::new(0);

/// Whether a capture failed; `main` turns this into a non-zero exit.
pub static FAILED: AtomicBool = AtomicBool::new(false);

/// Count the frames the backend draws, for the idle test.
pub fn install(app: &App) {
    use slint::winit_030::WinitWindowAccessor;
    app.window().on_winit_window_event(|_window, event| {
        use slint::winit_030::winit::event::WindowEvent;
        if matches!(event, WindowEvent::RedrawRequested) {
            RENDERED.fetch_add(1, Ordering::Relaxed);
        }
        slint::winit_030::EventResult::Propagate
    });
}

/// Write `path` once the window is idle, then end the run.
///
/// `keys` are sent first, one press and release every 200 ms, exactly as
/// greycard's `--keys` does: named keys (`down`, `enter`, `esc`, `f6` …) or
/// single characters. They run on the loop, so a key's handler sees the same
/// window a person would.
pub fn schedule(app: &App, path: std::path::PathBuf, keys: Vec<String>) -> slint::Timer {
    let weak = app.as_weak();
    let started = Instant::now();
    let mut last = 0usize;
    let mut idle = 0u32;
    let mut done = false;
    let mut keys: std::collections::VecDeque<String> = keys.into();
    let mut keys_sent_at: Option<Instant> = None;
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(50),
        move || {
            if done {
                return;
            }
            let Some(app) = weak.upgrade() else {
                done = true;
                let _ = slint::quit_event_loop();
                return;
            };
            // Keys first, a fifth of a second apart, so the last one's frame
            // has landed before the idle test starts.
            if !keys.is_empty() {
                if keys_sent_at.is_none_or(|at| at.elapsed() >= Duration::from_millis(200)) {
                    if let Some(key) = keys.pop_front() {
                        send_key(&app, &key);
                        keys_sent_at = Some(Instant::now());
                    }
                }
                return;
            }
            let rendered = RENDERED.load(Ordering::Relaxed);
            let pending = crate::images::PENDING.load(Ordering::Relaxed);
            if pending == 0 && rendered > 0 && rendered == last {
                idle += 1;
            } else {
                idle = 0;
            }
            last = rendered;
            if idle < 2 && started.elapsed() < Duration::from_secs(20) {
                return;
            }
            done = true;
            match app.window().take_snapshot() {
                Ok(buffer) => write_png(&path, &buffer),
                Err(error) => {
                    eprintln!("Conrod: taking the snapshot: {error}");
                    FAILED.store(true, Ordering::Relaxed);
                }
            }
            let _ = slint::quit_event_loop();
        },
    );
    timer
}

/// One key as a press and a release at the window.
fn send_key(app: &App, key: &str) {
    use slint::platform::{Key, WindowEvent};
    let text: slint::SharedString = match key {
        "down" => Key::DownArrow.into(),
        "up" => Key::UpArrow.into(),
        "left" => Key::LeftArrow.into(),
        "right" => Key::RightArrow.into(),
        "home" => Key::Home.into(),
        "end" => Key::End.into(),
        "enter" => Key::Return.into(),
        "esc" => Key::Escape.into(),
        "tab" => Key::Tab.into(),
        "f6" => Key::F6.into(),
        "f7" => Key::F7.into(),
        "f8" => Key::F8.into(),
        "f11" => Key::F11.into(),
        other => other.into(),
    };
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

fn write_png(path: &Path, buffer: &slint::SharedPixelBuffer<slint::Rgba8Pixel>) {
    if let Some(parent) = path.parent() {
        if let Err(error) = std::fs::create_dir_all(parent) {
            eprintln!("Conrod: creating {}: {error}", parent.display());
            FAILED.store(true, Ordering::Relaxed);
            return;
        }
    }
    match image::save_buffer(
        path,
        buffer.as_bytes(),
        buffer.width(),
        buffer.height(),
        image::ColorType::Rgba8,
    ) {
        Ok(()) => println!("snapshot: {}", path.display()),
        Err(error) => {
            eprintln!("Conrod: writing {}: {error}", path.display());
            FAILED.store(true, Ordering::Relaxed);
        }
    }
}
