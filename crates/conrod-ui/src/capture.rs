// SPDX-License-Identifier: AGPL-3.0-or-later
// Adapted from greycard crates/greycard-ui/src/capture.rs @0f3e037

//! `--snapshot`: the window as drawn, written as a PNG once it is idle.
//!
//! The rule follows greycard's: wait until no image is being decoded
//! ([`crate::images::PENDING`]) and two frames have gone by with nothing
//! redrawn, then take the window's own pixels. A screen that keeps animating
//! on purpose (a visible spinner) never stops redrawing, so once nothing has
//! been pending for [`SETTLE`] the window is taken as it is - greycard waits
//! for the work to be quiet and then a fixed moment, never for the frames to
//! stop. A run that never settles still writes at 20 s so a broken screen
//! reports rather than hangs.
//!
//! The frame count comes through [`crate::window_events`]: Slint keeps one
//! winit event filter per window, and the chrome wants the same events.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use slint::ComponentHandle;

use crate::App;

/// Frames drawn, counted from winit's redraw requests.
pub static RENDERED: AtomicUsize = AtomicUsize::new(0);

/// Whether a capture failed; `main` turns this into a non-zero exit.
pub static FAILED: AtomicBool = AtomicBool::new(false);

/// How long nothing may be pending before a still-animating window is taken
/// as it is: twice the longest fade the window runs (200 ms) with room to
/// spare, so a one-shot transition has finished drawing.
const SETTLE: Duration = Duration::from_millis(800);

/// How long a snapshot run waits for start-up to hand over before it
/// reports failure instead of hanging: the same bound the idle test
/// has always had.
const STARTUP_TIMEOUT: Duration = Duration::from_secs(20);

/// Count the frames the backend draws, for the idle test.
pub fn install(app: &App) {
    crate::window_events::on_window_event(app, |_window, event| {
        use slint::winit_030::winit::event::WindowEvent;
        if matches!(event, WindowEvent::RedrawRequested) {
            RENDERED.fetch_add(1, Ordering::Relaxed);
        }
    });
}

/// The start-up hand-over a snapshot run's scripted steps wait on, handed
/// over by `main` when it schedules the capture: whether the engine and
/// the controllers that ride on it have been adopted, and whether
/// start-up failed instead. A run whose page is a self-contained demo
/// (`needs_engine == false`: the loupe/compare demos, the splash, the
/// shell/kit gallery) passes `false` and neither waits on the engine nor
/// fails with it; every other run waits for adoption and reports a
/// failed start-up at once rather than hanging.
pub struct Gate {
    adopted: Rc<Cell<bool>>,
    failed: Rc<Cell<bool>>,
    needs_engine: bool,
}

impl Gate {
    pub fn new(adopted: Rc<Cell<bool>>, failed: Rc<Cell<bool>>, needs_engine: bool) -> Gate {
        Gate {
            adopted,
            failed,
            needs_engine,
        }
    }

    fn readiness(&self, layout_ready: bool, focus_ready: bool) -> Readiness {
        gate_readiness(
            self.needs_engine,
            self.adopted.get(),
            self.failed.get(),
            layout_ready,
            focus_ready,
        )
    }
}

/// What the gate says about sending the next scripted step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Readiness {
    /// Start-up has not handed over yet: send nothing this tick.
    Pending,
    /// Adopted (or a no-engine demo), laid out, and able to take keys.
    Ready,
    /// The engine never started: report it, bounded, and send nothing.
    Failed,
}

fn gate_readiness(
    needs_engine: bool,
    adopted: bool,
    failed: bool,
    layout_ready: bool,
    focus_ready: bool,
) -> Readiness {
    if needs_engine && failed {
        return Readiness::Failed;
    }
    if needs_engine && !adopted {
        return Readiness::Pending;
    }
    if layout_ready && focus_ready {
        Readiness::Ready
    } else {
        Readiness::Pending
    }
}

/// Whether the window has a size and has drawn a frame: the layout the
/// scripted steps' coordinates and focus scopes are aimed at exists.
fn layout_ready(app: &App) -> bool {
    if RENDERED.load(Ordering::Relaxed) == 0 {
        return false;
    }
    let window = app.window();
    let size = window.size().to_logical(window.scale_factor());
    size.width > 0.0 && size.height > 0.0
}

/// Whether the surface the scripted steps are aimed at can take keys
/// yet. Only the Library wall has a readiness signal of its own: its
/// one-shot start-up grab (`screens/library.rs`'s `grab_keys_once`)
/// asks Slint for the wall's key scope once the albums are published,
/// and a `down` sent before that lands on the root scope and is lost.
/// The grab stands down while a sheet, a dialog or a text field owns
/// the keys, while a card menu is up, and while there are no albums to
/// focus; in those states there is no wall focus to wait for and the
/// steps belong to whatever surface owns the keys instead. Every other
/// page's controllers focus themselves at adoption, which the gate has
/// already waited for, so they are ready here.
fn focus_ready(app: &App) -> bool {
    if app.global::<crate::AppState>().get_page().as_str() != "library" {
        return true;
    }
    if library_keys_busy(app) {
        return true;
    }
    let state = app.global::<crate::LibraryState>();
    if !state.get_has_albums() || state.get_menu_for() != -1 {
        return true;
    }
    state.get_keys_grab() > 0 || state.get_focused_id() >= 0
}

/// Whether a sheet, a dialog or a text field owns the keys right now:
/// the library's own start-up grab stands down then, as in
/// `screens/library.rs`'s `keys_busy`.
fn library_keys_busy(app: &App) -> bool {
    app.global::<crate::Keys>().get_typing()
        || !app.global::<crate::Shell>().get_sheet().is_empty()
        || app.get_confirm_open()
        || app.get_prompt_open()
        || app.global::<crate::WhatsNewState>().get_open()
}

/// Write `path` once the window is idle, then end the run.
///
/// `keys` are sent first, one step every 200 ms, exactly as greycard's
/// `--keys` does. They run on the loop, so a step's handler sees the same
/// window a person would. Before the first step, the gate must say
/// start-up has handed over: the engine adopted and its controllers
/// installed, a first frame drawn at a real window size, and (on the
/// Library wall) the wall's one-shot key grab fired. A step sent ahead
/// of that lands on a surface that is not taking keys yet and is simply
/// lost, which is how `down enter` used to stay on Library. A failed
/// start-up, or a gate still pending after STARTUP_TIMEOUT, ends the
/// run as a failed capture instead of hanging. Each entry is one
/// whitespace-separated step:
///
/// - a plain key: a single character (`p`, `?`, `\`) or a name (`down`,
///   `enter`, `esc`, `tab`, `f6` …; also `arrowdown`, `escape`, `return`,
///   `space`, `delete`, `backspace`, `pageup`, `pagedown` and `f1`–`f12`.
///   Any other text stays the literal key text it always was, so an old
///   script's steps mean what they meant);
/// - a modified key: modifiers joined with `+` before the key, held round
///   the press and release — `ctrl+z`, `ctrl+shift+z`, `shift+tab`,
///   `cmd+i`, `alt+left`. Modifier names are `ctrl`/`control`, `shift`,
///   `alt` and `meta`/`cmd`/`command`/`super`, case-insensitive, as are
///   key names; a single character keeps its case. Meta folds into
///   Control where the window reads it, so `cmd+z` undoes like `ctrl+z`.
///   `shift+tab` is sent as Backtab, Slint's own spelling of the chord;
/// - a mouse step at logical window pixels: `move@x,y`, `click@x,y`
///   (left button; `rclick@` right, `mclick@` middle) and a drag
///   `drag@x1,y1>x2,y2` (also `rdrag@`/`mdrag@`), pressed at the first
///   point and released at the second. Modifiers may prefix a mouse
///   step too, held round it: `ctrl+click@120,300` range-selects,
///   `shift+drag@10,60>400,300` drags with Shift down.
///
/// Limits: there is no split hold/release (a lone `ctrl` just taps the
/// Control key), no key repeat, no wheel step and no double-click step
/// (send `click@x,y` twice). A drag's moves land in one tick, with no
/// frames between them. Coordinates are logical pixels, so `--window-size`
/// decides where they land; use `space` for the space bar, since a literal
/// space would end the step. A mouse step whose coordinates do not parse
/// is warned about and skipped rather than sent as key text; a token whose
/// first `+` part is no modifier (`a+b`) stays a literal key, as before.
pub fn schedule(
    app: &App,
    path: std::path::PathBuf,
    keys: Vec<String>,
    gate: Gate,
) -> slint::Timer {
    let weak = app.as_weak();
    let started = Instant::now();
    let mut last = 0usize;
    let mut idle = 0u32;
    // When nothing was pending: the settle clock behind the frames' own idle.
    let mut quiet_since: Option<Instant> = None;
    // When the scripted steps ran out: the never-settles bound below runs
    // from here, not from `started`. Start-up (adoption, layout) is
    // already bounded by the gate's own STARTUP_TIMEOUT while keys are
    // outstanding; counting the same seconds again against the decodes
    // a step just asked for snapshot the window mid-decode - blank
    // panes that a moment longer would have filled.
    let mut settle_started: Option<Instant> = None;
    // Whether the modal's keys were handed over before the first step.
    let mut modal_keys = false;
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
            // Steps first, a fifth of a second apart, so the last one's
            // frame has landed before the idle test starts. No step is
            // sent until the gate says start-up has handed over (see
            // `Gate`): adoption, layout and key focus are signals, not
            // a guessed delay, so a step cannot land on the empty
            // pre-adoption window and vanish.
            if !keys.is_empty() {
                match gate.readiness(layout_ready(&app), focus_ready(&app)) {
                    Readiness::Failed => {
                        eprintln!(
                            "Conrod: --keys: the engine did not start, so no scripted step was sent and no snapshot was taken"
                        );
                        FAILED.store(true, Ordering::Relaxed);
                        done = true;
                        let _ = slint::quit_event_loop();
                        return;
                    }
                    Readiness::Pending => {
                        if started.elapsed() >= STARTUP_TIMEOUT {
                            eprintln!(
                                "Conrod: --keys: still not adopted and ready after {}s, so no snapshot was taken",
                                STARTUP_TIMEOUT.as_secs()
                            );
                            FAILED.store(true, Ordering::Relaxed);
                            done = true;
                            let _ = slint::quit_event_loop();
                        }
                        return;
                    }
                    Readiness::Ready => {}
                }
                if keys_sent_at.is_none_or(|at| at.elapsed() >= Duration::from_millis(200)) {
                    if let Some(key) = keys.pop_front() {
                        // The gate waits for the wall's key grab, but a
                        // confirm has no readiness signal of its own: one
                        // raised before the window's first frame never
                        // focused its sheet, and adoption's installs come
                        // after the window's own hand-over. Ask once, before
                        // the first step, so the audited modal owns the keys
                        // the step is meant for.
                        if !modal_keys {
                            modal_keys = true;
                            if app.get_confirm_open() {
                                app.invoke_retake_modal_keys();
                            }
                        }
                        send_step(&app, &key);
                        keys_sent_at = Some(Instant::now());
                    }
                }
                return;
            }
            let settle_started = settle_started.get_or_insert_with(Instant::now);
            let rendered = RENDERED.load(Ordering::Relaxed);
            let pending = crate::images::PENDING.load(Ordering::Relaxed);
            if pending == 0 {
                quiet_since.get_or_insert_with(Instant::now);
            } else {
                quiet_since = None;
            }
            if pending == 0 && rendered > 0 && rendered == last {
                idle += 1;
            } else {
                idle = 0;
            }
            last = rendered;
            // Two quiet frames, or a window that is only still animating:
            // nothing pending for SETTLE, which a spinner never satisfies
            // the frames' way.
            let quiet = idle >= 2 && rendered > 0;
            let settled = quiet_since.is_some_and(|at| at.elapsed() >= SETTLE);
            if !quiet && !settled && settle_started.elapsed() < STARTUP_TIMEOUT {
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

/// A modifier a `--keys` step holds round its key or pointer events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Modifier {
    Control,
    Shift,
    Alt,
    Meta,
}

impl Modifier {
    fn key(self) -> slint::platform::Key {
        use slint::platform::Key;
        match self {
            Self::Control => Key::Control,
            Self::Shift => Key::Shift,
            Self::Alt => Key::Alt,
            Self::Meta => Key::Meta,
        }
    }

    /// The modifier a `+`-separated part names, if any.
    fn named(part: &str) -> Option<Self> {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => Some(Self::Control),
            "shift" => Some(Self::Shift),
            "alt" => Some(Self::Alt),
            "meta" | "cmd" | "command" | "super" => Some(Self::Meta),
            _ => None,
        }
    }
}

/// A mouse button a `--keys` mouse step presses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PointerButton {
    Left,
    Right,
    Middle,
}

impl PointerButton {
    fn event(self) -> slint::platform::PointerEventButton {
        use slint::platform::PointerEventButton;
        match self {
            Self::Left => PointerEventButton::Left,
            Self::Right => PointerEventButton::Right,
            Self::Middle => PointerEventButton::Middle,
        }
    }
}

/// One `--keys` step, parsed. Coordinates are logical window pixels.
#[derive(Debug, Clone, PartialEq)]
enum Step {
    Key {
        modifiers: Vec<Modifier>,
        text: String,
    },
    Move {
        modifiers: Vec<Modifier>,
        at: (f32, f32),
    },
    Click {
        modifiers: Vec<Modifier>,
        button: PointerButton,
        at: (f32, f32),
    },
    Drag {
        modifiers: Vec<Modifier>,
        button: PointerButton,
        from: (f32, f32),
        to: (f32, f32),
    },
    /// A mouse step (or a bare `ctrl+`) whose tail would not parse: the
    /// token is kept for the warning, and nothing is sent.
    Invalid(String),
}

/// Parse one `--keys` token. Leading `+`-joined modifiers are held round
/// whatever follows them; a token whose first part is no modifier is a
/// plain key, exactly as the old `--keys` sent it.
fn parse_step(token: &str) -> Step {
    let parts: Vec<&str> = token.split('+').collect();
    let mut modifiers: Vec<Modifier> = Vec::new();
    let mut first_key = 0;
    while first_key + 1 < parts.len() {
        let Some(modifier) = Modifier::named(parts[first_key]) else {
            break;
        };
        if !modifiers.contains(&modifier) {
            modifiers.push(modifier);
        }
        first_key += 1;
    }
    // Re-joining keeps a literal `+` key (`ctrl++`) and an old literal
    // (`a+b`) intact: only the named modifiers came off the front.
    let rest = parts[first_key..].join("+");
    step_from(&rest, modifiers, token)
}

fn step_from(rest: &str, modifiers: Vec<Modifier>, token: &str) -> Step {
    let invalid = || Step::Invalid(token.to_string());
    let lower = rest.to_ascii_lowercase();
    for (verb, button) in [
        ("click@", PointerButton::Left),
        ("rclick@", PointerButton::Right),
        ("mclick@", PointerButton::Middle),
    ] {
        if let Some(coords) = after_verb(rest, &lower, verb) {
            return match point(coords) {
                Some(at) => Step::Click {
                    modifiers,
                    button,
                    at,
                },
                None => invalid(),
            };
        }
    }
    if let Some(coords) = after_verb(rest, &lower, "move@") {
        return match point(coords) {
            Some(at) => Step::Move { modifiers, at },
            None => invalid(),
        };
    }
    for (verb, button) in [
        ("drag@", PointerButton::Left),
        ("rdrag@", PointerButton::Right),
        ("mdrag@", PointerButton::Middle),
    ] {
        if let Some(coords) = after_verb(rest, &lower, verb) {
            return match drag_ends(coords) {
                Some((from, to)) => Step::Drag {
                    modifiers,
                    button,
                    from,
                    to,
                },
                None => invalid(),
            };
        }
    }
    if rest.is_empty() {
        return invalid();
    }
    Step::Key {
        text: key_text(rest, &modifiers),
        modifiers,
    }
}

/// `rest` after a case-insensitive verb prefix: `lower` proved the prefix,
/// and the verb is ASCII, so the same byte count cuts both strings.
fn after_verb<'a>(rest: &'a str, lower: &str, verb: &str) -> Option<&'a str> {
    lower.strip_prefix(verb).map(|_| &rest[verb.len()..])
}

/// An `x,y` point in finite logical pixels.
fn point(text: &str) -> Option<(f32, f32)> {
    let (x, y) = text.split_once(',')?;
    let x: f32 = x.parse().ok()?;
    let y: f32 = y.parse().ok()?;
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

/// The two ends of `x1,y1>x2,y2`.
fn drag_ends(text: &str) -> Option<((f32, f32), (f32, f32))> {
    let (from, to) = text.split_once('>')?;
    Some((point(from)?, point(to)?))
}

/// The key text for the part after any modifiers: a name's own character,
/// Backtab for Shift+Tab, or the part as written for a plain character.
fn key_text(rest: &str, modifiers: &[Modifier]) -> String {
    use slint::platform::Key;
    if modifiers.contains(&Modifier::Shift) && rest.eq_ignore_ascii_case("tab") {
        return char::from(Key::Backtab).to_string();
    }
    match named_key(rest) {
        Some(key) => char::from(key).to_string(),
        None => rest.to_string(),
    }
}

/// The special key a name spells, case-insensitively. The names the old
/// `--keys` knew keep working; the rest are the aliases an audit reaches
/// for (`escape`, `arrowdown`, `f5`, `space` …).
fn named_key(name: &str) -> Option<slint::platform::Key> {
    use slint::platform::Key;
    Some(match name.to_ascii_lowercase().as_str() {
        "down" | "arrowdown" => Key::DownArrow,
        "up" | "arrowup" => Key::UpArrow,
        "left" | "arrowleft" => Key::LeftArrow,
        "right" | "arrowright" => Key::RightArrow,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "enter" | "return" => Key::Return,
        "esc" | "escape" => Key::Escape,
        "tab" => Key::Tab,
        "backtab" => Key::Backtab,
        "space" => Key::Space,
        "delete" | "del" => Key::Delete,
        "backspace" => Key::Backspace,
        "insert" => Key::Insert,
        "ctrl" | "control" => Key::Control,
        "shift" => Key::Shift,
        "alt" => Key::Alt,
        "meta" | "cmd" | "command" | "super" => Key::Meta,
        "f1" => Key::F1,
        "f2" => Key::F2,
        "f3" => Key::F3,
        "f4" => Key::F4,
        "f5" => Key::F5,
        "f6" => Key::F6,
        "f7" => Key::F7,
        "f8" => Key::F8,
        "f9" => Key::F9,
        "f10" => Key::F10,
        "f11" => Key::F11,
        "f12" => Key::F12,
        _ => return None,
    })
}

/// The moves a drag makes between its ends: eight equal steps into the
/// `to` end, so what is dragged across gets its pointer moves.
fn drag_path(from: (f32, f32), to: (f32, f32)) -> Vec<(f32, f32)> {
    (1u8..=8)
        .map(|step| {
            let t = f32::from(step) / 8.0;
            (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t)
        })
        .collect()
}

/// The window events one step sends: its modifiers pressed first and
/// released last (in reverse), and its key or pointer events held between.
fn events(step: &Step) -> Vec<slint::platform::WindowEvent> {
    use slint::platform::WindowEvent;
    use slint::LogicalPosition;
    let modifiers = match step {
        Step::Key { modifiers, .. }
        | Step::Move { modifiers, .. }
        | Step::Click { modifiers, .. }
        | Step::Drag { modifiers, .. } => modifiers,
        Step::Invalid(_) => return Vec::new(),
    };
    let mut sent = Vec::new();
    for modifier in modifiers {
        sent.push(WindowEvent::KeyPressed {
            text: modifier.key().into(),
        });
    }
    match step {
        Step::Key { text, .. } => {
            let text: slint::SharedString = text.as_str().into();
            sent.push(WindowEvent::KeyPressed { text: text.clone() });
            sent.push(WindowEvent::KeyReleased { text });
        }
        Step::Move { at, .. } => sent.push(WindowEvent::PointerMoved {
            position: LogicalPosition::new(at.0, at.1),
        }),
        Step::Click { button, at, .. } => {
            let position = LogicalPosition::new(at.0, at.1);
            sent.push(WindowEvent::PointerMoved { position });
            sent.push(WindowEvent::PointerPressed {
                position,
                button: button.event(),
            });
            sent.push(WindowEvent::PointerReleased {
                position,
                button: button.event(),
            });
        }
        Step::Drag {
            button, from, to, ..
        } => {
            let start = LogicalPosition::new(from.0, from.1);
            sent.push(WindowEvent::PointerMoved { position: start });
            sent.push(WindowEvent::PointerPressed {
                position: start,
                button: button.event(),
            });
            for at in drag_path(*from, *to) {
                sent.push(WindowEvent::PointerMoved {
                    position: LogicalPosition::new(at.0, at.1),
                });
            }
            sent.push(WindowEvent::PointerReleased {
                position: LogicalPosition::new(to.0, to.1),
                button: button.event(),
            });
        }
        Step::Invalid(_) => {}
    }
    for modifier in modifiers.iter().rev() {
        sent.push(WindowEvent::KeyReleased {
            text: modifier.key().into(),
        });
    }
    sent
}

/// Send one `--keys` step at the window.
fn send_step(app: &App, token: &str) {
    let step = parse_step(token);
    if matches!(step, Step::Invalid(_)) {
        eprintln!("Conrod: --keys {token}: could not parse it as a step; skipping it");
        return;
    }
    for event in events(&step) {
        app.window().dispatch_event(event);
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(key: slint::platform::Key) -> String {
        char::from(key).to_string()
    }

    fn plain(token: &str) -> (Vec<Modifier>, String) {
        match parse_step(token) {
            Step::Key { modifiers, text } => (modifiers, text),
            other => panic!("{token}: wanted a plain key, got {other:?}"),
        }
    }

    /// One event as a line a test can read: `down:ctrl`, `move:10,20`,
    /// `press@Left:10,20`.
    fn describe(event: &slint::platform::WindowEvent) -> String {
        use slint::platform::{Key, WindowEvent};
        fn key_name(text: &slint::SharedString) -> String {
            for (key, name) in [
                (Key::Control, "ctrl"),
                (Key::Shift, "shift"),
                (Key::Alt, "alt"),
                (Key::Meta, "meta"),
                (Key::Tab, "tab"),
                (Key::Backtab, "backtab"),
            ] {
                if text.as_str() == text_of(key).as_str() {
                    return name.to_string();
                }
            }
            text.as_str().to_string()
        }
        match event {
            WindowEvent::KeyPressed { text } => format!("down:{}", key_name(text)),
            WindowEvent::KeyReleased { text } => format!("up:{}", key_name(text)),
            WindowEvent::PointerMoved { position } => {
                format!("move:{},{}", position.x, position.y)
            }
            WindowEvent::PointerPressed { position, button } => {
                format!("press@{button:?}:{},{}", position.x, position.y)
            }
            WindowEvent::PointerReleased { position, button } => {
                format!("release@{button:?}:{},{}", position.x, position.y)
            }
            other => format!("other:{other:?}"),
        }
    }

    fn described(token: &str) -> Vec<String> {
        events(&parse_step(token)).iter().map(describe).collect()
    }

    #[test]
    fn old_scripts_still_parse_as_plain_keys() {
        use slint::platform::Key;
        for (token, key) in [
            ("down", Key::DownArrow),
            ("up", Key::UpArrow),
            ("left", Key::LeftArrow),
            ("right", Key::RightArrow),
            ("home", Key::Home),
            ("end", Key::End),
            ("enter", Key::Return),
            ("esc", Key::Escape),
            ("tab", Key::Tab),
            ("f6", Key::F6),
            ("f7", Key::F7),
            ("f8", Key::F8),
            ("f11", Key::F11),
        ] {
            assert_eq!(
                plain(token),
                (Vec::new(), text_of(key)),
                "{token} keeps its old meaning"
            );
        }
        // Single characters and unknown text went through untouched, and
        // still do: only a leading modifier name comes off a `+` token.
        for token in ["p", "?", "\\", "+", "a+b", "hello"] {
            assert_eq!(plain(token), (Vec::new(), token.to_string()), "{token}");
        }
        assert_eq!(
            described("down"),
            vec![
                format!("down:{}", text_of(Key::DownArrow)),
                format!("up:{}", text_of(Key::DownArrow)),
            ],
            "a plain key is one press and release"
        );
    }

    #[test]
    fn named_key_aliases_case_insensitive() {
        use slint::platform::Key;
        for (token, key) in [
            ("escape", Key::Escape),
            ("arrowdown", Key::DownArrow),
            ("return", Key::Return),
            ("space", Key::Space),
            ("delete", Key::Delete),
            ("backspace", Key::Backspace),
            ("pageup", Key::PageUp),
            ("f5", Key::F5),
            ("PAGEUP", Key::PageUp),
        ] {
            assert_eq!(plain(token), (Vec::new(), text_of(key)), "{token}");
        }
    }

    #[test]
    fn modifier_combos_hold_their_modifiers_round_the_key() {
        assert_eq!(
            parse_step("ctrl+z"),
            Step::Key {
                modifiers: vec![Modifier::Control],
                text: "z".to_string(),
            }
        );
        assert_eq!(
            described("ctrl+z"),
            ["down:ctrl", "down:z", "up:z", "up:ctrl"]
                .map(|s| s.to_string())
                .to_vec()
        );
        assert_eq!(
            described("ctrl+shift+z"),
            [
                "down:ctrl",
                "down:shift",
                "down:z",
                "up:z",
                "up:shift",
                "up:ctrl",
            ]
            .map(|s| s.to_string())
            .to_vec(),
            "modifiers release in reverse order"
        );
        // Aliases and case: Cmd is Meta, spellings do not stack twice.
        assert_eq!(plain("cmd+i").0, [Modifier::Meta]);
        assert_eq!(plain("CONTROL+Z").0, [Modifier::Control]);
        assert_eq!(plain("ctrl+ctrl+z").0, [Modifier::Control]);
        assert_eq!(
            plain("CTRL+Z").1,
            "Z",
            "a character keeps the case it was written with"
        );
        // The `+` key itself, with a modifier held.
        assert_eq!(plain("ctrl++"), (vec![Modifier::Control], "+".to_string()));
        // A named key after the modifiers.
        assert_eq!(
            parse_step("alt+left"),
            Step::Key {
                modifiers: vec![Modifier::Alt],
                text: text_of(slint::platform::Key::LeftArrow),
            }
        );
    }

    #[test]
    fn shift_tab_is_sent_as_backtab() {
        use slint::platform::Key;
        assert_eq!(
            parse_step("shift+tab"),
            Step::Key {
                modifiers: vec![Modifier::Shift],
                text: text_of(Key::Backtab),
            }
        );
        assert_eq!(
            described("shift+tab"),
            ["down:shift", "down:backtab", "up:backtab", "up:shift"]
                .map(|s| s.to_string())
                .to_vec()
        );
        assert_eq!(plain("tab"), (Vec::new(), text_of(Key::Tab)));
        assert_eq!(plain("backtab"), (Vec::new(), text_of(Key::Backtab)));
    }

    #[test]
    fn mouse_steps_parse_with_their_buttons() {
        assert_eq!(
            parse_step("click@10,20"),
            Step::Click {
                modifiers: Vec::new(),
                button: PointerButton::Left,
                at: (10.0, 20.0),
            }
        );
        assert_eq!(
            parse_step("rclick@10.5,20"),
            Step::Click {
                modifiers: Vec::new(),
                button: PointerButton::Right,
                at: (10.5, 20.0),
            }
        );
        assert_eq!(
            parse_step("mclick@10,20"),
            Step::Click {
                modifiers: Vec::new(),
                button: PointerButton::Middle,
                at: (10.0, 20.0),
            }
        );
        assert_eq!(
            parse_step("move@10,20"),
            Step::Move {
                modifiers: Vec::new(),
                at: (10.0, 20.0),
            }
        );
        assert_eq!(
            parse_step("drag@1,2>3,4"),
            Step::Drag {
                modifiers: Vec::new(),
                button: PointerButton::Left,
                from: (1.0, 2.0),
                to: (3.0, 4.0),
            }
        );
        assert_eq!(
            parse_step("rdrag@1,2>3,4"),
            Step::Drag {
                modifiers: Vec::new(),
                button: PointerButton::Right,
                from: (1.0, 2.0),
                to: (3.0, 4.0),
            }
        );
        // Modifiers prefix a mouse step and are held round it.
        assert_eq!(
            parse_step("ctrl+click@120,300"),
            Step::Click {
                modifiers: vec![Modifier::Control],
                button: PointerButton::Left,
                at: (120.0, 300.0),
            }
        );
        assert_eq!(
            parse_step("shift+drag@10,60>400,300"),
            Step::Drag {
                modifiers: vec![Modifier::Shift],
                button: PointerButton::Left,
                from: (10.0, 60.0),
                to: (400.0, 300.0),
            }
        );
    }

    #[test]
    fn mouse_steps_move_press_and_release_at_the_window() {
        assert_eq!(
            described("click@10,20"),
            ["move:10,20", "press@Left:10,20", "release@Left:10,20"]
                .map(|s| s.to_string())
                .to_vec()
        );
        assert_eq!(described("move@10,20"), ["move:10,20".to_string()]);
        assert_eq!(
            described("ctrl+click@10,20"),
            [
                "down:ctrl",
                "move:10,20",
                "press@Left:10,20",
                "release@Left:10,20",
                "up:ctrl",
            ]
            .map(|s| s.to_string())
            .to_vec()
        );
    }

    #[test]
    fn a_drag_moves_in_steps_from_its_start_to_its_end() {
        let path = drag_path((0.0, 0.0), (8.0, 16.0));
        assert_eq!(path.len(), 8);
        assert_eq!(path[0], (1.0, 2.0));
        assert_eq!(path[3], (4.0, 8.0));
        assert_eq!(path[7], (8.0, 16.0));
        let sent = described("drag@0,0>8,16");
        assert_eq!(sent.len(), 11, "move, press, 8 moves, release: {sent:?}");
        assert_eq!(sent[0], "move:0,0");
        assert_eq!(sent[1], "press@Left:0,0");
        assert_eq!(sent[2], "move:1,2");
        assert_eq!(sent[9], "move:8,16");
        assert_eq!(sent[10], "release@Left:8,16");
    }

    #[test]
    fn malformed_mouse_steps_are_skipped_not_sent() {
        for token in [
            "click@",
            "click@10",
            "click@x,y",
            "click@10,y",
            "click@inf,1",
            "move@nan,1",
            "drag@1,2",
            "drag@1,2>",
            "drag@1,2>3",
            "ctrl+",
        ] {
            assert_eq!(
                parse_step(token),
                Step::Invalid(token.to_string()),
                "{token}"
            );
            assert!(events(&parse_step(token)).is_empty(), "{token}");
        }
    }

    #[test]
    fn gate_waits_for_adoption_then_layout_and_focus() {
        // Before adoption a `down` lands on the empty pre-attach window
        // and is lost; after adoption it still waits for a drawn frame
        // at a real size and for the surface to be able to take keys.
        assert_eq!(
            gate_readiness(true, false, false, true, true),
            Readiness::Pending,
            "not adopted yet"
        );
        assert_eq!(
            gate_readiness(true, true, false, false, true),
            Readiness::Pending,
            "adopted but not laid out"
        );
        assert_eq!(
            gate_readiness(true, true, false, true, false),
            Readiness::Pending,
            "adopted and laid out but the key grab has not fired"
        );
        assert_eq!(
            gate_readiness(true, true, false, true, true),
            Readiness::Ready
        );
    }

    #[test]
    fn gate_fails_fast_on_a_failed_startup() {
        // `main` also marks adoption on the error path, so the failure
        // signal wins over both adoption and a missing layout: the run
        // reports at once instead of waiting out the timeout.
        assert_eq!(
            gate_readiness(true, true, true, true, true),
            Readiness::Failed
        );
        assert_eq!(
            gate_readiness(true, false, true, false, false),
            Readiness::Failed
        );
    }

    #[test]
    fn no_engine_demos_do_not_wait_on_the_engine() {
        assert_eq!(
            gate_readiness(false, false, false, true, true),
            Readiness::Ready,
            "a self-contained demo never waits for adoption"
        );
        assert_eq!(
            gate_readiness(false, false, true, true, true),
            Readiness::Ready,
            "a failed library open does not fail a demo that takes no engine"
        );
        assert_eq!(
            gate_readiness(false, true, false, false, true),
            Readiness::Pending,
            "layout readiness still applies to a demo"
        );
    }

    #[test]
    fn gate_reads_the_shared_handoff_cells() {
        let adopted = std::rc::Rc::new(std::cell::Cell::new(false));
        let failed = std::rc::Rc::new(std::cell::Cell::new(false));
        let gate = Gate::new(adopted.clone(), failed.clone(), true);
        assert_eq!(gate.readiness(true, true), Readiness::Pending);
        adopted.set(true);
        assert_eq!(gate.readiness(true, true), Readiness::Ready);
        failed.set(true);
        assert_eq!(gate.readiness(true, true), Readiness::Failed);
    }
}
