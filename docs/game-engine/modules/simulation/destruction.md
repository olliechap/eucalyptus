# Destruction (`euc_destruction`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-15 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | simulation |
| Layer | L3 World and systems |
| Crate(s) | `euc_destruction` (runtime), `euc_destruction_cook` (fracture and support-graph processors, `tools` feature) |
| Depends on | [physics](physics.md), [world-partition](../world/world-partition.md) (peer: `CellId`, cell events, `LevelInstance`), assets/* ([asset-pipeline](../assets/asset-pipeline.md), [io-streaming](../assets/io-streaming.md), [asset-database](../assets/asset-database.md)), core/* |
| Used by | [vehicles](vehicles.md) (deformable bodies), [geometry](../rendering/geometry.md) (implements `FractureRenderSink`), [gameplay-framework](../gameplay/gameplay-framework.md). Via data, no crate edge: [replication](../networking/replication.md) (`DestructionLog` through a gameplay adapter), [vfx](../rendering/vfx.md) and [audio-engine](../audio/audio-engine.md) (gameplay bridge) |
| Phase first needed | P5 (v1), v2 by P6, v3 by P7 |
| Status | Design |

## Implementation status

**Done (API skeleton and support graph, DEST-01, review).** `euc_destruction` exists as a shared
L3 crate with no ECS, physics or rendering dependency. It declares the ids (`ChunkId`, packing a
level and a 24-bit index; `NodeId`, `BondId`, `AssemblyId`, `DestructionMaterialId`),
`Relevance`, `DamageKind`, `DestructionMode`, `FracturePattern`, `FractureRecipe` (without the
interior material, which comes with the cook), `ChunkDesc` (without the collider and render
range) and `DestructionError` (`BadBond`, `BadNode`, `InvalidGraph`, `BondSetMismatch`). The
support graph is a pure library: `SupportGraph::new` validates nodes and bonds (at most
`MAX_SUPPORT_NODES`, 65,536, the cooked table's 16-bit ends; no self bonds; finite, non-negative
masses, areas and strengths) and builds each node's bond list; `BrokenBonds` is the one-bit-per-bond
set; `Connectivity::compute` runs union-find over the whole bonds and numbers the islands in order
of their lowest node, with each island's node count, mass (summed in node order) and anchor, so
the result is a pure function of the graph and the broken set and does not depend on bond order.
It reuses its buffers. Gate: `tests/connectivity.rs` checks 10,000 random graphs, breaking bonds
one at a time, against a BFS oracle and checks that a break never re-anchors a node
(`EUC_DEST_PROP_GRAPHS` raises the count for a nightly run).

**Still to do.** Everything else specified below: the fracture cook and patterns (DEST-02,
DEST-03), the dormant and active runtime and render sink (DEST-04), damage and bond breaking
(DEST-05), the stress pass (DEST-06), debris (DEST-07), events and persistence (DEST-08), the
agent surface, and v2's log and replay. The connectivity bench (`bench_connectivity_2k`) comes
with the stress pass's perf gate (DEST-06).

## Purpose and scope

`euc_destruction` makes the world breakable: windows shatter, walls get holed, cover erodes under
fire, lamp posts snap, building facades partially collapse, and vehicle bodies crumple. It owns
the data (pre-fractured assets, structural support graphs), the runtime rules (damage
accumulation, fracture triggers, support propagation, debris lifecycle) and the network model
(a server-authoritative `DestructionLog` that clients replay deterministically).

Design pressures:

- **Competitive integrity**: in networked sessions destruction changes lines of sight and cover,
  so the *gameplay-relevant* part (which pieces exist, at which tick they were removed) must be
  identical on server and all clients and known to lag compensation. Cosmetic debris motion need
  not be.
- **Scale**: a city block can hold 10k+ destructible pieces; an explosion may fracture 200
  pieces in one tick; the flagship world has millions of destructible instances, nearly all
  dormant and costing nothing until hit.
- **Streaming and persistence**: destruction state survives cell unload/reload and save games,
  and stays bounded in memory and bandwidth.

**In scope**

- Cook-time fracture (Voronoi, clustered Voronoi, slicing, glass radial patterns) producing hierarchical chunk sets.
- Support graphs for buildings and structures (chunk adjacency, anchors to ground, bond strengths) with partial collapse.
- Damage model per destructible: accumulated damage per chunk, thresholds, damage types (ballistic, explosive, impact, fire), radial and directional propagation.
- Runtime fracture: converting a dormant static instance into active chunks, swapping render meshes, creating physics bodies or compounds.
- Debris lifecycle: pooling, sleep, freeze, fade/despawn, budgets, LOD for far debris.
- Networked destruction: server-authoritative event log, deterministic client replay of gameplay-relevant state, late-join and streaming catch-up.
- Deformable vehicle bodies: vertex-cage deformation from impacts, detachable parts (doors, bumpers, wheels), glass.
- Events and hooks for VFX, audio and gameplay. Navigation and AI cover react to physics `GeometryChanged`, not to destruction.
- Persistence of destruction state per cell for single-player saves and persistent online worlds.

**Out of scope (owned elsewhere)**

- Rigid-body simulation of chunks and debris: [physics](physics.md).
- Rendering the swapped meshes, clusters and decals: [geometry](../rendering/geometry.md), [vfx](../rendering/vfx.md) (dust, sparks, decals).
- Navmesh rebuild: [navigation](../game-ai/navigation.md) reacts to physics `GeometryChanged` events.
- Weapon damage values and game rules for what may be destroyed: [gameplay-framework](../gameplay/gameplay-framework.md).
- Transport of the log: [replication](../networking/replication.md) (we define the content, it sends it).
- Fluid, smoke and fire simulation visuals: [vfx](../rendering/vfx.md).
- Terrain deformation (craters in heightfields): not in v1/v2 scope; see Risks ("Proposed").

## What to build

1. **Fracture processor** (`euc_destruction_cook`): asset-pipeline `Processor` that takes a source mesh plus a `FractureRecipe` and produces a `FractureAsset`: chunk meshes (interior faces with interior material), per-chunk convex colliders, hierarchy levels (L0 intact → L1 large pieces → L2 small pieces), deterministic from seed.
2. **Fracture patterns**: uniform Voronoi, clustered Voronoi (impact-biased), planar slicing (planks, beams), radial glass, brick/masonry pattern from a layout grid; patterns authored as data.
3. **Support graph builder**: computes chunk adjacency (shared face area), anchor chunks (touching ground or a parent structure), bond strengths from area × material strength; for buildings, supports multi-instance assemblies (floor slabs, columns, walls placed as separate assets) joined by authored or auto-detected bonds.
4. **`DestructibleComponent`**: per instance, references the `FractureAsset`, holds sparse runtime state (damage per touched chunk, broken bond bitset, active chunk list); zero cost while dormant beyond a 16-byte header.
5. **Damage intake**: consumes `DamageEvent`s (from gameplay weapons, explosions, physics `Impact` events above material thresholds, vehicles), applies falloff and type multipliers, accumulates per chunk.
6. **Fracture execution**: when thresholds are exceeded, breaks bonds, spawns chunk bodies from a pool (or swaps a static compound for a reduced compound), hands render swap to the `FractureRenderSink` trait, emits events.
7. **Structural solver**: on bond changes, runs connectivity (union-find) to find islands no longer connected to an anchor, then a stress pass (simplified load path: per-island mass over remaining bond capacity) to decide progressive collapse over several ticks.
8. **Debris manager**: pools of chunk bodies by size class; lifecycle (active → sleep → frozen static → static merge or fade/despawn); per-region budgets and priority (gameplay-relevant pieces never despawn while relevant).
9. **Gameplay relevance classification**: each chunk is `Relevant` (affects cover/line of sight/navigation; replicated, deterministic) or `Cosmetic` (small debris; client-local, may differ).
10. **`DestructionLog`**: append-only, server-authoritative per-cell log of fracture events (`tick`, instance, broken bonds, removed relevant chunks, seed); compacted into a per-cell state bitset after N ticks.
11. **Client replay**: applies log entries at their ticks, regenerating identical relevant results from (asset, seed, event) and simulating cosmetic debris locally.
12. **Rewind integration**: relevant chunk colliders are flagged `hit_relevant`, so physics' `RewindBuffer` keeps each removed chunk for the rewind window and lag-compensated queries treat a wall as present if it existed at the shooter's view time.
13. **Persistence**: per-cell destruction state (compacted bitsets) saved with world state; reload restores broken state without re-simulating.
14. **Vehicle deformation**: vertex-cage (lattice) deformation of vehicle body meshes from impact point/impulse, with plastic limit, per-panel health, detachable parts as separate bodies, glass panels as fracture assets; deformation offsets replicated compactly.
15. **Event outputs**: `DestructionEvent` (fractured, collapsed, part detached, debris settled) consumed by VFX (dust, sparks), audio (material-based break sounds), gameplay (score, mission triggers). AI cover and navigation see the change as physics `GeometryChanged`.
16. **Scalability tiers**: chunk depth, debris counts, cosmetic sub-fracture, debris lifetime per Low/Medium/High/Ultra; server always runs relevant-only.
17. **Editor tools**: fracture preview and recipe editor, support graph visualiser (bonds coloured by strength, anchors), "shoot here" PIE test, collapse simulation preview, per-cell destruction budget report.
18. **Agent surface**, test scenes and benchmarks.

## How it works

### Asset model

A `FractureAsset` is a hierarchy of chunks cooked from one source mesh:

```text
Level 0: intact mesh (render: normal virtualised mesh; physics: static compound or single convex set)
Level 1: 8-40 large chunks       (Voronoi cells; each with convex collider, interior faces)
Level 2: 4-12 sub-chunks per L1  (cosmetic or relevant per recipe)
Support graph over L1 chunks:  nodes = chunks, edges = bonds {area, strength}, anchors = ground contacts

   [A]==[B]==[C]          A,C anchored to ground (#)
    ||   ||   ||          '==' / '||' bonds with strength
   [D]==[E]==[F]          remove E -> B still supported via A,C ; remove B and E -> nothing hangs
    #         #
```

Buildings are **assemblies**: many fracture assets (walls, slabs, columns) placed as a level
instance, bonded by an assembly-level support graph cooked from contact detection between
instance bounds plus authored overrides. Each assembly's graph is a few hundred to a few
thousand nodes, so connectivity checks stay cheap.

### Dormant to active

Every destructible starts **dormant**: it is an ordinary static mesh and static collider (part
of its cell's `StaticColliderBatch` in [physics](physics.md)), and the `DestructibleComponent`
holds only `{asset, state_index: Option<u32>}`. On the first damage that exceeds the
`activation_threshold`, the instance is **activated**: runtime state is allocated from a pool,
the static collider is replaced by a compound of L1 chunk colliders (still static, so no solver
cost), and the render instance is swapped to the chunk meshes through `FractureRenderSink`.
Only chunks that actually detach become dynamic bodies.

### Damage and fracture flow

```mermaid
flowchart LR
    G[Gameplay weapons / explosions] --> DE[DamageEvent]
    P[Physics Impact events<br/>above material threshold] --> DE
    V[Vehicles impacts] --> DE
    DE --> S{Server or<br/>single-player?}
    S -->|authoritative| A[Accumulate damage per chunk<br/>falloff, type multipliers]
    A --> B[Break bonds over threshold]
    B --> C[Connectivity: union-find to anchors]
    C --> D[Stress pass over N ticks<br/>progressive collapse]
    D --> L[Append DestructionLog entry<br/>tick, instance, bonds, seed]
    L --> X[Execute: detach chunks, spawn bodies,<br/>render swap, GeometryChanged, events]
    S -->|client| R[Replay log entries at their ticks]
    R --> X
```

- **Accumulation**: damage is applied to chunks within the event's radius using the chunk's
  cooked bounding sphere; ballistic damage hits the chunk under the ray only (the ray hit
  `feature` index from physics maps to a chunk), explosive damage uses inverse-square falloff
  occluded by a single physics ray to the chunk centre (so walls shield).
- **Bond breaking**: each bond has `strength`; a chunk's damage above its `toughness` transfers
  to its bonds proportional to area; bonds exceeding strength break.
- **Connectivity**: after bond changes, union-find over the assembly's remaining bonds finds
  islands with no anchor. Unsupported islands larger than `collapse_min_mass` enter the
  **stress pass**: each tick, compute per-bond load from the island's mass distribution
  (simplified: island mass × g distributed across the bonds connecting it to supported
  chunks, cantilever factor from horizontal distance); overloaded bonds break next tick, which
  produces the characteristic progressive collapse over 0.2–2 s instead of an instant drop.
  Islands with no remaining bond to supported structure become dynamic bodies.
- **Execution** happens in a fixed `DestructionSet::Execute` system after the physics step's
  event processing, in log order, so the server and clients apply identical sequences.

### Determinism and networking

Destruction is split into two classes:

| Class | Examples | Authority | Network | Rewind |
|---|---|---|---|---|
| Relevant | Wall chunks larger than 0.5 m, doors, cover objects, floor slabs | Server | `DestructionLog` (reliable, ordered) | Removal tick recorded |
| Cosmetic | Small debris, glass shards, L2 sub-chunks marked cosmetic | Each client locally | None (seed only) | Not used for hits |

The server decides *what breaks*; clients reproduce it from the log entry. Because the fracture
asset and support graph are cooked deterministically and the runtime break decision is recorded
(broken bond IDs, not just the damage), clients do not need to reproduce the damage maths
exactly: they apply the recorded bond breaks and then run connectivity, which is a pure function
of the graph and the broken set. The stress pass result is also logged (bonds broken per tick)
so collapse timing matches across machines.

Relevant chunks that become dynamic are replicated as ordinary physics entities by
[replication](../networking/replication.md) until they sleep, then frozen and logged with their
rest pose (`ChunkSettled`), after which they cost no bandwidth. Cosmetic debris uses the logged
seed for initial impulses and is never sent.

Late joiners and clients streaming a cell in receive the cell's compacted state (bitset of
removed relevant chunks per instance plus settled poses), not the log history.

### Rewind for hit registration

Relevant chunk colliders are flagged `hit_relevant`. When destruction removes or detaches one,
the [physics](physics.md) `RewindBuffer` keeps its shape, pose and removal tick for the rewind
window (≤ 250 ms), so `RewindBuffer::view_at` still sees the wall at earlier view times. The list
is tiny (tens of entries). This crate keeps no rewind state of its own.

### Debris lifecycle

```text
spawned (dynamic, pooled body) -> sleeping (physics sleep) -> frozen (static, no solver cost)
   -> Relevant: settled pose logged, stays as static collider until cell unload
   -> Cosmetic: fade after lifetime (default 20 s, tier-dependent) -> body returned to pool
budget breach: oldest cosmetic first, then far cosmetic, never relevant pieces in a live match
```

Per-region debris budgets (`destruction.max_active_debris`, default 1,500 client / 600 server
relevant-only) feed physics' debris storm limit, by count. On a client, when physics' step time is over target for
3 ticks, the debris manager also freezes cosmetic pieces, sleeping ones first (`DebrisLod`). Relevant
pieces and servers never freeze by time.

### Vehicle deformation

Each vehicle body mesh has a cooked low-resolution **deformation cage** (lattice of 64–256 control
points). Impacts from [vehicles](vehicles.md) (`DamageEvent` with impact point and impulse vector)
displace cage points within a radius with a plastic limit per panel; the render mesh is deformed
on the GPU from cage offsets (geometry's deforming-mesh path), and the physics hull is updated
only for large deformations (re-cooked convex from cage, at most once per second per vehicle).
Cage offsets are quantised (`i8` per axis per point, with per-vehicle scale) and replicated as a
sparse delta; detached parts become separate debris bodies and are logged like relevant chunks.

### Memory

Dormant instances cost the 16-byte component only. Active instance state: ~64 B + 1 bit per
bond + 4 B per touched chunk. Fracture assets stream with their cell (chunk meshes are geometry
pages like any other mesh). Budget: 128 MB client for active destruction state and debris pools,
64 MB server.

## Public API sketch

```rust
// ---------- Assets ----------
/// Cooked, deterministic fracture of one mesh.
pub struct FractureAsset {
    pub source: AssetId,
    pub seed: u64,
    pub levels: SmallVec<[FractureLevel; 3]>,
    pub support: SupportGraph,
    pub material: DestructionMaterialId,
    pub activation_threshold: f32,          // damage units before dormant -> active
}

pub struct FractureLevel { pub chunks: Vec<ChunkDesc> }

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct ChunkId(u32);                     // level-local index packed with level

pub struct ChunkDesc {
    pub id: ChunkId,
    pub parent: Option<ChunkId>,
    pub collider: AssetRef<CookedShape>,     // convex hull from physics cook
    pub render_cluster_range: (u32, u32),    // into the fractured geometry asset
    pub mass_kg: f32,
    pub bounds_center: Vec3, pub bounds_radius: f32,
    pub relevance: Relevance,                // Relevant or Cosmetic
    pub toughness: f32,
}

/// Bond graph over chunks (asset-level) or over instances (assembly-level).
pub struct SupportGraph {
    pub nodes: Vec<SupportNode>,             // chunk or instance, mass, anchored flag
    pub bonds: Vec<Bond>,                    // (a, b, area_m2, strength)
}
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct BondId(u32);

#[derive(Reflect, Clone)]
pub struct FractureRecipe {
    pub pattern: FracturePattern,            // Voronoi{cells}, Clustered{cells, bias}, Slice{planes}, Radial{rings, spokes}, Masonry{grid}
    pub levels: u8,
    pub interior_material: AssetRef<Material>,
    pub cosmetic_below_m: f32,               // chunks smaller than this are Cosmetic
    pub seed: u64,
}

// ---------- Components ----------
/// Dormant cost: this header only.
#[derive(Component, Reflect, Clone)]
pub struct DestructibleComponent {
    pub asset: AssetRef<FractureAsset>,
    pub assembly: Option<AssemblyId>,
    pub health_scale: f32,
    #[reflect(skip)] pub(crate) state: Option<ActiveStateIndex>,
}

#[derive(Component, Reflect, Clone)]
pub struct DeformableBody {
    pub cage: AssetRef<DeformCage>,
    pub plastic_limit_m: f32,
    pub panels: SmallVec<[PanelDesc; 12]>,   // health, detach threshold, attached part entity
}

// ---------- Damage ----------
#[derive(Clone, Debug, Reflect)]
pub struct DamageEvent {
    pub target: DamageTarget,                // Entity, or Area { center: WorldPos, radius: f32 }
    pub kind: DamageKind,                    // Ballistic, Explosive, Impact, Fire, Melee
    pub amount: f32,
    pub point: WorldPos,
    pub direction: Vec3,
    pub hit_feature: Option<u32>,            // physics RayHit.feature for ballistic hits
    pub instigator: Option<Entity>,
    pub tick: u64,
}
impl Event for DamageEvent {}

// ---------- Outputs ----------
#[derive(Clone, Debug)]
pub enum DestructionEvent {
    Activated { entity: Entity },
    Fractured { entity: Entity, chunks: SmallVec<[ChunkId; 16]>, point: WorldPos, material: DestructionMaterialId },
    Collapsed { assembly: AssemblyId, mass_kg: f32, bounds_min: WorldPos, bounds_max: WorldPos },
    PartDetached { entity: Entity, part: Entity },
    ChunkSettled { entity: Entity, chunk: ChunkId, pose: (WorldPos, Quat) },
    Deformed { entity: Entity, panel: u8, severity: f32 },
}
impl Event for DestructionEvent {}

// ---------- Networking ----------
/// Server-authoritative, append-only per cell; compacted to `CellDestructionState`.
pub struct DestructionLog { /* per-cell ring of entries + compaction cursor */ }

#[derive(Clone, Debug, PartialEq, Reflect)]
pub struct DestructionLogEntry {
    pub tick: u64,
    pub instance: NetInstanceKey,            // stable id: (CellId, placed-instance index) or replicated Entity
    pub broken_bonds: SmallVec<[BondId; 16]>,
    pub removed_relevant: SmallVec<[ChunkId; 16]>,
    pub cosmetic_seed: u32,
}

impl DestructionLog {
    pub fn append(&mut self, cell: CellId, entry: DestructionLogEntry);
    pub fn entries_since(&self, cell: CellId, tick: u64) -> impl Iterator<Item = &DestructionLogEntry>;
    pub fn compact(&mut self, cell: CellId, before_tick: u64) -> CellDestructionState;
}

/// Compact snapshot for late join, streaming and saves.
#[derive(Clone, Reflect)]
pub struct CellDestructionState { pub cell: CellId, pub instances: Vec<(NetInstanceKey, BitVec, Vec<SettledChunk>)> }

pub fn apply_log_entry(world: &mut World, entry: &DestructionLogEntry) -> Result<(), DestructionError>;
pub fn apply_cell_state(world: &mut World, state: &CellDestructionState) -> Result<(), DestructionError>;

// ---------- Render handoff (implemented by rendering under `client`) ----------
/// Defined here so destruction compiles without the renderer; geometry implements it.
pub trait FractureRenderSink: Send + Sync + 'static {
    fn activate(&self, entity: Entity, asset: &FractureAsset);
    fn hide_chunks(&self, entity: Entity, chunks: &[ChunkId]);
    fn spawn_chunk_instance(&self, chunk_entity: Entity, asset: &FractureAsset, chunk: ChunkId);
    fn set_cage_offsets(&self, entity: Entity, offsets: &[[i8; 3]], scale: f32);
}

// ---------- Plugin, settings, errors ----------
pub struct DestructionPlugin { pub mode: DestructionMode }  // Authoritative, Replica, SinglePlayer
impl EnginePlugin for DestructionPlugin { /* systems in DestructionSet, cvars, agent surface */ }

#[derive(thiserror::Error, Debug)]
pub enum DestructionError {
    #[error("log entry references unknown instance {0:?}")] UnknownInstance(NetInstanceKey),
    #[error("bond {0:?} out of range for asset")] BadBond(BondId),
    #[error("fracture asset {0:?} not resident")] NotResident(AssetId),
    #[error("cell state schema mismatch")] StateMismatch,
}
```

## Data formats and schemas

- **`FractureRecipe`** (RON, sidecar to the source mesh or set in the editor): pattern, levels, interior material, cosmetic size cutoff, seed.
- **`FractureAsset` (cooked, `.mfrac`)**: header `{magic "MFRC", version u16, source AssetId, recipe_hash, seed}`; chunk table (SoA: parent, mass, bounds, toughness, relevance, collider ref, cluster range); support graph (node table, bond table `{a u16, b u16, area f16, strength f16}`); references to the fractured geometry asset (cluster mesh cooked by [geometry](../rendering/geometry.md)'s processor) and chunk colliders (cooked by [physics](physics.md)). Deterministic: same source + recipe + seed gives the same `ContentHash`.
- **Assembly graph (cooked per level instance)**: instance nodes, inter-instance bonds, anchors; stored with the level instance in [world-partition](../world/world-partition.md) data.
- **`DestructionMaterial` table** (RON): `{name, toughness, bond_strength_per_m2, density, damage_multipliers{ballistic, explosive, impact, fire}, break_sound_event, break_vfx}` (sound and VFX referenced by `AssetId`, so this crate stays free of audio and VFX dependencies).
- **`DeformCage`** (cooked): lattice points in the body mesh's local space, skinning weights from mesh vertices to cage points (≤ 4 per vertex), panel assignment.
- **Network messages** (content defined here, sent by [replication](../networking/replication.md) on a reliable ordered channel per cell):
  - `DestructionLogEntry` (above): about 12 B header plus 2 B per bond and 2 B per chunk, bit-packed.
  - `ChunkSettled { instance, chunk, pose }`: pose quantised with `WorldPos` delta plus `QuantizedQuat`, 14 B.
  - `CellDestructionState`: per-instance bitsets, zstd-compressed, sent on cell relevancy gain and late join.
  - `DeformDelta { entity, panel, cage point indices, i8x3 offsets }`: sparse.
- **Save data**: `CellDestructionState` per cell inside the single-player `SaveGame` and in persistent-world storage via [online-services](../networking/online-services.md) (through gameplay's save system; no direct dependency).
- **CVars owned**: `destruction.max_active_debris` (1500 client / 600 server), `destruction.cosmetic_lifetime_s` (20), `destruction.collapse_min_mass_kg` (200), `destruction.stress_ticks_max` (120), `destruction.log_compact_ticks` (600), `destruction.quality` (Low/Medium/High/Ultra: L2 depth, cosmetic count), `destruction.debug_draw`.

## Integration points

| Module | Destruction consumes | Destruction provides |
|---|---|---|
| [physics](physics.md) | `PhysicsWorld` bulk body create/destroy, compound edit, `insert_static_batch`/`remove_static_batch`, `CollisionEvent::Impact`, `RayHit.feature`, `ColliderHandle`, `GeometryChanged` (we trigger it via collider changes), `RewindBuffer` retention of removed `hit_relevant` chunks | Debris LOD requests when physics is over budget |
| [asset-pipeline](../assets/asset-pipeline.md) | `Processor`, `CookTarget`, `DerivedDataCache` | Fracture and support-graph processors (`euc_destruction_cook`) |
| [io-streaming](../assets/io-streaming.md), [asset-database](../assets/asset-database.md) | `StreamHandle<T>`, `AssetRef<T>`, `AssetId` | — |
| [geometry](../rendering/geometry.md) | Implements `FractureRenderSink` under the `client` feature; the `MeshletProcessor` builds chunk cluster meshes | `FractureAsset` chunk ranges and cage data |
| [vehicles](vehicles.md) | `DamageEvent`s from vehicle impacts | `DeformableBody`, `PartDetached`/`Deformed` events (vehicles updates aero and damage) |
| [navigation](../game-ai/navigation.md), [behavior](../game-ai/behavior.md) | — | No edge: physics `GeometryChanged` events (raised by our collider changes) carry the bounds for tile rebuild and cover invalidation |
| [vfx](../rendering/vfx.md), [audio-engine](../audio/audio-engine.md) | — | `DestructionEvent` with `DestructionMaterialId`; material table names sound/VFX assets (`SpawnVfx` and sound events are raised by a small client-side bridge system in gameplay) |
| [gameplay-framework](../gameplay/gameplay-framework.md) | `DamageEvent`s from weapons and explosions; save/load hooks | `DestructionEvent`s, `CellDestructionState` for `SaveGame` |
| [replication](../networking/replication.md) | No crate edge: replication is a peer that depends on world-partition, not on us | Log content types are `Reflect` with replication hints; a gameplay-level adapter registers them as replicated event streams (see interface request) |
| [prediction-lag-compensation](../networking/prediction-lag-compensation.md), [anti-cheat](../networking/anti-cheat.md) | — | Nothing direct: removed relevant chunks reach rewound line-of-sight and hit checks through physics `RewindBuffer::view_at` |
| [world-partition](../world/world-partition.md) | Cell load/unload events, `CellId`, `LevelInstance` (assembly placement) | Compacted per-cell state restored on load |
| [diagnostics](../core/diagnostics.md), [reflection](../core/reflection.md), [ecs](../core/ecs.md), [memory](../core/memory.md), [kernel](../core/runtime-kernel.md), [math](../core/math.md) | `Metrics`, `DebugDraw`, `CVar<T>`, `Events<T>`, `Pool<T>`, `Scope`, `Rng` | `euc.destruction.*` spans and metrics |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `destruction.*` commands |
| [verification](../ai-tooling/verification.md) | `GoldenStore` | Determinism scenes, late-join tests |

**Interface requests**

- **World-partition dependency** (accepted): per-cell logs, persistence and assembly placement need
  `CellId`, cell load events and `LevelInstance` from [world-partition](../world/world-partition.md)
  (an L3 peer). Both specs list the edge destruction → world-partition (README §7.1 rule 2), and
  world-partition does not depend on destruction, so there is no cycle.
- **Geometry edge inverted**: resolved. `euc_destruction` defines `FractureRenderSink` and
  `euc_geometry` implements it under `client`, so the edge is geometry → destruction (geometry
  lists it, and this spec has geometry in Used by only).
- **Replication registration**: [replication](../networking/replication.md) should support
  reliable, ordered, per-cell **event streams** with relevancy by `CellId` (not only component
  replication), so `DestructionLogEntry` and `CellDestructionState` can ride on it without
  destruction depending on replication.
- **Physics compound edit**: resolved. Physics has `replace_static_with_compound` and
  `detach_children`, built with their many-at-once forms and freezing by count in PHYS-13a (review).
  A frozen body is static there, not kinematic: a kinematic one would keep its region stepping and be
  copied over region edges.

## Performance budgets

Reference machine: console baseline. Benches in `euc_destruction/benches`, run as CI perf gates.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Dormant destructible cost per tick | 0 | 0 | No systems touch dormant instances (query filter test) |
| Activation (dormant → active, 40 chunks) | ≤ 40 µs | 100 µs | `bench_activate` |
| Explosion fracturing 200 chunks in one tick (server, relevant only) | ≤ 0.5 ms | 1.0 ms | `bench_explosion_200` |
| Same, client including cosmetic debris spawn | ≤ 1.0 ms | 2.0 ms | `bench_explosion_200_client` |
| Connectivity after bond change, 2,000-node assembly | ≤ 50 µs | 120 µs | `bench_connectivity_2k` |
| Stress pass per collapsing island per tick | ≤ 30 µs | 80 µs | `bench_stress` |
| Steady-state destruction systems, flagship city (no active events) | ≤ 0.05 ms | 0.1 ms | `euc.destruction.tick` span |
| Debris active on client | ≤ 1,500 | 2,500 (physics debris LOD engages) | `destruction.active_debris` gauge |
| Log bandwidth per client, 150-participant heavy-combat peak | ≤ 2 KB/s | 4 KB/s | net stats, 150-bot soak |
| Late-join catch-up: reconstruct all destruction from compacted state and log (a P6 co-op activity) | ≤ 100 ms | 200 ms (roadmap P6 target) | `late_join_reconstruct` test |
| Cell stream-in with 500 damaged instances | ≤ 0.3 ms main-thread | 1 ms | `bench_cell_state_apply` |
| Vehicle deformation per impact (256-point cage) | ≤ 20 µs | 50 µs | `bench_deform` |
| Memory (active state + pools), client | ≤ 128 MB | 160 MB | `MemTag::Destruction` |
| Steady-state allocation | 0 | 0 | allocation-counting allocator |

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `voronator` / `delaunator` (MIT/ISC) | latest stable (verify at implementation time) | 1 | Voronoi/Delaunay for 2D glass patterns and as a reference for 3D cell generation | 2D only (`voronator`); no mesh clipping | Write in-house 3D Voronoi cell clipping against the source mesh (half-space clipping per cell, BSP-assisted) in `euc_destruction_cook`; keep these as test oracles |
| NVIDIA Blast (BSD-3, C++) | latest | Reference | Design reference: support graphs, bond health, stress solver, chunk hierarchies | C++ SDK; not maintained for our use; FFI unwanted | Port the concepts (support graph, stress solver) in-house |
| `parry3d` convex hull / `quickhull` crates | latest stable | 0 | Convex hulls for chunk colliders at cook time (through physics' cook processors) | Cook-time only | Keep; physics owns the cook processors |
| `meshopt` (MIT) | latest stable | 0 | Simplifying chunk meshes and interior faces | — | Keep |
| `bitvec` (MIT) | latest stable | 0 | Broken-bond and removed-chunk bitsets | — | Keep |
| Houdini RBD fracture tools (commercial) | — | Optional DCC | Artists may author fractures in a DCC tool and import them as pre-fractured meshes with chunk naming conventions | Licence cost; not runtime | The importer accepts DCC-fractured meshes, so teams can choose either path |

There is no mature Rust destruction library. Runtime destruction, the networking model and the
cook-time fracture tools are built in-house from v1. Open source supplies geometric building
blocks and test oracles.

## Everything needed to be fully operational

- **Cook pipeline**: fracture and assembly processors registered; deterministic cook check in CI; fractured assets stream with their cells.
- **Content**: a destruction material table with at least 20 materials (glass, plaster, brick, concrete, reinforced concrete, wood, sheet metal, drywall, etc.), and a starter kit of destructible props (windows, doors, crates, barrels, fences, lamp posts, cover walls), one destructible building assembly for set pieces and a vehicle cage template for each vehicle class.
- **Editor tools**: fracture recipe editor with live preview, support-graph visualiser (bonds coloured by strength, anchors highlighted, weak links listed), a "shoot here / explode here" PIE tool, collapse preview with time scrubbing, and a per-cell destruction budget report. These are editor-shell (studio) panels built on our agent surface.
- **Physics readiness**: compound edit API, bulk body pool, `GeometryChanged` events and debris LOD hook in [physics](physics.md).
- **Render readiness**: `FractureRenderSink` implemented by [geometry](../rendering/geometry.md); interior material support in [materials-shaders](../rendering/materials-shaders.md); deforming-mesh path for cages.
- **Networking readiness**: per-cell reliable event streams in [replication](../networking/replication.md) (interface request above); late-join path.
- **Test scenes**: shooting gallery (every material), explosion field (200 chunks per blast), building assembly collapse, a cover arena with 150 bots, a city block soak, and a vehicle crash track.
- **Docs**: rustdoc with examples; `AGENT.md` with the invariants; a designer guide to authoring destructibles (recipes, budgets, relevance rules).

### Definition of done (v1, P5)

- [ ] Items 1–9, 13 and 15–18 of "What to build" are implemented. Single-player runs authoritative mode only.
- [ ] P5 ships destructible props and cover plus at least one scripted structural collapse set piece, within budgets.
- [ ] Navigation rebuilds tiles from `GeometryChanged` after destruction (roadmap P5 navigation goal).
- [ ] Destruction state persists through cell unload/reload and save/load.
- [ ] Deterministic cook test and connectivity property tests pass.
- [ ] Agent surface registered with contract tests.

v2 (P6) adds the networked `DestructionLog`, client replay, late-join catch-up within 200 ms,
`hit_relevant` chunks for lag compensation, vehicle deformation and its replication, and the
cover arena at 150 participants. v3 (P7) adds persistent destruction in online shards (logs handed
across shard boundaries), city-scale soak budgets and the proposed terrain craters if approved.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Damage falloff, bond breaking, union-find connectivity, anchor detection, debris lifecycle transitions, log append and compaction | All listed behaviours covered; ≥ 90% line coverage on graph and log modules |
| Property | Random bond removals on random graphs: connectivity matches a BFS oracle; removing bonds never re-anchors an island | 10k graphs per PR, 1M nightly; zero mismatches |
| Property | Applying log entries in order on a fresh replica yields the same relevant-chunk state as the server | Zero divergence across 10k random combat scripts |
| Determinism (cook) | Fracture the same source, recipe and seed on 3 machines | Identical `ContentHash` |
| Determinism (runtime) | Server and 4 replica clients, scripted 10-minute firefight, compare relevant state hash every tick | Bit-identical relevant state; cosmetic state may differ |
| Late join | Join at random times during a 30-minute 150-bot session | Reconstructed state equals server state; ≤ 200 ms |
| Rewind | Shots at walls destroyed within the window, at random view times | Verdicts match the analytic answer at view time 100% of the time |
| Persistence | Destroy, unload the cell, reload; save and load | Identical relevant state and settled poses (≤ 1 mm) |
| Golden | Collapse of the standard building assembly (removed-bond sequence per tick) | Matches approved golden; changes need human approval |
| Perf | Bench table | Hard limits block merge; > 5% regression blocks unless approved |
| Soak | 1-hour city block destruction soak plus a 150-bot session soak | No memory growth > 1%; debris budget never exceeded beyond the hard limit; log bandwidth ≤ hard limit |
| Fuzz | `FractureAsset`, `DestructionLogEntry`, `CellDestructionState` deserialisation; malformed log entries from the network | 1 CPU-hour nightly; zero crashes; malformed entries rejected with `DestructionError` |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton** with all public types; compile-only.
2. **Support graph and connectivity** as a pure library (no ECS). Gate: property tests against the BFS oracle.
3. **Fracture processor**: Voronoi cell clipping, interior faces, chunk colliders, determinism. Gate: deterministic cook test, fuzz, visual golden of the standard fractures.
4. **Pattern library** (clustered, slicing, radial glass, masonry). Gate: per-pattern goldens.
5. **Dormant/active runtime**: `DestructibleComponent`, activation, compound swap, `FractureRenderSink` stub. Gate: activation bench, dormant zero-cost test.
6. **Damage intake and bond breaking**. Gate: unit tests, shooting gallery scene.
7. **Stress pass and progressive collapse**. Gate: collapse golden, perf.
8. **Debris manager** with physics debris LOD. Gate: explosion bench, soak.
9. **Events and persistence**. Gate: persistence tests; the navigation writer confirms `GeometryChanged` is enough.
10. **Editor tools** (separate editor-crate tasks).
11. **v2 networking**: log, compaction, client replay, late join. Gate: runtime determinism and late-join tests.
12. **v2 rewind integration** with the netcode writer. Gate: rewind tests.
13. **Vehicle deformation** with the vehicles writer. Gate: deformation bench, replication size test.

### Context to give agents

- This doc; physics API (compound edit, queries, events, budgets); geometry's `FractureRenderSink` implementation notes; world-partition cell lifecycle; for networking tasks, the replication event-stream contract and netcode's rewind section.

### Invariants to put in every prompt

1. Dormant destructibles cost zero per tick.
2. The server decides what breaks. Clients apply logged bond breaks; they never decide relevant breaks themselves in networked modes.
3. Relevant state is a pure function of (cooked assets, ordered log). Cosmetic state may differ between machines and never affects gameplay.
4. Cooking is deterministic: the same inputs and seed give the same `ContentHash`.
5. Relevant pieces are never despawned for budget reasons during a live match.
6. No allocation in per-tick paths; debris comes from pools.
7. Network input (log entries) is validated: unknown instances, bonds and chunks are rejected, never panicked on.

### Known traps for agents

- Using float damage maths on clients to "re-derive" breaks instead of applying the logged bonds. Floats drift and replicas diverge.
- Iterating hash maps when applying events. Order must be log order.
- Making every chunk a dynamic body at activation. It kills the physics budget; only detached islands become dynamic.
- Treating cosmetic debris as cover in AI or hit logic.
- Fixing a collapse that looks wrong by tuning the golden scene's bond strengths instead of the stress model.

### Human review required

- Relevance classification rules, the log wire format, the stress model, defaults in the destruction material table, and any relaxation of budgets or determinism gates.

## Agent surface

Registered under `destruction.`. Mutating commands need `world.write` and are audited.
`destruction.simulate_collapse` and `destruction.replay_check` need `session.manage`;
`destruction.fracture_preview` needs `session.manage` and `capture`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `destruction.stats` | `{world}` | `{dormant, active, active_debris, log_entries, memory_bytes, tick_ms_p99}` | None |
| `destruction.inspect` | `{world, entity}` | `{asset, state: {broken_bonds, removed_chunks, damage_per_chunk}}` | None |
| `destruction.apply_damage` | `{world, point: WorldPos, radius, kind, amount}` | `{fractured: [entity], log_entries: [..]}` | Applies a `DamageEvent` |
| `destruction.support_graph` | `{world, entity_or_assembly}` | Graph JSON `{nodes, bonds, anchors}` | None |
| `destruction.simulate_collapse` | `{world, assembly, remove_bonds: [BondId], ticks}` | `{bonds_broken_per_tick, final_islands}` | Runs in a headless copy (no live change) |
| `destruction.fracture_preview` | `{source_mesh: AssetId, recipe}` | `{chunk_count, sizes, preview_capture_id}` | Cooks into the session DDC only |
| `destruction.log` | `{world, cell, since_tick}` | `[DestructionLogEntry]` | None |
| `destruction.replay_check` | `{log_capture_id}` | `{identical: bool, first_divergence?}` | Replays on a fresh headless replica |
| `destruction.reset_cell` | `{world, cell}` | `{ok}` | Restores the cell to intact (editor and tests only) |
| `destruction.invariants` | — | The invariants above | None |

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P5 | Cook-time fracture and patterns, support graphs, dormant/active runtime, damage, progressive collapse, debris pooling, persistence, events, editor tools | P6 needs networked destruction, late join and rewind |
| v2 | P6 | `DestructionLog` with replay, compaction and late join, `hit_relevant` chunks for rewind, relevance classes enforced, vehicle deformation and its replication, cover arena at 150 participants | P7 persistent online shards need logs to cross shard boundaries; city-scale soak misses budgets |
| v3 | P7 | Persistent destruction in server-meshed worlds (log handoff with `ShardHandoff`), GPU cosmetic debris (non-authoritative), learned fracture-pattern generation for agent-authored assets, optional runtime fracture for unique hero moments | — (10-year target) |

10-year notes: agents will mass-produce destructible props. The cook pipeline must check
destructible budgets automatically (chunk counts, bond counts, relevant-chunk caps per cell).
`destruction.simulate_collapse` lets an agent validate a building's collapse behaviour
headlessly before a human looks at it.

## Risks and open questions

- **Bandwidth spikes in big fights.** Mitigation: per-client relevancy by cell, bit-packed entries, compaction, and a budget metric with an alert.
- **Collapse realism vs cost.** The simplified stress model can look wrong for unusual structures. Mitigation: designer overrides on bonds, collapse goldens, and a reduced-coordinate physics option later.
- **Server-meshing handoff of logs** (v3). This is an open design point to settle with the replication writer.
- **Interaction with navigation latency.** A tile rebuild after a collapse may lag by several ticks. Mitigation: navigation keeps agents on their old corridors until the tile is repaired, and rebuilds from `GeometryChanged` in a distance-prioritised queue (see [navigation](../game-ai/navigation.md)).
- **Layer edge to world-partition**: resolved. Both specs list it (interface request above).
- **Proposed: terrain deformation (craters, ruts).** No module owns runtime heightfield modification. It would touch [terrain-foliage](../world/terrain-foliage.md), [physics](physics.md) heightfield colliders and [navigation](../game-ai/navigation.md). Suggest it becomes a terrain-foliage scope item rather than a new module. This needs a decision in the integration pass.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| DEST-D1 | Pre-fracture at cook time; no general runtime fracture in v1/v2 | Deterministic, cheap and art-directable | Runtime Voronoi fracture (costly, hard to network) |
| DEST-D2 | Dormant instances are ordinary statics plus a 16-byte header | Millions of destructibles at zero tick cost | Always-active destructibles |
| DEST-D3 | Support graph with union-find connectivity plus a simplified multi-tick stress pass | Plausible progressive collapse at low cost | Full FEM (too costly); connectivity only (instant, unconvincing drops) |
| DEST-D4 | Relevant/cosmetic split; only relevant state is authoritative and replicated | Competitive integrity with bounded bandwidth | Replicate all debris (bandwidth); all client-side (cheating, desync) |
| DEST-D5 | The log records broken bonds, not damage | Replicas apply exact decisions; no float drift | Re-deriving breaks from replicated damage |
| DEST-D6 | Destruction defines `FractureRenderSink`; geometry implements it | Server builds compile without the renderer | Destruction depending on `euc_geometry` |
| DEST-D7 | Navigation invalidation goes through physics `GeometryChanged` | No peer edge between destruction and navigation | Destruction calling navigation directly |
| DEST-D8 | Vehicle deformation through low-resolution cages | Cheap GPU deformation and small replication deltas | Per-vertex deformation (bandwidth, cost) |
