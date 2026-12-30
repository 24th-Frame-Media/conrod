// SPDX-License-Identifier: AGPL-3.0-or-later
// Adapted from greycard crates/greycard-ui/src/grid.rs @0f3e037
//! The grid view's arithmetic: how many cells fit across the window,
//! where an arrow leaves the selection, and which frames a scroll
//! offset leaves on screen.
//!
#![allow(dead_code)]
// the port keeps greycard's tested surface for the
// lanes that follow; the spike calls part of it.
//! This is the square-cell part of greycard's `grid.rs`: the spike's
//! cells are all the same size, so the variable-height `Layout`, the
//! folder tiles and the headings greycard carries are left out. Every
//! function here is pure and tested, as there.

/// The gap between cells, logical pixels.
pub const GAP: f32 = 4.0;
/// The padding round the whole grid, logical pixels.
pub const PAD: f32 = 12.0;
/// The room under a cell's picture for the file's name, logical pixels.
pub const LABEL: f32 = 22.0;
/// The cell sizes the zoom steps through, logical pixels.
pub const STEPS: [f32; 6] = [96.0, 128.0, 176.0, 256.0, 360.0, 512.0];
/// The cell the grid opens at when nothing is remembered.
pub const CELL: f32 = STEPS[2];

/// A row's pitch: its picture room, its name, and the gap below it.
pub fn row_pitch(room: f32) -> f32 {
    room + LABEL + GAP
}

/// How many cells fit across `width`; at least one, however narrow
/// the window or however large the cell.
pub fn columns(width: f32, cell: f32) -> i32 {
    let pitch = cell + GAP;
    if pitch <= 0.0 || !pitch.is_finite() {
        return 1;
    }
    // The gap is between cells, so the last one needs none: add one
    // back to the room before dividing.
    let room = width - 2.0 * PAD + GAP;
    if !room.is_finite() {
        return 1;
    }
    ((room / pitch).floor() as i32).max(1)
}

/// How many rows `count` frames take in `columns` columns.
pub fn rows(count: i32, columns: i32) -> i32 {
    if count <= 0 || columns <= 0 {
        return 0;
    }
    (count + columns - 1) / columns
}

/// The frame at a row and a column, clamped to the last frame: the
/// bottom row is usually short.
pub fn at(row: i32, col: i32, columns: i32, count: i32) -> i32 {
    if count <= 0 || columns <= 0 {
        return -1;
    }
    (row.max(0) * columns + col.clamp(0, columns - 1)).clamp(0, count - 1)
}

/// Where an arrow leaves the selection: `dx` along the folder, which
/// runs off the end of a row into the next, `dy` by whole rows with the
/// column kept. Both clamp at the folder's ends.
pub fn step(selected: i32, dx: i32, dy: i32, columns: i32, count: i32) -> i32 {
    if count <= 0 || columns <= 0 {
        return -1;
    }
    let from = selected.clamp(0, count - 1);
    if dy == 0 {
        return (from + dx).clamp(0, count - 1);
    }
    let row = from / columns + dy;
    at(
        row.clamp(0, rows(count, columns) - 1),
        from % columns,
        columns,
        count,
    )
}

/// Where Home (`end` false) or End leaves the selection.
pub fn end(end: bool, count: i32) -> i32 {
    match (count > 0, end) {
        (false, _) => -1,
        (true, false) => 0,
        (true, true) => count - 1,
    }
}

/// The empty half-width beside a full row, so the cells sit in the
/// middle of the window rather than against its left edge.
pub fn slack(width: f32, cell: f32, columns: i32) -> f32 {
    let row = 2.0 * PAD + columns.max(1) as f32 * (cell + GAP) - GAP;
    ((width - row) / 2.0).max(0.0)
}

/// The rows the grid has cells for past those on screen, above and
/// below: the window moves with the scroll in the same event, so one is
/// enough for the rows that come into view in a frame.
pub const MARGIN_ROWS: i32 = 1;

/// The cell size `by` steps up (positive) or down: each the next of
/// [`STEPS`] past the cell in that direction. Held at the ends.
pub fn zoom(cell: f32, by: i32) -> f32 {
    let mut cell = clamp_cell(cell);
    for _ in 0..by.unsigned_abs() {
        cell = if by > 0 {
            STEPS.iter().copied().find(|&s| s > cell)
        } else {
            STEPS.iter().rev().copied().find(|&s| s < cell)
        }
        .unwrap_or(cell);
    }
    cell
}

/// A cell size from the command line or the settings file, held to the
/// range the steps cover.
pub fn clamp_cell(cell: f32) -> f32 {
    if cell.is_finite() {
        cell.clamp(STEPS[0], STEPS[STEPS.len() - 1])
    } else {
        CELL
    }
}

/// Where a frame sits on the square grid: its column, its grid row, and
/// its row's top from the padding.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub col: i32,
    pub line: i32,
    pub y: f32,
}

/// The grid's rows laid out once: each row's first frame, its top and
/// its pitch. The tops are a prefix sum, so where a frame sits and which
/// rows a scroll shows are a lookup and a binary search, not a walk over
/// the folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    columns: i32,
    count: i32,
    /// Each row's first frame.
    starts: Vec<i32>,
    /// Each row's top, from the padding.
    tops: Vec<f32>,
    /// The rows' whole height, the last row's gap in.
    body: f32,
    /// The row pitch.
    pitch: f32,
}

impl Layout {
    /// `count` frames in `columns` columns of `cell`, every frame a
    /// square.
    pub fn square(cell: f32, columns: i32, count: i32) -> Self {
        let mut out = Self {
            columns: columns.max(1),
            count: 0,
            starts: Vec::new(),
            tops: Vec::new(),
            body: 0.0,
            pitch: 0.0,
        };
        if count <= 0 || columns <= 0 || !cell.is_finite() || cell <= 0.0 {
            return out;
        }
        out.count = count;
        out.pitch = row_pitch(cell);
        let lines = (count / columns + 1) as usize;
        out.starts.reserve(lines);
        out.tops.reserve(lines);
        for row in 0..rows(count, columns) {
            out.starts.push(row * columns);
            out.tops.push(row as f32 * out.pitch);
        }
        out.body = rows(count, columns) as f32 * out.pitch;
        out
    }

    /// How many rows.
    pub fn lines(&self) -> usize {
        self.starts.len()
    }

    /// The row frame `i` is on, held to the list.
    fn line_of(&self, i: i32) -> usize {
        self.starts.partition_point(|&s| s <= i).saturating_sub(1)
    }

    /// Where frame `i` sits, held to the list; `None` for an empty one.
    pub fn place(&self, i: i32) -> Option<Place> {
        if self.starts.is_empty() {
            return None;
        }
        let i = i.clamp(0, self.count - 1);
        let line = self.line_of(i);
        Some(Place {
            col: i - self.starts[line],
            line: line as i32,
            y: self.tops[line],
        })
    }

    /// The row whose top takes `y`, from the padding, held to the sheet.
    fn line_at(&self, y: f32) -> usize {
        self.tops
            .partition_point(|&t| t <= y)
            .saturating_sub(1)
            .min(self.lines().saturating_sub(1))
    }

    /// The first frame of the row whose top takes `y`; -1 for none.
    pub fn start_at(&self, y: f32) -> i32 {
        if self.starts.is_empty() {
            return -1;
        }
        self.starts[self.line_at(y)]
    }

    /// The last frame of row `line`.
    fn end_of(&self, line: usize) -> i32 {
        self.starts.get(line + 1).copied().unwrap_or(self.count) - 1
    }

    /// The frames on screen at `offset` on a sheet `height` tall, first
    /// and last, the partly shown rows at either edge included; the
    /// cells start `top` below the padding.
    pub fn visible(&self, offset: f32, height: f32, top: f32) -> Option<(i32, i32)> {
        if self.starts.is_empty() || height <= 0.0 {
            return None;
        }
        let first = self.line_at(offset - PAD - top);
        let last = self.line_at(offset + height - PAD - top).max(first);
        Some((self.starts[first], self.end_of(last)))
    }

    /// The frames the grid has cells for at `offset`, as the first and
    /// how many: the rows on screen, the partly shown ones at either
    /// edge included, and [`MARGIN_ROWS`] either side.
    pub fn window(&self, offset: f32, height: f32, top: f32) -> (usize, usize) {
        if self.starts.is_empty() || height <= 0.0 || self.pitch <= 0.0 {
            return (0, 0);
        }
        let first = self
            .line_at(offset - PAD - top)
            .saturating_sub(MARGIN_ROWS as usize);
        let rows = (height / self.pitch).ceil() as usize + 1 + 2 * MARGIN_ROWS as usize;
        let end = self.starts.get(first + rows).copied().unwrap_or(self.count);
        let at = self.starts[first];
        (at as usize, (end - at) as usize)
    }

    /// How far the sheet can be scrolled: the padding, the rows, less
    /// what is on screen, never below nothing.
    pub fn max_scroll(&self, height: f32, top: f32) -> f32 {
        let body = top + self.body;
        if body <= 0.0 {
            return 0.0;
        }
        (2.0 * PAD + body - GAP - height).max(0.0)
    }

    /// The scroll that shows the selected frame's row with the least
    /// movement, or `offset` when it is already on screen. Everything
    /// past the ends is clamped away.
    pub fn reveal(&self, offset: f32, height: f32, selected: i32, top: f32) -> f32 {
        if selected < 0 || height <= 0.0 {
            return 0.0;
        }
        let Some(p) = self.place(selected) else {
            return 0.0;
        };
        let y = PAD + top + p.y;
        let bottom = y + self.pitch - GAP;
        let lead = y - PAD;
        let wanted = if lead < offset {
            lead
        } else if bottom + PAD > offset + height {
            bottom + PAD - height
        } else {
            offset
        };
        wanted.clamp(0.0, self.max_scroll(height, top))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_fit_the_width_with_the_padding_and_the_gaps() {
        assert_eq!(columns(1500.0, 176.0), 8);
        let across = |n: f32| 2.0 * PAD + n * 176.0 + (n - 1.0) * GAP;
        assert!(across(8.0) <= 1500.0);
        assert!(across(9.0) > 1500.0);
        assert_eq!(columns(across(9.0), 176.0), 9);
        assert_eq!(columns(80.0, 512.0), 1);
        assert_eq!(columns(0.0, 176.0), 1);
    }

    #[test]
    fn rows_take_the_short_last_one() {
        assert_eq!(rows(0, 5), 0);
        assert_eq!(rows(1, 5), 1);
        assert_eq!(rows(10, 5), 2);
        assert_eq!(rows(11, 5), 3);
        assert_eq!(rows(7, 0), 0);
    }

    #[test]
    fn a_row_and_a_column_give_a_frame_and_the_last_row_clamps() {
        assert_eq!(at(0, 0, 4, 11), 0);
        assert_eq!(at(1, 2, 4, 11), 6);
        assert_eq!(at(2, 2, 4, 11), 10);
        assert_eq!(at(2, 3, 4, 11), 10);
        assert_eq!(at(9, 0, 4, 11), 10);
        assert_eq!(at(0, 9, 4, 11), 3);
        assert_eq!(at(0, 0, 4, 0), -1);
    }

    #[test]
    fn arrows_move_along_the_row_and_by_whole_rows() {
        let (cols, count) = (4, 11);
        assert_eq!(step(0, 1, 0, cols, count), 1);
        assert_eq!(step(3, 1, 0, cols, count), 4);
        assert_eq!(step(0, -1, 0, cols, count), 0);
        assert_eq!(step(10, 1, 0, cols, count), 10);
        assert_eq!(step(1, 0, 1, cols, count), 5);
        assert_eq!(step(5, 0, -1, cols, count), 1);
        assert_eq!(step(1, 0, -1, cols, count), 1);
        assert_eq!(step(6, 0, 1, cols, count), 10);
        assert_eq!(step(7, 0, 1, cols, count), 10);
        assert_eq!(step(10, 0, 1, cols, count), 10);
        assert_eq!(step(0, 0, 1, cols, 0), -1);
    }

    #[test]
    fn home_and_end_land_on_the_first_frame_and_the_last() {
        assert_eq!(end(false, 40), 0);
        assert_eq!(end(true, 40), 39);
        assert_eq!(end(false, 1), 0);
        assert_eq!(end(true, 1), 0);
        assert_eq!(end(false, 0), -1);
        assert_eq!(end(true, 0), -1);
    }

    #[test]
    fn the_visible_rows_follow_the_scroll() {
        // 4 columns, 11 frames, 176 cells: rows are 202 apart and the
        // first begins 12 down.
        let (cols, count, cell) = (4, 11, 176.0);
        assert_eq!(row_pitch(cell), 202.0);
        let layout = Layout::square(cell, cols, count);
        assert_eq!(layout.visible(0.0, 500.0, 0.0), Some((0, 10)));
        assert_eq!(layout.visible(100.0, 202.0, 0.0), Some((0, 7)));
        assert_eq!(layout.visible(214.0, 202.0, 0.0), Some((4, 10)));
        assert_eq!(layout.visible(9000.0, 202.0, 0.0), Some((8, 10)));
        assert_eq!(layout.visible(0.0, 0.0, 0.0), None);
        assert_eq!(Layout::square(cell, cols, 0).visible(0.0, 500.0, 0.0), None);
    }

    #[test]
    fn the_cells_cover_what_is_on_screen_and_a_row_either_side() {
        let (cols, count, cell, height) = (8, 20_000, 176.0, 773.0);
        let layout = Layout::square(cell, cols, count);
        for offset in [0.0, 5.0, 100.0, 202.0, 1000.0, 123_456.0] {
            let (first, n) = layout.window(offset, height, 0.0);
            assert_eq!(n, 7 * 8, "{offset}");
            let (a, b) = layout.visible(offset, height, 0.0).unwrap();
            assert!(first <= a as usize && (b as usize) < first + n, "{offset}");
            assert_eq!(first % 8, 0);
        }
        assert_eq!(layout.window(0.0, height, 0.0).0, 0);
        assert_eq!(layout.window(PAD + 3.0 * 202.0, height, 0.0).0, 2 * 8);
        assert_eq!(layout.window(0.0, 0.0, 0.0), (0, 0));
        assert_eq!(
            Layout::square(cell, cols, 0).window(0.0, height, 0.0),
            (0, 0)
        );
    }

    #[test]
    fn the_reveal_is_the_least_scroll_that_shows_the_cell() {
        let (cols, count, cell, height) = (4, 40, 176.0, 500.0);
        let layout = Layout::square(cell, cols, count);
        assert_eq!(layout.reveal(0.0, height, 1, 0.0), 0.0);
        // Row 2 ends at 12 + 2*202 + 198 = 614.
        assert_eq!(layout.reveal(0.0, height, 9, 0.0), 614.0 + PAD - height);
        let shown = layout.reveal(0.0, height, 9, 0.0);
        assert_eq!(layout.reveal(shown, height, 5, 0.0), shown);
        assert_eq!(layout.reveal(shown, height, 0, 0.0), 0.0);
        assert!(layout.reveal(0.0, height, 39, 0.0) <= layout.max_scroll(height, 0.0));
    }

    #[test]
    fn the_slack_puts_the_cells_in_the_middle() {
        assert_eq!(slack(1500.0, 512.0, 2), (1500.0 - 1052.0) / 2.0);
        assert_eq!(slack(1500.0, 176.0, 8), 20.0);
        assert_eq!(slack(200.0, 512.0, 1), 0.0);
    }

    #[test]
    fn the_zoom_steps_and_stops() {
        assert_eq!(zoom(176.0, 1), 256.0);
        assert_eq!(zoom(176.0, -1), 128.0);
        assert_eq!(zoom(512.0, 1), 512.0);
        assert_eq!(zoom(96.0, -1), 96.0);
        assert_eq!(zoom(180.0, 1), 256.0);
        assert_eq!(zoom(174.0, 1), 176.0);
        assert_eq!(zoom(178.0, -1), 176.0);
        assert_eq!(zoom(174.0, -1), 128.0);
        assert_eq!(zoom(500.0, 1), 512.0);
        assert_eq!(zoom(100.0, -1), 96.0);
        assert_eq!(zoom(174.0, 2), 256.0);
        assert_eq!(clamp_cell(4000.0), 512.0);
        assert_eq!(clamp_cell(1.0), 96.0);
        assert_eq!(clamp_cell(f32::NAN), CELL);
    }

    #[test]
    fn a_frame_sits_at_its_row_and_column() {
        let layout = Layout::square(176.0, 4, 10);
        assert_eq!(
            layout.place(0),
            Some(Place {
                col: 0,
                line: 0,
                y: 0.0
            })
        );
        assert_eq!(
            layout.place(5),
            Some(Place {
                col: 1,
                line: 1,
                y: 202.0
            })
        );
        // Past the end: the last frame.
        assert_eq!(layout.place(99).unwrap().line, 2);
        assert_eq!(Layout::square(176.0, 4, 0).place(0), None);
        assert_eq!(layout.start_at(202.0), 4);
        assert_eq!(layout.start_at(-50.0), 0);
    }
}
