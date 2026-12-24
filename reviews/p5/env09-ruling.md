# ENV-09 Wetness, puddles and snow: expansion ruling (2026-12-23)

Decision Maker (delegated by the project owner). ENV-09 is an outline (P5, M, todo). MAT-10 is done.
WTHR-09 is on `main` at `review`, so it is a provisional dependency. Checked by reading `main` at
`8e78c6522`; nothing was built or run. New ids follow `env07-ruling.md`: ENV-34 and ENV-35.

**Ready: yes**, on `main`, in a four-core container with lavapipe, after the split below.

## Findings that shape the ruling

- `WetnessClipmap` (`euc_weather`) is complete on the CPU: 3 levels of 256² at 1, 4 and 16 m,
  toroidal, a texel `[wetness, puddle, snow, mud]`. Puddle is already times the `SHLT` capacity,
  wetness and snow are already the sheltered values, snow is a share of `snow_cap_m`. Nothing
  inserts it. The weather plugin refreshes it only when the World holds one.
- `set_centre` moves `min_texel` at once, but the rows that come in are filled at the next
  `refresh`, in a weather tick. Between the two, the texels of the new band are another place's.
  `revision` rises only when texels are written. The uploader must respect this (D5).
- Every opaque surface (materials, terrain, characters, foliage, impostors, HLOD, decals) ends in one
  G-buffer by the end of `InsertionPoint::MaterialResolve`; lighting reads it at `Lighting`.
  `euc_materials` decals already copy `gbuffer.normal` to a transient and write it back there.
- Putting wetness in each material module would change every module hash, every cooked pipeline and
  the terrain and impostor shaders, for the same picture. `compile.rs` also pins hashes PR 1138 moves.
- `layers.ron`: `euc_materials`, `euc_terrain_render` and `euc_vfx` reach `euc_renderer`, and none of
  them reaches `euc_env_render`. `euc_env_render` already reaches weather, renderer and materials.
- `euc_renderer/src/media.rs` is the pattern for two features that share a resource without naming
  each other: the renderer owns names, layout, WGSL and a CPU twin.
- Nothing cooks `SHLT` yet (TERR-39). Without a mask the clipmap is the open-sky value everywhere, so
  covered floors are wet too. With one, a roof's top is dry because the ground under it is.

## Decisions

D1. **Split.** ENV-09: the clipmap on the GPU, `WetnessParams`, and wet, puddle and snow surfaces.
ENV-34: the top-down rain occlusion depth map. ENV-35: ripples, streaks, porosity and flags per
material and layer, snow height. ENV-09 stays M; each is one session and one commit. **VFX-23 depends
on ENV-34 in place of ENV-09.**
D2. **One G-buffer pass, not a function in every material.** `env.surface_weather` runs at the end of
`MaterialResolve` and rewrites albedo and normal/roughness/metallic. This meets ENV-D6's intent
("every material gets weather response for free"); it departs from the letter of "materials sample
`env_wetness()`". Record that in Implementation status. Translucent and forward surfaces get no
wetness until ENV-35.
D3. **Who owns the shader functions.** `euc_renderer`, in a new file `surface_weather.rs`: pure WGSL
`env_wetness(...)` and `env_snow(...)` with a CPU twin, no bindings, in a constant of its own. It is
the one crate materials, terrain and VFX can all reach. `euc_env_render` is the first caller. Nothing in
`shaders.rs`, `compile.rs` or `translucency.rs` changes, so no hash moves.
D4. **Dry is the same bits by construction.** No pass is added and no texture made when there is no
clipmap, or when every texel of every level and the open-sky sample are zero in wetness, puddle and
snow. When it does run, a pixel whose three values are zero is discarded, never rewritten.
D5. **Clipmap upload.** Three layers of `Rgba8Unorm` 256² (768 KB). The uploader compares a level only
when its `revision` moved, then copies its changed rows and its `min_texel` together. Until then the GPU
keeps the old rows with the old `min_texel`, so a texel is never read at the wrong place. The
shader takes the finest level that contains the point, blends into the next over its last 8 texels,
and past level 2 uses the open-sky sample at the eye. World texel indices are formed from a
camera-near integer anchor computed in `f64`.
D6. **Puddles are never multiplied by the shelter mask, the capacity or exposure in the shader**
(`reviews/wthr09-ruling.md`). The puddle byte is final. The shader has no input that could do it:
`SHLT` is not uploaded.
D7. **Formulas** (binding; inputs are linear, `up` is the pixel normal's y, `r` roughness, `m` metallic,
`s(a, b, x)` smoothstep):
- Porosity `p = sat((r - 0.5) / 0.4) x (1 - m)`. Wet film `w = wetness x (0.5 + 0.5 x sat(up))`.
- Wet: `albedo x mix(1, mix(1, 0.2, p), w)`; `r x mix(1, mix(1, 0.2, p), 0.5 x w)`; (Lagarde 2013).
- Puddle cover `c = s(t, t + 0.2, puddle x (0.5 + n)) x s(0.90, 0.98, up)`, where `n` in 0..1 is
  two octaves of value noise anchored to the world (periods 2 m and 0.5 m) and `t` is
  `puddle_threshold`. It is 0 at `puddle = 0`. Under `c`: albedo as at `w = 1`, roughness to 0.05,
  metallic to 0, normal to straight up.
- Snow cover `k = s(0, 0.05, snow) x s(0.5, 0.8, up)`; albedo to 0.85, roughness to 0.8, metallic to 0.
  Applied last, over water.
- Albedo's alpha (occlusion), emissive, ids, motion and depth are never written.
D8. **Which pixels.** Standard model only (id 0 in `gbuffer.emissive` alpha): other models give the
metallic channel another meaning. Not the sky. Main and Editor views only, so captures and cooked
light stay as they are.
D9. **Order.** `EnvironmentFeature::uses` gains `Read` of `gbuffer.albedo` and `gbuffer.normal` at
`MaterialResolve`, which puts it after every writer and modifier there (materials, visibility
buffer). Its `SCENE_HDR` use at `Lighting` stays. No cycle: nothing it creates is read there.
D10. **Where the rain occlusion map lives** (binding on ENV-34):
1. The contract is a new renderer file, `rain_occlusion.rs`, shaped like `media.rs`: resource names
   `rain.occlusion` (`R32Float`, 2048², world height of the top surface) and `rain.params` (uniform:
   map origin, extent 256 m, texel, rain and snow in mm/h), WGSL `rain_covered(p) -> f32`, a CPU twin
   and a declare/resolve pair. A view with no publisher has neither name and a reader adds no code path.
2. `euc_env_render` publishes it. It adds one orthographic top-down `ViewKind::Shadow` view through
   `RenderFeature::extra_views`, so every feature that casts shadows draws into it unasked, and a
   pass in that view copies `shadow.depth` into a texture the environment keeps.
3. Rendered on demand: only while it rains or snows, when the eye has moved 32 m or once a second. The
   map snaps to whole texels.
4. VFX reads it by name through the renderer. No edge between `euc_vfx` and `euc_env_render`.
5. It is geometry seen from above, not the shelter mask. Particles read only this. The surface pass
   uses it for one thing: a pixel that is the top surface takes the open-sky sample, so roofs get wet;
   it still never touches a puddle byte under cover.
D11. **`WetnessParams`** keeps the spec's five fields. `global`, `snow_cover` are the open-sky sample at
the main eye. Rates come from `WeatherGrid::sample(eye)`: all snow at or below the model's
`snow_below_c`, else all rain. Until VFX-23 a game copies the rates into `WeatherDrive`.
D12. **What needs a real GPU.** The look of a city in rain at night goes to VER-23, pass time to VER-20.

## Replacement text: ENV-09 Wetness, puddles and snow

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WTHR-09, MAT-10 | todo |

**Goal.** Rain wets every opaque surface, fills puddles where `SurfaceWetness` says they lie, and
snow covers what faces up, with no work per material; a dry world draws the same bits as before.

**Read first.** `reviews/p5/env09-ruling.md`; `reviews/wthr09-ruling.md`; module spec "Weather on
surfaces", What to build 12, ENV-D6 and ENV-D8; `euc_weather/src/{clipmap,wetness,grid}.rs`;
`euc_renderer/src/{deferred,media}.rs`; the decal passes in `euc_materials/src/feature.rs`.

**Change.** `euc_renderer`: `surface_weather.rs` (new), `lib.rs`. `euc_env_render`: `wetness.rs` (new:
params, follow, row diff), `wetness_gpu.rs` (new: texture, copy and surface passes), `feature.rs`
(hooks, `uses`), `settings.rs` (debug view), `lib.rs`, `tests/wetness.rs` (new), `tests/goldens/`
(new files only). `engine/ci/web-storage-targets.ron` through `xtask web-storage --update` if it
asks. No new crate edge, and no change in `euc_materials`, `euc_terrain_render` or `euc_weather`.

**API** (binding names).
```rust
// euc_renderer
pub const SURFACE_WEATHER_WGSL: &str; // env_wetness(), env_snow(), env_puddle_cover(); no bindings
pub struct SurfacePixel { pub albedo: [f32; 3], pub normal: [f32; 3], pub roughness: f32, pub metallic: f32 }
pub struct SurfaceWeather { pub wetness: f32, pub puddle: f32, pub snow: f32 }
pub fn env_wetness(p: SurfacePixel, w: SurfaceWeather, puddle_threshold: f32, xz: [f64; 2]) -> SurfacePixel;
pub fn env_snow(p: SurfacePixel, w: SurfaceWeather) -> SurfacePixel; // the CPU twins
// euc_env_render
pub struct WetnessParams { pub global: f32, pub puddle_threshold: f32, pub rain_rate_mmph: f32,
    pub snow_rate_mmph: f32, pub snow_cover: f32 }
/// Call each frame before the simulation ticks, on a client. Inserts the clipmap when the World
/// has `SurfaceWetness`, and centres it. Never call it on a server.
pub fn follow_wetness(world: &mut World, eye: WorldPos);
impl EnvironmentHandle { pub fn wetness(&self) -> WetnessParams;
    pub fn set_surface_weather(&self, on: bool); // default on; needs a clipmap to draw
    pub fn set_puddle_threshold(&self, t: f32); } // 0..=1, default 0.4; NaN is ignored
```

**Steps.**
1. `surface_weather.rs`: WGSL, twin and their agreement test.
2. `follow_wetness`; `extract` copies the changed rows and the open-sky sample at the eye.
3. The texture and the upload rule of D5.
4. `env.surface_copy` (albedo and normal to transients) and `env.surface_weather` (raster, both
   targets, `discard` on dry, sky and non-standard pixels), last in `MaterialResolve`.
5. The `wetness` debug view: red wetness, green puddle, blue snow, for opaque pixels.
6. Goldens, docs. Free everything in `destroy` and per-view state in `forget_view`.

**Tests.** `euc_renderer`: `the_wgsl_matches_the_twin` (10,000 seeded inputs in a compute pass, within
1e-4; the noise is formed from an integer anchor and a fraction, so world position costs no bits);
`dry_is_the_identity` (exact bits); `a_soaked_rough_dielectric_keeps_a_fifth_of_its_albedo` (r 0.9, up 1:
0.2 within 1e-6) and `metal_does_not_darken`; `a_puddle_is_flat_and_smooth`; `no_puddle_on_a_slope`
(none at or below `up` 0.90, about 26 degrees); `snow_lies_on_what_faces_up` (none at `up` 0.5, full
at 0.8); `outputs_stay_in_range_for_any_input`.
`euc_env_render/tests/wetness.rs`:
- `a_dry_world_draws_the_same_bits`: image and G-buffer equal bit for bit, and no pass added, in each case:
  no clipmap, an all-zero clipmap, the handle off.
- `every_kind_of_surface_gets_wet`: a graph material, a terrain tile and a decal darken in one frame, to
  the twin within 1.5/255 in stored albedo and 1/1024 in roughness.
- `the_gpu_reads_the_texel_the_cpu_wrote`: 1,000 points on all three levels, across the toroidal seam, at
  negative coordinates and 90 km out, within 1/255 of the level's texel.
- `a_moved_clipmap_never_shows_another_place`: centre moved with no refresh: the old picture stays; after
  the refresh, the new texels, at every point.
- `only_changed_rows_upload`: 26 changed rows upload 26 rows; a still clipmap uploads none.
- `the_puddle_byte_is_final`: a shelter map of capacity 128 with full coarse puddles gives the cover of
  puddle 128/255, not of its square.
- `skin_and_sky_are_left_alone`; `captures_and_shadows_are_left_alone`;
  `occlusion_emissive_and_depth_keep_their_bits`.
- `the_surface_pass_runs_after_every_gbuffer_writer`: over the client's feature set in any add order.
- `wetness_params_follow_the_weather`: rain above `snow_below_c`, snow at it, zeros in clear air.
- `forgotten_views_free_the_wetness_targets`.

**Goldens.** Three new files only, in `euc_env_render/tests/goldens/`: `city_rain.png` (the gate: a
street, kerbs and boxes made in the test, soaked, with puddles), `city_snow.png` and
`wetness_debug.png`. Written with `EUC_ENV_BLESS=1`, compared at FLIP mean 0.01 on the software driver.
Each has a check that holds on any GPU: rain, the street's mean luma is lower than in the dry frame and
the puddle pixels mirror the sky; snow, roofs are brighter than walls; debug, the channels are the
twin's. **No existing golden in any crate may be re-blessed**; one that moves means D4 is broken.

**Settings.** No new key. `r.env.debug_view`'s `wetness` value starts to draw, so its `phase: 5`
mark goes, as the values that already draw have none. `puddle_threshold` is the game's.

**Docs.** Spec: Implementation status (with D2's departure), "Still to do"; `progress.md` row 21; the
known limits in the Findings' last bullet. No guide page covers weather.

**Done when.** `cargo test -p euc_renderer -p euc_env_render`; `cargo run -p xtask -- ci`.

**Review.** No shelter or exposure input in the shader. Module hashes in `compile.rs` unchanged. The dry
test compares bits. No storage buffer in the new render stages.
Still open:
- Person check: approve `city_rain.png`, `city_snow.png` and `wetness_debug.png`.
- Person check: a wet city at night on a real GPU (carried to VER-23). Pass time is VER-20's.

## New outlines (filed in `docs/game-engine/build/rendering/environment.md`)

### ENV-34 Rain occlusion map

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ENV-09 | todo |

**Scope.** `reviews/p5/env09-ruling.md` D10 in full. Gates: `rain_covered` agrees with a CPU ray cast up
through box scenes everywhere but within one texel (0.125 m) of an edge; a roof's top is wet and the
floor under it is not covered-wet; no extra view and no texture in dry weather, and the dry frame keeps its
bits; moving the eye 31 m draws no new map, 33 m draws one; a reader with no publisher builds. Memory is
16 MB while it rains, reported. Re-blesses at most ENV-09's `city_rain.png` and `city_snow.png` (roof
tops), each a Person check.
**Spec.** "Weather on surfaces" (2k, 256 m, on demand); [vfx.md](../../modules/rendering/vfx.md) item 13.

### ENV-35 Rain ripples, porosity and snow height

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | ENV-34 | todo |

**Scope.** Ripples in puddles and streaks on walls, by rain rate; porosity per material and terrain's
`accepts_wetness` and `accepts_snow` per layer, carried to the surface pass; models other than standard;
translucent and forward surfaces through `SURFACE_WEATHER_WGSL`; snow height. The flag channel in the
G-buffer is a renderer decision to take first, not here.
**Spec.** What to build 12; [terrain-foliage.md](../../modules/world/terrain-foliage.md) Interface requests.

## Edits to other packages

- **VFX-23**: depends on VFX-12 and **ENV-34**; its Goal names ENV-34 for the map. `vfx.md` "Not built" and
  the VFX-12 note that name ENV-09's map now name ENV-34. **TERR-39** is unchanged and still what
  dries covered floors.
- **ENV-07** (`env07-ruling.md`) touches `feature.rs` too, in its Lighting block; this package touches
  `uses`, `extract` and a `MaterialResolve` block. Either may land first.

## The implementer must not

Multiply a puddle by shelter, capacity or exposure; change `euc_weather`, a material module, a pinned hash
or a cooked pipeline; add an edge from materials, terrain or VFX to the environment; run the pass in a dry
frame; insert the clipmap on a server; let gameplay read it; build the occlusion map here; re-bless an
existing golden; use a game's city, text or assets in a fixture; or set the package past `review`.
