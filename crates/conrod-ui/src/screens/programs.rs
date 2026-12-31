//! The photo programs beside Conrod: which of them the window speaks of, and
//! opening photos in Greycard.
//!
//! The engine looks for them when it opens and again when Settings comes to
//! them. Every screen goes by [`known`], or by the `Programs` global in the
//! markup, so a program nobody has is named nowhere.

use std::cell::RefCell;
use std::rc::Rc;

use conrod_view::engine_text::engine_text_str;
use conrod_view::programs::{Programs as Found, GREYCARD_SITE};
use serde_json::{json, Value};
use slint::ComponentHandle;

use crate::bridge::exec::Exec;
use crate::screens::{review_top, settings};
use crate::{job_board, App, Programs};

type Pool = Rc<RefCell<Option<Exec>>>;

thread_local! {
    static KNOWN: RefCell<Found> = RefCell::default();
    static POOL: RefCell<Option<Pool>> = const { RefCell::new(None) };
    /// The Lightroom setting (`lightroom_bridge`) as last saved: the plug-in
    /// is in Lightroom and Conrod listens for its requests.
    static BRIDGE_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether Conrod should listen for Lightroom's requests: the plug-in is
/// installed (`lightroom_bridge`), or the photographer said Lightroom is
/// used here (`use_lightroom`).
pub fn lightroom_on() -> bool {
    BRIDGE_ON.with(std::cell::Cell::get) || known().lightroom.asked
}

pub fn install(app: &App, exec: Pool) {
    POOL.with(|slot| *slot.borrow_mut() = Some(exec));
    app.global::<Programs>().on_get_greycard(|| {
        if let Err(error) = crate::open::open_url(GREYCARD_SITE) {
            eprintln!("Conrod: could not open {GREYCARD_SITE}: {error}");
        }
    });
}

fn call(
    app: &App,
    action: &str,
    args: Value,
    done: impl FnOnce(&App, anyhow::Result<Value>) + Send + 'static,
) {
    let Some(pool) = POOL.with(|slot| slot.borrow().clone()) else {
        return;
    };
    let pool = pool.borrow();
    if let Some(exec) = pool.as_ref() {
        exec.call(app, action.to_string(), args, done);
    }
}

/// What is known of them now: none, until the engine has looked.
pub fn known() -> Found {
    KNOWN.with(|known| known.borrow().clone())
}

/// Have the engine look for them.
pub fn look(app: &App) {
    call(app, "programs", json!({}), |app, reply| {
        match reply.and_then(|found| Ok(serde_json::from_value::<Found>(found)?)) {
            Ok(found) => set(app, found),
            Err(error) => eprintln!("Conrod: could not look for photo programs: {error}"),
        }
    });
}

/// Tell the window what is here.
pub fn set(app: &App, found: Found) {
    let state = app.global::<Programs>();
    state.set_lightroom(found.lightroom.used());
    state.set_lightroom_found(found.lightroom.found);
    state.set_greycard(found.greycard.ui_found);
    state.set_greycard_found(found.greycard.found());
    state.set_greycard_cli(found.greycard.cli_found);
    state.set_greycard_line(found.greycard.line().into());
    state.set_darktable(found.darktable.ui_found);
    state.set_darktable_found(found.darktable.found);
    let new = KNOWN.with(|known| *known.borrow() != found);
    if new {
        KNOWN.with(|known| *known.borrow_mut() = found);
        settings::programs_changed(app);
        review_top::programs_changed();
    }
}

/// The settings were saved, and one of them says that Lightroom is used on
/// another computer.
pub(super) fn settings_saved(app: &App, settings: &Value) {
    if let Some(on) = settings.get("lightroom_bridge").and_then(Value::as_bool) {
        BRIDGE_ON.with(|slot| slot.set(on));
    }
    let Some(asked) = settings.get("use_lightroom").and_then(Value::as_bool) else {
        return;
    };
    let mut found = known();
    if found.lightroom.asked != asked {
        found.lightroom.asked = asked;
        set(app, found);
    }
}

/// Open a photo or a folder in Lightroom Classic, Greycard, or darktable.
pub fn open_in(app: &App, program: &str, path: &str) {
    let label = match program {
        "lightroom" => "Lightroom",
        "darktable" => "darktable",
        _ => "Greycard",
    };
    let is_lightroom = program == "lightroom";
    call(
        app,
        "open_in_program",
        json!({ "program": program, "path": path }),
        move |app, reply| match reply {
            Ok(_) if is_lightroom => {
                crate::toast(
                    app,
                    &conrod_view::i18n::t(
                        "Sent to Lightroom. Open Conrod in Lightroom to show it.",
                        None,
                        None,
                    ),
                    false,
                );
            }
            Ok(_) => {}
            Err(error) => {
                crate::toast(
                    app,
                    &format!("{label}: {}", engine_text_str(&error.to_string())),
                    true,
                );
            }
        },
    );
}

/// Open a photo or a folder in Greycard.
pub fn open(app: &App, path: &str) {
    open_in(app, "greycard", path);
}

/// Open an album's folder in the chosen program.
pub fn open_album_in(app: &App, program: &str, album: i64) {
    if let Some(job) = job_board::rows().into_iter().find(|job| job.id == album) {
        open_in(app, program, &job.root);
    }
}

/// Open an album's folder in Greycard.
pub fn open_album(app: &App, album: i64) {
    open_album_in(app, "greycard", album);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;

    #[test]
    fn a_program_is_spoken_of_once_it_is_known_to_be_used() {
        let app = window();
        let state = app.global::<Programs>();
        assert!(!state.get_lightroom() && !state.get_greycard());
        assert_eq!(state.get_greycard_line(), "Checking…");
        let found = |value: Value| serde_json::from_value::<Found>(value).unwrap();
        set(&app, Found::default());
        assert!(state.get_greycard_line().starts_with("Not installed."));
        settings_saved(&app, &json!({ "use_lightroom": true }));
        assert!(state.get_lightroom() && !state.get_lightroom_found());
        assert!(known().lightroom.asked);
        set(
            &app,
            found(json!({
                "lightroom": { "found": true, "asked": false, "plugin": true },
                "greycard": { "cli_found": true, "cli_version": "greycard 0.13.1", "ui_found": false },
            })),
        );
        assert!(state.get_lightroom() && state.get_lightroom_found());
        // Its command alone opens nothing, but a preset can still be applied.
        assert!(state.get_greycard_found() && !state.get_greycard());
        assert!(state.get_greycard_cli());
        // Settings without the key, as a save of something else answers, change
        // nothing.
        settings_saved(&app, &json!({}));
        assert!(known().lightroom.found);
    }
}
