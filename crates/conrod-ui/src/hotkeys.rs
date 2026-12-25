//! The window's one key table: a key press and the shell's scope in, an action
//! out. A port of `frontend/src/state/useHotkeys.ts:47-104` and its two scope
//! helpers (`frontend/src/lib/hotkeyScope.mjs`).
//!
//! Pure on purpose: no window, no Slint component, so a test can pin every row
//! of `docs/plans/slint-nav-parity.md` §3. The root `FocusScope` in
//! `ui/app.slint` sends the keys a page or a sheet did not take to
//! `src/main.rs`, which asks [`action`] and performs the answer. A page's own
//! scope (the grid's arrows, the loupe's viewer keys) accepts first, so the
//! table only ever sees a key its owner passed on — the same split React has
//! between `useHotkeys` and the Viewer's own listener.
//!
//! The rules, in the React handler's order: a typing field or Alt swallows
//! everything; Ctrl/Cmd+I, A and Z come first; any other modifier is left
//! alone; Escape and `?` are global; `+`/`-` only where a grid takes them;
//! F6/F7/F8 and `\` are global but `\` and the grid keys stand down under an
//! open sheet; the review keys follow, and the decision keys stand down under
//! an open sheet while Tab and the arrows stay live.

use conrod_view::layout::Panel;

/// A key as the window sees it. `key` is [`key_name`]'s word for the event,
/// lowercased for a letter so `P` and `p` are one row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Press<'a> {
    pub key: &'a str,
    /// Ctrl or Cmd (`e.ctrlKey || e.metaKey`).
    pub control: bool,
    /// Cmd on its own; folded into `control` by the window.
    pub meta: bool,
    pub shift: bool,
    pub alt: bool,
    /// A held key's repeat (`e.repeat`).
    pub repeat: bool,
}

/// Where the window is when the key lands: the page, the Review view, whether
/// a sheet is up, whether a text field has focus, and whether a chrome control
/// owns Enter and Space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scope<'a> {
    pub page: &'a str,
    /// "grid" or "loupe" in Review; "" elsewhere.
    pub view: &'a str,
    pub sheet_open: bool,
    /// A text field has focus: `isEditableTarget` is true.
    pub typing: bool,
    /// A focused pressable control inside chrome: `ownsActivationKeys`.
    pub chrome: bool,
}

/// The Review views a key can choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Grid,
    Loupe,
}

impl View {
    pub fn id(self) -> &'static str {
        match self {
            View::Grid => "grid",
            View::Loupe => "loupe",
        }
    }
}

/// A decision a key asks for, before it is turned into mark values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// 0–5: that many stars (0 clears back to the measured rating).
    Stars(i32),
    Cull,
    Keep,
    /// U: clear keeper, reject and stars.
    Clear,
    /// B: keep this frame, cull the rest of its stack.
    KeepStack,
    /// Shift+B: cull the whole stack.
    CullStack,
}

/// Loupe's overlay toggle (`O`: the subject boxes, with their labels),
/// handled at the window root so it still works before the stage
/// `FocusScope` has focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoupeKey {
    Boxes,
}

/// One thing a key does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    OpenImport,
    SelectAll,
    Undo,
    Redo,
    /// Escape: a sheet first, then the loupe, then Review's own escape.
    CloseOverlays,
    ToggleHelp,
    /// `+`, `=`, `-`, `_`: the grid's cell size.
    StepSize(i32),
    TogglePanel(Panel),
    ToggleAllPanels,
    /// Tab / Shift+Tab.
    NextBurst(i32),
    /// → / J and ← / K; `repeat` says the key is held.
    StepFrame {
        delta: i32,
        repeat: bool,
    },
    /// ↓ / ↑: the row below or above in a grid, the next or previous burst in
    /// the loupe.
    StepRow(i32),
    /// Home (`false`) / End.
    Jump(bool),
    /// Page Down / Page Up.
    Page(i32),
    Mark(Mark),
    ToggleSelection,
    NextUndecided,
    Enter,
    OpenViewer,
    SetView(View),
    /// The loupe surface's overlay toggles.
    Loupe(LoupeKey),
}

/// Whether a page id names React's `Review` (the shell's id is lowercase).
pub fn is_review(page: &str) -> bool {
    page.eq_ignore_ascii_case("review")
}

/// Whether a page id names React's `Library`.
pub fn is_library(page: &str) -> bool {
    page.eq_ignore_ascii_case("library")
}

/// The size keys belong to a grid: the album grid on Library, the burst grid
/// in Review. The loupe keeps `+` and `-` for its zoom.
fn takes_size(scope: &Scope) -> bool {
    is_library(scope.page) || (is_review(scope.page) && scope.view == "grid")
}

fn is_key(text: &str, key: slint::platform::Key) -> bool {
    let wanted: char = key.into();
    text.len() == wanted.len_utf8() && text.starts_with(wanted)
}

/// A key event's text as the table names it: ASCII letters lowered, the special
/// keys spelled out (`escape`, `tab`, `arrowright`, `enter`, `delete`, `f6`…)
/// and a plain character kept as it is (`?`, `\`, `+`, ` `).
pub fn key_name(text: &str) -> String {
    use slint::platform::Key;
    let special = [
        (Key::Escape, "escape"),
        (Key::Tab, "tab"),
        (Key::Backtab, "tab"),
        (Key::Return, "enter"),
        (Key::Delete, "delete"),
        (Key::UpArrow, "arrowup"),
        (Key::DownArrow, "arrowdown"),
        (Key::LeftArrow, "arrowleft"),
        (Key::RightArrow, "arrowright"),
        (Key::Home, "home"),
        (Key::End, "end"),
        (Key::PageUp, "pageup"),
        (Key::PageDown, "pagedown"),
        (Key::F6, "f6"),
        (Key::F7, "f7"),
        (Key::F8, "f8"),
    ];
    for (key, name) in special {
        if is_key(text, key) {
            return name.to_string();
        }
    }
    text.to_ascii_lowercase()
}

/// One key press, decided. `None` means the key is not the window's: it is
/// ignored (a typing field, Alt, an unhandled key) or belongs to a page.
pub fn action(press: &Press, scope: &Scope) -> Option<Action> {
    if scope.typing || press.alt {
        return None;
    }
    let command = press.control || press.meta;
    let key = press.key.to_ascii_lowercase();
    if command && key == "i" && !press.shift {
        return Some(Action::OpenImport);
    }
    if command && key == "a" && is_review(scope.page) && !press.shift && !scope.sheet_open {
        return Some(Action::SelectAll);
    }
    if command && key == "z" {
        if !is_review(scope.page) {
            return None;
        }
        return Some(if press.shift {
            Action::Redo
        } else {
            Action::Undo
        });
    }
    if command {
        return None;
    }
    if key == "escape" {
        return Some(Action::CloseOverlays);
    }
    if key == "?" {
        return Some(Action::ToggleHelp);
    }
    if (scope.page == "loupe-demo" || (is_review(scope.page) && scope.view == View::Loupe.id()))
        && !scope.sheet_open
    {
        match key.as_str() {
            "o" => return Some(Action::Loupe(LoupeKey::Boxes)),
            _ => {}
        }
    }
    if matches!(key.as_str(), "+" | "=" | "-" | "_") && !scope.sheet_open && takes_size(scope) {
        let delta = if key == "+" || key == "=" { 1 } else { -1 };
        return Some(Action::StepSize(delta));
    }
    if key == "f6" {
        return Some(Action::TogglePanel(Panel::Strip));
    }
    if key == "f7" {
        return Some(Action::TogglePanel(Panel::Side));
    }
    if key == "f8" {
        return Some(Action::TogglePanel(Panel::Insp));
    }
    if key == "\\" && !scope.sheet_open {
        return Some(Action::ToggleAllPanels);
    }
    if !is_review(scope.page) {
        return None;
    }
    if key == "tab" {
        return Some(Action::NextBurst(if press.shift { -1 } else { 1 }));
    }
    if key == "arrowright" || key == "j" {
        return Some(Action::StepFrame {
            delta: 1,
            repeat: press.repeat,
        });
    }
    if key == "arrowleft" || key == "k" {
        return Some(Action::StepFrame {
            delta: -1,
            repeat: press.repeat,
        });
    }
    if key == "arrowdown" {
        return Some(Action::StepRow(1));
    }
    if key == "arrowup" {
        return Some(Action::StepRow(-1));
    }
    if key == "home" || key == "end" {
        return Some(Action::Jump(key == "end"));
    }
    if key == "pagedown" || key == "pageup" {
        return Some(Action::Page(if key == "pagedown" { 1 } else { -1 }));
    }
    // A modal owns the decision keys; the arrows and Tab above stay live, as
    // React's handler has them above the `dialog[open]` check.
    if scope.sheet_open {
        return None;
    }
    if let Some(digit) = key.chars().next() {
        if key.chars().count() == 1 && ('0'..='5').contains(&digit) {
            return Some(Action::Mark(Mark::Stars(digit as i32 - '0' as i32)));
        }
    }
    match key.as_str() {
        "x" | "delete" => Some(Action::Mark(Mark::Cull)),
        "p" => Some(Action::Mark(Mark::Keep)),
        "u" => Some(Action::Mark(Mark::Clear)),
        "b" => Some(Action::Mark(if press.shift {
            Mark::CullStack
        } else {
            Mark::KeepStack
        })),
        "s" => Some(Action::ToggleSelection),
        "n" => Some(Action::NextUndecided),
        "enter" if !scope.chrome => Some(Action::Enter),
        " " if !scope.chrome => Some(Action::OpenViewer),
        "g" => Some(Action::SetView(View::Grid)),
        "e" => Some(Action::SetView(View::Loupe)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: &'static str) -> Press<'static> {
        Press {
            key,
            control: false,
            meta: false,
            shift: false,
            alt: false,
            repeat: false,
        }
    }

    fn command(key: &'static str) -> Press<'static> {
        Press {
            control: true,
            ..press(key)
        }
    }

    fn shifted(key: &'static str) -> Press<'static> {
        Press {
            shift: true,
            ..press(key)
        }
    }

    fn scope(page: &'static str) -> Scope<'static> {
        Scope {
            page,
            view: "grid",
            sheet_open: false,
            typing: false,
            chrome: false,
        }
    }

    fn review() -> Scope<'static> {
        scope("Review")
    }

    #[test]
    fn ctrl_i_opens_import_from_every_page() {
        for page in ["Library", "Review", "Scan", "Settings"] {
            assert_eq!(
                action(&command("i"), &scope(page)),
                Some(Action::OpenImport)
            );
        }
        assert_eq!(
            action(
                &Press {
                    control: true,
                    shift: true,
                    ..press("i")
                },
                &review()
            ),
            None,
            "no Shift"
        );
    }

    #[test]
    fn ctrl_a_selects_every_frame_only_in_review_and_not_under_a_sheet() {
        assert_eq!(action(&command("a"), &review()), Some(Action::SelectAll));
        assert_eq!(action(&command("a"), &scope("Library")), None);
        assert_eq!(
            action(
                &command("a"),
                &Scope {
                    sheet_open: true,
                    ..review()
                }
            ),
            None
        );
        assert_eq!(
            action(
                &Press {
                    control: true,
                    shift: true,
                    ..press("a")
                },
                &review()
            ),
            None
        );
    }

    #[test]
    fn ctrl_z_undoes_ctrl_shift_z_redoes_only_in_review() {
        assert_eq!(action(&command("z"), &review()), Some(Action::Undo));
        assert_eq!(
            action(
                &Press {
                    control: true,
                    shift: true,
                    ..press("z")
                },
                &review()
            ),
            Some(Action::Redo)
        );
        assert_eq!(action(&command("z"), &scope("Library")), None);
        // Undo works under a sheet, as React undoes before its dialog check.
        assert_eq!(
            action(
                &command("z"),
                &Scope {
                    sheet_open: true,
                    ..review()
                }
            ),
            Some(Action::Undo)
        );
    }

    #[test]
    fn escape_closes_overlays_from_every_page() {
        for page in ["Library", "Review", "Scan", "Settings"] {
            assert_eq!(
                action(&press("escape"), &scope(page)),
                Some(Action::CloseOverlays)
            );
        }
    }

    #[test]
    fn question_toggles_the_shortcuts_sheet() {
        assert_eq!(
            action(&press("?"), &scope("Library")),
            Some(Action::ToggleHelp)
        );
        assert_eq!(action(&press("?"), &review()), Some(Action::ToggleHelp));
        // Typed from a keyboard where Shift+/ spells "?", not Ctrl+?.
        assert_eq!(action(&shifted("?"), &review()), Some(Action::ToggleHelp));
    }

    #[test]
    fn plus_and_minus_step_the_cells_only_where_a_grid_takes_them() {
        assert_eq!(
            action(&press("+"), &scope("Library")),
            Some(Action::StepSize(1))
        );
        assert_eq!(
            action(&press("="), &scope("Library")),
            Some(Action::StepSize(1))
        );
        assert_eq!(
            action(&press("-"), &scope("Library")),
            Some(Action::StepSize(-1))
        );
        assert_eq!(
            action(&press("_"), &scope("Library")),
            Some(Action::StepSize(-1))
        );
        assert_eq!(action(&press("+"), &review()), Some(Action::StepSize(1)));
        let loupe = Scope {
            view: "loupe",
            ..review()
        };
        assert_eq!(
            action(&press("+"), &loupe),
            None,
            "the loupe keeps + for zoom"
        );
        assert_eq!(action(&press("+"), &scope("Scan")), None);
        assert_eq!(
            action(
                &press("+"),
                &Scope {
                    sheet_open: true,
                    ..review()
                }
            ),
            None
        );
    }

    #[test]
    fn f6_f7_f8_toggle_the_filmstrip_sidebar_and_inspector() {
        assert_eq!(
            action(&press("f6"), &review()),
            Some(Action::TogglePanel(Panel::Strip))
        );
        assert_eq!(
            action(&press("f7"), &scope("Library")),
            Some(Action::TogglePanel(Panel::Side))
        );
        assert_eq!(
            action(&press("f8"), &review()),
            Some(Action::TogglePanel(Panel::Insp))
        );
        // React sends F8 everywhere; a mode without an inspector ignores it.
        assert_eq!(
            action(&press("f8"), &scope("Library")),
            Some(Action::TogglePanel(Panel::Insp))
        );
    }

    #[test]
    fn backslash_hides_or_restores_every_panel_except_under_a_sheet() {
        assert_eq!(
            action(&press("\\"), &scope("Library")),
            Some(Action::ToggleAllPanels)
        );
        assert_eq!(
            action(
                &press("\\"),
                &Scope {
                    sheet_open: true,
                    ..review()
                }
            ),
            None
        );
    }

    #[test]
    fn tab_and_shift_tab_move_bursts_in_review() {
        assert_eq!(action(&press("tab"), &review()), Some(Action::NextBurst(1)));
        assert_eq!(
            action(&shifted("tab"), &review()),
            Some(Action::NextBurst(-1))
        );
        assert_eq!(action(&press("tab"), &scope("Library")), None);
        // A sheet leaves Tab to the page: React runs it before the dialog check.
        assert_eq!(
            action(
                &press("tab"),
                &Scope {
                    sheet_open: true,
                    ..review()
                }
            ),
            Some(Action::NextBurst(1))
        );
    }

    #[test]
    fn right_and_j_step_frames_on_left_and_k_step_back() {
        for key in ["arrowright", "j"] {
            assert_eq!(
                action(&press(key), &review()),
                Some(Action::StepFrame {
                    delta: 1,
                    repeat: false
                })
            );
        }
        for key in ["arrowleft", "k"] {
            assert_eq!(
                action(&press(key), &review()),
                Some(Action::StepFrame {
                    delta: -1,
                    repeat: false
                })
            );
        }
        let held = Press {
            repeat: true,
            ..press("arrowright")
        };
        assert_eq!(
            action(&held, &review()),
            Some(Action::StepFrame {
                delta: 1,
                repeat: true
            })
        );
        assert_eq!(action(&press("j"), &scope("Library")), None);
    }

    #[test]
    fn down_and_up_step_rows() {
        assert_eq!(
            action(&press("arrowdown"), &review()),
            Some(Action::StepRow(1))
        );
        assert_eq!(
            action(&press("arrowup"), &review()),
            Some(Action::StepRow(-1))
        );
        assert_eq!(action(&press("arrowdown"), &scope("Scan")), None);
    }

    #[test]
    fn home_end_and_the_page_keys_jump_on_review_only() {
        assert_eq!(action(&press("home"), &review()), Some(Action::Jump(false)));
        assert_eq!(action(&press("end"), &review()), Some(Action::Jump(true)));
        assert_eq!(action(&press("pagedown"), &review()), Some(Action::Page(1)));
        assert_eq!(action(&press("pageup"), &review()), Some(Action::Page(-1)));
        assert_eq!(action(&press("home"), &scope("Library")), None);
    }

    #[test]
    fn digits_one_to_five_set_stars_and_zero_clears_them() {
        for digit in 0..=5 {
            let key = match digit {
                0 => "0",
                1 => "1",
                2 => "2",
                3 => "3",
                4 => "4",
                _ => "5",
            };
            assert_eq!(
                action(&press(key), &review()),
                Some(Action::Mark(Mark::Stars(digit)))
            );
        }
        assert_eq!(action(&press("6"), &review()), None);
    }

    #[test]
    fn x_and_delete_cull_and_p_keeps() {
        assert_eq!(
            action(&press("x"), &review()),
            Some(Action::Mark(Mark::Cull))
        );
        assert_eq!(
            action(&press("delete"), &review()),
            Some(Action::Mark(Mark::Cull))
        );
        assert_eq!(
            action(&press("p"), &review()),
            Some(Action::Mark(Mark::Keep))
        );
        assert_eq!(
            action(&press("X"), &review()),
            Some(Action::Mark(Mark::Cull)),
            "shifted X is still cull"
        );
        assert_eq!(action(&press("x"), &scope("Library")), None);
    }

    #[test]
    fn u_clears_and_b_or_shift_b_act_on_the_stack() {
        assert_eq!(
            action(&press("u"), &review()),
            Some(Action::Mark(Mark::Clear))
        );
        assert_eq!(
            action(&press("b"), &review()),
            Some(Action::Mark(Mark::KeepStack))
        );
        assert_eq!(
            action(&shifted("b"), &review()),
            Some(Action::Mark(Mark::CullStack))
        );
    }

    #[test]
    fn s_toggles_selection_and_n_jumps_to_the_next_undecided_frame() {
        assert_eq!(
            action(&press("s"), &review()),
            Some(Action::ToggleSelection)
        );
        assert_eq!(action(&press("n"), &review()), Some(Action::NextUndecided));
        assert_eq!(action(&press("s"), &scope("Library")), None);
    }

    #[test]
    fn enter_opens_the_photo_unless_a_chrome_control_owns_it() {
        assert_eq!(action(&press("enter"), &review()), Some(Action::Enter));
        let chrome = Scope {
            chrome: true,
            ..review()
        };
        assert_eq!(action(&press("enter"), &chrome), None);
    }

    #[test]
    fn space_opens_the_viewer_outside_a_sheet_and_not_on_a_chrome_control() {
        assert_eq!(action(&press(" "), &review()), Some(Action::OpenViewer));
        assert_eq!(
            action(
                &press(" "),
                &Scope {
                    sheet_open: true,
                    ..review()
                }
            ),
            None
        );
        let chrome = Scope {
            chrome: true,
            ..review()
        };
        assert_eq!(action(&press(" "), &chrome), None);
    }

    #[test]
    fn g_e_c_choose_the_review_view_in_review_only() {
        assert_eq!(
            action(&press("g"), &review()),
            Some(Action::SetView(View::Grid))
        );
        assert_eq!(
            action(&press("e"), &review()),
            Some(Action::SetView(View::Loupe))
        );
        assert_eq!(action(&press("c"), &review()), None);
        for page in ["Library", "Scan", "Settings"] {
            assert_eq!(action(&press("g"), &scope(page)), None);
        }
    }

    #[test]
    fn a_sheet_keeps_the_decision_keys_out_but_leaves_frames_navigation_live() {
        let sheet = Scope {
            sheet_open: true,
            ..review()
        };
        for key in ["0", "5", "x", "p", "u", "b", "s", "n", "enter", " "] {
            assert_eq!(action(&press(key), &sheet), None, "{key} under a sheet");
        }
        for key in ["arrowleft", "arrowright", "arrowdown", "arrowup", "tab"] {
            assert!(action(&press(key), &sheet).is_some(), "{key} stays live");
        }
    }

    #[test]
    fn typing_or_alt_ignores_every_key() {
        for key in ["p", "x", "escape", "?", "f7", "\\", "tab", "arrowright"] {
            let typing = Scope {
                typing: true,
                ..review()
            };
            assert_eq!(action(&press(key), &typing), None, "{key} while typing");
            let alt = Press {
                alt: true,
                ..press(key)
            };
            assert_eq!(action(&alt, &review()), None, "{key} with Alt");
        }
    }

    #[test]
    fn modified_letters_other_than_i_a_and_z_are_left_to_the_page() {
        for key in ["p", "x", "s", "g", "e", "c", "n", "b"] {
            assert_eq!(action(&command(key), &review()), None, "Ctrl+{key}");
        }
        let meta = Press {
            meta: true,
            ..press("x")
        };
        assert_eq!(action(&meta, &review()), None);
    }

    #[test]
    fn the_loupe_boxes_key_works_without_stage_focus() {
        let loupe = Scope {
            view: View::Loupe.id(),
            ..review()
        };
        assert_eq!(
            action(&press("o"), &loupe),
            Some(Action::Loupe(LoupeKey::Boxes))
        );
        assert_eq!(
            action(&press("O"), &loupe),
            Some(Action::Loupe(LoupeKey::Boxes))
        );
        assert_eq!(
            action(&press("l"), &loupe),
            None,
            "O alone toggles the boxes"
        );

        let demo = Scope {
            page: "loupe-demo",
            view: "",
            ..review()
        };
        assert_eq!(
            action(&press("o"), &demo),
            Some(Action::Loupe(LoupeKey::Boxes))
        );

        assert_eq!(action(&press("o"), &review()), None);
        assert_eq!(action(&press("l"), &review()), None);
        assert_eq!(
            action(
                &press("o"),
                &Scope {
                    sheet_open: true,
                    ..loupe
                }
            ),
            None
        );
        assert_eq!(action(&command("o"), &loupe), None);
        assert_eq!(action(&command("l"), &loupe), None);
    }

    #[test]
    fn a_key_event_names_itself_for_the_table() {
        use slint::platform::Key;
        let named = |key: Key| {
            let text: slint::SharedString = key.into();
            key_name(&text)
        };
        assert_eq!(named(Key::Escape), "escape");
        assert_eq!(named(Key::Tab), "tab");
        assert_eq!(named(Key::Backtab), "tab");
        assert_eq!(named(Key::Return), "enter");
        assert_eq!(named(Key::Delete), "delete");
        assert_eq!(named(Key::RightArrow), "arrowright");
        assert_eq!(named(Key::LeftArrow), "arrowleft");
        assert_eq!(named(Key::UpArrow), "arrowup");
        assert_eq!(named(Key::DownArrow), "arrowdown");
        assert_eq!(named(Key::F6), "f6");
        assert_eq!(named(Key::F7), "f7");
        assert_eq!(named(Key::F8), "f8");
        assert_eq!(key_name("P"), "p");
        assert_eq!(key_name("?"), "?");
        assert_eq!(key_name("\\"), "\\");
        assert_eq!(key_name(" "), " ");
    }
}

/// The window's own share: the root scope, the shell host, and the shortcuts
/// sheet, driven through the testing backend.
#[cfg(test)]
mod window_tests {
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;

    use conrod_view::layout::LayoutMode;
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::{ComponentHandle, LogicalPosition};

    use crate::navigation::Page;
    use crate::prefs::Prefs;
    use crate::testing::window;
    use crate::{
        install_hotkeys, install_shell, open_sheet, App, AppState, Keys, Shell, ShellState,
    };

    /// A window on the testing backend with the shell and the root hotkeys
    /// wired, and a prefs file in its own directory.
    struct Fixture {
        app: App,
        state: Rc<RefCell<ShellState>>,
        dir: PathBuf,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn fixture(name: &str, page: Page, view: &'static str) -> Fixture {
        let dir =
            std::env::temp_dir().join(format!("conrod-hotkeys-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a test directory");
        let app = window();
        app.global::<AppState>().set_page(page.id().into());
        let state = Rc::new(RefCell::new(ShellState::new(
            page,
            view,
            false,
            false,
            Prefs::load(dir.join("ui-prefs.json")),
        )));
        install_shell(&app, state.clone());
        install_hotkeys(&app, state.clone());
        Fixture { app, state, dir }
    }

    fn key(app: &App, key: Key) {
        let text: slint::SharedString = key.into();
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }

    fn text(app: &App, pressed: &str) {
        let text: slint::SharedString = pressed.into();
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }

    fn with_modifier(app: &App, modifier: Key, pressed: &str) {
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: modifier.into(),
        });
        text(app, pressed);
        app.window().dispatch_event(WindowEvent::KeyReleased {
            text: modifier.into(),
        });
    }

    fn click(app: &App, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Left,
            },
            WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            },
        ] {
            app.window().dispatch_event(event);
        }
    }

    #[test]
    fn arrows_and_escape_leave_the_viewer_stage_for_the_global_navigation_handler() {
        let fix = fixture("stage-arrows", Page::Review, "loupe");
        let app = &fix.app;
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 920.0));
        let seen = Rc::new(RefCell::new(Vec::new()));
        let recorded = seen.clone();
        app.global::<Shell>()
            .on_hotkey(move |verb, arg| recorded.borrow_mut().push((verb.to_string(), arg)));
        click(app, 500.0, 350.0);
        key(app, Key::RightArrow);
        key(app, Key::DownArrow);
        assert_eq!(
            *seen.borrow(),
            vec![("step-frame".into(), 1), ("step-row".into(), 1)]
        );
        key(app, Key::Escape);
        assert_eq!(fix.state.borrow().view, "grid");
        assert_eq!(fix.state.borrow().page, Page::Review);
    }

    #[test]
    fn arrows_still_reach_review_after_a_toolbar_button_takes_focus() {
        let fix = fixture("button-arrows", Page::Review, "grid");
        let app = &fix.app;
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 920.0));
        app.global::<crate::ReviewBodyState>().set_has_frame(true);
        let seen = Rc::new(RefCell::new(Vec::new()));
        let recorded = seen.clone();
        app.global::<Shell>()
            .on_hotkey(move |verb, arg| recorded.borrow_mut().push((verb.to_string(), arg)));
        let button = i_slint_backend_testing::ElementHandle::find_by_accessible_label(
            app,
            "Select several photos",
        )
        .filter(|item| item.size().width > 0.0 && item.size().height > 0.0)
        .next()
        .expect("visible Select button");
        let at = button.absolute_position();
        let size = button.size();
        click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        seen.borrow_mut().clear();
        key(app, Key::RightArrow);
        key(app, Key::DownArrow);
        assert_eq!(
            *seen.borrow(),
            vec![("step-frame".into(), 1), ("step-row".into(), 1)]
        );
    }

    /// Every verb the shell hands to Review, as it arrives.
    fn verbs(app: &App) -> Rc<RefCell<Vec<(String, i32)>>> {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let recorded = seen.clone();
        app.global::<Shell>()
            .on_hotkey(move |verb, arg| recorded.borrow_mut().push((verb.to_string(), arg)));
        seen
    }

    /// The first control named `label` that is drawn, pressed in its middle.
    fn press_label(app: &App, label: &str) {
        let found = i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label)
            .find(|item| item.size().width > 0.0 && item.size().height > 0.0)
            .unwrap_or_else(|| panic!("no control named {label}"));
        let at = found.absolute_position();
        let size = found.size();
        click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    }

    /// Let the `changed` handlers of the last event run.
    fn settle(app: &App) {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
    }

    #[test]
    fn shift_with_a_cursor_key_picks_along_the_way() {
        let fix = fixture("shift-arrows", Page::Review, "grid");
        let app = &fix.app;
        let seen = verbs(app);
        for key in [Key::RightArrow, Key::UpArrow, Key::End, Key::PageUp] {
            let text: slint::SharedString = key.into();
            with_modifier(app, Key::Shift, &text);
        }
        assert_eq!(
            *seen.borrow(),
            vec![
                ("extend-frame".to_string(), 1),
                ("extend-row".into(), -1),
                ("extend-jump".into(), 1),
                ("extend-page".into(), -1)
            ]
        );
    }

    #[test]
    fn a_menu_has_the_arrows_while_it_is_open_and_gives_them_back() {
        let fix = fixture("menu-arrows", Page::Review, "grid");
        let app = &fix.app;
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 920.0));
        settle(app);
        let seen = verbs(app);
        press_label(app, "View");
        settle(app);
        assert_eq!(
            app.global::<crate::ReviewTopState>().get_open_menu(),
            "view"
        );
        key(app, Key::DownArrow);
        assert!(seen.borrow().is_empty(), "the open menu walks its own rows");
        key(app, Key::Escape);
        settle(app);
        assert_eq!(app.global::<crate::ReviewTopState>().get_open_menu(), "");
        key(app, Key::DownArrow);
        assert_eq!(*seen.borrow(), vec![("step-row".to_string(), 1)]);
    }

    #[test]
    fn choosing_a_group_leaves_the_arrows_with_the_wall() {
        let fix = fixture("group-arrows", Page::Review, "grid");
        let app = &fix.app;
        app.window()
            .set_size(slint::LogicalSize::new(2000.0, 1000.0));
        let top = app.global::<crate::ReviewTopState>();
        top.set_group_options(slint::ModelRc::from(["bursts".into(), "flat".into()]));
        settle(app);
        let picks = Rc::new(RefCell::new(Vec::new()));
        let recorded = picks.clone();
        top.on_grouping_picked(move |group| recorded.borrow_mut().push(group.to_string()));
        let seen = verbs(app);
        press_label(app, "Group");
        key(app, Key::DownArrow);
        key(app, Key::DownArrow);
        key(app, Key::Return);
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
        assert_eq!(*picks.borrow(), vec!["flat"]);
        assert!(seen.borrow().is_empty(), "the menu had those keys");
        key(app, Key::DownArrow);
        assert_eq!(*seen.borrow(), vec![("step-row".to_string(), 1)]);
    }

    #[test]
    fn leaving_the_search_box_gives_the_keys_to_the_wall() {
        let fix = fixture("search-arrows", Page::Review, "grid");
        let app = &fix.app;
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 920.0));
        settle(app);
        let seen = verbs(app);
        press_label(app, "Search photos");
        text(app, "24");
        assert!(app.global::<Keys>().get_typing());
        assert_eq!(app.global::<crate::ReviewTopState>().get_search(), "24");
        key(app, Key::Return);
        assert!(
            !app.global::<Keys>().get_typing(),
            "Enter goes on to what it found"
        );
        assert_eq!(app.global::<crate::ReviewTopState>().get_search(), "24");
        key(app, Key::RightArrow);
        assert_eq!(*seen.borrow(), vec![("step-frame".to_string(), 1)]);
        press_label(app, "Search photos");
        key(app, Key::Escape);
        assert_eq!(
            app.global::<crate::ReviewTopState>().get_search(),
            "",
            "Escape empties it"
        );
        assert_eq!(fix.state.borrow().page, Page::Review, "and goes no further");
        key(app, Key::RightArrow);
        assert_eq!(seen.borrow().len(), 2);
        // A click on a control lets the box go as well.
        press_label(app, "Search photos");
        assert!(app.global::<Keys>().get_typing());
        press_label(app, "Select several photos");
        assert!(!app.global::<Keys>().get_typing());
        key(app, Key::RightArrow);
        assert_eq!(seen.borrow().len(), 3);
    }

    #[test]
    fn the_keys_go_with_the_page() {
        let fix = fixture("page-keys", Page::Library, "");
        let app = &fix.app;
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 920.0));
        let library = app.global::<crate::LibraryState>();
        library.set_has_albums(true);
        let steps = Rc::new(RefCell::new(Vec::new()));
        let recorded = steps.clone();
        library.on_card_nav(move |dx, dy| recorded.borrow_mut().push((dx, dy)));
        let seen = verbs(app);
        app.invoke_take_hotkeys();
        key(app, Key::DownArrow);
        assert_eq!(*steps.borrow(), vec![(0, 1)]);
        crate::set_page(app, &fix.state, Page::Review);
        settle(app);
        key(app, Key::DownArrow);
        assert_eq!(*seen.borrow(), vec![("step-row".to_string(), 1)]);
        crate::set_page(app, &fix.state, Page::Library);
        settle(app);
        key(app, Key::RightArrow);
        assert_eq!(*steps.borrow(), vec![(0, 1), (1, 0)]);
        // The window's own keys still answer from the wall.
        key(app, Key::F7);
        assert!(app.global::<Shell>().get_side_hidden());
    }

    #[test]
    fn escape_lets_the_picked_photos_go_before_it_leaves_the_grid() {
        let fix = fixture("picks-escape", Page::Library, "grid");
        let app = &fix.app;
        crate::set_page(app, &fix.state, Page::Review);
        let body = app.global::<crate::ReviewBodyState>();
        body.set_picked_count(2);
        let weak = app.as_weak();
        body.on_bulk(move |action| {
            assert_eq!(action, "clear-selection");
            weak.unwrap()
                .global::<crate::ReviewBodyState>()
                .set_picked_count(0);
        });
        key(app, Key::Escape);
        assert_eq!(body.get_picked_count(), 0);
        assert_eq!(fix.state.borrow().page, Page::Review);
        key(app, Key::Escape);
        assert_eq!(fix.state.borrow().page, Page::Library);
    }

    #[test]
    fn the_loupe_has_its_keys_without_a_click_and_the_space_that_opened_it_is_no_zoom() {
        let fix = fixture("loupe-keys", Page::Review, "grid");
        let app = &fix.app;
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 920.0));
        settle(app);
        let loupe = app.global::<crate::LoupeState>();
        let zooms = Rc::new(RefCell::new(0));
        let recorded = zooms.clone();
        loupe.on_toggle_zoom(move |x, _| {
            assert!(x < 0.0, "about the subject: the pointer is elsewhere");
            *recorded.borrow_mut() += 1;
        });
        text(app, " ");
        assert_eq!(fix.state.borrow().view, "loupe");
        assert_eq!(
            *zooms.borrow(),
            0,
            "the release of the Space that opened it"
        );
        text(app, " ");
        text(app, "z");
        assert_eq!(*zooms.borrow(), 2);
        text(app, "g");
        settle(app);
        assert_eq!(*zooms.borrow(), 2);
    }

    #[test]
    fn escape_unwinds_menus_views_and_page_history_one_level_at_a_time() {
        let fix = fixture("escape-back", Page::Library, "grid");
        let app = &fix.app;
        crate::set_page(app, &fix.state, Page::Settings);
        key(app, Key::Escape);
        assert_eq!(fix.state.borrow().page, Page::Library);
        crate::set_page(app, &fix.state, Page::Review);
        app.global::<crate::ReviewTopState>()
            .set_open_menu("view".into());
        crate::close_overlays(app, &fix.state);
        assert!(app
            .global::<crate::ReviewTopState>()
            .get_open_menu()
            .is_empty());
        assert_eq!(fix.state.borrow().page, Page::Review);
        crate::set_review_view(app, &fix.state, crate::hotkeys::View::Loupe);
        key(app, Key::Escape);
        assert_eq!(fix.state.borrow().view, "grid");
        assert_eq!(fix.state.borrow().page, Page::Review);
        key(app, Key::Escape);
        assert_eq!(fix.state.borrow().page, Page::Library);
        key(app, Key::Escape);
        assert_eq!(fix.state.borrow().page, Page::Library, "root stays at root");
    }

    /// A pane that slid out over a small window's page goes back first.
    #[test]
    fn escape_puts_a_slid_out_pane_back_before_it_leaves_the_page() {
        let fix = fixture("escape-pane", Page::Review, "grid");
        let app = &fix.app;
        let shell = app.global::<Shell>();
        app.window().set_size(slint::LogicalSize::new(900.0, 700.0));
        shell.set_window_width(900.0);
        settle(app);
        for pane in ["side", "insp"] {
            shell.invoke_toggle_panel(pane.into());
            assert!(shell.get_side_out() || shell.get_insp_out());
            key(app, Key::Escape);
            assert!(
                !shell.get_side_out() && !shell.get_insp_out(),
                "{pane} is back"
            );
            assert_eq!(fix.state.borrow().page, Page::Review);
        }
        key(app, Key::Escape);
        assert_eq!(fix.state.borrow().page, Page::Library);
    }

    #[test]
    fn f7_hides_and_shows_the_sidebar_and_stores_the_choice() {
        let fix = fixture("f7", Page::Review, "grid");
        let app = &fix.app;
        assert!(!app.global::<Shell>().get_side_hidden());
        key(app, Key::F7);
        assert!(app.global::<Shell>().get_side_hidden());
        assert_eq!(
            fix.state
                .borrow()
                .prefs
                .layout(LayoutMode::Grid)
                .side_hidden,
            Some(true)
        );
        key(app, Key::F7);
        assert!(!app.global::<Shell>().get_side_hidden());
        assert_eq!(
            fix.state
                .borrow()
                .prefs
                .layout(LayoutMode::Grid)
                .side_hidden,
            Some(false)
        );
    }

    #[test]
    fn f8_opens_and_closes_the_inspector() {
        let fix = fixture("f8", Page::Review, "grid");
        let app = &fix.app;
        // A compact window's grid starts with the inspector away.
        assert!(app.global::<Shell>().get_insp_hidden());
        key(app, Key::F8);
        assert!(!app.global::<Shell>().get_insp_hidden());
        assert_eq!(
            fix.state
                .borrow()
                .prefs
                .layout(LayoutMode::Grid)
                .insp_hidden,
            Some(false)
        );
        key(app, Key::F8);
        assert!(app.global::<Shell>().get_insp_hidden());
    }

    #[test]
    fn f6_hides_and_shows_the_filmstrip_in_the_loupe() {
        let fix = fixture("f6", Page::Review, "loupe");
        let app = &fix.app;
        assert!(!app.global::<Shell>().get_strip_hidden());
        key(app, Key::F6);
        assert!(app.global::<Shell>().get_strip_hidden());
        assert_eq!(
            fix.state
                .borrow()
                .prefs
                .layout(LayoutMode::Loupe)
                .strip_hidden,
            Some(true)
        );
        key(app, Key::F6);
        assert!(!app.global::<Shell>().get_strip_hidden());
    }

    #[test]
    fn backslash_hides_every_panel_and_brings_back_the_same_set() {
        let fix = fixture("backslash", Page::Review, "loupe");
        let app = &fix.app;
        // The loupe starts with its sidebar away and the other two showing.
        assert!(app.global::<Shell>().get_side_hidden());
        assert!(!app.global::<Shell>().get_insp_hidden());
        assert!(!app.global::<Shell>().get_strip_hidden());
        text(app, "\\");
        assert!(app.global::<Shell>().get_side_hidden());
        assert!(app.global::<Shell>().get_insp_hidden());
        assert!(app.global::<Shell>().get_strip_hidden());
        text(app, "\\");
        assert!(
            app.global::<Shell>().get_side_hidden(),
            "the sidebar stays away: it was away when the panels went"
        );
        assert!(!app.global::<Shell>().get_insp_hidden());
        assert!(!app.global::<Shell>().get_strip_hidden());
    }

    #[test]
    fn question_opens_the_shortcuts_sheet_and_escape_closes_it() {
        let fix = fixture("shortcuts", Page::Review, "grid");
        let app = &fix.app;
        text(app, "?");
        assert_eq!(app.global::<Shell>().get_sheet(), "shortcuts");
        assert!(app.global::<Shell>().get_sheet_shortcuts());
        key(app, Key::Escape);
        assert_eq!(app.global::<Shell>().get_sheet(), "");
        assert!(!app.global::<Shell>().get_sheet_shortcuts());
    }

    #[test]
    fn question_closes_the_shortcuts_sheet_it_opened() {
        let fix = fixture("shortcuts-toggle", Page::Review, "grid");
        let app = &fix.app;
        text(app, "?");
        assert_eq!(app.global::<Shell>().get_sheet(), "shortcuts");
        assert!(app.global::<Shell>().get_sheet_shortcuts());
        // The sheet holds the keyboard while it is up; `?` must reach the
        // window's toggle from inside it, not be swallowed by its scope.
        text(app, "?");
        assert_eq!(app.global::<Shell>().get_sheet(), "");
        assert!(!app.global::<Shell>().get_sheet_shortcuts());
    }

    #[test]
    fn closing_a_sheet_gives_the_page_its_hotkeys_back() {
        let fix = fixture("sheet-focus", Page::Review, "grid");
        let app = &fix.app;
        open_sheet(app, "import");
        assert_eq!(app.global::<Shell>().get_sheet(), "import");
        key(app, Key::Escape);
        assert_eq!(app.global::<Shell>().get_sheet(), "");
        // The sheet's scope went down with it: F7 reaching the sidebar
        // proves the root scope has the keyboard again.
        key(app, Key::F7);
        assert!(app.global::<Shell>().get_side_hidden());
        key(app, Key::F7);
        assert!(!app.global::<Shell>().get_side_hidden());
        // A backdrop press closes the same way, and the keys come back too.
        open_sheet(app, "shortcuts");
        assert_eq!(app.global::<Shell>().get_sheet(), "shortcuts");
        click(app, 10.0, 60.0);
        assert_eq!(app.global::<Shell>().get_sheet(), "");
        key(app, Key::F7);
        assert!(app.global::<Shell>().get_side_hidden());
    }

    #[test]
    fn tab_past_the_shortcuts_sheets_only_control_wraps_back_to_it() {
        let fix = fixture("sheet-tab-trap", Page::Review, "grid");
        let app = &fix.app;
        open_sheet(app, "shortcuts");
        assert_eq!(app.global::<Shell>().get_sheet(), "shortcuts");
        // The sheet's only stop is its close cross. Tab well past the end:
        // without the ring's wrap the focus parks on the invisible tail
        // scope and the cross can never be reached again.
        for _ in 0..8 {
            key(app, Key::Tab);
        }
        key(app, Key::Return);
        assert_eq!(
            app.global::<Shell>().get_sheet(),
            "",
            "Return on the wrapped-to close cross closes the sheet"
        );
        assert!(!app.global::<Shell>().get_sheet_shortcuts());
    }

    #[test]
    fn closing_whats_new_clears_the_shells_sheet_on_every_path() {
        let fix = fixture("whats-new-close", Page::Review, "grid");
        let app = &fix.app;
        crate::install_whats_new(app, &fix.state, false);
        assert_eq!(app.global::<Shell>().get_sheet(), "whats-new");
        assert!(app.global::<crate::WhatsNewState>().get_open());
        // Escape: the sheet closes itself, and the shell stops claiming it.
        key(app, Key::Escape);
        assert!(!app.global::<crate::WhatsNewState>().get_open());
        assert_eq!(app.global::<Shell>().get_sheet(), "");
        // The keys are the page's again afterwards.
        key(app, Key::F7);
        assert!(app.global::<Shell>().get_side_hidden());
        // "Got it" (the confirm) clears it too, not only the close cross.
        crate::open_sheet(app, "whats-new");
        assert_eq!(app.global::<Shell>().get_sheet(), "whats-new");
        let got = i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, "Got it")
            .next()
            .expect("the Got it button");
        let at = got.absolute_position();
        let size = got.size();
        click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        assert!(!app.global::<crate::WhatsNewState>().get_open());
        assert_eq!(app.global::<Shell>().get_sheet(), "");
    }

    #[test]
    fn whats_new_is_marked_seen_when_the_sheets_close_under_it() {
        let fix = fixture("whats-new-close-sheets", Page::Review, "grid");
        let app = &fix.app;
        crate::install_whats_new(app, &fix.state, false);
        assert_eq!(app.global::<Shell>().get_sheet(), "whats-new");
        assert!(app.global::<crate::WhatsNewState>().get_open());
        // The root path: `close_sheets` (a root Escape, or another sheet
        // raised over it) puts the sheet down through its own close, which
        // is what marks this build's notes as seen.
        crate::close_sheets(app);
        assert!(!app.global::<crate::WhatsNewState>().get_open());
        assert_eq!(app.global::<Shell>().get_sheet(), "");
        assert_eq!(
            app.global::<crate::WhatsNewState>().get_seen(),
            env!("CARGO_PKG_VERSION")
        );
        assert_eq!(
            fix.state.borrow().prefs.get(crate::WHATS_NEW_SEEN),
            Some(env!("CARGO_PKG_VERSION"))
        );
        // Raising another sheet over a reopened What's new marks it too
        // (it was already marked; the point is the close still runs).
        crate::open_sheet(app, "whats-new");
        assert!(app.global::<crate::WhatsNewState>().get_open());
        crate::open_sheet(app, "import");
        assert_eq!(app.global::<Shell>().get_sheet(), "import");
        assert!(!app.global::<crate::WhatsNewState>().get_open());
    }

    #[test]
    fn closing_the_sheets_does_not_mark_a_whats_new_that_never_opened() {
        let fix = fixture("whats-new-never-opened", Page::Review, "grid");
        let app = &fix.app;
        crate::close_sheets(app);
        assert_eq!(app.global::<crate::WhatsNewState>().get_seen(), "");
        assert!(
            fix.state
                .borrow()
                .prefs
                .get(crate::WHATS_NEW_SEEN)
                .is_none(),
            "a quiet run (a snapshot) does not spend the seen mark"
        );
    }

    #[test]
    fn closing_the_sheets_puts_a_prompt_down_as_a_no() {
        let fix = fixture("prompt-close-sheets", Page::Review, "grid");
        let app = &fix.app;
        crate::dialogs::install(app);
        let answers = Rc::new(RefCell::new(Vec::new()));
        let got = answers.clone();
        crate::dialogs::prompt(
            app,
            "Rename album",
            "Album name",
            "old",
            "Rename",
            move |accepted, text| got.borrow_mut().push((accepted, text)),
        );
        assert!(app.get_prompt_open());
        assert!(app.global::<Keys>().get_typing());
        crate::close_sheets(app);
        assert!(
            !app.get_prompt_open(),
            "no modal stands over the next sheet"
        );
        assert!(
            !app.global::<Keys>().get_typing(),
            "the prompt's field no longer owns the keyboard"
        );
        assert_eq!(*answers.borrow(), vec![(false, String::new())]);
    }

    #[test]
    fn escape_at_the_root_dismisses_a_confirm_before_any_sheet() {
        let fix = fixture("confirm-root-escape", Page::Review, "grid");
        let app = &fix.app;
        crate::dialogs::install(app);
        let answers = Rc::new(RefCell::new(Vec::new()));
        let got = answers.clone();
        crate::dialogs::confirm(
            app,
            "Forget this album?",
            "This cannot be undone.",
            "Forget album",
            true,
            move |go| got.borrow_mut().push(go),
        );
        assert!(app.get_confirm_open());
        // The focus back at the root scope, as if it had leaked there: the
        // confirm is the top layer, so Escape answers it and nothing else.
        app.invoke_take_hotkeys();
        key(app, Key::Escape);
        assert!(!app.get_confirm_open());
        assert_eq!(*answers.borrow(), vec![false]);
    }

    #[test]
    fn going_from_one_field_to_the_next_leaves_the_keyboard_with_the_fields() {
        let fix = fixture("field-to-field", Page::Kit, "");
        let app = &fix.app;
        for label in [
            "Name, keyword, or camera:R6",
            "Camera",
            "Sequence",
            "Name, keyword, or camera:R6",
        ] {
            let field =
                i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label)
                    .next()
                    .unwrap_or_else(|| panic!("the {label} field"));
            let at = field.absolute_position();
            let size = field.size();
            click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
            assert!(
                app.global::<Keys>().get_typing(),
                "{label} has the keyboard"
            );
        }
        key(app, Key::F7);
        assert!(
            !app.global::<Shell>().get_side_hidden(),
            "the field keeps the window's keys out"
        );
    }

    #[test]
    fn ending_a_value_or_number_edit_hands_the_keyboard_back() {
        let fix = fixture("field-destroy-typing", Page::Kit, "");
        let app = &fix.app;
        let click_label = |label: &str| {
            let field =
                i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label)
                    .next()
                    .unwrap_or_else(|| panic!("the {label} field"));
            let at = field.absolute_position();
            let size = field.size();
            click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        };
        for label in ["Camera", "Sequence"] {
            click_label(label);
            assert!(
                app.global::<Keys>().get_typing(),
                "{} editing owns the keyboard",
                label
            );
            key(app, Key::Escape);
            assert!(
                !app.global::<Keys>().get_typing(),
                "{} Escape ends the edit (its field is destroyed) and hands the keyboard back",
                label
            );
            click_label(label);
            assert!(app.global::<Keys>().get_typing(), "{} editing again", label);
            key(app, Key::Return);
            assert!(
                !app.global::<Keys>().get_typing(),
                "{} Enter ends the edit and hands the keyboard back",
                label
            );
        }
    }

    #[test]
    fn escape_closes_the_top_sheet_before_anything_else() {
        let fix = fixture("escape-sheet", Page::Review, "grid");
        let app = &fix.app;
        open_sheet(app, "import");
        app.global::<Shell>().set_review_view("loupe".into());
        assert!(app.global::<Shell>().get_sheet_import());
        key(app, Key::Escape);
        assert_eq!(app.global::<Shell>().get_sheet(), "");
        assert!(!app.global::<Shell>().get_sheet_import());
    }

    #[test]
    fn escape_leaves_the_loupe_for_the_grid_when_no_sheet_is_up() {
        let fix = fixture("escape-loupe", Page::Review, "loupe");
        let app = &fix.app;
        key(app, Key::Escape);
        assert_eq!(app.global::<Shell>().get_review_view(), "grid");
        assert_eq!(app.global::<Shell>().get_sheet(), "");
    }

    #[test]
    fn ctrl_i_opens_the_import_sheet_from_any_page() {
        let fix = fixture("ctrl-i", Page::Library, "");
        let app = &fix.app;
        with_modifier(app, Key::Control, "i");
        assert_eq!(app.global::<Shell>().get_sheet(), "import");
        assert!(app.global::<Shell>().get_sheet_import());
    }

    #[test]
    fn a_text_field_keeps_p_and_x_and_f7_out_of_the_window() {
        let fix = fixture("typing", Page::Kit, "");
        let app = &fix.app;
        let field = i_slint_backend_testing::ElementHandle::find_by_accessible_label(
            app,
            "Name, keyword, or camera:R6",
        )
        .next()
        .expect("the kit's search field");
        let at = field.absolute_position();
        let size = field.size();
        click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        assert!(
            app.global::<Keys>().get_typing(),
            "the focused text field owns the keyboard"
        );
        text(app, "p");
        text(app, "x");
        let field = i_slint_backend_testing::ElementHandle::find_by_accessible_label(
            app,
            "Name, keyword, or camera:R6",
        )
        .next()
        .expect("the field again");
        assert_eq!(field.accessible_value().as_deref(), Some("px"));
        // A global key the window would otherwise answer stays with the field.
        key(app, Key::F7);
        assert!(
            !app.global::<Shell>().get_side_hidden(),
            "F7 is ignored while a text field has focus"
        );
        assert!(app.global::<Keys>().get_typing());
    }
}
