//! A streamed world's static meshes in the renderer's compact scene (REND-31).
//!
//! [`StaticMeshesKind`] is the [`STATIC_MESHES_KIND`] payload kind: world partition calls it as
//! cells load, activate, deactivate and unload, and it stages each cell's (and each data
//! layer's) decoded [`StaticMeshes`]. The partition's callbacks see only the ECS world, so the
//! kind never touches the renderer. [`WorldStatics::sync`] runs once a tick after the
//! partition's update: it hands the partition's local origin to the renderer and brings the
//! GPU scene to the staged sets, one renderer static cell per set, every mesh spawned with
//! `GpuScene::spawn_static` (compact when it fits, full when it does not).
//!
//! Interiors (WPART-41): an interior's payload is staged and drawn the same way, as a set of its
//! own keyed by the interior and placed in its host cell's frame, so it comes and goes while the
//! host's sets stay as they are. An active interior is drawn like anything else: portals cull
//! nothing here.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use euc_asset_db::AssetId;
use euc_ecs::World;
use euc_math::{CellFrame, DVec3, WorldPos};
use euc_renderer::{
    GeometryId, GpuScene, InstanceDesc, InstanceId, MaterialId, Renderer, StaticCellId,
};
use euc_world::{
    CellId, CellPayloadKind, DataLayerId, GridDesc, InteriorId, StaticMesh, StaticMeshes,
    WorldError, WorldPartition, STATIC_MESHES_NAME,
};

/// What the static meshes need from a game's assets.
pub trait StaticAssets {
    /// The registered geometry of the cooked mesh `mesh`, or `None` while it is not loaded. A
    /// mesh waiting for it is asked for again on the next sync.
    fn geometry(&mut self, mesh: AssetId) -> Option<GeometryId>;

    /// The material `material` is drawn with, or `None` while it is not loaded.
    /// [`AssetId::NONE`] is the default material. The default draws everything with it.
    fn material(&mut self, material: AssetId) -> Option<MaterialId> {
        let _ = material;
        Some(MaterialId::DEFAULT)
    }
}

/// The frame a cell's static meshes are placed in: the cell's loose bounds on the ground plane
/// (every object assigned to the cell has its pivot inside them), and a reference height
/// halfway between the lowest and the highest mesh, with a vertical half range of at least
/// [`CellFrame::VERTICAL_HALF_RANGE_M`]. A function of its arguments only, so a cell gets the
/// same frame each time it loads.
pub fn static_cell_frame(cell: CellId, grid: &GridDesc, meshes: &[StaticMesh]) -> CellFrame {
    let bounds = cell.loose_bounds(grid);
    let (low, high) = meshes
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), m| {
            (lo.min(m.position.0.y), hi.max(m.position.0.y))
        });
    let (reference, half) = if low <= high {
        let half_span = (high - low) * 0.5;
        // One metre over the span, so the highest mesh is strictly inside.
        (
            low + half_span,
            (half_span + 1.0).max(CellFrame::VERTICAL_HALF_RANGE_M),
        )
    } else {
        (0.0, CellFrame::VERTICAL_HALF_RANGE_M)
    };
    let origin = WorldPos(DVec3::new(bounds.min.0.x, reference, bounds.min.0.z));
    let size = bounds.max.0.x - bounds.min.0.x;
    CellFrame::new(origin, size)
        .and_then(|frame| frame.with_vertical_half_range(half))
        .expect("a valid grid gives finite, positive cell bounds")
}

/// Counters of [`WorldStatics`], cells' and interiors' sets together.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct StaticCounters {
    /// Decoded sets staged by the payload kind, wanted or not.
    pub staged: u32,
    /// Sets with a static cell in the scene.
    pub live_cells: u32,
    /// Meshes spawned into the scene.
    pub instances: u32,
    /// Of those, the ones in the compact layout.
    pub compact: u32,
    /// Meshes of live sets not spawned yet: their assets are not loaded, or the scene was full.
    pub waiting: u32,
    /// Spawns the scene refused since the start (it was full); each is tried again.
    pub refused: u64,
}

/// A set of meshes: a cell's base payload (`None`) or one data layer's.
type SetKey = (CellId, Option<DataLayerId>);

#[derive(Debug)]
struct Staged {
    payload: Arc<StaticMeshes>,
    wanted: bool,
    /// Moves each time the set is loaded, so a set reloaded between two syncs is rebuilt.
    generation: u64,
}

#[derive(Debug)]
struct Live {
    cell: StaticCellId,
    generation: u64,
    payload: Arc<StaticMeshes>,
    /// Indices of the payload's meshes not spawned yet, ascending.
    pending: Vec<u32>,
    instances: Vec<InstanceId>,
    /// Each payload mesh's instance once spawned, by its index in the payload.
    by_index: Vec<Option<InstanceId>>,
    compact: u32,
}

impl Live {
    /// The instance of mesh `index`, once spawned, and the set's generation.
    fn instance(&self, index: u32) -> Option<(InstanceId, u64)> {
        let id = self.by_index.get(index as usize).copied().flatten()?;
        Some((id, self.generation))
    }
}

/// The staged and the live sets of one kind of key: cells' and layers', or interiors'.
#[derive(Debug)]
struct Sets<K> {
    staged: BTreeMap<K, Staged>,
    live: BTreeMap<K, Live>,
}

impl<K> Default for Sets<K> {
    fn default() -> Self {
        Self {
            staged: BTreeMap::new(),
            live: BTreeMap::new(),
        }
    }
}

impl<K: Copy + Ord> Sets<K> {
    fn stage(&mut self, key: K, payload: StaticMeshes, generation: u64) {
        self.staged.insert(
            key,
            Staged {
                payload: Arc::new(payload),
                wanted: false,
                generation,
            },
        );
    }

    /// Takes out of `scene` every live set that is no longer wanted or was loaded again.
    fn remove_stale(&mut self, scene: &mut GpuScene) {
        let staged = &self.staged;
        self.live.retain(|key, live| {
            let keep = staged
                .get(key)
                .is_some_and(|s| s.wanted && s.generation == live.generation);
            if !keep {
                scene.remove_static_cell(live.cell);
            }
            keep
        });
    }

    /// Gives every wanted set without one a static cell, in the frame of the cell its payload
    /// names, and spawns what waits. Returns how many the scene refused.
    fn spawn(
        &mut self,
        scene: &mut GpuScene,
        grid: &GridDesc,
        assets: &mut dyn StaticAssets,
    ) -> u64 {
        let mut refused = 0;
        for (key, staged) in &self.staged {
            if !staged.wanted || self.live.contains_key(key) {
                continue;
            }
            // The payload's header names the cell it was loaded for, or an interior's host.
            let frame = static_cell_frame(staged.payload.cell, grid, &staged.payload.meshes);
            let Ok(cell) = scene.add_static_cell(frame) else {
                // The scene holds as many static cells as it can: try again next time.
                refused += 1;
                continue;
            };
            self.live.insert(
                *key,
                Live {
                    cell,
                    generation: staged.generation,
                    payload: staged.payload.clone(),
                    pending: (0..staged.payload.meshes.len() as u32).collect(),
                    instances: Vec::new(),
                    by_index: vec![None; staged.payload.meshes.len()],
                    compact: 0,
                },
            );
        }
        for live in self.live.values_mut() {
            refused += live.spawn_pending(scene, assets);
        }
        refused
    }
}

impl Live {
    /// Spawns the meshes whose assets are loaded; the rest wait. Returns how many the scene
    /// refused, which wait too.
    fn spawn_pending(&mut self, scene: &mut GpuScene, assets: &mut dyn StaticAssets) -> u64 {
        if self.pending.is_empty() {
            return 0;
        }
        let mut refused = 0;
        let payload = self.payload.clone();
        let cell = self.cell;
        let mut spawned = Vec::new();
        self.pending.retain(|&index| {
            let mesh = &payload.meshes[index as usize];
            let (Some(geometry), Some(material)) =
                (assets.geometry(mesh.mesh), assets.material(mesh.material))
            else {
                return true;
            };
            let desc = InstanceDesc {
                position: mesh.position,
                rotation: mesh.rotation,
                scale: mesh.scale,
                geometry,
                material,
                flags: mesh.flags,
            };
            match scene.spawn_static(cell, desc) {
                Ok(id) => {
                    spawned.push((index, id));
                    false
                }
                Err(_) => {
                    refused += 1;
                    true
                }
            }
        });
        for (index, id) in spawned {
            if scene.is_compact(id) == Some(true) {
                self.compact += 1;
            }
            self.instances.push(id);
            self.by_index[index as usize] = Some(id);
        }
        refused
    }
}

#[derive(Debug, Default)]
struct State {
    cells: Sets<SetKey>,
    /// Interiors' sets, apart from their hosts' (WPART-41).
    interiors: Sets<InteriorId>,
    next_generation: u64,
    refused: u64,
}

impl State {
    fn next_generation(&mut self) -> u64 {
        self.next_generation += 1;
        self.next_generation
    }
}

/// A world's static meshes and the GPU scene's static cells they are in. Cloning shares it: the
/// payload kind registered with the partition and the copy the client syncs are one.
///
/// A client wires it as:
///
/// ```ignore
/// let statics = WorldStatics::new();
/// partition.register_payload_kind(Box::new(statics.payload_kind()))?;
/// // Each tick, after the partition's update:
/// statics.sync(&partition, &mut renderer, &mut assets);
/// ```
#[derive(Clone, Debug, Default)]
pub struct WorldStatics {
    state: Arc<Mutex<State>>,
}

impl WorldStatics {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The payload kind to register with world partition; it shares this handle's state.
    pub fn payload_kind(&self) -> StaticMeshesKind {
        StaticMeshesKind {
            statics: self.clone(),
        }
    }

    /// Once a tick, after the partition's update: the renderer's origin becomes the
    /// partition's local origin (from the next frame on; the renderer's own rebase rule is off
    /// from then on), and the scene's static cells follow the partition's active cells
    /// ([`Self::apply`]).
    pub fn sync<B: AsRef<[u8]>>(
        &self,
        partition: &WorldPartition<B>,
        renderer: &mut Renderer,
        assets: &mut dyn StaticAssets,
    ) {
        renderer.set_origin(Some(partition.local_origin()));
        self.apply(renderer.scene_mut(), partition.manifest().grid(), assets);
    }

    /// Brings `scene` to the staged sets: a set that is no longer wanted, or was loaded again,
    /// loses its static cell (and every instance in it); a wanted set without one gets one and
    /// spawns its meshes. A mesh whose assets are not loaded, or that the scene refuses, waits
    /// for the next call. Cells' sets are visited in cell order, then layer order, then
    /// interiors' in id order.
    pub fn apply(&self, scene: &mut GpuScene, grid: &GridDesc, assets: &mut dyn StaticAssets) {
        let mut guard = self.lock();
        let state = &mut *guard;
        // Take out what is gone or stale first, so its slots are free for what comes in.
        state.cells.remove_stale(scene);
        state.interiors.remove_stale(scene);
        let refused =
            state.cells.spawn(scene, grid, assets) + state.interiors.spawn(scene, grid, assets);
        state.refused += refused;
    }

    /// The scene's static cell for a cell's base meshes (`layer` `None`) or one data layer's,
    /// while it has one.
    pub fn static_cell(&self, cell: CellId, layer: Option<DataLayerId>) -> Option<StaticCellId> {
        let state = self.lock();
        state.cells.live.get(&(cell, layer)).map(|live| live.cell)
    }

    /// The instances spawned for a set, in spawn order.
    pub fn instances(&self, cell: CellId, layer: Option<DataLayerId>) -> Vec<InstanceId> {
        self.lock()
            .cells
            .live
            .get(&(cell, layer))
            .map(|live| live.instances.clone())
            .unwrap_or_default()
    }

    /// The scene's static cell for an interior's meshes, while it has one (WPART-41).
    pub fn interior_static_cell(&self, interior: InteriorId) -> Option<StaticCellId> {
        let state = self.lock();
        state.interiors.live.get(&interior).map(|live| live.cell)
    }

    /// The instances spawned for an interior, in spawn order.
    pub fn interior_instances(&self, interior: InteriorId) -> Vec<InstanceId> {
        self.lock()
            .interiors
            .live
            .get(&interior)
            .map(|live| live.instances.clone())
            .unwrap_or_default()
    }

    /// The instance of mesh `index` of a set's payload, once spawned, and the set's generation,
    /// which moves each time the set is loaded again (its instances then are new). Baked
    /// lighting places its receivers by it (LGT-37).
    pub fn instance(
        &self,
        cell: CellId,
        layer: Option<DataLayerId>,
        index: u32,
    ) -> Option<(InstanceId, u64)> {
        let state = self.lock();
        state.cells.live.get(&(cell, layer))?.instance(index)
    }

    /// [`Self::instance`] of an interior's payload (WPART-46).
    pub fn interior_instance(&self, interior: InteriorId, index: u32) -> Option<(InstanceId, u64)> {
        let state = self.lock();
        state.interiors.live.get(&interior)?.instance(index)
    }

    pub fn counters(&self) -> StaticCounters {
        let state = self.lock();
        let mut counters = StaticCounters {
            staged: (state.cells.staged.len() + state.interiors.staged.len()) as u32,
            live_cells: (state.cells.live.len() + state.interiors.live.len()) as u32,
            refused: state.refused,
            ..StaticCounters::default()
        };
        let interiors = state.interiors.live.values();
        for live in state.cells.live.values().chain(interiors) {
            counters.instances += live.instances.len() as u32;
            counters.compact += live.compact;
            counters.waiting += live.pending.len() as u32;
        }
        counters
    }
}

/// The [`STATIC_MESHES_KIND`](euc_world::STATIC_MESHES_KIND) payload kind of a
/// [`WorldStatics`]. A client registers it; a server never loads the payload.
#[derive(Debug)]
pub struct StaticMeshesKind {
    statics: WorldStatics,
}

impl StaticMeshesKind {
    fn want(&self, cell: CellId, layer: Option<Option<DataLayerId>>, wanted: bool) {
        let mut state = self.statics.lock();
        for ((c, l), staged) in state.cells.staged.iter_mut() {
            if *c == cell && layer.is_none_or(|layer| layer == *l) {
                staged.wanted = wanted;
            }
        }
    }

    fn drop_sets(&self, cell: CellId, layer: Option<Option<DataLayerId>>) {
        self.statics
            .lock()
            .cells
            .staged
            .retain(|(c, l), _| !(*c == cell && layer.is_none_or(|layer| layer == *l)));
    }

    fn want_interior(&self, interior: InteriorId, wanted: bool) {
        if let Some(staged) = self.statics.lock().interiors.staged.get_mut(&interior) {
            staged.wanted = wanted;
        }
    }
}

/// The payload in `bytes`, which must have been cooked for `cell`.
fn decode_for(cell: CellId, bytes: &[u8]) -> Result<StaticMeshes, WorldError> {
    let payload = StaticMeshes::decode(bytes).map_err(|e| match e {
        WorldError::PayloadDecode { kind, reason, .. } => {
            WorldError::PayloadDecode { cell, kind, reason }
        }
        other => other,
    })?;
    // A payload cooked for another cell would draw its meshes in this cell's frame: a cook or
    // packaging mistake fails the cell, or the interior, instead (WPART-35).
    if payload.cell != cell {
        return Err(WorldError::PayloadDecode {
            cell,
            kind: STATIC_MESHES_NAME,
            reason: format!("its header names cell {}, not this cell", payload.cell),
        });
    }
    Ok(payload)
}

impl CellPayloadKind for StaticMeshesKind {
    fn name(&self) -> &'static str {
        STATIC_MESHES_NAME
    }

    fn server_relevant(&self) -> bool {
        false
    }

    fn on_loaded(
        &mut self,
        cell: CellId,
        layer: Option<DataLayerId>,
        bytes: &[u8],
        _world: &mut World,
    ) -> Result<(), WorldError> {
        let payload = decode_for(cell, bytes)?;
        let mut state = self.statics.lock();
        let generation = state.next_generation();
        state.cells.stage((cell, layer), payload, generation);
        Ok(())
    }

    fn on_activate(&mut self, cell: CellId, _world: &mut World) {
        self.want(cell, None, true);
    }

    fn on_deactivate(&mut self, cell: CellId, _world: &mut World) {
        self.want(cell, None, false);
    }

    fn on_unloaded(&mut self, cell: CellId, _world: &mut World) {
        self.drop_sets(cell, None);
    }

    fn on_layer_activate(&mut self, cell: CellId, layer: DataLayerId, _world: &mut World) {
        self.want(cell, Some(Some(layer)), true);
    }

    fn on_layer_deactivate(&mut self, cell: CellId, layer: DataLayerId, _world: &mut World) {
        self.want(cell, Some(Some(layer)), false);
    }

    fn on_layer_unloaded(&mut self, cell: CellId, layer: DataLayerId, _world: &mut World) {
        self.drop_sets(cell, Some(Some(layer)));
    }

    fn supports_interiors(&self) -> bool {
        true
    }

    fn on_interior_loaded(
        &mut self,
        host: CellId,
        interior: InteriorId,
        bytes: &[u8],
        _world: &mut World,
    ) -> Result<(), WorldError> {
        let payload = decode_for(host, bytes)?;
        let mut state = self.statics.lock();
        let generation = state.next_generation();
        state.interiors.stage(interior, payload, generation);
        Ok(())
    }

    fn on_interior_activate(&mut self, _host: CellId, interior: InteriorId, _world: &mut World) {
        self.want_interior(interior, true);
    }

    fn on_interior_deactivate(&mut self, _host: CellId, interior: InteriorId, _world: &mut World) {
        self.want_interior(interior, false);
    }

    fn on_interior_unloaded(&mut self, _host: CellId, interior: InteriorId, _world: &mut World) {
        self.statics.lock().interiors.staged.remove(&interior);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::{Quat, Vec3};

    fn mesh(x: f64, y: f64, z: f64) -> StaticMesh {
        StaticMesh {
            mesh: AssetId(1),
            material: AssetId::NONE,
            position: WorldPos(DVec3::new(x, y, z)),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            flags: 0,
        }
    }

    #[test]
    fn a_cell_frame_holds_its_meshes_and_depends_on_nothing_else() {
        let grid = GridDesc::new(256.0, 3, 10, 64.0).unwrap();
        let cell = CellId::new(0, 900, 700, 0).unwrap();
        let bounds = cell.loose_bounds(&grid);
        let meshes = [
            mesh(bounds.min.0.x, -30.0, bounds.min.0.z),
            mesh(bounds.max.0.x - 0.001, 5_000.0, bounds.max.0.z - 0.001),
        ];
        let frame = static_cell_frame(cell, &grid, &meshes);
        assert!(meshes.iter().all(|m| frame.contains(m.position)));
        assert_eq!(frame.size_m(), 512.0);
        assert_eq!(frame.origin().0.y, 2_485.0);
        assert_eq!(frame, static_cell_frame(cell, &grid, &meshes));
        // Meshes near one height keep the default range.
        let flat = static_cell_frame(cell, &grid, &meshes[..1]);
        assert_eq!(
            flat.vertical_half_range_m(),
            CellFrame::VERTICAL_HALF_RANGE_M
        );
        assert_eq!(flat.origin().0.y, -30.0);
        let empty = static_cell_frame(cell, &grid, &[]);
        assert_eq!(empty.origin().0.y, 0.0);
    }

    #[test]
    fn the_kind_stages_sets_by_cell_and_layer() {
        let statics = WorldStatics::new();
        let mut kind = statics.payload_kind();
        let mut world = World::new(euc_ecs::WorldDesc::default());
        let cell = CellId::new(0, 1, 2, 0).unwrap();
        let bytes = |meshes: Vec<StaticMesh>| StaticMeshes { cell, meshes }.encode().unwrap();
        kind.on_loaded(cell, None, &bytes(vec![mesh(0.0, 0.0, 0.0)]), &mut world)
            .unwrap();
        let layer = DataLayerId(4);
        kind.on_loaded(cell, Some(layer), &bytes(vec![]), &mut world)
            .unwrap();
        assert!(kind.on_loaded(cell, None, b"junk", &mut world).is_err());
        assert_eq!(statics.counters().staged, 2);
        kind.on_activate(cell, &mut world);
        assert!(statics.lock().cells.staged.values().all(|s| s.wanted));
        kind.on_layer_deactivate(cell, layer, &mut world);
        assert!(!statics.lock().cells.staged[&(cell, Some(layer))].wanted);
        assert!(statics.lock().cells.staged[&(cell, None)].wanted);
        kind.on_layer_unloaded(cell, layer, &mut world);
        assert_eq!(statics.counters().staged, 1);
        kind.on_deactivate(cell, &mut world);
        kind.on_unloaded(cell, &mut world);
        assert_eq!(statics.counters().staged, 0);
        assert!(!kind.server_relevant());
        assert_eq!(kind.name(), "static_meshes");
    }
}
