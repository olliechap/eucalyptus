//! Bitmap fonts for the canvas: a grid of glyphs in one texture, and the built-in debug font.

use std::collections::HashMap;

use euc_math::GlyphGrid;

use super::{Canvas2d, CanvasQuad, CanvasTexture};

/// Text drawn from a grid of fixed-size glyphs in one canvas texture.
#[derive(Clone, Debug)]
pub struct BitmapFont {
    pub texture: CanvasTexture,
    pub glyph_width: u32,
    pub glyph_height: u32,
    /// Glyphs per row of the texture.
    pub columns: u32,
    /// Extra pixels between lines.
    pub line_gap: u32,
    glyphs: HashMap<char, u32>,
    /// Drawn for a character with no glyph; `None` skips it.
    pub fallback: Option<u32>,
}

impl BitmapFont {
    pub fn new(texture: CanvasTexture, glyph_width: u32, glyph_height: u32, columns: u32) -> Self {
        Self {
            texture,
            glyph_width,
            glyph_height,
            columns: columns.max(1),
            line_gap: 0,
            glyphs: HashMap::new(),
            fallback: None,
        }
    }

    /// Maps `ch` to glyph `index` (row by row in the texture).
    pub fn map(&mut self, ch: char, index: u32) {
        self.glyphs.insert(ch, index);
    }

    pub fn glyph(&self, ch: char) -> Option<u32> {
        self.glyphs.get(&ch).copied().or(self.fallback)
    }

    /// Whether every character of `text` has a glyph.
    pub fn covers(&self, text: &str) -> bool {
        text.chars()
            .all(|c| c == '\n' || self.glyphs.contains_key(&c))
    }

    /// The grid layout this font shares with the UI's bitmap fonts.
    pub fn grid(&self) -> GlyphGrid {
        GlyphGrid {
            glyph_width: self.glyph_width,
            glyph_height: self.glyph_height,
            columns: self.columns,
            line_gap: self.line_gap,
        }
    }

    /// Quads for `text` with its top-left at `x`, `y`; `\n` starts a new line.
    pub fn quads(&self, text: &str, x: i32, y: i32, tint: [f32; 4]) -> Vec<CanvasQuad> {
        let grid = self.grid();
        grid.place(text, |ch| self.glyph(ch))
            .into_iter()
            .map(|g| {
                CanvasQuad::new(self.texture, grid.cell(g.index), [x + g.x, y + g.y]).tinted(tint)
            })
            .collect()
    }

    /// The width of the longest line of `text`, in pixels.
    pub fn width(&self, text: &str) -> u32 {
        self.grid().width(text)
    }
}

/// The built-in debug font's glyph size, texture size and first character.
const DEBUG_GLYPH: u32 = 8;
const DEBUG_COLUMNS: u32 = 16;
const DEBUG_ROWS: u32 = 6;
const DEBUG_FIRST: u8 = b' ';
const DEBUG_LAST: u8 = b'~';

/// The debug font's texture: 95 glyphs from `font8x8`'s basic table, space to `~`, 16 to a row,
/// white where a bit is set and transparent elsewhere. Bit 0 of each row byte is the leftmost
/// pixel.
fn debug_font_rgba() -> Vec<u8> {
    let (w, h) = (DEBUG_COLUMNS * DEBUG_GLYPH, DEBUG_ROWS * DEBUG_GLYPH);
    // White ink everywhere, transparent until a bit sets it.
    let mut rgba = [255, 255, 255, 0].repeat((w * h) as usize);
    for (i, ch) in (DEBUG_FIRST..=DEBUG_LAST).enumerate() {
        let glyph = font8x8::legacy::BASIC_LEGACY[ch as usize];
        let (gx, gy) = (
            (i as u32 % DEBUG_COLUMNS) * DEBUG_GLYPH,
            (i as u32 / DEBUG_COLUMNS) * DEBUG_GLYPH,
        );
        for (y, bits) in glyph.iter().enumerate() {
            for x in 0..DEBUG_GLYPH {
                let p = (((gy + y as u32) * w + gx + x) * 4) as usize;
                if bits >> x & 1 == 1 {
                    rgba[p + 3] = 255;
                }
            }
        }
    }
    rgba
}

impl BitmapFont {
    /// The built-in 8x8 ASCII face (space to `~`), uploaded to `canvas`; white ink to tint.
    pub fn debug(canvas: &Canvas2d) -> Result<BitmapFont, String> {
        let texture = canvas.add_texture(
            DEBUG_COLUMNS * DEBUG_GLYPH,
            DEBUG_ROWS * DEBUG_GLYPH,
            debug_font_rgba(),
        )?;
        Ok(Self::debug_layout(texture))
    }

    /// The debug font's glyph map over `texture`.
    fn debug_layout(texture: CanvasTexture) -> BitmapFont {
        let mut font = BitmapFont::new(texture, DEBUG_GLYPH, DEBUG_GLYPH, DEBUG_COLUMNS);
        for (i, ch) in (DEBUG_FIRST..=DEBUG_LAST).enumerate() {
            font.map(ch as char, i as u32);
        }
        font
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bitmap_font_lays_out_glyphs_and_lines() {
        let mut font = BitmapFont::new(CanvasTexture(3), 8, 8, 16);
        font.map('A', 0);
        font.map('B', 17);
        let quads = font.quads("AB\nA?", 10, 20, [1.0; 4]);
        assert_eq!(quads.len(), 3);
        assert_eq!(quads[1].src, [8, 8, 8, 8]);
        assert_eq!(quads[1].dst, [18, 20]);
        assert_eq!(quads[2].dst, [10, 28]);
        assert_eq!(font.width("AB\nA?"), 16);
        assert!(!font.covers("A?"));
        font.fallback = Some(0);
        assert_eq!(font.quads("?", 0, 0, [1.0; 4]).len(), 1);
    }

    #[test]
    fn debug_font_covers_printable_ascii() {
        let font = BitmapFont::debug_layout(CanvasTexture(0));
        let printable: String = (b' '..=b'~').map(char::from).collect();
        assert_eq!(printable.len(), 95);
        assert!(font.covers(&printable));
        assert!(!font.covers("\u{e9}"));
        // '~' is the last glyph: column 14 of row 5.
        assert_eq!(font.quads("~", 0, 0, [1.0; 4])[0].src, [112, 40, 8, 8]);
        // The texture and the canvas agree on its size.
        let canvas = Canvas2d::default();
        let font = BitmapFont::debug(&canvas).unwrap();
        assert_eq!(canvas.texture_size(font.texture), Some((128, 48)));
    }

    #[test]
    fn debug_font_glyph_a_matches_its_bits() {
        let rgba = debug_font_rgba();
        // 'A' is glyph 33: column 1, row 2, so its top-left texel is (8, 16).
        let a = font8x8::legacy::BASIC_LEGACY[b'A' as usize];
        assert_eq!(a, [0x0C, 0x1E, 0x33, 0x33, 0x3F, 0x33, 0x33, 0x00]);
        let lit = |x: u32, y: u32| rgba[(((16 + y) * 128 + 8 + x) * 4 + 3) as usize] == 255;
        // Row 0 is 0x0C: bits 2 and 3, the third and fourth pixels from the left.
        let row0: Vec<bool> = (0..8).map(|x| lit(x, 0)).collect();
        assert_eq!(row0, [false, false, true, true, false, false, false, false]);
        for (y, bits) in a.iter().enumerate() {
            for x in 0..8 {
                assert_eq!(lit(x, y as u32), bits >> x & 1 == 1, "({x}, {y})");
            }
        }
        // The ink is white everywhere, so a tint gives the colour.
        assert!(rgba.chunks(4).all(|p| p[..3] == [255, 255, 255]));
    }
}
