// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the bundled files are: `resources/` beside the executable, as the
//! installer lays it out (the Tauri resource dir is gone).
//!
//! `crates/conrod-app/src/main.rs` resolved the Lightroom bridge plug-in from
//! Tauri's `app.path().resource_dir()`; the Slint window is one executable with
//! its resources next to it, so the same lookup starts at `exe_dir()`.

use std::path::{Path, PathBuf};

/// The folder the executable is in, or the working directory when it cannot
/// be read (a snapshot run from a build tree).
pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default()
}

/// The installer's resource folder: `resources/` beside the executable.
pub fn resource_dir() -> PathBuf {
    exe_dir().join("resources")
}

/// The Lightroom bridge plug-in's folder: `CONROD_LIGHTROOM_PLUGIN` when it
/// names a folder, then the installer's
/// `resources/lightroom-plugin/ConrodBridge.lrplugin`, then the checkout in a
/// development build (`conrod_engine::lightroom::default_plugin_source`).
pub fn lightroom_plugin_dir() -> PathBuf {
    let env = std::env::var_os("CONROD_LIGHTROOM_PLUGIN").map(PathBuf::from);
    let dev = conrod_engine::lightroom::default_plugin_source().join("ConrodBridge.lrplugin");
    resolve(env, &resource_dir(), &dev)
}

fn resolve(env: Option<PathBuf>, resource_dir: &Path, dev: &Path) -> PathBuf {
    resolve_with(env, resource_dir, dev, |path| path.is_dir())
}

/// The order, with the folder test injected so it is testable off disk.
fn resolve_with(
    env: Option<PathBuf>,
    resource_dir: &Path,
    dev: &Path,
    is_dir: impl Fn(&Path) -> bool,
) -> PathBuf {
    if let Some(dir) = env.filter(|dir| is_dir(dir)) {
        return dir;
    }
    let bundled = resource_dir
        .join("lightroom-plugin")
        .join("ConrodBridge.lrplugin");
    if is_dir(&bundled) {
        return bundled;
    }
    dev.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_environment_names_the_plugin_first() {
        let env = PathBuf::from("/opt/plugin");
        let got = resolve_with(
            Some(env.clone()),
            Path::new("/app/resources"),
            Path::new("/dev"),
            |path| path == env,
        );
        assert_eq!(got, env);
    }

    #[test]
    fn the_installer_resources_come_before_the_checkout() {
        let resources = Path::new("/app/resources");
        let bundled = resources
            .join("lightroom-plugin")
            .join("ConrodBridge.lrplugin");
        let got = resolve_with(None, resources, Path::new("/dev"), |path| path == bundled);
        assert_eq!(got, bundled);
    }

    #[test]
    fn a_missing_folder_falls_back_to_the_checkout() {
        let got = resolve_with(None, Path::new("/app/resources"), Path::new("/dev"), |_| {
            false
        });
        assert_eq!(got, Path::new("/dev"));
        // An environment path that is not a folder is skipped, not used.
        let got = resolve_with(
            Some(PathBuf::from("/gone")),
            Path::new("/app/resources"),
            Path::new("/dev"),
            |_| false,
        );
        assert_eq!(got, Path::new("/dev"));
    }
}
