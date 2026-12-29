//! Spawn tiles and their capacity: how much sidewalk and lane each 32 m tile holds (module spec,
//! "Density and spawning"; Data formats, spawn capacity).

use std::collections::BTreeMap;

use euc_ecs::Resource;
use euc_math::{DVec3, WorldPos};
use euc_nav::{LaneGraph, LaneKind};
use euc_reflect::Reflect;
use euc_world::{CellId, GridDesc};

use crate::PopulationError;

/// Spawn tiles along each side of a leaf cell: 32 m tiles on the default 128 m leaf.
pub const SPAWN_TILES_PER_CELL_SIDE: u32 = 4;

const TILES_PER_CELL: usize = (SPAWN_TILES_PER_CELL_SIDE * SPAWN_TILES_PER_CELL_SIDE) as usize;

/// A spawn tile, counted in tiles from the world's minimum corner: `x` along world X, `z` along
/// world Z. Orders by row (`z`), then column, which is the density field's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SpawnTile {
    pub z: u32,
    pub x: u32,
}

impl SpawnTile {
    /// The side of a tile on `grid`.
    pub fn size_m(grid: &GridDesc) -> f64 {
        grid.cell_size_m(0) / f64::from(SPAWN_TILES_PER_CELL_SIDE)
    }

    /// Tiles along each side of the world.
    pub fn tiles_per_side(grid: &GridDesc) -> u32 {
        grid.cells_per_side(0) * SPAWN_TILES_PER_CELL_SIDE
    }

    /// The tile that holds `pos`. A position outside the world gives the nearest edge tile,
    /// and NaN reads as the world's minimum edge; it never panics.
    pub fn from_world(pos: WorldPos, grid: &GridDesc) -> SpawnTile {
        let last = i64::from(Self::tiles_per_side(grid)) - 1;
        let size = Self::size_m(grid);
        // `as i64` saturates and maps NaN to 0.
        let index =
            |v: f64| (((v + grid.world_half_extent_m) / size).floor() as i64).clamp(0, last) as u32;
        SpawnTile {
            z: index(pos.0.z),
            x: index(pos.0.x),
        }
    }

    /// The leaf cell the tile is in.
    pub fn cell(self) -> CellId {
        CellId::new(
            0,
            self.x / SPAWN_TILES_PER_CELL_SIDE,
            self.z / SPAWN_TILES_PER_CELL_SIDE,
            0,
        )
        .unwrap_or_else(|| CellId::from_bits(0))
    }

    /// The tile's place in its cell, `z * 4 + x` within the cell: the index into
    /// [`CellCapacity::tiles`].
    pub fn index_in_cell(self) -> usize {
        let side = SPAWN_TILES_PER_CELL_SIDE;
        ((self.z % side) * side + self.x % side) as usize
    }

    /// The tile's centre on the ground (height 0).
    pub fn center(self, grid: &GridDesc) -> WorldPos {
        let size = Self::size_m(grid);
        let half = grid.world_half_extent_m;
        WorldPos(DVec3::new(
            (f64::from(self.x) + 0.5) * size - half,
            0.0,
            (f64::from(self.z) + 0.5) * size - half,
        ))
    }
}

/// What one spawn tile can hold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Reflect)]
pub struct TileCapacity {
    /// Walkable sidewalk area, m²; at most the tile's area.
    pub sidewalk_m2: f32,
    /// Total length of drivable lanes, m (every lane counted).
    pub lane_m: f32,
}

/// One leaf cell's tiles, row-major like [`SpawnTile::index_in_cell`].
#[derive(Clone, Debug, PartialEq, Reflect)]
pub struct CellCapacity {
    pub tiles: [TileCapacity; TILES_PER_CELL],
}

impl CellCapacity {
    /// Every tile the same.
    pub const fn uniform(capacity: TileCapacity) -> Self {
        Self {
            tiles: [capacity; TILES_PER_CELL],
        }
    }
}

/// Spawn capacity per leaf cell, with a default for cells that have no data. The cooked
/// capacity (POP-10) fills it as cells activate; until then a game sets it from code. An ECS
/// resource.
#[derive(Clone, Debug)]
pub struct CapacityMap {
    grid: GridDesc,
    default: TileCapacity,
    cells: BTreeMap<CellId, CellCapacity>,
}

impl Resource for CapacityMap {}

impl CapacityMap {
    /// An empty map: every tile has `default` (zero, unless a game wants a uniform city).
    pub fn new(grid: GridDesc, default: TileCapacity) -> Result<Self, PopulationError> {
        check_tile(&grid, &default)?;
        Ok(Self {
            grid,
            default,
            cells: BTreeMap::new(),
        })
    }

    pub fn grid(&self) -> &GridDesc {
        &self.grid
    }

    /// Sets leaf `cell`'s capacity. Refuses a cell that is not a leaf of the grid, and a value
    /// that is not finite, is negative, or is more sidewalk than the tile has ground. Lane
    /// length has no upper bound beyond being finite: a motorway tile holds many lanes.
    pub fn set_cell(
        &mut self,
        cell: CellId,
        capacity: CellCapacity,
    ) -> Result<(), PopulationError> {
        if cell.level() != 0 || cell.slab() != 0 || !self.grid.contains_cell(cell) {
            return Err(PopulationError::NotALeafCell(cell));
        }
        for tile in &capacity.tiles {
            check_tile(&self.grid, tile)?;
        }
        self.cells.insert(cell, capacity);
        Ok(())
    }

    /// Sets the capacity of every cell these lanes touch, from their lengths: for a game whose
    /// cells do not bring it. It counts what [`euc_nav::LaneChunk::tile_capacity`] counts: car
    /// and bus lanes, each way, and sidewalks by their width, at most the tile's ground. Cells
    /// that no lane touches keep what they have, so make a new map when a street goes: its cars
    /// would still be wanted.
    pub fn set_lanes(&mut self, lanes: &LaneGraph) -> Result<(), PopulationError> {
        let area = SpawnTile::size_m(&self.grid) * SpawnTile::size_m(&self.grid);
        let mut cells: BTreeMap<CellId, CellCapacity> = BTreeMap::new();
        for (_, lane) in lanes.lanes() {
            let sidewalk = match lane.kind() {
                LaneKind::Sidewalk => true,
                LaneKind::Car | LaneKind::Bus => false,
                _ => continue,
            };
            // Pieces of a metre at most, each where its middle is.
            let pieces = lane.length_m().ceil().max(1.0) as u32;
            let piece_m = lane.length_m() / pieces as f32;
            for i in 0..pieces {
                let middle = lane.point_at((i as f32 + 0.5) * piece_m);
                let tile = SpawnTile::from_world(middle, &self.grid);
                let cell = cells
                    .entry(tile.cell())
                    .or_insert_with(|| CellCapacity::uniform(TileCapacity::default()));
                let holds = &mut cell.tiles[tile.index_in_cell()];
                if sidewalk {
                    holds.sidewalk_m2 =
                        (holds.sidewalk_m2 + piece_m * lane.width_m()).min(area as f32);
                } else {
                    holds.lane_m += piece_m;
                }
            }
        }
        for (cell, capacity) in cells {
            self.set_cell(cell, capacity)?;
        }
        Ok(())
    }

    /// Takes leaf `cell`'s capacity away; its tiles read the default again.
    pub fn remove_cell(&mut self, cell: CellId) -> Option<CellCapacity> {
        self.cells.remove(&cell)
    }

    /// The capacity of `tile`.
    pub fn tile(&self, tile: SpawnTile) -> TileCapacity {
        self.cells
            .get(&tile.cell())
            .map_or(self.default, |c| c.tiles[tile.index_in_cell()])
    }
}

fn check_tile(grid: &GridDesc, tile: &TileCapacity) -> Result<(), PopulationError> {
    let side = SpawnTile::size_m(grid);
    let area = (side * side) as f32;
    let ok = tile.sidewalk_m2.is_finite()
        && (0.0..=area).contains(&tile.sidewalk_m2)
        && tile.lane_m.is_finite()
        && tile.lane_m >= 0.0;
    if ok {
        Ok(())
    } else {
        Err(PopulationError::Invalid(format!(
            "tile capacity {tile:?}: sidewalk must be 0 to {area} m² and lanes finite and not negative"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, 0.0, z))
    }

    #[test]
    fn spawn_tiles_split_a_leaf_cell_in_four_by_four() {
        let grid = GridDesc::default();
        assert_eq!(SpawnTile::size_m(&grid), 32.0);
        let cell = CellId::from_world(at(1000.0, -500.0), 0, &grid);
        let min = cell.bounds(&grid).min.0;
        let mut seen = [false; 16];
        for z in 0..4 {
            for x in 0..4 {
                let p = at(
                    min.x + 32.0 * f64::from(x) + 1.0,
                    min.z + 32.0 * f64::from(z) + 31.0,
                );
                let tile = SpawnTile::from_world(p, &grid);
                assert_eq!(tile.cell(), cell);
                assert_eq!(tile.index_in_cell(), (z * 4 + x) as usize);
                seen[tile.index_in_cell()] = true;
                let c = tile.center(&grid).0;
                assert_eq!(
                    (c.x, c.z),
                    (
                        min.x + 32.0 * f64::from(x) + 16.0,
                        min.z + 32.0 * f64::from(z) + 16.0
                    )
                );
                assert_eq!(SpawnTile::from_world(tile.center(&grid), &grid), tile);
            }
        }
        assert!(seen.iter().all(|s| *s));
        // Clamped at the edges and safe on NaN and infinity.
        let last = SpawnTile::tiles_per_side(&grid) - 1;
        assert_eq!(
            SpawnTile::from_world(at(1.0e12, f64::NEG_INFINITY), &grid),
            SpawnTile { z: 0, x: last }
        );
        assert_eq!(
            SpawnTile::from_world(at(f64::NAN, f64::INFINITY), &grid),
            SpawnTile { z: last, x: 0 }
        );
        // Row-major order.
        assert!(SpawnTile { z: 0, x: 9 } < SpawnTile { z: 1, x: 0 });
    }

    #[test]
    fn capacity_reads_the_cell_or_the_default() {
        let grid = GridDesc::default();
        let default = TileCapacity {
            sidewalk_m2: 100.0,
            lane_m: 32.0,
        };
        let mut map = CapacityMap::new(grid, default).unwrap();
        let tile = SpawnTile::from_world(at(5.0, 5.0), &grid);
        assert_eq!(map.tile(tile), default);
        let mut cell = CellCapacity::uniform(TileCapacity::default());
        cell.tiles[tile.index_in_cell()] = TileCapacity {
            sidewalk_m2: 400.0,
            lane_m: 128.0,
        };
        map.set_cell(tile.cell(), cell.clone()).unwrap();
        assert_eq!(map.tile(tile).sidewalk_m2, 400.0);
        assert_eq!(
            map.tile(SpawnTile {
                x: tile.x ^ 1,
                z: tile.z
            }),
            TileCapacity::default()
        );
        assert_eq!(map.remove_cell(tile.cell()), Some(cell));
        assert_eq!(map.tile(tile), default);
    }

    #[test]
    fn capacity_refuses_values_a_tile_cannot_hold() {
        let grid = GridDesc::default();
        let bad = [
            TileCapacity {
                sidewalk_m2: 1025.0,
                lane_m: 0.0,
            },
            TileCapacity {
                sidewalk_m2: -1.0,
                lane_m: 0.0,
            },
            TileCapacity {
                sidewalk_m2: 0.0,
                lane_m: f32::NAN,
            },
            TileCapacity {
                sidewalk_m2: 0.0,
                lane_m: -2.0,
            },
        ];
        for tile in bad {
            assert!(CapacityMap::new(grid, tile).is_err(), "{tile:?}");
        }
        let mut map = CapacityMap::new(grid, TileCapacity::default()).unwrap();
        let cell = CellId::from_world(at(0.0, 0.0), 0, &grid);
        assert!(map.set_cell(cell, CellCapacity::uniform(bad[0])).is_err());
        assert_eq!(
            map.set_cell(
                cell.parent().unwrap(),
                CellCapacity::uniform(TileCapacity::default())
            ),
            Err(PopulationError::NotALeafCell(cell.parent().unwrap()))
        );
        // A full tile of sidewalk and many lanes are fine.
        map.set_cell(
            cell,
            CellCapacity::uniform(TileCapacity {
                sidewalk_m2: 1024.0,
                lane_m: 400.0,
            }),
        )
        .unwrap();
    }
}
