//! Terrain's cell payload kinds: how tiles, far heightfields and foliage instances arrive
//! with their cells and leave with them (TERR-02).
//!
//! World partition streams the bytes and calls a kind at each step of a cell's life. A kind
//! decodes and holds a payload when it is loaded, makes it live when the cell activates (the
//! tile goes into the world's [`Terrain`]), and takes it out again when the cell goes.
//! Terrain itself never reads a file or waits for one (module rule 3).
//!
//! A cell's tile, far tile and foliage list are staged in the cell's arena (TERR-29): the
//! kinds decode as before, then move the arrays into the arena through the `CellStaging` they
//! are handed, and `Terrain` and `FoliageInstances` read that one copy for the cell's life. It
//! is charged to the arena's tag (`MemTag::World`), shows in the cell's `CellMemory` row and
//! goes with the arena when the cell unloads. A store the arena refuses fails the cell. A data
//! layer switched on after its cell is active has no arena, so its payloads stay on the heap.
//!
//! Terrain's CPU memory row (TERR-33) is what the three kinds staged in arenas, which world
//! partition's report gives by kind, plus what they keep on the heap, which they charge to
//! `MemTag::WorldTerrain` (`World.Terrain`, under `World`) while they keep it: a payload loaded
//! with no arena. A charge the budget refuses fails the load, as a refused arena store does.
//! [`TerrainMemory`] reads both.

use std::collections::BTreeMap;

use euc_ecs::World;
use euc_memory::{MemTag, MemorySystem};
use euc_world::{
    Activation, CellId, CellPayloadKind, CellStaging, DataLayerId, GridDesc, StagedSlice,
    WorldError, WorldMemory,
};

use crate::foliage::{FoliageCellData, FoliageInstance, FoliageInstances};
use crate::foliage_removal::{apply_foliage_removals, register_foliage_removals};
use crate::{HeightfieldTile, Terrain};

/// The payload kind of a leaf cell's terrain tile.
pub const TERRAIN_KIND: &str = "terrain";
/// The payload kind of a far heightfield, on a cell of level 1 or higher.
pub const TERRAIN_HLOD_KIND: &str = "terrain_hlod";
/// The payload kind of a leaf cell's persistent foliage instances.
pub const FOLIAGE_KIND: &str = "foliage";

fn decode_error(cell: CellId, kind: &'static str, reason: impl Into<String>) -> WorldError {
    WorldError::PayloadDecode {
        cell,
        kind,
        reason: reason.into(),
    }
}

/// Terrain's resident CPU memory (TERR-33): the terrain spec's "CPU memory" budget row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TerrainMemory {
    /// What the `terrain`, `terrain_hlod` and `foliage` kinds staged in live cells' arenas,
    /// charged to the arenas' tag (`MemTag::World`).
    pub arena_bytes: u64,
    /// What terrain keeps on the heap, charged to `MemTag::WorldTerrain`.
    pub heap_bytes: u64,
}

impl TerrainMemory {
    /// The row now, from a world's memory report (`WorldPartition::memory_report`) and the
    /// tag's reservation.
    pub fn read(report: &WorldMemory) -> TerrainMemory {
        TerrainMemory {
            arena_bytes: [TERRAIN_KIND, TERRAIN_HLOD_KIND, FOLIAGE_KIND]
                .iter()
                .map(|kind| report.staged_bytes(kind))
                .sum(),
            heap_bytes: MemorySystem::reserved_bytes(MemTag::WorldTerrain),
        }
    }

    pub fn total_bytes(&self) -> u64 {
        self.arena_bytes + self.heap_bytes
    }
}

/// What one of terrain's kinds keeps on the heap, by cell, charged to `MemTag::WorldTerrain`
/// for as long as the kind keeps it (TERR-33). Given back when the cell's data goes, and all
/// of it when the kind is dropped.
#[derive(Debug, Default)]
struct HeapCharges(BTreeMap<CellId, u64>);

impl HeapCharges {
    /// Makes `cell`'s charge `bytes`, the new one reserved before the old one is given back,
    /// since the kind holds both until it drops the old. A refusal is a budget error and
    /// leaves the old charge as it was.
    fn set(&mut self, cell: CellId, kind: &str, bytes: u64) -> Result<(), WorldError> {
        if bytes > 0 {
            MemorySystem::try_reserve(MemTag::WorldTerrain, bytes).map_err(|err| {
                WorldError::Budget(format!(
                    "cell {cell} could not keep {bytes} bytes of {kind} on the heap: {err}"
                ))
            })?;
        }
        let old = if bytes > 0 {
            self.0.insert(cell, bytes)
        } else {
            self.0.remove(&cell)
        };
        if let Some(old) = old {
            MemorySystem::release(MemTag::WorldTerrain, old);
        }
        Ok(())
    }

    fn release(&mut self, cell: CellId) {
        if let Some(bytes) = self.0.remove(&cell) {
            MemorySystem::release(MemTag::WorldTerrain, bytes);
        }
    }
}

impl Drop for HeapCharges {
    fn drop(&mut self) {
        for bytes in std::mem::take(&mut self.0).into_values() {
            MemorySystem::release(MemTag::WorldTerrain, bytes);
        }
    }
}

/// The world's terrain, made on first use on `grid`.
fn terrain_of<'a>(world: &'a mut World, grid: &GridDesc) -> &'a mut Terrain {
    if world.resource::<Terrain>().is_none() {
        world.insert_resource(Terrain::new(*grid));
    }
    world
        .resource_mut::<Terrain>()
        .expect("the terrain was just put in")
}

/// The `"terrain"` and `"terrain_hlod"` payload kinds: cooked [`HeightfieldTile`] payloads
/// that become resident tiles of the world's [`Terrain`] while their cell is active.
///
/// Both are server-relevant kinds of data in different measure: a server needs leaf tiles
/// (collision and height queries read them) and not far heightfields, which only stand in
/// for tiles that are not resident.
#[derive(Debug)]
pub struct TerrainTileKind {
    grid: GridDesc,
    far: bool,
    /// Decoded tiles of cells that are loaded and not yet active.
    staged: BTreeMap<CellId, HeightfieldTile>,
    /// The heap bytes of each cell's tile, staged or resident (TERR-33).
    charges: HeapCharges,
}

impl TerrainTileKind {
    /// The `"terrain"` kind for a world on `grid`.
    pub fn tiles(grid: GridDesc) -> TerrainTileKind {
        TerrainTileKind {
            grid,
            far: false,
            staged: BTreeMap::new(),
            charges: HeapCharges::default(),
        }
    }

    /// The `"terrain_hlod"` kind for a world on `grid`.
    pub fn far_tiles(grid: GridDesc) -> TerrainTileKind {
        TerrainTileKind {
            grid,
            far: true,
            staged: BTreeMap::new(),
            charges: HeapCharges::default(),
        }
    }

    /// Tiles decoded and waiting for their cells to activate.
    pub fn staged(&self) -> usize {
        self.staged.len()
    }
}

impl CellPayloadKind for TerrainTileKind {
    fn name(&self) -> &'static str {
        if self.far {
            TERRAIN_HLOD_KIND
        } else {
            TERRAIN_KIND
        }
    }

    fn server_relevant(&self) -> bool {
        !self.far
    }

    fn on_loaded(
        &mut self,
        cell: CellId,
        layer: Option<DataLayerId>,
        bytes: &[u8],
        world: &mut World,
    ) -> Result<(), WorldError> {
        self.on_loaded_staged(cell, layer, bytes, &CellStaging::heap(cell), world)
    }

    fn on_loaded_staged(
        &mut self,
        cell: CellId,
        _layer: Option<DataLayerId>,
        bytes: &[u8],
        staging: &CellStaging<'_>,
        _world: &mut World,
    ) -> Result<(), WorldError> {
        let kind = self.name();
        let tile = HeightfieldTile::decode(bytes)
            .map_err(|err| decode_error(cell, kind, err.to_string()))?;
        if tile.cell() != cell {
            return Err(decode_error(cell, kind, "the tile is for another cell"));
        }
        if (cell.level() == 0) == self.far {
            return Err(decode_error(
                cell,
                kind,
                "the cell's level does not fit the kind",
            ));
        }
        // TERR-29: the arrays go into the cell's arena; `Terrain` reads them there.
        let tile = tile.staged(staging)?;
        // TERR-33: what stays on the heap is charged until the kind lets the tile go.
        self.charges.set(cell, kind, tile.heap_bytes())?;
        // A cell with the payload in more than one data layer keeps the last one loaded.
        self.staged.insert(cell, tile);
        Ok(())
    }

    fn on_activate(&mut self, cell: CellId, world: &mut World) {
        let Some(tile) = self.staged.remove(&cell) else {
            return;
        };
        let terrain = terrain_of(world, &self.grid);
        // A tile that does not fit the world's grid is left out; the cell activates without
        // ground rather than failing after its entities were spawned.
        let _ = if self.far {
            terrain.insert_far_tile(tile)
        } else {
            terrain.insert_tile(tile)
        };
    }

    fn on_deactivate(&mut self, cell: CellId, world: &mut World) {
        if let Some(terrain) = world.resource_mut::<Terrain>() {
            if self.far {
                terrain.remove_far_tile(cell);
            } else {
                terrain.remove_tile(cell);
            }
        }
        self.charges.release(cell);
    }

    fn on_unloaded(&mut self, cell: CellId, _world: &mut World) {
        self.staged.remove(&cell);
        self.charges.release(cell);
    }
}

/// The `"foliage"` payload kind: a leaf cell's cooked [`FoliageCellData`], which becomes
/// part of the world's [`FoliageInstances`] while the cell is active, with the cell's recorded
/// removals applied (TERR-10). Servers load it: trees and rocks collide.
#[derive(Debug, Default)]
pub struct FoliageKind {
    staged: BTreeMap<CellId, StagedSlice<FoliageInstance>>,
    /// The heap bytes of each cell's list, staged or resident (TERR-33).
    charges: HeapCharges,
}

impl FoliageKind {
    pub fn new() -> FoliageKind {
        FoliageKind::default()
    }

    /// Instance lists decoded and waiting for their cells to activate.
    pub fn staged(&self) -> usize {
        self.staged.len()
    }
}

impl CellPayloadKind for FoliageKind {
    fn name(&self) -> &'static str {
        FOLIAGE_KIND
    }

    fn server_relevant(&self) -> bool {
        true
    }

    fn on_loaded(
        &mut self,
        cell: CellId,
        layer: Option<DataLayerId>,
        bytes: &[u8],
        world: &mut World,
    ) -> Result<(), WorldError> {
        self.on_loaded_staged(cell, layer, bytes, &CellStaging::heap(cell), world)
    }

    fn on_loaded_staged(
        &mut self,
        cell: CellId,
        _layer: Option<DataLayerId>,
        bytes: &[u8],
        staging: &CellStaging<'_>,
        world: &mut World,
    ) -> Result<(), WorldError> {
        // Before the cell's entities exist, so its delta can spawn its removals entity.
        register_foliage_removals(world);
        let data = FoliageCellData::decode(bytes)
            .map_err(|err| decode_error(cell, FOLIAGE_KIND, err.to_string()))?;
        if data.cell != cell {
            return Err(decode_error(
                cell,
                FOLIAGE_KIND,
                "the instances are for another cell",
            ));
        }
        // TERR-29: the list goes into the cell's arena; `FoliageInstances` reads it there.
        let instances = staging.stage(data.instances)?;
        // TERR-33: a list left on the heap is charged until the kind lets it go.
        let heap = if instances.in_arena() {
            0
        } else {
            std::mem::size_of_val::<[FoliageInstance]>(&instances) as u64
        };
        self.charges.set(cell, FOLIAGE_KIND, heap)?;
        self.staged.insert(cell, instances);
        Ok(())
    }

    fn on_activate(&mut self, cell: CellId, world: &mut World) {
        let Some(staged) = self.staged.remove(&cell) else {
            return;
        };
        if world.resource::<FoliageInstances>().is_none() {
            world.insert_resource(FoliageInstances::default());
        }
        if let Some(instances) = world.resource_mut::<FoliageInstances>() {
            instances.insert_staged(cell, staged);
        }
        // The cell's delta spawned its removals entity before this, if it has one.
        apply_foliage_removals(world, cell);
    }

    fn on_deactivate(&mut self, cell: CellId, world: &mut World) {
        if let Some(instances) = world.resource_mut::<FoliageInstances>() {
            instances.remove(cell);
        }
        self.charges.release(cell);
    }

    fn on_unloaded(&mut self, cell: CellId, _world: &mut World) {
        self.staged.remove(&cell);
        self.charges.release(cell);
    }
}

/// Registers terrain's three payload kinds for a world on `grid`: `"terrain"`,
/// `"terrain_hlod"` and `"foliage"`, in that order.
pub fn register_payload_kinds(
    activation: &mut Activation,
    grid: GridDesc,
) -> Result<(), WorldError> {
    activation.register_payload_kind(Box::new(TerrainTileKind::tiles(grid)))?;
    activation.register_payload_kind(Box::new(TerrainTileKind::far_tiles(grid)))?;
    activation.register_payload_kind(Box::new(FoliageKind::new()))
}
