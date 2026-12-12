// SPDX-License-Identifier: GPL-3.0-or-later

//! The native file and folder pickers, and the Slint sheets that stand in for
//! React's `window.prompt` / `window.confirm`.
//!
//! React reached `@tauri-apps/plugin-dialog` (and the browser's own prompt) for
//! these; the Slint window calls `rfd` directly and draws its own prompt and
//! confirm with the kit's `Sheet` (the same look as `ConfirmSheet`).

// The shell's dialog helpers: the screen lanes call them as they land.
#![allow(dead_code)]

use std::cell::RefCell;
use std::path::PathBuf;

use slint::ComponentHandle;

use crate::App;

/// One file-dialog filter: the name the dialog shows, and the extensions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Filter {
    pub name: &'static str,
    pub extensions: &'static [&'static str],
}

/// A CSV file, for Known's import and export.
pub const CSV: Filter = Filter {
    name: "CSV",
    extensions: &["csv"],
};

/// The Import sheet's entry list: CSV or JSON.
pub const CSV_JSON: Filter = Filter {
    name: "CSV or JSON",
    extensions: &["csv", "json"],
};

/// Choose a photo folder: the bridge's `choose_folder`, exactly as the Tauri
/// command opened it. Blocking, like the Tauri dialog it replaces.
pub fn pick_folder() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Choose a photo folder")
        .pick_folder()
}

/// Open one file, filtered.
pub fn pick_file(title: &str, filters: &[Filter]) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title(title);
    for filter in filters {
        dialog = dialog.add_filter(filter.name, filter.extensions);
    }
    dialog.pick_file()
}

/// Choose where to save one file, filtered.
pub fn save_file(title: &str, default_name: &str, filters: &[Filter]) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new()
        .set_title(title)
        .set_file_name(default_name);
    for filter in filters {
        dialog = dialog.add_filter(filter.name, filter.extensions);
    }
    dialog.save_file()
}

/// One answer waiting for the prompt or confirm sheet to close.
type Answer = Box<dyn FnOnce(bool, String)>;

thread_local! {
    /// The prompt's and the confirm's one pending answer. The window has one
    /// of each sheet, so one slot each is the whole state.
    static PROMPT: RefCell<Option<Answer>> = const { RefCell::new(None) };
    static CONFIRM: RefCell<Option<Box<dyn FnOnce(bool)>>> = const { RefCell::new(None) };
}

/// Wire the prompt and confirm sheets' answers. Call once, after the window is
/// built; `prompt` and `confirm` are the only ways in.
pub fn install(app: &App) {
    let weak = app.as_weak();
    app.on_prompt_answered(move |text| {
        let answer = PROMPT.with(|slot| slot.borrow_mut().take());
        if let Some(answer) = answer {
            answer(true, text.to_string());
        }
        if let Some(app) = weak.upgrade() {
            app.global::<crate::Keys>().set_typing(false);
            app.set_prompt_open(false);
        }
    });
    let weak = app.as_weak();
    app.on_prompt_dismissed(move || {
        let answer = PROMPT.with(|slot| slot.borrow_mut().take());
        if let Some(answer) = answer {
            answer(false, String::new());
        }
        if let Some(app) = weak.upgrade() {
            app.global::<crate::Keys>().set_typing(false);
            app.set_prompt_open(false);
        }
    });

    let weak = app.as_weak();
    app.on_confirm_answered(move |go| {
        let answer = CONFIRM.with(|slot| slot.borrow_mut().take());
        if let Some(answer) = answer {
            answer(go);
        }
        if let Some(app) = weak.upgrade() {
            app.set_confirm_open(false);
        }
    });
    let weak = app.as_weak();
    app.on_confirm_dismissed(move || {
        let answer = CONFIRM.with(|slot| slot.borrow_mut().take());
        if let Some(answer) = answer {
            answer(false);
        }
        if let Some(app) = weak.upgrade() {
            app.set_confirm_open(false);
        }
    });
}

/// React's `window.prompt(title, value)`: a sheet with one text field. The
/// answer comes back as `(accepted, text)`; a dismissed sheet is
/// `(false, "")`.
pub fn prompt(
    app: &App,
    title: &str,
    label: &str,
    value: &str,
    confirm_text: &str,
    answered: impl FnOnce(bool, String) + 'static,
) {
    PROMPT.with(|slot| *slot.borrow_mut() = Some(Box::new(answered)));
    app.set_prompt_title(title.into());
    app.set_prompt_label(label.into());
    app.set_prompt_value(value.into());
    app.set_prompt_confirm_text(confirm_text.into());
    // The field takes the keyboard, and the window's shortcuts stay out of it
    // while the sheet is up (the inline field does not set this itself).
    app.global::<crate::Keys>().set_typing(true);
    app.set_prompt_open(true);
}

/// React's `window.confirm(text)`: the kit's confirm plate. `danger` makes
/// the action red for the one thing that cannot be undone.
pub fn confirm(
    app: &App,
    title: &str,
    text: &str,
    confirm_text: &str,
    danger: bool,
    answered: impl FnOnce(bool) + 'static,
) {
    CONFIRM.with(|slot| *slot.borrow_mut() = Some(Box::new(answered)));
    app.set_confirm_title(title.into());
    app.set_confirm_text(text.into());
    app.set_confirm_confirm_text(confirm_text.into());
    app.set_confirm_danger(danger);
    app.set_confirm_open(true);
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    #[test]
    fn the_prompt_answers_once_with_the_field_and_closes() {
        let app = crate::testing::window();
        install(&app);
        let answers = Rc::new(RefCell::new(Vec::new()));
        let got = answers.clone();
        prompt(
            &app,
            "Rename album",
            "Album name",
            "Bathurst",
            "Rename",
            move |accepted, text| got.borrow_mut().push((accepted, text)),
        );
        assert!(app.get_prompt_open());
        assert_eq!(app.get_prompt_value(), "Bathurst");
        assert_eq!(app.get_prompt_confirm_text(), "Rename");
        app.invoke_prompt_answered("Bathurst Thursday".into());
        assert_eq!(
            *answers.borrow(),
            vec![(true, "Bathurst Thursday".to_string())]
        );
        assert!(!app.get_prompt_open(), "the sheet closes on its answer");
        assert!(!app.global::<crate::Keys>().get_typing());
        // The sheet's own close after an answer asks again; the slot is empty.
        app.invoke_prompt_dismissed();
        assert_eq!(answers.borrow().len(), 1);
    }

    #[test]
    fn a_dismissed_prompt_is_a_no_with_no_words() {
        let app = crate::testing::window();
        install(&app);
        let answers = Rc::new(RefCell::new(Vec::new()));
        let got = answers.clone();
        prompt(
            &app,
            "Rename album",
            "Album name",
            "old",
            "Rename",
            move |accepted, text| {
                got.borrow_mut().push((accepted, text));
            },
        );
        app.invoke_prompt_dismissed();
        assert_eq!(*answers.borrow(), vec![(false, String::new())]);
        assert!(!app.get_prompt_open());
    }

    #[test]
    fn the_confirm_answers_its_choice_and_closes() {
        let app = crate::testing::window();
        install(&app);
        let answers = Rc::new(RefCell::new(Vec::new()));
        let got = answers.clone();
        confirm(
            &app,
            "Remove the Conrod Bridge",
            "Remove the Conrod Bridge from Lightroom Classic?",
            "Remove",
            true,
            move |go| got.borrow_mut().push(go),
        );
        assert!(app.get_confirm_open());
        assert!(app.get_confirm_danger());
        app.invoke_confirm_answered(true);
        assert_eq!(*answers.borrow(), vec![true]);
        assert!(!app.get_confirm_open());
        app.invoke_confirm_dismissed();
        assert_eq!(answers.borrow().len(), 1);
    }

    #[test]
    fn the_confirms_plate_is_reacts_440_px_small_dialog() {
        // The comment said 440 px while the default was 520 (L70 cleanup).
        let app = crate::testing::window();
        install(&app);
        app.window().set_size(slint::LogicalSize::new(1440.0, 920.0));
        confirm(&app, "Reset library data", "This removes albums.", "Reset", true, |_| {});
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(0.0, 0.0),
            });
        let panel =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Reset library data")
                .next()
                .expect("the confirm plate is named by its title");
        assert!(
            (panel.size().width - 440.0).abs() < 0.5,
            "the small dialog is 440 px wide, not {}",
            panel.size().width
        );
    }

    #[test]
    fn the_filters_name_their_extensions() {
        assert_eq!(CSV.extensions, ["csv"]);
        assert_eq!(CSV_JSON.extensions, ["csv", "json"]);
    }
}
