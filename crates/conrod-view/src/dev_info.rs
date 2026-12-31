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
/// Where the Vite dev server listens.
pub const DEFAULT_URL: &str = "http://localhost:1420";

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

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = DEFAULT_URL;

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
    fn the_development_popover_reads_build_ui_source_data_home_and_its_note() {
        assert_eq!(
            build_label("1.0.0-beta.8", "a1b2c3d"),
            "v1.0.0-beta.8-dev+a1b2c3d"
        );
        assert_eq!(build_label("1.0.0-beta.8", ""), "v1.0.0-beta.8-dev");
    }
}
