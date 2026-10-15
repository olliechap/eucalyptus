# World partition (`mer_world`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-14 |
| Updated by | Claude Opus 5.5 (high) |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | world |
| Layer | L3 World and systems |
| Crate(s) | `mer_world`, `mer_world_cook` (cook-time HLOD and cell build processors, feature `tools`) |
| Depends on | [core/*](../core/ecs.md), [asset-pipeline](../assets/asset-pipeline.md), [io-streaming](../assets/io-streaming.md), [asset-database](../assets/asset-database.md) |
| Used by | [terrain-foliage](terrain-foliage.md), [procedural-generation](procedural-generation.md), [time-weather](time-weather.md), [renderer](../rendering/renderer.md), [navigation](../game-ai/navigation.md), [population](../game-ai/population.md), [replication](../networking/replication.md), [world-editor](../editor/world-editor.md), [gameplay-framework](../gameplay/gameplay-framework.md) |
| Phase first needed | P4 (v1), v2 by P5, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** Not started.

**Still to do.** This module, as specified below.

## Purpose and scope

World partition turns a world of hundreds of km² and 50M+ placed instances into a bounded working
set. It divides the world into a hierarchy of **cells**, decides which cells must be resident and
active around every **streaming source** (players, cameras, cinematics, server interest), drives
their load/activate/deactivate lifecycle, swaps in **HLOD** for distant cells, and keeps
large-world coordinates precise through origin rebasing. It is the single answer to "what part
of the world exists right now, and at what fidelity" for every other world-facing module.

**In scope**

- Hierarchical spatial grid of cells (default 128 m leaf, quadtree levels up to 16 km) plus vertical layering for tall cities.
- Data layers (base, night, mission-specific, seasonal, destruction states) that add or replace cell content.
- Streaming sources with predictive look-ahead from velocity, acceleration, flight paths and cinematic cameras.
- Cell state machine (unloaded → requested → loading → loaded → activating → active → deactivating), with deadlines and budgets.
- HLOD generation at cook time and runtime swap with cross-fade.
- Origin rebasing and the `OriginShift` event; ownership of the camera/physics-island origin policy on top of `WorldPos`.
- Seamless interiors: interior cells, portals, and interior-aware streaming.
- Level instances: prefab-like placements of whole sub-levels, many times, with per-instance overrides.
- Runtime spatial queries (what is near X, which cell contains Y) over loaded and unloaded content.
- Server-side partition: per-client cell interest sets that replication consumes.

**Out of scope (owned elsewhere)**

- Byte-level IO, packages, decompression and memory residency: [io-streaming](../assets/io-streaming.md).
- Terrain heightfields and foliage instances: [terrain-foliage](terrain-foliage.md) (it registers its own per-cell payloads with us).
- Replication relevancy decisions and priority accumulators: [replication](../networking/replication.md) (consumes our cell interest sets).
- Precise physics queries (raycasts, overlaps): [physics](../simulation/physics.md); our `SpatialQuery` is coarse, cell- and bounds-level.
- GPU page tables for geometry and virtual textures: [renderer](../rendering/renderer.md), [geometry](../rendering/geometry.md).
- Editing tools (region load UI, one-file-per-actor storage UX): [world-editor](../editor/world-editor.md); we own the storage format they edit.
- Procedural content creation: [procedural-generation](procedural-generation.md) (outputs placements into our cells).

## What to build

1. **Cell grid and hierarchy**: `CellId` encoding (level, x, y, z-slab) in a `u64`; leaf size cvar (default 128 m); quadtree levels L0 (128 m) to L7 (16 km); optional vertical slabs of 64 m for skyscraper districts.
2. **Cell manifest**: per-world cooked index mapping `CellId` to bounds, data layers present, payload list (entities, terrain tiles, nav tiles, HLOD), byte sizes, and dependency asset IDs. Memory-mapped at boot.
3. **Payload registry**: a `CellPayloadKind` trait that other modules implement (terrain, foliage, nav, audio zones) so their per-cell data streams and activates with the cell without `mer_world` knowing their types.
4. **Streaming sources**: `StreamingSource` component with radius per payload kind, priority, and a motion model (static, ground vehicle, aircraft, scripted path, cinematic spline).
5. **Predictive look-ahead**: extrapolates each source along its motion model for a horizon (default 4 s, up to 8 s for aircraft) and produces a time-to-need per cell, which becomes an IO `Deadline`.
6. **Streaming planner**: per-tick job that unions all sources, computes desired cell set and fidelity (full, HLOD level n, unloaded), ranks by deadline and importance, and issues requests within byte and count budgets.
7. **Cell state machine**: explicit states and transitions with timeouts, cancellation and retry; time-sliced activation (spawn N entities per tick) so activating a dense city block never exceeds its tick budget.
8. **Activation pipeline**: deserialise cell entity blobs into batched ECS `Commands` (`spawn_batch`), resolve cross-cell references, register physics and nav payloads, emit `CellActivated`.
9. **Data layers**: `DataLayer` assets with runtime state (inactive, loaded, active), a priority/override order, and conditions (time of day, mission flag, season); layer switches stream as diffs, not full reloads.
10. **HLOD builder** (`mer_world_cook`): merges cell content into proxy meshes per HLOD level (merged meshes with simplified materials at level 1, impostor cards/atlases at level 2+), registered as an asset-pipeline `Processor`; incremental rebuild when a cell's content hash changes.
11. **HLOD runtime**: `HlodSet` per cell group, screen-size-based selection with hysteresis, dithered cross-fade (8 frames) between HLOD and full content, and a guarantee that HLOD is resident before the full cell unloads.
12. **Origin rebasing**: `OriginPolicy` keeps the render/physics origin within 2 km of the primary source; on a shift, publishes `OriginShift` at a tick boundary so renderer, physics, audio and VFX rebase their `f32` state in the same tick.
13. **Interiors**: interior cells keyed by a parent exterior cell and portal set; portal-graph visibility for streaming (an interior streams in when a portal is within radius and its door is openable); interiors may be level instances.
14. **Level instances**: `LevelInstance` placements referencing a sub-level asset with transform and override patch; shared cooked payload, instanced at activation; supports nesting (depth ≤ 4).
15. **Spatial index**: loose quadtree of entity bounds for active cells plus the manifest for unloaded ones; `SpatialQuery` for point, sphere, box, frustum and ray-against-cell-bounds queries.
16. **Server partition**: on servers, computes per-client interest cells from player position and view (distance rings plus portal visibility) and publishes `InterestSet` deltas each tick for replication; supports multiple shards owning disjoint cell ranges (v3).
17. **Persistence hooks**: per-cell dirty state (destroyed props, moved vehicles, opened doors) serialised as `mer_reflect` patches so unloading and reloading a cell restores player-visible changes.
18. **Budgets and diagnostics**: resident cell counts, bytes in flight, missed deadlines, activation time per tick, pop-in events (full content arriving after it became visible) as metrics with `BudgetMonitor`s.
19. **Debug visualisation**: cell grid overlay coloured by state, source look-ahead cones, HLOD levels, and a streaming timeline view via the agent surface.
20. **Agent surface**: query cells and states, force region loads, move sources along paths in headless runs, dump streaming timelines and pop-in reports.

## How it works

### Cell hierarchy

The world is a square of side `2^k × leaf` metres centred on the world origin (default k = 10,
leaf 128 m, so 131 km per side). Every placed object is assigned at cook time to the **smallest
cell level whose cell fully contains its streaming bounds** (loose bounds = object bounds grown by
its largest visibility distance at full LOD, clamped). Small props land in 128 m leaves; a
bridge lands in a 1 km cell; a mountain landmark lands in a 16 km cell. This is the
"loose hierarchical grid" technique; it keeps each object in exactly one cell without splitting.

```text
Level  Cell size   Typical content                         Default load radius
L0     128 m       props, interiors' doors, street dressing      384 m
L1     256 m       buildings, small terrain features              768 m
L2     512 m       large buildings, road segments                1.5 km
L3     1 km        bridges, towers, terrain macro tiles           3 km
L4–L7  2–16 km     landmarks, HLOD proxies of children        always (HLOD only)

CellId (u64) = | level:4 | slab:6 | y:27 | x:27 |
```

Vertical slabs (64 m) are only used in cells flagged `vertical` by the cook (dense high-rise
districts), so a player at street level does not load penthouse interiors.

### Streaming loop

```mermaid
flowchart LR
    S[StreamingSource components<br/>players, cameras, cinematics] --> P[Predict: extrapolate<br/>4-8 s horizon]
    P --> D[Desired set: cells x fidelity<br/>+ time-to-need]
    M[Cell manifest mmap] --> D
    D --> R[Rank by deadline, importance<br/>apply byte and count budgets]
    R -->|IoRequest + Deadline + PrefetchHint| IO[mer_io]
    IO -->|StreamHandle ready| A[Activation pipeline<br/>time-sliced spawn]
    A -->|CellActivated| C[Consumers: renderer, physics,<br/>nav, terrain, population]
    R -->|cells no longer desired| U[Deactivate then unload<br/>after HLOD resident]
```

Per tick (in `PreTick`, as a `Bulk`-priority job that must finish before `PostTick`):

1. **Gather** all `StreamingSource`s; each has radii per payload kind and a motion model.
2. **Predict**: for each source, sample its predicted position at t = 0, 0.5, 1, 2, 4 (and 8 for
   aircraft) seconds. Ground vehicles use constant-acceleration extrapolation clamped to the road
   graph direction when on a road; aircraft use velocity plus turn-rate cone; cinematics read
   their camera spline exactly. The earliest time a cell's loose bounds intersect a source's
   radius at any sample is that cell's **time-to-need**.
3. **Desire**: the desired fidelity of a cell is the best level any source asks for. Fidelity is
   `Full`, `Hlod(n)` or `None`; HLOD selection uses projected screen size with 10% hysteresis.
4. **Rank** requests by `(time_to_need, importance)`; importance boosts mission-critical layers
   and the cell under the player. Convert time-to-need to an absolute `Deadline` for `mer_io`.
5. **Budget**: stop issuing when bytes in flight ≥ `world.stream_inflight_mb` or resident cells
   reach `world.max_resident_cells`; when over budget, evict the lowest-priority `Full` cells to
   their HLOD (never evict a cell within the player's minimum radius).
6. **Prefetch**: send `PrefetchHint`s for cells with time-to-need in the 4–12 s band so
   `mer_io` can schedule them in idle bandwidth without committing memory.

At 300 km/h (83 m/s) a 4 s horizon gives 333 m of look-ahead, roughly one L0 load radius. With
NVMe at 10 GB/s and a ≤ 25 MB average cell payload, a full L0 ring ahead of the car streams in
under 0.5 s, leaving the rest of the horizon as slack for priority inversion and seek-heavy cells.

### Cell state machine

```text
          request                 bytes ready            activation complete
Unloaded ────────► Requested ────────► Loaded ────────► Activating ────────► Active
   ▲                  │ cancel           │                (time-sliced)        │
   │                  ▼                  │ not desired                         │ not desired
   └──────────────  (drop)  ◄────────────┴──── Unloading ◄──── Deactivating ◄──┘
```

- **Requested → Loaded** is pure IO; cancellation is free until bytes land.
- **Loaded → Active** spends tick budget: entity blobs are decoded on worker jobs into staged
  component columns, then applied as `spawn_batch` commands at the next sync point in slices of
  `world.activate_slice_entities` (default 2,000) per tick. Payload kinds (terrain, nav, physics
  colliders) receive `on_activate` callbacks in registration order.
- **Deactivating** first runs payload `on_deactivate`, captures the cell's dirty state as patches
  (persistence), then despawns its entities in slices.
- A cell is never `Unloading` while a dependent HLOD that represents it is not resident; this
  ordering is what prevents holes in the skyline.

### HLOD

At cook time `mer_world_cook` builds, for every cell at L1 and above, an HLOD proxy of all
descendant content: level 1 = merged mesh with clustered geometry and a baked material atlas
(albedo, normal, ORM); level 2+ = octahedral impostors for buildings and trees, plus merged
terrain skirts. Proxies are geometry assets handled by [geometry](../rendering/geometry.md) as
regular cluster meshes, so they benefit from GPU culling. At runtime a parent cell's HLOD is shown
when its children are not all `Active`, and hidden (dither cross-fade over 8 frames) once they are.
Emissive night windows are baked into a separate HLOD emissive mask so the city skyline at night
uses the `night` data layer without loading interiors.

### Origin rebasing and coordinates

Authoritative positions are `WorldPos` (`f64`) everywhere (D11). Rendering and physics use `f32`
relative to a **local origin** owned by this module. When the primary source moves more than
`world.rebase_distance_m` (default 2 km) from the origin, the origin snaps to the nearest 1 km grid
point under the source and `OriginShift { old, new, tick }` is published in `PostTick`. Consumers
must apply the shift before the next `Extract`. Servers do not rebase (they simulate in `f64` plus
per-physics-island origins handled by [physics](../simulation/physics.md)); each client rebases
independently, which is why networking never carries `f32` local positions.

### Interiors and portals

An interior is a set of interior cells attached to an exterior cell, connected through `Portal`
records (door or opening, with a convex polygon). Interiors stream when a portal enters a small
radius (default 40 m) and is reachable (door not locked, or player has a key flag), and activate
when the portal is within 15 m or visible. Inside an interior, exterior cells beyond the portal
frustum drop to HLOD, freeing memory for dense interiors. Portal visibility is also used by the
server partition so players do not receive replication for rooms they cannot see into.

### Level instances

A `LevelInstance` references a sub-level asset (its own cell manifest in local space) plus a
transform and an override `Patch`. At cook time, instances are expanded into the host cell's
manifest as a reference, not a copy: the sub-level's payload is cooked once and shared. At
activation the instance's entities are spawned with the instance transform applied and overrides
patched. This is how 3,000 near-identical petrol stations cost one cooked payload.

### Server partition and interest

The server runs the same planner with one source per connected player (no HLOD, no prediction
beyond 1 s), but only for **gameplay payloads** (colliders, nav, gameplay entities); render
payloads are excluded with the `server` feature. In addition it emits, per client, an
`InterestSet` of cells in distance rings (near ≤ 150 m, mid ≤ 600 m, far ≤ 2 km) filtered by
portal visibility. [Replication](../networking/replication.md) uses the ring as one input to its
`RelevancyPolicy`; it owns the actual send decisions.

### Threading and memory

- Planner and spatial index updates are kernel jobs at `Bulk` priority; activation decoding uses
  `Bulk` workers; command application happens at ECS sync points.
- Cell entity payloads are decoded into `FrameAllocator`-backed staging buffers, then copied into
  ECS columns; nothing in the hot path allocates from the global heap.
- Memory tag `MemTag::World` covers the manifest, spatial index and staging; payload bytes are
  owned by `mer_io`'s `ResidencyManager` under its budget.

## Public API sketch

Signatures only. Names in §8 of the brief (`WorldPartition`, `CellId`, `CellState`,
`StreamingSource`, `DataLayer`, `HlodSet`, `LevelInstance`, `OriginShift`, `SpatialQuery`) are
canonical; the rest are local to `mer_world`.

```rust
// ---------- Cells ----------
/// Packed hierarchical cell identifier: level (4 bits), vertical slab (6), y (27), x (27).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Reflect)]
pub struct CellId(u64);

impl CellId {
    pub fn from_world(pos: WorldPos, level: u8, grid: &GridDesc) -> CellId;
    pub fn level(self) -> u8;
    pub fn parent(self) -> Option<CellId>;
    pub fn children(self) -> impl Iterator<Item = CellId>;
    pub fn bounds(self, grid: &GridDesc) -> Aabb; // in world space, f64 centre + f32 extents
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Reflect)]
pub enum CellState { Unloaded, Requested, Loaded, Activating, Active, Deactivating, Unloading }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Reflect)]
pub enum Fidelity { None, Hlod(u8), Full }

pub struct GridDesc {
    pub leaf_size_m: f64,   // default 128.0
    pub levels: u8,         // default 8 (L0..L7)
    pub world_half_extent_m: f64,
    pub slab_height_m: f64, // default 64.0
}

// ---------- Streaming sources ----------
#[derive(Component, Reflect, Clone)]
pub struct StreamingSource {
    pub priority: SourcePriority,         // Player, Cinematic, Camera, Server, Editor
    pub motion: MotionModel,
    /// Override per payload kind; falls back to the cell-level defaults.
    pub radius_scale: f32,
    pub layers: SmallVec<[DataLayerId; 4]>, // extra layers this source requires (e.g. a mission)
}

#[derive(Reflect, Clone)]
pub enum MotionModel {
    Static,
    Ground { max_speed_mps: f32 },
    Air { max_speed_mps: f32, max_turn_rate_rad_s: f32 },
    Path { spline: AssetRef<Spline>, speed_mps: f32 },
    Cinematic { camera: Entity },
}

// ---------- Partition resource ----------
/// World-level resource owning the manifest, planner, state machine and spatial index.
pub struct WorldPartition { /* manifest, cell table, planner state */ }

impl Resource for WorldPartition {}

impl WorldPartition {
    pub fn open(world_asset: AssetRef<WorldManifest>, cfg: PartitionConfig) -> Result<Self, WorldError>;
    pub fn cell_state(&self, cell: CellId) -> CellState;
    pub fn fidelity(&self, cell: CellId) -> Fidelity;
    pub fn cells_in_state(&self, state: CellState) -> impl Iterator<Item = CellId> + '_;
    /// Pin a region (editor, cutscene prewarm); returns a guard that unpins on drop.
    pub fn pin_region(&mut self, bounds: Aabb, fidelity: Fidelity, reason: &'static str) -> RegionPin;
    /// Block-free readiness check used by loading-screen-free teleports.
    pub fn is_region_ready(&self, bounds: Aabb, fidelity: Fidelity) -> bool;
    pub fn local_origin(&self) -> WorldPos;
    pub fn spatial(&self) -> &dyn SpatialQuery;
    pub fn register_payload_kind(&mut self, kind: Box<dyn CellPayloadKind>);
    pub fn set_layer_state(&mut self, layer: DataLayerId, state: LayerState);
    pub fn stats(&self) -> StreamingStats;
}

pub struct PartitionConfig {
    pub role: PartitionRole,              // Client, Server, Editor
    pub max_resident_cells: u32,
    pub stream_inflight_bytes: u64,
    pub activate_slice_entities: u32,
}

// ---------- Payload kinds (implemented by other modules) ----------
/// Per-cell data owned by another module (terrain tiles, nav tiles, audio zones, foliage).
/// Registered at startup; mer_world streams and sequences it without knowing its type.
pub trait CellPayloadKind: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    /// Radius multiplier relative to the cell's default load radius (nav uses > 1, foliage < 1).
    fn radius_scale(&self) -> f32 { 1.0 }
    fn server_relevant(&self) -> bool;
    fn on_loaded(&self, cell: CellId, bytes: StreamHandle<[u8]>, cmds: &mut Commands) -> Result<(), WorldError>;
    fn on_activate(&self, cell: CellId, cmds: &mut Commands);
    fn on_deactivate(&self, cell: CellId, cmds: &mut Commands);
}

// ---------- Data layers ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct DataLayerId(u32);

/// Cooked asset: content that adds to or overrides base cells under a condition.
#[derive(Reflect)]
pub struct DataLayer {
    pub id: DataLayerId,
    pub name: String,
    pub kind: DataLayerKind,   // Base, TimeOfDay, Mission, Seasonal, DestructionState, Custom
    pub priority: i16,         // higher overrides lower on the same object
    pub replicated: bool,      // server decides state; clients follow
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Reflect)]
pub enum LayerState { Inactive, Loaded, Active }

// ---------- HLOD ----------
#[derive(Component, Reflect)]
pub struct HlodSet {
    pub cell: CellId,
    /// Cooked HLOD mesh assets (cluster meshes interpreted by mer_geometry; opaque IDs here).
    pub levels: SmallVec<[AssetId; 3]>,
    pub screen_size_thresholds: SmallVec<[f32; 3]>,
    pub emissive_night_mask: Option<AssetRef<Texture>>,
}

// ---------- Level instances ----------
#[derive(Component, Reflect, Clone)]
pub struct LevelInstance {
    pub level: AssetRef<WorldManifest>,
    pub transform: Transform,  // relative to the host cell; world position via WorldPos
    pub overrides: Patch,
}

// ---------- Origin ----------
/// Published at a tick boundary; consumers rebase f32 state before the next Extract.
#[derive(Event, Clone, Copy, Debug, Reflect)]
pub struct OriginShift { pub old_origin: WorldPos, pub new_origin: WorldPos, pub tick: u64 }

#[derive(Event, Clone, Copy, Debug)]
pub struct CellActivated { pub cell: CellId }
#[derive(Event, Clone, Copy, Debug)]
pub struct CellDeactivated { pub cell: CellId }

// ---------- Spatial queries ----------
/// Coarse spatial queries over cell content. Precise geometry queries go to mer_physics.
pub trait SpatialQuery: Send + Sync {
    fn cell_at(&self, pos: WorldPos, level: u8) -> CellId;
    fn cells_overlapping(&self, bounds: Aabb, out: &mut Vec<CellId>);
    fn entities_in_sphere(&self, centre: WorldPos, radius_m: f32, filter: QueryMask, out: &mut Vec<Entity>);
    fn entities_in_frustum(&self, frustum: &Frustum, filter: QueryMask, out: &mut Vec<Entity>);
    fn nearest(&self, pos: WorldPos, filter: QueryMask, max_dist_m: f32) -> Option<Entity>;
    fn interior_at(&self, pos: WorldPos) -> Option<InteriorId>;
}

// ---------- Server interest ----------
/// Per-client cell rings published each server tick for mer_replication.
pub struct InterestSet {
    pub client: NetClientKey,
    pub near: SmallVec<[CellId; 32]>,
    pub mid: SmallVec<[CellId; 64]>,
    pub far: SmallVec<[CellId; 128]>,
}

// ---------- Errors ----------
#[derive(thiserror::Error, Debug)]
pub enum WorldError {
    #[error("world manifest {0:?} is missing or has wrong schema version")]
    BadManifest(AssetId),
    #[error("cell {cell:?} payload '{kind}' failed to decode: {reason}")]
    PayloadDecode { cell: CellId, kind: &'static str, reason: String },
    #[error("level instance nesting exceeds depth {0}")]
    InstanceDepth(u8),
    #[error("streaming budget exceeded: {0}")]
    Budget(String),
}
```

Example (gameplay-crate code, not `mer_world`): a vehicle becomes a high-speed streaming source
when the player enters it.

```rust
fn on_enter_vehicle(mut cmds: Commands, q: Query<(Entity, &VehicleDesc), Added<Driver>>) {
    for (e, desc) in &q {
        cmds.entity(e).insert(StreamingSource {
            priority: SourcePriority::Player,
            motion: MotionModel::Ground { max_speed_mps: desc.top_speed_mps },
            radius_scale: 1.0,
            layers: SmallVec::new(),
        });
    }
}
```

## Data formats and schemas

- **Source storage (editor, version control)**: one file per placed object or level instance
  ("one file per actor"), RON, path `world/<world>/cells/<level>/<x>_<y>[_<slab>]/<AssetId>.ron`,
  holding `{asset_id, template, transform: {pos: [f64;3], rot, scale}, layer, overrides}`. Merge
  conflicts are per object, never per cell. [world-editor](../editor/world-editor.md) and
  [collaboration](../editor/collaboration.md) edit these files.
- **World manifest (cooked, `.mwm`)**: header `{magic "MWMF", version u16, schema_hash u64,
  grid: GridDesc, cell_count u32, layer_count u16}`, then a sorted array of
  `CellRecord {id: CellId, bounds, layers_mask: u64, payload_offsets: [(kind_hash u64, PackageEntry)], bytes u32, hlod: Option<AssetId>, flags}`.
  Sorted by Morton order of (x, y) within each level so range queries are contiguous. Memory-mapped
  via `mer_io`; ≈ 64 B per cell, so 1M cells ≈ 64 MB (counted in budget below).
- **Cell entity payload**: per cell and layer, archetype-grouped columns in `mer_reflect` fast
  binary encoding (same layout family as ECS `WorldSnapshot`), positions stored as `f32` offsets
  from the cell centre and widened to `WorldPos` on activation; zstd per payload, packed into
  `.mpak` by [io-streaming](../assets/io-streaming.md).
- **HLOD assets**: regular cluster-mesh and texture assets with `Provenance = Generated(mer_world_cook)`
  and a dependency on every source object's `ContentHash` so DDC invalidation is exact.
- **Persistence patch log**: per cell, a list of `(stable_object_id u64, Patch)`; saved by
  [gameplay-framework](../gameplay/gameplay-framework.md) `SaveGame` for single player and by
  persistence services for online worlds.
- **Network messages**: data layer state changes (`LayerStateMsg {layer, state, tick}`) are
  replicated as server events via [replication](../networking/replication.md); cell streaming
  itself is never networked (each client streams independently).

CVars owned:

| CVar | Default | Notes |
|---|---|---|
| `world.leaf_size_m` | 128 | Cook-time; changing requires re-cook |
| `world.lookahead_s` | 4.0 | 8.0 for `MotionModel::Air` |
| `world.stream_inflight_mb` | 512 | Bytes requested but not yet ready |
| `world.max_resident_cells` | 6,000 | All levels, client |
| `world.activate_slice_entities` | 2,000 | Per tick across all activating cells |
| `world.activate_budget_ms` | 1.0 | Hard per-tick cap on activation work on the main sync point |
| `world.rebase_distance_m` | 2,000 | Client only |
| `world.hlod_hysteresis` | 0.1 | Screen-size ratio |
| `world.interior_stream_radius_m` | 40 | Portal distance |
| `world.server_interest_rings_m` | [150, 600, 2000] | Server only |
| `world.debug_draw_cells` | false | Overlay |

## Integration points

| Module | World partition consumes | World partition provides |
|---|---|---|
| [ECS](../core/ecs.md) | `World`, `Commands` (`spawn_batch`), `Events<T>`, `Resource` | `WorldPartition` resource, `StreamingSource`/`HlodSet`/`LevelInstance` components, `OriginShift`, `CellActivated`/`CellDeactivated` events |
| [math](../core/math.md) | `WorldPos`, `DVec3`, `Aabb`, `Frustum`, `Spline`, `Transform` | — |
| [runtime-kernel](../core/runtime-kernel.md) | `JobSystem`, `TaskPriority::Bulk`, `TickClock` | Planner and activation jobs scheduled in `PreTick` |
| [memory](../core/memory.md) | `FrameAllocator`, `MemoryBudget`, `MemoryPressure` events (evict to HLOD on pressure) | Budget report for `MemTag::World` |
| [reflection](../core/reflection.md) | `Reflect`, `Patch`, fast binary serializer, `CVar<T>` | Schemas for source cell files and manifest |
| [io-streaming](../assets/io-streaming.md) | `Vfs`, `IoRequest`, `IoPriority`, `Deadline`, `StreamHandle<T>`, `ResidencyManager`, `PrefetchHint` | Desired cell set with deadlines; prefetch hints |
| [asset-database](../assets/asset-database.md) | `AssetId`, `AssetRef<T>`, `ContentHash`, `DependencyGraph` | Cell membership metadata for asset search ("which cells use this mesh") |
| [asset-pipeline](../assets/asset-pipeline.md) | `Processor`, `CookRequest`, `DerivedDataCache`, `AssetChanged` | `mer_world_cook` processors: cell builder, HLOD builder, manifest writer |
| [terrain-foliage](terrain-foliage.md), [navigation](../game-ai/navigation.md), [audio-engine](../audio/audio-engine.md) | `CellPayloadKind` implementations | Cell lifecycle callbacks, `OriginShift` |
| [procedural-generation](procedural-generation.md) | — (procgen depends on us and writes placements into source cells at cook time) | `CellId` bounds and layer IDs for `GenContext`; on-demand runtime cells via `CellPayloadKind` |
| [physics](../simulation/physics.md) (L2, downward dependency) | `PhysicsWorld` origin rebase call on clients; collider components are spawned by reflection from cell payloads | — |
| [renderer](../rendering/renderer.md), [geometry](../rendering/geometry.md), [vfx](../rendering/vfx.md) | — (L3 peers with no listed edge; HLOD meshes are opaque `AssetId`s here) | `HlodSet` with fade state, `OriginShift` (see interface requests) |
| [population](../game-ai/population.md) | — | `SpatialQuery`, `CellActivated` (spawn opportunities), district tags in cell flags |
| [replication](../networking/replication.md) | — | `InterestSet` per client, cell ownership per shard (v3), `LayerStateMsg` |
| [time-weather](time-weather.md) | — (time-weather depends on us) | `set_layer_state` used to toggle time-of-day and seasonal data layers |
| [gameplay-framework](../gameplay/gameplay-framework.md), [narrative-cinematics](../gameplay/narrative-cinematics.md) | — | `StreamingSource` for player pawns, vehicles and cinematic cameras; mission data layers; `is_region_ready` for teleports; persistence patch log for `SaveGame` |
| [world-editor](../editor/world-editor.md) | `RegionLoadRequest` (mapped to `pin_region`) | One-file-per-object storage, cell grid overlay, HLOD rebuild commands |
| [verification](../ai-tooling/verification.md) | `PlaytestBot` (drive/fly paths) | Pop-in and missed-deadline metrics for perf gates |

**Interface requests**

- `mer_memory`: add `MemTag::World` (manifest, spatial index, staging).
- `mer_kernel`: confirm a `TaskPriority::Bulk` level below default for planner/activation jobs.
- `mer_replication`: accept `InterestSet` (defined here) as an input to `RelevancyPolicy`; needs a
  stable per-client key type (`NetClientKey` placeholder here; replace with replication's client
  identity type if it defines one).
- New cross-module trait `CellPayloadKind` (owned here) for terrain, nav and audio per-cell data;
  the brief lists only `WorldPartition` etc. as owned names, so the integration pass should add it.
- `OriginShift` reach: renderer, geometry, vfx, lighting and environment rendering are L3 peers
  with no listed edge to world-partition, yet must rebase in the same tick. Request either (a) a
  permitted one-way peer edge `rendering/* → world-partition` for the `OriginShift` event only, or
  (b) a `LocalOrigin` resource type in `mer_math` that `mer_world` writes and renderers read.
  This doc assumes (b) is acceptable; `OriginShift` stays owned and published here.
- `mer_physics`: expose a client-side origin rebase entry point on `PhysicsWorld` (shift all
  bodies and broadphase by an offset without waking bodies).
- Camera streaming sources: the renderer cannot add `StreamingSource` (no edge); gameplay,
  narrative and editor add them to camera entities instead.

## Performance budgets

Console-baseline reference machine (README §2.1), flagship content density.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Planner tick (all sources, 4 players split-screen max) | ≤ 0.15 ms | 0.3 ms | `mer.world.plan` span |
| Activation on main sync point per tick | ≤ 0.6 ms | 1.0 ms | `mer.world.activate` span |
| Activation decode jobs (worker time per tick) | ≤ 2 ms total | 4 ms | span sum |
| Drive at 300 km/h through city: full-fidelity cells missing when visible | 0 per 10 min | 3 per 10 min | `world.pop_in` metric in `drive_300` bot |
| Fly at 500 km/h at 300 m altitude: HLOD gaps (no representation) | 0 | 0 | `world.hole` metric in `fly_500` bot |
| Time-to-need met (deadlines hit) | ≥ 99.5% of requests | 98% | `world.deadline_hit_ratio` |
| Teleport to arbitrary point to playable (fade) | ≤ 1.5 s | 3 s | `teleport_random` test |
| Origin shift handling (all consumers) | ≤ 0.2 ms | 0.5 ms | `mer.world.origin_shift` span |
| Spatial query: sphere 50 m in dense city | ≤ 4 µs | 10 µs | `bench_sphere_query` |
| Resident memory: manifest + index + staging (flagship) | ≤ 160 MB | 256 MB | `MemTag::World` |
| Resident payload bytes (owned by `mer_io`, requested by us) | ≤ 6 GB | 8 GB | `ResidencyManager` report |
| Server partition + interest sets, 150 clients | ≤ 0.25 ms per tick | 0.5 ms | `mer.world.server_interest` span |
| Cook: incremental HLOD rebuild after editing one building | ≤ 20 s | 60 s | cook farm metric |

Engine context: the README's ≤ 5 ms simulation critical path at 60 fps gives world partition
≤ 1.0 ms on the critical path (planner + sync-point activation); decode work runs off the
critical path on workers.

## Open-source starting points

No open-source Rust crate does world partition at this scale; the core is in-house from v1. We
borrow building blocks and study engines for design.

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| Unreal Engine World Partition, HLOD and Level Instances (docs and talks) | UE5 line | Reference | Design reference for loose grid, data layers, one-file-per-actor, HLOD layers | Not usable code (licence); grid is 2D only | Adopt the concepts; add vertical slabs, velocity look-ahead and server interest that UE leaves to game code |
| `rstar` | latest stable (0.x) | 0 → 2 | R*-tree for static spatial index of loaded entity bounds in v1 | Rebuild-heavy for churn; not job-parallel; allocation on insert | Replace in v2 with our loose quadtree in pooled nodes, updated incrementally from ECS change ticks, which is cheaper for millions of moving entities |
| `glam` (via `mer_math`) | latest stable | 0 | Vector math in planner | None (already wrapped by math) | Keep through `mer_math` |
| `memmap2` (via `mer_io`/`mer_platform`) | latest stable | 0 | Memory-map manifests | None | Keep behind `mer_io` |
| `zstd` (via `mer_io`) | latest stable | 0 | Payload compression | CPU decode cost at 10 GB/s | `mer_io` moves to GPU decompression paths; no change here |
| `meshopt` (meshoptimizer bindings) | latest stable | 1 | HLOD mesh simplification and merging in `mer_world_cook` | Per-mesh, not scene-aware; no material baking | Wrap in v1; v2 adds scene-level merge, visibility-aware simplification and atlas baking in-house (shared with [geometry](../rendering/geometry.md)'s cluster builder) |
| `xatlas` (C++, via bindings) | latest stable | 1 | UV atlasing for HLOD material bakes | C++ FFI in a tools-only crate; slow for huge merges | Keep tools-only; replace with a parallel Rust chart packer in v2 if cook time budget is missed |
| `morton-encoding` or in-house bit interleave | latest stable | 0 → 2 | Morton order for manifest sorting | Trivial | Replace with 20 lines in `mer_math` |

Licences: all MIT/Apache-2.0/zlib except `xatlas` (MIT), fine for tools.

## Everything needed to be fully operational

- **Cook integration**: `mer_world_cook` processors registered with [asset-pipeline](../assets/asset-pipeline.md): cell assignment, entity payload writer, HLOD builder, manifest writer; incremental by `ContentHash`.
- **IO integration**: deadline-aware requests and prefetch through [io-streaming](../assets/io-streaming.md); residency budget negotiated at boot.
- **Payload registrations** from terrain-foliage, navigation, audio, population and procgen, each tested with a fake cell.
- **Editor**: region load and pin UI, cell grid and state overlay, data layer panel, HLOD preview and rebuild button, level-instance editing, streaming timeline panel ([world-editor](../editor/world-editor.md) on our agent surface).
- **Test worlds**: `grid_test` (synthetic uniform 16 km² with N props per cell), `city_block_dense` (4 km² dense city with interiors and vertical slabs), `flight_corridor` (100 km straight line with landmarks), generated deterministically by [procedural-generation](procedural-generation.md) or a script.
- **Bots**: `drive_300`, `fly_500`, `teleport_random`, `interior_hop` paths for [verification](../ai-tooling/verification.md).
- **Server build**: `server` feature that excludes render payloads and HLOD.
- **Docs**: rustdoc with examples; `AGENT.md` listing the invariants below; a "how to add a payload kind" guide.

### Definition of done (v1, P4)

- [ ] All 20 "What to build" items implemented behind the API in this doc (server shards may be stubs).
- [ ] P4 driving sandbox (16 km²) streams with zero loading screens after boot.
- [ ] `drive_300` and `fly_500` bots pass hard limits on the P4 world for 30 minutes.
- [ ] Origin shift verified with physics, renderer and audio consumers (no visible jump, no physics impulse).
- [ ] Interiors stream seamlessly through at least 50 doors in the P4 world.
- [ ] HLOD built and swapped for every L1+ cell; incremental HLOD rebuild under 60 s.
- [ ] Agent surface registered and covered by contract tests.
- [ ] All perf budgets at hard-limit level; target level tracked.

v2 (P6) adds: in-house spatial index, scene-aware HLOD, server interest at 150 clients, all
targets met. v3 (P7) adds: 200 km² flagship world, vertical slabs, shard ownership for server
meshing, persistent dirty state for online worlds.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | `CellId` encode/decode, parent/children, bounds; state machine transitions incl. cancel and retry; layer override resolution | 100% of transitions covered; line coverage ≥ 90% on planner and state machine |
| Property | Random object bounds: each object assigned to exactly one cell, whose loose bounds contain the object's streaming bounds | 100k cases per CI run, zero violations |
| Property | Random source paths: every cell whose bounds intersect a source radius at time t is `Active` or has an HLOD ancestor `Active` at t (given unlimited IO) | Zero holes in 10k random paths |
| Integration | Fake IO with injected latency/jitter (50–500 ms) and out-of-order completion; check no dangling cross-cell references and no double spawn | Zero errors in 1k runs |
| Integration | Origin shift during heavy physics (100 stacked boxes, car at 80 m/s): compare trajectories with and without forced shifts | Position error ≤ 0.1 mm; no impulses |
| Golden | Cooked manifest for `grid_test` is bit-identical across two cooks and across cook-machine counts (1 vs 8) | Bit-identical |
| Golden | Screenshot at 20 fixed camera positions in `city_block_dense` after streaming settles | Matches approved goldens (perceptual diff ≤ 0.5%) |
| Perf | Bench and bot budgets from the Performance budgets table | Hard limits block merge; > 5% regression vs baseline blocks merge unless approved |
| Soak | 2-hour mixed bot (drive, fly, teleport, interiors) on the largest current world | No memory growth > 1% after warm-up; zero holes; pop-in within hard limit |
| Fuzz | Manifest and cell payload deserialisation (`cargo fuzz`) | 1 CPU-hour per night, zero crashes or panics |
| Determinism | Server partition interest sets for a recorded 150-player match replay | Identical sets every tick across runs and worker counts |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton**: `mer_world` with the types in this doc as stubs; compile-only. Context: this doc, ECS and math API sections.
2. **Cell grid**: `CellId`, `GridDesc`, bounds, loose assignment. Gate: unit + assignment property test.
3. **Manifest format and writer** (`mer_world_cook`) plus mmap reader. Gate: golden manifest bit-identical across cooks; fuzz target exists.
4. **State machine with fake IO**: all transitions, cancellation, retries. Gate: fake-IO integration test.
5. **Planner v1**: sources, static radii, ranking, budgets (no prediction). Gate: hole property test with unlimited IO.
6. **Prediction**: motion models and time-to-need deadlines. Gate: `drive_300` bot on `grid_test`.
7. **Activation pipeline**: decode jobs, sliced `spawn_batch`, payload callbacks. Gate: activation budget bench.
8. **Payload kind trait** plus a fake payload; then one task per real payload kind in the owning crate (terrain, nav, audio).
9. **Origin rebasing** with physics/renderer consumers. Gate: origin shift integration test.
10. **HLOD builder** (cook) then **HLOD runtime** (selection, fade, residency ordering). Gate: `fly_500` zero holes; golden screenshots.
11. **Data layers**. Gate: layer switch test (night layer on/off without full reload).
12. **Interiors and portals**, then **level instances**. Gate: `interior_hop` bot.
13. **Server partition and interest sets**. Gate: determinism test on replay.
14. **Agent surface, debug draw, editor panels** (editor panels as a separate world-editor task).

### Context to give agents

- This doc; `mer_io` request/deadline API; ECS `Commands` and events; `WorldPos` rules from
  `mer_math`; for HLOD tasks the geometry `ClusterMesh` API; for server tasks the replication
  `RelevancyPolicy` docs.

### Invariants to put in every prompt

1. No IO or decode work blocks the main thread; all waiting is through `StreamHandle` readiness.
2. A cell never unloads while it is visible and its HLOD representative is not resident.
3. Structural ECS changes from streaming only happen through commands at sync points, sliced to `world.activate_budget_ms`.
4. Authoritative positions are `WorldPos` (`f64`); `f32` local positions never leave the client process and never enter save files or the network.
5. `OriginShift` is applied by every consumer in the same tick it is published.
6. Cook output is deterministic: same inputs give a bit-identical manifest regardless of machine count.
7. `mer_world` never names a payload type from another crate; it only sees `CellPayloadKind`.

### Known traps for agents

- Using `HashMap` iteration to build manifests or rank requests (non-deterministic cook and flaky tests). Use sorted Morton order.
- "Fixing" pop-in by inflating radii; budgets on resident memory will catch it, but reviewers should reject it.
- Testing only with instant fake IO; gates must include latency and out-of-order completion.
- Storing `f32` positions relative to the current local origin in persistence patches.
- Spawning a whole cell in one sync point because the test world is small.
- Forgetting the server build: code that touches HLOD or render payloads must be behind `client`.

### Human review required

- Manifest and source file format changes (they invalidate cooks and merge history).
- Origin rebasing policy, coordinate conventions, and any budget relaxation.
- Server interest rules (competitive information exposure; coordinate with anti-cheat).

## Agent surface

Registered with [`mer_engine_mcp`](../ai-tooling/engine-mcp.md) under `world.`. Mutating commands
need the `world.write` scope (editor/headless sessions only) and are audit-logged.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `world.grid` | — | `GridDesc` JSON | None |
| `world.cell_at` | `{pos: [f64;3], level?}` | `{cell, bounds, state, fidelity}` | None |
| `world.cells` | `{bounds?, state?, level?, limit}` | `[{cell, state, fidelity, bytes, layers}]` | None |
| `world.load_region` | `{bounds, fidelity, wait_s?}` | `{pin_id, ready: bool, elapsed_s}` | Pins region until `world.unpin` |
| `world.unpin` | `{pin_id}` | `{ok}` | Releases pin |
| `world.set_layer` | `{layer, state}` | `{ok}` | Changes data layer state |
| `world.sources` | — | `[{entity, priority, motion, predicted_path}]` | None |
| `world.drive_source` | `{entity?, path: [[f64;3]], speed_mps}` | `{source_entity}` | Creates/moves a headless source along a path |
| `world.streaming_stats` | `{window_s}` | `StreamingStats` (in-flight bytes, deadline hit ratio, pop-ins, holes) | None |
| `world.timeline` | `{window_s}` | Per-cell state transitions with timestamps | None |
| `world.query_sphere` | `{centre, radius_m, mask?}` | `[entity]` | None |
| `world.rebuild_hlod` | `{cells: [cell]}` | `{cook_request_id}` | Queues HLOD cook |
| `world.interest` | `{client}` (server) | `InterestSet` JSON | None |

Invariants exposed via `world.invariants`: the seven invariants above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P4 | Loose grid, planner with prediction, state machine, sliced activation, `rstar` index, meshopt HLOD, origin rebasing, interiors, data layers, level instances | P5 dense city misses activation or pop-in limits; server interest needed for P6 |
| v2 | P5–P6 | In-house incremental spatial index, scene-aware HLOD with baked atlases and night emissive masks, server interest for 150 clients, GPU-assisted desirability (screen-size estimation on GPU) | Flagship world (200 km²) exceeds manifest/index memory or cook budget |
| v3 | P7 | Vertical slabs, hierarchical manifest paging (manifest itself streamed by L4+ regions), shard ownership and handoff for server meshing, persistent online dirty state, learned look-ahead (player-behaviour model trained on telemetry) | — (10-year target) |

10-year notes: content will be mostly generated, so cell counts grow faster than authored worlds
today. Keep the planner O(sources × candidate cells) with candidate cells bounded by radius, never
O(world cells).

## Risks and open questions

- **Activation spikes in dense cities.** Mitigation: sliced activation, per-tick hard cap, and
  priority boost for cells nearest the player; diagnostics flag cells whose payload exceeds 4,000 entities.
- **Prediction misses** (sudden U-turn, teleport, fast travel). Mitigation: minimum radius always
  loaded; teleports go through `is_region_ready` with a short fade; HLOD guarantees a representation.
- **HLOD cook time** at flagship scale. Mitigation: incremental by content hash, DDC sharing, cook
  farm; budget gate on incremental rebuild.
- **Server interest leaks information.** Mitigation: portal-visibility filtering and anti-cheat review of interest rules.
- **Cell size choice** (128 m) may be wrong for interiors or open countryside. Mitigation: leaf size is a cook-time cvar per world; benchmark 64/128/256 m in P4.
- **Open question**: should `InterestSet` live here or in replication? Lean: computed here (spatial knowledge), consumed by replication; revisit at integration.
- **Proposed: a shared `mer_spatial` utility crate (L0/L1)** for the loose quadtree used by world partition, navigation and population. Not in the module list; until accepted, the index lives in `mer_world` and others use `SpatialQuery`.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| WORLD-D1 | Loose hierarchical grid, one cell per object | No object splitting; big objects stream from coarser cells; simple manifests | Flat uniform grid (large objects duplicated or popping); octree of arbitrary depth (unbounded manifest) |
| WORLD-D2 | 128 m default leaf with vertical slabs only where flagged | Balance payload size (≤ 25 MB) vs request count; slabs only cost where needed | 3D grid everywhere (wasteful in countryside) |
| WORLD-D3 | Prediction converts to IO deadlines | Lets `mer_io` schedule globally against all requesters | Fixed larger radii (memory waste at 300 km/h) |
| WORLD-D4 | HLOD must be resident before children unload | Never show holes | Best-effort HLOD (holes at speed) |
| WORLD-D5 | Origin rebasing on clients only, servers stay `f64` | Networking and persistence stay in `WorldPos`; physics islands handle precision on servers | Global rebasing everywhere (complex for multi-player servers) |
| WORLD-D6 | One file per placed object in source control | Merge-friendly for hundreds of humans and agents | One file per cell (constant conflicts) |
| WORLD-D7 | Payload kinds via trait registration | Keeps `mer_world` independent of terrain, nav and audio crates | Hard-coded payload enum (dependency cycles) |
| WORLD-D8 | Streaming is never networked; only data layer state is | Each client streams by its own camera; less bandwidth | Server-driven streaming (latency, cost) |
