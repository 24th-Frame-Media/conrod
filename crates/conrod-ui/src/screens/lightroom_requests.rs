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
    /// (album, results time) already announced as ready. Seeded silently
    /// from the first fetch: only scans finishing in THIS run are announced.
    announced: RefCell<HashSet<(i64, String)>>,
    baselined: Cell<bool>,
    /// Taken request files already presented (until the engine files them).
    presented: RefCell<HashSet<String>>,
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

/// Wire the poll. The engine's command pool may not be open yet; fetches
/// wait for it inside the call.
pub fn install(app: &App, exec: Rc<RefCell<Option<Exec>>>) {
    let ctl = Rc::new(Requests {
        exec,
        fetching: Cell::new(false),
        announced: RefCell::new(HashSet::new()),
        baselined: Cell::new(false),
        presented: RefCell::new(HashSet::new()),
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
        let pool = ctl.exec.clone();
        let pool = pool.borrow();
        if let Some(exec) = pool.as_ref() {
            exec.call(app, "lightroom_requests", json!({}), |app, reply| {
                with_ctl(|ctl| ctl.fetching.set(false));
                if let Ok(value) = reply {
                    handle(app, &value);
                }
            });
        } else {
            ctl.fetching.set(false);
        }
    });
}

/// Confirm to the engine that the window acted on this taken request: only
/// now is it filed away, so an unanswered request survives a restart.
fn ack(app: &App, file: &str) {
    if file.is_empty() {
        return;
    }
    with_ctl(|ctl| {
        ctl.presented.borrow_mut().remove(file);
        let pool = ctl.exec.clone();
        let pool = pool.borrow();
        if let Some(exec) = pool.as_ref() {
            exec.call(
                app,
                "lightroom_requests_ack",
                json!({ "files": [file] }),
                |_, _| {},
            );
        }
    });
}

fn handle(app: &App, value: &Value) {
    if let Some(requests) = value["requests"].as_array() {
        for request in requests {
            // A taken request is presented until it is filed away; never
            // present the same one twice in a run.
            let file = request["file"].as_str().unwrap_or_default().to_string();
            let fresh =
                with_ctl(|ctl| ctl.presented.borrow_mut().insert(file.clone())).unwrap_or(true);
            if !fresh {
                continue;
            }
            match request["kind"].as_str() {
                Some("import") => on_import(app, request),
                Some("open") => on_open(app, request),
                // results: the package is written; albums.json says so.
                _ => ack(app, &file),
            }
        }
    }
    if let Some(ready) = value["ready"].as_array() {
        with_ctl(|ctl| {
            let mut announced = ctl.announced.borrow_mut();
            let mut new_ready = false;
            for album in ready {
                let key = (
                    album["jobId"].as_i64().unwrap_or(-1),
                    album["resultsAt"].as_str().unwrap_or_default().to_string(),
                );
                if announced.insert(key) && ctl.baselined.get() {
                    new_ready = true;
                }
            }
            // The first fetch only remembers what was already ready: albums
            // from earlier runs are not announced again at every start.
            ctl.baselined.set(true);
            if new_ready {
                crate::toast(
                    app,
                    &words("Ready for Lightroom. In Lightroom, press Get results."),
                    false,
                );
            }
        });
    }
}

fn on_import(app: &App, request: &Value) {
    let file = request["file"].as_str().unwrap_or_default().to_string();
    // Photos on several drives: say so and stop. Nothing half-started, no
    // sheet filled in, no album opened.
    if request["error"].as_str() == Some("drives") {
        let drives: Vec<String> = request["drives"]
            .as_array()
            .map(|list| {
                list.iter()
                    .filter_map(|drive| drive.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        crate::toast(
            app,
            &t(
                "These photos are on {count} drives ({drives}). Conrod can cull one drive at a time. Select the photos of one drive in Lightroom and try again.",
                Some(&[
                    ("count", drives.len().to_string()),
                    ("drives", drives.join(" and ")),
                ]),
                None,
            ),
            true,
        );
        ack(app, &file);
        return;
    }
    // A folder that cannot be reached: say which drive is missing and stop.
    if let Some(missing) = request["missing"].as_array().filter(|m| !m.is_empty()) {
        let drive = missing[0]["drive"].as_str().unwrap_or_default();
        let said = if drive.is_empty() {
            words("Conrod cannot reach this folder. Check that it is connected, then ask Lightroom again.")
        } else {
            t(
                "This folder is on drive {drive}, which Conrod cannot reach. Connect it, then ask Lightroom again.",
                Some(&[("drive", drive.to_string())]),
                None,
            )
        };
        crate::toast(app, &said, true);
        ack(app, &file);
        return;
    }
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
    let only_photos: Vec<String> = request["onlyPhotos"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    // Already an album: open it instead of the import sheet.
    if let Some(album) = request["album"].as_object() {
        let job = i32::try_from(album["jobId"].as_i64().unwrap_or(-1)).unwrap_or(-1);
        let label = album["label"].as_str().unwrap_or_default().to_string();
        let fresh = album["fresh"].as_i64().unwrap_or(0);
        if job >= 0 {
            app.global::<crate::Shell>().invoke_open_job(job);
        }
        if fresh > 0 {
            let root = request["root"].as_str().unwrap_or_default().to_string();
            let origin = source_name.to_string();
            let recursive = request["recursive"].as_bool().unwrap_or(true);
            let only = only_photos.clone();
            let weak = app.as_weak();
            let weak_ack = app.as_weak();
            let file_ack = file.clone();
            crate::dialogs::confirm(
                app,
                &words("Already in Conrod"),
                &if fresh == 1 {
                    t(
                        "{label} is already in Conrod, with 1 new photo. Add it?",
                        Some(&[("label", label)]),
                        None,
                    )
                } else {
                    t(
                        "{label} is already in Conrod, with {fresh} new photos. Add them?",
                        Some(&[("label", label), ("fresh", fresh.to_string())]),
                        None,
                    )
                },
                &words("Add photos"),
                false,
                move |go| {
                    if let Some(app) = weak.upgrade() {
                        if go {
                            scan_with(&app, &root, recursive, &origin, &only);
                        }
                    }
                    if let Some(app) = weak_ack.upgrade() {
                        ack(&app, &file_ack);
                    }
                    let _ = &weak;
                },
            );
        } else {
            ack(app, &file);
        }
        return;
    }
    let line = if count == 1 {
        t(
            "From Lightroom: 1 photo in {name}",
            Some(&[("name", named.to_string())]),
            None,
        )
    } else {
        t(
            "From Lightroom: {count} photos in {name}",
            Some(&[("count", count.to_string()), ("name", named.to_string())]),
            None,
        )
    };
    let weak = app.as_weak();
    let file_ack = file.clone();
    import::fill_from_lightroom(
        app,
        request["root"].as_str().unwrap_or_default(),
        request["recursive"].as_bool().unwrap_or(true),
        source_name,
        source_name,
        &only_photos,
        &line,
        move || {
            if let Some(app) = weak.upgrade() {
                ack(&app, &file_ack);
            }
        },
    );
}

/// Start the scan of a folder that is already an album, for the new photos:
/// the photographer's Start press, asked for by the confirm above. For a
/// collection or selection only the sent photos are added (`only_photos`).
fn scan_with(app: &App, root: &str, recursive: bool, origin: &str, only_photos: &[String]) {
    with_ctl(|ctl| {
        let pool = ctl.exec.clone();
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
            if !only_photos.is_empty() {
                args["onlyPhotos"] = json!(only_photos);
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
    let file = request["file"].as_str().unwrap_or_default().to_string();
    tray::focus(app);
    let job = request["jobId"].as_i64();
    if let Some(job) = job.filter(|job| *job >= 0) {
        app.global::<crate::Shell>()
            .invoke_open_job(i32::try_from(job).unwrap_or(-1));
        if let Some(image) = request["imageId"].as_i64() {
            crate::screens::review::open_in_loupe(app, image);
        }
        ack(app, &file);
        return;
    }
    let folder = request["folder"].as_str().unwrap_or_default().to_string();
    let weak = app.as_weak();
    let weak_ack = app.as_weak();
    let file_ack = file.clone();
    crate::dialogs::confirm(
        app,
        &words("Not in Conrod yet"),
        &words("That photo is not in Conrod yet. Import its folder?"),
        &words("Import folder"),
        false,
        move |go| {
            if go {
                if let Some(app) = weak.upgrade() {
                    import::fill_from_lightroom(&app, &folder, true, "", "", &[], "", || {});
                }
            }
            if let Some(app) = weak_ack.upgrade() {
                ack(&app, &file_ack);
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
                "file": "import-bathurst-friday-1.json",
                "source": {"type": "collection", "name": "Bathurst Friday"},
                "root": "/photos/bathurst",
                "recursive": true,
                "photoCount": 812,
                "onlyPhotos": ["/photos/bathurst/keep.CR3"],
                "missingPhotos": 0,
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
            state.get_action_label(),
            "Start",
            "the word the plug-in tells the photographer to press"
        );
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
        let answered = Rc::new(Cell::new(false));
        import::fill_from_lightroom(&app, "/photos/bathurst", true, "Bathurst", "", &[], "", {
            let answered = answered.clone();
            move || answered.set(true)
        });
        assert!(app.get_confirm_open(), "the fill asks first");
        assert_eq!(state.get_folder(), "/my/typed/folder", "the draft stands");
        assert!(
            !answered.get(),
            "the request is not confirmed away before the answer"
        );
        app.invoke_confirm_answered(false);
        assert_eq!(
            state.get_folder(),
            "/my/typed/folder",
            "cancel keeps what was typed"
        );
        assert!(answered.get(), "the answer confirms the request away");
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
                baselined: Cell::new(false),
                presented: RefCell::new(HashSet::new()),
                timer: slint::Timer::default(),
            }))
        });
        let texts = |app: &App| {
            let toasts = app.global::<crate::Shell>().get_toasts();
            (0..toasts.row_count())
                .filter_map(|at| toasts.row_data(at))
                .map(|note| note.text.to_string())
                .collect::<Vec<_>>()
        };
        // Ready since before this run: remembered, not announced.
        let before = json!({
            "requests": [],
            "ready": [{"jobId": 4, "label": "Day one", "resultsAt": "2026-11-19T16:00:00Z"}],
        });
        handle(&app, &before);
        assert!(texts(&app).is_empty(), "earlier runs stay quiet");
        // A scan finishes in this run (two at once: still one message).
        let during = json!({
            "requests": [],
            "ready": [
                {"jobId": 4, "label": "Day one", "resultsAt": "2026-11-20T16:00:00Z"},
                {"jobId": 5, "label": "Day two", "resultsAt": "2026-11-20T16:01:00Z"},
            ],
        });
        handle(&app, &during);
        handle(&app, &during);
        assert_eq!(
            texts(&app),
            ["Ready for Lightroom. In Lightroom, press Get results."],
            "said once for this run's finished scans, in exactly these words"
        );
        CTL.with(|slot| *slot.borrow_mut() = None);
    }

    #[test]
    fn a_missing_drive_is_named_and_nothing_opens() {
        let app = window();
        crate::screens::import::install(&app, None, false, None);
        let value = json!({
            "requests": [{
                "kind": "import",
                "file": "import-shoot-1.json",
                "source": {"type": "folder", "name": "Shoot"},
                "root": "D:\\Photos\\Shoot",
                "recursive": true,
                "photoCount": 0,
                "onlyPhotos": [],
                "missingPhotos": 0,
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
            !app.global::<crate::ImportState>().get_open(),
            "the message is shown and nothing else opens"
        );
        assert_eq!(
            app.global::<crate::ImportState>().get_folder(),
            "",
            "the sheet is not filled in either"
        );
    }

    #[test]
    fn photos_on_two_drives_are_refused_with_the_exact_sentence() {
        let app = window();
        crate::screens::import::install(&app, None, false, None);
        let value = json!({
            "requests": [{
                "kind": "import",
                "file": "import-two-drives.json",
                "error": "drives",
                "drives": ["D:", "E:"],
                "source": {"type": "selection", "name": "Picks"},
                "photoCount": 2,
                "onlyPhotos": [],
                "missingPhotos": 0,
                "missing": [],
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
        assert_eq!(
            toast,
            ["These photos are on 2 drives (D: and E:). Conrod can cull one drive at a time. Select the photos of one drive in Lightroom and try again."]
        );
        assert!(
            !app.global::<crate::ImportState>().get_open(),
            "nothing is half-started"
        );
    }
}
