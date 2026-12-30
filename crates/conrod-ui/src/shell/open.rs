// SPDX-License-Identifier: AGPL-3.0-or-later

//! Opening a folder, a file or a link with the desktop's own program.
//!
//! React called Tauri's `openPath` / `openUrl` (`@tauri-apps/plugin-opener`);
//! the Slint window has no Tauri, so this is the same behaviour through the
//! `opener` crate, with a plain process command as the fallback when `opener`
//! cannot find a handler.
//!
//! `open_path` / `open_url` are the names Settings (L51b) calls; `reveal` is
//! the Explorer "show in folder" behaviour React also got from Tauri.

// The shell's opening helpers: the screen lanes call them as they land, and
// the platform commands are covered by the tests below.
#![allow(dead_code)]

use std::path::Path;
use std::process::Command;

/// The desktop this build runs on, for the fallback commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Desktop {
    Windows,
    MacOs,
    Linux,
}

pub fn desktop() -> Desktop {
    #[cfg(target_os = "windows")]
    {
        Desktop::Windows
    }
    #[cfg(target_os = "macos")]
    {
        Desktop::MacOs
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        Desktop::Linux
    }
}

/// What a target string is: a link, or a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Url,
    Path,
}

/// A link is anything with a scheme React passed to `openUrl` (`http(s)`, and
/// `mailto:` for the About page's address); everything else is a path.
pub fn classify(target: &str) -> Target {
    let target = target.trim();
    if target.starts_with("http://")
        || target.starts_with("https://")
        || target.starts_with("mailto:")
    {
        Target::Url
    } else {
        Target::Path
    }
}

/// The command that opens a target when the `opener` crate cannot: macOS
/// `open`, Linux `xdg-open`, Windows `rundll32.exe url.dll,FileProtocolHandler`.
pub fn open_command(desktop: Desktop) -> &'static [&'static str] {
    match desktop {
        Desktop::Windows => &["rundll32.exe", "url.dll,FileProtocolHandler"],
        Desktop::MacOs => &["open"],
        Desktop::Linux => &["xdg-open"],
    }
}

/// The command that shows a file in its folder: Explorer selects it on
/// Windows, Finder reveals it on macOS, and Linux opens the folder.
pub fn reveal_command(desktop: Desktop) -> &'static [&'static str] {
    match desktop {
        Desktop::Windows => &["explorer.exe", "/select,"],
        Desktop::MacOs => &["open", "-R"],
        Desktop::Linux => &["xdg-open"],
    }
}

/// Open `path` in the desktop's file manager (or whatever opens that folder).
/// A failure is the caller's to show; opening a folder is a convenience, so
/// most callers ignore it.
pub fn open_path(path: &str) -> Result<(), String> {
    match opener::open(path) {
        Ok(()) => Ok(()),
        Err(error) => run(open_command(desktop()), Path::new(path))
            .map_err(|fallback| format!("{error}; {fallback}")),
    }
}

/// Open `url` in the default browser.
pub fn open_url(url: &str) -> Result<(), String> {
    match opener::open_browser(url) {
        Ok(()) => Ok(()),
        Err(error) => run(open_command(desktop()), Path::new(url))
            .map_err(|fallback| format!("{error}; {fallback}")),
    }
}

/// Show `path` in its folder: Explorer selects it on Windows, Finder reveals
/// it on macOS, and the file manager opens the folder on Linux. `opener`'s own
/// `reveal` is behind a feature this workspace does not enable, so the
/// platform's command is used directly.
pub fn reveal(path: &str) -> Result<(), String> {
    let path = Path::new(path);
    let target = if desktop() == Desktop::Linux {
        path.parent().unwrap_or(path)
    } else {
        path
    };
    run(reveal_command(desktop()), target)
}

/// The fallback: the platform's own command, with the target as its last word.
fn run(prefix: &'static [&'static str], target: &Path) -> Result<(), String> {
    let (program, args) = prefix
        .split_first()
        .ok_or_else(|| "empty command".to_string())?;
    let mut child = Command::new(program)
        .args(args)
        .arg(target)
        .spawn()
        .map_err(|error| format!("{program}: {error}"))?;
    let _ = std::thread::Builder::new()
        .name("conrod-open-reap".into())
        .spawn(move || {
            let _ = child.wait();
        });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scheme_is_a_link_and_everything_else_is_a_path() {
        assert_eq!(
            classify("https://github.com/24th-Frame-Media/conrod"),
            Target::Url
        );
        assert_eq!(classify("http://localhost:8080/x"), Target::Url);
        assert_eq!(classify("mailto:hello@example.com"), Target::Url);
        assert_eq!(classify("/home/kapsikkum/.conrod"), Target::Path);
        assert_eq!(classify(r"C:\Users\kapsikkum\.conrod"), Target::Path);
        assert_eq!(classify("https://x"), classify("  https://x  "));
    }

    #[test]
    fn each_desktop_opens_with_its_own_command() {
        assert_eq!(
            open_command(Desktop::Windows),
            ["rundll32.exe", "url.dll,FileProtocolHandler"]
        );
        assert_eq!(open_command(Desktop::MacOs), ["open"]);
        assert_eq!(open_command(Desktop::Linux), ["xdg-open"]);
    }

    #[test]
    fn each_desktop_reveals_with_its_own_command() {
        assert_eq!(
            reveal_command(Desktop::Windows),
            ["explorer.exe", "/select,"]
        );
        assert_eq!(reveal_command(Desktop::MacOs), ["open", "-R"]);
        assert_eq!(reveal_command(Desktop::Linux), ["xdg-open"]);
    }
}
