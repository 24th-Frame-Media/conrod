//! Lightroom's requests (#64): what the plug-in leaves in `bridge\in` --
//! "Cull in Conrod", "Show this photo in Conrod", "Get results from Conrod".
//!
//! Fetched at start, when a second launch asks for the window, and every
//! 2 s while the Lightroom setting is on, on the command pool (never the UI
//! thread). An import fills the Import sheet in and raises it; nothing is
//! scanned until the photographer presses Start there. An album whose
//! Lightroom scan finished is announced once: "Ready for Lightroom. In
//! Lightroom, press Get results."

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use conrod_view::i18n::t;
use serde_json::{json, Value};
use slint::ComponentHandle;

use crate::bridge::exec::Exec;
use crate::screens::{import, programs};
use crate::{tray, App};

/// How often waiting requests are fetched while the Lightroom setting is on.
const POLL: Duration = Duration::from_secs(2);

struct Requests {
    exec: Rc<RefCell<Option<Exec>>>,
    fetching: Cell<bool>,
    /// (album, results time) already announced as ready.
    announced: RefCell<HashSet<(i64, String)>>,
    timer: slint::Timer,
}

thread_local! {
    static CTL: RefCell<Option<Rc<Requests>>> = const { RefCell::new(None) };
}

fn with_ctl<R>(work: impl FnOnce(&Rc<Requests>) -> R) -> Option<R> {
    CTL.with(|slot| slot.borrow().clone()).map(|ctl| work(&ctl))
}

fn words(text: &str) -> String {
    t(text, None, None)
}

fn photos(count: i64) -> String {
    if count == 1 {
        t("1 photo", None, None)
    } else {
        t(
            "{count} photos",
            Some(&[("count", count.to_string())]),
            None,
        )
    }
}

/// Wire the poll. The engine's command pool may not be open yet; fetches
/// wait for it inside the call.
pub fn install(app: &App, exec: Rc<RefCell<Option<Exec>>>) {
    let ctl = Rc::new(Requests {
        exec,
        fetching: Cell::new(false),
        announced: RefCell::new(HashSet::new()),
        timer: slint::Timer::default(),
    });
    CTL.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));
    let weak = app.as_weak();
    ctl.timer.start(slint::TimerMode::Repeated, POLL, move || {
        if programs::lightroom_on() {
            if let Some(app) = weak.upgrade() {
                fetch(&app);
            }
        }
    });
    // At start: a request may have been waiting since before this run. With
    // no engine pool yet this is a no-op and the timer's first tick catches it.
    fetch(app);
}

/// Fetch now: a second launch asked for the window.
pub fn fetch_now(app: &App) {
    fetch(app);
}

fn fetch(app: &App) {
    with_ctl(|ctl| {
        if ctl.fetching.replace(true) {
            return;
        }
        let pool = ctl.exec.borrow().clone();
        let pool = pool.borrow();
        if let Some(exec) = pool.as_ref() {
            exec.call(app, "lightroom_requests", json!({}), |app, reply| {
                with_ctl(|ctl| ctl.fetching.set(false));
                if let Ok(value) = reply {
                    handle(&app, &value);
                }
            });
        } else {
            ctl.fetching.set(false);
        }
    });
}

fn handle(app: &App, value: &Value) {
    if let Some(requests) = value["requests"].as_array() {
        for request in requests {
            match request["kind"].as_str() {
                Some("import") => on_import(app, request),
                Some("open") => on_open(app, request),
                _ => {} // results: the package is written; albums.json says so
            }
        }
    }
    if let Some(ready) = value["ready"].as_array() {
        with_ctl(|ctl| {
            let mut announced = ctl.announced.borrow_mut();
            for album in ready {
                let key = (
                    album["jobId"].as_i64().unwrap_or(-1),
                    album["resultsAt"].as_str().unwrap_or_default().to_string(),
                );
                if announced.insert(key) {
                    crate::toast(
                        app,
                        &words("Ready for Lightroom. In Lightroom, press Get results."),
                        false,
                    );
                }
            }
        });
    }
}

fn on_import(app: &App, request: &Value) {
    tray::focus(app);
    let source_name = request["source"]["name"].as_str().unwrap_or_default();
    let count = request["photoCount"].as_i64().unwrap_or(0);
    let folder_name = request["folders"][0]["path"]
        .as_str()
        .unwrap_or_default()
        .trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or_default();
    let named = if source_name.is_empty() {
        folder_name
    } else {
        source_name
    };
    if let Some(missing) = request["missing"].as_array().filter(|m| !m.is_empty()) {
        let drive = missing[0]["drive"].as_str().unwrap_or_default();
        let said = if drive.is_empty() {
            words("Conrod cannot reach this folder. Check that it is connected, then ask Lightroom again.")
        } else {
            t(
                "This folder is on drive {drive}, which Conrod cannot reach. Connect it, then ask Lightroom again.",
                Some(&[("drive", drive)]),
                None,
            )
        };
        crate::toast(app, &said, true);
    }
    // Already an album: open it instead of the import sheet.
    if let Some(album) = request["album"].as_object() {
        let job =
            i32::try_from(album["jobId"].as_i64().unwrap_or(-1)).unwrap_or(-1);
        let label = album["label"].as_str().unwrap_or_default().to_string();
        let fresh = album["fresh"].as_i64().unwrap_or(0);
        if job >= 0 {
            app.global::<crate::Shell>().invoke_open_job(job);
        }
        if fresh > 0 {
            let root = request["root"].as_str().unwrap_or_default().to_string();
            let origin = source_name.to_string();
            let recursive = request["recursive"].as_bool().unwrap_or(true);
            let weak = app.as_weak();
            crate::dialogs::confirm(
                app,
                &words("Already in Conrod"),
                &format!(
                    "{} {}",
                    t(
                        "{label} is already in Conrod, with {fresh} new {photos}.",
                        Some(&[
                            ("label", label),
                            ("fresh", fresh.to_string()),
                            (
                                "photos",
                                if fresh == 1 { "photo" } else { "photos" }.to_string(),
                            ),
                        ]),
                        None,
                    ),
                    words("Add them?")
                ),
                &words("Add photos"),
                false,
                move |go| {
                    if go {
                        if let Some(app) = weak.upgrade() {
                            scan_with(app, &root, recursive, &origin);
                        }
                    }
                },
            );
        }
        return;
    }
    let leave_out: Vec<String> = request["leaveOut"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let line = t(
        "From Lightroom: {photos} in {name}",
        Some(&[("photos", photos(count)), ("name", named.to_string())]),
        None,
    );
    import::fill_from_lightroom(
        app,
        request["root"].as_str().unwrap_or_default(),
        request["recursive"].as_bool().unwrap_or(true),
        source_name,
        source_name,
        &leave_out,
        &line,
    );
}

/// Start the scan of a folder that is already an album, for the new photos:
/// the photographer's Start press, asked for by the confirm above.
fn scan_with(app: &App, root: &str, recursive: bool, origin: &str) {
    with_ctl(|ctl| {
        let pool = ctl.exec.borrow().clone();
        let pool = pool.borrow();
        if let Some(exec) = pool.as_ref() {
            let mut args = json!({
                "root": root,
                "stage": "all",
                "recursive": recursive,
            });
            if !origin.trim().is_empty() {
                args["lightroomOrigin"] = json!(origin);
            }
            exec.call(app, "scan", args, |app, reply| {
                if let Ok(value) = reply {
                    if let Some(job) = value["jobId"].as_i64() {
                        app.global::<crate::Shell>()
                            .invoke_open_scan(i32::try_from(job).unwrap_or(-1));
                    }
                }
            });
        }
    });
}

fn on_open(app: &App, request: &Value) {
    tray::focus(app);
    let job = request["jobId"].as_i64();
    if let Some(job) = job.filter(|job| *job >= 0) {
        app.global::<crate::Shell>()
            .invoke_open_job(i32::try_from(job).unwrap_or(-1));
        if let Some(image) = request["imageId"].as_i64() {
            crate::screens::review::open_in_loupe(app, image);
        }
        return;
    }
    let folder = request["folder"].as_str().unwrap_or_default().to_string();
    let weak = app.as_weak();
    crate::dialogs::confirm(
        app,
        &words("Not in Conrod yet"),
        &words("That photo is not in Conrod yet. Import its folder?"),
        &words("Import folder"),
        false,
        move |go| {
            if go {
                if let Some(app) = weak.upgrade() {
                    import::fill_from_lightroom(app, &folder, true, "", "", &[], "");
                }
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;
    use serde_json::json;
    use slint::{ComponentHandle, Model};

    fn window() -> App {
        testing::backend();
        let app = testing::window();
        crate::dialogs::install(&app);
        app
    }

    #[test]
    fn an_import_request_fills_the_sheet_but_starts_nothing() {
        let app = window();
        crate::screens::import::install(&app, None, false, None);
        let value = json!({
            "requests": [{
                "kind": "import",
                "source": {"type": "collection", "name": "Bathurst Friday"},
                "root": "/photos/bathurst",
                "recursive": true,
                "photoCount": 812,
                "leaveOut": ["raw/skip.CR3"],
                "missing": [],
                "album": null,
            }],
            "ready": [],
        });
        handle(&app, &value);
        let state = app.global::<crate::ImportState>();
        assert_eq!(state.get_folder(), "/photos/bathurst");
        assert_eq!(state.get_album(), "Bathurst Friday");
        assert_eq!(
            state.get_from_lightroom(),
            "From Lightroom: 812 photos in Bathurst Friday"
        );
        assert!(state.get_open(), "the sheet is up");
        assert_eq!(
            state.get_last_command(),
            "",
            "nothing was sent to the engine: no scan starts by itself"
        );
    }

    #[test]
    fn a_typed_draft_is_asked_about_first_and_kept_on_cancel() {
        let app = window();
        crate::screens::import::install(&app, None, false, None);
        let state = app.global::<crate::ImportState>();
        state.invoke_folder_edited("/my/typed/folder".into());
        assert!(import::draft_is_typed(&app));
        import::fill_from_lightroom(&app, "/photos/bathurst", true, "Bathurst", "", &[], "");
        assert!(app.get_confirm_open(), "the fill asks first");
        assert_eq!(state.get_folder(), "/my/typed/folder", "the draft stands");
        app.invoke_confirm_answered(false);
        assert_eq!(
            state.get_folder(),
            "/my/typed/folder",
            "cancel keeps what was typed"
        );
    }

    #[test]
    fn a_known_album_opens_instead_of_the_sheet() {
        let app = window();
        crate::screens::import::install(&app, None, false, None);
        let value = json!({
            "requests": [{
                "kind": "import",
                "source": {"type": "folder", "name": "Day one"},
                "root": "/photos/day",
                "recursive": true,
                "photoCount": 3,
                "leaveOut": [],
                "missing": [],
                "album": {"jobId": 7, "label": "Day one", "fresh": 0},
            }],
            "ready": [],
        });
        let opened = Rc::new(Cell::new(-1i32));
        app.global::<crate::Shell>().on_open_job({
            let opened = opened.clone();
            move |id| opened.set(id)
        });
        handle(&app, &value);
        assert_eq!(opened.get(), 7, "the album opens");
        assert!(
            !app.global::<crate::ImportState>().get_open(),
            "the import sheet stays down"
        );
    }

    #[test]
    fn a_finished_lightroom_scan_is_announced_once() {
        let app = window();
        crate::screens::import::install(&app, None, false, None);
        // The poller must exist for its announced set.
        CTL.with(|slot| {
            *slot.borrow_mut() = Some(Rc::new(Requests {
                exec: Rc::new(RefCell::new(None)),
                fetching: Cell::new(false),
                announced: RefCell::new(HashSet::new()),
                timer: slint::Timer::default(),
            }))
        });
        let value = json!({
            "requests": [],
            "ready": [{"jobId": 4, "label": "Day one", "resultsAt": "2026-11-19T16:00:00Z"}],
        });
        handle(&app, &value);
        handle(&app, &value);
        let toasts = app.global::<crate::Shell>().get_toasts();
        let texts: Vec<String> = (0..toasts.row_count())
            .filter_map(|at| toasts.row_data(at))
            .map(|note| note.text.to_string())
            .collect();
        assert_eq!(
            texts,
            ["Ready for Lightroom. In Lightroom, press Get results."],
            "said once, in exactly these words"
        );
        CTL.with(|slot| *slot.borrow_mut() = None);
    }

    #[test]
    fn a_missing_drive_is_named() {
        let app = window();
        crate::screens::import::install(&app, None, false, None);
        let value = json!({
            "requests": [{
                "kind": "import",
                "source": {"type": "folder", "name": "Shoot"},
                "root": "D:\\Photos\\Shoot",
                "recursive": true,
                "photoCount": 0,
                "leaveOut": [],
                "missing": [{"path": "D:\\Photos\\Shoot", "drive": "D:"}],
                "album": null,
            }],
            "ready": [],
        });
        handle(&app, &value);
        let toasts = app.global::<crate::Shell>().get_toasts();
        let toast: Vec<String> = (0..toasts.row_count())
            .filter_map(|at| toasts.row_data(at))
            .map(|note| note.text.to_string())
            .collect();
        assert!(
            toast.iter().any(|text| text.contains("D:")),
            "the drive is named: {toast:?}"
        );
        assert!(
            app.global::<crate::ImportState>().get_open(),
            "the sheet is still filled in for the photographer to fix"
        );
    }
}
