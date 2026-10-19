//! Drawing on the pixel canvas: images coloured with a four-colour palette, the font, text
//! boxes and solid rectangles.

use std::collections::HashMap;

use euc_asset_pipeline::{Content, Pixels};
use euc_renderer::{BitmapFont, Canvas2d, CanvasFrame, CanvasQuad, CanvasTexture};

use crate::pack::{paths, FontMap};

/// The screen's size in pixels.
pub const SCREEN_W: u32 = 160;
pub const SCREEN_H: u32 = 144;
/// The widescreen view's width: 16:9 at the same height.
pub const WIDE_W: u32 = 256;

/// Four colours, lightest first, as 8-bit sRGB.
pub type Palette = [[u8; 3]; 4];

/// The shade (0 lightest to 3 darkest) of a pack pixel, which uses four greys.
pub fn shade(rgba: &[u8]) -> usize {
    let l = (u32::from(rgba[0]) + u32::from(rgba[1]) + u32::from(rgba[2])) / 3;
    match l {
        212.. => 0,
        128.. => 1,
        43.. => 2,
        _ => 3,
    }
}

/// Recolours grey pixels with `palette`; with `transparent`, the lightest shade is clear (as
/// sprites draw).
pub fn recolour(rgba: &[u8], palette: &Palette, transparent: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    for px in rgba.as_chunks::<4>().0 {
        let s = shade(px);
        let c = palette[s];
        let a = if (transparent && s == 0) || px[3] < 128 {
            0
        } else {
            255
        };
        out.extend_from_slice(&[c[0], c[1], c[2], a]);
    }
    out
}

/// sRGB 8-bit to the canvas's linear tint.
pub fn linear(c: [u8; 3]) -> [f32; 4] {
    let f = |v: u8| {
        let s = f32::from(v) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    [f(c[0]), f(c[1]), f(c[2]), 1.0]
}

/// A texture on the canvas and its size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tex {
    pub id: CanvasTexture,
    pub w: u32,
    pub h: u32,
}

/// Images from the pack, recoloured, uploaded once per palette.
pub struct Textures {
    canvas: Canvas2d,
    cache: HashMap<(String, Palette, bool), Tex>,
    decoded: HashMap<String, (u32, u32, Vec<u8>)>,
    white: Tex,
}

impl Textures {
    pub fn new(canvas: Canvas2d) -> Result<Self, String> {
        let white = canvas.add_texture(1, 1, vec![255; 4])?;
        Ok(Self {
            canvas,
            cache: HashMap::new(),
            decoded: HashMap::new(),
            white: Tex {
                id: white,
                w: 1,
                h: 1,
            },
        })
    }

    pub fn canvas(&self) -> &Canvas2d {
        &self.canvas
    }

    /// One white texel, for solid rectangles.
    pub fn white(&self) -> Tex {
        self.white
    }

    /// The image at `path`, recoloured with `palette`.
    pub fn get(
        &mut self,
        content: &Content,
        path: &str,
        palette: &Palette,
        transparent: bool,
    ) -> Result<Tex, String> {
        let key = (path.to_string(), *palette, transparent);
        if let Some(t) = self.cache.get(&key) {
            return Ok(*t);
        }
        if !self.decoded.contains_key(path) {
            let img = content.texture(path).map_err(|e| format!("{path}: {e}"))?;
            let rgba = match img.pixels {
                Pixels::Rgba8(px) => px,
                Pixels::RgbaF32(_) => return Err(format!("{path}: expected an 8-bit image")),
            };
            self.decoded
                .insert(path.to_string(), (img.width, img.height, rgba));
        }
        let (w, h, rgba) = &self.decoded[path];
        let id = self
            .canvas
            .add_texture(*w, *h, recolour(rgba, palette, transparent))?;
        let tex = Tex { id, w: *w, h: *h };
        self.cache.insert(key, tex);
        Ok(tex)
    }
}

/// The font and the screen's palette, for drawing text and boxes.
pub struct Ink {
    pub font: BitmapFont,
    pub palette: Palette,
    white: Tex,
}

impl Ink {
    /// The font in `palette`: glyphs in the darkest colour, clear behind.
    pub fn new(
        textures: &mut Textures,
        content: &Content,
        map: &FontMap,
        palette: &Palette,
    ) -> Result<Self, String> {
        let tex = textures.get(content, paths::FONT_IMAGE, palette, true)?;
        let mut font = BitmapFont::new(tex.id, 8, 8, 16);
        for (c, code) in &map.glyphs {
            font.map(*c, *code);
        }
        Ok(Self {
            font,
            palette: *palette,
            white: textures.white(),
        })
    }

    /// Draws glyph `code` at tile column `col`, row `row`.
    pub fn tile(&self, frame: &mut CanvasFrame, code: u32, col: i32, row: i32) {
        let src = [(code % 16) * 8, (code / 16) * 8, 8, 8];
        frame.push(CanvasQuad::new(self.font.texture, src, [col * 8, row * 8]));
    }

    /// Text with its first glyph at tile `col`, `row`.
    pub fn text(&self, frame: &mut CanvasFrame, text: &str, col: i32, row: i32) {
        self.text_px(frame, text, col * 8, row * 8);
    }

    pub fn text_px(&self, frame: &mut CanvasFrame, text: &str, x: i32, y: i32) {
        frame.quads.extend(self.font.quads(text, x, y, [1.0; 4]));
    }

    /// A solid rectangle in shade `s` of the palette.
    pub fn rect(&self, frame: &mut CanvasFrame, x: i32, y: i32, w: u32, h: u32, s: usize) {
        self.rect_rgb(frame, x, y, w, h, self.palette[s.min(3)]);
    }

    pub fn rect_rgb(&self, frame: &mut CanvasFrame, x: i32, y: i32, w: u32, h: u32, rgb: [u8; 3]) {
        frame.push(
            CanvasQuad::new(self.white.id, [0, 0, 1, 1], [x, y])
                .sized([w, h])
                .tinted(linear(rgb)),
        );
    }

    /// A text box frame from tile (`c0`, `r0`) to (`c1`, `r1`) inclusive, filled with the
    /// lightest colour.
    pub fn frame_box(&self, frame: &mut CanvasFrame, c0: i32, r0: i32, c1: i32, r1: i32) {
        self.rect(
            frame,
            c0 * 8,
            r0 * 8,
            ((c1 - c0 + 1) * 8) as u32,
            ((r1 - r0 + 1) * 8) as u32,
            0,
        );
        self.tile(frame, 0x79, c0, r0);
        self.tile(frame, 0x7b, c1, r0);
        self.tile(frame, 0x7d, c0, r1);
        self.tile(frame, 0x7e, c1, r1);
        for c in c0 + 1..c1 {
            self.tile(frame, 0x7a, c, r0);
            self.tile(frame, 0x7a, c, r1);
        }
        for r in r0 + 1..r1 {
            self.tile(frame, 0x7c, c0, r);
            self.tile(frame, 0x7c, c1, r);
        }
    }

    /// The menu cursor (▶) at tile `col`, `row`.
    pub fn cursor(&self, frame: &mut CanvasFrame, col: i32, row: i32) {
        self.tile(frame, 0xed, col, row);
    }

    /// The "more" marker (▼).
    pub fn more(&self, frame: &mut CanvasFrame, col: i32, row: i32) {
        self.tile(frame, 0xee, col, row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greys_map_to_the_palette_and_the_lightest_can_be_clear() {
        let pal: Palette = [[1, 1, 1], [2, 2, 2], [3, 3, 3], [4, 4, 4]];
        let px = [
            255, 255, 255, 255, 170, 170, 170, 255, 85, 85, 85, 255, 0, 0, 0, 255,
        ];
        assert_eq!(
            recolour(&px, &pal, false),
            [1, 1, 1, 255, 2, 2, 2, 255, 3, 3, 3, 255, 4, 4, 4, 255]
        );
        assert_eq!(recolour(&px, &pal, true)[3], 0);
        assert_eq!(linear([255, 255, 255]), [1.0; 4]);
    }
}
