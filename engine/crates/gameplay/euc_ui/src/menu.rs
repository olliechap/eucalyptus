//! A menu cursor with no widgets: which item of a list or grid is selected, how the
//! directions move it, and which rows a scrolling window shows. Games that draw their own
//! menus (on a pixel canvas, say) keep one per menu; the widget tree's focus navigation is for
//! menus built from [`crate::UiTree`] widgets.

use std::ops::Range;

/// The selection in a list (one column) or a grid of items laid out row by row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuCursor {
    items: usize,
    columns: usize,
    index: usize,
    /// Moving past an edge goes round to the other side.
    pub wrap: bool,
    /// Rows the menu shows at once; 0 shows them all.
    window: usize,
    top: usize,
}

impl MenuCursor {
    /// A list of `items`, one per row, that stops at the ends.
    pub fn list(items: usize) -> Self {
        Self::grid(items, 1)
    }

    /// `items` laid out `columns` to a row.
    pub fn grid(items: usize, columns: usize) -> Self {
        Self {
            items,
            columns: columns.max(1),
            index: 0,
            wrap: false,
            window: 0,
            top: 0,
        }
    }

    /// The same cursor going round at the edges.
    pub fn wrapping(mut self) -> Self {
        self.wrap = true;
        self
    }

    /// The same cursor showing `rows` rows at a time, scrolling to keep the selection shown.
    pub fn windowed(mut self, rows: usize) -> Self {
        self.window = rows;
        self.follow();
        self
    }

    pub fn items(&self) -> usize {
        self.items
    }

    pub fn index(&self) -> usize {
        self.index
    }

    /// Selects `index`, clamped to the items.
    pub fn select(&mut self, index: usize) {
        self.index = index.min(self.items.saturating_sub(1));
        self.follow();
    }

    /// Changes how many items there are, keeping the selection on an item.
    pub fn set_items(&mut self, items: usize) {
        self.items = items;
        self.select(self.index);
    }

    /// The selection's row and column.
    pub fn row_col(&self) -> (usize, usize) {
        (self.index / self.columns, self.index % self.columns)
    }

    fn rows(&self) -> usize {
        self.items.div_ceil(self.columns)
    }

    /// Moves `dx` columns and `dy` rows (each -1, 0 or 1). Returns whether the selection
    /// changed, for the game's cursor sound.
    pub fn step(&mut self, dx: i32, dy: i32) -> bool {
        if self.items == 0 {
            return false;
        }
        let before = self.index;
        let (row, col) = self.row_col();
        let rows = self.rows() as i32;
        let cols = self.columns as i32;
        let mut r = row as i32 + dy.signum();
        let mut c = col as i32 + dx.signum();
        if self.wrap {
            r = r.rem_euclid(rows);
            c = c.rem_euclid(cols);
        } else {
            r = r.clamp(0, rows - 1);
            c = c.clamp(0, cols - 1);
        }
        let mut index = (r * cols + c) as usize;
        if index >= self.items {
            // A short last row: going down lands on its last item, going right stays.
            index = if dy != 0 { self.items - 1 } else { before };
        }
        self.index = index;
        self.follow();
        self.index != before
    }

    /// The items the window shows, in order.
    pub fn visible(&self) -> Range<usize> {
        if self.window == 0 {
            return 0..self.items;
        }
        let start = self.top * self.columns;
        start..((self.top + self.window) * self.columns).min(self.items)
    }

    /// The selection's place within the window, for drawing the cursor.
    pub fn visible_index(&self) -> usize {
        self.index - self.visible().start
    }

    /// Whether there are rows above or below the window, for scroll arrows.
    pub fn more_above(&self) -> bool {
        self.top > 0
    }

    pub fn more_below(&self) -> bool {
        self.window > 0 && self.top + self.window < self.rows()
    }

    fn follow(&mut self) {
        if self.window == 0 {
            self.top = 0;
            return;
        }
        let row = self.index / self.columns;
        if row < self.top {
            self.top = row;
        } else if row >= self.top + self.window {
            self.top = row + 1 - self.window;
        }
        // Keep the window full when the list shrinks.
        self.top = self.top.min(self.rows().saturating_sub(self.window));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_stops_at_its_ends_unless_it_wraps() {
        let mut m = MenuCursor::list(3);
        assert!(!m.step(0, -1));
        assert!(m.step(0, 1));
        assert!(m.step(0, 1));
        assert!(!m.step(0, 1));
        assert_eq!(m.index(), 2);
        let mut m = MenuCursor::list(3).wrapping();
        m.step(0, -1);
        assert_eq!(m.index(), 2);
        m.step(0, 1);
        assert_eq!(m.index(), 0);
    }

    #[test]
    fn a_grid_moves_by_rows_and_columns_with_a_short_last_row() {
        // FIGHT PKMN / ITEM RUN, and a 5-item grid of two columns.
        let mut m = MenuCursor::grid(4, 2);
        m.step(1, 0);
        m.step(0, 1);
        assert_eq!(m.index(), 3);
        assert_eq!(m.row_col(), (1, 1));
        let mut m = MenuCursor::grid(5, 2);
        m.select(3);
        m.step(0, 1);
        assert_eq!(m.index(), 4);
        m.step(1, 0);
        assert_eq!(m.index(), 4);
    }

    #[test]
    fn a_window_scrolls_to_keep_the_selection_shown() {
        let mut m = MenuCursor::list(10).windowed(4);
        assert_eq!(m.visible(), 0..4);
        for _ in 0..5 {
            m.step(0, 1);
        }
        assert_eq!(m.index(), 5);
        assert_eq!(m.visible(), 2..6);
        assert_eq!(m.visible_index(), 3);
        assert!(m.more_above() && m.more_below());
        m.set_items(3);
        assert_eq!(m.index(), 2);
        assert_eq!(m.visible(), 0..3);
        assert!(!m.more_below());
        let mut empty = MenuCursor::list(0);
        assert!(!empty.step(0, 1));
    }
}
