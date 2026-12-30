// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the bundled files are: beside the executable, as the installer lays
//! them out (the Tauri resource dir is gone).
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

/// The Lightroom bridge plug-in's folder: `CONROD_LIGHTROOM_PLUGIN` when it
/// names a folder, then the installer's `lightroom-plugin/ConrodBridge.lrplugin`
/// beside the executable (or under `resources/`), then the checkout in a
/// development build (`conrod_engine::lightroom::default_plugin_source`).
pub fn lightroom_plugin_dir() -> PathBuf {
    let env = std::env::var_os("CONROD_LIGHTROOM_PLUGIN").map(PathBuf::from);
    let dev = conrod_engine::lightroom::default_plugin_source().join("ConrodBridge.lrplugin");
    resolve(env, &exe_dir(), &dev)
}

fn resolve(env: Option<PathBuf>, exe_dir: &Path, dev: &Path) -> PathBuf {
    resolve_with(env, exe_dir, dev, |path| path.is_dir())
}

/// The order, with the folder test injected so it is testable off disk.
fn resolve_with(
    env: Option<PathBuf>,
    exe_dir: &Path,
    dev: &Path,
    is_dir: impl Fn(&Path) -> bool,
) -> PathBuf {
    if let Some(dir) = env.filter(|dir| is_dir(dir)) {
        return dir;
    }
    let plugin = Path::new("lightroom-plugin").join("ConrodBridge.lrplugin");
    [
        exe_dir.join(&plugin),
        exe_dir.join("resources").join(&plugin),
    ]
    .into_iter()
    .find(|dir| is_dir(dir))
    .unwrap_or_else(|| dev.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_environment_names_the_plugin_first() {
        let env = PathBuf::from("/opt/plugin");
        let got = resolve_with(
            Some(env.clone()),
            Path::new("/app"),
            Path::new("/dev"),
            |path| path == env,
        );
        assert_eq!(got, env);
    }

    /// The folder is the one the installer's own file list names
    /// (`[package.metadata.packager]`): beta 2 looked under `resources/`,
    /// where the installer never put it, and could not install the plug-in.
    #[test]
    fn the_plugin_is_found_where_the_installer_puts_it() {
        let manifest = include_str!("../../Cargo.toml");
        let line = manifest
            .lines()
            .find(|line| line.contains("ConrodBridge.lrplugin"))
            .expect("the installer carries the plug-in");
        let target = line
            .split("target = \"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .expect("the line names a target");
        let installed = Path::new("/app").join(target);
        let got = resolve_with(None, Path::new("/app"), Path::new("/dev"), |path| {
            path == installed
        });
        assert_eq!(got, installed);
    }

    #[test]
    fn installing_from_the_portable_folder_leaves_an_independent_copy() {
        use std::fs;

        let root = std::env::temp_dir().join(format!("conrod-portable-{}", std::process::id()));
        let app = root.join("Conrod");
        let modules = root.join("Modules");
        let plugin = app.join("lightroom-plugin/ConrodBridge.lrplugin");
        fs::create_dir_all(&plugin).unwrap();
        fs::write(app.join("Conrod.exe"), []).unwrap();
        fs::write(app.join("portable"), []).unwrap();
        fs::write(plugin.join("Info.lua"), "portable copy").unwrap();

        let source = resolve(None, &app, &root.join("no-checkout"));
        assert_eq!(source, plugin);
        conrod_engine::lightroom::install(Some(&modules), Some(&source)).unwrap();
        fs::remove_dir_all(app).unwrap();
        assert_eq!(
            fs::read_to_string(modules.join("ConrodBridge.lrplugin/Info.lua")).unwrap(),
            "portable copy"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_resources_folder_is_looked_in_before_the_checkout() {
        let bundled = Path::new("/app/resources")
            .join("lightroom-plugin")
            .join("ConrodBridge.lrplugin");
        let got = resolve_with(None, Path::new("/app"), Path::new("/dev"), |path| {
            path == bundled
        });
        assert_eq!(got, bundled);
    }

    #[test]
    fn a_missing_folder_falls_back_to_the_checkout() {
        let got = resolve_with(None, Path::new("/app"), Path::new("/dev"), |_| false);
        assert_eq!(got, Path::new("/dev"));
        // An environment path that is not a folder is skipped, not used.
        let got = resolve_with(
            Some(PathBuf::from("/gone")),
            Path::new("/app"),
            Path::new("/dev"),
            |_| false,
        );
        assert_eq!(got, Path::new("/dev"));
    }
}
