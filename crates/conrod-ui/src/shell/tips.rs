// SPDX-License-Identifier: AGPL-3.0-or-later

//! The hover text goes when what it was about does.
//!
//! A `TipArea` takes its own tip down when the pointer leaves it. One that was
//! made again under the pointer (a wall redrawn), or that a key scrolled away,
//! never hears of the leaving, and its words stayed up over whatever came
//! next. So the window looks too: the tip knows the place it is about, and any
//! key, wheel or press ends it.

use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::ComponentHandle;

use crate::{App, Tips};

/// Watch the window's pointer and keys. Call once, before the event loop runs.
pub fn install(app: &App) {
    let weak = app.as_weak();
    crate::window_events::on_window_event(app, move |window, event| {
        let Some(app) = weak.upgrade() else {
            return;
        };
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let at = position.to_logical::<f32>(window.scale_factor() as f64);
                pointer_at(&app, at.x, at.y);
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                hide(&app);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::CursorLeft { .. }
            | WindowEvent::Focused(false) => hide(&app),
            _ => {}
        }
    });
}

/// The pointer is at (`x`, `y`): a tip about somewhere else goes.
fn pointer_at(app: &App, x: f32, y: f32) {
    let tips = app.global::<Tips>();
    let (left, top) = (tips.get_x(), tips.get_y());
    let inside = (left..=left + tips.get_width()).contains(&x)
        && (top..=top + tips.get_height()).contains(&y);
    if !inside {
        hide(app);
    }
}

fn hide(app: &App) {
    let tips = app.global::<Tips>();
    if !tips.get_text().is_empty() {
        tips.invoke_hide();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tip_goes_when_the_pointer_is_no_longer_over_what_it_is_about() {
        let app = crate::testing::window();
        let tips = app.global::<Tips>();
        tips.invoke_show("20261011_B1000_0047.CR3".into(), 100.0, 200.0, 150.0, 90.0);
        pointer_at(&app, 180.0, 240.0);
        assert_eq!(
            tips.get_text(),
            "20261011_B1000_0047.CR3",
            "still over the card"
        );
        pointer_at(&app, 40.0, 240.0);
        assert_eq!(
            tips.get_text(),
            "",
            "off the card, whether or not the card said so"
        );
    }

    #[test]
    fn a_tip_pressed_away_stays_away_until_the_pointer_comes_back() {
        use slint::platform::{PointerEventButton, WindowEvent};
        let app = crate::testing::window();
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 920.0));
        app.global::<crate::AppState>().set_page("settings".into());
        let tab = i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Culling")
            .next()
            .expect("a section of the settings");
        let (at, size) = (tab.absolute_position(), tab.size());
        let over = slint::LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
        let go = |position| {
            app.window()
                .dispatch_event(WindowEvent::PointerMoved { position })
        };
        let rest = || {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(900));
            app.global::<Tips>().get_text().to_string()
        };
        go(over);
        assert_eq!(rest(), "What counts as a keeper");
        for event in [
            WindowEvent::PointerPressed {
                position: over,
                button: PointerEventButton::Left,
            },
            WindowEvent::PointerReleased {
                position: over,
                button: PointerEventButton::Left,
            },
        ] {
            app.window().dispatch_event(event);
        }
        assert_eq!(rest(), "", "its page is up now: the tip would lie over it");
        go(slint::LogicalPosition::new(5.0, 5.0));
        rest();
        go(over);
        assert_eq!(rest(), "What counts as a keeper", "back for another look");
    }
}
