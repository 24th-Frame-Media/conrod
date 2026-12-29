// SPDX-License-Identifier: AGPL-3.0-or-later
// Adapted from greycard crates/greycard-ui/src/cells.rs @0f3e037
//
//! The cells the strip and the grid draw of the browser's rows: the
//! window the Slint views keep over the list.
//!
//! A window's cells are slots, and a row always takes the slot its
//! number falls on modulo the slots. A scroll of one row makes cells
//! afresh in the slots of the rows that left, for the rows that came
//! in, and every other cell keeps its row and its bindings. The window's
//! slots change only when the view wants more of them, or fewer than
//! half: a range whose length wobbles by a row as it scrolls keeps its
//! cells.
//!
//! Only the arithmetic lives here, as greycard's `cells.rs` is its
//! window's model glue: the Slint models (`Rows`, `Cells`) and the row
//! payloads (`Thumb`, `ThumbCell`) stay in the UI crate.

/// The views that draw the rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Strip = 0,
    Grid = 1,
}

/// What a move of a window did to the cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowChange {
    /// The same window: no cell changed row.
    Same,
    /// A move past part of the window: the rows that came in take the
    /// slots of those that left, and each is a cell made afresh.
    Moved,
    /// The window's size changed, or it moved past the whole of itself:
    /// every cell is made afresh.
    Reset,
}

/// A view's window over the rows: the first row it has a cell for, and
/// how many cells it has.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    first: usize,
    slots: usize,
}

impl Window {
    /// The first row the window has a cell for.
    pub fn first(&self) -> usize {
        self.first
    }

    /// How many cells the window has.
    pub fn slots(&self) -> usize {
        self.slots
    }

    /// The window as first and how many.
    pub fn range(&self) -> (usize, usize) {
        (self.first, self.slots)
    }

    /// The slot row `row` is in, when the window has one for it.
    pub fn slot_of(&self, row: usize) -> Option<usize> {
        (self.slots > 0 && (self.first..self.first + self.slots).contains(&row))
            .then(|| row % self.slots)
    }

    /// The row in slot `slot`.
    pub fn row_at(&self, slot: usize) -> usize {
        self.first + (slot + self.slots - self.first % self.slots) % self.slots
    }

    /// The rows each slot holds, in slot order.
    pub fn slot_rows(&self) -> Vec<usize> {
        (0..self.slots).map(|slot| self.row_at(slot)).collect()
    }

    /// Held to a list of `count` rows: no more slots than rows, and
    /// none past the last.
    pub fn fit(&mut self, count: usize) {
        self.slots = self.slots.min(count);
        self.first = self.first.min(count.saturating_sub(self.slots));
    }

    /// Give the window cells for `wanted` rows from `first`, held to a
    /// list of `count` rows.
    pub fn show(&mut self, first: usize, wanted: usize, count: usize) -> WindowChange {
        let had = self.slots;
        let slots = if wanted > had || wanted * 2 < had {
            wanted
        } else {
            had
        }
        .min(count);
        let first = first.min(count.saturating_sub(slots));
        if slots != had {
            self.first = first;
            self.slots = slots;
            return WindowChange::Reset;
        }
        let was = self.first;
        if first == was {
            return WindowChange::Same;
        }
        self.first = first;
        // The rows that come into the window take the slots of those
        // gone, each as a cell made afresh: a cell kept and handed
        // another row would carry over what the old row left in it, its
        // background fading from the old row's (the current frame's
        // ground on a row that is not it), the pointer's hover, a press
        // waiting for its release. A move past the whole window makes
        // every cell afresh.
        if first.abs_diff(was) >= slots {
            return WindowChange::Reset;
        }
        WindowChange::Moved
    }
}

/// The frames the strip has cells for past those it says it shows,
/// either side. Its window moves when the strip reports, which it does
/// after its move rather than with it, so the margin is what the frame
/// between is drawn from on a fast drag.
pub const STRIP_MARGIN: usize = 3;

/// The strip's window when it shows rows `first` to `last`: the first
/// row it has a cell for and how many.
pub fn strip_window(first: usize, last: usize) -> (usize, usize) {
    (
        first.saturating_sub(STRIP_MARGIN),
        last.saturating_sub(first) + 1 + 2 * STRIP_MARGIN,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window fitted to `count` rows, as a new list leaves it.
    fn window(count: usize) -> Window {
        let mut window = Window::default();
        window.fit(count);
        window
    }

    #[test]
    fn a_row_takes_the_slot_its_number_falls_on() {
        let mut grid = window(100);
        assert_eq!(grid.show(10, 8, 100), WindowChange::Reset);
        assert_eq!(grid.slot_rows(), vec![16, 17, 10, 11, 12, 13, 14, 15]);
        // One row on: 18 and 19 take the slots 10 and 11 had, and the
        // rest keep theirs.
        assert_eq!(grid.show(12, 8, 100), WindowChange::Moved);
        assert_eq!(grid.slot_rows(), vec![16, 17, 18, 19, 12, 13, 14, 15]);
        assert_eq!(
            grid.show(12, 8, 100),
            WindowChange::Same,
            "the same window again"
        );
        // Near the end the window is held to the list.
        grid.show(97, 8, 100);
        assert_eq!(grid.range(), (92, 8));
        // The strip's window is its own.
        let strip = window(100);
        assert_eq!(strip.range(), (0, 0));
    }

    #[test]
    fn a_window_keeps_its_slots_through_a_wobble_and_follows_a_real_change() {
        let mut strip = window(100);
        strip.show(0, 12, 100);
        strip.show(1, 11, 100);
        assert_eq!(strip.range(), (1, 12));
        strip.show(1, 13, 100);
        assert_eq!(strip.range(), (1, 13));
        strip.show(1, 7, 100);
        assert_eq!(strip.range(), (1, 13), "half is kept");
        strip.show(1, 6, 100);
        assert_eq!(strip.range(), (1, 6));
        // No more slots than rows.
        strip.show(0, 500, 100);
        assert_eq!(strip.range(), (0, 100));
    }

    #[test]
    fn a_slot_follows_its_row_after_a_repoint() {
        let mut grid = window(100);
        grid.show(10, 8, 100);
        // The window has no cell for row 19 yet.
        assert_eq!(grid.slot_of(19), None);
        // A scroll of two rows re-points the slots that held 10 and
        // 11, bringing 18 and 19 in.
        assert_eq!(grid.show(12, 8, 100), WindowChange::Moved);
        assert_eq!(grid.slot_of(19), Some(3));
        assert_eq!(grid.row_at(3), 19);
        // Every slot names a row in the window, and every row in the
        // window names a slot.
        for slot in 0..grid.slots() {
            assert_eq!(grid.slot_of(grid.row_at(slot)), Some(slot));
        }
        for row in grid.first()..grid.first() + grid.slots() {
            assert_eq!(grid.row_at(grid.slot_of(row).unwrap()), row);
        }
    }

    #[test]
    fn a_new_list_is_held_to() {
        let mut grid = window(100);
        grid.show(40, 10, 100);
        // A shorter list: the window is held to it.
        let mut short = window(6);
        short.fit(6);
        short.show(40, 10, 6);
        assert_eq!(short.range(), (0, 6));
        let mut seen = short.slot_rows();
        seen.sort_unstable();
        assert_eq!(seen, vec![0, 1, 2, 3, 4, 5]);
        // An empty list: no window at all.
        let mut empty = window(0);
        empty.fit(0);
        assert_eq!(empty.range(), (0, 0));
        assert_eq!(empty.show(3, 10, 0), WindowChange::Same);
        assert_eq!(empty.slot_of(0), None);
    }
}
