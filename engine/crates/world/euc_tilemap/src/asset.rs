//! A cooked map (TILE-03): everything one map imported from Tiled or LDtk holds, as one
//! versioned RON asset. Its tile sets are listed in the map's order, and each tile layer names
//! the one it draws with ([`MapLayer::tileset`](crate::MapLayer::tileset)), so a game draws it
//! with [`TileMap::visible_sets`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::chunked::LayerRef;
use crate::{
    is_false, is_origin, CellGrid, ObjectShape, PropertyValue, TileMap, TileSet, TilemapError,
    EMPTY_TILE,
};

/// The cooked map format this build reads.
pub const MAP_ASSET_VERSION: u16 = 1;

/// The most cells one layer of a cooked map may hold (16 M).
pub(crate) const MAX_LAYER_CELLS: u64 = 1 << 24;
/// The most cells the streamed layers of a chunked map read back whole may hold together (64 M),
/// the import's limit for a whole map (TILE-05).
pub(crate) const MAX_MAP_CELLS: u64 = 1 << 26;
/// The most cells one streamed layer may hold (1 G, 32,768 on each side; TILE-18).
pub(crate) const MAX_STREAMED_LAYER_CELLS: u64 = 1 << 30;
/// The most cells the streamed layers of one chunked map may hold together (4 G; TILE-18).
pub(crate) const MAX_STREAMED_MAP_CELLS: u64 = 1 << 32;

/// The object layer a map assembled from a world (TILE-18) lists the maps it was made of on: a
/// rectangle a map, named as the world names it, of kind [`WORLD_MAP_KIND`] and with that map's
/// properties. The layer's `x` and `y` properties are where the map's top-left corner is in the
/// world's own pixels.
pub const WORLD_MAPS_LAYER: &str = "world_maps";
/// The kind of the objects on [`WORLD_MAPS_LAYER`].
pub const WORLD_MAP_KIND: &str = "world_map";

/// The most cells a layer may hold: whole, or in chunks.
fn max_cells(streamed: bool) -> u64 {
    if streamed {
        MAX_STREAMED_LAYER_CELLS
    } else {
        MAX_LAYER_CELLS
    }
}

/// A grid of small values beside the tiles (LDtk's IntGrid): which cells are walls, water or
/// spawn zones, in the game's numbering. [`to_cell_grid`](Self::to_cell_grid) makes the
/// collision grid of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ValueLayer {
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// A cell's size in map pixels.
    pub cell_width: u32,
    pub cell_height: u32,
    /// Where the layer's top-left corner is, in pixels from the ground layer's.
    #[serde(default, skip_serializing_if = "is_origin")]
    pub offset: (i32, i32),
    /// Row by row; 0 is an empty cell.
    pub values: Vec<u8>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, PropertyValue>,
}

impl ValueLayer {
    /// The value at `col`, `row`, or `None` outside the layer.
    pub fn get(&self, col: i32, row: i32) -> Option<u8> {
        if col < 0 || row < 0 || col as u32 >= self.width || row as u32 >= self.height {
            return None;
        }
        self.values
            .get((row as u32 * self.width + col as u32) as usize)
            .copied()
    }

    /// The layer as a collision grid of the same cells, for
    /// [`CollisionWorld`](crate::CollisionWorld) with the game's
    /// [`CellClasses`](crate::CellClasses).
    pub fn to_cell_grid(&self) -> CellGrid {
        let mut grid = CellGrid::filled(self.width, self.height, 0);
        for row in 0..self.height as i32 {
            for col in 0..self.width as i32 {
                grid.set(col, row, self.get(col, row).unwrap_or(0));
            }
        }
        grid
    }

    /// Checks the layer; a `streamed` layer holds no values here, its cells being in chunks.
    fn validate(&self, streamed: bool) -> Result<(), TilemapError> {
        let err = |m: String| {
            Err(TilemapError::Layer(format!(
                "value layer {}: {m}",
                self.name
            )))
        };
        let cells = u64::from(self.width) * u64::from(self.height);
        if cells > max_cells(streamed) {
            return err(format!(
                "{cells} cells is more than {}",
                max_cells(streamed)
            ));
        }
        let held = if streamed { 0 } else { cells };
        if self.values.len() as u64 != held {
            return err(format!("{cells} cells, {} values", self.values.len()));
        }
        if self.cell_width == 0 || self.cell_height == 0 {
            return err("cell size must be above 0".into());
        }
        Ok(())
    }
}

/// One cooked map: the grid it is drawn on, its tile sets, tile layers, value layers, object
/// layers and properties.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TileMapAsset {
    pub version: u16,
    /// The map's grid: a cell's size in pixels.
    pub tile_width: u32,
    pub tile_height: u32,
    /// The map's size in cells (for an endless Tiled map, the bounds of every layer).
    pub width: u32,
    pub height: u32,
    /// The tile sets layers and tile objects name by index.
    pub tilesets: Vec<TileSet>,
    pub map: TileMap,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<ValueLayer>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, PropertyValue>,
}

impl TileMapAsset {
    /// An empty map of `width` by `height` cells of `tile_width` by `tile_height` pixels.
    pub fn new(tile_width: u32, tile_height: u32, width: u32, height: u32) -> Self {
        Self {
            version: MAP_ASSET_VERSION,
            tile_width,
            tile_height,
            width,
            height,
            tilesets: Vec::new(),
            map: TileMap::new(),
            values: Vec::new(),
            properties: BTreeMap::new(),
        }
    }

    /// Checks every tile set, layer and object: each layer's set exists and has the map's tile
    /// size, every tile is in its set or empty, flips fill their layer, and objects are valid
    /// with unique ids.
    pub fn validate(&self) -> Result<(), TilemapError> {
        self.validate_streamed(&|_| false)
    }

    /// [`validate`](Self::validate) for a chunked map's meta (TILE-05): a layer `streamed`
    /// names holds no cells here, its width and height standing for the cells in its chunks,
    /// whose tiles are checked against its set as each chunk is read.
    pub(crate) fn validate_streamed(
        &self,
        streamed: &dyn Fn(LayerRef) -> bool,
    ) -> Result<(), TilemapError> {
        if self.version > MAP_ASSET_VERSION {
            return Err(TilemapError::Map(format!(
                "version {} is newer than this build reads ({MAP_ASSET_VERSION})",
                self.version
            )));
        }
        if self.tile_width == 0 || self.tile_height == 0 {
            return Err(TilemapError::Map("tile size must be above 0".into()));
        }
        for set in &self.tilesets {
            set.validate()?;
        }
        for (index, layer) in self.map.layers.iter().enumerate() {
            let err = |m: String| Err(TilemapError::Layer(format!("layer {}: {m}", layer.name)));
            let tiles = &layer.tiles;
            let cells = u64::from(tiles.width) * u64::from(tiles.height);
            let is_streamed = u16::try_from(index).is_ok_and(|i| streamed(LayerRef::Tile(i)));
            if cells > max_cells(is_streamed) {
                return err(format!(
                    "{cells} cells is more than {}",
                    max_cells(is_streamed)
                ));
            }
            if is_streamed {
                if !tiles.tiles.is_empty() || !tiles.flips.is_empty() {
                    return err("a streamed layer holds its tiles in chunks, not here".into());
                }
            } else {
                tiles.validate()?;
            }
            let used = tiles.tiles.iter().filter(|&&t| t != EMPTY_TILE);
            let Some(set) = self.tilesets.get(usize::from(layer.tileset)) else {
                if used.count() == 0 {
                    continue;
                }
                return err(format!("tile set {} does not exist", layer.tileset));
            };
            if (set.tile_width, set.tile_height) != (self.tile_width, self.tile_height) {
                return err(format!(
                    "tile set {} has {}x{} tiles on a {}x{} grid",
                    set.name, set.tile_width, set.tile_height, self.tile_width, self.tile_height
                ));
            }
            if let Some(bad) = used.copied().find(|&t| u32::from(t) >= set.count) {
                return err(format!(
                    "tile {bad} is past the {} of set {}",
                    set.count, set.name
                ));
            }
        }
        for (index, value) in self.values.iter().enumerate() {
            value.validate(u16::try_from(index).is_ok_and(|i| streamed(LayerRef::Value(i))))?;
        }
        self.map.validate()?;
        for object in self.map.objects.iter().flat_map(|l| &l.objects) {
            if let ObjectShape::Tile { set, tile, .. } = &object.shape {
                let ok = self
                    .tilesets
                    .get(usize::from(*set))
                    .is_some_and(|s| u32::from(*tile) < s.count);
                if !ok {
                    return Err(TilemapError::Object(format!(
                        "object {}: tile {tile} of set {set} does not exist",
                        object.id
                    )));
                }
            }
        }
        Ok(())
    }

    /// Parses a cooked map from RON and validates it.
    pub fn from_ron(text: &str) -> Result<Self, TilemapError> {
        let asset: Self = ron::from_str(text).map_err(|e| TilemapError::Map(e.to_string()))?;
        asset.validate()?;
        Ok(asset)
    }

    /// The map as RON: the same map gives the same text.
    pub fn to_ron(&self) -> String {
        // Every field is plain data with string keys, so serialising cannot fail.
        ron::to_string(self).unwrap_or_default()
    }
}
