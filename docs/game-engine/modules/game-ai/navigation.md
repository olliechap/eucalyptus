# Navigation (`euc_nav`)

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
| Group | game-ai |
| Layer | L3 World and systems |
| Crate(s) | `euc_nav` (runtime), `euc_nav_build` (tile generation, used by cook and runtime rebuild), `euc_nav_world` (the world adapter: nav tiles as a world partition payload kind) |
| Depends on | [physics](../simulation/physics.md), [world-partition](../world/world-partition.md), core/* ([kernel](../core/runtime-kernel.md), [memory](../core/memory.md), [math](../core/math.md), [ecs](../core/ecs.md), [reflection](../core/reflection.md), [diagnostics](../core/diagnostics.md)) |
| Used by | [behavior](behavior.md), [population](population.md), [gameplay-framework](../gameplay/gameplay-framework.md), [verification](../ai-tooling/verification.md) (playtest bots), world-editor (studio) |
| Phase first needed | P2 (stub), v1 bots by P3, v2 by P5, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** `bake_tile` bakes a tile from 3D triangles: it rasterises a span heightfield, filters by slope, step and clearance, erodes by the agent radius, and merges cells into convex polygons (or keeps one per cell) with portals and connected components. Tiles save and load as `.mnav` bytes and refuse bad or newer data. `NavMesh` answers `nearest_poly`, `find_path` (A* over polygons, then a funnel pass in 3D, returning a `PathCorridor`), `random_point` within reach, `may_reach` and `area_at`. The old 2D triangle API was removed; it had no callers. The `nav_*` surface lives in `euc_nav_build` behind its `tools` feature and reaches a session through `euc_agent_surface`'s session access; `euc_engine_mcp` registers it (NAV-13). A session's baked navmesh is kept with the session, not in its world.

**Done (determinism).** Bakes, paths and crowd steps come out the same on every run: no navigation code iterates a default-hasher map or set (the crowd's neighbour grid, the tile index, the raycast and move-along-surface visit sets and the bake's vertex weld are `BTreeMap`/`BTreeSet`; the A* node index is a lookup-only map with a fixed hasher). `PathRequests::deterministic()` budgets on A* expansions alone: it never reads the clock and refuses a `PathBudget::time_budget` (`PathTickStats::time_budget_refused`). Tests: `bake_is_identical_twice`, `crowd_step_hash_stable`, `time_budget_refused_in_deterministic_mode`.

**Done (geometry sources).** A `NavGeometrySource` hands the builder triangles and area volumes inside a box, so a level bakes from what it collides with and the builder never sees the source's types (NAV-02, done). `NavInput::gather` collects the input for a box from any number of sources; `NavGeometry` and `NavInput` are sources themselves. `PhysicsSource` (the default `physics` feature of `euc_nav_build`) reads a physics `SceneQuery` snapshot: solid colliders give triangles, measured from the level's origin, with areas by `user_tag`, and tagged trigger volumes become area volumes from their bounds. Test: `physics_source_bakes_same_as_triangles` (the arena from box colliders bakes to the same `.mnav` bytes as from its triangles at the world origin). Terrain is a source through `HeightGrid` (TERR-11, done): a square grid of heights with an area per quad, two triangles a quad on terrain's diagonal, filled in by whoever owns the height field, so `euc_nav_build` does not depend on terrain; test `height_grid_bakes_same_as_triangles`, and the terrain gate test `a_road_through_terrain_bakes_with_its_areas` in `euc_terrain_cook`. (This status section is otherwise behind the code; a refresh is planned.)

**Done (settings and agent surface).** `NavSettings::from_values` reads the build keys (`nav.tile_size_m`, `nav.voxel_size_m`, `nav.runtime_partition`), the query budgets (`nav.query_budget_ms`, `nav.slice_max_nodes`) and the crowd keys (`nav.orca_max_neighbours`, `nav.crowd_lod_distances.lod0..2`, kept increasing), and those nine are live (NAV-03, done). `Crowd::assign_lods` gives each agent the LOD for its distance to the nearest viewer; reduced agents avoid every second tick and separation-only agents every fourth, keeping their velocity in between. The engine MCP server's `nav_*` tools work on a headless session: `nav_bake` bakes the session's solid physics colliders inside a box with the project's settings and keeps the mesh in the session, `nav_find_path` runs a query through `PathRequests` under the settings' budgets, `nav_dump_tiles` lists each tile with a content hash, and `nav_validate` checks polygon convexity, internal neighbours that point back, and link ends on the mesh. Tests: `crowd_lod_follows_distance_to_the_nearest_viewer`, the settings test, and the `nav` contract tests in `euc_engine_mcp`. The debug draws are not live yet.

**Done (links, NAV-04).** The auto link pass (`AutoLinkConfig`) finds drops, jumps and now mantles: a one-way `Vault` link (animation tag `mantle`) from a wall edge up onto the nearest walkable ledge top within `max_mantle_m` (2 m by default) with headroom over the wall. A `NavLadder` (a ladder's bounds, from `NavInput::ladders` or from solid colliders a `PhysicsSource` tags with `ladder_tags`) becomes a two-way `Ladder` link (tag `ladder`) between the floor at its foot and the ledge at its top, found on either side of its thin axis; a ladder that does not join two floors gives none. Authored links go into the tile holding their start, and a door link's `GateId` opens and shuts it (`NavMesh::set_gate_open`): a shut gate fails the path while `may_reach` still counts the way through, and a crowd agent that reaches a shut link plans again. What a link costs the search (`extra_m`) and how fast an agent crosses it (`pace`, `settle_s`) come from the agent profile: `LinkCosts` on the `QueryFilter`, set from an `AgentProfileAsset`'s `links` table over the `Human` defaults. Crowd agents send `LinkStarted` (kind and animation tag), `LinkFinished` and `Arrived` in order; gameplay does not play them yet, because brains do not drive pawns along navmesh paths yet.

**Done (dynamic obstacles and area marking, NAV-05).** The `TileCache` keeps each tile's compact heightfield, so obstacles (cylinders and boxes) carve tiles and give the ground back without re-voxelising; `move_obstacle` moves a crate's hole, dirtying the tiles it left and the ones it reaches, and `add_area`/`remove_area` mark areas at run time (a costly fire, or `AreaId::NULL` to cut a no-go strip). `TileCache::rebuild` takes a `RebuildBudget`: `nav.rebuild_budget_ms` (live) turned into tiles at a fixed 1 ms a tile so it never reads the clock, nearest a focus point first, then tile order. It builds the batch on the job system when given one and swaps every tile in only once all are built, so queries never see a half-built tile; the tiles come out byte for byte the same on 0 or 4 workers. `PathCorridor::repair` mends a corridor whose tiles were swapped or whose link went away: it plans from the agent to the first polygon past the stale part that still resolves (within `REPAIR_MAX_NODES` expansions) and keeps the rest, and crowd agents repair in place before falling back to a new request, so they keep walking (`CrowdAgent::repairs` counts it). Contours now tessellate edges between areas like walls, so a marked patch with no walls round it keeps its polygons instead of collapsing. `bench_tilecache_carve` (two 16 m tiles at 0.2 m voxels) measures about 0.67 ms on the CI machine in release, inside the 1 ms a tile.

**Built, in review (obstacles in the bake, TERR-45).** `NavInput::obstacles` holds what stands on the ground and is not ground: cylinders, boxes and boxes turned about up (`Obstacle::Turned`). `bake_tile`, `bake_level`, `bake_block` and `TileCache::build` cut them out of a tile after it is eroded, grown by the agent's radius, and no automatic link goes through or over one, up to the next floor above it. A bake refuses one with a bad number by its index. In a `TileCache` they are its first obstacles: `baked_obstacle(index)` gives the id, and removing it gives the ground back, also in a tile that they covered whole. The cache knows which obstacles reach each tile, so a rebuild looks at those only. A bake without any gives the same bytes as before. Tests: `euc_nav_build/tests/obstacles.rs`. Automatic links do not change when an obstacle goes.

**Done (bounded path cost, NAV-12).** `PathCostQuery::run` answers "what would it cost to get there" for many short questions, such as behaviour's position queries. It runs the same A* as `find_path` but stops at `PathCostLimits::max_nodes` expansions and at `max_cost` (it stops as soon as the cheapest open estimate is over the limit, and a goal polygon carries no heuristic so the limit never cuts off a path that fits), builds no corridor, and reports the polygons it expanded whatever the outcome (`PathCost::expanded`, with `PathCostStop::NodeLimit`, `CostLimit` or `Failed`). The query keeps its node list, index, open heap, goal list and the candidate list it snaps the start and goal with between runs, so it does not allocate once they have grown, whether a run finds a cost, stops at a limit or fails; `tests/cost_alloc.rs` counts allocations to hold it to that. Its cost is the search's cost over polygons; `find_path_to` may take the straight line when the goal is in plain sight over the cheapest area, so its cost is never above the query's and equal when the path turns. `find_path` stays the unbounded search that `PathRequests` slices. Tests: `path_cost_matches_find_path_within_limits`, `path_cost_stops_at_each_limit`.

**Done (grid paths, NAV-14, done).** `find_grid_path` runs A* over a 2D grid of cells (`GridCell`, rows growing down) whose entry costs come from the caller's closure, so `euc_nav` takes no tilemap dependency: four or eight neighbours, diagonals never across a blocked corner and costing the square root of two times the cell's cost, an octile (or Manhattan) heuristic scaled by the query's `min_cost` (0 or less is Dijkstra), and a `max_expansions` budget past which it returns a `Partial` path to the expanded cell nearest the goal. An impassable start or goal, or no connection, is `Unreachable`. Results repeat exactly: neighbours expand in a fixed order, the open heap orders by f, then h, then insertion, and visited cells live in a `BTreeMap`. `smooth_grid_path` turns the cells into points to walk, dropping every centre the caller's `clear(a, b)` test lets a straight segment skip, so a 2D game smooths with its own test. That test should be as wide as the walker: the tilemap's `CollisionWorld::line_of_sight` has no width and checks only cells that block rays, so for a body it is a lower bound, and a test that sweeps the body's radius against solid cells keeps smoothed points walkable. Tests check every path's cost against a reference Dijkstra on generated grids (`paths_are_shortest`).

**Done (streamed tiles, NAV-07, done).** Nav tiles stream with the world. `euc_nav_world`, a crate of its own so that `euc_nav` stays free of the world crates (2D games use its grid paths and link no 3D world), has `NavCellLayout` (a world's grid and its nav tile size: the tile keys each leaf cell owns, counted from the world's corner, and the corner a cell is baked from), `NavCellData` (a cell's cooked tiles; payload magic `MNVC`, a version, the cell, then `.mnav` tile bytes) and `NavTileKind`, the `"nav"` payload kind. World partition loads a cell's payload with the cell; the kind decodes it and checks every tile against the layout, puts the tiles into the world's `StreamedNavMesh` resource when the cell activates and takes them out when it goes. Because keys are global, `NavMesh` stitches the tiles of neighbouring cells as it stitches any two tiles, in whichever order the cells arrive. A data layer can carry tiles for a cell: they replace the tiles with the same keys while the layer is on (the greater layer priority wins, then the greater id) and the replaced tiles come back when it goes off. Servers load the kind. A cell is baked from its own corner with `euc_nav_build::bake_block`, so bake input stays in small `f32` metres anywhere in a 131 km world, and `NavMesh::swap_tiles` removes and adds a cell's tiles with one refresh. `encode_tiles` and `decode_tiles` read and write a tile list without a mesh. Tests: `euc_nav_world/tests/streaming.rs` on world partition's scripted IO (`a_path_crosses_a_cell_edge`: within 2% of the straight line; `a_layer_swaps_in_its_tiles_and_gives_the_base_back`; `a_bad_payload_fails_its_cell_and_leaves_nothing`). Not built: a nav cook processor in the asset pipeline (the test does what it will do), tiles for cells above slab 0, level-2 summaries for unloaded cells (hierarchical paths), a plugin that registers the kind, and the `euc.nav.add_tile` span.

**Built, in review (bounded streamed tiles, NAV-15).** A streamed mesh costs what its loaded tiles cost, whatever the session's history: `NavMesh` keeps its links in a map keyed by `LinkId`, a removed tile's baked links and a removed runtime link leave it, and ids are handed out in order and never reused, so a stale id held by a corridor or crowd never names another link (2^32 registrations a mesh, refused with `TooLarge` past that). `link_count` is what the mesh stores and what each refresh walks. `NavTile::from_parts` (and so every `.mnav` read) refuses tiles whose polygons share detail triangles before reading any, so the detail check reads each triangle at most once. Tests: `removed_tiles_free_their_links_and_ids_are_not_reused`, `overlapping_detail_ranges_are_refused`, and `streamed_cells_keep_links_bounded` in `euc_nav_world` (a cell with baked links streamed in and out 40 times).

**Built (tiles in the cell arena, NAV-18, done).** A streamed cell's nav tiles keep their bulk arrays (vertices, polygons, detail meshes, detail vertices and triangles, the BV-tree) in the cell's arena for the cell's life, read through `euc_memory::ArenaView`s, so there is one copy, charged to `MemTag::World` in the cell's `CellMemory` row and freed in the arena's one release. `NavTileKind::on_loaded_staged` decodes as before, then moves each tile in with `NavTile::into_arena`; a refused store fails the cell with a budget error and leaves nothing of it in `StreamedNavMesh`, and pressure eviction sheds the tiles with their cells. A data layer switched on after its cell is active keeps its tiles on the heap. Off-mesh links stay on the heap (they hold strings). `NavTile::in_cell_arena` says where a tile is; readers, queries, paths and `.mnav` bytes are unchanged. The memory table's `MemTag::Nav` does not exist; the tiles are charged to the cell arena's tag (a person check).

**Built (navigation's memory row, NAV-20, done).** A host reads navigation's resident CPU bytes in one call: `NavMemory::read(&partition.memory_report())` gives `arena_bytes`, what the `"nav"` kind staged in live cells' arenas (world partition's per-kind report, TERR-33; the kind counts each tile's arena arrays with `CellStaging::count_stored`, since it moves them in itself), and `heap_bytes`, what navigation keeps on the heap, charged to the fixed tag `World.Nav` (`MemTag::WorldNav`, id 24, under `World`, gauge `euc.mem.world_nav.reserved_bytes`): tiles staged with no arena (a data layer switched on later, a kind called outside a partition) and every tile's off-mesh links with their animation tags (`NavTile::heap_bytes`). The charge is reserved before a payload's tiles are kept, so a refusal fails the load and keeps nothing, and given back when the tiles go (their cell or layer unloads, a reload replaces them, or the kind is dropped). Not charged: tiles the tile cache rebuilds at run time, a `NavMesh` a game builds outside a partition, and the lane graph. `measure_nav_cpu_memory` records the row for the streamed test town (`euc_nav::measure_cpu_memory`, 0.044 MB for 16 cells, about 2.9 KB a cell). Tests: `euc_nav_world` `tests/arena_memory.rs`.

**Built, in review (lane graphs, NAV-06).** `euc_nav` has a `LaneGraph` built from per-cell `LaneChunk`s (`.mlane`, magic `MLNE`): directed lanes (a run that carries traffic both ways is two lanes) named by a `LaneKey` (road, lane, way) and the road distance they are entered at, so a lane joins the lane entered where it is left whenever both chunks are loaded, in either order, with no boundary stubs; junction connectors are named the same way, so they may join lanes in neighbouring cells. `insert_chunk` and `remove_chunk` keep lanes in reused slots with generations (a `LaneId` of a removed chunk stops resolving), so memory follows the loaded chunks. `route` is A* on time over (lane, entered by a change): length over speed limit, `nav.lane_junction_penalty_s` per junction, the caller's `LaneCost` (kinds, footprint width, minimum turn radius, congestion and red-signal weights), lane changes between parallel lanes over `nav.lane_change_length_m` at `nav.lane_change_penalty_s`, one change per lane run. Signal slots are per junction arm (`SignalSlotId`), `Off` until population writes them; `set_congestion` takes population's delay. A `LaneRoute` carries its path (lanes, junction curves and lane-change blends as `WorldPos` points with speed limit and an advised speed for curves and the stop at the end); `LaneFollower` and `lane_follow_target` give the pure-pursuit target (look-ahead `max(nav.lane_lookahead_s × speed, nav.lane_lookahead_min_m)`), the advised speed, the cross-track distance, and the next signal on the route, whose policy stays the driver's. `nearest_lane` finds the nearest lane of some kinds going a way. `euc_nav_build::cook_lane_chunks` cooks plain lane runs and junctions (the shape of terrain's `RoadCellData`, copied in by the world's cook, so terrain and navigation still have no crate edge) into chunks: Bezier junction curves sampled every `nav.lane_connector_step_m` with their tightest radius, straight-on lanes matched left to right by rank and turns made from the lanes on their own side, buses and bikes onto car lanes where the road ahead has none of theirs, ranked with the lanes they join so they turn only from their own side of them (NAV-19, done), no connectors for sidewalks or parking lanes, U-turns only with `nav.lane_u_turns` and from the inside lane (NAV-19), exits whose roads leave within 30 degrees of one another splitting the lanes between them and a hairpin into an arm on the right made from the rightmost lane (TERR-32, done); `crossing_connectors` checks that no two connectors of one arm joining one kind cross (NAV-19, review; run on the block and on `pg_valley_1km`'s junctions); output does not depend on input order. Tests: `euc_nav_build/tests/lanes.rs` on a generated two-cell block (the gate golden `tests/golden/lane_block.txt`; a kinematic bicycle on the follower drives 38 routes through both junctions and lane changes with zero lane departures, worst 0.41 m from the path), `euc_terrain_cook/tests/lane_export.rs` (terrain splines through the lane cook) and unit tests in `euc_nav`. Not built: the traffic gate (NAV-17), parking spots, cross-cell lane changes, the `nav.lane_route` command, the lane debug draw, and the `LaneGraphProcessor` cook step.

**Built, in review (what traffic reads, POP-02).** `LaneGraph::revision` goes up each time a chunk comes or goes, so a caller that keeps lane ids or connectors knows when to look them up again; `signal_slots` lists the slots of the loaded junctions; `connector_at` reads a place and a direction along a junction connector's curve, and gives nothing for one whose chunk has gone. The graph holds an entry for each slot of a loaded junction, so `set_signal_state` is one lookup, where it searched every junction of every chunk; a write for a junction that is not loaded is still dropped. Tests: `euc_nav_build/tests/lanes.rs`.

**Built, in review (routes in a large town, NAV-27).** `LanePlanner` finds the routes of `LaneGraph::route`, to the bit, and keeps its lists from one to the next, so a route costs only the nodes it searches (about 0.3 µs each) and allocates only itself. `begin` and `go_on` do the same search in parts, a number of nodes at a time; a chunk that comes or goes meanwhile ends it with `NavError::LanesChanged`, and congestion and signals count as they are when the search reads them. A planner holds about 64 bytes for each lane slot, up to twice that while the graph grows, so about 1 MB for 15,000 lanes: keep one for each user. `nearest_lane` passes over whole chunks by the box round their lanes, 0.004 ms among 14,784 lanes where it was 0.10; of two lanes as near the one in the lower slot is given, as before. Limits: a route of 2 km in a grid searches about 2,800 nodes, 0.9 ms in one go, so take it in parts; `go_on` must get the graph that the search began with; to find that there is no way takes a look at every lane that can be reached, 6 ms among 14,784 lanes, so take that in parts too (cars do not yet, POP-33); a lane reached by a change is not tried again from a place further back, so a place in it that is behind that change may have no route, or not the quickest (0 of 300 pairs without a route had one). A place behind the start on its own lane has a route round the block (NAV-28, in review). Traffic's cars on trips keep a planner, and so does the virtual simulation, which searches in parts (POP-30). Tests: `euc_nav_build/tests/lane_routes.rs` and `euc_nav/tests/lane_alloc.rs`.

**Built, in review (streamed lanes, NAV-16).** The lane graph streams with the world. `euc_nav_world`'s `LaneChunkKind` is the `"lane"` payload kind: a leaf cell's payload is its `.mlane` chunk unchanged (the chunk already carries its cell's key, `LaneCellLayout::chunk_key`, the cell's bits, and a version), checked against the cell on load; its lanes go into the world's `StreamedLaneGraph` resource (a `LaneGraph` made with the caller's `LaneSettings`) when the cell activates and leave when it goes, joined by lane key to the cells beside it in whichever order they arrive. A data layer can carry a chunk for a cell, which replaces the cell's whole chunk while the layer is on (the greater layer priority wins, then the greater id) and gives the base back when it goes off: a road closure is the cell cooked again without the closed lanes, and curves elsewhere that lead into them stop resolving. Servers load the kind. `euc_nav_build::cook_lane_cell` is the per-cell cook step: one cell's chunk from its road data and that of `LaneCellLayout::cells_around` (a junction's curves join lanes in the cells around it), equal to the whole-world cook's chunk for the cell when the junction's arms end in those cells. Tests: `euc_nav_world/tests/lanes.rs` on world partition's scripted IO (`a_route_crosses_a_cell_edge`, `a_closure_layer_swaps_in_and_gives_the_base_back`, `the_higher_priority_layer_wins`, `the_middle_cell_needs_its_neighbours_to_cook_its_junction`) and `each_cell_cooked_with_its_neighbours_is_the_whole_cook` in `euc_nav_build`. Not built: the `LaneGraphProcessor` in the asset pipeline (the test does what it will do), a plugin that registers the kind, and keeping signal states across a chunk swap (population writes them again).

**Done (spawn capacity export, POP-10).** `LaneChunk::tile_capacity` measures what a lane chunk puts in each square tile of its cell: sidewalk area (sidewalk lanes' length × width) and drivable lane length (car and bus lanes, each direction), each lane cut at the tile edges. Population's cook copies the numbers into its `.mpopcap` cell payload, answering its interface request with no crate edge. Test: `lanes_are_measured_tile_by_tile`.

**Built, in review (hierarchical paths, NAV-08).** `euc_nav`'s `hierarchy.rs` has `NavHierarchy`, the cluster graph of one `NavLayer` under one `QueryFilter`, a value the caller owns and keeps up with `sync(&mesh)`. Level 1: a tile's clusters are the connected components of its polygons under the filter; a portal node sits at the midpoint of a crossing between two tiles' polygons (one per run of crossings up to `PORTAL_RUN_SPLIT_M`, 8 m, three for a longer run), a link between tiles gets a node at each end, and the edges inside a tile are exact directed costs from path.rs's own search (restricted to the tile, with no heuristic). Level 2: cells of `HierarchyConfig::cell_tiles` tiles a side (4); the nodes whose crossing or link joins two cells, with edges from Dijkstra over level 1 inside the cell. Nodes are keyed by what they are (`HierarchyNodeKey`: tile keys, polygon indices and the crossing's millimetres, or a link's end points), never by slot, so the same mesh gives the same graph whatever order its tiles came in. `sync` returns at once when `NavMesh::version` is unchanged; otherwise it rebuilds the tiles that were added, removed or swapped or whose links or gate states changed, their four edge neighbours, and the cells holding any of them (`HierarchySyncStats`). `HierarchicalQuery::plan` snaps both ends (refusing at once when `may_reach` is false), runs the plain search when the two tiles are the same or neighbours, otherwise searches level 1 under `nav.hierarchy_level2_min_m` (512 m) and level 2 above, and refines the first window (`nav.hierarchy_window_tiles` route nodes, 4) with the polygon search restricted to the window's tiles and their neighbours; `refine_next` refines each later window, and `find_path` returns the whole corridor and cost. A hierarchy older than the mesh answers with the plain search (`stale_fallbacks`); a failed restricted refinement does too (`flat_fallbacks`). `flat_path_cost` and `dijkstra_path_cost` give the plain search's cost to measure against. Both settings are read by `NavSettings::from_values` into `NavSettings::hierarchy`. Tests (`euc_nav_build/tests/hierarchy.rs`, on maps generated there): `hierarchical_paths_stay_near_optimal` (rooms, a field, cheap and dear areas with a one-way drop and a gated door, and storeys; 256 pairs each forced to level 1 and to level 2; worst ratios 1.0125, 1.0697, 1.1717 and 1.0636 to the plain search, 2 of 256 pairs over 1.10 on the areas map, no fallbacks), `a_synced_hierarchy_matches_a_fresh_build` (60 seeded removes, adds, `swap_tiles`, tile cache carves, gate toggles and runtime links; after each sync the dump with costs equals a fresh build's and 64 paths are identical), `an_interior_swap_rebuilds_little` (5 tiles, 3 cells), `long_paths_expand_a_tenth_of_the_plain_search` (a 64×16 map of 32 m tiles, mean detour 2.2; plan expanded 2.3% of the plain search over 16 pairs at least 1.5 km apart, the worst pair 3.0%) and `the_hierarchy_is_deterministic`. The bench `bench_path_long` (160×32 tiles, 64 pairs at least 4.5 km apart, first window ready) has a median of 0.263 ms in release in the build container, under the 400 µs limit. Ruling: `reviews/p5/nav08-ruling.md`. Not built: level-2 summaries of unloaded cells and `.mnavh` (NAV-21), hierarchical paths in `PathRequests` and crowds (NAV-22), an incremental `NavMesh::refresh` and the stream-in budget (NAV-23); the hierarchy's bytes are reported by `heap_bytes` and not charged to `World.Nav`. Still open: the 150 µs target for `bench_path_long` is missed (0.263 ms), and the baseline has no samples from the reference runner; the plain polygon search is not exactly optimal (it is up to 2.5% dearer than Dijkstra's search over the same graph on the gate's maps, because a polygon's entry point depends on the route), so the ratios are measured against it as path.rs stands.

**Built, in review (flow fields and the crowd on jobs, NAV-24).** Agents sharing a goal share a route map: `flow.rs` has `FlowField` (built, or carried on by `reach` and `step`; `cost_from`, `corridor_from`), and `Crowd` groups its `MoveTarget::Point` agents by goal polygon, layer and filter, builds and refreshes a field for each group of `nav.flowfield_min_agents` or more, and steers them by it (`CrowdAgent::follows_flow_field`, `Crowd::flow_field`, `Crowd::flow_stats`). `PathReady` is sent when an agent joins a field, not at each refresh, and `corridor()` is `None` while it follows one. `Arrived` is sent again for a moved point only once that is beyond the arrive radius. Smaller groups keep their paths through small goal moves and never lose their place in the queue. `Crowd::update_with` steps steering, avoidance and movement on a `JobSystem`. The three `nav.flowfield_*` keys are live through `CrowdConfig::from_settings`. Tests (`euc_nav_build/tests/flow.rs`): routes from a field cost no more than a search from each start on four maps (1,024 routes, with area costs, a one-way drop, a ladder and a shut gate); 256 agents chase a moving goal for 600 ticks with no path request and 5,177 search steps, against 70,207 expansions when each plans; a goal in another polygon every tick with tiles swapping never leaves a follower without a way; the crowd is bit-identical on no jobs, 1, 2 and 5 workers and a shuffled pool. `euc_nav/tests/flow_alloc.rs`: a warmed refresh allocates nothing. `bench_crowd_1000` (release, 4-core build container, 1,000 agents, one moving goal): 1.6 ms a step with 3 workers, 2.6 ms on one thread, 3.3 ms when each plans its own path; a whole field over 501 polygons takes 0.08 ms. Not built: agents whose goals are on different polygons (a ring round the player) do not share a field; any mesh change refreshes every field; the crowd step still allocates; the P5 crowd limits (0.6 ms, 1.0 ms on 14 workers) are not met or measured on the reference machine (NAV-09). Ruling: `reviews/p5/nav24-ruling.md`.

**Built, in review (crowds through narrow gaps, NAV-30).** An agent of a `Crowd` walks through every gap that the bake lets it through, near its full speed: a wall ahead brakes it, one beside its way does not (`wall_line` in `crowd.rs`). A corridor that slid past a corner into a polygon of its later way no longer leads back round the corner, and an agent on a tile's edge gets the right next corner. Tests: `euc_nav_build/tests/narrow.rs`. 200 agents cross a wood of 128 by 128 m with 77 to 3,550 trees and rocks in at most 1.6 times the ticks of the open floor, where up to 60 of them used to stand for good. Not built: queues and priority at doors, so a crowd that presses into a narrow place brushes (up to 0.5 % of agents and ticks overlap by over 5 % of their radii, mostly for under a quarter of a second; NAV-32); an agent with a `Direct` target squarely behind a post stands before it. Ruling: `reviews/nav30-ruling.md`.

**Built, in review (short cuts keep off dear ground, NAV-33).** An agent with a path of its own goes round ground that its filter makes dear, as its search did, except where the way over it costs less. `PathCorridor` prices a way by its metres times the cost of the ground there, and takes the straight line at sight, a jump to a later polygon of its way, and the cut past a corner only when they are no dearer than what they replace. Before, a third of the walks over random mud cost over 1.15 times their plan and a few agents stood at it for ever; now 72 of 17,736 do and all arrive. Tests: `euc_nav_build/tests/narrow.rs`. Known limit: a crowd that keeps clear of each other still pushes its members into mud. Ruling: `reviews/nav33-ruling.md`.

**Built, in review (out of dear ground, and braking for a goal, NAV-35, 36 and 38).** An agent of a `Crowd` that stands in dear ground steps out of it first, by the nearest point of the edge, where that costs less than to walk along inside it. The search, the flow field and the prices of `PathCorridor` count it the same way. An agent that is held up by others goes straight on instead, or a press in a gap would lock. Followers of a flow field no longer swing at a mud's edge for ever (50 of 6,400 did). Every agent brakes in time for its goal at any speed, and for a goal that runs away by less, so a chaser does not hang back. Tests: `euc_nav_build/tests/narrow.rs` and `goals.rs`; `measure_a_press_at_the_mud` prints how many agents a press holds. Known limits: followers cut the corners of a mud by up to 0.3 m, since the field counts by the middles of the edges; an agent at 7 m/s takes corners up to 3 m wide (NAV-37); a pawn that a game walks by `PathCorridor::corners` itself does not step out. Reviews: `reviews/nav35-review.md`, `nav36-review.md`, `nav38-review.md` and `nav38-review2.md`.

**Built, in review (climbs and knock-offs, NAV-25).** `NavLinkKind::Climb` goes up a wall, over its top and, past a parapet or a fence (`NavLink::lip_m`), down the far side; `NavLink::climb` makes one whose cost counts the metres climbed. `AutoLinkConfig::climbs` (off by default, `max_climb_m` 6 m) finds them one way: onto ledges and roofs, over parapets, and over fences from both sides, where a mantle will not do. It needs room for the body on the way up (eaves refuse), over and down, and a wall with no opening taller than the agent; with it on a tile sees about 2 m further past its edges (`NavBuildConfig::border_m`), so walls on tile lines count. The crowd takes climbs and ladders as legs, up, over and down (`travel.rs`), and every other kind as the timed straight slide it was. `CrowdAgent::link_motion` gives the leg, the way to face and what is left. `CrowdAgentParams::climb_speed_mps` and `Crowd::set_climb_speed` set one agent's speed at any time, 0 to hold it, so a game can follow its animation; it is not part of the filter, so agents of different speeds still share a flow field. `Crowd::knock_off_link` drops an agent from any link: `KnockedOff`, `AgentState::Falling` under `CrowdConfig::gravity_mps2`, `Landed { fell_m, speed_mps }`, and it plans again. A climber falls on its side of the wall, and off the top the way it is pushed. A path or target that comes in on a link no longer takes the agent off it. `.mnav` is version 3 and reads version 2; custom link kinds go up to 22. Tests: `euc_nav_build/tests/climb.rs` and `climb_links_round_trip_and_old_files_still_read`. Not built: agents on one link do not queue or avoid each other; a wall destroyed under a climber does not drop it by itself; climbing down is a drop or an authored two-way climb; searches count metres and not climbing time, so an agent may climb where walking round is quicker (raise the kind's `extra_m`). Ruling: `reviews/p5/nav25-ruling.md`.

**Built, in review (flying agents, NAV-26).** `euc_nav_build::bake_flight` makes a `FlightVolume` from the triangles a navmesh bakes from: voxels of `nav.flight_voxel_size_m` (0.5 m), solid where any triangle may come within the clearance (the largest flyer's radius) of any part of them, in bricks of 32 a side with empty bricks not stored; `FlightVolumeBuilder` makes one from a game's own voxels. It answers `line_of_sight`, `nearest_open`, `rise` (straight up to a height or the first ceiling) and `space` (which open space a point is in, so an unreachable goal is refused without a search). `FlightSearch` is A* over the largest open cubes, sliced and capped, shortened by line of sight. `FlightCrowd` holds the flyers: `FlightTarget::Point`, `Above { point, height_m }`, `Stop` and `None`; a flyer that sees its goal flies straight at it, and the rest take turns within `nav.flight_nodes_per_tick` (2048) and keep their last way meanwhile. They avoid each other with ORCA in three dimensions (`orca3.rs`) and the final move is swept, so none enters a solid at any speed. `swoop` dives at a point that `aim_swoop` may move, sends `SwoopStruck` and `SwoopEnded`, climbs back to the height it began at and goes on to its target; others give way to a diver. `set_volume` changes the space at run time. Results are the same at any worker count, and a warmed step on the caller's thread allocates nothing (`euc_nav/tests/flight_alloc.rs`). Tests in `euc_nav_build/tests/flight.rs`: 30 routes through three towns are all found, never touch a wall, and are 1.038 times an any-angle reference's length at 95% and 1.047 at worst, for a median of 780 nodes and a worst of 12,794; 200 flyers chase a goal through a town for 720 ticks with none in a solid and no lasting overlap. `bench_flight` (release, 4-core build container, a 192 m town with towers): the bake takes 880 ms and gives 6.6 MB; 500 flyers with 285 waiting for a search, so the whole budget spent, step in 3.6 ms on one thread and 2.5 ms with 3 workers. Not built: changing part of a volume, streaming and a file format, perching and landing, turn-rate limits and banking, flyers and walkers avoiding each other, LOD, sharing a search between flyers with one goal, sky lanes, debug draw and agent tools. Ruling: `reviews/p5/nav26-ruling.md`.

**Still to do.** The `euc_nav_build` crate split, watershed regions and contours (polygons are merged rectangles now), the detail mesh, the BV-tree (queries scan polygons), stitching tiles together, raycasts, sliced and hierarchical queries through `PathRequests`, crowds and avoidance, and flight. The debug draw settings are not read yet.

## Purpose and scope

Navigation answers "how does this character or vehicle get from A to B, and how does it move
without bumping into others?" for every NPC brain, playtest bot and AI driver in Eucalyptus. It
owns the walkable representation of the world (tiled navmeshes, lane and sidewalk graphs, flight
and water volumes), the path queries over them, and the local steering that turns paths into
collision-free velocities for crowds of thousands. It must stream with the world, repair itself
when buildings collapse, and answer tens of thousands of path queries per second without ever
stalling the tick.

**In scope**

- Tiled navmesh generation (voxelise, region, contour, polygon mesh, detail mesh) per world-partition cell, at cook time and at runtime.
- Multiple agent profiles (human, large creature, small vehicle footprint) each with its own navmesh layer.
- Runtime tile rebuild for destruction, doors and dynamic obstacles; obstacle carving without full rebuild.
- Off-mesh links: jumps, drops, vaults, climbs, ladders, doors, elevators, vehicle entry points.
- Area types and per-query cost tables (road, sidewalk, grass, water, danger zones).
- Pathfinding: hierarchical A* over a cluster graph, tile-level A*, path corridors with string pulling (funnel algorithm), partial and best-effort paths; grid A* over a cost callback, for 2D games.
- Async batched path queries on kernel jobs with priorities and time-slicing.
- Local avoidance (ORCA/RVO2) and crowd management with LOD.
- Lane graph for vehicle traffic (lanes, junctions, signals as data) and sidewalk/crossing graph for pedestrians.
- 3D nav volumes for flight (sparse voxel octree) and water surface/underwater navigation.
- Spatial nav queries: nearest point on mesh, random reachable point, raycast on mesh, reachability.
- Streaming of cooked nav data with world-partition cells; cross-cell stitching.
- Server-side navigation for networked NPCs and bots; nav data is never replicated per tick.

**Out of scope (owned elsewhere)**

- Deciding where to go and why: [behavior](behavior.md) (NPC brains choose goals, cover, routes).
- Spawning, density and traffic rules (signal timing, right-of-way policy): [population](population.md) owns `TrafficController`; navigation stores lane topology and signal *slots* only.
- Character locomotion and animation from steering velocities: [gameplay-framework](../gameplay/gameplay-framework.md) (`CharacterMovement`) and [animation](../simulation/animation.md).
- Vehicle physics and control: [vehicles](../simulation/vehicles.md) turns `VehicleInput` or a `KinematicPath` into motion; it never reads nav data (VEH-D7).
- Collision geometry and physics queries: [physics](../simulation/physics.md).
- Cell streaming decisions and IO: [world-partition](../world/world-partition.md), [io-streaming](../assets/io-streaming.md).
- Terrain and road spline authoring: [terrain-foliage](../world/terrain-foliage.md) exports nav-relevant data; procedural city lanes come from [procedural-generation](../world/procedural-generation.md).
- Editor UI for nav tools: world-editor (studio) hosts panels built on this module's agent surface.

## What to build

1. **Voxeliser** (`euc_nav_build`): rasterises physics collision geometry for a tile (plus border) into a compact heightfield of spans; marks walkable spans by slope and step height per agent profile.
2. **Tile builder pipeline**: watershed or monotone region partitioning, contour tracing and simplification, convex polygon mesh (≤ 6 vertices per poly), detail height mesh; output a `NavTile` with polygons, adjacency, area IDs and BV-tree.
3. **Cook-time processor**: registers with [asset-pipeline](../assets/asset-pipeline.md) as a `Processor` that builds all tiles per cell and agent profile deterministically and stores them as cooked `NavTile` artifacts in the derived-data cache.
4. **`NavMesh` runtime container**: tile grid keyed by `(CellId, tile x, tile y, layer)`, polygon references (`PolyRef` = tile index + generation + poly index), tile add/remove at runtime, portal stitching between tiles and across cells.
5. **Agent profiles**: data asset describing radius, height, max step, max slope and allowed area mask; default set `Human`, `HumanLarge`, `Creature`, `CompactVehicle`; each profile owns a navmesh layer.
6. **Area and cost system**: up to 64 area types per project (road, sidewalk, crosswalk, grass, interior, water-shallow, hazard), per-query `QueryFilter` with include/exclude masks and cost multipliers.
7. **Off-mesh links (`NavLink`)**: authored or auto-generated (drop, jump, mantle and climb detection pass) links with type, cost, direction, required animation tag and optional gate entity (door, elevator) whose state toggles the link.
8. **Dynamic obstacles**: cylinder/box obstacles that carve tiles via a fast re-triangulation of affected tiles from a cached compressed heightfield (tile cache), without re-voxelising.
9. **Runtime rebuild service**: listens to physics `GeometryChanged` events (DEST-D7) and obstacle changes; re-voxelises affected tiles on low-priority kernel jobs with a deadline; swaps tiles atomically between ticks.
10. **Hierarchical graph (HPA*)**: clusters of polygons per tile and per cell, abstract graph of portal nodes, precomputed intra-cluster costs; rebuilt incrementally when a tile changes.
11. **Path query engine**: `PathQuery` with start/goal, profile, filter, priority and budget; A* at abstract level, refinement at polygon level, sliced execution (max nodes per slice); returns `PathResult` with corridor of polys and status (complete, partial, failed).
12. **Path corridor and string pulling**: funnel algorithm to produce straight path points; incremental corridor update as the agent moves (move-along-surface, optimise visibility, topology repair when tiles change).
13. **Async batched query scheduler**: per-tick queue of path requests, de-duplication of identical goal queries (flow-field fallback when > N agents share a goal), priority classes (player-visible, combat, ambient, background), time-sliced budget enforcement.
14. **Crowd and local avoidance (`Crowd`)**: ORCA velocity obstacles against neighbours and obstacle segments, neighbour search via uniform grid, per-agent desired velocity from corridor, separation and queueing; crowd LOD (full ORCA near player, simple separation mid-range, no avoidance off-screen).
15. **Lane graph (`LaneGraph`)**: directed lane segments with geometry (polylines on `WorldPos`), speed limit, lane type (car, bus, bike, tram), connectors through junctions, lane-change permissions, signal slots, parking spots; built from road splines and procedural city layouts.
16. **Sidewalk and crossing graph**: pedestrian network of sidewalk polylines, crosswalks tied to lane-graph signal slots, building entrances and points of interest; maps onto navmesh polys for seamless transitions.
17. **Nav volumes**: sparse voxel octree for flight (helicopters, drones, birds) with A* on octree nodes; water navigation layer (surface polys from water bodies, underwater volume for divers/fish).
18. **Spatial queries**: nearest poly, random point in radius (reachable-only option), mesh raycast, reachability test (connected-component IDs per profile for O(1) "can never reach" rejection).
19. **Streaming integration**: tiles load with their cell's activation, unload with deactivation; hierarchical graph keeps coarse cluster summaries for unloaded cells so long-distance routes still plan.
20. **Debug draw and diagnostics**: navmesh, tiles, areas, links, corridors, ORCA velocity obstacles, lane graph, query heatmaps via [diagnostics](../core/diagnostics.md) `DebugDraw`; metrics per budget.
21. **Agent surface**: build/inspect tiles, run path queries, validate reachability, list broken links, dump query stats (see Agent surface).
22. **Test worlds and benchmarks**: standard nav test maps (maze, multi-storey building, dense city block, open terrain 4 km², destruction arena) generated deterministically from seeds.
23. **Grid paths for 2D games**: `find_grid_path`, A* over cells with costs from a callback, bounded by an expansion budget with a partial answer, and `smooth_grid_path`, which straightens the result with the caller's line-of-sight test. Built (NAV-14, done).

## How it works

### Data model overview

```mermaid
flowchart TB
    subgraph Cook["Cook time (euc_nav_build, asset-pipeline Processor)"]
        G[Collision geometry per cell<br/>physics colliders, terrain heightfield] --> VX[Voxelise per profile]
        VX --> RG[Regions -> contours -> polys -> detail]
        RG --> T[NavTile artifacts]
        RS[Road splines, city layout] --> LG[LaneGraph + sidewalk graph per cell]
        AIR[Collision + bounds] --> SVO[Flight SVO per cell]
    end
    subgraph Runtime["Runtime (euc_nav)"]
        T --> NM[NavMesh tile grid]
        NM --> H[Hierarchical cluster graph]
        LG --> LGR[LaneGraph runtime]
        SVO --> NV[Nav volumes]
        Q[PathQuery queue] --> PE[Path engine: HPA* + tile A* + funnel]
        H --> PE
        NM --> PE
        PE --> PR[PathResult corridors]
        PR --> CR[Crowd: corridor follow + ORCA]
        CR --> DV[Desired velocities -> CharacterMovement;<br/>lane targets -> driver task Drive request]
    end
    WP[world-partition cell events] --> NM
    DST[physics GeometryChanged / obstacles] --> RB[Rebuild service] --> NM
```

### Tiles and coordinates

- Each world-partition cell (default 128 m) is divided into nav tiles of 32 m × 32 m (16 tiles per
  cell), cvar `nav.tile_size_m`. Tiles are small so a runtime rebuild of one tile fits a few
  milliseconds on one worker.
- Tile geometry is stored in **tile-local `f32`** relative to the tile origin, which is a
  `WorldPos` (`f64`). All public APIs take `WorldPos`; conversion happens at the boundary (D11).
  This keeps ≤ 1 mm precision anywhere in a 100 km world without `f64` math in inner loops.
- Voxel size defaults to 0.15 m horizontal (≈ agent radius / 3 for `Human` at 0.4 m radius) and
  0.1 m vertical. Each profile has its own layer; agents of one profile never query another's mesh.
- `PolyRef` is a 64-bit handle: 24-bit tile slot, 16-bit tile generation, 16-bit poly index,
  8-bit layer. Stale refs after a tile swap fail cleanly (generation mismatch), like `Entity`.

### Navmesh generation (Recast-class)

The build follows the established Recast pipeline, implemented in Rust in `euc_nav_build`:

1. **Rasterise** collider triangles (from [physics](../simulation/physics.md) cooked collision data,
   not render meshes) into a span heightfield per tile plus a border of `ceil(radius/voxel)` cells.
2. **Filter**: low-hanging obstacles (step height), ledge spans, low-height spans (agent height).
3. **Erode** walkable area by agent radius; mark areas from area volumes and terrain layer tags.
4. **Distance field + watershed regions** for open areas; **monotone partitioning** for fast
   runtime rebuilds (cvar `nav.runtime_partition = monotone`).
5. **Contours** traced and simplified (Douglas–Peucker, max error 1.3 voxels).
6. **Polygon mesh**: ear-clipping triangulation then greedy merge into convex polys ≤ 6 verts.
7. **Detail mesh**: sampled heights for accurate surface projection (≤ 0.2 m error).
8. **BV-tree** over polys (quantised AABBs, 16-bit) for nearest-poly queries.
9. **Link generation pass**: edge scan detects drops (≤ 4 m), jumps (gap ≤ 2 m), vault-able
   obstacles (height 0.5–1.2 m) and emits auto `NavLink`s tagged with animation requirements.
   A second pass, off by default, finds climbs over walls (≤ 6 m).

The build is **deterministic**: inputs are sorted by stable collider ID, no hash-map iteration, no
floating-point reductions across threads. The same cell always cooks to the same `ContentHash`,
so the derived-data cache hits across machines and agents can diff nav changes.

### Runtime rebuild and dynamic obstacles

Two mechanisms, chosen by the change type:

| Change | Mechanism | Cost per tile |
|---|---|---|
| Moving/temporary obstacle (parked car, barricade, closed door) | **Tile cache** carve: stored compressed layered heightfield per tile, obstacle stamped, re-run steps 4–8 only | ≤ 1 ms |
| Permanent geometry change (wall collapse, crater, building fracture) | **Full tile rebuild** from current physics colliders on a background job | ≤ 6 ms |

The rebuild service batches dirty regions per tick, sorts tiles by distance to the nearest
streaming source and by "agents currently pathing through", and runs them on `TaskPriority::Background`
jobs with a deadline. Finished tiles are swapped in at the `PostTick` sync point: the old tile is
retired, generation bumped, the hierarchical graph patched, and affected path corridors receive a
`CorridorInvalidated` flag so they repair on the next tick. Agents keep moving on their old
corridor until repair, so a collapse never freezes a crowd.

### Hierarchical pathfinding

Long routes in a 200 km² world cannot run polygon-level A* (millions of polys). Eucalyptus uses a
three-level hierarchy, a variant of **HPA*** (Botea et al., 2004):

```text
Level 2: cell clusters (128 m)   ~ 12k nodes for 200 km²   coarse route, survives unloaded cells
Level 1: tile clusters (32 m)    portal nodes on tile borders, intra-tile costs precomputed
Level 0: polygons                 A* only inside the corridor of level-1 tiles on the route
```

1. Snap start and goal to polys (`nearest_poly`); reject instantly if connected-component IDs differ.
2. Search level 2 (or level 1 for routes < 512 m) with A*; heuristic is straight-line distance × the
   filter's minimum cost multiplier (admissible).
3. Refine: run polygon A* restricted to tiles on the abstract route, in windows of 4 tiles ahead,
   so the first segment is ready fast and the rest is refined lazily as the agent moves.
4. String-pull with the **funnel algorithm** (simple stupid funnel) over the poly corridor to get
   straight waypoints; off-mesh links become explicit waypoints with their type.

A level-1 portal node sits at the midpoint of a crossing between two tiles' polygons. Each run
of contiguous crossings between the same two clusters gets one node, at its middle crossing, when
the run is at most `PORTAL_RUN_SPLIT_M` (8 m) long, and three (first, middle, last) when it is
longer.

Unloaded cells keep a level-2 summary (portal nodes and costs, ≈ 2 KB per cell) so a route across
the map is plannable; level 0/1 data streams in ahead of the agent as its streaming source moves.

### Query scheduling

```text
Tick N:
  PreTick   brains enqueue PathQuery (Commands-style, lock-free per-thread queues)
  Tick      nav.query_dispatch: sort by priority, merge duplicates, slice into jobs
            jobs run A* slices (max 512 node expansions per slice, cvar)
            unfinished queries carry over to tick N+1 (state kept in a pool)
  PostTick  results published as PathResult on the requesting entity; tile swaps applied
  Tick      nav.crowd_update: corridor follow -> ORCA -> desired velocity
```

- **Budget**: the dispatcher stops issuing slices when the per-tick nav budget (default 0.8 ms of
  critical-path CPU across workers at 60 Hz) is spent; remaining work rolls over. Priority classes:
  `Combat` > `PlayerVisible` > `Ambient` > `Background`. Starvation guard: any query older than
  0.5 s gets promoted one class.
- **Shared goals**: when ≥ `nav.flowfield_min_agents` (32) crowd agents head for points on one
  polygon, with the same layer and filter, the crowd builds one **flow field** (Dijkstra outwards
  from the goal over level-0 polygons, up to `nav.flowfield_max_cost_m` of path cost) and they all
  walk by it; see "Flow fields" below. Other callers' duplicate requests in the dispatcher are not
  merged.
- **Moving goals**: a queued request can be given a new start and goal without losing its place
  (`PathRequests::retarget`), so an agent whose goal never stops is still served in turn.
- **Determinism**: in deterministic mode queries are processed in (priority, entity) order and
  results applied in that order, so bots and replays reproduce exactly.

### Crowds and local avoidance

Each nav-driven entity has a `Crowd` membership with radius, max speed and avoidance priority. Per
tick, on kernel jobs of 32 agents each (`Crowd::update_with`), with the same result at any worker
count (grouping, field searches and path bookkeeping stay on the caller's thread):

1. **Corridor follow**: advance along the corridor, compute the steering target (next corner,
   with anticipation of turns and off-mesh link approach).
2. **Neighbour search**: uniform 4 m hash grid rebuilt per tick (one pass, cache-friendly SoA).
3. **ORCA** (van den Berg et al., 2011, "Reciprocal n-body collision avoidance"): linear program
   over up to 10 neighbours and nearby wall segments; output the velocity closest to desired that is
   collision-free for time horizon 2 s (agents) / 0.5 s (walls). A wall is a cone with three sides:
   not up to it within the horizon, or past either end. The side that costs the desired velocity least
   counts, so a wall beside the way holds nobody. An end is none where another wall goes on from it to
   the other side of the line of sight. Towards a wall it is next to, an agent may still go 0.1 m/s; the
   mesh stops it there.
4. **Constrain to mesh**: move-along-surface so the result never leaves the navmesh.
5. Write `desired_velocity` for [gameplay-framework](../gameplay/gameplay-framework.md)'s
   `CharacterMovement`, whose movement model feeds animation's motion matching.

#### Links and falls

Climbs and ladders are walked as separate legs (to the foot, straight up, level over the top,
straight down), each at its own speed, with time left over in a tick carried into the next leg.
Every other kind is a timed straight slide. An agent on a link takes no part in avoidance.

An agent knocked off a link falls `v·dt + ½g·dt²` a tick over a ground point that its push moves
along the mesh, so it never passes a wall and falls the same at any tick rate. A climber falls to an
end of its link, never to whatever mesh is under the wall's top, which may be the room behind it:
the foot on the way up, the far side on the way down, and off the top the side it is pushed to,
coming clear of the wall before it drops. A jumper falls to the floor below it, or to an end.

#### Flow fields

A horde that chases one player would otherwise plan a path for every member each time the player
moves. A `FlowField` answers all of them from one search:

- It labels **crossings** (each way out of each polygon) with the cost from there to the goal, not
  polygons: the best way out of a large polygon depends on where one stands on it. Costs are the
  path search's: area costs, link lengths and costs, gates. One-way links are followed one way.
- It is **lazy**: it searches only as far as its followers stand, keeps its frontier, and carries on
  when one needs more. What it has reached can be read at once.
- Followers hold no path. Each looks 8 polygons ahead along the field, string-pulls that, and
  steers at the first corner; with its goal in plain sight it walks straight at its own goal. So a
  refresh costs nothing per agent.
- The crowd **refreshes** a field when its goal enters another polygon or the mesh changes, under
  `nav.flowfield_nodes_per_tick`, while followers use the last one. A search under way is never
  restarted, so a fast goal cannot starve them. A step that has gone since is not taken: the agent
  holds its course until the refresh.
- A group keeps its field until fewer than half the threshold remain. Agents out of its reach plan
  for themselves. When a goal leaves the mesh (a player jumps), followers head for where it left,
  within 10 m of it, and do not arrive.

An agent planning for itself keeps its path while its goal moves less than a tenth of the distance
to it, and moves the path's end when the goal stays on the last polygon.

**Crowd LOD** keeps cost proportional to what the player can see:

| LOD | Distance / condition | Avoidance | Update rate |
|---|---|---|---|
| 0 | ≤ 40 m or on screen | Full ORCA, 10 neighbours | Every tick |
| 1 | 40–120 m | ORCA, 4 neighbours | Every 2nd tick |
| 2 | 120–300 m | Separation only | Every 4th tick |
| 3 | Beyond, or virtual | None; snap along corridor / lane | Owned by [population](population.md) |

Population agents take their LOD from their tier instead: Active 0, Reduced 1, Minimal 3.

### Lane and sidewalk graphs

- The **lane graph** is a directed graph of `Lane` segments (polyline, width, speed limit, type)
  connected by `LaneConnector`s through junctions. Junctions reference **signal slots** whose state
  is written by [population](population.md)'s `TrafficController`; navigation only reads them for
  route costs (e.g. avoid long red phases) and exposes them to AI drivers.
- Built at cook time from [terrain-foliage](../world/terrain-foliage.md) `SplineRoad`s and
  [procedural-generation](../world/procedural-generation.md) `CityLayout`, stored per cell, stitched
  across cells at load. Route search is A* on lanes with time-based cost (length / speed limit
  + junction penalty + learned congestion term from population). The caller's `LaneCost` carries
  the vehicle footprint (width, length, minimum turn radius), so navigation reads no
  `VehicleCapabilities` and has no vehicles edge.
- Vehicles follow lanes with a **pure-pursuit** look-ahead target (look-ahead = 0.8 s × speed,
  min 4 m); lane changes are planned as Bezier blends between parallel lanes. Output is a target
  point and target speed. Behaviour's driver task puts it in a `Drive` request in `BrainActions`,
  and gameplay-framework turns that into `VehicleInput` for [vehicles](../simulation/vehicles.md).
- The **sidewalk graph** connects building entrances, POIs and crosswalks. Pedestrians plan coarse
  routes on it (cheap, ~1k nodes per km²) and switch to navmesh corridors for the final 50 m and
  for anything off the graph (parks, plazas, interiors).

### Flight and water

- **Flight** (as built, NAV-26): a **sparse voxel octree** marks blocked space from collision:
  bricks of 32 by 32 by 32 voxels, 0.5 m by default, each with its 2, 4, 8 and 16 voxel levels, and
  nothing stored for an empty one. (The first design's 64 m root over 2 m leaves is the same shape at
  2 m voxels, too coarse for windows and alleys.) Voxels are grown by the flyer's radius, so a flyer
  is a point; flyers of very different sizes take a volume each. A* runs over the open cubes, moving
  to the nearest point of each shared face, with the way left weighted 1.5 times, then drops the
  points it can see past and draws in the corners. That replaces lazy theta*, which stays the
  fallback if routes come out longer than its gate allows. Open space is numbered by connected
  space, so out of reach is known at once. Per-cell volumes for streaming, and coarse "sky lanes"
  above building height that give cheap long routes for helicopters, are not built.
- **Water**: surface layer is a navmesh layer generated from water body polygons (from
  [environment](../rendering/environment.md) `WaterBody` data at cook time, depth-limited for boats);
  underwater uses the same SVO machinery with a depth mask.

### Memory

| Data | Size estimate | Residency |
|---|---|---|
| Navmesh tiles (`Human` profile), dense city | ≈ 40 KB per tile, ≈ 0.6 MB per cell | Loaded cells only: the arrays in the cell's arena (`MemTag::World`, reported by kind), links and heap tiles under `World.Nav` (NAV-20) |
| Tile cache (compressed heightfield) | ≈ 25 KB per tile | Active cells near streaming sources (≤ 1 km) |
| Hierarchical level-2 summary | ≈ 2 KB per cell, ≈ 25 MB for 200 km² | Always resident |
| Lane graph | ≈ 30 KB per city cell | Loaded cells; level-2 lane summary always resident |
| Per-agent crowd state | 128 B SoA | Pool, preallocated to profile max |
| Query state (open list, closed set) | 64 KB per in-flight query | Pool of 256, frame arenas for slices |

Target total resident nav memory for the flagship client: ≤ 320 MB.

## Public API sketch

Signatures only. Canonical names owned here: `NavMesh`, `NavTile`, `PathQuery`, `PathResult`,
`Crowd`, `LaneGraph`, `NavLink`.

As built, `NavTileKey` is `(x, z, layer)` counted from the world's corner, not `{cell, x, y,
layer}`: a cell owns a range of global keys (`euc_nav_world::NavCellLayout`, NAV-07). The sketch
below shows the built key, confirmed by delegated review (Decision Maker, 2026-11-21,
`reviews/done-sweep/batch13-ruling-b.md` B1).

```rust
// ---------- Handles ----------
/// 64-bit polygon handle: tile slot, tile generation, poly index, layer.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct PolyRef(u64);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct NavTileKey { pub x: i32, pub z: i32, pub layer: NavLayer }

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct NavLayer(u8);                   // one per AgentProfile

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct AreaId(u8);                     // < 64

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct LaneId(u32);

// ---------- Profiles and filters ----------
#[derive(Clone, Debug, Reflect)]
pub struct AgentProfile {
    pub name: String,
    pub radius_m: f32,
    pub height_m: f32,
    pub max_step_m: f32,
    pub max_slope_rad: f32,
    pub layer: NavLayer,
}

/// Per-query area mask and cost multipliers. Cheap to copy; brains keep a few presets.
#[derive(Clone, Copy, Debug, Reflect)]
pub struct QueryFilter {
    pub include: u64,                      // bit per AreaId
    pub exclude: u64,
    pub link_mask: NavLinkKindMask,
    pub area_cost: [f16; 64],              // multiplier per AreaId, >= 1.0 except preferred areas
}

// ---------- Navmesh ----------
/// Cooked or runtime-built tile. Geometry in tile-local f32, origin is a WorldPos.
pub struct NavTile { /* header, verts, polys, links, detail mesh, bv-tree */ }

impl NavTile {
    pub fn key(&self) -> NavTileKey;
    pub fn origin(&self) -> WorldPos;
    pub fn content_hash(&self) -> ContentHash;
    pub fn poly_count(&self) -> u32;
}

/// Resource: the runtime tile grid for all profiles.
pub struct NavMesh { /* tile slots, portal stitching, hierarchy, component ids */ }

impl NavMesh {
    pub fn add_tile(&mut self, tile: Arc<NavTile>) -> Result<(), NavError>;
    pub fn remove_tile(&mut self, key: NavTileKey) -> Result<(), NavError>;
    pub fn tile(&self, key: NavTileKey) -> Option<&NavTile>;

    pub fn nearest_poly(&self, layer: NavLayer, pos: WorldPos, extents: Vec3, filter: &QueryFilter)
        -> Option<(PolyRef, WorldPos)>;
    pub fn random_point(&self, layer: NavLayer, center: WorldPos, radius_m: f32,
        filter: &QueryFilter, rng: &mut Rng) -> Option<(PolyRef, WorldPos)>;
    pub fn raycast(&self, start: PolyRef, from: WorldPos, to: WorldPos, filter: &QueryFilter)
        -> NavRaycastHit;
    /// O(1) rejection: false if the polys are in different connected components.
    pub fn may_reach(&self, a: PolyRef, b: PolyRef) -> bool;
    pub fn area_at(&self, poly: PolyRef) -> AreaId;
}

// ---------- Off-mesh links ----------
#[derive(Clone, Debug, Reflect)]
pub struct NavLink {
    pub kind: NavLinkKind,
    pub start: WorldPos,
    pub end: WorldPos,
    pub bidirectional: bool,
    pub cost: f32,
    pub anim_tag: Option<Name>,            // animation the mover must play to traverse
    pub gate: Option<Entity>,              // door/elevator entity whose state enables the link
    pub lip_m: f32,                        // a climb's parapet or fence, above its higher end
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum NavLinkKind { Jump, Drop, Vault, Ladder, Door, Elevator, VehicleEntry, Teleport, Climb, Custom(u8) }

// ---------- Path queries ----------
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Reflect)]
pub enum PathPriority { Background, Ambient, PlayerVisible, Combat }

#[derive(Clone, Debug, Reflect)]
pub struct PathQuery {
    pub requester: Entity,
    pub layer: NavLayer,
    pub start: WorldPos,
    pub goal: PathGoal,
    pub filter: QueryFilter,
    pub priority: PathPriority,
    pub max_partial_cost: Option<f32>,     // accept best partial path beyond this cost
}

#[derive(Clone, Debug, Reflect)]
pub enum PathGoal {
    Point(WorldPos),
    WithinRadius { center: WorldPos, radius_m: f32 },
    AnyOf(SmallVec<[WorldPos; 4]>),        // nearest reachable of several (cover points, exits)
    Lane { lane: LaneId, offset_m: f32 },
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct PathTicket(u32);

#[derive(Clone, Debug, Reflect)]
pub enum PathStatus { Complete, Partial, Failed(PathFailure) }

#[derive(Clone, Copy, Debug, Reflect)]
pub enum PathFailure { NoStartPoly, NoGoalPoly, Unreachable, BudgetExceeded, TileUnloaded }

/// Component written onto the requester when a query finishes.
#[derive(Component, Clone, Debug, Reflect)]
pub struct PathResult {
    pub ticket: PathTicket,
    pub status: PathStatus,
    pub corridor: PathCorridor,
    pub cost: f32,
    pub computed_tick: u64,
}

pub struct PathCorridor { /* SmallVec<PolyRef>, straight waypoints with link annotations */ }

impl PathCorridor {
    pub fn waypoints(&self) -> &[Waypoint];
    pub fn is_valid(&self, mesh: &NavMesh) -> bool;
    /// Move along the corridor surface; repairs topology locally if tiles changed.
    pub fn advance(&mut self, mesh: &NavMesh, new_pos: WorldPos, filter: &QueryFilter) -> CorridorEvent;
}

/// System parameter for brains: enqueue without locks, results arrive as PathResult.
pub struct PathRequests<'w, 's> { /* per-thread queue */ }

impl PathRequests<'_, '_> {
    pub fn request(&mut self, query: PathQuery) -> PathTicket;
    pub fn cancel(&mut self, ticket: PathTicket);
    pub fn retarget(&mut self, ticket: PathTicket, start: WorldPos, goal: PathGoal) -> bool;
}

// ---------- Crowd ----------
/// Component: membership of a nav-driven entity in the crowd simulation.
#[derive(Component, Clone, Debug, Reflect)]
pub struct Crowd {
    pub profile: NavLayer,
    pub radius_m: f32,
    pub max_speed_mps: f32,
    pub avoidance_priority: u8,            // higher is yielded to
    pub lod: CrowdLod,
    pub desired_velocity: Vec3,            // output, read by CharacterMovement
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum CrowdLod { Full, Reduced, SeparationOnly, None }

/// As built (NAV-24), `Crowd` is a value holding its agents. With `jobs` the result is the same
/// at any worker count.
impl Crowd {
    pub fn update_with(&mut self, mesh: &NavMesh, requests: &mut PathRequests, dt: f32,
        jobs: Option<&JobSystem>);
    pub fn flow_field(&self, agent: CrowdAgentId) -> Option<&FlowField>;
    pub fn flow_stats(&self) -> CrowdFlowStats;
    /// Speed on climbs and ladders; 0 holds, `None` is the kind's pace.
    pub fn set_climb_speed(&mut self, agent: CrowdAgentId, mps: Option<f32>) -> Result<(), NavError>;
    /// Drops an agent off the link it is on. False when it is on none.
    pub fn knock_off_link(&mut self, mesh: &NavMesh, agent: CrowdAgentId, push: Vec3)
        -> Result<bool, NavError>;
}

/// Every way to one goal, from one search. The crowd makes its own; a game may build one to ask
/// path distances from many places.
pub struct FlowField { /* crossings and their costs, the open frontier */ }
impl FlowField {
    pub fn new(mesh: &NavMesh, query: &FlowFieldQuery) -> Result<Self, PathFailure>;
    pub fn build(mesh: &NavMesh, query: &FlowFieldQuery) -> Result<Self, PathFailure>;
    pub fn reset(&mut self, mesh: &NavMesh, query: &FlowFieldQuery) -> Result<(), PathFailure>;
    pub fn reach(&mut self, mesh: &NavMesh, polys: &[PolyRef], max_nodes: usize) -> usize;
    pub fn cost_from(&self, mesh: &NavMesh, poly: PolyRef, pos: WorldPos) -> Option<f32>;
    pub fn corridor_from(&self, mesh: &NavMesh, poly: PolyRef, pos: WorldPos) -> Option<PathCorridor>;
}

/// Component: the target the crowd system steers toward.
#[derive(Component, Clone, Debug, Reflect)]
pub enum MoveTarget { None, FollowPath(PathTicket), Direct(WorldPos), Stop }

// ---------- Lanes ----------
pub struct LaneGraph { /* lanes, connectors, junctions, signal slots, per-cell chunks */ }

impl LaneGraph {
    pub fn lane(&self, id: LaneId) -> Option<&Lane>;
    pub fn nearest_lane(&self, pos: WorldPos, heading: Vec3, kinds: LaneKindMask) -> Option<(LaneId, f32)>;
    pub fn route(&self, from: (LaneId, f32), to: (LaneId, f32), cost: &LaneCost) -> Result<LaneRoute, NavError>;
    pub fn successors(&self, id: LaneId) -> &[LaneConnector];
    pub fn signal_slot(&self, junction: JunctionId, approach: LaneId) -> Option<SignalSlotId>;
    /// Signal state is written by population's TrafficController each tick.
    pub fn signal_state(&self, slot: SignalSlotId) -> SignalState;
    pub fn set_signal_state(&mut self, slot: SignalSlotId, state: SignalState);
    /// The signal slots of the loaded junctions, ascending.
    pub fn signal_slots(&self) -> impl Iterator<Item = SignalSlotId> + '_;
    /// A place along a junction connector's curve, and the way it goes there.
    pub fn connector_at(&self, connector: &LaneConnector, offset_m: f32) -> Option<(WorldPos, Vec3)>;
    /// Goes up each time a chunk comes or goes; ids and connectors from before may be stale.
    pub fn revision(&self) -> u64;
}

/// Finds the routes of `LaneGraph::route` and keeps its lists between them.
pub struct LanePlanner { /* nodes, the open list, the search under way */ }

impl LanePlanner {
    pub fn route(&mut self, graph: &LaneGraph, from: (LaneId, f32), to: (LaneId, f32), cost: &LaneCost)
        -> Result<LaneRoute, NavError>;
    /// Begins a search that `go_on` works off, at most `nodes` nodes at a time.
    pub fn begin(&mut self, graph: &LaneGraph, from: (LaneId, f32), to: (LaneId, f32), cost: &LaneCost)
        -> Result<(), NavError>;
    pub fn go_on(&mut self, graph: &LaneGraph, nodes: &mut u32) -> Option<Result<LaneRoute, NavError>>;
}

/// Route cost supplied by the caller (behaviour's driver task, population). It carries the
/// vehicle footprint; navigation reads no vehicle types.
#[derive(Clone, Debug, Reflect)]
pub struct LaneCost {
    pub kinds: LaneKindMask,
    pub width_m: f32,              // lanes narrower than the footprint are skipped
    pub length_m: f32,
    pub min_turn_radius_m: f32,    // connectors tighter than this are skipped
    pub congestion_weight: f32,
    pub signal_weight: f32,
}

/// Pure-pursuit helper for behaviour's driver task, which puts the target in a `Drive` request.
pub fn lane_follow_target(graph: &LaneGraph, route: &LaneRoute, pos: WorldPos, speed_mps: f32)
    -> LaneFollowTarget;

// ---------- Rebuild ----------
/// Built from physics `GeometryChanged` events and obstacle changes; batched per tick.
#[derive(Clone, Copy, Debug)]
pub struct NavDirtyRegion { pub bounds: DAabb, pub kind: DirtyKind } // Obstacle | Geometry

// ---------- Plugin and errors ----------
pub struct NavPlugin { pub profiles: Vec<AssetRef<AgentProfileAsset>> }
impl EnginePlugin for NavPlugin { /* registers resources, systems, processor, agent surface */ }

#[derive(thiserror::Error, Debug)]
pub enum NavError {
    #[error("tile {0:?} is not loaded")]
    TileNotLoaded(NavTileKey),
    #[error("stale poly ref {0:?}")]
    StalePoly(PolyRef),
    #[error("tile build failed for {key:?}: {reason}")]
    BuildFailed { key: NavTileKey, reason: String },
    #[error("no lane route")]
    NoLaneRoute,
    #[error("nav memory budget exceeded")]
    BudgetExceeded,
}
```

## Data formats and schemas

- **Cooked `NavTile` (`.mnav`)**: header `{magic "MNAV", version u16, key NavTileKey, origin WorldPos (3×f64), build_params_hash u64, content_hash [u8;32]}`,
  then sections: vertices (quantised u16 per axis relative to tile AABB, 1.5 cm step), polys
  (vertex indices, neighbour refs, area, flags), detail mesh, BV-tree, link table (a climb's lip since version 3), cluster table.
  Little-endian, 16-byte aligned, zstd per tile, loaded zero-copy into `NavTile` after decompression.
  Packaged inside the cell's `.mpak` region so it streams with the cell ([io-streaming](../assets/io-streaming.md)).
- **Tile cache (`.mnavc`)**: compressed layered heightfield per tile (for obstacle carving), cooked
  only for tiles in cells flagged `dynamic_nav` (city, destructible zones).
- **Lane graph chunk (`.mlane`)**: per cell; lanes (polyline in cell-local f32, width, speed, type,
  flags), connectors, junctions, signal slots, parking spots, cross-cell boundary stubs keyed by stable `LaneId`.
- **Hierarchy summary (`.mnavh`)**: world-wide level-2 cluster graph, loaded at boot (≈ 25 MB flagship).
- **Agent profile asset** (RON): `AgentProfileAsset { name, radius_m, height_m, max_step_m, max_slope_deg, voxel_size_m, areas_allowed }`.
- **Area table asset** (RON): area name → `AreaId`, default cost, debug colour, physics material mapping
  (e.g. `PhysicsMaterial` "asphalt" + volume tag "road" → `Road`).
- **Nav modifier volumes**: ECS components on placed entities (`NavAreaVolume`, `NavExclusionVolume`,
  `NavLinkComponent`) serialised with the level data, reflected so the editor and agents can place them.
- **Network**: nav data is never replicated. Server and client cook identical tiles; clients run nav
  only for local cosmetics (pedestrians in single-player, predicted bots are not supported). Clients
  rebuild tiles from the same physics `GeometryChanged` events, raised when the replicated
  `DestructionLog` is applied, so client tiles converge.
- **CVars owned**: `nav.tile_size_m` (32), `nav.voxel_size_m` (0.15), `nav.query_budget_ms` (0.8),
  `nav.slice_max_nodes` (512), `nav.flowfield_min_agents` (32), `nav.flowfield_nodes_per_tick` (2048),
  `nav.flowfield_max_cost_m` (300), `nav.crowd_lod_distances` ([40,120,300]),
  `nav.orca_max_neighbours` (10), `nav.rebuild_budget_ms` (2.0 per tick), `nav.runtime_partition`
  (`monotone`), `nav.debug_draw` (bitmask).

## Integration points

| Module | Navigation consumes | Navigation provides |
|---|---|---|
| [physics](../simulation/physics.md) | Collider geometry export (triangles by AABB and layer mask) for voxelisation; `GeometryChanged` events for tile rebuild; `SceneQuery::raycast` for link validation and ledge checks; `PhysicsMaterial` for area mapping | — |
| [world-partition](../world/world-partition.md) | `CellId`, `CellState` transitions (load/activate/deactivate), `StreamingSource` positions for rebuild priority, `OriginShift` (no-op: nav stores `WorldPos`), `DataLayer` (mission-specific nav overrides) | `CellPayloadKind` impl for nav tiles and lane chunks |
| [asset-pipeline](../assets/asset-pipeline.md) | `Processor` trait, `CookTarget`, `DerivedDataCache` | `NavTileProcessor`, `LaneGraphProcessor`, `NavVolumeProcessor` |
| [io-streaming](../assets/io-streaming.md) | `StreamHandle<T>`, `IoPriority` (tiles near agents get `Near`) | — |
| [terrain-foliage](../world/terrain-foliage.md) | `SplineRoad` and `HeightfieldTile` via cooked asset data (no crate dependency) | — |
| [procedural-generation](../world/procedural-generation.md) | `CityLayout` lanes, sidewalks, entrances via cooked asset data | — |
| [environment](../rendering/environment.md) | `WaterBody` polygons via cooked asset data (no crate dependency; server builds exclude rendering) | — |
| [behavior](behavior.md) | — | `PathRequests`, `PathQuery`, `PathResult`, `NavMesh` spatial queries (`boundary_edges` for the cover cook, `nearest_poly` and `find_path` for position-query candidate snapping and path cost, cover point reachability, random points), `MoveTarget`, `Crowd`; `LaneGraph::route` and `lane_follow_target` for the driver task (its `LaneCost` carries the vehicle footprint) |
| [population](population.md) | Signal states via `LaneGraph::set_signal_state`; congestion cost feedback | `LaneGraph`, sidewalk graph, `Crowd` LOD hooks, spawn-point queries (random reachable points by area), per-cell spawn capacity export (sidewalk area and lane length per 32 m tile) |
| [vehicles](../simulation/vehicles.md) | — (no `VehicleCapabilities`: the caller's `LaneCost` carries the footprint) | No crate edge (VEH-D7). Behaviour's driver task turns `lane_follow_target` into a `Drive` request that gameplay converts into `VehicleInput`; population turns `LaneRoute`s into `KinematicPath`s for Minimal-tier traffic |
| [gameplay-framework](../gameplay/gameplay-framework.md) | `CharacterMovement` reads `Crowd::desired_velocity`; link traversal completion events | `NavLink` traversal requests (kind, anim tag) |
| [animation](../simulation/animation.md) | — | No crate edge: steering reaches motion matching through gameplay's movement model |
| [kernel](../core/runtime-kernel.md), [ecs](../core/ecs.md) | `JobSystem`, `Scope`, `TaskPriority`, `Tick` schedule, `Commands`, `Events<T>` | Systems in `NavSet::{Dispatch, Crowd, Rebuild}` |
| [diagnostics](../core/diagnostics.md) | `DebugDraw`, `Metrics`, `BudgetMonitor` | `euc.nav.*` spans and metrics |
| world-editor (studio) | — | Nav build/preview tools, modifier volumes, lane graph editing via agent surface |
| [verification](../ai-tooling/verification.md) | — | Reachability queries and stuck-spot data for its bots and gates |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `nav.*` commands |

**Interface requests**

- None open. Physics provides the collider geometry export and `GeometryChanged`; math provides `DAabb`.

## Performance budgets

Measured on the console-baseline machine (README §2.1). Benchmarks live in `euc_nav/benches` and
run as perf gates. Navigation's worker-time budget is ≤ 0.8 ms (queries) + ≤ 0.6 ms (crowd) at the P7 living-city
load (2,000 active pedestrians, 800 vehicles). On the critical path, game AI together has 0.85 ms
(README §2.3).
The same limits apply at the P5 load (1,000 pedestrians, 400 vehicles, [roadmap P5](../../archive/roadmap/phase-5-open-city.md))
with the v2 implementation; v3 doubles the count inside the same budget. The P5 gate runs
`bench_crowd_1000` against these same crowd limits.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Path query, 200 m, dense city, `Human` | ≤ 40 µs | 100 µs | `bench_path_city_200m` (1k random pairs) |
| Path query, 5 km cross-map (hierarchical, first segment ready) | ≤ 150 µs | 400 µs | `bench_path_long` |
| Path throughput, 14 workers | ≥ 50k queries/s | 25k/s | `bench_path_throughput` |
| Per-tick nav query wall time on critical path | ≤ 0.8 ms | 1.2 ms | `euc.nav.dispatch` span, city soak |
| Crowd update, 2,000 agents mixed LOD, 14 workers | ≤ 0.6 ms | 1.0 ms | `bench_crowd_2000` |
| ORCA per agent (10 neighbours) | ≤ 1.5 µs | 3 µs | `bench_orca_single` |
| Nearest lane, 14,784 lanes | ≤ 0.01 ms | 0.02 ms | `bench_nearest_lane` |
| Lane route of 800 m, 14,784 lanes, a kept planner | ≤ 0.20 ms | 0.30 ms | `bench_lane_route` |
| Obstacle carve, one tile | ≤ 1 ms (1 worker) | 2 ms | `bench_tilecache_carve` (two tiles in about 0.67 ms on the CI machine) |
| Full tile rebuild, dense city tile | ≤ 6 ms (1 worker, background) | 12 ms | `bench_tile_rebuild` |
| Building collapse (≈ 20 tiles) to nav repaired | ≤ 150 ms | 400 ms | destruction integration test |
| Cook one city cell, `Human` + `Vehicle` profiles | ≤ 1.5 s (1 core) | 4 s | `bench_cook_cell` |
| Tile stream-in to usable (after IO) | ≤ 0.3 ms | 1 ms | `euc.nav.add_tile` span |
| Resident nav memory, flagship client | ≤ 320 MB | 400 MB | `NavMemory::read`: the `"nav"` kind's bytes in `WorldPartition::memory_report` plus `MemTag::WorldNav`'s reserved bytes; `measure_nav_cpu_memory` (NAV-20) |
| Server nav memory, P6 session map | ≤ 600 MB (all tiles resident) | 800 MB | server soak |
| Allocations on query/crowd hot path | 0 | 0 | allocation-counting test harness |

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| Recast & Detour (C++, zlib) via `recastnavigation-sys`-style bindings | 1.6.x; verify current version at implementation time | 1 | P2–P4 navmesh generation, tile cache, Detour queries and crowd as a known-good baseline behind `euc_nav` | C++ FFI (no `unsafe` allowed in `euc_nav`, so bindings live in a quarantined `euc_nav_recast_sys` wrapper, which needs a human-approved exception); `f32` world coordinates; global `dtNavMesh` locking model; crowd capped around a few hundred agents per instance; no hierarchical planning | Use only to bootstrap and as a reference oracle in tests. Port the pipeline to Rust in `euc_nav_build` by the P4 → P5 gate (v2), keeping Recast's algorithms but with `WorldPos` tile origins, deterministic job-parallel builds and lock-free tile swaps. Why: we need `f64` worlds, `forbid(unsafe_code)`, and 2,000-agent crowds |
| `oxidized_navigation` | latest stable; verify | 0 (evaluation) | Pure-Rust Recast-style tiled generation; useful for early P2 prototypes on the wrapped ECS | Tied to its host engine's ECS types; fewer features (no tile cache, limited links) | Read for pure-Rust structure; do not depend on it past P2 |
| `rvo2` (C++ reference, Apache-2.0) / Rust ports such as `dodgy` | latest stable; verify | 1 | ORCA local avoidance reference and bootstrap | Ports vary in quality; no LOD, no SoA layout, kd-tree rebuild cost at 2k agents | Implement ORCA in-house on SoA crowd data with a uniform hash grid by P5 (v2); keep the reference for golden comparisons. Why: crowd budget needs SIMD and LOD |
| `pathfinding` | latest stable | 0 | Generic A*/Dijkstra for lane graph and SVO prototypes | Allocates per call; no slicing or budgets | Replace with in-house sliced A* using pooled open lists in P3; keep for test oracles |
| `spade` (constrained Delaunay) | latest stable | 0 | Triangulation helpers in contour-to-poly step and for water surface polys | General-purpose, not tuned | Keep unless profiling shows it on the cook critical path |
| `geo` | latest stable | 0 | Polyline/polygon utilities for lane graph and sidewalk building at cook time | Cook-time only, `f64` generic, fine | Keep (cook-time only) |
| `rstar` | latest stable | 0 | R-tree for cook-time spatial indexing of lane segments and POIs | Not used at runtime (runtime uses per-tile BV-trees) | Keep (cook-time only) |
| Lazy Theta* / SVO papers | — | Reference | Flight nav design (Nash et al.; Daniel Brewer "3D Flight Navigation Using Sparse Voxel Octrees", Game AI Pro 3) | No suitable crate | In-house from P5 |

No open-source crate offers hierarchical, streaming, `f64`-origin navmeshes with lane graphs at
our scale; that core is in-house from v2. All listed licences are permissive (zlib, Apache-2.0,
MIT). The Recast FFI wrapper is the only `unsafe` and must be removed by the P4 → P5 gate (v2).

## Everything needed to be fully operational

- **Physics integration**: the collider geometry export, `GeometryChanged` events, and `SceneQuery`
  for link validation.
- **Asset pipeline processors** registered and producing deterministic `.mnav`, `.mlane`, `.mnavh`
  artifacts with derived-data cache hits across machines.
- **World-partition hooks**: tiles load/unload with cell state; level-2 hierarchy resident at boot.
- **Gameplay hooks**: `CharacterMovement` consumes `Crowd::desired_velocity`; link traversal
  (vault, ladder, door) implemented in [gameplay-framework](../gameplay/gameplay-framework.md) with
  animation tags from [animation](../simulation/animation.md).
- **Editor tooling** (in world-editor (studio), via the agent surface):
  - Nav build panel: build selected cells/profiles, progress, errors, build-time stats.
  - Viewport overlays: navmesh by area colour, tiles, links, connected components, lane graph with
    signal slots, query heatmap, crowd ORCA debug for a selected agent.
  - Placement tools: area volumes, exclusion volumes, manual links (with auto-link suggestions).
  - "Test path" tool: click two points, show corridor, cost, query time.
  - Lane graph editor: edit junction connectors and lane types generated from road splines.
- **Content**: agent profile assets, area table, default cost presets (`Pedestrian`, `Police`,
  `Soldier`, `Fleeing`), nav test maps (§What to build item 22).
- **Verification**: reachability sweeps (every spawn point and mission objective reachable from
  player start), stuck-spot bot runs, nav-diff on every cook (tiles changed vs geometry changed).
- **Server build**: `euc_nav` compiles without rendering/audio (`server` feature); debug draw behind `client`/`tools`.
- **Docs**: rustdoc with examples for every public item; `AGENT.md` with the invariants below.

### Definition of done (v1, P3)

- [ ] Items 1–8, 11–14 (flow fields and crowd LOD come in v2), 18, 20–22 of "What to build" exist behind the API in this doc (v1 may wrap Recast/Detour).
- [ ] Cooking a cell is deterministic: two builds on different machines give identical `ContentHash`.
- [ ] Path queries run async and sliced on kernel jobs; per-tick nav budget enforced by `BudgetMonitor`.
- [ ] Obstacle carving works for doors and parked vehicles; paths repair without agents stopping.
- [ ] P3 bots navigate the P3 mission in the 16-client soak with zero stuck-spot findings in a 1-hour run.
- [ ] Agent surface commands covered by contract tests.
- [ ] All hard-limit budgets met for P3 scale (64 agents, 1 km²).

P4 (v1 ↑) adds the lane graph (item 15) for road traffic.
v2 (P5) adds: flying agents over an SVO, in-house Rust generation and queries (no FFI), hierarchical pathfinding, sidewalk
graph, crowd LOD and flow fields at the P5 load (1,000 pedestrians, 400 vehicles), runtime rebuild for
destruction, all target budgets at P5 load.
v3 (P7) adds: streamed flight volumes and water nav, server-sharded nav (tiles owned per shard, handoff of
in-flight queries), learned congestion costs, crowd budgets at the P7 load (2,000 pedestrians,
800 vehicles) in the same CPU budget, 200 km² flagship soak.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Voxeliser span filters, region/contour/poly steps, `PolyRef` generation checks, funnel algorithm, ORCA LP solver, lane connector routing | 100% of listed behaviours; line coverage ≥ 85% for `euc_nav_build` and query modules |
| Property (`proptest`) | Random walkable heightfields: every returned path is (a) on mesh, (b) connected poly-to-poly, (c) cost ≥ straight-line × min multiplier, (d) never crosses excluded areas | 10k cases per CI run, 1M nightly; zero violations |
| Property | Path optimality: polygon A* cost vs Dijkstra oracle on small meshes; hierarchical cost vs flat A* | Flat A* exact; hierarchical ≤ 1.10× optimal on 99% of pairs, ≤ 1.25× worst case |
| Oracle | v2 Rust generator vs Recast reference on the nav test maps | Walkable area within 1%; same connected components; reachability matrix identical |
| Determinism | Cook every test map twice, different worker counts | Identical `ContentHash` per tile |
| Determinism | 10k-tick crowd + query soak in deterministic mode, 1/4/14 workers | Bit-identical agent positions per tick |
| Golden | Debug-draw images of nav test maps; lane graph JSON for the test city block | Match approved goldens; diffs need human approval |
| Integration | Destruction arena: collapse a building mid-crowd | All affected corridors repaired ≤ 400 ms; zero agents inside collapsed geometry after 1 s |
| Integration | Streaming: drive a source at 300 km/h across a 16 km² map with 200 pathing agents | Zero `TileUnloaded` failures for agents within 300 m of a source; no tick over budget |
| Bot soak | [verification](../ai-tooling/verification.md) explorer bots on every shipped map | Zero stuck spots > 5 s; every authored objective reachable |
| Perf | Bench suite in Performance budgets | Hard limits block merge; > 5% regression vs baseline blocks unless approved |
| Fuzz | `cargo fuzz` on `.mnav`/`.mlane` deserialisation and tile add/remove sequences | 1 CPU-hour nightly, zero crashes |
| Memory | Flagship soak 1 hour | Resident nav memory ≤ 320 MB; no growth > 1% after warm-up |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton**: `euc_nav` and `euc_nav_build` crates with the types above as stubs; compile-only. Context: this doc's API sketch, ECS and math API sections.
2. **v1 wrapper**: Recast/Detour behind `euc_nav` in the quarantined sys crate; tile cook processor; nearest-poly and path queries. Gate: unit tests; path queries on the nav test maps (item 22).
3. **Async query scheduler**: per-thread request queues, priorities, slicing, budget. Context: kernel `JobSystem`/`Scope`, ECS `Commands` pattern. Gate: budget test with 5k queued queries; determinism test.
4. **Crowd v1**: corridor follow plus ORCA (reference port). Gate: `bench_crowd_1000` tracked (hard limit enforced from v2 at P5 load, `bench_crowd_2000` from v3); no-overlap property test (agents never interpenetrate by > 5% radius).
5. **Off-mesh links and gates**: auto link pass, door/elevator gating, traversal events. Gate: P3 bots use the mantles and ladders.
6. **Rust generator v2** split per stage (voxelise; filter/erode; regions; contours; polys; detail; BV-tree), one agent each, with the Recast oracle test as gate per stage.
7. **Tile cache and runtime rebuild**: carve, dirty-region batching, atomic swaps, corridor repair. Gate: destruction integration test.
8. **Hierarchical pathfinding**: level-1 and level-2 cluster graphs, incremental updates, lazy refinement. Gate: hierarchical optimality property test and long-path budget.
9. **Lane and sidewalk graphs**: cook processors from road splines and city layouts; routing; pure-pursuit helper. Context: terrain-foliage `SplineRoad`, procgen `CityLayout` formats. Gate: lane graph golden; P4 road traffic runs with zero lane departures.
10. **Crowd LOD and flow fields**. Gate: P5 city soak budgets.
11. **Flight SVO** (P5, NAV-26). Gate: route quality against an any-angle reference; no flyer in a solid. **Streamed flight volumes and water nav** (P6–P7).
12. **Agent surface and editor panels** (editor work is a separate task in `euc_editor_world`).

### Context to give agents

- This doc; physics collider/heightfield API; world-partition `CellId`/`CellState` docs; kernel job
  API; the Recast oracle harness; nav test maps and bench baselines.
- For generator stages: the "Navmesh generation" subsection verbatim plus the stage's input/output structs.

### Invariants to put in every prompt

1. Public APIs take and return `WorldPos`; tile-local `f32` never leaks outside the crate.
2. No path query or crowd update blocks the tick; work beyond the budget rolls to the next tick.
3. Tile swaps happen only at the `PostTick` sync point; readers never see a half-built tile.
4. Stale `PolyRef`s fail with `NavError::StalePoly`; they never index into a reused slot.
5. Cooking is deterministic: sorted inputs, no hash-map iteration order, no cross-thread float reductions.
6. Zero allocation on query and crowd hot paths (pools and frame arenas only).
7. Navigation never decides goals or traffic rules; it answers queries and steers.
8. No `unsafe` in `euc_nav` or `euc_nav_build`; FFI only in the quarantined sys crate until removed.

### Known traps for agents

- Generating navmesh from render meshes instead of collision geometry (paths through glass, foliage blocking).
- Using `f32` world coordinates "temporarily" in queries; breaks beyond ~8 km from origin.
- Making the heuristic inadmissible by forgetting preferred-area multipliers < 1.0.
- Fixing a stuck-bot finding by adding a manual link at that spot instead of fixing the generator parameter; reviewers check link diffs.
- Rebuilding whole cells on any destruction event instead of affected tiles.
- Tuning ORCA to pass the no-overlap test by shrinking radii.

### Human review required

- Changes to agent profile defaults, area cost defaults, budget relaxations, the FFI sys crate,
  determinism rules, and the cooked format version.

## Agent surface

Registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under `nav.`. World commands take a
`world` argument when they read or change a world. Mutating commands need `world.write`;
`nav.build_cells` needs `asset.write` and `nav.capture_overlay` needs `capture`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `nav.list_profiles` | — | `[{name, layer, radius_m, height_m, max_step_m, max_slope_deg}]` | None |
| `nav.tile_info` | `{world, cell, layer?}` | `[{key, poly_count, content_hash, loaded, dynamic}]` | None |
| `nav.build_cells` | `{cells: [CellId], profiles?: [name], force?: bool}` | `{job_id}`; progress via `nav.build_status` | Cooks tiles into the derived-data cache |
| `nav.build_status` | `{job_id}` | `{done, tiles_built, errors: [{key, reason}], ms}` | None |
| `nav.find_path` | `{world, profile, start: WorldPos, goal: PathGoal, filter_preset?}` | `{status, waypoints: [{pos, link_kind?}], cost, query_us}` | None (synchronous, tools only) |
| `nav.reachability` | `{world, profile, from: WorldPos, targets: [WorldPos]}` | `[{target, reachable, cost?}]` | None |
| `nav.nearest_point` | `{world, profile, pos, extents}` | `{poly, pos}` or null | None |
| `nav.random_points` | `{world, profile, center, radius_m, count, seed}` | `[WorldPos]` | None |
| `nav.list_links` | `{world, bounds, kinds?}` | `[{id, kind, start, end, gate?, valid}]` | None |
| `nav.validate` | `{world, cells?}` | `[{kind: "disconnected_island" \| "broken_link" \| "unreachable_spawn" \| "thin_corridor", where, detail}]` | None |
| `nav.add_obstacle` | `{world, shape, pos, duration_s?}` | `{obstacle_id}` | Carves tiles |
| `nav.agent_debug` | `{world, entity}` | `{corridor, lod, desired_velocity, neighbours, last_query}` | None |
| `nav.stats` | `{world, ticks: n}` | `{queries, mean_us, p99_us, rolled_over, flowfields, rebuilds, budget_ms_used}` | None |
| `nav.lane_route` | `{world, from: WorldPos, to: WorldPos, kinds?}` | `{lanes: [LaneId], length_m, eta_s}` | None |
| `nav.capture_overlay` | `{world, camera, layers: [name]}` | `{image_ref}` (via renderer capture) | Renders offscreen |

Invariants exposed via `surface.invariants {namespace: "nav"}`: the eight invariants from "Implementing with AI".

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P3–P4 | Wrapped Recast/Detour; tiled cook processor; async sliced queries; Detour-style crowd; links and doors; agent surface; lane graph (P4) | P5 needs sidewalks, crowds and runtime tile rebuild; FFI `unsafe` exception expires at the P4 → P5 gate; crowd budget missed above 300 agents |
| v2 | P5–P6 | In-house Rust generator and query engine; tile cache and destruction rebuild; HPA* hierarchy; sidewalk graph; SoA ORCA with LOD; flow fields; flight SVO and flyers | P7 needs streamed flight, water nav and sharded worlds |
| v3 | P7 | Streamed flight volumes, water nav, server-mesh-aware nav (tiles and in-flight queries hand off with `ShardHandoff`), learned congestion costs from population telemetry, GPU-accelerated voxelisation for cook farm | — (10-year target) |

10-year notes: agents will generate and modify city geometry continuously, so nav must be a
fast, fully automatic derived artifact with machine-readable validation (`nav.validate`) rather
than something humans hand-tune. Expect learned components (e.g. traversal-cost models from
playtest data) to plug in as cost terms behind `QueryFilter`, never replacing exact geometry.

## Risks and open questions

- **FFI exception in v1.** `euc_nav` is not in the README's `unsafe` allow-list. Mitigation: quarantine
  bindings in `euc_nav_recast_sys` with a time-boxed human-approved exception, or skip v1 FFI and
  start from the Rust generator if the exception is refused (adds work to P2–P3).
- **Runtime rebuild storms** during large explosions (dozens of tiles per second). Mitigation:
  carve-first, rebuild-later; distance-prioritised queue; cap 2 ms/tick; agents keep old corridors.
- **Hierarchy staleness** after rebuilds causing suboptimal long routes. Mitigation: incremental
  cluster re-cost on tile swap; hierarchical optimality gate.
- **Client/server nav divergence** if cooks differ. Mitigation: `ContentHash` of nav artifacts in the
  build manifest; server rejects clients with mismatched hashes in dev builds.
- **Lane graph quality from procedural cities** (bad junctions). Mitigation: lane validation rules
  in `nav.validate`; procgen golden city blocks.
- **Open question**: should flow fields be shared with [population](population.md) for evacuation
  and riot scenarios as a first-class query type? Current lean: yes, exposed as `PathGoal`-independent
  `FlowFieldQuery` in v2.
- **Proposed: none.** Traffic signal logic stays in population; no new module needed.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| NAV-D1 | Tiled navmesh (32 m tiles inside 128 m cells), one layer per agent profile | Small rebuild unit; streams with world partition; per-profile clearance correctness | Single-profile mesh with radius at query time (wrong clearance); per-cell tiles (rebuilds too slow) |
| NAV-D2 | Tile-local `f32` geometry with `WorldPos` origins | Precision anywhere in 100 km worlds without `f64` inner loops | Global `f32` (breaks beyond ~8 km); full `f64` (2× memory, slower) |
| NAV-D3 | Three-level hierarchy (cell, tile, poly) with lazy refinement | Cross-map routes in < 400 µs; works with unloaded cells | Flat A* (too slow at scale); precomputed all-pairs (memory, invalid after destruction) |
| NAV-D4 | Async sliced queries with a per-tick budget and priority classes | Tick never stalls; combat paths first | Synchronous queries (hitches); unbounded background threads (violates kernel rule) |
| NAV-D5 | ORCA with crowd LOD | Proven collision-free avoidance; LOD keeps 2,000 agents in 0.6 ms | Pure steering behaviours (jitter, overlaps); full ORCA for all (too costly) |
| NAV-D6 | Tile cache carve for obstacles, full rebuild for geometry | Fast doors and parked cars; correct collapses | Always full rebuild (slow); always carve (cannot handle new floors/craters) |
| NAV-D7 | Lane graph lives in navigation; signal logic lives in population | One owner of routable topology; rules stay with the simulation that tunes them | Traffic graph in population (duplicate routing code) |
| NAV-D8 | Nav data is cooked identically on server and client and never replicated | Zero bandwidth; deterministic | Replicating nav changes (bandwidth, complexity) |
| NAV-D9 | Bootstrap on Recast/Detour, port to Rust by the P4 → P5 gate | Fast, proven start; oracle for the port | Rust-first (slower P2–P3); keep C++ forever (`unsafe`, `f32`, crowd limits) |
| NAV-D10 | A search of lanes can go on in a later tick, and gives the route that a whole one gives | One long route may not take a tick's budget | Tables for a better bound; a search from both ends |
