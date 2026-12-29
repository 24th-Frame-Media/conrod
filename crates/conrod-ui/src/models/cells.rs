// SPDX-License-Identifier: AGPL-3.0-or-later
// Adapted from greycard crates/greycard-ui/src/cells.rs @0f3e037

//! The browser's rows, and the cells the grid draws of them.
//!
//! The rows hold every frame of the browser's list, a folder of twenty
//! thousand included: the header reads the current frame's name there, and
//! Rust sets a row's picture and marks in the selection there. The grid does
//! not repeat over it. It repeats over a [`Cells`], a window of the rows on
//! screen and a margin round them, which is all Slint instantiates: a cell is
//! an item tree of a dozen elements, and a frame over one for every row cost
//! 45 to 400 ms on a folder that size.
//!
//! A window's cells are slots, and a row always takes the slot its number
//! falls on modulo the slots. A scroll of one row makes cells afresh in the
//! slots of the rows that left, for the rows that came in, and every other
//! cell keeps its row, its bindings and the texture the renderer made of its
//! picture. The window's slots change only when the view wants more of them,
//! or fewer than half: a range whose length wobbles by a row as it scrolls
//! keeps its cells.
//!
//! A change to a row reaches the view that has a cell for it as a change to
//! that one cell: [`RowStore::set_row`] moves the slot's data and notifies
//! that slot alone.

use std::cell::Cell;
use std::rc::Rc;

use slint::{Model, ModelNotify, ModelTracker};

use crate::{CellRow, Thumb};

/// A view's window over the rows: the first row it has a cell for, and how
/// many cells it has.
struct Window {
    first: Cell<usize>,
    slots: Cell<usize>,
    notify: ModelNotify,
}

impl Window {
    fn new() -> Window {
        Window {
            first: Cell::new(0),
            slots: Cell::new(0),
            notify: ModelNotify::default(),
        }
    }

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

    /// Held to a list of `count` rows: no more slots than rows, and none
    /// past the last.
    fn fit(&self, count: usize) {
        let slots = self.slots.get().min(count);
        self.slots.set(slots);
        self.first.set(self.first.get().min(count - slots));
    }
}

/// The rows and the grid's window over them.
pub struct RowStore {
    rows: std::cell::RefCell<Vec<Thumb>>,
    window: Window,
}

impl RowStore {
    pub fn new() -> Rc<RowStore> {
        Rc::new(RowStore {
            rows: std::cell::RefCell::new(Vec::new()),
            window: Window::new(),
        })
    }

    /// Put `thumbs` in as the rows, in place of what the store had. The same
    /// frames with other marks change the cells whose marks they are; another
    /// list holds the window to its length and makes every cell again, and the
    /// grid says what it shows next as it lays the list out.
    pub fn set_rows(&self, thumbs: Vec<Thumb>) {
        let count = thumbs.len();
        let old = self.rows.replace(thumbs);
        let (first, slots) = self.window();
        let shown = first..first + slots;
        let same = old.len() == count && {
            let rows = self.rows.borrow();
            shown.clone().all(|row| old[row].name == rows[row].name)
        };
        if !same {
            self.window.fit(count);
            self.window.notify.reset();
            return;
        }
        let changed: Vec<usize> = {
            let rows = self.rows.borrow();
            shown.filter(|row| old[*row] != rows[*row]).collect()
        };
        for row in changed {
            self.window.notify.row_changed(row % slots);
        }
    }

    /// Give the grid cells for `wanted` rows from `first`, held to the
    /// list. Says whether any cell changed rows.
    pub fn show(&self, first: usize, wanted: usize) -> bool {
        let count = self.rows.borrow().len();
        let window = &self.window;
        let had = window.slots.get();
        let slots = if wanted > had || wanted * 2 < had {
            wanted
        } else {
            had
        }
        .min(count);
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
        // The rows that come into the window take the slots of those gone,
        // each as a cell made afresh: a cell kept and handed another row
        // would carry over what the old row left in it, its background
        // fading from the old row's, the pointer's hover, a press waiting
        // for its release. A slot removed and added again is a new instance
        // in its place; the others are handed their own data again, which
        // changes nothing. A move past the whole window makes every cell
        // afresh.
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

    /// The rows the grid has cells for, first and how many.
    pub fn window(&self) -> (usize, usize) {
        (self.window.first.get(), self.window.slots.get())
    }

    /// Row `row` now holds `thumb`: its cell is the changed one.
    pub fn set_row(&self, row: usize, thumb: Thumb) {
        match self.rows.borrow_mut().get_mut(row) {
            Some(r) => *r = thumb,
            None => return,
        }
        if let Some(slot) = self.window.slot_of(row) {
            self.window.notify.row_changed(slot);
        }
    }

    /// Whether the grid has a cell for `row`.
    #[cfg_attr(not(test), allow(dead_code))] // the strip lane asks it next
    pub fn has_cell(&self, row: usize) -> bool {
        self.window.slot_of(row).is_some()
    }

    /// Row `row` as it is now.
    #[cfg_attr(not(test), allow(dead_code))] // the strip lane asks it next
    pub fn row(&self, row: usize) -> Option<Thumb> {
        self.rows.borrow().get(row).cloned()
    }
}

/// The grid's cells: the window's slots, as Slint instantiates them.
pub struct Cells {
    store: Rc<RowStore>,
}

impl Cells {
    pub fn new(store: Rc<RowStore>) -> Cells {
        Cells { store }
    }
}

impl Model for Cells {
    type Data = CellRow;

    fn row_count(&self) -> usize {
        self.store.window.slots.get()
    }

    fn row_data(&self, slot: usize) -> Option<CellRow> {
        let window = &self.store.window;
        if slot >= window.slots.get() {
            return None;
        }
        let row = window.row_at(slot);
        let thumb = self.store.rows.borrow().get(row)?.clone();
        Some(CellRow {
            row: row as i32,
            thumb,
        })
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.store.window.notify
    }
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

    fn store(count: usize) -> Rc<RowStore> {
        let store = RowStore::new();
        store.set_rows(rows(count));
        store
    }

    /// The rows each slot holds, in slot order.
    fn slots(store: &Rc<RowStore>) -> Vec<i32> {
        let cells = Cells::new(store.clone());
        cells.iter().map(|c| c.row).collect()
    }

    #[test]
    fn a_row_takes_the_slot_its_number_falls_on() {
        let store = store(100);
        assert!(store.show(10, 8));
        assert_eq!(slots(&store), vec![16, 17, 10, 11, 12, 13, 14, 15]);
        // One row on: 18 and 19 take the slots 10 and 11 had, and the rest
        // keep theirs.
        assert!(store.show(12, 8));
        assert_eq!(slots(&store), vec![16, 17, 18, 19, 12, 13, 14, 15]);
        assert!(!store.show(12, 8), "the same window again");
        // Near the end the window is held to the list.
        store.show(97, 8);
        assert_eq!(store.window(), (92, 8));
    }

    #[test]
    fn a_window_keeps_its_slots_through_a_wobble_and_follows_a_real_change() {
        let store = store(100);
        store.show(0, 12);
        store.show(1, 11);
        assert_eq!(store.window(), (1, 12));
        store.show(1, 13);
        assert_eq!(store.window(), (1, 13));
        store.show(1, 7);
        assert_eq!(store.window(), (1, 13), "half is kept");
        store.show(1, 6);
        assert_eq!(store.window(), (1, 6));
        // No more slots than rows.
        store.show(0, 500);
        assert_eq!(store.window(), (0, 100));
    }

    #[test]
    fn a_labeled_rows_colour_and_chosen_flag_reach_its_cell_after_a_repoint() {
        let store = store(100);
        store.show(10, 8);
        let mut labeled = store.row(19).unwrap();
        labeled.stars = 3;
        labeled.chosen = true;
        store.set_row(19, labeled);
        // The window has no cell for row 19 yet.
        assert!(!store.has_cell(19));
        // A scroll of two rows re-points the slots that held 10 and 11,
        // bringing 18 and 19 in.
        assert!(store.show(12, 8));
        let cells = Cells::new(store.clone());
        let cell = cells.row_data(19 % 8).unwrap();
        assert_eq!(
            (cell.row, cell.thumb.stars, cell.thumb.chosen),
            (19, 3, true)
        );
        // A row that carries no label reaches its cell with none.
        let plain = cells.row_data(12 % 8).unwrap();
        assert_eq!((plain.thumb.stars, plain.thumb.chosen), (0, false));
    }

    #[test]
    fn a_change_to_a_row_reaches_its_cell_and_a_new_list_is_held_to() {
        let store = store(100);
        store.show(40, 10);
        let mut thumb = store.row(45).unwrap();
        thumb.stars = 3;
        store.set_row(45, thumb);
        let cells = Cells::new(store.clone());
        let cell = cells.row_data(45 % 10).unwrap();
        assert_eq!((cell.row, cell.thumb.stars), (45, 3));
        assert!(store.has_cell(45));
        assert!(!store.has_cell(50));
        // A shorter list: the window is held to it.
        store.set_rows(rows(6));
        assert_eq!(store.window(), (0, 6));
        let mut seen = slots(&store);
        seen.sort();
        assert_eq!(seen, vec![0, 1, 2, 3, 4, 5]);
        store.set_rows(Vec::new());
        assert_eq!(store.window(), (0, 0));
        assert!(!store.show(3, 10));
    }
}
