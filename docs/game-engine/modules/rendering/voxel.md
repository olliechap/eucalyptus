# Voxel meshes (`euc_voxel`)

| | |
|---|---|
| Created | 2026-10-19 |
| Author | Claude Opus 5.5 |
| Last updated | 2026-11-29 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | rendering |
| Layer | L3 World and systems |
| Crate(s) | `euc_voxel`; `euc_voxel_data` (L1, shared: the data model, height fields, chunks, edits and their encoding, with no renderer type, so a dedicated server links it; `euc_voxel` re-exports it, VOX-08a); `euc_voxel_bake` (the bake processor, tool side: tools and the cook farm link it, a game never does); `euc_voxel_net` (L4, shared: replicated edits on replication's RPCs and events, with no renderer type, VOX-08d) |
| Depends on | [renderer](renderer.md) (peer: `MeshData`, the mesh pool, `GpuScene::set_geometry`), [materials-shaders](materials-shaders.md) (peer: the pixel material is a material graph), [replication](../networking/replication.md) (`euc_voxel_net` only: RPCs, events, relevance) |
| Used by | Games that show pixel art in 3D; the first was a 2D game's voxel view, in its own repository |
| Phase first needed | Built ahead of need for a 2D game; v2 when a game edits voxels at run time |
| Status | Design |

## Implementation status

**Done.** v1 is built in `euc_voxel`. `HeightField` gives each pixel of an image region a column height in steps, or a hole; it is built per pixel (`from_fn`), per cell of a tile grid (`from_cells`) or from an image's alpha (`from_alpha`). `heightfield_mesh` turns it into `MeshData`: tops of one height merge into greedy rectangles, walls appear only where neighbouring columns (or a column and a hole) differ and merge into runs along each edge, and `VoxelParams::bottom` closes each column, so a closed field is watertight. There are no vertex colours: `UvMap` places the field in a texture, tops sample their own pixels and a wall repeats the pixel row or column it rises from. `pixel_material` is an opaque surface material that samples that texture nearest and clamped, with a colour factor, a roughness and an emissive lift; `pixel_instance` makes an instance of it for a texture registered with the material runtime. `ObliqueBox` and `oblique_box` stand up pixel art drawn in the top-down oblique view (a roof above the wall that faces the viewer) as a closed box whose south face shows the wall rows. `sprite_mesh` extrudes one sprite frame into an upright figure a few voxels deep, mirrored on request, standing on y = 0 and facing +Z; `SpriteFrames` uploads every frame of a sheet both ways round once, so a game moves a figure by its instance transform and animates it with `GpuScene::set_geometry`. `upload` and `VoxelGeometry` put a mesh in the renderer's mesh pool and take it out; `append` joins meshes. Unit tests check face counts, merging, a watertight box (every edge shared by two opposite triangles), enclosed volume for uneven fields, UV ranges and wall sampling, figure orientation and mirroring, the oblique box, and that the material compiles with one nearest sample. A 2D game built each map, its neighbours and border as one mesh (about 124 000 to 256 000 vertices for a map with its surroundings) and its people as figures. With `VoxelParams::merge_faces` (`voxel.merge_faces`, on by default) the mesher also shares vertices between faces of one plane wherever position, normal and UV agree, in first-use order, so the output is deterministic and every face samples the same texels; off, it makes one quad per pixel face for checking a mesh (VOX-01, done). On a 64 by 48 field of 4 by 4 blocks at three heights sharing cuts the merged mesh's vertices by about a tenth (1,404 to 1,271), and a per-pixel mesh's by about 60% (16,312 to 6,690): greedy rectangles rarely meet at corners, and tops and walls cannot share because their normals differ, so the quarter estimated below holds only for per-pixel faces. `Atlas::pack` packs several images into one power-of-two RGBA texture on shelves, tallest first, each padded by `ATLAS_PADDING` (2) pixels that repeat its edge, and gives a `UvMap` per image that places a field in its rectangle, so a map and its neighbours share one material; nearest sampling up to a pixel and a half outside a rectangle still reads that image's edge. It fails when the images need more than `DEFAULT_MAX_ATLAS_SIDE` (8192, the WebGPU default) a side, or the limit a device passes to `Atlas::pack_within` (VOX-02, done). `pack` assumes a device at wgpu's default limits (8192); on a device below them, pass `caps.max_texture_dimension_2d` to `pack_within`.

**Done (animated tiles and figure depth, VOX-04).** `TileAnimation` holds the frames of one atlas image and how long each shows; `TileAnimator::update` writes each animation's current frame into the atlas with `Atlas::write_image`, which repeats the frame's edge into the padding again, and returns only the rectangles of animations whose frame changed. `Atlas::upload_rects` writes just those texels into the atlas texture, so water and flowers animate in the 3D view without re-uploading the atlas. `FigureParams::apply_setting` reads `voxel.figure_depth` (1 to 16), and `FigureParams::default` matches its default of 3.

**Done (distance LODs, VOX-03).** `VoxelLod::build` makes a height field coarser in 2x2 or 4x4 (or larger) blocks: each block is one column at its most common height, holes counted and ties going to the higher column, coloured with the average of the pixels under its columns. The field's sides must divide by the block. `VoxelLod::mesh` meshes it at the block times the voxel size, so it covers the same ground; its small image packs into the fine mesh's atlas, so every LOD draws with one material. `upload_lods` uploads the fine mesh and its LODs as one renderer geometry, each LOD at an error of half a coarse pixel. On per-pixel ground each level keeps about a quarter of the vertices.

**Review (run-time edits and chunked rebuilds, VOX-05).** `VoxelChunks` cuts a `HeightField` into square chunks (`voxel.chunk_size`, 32 by default; the last row and column may be narrower) and meshes each on its own with positions relative to its corner, so a chunk draws at `corner * voxel_size` and a big field keeps `f32` precision. A chunk owns the walls on the edges at its west and north sides and inside it, and the field's east and south border edges where it reaches them, so every edge has one owner and the chunks close together exactly as the whole mesh does (per-pixel faces match quad for quad; merged, the same area faces each way and the same volume is held, with merging stopping at chunk sides). `heightfield_mesh` is now the window that is the whole field, and its bytes are unchanged. A `VoxelEdit` is a shape (a pixel, a rectangle, or a disc by `dx² + dy² <= r²`) and an operation (set a height or a hole, or raise by a signed step count, saturating and leaving holes), integers only, clipped to the field. A changed pixel dirties its chunk and the chunks owning its east and south edges. `next_rebuilds` takes dirty chunks nearest a focus pixel (then row, then column) until their area passes `voxel.rebuild_columns` (4,096, four default chunks), always at least one, so the queue drains; the budget is in columns meshed, not time, so the same chunks rebuild on every machine. Edits encode as an `MVED` list (`encode_edits`, `decode_edits`) with one encoding per list that the reader checks without panicking, so a save, a replay or the network can carry them. Each chunk keeps what an edited pixel held before its first edit; `chunk_edits` gives the difference as a reflected `ChunkEdits` (`[index, height or -1]`, ascending, the same whatever order the edits came in), and `load_chunk_edits` puts a chunk back to its base and lays the list on top. A voxel world placed in world partition's cells gives each chunk's owning entity a component holding its `ChunkEdits`, cooked empty; the cell delta then holds the change and a save holds the delta, with nothing voxel-specific in `euc_world` or the save system (a test runs real activation, unload, reload and a save into a fresh world). `ChunkGeometries::replace` uploads a rebuilt chunk as a new geometry and hands back the old one to free after the instance moves to the new one; an empty chunk loses its geometry. The same 500 seeded edits give golden hashes of every chunk's bytes and mesh. Meshing one frame's default budget of rough ground (four 32 by 32 chunks of about 1,000 quads each) takes about 0.9 ms; weld's lookup map now uses a small word hasher, which halved it. LODs for edited chunks are VOX-07 (below); not built yet: texel edits (VOX-09), and replicating edits with the voxel data in a crate a dedicated server links (VOX-08, P4m; since split into VOX-08a to VOX-08e).

**Review (chunk LODs, VOX-07).** `VoxelChunks::with_lods` (or `from_params` with `voxel.chunk_lods`, 2 by default, 0 to 3) gives every chunk coarse levels at 2x2, 4x4 and 8x8 blocks (VOX-03's `VoxelLod`, built from the chunk's own pixels), and `ChunkGeometries::replace_lods` uploads a chunk's levels as one renderer geometry, the fine mesh at error 0 and each level at half a block. The renderer picks each instance's level on the GPU from its distance alone, so neighbouring chunks may draw at any two levels; the seam method is that every level closes on its own. A chunk with levels is meshed as if everything outside it were a hole, so on each side it stands a wall from its tops to 0, facing out: wherever one chunk's side stands above its neighbour's, that wall covers the gap, whatever the two levels, and where they stand level the two walls face away from each other and are hidden. Stitching was rejected because the CPU never knows which level a neighbour draws. The hidden walls cost about 3.5% more quads at the fine level on rough ground in 16-pixel chunks, and buy chunks whose meshes read only their own pixels, so an edit dirties one chunk and its levels rebuild together. A chunk's rebuild is charged every level's columns (a 32-pixel chunk with two levels costs 1,344), so `voxel.rebuild_columns` stays a measure of meshing time and the default budget takes three such chunks a frame, every level of each, never a level late. Each level's colours are the integer average of the fine texels under its blocks, read from the atlas, and `rebuild_lods` writes them into one image per level the game packs beside the field's (`lod_image_sizes`, `ChunkLodAtlas`) with `Atlas::write_region`, which repeats the image's edge into the padding where a chunk reaches it, and returns the rectangles for `Atlas::upload_rects`. A chunk on the field's east or south border whose sides do not divide by a level's block keeps only the levels before it, and a level with no faces ends a chunk's list. Tests check every pair of neighbouring chunks at every pair of levels for cracks cell by cell, every level watertight with its volume, rebuilt levels and atlas bytes equal to building from scratch, and golden hashes of the levels and atlas after 500 seeded edits. VOX-05's shared-wall chunks are unchanged with zero levels.

**Review (texel edits, VOX-09).** Edits change colours as well as heights: `EditOp::Paint` writes an RGBA into each texel of a shape and `EditOp::Blend` mixes each texel's RGB toward a colour by its alpha in integers (`(old * (255 - a) + c * a + 127) / 255`, the texel's alpha kept), so a scorch mark is one blend. Texel ops touch holes' texels too and never heights; a game that digs and scorches sends two edits. A field that is painted gives its texels to the chunks (`VoxelChunks::with_texels`), which keep each painted texel's value before its first change beside the heights' bases, so a texel put back leaves no edit and `ChunkEdits` lists paint as `[index, r, g, b, a]` beside its columns; the new field is `#[reflect(default)]`, so components cooked or saved before it load with none, and a cell's paint rides its delta and the save exactly as heights do. Without held texels a texel op changes nothing. A chunk's meshes never depend on its colours, so paint marks its own chunk for a texel rebuild only: `rebuild_lods` rewrites its fine texels into the field's atlas image (the atlas image `ChunkLodAtlas` finds that is exactly the field) and every level's averages (VOX-03's rule, now from the held texels) in the frame that takes it, without meshing, and lists it in `LodRebuild::painted`; a chunk that also changed height is meshed as before and writes its fine texels too. The queue orders both kinds together and charges a painted chunk its pixels (a 32 × 32 chunk 1,024 columns, so the default budget takes four), and every level of a painted chunk is rewritten in one frame. `rebuild`, which has no atlas, refuses chunks that hold texels rather than drop their paint. The `MVED` list gains version 2, with the two texel ops; a list without one is still written as version 1, byte for byte as before, and the reader refuses a texel op in version 1 and a version-2 list without one, so every list keeps one encoding. Rewriting a frame of four painted 32 × 32 chunks with two levels takes about 0.11 ms, against about 1.3 ms to mesh them. Tests check the integer blend, that paint never meshes, that a painted frame's atlas equals building from scratch, seeded mixes of height and texel edits within a budget against a fresh build at zero to two levels, golden hashes of texels, meshes and atlas, the encodings (VOX-05's bytes unchanged, 20,000 seeded damages), order independence, loading twice, refusals, and paint surviving cell unload, reload and a save, including on a cell cooked before `ChunkEdits` had texels.

**Review (saved chunk sizes, VOX-11).** A chunk's coordinate and pixel indices mean pixels only at the `voxel.chunk_size` they were taken at, and that is a `Game`-scope setting a game can change between releases. `ChunkEdits` now records it (`chunk_size`, `#[reflect(default)]`), and `load_chunk_edits` refuses edits taken at another size with `VoxelError::ChunkSize`, which names the chunk, both sizes and whether the size was recorded, changing nothing; it never panics or remaps. `chunk_edits` records the size whenever the chunk has an edit and leaves it 0 for an unedited chunk, whose value then holds nothing that depends on the size: a chunk cooked empty holds 0, so every edited chunk's cell delta (a field-level patch against the cook) carries the size, and an unedited chunk loads at any size. A value with edits and no size was written before VOX-11, when the setting's default was the only size a shipped save could have been made at; it loads at `UNRECORDED_CHUNK_SIZE` (32, pinned, not read from the setting) and is refused at any other size, because it cannot be told from a save made at that size. A negative size is refused as bad data. No format version moved: `ChunkEdits` is a reflected value whose new field has a default, as `texels` did, and the same edits give the same value. Tests: edits taken at 32 are refused at 64 and round-trip at 32; a save through a real cell delta at 16 is refused in a game recooked at 8 or 32; a save with no size loads at 32 and is refused at 16 and 64.

**Review (the bake processor, VOX-06).** A voxel field can be baked in the cook instead of meshed at load. A bake file (`<name>.voxbake.ron`, `euc_voxel_bake::VoxelBakeSpec`) names a colour image, where the heights come from (`Alpha`: a height wherever the image is at least half opaque; `Map`: one channel of a second image of the same size, times a scale, with an optional hole value), an optional region, and the voxel size, step, bottoms, face merging, chunk size and LOD levels, each defaulting to its setting's default. The bake (`euc_voxel::bake_field`) holds the image as the chunks' texels, packs the atlas (the field's image, then one image per level), builds every chunk's levels with `chunk_lods` and writes their texels in chunk order; the result, `BakedVoxels`, is one file, `<name>.voxbaked` (`MVXB`, version 1): the heights, the atlas and every chunk's meshes and errors, raw little-endian, with one encoding that the reader checks without panicking (every truncation and 20,000 seeded damages). A game decodes it with `euc_voxel` alone, uploads the atlas and each chunk with `ChunkGeometries::replace_lods`, and gets the live chunks back from `BakedVoxels::chunks` with nothing waiting to rebuild and `lod_atlas` to rebuild into the baked atlas, so a baked field edits, paints and persists exactly as one the game built: a loaded field and a built one stay byte-equal through seeded edits, and the baked meshes and atlas equal what the chunks build at zero to three levels. In `euc_voxel_bake` the bake is the Strict cook step `euc.voxel.bake`, keyed on the bake file in its canonical form and the images' bytes, its chunks meshed through `CookCtx::par_map`, so the bytes are the same for 1, 2, 3 and 8 workers and the double cook, and an unchanged bake is a cache hit; `VoxelBaker` runs it on a step runner, and `VoxelBakeGenerator` is a source generator (PROC-22), so every cook bakes every bake file, writes the baked file only when its bytes changed, and records each version in the asset database (type `euc.voxel.baked`, an `Origin::Procedural` entry naming the bake file, the step's key and `euc.voxel.bake@1`, the licences of the bake file and its images). Not built yet: the agent surface (VOX-10), and carrying `.voxbaked` files into packages, which needs a format row in the asset pipeline.

**Review (shared voxel data crate, VOX-08a).** The render-free data model moved out of `euc_voxel` into `euc_voxel_data` (L1, `side = "shared"`, the determinism lints denied), which depends on no `euc_*` crate but `euc_reflect`, so a dedicated server links it: `HeightField`, `PixelImage`, `VoxelError`, the edits and their `MVED` encoding (`VoxelEdit`, `EditShape`, `EditOp`, `EditReceipt`, `encode_edits`, `decode_edits`, `EDITS_*`), and the chunks (`VoxelChunks` with its edits, dirty set and `ChunkEdits`, `ChunkCoord`, `ChunkParams` and the setting keys). `euc_voxel` re-exports every name, so `euc_voxel::VoxelChunks` is the same type and existing code compiles unchanged, except in two places: the chunks' meshing methods (`chunk_mesh`, `rebuild`, `lod_image_sizes`, `chunk_lods`, `rebuild_lods`, with the same signatures) are now the `ChunkMeshing` trait's, which a caller brings into scope (`use euc_voxel::ChunkMeshing`), because a crate cannot add inherent methods to another crate's type; and `From<RenderError> for VoxelError` is gone (the orphan rule), so a game's `?` from a `RenderError` into a `VoxelError` maps it itself. `VoxelChunks::clear_dirty` is now public API, for a caller that never meshes (a server, every tick) or already has the meshes (a baked field); `take_rebuilds` and `untake` are public but hidden, for `euc_voxel`'s meshing. `ChunkEdits` keeps its reflected path `euc_voxel::ChunkEdits`, which saves and cell deltas name, and a test in `euc_voxel_data` pins it. No byte, behaviour or golden changed: `euc_voxel`'s tests, the VOX-05 encoding and determinism goldens among them, pass with only their imports changed. Replicating the edits is VOX-08b to VOX-08e.

**Review (server field source from the bake, VOX-08c).** A dedicated server reads its base field from the same cooked `MVXB` file the clients load: `euc_voxel_data::BakedBase::read` parses the header, the heights and holes, and the atlas, checked as the clients' reader checks them, and stops before the chunks' meshes; it gives the field, the chunk layout, the meshing parameters and the field's texels (the atlas's image 0), and `BakedBase::chunks` the live chunks with the texels held and nothing waiting to rebuild, equal to `BakedVoxels::chunks` from the same bytes. `BakedVoxels::decode` reads the same base through the same reader and then the meshes, so there is one parser for the base, not two; `BAKED_MAGIC` and `BAKED_VERSION` moved with it and `euc_voxel` re-exports them. A server never checks the meshes, so a file whose meshes are damaged loads on the server and is refused by the clients; any file a client decodes gives the server the same base. No byte or golden changed.

**Review (voxel data for replication, VOX-08b).** `euc_voxel_data` holds what a replicated field needs, render-free and testable without the network. `VoxelEdit::bounds` is public: an edit's clipped box (x0, y0, x1, y1, ends exclusive), worked in `u64`, whose area a server caps. `VoxelChunks::apply_within(edit, rect)` is `apply` on only the pixels inside `rect`: over rectangles that tile the field it gives exactly what `apply` gives once, state and receipt, so a client applying each region's slice of an edit changes every pixel once (`Raise` and `Blend` are not idempotent). `VoxelEdit`, `EditShape` and `EditOp` derive `Reflect` under the pinned paths `euc_voxel_data::VoxelEdit`, `euc_voxel_data::EditShape` and `euc_voxel_data::EditOp`, so the replay privacy check can walk a replicated list (`EditOp::Raise`'s `i16` needed `euc_reflect` to reflect `i8` and `i16`); `ChunkEdits` keeps `euc_voxel::ChunkEdits`. A region is a `ChunkRegion`: a rectangle of whole chunks inside the field (`VoxelChunks::region(rect)`; chunks of at most `MAX_REGION_CHUNK_SIZE`, 256, pixels a side, so an index is a `u16`). Its chunk edits encode as `MVCE` (`encode_chunk_edits(region, edits)`, `decode_chunk_edits(bytes, region)`, `CHUNK_EDITS_VERSION` 1): `"MVCE"`, `u16` version, `u32` chunk size, `u16` chunk count, then per edited chunk in `ChunkCoord` order its `u16` column and row, a `u32` column count with a `u16` index and an `i32` height (-1 a hole) each, and a `u32` texel count with a `u16` index and RGBA each, all little-endian. The decoder is a hostile-input parser that never panics: given the region it expects, it refuses another magic or version, a chunk size of 0 or another than the region's, a chunk count above the region's chunks or the bytes left, a chunk outside the region and chunks that repeat or are out of order, a column or texel count above the chunk's own area (narrow edge chunks included) or the bytes left, a chunk listed with no edit, an index out of order or at or past its chunk's area, a height outside -1 to 65,535, texels when the field holds none, a short read and trailing bytes; the encoder refuses the same entries, so an accepted input re-encodes to the same bytes, and it reserves no more than its input holds (one allocation at most 4 times the input, everything held at most 5 times, tested with a counting allocator over 100,000 seeded mutations). `VoxelChunks::region_edits` gives what a server encodes for a catch-up and `load_region_edits` loads one, absolute: every chunk of the region is put back to its base and its entry laid on top, checked first, so a refusal changes nothing. A catch-up taken at a region's sequence number followed by the batches after it, applied with `apply_within`, ends in the server's state whatever the client held before. The region base hash (`region_base_hash(field, texels, rect)`, and `VoxelChunks::region_base_hash(rect)` over the chunks' base, unchanged by edits) is FNV-1a-64 (`fnv1a64`) over the rect's four `u32`s, a byte for whether texels are held, each pixel's height as an `i32` (-1 a hole) row by row, then with texels each pixel's RGBA row by row; it is fixed, with test vectors, and catches content or build mismatches, not attacks (the server is trusted). The fuzz target `mvce_decode` in `engine/fuzz` decodes with the tests' own fixture, with seeds in `engine/fuzz/seeds/mvce_decode` checked by `tests/fuzz_seeds.rs`. The wire types, the field descriptor and the live edit stream are VOX-08d's; catch-up, resync and page assembly are VOX-08e's. No byte or golden changed.

**Review (replicated edits, VOX-08d).** Edits replicate; VOX-08e adds their catch-up and resync. `euc_voxel_net` (L4, shared, in `crates/rendering/`) is the net crate: a client asks the server for a list of edits, the server checks it, applies it and sends the accepted edits in one ordered stream per region to every client the region reaches, and each client applies them with VOX-08b's `apply_within`. `register_voxel_replication(builder, desc, policy)` registers the wire, which is all of `wire::v1` from the first build (R5): four reliable RPCs on `events` (`VoxelEditRequest` to the server, 8 a second; `VoxelEditBatch`, multicast about a region; `VoxelRegionPage` to a client and `VoxelResync` to the server, 2 a second, which VOX-08e uses) and two event-stream components, `NetVoxelRegion` on each region entity (class `voxel_region`, radius `VoxelNetDesc::region_radius_m`) and `NetVoxelField` on each field's descriptor (class `voxel_field`, global). A field is cut into square regions of `VoxelNetDesc::region_chunks` chunks a side. `VoxelNetFields` holds each end's fields and their chunks, built from the same base; registration refuses a region past `MAX_REGION_PIXELS` (65,536) and a region radius under the region's half-diagonal. The server and the follow (`VoxelNetServer`, `add_voxel_server`, `apply_requests`, `flush_voxel_server`; `VoxelFollow`, `add_voxel_follow`, `request_edits`, `follow_state`) were behind the non-default `unfinished-sync` feature (R2) until VOX-08e removed it. The server's work is in three stages: the validator in replication's receive, in the order and with the stable reasons under Integration points; the drain (a `Tick` system), which refuses as `"busy"` or `"budget"`, applies each accepted request whole and appends its edits to the open batch of each region it touches, closing batches with the region's next seq; and the flush before replication's send, which keeps each client's synced regions (a region is synced once multicast reaches it and only if it was never edited) and sends whole tick groups of batches, round-robin over regions, under the byte pacing, waiting, never dropping, when the multicast queue is full. The client checks the descriptor's fold before following any region, follows a region from its spawn if it was never edited, applies `seq + 1` and goes `Unsynced` on a gap with one warning a region (VOX-08d dropped pages; VOX-08e assembles them). A replay or a reconnect resets a field to its base when its descriptor's proxy entity changes. Tests: `tests/edits_net.rs` (27 tests over loopback in spatial relevancy: convergence with a pinned field hash, each refusal, the floods and budgets, the backlog, the multicast cap, sync and reach, mismatches, the fold pin, the Hello hashes, replay and seek, the sync pass's cost), `tests/codec.rs`, `tests/alloc.rs` (idle ticks and the sync pass allocate nothing) and `tests/fuzz_seeds.rs` (the `client_rpc` voxel seeds). Replication gained two read-only accessors, `multicast_reaches` and `queued_rpcs`.

**Review (the sync pass's cost, VOX-12).** The sync pass walks each client's reach once: replication's read-only `multicast_reached(conn)` yields what a multicast would reach in ascending `NetEntity` order, and the server merges it against its regions sorted by net, rebuilt only when a region gains its net. The idle flush at 64 clients × 1,024 regions fell from 0.75 to 0.11 ms a send. `the_sync_pass_matches_the_pairwise_model_after_every_send` checks the synced sets against VOX-08d's pairwise rules after every send.

**Review (catch-up and resync, VOX-08e).** Replicated edits are fit for sessions with late joiners: the `unfinished-sync` gate is gone, so the server and the follow are in every build. A client that has not followed a region's batches from its first (a late joiner, a region re-entered after an edit, a join batch whose `edited` was stale, a dropped multicast, a gap) gets a catch-up. The server encodes the region's chunk edits once, at its seq `S`, and pages them to that client (`VoxelRegionPage`, at most 960 bytes a page) under `voxel.net_catchup_kbps`, one catch-up a client, with the bytes held over every client capped at `MAX_CATCHUP_BYTES_HELD` (16 MiB) and clients taking turns; the client assembles the pages in order, loads them as the region's absolute state at `S` (`load_region_edits`) and applies the batches after `S`. A client that finds a gap or refuses a catch-up sends a `VoxelResync` (2 a second); the server honours it for a region synced for that client and not its catch-up in flight, and ignores and counts the rest. Wire, hashes and goldens are unchanged (`the_voxel_types_pin_the_schema_hash`). Tests: `tests/catch_up_net.rs` (29 tests over loopback: R1's two cases, the seq-1 same-send case, late joiners, relevance changes, bad links at half and at the full request rate, gaps, drops, the stall, slow-reader and full-queue rules (a drop during a catch-up among them), a refused resync sent again, the buffer bound, each refused page, the snapshot, the budget share, the memory cap and the buffer warning), the allocation forms in `tests/alloc.rs`, and the fuzz targets `server_rpc` (the voxel server's receive, drain and resync handler) and `voxel_page_assembly` (the follow's pages, batches and proxy changes), with seeds from `tests/fuzz_seeds.rs`.

**Review (region state in replay keyframes, REPL-41).** A replay seek shows the field as the server held it at the tick sought, where before it showed every edited region at its base, `Unsynced`. It uses replication's keyframe hooks (the replication spec's Implementation status). `add_voxel_keyframe_source(&mut core)` adds the source `voxel_net::Regions` to a recording server: in each keyframe it writes a `begin` record, then each edited region's chunk edits (`MVCE`, the catch-up's encoding, V15) and seq in pages (`1, field u8, region x u16, y u16, seq u32, page u16, pages u16, bytes`), fields by id and regions by index, re-encoding a region only when its seq has moved since the last keyframe. A region that does not fit the source's cap (`repl.replay.keyframe_ext_max_bytes`) is left out whole and stays `Unsynced` after a seek: degraded, never wrong. `add_voxel_keyframe_sink(&mut client)` adds the sink, which fills `ReplayRegionSeed` (each `begin` replaces it whole). The follow's seed pass runs after the regions pass has reset the regions the seek respawned, and before the batches: it loads a seeded region as a finished catch-up would, only when the region is `Unsynced` and has a proxy, then empties the seed; `VoxelFollowStats` counts `seeds_loaded`, `seeds_refused` and `seeds_dropped`. A batch at or below the seeded seq is dropped as old, so the keyframe tick's own batch is a no-op. `add_voxel_server` adds the source and `add_voxel_follow` adds the sink to the plugin's replay player. Tests: `keyframe.rs` (paging, the cap, a `begin` replacing the seed, bad pages refused) and `tests/edits_net.rs` (a seek forward, back, forward, in and either side of a keyframe tick with an edit, and after the last keyframe, each byte-equal to the server's field at that tick and to sequential play; the same bytes recorded twice; a player with no sink still shows the base).

**Review (prune and buffer warning, VOX-13 and VOX-14).** The server's connection prune checks each per-connection map against the clients in one merge-walk, both being in ascending `ConnectionId` order, allocating nothing; the rows kept and pruned are the same (`stats_are_pruned_on_disconnect`, and `a_middle_connection_is_pruned_and_the_others_kept` in `tests/edits_net.rs`, now 30 tests). The server warns once, naming `voxel.net_edits_kbps` and `voxel.net_catchup_kbps`, when its clamped rates can overflow a client's 4 MiB catch-up buffer for its largest region (`VoxelNetStats::catchup_buffer_warnings`, `the_server_warns_once_when_the_catch_up_buffer_cannot_cover_the_rates`); no wire, rate or behaviour changes.

**Still to do.** A mesher without T-junctions whose rectangles share corners, for a bigger cut in vertices than sharing gives greedy rectangles (sharing a per-pixel mesh would leave about a quarter of the vertices), facades other than the oblique box (signs, fences and trees are columns with relief), and an agent surface (VOX-10).

## Purpose and scope

Pixel art is drawn flat. A game that wants the same art in 3D (a voxel take on a 2D game, a diorama, a figure of a sprite) needs meshes whose faces carry the art's pixels exactly, with few enough faces to draw whole maps. This module owns turning images and heights into such meshes, and the material that draws them sharp. It knows nothing of tiles, maps or what a pixel means: the game says how high each pixel stands.

**In scope**

- Height fields from images, tile grids or alpha.
- Meshing: merged tops and walls, optional bottoms, UVs into the source image.
- Oblique boxes: top-down building art stood up.
- Extruded sprite figures and per-frame geometry for animation.
- The nearest-sampled pixel material.
- Uploading to and freeing from the renderer's mesh pool.

**Out of scope (owned elsewhere)**

- Which pixels stand how high: the game (for example, by each cell's tile flags).
- Tile data: [tilemaps](../world/tilemap.md).
- Lights, sky and exposure: [lighting](lighting-gi.md), [environment](environment.md) and [post](post-upscaling.md).
- Sparse voxel volumes, voxel GI and destruction: not planned here.

## What to build

1. Height fields and the merged mesher with UVs. Built.
2. The pixel material. Built.
3. Oblique boxes. Built.
4. Extruded sprite figures and sheet frames. Built.
5. Index-shared vertices and merging across heights; LODs for far areas.
6. Run-time edits with chunked rebuilds (v2). Built (VOX-05, done); chunk LODs built (VOX-07, done); texel edits built (VOX-09, done); the data model in a crate a dedicated server links (VOX-08a, review); the server's base field read from the bake (VOX-08c, review); the data replication needs, regions, `MVCE` and the base hash (VOX-08b, review); replication is VOX-08d, the live edit stream (review), and VOX-08e, catch-up and resync (split from VOX-08 by `reviews/p4m-b16-vox08-plan-ruling.md`, and VOX-08d in two by `reviews/p4m-b16d-vox08d-plan-ruling.md`).
7. An asset processor that bakes meshes (VOX-06, review), and the agent surface (VOX-10).

## Public API sketch

```rust
pub struct HeightField { /* width, height, Option<u16> per pixel */ }
impl HeightField {
    pub fn from_fn(w: u32, h: u32, f: impl FnMut(u32, u32) -> Option<u16>) -> Self;
    pub fn from_cells(cols: u32, rows: u32, cw: u32, ch: u32, f: impl FnMut(u32, u32) -> Option<u16>) -> Self;
    pub fn from_alpha(image: &PixelImage, region: [u32; 4], height: u16) -> Result<Self, VoxelError>;
}
pub struct UvMap { pub texture: [u32; 2], pub origin: [u32; 2] }
pub struct VoxelParams { pub voxel_size: f32, pub step: f32, pub bottom: bool }

pub fn heightfield_mesh(field: &HeightField, uv: &UvMap, params: &VoxelParams) -> Result<MeshData, VoxelError>;
pub fn oblique_box(b: &ObliqueBox, uv: &UvMap, voxel_size: f32) -> Result<MeshData, VoxelError>;
pub fn sprite_mesh(image: &PixelImage, region: [u32; 4], params: &FigureParams) -> Result<MeshData, VoxelError>;

pub struct SpriteFrames { /* GeometryId per (frame, mirrored) */ }
impl SpriteFrames {
    pub fn build(renderer: &mut Renderer, image: &PixelImage, frame: [u32; 2], params: &FigureParams) -> Result<Self, VoxelError>;
    pub fn get(&self, index: u32, flip_x: bool) -> Option<GeometryId>;
}

pub fn pixel_material() -> Material;
pub fn pixel_instance(name: impl Into<String>, texture: impl Into<String>, roughness: f32, emissive: f32) -> MaterialInstance;
pub fn upload(renderer: &mut Renderer, mesh: &MeshData) -> Result<VoxelGeometry, VoxelError>;

// Run-time edits (VOX-05).
pub struct VoxelEdit { pub shape: EditShape, pub op: EditOp }   // Pixel/Rect/Disc; Set/Raise
pub fn encode_edits(edits: &[VoxelEdit]) -> Vec<u8>;
pub fn decode_edits(bytes: &[u8]) -> Result<Vec<VoxelEdit>, VoxelError>;
pub struct VoxelChunks { /* field, chunks, dirty set, edits against the base */ }
impl VoxelChunks {
    pub fn new(field: HeightField, chunk_size: u32) -> Result<Self, VoxelError>;
    pub fn apply(&mut self, edit: &VoxelEdit) -> EditReceipt;
    pub fn rebuild(&mut self, columns: u32, focus: Option<[u32; 2]>, uv: &UvMap, params: &VoxelParams)
        -> Result<Vec<(ChunkCoord, MeshData)>, VoxelError>;
    pub fn chunk_edits(&self, chunk: ChunkCoord) -> ChunkEdits;
    pub fn load_chunk_edits(&mut self, edits: &ChunkEdits) -> Result<EditReceipt, VoxelError>;
}
pub struct ChunkGeometries { /* chunk -> geometry */ }
// VOX-08a: the data types above are euc_voxel_data's, re-exported; the meshing methods
// (rebuild here, lod_image_sizes and rebuild_lods below, chunk_mesh, chunk_lods) are a trait's.
pub trait ChunkMeshing { /* chunk_mesh, rebuild, lod_image_sizes, chunk_lods, rebuild_lods */ }
impl ChunkMeshing for VoxelChunks { /* ... */ }
impl VoxelChunks { pub fn clear_dirty(&mut self); }   // public: a server never meshes

// Voxel data for replication (VOX-08b, euc_voxel_data).
impl VoxelEdit { pub fn bounds(&self, width: u32, height: u32) -> Option<[u32; 4]>; }  // x0, y0, x1, y1
impl VoxelChunks {
    pub fn apply_within(&mut self, edit: &VoxelEdit, rect: [u32; 4]) -> EditReceipt;
    pub fn region(&self, rect: [u32; 4]) -> Result<ChunkRegion, VoxelError>;
    pub fn region_edits(&self, region: &ChunkRegion) -> Vec<ChunkEdits>;
    pub fn load_region_edits(&mut self, region: &ChunkRegion, edits: &[ChunkEdits]) -> Result<EditReceipt, VoxelError>;
    pub fn region_base_hash(&self, rect: [u32; 4]) -> Result<u64, VoxelError>;
}
pub struct ChunkRegion { /* field, chunk size, whole-chunk rect, texels held */ }
impl ChunkRegion {
    pub fn new(field: [u32; 2], chunk_size: u32, rect: [u32; 4], texels: bool) -> Result<Self, VoxelError>;
    pub fn chunks(&self) -> impl Iterator<Item = ChunkCoord> + '_;
    pub fn chunk_area(&self, chunk: ChunkCoord) -> Option<u32>;
    pub fn max_encoded_len(&self) -> usize;
}
pub fn encode_chunk_edits(region: &ChunkRegion, edits: &[ChunkEdits]) -> Result<Vec<u8>, VoxelError>;  // MVCE
pub fn decode_chunk_edits(bytes: &[u8], region: &ChunkRegion) -> Result<Vec<ChunkEdits>, VoxelError>;
pub const CHUNK_EDITS_VERSION: u16 = 1;
pub fn region_base_hash(field: &HeightField, texels: Option<&PixelImage>, rect: [u32; 4]) -> Result<u64, VoxelError>;
pub fn fnv1a64(bytes: &[u8]) -> u64;

// Chunk LODs (VOX-07): every level of a chunk closes on its own.
impl VoxelChunks {
    pub fn with_lods(field: HeightField, chunk_size: u32, lod_levels: u32) -> Result<Self, VoxelError>;
    pub fn lod_image_sizes(&self) -> Vec<[u32; 2]>;
    pub fn rebuild_lods(&mut self, columns: u32, focus: Option<[u32; 2]>, atlas: &mut Atlas,
        lods: &ChunkLodAtlas, params: &VoxelParams) -> Result<LodRebuild, VoxelError>;
}
pub struct ChunkLods { pub chunk: ChunkCoord, pub meshes: Vec<MeshData>, pub errors: Vec<f32>, /* texels, fine */ }
impl ChunkGeometries { pub fn replace_lods(&mut self, renderer: &mut Renderer, lods: &ChunkLods) -> Result<ChunkSwap, VoxelError>; }

// Texel edits (VOX-09): paint persists beside the heights; a painted chunk is not meshed again.
pub enum EditOp { Set(Option<u16>), Raise(i16), Paint([u8; 4]), Blend([u8; 4]) }
impl VoxelChunks {
    pub fn with_texels(self, image: &PixelImage<'_>) -> Result<Self, VoxelError>;
    pub fn texel(&self, x: u32, y: u32) -> Option<[u8; 4]>;
}
pub struct ChunkEdits { pub chunk: [i32; 2], pub columns: Vec<[i32; 2]>, pub texels: Vec<[i32; 5]>,
    pub chunk_size: i32 }   // VOX-11: 0 when unedited, or written before VOX-11
pub const UNRECORDED_CHUNK_SIZE: u32 = 32;   // what a save with edits and no size was made at
pub enum VoxelError { /* ... */ ChunkSize { chunk: [i32; 2], saved: u32, recorded: bool, current: u32 } }

// Baked fields (VOX-06): every chunk's levels and their atlas, loaded with no meshing.
pub struct BakedVoxels { pub field: HeightField, pub chunk_size: u32, pub lod_levels: u32,
    pub params: VoxelParams, pub atlas: Atlas, pub chunks: Vec<ChunkLods> }
impl BakedVoxels {
    pub fn encode(&self) -> Result<Vec<u8>, VoxelError>;          // MVXB
    pub fn decode(bytes: &[u8]) -> Result<Self, VoxelError>;
    pub fn chunks(&self) -> Result<VoxelChunks, VoxelError>;      // nothing dirty
    pub fn lod_atlas(&self, chunks: &VoxelChunks) -> Result<ChunkLodAtlas, VoxelError>;
}
pub fn bake_field<M>(field: HeightField, image: &PixelImage, chunk_size: u32, lod_levels: u32,
    params: &VoxelParams, map: M) -> Result<BakedVoxels, VoxelError>;
// euc_voxel_bake: VoxelBakeSpec (.voxbake.ron), the step euc.voxel.bake, VoxelBaker,
// VoxelBakeGenerator (a SourceGenerator writing <name>.voxbaked).
```

`euc_voxel_net` (VOX-08d, VOX-08e):

```rust
pub struct VoxelNetDesc { pub region_chunks: u8, pub region_radius_m: f32 }
pub trait VoxelEditPolicy: Send + Sync + 'static {
    /// Must not panic; runs in replication's receive.
    fn check(&self, from: ConnectionId, field: u8, edit: &VoxelEdit, clipped: [u32; 4],
             world: &World) -> Result<(), &'static str>;
}
pub fn register_voxel_replication(b: &mut ReplicationRegistryBuilder, desc: &VoxelNetDesc,
    policy: impl VoxelEditPolicy) -> Result<(), VoxelNetError>;
pub struct VoxelNetField { pub id: u8, pub origin: WorldPos, pub voxel_size: f32 }
impl VoxelNetFields { // a world resource on both ends
    pub fn insert(&mut self, desc: &VoxelNetDesc, field: VoxelNetField, chunks: VoxelChunks)
        -> Result<(), VoxelNetError>;
    pub fn chunks(&self, id: u8) -> Option<&VoxelChunks>;
    pub fn chunks_mut(&mut self, id: u8) -> Option<&mut VoxelChunks>;
}
pub fn field_fold(width: u32, height: u32, chunk_size: u16, region_chunks: u8, texels: bool,
    region_hashes: impl IntoIterator<Item = u64>) -> u64;
pub struct VoxelNetParams { pub max_edits_per_request: u32, pub max_edit_area: u32,
    pub pixels_per_s: u32, pub edits_kbps: u32, pub catchup_kbps: u32 } // apply_setting reads all five
// wire::v1: VoxelEditRequest, VoxelEditBatch, VoxelRegionPage, VoxelResync, NetVoxelRegion,
// NetVoxelField, NetEdits, NetPage.
pub fn add_voxel_server(app: &mut App, plugin: &ReplicationPlugin, desc: VoxelNetDesc,
    params: VoxelNetParams) -> Result<(), VoxelNetError>;
pub fn add_voxel_follow(app: &mut App, plugin: &ReplicationPlugin, desc: VoxelNetDesc);
pub fn request_edits(client: &mut ReplicationClient, world: &mut World, field: u8,
    edits: &[VoxelEdit]) -> Result<(), VoxelNetError>;
pub fn follow_state(world: &World, field: u8, region: [u16; 2])
    -> Result<VoxelFollowState, VoxelNetError>; // Unsynced, Assembling, Synced { seq }
/// Sends the follow's flagged resyncs; `add_voxel_follow` runs it before each send (VOX-08e).
pub fn send_voxel_resyncs(client: &mut ReplicationClient, world: &mut World);
impl VoxelNetServer {
    pub fn edits_kbps(&self) -> u32;   // the clamped rates in force (V9)
    pub fn catchup_kbps(&self) -> u32;
    pub fn catchup_bytes_held(&self) -> u64; // at most MAX_CATCHUP_BYTES_HELD (G1)
}
```

## Integration points

Peer edges at L3 to the [renderer](renderer.md), whose `MeshData`, mesh pool and GPU scene the meshes go to, and to [materials-shaders](materials-shaders.md), whose material graph the pixel material is. Both are listed in `engine/layers.ron`.

`euc_voxel_data` (L1, shared) holds the data model and depends on no `euc_*` crate but `euc_reflect` (L0), so it needs no peer edge; `euc_voxel` depends on it and re-exports it, and a dedicated server links it without the renderer (VOX-08a).

`euc_voxel_bake` (L3, tool side) depends on `euc_voxel` (a peer edge in `engine/layers.ron`) and on the [asset pipeline](../assets/asset-pipeline.md)'s step harness (`euc_ddc`), `SourceGenerator` and pixel image decoder and the asset database's provenance entries, all lower layers. `euc_voxel` never depends on it: the baked format and its reader are in `euc_voxel`.

### Replication (`euc_voxel_net`, VOX-08d, VOX-08e)

**Crate and layer.** `euc_voxel_net` is L4 beside `euc_gameplay_net`, `side = "shared"`, with no peer edge (`"euc_voxel_net": 4` in `engine/layers.ron`). It depends on `euc_voxel_data`, [replication](../networking/replication.md), transport, the kernel, the ECS, math and reflection, never on `euc_voxel`, the renderer, the RHI, materials or wgpu; a `LEAN` row in `engine/xtask/src/server.rs` enforces that, so a dedicated server links it. Every client converges: one that followed a region's batches from its first applies them; any other gets the region's catch-up and then its batches (VOX-08e). That covers a late joiner, a re-entered edited region, a dropped multicast and R1's two cases (a REPL-10 join batch encoded before a region's first edit and acked after it, and a held-back despawn followed by re-entry, where the catch-up's seq is above the client's or its pages are dropped at the same seq). A region whose spawn goes in the same send as its first batch (`reviews/p4m-b16d-pr864-review.md` C4) is followed from seq 1 by the client and caught up by the server, after which the two agree and the client's edits there are taken. A replay has no server: a region `Unsynced` in a replay stays at its base.

**Regions and the descriptor.** A region is `region_chunks` chunks a side (1 to 32, `VoxelNetDesc`, not a setting: it is in no Hello hash, the fold covers it), so at most `MAX_REGION_PIXELS` pixels (65,536, 256 a side; `ChunkRegion` allows more, the cap is this crate's, M2). Each region is a replicated entity at its centre (`NetOrigin`), of class `voxel_region` with the game's radius, at least the region's half-diagonal (`side × voxel_size × √2 / 2`, V17), carrying `NetVoxelRegion`: its coordinate, rect, base hash (`region_base_hash`, as an `i64` bit pattern; reflection has no `u64`) and `edited`, set once its first batch closed. Each field has a descriptor entity of the global class `voxel_field` carrying `NetVoxelField`: its size, chunk size, region side, whether it holds texels, the server's caps (`max_edits_per_request`, `max_edit_area`, `pixels_per_s`), and the fold. A region's `seq` counts its batches from 1 and never wraps: a request that would pass `u32::MAX` is `"busy"`.

**The fold (R4).** FNV-1a-64 over `width` and `height` (little-endian `u32`s), `chunk_size` (little-endian `u16`), `region_chunks` (a byte), `texels` (a byte, 1 or 0), then each region's base hash as a little-endian `u64`, regions row-major (y, then x); `field_fold`, pinned by `the_field_fold_is_pinned` against an independent implementation. A client checks it before following any region and refuses the field as a typed `VoxelNetError::Mismatch` naming the first difference ("field size", "chunk size", "region side", "texels", "base") with an error log; a region hash that disagrees after the fold matched refuses the whole field ("a region's base hash"). The descriptor's caps are clamped on the client to `MAX_EDITS_PER_REQUEST` and `MAX_REGION_PIXELS`.

**Validation and its reasons (V5).** A request is checked in replication's receive, against the server's state as the previous tick left it, in this order; each refusal is `RpcRejectReason::Invalid` with a stable reason (`euc_voxel_net::reasons`) and the connection stays up:
1. the field is the server's: `"voxel: unknown field"`;
2. 1 to `voxel.net_max_edits_per_request` edits: `"voxel: edit count"`;
3. every edit inside the field: `"voxel: outside the field"`;
4. every clipped box at most `voxel.net_max_edit_area` pixels and no wider or taller than a region, and their sum at most four times the area: `"voxel: edit too large"`. The side check bounds an edit to `MAX_EDIT_REGIONS` (4) regions (V8);
5. no texel op on a field without texels: `"voxel: no texels"`;
6. every region touched synced for the sender: `"voxel: region not relevant"`;
7. the game's `VoxelEditPolicy` on each edit's clipped box, last, with its own reason.

Bytes that do not decode (an `MVED` list `decode_edits` refuses, another version, a length past `MAX_EDIT_BYTES`) are `Malformed` and disconnect, as replication does for every RPC. A `VoxelResync` naming an unknown field or region is `"voxel: unknown field"` or `"voxel: unknown region"`; the drain honours the rest for a region whose synced bit is set for the sender (the bit implies it was reached at the last walk) and that is not the sender's catch-up in flight, which clears the bit so the next walk starts a catch-up, and ignores and counts every other (not synced, the catch-up in flight, never sent), never `Invalid`. Its `have` is the client's and is not read. It drains its inbox every tick. The drain then refuses, outside `RpcRejections` and counted in `VoxelNetStats` (V19), `"busy"` (the field's unsent batches would pass `MAX_PENDING_EDIT_BYTES`, 64 KiB, or the sender's share of them, a quarter, or a region would close more than `MAX_TICK_BATCHES`, 16, batches this tick, or pass `u32::MAX`) and then `"budget"` (the sender's pixel bucket: `voxel.net_pixels_per_s`, two seconds of it held, each edit charged its clipped area plus `SLICE_COST_PIXELS`, 256, for each region it touches). "busy" is checked first, so a busy request costs nothing. `request_edits` runs checks 1 to 6 and a one-second bucket on the client first, and returns `TooLarge` for a request past the whole bucket (R7).

**Pacing and amplification (V9, R6).** The batches every peer gets are paced by bytes: `voxel.net_edits_kbps` (KB a second, as replication's budget counts, 16 by default), held at run time to half of `repl.budget_kbps_avg` less 1 KB/s in integer math with one warning (the catch-up's floor comes out of the edit share, G8), and the catch-up pages to each client by `voxel.net_catchup_kbps` (16 by default, at least 1 KB/s, one page a second), held to what that half leaves after the edits, so the two sum to at most half the budget at every budget from its minimum of 8 (V-T13, `a_catch_up_stays_within_its_budget_share`). The edits never bank more than one tick's worth of credit. A tick group of a region (all its batches closed in one tick, at most 16) goes whole, so each peer gets at most `net_edits_kbps` plus one group. The figures, from the constants and the header bits:
- a multicast RPC's header is 120 bits (kind 8, tick 64, id 16, about 32) and a batch's fixed fields 82 (field 8, region 16 + 16, seq 32, list length 10), so a batch is `26 + L` bytes for an `MVED` list of `L` bytes (`batch_message_bytes`); a list is 10 bytes plus 12 to 22 a edit (`edit_len`; `MAX_ONE_EDIT_BYTES` 22), so an empty batch is 36 bytes, a one-edit batch at most 58, and the largest 986 (`MAX_EDIT_BYTES` 960, which fits `MAX_EDITS_PER_REQUEST` = (960 − 10) / 22 = 43 of the largest edit);
- a request is 88 header bits, the field and a 10-bit length, then its list: 16 of the largest edits is about 375 bytes, and goes out as at most four regions' batches, 4 × (36 + 352) = 1,552 bytes to each peer it reaches (×4.1); at the cap of 43 edits, 3,928 bytes for about 969;
- one sender's sustained rate to each peer is bounded by its pixels: every slice (one edit in one region) costs at least 1 + 256 pixels, so at 8,192 a second at most 31.9 slices, at most 58 bytes each: about 1.8 KB a second, twice that in a burst;
- the bound that matters holds whatever the senders: each peer at most `net_edits_kbps` plus one group (16 × 986 = 15,776 bytes). `one_clients_edits_cost_each_peer_a_bounded_byte_rate` measured 41,140 bytes over 10 s at 4 KB a second (bound 40,960 plus a group), and 23.4 bytes a slice for 20-byte edits crossing four regions.

**Catch-up and resync (VOX-08e).** In the flush, after the sync pass:
1. a client whose RPC queue is full (`MAX_QUEUED_RPCS`) at this flush has every region the last flush multicast to it unsynced, since a batch for it may have been dropped (G3); its catch-up, if the last flush multicast that catch-up's region, is abandoned and its bytes freed, since the buffer the client replays after it may lack that batch (`catchups_unsynced_on_full_queue`), and a fresh catch-up follows;
2. the sync pass marks each client's first catch-up candidate (reached, unsynced and edited), the lowest region index at or after the client's cursor, wrapping, so one busy region cannot starve the rest (round-robin, Q2), and abandons a catch-up whose region is no longer reached;
3. catch-ups start, at most `MAX_CATCHUP_STARTS_PER_FLUSH` (4) a flush, clients taking turns from a cursor: a client starts one only if page 0 can go now (its queue under `CATCHUP_QUEUE_WATERMARK`, 16, and its bucket covering page 0), and only if the region's `max_encoded_len()` fits under `MAX_CATCHUP_BYTES_HELD` (16 MiB) over every client; it is charged that bound before the encode, and when the client whose turn it is does not fit, nobody after it starts, and every catch-up that has run longer than `CATCHUP_STALL_SECONDS` plus `CATCHUP_SLOW_FACTOR` (4) times its pages' time at the clamped catch-up rate is abandoned and its bytes freed (`catchups_slow`), so a client that reads just often enough to dodge the stall rule cannot hold the cap; an honest client at a quarter of the rate still finishes, and a server whose starts never wait abandons nothing. The region's chunk edits are encoded once, at its seq `S` (`encode_chunk_edits`), and never re-read (V15);
4. each catch-up queues pages with `send_rpc_to` while its queue is under the watermark and its bucket (`voxel.net_catchup_kbps`, one second held) covers the page; `RpcQueueFull` waits. One that queues no page for `CATCHUP_STALL_SECONDS` (5) is abandoned and its bytes freed. When the last page is queued the region is synced for the client and the bytes are freed.

At the defaults a fully edited default region (128 × 128, 196,812 bytes encoded) takes about 12 s to catch up, and a region at `MAX_REGION_PIXELS` (798,732 bytes) about 49 s.

A client assembles one catch-up at a time, keyed by field, region and seq. A page whose region has no proxy is dropped and counted, with no resync: the server has abandoned that catch-up or is about to (V12). A page at or below a `Synced` region's seq is dropped without a resync and is not a refusal (R8). Pages must come in order: page 0 always starts the assembly afresh (counted `assembly_restarted` for the same key, `assembly_replaced` for another, whose region stays `Unsynced`); a page other than 0 with no assembly is dropped. These are refused and counted, and each drops the assembly and re-arms a resync for the run's end (its last page, or page 0 of another key): `pages` above the region's bound (`max_encoded_len()` over 960), `page >= pages`, a page out of order or repeated, `pages` changed within a run, and bytes that do not decode. At the last page the bytes load as the region's absolute state at `S`; the buffered batches above `S` then apply in order, stopping at the first gap, which sets the region `Unsynced` and flags a resync (G5): no batch is applied past a gap. Only the region being assembled buffers batches, bounded at `MAX_ASSEMBLY_BUFFER_BYTES` (4 MiB) of message bytes; past it the buffer is cleared, the assembly finishes and the region resyncs (G4). A batch for an `Unsynced` region with no assembly is dropped and counted, except seq 1 on a region at its base. A new or lost proxy drops the region's assembly and buffer. Resyncs go one flag a region, under the client's own bucket of `RESYNC_PER_SECOND` (2), from a cursor; `RpcNotConnected` (a replay) clears the flags. Replication can still refuse a resync on the server as `RateLimited`, so a region still `Unsynced` with no assembly `RESYNC_RETRY_SECONDS` (3) after its resync was sent, with its proxy and no refused run in flight, asks again (`resyncs_retried`); a resync the server ignores while it catches the region up costs nothing, and the retries stop once the region syncs or assembles.

Under sustained heavy loss a request could be refused as `RateLimited`: a loss burst holds the reliable `events` stream back, and the requests behind it land together against the server's bucket. Since REPL-42 that bucket holds three seconds of the limit, sized for the longest stall measured on the conditioner's links, and the full-rate bad-link test sees no refusal on its eight seeds; a longer stall can still refuse a request. Such a request is lost with no notice to the caller; it is never a divergence, since the server never applied it and the client applies nothing before its batch.

**Memory (V13).** On the server: unsent batches at most 64 KiB of message bytes a field (about 5,400 edits at the smallest), a quarter of that a sender; at most 16 batches a region a tick; one bit a region for each client (64 clients × 1,024 regions is 8 KiB); and a row a connection for its pixel bucket, its backlog share, its last log tick and one count a refusal reason, all pruned on disconnect in one merge-walk a map (`stats_are_pruned_on_disconnect`, VOX-13). The drain holds one tick's inbox, which replication's rate limit bounds (16 a connection). Catch-ups: at most `MAX_CATCHUP_BYTES_HELD` (16 MiB) over every client, each charged its region's `max_encoded_len()` (one in flight a client, `catch_up_memory_is_one_region`), freed at the last page, on an abandon or a stall, and on disconnect. On a client: one small record a region, each tick's batches, drained that tick, one assembly (at most one region's bound) and one buffer (at most 4 MiB, which covers an edit-to-catch-up rate ratio of up to 5 at `MAX_REGION_PIXELS` with texels; past that the server warns once, VOX-14). Idle ticks, the drain, the flush (with the sync pass) and the follow allocate nothing; a flush where a catch-up waits allocates nothing and a page sent a fixed number of times (3); a follow tick with an assembly in flight and no new page, and one with a full buffer, allocate nothing (`tests/alloc.rs`).

**Edits outside the stream (G7).** The server must change its fields' chunks only through requests. Editing through `VoxelNetFields::chunks_mut` on the server breaks the live stream and catch-up alike: no batch carries the edit, and a late joiner's catch-up includes an edit no live client ever saw. Nothing enforces this.

**Information exposure.** Every client a region reaches gets every edit in it, as it gets every component there; the region radius is the horizon. A batch does not say who sent an edit. The descriptor is global, so every client learns each field's size, caps and fold, and every region it holds says whether it was ever edited. A game that must hide an edit from nearby players does not put it in a replicated field.

## Performance budgets

Measured on the reference machine (README §2.1), optimised. Benches in `euc_voxel/tests`; the two `euc_voxel_net` rows are measured by its tests, not benches.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Meshing one frame's default rebuild budget again (four 32 × 32 chunks of rough ground, about 1,000 quads each, closed) | ≤ 1 ms | 2 ms | `bench_voxel_rebuild_frame` |
| Meshing one such 32 × 32 chunk again | ≤ 0.3 ms | 0.6 ms | `bench_voxel_chunk_rebuild_32` |
| Rebuilding one frame's default budget with two LOD levels per chunk (three such chunks, every level, texels into the atlas) | ≤ 1 ms | 2 ms | `bench_voxel_rebuild_frame_lods` |
| Rewriting one frame's default budget of painted chunks (four 32 × 32 chunks, fine texels and both levels' averages, no meshing) | ≤ 0.25 ms | 0.5 ms | `bench_voxel_paint_frame` |
| Voxel edit bytes each peer receives (`euc_voxel_net`, VOX-08d) | ≤ `voxel.net_edits_kbps` (16 KB/s) plus one tick group (15,776 bytes) | the same | `one_clients_edits_cost_each_peer_a_bounded_byte_rate` in `euc_voxel_net/tests/edits_net.rs`, no bench: 41,140 bytes over 10 s at 4 KB/s, 23.4 bytes a slice |
| Catch-up page bytes each client receives (`euc_voxel_net`, VOX-08e) | ≤ the clamped `voxel.net_catchup_kbps` plus one page (990 bytes) | the same | `a_catch_up_stays_within_its_budget_share` in `euc_voxel_net/tests/catch_up_net.rs`, no bench, at the default budget and at its minimum of 8 KB/s |
| The server's voxel flush, sync pass included, with nothing to send, at 64 clients × 1,024 regions | ≤ 0.25 ms a send | — | `the_sync_pass_cost_at_64_clients_and_1024_regions`, printed, not asserted: 0.11 ms optimised in a cloud container since VOX-12's merge-walk (0.75 ms before); the reference machine's figure is carried to VER-20 |

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | Ahead of need (2D games) | Height fields, merged meshing, pixel material, oblique boxes, sprite figures | A game edits voxels at run time, or maps outgrow one mesh |
| v2 | When a game needs it | Shared vertices, LODs, chunked rebuilds, baked assets, agent surface | — |
