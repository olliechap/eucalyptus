# Procedural generation build spec (`euc_procgen`)

| | |
|---|---|
| Module spec | [world/procedural-generation.md](../../modules/world/procedural-generation.md) |
| Crates | `euc_procgen` (shared), `euc_procgen_nodes_offline` (tool side, cook-only nodes) |
| Level now | below v1: the graph asset, node registry, context and compiler (PROC-01 and PROC-02, review) |
| Next level | v1: terrain, biomes, scatter and roads (P4); v2: cities, buildings, interiors (P5); v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

`euc_procgen` holds the graph asset (`ProcGraph`, its `.procgraph.ron` format, structure checks,
content hash and hand-written `Reflect`), the node contract (`ProcNode`, `NodeDesc`, `NodeRegistry`),
parameters (`Params`, `ParamValue`), the context (`GenContext` with its random streams) and the
sample lattice (`GridRect`, `TileKey`), and the compiler (`compile`, `diagnose`, `CompiledGraph` with
halo propagation and node keys). `euc_procgen_nodes_offline` exists with an empty `register`.
There is no evaluator or node library yet. The graph editor UI is a graph-tools concern
(`euc_editor_graph` already exists and has domains); this module owns the graph runtime, the node
library and the bake. WPs from PROC-03 on are outlines until the session that builds each expands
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
| P4 | M | PROC-01 | review |

**Goal.** A graph and a node registry compile to an ordered, checked form the evaluator can run, or
to a list of what is wrong that an editor or an agent can act on.

**Read first.** Module spec: Evaluation model, Runtime generation (last bullet), `ProcError` in the
API sketch, Performance budgets (graph compile), Known traps. Code: `euc_procgen` `graph.rs`
(`ProcGraph::check`), `node.rs` (`ProcNode`, `NodeDesc`), `registry.rs`, `value.rs`.

**Change.** `euc_procgen`: new `src/compile.rs`; new `ProcError` variants; `tests/compile.rs` and
`tests/toys/mod.rs`; `euc_verify_harness` as a dev-dependency for the bench.

**API.**

```rust
pub const MAX_HALO_SAMPLES: u32 = 1 << 20;
pub struct CompileOptions { pub runtime: bool, pub resolution_m: f32, pub exposed: Params }  // Default: offline, 1 m
pub struct NodeKey(pub [u8; 32]);
pub struct InputSource { pub node: usize, pub output: usize }
pub struct CompiledNode {
    pub id: NodeStableId, pub node_type: NodeTypeName, pub desc: NodeDesc,
    pub params: Params,                       // a value for every declared parameter
    pub inputs: Vec<Option<InputSource>>,     // one per desc.inputs
    pub scope: NodeScope, pub runtime_allowed: bool,
    pub halo: u32,                            // samples
    pub key: NodeKey,
}
pub struct CompiledGraph { /* nodes in evaluation order */ }
impl CompiledGraph {
    pub fn nodes(&self) -> &[CompiledNode];
    pub fn index_of(&self, id: NodeStableId) -> Option<usize>;
    pub fn node(&self, id: NodeStableId) -> Option<&CompiledNode>;
    pub fn graph_hash(&self) -> GraphHash;
    pub fn mode(&self) -> GraphMode;
    pub fn resolution_m(&self) -> f32;
    pub fn output(&self, pin: &PinRef) -> Result<InputSource, ProcError>;
    pub fn margins(&self, outputs: &[PinRef]) -> Result<Vec<Option<u32>>, ProcError>;
}
pub fn compile(graph: &ProcGraph, registry: &NodeRegistry, options: &CompileOptions) -> Result<CompiledGraph, ProcError>;
pub fn diagnose(graph: &ProcGraph, registry: &NodeRegistry, options: &CompileOptions) -> Vec<ProcError>;

// ProcError gains:
NodeParam { node: NodeStableId, name: String, reason: String },
UnknownPin { edge: EdgeId, pin: PinRef, output: bool },
InputTaken { edge: EdgeId, pin: PinRef },
MissingInput { node: NodeStableId, pin: String },
Cycle { nodes: Vec<NodeStableId> },
OfflineGraphAtRuntime,
BadResolution(f32),
```

**Steps.**
1. Run `ProcGraph::check` first; a structure error stops everything else.
2. Resolve exposed parameters (the option's value, checked against the parameter's kind and range,
   or its default), then each node's parameters: substitute `Exposed`, check kind and range against
   the node's `ParamDesc`, fill defaults, refuse names the node does not declare. A whole number
   given for a number parameter becomes a number, so one value has one hash.
3. Edges: both pins exist (`from` an output, `to` an input), types are equal, one source per input.
   Then every required input that no edge aims at is `MissingInput`.
4. Mode: a `RuntimeAllowed` graph holds only `runtime_allowed` nodes, in any compile; a runtime
   compile refuses an `OfflineOnly` graph.
5. Order with Kahn's algorithm, taking the ready node with the lowest stable id; what is left over
   holds a cycle, and one cycle is reported in edge order from its lowest id.
6. Halo per node: `ceil(halo_m / resolution) + halo_samples`, refused when negative, not finite or
   over `MAX_HALO_SAMPLES`. `margins` propagates it: 0 for a requested node, else the largest of
   reader margin plus reader halo; `None` for a node the outputs do not need.
7. Node keys in order: BLAKE3 of the type and version, the stable id, the resolved parameters and,
   per input, the source's key and output pin name.

**Tests.** In `tests/compile.rs`: `nodes_come_out_sources_first_with_ties_by_stable_id`,
`parameters_resolve_to_defaults_graph_values_and_exposed_values`,
`parameter_errors_name_the_node_and_parameter`, `edge_errors_name_the_edge`,
`a_required_input_must_be_connected_and_an_optional_one_need_not`,
`an_unregistered_node_type_is_reported`, `a_cycle_is_reported_with_its_nodes`, `mode_checks`,
`halos_round_up_to_samples_and_propagate_upstream`, `a_bad_halo_or_resolution_is_refused`,
`a_node_key_changes_with_what_the_node_depends_on_and_nothing_else`,
`diagnose_lists_every_error_in_a_fixed_order`,
`random_wiring_never_panics_and_accepted_graphs_are_sound` (4,000 seeded graphs wired with no
regard for the rules; each accepted one is checked for order, types and connected inputs, and the
generator must reach accepted, rejected and cyclic graphs),
`random_valid_graphs_compile_and_a_planted_cycle_is_found` (300 graphs valid by construction),
`the_bench_graph_compiles`, and the ignored `bench_compile` (500 nodes).

**Settings.** None.

**Done when.** `cargo test -p euc_procgen`; `cargo test --release -p euc_procgen --test compile --
--ignored --nocapture` prints a median under the 20 ms target; `cargo run -p xtask -- ci`.

**Review.** The order, the first error and every key are the same however the file lists nodes and
edges; no key contains the seed, the tile, the resolution or the layout; nothing iterates a hashed
container.

**Built (review).** Provisional on: PROC-01 (review). `compile.rs`, as the API block says. `bench_compile`
measured a 2.5 ms median for the 500-node graph (optimised, a cloud container, not the reference
machine), against the 20 ms target. Choices:

- **Two entry points.** `compile` returns the first error; `diagnose` returns all of them in a fixed
  order (structure, options, unknown types, parameters, edges, open inputs, mode, cycle), which is
  what `procgen.graph_validate` will list. Both run the same code.
- **The compiler takes the resolution.** Halos in metres become whole samples at compile time, so the
  evaluator works in samples only. A validation with no run in mind uses the default, 1 m.
- **A node's key includes its stable id**, because the id seeds its randomness: two identical nodes
  under different ids are different streams and must not share a cache entry. It leaves out the
  seed, tile and resolution, which the evaluator's cache adds.
- **Mode.** A graph marked `RuntimeAllowed` is refused if it holds an offline-only node even in an
  offline compile, so the mistake shows in the editor, not in a running game. The spec's
  `OfflineNodeAtRuntime` is that error; `OfflineGraphAtRuntime` is the new one for compiling an
  `OfflineOnly` graph for a game.
- **`MissingInput` only for inputs no edge aims at.** An input whose only edge failed its type check
  reports the type error and not a second, misleading one.
- Random wiring is a seeded test in the suite, not a nightly fuzz target: the spec's 1 CPU-hour fuzz
  run needs the verification module's fuzz harness and is left for it.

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
