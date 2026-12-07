//! Dev-mode chrome: the solid DEV chip, the live-reload chip and its
//! Development popover, the splash and Settings banners, and the live-reload
//! state machine.
//!
//! Port of `frontend/src/lib/devInfo.mjs`. Pure data and pure helpers only: the
//! Slint host reads its own flags, and normal mode renders none of this.
//!
//! Ground truth: `conrod-notes/mocks/dev-mode/SPEC.md` (exact strings, §8).

/// The isolated data home a `--dev` build uses.
pub const DEV_HOME: &str = "~/.conrod-dev";
/// Production's data home, never touched by a dev build.
pub const PROD_HOME: &str = "~/.conrod";
/// Where the Vite dev server listens.
pub const DEFAULT_URL: &str = "http://localhost:1420";

pub const RELOAD_UI_LABEL: &str = "Reload UI";
pub const FOLDER_LABEL: &str = "Open data folder";

/// One live-reload state: chip class/label, popover state word, tooltip and the
/// UI-source line.
pub struct Reload {
    pub cls: &'static str,
    pub label: &'static str,
    pub state: &'static str,
    pub state_cls: &'static str,
    pub tooltip: fn(&str) -> String,
    pub ui: fn(&str) -> String,
}

fn ok_tooltip(url: &str) -> String {
    format!("Vite dev server connected at {url}. Edits reload automatically.")
}

fn ok_ui(url: &str) -> String {
    format!("Live reload · {url}")
}

fn busy_tooltip(url: &str) -> String {
    format!("Lost the dev server at {url}. Retrying. The UI keeps working meanwhile.")
}

fn busy_ui(url: &str) -> String {
    format!("Reconnecting · {url}")
}

fn warn_tooltip(url: &str) -> String {
    format!("Dev server not running at {url}. Showing the bundled UI. Start it: npm --prefix frontend run dev")
}

fn warn_ui(_url: &str) -> String {
    "Bundled UI (frontend/dist)".to_string()
}

pub static RELOAD_OK: Reload = Reload {
    cls: "ok",
    label: "Live reload",
    state: "Live reload",
    state_cls: "done",
    tooltip: ok_tooltip,
    ui: ok_ui,
};

pub static RELOAD_BUSY: Reload = Reload {
    cls: "busy",
    label: "Reconnecting…",
    state: "Reconnecting…",
    state_cls: "running",
    tooltip: busy_tooltip,
    ui: busy_ui,
};

pub static RELOAD_WARN: Reload = Reload {
    cls: "warn",
    label: "Bundled UI",
    state: "Bundled UI",
    state_cls: "paused",
    tooltip: warn_tooltip,
    ui: warn_ui,
};

pub fn dev_chip_tooltip(home: &str) -> String {
    format!("Development build (--dev). Data home: {home} (separate from production).")
}

pub fn fallback_toast(url: &str) -> String {
    format!("Dev server not running at {url}. Showing the bundled UI.")
}

pub fn reconnect_toast(url: &str) -> String {
    format!("Live reload reconnected to {url}.")
}

pub fn splash_strip(home: &str) -> String {
    format!("Isolated instance: data stays in {home}")
}

pub fn splash_version(version: &str, dev: bool) -> String {
    if dev {
        format!("v{version} · dev")
    } else {
        format!("v{version}")
    }
}

pub fn settings_banner(home: &str) -> String {
    format!("Development instance: albums, settings and cache live in {home}. Your production library (~/.conrod) is untouched.")
}

pub const POPOVER_NOTE: &str = "Started with --dev. Production Conrod keeps its library in ~/.conrod; this instance never reads or writes it.";

pub fn build_label(version: &str, commit: &str) -> String {
    if commit.is_empty() {
        format!("v{version}-dev")
    } else {
        format!("v{version}-dev+{commit}")
    }
}

/// A real path ending in `.conrod-dev` displays as the friendly `~/.conrod-dev`.
pub fn display_home(path: Option<&str>) -> String {
    let Some(path) = path.filter(|path| !path.is_empty()) else {
        return DEV_HOME.to_string();
    };
    let norm = path.replace('\\', "/");
    let norm = norm.trim_end_matches('/');
    let friendly = norm == ".conrod-dev" || norm.ends_with("/.conrod-dev");
    if friendly {
        DEV_HOME.to_string()
    } else {
        norm.to_string()
    }
}

/// What the dev chrome shows: the display home, the real folder, and the build.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DevInfo {
    pub home: String,
    pub path: String,
    pub url: String,
    pub version: String,
    pub commit: String,
}

/// `makeDevInfo` options. `home` is the display string, `path` the real folder.
#[derive(Debug, Clone, Default)]
pub struct DevInfoOptions<'a> {
    pub home: Option<&'a str>,
    pub path: Option<&'a str>,
    pub url: Option<&'a str>,
    pub version: Option<&'a str>,
    pub commit: Option<&'a str>,
}

pub fn make_dev_info(options: DevInfoOptions<'_>) -> DevInfo {
    let DevInfoOptions {
        home,
        path,
        url,
        version,
        commit,
    } = options;
    let real = path.or(home).unwrap_or(DEV_HOME).to_string();
    DevInfo {
        home: home
            .map(str::to_string)
            .unwrap_or_else(|| display_home(Some(&real))),
        path: real,
        url: url.unwrap_or(DEFAULT_URL).to_string(),
        version: version.unwrap_or("").to_string(),
        commit: commit.unwrap_or("").to_string(),
    }
}

/// The injected (`window.__CONROD_DEV__`) seed.
#[derive(Debug, Clone, Default)]
pub struct InjectedDev {
    pub home: String,
    pub url: String,
    pub version: String,
    pub commit: String,
}

/// Everything `resolveDevInfo` may look at: the injected seed, the engine's
/// Bootstrap, the URL query and the build version.
#[derive(Debug, Clone, Default)]
pub struct DevResolve<'a> {
    pub injected: Option<&'a InjectedDev>,
    pub bootstrap_dev: bool,
    pub bootstrap_dev_url: Option<&'a str>,
    pub bootstrap_dev_home: Option<&'a str>,
    pub query: Option<&'a str>,
    pub version: Option<&'a str>,
    pub mocked: bool,
}

fn param(query: Option<&str>, key: &str) -> Option<String> {
    let query = query?;
    query
        .split('&')
        .filter_map(|pair| pair.split_once('=').or(Some((pair, ""))))
        .find(|(name, _)| *name == key)
        .map(|(_, value)| value.to_string())
}

/// The dev chrome's data, or `None` in normal mode (so none of it renders).
///
/// Order: an injected `window.__CONROD_DEV__`, the engine Bootstrap, then the
/// browser mock's `?dev=1` seed.
pub fn resolve_dev_info(options: DevResolve<'_>) -> Option<DevInfo> {
    if let Some(injected) = options.injected {
        return Some(make_dev_info(DevInfoOptions {
            home: None,
            path: Some(&injected.home),
            url: Some(&injected.url),
            version: Some(&injected.version),
            commit: Some(&injected.commit),
        }));
    }
    let dev = options.bootstrap_dev || (options.mocked && param(options.query, "dev").is_some());
    if !dev {
        return None;
    }
    let url = options.bootstrap_dev_url.unwrap_or(DEFAULT_URL);
    if options.mocked {
        let version = options
            .version
            .filter(|version| !version.is_empty())
            .unwrap_or("0.0.0-mock");
        return Some(make_dev_info(DevInfoOptions {
            home: None,
            path: None,
            url: Some(url),
            version: Some(version),
            commit: Some("a1b2c3d"),
        }));
    }
    Some(make_dev_info(DevInfoOptions {
        home: None,
        path: options.bootstrap_dev_home,
        url: Some(url),
        version: Some(options.version.unwrap_or("")),
        commit: Some(""),
    }))
}

/// The browser mock forces a state with `?devserver=up|down|reconnecting`.
pub fn forced_reload_state(query: Option<&str>) -> Option<&'static str> {
    match param(query, "devserver")?.as_str() {
        "up" => Some("ok"),
        "reconnecting" => Some("busy"),
        "down" => Some("warn"),
        _ => None,
    }
}

/// Vite served this page (a live-reload socket is present) => ok; bundled =>
/// bundled-UI fallback.
pub fn initial_reload_state(forced: Option<&str>, hot_present: bool) -> &'static str {
    match forced {
        Some(forced) => match forced {
            "ok" => "ok",
            "busy" => "busy",
            "warn" => "warn",
            _ => "warn",
        },
        None => {
            if hot_present {
                "ok"
            } else {
                "warn"
            }
        }
    }
}

/// One plain toast: its line, and how long it stays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootToast {
    pub message: String,
    pub ms: i64,
}

/// One plain toast at boot when there was never a dev server (bundled UI).
pub fn boot_toast(state: &str, url: &str) -> Option<BootToast> {
    (state == "warn").then(|| BootToast {
        message: fallback_toast(url),
        ms: 6500,
    })
}

/// One toast with a tone: an ok-tone toast on reconnection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToneToast {
    pub message: String,
    pub tone: &'static str,
}

/// A reconnect (busy -> ok) raises one ok-tone toast; other transitions are silent.
pub fn transition_toast(from: &str, to: &str, url: &str) -> Option<ToneToast> {
    (from == "busy" && to == "ok").then(|| ToneToast {
        message: reconnect_toast(url),
        tone: "ok",
    })
}

/// Normal mode renders none of the dev chrome.
pub fn show_dev_chrome(dev: Option<&DevInfo>) -> bool {
    dev.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = DEFAULT_URL;

    fn injected(home: &str, url: &str, version: &str, commit: &str) -> InjectedDev {
        InjectedDev {
            home: home.into(),
            url: url.into(),
            version: version.into(),
            commit: commit.into(),
        }
    }

    #[test]
    fn display_home_shows_the_friendly_conrod_dev_and_keeps_custom_homes() {
        assert_eq!(
            display_home(Some("C:/Users/kapsikkum/.conrod-dev")),
            DEV_HOME
        );
        assert_eq!(
            display_home(Some("C:\\Users\\kapsikkum\\.conrod-dev")),
            DEV_HOME
        );
        assert_eq!(
            display_home(Some("D:/work/my-dev-home")),
            "D:/work/my-dev-home"
        );
        assert_eq!(display_home(Some("")), DEV_HOME);
        assert_eq!(display_home(None), DEV_HOME);
    }

    #[test]
    fn make_dev_info_separates_the_display_home_from_the_real_open_path_target() {
        let info = make_dev_info(DevInfoOptions {
            path: Some("C:/Users/kapsikkum/.conrod-dev"),
            url: Some(URL),
            version: Some("1.0.0"),
            commit: Some("abc1234"),
            home: None,
        });
        assert_eq!(
            info,
            DevInfo {
                home: "~/.conrod-dev".into(),
                path: "C:/Users/kapsikkum/.conrod-dev".into(),
                url: URL.into(),
                version: "1.0.0".into(),
                commit: "abc1234".into(),
            }
        );
    }

    #[test]
    fn resolve_dev_info_is_none_in_normal_mode() {
        assert_eq!(
            resolve_dev_info(DevResolve {
                bootstrap_dev: false,
                query: Some(""),
                mocked: false,
                ..DevResolve::default()
            }),
            None
        );
        assert_eq!(
            resolve_dev_info(DevResolve {
                query: Some("mock=1"),
                mocked: true,
                ..DevResolve::default()
            }),
            None
        );
        assert!(!show_dev_chrome(None));
    }

    #[test]
    fn resolve_dev_info_reads_the_engine_bootstrap_in_the_real_dev_app() {
        let info = resolve_dev_info(DevResolve {
            bootstrap_dev: true,
            bootstrap_dev_url: Some(URL),
            bootstrap_dev_home: Some("C:/Users/k/.conrod-dev"),
            query: Some(""),
            version: Some("1.0.0"),
            mocked: false,
            ..DevResolve::default()
        })
        .unwrap();
        assert_eq!(info.home, "~/.conrod-dev");
        assert_eq!(info.path, "C:/Users/k/.conrod-dev");
        assert_eq!(info.url, URL);
        assert_eq!(info.version, "1.0.0");
        assert!(show_dev_chrome(Some(&info)));
    }

    #[test]
    fn resolve_dev_info_synthesises_the_browser_mock_from_dev_1_and_the_init_script_wins() {
        let mock = resolve_dev_info(DevResolve {
            query: Some("mock=1&dev=1"),
            version: Some("0.0.0-mock"),
            mocked: true,
            ..DevResolve::default()
        })
        .unwrap();
        assert_eq!(mock.home, "~/.conrod-dev");
        assert_eq!(mock.url, URL);
        assert_eq!(mock.commit, "a1b2c3d");
        let seed = injected(
            "D:/dev/.conrod-dev",
            "http://localhost:5173",
            "9",
            "fffffff",
        );
        let injected_info = resolve_dev_info(DevResolve {
            injected: Some(&seed),
            bootstrap_dev: false,
            query: Some(""),
            mocked: false,
            ..DevResolve::default()
        })
        .unwrap();
        assert_eq!(injected_info.path, "D:/dev/.conrod-dev");
        assert_eq!(injected_info.url, "http://localhost:5173");
    }

    #[test]
    fn chip_state_ok_is_green_steady_live_reload() {
        assert_eq!(RELOAD_OK.cls, "ok");
        assert_eq!(RELOAD_OK.label, "Live reload");
        assert_eq!(RELOAD_OK.state, "Live reload");
        assert_eq!(RELOAD_OK.state_cls, "done");
        assert_eq!(
            (RELOAD_OK.tooltip)(URL),
            "Vite dev server connected at http://localhost:1420. Edits reload automatically."
        );
        assert_eq!((RELOAD_OK.ui)(URL), "Live reload · http://localhost:1420");
    }

    #[test]
    fn chip_state_busy_is_teal_breathing_reconnecting() {
        assert_eq!(RELOAD_BUSY.cls, "busy");
        assert_eq!(RELOAD_BUSY.label, "Reconnecting…");
        assert_eq!(RELOAD_BUSY.state_cls, "running");
        assert_eq!(
            (RELOAD_BUSY.tooltip)(URL),
            "Lost the dev server at http://localhost:1420. Retrying. The UI keeps working meanwhile."
        );
        assert_eq!(
            (RELOAD_BUSY.ui)(URL),
            "Reconnecting · http://localhost:1420"
        );
    }

    #[test]
    fn chip_state_warn_is_amber_steady_bundled_ui() {
        assert_eq!(RELOAD_WARN.cls, "warn");
        assert_eq!(RELOAD_WARN.label, "Bundled UI");
        assert_eq!(RELOAD_WARN.state_cls, "paused");
        assert_eq!(
            (RELOAD_WARN.tooltip)(URL),
            "Dev server not running at http://localhost:1420. Showing the bundled UI. Start it: npm --prefix frontend run dev"
        );
        assert_eq!((RELOAD_WARN.ui)(URL), "Bundled UI (frontend/dist)");
    }

    #[test]
    fn the_development_popover_reads_build_ui_source_data_home_and_its_note() {
        assert_eq!(
            build_label("1.0.0-beta.8", "a1b2c3d"),
            "v1.0.0-beta.8-dev+a1b2c3d"
        );
        assert_eq!(build_label("1.0.0-beta.8", ""), "v1.0.0-beta.8-dev");
        assert_eq!(
            POPOVER_NOTE,
            "Started with --dev. Production Conrod keeps its library in ~/.conrod; this instance never reads or writes it."
        );
        assert_eq!(RELOAD_UI_LABEL, "Reload UI");
        assert_eq!(FOLDER_LABEL, "Open data folder");
        assert_eq!(
            dev_chip_tooltip("~/.conrod-dev"),
            "Development build (--dev). Data home: ~/.conrod-dev (separate from production)."
        );
    }

    #[test]
    fn the_splash_gains_dev_and_the_isolated_home_strip_only_in_dev() {
        assert_eq!(splash_version("1.0.0-beta.8", true), "v1.0.0-beta.8 · dev");
        assert_eq!(splash_version("1.0.0-beta.8", false), "v1.0.0-beta.8");
        assert_eq!(
            splash_strip("~/.conrod-dev"),
            "Isolated instance: data stays in ~/.conrod-dev"
        );
    }

    #[test]
    fn the_settings_banner_names_the_dev_home_and_reassures_about_production() {
        assert_eq!(
            settings_banner("~/.conrod-dev"),
            "Development instance: albums, settings and cache live in ~/.conrod-dev. Your production library (~/.conrod) is untouched."
        );
    }

    #[test]
    fn devserver_up_down_reconnecting_forces_the_three_chip_states() {
        assert_eq!(forced_reload_state(Some("dev=1&devserver=up")), Some("ok"));
        assert_eq!(
            forced_reload_state(Some("dev=1&devserver=down")),
            Some("warn")
        );
        assert_eq!(
            forced_reload_state(Some("dev=1&devserver=reconnecting")),
            Some("busy")
        );
        assert_eq!(forced_reload_state(Some("dev=1")), None);
        assert_eq!(forced_reload_state(None), None);
    }

    #[test]
    fn boot_state_is_ok_under_vite_and_bundled_ui_when_serving_dist() {
        assert_eq!(initial_reload_state(None, true), "ok");
        assert_eq!(initial_reload_state(None, false), "warn");
        assert_eq!(initial_reload_state(Some("busy"), true), "busy");
    }

    #[test]
    fn one_plain_6500_ms_fallback_toast_at_boot_and_one_ok_toast_on_reconnect() {
        assert_eq!(
            boot_toast("warn", URL),
            Some(BootToast {
                message: "Dev server not running at http://localhost:1420. Showing the bundled UI."
                    .into(),
                ms: 6500,
            })
        );
        assert_eq!(boot_toast("ok", URL), None);
        assert_eq!(
            transition_toast("busy", "ok", URL),
            Some(ToneToast {
                message: "Live reload reconnected to http://localhost:1420.".into(),
                tone: "ok",
            })
        );
        assert_eq!(transition_toast("ok", "busy", URL), None);
        assert_eq!(
            fallback_toast(URL),
            "Dev server not running at http://localhost:1420. Showing the bundled UI."
        );
        assert_eq!(
            reconnect_toast(URL),
            "Live reload reconnected to http://localhost:1420."
        );
    }

    #[test]
    fn normal_mode_is_pixel_identical_no_dev_info_no_suffix_no_badge() {
        let dev = resolve_dev_info(DevResolve {
            bootstrap_dev: false,
            bootstrap_dev_url: Some(URL),
            query: Some(""),
            version: Some("1.0.0"),
            mocked: false,
            ..DevResolve::default()
        });
        assert_eq!(dev, None);
        assert!(!show_dev_chrome(dev.as_ref()));
        assert_eq!(splash_version("1.0.0", false), "v1.0.0");
    }
}
