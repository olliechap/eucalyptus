# WPART-16 Scene-aware HLOD: expansion ruling (2026-12-18)

Decision Maker (delegated; the project owner is away). WPART-16 is an outline (P5, L, todo; WPART-12
and WPART-09 are done). Highest WPART in use on main and every `origin/claude/*` branch: 41 (#1114
holds 39 to 41). Follow-ups below start at WPART-42.

## Findings that shape the ruling

- **Every CPU piece of an atlas bake exists:** LGT-20's deterministic chart layout and skyline packer
  (`euc_lighting_bake/src/uv.rs`), GEOM-05's CPU rasteriser and texture sampler (`euc_geometry_build`,
  L0), the BC7 encoders lightmaps use, `MaterialIr` with ORM and emissive. No GPU, `xatlas` or new crate;
  but a `shared` crate may not link the `tool` crate `euc_lighting_bake` (`xtask/src/server.rs` ~950).
- **Today's proxy** simplifies one submesh per material (WPART-08's open seams), drawn with the game's
  constants (WPART-27). The runtime and `stream.rs` treat `hlod*` payloads generically
  (`is_hlod_kind`): a third kind needs no manifest change, so nothing here meets #1114's manifest v2.
- **The index half is done** (WPART-12); its tuning hangs on VER-20's carried reference bench.
- **Night is a data layer.** Layer objects never feed HLOD (`world_command.rs`); WTHR-15 (filed by
  open #1115) makes night the layer condition `Flag("env.night")`, driven by the weather clock.
- "The P5 city" is a game's; tests generate content, as WPART-27's generated city does.

## Decisions

D1. **Split.** WPART-16 (L) is the atlas cook, its formats and the runtime's read, retitled
"Scene-aware HLOD: baked material atlases". Drawing is WPART-42 (M), the night mask WPART-43 (M),
GPU desirability the outline WPART-44 (P6). Index tuning leaves WPART-16 and is not filed: VER-20
files a WP if the reference bench misses.
D2. **What is baked**, per proxy with a mesh, over its *simplified* mesh in charts: `albedo` (BC7 sRGB),
`normal` (BC7 linear, xyz×0.5+0.5 in proxy space, which is world orientation: no tangents), `orm` (BC7
linear; alpha 0, kept for WPART-43) and, only where a source emits, `emissive` (BC7 sRGB over
`emissive_scale`). Sampled from what the proxy is built from: objects through their materials, child
proxies through their atlases (WPART-08's rule, so WPART-19's chain holds). No source normal maps.
D3. **Scene-aware merge.** With an atlas the merge drops `uv0` and simplifies one group, so edges
between materials weld; the proxy is one submesh, `uv0` the atlas UV, `materials` empty. With
`atlas_px` 0 it is today's proxy.
D4. **Where and formats.** CPU, in the `euc.world.hlod_proxy` step. LGT-20's layout core moves to
`euc_geometry_build::charts`, the impostor sampler goes `pub` there, both keeping their bytes; textures
cook with `cook_texture` (Block, full mips, default BC7 quality, every target), as lightmaps do. `MHLD` v3 (v2
refused), kind `hlod_atlas` in `MHAT` v1, `HLOD_STEP_VERSION` 3; manifest, `MSH2`, `MTEX` unchanged.
D5. **Determinism and goldens.** The step stays `PerHost`. The bake is pure per texel (add, multiply,
divide, square root, the sRGB tables, sorted containers), proved by the double cook, shuffles and
worker counts. No image golden in the cook; WPART-27's goldens change in WPART-42 only.
D6. **Size.** One side at every level (4× the ground seen from 2× the distance, as WPART-08's one
triangle budget). 512 with mips is ≈ 1.05 MB a proxy; ~470 resident a level at L1 to L3 is ≈ 1.5 GB
at worst of the 6 GB payload row (256 is a quarter, but 2 to 4× coarser than a pixel at the L1 edge).
It ships 0 in WPART-16, so nothing draws an atlas proxy untextured; WPART-42 sets 512.
D7. **No new budget row.** The rebuild row covers cook time (measured into Built; reference run
VER-20's); resident bytes on real content go to VER-23 with WPART-42.
D8. **Night mask.** Objects of the world's night layer (a `TimeOfDay` layer the world file names) are
never merged; their emission where they lie on the proxy surface becomes the mask in `orm.a`, with one
`night_radiance` a proxy, lit by the layer's state ramped over the HLOD fade. Wired now: the game
passes that state. Later, unchanged here: WTHR-15 drives the layer from the clock. Interiors never feed
HLOD (#1114 D3); the mask is how lit rooms reach the skyline unloaded.
D9. **GPU screen size: deferred** (WPART-44). WPART-09's CPU size-over-distance test only hides tiny
proxies, and is enough. A readback exists (RHI-22, as VT feedback uses) but is frames late, differs by
adapter and is absent from headless gates. Servers run no HLOD; streaming is never networked
(WORLD-D8). If built: client only, reordering requests among what is already wanted, never changing
what is wanted, held or shown. Trigger: the P5 game's numbers show occluded cells costing budget.
D10. **Settings.** `world.hlod_atlas_px` (Int 0 to 4096, default 0, restart, phase 5, not live, like the
other `world.hlod_*` cook keys); the cook refuses all but 0 or a power of two from 64.

## Replacement text: WPART-16 Scene-aware HLOD: baked material atlases (P5, L, WPART-09, WPART-20, WPART-28, LGT-20, GEOM-05; todo)

**Goal.** D2 to D5: a proxy with a mesh can carry a CPU-baked atlas, cached and streamed with it.
**Read first:** this ruling; module spec "HLOD", Evolution v2, invariant 6; WPART-08, 19,
20, 27 Built; `euc_lighting_bake/src/uv.rs`; `euc_geometry_build/src/impostor.rs` (`Texture`,
`decode_texel`); `euc_asset_pipeline` `cook_texture_with`, `decode_material`, `texture_preview`.
**Change.** `euc_geometry_build`: `charts.rs` (new, moved), `sample.rs` (lifted). `euc_lighting_bake`:
`uv.rs` calls it. `euc_world`: `hlod.rs`, `hlod_runtime.rs`, `lib.rs`, `tests/hlod.rs`, `tests/fuzz.rs`.
`euc_world_cook`: `hlod.rs`, `hlod_atlas.rs` (new), `hlod_cache.rs`, `world_command.rs`, `lib.rs`, tests.
The settings file. `euc_world_render/tests/common` only gains the new fields.
**API** (binding names):
```rust
// euc_world. MHLD v3 header +24 B: atlas id, emissive_scale f32, atlas_px u16, 2 zero bytes. MHAT: magic,
// version u16, side u16, flags u16 (bit 0 emissive), 2 zero, four u32 lengths, the MTEX blobs; exact length.
pub const HLOD_DESC_VERSION: u16 = 3; pub const HLOD_ATLAS_KIND: u64; // payload_kind_hash("hlod_atlas")
pub const HLOD_ATLAS_MAGIC: [u8; 4] = *b"MHAT"; pub const HLOD_ATLAS_VERSION: u16 = 1;
pub struct HlodDesc { /* v2, and: */ pub atlas: AssetId, pub atlas_px: u16, pub emissive_scale: f32 }
pub struct HlodAtlas<'a> { pub px: u16, pub albedo: &'a [u8], pub normal: &'a [u8], pub orm: &'a [u8],
    pub emissive: Option<&'a [u8]> } // each an MTEX, not decoded here; parse never panics
impl<'a> HlodAtlas<'a> { pub fn parse(b: &'a [u8]) -> Result<Self, WorldError>; pub fn encode(&self) -> Vec<u8>; }
impl HlodRuntime { pub fn atlas_bytes(&self, cell: CellId) -> Option<&[u8]>; }
// euc_world_cook
pub trait HlodMaterials: Sync { fn cooked_material(&self, id: AssetId) -> Result<HlodMaterialBytes, String>; }
pub struct HlodMaterialBytes { pub material: Vec<u8>, pub textures: Vec<(AssetId, Vec<u8>)> } // content_hash()
impl HlodMaterials for BTreeMap<AssetId, HlodMaterialBytes> {} pub struct NoHlodMaterials;
// HlodSource + material_hashes: Vec<ContentHash>; HlodSettings + atlas_px: u16 (0: none);
// HlodProxy + atlas_id, atlas: Vec<u8>; HlodProxyStats + charts, texels_baked, texels_unmatched;
// HlodCooker + materials: &dyn HlodMaterials; build_hlod(.., meshes, materials, settings);
// cook_world_hlod(.., out, settings: &HlodSettings); HlodError + StaleMaterial { guid, material }, Atlas { cell, reason }
pub const HLOD_ATLAS_PADDING_PX: u32 = 4; pub const HLOD_STEP_VERSION: u32 = 3;
pub fn hlod_atlas_id(world: AssetId, cell: CellId) -> AssetId; // derive(world, "hlod/<cell>/atlas")
```
**Steps.** 1. Move the layout core with its unit tests; `generate_lightmap_uvs` keeps API and bytes.
2. Atlas proxies merge positions and normals in one group (D3), then `simplify_mesh`. 3. Charts:
`texels_per_m` 1024, `max_resolution` = `atlas_px`, padding 4 (the full side at the largest scale);
split vertices at seams. 4. Bake set: the unsimplified merged triangles with their samplers (an
object's material, `material_hashes` checked as `mesh_hash` is; a child's decoded atlas) in a uniform
grid of sorted vectors. 5. Per texel centre in a proxy triangle: P and N; the nearest hit along ±N
within `max(2·error_m, two texels, 0.05 m)`, else the nearest point within it, else unmatched
(counted). Sample at the texel's footprint mip. 6. Dilate by the padding; the rest the atlas mean.
7. Cook, pack `MHAT`, list `hlod_atlas`; an atlas proxy lists no materials as dependencies, still its
impostors. 8. The recipe adds material hashes, `atlas_px`, `TEXTURE_PROCESSOR_VERSION`. 9. Runtime: a
proxy is resident only when its atlas parses and matches `desc.atlas` and `atlas_px`, else given up
like a bad descriptor. 10. `cook_world_hlod` reads cooked materials and textures from the cook.
**Tests.** `euc_world`: `a_v3_descriptor_with_an_atlas_reads_back`, `version_2_descriptors_are_refused`,
`an_atlas_descriptor_with_materials_or_no_mesh_is_refused`, `an_atlas_container_reads_back_and_refuses_damage`
(20,000 seeded cases), fuzz target `world_hlod_atlas`; `tests/hlod.rs`:
`atlas_payloads_are_never_part_of_a_cells_own_load`, `a_proxy_with_an_atlas_is_resident_only_once_its_atlas_is_in`,
`a_proxy_whose_atlas_disagrees_with_its_descriptor_is_given_up`. `euc_world_cook/tests/hlod_atlas.rs`:
`an_atlas_proxy_is_one_submesh_with_its_charts_inside_the_square` (no texel claimed twice); **the gate**
`the_atlas_matches_the_materials_it_was_baked_from` (generated houses, constant walls, a 4 m checker
roof: level 1 ≥ 98% of wall texels within 6/255 and ≥ 90% of checker texels a texel clear of an edge
within 12/255; level 2 ≥ 95% of wall texels within 10/255); `a_level_2_atlas_is_baked_from_its_childrens_atlases`
(no child material read); `the_normal_atlas_keeps_the_shape_the_simplifier_took_away` (a 5,000-triangle
sphere cut to ~200: mean angle to the radial normal ≤ 3°, at most half the face normals');
`materials_share_edges_once_the_atlas_is_on`; `orm_is_baked_and_emission_only_where_a_source_emits`;
`atlas_px_zero_builds_todays_proxies`; `atlases_do_not_depend_on_source_order_or_worker_count`;
`a_material_whose_bytes_changed_is_refused`; `bad_atlas_settings_are_refused`;
`an_atlas_at_512_is_about_a_megabyte` (≤ 1.1 MB; emissive ≤ 0.36 MB more). `tests/hlod_cache.rs`: the
one-building gate with atlases on, `a_changed_texture_rebuilds_the_proxies_above_every_object_that_uses_it`,
`every_atlas_step_double_cooks_to_the_same_bytes`. `tests/world_command.rs`:
`world_hlod_writes_atlases_from_the_cooks_materials`. Every lighting-bake and impostor test unchanged.
**Settings and docs.** D10. Implementation status (a Review paragraph; WPART-08's "no baked material
atlas" points here), "Where the code stands", `progress.md` row 11; the `xatlas` row is a person's.
**Done when.** `cargo test -p euc_geometry_build -p euc_lighting_bake -p euc_world -p euc_world_cook`;
`cargo run -p xtask -- check-settings`, `check-deps`, `check-server`; `cargo run -p xtask -- ci`.
**Review.** No GPU, `HashMap` or new third-party crate; `euc_world` gains no dependency; lightmap and
impostor bytes unchanged; a parent reads no child material; the gate fails with a mean-colour bake.
Still open: Person check (delegated to review): MHLD v3 and MHAT v1.

## Replacement text: WPART-42 Textured HLOD proxies (P5, M, WPART-16, WPART-31; todo)

**Goal.** `euc_world_render` draws atlas proxies textured; atlases become the default. **Change.**
`proxies.rs`: `ProxyMesh` gains `uv0`; `sync` reads `atlas_bytes`, `HlodAtlas::parse`,
`CookedTexture::decode`, checks side and formats; one that fails is counted and drawn untextured.
`feature.rs`: `upload_cooked_texture`, a bind group a proxy, trilinear clamp; WGSL multiplies the
record's constants by the samples, normal from the atlas; a proxy without one binds 1×1 white;
shadows unchanged. `HlodDrawCounters::{atlases, atlas_failures}`, `HlodFeatureCounters::atlas_bytes`;
`world.hlod_atlas_px` default 512. **Tests.** CPU decode and counters; lavapipe
`a_textured_proxy_writes_its_atlas_into_the_gbuffer` (FLIP mean ≤ 0.01 against the atlas sampled on
the CPU), WPART-27's IoU test with atlases (1.000, mean ≤ 2/255), the eight goldens re-blessed.
**Done when.** `cargo test -p euc_world_render`; `xtask ci`. **Still open:** Person check: the goldens
(qa-lead, delegable); carried to VER-23: the real-GPU run and resident bytes on real content.

## Replacement text: WPART-43 HLOD night emissive masks (P5, M, WPART-42, WPART-10; todo)

**Goal.** D8. **Change.** `HlodSource::night: bool` (never merged; lights the mask); world file
`hlod_night_layer: Option<u32>` (a `TimeOfDay` layer; its objects become night sources); `orm.a` the
mask; `HlodDesc` v4 `night_radiance: [f32; 3]` (Σ emission / Σ mask; zero without night sources);
parents carry children's masks; step version 4. `HlodProxies::set_night(on: bool)` once a tick, ramped
over `HlodConfig::fade_ticks`, interpolated in `set_alpha`; WGSL adds `orm.a × night_radiance × level`.
**Tests.** `night_objects_light_the_mask_and_never_the_mesh`, `a_proxy_without_night_objects_has_no_night_radiance`,
`a_parent_carries_its_childrens_night_lights`, `the_night_layer_must_be_a_time_of_day_layer`,
`an_edit_to_a_night_object_rebuilds_only_its_chain`, `the_night_level_ramps_over_the_fade`; lavapipe
`night_lights_show_only_with_the_night_layer_on`. No new setting. **Done when.** `cargo test -p
euc_world_cook -p euc_world_render`; `xtask ci`. Person check (delegated to review): MHLD v4.

## Follow-up filed (outline)

- **WPART-44 GPU-assisted HLOD desirability** (P6, M, WPART-09, WPART-14; todo): D9's rule and
  trigger; occlusion-aware priority from a readback like VT feedback; client only.

Not filed: index tuning (D1); visibility-aware simplification (only the open-source table names it:
file it when a proxy's budget is shown spent on hidden faces); ETC2 atlases (if web decode shows).

## How this relates to #1114 (WPART-15)

Shared files: `euc_world/src/lib.rs` re-exports, the settings file (other keys) and the docs. No
manifest change, so #1114's v2, fuzz seed and `GRID_TEST_HASH` are untouched. Build on main after
#1114 merges; else the later PR rebases (WPART-42 to 44 go after WPART-41). WPART-40 picks which
proxies show inside an interior; atlases change only how a proxy looks.

## Must not

Mark an Open section Decided; set WPART-16, 42 or 43 past `review`; add any game's city, names or
textures (tests generate theirs); add `xatlas` or any new crate; need a GPU at cook time; change the
manifest format, lightmap or impostor bytes, the Performance budgets table or `verify/gates/engine.ron`;
make `world.hlod_atlas_px` live; let any GPU input decide which cells are wanted, held or shown.
