//! `euc_tilemap`: grids of tiles for 2D worlds. A [`TileSet`] cuts an image into tiles and gives
//! each tile flags the game defines (solid, grass, water, a ledge) and optional animation
//! frames. [`Metatiles`] group tiles into larger stamps (blocks of 2x2 or 4x4 tiles, as many 2D
//! games store their maps), and a [`TileLayer`] is a rectangle of tiles, built directly or by
//! expanding a grid of metatiles. A [`TilePattern`] repeats a small grid forever, for the border
//! drawn around a map. A [`TileMap`] stacks named layers in a draw order, each with its own
//! parallax, and splits what they show into the tiles drawn below sprites and those drawn above
//! them ([`DrawPass`]).
//!
//! The crate does no drawing. [`TileLayer::visible`] and [`TilePattern::visible`] list the tiles
//! a pixel rectangle sees, with their pixel positions, and [`TileSet::source_rect`] says where
//! each tile is in its image, so a game hands them to whatever draws its sprites (the
//! renderer's canvas, for one).
//!
//! For collision, a [`CollisionWorld`] holds grids of cell values (from an image channel or a
//! tile layer) whose meaning is the game's [`CellClasses`] table, in chunks, beside solid
//! oriented [`Blocker`]s, and answers kinematic queries against them: `move_circle`, `raycast`,
//! `line_of_sight`, `class_at` and `path_cost`. An [`ExploreMask`] records what has been seen,
//! for fog of war, optionally limited by a collision world's line of sight.
//!
//! A map's [`ObjectLayer`]s hold points, rectangles and polygons with the game's kinds and
//! properties (where things start, areas that trigger, wall outlines off the grid); those
//! marked solid become blockers through [`TileMap::add_solids`], polygons as exact
//! [`ConvexBlocker`] pieces.
//!
//! A map larger than memory is cooked as a chunked map ([`write_chunked`], `.tilechunks`): its
//! large layers cut into square chunks a [`StreamedTileMap`] reads by byte range through
//! `euc_io` around the game's views (TILE-05). It draws what is resident as the whole map would,
//! and feeds a collision world's streamed regions from the same chunks; a game holds its fixed
//! tick until [`StreamedTileMap::ready`] says the chunks the tick can read are in. A game edits
//! its cells at run time ([`StreamedTileMap::set_tile`]); the edits outlive their chunks and go
//! in a save as [`TileEdits`] (TILE-17), and layers held whole take them too (TILE-20).

#![forbid(unsafe_code)]

#[cfg(feature = "tools")]
pub mod agent_surface;
mod asset;
#[cfg(test)]
mod asset_tests;
mod chunk_io;
mod chunked;
#[cfg(test)]
mod chunked_tests;
mod collision;
mod convex;
mod explore;
mod objects;
#[cfg(test)]
mod objects_tests;
mod polygon;
mod query;
#[cfg(test)]
mod query_tests;
#[cfg(test)]
mod scope_tests;
mod stream;
#[cfg(test)]
mod stream_tests;
mod tile_edits;
#[cfg(test)]
mod tile_edits_tests;
mod tile_stream;
#[cfg(test)]
mod tile_stream_tests;

#[cfg(feature = "tools")]
pub use agent_surface::TilemapSurface;
pub use asset::{TileMapAsset, ValueLayer, MAP_ASSET_VERSION, WORLD_MAPS_LAYER, WORLD_MAP_KIND};
pub use chunk_io::{
    ChunkSource, ChunkedMapOpen, IoChunkReads, IoChunks, MemoryChunkSource, TILE_CHUNK_TAG,
};
pub use chunked::{
    write_chunked, write_chunked_from, ChunkFill, ChunkKey, ChunkOptions, ChunkedMap, LayerRef,
    StreamedLayer, MAX_META_BYTES, TILE_CHUNKS_EXTENSION, TILE_CHUNKS_MAGIC, TILE_CHUNKS_VERSION,
};
pub use collision::{
    Blocker, BlockerId, BlockerScope, CellClass, CellClasses, CellGrid, CollisionWorld, Moved,
    RayHit,
};
pub use convex::{ConvexBlocker, MAX_CONVEX_POINTS};
pub use explore::{
    EdgeNoise, ExploreMark, ExploreMask, ExploreSnapshot, MAX_EXPLORE_CHUNK,
    MAX_REVEAL_RADIUS_CELLS,
};
pub use objects::{
    MapObject, ObjectBlockers, ObjectId, ObjectLayer, ObjectPlacement, ObjectShape, PropertyValue,
};
pub use polygon::{convex_pieces, MAX_POLYGON_POINTS};
pub use query::{overlap_arc, overlap_circle, Body, BodyHit, Sector};
pub use stream::{RegionLoad, StreamChanges, StreamedGrid, StreamedRegions, MAX_STREAM_SPAN};
pub use tile_edits::{LayerEdits, TileEdits};
pub use tile_stream::{
    CellRead, StreamMargins, StreamedTileMap, TileStreamChanges, TileStreamStats, STREAM_BUDGET_MB,
    STREAM_EDITS_MB, STREAM_MAX_REQUESTS,
};

use std::collections::BTreeMap;

use euc_reflect::settings::SettingValue;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// `tile.animate`: plays tile animations. Off draws each animated tile's first frame.
pub const ANIMATE: &str = "tile.animate";

/// A tile's index in its [`TileSet`].
pub type TileId = u16;

/// The tile format this build reads.
pub const TILESET_VERSION: u16 = 1;

/// A cell holding this draws nothing (an empty cell of an imported map). A tile set holds at
/// most `EMPTY_TILE` tiles, so it is never a real tile.
pub const EMPTY_TILE: TileId = TileId::MAX;

/// A tile drawn mirrored left to right.
pub const FLIP_X: u8 = 1;
/// A tile drawn mirrored top to bottom.
pub const FLIP_Y: u8 = 2;
/// A tile drawn mirrored across its top-left to bottom-right diagonal (x and y swapped),
/// applied before [`FLIP_X`] and [`FLIP_Y`], as Tiled does: with them it gives the quarter
/// turns.
pub const FLIP_DIAGONAL: u8 = 4;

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
    #[error("cell grid: {0}")]
    Grid(String),
    #[error("exploration mask: {0}")]
    Explore(String),
    #[error("streamed grid: {0}")]
    Stream(String),
    #[error("objects: {0}")]
    Object(String),
    #[error("map: {0}")]
    Map(String),
    #[error("tile chunks: {0}")]
    Chunks(String),
    #[error("tile edit: {0}")]
    Edit(String),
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
/// (animation already applied), the pixel position of its top-left corner relative to the
/// view's top-left corner, the index of the tile set it comes from (0 unless drawn by
/// [`TileMap::visible_sets`]) and its flips ([`FLIP_X`], [`FLIP_Y`], [`FLIP_DIAGONAL`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileDraw {
    pub col: i32,
    pub row: i32,
    pub tile: TileId,
    pub x: i32,
    pub y: i32,
    pub set: u16,
    pub flip: u8,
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
    /// Pixels around the tiles at the image's edges.
    #[serde(default)]
    pub margin: u32,
    /// Pixels between neighbouring tiles.
    #[serde(default)]
    pub spacing: u32,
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
            margin: 0,
            spacing: 0,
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
        if self.count > u32::from(EMPTY_TILE) {
            return Err(err(format!(
                "{} tiles is more than a TileId holds (the last id is the empty tile)",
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
                self.margin + (t % self.columns) * (self.tile_width + self.spacing),
                self.margin + (t / self.columns) * (self.tile_height + self.spacing),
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

/// A rectangle of tiles, row by row. A cell holding [`EMPTY_TILE`] draws nothing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileLayer {
    pub width: u32,
    pub height: u32,
    pub tiles: Vec<TileId>,
    /// Empty when no tile is flipped, or one byte of [`FLIP_X`], [`FLIP_Y`] and
    /// [`FLIP_DIAGONAL`] per tile.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flips: Vec<u8>,
}

impl TileLayer {
    /// A layer of `width` by `height` tiles, all `fill`.
    pub fn filled(width: u32, height: u32, fill: TileId) -> Self {
        Self {
            width,
            height,
            tiles: vec![fill; (width * height) as usize],
            flips: Vec::new(),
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
            flips: Vec::new(),
        })
    }

    /// Checks the tiles and flips fill the rectangle.
    pub fn validate(&self) -> Result<(), TilemapError> {
        let cells = u64::from(self.width) * u64::from(self.height);
        if self.tiles.len() as u64 != cells {
            return Err(TilemapError::Layer(format!(
                "{}x{} needs {cells} tiles, got {}",
                self.width,
                self.height,
                self.tiles.len()
            )));
        }
        if !self.flips.is_empty() && self.flips.len() as u64 != cells {
            return Err(TilemapError::Layer(format!(
                "{}x{} needs no flips or {cells}, got {}",
                self.width,
                self.height,
                self.flips.len()
            )));
        }
        if let Some(bad) = self.flips.iter().find(|&&f| f > 7) {
            return Err(TilemapError::Layer(format!(
                "flip value {bad} is not 0 to 7"
            )));
        }
        Ok(())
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

    /// The flips of the tile at `col`, `row`; 0 outside the layer or when none is flipped.
    pub fn flip(&self, col: i32, row: i32) -> u8 {
        if col < 0 || row < 0 || col as u32 >= self.width || row as u32 >= self.height {
            return 0;
        }
        self.flips
            .get((row as u32 * self.width + col as u32) as usize)
            .copied()
            .unwrap_or(0)
    }

    /// Sets the flips of the tile at `col`, `row` (only the low three bits count). Returns
    /// false outside the layer.
    pub fn set_flip(&mut self, col: i32, row: i32, flip: u8) -> bool {
        if col < 0 || row < 0 || col as u32 >= self.width || row as u32 >= self.height {
            return false;
        }
        if self.flips.len() != self.tiles.len() {
            if flip & 7 == 0 {
                return true;
            }
            self.flips = vec![0; self.tiles.len()];
        }
        self.flips[(row as u32 * self.width + col as u32) as usize] = flip & 7;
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
        let mut out = Vec::new();
        self.each_visible(set, view, origin, tick, &mut |draw, _| out.push(draw));
        out
    }

    /// [`visible`](Self::visible), handing each draw and the tile the layer holds there (before
    /// animation) to `f`, in the same order.
    pub(crate) fn each_visible(
        &self,
        set: &TileSet,
        view: PixelRect,
        origin: (i32, i32),
        tick: u64,
        f: &mut dyn FnMut(TileDraw, TileId),
    ) {
        let (tw, th) = (set.tile_width as i32, set.tile_height as i32);
        let (c0, c1, r0, r1) = clipped_range(view, origin, tw, th, self.width, self.height);
        for row in r0..r1 {
            for col in c0..c1 {
                if let Some(tile) = self.get(col, row).filter(|&t| t != EMPTY_TILE) {
                    f(
                        TileDraw {
                            col,
                            row,
                            tile: set.frame(tile, tick),
                            x: origin.0 + col * tw - view.x,
                            y: origin.1 + row * th - view.y,
                            set: 0,
                            flip: self.flip(col, row),
                        },
                        tile,
                    );
                }
            }
        }
    }
}

/// One layer of a [`TileMap`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapLayer {
    pub name: String,
    pub tiles: TileLayer,
    /// Draw order: 0 is the ground, below 0 draws under it, above 0 draws over sprites.
    #[serde(default)]
    pub order: i16,
    /// How far this layer moves with the view, per axis: 1 moves with it, 0.5 half as far.
    #[serde(default = "no_parallax")]
    pub parallax: (f32, f32),
    /// The tile set this layer draws with, as an index into the map's sets
    /// ([`TileMap::visible_sets`]).
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub tileset: u16,
    /// Where the layer's top-left corner is, in pixels from the ground layer's.
    #[serde(default, skip_serializing_if = "is_origin")]
    pub offset: (i32, i32),
    /// A hidden layer draws nothing; its tiles are still data.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
    /// The layer's properties, as the game names them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, PropertyValue>,
}

fn is_zero_u16(v: &u16) -> bool {
    *v == 0
}

pub(crate) fn is_origin(v: &(i32, i32)) -> bool {
    *v == (0, 0)
}

pub(crate) fn is_false(v: &bool) -> bool {
    !*v
}

fn no_parallax() -> (f32, f32) {
    (1.0, 1.0)
}

impl MapLayer {
    /// A ground-order layer with no parallax.
    pub fn new(name: impl Into<String>, tiles: TileLayer, order: i16) -> Self {
        Self {
            name: name.into(),
            tiles,
            order,
            parallax: no_parallax(),
            tileset: 0,
            offset: (0, 0),
            hidden: false,
            properties: BTreeMap::new(),
        }
    }
}

/// Which half of a frame a [`TileMap`] draw belongs to: before the sprites or after them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DrawPass {
    Below,
    Above,
}

/// Several tile layers drawn in order, and object layers. Layers stay sorted by `order`;
/// layers with the same order keep the order they were pushed in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TileMap {
    pub layers: Vec<MapLayer>,
    /// Object layers, sorted by `order` like the tile layers.
    #[serde(default)]
    pub objects: Vec<ObjectLayer>,
    /// `tile.animate`: when off, every animated tile draws its first frame.
    #[serde(default = "animate_default")]
    pub animate: bool,
}

fn animate_default() -> bool {
    true
}

impl Default for TileMap {
    fn default() -> Self {
        Self {
            layers: Vec::new(),
            objects: Vec::new(),
            animate: true,
        }
    }
}

impl TileMap {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a layer after every layer whose order is the same or lower.
    pub fn push(&mut self, layer: MapLayer) {
        let at = self.layers.partition_point(|l| l.order <= layer.order);
        self.layers.insert(at, layer);
    }

    /// The layer named `name`.
    pub fn layer(&self, name: &str) -> Option<&MapLayer> {
        self.layers.iter().find(|l| l.name == name)
    }

    /// Adds an object layer after every object layer whose order is the same or lower.
    pub fn push_objects(&mut self, layer: ObjectLayer) {
        let at = self.objects.partition_point(|l| l.order <= layer.order);
        self.objects.insert(at, layer);
    }

    /// The object layer named `name`.
    pub fn object_layer(&self, name: &str) -> Option<&ObjectLayer> {
        self.objects.iter().find(|l| l.name == name)
    }

    /// The object with id `id`, on any layer.
    pub fn object(&self, id: ObjectId) -> Option<&MapObject> {
        self.objects.iter().find_map(|l| l.get(id))
    }

    /// The first object named `name`, in layer order.
    pub fn object_named(&self, name: &str) -> Option<&MapObject> {
        self.objects
            .iter()
            .flat_map(|l| &l.objects)
            .find(|o| o.name == name)
    }

    /// Every object of the game's `kind`, in layer order.
    pub fn objects_of_kind<'a>(
        &'a self,
        kind: &'a str,
    ) -> impl Iterator<Item = &'a MapObject> + 'a {
        self.objects
            .iter()
            .flat_map(|l| &l.objects)
            .filter(move |o| o.kind == kind)
    }

    /// One past the largest object id, or 1 for a map with no objects: the id an editor gives
    /// the next object.
    pub fn next_object_id(&self) -> ObjectId {
        self.objects
            .iter()
            .flat_map(|l| &l.objects)
            .map(|o| o.id.saturating_add(1))
            .max()
            .unwrap_or(1)
    }

    /// Checks every object, and that object ids are unique across the map.
    pub fn validate(&self) -> Result<(), TilemapError> {
        let mut seen = std::collections::BTreeSet::new();
        for object in self.objects.iter().flat_map(|l| &l.objects) {
            object.validate()?;
            if !seen.insert(object.id) {
                return Err(TilemapError::Object(format!(
                    "object id {} is used twice",
                    object.id
                )));
            }
        }
        Ok(())
    }

    /// Adds the map's solid objects to `world` as blockers, in layer and object order: a
    /// rectangle as one oriented box, a polygon as its convex pieces. It validates the map and
    /// the placement and makes every blocker before adding any, so on an error the world is
    /// unchanged.
    pub fn add_solids(
        &self,
        world: &mut CollisionWorld,
        place: ObjectPlacement,
    ) -> Result<ObjectBlockers, TilemapError> {
        self.validate()?;
        objects::add_solids(&self.objects, world, place)
    }

    /// Applies one of this module's settings. True when the key is one of them and the value
    /// fits.
    pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        match key {
            ANIMATE => value.as_bool().is_some_and(|v| {
                self.animate = v;
                true
            }),
            _ => false,
        }
    }

    /// The tiles one pass draws, layer by layer in draw order, every layer with `set`. Layers
    /// with order below 0 and tiles without `above_flag` go [`DrawPass::Below`]; layers with
    /// order above 0, and tiles with `above_flag` on any layer, go [`DrawPass::Above`]. The flag
    /// is the game's, tested on the tile the layer holds (before animation). `origin` is where
    /// the ground layer's top-left corner is; each layer's parallax scales it and its offset
    /// moves it. Hidden layers draw nothing.
    pub fn visible(
        &self,
        set: &TileSet,
        view: PixelRect,
        origin: (i32, i32),
        tick: u64,
        pass: DrawPass,
        above_flag: Option<u32>,
    ) -> Vec<TileDraw> {
        self.draw_layers(|_| Some((0, set)), view, origin, tick, pass, above_flag)
    }

    /// As [`visible`](Self::visible), each layer drawn with `sets[layer.tileset]`, and each
    /// draw's `set` that index. A layer whose set is missing draws nothing.
    pub fn visible_sets(
        &self,
        sets: &[TileSet],
        view: PixelRect,
        origin: (i32, i32),
        tick: u64,
        pass: DrawPass,
        above_flag: Option<u32>,
    ) -> Vec<TileDraw> {
        self.draw_layers(
            |layer| {
                sets.get(usize::from(layer.tileset))
                    .map(|set| (layer.tileset, set))
            },
            view,
            origin,
            tick,
            pass,
            above_flag,
        )
    }

    fn draw_layers<'s>(
        &self,
        set_of: impl Fn(&MapLayer) -> Option<(u16, &'s TileSet)>,
        view: PixelRect,
        origin: (i32, i32),
        tick: u64,
        pass: DrawPass,
        above_flag: Option<u32>,
    ) -> Vec<TileDraw> {
        self.draw_layers_with(
            set_of,
            |_, layer, set, view, at, tick, f| layer.tiles.each_visible(set, view, at, tick, f),
            view,
            origin,
            tick,
            pass,
            above_flag,
        )
    }

    /// The one per-layer loop [`TileMap::visible_sets`] and the streamed map's draw share
    /// (TILE-05): `cells` hands each tile a layer shows, with the tile it holds there, for the
    /// layer at that index in [`TileMap::layers`].
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_layers_with<'s>(
        &self,
        set_of: impl Fn(&MapLayer) -> Option<(u16, &'s TileSet)>,
        mut cells: impl FnMut(
            usize,
            &MapLayer,
            &TileSet,
            PixelRect,
            (i32, i32),
            u64,
            &mut dyn FnMut(TileDraw, TileId),
        ),
        view: PixelRect,
        origin: (i32, i32),
        tick: u64,
        pass: DrawPass,
        above_flag: Option<u32>,
    ) -> Vec<TileDraw> {
        let tick = if self.animate { tick } else { 0 };
        let mut out = Vec::new();
        for (at_index, layer) in self.layers.iter().enumerate() {
            if layer.hidden {
                continue;
            }
            let Some((index, set)) = set_of(layer) else {
                continue;
            };
            let base = parallax_origin(origin, view, layer.parallax);
            let at = (
                base.0.saturating_add(layer.offset.0),
                base.1.saturating_add(layer.offset.1),
            );
            let mut push = |mut draw: TileDraw, held: TileId| {
                draw.set = index;
                let flagged = above_flag.is_some_and(|flag| set.has(held, flag));
                let above = layer.order > 0 || flagged;
                if above == (pass == DrawPass::Above) {
                    out.push(draw);
                }
            };
            cells(at_index, layer, set, view, at, tick, &mut push);
        }
        out
    }
}

/// Where a layer with `parallax` puts its top-left corner: the view's offset from `origin` is
/// scaled by the parallax, so a layer at 0.5 moves half as far as the view.
fn parallax_origin(origin: (i32, i32), view: PixelRect, parallax: (f32, f32)) -> (i32, i32) {
    let axis = |o: i32, v: i32, p: f32| {
        if p == 1.0 {
            o
        } else {
            v - ((v - o) as f32 * p).round() as i32
        }
    };
    (
        axis(origin.0, view.x, parallax.0),
        axis(origin.1, view.y, parallax.1),
    )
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
                if let Some(tile) = self.get(col, row).filter(|&t| t != EMPTY_TILE) {
                    out.push(TileDraw {
                        col,
                        row,
                        tile: set.frame(tile, tick),
                        x: origin.0 + col * tw - view.x,
                        y: origin.1 + row * th - view.y,
                        set: 0,
                        flip: 0,
                    });
                }
            }
        }
        out
    }
}

/// [`tile_range`] clipped to a layer of `width` by `height` cells.
pub(crate) fn clipped_range(
    view: PixelRect,
    origin: (i32, i32),
    tw: i32,
    th: i32,
    width: u32,
    height: u32,
) -> (i32, i32, i32, i32) {
    let range = tile_range(view, origin, tw, th);
    (
        range.0.max(0),
        range.1.min(width as i32),
        range.2.max(0),
        range.3.min(height as i32),
    )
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
                    y: 0,
                    set: 0,
                    flip: 0,
                },
                TileDraw {
                    col: 1,
                    row: 0,
                    tile: 1,
                    x: 4,
                    y: 0,
                    set: 0,
                    flip: 0,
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

    fn map() -> TileMap {
        // Tile 1 carries flag 4, the "draws over sprites" flag these tests use.
        let mut map = TileMap::new();
        map.push(MapLayer::new("top", TileLayer::filled(2, 1, 5), 1));
        map.push(MapLayer::new(
            "ground",
            TileLayer::new(2, 1, vec![0, 1]).unwrap(),
            0,
        ));
        map.push(MapLayer::new("deep", TileLayer::filled(2, 1, 2), -1));
        map.push(MapLayer::new("detail", TileLayer::filled(2, 1, 4), 0));
        map
    }

    fn flagged_set() -> TileSet {
        let mut set = set();
        set.flags = vec![0, 4, 0, 0];
        set
    }

    #[test]
    fn layers_draw_in_order() {
        let map = map();
        let names: Vec<_> = map.layers.iter().map(|l| l.name.as_str()).collect();
        // Sorted by order, and "ground" stays before "detail", pushed later with the same order.
        assert_eq!(names, ["deep", "ground", "detail", "top"]);
        let view = PixelRect::new(0, 0, 16, 8);
        let below = map.visible(&set(), view, (0, 0), 0, DrawPass::Below, None);
        assert_eq!(
            below.iter().map(|d| d.tile).collect::<Vec<_>>(),
            [2, 2, 0, 1, 4, 4]
        );
        let above = map.visible(&set(), view, (0, 0), 0, DrawPass::Above, None);
        assert_eq!(above.iter().map(|d| d.tile).collect::<Vec<_>>(), [5, 5]);
        assert!(map.layer("ground").is_some() && map.layer("sky").is_none());
    }

    #[test]
    fn above_flag_tiles_go_to_above_pass() {
        let mut map = map();
        map.layers[0].tiles.set(0, 0, 1);
        let set = flagged_set();
        let view = PixelRect::new(0, 0, 16, 8);
        let below = map.visible(&set, view, (0, 0), 0, DrawPass::Below, Some(4));
        let above = map.visible(&set, view, (0, 0), 0, DrawPass::Above, Some(4));
        // The flagged tile on the ground and the one on the deep layer both move above.
        assert_eq!(
            below.iter().map(|d| d.tile).collect::<Vec<_>>(),
            [2, 0, 4, 4]
        );
        assert_eq!(
            above.iter().map(|d| (d.tile, d.col)).collect::<Vec<_>>(),
            [(1, 0), (1, 1), (5, 0), (5, 1)]
        );
        // Every tile is drawn once across the two passes.
        assert_eq!(below.len() + above.len(), 8);
    }

    #[test]
    fn parallax_scales_origin() {
        let mut map = TileMap::new();
        let mut far = MapLayer::new("far", TileLayer::filled(16, 1, 0), -1);
        far.parallax = (0.5, 1.0);
        map.push(far);
        map.push(MapLayer::new("ground", TileLayer::filled(16, 1, 1), 0));
        let view = PixelRect::new(0, 0, 8, 8);
        let at = |origin| {
            let seen = map.visible(&set(), view, origin, 0, DrawPass::Below, None);
            let first = |tile| *seen.iter().find(|d| d.tile == tile).unwrap();
            let (ground, far) = (first(1), first(0));
            (ground.col, ground.x, far.col, far.x)
        };
        // At rest both layers line up.
        assert_eq!(at((0, 0)), (0, 0, 0, 0));
        // Scrolled 32 pixels: the ground moves 32 (4 tiles), the far layer 16 (2 tiles).
        assert_eq!(at((-32, 0)), (4, 0, 2, 0));
        assert_eq!(at((-20, 0)), (2, -4, 1, -2));
        // The same holds when the view moves instead.
        let moved = PixelRect::new(32, 0, 8, 8);
        let seen = map.visible(&set(), moved, (0, 0), 0, DrawPass::Below, None);
        let col = |tile| seen.iter().find(|d| d.tile == tile).unwrap().col;
        assert_eq!((col(1), col(0)), (4, 2));
    }

    #[test]
    fn animate_off_draws_first_frame() {
        let mut map = TileMap::new();
        map.push(MapLayer::new("water", TileLayer::filled(1, 1, 3), 0));
        let view = PixelRect::new(0, 0, 8, 8);
        let tile =
            |map: &TileMap| map.visible(&set(), view, (0, 0), 25, DrawPass::Below, None)[0].tile;
        assert_eq!(tile(&map), 7);
        assert!(map.apply_setting(ANIMATE, &SettingValue::Bool(false)));
        assert_eq!(tile(&map), 3);
        assert!(!map.apply_setting(ANIMATE, &SettingValue::Float(1.0)));
        assert!(!map.apply_setting("tile.other", &SettingValue::Bool(true)));
        let text = ron::to_string(&map).unwrap();
        assert_eq!(ron::from_str::<TileMap>(&text).unwrap(), map);
        let bare: TileMap = ron::from_str("(layers: [])").unwrap();
        assert!(bare.animate);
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
