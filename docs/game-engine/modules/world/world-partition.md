# World partition (`euc_world`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-17 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | world |
| Layer | L3 World and systems |
| Crate(s) | `euc_world`, `euc_world_cook` (cook-time HLOD and cell build processors, feature `tools`), `euc_world_render` (client: the HLOD proxy render feature), `euc_world_physics` (client and server: static colliders as a payload kind, and the region grid over the cells) |
| Depends on | [core/*](../core/ecs.md), [asset-pipeline](../assets/asset-pipeline.md), [io-streaming](../assets/io-streaming.md), [asset-database](../assets/asset-database.md) |
| Used by | [terrain-foliage](terrain-foliage.md), [procedural-generation](procedural-generation.md), [time-weather](time-weather.md), [renderer](../rendering/renderer.md), [geometry](../rendering/geometry.md), [lighting-gi](../rendering/lighting-gi.md) (`euc_lighting_bake` reads cooked worlds: the manifest and `static_meshes`, LGT-22), [environment](../rendering/environment.md), [vfx](../rendering/vfx.md) (`OriginShift`), [audio-engine](../audio/audio-engine.md) (`euc_audio_world`), [destruction](../simulation/destruction.md), [navigation](../game-ai/navigation.md), [population](../game-ai/population.md), [replication](../networking/replication.md), world-editor (studio), [gameplay-framework](../gameplay/gameplay-framework.md), [narrative-cinematics](../gameplay/narrative-cinematics.md), [telemetry-liveops](../build-ops/telemetry-liveops.md) (`CellId`) |
| Phase first needed | P4 (v1), v2 by P5, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** The cell grid (WPART-01, done), in `euc_world`: `GridDesc` with validation, `CellId` (level, slab, y, x in a `u64`) with parent, children, world bounds, loose bounds and the manifest's Morton sort key, the cells a box touches (`GridDesc::cell_range`), and loose assignment of an object's streaming bounds to exactly one cell (`GridDesc::assign`). `euc_world_cook::assign_objects` sorts placed objects into cells in manifest order, whatever order they arrive in. The plain-data types of the API sketch exist (`CellState`, `Fidelity`, `DataLayerId`, `LayerState`, `OriginShift`, the cell events, `PartitionConfig`, `WorldError`) and nothing drives them yet.

Assignment is a loose grid in the usual sense, which differs from the wording under "Cell hierarchy": an object goes to the cell that holds its centre, at the lowest level whose cells are at least as wide as its streaming bounds, so the cell's loose bounds (the cell grown by half a cell on each side) contain it. A slab-0 cell spans ±2^20 m in height.

**Done (world manifest, WPART-02, done).** The cooked manifest (`.mwm`, version 1): a 64-byte header with the grid, then sorted fixed-size tables of data layers, payload kinds, cells (in `CellId::morton_key` order), payloads and dependencies. `WorldManifest::open` checks the whole file once and never panics on any bytes; after that `find` (a binary search), `level_range`, `descendants`, `payloads` and `dependencies` read in place over any `AsRef<[u8]>`. `euc_world_cook::ManifestBuilder` takes content in any order and writes the one valid encoding of it, so two cooks give the same bytes. A height of -0.0 is kept and written as +0.0, since `f32::min` and `f32::max` may return either zero when both meet. A payload is named by asset id and level, which is what `euc_io` is asked for. Not as sketched under "Data formats and schemas": the reader is not memory-mapped yet (`euc_io` has no mapping API), the writer is not registered as an asset-pipeline processor yet (the pipeline has no such trait), bounds are not stored (they follow from the id; the height range is stored), and the manifest lists the world's layers.

**Done (cell state machine, WPART-03, done).** `CellStreamer` moves each wanted cell of a manifest through `Unloaded → Requested → Loaded → Activating → Active` and each unwanted one back through `Deactivating → Unloading → Unloaded`, one `update` per tick, visiting cells by due tick then id. Reads go through the `CellIo` trait (request, poll, cancel; nothing blocks) and activation through `CellActivator` (sliced by a shared per-tick `ActivationBudget`, with a `may_deactivate` gate for the HLOD rule). A failed or timed-out read cancels the cell's other reads and retries after a doubling backoff; out of retries, the cell stays `Unloaded` with a `failure` until it is unwanted and wanted again. Only base payloads and payloads of loaded layers are read. `ScriptedIo` is the deterministic fake (latency, seeded jitter, failures, stalls) for this module's and the payload kinds' tests; `IoBridge` is the same trait over `euc_io`, with due ticks turned into deadlines. Nothing decides which cells are wanted yet, and the only activator is the tests' fake.

**Done (streaming sources and planner, WPART-04, done).** `StreamingSource` is the component the world streams around; it carries its own position and velocity, because this module has no crate edge to anything that owns transforms. `StreamingPlanner::plan` runs once a tick: for each source and level it takes the cells within the level's load radius (384 m, 768 m, 1.5 km and 3 km for L0 to L3; L4 and above always loaded), measured on the ground from the source to the cell's loose bounds, looks each up in the manifest, and tells the `CellStreamer` which cells are wanted. New cells are asked for nearest first and by source priority (player and server, cinematic, camera, editor), and stop while the in-flight bytes are at budget; the wanted set is capped at the resident budget, with the farthest cells giving way; the cells under a source ignore both budgets. A wanted cell is kept until it is 25% past its load radius, so a source on a boundary does not thrash. The cost follows the cells within the radii, never the size of the world. With unlimited IO, a source that has stood still for eight ticks has every cell in range active (10,000 seeded paths). No look-ahead, due ticks or prefetch yet, and fidelity is full or nothing.

**Done (activation and payload kinds, WPART-06, done).** The cell entity payload (`MCEL`, version 1): entities ascending by guid, each with its components as `euc_reflect` binary values under their registered type paths; `EntityPayload::parse` checks it once and never panics, and `euc_world_cook::EntityPayloadBuilder` writes the one valid encoding. `Activation` is the real `CellActivator`: it spawns a cell's entities within the tick's entity budget (`spawn`, `assign_guid`, `set_value` by path, so this crate names no component type), skips an authored entity whose guid is already live, and despawns newest first on the way out. Other modules register a `CellPayloadKind` (`on_loaded`, `on_activate`, `on_deactivate`, `on_unloaded`, each with `&mut World`), called in registration order around the entities; a server skips kinds that are not server-relevant. `CellActivated` and `CellDeactivated` are sent. `WorldPartition` runs the planner, the state machine and activation once a tick and answers `is_region_ready`. Not as sketched: callbacks take the world instead of `Commands`, entities are spawned one at a time through reflection (the ECS has no batch spawn), the slice is counted in entities instead of milliseconds, and positions are not re-based to the cell centre.

The spatial index (WPART-12, done), in `euc_world`: `SpatialIndex` is a loose quadtree of `(Entity, DAabb, QueryMask)` entries on the cell grid with its leaves halved `world.index_subdivisions` times (32 m under 128 m cells by default), in pooled nodes with no hash container, with incremental insert, move and remove that allocate nothing once its buffers fit the working set. It is in-house from the start, not the `rstar` wrapper that "Evolution path" v1 and "Open-source starting points" name. `SpatialQuery` has the queries the grid and the index can answer: `cell_at`, `cells_overlapping`, `entities_in_sphere`, `entities_in_box`, `entities_in_frustum`, `nearest` and `cells_along_ray` (the ray against cell bounds). Entity lists come back sorted by `Entity::to_bits`, the same for any order of inserts, moves and removals. `bench_sphere_query` measures the budget row; its baseline is not recorded yet.

Where the index differs from the API sketch: `QueryMask` is 32 game-defined bits and a filter matches an entry that shares one; `Frustum` is `WorldFrustum`, six planes in `f64` world space, because `euc_math` has no frustum type; `entities_in_box` and `cells_along_ray` are added; `interior_at`, `portals` and `portal_openness` are on `PortalGraph` (`WorldPartition::portal_graph()`, WPART-15), not on the trait, and join it when the partition implements `SpatialQuery`; `cell_membership` (WPART-17) is not on the trait yet. Nothing feeds the index from the ECS, and it does not cover unloaded cells: both come when `WorldPartition` joins the index to the manifest.

**Done (predictive look-ahead, WPART-05, done).** The planner samples where each moving source is expected to be (`lookahead_samples`): for `Ground` and `Air` sources, positions at constant acceleration over 4 s (8 s in the air), no faster than the source's top speed, spaced half a cell of each level apart; an aircraft's samples widen by how far a turn at its maximum rate could carry it; a `Scripted` source (a vehicle on a path, a cinematic camera with its cuts) is sampled where its owner says in `StreamingSource::future`. Cells within the load radius of a sample are wanted and get the tick the source gets there as their due tick, never late, which `IoBridge` turns into an IO deadline; requests go out soonest needed first. Radii are unchanged. On a generated grid over a disk of 200 to 500 ms a read, a car launched to 300 km/h, on a straight and round a 1 km bend, and an aircraft at 500 km/h in a turn, have no in-range cell missing after the first second of the launch; with look-ahead off the same drive has over a thousand. Not as sketched: sources report acceleration, there is no road-graph clamp, `Scripted` stands in for `Path` and `Cinematic`, and prefetch hints are not sent yet.

**Done (HLOD proxies, WPART-08, done).** `euc_world_cook::build_hlod` gives every cell at level 1 and above that has content below it one proxy. The grid's levels are the HLOD levels: a proxy is built from its four children only (the objects placed in them and the children's own proxies), so a level 1 proxy merges the objects of its leaf cells and each level above merges four proxies and the objects placed one level down. Objects are placed in `f64`, grouped into one submesh per material, cut to a triangle budget with the asset pipeline's new `simplify_mesh` (meshoptimizer; the budget is a hard cap) and written as a regular cooked mesh with meshlets. `euc_world::HlodDesc` (`MHLD`) is the proxy's descriptor: its mesh, the material of each submesh, bounds from the cell centre, the object count and the summed error in metres. The manifest lists the mesh and the descriptor as the cell's `hlod` and `hlod_desc` payloads, with the materials as dependencies. The same world gives the same bytes for any order of objects. Not as sketched under "HLOD": a cell has one proxy, not a set of levels (the coarser level is the parent's proxy); there is no night emissive mask (v2), and a baked material atlas is opt-in (WPART-16, below), so by default a proxy keeps its sources' materials; and the builder is a plain function, not a registered `Processor`.

**Done (incremental HLOD rebuild, WPART-19, done).** `euc_world_cook::HlodCooker` cooks the same proxies through the derived-data cache (`euc_ddc`). Each proxy is one cook step, `euc.world.hlod_proxy`, keyed by a recipe (grid, world, cell, settings and every object placed in the cell's children, with the content hash of each cooked mesh) and by its children's cooked proxies. A cook whose inputs did not change reads every proxy from the cache, local or shared, and reads no mesh. An edit to one building makes the step above its cell a miss, whose new bytes are a new input for the step above, up to the top of the grid: seven steps in the default grid, whatever the size of the world; every other proxy is a hit, and a rebuilt proxy that comes out the same stops the chain. The cells of one level cook on several threads, and the proxies are bit-identical for any object order and thread count (the double-cook harness runs on every step). The step is keyed per kind of host, because the simplifier is third-party floating-point code. The budget row for the incremental rebuild is not measured: no command cooks a world yet.

**Built (an object of a world file casts a shadow, WPART-51, review).** `flags` of a world file's object is 1 (`FLAG_CAST_SHADOW`) when it is left out, and `flags: 0` turns the shadow off. It was 0, while the light bake counted every object, so a lamp or the sun shone through walls that the bake had as solid. A world cooked again with no `flags` in its file draws shadows that it did not.

**Done (static meshes, REND-31, done).** `StaticMeshes` (`static_meshes`, `MSTM` version 1) is a cell's or data layer's list of static meshes: mesh and material asset ids, an `f64` position, rotation, scale and the renderer's instance flags, client-only. `euc_world_render::WorldStatics` registers it as a payload kind and puts the meshes in the renderer's compact scene, and hands `local_origin` to `Renderer::set_origin` each tick. The world cook writes it (WPART-35, done): `euc_world_cook::build_static_meshes` makes one payload per cell and data layer from the world's static mesh objects, each in the cell whose loose bounds hold its pivot, and lists them in the manifest; `eucalyptus-cook world hlod` writes them with the world manifest. `WorldStatics` refuses a payload whose header names another cell, failing that cell.

**Done (origin rebasing, WPART-07, done).** `OriginPolicy` owns the local origin: `update(tick, sources)` runs once a tick, picks the primary source (highest priority; among equals, the one nearest the current origin) and, when it is more than `rebase_distance_m` (2 km) away in 3D, moves the origin to the nearest grid point (1 km, on all three axes, so an aircraft's origin climbs with it) and returns one `OriginShift`. Origins are whole metres with one bit pattern. A server's policy never moves; an editor's does. `update_origin` gathers the ECS world's sources, keeps a `LocalOrigin` resource and sends the event, which the ECS delivers in the next tick. `OriginShift::delta_m` and `rebase_local` serve a consumer that keeps `f32` positions. `Renderer::set_origin` hands the GPU scene's origin to the policy's owner in place of the renderer's own 2,048 m rule; VFX follows the scene origin already, and audio holds `WorldPos` only. Tests hold the origin within reach over 10,000-tick paths, show the same path gives the same shifts, and find no pixel changed across a shift on lavapipe. Not built: the client system that calls it each tick and forwards shifts to the renderer, the `euc.world.origin_shift` span, `WorldPartition::local_origin`, and the physics trajectory test (all named in the build spec); `world.rebase_distance_m` is not live.

**Done (data layers, WPART-10, done).** A data layer has a record (`DataLayer`: name, kind, priority, replicated, condition) and one of three states. `DataLayerTable` holds a world's records and states: built from the manifest's layer table, or read from a RON list that adds names and conditions and is checked against the manifest. A condition (`HourRange`, `Seasons`, `Flag`, `Not`, `All`, `Any`, `Always`) is evaluated against a `LayerContext` the caller fills, because this module has no clock; `Manual` layers change only by `set_state`, and `set_state` on a conditioned layer is an override until `clear_override`. A replicated layer is the server's: a client does not evaluate its condition and may not set it; the server queues a `LayerStateMsg` per change for replication to send, and a client applies them. `CellStreamer::set_layer_state` makes cells follow: a cell requested afterwards reads the payloads of loaded and active layers with its base content and activates the active ones; a cell that is already active is brought in line as a diff, a slot per cell and layer going `Reading → Staged → Activating → Active` and back, with only that layer's payloads read, activated, deactivated or dropped. The cell stays `Active`, its base content is neither despawned nor read again, and the work shares the per-tick activation budget. `Loaded` is staged bytes with nothing live. Reads retry with the cell machine's backoff, and a layer that fails is failed on that cell until it is switched off and on. `Activation` records what each layer spawned on a cell; payload kinds get `on_layer_activate`, `on_layer_deactivate` and `on_layer_unloaded` (defaulted), and `CellLayerActivated` and `CellLayerDeactivated` are sent.

**Done (the world's layer context, WTHR-15, done).** `LayerContext` is also a world resource. Time and weather writes the hour, the season id and its `env.` flags into it each tick (inserting one where there is none; other flags are the game's), and `WorldPartitionPlugin` evaluates the layers' conditions against the world's context, read in place, before each `update`, so a switch lands in the same tick (weather's callback runs at −50, streaming at −40). A world without a context leaves the layers as they are. `LayerCondition` and the context's fields are unchanged, and weather never calls `set_layer_state`.

Override order: for each guid, the sources are the base payload and the active layers of the cell that hold an entity with it, ordered base first, then by priority, then by layer id. The lowest source owns the entity, which has that source's components; each higher source's values win, and a component the owner lacks is added by the override and removed with `World::remove_value` when the last source that has it goes (WPART-36, done). What is live depends only on which layers are on, never on the order of switches: when the owner of a shared entity leaves, or a source arrives below it, the entity is spawned again from the new owner (the guid stays, the `Entity` changes). A layer cannot hide a base object. `WorldPartition` holds the table and hands its states to the streamer whenever they change. Not built: `StreamingSource::layers` is not read by the planner yet, and nothing in replication sends `LayerStateMsg`.

**Done (HLOD impostors by reference, WPART-20, done).** From `world.hlod_impostor_level` up (level 2 by default), an object whose `HlodSource` names an impostor asset is not merged into its cell's proxy: the descriptor (`HlodDesc`, now version 2) lists an `HlodImpostor` for it (asset, position from the cell centre, rotation, scale), sorted by asset, and the mesh holds only the objects with no impostor. A proxy of impostors alone has no mesh, and the manifest then lists its descriptor only, with the impostor assets among the cell's dependencies. Parents copy their children's impostors, so every proxy from the impostor level to the top of the grid places each such object below it once. Below the impostor level a cell with such an object under it is built twice, the shown proxy with everything merged and an unlisted one its parent is built from; both are cached steps. The cook references impostors and bakes none: geometry's baker (GEOM-05) is not built, so no content names an impostor yet and nothing draws one. Terrain skirts are not part of this cook.

**Done (level instances, WPART-11, done).** A sub-level is cooked once as a level (`MLVL`): its entities as an entity payload with guids local to the level, plus the instances placed inside it. A cell's own instances are an instance list (`MLIN`); a record is 72 bytes (guid, level asset, position in `f64`, rotation, uniform scale) plus overrides, each a path of local guids, a component path and a `euc_reflect` patch. Every cell that holds an instance lists the level's asset as a payload of kind `level` (and one for each level nested in it) beside its list of kind `instances`, so the level is shared, not copied; both kinds are built in. `expand_instances` walks a list depth first to depth 4: an instance placed in a cell keeps its record's guid, a nested one gets `EntityGuid::derive(outer instance guid, its local guid)`, and transforms compose. Activation expands a cell's list when the cell is staged, so a missing or damaged level, or nesting past the limit, fails the cell before anything is spawned; it then spawns, within the activation budget, each instance's own entity (with a `LevelInstance` component: level, composed transform, depth, parent) and its level's entities with guid `derive(instance guid, local guid)`, never the level's own. Each component is given to the `InstancePlacer` registered for its path (this crate names no component type, so whoever owns a position registers one), then patched by the overrides for it, the outermost placement last. A derived guid that is already live is skipped and counted, never a failure. A layer's instance list comes and goes with its layer. In `euc_world_cook`, `LevelBuilder` and `InstanceListBuilder` write the two formats the same way whatever order they are fed, and `check_instances` expands a list as activation will: it refuses a guid used twice among instances, their entities and the placed objects it is given, a missing level, nesting too deep and an override that names nothing, and returns the levels the cell must list. Narrower than "Level instances" below: a sub-level is one payload streamed with its host cell, not a manifest with cells of its own.

**Done (HLOD runtime, WPART-09, done).** `HlodRuntime` keeps the proxies near the sources resident (256 m cells to 3 km, 512 m to 6 km, 1 km to 12 km, larger cells always), reading their `hlod` and `hlod_desc` payloads itself; a cell's own load never reads them. Each tick, coarsest level first, a proxy is shown unless a shown proxy above covers it, everything below it is live, it is too small on screen, or its children can take over, so one region is never under two proxies. Proxies fade over 8 ticks. A content cell the planner has released stays active until the proxy that stands in for it is fully faded in (invariant 2); releasing the cell is what starts the fade. `WorldPartition` runs it between the plan and the state machine; a server has it off. On a generated city, an aircraft at 500 km/h over a disk that takes 4 to 6 s a read has no content cell within 1.5 km without something on screen, on any tick. Not as sketched: selection follows cell states rather than projected screen size (which only hides proxies too small to matter), there is no `HlodSet` component, the fade counts ticks, and nothing draws the proxies yet (`HlodRuntime::shown` is what a render feature will draw).

**Done (persistence hooks, WPART-13, done).** With `Activation::enable_persistence` (off by default), every entity a cell spawns is followed, and a cell that unloads leaves a `CellDelta`: `removed` (authored entities that are not spawned again: destroyed, or taken out of the cell with `release_entity`), `changed` (per authored entity and component path, a `euc_reflect` patch from what activation wrote to what the component holds) and `added` (entities given to the cell with `adopt_entity`, with their reflected components in full). Capture is a diff: what activation wrote for each component is kept as bytes while the entity is live and compared as the entity is despawned, inside the activation slice, so an untouched cell leaves nothing and the same edits give the same delta in any order. As a cell activates, removed entities are skipped from every source (base payload, data layer, level instance), changed ones are spawned as authored and then patched, and added ones are spawned last, before the cell is `Active`; a patch that no longer fits is dropped and counted, never a failure. A data layer's override is not a change: when it arrives on or leaves an entity the player's changes are read back first and put on top again, and the baseline becomes what the layer wrote. `always_persist` saves a component the cook did not author, `never_persist` keeps a component out (anything relative to the local origin). `CellDeltas` is the plain data a save system reads with `capture_deltas` (live cells included, without unloading them) and hands back with `load_deltas`; since GAME-83 (review) `read_deltas` does only the part that needs the world, and `DeltaRead::finish` the rest on any thread, with each stored delta a `SharedDelta` that is shared and encoded once; `CellDeltas::unplaced` takes a save's global list of destroyed authored entities, and each guid moves into the delta of the cell that authors it when that cell next activates. A delta encodes with `encode_versioned` under `euc_world::CellDelta` at version 1 and has one valid encoding; it is the first user of reflection's versioned types. The save system's side is GAME-45 (done): `euc_gameplay::save_world` writes the deltas into save files, reading `Activation::owned_entities` to leave cell content out of the pawns. Since WPART-36 (done) a delta also holds `removed_components`: for an authored entity, the paths of components activation wrote that the game took away, removed again as the entity is spawned or a layer writes them back; a component a layer added and took away again is the layer's doing and not recorded. The layout is version 2; version 1 deltas load through a migration step that adds the empty list. A delta from a newer build (past `CELL_DELTA_VERSION`) is `WorldError::DeltaTooNew { found, supported }`, not `BadDelta`, and `load_partition_cells` carries it as `SaveError::TooNew { cell, found, supported }`, so a game can say the save is from a newer version instead of calling it corrupt (WPART-37, done). Not built here: an entity never changes cell by itself, because this crate names no position component.

**Done (budgets, metrics and debug views, WPART-14, done).** `PartitionSettings::from_settings` builds the planner, stream, HLOD and origin configs from a game's resolved settings for a client or a server, and `WorldPartition::with_settings` takes them; ten keys are live (the four load radii, look-ahead, the in-flight and resident budgets, the activation slice, HLOD hysteresis and the rebase distance). `WorldPartition::update` now does a whole tick in order: it moves the local origin (the `LocalOrigin` resource and an `OriginShift` event), plans, updates the proxies and streams. After each tick `stats()` gives `StreamingStats`: cells in each state, bytes in flight, cells held, proxies shown, live entities, deadlines met and missed (WPART-47, WPART-48), pop-ins and holes. A pop-in is a content cell inside a source's load radius that is not active, counted when it starts and per tick while it lasts; a hole is a pop-in with no proxy shown above it. Both are measured from the sources, so a headless run can gate on them. `StreamingStats::publish` writes twelve `euc.world.*` metrics (`WORLD_METRICS`) and `budget_monitors` gives the resident cell and in-flight byte budgets as `BudgetMonitor`s. The partition keeps the newest 4,096 state transitions as a timeline. `WorldPartitionPlugin` runs the update once a tick in the kernel's `Tick` phase, before gameplay, over a world, partition and IO shared behind mutexes. `debug_cells` and `debug_lookahead` give the cell grid and the look-ahead samples as data, and `draw_debug_cells` draws the grid into a `DebugDraw`.

**Done (agent surface, WPART-21, done).** `WorldPartition::pin_region` pins a box: every cell whose content can reach into it loads and stays, whatever the sources do, until `unpin`; pinned cells count against the resident budget and have no due tick. The `world_*` tools are in `euc_world_cook` behind its `tools` feature and registered by `euc_engine_mcp`: `world_setup` generates a world in a headless session (a square of leaf cells with a few entities each, on a scripted disk with a latency) and adds a `world.stream` system so the session's own ticks stream it; `world_grid`, `world_cell_at`, `world_cells`, `world_sources`, `world_streaming_stats` and `world_timeline` read it; `world_drive_source` and `world_remove_source` place, drive and remove named streaming sources; `world_load_region` and `world_unpin` pin and release regions; `world_set_layer` sets a data layer's state; `world_run_until` steps the session until the driven sources have arrived and streaming has settled, and reports the pop-ins, holes and deadlines of the run. A host with a partition of its own installs it with `install_partition` and gets the same tools. `world_setup` with `disk: "io"` reads its cells through a real `euc_io` service over memory instead of the scripted disk, and `install_partition_with_io` installs a host's partition reading through an `IoBridge` over its service; either way the service is attached to the session, so the `io_*` tools read it with `session` (IO-13, done). Where this differs from the table under "Agent surface": the names are `world_*`; the tools that change the world do not step it (`world_run_until` does, under `session.manage`); a pin is an id, with no fidelity; `world.query_sphere`, `world.rebuild_hlod` and `world.cell_membership` are not built.

**Done (P4 fixes: WPART-23, WPART-24, WPART-25, WPART-29).** The IO bridge's due-tick to priority and deadline mapping is a pure function with its own test. Activation parses each entity payload and each cooked level once when a cell or a data layer is staged and keeps their layouts until it is active, so a cell spawned over many ticks is not parsed again on each (`ActivationCounters::payloads_parsed`; `EntityPayload::types` is now an iterator). The HLOD cook's per-level walk cannot be handed an inverted range. An `Air` source's look-ahead spread takes its sine through `euc_math::det::sin`, so with strict mode on a server plans the same cells on every platform.

**Done (cooked entity payloads keyed by layout, WPART-26).** `component_layout_hash` hashes a component's reflected layout (path, kind, version, fields with their written types and `optional` flags, nested types the derive recorded, enum variants). The entity payload is now `MCEL` version 2: each type in its table carries the layout hash it was written for (0 for none), and activation refuses a payload whose recorded layout differs from the running build's before it spawns anything. `CellEntityCooker` cooks a cell's entity payload as the cook step `euc.world.cell_entities`, keyed by the cell's entities and the layout hash of every component they use, so a layout change cooks the cell again; the step refuses a value that lacks a required field at cook time. `finish_with_layouts` on the payload and level builders records the hashes; `finish` records none.

**Done (HLOD cook command, WPART-28).** `eucalyptus-cook world hlod --world FILE` (the binary `eucalyptus-cook-world`, which `eucalyptus-cook` runs for its `world` command) cooks a world's HLOD from a RON list of its objects through the project's `Cooker`: the content's meshes from its cook, then `HlodCooker` on `Cooker::step_runner`. It keeps each cook's step hashes in `.eucalyptus/hlod/<world>.rec` and reports why each proxy it cooked again was cooked (new, objects or settings, child proxies, or not in the cache).

**Review (cell arenas, WPART-22, done).** Each live cell has an arena of its own (`euc_memory::CellArenas` under `MemTag::World`, keyed by `CellId::to_bits`), opened when the cell starts activating and released in one call where its activation state is removed: at the end of deactivation, which is also where a failed cell is undone. The parsed layouts of the cell's entity payloads and cooked levels and its expanded level instances are kept there, as `euc_memory::ArenaSlice` handles; a data layer switched on later keeps its own on the heap. A refused arena or store fails the cell with a budget error. `WorldPartition::cell_memory` gives a `CellMemory` row per cell, `StreamingStats` the arenas' count and used and committed bytes, and `world_stats` and `world_cells` show both. `mem.cell_arena_reserve_mb` and `mem.cell_arena_commit_kb` are read into `PartitionSettings::cell_arenas`, and so is `mem.web_cell_arena_reserve_mb`, the most each arena reserves in a browser build (`CellArenaConfig::web_reserve_bytes`, WPART-34, done). Payload kinds stage in the arena and the partition answers pressure since WPART-30. Terrain's kinds keep their arrays there since TERR-29, navigation's tiles since NAV-18 (done). What each payload kind stages in a cell's arena is counted to it through `CellStaging` (TERR-33, done): `WorldPartition::memory_report` (and `Activation::memory_report`) gives a `CellMemoryRow` per live arena, ascending by cell, with the kinds that staged there (`KindBytes`), and the world's totals for every registered kind in registration order (`WorldMemory`); the rest of an arena's used bytes is the activation's own layouts and padding.

**Review (payload kinds in the arena, eviction on pressure, WPART-30, done).** `CellPayloadKind` has two provided methods, `on_loaded_staged` and `on_activate_staged`, which `Activation` calls with a `CellStaging`: the cell's arena while the cell itself stages (base content and the layers that come with it), none for a data layer switched on after the cell is active. A kind stores `Copy` data with `CellStaging::store` (an `ArenaSlice` handle, or `None` with no arena) and reads it back with `read`; a refused store is a budget error that fails the cell. The defaults call `on_loaded` and `on_activate`, so the terrain, navigation, population and statics kinds run unchanged and still keep their data on the heap. `WorldPartition` reads the memory pressure once at the start of each `update` from its `PressureInput`: `Memory` (the default) takes the worse of the global scope and the cell arenas' tag (`MemTag::World`), `Fixed` a level the host gives. As memory's Budgets and pressure table asks: at Hard the planner gives up the keep margin (a wanted cell stays only within a load radius of a source where it is now, a pinned region or an always-loaded level) and halts prefetch (a look-ahead sample asks for nothing not wanted already, and keeps what it asked for before); at Critical, too, a released cell is not held for its proxy's fade (a cell whose proxy is still loading stays held, WPART-33). A pinned cell or one within a source's load radius is never released for pressure. `PlanStats` counts `shed` and `prefetch_held`; `StreamingStats` has the level and three counters, which `world_stats` reports.

**Review (Critical keeps the holds for a loading proxy, WPART-33, done).** At Critical, `WorldPartition::update` drops only a fade hold. `HlodRuntime::holds_for_load` names the held cells whose nearest standing-in proxy is still loading, and those stay active until it is resident, so a visible cell never unloads with nothing resident for it (invariant 2). `holds_dropped_on_pressure` counts only the fade holds let go. Tests: `tests/pressure.rs` `critical_keeps_a_cell_whose_proxy_is_loading_and_drops_a_fade_hold` (fails before the change) and `hard_keeps_a_cell_held_for_its_proxy`.

**Review (HLOD proxy render feature, WPART-27, done).** A new client crate, `euc_world_render`, draws `HlodRuntime::shown()`; `euc_world` gains no render type and geometry no world type. `HlodProxies::sync` runs once a tick after the partition's update: a proxy that comes into `shown()` has its cooked mesh decoded once, each submesh with its material's constant parameters from the game's `HlodAssets`, and its descriptor's impostors placed as one group of geometry's `Impostors`, keyed by the cell (impostors not loaded yet are asked for again each tick). `HlodProxies::set_alpha` runs once a frame with the kernel's interpolation factor and draws every proxy, mesh and impostors alike, at the opacity between its last two ticks; a proxy that leaves `shown()` keeps one tick at 0 so its fade ends between ticks. `HlodFeature` (`world.hlod`) uploads each proxy mesh once and draws it into the G-buffer at `VisibilityBuffer` with the standard model and the impostors' screen-door fade, culled per view on the CPU. `world.hlod_draw` turns it and the proxies' impostors off. Measured on lavapipe: a proxy against the houses it stands for drawn as scene instances covers the same pixels (IoU 1.000) and differs by 0.23 of 255 on average; eight golden screenshots of a generated city streamed to rest. Textured proxies are WPART-42, below. Not built: proxies as GPU-culled scene instances.

**Review (HLOD shadows, WPART-31, done).** Far HLOD cells cast in lighting's own shadow maps (the sun's cascades, spot and point maps). `HlodFeature::casters` is the proxy meshes' hook for `LightingFeature::with_casters` (geometry's `MapCasters`): each map culls each proxy's bounds and draws its submeshes depth only with the renderer's shadow bias, and below opacity 1 with the impostors' screen door; the proxies' impostors cast as geometry's placement groups through `with_impostors`. A proxy whose tick opacity has reached 1 is drawn whole at once (`drawn_opacity`), since the runtime releases its cells at that tick; interpolating the last step left a one-tick gap of an eighth of its pixels and texels. `world.hlod_shadows` (live) turns both off. Measured on lavapipe: a level 1 proxy's cascade shadow against its houses' as scene instances, IoU 1.000 over 5,338 texels; at opacity ½ it covers 2,676; a release of four cells into their proxy, sampled twice a tick over 42 ticks, never covers fewer texels than the content alone. Not built: proxy meshes in the renderer's own shadow views.

**Done (HLOD update cost, WPART-32, done).** `HlodRuntime` no longer walks every cell below each proxy each tick. It follows the streamer's active cells, reading each one's content flag once when it becomes active, and keeps for each column how many live content cells are below it, updated only for cells that become or stop being live; a proxy's own and its children's content counts are counted once. Only cells new to a level's range are looked up in the manifest. A tick in which no cell changes reads nothing of the manifest below the proxies (`below_lookups`). The proxies drawn and their opacities are bit for bit those of before on the four full-length streaming cases (`StreamReport::proxies_hash`, with `timeline_hash` unchanged). World partition's update falls from 14.9 M to 5.9 M instructions a tick on the `bench_partition_update` teleport bench, and its mean from 1.7 to 2.4 ms a tick to 0.8 to 1.5 ms on the full-length cases.

**Done (deferred payload kinds and streamed baked lighting, LGT-37, done).** `WorldPartition::defer_payload_kind` names a payload kind whose payloads the streamer never reads with their cell (base content or a data layer); their reader requests them itself through the game's `CellIo` when it wants them, as the HLOD runtime reads its proxies. Lighting's per-time-key `baked_lighting_key` payloads are the first: `euc_world_render::WorldBakedLighting`, the `baked_lighting` payload kind and a `sync` once a tick after `WorldStatics::sync`, places each active cell's baked probes and lightmaps in lighting, reads only the time keys the sun wants, places the cell's lightmapped statics as receivers (`WorldStatics::instance` maps a payload index to its instance), and takes it all away, reads cancelled, as the cell deactivates. `euc_world_render` gains a peer edge to `euc_lighting`; `euc_world` names no lighting type.

**Still to do.** The save system's side of persistence (GAME-45), the index over unloaded cells and its ECS feed, opening a project's cooked world in a session, settings applied to a running partition, Thirteen settings are not live.

Measured by verification's streaming gates (VER-06, `euc_verify_bots::streaming`): on a generated 8 km city with a disk answering in 100 to 200 ms, ten minutes of `drive_300` had no pop-in, `fly_500` had no hole, and twenty teleports were ready within 15 ticks, with the engine's default settings. The partition's update cost about 2.7 ms a tick in a release build on a 4-core container; profile it before the P4 world. A teleport must pin its destination out to the leaf load radius with `pin_region` before it waits on `is_region_ready`; pinning less leaves the cells the source asks for on arrival to pop in.

**Done (interiors and portals, WPART-15, done).** Ruling: `reviews/wpart15-ruling.md`. An interior is identified by an authored, world-unique `InteriorId` and keyed to one exterior host cell, the cell `GridDesc::assign` gives its bounds; interiors are not `CellId`s and use no slab bits. The manifest is version 2: a 72-byte header with interior and portal counts, then an interior table (id, host, `f64` bounds, payload and dependency ranges) and a portal table (id, `from` interior, `to` interior or the exterior, door or opening, start-open and start-sealed flags, the door's `EntityGuid`, an `f64` centre and an `f32` rectangle), each ascending by id, with interior payloads and dependencies after every cell's; version 1 is refused by its version. `ManifestBuilder::add_interior`, `add_portal`, `add_interior_payload` and `add_interior_dependency` write it, computing the host and listing it as a cell, and refuse duplicate ids, missing or self-joined interiors, a portal centre more than 0.5 m outside an interior it joins, a bad rectangle, an interior with no portal or no path to the exterior, and an interior payload in a data layer. `PortalGraph` is built once from the manifest with door state (openness 0 to 1 and sealed, set by gameplay through `WorldPartition::set_portal_openness` and `set_portal_sealed`; openings always open; not saved) and answers `interior_at` (the smallest interior holding a point, then the lowest id), `portals` (`PortalLink`s naming the interiors and the host), `portal_openness` and `portal_of_door`. Each tick the planner searches the graph from every source (shortest paths over portals, straight legs inside one space, never through a sealed portal, ordered by `total_cmp` then `PortalId`, looking only at the portals near the source): an interior within `world.interior_stream_radius_m` (40 m) is staged, within `world.interior_activate_radius_m` (15 m), along open portals within the stream radius, or with a source inside it is live, with a 25% keep margin; the host of a wanted interior is wanted past every budget; a pinned region pins its interiors. The streamer reads and activates an interior only while its host is active, on the tick's shared entity budget, retrying like a cell and failing the interior, never the host; a host takes its interiors down before it goes. Activation spawns an interior's entities and level instances as a diff in a list of their own on the host, so persistence keeps what changed inside in the host's `CellDelta`. A payload kind takes part only if `supports_interiors` says so (with `on_interior_loaded`, `on_interior_activate`, `on_interior_deactivate`, `on_interior_unloaded`); otherwise the interior fails. Interior pop-ins (seen through open portals within the activate radius or stood in, and not active) and holes (stood in and not active) are counted in `StreamingStats` and published as `euc.world.interior_pop_in` and `euc.world.interior_hole`. Where this differs from the sketch: the interior queries are on `PortalGraph`, not `SpatialQuery`; `PortalLink` names interiors and the host, not two `CellId`s; `portal_openness` answers for every portal of the world, not only loaded ones; portals are rectangles, not convex polygons; "visible" was an open path, with no frustum, until WPART-40. Rooms are lit by baked light since WPART-46 (review). Interiors come from the world file, are drawn and are in the agent tools since WPART-41.

**Review (the `interior_hop` gate, WPART-39, review).** `euc_verify_bots::streaming::interior_hop` walks a source at 5 m/s in and out of 64 generated buildings on a 2 km city, 96 rooms of 600 entities each, opening every closed door 2 m away and closing it behind. It fails on an interior pop-in, an interior hole, a tick that spawns more than `world.activate_slice_entities` or an interior left behind, with the limits of the pop-in and hole rows. It passes the target through 88 doors in the full-length test the nightly `gate.streaming_full` runs; 16 buildings run in `cargo test`. The activation span on the reference machine is still to be measured (VER-20).

**Review (interior deadlines, WPART-47, review).** Each want of an interior is judged once, when the interior is staged (`Loaded`): met if that is no later than the earliest tick a source was predicted to reach the activate radius since the want was made, at once for a source already inside. Lateness after that is a pop-in. Interiors were judged on becoming active against the tick their active want was made, which staging cannot meet, so all of them missed. A live interior that goes back to staged is read again and is a new want; a want let go before it is staged and before it is needed, or that only a pinned region made, is not judged. IO due ticks are unchanged. `StreamingStats` counts the interiors' share as `interior_deadlines_met` and `interior_deadlines_missed`, inside `deadlines_met` and `deadlines_missed`.

**Review (cell deadlines, WPART-48, review).** Each want of a content cell is judged once, when the cell becomes active: met if that is no later than the earliest tick a source was predicted to bring the cell inside its load radius since the want was made, at once for a cell already inside. The crossing is found on the source's motion model between two look-ahead samples; cells were judged against the sample before, which for a slow source is the tick they are asked for. A host wanted for an interior is needed when the interior is. A cell that carries only proxies, one that only a pinned region wants, one still active when it is wanted again and a want let go before it is needed are not judged (WPART-49: one let go after that is a miss). IO due ticks are unchanged. The streaming gates hold the cells and the interiors, each on their own, to the time-to-need row (99.5% target, 98% hard): every case meets all its deadlines at full length. A cell whose loose bounds touch the load radius exactly is now found by look-ahead on every side.

**Review (portal frusta, WPART-40, review).** What a source sees through portals is worked out as volumes behind their rectangles, each clipped by the portals before it, from anywhere within `world.portal_view_margin_m` (4 m) of the source, for the camera behind a pawn and the next steps; a source has no view direction, so it sees through every portal. An interior past the activate radius is live when it is in sight through open portals within the stream radius (before, for any open path); within the activate radius plus that margin an open path is enough. While a source is in an interior and further by path from every unsealed way out than the stream radius (40 m), and than it is predicted to go within its look-ahead, the exterior cells out of sight through unsealed portals, open or closed, drop to their HLOD proxies: only below a proxy that is already resident and in range, with everything that proxy stands for, and never under the source or beside a wanted interior's host, so invariant 2 holds and no proxy is drawn over live cells it caused. Nearer to a way out than that the exterior is wanted again, so a source at 300 km/h drops nothing within 4 s of the door (333 m). Such cells are no pop-ins, and one asked for on the way out is needed when the source could be out or could see it (`PlanStats::out_of_sight`, `StreamingPlanner::is_out_of_sight`). A server, and a world without proxies, drops nothing. A line of more than 8 portals, or a look at more than 128, counts as seeing everything.

**Review (late proxies and abandoned wants, WPART-49, review).** A proxy within its level's radius of a source and not resident is late, whatever stands in for its region: `HlodRuntime::late_proxies` names them, `StreamingStats` counts them (`late_proxies_now`, `late_proxy_ticks`, `late_proxy_events`, the metric `euc.world.late_proxy`), and the streaming gates hold them to the HLOD gap row, 0. So that none is, `WorldPartition` has the runtime read proxies ahead: those in range at a source's look-ahead samples, those it could reach in 1 s at its speed whichever way it turned, and those in range of a pinned region, which `is_region_ready` waits for inside that region (not for one whose read has failed; one not back within the cells' read timeout has). They are shown, and content is held for them, only once in range; at Hard pressure look-ahead asks for no new one. Before, each was asked for once in range, so every one was late. A want of a cell or an interior let go before it was met is a missed deadline once the tick it was needed by has passed; one let go by then is not judged. A proxy exactly at its radius is found on every side.

**Review (proxy reads with a due tick and a byte count, WPART-50, review).** A proxy read ahead is due when its source's motion brings it into range, or when the source could be there had it turned to it, whichever is sooner; one in range already is due a tick from now, after the cells needed now, and one only a pin asks for has none. `StreamingStats` counts the bytes of proxies held and being read (`proxy_resident_bytes`, `proxy_in_flight_bytes`, the metrics `euc.world.proxy_resident_bytes` and `euc.world.proxy_inflight_bytes`), and the streaming gates hold their peak to the resident payload row. `is_region_ready` also waits for the proxies in range of a source in the region or of its scripted look-ahead samples, so a cinematic that waits without a pin cuts to a far side with its distance in place; a proxy that failed or that memory pressure holds back is not waited for.

**Done (cell arenas under the web cfg in a gate, WPART-38, done).** `xtask web-memory-test` runs `euc_world`'s cell arena tests under `--cfg euc_web_memory` in a target of its own, as the pre-merge step "test cell arenas web memory".

**Done (baked material atlases, WPART-16, done).** With `HlodSettings::atlas_px` above 0 (`world.hlod_atlas_px`, 512 by default since WPART-45), the cook merges every material of a proxy into one submesh before it is simplified, lays out its UVs with `euc_geometry_build::charts` (LGT-20's chart layout, moved there with the lightmap bytes unchanged) and bakes four textures on the CPU from the triangles it was built from: albedo, normal, orm and, where something emits, emissive, each block compressed (BC7 sRGB for albedo and emissive, BC7 linear for the others). Each texel takes the source triangle hit along its normal, or the nearest one within a search distance tied to the proxy's error, and samples that object's cooked material and textures (decoded with the impostor baker's sampler, now `euc_geometry_build::sample`) or, for a child proxy, the child's atlas. `HlodDesc` is `MHLD` version 3 (the atlas id, its side and the emissive scale); the atlas is `MHAT` version 1 in the cell's new `hlod_atlas` payload, an HLOD kind that a cell's own load never reads, and `HlodRuntime` holds a proxy resident only once its atlas is in and agrees with its descriptor (`HlodRuntime::atlas_bytes`). The step's recipe keys the atlas side, the texture cook's version and each source's material hash, so a changed material or texture rebuilds the proxies above every object that uses it. Not built: the night emissive mask (WPART-43).

**Review (textured HLOD proxies, WPART-42, review).** `euc_world_render` draws a proxy that has a baked atlas with it. `HlodProxies::sync` decodes the atlas's textures with the proxy's mesh (`ProxyMesh` now carries `uv0`) and checks that each is the descriptor's side, has one level or more and is in the cook's format; one that fails is counted (`HlodDrawCounters::atlas_failures`) and the proxy drawn untextured, with the default material. `HlodFeature` uploads the textures as they are (`upload_cooked_texture`) and binds one group a proxy, trilinear and clamped; the G-buffer pass multiplies the draw record's constants by the samples (ones and the emissive scale for an atlas proxy, its materials' constants and 1×1 white for one without) and takes the normal from the atlas. Shadows are unchanged. Only an atlas's first three levels are drawn: its charts are padded by 4 texels, and below that level neighbouring charts run into one another, normals included. `HlodFeatureCounters::atlas_bytes` is what the atlases take on the GPU now. Measured on lavapipe: a 512 atlas proxy's G-buffer albedo against its atlas sampled on the CPU, FLIP mean 0.0016; against its houses as scene instances, IoU 1.000 and 1.02 of 255 on average. Not built: the night emissive mask (WPART-43).

**Review (atlases by default, WPART-45, review).** `eucalyptus-cook world hlod` reads the five `world.hlod_*` cook settings from the project's `config/world-partition.ron` (`HlodSettings::load`), and bakes a 512 atlas for every proxy with a mesh unless `world.hlod_atlas_px` says otherwise; a side that is no power of two from 64 to 4096 stops the cook. `HlodSettings::default()` still bakes none, for callers with no materials. Charts that do not fit with 4 texels of padding get 2, then 1, then a square of twice the side, up to 4,096; past that the cook fails and names the setting to lower. At 512, 1 texel of padding holds more charts than the 20,000 triangles a proxy may have, so at the default settings no atlas grows. An atlas keeps the levels its padding keeps charts apart in, 1 + log2 of it; the renderer draws those, three at most, and a parent proxy samples no coarser level of a child. A triangle that holds no texel's centre bakes the texel its own centre is in, so small charts are never left the atlas's mean. `HlodProxyStats::atlas_padding` says what each got, the command counts crowded atlases in its report, and `HLOD_STEP_VERSION` is 4, so every proxy is cooked again once. Measured on 121 to 1,296 boxes with atlases asked for at 256 texels (the 1,296 got 512): colour within 0.03 of 255 and normals within 0.4 degrees on average.

**Review (interiors from the world file, WPART-41, review).** Ruling: `reviews/p5/wpart41-ruling.md`. The world file of `eucalyptus-cook world hlod` takes two optional lists, `interiors` (`id`, `bounds`) and `portals` (`id`, `from`, `to`, `kind`, `starts_open`, `starts_sealed`, `door`, `centre`, `normal`, `half_extents`), and an object inside a room names its `interior` in place of its `cell`: the cook computes the host. An object has one of the two, never both; one in an interior has no `layer` and no `impostor`, and its pivot is inside the interior's bounds; a guid is used once in the world; everything `ManifestBuilder::finish` refuses fails the command. `euc_world_cook::build_interior_static_meshes` writes one `static_meshes` payload an interior with meshes (`MSTM` version 1 unchanged, the host cell in its header, asset id from `static_meshes/interior/<id>`), and its meshes and materials are the interior's dependencies. Interiors never feed the HLOD: a world has the same proxies, keys and record with them and without, and a file without them cooks the bytes it did before. `StaticMeshesKind` supports interiors: `WorldStatics` keeps an interior's set apart from its host's, in the host's cell frame, draws it while the interior is active, and refuses a payload whose header is not the host (`interior_static_cell`, `interior_instances`). An active interior is drawn like any other static mesh; portals cull nothing. `world_portals` lists the portals with their door state and `world_set_portal` opens, closes and seals them; `world_setup` takes `rooms`, and `world_run_until` also waits until no interior a source sees or stands in is missing. Baked lighting inside interiors is WPART-46 (review) and portal frusta are WPART-40.

**Review (baked lighting inside interiors, WPART-46, review).** Ruling: `reviews/p5/wpart46-ruling.md`. The light bake reads interiors' `static_meshes` payloads: a room's walls and furniture are in the bake scene of every cell, capture and room within `r.gi.bake_margin_m` of it, and a leaf cell's probe grid covers the height of every interior over its footprint, so a basement has probes. An interior with lightmapped meshes gets an atlas of its own (`CellBaker::bake_interior`), baked over the scene round its bounds and written as `baked_lighting` and `baked_lighting_key` payloads of the interior (`MBLC` and `MBLK` version 1 unchanged), which `WorldBakedLighting` places, reads by time key and takes away as the interior comes and goes, leaving its host's lighting alone. `eucalyptus-cook light bake` bakes them after the cells. A room's lamps and captures belong in its host cell's `static_lighting` payload; one on an interior is refused. Doors are baked as the static meshes leave them: a door that moves is not a static mesh, so its opening is baked open. A room has probes of its own too, in the same payloads (LGT-67, review).

**Built (the world file for other cooks, TERR-43, review).** `placed_world` reads the world file of `eucalyptus-cook world hlod` as that command does and gives its grid, data layers and exterior static meshes as triangles in world space, with each object's `shelters` field (true when left out). `ManifestBuilder::from_manifest` holds a written manifest again, byte for byte, and `take_payloads` takes one kind out, so another cook can add its payloads. `eucalyptus-cook terrain shelter` uses them; `world hlod` never carries its masks over and reports how many the new manifest leaves out.

**Review (the world folder the light bake reads, LGT-66, review).** Ruling: `reviews/p5/lgt66-ruling.md`. `eucalyptus-cook world hlod --out` writes each cooked mesh an object uses as `<asset>.mesh`, and gives each cell in the manifest a height range: the placed boxes of its exterior objects, data layers' included, and the bounds of the interiors it hosts, rounded outward. It writes every file whole or not at all and the manifest last. `eucalyptus-cook light bake --list` bakes that folder and adds its payloads to the manifest (`ManifestBuilder::take_interior_payloads` takes a kind out of the interiors, as `take_payloads` does for cells); like shelter masks they are not carried over by a new `world hlod`, which reports how many it leaves out.

**Review (static lamps, captures and material colours for the light bake, LGT-68, review).** Ruling: `reviews/lgt68-ruling.md`. The world file of `eucalyptus-cook world hlod` takes two more optional lists, `lights` (point, rectangle and disc) and `captures`. `build_static_lighting` finds the cell of each, the host of the smallest interior round a light or else the leaf cell under it, and always the leaf cell for a capture, and writes one `static_lighting` payload a cell (`euc_world::StaticLighting`, `MSLG`, whose format moved here from `euc_lighting_bake`). None of them changes a cell's height range. With `--out` the folder also has `<material>.bake_material`, the one colour and emission of each material an object is drawn with (`bake_colour`), as an entry of the bake file's `materials`; a material that gives none is said in the report and is no error. A world without the two lists has the payloads and the manifest it had. At run time `euc_world_render::WorldLamps` reads the payloads' point lamps (LGT-72, review); the rule for a lamp's room is `euc_world::room_of`, which the cook uses too.

**Built (static colliders stream with their cells, PHYS-06c, review).** The world cook writes a cell's and a data layer's static colliders as one `static_colliders` payload (`euc_world_cook::build_static_colliders`; physics' `MPSB`), and `eucalyptus-cook world hlod` makes them from the colliders the project's cook gives a mesh with a `collision` importer setting, each object's scale baked in and a ground mesh too wide for one physics region cut at the regions' edges (PHYS-61; the project's `physics.region_size_m`, so cook the world again when it changes); an object in an interior collides with its host cell. `euc_world_physics` puts them in the `PhysicsWorld` while the cell is active, or the layer on. `CellPayloadKind` has a new provided method, `staged_ready`: a kind that hands its staging to a job answers no until the job has ended, and the cell (or the layer, for one switched on later) spawns nothing before every kind says yes, so nothing in it moves before what it stands on is there. An error from it fails the cell. The other kinds answer yes by default and are unchanged.

## Purpose and scope

World partition turns a world of hundreds of km² and 50M+ placed instances into a bounded working
set. It divides the world into a hierarchy of **cells**, decides which cells must be resident and
active around every **streaming source** (players, cameras, cinematics, server-side players), drives
their load/activate/deactivate lifecycle, swaps in **HLOD** for distant cells, and keeps
large-world coordinates precise through origin rebasing. It is the single answer to "what part
of the world exists right now, and at what fidelity" for every other world-facing module.

**In scope**

- Hierarchical spatial grid of cells (default 128 m leaf, quadtree levels up to 16 km) plus vertical layering for tall cities.
- Data layers (base, night, mission-specific, seasonal, destruction states) that add or replace cell content.
- Streaming sources with predictive look-ahead from velocity, acceleration, flight paths and cinematic cameras.
- Cell state machine (unloaded → requested → loaded → activating → active → deactivating → unloading), with deadlines and budgets.
- HLOD generation at cook time and runtime swap with cross-fade.
- Origin rebasing and the `OriginShift` event; ownership of the render (camera) origin policy on top of `WorldPos`. Physics keeps its own region origins.
- Seamless interiors: interior cells, portals, and interior-aware streaming.
- Level instances: prefab-like placements of whole sub-levels, many times, with per-instance overrides.
- Runtime spatial queries (what is near X, which cell contains Y) over loaded and unloaded content.
- Server-side partition: gameplay payloads only, plus a batched cell-membership query that replication uses to pick each client's cells.

**Out of scope (owned elsewhere)**

- Byte-level IO, packages, decompression and memory residency: [io-streaming](../assets/io-streaming.md).
- Terrain heightfields and foliage instances: [terrain-foliage](terrain-foliage.md) (it registers its own per-cell payloads with us).
- Per-client cell selection, relevancy decisions and priority accumulators: [replication](../networking/replication.md) (it calls our batched cell-membership query).
- Shard ownership on meshed servers: replication's `ShardMap`; we keep active the cells it hands us.
- Precise physics queries (raycasts, overlaps): [physics](../simulation/physics.md); our `SpatialQuery` is coarse, cell- and bounds-level.
- GPU page tables for geometry and virtual textures: [renderer](../rendering/renderer.md), [geometry](../rendering/geometry.md).
- Editing tools (region load UI, one-file-per-actor storage UX): world-editor (studio); we own the storage format they edit.
- Procedural content creation: [procedural-generation](procedural-generation.md) (outputs placements into our cells).

## What to build

1. **Cell grid and hierarchy**: `CellId` encoding (level, x, y, z-slab) in a `u64`; leaf size cvar (default 128 m); quadtree levels L0 (128 m) to L7 (16 km); optional vertical slabs of 64 m for skyscraper districts.
2. **Cell manifest**: per-world cooked index mapping `CellId` to bounds, data layers present, payload list (entities, terrain tiles, nav tiles, HLOD), byte sizes, and dependency asset IDs. Memory-mapped at boot.
3. **Payload registry**: a `CellPayloadKind` trait that other modules implement (terrain, foliage, nav, population, procgen, time-weather shelter masks) so their per-cell data streams and activates with the cell without `euc_world` knowing their types.
4. **Streaming sources**: `StreamingSource` component with radius per payload kind, priority, and a motion model (static, ground vehicle, aircraft, scripted path, cinematic spline).
5. **Predictive look-ahead**: extrapolates each source along its motion model for a horizon (default 4 s, up to 8 s for aircraft) and produces a time-to-need per cell, which becomes an IO `Deadline`.
6. **Streaming planner**: per-tick job that unions all sources, computes desired cell set and fidelity (full, HLOD level n, unloaded), ranks by deadline and importance, and issues requests within byte and count budgets.
7. **Cell state machine**: explicit states and transitions with timeouts, cancellation and retry; time-sliced activation (spawn N entities per tick) so activating a dense city block never exceeds its tick budget.
8. **Activation pipeline**: deserialise cell entity blobs into ECS `Commands`, one spawn per entity (a cell's entities differ in shape and carry an `EntityGuid`, so not `spawn_batch`), resolve cross-cell references, register physics and nav payloads, emit `CellActivated`.
9. **Data layers**: `DataLayer` assets with runtime state (inactive, loaded, active), a priority/override order, and conditions (time of day, mission flag, season); layer switches stream as diffs, not full reloads.
10. **HLOD builder** (`euc_world_cook`): merges cell content into proxy meshes per HLOD level (merged meshes with simplified materials at level 1; at level 2+, impostor atlases that [geometry](../rendering/geometry.md), the only impostor baker, bakes as an asset-pipeline processor with no crate edge), registered as an asset-pipeline `Processor`; incremental rebuild when a cell's content hash changes.
11. **HLOD runtime**: `HlodSet` per cell group, screen-size-based selection with hysteresis, dithered cross-fade (8 frames) between HLOD and full content, and a guarantee that HLOD is resident before the full cell unloads.
12. **Origin rebasing**: `OriginPolicy` keeps the render origin within 2 km of the primary source; on a shift, publishes `OriginShift` at a tick boundary so renderer, audio and VFX rebase their `f32` state in the same tick. Physics does not rebase: it keeps its own 2 km region origins.
13. **Interiors**: interior cells keyed by a parent exterior cell and portal set; portal-graph visibility for streaming (an interior streams in when a portal is within radius and its door is openable); interiors may be level instances.
14. **Level instances**: `LevelInstance` placements referencing a sub-level asset with transform and override patch; shared cooked payload, instanced at activation; supports nesting (depth ≤ 4).
15. **Spatial index**: loose quadtree of entity bounds for active cells plus the manifest for unloaded ones; `SpatialQuery` for point, sphere, box, frustum and ray-against-cell-bounds queries.
16. **Server partition**: on servers, streams gameplay payloads only and answers a batched cell-membership query (`SpatialQuery::cell_membership`): for many origins in one pass, the cells in range and the entities in each cell, so replication builds every client's candidate cells without one query per client. Replication owns per-client cell selection. On meshed servers (v3), `euc_replication_mesh` hands us the shard's cells from its `ShardMap` through `set_shard_cells`; we keep only those active, plus the border margin, and never read `ShardMap` ourselves.
17. **Persistence hooks**: per-cell dirty state (destroyed props, moved vehicles, opened doors) serialised as `euc_reflect` patches so unloading and reloading a cell restores player-visible changes.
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
    R -->|IoRequest + Deadline + PrefetchHint| IO[euc_io]
    IO -->|StreamHandle ready| A[Activation pipeline<br/>time-sliced spawn]
    A -->|CellActivated| C[Consumers: renderer, physics,<br/>nav, terrain, population]
    R -->|cells no longer desired| U[Deactivate then unload<br/>after HLOD resident]
```

Per tick (in `PreTick`, as a `Normal`-priority job that must finish before `PostTick`):

1. **Gather** all `StreamingSource`s; each has radii per payload kind and a motion model.
2. **Predict**: for each source, sample its predicted position at t = 0, 0.5, 1, 2, 4 (and 8 for
   aircraft) seconds. Ground vehicles use constant-acceleration extrapolation clamped to the road
   graph direction when on a road; aircraft use velocity plus turn-rate cone; cinematics read
   their camera spline exactly. The earliest time a cell's loose bounds intersect a source's
   radius at any sample is that cell's **time-to-need**.
3. **Desire**: the desired fidelity of a cell is the best level any source asks for. Fidelity is
   `Full`, `Hlod(n)` or `None`; HLOD selection uses projected screen size with 10% hysteresis.
4. **Rank** requests by `(time_to_need, importance)`; importance boosts mission-critical layers
   and the cell under the player. Convert time-to-need to an absolute `Deadline` for `euc_io`.
5. **Budget**: stop issuing when bytes in flight ≥ `world.stream_inflight_mb` or resident cells
   reach `world.max_resident_cells`; when over budget, evict the lowest-priority `Full` cells to
   their HLOD (never evict a cell within the player's minimum radius).
6. **Prefetch**: send `PrefetchHint`s for cells with time-to-need in the 4–12 s band so
   `euc_io` can schedule them in idle bandwidth without committing memory.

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
  component columns, then applied as spawn commands at the next sync point in slices of
  `world.activate_slice_entities` (default 2,000) per tick. Payload kinds (terrain, foliage, nav)
  receive `on_activate` callbacks in registration order.
- **Deactivating** first runs payload `on_deactivate`, captures the cell's dirty state as patches
  (persistence), then despawns its entities in slices.
- A cell is never `Unloading` while a dependent HLOD that represents it is not resident; this
  ordering is what prevents holes in the skyline.

### HLOD

At cook time `euc_world_cook` builds, for every cell at L1 and above, an HLOD proxy of all
descendant content: level 1 = merged mesh with clustered geometry and a baked material atlas
(albedo, normal, ORM); level 2+ = octahedral impostors for buildings and trees, plus merged
terrain skirts. Geometry bakes the impostors; this cook only references them by `AssetId`. Proxies are geometry assets handled by [geometry](../rendering/geometry.md) as
regular cluster meshes, so they benefit from GPU culling. At runtime a parent cell's HLOD is shown
when its children are not all `Active`, and hidden (dither cross-fade over 8 frames) once they are.
Emissive night windows are baked into a separate HLOD emissive mask so the city skyline at night
uses the `night` data layer without loading interiors.

### Origin rebasing and coordinates

Authoritative positions are `WorldPos` (`f64`) everywhere (D11). Rendering uses `f32`
relative to a **local origin** owned by this module. [Physics](../simulation/physics.md) does not:
it keeps its own 2 km region origins on every world and ignores `OriginShift`. When the primary
source moves more than `world.rebase_distance_m` (default 2 km) from the origin, the origin snaps
to the nearest 1 km grid point under the source and `OriginShift { old, new, tick }` is published
in `PostTick`. Consumers must apply the shift before the next `Extract`. Servers do not rebase;
each client rebases independently, which is why networking never carries `f32` local positions.

### Interiors and portals

An interior is a set of interior cells attached to an exterior cell, connected through `Portal`
records (door or opening, with a convex polygon). Interiors stream when a portal enters a small
radius (default 40 m) and is reachable (door not locked, or player has a key flag), and activate
when the portal is within 15 m or visible. Inside an interior, exterior cells beyond the portal
frustum drop to HLOD, freeing memory for dense interiors. This happens only deep inside: more than
the stream radius (40 m) by path from every way out that is not sealed, and further than the source
could go within its look-ahead (4 s; 8 s in the air). An ordinary shop therefore frees nothing, and
a car in a tunnel or a hangar drops nothing until it is slow or far from the way out. Bringing the
exterior back takes a read of everything in the load radius, which the last metres to a door do not
leave time for. Replication can read the same portal graph
so players do not receive replication for rooms they cannot see into. Door state is set by
gameplay through `set_portal_openness`; audio reads it for propagation.

A room's baked light has two parts: its lightmapped meshes read an atlas, and everything else in its
bounds reads probes of the room's own (LGT-67); both stream with the interior. The bounds are to reach
no farther than the outer face of the room's walls, or the room's light shows outside. Its static
lights are listed by its host cell. A door that moves is baked open. A portal lets the light of the
other side into the first metre of the room, as far as it is open (LGT-69).

### Level instances

A `LevelInstance` references a sub-level asset (its own cell manifest in local space; one cooked payload; WPART-11) plus a
transform and an override `Patch`. At cook time, instances are expanded into the host cell's
manifest as a reference, not a copy: the sub-level's payload is cooked once and shared. At
activation the instance's entities are spawned with the instance transform applied and overrides
patched. This is how 3,000 near-identical petrol stations cost one cooked payload.

> **Resolution (delegated review, 2026-10-29).** Entities spawned from a level instance get `EntityGuid::derive(instance guid, sub-level local guid)`, applied again for each level of nesting, never the sub-level's own guids. The cook's uniqueness check runs over the expanded guids. At activation, an `EcsError::DuplicateGuid` means the entity is already live (carried or persistent): skip the authored copy and keep `holder`. Never fail the cell. Source file names use `EntityGuid`'s 16-hex-digit text form.

### Server partition and cell membership

The server runs the same planner with one source per connected player (no HLOD, no prediction
beyond 1 s), but only for **gameplay payloads** (colliders, nav, gameplay entities); render
payloads are excluded with the `server` feature. It keeps an entity-to-cell index for active
cells, updated when entities cross cells. [Replication](../networking/replication.md) owns
per-client cell selection: once per tick it calls `SpatialQuery::cell_membership` with every
client's view position and radius and gets back each origin's cells and the entities in each
cell, with each cell listed once. Replication applies its class radii, `RelevancyPolicy` chain
and send decisions on top; this module makes none of them.

### Threading and memory

- Planner and spatial index updates are kernel jobs at `Normal` priority (they finish within the
  tick); activation decoding runs as `Background` jobs; command application happens at ECS sync points.
- Cell entity payloads are decoded into `FrameAllocator`-backed staging buffers, then copied into
  ECS columns; nothing in the hot path allocates from the global heap.
- Memory tag `MemTag::World` covers the manifest, spatial index and staging; payload bytes are
  owned by `euc_io`'s `ResidencyManager` under its budget.

## Public API sketch

Signatures only. `WorldPartition`, `CellId`, `CellState`, `StreamingSource`, `DataLayer`,
`HlodSet`, `LevelInstance`, `OriginShift`, `SpatialQuery` and `CellPayloadKind` are canonical
names owned here; the rest are local to `euc_world`.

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
    pub fn bounds(self, grid: &GridDesc) -> DAabb; // world-space bounds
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
    pub fn pin_region(&mut self, bounds: DAabb, fidelity: Fidelity, reason: &'static str) -> RegionPin;
    /// Block-free readiness check used by loading-screen-free teleports.
    pub fn is_region_ready(&self, bounds: DAabb, fidelity: Fidelity) -> bool;
    pub fn local_origin(&self) -> WorldPos;
    pub fn spatial(&self) -> &dyn SpatialQuery;
    pub fn register_payload_kind(&mut self, kind: Box<dyn CellPayloadKind>);
    pub fn set_layer_state(&mut self, layer: DataLayerId, state: LayerState);
    /// Door state for a portal (gameplay calls this when a door opens, closes or breaks).
    pub fn set_portal_openness(&mut self, portal: PortalId, openness: f32);
    /// Meshed servers (v3): the shard's cells, handed over by euc_replication_mesh from its ShardMap.
    pub fn set_shard_cells(&mut self, cells: &[CellId], border_margin_m: f32);
    pub fn stats(&self) -> StreamingStats;
}

pub struct PartitionConfig {
    pub role: PartitionRole,              // Client, Server, Editor
    pub max_resident_cells: u32,
    pub stream_inflight_bytes: u64,
    pub activate_slice_entities: u32,
}

// ---------- Payload kinds (implemented by other modules) ----------
/// Per-cell data owned by another module (terrain tiles, foliage, nav tiles, shelter masks).
/// Registered at startup; euc_world streams and sequences it without knowing its type.
pub trait CellPayloadKind: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    /// Radius multiplier relative to the cell's default load radius (nav uses > 1, foliage < 1).
    fn radius_scale(&self) -> f32 { 1.0 }
    fn server_relevant(&self) -> bool;
    fn on_loaded(&self, cell: CellId, bytes: StreamHandle<[u8]>, cmds: &mut Commands) -> Result<(), WorldError>;
    /// Whether what was staged is ready to go live, for a kind that stages on a job. Nothing of
    /// the cell is spawned before every kind says yes (PHYS-06c).
    fn staged_ready(&mut self, cell: CellId, layer: Option<DataLayerId>, world: &mut World)
        -> Result<bool, WorldError> { Ok(true) }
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
    /// Cooked HLOD mesh assets (cluster meshes interpreted by euc_geometry; opaque IDs here).
    pub levels: SmallVec<[AssetId; 3]>,
    pub screen_size_thresholds: SmallVec<[f32; 3]>,
    pub emissive_night_mask: Option<AssetId>, // texture; opaque here like the meshes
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
/// Coarse spatial queries over cell content. Precise geometry queries go to euc_physics.
pub trait SpatialQuery: Send + Sync {
    fn cell_at(&self, pos: WorldPos, level: u8) -> CellId;
    fn cells_overlapping(&self, bounds: DAabb, out: &mut Vec<CellId>);
    fn entities_in_sphere(&self, centre: WorldPos, radius_m: f32, filter: QueryMask, out: &mut Vec<Entity>);
    fn entities_in_frustum(&self, frustum: &Frustum, filter: QueryMask, out: &mut Vec<Entity>);
    fn nearest(&self, pos: WorldPos, filter: QueryMask, max_dist_m: f32) -> Option<Entity>;
    fn interior_at(&self, pos: WorldPos) -> Option<InteriorId>;
    /// Portal graph of an interior (audio propagation, replication visibility).
    fn portals(&self, interior: InteriorId, out: &mut Vec<PortalLink>);
    /// Current door state: 0.0 closed, 1.0 fully open. None if the portal's cell is not loaded.
    fn portal_openness(&self, portal: PortalId) -> Option<f32>;
    /// Server: cell membership for many origins in one pass (replication's per-client candidates).
    fn cell_membership(&self, origins: &[(WorldPos, f32)], filter: QueryMask, out: &mut CellMembership);
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct PortalId(u32);

#[derive(Clone, Copy, Debug, Reflect)]
pub struct PortalLink { pub id: PortalId, pub from: CellId, pub to: CellId, pub centre: WorldPos }

/// Output of `cell_membership`; buffers are reused between ticks.
pub struct CellMembership {
    pub cells: Vec<(CellId, Range<u32>)>, // each cell once; range into `entities`
    pub entities: Vec<Entity>,
    pub per_origin: Vec<Range<u32>>,      // origin i: range into `cell_refs`
    pub cell_refs: Vec<u32>,              // indices into `cells`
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

Example (gameplay-crate code, not `euc_world`): a vehicle becomes a high-speed streaming source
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
  ("one file per actor"), RON, path `world/<world>/cells/<level>/<x>_<y>[_<slab>]/<EntityGuid>.ron`,
  holding `{guid: EntityGuid, template: AssetId, transform: {pos: [f64;3], rot, scale}, layer, overrides}`.
  `EntityGuid(u64)` is the persistent entity identity defined by [ecs](../core/ecs.md). Merge
  conflicts are per object, never per cell. world-editor (studio) and
  collaboration (studio) edit these files.
- **World manifest (cooked, `.mwm`)**: header `{magic "MWMF", version u16, schema_hash u64,
  grid: GridDesc, cell_count u32, layer_count u16}`, then a sorted array of
  `CellRecord {id: CellId, bounds, layers_mask: u64, payload_offsets: [(kind_hash u64, PackageEntry)], bytes u32, hlod: Option<AssetId>, flags}`.
  Sorted by Morton order of (x, y) within each level so range queries are contiguous. Memory-mapped
  via `euc_io`; ≈ 64 B per cell, so 1M cells ≈ 64 MB (counted in budget below). Version 2 adds
  `interior_count` and `portal_count` (u32 each) to the header, then after the dependencies an
  interior table (80 B each) and a portal table (72 B each), both ascending by id (WPART-15).
- **Cell entity payload**: per cell and layer, archetype-grouped columns in `euc_reflect` fast
  binary encoding (same layout family as ECS `WorldSnapshot`), positions stored as `f32` offsets
  from the cell centre and widened to `WorldPos` on activation; zstd per payload, packed into
  `.mpak` by [io-streaming](../assets/io-streaming.md).
- **HLOD assets**: regular cluster-mesh and texture sub-assets of the world (`AssetId::derive`),
  cooked by `euc_world_cook`, with a dependency on every source object's `ContentHash` so DDC
  invalidation is exact.
- **Persistence patch log**: per cell, a list of `(EntityGuid, Patch)`; saved by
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
| `world.portal_view_margin_m` | 4 | How far from a source its view through a portal may start |
| `world.index_subdivisions` | 2 | Spatial index leaves: the leaf cell halved this many times (32 m) |
| `world.debug_draw_cells` | false | Overlay |

## Integration points

| Module | World partition consumes | World partition provides |
|---|---|---|
| [ECS](../core/ecs.md) | `World`, `Commands`, `Events<T>`, `Resource`, `EntityGuid` (persistent identity in source files and patch logs) | `WorldPartition` resource, `StreamingSource`/`HlodSet`/`LevelInstance` components, `OriginShift`, `CellActivated`/`CellDeactivated` events |
| [math](../core/math.md) | `WorldPos`, `DVec3`, `DAabb`, `Frustum`, `Spline`, `Transform` | — |
| [runtime-kernel](../core/runtime-kernel.md) | `JobSystem`, `TaskPriority` (`Normal` planner, `Background` decode), `TickClock` | Planner and activation jobs scheduled in `PreTick` |
| [memory](../core/memory.md) | `FrameAllocator`, `MemoryBudget`, `MemoryPressure` events (evict to HLOD on pressure) | Budget report for `MemTag::World` |
| [reflection](../core/reflection.md) | `Reflect`, `Patch`, fast binary serializer, `CVar<T>` | Schemas for source cell files and manifest |
| [io-streaming](../assets/io-streaming.md) | `Vfs`, `IoRequest`, `IoPriority`, `Deadline`, `StreamHandle<T>`, `ResidencyManager`, `PrefetchHint` | Desired cell set with deadlines; `PrefetchHint`s with `HintTarget::Manifest`; source positions and velocities each tick for `ResidencyManager::set_sources` |
| [asset-database](../assets/asset-database.md) | `AssetId`, `AssetRef<T>`, `ContentHash`, `DependencyGraph` | Cell membership metadata for asset search ("which cells use this mesh") |
| [asset-pipeline](../assets/asset-pipeline.md) | `Processor`, `CookRequest`, `DerivedDataCache`, `AssetChanged` | `euc_world_cook` processors: cell builder, HLOD builder, manifest writer |
| [terrain-foliage](terrain-foliage.md), [navigation](../game-ai/navigation.md) (`euc_nav_world`) | `CellPayloadKind` implementations | Cell lifecycle callbacks, `OriginShift` |
| [audio-engine](../audio/audio-engine.md) (`euc_audio_world`) | — | Interior cells and the portal graph (`SpatialQuery::portals`, `portal_openness`), answering audio's interface request; `CellState` for bank loads |
| [procedural-generation](procedural-generation.md) | — (procgen depends on us and writes placements into source cells at cook time) | `CellId` bounds and layer IDs for `GenContext`; on-demand runtime cells via `CellPayloadKind` |
| [physics](../simulation/physics.md) (L2; no crate edge from `euc_world`) | `CellPayloadKind` implementation: `euc_world_physics` (peer edge to `euc_world`) puts each cell's `static_colliders` payload in with `insert_static_batch` and takes it out with `remove_static_batch` (PHYS-06c); region bounds for streaming hints. No origin rebase: physics keeps its own region origins | `GridDesc`, which the region grid is laid over (`euc_world_physics::grid_for`) |
| [destruction](../simulation/destruction.md) | — (destruction depends on us: L3 peer edge accepted here, README §7.1 rule 2) | `CellId`, cell load/unload events, `LevelInstance` (assembly placement) |
| [renderer](../rendering/renderer.md), [geometry](../rendering/geometry.md), [lighting-gi](../rendering/lighting-gi.md), [environment](../rendering/environment.md) | The renderer's predicted camera as a `StreamingSource`; HLOD meshes are opaque `AssetId`s here | `OriginShift`, `CellId`/`CellState`, `HlodSet` with fade state, `PrefetchHint`s (geometry) |
| [vfx](../rendering/vfx.md) | — (vfx depends on us: L3 peer edge listed in both specs) | `OriginShift` (vfx rebases particle positions in the same tick) |
| [population](../game-ai/population.md) | `CellPayloadKind` implementation (per-cell population data) | `SpatialQuery`, `StreamingSource`s and their predicted positions (population's request), `CellActivated` (spawn opportunities), district tags in cell flags |
| [replication](../networking/replication.md) | `StreamingSource`s at client view positions (server); the shard's cells from its `ShardMap`, through `set_shard_cells` (v3) | `CellId`, `SpatialQuery` (batched `cell_membership`, portal graph), `LayerStateMsg` |
| [time-weather](time-weather.md) | `CellPayloadKind` implementation for `ShelterMask` (time-weather depends on us) | `set_layer_state` used to toggle time-of-day and seasonal data layers; `CellId`, `OriginShift` |
| [gameplay-framework](../gameplay/gameplay-framework.md), [narrative-cinematics](../gameplay/narrative-cinematics.md) | — | `StreamingSource` for player pawns, vehicles and cinematic cameras; mission data layers; `is_region_ready` for teleports; persistence patch log for `SaveGame` |
| world-editor (studio) | — (L6; it maps its `RegionLoadRequest` to `pin_region`) | One-file-per-object storage, cell grid overlay, HLOD rebuild commands |
| [verification](../ai-tooling/verification.md) | — (L6; its `PlaytestBot`s drive the bot paths) | Pop-in and missed-deadline metrics for perf gates |

**Interface requests**

- Replication's request for a batched query: answered by `SpatialQuery::cell_membership`.
  Replication owns per-client cell selection; this module publishes no per-client interest sets.
- Audio's portal request: answered by `SpatialQuery::portals` and `portal_openness`.
- Destruction's peer edge (destruction → world-partition) is accepted and listed in Used by and
  in destruction's Depends on.
- `OriginShift` reach: renderer, geometry, lighting-gi and environment rendering list the peer
  edge to world-partition and rebase in the same tick. [vfx](../rendering/vfx.md) also rebases on
  `OriginShift`; the peer edge is listed in both specs.
- Camera streaming sources: the renderer adds a `StreamingSource` to its predicted camera (its
  interface request); gameplay, narrative and editor add them to their own cameras.

## Performance budgets

Console-baseline reference machine (README §2.1), flagship content density.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Planner tick (all sources, 4 players split-screen max) | ≤ 0.15 ms | 0.3 ms | `euc.world.plan` span |
| Activation on main sync point per tick | ≤ 0.6 ms | 1.0 ms | `euc.world.activate` span |
| Activation decode jobs (worker time per tick) | ≤ 2 ms total | 4 ms | span sum |
| Drive at 300 km/h through city: full-fidelity cells missing when visible | 0 per 10 min | 3 per 10 min | `world.pop_in` metric in `drive_300` bot |
| Fly at 500 km/h at 300 m altitude: HLOD gaps (no representation) | 0 | 0 | `world.hole` metric in `fly_500` bot |
| Time-to-need met (deadlines hit) | ≥ 99.5% of requests | 98% | `world.deadline_hit_ratio` |
| Teleport to arbitrary point to playable (fade) | ≤ 1.5 s | 3 s | `teleport_random` test |
| Origin shift handling (all consumers) | ≤ 0.2 ms | 0.5 ms | `euc.world.origin_shift` span |
| Spatial query: sphere 50 m in dense city | ≤ 4 µs | 10 µs | `bench_sphere_query` |
| Resident memory: manifest + index + staging (flagship) | ≤ 160 MB | 256 MB | `MemTag::World` |
| Resident payload bytes (owned by `euc_io`, requested by us) | ≤ 6 GB | 8 GB | `ResidencyManager` report |
| Server partition + batched cell-membership query, 150 clients | ≤ 0.25 ms per tick | 0.5 ms | `euc.world.server_membership` span |
| Cook: incremental HLOD rebuild after editing one building | ≤ 20 s | 60 s | cook farm metric |

Phase exit gates use the Target column: the P4 gate needs 0 pop-ins in `drive_300` and the
deadline ratio at target. Hard limits are where daily CI fails.

The spatial query row is a filtered query: people and vehicles, about 80 of the about 290
entities inside a 50 m sphere of the bench city (WPART-12; `reviews/done-sweep/batch9-ruling-a.md`
A10). The metric cell keeps its text, which `verify/baselines/reference/euc_world.json` repeats.

Engine context: the README's ≤ 5 ms simulation critical path at 60 fps gives world partition
≤ 0.75 ms on the critical path (planner + sync-point activation, README §2.3); decode work runs off the
critical path on workers.

## Open-source starting points

No open-source Rust crate does world partition at this scale; the core is in-house from v1. We
borrow building blocks and study engines for design.

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| Unreal Engine World Partition, HLOD and Level Instances (docs and talks) | UE5 line | Reference | Design reference for loose grid, data layers, one-file-per-actor, HLOD layers | Not usable code (licence); grid is 2D only | Adopt the concepts; add vertical slabs, velocity look-ahead and server cell-membership queries that UE leaves to game code |
| `rstar` | not used; in-house loose quadtree, WPART-12 | — | — | — | — |
| `glam` (via `euc_math`) | latest stable | 0 | Vector math in planner | None (already wrapped by math) | Keep through `euc_math` |
| `memmap2` (via `euc_io`/`euc_platform`) | latest stable | 0 | Memory-map manifests | None | Keep behind `euc_io` |
| `zstd` (via `euc_io`) | latest stable | 0 | Payload compression | CPU decode cost at 10 GB/s | `euc_io` moves to GPU decompression paths; no change here |
| `meshopt` (meshoptimizer bindings) | latest stable | 1 | HLOD mesh simplification and merging in `euc_world_cook` | Per-mesh, not scene-aware; no material baking | Wrap in v1; v2 adds scene-level merge, visibility-aware simplification and atlas baking in-house (shared with [geometry](../rendering/geometry.md)'s cluster builder) |
| `xatlas` (C++, via bindings) | latest stable | 1 | UV atlasing for HLOD material bakes | C++ FFI in a tools-only crate; slow for huge merges | Keep tools-only; replace with a parallel Rust chart packer in v2 if cook time budget is missed |
| `morton-encoding` or in-house bit interleave | latest stable | 0 → 2 | Morton order for manifest sorting | Trivial | Replace with 20 lines in `euc_math` |

Licences: the Rust crates are MIT, Apache-2.0 or zlib; `xatlas` (MIT) stays tools-only. zstd is
decided (BSD-3-Clause, IO-05) and used only through `euc_compress`, which `euc_io` wraps.

## Everything needed to be fully operational

- **Cook integration**: `euc_world_cook` processors registered with [asset-pipeline](../assets/asset-pipeline.md): cell assignment, entity payload writer, HLOD builder, manifest writer; incremental by `ContentHash`.
- **IO integration**: deadline-aware requests and prefetch through [io-streaming](../assets/io-streaming.md); residency budget negotiated at boot.
- **Payload registrations** from terrain-foliage, navigation, population, procgen and time-weather, each tested with a fake cell.
- **Editor**: region load and pin UI, cell grid and state overlay, data layer panel, HLOD preview and rebuild button, level-instance editing, streaming timeline panel (world-editor (studio) on our agent surface).
- **Test worlds**: `grid_test` (synthetic uniform 16 km² with N props per cell), `city_block_dense` (4 km² dense city with interiors and vertical slabs), `flight_corridor` (100 km straight line with landmarks), generated deterministically by [procedural-generation](procedural-generation.md) or a script.
- **Bots**: `drive_300`, `fly_500`, `teleport_random`, `interior_hop` paths for [verification](../ai-tooling/verification.md).
- **Server build**: `server` feature that excludes render payloads and HLOD.
- **Docs**: rustdoc with examples; `AGENT.md` listing the invariants below; a "how to add a payload kind" guide.

### Definition of done (v1, P4)

- [ ] All 20 "What to build" items implemented behind the API in this doc, except interiors (v2) and vertical slabs (v3); server shards may be stubs.
- [ ] The P4 world frame (11 km × 11 km; one region dressed, the rest greybox) streams with zero loading screens after boot.
- [ ] `drive_300` and `fly_500` bots pass hard limits on the P4 world for 30 minutes.
- [ ] Origin shift verified with renderer and audio consumers (no visible jump); physics unaffected (no impulse).
- [ ] HLOD built and swapped for every L1+ cell; incremental HLOD rebuild under 60 s.
- [ ] Agent surface registered and covered by contract tests.
- [ ] All perf budgets at hard-limit level; target level tracked.

v2 (P5) adds: interiors streaming seamlessly through at least 50 doors in the P5 city, in-house
spatial index, scene-aware HLOD. P6 adds the batched server cell-membership query at 150 clients, all targets met. v3 (P7)
adds: 200 km² flagship world, vertical slabs, per-shard cell sets for server meshing, persistent
dirty state for online worlds.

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
| Determinism | Server `cell_membership` results for a recorded 150-participant session replay | Identical results every tick across runs and worker counts |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton**: `euc_world` with the types in this doc as stubs; compile-only. Context: this doc, ECS and math API sections.
2. **Cell grid**: `CellId`, `GridDesc`, bounds, loose assignment. Gate: unit + assignment property test.
3. **Manifest format and writer** (`euc_world_cook`) plus mmap reader. Gate: golden manifest bit-identical across cooks; fuzz target exists.
4. **State machine with fake IO**: all transitions, cancellation, retries. Gate: fake-IO integration test.
5. **Planner v1**: sources, static radii, ranking, budgets (no prediction). Gate: hole property test with unlimited IO.
6. **Prediction**: motion models and time-to-need deadlines. Gate: `drive_300` bot on `grid_test`.
7. **Activation pipeline**: decode jobs, sliced spawns, payload callbacks. Gate: activation budget bench.
8. **Payload kind trait** plus a fake payload; then one task per real payload kind in the owning crate (terrain, nav, population, procgen, time-weather).
9. **Origin rebasing** with renderer and audio consumers. Gate: origin shift integration test.
10. **HLOD builder** (cook) then **HLOD runtime** (selection, fade, residency ordering). Gate: `fly_500` zero holes; golden screenshots.
11. **Data layers**. Gate: layer switch test (night layer on/off without full reload).
12. **Interiors and portals**, then **level instances**. Gate: `interior_hop` bot.
13. **Server partition and batched cell-membership query**. Gate: determinism test on replay.
14. **Agent surface, debug draw, editor panels** (editor panels as a separate world-editor task).

### Context to give agents

- This doc; `euc_io` request/deadline API; ECS `Commands` and events; `WorldPos` rules from
  `euc_math`; for HLOD tasks the geometry `ClusterMesh` API; for server tasks the replication
  `RelevancyPolicy` docs.

### Invariants to put in every prompt

1. No IO or decode work blocks the main thread; all waiting is through `StreamHandle` readiness.
2. A cell never unloads while it is visible and its HLOD representative is not resident.
3. Structural ECS changes from streaming only happen through commands at sync points, sliced to `world.activate_budget_ms`.
4. Authoritative positions are `WorldPos` (`f64`); `f32` local positions never leave the client process and never enter save files or the network.
5. `OriginShift` is applied by every consumer in the same tick it is published.
6. Cook output is deterministic: same inputs give a bit-identical manifest regardless of machine count.
7. `euc_world` never names a payload type from another crate; it only sees `CellPayloadKind`.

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
- Server portal and cell-membership data that replication's interest uses (competitive information exposure; coordinate with replication and anti-cheat).

## Agent surface

Registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under `world.`. Reads need
`world.read`. `world.load_region`, `world.unpin`, `world.set_layer`, `world.set_portal` and `world.drive_source` need
`world.write` (editor/headless sessions only) and are audit-logged; `world.rebuild_hlod` queues a
cook and needs `asset.write`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `world.grid` | — | `GridDesc` JSON | None |
| `world.cell_at` | `{pos: [f64;3], level?}` | `{cell, bounds, state, fidelity}` | None |
| `world.cells` | `{bounds?, state?, level?, limit}` | `[{cell, state, fidelity, bytes, layers}]` | None |
| `world.load_region` | `{bounds, fidelity, wait_s?}` | `{pin_id, ready: bool, elapsed_s}` | Pins region until `world.unpin` |
| `world.unpin` | `{pin_id}` | `{ok}` | Releases pin |
| `world.set_layer` | `{layer, state}` | `{ok}` | Changes data layer state |
| `world.portals` | `{interior?, limit?}` | `{portals: [{id, from, to, kind, door, centre, openness, sealed, host, interior_state}], total, truncated}` | None |
| `world.set_portal` | `{portal, openness?, sealed?}` | The portal's row | Sets a door's openness, or seals a portal |
| `world.sources` | — | `[{entity, priority, motion, predicted_path}]` | None |
| `world.drive_source` | `{entity?, path: [[f64;3]], speed_mps}` | `{source_entity}` | Creates/moves a headless source along a path |
| `world.streaming_stats` | `{window_s}` | `StreamingStats` (in-flight bytes, deadline hit ratio, pop-ins, holes) | None |
| `world.timeline` | `{window_s}` | Per-cell state transitions with timestamps | None |
| `world.query_sphere` | `{centre, radius_m, mask?}` | `[entity]` | None |
| `world.rebuild_hlod` | `{cells: [cell]}` | `{cook_request_id}` | Queues HLOD cook |
| `world.cell_membership` | `{origins: [{pos: [f64;3], radius_m}], mask?}` (server) | `[{origin, cells: [{cell, entities}]}]` | None |

Invariants exposed via `surface.invariants {namespace: "world"}`: the seven invariants above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P4 | Loose grid, planner with prediction, state machine, sliced activation, loose quadtree index, meshopt HLOD, origin rebasing, data layers, level instances | P5 needs interiors, or its dense city misses activation or pop-in limits; server cell-membership query needed for P6 |
| v2 | P5–P6 | Interiors and portals, in-house incremental spatial index, scene-aware HLOD with baked atlases and night emissive masks, batched server cell-membership query for 150 clients, GPU-assisted desirability (screen-size estimation on GPU) | Flagship world (200 km²) exceeds manifest/index memory or cook budget |
| v3 | P7 | Vertical slabs, hierarchical manifest paging (manifest itself streamed by L4+ regions), per-shard cell sets for server meshing (replication owns the shard map and `ShardHandoff`), persistent online dirty state, learned look-ahead (player-behaviour model trained on telemetry) | — (10-year target) |

10-year notes: content will be mostly generated, so cell counts grow faster than authored worlds
today. Keep the planner O(sources × candidate cells) with candidate cells bounded by radius, never
O(world cells).

## Risks and open questions

- **Activation spikes in dense cities.** Mitigation: sliced activation, per-tick hard cap, and
  priority boost for cells nearest the player; diagnostics flag cells whose payload exceeds 4,000 entities.
- **Prediction misses** (sudden U-turn, teleport, fast travel). Mitigation: minimum radius always
  loaded; teleports pin the destination out to the leaf load radius (`pin_region`) and go through
  `is_region_ready` with a short fade; HLOD guarantees a representation.
- **HLOD cook time** at flagship scale. Mitigation: incremental by content hash, DDC sharing, cook
  farm; budget gate on incremental rebuild.
- **Cell size choice** (128 m) may be wrong for interiors or open countryside. Mitigation: leaf size is a cook-time cvar per world; benchmark 64/128/256 m in P4.
- **Proposed: a shared `euc_spatial` utility crate (L0/L1)** for the loose quadtree used by world partition, navigation and population. Not in the module list; until accepted, the index lives in `euc_world` and others use `SpatialQuery`.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| WORLD-D1 | Loose hierarchical grid, one cell per object | No object splitting; big objects stream from coarser cells; simple manifests | Flat uniform grid (large objects duplicated or popping); octree of arbitrary depth (unbounded manifest) |
| WORLD-D2 | 128 m default leaf with vertical slabs only where flagged | Balance payload size (≤ 25 MB) vs request count; slabs only cost where needed | 3D grid everywhere (wasteful in countryside) |
| WORLD-D3 | Prediction converts to IO deadlines | Lets `euc_io` schedule globally against all requesters | Fixed larger radii (memory waste at 300 km/h) |
| WORLD-D4 | HLOD must be resident before children unload | Never show holes | Best-effort HLOD (holes at speed) |
| WORLD-D5 | Origin rebasing on clients only, servers stay `f64` | Networking and persistence stay in `WorldPos`; physics islands handle precision on servers | Global rebasing everywhere (complex for multi-player servers) |
| WORLD-D6 | One file per placed object in source control | Merge-friendly for hundreds of humans and agents | One file per cell (constant conflicts) |
| WORLD-D7 | Payload kinds via trait registration | Keeps `euc_world` independent of terrain, nav and audio crates | Hard-coded payload enum (dependency cycles) |
| WORLD-D8 | Streaming is never networked; only data layer state is | Each client streams by its own camera; less bandwidth | Server-driven streaming (latency, cost) |
