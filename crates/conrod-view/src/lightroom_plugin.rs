//! The Lightroom plug-in card's words: the one-line status under the toggle.
//!
//! Port of `frontend/src/lib/lightroomPlugin.mjs`.

use crate::i18n::t;
use crate::types::LightroomPluginStatus;

fn version(text: Option<&str>) -> Option<String> {
    let text = text?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// "Installed v1.0.0 — restart Lightroom to load it", "Lightroom is open:
/// restart it to pick up the update", "Not installed", or the engine's own error.
pub fn plugin_status_line(status: Option<&LightroomPluginStatus>) -> String {
    let Some(status) = status else {
        return t("Checking…", None, None);
    };
    if let Some(error) = status.error.as_deref().filter(|e| !e.is_empty()) {
        return error.to_string();
    }
    if !status.installed {
        return t("Not installed", None, None);
    }
    let tag = version(status.version.as_deref());
    let installed = match &tag {
        Some(tag) => t(
            "Installed v{version}",
            Some(&[("version", tag.clone())]),
            None,
        ),
        None => t("Installed", None, None),
    };
    if status.running && status.needs_update {
        return t(
            "Lightroom is open: restart it to pick up the update",
            None,
            None,
        );
    }
    if status.running {
        return t(
            "{installed}: restart Lightroom to load it",
            Some(&[("installed", installed)]),
            None,
        );
    }
    installed
}

/// The card's plain-language note about which version this build carries.
pub fn plugin_bundle_line(status: Option<&LightroomPluginStatus>) -> Option<String> {
    let status = status?;
    if !status.bundled {
        return Some(t("This build does not carry the plug-in.", None, None));
    }
    let tag = version(Some(status.bundled_version.as_str()))?;
    Some(t(
        "This build carries v{version}.",
        Some(&[("version", tag)]),
        None,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(installed: bool, version: Option<&str>) -> LightroomPluginStatus {
        LightroomPluginStatus {
            installed,
            version: version.map(str::to_string),
            bundled: false,
            bundled_version: String::new(),
            needs_update: false,
            modules: String::new(),
            path: String::new(),
            running: false,
            enabled: false,
            error: None,
        }
    }

    #[test]
    fn an_installed_plugin_says_which_version_and_asks_for_a_restart_only_while_lightroom_is_open()
    {
        assert_eq!(plugin_status_line(None), "Checking…");
        assert_eq!(
            plugin_status_line(Some(&status(false, None))),
            "Not installed"
        );
        assert_eq!(
            plugin_status_line(Some(&status(true, Some("1.0.0")))),
            "Installed v1.0.0"
        );
        let mut running = status(true, Some("1.0.0"));
        running.running = true;
        assert_eq!(
            plugin_status_line(Some(&running)),
            "Installed v1.0.0: restart Lightroom to load it"
        );
        running.needs_update = true;
        assert_eq!(
            plugin_status_line(Some(&running)),
            "Lightroom is open: restart it to pick up the update"
        );
        // A closed Lightroom picks the update up at its next start.
        let mut closed = status(true, Some("0.9.0"));
        closed.needs_update = true;
        assert_eq!(plugin_status_line(Some(&closed)), "Installed v0.9.0");
        assert_eq!(plugin_status_line(Some(&status(true, None))), "Installed");
    }

    #[test]
    fn an_engine_error_is_shown_in_its_own_words_and_the_bundle_line_names_the_version() {
        let mut errored = status(true, None);
        errored.error = Some("cannot write C:\\Modules".into());
        assert_eq!(
            plugin_status_line(Some(&errored)),
            "cannot write C:\\Modules"
        );

        let mut bundled = status(true, Some("1.0.0"));
        bundled.bundled = true;
        bundled.bundled_version = "1.0.0-beta.8".into();
        assert_eq!(
            plugin_bundle_line(Some(&bundled)).as_deref(),
            Some("This build carries v1.0.0-beta.8.")
        );
        let mut bare = status(true, Some("1.0.0"));
        bare.bundled = false;
        assert_eq!(
            plugin_bundle_line(Some(&bare)).as_deref(),
            Some("This build does not carry the plug-in.")
        );
        assert_eq!(plugin_bundle_line(None), None);
    }
}
