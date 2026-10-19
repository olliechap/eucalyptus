//! `mer_tilemap`: grids of tiles for 2D worlds. A [`TileSet`] cuts an image into tiles and gives
//! each tile flags the game defines (solid, grass, water, a ledge) and optional animation
//! frames. [`Metatiles`] group tiles into larger stamps (blocks of 2x2 or 4x4 tiles, as many 2D
//! games store their maps), and a [`TileLayer`] is a rectangle of tiles, built directly or by
//! expanding a grid of metatiles. A [`TilePattern`] repeats a small grid forever, for the border
//! drawn around a map.
//!
//! The crate does no drawing. [`TileLayer::visible`] and [`TilePattern::visible`] list the tiles
//! a pixel rectangle sees, with their pixel positions, and [`TileSet::source_rect`] says where
//! each tile is in its image, so a game hands them to whatever draws its sprites (the
//! renderer's canvas, for one).

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// A tile's index in its [`TileSet`].
pub type TileId = u16;

/// The tile format this build reads.
pub const TILESET_VERSION: u16 = 1;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum TilemapError {
    #[error("tileset {name}: {message}")]
    TileSet { name: String, message: String },
    #[error("tileset version {0} is newer than this build reads ({TILESET_VERSION})")]
    Version(u16),
    #[error("metatiles: {0}")]
    Metatiles(String),
    #[error("layer: {0}")]
    Layer(String),
}

/// A rectangle in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PixelRect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl PixelRect {
    pub const fn new(x: i32, y: i32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }
}

/// One tile a view sees: its column and row in the layer (or pattern), the tile shown there
/// (animation already applied), and the pixel position of its top-left corner relative to the
/// view's top-left corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileDraw {
    pub col: i32,
    pub row: i32,
    pub tile: TileId,
    pub x: i32,
    pub y: i32,
}

/// A tile shown as a cycle of frames: every `ticks_per_frame` ticks the next tile of `frames`
/// is drawn in its place. Frames are tiles of the same set, often stored past the tiles maps
/// use.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileAnimation {
    pub tile: TileId,
    pub frames: Vec<TileId>,
    pub ticks_per_frame: u32,
}

/// An image cut into equal tiles, row by row, with per-tile flags and animations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileSet {
    #[serde(default = "version_one")]
    pub version: u16,
    pub name: String,
    /// The image's content path.
    pub image: String,
    pub tile_width: u32,
    pub tile_height: u32,
    /// Tiles per row of the image.
    pub columns: u32,
    /// Tiles in the image.
    pub count: u32,
    /// Flags per tile, as the game defines them. A tile past the end has none.
    #[serde(default)]
    pub flags: Vec<u32>,
    #[serde(default)]
    pub animations: Vec<TileAnimation>,
}

fn version_one() -> u16 {
    1
}

impl TileSet {
    /// A set of `count` tiles of `tile_width` by `tile_height`, `columns` to a row, with no
    /// flags or animations.
    pub fn new(
        name: impl Into<String>,
        image: impl Into<String>,
        tile_width: u32,
        tile_height: u32,
        columns: u32,
        count: u32,
    ) -> Self {
        Self {
            version: TILESET_VERSION,
            name: name.into(),
            image: image.into(),
            tile_width,
            tile_height,
            columns,
            count,
            flags: Vec::new(),
            animations: Vec::new(),
        }
    }

    /// Checks sizes, flags and animations, so a bad file fails when it loads rather than when
    /// a tile draws.
    pub fn validate(&self) -> Result<(), TilemapError> {
        let err = |message: String| TilemapError::TileSet {
            name: self.name.clone(),
            message,
        };
        if self.version > TILESET_VERSION {
            return Err(TilemapError::Version(self.version));
        }
        if self.tile_width == 0 || self.tile_height == 0 || self.columns == 0 {
            return Err(err("tile size and columns must be above 0".into()));
        }
        if self.count > u32::from(TileId::MAX) + 1 {
            return Err(err(format!(
                "{} tiles is more than a TileId holds",
                self.count
            )));
        }
        if self.flags.len() > self.count as usize {
            return Err(err(format!(
                "{} flags for {} tiles",
                self.flags.len(),
                self.count
            )));
        }
        for anim in &self.animations {
            if anim.frames.is_empty() || anim.ticks_per_frame == 0 {
                return Err(err(format!(
                    "tile {} animates with no frames or zero ticks per frame",
                    anim.tile
                )));
            }
            if let Some(bad) = std::iter::once(anim.tile)
                .chain(anim.frames.iter().copied())
                .find(|&t| u32::from(t) >= self.count)
            {
                return Err(err(format!(
                    "animation of tile {} names tile {bad}",
                    anim.tile
                )));
            }
        }
        Ok(())
    }

    /// Parses a set from RON and validates it.
    pub fn from_ron(text: &str) -> Result<Self, TilemapError> {
        let set: Self = ron::from_str(text).map_err(|e| TilemapError::TileSet {
            name: "?".into(),
            message: e.to_string(),
        })?;
        set.validate()?;
        Ok(set)
    }

    /// The flags of `tile`; 0 for a tile with none.
    pub fn flags(&self, tile: TileId) -> u32 {
        self.flags.get(usize::from(tile)).copied().unwrap_or(0)
    }

    /// Whether `tile` has every bit of `flag`.
    pub fn has(&self, tile: TileId, flag: u32) -> bool {
        self.flags(tile) & flag == flag
    }

    /// Where `tile` is in the image, as x, y, width and height in pixels.
    pub fn source_rect(&self, tile: TileId) -> Option<[u32; 4]> {
        let t = u32::from(tile);
        (t < self.count).then(|| {
            [
                (t % self.columns) * self.tile_width,
                (t / self.columns) * self.tile_height,
                self.tile_width,
                self.tile_height,
            ]
        })
    }

    /// The tile drawn for `tile` at `tick`: a frame of its animation, or itself.
    pub fn frame(&self, tile: TileId, tick: u64) -> TileId {
        match self.animations.iter().find(|a| a.tile == tile) {
            Some(anim) => {
                let step = tick / u64::from(anim.ticks_per_frame);
                anim.frames[(step % anim.frames.len() as u64) as usize]
            }
            None => tile,
        }
    }
}

/// Larger stamps made of tiles: each metatile is `width` by `height` tiles, stored row by row,
/// one metatile after another.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Metatiles {
    pub width: u32,
    pub height: u32,
    pub tiles: Vec<TileId>,
}

impl Metatiles {
    pub fn new(width: u32, height: u32, tiles: Vec<TileId>) -> Result<Self, TilemapError> {
        let per = (width * height) as usize;
        if per == 0 {
            return Err(TilemapError::Metatiles("size must be above 0".into()));
        }
        if !tiles.len().is_multiple_of(per) {
            return Err(TilemapError::Metatiles(format!(
                "{} tiles is not a whole number of {width}x{height} metatiles",
                tiles.len()
            )));
        }
        Ok(Self {
            width,
            height,
            tiles,
        })
    }

    /// How many metatiles there are.
    pub fn count(&self) -> usize {
        let per = (self.width * self.height) as usize;
        self.tiles.len().checked_div(per).unwrap_or(0)
    }

    /// The tile at `dx`, `dy` inside metatile `meta`.
    pub fn tile(&self, meta: u16, dx: u32, dy: u32) -> Option<TileId> {
        if dx >= self.width || dy >= self.height || usize::from(meta) >= self.count() {
            return None;
        }
        let per = (self.width * self.height) as usize;
        self.tiles
            .get(usize::from(meta) * per + (dy * self.width + dx) as usize)
            .copied()
    }

    /// The tiles of metatile `meta` as a pattern, for a repeating border.
    pub fn pattern(&self, meta: u16) -> Option<TilePattern> {
        let mut tiles = Vec::with_capacity((self.width * self.height) as usize);
        for dy in 0..self.height {
            for dx in 0..self.width {
                tiles.push(self.tile(meta, dx, dy)?);
            }
        }
        Some(TilePattern {
            width: self.width,
            height: self.height,
            tiles,
        })
    }
}

/// A rectangle of tiles, row by row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileLayer {
    pub width: u32,
    pub height: u32,
    pub tiles: Vec<TileId>,
}

impl TileLayer {
    /// A layer of `width` by `height` tiles, all `fill`.
    pub fn filled(width: u32, height: u32, fill: TileId) -> Self {
        Self {
            width,
            height,
            tiles: vec![fill; (width * height) as usize],
        }
    }

    pub fn new(width: u32, height: u32, tiles: Vec<TileId>) -> Result<Self, TilemapError> {
        if tiles.len() != (width * height) as usize {
            return Err(TilemapError::Layer(format!(
                "{width}x{height} needs {} tiles, got {}",
                width * height,
                tiles.len()
            )));
        }
        Ok(Self {
            width,
            height,
            tiles,
        })
    }

    /// Expands a grid of `blocks_wide` by `blocks_high` metatile ids into tiles.
    pub fn from_metatiles(
        blocks: &[u16],
        blocks_wide: u32,
        blocks_high: u32,
        metatiles: &Metatiles,
    ) -> Result<Self, TilemapError> {
        if blocks.len() != (blocks_wide * blocks_high) as usize {
            return Err(TilemapError::Layer(format!(
                "{blocks_wide}x{blocks_high} metatiles needs {} ids, got {}",
                blocks_wide * blocks_high,
                blocks.len()
            )));
        }
        let (mw, mh) = (metatiles.width, metatiles.height);
        let mut layer = Self::filled(blocks_wide * mw, blocks_high * mh, 0);
        for by in 0..blocks_high {
            for bx in 0..blocks_wide {
                let meta = blocks[(by * blocks_wide + bx) as usize];
                for dy in 0..mh {
                    for dx in 0..mw {
                        let tile = metatiles.tile(meta, dx, dy).ok_or_else(|| {
                            TilemapError::Layer(format!(
                                "metatile {meta} at {bx},{by} is past the {} there are",
                                metatiles.count()
                            ))
                        })?;
                        layer.tiles[((by * mh + dy) * layer.width + bx * mw + dx) as usize] = tile;
                    }
                }
            }
        }
        Ok(layer)
    }

    /// The tile at `col`, `row`, or `None` outside the layer.
    pub fn get(&self, col: i32, row: i32) -> Option<TileId> {
        if col < 0 || row < 0 || col as u32 >= self.width || row as u32 >= self.height {
            return None;
        }
        self.tiles
            .get((row as u32 * self.width + col as u32) as usize)
            .copied()
    }

    /// Sets the tile at `col`, `row`. Returns false outside the layer.
    pub fn set(&mut self, col: i32, row: i32, tile: TileId) -> bool {
        if col < 0 || row < 0 || col as u32 >= self.width || row as u32 >= self.height {
            return false;
        }
        self.tiles[(row as u32 * self.width + col as u32) as usize] = tile;
        true
    }

    /// The tiles of this layer that `view` sees, when the layer's top-left corner is at
    /// `origin` in the same pixel space, with `set`'s tile size and animations at `tick`.
    pub fn visible(
        &self,
        set: &TileSet,
        view: PixelRect,
        origin: (i32, i32),
        tick: u64,
    ) -> Vec<TileDraw> {
        let (tw, th) = (set.tile_width as i32, set.tile_height as i32);
        let range = tile_range(view, origin, tw, th);
        let (c0, c1) = (range.0.max(0), range.1.min(self.width as i32));
        let (r0, r1) = (range.2.max(0), range.3.min(self.height as i32));
        let mut out = Vec::new();
        for row in r0..r1 {
            for col in c0..c1 {
                if let Some(tile) = self.get(col, row) {
                    out.push(TileDraw {
                        col,
                        row,
                        tile: set.frame(tile, tick),
                        x: origin.0 + col * tw - view.x,
                        y: origin.1 + row * th - view.y,
                    });
                }
            }
        }
        out
    }
}

/// A small grid of tiles repeated without end in every direction, such as the border around
/// a map.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TilePattern {
    pub width: u32,
    pub height: u32,
    pub tiles: Vec<TileId>,
}

impl TilePattern {
    /// The tile at any column and row.
    pub fn get(&self, col: i32, row: i32) -> Option<TileId> {
        if self.width == 0 || self.height == 0 {
            return None;
        }
        let c = col.rem_euclid(self.width as i32) as u32;
        let r = row.rem_euclid(self.height as i32) as u32;
        self.tiles.get((r * self.width + c) as usize).copied()
    }

    /// Every tile `view` sees, with the pattern's cell (0, 0) at `origin`.
    pub fn visible(
        &self,
        set: &TileSet,
        view: PixelRect,
        origin: (i32, i32),
        tick: u64,
    ) -> Vec<TileDraw> {
        let (tw, th) = (set.tile_width as i32, set.tile_height as i32);
        let (c0, c1, r0, r1) = tile_range(view, origin, tw, th);
        let mut out = Vec::new();
        for row in r0..r1 {
            for col in c0..c1 {
                if let Some(tile) = self.get(col, row) {
                    out.push(TileDraw {
                        col,
                        row,
                        tile: set.frame(tile, tick),
                        x: origin.0 + col * tw - view.x,
                        y: origin.1 + row * th - view.y,
                    });
                }
            }
        }
        out
    }
}

/// The columns and rows (start inclusive, end exclusive) a view overlaps, for tiles of `tw` by
/// `th` starting at `origin`.
fn tile_range(view: PixelRect, origin: (i32, i32), tw: i32, th: i32) -> (i32, i32, i32, i32) {
    let left = view.x - origin.0;
    let top = view.y - origin.1;
    let c0 = left.div_euclid(tw);
    let r0 = top.div_euclid(th);
    let c1 = (left + view.w as i32 + tw - 1).div_euclid(tw);
    let r1 = (top + view.h as i32 + th - 1).div_euclid(th);
    (c0, c1, r0, r1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set() -> TileSet {
        let mut set = TileSet::new("test", "tiles.png", 8, 8, 4, 8);
        set.flags = vec![0, 1, 1, 2];
        set.animations = vec![TileAnimation {
            tile: 3,
            frames: vec![3, 6, 7],
            ticks_per_frame: 10,
        }];
        set
    }

    #[test]
    fn tiles_know_their_flags_place_in_the_image_and_animation() {
        let set = set();
        set.validate().unwrap();
        assert!(set.has(1, 1));
        assert!(!set.has(0, 1));
        assert_eq!(set.flags(7), 0);
        assert_eq!(set.source_rect(5), Some([8, 8, 8, 8]));
        assert_eq!(set.source_rect(8), None);
        assert_eq!(set.frame(3, 0), 3);
        assert_eq!(set.frame(3, 10), 6);
        assert_eq!(set.frame(3, 25), 7);
        assert_eq!(set.frame(3, 30), 3);
        assert_eq!(set.frame(2, 30), 2);
    }

    #[test]
    fn bad_sets_fail_when_they_load() {
        let mut bad = set();
        bad.animations[0].frames.push(99);
        assert!(bad.validate().is_err());
        let mut bad = set();
        bad.flags = vec![0; 9];
        assert!(bad.validate().is_err());
        let mut bad = set();
        bad.columns = 0;
        assert!(bad.validate().is_err());
        let text = ron::to_string(&set()).unwrap();
        let back: TileSet = ron::from_str(&text).unwrap();
        assert_eq!(back, set());
    }

    #[test]
    fn metatiles_expand_into_a_layer() {
        // Two 2x2 metatiles: 0 is all tile 0, 1 is 1 2 / 3 4.
        let meta = Metatiles::new(2, 2, vec![0, 0, 0, 0, 1, 2, 3, 4]).unwrap();
        assert_eq!(meta.count(), 2);
        let layer = TileLayer::from_metatiles(&[1, 0, 0, 1], 2, 2, &meta).unwrap();
        assert_eq!((layer.width, layer.height), (4, 4));
        assert_eq!(
            layer.tiles,
            vec![1, 2, 0, 0, 3, 4, 0, 0, 0, 0, 1, 2, 0, 0, 3, 4]
        );
        assert_eq!(layer.get(-1, 0), None);
        assert!(TileLayer::from_metatiles(&[5], 1, 1, &meta).is_err());
        assert!(Metatiles::new(2, 2, vec![0; 5]).is_err());
    }

    #[test]
    fn a_view_sees_only_the_tiles_it_overlaps_at_their_pixels() {
        let set = set();
        let layer = TileLayer::new(4, 2, vec![0, 1, 2, 3, 4, 5, 6, 7]).unwrap();
        // A 10x8 view at (4, 0) over a layer at (0, 0): columns 0 to 1, row 0.
        let seen = layer.visible(&set, PixelRect::new(4, 0, 10, 8), (0, 0), 0);
        assert_eq!(
            seen,
            vec![
                TileDraw {
                    col: 0,
                    row: 0,
                    tile: 0,
                    x: -4,
                    y: 0
                },
                TileDraw {
                    col: 1,
                    row: 0,
                    tile: 1,
                    x: 4,
                    y: 0
                },
            ]
        );
        // The layer moved left of the view's edge: nothing past its right side.
        assert!(layer
            .visible(&set, PixelRect::new(0, 0, 8, 8), (-64, 0), 0)
            .is_empty());
        // Animation applies.
        let seen = layer.visible(&set, PixelRect::new(24, 0, 8, 8), (0, 0), 10);
        assert_eq!(seen[0].tile, 6);
    }

    #[test]
    fn a_pattern_repeats_in_every_direction() {
        let set = set();
        let meta = Metatiles::new(2, 1, vec![1, 2]).unwrap();
        let pattern = meta.pattern(0).unwrap();
        assert_eq!(pattern.get(-1, 5), Some(2));
        assert_eq!(pattern.get(2, -3), Some(1));
        let seen = pattern.visible(&set, PixelRect::new(-8, 0, 16, 8), (0, 0), 0);
        assert_eq!(seen.iter().map(|d| d.tile).collect::<Vec<_>>(), vec![2, 1]);
        assert_eq!(seen[0].x, 0);
    }
}
