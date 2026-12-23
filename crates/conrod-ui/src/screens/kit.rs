//! The control kit's gallery page (`--page kit`).
//!
//! `ui/panel/kit.slint` draws every shared control over sample data and has
//! sensible defaults, so the page is whole even before this runs. This module
//! fills the richer sample models the screens would use, answers the page's
//! actions (so a button or a chip visibly does something), and opens an
//! overlay when `--state sheet` or `--state confirm` asks for one.

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::{App, ChipData, KitState, RangeFacet, ToastNote};

/// Fill the gallery's models and wire its actions.
pub fn install(app: &App, state: Option<&str>) {
    let kit = app.global::<KitState>();
    kit.set_chips(model(chips()));
    kit.set_ranges(model(ranges()));
    kit.set_apertures(model(strings(&[
        "f/1.4", "f/2", "f/2.8", "f/4", "f/5.6", "f/8", "f/11", "f/16",
    ])));
    kit.set_toasts(model(Vec::new()));

    let weak = app.as_weak();
    {
        let weak = app.as_weak();
        kit.on_stepped(move |dir| {
            let Some(app) = weak.upgrade() else { return };
            let text: SharedString = if dir < 0 {
                slint::platform::Key::Backtab.into()
            } else {
                slint::platform::Key::Tab.into()
            };
            app.window()
                .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.clone() });
            app.window()
                .dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
        });
    }
    kit.on_act(move |what| {
        let Some(app) = weak.upgrade() else { return };
        let kit = app.global::<KitState>();
        kit.set_last_action(what.clone());
        match what.as_str() {
            "open sheet" => kit.set_sheet_open(true),
            "open confirm" => kit.set_confirm_open(true),
            "toast" => kit.set_toasts(model(vec![
                ToastNote {
                    id: 1,
                    text: "Culling saved · 128 frames".into(),
                    bad: false,
                    action: Default::default(),
                },
                ToastNote {
                    id: 2,
                    text: "One frame could not be read".into(),
                    bad: true,
                    action: Default::default(),
                },
            ])),
            _ => {}
        }
    });

    match state {
        Some("sheet") => app.global::<KitState>().set_sheet_open(true),
        Some("confirm") => app.global::<KitState>().set_confirm_open(true),
        Some("toast") => app.global::<KitState>().set_toasts(model(vec![
            ToastNote {
                id: 1,
                text: "Culling saved · 128 frames".into(),
                bad: false,
                action: Default::default(),
            },
            ToastNote {
                id: 2,
                text: "One frame could not be read".into(),
                bad: true,
                action: Default::default(),
            },
        ])),
        _ => {}
    }
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn strings(items: &[&str]) -> Vec<SharedString> {
    items.iter().map(|item| SharedString::from(*item)).collect()
}

/// The filter bar's chips: the facade Review's header shows, counts and all.
fn chips() -> Vec<ChipData> {
    let counts = [
        ("Any", 6912, true),
        ("1+", 6912, false),
        ("2+", 5612, false),
        ("3+", 3320, false),
        ("4+", 1204, false),
        ("5", 218, false),
        ("Keep", 2104, false),
        ("Cull", 803, false),
        ("Undecided", 4005, false),
        ("Suggested", 412, false),
        ("No keeper", 0, false),
        ("Pan", 57, false),
        ("Soft", 231, false),
        ("AF miss", 66, false),
        ("Car", 1892, false),
        ("Make Canon", 4310, false),
        ("Lens 24-70", 3890, false),
        ("Plate", 902, false),
        ("Pick", 38, false),
        ("Reject", 25, false),
        ("Colour Red", 640, false),
        ("Team A", 1204, false),
        ("Keywords", 88, false),
        ("Day 12 Dec", 412, false),
        ("Style", 76, false),
    ];
    counts
        .iter()
        .map(|(text, count, on)| ChipData {
            text: SharedString::from(*text),
            count: *count,
            on: *on,
            out: false,
        })
        .collect()
}

/// ISO and the focal length over the sample album's values.
fn ranges() -> Vec<RangeFacet> {
    vec![
        RangeFacet {
            name: "ISO".into(),
            values: ModelRc::new(VecModel::from(strings(&[
                "100", "200", "400", "800", "1600", "3200", "6400", "12800",
            ]))),
            low: 0,
            high: 7,
        },
        RangeFacet {
            name: "Focal".into(),
            values: ModelRc::new(VecModel::from(strings(&[
                "16", "24", "35", "50", "85", "135", "200",
            ]))),
            low: 0,
            high: 6,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize};

    /// The gallery, shown, with the layout settled.
    fn gallery() -> App {
        let app = window();
        app.global::<crate::AppState>().set_page("kit".into());
        settle(&app);
        app
    }

    /// A pointer move over the corner, where nothing is: the move that makes
    /// the backend build a control a property has just brought in.
    fn settle(app: &App) {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
    }

    fn at(app: &App, label: &str) -> Option<(LogicalPosition, LogicalSize)> {
        settle(app);
        let found =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label).next()?;
        Some((found.absolute_position(), found.size()))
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

    fn press(app: &App, key: Key) {
        let text: SharedString = key.into();
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }

    /// Every control on the page that a hand or a key can work says what it
    /// is: a screen reader, and this harness, finds each by its label.
    #[test]
    fn the_gallery_names_every_control() {
        use i_slint_backend_testing::{AccessibleRole, ElementRoot};
        use std::ops::ControlFlow;

        let app = gallery();
        let interactive = [
            AccessibleRole::Button,
            AccessibleRole::Checkbox,
            AccessibleRole::Combobox,
            AccessibleRole::RadioButton,
            AccessibleRole::Slider,
            AccessibleRole::Spinbox,
            AccessibleRole::Switch,
            AccessibleRole::Tab,
            AccessibleRole::TextInput,
        ];
        let mut counted = 0;
        let mut unnamed = Vec::new();
        app.root_element().visit_descendants(|element| {
            let Some(role) = element.accessible_role() else {
                return ControlFlow::<()>::Continue(());
            };
            if !interactive.contains(&role) {
                return ControlFlow::Continue(());
            }
            counted += 1;
            let named = element
                .accessible_label()
                .is_some_and(|words| !words.trim().is_empty());
            if !named {
                unnamed.push(format!(
                    "{role:?} {:?} at {:.0},{:.0}",
                    element.id().unwrap_or_default(),
                    element.absolute_position().x,
                    element.absolute_position().y
                ));
            }
            ControlFlow::Continue(())
        });
        assert!(
            counted >= 60,
            "only {counted} interactive controls on the page"
        );
        assert!(unnamed.is_empty(), "controls with no name: {unnamed:#?}");

        // One of each family is built, not just named somewhere: the page
        // has to show the whole kit, not a subset of it.
        let families = [
            "Primary",
            "Settings",
            "Import",
            "Sort",
            "Frame name",
            "Sequence",
            "Camera",
            "Aperture",
            "Filters",
            "ISO",
            "Focal",
            "Strictness",
            "Any",
            "Import progress",
            "Culling breakdown",
            "1 star",
            "BUTTONS",
            "Panel tabs",
            "Sample album",
            "No album open",
            "Row 1",
            "Resize list",
            "Scroll",
            "Open sheet",
            "Save",
            "Close",
        ];
        let mut missing = Vec::new();
        for label in families {
            settle(&app);
            if i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, label).count()
                == 0
            {
                missing.push(label);
            }
        }
        assert!(missing.is_empty(), "controls not built: {missing:?}");

        // A toast is a note the host holds; the page shows it when one is up.
        app.global::<KitState>().set_toasts(model(vec![ToastNote {
            id: 1,
            text: "Culling saved · 128 frames".into(),
            bad: false,
            action: Default::default(),
        }]));
        settle(&app);
        assert!(
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(
                &app,
                "Culling saved · 128 frames"
            )
            .count()
                > 0,
            "a toast is named by its words"
        );
    }

    /// A press that begins on the backdrop closes the sheet; a press that
    /// began inside it and ended on the backdrop does not.
    #[test]
    fn the_sheet_closes_only_on_a_press_that_began_on_the_backdrop() {
        let app = gallery();
        let kit = app.global::<KitState>();

        kit.set_sheet_open(true);
        settle(&app);
        // Below the 40 px title strip, which takes its own presses.
        click(&app, 10.0, 60.0);
        assert!(
            !kit.get_sheet_open(),
            "a press on the backdrop closes the sheet"
        );

        kit.set_sheet_open(true);
        settle(&app);
        let size = app.window().size().to_logical(app.window().scale_factor());
        let (centre_x, centre_y) = (size.width / 2.0, size.height / 2.0);
        // The press lands on the sheet's plate; the release, dragged clear,
        // lands on the backdrop and must not close it.
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(centre_x, centre_y),
        });
        app.window().dispatch_event(WindowEvent::PointerPressed {
            position: LogicalPosition::new(centre_x, centre_y),
            button: PointerEventButton::Left,
        });
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(6.0, 60.0),
        });
        app.window().dispatch_event(WindowEvent::PointerReleased {
            position: LogicalPosition::new(6.0, 60.0),
            button: PointerEventButton::Left,
        });
        assert!(
            kit.get_sheet_open(),
            "a drag out of the sheet is not a press on the backdrop"
        );

        // Escape closes it, as a sheet's keys say.
        press(&app, Key::Escape);
        assert!(!kit.get_sheet_open(), "Escape closes the sheet");
    }

    /// The Select opens its list with a key and takes a row with the arrow
    /// keys and Return.
    #[test]
    fn the_select_moves_and_takes_by_keyboard() {
        let app = gallery();
        let kit = app.global::<KitState>();
        kit.set_aperture(3);

        let (at, size) = at(&app, "Aperture").expect("the aperture select");
        click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        // The menu is up: Down highlights a row, Return takes it.
        press(&app, Key::DownArrow);
        press(&app, Key::Return);
        settle(&app);
        assert_ne!(
            kit.get_aperture(),
            3,
            "a row taken by the keys is the new value"
        );
    }
}
