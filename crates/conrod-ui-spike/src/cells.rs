// SPDX-License-Identifier: AGPL-3.0-or-later
// Adapted from greycard crates/greycard-ui/src/cells.rs @0f3e037
//! The browser's rows, and the cells the grid draws of them.
//!
//! The window's `thumbs` holds every row of the list, a folder of
//! thousands included: Rust sets a row's picture and its name there. The
//! grid does not repeat over it. It repeats over a [`Cells`], a window
//! of the rows on screen and a margin round them, which is all Slint
//! instantiates: a cell is an item tree of a dozen elements, and a frame
//! over one for every row cost 45 to 400 ms on a folder that size.
//!
//! A window's cells are slots, and a row always takes the slot its
//! number falls on modulo the slots. A scroll of one row makes cells
//! afresh in the slots of the rows that left, for the rows that came in,
//! and every other cell keeps its row, its bindings and the texture the
//! renderer made of its picture. The window's slots change only when the
//! view wants more of them, or fewer than half.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use slint::{Model, ModelNotify, ModelRc, ModelTracker};

use crate::{Spike, Thumb, ThumbCell};

/// A view's window over the rows: the first row it has a cell for, and
/// how many cells it has.
#[derive(Default)]
struct Window {
    first: Cell<usize>,
    slots: Cell<usize>,
    notify: ModelNotify,
}

impl Window {
    /// The slot row `row` is in, when the window has one for it.
    fn slot_of(&self, row: usize) -> Option<usize> {
        let (first, slots) = (self.first.get(), self.slots.get());
        (slots > 0 && (first..first + slots).contains(&row)).then(|| row % slots)
    }

    /// The row in slot `slot`.
    fn row_at(&self, slot: usize) -> usize {
        let (first, slots) = (self.first.get(), self.slots.get());
        first + (slot + slots - first % slots) % slots
    }

    /// Held to a list of `count` rows: no more slots than rows, and
    /// none past the last.
    fn fit(&self, count: usize) {
        let slots = self.slots.get().min(count);
        self.slots.set(slots);
        self.first.set(self.first.get().min(count - slots));
    }
}

/// What the rows and the view share.
#[derive(Default)]
struct Between {
    rows: RefCell<Vec<Thumb>>,
    view: Window,
}

/// Every row of the list: the window's `thumbs`.
pub(crate) struct Rows {
    shared: Rc<Between>,
    notify: ModelNotify,
}

impl Model for Rows {
    type Data = Thumb;

    fn row_count(&self) -> usize {
        self.shared.rows.borrow().len()
    }

    fn row_data(&self, row: usize) -> Option<Thumb> {
        self.shared.rows.borrow().get(row).cloned()
    }

    fn set_row_data(&self, row: usize, data: Thumb) {
        match self.shared.rows.borrow_mut().get_mut(row) {
            Some(r) => *r = data,
            None => return,
        }
        self.notify.row_changed(row);
        if let Some(slot) = self.shared.view.slot_of(row) {
            self.shared.view.notify.row_changed(slot);
        }
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The grid's cells: the window's `cells`.
pub(crate) struct Cells {
    shared: Rc<Between>,
}

impl Model for Cells {
    type Data = ThumbCell;

    fn row_count(&self) -> usize {
        self.shared.view.slots.get()
    }

    fn row_data(&self, slot: usize) -> Option<ThumbCell> {
        let window = &self.shared.view;
        if slot >= window.slots.get() {
            return None;
        }
        let row = window.row_at(slot);
        let thumb = self.shared.rows.borrow().get(row)?.clone();
        Some(ThumbCell {
            row: row as i32,
            thumb,
        })
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.shared.view.notify
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The rows and the view on `app`, put there the first time they are
/// asked for.
fn shared(app: &Spike) -> Rc<Between> {
    if let Some(cells) = app.get_cells().as_any().downcast_ref::<Cells>() {
        return cells.shared.clone();
    }
    let shared = Rc::new(Between::default());
    app.set_cells(ModelRc::new(Cells {
        shared: shared.clone(),
    }));
    shared
}

/// Put `thumbs` on the window as the list's rows, in place of what it
/// had. The view keeps its window, held to the new list's length, and
/// has every cell made again.
pub(crate) fn set_rows(app: &Spike, thumbs: Vec<Thumb>) {
    let shared = shared(app);
    let count = thumbs.len();
    *shared.rows.borrow_mut() = thumbs;
    shared.view.fit(count);
    shared.view.notify.reset();
    // A model of its own each time: the window re-flows when `thumbs`
    // changes, not when the rows under it do.
    app.set_thumbs(ModelRc::new(Rows {
        shared,
        notify: ModelNotify::default(),
    }));
}

/// Give the view cells for `wanted` rows from `first`, held to the list.
/// Says whether any cell changed rows.
pub(crate) fn show(app: &Spike, first: usize, wanted: usize) -> bool {
    let shared = shared(app);
    let count = shared.rows.borrow().len();
    let window = &shared.view;
    let had = window.slots.get();
    let slots = if wanted > had || wanted * 2 < had {
        wanted
    } else {
        had
    }
    .min(count);
    if count == 0 {
        if had != 0 {
            window.first.set(0);
            window.slots.set(0);
            window.notify.reset();
            return true;
        }
        return false;
    }
    let first = first.min(count - slots);
    if slots != had {
        window.first.set(first);
        window.slots.set(slots);
        window.notify.reset();
        return true;
    }
    let was = window.first.get();
    if first == was {
        return false;
    }
    window.first.set(first);
    // The rows come into the window take the slots of those gone, each
    // as a cell made afresh: a cell kept and handed another row would
    // carry over what the old row left in it, its hover, a press waiting
    // for its release.
    if first.abs_diff(was) >= slots {
        window.notify.reset();
        return true;
    }
    for row in first..first + slots {
        if !(was..was + slots).contains(&row) {
            window.notify.row_removed(row % slots, 1);
            window.notify.row_added(row % slots, 1);
        }
    }
    true
}

/// The rows the view has cells for, first and how many.
pub(crate) fn window(app: &Spike) -> (usize, usize) {
    let view = &shared(app).view;
    (view.first.get(), view.slots.get())
}

/// Whether the view has a cell for `row`.
pub(crate) fn has_cell(app: &Spike, row: usize) -> bool {
    shared(app).view.slot_of(row).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(count: usize) -> Vec<Thumb> {
        (0..count)
            .map(|i| Thumb {
                name: format!("f{i}").into(),
                ..Default::default()
            })
            .collect()
    }

    fn app() -> Spike {
        thread_local! {
            static BACKEND: () = i_slint_backend_testing::init_no_event_loop();
        }
        BACKEND.with(|()| ());
        Spike::new().expect("the window builds")
    }

    /// The rows each slot holds, in slot order.
    fn slots(app: &Spike) -> Vec<i32> {
        app.get_cells().iter().map(|c| c.row).collect()
    }

    #[test]
    fn a_row_takes_the_slot_its_number_falls_on() {
        let app = app();
        set_rows(&app, rows(100));
        assert!(show(&app, 10, 8));
        assert_eq!(slots(&app), vec![16, 17, 10, 11, 12, 13, 14, 15]);
        // One row on: 18 and 19 take the slots 10 and 11 had, and the
        // rest keep theirs.
        assert!(show(&app, 12, 8));
        assert_eq!(slots(&app), vec![16, 17, 18, 19, 12, 13, 14, 15]);
        assert!(!show(&app, 12, 8), "the same window again");
        // Near the end the window is held to the list.
        show(&app, 97, 8);
        assert_eq!(window(&app), (92, 8));
    }

    #[test]
    fn a_window_keeps_its_slots_through_a_wobble_and_follows_a_real_change() {
        let app = app();
        set_rows(&app, rows(100));
        show(&app, 0, 12);
        show(&app, 1, 11);
        assert_eq!(window(&app), (1, 12), "a wobble keeps the slots");
        show(&app, 1, 13);
        assert_eq!(window(&app), (1, 13));
        show(&app, 1, 7);
        assert_eq!(window(&app), (1, 13), "half is kept");
        show(&app, 1, 6);
        assert_eq!(window(&app), (1, 6));
        show(&app, 0, 500);
        assert_eq!(window(&app), (0, 100));
    }

    #[test]
    fn a_change_to_a_row_reaches_its_cell_and_a_new_list_is_held_to() {
        let app = app();
        set_rows(&app, rows(100));
        show(&app, 40, 10);
        let model = app.get_thumbs();
        let mut t = model.row_data(45).unwrap();
        t.name = "changed".into();
        model.set_row_data(45, t);
        let cells = app.get_cells();
        let cell = cells.row_data(45 % 10).unwrap();
        assert_eq!((cell.row, cell.thumb.name.as_str()), (45, "changed"));
        assert!(has_cell(&app, 45));
        assert!(!has_cell(&app, 50));
        // A shorter list: the window is held to it.
        set_rows(&app, rows(6));
        assert_eq!(window(&app), (0, 6));
        assert_eq!(app.get_thumbs().row_count(), 6);
        let mut seen = slots(&app);
        seen.sort();
        assert_eq!(seen, vec![0, 1, 2, 3, 4, 5]);
        set_rows(&app, Vec::new());
        assert_eq!(window(&app), (0, 0));
        assert!(!show(&app, 3, 10));
    }
}
