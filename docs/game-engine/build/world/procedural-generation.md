# Procedural generation build spec (`euc_procgen`)

| | |
|---|---|
| Module spec | [world/procedural-generation.md](../../modules/world/procedural-generation.md) |
| Crates | `euc_procgen`, `euc_procgen_nodes_offline` (feature `tools`); neither exists yet |
| Level now | not started |
| Next level | v1: terrain, biomes, scatter and roads (P4); v2: cities, buildings, interiors (P5); v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

Nothing is built. The graph editor UI is a graph-tools concern (`euc_editor_graph` already exists and
has domains); this module owns the graph runtime, the node library and the bake. All WPs are
outlines. Settings: 6 keys, none live.

## Work packages

### PROC-01 API skeleton and graph asset format

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REFL-02 | todo |

**Scope.** Both crates with stub types; the graph asset in RON with round-trip tests.

**Spec.** Task slicing step 1.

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
