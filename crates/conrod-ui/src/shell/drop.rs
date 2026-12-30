// SPDX-License-Identifier: AGPL-3.0-or-later

//! A folder or photo dropped onto the window: the overlay while it hovers, and
//! the Import sheet with that folder once it lands.
//!
//! React listened to Tauri's `onDragDropEvent` (`useFolderDrop`,
//! `frontend/src/state/hooks.ts`) and drew `.drop-overlay`; the Slint window
//! takes winit's own `HoveredFile` / `DroppedFile` through
//! [`crate::shell_events`]. Slint's `DropArea` would be the nicer home, but the
//! winit backend 1.19 never forwards OS file drops to it (there is no
//! `DroppedFile` handling in `i-slint-backend-winit`), so the window events are
//! the only path that works on the real desktop.

use std::path::{Path, PathBuf};

use slint::winit_030::winit::event::WindowEvent;
use slint::ComponentHandle;

use crate::App;

/// Listen for drops on the window. Call once, before the event loop runs; the
/// winit filter itself is `src/window_events.rs`, shared with the chrome and
/// the capture.
pub fn install(app: &App) {
    let weak = app.as_weak();
    crate::window_events::on_window_event(app, move |_window, event| {
        let Some(app) = weak.upgrade() else {
            return;
        };
        match event {
            WindowEvent::HoveredFile(_) => app.set_drop_over(true),
            WindowEvent::HoveredFileCancelled => app.set_drop_over(false),
            WindowEvent::DroppedFile(path) => {
                app.set_drop_over(false);
                accept(&app, path);
            }
            _ => {}
        }
    });
}

/// A dropped path: the Import sheet, ready on its folder.
fn accept(app: &App, path: &Path) {
    let folder = folder_for(path, |path| path.is_dir());
    let text = folder.to_string_lossy().into_owned();
    crate::screens::import::drop_folder(app, &text);
    crate::toast(
        app,
        &conrod_view::i18n::t(
            "Ready to import {folder}. Check the options and press Import.",
            Some(&[("folder", conrod_view::review::filename(&text).to_string())]),
            None,
        ),
        false,
    );
}

/// The folder a dropped path means: a folder is itself, and a file is the
/// folder that holds it. React's `useFolderDrop` stripped only photo
/// extensions (`cr2`, `nef`, `jpg`, …) and passed every other path through,
/// which would hand the Import sheet a file as its root; every file goes to
/// its parent here.
pub fn folder_for(path: &Path, is_dir: impl Fn(&Path) -> bool) -> PathBuf {
    if is_dir(path) {
        return path.to_path_buf();
    }
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| path.to_path_buf(), Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_file_means_its_folder_and_a_folder_means_itself() {
        let dir = Path::new("/shoots/day");
        let file = Path::new("/shoots/day/DSC_0001.NEF");
        assert_eq!(folder_for(dir, |p| p == dir), dir);
        assert_eq!(folder_for(file, |_| false), dir);
        // A sheet file is not a photo, but it is still a file: its folder.
        assert_eq!(
            folder_for(Path::new("/shoots/day/entries.csv"), |_| false),
            dir
        );
        // A bare file name has no parent to give.
        assert_eq!(
            folder_for(Path::new("DSC_0001.NEF"), |_| false),
            Path::new("DSC_0001.NEF")
        );
    }

    /// The overlay is a root property, so the headless backend can drive it:
    /// it exists only while the flag is up, and the groupbox is its one
    /// accessible name (the words inside are decorative).
    #[test]
    fn the_drop_overlay_shows_while_a_drop_hovers() {
        let app = crate::testing::window();
        let found = |app: &crate::App| {
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(
                app,
                "Drop a folder to scan it",
            )
            .count()
        };
        assert_eq!(found(&app), 0, "nothing is dropped at rest");
        app.set_drop_over(true);
        assert_eq!(found(&app), 1, "the overlay is up with its name");
        app.set_drop_over(false);
        assert_eq!(found(&app), 0, "and gone when the drop leaves");
    }

    /// A dropped photo reaches the Import sheet as its folder.
    #[test]
    fn a_dropped_photo_opens_the_import_sheet_on_its_folder() {
        let app = crate::testing::window();
        accept(&app, Path::new("/shoots/day/DSC_0001.NEF"));
        let import = app.global::<crate::ImportState>();
        assert!(import.get_open(), "the sheet opens");
        assert_eq!(import.get_folder(), "/shoots/day");
        assert_eq!(
            import.get_album(),
            "day",
            "the album name follows the folder"
        );
    }
}
