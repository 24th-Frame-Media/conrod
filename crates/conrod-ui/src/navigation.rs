//! Where the window is, what it says above the stage, and when start-up hands
//! over.
//!
//! The page ids are the `// PAGE:<id>` markers in `ui/app.slint`: each slot in
//! the window is switched by `AppState.page`, so a page id named here and a
//! marker there are the same contract. `SHEETS` is the matching list for the
//! sheet layer. Crumbs follow `frontend/src/App.tsx`: Library › Album › Photo,
//! with Settings and the worker pages hanging off the same root.

use conrod_view::i18n::{t, tx};
use conrod_view::navigation::{review_after_scan, ScanOutcome};

/// One page in the window. `Splash` and `Shell` are the command line's QA
/// states (the splash is an overlay over Library in React, and `shell` is the
/// bare structure), `Kit` is the control gallery. The rest are the `// PAGE:`
/// slots the screen lanes fill.
///
/// Loupe and Compare are not pages: React keeps them as Review views
/// (`Review.tsx:56,436`), so `Page::parse("loupe")` is a Review route with the
/// loupe view (`route`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    Splash,
    /// The bare shell: every page slot empty, for a structure snapshot.
    Shell,
    Library,
    Review,
    Scan,
    Identify,
    Known,
    Benchmark,
    Settings,
    Kit,
    /// The stack grid's QA page (`--page stacks-demo`), as Grid's demo is.
    StacksDemo,
    /// The review grid's QA page (`--page grid-demo`): the mock album as a
    /// contact sheet.
    GridDemo,
    /// The loupe's QA page (`--page loupe-demo`): the viewer over the mock
    /// frames.
    LoupeDemo,
    /// The AI settings card's QA page (`--page ai-settings`).
    AiSettings,
    /// The Import sheet's demo (`--page import`, `--sheet import`).
    Import,
    /// The detections panel's QA page (`--page detections`): the Review
    /// inspector's Subjects tab alone, until L42 hosts it.
    Detections,
}

/// A page and, for a Review route, which of its views shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Route {
    pub page: Page,
    /// "grid" or "loupe" for Review; "" for every other page.
    pub view: &'static str,
}

impl Page {
    /// The ids the `// PAGE:` markers and `--page` use.
    #[cfg(test)]
    pub const SLOTS: [Page; 7] = [
        Page::Library,
        Page::Review,
        Page::Scan,
        Page::Identify,
        Page::Known,
        Page::Benchmark,
        Page::Settings,
    ];

    pub const ALL: [Page; 16] = [
        Page::Splash,
        Page::Shell,
        Page::Library,
        Page::Review,
        Page::Scan,
        Page::Identify,
        Page::Known,
        Page::Benchmark,
        Page::Settings,
        Page::Kit,
        Page::StacksDemo,
        Page::GridDemo,
        Page::LoupeDemo,
        Page::AiSettings,
        Page::Import,
        Page::Detections,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Page::Splash => "splash",
            Page::Shell => "shell",
            Page::Library => "library",
            Page::Review => "review",
            Page::Scan => "scan",
            Page::Identify => "identify",
            Page::Known => "known",
            Page::Benchmark => "benchmark",
            Page::Settings => "settings",
            Page::Kit => "kit",
            Page::StacksDemo => "stacks-demo",
            Page::GridDemo => "grid-demo",
            Page::LoupeDemo => "loupe-demo",
            Page::AiSettings => "ai-settings",
            Page::Import => "import",
            Page::Detections => "detections",
        }
    }

    /// A page named by the command line or the title bar. Unknown words are
    /// `None`, never a silent Library.
    pub fn parse(text: &str) -> Option<Page> {
        let text = text.trim();
        Page::ALL
            .into_iter()
            .find(|page| page.id().eq_ignore_ascii_case(text))
    }

    /// The words the crumbs and the stage's empty plate use. React's page for
    /// the known table is "Known vehicles".
    pub fn title(self) -> String {
        match self {
            Page::Splash => tx("Starting").to_string(),
            Page::Shell => tx("Shell").to_string(),
            Page::Library => tx("Library").to_string(),
            Page::Review => tx("Review").to_string(),
            Page::Scan => tx("Scan").to_string(),
            Page::Identify => tx("Identify").to_string(),
            Page::Known => tx("Known vehicles").to_string(),
            Page::Benchmark => tx("Model benchmark").to_string(),
            Page::Settings => tx("Settings").to_string(),
            Page::Kit => tx("Kit").to_string(),
            Page::StacksDemo => tx("Stacks").to_string(),
            Page::GridDemo => tx("Review").to_string(),
            Page::LoupeDemo => tx("Loupe").to_string(),
            Page::AiSettings => tx("Settings").to_string(),
            Page::Import => tx("Import photos").to_string(),
            Page::Detections => tx("Detections").to_string(),
        }
    }

    /// The React page name `conrod_view::navigation` asks about.
    pub fn react_id(self) -> &'static str {
        match self {
            Page::Library => "Library",
            Page::Review => "Review",
            Page::Scan => "Scan",
            Page::Identify => "Identify",
            Page::Settings => "Settings",
            _ => "",
        }
    }
}

/// The route a `--page` word names: React's own pages, with Loupe and Compare
/// as Review views (never as pages of their own), and the two QA states.
pub fn route(text: &str) -> Option<Route> {
    match text.trim().to_ascii_lowercase().as_str() {
        "loupe" => Some(Route {
            page: Page::Review,
            view: "loupe",
        }),
        "splash" => Some(Route {
            page: Page::Library,
            view: "grid",
        }),
        // The wizard is a sheet over Library (React), not a page of its own.
        "wizard" => Some(Route {
            page: Page::Library,
            view: "grid",
        }),
        // A demo page wins over a sheet with the same id: `--page import` is
        // the Import sheet's demo page (`--sheet import` raises the sheet).
        _ => match Page::parse(text) {
            Some(page) => Some(Route {
                page,
                view: if page == Page::Review { "grid" } else { "" },
            }),
            // Any other sheet id (`--page shoot-settings`, ...) is the sheet
            // React keeps over Review.
            None if sheet_exists(&text.trim().to_ascii_lowercase()) => Some(Route {
                page: Page::Review,
                view: "grid",
            }),
            None => None,
        },
    }
}

/// The sheet ids the `// SHEET:` markers in `ui/app.slint` carry. Settings is
/// a page in React, never a sheet; the IDs here are the ones the window has a
/// slot for.
pub const SHEETS: [&str; 11] = [
    "import",
    "export",
    "shoot-settings",
    "shoot-stats",
    "global-stats",
    "identifications",
    "lightroom-import",
    "wizard",
    "whats-new",
    "shortcuts",
    "confirm",
];

/// A sheet id the window has a slot for.
pub fn sheet_exists(id: &str) -> bool {
    SHEETS.contains(&id)
}

/// One word in the title bar's path: `Library`, the album, the photo. The
/// title bar takes this shape from `frontend/src/components/TitleBar.tsx`:
/// `{ label, clickable, mono }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    /// Whether the word is a link. The last crumb is where you are and never
    /// is, exactly as React renders the last one as a span.
    pub clickable: bool,
    /// A file name, set in the mono face.
    pub mono: bool,
}

impl Crumb {
    pub fn link(label: &str) -> Crumb {
        Crumb {
            label: label.to_string(),
            clickable: true,
            mono: false,
        }
    }

    pub fn here(label: &str) -> Crumb {
        Crumb {
            label: label.to_string(),
            clickable: false,
            mono: false,
        }
    }

    pub fn mono(label: &str) -> Crumb {
        Crumb {
            label: label.to_string(),
            clickable: false,
            mono: true,
        }
    }
}

/// The crumbs for a page, copied from `App.tsx`: Library ▸ Album ▸ Photo on
/// Review, Library ▸ Album ▸ Import/Identify on the worker pages, Library ▸
/// Settings ▸ the page on those that open from Settings, and a one-step trail on
/// Library and Settings.
pub fn crumbs(page: Page, album: Option<&str>, photo: Option<&str>) -> Vec<Crumb> {
    let library = || Crumb::link(&Page::Library.title());
    let album_crumb = |clickable: bool| Crumb {
        label: album
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| t("Album", None, None)),
        clickable,
        mono: false,
    };
    match page {
        // The loupe demo stands in for Review's viewer view,
        // so it carries the same Library › Album › Photo trail.
        Page::Review | Page::LoupeDemo => {
            match photo.filter(|name| !name.is_empty()) {
                Some(photo) => vec![library(), album_crumb(true), Crumb::mono(photo)],
                None => vec![library(), album_crumb(false)],
            }
        }
        Page::Scan => match album.filter(|name| !name.is_empty()) {
            Some(name) => vec![
                library(),
                Crumb::link(name),
                Crumb::here(&Page::Scan.title()),
            ],
            None => vec![library(), Crumb::here(&Page::Scan.title())],
        },
        Page::Identify => match album.filter(|name| !name.is_empty()) {
            Some(name) => vec![
                library(),
                Crumb::link(name),
                Crumb::here(&Page::Identify.title()),
            ],
            None => vec![library(), Crumb::here(&Page::Identify.title())],
        },
        Page::Settings | Page::AiSettings => {
            vec![library(), Crumb::here(&Page::Settings.title())]
        }
        Page::Known | Page::Benchmark => vec![
            library(),
            Crumb::link(&Page::Settings.title()),
            Crumb::here(&page.title()),
        ],
        Page::Splash
        | Page::Shell
        | Page::Library
        | Page::Kit
        | Page::StacksDemo
        | Page::GridDemo
        | Page::Import
        | Page::Detections => {
            vec![Crumb::here(&Page::Library.title())]
        }
    }
}

/// Where start-up is between the splash and the first page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Landing {
    /// The splash holds: start-up or the engine is not ready.
    Splash,
    /// The first run's setup wizard: the shell is up and the wizard sheet is
    /// over it.
    Wizard,
    /// Library, the normal landing.
    Library,
}

/// The splash until start-up and the engine are both settled, then the wizard
/// (once, on a first run), then Library.
pub fn landing(ready: bool, settled: bool, wizard_needed: bool, wizard_seen: bool) -> Landing {
    if !(ready && settled) {
        return Landing::Splash;
    }
    if wizard_needed && !wizard_seen {
        return Landing::Wizard;
    }
    Landing::Library
}

/// What a finished scan asks of the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterScan {
    /// Open the finished album's Review page.
    Open,
    /// Somewhere else already: offer the toast.
    Toast,
    /// Nothing.
    None,
}

/// The finished-scan decision, with the shell's own page names. `live_job` is
/// the album the live scan event names, `job` the album on screen.
pub fn after_scan(page: Page, job: Option<i64>, live_job: Option<i64>, state: &str) -> AfterScan {
    let outcome = ScanOutcome {
        state: Some(state),
        page: Some(page.react_id()),
        job_id: job,
        finished_job_id: live_job,
    };
    match review_after_scan(&outcome) {
        Some("open") => AfterScan::Open,
        Some("toast") => AfterScan::Toast,
        _ => AfterScan::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_id_round_trips_and_the_slots_are_marked_in_the_window() {
        for page in Page::ALL {
            assert_eq!(Page::parse(page.id()), Some(page), "{}", page.id());
        }
        assert_eq!(Page::parse("nonsense"), None);
        let window = include_str!("../ui/app.slint");
        for page in Page::SLOTS {
            let marker = format!("// PAGE:{}", page.id());
            assert!(window.contains(&marker), "missing {marker}");
        }
        // Settings is a page in React, never a sheet.
        assert!(!window.contains("// SHEET:settings"));
        // No marker for the window's own pages: they are not slots a screen
        // lane replaces.
        for id in ["splash", "shell", "kit"] {
            assert!(
                !window.contains(&format!("// PAGE:{id}")),
                "a slot for {id}"
            );
        }
        // Loupe is Review's other view, with its own marker inside
        // the review page.
        for id in ["loupe"] {
            let marker = format!("// SUBVIEW:{id}");
            assert!(window.contains(&marker), "missing {marker}");
        }
    }

    #[test]
    fn every_page_id_the_window_and_command_line_name_routes_and_shows() {
        // The ids are the window's own switches and every id `main.rs` names
        // on the command line or in its demo checks.
        fn quoted_after<'a>(text: &'a str, needle: &str) -> Vec<&'a str> {
            let mut ids = Vec::new();
            let mut rest = text;
            while let Some(at) = rest.find(needle) {
                rest = &rest[at + needle.len()..];
                let after = rest.trim_start();
                let Some(inner) = after.strip_prefix('"') else {
                    continue;
                };
                if let Some(end) = inner.find('"') {
                    ids.push(&inner[..end]);
                }
            }
            ids
        }

        let window = include_str!("../ui/app.slint");
        let main = include_str!("main.rs");
        let mut ids = quoted_after(window, "AppState.page == ");
        ids.extend(quoted_after(main, "cli.page == "));
        ids.extend(quoted_after(main, "cli.page.eq_ignore_ascii_case("));
        ids.extend(quoted_after(main, "page == "));
        ids.sort_unstable();
        ids.dedup();
        assert!(ids.len() > 10, "the scan finds the ids: {ids:?}");

        for id in ids {
            let route = route(id).unwrap_or_else(|| panic!("--page {id} does not route"));
            match id {
                // The splash is the overlay over Library, held up by main.
                "splash" => {
                    assert_eq!(route.page, Page::Library);
                    assert!(
                        window.contains("up: Shell.splash"),
                        "the splash has its slot"
                    );
                }
                // The wizard is a sheet over Library, opened by main.
                "wizard" => {
                    assert_eq!(route.page, Page::Library);
                    assert!(
                        window.contains("open <=> Shell.sheet-wizard"),
                        "the wizard has its slot"
                    );
                }
                // A sheet id with no page of its own is the sheet over Review.
                id if Page::parse(id).is_none() && sheet_exists(id) => {
                    assert_eq!(route.page, Page::Review, "--page {id} becomes {route:?}");
                    assert!(
                        window.contains(&format!("// SHEET:{id}")),
                        "--page {id} has no sheet slot"
                    );
                }
                // Loupe is Review's other view.
                "loupe" => {
                    assert_eq!(route.page, Page::Review);
                    assert_eq!(route.view, id);
                    assert!(window.contains(&format!("// SUBVIEW:{id}")), "missing {id}");
                }
                _ => {
                    assert_eq!(route.page.id(), id, "--page {id} becomes {route:?}");
                    assert!(
                        window.contains(&format!("AppState.page == \"{id}\"")),
                        "--page {id} has no visible slot"
                    );
                }
            }
        }

        // Every page the enum carries routes back to itself (the splash is
        // the one held overlay) and shows somewhere in the window.
        for page in Page::ALL {
            let route = route(page.id()).unwrap_or_else(|| panic!("{} does not route", page.id()));
            if page == Page::Splash {
                assert_eq!(route.page, Page::Library);
            } else {
                assert_eq!(route.page, page, "{}", page.id());
            }
            let shown = window.contains(&format!("AppState.page == \"{}\"", page.id()))
                || matches!(page, Page::Splash | Page::Shell);
            assert!(shown, "{} has no visible slot", page.id());
        }
    }

    #[test]
    fn loupe_routes_to_review_with_its_view() {
        assert_eq!(
            route("loupe"),
            Some(Route {
                page: Page::Review,
                view: "loupe"
            })
        );
        assert_eq!(route("compare"), None);
        assert_eq!(
            route("review"),
            Some(Route {
                page: Page::Review,
                view: "grid"
            })
        );
        assert_eq!(
            route("splash"),
            Some(Route {
                page: Page::Library,
                view: "grid"
            })
        );
        assert_eq!(
            route("settings"),
            Some(Route {
                page: Page::Settings,
                view: ""
            })
        );
        assert_eq!(route("nonsense"), None);
    }

    #[test]
    fn every_sheet_id_has_one_marker_in_the_window() {
        let window = include_str!("../ui/app.slint");
        for id in SHEETS {
            let marker = format!("// SHEET:{id}");
            assert!(window.contains(&marker), "missing {marker}");
        }
        assert!(sheet_exists("import"));
        assert!(!sheet_exists("dev"));
    }

    #[test]
    fn crumbs_read_library_album_photo_and_link_back() {
        // React's Library trail is one word and no link.
        assert_eq!(
            crumbs(Page::Library, Some("Bathurst"), Some("IMG_1.CR3")),
            vec![Crumb::here("Library")]
        );
        assert_eq!(
            crumbs(Page::Review, Some("Bathurst"), Some("IMG_1.CR3")),
            vec![
                Crumb::link("Library"),
                Crumb {
                    label: "Bathurst".into(),
                    clickable: true,
                    mono: false,
                },
                Crumb::mono("IMG_1.CR3"),
            ]
        );
        let no_photo = crumbs(Page::Review, Some("Bathurst"), None);
        assert_eq!(no_photo.len(), 2);
        assert!(!no_photo[1].clickable, "the last crumb is where you are");
        assert_eq!(no_photo[1].label, "Bathurst");
        // With no album named React falls back to the word "Album".
        let unnamed = crumbs(Page::Review, None, None);
        assert_eq!(unnamed[1].label, "Album");
        let scan = crumbs(Page::Scan, Some("Bathurst"), None);
        assert_eq!(scan.len(), 3);
        assert!(scan[1].clickable);
        assert_eq!(scan[2].label, "Scan");
        assert!(!scan[2].clickable);
        let scan_no_album = crumbs(Page::Scan, None, None);
        assert_eq!(scan_no_album.len(), 2);
        assert_eq!(scan_no_album[0].label, "Library");
        assert!(scan_no_album[0].clickable);
        assert_eq!(scan_no_album[1].label, "Scan");
        assert!(!scan_no_album[1].clickable);
        let scan_empty_album = crumbs(Page::Scan, Some(""), None);
        assert_eq!(scan_empty_album.len(), 2);
        assert_eq!(scan_empty_album[1].label, "Scan");
        let identify = crumbs(Page::Identify, Some("Bathurst"), None);
        assert_eq!(identify.len(), 3);
        assert_eq!(identify[1].label, "Bathurst");
        assert!(identify[1].clickable);
        assert_eq!(identify[2].label, "Identify");
        assert!(!identify[2].clickable);
        let identify_no_album = crumbs(Page::Identify, None, None);
        assert_eq!(identify_no_album.len(), 2);
        assert_eq!(identify_no_album[0].label, "Library");
        assert_eq!(identify_no_album[1].label, "Identify");
        let identify_empty_album = crumbs(Page::Identify, Some(""), None);
        assert_eq!(identify_empty_album.len(), 2);
        assert_eq!(identify_empty_album[1].label, "Identify");
        let settings = crumbs(Page::Settings, None, None);
        assert_eq!(settings.len(), 2);
        assert_eq!(settings[1].label, "Settings");
        assert!(!settings[1].clickable);
        // These two open from Settings, so it is one press back.
        for (page, name) in [(Page::Known, "Known vehicles"), (Page::Benchmark, "Model benchmark")] {
            let trail = crumbs(page, None, None);
            assert_eq!(
                trail,
                [Crumb::link("Library"), Crumb::link("Settings"), Crumb::here(name)]
            );
        }
        // React has no Separate page for a review view: the trail is Review's.
        assert_eq!(route("loupe").map(|route| route.page), Some(Page::Review));
        // The loupe demo stands in for that view, so it carries
        // the same trail rather than a bare "Library".
        for page in [Page::LoupeDemo] {
            let trail = crumbs(page, Some("Bathurst"), Some("IMG_1.CR3"));
            assert_eq!(trail.len(), 3, "{page:?} carries the photo trail");
            assert_eq!(trail[1].label, "Bathurst");
            assert_eq!(trail[2].label, "IMG_1.CR3");
            assert!(trail[2].mono);
        }
    }

    #[test]
    fn start_up_goes_splash_wizard_library() {
        assert_eq!(landing(false, false, false, false), Landing::Splash);
        assert_eq!(landing(true, false, false, false), Landing::Splash);
        assert_eq!(landing(false, true, false, false), Landing::Splash);
        assert_eq!(landing(true, true, true, false), Landing::Wizard);
        assert_eq!(landing(true, true, true, true), Landing::Library);
        assert_eq!(landing(true, true, false, false), Landing::Library);
    }

    #[test]
    fn a_finished_scan_opens_review_from_its_own_scan_screen_and_offers_a_toast_elsewhere() {
        assert_eq!(
            after_scan(Page::Scan, Some(7), Some(7), "done"),
            AfterScan::Open
        );
        assert_eq!(
            after_scan(Page::Scan, Some(7), Some(7), "done_errors"),
            AfterScan::Open
        );
        assert_eq!(
            after_scan(Page::Library, Some(7), Some(7), "done"),
            AfterScan::Toast
        );
        assert_eq!(
            after_scan(Page::Review, Some(7), Some(7), "done"),
            AfterScan::None
        );
        assert_eq!(
            after_scan(Page::Scan, Some(7), Some(7), "stopped"),
            AfterScan::None
        );
        assert_eq!(after_scan(Page::Scan, None, None, "done"), AfterScan::None);
    }
}
