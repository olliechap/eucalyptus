//! The `Terrain` resource: resident tiles and height sampling.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

use euc_ecs::Resource;
use euc_math::{mix64, WorldPos};
use euc_world::{CellId, GridDesc};

use crate::layer::validate_layers;
use crate::{
    HeightfieldTile, SamplePrecision, TerrainError, TerrainLayer, TerrainLayerId, TerrainSample,
};

/// World-level resource: the resident cooked tiles of one world, and sampling over them.
///
/// Tiles are put in and taken out by whoever streams them (the `"terrain"` cell payload kind,
/// TERR-02; a cook or a test directly). Sampling never blocks and never allocates.
#[derive(Clone, Debug)]
pub struct Terrain {
    grid: GridDesc,
    cells_per_side: f64,
    inv_leaf_size: f64,
    table: TileTable,
    tiles: Vec<Option<HeightfieldTile>>,
    /// The value of `revision` when each slot's tile was put in.
    stamps: Vec<u64>,
    free: Vec<u32>,
    /// Far (HLOD) heightfields, by their cell of level 1 or higher.
    far: BTreeMap<CellId, HeightfieldTile>,
    layers: Vec<TerrainLayer>,
    revision: u64,
    instance: Instance,
}

impl Resource for Terrain {}

/// Which `Terrain` value this is, for readers that mirror one. Every new terrain, and every
/// clone, takes the next number from a process-wide counter, so two terrains never share an
/// id even when their revisions are equal. Nothing simulated reads it.
#[derive(Debug)]
struct Instance(u64);

impl Instance {
    fn next() -> Instance {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Instance(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

impl Clone for Instance {
    /// A clone is another terrain: its edits move its own revision, so it gets its own id.
    fn clone(&self) -> Instance {
        Instance::next()
    }
}

impl Terrain {
    /// An empty terrain on `grid`.
    pub fn new(grid: GridDesc) -> Terrain {
        Terrain {
            grid,
            cells_per_side: f64::from(grid.cells_per_side(0)),
            inv_leaf_size: 1.0 / grid.leaf_size_m,
            table: TileTable::default(),
            tiles: Vec::new(),
            stamps: Vec::new(),
            free: Vec::new(),
            far: BTreeMap::new(),
            layers: Vec::new(),
            revision: 0,
            instance: Instance::next(),
        }
    }

    pub fn grid(&self) -> &GridDesc {
        &self.grid
    }

    /// Makes a tile resident and returns the tile it replaced, if any. The tile's cell must be
    /// in the grid and its sample spacing must be the grid's leaf size over its quads per side.
    pub fn insert_tile(
        &mut self,
        tile: HeightfieldTile,
    ) -> Result<Option<HeightfieldTile>, TerrainError> {
        if tile.cell().level() != 0 {
            return Err(TerrainError::BadTile("cell is not a leaf cell"));
        }
        if !self.grid.contains_cell(tile.cell()) {
            return Err(TerrainError::BadTile("cell is outside the grid"));
        }
        let spacing = (self.grid.leaf_size_m / f64::from(tile.quads_per_side())) as f32;
        if tile.spacing_m() != spacing {
            return Err(TerrainError::BadTile(
                "sample spacing does not match the grid",
            ));
        }
        let key = tile.cell().to_bits();
        self.revision += 1;
        if let Some(slot) = self.table.get(key) {
            self.stamps[slot as usize] = self.revision;
            return Ok(self.tiles[slot as usize].replace(tile));
        }
        let slot = match self.free.pop() {
            Some(slot) => {
                self.tiles[slot as usize] = Some(tile);
                self.stamps[slot as usize] = self.revision;
                slot
            }
            None => {
                self.tiles.push(Some(tile));
                self.stamps.push(self.revision);
                (self.tiles.len() - 1) as u32
            }
        };
        self.table.insert(key, slot);
        Ok(None)
    }

    /// Takes a resident tile out.
    pub fn remove_tile(&mut self, cell: CellId) -> Option<HeightfieldTile> {
        let slot = self.table.remove(cell.to_bits())?;
        self.revision += 1;
        self.free.push(slot);
        self.tiles[slot as usize].take()
    }

    /// The resident tile of a cell.
    pub fn tile(&self, cell: CellId) -> Option<&HeightfieldTile> {
        let slot = self.table.get(cell.to_bits())?;
        self.tiles[slot as usize].as_ref()
    }

    /// Makes a far heightfield resident and returns the one it replaced, if any: a 129²
    /// tile over a cell of level 1 or higher, at that cell's size over 128 between samples.
    /// [`Terrain::sample`] reads it where no leaf tile is resident.
    pub fn insert_far_tile(
        &mut self,
        tile: HeightfieldTile,
    ) -> Result<Option<HeightfieldTile>, TerrainError> {
        let cell = tile.cell();
        if cell.level() == 0 || cell.level() > self.grid.top_level() {
            return Err(TerrainError::BadTile("cell is not above the leaf level"));
        }
        if !self.grid.contains_cell(cell) {
            return Err(TerrainError::BadTile("cell is outside the grid"));
        }
        let spacing =
            (self.grid.cell_size_m(cell.level()) / f64::from(tile.quads_per_side())) as f32;
        if tile.spacing_m() != spacing {
            return Err(TerrainError::BadTile(
                "sample spacing does not match the grid",
            ));
        }
        self.revision += 1;
        Ok(self.far.insert(cell, tile))
    }

    /// Takes a far heightfield out.
    pub fn remove_far_tile(&mut self, cell: CellId) -> Option<HeightfieldTile> {
        let tile = self.far.remove(&cell)?;
        self.revision += 1;
        Some(tile)
    }

    /// The resident far heightfield of a cell of level 1 or higher.
    pub fn far_tile(&self, cell: CellId) -> Option<&HeightfieldTile> {
        self.far.get(&cell)
    }

    /// The cells with a resident far heightfield, ascending.
    pub fn far_cells(&self) -> impl Iterator<Item = CellId> + '_ {
        self.far.keys().copied()
    }

    /// The finest resident far heightfield over a position, sampled.
    fn sample_far(&self, pos: WorldPos) -> TerrainSample {
        if self.far.is_empty() {
            return TerrainSample::MISSING;
        }
        let mut cell = CellId::from_world(pos, 0, &self.grid);
        while let Some(parent) = cell.parent() {
            if parent.level() > self.grid.top_level() {
                break;
            }
            cell = parent;
            let Some(tile) = self.far.get(&cell) else {
                continue;
            };
            let size = self.grid.cell_size_m(cell.level());
            let half = self.grid.world_half_extent_m;
            let u = (pos.0.x + half) / size - f64::from(cell.x());
            let v = (pos.0.z + half) / size - f64::from(cell.y());
            let mut sample = sample_tile(tile, u, v);
            sample.precision = SamplePrecision::Hlod(tile.spacing_m());
            return sample;
        }
        TerrainSample::MISSING
    }

    /// Sets the world's layer table: at most 16 valid layers with different ids. Tiles name
    /// their layers by id; a tile's layer that is not in the table draws as nothing.
    pub fn set_layers(&mut self, layers: Vec<TerrainLayer>) -> Result<(), TerrainError> {
        validate_layers(&layers)?;
        self.layers = layers;
        self.revision += 1;
        Ok(())
    }

    /// The world's layers, in table order.
    pub fn layers(&self) -> &[TerrainLayer] {
        &self.layers
    }

    pub fn layer(&self, id: TerrainLayerId) -> Option<&TerrainLayer> {
        self.layers.iter().find(|layer| layer.id == id)
    }

    /// A counter that grows every time a tile is put in, replaced or taken out, or the layer
    /// table is set. A reader that
    /// mirrors the tiles (the render feature's GPU tile pool) checks it to see whether
    /// anything changed.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// An id no other `Terrain` value in this process has, a clone included. A reader that
    /// mirrors the tiles keys on it with [`Terrain::revision`], so a replaced terrain whose
    /// revision happens to equal the old one's is still seen as new.
    pub fn instance_id(&self) -> u64 {
        self.instance.0
    }

    /// The value [`Terrain::revision`] had just after the cell's resident tile was put in.
    pub fn tile_revision(&self, cell: CellId) -> Option<u64> {
        let slot = self.table.get(cell.to_bits())?;
        Some(self.stamps[slot as usize])
    }

    pub fn tile_count(&self) -> usize {
        self.table.live
    }

    /// The cells with a resident tile, ascending.
    pub fn resident_cells(&self) -> Vec<CellId> {
        let mut cells: Vec<CellId> = self.tiles.iter().flatten().map(|t| t.cell()).collect();
        cells.sort_unstable();
        cells
    }

    /// The ground under `pos` (its height is ignored). Never blocks; `precision` says what
    /// was read: the leaf tile, or where none is resident the finest far heightfield over
    /// the position, or `Missing` where there is neither or `pos` is outside the world.
    pub fn sample(&self, pos: WorldPos) -> TerrainSample {
        match self.locate(pos) {
            Some((key, u, v)) => match self.table.get(key) {
                Some(slot) => match &self.tiles[slot as usize] {
                    Some(tile) => sample_tile(tile, u, v),
                    None => self.sample_far(pos),
                },
                None => self.sample_far(pos),
            },
            None => TerrainSample::MISSING,
        }
    }

    /// [`Terrain::sample`] for many positions: `out[i]` is the sample of `positions[i]`.
    /// Writes as many results as the shorter slice holds and returns that count. Every result
    /// is free of NaN.
    pub fn sample_batch(&self, positions: &[WorldPos], out: &mut [TerrainSample]) -> usize {
        // Batches are usually spatially coherent: remember the last tile.
        let mut last: Option<(u64, Option<&HeightfieldTile>)> = None;
        let count = positions.len().min(out.len());
        for (pos, out) in positions.iter().zip(out.iter_mut()) {
            *out = match self.locate(*pos) {
                Some((key, u, v)) => {
                    let tile = match last {
                        Some((last_key, tile)) if last_key == key => tile,
                        _ => {
                            let tile = self
                                .table
                                .get(key)
                                .and_then(|slot| self.tiles[slot as usize].as_ref());
                            last = Some((key, tile));
                            tile
                        }
                    };
                    match tile {
                        Some(tile) => sample_tile(tile, u, v),
                        None => self.sample_far(*pos),
                    }
                }
                None => TerrainSample::MISSING,
            };
        }
        count
    }

    /// The leaf cell under `pos` as table key, and where `pos` is in it, 0 to 1 on each axis.
    #[inline]
    fn locate(&self, pos: WorldPos) -> Option<(u64, f64, f64)> {
        let (cx, u) = self.axis(pos.0.x)?;
        let (cy, v) = self.axis(pos.0.z)?;
        // Level 0, slab 0: the key is the two coordinates (the layout of `CellId`).
        Some(((u64::from(cy) << 27) | u64::from(cx), u, v))
    }

    #[inline]
    fn axis(&self, v: f64) -> Option<(u32, f64)> {
        let cells = (v + self.grid.world_half_extent_m) * self.inv_leaf_size;
        // NaN fails both comparisons.
        if !(cells >= 0.0 && cells <= self.cells_per_side) {
            return None;
        }
        if cells == self.cells_per_side {
            // The world's far edge belongs to the last cell.
            return Some((self.cells_per_side as u32 - 1, 1.0));
        }
        let cell = cells as u32;
        Some((cell, cells - f64::from(cell)))
    }
}

#[inline]
fn sample_tile(tile: &HeightfieldTile, u: f64, v: f64) -> TerrainSample {
    let quads = f64::from(tile.quads_per_side());
    let local = tile.sample_grid(u * quads, v * quads);
    TerrainSample {
        height_m: local.height_m,
        normal: local.normal,
        layer: tile.quad_layer(local.quad_x, local.quad_z),
        precision: SamplePrecision::Tile,
        hole: tile.is_hole(local.quad_x, local.quad_z),
    }
}

/// Cell key to tile slot: open addressing with linear probing and a fixed hash, so lookups
/// cost the same on every run. Keys are level-0, slab-0 cell bits, which never reach the two
/// marker values.
#[derive(Clone, Debug, Default)]
struct TileTable {
    keys: Vec<u64>,
    slots: Vec<u32>,
    live: usize,
    /// Live entries plus tombstones.
    used: usize,
}

const EMPTY: u64 = u64::MAX;
const TOMBSTONE: u64 = u64::MAX - 1;

impl TileTable {
    #[inline]
    fn get(&self, key: u64) -> Option<u32> {
        if self.keys.is_empty() {
            return None;
        }
        let mask = self.keys.len() - 1;
        let mut at = mix64(key) as usize & mask;
        loop {
            let found = self.keys[at];
            if found == key {
                return Some(self.slots[at]);
            }
            if found == EMPTY {
                return None;
            }
            at = (at + 1) & mask;
        }
    }

    /// Adds a key that is not in the table.
    fn insert(&mut self, key: u64, slot: u32) {
        if (self.used + 1) * 4 > self.keys.len() * 3 {
            self.rebuild();
        }
        let mask = self.keys.len() - 1;
        let mut at = mix64(key) as usize & mask;
        while self.keys[at] != EMPTY && self.keys[at] != TOMBSTONE {
            at = (at + 1) & mask;
        }
        if self.keys[at] == EMPTY {
            self.used += 1;
        }
        self.keys[at] = key;
        self.slots[at] = slot;
        self.live += 1;
    }

    fn remove(&mut self, key: u64) -> Option<u32> {
        if self.keys.is_empty() {
            return None;
        }
        let mask = self.keys.len() - 1;
        let mut at = mix64(key) as usize & mask;
        loop {
            let found = self.keys[at];
            if found == key {
                self.keys[at] = TOMBSTONE;
                self.live -= 1;
                return Some(self.slots[at]);
            }
            if found == EMPTY {
                return None;
            }
            at = (at + 1) & mask;
        }
    }

    /// Re-hashes into a table at most half full, dropping tombstones.
    fn rebuild(&mut self) {
        let capacity = ((self.live + 1) * 2).next_power_of_two().max(16);
        let old_keys = std::mem::replace(&mut self.keys, vec![EMPTY; capacity]);
        let old_slots = std::mem::replace(&mut self.slots, vec![0; capacity]);
        self.live = 0;
        self.used = 0;
        for (key, slot) in old_keys.into_iter().zip(old_slots) {
            if key != EMPTY && key != TOMBSTONE {
                self.insert(key, slot);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tile::tests::tile_from;
    use crate::TerrainLayerId;
    use euc_math::{DVec3, Rng, StreamId};

    fn grid() -> GridDesc {
        // 16 leaf cells of 128 m a side: the world spans -1024 m to 1024 m.
        GridDesc::new(128.0, 3, 4, 64.0).unwrap()
    }

    fn cell(x: u32, y: u32) -> CellId {
        CellId::new(0, x, y, 0).unwrap()
    }

    fn at(x: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, 123.0, z))
    }

    #[test]
    fn sample_reads_the_tile_under_the_position() {
        let mut terrain = Terrain::new(grid());
        // Cell (8, 8) starts at the world origin. Height rises one step (1/16 m) per metre
        // along X and two along Z.
        terrain
            .insert_tile(tile_from(cell(8, 8), 129, |i, j| (i + 2 * j) as u16))
            .unwrap();
        let s = terrain.sample(at(10.0, 20.0));
        assert_eq!(s.height_m, -10.0 + 50.0 / 16.0);
        assert_eq!(s.precision, SamplePrecision::Tile);
        assert_eq!(s.layer, Some(TerrainLayerId(3)));
        assert!(!s.hole);
        // The plane's normal is (-1/16, 1, -2/16), normalised.
        let len = (1.0f64 + 1.0 / 256.0 + 4.0 / 256.0).sqrt();
        assert!((f64::from(s.normal.y) - 1.0 / len).abs() < 1e-6);
        assert!((f64::from(s.normal.x) + 1.0 / 16.0 / len).abs() < 1e-6);
        assert!((f64::from(s.normal.z) + 2.0 / 16.0 / len).abs() < 1e-6);
        // Between samples: exact on a plane.
        assert_eq!(terrain.sample(at(0.5, 0.25)).height_m, -10.0 + 1.0 / 16.0);
    }

    #[test]
    fn sample_is_missing_without_a_tile_or_outside_the_world() {
        let mut terrain = Terrain::new(grid());
        terrain
            .insert_tile(tile_from(cell(8, 8), 129, |_, _| 7))
            .unwrap();
        for pos in [
            at(-1.0, 5.0),
            at(5.0, 200.0),
            at(1e9, 0.0),
            at(0.0, -1025.0),
            at(f64::NAN, 0.0),
            at(0.0, f64::INFINITY),
        ] {
            assert_eq!(terrain.sample(pos), TerrainSample::MISSING, "{pos:?}");
        }
        assert_eq!(
            terrain.sample(at(127.99, 0.0)).precision,
            SamplePrecision::Tile
        );
    }

    #[test]
    fn the_far_edge_of_the_world_belongs_to_the_last_cell() {
        let mut terrain = Terrain::new(grid());
        terrain
            .insert_tile(tile_from(cell(15, 15), 129, |i, j| (i + j) as u16))
            .unwrap();
        let s = terrain.sample(at(1024.0, 1024.0));
        assert_eq!(s.precision, SamplePrecision::Tile);
        assert_eq!(s.height_m, -10.0 + 256.0 / 16.0);
    }

    #[test]
    fn hero_tiles_sample_at_their_own_spacing() {
        let mut terrain = Terrain::new(grid());
        terrain
            .insert_tile(tile_from(cell(8, 8), 513, |i, _| i as u16))
            .unwrap();
        // 0.25 m spacing: 3.125 m is halfway between samples 12 and 13.
        assert_eq!(terrain.sample(at(3.125, 9.0)).height_m, -10.0 + 12.5 / 16.0);
    }

    #[test]
    fn every_terrain_and_clone_has_its_own_instance_id() {
        let a = Terrain::new(grid());
        let b = Terrain::new(grid());
        let c = a.clone();
        assert_ne!(a.instance_id(), b.instance_id());
        assert_ne!(a.instance_id(), c.instance_id());
        assert_ne!(b.instance_id(), c.instance_id());
        assert_eq!(a.revision(), c.revision());
    }

    #[test]
    fn insert_replace_and_remove() {
        let mut terrain = Terrain::new(grid());
        let a = tile_from(cell(1, 2), 129, |_, _| 1);
        let b = tile_from(cell(1, 2), 129, |_, _| 2);
        assert_eq!(terrain.insert_tile(a.clone()), Ok(None));
        assert_eq!(terrain.insert_tile(b.clone()), Ok(Some(a)));
        assert_eq!(terrain.tile_count(), 1);
        assert_eq!(terrain.tile(cell(1, 2)), Some(&b));
        assert_eq!(terrain.tile(cell(2, 1)), None);
        // Every change moves the revision on, and a tile remembers the one it came in at.
        assert_eq!(terrain.revision(), 2);
        assert_eq!(terrain.tile_revision(cell(1, 2)), Some(2));
        assert_eq!(terrain.tile_revision(cell(2, 1)), None);
        assert_eq!(terrain.remove_tile(cell(1, 2)), Some(b));
        assert_eq!(terrain.revision(), 3);
        assert_eq!(terrain.remove_tile(cell(1, 2)), None);
        assert_eq!(terrain.revision(), 3);
        assert_eq!(terrain.tile_count(), 0);
        assert!(terrain.resident_cells().is_empty());
    }

    #[test]
    fn insert_refuses_tiles_that_do_not_fit_the_grid() {
        let mut terrain = Terrain::new(grid());
        assert_eq!(
            terrain.insert_tile(tile_from(cell(16, 0), 129, |_, _| 0)),
            Err(TerrainError::BadTile("cell is outside the grid"))
        );
        // A 64 m grid needs 0.5 m spacing; the test tiles have 1 m.
        let mut small = Terrain::new(GridDesc::new(64.0, 3, 4, 64.0).unwrap());
        assert!(small
            .insert_tile(tile_from(cell(0, 0), 129, |_, _| 0))
            .is_err());
    }

    #[test]
    fn the_table_survives_many_inserts_and_removes() {
        let mut terrain = Terrain::new(grid());
        let mut rng = Rng::stream(7, StreamId::from_name("terrain_table"));
        let mut resident = std::collections::BTreeSet::new();
        for _ in 0..4000 {
            let c = cell(rng.range_u32(0..16), rng.range_u32(0..16));
            if rng.chance(0.6) {
                let replaced = terrain
                    .insert_tile(tile_from(c, 129, |_, _| c.x() as u16))
                    .unwrap();
                assert_eq!(replaced.is_some(), !resident.insert(c));
            } else {
                assert_eq!(terrain.remove_tile(c).is_some(), resident.remove(&c));
            }
            assert_eq!(terrain.tile_count(), resident.len());
        }
        assert_eq!(
            terrain.resident_cells(),
            resident.iter().copied().collect::<Vec<_>>()
        );
        for x in 0..16 {
            for y in 0..16 {
                let c = cell(x, y);
                assert_eq!(terrain.tile(c).is_some(), resident.contains(&c));
            }
        }
    }

    #[test]
    fn sample_batch_matches_sample() {
        let mut terrain = Terrain::new(grid());
        for (x, y) in [(8, 8), (9, 8), (8, 9)] {
            terrain
                .insert_tile(tile_from(cell(x, y), 129, move |i, j| {
                    ((i * 3 + j * 5 + x as usize * 11) % 900) as u16
                }))
                .unwrap();
        }
        let mut rng = Rng::stream(3, StreamId::from_name("terrain_batch"));
        let mut positions: Vec<WorldPos> = (0..2000)
            .map(|_| at(rng.f64() * 300.0 - 20.0, rng.f64() * 300.0 - 20.0))
            .collect();
        positions.push(at(f64::NAN, 1.0));
        let mut out = vec![TerrainSample::MISSING; positions.len()];
        assert_eq!(terrain.sample_batch(&positions, &mut out), positions.len());
        let mut tiles = 0;
        for (pos, got) in positions.iter().zip(&out) {
            assert_eq!(*got, terrain.sample(*pos));
            assert!(!got.height_m.is_nan() && !got.normal.x.is_nan());
            tiles += usize::from(got.precision == SamplePrecision::Tile);
        }
        assert!(tiles > 500 && tiles < positions.len());
        // A short output slice bounds the work.
        let mut short = [TerrainSample::MISSING; 3];
        assert_eq!(terrain.sample_batch(&positions, &mut short), 3);
        assert_eq!(short[2], terrain.sample(positions[2]));
    }

    #[test]
    fn sample_falls_back_to_the_finest_far_heightfield() {
        let mut terrain = Terrain::new(grid());
        // Level 1 cell (4, 4) and level 2 cell (2, 2) both start at the world origin.
        let far = |level: u8, x: u32, y: u32, height: u16| {
            let mut parts = tile_from(cell(0, 0), 129, |_, _| height).into_parts();
            parts.cell = CellId::new(level, x, y, 0).unwrap();
            parts.spacing_m = (1u32 << level) as f32;
            HeightfieldTile::new(parts).unwrap()
        };
        terrain.insert_far_tile(far(2, 2, 2, 320)).unwrap();
        let coarse = terrain.sample(at(300.0, 40.0));
        assert_eq!(coarse.precision, SamplePrecision::Hlod(4.0));
        assert_eq!(coarse.height_m, 10.0);
        // A finer far heightfield over the same place wins, where it reaches.
        terrain.insert_far_tile(far(1, 4, 4, 480)).unwrap();
        let fine = terrain.sample(at(200.0, 40.0));
        assert_eq!(fine.precision, SamplePrecision::Hlod(2.0));
        assert_eq!(fine.height_m, 20.0);
        assert_eq!(
            terrain.sample(at(300.0, 40.0)).precision,
            SamplePrecision::Hlod(4.0)
        );
        // A leaf tile wins over both; outside all of them there is nothing.
        terrain
            .insert_tile(tile_from(cell(8, 8), 129, |_, _| 0))
            .unwrap();
        assert_eq!(
            terrain.sample(at(5.0, 5.0)).precision,
            SamplePrecision::Tile
        );
        assert_eq!(terrain.sample(at(-5.0, 5.0)), TerrainSample::MISSING);
        let mut out = [TerrainSample::MISSING; 3];
        terrain.sample_batch(&[at(5.0, 5.0), at(200.0, 40.0), at(-5.0, 5.0)], &mut out);
        assert_eq!(out[1], fine);
        assert_eq!(out[2], TerrainSample::MISSING);
        // Far heightfields are kept apart from leaf tiles and checked against the grid.
        assert_eq!(terrain.far_cells().count(), 2);
        assert_eq!(terrain.tile_count(), 1);
        assert!(terrain
            .insert_far_tile(tile_from(cell(0, 0), 129, |_, _| 0))
            .is_err());
        assert!(terrain.insert_tile(far(1, 4, 4, 0)).is_err());
        let mut wrong_spacing = far(1, 4, 4, 0).into_parts();
        wrong_spacing.spacing_m = 1.0;
        assert!(terrain
            .insert_far_tile(HeightfieldTile::new(wrong_spacing).unwrap())
            .is_err());
        assert!(terrain.insert_far_tile(far(3, 0, 0, 0)).is_err());
        let before = terrain.revision();
        assert!(terrain
            .remove_far_tile(CellId::new(1, 4, 4, 0).unwrap())
            .is_some());
        assert!(terrain.far_tile(CellId::new(1, 4, 4, 0).unwrap()).is_none());
        assert_eq!(terrain.revision(), before + 1);
    }

    #[test]
    fn the_layer_table_is_checked_and_found_by_id() {
        let mut terrain = Terrain::new(grid());
        assert!(terrain.layers().is_empty());
        let grass = TerrainLayer::new(TerrainLayerId(3), "grass", [0.1, 0.4, 0.05]);
        let rock = TerrainLayer::new(TerrainLayerId(1), "rock", [0.4, 0.4, 0.4]);
        let before = terrain.revision();
        terrain
            .set_layers(vec![grass.clone(), rock.clone()])
            .unwrap();
        assert_eq!(terrain.revision(), before + 1);
        assert_eq!(terrain.layers(), &[grass.clone(), rock]);
        assert_eq!(terrain.layer(TerrainLayerId(3)), Some(&grass));
        assert_eq!(terrain.layer(TerrainLayerId(9)), None);
        // A bad table is refused and the old one stays.
        assert!(terrain.set_layers(vec![grass.clone(), grass]).is_err());
        assert_eq!(terrain.layers().len(), 2);
        assert_eq!(terrain.revision(), before + 1);
    }
}
