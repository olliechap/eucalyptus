# World partition build spec (`euc_world`)

| | |
|---|---|
| Module spec | [world/world-partition.md](../../modules/world/world-partition.md) |
| Crates | `euc_world`, `euc_world_cook` (feature `tools`); neither exists yet |
| Level now | not started |
| Next level | v1 (P4), interiors and in-house index (P5), batched server membership (P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

Nothing is built. The module is first needed at P4, when the P4 game's 11 km × 11 km world frame has to
stream with no loading screens. All work packages here are outlines. Claude expands them into full
WPs against the code as it stands when M1 and P3 are done, because the ECS, IO and asset database
APIs they build on change in M1.

Settings: 19 keys, none live. Each WP makes the keys it reads live.

## Work packages

### WPART-01 API skeleton and cell grid

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ECS-03, MATH-01 | todo |

**Scope.** Create both crates with the module spec's types as stubs, register them in `LAYERS` (L3)
and the workspace. Implement `CellId` (level, x, y, z-slab in a `u64`), `GridDesc`, cell bounds and
loose assignment of entity bounds to cells. Unit tests and an assignment property test.

**Spec.** Task slicing steps 1 and 2; What to build items 1 and 15.

### WPART-02 Cell manifest format, writer and reader

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | WPART-01 | todo |

**Scope.** The cooked manifest (cell → bounds, data layers, payload list, sizes, dependency ids),
written by `euc_world_cook` as an asset-pipeline processor and memory-mapped at boot. Golden manifest
bit-identical across cooks; a random-bytes robustness test on the reader.

**Spec.** Task slicing step 3; What to build item 2; invariant 6.

### WPART-03 Cell state machine on fake IO

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-02, IO-01 | todo |

**Scope.** Every cell state and transition with timeouts, cancellation and retry, driven by IO
requests, tested against `euc_io`'s simulated device.

**Spec.** Task slicing step 4; What to build item 7.

### WPART-04 Streaming sources and the planner

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | WPART-03 | todo |

**Scope.** `StreamingSource` components with per-payload radii and priorities; the per-tick planner
that unions sources, chooses each cell's fidelity, ranks by deadline and importance and issues
requests within byte and count budgets. No prediction yet. Gate: the hole property test with
unlimited IO.

**Spec.** Task slicing step 5; What to build items 4 and 6.

### WPART-05 Predictive look-ahead

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-04 | todo |

**Scope.** Motion models (static, ground vehicle, aircraft, scripted path, spline), time-to-need per
cell turned into IO deadlines. Gate: the `drive_300` bot on `grid_test`.

**Spec.** Task slicing step 6; What to build item 5.

### WPART-06 Activation pipeline and payload kinds

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | WPART-03, ECS-06 | todo |

**Scope.** Decode jobs, `spawn_batch` sliced to `world.activate_budget_ms`, cross-cell references,
`CellActivated`; the `CellPayloadKind` trait with a fake payload. Each real payload kind is its owning
module's WP (terrain, nav, population, procgen, weather).

**Spec.** Task slicing steps 7 and 8; What to build items 3 and 8; invariants 3 and 7.

### WPART-07 Origin rebasing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-04, MATH-06 | todo |

**Scope.** `OriginPolicy` and `OriginShift` at a tick boundary; renderer, audio and VFX consumers
rebase in the same tick; physics keeps its own region origins. Gate: the origin shift integration
test (no visible jump, no impulse).

**Spec.** Task slicing step 9; What to build item 12; invariants 4 and 5.

### WPART-08 HLOD builder

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | WPART-02, APIPE-09 | todo |

**Scope.** Cook-time merged proxies per HLOD level (merged meshes with simplified materials at level
1; impostor atlases from geometry's baker at level 2 and up), incremental rebuild when a cell's
content hash changes, under 60 s.

**Spec.** Task slicing step 10; What to build item 10.

### WPART-09 HLOD runtime

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | WPART-08, WPART-06 | todo |

**Scope.** `HlodSet` selection by screen size with hysteresis, 8-frame dithered cross-fade, and the
rule that HLOD is resident before full content unloads. Gate: `fly_500` with zero holes; golden
screenshots.

**Spec.** Task slicing step 10; What to build item 11; invariant 2.

### WPART-10 Data layers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-06 | todo |

**Scope.** `DataLayer` assets with runtime states, priority order and conditions; switches stream as
diffs. Gate: a night layer toggles without a full reload.

**Spec.** Task slicing step 11; What to build item 9.

### WPART-11 Level instances

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-06 | todo |

**Scope.** `LevelInstance` placements of a sub-level with a transform and an override patch, shared
cooked payload, nesting to depth 4.

**Spec.** Task slicing step 12 (second half); What to build item 14.

### WPART-12 Spatial index and queries

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-01 | todo |

**Scope.** Loose quadtree of active entity bounds plus the manifest for unloaded cells;
`SpatialQuery` for point, sphere, box, frustum and ray against cell bounds. v1 may wrap `rstar`
(MIT/Apache) behind the module's own types.

**Spec.** What to build item 15; Evolution path v1.

### WPART-13 Persistence hooks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-06, REFL-05, GAME-43 | todo |

**Scope.** Per-cell dirty state (destroyed props, moved vehicles, opened doors) saved as reflection
patches so a reloaded cell shows the player's changes. Destroyed authored entities move from the
save's global tombstone list (GAME-43) into each cell's delta, with a save schema bump and a
migration, and the cell loader despawns them before the cell activates.

**Spec.** What to build item 17.

### WPART-14 Budgets, debug views and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WPART-09 | todo |

**Scope.** Streaming metrics and `BudgetMonitor`s, the cell grid overlay and look-ahead cones,
`world.*` tools (query cells, force loads, move sources in headless runs, dump timelines and pop-in
reports) with contract tests. Editor panels are world-editor WPs.

**Spec.** Task slicing step 14; What to build items 18 to 20.

### WPART-15 Interiors and portals

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | WPART-11 | todo |

**Scope.** Interior cells keyed by an exterior cell and portal set, portal-graph streaming, at least
50 seamless doors in the P5 city. Gate: the `interior_hop` bot.

**Spec.** Task slicing step 12; What to build item 13; Evolution path v2.

### WPART-16 In-house spatial index and scene-aware HLOD

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | WPART-12, WPART-09 | todo |

**Scope.** Replace `rstar` with an incremental index; HLOD with baked atlases and night emissive
masks; GPU screen-size estimation for desirability.

**Spec.** Evolution path v2.

### WPART-17 Batched server cell membership

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | WPART-12 | todo |

**Scope.** Server streaming of gameplay payloads only and `SpatialQuery::cell_membership` for many
origins in one pass, for replication at 150 clients. Gate: determinism on replay.

**Spec.** Task slicing step 13; What to build item 16.

### WPART-18 v3: vertical slabs, manifest paging and shard cells

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | WPART-17, WPART-15 | todo |

**Scope.** Vertical slabs, a manifest streamed by L4+ regions for the 200 km² world, per-shard cell
sets from replication's mesh, persistent online dirty state.

**Spec.** Evolution path v3.

## Module rules for implementers

1. Nothing blocks the main thread on IO or decode.
2. A visible cell never unloads before its HLOD is resident.
3. Streaming changes the ECS only through commands at sync points, inside the activation budget.
4. Authoritative positions are `f64`; `f32` local positions stay in the client process.
5. `euc_world` never names another crate's payload type.
6. The planner is O(sources × cells in radius), never O(world cells).
