//! Text: font loading with a fallback chain, shaping and glyph rasterisation through swash
//! (wrapped here and nowhere else), greedy word wrap, and a glyph atlas.
//!
//! Small glyphs are hinted alpha bitmaps rasterised at the drawn pixel size. Text at or above
//! `ui.msdf.min_px` (or whose style asks for it, [`TextRendering`]) is drawn from distance-field
//! glyphs (UI-10): each glyph's MTSDF ([`crate::field`]) is made once from its outline at
//! [`FIELD_EM_PX`] and serves every size and scale. BiDi and complex-script line breaking are
//! not built yet.
//!
//! With a job pool ([`TextSystem::set_field_jobs`]) fields are made on kernel jobs (UI-18):
//! [`TextSystem::request_field`] never waits, a run whose fields are not all ready draws from
//! hinted bitmaps, and finished fields land in the atlas when [`TextSystem::collect_fields`]
//! runs. A font's printable ASCII fields are made as it loads (`ui.msdf.prewarm`). The atlas
//! keeps four pages of each kind and, when a kind is full, empties the one used least recently
//! ([`GlyphAtlas::epoch`]).
//!
//! Each font knows its family, full name and weight from its own name and OS/2 tables, so a
//! style's `font-family` and `font-weight` pick a font with [`TextSystem::find_font`]. The
//! picked font is tried first for every character; the rest of the chain is the fallback.
//!
//! A bitmap font ([`TextSystem::add_bitmap_font`]) is a grid of fixed-size glyphs from an
//! image, for pixel-art games. `font-family` picks it by the name it was added under; it draws at
//! a whole multiple of its glyph size, every glyph on a whole pixel, and is never a fallback for
//! other fonts.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use euc_kernel::{JobDesc, JobHandle, JobSystem, TaskPriority};
use euc_memory::MemTag;

use euc_math::GlyphGrid;
use swash::scale::{Render, ScaleContext, Source};
use swash::shape::ShapeContext;
use swash::text::cluster::Whitespace;
use swash::zeno::Format;
use swash::{CacheKey, FontRef, StringId};

use crate::draw::DrawCmd;
use crate::field::{generate, Shape};
use crate::geom::{Rect, Size};
use crate::style::{TextAlign, TextRendering};
use crate::UiError;

/// A loaded font, in fallback order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FontId(pub u16);

struct Font {
    name: String,
    /// The typographic family, or the legacy family, from the name table.
    family: String,
    /// The full name, such as `Barlow Condensed Bold`.
    full: String,
    weight: u16,
    /// Every glyph has the same advance (the `post` table's fixed pitch), so a style's
    /// `font-family: monospace` picks it.
    monospace: bool,
    data: Vec<u8>,
    offset: u32,
    key: CacheKey,
}

/// A bitmap font: glyphs in a grid of equal cells in an RGBA8 image whose width is
/// `columns * glyph_w`. A glyph's ink is the image's alpha.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BitmapFontDesc {
    pub glyph_w: u32,
    pub glyph_h: u32,
    /// Cells per row of the image.
    pub columns: u32,
    /// The character in the first cell; each later cell, row by row, is the next character.
    pub first_char: char,
    /// Characters drawn from other cells, which win over the `first_char` order.
    pub map: Vec<(char, u16)>,
}

/// Bitmap fonts take the ids from here up, after the vector fonts' chain.
const BITMAP_FONT_BASE: u16 = 0x8000;

struct BitmapFace {
    name: String,
    grid: GlyphGrid,
    cells: u32,
    glyphs: HashMap<char, u16>,
    /// The image's alpha, `width` texels a row.
    coverage: Vec<u8>,
    width: u32,
}

impl BitmapFace {
    /// The whole multiple of the glyph height nearest `size_px`, at least 1, and small enough
    /// that a glyph fits on an atlas page.
    fn scale(&self, size_px: f32) -> u32 {
        let largest = self.grid.glyph_width.max(self.grid.glyph_height);
        let fits = (ATLAS_PAGE / (largest + 1)).max(1);
        let want = (size_px / self.grid.glyph_height as f32).round();
        (want.max(1.0) as u32).min(fits)
    }
}

/// Family names that stand for "any font": they match the head of the chain. `monospace` first
/// picks the first monospaced font in the chain ([`TextSystem::is_monospace`]), when there is one.
const GENERIC_FAMILIES: [&str; 7] = [
    "sans-serif",
    "serif",
    "monospace",
    "system-ui",
    "cursive",
    "fantasy",
    "ui-sans-serif",
];

fn name_string(font: &FontRef, ids: &[StringId]) -> String {
    let strings = font.localized_strings();
    ids.iter()
        .find_map(|id| {
            let s: String = strings.find_by_id(*id, None)?.chars().collect();
            (!s.trim().is_empty()).then(|| s.trim().to_string())
        })
        .unwrap_or_default()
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

/// One atlas page: R8 coverage, or RGBA8 distance fields ([`AtlasPage::channels`]).
#[derive(Clone, Debug)]
pub struct AtlasPage {
    pub size: u32,
    /// `size * size * channels` bytes, row by row.
    pub pixels: Vec<u8>,
    channels: u32,
    shelves: Vec<(u32, u32, u32)>,
    revision: u64,
    /// The boxes written lately, with the revision of each, so a renderer can upload only
    /// what changed since it last looked.
    changes: Vec<(u64, [u32; 4])>,
    /// Changes at or before this revision have left `changes`.
    forgotten: u64,
    /// The atlas's use clock when a glyph on this page was last looked up, placed or drawn.
    used: u64,
}

/// Boxes a page remembers; a renderer further behind uploads the whole page.
const PAGE_CHANGES: usize = 64;

impl AtlasPage {
    fn new(size: u32, channels: u32) -> Self {
        Self {
            size,
            pixels: vec![0; (size * size * channels) as usize],
            channels,
            shelves: Vec::new(),
            revision: 0,
            changes: Vec::new(),
            forgotten: 0,
            used: 0,
        }
    }

    /// Bytes a texel: 1 for a coverage page (R8), 4 for a distance-field page (RGBA8).
    pub fn channels(&self) -> u32 {
        self.channels
    }

    /// The atlas revision at which this page's pixels last changed. A renderer uploads the
    /// page again when it moves.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The box `[x, y, w, h]` holding every texel written after `revision`: the whole page
    /// when `revision` is `None` or older than the page remembers, `None` when nothing
    /// changed.
    pub fn changed_since(&self, revision: Option<u64>) -> Option<[u32; 4]> {
        let full = [0, 0, self.size, self.size];
        let Some(since) = revision else {
            return Some(full);
        };
        if since >= self.revision {
            return None;
        }
        if since < self.forgotten {
            return Some(full);
        }
        let mut union: Option<[u32; 4]> = None;
        for &(_, [x, y, w, h]) in self.changes.iter().filter(|(r, _)| *r > since) {
            union = Some(match union {
                None => [x, y, w, h],
                Some([ux, uy, uw, uh]) => {
                    let (x0, y0) = (ux.min(x), uy.min(y));
                    let (x1, y1) = ((ux + uw).max(x + w), (uy + uh).max(y + h));
                    [x0, y0, x1 - x0, y1 - y0]
                }
            });
        }
        union.or(Some(full))
    }

    /// The texels of box `[x, y, w, h]`, row by row, [`Self::channels`] bytes each.
    pub fn region_pixels(&self, [x, y, w, h]: [u32; 4]) -> Vec<u8> {
        let c = self.channels as usize;
        let mut out = Vec::with_capacity((w * h) as usize * c);
        for row in y..y + h {
            let at = (row * self.size + x) as usize * c;
            out.extend_from_slice(&self.pixels[at..at + w as usize * c]);
        }
        out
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

    /// Coverage at a texel (the first channel); outside the page reads 0.
    pub fn coverage(&self, x: u32, y: u32) -> u8 {
        if x >= self.size || y >= self.size {
            return 0;
        }
        self.pixels[((y * self.size + x) * self.channels) as usize]
    }

    /// A texel's channels, the missing ones 0; outside the page reads 0 (far outside).
    pub fn texel(&self, x: u32, y: u32) -> [u8; 4] {
        if x >= self.size || y >= self.size {
            return [0; 4];
        }
        let at = ((y * self.size + x) * self.channels) as usize;
        let mut out = [0; 4];
        for (c, v) in out.iter_mut().enumerate().take(self.channels as usize) {
            *v = self.pixels[at + c];
        }
        out
    }
}

/// Glyph bitmaps for every size drawn.
#[derive(Clone, Debug, Default)]
pub struct GlyphAtlas {
    pages: Vec<AtlasPage>,
    glyphs: HashMap<(FontId, u16, u32), Option<AtlasGlyph>>,
    /// Bumps whenever every page is dropped at once, so a renderer drops its textures. Pages
    /// are evicted one at a time now (UI-18), so it does not move.
    generation: u64,
    /// Bumps whenever pixels change, so a renderer knows to upload.
    revision: u64,
    /// Bumps whenever a page is emptied for reuse, so cached draw lists know some UVs are stale.
    epoch: u64,
    evictions: u64,
    /// The use clock pages are stamped with ([`TextSystem::begin_frame`]).
    clock: u64,
}

/// Atlas page edge in texels.
pub const ATLAS_PAGE: u32 = 1024;
/// Pages of each kind (coverage, field) kept; past them the least recently used is reused.
const ATLAS_PAGES: usize = 4;

/// The em size, in pixels, a glyph's distance field is made at. One field serves every size.
pub const FIELD_EM_PX: f32 = 48.0;
/// The distances a field's bytes cover, in field texels: `FIELD_RANGE / 2` each side of the
/// outline. Field glyphs carry that much padding, which text shadows blur into.
pub const FIELD_RANGE: f32 = 12.0;
/// The atlas key size of a glyph's field (coverage keys are quarter pixels, at least 4).
const FIELD_KEY: u32 = u32::MAX;
/// The default `ui.msdf.min_px`.
pub const FIELD_MIN_PX: f32 = 24.0;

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

    /// Bumps whenever a page is emptied for reuse: draw commands made before it may point at
    /// glyphs that are gone, so a tree paints again when it moves.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Pages emptied for reuse so far.
    pub fn evictions(&self) -> u64 {
        self.evictions
    }

    fn touch(&mut self, page: u16) {
        if let Some(p) = self.pages.get_mut(usize::from(page)) {
            p.used = self.clock;
        }
    }

    /// Empties page `i` for reuse: its glyphs leave the map, and a renderer takes the whole
    /// page as new, with its other pages and textures kept.
    fn evict(&mut self, i: usize) {
        let channels = self.pages[i].channels;
        self.revision += 1;
        let mut page = AtlasPage::new(ATLAS_PAGE, channels);
        page.revision = self.revision;
        page.forgotten = self.revision;
        self.pages[i] = page;
        self.glyphs
            .retain(|_, entry| entry.is_none_or(|g| usize::from(g.page) != i));
        self.epoch += 1;
        self.evictions += 1;
    }

    /// Places a `w` by `h` box of `channels`-byte texels on a page of that kind.
    fn insert(&mut self, channels: u32, w: u32, h: u32, data: &[u8]) -> Option<(u16, u32, u32)> {
        let mut spot = None;
        for (i, page) in self.pages.iter_mut().enumerate() {
            if page.channels != channels {
                continue;
            }
            if let Some((x, y)) = page.alloc(w, h) {
                spot = Some((i, x, y));
                break;
            }
        }
        if spot.is_none() {
            let of_kind = self.pages.iter().filter(|p| p.channels == channels).count();
            if of_kind >= ATLAS_PAGES {
                // The page of this kind used least recently; ties to the lowest index.
                let lru = (0..self.pages.len())
                    .filter(|i| self.pages[*i].channels == channels)
                    .min_by_key(|i| (self.pages[*i].used, *i))?;
                self.evict(lru);
                let (x, y) = self.pages[lru].alloc(w, h)?;
                spot = Some((lru, x, y));
            } else {
                let mut page = AtlasPage::new(ATLAS_PAGE, channels);
                let (x, y) = page.alloc(w, h)?;
                self.pages.push(page);
                spot = Some((self.pages.len() - 1, x, y));
            }
        }
        let (i, x, y) = spot?;
        let page = &mut self.pages[i];
        let row_bytes = (w * channels) as usize;
        for row in 0..h as usize {
            let src = &data[row * row_bytes..(row + 1) * row_bytes];
            let at = ((y as usize + row) * page.size as usize + x as usize) * channels as usize;
            page.pixels[at..at + row_bytes].copy_from_slice(src);
        }
        self.revision += 1;
        page.revision = self.revision;
        page.used = self.clock;
        if page.changes.len() >= PAGE_CHANGES {
            page.forgotten = page.changes.remove(0).0;
        }
        page.changes.push((self.revision, [x, y, w, h]));
        Some((i as u16, x, y))
    }
}

type LayoutKey = (String, u32, Option<u32>, u8, Option<FontId>);

/// Fonts, shaping, the layout cache and the glyph atlas.
pub struct TextSystem {
    fonts: Vec<Font>,
    bitmaps: Vec<BitmapFace>,
    shape: ShapeContext,
    scale: ScaleContext,
    layouts: HashMap<LayoutKey, Rc<TextLayout>>,
    atlas: GlyphAtlas,
    missing: BTreeSet<char>,
    shaped: u64,
    /// `ui.msdf.min_px`: `auto` text at or above it draws from distance fields.
    field_min_px: f32,
    /// Where fields are made when set (UI-18); without it, where they are asked for.
    jobs: Option<Arc<JobSystem>>,
    /// Fields on jobs, not yet in the atlas.
    pending: BTreeMap<(FontId, u16), PendingField>,
    /// Numbers fields in the order they were asked for, which is the order they land in.
    asked: u64,
    /// `ui.msdf.prewarm`: a font's printable ASCII fields are made as it loads.
    prewarm: bool,
    /// A run drew bitmaps because a field it needs is pending, since [`Self::take_awaiting`].
    awaiting: bool,
    inline_fields: u64,
    job_fields: u64,
    /// Texts painted while an audit runs (UI-35), recorded instead of drawn.
    probe: Option<Vec<DrawnText>>,
}

/// One text a widget painted while [`crate::UiTree::loc_audit`] runs.
#[derive(Clone, Debug)]
pub(crate) struct DrawnText {
    pub text: String,
    /// The box the widget gave the text.
    pub area: Rect,
    /// The size of the text laid out in it.
    pub size: Size,
    pub wrap: bool,
}

/// What an audit set aside, to put back: the layout cache and the characters no font has, so an
/// audit neither fills the cache nor reports characters the game never drew.
pub(crate) struct SavedText {
    layouts: HashMap<LayoutKey, Rc<TextLayout>>,
    missing: BTreeSet<char>,
    shaped: u64,
}

/// The name of the job that makes a distance field.
pub const FIELD_JOB: &str = "euc.ui.field";

/// Where a glyph's distance field stands ([`TextSystem::request_field`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldState {
    Ready(AtlasGlyph),
    /// Being made on a job: draw the glyph another way for now.
    Pending,
    /// The glyph has no field (no ink, a bitmap font, or an outline the generator cannot
    /// resolve): it draws from coverage bitmaps.
    Missing,
}

/// What the field pipeline has done.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldStats {
    /// Fields made on the thread that asked for them.
    pub inline: u64,
    /// Fields made on jobs that have landed in the atlas.
    pub on_jobs: u64,
    /// Fields on jobs not yet landed.
    pub pending: usize,
    /// Atlas pages emptied for reuse.
    pub evictions: u64,
}

/// A field's RGBA8 texels, or `None` when the generator could not resolve its outline.
type FieldBytes = Option<Vec<u8>>;

struct PendingField {
    order: u64,
    left: i32,
    top: i32,
    w: u32,
    h: u32,
    job: JobHandle,
    out: Arc<Mutex<Option<FieldBytes>>>,
}

/// The field of `shape` on a `w` by `h` grid as RGBA8, or `None` when it looks wrong.
fn field_bytes(shape: &Shape, w: u32, h: u32) -> FieldBytes {
    let field = generate(shape, w, h, f64::from(FIELD_RANGE) * 0.5 + 1.0);
    (field.suspect == 0).then(|| field.to_rgba8(f64::from(FIELD_RANGE)))
}

/// The characters a font's fields are made for as it loads: printable ASCII.
const PREWARM: std::ops::RangeInclusive<char> = '!'..='~';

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
            bitmaps: Vec::new(),
            shape: ShapeContext::new(),
            scale: ScaleContext::new(),
            layouts: HashMap::new(),
            atlas: GlyphAtlas::default(),
            missing: BTreeSet::new(),
            shaped: 0,
            field_min_px: FIELD_MIN_PX,
            jobs: None,
            pending: BTreeMap::new(),
            asked: 0,
            prewarm: true,
            awaiting: false,
            inline_fields: 0,
            job_fields: 0,
            probe: None,
        }
    }

    /// Adds a font to the end of the fallback chain.
    pub fn add_font(&mut self, name: impl Into<String>, data: Vec<u8>) -> Result<FontId, UiError> {
        let name = name.into();
        let font = FontRef::from_index(&data, 0)
            .ok_or_else(|| UiError::Font(format!("{name}: not a font file")))?;
        let (offset, key) = (font.offset, font.key);
        let family = name_string(&font, &[StringId::TypographicFamily, StringId::Family]);
        let full = name_string(&font, &[StringId::Full]);
        let weight = font.attributes().weight().0.clamp(1, 1000);
        let monospace = font.metrics(&[]).is_monospace;
        if self.fonts.len() >= usize::from(BITMAP_FONT_BASE) {
            return Err(UiError::Font("too many fonts".into()));
        }
        self.fonts.push(Font {
            name,
            family,
            full,
            weight,
            monospace,
            data,
            offset,
            key,
        });
        self.layouts.clear();
        let id = FontId(self.fonts.len() as u16 - 1);
        if self.prewarm && self.jobs.is_some() {
            self.prewarm_fields(id);
        }
        Ok(id)
    }

    /// Adds a bitmap font named `name`, the name a style's `font-family` picks it by. `image`
    /// is RGBA8, `desc.columns * desc.glyph_w` texels wide.
    pub fn add_bitmap_font(
        &mut self,
        name: &str,
        desc: BitmapFontDesc,
        image: &[u8],
    ) -> Result<FontId, UiError> {
        let bad = |why: &str| Err(UiError::Font(format!("{name}: {why}")));
        if desc.glyph_w == 0 || desc.glyph_h == 0 || desc.columns == 0 {
            return bad("glyph size and columns must be at least 1");
        }
        let width = desc.columns.saturating_mul(desc.glyph_w);
        let row = width as usize * 4;
        if image.is_empty() || !image.len().is_multiple_of(row) {
            return bad("the image is not whole rows of columns * glyph_w RGBA8 texels");
        }
        let height = (image.len() / row) as u32;
        let rows = height / desc.glyph_h;
        if rows == 0 {
            return bad("the image is shorter than one glyph");
        }
        if self.bitmaps.len() >= usize::from(u16::MAX - BITMAP_FONT_BASE) {
            return Err(UiError::Font("too many bitmap fonts".into()));
        }
        let cells = (rows * desc.columns).min(u32::from(u16::MAX));
        let mut glyphs = HashMap::new();
        for i in 0..cells {
            if let Some(ch) = char::from_u32(desc.first_char as u32 + i) {
                glyphs.insert(ch, i as u16);
            }
        }
        for (ch, cell) in &desc.map {
            if u32::from(*cell) >= cells {
                return bad(&format!("{ch:?} maps to cell {cell}, past the last"));
            }
            glyphs.insert(*ch, *cell);
        }
        self.bitmaps.push(BitmapFace {
            name: name.to_string(),
            grid: GlyphGrid::new(desc.glyph_w, desc.glyph_h, desc.columns),
            cells,
            glyphs,
            coverage: image.as_chunks::<4>().0.iter().map(|p| p[3]).collect(),
            width,
        });
        self.layouts.clear();
        Ok(FontId(BITMAP_FONT_BASE + self.bitmaps.len() as u16 - 1))
    }

    fn bitmap(&self, font: FontId) -> Option<&BitmapFace> {
        let i = font.0.checked_sub(BITMAP_FONT_BASE)?;
        self.bitmaps.get(usize::from(i))
    }

    /// Whether `font` is a bitmap font.
    pub fn is_bitmap(&self, font: FontId) -> bool {
        self.bitmap(font).is_some()
    }

    fn known(&self, font: FontId) -> bool {
        usize::from(font.0) < self.fonts.len() || self.bitmap(font).is_some()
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

    /// A font's family name from its name table, such as `Ubuntu`; a bitmap font's name.
    pub fn font_family(&self, font: FontId) -> Option<&str> {
        if let Some(face) = self.bitmap(font) {
            return Some(face.name.as_str());
        }
        self.fonts
            .get(usize::from(font.0))
            .map(|f| f.family.as_str())
    }

    /// A font's weight from its OS/2 table: 400 is regular, 700 bold. `None` for a bitmap font.
    pub fn font_weight(&self, font: FontId) -> Option<u16> {
        self.fonts.get(usize::from(font.0)).map(|f| f.weight)
    }

    /// Whether `font` is a monospaced vector font: its `post` table says every glyph has the
    /// same advance. False for a bitmap font, which `font-family: monospace` never picks.
    pub fn is_monospace(&self, font: FontId) -> bool {
        self.fonts
            .get(usize::from(font.0))
            .is_some_and(|f| f.monospace)
    }

    /// The font for a style's `font-family` list and `font-weight`, or `None` for the head of
    /// the chain. Each name is tried in order against a font's full name and the name it was
    /// added under (or that file's stem), then its family; `monospace` picks the family of the
    /// first monospaced font in the chain when there is one; other generic names such as
    /// `sans-serif` (and `monospace` with no monospaced font) are skipped. Among a family's fonts the weight nearest `weight` (400 when unset) wins.
    /// A weight with no family looks among the head font's family. A bitmap font matches by the
    /// name it was added under, before any other font of that name.
    pub fn find_font(&self, families: &[String], weight: Option<u16>) -> Option<FontId> {
        let nearest = |candidates: Vec<usize>, want: u16| {
            candidates
                .into_iter()
                .min_by_key(|i| (self.fonts[*i].weight.abs_diff(want), *i))
                .map(|i| FontId(i as u16))
        };
        let want = weight.unwrap_or(400);
        for family in families {
            if family.eq_ignore_ascii_case("monospace")
                && let Some(first) = self.fonts.iter().position(|f| f.monospace)
            {
                let in_family: Vec<usize> = (0..self.fonts.len())
                    .filter(|i| {
                        self.fonts[*i].monospace
                            && self.fonts[*i].family == self.fonts[first].family
                    })
                    .collect();
                return nearest(in_family, want);
            }
            if GENERIC_FAMILIES
                .iter()
                .any(|g| g.eq_ignore_ascii_case(family))
            {
                continue;
            }
            if let Some(i) = self
                .bitmaps
                .iter()
                .position(|b| b.name.eq_ignore_ascii_case(family))
            {
                return Some(FontId(BITMAP_FONT_BASE + i as u16));
            }
            let named: Vec<usize> = (0..self.fonts.len())
                .filter(|i| {
                    let f = &self.fonts[*i];
                    let stem = Path::new(&f.name)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or_default();
                    f.full.eq_ignore_ascii_case(family)
                        || f.name.eq_ignore_ascii_case(family)
                        || stem.eq_ignore_ascii_case(family)
                })
                .collect();
            if !named.is_empty() {
                return nearest(named, want);
            }
            let in_family: Vec<usize> = (0..self.fonts.len())
                .filter(|i| self.fonts[*i].family.eq_ignore_ascii_case(family))
                .collect();
            if !in_family.is_empty() {
                return nearest(in_family, want);
            }
        }
        let head = self.fonts.first()?;
        let weight = weight?;
        let in_family: Vec<usize> = (0..self.fonts.len())
            .filter(|i| self.fonts[*i].family == head.family)
            .collect();
        nearest(in_family, weight)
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

    /// Starts an audit: until [`Self::end_probe`], painted text is recorded and not drawn, so
    /// the glyph atlas is untouched.
    pub(crate) fn begin_probe(&mut self) -> SavedText {
        self.probe = Some(Vec::new());
        SavedText {
            layouts: std::mem::take(&mut self.layouts),
            missing: std::mem::take(&mut self.missing),
            shaped: self.shaped,
        }
    }

    pub(crate) fn end_probe(&mut self, saved: SavedText) {
        self.probe = None;
        self.layouts = saved.layouts;
        self.missing = saved.missing;
        self.shaped = saved.shaped;
    }

    /// Records a painted text for the audit that is running; `false` when none is.
    pub(crate) fn probe_text(
        &mut self,
        text: &str,
        area: Rect,
        layout: &TextLayout,
        wrap: bool,
    ) -> bool {
        let Some(probe) = &mut self.probe else {
            return false;
        };
        probe.push(DrawnText {
            text: text.to_string(),
            area,
            size: Size {
                w: layout.width,
                h: layout.height,
            },
            wrap,
        });
        true
    }

    /// The texts painted since the last call.
    pub(crate) fn take_probed(&mut self) -> Vec<DrawnText> {
        self.probe.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// The characters of `text` that neither `font` nor the fallback chain has, each once, in
    /// the order they first appear.
    pub(crate) fn uncovered(&self, font: Option<FontId>, text: &str) -> Vec<char> {
        let font = font.filter(|f| self.known(*f));
        let bitmap = font.and_then(|f| self.bitmap(f));
        let primary = font.map_or(0, |f| usize::from(f.0));
        let mut out = Vec::new();
        for ch in text.chars() {
            let covered = ch.is_control()
                || ch.is_whitespace()
                || out.contains(&ch)
                || match bitmap {
                    Some(face) => face.glyphs.contains_key(&ch),
                    // With no font at all nothing is drawn, and nothing is reported.
                    None => self.fonts.is_empty() || self.font_for(ch, primary).is_some(),
                };
            if !covered {
                out.push(ch);
            }
        }
        out
    }

    /// Strings shaped so far (cache misses). Tests use it to see the cache work.
    pub fn shaped_count(&self) -> u64 {
        self.shaped
    }

    /// Ascent, descent and line gap at a size. Without fonts: 0.8, 0.2 and 0.2 of the size.
    pub fn metrics(&self, size_px: f32) -> (f32, f32, f32) {
        self.metrics_in(None, size_px)
    }

    /// Like [`Self::metrics`], for `font` (the head of the chain when `None`). A bitmap font's
    /// ascent is its scaled glyph height, with no descent.
    pub fn metrics_in(&self, font: Option<FontId>, size_px: f32) -> (f32, f32, f32) {
        if let Some(face) = font.and_then(|f| self.bitmap(f)) {
            let s = face.scale(size_px);
            let grid = face.grid;
            return (
                (grid.glyph_height * s) as f32,
                0.0,
                (grid.line_gap * s) as f32,
            );
        }
        let font = font
            .and_then(|f| self.fonts.get(usize::from(f.0)))
            .or_else(|| self.fonts.first());
        match font {
            Some(font) => {
                let m = font.as_ref().metrics(&[]).scale(size_px);
                (m.ascent.abs(), m.descent.abs(), m.leading.abs())
            }
            None => (size_px * 0.8, size_px * 0.2, size_px * 0.2),
        }
    }

    pub fn line_height(&self, size_px: f32) -> f32 {
        self.line_height_in(None, size_px)
    }

    /// Like [`Self::line_height`], for `font`.
    pub fn line_height_in(&self, font: Option<FontId>, size_px: f32) -> f32 {
        let (a, d, l) = self.metrics_in(font, size_px);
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
        self.layout_in(None, text, size_px, max_width, align)
    }

    /// Like [`Self::layout`], with `font` tried first for every character and its metrics for
    /// the lines. `None` is the head of the chain.
    pub fn layout_in(
        &mut self,
        font: Option<FontId>,
        text: &str,
        size_px: f32,
        max_width: Option<f32>,
        align: TextAlign,
    ) -> Rc<TextLayout> {
        let font = font.filter(|f| self.known(*f));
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
            font,
        );
        if let Some(hit) = self.layouts.get(&key) {
            return Rc::clone(hit);
        }
        self.shaped += 1;
        let items = self.shape_items(text, size_px, font);
        let layout = Rc::new(self.wrap(items, size_px, max_width, align, font));
        if self.layouts.len() >= LAYOUT_CACHE {
            self.layouts.clear();
        }
        self.layouts.insert(key, Rc::clone(&layout));
        layout
    }

    /// The font that draws `ch`: `primary` when it has the glyph, else the first in the chain
    /// that does. `None` when no font has it.
    fn font_for(&self, ch: char, primary: usize) -> Option<usize> {
        if ch.is_control() || ch.is_whitespace() {
            return Some(primary);
        }
        let has = |i: usize| self.fonts[i].as_ref().charmap().map(ch) != 0;
        if has(primary) {
            return Some(primary);
        }
        (0..self.fonts.len()).find(|i| has(*i))
    }

    fn shape_items(&mut self, text: &str, size_px: f32, font: Option<FontId>) -> Vec<Item> {
        let mut items = Vec::new();
        if let Some(id) = font.filter(|f| self.is_bitmap(*f)) {
            // Every character takes one cell of the grid, scaled by a whole number.
            let face = &self.bitmaps[usize::from(id.0 - BITMAP_FONT_BASE)];
            let advance = (face.grid.glyph_width * face.scale(size_px)) as f32;
            for ch in text.chars() {
                let newline = ch == '\n';
                let space = ch == ' ' || ch == '\t';
                let mut glyphs = Vec::new();
                if !newline && !space && !ch.is_control() {
                    match face.glyphs.get(&ch) {
                        Some(cell) => glyphs.push((id, *cell, 0.0, 0.0, advance)),
                        None => {
                            self.missing.insert(ch);
                        }
                    }
                }
                items.push(Item {
                    advance: if newline { 0.0 } else { advance },
                    glyphs,
                    space,
                    newline,
                });
            }
            return items;
        }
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
        let primary = font.map_or(0, |f| usize::from(f.0));
        let mut runs: Vec<(usize, String)> = Vec::new();
        for ch in text.chars() {
            let font = self.font_for(ch, primary).unwrap_or_else(|| {
                self.missing.insert(ch);
                primary
            });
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
        font: Option<FontId>,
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
            if let Some(max) = max_width
                && !item.space
                && !current.is_empty()
                && width + item.advance > max
            {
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
            width += item.advance;
            let space = item.space;
            current.push(item);
            if space {
                last_break = Some(current.len());
            }
        }
        lines.push(current);

        let (ascent, descent, gap) = self.metrics_in(font, size_px);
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
    ///
    /// A bitmap font's glyph is its cell scaled up by whole texels, so it draws one atlas texel
    /// per pixel and reads the same through nearest or linear sampling.
    pub fn glyph(&mut self, font: FontId, id: u16, size_px: f32) -> Option<AtlasGlyph> {
        if let Some(face) = self.bitmap(font) {
            let scale = face.scale(size_px);
            let key = (font, id, scale);
            if let Some(found) = self.atlas.glyphs.get(&key).copied() {
                if let Some(g) = found {
                    self.atlas.touch(g.page);
                }
                return found;
            }
            let entry = self.rasterize_bitmap(font, id, scale);
            self.atlas.glyphs.insert(key, entry);
            return entry;
        }
        let size_q = (size_px * 4.0).round().max(4.0) as u32;
        let key = (font, id, size_q);
        if let Some(found) = self.atlas.glyphs.get(&key).copied() {
            if let Some(g) = found {
                self.atlas.touch(g.page);
            }
            return found;
        }
        let entry = self.rasterize(font, id, size_q as f32 / 4.0);
        self.atlas.glyphs.insert(key, entry);
        entry
    }

    /// `ui.msdf.min_px`: text drawn at or above this many pixels with `text-rendering: auto`
    /// uses distance-field glyphs. Clamped to 1 and above.
    pub fn set_field_min_px(&mut self, px: f32) {
        self.field_min_px = if px.is_finite() {
            px.max(1.0)
        } else {
            FIELD_MIN_PX
        };
    }

    pub fn field_min_px(&self) -> f32 {
        self.field_min_px
    }

    /// Whether glyphs of `font` drawn at `size_px` come from distance fields: always for
    /// [`TextRendering::Geometric`], never for [`TextRendering::Hinted`] or a bitmap font, and
    /// at or above `ui.msdf.min_px` for [`TextRendering::Auto`].
    pub fn uses_field(&self, font: FontId, size_px: f32, rendering: TextRendering) -> bool {
        if usize::from(font.0) >= self.fonts.len() {
            return false;
        }
        match rendering {
            TextRendering::Geometric => true,
            TextRendering::Hinted => false,
            TextRendering::Auto => size_px >= self.field_min_px,
        }
    }

    /// The atlas entry of a glyph's distance field, made on first use: an RGBA8 MTSDF at
    /// [`FIELD_EM_PX`], [`FIELD_RANGE`] texels of distance with half of it as padding. `left`
    /// and `top` are in field texels at that em size; drawn at `size` pixels, the glyph's box
    /// is the entry scaled by `size / FIELD_EM_PX` from the pen. Waits for a field being made
    /// on a job; painting asks with [`Self::request_field`], which never waits.
    ///
    /// `None` for glyphs with no ink, bitmap fonts, and outlines whose contours overlap (the
    /// generator does not resolve them; such glyphs draw from coverage bitmaps).
    pub fn field_glyph(&mut self, font: FontId, id: u16) -> Option<AtlasGlyph> {
        match self.request_field(font, id) {
            FieldState::Ready(g) => Some(g),
            FieldState::Missing => None,
            FieldState::Pending => {
                if let Some(p) = self.pending.get(&(font, id)) {
                    p.job.wait();
                }
                self.land((font, id));
                self.atlas
                    .glyphs
                    .get(&(font, id, FIELD_KEY))
                    .copied()
                    .flatten()
            }
        }
    }

    /// Where a glyph's field stands, asking for it if nobody has: with a job pool it is made on
    /// a job and this answers [`FieldState::Pending`] until [`Self::collect_fields`] lands it;
    /// without one (or with a pool that has no workers, which runs jobs where they are spawned)
    /// it is made now. Never waits for a job.
    pub fn request_field(&mut self, font: FontId, id: u16) -> FieldState {
        self.ask_field(font, id, TaskPriority::Normal)
    }

    fn ask_field(&mut self, font: FontId, id: u16, priority: TaskPriority) -> FieldState {
        if usize::from(font.0) >= self.fonts.len() {
            return FieldState::Missing;
        }
        if let Some(found) = self.atlas.glyphs.get(&(font, id, FIELD_KEY)).copied() {
            return match found {
                Some(g) => {
                    self.atlas.touch(g.page);
                    FieldState::Ready(g)
                }
                None => FieldState::Missing,
            };
        }
        if self.pending.contains_key(&(font, id)) {
            return FieldState::Pending;
        }
        let Some((shape, left, top, w, h)) = self.field_shape(font, id) else {
            self.atlas.glyphs.insert((font, id, FIELD_KEY), None);
            return FieldState::Missing;
        };
        let Some(jobs) = self.jobs.clone() else {
            let bytes = field_bytes(&shape, w, h);
            self.inline_fields += 1;
            return self.place_field((font, id), bytes, left, top, w, h);
        };
        let out = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&out);
        let desc = JobDesc {
            name: FIELD_JOB,
            priority,
            tag: MemTag::Ui,
        };
        // A panic in the generator leaves the glyph on bitmaps rather than reaching whoever
        // waits for the job.
        let job = jobs.spawn(desc, move || {
            let bytes =
                catch_unwind(AssertUnwindSafe(|| field_bytes(&shape, w, h))).unwrap_or(None);
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(bytes);
        });
        self.asked += 1;
        self.pending.insert(
            (font, id),
            PendingField {
                order: self.asked,
                left,
                top,
                w,
                h,
                job,
                out,
            },
        );
        if jobs.worker_count() == 0 && self.pending[&(font, id)].job.is_done() {
            // The pool ran it here and now.
            self.land((font, id));
            self.job_fields -= 1;
            self.inline_fields += 1;
            return match self
                .atlas
                .glyphs
                .get(&(font, id, FIELD_KEY))
                .copied()
                .flatten()
            {
                Some(g) => FieldState::Ready(g),
                None => FieldState::Missing,
            };
        }
        FieldState::Pending
    }

    /// Puts a made field in the atlas under its glyph.
    fn place_field(
        &mut self,
        key: (FontId, u16),
        bytes: FieldBytes,
        left: i32,
        top: i32,
        w: u32,
        h: u32,
    ) -> FieldState {
        let entry = bytes.and_then(|data| {
            let (page, x, y) = self.atlas.insert(4, w, h, &data)?;
            Some(AtlasGlyph {
                page,
                x,
                y,
                w,
                h,
                left,
                top,
            })
        });
        self.atlas.glyphs.insert((key.0, key.1, FIELD_KEY), entry);
        match entry {
            Some(g) => FieldState::Ready(g),
            None => FieldState::Missing,
        }
    }

    /// Lands a pending field whose job has finished.
    fn land(&mut self, key: (FontId, u16)) {
        let Some(p) = self.pending.remove(&key) else {
            return;
        };
        let bytes = p
            .out
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .flatten();
        self.job_fields += 1;
        self.place_field(key, bytes, p.left, p.top, p.w, p.h);
    }

    /// Lands every field whose job has finished, in the order they were asked for, without
    /// waiting. Returns how many landed (with or without a field). A tree calls it once a
    /// frame before painting.
    pub fn collect_fields(&mut self) -> usize {
        let mut done: Vec<(u64, (FontId, u16))> = self
            .pending
            .iter()
            .filter(|(_, p)| p.job.is_done())
            .map(|(k, p)| (p.order, *k))
            .collect();
        done.sort_unstable();
        for (_, key) in &done {
            self.land(*key);
        }
        done.len()
    }

    /// Waits for every pending field and lands them all, in the order they were asked for, so
    /// the atlas holds what it would have without jobs. For tests that need the same frame
    /// every run, and loading screens. Returns how many landed.
    pub fn wait_fields(&mut self) -> usize {
        for p in self.pending.values() {
            p.job.wait();
        }
        self.collect_fields()
    }

    /// Fields on jobs not yet landed.
    pub fn pending_fields(&self) -> usize {
        self.pending.len()
    }

    /// Makes fields on `jobs` from now on (`None`: where they are asked for). With prewarm
    /// on, the loaded fonts' printable ASCII fields are asked for at once.
    pub fn set_field_jobs(&mut self, jobs: Option<Arc<JobSystem>>) {
        self.jobs = jobs;
        if self.prewarm && self.jobs.is_some() {
            for font in 0..self.fonts.len() {
                self.prewarm_fields(FontId(font as u16));
            }
        }
    }

    pub fn has_field_jobs(&self) -> bool {
        self.jobs.is_some()
    }

    /// `ui.msdf.prewarm`: with a job pool, a font's printable ASCII fields are made on jobs as
    /// it loads. On by default.
    pub fn set_field_prewarm(&mut self, on: bool) {
        self.prewarm = on;
    }

    pub fn field_prewarm(&self) -> bool {
        self.prewarm
    }

    /// Asks for the fields of `font`'s printable ASCII glyphs at background priority, on the
    /// job pool. Without a pool it asks for none: making them inline would stall the caller.
    /// Returns how many were newly asked for.
    pub fn prewarm_fields(&mut self, font: FontId) -> usize {
        if self.jobs.is_none() {
            return 0;
        }
        let Some(f) = self.fonts.get(usize::from(font.0)) else {
            return 0;
        };
        let charmap = f.as_ref().charmap();
        let ids: BTreeSet<u16> = PREWARM
            .map(|ch| charmap.map(ch))
            .filter(|id| *id != 0)
            .collect();
        let mut asked = 0;
        for id in ids {
            let known = self.atlas.glyphs.contains_key(&(font, id, FIELD_KEY))
                || self.pending.contains_key(&(font, id));
            if !known {
                self.ask_field(font, id, TaskPriority::Background);
                asked += 1;
            }
        }
        asked
    }

    pub fn field_stats(&self) -> FieldStats {
        FieldStats {
            inline: self.inline_fields,
            on_jobs: self.job_fields,
            pending: self.pending.len(),
            evictions: self.atlas.evictions,
        }
    }

    /// Notes that a run drew bitmaps while a field it needs is pending.
    pub(crate) fn note_awaiting(&mut self) {
        self.awaiting = true;
    }

    /// Whether a run drew bitmaps for a pending field since the last call.
    pub(crate) fn take_awaiting(&mut self) -> bool {
        std::mem::take(&mut self.awaiting)
    }

    /// Moves the atlas's use clock on: pages touched from now on count as newer than any
    /// before. A tree calls it once a frame.
    pub fn begin_frame(&mut self) {
        self.atlas.clock += 1;
    }

    /// Marks the pages `cmds` draw from as used now, so eviction leaves them to last.
    pub fn touch_pages(&mut self, cmds: &[DrawCmd]) {
        for cmd in cmds {
            match cmd {
                DrawCmd::Glyph { page, .. }
                | DrawCmd::GlyphShadow { page, .. }
                | DrawCmd::FieldGlyph { page, .. } => self.atlas.touch(*page),
                _ => {}
            }
        }
    }

    /// The outline of a glyph at [`FIELD_EM_PX`], unhinted, as a [`Shape`] in field texels,
    /// with the field's box: `(shape, left, top, width, height)`.
    fn field_shape(&mut self, font: FontId, id: u16) -> Option<(Shape, i32, i32, u32, u32)> {
        let font_data = self.fonts.get(usize::from(font.0))?;
        let mut scaler = self
            .scale
            .builder(font_data.as_ref())
            .size(FIELD_EM_PX)
            .hint(false)
            .build();
        let outline = scaler.scale_outline(id)?;
        let points = outline.points();
        if points.is_empty() {
            return None;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in points {
            x0 = x0.min(p.x);
            y0 = y0.min(p.y);
            x1 = x1.max(p.x);
            y1 = y1.max(p.y);
        }
        let pad = (FIELD_RANGE * 0.5).ceil();
        let left = x0.floor() - pad;
        let top = y1.ceil() + pad;
        let w = x1.ceil() + pad - left;
        let h = top - (y0.floor() - pad);
        if !(w >= 1.0 && h >= 1.0 && w < ATLAS_PAGE as f32 && h < ATLAS_PAGE as f32) {
            return None;
        }
        // Outline points are y up from the baseline; the field's texels are y down from `top`.
        let at = |p: &swash::zeno::Point| (f64::from(p.x - left), f64::from(top - p.y));
        let mut shape = Shape::new();
        let mut i = 0;
        for verb in outline.verbs() {
            use swash::zeno::Verb;
            let need = match verb {
                Verb::MoveTo | Verb::LineTo => 1,
                Verb::QuadTo => 2,
                Verb::CurveTo => 3,
                Verb::Close => 0,
            };
            if i + need > points.len() {
                return None;
            }
            match verb {
                Verb::MoveTo => shape.move_to(at(&points[i])),
                Verb::LineTo => shape.line_to(at(&points[i])),
                Verb::QuadTo => shape.quad_to(at(&points[i]), at(&points[i + 1])),
                Verb::CurveTo => {
                    shape.cubic_to(at(&points[i]), at(&points[i + 1]), at(&points[i + 2]))
                }
                Verb::Close => shape.close(),
            }
            i += need;
        }
        if shape.is_empty() {
            return None;
        }
        Some((shape, left as i32, top as i32, w as u32, h as u32))
    }

    /// Makes the distance fields of every glyph `text` shapes to in `font` (the chain's head
    /// when `None`) now, so drawing it later does not, and waits for them (on the job pool's
    /// workers when one is set). A game calls this behind a loading screen for its large text.
    /// Returns the number of glyphs that have a field.
    pub fn prepare_fields(&mut self, font: Option<FontId>, text: &str) -> usize {
        let layout = self.layout_in(font, text, FIELD_EM_PX, None, TextAlign::Start);
        for glyph in layout.lines.iter().flat_map(|l| &l.glyphs) {
            self.request_field(glyph.font, glyph.id);
        }
        let mut made = 0;
        for glyph in layout.lines.iter().flat_map(|l| &l.glyphs) {
            if self.field_glyph(glyph.font, glyph.id).is_some() {
                made += 1;
            }
        }
        made
    }

    fn rasterize_bitmap(&mut self, font: FontId, cell: u16, scale: u32) -> Option<AtlasGlyph> {
        let face = self.bitmap(font)?;
        if u32::from(cell) >= face.cells {
            return None;
        }
        let [cx, cy, gw, gh] = face.grid.cell(u32::from(cell));
        let (w, h) = (gw * scale, gh * scale);
        let mut data = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            let row = ((cy + y / scale) * face.width + cx) as usize;
            data.extend((0..w).map(|x| face.coverage[row + (x / scale) as usize]));
        }
        if data.iter().all(|c| *c == 0) {
            return None;
        }
        let (page, x, y) = self.atlas.insert(1, w, h, &data)?;
        Some(AtlasGlyph {
            page,
            x,
            y,
            w,
            h,
            left: 0,
            top: h as i32,
        })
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
        let (page, x, y) = self.atlas.insert(1, w, h, &image.data)?;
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
    use crate::draw::field_coverage;
    use crate::geom::Rect;

    /// The engine's UI font, under `engine/content/fonts/`.
    pub(crate) fn font_path() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts/Ubuntu-Light.ttf")
    }

    pub(crate) fn text_system() -> TextSystem {
        let mut text = TextSystem::new();
        text.load_font(&font_path()).expect("engine font");
        text
    }

    /// The glyphs of a string in the engine font.
    fn glyph_ids(text: &mut TextSystem, s: &str) -> Vec<(FontId, u16)> {
        let layout = text.layout(s, 20.0, None, TextAlign::Start);
        layout.lines[0]
            .glyphs
            .iter()
            .map(|g| (g.font, g.id))
            .collect()
    }

    const FIELD_SAMPLE: &str = "AaBgHkMQRSWx@&8%ilj";

    /// Draws each glyph from its field at `size` and compares it, pixel by pixel, with swash's
    /// unhinted coverage of the outline at that size. Returns the mean error over pixels
    /// either one inks, and the worst.
    fn field_error(text: &mut TextSystem, sample: &str, size: f32) -> (f32, f32) {
        let ids = glyph_ids(text, sample);
        let (mut sum, mut n, mut worst) = (0.0f32, 0u32, 0.0f32);
        for (font, id) in ids {
            let entry = text
                .field_glyph(font, id)
                .expect("every Latin glyph has a field");
            let mut scaler = text
                .scale
                .builder(text.fonts[usize::from(font.0)].as_ref())
                .size(size)
                .hint(false)
                .build();
            let image = Render::new(&[Source::Outline])
                .format(Format::Alpha)
                .render(&mut scaler, id)
                .expect("ink");
            let (iw, ih) = (image.placement.width as i32, image.placement.height as i32);
            let (il, it) = (image.placement.left, image.placement.top);
            let reference = |x: i32, y: i32| {
                let (i, j) = (x - il, y + it);
                if i < 0 || j < 0 || i >= iw || j >= ih {
                    0.0
                } else {
                    f32::from(image.data[(j * iw + i) as usize]) / 255.0
                }
            };
            let k = size / FIELD_EM_PX;
            let rect = Rect::new(
                entry.left as f32 * k,
                -entry.top as f32 * k,
                entry.w as f32 * k,
                entry.h as f32 * k,
            );
            let uv = Rect::new(
                entry.x as f32,
                entry.y as f32,
                entry.w as f32,
                entry.h as f32,
            );
            let page = &text.atlas().pages()[usize::from(entry.page)];
            for y in rect.y.floor() as i32..rect.bottom().ceil() as i32 {
                for x in rect.x.floor() as i32..rect.right().ceil() as i32 {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    let field = if rect.contains(px, py) {
                        field_coverage(rect, uv, FIELD_RANGE, 0.0, px, py, |u, v| page.texel(u, v))
                    } else {
                        0.0
                    };
                    let want = reference(x, y);
                    if field > 0.0 || want > 0.0 {
                        let e = (field - want).abs();
                        sum += e;
                        n += 1;
                        worst = worst.max(e);
                    }
                }
            }
        }
        (sum / n.max(1) as f32, worst)
    }

    /// Every printable ASCII glyph of the engine font has a field (UI-19: `K` and `N` had none,
    /// their notches and spikes thinner than a texel looking like edges inside the fill), and
    /// each, on its own, draws within the sample's bounds at every size.
    #[test]
    fn every_printable_ascii_glyph_has_a_good_field() {
        let mut text = text_system();
        let ascii: String = ('!'..='~').collect();
        assert_eq!(text.prepare_fields(None, &ascii), ascii.chars().count());
        for c in ascii.chars() {
            for size in [24.0, 48.0, 96.0, 200.0] {
                let (mean, worst) = field_error(&mut text, &c.to_string(), size);
                assert!(mean < 0.06, "{c:?} at {size} px: mean error {mean}");
                assert!(
                    worst < 0.65,
                    "{c:?} at {size} px: a stray pixel, error {worst}"
                );
            }
        }
        for c in ['K', 'N', '*'] {
            for size in [24.0, 48.0, 96.0, 200.0] {
                let (mean, worst) = field_error(&mut text, &c.to_string(), size);
                eprintln!("{c} at {size} px: mean {mean:.4}, worst {worst:.3}");
            }
        }
    }

    #[test]
    fn field_glyphs_match_the_outline_at_every_size() {
        let mut text = text_system();
        for size in [24.0, 48.0, 96.0, 200.0] {
            let (mean, worst) = field_error(&mut text, FIELD_SAMPLE, size);
            eprintln!("{size} px: mean {mean:.4}, worst {worst:.3}");
            assert!(mean < 0.04, "{size} px: mean error {mean}");
            // Edges near a junction move by up to a few tenths of a pixel at 200 px; a hole or a
            // stray blot would be near 1.
            assert!(worst < 0.65, "{size} px: a stray pixel, error {worst}");
        }
        // One field per glyph serves every size, and preparing them again makes none.
        let before = text.atlas().revision();
        assert_eq!(
            text.prepare_fields(None, FIELD_SAMPLE),
            FIELD_SAMPLE.chars().count()
        );
        assert_eq!(text.atlas().revision(), before);
        let fields = text
            .atlas()
            .pages()
            .iter()
            .filter(|p| p.channels() == 4)
            .count();
        assert_eq!(fields, 1);
    }

    #[test]
    fn field_bytes_do_not_depend_on_the_order_glyphs_are_made_in() {
        let mut a = text_system();
        let mut b = text_system();
        let ids = glyph_ids(&mut a, FIELD_SAMPLE);
        for (font, id) in &ids {
            a.field_glyph(*font, *id);
        }
        for (font, id) in ids.iter().rev() {
            b.field_glyph(*font, *id);
        }
        for (font, id) in &ids {
            let (ea, eb) = (
                a.field_glyph(*font, *id).unwrap(),
                b.field_glyph(*font, *id).unwrap(),
            );
            assert_eq!((ea.w, ea.h, ea.left, ea.top), (eb.w, eb.h, eb.left, eb.top));
            let pa =
                a.atlas().pages()[usize::from(ea.page)].region_pixels([ea.x, ea.y, ea.w, ea.h]);
            let pb =
                b.atlas().pages()[usize::from(eb.page)].region_pixels([eb.x, eb.y, eb.w, eb.h]);
            assert_eq!(pa, pb, "glyph {id}");
            assert_eq!(pa.len(), (ea.w * ea.h * 4) as usize);
        }
    }

    #[test]
    fn the_threshold_and_text_rendering_pick_fields() {
        let mut text = text_system();
        let font = FontId(0);
        assert!(!text.uses_field(font, 23.0, TextRendering::Auto));
        assert!(text.uses_field(font, 24.0, TextRendering::Auto));
        assert!(text.uses_field(font, 8.0, TextRendering::Geometric));
        assert!(!text.uses_field(font, 96.0, TextRendering::Hinted));
        text.set_field_min_px(40.0);
        assert!(!text.uses_field(font, 24.0, TextRendering::Auto));
        let cell = vec![0u8; 8 * 8 * 4];
        let desc = BitmapFontDesc {
            glyph_w: 8,
            glyph_h: 8,
            columns: 1,
            first_char: 'A',
            map: Vec::new(),
        };
        let pixel = text.add_bitmap_font("pixel", desc, &cell).unwrap();
        assert!(!text.uses_field(pixel, 64.0, TextRendering::Geometric));
        assert_eq!(text.field_glyph(pixel, 0), None);
        let space = glyph_ids(&mut text, "a b")[1];
        assert_eq!(text.field_glyph(space.0, space.1), None, "no ink");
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

    /// UI-22: the engine's monospace font is found by `font-family: monospace` and lays out
    /// with equal advances, while `monospace` with no monospaced font keeps the chain's head.
    #[test]
    fn monospace_picks_the_monospaced_font_and_its_advances_are_equal() {
        let mut text = text_system();
        let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(
            !text.is_monospace(FontId(0)),
            "the engine font is proportional"
        );
        assert_eq!(
            text.find_font(&names(&["monospace"]), None),
            None,
            "no monospaced font: the head"
        );
        let mono = text
            .load_font(
                &Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../content/fonts/JetBrainsMono-Regular.ttf"),
            )
            .unwrap();
        assert!(text.is_monospace(mono));
        assert_eq!(text.font_family(mono), Some("JetBrains Mono"));
        assert_eq!(text.find_font(&names(&["monospace"]), None), Some(mono));
        assert_eq!(
            text.find_font(&names(&["Nope", "monospace", "Ubuntu"]), Some(700)),
            Some(mono),
            "the only weight of the family"
        );
        assert_eq!(
            text.find_font(&names(&["JetBrains Mono"]), None),
            Some(mono)
        );
        assert_eq!(text.find_font(&names(&["sans-serif"]), None), None);

        for size in [13.0, 16.0, 24.0] {
            let line = "il|WM@0 .,_x";
            let layout = text.layout_in(Some(mono), line, size, None, TextAlign::Start);
            let glyphs = &layout.lines[0].glyphs;
            assert_eq!(glyphs.len(), line.chars().count());
            assert!(glyphs.iter().all(|g| g.font == mono));
            let advance = glyphs[1].x - glyphs[0].x;
            assert!(advance > size * 0.4, "{size} px: advance {advance}");
            for pair in glyphs.windows(2) {
                let step = pair[1].x - pair[0].x;
                assert!(
                    (step - advance).abs() < 1e-3,
                    "{size} px: every advance is {advance}, not {step}"
                );
            }
            let proportional = text.layout_in(None, "iiii", size, None, TextAlign::Start);
            let wide = text.layout_in(None, "WWWW", size, None, TextAlign::Start);
            assert!(
                proportional.width < wide.width,
                "the head font is proportional"
            );
        }
    }

    #[test]
    fn fonts_are_found_by_family_full_name_and_weight() {
        let mut text = text_system();
        let data = std::fs::read(font_path()).unwrap();
        let second = text.add_font("display", data).unwrap();
        let head = FontId(0);
        assert_eq!(text.font_family(head), Some("Ubuntu"));
        assert_eq!(text.font_weight(head), Some(300));
        let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();

        assert_eq!(
            text.find_font(&[], None),
            None,
            "no family: the chain's head"
        );
        assert_eq!(text.find_font(&names(&["display"]), None), Some(second));
        assert_eq!(
            text.find_font(&names(&["Ubuntu-Light"]), None),
            Some(head),
            "the file stem it was loaded from"
        );
        assert_eq!(text.find_font(&names(&["ubuntu light"]), None), Some(head));
        assert_eq!(
            text.find_font(&names(&["Nope", "sans-serif", "Ubuntu"]), Some(700)),
            Some(head),
            "unknown and generic names are skipped; equal weights keep chain order"
        );
        assert_eq!(text.find_font(&names(&["Nope"]), None), None);
        assert_eq!(text.find_font(&[], Some(300)), Some(head));

        // The picked font shapes the text and gives the line its metrics.
        let picked = text.layout_in(Some(second), "Hi", 20.0, None, TextAlign::Start);
        assert!(picked.lines[0].glyphs.iter().all(|g| g.font == second));
        let plain = text.layout("Hi", 20.0, None, TextAlign::Start);
        assert!(plain.lines[0].glyphs.iter().all(|g| g.font == head));
        assert_eq!(picked.width, plain.width);
        assert_eq!(
            text.line_height_in(Some(second), 20.0),
            text.line_height(20.0)
        );
        let unknown = text.layout_in(Some(FontId(9)), "Hi", 20.0, None, TextAlign::Start);
        assert!(
            Rc::ptr_eq(&unknown, &plain),
            "an unknown font is the chain's head"
        );
    }
}
