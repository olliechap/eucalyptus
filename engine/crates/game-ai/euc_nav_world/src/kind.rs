//! The `"nav"` payload kind: a cell's tiles enter the world's navmesh when the cell
//! activates and leave when it goes, and a data layer's tiles stand in for the base tiles
//! while the layer is on.
//!
//! NAV-18: a cell's tiles keep their bulk arrays in the cell's arena (WPART-30, TERR-29). The
//! kind decodes as before, then moves each tile's arrays into the arena through the
//! `CellStaging` it is handed; the tiles in [`StreamedNavMesh`] read that one copy for the
//! cell's life. It is charged to the arena's tag (`MemTag::World`), shows in the cell's
//! `CellMemory` row and goes with the arena when the cell unloads. A store the arena refuses
//! fails the cell. A data layer switched on after its cell is active has no arena, so its
//! tiles stay on the heap.
//!
//! NAV-20: what the kind stores in a cell's arena is counted to it in the world's memory
//! report (`WorldPartition::memory_report`), and what it keeps on the heap (tiles staged with
//! no arena, and every tile's off-mesh links) is charged to `MemTag::WorldNav` (`World.Nav`,
//! under `World`) for as long as it keeps them. A charge the budget refuses fails the load,
//! as a refused arena store does. [`NavMemory`] reads both.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::{Resource, World};
use euc_memory::{MemTag, MemorySystem};
use euc_nav::{NavError, NavMesh, NavTile, NavTileKey};
use euc_world::{
    Activation, CellId, CellPayloadKind, CellStaging, DataLayerId, WorldError, WorldMemory,
};

use crate::{NavCellData, NavCellLayout};

/// The payload kind of a leaf cell's nav tiles.
pub const NAV_KIND: &str = "nav";

/// The world's navmesh while it streams, and the tiles each active cell put in it.
///
/// [`NavTileKind`] makes it on the first activation. Queries read [`Self::mesh`]; whatever
/// changes tiles at run time (the tile cache's rebuilds) goes through [`Self::mesh_mut`].
/// Handles into a cell's tiles stop resolving when the cell goes, and
/// [`NavMesh::version`] moves, which is how path owners know to check their corridors.
#[derive(Debug, Default)]
pub struct StreamedNavMesh {
    mesh: NavMesh,
    cells: BTreeMap<CellId, BTreeMap<NavTileKey, Arc<NavTile>>>,
    refused_swaps: u64,
}

impl Resource for StreamedNavMesh {}

impl StreamedNavMesh {
    pub fn mesh(&self) -> &NavMesh {
        &self.mesh
    }

    pub fn mesh_mut(&mut self) -> &mut NavMesh {
        &mut self.mesh
    }

    /// The cells with tiles in the mesh, ascending.
    pub fn cells(&self) -> impl Iterator<Item = CellId> + '_ {
        self.cells.keys().copied()
    }

    /// The keys of the tiles `cell` has in the mesh, ascending; empty for a cell with none.
    pub fn cell_tiles(&self, cell: CellId) -> Vec<NavTileKey> {
        self.cells
            .get(&cell)
            .map(|tiles| tiles.keys().copied().collect())
            .unwrap_or_default()
    }

    /// Times a cell's tiles could not be put in the mesh (it was full). 0 in a healthy world.
    pub fn refused_swaps(&self) -> u64 {
        self.refused_swaps
    }
}

/// Navigation's resident CPU memory (NAV-20): the navigation spec's "Resident nav memory"
/// budget row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NavMemory {
    /// What the `"nav"` kind staged in live cells' arenas, charged to the arenas' tag
    /// (`MemTag::World`).
    pub arena_bytes: u64,
    /// What navigation keeps on the heap, charged to `MemTag::WorldNav`.
    pub heap_bytes: u64,
}

impl NavMemory {
    /// The row now, from a world's memory report (`WorldPartition::memory_report`) and the
    /// tag's reservation.
    pub fn read(report: &WorldMemory) -> NavMemory {
        NavMemory {
            arena_bytes: report.staged_bytes(NAV_KIND),
            heap_bytes: MemorySystem::reserved_bytes(MemTag::WorldNav),
        }
    }

    pub fn total_bytes(&self) -> u64 {
        self.arena_bytes + self.heap_bytes
    }
}

/// One payload's tiles: a cell's base tiles, or those of one data layer.
#[derive(Debug)]
struct TileSet {
    layer: Option<DataLayerId>,
    tiles: Vec<Arc<NavTile>>,
    /// Whether the set's tiles should be in the mesh.
    active: bool,
    /// What the tiles keep on the heap, charged to `MemTag::WorldNav` until the set drops.
    heap_bytes: u64,
}

impl Drop for TileSet {
    fn drop(&mut self) {
        if self.heap_bytes > 0 {
            MemorySystem::release(MemTag::WorldNav, self.heap_bytes);
        }
    }
}

/// The `"nav"` payload kind: cooked [`NavCellData`] payloads whose tiles are in the world's
/// [`StreamedNavMesh`] while their cell is active. Servers load it: bots path on the server.
///
/// A cell can have a payload in several data layers. Each layer's tiles replace the tiles
/// with the same keys while the layer is on, and the tiles they replaced come back when it
/// goes off; tiles the layer does not carry are untouched.
#[derive(Debug)]
pub struct NavTileKind {
    layout: NavCellLayout,
    cells: BTreeMap<CellId, Vec<TileSet>>,
    priorities: BTreeMap<DataLayerId, i16>,
}

impl NavTileKind {
    /// The kind for a world laid out as `layout`.
    pub fn new(layout: NavCellLayout) -> NavTileKind {
        NavTileKind {
            layout,
            cells: BTreeMap::new(),
            priorities: BTreeMap::new(),
        }
    }

    pub fn layout(&self) -> &NavCellLayout {
        &self.layout
    }

    /// Sets a data layer's priority, as the world's manifest gives it. Where two layers
    /// carry the same tile, the greater priority wins, then the greater id; any layer wins
    /// over base tiles. Layers never set have priority 0.
    pub fn set_layer_priority(&mut self, layer: DataLayerId, priority: i16) {
        self.priorities.insert(layer, priority);
    }

    /// Cells with decoded tiles, in the mesh or waiting for their cell to activate.
    pub fn staged_cells(&self) -> usize {
        self.cells.len()
    }

    /// Where a set stands when two carry the same tile: later wins.
    fn rank(&self, layer: Option<DataLayerId>) -> (bool, i16, u32) {
        match layer {
            None => (false, 0, 0),
            Some(layer) => (
                true,
                self.priorities.get(&layer).copied().unwrap_or(0),
                layer.0,
            ),
        }
    }

    /// The tiles `cell` should have in the mesh: per key, the tile of the active set that
    /// wins.
    fn wanted(&self, cell: CellId) -> BTreeMap<NavTileKey, Arc<NavTile>> {
        let mut active: Vec<&TileSet> = self
            .cells
            .get(&cell)
            .map(|sets| sets.iter().filter(|set| set.active).collect())
            .unwrap_or_default();
        active.sort_by_key(|set| self.rank(set.layer));
        let mut wanted = BTreeMap::new();
        for set in active {
            for tile in &set.tiles {
                wanted.insert(tile.key(), tile.clone());
            }
        }
        wanted
    }

    /// Brings the mesh to what `cell` should have in it, in one swap.
    fn apply(&self, cell: CellId, world: &mut World) {
        let wanted = self.wanted(cell);
        if world.resource::<StreamedNavMesh>().is_none() {
            if wanted.is_empty() {
                return;
            }
            world.insert_resource(StreamedNavMesh::default());
        }
        let Some(nav) = world.resource_mut::<StreamedNavMesh>() else {
            return;
        };
        let have = nav.cells.remove(&cell).unwrap_or_default();
        let same = |key: &NavTileKey, tile: &Arc<NavTile>| {
            have.get(key).is_some_and(|old| Arc::ptr_eq(old, tile))
        };
        let add: Vec<Arc<NavTile>> = wanted
            .iter()
            .filter(|(key, tile)| !same(key, tile))
            .map(|(_, tile)| tile.clone())
            .collect();
        // Out go the cell's tiles that are not wanted as they are, and whatever else sits
        // at a key a tile is coming to (a tile the tile cache rebuilt keeps its key).
        let mut remove: Vec<NavTileKey> = have
            .iter()
            .filter(|(key, tile)| !wanted.get(key).is_some_and(|new| Arc::ptr_eq(new, tile)))
            .map(|(key, _)| *key)
            .chain(add.iter().map(|tile| tile.key()))
            .filter(|key| nav.mesh.tile(*key).is_some())
            .collect();
        remove.sort_unstable();
        remove.dedup();
        let unchanged = remove.is_empty() && add.is_empty();
        let now = if unchanged || nav.mesh.swap_tiles(&remove, add).is_ok() {
            wanted
        } else {
            // The mesh is as it was: so is the record.
            nav.refused_swaps += 1;
            have
        };
        if !now.is_empty() {
            nav.cells.insert(cell, now);
        }
    }

    fn set_active(&mut self, cell: CellId, layer: Option<Option<DataLayerId>>, active: bool) {
        if let Some(sets) = self.cells.get_mut(&cell) {
            for set in sets {
                if layer.is_none_or(|layer| set.layer == layer) {
                    set.active = active;
                }
            }
        }
    }
}

impl CellPayloadKind for NavTileKind {
    fn name(&self) -> &'static str {
        NAV_KIND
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
        _world: &mut World,
    ) -> Result<(), WorldError> {
        let refuse = |reason: String| WorldError::PayloadDecode {
            cell,
            kind: NAV_KIND,
            reason,
        };
        let data = NavCellData::decode(bytes).map_err(|err| match err {
            NavError::BadMagic => refuse("not a nav cell payload".into()),
            err => refuse(err.to_string()),
        })?;
        if data.cell != cell {
            return Err(refuse("the tiles are for another cell".into()));
        }
        data.check(&self.layout)
            .map_err(|err| refuse(err.to_string()))?;
        // NAV-18: the tiles' arrays go into the cell's arena, before anything is kept, so a
        // refused store leaves nothing of the payload here.
        let tiles = match staging.arena() {
            None => data.tiles,
            Some(arena) => data
                .tiles
                .into_iter()
                .map(|tile| {
                    let tile = tile.into_arena(arena).map_err(|err| {
                        WorldError::Budget(format!(
                            "cell {cell} could not stage its nav tiles in its arena: {err}"
                        ))
                    })?;
                    // NAV-20: counted to the kind in the world's memory report.
                    staging.count_stored(tile.arena_bytes());
                    Ok(tile)
                })
                .collect::<Result<Vec<_>, WorldError>>()?,
        };
        // NAV-20: what stays on the heap is charged before it is kept, so a refusal keeps
        // nothing.
        let heap_bytes: u64 = tiles.iter().map(NavTile::heap_bytes).sum();
        if heap_bytes > 0 {
            MemorySystem::try_reserve(MemTag::WorldNav, heap_bytes).map_err(|err| {
                WorldError::Budget(format!(
                    "cell {cell} could not keep {heap_bytes} bytes of nav tiles on the heap: {err}"
                ))
            })?;
        }
        let sets = self.cells.entry(cell).or_default();
        // A payload loaded again for the same layer takes the place of the first, and
        // keeps its place in the mesh until the next activation swaps the tiles.
        let active = sets
            .iter()
            .find(|set| set.layer == layer)
            .is_some_and(|set| set.active);
        sets.retain(|set| set.layer != layer);
        sets.push(TileSet {
            layer,
            tiles: tiles.into_iter().map(Arc::new).collect(),
            active,
            heap_bytes,
        });
        Ok(())
    }

    fn on_activate(&mut self, cell: CellId, world: &mut World) {
        self.set_active(cell, None, true);
        self.apply(cell, world);
    }

    fn on_deactivate(&mut self, cell: CellId, world: &mut World) {
        self.set_active(cell, None, false);
        self.apply(cell, world);
    }

    fn on_unloaded(&mut self, cell: CellId, world: &mut World) {
        if self.cells.remove(&cell).is_some() {
            // Nothing is active any more: take out whatever the cell still has in the mesh.
            self.apply(cell, world);
        }
    }

    fn on_layer_activate(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        self.set_active(cell, Some(Some(layer)), true);
        self.apply(cell, world);
    }

    fn on_layer_deactivate(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        self.set_active(cell, Some(Some(layer)), false);
        self.apply(cell, world);
    }

    fn on_layer_unloaded(&mut self, cell: CellId, layer: DataLayerId, world: &mut World) {
        if let Some(sets) = self.cells.get_mut(&cell) {
            sets.retain(|set| set.layer != Some(layer));
        }
        self.apply(cell, world);
    }
}

/// Registers the `"nav"` payload kind for a world laid out as `layout`. A world with data
/// layers that carry nav tiles makes the kind itself, gives it the layers' priorities
/// ([`NavTileKind::set_layer_priority`]) and registers it with
/// [`Activation::register_payload_kind`].
pub fn register_payload_kind(
    activation: &mut Activation,
    layout: NavCellLayout,
) -> Result<(), WorldError> {
    activation.register_payload_kind(Box::new(NavTileKind::new(layout)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::payload::tests::{cell, layout, square_tile};
    use euc_ecs::WorldDesc;
    use euc_nav::NavLayer;

    const MISSION: DataLayerId = DataLayerId(2);
    const NIGHT: DataLayerId = DataLayerId(5);

    fn key(x: i32, z: i32) -> NavTileKey {
        NavTileKey {
            x,
            z,
            layer: NavLayer(0),
        }
    }

    /// Tiles of cell (9, 7) at keys `(36 + i, 28)` for each `i`, all at `height`.
    fn payload(columns: &[i32], height: f32) -> Vec<u8> {
        let layout = layout();
        NavCellData {
            cell: cell(9, 7),
            tiles: columns
                .iter()
                .map(|i| square_tile(&layout, 36 + i, 28, height))
                .collect(),
        }
        .encode()
    }

    /// The height of each tile the mesh has along the cell's first row, by column.
    fn heights(world: &World) -> Vec<(i32, f32)> {
        let nav = world.resource::<StreamedNavMesh>().unwrap();
        (0..4)
            .filter_map(|i| {
                let tile = nav.mesh().tile(key(36 + i, 28))?;
                Some((i, tile.verts()[0][1]))
            })
            .collect()
    }

    #[test]
    fn layers_replace_only_their_tiles_by_priority_and_give_them_back() {
        let c = cell(9, 7);
        let mut world = World::new(WorldDesc::default());
        let mut kind = NavTileKind::new(layout());
        kind.set_layer_priority(MISSION, 20);
        kind.set_layer_priority(NIGHT, 10);
        assert_eq!((kind.name(), kind.server_relevant()), ("nav", true));

        kind.on_loaded(c, None, &payload(&[0, 1, 2], 0.0), &mut world)
            .unwrap();
        assert_eq!(kind.staged_cells(), 1);
        assert!(world.resource::<StreamedNavMesh>().is_none());
        kind.on_activate(c, &mut world);
        assert_eq!(heights(&world), vec![(0, 0.0), (1, 0.0), (2, 0.0)]);
        let version = world
            .resource::<StreamedNavMesh>()
            .unwrap()
            .mesh()
            .version();

        // Night (priority 10) carries columns 1 and 3; mission (20) carries 1 and 2.
        kind.on_loaded(c, Some(NIGHT), &payload(&[1, 3], 1.0), &mut world)
            .unwrap();
        kind.on_layer_activate(c, NIGHT, &mut world);
        assert_eq!(
            heights(&world),
            vec![(0, 0.0), (1, 1.0), (2, 0.0), (3, 1.0)]
        );
        let nav = world.resource::<StreamedNavMesh>().unwrap();
        assert_eq!(nav.mesh().version(), version + 1, "one swap a change");
        assert_eq!(nav.cell_tiles(c).len(), 4);
        assert_eq!(nav.cells().collect::<Vec<_>>(), vec![c]);

        kind.on_loaded(c, Some(MISSION), &payload(&[1, 2], 2.0), &mut world)
            .unwrap();
        kind.on_layer_activate(c, MISSION, &mut world);
        assert_eq!(
            heights(&world),
            vec![(0, 0.0), (1, 2.0), (2, 2.0), (3, 1.0)]
        );

        // Mission goes: night's tile is back at column 1 and the base tile at column 2.
        kind.on_layer_deactivate(c, MISSION, &mut world);
        kind.on_layer_unloaded(c, MISSION, &mut world);
        assert_eq!(
            heights(&world),
            vec![(0, 0.0), (1, 1.0), (2, 0.0), (3, 1.0)]
        );
        // Night goes: the base tiles, and the tile only night had is gone.
        kind.on_layer_deactivate(c, NIGHT, &mut world);
        assert_eq!(heights(&world), vec![(0, 0.0), (1, 0.0), (2, 0.0)]);
        kind.on_layer_unloaded(c, NIGHT, &mut world);

        // Activating again changes nothing and does not touch the mesh.
        let version = world
            .resource::<StreamedNavMesh>()
            .unwrap()
            .mesh()
            .version();
        kind.on_activate(c, &mut world);
        let nav = world.resource::<StreamedNavMesh>().unwrap();
        assert_eq!(nav.mesh().version(), version);

        kind.on_deactivate(c, &mut world);
        kind.on_unloaded(c, &mut world);
        let nav = world.resource::<StreamedNavMesh>().unwrap();
        assert_eq!(nav.mesh().tiles().count(), 0);
        assert_eq!(nav.cells().count(), 0);
        assert_eq!(nav.refused_swaps(), 0);
        assert_eq!(kind.staged_cells(), 0);
    }

    #[test]
    fn a_tile_rebuilt_at_run_time_leaves_with_its_cell() {
        let c = cell(9, 7);
        let mut world = World::new(WorldDesc::default());
        let mut kind = NavTileKind::new(layout());
        kind.on_loaded(c, None, &payload(&[0, 1], 0.0), &mut world)
            .unwrap();
        kind.on_activate(c, &mut world);
        // The tile cache swaps a rebuilt tile in at the same key.
        let rebuilt = Arc::new(square_tile(&layout(), 36, 28, 0.5));
        world
            .resource_mut::<StreamedNavMesh>()
            .unwrap()
            .mesh_mut()
            .replace_tile(rebuilt)
            .unwrap();
        assert_eq!(heights(&world), vec![(0, 0.5), (1, 0.0)]);
        kind.on_deactivate(c, &mut world);
        kind.on_unloaded(c, &mut world);
        assert!(heights(&world).is_empty());
    }

    #[test]
    fn a_cell_unloaded_before_it_activates_leaves_nothing() {
        let c = cell(9, 7);
        let mut world = World::new(WorldDesc::default());
        let mut kind = NavTileKind::new(layout());
        kind.on_loaded(c, None, &payload(&[0], 0.0), &mut world)
            .unwrap();
        kind.on_unloaded(c, &mut world);
        assert_eq!(kind.staged_cells(), 0);
        assert!(world.resource::<StreamedNavMesh>().is_none());
        // Bytes for another cell, and bytes that are not a payload, are refused and stage
        // nothing.
        let other = cell(3, 3);
        for bytes in [payload(&[0], 0.0), b"junk".to_vec()] {
            let err = kind.on_loaded(other, None, &bytes, &mut world).unwrap_err();
            assert!(matches!(err, WorldError::PayloadDecode { kind: "nav", .. }));
        }
        assert_eq!(kind.staged_cells(), 0);
    }
}
