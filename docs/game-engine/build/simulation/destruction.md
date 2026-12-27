# Destruction build spec (`euc_destruction`)

| | |
|---|---|
| Module spec | [simulation/destruction.md](../../modules/simulation/destruction.md) |
| Crates | `euc_destruction` (L3); `euc_destruction_cook` (feature `tools`) not built |
| Level now | API skeleton and support graph (DEST-01, review); nothing simulates |
| Next level | v1 (P5), networked (P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

`euc_destruction` holds the API skeleton (ids, relevance, damage kinds, run mode, fracture
pattern and recipe, chunk description, `DestructionError`) and the support graph as a pure
library: `SupportGraph`, `BrokenBonds` and `Connectivity` (DEST-01, review). It has no ECS,
physics or rendering dependency yet. DEST-02 onward are outlines. Settings: 7 keys, none live.

## Work packages

### DEST-01 API skeleton and support graph

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | — | review |

**Goal.** The crate `euc_destruction` exists as a shared L3 crate with the types every later WP
builds on, and the support graph and its connectivity as a pure library (no ECS): given a graph
of chunks joined by bonds, some anchored, and a set of broken bonds, it finds the islands and
whether each still reaches an anchor, identically on every machine. Expanded from the outline
(Scope: "Stub types; the support graph and connectivity as a pure library. Gate: property tests
against a BFS oracle") on 2026-12-18 against `main` at `49a8789`.

**Read first.** Module spec: Asset model, Damage and fracture flow (Connectivity), Determinism
and networking, Memory, Public API sketch, Data formats and schemas (the bond table's `u16`
ends), Testing and acceptance criteria (the property row), invariants 3 and 6, Task slicing steps
1 and 2. `euc_vehicles` (VEH-01) for a shared L3 skeleton crate; `euc_math::Rng` for seeded
property tests.

**Change.** New crate `engine/crates/simulation/euc_destruction`: `src/lib.rs`, `src/types.rs`,
`src/graph.rs`, `src/connectivity.rs`, `src/error.rs`, `tests/connectivity.rs`; its workspace
member and dependency rows in `engine/Cargo.toml`; its L3 row in `engine/layers.ron`;
`verify/baselines/reference/euc_destruction.json` from `budgets-sync --write` (the module is now
started). Dependencies: `thiserror`; `euc_math` for tests only.

**API.**

```rust
// ---------- types.rs ----------
pub const MAX_FRACTURE_LEVELS: u8 = 4;   pub const MAX_CHUNK_INDEX: u32 = (1 << 24) - 1;
pub struct ChunkId(u32);                  // level in the top 8 bits, index in the low 24
impl ChunkId { pub const fn new(level: u8, index: u32) -> Option<Self>; pub const fn level(self) -> u8;
    pub const fn index(self) -> u32; pub const fn to_bits(self) -> u32;
    pub const fn from_bits(bits: u32) -> Option<Self>; }
pub struct NodeId(pub u32);  pub struct BondId(pub u32);  pub struct AssemblyId(pub u32);
pub struct DestructionMaterialId(pub u16);
pub enum Relevance { Relevant, Cosmetic }
pub enum DamageKind { Ballistic, Explosive, Impact, Fire, Melee }
pub enum DestructionMode { Authoritative, Replica, SinglePlayer }
pub enum FracturePattern { Voronoi { cells }, Clustered { cells, bias }, Slice { planes },
    Radial { rings, spokes }, Masonry { columns, rows } }
pub struct FractureRecipe { pub pattern: FracturePattern, pub levels: u8,
    pub cosmetic_below_m: f32, pub seed: u64 }
pub struct ChunkDesc { pub id: ChunkId, pub parent: Option<ChunkId>, pub mass_kg: f32,
    pub bounds_center: [f32; 3], pub bounds_radius: f32, pub relevance: Relevance,
    pub toughness: f32 }

// ---------- graph.rs ----------
pub const MAX_SUPPORT_NODES: usize = 1 << 16;
pub struct SupportNode { pub mass_kg: f32, pub anchored: bool }
pub struct Bond { pub a: NodeId, pub b: NodeId, pub area_m2: f32, pub strength: f32 }
pub struct SupportGraph { /* nodes, bonds, each node's bonds */ }
impl SupportGraph {
    pub fn new(nodes: Vec<SupportNode>, bonds: Vec<Bond>) -> Result<Self, DestructionError>;
    pub fn nodes(&self) -> &[SupportNode];  pub fn bonds(&self) -> &[Bond];
    pub fn node_count(&self) -> u32;        pub fn bond_count(&self) -> u32;
    pub fn node(&self, id: NodeId) -> Result<&SupportNode, DestructionError>;
    pub fn bond(&self, id: BondId) -> Result<&Bond, DestructionError>;
    pub fn bonds_of(&self, id: NodeId) -> Result<&[BondId], DestructionError>;
    pub fn other_end(&self, bond: BondId, from: NodeId) -> Result<NodeId, DestructionError>;
}
pub struct BrokenBonds { /* bitset */ }
impl BrokenBonds { pub fn new(bond_count: u32) -> Self; pub fn for_graph(&SupportGraph) -> Self;
    pub fn len(&self) -> u32; pub fn is_empty(&self) -> bool; pub fn broken_count(&self) -> u32;
    pub fn break_bond(&mut self, BondId) -> Result<bool, DestructionError>;
    pub fn is_broken(&self, BondId) -> bool; pub fn iter(&self) -> impl Iterator<Item = BondId>;
    pub fn clear(&mut self); pub fn check_for(&self, &SupportGraph) -> Result<(), DestructionError>; }

// ---------- connectivity.rs ----------
pub struct IslandId(pub u32);
pub struct IslandInfo { pub first: NodeId, pub node_count: u32, pub mass_kg: f32, pub anchored: bool }
pub struct Connectivity { /* reused union-find buffers and the result */ }
impl Connectivity { pub fn new() -> Self; pub fn with_capacity(nodes: usize) -> Self;
    pub fn compute(&mut self, &SupportGraph, &BrokenBonds) -> Result<(), DestructionError>;
    pub fn islands(&self) -> &[IslandInfo]; pub fn island_count(&self) -> u32;
    pub fn island_of(&self, NodeId) -> Result<IslandId, DestructionError>;
    pub fn island(&self, IslandId) -> Option<&IslandInfo>;
    pub fn is_supported(&self, NodeId) -> Result<bool, DestructionError>;
    pub fn nodes_in(&self, IslandId) -> impl Iterator<Item = NodeId>;
    pub fn unsupported_islands(&self) -> impl Iterator<Item = IslandId>;
    pub fn unsupported_nodes(&self) -> impl Iterator<Item = NodeId>; }

// ---------- error.rs ----------
pub enum DestructionError { BadBond(BondId), BadNode(NodeId), InvalidGraph(String),
    BondSetMismatch { expected: u32, found: u32 } }
```

**Steps.**
1. The crate: shared side, ships, the shared-crate lints (`unsafe_code` forbidden, the
   disallowed wall-clock, RNG and hasher lists), no ECS, physics or rendering dependency.
2. `SupportGraph::new` validates (node cap, ends in range, no self bond, finite non-negative
   mass, area and strength) and names the first fault; two bonds may join the same pair.
3. `Connectivity::compute`: union-find (path halving, union by size, ties to the lower root) over
   the whole bonds, then one pass in node order that numbers islands by their lowest node and
   sums count, mass and anchor. Buffers are reused, so a warm call allocates nothing.
4. `budgets-sync --write` for the spec's `bench_*` rows now that the module is started.

**Tests.** Unit: `chunk_ids_pack_level_and_index`, `chunk_ids_order_by_level_then_index`,
`a_graph_lists_each_nodes_bonds_in_bond_order`, `a_graph_that_cannot_be_used_is_refused_with_its_fault`,
`broken_bonds_count_each_bond_once_and_iterate_in_order`, `a_set_sized_for_another_graph_is_refused`,
`removing_e_leaves_b_held_up_through_a_and_c` and `cutting_a_and_c_from_their_anchors_drops_the_top_row_with_e`
(the spec's picture), `a_set_for_another_graph_and_an_unknown_node_are_refused`,
`compute_reuses_its_buffers`. Gate, `tests/connectivity.rs`:
`connectivity_matches_a_bfs_oracle_and_never_re_anchors` (10,000 seeded graphs of 1 to 64 nodes
with duplicate bonds and 0 to 50% anchors; bonds broken one at a time in a random order; after
each break the partition, each island's first node and anchor match a BFS oracle with its own
adjacency, and no node regains support; `EUC_DEST_PROP_GRAPHS=1000000` for the nightly count) and
`the_result_does_not_depend_on_bond_order` (1,000 graphs with their bond tables shuffled give the
same islands, ids and masses).

**Settings.** None change; no `destruction.*` key is read yet.

**Done when.** `cargo test -p euc_destruction`, `cargo run -p xtask -- check-server`,
`cargo run -p xtask -- budgets-sync --check` and `cargo run -p xtask -- ci` pass.

**Review.** No `todo!()` or `unimplemented!()`. The crate links no ECS, physics, rendering or
async crate. Connectivity iterates no hash map and its result is a pure function of the graph and
the broken set.

**Built (review).** As above. Differences from the module spec's sketch and choices made here:
- **Only what can be complete now is declared** (VEH-01's rule). `FractureAsset`, `FractureLevel`,
  the recipe's interior material and the chunk's collider and render range come with the cook
  (DEST-02), which is the first code that fills them, and need `AssetRef`/`AssetId` and the
  materials type; `DestructibleComponent`, `DestructionPlugin` and `FractureRenderSink` with
  DEST-04; `DamageEvent` and `DamageTarget` with DEST-05; `DestructionEvent` with DEST-08;
  `DeformableBody` with vehicle deformation; `DestructionLog`, `DestructionLogEntry`,
  `CellDestructionState` and the apply functions with v2 (the log is a wire format a person
  approves). The errors `UnknownInstance`, `NotResident` and `StateMismatch` join with that code.
- **`NodeId` beside `ChunkId`.** The sketch's `SupportGraph` is over chunks (asset level) or
  instances (assembly level), so its nodes are indexed by their own id, not by `ChunkId`.
- **`[f32; 3]` for `ChunkDesc::bounds_center`**, not `Vec3`: no dependency on `euc_math` is needed
  yet, and the cooked table stores plain floats.
- **The node cap is 65,536**, from the cooked bond table's `u16` ends.
- **The connectivity bench** (`bench_connectivity_2k`, 50 µs target) is not built here; its
  baseline row is synced and the bench comes with DEST-06's perf gate, with the stress pass it
  runs beside.

Still open:
- Person check: the architect's approval of the `"euc_destruction": 3` row in `engine/layers.ron`
  (a protected path), and the qa-lead's of `verify/baselines/reference/euc_destruction.json`.
- The eucalyptus MCP server did not connect, so the board was not updated.

### DEST-02 Fracture processor

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | DEST-01, PHYS-04 | todo |

**Scope.** Voronoi clipping, interior faces, chunk colliders, deterministic cook. Gate: cook test,
robustness test, goldens.

**Spec.** Task slicing step 3.

### DEST-03 Pattern library

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | DEST-02 | todo |

**Scope.** Clustered, slicing, radial glass and masonry patterns with goldens.

**Spec.** Task slicing step 4.

### DEST-04 Dormant and active runtime

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | DEST-02, PHYS-13a, PHYS-56, GEOM-11 | todo |

**Scope.** `DestructibleComponent`, activation, compound swap, the render sink. Gate: activation
bench; dormant objects cost nothing.

**Props already damaged** go through batch staging, off the thread, not through a swap as the cell
streams in (`reviews/destruction-kernel-ruling.md`, B, ruling 2):
- Their chunks are parts of the cell's batch, named by `user_tag`.
- Staging marks the batch with `PreparedStaticBatch::destructible` (PHYS-56), which does
  `prepare_part_removal`'s work too. A first cut nothing prepared has no budget
  row and warns in development builds.
- Damage that arrives between staging and insert is a few swaps after the insert.
- A later break swaps the chunk's part for one child, then detaches it.
- Collider handles are never compared between peers.

**Spec.** Task slicing step 5.

### DEST-05 Damage and bond breaking

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | DEST-04 | todo |

**Scope.** Damage intake from gameplay, bond breaking. Gate: unit tests; shooting gallery scene.

**Spec.** Task slicing step 6.

### DEST-06 Stress and progressive collapse

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | DEST-05 | todo |

**Scope.** Stress pass and collapse. Gate: collapse golden; perf.

**Spec.** Task slicing step 7.

### DEST-07 Debris manager

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | DEST-04, PHYS-13b | todo |

**Scope.** Debris pooling with physics debris LOD. Gate: explosion bench; soak.

**Debris LOD** is `euc_physics::DebrisLod` (PHYS-13b): give it each step's time and hand its count to `freeze_to_count`. For a client's cosmetic
pieces only, that touch nothing predicted or shared; a server freezes by counts. The manager lets pieces go again, and fades or removes those
that stopped in the air. 1,500 moving pieces took 7 to 11 ms a step on a shared cloud machine: measure `destruction.max_active_debris` again.

**Frozen debris is static** (`reviews/destruction-kernel-ruling.md`, B, ruling 1), so the manager:
- never freezes what rests on a mover or a vehicle;
- unfreezes or removes frozen debris inside a `GeometryChanged` box;
- prefers sleeping bodies, and spreads large counts over ticks.

**Spec.** Task slicing step 8.

### DEST-08 Events and persistence

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | DEST-05, WPART-13 | todo |

**Scope.** `GeometryChanged` for navigation, persistence through world partition's dirty state.

**Restored damage** reaches physics as DEST-04 has it (`reviews/destruction-kernel-ruling.md`, B,
ruling 2): what a cell's saved state says is broken is staged off the thread as parts of its batch, named
by `user_tag`, and damage newer than the staged copy is a few swaps at insert. The state names chunks by
`user_tag`, never by collider handle, which peers do not share.

**Spec.** Task slicing step 9.

### DEST-09 Destruction log and late join

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | DEST-08, REPL-10 | todo |

**Scope.** `DestructionLog` with replay, compaction and late join; relevance classes. Gate: runtime
determinism and late-join tests.

**From REPL-10.** Replication's join sends replicated entities on `blob` as `SpawnBatch` (kind
9). No generic `blob` catch-up API exists: this WP, or a REPL WP filed with it, adds one as a new
kind on `blob`, under the joiner's budget with the same ack rule
(`reviews/repl10-plan-review.md`, C12).

**Spec.** Task slicing step 11.

### DEST-10 Rewind integration

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | DEST-09, PHYS-08 | todo |

**Scope.** `hit_relevant` chunks in server rewind.

**Spec.** Task slicing step 12.

### DEST-11 Vehicle deformation

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | DEST-09, VEH-12 | todo |

**Scope.** Vehicle body deformation and its replication. Gate: deformation bench; replication size.

**Spec.** Task slicing step 13.

### DEST-12 v3: persistent destruction across shards

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | DEST-11 | todo |

**Scope.** Log handoff between shards, GPU cosmetic debris, learned fracture patterns, optional
runtime fracture.

**Spec.** Evolution path v3.

## Module rules for implementers

1. Cooked fracture is deterministic; runtime fracture is optional and cosmetic until v3.
2. Dormant destructibles cost nothing per tick.
3. Cook budgets (chunks, bonds, relevant chunks per cell) are enforced automatically.
