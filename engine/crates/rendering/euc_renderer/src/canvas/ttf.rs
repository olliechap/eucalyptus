//! TrueType and OpenType text for the canvas: a font file shaped and rasterised by swash, its
//! glyphs packed on demand into canvas textures the canvas uploads, and drawn as tinted quads
//! with [`TextStyle`]'s outline, shadow and box.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use swash::scale::{Render, ScaleContext, Source};
use swash::shape::ShapeContext;
use swash::zeno::Format;
use swash::FontRef;

use super::{Canvas2d, CanvasFrame, CanvasQuad, CanvasTexture, TextEffect, TextStyle};

/// Side of each glyph page, in texels.
pub const FONT_PAGE_SIZE: u32 = 1024;
/// Empty texels around each glyph in its page.
const PAD: u32 = 1;
/// Smallest and largest size a glyph is drawn at, in pixels.
const MIN_PX: f32 = 4.0;
const MAX_PX: f32 = 256.0;

/// A glyph in a page: where, and how it sits on the pen.
#[derive(Clone, Copy, Debug)]
struct Glyph {
    page: usize,
    rect: [u32; 4],
    left: i32,
    top: i32,
}

/// A page and its shelf packer.
struct Page {
    texture: CanvasTexture,
    rgba: Vec<u8>,
    /// The shelf being filled: its top, height and next x.
    shelf_y: u32,
    shelf_h: u32,
    x: u32,
    dirty: bool,
}

impl Page {
    fn new(canvas: &Canvas2d) -> Result<Self, String> {
        let rgba = vec![0u8; (FONT_PAGE_SIZE * FONT_PAGE_SIZE * 4) as usize];
        let texture = canvas.add_texture(FONT_PAGE_SIZE, FONT_PAGE_SIZE, rgba.clone())?;
        Ok(Self {
            texture,
            rgba,
            shelf_y: 0,
            shelf_h: 0,
            x: 0,
            dirty: false,
        })
    }

    /// Room for a `w` by `h` glyph (with padding), or `None` when the page is full.
    fn place(&mut self, w: u32, h: u32) -> Option<[u32; 2]> {
        let (pw, ph) = (w + 2 * PAD, h + 2 * PAD);
        if pw > FONT_PAGE_SIZE || ph > FONT_PAGE_SIZE {
            return None;
        }
        if self.x + pw > FONT_PAGE_SIZE {
            self.shelf_y += self.shelf_h;
            self.shelf_h = 0;
            self.x = 0;
        }
        if self.shelf_y + ph > FONT_PAGE_SIZE {
            return None;
        }
        let at = [self.x + PAD, self.shelf_y + PAD];
        self.x += pw;
        self.shelf_h = self.shelf_h.max(ph);
        Some(at)
    }
}

struct State {
    data: Arc<Vec<u8>>,
    offset: u32,
    key: swash::CacheKey,
    scale: ScaleContext,
    shape: ShapeContext,
    pages: Vec<Page>,
    /// By glyph id and size in 1/64 px; `None` is a glyph with no ink (a space).
    glyphs: HashMap<(u16, u32), Option<Glyph>>,
}

impl State {
    fn font(&self) -> FontRef<'_> {
        FontRef {
            data: &self.data,
            offset: self.offset,
            key: self.key,
        }
    }
}

/// A font file the canvas draws text with ([`Canvas2d::add_font`], [`CanvasFrame::text`]).
/// Glyphs are rasterised the first time a size needs them, into 1024 × 1024 canvas textures
/// kept by the canvas (so they survive a device loss like any canvas texture). Clones share
/// the font and its glyphs.
#[derive(Clone)]
pub struct CanvasFont {
    canvas: Canvas2d,
    state: Arc<Mutex<State>>,
}

impl std::fmt::Debug for CanvasFont {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CanvasFont")
            .field("pages", &self.pages())
            .finish()
    }
}

/// A line's metrics at a size, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontMetrics {
    /// From the top of a line to its baseline.
    pub ascent: f32,
    /// From the baseline to the bottom of a line.
    pub descent: f32,
    /// From one line's top to the next's.
    pub line_height: f32,
}

impl Canvas2d {
    /// Adds a TrueType or OpenType font (a `.ttf` or `.otf` file's bytes; the first face of a
    /// collection) for [`CanvasFrame::text`].
    pub fn add_font(&self, bytes: Vec<u8>) -> Result<CanvasFont, String> {
        let font = FontRef::from_index(&bytes, 0).ok_or("not a TrueType or OpenType font")?;
        let (offset, key) = (font.offset, font.key);
        if font.charmap().map('a') == 0 && font.charmap().map('0') == 0 {
            return Err("the font maps neither 'a' nor '0'".into());
        }
        Ok(CanvasFont {
            canvas: self.clone(),
            state: Arc::new(Mutex::new(State {
                data: Arc::new(bytes),
                offset,
                key,
                scale: ScaleContext::new(),
                shape: ShapeContext::new(),
                pages: Vec::new(),
                glyphs: HashMap::new(),
            })),
        })
    }
}

/// One placed glyph: its page and rectangle, and its top-left on the canvas.
#[derive(Clone, Copy, Debug)]
struct Placed {
    texture: CanvasTexture,
    rect: [u32; 4],
    at: [i32; 2],
}

impl CanvasFont {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The glyph pages made so far.
    pub fn pages(&self) -> usize {
        self.lock().pages.len()
    }

    /// The font's line metrics at `size_px`.
    pub fn metrics(&self, size_px: f32) -> FontMetrics {
        let size = clamp_size(size_px);
        let state = self.lock();
        let m = state.font().metrics(&[]).scale(size);
        FontMetrics {
            ascent: m.ascent,
            descent: m.descent,
            line_height: (m.ascent + m.descent + m.leading).max(size),
        }
    }

    /// The width of the widest line of `text` and the height of all its lines, in pixels, at
    /// `size_px`, without a style's outline or shadow.
    pub fn measure(&self, text: &str, size_px: f32) -> [f32; 2] {
        let m = self.metrics(size_px);
        let mut state = self.lock();
        let lines: Vec<&str> = text.split('\n').collect();
        let width = lines
            .iter()
            .map(|line| shape(&mut state, line, clamp_size(size_px)).1)
            .fold(0.0, f32::max);
        [
            width,
            m.line_height * (lines.len() as f32 - 1.0) + m.ascent + m.descent,
        ]
    }

    /// Lays `text` out with its first line's top at `top_left`, rasterising and packing new
    /// glyphs; the pages they changed are handed to the canvas to upload.
    fn place(&self, text: &str, top_left: [f32; 2], size_px: f32) -> Vec<Placed> {
        let size = clamp_size(size_px);
        let m = self.metrics(size);
        let mut state = self.lock();
        let mut out = Vec::new();
        for (row, line) in text.split('\n').enumerate() {
            let baseline = top_left[1] + m.ascent + m.line_height * row as f32;
            let (pen, _) = shape(&mut state, line, size);
            for (id, x, y) in pen {
                let Some(glyph) = glyph(&mut state, &self.canvas, id, size) else {
                    continue;
                };
                let gx = (top_left[0] + x).round() as i32 + glyph.left;
                let gy = (baseline + y).round() as i32 - glyph.top;
                out.push(Placed {
                    texture: state.pages[glyph.page].texture,
                    rect: glyph.rect,
                    at: [gx, gy],
                });
            }
        }
        for page in state.pages.iter_mut().filter(|p| p.dirty) {
            page.dirty = false;
            let _ = self.canvas.update_texture(
                page.texture,
                FONT_PAGE_SIZE,
                FONT_PAGE_SIZE,
                page.rgba.clone(),
            );
        }
        out
    }

    /// Quads for `text` in `style` with its first line's top-left at `top_left`, at
    /// `size_px`: the box, then the outline or shadow, then the glyphs. The outline and shadow
    /// reach `max(1, round(size_px / 16))` pixels.
    pub fn styled_quads(
        &self,
        text: &str,
        top_left: [f32; 2],
        size_px: f32,
        style: &TextStyle,
    ) -> Vec<CanvasQuad> {
        let placed = self.place(text, top_left, size_px);
        let glyphs: Vec<CanvasQuad> = placed
            .iter()
            .map(|p| CanvasQuad::new(p.texture, p.rect, p.at).tinted(style.tint))
            .collect();
        let reach = (size_px / 16.0).round().max(1.0) as i32;
        let mut offsets = Vec::new();
        match style.effect {
            TextEffect::None => {}
            TextEffect::Shadow(_) => offsets.push((reach, reach)),
            TextEffect::Outline(_) => {
                for dy in -reach..=reach {
                    for dx in -reach..=reach {
                        // A round outline: offsets within the circle of the reach.
                        if (dx, dy) != (0, 0) && dx * dx + dy * dy <= reach * reach + reach {
                            offsets.push((dx, dy));
                        }
                    }
                }
            }
        }
        let mut out = Vec::with_capacity(glyphs.len() * (offsets.len() + 1) + 1);
        if let Some(bg) = style.background {
            let solid = self.solid();
            if let Some((texture, rect)) = solid {
                let [w, h] = self.measure(text, size_px);
                let (l, t, r, b) = match style.effect {
                    TextEffect::None => (0, 0, 0, 0),
                    TextEffect::Outline(_) => (reach, reach, reach, reach),
                    TextEffect::Shadow(_) => (0, 0, reach, reach),
                };
                let pad = bg.padding as i32;
                let x = top_left[0].round() as i32 - l - pad;
                let y = top_left[1].round() as i32 - t - pad;
                let size = [
                    (w.ceil() as i32 + l + r + 2 * pad).max(0) as u32,
                    (h.ceil() as i32 + t + b + 2 * pad).max(0) as u32,
                ];
                out.push(
                    CanvasQuad::new(texture, rect, [x, y])
                        .sized(size)
                        .tinted(bg.colour),
                );
            }
        }
        if let TextEffect::Outline(colour) | TextEffect::Shadow(colour) = style.effect {
            for &(dx, dy) in &offsets {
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

    /// A 1 × 1 rectangle of solid white in the first page, for boxes: page 0's top-left
    /// texel, which is reserved when the page is made.
    fn solid(&self) -> Option<(CanvasTexture, [u32; 4])> {
        let mut state = self.lock();
        if state.pages.is_empty() {
            new_page(&mut state, &self.canvas)?;
        }
        let page = &state.pages[0];
        Some((page.texture, [0, 0, 1, 1]))
    }
}

impl CanvasFrame {
    /// Draws `text` with `font` at `size_px` canvas pixels, its first line's top-left at
    /// `top_left`, in `style` (outline, shadow, box); `\n` starts a new line.
    pub fn text(
        &mut self,
        font: &CanvasFont,
        text: &str,
        top_left: [f32; 2],
        size_px: f32,
        style: &TextStyle,
    ) {
        self.quads
            .extend(font.styled_quads(text, top_left, size_px, style));
    }
}

fn clamp_size(size_px: f32) -> f32 {
    if size_px.is_finite() {
        size_px.clamp(MIN_PX, MAX_PX)
    } else {
        16.0
    }
}

/// Shapes one line: each glyph's id and pen offset from the line's start (x right, y down),
/// and the line's advance.
fn shape(state: &mut State, line: &str, size: f32) -> (Vec<(u16, f32, f32)>, f32) {
    let State {
        data,
        offset,
        key,
        shape,
        ..
    } = state;
    let font = FontRef {
        data,
        offset: *offset,
        key: *key,
    };
    let mut shaper = shape.builder(font).size(size).build();
    shaper.add_str(line);
    let mut pen = 0.0;
    let mut glyphs = Vec::new();
    shaper.shape_with(|cluster| {
        for g in cluster.glyphs {
            glyphs.push((g.id, pen + g.x, -g.y));
            pen += g.advance;
        }
    });
    (glyphs, pen)
}

/// A new page, with its top-left texel solid white for boxes.
fn new_page<'a>(state: &'a mut State, canvas: &Canvas2d) -> Option<&'a mut Page> {
    let mut page = Page::new(canvas).ok()?;
    page.rgba[..4].copy_from_slice(&[255; 4]);
    // The solid texel and its padding.
    page.x = 1 + PAD;
    page.shelf_h = 1 + PAD;
    page.dirty = true;
    state.pages.push(page);
    state.pages.last_mut()
}

/// The glyph `id` at `size`, rasterised and packed the first time.
fn glyph(state: &mut State, canvas: &Canvas2d, id: u16, size: f32) -> Option<Glyph> {
    let key = (id, (size * 64.0).round() as u32);
    if let Some(known) = state.glyphs.get(&key) {
        return *known;
    }
    let image = {
        let State {
            data,
            offset,
            key: cache,
            scale,
            ..
        } = &mut *state;
        let font = FontRef {
            data,
            offset: *offset,
            key: *cache,
        };
        let mut scaler = scale.builder(font).size(size).hint(true).build();
        Render::new(&[Source::Outline])
            .format(Format::Alpha)
            .render(&mut scaler, id)
    };
    let placed = image.and_then(|image| {
        let (w, h) = (image.placement.width, image.placement.height);
        if w == 0 || h == 0 || image.data.len() < (w * h) as usize {
            return None;
        }
        let mut at = state.pages.last_mut().and_then(|p| p.place(w, h));
        if at.is_none() {
            at = new_page(state, canvas)?.place(w, h);
        }
        let [x, y] = at?;
        let index = state.pages.len() - 1;
        let page = &mut state.pages[index];
        for row in 0..h {
            for col in 0..w {
                let coverage = image.data[(row * w + col) as usize];
                let o = (((y + row) * FONT_PAGE_SIZE + x + col) * 4) as usize;
                page.rgba[o..o + 4].copy_from_slice(&[255, 255, 255, coverage]);
            }
        }
        page.dirty = true;
        Some(Glyph {
            page: index,
            rect: [x, y, w, h],
            left: image.placement.left,
            top: image.placement.top,
        })
    });
    state.glyphs.insert(key, placed);
    placed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font_bytes() -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../content/fonts/Ubuntu-Light.ttf");
        std::fs::read(path).expect("the engine's UI font")
    }

    #[test]
    fn text_is_shaped_packed_and_measured() {
        let canvas = Canvas2d::default();
        let font = canvas.add_font(font_bytes()).unwrap();
        assert!(canvas.add_font(vec![1, 2, 3]).is_err());
        let small = font.measure("Hello", 24.0);
        let big = font.measure("Hello", 48.0);
        assert!(small[0] > 30.0 && small[0] < 90.0, "{small:?}");
        assert!((big[0] / small[0] - 2.0).abs() < 0.15, "{small:?} {big:?}");
        let style = TextStyle::new([1.0; 4]);
        let quads = font.styled_quads("Hello", [10.0, 20.0], 24.0, &style);
        // Five inked glyphs, left to right, on one baseline band.
        assert_eq!(quads.len(), 5);
        assert!(quads.windows(2).all(|q| q[0].dst[0] < q[1].dst[0]));
        assert!(quads.iter().all(|q| q.dst[1] >= 18 && q.dst[1] < 40));
        // A space has no ink; the same glyphs again add nothing to the page.
        assert_eq!(font.styled_quads("a b", [0.0; 2], 24.0, &style).len(), 2);
        let glyphs = font.lock().glyphs.len();
        font.styled_quads("Hello", [0.0; 2], 24.0, &style);
        assert_eq!(font.lock().glyphs.len(), glyphs);
        assert_eq!(font.pages(), 1);
        // Two lines are one line height apart.
        let two = font.styled_quads("H\nH", [0.0; 2], 24.0, &style);
        let line = font.metrics(24.0).line_height;
        assert!(((two[1].dst[1] - two[0].dst[1]) as f32 - line).abs() <= 1.0);
    }

    #[test]
    fn outlines_and_shadows_scale_with_the_size_and_boxes_cover_the_text() {
        let canvas = Canvas2d::default();
        let font = canvas.add_font(font_bytes()).unwrap();
        let outlined = TextStyle::new([1.0; 4]).outlined([0.0, 0.0, 0.0, 1.0]);
        let at24 = font.styled_quads("Hi", [0.0; 2], 24.0, &outlined);
        let at48 = font.styled_quads("Hi", [0.0; 2], 48.0, &outlined);
        // 24 px reaches 2 pixels: more offsets than the 1-pixel ring of eight.
        assert!(at24.len() > 2 * 9, "{}", at24.len());
        assert!(at48.len() > at24.len());
        // The glyphs come last, untinted by the outline colour.
        assert_eq!(at24.last().unwrap().tint, [1.0; 4]);
        let shadowed = TextStyle::new([1.0; 4]).shadowed([0.0, 0.0, 0.0, 0.5]);
        assert_eq!(font.styled_quads("Hi", [0.0; 2], 24.0, &shadowed).len(), 4);
        let boxed = TextStyle::new([1.0; 4]).boxed([0.0, 0.0, 0.0, 0.6], 3);
        let quads = font.styled_quads("Hi", [10.0, 10.0], 24.0, &boxed);
        let bg = quads[0];
        assert_eq!(bg.src, [0, 0, 1, 1]);
        assert_eq!(bg.dst, [7, 7]);
        for q in &quads[1..] {
            assert!(
                q.dst[0] >= bg.dst[0]
                    && q.dst[0] + q.size[0] as i32 <= bg.dst[0] + bg.size[0] as i32
            );
        }
    }
}
