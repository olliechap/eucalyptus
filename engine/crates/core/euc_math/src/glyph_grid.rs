//! Layout for fonts drawn from a grid of fixed-size glyphs in one image.
//!
//! The canvas's bitmap font and the UI's bitmap fonts both place text with [`GlyphGrid`], so a
//! pixel-art game's world text and its menus line up the same way.

/// Fixed-size glyphs laid out row by row in an image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlyphGrid {
    pub glyph_width: u32,
    pub glyph_height: u32,
    /// Glyphs per row of the image.
    pub columns: u32,
    /// Extra pixels between lines.
    pub line_gap: u32,
}

/// One glyph placed by [`GlyphGrid::place`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridGlyph {
    /// The glyph's index in the grid.
    pub index: u32,
    /// The glyph's top-left corner from the text's top-left, in whole pixels.
    pub x: i32,
    pub y: i32,
}

impl GlyphGrid {
    pub fn new(glyph_width: u32, glyph_height: u32, columns: u32) -> Self {
        Self {
            glyph_width,
            glyph_height,
            columns: columns.max(1),
            line_gap: 0,
        }
    }

    /// Glyph `index`'s x, y, width and height in the image.
    pub fn cell(&self, index: u32) -> [u32; 4] {
        let columns = self.columns.max(1);
        [
            (index % columns) * self.glyph_width,
            (index / columns) * self.glyph_height,
            self.glyph_width,
            self.glyph_height,
        ]
    }

    /// Distance between the tops of two lines.
    pub fn line_height(&self) -> u32 {
        self.glyph_height + self.line_gap
    }

    /// Places `text`: `\n` starts a new line, and a character `glyph` has no index for still
    /// takes a cell's width.
    pub fn place(&self, text: &str, glyph: impl Fn(char) -> Option<u32>) -> Vec<GridGlyph> {
        let mut out = Vec::with_capacity(text.len());
        let (mut x, mut y) = (0i32, 0i32);
        for ch in text.chars() {
            if ch == '\n' {
                x = 0;
                y += self.line_height() as i32;
                continue;
            }
            if let Some(index) = glyph(ch) {
                out.push(GridGlyph { index, x, y });
            }
            x += self.glyph_width as i32;
        }
        out
    }

    /// The width of the longest line of `text`, in pixels.
    pub fn width(&self, text: &str) -> u32 {
        text.split('\n')
            .map(|l| l.chars().count() as u32 * self.glyph_width)
            .max()
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyphs_fill_cells_and_lines() {
        let mut grid = GlyphGrid::new(8, 6, 16);
        grid.line_gap = 2;
        assert_eq!(grid.cell(17), [8, 6, 8, 6]);
        let placed = grid.place("ab\nc?", |c| (c != '?').then(|| c as u32 - 'a' as u32));
        assert_eq!(
            placed,
            vec![
                GridGlyph {
                    index: 0,
                    x: 0,
                    y: 0
                },
                GridGlyph {
                    index: 1,
                    x: 8,
                    y: 0
                },
                GridGlyph {
                    index: 2,
                    x: 0,
                    y: 8
                },
            ]
        );
        assert_eq!(grid.width("ab\nc?d"), 24);
        assert_eq!(GlyphGrid::new(8, 8, 0).columns, 1);
    }
}
