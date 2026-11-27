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

use std::collections::BTreeMap;

use euc_ecs::World;
use euc_world::{
    Activation, CellId, CellPayloadKind, CellStaging, DataLayerId, GridDesc, StagedSlice,
    WorldError,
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
}

impl TerrainTileKind {
    /// The `"terrain"` kind for a world on `grid`.
    pub fn tiles(grid: GridDesc) -> TerrainTileKind {
        TerrainTileKind {
            grid,
            far: false,
            staged: BTreeMap::new(),
        }
    }

    /// The `"terrain_hlod"` kind for a world on `grid`.
    pub fn far_tiles(grid: GridDesc) -> TerrainTileKind {
        TerrainTileKind {
            grid,
            far: true,
            staged: BTreeMap::new(),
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
    }

    fn on_unloaded(&mut self, cell: CellId, _world: &mut World) {
        self.staged.remove(&cell);
    }
}

/// The `"foliage"` payload kind: a leaf cell's cooked [`FoliageCellData`], which becomes
/// part of the world's [`FoliageInstances`] while the cell is active, with the cell's recorded
/// removals applied (TERR-10). Servers load it: trees and rocks collide.
#[derive(Debug, Default)]
pub struct FoliageKind {
    staged: BTreeMap<CellId, StagedSlice<FoliageInstance>>,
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
    }

    fn on_unloaded(&mut self, cell: CellId, _world: &mut World) {
        self.staged.remove(&cell);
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
