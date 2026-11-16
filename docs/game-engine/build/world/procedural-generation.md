# Procedural generation build spec (`euc_procgen`)

| | |
|---|---|
| Module spec | [world/procedural-generation.md](../../modules/world/procedural-generation.md) |
| Crates | `euc_procgen` (shared), `euc_procgen_nodes_offline` (tool side, cook-only nodes) |
| Level now | below v1: the graph asset, node registry and context (PROC-01, review) |
| Next level | v1: terrain, biomes, scatter and roads (P4); v2: cities, buildings, interiors (P5); v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

`euc_procgen` holds the graph asset (`ProcGraph`, its `.procgraph.ron` format, structure checks,
content hash and hand-written `Reflect`), the node contract (`ProcNode`, `NodeDesc`, `NodeRegistry`),
parameters (`Params`, `ParamValue`), the context (`GenContext` with its random streams) and the
sample lattice (`GridRect`, `TileKey`). `euc_procgen_nodes_offline` exists with an empty `register`.
There is no compiler, evaluator or node library yet. The graph editor UI is a graph-tools concern
(`euc_editor_graph` already exists and has domains); this module owns the graph runtime, the node
library and the bake. WPs from PROC-02 on are outlines until the session that builds each expands
it. Settings: 6 keys, none live.

## Work packages

### PROC-01 API skeleton and graph asset format

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REFL-02 | review |

**Goal.** Both crates exist with the types every later WP builds on, and a graph can be saved to and
loaded from a `.procgraph.ron` file with a content hash that caches can key on.

**Read first.** Module spec: What to build items 1, 4 and 17, Public API sketch (Graph, Context,
Nodes), Data formats and schemas (Graph assets), Invariants 1 to 5. Code: `euc_math` (`Rng`,
`HashRng`, `StreamId`, `mix64`), `euc_reflect` (`Value`, `Reflect`, `to_ron`, `to_binary`),
`crates/world/euc_tilemap/Cargo.toml` as the manifest to copy.

**Change.** New crates `engine/crates/world/euc_procgen` (`side = "shared"`, ships) and
`engine/crates/world/euc_procgen_nodes_offline` (`side = "tool"`, does not ship); their rows in
`engine/Cargo.toml` and `engine/layers.ron` (both L3, with the peer edge offline → procgen); the
crate table in `engine/README.md`.

**API.**

```rust
// ids.rs
pub struct NodeStableId(pub u64);
pub struct EdgeId(pub u32);                       // index into ProcGraph::edges
pub struct NodeTypeName { /* name, version */ }   // "terrain.noise@1"
impl NodeTypeName {
    pub fn new(name: &str, version: u32) -> Result<Self, ProcError>;
    pub fn parse(text: &str) -> Result<Self, ProcError>;
    pub fn name(&self) -> &str;
    pub fn version(&self) -> u32;
    pub fn namespace(&self) -> &str;
}
pub struct PinRef { pub node: NodeStableId, pub pin: String }   // RON: (node, "pin")

// params.rs
pub enum ParamValue { Bool(bool), Int(i64), Float(f64), Text(String), List(Vec<ParamValue>), Exposed(String) }
pub enum ParamKind { Bool, Int, Float, Text, List, Exposed }
pub struct Params(pub BTreeMap<String, ParamValue>);   // get/set/with/iter, f64/f32/i64/bool/text/list

// graph.rs
pub enum GraphMode { OfflineOnly, RuntimeAllowed }
pub struct NodeInstance { pub stable_id: NodeStableId, pub node_type: NodeTypeName, pub params: Params }
pub struct Edge { pub from: PinRef, pub to: PinRef }
pub struct ExposedParam { pub name: String, pub default: ParamValue, pub range: Option<(f64, f64)>, pub unit: String }
pub struct ProcGraph {
    pub version: u32, pub mode: GraphMode, pub params: Vec<ExposedParam>,
    pub nodes: Vec<NodeInstance>, pub edges: Vec<Edge>,
    pub layout: BTreeMap<NodeStableId, (f32, f32)>,
}
pub struct GraphHash(pub [u8; 32]);
impl ProcGraph {
    pub const FORMAT_VERSION: u32 = 1;
    pub const EXTENSION: &'static str = "procgraph.ron";
    pub fn from_ron(text: &str) -> Result<Self, ProcError>;   // parse, version check, check()
    pub fn to_ron(&self) -> Result<String, ProcError>;
    pub fn check(&self) -> Result<(), ProcError>;             // structure only, no registry
    pub fn node(&self, id: NodeStableId) -> Option<&NodeInstance>;
    pub fn exposed(&self, name: &str) -> Option<&ExposedParam>;
    pub fn content_hash(&self) -> GraphHash;                  // layout and listing order excluded
}
impl euc_reflect::Reflect for ProcGraph { /* by hand */ }

// domain.rs, context.rs
pub struct GridRect { pub x: i64, pub z: i64, pub w: u32, pub h: u32 }  // lattice samples
pub struct TileKey { pub x: i64, pub z: i64 }
pub enum EvalMode { Offline, Runtime { budget_us: u32 } }
pub struct GenContext { pub seed: u64, pub region: GridRect, pub tile: Option<TileKey>, pub resolution_m: f32, pub mode: EvalMode }
impl GenContext {
    pub fn node_seed(&self, node: NodeStableId) -> u64;
    pub fn rng(&self, node: NodeStableId) -> Rng;          // per (node, tile)
    pub fn hash_rng(&self, node: NodeStableId) -> HashRng; // per node, keyed by position
    pub fn world_bounds(&self) -> ([f64; 2], [f64; 2]);
}

// node.rs, registry.rs
pub enum PinType { Scalar, Seed, Heightfield, Mask, PointSet, SplineSet, Polygons, Mesh, Placements, CityLayout, Interior, Findings }
#[non_exhaustive] pub enum PinData { Scalar(f64), Seed(u64) }
pub struct PinDesc { pub name: String, pub ty: PinType, pub required: bool }
pub struct ParamDesc { pub name: String, pub default: ParamValue, pub range: Option<(f64, f64)>, pub unit: String, pub help: String }
pub struct NodeDesc { pub name: NodeTypeName, pub category: String, pub inputs: Vec<PinDesc>, pub outputs: Vec<PinDesc>, pub params: Vec<ParamDesc> }
pub enum NodeScope { Tiled, Global, GlobalThenTiled }
pub struct NodeInputs<'a> { /* get, require, scalar, seed */ }
pub struct NodeOutputs { /* set, with, get, iter */ }
pub trait ProcNode: Send + Sync + 'static {
    fn desc(&self) -> NodeDesc;
    fn halo_m(&self, params: &Params) -> f32 { 0.0 }
    fn halo_samples(&self, params: &Params) -> u32 { 0 }
    fn scope(&self) -> NodeScope { NodeScope::Tiled }
    fn runtime_allowed(&self) -> bool { true }
    fn evaluate(&self, ctx: &GenContext, params: &Params, inputs: &NodeInputs<'_>) -> Result<NodeOutputs, ProcError>;
}
pub struct NodeRegistry { /* name@version -> Box<dyn ProcNode>, ordered */ }
impl NodeRegistry {
    pub fn register(&mut self, node: Box<dyn ProcNode>) -> Result<(), ProcError>;
    pub fn get(&self, name: &NodeTypeName) -> Option<&dyn ProcNode>;
    pub fn schemas(&self) -> impl Iterator<Item = NodeDesc> + '_;
}

// euc_procgen_nodes_offline
pub fn register(registry: &mut NodeRegistry) -> Result<(), ProcError>;
```

**Steps.**
1. Add both crates, their workspace and layer rows, and the determinism lints.
2. Ids, parameters and the graph with serde; `from_ron` refuses an unknown field, version 0 and a
   version above `FORMAT_VERSION`, then runs `check`.
3. `Reflect` for `ProcGraph` by hand over `euc_reflect::Value`; `content_hash` is BLAKE3 over the
   binary encoding of the canonical value (nodes by stable id, edges and exposed parameters sorted,
   layout dropped).
4. The lattice, the context and its streams; the node trait and the registry.

**Tests.** In `tests/graph_format.rs`: `graph_ron_round_trip`, `the_documented_file_reads`,
`layout_is_not_in_the_content_hash`, `listing_order_is_not_in_the_content_hash`,
`every_generating_change_changes_the_content_hash`, `a_newer_or_zero_version_is_refused`,
`an_unknown_field_is_refused`, `structure_errors_name_what_is_wrong`,
`node_type_names_parse_and_reject`, `reflect_value_and_binary_round_trip`,
`mutated_graph_text_never_panics` (3,000 seeded mutations of a valid file). In `tests/registry.rs`:
`registers_finds_and_lists_in_name_order`, `a_taken_name_is_refused`,
`a_description_that_repeats_a_name_is_refused`, `a_node_reads_typed_inputs_and_parameters`,
`params_read_each_kind`. Unit tests beside the lattice and the context:
`covering_takes_the_samples_inside_the_bounds`, `expand_and_intersect`,
`tiles_cover_negative_coordinates_in_row_order`, `a_stream_is_fixed_by_seed_node_and_tile`,
`hash_rng_ignores_the_tile`, `world_bounds_follow_the_lattice`. In the offline crate:
`register_adds_no_nodes_yet`.

**Settings.** None.

**Done when.** `cargo test -p euc_procgen -p euc_procgen_nodes_offline`; `cargo run -p xtask --
check-deps`; `cargo run -p xtask -- ci`.

**Review.** No clock, unseeded RNG or hashed container in either crate; the content hash ignores
layout and listing order and nothing else; a stream depends on the seed, the node's stable id and
the tile only.

**Built (review).** Provisional on: REFL-02 (review). Both crates, as the API block says. Differences
from the module spec's sketch, and the choices made:

- **Parameters are `Params`, not a `ReflectValue`.** A node's parameters are an ordered map of name
  to `ParamValue`, a closed set of kinds (toggle, whole number, number, text, list, or a reference to
  an exposed parameter). `euc_reflect::Value` has no serde form, and a closed set makes `Int(5)` and
  `Float(5.0)` distinct in the file and in every hash. In the file they are tagged (`Float(0.5)`).
- **A sample lattice in place of a `DAabb` in the context.** `GenContext::region` is a `GridRect` of
  whole samples on a lattice anchored at the world origin (`i64` indices), and `world_bounds()` gives
  the metres. A sample's position, and anything hashed from it, is then the same in every tile, which
  the tiled-equals-whole gate needs. `GridRect::covering` snaps a world rectangle to it. The context's
  `layer`, `cells` and `terrain()` wait for the world partition and terrain crates.
- **Two kinds of random stream.** `rng(node)` is the spec's stream per `(root seed, node, tile)`.
  `hash_rng(node)` is stateless and keyed by what the caller hashes in; a tiled node uses it with
  lattice coordinates, because a sequential per-tile stream cannot give the same output for two
  tilings. Both derive from `node_seed`, which mixes only the root seed and the node's stable id.
- **`halo_samples` beside `halo_m`.** A stencil of one neighbour is one sample at any resolution; the
  evaluator will add the two.
- **`ProcGraph::version` is the file format version** (1). `from_ron` refuses a newer file.
- **`Reflect` is hand-written** (the derive has no `u64` or map); stable ids go through `I64` by bit
  pattern. Only `ProcGraph` implements it. There is no `Asset` derive yet: the asset database
  registration comes with the bake (PROC-10).
- **The offline crate is `side = "tool"`**, not a `tools` feature of a shared crate, so `check-server`
  keeps it out of clients and servers.
- Not built here: subgraphs (they need asset references, PROC-10), `impl Resource for NodeRegistry`
  (the crate has no ECS dependency yet; the runtime payload WP adds it), JSON Schema export of
  `NodeDesc` (PROC-12; the types already derive serde).
- `verify/baselines/reference/euc_procgen.json` is new: `budgets-sync --write` made it for the module
  spec's `bench_compile` budget row, which the budgets check enforces once the crate exists. It holds
  the target and hard limit and no samples; the bench comes with the compiler (PROC-02).

Still open:
- Person check: qa-lead, or its delegated reviewer, approves the new
  `verify/baselines/reference/euc_procgen.json` (a protected path).

### PROC-02 Graph compiler

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PROC-01 | todo |

**Scope.** Type checking, cycle detection, mode checks (offline, runtime) and halo propagation.
Random-wiring robustness test.

**Spec.** Task slicing step 2.

### PROC-03 Tiled evaluator

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | PROC-02, KERN-03 | todo |

**Scope.** Tile-by-tile evaluation on kernel jobs with in-memory memoisation. Gate: tiled output equals
whole-world output for three toy nodes (property test).

**Spec.** Task slicing step 3.

### PROC-04 Proc DDC

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PROC-03, APIPE-09 | todo |

**Scope.** Node outputs cached in the asset pipeline's DDC, keyed by node version, inputs and seed.
Gate: hit and invalidation tests.

**Spec.** Task slicing step 4.

### PROC-05 Noise and mask nodes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PROC-03, MATH-03 | todo |

**Scope.** Noise, remap, blend, slope, curvature and distance masks on `euc_math`'s noise.

**Spec.** Task slicing step 5a.

### PROC-06 Erosion

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | PROC-05 | todo |

**Scope.** Hydraulic and thermal erosion: the CPU reference first, then a GPU version tested against
it. The GPU version may slip to P5 (Evolution path v2).

**Spec.** Task slicing step 5b.

### PROC-07 Hydrology and biomes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PROC-06 | todo |

**Scope.** Flow accumulation, rivers and lakes, biome classification from height, slope, moisture and
temperature.

**Spec.** Task slicing step 5c.

### PROC-08 Scatter nodes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PROC-07 | todo |

**Scope.** Poisson and rule-based scatter of props and foliage with exclusion, written as terrain's
persistent foliage input.

**Spec.** Task slicing step 5d.

### PROC-09 Spline and highway nodes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PROC-05, TERR-07 | todo |

**Scope.** Road routing over the height field and highways as terrain splines.

**Spec.** Task slicing step 5e.

### PROC-10 Bake pipeline, provenance and overrides

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | PROC-04, ADB-06 | todo |

**Scope.** Baking graph output to assets with provenance, hand overrides that survive re-bakes, and
orphan reports. Gate: the override survival test.

**Spec.** Task slicing step 6.

### PROC-11 P4 reference world graph

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PROC-08, PROC-09, PROC-10 | todo |

**Scope.** A generic reference graph that builds the P4 zone's terrain, biomes, scatter and roads,
with golden hashes. Game-specific graphs live in the game.

**Spec.** Task slicing step 7.

### PROC-12 Agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PROC-10 | todo |

**Scope.** `procgen.*` tools (run, inspect a tile, `procgen.explain` for any output) with contract
tests. Editor previews are graph-tools WPs.

**Spec.** Task slicing step 12.

### PROC-13 City layout

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | PROC-11 | todo |

**Scope.** Tensor-field streets, then DCEL blocks, lots and zoning. Gate: lot property tests.

**Spec.** Task slicing steps 5f and 8.

### PROC-14 Shape grammars and style kits

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | PROC-13 | todo |

**Scope.** The grammar interpreter and three style kits for buildings.

**Spec.** Task slicing step 9.

### PROC-15 Interiors

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | PROC-14, WPART-15 | todo |

**Scope.** Room packing and WFC dressing. Gate: the reachability property test.

**Spec.** Task slicing step 10.

### PROC-16 Runtime payload kind

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PROC-15, WPART-06 | todo |

**Scope.** A restricted node set that runs at stream-in on clients and servers. Gate: client and
server agree; the runtime budget holds.

**Spec.** Task slicing step 11.

### PROC-17 v3: priors and agent-directed graphs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | PROC-16 | todo |

**Scope.** Layout priors measured from approved districts, graph authoring by agents through the agent
surface, whole-world regeneration under 10 minutes, runtime generation for online updates.

**Spec.** Evolution path v3.

## Module rules for implementers

1. Same graph, seed and inputs give the same bytes on every machine.
2. Every output is traceable to its nodes (`procgen.explain`); nothing generated is unexplained.
3. Hand overrides survive re-bakes.
4. Generated assets go through the asset database's approval like any other.
