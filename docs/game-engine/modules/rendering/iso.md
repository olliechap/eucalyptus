# Isometric pixel rendering (`euc_iso`)

| | |
|---|---|
| Created | 2026-11-07 |
| Author | Claude Code |
| Last updated | 2026-11-07 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | rendering |
| Layer | L3 World and systems |
| Crate(s) | `euc_iso` |
| Depends on | [renderer](renderer.md) (peer: the pixel canvas, its textures, quads and HUD), [math](../core/math.md), [tilemap](../world/tilemap.md) (peer: exploration masks drawn as a dither, ISO-06) |
| Used by | 2D games drawn in a fixed projected view: isometric and dimetric pixel art, pixel dioramas, tactics maps. The first ask came from a 2D isometric game in its own repository (2026-11-07), which built a CPU version of most of this module itself |
| Phase first needed | P3c (2D games), Ollie 2026-11-07 |
| Status | Design |

## Implementation status

**Done.** In `euc_iso`, the CPU reference path of v1 (ISO-01 to ISO-06, done):
- The projection (`IsoProjection`: yaw, pitch, pixels a metre and origin; `world_to_screen`,
  `depth`, `screen_to_plane(pixel, height)` over `euc_math::det`; 2:1 dimetric and top-down
  presets) and `IsoCamera`, which a game drives with `FollowCamera2d` in screen pixels and which
  snaps its origin to whole pixels.
- `IsoFrame`: boxes, roofs, spheres, capsules, cylinders and upright sprites traced per pixel with
  a depth test, on one thread or in row bands over the job pool with the same result in every
  kernel mode, uploaded into a streaming canvas texture.
- Shading: generated or hand-made colour `Ramp`s, one `Sun`, and a world-fixed 4×4 Bayer dither
  (`iso.dither`); shadows from a sun-view depth frame, depth-edge outlines and rims
  (`iso.edge_outlines`), and ambient occlusion from rebuilt world points.
- Figures: a light bone `Rig` posed from keyed `FigureClip`s, with notifies that fire once per
  crossing at any frame rate, drawn as primitives at any facing.
- `ChunkCache`: static scenery baked per chunk under a memory budget and composed under dynamic
  primitives texel for texel, and TILE-08 exploration masks drawn as a dither.

The GPU path's first part (ISO-07a, done): `IsoGpu` draws the same primitives as instanced
quads with analytic depth into offscreen targets, matching the CPU per pixel on lavapipe.

The rest of the GPU path (ISO-07b to ISO-07e, done): sprites read from an atlas uploaded when
the images change; `IsoGpuCanvas` shows a GPU frame in the canvas through a painted canvas
texture; `IsoGpuPasses` runs ramps with the dither, sun-view shadows, ambient occlusion and edges
on the GPU; `GpuChunkCache` keeps baked chunk rasters on the device and draws exploration masks.
Each matches the CPU per pixel on lavapipe.

On the CPU path, from the first game's second round of feedback (ISO-08 to ISO-11, done; ISO-12, done), each
off by default so frames that do not use it are unchanged:
- Anchors: a `Draw` built with `Draw::new(..).with_anchor(p)` gives its texels a ground point
  that decides whether the object is seen, and a frame or `ChunkCache` with an under layer keeps
  the nearest surface of another object under each pixel. `reveal_anchors` lets an unseen object
  fall through to what is behind it, and `draw_explore_mask` fogs anchored objects whole.
- Baked chunks with swaying texels (`Draw::with_sway`, moved by whole pixels each flutter step,
  `iso.flutter_fps`) and decals written into the rasters without baking again
  (`ChunkCache::add_decal`, kept for chunks baked later).
- A ground pass (`IsoFrame::draw_ground`, live or baked with `ChunkCache::update_with_ground`),
  coloured per pixel by the game or a `GroundImage`, with animated ground recoloured each frame
  (`repaint_animated`).
- A cut-away (`IsoFrame::cut_near`, `iso.cut_away_density`) that thins what stands in front of a
  point inside an ellipse, and an x-ray (`IsoFrame::xray`) that shows primitives where they are
  hidden, in one colour on a dither.
- `blend_poses`, `BoneMask` and `FigureClip::sample_over`: a keyed clip over part of a rig while
  code poses the rest.

On the CPU path, from the game's third round of feedback (ISO-14, ISO-15 and ISO-17 to ISO-19, done; ISO-16, done), each off by
default:
- Darkness and pools of light: `IsoLights` (an ambient colour and `PointLight`s in world metres,
  optionally cut into dithered bands) applied by `IsoFrame::light` or `light_parallel` after
  shading, and by `light_rgba` to a picture without depth.
- `Draw::with_side_paint` for a box's walls, a roof's gable ends and a cylinder's side; ground
  texels flagged `Texel::GROUND`; `IsoFrame::shadows_with` with a `ShadowPass` that marks only
  the chosen `ShadowReceivers` (all, ground, or paints) and can keep the marks already made,
  with the sun's view framed on the casters. Flat paints share one code, so `Paints` tells ramps apart, not flat colours; only the ground pass sets `Texel::GROUND`, so a ground made of boxes needs `Paints`.
- `ChunkCache::with_baked_shadows`: each chunk bakes the shadows of its own scenery and its
  neighbours' within `shadow_reach`, so only moving casters need a pass each frame.
- `ChunkCache::compose_parallel`: compose by row bands over the job pool, the same texels as
  `compose`.
- `Grain` on a `Ramp`: value noise along the surface moves the shaded step, and
  `IsoFrame::shade_with` adds a game's own offset.
- A ground layer (`IsoFrame::with_ground_layer`, `ChunkCache::with_ground_layer`) keeps the
  ground pass under the top and under layers, so `reveal_anchors` and `cut_away` always fall
  through to ground.

On the CPU path, from the fourth round (ISO-21, done; ISO-20 and ISO-22, done), for speed:
- `compose` and `compose_parallel` read only a band's own swaying texels and the layers a pixel
  holds; `IsoFrame::repaint_animated_parallel` recolours moving ground over the job pool.
- `IsoFrame::shade_parallel` and `shade_with_parallel`.
- `ChunkCache::shade_baked` (or `shade_baked_parallel`) shades baked chunks once for a still
  sun and flags their texels `Texel::SHADED`, which `shade` then leaves; a shadow or occlusion
  pass that changes a texel clears the flag.

On the GPU path, the third round's features a frame of one layer shows (ISO-13, done), each
matching the CPU per pixel on lavapipe: side paint in the instance data; a ground pass whose
colours the game's function gives on the CPU (`GroundPaints`, `IsoGpu::draw_over_ground`), with
animated ground written again under an equal depth test (`IsoGpu::repaint_animated`); texel flags
in the surface target; `IsoGpuPasses::shadows_with` with shadow receivers and keeping passes, the
sun's view framed on the casters; ramp grain in the shade pass; and `IsoGpuPasses::light_pass`
for darkness and pools of light.

On the GPU path, the layers (ISO-23, done), matching the CPU per pixel on lavapipe:
`IsoGpu::layered_frame` makes a frame whose texels carry their objects (anchors), with the
under layer drawn by a peeling pass and the ground layer kept from the `GroundPaints` it drew
(`IsoGpuLayers`, `IsoGpu::read_layers`); `IsoGpuLayerPasses` runs `reveal_anchors`, `cut_away`,
the anchor-aware `draw_explore_mask` and `xray` as full-screen passes. Plain frames are
unchanged.

On the GPU path, the chunk cache's options (ISO-24, done), matching the CPU cache per pixel
on lavapipe: `GpuChunkCache::with_layers` bakes layered rasters whose under and ground layers
compose into a layered frame, the objects numbered again across chunks so `IsoGpuLayerPasses`
works on a composed frame; `update_with_ground` bakes the ground pass with each chunk and
`repaint_animated` recolours its water; swaying draws are baked one raster a sway and composed
moved by the flutter step (`iso.flutter_fps` through `apply_setting`).

On the GPU path, the chunk cache's decals and baked shadows (ISO-25, done), matching the CPU
cache per pixel on lavapipe: `GpuChunkCache::with_baked_shadows` bakes each chunk's shadows from
its own and its neighbours' casters as a mark (bit 16 of a texel's fourth word) in every layer,
which compose, the layer passes and the repaint carry, and `seed_light` turns into a light
target's shadow flags before a keeping `shadows_with` adds the moving casters; `add_decal`
paints the baked rasters in every layer and keeps the decal for chunks baked later, its
animated ground leaving the repaint; `invalidate` drops the chunks a shadow reaches. Readback
fills `Texel::shadowed` from the mark.

**Done (the fifth round, ISO-26 to ISO-29).** From a cozy isometric game's feedback and
its style guide. A dither amount (`IsoShading::dither_amount`, `iso.dither_amount`, live): the
Bayer threshold becomes `0.5 + (t − 0.5) × amount` (`dither_threshold`), so 1 is the full-step
dither, 0.7 spans ±0.35 of a step and 0 picks what dither off picks. A ramp may carry its own
amount (`Ramp::with_dither`) and a lowest step (`with_lowest_step`); `Ramp::solid` is no dither and
never the darkest step, for figures. The GPU's `fs_shade` reads both (two more words a ramp) and
matches the CPU exactly on lavapipe. `ChunkCache::shade_baked_with` (and its parallel form) bakes
the game's own step offset with the chunks, as `shade_with` does on the frame. `Ramp::from_recipe`
builds a ramp from a base colour and `RampStep`s (scale, then mix toward a colour, in sRGB bytes),
for styles whose ramps are a formula. `ChunkCache::apply_setting` (and `GpuChunkCache`'s) takes
`ui.reduced_motion` and holds swaying scenery at rest while it is on (`set_reduced_motion`).
`Prim::scaled_about` and `Draw::scaled_about` scale a primitive or a list of draws about a pivot;
sprites move but keep their size. Filed for the rest of the notes: ISO-30 to ISO-37.

**Done (ISO-37 to ISO-39).** `IsoFrame::to_png(scale)` behind the `png` feature, for
checking frames with no GPU. `Prim::translated` and `Draw::translated` move a list of draws (a
figure on a deck). `IsoFrame::set_paper` gives empty pixels a colour in `rgba` and `upload`,
the texels staying empty; `IsoCamera::fit_box` frames a diorama room at whole pixels a metre and
returns the share of the view it covers. Filed: ISO-40 (slope-scaled shadow bias).

**Done (the fifth round's shading, ISO-30 to ISO-33, ISO-35, ISO-40).** A slope-scaled shadow bias (ISO-40):
`Sun::with_slope_bias(k)` makes the bias `(2 + k × tan θ)` sun texels, θ between the sun and the
blocker's normal, capped at `MAX_SLOPE`, in every shadow pass, live and baked, CPU and GPU, so a
wall a low sun grazes takes no stripes while shadows still meet their casters' feet. The default
(0) is the old fixed bias. A shadow tint (ISO-30): `Sun::with_tint(ShadowTint)` multiplies
shadowed flat texels (flat paint, painted ground, sprites) by a colour once, and with
`ShadowTint::with_ramps` the picked step of shadowed ramp texels too, so shadows can take a hue.
A shadow direction of its own (ISO-31): `Sun::with_shadow_offset(per_metre)` casts every shadow,
live and baked, along a ground offset per metre of height while faces keep the sun's light (a
second `Sun` passed to `shadows_with` still works too); `IsoFrame::contact_marks` lays small
ellipses under casters' bases that shading darkens by their own tint in place of the shadow's,
never twice (`IsoGpuLight::set_contact_marks` on the GPU).
Gloss and bounce on a ramp (ISO-32): `Ramp::with_gloss(Gloss)` paints lit texels above a light
level in a fixed colour, and `Ramp::with_bounce(Bounce)` keeps a floor of light on undersides
that grows as they face further down, so spheres and capsules read as round.
Edges that tint (ISO-33): `EdgeStyle::tinted()` (`EdgeMode::Tint`) darkens silhouettes and the
pixels just behind a nearer object by a multiply and warms top and left rims toward a colour,
keeping each pixel's own colour; `skip_ground` keeps ground texels out of the edges and
`with_ground_slope(proj)` removes the ground's own slope from the depth jumps, in either mode.
A scene grade (ISO-35): `IsoLights::with_grade(SceneGrade)` maps each channel `c × mul + add`
after the ambient, for night or any mood, leaving the paints it keeps (lamp glass, paper)
ungraded; pools of light fade the grade out toward their centres in their dithered bands.

**Done (ISO-36).** Sway that bends by height, a gust and grass tufts, on the CPU and GPU
chunk caches. `Sway` has a `shape` (`SwayShape`): `Shift` (the default, as before), `Bend` (each
screen row of a primitive moves by the offset times its level, `sway_level` of its height above
the primitive's base row over the rows up to its top, so the base never moves and a canopy stays
on its trunk) and `Reach` (as `Bend`, plus a smaller up-and-down motion a quarter period later);
`Sway::offset_at` gives the whole-pixel offset of a level. Each destination row takes its run's
offset, so a bent primitive neither tears nor overlaps itself. `ChunkCache::set_gust(Gust)` starts
each swaying draw's (and tuft's) phase from where its base stands along the wind, so a wave rolls
across; phases are fixed at bake, so a new gust drops the baked chunks. `ChunkCache::with_tufts(Tufts)`
grows blades (and blooms) 1 to a few pixels tall from ground texels chosen by a seeded hash of
their world-fixed pixel, at bake, nearer than the ground like an upright card so props in front
still cover them; they sway as `Bend` and hold still with reduced motion. The engine has no
default grass. On the GPU a bent draw's raster is drawn once and composed a run of rows at a
time under a scissor, and tufts are grown on the CPU and written into rasters of their own; the
composed frames match the CPU's per pixel on lavapipe.

**Done (ISO-41).** `ChunkProps<T>` (`props.rs`) keeps a game's props by the chunk
their ground point is in, each owned by a region key: `add(region, at, prop)`,
`remove_region(region)`, `in_chunk(key)` for the scenery closure, and the chunks a region's
props touch marked changed for `invalidate_changed(&mut ChunkCache)` (or `take_changed` for the
GPU cache), so a scenery source that grows as streamed regions are laid out bakes again where it
changed. Tests in `props_tests.rs`.

**Done (ISO-34).** `IsoCamera::clamp_to_ground(lo, hi, height)` keeps a follow camera's
view inside the map's projected diamond, not a screen box: the ground point under the view's
centre is clamped per ground axis so every corner stays on the map, and an axis wider than the
map is centred. `ground_bounds_px` gives the diamond. The loop is `FollowCamera2d`, then
`look_at_px`, then `clamp_to_ground`, then `chunks_near` and `update`.

**Done (ISO-42).** `ChunkCache::shade_baked` (and its `_with` and `_parallel` forms)
notices a changed palette and shades every baked chunk again, so a season's palette shows
without clearing the cache. `Sun::new`, `Sun::with_ambient` and `IsoShading`'s `with_dither`,
`with_edge_outlines` and `with_dither_amount` build both types without struct literals, which
break when a round adds a field; a literal needs `..Default::default()`.

**Done (the sixth round, ISO-43 to ISO-46).** `ShadowTint::with_ground(rgb)` tints
shadowed ground texels (the ground pass's, or any whose normal faces up: `ShadowTint::is_ground`,
`GROUND_NORMAL_Z`) by a multiply of their own, flat or ramp, while walls and trunks keep `flat`
and `ramps`; on the CPU and GPU. `IsoCamera::clamp_to_ground_with(lo, hi, height, ClampMode)`
lets the view's corners pass the map by `Corners { overscan_m }` metres or keeps only the view's
centre on the map (`ClampMode::Centre`), so a small map is followed; `clamp_to_ground` is
unchanged. `IsoFrame::grade(&SceneGrade)` (and `IsoGpuPasses::grade`) grades a frame without
`IsoLights`, keeping the same paints. `euc_iso::png::encode(rgba, w, h, scale)` (feature `png`)
makes a PNG of any RGBA8 buffer, with errors for an empty size or a wrong length; `to_png` uses
it.

**Done (pipelines that settle on a page, REND-47).** The GPU path's pipelines may be `Pending`
when made, as on a WebGPU page until a later poll (RHI-34). Only a `Failed` one is an error, and
`IsoGpu::ready` says whether every pipeline on the device has settled, so a page draws its first
iso frame once it is true.

**Still to do.** Recording the iso draw itself inside the canvas pass (today it is submitted just
before the frame and only the copy is in the pass). On the GPU, `shade_with`'s per-call offset
and `light_rgba` stay CPU only. euc_iso's `png` feature is not yet compiled or tested by the
pre-merge gate (ISO-47).

## Purpose and scope

Many 2D games are drawn from a fixed projected camera: classic isometric (2:1 dimetric), a 30°
orthographic "diorama" view, or a steeper oblique top-down. The ground is still a plane, so
movement, collision and pathing are the top-down crates' job (`euc_tilemap`,
`euc_gameplay_topdown`); what changes is how the world reaches the screen and how the screen maps
back to the world. Today each such game writes its own projection, picking, depth sorting and
shading.

This module owns, for the lean 2D client and without the 3D world stack:

1. **The projection.** A fixed orthographic camera given by yaw, pitch and pixels a metre, with
   `world_to_screen`, `screen_to_plane(pixel, height)` (picking at a given height, such as a
   gun's muzzle, not only the ground) and a follow camera that works in screen pixels.
2. **Depth-tested primitives drawn to pixels.** Boxes, spheres, capsules, cylinders, roofs
   (prisms) and upright sprites, rasterised into a canvas-sized colour and depth buffer, so
   overlapping props sort per pixel rather than by a sort key.
3. **Pixel-art shading.** Colour ramps (a few hue-shifted steps per material), ordered (Bayer)
   dither between steps, long hard shadows from one sun direction, depth-edge outlines (dark
   silhouettes, light rims) and a cheap ambient occlusion.
4. **Figures from bones.** Characters built from primitives attached to a small skeleton, posed per
   frame, so one rig gives every facing.
5. **Persistent baking.** Static scenery drawn once per chunk into a cached raster the first time
   it is needed and kept, with dynamic objects drawn over it each frame using the cached depth.
   Baked scenery may sway (leaves and grass stepping a few times a second, `iso.flutter_fps`)
   and take marks after the bake (decals), and the ground under it is a pass of its own,
   coloured per pixel, with animated ground such as water.
6. **Seeing through.** Objects shown or hidden whole by the ground they stand on (an anchor),
   falling through to what is behind them while unseen; roofs in front of a point thinned to a
   dither (`iso.cut_away_density`); figures behind something drawn as a dithered silhouette.

Out of scope: perspective cameras, lighting beyond one sun, an ambient colour with point lights
(ISO-14) and the canvas's own 2D lights, and
anything that needs meshes (the [voxel](voxel.md) module turns pixel art into meshes for the 3D
renderer; this module stays on the canvas). Fog of war is data in the tilemap module (TILE-08);
this module only draws it, as a dither.

## Design

**One reference, two paths.** Like other engine modules, the CPU rasteriser is the reference:
deterministic, tested texel for texel, and enough at 480×270 when rows are split over the job
pool. A GPU path (primitives as instanced quads with analytic depth in the fragment shader, depth
testing in the canvas pass) comes later and is checked against the CPU output.

**Output is canvas textures.** The CPU path writes into a streaming canvas texture (REND-27) and
draws with the canvas's existing passes, so canvas lights, grade, ink layers and HUD text keep
working on top.

**Determinism.** Drawing is cosmetic and runs on the frame clock, but picking (`screen_to_plane`)
may feed simulation (an aim point), so the projection's maths use `euc_math`'s deterministic
trigonometry.

## Public API sketch

```rust
pub struct IsoProjection { pub yaw: f32, pub pitch: f32, pub pixels_per_metre: f32, pub origin: Vec2 }
impl IsoProjection {
    pub fn world_to_screen(&self, p: Vec3) -> Vec2;            // canvas pixels, y down
    pub fn screen_to_plane(&self, pixel: Vec2, height: f32) -> Vec2; // ground-plane point
    pub fn depth(&self, p: Vec3) -> f32;                       // larger is nearer
}
pub struct IsoCamera { pub projection: IsoProjection, pub follow: FollowCamera2d } // in pixels

pub enum Prim { Box { .. }, Sphere { .. }, Capsule { .. }, Cylinder { .. }, Roof { .. }, Sprite { .. } }
pub struct Ramp { pub steps: [Rgba8; 5] }
pub struct IsoFrame { /* colour, depth, normal-ish buffer at canvas size */ }
impl IsoFrame {
    pub fn draw(&mut self, cam: &IsoCamera, prim: &Prim, ramp: &Ramp);
    pub fn shadows(&mut self, cam: &IsoCamera, sun: Vec3, casters: &[Prim]);
    pub fn edges(&mut self, outline: Rgba8, rim: Rgba8);
    pub fn upload(&self, canvas: &Canvas2d, tex: CanvasTexture);
}
```

Names are a sketch; the build spec's WPs bind them.

## Integration points

- **Renderer (pixel canvas):** output textures, streaming upload (REND-27), HUD text over the
  picture (REND-26), cursor to canvas pixel (REND-25), painted canvas textures (the GPU path, ISO-07c).
- **Top-down gameplay:** `FollowCamera2d` already works in any unit; the iso camera feeds it the
  target in screen pixels.
- **Places (GAME-58):** a game with several places (outdoor areas and rooms) keeps a `ChunkCache`
  (and its ground and scenery functions) per place in `euc_gameplay_topdown::Places`, not one
  cache cleared on every move, so a place's ground never shows a neighbour's past its edge. At the
  `PlaceChange` that `Places::tick` reports at a transition's midpoint, the game moves the player
  and snaps the camera (`IsoCamera::look_at_px`, or `fit_box` for a room); `Places::fade` (0 to 1
  to 0) drives a `SceneGrade` toward black or a dither dissolve over the transition.
- **Tilemap:** collision and exploration masks stay on the ground plane; the module draws them.
- **Runtime kernel:** `parallel_for` (KERN-21) splits rows over the job pool.

## Performance budgets

Measured on the reference machine (README §2.1), optimised. Benches in `euc_iso/tests`.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| A 480 × 270 frame of 500 primitives drawn over a four-worker pool | ≤ 4 ms | 12 ms | `bench_iso_frame_500_prims` |
| A 480 × 270 GPU frame of baked ground and 500 dynamic primitives, waiting for the GPU | ≤ 2 ms | 8 ms | `bench_iso_gpu_frame_500_prims` |

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P3c (2D games) | Projection and picking, CPU primitives with depth, ramps and dither, shadows and edges, bone figures, chunk baking | A game's frame no longer fits the CPU budget, or wants larger canvases |
| v2 | When a game needs it | GPU path checked against the CPU reference, agent surface | — |

## Open questions

- Whether the GPU path draws primitives analytically in a fragment shader or rasterises small
  meshes through the 3D renderer without the world stack. Decided (Ollie, 2026-11-07): analytic,
  as instanced quads with analytic depth in the fragment shader, depth-tested in the canvas pass,
  so the canvas's lights, grade and HUD keep working and the 3D world stack stays unlinked.
- Whether figures from bones share `euc_animation`'s skeleton and clip types (and its notifies) or
  stay a light 2D rig of their own. Decided (Ollie, 2026-11-07): a light rig in `euc_iso`, with
  notifies that follow `euc_animation`'s rule (each fires once per crossing at any frame rate).
  `euc_animation` links the asset pipeline and physics, which a lean 2D client must not.
