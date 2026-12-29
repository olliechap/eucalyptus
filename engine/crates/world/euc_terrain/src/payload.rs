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

use crate::foliage::{list_heap_bytes, FoliageCellData, FoliageInstance, FoliageInstances};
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
    /// Decoded tiles that are loaded and not yet active, each with the data layer it is from.
    staged: BTreeMap<CellId, (Option<DataLayerId>, HeightfieldTile)>,
    /// The heap bytes of each cell's tile, staged or resident (TERR-33).
    charges: HeapCharges,
    /// The tiles' colliders, when they have them (TERR-03).
    #[cfg(feature = "physics")]
    ground: Option<crate::collider::Ground>,
}

impl TerrainTileKind {
    /// The `"terrain"` kind for a world on `grid`.
    pub fn tiles(grid: GridDesc) -> TerrainTileKind {
        TerrainTileKind {
            grid,
            far: false,
            staged: BTreeMap::new(),
            charges: HeapCharges::default(),
            #[cfg(feature = "physics")]
            ground: None,
        }
    }

    /// The `"terrain_hlod"` kind for a world on `grid`.
    pub fn far_tiles(grid: GridDesc) -> TerrainTileKind {
        TerrainTileKind {
            grid,
            far: true,
            staged: BTreeMap::new(),
            charges: HeapCharges::default(),
            #[cfg(feature = "physics")]
            ground: None,
        }
    }

    /// Leaf tiles also bring their colliders: each is a height field in the world's
    /// `PhysicsWorld` while its cell is active. A cell with a tile then fails in a world that
    /// has no `PhysicsWorld`. A far tile never has a collider.
    ///
    /// The collider is made on a background job of the world's `SimJobs`, and the thread that
    /// ticks pays for a copy of the tile and the insert. Without workers it pays for all of it,
    /// in the tick that loads the cell: about 0.2 ms for a tile of 129 samples, and 3 ms for one
    /// of 513. A browser build is without them.
    #[cfg(feature = "physics")]
    #[must_use]
    pub fn with_colliders(mut self, colliders: crate::TerrainColliders) -> TerrainTileKind {
        self.ground = (!self.far).then(|| crate::collider::Ground::new(colliders));
        self
    }

    /// Whether the tile staged for `cell` is `layer`'s.
    fn is_staged_by(&self, cell: CellId, layer: Option<DataLayerId>) -> bool {
        (self.staged.get(&cell)).is_some_and(|(of, _)| *of == layer)
    }

    /// Drops the tile staged for `cell`, and its batch. A tile that stays resident is charged
    /// again.
    fn unstage(&mut self, cell: CellId, world: &World) {
        if self.staged.remove(&cell).is_none() {
            return;
        }
        #[cfg(feature = "physics")]
        if let Some(ground) = &mut self.ground {
            ground.unstage(cell, world);
        }
        let resident = world.resource::<Terrain>().and_then(|t| {
            if self.far {
                t.far_tile(cell)
            } else {
                t.tile(cell)
            }
        });
        let bytes = resident.map_or(0, HeightfieldTile::heap_bytes);
        // The new charge is reserved before the old one is given back, so a resident tile that is
        // the larger can be refused when other cells have taken the room. The staged tile's charge
        // then stays until the cell goes.
        let _ = self.charges.set(cell, self.name(), bytes);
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
        layer: Option<DataLayerId>,
        bytes: &[u8],
        staging: &CellStaging<'_>,
        world: &mut World,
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
        self.staged.insert(cell, (layer, tile));
        // TERR-03: last, so that nothing after it fails and leaves a collider without its tile.
        #[cfg(feature = "physics")]
        if let (Some(ground), Some((_, tile))) = (&mut self.ground, self.staged.get(&cell))
            && let Err(reason) = ground.stage(tile, &self.grid, world)
        {
            self.unstage(cell, world);
            return Err(decode_error(cell, kind, reason));
        }
        #[cfg(not(feature = "physics"))]
        let _ = world;
        Ok(())
    }

    #[cfg(feature = "physics")]
    fn staged_ready(
        &mut self,
        cell: CellId,
        layer: Option<DataLayerId>,
        world: &mut World,
    ) -> Result<bool, WorldError> {
        // A data layer waits for its own tile alone: another's may have been loaded over it.
        if layer.is_some() && !self.is_staged_by(cell, layer) {
            return Ok(true);
        }
        let Some(ground) = &mut self.ground else {
            return Ok(true);
        };
        ground.poll(cell).map_err(|reason| {
            // A data layer that fails leaves the cell active: its tile must not go live later,
            // with nothing to stand on.
            self.unstage(cell, world);
            decode_error(cell, TERRAIN_KIND, reason)
        })
    }

    fn on_activate(&mut self, cell: CellId, world: &mut World) {
        let Some((_, tile)) = self.staged.remove(&cell) else {
            return;
        };
        let terrain = terrain_of(world, &self.grid);
        // A tile that does not fit the world's grid is left out; the cell activates without
        // ground rather than failing after its entities were spawned.
        let taken = if self.far {
            terrain.insert_far_tile(tile).is_ok()
        } else {
            terrain.insert_tile(tile).is_ok()
        };
        #[cfg(feature = "physics")]
        if let Some(ground) = &mut self.ground {
            if taken {
                ground.activate(cell, world);
            } else {
                ground.unstage(cell, world);
            }
        }
        #[cfg(not(feature = "physics"))]
        let _ = taken;
    }

    fn on_deactivate(&mut self, cell: CellId, world: &mut World) {
        #[cfg(feature = "physics")]
        if let Some(ground) = &mut self.ground {
            ground.deactivate(cell, world);
        }
        if let Some(terrain) = world.resource_mut::<Terrain>() {
            if self.far {
                terrain.remove_far_tile(cell);
            } else {
                terrain.remove_tile(cell);
            }
        }
        self.charges.release(cell);
    }

    fn on_layer_activate(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        // Not a tile that another layer has loaded over this one's: it may not be ready.
        if self.is_staged_by(cell, Some(layer)) {
            self.on_activate(cell, world);
        }
    }

    fn on_layer_unloaded(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        // One given up before it went live. A tile that did is the cell's until the cell goes.
        if self.is_staged_by(cell, Some(layer)) {
            self.unstage(cell, world);
        }
    }

    fn on_unloaded(&mut self, cell: CellId, world: &mut World) {
        self.unstage(cell, world);
        self.charges.release(cell);
    }
}

/// The `"foliage"` payload kind: a leaf cell's cooked [`FoliageCellData`], which becomes
/// part of the world's [`FoliageInstances`] while the cell is active, with the cell's recorded
/// removals applied (TERR-10). Servers load it: trees and rocks collide.
#[derive(Debug, Default)]
pub struct FoliageKind {
    /// Lists that are loaded and not yet active, each with the data layer it is from.
    staged: BTreeMap<CellId, (Option<DataLayerId>, StagedSlice<FoliageInstance>)>,
    /// The heap bytes of each cell's list, staged or resident (TERR-33).
    charges: HeapCharges,
    /// The colliders of the types that are solid, when there are any (TERR-44).
    #[cfg(feature = "physics")]
    trees: Option<crate::foliage_collider::Trees>,
}

impl FoliageKind {
    pub fn new() -> FoliageKind {
        FoliageKind::default()
    }

    /// Trees and rocks also bring their colliders: while a cell is active, each of its instances
    /// whose type has a shape in `colliders` is in the world's `PhysicsWorld`. A cell with such an
    /// instance then fails in a world that has no `PhysicsWorld`. `grid` is the world's.
    ///
    /// [`register_payload_kinds_with_colliders`] does this for a game that registers all three
    /// kinds. A background job of the world's `SimJobs` makes the colliders, as it does the
    /// ground's ([`TerrainTileKind::with_colliders`]).
    #[cfg(feature = "physics")]
    #[must_use]
    pub fn with_colliders(
        mut self,
        grid: GridDesc,
        colliders: crate::FoliageColliders,
    ) -> FoliageKind {
        self.trees = crate::foliage_collider::Trees::new(grid, colliders);
        self
    }

    /// Whether the list staged for `cell` is `layer`'s.
    fn is_staged_by(&self, cell: CellId, layer: Option<DataLayerId>) -> bool {
        (self.staged.get(&cell)).is_some_and(|(of, _)| *of == layer)
    }

    /// Drops the list staged for `cell`, and its batch. A list that stays resident is charged
    /// again.
    fn unstage(&mut self, cell: CellId, world: &World) {
        if self.staged.remove(&cell).is_none() {
            return;
        }
        #[cfg(feature = "physics")]
        if let Some(trees) = &mut self.trees {
            trees.unstage(cell, world);
        }
        let resident = world.resource::<FoliageInstances>();
        let bytes = resident.map_or(0, |instances| instances.heap_bytes(cell));
        // As for a tile: one refused leaves the staged list's charge until the cell goes.
        let _ = self.charges.set(cell, FOLIAGE_KIND, bytes);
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
        layer: Option<DataLayerId>,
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
        let heap = list_heap_bytes(&instances);
        self.charges.set(cell, FOLIAGE_KIND, heap)?;
        // A cell with the payload in more than one data layer keeps the last one loaded.
        self.staged.insert(cell, (layer, instances));
        // TERR-44: last, so that nothing after it fails and leaves colliders without their trees.
        #[cfg(feature = "physics")]
        if let (Some(trees), Some((_, list))) = (&mut self.trees, self.staged.get(&cell))
            && let Err(reason) = trees.stage(cell, list, world)
        {
            self.unstage(cell, world);
            return Err(decode_error(cell, FOLIAGE_KIND, reason));
        }
        Ok(())
    }

    #[cfg(feature = "physics")]
    fn staged_ready(
        &mut self,
        cell: CellId,
        layer: Option<DataLayerId>,
        _world: &mut World,
    ) -> Result<bool, WorldError> {
        // A data layer waits for its own list alone: another's may have been loaded over it.
        if layer.is_some() && !self.is_staged_by(cell, layer) {
            return Ok(true);
        }
        Ok((self.trees.as_mut()).is_none_or(|trees| trees.is_ready(cell)))
    }

    fn on_activate(&mut self, cell: CellId, world: &mut World) {
        let Some((_, staged)) = self.staged.remove(&cell) else {
            return;
        };
        if world.resource::<FoliageInstances>().is_none() {
            world.insert_resource(FoliageInstances::default());
        }
        if let Some(instances) = world.resource_mut::<FoliageInstances>() {
            instances.insert_staged(cell, staged);
        }
        // The whole list's colliders, then what was removed taken out of them: a removed tree is
        // in neither at the end of this call, and the handles are the same on every peer.
        #[cfg(feature = "physics")]
        if let Some(trees) = &mut self.trees {
            trees.activate(cell, world);
        }
        // The cell's delta spawned its removals entity before this, if it has one.
        apply_foliage_removals(world, cell);
    }

    fn on_deactivate(&mut self, cell: CellId, world: &mut World) {
        #[cfg(feature = "physics")]
        if self.trees.is_some() {
            crate::foliage_collider::deactivate(cell, world);
        }
        if let Some(instances) = world.resource_mut::<FoliageInstances>() {
            instances.remove(cell);
        }
        self.charges.release(cell);
    }

    fn on_layer_activate(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        // Not a list that another layer has loaded over this one's: it may not be ready.
        if self.is_staged_by(cell, Some(layer)) {
            self.on_activate(cell, world);
        }
    }

    fn on_layer_unloaded(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        // One given up before it went live. A list that did is the cell's until the cell goes.
        if self.is_staged_by(cell, Some(layer)) {
            self.unstage(cell, world);
        }
    }

    fn on_unloaded(&mut self, cell: CellId, world: &mut World) {
        self.unstage(cell, world);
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

/// [`register_payload_kinds`], with the ground in physics: while a cell is active, its leaf tile
/// is a height field in the world's `PhysicsWorld`, which must be there before a cell loads. Its
/// region grid, if it has one, is made of whole leaf cells. Trees and rocks are in it too where
/// `colliders` has shapes for them ([`crate::TerrainColliders::with_foliage`]).
///
/// ```
/// use euc_ecs::{World, WorldDesc};
/// use euc_physics::{PhysicsMaterial, PhysicsWorld, PhysicsWorldDesc, SimJobs, SurfaceType};
/// use euc_terrain::{
///     register_payload_kinds_with_colliders, Terrain, TerrainColliders, TerrainLayer,
///     TerrainLayerId,
/// };
/// use euc_world::{Activation, GridDesc, PartitionRole};
///
/// // The ground's layers, and physics materials with the same surface types.
/// let mut rock = TerrainLayer::new(TerrainLayerId(1), "rock", [0.3, 0.3, 0.3]);
/// rock.surface = 7;
/// let layers = vec![rock];
/// let mut desc = PhysicsWorldDesc::default();
/// desc.materials.add(PhysicsMaterial {
///     name: "rock".into(),
///     surface: SurfaceType(7),
///     ..PhysicsMaterial::default()
/// })?;
/// let colliders = TerrainColliders::from_layers(&layers, &desc.materials)?;
///
/// let grid = GridDesc::default();
/// let mut world = World::new(WorldDesc::default());
/// world.insert_resource(PhysicsWorld::new(desc)?);
/// world.insert_resource(SimJobs::new(2));
/// let mut terrain = Terrain::new(grid);
/// terrain.set_layers(layers)?;
/// world.insert_resource(terrain);
///
/// // Cells streamed through `activation` bring ground to stand on.
/// let mut activation = Activation::new(PartitionRole::Server);
/// register_payload_kinds_with_colliders(&mut activation, grid, colliders)?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[cfg(feature = "physics")]
pub fn register_payload_kinds_with_colliders(
    activation: &mut Activation,
    grid: GridDesc,
    mut colliders: crate::TerrainColliders,
) -> Result<(), WorldError> {
    let mut foliage = FoliageKind::new();
    if let Some(trees) = colliders.take_foliage() {
        foliage = foliage.with_colliders(grid, trees);
    }
    let tiles = TerrainTileKind::tiles(grid).with_colliders(colliders);
    activation.register_payload_kind(Box::new(tiles))?;
    activation.register_payload_kind(Box::new(TerrainTileKind::far_tiles(grid)))?;
    activation.register_payload_kind(Box::new(foliage))
}
