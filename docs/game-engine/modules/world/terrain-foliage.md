# Terrain and foliage (`euc_terrain`)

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
| Group | world |
| Layer | L3 World and systems |
| Crate(s) | `euc_terrain` (runtime), `euc_terrain_cook` (tile, virtual-texture and scatter bake processors, feature `tools`), `euc_terrain_render` (client: the render features) |
| Depends on | [core/*](../core/ecs.md), [assets/*](../assets/asset-pipeline.md), [world-partition](world-partition.md), [renderer](../rendering/renderer.md) (render features, via traits), [geometry](../rendering/geometry.md) (foliage instancing and culling), [materials-shaders](../rendering/materials-shaders.md) (terrain domain), [physics](../simulation/physics.md) (heightfield colliders), [time-weather](time-weather.md) (`euc_terrain_cook` only: the `ShelterMask` it writes); `euc_terrain_cook`'s command also reads the world file through `euc_world_cook` (TERR-43); the three rendering crates only with the `client` feature |
| Used by | [procedural-generation](procedural-generation.md), [environment](../rendering/environment.md) (cook: heightfield; `euc_env_water` reads `Terrain` as the bed under water and `SplineRoad` rivers, ENV-02), world-editor (studio). Via data, no crate edge: [navigation](../game-ai/navigation.md) and [population](../game-ai/population.md) read our cooked data; [vehicles](../simulation/vehicles.md) and [audio-engine](../audio/audio-engine.md) (`euc_audio_world`) get surface types from physics materials; [vfx](../rendering/vfx.md) stamps persistent marks into our virtual texture |
| Phase first needed | P4 (v1), v2 by P6, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** The cooked tile and height sampling (TERR-01, done): `HeightfieldTile` (129² or
513² quantised heights, octahedral normals, two RGBA8 weight planes for up to 8 layers, a hole bit
and a dominant layer per quad), its `MTRT` payload writer and reader, the `Terrain` resource with
`sample` and `sample_batch` over resident tiles, and the cook's `SourceSet` in `euc_terrain_cook`,
which quantises float source tiles so that neighbouring tiles decode their shared edge to the same
bits. The plain-data types (`TerrainLayerId`, `TerrainSample`, `FoliageInstanceId`, `SplinePoint`,
`TerrainError` and the small enums) are in place.

Roads at cook time (TERR-07, done): `SplineRoad` with its lanes and inline `RoadProfile`; the
cook's `RoadCurve` (centripetal Catmull-Rom, stations every 0.5 m), `SourceSet::apply_roads`
(height conform to the banked surface with a smoothstep falloff, surface and shoulder paint, by
priority), `find_junctions` (crossings and road ends, clustered, with arms and a radius),
`extrude_roads` (profile extrusion and junction pads, chunked per cell) and `cook_road_data`
with the `MTRD` payload (lane runs with their centre lines, and junctions, per cell) that
navigation reads as data. Its decoder refuses every non-finite float (TERR-17, done).
Junctions whose discs overlap at one height are merged into one, in the smallest disc that
holds them, with mouths where each road leaves it (TERR-32, done).

Drawing (TERR-04, done), in `euc_terrain_render`: `TerrainFeature`, a render feature that
mirrors resident tiles into a GPU tile pool (texture arrays of heights, normals and quad flags)
and draws CDLOD patches, selected on the CPU and blended between levels in the vertex shader,
into the G-buffer and the shadow depth with holes cut out. `terrain.lod_ranges_m`,
`terrain.morph_ratio` and `terrain.tile_pool_slots` are read. The feature keys its mirror on
`Terrain::instance_id` (a number no other `Terrain` value in the process has, a clone included)
and the revision, so a replaced `Terrain` resource is mirrored afresh whatever its revision, and it
holds the pool to 2..=`MAX_POOL_SLOTS` (65535) slots, starting the mirror again if a sync before
the pool was made handed out slots it lacks (TERR-16, done). Lit golden views (TERR-15, done): `tests/lit.rs` draws the CDLOD hills
across levels, painted layers and textured layers (colour, normal and surface maps) under
lighting's sun and sky light, checks each on numbers, and holds each with a golden PNG on a
software driver.

Streaming (TERR-02, done): the cell payload kinds `"terrain"`, `"terrain_hlod"` and `"foliage"`
(`register_payload_kinds`), which decode a payload when it is loaded and put it into the world's
`Terrain` or `FoliageInstances` while its cell is active; far heightfields (a 129² tile over a
cell of a higher level, the same `MTRT` payload) that `sample` falls back to with
`SamplePrecision::Hlod`, cooked by `SourceSet::cook_far`; and persistent foliage as data
(`FoliageInstance`, 20 bytes; the `MTFL` payload; stable ids by index).

**Review (in the cell arena, TERR-29, done).** The three kinds implement
`on_loaded_staged`: a tile's five arrays and a foliage list are moved into the cell's arena
through `CellStaging::stage` and kept there for the cell's life. `HeightfieldTile`'s arrays and
`FoliageInstances`' lists are `euc_world::StagedSlice`s, which read an arena copy through a
`euc_memory::ArenaView` (keeping the cell's pages while they live) or a heap copy; every reader
still reads slices, and the values and samples are the same bits either way. A streamed cell's
terrain is charged to the cell arena's tag (`MemTag::World`) and shows in its `CellMemory` row;
it goes back when the cell unloads, a store the arena or the tag's budget refuses fails the cell
with nothing left in `Terrain` or `FoliageInstances`, and world partition's pressure response
sheds it with the cells. A data layer switched on later, and a tile made or decoded outside a
cell, stay on the heap (`HeightfieldTile::in_cell_arena`, `FoliageInstances::in_cell_arena`).
`FoliageInstances::insert_staged` takes a staged list. Test: `euc_terrain_cook`'s
`tests/arena_memory.rs`.

**Built (CPU memory row, TERR-33, done).** The budget row "CPU memory" is measured:
`TerrainMemory::read(&partition.memory_report())` gives what the `terrain`, `terrain_hlod` and
`foliage` kinds staged in live cells' arenas (`arena_bytes`, counted by kind through
`CellStaging`, charged to `MemTag::World`) and what terrain's kinds keep on the heap
(`heap_bytes`: a payload loaded with no arena, charged to the fixed tag `MemTag::WorldTerrain`,
`World.Terrain`, under `World`, while the kind keeps it, a refused charge failing the load like a
refused arena store). `HeightfieldTile::heap_bytes` gives a tile's heap arrays. Terrain built
outside the kinds (a cook, the editor, a test inserting tiles into `Terrain` directly) is not
charged. `measure_terrain_cpu_memory` records the row for the streamed test town. Test:
`euc_terrain_cook`'s `tests/arena_memory.rs`.

Persistent foliage cook (TERR-08, done): `FoliageType`, `ScatterRule` (density with layer,
slope, altitude, noise and spline-distance `DensityCurve`s) and `FoliagePlacement` are plain data
in `euc_terrain`; `euc_terrain_cook::FoliageScatter` scatters each persistent rule on a lattice in
world metres, drops candidates by density, holes, missing ground and exclusion zones, keeps hand
placements, thins to each type's spacing in three rounds, and writes each leaf cell's `MTFL` list
sorted by type and Morton order, the same bytes whether the cell is cooked alone or with the whole
world. Instances sit on the cooked LOD-0 surface. `euc_terrain_cook::forest::forest_dense` is the
module's worst-case foliage world (4 km², about 2.1M instances).

Persistent foliage drawn (TERR-18, done): `euc_terrain_render::FoliageFeature` mirrors the
world's `FoliageInstances` (by each cell's `generation`) and spawns each active cell's run of a
type as one geometry `InstanceBatch` (one instanced draw per mesh and LOD), all in one GPU-scene
static cell per foliage cell, so every instance is in the compact static layout (TERR-34,
done), removed with the static cell when the cell leaves. At `forest_dense` scale on a 128 MiB
storage binding (lavapipe, WebGPU) it is drawn on lavapipe and under WebGPU's limits, the cull's
per-view draw lists sized by draws (GEOM-30, done); a world's `FoliageDraw` binds each type to its geometry, material and impostor.
Each instance of a type with an impostor hands over at `foliage.impostor_distance_m` (live),
per instance on the GPU since GEOM-24: the type's geometry is mapped to its impostor in
geometry's `Impostors` and its batch's cull data carries the impostor distance (`foliage_cull`),
so the instance cull draws the mesh nearer than it and hands the instance to the impostor
feature from it on, from the same bounds' centre; a type's cull distance ends both. Shadow views
switch at the same distance from the main view, so near trees cast their meshes' shadows and far
ones their impostors'. There are no CPU impostor groups and no per-frame CPU work. Tests count, on any adapter, that every
instance of `forest_dense` in view is drawn once, as a mesh or as an impostor, exactly as a CPU
twin says; `bench_forest_dense` times the budget row on hardware.

Ground cover (TERR-09, done): `euc_terrain`'s `GroundCoverRules` bakes a world's
`GroundCover` rules into integer words, `GroundCoverTile` packs a leaf tile as plain words (heights,
weights, a slope and hole word per quad), and `scatter_ground_cover` scatters a 64 m chunk from a
fixed toroidal blue-noise point tile (`GroundCoverPoints`, about 15,000 points) with integer
arithmetic only, one plant a point at most. `euc_terrain_render::GroundCoverFeature` runs the same
scatter in a compute pass (`foliage.scatter`) for the chunks within
`foliage.groundcover_distance_m` of the main view (live), keeps them while the camera stays near,
scatters them again when their tile or `foliage.groundcover_density_scale` (live) changes, and
draws them with `draw_indirect` into the G-buffer (`foliage.ground_cover`) as tufts of three blades
that shrink and drop out between 60 % and 100 % of the cull distance and lean with the wind (one
velocity or the environment's wind volume, given through `GroundCoverHandle`). The GPU's instances
equal the CPU twin's bit for bit on the test adapter.

Ground cover by splines and clamps (TERR-19, done): a rule can carry a spline-distance curve
(the eighth curve, up to 63.75 m); `GroundCoverSplines` (from `euc_terrain_cook::ground_cover_splines`
over the roads) gives each tile view a byte a spline kind a sample, the distance from the nearest
edge in quarter metres, computed once on the CPU, and both scatters blend it like a layer weight.
`GroundCoverHandle::set_splines` hands them to the feature. With `gameplay.competitive` on, the
feature holds the distance at 80 m or more and the density at 1. A gate scene's 100 chunks scatter
to a fixed checksum on the CPU and to the same set on the GPU (lavapipe here); a second vendor and
the budget bench on reference hardware are still to run.

Ground cover shaded by a material, with shadows (TERR-21, done): the tufts are a stage of
`euc_materials`' Foliage domain (`ground_cover_stage`, `materials.<m>.foliage.ground_cover`):
the feature's vertex entries make the blades and a Foliage-domain material shades them,
`standard.foliage` (TERR-09's look, pixel for pixel) unless `GroundCoverHandle::set_material`
names another. The material's alpha mask cuts in the G-buffer and in shadow depth alike.
Ground cover casts into shadow views by each type's `ShadowMode`: `Near` within
`foliage.groundcover_shadow_distance_m` of the camera, `All` to its cull distance, `None` never;
every view fades the tufts by their distance from the main view, so shadows fall from exactly
the tufts the camera sees. `GroundCoverFeature::new` takes the material runtime.

Ground cover drawn as meshes (TERR-22, done): a type's draw entry is a tuft or one of the
feature's meshes (`GroundCoverShape`, `GroundCoverMesh`, one LOD given as data through
`GroundCoverFeature::with_meshes`). After the scatter, a compaction pass
(`foliage.ground_cover_compact`) sorts each chunk's mesh instances by type into a list with one
`draw_indirect` a mesh type, and a second Foliage stage (`ground_cover_mesh`) pulls the mesh's
vertices and draws them in the ground-cover and shadow passes, faded, swaying and casting like
tufts, each mesh type with its own material (`GroundCoverHandle::set_type_material`). What grows
is unchanged; on the test adapter every chunk's list equals the CPU scatter's instances of each
mesh type.
**Done (TERR-35).** `bench_ground_cover` times a second dense meadow in which a pebble
(224 triangles) and a flower (368) each take an eighth of the point tile and tufts the rest. It
prints `foliage.scatter` (with the compaction) and `foliage.ground_cover` (tufts plus mesh draws)
for both meadows; the all-tuft meadow is recorded under the budget row's name and the mesh meadow
as `bench_ground_cover_meshes`, for the reference run to read against the same row. On lavapipe
it records nothing; `the_mesh_meadow_grows_and_draws_its_meshes` checks its fixture there.

Editing (TERR-12, done): `euc_terrain_cook::TerrainDocument` holds a world's authored
inputs (float source tiles, the layer table, the splines and the persistent foliage's types,
rules, placements and exclusions) and takes `TerrainEdit`s, plain data commands: a
`BrushStroke` (raise, lower, smooth, flatten, paint, cut or fill holes, dabbed along samples with
a radius, falloff and strength), a spline placed or removed, foliage placed by hand or erased
from a rectangle. Each edit keeps what undo needs (the prior source tile of each cell a stroke
changed, the prior spline, the placements removed), so undo puts the sources back bit for bit
and redo applies the same command again. An edit marks stale the tiles within two cells and the
foliage within the scatter's reach; `recook` cooks just those, with the roads applied to a copy
of the sources, into a `Terrain` and `FoliageInstances` with the same bytes a whole-world cook
gives. The history serialises as the `MTED` edit log (`encode_edits`, `decode_edits`); its
reader refuses a count its bytes cannot hold at 5 bytes an edit and reserves no more memory than
its input holds (TERR-30, done). Debug
views: `Terrain::debug_grid` (height, slope, dominant layer, one layer's weight, surface, holes,
foliage density, on a grid of points) and `draw_tiles` and `draw_splines` as `DebugDraw` lines.
The `terrain_*` agent surface (`TerrainSurface`, the `tools` feature, registered in
`euc_engine_mcp`) gives a headless session the forest test world as a document and drives it.

Source tiles on disk (TERR-20, done): a document opens from and saves to a folder of source
tiles (`TerrainDocument::open` and `save`, `read_source_dir` and `write_source_dir`), one
`<x>_<y>` folder per level-0 cell holding the four files Data formats lays out. The bytes are a
function of the tile alone; a save leaves a file whose bytes are unchanged alone and writes the
rest through a temporary file and a rename; the reader checks every size before it allocates.
Each cell's `meta.ron` keeps its procgen source, and a save stamps it with the BLAKE3 hash of the
history's `MTED` edit log. The meta also holds each other file's BLAKE3 and is written last, so a
save that stopped part way is refused as a torn cell (`TerrainCookError::TornSource`, naming the
cell and files) instead of opening as a mix of two saves (TERR-31, done).

Saves under a game's content folder (TERR-28, done): `TerrainDocument::save_in_content` and
`write_source_dir_in_content` take the content root and check the source folder with
`euc_asset_db::content_write_target` before anything is written, so a folder whose parent links
out of the content folder, that is itself a link, or that leads out through `..` is refused with
nothing written. `save` and `write_source_dir` still trust the folder they are given as a root;
a production save under a game's content (the studio, an MCP tool) uses the content form.

Writes from generators (PROC-21, procedural generation's build spec, done): the
`TerrainSourceWriter` the procedural-generation row of Integration points asks for, in
`euc_terrain_cook` beside `SourceSet`. It takes heights and layer weights as `SourceSamples` on the
source lattice of one tile resolution and writes whole cells only; a part (a tile's heights, or one
layer's weights) is replaced only when the writer's `SourceWriteRecord` names it and it still has the
hash the writer left, so a sculpt or a repaint since is kept and reported (`Edited`), as is a part the
record does not name (`NotWritten`); a layer a tile lacks is added, an all-zero layer takes no slot, a
ninth weighted layer is refused. Written cells' metas name the writer as `procgen_source`. The cook's
`yaw_and_tilt` is now `euc_terrain::foliage_rotation`, unchanged, so a procgen bake turns a
placement's `up` and `yaw` into the same rotation the cook would. Holes are not written yet.
Splines from generators (PROC-20, done): `TerrainSplineWriter`, beside it, takes `SplineRoad`s
under keys its caller chooses, gives each a world id (the lowest above every id in the world and
the record) and keeps key, id and hash in the same `SourceWriteRecord` (`splines`, left out when
empty); a spline is replaced or removed only while it has the hash the writer left, one a person
edited or deleted is kept and reported, and splines the record does not name are never touched.
`SplineRoad`, the edit log and `MTRD` are unchanged.

The cook through the derived-data cache (TERR-23, done): `euc_terrain_cook::TerrainCooker`
cooks each leaf cell's tile (`euc.terrain.tile`), each far cell's source and tile
(`euc.terrain.far_source`, `euc.terrain.far`) and each leaf cell's foliage list
(`euc.terrain.foliage`) as `euc_ddc` cook steps through the asset pipeline's `StepRunner`. A
tile is keyed by the content hashes of the sources within two cells (`source_tile_hash`, of the
decoded tile, so the editor's unsaved tiles and the files on disk give the same keys) and the
splines whose conform reaches them; a far tile by the far sources around it; a foliage list by
the types and rules, the placements, exclusions and splines within the scatter's reach and the
cooked tiles there. A cook after an edit cooks again only the steps whose inputs changed, and a
second cook, or a clean checkout behind a shared cache, cooks nothing and reads no source tile.
Sources come from a `TerrainSources`: the document's `SourceSet` or a `SourceDir` that reads a
folder a cell at a time. `TerrainDocument::recook_cached` is `recook` through the cache. The
bytes are the in-memory cooks'.

The shelter mask cook (TERR-39, review): `TerrainCooker::with_shelter` also cooks each leaf cell's
`"shelter"` payload (`euc.terrain.shelter`), a `euc_weather::ShelterMask` in time and weather's `SHLT`
layout. Exposure is taken straight down at 16 points a metre: 0 under a mesh more than 2 m above
the ground, and thinned by each tree crown over it (`ShelterCanopy`, a type's crown size and
cover). Puddle capacity falls with the ground's steepest slope: even ground holds none from 10%, or
from 2% on a road, where the ground is the road's own profile so its camber sheds and its gutters
pool. A hollow gives back up to one puddle, so nothing pools from 20% (4% on a road); humps hold less. A `ShelterLayer` (a destruction state) gives a whole mask of its own for
the cells it changes. The bytes depend on neither the order of the inputs nor the thread count.
The caller gives the meshes and lists the payloads; the command below does both.

The shelter cook command (TERR-43, review; `reviews/terr43-ruling.md`): `eucalyptus-cook terrain
shelter --world FILE --terrain FILE --out DIR` cooks the masks of a world file under its static
meshes, writes them as `<asset>.shelter` and lists them in the manifest `eucalyptus-cook world hlod
--out DIR` wrote, which it refuses when it is not of the world file as it is. The terrain file (RON)
names the tile folder, the foliage types and rules, the crowns, what each data layer's state hides,
and an edit log of the splines and placed foliage, which `TerrainDocument::placed_edits` writes. An
object's `shelters: false` leaves it out. `TerrainDocument` keeps the crowns and states too
(`set_shelter`, `shelter_inputs`). `TerrainCooker::with_shelter_check` finds the cells where the masks
of layers active together are not the cook with all of them on, such as two roofs over one spot each
taken away by its own layer; the command warns of them, and the way out is a layer cooked for both. It
tries all the layers that touch a cell together, not each pair. `bench_shelter_cell` times one cell.

Erosion (TERR-25, done): `BrushOp::Erode` erodes a stroke's footprint once, and
`TerrainEdit::Erode` (`ErodeRegion`) a rectangle; each is thermal (`Erosion::Thermal`, talus
slides) or hydraulic (`Erosion::Hydraulic`, the virtual pipe model), the models of procgen's
erosion nodes but terrain's own code. One erosion runs on one lattice at the spacing of the
finest tile it touches, starting from the cook's edge-owned heights, with the rectangle's edge
closed so material is kept and nothing outside changes; each sample moves by its weight (the
strongest dab, or the region's strength) and is written to every tile that holds it. It is
undone and redone like a stroke, deterministic in `f32`, and logged as `MTED` version 2; a log
without erosion is still written as version 1. Its agent tools, `terrain_stroke` op `erode` and
`terrain_erode`, came with TERR-24.
**Done (TERR-36).** `erosion_bits_are_pinned` pins a BLAKE3 of the changed tiles' height
bits after a thermal region across a tile edge, a hydraulic region over a cone and an eroding
stroke across a hero tile's edge, so a run on another machine (VER-23) has bits to compare. Water
and flux are clamped at zero with an explicit comparison, so a zero is `+0.0` on every machine;
that moved no bit of today's output.

Debug views as pictures (TERR-24, done): `euc_terrain_render::capture_debug_view` draws a
`Terrain` offscreen with a `TerrainDebugView` (levels of detail, or the first three layer slots'
weights) and reads the G-buffer's albedo back. The cook crate's surface takes a host's
`DebugViewCapture` (`TerrainSurface::with_capture`) and then lists `terrain_capture_debug_view`
(`capture` permission), which returns a PNG; `euc_engine_mcp` gives it one that draws on a
headless device.

Layers (TERR-05, done): `TerrainLayer` (a colour, a roughness, a blend contrast and the wetness
and snow flags) in a table of up to 16 on `Terrain`, and the render feature blending each tile's
eight weighted layers per pixel into the G-buffer, with no virtual texture.

Virtual texture composer (TERR-06, done): with `terrain.vt` on (the default) the ground is
shaded from three runtime virtual textures on the renderer's `VirtualTextureFeature`
(`TERRAIN_VT_NAMES`: albedo with the blend's height in alpha in an sRGB atlas, the blend's
tangent-space normal, and occlusion, roughness and metallic in the linear atlas). Terrain is
their producer: three compose stages of the terrain domain (`terrain_vt_stages`) draw each page
the renderer hands out, a scissored triangle each, with the same `blend_ground` the per-pixel
fragment calls, over the composer's own table of the cells under the textures' area. Each
texture is 131,072 texels a side (`VT_TEXELS`, 1,024 pages), so at `terrain.vt_texels_per_m`
(128) it covers 1,024 m around the eye. The textures wrap: the area moves in steps of an eighth
of its side and only the strips of ground that came into it are composed again (`VtArea`);
nothing is remade. The G-buffer stage (`cdlod_vt`) samples the three with one footprint and
writes the resolve's feedback for one of them each frame in turn; outside the area, in a band of
`VT_EDGE` along its edge, and until the renderer's textures exist, it blends per pixel. A tile
arriving, leaving or changing, a layer table or map change, a new material, and
`TerrainSurface::invalidate_ground` (paint, roads, re-cook) compose their pages again; pages
drawn while the material's pipeline compiled are drawn again once it is ready. At most
`terrain.vt_pages_per_frame` pages a texture are composed a frame (the renderer's
`VirtualTextureDesc::with_compose_cap`). The producers refuse stamps until persistent marks
(TERR-38). The 300 km/h drive on a CPU twin measures `terrain.vt_miss_ratio` 0.58% against the
1% row. Counters: `terrain.vt_composed`, `terrain.vt_recomposed`, `terrain.vt_recentres`.

Layer materials and maps (MAT-10, done): the ground is drawn through materials' terrain
domain. The render feature's shader is the stage that domain draws with (`terrain_stage`); a
world layer can have a colour map, a normal map and a surface map (occlusion, roughness,
metallic, blend height), given through the feature or its `TerrainSurface` handle and kept in
three array textures of `terrain.layer_map_size` texels a side; and the ground is drawn with the
Terrain-domain material instance the feature is given, or with `standard.terrain`. A layer's
blend contrast now also weighs the material's height, so a layer with a height map wins where it
stands high.

Nav and surface exports (TERR-11, done): `HeightfieldTile::nav_grid` and `Terrain::nav_grid`
give a leaf tile as a `TerrainNavGrid`, plain numbers for the navmesh builder: the tile's heights
(exact in `f32` above the tile's height offset) and a `NavQuad` per quad, which is the
`TerrainNavArea` of the quad's dominant layer (`Ground`, `Road`, `Sidewalk`, `Grass`, `Water`), a
steep bit where either triangle rises more than `terrain.nav_steep_grade_pct`, or a hole.
Navigation's `HeightGrid` source (`euc_nav_build`) bakes from such a grid with the same triangle
split; the caller copies one into the other and maps the areas to its own, so there is no crate
edge. `TerrainLayer` carries `surface` (the value of physics' `SurfaceType`) and `nav_area`, and
`Terrain::surface_at` returns the surface of the layer under a position. Gate test:
`a_road_through_terrain_bakes_with_its_areas` in `euc_terrain_cook/tests/nav_export.rs`.

Where the code differs from the text below (build spec, TERR-01, for a person to confirm):
`sample` interpolates over the two triangles of a quad, not bilinearly; a tile's heights are on a
power-of-two lattice (scale exponent and whole-step offset, not free `f32` values); the tile has
private fields with accessors and a `spacing_m`; `TerrainSample` has a `hole` flag. For roads
(TERR-07): the conform keeps 1.5 samples beyond a road's edge on its surface before the falloff;
`SplineRoad` has an `id` and an inline profile instead of a profile asset id; junctions are
generated fan pads, not placed templates; lane metadata carries each lane's centre line. For
drawing (TERR-04): the render features are in a client crate of their own, not behind a `client`
feature of `euc_terrain`; the quadtree is walked on the CPU; a vertex blends on through the
levels by distance, not by its patch's level alone. For layers (TERR-05): a layer is plain data
with an inline colour and roughness, not an asset with material references; blend contrast acts
on the weight, and on the terrain material's height where a layer has a height map (MAT-10). One
terrain material shades every layer of a world, where the sketch gives each layer its own; a
layer's maps are texels handed to the render feature, not asset references. For the exports (TERR-11): the nav export is a function of
the cooked tile and the layer table, not a cooked blob of its own; `surface_at` returns the `u16`
of a `SurfaceType`; steep is a grade, not an angle. For foliage (TERR-08): types and rules are data, not assets; a
type has no mesh, wind or interaction fields yet and a rule no biome mask; curves are
piecewise-linear `DensityCurve`s; two types keep the mean of their spacings apart; the rule
`seed` is mixed with a world seed. For ground cover (TERR-09): the scatter runs per 64 m chunk
around the camera, not per visible tile; every chunk uses one point tile unshifted (chunks differ by
their hashes); a point grows at most one rule's plant (rules share points by a running sum of
chances); a ground-cover rule's spline distance is refused and its noise is integer value noise,
not `euc_math` noise; the plants are procedural tufts drawn by the feature, not a `GrassCard`
mesh of the type. For its material and shadows (TERR-21): one Foliage-domain material shades all
ground cover, not one a type; `Near` shadows end at `foliage.groundcover_shadow_distance_m` from
the main view. For editing (TERR-12): the editor model is
`TerrainDocument` in `euc_terrain_cook`, not a `TerrainEditor` trait in `euc_terrain` behind an
`editor` feature (it edits source tiles, which only the cook has); a stroke's samples are
ground positions with a pressure, not `WorldPos`; undo is a linear history, not a patch by id;
the stroke log is the binary `MTED` edit log, not RON; agent tools are
`terrain_*` (the registry's rule) with foliage tools under `terrain_foliage_*`, and the edit
tools need `world.write` because they change the session's document, not project files.
For erosion (TERR-25): terrain's own kernels, not procgen's nodes through a crate edge
(procgen depends on terrain); a stroke erodes its footprint once, weighed by the strongest dab,
rather than once a dab; the `terrain_*` agent surface has no erosion tool yet.
For interaction and removal (TERR-10): the field is two `i16`s a texel in a storage buffer,
not R8G8 (eight bits cannot decay over 20 s at 60 frames a second); stamps and the clock come
from the game through the ground-cover handle, not from character and vehicle footprints the
engine finds itself; a type's response is `GroundCoverTypeDraw::interaction`, not
`FoliageType::interaction`; removal is `remove_foliage(world, activation, event)`, not
`Terrain::remove_foliage_instance(id, cmds)`, and the event names the instance by a position key,
not by `FoliageInstanceId`; it is not yet a replicated server event (P4m).
For the cached cook (TERR-23): the steps live in `euc_terrain_cook` over `euc_ddc` and take the
asset pipeline's `StepRunner`, not a `Processor` registered in the asset pipeline (no command
cooks a world's terrain yet); far tiles are cooked from the sources as authored, without the
roads, as `cook_far` is; the layer table is in no key, because no cooked payload reads it.

Editor benches and undo patches (TERR-26, done): undo of a stroke or an erosion keeps, per tile, only the rectangle of samples whose height or weight changed and the hole flags it changed (taken by comparing the tile before and after), or the whole tile when its layer list changed or the change covers most of it; `TerrainDocument::undo_bytes` reports what the history holds. A small stroke on a 513² hero tile keeps under 2% of its 1.8 MB. `tests/bench_editor.rs` names the two editor rows on `forest::forest_hero_document` (3 × 3 forest cells, the centre a hero tile): `bench_brush_stroke` (a 32-dab raise, radius 50 m) 18.5 ms, over the 8 ms row; `bench_brush_dab` (one dab) 1.4 ms; `bench_brush_paint` 64 ms; `bench_region_recook` (9 tiles and 9 foliage lists after one stroke) 475 ms, within 1 s. Optimised build on a 4-core container, not reference hardware.

Faster brush kernels (TERR-37, done): a dab walks only the samples inside its circle, row by row, with weight 1 inside the inner radius and the band's smoothstep worked out a row at a time; raise, lower, flatten and paint take a stroke's dabs on each tile in one pass, every sample still in dab order, and a large footprint's rows are shared out between threads; paint rounds without a `round` call. The tiles are the same bit for bit (tested against TERR-26's kernel). On the same kind of container `bench_brush_stroke` is 5.0 to 5.6 ms (22.8 ms before there; 11.2 ms on one core), within the 8 ms row, and `bench_brush_paint` 22 ms (78.5 ms).

Scatter rule preview (TERR-27, done): `TerrainDocument::preview_rule` cooks the leaf cells a rectangle touches (at most 16) from the caller's cooked ground twice, with the rules as they are and with a `RuleChange` (add, replace or remove a rule), and lists every instance in the rectangle as kept, added or removed, with counts by type; the document is not changed. Other rules' instances that make or lose room show too, since both sides are the cook's own lists. `draw_rule_preview` draws them (+ added, x removed, a tick kept). The tool is `terrain_foliage_preview` (`world.read`), with the rule as JSON (type, density, seed, slope, altitude, layer and spline curves, noise); the spec's `foliage.rule_preview` heatmap image is not built.

Interaction and removal (TERR-10, done): characters and vehicles bend and flatten ground cover.
A game gives each frame's `InteractionStamp`s (a foot, body or wheel swept from where it was) and
its clock to `GroundCoverHandle::set_interactions`; a compute pass, `foliage.interaction`, steps a
256² field of bend vectors over `foliage.interaction_window_m` around the main view (decaying over
`foliage.interaction_decay_s`, both live), in integers with an exact CPU twin
(`InteractionField`), and the tuft and mesh stages lay each plant over by the field at its root
times its type's `GroundCoverTypeDraw::interaction`. Trees, bushes and rocks are removed by
`remove_foliage` with a `FoliageRemoved` event (an 18-byte encoding and a reflected value) that
names the instance by `FoliageKey` (type and the bits of its offset's x and z), so a re-cook that
renumbers the list removes the same tree. The type is its `FoliageType::id`, which the
author writes and which is its place in the world's table for good (TERR-42, review): `foliage_table`
sorts types written in any order and refuses a repeated id or a gap, the scatter, the ground-cover
rules and the procgen bake refuse a table out of place, and the terrain file requires each `id`. So
adding or moving a type leaves every felled tree felled. A type taken out keeps its entry; a number
given to another type is not caught. `FoliageInstances` keeps removed instances' ids and
leaves them out of `live`; `FoliageFeature` draws only live ones. A cell's removals are a
`FoliageRemovals` component on an entity the cell adopts, so world partition's cell delta keeps
them across unloads and saves, and the `"foliage"` kind applies them as the cell activates.

**Built (the ground's colliders, TERR-03, review).** With `euc_terrain`'s feature `physics`, off by default, `register_payload_kinds_with_colliders` makes the `"terrain"` kind put each leaf tile into the session's `PhysicsWorld` as a height field while its cell is active: the surface `Terrain::sample` reads, with its holes, and with each quad's material on every ray, sweep, projectile and character query. A background job prepares it and the thread that ticks only inserts it. `TerrainColliders::from_layers` finds a layer's material by its `surface`; `StreamedGround` lists the cells with ground in physics. With the collider prepared on the spot a tile takes 0.15 to 0.20 ms in a 4-core container, for a limit of 0.3 (PHYS-85, review; 0.58 before it). Contacts have the friction, bounce and rolling resistance of the quad they are on too (PHYS-83, review).

**Built (tree and rock colliders, TERR-44, review).** With the same feature, `TerrainColliders::with_foliage` makes trees and rocks solid: while a cell is active, each of its instances whose type the game gave a shape (`FoliageColliders::with_shape`: a trunk, a ball or a convex hull) is in the session's `PhysicsWorld` where it is drawn, at its scale and turn, as a part of one static batch per cell. The shapes are the game's, as how a type is drawn is, so a new one cooks nothing again, and `FoliageColliders::check` holds them against the world's types. `StreamedFoliage::instance_of` says which tree a hit met. `remove_foliage` takes the collider out in the same tick, and a tree that was felled is out when its cell or a save loads again. The batch is always made from the whole cooked list, so a player who joins late has the same handles. A cell of 1,500 trees and rocks costs the thread that ticks 0.06 ms to bring in, and up to 1.5 ms when trees all over it were felled (PHYS-86), on a 4-core container. `CollisionClass::Soft` has no effect yet.

**Built (trees and rocks in the navmesh, TERR-45, review).** `FoliageColliders::footprints` says what each solid instance of a cell blocks for an agent of a given step and height, as a circle or a turned box with a base and a height, from the shapes that physics has; what is stepped over or hangs overhead is left out. The caller copies them into `euc_nav_build`'s `NavInput::obstacles`, so terrain and navigation still have no crate edge. In a cell of 128 m with 1,500 trees and rocks the mean nav tile of 32 m has 27 KB, 2.4 KB without them, and bakes no slower; no path and none of 200 agents of a crowd was ever inside one. Tests and the measurement: `euc_terrain_cook/tests/foliage_nav.rs`. Not built: a felled tree gives its ground back in a level with a `TileCache`, not in streamed tiles (NAV-29); nobody walks on a boulder; whether a low rock is stepped over goes by its foot, so on a slope one that is left out can stand higher than a step on the downhill side. Rulings: `reviews/terr45-ruling.md`, `reviews/terr45-review.md`.

**Built (heightmap import, APIPE-11, review).** `heightmap_samples(grid, resolution, origin, width, height, samples, min_m, max_m)` turns a heightmap's 16-bit samples (from the asset pipeline's `decode_heightmap`) into `SourceSamples<f32>` that `TerrainSourceWriter::heights` writes into whole cells: one texel a lattice sample (rows toward +z, no resampling), `min_m + v / 65535 · (max_m − min_m)` computed in `f64` and rounded once, so 0 and 65535 are exactly the ends. It refuses a resolution other than 129 or 513, a side past `MAX_HEIGHTMAP_SIDE` (16,385), a wrong sample count, a range that is not finite, flat, inverted or past `MAX_SOURCE_HEIGHT_M`, samples off the grid's lattice and a heightmap that wholly covers no cell (`TerrainCookError::Heightmap`); cells it covers only in part are the writer's `partly_covered`. Kept with the writer's record (`heightmap:<path>`), a re-import replaces the cells it wrote and keeps the ones a person sculpted since. The doc example goes from samples to source tiles in a content folder. No tool or agent surface yet: one comes when a game asks.

**Still to do.** Everything else: far heightfields drawn (they stream and sample, but the render
feature stops at its last range) and their baked thumbnails, bushes that slow (`CollisionClass::Soft`), the plugin that registers
the kinds and adds the render feature, layers as assets with material, texture and physics
material references (layers have maps and a material draws them, MAT-10, but nothing loads
them from assets), compressed layer maps, the virtual texture, ground-cover meshes from cooked geometry assets and their LODs, captured surface and density views (only the level and weights views are drawn), `FoliageRemoved` as a replicated server event (P4m), the `foliage.remove` tool, bending persistent foliage, and the stroke row on reference hardware (TERR-37 brought a 32-dab stroke to 5.0 to 5.6 ms on a 4-core container, 11.2 ms on one core). For drawing: hero-detail tiles at their own density, the drawn debug
views but the level view, the plugin that adds the feature to a client, golden views. For splines: Bézier curves, authored junction templates and bridges, `WaterBody` input
from rivers, cluster meshes from the road chunks, and the spline asset with its incremental
re-cook.

## Purpose and scope

Terrain and foliage is the ground and everything that grows on it: a streamed heightfield
spanning the whole world with virtual-texture shading, mesh patches for caves, cliffs and
overhangs, splines (roads, rivers, rail) that cut into and conform to the ground, and a
GPU-driven scatter system that places everything from grass blades to whole forests. It owns the
data model artists and generators write to, the cooked runtime tiles, the render features that
draw them, and the exports other systems need (colliders, nav input, surface types).

**In scope**

- Heightfield tiles (per world-partition cell) with quadtree/clipmap LOD and seamless stitching.
- Terrain virtual texture (RVT-class): runtime-composited material layers cached in a page atlas.
- Sculpt/paint data model: height, layer weights, holes, with an undoable brush-stroke log.
- Layered terrain materials (up to 16 layers per world, 4–8 blended per pixel) with height-based blending.
- Holes and mesh patches for caves, tunnels, overhangs and cliff faces.
- Spline roads, rivers and paths conformed to terrain (height flattening, layer painting, mesh extrusion, junctions).
- Foliage types and scatter: instanced, GPU-driven, from grass (dense, procedural at runtime) to trees (authored placements; impostors baked by geometry).
- Procedural placement rules for density (slope, height, layer weight, distance to roads, biome mask, noise).
- Interaction: trampling/bending of grass by characters and vehicles, cut/burned foliage state.
- Persistent surface marks (tyre tracks, scorch) that vfx stamps: stored per cell and recomposed into virtual-texture pages.
- Exports: heightfield colliders whose per-quad physics materials carry the `SurfaceType` for audio, VFX and tyres; nav area flags and road lane metadata.

**Out of scope (owned elsewhere)**

- Terrain shading internals (BSDF, shader permutations): [materials-shaders](../rendering/materials-shaders.md); we supply a terrain material domain's inputs.
- Collision engine: [physics](../simulation/physics.md) consumes our tiles, converted to its `HeightfieldDesc`, as heightfield colliders.
- Cell streaming decisions: [world-partition](world-partition.md); terrain registers a `CellPayloadKind`.
- Macro terrain shape, erosion and biome generation: [procedural-generation](procedural-generation.md) writes into our data model.
- Water surfaces and rendering of rivers/lakes: [environment](../rendering/environment.md); we carve beds and provide river splines.
- Wind simulation: [time-weather](time-weather.md) owns `WindField`; we consume it on the GPU through environment rendering (see Integration points).
- Editor brush UI: world-editor (studio).
- Decals and the choice of mark: [vfx](../rendering/vfx.md) owns decals and stamps the persistent ones into our virtual texture.
- Impostor baking and rendering: [geometry](../rendering/geometry.md) is the only impostor baker; terrain bakes none.

## What to build

1. **Heightfield tile format**: 129 × 129 `u16` heights per 128 m cell (1 m spacing, 1 sample shared on edges) with a per-tile height offset and scale (`f32`), giving 1.5 mm vertical precision over a 100 m range; finer 0.25 m detail tiles (513²) for authored hero areas.
2. **Terrain LOD**: GPU quadtree selection over tiles with continuous geomorphing (CDLOD, Strugar 2010) and crack-free edges; far terrain from merged HLOD heightfields at 4/16/64 m spacing.
3. **Terrain virtual texture**: material layers composited on the GPU into a page cache (albedo, normal, ORM, 128² pages with 4-texel borders), feedback-driven page requests, invalidation when paint, roads or vfx-stamped persistent marks change.
4. **Layer system**: `TerrainLayer` assets (material reference, physical material with its surface type, tiling, height-blend params); weight maps per tile (up to 8 layers per tile, packed 4 per RGBA8 texture, sorted by weight).
5. **Holes and mesh patches**: hole mask bit per quad; `TerrainPatch` mesh assets (cave mouths, overhangs) that blend normals and material at the seam using the virtual texture.
6. **Spline roads** (`SplineRoad`): centripetal Catmull-Rom/Bezier splines with width profile, banking, kerbs, lanes metadata; deformation of heights (flatten with falloff), layer painting along the road, mesh extrusion from road profile assets, intersections from junction templates.
7. **River and path splines**: same spline core; rivers carve beds and emit `WaterBody` input to environment rendering; footpaths paint layers only.
8. **Foliage types**: `FoliageType` assets (mesh LOD chain or procedural grass card, density, scale range, alignment to normal, wind response, collision class, cull distance, shadow mode, interaction response).
9. **Scatter rules**: `ScatterRule` assets mapping per-layer weight, slope, altitude, biome mask, distance-to-spline, noise and exclusion zones to a density; evaluated at cook time for persistent foliage and at runtime on the GPU for grass/ground cover.
10. **GPU scatter (runtime)**: compute pass that generates ground-cover instances per visible tile from `ScatterRule`s with blue-noise point sets (Poisson-disc tiles), stable across frames and machines (seeded by tile ID), written into indirect draw buffers.
11. **Persistent foliage instances**: cooked per-cell instance lists (trees, bushes, rocks) with stable IDs, used for collision, destruction (felling), replication of removed instances and geometry's impostors.
12. **Interaction field**: low-resolution displacement texture around players and vehicles (64 m window, 0.25 m texels) that bends grass and records trails; decays over 20 s.
13. **Collision export**: `HeightfieldTile` → physics heightfield collider per cell with per-quad physical material indices and holes; foliage collision classes (trees solid, bushes soft, grass none).
14. **Nav export**: per-cell area flags (road, sidewalk, grass, steep, water) and road lane metadata, cooked as asset data that [navigation](../game-ai/navigation.md) reads with no crate edge; its triangles come from the cooked tiles and colliders.
15. **Surface-type map**: per-quad dominant surface (asphalt, dirt, grass, mud, snow...) carried by the physics material on our colliders, where tyres, footsteps, impacts and AI read it; `surface_at` serves tools.
16. **Edit data model**: brush stroke log (sculpt, smooth, flatten, erode-lite, paint, hole) applied to source tiles, stored as patches for undo and collaboration; region re-cook on change.
17. **Cook processors** (`euc_terrain_cook`): tile cook (heights, weights, holes, normals), HLOD heightfields, foliage instance bake, virtual-texture source prep, collision/nav exports, and the [time-weather](time-weather.md) `ShelterMask` blob (`SHLT`: 1 m sky exposure under terrain, canopy and the cell's placed geometry, and puddle capacity from curvature and road camber), written to time-weather's exported layout.
18. **Render features**: terrain, ground-cover and foliage `RenderFeature` implementations registered with the renderer.
19. **Diagnostics**: tile/page residency, VT feedback misses, instance counts per type, scatter GPU time, debug views (LOD levels, layer weights, surface types, density heatmap).
20. **Agent surface**: sample height/normal/surface, list layers and foliage types, apply brush strokes and scatter rule edits in editor sessions, request region re-cook, density reports.

## How it works

### Data flow

```mermaid
flowchart LR
    subgraph Authoring
      PG[procgen: macro shape,<br/>erosion, biomes] --> SRC[Source tiles<br/>height, weights, holes]
      ED[world-editor brushes] --> SRC
      SP[Spline roads/rivers] --> SRC
      SR[ScatterRules + FoliageTypes]
    end
    SRC --> CK[euc_terrain_cook]
    SR --> CK
    CK --> TT[Cooked tile payloads<br/>per cell]
    CK --> FI[Persistent foliage<br/>instance lists]
    CK --> HL[HLOD heightfields]
    TT -->|CellPayloadKind| WP[world-partition streaming]
    FI --> WP
    WP --> RT[Runtime: GPU tile pool,<br/>VT page cache, instance buffers]
    RT --> RF[Render features]
    RT --> PH[Physics heightfield colliders]
    RT --> NV[Nav tile input]
    RT --> SQ[Height and surface sampling]
```

### Heightfield and LOD

Each world-partition L0 cell owns one heightfield tile. Cooked tiles hold quantised heights,
packed layer weights, a hole bitmask and a precomputed normal map (oct-encoded RG8). On the GPU,
tiles live in a **tile pool** texture array (default 1,024 slots of 129² R16) indexed by a tile
table, so the terrain draw is one indirect dispatch regardless of tile count.

Rendering uses **CDLOD**: a quadtree over the resident tiles is traversed on the GPU each frame
per view (main, shadow cascades/VSM pages); nodes are selected by distance ranges with a morph
zone where vertices blend to the parent grid, so no cracks or popping appear. Leaf nodes draw a
shared 32 × 32 grid mesh that samples height in the vertex (or mesh) shader. Beyond the L0 load
radius, merged HLOD heightfields (4, 16, 64 m spacing) from L2–L7 cells continue the quadtree to
the horizon, so mountains 30 km away are still geometry, not a skybox.

Camera-relative rendering: tile origins are `WorldPos`; per frame the renderer receives tile
origins relative to the local origin (`f32`), so precision holds anywhere in the world.

### Terrain virtual texture

Blending 8 layers with height-blend per pixel at 4K is too expensive to repeat every frame, so
terrain shading reads from a **runtime virtual texture**: a page cache (default 8,192² per
channel group: albedo+height, normal, ORM) indexed by a page table covering the world at 1–2
texels per cm near the camera down to 1 texel per metre far away.

1. The terrain pass writes VT feedback (page ID and mip) into a low-resolution buffer (1/16 screen).
2. A compute pass compacts unique requests; the CPU (or GPU in v2) ranks by mip and age.
3. Missing pages are **composited on the GPU**: draw the layers' materials with weight maps,
   road and path paint and stored persistent marks for that page's world rectangle into the cache
   (≤ 64 pages per frame).
4. Page table updates are applied before the next frame's terrain pass; missing pages fall back to the
   nearest resident coarser mip.

Paint, road or mark edits invalidate the affected page rectangle. The VT itself
(`VirtualTexture`) is owned by the [renderer](../rendering/renderer.md); terrain is a producer
that implements the page composition callback.

**Persistent marks.** [vfx](../rendering/vfx.md) owns decals and decides which marks persist
(tyre tracks, scorch). It stamps them into the terrain VT through the renderer's `VirtualTexture`
(no crate edge to us). Terrain stores the stamps per cell, saves them with the cell's persistence
patches, and recomposes them when a page is rebuilt, so marks survive page eviction and cell
reloads.

### Splines

Roads, rivers and paths share one spline core: a sequence of control points in `WorldPos` with
per-point width, bank and profile. Cooking a road:

1. Sample the spline at 0.5 m intervals; compute a ribbon with width + shoulder falloff.
2. **Height conform**: write target heights into affected source tiles with a smoothstep
   blend over the falloff (road always wins over sculpt; order by road priority at junctions).
3. **Paint**: write the road's layer (asphalt) and shoulder layer (gravel) weights.
4. **Mesh**: extrude the road profile asset along the spline for kerbs, markings and barriers,
   chunked per cell; junction templates are placed at spline intersections and stitched.
5. **Metadata**: lane count, speed, direction and surface go into the cell payload for
   [navigation](../game-ai/navigation.md)'s `LaneGraph` build and [population](../game-ai/population.md)'s traffic.

Splines are re-cooked incrementally: only cells whose ribbon bounds changed are rebuilt.

### Foliage and scatter

Two tiers with one data model (`FoliageType` + `ScatterRule`):

| Tier | Examples | Where placed | Persistence | Collision |
|---|---|---|---|---|
| Ground cover | Grass, flowers, small stones, leaf litter | Runtime GPU scatter per visible tile | None (regenerated, deterministic) | None |
| Persistent | Trees, bushes, rocks, hedges | Cook-time scatter + hand placement | Stable instance IDs per cell | `Solid` types: the shape the game gives (TERR-44). `Soft` has no effect yet |

**Ground cover** is generated per frame-visible tile into GPU instance buffers: a compute pass
reads a precomputed Poisson-disc point tile (64 × 64 m, ~16k points, toroidal), jitters by tile
seed, evaluates each rule's density function from layer weights, slope and biome mask, and
keeps a point if `hash(point_id, rule) < density`. Results are cached per tile until the tile
leaves a ring, then regenerated when it re-enters. Because the inputs are the cooked tile and a
seed, two machines produce the same grass, which matters for competitive fairness (grass that hides
a player must exist on every client). Distance-based density thinning fades instances out
(scale-down plus dither) between 60 % and 100 % of cull distance.

**Persistent foliage** is cooked: the cook runs the same rules (CPU, deterministic) plus artist
placements, removes overlaps with a per-type radius, and stores per-cell instance lists
(position offset `f32` from cell centre, quantised rotation and scale, type index, stable
`u32` ID). At runtime each instance list is uploaded to the GPU scene as instance data handled
by [geometry](../rendering/geometry.md)'s instancing and culling; distant trees switch to
geometry's octahedral impostors and then to the cell HLOD.

**Interaction**: an interaction field (R8G8 displacement, 256² texels centred on the camera) is
written each frame by character and vehicle footprints; grass vertex shaders bend by it and it
decays over ~20 s. Felled trees and cut bushes are recorded as removed instance IDs in the cell's
persistence patches and, in multiplayer, replicated as server events.

### Collision, nav and surface exports

- **Collision**: with the `physics` feature, the terrain payload kind makes a height field in
  [physics](../simulation/physics.md) from the cooked tile (same quantised heights, holes as missing quads, a material
  per quad), prepared on a job when the cell is staged and inserted as it goes live. Trees and
  rocks are the parts of a second static batch per cell, a capsule, a ball or a convex hull each, with the shape that
  the game registered for the type (TERR-44). A removed instance's part leaves the batch in the tick of its removal. Server builds load only these exports.
- **Navigation input**: per-cell area flags and road lane metadata are cooked as asset data that
  the nav tile builder reads (no crate edge); we never build nav ourselves.
- **Surface types**: the dominant layer per 1 m quad gives the quad's `PhysicsMaterial`,
  the one with that layer's `surface` (physics's `SurfaceType`). Queries report the quad's
  material, and the friction and restitution of a contact are that quad's (PHYS-83).

### Height sampling on CPU

Some systems need ground height without physics (procgen validation, cooks, editor tools).
`Terrain::sample` reads resident cooked tiles and interpolates over the two triangles of
each quad, split along the diagonal from `(i + 1, j)` to `(i, j + 1)` (an exact
match to the rendered triangles at LOD 0 and to the collider); for non-resident cells it falls back to
the HLOD heightfield and reports the reduced precision in the result.

### Threading and memory

- Tile activation (GPU upload staging, collider creation) runs as `Background` jobs from the cell
  payload callbacks; GPU-side work is render-graph passes (`terrain.cdlod_select`,
  `terrain.vt_compose`, `foliage.scatter`, `foliage.cull` via geometry).
- CPU memory: a streamed cell's terrain under the cell arena's tag (`MemTag::World`), reported by
  payload kind; terrain kept on the heap under `MemTag::WorldTerrain` (`World.Terrain`, a child of
  `World`) (TERR-33). GPU memory accounted through the renderer's budget.
- No per-frame CPU allocation: VT requests and scatter dispatch use frame arenas.

## Public API sketch

Canonical names owned here: `Terrain`, `HeightfieldTile`, `TerrainLayer`, `FoliageType`,
`ScatterRule`, `SplineRoad`. Others are local to `euc_terrain`.

```rust
// ---------- Terrain resource ----------
/// World-level resource: resident tiles, layer table, foliage type table, spline set.
pub struct Terrain { /* tile table, layer registry, GPU handles via render feature */ }
impl Resource for Terrain {}

impl Terrain {
    /// Bilinear height at a world position. Never blocks; reports precision used.
    pub fn sample(&self, pos: WorldPos) -> TerrainSample;
    /// Batched variant for procgen and tools; writes NaN-free results or `Missing`.
    pub fn sample_batch(&self, positions: &[WorldPos], out: &mut [TerrainSample]);
    pub fn surface_at(&self, pos: WorldPos) -> Option<SurfaceType>;
    pub fn tile(&self, cell: CellId) -> Option<&HeightfieldTile>;
    pub fn layers(&self) -> &[TerrainLayer];
    pub fn foliage_types(&self) -> &[FoliageType];
    /// Mark a foliage instance removed (felled tree); recorded in cell persistence.
    pub fn remove_foliage_instance(&mut self, id: FoliageInstanceId, cmds: &mut Commands);
}

#[derive(Clone, Copy, Debug)]
pub struct TerrainSample {
    pub height_m: f64,
    pub normal: Vec3,
    pub layer: Option<TerrainLayerId>,
    pub precision: SamplePrecision, // Tile, Hlod(spacing_m), Missing
}

// ---------- Tiles ----------
/// Cooked, immutable at runtime. 129x129 quantised heights for an L0 cell.
pub struct HeightfieldTile {
    pub cell: CellId,
    pub resolution: u16,             // 129 or 513 (hero detail)
    pub height_offset_m: f32,        // relative to cell base height (f64 in CellRecord)
    pub height_scale_m: f32,         // metres per u16 step
    pub heights: Box<[u16]>,
    pub weights: Box<[[u8; 4]]>,     // up to 8 layers via 2 planes
    pub layer_ids: [TerrainLayerId; 8],
    pub holes: BitBox,               // one bit per quad
}

impl HeightfieldTile {
    pub fn height_at_local(&self, x_m: f32, z_m: f32) -> f32;
}

// ---------- Colliders (feature `physics`) ----------
/// How the ground is put into physics: a material for each layer, a collision layer, a user tag.
/// The payload kind builds the height field from the tile; the tile hands out no physics type.
pub struct TerrainColliders { /* private */ }
impl TerrainColliders {
    pub fn from_layers(layers: &[TerrainLayer], materials: &MaterialTable) -> Result<Self, TerrainError>;
    pub fn with_material(self, layer: TerrainLayerId, material: PhysicsMaterialId) -> Self;
    pub fn with_foliage(self, foliage: FoliageColliders) -> Self;
}
/// The solid part of a foliage type at scale 1, its foot at the origin, y up (TERR-44).
pub enum FoliageShape {
    Trunk { radius_m: f32, height_m: f32 },
    Ball { radius_m: f32, middle_m: f32 },
    Hull(Arc<ConvexHull>),
}
/// Which foliage types are solid, and how. `check` holds the shapes against the world's types.
pub struct FoliageColliders { /* private */ }
impl FoliageColliders {
    pub fn with_shape(self, id: u16, shape: FoliageShape, material: PhysicsMaterialId) -> Result<Self, TerrainError>;
    pub fn check(&self, types: &[FoliageType]) -> Result<(), TerrainError>;
}
/// The resource that says which trees and rocks are in physics.
pub struct StreamedFoliage { /* private */ }
impl StreamedFoliage {
    pub fn instance_of(&self, body: BodyHandle, part: u32) -> Option<FoliageInstanceId>;
}
pub fn register_payload_kinds_with_colliders(
    activation: &mut Activation, grid: GridDesc, colliders: TerrainColliders,
) -> Result<(), WorldError>;

// ---------- Layers ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct TerrainLayerId(u16);

#[derive(Asset, Reflect)]
pub struct TerrainLayer {
    pub id: TerrainLayerId,
    pub name: String,
    pub material: AssetRef<Material>,        // terrain material domain (euc_materials)
    pub surface: u16,                        // the value of physics's SurfaceType, which finds the layer's PhysicsMaterial
    pub tiling_m: f32,
    pub height_blend_contrast: f32,
    pub accepts_wetness: bool,
    pub accepts_snow: bool,
}

// `SurfaceType` is owned by euc_physics (`PhysicsMaterial.surface`); `surface_at` returns its value.

// ---------- Foliage ----------
#[derive(Asset, Reflect)]
pub struct FoliageType {
    pub id: u16,                             // its place in the world's table, for good
    pub name: String,
    pub tier: FoliageTier,                   // GroundCover, Persistent
    pub mesh: FoliageMesh,                   // LodChain(AssetId) or GrassCard { .. }
    pub scale_range: (f32, f32),
    pub align_to_normal: f32,                // 0 = upright, 1 = fully aligned
    pub cull_distance_m: f32,
    pub collision: CollisionClass,           // None, Soft, Solid
    pub wind: WindResponse,                  // stiffness, branch/leaf frequencies
    pub shadows: ShadowMode,
    pub interaction: bool,                   // bends in interaction field
    pub min_spacing_m: f32,
}

#[derive(Asset, Reflect)]
pub struct ScatterRule {
    pub foliage: AssetRef<FoliageType>,
    pub density_per_m2: f32,
    pub layer_weights: SmallVec<[(TerrainLayerId, Curve); 4]>,
    pub slope_deg: Curve,
    pub altitude_m: Curve,
    pub biome_mask: Option<AssetId>,
    pub spline_distance: Option<(SplineKind, Curve)>, // e.g. no trees within 6 m of roads
    pub noise: Option<NoiseDesc>,                      // euc_math noise parameters
    pub seed: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct FoliageInstanceId { pub cell: CellId, pub index: u32 }

// ---------- Splines ----------
#[derive(Asset, Reflect)]
pub struct SplineRoad {
    pub kind: SplineKind,                    // Road, River, Path, Rail
    pub points: Vec<SplinePoint>,
    pub profile: AssetId,                    // extrusion profile mesh
    pub lanes: SmallVec<[LaneDesc; 6]>,
    pub surface_layer: TerrainLayerId,
    pub shoulder_layer: Option<TerrainLayerId>,
    pub flatten_falloff_m: f32,
    pub priority: i16,
}

#[derive(Reflect, Clone, Copy)]
pub struct SplinePoint { pub pos: WorldPos, pub width_m: f32, pub bank_rad: f32 }

// ---------- Editing (feature "editor") ----------
#[cfg(feature = "editor")]
pub trait TerrainEditor {
    fn apply_stroke(&mut self, stroke: &BrushStroke) -> Result<Patch, TerrainError>;
    fn undo(&mut self, patch: &Patch) -> Result<(), TerrainError>;
    fn recook_region(&mut self, bounds: DAabb) -> CookRequest;
}

#[derive(Reflect, Clone)]
pub struct BrushStroke {
    pub op: BrushOp,                          // Raise, Lower, Smooth, Flatten{h}, Paint{layer}, Hole{on}, Erode
    pub samples: Vec<(WorldPos, f32)>,        // centre + pressure along the stroke
    pub radius_m: f32,
    pub falloff: f32,
    pub strength: f32,
}

// ---------- Plugin ----------
/// Registers the CellPayloadKind, render features and cook processors.
pub struct TerrainPlugin { pub server: bool }
impl EnginePlugin for TerrainPlugin { /* build(&self, app: &mut App) */ }

#[derive(thiserror::Error, Debug)]
pub enum TerrainError {
    #[error("tile for cell {0:?} not resident or not editable")]
    TileUnavailable(CellId),
    #[error("too many layers in tile {cell:?}: {count} > 8")]
    TooManyLayers { cell: CellId, count: usize },
    #[error("invalid spline {0}: {1}")]
    BadSpline(AssetId, String),
}
```

## Data formats and schemas

- **Source tiles** (version control): per cell, `height.r32f.zst` (32-bit float heights, 129² or
  513²), `weights.layers.zst` (one `u8` plane per used layer plus layer ID list), `holes.bits`,
  and `meta.ron` (`{cell, layers, procgen_source?, last_stroke_hash}`). Float source avoids
  re-quantisation drift across edits; quantisation happens only at cook. As built (TERR-20,
  version 1, little-endian), each cell is a folder `<x>_<y>`. The two `.zst` files are a header
  (magic `MTSH` or `MTSW`, version `u16`, resolution `u16`; the weights then the layer count
  `u16` and ids `[u16]`), the raw length `u32`, a block count `u32`, each block's compressed size
  `u32`, and the blocks: zstd frames (level 9) of 64 KiB of raw bytes each, so every frame's
  window stays within what `euc_compress` decodes. The heights' raw bytes are the `f32` bits
  split into four byte planes; the weights', the layer planes in order. `holes.bits` (magic
  `MTSB`, version, resolution, the flags as bits, lowest first) is written only for a tile with
  hole flags. `meta.ron` is `(version, cell: (x, y), resolution, layers, procgen_source,
  last_stroke_hash, height_blake3, weights_blake3, holes_blake3)`, the stroke hash being 64 hex
  digits of BLAKE3 over the history's `MTED` log and the other three the BLAKE3 of each file's
  bytes (`holes_blake3` is `None` exactly when there is no `holes.bits`; added in place to
  version 1 by TERR-31 before any project held tiles). A save writes the meta last, and the
  reader refuses a cell whose files do not match it before decoding them.
  Exact layout: `euc_terrain_cook/src/source_files.rs`.
- **Brush stroke log**: RON list of `BrushStroke` per editing session, kept for collaboration
  replay and as the undo stack's persistent form; squashed into source tiles on save. As built
  (TERR-12, TERR-25) it is the binary `MTED` edit log, version 1, or 2 when an edit erodes
  (brush op 6 and edit tag 5); exact layout: `euc_terrain_cook/src/edit_log.rs`.
- **Cooked tile payload** (`CellPayloadKind` name `"terrain"`): `{magic "MTRT", version u16,
  resolution u16, cell u64, spacing f32, height_scale_log2 i8, layer_count u8, reserved u16,
  height_offset_steps i32, layer ids [u16; 8]}` + heights (`u16`, row-major),
  normals (oct RG8), weights (2× RGBA8 planes), holes bitmask, quad material
  indices; 218,168 B per 129² tile before zstd (weights alone are 133 KB), ≈ 60 KB after. A
  sample's world height is `(height_offset_steps + q) × 2^height_scale_log2` metres, so two tiles
  can store a shared edge sample as the same height (TERR-01; the exact layout is in
  `euc_terrain/src/format.rs`).
- **Foliage payload** (`"foliage"`): per cell, sorted by type then Morton order:
  `{type u16, offset [f32;3], rot QuantizedQuat (u32), scale u8 (log-encoded), flags u8}`
  = 20 B per instance. A dense forest cell (128 m, ~8,000 trees and bushes) ≈ 160 KB.
- **HLOD heightfields**: per L2+ cell, 129² at that level's spacing plus a baked albedo/normal
  thumbnail (VT mip tail). Impostor atlases per persistent foliage type are baked by
  [geometry](../rendering/geometry.md), not here.
- **Persistent marks**: per cell, a list of vfx stamps (decal asset, position, rotation, scale,
  age) in the cell's persistence patches; recomposed into VT pages on demand.
- **Spline assets**: RON source; cooked into per-cell mesh chunks (cluster meshes for geometry)
  and lane metadata `{lane_id, spline_id, s_start, s_end, width, direction, speed_limit_mps, kind}`.
- **Network**: removed foliage instances `FoliageRemoved {id: FoliageInstanceId}` as a reliable
  server event via [replication](../networking/replication.md); terrain shape is never networked
  (both sides load the same cooked data; content hash checked at join).

CVars owned:

| CVar | Default | Notes |
|---|---|---|
| `terrain.lod_ranges_m` | [32, 64, 128, 256, 512, 1024, 2048] | CDLOD ranges, scaled by quality tier |
| `terrain.morph_ratio` | 0.3 | Fraction of range used for geomorphing |
| `terrain.vt_pages_per_frame` | 64 | Composition cap |
| `terrain.vt_cache_size` | 8192 | Texels per side per channel group |
| `foliage.groundcover_distance_m` | 80 | Scaled by quality tier (40 Low, 120 Ultra) |
| `foliage.groundcover_density_scale` | 1.0 | Competitive mode clamps to fixed 1.0 for fairness |
| `foliage.interaction_window_m` | 64 | Interaction field size |
| `foliage.impostor_distance_m` | 400 | Persistent trees switch to impostors |

## Integration points

| Module | Terrain consumes | Terrain provides |
|---|---|---|
| [world-partition](world-partition.md) | `CellId`, `CellPayloadKind` (registers `"terrain"`, `"foliage"`, `"terrain_hlod"`), `OriginShift`, `SpatialQuery` | Per-cell payloads, HLOD heightfields for L2+ cells |
| [renderer](../rendering/renderer.md) | `RenderFeature` trait, `RenderGraph`/`PassBuilder`, `VirtualTexture`, `View`, `GpuScene` | Terrain, ground-cover and foliage render features; VT page composer |
| [geometry](../rendering/geometry.md) | Instancing and `CullingPass` for persistent foliage; `ClusterMesh` for road meshes and patches; impostor baking and rendering for foliage types | Instance data (`RenderInstance`) for trees/rocks; foliage meshes to bake impostors from |
| [materials-shaders](../rendering/materials-shaders.md) | `Material`, `MaterialDomain::Terrain`, `ShaderModule` | Layer inputs for the terrain domain and grass card shaders |
| [physics](../simulation/physics.md) | With the `physics` feature: static batches (`PreparedStaticBatch`), `euc_physics_format`'s `HeightField`, `PhysicsMaterial` (with its `SurfaceType`) | Each active leaf tile as a height field in a static batch of its own (TERR-03); each active cell's solid trees and rocks as one more (TERR-44) |
| [navigation](../game-ai/navigation.md) | — | No crate edge: cooked tiles, area flags and road lane metadata for `LaneGraph`, read as asset data |
| [procedural-generation](procedural-generation.md) | — (procgen depends on us) | `TerrainSource` (read view of source or cooked tiles), `TerrainSourceWriter` (cook-time writes of heights, weights and holes per cell region, with provenance; separate from `TerrainEditor`), `ScatterRule` evaluation API, `SplineRoad` creation |
| [time-weather](time-weather.md) | `ShelterMask` and its `SHLT` encoding, read by the cook alone (`euc_terrain_cook` to `euc_weather`; TERR-39) | `ShelterMask` cell blob in time-weather's `SHLT` layout, from our cook |
| [environment](../rendering/environment.md) | Global wind texture (`wind_volume` render-graph resource and the `env_wind()` shader function, through materials and the render graph; no crate edge back) | Heightfield for its shore cook (puddle capacity is time-weather's `ShelterMask`); river splines and bed heights for `WaterBody`; `accepts_wetness`/`accepts_snow` per layer |
| [vehicles](../simulation/vehicles.md), [audio-engine](../audio/audio-engine.md) (`euc_audio_world`), [vfx](../rendering/vfx.md) | — | Via data, no crate edge: they read `SurfaceType` from the physics materials on our colliders (`ImpactTable` keys) |
| [vfx](../rendering/vfx.md) (persistent marks) | Mark stamps written into our VT through the renderer's `VirtualTexture` (no crate edge) | Per-cell storage of the stamps, recomposed into VT pages and kept across cell reloads |
| [population](../game-ai/population.md) | — | No crate edge: biome tags for its cook-time habitat maps |
| [replication](../networking/replication.md) | — (no crate edge) | `FoliageRemoved` as a `Reflect` event that a gameplay-level adapter registers as a reliable server event |
| [asset-pipeline](../assets/asset-pipeline.md) | `Processor`, `CookRequest`, `DerivedDataCache` | `euc_terrain_cook` processors |
| world-editor (studio) | — (L6; its `EditorTool`s host our brushes) | `TerrainEditor`, `BrushStroke`, debug views |

**Interface requests**

- `euc_env_render` (accepted by environment, its What to build 16): upload `WindField` (from
  time-weather) to a global wind texture bound per frame, so foliage shaders read wind without
  `euc_terrain` depending on time-weather. The only edge between the two is the cook's, `euc_terrain_cook` to `euc_weather` (TERR-39).
- `euc_env_render` (answered, ENV-35): snow and wetness from `SurfaceWetness` are applied to the finished
  G-buffer by environment rendering; terrain writes what its layers' `accepts_wetness` and `accepts_snow`
  refuse, blended by weight, into the model word's parameter.
- `euc_memory`: add `MemTag::Terrain` (built as `MemTag::WorldTerrain`, `World.Terrain`, under
  `World`, for terrain kept outside cell arenas; TERR-33).
- `euc_renderer` (answered): `VirtualTextureSystem::create_runtime` registers terrain's
  `VtPageProducer` (`compose_pages`), and `stamp` queues vfx's persistent marks for the producer to
  store and recompose.
- `euc_physics` (answered): a cooked `HeightField` takes quantised `u16` heights with scale and
  offset, a hole bitmask and a material per quad (TERR-03).

## Performance budgets

Console baseline, 4K output with upscaling from 1440p internal unless stated.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Terrain GPU (CDLOD select + draw, main view) | ≤ 0.6 ms | 1.0 ms | GPU timestamp `terrain.draw` |
| VT feedback + composition | ≤ 0.4 ms | 0.8 ms | `terrain.vt_compose` |
| Ground-cover scatter + draw (80 m radius, dense meadow) | ≤ 1.2 ms | 2.0 ms | `foliage.scatter` + `foliage.draw` |
| Persistent foliage (trees) culling + draw, dense forest | ≤ 1.5 ms | 2.5 ms | `bench_forest_dense` (GPU timestamps of geometry's cull, the G-buffer and the impostors over `forest_dense` from its worst view) |
| Shadow passes share (terrain + foliage) | ≤ 1.0 ms | 1.5 ms | VSM page timestamps |
| CPU per frame (render feature extract + VT requests) | ≤ 0.2 ms | 0.4 ms | `euc.terrain.extract` span |
| Tile activation (upload staging + collider), per cell | ≤ 0.15 ms worker | 0.3 ms | `bench_tile_activation`; `euc.terrain.activate` span |
| `Terrain::sample` | ≤ 30 ns | 60 ns | `bench_sample` |
| `sample_batch` 10k points | ≤ 0.15 ms | 0.3 ms | `bench_sample_batch` |
| VT pages missing at 300 km/h (blurry terrain) | ≤ 1% of screen pixels for > 3 frames | 3% | `terrain.vt_miss_ratio` in `drive_300` |
| GPU memory (tile pool + VT cache + instance buffers) | ≤ 1.2 GB | 1.6 GB | renderer budget report |
| CPU memory (terrain, resident) | ≤ 300 MB | 450 MB | `TerrainMemory::read`: the `terrain`, `terrain_hlod` and `foliage` kinds' bytes in `WorldPartition::memory_report` plus `MemTag::WorldTerrain`'s reserved bytes; `measure_terrain_cpu_memory` (TERR-33) |
| Visible persistent foliage instances | 2M at target cost | — | `foliage.instances_visible` |
| Brush stroke apply (radius 50 m, 513² hero tile) | ≤ 8 ms | 16 ms | `bench_brush_stroke`: `TerrainDocument::apply` of a 32-dab stroke on the hero tile of `forest_hero_document`; `bench_brush_dab` one dab, `bench_brush_paint` a paint stroke (TERR-26); 5.0 to 5.6 ms on a 4-core container (TERR-37) |
| Region re-cook after stroke (one cell, incl. VT invalidation) | ≤ 1 s | 3 s | `bench_region_recook`: `TerrainDocument::recook` after one stroke on the hero tile (9 tiles and 9 foliage lists; VT invalidation is the render side's and not in it; TERR-26) |

Engine context: README §2.3 gives a 16 ms GPU frame at 60 fps; terrain + foliage together
(excluding shadows) target ≤ 3.7 ms, hard 6.3 ms, in the worst-case dense forest view.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `bevy_terrain` / community wgpu terrain renderers (study) | latest | Reference | Reading clipmap/quadtree and VT-style terrain on wgpu | Not built for streamed 200 km² worlds; no VT composition; API churn | Reference only; in-house CDLOD + VT from v1 because terrain is tightly bound to our tile pool and VT |
| `noise` (noise-rs) | latest stable (0.x) | 0 → 2 | Noise in scatter rule prototypes and editor brushes | Scalar, slow; not SIMD; not guaranteed bit-identical across platforms | Move to `euc_math` SIMD deterministic noise in v2 (needed for deterministic ground cover) |
| `fast_poisson` / in-house Bridson sampler | latest stable | 0 → 2 | Generating Poisson-disc point tiles at cook time | Fine for offline | Replace with in-house tileable blue-noise generator (toroidal, multi-class) in v2 for multi-type scatter |
| `rapier` heightfield (via `euc_physics`) | latest stable | 0 | Heightfield colliders in v1 (through physics wrapper) | Copies to `f32`; no per-quad material indices in older versions | Physics team adds quantised heightfield (interface request); terrain unchanged |
| `image`, `exr`, `tiff` | latest stable | 0 | Importing heightmaps from external tools. Built (APIPE-11): 16-bit greyscale PNG and RAW only, decoded by `euc_asset_pipeline` (`image`); EXR and GeoTIFF (`tiff` is not a dependency) are future work, filed when a game asks | Large GeoTIFFs load fully into memory | Add tiled streaming import in `euc_terrain_cook` for > 16k² inputs |
| `gdal` (bindings) | latest stable | 1 (tools only) | Real-world DEM/GIS import (reference terrain, road networks from OSM) | C++ dependency; MIT/X licence, large install | Keep tools-only behind a feature; never in runtime |
| `meshopt` | latest stable | 0 | Simplifying patches and road meshes | — | Keep |
| Gaea / World Machine / Houdini heightfields (external DCC) | current | External | Optional artist pipelines feeding source tiles | Commercial, not shipped | Import only; our procgen replaces most uses by P5 |
| Strugar CDLOD paper, Unreal RVT, Far Cry 5 terrain talks (GDC 2018) | — | Reference | Algorithms | — | Implement in-house |

Licences: all permissive (MIT/Apache-2.0/BSD/zlib); GDAL MIT/X, tools-only.

## Everything needed to be fully operational

- **Render features** registered with the renderer, with shadow-view support and debug views.
- **Terrain material domain** in [materials-shaders](../rendering/materials-shaders.md), plus grass card shaders (impostor shaders are geometry's).
- **Cook processors** for tiles, HLOD heightfields, foliage bakes, road meshes, VT source prep, collision and nav exports, all incremental by `ContentHash`.
- **Editor tools** (in world-editor (studio)): sculpt, smooth, flatten, paint, hole brushes; spline road/river editing; foliage paint and erase; scatter rule preview with live density heatmap.
- **Content**: starter layer library (12 layers: asphalt, concrete, dirt, gravel, grass ×2, mud, sand, rock ×2, snow, forest floor), 20 foliage types (grass ×4, flowers ×2, shrubs ×4, trees ×8, rocks ×2), road profiles (2-lane, 4-lane, dirt track, footpath), junction templates (T, cross, roundabout).
- **Test terrains**: `terrain_flat` (validation), `terrain_alpine` (steep slopes, caves), `terrain_city_roads` (dense road network), `forest_dense` (worst-case foliage), each 4 km² and deterministic from procgen seeds.
- **Server build** loading only collision, nav and surface data (`server` feature).
- **Docs**: rustdoc, `AGENT.md`, a guide for adding layers and foliage types.

### Definition of done (v1, P4)

- [ ] All 20 "What to build" items implemented behind the API in this doc.
- [ ] The P4 world frame uses this terrain with its roads conformed; `forest_dense` holds 2M visible foliage instances at target cost.
- [ ] No cracks or popping visible in `drive_300` and `fly_500` golden captures.
- [ ] Physics heightfield collision matches rendered LOD 0 surface within 1 cm.
- [ ] Ground cover gives the same instance set on two machines and GPU vendors with the same build, positions within 1e-4 m (competitive fairness).
- [ ] Editor brushes, splines and foliage tools work with undo and re-cook within budget.
- [ ] Agent surface registered and covered by contract tests.
- [ ] All perf budgets at hard-limit level.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Tile quantisation round-trip, bilinear sampling, holes, layer packing, spline sampling, brush ops | Height round-trip error ≤ 0.5 × quantisation step; coverage ≥ 90% |
| Property | Random tiles: `sample` equals rendered LOD-0 triangle interpolation; edges of adjacent tiles agree | Max error ≤ 0.1 mm at shared edges; zero mismatches |
| Property | Random brush strokes then undo → source tile bit-identical to original | 10k cases, zero diffs |
| Property | Road conform: height under road centreline equals spline height; bank within tolerance | Error ≤ 1 cm |
| Determinism | Ground-cover instance buffers for 100 tiles on two GPU vendors (and wgpu backends) | Identical instance sets (positions within 1e-4 m, same counts) |
| Determinism | Cook of `terrain_alpine` twice, 1 vs 8 machines | Bit-identical payloads |
| Integration | Physics: drop 1k spheres on random terrain points; rest height vs `sample` | Error ≤ 1 cm |
| Integration | Nav input from `terrain_city_roads` builds a nav mesh with road/sidewalk areas | Nav build succeeds; area flags present on ≥ 99% of road triangles |
| Golden | 30 fixed views across test terrains (incl. night with wetness) | Perceptual diff ≤ 0.5% |
| Perf | GPU and CPU budgets on `forest_dense` and `terrain_city_roads` | Hard limits block merge; > 5% regression blocks merge |
| Soak | 1-hour `drive_300`/`fly_500` loop | VT miss ratio within limit; no GPU memory growth > 1% |
| Fuzz | Cooked tile and foliage payload deserialisation, source tile import (PNG/EXR/GeoTIFF) | 1 CPU-hour per night, zero crashes |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton**: types from this doc, compile-only.
2. **Tile format and sampling**: quantisation, cooked payload writer/reader, `sample`/`sample_batch`. Gate: unit + edge-agreement property tests; fuzz target.
3. **Cell payload kinds** (`terrain`, `foliage`, `terrain_hlod`) with world-partition fake IO. Gate: activation budget bench.
4. **Physics collider export**: the ground (TERR-03), trees and rocks (TERR-44). Gate: sphere-drop integration test.
5. **CDLOD render feature** (tile pool, GPU quadtree, morphing). Gate: crack-free golden views, GPU budget.
6. **Layers and weight maps**, direct shading first (no VT). Gate: golden views.
7. **Virtual texture composer** on the renderer's `VirtualTexture`. Gate: VT budgets and miss ratio in `drive_300`.
8. **Splines**: core sampling, height conform, paint, mesh extrusion, junctions, lane metadata. Gate: road conform property test.
9. **Persistent foliage**: cook-time scatter, instance payloads, geometry instancing and geometry-baked impostors. Gate: `forest_dense` perf.
10. **Ground-cover GPU scatter** with deterministic hashing. Gate: cross-vendor determinism test.
11. **Interaction field and foliage removal** (+ replication event).
12. **Nav and surface exports**. Gate: nav integration test.
13. **Editor data model** (strokes, undo, re-cook) then editor tools (separate world-editor tasks).
14. **Agent surface and debug views**.

### Context to give agents

- This doc; world-partition `CellPayloadKind` and `OriginShift`; renderer `RenderFeature`,
  `VirtualTexture`; geometry instancing API; physics `Collider` API; materials terrain domain.
- For GPU tasks: the "Heightfield and LOD" and "Terrain virtual texture" subsections verbatim plus
  the CDLOD paper summary from engine-mcp's spec search.

### Invariants to put in every prompt

1. CPU `sample` at LOD 0, the physics collider and the rendered LOD-0 surface agree within 1 cm.
2. Ground cover is a pure function of cooked tile data, rule assets and tile seed (no frame time, no camera-dependent RNG).
3. Tile edges are bit-identical between neighbours (shared edge samples are written once at cook).
4. Source tiles stay `f32`; quantisation happens only in the cook.
5. No per-frame CPU allocation in render features; scatter and VT requests use frame arenas.
6. Competitive modes never let a quality setting remove foliage that can hide a player (density and distance clamps).
7. `euc_terrain` never stores physics or renderer types; it hands over descriptors. The `physics` feature's payload kind is the one place that holds a prepared batch and its handle.

### Known traps for agents

- Using `f32` world positions for tiles far from the origin (precision loss at 50 km); always `WorldPos` plus local offsets.
- Floating-point ops in GPU scatter that differ across vendors (fused multiply-add, `pow`, transcendental functions); use integer hashing and fixed-point for the keep/discard decision.
- Recomputing VT pages every frame because invalidation rectangles are too large.
- Painting more than 8 layers into a tile silently; must error (`TooManyLayers`) and the editor must show it.
- Testing only on flat terrain; slope- and cave-specific bugs only appear on `terrain_alpine`.

### Human review required

- Tile and payload format changes, scatter determinism rules, competitive foliage clamps, budget changes.

## Agent surface

Registered under `terrain.` and `foliage.`. Reads need `world.read`. `terrain.apply_stroke`,
`terrain.undo`, `terrain.spline_create` and `terrain.recook` change or cook assets and need
`asset.write`; `foliage.remove` needs `world.write`; `terrain.capture_debug_view` needs `capture`.
Edit commands need an editor or headless session.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `terrain.sample` | `{points: [[f64;3]]}` | `[{height_m, normal, layer, surface, precision}]` | None |
| `terrain.layers` | — | `[{id, name, material, surface, physics}]` | None |
| `terrain.tile_info` | `{cell}` | `{resolution, layers, holes_count, bytes, resident}` | None |
| `terrain.apply_stroke` | `BrushStroke` JSON | `{patch_id}` | Edits source tiles (undoable) |
| `terrain.undo` | `{patch_id}` | `{ok}` | Reverts patch |
| `terrain.spline_create` | `SplineRoad` JSON | `{asset_id}` | Creates spline asset, queues re-cook |
| `terrain.recook` | `{bounds}` | `{cook_request_id}` | Queues cook |
| `foliage.types` | — | `[{name, tier, cull_distance_m, collision}]` | None |
| `foliage.density_report` | `{bounds, resolution_m}` | Grid of instances/m² per type | None |
| `foliage.rule_preview` | `{rule: ScatterRule JSON, bounds}` | Instance count and heatmap image ref | None |
| `foliage.remove` | `{id}` | `{ok}` | Removes instance (server-authoritative in multiplayer) |
| `terrain.capture_debug_view` | `{view: "lod" or "weights" or "surface" or "density", camera}` | Image artifact ref | Renders an image |

Invariants exposed via `surface.invariants {namespace: "terrain"}`: the seven invariants above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P4 | CDLOD tiles, 8-layer weights, VT composition with persistent marks, splines with junction templates, persistent and GPU ground-cover foliage, geometry-baked impostors, collision/nav/surface exports, editor data model | P5/P6 worlds exceed GPU budget in dense forests, or GPU scatter determinism fails cross-vendor |
| v2 | P5–P6 | Mesh-shader terrain path, GPU-driven VT request ranking, deterministic SIMD noise in `euc_math`, fully virtualised foliage via geometry clusters (Nanite-style foliage with alpha-free geometry), snow/mud deformation fields (persistent tyre tracks) | Flagship world (200 km²) exceeds tile pool or VT memory; need for voxel caves |
| v3 | P7 | Sparse voxel/SDF terrain patches for caves and destruction-carved craters, streaming hero-detail displacement (micro-displacement on GPU), procedural material layer synthesis (procedural-generation), seasonal foliage states driven by time-weather | — (10-year target) |

## Risks and open questions

- **Cross-vendor GPU determinism** of ground cover. Mitigation: integer hashing and fixed-point
  decisions; if still not identical, competitive modes generate gameplay-relevant ground cover
  (tall grass that hides players) on the CPU at cook time as persistent foliage.
- **VT thrash at high speed.** Mitigation: velocity-aware mip bias and prefetch of pages along the predicted path from world-partition sources.
- **8-layer-per-tile limit** may be too low for artists. Mitigation: editor warning plus automatic merge of weakest layer; measure in P4 content.
- **Heightfields cannot represent overhangs.** Mitigation: mesh patches in v1, SDF patches in v3.
- **Road junction complexity** (ramps, multi-level interchanges). Mitigation: junction templates and hand-authored overrides; procgen road networks from P4 (procgen v1).
- **Open question**: should river and lake water bodies be authored here (as splines) or in environment rendering? Lean: splines here, `WaterBody` there, linked by asset ID.
- **Decals and surface marks: decided.** vfx owns decals and stamps persistent marks (tyre tracks, scorch); terrain stores them and recomposes them into its VT. Needs the renderer's VT stamp queue (interface request).

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| TERRAIN-D1 | One heightfield tile per L0 cell, 1 m spacing, `u16` quantised | Streams with world partition; 1.5 mm precision over 100 m; small payloads | Global clipmap from one huge heightmap (not streamable at 200 km²) |
| TERRAIN-D2 | CDLOD with geomorphing | Crack-free, pop-free, simple GPU traversal | Geo-clipmaps (wasteful for non-square streaming), ROAM (CPU heavy) |
| TERRAIN-D3 | Runtime virtual texture for layer shading | Constant shading cost regardless of layer count; roads and decals baked in | Per-pixel blending of all layers every frame (too costly at 4K) |
| TERRAIN-D4 | Two foliage tiers with one data model | Ground cover can be infinite and free of storage; trees need IDs for collision, destruction and networking | All foliage cooked (huge payloads); all procedural (no persistence) |
| TERRAIN-D5 | Deterministic integer-hash scatter | Same grass on every client for fairness and replays | Per-frame random scatter |
| TERRAIN-D6 | Splines modify source tiles at cook, not runtime | Runtime stays simple; roads and terrain always agree | Runtime road deformation (costly, collision mismatches) |
| TERRAIN-D7 | Descriptors to physics/renderer, not owned types | Keeps peer L3 dependencies trait-only, as README §7.1 requires | Storing physics handles in tiles |
