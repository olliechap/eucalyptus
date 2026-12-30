# Procedural generation build spec (`euc_procgen`)

| | |
|---|---|
| Module spec | [world/procedural-generation.md](../../modules/world/procedural-generation.md) |
| Crates | `euc_procgen` (shared), `euc_procgen_nodes_offline` (tool side, cook-only nodes), `euc_procgen_bake` (tool side, the bake) |
| Level now | below v1: the graph runtime (PROC-01 to PROC-03, done), proc DDC (PROC-04, done), noise and mask nodes (PROC-05, done), erosion (PROC-06, done), hydrology and biomes (PROC-07, done), scatter (PROC-08, done) with alignment and clusters (PROC-18, done) and no `powi` (PROC-19, done), highways and spline masks (PROC-09, done) with one height per anchor (PROC-24, done) and end stretches checked against avoid (PROC-26, review), the bake with provenance and overrides (PROC-10, done), bake writers into terrain (PROC-21, done), source inputs, field deltas and lock regions (PROC-23, done), the P4 reference world `pg_valley_1km` with goldens (PROC-11, done), the city layout with blocks, lots, zoning and junctions over given roads (PROC-13, review) |
| Next level | v1: terrain, biomes, scatter and roads (P4); v2: cities, buildings, interiors (P5); v3 (P7) |
| Checked against | `main` at `49a8789a` |

## Where the code stands

`euc_procgen` holds the graph asset (`ProcGraph`, its `.procgraph.ron` format, structure checks,
content hash and hand-written `Reflect`), the node contract (`ProcNode`, `NodeDesc`, `NodeRegistry`),
parameters (`Params`, `ParamValue`), the context (`GenContext` with its random streams) and the
sample lattice (`GridRect`, `TileKey`), and the compiler (`compile`, `diagnose`, `CompiledGraph` with
halo propagation and node keys), and the tiled evaluator (`Evaluator`, `Field`, `ProcCache`), with the derived-data cache behind
its memory cache for offline runs (`ProcDdc`, PROC-04).
The node library has its first batch, noise and masks (`euc_procgen::nodes`), and the tiling gate is
a public function (`euc_procgen::gate`). Climate and biome nodes are in `nodes::climate`, scatter
nodes in `nodes::scatter`, with point sets and placements in `points.rs`; spline sets are in
`splines.rs` and the anchor and spline-mask nodes in `nodes::roads`. `euc_procgen::geom2d` is the exact
2D geometry on a millimetre lattice (predicates, polygons, line cuts, hull and OBB, segment noding,
the planar graph), written to move out unchanged; `euc_procgen::city` holds the `CityLayout` pin value
(districts, road graph, blocks, lots, junctions), with its proc DDC tag (PROC-13).
`euc_procgen_nodes_offline` holds thermal and hydraulic erosion, the CPU reference, hydrology, highway routing and the city layout node `city.layout@1` (`city.rs`). `euc_procgen_bake` holds the bake (`Baker`, `BakeSpec`), the baked formats, the manifest and the overrides. `euc_procgen_bake::reference` loads, bakes and cooks the P4 reference world from `engine/content/world/reference/`. The graph editor UI is a graph-tools concern
(`euc_editor_graph` already exists and has domains); this module owns the graph runtime, the node
library and the bake. WPs from PROC-12 on (PROC-18 to PROC-24 aside) are outlines until the session that builds each expands
it. Settings: 6 keys, `procgen.tile_size_m` live.

## Work packages

### PROC-01 API skeleton and graph asset format

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REFL-02 | done |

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
}   // PROC-03 moved the node into the context: `ctx.node`, `rng()`, `hash_rng()`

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

**Built (review).** Both crates, as the API block says. Differences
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
- Person check (delegated, Decision Maker, 2026-11-20): baseline rows match the module spec budget table, met
  (`reviews/done-sweep/batch5-ruling-b.md` B7).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch5-ruling-b.md` B7, with the architect's sign-off (delegated) for the `euc_procgen` and `euc_procgen_nodes_offline` rows and their peer edge in `engine/layers.ron`, and the qa-lead's (delegated) for `verify/baselines/reference/euc_procgen.json`; record `reviews/done-sweep/PROC-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### PROC-02 Graph compiler

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PROC-01 | done |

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

**Built (review).** `compile.rs`, as the API block says. `bench_compile`
measured a 2.5 ms median for the 500-node graph (optimised, a cloud container, not the reference
machine), against the 20 ms target. Choices:

- **Two entry points.** `compile` returns the first error; `diagnose` returns all of them, which is
  what `procgen.graph_validate` will list. Both run the same code. The order is defined and does not
  depend on how the file lists nodes, edges or exposed parameters. A structure error
  (`ProcGraph::check`) is reported alone: a repeated stable id (the lowest), an edge to a missing
  node (first by `(from, to)`), a repeated exposed parameter name (the lowest, before any default
  is looked at), an exposed parameter whose default is not a value (first by name), then node
  parameters by stable id.
  Otherwise the errors come in groups: options (the resolution, then exposed parameters by name),
  unknown node types, node parameters, halos, edges, open required inputs, mode (an offline-only
  graph compiled for a game, then offline-only nodes in a runtime graph), then a cycle. Nodes go
  by stable id inside a group and edges by `(from, to)`. An `EdgeId` in an error is the edge's
  index in the file's listing, so that one number follows the listing while the edge it names does
  not. `tests/error_order.rs` holds the tests: `the_errors_come_in_the_documented_groups`,
  `the_errors_and_the_first_error_do_not_depend_on_the_listing` (300 seeded shuffles of a graph
  with two or more errors in every group),
  `the_first_error_of_each_group_does_not_depend_on_the_listing`,
  `an_offline_graph_at_runtime_is_a_mode_error_after_the_others` and
  `a_structure_error_does_not_depend_on_the_listing`.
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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/combined-pr529-review.md` X1 and X2 ("Per WP after the merge"), which closes `reviews/done-sweep/batch6-ruling-a.md` A6; the X1 fix is 5cd21164, with its mutation failure in `ci-logs/sweep-batch-mutations-7856e19f.log`; record `reviews/done-sweep/PROC-02.md`; merged in #529 (6d5dfd04), with its logs `ci-logs/sweep-batch-ci-79bd5c7c.log`, `ci-logs/sweep-batch-dbg-79bd5c7c.log`, `ci-logs/sweep-batch-targeted-7856e19f.log`, `ci-logs/sweep-batch-targeted-3c0fb178.log`, `ci-logs/sweep-batch-targeted-6dd66f74.log`, `ci-logs/sweep-batch-mutations-7856e19f.log`, each "ci ok" with no skips where it is a full run. Every dependency is `done`.

### PROC-03 Tiled evaluator

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | PROC-02, KERN-03 | done |

**Goal.** A compiled graph runs over a region tile by tile on kernel jobs, with results memoised in
memory, and gives the same bits for any tile size, worker count and job order.

**Read first.** Module spec: Evaluation model, What to build items 2 to 4, Threading and memory,
Invariants 1 to 5, Known traps (halos, `f32` reductions). Code: `euc_procgen` `compile.rs`
(`CompiledGraph::margins`), `context.rs`, `domain.rs`; `euc_kernel` `scope.rs` (`JobSystem::scope`,
`parallel_for`) and `JobMode`.

**Change.** `euc_procgen`: new `src/field.rs` and `src/evaluator.rs`; `PinData` gains height fields
and masks; `GenContext` gains `node`; `euc_kernel` as a dependency; `tests/eval.rs` and
`tests/eval_toys/mod.rs`. `procedural-generation.settings.ron`: `procgen.tile_size_m` live.

**API.**

```rust
// field.rs
pub const MAX_FIELD_SAMPLES: u64 = 1 << 28;
pub struct Field { /* rect, one f32 per sample, row by row */ }
impl Field {
    pub fn new(rect: GridRect, fill: f32) -> Self;
    pub fn from_fn(rect: GridRect, f: impl FnMut(i64, i64) -> f32) -> Self;
    pub fn from_data(rect: GridRect, data: Vec<f32>) -> Result<Self, ProcError>;
    pub fn rect(&self) -> GridRect;
    pub fn data(&self) -> &[f32];
    pub fn data_mut(&mut self) -> &mut [f32];
    pub fn get(&self, x: i64, z: i64) -> Option<f32>;
    pub fn at(&self, x: i64, z: i64) -> f32;        // panics outside: "needs a larger halo"
    pub fn set(&mut self, x: i64, z: i64, value: f32);
    pub fn crop(&self, rect: GridRect) -> Option<Field>;
    pub fn copy_from(&mut self, other: &Field);
    pub fn same_bits(&self, other: &Field) -> bool;
    pub fn content_hash(&self) -> [u8; 32];
}

// node.rs
pub enum PinData { Scalar(f64), Seed(u64), Heightfield(Arc<Field>), Mask(Arc<Field>) }  // non_exhaustive
impl PinData { pub fn field(&self) -> Option<&Arc<Field>>; pub fn rect(&self) -> Option<GridRect>; pub fn byte_size(&self) -> u64; }
impl NodeInputs<'_> { pub fn heightfield(&self, pin: &str) -> Result<&Field, ProcError>; pub fn mask(&self, pin: &str) -> Result<&Field, ProcError>; }

// context.rs
pub struct GenContext { pub seed: u64, pub node: NodeStableId, pub region: GridRect, pub tile: Option<TileKey>, pub resolution_m: f32, pub mode: EvalMode }
impl GenContext { pub fn node_seed(&self) -> u64; pub fn rng(&self) -> Rng; pub fn hash_rng(&self) -> HashRng; }

// evaluator.rs
pub const TILE_SIZE_M: &str = "procgen.tile_size_m";
pub struct EvalConfig { pub tile_size_m: f32 }                       // Default 512
impl EvalConfig {
    pub fn with_tile_size(self, value: &SettingValue) -> Self;
    pub fn tile_samples(&self, resolution_m: f32) -> u32;
}
pub struct EvalRequest { pub outputs: Vec<PinRef>, pub region: GridRect, pub seed: u64, pub mode: EvalMode }
pub struct CancelToken { /* cancel, is_cancelled */ }
pub struct NodeStats { pub node: NodeStableId, pub pieces: u32, pub cache_hits: u32 }
pub struct GenStats { pub nodes: Vec<NodeStats> }                    // computed(), cache_hits()
pub struct GenOutput { pub outputs: Vec<(PinRef, PinData)>, pub stats: GenStats }
pub struct ProcCache { /* new, with_limit(bytes), len, is_empty, bytes, clear */ }
pub struct Evaluator<'r> { /* registry, cache, config */ }
impl<'r> Evaluator<'r> {
    pub fn new(registry: &'r NodeRegistry, cache: ProcCache, config: EvalConfig) -> Self;
    pub fn evaluate(&self, jobs: &JobSystem, graph: &CompiledGraph, request: &EvalRequest) -> Result<GenOutput, ProcError>;
    pub fn evaluate_with_cancel(&self, jobs: &JobSystem, graph: &CompiledGraph, request: &EvalRequest, cancel: &CancelToken) -> Result<GenOutput, ProcError>;
    pub fn cache(&self) -> &ProcCache;
    pub fn config(&self) -> EvalConfig;
}

// ProcError gains: Field(String), TooLarge { node, samples }, EmptyRegion, Cancelled
```

**Steps.**
1. `Field`, and the spatial `PinData` kinds.
2. Plan: `margins` gives each needed node the rectangle it must produce (the region grown by its
   margin). A `Tiled` node's rectangle is cut along the tile grid into pieces, each a tile clipped to
   the rectangle; a `Global` node is one piece with no tile. A piece that would read more than
   `MAX_FIELD_SAMPLES` is refused before anything runs.
3. Run nodes sources first, one node's pieces through `JobSystem::parallel_for`, each result stored
   by piece index. A piece's inputs are stitched from the upstream pieces that meet its rectangle
   grown by the node's halo. Errors are read back in piece order, so the first error is the same
   every run. A panic inside a node is caught and becomes `NodeFailed`.
4. Check every piece's outputs: exactly the declared pins, of their types, over the rectangle asked.
5. Memoise by BLAKE3 of the node key, seed, resolution, mode, tile and rectangle, and of the
   rectangles the global nodes upstream ran over (a global node's output changes with its domain). Trim to the
   cache's byte limit after each run, least recently used first.
6. Gather the requested pins over the requested region.

**Tests.** In `tests/eval.rs`: `tiled_output_equals_whole_domain_output` (the gate: 24 seeded rounds
over a stack of five toy nodes, random region, halos and three tile sizes each, against plain loops
over one rectangle), `output_is_the_same_for_any_worker_count_and_job_order` (0, 1 and 7 workers,
deterministic and shuffled job modes), `a_tile_dependent_node_is_caught_by_the_gate`,
`an_under_declared_halo_fails_the_run`,
`a_second_run_comes_from_the_cache_and_a_change_recomputes_only_what_reads_it`,
`a_cache_limit_drops_old_results_and_changes_no_output`,
`adding_an_unrelated_node_changes_no_output` (seed stability),
`a_global_node_runs_once_over_the_region_and_its_readers_margin`,
`the_cache_tells_one_global_domain_from_another`,
`scalars_flow_between_tiled_nodes`, `only_the_nodes_an_output_depends_on_run`,
`a_failing_node_fails_the_run_with_its_reason`, `bad_requests_are_refused`,
`a_cancelled_run_stops`, `the_tile_size_setting_sets_the_tile_in_samples`. Unit tests in
`field.rs`: `samples_are_addressed_by_lattice_coordinates`,
`reading_outside_panics_with_the_reason`, `crop_and_copy_keep_positions`,
`from_data_checks_the_length_and_same_bits_tells_zeros_apart`.

**Settings.** `procgen.tile_size_m` gets `live: true`.

**Done when.** `cargo test -p euc_procgen`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** No result depends on which job finished first; the cache changes timing only; a node
never sees a tile edge in its inputs; nothing reads a clock.

**Built (review).** `field.rs` and `evaluator.rs`, as
the API block says. Choices and differences from the module spec's sketch:

- **Synchronous.** `evaluate` waits for the run inside a kernel job scope and returns the result; a
  `CancelToken` stops it from another thread. The spec's `EvalHandle` with `poll` suits an editor
  preview and can wrap this call in a job when the preview is built (PROC-12 or the studio).
  `explain` waits for output element ids (PROC-08, PROC-10).
- **`GenOutput` is the requested pins over the region**, plus per-node statistics. The spec's
  per-cell height patches, splines and placements are what the bake makes of them (PROC-10), through
  terrain's source tiles and the world partition's cells.
- **Pieces are tiles clipped to what is needed**, not whole tiles. A global node's domain is then the
  region grown by its readers' margin and nothing else, so no output depends on the tile size, as
  the setting's help text promises. Cache keys carry the clipped rectangle; pieces away from the
  boundary are whole tiles and are shared between overlapping requests.
- **`GenContext::node`.** The context names the node being run, and `rng()` and `hash_rng()` take no
  argument, so a node cannot draw from another node's stream. This replaces PROC-01's
  `rng(node)` before any node used it.
- **Limits are checked before anything is allocated.** A requested region must hold at most
  `MAX_FIELD_SAMPLES` (its outputs are stitched into one value), start within 2^40 samples of the
  origin, and cut no node into more than 2^22 pieces; otherwise the run returns `TooLarge` or a
  `Field` error.
- **`GlobalThenTiled` is refused** with a clear error until a node needs the two-level protocol
  (road networks, PROC-09).
- **A tiled node that returns a value with no place** (a scalar) is run per piece like any other and
  readers take the first piece's value; a scalar that depends on spatial input must come from a
  `Global` node.
- **The cache is in memory only** and counts sample data against an optional byte limit. The shared
  derived-data cache is PROC-04; `MemTag::Procgen` arenas are left until terrain-scale bakes show
  what to pool (fields are plain `Vec<f32>` behind `Arc` now).
- **One resolution per run.** A graph whose stages work at different resolutions (8 m macro shape, 1 m
  tiles) needs resampling nodes and per-pin resolutions; that is not built.
- `EvalMode::Runtime`'s budget is carried but not enforced: enforcing it needs kernel time and is the
  runtime payload's job (PROC-16). A runtime run does refuse offline-only nodes.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch11-ruling-b.md` B9 to B14; record `reviews/done-sweep/PROC-03.md`, on `main` 115ee4c0 (`ci-logs/done-sweep/main-ci-115ee4c0.log`, "ci ok", the commit the records read). Every dependency is `done`.

### PROC-04 Proc DDC

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PROC-03, APIPE-09 | done |

**Goal.** An offline run reads node results another process, machine or cook-farm job already
computed from the asset pipeline's derived-data cache instead of computing them, and writes
every piece it computes there. A warm run reads only the pieces of the requested outputs: a node
whose readers found everything they need in a cache is neither run nor loaded. A change to a
node's version, parameters or anything upstream, to the seed, the tile, the rectangle or a
global node's domain is a miss for that node and what reads it, and for nothing else.

**Read first.** Module spec: Evaluation model, "Data formats and schemas" (Proc DDC entries),
Known traps (output change without a version bump), invariants 1 to 4. PROC-03 above (the memo
key and why it holds what it holds). `euc_ddc`: `cache.rs` (`DerivedDataCache::get`, `put`,
the shared cache behind it), `key.rs` (`CacheKey::builder`); WPART-19 in
[world-partition.md](world-partition.md) as a worked cached step. `euc_compress`
(`compress_zstd`, `BlockDecoder`, the 128 KiB decode window). `euc_procgen` `evaluator.rs`,
`compile.rs` (`node_key`), `points.rs`.

**Change.** `euc_procgen`: `src/ddc.rs` (new: `ProcDdc`, the entry format), `src/evaluator.rs`
(a look-up pass before the run, the DDC behind the memory cache, `NodeStats::ddc_hits`),
`src/lib.rs`, `Cargo.toml` (`euc_ddc` and `euc_compress`, both L0 and shipping),
`tests/ddc.rs` (new), `tests/eval.rs` (one assertion: a warm run now lists only the output
node).

**API.**

```rust
// ddc.rs
pub const PROC_DDC_STEP: &str = "euc.procgen.piece";
pub const PROC_DDC_VERSION: u32 = 1;      // entry format and key recipe
pub struct ProcDdcStats { pub hits, pub misses, pub puts, pub rejected, pub put_errors, pub bytes_read, pub bytes_written: u64 }
pub struct ProcDdc { /* Arc<DerivedDataCache>, counters */ }
impl ProcDdc {
    pub fn new(ddc: Arc<DerivedDataCache>) -> Self;
    pub fn ddc(&self) -> &Arc<DerivedDataCache>;
    pub fn stats(&self) -> ProcDdcStats;
    pub fn key(piece: &[u8; 32]) -> CacheKey; // the piece's memo key under the step name and version
}

// evaluator.rs
impl Evaluator<'_> {
    pub fn with_ddc(self, ddc: Arc<ProcDdc>) -> Self;
    pub fn ddc(&self) -> Option<&Arc<ProcDdc>>;
}
pub struct NodeStats { /* node, pieces, cache_hits, */ pub ddc_hits: u32 }
impl GenStats { pub fn ddc_hits(&self) -> u64; }
```

**Steps.**
1. Key: a piece's DDC key is `CacheKey::builder("euc.procgen.piece", PROC_DDC_VERSION)` over
   its PROC-03 memo key, which already holds the node key (type and `@version`, stable id,
   resolved parameters, the keys and pins it reads), the domains of global nodes upstream, the
   seed, the resolution, the mode, the tile and the rectangle. Inputs are named by the keys that
   made them, not by their bytes, so a key is known before anything upstream runs.
2. Entry: the piece's outputs pin by pin (scalars, seeds, fields with their bytes split into four
   planes, point sets and placement sets with every bit), cut into 64 KiB blocks, each zstd
   level 3 through `euc_compress` when that is smaller and raw otherwise. Blocks keep each frame
   inside `euc_compress`'s decode window.
3. Look-up pass: after planning, walk the needed nodes from the requested outputs upstream. A
   wanted node looks every piece up, memory first, then (offline only) the DDC; a DDC hit is
   checked against the node's declared pins and rectangle and kept in memory. A wanted node with
   any piece missing makes every node it reads wanted. Requested nodes are wanted.
4. Run pass: sources first, wanted nodes only, the missing pieces in parallel as before. Each
   computed piece goes into memory and, offline, into the DDC. Results are taken in piece order,
   so the first error is still the first piece's.
5. A cache never fails a run: an entry that does not decode is a miss (`rejected`), a refused
   write is counted (`put_errors`) and skipped. Runtime runs never read or write the DDC.

**Tests.** `tests/ddc.rs`, on the PROC-03 toy stack in a scratch cache:
`a_new_process_reads_the_requested_pieces_from_the_ddc_and_runs_nothing` (the hit gate: a
reopened cache and an empty memory cache compute nothing, list only the output node, and give
the bits a run without a cache gives; a cold run with the cache is identical to one without,
stats included), `a_parameter_change_recomputes_only_what_reads_it` (the invalidation gate:
the changed node and its reader miss, the nodes upstream hit, undoing the change is all hits),
`a_node_version_bump_misses_for_that_node_and_everything_downstream` (an `@2` of a node that
gives the same values still misses; the unrelated source hits),
`the_seed_and_a_global_nodes_domain_are_in_the_key`, `runtime_runs_never_touch_the_ddc`,
`a_damaged_cache_is_a_miss_and_changes_no_output` (every entry on disk damaged: same output,
then healed), `a_shared_cache_serves_another_machine`. Unit tests in `ddc.rs`:
`every_value_kind_round_trips_to_the_bit`, `a_damaged_entry_is_refused_not_misread`,
`keys_are_pinned`. `tests/eval.rs`'s second run now asserts that only the output node is
touched.

**Settings.** None live. The cache, its size and its shared address are the asset pipeline's
(`ddc.*`), carried by the `DerivedDataCache` the caller hands over. `procgen.cache_remote`
stays without `live: true` (below).

**Done when.** `cargo test -p euc_procgen`, `cargo run -p xtask -- check-deps` and
`cargo run -p xtask -- ci` pass.

**Review.** A piece's key holds everything its value depends on and nothing else (no path,
clock or machine). No output depends on what a cache holds: the gate tests compare every warm
run with a run without a cache. A damaged or foreign entry is a miss, never a wrong value.

**Built (review).** As above. Provisional on: APIPE-09's `DerivedDataCache` (done) and
PROC-03's memo key. Choices made here, for a person to confirm:
- **Keyed by recipe, not by input bytes.** The module spec's key names "input content hashes".
  Hashing each input's bytes would mean computing or loading every input before asking the
  cache, which is what the cache is meant to save. The node key chain names each input by the
  key of what made it, so a change upstream changes every key downstream (the PROC-02 design),
  and a warm run can skip whole subgraphs. The cost is that an upstream change which happens to
  give the same bytes still misses downstream; WPART-19's early stop on equal bytes is not
  available here.
- **Upstream pruning applies to the memory cache too.** A run now leaves out of its stats the
  nodes no computed piece reads; PROC-03's test asserted that a warm run listed every node as a
  hit, and now asserts that it touches only the output node. Output is unchanged.
- **Every offline piece is written**, cheap nodes included, at node-piece granularity. A
  per-node opt-out (or a cost hint on `NodeDesc`) can come when cook-farm metrics show what is
  worth storing.
- **A hand-written entry format, not `euc_reflect` binary.** Pin values are not `Reflect` types,
  and the format must hold every float bit; the byte planes make smooth fields compress.
- **Not a `CookStep`.** `StepRunner` keys on input bytes and double-cooks by running the step
  again, which here would need the inputs the pruning avoided loading. The evaluator's own
  tiling and worker-count gates (PROC-03) are the determinism check; a sampled re-run of DDC
  hits is not built.
- **Writes are best effort.** A full disk slows a cook; it does not fail it.

Still open:
- `procgen.cache_remote` (default true, "reads and writes node results in the shared cache as
  well as on local disk") is not read: the shared cache is the `DerivedDataCache`'s, configured
  by `ddc.shared_url` and `ddc.shared_write`. Whether procgen needs its own switch, or the
  setting should go, is a person's call.
- A node that reads a source asset (a hand-painted mask, a stamp) must put the asset's content
  hash in its parameters so it reaches the key; there is no such node yet (PROC-10).
- Sampled re-cooks of DDC hits (`cook.verify_sample_pct`) for procgen pieces.

Still open:
- Carried to PROC-25 (delegated review, Decision Maker, 2026-11-28): `reviews/done-sweep/retro-PROC-04.md` S1, remove `procgen.cache_remote`.
- Person check (delegated, Decision Maker, 2026-11-28): accepted, reviews/done-sweep/batch27-ruling-B.md P-PROC-04a. The entry format and `PROC_DDC_VERSION = 1` are a cache format: a change empties every proc
  entry, local and shared.
- Person check (delegated, Decision Maker, 2026-11-28): agreed, reviews/done-sweep/batch27-ruling-B.md P-PROC-04b. Agree that a warm run's stats list only the nodes it touched.
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch27-ruling-B.md P-PROC-04c (deny passed in the ci; `euc_procgen` forbids `unsafe`). `cargo-deny` and Miri were not run in the container; the eucalyptus MCP server did not
  connect, so the task board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-B.md`, with #585 retro-reviewed (`reviews/done-sweep/retro-PROC-04.md`; S1 filed as PROC-25); person checks decided (P-PROC-04a to P-PROC-04c); record `reviews/done-sweep/PROC-04.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### PROC-05 Noise and mask nodes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PROC-03, MATH-03 | done |

**Goal.** The first batch of the node library: graphs can make noise terrain and masks, reshape and
combine them, and measure slope, curvature and distance, each node proven against the tiling gate.

**Read first.** Module spec: What to build items 5 and 6, Terrain stages (macro shape), Testing (unit
row), Invariants, Known traps. Code: `euc_procgen` `node.rs`, `field.rs`, `evaluator.rs`;
`euc_math::Noise` (`noise.rs`) and `euc_math::det`.

**Change.** `euc_procgen`: new `src/nodes/` (`mod.rs`, `noise.rs`, `fieldops.rs`, `masks.rs`) and
`src/gate.rs`; `tests/nodes.rs`.

**API.**

```rust
// nodes/mod.rs
pub fn register(registry: &mut NodeRegistry) -> Result<(), ProcError>;   // every built-in node

// gate.rs
pub enum GateFailure { Run { tile_size_m: f32, error: ProcError }, Differs { pin: String, tile_size_m: f32, reference_tile_size_m: f32 } }
pub fn same_bits(a: &PinData, b: &PinData) -> bool;
pub fn check_tiling(registry: &NodeRegistry, jobs: &JobSystem, graph: &ProcGraph, options: &CompileOptions,
                    request: &EvalRequest, tile_sizes_m: &[f32]) -> Result<GenOutput, GateFailure>;
```

Node types (all `Tiled`, all allowed at runtime; a field pin is `height` on a height field and `mask`
on a mask):

| Type | Inputs | Output | Parameters | Halo |
|---|---|---|---|---|
| `terrain.noise@1` | — | `height` | `basis` (perlin, simplex, value), `fractal` (fbm, ridged, billow), `wavelength_m`, `octaves`, `lacunarity`, `gain`, `warp_m`, `warp_wavelength_m`, `amplitude_m`, `offset_m` | 0 |
| `mask.noise@1` | — | `mask` | as above, with `contrast` and `bias` in place of amplitude and offset | 0 |
| `terrain.constant@1`, `mask.constant@1` | — | field | `value_m` / `value` | 0 |
| `terrain.remap@1`, `mask.remap@1`, `mask.from_height@1`, `terrain.from_mask@1` | one field | field | `in_min`, `in_max`, `out_min`, `out_max`, `clamp`, `curve` (linear, smoothstep, smootherstep) | 0 |
| `terrain.blend@1`, `mask.blend@1` | `a`, `b`, optional `mask` | field | `mode` (lerp, add, subtract, multiply, min, max), `amount` | 0 |
| `terrain.terrace@1` | `height` | `height` | `step_m`, `sharpness`, `offset_m` | 0 |
| `mask.slope@1` | `height` | `mask` | `min_deg`, `max_deg` | 1 sample |
| `mask.curvature@1` | `height` | `mask` | `mode` (convex, concave, signed), `scale_m` | 1 sample |
| `mask.distance@1` | `mask` | `mask` | `threshold`, `max_distance_m`, `invert` | `max_distance_m` |

**Steps.**
1. Noise: one `euc_math::Noise` per octave under its own key, derived from `GenContext::node_seed`;
   positions are world metres times the octave's frequency, scaled in `f64`; octaves summed in order
   and divided by the total amplitude. Domain warp moves the position by two more fields first.
2. The sample-by-sample nodes. Blend is `a + (op(a, b) − a) · amount · mask`.
3. Slope from central differences and `det::atan2`; curvature from the four-neighbour Laplacian.
4. Distance: exact Euclidean distance in two passes over whole numbers (nearest set sample along the
   row, then the least of row distance squared plus that), clamped at `max_distance_m`.
5. `gate::check_tiling`, and a test that runs it over every registered built-in node.

**Tests.** In `tests/nodes.rs`: `the_built_in_nodes_register_once_with_documented_parameters`,
`every_built_in_node_passes_the_tiling_gate` (each node fed by noise on every input, four tile sizes,
two resolutions), `the_gate_reports_a_tile_dependent_node_and_a_failed_run`,
`one_octave_of_noise_is_the_math_crates_noise_at_the_world_position`,
`noise_depends_on_world_position_not_on_the_resolution`,
`noise_stays_in_range_and_every_setting_changes_it`, `noise_refuses_an_unknown_basis_or_fractal`,
`noise_output_is_pinned` (two golden hashes), `constants_fill_the_region`,
`remap_maps_ranges_clamps_and_shapes`, `the_remap_family_converts_between_heights_and_masks`,
`blend_combines_by_mode_amount_and_mask`, `terrace_steps_heights`,
`slope_measures_the_angle_of_a_plane`, `curvature_tells_hollows_from_crests`,
`distance_falls_off_with_the_exact_distance_to_the_nearest_set_sample`,
`distance_inverts_handles_an_empty_mask_and_limits_its_reach`.

**Settings.** None.

**Done when.** `cargo test -p euc_procgen` in debug and `cargo test --release -p euc_procgen --test
nodes` (the pinned hashes hold in both); `cargo run -p xtask -- ci`.

**Review.** Every node reads only its inputs, parameters and context; no node uses the per-tile
stream; trigonometry goes through `euc_math::det`; a change to a node's output bumps its version and
the pinned hashes.

**Built (review).** Provisional on: PROC-03 (review), MATH-03 (review). Fourteen node types in
`euc_procgen::nodes`, registered by `nodes::register`, and `gate::check_tiling`. Choices:

- **Typed pins stay strict.** A height field and a mask are different pin types, so the field nodes
  come in a `terrain.` and a `mask.` form sharing one implementation, and `mask.from_height@1` and
  `terrain.from_mask@1` convert. An edge can then never feed metres where a weight is meant.
- **Parameters that choose a mode are text** (`basis: "simplex"`), checked when the node runs; the
  error lists the choices. The parameter kinds have no enumeration yet.
- **Noise precision.** `euc_math::Noise` takes `f32` positions. The node scales in `f64` and casts per
  octave, which keeps sub-sample precision to about 30,000 wavelengths of the finest octave from the
  origin (about 120 km at a 4 m finest wavelength). Interface request to math: `f64` noise inputs,
  already listed as to do in `noise.rs`; when it lands the node moves to it under a new version.
- **Distance is exact, not approximate**, and costs one pass of `2 · reach + 1` reads per sample;
  its reach is capped at 2,048 samples.
- **The gate is a public function** (`euc_procgen::gate`), so game plugins and the offline crate test
  their nodes with the same check, and one test covers every node the library registers.
- **Pinned hashes.** `noise_output_is_pinned` holds two BLAKE3 hashes of noise output; they are the
  same in debug and release on this machine. Windows and other CPUs are for the cross-platform bake
  gate (PROC-11).
- Not in this batch: stamping (needs image assets, PROC-10), flatten-to-spline (PROC-09), and the
  spec's "at least five unit tests per node" as a counted rule: every node has value tests and the
  gate, the simplest ones fewer than five.

Still open:
- Person check (delegated, Decision Maker, 2026-11-21): the two pinned noise hashes in tests/nodes.rs as the node library's first goldens: met; noise_output_is_pinned passes in debug (ci-logs/done-sweep/main-ci-79325fa8.log L7150) and release (extra-b12.log), and one_octave_of_noise_is_the_math_crates_noise_at_the_world_position ties them to euc_math; other CPUs are PROC-11's. reviews/done-sweep/batch12-ruling-b.md B6.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch12-ruling-b.md` B6 (sample, passed), with the pinned noise hashes approved (delegated); the release run is `ci-logs/done-sweep/extra-b12.log`:2 to :5; record `reviews/done-sweep/PROC-05.md`, on `main` 79325fa8 (`ci-logs/done-sweep/main-ci-79325fa8.log`, "ci ok", the commit the records read). Every dependency is `done`.

### PROC-06 Erosion

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | PROC-05 | done |

**Goal.** Thermal and hydraulic erosion as offline nodes: the bit-exact CPU reference a later GPU
version must reproduce, tiled with exact halos.

**Read first.** Module spec: Terrain stages (erosion), Evaluation model (determinism rules: GPU nodes
need a bit-exact CPU reference), Known traps, Evolution path v2. Mei, Decaudin and Hu 2007, "Fast
hydraulic erosion simulation and visualization on GPU" (the virtual pipe model). Code:
`euc_procgen` `gate.rs`, `nodes/masks.rs` (a stencil node), `euc_procgen_nodes_offline`.

**Change.** `euc_procgen_nodes_offline`: new `src/erosion.rs`, `register` adds the two nodes,
`tests/erosion.rs`; `euc_math` as a dependency and `euc_kernel` as a dev-dependency.

**API.**

```rust
pub mod erosion {
    pub struct ThermalErosion;      // terrain.erode_thermal@1
    pub struct HydraulicErosion;    // terrain.erode_hydraulic@1
    pub const HYDRAULIC_STENCIL: u32 = 3;
}
```

| Type | Inputs | Outputs | Parameters | Halo |
|---|---|---|---|---|
| `terrain.erode_thermal@1` | `height` | `height` | `iterations`, `talus_deg`, `rate` | `iterations` samples |
| `terrain.erode_hydraulic@1` | `height`, optional `rain` mask | `height`, `sediment` mask, `flow` mask, `suspended` height | `iterations`, `time_step`, `rain`, `evaporation`, `capacity`, `erosion`, `deposition`, `min_tilt`, `max_step_m`, `mask_scale_m`, `flow_scale` | 3 × `iterations` samples |

Both are `Tiled` and not `runtime_allowed`.

**Steps.**
1. Thermal: per iteration, each cell gains from each side neighbour `rate / 4` of the height
   difference beyond what the talus angle allows over one sample (negative when it is the higher).
   The difference seen from the other side is the exact negative, so material is conserved.
2. Hydraulic, per iteration: rain; outflow flux per pipe grows with the water-surface drop and is
   scaled so a cell gives no more water than it holds; water moves; discharge is speed times mean
   depth; capacity is `capacity · tilt · discharge`; the bed erodes or sediment settles toward it, at
   most `max_step_m`; sediment moves with the share of water that leaves through each pipe;
   evaporation.
3. Both run over the region grown by the halo, reading the buffer's edge repeated outward. The
   error that makes moves inward one stencil radius per iteration and stops short of the region.
4. Only `+ − × ÷` and `sqrt` per cell, in a fixed order; the talus tangent is computed once through
   `euc_math::det`.

**Tests.** In `tests/erosion.rs`: `the_erosion_nodes_register_as_offline_only`,
`the_halo_is_the_stencil_times_the_iterations`, `erosion_passes_the_tiling_gate` (thermal, hydraulic,
and hydraulic with a rain mask; three tile sizes; two resolutions),
`thermal_erosion_leaves_ground_below_the_talus_angle_alone`,
`thermal_erosion_brings_slopes_down_to_the_talus_angle_and_keeps_the_material`,
`rain_on_flat_ground_and_no_rain_at_all_change_nothing`,
`water_gathers_in_a_valley_cuts_it_and_drops_sediment`, `hydraulic_erosion_conserves_soil`,
`erosion_output_is_pinned` (two golden hashes).

**Settings.** None. `procgen.gpu_nodes` stays not live: there is no GPU node yet.

**Done when.** `cargo test -p euc_procgen_nodes_offline` in debug and release (the pinned hashes hold
in both); `cargo run -p xtask -- check-server` (no client or server links the crate);
`cargo run -p xtask -- ci`.

**Review.** No operation in the per-cell loops other than `+ − × ÷`, `min`, `max` and `sqrt`; the
halo matches the stencil; a graph marked `RuntimeAllowed` cannot hold either node.

**Built (review).** Provisional on: PROC-05 (review). The two nodes, as above. The GPU version is
not built: it slips to P5 as the outline allowed, and these are the reference it will be tested
against. Choices:

- **Grid erosion with a fixed iteration count, not droplets.** The module spec names droplet
  simulation with a 256 m halo. Droplets wander an unbounded distance and change the terrain other
  droplets see, so no halo makes tiles agree with a whole-world run. The pipe model of the paper the
  spec cites is a stencil: after `n` iterations a cell depends on cells within `3n`, so the halo is
  exact and the node passes the same tiling gate as every other node. 64 iterations at 2 m is a 384 m
  halo, the same order as the spec's figure. It is also the form that maps onto a GPU compute pass.
- **Sediment moves with the water's flux, not by tracing back along the velocity.** The paper's
  back-trace loses sediment wherever water converges (a valley floor reads its own, still-clean
  cell), so nothing settled where it should. Moving each pipe's share of the cell's sediment with its
  share of the water conserves soil: `hydraulic_erosion_conserves_soil` checks that bed plus
  suspended load equals the input to 1 part in 10,000 of what moved.
- **Capacity follows discharge** (speed times depth), not speed alone. With speed alone a film of
  water a millimetre deep, moving at the grid's speed limit, eroded as much as a river, and the
  amount of rain made no difference.
- **`suspended` output.** The soil still in the water when the run ends, so the accounting closes
  and a graph can settle it (add it back) or drop it.
- **`flow` is the mean discharge over the run**, a transient measure. Over a few dozen iterations
  water has not gathered from a whole catchment, so it marks where water moved, not river courses;
  those come from flow accumulation over the whole domain (PROC-07).
- **The defaults are a starting point, not tuned art.** The tests check behaviour (flat stays flat, a
  spike relaxes to the talus angle, a valley floor fills, soil is conserved), not looks.
- A cell whose terms sum to nothing keeps its exact bits, so ground erosion does not touch is
  unchanged to the bit (a `−0` stays `−0`).

Still open:
- Person check (delegated, Decision Maker, 2026-11-21): the two pinned erosion hashes in tests/erosion.rs as the CPU reference a GPU version must reproduce: met; erosion_output_is_pinned passes in debug (ci-logs/done-sweep/main-ci-cf7150da.log L7218) and release (ci-logs/done-sweep/extra-b13-proc06.log:10, :16); only + − × ÷, min, max and sqrt per cell, single-threaded, fixed order; the halo is exact (erosion_passes_the_tiling_gate, L7220). reviews/done-sweep/batch13-ruling-c.md C4.
- Carried to PROC-11 (delegated review, Decision Maker, 2026-11-21): PROC-06: look at eroded terrain once a preview exists and tune the hydraulic defaults.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch13-ruling-c.md` C4 (sample, passed; held for evidence, now met), with the two pinned erosion hashes approved (delegated); the release run is `ci-logs/done-sweep/extra-b13-proc06.log`:10, :16, and the look and tuning are carried to PROC-11; record `reviews/done-sweep/PROC-06.md`, on `main` efaf3d8f (`ci-logs/done-sweep/main-ci-efaf3d8f.log`, "ci ok", no skips; the code was read at efaf3d8f). Every dependency is `done`.

### PROC-07 Hydrology and biomes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PROC-06 | done |

**Goal.** Graphs can find where water goes (lakes, catchments, rivers) over a whole domain and
classify the land into biomes from temperature, moisture, slope and water.

**Read first.** Module spec: Terrain stages (hydrology, biomes), What to build item 6, Evaluation
model (global mode). Barnes, Lehman and Mulla 2014, "Priority-flood: an optimal depression-filling
and watershed-labeling algorithm". Code: `euc_procgen` `evaluator.rs` (how a `Global` node runs),
`nodes/masks.rs`; `euc_procgen_nodes_offline` `erosion.rs`.

**Change.** `euc_procgen_nodes_offline`: new `src/hydrology.rs` and `tests/hydrology.rs`.
`euc_procgen`: new `src/nodes/climate.rs` and `tests/climate.rs`; `nodes::register` adds four nodes.

**API.**

```rust
// euc_procgen_nodes_offline::hydrology
pub struct Hydrology;                                   // terrain.hydrology@1
pub const MAX_RIVER_HALF_WIDTH_SAMPLES: u32 = 64;

// euc_procgen::nodes::climate
pub struct Temperature; pub struct Moisture; pub struct Classify; pub struct Weight;
pub struct BiomeRow { pub name: String, pub temperature: (f32, f32), pub moisture: (f32, f32) }
pub type BiomeBounds = (&'static str, (f32, f32), (f32, f32));
pub const DEFAULT_BIOMES: [BiomeBounds; 10];
pub fn biome_table(value: &[ParamValue]) -> Result<Vec<BiomeRow>, ProcError>;
```

| Type | Scope | Inputs | Outputs | Parameters |
|---|---|---|---|---|
| `terrain.hydrology@1` | Global, offline | `height`, optional `rain` mask | `height` (rivers cut), `surface` (water level over lakes), `rivers`, `lakes`, `flow` masks | `river_area_m2`, `width_m`, `max_width_m`, `depth_m`, `max_depth_m`, `lake_min_depth_m`, `flow_full_area_m2` |
| `climate.temperature@1` | Tiled | `height` | `mask` | `base_c`, `lapse_c_per_km`, `sea_level_m`, `north_c_per_km`, `min_c`, `max_c` |
| `climate.moisture@1` | Tiled | optional `water`, `rain` masks, `height` | `mask` | `base`, `water_weight`, `rain_weight`, `altitude_drying_per_km`, `sea_level_m` |
| `biome.classify@1` | Tiled | `temperature`, `moisture`, optional `slope`, `water` | `biome` (an index per sample) | `biomes` (rows of `[name, t_min, t_max, m_min, m_max]`), `rock_slope`, `water_level`, `fallback` |
| `biome.weight@1` | Tiled | `biome` | `mask` | `index` |

**Steps.**
1. Priority flood from the region's edge inward, lowest water level first, ties by cell index: each
   cell drains to the neighbour it was reached from and its level is its height or that
   neighbour's level, whichever is higher. That fills every hollow to its spill point and gives
   every cell a way out.
2. Catchment area in `f64`: cells in reverse flood order each add their area (times the rain mask)
   to their receiver.
3. Rivers: cells whose catchment is at least `river_area_m2`. Each stamps a parabolic
   cross-section whose width and depth grow with the square root of the catchment; overlapping
   stamps keep the larger value. Lake beds are not cut.
4. Temperature and moisture as weights; classification by the first table row that covers a
   sample, with rock and water indices after the table.

**Tests.** In `euc_procgen_nodes_offline`: unit test
`the_flood_fills_a_hollow_to_its_spill_point_and_drains_every_cell`; in `tests/hydrology.rs`:
`hydrology_is_a_global_offline_node`, `a_pit_fills_to_its_rim_as_a_lake`,
`a_valley_gathers_a_river_that_grows_downstream_and_cuts_its_bed`,
`rain_weights_the_catchment_and_no_rain_makes_no_river`,
`the_resolution_changes_the_grid_not_the_metres`,
`nodes_downstream_of_hydrology_pass_the_tiling_gate`, `hydrology_output_is_pinned`. In
`euc_procgen` `tests/climate.rs`: `temperature_falls_with_height_and_changes_with_latitude`,
`moisture_adds_water_and_rain_and_dries_with_height`, `the_default_table_is_whittakers_diagram`,
`rock_and_water_follow_the_table_and_water_wins`, `a_custom_table_replaces_the_default`,
`a_bad_table_is_refused_with_the_row`, `weight_selects_one_biome`; the four new nodes also run
through `every_built_in_node_passes_the_tiling_gate`.

**Settings.** None.

**Done when.** `cargo test -p euc_procgen -p euc_procgen_nodes_offline` in debug and release;
`cargo run -p xtask -- ci`.

**Review.** The flood's order is total (level, then cell index); catchments are summed in a fixed
order; the biome table names no game's content; the global node's dependence on the region is
stated where a graph author will read it.

**Built (review).** Five nodes, as above. Choices:

- **Hydrology is one global, offline node.** Flow accumulation needs the whole catchment, so the node
  runs once over the requested region grown by its readers' margin, and tiled nodes read windows of
  its result. Its output depends on that region: the region's edge is where water leaves, and a
  catchment the edge cuts is smaller than the real one. A world bake asks for the whole world at
  once; a regional bake should ask for a region bounded by watersheds or accept the difference at
  its edge. A coarse global pass refined per tile (`GlobalThenTiled`) is the way past one piece
  holding the whole domain (limit: 2^28 samples), and is not built.
- **Lakes, flow and rivers in one node** because they share the flood; splitting them would run it
  three times. Flow directions come from the flood itself (each cell drains to the cell it was
  reached from), which routes water across flats and out of lakes without a second algorithm.
- **Rivers are masks and a cut bed, not splines.** The spec emits rivers as `SplineRoad`s of kind
  river; terrain has no spline type yet (TERR-07), and `PinType::SplineSet` has no data yet
  (PROC-09). The `rivers` mask and the flow field are what a later node traces splines from.
- **Climate values are masks.** There are two field pin types, height and mask, so temperature and
  moisture travel as weights over a range the node names (−10 to 30 °C by default). The biome table
  is then in weights, the same shape as Whittaker's diagram.
- **A biome map is a mask of indices**, turned into ordinary 0-or-1 masks by `biome.weight@1`. Hard
  edges are deliberate at this level: blending bands belong to the node that reads the weights
  (terrain layers, scatter density), and the spec's hand-off of layer weights and `ScatterRule`s to
  terrain waits for terrain's layers and foliage (TERR-05, TERR-08).
- **The default table** is Whittaker's diagram in ten biomes (generic geography, not a game's
  content); a graph can give its own rows. Rock (steep) and water follow the table as two more
  indices, water first.
- Not built: moisture from prevailing wind (rain shadow), which is a directional, non-local pass,
  and temperature from anything but altitude and latitude.

Still open:
- Person check (delegated, Decision Maker, 2026-11-21): approve the two pinned hydrology hashes in tests/hydrology.rs: met; hydrology_output_is_pinned passes in debug (ci-logs/done-sweep/main-ci-9a64816a.log L7236) and release (ci-logs/done-sweep/extra-b13-proc06.log:21, at efaf3d8f, with euc_procgen*, euc_math and euc_kernel unchanged to 9a64816a); the flood is ordered by total_cmp then cell index, catchments are summed in f64 in reverse flood order, and the node uses only + − × ÷, sqrt, ceil, min and max, single-threaded; its input is PROC-05's pinned noise. reviews/done-sweep/batch14-ruling-c.md C9. The `euc_procgen` release run is ci-logs/done-sweep/extra-b14.log:105 to :128.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch14-ruling-c.md` C9, with its person check met (delegated); the release run of `euc_procgen` is `ci-logs/done-sweep/extra-b14.log`:105 to :128 at 9a64816a (`tests/climate.rs` :110, `tests/nodes.rs` :120) and of `euc_procgen_nodes_offline` `ci-logs/done-sweep/extra-b13-proc06.log`:2 to :27; record `reviews/done-sweep/PROC-07.md`, on `main` 9a64816a (`ci-logs/done-sweep/main-ci-9a64816a.log`, "ci ok", no skips; the code was read at 9a64816a, and main to 54e23d2a changed docs only). Every dependency is `done`.

### PROC-08 Scatter nodes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PROC-07 | done |

**Goal.** Graphs can scatter props and foliage: evenly spaced points thinned by density and
exclusion masks and by other scatters, filtered by rules, and turned into placements with stable
ids, the same for any tiling.

**Read first.** Module spec: What to build items 7 and 15, Overrides and stable IDs, Invariants 3 and
5, Human review required (stable-ID rules). Code: `euc_procgen` `evaluator.rs` (`gather`),
`context.rs` (`hash_rng`), `gate.rs`.

**Change.** `euc_procgen`: new `src/points.rs` and `src/nodes/scatter.rs`; `PinData` gains point sets
and placements; the evaluator stitches them; `tests/scatter.rs`.

**API.**

```rust
// points.rs
pub struct OutputElementId(pub u64);
impl OutputElementId {
    pub fn in_cell(node: NodeStableId, x: i64, z: i64, index: u32) -> Self;
    pub fn derived(self, node: NodeStableId) -> Self;
}
pub trait Located: Clone + PartialEq { fn id(&self) -> OutputElementId; fn ground(&self) -> [f64; 2]; fn write_bits(&self, out: &mut Vec<u8>); }
pub struct ScatterPoint { pub id: OutputElementId, pub x: f64, pub z: f64, pub yaw: f32, pub scale: f32, pub variant: u32 }
pub struct Placement { pub id: OutputElementId, pub template: String, pub pos: [f64; 3], pub yaw: f32, pub scale: f32 }
pub struct SpatialSet<T: Located> { /* rect, resolution, items in canonical order */ }
pub type PointSet = SpatialSet<ScatterPoint>;
pub type PlacementSet = SpatialSet<Placement>;
impl<T: Located> SpatialSet<T> {
    pub fn new(rect: GridRect, resolution_m: f32, items: Vec<T>) -> Result<Self, ProcError>;
    pub fn empty(rect: GridRect, resolution_m: f32) -> Self;
    pub fn gather<'a>(rect: GridRect, resolution_m: f32, parts: impl IntoIterator<Item = &'a Self>) -> Result<Self, ProcError>;
    pub fn rect(&self) -> GridRect;  pub fn resolution_m(&self) -> f32;  pub fn bounds(&self) -> ([f64; 2], [f64; 2]);
    pub fn items(&self) -> &[T];     pub fn len(&self) -> usize;         pub fn is_empty(&self) -> bool;
    pub fn same_bits(&self, other: &Self) -> bool;  pub fn content_hash(&self) -> [u8; 32];
}

// node.rs
pub enum PinData { /* ... */ PointSet(Arc<PointSet>), Placements(Arc<PlacementSet>) }
impl NodeInputs<'_> { pub fn points(&self, pin: &str) -> Result<&PointSet, ProcError>; }

// nodes/scatter.rs
pub const MAX_SCATTER_CELLS: u64 = 1 << 26;
pub struct Poisson; pub struct Filter; pub struct Exclude; pub struct Merge; pub struct Place;
```

| Type | Inputs | Output | Parameters | Halo |
|---|---|---|---|---|
| `scatter.poisson@1` | optional `density`, `exclude` masks, `avoid` points | `points` | `spacing_m`, `rounds`, `density`, `exclude_level`, `avoid_radius_m`, `scale_min`, `scale_max`, `variants` | `(2 · rounds + 1) · spacing_m + avoid_radius_m` |
| `scatter.filter@1` | `points`, `mask` | `points` | `min`, `max`, `by_chance` | 0 |
| `scatter.exclude@1` | `points`, `other` | `points` | `radius_m` | `radius_m` |
| `scatter.merge@1` | `a`, `b` | `points` | — | 0 |
| `scatter.place@1` | `points`, optional `height` | `placements` | `templates`, `sink_m` | 1 sample |

**Steps.**
1. `SpatialSet`: elements inside a rectangle's world bounds, sorted by `z`, then `x`, then id, with
   unique ids. `gather` crops parts to a rectangle and merges them; the evaluator uses it wherever a
   reader needs a point set or placements across pieces.
2. Poisson: a lattice in world metres with cells `spacing / √2` across, one candidate per cell at a
   hashed position with a hashed priority. Candidates are dropped by density (by chance), by the
   exclude mask and near avoid points. Then per round, judged on the state the round began with: a
   live candidate with no live neighbour of higher priority within the spacing is kept; candidates
   within the spacing of a kept one die. A round's decision reaches two spacings, hence the halo.
3. A point's id is `OutputElementId::in_cell(node, cell x, cell z, 0)`; its rotation, scale and
   variant are hashed from the cell. A placement's id is its point's id derived with the place node.
4. Filter, exclude, merge and place.

**Tests.** Unit tests in `points.rs`:
`a_set_is_in_canonical_order_whatever_order_it_was_given`,
`elements_outside_not_finite_or_with_a_repeated_id_are_refused`,
`gather_stitches_parts_and_crops_to_the_rectangle`, `element_ids_depend_on_the_node_and_cell_only`.
In `tests/scatter.rs`: `points_keep_their_spacing_and_fill_the_region`,
`more_rounds_fill_more_and_never_break_the_spacing`,
`the_scatter_is_the_same_for_any_tiling_and_resolution`,
`a_point_set_stitched_from_a_window_is_the_whole_sets_window`,
`points_get_a_rotation_a_scale_and_a_variant`, `the_seed_moves_the_points_and_other_nodes_do_not`,
`a_density_mask_thins_the_scatter`,
`excluded_ground_and_the_surroundings_of_other_points_stay_empty`,
`ids_name_lattice_cells_and_survive_a_parameter_change`,
`a_spacing_too_fine_for_the_piece_is_refused`, `scatter_output_is_pinned`,
`filter_keeps_the_points_a_mask_allows`,
`exclude_drops_points_near_another_set_and_merge_joins_two`,
`place_puts_named_things_on_the_ground`. The five nodes also run through
`every_built_in_node_passes_the_tiling_gate`.

**Settings.** None.

**Done when.** `cargo test -p euc_procgen` in debug and release; `cargo run -p xtask -- ci`.

**Review.** No point depends on the tile it was computed in; ids are unique within a set and do not
contain the seed or the tile; nothing iterates a hashed container (the buckets are `BTreeMap`s).

**Built (review).** PROC-07 is done. Point sets, placements and five scatter
nodes. Choices:

- **Stable ids name a cell of the node's own lattice, not a tile and a local index.** The module spec
  derives an id from `(node, tile, local index)` with the index sorted by position. A tile is a
  setting (`procgen.tile_size_m`), so changing it would re-number every element, and a position-sorted
  index shifts when a neighbour appears or goes. Here an id is a hash of the node's stable id and the
  lattice cell the element came from: it survives a change of tile size, seed, density or masks, and
  changes only when the spacing (the lattice) or the node's id does. This is a change to the
  stable-ID rule, which the spec lists for human review.
- **A local-maximum Poisson scatter, not dart throwing.** Dart throwing and Bridson's algorithm grow
  outward from where they start, so a tile's result depends on the tile. Keeping the candidates that
  beat their neighbours' priority is a purely local rule: a fixed number of rounds has a fixed reach,
  and the tiling gate holds to the bit. Three rounds reach about 0.5 to 0.6 points per spacing²
  (Bridson reaches about 0.7).
- **The scatter is laid out in world metres**, so the same world rectangle gives the same points on a
  1 m and a 0.25 m lattice (masks aside). Masks are read at the sample whose square holds the point.
- **Placements name templates by text.** `Placement::template` is a name the bake resolves to an asset
  id (PROC-10); the spec's `cell` and `tags` fields are filled there too, from the world partition
  grid. Terrain has no persistent foliage input or `ScatterRule` yet (TERR-08), so the output here
  is the placement set itself; writing it as terrain's foliage input is the bake's (PROC-10).
- **`by_chance` filtering is decided by a hash of the point's id**, so the same points survive every
  run and in every tile.
- Not built: alignment to the ground's slope, clustering, and density by more than one mask (chain
  blends before the scatter).

Still open:
- Person check (delegated, Decision Maker, 2026-11-21): approve the stable-ID rule (ids from the node's lattice cell) against the module spec's "Overrides and stable IDs": met; approved, and the spec now describes it. OutputElementId::in_cell (points.rs:27 to :34) mixes only the node's stable id, the lattice cell and an index, never the seed or the tile; SpatialSet::new refuses a repeated id (points.rs:162); a kept element keeps its id and position through a density or scale change (ids_name_lattice_cells_and_survive_a_parameter_change, ci-logs/done-sweep/main-ci-cd2c9ecc.log L7196) and the scatter is the same for any tiling and lattice resolution (L7206; release ci-logs/done-sweep/extra-b15.log:253). Patches keyed by these ids are scoped by PROC-10. reviews/done-sweep/batch15-ruling-c.md C4.
- Person check (delegated, Decision Maker, 2026-11-21): approve the pinned scatter hash in tests/scatter.rs: met; scatter_output_is_pinned (229 points, 75593e45…15f66f4) passes in debug (ci-logs/done-sweep/main-ci-cd2c9ecc.log L7202) and release (ci-logs/done-sweep/extra-b15.log:248); the scene is one poisson node with no mask or noise, and its bits come from integer hashing (HashRng, mix64), IEEE + − × ÷ and floor, and BLAKE3 over canonical order, with powi(2) only in distance comparisons (filed as PROC-19). reviews/done-sweep/batch15-ruling-c.md C4.
- Carried to VER-23 (delegated review, Decision Maker, 2026-11-21): PROC-08: run scatter_output_is_pinned (euc_procgen tests/scatter.rs) on an ARM machine and on Windows; the pinned hash must hold there.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch15-ruling-c.md` C4, with both person checks met (delegated), the module spec's stable-ID rule updated, the cross-OS hash run carried to VER-23, and PROC-18 and PROC-19 filed; its release run is `ci-logs/done-sweep/extra-b15.log`:98 to :263; record `reviews/done-sweep/PROC-08.md`, on `main` cd2c9ecc (`ci-logs/done-sweep/main-ci-cd2c9ecc.log`, "ci ok", no skips; the code was read at cd2c9ecc). Every dependency is `done`.

### PROC-09 Spline and highway nodes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PROC-05, TERR-07 | done |

**Goal.** A graph routes highways between anchor points over its height field and returns them
as splines that carry what a terrain spline is drawn through (control points with a width and a
bank) and what the bake needs to style them (kind, tag, lanes, speed). Any node can read the
splines whole, whatever tile it runs in, and draw them into a mask for scatter, biomes or
erosion to read. Turning the splines into terrain's `SplineRoad`s is PROC-20.

**Read first.** Module spec: "Road networks" (step 1, highways), "Evaluation model" (global
nodes), invariants 1 to 5. Terrain spec "Splines" and TERR-07 in
[terrain-foliage.md](terrain-foliage.md) (`SplineRoad`, `SplinePoint`, `SplineKind`,
`MAX_SPLINE_POINTS`, `MAX_SPLINE_WIDTH_M`). PROC-07 (`terrain.hydrology@1`, a global offline
node) and PROC-08 (`PointSet`, `OutputElementId`) above. `euc_procgen` `node.rs`,
`evaluator.rs` (`gather`), `ddc.rs`, `gate.rs`.

**Change.** `euc_procgen`: `src/splines.rs` (new), `PinData::SplineSet` with
`NodeInputs::splines`, the evaluator's gather, the gate's `same_bits` and the proc DDC's entry
format for it, `src/nodes/roads.rs` (new: `points.anchors@1`, `mask.splines@1`),
`tests/roads.rs` (new), `tests/nodes.rs` (the two nodes in the registry list and the gate).
`euc_procgen_nodes_offline`: `src/highway.rs` (new: `road.highway@1`), `tests/highway.rs`
(new). No new crate, dependency, layer edge or setting.

**API.**

```rust
// euc_procgen, splines.rs
pub enum SplineClass { Road, River, Path, Rail }          // terrain's SplineKind, one for one
pub struct SplineVertex { pub pos: [f64; 3], pub width_m: f32, pub bank_rad: f32 } // terrain's SplinePoint
pub struct GenSpline {
    pub id: OutputElementId, pub class: SplineClass, pub tag: String,
    pub lanes_each_way: u8, pub speed_limit_mps: f32, pub points: Vec<SplineVertex>,
}
impl GenSpline { pub fn bounds(&self) -> ([f64; 2], [f64; 2]); pub fn length_m(&self) -> f64; pub fn max_width_m(&self) -> f32; }
pub struct SplineSet { /* rect, resolution, splines in id order */ }
impl SplineSet {
    pub fn new(rect: GridRect, resolution_m: f32, splines: Vec<GenSpline>) -> Result<Self, ProcError>;
    pub fn empty(rect: GridRect, resolution_m: f32) -> Self;
    pub fn reaches(spline: &GenSpline, rect: GridRect, resolution_m: f32) -> bool;
    pub fn gather<'a>(rect: GridRect, resolution_m: f32, parts: impl IntoIterator<Item = &'a Self>) -> Result<Self, ProcError>;
    pub fn rect, resolution_m, splines, len, is_empty, same_bits, content_hash;
}
// node.rs
pub enum PinData { /* …, */ SplineSet(Arc<SplineSet>) }
impl NodeInputs<'_> { pub fn splines(&self, pin: &str) -> Result<&SplineSet, ProcError>; }

// euc_procgen_nodes_offline, highway.rs
pub const MAX_ROUTING_CELLS: u64 = 1 << 24;
pub const MAX_HIGHWAY_POINTS: usize = 4096;              // terrain's MAX_SPLINE_POINTS
pub struct Highway;                                       // road.highway@1
pub fn turn_radius(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64;
pub fn grade_profile(ground: &[f64], gaps: &[f64], grade: f64) -> Vec<f64>;
```

Nodes:

| Node | Scope | Inputs | Output | Parameters |
|---|---|---|---|---|
| `points.anchors@1` | tiled, runtime | — | `points` | `points`: a list of `[x, z]` in world metres |
| `mask.splines@1` | tiled, runtime | `splines` | `mask` | `widen_m`, `falloff_m`, `tag` |
| `road.highway@1` | global, offline | `height`, `anchors`, optional `avoid` | `splines` | `step_m` 16, `max_grade` 0.06, `grade_weight` 4, `avoid_weight` 20, `width_m` 14, `lanes_each_way` 2, `speed_limit_mps` 30, `min_radius_m` 250, `spacing_m` 20, `tag` `"highway"` |

**Steps.**
1. `SplineSet`: splines kept whole and in id order; a set over a rectangle holds the splines
   whose bounds (with their width) reach it. Gathering over a rectangle takes, from every part
   it meets, the splines that reach it, once each. A node reading splines over its piece grown
   by its halo therefore sees every spline that can reach that piece, cut by nothing.
2. `points.anchors@1`: a designer's list of points; a piece holds those inside it. An anchor's
   id is from the node and its place in the list, so moving it keeps its id.
3. `road.highway@1`: anchors joined by a minimum spanning tree on straight-line distance (ties
   by anchor order); each link routed by A* over a lattice of `step_m` cells with 16 moves
   (knight moves give turns under 45°), costing `length · (1 + grade_weight · (grade /
   max_grade)² + avoid_weight · avoid)`, never entering or crossing ground where `avoid` is 1;
   the route simplified (Douglas-Peucker, half a cell, never across blocked ground), cut into
   stretches at most `spacing_m` long, and relaxed where three control points turn tighter than
   `min_radius_m` (never onto blocked ground); the ends exactly on the anchors. Heights are the
   mean of the highest profile under the ground and the lowest over it that climb at most
   `max_grade` between control points, so cut and fill balance. Ids from the node and the two
   anchor ids. Plain `f64` arithmetic and square roots only.
4. `mask.splines@1`: per sample, the largest of each nearby segment's value: 1 within half
   the width plus `widen_m` of the centre polyline (width linear along a segment), then a
   smoothstep to 0 over `falloff_m`. Its halo is `widen_m + falloff_m`, so the gathered splines
   are all that can reach a sample.
5. The evaluator gathers and stitches spline sets, the gate compares them, and the proc DDC
   stores them (a new kind of `PinData` does not compile until the entry format has it).

**Tests.** `euc_procgen_nodes_offline/tests/highway.rs`:
`highways_join_every_anchor_within_the_grade_and_the_radius` (four towns on hills: three
highways, every town an end, no two control points steeper than `max_grade`, no turn tighter
than `min_radius_m`, the parameters carried), `a_route_goes_around_a_wall_through_its_gap`,
`anchors_with_no_way_between_them_fail_with_the_reason`,
`highways_and_their_mask_pass_the_tiling_gate` (three tile sizes, 0 and 7 workers),
`highway_ids_survive_a_reseed`; unit tests for the grade profile, simplification and
resampling, and relaxation. `euc_procgen/tests/roads.rs`:
`the_spline_mask_covers_the_width_and_falls_off_beside_it` (exact values at the edge, mid
falloff and round the end; the tag filter), `the_spline_mask_passes_the_tiling_gate`,
`a_reader_in_one_tile_sees_whole_splines`,
`anchors_are_placed_where_the_list_says_with_ids_from_their_place_in_it`;
`tests/nodes.rs` runs both new built-in nodes through the every-node gate. Unit tests:
`splines.rs` (order, refusals, gather keeps whole splines), `ddc.rs` (a spline set round-trips).

**Settings.** None.

**Done when.** `cargo test -p euc_procgen -p euc_procgen_nodes_offline`,
`cargo run -p xtask -- check-deps` and `cargo run -p xtask -- ci` pass.

**Review.** No spline is cut at a tile edge; a mask over any tiling is the same bits. The
highway reads nothing but its inputs and parameters and uses no transcendental function. No
route crosses ground where `avoid` is 1.

**Built (review).** As above. Split: PROC-09 is the routing and the generated spline value; the
conversion of generated splines into terrain's `SplineRoad`s (lanes, profile, layers, world
spline ids, bank) is the new outline PROC-20, because it needs a crate edge from procgen to
terrain that `engine/layers.ron` (a protected file) does not have. Provisional on: TERR-07's
spline data, which this WP does not change. Choices made here, for a person to confirm:
- **A procgen spline value, not terrain's type.** `euc_procgen` does not depend on
  `euc_terrain`; `GenSpline` carries the same control-point data (position, width, bank, kind)
  one for one, plus a tag, lanes and speed the bake styles a road from. Terrain's spline format
  and the road data payload navigation reads (NAV-06) are untouched.
- **Splines are never cut.** A spline set holds every spline that reaches its rectangle, whole.
  Readers see the same lines in any tile; the cost is that a long road is copied into each
  piece that reads it (as `Arc`ed sets, gathered per piece).
- **A spanning tree of anchors.** Every anchor is joined and no link is duplicated. A designer
  who wants a ring or a particular link adds anchors or runs a second highway node.
- **Global and offline.** Routing needs the whole region; `road.highway@1` is a `Global` node in
  the offline crate, so its result depends on the region asked for, as hydrology's does.
  Request the whole world's domain when baking roads.
- **The lattice route is the cheapest on the lattice**, not in the continuum; `step_m` trades
  route quality against time (`MAX_ROUTING_CELLS` cells per run).
- **Radius before ground.** The radius relaxation and simplification never move the line onto
  blocked ground; near a block the radius can stay tighter than `min_radius_m`. Away from
  blocks every turn meets it (tested).
- **No bank yet.** Superelevation from curvature needs an arctangent; that is left to PROC-20,
  where terrain's `det::soft` maths is available.

Still open:
- PROC-20: generated splines into `SplineRoad`s, and the crate edge for it.
- Arterials and streets (tensor fields, module spec step 5f) are PROC-27; PROC-13 builds the city layout over given roads.
- Rivers as splines from `terrain.hydrology@1` are not built.

Still open:
- Carried to PROC-26 (delegated review, Decision Maker, 2026-11-28): `reviews/done-sweep/retro-PROC-09.md` S1, the end stretches to the anchors are not checked against `avoid`.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23 after PROC-12's preview exists, reviews/done-sweep/batch27-ruling-B.md P-PROC-09a. Look at highways on a reference terrain once a preview exists (PROC-12) and tune the defaults
  (`grade_weight`, `step_m`, `min_radius_m`).
- Person check (delegated, Decision Maker, 2026-11-28): met, reviews/done-sweep/batch27-ruling-B.md P-PROC-09b. `cargo-deny` and Miri were not run in the container; the eucalyptus MCP server did not
  connect, so the task board was not updated.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-B.md`, with #588 retro-reviewed (`reviews/done-sweep/retro-PROC-09.md`; S1 filed as PROC-26); cargo-deny and Miri met (P-PROC-09b); carry: the highway look to VER-23 after PROC-12; record `reviews/done-sweep/PROC-09.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### PROC-10 Bake pipeline, provenance and overrides

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | PROC-04, ADB-06 | done |

**Goal.** A bake runs a graph over a region with a seed and writes chosen output pins as files:
the bytes are the same on any machine, worker count and tile size, a bake whose inputs did not
change is a cache hit, and a manifest beside the files records which graph (path and content
hash), seed, resolution, region, exposed parameters, node types, node keys and override file
produced each one. A person's edits to generated elements (move, delete, replace, lock) are
patches keyed by the output pin and the element's `OutputElementId`, which a re-bake cannot
renumber; a re-bake applies them again, and a patch whose element is gone, or whose id now
names an element far from where the patch was made, is reported with the nearest element as a
suggestion and is not applied. Gate: the override survival test.

**Split.** The outline is L. This WP is the bake itself, in procgen's own baked formats, with
the manifest, the overrides and the orphan report. Writing outputs as other modules' source
assets (terrain heights and layer weights, foliage placements; PROC-20's roads) needs a crate
edge to `euc_terrain` and is **PROC-21**. Recording baked files in the asset database (the
`Origin::Procedural` fields the spec asks for, registration and approval) and running a bake
as an asset-pipeline processor are **PROC-22**. Source assets as graph inputs (painted masks,
stamps) and field overrides (hand sculpts on a generated height field) and lock regions are
**PROC-23**. All three are outlines below.

**Read first.** Module spec: "Pipeline from intent to streamed content", "Overrides and stable
IDs", "Data formats and schemas" (override patches, baked outputs), invariants 1, 5 and 7,
module rules 1 to 4 above. PROC-04 (the proc DDC; why it is not a `CookStep`) and PROC-08
(the stable-id rule) above. `euc_ddc` `step.rs` (`CookStep`, `StepRunner::run`,
`double_cook`; APIPE-09's Strict contract) and a cook step built on it
(`euc_tilemap_cook/src/cook.rs`). `euc_asset_db` `provenance.rs` (`Origin::Procedural`,
`ProvenanceEntry`). TERR-08's note that procgen writes terrain's inputs (the edge runs from
the bake to terrain, never back).

**Change.**
- New crate `engine/crates/world/euc_procgen_bake` (L3, side `tool`, ships no: tools and the
  cook farm link it, a game never does): `src/spec.rs` (the bake file), `src/sets.rs` (baked
  element values and the `.procset.ron` and `.procfield` formats), `src/overrides.rs` (patches,
  applying them, the report), `src/manifest.rs` (provenance), `src/bake.rs` (the cook step and
  `Baker`), `tests/bake.rs`, `tests/overrides.rs`.
- `engine/layers.ron`: the crate at L3 and the peer edge `("euc_procgen_bake", "euc_procgen")`
  (protected: a person approves). Its other dependencies (`euc_ddc`, `euc_kernel`,
  `euc_asset_db`) are lower layers.
- `engine/Cargo.toml`: the member and the workspace dependency. No new third-party crate.

**API.**

```rust
// spec.rs: `<name>.procbake.ron`
pub struct BakeSpec {
    pub version: u32, pub name: String,
    pub graph: String,                 // content path of the .procgraph.ron
    pub seed: u64, pub resolution_m: f32, pub region: GridRect,
    pub exposed: Params,               // values for the graph's exposed parameters
    pub outputs: Vec<BakeOutput>,
}
pub struct BakeOutput { pub name: String, pub pin: PinRef, pub drift_m: f64 /* default 16 */ }
impl BakeSpec { pub fn from_ron(&str) -> Result<Self, BakeError>; pub fn to_ron(&self) -> String; pub fn check(&self) -> Result<(), BakeError>; }

// sets.rs
pub struct ElementId(pub u64);                         // OutputElementId, written as 16 hex digits
pub struct BakedPoint { id, x, z, yaw, scale, variant }
pub struct BakedPlacement { id, template, pos, yaw, scale, up }
pub struct BakedSpline { id, class, tag, lanes_each_way, speed_limit_mps, points }
pub enum BakedElements { Points(Vec<BakedPoint>), Placements(Vec<BakedPlacement>), Splines(Vec<BakedSpline>) }
pub struct BakedSet { pub version: u32, pub rect: GridRect, pub resolution_m: f32, pub elements: BakedElements }
impl BakedSet { pub fn from_pin(&PinData) -> Option<Self>; pub fn to_pin(&self) -> Result<PinData, BakeError>; to_ron, from_ron }
pub struct BakedField { pub kind: FieldKind, pub resolution_m: f32, pub field: Field }
impl BakedField { pub fn encode(&self) -> Vec<u8>; pub fn decode(&[u8]) -> Result<Self, BakeError>; }

// overrides.rs: `<name>.procoverrides.ron`, beside the bake file
pub struct OverrideSet { pub version: u32, pub bake: String, pub patches: Vec<Patch> }
pub struct Patch { pub pin: PinRef, pub element: ElementId, pub at: [f64; 3], pub op: PatchOp }
pub enum PatchOp {
    Move { pos: [f64; 3], yaw: Option<f32>, scale: Option<f32> },
    Delete,
    Replace { template: String },
    Lock(LockedElement),               // the element's whole value, kept as it is
}
pub struct OverrideReport { pub applied: u32, pub issues: Vec<PatchIssue> }
pub struct PatchIssue { pub pin: PinRef, pub element: ElementId, pub issue: Issue }
pub enum Issue {
    Orphan { nearest: Option<Nearest> },             // the id is gone
    Drifted { generated_at: [f64; 3], distance_m: f64, nearest: Option<Nearest> },
    OutsideRegion, WrongKind, NoSuchOutput,
    LockedOrphan,                                    // a lock keeps what generation no longer makes
}
pub struct Nearest { pub element: ElementId, pub at: [f64; 3], pub distance_m: f64 }

// manifest.rs: `bake.manifest.ron`
pub struct BakeManifest {
    pub version: u32, pub bake: String, pub step: String, pub step_version: u32,
    pub graph: String, pub graph_hash: String, pub seed: u64, pub resolution_m: f32,
    pub region: GridRect, pub exposed: Params, pub overrides_hash: String,
    pub nodes: Vec<ManifestNode>,          // every node an output reads: id, type@version, key
    pub outputs: Vec<ManifestOutput>,      // name, file, pin, node type, node key, file hash, elements, patched
    pub overrides: OverrideReport,
}

// bake.rs
pub const BAKE_STEP: &str = "euc.procgen.bake";
pub const BAKE_STEP_VERSION: u32 = 1;
pub const MANIFEST_FILE: &str = "bake.manifest.ron";
pub struct Baker<'a> { /* runner, registry, proc DDC, eval config */ }
impl<'a> Baker<'a> {
    pub fn new(runner: &'a StepRunner, registry: &'a NodeRegistry) -> Self;
    pub fn with_proc_ddc(self, ddc: Arc<ProcDdc>) -> Self;
    pub fn with_config(self, config: EvalConfig) -> Self;
    pub fn bake(&self, spec: &BakeSpec, graph: &ProcGraph, overrides: &OverrideSet) -> Result<BakeResult, BakeError>;
    pub fn double_cook(&self, spec: &BakeSpec, graph: &ProcGraph, overrides: &OverrideSet) -> Result<bool, BakeError>;
}
pub struct BakeResult { pub files: Vec<BakedFile>, pub manifest: BakeManifest, pub cache_hit: bool }
pub struct BakedFile { pub path: String, pub bytes: Vec<u8>, pub hash: [u8; 32] }
impl BakeResult { pub fn file(&self, path: &str) -> Option<&BakedFile>; pub fn provenance(&self, licence: &str) -> Vec<(String, ProvenanceEntry)>; }
```

**Steps.**
1. **The bake file.** A `BakeSpec` names one bake: the graph by content path, the seed, the
   lattice resolution and region, the exposed parameter values, and the outputs, each an output
   pin and the file name it is written to. `check` refuses an empty name, a bad file name, two
   outputs with one name or one pin, an empty region and a resolution that is not positive.
2. **A cook step.** `euc.procgen.bake@1` is a Strict `CookStep` whose inputs are the graph
   without its editor layout (RON), the bake file, the override file, and the `name@version`
   of every node type the graph uses (the code the bytes come from). Inside the step the graph
   is compiled with the bake's resolution and exposed values, evaluated offline on a job system
   of `ctx.workers()` threads with a fresh memory cache and, if given, the proc DDC behind it;
   the requested pins come back stitched over the region. The proc DDC changes no output
   (PROC-04), so it is not an input. The tile size is not an input either: output does not
   depend on it (PROC-03's gate), and a test holds that.
3. **Overrides.** Patches are refused at load when two name one element or the file names
   another bake. For each element-set output, in patch order (sorted by pin then id): a patch
   for a pin the bake does not write is `NoSuchOutput`; `Move` and `Replace` on splines and
   `Replace` on points are `WrongKind`; a `Lock` always holds (its value replaces the generated
   element, or is put back when generation no longer makes it, reported as `LockedOrphan`).
   Any other patch whose id is missing is an `Orphan`, and one whose generated element is more
   than the output's `drift_m` from the patch's `at` is `Drifted` (the id survives but now names
   another place: a spacing change re-lays the lattice); neither is applied, and both carry the
   nearest element of the same output to `at` as the suggestion (ties by id). A `Move` outside
   the region is `OutsideRegion`. The patched set goes through `SpatialSet::new` or
   `SplineSet::new`, so its order is canonical and its ids unique.
4. **Formats.** Element sets are `.procset.ron`: the rectangle, the resolution and every element
   with its id as 16 hex digits, in canonical order, every float written so it reads back to
   the bit. Height fields and masks are `.procfield`: a 40-byte little-endian header (`EPFD`,
   version, kind, resolution, rectangle) and the samples as `f32`. Scalars and seeds are not
   bakeable outputs. These are procgen's own source formats; other modules' formats are PROC-21.
5. **Manifest.** `bake.manifest.ron` holds the provenance: the bake, the step and its version,
   the graph path and content hash, the seed, resolution, region and exposed values, the
   override file's hash, every node an output reads (stable id, type and version, node key), and
   per output the file, its pin, the node type and key that made it, the file's BLAKE3, the
   element count and how many patches touched it; then the override report. No clock, path on
   disk or machine name. `BakeResult::provenance` gives an `Origin::Procedural { graph, seed }`
   `ProvenanceEntry` for every baked file (graph id from its content path); the date in it is
   the asset database's, not part of the bake.
6. **Results.** The step's output is one bundle (the files, in a fixed order); `Baker` splits it
   and returns the files, the manifest and whether the bake was a cache hit. Patch issues are
   also the step's warnings. `double_cook` bakes twice past every cache (no proc DDC), on one
   worker and on the runner's, and says whether the bytes matched.

**Tests.** `tests/overrides.rs` (the gate), on a graph of built-in nodes (noise height, a
poisson scatter, placements on the ground, a spline from anchors):
`overrides_survive_a_rebake` (move, delete, replace and lock patches hold through a reseed and
through a density change; a deleted element stays deleted), `a_patch_whose_element_is_gone_is_an_orphan_with_the_nearest_suggestion`,
`a_spacing_change_that_keeps_an_id_in_another_place_is_drifted_not_applied`,
`a_lock_keeps_an_element_generation_no_longer_makes`,
`patches_of_the_wrong_kind_or_for_another_output_are_reported`,
`a_bad_override_file_is_refused` (two patches on one element, another bake's file).
`tests/bake.rs`: `a_bake_is_the_same_bytes_for_any_worker_count_and_tile_size` (with and without
overrides; the double cook agrees), `a_second_bake_is_a_cache_hit_and_any_input_change_misses`
(the seed, an exposed value, the region, the outputs, a node parameter; moving a node on the
editor canvas is a hit; a re-bake after an override edit reads every graph piece from the proc
DDC),
`the_manifest_records_what_made_each_file`, `baked_files_read_back_to_the_pins_they_came_from`,
`the_provenance_entries_name_the_graph_and_seed`, `a_bad_bake_file_is_refused`. Unit tests:
`spec.rs` (RON round trip, checks), `sets.rs` (every element kind and the field round-trip to
the bit; a damaged field file is refused), `overrides.rs` (nearest-element ties).

**Settings.** None. The drift tolerance is per output in the bake file, because it follows the
scatter's spacing, which differs per graph; the tile size is `procgen.tile_size_m`, read by the
caller into `EvalConfig` as before.

**Done when.** `cargo test -p euc_procgen_bake`, `cargo run -p xtask -- check-deps`,
`check-server` and `cargo run -p xtask -- ci` pass.

**Review.** A bake reads nothing but its declared inputs: no clock, environment, file system or
hashed-container order, and the same bytes come out for any worker count and tile size. A patch
is never applied to an element other than the one it was made on: a missing or moved id is
reported, not guessed. Every baked file is named in the manifest with what made it.

**Built (review).** As above, in the new crate `euc_procgen_bake`, with one fix in
`euc_procgen` the bake's cache test found (below). Provisional on: PROC-04 (review), whose proc
DDC the bake reads node results from, and ADB-06 (review); `Origin::Procedural` is used as it
is. Choices made here, for a person to confirm:
- **A crate of its own, tool side.** The bake writes source files, reads the asset database's
  provenance types and will hold the writers into terrain's formats (PROC-20, PROC-21); a game
  links `euc_procgen` for runtime generation and should not carry any of that. It sits at L3
  with one peer edge, to `euc_procgen`; its other dependencies are lower layers. The edge to
  `euc_terrain` comes with PROC-20 or PROC-21, from this crate, never from terrain to procgen.
- **The bake is a Strict `CookStep`; the proc DDC sits under it.** The step's inputs are the
  graph without its layout, the bake file and the override file, so a bake whose inputs did not
  change is one cache read, and the runner's double cook checks the bytes across worker counts.
  PROC-04 decided node pieces are not a step (pruned inputs); the bake is the level where whole
  inputs are known. Code is not an input: a node that changes its output must bump its
  `@version` (the module's known trap), which changes the graph text. Re-baking after an
  override edit misses the step but reads every graph piece from the proc DDC (tested).
- **Patches are keyed by output pin and element id, and checked against where they were made.**
  Ids come from a node's lattice cell (PROC-08), so a spacing change can keep an id and move it
  to another place; every patch records `at`, and a patch whose id now stands further than the
  output's `drift_m` is reported `Drifted`, not applied. Distances are along the ground, so a
  height change is never drift. A spline's place is its first control point.
- **A lock holds the whole value** and is applied even when generation no longer makes the
  element (reported `LockedOrphan`), which is how a person keeps something through a large
  upstream edit. Move, replace and delete on a missing element are orphans with the nearest
  element of the same output as the suggestion; nothing is re-attached automatically.
- **procgen's own formats first.** `.procset.ron` (one element per line, ids as hex, floats
  that read back to the bit, diff-friendly) and `.procfield` (a 40-byte header and raw `f32`).
  Terrain source tiles, foliage placements and road splines are other modules' formats and
  need the terrain edge (PROC-20, PROC-21). The override file is `<bake>.procoverrides.ron`,
  not the spec's `overrides.ron`, so that several bakes can share a folder.
- **Provenance is a manifest, plus `Origin::Procedural` entries.** The manifest is part of the
  bake (deterministic, in version control) and holds what the asset database's
  `Origin::Procedural { graph, seed }` cannot yet: the graph hash, each output's node and key,
  the override hash and the step version. Extending `Origin::Procedural` (the spec's interface
  request) and recording the entries in the database are PROC-22. No engine version is
  recorded: the step version and the node versions are what change the bytes, and an engine
  version would churn golden hashes on every release.
- **Drift is a bake-file field, not a setting:** it follows a graph's scatter spacing.
- **Fixed in `euc_procgen` (PROC-04's entry format):** a point-set entry asked 40 bytes per
  point when a point takes 36, so a point set that was most of its entry was refused on read
  and recomputed every time (output was never wrong; the cache just missed).
  `a_set_of_the_smallest_elements_round_trips_alone` fails without the fix. The format is
  unchanged, so `PROC_DDC_VERSION` stays 2.

Still open:
- PROC-21, PROC-22 and PROC-23 (below); PROC-20 now names this crate for its edge.
- `procgen.explain` and `procgen.orphans` (PROC-12) can read the manifest and the report.
- Overrides on fields, and patches made in the studio (the editor writes `OverrideSet` with
  `upsert`; the studio is another repository).

Person check:
- (Delegated, Decision Maker, 2026-11-28: met, architect sign-off below, reviews/done-sweep/batch30-ruling.md Q7.) `engine/layers.ron` (protected): the `euc_procgen_bake` row at L3 and the peer edge
  `("euc_procgen_bake", "euc_procgen")`.
- (Delegated, Decision Maker, 2026-11-28: decided as built, reviews/done-sweep/batch30-ruling.md P9 (addendum); a later change to any of them needs a version bump and its own review.) The file formats (`.procset.ron`, `.procfield`, `.procoverrides.ron`, `bake.manifest.ron`)
  and `BAKE_STEP_VERSION = 1`: changing any of them changes every baked file.
- (Delegated, Decision Maker, 2026-11-28: decided as built, reviews/done-sweep/batch30-ruling.md P9 (addendum).) The drift rule (`drift_m`, default 16 m, ground distance) and that locks re-insert.
- `cargo-deny` and Miri were not run in the container; the eucalyptus MCP server did not
  connect, so the task board was not updated.

Architect sign-off (delegated, Decision Maker, 2026-11-28, standing instruction cmsg_01LTfZgig7JEGHXLqUk7Vi14Mvgt6pMUEiwt1YzedS1BPg): `engine/layers.ron` `"euc_procgen_bake": 3` and `("euc_procgen_bake", "euc_procgen")` (8c0e197d), approved, reviews/done-sweep/retro-b30-prs.md PROC-10.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch30-ruling.md` row 1; the file formats, `BAKE_STEP_VERSION = 1` and the drift rule decided as built (P9); record `reviews/done-sweep/PROC-10.md`, on the full ci at 48fbb704 (`ci-logs/done-sweep/main-ci-48fbb704.log`, every step through the determinism double run, and `ci-logs/done-sweep/main-ci-48fbb704-tail.log`, miri to cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips) and the full ci at the marking PR's head, which the PR cites. Every dependency is `done`.

### PROC-11 P4 reference world graph

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PROC-08, PROC-09, PROC-10 | done |

**Goal.** One reference world, engine test content with no game's names, lore or assets, that
runs every P4 open-world feature of this module end to end and pins the result: a graph
(`pg_valley`) builds macro terrain from noise, erodes it, fills lakes and cuts rivers, classifies
biomes, routes highways between four towns around the water, and scatters trees and boulders
off the roads and water; a bake (`pg_valley_1km`, 1 km² at 1 m, 64 leaf cells of the default
world grid) writes it, with a small override file, into terrain's source tiles, layers, foliage
placements and roads; the terrain cook turns that into tiles, road data and foliage cells, and
those become world partition payloads that stream. Golden hashes of every stage are checked in
beside the content, so a change anywhere upstream (a node, the bake, a writer, the cook) shows
as a reviewed golden change. Benches and gates in other modules load the same world through
one function rather than building their own. Small enough for CI: one cold bake of the whole
world takes seconds, not minutes.

**Read first.** Module spec: "Pipeline from intent to streamed content", "Terrain stages",
"Road networks", "Testing and acceptance criteria" (golden and determinism rows), "Everything
needed to be fully operational" (test data: seeded reference worlds), "Human review required"
(golden changes), invariants 1, 5 and 7. PROC-05 to PROC-09 (the nodes), PROC-10 (the bake,
overrides, manifest), PROC-20 and PROC-21 (writers into terrain), PROC-22 (provenance),
PROC-23 (overrides format 2), PROC-24 (one height per anchor) above. Terrain build spec TERR-02
(payload kinds), TERR-07 (roads, junctions, road data), TERR-08 (`FoliageScatter`,
`with_placements`). World partition: `euc_world` `GridDesc::default` and `CellStreamer`,
`euc_world_cook::ManifestBuilder`. `engine/content/manifest.ron` and `xtask` `content.rs` (what
may live under `engine/content/`). The `EUC_BLESS=1` golden convention
(`euc_nav_build/tests/lanes.rs`).

**Where each half lives.** The content (graph, bake file, override file, goldens) is engine
test content under `engine/content/world/reference/`, listed in the content manifest; it is
`.ron` text only, no baked output is checked in (the bake makes ~25 MB of fields; the goldens
pin it). The code that loads, bakes and cooks it is `euc_procgen_bake::reference`, which
already depends on everything it needs (`euc_procgen`, `euc_terrain`, `euc_terrain_cook`,
`euc_world`): no new crate, dependency or layer edge. The offline nodes the graph uses
(erosion, hydrology, highways) are registered by the caller into the registry it passes, so the
bake crate does not gain an edge to `euc_procgen_nodes_offline`; the tests take it as the
existing dev-dependency, and streaming in the test takes `euc_world_cook` and `euc_ecs` as
dev-dependencies (not layer edges).

**Change.**
- `engine/content/world/reference/` (new): `pg_valley.procgraph.ron`,
  `pg_valley_1km.procbake.ron`, `pg_valley_1km.procoverrides.ron`, `pg_valley_1km.golden.ron`.
- `engine/content/manifest.ron`: the `world/reference/` entry with its origin.
- `euc_procgen_bake`: `src/reference.rs` (new), `src/lib.rs` (the module), `Cargo.toml`
  (dev-dependencies `euc_world_cook`, `euc_ecs`), `tests/reference.rs` (new, the gate).
- The module spec's Implementation status and "Everything needed" test data line,
  `progress.md`.

**API.**

```rust
// euc_procgen_bake::reference
/// Content paths, relative to `engine/content/`.
pub const REFERENCE_GRAPH: &str = "world/reference/pg_valley.procgraph.ron";
pub const REFERENCE_BAKE: &str = "world/reference/pg_valley_1km.procbake.ron";
pub const REFERENCE_OVERRIDES: &str = "world/reference/pg_valley_1km.procoverrides.ron";
pub const REFERENCE_GOLDEN: &str = "world/reference/pg_valley_1km.golden.ron";
/// The node types the graph uses that live in `euc_procgen_nodes_offline`.
pub const OFFLINE_NODE_TYPES: [&str; 4];
/// The text of each content file, as built into the crate: (content path, text).
pub fn reference_files() -> [(&'static str, &'static str); 4];

pub struct ReferenceWorld {
    pub graph: ProcGraph, pub spec: BakeSpec, pub overrides: OverrideSet,
    pub grid: GridDesc,                     // GridDesc::default(): 128 m leaves
    pub foliage_types: Vec<FoliageType>,    // broadleaf, conifer, boulder, grass
    pub foliage_rules: Vec<ScatterRule>,    // terrain's own ground scatter: grass on meadow
}
impl ReferenceWorld {
    pub fn load() -> Result<Self, BakeError>;
    /// `registry` holds `euc_procgen::nodes` and `euc_procgen_nodes_offline`.
    pub fn bake(&self, runner: &StepRunner, registry: &NodeRegistry) -> Result<BakeResult, BakeError>;
    /// The bake written into an empty world and cooked: source tiles with the roads conformed,
    /// cooked tiles, far tiles, road curves, junctions, road data and foliage cells.
    pub fn cook(&self, bake: &BakeResult) -> Result<ReferenceCook, BakeError>;
}
pub struct ReferenceCook {
    pub terrain: TerrainBake, pub sources: SourceSet,
    pub tiles: Vec<HeightfieldTile>, pub far: Vec<HeightfieldTile>,
    pub roads: Vec<RoadCurve>, pub junctions: Vec<Junction>, pub road_data: Vec<RoadCellData>,
    pub foliage: Vec<FoliageCellData>,
}
impl ReferenceCook {
    /// Every streamed payload: (cell, payload kind name, bytes), ascending by cell then kind.
    pub fn payloads(&self) -> Vec<(CellId, &'static str, Vec<u8>)>;
}
/// The golden text: every baked file's BLAKE3, the terrain record's, and one BLAKE3 per cooked
/// stage (tiles, far tiles, road data, foliage), with element and cell counts.
pub fn golden_text(bake: &BakeResult, cook: &ReferenceCook) -> String;
```

**Steps.**
1. **The graph.** Built-in and offline nodes only, no test nodes: fBm minus ridged noise for
   a valley network; thermal then hydraulic erosion (few iterations: CI); hydrology (lakes,
   rivers, carved height); slope, temperature (cooler north and up), moisture (near water,
   from a rain noise), `biome.classify@1` with a three-row table (meadow, forest, alpine) plus
   rock and water, and a weight mask per biome; four towns as anchors and `road.highway@3`
   (`@2` until PROC-26) kept off the water; the highways drawn into a mask, joined with the water as the scatter's
   exclude mask; trees (density from forest weight and an exposed `tree_density`, clustered)
   and boulders (density from slope, kept off the trees), placed on the ground. Every
   parameter is a plain number: no game's names.
2. **The bake.** Seed fixed, 1 m, the region one sample past 1024 m square around the origin
   (so it covers 8 × 8 leaf cells of the default grid, PROC-21's rule); outputs: the height
   (`Heights`), five biome weights (`Layer` 1 to 5), towns (a plain set), highways
   (`Splines`, styled `highway`, surface layer 6, shoulder 7), trees and boulders (`Foliage`).
3. **Overrides.** A delete and a move, keyed by element ids the bake makes, exercising
   PROC-10 on real content; the gate requires both to apply with no issue, so a graph change
   that orphans them fails and the person refreshes them with the goldens.
4. **The cook.** `ReferenceWorld::cook` writes the bake into an empty source set of the
   default grid (`write_terrain`), conforms the ground to the roads (`apply_roads`), cooks the
   tiles and one far level, finds junctions and cooks road data, and cooks foliage with the
   baked placements and a grass rule through `FoliageScatter`. All of it is the modules' own
   functions; this WP adds no algorithm.
5. **Goldens.** `golden_text` is one line per baked file, then the record and each cooked
   stage, in a fixed order; the test compares it to the checked-in golden and, with
   `EUC_BLESS=1`, rewrites it. The module spec's rule holds: a golden change needs human
   approval, and it shows as a diff of that file.
6. **Cached.** The bake is PROC-10's Strict step, so a second bake on the same derived-data
   cache is one read; callers that keep a cache (a bench, the studio) pay a cold bake once.

**Tests.** `euc_procgen_bake/tests/reference.rs` (the gate), one shared bake and cook:
`the_reference_world_matches_its_golden`,
`the_reference_world_runs_every_p4_feature` (every cell has a tile; every biome layer is written
somewhere and lakes and rivers exist; three highways that validate, meet at the shared town in
a junction and have lanes in road data; trees, boulders and grass in foliage cells; both
overrides applied with no issue; the manifest names every output),
`the_reference_bake_is_the_same_bytes_on_one_worker_and_other_tiles_and_is_cached` (a second
bake on one worker with another tile size gives the same files; a third on the first cache is a
hit), `the_reference_world_streams_through_world_partition` (payloads into a world manifest;
a cell streams in and its terrain samples the baked height and its foliage arrives),
`the_reference_files_are_canonical` (each file reads and writes back to its own text, and the
bake names the graph's content path). Unit tests in `reference.rs`: the files load; the offline
node list matches the graph.

**Settings.** None: the world is fixed content; the tile size is `EvalConfig`'s as before.

**Done when.** `cargo test -p euc_procgen_bake`, `cargo run -p xtask -- check-deps` (content
manifest), `check-plan`, `check-settings` and `cargo run -p xtask -- ci` pass; the test adds no
more than about a minute to a debug `ci` run and leaves no cache folders behind.

**Review.** No name, lore or asset from any game in the content; nothing baked is checked in
but the goldens; the gate runs every stage on the modules' own functions; the bake reads only
its declared inputs (same bytes on any worker count and tile size).

**Built.** As above, in `euc_procgen_bake` (`src/reference.rs`, `tests/reference.rs`)
and `engine/content/world/reference/` (four text files, about 16 KB). No new crate, layer edge,
setting or third-party dependency; `euc_ecs` and `euc_world_cook` are dev-dependencies of the
bake for the streaming test (not layer edges). The goldens: eleven baked files, 64 tiles, 16 far
tiles, 3 highways meeting in 2 junctions with road data in 18 cells, and 8,653 foliage instances
in 63 cells. Cost in a debug build on four cores: a cold bake of the 1.05 M-sample world takes
about 12 s and its terrain write and cook about 3 s; the whole test file takes about 40 s (one
shared bake and cook, and a second cold bake on other workers and tiles). The bake makes about
25 MB of fields, held in memory and in temporary derived-data caches each test removes; nothing
baked is checked in. Provisional on: the PROC work packages it runs end to end (PROC-04, PROC-09,
PROC-10, PROC-18 to PROC-24, done) and terrain's writers and cook (TERR-07, TERR-08 and their
follow-ups, as they stand on `main`). Choices made here, for a person to confirm:
- **Content, built in.** The four files are engine content under `world/reference/`, listed in
  the content manifest, and built into the crate with `include_str!`, so a bench or gate in any
  crate loads the world with no file system or content root; a test holds that the built-in text
  is the file on disk. The files carry a header comment saying what they are.
- **1 km at 1 m on the default grid, named `pg_valley_1km`.** The module spec lists
  `pg_valley_4km`; 4 km at 1 m is sixteen times the work (minutes cold in a debug `ci`), and a
  2 m bake cannot be written into terrain's 1 m tiles (PROC-21 refuses rather than resamples).
  The default grid (128 m cells, 129-sample tiles) is what terrain and world partition use
  everywhere else, so the payloads stream with default settings. A larger world is a second bake
  file of the same graph; the towns are fixed points, so it would add anchors.
- **The registry is the caller's.** The graph needs four offline node types
  (`OFFLINE_NODE_TYPES`); taking a registry keeps the bake crate free of a normal dependency on
  `euc_procgen_nodes_offline`, which would be a new peer edge in `layers.ron`. A unit test keeps
  the list equal to what the built-in nodes lack.
- **Goldens as one text file of BLAKE3s**, per baked file (the manifest among them, so any node
  version, key or override change shows) and per cooked stage (tiles, far tiles, road data,
  foliage) with counts, rewritten with `EUC_BLESS=1` as `euc_nav_build`'s goldens are. Its diff
  is the human-approval point the module spec asks for; the baked bytes themselves are not kept.
- **Overrides on real content.** One delete and one move; the gate requires both to apply with
  no issue, so a graph change that moves their elements fails until a person refreshes the
  patches with the goldens (the workflow a real world has).
- **Terrain's side in code.** Terrain's foliage types and scatter rules have no file format yet
  (TERR-08), so `ReferenceWorld::load` builds them: `broadleaf`, `conifer` and `boulder` (the
  templates the graph places) and a `shrub` rule on meadow, off slopes and roads, so TERR-08's
  own scatter runs beside the baked placements. Junctions, road meshes and the far level use
  their defaults.
- **Tuned by eye.** Parameters were set from a top-down render (height shading, biome colours,
  roads, foliage) of the bake: meadow about 43 %, alpine 29 %, forest 16 %, water 9 % (lakes 8,
  rivers 1), rock 2 %; three highways skirting the lakes and meeting at the middle town; trees in
  forest, boulders on slopes, shrubs on meadow. The temperature node's sea level is set below the
  valley floor so that altitude, not only latitude, shapes the alpine edge. Erosion runs few
  iterations (6 thermal, 16 hydraulic) to keep CI fast.

Still open:
- A top-down golden render with a perceptual diff (module spec, Testing): the render used here
  was a scratch script, not a gate.
- `pg_city_2km` and `pg_suburb_1km` come with city layout (PROC-13); a 4 km bake of this graph
  for the cook-time budgets, and benches on this world (none is wired yet).
- The reference world does not run through the cook's `BakeGenerator` (PROC-22); its own tests
  cover that path.
- (Carried to VER-23, batch41-ruling-a.md P1.) Cross-platform goldens (VER-23): the goldens are from Linux x86-64.

Person check:
- (Carried to VER-23, batch41-ruling-a.md P1.) PROC-06 (carried): look at eroded terrain once a preview exists and tune the hydraulic
  defaults. A top-down render of this world looked right at 1 m, but it is not a terrain preview.
- qa-lead approval (delegated, Decision Maker, 2026-12-08) of `pg_valley_1km.golden.ron` as the reference world's first approved hashes (#759), with #827's and #830's deltas: given, reviews/done-sweep/batch41-ruling-a.md Q1. Was: the goldens in `pg_valley_1km.golden.ron` as the reference world's first approved hashes.
- Person check (delegated, Decision Maker, 2026-12-08): decided, reviews/done-sweep/batch41-ruling-a.md P3. The world's size and name (`pg_valley_1km` rather than the spec's `pg_valley_4km`).
- (Delegated, Decision Maker, 2026-12-08: moot: the full ci at 356e91b5 ran cargo-deny and Miri, and the marking records the status.) `cargo-deny` and Miri were not run in the container; the eucalyptus MCP server did not
  connect, so the task board was not updated.

**Spec.** Task slicing step 7.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch41-ruling-a.md` row 1; record `reviews/done-sweep/PROC-11.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d, docs-only since). Every dependency is `done`. Its provisional PROC-18 to PROC-24 are `done` (#952). Since #827 and #830 the golden has 1 junction and 8,659 foliage instances (batch41-ruling-a.md Q1). Carried to VER-23: see its Person-check lines.

### PROC-12 Agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PROC-10 | done |

**Goal.** An agent can list node types, read and check a graph, run it over a region or one tile,
read what came out, and ask where any generated element came from, without writing anything.

**Scope.** In `euc_procgen_bake` behind a `tools` feature, registered by the engine MCP server with
the built-in and offline node types:
- `procgen_nodes {category?}` (asset.read): node descriptions.
- `procgen_graph_get {graph}` (asset.read): the graph as JSON and its content hash.
- `procgen_graph_validate {graph | json, runtime?, resolution_m?, exposed?}` (world.read): structure
  checks, then every compile error (`diagnose`).
- `procgen_preview {graph, outputs, bounds | tile, seed?, resolution_m?, exposed?}` (world.read): an
  offline, in-memory run on kernel jobs, at most `MAX_PREVIEW_SAMPLES` (2^20) samples; returns an
  `eval_id`. Graphs with `source.*` nodes are refused (their rasters come from a bake file).
- `procgen_result {eval_id, image?}` (world.read): region, seed, piece counts, per-output stats
  (field min, max, mean; element count and the first 64 ids and positions; spline ids and tags), and
  a grey PNG of a field output.
- `procgen_explain {element_id}` (world.read): the run, output, node, type, parameters, upstream
  pins, tile and seed of an element, searching the last `MAX_EVALS` (8) runs.

Graph paths are relative to the project root, end in `.procgraph.ron`, and are canonicalised and
checked to stay under it; a graph is read from the opened handle, bounded to its size limit. Out of
scope: `procgen_bake`, `procgen_graph_set_param`, `procgen_override` (they write assets),
`procgen_findings` and `procgen_orphans`; editor previews are graph-tools WPs.

**Tests.** `euc_procgen_bake/tests/agent_surface.rs`: the six tools are declared; node lists filter
by category; a graph reads back with its hash; a good graph validates from a file and from its JSON,
a broken one lists errors; two runs with one seed give the same outputs and another seed different
ones; a field gives a PNG, an element set does not; a tile run covers one square tile; explain traces
a point to node 2 with its position, seed and parameters, and refuses an unknown or malformed id;
only the last 8 runs are kept; oversized regions, missing regions and unknown pins are refused at
their pointers; `..`, absolute paths, other extensions, symlinks out of the root and folders are
refused. The surface contract runs every example.

**Spec.** Task slicing step 12; the module spec's Agent surface.

**Built.** `euc_procgen_bake::ProcgenSurface` (`src/agent_surface.rs`) with the six tools
above, registered in `euc_engine_mcp` (`procgen_nodes()` registers both node sets); the catalogue is
regenerated, `verify/doc_freshness.ron` loses the six names from its gaps and
`verify/surface_contract.ron` records the examples, which name the reference graph by its path from
the repository root and so refuse as not found in the contract's empty scratch root. Ten tests pass;
clippy and the layer check are clean. The module spec's Agent surface gains an as-built note
(underscored names, `{graph}` or `{json}` for validate, `tile` for preview, no session cache).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-e-ruling.md` row 2: MARK; built in #947 (`d82d9b5fe`); security and rule 12 retro read in the ruling; on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). Every dependency is `done`.

### PROC-13 City layout

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | PROC-11 | review |

**Goal.** A cook-only node turns a set of roads and a list of districts into a city layout: the
road network as an exact planar graph, its blocks, the lots that tile each block, every lot's
zoning, and the junctions, all with ids that survive edits elsewhere.

**Read first.** The module spec's task slicing step 8 and Road networks; `reviews/p5/proc13-ruling.md`
(scope, arithmetic, ids, gates); terrain's road curve and junction rules (`euc_terrain` `SplineRoad`,
`euc_terrain_cook` `RoadCurve` and `find_junctions`).

**Change.** `euc_procgen` (new modules `geom2d` and `city`; `PinData::CityLayout`, `NodeInputs::city`,
`OutputElementId::keyed`, a proc DDC tag, the gate's comparison), `euc_procgen_nodes_offline` (new
`city.rs` and `tests/city.rs`), `euc_procgen_bake` (the agent surface reports and finds layouts;
`tests/city.rs`). No new crate, dependency, layer edge or setting. Tensor-field streets are PROC-27,
the bake's `.proccity` file PROC-28.

**API.**
- `euc_procgen::geom2d`: `P2 { x, z }` (i64 mm), `orient`, `twice_area` (i128), `Polygon` (`contains`
  with the boundary inside, `is_simple`, `centroid`, `area_m2`), `cut_ring`, `convex_hull`, `obb`,
  `node_segments`, `PlanarGraph` (half-edges with origin, next, prev and face; faces with holes; face 0
  unbounded).
- `euc_procgen::city`: `CityLayout { districts, road_graph, edges, blocks, lots, junctions }` with
  `to_bits`, `from_bits`, `same_bits`, `content_hash`, `byte_size`, `lots_of`, `bounds`; `District`,
  `Zoning`, `LandUse`, `Block`, `BlockKind`, `Lot`, `Junction`, `JunctionKind`.
- Node `city.layout@1` (category `city`, global, cook-only): input `roads` (`SplineSet`), output
  `layout` (`CityLayout`); parameters `districts`, `sidewalk_m`, `min_lot_m2`, `max_lot_m2`,
  `min_frontage_m`, `split_jitter`, `curve_step_m`, `max_height_gap_m` as the ruling lists them.

**Steps.**
1. `geom2d`: exact predicates on mm, rounded intersections, line cuts, hull and OBB, grid-bucketed
   noding (64 m cells, at most 8 passes), the planar graph and its checks.
2. `CityLayout` and its pin, DDC tag and gate comparison.
3. The node: road splines sampled along terrain's centripetal Catmull-Rom curve, each road put in a
   canonical direction, ends snapped onto roads within half their width, noded (the wider road wins
   an overlap, then the lower index); crossings whose heights differ by more than `max_height_gap_m`
   are `Overpass` vertices.
4. Faces become blocks: inset by half the road width plus `sidewalk_m` (mitred, bevelled past 4×),
   district by centroid, then `Outside`, `Small`, `Park`, `Irregular` (a face with a hole) or
   `Subdivided` by recursive OBB cuts; `Unbuildable` with a reason when the inset is not simple.
5. Ids: junctions from the vertex, blocks from the anchor half-edge, lots from the block and split
   path, all through `OutputElementId::keyed`; jitter from `hash_rng` keyed by geometry.
6. The agent surface: `procgen_result` counts and the first 64 lots; `procgen_explain` finds a lot,
   block or junction.

**Tests.**
- `geom2d` unit tests: orientation and rounding, point in polygon on edges and vertices, a cut that
  tiles a non-convex polygon exactly, the OBB of a rotated rectangle, the simple check, eight lines
  through one point noded to one vertex, a collinear overlap merged, the faces of a 3 × 3 grid.
- `euc_procgen_nodes_offline/tests/city.rs`: the lot gate over 16 generated cities (rotated grids
  with a dead end, rings and spokes, jittered grids, industrial or park quarters, arcs, a ring road
  inside a block, highways crossing at a height gap) with every per-lot, per-block, planar-graph and
  junction rule of the ruling's item 6; the same layout with every road reversed; stable ids under
  edits to one district and to one block's streets, and under a reseed; the same bits through the
  evaluator on 0 and 7 workers and two tile sizes; bad districts refused; the ignored release bench
  `bench_city_layout`.
- `euc_procgen_bake/tests/city.rs`: the layout's road vertices against terrain's road curves, and
  its junctions against terrain's junction discs, both ways.
- The proc DDC round trip with a layout; the agent surface reports a layout and finds its lots.

**Settings.** None: every value is a node parameter.

**Done when.** The tests above pass, clippy and the layer check are clean, and
`cargo run -p xtask -- ci` passes.

**Review.** No `HashMap` or `HashSet` iteration and no unordered reductions; every predicate and area
is exact integer arithmetic; randomness only from `hash_rng` keyed by geometry; no id from order or
seed; recursion bounded (depth 32).

**Built.** As above, by the Decision Maker's ruling `reviews/p5/proc13-ruling.md` (delegated,
2026-12-18), which split the original scope (streets PROC-27, bake PROC-28, reference city PROC-29,
straight skeleton PROC-30, authored layouts PROC-31). Results: the gate makes 10,962 lots in 16
cities, 8 of them oversize (0.07 %), and 5 of 2,055 blocks that should be built are `Unbuildable`
(0.24 %, each with a reason); it runs in 1.2 s in release and 13 s in debug. Terrain agreement: the
worst road vertex is 0.6 mm from terrain's curve, and 37 layout junctions match 37 terrain junctions.
`bench_city_layout` (2 km × 2 km, 100 m jittered grid, four districts, two highways) has a median of
179 ms in release against the 5 s limit. Two choices inside the ruling: an inset that vanishes makes
the block `Small` (it has no buildable area) rather than `Unbuildable`; only an inset that crosses
itself is `Unbuildable`.

Still open:
- Frontage lengths are sums of `f64` square roots (a construction, not a predicate); the comparison
  against `min_frontage_m` is therefore not exact at the millimetre.
- Rivers and rail are not block barriers; interchanges beyond `Overpass` vertices, roundabouts and
  junction templates are not built.
- The eucalyptus MCP server did not connect, so the task board was not updated.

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

### PROC-18 Scatter alignment to the ground and clustering

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PROC-08 | done |

**Goal.** Off the P3b → P4 gate. Filed by the PROC-08 done ruling (`reviews/done-sweep/batch15-ruling-c.md` C4), for What to build item
7's "alignment, clustering", which PROC-08 did not build. A placement can align to the ground's
normal (a weight between up and normal); a clustered scatter places parents, then children within a
radius, with ids from the parent's cell and the child's index (the `index` argument
`OutputElementId::in_cell` already has).

**Tests.** Both pass the tiling gate; an aligned placement's up vector follows the weight.

**Spec.** [procedural-generation.md](../../modules/world/procedural-generation.md) (item 7).

**Built (review).** In `euc_procgen/src/nodes/scatter.rs`, `points.rs` and `ddc.rs`;
tests in `tests/scatter.rs`. Provisional on: nothing (PROC-08 is done). The ruling this WP cites
(`reviews/done-sweep/batch15-ruling-c.md`) is not in this repository; the WP's text was the
brief. Choices made here, for a person to confirm:
- **Alignment is on `scatter.place@1`** (`align_to_normal`, 0 to 1, default 0), where the height
  is read: the normal is the bilinear surface's at the point, from the same four samples as the
  height, so it needs no wider halo. Between 0 and 1 the up axis is the normalised blend of world
  Y and the normal (`aligned_up`, basic operations and a square root only). Placements gain
  `up: [f32; 3]`; an upright placement hashes as before (the axis is left out of
  `write_bits` when it is `Placement::UPRIGHT`), so existing content hashes hold; the proc DDC
  entry stores it always, so `PROC_DDC_VERSION` is 2 (old entries miss once).
- **Clustering is on `scatter.poisson@1`**, so a child's id comes from its parent's lattice cell
  and its index (`OutputElementId::in_cell(node, cx, cz, i)`, the parent being index 0), as the
  ruling asked: `cluster_min` to `cluster_max` children (hashed from the cell), uniform over a
  disc of `cluster_radius_m` (`det::soft` sine and cosine), and `cluster_keep_parent`. The halo
  grows by the radius; a child is dropped on the exclude mask or near the avoid set, but children
  keep no spacing from each other or from other parents' children (a clump). Defaults change
  nothing: `scatter_output_is_pinned` is unchanged.
- Tests: `an_aligned_placement_leans_toward_the_ground_by_its_weight` (the tilt grows with the
  weight and is the slope at 1), `upright_placements_hash_as_before_and_alignment_passes_the_tiling_gate`,
  `clusters_put_children_around_their_parents` (counts, radius and ids),
  `clusters_pass_the_tiling_gate` (clusters wider than the spacing and the tiles, with an exclude
  mask and an avoid set, at tile sizes 4 to 4,096 m).

Still open:
- Person check: the cluster and alignment parameters and that clustering lives on
  `scatter.poisson@1` (no separate `scatter.cluster` node).
- Terrain's `FoliagePlacement` takes a full rotation; turning a placement's `up` and `yaw` into it
  belongs to the bake (with PROC-20's edge to `euc_terrain`). (done in the bake: `terrain.rs`, `p.up`)
- The `eucalyptus` MCP server does not connect in this container, so the board was not updated.
  cargo-deny and Miri are not installed here.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch40-ruling-a.md` "PROC-18: MARK"; record `reviews/done-sweep/PROC-18.md`.
Person checks made (delegated): the parameters (`align_to_normal` 0–1, default 0; `cluster_min` and `cluster_max` 0–256, default 0 = off; `cluster_radius_m` 0–10,000 m; `cluster_keep_parent`, default true) and clustering on `scatter.poisson@1` approved.

### PROC-19 Scatter distances without `powi`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | PROC-08 | done |

**Goal.** Off the P3b → P4 gate. Filed by the PROC-08 done ruling (`reviews/done-sweep/batch15-ruling-c.md` C4, C10). `euc_procgen` is a
shared crate whose output is pinned; Rust documents `powi`'s precision as unspecified.
`src/nodes/scatter.rs`:195, :259 and :459 use `d * d` in place of `.powi(2)`.

**Tests.** `scatter_output_is_pinned` is unchanged.

**Review.** Nothing in `euc_procgen` calls `powi` or a platform transcendental on an output path.

**Spec.** [procedural-generation.md](../../modules/world/procedural-generation.md) (determinism).

**Built (review).** The three distances are `distance_sq`, a written-out `dx * dx + dz * dz`;
`scatter_output_is_pinned` is unchanged (229 points, the same hash). Nothing else in
`euc_procgen`'s source calls `powi` or a platform transcendental on an output path (the one
`sin` is in a DDC unit test); PROC-18's clusters use `euc_math::det::soft`. Provisional on:
nothing. Still open: the board was not updated (no MCP server here).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch40-ruling-a.md` "PROC-19: MARK"; record `reviews/done-sweep/PROC-19.md`.

### PROC-20 Generated splines into terrain roads

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PROC-09, PROC-21, TERR-07 | done |

**Goal.** Split from PROC-09. A bake's generated splines become terrain's `SplineRoad`s: kind
from the class, control points one for one, lanes from `lanes_each_way`, a road style chosen by
tag in the bake file (lane width, sidewalks, profile, surface and shoulder layers, falloff,
priority) and a bank from curvature and speed through `det::soft`. The writing is terrain's
(`TerrainSplineWriter` in `euc_terrain_cook`, beside PROC-21's `TerrainSourceWriter`), so
terrain never depends on procgen. It follows PROC-21's ownership rule: a spline is replaced or
removed only when the writer wrote it and it still hashes as the writer left it; a spline a
person edited or deleted since is kept as the person left it and reported, and hand splines are
never touched. World spline ids are assigned by the writer and kept in PROC-21's record
(`bake.terrain.ron`), so a road keeps its id, and navigation's lane records their spline id,
across re-bakes. Gate: every generated highway passes `SplineRoad::validate`, cooks through
`RoadCurve`, `apply_roads` and `find_junctions` (highways whose ends at a shared town are within
the junction height gap meet there), and the write is the same bytes for the same inputs; terrain's spline data and the road data
payload do not change.

**Read first.** Module spec: "Road networks" (step 4, output), "Overrides and stable IDs",
Integration points (terrain-foliage, `SplineRoad` creation), module rules 1 and 3. PROC-09
above (`GenSpline`, `road.highway@1`, why bank was left here), PROC-21 above (the writer, the
record, the ownership rule), PROC-10 (`BakedSpline` in `.procset.ron`, `ElementId`). Terrain
module spec "Splines" and invariant 4; terrain build spec TERR-07 (`SplineRoad`, `LaneDesc`,
`RoadProfile`, `validate`, `RoadCurve`, the bank sign: positive lowers the right edge) and
TERR-12 (`TerrainDocument` holds the world's splines; `encode_edits`). `euc_math::det::soft`
(`atan64`).

**Where each half lives.** As PROC-21: the writer is terrain's and knows nothing of graphs; it
takes `SplineRoad`s under string keys a caller chooses. The bake owns the conversion from a
baked spline (class, tag, lanes, speed, points) to a `SplineRoad` through the style its tag
names, and the keys (`<output>/<element id>`). No new crate, dependency or layer edge: the bake
already depends on `euc_terrain` and `euc_terrain_cook` (PROC-21). The gate test runs the real
`road.highway@1` through a dev-dependency of `euc_procgen_bake` on `euc_procgen_nodes_offline`,
which is not a layer edge.

**Change.**
- `euc_terrain_cook`: `src/spline_writer.rs` (new: `TerrainSplineWriter`, `SplineWrite`,
  `SplineWriteReport`, `KeptSpline`, `spline_hash`), `src/source_writer.rs`
  (`SourceWriteRecord::splines`, written only when not empty; the tile writer carries the
  previous record's splines over), `lib.rs` exports, `tests/spline_writer.rs` (new).
- `euc_procgen_bake`: `src/spec.rs` (`TerrainTarget::Splines`, `RoadStyle`, `StyleProfilePoint`,
  checks), `src/bake.rs` (a `Splines` target needs a spline set pin), `src/terrain.rs` (the
  conversion, `superelevation`, `SplineIssue`, `TerrainWrite::splines`, `TerrainBake::splines`,
  `spline_report` and `spline_issues`), `lib.rs` exports, `Cargo.toml` (dev-dependency on
  `euc_procgen_nodes_offline`), `tests/roads.rs` (new, the gate), `tests/terrain.rs` (the new
  `TerrainWrite` field).
- Both module specs (Implementation status), `progress.md`.

**API.**

```rust
// euc_terrain_cook::spline_writer
/// BLAKE3 of the spline's `PlaceSpline` edit-log bytes (TERR-12), 64 hex digits.
pub fn spline_hash(spline: &SplineRoad) -> String;
pub struct WrittenSpline { pub key: String, pub id: u32, pub hash: String }
// SourceWriteRecord gains `pub splines: Vec<WrittenSpline>` (ascending by key), left out of the
// text when empty, so PROC-21's records read and write as before.
pub enum KeptSplineBecause { Edited, Deleted }
pub struct KeptSpline { pub key: String, pub id: u32, pub because: KeptSplineBecause }
pub struct SplineWriteReport {          // ids ascending
    pub added: Vec<u32>, pub replaced: Vec<u32>, pub unchanged: Vec<u32>, pub removed: Vec<u32>,
    pub kept: Vec<KeptSpline>,          // ascending by key
}
pub struct SplineWrite { pub splines: Vec<SplineRoad>, pub record: SourceWriteRecord, pub report: SplineWriteReport }
pub struct TerrainSplineWriter { /* source name, splines by key */ }
impl TerrainSplineWriter {
    pub fn new(source: &str) -> Result<Self, TerrainCookError>;
    /// The spline's own id is ignored: the writer assigns one. Refuses a bad or repeated key
    /// and a spline `SplineRoad::validate` refuses.
    pub fn spline(self, key: &str, spline: SplineRoad) -> Result<Self, TerrainCookError>;
    pub fn len(&self) -> usize;
    pub fn write(&self, splines: &[SplineRoad], previous: Option<&SourceWriteRecord>)
        -> Result<SplineWrite, TerrainCookError>;
}

// euc_procgen_bake::spec
pub enum TerrainTarget { /* PROC-21's, */ Splines { styles: Vec<RoadStyle> } }
pub struct RoadStyle {
    pub tag: String,
    pub lane_width_m: f32,
    pub sidewalk_width_m: f32,            // 0: none
    pub surface_layer: u16,
    pub shoulder_layer: Option<u16>,      // left out when None
    pub flatten_falloff_m: f32,
    pub priority: i16,
    pub lift_m: f32,                      // a flat profile this far above the surface,
    pub profile: Vec<StyleProfilePoint>,  // unless profile points are given (left out when empty)
    pub v_length_m: f32,
    pub max_superelevation: f32,          // rise over run; 0 keeps the baked bank
}
pub struct StyleProfilePoint { pub edge: f32, pub offset_m: f32, pub height_m: f32, pub u: f32 }

// euc_procgen_bake::terrain
pub const GRAVITY_MPS2: f64 = 9.80665;
/// The bank at each control point from the turn through it and the speed; ends are 0.
pub fn superelevation(points: &[[f64; 3]], speed_mps: f32, max_superelevation: f32) -> Vec<f32>;
pub enum SplineIssue {
    UnknownTag { element: ElementId, tag: String },
    Invalid { element: ElementId, reason: String },
}
// TerrainWrite gains `pub splines: &'a [SplineRoad]` (the world's splines as they are now);
// TerrainBake gains `pub splines: Vec<SplineRoad>`, `pub spline_report: SplineWriteReport`,
// `pub spline_issues: Vec<SplineIssue>`.
```

**Steps.**
1. **The bake file.** A `Splines` target lists road styles, one per tag. `check` refuses an
   empty or repeated tag, the unused layer id, and values out of range (lane width 0 to 256 m,
   sidewalk 0 to 256 m, falloff 0 to 256 m, a positive texture length, superelevation 0 to 0.5,
   profile points with `edge` in −1..1 and at least two of them when given); `bakeable` refuses
   a `Splines` target on a pin that is not a spline set. A bake file without one has PROC-21's
   text.
2. **The conversion.** Per baked spline, in its set's canonical order: the style by tag (none:
   `UnknownTag`, left out); kind from class; points one for one; lanes, left to right:
   sidewalk, `lanes_each_way` lanes running `Backward`, `lanes_each_way` running `Forward`,
   sidewalk, each lane `lane_width_m` wide and centred on the spline, at the spline's speed
   (sidewalks `Both`, speed 0); lane kind `Car` for a road, `Rail` for rail, `Sidewalk` for a
   path, none for a river. The profile is the style's points, or `RoadProfile::flat(lift_m)`
   with the style's `v_length_m`. A spline `validate` or `RoadCurve::new` refuses is `Invalid`
   and left out. Keys are `<output>/<element id>`.
3. **The bank.** With `max_superelevation` above 0, each interior control point's bank is
   `atan(min(v² / (g · r), e_max))` (`det::soft::atan64`), `r` the radius of the circle through
   it and its neighbours (`2·|cross| / (|ab|·|bc|·|ca|)` is `1/r`, so a straight line is 0), its
   sign lowering the inside of the turn (positive for a right turn, TERR-07's sign); the ends
   are 0. With 0 the baked bank is kept (a node may set its own). Basic operations and
   `det::soft` only.
4. **The writer.** `TerrainSplineWriter::write` takes the world's splines (unique ids) and its
   record, and visits keys in ascending order:
   - a key the record names (id, hash) whose spline is in the world with that hash: replaced by
     the new spline under the same id (`unchanged` when equal), or removed when the bake no
     longer makes it;
   - the same, but the world's spline hashes otherwise: `Edited`, kept, and the record keeps the
     old hash so it stays kept;
   - the record names it but the world has no spline of that id: `Deleted`, kept deleted (the
     record keeps the entry); when the bake no longer makes it either, the entry is dropped;
   - a key the record does not name: added under the lowest id above every id in the world
     and the record, in key order.
   Splines the record does not name are never touched. The result is ascending by id; the new
   record is the previous one with its spline entries replaced.
5. **The bake side.** `BakeResult::write_terrain` converts every `Splines` output from its own
   `.procset.ron` (so a cache hit writes too) into one spline writer named after the bake, and
   writes it after the tiles, into the same record; with no `Splines` target the world's
   splines and the record's spline entries come through unchanged. The caller keeps the
   splines in its world (`TerrainDocument::new`) and the record as `bake.terrain.ron`.

**Tests.** `euc_terrain_cook/tests/spline_writer.rs`:
`a_first_write_adds_every_spline_under_new_ids`,
`a_rewrite_replaces_only_what_it_wrote_and_keeps_hand_edits` (a moved generated road is
`Edited` and kept across two writes; an untouched one is replaced under its id; a hand spline is
never touched), `a_deleted_spline_stays_deleted_and_a_gone_one_is_removed`,
`ids_skip_every_id_in_use_and_survive_a_rewrite`,
`a_write_is_the_same_twice_and_a_second_write_is_unchanged`,
`splines_and_cells_share_one_record_and_old_records_read_as_before`,
`bad_keys_splines_and_records_are_refused`. `euc_procgen_bake/tests/roads.rs` (the gate):
`baked_highways_become_terrain_roads_that_cook_and_meet` (four towns, three highways through
`road.highway@1`: each validates, cooks through `RoadCurve` and `apply_roads` with the ground
under its centre on its surface to 2 cm, `find_junctions` finds a junction at a shared town where
the ends are within `max_height_gap_m` and none where they are not, and the road data has lanes
of every highway), `lanes_and_style_come_from_the_tag_and_unknown_tags_are_reported`,
`banks_lean_into_turns_within_the_style_s_limit`,
`a_rebake_keeps_a_hand_moved_road_and_its_ids` (the record round trips through its text),
`the_spline_write_is_the_same_bytes_for_any_worker_count`,
`a_splines_target_on_another_pin_is_refused`. Unit tests: `spec.rs` (a `Splines` target round
trips, bad styles are refused), `terrain.rs` (`superelevation` on a straight line, a left and a
right turn, the clamp and the ends).

**Settings.** None. Styles are per output in the bake file, as PROC-21's layer and template
mappings are.

**Done when.** `cargo test -p euc_terrain_cook -p euc_procgen_bake`,
`cargo run -p xtask -- check-deps`, `check-server` and `cargo run -p xtask -- ci` pass.

**Review.** Terrain gains no dependency on procgen; the writer never replaces or removes a
spline it did not write or that changed since it did; no spline id moves on a re-bake; the
conversion uses no platform transcendental (the bank goes through `det::soft::atan64`), no
clock and no hashed container; `SplineRoad`, the edit log and `MTRD` are unchanged.

**Built (review).** As above. In `euc_terrain_cook` (`src/spline_writer.rs`, the record's
`splines` in `src/source_writer.rs`, `tests/spline_writer.rs`) and `euc_procgen_bake`
(`src/spec.rs`, `src/terrain.rs`, `src/bake.rs`, `tests/roads.rs`). No new crate, dependency or
layer edge; `euc_procgen_nodes_offline` is a dev-dependency of the bake for the gate (dev
dependencies are not layer edges). `SplineRoad`, the `MTED` edit log and `MTRD` are unchanged;
the PROC-21 tests pass unchanged apart from the new `TerrainWrite::splines` field. Provisional
on: PROC-09 and PROC-10 (done) and PROC-21 (done), whose `GenSpline`, `.procset.ron` and record this
builds on, and TERR-07's `SplineRoad`. Choices made here, for a person to confirm (confirmed as built, delegated, Decision Maker, 2026-11-29, reviews/done-sweep/batch33-ruling.md P7):
- **The writer is terrain's, beside the tile writer.** `TerrainSplineWriter` in
  `euc_terrain_cook` takes `SplineRoad`s under caller-chosen keys and knows nothing of graphs;
  the bake owns the conversion and the keys (`<output>/<element id>`). Terrain gains no
  dependency, and any generator or importer (an OSM road import, say) can use it.
- **One record.** Spline ownership is kept in PROC-21's `SourceWriteRecord` as
  `splines: [(key, id, hash)]`, so a bake has one `bake.terrain.ron`. The list is left out of
  the text when empty, so PROC-21's records read and write byte for byte as before; the format
  version stays 1 (an older engine would refuse a record with splines).
- **The writer assigns world ids.** A key keeps its id for as long as the record names it, so
  lane records keep their spline id across re-bakes; a new key takes the lowest id above every
  id in the world and in the record, in key order, so no hand spline and no deleted road's id
  is reused. Ids from element ids (hashing 64 bits down to 32) would collide; the record is
  what makes them stable. Two bakes writing into one world each allocate above everything
  they see, so the order the bakes are written in decides their ids.
- **The hash is the edit log's bytes.** A spline's ownership hash is BLAKE3 of its
  `PlaceSpline` edit in an `MTED` log (TERR-12): every field in a fixed little-endian layout,
  with no second encoding to keep in step.
- **A deleted road stays deleted.** Unlike a deleted tile (which hands the cell back,
  PROC-21), a road the writer wrote that a person deleted is not written again while the bake
  still makes it (`Deleted`); the record keeps the entry. A road reappearing after a person
  removed it is worse than one missing, and PROC-10's delete override is the durable way to
  drop a generated road. When the bake stops making it, the entry goes.
- **A road the bake stops making is removed** only while it is unchanged; an edited one is
  kept (`Edited`), and stays owned so later writes keep reporting it.
- **Without a `Splines` target nothing moves.** The world's splines and the record's spline
  entries come through as they were; the tile writer carries them over. Taking a target out of
  a bake file therefore leaves its roads in the world, still owned.
- **Style by tag, per output.** A tag with no style is reported (`UnknownTag`) and left out, as
  PROC-21 does with foliage templates; a road `validate` or `RoadCurve::new` refuses is
  reported (`Invalid`), not an error. The spline's own widths are kept (the node set them);
  lanes are laid centred on it, `lane_width_m` each, and are not checked against the width
  (PROC-32 checks it for a style with parking).
  Lane kinds follow the class (car, rail, sidewalk for a path; none for a river); sidewalks
  are `Both` ways with speed 0.
- **Bank.** `atan(min(v²/(g·r), e))` at each interior control point, `r` the circle through it
  and its neighbours on the ground plane, the inside of the turn lowered (TERR-07's sign); the
  ends level; no side friction term, so `max_superelevation` (default in tests 0.08, the usual
  highway figure) is what holds it. `max_superelevation: 0` keeps a node's own bank. The bank
  runs linearly between control points, as terrain draws it.

Still open:
- **Highways that share a town can end at different heights there** (1.2 m and 3.3 m at
  the gate's two shared towns; the second made no junction). PROC-24 (review) gives each
  anchor one height; the gate now asserts both towns meet.
- Rivers from `terrain.hydrology@1` as splines, streets (PROC-13), and bridges over a crossing
  (TERR-07's conform flattens under both roads).
- The studio's side: showing `Edited` and `Deleted` roads and handing one back to the bake.

Person check:
- (Delegated, Decision Maker, 2026-11-29: decided as built, reviews/done-sweep/batch33-ruling.md P7.) The ownership rule for roads, especially "a deleted road stays deleted" (the opposite of a
  deleted tile), and the record's new `splines` list under format version 1.
- (Delegated, Decision Maker, 2026-11-29: decided, no `layers.ron` change needed, reviews/done-sweep/batch33-ruling.md P7.) The dev-dependency of `euc_procgen_bake` on `euc_procgen_nodes_offline` (tool side both; not
  a layer edge, so `layers.ron` is unchanged).
- (Delegated, Decision Maker, 2026-11-29: accepted inline for now, reviews/done-sweep/batch33-ruling.md P7.) The road style fields in the bake file (`RoadStyle`), a new part of the `.procbake.ron`
  format; whether profiles should instead be shared assets (TERR-07 inlined them too).
- (Delegated, Decision Maker, 2026-11-29: met: both ran in b15a; the board line is moot: the marking records the status, reviews/done-sweep/batch33-ruling.md P7.) `cargo-deny` and Miri were not run in the container; the eucalyptus MCP server did not
  connect, so the task board was not updated.

**Spec.** [procedural-generation.md](../../modules/world/procedural-generation.md) (Road
networks, step 4 Output).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch33-ruling.md` row 9, with `reviews/done-sweep/retro-b33-prs.md`; its checks decided (P7); record `reviews/done-sweep/PROC-20.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to f176a02d except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at f176a02d in `ci-logs/done-sweep/extra-b33.log` and `ci-logs/done-sweep/extra-b33-2.log` (the standing rule, condition 2). Every dependency is `done`.

### PROC-21 Bake writers into terrain

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PROC-10, TERR-08 | done |

**Goal.** Split from PROC-10. A bake's outputs become terrain's source data, chosen per output
in the bake file: a height field becomes the heights of terrain source tiles, a mask becomes one
terrain layer's weights, and placements become `FoliagePlacement`s for TERR-08's scatter. The
writes go through a source-tile write API of terrain's own (`TerrainSourceWriter`, the module
spec's interface request), so terrain never depends on procgen. The result is the same bytes
for the same inputs, and nothing a person made is lost: PROC-10's overrides are already applied
to the baked sets, a writer replaces only parts of a tile that it wrote itself and that are
unchanged since then, and a part a person has edited (or that some other tool wrote) is kept
and reported. Gate: a baked height field cooks through `euc_terrain_cook` to the same tile bytes
as the same samples written into source tiles by hand, and placements from a bake cook with
TERR-08's scatter.

**Read first.** Module spec: "Pipeline from intent to streamed content", "Overrides and stable
IDs", "Data formats and schemas" (baked outputs), Integration points (terrain-foliage) and the
interface request for `TerrainSourceWriter`; module rules 1 and 3. PROC-10 above (the bake file,
`BakeResult`, `.procfield` and `.procset.ron`). Terrain module spec: "Data formats and schemas"
(source tiles), invariant 4 (float sources, quantised only at cook), the procedural-generation
row of Integration points. Terrain build spec: TERR-08 (`FoliagePlacement`, the cook's
`yaw_and_tilt`, "procgen writes terrain's inputs"), TERR-20 (`SourceMeta.procgen_source`, the
files), TERR-23 (`source_tile_hash`). `euc_terrain_cook/src/lib.rs` (`SourceSet`, `SourceTile`,
`SourceLayer`, `check_source`, the fine lattice and shared edges); `euc_procgen` `domain.rs`
(the lattice: sample `(x, z)` is world `(x · res, z · res)`); `euc_world` `CellId::bounds` and
`GridDesc`.

**Where each half lives.** Terrain owns its source format, so the writing is terrain's:
`TerrainSourceWriter` in `euc_terrain_cook` (beside `SourceSet` and the source files; the
module spec names `euc_terrain`, but the source tile types live in the cook crate) takes values
on terrain's own sample lattice and knows nothing of graphs or bakes. Turning a placement's `up`
and `yaw` into a rotation is terrain's too: the cook's `yaw_and_tilt` moves to `euc_terrain` as
`foliage_rotation`, unchanged, so a bake and the cook lean an instance the same way. The bake
crate owns the mapping from its lattice to terrain's, the per-output choice in the bake file,
and the conversion of each baked value; it gains edges to `euc_terrain`, `euc_terrain_cook` and
`euc_world`, all L3 peers (protected: a person approves). Terrain gains no edge.

**Change.**
- `euc_terrain`: `src/foliage_type.rs` (`foliage_rotation`, moved from the cook), `lib.rs`
  export.
- `euc_terrain_cook`: `src/source_writer.rs` (new: `SourceSamples`, `TerrainSourceWriter`,
  `SourceWriteRecord`, the report), `src/foliage.rs` (calls `foliage_rotation`), `lib.rs`
  exports, `tests/source_writer.rs` (new).
- `euc_procgen_bake`: `src/spec.rs` (`BakeOutput::terrain`, `TerrainTarget`, checks),
  `src/terrain.rs` (new: `TerrainWrite`, `TerrainBake`, `BakeResult::write_terrain`),
  `src/bake.rs` (a target must fit its pin's type), `Cargo.toml` (the three edges),
  `tests/terrain.rs` (new, the gate).
- `engine/layers.ron` (protected): the peer edges `("euc_procgen_bake", "euc_terrain")`,
  `("euc_procgen_bake", "euc_terrain_cook")`, `("euc_procgen_bake", "euc_world")`.
- Both module specs (Implementation status, Crate(s) or Integration points naming the edge);
  `progress.md`.

**API.**

```rust
// euc_terrain
/// A turn of `yaw` about up, then a lean from up towards the unit `up` by `align` (0 to 1);
/// basic operations and det::soft only (TERR-08's yaw_and_tilt, moved).
pub fn foliage_rotation(yaw: f64, up: [f64; 3], align: f64) -> Quat;

// euc_terrain_cook::source_writer
/// Values on the source lattice of tiles of one resolution: sample (gx, gz) is the world
/// ground point (gx · s − half, gz · s − half), s = leaf_size_m / (resolution − 1), so cell
/// (cx, cy)'s samples are gx in cx·(n−1) ..= cx·(n−1) + n−1 (shared edges included).
pub struct SourceSamples<T> { pub resolution: u16, pub x: i64, pub z: i64, pub w: u32, pub h: u32, pub values: Vec<T> }
pub enum SourcePart { Heights, Layer(TerrainLayerId) }
pub struct WrittenCell { pub cell: CellId, pub heights: Option<String>, pub layers: Vec<(TerrainLayerId, String)> } // BLAKE3 of each plane written, 64 hex
pub struct SourceWriteRecord { pub version: u32, pub source: String, pub cells: Vec<WrittenCell> } // RON
pub enum KeptBecause { Edited, NotWritten, Resolution, NoTile, TooManyLayers }
pub struct KeptPart { pub cell: CellId, pub part: SourcePart, pub because: KeptBecause }
pub struct SourceWriteReport { pub written: Vec<CellId>, pub unchanged: Vec<CellId>, pub kept: Vec<KeptPart>, pub partly_covered: Vec<CellId> }
pub struct SourceWrite { pub sources: SourceSet, pub meta: BTreeMap<CellId, SourceMeta>, pub record: SourceWriteRecord, pub report: SourceWriteReport }
pub struct TerrainSourceWriter { /* grid, resolution, source name, heights, layers */ }
impl TerrainSourceWriter {
    pub fn new(grid: GridDesc, resolution: u16, source: &str) -> Result<Self, TerrainCookError>;
    pub fn heights(self, samples: SourceSamples<f32>) -> Result<Self, TerrainCookError>;
    pub fn layer(self, id: TerrainLayerId, samples: SourceSamples<u8>) -> Result<Self, TerrainCookError>;
    pub fn covered_cells(&self) -> Vec<CellId>;
    pub fn write(&self, sources: &SourceSet, meta: &BTreeMap<CellId, SourceMeta>,
                 previous: Option<&SourceWriteRecord>) -> Result<SourceWrite, TerrainCookError>;
}
impl SourceWriteRecord { pub fn empty(source: &str) -> Self; pub fn to_ron(&self) -> String; pub fn from_ron(&str) -> Result<Self, TerrainCookError>; }

// euc_procgen_bake::spec
pub struct BakeOutput { /* PROC-10's fields */ pub terrain: Option<TerrainTarget> } // left out when None
pub enum TerrainTarget {
    Heights,                                            // a height field into tile heights
    Layer(u16),                                         // a mask into one layer's weights
    Foliage { templates: Vec<(String, String)> },       // template → foliage type name; unlisted = same name
}

// euc_procgen_bake::terrain
pub const TERRAIN_RECORD_FILE: &str = "bake.terrain.ron";
pub struct TerrainWrite<'a> {
    pub grid: GridDesc, pub tile_resolution: u16,
    pub sources: &'a SourceSet, pub meta: &'a BTreeMap<CellId, SourceMeta>,
    pub foliage_types: &'a [FoliageType],
    pub previous: Option<&'a SourceWriteRecord>,
}
pub enum FoliageIssue { UnknownTemplate { element: ElementId, template: String }, Scale { element: ElementId, scale: f32 } }
pub struct TerrainBake { pub sources: SourceSet, pub meta: BTreeMap<CellId, SourceMeta>,
    pub record: SourceWriteRecord, pub foliage: Vec<FoliagePlacement>,
    pub report: SourceWriteReport, pub foliage_issues: Vec<FoliageIssue> }
impl BakeResult { pub fn write_terrain(&self, spec: &BakeSpec, write: &TerrainWrite<'_>) -> Result<TerrainBake, BakeError>; }
```

**Steps.**
1. **The bake file.** A `BakeOutput` may name a `TerrainTarget`; left out, the bake file's text
   is what PROC-10 wrote, so existing bakes keep their step key. `check` refuses two `Heights`
   outputs, two outputs on one layer and the unused layer id; `bakeable` refuses `Heights` on a
   pin that is not a height field, `Layer` on one that is not a mask, `Foliage` on one that is
   not placements.
2. **The lattices.** Terrain's sample spacing `s` must be a whole multiple `m` of the bake's
   resolution and the world's half extent a whole number of bake samples; then terrain sample
   `gx` is bake sample `gx · m − half / res`, exactly, and every m-th bake sample is taken. A
   bake whose lattice does not land on terrain's is refused with the two spacings named; no
   resampling, so no interpolation choice changes a height.
3. **The writer.** `TerrainSourceWriter` takes heights and layer weights on its lattice and
   writes whole cells only: a cell whose `n × n` samples are not all covered is reported
   `partly_covered` and left alone. Per covered cell, heights first, then layers in id order:
   - no tile: heights make a new tile (no layers, no holes); a layer with no tile and no heights
     is `NoTile`;
   - a tile of another resolution: `Resolution`;
   - a part the writer wrote last time (`previous` holds its hash) and that still hashes the
     same is replaced; one that hashes otherwise is `Edited` and kept; a part the record does
     not name is `NotWritten` and kept, except a layer the tile does not have, which is added
     (nothing is lost);
   - a layer whose new weights are all zero is removed from the tile, or not added, so a biome
     absent from a cell takes none of its eight layer slots; adding a ninth layer with weight is
     `TooManyLayers`;
   - a cell whose heights the writer wrote gets `procgen_source = Some(source)` in its meta; its
     stroke hash is kept.
   The new record names every part written (its hash after the write), so the next write knows
   them; a written value equal to the old one is `unchanged`, not `written`. Only `BTreeMap`s and
   sorted lists: the bytes are a function of the inputs.
4. **The bake side.** `BakeResult::write_terrain` reads its own baked files (so a cache hit
   writes too): a `Heights` field's samples as they are, a `Layer` mask's as
   `round(clamp(v, 0, 1) · 255)` (`NaN` is 0), into one writer named after the bake; placements
   into `FoliagePlacement`s in their set's canonical order, the type found by name (the
   output's `templates` first, then the template's own name), the rotation
   `foliage_rotation(yaw, up, 1.0)`, the position as it is. A template with no type, or a scale
   outside 1/16 to 16, is a `FoliageIssue` and left out; PROC-10's overrides are already in the
   set, so a moved, deleted, replaced or locked placement comes through as the person left it.
   The caller adds the result to its hand placements (`FoliageScatter::with_placements`) and
   keeps the record as `bake.terrain.ron` beside the manifest.

**Tests.** `euc_terrain_cook/tests/source_writer.rs`:
`written_heights_cook_to_the_same_bytes_as_tiles_made_by_hand`,
`a_writer_replaces_only_what_it_wrote_and_keeps_hand_edits` (a sculpted tile's heights and a
painted layer survive a second write; untouched cells are replaced),
`parts_the_record_does_not_name_are_kept_but_new_layers_are_added`,
`partly_covered_cells_and_other_resolutions_are_left_alone`,
`zero_layers_take_no_slot_and_a_ninth_layer_is_refused`,
`a_write_is_the_same_bytes_twice_and_a_second_write_is_unchanged`,
`the_record_round_trips_and_bad_records_and_samples_are_refused`;
`euc_terrain`: the moved `yaw_and_tilt` test as `foliage_rotation_is_unit_and_leans_to_up`.
`euc_procgen_bake/tests/terrain.rs` (the gate): `a_baked_height_field_cooks_like_the_same_samples_by_hand`,
`a_baked_mask_writes_one_layer_and_keeps_the_others`,
`baked_placements_cook_with_the_terrain_scatter` (with an override moved and one deleted;
upright and leaning placements; a TERR-08 scatter with the baked placements cooks and holds
them), `a_rebake_after_a_seed_change_keeps_a_sculpted_cell`,
`a_lattice_that_misses_terrain_s_is_refused`, `targets_that_do_not_fit_their_pin_are_refused`,
`the_terrain_write_is_the_same_bytes_for_any_worker_count`. `spec.rs` unit tests: a target round
trips; a bake file without targets has PROC-10's text.

**Settings.** None. The tile resolution is the caller's (as the cook's `SourceSet` takes it);
the layer and template mapping is per output in the bake file.

**Done when.** `cargo test -p euc_terrain -p euc_terrain_cook -p euc_procgen_bake`,
`cargo run -p xtask -- check-deps`, `check-server` and `cargo run -p xtask -- ci` pass.

**Review.** Terrain gains no dependency on procgen; the writer never replaces a part it did not
write or that changed since it did; the cook's foliage bytes are unchanged by the move of
`yaw_and_tilt` (`forest_dense` and the TERR-08 tests hold); the writes use no clock, hashed
container or platform transcendental.

**Built (review).** As above. In `euc_procgen_bake` (`src/terrain.rs`, `spec.rs`, `bake.rs`,
`tests/terrain.rs`), `euc_terrain_cook` (`src/source_writer.rs`, `tests/source_writer.rs`) and
`euc_terrain` (`foliage_rotation`). The TERR-08 cook tests, `forest_dense` included, are unchanged,
so the move of `yaw_and_tilt` changed no cooked byte. Provisional on: PROC-10 (done), whose
`BakeResult` and files this writes from, and TERR-08 and TERR-20 (review), whose
`FoliagePlacement`, `SourceTile` and `SourceMeta` it writes. Choices made here, for a person to
confirm:
- **The writer is terrain's, in `euc_terrain_cook`.** The module spec's interface request names
  `euc_terrain`, but `SourceSet`, `SourceTile` and the source files live in the cook crate, and
  the writer is cook-time only. It takes values on terrain's own lattice and knows nothing of
  graphs, so any generator or importer can use it; terrain gains no dependency.
- **Ownership by hash, kept in a record, not in `meta.ron`.** A part (a tile's heights, or one
  layer's weights) is replaced only when the writer's `SourceWriteRecord` names it and it still
  hashes as the writer left it. A sculpt or repaint since is `Edited` and kept (and stays kept on
  later writes: the record keeps the old hash); a part the record does not name is `NotWritten`
  and kept, except a layer the tile lacks, which is added. Per part, not per tile, so painting a
  layer by hand does not stop the bake updating the heights. The record is a file of the bake's
  (`bake.terrain.ron`, by hand-written RON like `meta.ron`), so TERR-20's format is unchanged; a
  lost record makes the writer keep everything (it never guesses). Deleting a cell's tile hands
  the cell back to the writer; taking a generated layer out of a tile counts as an edit.
- **Whole cells, exact lattices.** A cell is written only when every one of its samples is
  given (`partly_covered` otherwise; a cell touched only on its shared edge is not reported), and
  the bake's lattice must land on terrain's: terrain's spacing a whole number of bake samples
  and the world's edge on the bake lattice. No resampling, so no interpolation rule changes a
  height; a 1 m bake writes 129² tiles of 128 m cells, a 0.25 m bake hero tiles. A bake region
  must reach one sample past a cell's far edge to cover it.
- **Layers.** A mask's 0 to 1 is `round(clamp(v) · 255)`, `NaN` 0. An all-zero layer is not
  added, and the writer takes its own layer out when it goes to zero, so a biome absent from a
  cell takes none of its eight slots; a ninth weighted layer is `TooManyLayers`. A cell whose
  heights the writer wrote gets its name as `procgen_source`; its stroke hash is kept.
- **Foliage is a list, not a file.** Terrain has no foliage placement file yet (types and rules
  are plain data, TERR-08), so `write_terrain` returns `FoliagePlacement`s for the caller to
  add to its hand placements. A placement's template names the type through the output's
  `templates`, else by its own name; no type, or a scale outside what `MTFL` stores, is a
  `FoliageIssue`. Hand edits to generated trees are PROC-10's overrides, already in the set; the
  writer never thins baked placements against hand ones (TERR-08 keeps placements as given).
- **Outside the cook step.** The terrain write depends on the world's current sources and the
  record, which are not the bake's inputs, so it runs after the step, from the bake's own files
  (a cache hit writes too). It is a pure function of its inputs (`BTreeMap`s and sorted lists).
  A bake file without targets has PROC-10's text, so existing bakes keep their step key and no
  version moved.
- **The `.procfield` stays.** The bake still makes the field file the writer reads; whether a
  project keeps it in version control beside the source tiles is the caller's (PROC-22).

Still open:
- Holes are not written (no hole output in the node library yet), nor road splines (PROC-20).
- A bake at a lattice that does not land on terrain's (2 m into 1 m tiles) is refused rather
  than resampled.
- A foliage placement file of terrain's own, and the bake writing it, once terrain's foliage
  inputs are assets.
- The studio's side: showing `Edited` and `NotWritten` parts and offering to hand a cell back.

Person check:
- (Delegated, Decision Maker, 2026-11-29: met, the architect sign-off below, reviews/done-sweep/batch31-ruling.md Q2.) `engine/layers.ron` (protected): the peer edges `("euc_procgen_bake", "euc_terrain")`,
  `("euc_procgen_bake", "euc_terrain_cook")` and `("euc_procgen_bake", "euc_world")`.
- (Delegated, Decision Maker, 2026-11-29: decided as built, reviews/done-sweep/batch31-ruling.md P7.) The ownership rule (per part, by hash, kept on edit, adding absent layers) and the record file
  `bake.terrain.ron` (`SOURCE_WRITE_RECORD_VERSION = 1`), a new format.
- (Delegated, Decision Maker, 2026-11-29: decided as built, reviews/done-sweep/batch31-ruling.md P7.) `TerrainSourceWriter` in `euc_terrain_cook`, not `euc_terrain` as the interface request says.
- (Delegated, Decision Maker, 2026-11-29: met, reviews/done-sweep/batch31-ruling.md Q3: both are steps of the ci at edf7aee2; the board part is moot: the marking records the status.) `cargo-deny` and Miri were not run in the container; the eucalyptus MCP server did not
  connect, so the task board was not updated.

**Spec.** [procedural-generation.md](../../modules/world/procedural-generation.md) (Data formats:
baked outputs; Integration points: terrain-foliage).

Architect sign-off (delegated, Decision Maker, 2026-11-29, standing instruction cmsg_01LTfZgig7JEGHXLqUk7Vi14Mvgt6pMUEiwt1YzedS1BPg): `engine/layers.ron` `("euc_procgen_bake", "euc_terrain")`, `("euc_procgen_bake", "euc_terrain_cook")`, `("euc_procgen_bake", "euc_world")` (890795f5, #732), approved, reviews/done-sweep/retro-b31-prs.md

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch31-ruling.md` row 20; the ownership rule, `bake.terrain.ron` and the writer's crate decided as built (P7); record `reviews/done-sweep/PROC-21.md`, on the full ci at edf7aee2 (`ci-logs/done-sweep/pr-ci-86239dec.log`, run at the #824 head with main edf7aee2's tree, one full `xtask ci`, all passed, 0 skips), the targeted reruns at ce3685c5 (`ci-logs/done-sweep/extra-b31-ruler.log`) and main's own full ci with Miri after KERN-34, which the PR cites (condition 2 as amended). Every dependency is `done`.

### PROC-22 Bake provenance in the asset database

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PROC-10, ADB-06 | done |

**Goal.** Split from PROC-10. Every file a bake writes has an asset-database record whose
provenance names what made those exact bytes: the graph (its id and content hash), the seed, the
node and pin that wrote it, and the bake step's version. A bake runs in the ordinary cook: the
cook runs every `.procbake.ron` before it registers sources, so a changed graph, override file
or source raster re-bakes, and only files whose bytes changed are written. Provenance is
append-only, so the entries for the old bytes stay. Gate: a bake's files carry entries naming
the graph, its hash, the seed and the node; an edited override file re-bakes in the cook, and
the old bytes' entries stay.

**Read first.** Module spec: "Data formats and schemas" (baked outputs), Integration points
(asset-pipeline, asset-database), the interface request for `Origin::Procedural`, module rules 2
and 4. PROC-10 above (`BakeResult::provenance`, the manifest, why the manifest records no engine
version), PROC-21 (the terrain write runs after the step, outside it) and PROC-23 (`BakeFiles`,
the manifest's `inputs`). Asset-database spec: the provenance model, invariant 5 (append-only),
ADB-06 (`record_write`, `refresh_source_hashes`). `euc_asset_db` `provenance.rs` and
`db.rs` (`record_write`, `ensure_source`, `NewAsset`); `euc_asset_pipeline` `cook.rs`
(`Cooker::cook`, `register_sources`, `plain_sources`, `importer_for`, `step_runner`).

**Change.**
- `euc_asset_db` `src/provenance.rs`: `Origin::Procedural` gains `graph_hash`, `node` and `step`,
  each `#[serde(default)]`, so every `.meta` written before reads unchanged.
- `euc_asset_pipeline`: `src/generate.rs` (new: the `SourceGenerator` hook and the pass that runs
  it), `src/cook.rs` (`Cooker::add_generator`, `generate_sources`, the pass first in `cook`, the
  report's `generated`), `src/lib.rs` (exports), tests in `src/generate.rs`.
- `euc_procgen_bake`: `src/generator.rs` (new: `BakeGenerator`), `src/bake.rs`
  (`BakeResult::provenance` fills the new fields), `src/lib.rs`, `Cargo.toml` (the edge to
  `euc_asset_pipeline`, L1, below L3: no `layers.ron` change), `tests/cook.rs` (new; the gate).
- No bake bytes, step keys, file formats or versions change: `BAKE_STEP_VERSION` stays 1, the
  manifest and override formats are untouched.

**API.**

```rust
// euc_asset_db
pub enum Origin {
    // ...
    Procedural {
        graph: AssetId, seed: u64,
        #[serde(default)] graph_hash: String,   // 64 hex digits, the manifest's graph_hash
        #[serde(default)] node: String,         // "<id>.<pin> <type>@<version>"; empty for the manifest
        #[serde(default)] step: String,         // "euc.procgen.bake@1"
    },
}

// euc_asset_pipeline::generate
pub trait SourceGenerator: Send + Sync {
    fn name(&self) -> &str;                              // "procgen.bake", for reports and records
    fn reads(&self, path: &str) -> bool;                 // a content path this generator runs on
    fn generate(&self, ctx: &GenerateCtx<'_>, path: &str) -> Result<Vec<GeneratedFile>, String>;
}
pub struct GenerateCtx<'a> { /* content root, step runner, cache, db (read only) */ }
impl GenerateCtx<'_> {
    pub fn read(&self, path: &str) -> Result<Vec<u8>, String>;      // a content file, `..` refused
    pub fn exists(&self, path: &str) -> bool;
    pub fn step_runner(&self) -> &StepRunner;
    pub fn ddc(&self) -> Arc<DerivedDataCache>;
    pub fn licence_of(&self, path: &str) -> Option<String>;        // the newest entry's licence
}
pub struct GeneratedFile {
    pub path: String,          // content-relative
    pub bytes: Vec<u8>,
    pub origin: Origin,
    pub licence: String,
    pub type_id: String,       // used when no importer reads the path
}
pub struct GenerateReport { pub sources: Vec<GeneratedSource>, pub errors: Vec<String> }
pub struct GeneratedSource { pub source: String, pub generator: String, pub files: Vec<String>, pub written: Vec<String>, pub recorded: Vec<String> }
impl Cooker {
    pub fn add_generator(&mut self, generator: Box<dyn SourceGenerator>);
    pub fn generate_sources(&self, db: &mut AssetDb) -> Result<GenerateReport, AssetError>;
}
// CookReport gains `pub generated: GenerateReport`.

// euc_procgen_bake::generator
pub const BAKE_EXTENSION: &str = "procbake.ron";
pub const FIELD_TYPE: &str = "euc.procgen.field";
pub struct BakeGenerator { /* Arc<NodeRegistry>, EvalConfig */ }
impl BakeGenerator {
    pub fn new(registry: Arc<NodeRegistry>) -> Self;
    pub fn with_config(self, config: EvalConfig) -> Self;
}
impl SourceGenerator for BakeGenerator { /* name "procgen.bake" */ }
impl BakeResult { pub fn provenance(&self, licence: &str) -> Vec<(String, ProvenanceEntry)>; } // new fields filled
```

**Steps.**
1. **The origin.** `Origin::Procedural` gains `graph_hash`, `node` and `step`, all defaulting to
   empty, so an old `.meta` reads and an entry made by an older tool says it does not know. The
   spec asked for `engine_version`; the bake records `step` (`euc.procgen.bake@1`) instead, for
   PROC-10's reason: the step and node versions are what change bytes, and the node's type and
   version are in `node`.
2. **The hook.** A `SourceGenerator` claims content paths (`reads`) and turns one into files
   (`generate`). `Cooker::generate_sources` scans the content folder in path order, runs every
   generator on every path it reads, and checks every result before it writes anything: a path
   must be content-relative, without `..`, a root or a backslash, not a generating source, and
   made by one source only. Any failure or bad path writes nothing at all and is the report's
   error. Then each file is written (atomically) only when its bytes differ from what is on
   disk, and each file's bytes are recorded with `AssetDb::record_write`: a new record when the
   file has none (the type and importer `importer_for` gives the path, else the generator's
   `type_id` with the generator as importer), else an appended entry, and nothing when those
   bytes already have one. Approval is never set.
3. **In the cook.** `Cooker::cook` runs `generate_sources` first, so the generated files are
   registered, hashed, validated and cooked like any other in the same cook. A packaging cook
   (playtest, release) is refused while generation has errors; a development cook goes on with
   the files on disk and carries the errors in `CookReport::generated`. `double_cook` does not
   generate (it records nothing).
4. **The bake generator.** `BakeGenerator` reads `*.procbake.ron`: the bake file, its graph (by
   content path), the override file `<name>.procoverrides.ron` beside it (none is
   `OverrideSet::empty`), every source raster the graph names and every layer file the override
   file names (beside it), bakes through the cook's step runner with the proc DDC on the cook's
   cache, and returns each baked file beside the bake file with its provenance entry. A cache
   hit returns the same files, so an unchanged bake writes nothing. The licence is the bake
   file's newest entry's, else the graph's, else `NOASSERTION` (which the database's licence
   rule reports). `.procset.ron` and the manifest are data (`importer_for`); a `.procfield`
   is `euc.procgen.field`, which no importer reads and no package packs.
5. **Provenance.** `BakeResult::provenance` fills `graph_hash` (the manifest's: the graph with its
   sources bound, so a changed raster is a changed hash), `node` (the output's pin and its node's
   type and version) and `step`; the manifest's entry has an empty `node`.

**Tests.** `euc_procgen_bake/tests/cook.rs` (the gate, through a real `Cooker` on a scratch
project): `a_cook_bakes_and_records_every_file` (every file on disk, each record names the graph
id, hash, seed, node and step, the field is not cooked or packed; a second cook writes nothing and
records nothing), `an_edited_override_file_rebakes_and_the_old_entries_stay` (the patched file's
record has two entries, oldest first; untouched outputs keep one), `a_failed_bake_writes_nothing`
(a bake whose graph is missing, beside a good one: no file of either is written, the error names
the bake, and a playtest cook is refused), `two_bakes_in_one_folder_are_refused`,
`the_licence_follows_the_bake_file_and_the_graph`. `euc_asset_pipeline` `generate.rs` unit tests,
on a toy generator: `only_changed_bytes_are_written_and_each_version_is_recorded_once`,
`a_path_an_importer_reads_gets_that_importers_record`, `a_bad_path_or_a_failure_writes_nothing`
(`..`, an absolute path, a backslash, a `.meta`, a generating source, a failure, one path from two
sources), `a_file_a_person_changed_is_not_overwritten`,
`a_cook_generates_first_and_a_packaging_cook_is_refused_while_generation_fails`. `euc_asset_db`:
`a_procedural_entry_from_before_the_bake_fields_still_reads`. PROC-10's
`the_provenance_entries_name_the_graph_and_seed` checks the new fields.

**Settings.** None. A generator is code a tool registers; whether a cook runs bakes is whether
the tool added the generator. No licence setting: the licence follows the bake's own inputs.

**Done when.** `cargo test -p euc_asset_db -p euc_asset_pipeline -p euc_procgen_bake`,
`cargo run -p xtask -- check-deps`, `check-server` and `cargo run -p xtask -- ci` pass.

**Review.** Nothing is written unless every generator succeeded; no file is rewritten with the
bytes it already has; provenance is only appended and never approved here; old `.meta` files
read; no bake bytes or keys moved.

**Built.** As above, in `euc_asset_db` (`provenance.rs`), `euc_asset_pipeline`
(`generate.rs`, `cook.rs`, `lib.rs`) and `euc_procgen_bake` (`generator.rs`, `bake.rs`,
`tests/cook.rs`). No bake bytes, step keys, file formats or versions changed. Provisional on:
PROC-10 (done), PROC-21 and PROC-23 (done), whose bake, files and inputs the generator runs, and
ADB-06 (done), whose `record_write` records the entries. Choices made here, for a person to
confirm:
- **`step` instead of the spec's `engine_version`.** For PROC-10's reason: the bake step's
  version and each node's `@version` are what change bytes; an engine version would mark every
  file as changed on every release. The node's type and version are in `node`.
- **The graph hash is the manifest's**: the graph without its layout, with every source
  raster's hash bound in, so the entry names exactly the graph that was evaluated.
- **A narrow source generator, not the spec's `Processor` registry.** The pipeline has no
  processor registry yet (APIPE-09 left the built-in steps in `Cooker`), and a bake's outputs are
  sources, not cooked artifacts: they belong in version control, are hand-patched through the
  override file, and are imported like any source. One hook before import (`SourceGenerator`)
  is all a bake needs; a processor registry, when built, can sit beside it. The bake crate gains
  the edge to `euc_asset_pipeline` (L1, below L3, without default features); `layers.ron` needs
  no change (`check-deps` passes).
- **All or nothing, changed bytes only.** Every generator runs and every path is checked before
  anything is written, so a failed bake never leaves half a bake on disk. A path must be
  content-relative, not a `.meta`, not a generator's source (no generator feeds another, so a
  cook never loops), made by one source only (so two bakes in one folder, which both write
  `bake.manifest.ron`, are refused), and not a file whose current bytes a person recorded (a hand
  edit belongs in the override file; an unrecorded edit is the bake's to replace, as PROC-10's
  files always were). A development cook goes on with the files on disk and reports the error; a
  playtest or release cook is refused.
- **Procedural entries need no approval**, like human and agent entries: the inputs that made the
  bytes (the graph, the bake file, the override file, source rasters) are each recorded and, when a
  harness made one, approved on their own. Module rule 4 holds in that a baked file goes through
  the same rules (licence, budget, duplicates, release checks) as any other.
- **Records.** A baked `.procset.ron` and the manifest are RON, so they get the data importer's
  record, as any RON source would, and are cooked as data. A `.procfield` is
  `euc.procgen.field`, which no importer reads and no package carries (a large field would
  otherwise be packed raw). The licence is the bake file's, the graph's, or both joined by `AND`
  when they differ; `NOASSERTION` when neither has one, which the licence rule reports.
- **The proc DDC runs on the cook's cache**, so a re-bake after an override edit computes only
  what the change reaches.

Still open:
- Hot reload does not run generators: a changed graph re-bakes on the next cook.
- The generator does not run the terrain write (PROC-21's `write_terrain`): it depends on the
  world's current sources and the write record, which are not the bake's inputs; a tool runs it
  after the cook.
- Graph → output edges in the asset database (the module's integration table): the cook resets a
  data source's edges from its references, so a build edge from a baked file to its graph needs
  the database to keep declared edges beside extracted ones.
- Bake files whose node types a tool did not register fail the cook (the generator knows only the
  registry it was given); `eucalyptus-cook` does not add the generator yet, since the bake crate
  is tool side and the cook binary does not link procgen.
- No licence setting: a project that wants one licence on every baked file records it on the
  bake file.

Person check:
- Decided (delegated, Decision Maker, 2026-11-29), batch32-ruling.md P3; held only until PROC-23 is done.
- `Origin::Procedural`'s new fields (`graph_hash`, `node`, `step`) and the `node` format
  `<id>.<pin> <type>@<version>`: they are written into every baked file's `.meta`.
- The new crate edge `euc_procgen_bake` → `euc_asset_pipeline` (no `layers.ron` change).
- The asset type `euc.procgen.field`, and that baked `.procset.ron` files and manifests are still
  packed as data like every RON source.
- That procedural entries need no approval.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) `cargo-deny` and Miri were not run in the container; the eucalyptus MCP server did not
  connect, so the task board was not updated.

**Spec.** [procedural-generation.md](../../modules/world/procedural-generation.md) (Integration
points: asset-database, asset-pipeline).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch44-ruling-b.md` B8; record `reviews/done-sweep/PROC-22.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; `euc_procgen_bake` `tests/cook.rs` at L9743; PROC-23 done in #952). Every dependency is `done`.

### PROC-23 Source inputs, field overrides and lock regions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | PROC-10 | done |

**Goal.** Split from PROC-10. Three kinds of authored data reach a bake. **Source inputs**: a
painted mask or a height stamp, saved as a `.procfield`, is read by a graph node whose
parameters carry the file's content hash, so the hash reaches the node's key, the proc DDC and
the bake's manifest, and a changed file misses exactly the nodes that read it. **Field deltas**:
a hand sculpt on a generated height field, or paint on a generated mask, is a delta field kept
beside the override file and added after generation, so it survives a re-bake. **Lock regions**:
every element of an output inside a rectangle, or every sample of a field inside it, held as it
was when the region was locked, whatever generation now makes there. Gate: a re-bake after an
upstream edit keeps a sculpted delta and a locked region bit for bit, and a changed source file
misses exactly the nodes that read it.

**Read first.** Module spec: "Pipeline from intent to streamed content" (authored intent),
"Overrides and stable IDs", "Data formats and schemas" (override patches, baked outputs),
"Risks and open questions" (lock regions before large upstream edits), module rules 1 to 3
below. PROC-10 above (the bake step, its inputs, `.procfield`, the override file and its
report) and PROC-04 (node keys and the proc DDC). `euc_procgen` `context.rs` (`GenContext`),
`evaluator.rs` (where the context is made), `nodes/fieldops.rs` (a field node);
`euc_procgen_bake` `bake.rs`, `overrides.rs`, `sets.rs`, `manifest.rs`.

**Change.**
- `euc_procgen`: `src/sources.rs` (new: `SourceRaster`, `SourceInputs`, binding a graph's
  source nodes to their files), `src/nodes/source.rs` (new: `source.height@1` and
  `source.mask@1`), `src/context.rs` (`GenContext::sources`), `src/evaluator.rs`
  (`Evaluator::with_sources`), `src/nodes/mod.rs`, `src/lib.rs`, `tests/sources.rs` (new), and
  the four tests that build a `GenContext` by hand.
- `euc_procgen_bake`: `src/inputs.rs` (new: `BakeFiles`), `src/overrides.rs` (field deltas,
  lock regions, their issues), `src/bake.rs` (`Baker::bake_with`, `double_cook_with`, the files
  as step inputs, applying deltas and locks), `src/manifest.rs` (`inputs`), `src/sets.rs`
  (`BakedField::crop`, `BakedSet::inside`), `src/lib.rs`, `tests/sources.rs` and
  `tests/layers.rs` (new).
- No new crate, crate edge, third-party dependency or setting.

**API.**

```rust
// euc_procgen sources.rs
pub struct SourceRaster { pub resolution_m: f32, pub field: Field }   // sample (x, z) at (x·res, z·res) m
pub struct SourceInputs { /* asset content path → (BLAKE3 as 64 hex digits, Arc<SourceRaster>) */ }
impl SourceInputs {
    pub fn new() -> Self;
    pub fn insert(&mut self, asset: &str, hash: [u8; 32], raster: SourceRaster) -> Result<(), ProcError>;
    pub fn get(&self, asset: &str) -> Option<(&str, &SourceRaster)>;
    /// Writes each source node's `hash` parameter from its file; refuses a node whose file is missing.
    pub fn bind(&self, graph: &mut ProcGraph) -> Result<(), ProcError>;
}
pub fn source_assets(graph: &ProcGraph) -> Result<Vec<(NodeStableId, String)>, ProcError>;
pub fn is_source_node(name: &NodeTypeName) -> bool;
// GenContext gains `pub sources: Option<Arc<SourceInputs>>`; Evaluator gains `with_sources`.

// euc_procgen_bake inputs.rs
pub struct BakeFiles { /* content path → bytes */ }
impl BakeFiles { pub fn new() -> Self; pub fn insert(&mut self, path: &str, bytes: Vec<u8>); pub fn get(&self, path: &str) -> Option<&[u8]>; }

// overrides.rs: two new lists in `<bake>.procoverrides.ron`, left out when empty
pub struct FieldDelta { pub pin: PinRef, pub file: String }            // a `.procfield` beside the override file
pub struct LockRegion { pub pin: PinRef, pub rect: GridRect, pub held: Held }
pub enum Held { Elements(Vec<LockedElement>), Field(String) }          // the field: a `.procfield` file
pub struct LayerIssue { pub pin: PinRef, pub layer: String, pub issue: LayerProblem }
pub enum LayerProblem { NoSuchOutput, WrongKind, Mismatch(String), OutsideRegion, DroppedTwin { element: ElementId } }
// Issue gains `InsideLock`; OverrideReport gains `layers_applied` and `layers`.
impl OverrideSet { pub fn files(&self) -> Vec<&str>; }
impl LockRegion { pub fn of_set(pin: PinRef, rect: GridRect, set: &BakedSet) -> Self; }

// sets.rs
impl BakedField { pub fn crop(&self, rect: GridRect) -> Option<BakedField>; }

// bake.rs
impl Baker<'_> {
    pub fn bake_with(&self, spec: &BakeSpec, graph: &ProcGraph, overrides: &OverrideSet, files: &BakeFiles) -> Result<BakeResult, BakeError>;
    pub fn double_cook_with(&self, spec: &BakeSpec, graph: &ProcGraph, overrides: &OverrideSet, files: &BakeFiles) -> Result<bool, BakeError>;
}
// manifest.rs: `inputs: Vec<ManifestInput { path, hash }>`, left out when empty
```

**Steps.**
1. **Source nodes.** `source.height@1` (a height field) and `source.mask@1` (a mask) read a
   raster from `ctx.sources` by the `asset` parameter (a content path) and refuse to run when
   the raster's hash is not the node's `hash` parameter, or the `hash` is empty: the graph must
   be bound first, so a source can never reach a key without its hash. Each sample is the
   raster read bilinearly at the sample's world place, moved by `offset_x_m`, `offset_z_m` and
   grown by `scale` (so the same file can be stamped in several places), times `amplitude`,
   and `outside` where the raster does not reach; a mask is held to 0 to 1. A sample that lands
   on a raster sample takes it exactly. Per-sample and halo-free, so the value does not depend
   on the tiling. `f64` arithmetic and `floor` only.
2. **Binding.** `SourceInputs::bind` writes each source node's `hash` from the file supplied
   for its `asset`. A bake binds the graph before it compiles it, so the graph text the step is
   keyed on, every node key downstream of a source, the proc DDC entries and the manifest's
   node keys all carry the hash; nodes that do not read the source keep their keys.
3. **Files a bake reads.** `Baker::bake_with` takes the source files and the override layers'
   files as `BakeFiles`. Each is a step input named `file:<path>`, in path order. A missing
   file is a `BakeError`, never a silently empty layer. A bake with no source nodes and no
   layers has exactly PROC-10's inputs, so existing bakes keep their step key.
4. **Field deltas.** One delta per field output: a `.procfield` of the output's kind at the
   bake's resolution, added sample by sample where it overlaps the region (a mask is held to
   0 to 1 after it). A delta for an element set is `WrongKind`, one of another kind or
   resolution `Mismatch`, one that misses the region `OutsideRegion`; none of those is applied.
5. **Lock regions.** A region is a rectangle of the bake's lattice on one output. On an element
   set every element whose place (PROC-10's: a spline's first point) lies inside it is replaced
   by the held elements; a held element outside the rectangle is a `Mismatch` and the region is
   not applied. A generated element elsewhere with a held element's id is dropped and reported
   (`DroppedTwin`), so ids stay unique. On a field the held `.procfield` (same kind,
   resolution and rectangle) is written over the samples. Regions on one output may not
   overlap. A patch made inside a region (its `at`) is reported `InsideLock` and not applied:
   the region holds that place. Order: generation, patches, then deltas, then regions.
6. **Formats.** The override file keeps `version: 1` and its text when it has no deltas or
   regions, and is written as `version: 2` when it has either, so an older engine refuses it by
   version. The manifest gains `inputs` (every file a bake read, with its BLAKE3), and the
   report `layers_applied` and `layers`, each left out when empty: a PROC-10 bake's manifest
   text is unchanged. `BAKE_STEP_VERSION` stays 1 and `PROC_DDC_VERSION` stays 2: no existing
   input bakes to different bytes. Decoders never panic: a damaged `.procfield` is a
   `BakeError`.
7. **Helpers for editors.** `LockRegion::of_set` captures the elements a baked set holds in a
   rectangle; `BakedField::crop` cuts the held field. The studio makes deltas and regions.

**Tests.** `euc_procgen/tests/sources.rs`: `a_source_node_reads_its_raster_and_lands_on_samples_exactly`,
`a_stamp_moves_and_scales`, `an_unbound_or_changed_source_is_refused`,
`a_source_is_the_same_for_any_tiling`, `binding_changes_exactly_the_keys_that_read_the_source`.
`euc_procgen_bake/tests/sources.rs`: `a_changed_source_file_misses_exactly_the_nodes_that_read_it`
(proc DDC stats per node), `a_bake_with_sources_is_the_same_for_any_worker_count`,
`a_missing_or_damaged_source_file_is_refused`, `the_manifest_lists_the_files_a_bake_read`.
`euc_procgen_bake/tests/layers.rs` (the gate): `a_sculpted_delta_and_a_locked_region_survive_an_upstream_edit`
(bit for bit, after a seed and a parameter change), `a_locked_region_holds_elements_and_drops_twins`,
`a_patch_inside_a_locked_region_is_reported`, `layers_that_do_not_fit_are_reported`,
`a_bake_without_layers_keeps_its_step_key` (the key and the bytes equal a PROC-10 bake's),
`a_bad_override_file_with_layers_is_refused` (two deltas on one pin, overlapping regions, a bad
file name). Unit tests: override files with layers round-trip and write `version: 2`;
`BakedField::crop`.

**Settings.** None.

**Done when.** `cargo test -p euc_procgen -p euc_procgen_bake`, `cargo run -p xtask --
check-deps`, `check-server` and `cargo run -p xtask -- ci` pass.

**Review.** A source reaches the bake only through a hashed parameter and a declared step input;
nothing reads a file inside a node. A bake with no sources or layers has PROC-10's key and
bytes. A delta or region that does not fit is reported, never applied to a guess. Held values
come back bit for bit.

**Built (review).** As above. Provisional on: PROC-10 (done), whose bake step, override file
and manifest this extends, and through it PROC-04 (review). Choices made here, for a person to
confirm:
- **Sources reach nodes through the context, keyed by a hashed parameter.** `GenContext` gains
  `sources: Option<Arc<SourceInputs>>` (the rasters of a run by content path and hash) and
  `Evaluator::with_sources`; the source nodes read only that, and refuse to run when their
  `hash` parameter is empty or names another file. Binding (`SourceInputs::bind`) writes the
  hash into the graph before it compiles, so the node key, everything downstream of it, the
  proc DDC and the bake step's graph text all carry it, and a node that does not read the
  source keeps its key (tested at both levels). A node never opens a file. The other choices
  (a node type that holds its own store, or the bake substituting rasters into a node) would
  have hidden the data from the key or from the Strict step's inputs.
- **One source format: `.procfield`.** A painted mask or stamp is the bake's own field format
  (rectangle and resolution place it in the world); the node moves it by an offset, grows it by
  a scale and multiplies it, bilinear, exact on its own samples, `f64` and `floor` only (no
  trig, so no rotation yet). PNG or EXR import (the spec's zoning and mask maps) is the asset
  pipeline's, as an importer to `.procfield`. A height file may be read as a mask (held to 0 to
  1): a height brush is a fair mask.
- **Every file is a declared step input.** `BakeFiles` (content path or layer name to bytes) goes
  in beside the graph; each file a bake needs is the input `file:<path>`, and only those, so a
  file the graph does not read changes nothing. Missing or damaged files stop the bake
  (`BakeError::Input`); a person's layer is never silently dropped.
- **Deltas and held fields are files, not RON.** A sculpt covers thousands of samples; the
  override file names a `.procfield` beside it (lower-case name, no folder) and the manifest
  records each file's hash. Held elements are inline (RON, by id), like PROC-10's locks.
- **Order and conflicts.** Generation, patches, deltas, then regions. A patch made inside a
  region is `InsideLock` and not applied (the region holds that place); regions on one output
  may not overlap (`OverrideSet::lock` replaces the one a new region overlaps); a generated
  element outside a region with a held element's id is dropped and reported (`DroppedTwin`),
  since ids must stay unique and the held one is the person's. A delta on a mask is held to
  0 to 1 after it is added.
- **No version bumps.** The override file is written as format 1 when it has no layers (its
  text is PROC-10's) and format 2 when it has, so an older engine refuses it by version. The
  manifest's `inputs`, the report's `layers_applied` and `layers` and an output's `layers` are
  left out when empty. `BAKE_STEP_VERSION` stays 1 and `PROC_DDC_VERSION` stays 2: no existing
  input bakes to different bytes. Checked across versions: a bake (with and without a patch)
  cooked by main's code into a cache was a cache hit with the same bytes on this branch. One
  existing test changed for that reason: `a_bad_override_file_is_refused` now uses format 3 as
  the "newer" file, since 2 is now read.
- The tiling test over every built-in node skips the two source nodes (it runs without
  sources); `a_source_is_the_same_for_any_tiling` holds them to it instead.

Still open:
- A delta on a height field changes the baked field, not what the graph made from it: placements
  on the ground (`scatter.place@1`) and masks from height are made before the delta is added. A
  sculpt that should move what stands on it needs the delta inside the graph (a source node of
  the delta, blended in) or a second stage; the spec's stack of graphs (each stage reading the
  previous one's baked outputs) is the intended way.
- Rotated stamps (needs deterministic trig from `euc_math`), PNG and EXR masks (an importer), and
  sources of other kinds (point sets, splines: sketch splines are `points.anchors@1` for now).
- Making deltas and regions in the studio (`OverrideSet::set_delta`, `lock`,
  `LockRegion::of_set`, `of_field`, `BakedField::crop` are its helpers; the studio is another
  repository), and `procgen.orphans` (PROC-12) listing layer issues beside patch issues.
- PROC-22 records `BakeResult::provenance` in the asset database; the manifest's `inputs` are
  what it can name as the bake's sources.
- Person check: the formats: override file format 2 (`deltas`, `locks`), the manifest's `inputs`,
  the report's `layers`, and the source nodes' parameters (`source.height@1`, `source.mask@1`);
  changing any of them changes baked bytes or keys.
- Person check: `GenContext` gains a public field (`sources`), which a plugin that builds a
  context by hand (tests) must now set.
- Person check: `cargo-deny` and Miri were not run in the container; the eucalyptus MCP server did
  not connect, so the task board was not updated.

**Spec.** [procedural-generation.md](../../modules/world/procedural-generation.md) (Overrides and
stable IDs; Pipeline: authored intent).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch40-ruling-a.md` "PROC-23: MARK"; record `reviews/done-sweep/PROC-23.md`.
Person checks made (delegated): the formats (override file format 2, the manifest's `inputs`, the report's `layers_applied` and `layers`, the source nodes' parameters) approved; `GenContext::sources` approved (architect).

### PROC-24 Highways meet a shared town at one height

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PROC-09, PROC-20 | done |

**Goal.** Found by PROC-20's gate. `road.highway@1` sets each link's heights with its own
cut-and-fill profile, so two highways that end at one anchor can end there at different
heights: on PROC-20's gate hills one shared town has its ends 1.2 m apart (a junction still
forms) and the other 3.3 m apart (more than terrain's `max_height_gap_m`, so no junction forms
and the conform flattens the ground to one road). Every anchor gets one height, every highway
that ends at it ends at exactly that height, and each profile is pinned through its two anchors
while still climbing no faster than `max_grade`. Gate: on PROC-20's hills every shared town's
ends are the same bits and `find_junctions` makes a junction at every shared town.

**Read first.** Module spec: "Road networks" (step 1, highways), invariants 1 and 5, "Known
traps for agents" (bump `@version` when the output changes). PROC-09 above (`grade_profile`,
the spanning tree, why heights balance cut and fill), PROC-20 above (its Still open note and the
gate in `euc_procgen_bake/tests/roads.rs`), PROC-04 and PROC-10 (node keys carry
`node@version`, so a bump misses the proc DDC and the bake cache for the node and everything
downstream). Terrain build spec TERR-07 (`find_junctions`, `JunctionParams::max_height_gap_m`).
`euc_procgen_nodes_offline/src/highway.rs`.

**Change.**
- `euc_procgen_nodes_offline`: `src/highway.rs` (anchor heights, the pinned profile, the node
  becomes `road.highway@2`), `src/lib.rs` (docs), `tests/highway.rs` (new tests, the graph
  names `@2`), `tests/erosion.rs` (the registry list names `@2`).
- `euc_procgen_bake`: `tests/roads.rs` (the gate asserts every shared town meets; the graph
  names `@2`).
- `euc_procgen`: `src/nodes/roads.rs` (a doc comment names the node).
- The module spec's Implementation status and "Road networks", `progress.md`.
No new crate, dependency, layer edge or setting.

**API.**

```rust
// euc_procgen_nodes_offline::highway
/// One height per anchor: each anchor's ground height, made consistent along the tree so that
/// every link can climb between its two ends at `grade` over its route length. `links` are
/// `(a, b, route length in metres)`; the result is the mean of the highest heights on or under
/// the ground and the lowest on or over it that change by at most `grade` per metre of route.
pub fn anchor_heights(ground: &[f64], links: &[(usize, usize, f64)], grade: f64) -> Vec<f64>;
/// `grade_profile` pinned to `ends`: the free profile clamped between the two cones of slope
/// `grade` from the ends, the ends exactly as given.
pub fn pinned_profile(ground: &[f64], gaps: &[f64], grade: f64, ends: [f64; 2]) -> Vec<f64>;
// `Highway` is `road.highway@2`; `@1` is no longer registered.
```

**Steps.**
1. **Routes first.** Every spanning-tree link is routed and smoothed as in PROC-09, giving its
   control points and route length (two anchors in one place are a link of length 0 with no
   road, so they share a height).
2. **Anchor heights.** For each anchor `a`, with `D(a, b)` the route length along the tree:
   `low_a = min_b(ground_b + grade · D(a, b))`, `high_a = max_b(ground_b − grade · D(a, b))`,
   height `(low_a + high_a) / 2`. Both are no steeper than `grade` along every link, so their
   mean is too, and every link can climb between its anchors. Where every link already can,
   each anchor's height is its ground height. Distances by a walk of the tree from each
   anchor in anchor order; plain `f64` arithmetic.
3. **Pinned profiles.** Each link's free profile (`grade_profile`, as PROC-09) is clamped
   between `max(h_a − grade · s, h_b − grade · (L − s))` and
   `min(h_a + grade · s, h_b + grade · (L − s))`, `s` the distance along the route and `L` its
   length; the end points are set to `h_a` and `h_b` exactly. Away from the anchors the
   profile is PROC-09's; near them it bends to the anchor's height within the grade.
4. **Version.** The output changes, so the node is `road.highway@2` and `@1` is dropped from
   the registry: a graph naming `@1` fails to compile with an unknown node type, and every
   key from the highway node down changes, so no cache entry made by `@1` is reused.

**Tests.** `euc_procgen_nodes_offline/tests/highway.rs`:
`highways_that_share_an_anchor_end_there_at_one_height` (the four hill towns: each town's ends
are the same bits, and equal to the ground at the town where the links allow),
`anchors_steeper_than_the_grade_get_heights_the_grade_can_join` (two towns on a ramp steeper
than `max_grade`: ends differ by at most `max_grade` times the route length and no two control
points are steeper); the existing grade, radius, wall, tiling and reseed tests pass unchanged
but for the version. Unit tests: `anchor_heights` (a feasible tree keeps the ground, an
infeasible one is pulled within the grade, two anchors in one place share a height),
`pinned_profile` (the ends exact, the grade held, flat ground with equal ends unchanged).
`euc_procgen_bake/tests/roads.rs`: `baked_highways_become_terrain_roads_that_cook_and_meet`
asserts a height gap of 0 and a junction with every arm at both shared towns.

**Settings.** None.

**Done when.** `cargo test -p euc_procgen_nodes_offline -p euc_procgen_bake -p euc_procgen`,
`cargo run -p xtask -- check-plan`, `check-deps` and `cargo run -p xtask -- ci` pass.

**Review.** Every highway ending at an anchor ends at that anchor's height, bit for bit; no two
control points are steeper than `max_grade`; the node uses no transcendental function, clock or
hashed container; the version is bumped and nothing else still names `road.highway@1`.

**Built (review).** As above, in `euc_procgen_nodes_offline` (`src/highway.rs`, its tests) and
the PROC-20 gate (`euc_procgen_bake/tests/roads.rs`). On the gate's hills the two shared towns'
ends were 1.2 m and 3.3 m apart; both are now 0 (the same bits), and `find_junctions` makes a
junction with an arm for every highway at both. No new crate, dependency, layer edge or setting.
Provisional on: PROC-09 and PROC-20 (done), whose node and gate this changes, and through them
PROC-10 and PROC-21. Choices made here, for a person to confirm:
- **The anchor's own ground, where the links allow.** A town sits on its ground, so a feasible
  tree keeps each anchor's ground height exactly (tested on the hills: every town's ends are its
  ground sample). Where a link cannot climb between its towns' ground at `max_grade` over its
  route, the heights are the mean of the highest and lowest grade-limited heights along the
  tree, the same cut-and-fill rule PROC-09 uses along a route, so every link can be built
  within the grade and the anchors move as little as the tree needs. The alternative, the mean
  of each link's free end heights, would depend on how many links a town has and could still
  leave a link too steep.
- **Pinned by clamping, not a second profile.** Each link keeps PROC-09's balanced profile and
  is clamped into the two cones of slope `max_grade` from its ends; the clamp of a profile no
  steeper than the grade between two such bounds is no steeper either, so the grade holds
  everywhere and only the stretch near a town changes. The ends are set to the anchor height
  exactly so every highway at a town carries the same bits.
- **Route length, not straight distance.** Heights are made consistent over the length of each
  routed and smoothed line, so routes are now made for every link before any height is set.
  Two anchors in one place are a link of length 0 (still no road) and share a height.
- **Version 2, version 1 dropped.** The output bytes change, so the node is `road.highway@2`
  (the module's trap: a format change without a bump reuses stale cache entries). Every node key
  from the highway down, and so its proc DDC entries and PROC-10's bake cache keys and
  manifest, changes; no `@1` entry is reused, and the next bake re-routes. `@1` is not kept
  registered: it is the buggy profile, nothing in the repository or shipped content names it,
  and a graph that does fails to compile with an unknown node type, which says what to change.
  No pinned golden covers highway bytes (PROC-10's and PROC-20's tests compare runs, not
  hashes), so none changed; PROC-20's spline-write bytes change with the heights.

Still open:
- Towns that a designer wants above or below their ground (a raised plaza, a cutting) have no
  height parameter on `points.anchors@1`; anchors are 2D. A `y` per anchor would pin it.
- Person check: dropping `road.highway@1` from the registry rather than keeping it beside
  `@2`; and taking the anchor's ground as its height (rather than a balanced height) where the
  grade allows.
- Person check: `cargo-deny` and Miri were not run in the container; the eucalyptus MCP server
  did not connect, so the task board was not updated.

**Spec.** [procedural-generation.md](../../modules/world/procedural-generation.md) (Road
networks, step 1).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch40-ruling-a.md` "PROC-24: MARK"; record `reviews/done-sweep/PROC-24.md`.
Person checks made (delegated): dropping `road.highway@1` approved; the anchor's ground as its height where the grade allows approved.

### PROC-25 Procgen follows the DDC's shared-cache settings

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | PROC-04 | done |

**Goal.** Filed by the PROC-04 done ruling (`reviews/done-sweep/batch27-ruling-B.md` P-PROC-04c; `reviews/done-sweep/retro-PROC-04.md` S1). Remove
`procgen.cache_remote` from `procedural-generation.settings.ron` and the module spec's settings
table, and say in the spec that procgen follows `ddc.shared_url` and `ddc.shared_write`. A second
switch for one step's entries would let the two disagree; if proc pieces later flood the shared
cache, the remedy is a per-step policy in `euc_ddc`.

**Tests.** `check-settings` passes with the key gone; the proc DDC tests pass unchanged.

**Spec.** [procedural-generation.md](../../modules/world/procedural-generation.md) (DDC), PROC-04.

**Built.** `procgen.cache_remote` is gone from `procedural-generation.settings.ron` and
from the module spec's CVar table; nothing in the engine read it. The spec now says that procgen's
DDC entries follow `ddc.shared_url` and `ddc.shared_write` like every other step's, and that a
per-step policy in `euc_ddc` is the remedy if proc pieces ever flood the shared cache. Tests:
`check-settings` passes; the proc DDC tests (`euc_procgen` `tests/ddc.rs`) pass unchanged.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch42-ruling-b.md` PROC-25, a retro read of #927 (`b524dbd6`) on main against `reviews/p4-pr927-postmerge-review.md`; record `reviews/done-sweep/PROC-25.md`.

### PROC-26 Highway end stretches are checked against avoid

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | PROC-09 | done |

**Goal.** Filed by the PROC-09 done ruling (`reviews/done-sweep/batch27-ruling-B.md`;
`reviews/done-sweep/retro-PROC-09.md` S1). After routing, `evaluate` moves the first and last
points onto the anchors (`highway.rs`, `line[0] = [pa.x, pa.z]`), and that stretch (up to
`step_m / √2`, 11 m at the default) is never passed to `Blocker::clear`; nor does
`Lattice::route` check the start cell's own `avoid`. So an anchor beside a thin wall can be
joined through it, and an anchor on blocked ground gives a road on it. Refuse an anchor where
`avoid` is 1, with the anchor in the reason; check each end stretch with the blocker, and when it
is blocked, route from the anchor's nearest clear cell or fail with the reason. Due before
PROC-20 consumes highways. Gate: no stretch of any highway, its ends included, crosses ground
where `avoid` is 1, on hand-made walls and on seeded random blocks and anchors.

**Read first.** Module spec: "Road networks" (step 1), invariants 1 and 5, "Known traps for
agents" (bump `@version` when the output changes). PROC-09 above (the routing, `Blocker`, the
smoothing that never puts the line on blocked ground) and its done ruling and retro; PROC-24
above (the last version bump and how it was recorded); PROC-11 above (the reference world
`pg_valley_1km`, whose highways are kept off the water by `avoid`, and its goldens).
`euc_procgen_nodes_offline/src/highway.rs` (`Blocker`, `Lattice::route`, `evaluate`),
`euc_procgen/src/error.rs`.

**Change.**
- `euc_procgen`: `src/error.rs` (`ProcError::Anchor` and `AnchorProblem`), `src/lib.rs` (the
  export), `src/nodes/roads.rs` (a doc comment names the node).
- `euc_procgen_nodes_offline`: `src/highway.rs` (the refusal, end cells, ends that keep every
  stretch clear, the blocker's sample-line crossings, the node becomes `road.highway@3`),
  `src/lib.rs` (docs), `tests/highway.rs` (new tests and a `test.blocks@1` mask node; the graph
  names `@3`), `tests/erosion.rs` (the registry list names `@3`).
- `euc_procgen_bake`: `src/reference.rs` (`OFFLINE_NODE_TYPES` names `@3`), `tests/roads.rs`
  (the graph names `@3`).
- `engine/content/world/reference/`: `pg_valley.procgraph.ron` (names `@3`) and
  `pg_valley_1km.golden.ron` (re-blessed, below).
- The module spec's Implementation status, `progress.md`.
No new crate, dependency, layer edge or setting.

**API.**

```rust
// euc_procgen, error.rs
pub enum ProcError {
    // …
    /// An anchor no road can end at: its id and where it is in world metres.
    Anchor { node: NodeTypeName, anchor: OutputElementId, x: f64, z: f64, problem: AnchorProblem },
}
#[non_exhaustive]
pub enum AnchorProblem {
    OnBlockedGround, // the anchor stands where avoid, read between samples, is 1
    Walled,          // no routing cell within two steps is reached by a clear straight stretch
}
// euc_procgen_nodes_offline::highway: `Highway` is `road.highway@3`; `@2` is no longer registered.
```

**Steps.**
1. **Anchors first, in anchor order.** An anchor where the avoid mask read between samples is 1
   is refused (`AnchorProblem::OnBlockedGround`). Otherwise its **end cell** is its nearest
   routing cell (as before) when that cell is not blocked and the straight stretch from the
   anchor to it is clear; else, of the cells within `2 · step_m` of the anchor that are, the
   nearest, ties by lower row and then lower column (the lower cell index); none gives
   `AnchorProblem::Walled`. Every anchor is checked before any link is routed, so which anchor
   is reported does not depend on the spanning tree.
2. **Routes between end cells.** A* runs from one end cell to the other as before; every move
   is checked by the blocker.
3. **Ends on the anchors, every stretch clear.** The anchor takes its end cell's place in the
   line where the stretch from it to the next cell is clear (as before), and comes before its
   end cell otherwise. The stretch to the end cell is clear by step 1 and every move by step 2,
   so every stretch of the line is. A route of one cell (both anchors share an end cell) is the
   two anchors where the stretch between them is clear, else the anchors with the cell between.
   Simplification and relaxation already keep every stretch they make clear; a debug assertion
   checks the final line.
4. **A blocker that sees thin walls.** `Blocker::clear` read a stretch at points at most
   `min(res / 2, step_m / 4)` apart; the mask read between samples is 1 on a wall one sample
   thick only along its own sample column, so those points saw it only when one landed exactly
   on it (knight moves stepped over such walls). It now also reads the stretch wherever it
   crosses a sample row or column, with the crossed coordinate set exactly on it in sample
   units, so a crossing of any blocked sample edge is seen. These reads only add to the old
   ones: anything blocked before is still blocked.
5. **Version.** The output changes for some inputs, so the node is `road.highway@3` and `@2` is
   dropped from the registry, as PROC-24 did with `@1`: every node key from the highway down
   changes, so no proc DDC or bake cache entry made by `@2` is reused.

**Tests.** `euc_procgen_nodes_offline/tests/highway.rs`:
- `an_anchor_beside_a_thin_wall_is_not_joined_through_it`: a one-sample wall at x = 500 with a
  gap, one anchor 3 m east of it whose nearest cell is west of it and the other far west. Before
  this WP the road ran 403 m straight through the wall; now it leaves east and crosses x = 500
  once, in the gap.
- `an_anchor_on_blocked_ground_is_refused_with_its_name`: the error is exactly
  `ProcError::Anchor` with the anchor's id, position and `OnBlockedGround`, and the text names
  the position.
- `an_anchor_walled_in_beyond_reach_is_refused`: a ring of blocked ground 4 m to 12 m round the
  anchor gives `Walled`.
- `an_anchor_whose_nearest_cell_is_blocked_starts_from_the_nearest_clear_one`: the anchor's
  nearest cell is under a block (before, the link failed: no move leaves blocked ground); the
  road is built and no stretch meets the block.
- `seeded_highways_never_cross_blocked_ground`: 40 seeded cases of three to eight sample-aligned
  blocks, two to five anchors (every other one just outside a block's edge), `step_m` 8, 16 or 32
  and `min_radius_m` 0, 60 or 250. Each run either refuses with a typed anchor error or "cannot be
  joined", or gives highways none of whose stretches meets a block shrunk by `res / 4` (the
  depth the blocker's spacing guarantees it sees, computed exactly by clipping); at least 25 of
  the 40 are built.
- The existing grade, radius, wall-gap, no-way, tiling, reseed and shared-height tests pass
  unchanged but for the version. The four anchor tests and the property test fail on the old
  code.

`euc_procgen_bake/tests/reference.rs` passes against the re-blessed goldens.

**Settings.** None.

**Done when.** `cargo test -p euc_procgen -p euc_procgen_nodes_offline -p euc_procgen_bake`,
`cargo run -p xtask -- check-plan`, `check-deps` and `cargo run -p xtask -- ci` pass.

**Review.** No stretch of a highway crosses ground where `avoid` is 1, its ends included; an
anchor on such ground is refused with its id; the end cell is chosen by a stated rule with no
hashed container, clock or transcendental function; inputs whose stretches were all clear get
the same bytes as before (only the version in the keys moves); the version is bumped and nothing
else names `road.highway@2`.

**Built.** As above. Provisional on: PROC-09 (done) and PROC-24 (review), whose node
this changes, and through them PROC-10, PROC-11, PROC-20 and PROC-21, whose outputs downstream
of the highway move with it. Choices made here, for a person to confirm:
- **Refuse an anchor on blocked ground; do not move it.** An anchor is a designer's town; a
  town on water or in a protected area is a contradiction in the inputs, and quietly moving
  the road's end off it would leave the town unjoined where the designer put it and hide the
  fault. The error names the anchor's id and position so the list can be fixed.
- **Reroute from the nearest clear cell, rather than fail, when only the end stretch is
  blocked.** An anchor beside a wall is legitimate (a town on a river bank); its nearest cell
  being across the wall is an accident of the lattice. The search is bounded to `2 · step_m`, so
  an end stretch stays short and no anchor is joined by a long straight line that skipped the
  grade costs; beyond that the anchor is refused as `Walled`. The anchor's own nearest cell is
  tried first, exactly as before, so a clean anchor gets the same cell and the same bytes; ties
  among the fallback cells go to the lower row, then the lower column.
- **The anchor keeps the old place in the line where it can.** It replaces its end cell when
  the stretch to the next cell is clear (the old behaviour), and is put before the end cell
  only when it is not, so every stretch is clear without changing clean routes.
- **The blocker reads sample-line crossings too.** Without it the end-stretch check, and every
  move and smoothing check, missed walls one sample thick (and the edges of blocked areas) wherever
  no read landed exactly on them; the thin-wall test needs it. Exact crossing points are plain
  `f64` arithmetic in sample units. It only adds reads, so routes change only where a stretch
  crossed blocked ground before.
- **Typed errors.** `ProcError::Anchor` with `AnchorProblem` (non-exhaustive) instead of a
  `NodeFailed` string, so a tool can point at the anchor. "Cannot be joined" stays a
  `NodeFailed` reason, as PROC-09 tested it.
- **Version 3, version 2 dropped**, per the module's trap and PROC-24's precedent: `@2` routes
  through blocked ground, nothing in the repository names it after this change, and a graph
  that does fails to compile with an unknown node type.
- **The reference world re-blessed.** `pg_valley_1km`'s towns are not on the water and their
  nearest cells were all clear (checked: no end cell fell back and no anchor was put before its
  end cell), so the new end handling changed nothing there. But three
  stretches of the old highways touched ground where the water mask is exactly 1, at about
  (125, 118), (−336, −121) and (−49, 49), which the old point reads missed. With the stricter
  blocker those moves are refused and A* finds another cheapest path, so two of the three
  highways take a different line, one from its first control point (ends unchanged, the same
  three splines; two junctions before TERR-32, one after it merged them). Moved: `highways.procset.ron`, and from it the
  highway mask the scatter excludes, so `trees.procset.ron` (2242 to 2220 elements),
  `boulders.procset.ron`, `bake.manifest.ron` (also the node version), the terrain record,
  tiles, far tiles, road data and foliage (8653 to 8659 instances); `height.procfield`, the five
  biome fields and `towns.procset.ron` did not move. Re-blessed again on top of TERR-32
  (#827), which had re-blessed the road line for its merged junction: the same lines moved,
  the road data still has one junction.

Still open:
- "Cannot be joined" is still a `NodeFailed` reason naming both anchors' positions; a typed
  variant with both ids would let a tool point at them.
- The blocker reads a stretch at sample-line crossings and spaced points, not exactly: a
  blocked area thinner than a sample that is not on a sample line cannot exist (the mask read
  between samples is 1 only on lines and cells of 1-samples), but touching a single isolated
  1-sample exactly at its corner, or running exactly along a blocked edge, is a measure-zero case
  the reads can miss.
- (Delegated, Decision Maker, 2026-12-08: met, qa-lead sign-off for this re-bless, batch40-ruling-b Q1; PROC-11's first-hash approval is PROC-11's.) Person check: the reference world's re-blessed goldens (`pg_valley_1km.golden.ron`), above:
  two highways move where they touched the water's edge, and the trees and boulders beside them
  with the highway mask.
- (Delegated, Decision Maker, 2026-12-08: decided as built, batch40-ruling-b B1.) Person check: refusing an anchor on blocked ground rather than moving it; the `2 · step_m`
  bound and the tie-break for the fallback end cell; dropping `road.highway@2` from the registry.
- (Delegated, Decision Maker, 2026-12-08: met by the full ci at 356e91b5.) Person check: `cargo-deny` and Miri were not run in the container (or say which ran, in the
  PR); the eucalyptus MCP server did not connect, so the task board was not updated.

**Spec.** [procedural-generation.md](../../modules/world/procedural-generation.md) (Road
networks, step 1), PROC-09.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch40-ruling-b.md` B1, #830 (`0781b3b6`) read on main, with no new read as B1 allows now that PROC-24 and PROC-11 are marked (this PR); the re-blessed golden approved, batch40-ruling-b Q1. Neither its crates nor the golden changed on main after 356e91b5. Record `reviews/done-sweep/PROC-26.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri; main 6964c53d differs only in docs) and `ci-logs/sweep2/extra-b40.log`. Every dependency is `done`.

### PROC-27 Tensor-field streets

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | PROC-13 | todo |

**Scope.** `city.streets@1` in the offline crate, global, cook-only: optional highways and `avoid`
inputs; districts in `city.layout@1`'s format, each with a basis (grid with angle, or radial with
centre) and spacings. A tensor field from the district bases blended by distance plus the highways'
directions; major and minor streamlines at `arterial_spacing_m` (400) and `local_spacing_m` (100),
clipped to the district and to `avoid`, ends extended onto a road within a snap distance, short dead
ends dropped, noded through PROC-13's planar graph. Output `Road` splines tagged `arterial` and
`local`; their widths include parking where the style has it (PROC-32), and the node's help says so.
Gate: streets inside their district and off `avoid`; no crossing without a vertex; no short dead
end; same-family spacing held; two runs identical; one district's change leaves the others' streets
unchanged; `city.layout@1` over the result passes PROC-13's lot checks. Ruling:
`reviews/p5/proc13-ruling.md` item 9.

### PROC-28 City layouts in the bake

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PROC-13 | todo |

**Scope.** A bake output for `CityLayout` pins as a versioned binary `.proccity` file (magic,
version, mm integers, ids) with manifest entries and `Origin::Procedural` provenance; overrides on
lots and blocks keyed by id (delete, lock; move refused), reported as orphans when gone; a reader API
cook-side consumers (NAV-09's sidewalk cook, population's districts) copy from without a crate edge
to procgen. Ruling: `reviews/p5/proc13-ruling.md` item 9.

### PROC-29 P5 reference city `pg_city_2km`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PROC-27, PROC-28 | todo |

**Scope.** Engine test content naming no game: terrain, highways, streets and layout over 2 km²,
baked with road styles for `arterial` and `local` that have parking (PROC-32), written into terrain,
cooked and streamed with golden hashes like PROC-11. Ruling: `reviews/p5/proc13-ruling.md` item 9.

### PROC-30 Straight-skeleton subdivision

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | PROC-13 | todo |

**Scope.** A robust straight skeleton in `geom2d` on the mm lattice (no GPL-derived code), a lot
subdivision mode using it for deep and irregular blocks, and the skeleton as the inset for
non-convex blocks; usable by PROC-14 for hip roofs. Ruling: `reviews/p5/proc13-ruling.md` item 9.

### PROC-31 Districts and roads from authored layouts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PROC-13 | todo |

**Scope.** `PinData::Polygons`; districts from a zoning raster with a RON legend or a GeoJSON layout
source, and road centrelines from the same source as a `SplineSet` (module spec What to build items
8 and 9), feeding `city.layout@1` and `city.streets@1` in place of the `districts` parameter. Ruling:
`reviews/p5/proc13-ruling.md` item 9.

### PROC-32 Parking lanes in generated streets

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | PROC-20, POP-25 | review |

**Goal.** A road that a bake writes into terrain has a parking lane on both sides if its style says so. Cars park there
and pull in there with nothing else to set up. A bake without the new value stays the same, to the byte.

**Read first.** `reviews/proc32-ruling.md`; PROC-20 above; `euc_population`'s `parking.rs` (`spots_of`) and
`parked_cars.rs` (`is_beside`).

**Change.** `euc_procgen_bake`: `src/spec.rs`, `src/terrain.rs`, `Cargo.toml` (dev-dependencies `euc_population`,
`euc_physics`, `euc_vehicles`), `tests/roads.rs`, `tests/parking.rs` (new). `docs/guide/traffic.md`, the module spec,
`progress.md`.

**API.**

    pub struct RoadStyle {
        // ... after sidewalk_width_m:
        /// Width of a parking lane between the outer lane and the sidewalk on each side of a road, metres;
        /// 0 for none, else 2 to 3. The spline's width must hold it.
        #[serde(default, skip_serializing_if = ...)]   // left out when 0
        pub parking_width_m: f32,
    }
    pub enum SplineIssue {
        // ...
        /// The road is written, but without the parking lanes of its style: with them it needs `needs_m`, and
        /// is `has_m` wide where it is narrowest.
        NoRoomToPark { element: ElementId, needs_m: f32, has_m: f32 },
    }

**Rules.**
1. `RoadStyle::check` takes 0, or 2.0 to 3.0 m, and refuses anything else, not a number too.
2. A `Road` with `lanes_each_way` of 1 or more, in a style with parking, needs
   `2 * (lanes_each_way * lane_width_m + 0.1 + parking_width_m)`. If the least `width_m` of its points is less by more
   than 1 cm, it gets no parking lane on either side, its other lanes are as without, and `NoRoomToPark` is reported.
3. Else the lanes are, left to right: sidewalk, parking `Backward`, the car lanes as before, parking `Forward`,
   sidewalk. The parking lane begins 0.1 m outside the outer car lane; the sidewalk begins where it ends. The 0.1 m is a
   constant with its reason: edge to edge a spot on the outside of a bend would reach into the car lane.
4. The speed is the road's, the kind `Parking`.
5. Rails, paths, rivers and roads without lanes get none and report nothing.
6. A road that terrain refuses is `Invalid` only, not both.
7. The width of the points, the mesh, the paint and the bank do not change.

**Tests.**
- `src/spec.rs`: a style without parking writes no `parking` in its text, and a text without it reads as 0; one with 2.3
  comes back the same; -1, 1.9, 3.1 and not a number are refused, 2.0 and 3.0 are not.
- `tests/roads.rs`, `parking_lanes_lie_between_the_lanes_and_the_sidewalks`: the test graph's lines with lanes of 3.0 m,
  a sidewalk of 2.0 m and parking of 2.3 m. At 10.8 m wide: offsets -6.4, -4.25, -1.5, 1.5, 4.25, 6.4, with widths,
  ways, kinds and speeds; the river has none, and there is no issue. At 10.7 m: the lanes of
  `lanes_and_style_come_from_the_tag_and_unknown_tags_are_reported`, and one issue with 10.8 and 10.7.
- `tests/parking.rs`, `cars_park_along_a_baked_road`: `road.highway@3` between the four towns of `tests/roads.rs`, one
  lane each way, 13.9 m/s, 11.8 m wide, baked, written, through `find_junctions` and `cook_road_data` (default
  parameters) into lane chunks and a `LaneGraph`. In it a town of `euc_population` with every spot taken, and no bodies
  (`max_bodies` 0):
  - each piece of parking lane more than 40 m from a junction has at most three cars fewer than it has whole 6 m;
  - some of these pieces lie on the outside of a bend of less than 400 m, or the test says nothing: assert it;
  - each parked car points the way of the car lane beside it, and stands to the right of it.
- The same file, `a_car_pulls_in_on_a_baked_road`: the same road with no spot taken. A car on it is sent to stop
  150 m on and is at the kerb within a minute (`TrafficStats::at_kerb`), once on each side of the road.
- As before, without a changed assertion: `tests/roads.rs`, `tests/reference.rs` (its golden not blessed),
  `tests/city.rs`, `tests/terrain.rs`, `tests/cook.rs`.

By hand, each must make a test fail: 0 m instead of 0.1 m; `Both` as the way; the parking lanes changed over; the width
not checked; the field written when it is 0.

**Settings.** None. It is part of a style in the bake file.

**Done when.** `cargo test -p euc_procgen_bake`, `xtask check-deps`, `check-server`, `plan` and the affected gate pass,
the reference golden is untouched, and a person has marked it.

**Limits.**
- Both sides or none, the same along the whole road; one narrow point takes the parking from all of it.
- The graph must make its roads wide enough. No node asks for parking: set `width_m`.
- In a bend tighter than about 50 m there are no spots on the inside, as there the 6 m of a spot are too short.
- Parking lanes stop at a junction's mouth, and population keeps 5 m clear of it.
- Turning parking on moves the numbers of a road's lanes, as a sidewalk does. Whatever names a lane by number has to be
  made anew.
- Generated streets come with PROC-27; until then only highways and a game's own nodes make roads.

**Built.** As above. The tests of the bake go from the graph to parked cars and to a car at the kerb in 0.1 s
(optimised), so no gate grows for them. In the test's three roads 42 pieces of parking lane have 1,390 m on the outside
of bends of less than 400 m, and none is more than three cars short of its length; edge to edge 126 m of kerb had no
spot. Each change of "By hand" made a test fail. The body of a car that pulls in and out on the outside and on the
inside of a bend of 250 m was measured: a hatchback of 3.9 m stays inside the parking lane, an SUV of 4.8 m goes 0.05 m
over its outer edge, and both keep 0.5 m from the middle of the road. Review: `reviews/proc32-review.md`.

## Module rules for implementers

1. Same graph, seed and inputs give the same bytes on every machine.
2. Every output is traceable to its nodes (`procgen.explain`); nothing generated is unexplained.
3. Hand overrides survive re-bakes.
4. Generated assets go through the asset database's approval like any other.
