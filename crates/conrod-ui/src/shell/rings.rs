// SPDX-License-Identifier: AGPL-3.0-or-later

//! A focus ring says which control the keys go to. It is drawn while the keys
//! drive the window and goes with the first press of the mouse, so a button
//! that was only clicked keeps no ring.

use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::winit::keyboard::{Key, NamedKey};
use slint::ComponentHandle;

use crate::{App, Keys};

/// Watch the window's keys and presses. Call once, before the event loop runs.
pub fn install(app: &App) {
    let weak = app.as_weak();
    crate::window_events::on_window_event(app, move |_, event| {
        let Some(app) = weak.upgrade() else {
            return;
        };
        match event {
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && !held_with_others(&event.logical_key) =>
            {
                app.global::<Keys>().set_rings(true);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            } => {
                app.global::<Keys>().set_rings(false);
            }
            _ => {}
        }
    });
}

/// A key that does nothing by itself: Ctrl held down for a click is no sign of
/// the keyboard being in use.
fn held_with_others(key: &Key) -> bool {
    matches!(
        key,
        Key::Named(
            NamedKey::Alt
                | NamedKey::AltGraph
                | NamedKey::CapsLock
                | NamedKey::Control
                | NamedKey::Fn
                | NamedKey::Meta
                | NamedKey::NumLock
                | NamedKey::Shift
                | NamedKey::Super
        )
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_held_for_a_click_brings_no_ring() {
        assert!(held_with_others(&Key::Named(NamedKey::Control)));
        assert!(held_with_others(&Key::Named(NamedKey::Shift)));
        assert!(!held_with_others(&Key::Named(NamedKey::Tab)));
        assert!(!held_with_others(&Key::Character("g".into())));
    }
}
