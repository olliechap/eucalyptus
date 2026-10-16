//! Text: font loading with a fallback chain, shaping and glyph rasterisation through swash
//! (wrapped here and nowhere else), greedy word wrap, and a glyph atlas.
//!
//! Glyphs are hinted alpha bitmaps rasterised at the drawn pixel size. Distance-field glyphs
//! (`ui.msdf.min_px`), BiDi and complex-script line breaking are not built yet.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::rc::Rc;

use swash::scale::{Render, ScaleContext, Source};
use swash::shape::ShapeContext;
use swash::text::cluster::Whitespace;
use swash::zeno::Format;
use swash::{CacheKey, FontRef};

use crate::style::TextAlign;
use crate::UiError;

/// A loaded font, in fallback order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FontId(pub u16);

struct Font {
    name: String,
    data: Vec<u8>,
    offset: u32,
    key: CacheKey,
}

impl Font {
    fn as_ref(&self) -> FontRef<'_> {
        FontRef {
            data: &self.data,
            offset: self.offset,
            key: self.key,
        }
    }
}

/// One glyph placed on a line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedGlyph {
    pub font: FontId,
    pub id: u16,
    /// Pen position from the line's left edge, in pixels.
    pub x: f32,
    /// Offset from the baseline, pixels, y down.
    pub dy: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextLine {
    pub glyphs: Vec<PlacedGlyph>,
    /// Width without trailing spaces.
    pub width: f32,
    /// Offset of the line's left edge for the alignment, within the layout width.
    pub offset: f32,
    /// Baseline, from the top of the layout.
    pub baseline: f32,
}

/// Shaped, wrapped text.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLayout {
    pub lines: Vec<TextLine>,
    /// Widest line.
    pub width: f32,
    pub height: f32,
    pub size_px: f32,
}

/// Where a glyph sits in the atlas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AtlasGlyph {
    pub page: u16,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    /// Offset of the bitmap's left edge from the pen.
    pub left: i32,
    /// Offset of the bitmap's top edge above the baseline.
    pub top: i32,
}

/// One R8 coverage page.
#[derive(Clone, Debug)]
pub struct AtlasPage {
    pub size: u32,
    pub pixels: Vec<u8>,
    shelves: Vec<(u32, u32, u32)>,
    revision: u64,
}

impl AtlasPage {
    fn new(size: u32) -> Self {
        Self {
            size,
            pixels: vec![0; (size * size) as usize],
            shelves: Vec::new(),
            revision: 0,
        }
    }

    /// The atlas revision at which this page's pixels last changed. A renderer uploads the
    /// page again when it moves.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Finds room for a `w` by `h` box with a one-texel border.
    fn alloc(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        let (w, h) = (w + 1, h + 1);
        for shelf in &mut self.shelves {
            let (y, height, x) = *shelf;
            if h <= height && x + w <= self.size {
                shelf.2 += w;
                return Some((x, y));
            }
        }
        let y = self.shelves.last().map(|(y, h, _)| y + h).unwrap_or(0);
        if y + h > self.size || w > self.size {
            return None;
        }
        self.shelves.push((y, h, w));
        Some((0, y))
    }

    /// Coverage at a texel; outside the page reads 0.
    pub fn coverage(&self, x: u32, y: u32) -> u8 {
        if x >= self.size || y >= self.size {
            return 0;
        }
        self.pixels[(y * self.size + x) as usize]
    }
}

/// Glyph bitmaps for every size drawn.
#[derive(Clone, Debug, Default)]
pub struct GlyphAtlas {
    pages: Vec<AtlasPage>,
    glyphs: HashMap<(FontId, u16, u32), Option<AtlasGlyph>>,
    /// Bumps whenever the atlas is cleared, so cached draw lists know their UVs are stale.
    generation: u64,
    /// Bumps whenever pixels change, so a renderer knows to upload.
    revision: u64,
}

/// Atlas page edge in texels.
pub const ATLAS_PAGE: u32 = 1024;
/// Pages kept before the atlas is cleared and refilled.
const ATLAS_PAGES: usize = 4;

impl GlyphAtlas {
    pub fn pages(&self) -> &[AtlasPage] {
        &self.pages
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn insert(&mut self, w: u32, h: u32, data: &[u8]) -> Option<(u16, u32, u32)> {
        let mut spot = None;
        for (i, page) in self.pages.iter_mut().enumerate() {
            if let Some((x, y)) = page.alloc(w, h) {
                spot = Some((i, x, y));
                break;
            }
        }
        if spot.is_none() {
            if self.pages.len() >= ATLAS_PAGES {
                self.pages.clear();
                self.glyphs.clear();
                self.generation += 1;
            }
            let mut page = AtlasPage::new(ATLAS_PAGE);
            let (x, y) = page.alloc(w, h)?;
            self.pages.push(page);
            spot = Some((self.pages.len() - 1, x, y));
        }
        let (i, x, y) = spot?;
        let page = &mut self.pages[i];
        for row in 0..h {
            let src = &data[(row * w) as usize..((row + 1) * w) as usize];
            let at = ((y + row) * page.size + x) as usize;
            page.pixels[at..at + w as usize].copy_from_slice(src);
        }
        self.revision += 1;
        page.revision = self.revision;
        Some((i as u16, x, y))
    }
}

type LayoutKey = (String, u32, Option<u32>, u8);

/// Fonts, shaping, the layout cache and the glyph atlas.
pub struct TextSystem {
    fonts: Vec<Font>,
    shape: ShapeContext,
    scale: ScaleContext,
    layouts: HashMap<LayoutKey, Rc<TextLayout>>,
    atlas: GlyphAtlas,
    missing: BTreeSet<char>,
    shaped: u64,
}

/// Layouts kept before the cache is emptied.
const LAYOUT_CACHE: usize = 4096;

impl Default for TextSystem {
    fn default() -> Self {
        Self::new()
    }
}

struct Item {
    advance: f32,
    glyphs: Vec<(FontId, u16, f32, f32, f32)>,
    space: bool,
    newline: bool,
}

impl TextSystem {
    /// No fonts: text measures with fixed metrics and draws nothing.
    pub fn new() -> Self {
        Self {
            fonts: Vec::new(),
            shape: ShapeContext::new(),
            scale: ScaleContext::new(),
            layouts: HashMap::new(),
            atlas: GlyphAtlas::default(),
            missing: BTreeSet::new(),
            shaped: 0,
        }
    }

    /// Adds a font to the end of the fallback chain.
    pub fn add_font(&mut self, name: impl Into<String>, data: Vec<u8>) -> Result<FontId, UiError> {
        let name = name.into();
        let font = FontRef::from_index(&data, 0)
            .ok_or_else(|| UiError::Font(format!("{name}: not a font file")))?;
        let (offset, key) = (font.offset, font.key);
        if self.fonts.len() >= usize::from(u16::MAX) {
            return Err(UiError::Font("too many fonts".into()));
        }
        self.fonts.push(Font {
            name,
            data,
            offset,
            key,
        });
        self.layouts.clear();
        Ok(FontId(self.fonts.len() as u16 - 1))
    }

    /// Reads a TTF or OTF file.
    pub fn load_font(&mut self, path: &Path) -> Result<FontId, UiError> {
        let data = std::fs::read(path)
            .map_err(|err| UiError::Font(format!("{}: {err}", path.display())))?;
        self.add_font(path.display().to_string(), data)
    }

    pub fn font_names(&self) -> Vec<&str> {
        self.fonts.iter().map(|f| f.name.as_str()).collect()
    }

    pub fn has_fonts(&self) -> bool {
        !self.fonts.is_empty()
    }

    pub fn atlas(&self) -> &GlyphAtlas {
        &self.atlas
    }

    /// Characters no font in the chain has, seen since the last call.
    pub fn take_missing(&mut self) -> Vec<char> {
        std::mem::take(&mut self.missing).into_iter().collect()
    }

    /// Strings shaped so far (cache misses). Tests use it to see the cache work.
    pub fn shaped_count(&self) -> u64 {
        self.shaped
    }

    /// Ascent, descent and line gap at a size. Without fonts: 0.8, 0.2 and 0.2 of the size.
    pub fn metrics(&self, size_px: f32) -> (f32, f32, f32) {
        match self.fonts.first() {
            Some(font) => {
                let m = font.as_ref().metrics(&[]).scale(size_px);
                (m.ascent.abs(), m.descent.abs(), m.leading.abs())
            }
            None => (size_px * 0.8, size_px * 0.2, size_px * 0.2),
        }
    }

    pub fn line_height(&self, size_px: f32) -> f32 {
        let (a, d, l) = self.metrics(size_px);
        (a + d + l).ceil()
    }

    /// Shapes and wraps `text`. `max_width` wraps at spaces (or inside a word too long for a
    /// line); `align` places each line within `max_width`. Results are cached.
    pub fn layout(
        &mut self,
        text: &str,
        size_px: f32,
        max_width: Option<f32>,
        align: TextAlign,
    ) -> Rc<TextLayout> {
        let size_px = if size_px.is_finite() {
            size_px.max(1.0)
        } else {
            16.0
        };
        let max_width = max_width.filter(|w| w.is_finite() && *w > 0.0);
        let key = (
            text.to_string(),
            size_px.to_bits(),
            max_width.map(f32::to_bits),
            align as u8,
        );
        if let Some(hit) = self.layouts.get(&key) {
            return Rc::clone(hit);
        }
        self.shaped += 1;
        let items = self.shape_items(text, size_px);
        let layout = Rc::new(self.wrap(items, size_px, max_width, align));
        if self.layouts.len() >= LAYOUT_CACHE {
            self.layouts.clear();
        }
        self.layouts.insert(key, Rc::clone(&layout));
        layout
    }

    fn font_for(&self, ch: char) -> usize {
        if ch.is_control() || ch.is_whitespace() {
            return 0;
        }
        self.fonts
            .iter()
            .position(|f| f.as_ref().charmap().map(ch) != 0)
            .unwrap_or(0)
    }

    fn shape_items(&mut self, text: &str, size_px: f32) -> Vec<Item> {
        let mut items = Vec::new();
        if self.fonts.is_empty() {
            for ch in text.chars() {
                items.push(Item {
                    advance: if ch == '\n' { 0.0 } else { size_px * 0.5 },
                    glyphs: Vec::new(),
                    space: ch == ' ' || ch == '\t',
                    newline: ch == '\n',
                });
            }
            return items;
        }
        // Split into runs that one font covers.
        let mut runs: Vec<(usize, String)> = Vec::new();
        for ch in text.chars() {
            let font = self.font_for(ch);
            if !ch.is_whitespace()
                && !ch.is_control()
                && font == 0
                && self.fonts[0].as_ref().charmap().map(ch) == 0
            {
                self.missing.insert(ch);
            }
            match runs.last_mut() {
                Some((f, run)) if *f == font || ch.is_whitespace() => run.push(ch),
                _ => runs.push((font, ch.to_string())),
            }
        }
        for (font_index, run) in runs {
            let font = self.fonts[font_index].as_ref();
            let id = FontId(font_index as u16);
            let mut shaper = self.shape.builder(font).size(size_px).build();
            shaper.add_str(&run);
            shaper.shape_with(|cluster| {
                let ws = cluster.info.whitespace();
                let mut advance = 0.0;
                let mut glyphs = Vec::with_capacity(cluster.glyphs.len());
                for g in cluster.glyphs {
                    glyphs.push((id, g.id, advance + g.x, -g.y, g.advance));
                    advance += g.advance;
                }
                items.push(Item {
                    advance,
                    glyphs,
                    space: matches!(ws, Whitespace::Space | Whitespace::Tab | Whitespace::Other),
                    newline: ws == Whitespace::Newline,
                });
            });
        }
        items
    }

    fn wrap(
        &self,
        items: Vec<Item>,
        size_px: f32,
        max_width: Option<f32>,
        align: TextAlign,
    ) -> TextLayout {
        let mut lines: Vec<Vec<Item>> = Vec::new();
        let mut current: Vec<Item> = Vec::new();
        let mut width = 0.0f32;
        let mut last_break: Option<usize> = None;
        for item in items {
            if item.newline {
                lines.push(std::mem::take(&mut current));
                width = 0.0;
                last_break = None;
                continue;
            }
            if let Some(max) = max_width {
                if !item.space && !current.is_empty() && width + item.advance > max {
                    let carry = match last_break {
                        Some(b) if b < current.len() => current.split_off(b),
                        Some(_) => Vec::new(),
                        None => Vec::new(),
                    };
                    lines.push(std::mem::take(&mut current));
                    width = carry.iter().map(|i| i.advance).sum();
                    current = carry;
                    last_break = None;
                }
            }
            width += item.advance;
            let space = item.space;
            current.push(item);
            if space {
                last_break = Some(current.len());
            }
        }
        lines.push(current);

        let (ascent, descent, gap) = self.metrics(size_px);
        let line_height = (ascent + descent + gap).ceil();
        let mut out = Vec::with_capacity(lines.len());
        let mut widest = 0.0f32;
        for (n, line) in lines.into_iter().enumerate() {
            let trailing = line
                .iter()
                .rev()
                .take_while(|i| i.space)
                .map(|i| i.advance)
                .sum::<f32>();
            let mut glyphs = Vec::new();
            let mut pen = 0.0;
            for item in &line {
                for (font, id, x, dy, _) in &item.glyphs {
                    glyphs.push(PlacedGlyph {
                        font: *font,
                        id: *id,
                        x: pen + x,
                        dy: *dy,
                    });
                }
                pen += item.advance;
            }
            let line_width = (pen - trailing).max(0.0);
            widest = widest.max(line_width);
            out.push(TextLine {
                glyphs,
                width: line_width,
                offset: 0.0,
                baseline: n as f32 * line_height + ascent,
            });
        }
        let frame = max_width.unwrap_or(widest);
        for line in &mut out {
            line.offset = match align {
                TextAlign::Start => 0.0,
                TextAlign::Center => ((frame - line.width) * 0.5).max(0.0),
                TextAlign::End => (frame - line.width).max(0.0),
            };
        }
        TextLayout {
            height: out.len() as f32 * line_height,
            lines: out,
            width: widest,
            size_px,
        }
    }

    /// The atlas entry for a glyph at a size, rasterised on first use. `None` for glyphs with
    /// no ink (spaces).
    pub fn glyph(&mut self, font: FontId, id: u16, size_px: f32) -> Option<AtlasGlyph> {
        let size_q = (size_px * 4.0).round().max(4.0) as u32;
        let key = (font, id, size_q);
        if let Some(found) = self.atlas.glyphs.get(&key) {
            return *found;
        }
        let entry = self.rasterize(font, id, size_q as f32 / 4.0);
        self.atlas.glyphs.insert(key, entry);
        entry
    }

    fn rasterize(&mut self, font: FontId, id: u16, size_px: f32) -> Option<AtlasGlyph> {
        let font_data = self.fonts.get(usize::from(font.0))?;
        let font_ref = font_data.as_ref();
        let mut scaler = self
            .scale
            .builder(font_ref)
            .size(size_px)
            .hint(true)
            .build();
        let image = Render::new(&[Source::Outline])
            .format(Format::Alpha)
            .render(&mut scaler, id)?;
        let (w, h) = (image.placement.width, image.placement.height);
        if w == 0 || h == 0 || image.data.len() < (w * h) as usize {
            return None;
        }
        let (page, x, y) = self.atlas.insert(w, h, &image.data)?;
        Some(AtlasGlyph {
            page,
            x,
            y,
            w,
            h,
            left: image.placement.left,
            top: image.placement.top,
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The engine's UI font, under `engine/content/fonts/`.
    pub(crate) fn font_path() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts/Ubuntu-Light.ttf")
    }

    pub(crate) fn text_system() -> TextSystem {
        let mut text = TextSystem::new();
        text.load_font(&font_path()).expect("engine font");
        text
    }

    #[test]
    fn shapes_wraps_aligns_and_caches() {
        let mut text = text_system();
        let one = text.layout("Hello world", 20.0, None, TextAlign::Start);
        assert_eq!(one.lines.len(), 1);
        assert!(one.width > 60.0 && one.width < 140.0, "{}", one.width);
        assert!(one.lines[0].glyphs.len() >= 10);
        let again = text.layout("Hello world", 20.0, None, TextAlign::Start);
        assert!(Rc::ptr_eq(&one, &again));
        assert_eq!(text.shaped_count(), 1);

        let wrapped = text.layout(
            "Hello world",
            20.0,
            Some(one.width - 1.0),
            TextAlign::Center,
        );
        assert_eq!(wrapped.lines.len(), 2);
        assert!(wrapped.lines[1].offset > 0.0, "centred");
        assert!(wrapped.height > one.height);
        let breaks = text.layout("a\nb", 20.0, None, TextAlign::Start);
        assert_eq!(breaks.lines.len(), 2);

        let glyph = one.lines[0].glyphs[0];
        let entry = text.glyph(glyph.font, glyph.id, 20.0).expect("H has ink");
        assert!(entry.w > 0 && entry.h > 0 && entry.top > 0);
        let page = &text.atlas().pages()[usize::from(entry.page)];
        let inked = (0..entry.h)
            .flat_map(|y| (0..entry.w).map(move |x| (x, y)))
            .filter(|(x, y)| page.coverage(entry.x + x, entry.y + y) > 128)
            .count();
        assert!(inked > 10);
        text.layout("\u{10FFFF}", 20.0, None, TextAlign::Start);
        assert!(!text.take_missing().is_empty());
        assert!(text.add_font("junk", vec![1, 2, 3]).is_err());
    }
}
