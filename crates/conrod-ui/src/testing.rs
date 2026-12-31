// SPDX-License-Identifier: AGPL-3.0-or-later
// Adapted from greycard crates/greycard-ui/src/testing.rs @0f3e037

//! The headless backend the window tests run on, and their helpers.
//!
//! Slint can only install a platform on a thread that has none yet, and a
//! test binary runs its tests on several threads: each installs the backend
//! for itself, once. The software renderer is not needed to find a control,
//! only to draw one.

use std::cell::Cell;

use slint::ComponentHandle;

use crate::App;

thread_local! {
    static BACKEND: Cell<bool> = const { Cell::new(false) };
}

/// Install the testing backend on this test's thread, once for it.
pub fn backend() {
    BACKEND.with(|set| {
        if !set.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
    });
}

/// A window on the testing backend: built, shown, and ready to be asked for
/// its elements.
pub fn window() -> App {
    backend();
    let app = App::new().expect("the window builds");
    app.show().expect("the window shows");
    app
}

/// Move the pointer to the top-left corner so Slint lays out any element a
/// property change just brought into view.
pub fn settle(app: &App) {
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(0.0, 0.0),
        });
}

/// Position and size of the first element matching `label`, after [`settle`].
pub fn at(app: &App, label: &str) -> Option<(slint::LogicalPosition, slint::LogicalSize)> {
    settle(app);
    let found =
        i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label).next()?;
    Some((found.absolute_position(), found.size()))
}

/// Left-click at logical coordinates `(x, y)`.
pub fn click(app: &App, x: f32, y: f32) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = slint::LogicalPosition::new(x, y);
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

/// Find the element matching `label`, click its centre, and [`settle`].
pub fn click_label(app: &App, label: &str) {
    let (pos, size) = at(app, label).unwrap_or_else(|| panic!("no control named {label}"));
    click(app, pos.x + size.width / 2.0, pos.y + size.height / 2.0);
    settle(app);
}

/// Press and release a key on the window.
pub fn press(app: &App, key: slint::platform::Key) {
    use slint::platform::WindowEvent;
    let text: slint::SharedString = key.into();
    app.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

slint::slint! {
    #[edition = "1.19"]
    export component NativeFlick inherits Window {
        width: 200px;
        height: 200px;
        in-out property <length> shown-y <=> f.content-y;
        f := Flickable {
            content-height: 2000px;
            content-width: 200px;
            content-y: -500px;
        }
    }
}

/// What Slint's own Flickable does with one wheel event: how far its content
/// moved down the screen (positive) or up (negative). A page whose content
/// moves down is scrolling toward the top of the document. Every custom wheel
/// surface is held to this, not to a convention of its own.
pub fn native_content_shift(delta_y: f32) -> f32 {
    backend();
    let flick = NativeFlick::new().expect("the reference window builds");
    flick.show().expect("the reference window shows");
    let position = slint::LogicalPosition::new(100.0, 100.0);
    flick
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved { position });
    let before = flick.get_shown_y();
    flick
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position,
            delta_x: 0.0,
            delta_y,
        });
    flick.get_shown_y() - before
}

/// The fixture literals no UI or controller code may carry (L80): the mock
/// album and frame names. They live in `bridge/mock.rs` (`FIXTURE_*`
/// constants) and reach screens through the model; a literal here means a
/// screen invented fixture data of its own. Test code (`#[cfg(test)]`
/// items, and this test-only module) may name fixtures to assert on them.
const BANNED_LITERALS: [&str; 8] = [
    "Hillclimb",
    "Bathurst",
    "Challenge",
    "Island Classic",
    "Summer Twilight",
    "IMG_",
    "0056",
    "4204",
];

/// The source with string contents and comments blanked, line count
/// preserved: the shape brace counting for `#[cfg(test)]` blocks needs.
fn skeleton(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut chars = src.chars().peekable();
    let mut in_string = false;
    let mut in_line_comment = false;
    let mut in_block_comment = false;
    while let Some(c) = chars.next() {
        if in_line_comment {
            out.push(if c == '\n' { '\n' } else { ' ' });
            if c == '\n' {
                in_line_comment = false;
            }
        } else if in_block_comment {
            if c == '*' && chars.peek() == Some(&'/') {
                chars.next();
                out.push_str("  ");
                in_block_comment = false;
            } else {
                out.push(if c == '\n' { '\n' } else { ' ' });
            }
        } else if in_string {
            out.push(if c == '\n' { '\n' } else { ' ' });
            if c == '\\' {
                if let Some(escaped) = chars.next() {
                    out.push(if escaped == '\n' { '\n' } else { ' ' });
                }
            } else if c == '"' {
                in_string = false;
                out.push('"');
            }
        } else if c == '/' && chars.peek() == Some(&'/') {
            chars.next();
            out.push_str("  ");
            in_line_comment = true;
        } else if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            out.push_str("  ");
            in_block_comment = true;
        } else if c == '"' {
            // A raw string (r#"..."#) opens with r#" — its interior braces
            // would fool the counter either way, so treat the quote the
            // same: blank until the closing quote the skeleton can see.
            in_string = true;
            out.push('"');
        } else {
            out.push(c);
        }
    }
    out
}

/// The 0-based line ranges a `#[cfg(test)]` item occupies in `src`, from the
/// skeleton's brace balance (a `;`-terminated item has no block to balance).
fn test_ranges(src: &str) -> Vec<(usize, usize)> {
    let skel = skeleton(src);
    let lines: Vec<&str> = skel.lines().collect();
    let mut ranges = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim_start().starts_with("#[cfg(test)]") {
            let start = i;
            let (mut depth, mut opened) = (0i32, false);
            while i < lines.len() {
                let line = lines[i];
                for c in line.chars() {
                    match c {
                        '{' => {
                            depth += 1;
                            opened = true;
                        }
                        '}' => depth -= 1,
                        _ => {}
                    }
                }
                i += 1;
                if opened && depth <= 0 {
                    break;
                }
                if !opened && line.contains(';') {
                    break;
                }
            }
            ranges.push((start, i));
        } else {
            i += 1;
        }
    }
    ranges
}

fn collect_files(dir: &std::path::Path, ext: &str, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, ext, out);
        } else if path.extension().is_some_and(|e| e == ext) {
            out.push(path);
        }
    }
}

#[test]
fn no_fixture_literal_is_baked_into_the_ui_or_its_controllers() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    // The mock engine owns the fixture names; this module is test-only
    // (`#[cfg(test)] mod testing`) and must name them to ban them.
    let whitelisted: [&str; 2] = ["src/bridge/mock.rs", "src/testing.rs"];
    let mut hits: Vec<String> = Vec::new();
    let mut check = |path: &std::path::Path, ranges: &[(usize, usize)]| {
        let Ok(src) = std::fs::read_to_string(path) else {
            return;
        };
        for (n, line) in src.lines().enumerate() {
            if ranges.iter().any(|&(lo, hi)| n >= lo && n < hi) {
                continue;
            }
            for literal in BANNED_LITERALS {
                if line.contains(literal) {
                    hits.push(format!(
                        "{}:{}: {literal} in: {}",
                        path.strip_prefix(root).unwrap_or(path).display(),
                        n + 1,
                        line.trim()
                    ));
                }
            }
        }
    };
    let mut slint_files = Vec::new();
    collect_files(&root.join("ui"), "slint", &mut slint_files);
    for path in &slint_files {
        check(path, &[]);
    }
    let mut rs_files = Vec::new();
    collect_files(&root.join("src"), "rs", &mut rs_files);
    for path in &rs_files {
        let rel = path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        if whitelisted.iter().any(|w| rel.ends_with(w)) {
            continue;
        }
        let src = std::fs::read_to_string(path).unwrap_or_default();
        check(path, &test_ranges(&src));
    }
    assert!(
        hits.is_empty(),
        "fixture literals baked into UI/controller code (take the name from \
         the model, or from a `bridge::mock::FIXTURE_*` constant):\n{}",
        hits.join("\n")
    );
}

/// A control writes its own value on a press, which cuts a plain binding: from
/// then on it shows that press, whatever the state it stands for says. A
/// checkbox, a switch and a slider bound that way have to say that their owner
/// keeps the value (`follows`), and a text field takes its words as `given`.
#[test]
fn a_control_keeps_showing_the_state_it_is_bound_to() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    let mut files = Vec::new();
    collect_files(&root, "slint", &mut files);
    let kinds = [
        ("Checkbox", "checked:"),
        ("Switch", "checked:"),
        ("Toggle", "checked:"),
        ("Slider", "value:"),
        ("TextField", "text:"),
    ];
    let mut hits = Vec::new();
    for path in files {
        // The kit itself, and its gallery of still controls.
        if path.ends_with("ui/controls.slint") || path.ends_with("panel/kit.slint") {
            continue;
        }
        let src = std::fs::read_to_string(&path).unwrap_or_default();
        let lines: Vec<&str> = src.lines().collect();
        for (at, line) in lines.iter().enumerate() {
            let opens = |kind: &str| {
                line.strip_suffix(&format!("{kind} {{"))
                    .is_some_and(|before| before.is_empty() || before.ends_with([' ', '=']))
            };
            let Some((kind, bound)) = kinds.iter().find(|(kind, _)| opens(kind)) else {
                continue;
            };
            let indent = line.len() - line.trim_start().len();
            let body: Vec<&str> = lines[at + 1..]
                .iter()
                .take_while(|line| line.trim() != "}" || line.len() - 1 > indent)
                .filter(|line| line.len() - line.trim_start().len() == indent + 4)
                .map(|line| line.trim())
                .collect();
            let kept = body.iter().any(|line| line.starts_with("follows: true"));
            if body.iter().any(|line| line.starts_with(bound)) && !kept {
                hits.push(format!("{}:{}: {kind}", path.display(), at + 1));
            }
        }
    }
    assert!(hits.is_empty(), "bound one way:\n{}", hits.join("\n"));
}

/// A focus scope with no size of its own fills its parent, and a press on one
/// that has not got the keys only gets it the keys: whatever stands under it is
/// not told. So a scope that comes after what can be clicked leaves presses
/// alone (`focus-on-click: false`), and the control hands it the keys itself.
#[test]
fn a_click_is_not_spent_on_the_keys() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    let mut files = Vec::new();
    collect_files(&root, "slint", &mut files);
    let indent_of = |line: &str| line.len() - line.trim_start().len();
    let mut hits = Vec::new();
    for path in files {
        let src = std::fs::read_to_string(&path).unwrap_or_default();
        let lines: Vec<&str> = src.lines().collect();
        for (at, line) in lines.iter().enumerate() {
            if !line.ends_with("FocusScope {") {
                continue;
            }
            let indent = indent_of(line);
            let lets_go = lines[at + 1..]
                .iter()
                .take_while(|line| line.trim() != "}" || indent_of(line) > indent)
                .filter(|line| indent_of(line) == indent + 4)
                .any(|line| {
                    ["focus-on-click: false;", "width: 0px;", "width: 0;"].contains(&line.trim())
                });
            let under: Vec<&str> = lines[..at]
                .iter()
                .rev()
                .take_while(|line| line.trim().is_empty() || indent_of(line) >= indent)
                .map(|line| line.trim())
                .collect();
            let area = under
                .iter()
                .any(|line| line.ends_with("TouchArea {") || line.ends_with("TipArea {"));
            let acts = under.iter().any(|line| {
                ["clicked =>", "pointer-event(", "moved =>"]
                    .iter()
                    .any(|act| line.starts_with(act))
            });
            if area && acts && !lets_go {
                hits.push(format!("{}:{}", path.display(), at + 1));
            }
        }
    }
    assert!(
        hits.is_empty(),
        "takes the first click:\n{}",
        hits.join("\n")
    );
}

#[test]
fn accessible_startup_text_leaves_with_the_splash() {
    use i_slint_backend_testing::{mock_elapsed_time, ElementHandle};
    let app = window();
    app.global::<crate::Shell>().set_splash(true);
    app.global::<crate::Startup>()
        .set_label("Checking models".into());
    let present = |label| {
        ElementHandle::find_by_accessible_label(&app, label)
            .next()
            .is_some()
    };
    assert!(present("Starting Conrod") && present("Checking models"));
    mock_elapsed_time(std::time::Duration::from_millis(160));
    app.global::<crate::Shell>().set_splash(false);
    assert!(present("Starting Conrod"), "the splash is still fading");
    mock_elapsed_time(std::time::Duration::from_millis(160));
    assert!(!present("Starting Conrod"));
    assert!(!present("Checking models"));
}

#[test]
fn the_window_builds_and_the_splash_is_found_by_its_accessible_label() {
    let app = window();
    app.global::<crate::Shell>().set_splash(true);
    let found =
        i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Starting Conrod")
            .count();
    assert_eq!(found, 1, "the splash carries its accessible label");
}

#[test]
fn the_burst_strip_omits_empty_headings_and_reserves_a_bar_only_for_overflow() {
    use i_slint_backend_testing::ElementHandle;
    use slint::{LogicalPosition, LogicalSize, ModelRc, VecModel};

    let app = window();
    app.window().set_size(LogicalSize::new(1440.0, 920.0));
    app.global::<crate::AppState>()
        .set_page("stacks-demo".into());
    let stacks = app.global::<crate::StacksState>();
    stacks.set_expanded_shown(true);
    let fill = |count: i32| {
        let frames = (1..=count)
            .map(|id| crate::FilmFrame {
                id,
                ..Default::default()
            })
            .collect::<Vec<_>>();
        stacks.set_strip(ModelRc::new(VecModel::from(frames)));
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: LogicalPosition::new(0.0, 0.0),
            });
    };
    let find = |label: &str| ElementHandle::find_by_accessible_label(&app, label).next();

    fill(2);
    // The drawer begins directly under the 40 px title bar. With no metadata
    // its first row is the toolbar, then the strip after a single 8 px gap.
    let actions = find("Keep only this").expect("stack actions");
    assert!((actions.absolute_position().y - 52.0).abs() < 0.5);
    let strip = find("Photos of this burst, in shooting order").expect("burst strip");
    assert!((strip.absolute_position().y - 88.0).abs() < 0.5);
    assert!(find("Burst scroll").is_none(), "both frames fit");

    stacks.set_strip_item_width(190.0);
    fill(6);
    assert!(find("Burst scroll").is_none(), "six narrow cards fit");
    stacks.set_strip_item_width(300.0);
    stacks.set_expanded_height(340.0);
    fill(6);
    let strip = find("Photos of this burst, in shooting order").expect("overflowing strip");
    let bar = find("Burst scroll").expect("horizontal bar at rest");
    assert!(bar.absolute_position().y >= strip.absolute_position().y + strip.size().height);
    assert!((bar.size().width - strip.size().width).abs() < 0.5);
    assert!(bar.size().height > 0.0);

    // Wheel convention: a sideways wheel moves the row with the delta (the
    // content follows it); a plain vertical wheel is the page's, not the row's.
    let first = || find("Frame 1").expect("first card").absolute_position().x;
    let at = strip.absolute_position();
    let over = LogicalPosition::new(at.x + 200.0, at.y + 40.0);
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved { position: over });
    let rest = first();
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position: over,
            delta_x: 0.0,
            delta_y: -90.0,
        });
    assert_eq!(first(), rest, "a vertical wheel leaves the row to the page");
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position: over,
            delta_x: -90.0,
            delta_y: 0.0,
        });
    assert!(
        (first() - (rest - 90.0)).abs() < 1.0,
        "a sideways wheel-down moves the row left"
    );
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position: over,
            delta_x: 90.0,
            delta_y: 0.0,
        });
    assert!((first() - rest).abs() < 1.0, "and back the other way");
}

/// The frameless window has no OS close button, so the splash must not cover
/// the title strip: start-up would otherwise show the window controls but put
/// them out of sight, and the "Starting" crumb would be painted under the
/// splash. The overlay starts at the strip's bottom edge.
#[test]
fn the_splash_starts_under_the_title_strip() {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    let app = window();
    app.global::<crate::Shell>().set_splash(true);
    app.window()
        .set_size(slint::LogicalSize::new(1440.0, 920.0));
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(0.0, 0.0),
        });
    let splash = ElementHandle::find_by_accessible_label(&app, "Starting Conrod")
        .find(|element| element.accessible_role() == Some(AccessibleRole::Text))
        .expect("the splash is up");
    let at = splash.absolute_position();
    let size = splash.size();
    assert!(
        (at.y - 40.0).abs() < 0.5,
        "the splash starts below the strip: y {}",
        at.y
    );
    assert!(
        (size.height - 880.0).abs() < 0.5,
        "the splash covers the stage, not the strip: h {}",
        size.height
    );
    let minimise = ElementHandle::find_by_accessible_label(&app, "Minimise")
        .next()
        .expect("the window controls are drawn");
    assert!(
        minimise.absolute_position().y < 40.0,
        "the strip stays above the splash: Minimise y {}",
        minimise.absolute_position().y
    );
}
