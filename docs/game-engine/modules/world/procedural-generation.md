# Procedural generation (`euc_procgen`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-11-16 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | world |
| Layer | L3 World and systems |
| Crate(s) | `euc_procgen` (graph runtime and node library), `euc_procgen_nodes_offline` (heavy cook-only nodes: erosion, city layout, feature `tools`), `euc_procgen_bake` (the bake, provenance and overrides; tools and the cook farm only) |
| Depends on | [core/*](../core/ecs.md), [assets/*](../assets/asset-pipeline.md), [world-partition](world-partition.md), [terrain-foliage](terrain-foliage.md), [rhi](../rendering/rhi.md) (GPU nodes, `tools` builds only) |
| Used by | world-editor (studio), graph-tools (studio) (graph model), game plugins (runtime generators and extra nodes). Cooked outputs (no crate edge) feed [population](../game-ai/population.md), [navigation](../game-ai/navigation.md) and [world-partition](world-partition.md) |
| Phase first needed | P4 (v1: terrain, biomes, scatter, roads), v2 by P5 (cities, buildings, interiors), v3 by P7 |
| Status | Design |

## Implementation status

**Done.** Below v1. `euc_procgen` (PROC-01, done) has the graph asset: `ProcGraph` with nodes, edges,
exposed parameters and editor layout, saved as `.procgraph.ron`, with structure checks on load, a
BLAKE3 content hash that ignores layout and listing order, and a hand-written `Reflect`. It has the
node contract (`ProcNode`, `NodeDesc`, `NodeRegistry`), parameters as a closed set of kinds
(`Params`, `ParamValue`), `GenContext` with a stream per (seed, node, tile) and a position-keyed
`HashRng` per node, and the sample lattice (`GridRect`, `TileKey`) regions and tiles are measured in.
`euc_procgen_nodes_offline` holds the cook-only nodes (below).

The compiler (PROC-02, done) checks a graph against the registry: node types exist, edges join an
output to an input of the same type, each input has one source, required inputs are connected, there
is no cycle, parameters are declared, of the right kind and in range, and a graph that may run in a
game holds only nodes that may. `compile` returns the first error and `diagnose` all of them. A
`CompiledGraph` lists the nodes sources first (ties by stable id), with resolved parameters, each
node's halo in samples, a key per node (a hash of its type, id, parameters and the keys it reads)
and `margins`, the halo propagation that says how far beyond a requested region each node must
produce. Compiling a 500-node graph takes about 2.5 ms.

The tiled evaluator (PROC-03, done) runs a compiled graph over a region. Each needed node's
rectangle (the region grown by its margin) is cut along the tile grid (`procgen.tile_size_m`) into
pieces that run as kernel jobs, sources first; a piece's inputs are stitched from the upstream pieces
covering it plus the node's halo; a `Global` node runs once. Results are memoised in an in-memory
`ProcCache` keyed by node key, seed, resolution, mode, tile and rectangle, with an optional byte
limit. `Field` is the height field and mask type. The gate holds: a stack of toy nodes gives the
same bits for any tile size, worker count and job order, and equals plain loops over one rectangle;
adding an unrelated node changes no output. A node that panics, returns the wrong pins or reads
beyond its declared halo fails the run with the reason.

The proc DDC (PROC-04, done): `Evaluator::with_ddc` puts a `ProcDdc` over the asset
pipeline's `DerivedDataCache` behind the memory cache. Offline runs read a piece from it before
computing it and write every piece they compute, keyed by the piece's memo key (node type and
version, parameters, the keys upstream, seed, tile, rectangle, global domains); entries are the
outputs with fields split into byte planes, in 64 KiB zstd blocks. Before running, the evaluator
looks pieces up from the requested outputs upstream, so a node whose readers found all they need
in a cache is not run or loaded: a warm run reads only the requested outputs. Runtime runs never
touch the DDC, and a damaged entry is a miss. An entry whose stated length its blocks cannot head
is refused before anything is reserved, and its raw bytes grow a block at a time (TERR-30,
done). Procgen has no shared-cache switch of its own: the shared tier follows
`ddc.shared_url` and `ddc.shared_write` (PROC-25, done).

The node library's first batch (PROC-05, done) is in `euc_procgen::nodes`: `terrain.noise@1` and
`mask.noise@1` (fBm, ridged and billow over perlin, simplex or value noise, with domain warp),
constants, the remap family (`terrain.remap@1`, `mask.remap@1`, `mask.from_height@1`,
`terrain.from_mask@1`), `terrain.blend@1` and `mask.blend@1`, `terrain.terrace@1`, `mask.slope@1`,
`mask.curvature@1` and `mask.distance@1` (exact Euclidean distance). `euc_procgen::gate::check_tiling`
is the tiled-equals-whole check as a function; one test runs it over every built-in node.

Erosion (PROC-06, done) is in `euc_procgen_nodes_offline`, offline only: `terrain.erode_thermal@1`
(material slides until no slope exceeds the talus angle) and `terrain.erode_hydraulic@1` (the
virtual pipe model: rain, flow, erosion and deposition toward a capacity set by discharge and tilt,
with outputs for the eroded height, where sediment settled, where water moved, and the soil still
suspended). Both are fixed-iteration stencils in plain arithmetic, so they are bit-exact, conserve
material, have an exact halo (1 and 3 samples per iteration) and pass the tiling gate. They are the
CPU reference; there is no GPU version yet.

Hydrology and biomes (PROC-07, done). `terrain.hydrology@1` (offline crate, a `Global` node) runs a
priority flood over the whole requested region: hollows fill to their spill point (`lakes`,
`surface`), every cell drains to a receiver, catchment areas accumulate (`flow`), and cells past a
catchment threshold become rivers whose width and cut depth grow downstream (`rivers`, carved
`height`). Its result depends on the region asked for, whose edge is where water leaves. In
`euc_procgen::nodes::climate`: `climate.temperature@1` (altitude lapse and latitude),
`climate.moisture@1` (nearby water, rain, altitude), `biome.classify@1` (first matching row of a
temperature and moisture table, by default Whittaker's diagram in ten biomes, then rock and water)
and `biome.weight@1` (one biome as a mask).

Scatter (PROC-08, done). `PointSet` and `PlacementSet` hold elements at world positions in one
canonical order with a stable `OutputElementId` each; the evaluator stitches them across pieces.
`scatter.poisson@1` gives points no closer than a spacing, thinned by a density mask, an exclude
mask and another point set, with a hashed rotation, scale and variant; `scatter.filter@1` keeps
points a mask allows, `scatter.exclude@1` drops points near another set's, `scatter.merge@1` joins
two sets and `scatter.place@1` turns points into named placements on the ground. The scatter is
laid out on the node's own lattice in world metres, so it is the same for any tile size and lattice
resolution. Scatter distances are written as products, not `powi` (PROC-19, done). Alignment
and clusters (PROC-18, done): `scatter.place@1`'s `align_to_normal` leans a placement's new
`up` axis from upright toward the ground's normal (the slope of the four samples its height is
read from); `scatter.poisson@1`'s `cluster_min`, `cluster_max`, `cluster_radius_m` and
`cluster_keep_parent` give each kept point children spread over a disc around it, kept off the
exclude mask and the avoid set, with ids from the parent's lattice cell and the child's index, the
same for any tiling. The proc DDC's entry format carries the up axis (`PROC_DDC_VERSION` 2).

Highways (PROC-09, done). `SplineSet` holds generated splines (`GenSpline`: control
points with width and bank, a class matching terrain's spline kinds, a tag, lanes and speed),
whole and in id order; any node reading them sees every spline that reaches its piece, uncut.
`road.highway@3` (offline crate, global) joins anchor points by a minimum spanning tree, routes
each link by A* over a `step_m` lattice costed by grade and an avoid mask, simplifies, resamples
and relaxes the route to a minimum turning radius, and sets heights to a balanced cut-and-fill
profile no steeper than `max_grade`. Each anchor has one height, which every highway ending at
it ends at exactly, so highways that share a town meet there in a junction: the anchor's ground
height wherever every link can climb between its towns' ground within the grade, otherwise
evened out along the tree just enough that each can; each profile is pinned through its two
anchors within the grade (PROC-24, done). No stretch of a highway crosses ground where the
avoid mask is 1, the stretches to the anchors included: a route leaves an anchor from the
nearest routing cell a clear straight stretch reaches (ties by row, then column), the blocker
reads a stretch wherever it crosses a sample row or column so a wall one sample thick is seen,
and an anchor on blocked ground, or with no such cell within two steps, is refused with
`ProcError::Anchor` naming it (PROC-26, done; `@3`, earlier versions are no longer
registered). `points.anchors@1` places a designer's anchor list;
`mask.splines@1` draws splines into a mask with a falloff.

Generated splines into terrain roads (PROC-20, done): a bake output's `TerrainTarget::Splines`
lists road styles by tag (lane width, sidewalks, parking lanes, profile, surface and shoulder layers, falloff,
priority, the steepest superelevation), and `BakeResult::write_terrain` turns each baked spline
into an `euc_terrain::SplineRoad`: kind from class, control points one for one, lanes left to
right from `lanes_each_way` (a river has none), and a bank from the turn through each control
point and the speed (`atan(min(v²/(g·r), e))` through `det::soft`). Terrain's
`TerrainSplineWriter` (in `euc_terrain_cook`) writes them by PROC-21's rule: it assigns world ids,
keeps them in the same `bake.terrain.ron`, replaces or removes a road only while it hashes as the
writer left it, and keeps and reports one a person edited or deleted; hand splines are never
touched. A spline with no style for its tag, or one terrain cannot use, is reported and left out.
A style with `parking_width_m` (2 to 3 m; PROC-32, review) gives its roads a parking lane on both sides,
0.1 m clear of the outer car lane, where `euc_population` parks cars and lets them pull in. The
spline's width is all of the paved road and must hold them:
`2 × (lanes_each_way × lane_width_m + 0.1 + parking_width_m)`, 11.8 m for one lane of 3.5 m each way.
A road that is too narrow anywhere is written without them and reported (`SplineIssue::NoRoomToPark`).

The bake (PROC-10, done) is `euc_procgen_bake`, a tool-side crate. A `.procbake.ron` names a
graph by content path, a seed, a resolution, a region, exposed parameter values and the output
pins to write; `Baker` runs it as a Strict cook step (`euc.procgen.bake@1`) keyed on the graph
without its layout, the bake file and the override file, so an unchanged bake is one cache read
and the bytes are the same on any worker count and tile size; node results come from the proc
DDC. Element sets are written as `.procset.ron` (ids as hex, floats that read back to the bit)
and fields as `.procfield`. `bake.manifest.ron` records the graph path and content hash, seed,
resolution, region, exposed values, every node an output reads with its type, version and key,
each file's hash, the override file's hash and what the overrides did; `BakeResult::provenance`
gives an `Origin::Procedural` entry per file. Overrides (`<bake>.procoverrides.ron`) are move,
delete, replace and lock patches keyed by output pin and element id, each recording where its
element stood; every bake applies them again, and a patch whose element is gone, or whose id now
stands further than the output's `drift_m` from where it was made, is reported with the nearest
element as a suggestion and not applied. A lock keeps its element even when generation no longer
makes it.

Bake writers into terrain (PROC-21, done): a bake file's output may name a `TerrainTarget`
(`Heights`, `Layer(id)`, `Foliage { templates }`), and `BakeResult::write_terrain` writes it from the
bake's own files: a height field's samples into source tile heights and a mask, rounded onto 0 to 255,
into one layer's weights, through terrain's `TerrainSourceWriter` (the interface request below, built
in `euc_terrain_cook`), and placements into `FoliagePlacement`s, the rotation from `up` and `yaw`
through `euc_terrain::foliage_rotation`. The bake lattice must land on terrain's (a whole number of
bake samples per terrain sample; no resampling). The writer writes whole cells and replaces a tile's
heights or a layer only when its record (`bake.terrain.ron`) says the bake wrote it and it is unchanged
since, so hand sculpting and painting survive a re-bake and are reported. The crate edges run from
`euc_procgen_bake` to `euc_terrain`, `euc_terrain_cook` and `euc_world`; terrain depends on no procgen
crate.

Source inputs, field deltas and lock regions (PROC-23, done): `source.height@1` and
`source.mask@1` read an authored raster (a painted mask or a height stamp, saved as a `.procfield`)
from `GenContext::sources` by its content path, moved by an offset, grown by a scale and multiplied
by an amplitude, sampled bilinearly and exact where it lands on its own samples. The node's `hash`
parameter carries the file's BLAKE3, written by `SourceInputs::bind`; a node refuses to run unbound
or against another file, so a changed file changes the keys of exactly the nodes downstream of it.
A bake (`Baker::bake_with`) takes the files as `BakeFiles` and makes each one a declared step input
(`file:<path>`). The override file (format 2 when it uses them) holds one field delta per field
output, added after generation (a mask held to 0 to 1), and lock regions: a rectangle of an output
whose elements (by their place) or samples are held as they were, bit for bit, a generated element
elsewhere with a held id being dropped and reported. Order: generation, patches, deltas, regions; a
patch made inside a region is reported, not applied. The manifest lists every file read with its
hash. A bake with no sources or layers keeps PROC-10's step key and bytes.

The P4 reference world (PROC-11, done): `pg_valley`, engine test content in
`engine/content/world/reference/` that names nothing of any game, runs every P4 feature above end
to end. Its graph builds valley terrain from noise, erodes it, fills lakes and cuts rivers,
classifies five biomes, routes three highways between four towns around the water and scatters
trees and boulders off the roads and water; its bake (`pg_valley_1km`, 1 km² at 1 m over 8 × 8
cells of the default world grid, with a delete and a move override) writes heights, biome layers,
roads and foliage into terrain, and `euc_procgen_bake::reference` cooks that into tiles, far tiles,
junctions, road data and foliage cells, the world partition payloads that stream. Golden BLAKE3s of
every baked file and cooked stage are checked in beside it (`pg_valley_1km.golden.ron`, rewritten
with `EUC_BLESS=1` after review); a cold bake takes seconds in a debug build, so it runs in CI.

**Differs from the sketch below.** Parameters are `Params`, not a `ReflectValue`; the context carries
a lattice `GridRect` (`region`) in place of `bounds: DAabb`, names the node being run (`rng()` takes
no argument), and has no `layer`, `cells` or `terrain()` yet; `ProcNode` has `halo_samples` beside
`halo_m`; `Evaluator::evaluate` is synchronous with a cancel token, and `GenOutput` holds the
requested pins. Proc DDC keys name inputs by the keys of the nodes that made them, not by their
content hashes, and entries are a small binary format rather than `euc_reflect` binary (PROC-04).
Generated roads are `GenSpline`s in a `SplineSet`, not `SplineRoad` assets; the bake converts them
(PROC-09, PROC-20). Baked outputs are procgen's own `.procset.ron` and `.procfield` files; an output can also be
written into terrain's source tiles (heights, layer weights) and foliage placements (PROC-21), and
splines into terrain's `SplineRoad`s, styled by tag in the bake file (PROC-20); the override file is `<bake>.procoverrides.ron` and patches
record the place they were made, and its field deltas and held fields are `.procfield` files beside it;
authored rasters reach nodes through `GenContext::sources` and a hashed `hash` parameter, not an asset handle (PROC-23); bakes run in the ordinary cook as the asset pipeline's
`SourceGenerator` (`BakeGenerator`, not a `Processor` registry, which the pipeline does not have yet), writing only changed files, and each version is recorded as
`Origin::Procedural { graph, seed, graph_hash, node, step }`, `step` (`euc.procgen.bake@1`) in place of `engine_version` (PROC-22); the rest of the provenance is in the bake's manifest. `GlobalThenTiled` nodes are refused for now. An element's stable id is a hash of its
node and the cell of the node's lattice it came from, not `(node, tile, local index)`. Hydraulic erosion is the grid (pipe)
model, not droplets, so that its halo is exact. The build spec's PROC-01 to PROC-03 give
the reasons. City layouts (PROC-13): `CityLayout` is a pin value (`PinData::CityLayout`), not an
`Asset`, until the bake writes it (PROC-28); its districts come from the node's `districts`
parameter rather than a zoning map or a layout file (PROC-31); zoning `era` and `style` are text,
not an enum and an `AssetId`, until the style kits bind them (PROC-14); block and lot ids come from
the block's anchor half-edge and the lot's split path, and junction ids from their point, widening
the lattice-cell id rule the way highways did; there are no roundabouts or junction templates.

**Done (PROC-12).** `euc_procgen_bake`'s `tools` feature registers six `procgen_*` agent tools in
the engine server: `procgen_nodes` (node types with their pins and parameters, by category),
`procgen_graph_get` (a graph file as JSON with its content hash), `procgen_graph_validate` (every
compile error of a graph file or of graph JSON), `procgen_preview` (runs chosen output pins over
`bounds` in metres or one `tile`, synchronously and in memory, at most 1,048,576 samples, and returns
an `eval_id`), `procgen_result` (a run's piece counts and, per output, a field's min, max and mean or
an element set's count and first 64 ids and positions, with a grey PNG of a field on request) and
`procgen_explain` (an element's run, output pin, node, type, resolved parameters, upstream pins, tile
and seed). The last 8 runs are kept. Paths stay under the project root, symlinks out of it are
refused, and graphs with `source.*` nodes are refused (bake them). Underscored names like the rest of
the server; the server registers the built-in and the offline nodes.

**Built, in review (city layout, PROC-13).** `euc_procgen::geom2d` is exact planar geometry on a
millimetre lattice (coordinates within ±2^31 mm, every predicate and area in `i128`, constructions in
`f64` rounded once): points, polygons with containment and a simple check, cutting a ring by a line,
the convex hull and OBB, segment noding over a 64 m grid, and a doubly connected edge list
(`PlanarGraph`) with faces and holes. `euc_procgen::city` holds `CityLayout` (districts with
`Zoning`, the road graph and each edge's road and width, blocks, lots and junctions), its bytes,
`content_hash` and a proc DDC tag. `city.layout@1` (`euc_procgen_nodes_offline::city`, global,
cook-only) samples `Road` splines along terrain's centripetal Catmull-Rom curve, moves a road end
within half another road's width onto it, nodes the roads (a crossing whose surfaces differ by more
than `max_height_gap_m`, 1.5 m, is an `Overpass` vertex), takes the bounded faces as blocks, insets
each by half its roads' width plus `sidewalk_m`, and splits it by recursive cuts across its OBB
(long axis then short, jittered from `hash_rng` by the block and the split path) so every lot is at
least `min_lot_m2` with at least `min_frontage_m` of street front, stopping at `max_lot_m2` (a lot
no cut can split is `oversize`); the lots tile the block exactly. A block is `Park` (one lot) in a
park district, `Small` when no ground is left inside the sidewalks or it is smaller than a lot,
`Outside` in no district, `Irregular` with a road ring inside it, and `Unbuildable` with a reason
when its inset crosses itself. Junctions are dead ends, T, cross, n-way or overpass by degree.
`procgen_result` reports a layout's counts and first 64 lots, and `procgen_explain` finds a block,
lot or junction by id. Tests: `euc_procgen_nodes_offline/tests/city.rs`, 10,962 lots in 16
generated cities (grids at an angle, rings and spokes, jittered grids, industrial or park districts,
dead ends, an elevated highway, a road ring inside a block): every lot simple and inside its block,
lots tiling each block exactly, frontage, area, oversize (8, 0.07%) and zoning rules, 5 of 2,055
built blocks `Unbuildable` (0.24%); the graph's structure and Euler's formula, no crossing or
vertex inside an edge, every road point on the graph; the same layout from reversed roads, through
the evaluator on 0 and 7 workers and two tile sizes, and ids and lots unchanged by edits elsewhere;
`euc_procgen_bake/tests/city.rs`, road vertices within 0.6 mm of terrain's station polylines and
the 37 junctions matching terrain's `find_junctions` both ways. The bench `bench_city_layout` (a 2 km
city with two highways) has a median of 0.18 s in release. Ruling: `reviews/p5/proc13-ruling.md`.
Not built: tensor-field streets (PROC-27), the layout in the bake (PROC-28), a reference city
(PROC-29), straight-skeleton subdivision (PROC-30), districts and roads from authored layouts
(PROC-31), rivers and rail as block barriers, and grade-separated interchanges beyond `Overpass`
vertices.

**Still to do.** The rest of the node library (GPU erosion, rivers as splines, tensor-field streets), holes and
resampled lattices in the terrain writers, terrain writes and hot reload from the cook's bake generator, graph → output edges in the asset database, runtime generation and the agent surface's writing tools (`procgen_bake`, `procgen_graph_set_param`, `procgen_override`) and its findings and orphans: the rest of this module, as specified below.

## Purpose and scope

At GTA scale nobody hand-places 50M objects. Procedural generation is the deterministic,
graph-based content factory that produces most of the world from authored intent: macro terrain,
erosion, biomes, rivers, road networks, city blocks and lots, buildings from shape grammars,
interiors from constraint solvers, and prop dressing. Artists and agents author **graphs** and
**rules**; the generator turns them into terrain tiles, splines, placements and meshes that
world partition streams like hand-made content. The same graphs run offline (bake to assets) and
at runtime (on-demand interiors, infinite detail far from authored areas). No node runs a model
(README D13): files a harness makes are imported by the asset pipeline and enter graphs as
ordinary asset inputs, such as kit pieces and style sets. Placeholders for a missing or rejected
file are asset-database's built-in fallbacks; this module keeps procedural nodes only.

**In scope**

- Graph runtime: typed node graphs (`ProcGraph`) with lazy, cached, parallel evaluation over spatial domains.
- Determinism: same graph + same seed + same inputs → bit-identical output, per region, independent of evaluation order and machine count.
- Node library: heightfield (noise, erosion, terracing), masks, biomes, scatter, splines/road networks, rivers, city layout, lot subdivision, building shape grammars, interior layout (WFC and constraint-based), prop dressing, mesh ops, validation.
- Offline bake: graph outputs written as source assets (terrain tiles, splines, placements, meshes) with provenance, then cooked by the asset pipeline.
- Runtime generation: bounded, budgeted generation of interiors and far-detail on demand, as a world-partition payload.
- Rule validation: constraints (slope for buildings, road grades, door reachability, budgets) checked on output with actionable reports.
- Hand-authored overrides: locks and edits on generated output that survive re-generation.
- Node extension: the `ProcNode` trait and registry through which game plugins and tools add nodes. No node calls a model.

**Out of scope (owned elsewhere)**

- Built-in placeholder assets (box and plane mesh, flat colour texture, silent clip, placeholder bark) for missing or rejected assets, from P1/P2: [asset-database](../assets/asset-database.md).
- Model calls: none in the engine (README D13). A harness makes files; [asset-pipeline](../assets/asset-pipeline.md) imports them with `Origin::Generated`, and [asset-database](../assets/asset-database.md) `ValidationRule`s check them.
- The graph editing UI and the `GraphModel` adapter over `ProcGraph`: graph-tools (studio) (L6; we provide the graph, node schemas and preview evaluation).
- Terrain data model, cooking and rendering: [terrain-foliage](terrain-foliage.md); we write into its source tiles, splines and scatter rules.
- Cell streaming: [world-partition](world-partition.md).
- NPC schedules and traffic behaviour on generated districts: [population](../game-ai/population.md) (reads our district metadata).
- Nav-mesh building: [navigation](../game-ai/navigation.md) (builds from cooked geometry and lane metadata we emit through terrain splines).

## What to build

1. **Graph model**: `ProcGraph` asset with typed nodes, pins and edges; pin types include `Heightfield`, `Mask`, `PointSet`, `SplineSet`, `Polygons`, `Mesh`, `Placements`, `CityLayout`, `Scalar`, `Seed`; graphs nest as subgraphs with exposed parameters.
2. **Evaluator**: pull-based lazy evaluation over a requested domain (bounds + resolution); each node declares its **halo** (extra input margin needed), so tiles can be generated independently and stitched seamlessly.
3. **Tiled scheduler**: splits a domain into tiles (default 512 m), schedules node×tile jobs on the kernel with dependency tracking; memoises results by `(node hash, tile, seed, input hashes)` in a local + shared derived-data cache.
4. **Seed model**: `GenContext` carries a root seed; every node derives its stream from `(root seed, node stable id, tile id)` via `Rng` stream splitting, so adding a node never changes another node's randomness.
5. **Heightfield nodes**: fBm/ridged/domain-warped noise, terracing, stamping (heightmap brushes), hydraulic erosion (GPU particle-based plus grid-based thermal erosion), river carving, flatten-to-spline.
6. **Biome and mask nodes**: climate model (altitude, moisture from rivers/coast, temperature), Whittaker-style biome classification, slope/curvature/flow masks, distance fields.
7. **Scatter and dressing nodes**: Poisson-disc and density-map point generation, exclusion, alignment, clustering; outputs `ScatterRule`s for terrain or explicit `Placements`.
8. **Road network nodes**: hierarchical road generation (highways by least-cost path over terrain cost field, arterials and local streets by tensor-field streamlines), grade and curvature constraints, junction classification, output as `SplineRoad` assets with lane metadata; road centrelines can also be imported from a GeoJSON layout source, as P4 and P5 use.
9. **City layout nodes** (`CityLayout`): districts from zoning maps or the GeoJSON layout, blocks from road network faces, lot subdivision (straight-skeleton and OBB recursive split), zoning-driven lot attributes (height, density, use, era).
10. **Building grammar** (`BuildingGrammar`): CGA-style split/repeat/component-split shape grammar producing building shells with façades, roofs and modular kit-piece placements; LOD-aware (grammar emits HLOD proxies too).
11. **Interior layout nodes**: room programmes from building use, floor plan generation (constraint-based room packing, corridors), wave function collapse (overlapping and tiled variants) for kit-piece interiors, door/window consistency with façades, prop dressing per room type.
12. **Mesh ops**: boolean-free kit assembly (instancing kit pieces), extrusion, sweep, merge for HLOD, simplification via asset pipeline processors.
13. **Validation nodes and `ProcConstraint`s** (graph-level; asset-level checks stay `ValidationRule` in [asset-database](../assets/asset-database.md)): constraints such as "building footprint slope ≤ 5°", "every room reachable from an entrance", "road grade ≤ 8%", "≤ N instances per cell"; emit structured findings with positions.
14. **Bake pipeline**: writes outputs as source assets (terrain source tiles, spline assets, one-file-per-object placements, generated meshes) with an `Origin::Procedural` provenance entry (fields in Data formats); incremental: only tiles whose input hashes changed regenerate.
15. **Overrides and locks**: per-output stable IDs (derived from the node's stable id and the lattice cell the element came from) so artists can lock, move or delete outputs; overrides are stored as patches and re-applied after regeneration; orphaned overrides are reported.
16. **Runtime generation**: a `CellPayloadKind` (`"procgen"`) for on-demand interiors and far detail; runs restricted node sets (no erosion, no global road networks) within a per-tick budget, with results cached on disk for the session.
17. **Node registration**: a `NodeRegistry` that game plugins and tools extend at startup; procgen only sees the `ProcNode` trait and caches results by `(node version, inputs hash, seed)`.
18. **Graph templates**: shipped starter graphs (alpine valley, coastal city, desert town, suburb, industrial port, forest), each with documented parameters.
19. **Diagnostics**: per-node timings and cache hit rates, output counts per cell, validation finding heatmaps.
20. **Agent surface**: list graphs/nodes, evaluate a graph on a region (preview), set parameters, bake, list findings, explain a node's output provenance.

## How it works

### Pipeline from intent to streamed content

```mermaid
flowchart TB
    I[Authored intent<br/>zoning map, sketch splines,<br/>parameters, asset inputs] --> G[ProcGraph]
    G --> E[Tiled evaluator<br/>kernel jobs, halo-aware]
    C[(Proc DDC<br/>node x tile x seed x inputs)] <--> E
    N[NodeRegistry<br/>built-in + plugin nodes] --> E
    E --> V[Validation nodes<br/>ProcConstraint findings]
    V -->|pass| B[Bake: source assets<br/>tiles, splines, placements, meshes]
    V -->|fail| F[Findings to editor / agents]
    O[Overrides and locks<br/>patches by stable output id] --> B
    B --> AP[asset-pipeline cook]
    AP --> WP[world-partition cells]
    G -->|runtime subset| RT[Runtime generator<br/>procgen CellPayloadKind]
    RT --> WP
```

The canonical world pipeline for a P5+ city is a stack of graphs, each consuming the previous
one's baked outputs: **macro terrain** → **hydrology and biomes** → **road network** → **city
layout** (districts, blocks, lots) → **buildings** (grammar per lot) → **interiors** (on demand)
→ **dressing** (props, street furniture, vegetation). Each stage can be locked and hand-edited
before the next runs, which is how art direction stays in control.

### Evaluation model

A graph is a DAG of nodes; each node is a pure function `(inputs, params, GenContext) → outputs`.
Evaluation is **pull-based**: a request for output pin P over domain D walks upstream, expanding D
by each node's declared halo (e.g. erosion needs 256 m around the tile; a blur needs its radius),
and schedules node×tile jobs bottom-up. Results are memoised in the **proc DDC** keyed by
`blake3(node_type_version, params, input content hashes, seed stream, tile)`, so changing a
road-network parameter regenerates only road-dependent nodes in affected tiles.

Spatial data is always **tiled with halos**: a tile computes its interior plus halo, but only its
interior is kept. Because every node's random stream is derived from `(root seed, node id, tile)`
and halos are recomputed with the same streams, adjacent tiles agree on overlapping data and
seams vanish. Non-local nodes (road networks, city layout) run in **global mode** over the
whole domain at coarse resolution first, then tiles refine locally (two-level evaluation).

Determinism rules: nodes may not read wall-clock time, thread IDs, `HashMap` iteration order or
unordered parallel reductions; floating-point reductions use fixed tile order; GPU nodes
(erosion, noise) must have a bit-exact CPU reference used in tests and on the cook farm when GPUs
differ.

### Terrain stages

- **Macro shape**: domain-warped fBm and ridged noise, artist stamps and sketch splines (ridges,
  valleys) blended by masks, at 8 m resolution over the full world, then upsampled to 1 m tiles.
- **Erosion**: GPU particle hydraulic erosion (droplet simulation, Mei et al. 2007 / Beyer 2015
  style) at 2–4 m resolution with thermal erosion for talus slopes; tiles with 256 m halos, run on
  the cook farm. Output also includes flow accumulation and sediment masks used by biomes.
- **Hydrology**: rivers traced down flow accumulation, widened by catchment area, carved into the
  heightfield and emitted as river `SplineRoad`s (kind `River`); lakes from depression filling.
- **Biomes**: climate fields (temperature by altitude and latitude, moisture from distance to water
  and prevailing wind) classified into biomes (Whittaker diagram), which select terrain layer
  weights and `ScatterRule`s handed to [terrain-foliage](terrain-foliage.md).

### Road networks

1. **Highways**: least-cost paths (A* on a cost field: slope, water, protected masks) between
   designer-placed anchor points, smoothed into splines respecting max grade (6%) and min radius.
2. **Arterials and local streets**: tensor-field street modelling (Chen et al. 2008): a tensor
   field from coastlines, highways and designer brushes is traced into streamlines at decreasing
   spacing (arterials ~400 m, local ~80–120 m), giving organic or grid patterns per district.
3. **Clean-up**: snap near-intersections, remove short dead ends, classify junctions (T, cross,
   roundabout) and choose junction templates; validate grades against terrain.
4. **Output**: `SplineRoad` assets with lanes, speeds and surfaces. Terrain-foliage conforms the
   terrain and builds meshes; navigation builds lane graphs from the lane metadata.

### Cities, lots and buildings

- **Blocks** are faces of the planar road graph (doubly connected edge list). **Lots** come from
  recursive OBB splitting or straight-skeleton subdivision with frontage requirements (each lot
  touches a street).
- **Zoning** (designer-painted map per district: use, density, height range, era, style) gives each
  lot attributes. `CityLayout` stores districts, blocks, lots and attributes.
- **Buildings** use a **CGA-style shape grammar** (Müller et al. 2006): rules split a footprint
  volume into floors, façades into tiles, tiles into kit-piece slots (windows, doors, balconies,
  signage). Grammars are `BuildingGrammar` assets with style variants; the output is a set of
  kit-piece placements (instanced, so a city reuses ~2k kit meshes) plus a merged HLOD shell.
- **Interiors**: building use selects a room programme (e.g. apartment: 1 kitchen, 1–3 bedrooms).
  Floor plans are generated by constraint-based room packing on the floor grid (adjacency and area
  constraints solved by a small backtracking solver), then **wave function collapse** (Gumin's
  overlapping/tiled model) fills kit-piece walls, doors and props with adjacency rules. Doors and
  windows must match façade openings produced by the grammar (shared stable IDs).

### Overrides and stable IDs

Every output element has a stable ID: a hash of its node's stable id and the cell of the node's
own lattice (in world metres) it came from, plus an index within the cell. It does not depend on the
seed, the tile size or other parameters, so an element that survives an edit keeps its id; changing
the node's spacing or stable id renumbers its elements. Artists' edits (move, delete, replace, lock) are stored as
patches keyed by stable ID. After regeneration the patch set is re-applied; patches whose IDs no
longer exist are reported as **orphans** in the editor with a suggested nearest match.

### Runtime generation

Runtime generation runs a restricted, budgeted subset of graphs as a world-partition payload kind:

- **Interiors on demand**: when an interior cell is requested and its baked payload is marked
  `generate_at_runtime`, the generator runs the interior graph for that building with the
  building's seed (≤ 30 ms worker time per interior, spread over ticks), writes a session cache,
  and hands placements to world-partition activation. Same seed → same interior on every client.
- **Far detail**: optional runtime dressing in unauthored wilderness (rocks, debris) beyond
  authored content.
- Runtime graphs may not use offline-only nodes (erosion, global road networks); the graph
  compiler rejects them.

### Threading and memory

- All evaluation runs as kernel jobs (`Background` at runtime, `Normal` in tools); GPU nodes use compute
  directly through [`euc_rhi`](../rendering/rhi.md) (an L2, downward dependency) in tools builds only.
- Intermediate tile data lives in `MemTag::Procgen` arenas freed per tile batch; runtime generation
  has a fixed 256 MB pool.

## Public API sketch

Canonical names owned here: `ProcGraph`, `ProcNode`, `GenContext`, `GenOutput`,
`CityLayout`, `BuildingGrammar`. Others are local.

```rust
// ---------- Graph ----------
#[derive(Asset, Reflect)]
pub struct ProcGraph {
    pub nodes: Vec<NodeInstance>,
    pub edges: Vec<Edge>,
    pub params: Vec<ExposedParam>,     // editable in editor / by agents
    pub mode: GraphMode,               // OfflineOnly, RuntimeAllowed
    pub version: u32,
}

#[derive(Reflect, Clone)]
pub struct NodeInstance {
    pub stable_id: NodeStableId,       // survives edits, seeds the node's RNG stream
    pub node_type: NodeTypeName,       // e.g. "terrain.erode_hydraulic@3"
    pub params: ReflectValue,          // validated against the node's param schema
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub enum PinType {
    Scalar, Seed, Heightfield, Mask, PointSet, SplineSet, Polygons,
    Mesh, Placements, CityLayout, Interior, Findings,
}

// ---------- Context ----------
/// Everything a node may depend on besides its inputs. No other source of nondeterminism exists.
#[derive(Clone)]
pub struct GenContext {
    pub seed: u64,                      // root seed for the graph run
    pub bounds: DAabb,                  // world-space domain (WorldPos-based)
    pub tile: Option<TileKey>,          // None in global mode
    pub resolution_m: f32,
    pub layer: Option<DataLayerId>,     // target data layer for outputs
    pub cells: SmallVec<[CellId; 16]>,  // world-partition cells the domain covers
    pub mode: EvalMode,                 // Offline, Runtime { budget_us: u32 }
}

impl GenContext {
    /// Deterministic stream for (node, tile); never shared between nodes.
    pub fn rng(&self, node: NodeStableId) -> Rng;
    pub fn terrain(&self) -> &dyn TerrainSource;  // read-only view of terrain source or cooked tiles
}

// ---------- Nodes ----------
/// Implemented by built-in nodes and by game plugins via NodeRegistry.
pub trait ProcNode: Send + Sync + 'static {
    fn desc(&self) -> NodeDesc;                    // name@version, pins, param schema, category
    /// Extra input margin (metres) required around the requested domain.
    fn halo_m(&self, params: &ReflectValue) -> f32 { 0.0 }
    fn scope(&self) -> NodeScope { NodeScope::Tiled } // Tiled, Global, GlobalThenTiled
    fn runtime_allowed(&self) -> bool { true }
    fn evaluate(&self, ctx: &GenContext, params: &ReflectValue, inputs: &NodeInputs<'_>)
        -> Result<NodeOutputs, ProcError>;
}

pub struct NodeRegistry { /* name@version -> Box<dyn ProcNode> */ }
impl Resource for NodeRegistry {}
impl NodeRegistry {
    pub fn register(&mut self, node: Box<dyn ProcNode>) -> Result<(), ProcError>;
    pub fn get(&self, name: &NodeTypeName) -> Option<&dyn ProcNode>;
    pub fn schemas(&self) -> impl Iterator<Item = NodeDesc> + '_;  // for graph-tools and agents
}

// ---------- Evaluation ----------
pub struct Evaluator { /* scheduler, DDC handle, registry ref */ }

impl Evaluator {
    pub fn new(registry: &NodeRegistry, cache: ProcCache, cfg: EvalConfig) -> Self;
    /// Evaluate selected output pins over a domain; tiles run as kernel jobs.
    pub fn evaluate(&self, graph: &ProcGraph, outputs: &[PinRef], ctx: GenContext) -> EvalHandle;
    pub fn cancel(&self, handle: EvalHandle);
    pub fn poll(&self, handle: EvalHandle) -> EvalStatus;          // Pending{progress}, Done(GenOutput), Failed
    pub fn explain(&self, element: OutputElementId) -> ElementTrace; // which node, tile, seed, params made it
}

// ---------- Outputs ----------
/// Result of a graph run. Bake converts it to source assets; runtime hands placements to world-partition.
pub struct GenOutput {
    pub heightfields: Vec<(CellId, HeightfieldPatch)>,
    pub masks: Vec<(String, MaskTile)>,
    pub splines: Vec<SplineRoad>,                 // from euc_terrain
    pub scatter_rules: Vec<ScatterRule>,          // from euc_terrain
    pub placements: Vec<Placement>,
    pub meshes: Vec<GeneratedMesh>,
    pub city: Option<CityLayout>,
    pub findings: Vec<ProcFinding>,       // not euc_verify::Finding (L6)
    pub stats: GenStats,
}

#[derive(Reflect, Clone)]
pub struct Placement {
    pub id: OutputElementId,           // stable: hash(node, tile, local index)
    pub template: AssetId,             // entity template or kit piece
    pub pos: WorldPos,
    pub rot: Quat,
    pub scale: Vec3,
    pub cell: CellId,
    pub tags: SmallVec<[Tag; 4]>,
}

// ---------- City ----------
#[derive(Asset, Reflect)]
pub struct CityLayout {
    pub districts: Vec<District>,       // polygon, zoning, style, population profile key
    pub road_graph: PlanarGraph,        // DCEL over road centrelines
    pub blocks: Vec<Block>,             // faces of road_graph
    pub lots: Vec<Lot>,                 // polygon, frontage edges, zoning attributes, seed
}

#[derive(Reflect, Clone)]
pub struct Zoning {
    pub use_: LandUse,                  // Residential, Commercial, Industrial, Civic, Park
    pub density: f32,
    pub height_floors: (u8, u8),
    pub era: StyleEra,
    pub style: AssetId,                 // style kit and grammar variant set
}

// ---------- Buildings ----------
#[derive(Asset, Reflect)]
pub struct BuildingGrammar {
    pub axiom: RuleId,
    pub rules: Vec<ShapeRule>,
    pub kit: AssetId,                   // kit-piece library
    pub lod_rules: Vec<LodRule>,        // which rules emit HLOD shells
    pub constraints: Vec<ProcConstraint>,
}

#[derive(Reflect, Clone)]
pub enum ShapeOp {
    Extrude { height: Expr },
    Split { axis: Axis, sizes: Vec<SplitSize> },  // absolute, relative (~), repeat (*)
    Repeat { axis: Axis, size: Expr },
    ComponentSplit { faces: FaceSelector },       // front, side, top...
    Insert { kit_piece: KitPieceRef },
    Offset { distance: Expr },
    Roof { kind: RoofKind, pitch_deg: Expr },
    Condition { expr: Expr, then_rule: RuleId, else_rule: Option<RuleId> },
}

// ---------- Constraints ----------
#[derive(Reflect, Clone)]
pub enum ProcConstraint {
    MaxSlopeUnderFootprint { degrees: f32 },
    MaxRoadGrade { percent: f32 },
    AllRoomsReachable,
    OpeningsMatchFacade,
    MaxInstancesPerCell { count: u32 },
    Custom { node: NodeTypeName },
}

#[derive(thiserror::Error, Debug)]
pub enum ProcError {
    #[error("node {0} not registered")]
    UnknownNode(NodeTypeName),
    #[error("type mismatch on edge {edge:?}: {expected:?} vs {found:?}")]
    PinType { edge: EdgeId, expected: PinType, found: PinType },
    #[error("offline-only node {0} in runtime graph")]
    OfflineNodeAtRuntime(NodeTypeName),
    #[error("runtime budget exceeded after {0} us")]
    Budget(u32),
    #[error("node {node} failed: {reason}")]
    NodeFailed { node: NodeTypeName, reason: String },
}
```

## Data formats and schemas

- **Graph assets** (`.procgraph.ron`): `{version, mode, params: [{name, type, default, range, unit}],
  nodes: [{stable_id, node_type: "name@ver", params}], edges: [{from: [node, pin], to: [node, pin]}],
  layout: {node: [x, y]}}`. Layout is editor-only and excluded from the content hash so moving
  nodes never invalidates caches. RON for diff-friendly reviews by humans and agents.
- **Node schemas**: generated JSON Schema per node type from `euc_reflect` (`NodeDesc` with pin
  types and param schema), exported by `xtask schema` and served to graph-tools (studio)
  and agents.
- **Zoning and mask maps**: 16-bit PNG/EXR per district or world at 4–8 m per texel, with a sidecar
  RON legend mapping values to `Zoning` entries.
- **Grammar assets** (`.grammar.ron`): rules as `ShapeOp` trees with a small expression language
  (`Expr`: arithmetic, comparisons, `rand(a, b)` bound to the rule's stream, lot attributes).
- **Override patches**: per graph and region, `overrides.ron` = `[{element_id, op: Move|Delete|Replace|Lock, value}]`,
  stored next to the graph's baked outputs in version control.
- **Proc DDC entries**: key = `blake3(node@version, params, inputs, seed stream, tile)`, value =
  zstd-compressed `euc_reflect` binary of the node outputs; shared with the asset pipeline's DDC
  backend (local disk + remote store).
- **Baked outputs**: regular source assets (terrain source tiles, spline assets, one-file-per-object
  placements in world-partition layout, generated meshes) with
  an asset-database `Origin::Procedural {graph: AssetId, graph_hash, seed, node, engine_version}`
  provenance entry (see the asset-database request).
- **Runtime payload** (`CellPayloadKind` name `"procgen"`): `{graph: AssetId, seed u64, building/lot id, budget_us}`
  per interior or far-detail region; outputs are not persisted except in a session cache.

CVars owned:

| CVar | Default | Notes |
|---|---|---|
| `procgen.tile_size_m` | 512 | Offline tile size |
| `procgen.runtime_budget_us_per_tick` | 1,500 | Worker time for runtime generation per tick |
| `procgen.runtime_pool_mb` | 256 | Runtime arena |
| `procgen.gpu_nodes` | true (tools) | Fall back to CPU reference when false |

Procgen has no shared-cache switch of its own: its DDC entries follow `ddc.shared_url` and
`ddc.shared_write` like every other step's (PROC-25). If proc pieces later flood the shared cache,
the remedy is a per-step policy in `euc_ddc`, not a second switch.

## Integration points

| Module | Procgen consumes | Procgen provides |
|---|---|---|
| [runtime-kernel](../core/runtime-kernel.md) | `JobSystem`, `Scope`, `TaskPriority` | Tile jobs |
| [math](../core/math.md) | `Rng` (stream splitting), noise, `Spline`, `DAabb`, `WorldPos` | — |
| [reflection](../core/reflection.md) | `Reflect`, `SchemaExport`, `Patch`, `Migration` | Node param schemas |
| [asset-pipeline](../assets/asset-pipeline.md) | `Processor`, `CookRequest`, `DerivedDataCache`; harness-made `Origin::Generated` source files used as graph inputs | Bake processors (graph → source assets); proc DDC namespace |
| [asset-database](../assets/asset-database.md) | `AssetId`, `AssetRef<T>`, `Provenance`, `DependencyGraph`, `ValidationRule` | Provenance records for every baked asset; graph → output dependencies |
| [rhi](../rendering/rhi.md) (tools only) | `Device`, `Queue`, `CommandEncoder` for GPU erosion/noise | — |
| [world-partition](world-partition.md) | `CellId`, `GridDesc`, `DataLayerId`, `CellPayloadKind` (registers `"procgen"`), one-file-per-object source layout | Placements into cells; runtime interiors |
| [terrain-foliage](terrain-foliage.md) | `HeightfieldTile` (read), source tile write API, `ScatterRule`, `SplineRoad`, `TerrainLayer`, `FoliageType` | Generated heightfields, layer weights, rules, road and river splines |
| graph-tools (studio) | — (L6 depends on us) | `ProcGraph`, node schemas and preview evaluation; graph-tools implements its `GraphModel` adapter over them (we cannot implement an L6 trait) |
| world-editor (studio) | — | Region preview, bake, overrides and lock API, findings heatmaps |
| [population](../game-ai/population.md), [navigation](../game-ai/navigation.md) | — | Baked data only: district zoning and population profile keys in `CityLayout`; lane metadata via road splines |
| [verification](../ai-tooling/verification.md) | — | Determinism and constraint tests; `procgen.*` agent commands for bots |

**Interface requests**

- `euc_terrain`: a source-tile write API (`TerrainSourceWriter`: write heights/weights/holes for a cell
  region, with provenance) usable from cook processes, separate from the editor's `TerrainEditor`
  brush API. This doc refers to it as `TerrainSource` (read) and the writer by that name.
- `euc_math`: noise functions must offer a bit-exact deterministic mode (no FMA contraction,
  fixed polynomial approximations) for cross-machine cooks.
- `euc_memory`: add `MemTag::Procgen`.
- `euc_editor_graph`: its `GraphModel` adapter for `ProcGraph` must support typed spatial previews (heightfield, mask, point
  set) rendered in a viewport, not only node thumbnails.
- `euc_asset_db`: extend `Origin::Procedural { graph, seed }` with `graph_hash`, `node` and `engine_version`.

## Performance budgets

Offline numbers are on one cook-farm node (32 cores, 1 GPU) unless stated; runtime numbers on the
console baseline.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Graph compile (validate types, build schedule), 500-node graph | ≤ 20 ms | 50 ms | `bench_compile` |
| Macro terrain + erosion, 16 km² at 2 m, one node | ≤ 4 min | 10 min | cook metric |
| 16 km² of the P4 world frame: terrain + biomes + roads, cook farm 16 nodes, cold cache | ≤ 10 min | 20 min | cook metric |
| Flagship city (4 km² dense) roads + layout + building shells, 16 nodes, cold | ≤ 30 min | 60 min | cook metric |
| Incremental regen after one parameter change in one district | ≤ 30 s | 90 s | cook metric (DDC warm) |
| Editor live preview: 512 m tile, terrain stack, warm cache | ≤ 300 ms | 1 s | editor bench |
| Editor live preview: one building from grammar | ≤ 50 ms | 150 ms | editor bench |
| Runtime interior generation (apartment, 3 rooms) | ≤ 15 ms worker | 30 ms | `euc.procgen.runtime` span |
| Runtime generation critical-path cost per tick | 0 ms (workers only) | 0.1 ms | sync-point span |
| Runtime memory pool | ≤ 128 MB | 256 MB | `MemTag::Procgen` |
| DDC hit rate on incremental cooks | ≥ 90% | 75% | DDC metrics |

Engine context: README §2.5 sets a full flagship cook under 1 hour on the farm with a warm DDC;
procgen stages must stay ≤ 40% of that (24 min) warm.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `noise` (noise-rs) | latest stable (0.x) | 0 → 2 | Prototyping heightfield and mask nodes in v1 | Scalar, not SIMD; not guaranteed bit-exact across platforms | Replace with `euc_math` deterministic SIMD noise (interface request) by v2 |
| `wfc` / `wave-function-collapse` crates | latest stable | 1 | Interior kit tiling in v1 | Single-threaded, no backtracking budget, weak constraint expressiveness, contradiction restarts | Fork for seeded streams and budgets; replace with in-house constraint solver + WFC hybrid in v2 because interiors need reachability and façade-matching constraints WFC alone can't express |
| `geo`, `geo-booleanop`, `i_overlay` | latest stable | 1 | Polygon ops for districts, blocks and lots (offset, clip, union) | `f64` robustness edge cases; performance on 100k polygons | Wrap; add robust predicates (Shewchuk) and tile-parallel ops in-house where profiling shows need |
| `straight_skeleton` (or port of CGAL algorithm) | latest stable | 1 → 2 | Lot subdivision and roof generation | Few mature Rust crates; robustness issues on degenerate polygons | Start with the best available crate behind our wrapper; replace with in-house robust implementation in v2 |
| `petgraph` | latest stable | 0 | Graph DAG utilities, road graph algorithms (A*, components) | Generic, allocation-heavy for huge graphs | Keep for the node DAG; road graph moves to in-house DCEL |
| `spade` | latest stable | 0 | Delaunay/constrained triangulation for masks and polygons | — | Keep |
| `rayon` | — | Not used | — | Would bypass `euc_kernel` | Use kernel `Scope` instead (convention) |
| Houdini (SideFX), CityEngine (Esri) | current | External/reference | Design reference (node graph UX, CGA grammar); optional artist import | Commercial; not shippable | Import via USD/Alembic in tools only; our graphs replace them for core world generation |
| Papers: Müller 2006 (CGA), Chen 2008 (tensor fields), Mei 2007 (erosion), Gumin WFC | — | Reference | Algorithms | — | Implement in-house |

Licences: MIT/Apache-2.0 for listed crates; verify `straight_skeleton` options at implementation
time (avoid GPL ports of CGAL code).

## Everything needed to be fully operational

- **Node library** v1 (P4): 40 nodes across noise, erosion, masks, biomes, scatter, splines,
  roads (highways + local streets), validation. v2 (P5) adds city layout, grammar, interiors,
  dressing (another ~40 nodes).
- **Graph editor** in graph-tools (studio) with spatial previews and parameter panels;
  **region preview** and **bake** buttons in world-editor (studio).
- **Cook integration**: bake processors in the asset pipeline; proc DDC namespace; cook-farm
  distribution of tiles.
- **Content**: starter graphs (6 templates, see What to build), 3 building style kits (modern,
  1920s brick, industrial) with grammars, interior kits for 6 room types, zoning legend presets.
- **Test data**: seeded reference worlds `pg_valley_1km` (PROC-11; a 4 km bake of its graph for the
  cook-time budgets is still to come), `pg_city_2km`, `pg_suburb_1km` with approved golden hashes.
- **Runtime**: `"procgen"` payload kind, runtime pool, restricted node set compiled into the client.
- **Docs**: rustdoc; `AGENT.md`; "how to write a node" guide with determinism checklist.

### Definition of done (v1 at P4, v2 at P5)

- [ ] v1: the P4 landscape macro shape, highway, roads and scatter generated by graphs from the GeoJSON layout, baked, cooked and streamed.
- [ ] v1: bit-identical bake across 1 vs 16 cook nodes and across two OS platforms.
- [ ] v1: overrides survive regeneration; orphan report works.
- [ ] v2: P5 city blocks, lots, building shells and interiors generated; ≥ 95% of buildings pass all `ProcConstraint`s without manual fixes.
- [ ] v2: runtime interiors generate within budget and identically on client and server.
- [ ] All 20 "What to build" items exist.
- [ ] Agent surface registered and covered by contract tests.
- [ ] Perf budgets at hard-limit level.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Each node: param validation, pin types, edge cases (empty input, degenerate polygons) | Every registered node has ≥ 5 unit tests; coverage ≥ 85% |
| Property | Tiled vs whole-domain evaluation: run a graph tiled (512 m) and untiled on a 2 km domain | Bit-identical outputs for tiled nodes |
| Property | Seed stability: adding an unrelated node does not change other nodes' outputs | Zero diffs |
| Property | Random lots: grammar output stays inside lot, no overlapping kit pieces, openings match façade | Zero violations in 10k lots |
| Property | Interiors: all rooms reachable from entrances; door count matches façade openings | 100% over 10k generated buildings |
| Determinism | Bake reference worlds on 1 vs 16 machines, Linux vs Windows | Bit-identical source assets (golden hashes) |
| Determinism | Runtime interior: client vs server generation for 1,000 buildings | Identical placement hashes |
| Golden | Top-down render of reference worlds (height, biomes, roads) | Perceptual diff ≤ 0.5%; hash change needs human approval |
| Integration | Bake → cook → stream → drive bot on `pg_city_2km` | No validation errors; streaming budgets met |
| Perf | Budgets table | Hard limits block merge; > 10% regression on cook metrics blocks merge |
| Fuzz | Graph asset deserialisation, grammar expression parser, random graph wiring | 1 CPU-hour per night, zero panics |

## Implementing with AI

Procgen is unusually well suited to agents: nodes are small pure functions with crisp
contracts. The risk is determinism drift and seams, so the gates do most of the reviewing.

### Task slicing (in order)

1. **API skeleton** and graph asset format. Gate: compile; round-trip RON tests.
2. **Graph compiler**: type checking, cycle detection, mode checks, halo propagation. Gate: unit tests; fuzz random wiring.
3. **Tiled evaluator** with kernel jobs and in-memory memoisation. Gate: tiled-vs-whole property test with three toy nodes.
4. **Proc DDC** on the asset pipeline's DDC. Gate: cache hit and invalidation tests.
5. **Node batches**, one agent per batch, each with its own tests: (a) noise and masks, (b) erosion (CPU reference first, then GPU), (c) hydrology and biomes, (d) scatter, (e) splines and highways, (f) tensor-field streets.
6. **Bake pipeline**, provenance, overrides and orphan reports. Gate: override survival test.
7. **P4 reference world graph** (content task) and golden hashes.
8. **City layout** (DCEL, blocks, lots, zoning). Gate: lot property tests.
9. **Grammar interpreter** and the three style kits. Gate: lot/grammar property tests.
10. **Interiors** (room packing + WFC). Gate: reachability property test.
11. **Runtime payload kind** and restricted node set. Gate: client/server determinism, runtime budget.
12. **Agent surface** and editor previews (editor parts as world-editor/graph-tools tasks).

### Context to give agents

- This doc; `ProcNode` trait and `GenContext` rules verbatim; `euc_math` `Rng`/noise APIs;
  terrain source-tile and spline APIs; for node tasks, the relevant paper summary from
  engine-mcp's spec search; for city tasks, the `CityLayout` schema.

### Invariants to put in every prompt

1. A node is a pure function of inputs, params and `GenContext`; it reads nothing else.
2. Random numbers come only from `GenContext::rng(node_id)`; never share a stream between nodes.
3. Tiled nodes produce identical results over any tiling that respects their halo.
4. No `HashMap`/`HashSet` iteration, unordered parallel reductions or wall-clock in node code.
5. Every output element has a stable ID derived from its node and the cell of the node's lattice it came from, never from the seed or the tile.
6. Runtime graphs use only `runtime_allowed` nodes and respect `budget_us`.
7. Every baked asset records an `Origin::Procedural` provenance entry.

### Known traps for agents

- Using `f32` accumulation in parallel reductions (order-dependent results); use fixed tile order or integer accumulation.
- Forgetting halos, producing seams that only appear at tile boundaries; the tiled-vs-whole test catches this, never disable it.
- Changing a node's output format without bumping `@version` (stale DDC entries silently reused).
- Grammars that recurse without a depth bound (stack overflow on large lots); enforce a depth limit of 64.
- "Fixing" WFC contradictions by unbounded restarts; budgets must fail with a finding instead.
- Generating content that passes constraints but is ugly; golden renders need human approval on change.

### Human review required

- Golden hash changes for reference worlds, new node categories, any change to seeding or stable-ID
  rules, and runtime budgets.

## Agent surface

Registered under `procgen.`. Reads need `world.read` (`procgen.nodes` and `procgen.graph_get` need
`asset.read`); `procgen.bake`, `procgen.override` and
`procgen.graph_set_param` write assets and need `asset.write`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `procgen.nodes` | `{category?}` | `[NodeDesc]` with param JSON Schemas | None |
| `procgen.graph_get` | `{graph}` | Graph JSON | None |
| `procgen.graph_validate` | `{graph JSON}` | `{ok, errors: [{node, pin, message}]}` | None |
| `procgen.graph_set_param` | `{graph, param, value}` | `{ok, new_hash}` | Edits graph asset |
| `procgen.preview` | `{graph, outputs, bounds, seed, resolution_m}` | `{eval_id}`; then images/stats via `procgen.result` | Runs evaluation in session cache |
| `procgen.result` | `{eval_id}` | `{status, stats, findings, artifact_refs}` | None |
| `procgen.bake` | `{graph, bounds?, seed}` | `{cook_request_id, changed_assets}` | Writes source assets |
| `procgen.findings` | `{graph, bounds?}` | `[{constraint, pos, severity, element_id}]` | None |
| `procgen.explain` | `{element_id}` | `{node, tile, seed, params, upstream}` | None |
| `procgen.override` | `{element_id, op, value?}` | `{ok}` | Writes override patch |
| `procgen.orphans` | `{graph}` | `[{element_id, suggested_match}]` | None |

Invariants exposed via `surface.invariants {namespace: "procgen"}`: the seven invariants above.

As built (PROC-12): tools are named with underscores (`procgen_preview`). `procgen.graph_validate`
takes `{graph}` (a path) or `{json}` and returns errors as strings; `procgen.preview` also takes
`tile` [x, z] in place of `bounds`, runs synchronously and keeps no session cache, and
`procgen.result` returns per-output stats and an optional PNG (`image`), not findings or artifact
refs. `procgen.bake`, `graph_set_param`, `findings`, `override` and `orphans` are not built yet.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P4 | Graph runtime, tiled evaluator, proc DDC, terrain/erosion/biome/scatter/road nodes, bake + overrides | P5 needs dense cities and interiors |
| v2 | P5–P6 | City layout, shape grammars, interiors (constraint + WFC), dressing, runtime interiors, GPU erosion with CPU reference | Flagship needs 200 km² regions with distinct cultures/eras; cook time over budget |
| v3 | P7 | Layout priors measured from approved districts (data tables, no model), graph authoring by harness agents over the agent surface ("add a waterfront district with 1960s housing"), interactive whole-world regeneration under 10 min, persistent-world runtime generation for online content updates | — (10-year target) |

10-year notes: most world content will be generated by agents directing graphs; keep every node
explainable (`procgen.explain`) and every output traceable, so humans can audit what an agent
changed and why.

## Risks and open questions

- **Cross-platform float determinism** (Linux/Windows, CPU vendors, GPU nodes). Mitigation: bit-exact
  CPU references, deterministic noise mode, cook-farm platform pinning for goldens.
- **Generated sameness** (cities look repetitive). Mitigation: style kits, era/zoning variety,
  hand-authored landmark overrides, art-direction review of golden renders.
- **Override fragility** when upstream changes renumber outputs. Mitigation: ids from the node's lattice
  cell, which survive parameter and tile changes, orphan suggestions, lock regions before large upstream edits.
- **Interior generation quality** for story-critical locations. Mitigation: hand-authored
  interiors as level instances for missions; generation only for ambient buildings.
- **Cook-farm cost** for erosion at flagship scale. Mitigation: coarse-to-fine erosion, DDC sharing, regional bakes.
- **Open question**: should runtime generation also run on servers for online interiors, or should servers stream baked interiors? Lean: run on both, verified identical by test.
- **Proposed: a shared `euc_geom2d` robust computational-geometry crate** (polygons, DCEL, straight skeleton, triangulation) at L0/L1, also useful for navigation and world-editor tools. Not in the module list; until accepted it lives inside `euc_procgen` as `euc_procgen::geom2d` (PROC-13), written to import nothing else from the crate so it can move out unchanged.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| PROCGEN-D1 | Pure-function nodes with lazy, memoised, tiled evaluation | Parallel, cacheable, incremental, testable by agents | Imperative scripts (no caching, hard to verify) |
| PROCGEN-D2 | Seed streams per (node, tile) via stream splitting | Local changes do not reshuffle the world | One global RNG (any change reshuffles everything) |
| PROCGEN-D3 | Halos declared per node | Seamless tiles without global passes | Overlap-and-blend seams (visible artefacts) |
| PROCGEN-D4 | Bake to ordinary source assets | Streaming, editing and cooking treat generated and hand-made content the same | Runtime-only generation (unpredictable cost, hard QA) |
| PROCGEN-D5 | CGA-style grammar for buildings, constraint solver + WFC for interiors | Grammars suit façades; interiors need reachability that WFC alone cannot guarantee | WFC everywhere; ML-only buildings (uncontrollable) |
| PROCGEN-D6 | No node runs a model; harness-made files enter graphs as assets; placeholders are asset-database's fallbacks | README D13: the engine runs no model; keeps bakes deterministic and the layering clean | AI nodes registered from L6; direct model calls from procgen (layer violation, nondeterminism) |
| PROCGEN-D7 | Stable output IDs plus override patches | Art direction survives regeneration | Manual edits to baked assets (lost on regen) |
