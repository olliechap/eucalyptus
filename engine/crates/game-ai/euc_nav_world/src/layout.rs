//! How a world's leaf cells divide into nav tiles.

use euc_math::{Aabb, DVec3, Vec3, WorldPos};
use euc_nav::{NavError, NavTileKey};
use euc_world::{CellId, GridDesc};

/// Most nav tiles along one side of a leaf cell.
const MAX_TILES_PER_CELL: u32 = 64;

/// A world's grid and its nav tile size: which tile keys each leaf cell owns.
///
/// Tile keys count tiles from the world's minimum corner. The cell at `(x, y)` owns the keys
/// from `(x * n, y * n)` to `(x * n + n - 1, y * n + n - 1)`, `n` being the tiles along a
/// cell's side; a cell's `y` runs along world Z, as everywhere in the world partition.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct NavCellLayout {
    grid: GridDesc,
    tiles_per_cell: u32,
}

impl NavCellLayout {
    /// The layout of `grid` with tiles of `tile_size_m` (`nav.tile_size_m`). The grid's leaf
    /// size must be a whole number of tiles, from 1 to 64.
    pub fn new(grid: GridDesc, tile_size_m: f32) -> Result<NavCellLayout, NavError> {
        let bad = |why: String| Err(NavError::BadConfig(why));
        if !(tile_size_m.is_finite() && tile_size_m > 0.0) {
            return bad("the nav tile size must be positive".into());
        }
        let ratio = grid.leaf_size_m / f64::from(tile_size_m);
        let whole = ratio.round();
        if !(whole >= 1.0 && whole <= f64::from(MAX_TILES_PER_CELL)) || (ratio - whole).abs() > 1e-6
        {
            return bad(format!(
                "a leaf cell of {} m is not 1 to {MAX_TILES_PER_CELL} whole nav tiles of {tile_size_m} m",
                grid.leaf_size_m
            ));
        }
        let tiles_per_cell = whole as u32;
        if u64::from(grid.cells_per_side(0)) * u64::from(tiles_per_cell) > i32::MAX as u64 {
            return bad("the world has more nav tiles a side than a tile key can count".into());
        }
        Ok(NavCellLayout {
            grid,
            tiles_per_cell,
        })
    }

    pub fn grid(&self) -> &GridDesc {
        &self.grid
    }

    /// Width of a nav tile in metres: the leaf size over [`Self::tiles_per_cell`].
    pub fn tile_size_m(&self) -> f32 {
        (self.grid.leaf_size_m / f64::from(self.tiles_per_cell)) as f32
    }

    /// Nav tiles along one side of a leaf cell.
    pub fn tiles_per_cell(&self) -> u32 {
        self.tiles_per_cell
    }

    /// Whether `cell` can carry nav tiles: a leaf cell of slab 0 inside the grid.
    pub fn holds(&self, cell: CellId) -> bool {
        cell.level() == 0 && cell.slab() == 0 && self.grid.contains_cell(cell)
    }

    /// The cell's minimum corner at height 0: the origin its tiles are baked from, so bake
    /// input stays in small metres however far the cell is from the world's origin.
    pub fn cell_origin(&self, cell: CellId) -> WorldPos {
        let min = cell.bounds(&self.grid).min;
        WorldPos(DVec3::new(min.0.x, 0.0, min.0.z))
    }

    /// The key coordinates of the cell's first tile; the rest follow along X and Z.
    pub fn key_base(&self, cell: CellId) -> (i32, i32) {
        // `new` checked that every leaf cell's keys fit.
        (
            (cell.x() * self.tiles_per_cell) as i32,
            (cell.y() * self.tiles_per_cell) as i32,
        )
    }

    /// Where in the world the tile at `key` starts, at height 0.
    pub fn tile_origin(&self, key: NavTileKey) -> WorldPos {
        let size = self.grid.leaf_size_m / f64::from(self.tiles_per_cell);
        WorldPos(DVec3::new(
            f64::from(key.x) * size - self.grid.world_half_extent_m,
            0.0,
            f64::from(key.z) * size - self.grid.world_half_extent_m,
        ))
    }

    /// The leaf cell that owns the tile at `key`; `None` outside the world.
    pub fn cell_of(&self, key: NavTileKey) -> Option<CellId> {
        if key.x < 0 || key.z < 0 {
            return None;
        }
        let (x, y) = (
            key.x as u32 / self.tiles_per_cell,
            key.z as u32 / self.tiles_per_cell,
        );
        let cell = CellId::new(0, x, y, 0)?;
        self.grid.contains_cell(cell).then_some(cell)
    }

    /// What to gather for a cell's bake, in metres from [`Self::cell_origin`]: the cell and
    /// `border_m` beyond it on the ground plane, at every height. The border is what the
    /// tiles at the cell's edge need from its neighbours so that both sides of an edge bake
    /// the same: `NavBuildConfig::border_m` in `euc_nav_build` gives it, the agent's radius
    /// and a few voxels, or more with climbs on.
    pub fn bake_bounds(&self, border_m: f32) -> Aabb {
        let border = if border_m.is_finite() {
            border_m.max(0.0)
        } else {
            0.0
        };
        let size = self.grid.leaf_size_m as f32;
        let tall = GridDesc::VERTICAL_HALF_EXTENT_M as f32;
        Aabb::from_min_max(
            Vec3::new(-border, -tall, -border),
            Vec3::new(size + border, tall, size + border),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_nav::NavLayer;

    fn key(x: i32, z: i32) -> NavTileKey {
        NavTileKey {
            x,
            z,
            layer: NavLayer(0),
        }
    }

    #[test]
    fn cells_map_to_tile_keys_and_back() {
        // 16 leaf cells of 64 m: the world spans -512 m to 512 m.
        let grid = GridDesc::new(64.0, 3, 4, 64.0).unwrap();
        let layout = NavCellLayout::new(grid, 16.0).unwrap();
        assert_eq!(layout.tiles_per_cell(), 4);
        assert_eq!(layout.tile_size_m(), 16.0);
        assert_eq!(layout.grid(), &grid);
        let cell = CellId::new(0, 9, 7, 0).unwrap();
        assert_eq!(layout.key_base(cell), (36, 28));
        assert_eq!(
            layout.cell_origin(cell),
            WorldPos(DVec3::new(64.0, 0.0, -64.0))
        );
        // The first tile starts at the cell's corner, and each key maps back to its cell.
        assert_eq!(layout.tile_origin(key(36, 28)), layout.cell_origin(cell));
        assert_eq!(
            layout.tile_origin(key(39, 31)),
            WorldPos(DVec3::new(112.0, 0.0, -16.0))
        );
        for (dx, dz) in [(0, 0), (3, 0), (0, 3), (3, 3)] {
            assert_eq!(layout.cell_of(key(36 + dx, 28 + dz)), Some(cell));
        }
        assert_eq!(layout.cell_of(key(40, 28)), CellId::new(0, 10, 7, 0));
        assert_eq!(layout.cell_of(key(35, 28)), CellId::new(0, 8, 7, 0));
        assert_eq!(layout.cell_of(key(-1, 0)), None);
        assert_eq!(layout.cell_of(key(0, 64)), None, "past the world's edge");
        assert_eq!(layout.cell_of(key(63, 63)), CellId::new(0, 15, 15, 0));
        // Only leaf cells of slab 0 inside the grid hold nav tiles.
        assert!(layout.holds(cell));
        assert!(!layout.holds(CellId::new(1, 2, 2, 0).unwrap()));
        assert!(!layout.holds(CellId::new(0, 9, 7, 33).unwrap()));
        assert!(!layout.holds(CellId::new(0, 16, 0, 0).unwrap()));
        let bounds = layout.bake_bounds(2.0);
        assert_eq!((bounds.min().x, bounds.min().z), (-2.0, -2.0));
        assert_eq!((bounds.max().x, bounds.max().z), (66.0, 66.0));
        assert!(bounds.min().y < -1.0e6 && bounds.max().y > 1.0e6);
        assert_eq!(layout.bake_bounds(f32::NAN).min().x, 0.0);
    }

    #[test]
    fn layouts_need_whole_tiles() {
        let grid = GridDesc::default();
        assert_eq!(NavCellLayout::new(grid, 32.0).unwrap().tiles_per_cell(), 4);
        assert_eq!(NavCellLayout::new(grid, 128.0).unwrap().tiles_per_cell(), 1);
        assert_eq!(NavCellLayout::new(grid, 2.0).unwrap().tiles_per_cell(), 64);
        for size in [0.0, -32.0, f32::NAN, f32::INFINITY, 48.0, 256.0, 1.0, 30.0] {
            assert!(
                matches!(NavCellLayout::new(grid, size), Err(NavError::BadConfig(_))),
                "{size}"
            );
        }
        // The widest grid has 2^27 cells a side: 16 tiles each fit a key, 32 do not.
        let widest = GridDesc::new(128.0, 8, GridDesc::MAX_SIZE_LOG2, 64.0).unwrap();
        assert!(NavCellLayout::new(widest, 16.0).is_ok());
        assert!(NavCellLayout::new(widest, 4.0).is_err());
    }
}
