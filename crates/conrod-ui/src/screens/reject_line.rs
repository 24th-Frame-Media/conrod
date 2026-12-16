//! Put the library's reject line on an album that is already scanned.
//!
//! The album keeps the line it was scanned with. This asks the engine how many
//! photos the current line would move, asks the person, then moves them. The
//! engine reads no photo, so it is quick, but it still runs off the window's
//! thread and the caller shows a spinner meanwhile.
use std::sync::Arc;

use conrod_view::reject_line as words;
use slint::ComponentHandle;

use crate::bridge::api::Api;
use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::App;

/// What a change of line is doing, told to the screen that asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    Busy(bool),
    /// The album's cull moved: read it again.
    Changed,
    Failed(String),
}

/// The album's line beside the library's, for a banner or a row.
pub fn fetch(
    app: &App,
    exec: &Exec,
    album: i64,
    done: fn(&App, i64, Option<words::Line>),
) {
    exec.run(
        app,
        move |engine| {
            Api::new(engine)
                .reject_line(album)
                .ok()
                .and_then(|reply| words::Line::from_reply(&reply))
        },
        move |app, line| done(app, album, line),
    );
}

/// Count, ask, then apply. `restore` goes back to the album's earlier line.
pub fn change(
    app: &App,
    exec: &Exec,
    album: i64,
    restore: bool,
    on: fn(&App, i64, Progress),
) {
    on(app, album, Progress::Busy(true));
    exec.run_or(
        app,
        move |engine| {
            let reply = Api::new(engine.clone()).recull(album, false, restore);
            (engine, reply)
        },
        move |app, (engine, reply)| {
            on(app, album, Progress::Busy(false));
            match reply {
                Err(error) => on(app, album, Progress::Failed(error.to_string())),
                Ok(count) => ask(app, engine, album, restore, &count, on),
            }
        },
        move |app| {
            on(app, album, Progress::Busy(false));
            on(
                app,
                album,
                Progress::Failed("The engine stopped before it could answer.".into()),
            );
        },
    );
}

fn ask(
    app: &App,
    engine: Arc<dyn EngineApi>,
    album: i64,
    restore: bool,
    count: &serde_json::Value,
    on: fn(&App, i64, Progress),
) {
    if count["differs"] != serde_json::json!(true) {
        on(app, album, Progress::Changed);
        return;
    }
    let target = count["targetStars"].as_i64().unwrap_or_default();
    let changed = count["changed"].as_u64().unwrap_or_default() as usize;
    let (title, text, button) = words::confirm(target, changed, restore);
    let weak = app.as_weak();
    crate::dialogs::confirm(app, &title, &text, &button, false, move |yes| {
        if let (true, Some(app)) = (yes, weak.upgrade()) {
            apply(&app, engine, album, restore, on);
        }
    });
}

fn apply(
    app: &App,
    engine: Arc<dyn EngineApi>,
    album: i64,
    restore: bool,
    on: fn(&App, i64, Progress),
) {
    on(app, album, Progress::Busy(true));
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let reply = Api::new(engine).recull(album, true, restore);
        let _ = weak.upgrade_in_event_loop(move |app| {
            on(&app, album, Progress::Busy(false));
            match reply {
                Ok(_) => on(&app, album, Progress::Changed),
                Err(error) => on(&app, album, Progress::Failed(error.to_string())),
            }
        });
    });
}
