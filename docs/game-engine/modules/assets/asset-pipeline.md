# Asset pipeline (`euc_asset_pipeline`)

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
| Group | assets |
| Layer | L1 Data |
| Crate(s) | `euc_asset_pipeline` (cook graph, scheduling, hot reload, plugin registry), `euc_asset_import` (built-in importers), `euc_ddc` (L0: the derived-data cache, the shared cache behind it and the cook step harness; APIPE-09); `euc_ddc_remote` (L1: the S3-compatible and HTTP shared caches; APIPE-22); cook-farm worker binary (planned) in `euc_asset_pipeline`; `euc_asset_format` (L0, the runtime formats: `MTEX`, `MSPR` and the wire codec, read by runtime crates with no cook code; APIPE-21) |
| Depends on | [memory](../core/memory.md), [math](../core/math.md), [reflection](../core/reflection.md), [platform](../core/platform.md), [runtime-kernel](../core/runtime-kernel.md), [diagnostics](../core/diagnostics.md), [ecs](../core/ecs.md) (entity templates only), [asset-database](asset-database.md), [io-streaming](io-streaming.md) (peer L1 edge; both specs list it, see Integration points) |
| Used by | Processor plugins from [geometry](../rendering/geometry.md), [materials-shaders](../rendering/materials-shaders.md), [audio-engine](../audio/audio-engine.md), [animation](../simulation/animation.md), [destruction](../simulation/destruction.md), [terrain-foliage](../world/terrain-foliage.md), [world-partition](../world/world-partition.md); editor-shell (studio), [engine-mcp](../ai-tooling/engine-mcp.md) (`pipeline.import`, how a harness hands in files it made), [build-system](../build-ops/build-system.md), [packaging-deployment](../build-ops/packaging-deployment.md) |
| Phase first needed | P1 (stub: loose files), P2 (v1), v2 by P4, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** glTF 2.0 import (`.gltf` with embedded or external buffers, and `.glb`) into a scene IR: nodes and hierarchy, meshes with every attribute and one submesh per primitive, PBR materials, embedded PNG and EXR images, external images as their own assets, skins with joints reordered parents first, and animation channels (step, linear and cubic). Missing normals are generated. Missing tangents are generated in the manner of MikkTSpace for glTF and FBX meshes: per-triangle UV frames, weighted by corner angle, with vertices split where UV islands are mirrored so each side keeps its own bitangent sign. FBX imports through ufbx in the `eucalyptus-cook fbx-worker` process (PIPE-D5), converted to Y up and metres. PNG, EXR (half and float, scanline and tiled) and WAV (8, 16, 24 and 32-bit PCM, float) decode with size limits checked first. Meshes are deduplicated, ordered for the vertex cache and overdraw with meshoptimizer, ordered for vertex fetch, and cooked to `MSH2` with snorm16 normals and unorm16 weights. Textures get mips and cook to BC7 (every mode since APIPE-14; mode 6 alone before) for colour and linear data, BC5 for normal maps, or uncompressed RGBA8 for the editor target. Decoders measure the error: over 42 dB on smooth content. HDR sources cook to RGBA16F. Animation clips are resampled and range-quantised per component within a tolerance, and decode to the same bits everywhere. Audio stays PCM. The derived-data cache lives in `.eucalyptus/ddc/v1`, keyed by source hash, importer and processor versions, settings and target, with hit and miss counts, hash checks on read and a size cap with least recently used eviction. `Cooker` cooks every source for a `CookTarget` (`editor`, `pc-client`, `pc-server`) in parallel on kernel jobs. Each cook extracts triangles, vertices, bones, the longest clip, embedded and standalone texture sizes, audio length and source bytes, then runs the asset database's rules against the project's `assetdb/budget_profiles.ron`. A release cook refuses unapproved generated or third-party assets, missing licences and any error, and writes `content.mpak`, `manifest.ron` and the licence report (`licences.json`, which packaging's notices read, and `licences.md`). A playtest cook (`CookMode::Playtest`, `eucalyptus-cook cook --playtest`) writes the same files and reports ship-blockers without refusing them; errors still refuse it. Both pack, as they are, the files with an asset record that no importer reads (fonts, scripts, style sheets), and copy the content's licence texts, credits and source list (`assets.json`) to `notices/` beside the package (`is_notice_file`). A cooked scene (`MSCN` version 2) lists its nodes and the ids of its meshes, materials, embedded textures, skins and clips, so it loads from the package without its source. At run time a game names one `ContentSource`, its `content/` folder or the cook's `content.mpak`, and `Content` (`content.rs`) loads scenes, textures, sounds and files from either through io-streaming with the same calls, giving the same IR: from the folder it imports as the cook does, and from the package it decodes the cooked records, with a scene's parts read together. From the package, meshes are the cook's reordered, quantised vertices and clips its resampled keys, so they match the source within the cook's tolerances. The game client opens it for every game ([runtime-kernel](../core/runtime-kernel.md#game-client)). `HotReload` re-imports and re-cooks a changed source of any type and the sources that read it, and reports what changed. `eucalyptus-cook` runs cook, validate and cache commands. The cook holds each step until its memory estimate (`cook_memory_estimate`: a multiple of the source's size by type) fits under `cook.max_memory_gb` (0 is half the machine's RAM) beside the steps already running, and a step larger than the cap runs alone (`MemoryGate`). `cook.verify_sample_pct` picks that share of sources by id, the same ones every time, and cooks them a second time past the cache; a source whose artifacts differ gets an error, and `SourceCook::verified` records the check. `cook.execution` is read: `auto` and `local` cook on this machine, since there is no farm yet, and `farm` refuses the cook with an error saying so. Agents cook, read the cache and run the validation rules through `asset_cook` (`asset.write`), `asset_cache_stats` and `asset_validate` (`asset.read`) in engine-mcp's `asset` namespace. `SourceLoader::load_mesh` still loads `meshes/box.gltf`, and also GLB and FBX.

**Done (runtime formats in `euc_asset_format`, APIPE-21, done).** The cooked texture (`MTEX`: `CookedTexture`, `TextureFormat`, `TextureUsage`, the BC7, BC6H and BC4 decoders) and sprite sheet (`MSPR`: `SpriteSheetIr`, `ClipIr`, `ClipMode`, `ClipEvent`) records, the half-float conversions and the wire codec live in `euc_asset_format`, an L0 crate that depends on `thiserror` only. The pipeline keeps every encoder, importer, cache key and version constant, and re-exports the moved items at their old paths, with `FormatError` converting to `AssetError` with the same variant and text. The renderer reads cooked records through `euc_asset_format`, and links the pipeline only under `tools`. A decoded `Vec` of `Wire` values reserves no more than the bytes left would hold as its items (`Reader::capacity`), since a value's `MIN` is often far below its size in memory (TERR-30, done).

**Done (bounded texture decode, APIPE-31, done).** `CookedTexture::decode` refuses a texture whose top level is over `MAX_TEXTURE_PIXELS` (16384 × 16384, the cook's own limit, which `MAX_IMAGE_PIXELS` is defined as). `TextureFormat::level_bytes` is checked `u64` arithmetic returning `Option<usize>`, and the block and BC6H decodes size their output with checks, so a crafted `MTEX` cannot overflow a size or ask for an unbounded allocation.

**Done (JPEG, KTX2 and OBJ import, APIPE-02).** `.jpg`/`.jpeg` decode through the `image` crate's `jpeg` feature to sRGB RGBA8. `.ktx2` is read with the `ktx2` crate (Apache-2.0): one 2D image with no supercompression, in RGBA8 (unorm or sRGB), RGBA16F, BC5 or BC7 (unorm or sRGB); its levels are kept, so a cook passes BC7 or BC5 levels through without encoding them again, and the format says colour or linear unless the name or `usage` setting marks a normal map. Other formats (BC1 to BC3, Basis) are refused with the format number. `.obj` is parsed by hand: positions with optional vertex colours, normals (generated when any corner has none), UVs (kept when every corner has one, flipped to a top-left origin), polygons fanned into triangles, negative indices, and a submesh per group or material run; `mtllib` files give the diffuse colour, opacity (`d` or `Tr`, blended below 1) and `map_Kd` texture, which becomes an external texture reference. A missing `.mtl` or unknown `usemtl` is a warning; an index out of range or a number that does not read fails with its line. Sizes are checked before pixels are allocated, as for PNG (`MAX_IMAGE_PIXELS`, `MAX_OBJ_BYTES`, `MAX_OBJ_CORNERS`, `MAX_OBJ_MATERIALS`): an OBJ face is fanned as its corners are read and refused at the triangle that would pass `MAX_OBJ_CORNERS`, each `mtllib` file is read once however often it is named (OBJ importer version 2), and a material, `map_Kd` texture or distinct `mtllib` name past `MAX_OBJ_MATERIALS` (65,536) is refused. `g`, `o` and `usemtl` lines with no face after them add no run, and at most `MAX_OBJ_WARNINGS` (64) warnings are kept, the rest counted in one last entry (OBJ importer version 3). Every texture path sniffs the first bytes (`decode_texture`), glTF files may embed `image/jpeg` and `image/ktx2`, and `Content`, the cook and `load_mesh` read the new formats. `encode_jpeg` and `encode_ktx2` write fixtures for tests and tools.

**Done (importer robustness runs, APIPE-03).** `tests/robustness.rs` mutates a valid fixture for every importer (glTF, GLB, PNG, EXR, WAV, JPEG, KTX2, OBJ, the scene IR the FBX worker hands back, and FBX bytes sent to the worker) with bit flips, byte overwrites, runs of `0xff`, repeated chunks and truncations from fixed seeds. No input may panic or make one allocation over 64 MiB (measured with `euc_memory::CountingAllocator::largest_allocation`); a failure names the importer, seed and case. `cargo test` runs 500 cases per importer (20 through the FBX worker); the ignored `long_robustness_runs` runs 50,000 (2,000), run nightly as `gate.import_robustness` (approved, `reviews/m0-m1-protected-review.md` 1). The 64 MiB bound is what the mutation runs check; a valid header within `MAX_IMAGE_PIXELS` asks for up to about 1 GiB by design. The runs found two faults, now fixed: a primitive naming a missing POSITION accessor panicked inside `gltf-json`'s own validation (refused first now), and an EXR header could claim far more pixels than the file holds and size the decode buffer from it (refused when the pixels could not fit at any EXR compression ratio). This is not `cargo fuzz`: coverage-guided fuzz jobs are still to do.

**Done (the bound sees refused requests, overflow checked nightly, APIPE-33, done).** `CountingAllocator` records a request's size in `largest_allocation` before the system allocator answers, so an input whose request this machine refuses still fails the 64 MiB bound it would pass where memory is larger; a refusal changes nothing else. `gate.import_robustness` builds the release run with `overflow-checks` on, so an arithmetic overflow in an importer fails it.

**Done (cooked textures to the GPU, APIPE-01).** `Content::cooked_texture` returns a texture as cooked: its block format (BC7, BC5, RGBA16F or RGBA8) and every mip, with nothing decoded; a folder image comes as one RGBA8 (sRGB for colour) or RGBA16F level. The renderer's `upload_cooked_texture` creates the matching RHI format and copies every mip in as it is, and decodes to RGBA8 on the CPU only when the adapter has no BC support or a block texture is not whole 4x4 blocks. On the headless device a BC7 texture samples within 2/255 of the CPU decode.

**Done (meshlets, APIPE-07).** Cooked meshes carry meshlets for geometry's cluster culling. `build_meshlets` runs meshoptimizer's builder on each submesh, so a meshlet never mixes materials, with at most 64 vertices and 124 triangles (`MESHLET_MAX_VERTICES`, `MESHLET_MAX_TRIANGLES`, cone weight `MESHLET_CONE_WEIGHT` 0.25). Each `Meshlet` has its submesh, its runs of mesh-vertex indices and local triangles, a bounding sphere and a normal cone (apex, axis, cutoff). `MSH2` is now version 2: after the indices comes an optional meshlet section. `encode_cooked_mesh` always writes it, and `encode_cooked_mesh_with` writes it or not. `decode_cooked_mesh_with_meshlets` reads it and checks every meshlet against its arrays, the limits and the mesh's vertices. Version 1 files still load, without meshlets, and `decode_cooked_mesh` reads either. `MESH_PROCESSOR_VERSION` is 2, and the cook key includes the meshlet limits and cone weight. Tests: `meshlets_cover_every_triangle_once`, `meshlet_limits_hold` (limits, no repeated vertex, spheres that hold their vertices, tight cones on a flat grid, the cooked round trip, a corrupt meshlet refused) and `old_msh2_still_loads`. Geometry takes a cooked mesh's meshlets as triangle groups through `euc_geometry::order_by_meshlets` (GEOM-02); nothing loads them into it yet.

**Done (validated meshlet input, APIPE-23, done).** `build_meshlets` builds nothing for a mesh that fails `MeshIr::validate` (an index past the last vertex or a stream of the wrong length), so a safe call cannot make meshoptimizer read past `positions`.

**Done (mesh simplification, WPART-08, done).** `simplify_mesh` (feature `mesh`) is the engine's wrapper over meshoptimizer's simplifier, built for the world cook's HLOD proxies. It welds the mesh with `optimize_mesh`, gives each submesh a share of a triangle budget in proportion to its size, simplifies each within an error bound (a share of the mesh's extent), and, when asked to force the count, finishes with the sloppy pass, which ignores topology; then it drops emptied submeshes and unused vertices. It never moves or makes a vertex, and the same mesh and settings give the same result. No built-in cook step calls it, so no cooked byte changed and `MESH_PROCESSOR_VERSION` is unchanged; the LOD generation fallback of "What to build" item 5 is still to do. Tests: the five `simplify_*` tests in `mesh.rs`.

**Done (agent surface in this crate, APIPE-13).** The `asset_*` tools (`asset_list`, `asset_inspect`, `asset_preview`, `asset_cook`, `asset_cache_stats`, `asset_validate`, and the asset database's `asset_get`, `asset_query`, `asset_search`, `asset_dependencies`, `asset_dependents`, `asset_provenance` and `asset_record_write`) live in `AssetSurface` behind the `tools` feature, over `euc_agent_surface` without `host`. Names, schemas and versions are unchanged. The renderer sits above this crate, so a host lends the surface a mesh drawer with `AssetSurface::with_mesh_preview`; `euc_engine_mcp` registers it with the renderer's CPU preview (`asset_surface`), and without one a mesh preview fails while image previews work.

**Done (FBX textures and morph targets, APIPE-05).** `MeshIr` carries `morph_targets`: each `MorphTargetIr` has a name, one position offset per vertex and optional normal offsets, checked for length and finite values. The FBX importer turns every blend-shape channel into a morph target, with corners that move apart under a shape kept apart, and turns the base colour, normal, emissive and occlusion maps of each material into scene textures: an image embedded in the FBX (PNG, JPEG, KTX2 or EXR, by its first bytes) is decoded and cooked as a sub-asset, and any other names its file relative to the FBX, which the cook resolves against the FBX's path into an external texture asset and a build dependency. Separate metalness and roughness maps are a warning, since the material wants them packed. Mesh processing carries the offsets through tangent splits, deduplication and reordering, and `MSH2` version 3 writes them after the meshlets as snorm16 of each stream's largest component; version 1 and 2 files still load. The worker's scene IR is now version 2 and refuses any other, and `FBX_IMPORTER_VERSION` and `MESH_PROCESSOR_VERSION` are 3, so old caches miss rather than misread. Tests: `morph_deltas_survive_cook`, `blend_shapes_become_morph_targets` (a generated fixture with two shapes) and `fbx_textures_become_assets` (a cook through the worker). glTF morph targets are not imported yet, and nothing in character rendering reads them (CHAR-04).

**Done (a decoded-image budget per scene, APIPE-24, done).** The images embedded in one glTF or FBX scene may decode to at most `MAX_SCENE_IMAGE_BYTES` (2 GiB) in all, charged in decoded bytes: 4 a pixel at 8-bit RGBA and 16 at float RGBA (EXR, HDR), so 32 embedded 4K 8-bit textures fit, or 8 float ones. Each embedded image is charged as it decodes; once the scene is over, nothing more is decoded and the import fails as an error naming the limit. So an import holds at most the budget plus the one image that crosses it, which `MAX_IMAGE_PIXELS` bounds: the worst case is about 3 GiB of decoded images at 8-bit RGBA and about 6 GiB with a largest float image last, per import. The parent reads at most `MAX_FBX_WORKER_OUTPUT` (4 GiB: the budget plus `MAX_FBX_BYTES` for meshes and animation) of the FBX worker's scene, in a buffer that never grows past the cap, and at most 64 KiB of its error text; it kills a worker that writes more, or whose read fails, and fails the import. Decoding the scene copies the read once. These hold per import: parallel cook jobs each hold their own, so `cook.max_memory_gb` and the job count decide how many run side by side. Both limits are constants beside `MAX_IMAGE_PIXELS` and `MAX_FBX_BYTES`, not settings, because they bound untrusted input (settings.md, "What stays a constant"; accepted by the PR 710 review), and `importers::the_scene_limits_are_pinned` pins them. `import_gltf_scene_within`, `import_fbx_within` and `FbxWorker::import_capped` take a smaller limit for tests.

**Built (the rest of the scene image budget, APIPE-45, done).** An embedded KTX2 is charged every mip it holds as well as the level it decodes to: its levels' bytes, read from its level index without copying, are charged before it decodes, so a scene whose KTX2 levels alone pass the budget decodes nothing more. The parent waits at most `MAX_FBX_WORKER_SECS` (600 s, a constant beside `MAX_FBX_WORKER_OUTPUT` for the same reason) for an FBX worker, from its start to its exit: the worker's output is read on a thread of its own, and past the deadline the parent kills the worker, whether it is silent, still writing under the cap, or has closed its output without exiting, and fails the import. The deadline kills the worker itself, not a process the worker started that inherits its pipes, which the parent would still wait on; the worker starts none (the build spec's APIPE-45 "Still open"). `FbxWorker::import_within` takes a shorter limit for tests.

**Done (BC6H for HDR textures, APIPE-06, done).** In block cooks (`Compression::Block`) an HDR source (sky, probe, emissive; `TextureIr::is_hdr`) now cooks to `TextureFormat::Bc6h`, BC6H unsigned float, 16 bytes a 4x4 block and an eighth of RGBA16F; uncompressed cooks still write RGBA16F. BC6H has no alpha and no negative values, so an HDR source with alpha other than 1 or a negative component stays RGBA16F in a block cook, and so does a float normal map. The encoder writes mode 11 only (one region, 10-bit endpoints, 4-bit indices) and fits in the half-float bit patterns the format interpolates, which is close to log space: the principal axis, two insets of it and the bounding box's four diagonals are tried, then a least-squares refit and endpoint nudges of one and two steps, keeping whatever gives the block the least error. Negative and NaN inputs become 0 and values past the largest half become it. The same texels always give the same bytes, and `TEXTURE_PROCESSOR_VERSION` is 2. `bc6h_decode_block` decodes mode 11 and refuses the others; `CookedTexture::level_rgba16f` gives a BC6H or RGBA16F level as half floats, so `Content` hands HDR textures back as float images. The renderer uploads BC6H as `Bc6hRgbUfloat`, and without BC support decodes it to RGBA16F rather than clamping it to RGBA8. KTX2 files carry it as Vulkan format 143. Tests: `bc6h_round_trip_error_bound` (on gradients that climb 1.1 stops a block, a mean of 0.018 and a worst of 0.09 stops in log2, bounded at 0.025 and 0.12; on channels crossing in two directions, the worst case for one line a block, a mean of 0.042 and a worst of 0.51 stops, bounded at 0.06 and 0.6), `bc6h_blocks_decode_as_written` (flat blocks, a hand-built block, out-of-range inputs, refused modes), `hdr_sources_bc6h_cannot_hold_stay_rgba16f`, the `bc6h_format_golden` cook bytes (an input built from half-float bit patterns, so it is the same on every platform), and in the renderer `bc6h_samples_like_the_cpu_decode` and `bc6h_every_index_matches_the_gpu`, which check the bit layout against the GPU's own BC6H decoder (lavapipe here) bit for bit. Mode 11 roughly matches `intel_tex_2`'s very fast profile; the partitioned modes, which fit two lines a block, and a decoder for all 14 modes are APIPE-14.

**Built (BC6H two-region modes and every mode decoded, LGT-33, done).** The BC6H half of APIPE-14, built for the lighting module's captures and lightmaps. `bc6h_decode_block` (in `euc_asset_format::bc`) decodes all fourteen unsigned modes from one table of bit runs a mode, the table the encoder packs with; the four reserved mode codes are refused. So KTX2 BC6H levels written by any encoder decode on the CPU. `bc6h_encode_block` keeps mode 11's search (now also `bc6h_encode_block_mode11`, which `euc_lighting`'s GPU encoder follows bit for bit), then scores all 32 partitions by a line through each region and, when the best promises less error than mode 11's block, fits the best two in all ten two-region modes (quantised within each mode's delta ranges, two least-squares refits, endpoint nudges within the deltas, each region's anchor oriented) and writes the block with the least error, mode 11 on ties. Only correctly rounded float steps, so the same texels give the same bytes on every machine (`bc6h_encode_is_deterministic` pins a hash of 300 blocks). `TEXTURE_PROCESSOR_VERSION` is 4, which moves every source's cook key. Measured: on `bc6h_round_trip_error_bound`'s gradients a mean of 0.0134 and a worst of 0.0695 stops (mode 11: 0.018, 0.09); on its crossed channels 0.0278 and 0.217 (mode 11: 0.042, 0.51; APIPE-14's `intel_tex_2` basic target is 0.029 and 0.18). The encode costs about 4 to 5 times mode 11's in release on this container (about 76 µs a block on smooth gradients, 92 on noise, against 16 and 25), as one thread a texture. Tests: `bc6h_every_mode_matches_the_gpu` in the renderer, the decoder's table, delta and round-trip tests, `bc6h_two_region_blocks_keep_both_hues`, `bc6h_never_does_worse_than_mode11`. Modes 12 to 14 are decoded, not written.

**Done (audio encoding, APIPE-08, done).** Sounds cook to `EAM1` media through `euc_audio_codec`, which `Content` hands to the audio engine as it is (`Content::sounds_media`; `sounds` still decodes to PCM). A sound's importer settings choose `codec` (`auto`, `pcm16`, `ima_adpcm`, `opus`), `category` (`sfx`, `ui`, `music`, `dialogue`, `ambience`), `kbps` and `loop_start`. `auto` cooks music, dialogue and ambiences, and anything at least `snd.opus_min_ms` long (10 s), to Opus, and everything else to 16-bit PCM. Opus is resampled to 48 kHz by the crate's scalar windowed sinc (the same bits on every host), loops keep their body exactly periodic, stereo with identical channels cooks as mono, and the bitrate comes from the category's `snd.opus_*_kbps` (mono media at 60%, dialogue's value already mono). A sound that may cook to Opus is `PerHost` (since APIPE-34; PCM16 and IMA ADPCM keys hold the codec fingerprint alone): its key holds the codec fingerprint, the target triple and a host math fingerprint, which the cook report and `manifest.ron` record. The release build id hashes the codec fingerprint but not the host math, so identical packages cooked on two hosts share an id. `Content::sounds` falls back to the click placeholder when media fails to decode, as it does when a read or header fails. Tests: `short_sounds_stay_pcm`, `long_sounds_cook_to_opus`, `dialogue_cooks_to_opus_at_any_length`, `audio_cache_key_tracks_settings_and_fingerprint`, `cook_twice_identical` (two projects, the same package bytes) and the client's `content_plays_cooked_opus`. PCM16 media's full scale is 32768, a WAV's (since APIPE-34; it was 32767), so a cooked package's PCM16 equals the loose file's. Packages cooked before this hold `MAUD` audio, which still reads. Not done: the `Determinism` enum and the canonical release host (APIPE-09/10), source formats beyond WAV (symphonia, the importer WP), and loudness normalisation.

**Done (audio codec follow-ups, APIPE-34, done).** A sound keys its cook by this host's maths (`PerHost`) only when it may cook to Opus (`codec: opus`, or `auto` with `snd.cook_opus` on); PCM16 and IMA ADPCM outputs are portable and keyed by the codec's fingerprint alone (`audio_output_key`). A NaN or infinity in a source is refused by every encode and by the cook, naming the asset, the channel and the first bad sample, since it means a corrupt asset. PCM16's full scale is a 16-bit WAV's 32768 (`euc_audio_codec::PCM16_SCALE`, in the encoder, `decode_media`, the ADPCM decoder and the mixer's PCM stream), so a 16-bit WAV goes through the cook exactly; the codec fingerprint names the change, so cached media misses once. The resampling kernel is built once per rate per process. `decode_adpcm_block` refuses a buffer shorter than its block, and `OpusStream::decode` refuses one shorter than a frame, so `Ok(0)` only ever means the end. The `eam_decode` fuzz target in `engine/fuzz` covers `media_format`, `decode_media` and `OpusStream`, with seeds of each codec; no nightly job runs the fuzz targets yet (verification's fuzz workers).

**Built (FLAC, Ogg Vorbis and MP3 sources, AUD-28, review).** `decode_sound` reads them to the PCM a WAV reads to, through `symphonia` behind the default `sounds` feature, with the encoder's padding cut. A cut or damaged file is an error where the file lets a reader tell; an MP3 without a length note or frame checksums does not. FLAC keys are portable; Vorbis and MP3 are keyed by the kind of host too, and all three by the decoder's version. `euc_client` leaves the feature off.

**Done (collider cooking, APIPE-15, done).** A scene's importer setting `collision` (`none`, the default, `hull`, `decompose` or `trimesh`) cooks each of its meshes to a `.mphys` collider through `euc_physics_cook`, a built-in step beside the mesh step. The collider is a sub-asset of type `euc.collider` at `collider/<mesh name>`, beside `mesh/<mesh name>`. The project's `physics.cook_*` settings (`config/physics.ron`, read by `ColliderCookSettings`) give the budgets and the decomposition's detail and concavity, and a per-asset `max_hulls` asks for fewer parts; more than the project allows fails on the `max_hulls` rule, and every budget failure is a cook error naming its rule. The source key holds the mode, the decomposition settings and budgets in canonical form, the kinds' cook fingerprints and `FORMAT_VERSION`, and for hull and decompose (`PerHost`) the target triple and `euc_physics_cook::host_math_fingerprint`, which the cook report and `manifest.ron` record as `host_math_collider`. The release build id hashes `FORMAT_VERSION` and `euc_physics_cook::fingerprint()` but not the host math. An artifact's hash is the cooker's blake3 of the file. `Content::collider` returns a collider's bytes, header checked, for `euc_physics::CookedShapeRef::decode`. Tests: `collider_cook_twice_identical` (every mode, two projects), `collider_hash_is_content_hash`, `collider_key_tracks_settings_and_host_math`, `collider_budget_failure_names_rule` and `build_id_names_collider_cooker`. The cooked scene (`MSCN`) does not list its colliders; their ids derive from the scene's.

**Done (mesh LODs, IO-26, done).** A scene's importer settings `lods` (0 to 6) and `lod_ratio` (0.1 to 0.9, default 0.5) cook coarser copies of each mesh beside it for streaming by distance: see [io-streaming](io-streaming.md), IO-26.

**Built (lightmap UVs from a mesh's own cook, LGT-71, review).** A scene's importer setting `lightmap_uvs` gives each of its static meshes a second UV set for lightmaps: `false` or absent lays out none, `true` lays them out for 4 texels a metre, and a number from 0.25 to 64 is that density in the mesh's own metres. `with_lightmap_uvs` runs on the imported mesh, before `optimize_mesh`, in the cook and in a content folder read through `Content::scene` alike, so a mesh has the same UV at every corner from either. A second UV set of the source wins, and a mesh with joints or morph targets is left as it is. One that cannot be laid out fails the cook, naming the mesh and the setting. Colliders and the mesh processors read the mesh as imported. The cooked mesh is then `MSH2` version 4: version 3 and, at its end, the side in texels the UVs were laid out for (`MeshIr::lightmap_resolution`), which the light bake reads. Every other mesh is still version 3 with the bytes and the cache key it had. Its LODs are cut by the careful pass alone, which keeps the seams, so there may be fewer than `lods` asks for. `SourceLoader::load_mesh` reads no `.meta` and lays out nothing.

**Built (multi-mode BC7, APIPE-14, done).** `bc7_decode_block` (in `euc_asset_format::bc`) decodes all eight BC7 modes through `Bc7Block` (`pack`, `unpack`, `decode`), `BC7_MODES` and the 64 two-subset and 64 three-subset partitions with their anchors; a reserved mode 8 block decodes to zeros, as GPUs do, where only mode 6 decoded before. So KTX2 BC7 levels from any encoder decode on the CPU. The texture cook encodes BC7 with `bc7_encode_block_with` at `cook.bc7_quality`: `fast` is the mode 6 encoder byte for byte (`bc7_encode_block`, which the lightmap bake and the impostor step still call); `balanced` (the default) and `thorough` also try modes 1 and 3 (two subsets) and 0 and 2 (three) on opaque blocks, 4 and 5 (a channel rotated into alpha with its own indices) on every block, and 7 (two RGBA subsets) on blocks with alpha, and keep the block that decodes with the least squared error, mode 6 on ties. Partitions are ranked by each subset's distance from its best line; `balanced` fits the best two a mode and the best rotation, and keeps mode 6 where its block error is at most 128 (about 45 dB on the block); `thorough` fits the best eight and every rotation, every p-bit choice, and nudges each endpoint. Integer error sums and f32 steps in a fixed order, so the same texels give the same bytes on every machine and thread count (`bc7_encode_is_deterministic` pins each quality's bytes). `cook_texture_with` takes `TextureCookOptions`; `cook.bc7_quality` enters the keys of textures and scenes in block cooks when it is not `balanced`; `TEXTURE_PROCESSOR_VERSION` is 5, so every texture re-cooks once. Measured on generated 64 × 64 images, RGB PSNR `fast` → `balanced`: smooth gradients 47.36 → 47.36 dB (mode 6 kept), three independent channels 17.83 → 26.17, hard-edged shapes 25.87 → 51.64, colour with an unrelated alpha 36.85 → 42.11 (alpha 40.77 → 50.34 dB, worst 10 → 4), a four-channel mask 23.43 → 30.92 (alpha 21.29 → 29.08), a normal map 29.82 → 38.34; on the spec's independent-channel image about 34 dB → 41.6 dB. Release, one thread, per block: `fast` 5 to 8 µs, `balanced` 5.5 on smooth content and 30 to 73 on hard content, `thorough` 55 to 330. A level's BC7, BC5 and BC6H blocks spread over the cook's job pool (`TextureCookOptions::jobs`), the same bytes on any worker count; `bench_bc7_4k` (a 4096 × 4096 texture with every level at `balanced`) takes 8.0 s on 4 cores, about 2 s scaled to the budget's 16. Normal maps still cook to BC5. Tests: `bc7_tables_hold`, `bc7_blocks_round_trip`, `bc7_every_mode_matches_the_gpu` (renderer), `bc7_multi_mode_quality`, `bc7_multi_mode_never_does_worse_than_mode6`, `bc7_encode_is_deterministic`, `bc7_quality_setting_reads`, `bc7_quality_changes_texture_keys_only`, `blocks_encode_alike_on_any_worker_count`, `bench_bc7_4k`.

**Built (BC7 within its cook budget, APIPE-39, done).** `balanced` BC7 gives the same bytes as APIPE-14's encoder at about twice the speed on hard content, so `TEXTURE_PROCESSOR_VERSION` stays 5 and nothing re-cooks. Partitions are ranked without estimating most of them: each is ordered by a floor under its estimate (the subset scatter's trace less its Frobenius norm, from the exact integer scatter, then a tighter `sqrt(|S²|)` bound), and the visit stops once a floor ranks after the last estimate kept, with the floors raised past the estimate's rounding so the kept partitions are exactly the full ranking's first (`ranking_keeps_the_full_rankings_best`). A candidate's error is its fits' summed error, checked against its decode in debug builds, and a candidate stops being fitted once it loses; the fits and the mode 6 encoder run integer inner loops the compiler vectorises, with no `unsafe` and no runtime dispatch. On 4 cores (release, median of 5) `bench_bc7_4k` takes 4.12 s where it took 6.43, about 1.03 s scaled to the budget's 16 cores, within the 1.5 s target; content where every block has three independent channels (`measure_bc7_4k_hard`) takes 12.5 s where it took 26.9, about 3.13 s on 16 cores, under the 4 s hard limit. A run on 16 cores is still to replace the scaling.

**Built (BC6H worst case on crossed channels, APIPE-40, done).** The two-region search keeps the best fit in each mode and nudges every mode whose error after the refits is within a quarter of the best mode's (5/4), not only the best, then writes the least error after the nudges. On `bc6h_round_trip_error_bound`'s crossed channels the worst texel falls from 0.217 to 0.1787 stops (APIPE-14's target 0.18) at the same mean, 0.0278 (target 0.029), and the test now holds both targets; the worst was a coarse 8-bit mode that won before nudging where blue crosses a half-float exponent step. The error sums write `x * x`, not `.powi(2)`. The test takes 0.06 s → 0.08 s in release. `TEXTURE_PROCESSOR_VERSION` is 6, so every texture re-cooks once; the impostor step's cache-key version (and `euc_lighting_bake`'s capture and lightmap steps') now carries it, so baked impostors, captures and lightmaps re-bake with it; the nudge ratio is a parameter of one search: the cook (`bc6h_encode_block`: textures, the capture and lightmap bakes, VT pages) nudges within 5/4, while run-time captures keep the best-only nudge, LGT-34's choice and cost (`bc6h_encode_block_runtime` and the GPU encoder's shipping pipeline, 1/1: LGT-34's encoder byte for byte), so baked and run-time captures can differ in a few blocks, always in the cook's favour; parity with the GPU encoder holds per policy, bit for bit on lavapipe at both ratios (review C6).

**Done (data images, APIPE-16, done).** `TextureUsage::Data`, chosen by the importer setting `usage: "data"` (no name suffix selects it), is for an image that carries data rather than colour: a collision or cost map, a mask, a lookup table. It cooks to one level of linear RGBA8 with every texel as authored on every target, never block-compressed and never mipped, and `Content::texture` returns the same `Pixels::Rgba8` bytes with `srgb: false` from the folder and from the package. `decode_data_texture` reads it: an 8-bit PNG, with palette and 8-bit grey PNGs expanded exactly; HDR (EXR), JPEG, KTX2 (which can hold block levels or rows growing up), 16-bit PNG and grey PNGs below 8 bits (which the decoder scales) are refused with an error naming why, in the cook and in a folder read alike. Changing `usage` recooks through the importer settings in the key, and `TEXTURE_PROCESSOR_VERSION` is 3 so a cache entry from before data images, when `usage: "data"` fell back to colour, never serves BC7; no other usage changes its cooked bytes. Tests: `data_image_survives_a_block_cook`, `data_image_has_one_level`, `content_texture_reads_data_exactly`, `lossy_or_wide_data_sources_are_refused`.

**Done (pixel images, APIPE-19, done).** `TextureUsage::Pixel` (string `"pixel"`, wire value 4; the usage's discriminants are its wire values and only grow) is for colour images drawn texel by texel: sprites, tile pages, fonts. It cooks to one level of `Rgba8Srgb` with the decoded texels unchanged on every target, never block-compressed and never mipped; HDR (EXR) and KTX2 sources are refused, in the cook and in a folder read, by `decode_pixel_texture`. An image is `Pixel` by `usage: "pixel"` in its `.meta`, or by the project setting `cook.color_images: "exact"`, which turns the colour fallback into `Pixel` for standalone images (external images a scene names included; embedded scene textures and KTX2 files are unchanged). In an `exact` project, a texture that is a normal map only by its name cooks with a warning naming the `usage: "pixel"` override. `TextureUsage::is_srgb` is true for `Color` and `Pixel`. Only a `Pixel` texture, and a name-rule normal map in an `exact` project, add a cache-key input, so every key of a `filtered` project is unchanged. The contract between the two builds: from a folder, the usage comes only from the name and the `.meta`, so the project default does not reach a folder read, which reports `Color` for an image that is `Pixel` only by that default; the texels, format, levels and `srgb` match the package. Runtime code must not choose sampling or behaviour from the usage. Tests: `pixel_image_survives_a_block_cook`, `exact_projects_cook_colour_images_exactly`, `color_images_leaves_filtered_keys_alone`, `pixel_folder_and_package_reads_match`, `pixel_refuses_hdr_and_ktx2`, `texture_usage_wire_round_trip`, `color_images_setting_reads`.

**Done (Opus behind a default feature, AUD-12, done).** The pipeline's `opus` feature (default) turns on `euc_audio_codec`'s encoder; the `eucalyptus-cook` binary requires it. The project setting `snd.cook_opus` (default `true`) sends long sounds to IMA ADPCM instead of Opus when `false` and refuses an asset whose `codec` is `opus`. A build without the feature cooks by the same setting and errors on any sound that resolves to Opus with `NO_OPUS_COOK`, which names the feature and the setting. The setting shows in a sound's cache key only when it is off, so existing keys and cooked bytes are unchanged.

**Done (sprite sheets, APIPE-17, done).** Two formats join `AssetFormat`. `Json` (`.json`) is plain data: not imported, so the cook packs it as it is and `Content::read` and `text` return it, exactly as before. `SpriteSheet` (`.sheet.json`, matched ignoring case before the plain extension) is a sprite sheet description, imported by the sprite sheet importer (`sprite_sheet.rs`) into `types::SPRITE_SHEET`: the PNG as its sRGB RGBA8 texture, a frame table (each frame's rect in it and its anchor, APIPE-20), one run of frames per direction for each clip, its direction order and its clips (frame durations in milliseconds, play mode, repeat count, named events on frames). The only producer read today is Aseprite's JSON export (`meta.app` is `https://www.aseprite.org/`); any other producer is refused with an error naming the file and the `meta.app` found. The importer maps Aseprite as follows:

| Aseprite | Sheet |
|---|---|
| `frames` as an array or a hash (a hash in document order) | the frames, in order |
| `sourceSize` | the source frame that anchors are measured in; every frame must share it |
| `frame`, `spriteSourceSize`, `rotated` | each frame's rect in the PNG, and its trim offset, which moves its anchor; frames of one rect and anchor (merged duplicates) share a table entry; `rotated: true` is refused |
| `duration` | `durations_ms` |
| `meta.frameTags[].name` | `clip` for one direction, or `clip/<n>` for direction `n`; every clip has every direction with the same frame count; 1, 2, 4, 8 or 16 directions |
| `meta.frameTags[].direction` | `ClipMode`: `forward`, `reverse`, `pingpong`, `pingpong_reverse` |
| `meta.frameTags[].repeat` | `repeat`, from a number or a numeric string; absent or empty loops forever |
| `meta.frameTags[].data` | events, as `event: name@frame, name@frame` |
| `meta.slices[]` named `anchor` | the anchor (bounds origin plus pivot); otherwise the importer setting `anchor`; otherwise bottom centre |
| `meta.slices[]` other than `anchor` | marks (APIPE-54) named as the slice on each played frame its keys cover (a key holds from its `frame` to the next key's; `w` or `h` 0 hides it); a key with a `pivot` is a point at bounds origin plus pivot, one without a rect at its bounds (a 1x1 slice is a 1x1 rect); in pixels from the anchor; `color`, `data` and `center` are ignored |
| `meta.image` | the PNG, in the JSON's folder or below (absolute paths and `..` are refused), a build reference of the sheet |
| no `frameTags` | every frame is one clip named `default` |
| frames outside every tag | left out, with a warning |

The per-asset importer settings are `directions`, `direction_first` (radians, default π/2), `direction_clockwise` (default false) and `anchor` (`"x, y"`). Sizes are checked before allocating: the JSON at most 16 MiB, at most 65,536 frames, frames and the PNG at most 8192 a side and within `MAX_IMAGE_PIXELS`, and the tags' runs at most `MAX_SHEET_RUN_ENTRIES` (131,072) frame indices, summed while the tags are gathered so nothing per frame is collected and the image is not read before those checks. The image must be a PNG, and a direction row is at most 15. The record is `MSPR` version 2 (version 1 records still decode, as a grid; APIPE-20) in a fixed little-endian layout with the RGBA bytes stored as they are, since the package compresses them; it is never block-compressed. The PNG is a build edge of the sheet, so hot reload recooks the sheet when the PNG changes. `ClipIr::frame_at` and `events_between` use integer milliseconds only. Ping-pong clips do not repeat their end frames (0 1 2 1 0 1 2 …), and for them `repeat` counts one-way passes, as Aseprite plays them: `repeat: 2` plays 0 1 2 1 0. `events_between` takes `(from, to]`, so the events of frame 0 at time 0 are the caller's to fire when it starts a clip. `Content::sprite_sheet` returns the same sheet from a folder (imported as the cook does) and from a package, and `euc_renderer`'s `SpriteSheet::from_ir` uploads it to a canvas. The importer joins the robustness runs (JSON, image and record mutations).

**Done (packed sheets, APIPE-20, done).** The importer keeps Aseprite's atlas instead of regridding it: the texture is the PNG, each exported frame a `SheetFrame` (its rect and the sheet anchor minus its trim offset, within `MAX_SHEET_ANCHOR`), frames of one rect and anchor share the index of the first in the export's frame order, and each clip has one run of indices per direction (`SheetLayout::Table`). `MSPR` v2 carries the layout, a grid (`SheetLayout::Grid`) or a table, with its counts bounded before what they size (`MAX_SHEET_TABLE_FRAMES`, `MAX_SHEET_RUN_ENTRIES`, `directions` one of 1, 2, 4, 8 or 16); a v1 record decodes as a grid. The table's structural checks (`check_sheet_table`) and the record's own (`SpriteSheetIr::check`: one run list per clip, `directions` runs each as long as the clip's `durations_ms`) live in `euc_asset_format`; the importer runs them so a broken export fails at cook time naming its file, `decode` runs them, and the renderer runs them before it uploads. The regrid and its growth cap (`SHEET_GROWTH`, `SHEET_PIXEL_FLOOR`) are gone. Sheets key the cache on their own `sprite-sheet` input (`SPRITE_SHEET_IMPORTER_VERSION`, now 2); the shared versions input keeps the sheet importer's old 1, so no other asset's key changed (`a_png_key_is_pinned_and_sheets_key_on_their_own_input`).

**Done (sheet manifests, APIPE-18, done).** `.msheet` is the engine's own sprite sheet format (`AssetFormat::SheetManifest`, importer `msheet`, `MSHEET_IMPORTER_VERSION` 1, type `types::SPRITE_SHEET`): a RON file (`sheet_manifest.rs`, `SheetManifest`) that names its PNG and holds `format` (1), `directions` (default 1), `facing` (`first`: `Right`, `Down`, `Left`, `Up` or `Radians(r)`, default `Down`; `clockwise`, default false), a `layout` and its `clips`. A `Grid(frame, anchor)` lays clips down the image a row per clip and direction, with the bottom centre as its default anchor; a `Table(anchor, frames)` lists frame rects, each frame's anchor being its own `anchor`, else the table `anchor` moved back by its `offset` (its trim offset), else the table `anchor`, else its bottom centre. Clips hold `name`, `durations_ms`, `mode` (default `Forward`), `repeat` (default forever), a table's `runs` (one list of frame indices per direction) and `events`. It imports to the same `SpriteSheetIr` an Aseprite export does, so it cooks to the same `MSPR` record (`msheet_and_aseprite_cook_the_same_record`) and loads through the same `Content::sprite_sheet`. Reading refuses, naming the file: more than 16 MiB; a missing, zero or newer `format` (checked first, by a probe that keeps nothing else); unknown fields (with the line and column); a grid clip with runs; a zero duration or `repeat: 0`; an event past its clip; a frame with both `anchor` and `offset`, or an `offset` with no table anchor; a non-finite facing; a wrong run count or length, an index past the table and a duplicate clip name; and an image outside the manifest's folder or not a PNG (the Aseprite importer's rule and messages). Every list is bounded as it is read (65,536 frames, clips and events in a clip; 131,072 durations or frames in a run; 16 runs in a clip). Only then is the image read, with the Aseprite importer's decoder and limits, and a grid that passes the image is refused. Unused table frames and settings in the `.meta` (which an `.msheet` does not read) are warnings. `SheetManifest::to_ron` writes the canonical text (fields in a fixed order, defaults left out, one pretty layout) and `from_ir` turns any sheet into a manifest, writing anchors only where they differ from a frame's bottom centre. An `.msheet` keys on its own `msheet` input beside the sheets' `sprite-sheet` one; an Aseprite sheet's key is unchanged. The format was derived from the WP's API: the ruling it cites (`reviews/apipe18-manifest-ruling.md`) is not in the repository.

**Built (baked voxel fields in packages, APIPE-49, done).** `.voxbaked` is a format row (`AssetFormat::VoxelBaked`, type `euc.voxel.baked`, importer `voxbaked`): the cook packs the file as the bake wrote it, under its own type, and `Content::read` gives it from the folder or the package, which `euc_voxel::BakedVoxels::load` decodes.

**Done (chunked tilemaps in packages, TILE-05, done).** `.tilechunks` is a format row (`AssetFormat::TileChunks`, data, not imported; type `euc.tilemap.chunks`, importer `tilechunks` at `TILE_CHUNKS_IMPORTER_VERSION` 1): the cook packs the chunked map the tilemap's chunked cook wrote, as it is, under its own type, with its path in the path table, so `IoSource::Path { offset, len }` reads a range of it from the folder, the package or HTTP alike, and `Content::read` gives it whole.

**Built (cooked string tables in packages, UI-34, review).** `.mloc` is a format row (`AssetFormat::LocTable`, "String table", data, not imported; type `euc.ui.loc_table`, importer `mloc` at `LOC_TABLE_IMPORTER_VERSION` 1): the cook packs the table `xtask loc-cook` wrote, as it is, under its own type, and `Content::read` gives it from the folder or the package, which `euc_ui_core::StringTable::from_mloc` reads. The strings are cooked by `euc_loc_tools` and not by a processor here, because the messages and their lint are three layers up.

**Built (animation resampling the same on every host, APIPE-48, done).** Rotation keys are resampled with `euc_math`'s `Quat::slerp_strict`, the engine's slerp on the soft transcendentals, and the quantiser picks its starting width without the platform's `log2`, so a cooked clip is the same bytes on every host and a shared cache may hold it under one key. `ANIM_PROCESSOR_VERSION` (2) keys scene sources only, through their own `anim-processor` input; its slot in every source's `versions` input stays at 1, so a bump recooks scenes and no texture, sound or data file.

**Done (meshes behind a default feature, KERN-18, done).** The pipeline's `mesh` feature (default) holds the glTF, FBX and OBJ importers, mesh optimisation and meshlets (`meshopt`), and the collider cook (`euc_physics_cook`); `tools` and the `eucalyptus-cook` binary require it. A build without it cooks and loads textures, sounds, data and cooked scenes, and refuses a mesh or scene source with an error that names the feature (dev content serves its placeholder unless placeholders are off). The collider format and cooker fingerprint join a package's build id only when it holds a cooked collider, so content without colliders gets the same build id from either build. The importers' versions live in `scene_import.rs`, so cache keys read the same with and without the feature. `euc_materials`, `euc_animation` and `euc_verify` turn it on; a 2D client does not (runtime-kernel spec, KERN-18).

**Done (a browser client links no importers, APIPE-37, done).** The pipeline's `import` feature (default; `mesh` turns it on) holds the image importers: PNG, JPEG, EXR and KTX2 decoding and encoding through `image`, `exr` and `ktx2`. Without it `decode_png`, `encode_png`, `decode_png_texture`, `decode_exr`, `encode_exr`, `decode_jpeg_texture`, `encode_jpeg` and `decode_ktx2` keep their signatures and return an error naming the feature, so the cook refuses an image source and `Content` refuses a folder image (or serves its placeholder); cooked textures, sprite sheets, sounds and scenes load as before. Every dependency `import` and `mesh` turn on is native-only, and `build.rs` sets `cfg(import)` and `cfg(mesh)` only off wasm32, so a browser build is a build without both whatever features it asks for: the 2D client and the 3D one (`world`) build for wasm32 with no importer, mesh optimiser or collider cook. `euc_client` asks for `import`, so a native game still reads its `content/` folder. `xtask check-server` checks it: the pipeline's `LEAN` row bans the image codecs, and `WEB_LEAN` checks the client's closure as a wasm32 build resolves it, with no default features and with `world`.

**Done (a web cook target, APIPE-38).** `CookTarget::web_client()` (`--target web-client`) cooks textures to BC as `pc-client` does; the renderer uploads them as blocks where the device has `texture_compression_bc` and decodes them on the CPU at load where it has not, so the package holds one copy and ETC2 is not cooked. Sounds cook as on every target, Opus included, which a browser decodes through WebCodecs (AUD-20). The release package is written in range chunks of `cook.web_range_chunk_kb` (default 1 MiB, see [io-streaming](io-streaming.md)), so a browser fetches its tables and then whole chunks with HTTP range requests (IO-17). Its package also carries a dependency index (`euc/dependencies`, IO-17, done): each content path with every asset its source's hard dependency closure cooked to, sub-assets included, from which `Content::fetch_start` brings in a game's start content (`ContentSource::Ranged`). Other targets keep their cache keys and build ids. `web-client` is for desktop browsers whose adapters have BC: the CPU decode costs 4 times the memory for BC7 and BC5 and 8 times for BC6H, plus decode time on the page's one thread, so a texture variant for adapters without BC (ASTC or ETC2, a separate package chosen at load) is APIPE-50, required before any mobile-browser target.

**Done (the web cook's start set, IO-20).** `cook.start_content` (comma-separated content paths, `PipelineSettings::start_content`, live) names what a browser needs before the game starts. The `web-client` cooks lay the hard dependency closure of those paths out first in the package (locality 0, the rest 1) and record it in the dependency index as its start set, which `Content::fetch_start` fetches when the game names no start content of its own. A path the cook does not have fails the cook; other targets ignore the setting and keep their bytes. See [io-streaming](io-streaming.md), IO-20.

**Done (an ETC2 web cook target, APIPE-50a).** `CookTarget::web_client_etc2()` (`--target web-client-etc2`, the fifth preset, platform `web`, range chunks) is the package for browser adapters without BC (reviews/apipe50-encoder-ruling.md, option (a)). `Compression::Etc2` cooks colour to ETC2 RGB8 sRGB, or ETC2 RGBA8 sRGB with EAC alpha when a stored alpha is not 255; linear data to the same unorm; normal maps to EAC RG11 from 11-bit values; HDR that BC6H holds to RGB9E5 (`rgb9e5ufloat`, core and filterable in WebGPU, half of RGBA16F); `data`, `pixel` and HDR that BC6H cannot hold are unchanged. The in-house encoder (`etc2.rs`) searches all five ETC2 modes with integer sums and scores each by `euc_asset_format::etc`'s decoder; it is integer only, and colour textures share the cook's `powf` sRGB stage with BC7 (APIPE-51 makes it exact). `MTEX` formats are append only and carry their block geometry (`block_extent`, `block_bytes`) and family (`family()`: uncompressed, BC, ETC2), so a later ASTC footprint is one more value. Every older target keeps its fingerprint, key and cache entries; `TEXTURE_PROCESSOR_VERSION` is unchanged. Measured: ETC2 43.8 and 47.5 dB RGB on APIPE-14's images (BC7's bounds 42 and 41 dB), EAC RG11 47.1 dB, RGB9E5 a mean of 0.0015 stops against BC6H's 0.0134. Until APIPE-50b the renderer decodes these formats on the CPU, impostor atlases and virtual-texture pages in this target stay uncompressed, and the page does not yet pick the variant. Provisional on: APIPE-38.

**Done (the ETC2 package on the GPU and the page's choice, APIPE-50b).** Where the adapter has `texture-compression-etc2`, ETC2 and EAC levels upload as they are (`euc_rhi` gains the formats, `texture_compression_etc2`/`_astc` caps and `DeviceCaps::supports`); elsewhere they take the CPU path, and RGB9E5 uploads as `rgb9e5ufloat` on every device. A web release with both packages lists them in `<meta name="euc-content-variants">` (BC, then ETC2, then BC as the fallback) and the page fetches the first its adapter can load, logging the choice. Measured: ETC2 RGB against BC7 `balanced` on APIPE-14's images from 19.95 / 26.17 to 45.01 / 47.36 dB, with flat multi-colour shapes the weak case (23.88 / 51.64); EAC RG11 normals a mean 0.444 degrees against BC5's 1.150; `bench_etc2_4k` 6.12 s on 4 workers against BC7 `balanced`'s 3.66 s, about 2.9 s projected on 16 cores from 1, 2 and 4 CPU runs, since mip filtering and the sRGB stage run on one thread (over the 1.5 s target, under the 4 s limit; APIPE-52); on an adapter without BC a reference set holds under a third of the CPU path's memory. Provisional on: APIPE-50a.

**Done (ETC2 impostor atlases and virtual-texture pages, APIPE-50c).** In `web-client-etc2`, impostor planes cook to ETC2 RGBA8 (albedo, surface) and EAC RG11 (normals), and virtual-texture pages to ETC2 RGBA8 (sRGB colour, linear), EAC RG11 (normals) and RGB9E5 (HDR that BC6H would hold), all append-only format values; a device without ETC2 decodes impostor planes and transcodes pages to RGBA8 as they land, as it does for BC. Every other target keeps its keys. Provisional on: APIPE-50b.

**Done (an exact sRGB stage, APIPE-51).** The texture cook's sRGB decode and encode read checked-in tables (the transfer function correctly rounded to f32) instead of calling the platform's `powf`, so colour textures cook to the same bytes on every host, as PIPE-D3 asks. `TEXTURE_PROCESSOR_VERSION` is 7, so every texture re-cooks once.

**Review (the 4K texture cook's budget, APIPE-52).** Level preparation (linearising, mip filtering, storing each level) runs on the cook's pool a texel to a slot, so the bytes do not depend on the worker count, and the ETC2 search prunes against the best block so far and scores unclamped paints in closed form, with the same bytes (no version moves). The scaling record (`measure_cook_scaling_4k`) projects BC7 `balanced` at 1.88 s and ETC2 at 2.82 s on 16 workers from a 4-vCPU container, within the 4 s hard limit; the 1.5 s target waits on a 16-core reference run. This projection supersedes APIPE-39's "about 1.03 s scaled" for BC7, which assumed linear scaling.

**Built (tests in every trimmed build, APIPE-41, done).** The pipeline's tests pass in every build a game trims it to: with no default features (a browser build), with `import` alone or with `import` and `opus` (a native 2D game), with `opus` or `mesh` alone, and with the defaults. A test that cooks, decodes or encodes a source image is `#[cfg(import)]`, like the mesh tests' `#[cfg(mesh)]`; sprite sheet refusals that stop before the image is read run in every build against a reader that panics if the image is read; the integration tests that run `eucalyptus-cook` require its `opus` and `mesh`. The pre-merge steps `test no import` (since BUILD-34 part of `test without default features`), `test no mesh cook` and the new `test no mesh cook with opus` run every test target of those builds with no filter, so a new test that needs an importer fails pre-merge until it says so.

**Built (the mesh cook without Opus in pre-merge, APIPE-47, done).** The pre-merge step `test mesh cook without opus` runs every test target of the pipeline built with `mesh` and `remote` and without `opus`, so the pinned keys test checks the sound's key without Opus in ci, not from a hand run. The whole suite takes 39 s in that build against 36 s for the cook tests alone, so the step runs all of it. `euc_build`'s `the_pre_merge_pipeline_reads` lists the step.

**Done (shared cache and the double-cook, APIPE-09, done).** The cache lives in `euc_ddc` (L0; `blake3` and `thiserror` only), re-exported here as `ddc`, so another module's bake step caches without linking the importers. `ddc.shared_url` names a shared cache behind the local one: a folder every machine can reach (a path or `file:///path`; the entries are at `<folder>/v1/entries/ab/<key>`, the local layout). A local miss reads through to it, checks the entry against its hash and keeps it locally; a corrupt shared entry is a miss that a reader neither keeps nor deletes. Only a machine with `ddc.shared_write` writes: it stores what it cooks and uploads a local hit the shared cache lacks. A writer that cannot open the shared cache fails the cook; a reader cooks with the local cache and the report says so; eight shared errors in a row take it offline for that cook. `s3://` and `https://` addresses open the remote backends (APIPE-22, below). `CookStep`, `CookCtx` and `StepRunner` are the harness for steps outside the built-in ones: a step is a named, versioned function from declared inputs to bytes; the runner keys it on its name, version, every input and, for a `PerHost` step, the host tag; `CookCtx` gives it its inputs, seeds for random streams from the key and an order-preserving `par_map`, and no clock, environment or file system. A share of steps (`cook.verify_sample_pct`, picked by key) is cooked a second time with a different worker count and compared, against the first cook on a miss and against the cache's entry on a hit, which is how one machine catches an entry another cooked differently; a mismatch is `StepError::NonDeterministic` and nothing is cached. `Cooker::step_runner` hands out a runner on the cooker's cache; `Cooker::double_cook` and `eucalyptus-cook double-cook` cook every source twice past the cache, on one thread and then across the workers, and list every source whose artifacts differ. Not built from this spec's design: the REAPI remote, manifest and blob two-level keying, the `redb` index, the reflected `Processor` registry (the built-in steps still run inside `Cooker`), and shared-cache retention (since built as a command, APIPE-42, below).

**Done (per-host step keys, APIPE-30, done).** A `PerHost` step's host tag is `euc_ddc::host_tag()`: the full target triple with the C runtime (`euc_ddc::host_triple`, `x86_64-linux-gnu`; the audio and collider keys use the same function) and `euc_ddc::host_math_fingerprint`, a blake3 of sin, cos, tan, asin, acos, atan, atan2, exp, exp2, ln, log2, log10, powf, cbrt and hypot in `f32` and `f64` over 257 fixed inputs, which every build has, with or without `opus`. `StepRunner::new` uses it unless a test passes another, so a runner made outside `Cooker::step_runner` keys per-host steps the same way. A gnu and a musl build on one architecture no longer share per-host keys. Per-host step outputs (cluster builds, HLOD proxies) cooked before it miss once and cook again; the audio and collider keys, which keep their own fingerprints, do not change.

**Built (object-store shared cache, APIPE-22, done).** `euc_ddc_remote` (L1; `euc_ddc`, `euc_tls` and `sha2`) opens `ddc.shared_url` when it is `s3://bucket/prefix` (optional `?region=`, `&endpoint=` and `&style=path|virtual`; region and endpoint fall back to `AWS_REGION`, `AWS_DEFAULT_REGION`, `AWS_ENDPOINT_URL_S3` and `AWS_ENDPOINT_URL`, then AWS) or `http(s)://host/path`, and hands folders to `euc_ddc::open_shared`. Entries keep the folder layout and bytes, so the remote is one more `SharedCache` and every entry is still checked against its hash by the reader. Requests go over a blocking HTTP/1.1 client in the crate (keep-alive, std `TcpStream` or `euc_tls::TlsClient`, every socket timed out at `ddc.shared_timeout_ms`, every body bounded by its declared length and `MAX_REMOTE_ENTRY_BYTES`, 2 GiB); S3 requests are signed with SigV4 when `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY` are set and anonymous otherwise; an HTTP cache may take a bearer token from `EUC_DDC_HTTP_TOKEN`; `EUC_DDC_CA_FILE` adds a studio CA. Credentials are read from the environment only, refused in an address, never sent over plain `http://` except to loopback, and never printed. `SharedCache` gains `contains_many` (pipelined HEADs over up to `ddc.shared_connections` connections), `put_if_absent` (HEAD, then PUT with `If-None-Match: *`) and `write_behind`. `DerivedDataCache::lookup_shared` asks about many keys in one batch and remembers the misses, so their reads make no request; the cooker calls it with every source key before it dispatches. A writer over a remote store sends its writes from one background thread through a queue capped at `ddc.shared_write_queue_mb` (a full queue drops and counts the write, `shared_dropped`); the cook drains it before it reports (`flush_shared`). A writer probes the remote at open and fails the cook if it cannot reach it or is refused; a reader makes no request at open and treats every remote failure as a miss under APIPE-09's eight-error rule. `bench_ddc_remote_batch` (1,000 keys, half present, on the loopback server) takes about 3 ms.

**Done (remote shared-cache hardening, APIPE-44, done).** A retro security read of APIPE-22 found five gaps; all five are closed. No error or report prints a password or token: `euc_ddc::redact_address` cuts everything after the scheme up to the last `@` (no valid address holds one, so a password holding `/`, `?`, `#`, `&` or a space goes whole, and so does an address nested in `?endpoint=`), keeps of a query only a well-formed `region`, `style` and query-free `endpoint` and redacts every other value and any fragment; `DdcError::shared_url` builds the error with it, the error's message applies it again, the S3 endpoint errors quote the endpoint through it, and `eucalyptus-cook ddc-stats` and the agent surface's cache stats print the address through it; an `@` anywhere in an `http(s)://` address is refused, so a password with a `/` never splits into a host, port and path an error would quote. The address, which a project file sets, never chooses where credentials go: `EUC_DDC_HTTP_TOKEN` needs `EUC_DDC_HTTP_HOST` (a host on any port, or `host:port`) and is refused for any other host, and S3 keys go to AWS or to the endpoint `AWS_ENDPOINT_URL_S3` or `AWS_ENDPOINT_URL` names, so an `?endpoint=` in the address is refused with keys set unless the environment names the same endpoint. Every request ends at `ddc.shared_timeout_ms` in all: a name lookup runs on a thread the request stops waiting for (at most 16 such threads at once, counting abandoned ones, so a hung resolver makes a request fail at once rather than pile up threads), a connect gets what time is left, and one watchdog thread shuts the request's socket down when its time is up, which ends a server that dribbles a byte inside every socket timeout, a TLS handshake included; a batched lookup has the time for each window of 64 HEADs. The crate docs now say the hash check catches corruption, not tampering, so a build that ships cooked output reads over `https://` from a store only trusted writers fill, and `ddc.shared_write`'s help says the writer's probe is a read, so read-only credentials pass it and then every write fails.

**Done (lookup cap and address redaction, APIPE-46, done).** The name-lookup cap counts only lookups a request stopped waiting for that still run, so a healthy resolver never fails a request however many connections a cook opens at once; a hung one is still capped at 16 left behind before a request fails at once. `redact_address` prints a query pair whose name is not `style`, `region` or `endpoint` as `<redacted>` whole, name included, and keeps an `endpoint` only when it is an `http://` or `https://` address with no query of its own. A lowercase `region` is still kept as before (kept, see APIPE-46).

**Built (shared-cache retention, APIPE-42, done).** `euc_ddc::retention` holds the policy every backend shares: `RetentionPolicy` (`ddc.shared_max_age_days`, `ddc.shared_max_gb`), `plan` (entries unused past the age go, then the least recently used while the rest is over the cap; nothing used within `PRUNE_GRACE`, an hour, ever goes) and `prune` over a `PrunableCache` (scan, remove, sweep), kept apart from `SharedCache` so the cache a cook holds cannot delete. A key is a hash over the processor, its version and every input, so neither key nor entry names a version; an orphaned entry is found because no cook reads it again. `FolderShare` scans file times (the later of modified and accessed), refreshes a stale modified time on read (best effort, so a read-only mount still works), removes an entry by renaming it into `<root>/v1/trash/`, putting it back if it was used after the scan, then deleting it, and sweeps the trash and day-old temporary files; a reader with the file open reads it whole, and one that opens after the rename misses. `euc_ddc_remote`'s `RemoteShare` scans an S3 bucket with signed, paged ListObjectsV2 (only keys that are entries under the address's prefix) and DELETEs; `open_prunable` refuses an HTTP cache, whose retention is its server's; `s3_lifecycle_rule` prints the bucket rule that expires the entries, the preferred route for a bucket. `eucalyptus-cook ddc prune --shared [--dry-run|--apply] [--max-age-days N] [--max-gb N]` reports entries, bytes, oldest and newest and what it would remove, and removes only with `--apply`; `eucalyptus-cook ddc lifecycle` prints the rule. Nothing in a cook, the editor or the agent surface prunes. Not built: pinning entries for release builds, a mark-from-roots prune that keeps what a given cook reads, and S3 batch deletes.

**Done (virtual textures cooked to `MVTX` pages, APIPE-43, done).** A standalone PNG, JPEG or EXR whose `.meta` importer settings hold `virtual: true` cooks to a streamed virtual texture: `MVTX` version 2 pages as a sub-asset at `virtual` (`virtual_texture_id`, `AssetId::derive(texture, "virtual")`, whatever the sub-asset policy) of the new type `euc.virtual_texture`, and as its main artifact an ordinary texture of the image box-halved until its larger side is at most `cook.vt_fallback_px` (default 256), cooked as its usage asks. The page format follows the usage and target (`vt_page_format`): colour to BC7 sRGB, linear to BC7, normal maps to BC5, HDR to BC6H, or RGBA16F when the image has alpha or negative values; a target that does not block-compress keeps RGBA8 sRGB, RGBA8 or RGBA16F. Pages are cut at the renderer's `r.vt.page_size`, read from `config/renderer.ron` as the runtime reads it (`VtCookSettings`, `Cooker::set_vt_settings`), with `cook.bc7_quality`, one job a page on the cooker's kernel job system. `virtual_address: "wrap"` cooks tiling borders. KTX2 sources, `data` and `pixel` images, sides that are not powers of two or smaller than a page, and a `virtual` or `virtual_address` of the wrong kind are cook errors with a reason. A virtual texture's source key adds `virtual-texture` (`VT_COOK_VERSION`, `MVTX`'s version, the page size, the fallback size, the border and the BC7 quality); every other key is unchanged. To make the step possible the VT layout and `MVTX` format moved from `euc_renderer_vt` to `euc_asset_format::vt`, and `cook_virtual_texture`, `cook_virtual_texture_hdr` and `VtCookDesc` to `euc_asset_pipeline`; the renderer crate re-exports them at their old paths and turns `VtFormatError` into its `VtError`, and no byte changed. `Content::virtual_texture(path)` gives the pages' id in a package. Not built: virtual images inside scenes, per-folder defaults, a memory estimate by decoded size, mips that renormalise normal maps, the reflected `Processor` registry the renderer would register the step through.

**Note (WPART-28, done).** `eucalyptus-cook` runs a command it does not have as `eucalyptus-cook-<command>` from beside itself, with the remaining arguments, and exits with its code; a module above the pipeline adds cook commands that way with no crate edge from here. World partition's `eucalyptus-cook-world` is the first (`eucalyptus-cook world hlod`); lighting's (`light bake`) and the tilemaps' (`tilemap import`, `tilemap chunks`; TILE-18, review) and terrain's (`terrain shelter`; TERR-43, review) work the same way.

**Done (the impostor step, GEOM-05, done).** `impostor_cook` (feature `mesh`) bakes a cooked mesh and its materials to a cooked impostor (`MIMP`) through geometry's baker (`euc_geometry_build`, with `euc_geometry_format`; both L0). It is a cook step over `StepRunner` (`euc.geometry.impostor`, `Strict`): its recipe names the mesh and each texture by content hash, the bytes it reads through `ImpostorAssets` are checked against it, frames are drawn through `CookCtx::par_map`, and `Compression::Block` stores the atlases as BC7, BC5 and BC7 with this crate's block encoders. `ImpostorCookSettings::from_values` reads `geo.build.imposter_views` and `geo.build.imposter_atlas_px`. The cook binary does not call it: the modules that place impostors (foliage, world partition) do. Design and limits: geometry's build spec, GEOM-05.

**Done (bounded clip decode, APIPE-29, done).** A cooked clip's header must match what the cook writes (rate up to 1 kHz, up to an hour, frame count from the two), and decoding refuses a clip whose `to_ir` would make more than 64 Mi values before it allocates; the cook refuses the same clips. The budget limits real content: 200 joints with three tracks each at 30 Hz reach it at about 13 minutes, so a longer take is split into clips at import, as the cook's error says.

**Done (mtl read cap, APIPE-32, done).** One OBJ import reads at most `MAX_OBJ_MTL_BYTES` of `.mtl` files in all, however many spellings name them.

**Done (each mtl read bounded, APIPE-36, done).** The `.mtl` read callback (`MtlRead`) is given the bytes left under the cap and reads at most one more, so a single huge `.mtl` is refused without being read whole: the cook reads a prefix of the file, `load_mesh` uses `Vfs::read_prefix` (and its hashed `extra` stays within the cap), and `Content` sends a path request with a length.

**Done (validate reports problems, APIPE-28, done).** `asset_validate` reports sidecars it could not index, and its read-only test watches the whole project tree.

**Done (usage strictness and pinned keys, APIPE-35, done).** An unknown texture `usage` is refused, cache keys are pinned for a PNG, a scene and a sound, and the 2D top-down template cooks its pixel art exactly.

**Done (source generators, PROC-22, done).** A `SourceGenerator` (`Cooker::add_generator`) claims content paths and turns each into source files with their provenance; `Cooker::generate_sources`, run first in every cook, runs every generator, checks every path (content-relative, not a `.meta`, not a generator's source, made by one source only, not a file a person changed and recorded since), and writes nothing if any generator fails or any path is bad. Then only files whose bytes changed are written, and each version is recorded through `AssetDb::record_write` (never approved). A playtest or release cook is refused while generation has errors; a development cook goes on with what is on disk, and `CookReport::generated` says what happened. It is narrower than this spec's `Processor` registry: one hook, before import, for steps whose outputs are sources. Procedural bakes (`euc_procgen_bake::BakeGenerator`) are the first.

**Done (mesh processors, LGT-30, done).** A `MeshProcessor` (`Cooker::add_mesh_processor`) makes sub-assets from each cooked mesh: the scene cook runs every processor, in the order added, over every mesh after its own cook and collider, with the mesh as imported (joints and blend shapes intact), its cooked `MSH2` bytes and the scene's importer settings, and a `MeshProcessorCtx` holding the cook's `StepRunner` (and, in `Cooker::double_cook`, a `fresh` flag that says to work past the cache). Each output is the sub-asset `<kind>/<mesh name>`, its id derived from the scene's as every sub-asset's; a kind that is not a lowercase word, a built-in kind (`mesh`, `texture`, `material`, `skeleton`, `animation`, `collider`), a kind written twice or a processor's error fails the scene with the processor's and mesh's names, and warnings join the scene's. Each processor's name and `key()` join a scene's source key, only for scenes and only when one is registered, so a cooker without one keys and cooks as before. It is the narrowest form of this spec's `Processor` registry: one hook, after the mesh cook, whose outputs are sub-assets of a mesh. Lighting's distance fields and surface cards (`euc_lighting_bake::MeshGiProcessor`) are the first.

**Done (textures in mip levels, IO-06).** A release package splits a texture with mips larger than `cook.stream_tail_px` (default 128, live; 0 turns it off) into package levels: level 0 is the mip tail, an ordinary `MTEX` record of the mips whose larger side is at most the tail, and each larger mip is a level of its own, an `MTXL` record (`euc_asset_format::TextureMipLevel`), next coarser first. A texture inside the tail keeps its one level and its bytes, and the tail joins the build id only when a texture splits. `Content::cooked_texture` and `Content::texture` read every level at once and assemble the texture (`CookedTexture::from_stream_levels`), so callers see the same texture; `Content::streamed_texture` reads level 0 alone and returns a `StreamedTexture` (id, tail, each level's size) for io-streaming's `LevelStreamer`, which brings the larger mips in by distance ([io-streaming](io-streaming.md), IO-06).

**Done (named boxes and points on sheet frames, APIPE-54, done).** A sheet carries marks: `SpriteSheetIr::marks`, each a `SheetMark { frame, name, shape }` with `MarkShape::Rect { at, size }` or `MarkShape::Point`, in pixels from the frame's anchor (x right, y down, so trimming moves none), on a table frame or, for a grid, the cell `(clip * directions + direction) * columns + column`. A game reads them by name and gives them meaning (hit and hurt boxes, attach and muzzle points); the engine names none and the renderer ignores them. `SpriteSheetIr::frame_index`, `marks_of`, `mark` and `marks_at` (through `ClipIr::frame_at`) look them up. The record keeps them strictly ascending by frame and name (a name once a frame), at most `MAX_SHEET_MARKS` (131,072), names of 1 to 64 bytes, rects non-empty, every edge within `MAX_SHEET_ANCHOR` (`check_sheet_marks`, run by `check`, `decode` and both importers). `MSPR` is version 3, with the marks after the clips; v2 and v1 records decode with none. The Aseprite importer maps every slice but `anchor` (table above), bounds the total over the played frames before it makes any, refuses keys out of frame order or past the frames and two slices of one name on a frame, and merges duplicate frames only when their marks match too (`SPRITE_SHEET_IMPORTER_VERSION` 3, so every Aseprite sheet's key moved). `.msheet` format 2 holds `marks` in any order (sorted and checked as read; refused in a format 1 file); `to_ron` writes format 1 when there are none, so existing files are unchanged (`MSHEET_IMPORTER_VERSION` 2). An Aseprite sheet with slices and its `from_ir` manifest still cook to the same record. Ruling: `reviews/apipe54-ruling.md`.

**Built (heightmap files for terrain, APIPE-11, review).** `decode_heightmap(bytes, raw_size)` reads a 16-bit greyscale PNG (behind `import`; 8-bit, colour, alpha and palette PNGs are refused with their reason) or a little-endian `u16` RAW (its stated size, or a square of exactly `2 · n²` bytes; no feature needed) into a `Heightmap` of plain samples, each side 2 to `MAX_HEIGHTMAP_SIDE` (16,385) checked before anything is allocated. Terrain's `heightmap_samples` turns them into source heights (see [terrain-foliage](../world/terrain-foliage.md)); this crate depends on no world crate, and import writes source tiles, so it has no cook step or key. Ruling: `reviews/apipe11-ruling.md`.

**Built (glTF morph targets, APIPE-56, review).** A glTF primitive's `targets` become the mesh part's `MeshIr::morph_targets`, positions and normals, sparse accessors included, in the file's order, so its imported weight tracks have shapes to drive. Names come from the mesh's `extras.targetNames` (what Blender, Maya and VRoid write), else the primitive's, else `target0`, `target1` and so on. Vertices split along mirrored UVs keep their offsets. The deltas are bounded before any is read (1 GiB a file), and a file whose primitives differ in target count, or that sets non-zero default weights, warns. `GLTF_IMPORTER_VERSION` is 4, so every source cooks again once. A game finds a shape by name with `euc_geometry`'s `MorphTargets::index_of`, and `euc_client::morph_targets_from_ir` makes the GPU's targets from an imported mesh. Tests: `morph_targets_are_imported`, `unnamed_targets_are_numbered_and_default_weights_are_reported`, `hostile_morph_targets_are_refused`, `morph_targets_keep_their_order_and_names`.

**Still to do.** ASTC (APIPE-55), BC1 to BC3 and Basis KTX2 files, DDS, USD and Alembic. glTF default morph weights are not imported (the importer warns when a file sets one). AIFF import and loudness normalisation, the REAPI remote cache, the cook farm (so `auto` never sends a batch away), the determinism sandbox (the verify sample re-cooks in the same process) and coverage-guided fuzz jobs. OpenUSD is not a dependency. Its licence is not chosen. Generated tangents follow MikkTSpace's method but are not bit-identical to it, so a normal map baked against MikkTSpace can differ slightly at seams. `Content` loads whole assets and blocks until their reads finish, so a game loads before it plays; a texture's larger mips stream by distance only for a caller that uses `Content::streamed_texture` and io-streaming's level streamer (the client does for a spawned scene's textures, IO-27), and a mesh's LOD levels (IO-26) are drawn through the streamer by no client yet (IO-30). `Content::texture` still decodes compressed textures to RGBA8 for CPU users; the GPU path uses `Content::cooked_texture`. The standard material's normal unpack reads three channels, so a BC5 normal map uploaded as blocks needs a two-channel unpack (`NormalMapUnpack { two_channel: true }`) in the material that samples it. Per-folder import defaults, so a project with 2D and 3D content need not mark its 3D textures `usage: "color"` in an `exact` project; folder reads that see the project default (a `Content` option, or per-folder defaults); mips for pixel textures on meshes.

**Built (a missing scene as an error, APIPE-57, review).** `Content::require_scene` fails where `Content::scene` would draw a placeholder.

## Purpose and scope

The asset pipeline turns source content (glTF meshes, EXR textures, WAV recordings, motion
capture, USD scenes, procedural graphs) into **cooked assets**: platform-optimised, compressed,
streamable runtime data. It does this deterministically, incrementally and at farm scale, so a
flagship world of millions of assets cooks in under an hour with a warm cache and a single
changed texture shows up in a running editor in under a second.

Two properties matter more than any individual importer:

1. **Determinism.** The same inputs, settings, processor versions and target always produce
   byte-identical output. This is what makes the derived-data cache shareable across hundreds of
   machines and agents, makes cooks reproducible for certification, and lets verification gates
   compare cooked output to goldens.
2. **Content-addressed caching.** Every cook step is a pure function keyed by the hash of
   everything it reads. If the key exists in the cache (local or shared), the step is skipped.

**In scope**

- Importers: glTF 2.0, FBX (via converter), USD, OBJ, PNG, JPEG, EXR, HDR, KTX2/DDS, WAV, FLAC, Ogg, Alembic, plus engine-native RON assets (entity templates, data tables).
- Processors: mesh optimisation (vertex cache, overdraw, quantisation), meshlet/cluster build (plugin from geometry), texture compression (BC1–BC7, BC6H, ASTC), mip generation, audio encoding (Opus, ADPCM), animation compression (plugin from animation), shader compilation (plugin from materials-shaders), convex decomposition and collision cooking, fracture pre-computation (plugin from destruction).
- Cook graph: per-asset build steps with explicit inputs, outputs and cache keys; scheduling on kernel jobs locally and on a cook farm.
- `CookTarget`: platform + quality tier + feature flags (e.g. `console-baseline/high`, `pc-min/low`, `server/headless`).
- Derived-data cache (`DerivedDataCache`): local content-addressable store plus shared remote cache with read-through and write-back.
- Dependency tracking and incremental re-cook driven by the [asset-database](asset-database.md) graph.
- Cook farm distribution: remote execution of cook steps on worker machines with hermetic inputs.
- Hot reload: watch sources, re-import, re-cook, publish `AssetChanged` so running editors and games swap data.
- Processor plugin API so higher-layer modules register their own processors without the pipeline depending on them.
- Cook reports: what was cooked, cache hit rates, slowest steps, budget violations per asset.
- Import of harness-made files with `Origin::Generated` provenance, and their post-processing to engine limits (decimate to the triangle cap, resize textures, loudness-normalise, UV and LOD-ready source checks, skeleton retarget) against asset-database budget profiles.

**Out of scope (owned elsewhere)**

- Asset identity, metadata, search, provenance and validation rules: [asset-database](asset-database.md) (the pipeline runs its rules at `OnImport` and `PreCook`).
- Runtime loading, residency and package reading: [io-streaming](io-streaming.md).
- Final shipping packages, patches, chunking and DLC: [packaging-deployment](../build-ops/packaging-deployment.md) (it consumes `CookedArtifact`s).
- CI orchestration and build profiles: [build-system](../build-ops/build-system.md) (it invokes cooks).
- Algorithms inside domain processors (meshlet clustering, shader compilation, ACL-class compression): the owning modules ([geometry](../rendering/geometry.md), [materials-shaders](../rendering/materials-shaders.md), [animation](../simulation/animation.md)); the pipeline hosts and schedules them.
- Running models to make content: no engine crate does this (README D13). A harness makes the files outside the engine and imports them here (item 21). Review is a task on the [agent-orchestration](../ai-tooling/agent-orchestration.md) task board.
- Procedural world baking logic: [procedural-generation](../world/procedural-generation.md) (registers as processors).

## What to build

1. **Asset type and processor registry**: startup registration of `Importer`s and `Processor`s with name, version, input/output types and a settings schema (`euc_reflect`); conflicting registrations are startup errors.
2. **`Importer` trait and built-in importers** (`euc_asset_import`): parse source files into engine **intermediate representations** (IR: `MeshIr`, `TextureIr`, `AudioIr`, `AnimIr`, `SceneIr`, `SpriteSheetIr`; the sprite sheet importers read Aseprite's `.sheet.json` export and the engine's own `.msheet` manifest), extract sub-assets and references, and run in a crash-isolated worker process for C/C++-backed parsers.
3. **Intermediate representations**: reflected, versioned plain-data types shared by importers and processors (positions in `f32` local space plus `f64` scene placement, explicit units and axes converted to engine conventions at import).
4. **`Processor` trait**: pure function from IR + settings + `CookTarget` to one or more `CookedArtifact`s; declares every input it reads so the cache key is complete.
5. **Built-in processors**: mesh optimisation and quantisation, LOD generation fallback (simplification), texture mip/compress (data images, `usage: "data"`, and pixel images, `usage: "pixel"` or `cook.color_images: "exact"`, skip both and keep their exact texels), normal-map and channel packing, audio encode, collision cook (convex hull, decomposition, trimesh BVH), data-table compile, entity-template compile.
6. **Cook graph builder**: per requested root set, expand the [asset-database](asset-database.md) dependency closure, instantiate import and process steps, compute cache keys bottom-up, and schedule only cache misses.
7. **Cache keys**: `blake3(step kind, processor name, processor version, settings hash, sorted input ContentHashes, CookTarget key, tool versions)`; no timestamps, paths or machine data.
8. **`DerivedDataCache`** (`euc_ddc`): local content-addressable store (sharded directories, size-bounded, LRU eviction) and remote backends (HTTP/S3-compatible object store, plus a gRPC remote-execution-API-compatible CAS) with read-through, async write-back and integrity check on read.
9. **Local cook scheduler**: runs steps as kernel jobs at `TaskPriority::Background` in the editor (raised to normal for interactive requests), with per-step memory estimates so concurrent steps stay within the cook memory budget.
10. **Cook farm**: coordinator service that accepts `CookRequest`s, splits the graph into hermetic steps, dispatches to workers, collects artifacts into the shared DDC; workers are the same binary in `--worker` mode; supports heterogeneous workers (GPU-equipped for texture/ML steps).
11. **Determinism harness**: sandbox that denies wall-clock, environment variables, unordered iteration and unseeded RNG inside processors (debug-build checks), and a double-cook check that compares outputs.
12. **Incremental re-cook**: on source or settings change, invalidate by key (not by timestamp); reverse dependencies come from the asset database.
13. **Hot reload service**: source watcher (through `PlatformFs` watch) → debounce (100 ms) → re-import → re-cook affected artifacts at interactive priority → write to DDC → `Vfs::invalidate` → `AssetChanged` event → consumers reload.
14. **Cook-on-demand mount**: implements `MountSource` from [io-streaming](io-streaming.md) so the editor and dev builds read cooked data straight from the DDC and cook missing artifacts on first request.
15. **Dev package writer**: optional `.mpak` dev packages per cell for fast dev-build boot, using `PackageFormat` from io-streaming.
16. **Budget checks**: after processing, the pipeline extracts the metrics (triangle count, texture size, audio length, bone count) and runs [asset-database](asset-database.md)'s `budget.profile` rule; violations become `ValidationResult`s on the record. The pipeline defines no budget check of its own.
17. **Cook reports**: per-run JSON and HTML report (cache hit rate, step timings, top-N slowest assets, budget violations, determinism mismatches) for humans, CI and agents.
18. **Editor integration**: import dialog with settings inspector, drag-and-drop import, re-import, cook status panel, per-asset "why did this re-cook" explanation (key diff).
19. **Agent surface**: import, cook, explain cache key diffs, query cook status and reports (see Agent surface).
20. **Fixture corpus**: curated source assets for every importer (valid, edge-case and malformed), plus synthetic large-world corpora for farm benchmarks.
21. **Harness-made file import**: `pipeline.import` with a `provenance` of `Origin::Generated` (the harness reports model, version, prompt hash and task). `OnImport` rules run first (provenance, consent for voice and likeness, budget profile). On a budget-profile failure the pipeline runs one post-processing pass (decimate to the triangle cap, resize textures, EBU R128 loudness-normalise, UV and LOD-ready checks, retarget onto a named skeleton), records it as a second provenance entry, and re-checks. A second failure leaves error findings; the review task on the task board stays open until a person marks it done. Files go through the same crash-isolated importers as any untrusted file.

## How it works

### Data flow

```mermaid
flowchart LR
    SRC[Source file + .meta] --> IMP[Importer<br/>parse, convert units/axes,<br/>extract sub-assets + refs]
    IMP --> IR[(IR in DDC<br/>MeshIr, TextureIr, ...)]
    IMP -->|records, refs| DB[asset-database]
    IR --> PROC[Processor chain<br/>per CookTarget]
    DB -->|reverse deps, closures| GB[Cook graph builder]
    GB --> PROC
    PROC --> ART[(CookedArtifact in DDC<br/>content-addressed)]
    ART --> DB2[asset-database<br/>cooked hashes]
    ART --> MOUNT[DDC MountSource<br/>dev runtime / editor]
    ART --> PKG[packaging-deployment<br/>.mpak for ship]
    ART --> EVT[AssetChanged event<br/>hot reload]
```

Import and processing are separate, cached stages. Import output (IR) is cached by the source
hash and importer settings, so changing only a compression setting re-runs processing without
re-parsing a 2 GB FBX.

### Cook graph and cache keys

For a `CookRequest` (roots + targets), the graph builder:

1. Asks the asset database for the dependency closure of the roots over `Hard` and `Build`
   edges, in topological order.
2. Creates one **import step** per source file and one **process step** per (asset, processor,
   target). A process step's inputs are the IR of its asset, the cooked outputs of any `Build`
   dependencies it reads (e.g. a material reads compiled shader modules), and its settings.
3. Computes keys bottom-up:

```text
import_key  = H("import", importer.name, importer.version, settings_hash, source_hash, tool_versions)
process_key = H("process", processor.name, processor.version, settings_hash,
                target.key, sorted(input_keys_or_hashes), tool_versions)
H = blake3, fields length-prefixed, settings hashed via euc_reflect canonical binary
```

4. Looks each key up in the DDC (local, then remote). Hits are skipped; misses are scheduled.
5. Runs misses in dependency order: locally as kernel jobs, or remotely on the farm.

A texture's usage, which picks its processing, resolves in this order: the asset's `.meta`
`usage`; a per-folder default (not built yet); the name rules (`_n`, `_normal` and `_nrm` give
`Normal`, `.exr` gives `Linear`); the project default `cook.color_images` (`exact` gives `Pixel`);
then `Color`. So `usage: "color"` in a `.meta` keeps one image filtered in an `exact` project.

A standalone image whose `.meta` sets `virtual: true` is a virtual texture (APIPE-43): beside an
ordinary texture of at most `cook.vt_fallback_px` a side, it cooks to `MVTX` pages at the
renderer's `r.vt.page_size` in the format its usage picks (BC7 sRGB, BC7, BC5, BC6H; RGBA16F where
BC6H cannot hold it; RGBA8 or RGBA16F on a target that does not block-compress), a sub-asset at
`virtual`. `virtual_address: "wrap"` cooks tiling borders. KTX2 sources, `data` and `pixel`
images, and sides that are not powers of two are refused. Its key adds the VT cook's version,
`MVTX`'s, the page size, the fallback size, the border mode and the BC7 quality.

Keys never include paths, timestamps, user names or machine IDs. Moving an asset does not
change any key; renaming its file does not re-cook it.

### Determinism rules

Processors must be pure functions of their declared inputs. The harness enforces this:

| Source of non-determinism | Enforcement |
|---|---|
| Wall-clock time, env vars, machine info | Not reachable: processors get a `CookCtx` with no clock or env API; debug builds deny via a lint on `std::time`/`std::env` in processor crates |
| Hash map iteration order | Lint: `HashMap`/`HashSet` iteration in processors is denied; use `BTreeMap` or sorted vectors |
| Parallel reduction order | `CookCtx::par_map` returns results in input order; floating-point reductions use fixed-order tree sums |
| Unseeded RNG | `CookCtx::rng(stream)` provides a seeded `Rng` derived from the step key |
| Third-party tool versions | Tool binaries are content-hashed and included in `tool_versions` |
| GPU-based processors (texture compression on GPU, ML) | Allowed only if output is verified identical across the farm's GPU classes; otherwise marked `nondeterministic` and keyed by GPU class |
| Float behaviour across CPUs | Processors that must match across x86/ARM workers use `euc_math` deterministic float mode |
| Third-party CPU encoders whose float output varies by host (libopus: platform libm in its analysis, FMA contraction on some compilers) | Marked `PerHost`: the cache key includes the host target triple and a host math fingerprint (a blake3 of the libm functions the encoder calls over fixed inputs), the double-cook compares runs on the same host class, and release cooks run these steps on the canonical cook host (a pinned container on x86-64-v3) so shipped bytes and patches do not change with the machine. A processor leaves `PerHost` for `Strict` once the farm's double-cook shows identical bytes across triples |

The nightly **double-cook** job cooks a sample on two different worker classes and compares
artifact hashes; any mismatch is a release-blocking finding.

### Derived-data cache

```text
            ┌────────────── local DDC (per machine) ─────────────┐
lookup(key) │ index: key -> (blob hash, size, last_access)        │ hit -> return
            │ blobs: sharded CAS dirs  ab/cd/<blake3>             │
            └───────────────┬────────────────────────────────────┘
                            │ miss
                            ▼
            ┌────────────── shared DDC (team / studio) ───────────┐
            │ object store (S3-compatible) or REAPI CAS + action  │ hit -> copy to local
            │ cache; regional replicas near cook farm             │
            └───────────────┬────────────────────────────────────┘
                            │ miss
                            ▼
                     execute step (local job or farm worker)
                            │
                            ▼
               write local (sync) + shared (async write-back)
```

- **Two-level keying**: `action key → artifact manifest` (list of output blob hashes and
  metadata), and `blob hash → bytes`. Identical outputs from different actions share storage.
- **Integrity**: blobs are verified by hash on read from remote; a corrupt blob is deleted and
  the step re-run.
- **Write policy**: only CI and farm workers write to the shared cache by default; developer
  and agent machines read from it and write locally (`ddc.shared_write` cvar), which prevents a
  broken local toolchain from poisoning the shared cache.
- **Eviction**: local LRU bounded by `ddc.local_max_gb`; shared cache uses time-since-last-access
  plus "pinned for release builds" retention.
  Built so far (APIPE-42): the shared cache is pruned by an explicit command, never on its own
  (`eucalyptus-cook ddc prune --shared`, a dry run unless `--apply`), by time since last use
  (`ddc.shared_max_age_days`) and a size cap (`ddc.shared_max_gb`), least recently used first,
  sparing anything used in the last hour. A folder share's last use is its file times; an S3
  bucket's is the write time, and its preferred retention is the bucket lifecycle rule
  `eucalyptus-cook ddc lifecycle` prints; an HTTP cache's is its server's. Release pinning is
  not built.

### Cook farm

```mermaid
sequenceDiagram
    participant C as Client (editor, CI, agent)
    participant K as Coordinator
    participant W as Workers (CPU / GPU classes)
    participant D as Shared DDC
    C->>K: CookRequest(roots, targets)
    K->>D: batch lookup action keys
    D-->>K: hits / misses
    K->>W: dispatch miss steps (inputs by hash)
    W->>D: fetch input blobs
    W->>W: run processor (hermetic sandbox)
    W->>D: write outputs + manifest
    W-->>K: step done (key, outputs, timings)
    K-->>C: progress stream, final CookReport
```

- **Hermetic steps**: workers receive inputs only by hash, so any worker can run any step.
- **Scheduling**: critical-path-first (longest remaining path in the graph) with worker-class
  affinity (GPU steps to GPU workers) and data locality (prefer workers that already hold the
  input blobs).
- **Elasticity**: workers are containers; the coordinator scales a pool based on queue length
  (integration with the same fleet tooling as [online-services](../networking/online-services.md) is optional, not required).
- **Fault tolerance**: steps are idempotent; a worker failure re-queues its steps; a step that
  fails on three workers is reported as a content error with the importer/processor log.

### Hot reload

```text
t=0     source saved (editor, external DCC tool, or agent)
+0-100ms watcher event, debounce
+5ms    asset-database: record update, reverse deps (≤ 20 ms budget)
+…      re-import (cached if only settings changed)
+…      re-process affected artifacts for the editor's CookTarget only, interactive priority
+…      write local DDC, Vfs::invalidate([ids])
+…      AssetChanged { id, old, new } event → consumers re-request through io-streaming
budget  textures/materials < 1 s end to end, meshes < 3 s (README §2.5)
```

Consumers handle `AssetChanged` by re-loading through `euc_io` and swapping at a safe point
(renderer: next frame; physics: next tick; audio: next voice start). The pipeline does not touch
runtime state itself.

### Processor plugins

Higher-layer modules register processors at startup through the `EnginePlugin` mechanism. The
pipeline only sees the `Processor` trait and the IR types, so it never depends on renderer,
audio or animation crates. Example registrations:

| Plugin owner | Processor | Input IR | Output |
|---|---|---|---|
| [geometry](../rendering/geometry.md) | `MeshletProcessor` | `MeshIr` | Cluster hierarchy + geometry pages |
| [materials-shaders](../rendering/materials-shaders.md) | shader/material compiler | Material graph IR | Shader modules, PSO descriptions |
| [audio-engine](../audio/audio-engine.md) | audio encoder, sound-event compiler | `AudioIr`, event data | Encoded chunks, event banks |
| [animation](../simulation/animation.md) | clip compressor, motion database builder | `AnimIr` | Compressed clips, motion DB |
| [destruction](../simulation/destruction.md) | Voronoi fracture | `MeshIr` | `FractureAsset` |
| [world-partition](../world/world-partition.md) | cell cooker, HLOD builder | cell IR | Cell data, HLOD meshes, cell manifests |
| [terrain-foliage](../world/terrain-foliage.md) | heightfield tiler, scatter baker | terrain IR | Tiles, VT pages, instance data |
| physics | collider step (built in, over `euc_physics_cook`) | `MeshIr` | `.mphys` colliders |
| [lighting-gi](../rendering/lighting-gi.md) | `MeshGiProcessor`, a `MeshProcessor` (LGT-30) | `MeshIr` and its cooked `MSH2` | `sdf/<mesh>` distance fields, `cards/<mesh>` surface cards |

### Threading and memory

- Local cooking runs on kernel jobs; processors receive a `CookCtx` with a scoped parallel-for
  and a per-step arena (`MemTag::AssetPipeline`).
- Each processor declares a peak-memory estimate function; the local scheduler admits steps
  while the sum of estimates stays under `cook.max_memory_gb`.
- C/C++-backed importers (FBX converter, USD, Alembic) run in a worker subprocess with IR sent
  back over shared memory, so a crash in a third-party parser cannot take down the editor.

## Public API sketch

Signatures only; bodies omitted. Names here are canonical for the rest of the engine. Most of
the crate is behind the `tools` feature; only `AssetChanged` and `CookedArtifact` headers are
visible to runtime crates.

```rust
// ---------- Targets ----------
/// Platform + quality tier + features. Part of every process cache key.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct CookTarget {
    pub platform: PlatformId,          // "pc", "console-a", "linux-server", ...
    pub tier: QualityTier,             // Low, Medium, High, Ultra
    pub role: TargetRole,              // Client, Server, Editor
    pub features: BTreeSet<String>,    // e.g. "rt", "gpu-decompress"; sorted for stable keys
}

impl CookTarget {
    /// Stable 64-bit key stored in asset-database records (`CookTargetKey`).
    pub fn key(&self) -> CookTargetKey;
}

// ---------- Importers ----------
pub trait Importer: Send + Sync + 'static {
    fn name(&self) -> &'static str;              // "gltf"
    fn version(&self) -> u32;                    // bump on any output change
    fn extensions(&self) -> &[&'static str];     // ["gltf", "glb"]
    fn settings_type(&self) -> TypeId;           // reflected settings struct
    fn isolation(&self) -> Isolation { Isolation::InProcess } // or Subprocess for FFI parsers
    /// Cheap pass: list sub-assets and references without full parse (for the database).
    fn scan(&self, ctx: &mut ImportCtx<'_>, src: &SourceBytes) -> Result<ScanResult, PipelineError>;
    /// Full parse into IR objects, one per sub-asset.
    fn import(&self, ctx: &mut ImportCtx<'_>, src: &SourceBytes, settings: &dyn Reflect)
        -> Result<ImportOutput, PipelineError>;
}

pub struct ImportOutput {
    pub sub_assets: Vec<(SubPath, IrValue)>,     // IR typed via reflection (MeshIr, TextureIr, ...)
    pub references: Vec<(SubPath, AssetId, EdgeKind)>,
    pub warnings: Vec<Diagnostic>,
}

// ---------- Processors ----------
pub trait Processor: Send + Sync + 'static {
    fn name(&self) -> &'static str;              // "euc.texture.bc"
    fn version(&self) -> u32;
    fn input_type(&self) -> IrTypeId;
    fn output_kinds(&self) -> &[CookedKind];
    fn settings_type(&self) -> TypeId;
    fn deterministic(&self) -> Determinism { Determinism::Strict } // or PerGpuClass, PerHost
    fn applies_to(&self, target: &CookTarget) -> bool { true }
    /// Upper bound on peak memory for admission control.
    fn memory_estimate(&self, input: &IrHeader, settings: &dyn Reflect) -> u64;
    /// Declare extra inputs (cooked outputs of Build dependencies) before running.
    fn declare_inputs(&self, input: &IrHeader, settings: &dyn Reflect, out: &mut InputSet) {}
    fn process(&self, ctx: &mut CookCtx<'_>, input: &IrValue, settings: &dyn Reflect, target: &CookTarget)
        -> Result<Vec<CookedArtifact>, PipelineError>;
}

/// Handed to processors. No clock, no environment, no file system.
pub struct CookCtx<'a> { /* arena, rng seed, inputs, diagnostics sink */ }

impl<'a> CookCtx<'a> {
    pub fn arena(&self) -> &Arena;
    pub fn rng(&self, stream: u64) -> Rng;                       // seeded from the step key
    pub fn input(&self, id: AssetId, kind: CookedKind) -> Result<&CookedArtifact, PipelineError>;
    pub fn par_map<T, R>(&self, items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R>   // order-preserving
        where T: Sync, R: Send;
    pub fn warn(&mut self, d: Diagnostic);
    pub fn budget_violation(&mut self, rule: &'static str, actual: f64, limit: f64);
}

// ---------- Artifacts ----------
/// One cooked output. `levels` map to io-streaming partial-residency levels.
#[derive(Clone, Debug, Reflect)]
pub struct CookedArtifact {
    pub asset: AssetId,
    pub kind: CookedKind,              // "texture.bc7", "geometry.pages", "audio.opus", ...
    pub target: CookTargetKey,
    pub header: Vec<u8>,               // small, always-resident metadata (reflected type, binary)
    pub levels: Vec<ArtifactLevel>,    // level 0 = coarsest
    pub hash: ContentHash,             // over header + all levels
}

#[derive(Clone, Debug, Reflect)]
pub struct ArtifactLevel {
    pub blob: ContentHash,
    pub size: u64,
    pub preferred_codec: CodecHint,    // GpuDecompressible, Cpu, Raw (for already-encoded audio)
    pub dest: DestHint,                // Cpu or Gpu
}

// ---------- Cook requests ----------
#[derive(Clone, Debug, Reflect)]
pub struct CookRequest {
    pub roots: Vec<AssetId>,           // empty + `all` = whole project
    pub all: bool,
    pub targets: Vec<CookTarget>,
    pub priority: CookPriority,        // Interactive, Normal, Batch
    pub execution: Execution,          // Local, Farm, Auto
    pub verify_determinism: bool,      // double-cook sampled steps
}

pub struct Pipeline { /* registry, ddc, db handle, scheduler */ }

impl Pipeline {
    pub fn new(desc: PipelineDesc, db: Arc<AssetDb>, ddc: Arc<dyn DerivedDataCache>) -> Result<Pipeline, PipelineError>;
    pub fn register_importer(&mut self, imp: Box<dyn Importer>);
    pub fn register_processor(&mut self, p: Box<dyn Processor>);

    pub fn import(&self, path: &AssetPath, settings: Option<&dyn Reflect>) -> CookJob;
    pub fn cook(&self, req: CookRequest) -> CookJob;
    /// Explain why `asset` would (re)cook for `target`: key components and which changed.
    pub fn explain(&self, asset: AssetId, target: &CookTarget) -> Result<KeyExplanation, PipelineError>;
    pub fn start_hot_reload(&self, io: &Io) -> HotReloadService;
    /// Mount that serves cooked data from the DDC and cooks on miss (implements MountSource).
    pub fn ddc_mount(&self, target: CookTarget) -> Box<dyn MountSource>;
}

pub struct CookJob { /* handle */ }

impl CookJob {
    pub fn progress(&self) -> CookProgress;   // steps total/done/cached/failed
    pub fn cancel(&self);
    pub fn report(&self) -> Option<CookReport>;
}

// ---------- Derived-data cache ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct CacheKey([u8; 32]);

pub trait DerivedDataCache: Send + Sync + 'static {
    fn get_manifest(&self, key: CacheKey) -> Result<Option<ArtifactManifest>, DdcError>;
    fn get_blob(&self, hash: ContentHash) -> Result<Option<Blob>, DdcError>;
    fn has_blobs(&self, hashes: &[ContentHash]) -> Result<Vec<bool>, DdcError>; // batched
    fn put(&self, key: CacheKey, manifest: &ArtifactManifest, blobs: &[(ContentHash, Blob)]) -> Result<(), DdcError>;
    fn stats(&self) -> DdcStats;
}

/// Local CAS + optional remote, read-through, async write-back.
pub struct LayeredDdc { /* local, remotes, write policy */ }

// ---------- Hot reload event (visible to runtime crates) ----------
/// Published on the ECS event bus and to editor subscribers when a cooked artifact changes.
#[derive(Clone, Debug, Reflect)]
pub struct AssetChanged {
    pub asset: AssetId,
    pub kind: CookedKind,
    pub old: Option<ContentHash>,
    pub new: ContentHash,
    pub cause: ChangeCause,            // SourceEdited, SettingsChanged, DependencyChanged, ProcessorUpdated
}

// ---------- Errors ----------
#[derive(thiserror::Error, Debug)]
pub enum PipelineError {
    #[error("no importer for {0}")]
    NoImporter(String),
    #[error("import failed for {path}: {reason}")]
    Import { path: String, reason: String },
    #[error("processor {processor} failed on {asset:?}: {reason}")]
    Process { processor: &'static str, asset: AssetId, reason: String },
    #[error("undeclared input {0:?} read by processor")]
    UndeclaredInput(AssetId),
    #[error("non-deterministic output for key {0:?}")]
    NonDeterministic(CacheKey),
    #[error("budget exceeded: {0}")]
    Budget(String),
    #[error(transparent)]
    Ddc(#[from] DdcError),
    #[error(transparent)]
    Db(#[from] AssetDbError),
}
```

Example: a processor plugin registered by an L3 module.

```rust
pub struct MeshletProcessor; // owned by euc_geometry

impl Processor for MeshletProcessor {
    fn name(&self) -> &'static str { "euc.geometry.meshlets" }
    fn version(&self) -> u32 { 3 }
    fn input_type(&self) -> IrTypeId { MeshIr::IR_TYPE }
    fn output_kinds(&self) -> &[CookedKind] { &[CookedKind::GEOMETRY_PAGES] }
    fn settings_type(&self) -> TypeId { TypeId::of::<MeshletSettings>() }
    fn memory_estimate(&self, h: &IrHeader, _: &dyn Reflect) -> u64 { h.byte_size * 6 }
    fn process(&self, ctx: &mut CookCtx<'_>, input: &IrValue, s: &dyn Reflect, t: &CookTarget)
        -> Result<Vec<CookedArtifact>, PipelineError> { todo!() }
}
```

## Data formats and schemas

- **Sprite sheet manifests** (`.msheet`, APIPE-18; format 2 with `marks`, APIPE-54): RON, `(format: 1, image: "hero.png",
  directions: 4, facing: (first: Down, clockwise: false), layout: Grid(frame: (16, 16)) | Table(anchor:
  (8, 16), frames: [(rect: (x, y, w, h), anchor: (x, y) | offset: (x, y))]), clips: [(name: "walk",
  durations_ms: [100, 100], mode: Forward | Reverse | PingPong | PingPongReverse, repeat: 3, runs:
  [[0, 1], …], events: [(name: "step", frame: 1)])], marks: [(frame: 0, name: "hurt", rect: (x, y,
  w, h) | point: (x, y))])`, with `implicit_some`; what a reader fills in may be left out; `marks`
  needs `format: 2`, and a manifest without marks is written as format 1. Imported to the same `MSPR` sprite sheet record as an Aseprite `.sheet.json`.
- **Import settings**: reflected per-importer structs stored in the asset's `.meta` (owned by
  [asset-database](asset-database.md)); JSON Schemas exported for agents and the editor inspector.
- **IR blobs**: `euc_reflect` fast binary encoding, header `{magic "MIR0", ir_type u32,
  ir_version u16, byte_size u64}`, zstd level 3, stored in the DDC under the import key.
- **Cooked artifact manifest** (DDC value for a process key): `{format u16, asset AssetId, kind,
  target key, header_blob, levels: [{blob, size, codec_hint, dest_hint}], hash, processor,
  processor_version, step_ms, peak_mem}`; reflected binary, also exportable as JSON.
- **Cooked headers**: small reflected structs per kind (texture: format, dims, mip count,
  level→mip mapping; geometry: cluster counts, bounds; audio: codec, channels, duration,
  chunk table). They become the always-resident part of a streamed asset in `.mpak`.
- **DDC on disk**: `<ddc>/v1/actions/ab/cd/<key>` (manifests), `<ddc>/v1/blobs/ab/cd/<hash>`
  (bytes), `<ddc>/v1/index.redb` (LRU metadata). Remote: same layout as object-store keys, or
  REAPI action cache + CAS.
- **Cook report**: JSON `{request, targets, steps: {total, cached_local, cached_remote, run_local,
  run_farm, failed}, critical_path_ms, slowest: [{asset, processor, ms}], budget_violations,
  determinism_mismatches, ddc: {hit_rate, bytes_down, bytes_up}}` plus an HTML rendering.
- **Farm protocol**: gRPC (`tonic`) services `Coordinator.Submit`, `Coordinator.Progress`
  (stream), `Worker.Lease`, `Worker.Complete`; messages are protobufs generated from the
  reflected Rust types; inputs referenced only by `ContentHash`.
- **Budget tables** (RON, per asset class and `QualityTier`), e.g.
  `(class: "prop.small", tier: High, max_triangles: 20000, max_texture: 2048, max_bones: 0)`.
- **CVars owned**:

| CVar | Default | Meaning |
|---|---|---|
| `cook.max_memory_gb` | 50% of RAM | Admission limit for concurrent local steps |
| `cook.local_parallelism` | cores − 2 | Max concurrent local steps |
| `cook.execution` | `Auto` | `Local`, `Farm`, `Auto` (farm for batches > 500 misses) |
| `cook.color_images` | `filtered` | How a colour image with no `usage` cooks: `filtered` (compressed and mipped as the target asks) or `exact` (`Pixel`: authored sRGB texels, one level) |
| `cook.vt_fallback_px` | 256 | The larger side, at most, of the ordinary texture a virtual texture cooks beside its pages (APIPE-43) |
| `cook.hot_reload_debounce_ms` | 100 | Watcher debounce |
| `cook.verify_sample_pct` | 1 (CI), 0 (editor) | Double-cook sample rate |
| `ddc.local_max_gb` | 200 | Local cache size cap |
| `ddc.shared_url` | unset | Shared cache endpoint |
| `ddc.shared_write` | false (dev), true (CI/farm) | Whether this machine writes to the shared cache |

## Integration points

| Module | Pipeline consumes | Pipeline provides |
|---|---|---|
| [asset-database](asset-database.md) | `AssetId`, `ContentHash`, `AssetRecord`, `DependencyGraph` (closures, reverse deps, topo order), `ValidationRule` (`OnImport`, `PreCook`), `AssetRecordChanged`, `Provenance` (passes through) | Cooked hashes via `set_cooked`, extracted references via `set_dependencies`, `CookTarget::key()` as `CookTargetKey`, budget violations as validation results |
| [io-streaming](io-streaming.md) (requested peer edge) | `MountSource`, `PackageFormat` writer, `Vfs::invalidate` | DDC mount and cook-on-demand for dev runtime; dev `.mpak` packages; artifact levels and codec hints that map to `.mpak` sub-resources |
| [runtime-kernel](../core/runtime-kernel.md) | `JobSystem`, `Scope`, `TaskPriority`, `EnginePlugin` (processor registration) | — |
| [memory](../core/memory.md) | `Arena`, `MemTag`, `MemoryBudget` | Cook memory reports |
| [reflection](../core/reflection.md) | `Reflect`, `TypeRegistry`, canonical binary serialiser (for settings hashing), `SchemaExport`, `Migration` | IR and settings types registered for reflection |
| [math](../core/math.md) | `Vec3`, `Quat`, `Transform`, `DVec3`, `Aabb`, `Rng`, deterministic float mode | — |
| [platform](../core/platform.md) | `PlatformFs` (read, watch), subprocess spawn for isolated importers | — |
| [ecs](../core/ecs.md) | `Events<T>` (to publish `AssetChanged`), entity template types | Compiled entity templates |
| [diagnostics](../core/diagnostics.md) | `tracing`, `Metrics`, `BudgetMonitor` | `euc.pipeline.*` spans, cook metrics |
| [geometry](../rendering/geometry.md), [materials-shaders](../rendering/materials-shaders.md), [audio-engine](../audio/audio-engine.md), [animation](../simulation/animation.md), [destruction](../simulation/destruction.md), [world-partition](../world/world-partition.md), [terrain-foliage](../world/terrain-foliage.md), [procedural-generation](../world/procedural-generation.md) | `Processor` implementations (e.g. `MeshletProcessor`) registered via `EnginePlugin` | IR types, `CookCtx`, scheduling, caching, `AssetChanged` for their runtime reload |
| [renderer](../rendering/renderer.md), [physics](../simulation/physics.md), all runtime consumers | — | `AssetChanged` event for hot reload |
| editor-shell (studio) | — | Import dialogs data, cook status, key explanations |
| [build-system](../build-ops/build-system.md) | — | `xtask cook` entry point, cook reports as CI artifacts |
| [packaging-deployment](../build-ops/packaging-deployment.md) | — | `CookedArtifact`s and manifests for ship packaging |
| [verification](../ai-tooling/verification.md) | — | Determinism double-cook results, golden cooked artifacts |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `pipeline.*` commands; `pipeline.import` for harness-made files (item 21) |
| [agent-orchestration](../ai-tooling/agent-orchestration.md) | — | Import and cook reports that a review task links to; no crate edge |

**Interface requests**

- **Peer edge `asset-pipeline → io-streaming`** (L1 → L1, one-directional; README §7.1): needed
  for `MountSource` (DDC mount), `PackageFormat` (dev packages) and `Vfs::invalidate` (hot reload).
  Both specs list it, so it is accepted; `PEERS` records it once code uses it.
- **`euc_ecs` use**: the pipeline uses `euc_ecs` only to publish `AssetChanged` and compile
  entity templates; this is a downward edge to L0, noted for the dependency map.
- **asset-database**: needs `CookTargetKey` (defined there) and batched `set_cooked` for farm
  results (thousands per second).
- **memory**: add `MemTag::AssetPipeline`.
- **runtime-kernel**: `EnginePlugin` must support tools-only registration (processors are
  registered only when the `tools` feature is on).

## Performance budgets

Measured on the dev workstation reference (16 cores, 64 GB, NVMe, discrete GPU) for local
rows, and on the reference farm (200 workers × 32 cores, 20 GPU workers) for farm rows.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Hot reload, 4K texture edit → visible in editor | ≤ 0.6 s | 1 s | `e2e_hot_reload_texture` |
| Hot reload, material parameter change | ≤ 0.3 s | 1 s | `e2e_hot_reload_material` |
| Hot reload, 100k-triangle mesh edit | ≤ 2 s | 3 s | `e2e_hot_reload_mesh` |
| DDC local lookup (manifest) | ≤ 0.2 ms | 1 ms | `bench_ddc_local` |
| DDC remote lookup, batched 1k keys, same region | ≤ 20 ms | 60 ms | `bench_ddc_remote_batch` |
| Cache key computation per step | ≤ 20 µs | 100 µs | `bench_cache_key` |
| Graph build for 1M assets (closure + keys, warm DB) | ≤ 30 s | 90 s | `bench_graph_1m` |
| glTF import, 100k triangles, 10 materials | ≤ 300 ms | 1 s | `bench_import_gltf` |
| BC7 compression, 4K texture with mips (CPU, 16 cores) | ≤ 1.5 s | 4 s | `bench_bc7_4k` |
| ETC2 compression, 4K texture with mips (CPU, 16 cores) | ≤ 1.5 s | 4 s | `bench_etc2_4k` |
| Full flagship world cook, warm shared DDC (≤ 5% misses) | ≤ 40 min | 60 min | nightly farm cook |
| Full flagship world cook, cold DDC | ≤ 8 h | 12 h | weekly cold cook |
| Farm scheduling overhead per step | ≤ 5 ms | 20 ms | coordinator metrics |
| Shared DDC hit rate for developer machines | ≥ 95% | 85% | `ddc.hit_rate` metric |
| Determinism mismatches | 0 | 0 | nightly double-cook |
| Editor UI impact of background cooking | ≤ 0.5 ms per frame on main thread | 1 ms | editor frame-time gate |

Engine-level context: README §2.5 sets hot reload < 1 s for textures/materials and < 3 s for
meshes, and a full world cook < 1 hour with a warm cache. The database share of hot reload is
≤ 20 ms ([asset-database](asset-database.md)); IO invalidation and reload ≤ 100 ms
([io-streaming](io-streaming.md)).

## Open-source starting points

Verify current versions and licences at implementation time. Every library is wrapped behind
an `Importer` or `Processor` implementation, so replacing one never touches the cook graph.

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `gltf` (MIT/Apache-2.0) | latest stable 1.x | 0 → 1 | glTF 2.0 import (primary interchange format) | Loads whole documents in memory; extension coverage varies | Tier 1 by P4: streaming accessor reads for multi-GB scenes, add extensions we need (KHR material variants, mesh quantisation). Why: generated and scanned content is often huge |
| `ufbx` (MIT, C library with Rust bindings) | latest stable | 1 | FBX (and OBJ) import in a subprocess | C code: crash isolation needed; FBX is a moving proprietary target | Run isolated; fuzz continuously; prefer FBX → glTF/USD conversion at the DCC side long-term. Why: FBX remains common in outsourcing pipelines |
| Autodesk FBX SDK | — | Avoid (proprietary) | — | Proprietary licence, C++ | Not used unless a human approves; `ufbx` covers our needs |
| OpenUSD (Tomorrow Open Source Technology License, Apache-2.0-derived; flag for review) | latest stable | 1 | USD scene import (layouts, set dressing from DCC tools) | Large C++ dependency; build complexity | Subprocess importer via a C++ bridge in v1; evaluate pure-Rust USD readers (e.g. `openusd` crate) for `usdc`/`usda` subsets by P5. Why: drop the C++ toolchain from cook workers |
| `tobj` (MIT) | latest stable | 0 | OBJ import | Basic | Keep |
| `image` (MIT/Apache-2.0), `exr` (BSD-3-Clause), `ktx2` (Apache-2.0/MIT) | latest stable | 0 | PNG/JPEG/HDR decode, EXR (HDR and multi-layer), KTX2/DDS reading | `image` decodes to full memory; EXR deep data unsupported | Keep; tile large textures in the importer. Why: virtual textures need tiled IR anyway |
| `intel_tex_2` (ISPC texture compressor; MIT) or `bc7enc_rdo` (MIT/public domain) | latest stable | 1 | BC1–BC7, BC6H CPU encoding | CPU-bound; quality/speed presets limited | Add RDO (rate-distortion optimised) encoding to improve zstd ratios; GPU encoder as a `PerGpuClass` processor in v2. Why: texture compression is the largest share of cook time |
| `astc-encoder` (Apache-2.0, C++) | 4.x/5.x line | 0 | ASTC for mobile/handheld/console targets that use it | C++ FFI | Keep behind processor; subprocess not needed (well fuzzed) |
| `basis-universal` (Apache-2.0) | latest | Optional | Supercompressed transcodable textures for UGC/mods | Lower quality than native BC7/ASTC | Use for mod packages only. Why: one file for every platform |
| `meshopt` (meshoptimizer bindings; MIT) | latest stable | 0 → 1 | Vertex cache/overdraw/fetch optimisation, simplification, meshlet build reference | Simplifier is not attribute-aware enough for hero assets | Keep for base passes; geometry module owns the in-house cluster builder. Why: Nanite-class hierarchies need custom error metrics |
| `parry3d` (Apache-2.0) + CoACD (MIT) or V-HACD (BSD-3-Clause) | latest stable | 1 | Convex hulls, convex decomposition, trimesh BVH for collision cook | Decomposition is slow and non-deterministic across threads in some versions | Pin thread count and seed; verify determinism in double-cook; in-house decomposition by v3 if needed. Why: deterministic cooks are mandatory |
| `symphonia` (MPL-2.0, file-level; allowed unmodified as the audio importer only, deny.toml wrappers; features flac, ogg, vorbis, mp3; no SIMD features; AAC banned) | 0.6 | 0 | Audio decode (Ogg Vorbis, FLAC, MP3; WAV stays in-house) | None significant for import | Keep (AUD-28) |
| Opus encode through `euc_audio_codec` (libopus 1.6.1, pinned; decision record APIPE-08) | =0.4.0 / =0.7.5 | 0 | Opus encoding for music, dialogue, ambiences and long effects | FFI, cmake | Keep; audio module owns encoder settings |
| Alembic (BSD-3-Clause, C++) | 1.8 line | 1 | Cached simulation import (cloth, destruction, VFX) | C++ dependency | Subprocess importer; convert to engine IR once. Why: rare format, isolate cost |
| `notify` (permissive; verify) | latest stable | 0 | File watching (through `PlatformFs`) | Event storms on branch switch | Debounce and fall back to rescans |
| `blake3` (CC0/Apache-2.0) | 1.x | 0 | All cache keys and content hashes | None | Keep |
| `tonic` + `prost` (MIT/Apache-2.0) | latest stable | 0 | Farm and remote DDC gRPC | None significant | Keep |
| Bazel Remote Execution API (Apache-2.0 spec) with `bazel-remote` / Buildbarn (Apache-2.0) servers | latest | 0 (server side) | Shared CAS + action cache backend that ops teams already know | Generic; no game-specific eviction or regional pinning | Use as v1 shared DDC server; in-house cache service in v2 with release pinning and regional replication. Why: flagship DDC holds tens of TB |
| `sccache` (Apache-2.0), Unreal DDC / Zen server (study) | — | Reference | Design references for layered caches | — | Ideas only |

## Everything needed to be fully operational

- **Importer and processor plugins** from all content modules (see Processor plugins table),
  each with fixtures and golden outputs.
- **Asset type registrations** in the [asset-database](asset-database.md) for every IR and cooked kind.
- **Budget tables** per asset class and tier, agreed with rendering, audio and animation owners.
- **Cook farm infrastructure**: coordinator service, worker container image (CPU and GPU
  variants), shared DDC server (REAPI-compatible in v1), regional replica near the farm,
  dashboards (queue length, hit rate, step failures) and alerting.
- **Developer setup**: `xtask cook` CLI (`import`, `cook`, `explain`, `report`, `ddc stats`,
  `ddc gc`), automatic shared-DDC configuration from the project file.
- **Editor UI**: import dialog with reflected settings and preview, drag-and-drop import,
  re-import, cook status panel with live progress, budget violation list, "why re-cook" key
  diff view, DDC usage panel.
- **CI**: per-PR incremental cook of affected assets; nightly full cook with double-cook
  sampling; weekly cold cook.
- **Fixture corpus** for every importer (valid, edge-case, malformed), and synthetic P4/P7 corpora.
- **Docs**: rustdoc with examples; `AGENT.md`; a "how to write a processor" guide with the
  determinism rules.
- **OpenUSD.** Not a dependency yet. Use glTF until a read of the OpenUSD licence passes.

### Definition of done (v1, P2)

- [ ] Items 1–9, 12–14, 16–21 of "What to build" exist behind this API (farm, double-cook harness and dev packages may follow in v2).
- [ ] The P2 game's full content cooks for PC client, PC server and editor targets from a clean checkout with one command.
- [ ] Re-running the cook with no changes executes zero steps (100% cache hits).
- [ ] Hot reload meets the README budgets for textures, materials and meshes in the editor.
- [ ] Two machines cooking the same revision produce identical artifact hashes.
- [ ] Every importer passes its fuzz job for 1 CPU-hour without crashes.
- [ ] Agent surface registered with contract tests.

v2 (P4) adds: cook farm, shared DDC with write policy, double-cook harness, dev `.mpak`
packages, GPU processors, P4 world cook within budget. v3 (P7) adds: flagship cook < 1 h warm,
in-house cache service, processors for ML-based steps with per-GPU-class determinism.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Cache key composition (every field changes the key; paths and timestamps do not), graph expansion, admission control, write policy | 100% of listed behaviours; line coverage ≥ 90% for graph, key and DDC modules |
| Property (`proptest`) | Random asset graphs + random edit sequences: incremental cook result equals clean cook result | 10k cases per CI run; zero divergences |
| Property | Key sensitivity: mutating any declared input changes the key; mutating undeclared data does not change output (undeclared-read detector) | Zero violations |
| Determinism | Double-cook sample across worker classes (x86, ARM, GPU classes) | 0 mismatches; any mismatch blocks release |
| Golden | Cooked artifacts for the fixture corpus per target | Byte-identical; changes require a processor version bump and human-approved golden update |
| Integration | Hot reload end to end in a headless editor (edit texture, material, mesh) | Within budget table limits |
| Integration | Farm: kill 10% of workers mid-cook | Cook completes; identical output to an undisturbed run |
| Fuzz | `cargo fuzz` on each importer (glTF, FBX via ufbx, EXR, PNG, WAV, FLAC, Ogg, KTX2) and on manifest parsing | 1 CPU-hour per importer nightly; zero crashes in-process; subprocess importers report errors without killing the parent |
| Perf | Bench suite above | Hard limits block merge; > 5% regression needs approval |
| Scale | Nightly full cook of the largest available world | Within budget; hit rate ≥ 95% on second run |

## Implementing with AI

### Task slicing (in order)

1. **API skeleton**: public types from this doc as stubs, compile-only. Context: API sketch, asset-database API, workspace conventions.
2. **IR types**: `MeshIr`, `TextureIr`, `AudioIr`, `AnimIr`, `SceneIr` with reflection and unit/axis conventions. Gate: round-trip tests; schema export.
3. **Cache keys and local DDC** (`euc_ddc` local CAS). Gate: key unit tests, DDC benches, corruption tests.
4. **Cook graph builder and local scheduler** with admission control. Gate: incremental-equals-clean property test.
5. **Built-in importers**, one agent per format (glTF, OBJ, images, EXR, KTX2, audio; then FBX/USD/Alembic in subprocesses). Gate: fixtures, goldens, fuzz job per importer.
6. **Built-in processors**: texture (mips, BC/ASTC), mesh optimisation, audio encode, collision cook (built in, over `euc_physics_cook`), data tables, entity templates. Gate: goldens, benches.
7. **Determinism harness**: `CookCtx` restrictions, lints, double-cook job. Gate: deliberately non-deterministic test processor is caught.
8. **Hot reload service and DDC mount** (needs the io-streaming peer edge). Gate: end-to-end hot reload tests within budget.
9. **Asset-database integration**: references, cooked hashes, validation and budget results. Gate: P2 corpus incremental cook test.
10. **Reports, CLI and agent surface**. Gate: contract tests.
11. **Remote DDC client** (REAPI/object store). Gate: remote benches, write-policy tests.
12. **Cook farm** coordinator and worker mode. Gate: farm fault-injection test, scheduling overhead budget.
13. **Editor panels** (separate task in editor crates, consuming the agent surface).

Processor plugins owned by other modules are separate tasks in those modules' crates; they need
only the `Processor` trait, the IR types and the determinism rules from this doc.

### Context to give agents

- This doc (especially "Cook graph and cache keys" and "Determinism rules" verbatim), the
  asset-database API, the `euc_reflect` canonical serialiser API, the crate's `AGENT.md`.
- For importer tasks: the IR type definitions, the format spec, and the fixture folder.
- For farm tasks: the farm protocol section and the fault-injection test.

### Invariants to put in every prompt

1. A cook step's output depends only on its declared inputs, settings, target and tool versions.
2. Cache keys never include paths, timestamps, user, machine or environment data.
3. Any change to a processor's output requires a `version()` bump.
4. Processors never touch the file system, clock or environment; they use `CookCtx` only.
5. Developer and agent machines never write to the shared DDC unless explicitly configured.
6. Third-party C/C++ parsers of untrusted files run in an isolated subprocess.
7. The pipeline never mutates runtime state; it publishes `AssetChanged` and consumers reload.
8. No `HashMap`/`HashSet` iteration order reaches cooked output.

### Known traps for agents

- Fixing a golden mismatch by regenerating the golden without bumping the processor version.
- Reading a texture referenced by a material without declaring it as an input (works locally from cache, breaks on the farm).
- Using `rayon` or threads inside a processor, bypassing `CookCtx::par_map` and its ordering.
- Adding `SystemTime::now()` to cooked headers "for debugging".
- Swallowing importer errors to make fixture tests pass (malformed fixtures must fail with a clear error).
- Writing large intermediate data to temp files instead of the DDC, which breaks hermetic farm execution.

### Human review required

- Cache key composition, determinism rules, DDC write policy, farm security (worker
  credentials, sandbox), new third-party SDKs and licences (FBX SDK, OpenUSD), golden updates
  for shipping targets, and budget table changes.

## Agent surface

Registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under the `pipeline.` namespace.
Reads need `asset.read`. Commands that cook or import need `asset.write`; commands that run on the
cook farm need `admin`. All are audit-logged.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `pipeline.importers` | — | `[{name, version, extensions, settings_schema}]` | None |
| `pipeline.processors` | — | `[{name, version, input, outputs, deterministic, settings_schema}]` | None |
| `pipeline.import` | `{path, settings?, provenance}` | `{ids: [AssetId], warnings}` | Writes `.meta`, IR to DDC |
| `pipeline.cook` | `CookRequest` JSON | `{job_id}` | Runs cook (local or farm) |
| `pipeline.job` | `{job_id}` | `CookProgress` / `CookReport` | None |
| `pipeline.cancel` | `{job_id}` | `{ok}` | Cancels job |
| `pipeline.explain` | `{id, target}` | `KeyExplanation` (components, which changed since last cook) | None |
| `pipeline.artifact` | `{id, target, kind}` | Manifest JSON (header decoded via reflection) | None |
| `pipeline.budgets` | `{id? \| query?}` | `[{asset, rule, actual, limit}]` | None |
| `pipeline.verify_determinism` | `{ids, targets, worker_classes}` | `{mismatches: []}` | Double-cooks sample |
| `pipeline.ddc_stats` | — | `DdcStats` (hit rates, sizes, bytes up/down) | None |
| `pipeline.reload` | `{ids}` | `{changed: n}` | Forces hot reload of assets |

Invariants exposed to agents (`pipeline.invariants`): the eight invariants above, plus the
determinism rules table as structured data.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P2–P3 | Local cooking, local DDC, built-in importers/processors, hot reload, DDC mount, database integration, reports, agent surface | P4 world cook > 2 h locally, or team > 20 machines (shared cache needed) |
| v2 | P4–P5 | Shared DDC (REAPI), cook farm, double-cook harness, GPU processors, dev `.mpak`, RDO texture encoding, streaming glTF import | Flagship warm cook > 1 h, DDC > 50 TB, or regional teams see remote latency > budget |
| v3 | P6–P7 | In-house cache service (release pinning, regional replication, tiered storage), predictive pre-cook (cook what agents are about to need from task plans), cook-graph-aware CI sharding | — (10-year target) |

10-year notes: agents will import and regenerate content in bulk, so the pipeline must treat
"10,000 assets changed in the last minute" as normal. Content addressing and determinism are
what make that cheap: unchanged outputs are free, and every output is reproducible and auditable.

## Risks and open questions

- **Third-party parser crashes and exploits** on untrusted or generated files. Mitigation:
  subprocess isolation, continuous fuzzing, resource limits on importer processes.
- **Hidden non-determinism** (thread-count-dependent results, CPU-specific float paths).
  Mitigation: double-cook across worker classes nightly; deterministic float mode; `par_map`.
- **Cache poisoning** of the shared DDC. Mitigation: only CI/farm write; blob hashes verified on
  read; signed manifests from farm workers in v2.
- **Processor version discipline**: forgetting a version bump silently serves stale output.
  Mitigation: golden tests fail on output change without a bump; CI checks that any diff in a
  processor crate either bumps `version()` or leaves goldens unchanged.
- **DDC size growth** across many targets and tiers. Mitigation: per-target retention policies,
  shared blobs across actions, measure in P4.
- **Peer edge** (`asset-pipeline → io-streaming`): listed in both specs (README §7.1). If it ever
  has to go, the alternative is to move `MountSource` and `PackageFormat` into a tiny L1 crate both
  depend on.
- **Proposed: cook farm and shared cache service ownership.** The coordinator and cache servers
  are deployable services; they could belong to [build-system](../build-ops/build-system.md) as
  infrastructure. Current lean: code lives here (binaries in `euc_asset_pipeline`; there is no `apps/` folder), operations in build-ops.
- **Open question**: should procedural generation bakes run as processors (cached, farm-able)
  or as a separate offline tool? Current lean: processors, so they get caching and determinism checks.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| PIPE-D1 | Separate import (to IR) and process (IR to cooked) stages, both cached | Settings changes skip re-parsing; IR is a stable contract for processor plugins | Monolithic import-and-cook (re-parse on every change) |
| PIPE-D2 | Content-addressed cache keys over declared inputs only | Shareable cache across machines; reproducible cooks; no timestamp bugs | Timestamp-based incremental builds |
| PIPE-D3 | Strict determinism enforced by `CookCtx`, lints and double-cook | Required for shared caches, goldens and certification | Best-effort determinism |
| PIPE-D4 | Processor plugins registered by owning modules via `EnginePlugin` | Keeps L1 independent of L3; domain experts own their processors | Pipeline depending on renderer/audio/animation crates |
| PIPE-D5 | Untrusted C/C++ parsers run in subprocesses | Crash isolation for the editor and farm | In-process FFI only |
| PIPE-D6 | REAPI-compatible remote cache and execution for v1 farm | Proven protocol and server implementations; ops familiarity | Custom protocol from day one |
| PIPE-D7 | Only CI and farm write to the shared DDC by default | Prevents poisoning from broken local toolchains or experimental agent branches | All machines write |
| PIPE-D8 | Cooked artifacts carry explicit levels mapped to io-streaming residency levels | Partial residency is designed in at cook time, not retrofitted | Single-blob artifacts |
| PIPE-D9 | PerHost determinism for third-party float encoders | Exact cross-host bytes from libopus are not established; a cook on another host must never repatch all audio | Pretending Strict; a pure-Rust encoder only for determinism (delegated review 2026-10-25) |
