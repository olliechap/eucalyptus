//! Bitmap fonts for the canvas: a grid of glyphs in one texture, the built-in 8×8 debug font and
//! 4×6 small font, and styled text (outline, drop shadow, background box).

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
    /// A texture rectangle of solid white ink, stretched for [`TextBackground`] boxes. The
    /// built-in fonts have one; a game's font without one draws no box.
    pub solid: Option<[u32; 4]>,
}

/// A second colour drawn behind each glyph so text reads over busy ground.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum TextEffect {
    #[default]
    None,
    /// The glyph drawn one pixel out in all eight directions, in this colour: 9 quads a glyph.
    Outline([f32; 4]),
    /// The glyph drawn one pixel right and down, in this colour: 2 quads a glyph.
    Shadow([f32; 4]),
}

/// A box behind the text, `padding` pixels beyond it (and beyond its effect) on every side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextBackground {
    pub colour: [f32; 4],
    pub padding: u32,
}

/// How [`BitmapFont::styled_quads`] draws text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    /// The glyphs' colour (the built-in fonts' ink is white, so this is the colour drawn).
    pub tint: [f32; 4],
    pub effect: TextEffect,
    /// Drawn first, behind everything, when the font has a [`BitmapFont::solid`] cell.
    pub background: Option<TextBackground>,
}

impl TextStyle {
    pub fn new(tint: [f32; 4]) -> Self {
        Self {
            tint,
            effect: TextEffect::None,
            background: None,
        }
    }

    pub fn outlined(mut self, colour: [f32; 4]) -> Self {
        self.effect = TextEffect::Outline(colour);
        self
    }

    pub fn shadowed(mut self, colour: [f32; 4]) -> Self {
        self.effect = TextEffect::Shadow(colour);
        self
    }

    pub fn boxed(mut self, colour: [f32; 4], padding: u32) -> Self {
        self.background = Some(TextBackground { colour, padding });
        self
    }
}

/// The eight one-pixel offsets of an outline, in a fixed order.
const OUTLINE: [(i32, i32); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (-1, 0),
    (1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
];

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
            solid: None,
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

    /// Quads for `text` drawn in `style`, top-left at `x`, `y` (the glyphs land where
    /// [`BitmapFont::quads`] puts them): the background box first, then the effect, then the
    /// glyphs, so later quads draw on top.
    pub fn styled_quads(&self, text: &str, x: i32, y: i32, style: &TextStyle) -> Vec<CanvasQuad> {
        let glyphs = self.quads(text, x, y, style.tint);
        let offsets: &[(i32, i32)] = match style.effect {
            TextEffect::None => &[],
            TextEffect::Outline(_) => &OUTLINE,
            TextEffect::Shadow(_) => &[(1, 1)],
        };
        let mut out = Vec::with_capacity(glyphs.len() * (offsets.len() + 1) + 1);
        if let (Some(bg), Some(solid)) = (style.background, self.solid) {
            let [w, h] = self.size(text);
            // How far the effect reaches past the glyphs on each side: left, top, right, bottom.
            let (l, t, r, b) = match style.effect {
                TextEffect::None => (0, 0, 0, 0),
                TextEffect::Outline(_) => (1, 1, 1, 1),
                TextEffect::Shadow(_) => (0, 0, 1, 1),
            };
            let pad = bg.padding as i32;
            let (bx, by) = (x - l - pad, y - t - pad);
            let size = [
                (w as i32 + l + r + 2 * pad).max(0) as u32,
                (h as i32 + t + b + 2 * pad).max(0) as u32,
            ];
            out.push(
                CanvasQuad::new(self.texture, solid, [bx, by])
                    .sized(size)
                    .tinted(bg.colour),
            );
        }
        if let TextEffect::Outline(colour) | TextEffect::Shadow(colour) = style.effect {
            for &(dx, dy) in offsets {
                out.extend(glyphs.iter().map(|q| {
                    let mut q = q.tinted(colour);
                    q.dst = [q.dst[0] + dx, q.dst[1] + dy];
                    q
                }));
            }
        }
        out.extend(glyphs);
        out
    }

    /// The width of the longest line of `text`, in pixels.
    pub fn width(&self, text: &str) -> u32 {
        self.grid().width(text)
    }

    /// The width of the longest line and the height of all of `text`'s lines, in pixels: the
    /// cells the glyphs fill, without the effect.
    pub fn size(&self, text: &str) -> [u32; 2] {
        let lines = text.split('\n').count() as u32;
        let grid = self.grid();
        [grid.width(text), lines * grid.line_height() - grid.line_gap]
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
    fill_cell(&mut rgba, w, (DEBUG_GLYPH, DEBUG_GLYPH), SOLID_CELL);
    rgba
}

/// The small font's glyphs, space to `~`: six rows of three pixels each, bit 0 the leftmost.
/// Rows 0 to 4 hold capitals and digits; row 5 holds descenders. Drawn for this engine, so it
/// carries no third-party font data or licence.
#[rustfmt::skip]
const SMALL_GLYPHS: [[u8; 6]; 95] = [
    [0, 0, 0, 0, 0, 0], // space  ... ... ... ... ... ...
    [2, 2, 2, 0, 2, 0], // !  .#. .#. .#. ... .#. ...
    [5, 5, 0, 0, 0, 0], // "  #.# #.# ... ... ... ...
    [5, 7, 5, 7, 5, 0], // #  #.# ### #.# ### #.# ...
    [6, 3, 2, 6, 3, 0], // $  .## ##. .#. .## ##. ...
    [5, 4, 2, 1, 5, 0], // %  #.# ..# .#. #.. #.# ...
    [2, 5, 2, 5, 6, 0], // &  .#. #.# .#. #.# .## ...
    [2, 2, 0, 0, 0, 0], // '  .#. .#. ... ... ... ...
    [4, 2, 2, 2, 4, 0], // (  ..# .#. .#. .#. ..# ...
    [1, 2, 2, 2, 1, 0], // )  #.. .#. .#. .#. #.. ...
    [0, 5, 2, 5, 0, 0], // *  ... #.# .#. #.# ... ...
    [0, 2, 7, 2, 0, 0], // +  ... .#. ### .#. ... ...
    [0, 0, 0, 2, 1, 0], // ,  ... ... ... .#. #.. ...
    [0, 0, 7, 0, 0, 0], // -  ... ... ### ... ... ...
    [0, 0, 0, 0, 2, 0], // .  ... ... ... ... .#. ...
    [4, 4, 2, 1, 1, 0], // /  ..# ..# .#. #.. #.. ...
    [7, 5, 5, 5, 7, 0], // 0  ### #.# #.# #.# ### ...
    [2, 3, 2, 2, 7, 0], // 1  .#. ##. .#. .#. ### ...
    [3, 4, 2, 1, 7, 0], // 2  ##. ..# .#. #.. ### ...
    [3, 4, 2, 4, 3, 0], // 3  ##. ..# .#. ..# ##. ...
    [5, 5, 7, 4, 4, 0], // 4  #.# #.# ### ..# ..# ...
    [7, 1, 3, 4, 3, 0], // 5  ### #.. ##. ..# ##. ...
    [6, 1, 7, 5, 7, 0], // 6  .## #.. ### #.# ### ...
    [7, 4, 2, 2, 2, 0], // 7  ### ..# .#. .#. .#. ...
    [7, 5, 7, 5, 7, 0], // 8  ### #.# ### #.# ### ...
    [7, 5, 7, 4, 3, 0], // 9  ### #.# ### ..# ##. ...
    [0, 2, 0, 2, 0, 0], // :  ... .#. ... .#. ... ...
    [0, 2, 0, 2, 1, 0], // ;  ... .#. ... .#. #.. ...
    [4, 2, 1, 2, 4, 0], // <  ..# .#. #.. .#. ..# ...
    [0, 7, 0, 7, 0, 0], // =  ... ### ... ### ... ...
    [1, 2, 4, 2, 1, 0], // >  #.. .#. ..# .#. #.. ...
    [3, 4, 2, 0, 2, 0], // ?  ##. ..# .#. ... .#. ...
    [2, 5, 7, 1, 6, 0], // @  .#. #.# ### #.. .## ...
    [2, 5, 7, 5, 5, 0], // A  .#. #.# ### #.# #.# ...
    [3, 5, 3, 5, 3, 0], // B  ##. #.# ##. #.# ##. ...
    [6, 1, 1, 1, 6, 0], // C  .## #.. #.. #.. .## ...
    [3, 5, 5, 5, 3, 0], // D  ##. #.# #.# #.# ##. ...
    [7, 1, 3, 1, 7, 0], // E  ### #.. ##. #.. ### ...
    [7, 1, 3, 1, 1, 0], // F  ### #.. ##. #.. #.. ...
    [6, 1, 5, 5, 6, 0], // G  .## #.. #.# #.# .## ...
    [5, 5, 7, 5, 5, 0], // H  #.# #.# ### #.# #.# ...
    [7, 2, 2, 2, 7, 0], // I  ### .#. .#. .#. ### ...
    [4, 4, 4, 5, 2, 0], // J  ..# ..# ..# #.# .#. ...
    [5, 5, 3, 5, 5, 0], // K  #.# #.# ##. #.# #.# ...
    [1, 1, 1, 1, 7, 0], // L  #.. #.. #.. #.. ### ...
    [5, 7, 7, 5, 5, 0], // M  #.# ### ### #.# #.# ...
    [3, 5, 5, 5, 5, 0], // N  ##. #.# #.# #.# #.# ...
    [2, 5, 5, 5, 2, 0], // O  .#. #.# #.# #.# .#. ...
    [3, 5, 3, 1, 1, 0], // P  ##. #.# ##. #.. #.. ...
    [2, 5, 5, 3, 6, 0], // Q  .#. #.# #.# ##. .## ...
    [3, 5, 3, 5, 5, 0], // R  ##. #.# ##. #.# #.# ...
    [6, 1, 2, 4, 3, 0], // S  .## #.. .#. ..# ##. ...
    [7, 2, 2, 2, 2, 0], // T  ### .#. .#. .#. .#. ...
    [5, 5, 5, 5, 7, 0], // U  #.# #.# #.# #.# ### ...
    [5, 5, 5, 5, 2, 0], // V  #.# #.# #.# #.# .#. ...
    [5, 5, 7, 7, 5, 0], // W  #.# #.# ### ### #.# ...
    [5, 5, 2, 5, 5, 0], // X  #.# #.# .#. #.# #.# ...
    [5, 5, 2, 2, 2, 0], // Y  #.# #.# .#. .#. .#. ...
    [7, 4, 2, 1, 7, 0], // Z  ### ..# .#. #.. ### ...
    [3, 1, 1, 1, 3, 0], // [  ##. #.. #.. #.. ##. ...
    [1, 1, 2, 4, 4, 0], // \  #.. #.. .#. ..# ..# ...
    [6, 4, 4, 4, 6, 0], // ]  .## ..# ..# ..# .## ...
    [2, 5, 0, 0, 0, 0], // ^  .#. #.# ... ... ... ...
    [0, 0, 0, 0, 7, 0], // _  ... ... ... ... ### ...
    [1, 2, 0, 0, 0, 0], // `  #.. .#. ... ... ... ...
    [0, 6, 5, 5, 6, 0], // a  ... .## #.# #.# .## ...
    [1, 3, 5, 5, 3, 0], // b  #.. ##. #.# #.# ##. ...
    [0, 6, 1, 1, 6, 0], // c  ... .## #.. #.. .## ...
    [4, 6, 5, 5, 6, 0], // d  ..# .## #.# #.# .## ...
    [0, 2, 7, 1, 6, 0], // e  ... .#. ### #.. .## ...
    [4, 2, 7, 2, 2, 0], // f  ..# .#. ### .#. .#. ...
    [0, 6, 5, 6, 4, 3], // g  ... .## #.# .## ..# ##.
    [1, 3, 5, 5, 5, 0], // h  #.. ##. #.# #.# #.# ...
    [2, 0, 2, 2, 2, 0], // i  .#. ... .#. .#. .#. ...
    [4, 0, 4, 4, 5, 2], // j  ..# ... ..# ..# #.# .#.
    [1, 5, 3, 3, 5, 0], // k  #.. #.# ##. ##. #.# ...
    [1, 1, 1, 1, 6, 0], // l  #.. #.. #.. #.. .## ...
    [0, 7, 7, 5, 5, 0], // m  ... ### ### #.# #.# ...
    [0, 3, 5, 5, 5, 0], // n  ... ##. #.# #.# #.# ...
    [0, 2, 5, 5, 2, 0], // o  ... .#. #.# #.# .#. ...
    [0, 3, 5, 5, 3, 1], // p  ... ##. #.# #.# ##. #..
    [0, 6, 5, 5, 6, 4], // q  ... .## #.# #.# .## ..#
    [0, 6, 1, 1, 1, 0], // r  ... .## #.. #.. #.. ...
    [0, 6, 1, 4, 3, 0], // s  ... .## #.. ..# ##. ...
    [2, 7, 2, 2, 4, 0], // t  .#. ### .#. .#. ..# ...
    [0, 5, 5, 5, 6, 0], // u  ... #.# #.# #.# .## ...
    [0, 5, 5, 5, 2, 0], // v  ... #.# #.# #.# .#. ...
    [0, 5, 5, 7, 7, 0], // w  ... #.# #.# ### ### ...
    [0, 5, 2, 2, 5, 0], // x  ... #.# .#. .#. #.# ...
    [0, 5, 5, 6, 4, 3], // y  ... #.# #.# .## ..# ##.
    [0, 7, 4, 2, 7, 0], // z  ... ### ..# .#. ### ...
    [6, 2, 3, 2, 6, 0], // {  .## .#. ##. .#. .## ...
    [2, 2, 2, 2, 2, 0], // |  .#. .#. .#. .#. .#. ...
    [3, 2, 6, 2, 3, 0], // }  ##. .#. .## .#. ##. ...
    [0, 0, 6, 3, 0, 0], // ~  ... ... .## ##. ... ...
];

/// The small font's cell: a 3-pixel glyph and a column of space, 6 rows.
const SMALL_WIDTH: u32 = 4;
const SMALL_HEIGHT: u32 = 6;

/// The cell after the last glyph in both built-in fonts' 16 × 6 grids, filled with white for
/// background boxes.
const SOLID_CELL: u32 = 95;

/// Fills cell `index` (cells of `w` by `h`, `DEBUG_COLUMNS` to a row) with opaque white.
fn fill_cell(rgba: &mut [u8], tex_w: u32, (w, h): (u32, u32), index: u32) {
    let (gx, gy) = ((index % DEBUG_COLUMNS) * w, (index / DEBUG_COLUMNS) * h);
    for y in gy..gy + h {
        for x in gx..gx + w {
            rgba[((y * tex_w + x) * 4 + 3) as usize] = 255;
        }
    }
}

/// The solid cell's inner texels, one in from its edges, so a stretched box never samples a
/// neighbouring glyph.
fn solid_src(w: u32, h: u32) -> [u32; 4] {
    let (gx, gy) = (
        (SOLID_CELL % DEBUG_COLUMNS) * w,
        (SOLID_CELL / DEBUG_COLUMNS) * h,
    );
    [gx + 1, gy + 1, w - 2, h - 2]
}

/// The small font's texture: [`SMALL_GLYPHS`] 16 to a row, white ink, and the solid cell.
fn small_font_rgba() -> Vec<u8> {
    let (w, h) = (DEBUG_COLUMNS * SMALL_WIDTH, DEBUG_ROWS * SMALL_HEIGHT);
    let mut rgba = [255, 255, 255, 0].repeat((w * h) as usize);
    for (i, glyph) in SMALL_GLYPHS.iter().enumerate() {
        let (gx, gy) = (
            (i as u32 % DEBUG_COLUMNS) * SMALL_WIDTH,
            (i as u32 / DEBUG_COLUMNS) * SMALL_HEIGHT,
        );
        for (y, bits) in glyph.iter().enumerate() {
            for x in 0..3 {
                if bits >> x & 1 == 1 {
                    rgba[(((gy + y as u32) * w + gx + x) * 4 + 3) as usize] = 255;
                }
            }
        }
    }
    fill_cell(&mut rgba, w, (SMALL_WIDTH, SMALL_HEIGHT), SOLID_CELL);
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
        font.solid = Some(solid_src(DEBUG_GLYPH, DEBUG_GLYPH));
        font
    }

    /// The built-in 4×6 ASCII face (space to `~`: three pixels wide with a column of space,
    /// capitals five rows tall, descenders in the sixth), uploaded to `canvas`; white ink to
    /// tint. Lines are 7 pixels apart. Drawn for this engine, it is small enough for the HUD of a
    /// 480 × 270 canvas.
    pub fn small(canvas: &Canvas2d) -> Result<BitmapFont, String> {
        let texture = canvas.add_texture(
            DEBUG_COLUMNS * SMALL_WIDTH,
            DEBUG_ROWS * SMALL_HEIGHT,
            small_font_rgba(),
        )?;
        Ok(Self::small_layout(texture))
    }

    /// The small font's glyph map over `texture`.
    fn small_layout(texture: CanvasTexture) -> BitmapFont {
        let mut font = BitmapFont::new(texture, SMALL_WIDTH, SMALL_HEIGHT, DEBUG_COLUMNS);
        for (i, ch) in (DEBUG_FIRST..=DEBUG_LAST).enumerate() {
            font.map(ch as char, i as u32);
        }
        font.line_gap = 1;
        font.solid = Some(solid_src(SMALL_WIDTH, SMALL_HEIGHT));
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

    #[test]
    fn small_font_covers_printable_ascii_with_distinct_glyphs() {
        let font = BitmapFont::small_layout(CanvasTexture(0));
        let printable: String = (b' '..=b'~').map(char::from).collect();
        assert!(font.covers(&printable));
        assert_eq!(font.quads("~", 0, 0, [1.0; 4])[0].src, [56, 30, 4, 6]);
        // Every glyph but space has ink, in the left three columns only, and no two are alike.
        for (i, glyph) in SMALL_GLYPHS.iter().enumerate() {
            let ch = char::from(b' ' + i as u8);
            assert_eq!(glyph.iter().all(|&row| row == 0), ch == ' ', "{ch:?}");
            assert!(glyph.iter().all(|&row| row < 8), "{ch:?}");
            for (j, other) in SMALL_GLYPHS.iter().enumerate().skip(i + 1) {
                assert_ne!(glyph, other, "{ch:?} and {:?}", char::from(b' ' + j as u8));
            }
        }
        let canvas = Canvas2d::default();
        let font = BitmapFont::small(&canvas).unwrap();
        assert_eq!(canvas.texture_size(font.texture), Some((64, 36)));
        assert_eq!(font.size("Ab\ncd"), [8, 13]);
    }

    #[test]
    fn styles_add_their_quads() {
        let font = BitmapFont::small_layout(CanvasTexture(0));
        let white = [1.0; 4];
        let black = [0.0, 0.0, 0.0, 1.0];
        let n = |style: TextStyle| font.styled_quads("HP 10", 3, 4, &style).len();
        assert_eq!(n(TextStyle::new(white)), 5);
        assert_eq!(n(TextStyle::new(white).shadowed(black)), 10);
        assert_eq!(n(TextStyle::new(white).outlined(black)), 45);
        assert_eq!(n(TextStyle::new(white).outlined(black).boxed(black, 2)), 46);
        // The plain style is `quads`.
        assert_eq!(
            font.styled_quads("HP", 3, 4, &TextStyle::new(white)),
            font.quads("HP", 3, 4, white)
        );
        // The box covers the text, the outline and the padding.
        let quads = font.styled_quads(
            "HP",
            3,
            4,
            &TextStyle::new(white).outlined(black).boxed(black, 2),
        );
        let bg = quads[0];
        assert_eq!((bg.dst, bg.size), ([0, 1], [14, 12]));
        assert_eq!(bg.src, font.solid.unwrap());
        // The glyphs come last, on top, in the text colour.
        assert!(quads[quads.len() - 2..].iter().all(|q| q.tint == white));
        // A font with no solid cell draws no box.
        let mut bare = font.clone();
        bare.solid = None;
        assert_eq!(
            bare.styled_quads("HP", 0, 0, &TextStyle::new(white).boxed(black, 2))
                .len(),
            2
        );
    }

    /// Draws `quads` (unscaled glyphs, or stretched solid boxes) over a `w` by `h` image of
    /// `' '`, with `'#'` for white ink and `'o'` for any other colour.
    fn rasterise(rgba: &[u8], tex_w: u32, quads: &[CanvasQuad], w: usize, h: usize) -> Vec<String> {
        let mut image = vec![vec![' '; w]; h];
        for q in quads {
            let [sx, sy, sw, sh] = q.src;
            let ink = if q.tint == [1.0; 4] { '#' } else { 'o' };
            for y in 0..q.size[1] {
                for x in 0..q.size[0] {
                    let (tx, ty) = (sx + x * sw / q.size[0], sy + y * sh / q.size[1]);
                    let (px, py) = (q.dst[0] + x as i32, q.dst[1] + y as i32);
                    let lit = rgba[((ty * tex_w + tx) * 4 + 3) as usize] == 255;
                    if lit && (0..w as i32).contains(&px) && (0..h as i32).contains(&py) {
                        image[py as usize][px as usize] = ink;
                    }
                }
            }
        }
        image
            .into_iter()
            .map(|row| row.into_iter().collect())
            .collect()
    }

    #[test]
    fn an_outlined_string_matches_its_golden() {
        let font = BitmapFont::small_layout(CanvasTexture(0));
        let style = TextStyle::new([1.0; 4]).outlined([0.0, 0.0, 0.0, 1.0]);
        let quads = font.styled_quads("Hi!", 1, 1, &style);
        let image = rasterise(&small_font_rgba(), 64, &quads, 13, 8);
        // H's glyph is x 1 to 3, the i's x 6 and the !'s x 10, in four-wide cells. The outline
        // fills the gap in the i, and a column of ground shows between the i and the !.
        let golden = [
            "oooooooo ooo ",
            "o#o#oo#o o#o ",
            "o#o#oooo o#o ",
            "o###oo#o o#o ",
            "o#o#oo#o ooo ",
            "o#o#oo#o o#o ",
            "oooooooo ooo ",
            "             ",
        ];
        assert_eq!(image, golden, "\n{}", image.join("\n"));
    }
}
