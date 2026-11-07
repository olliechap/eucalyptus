# Isometric pixel rendering build spec (`euc_iso`)

| | |
|---|---|
| Module spec | [rendering/iso.md](../../modules/rendering/iso.md) |
| Crates | `euc_iso` (L3) |
| Level now | v1 CPU path in review (ISO-01 to ISO-06, and ISO-08 to ISO-12 from the second round of feedback); GPU path in review (ISO-07a to ISO-07e) |
| Next level | v1 in P3c (2D games), Ollie 2026-11-07 |
| Checked against | `main` at `33ddbfb` |

## Where the code stands

- **Built (review):** the CPU reference path, ISO-01 to ISO-06: projection and picking, primitives
  with depth, ramps and dither, shadows, edges and ambient occlusion, bone figures, chunk baking
  and exploration masks. A 2D isometric game in its own repository has a CPU version of most of
  v1; its feedback of 2026-11-07 is the source of these WPs. The engine takes no code or content
  from it: each WP builds from the spec and proves itself with generated scenes.
- **Built (review):** analytic primitives on the GPU into offscreen targets, matching the CPU
  (ISO-07a).
- **Built (review):** GPU sprites, the GPU frame shown through the canvas pass, shading passes
  and baking (ISO-07b to ISO-07e).
- **Built (review):** on the CPU path, from the game's second round of feedback: anchors and a
  fall-through under layer (ISO-08), swaying texels and decals in baked chunks (ISO-09), a
  ground pass (ISO-10), cut-away and x-ray (ISO-11), and pose blending with a bone mask
  (ISO-12).
- **Missing:** nothing in P3c. ISO-08 to ISO-11 on the GPU (ISO-13, P4).

## Work packages

### ISO-01 Crate, projection, picking and camera

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | MATH-09 | review |

**Scope.** Create `crates/rendering/euc_iso` (L3, a row in `engine/layers.ron` with the peer edge
to `euc_renderer`, `ships` on the client side, no world features). Add `IsoProjection`
(yaw, pitch, pixels a metre, origin) with `world_to_screen`, `depth` and `screen_to_plane(pixel,
height)`, and `IsoCamera`, which follows a target in screen pixels through `FollowCamera2d`.
Tests: round trips `screen_to_plane(world_to_screen(p), p.z) == p.xy` within a pixel across
yaws and pitches, the classic 2:1 dimetric preset, a ray through the cursor at a given height
passes within half a pixel of it, deterministic results in strict mode.

**Spec.** The iso module spec's projection item; `euc_gameplay_topdown::FollowCamera2d`.

**Built (review).** `crates/rendering/euc_iso` (L3, `side = "client"`, `ships`) with its row in
`layers.ron`. In `projection.rs`: `IsoProjection { yaw, pitch, pixels_per_metre, origin }` with
`world_to_screen`, `depth` (larger nearer) and `screen_to_plane(pixel, height)`, `dimetric_2to1`
and `top_down` presets, and `IsoBasis`, the sines and cosines computed once through
`euc_math::det` for many points. Ground x and y match the top-down crates (x right, y down at yaw
0), z is up.

Differences from the scope:
- `IsoCamera` does not hold a `FollowCamera2d`: `euc_gameplay_topdown` is L4 and this crate L3.
  The game owns the follow camera and drives it in screen pixels
  (`follow.update(cam.target_px(pos), dt)`, `cam.look_at_px(follow.center)`), and
  `view_projection` floors the origin to whole pixels. A test drives it with the real
  `FollowCamera2d` as a dev-dependency.
- The peer edge to `euc_renderer` came with ISO-02, its first use.

Tests (`tests.rs`): round trips within a pixel over 48 yaw and pitch pairs; the 2:1 preset's tile
diamond is twice as wide as tall and up is straight up; top-down matches the top-down crates; a
cursor picked at four heights reprojects within half a pixel; depth grows toward the camera
without moving the pixel; pinned bits in strict mode, equal to a hand computation with
`det::soft`; the follow camera keeps the target in its dead zone on whole-pixel origins.

### ISO-02 CPU primitives with depth

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-01, REND-27, KERN-21 | review |

**Scope.** `IsoFrame` (colour, depth and a coarse normal at canvas size) and `draw` for boxes,
spheres, capsules, cylinders, roofs and upright sprites, rasterised analytically per pixel with a
depth test, split by rows over `parallel_for`, and `upload` into a streaming canvas texture.
Tests: goldens of a generated scene; overlapping primitives sort per pixel; identical output in
every kernel mode; a 480×270 frame of 500 primitives under an `euc_verify` budget.

**Spec.** The iso module spec's primitives item and design.

**Built (review).** In `frame.rs`: `Prim` (box and roof with a yaw, sphere, capsule, upright
cylinder, upright sprite over an `IsoImage`), `Paint`, `Draw` and `IsoFrame`, one `Texel` per
pixel (colour, depth, a normal packed to `i8`, the paint, and the shadow and occlusion fields
ISO-03 and ISO-04 use). Each primitive is traced per pixel from above it down the view: boxes
and roofs as convex planes, spheres, capsules and cylinders in closed form. A sprite is a
vertical card, so its depth rises row by row and a wall in front hides its legs, not its head.
`draw` runs on one thread; `draw_parallel` splits the rows into bands of eight over
`JobSystem::parallel_chunks_mut`, each band drawing every primitive in order, so ties go to the
earlier draw in every kernel mode. `upload` writes a streaming canvas texture (REND-27) from a
buffer the frame keeps. The bench `bench_iso_frame_500_prims` has its budget in the module
spec (4 ms target, 12 ms limit); it measured 3.4 ms on four workers here.

Tests (`frame_tests.rs`, `tests/bench_frame.rs`): an ASCII golden of every kind; a hash golden
of the same scene in strict mode; analytic depth and normals of a sphere and a box; two crossing
boxes match, per pixel, the nearer of each drawn alone, in either order, each in front somewhere;
a sprite behind a low wall; the same hash in normal, deterministic (both) and shuffle modes; a
500-primitive frame; upload refuses a texture of the wrong size.

### ISO-03 Ramps and dither

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | ISO-02 | review |

**Scope.** `Ramp` (a few colour steps, built by hand or generated with a hue shift toward warm
lights and cool shadows) and shading from the coarse normal and a sun direction into ramp steps,
with a 4×4 Bayer dither between steps (`iso.dither`, made live). Tests: generated ramps are
monotonic in lightness; dither patterns are stable as the camera moves by whole pixels.

**Spec.** The iso module spec's shading item; `iso.settings.ron`.

**Built (review).** In `shade.rs`: `Ramp` (1 to 16 steps by hand, or `Ramp::generate(base,
steps, hue_shift)`, even steps of OKLab lightness with the hue turned toward cool blue in the
shadows and warm yellow in the lights, and a small tint so greys shift too), `Palette`, `Sun`
(direction and ambient floor) and `IsoShading` with `apply_setting` for `iso.dither`, now live.
`Paint::Ramp(id)` keeps the pixel's normal; `IsoFrame::shade` turns the light level into a ramp
step, dithered by the 4×4 Bayer matrix indexed from the projection's origin, so the pattern is
fixed to the world as the camera moves by whole pixels. A missing ramp shows magenta.
`generate` uses the platform's `powf` and `cbrt`: colour is cosmetic, and the goldens use
hand-made ramps.

Tests (`shade_tests.rs`): generated ramps strictly rise in lightness for 8 bases, 5 step counts
and 3 shifts; shadows lean blue and lights yellow, and no shift stays grey; a scene shifted by
whole pixels in four directions shades identically; the matrix holds each threshold once; a
floor lit 0.4 of a step takes the upper step at exactly 6 of 16 pixels with dither and none
without; hash goldens with dither on and off; the setting applies.

### ISO-04 Shadows, edges and ambient occlusion

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-03 | review |

**Scope.** Long hard shadows from one sun direction (casters projected onto the ground and onto
other primitives through the depth buffer), depth-edge outlines and rims (`iso.edge_outlines`,
made live), and a cheap ambient occlusion from depth differences. Tests: goldens of a generated
scene with each pass on and off.

**Spec.** The iso module spec's shading item.

**Built (review).** In `passes.rs`. `IsoFrame::shadows` draws the casters from the sun's view
(`sun_projection`, an `IsoProjection` whose camera direction is the sunlight, framing the
frame's visible points at its pixels a metre, at most 2048 pixels a side) and marks each
pixel whose world point that view sees something nearer the sun than (two sun texels of slack),
so shadows fall on the ground and on other primitives alike; a sun at the horizon casts
nothing. `edges` recolours the nearer side of a depth jump over `EdgeStyle::threshold`: a rim
where the farther neighbour is above, an outline beside or below, when `iso.edge_outlines` (now
live) is on. `ambient_occlusion` rebuilds the world points eight neighbours away and darkens a
pixel by how steeply and how near they rise above its surface; `shade` dims the light by it.

Difference from the scope: occlusion compares rebuilt world points against the pixel's normal
rather than raw depth differences. In this view a wall behind a pixel is farther in depth but
above it, so raw depth missed the foot of every wall.

Tests (`passes_tests.rs`): a tower's long shadow covers the ground toward the camera and the top
of a block in it, not open ground or the tower's top; a disc's sides are outlined, its top edge
is a rim, its middle and the setting off are untouched; a wall's foot is occluded and open
ground and a flat top are not; hash goldens with no pass, each pass alone and all three.

### ISO-05 Figures from bones

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-02 | review |

**Scope.** A small rig (bones with lengths and primitives attached) posed per frame from keyed
poses, drawn as ISO-02 primitives, so one rig gives every facing; timed notifies on clips (a
swing's landing frame). Decide first, in the spec's Open question, whether to share
`euc_animation`'s skeleton and notifies. Tests: posed bone positions; notifies fire once on
their frame at any frame rate.

**Spec.** The iso module spec's figures item and Open questions; the animation spec's notifies.

**Built (review).** In `figure.rs`, a light rig as decided: `Bone` (parent, length, offset from
the parent's tip, rest rotation), `Part` (a limb, sphere, capsule or box on a bone, with a
`Paint`), `Rig` with `pose`, `append_draws` and `draw_clip`, `FigurePlacement` (position and
facing yaw, so one rig gives every facing), `FigureClip` (per-bone rotation keys and notifies,
looping or not) and `ClipPlayer::advance`, which returns the notify ids crossed. Rotations come
from `rotation_about` over `euc_math::det`.

Differences from the scope:
- Keys blend with a normalised lerp of quaternions on the shorter arc, not slerp: no trigonometry
  per sample, so the same keys give the same bits everywhere. The midpoint of two keys is exact.
- A looping clip does not blend from its last key back to its first; a seamless loop ends on its
  first key.
- `PartShape::Box` stays upright and turns by its bone's yaw only, since `Prim::Box` takes a
  yaw; limbs, capsules and spheres follow any rotation.
- Notifies follow `euc_animation`'s rule (markers in `(from, to]`, times clamped into the clip, a
  marker at 0 fires on the first advance, at most `MAX_LOOPS_PER_TICK` loops a tick, a clip that
  does not loop stops at its end) but count crossings from the player's stored `f32` times, so
  consecutive advances cover the timeline without gaps or overlaps even when a wrap rounds onto
  a marker. Ids are the game's `u32`s.

Tests (`figure_tests.rs`): a three-bone chain's roots and tips at rest and turned, against hand
computations; keys interpolate and hold; every posed point turns about the figure with its
facing; bad bones and parts are refused; looping notifies fire once per crossing at 30, 60 and
144 Hz and irregular steps, steps landing on markers fire once, a long step clamps its loops; a
clip that does not loop fires its end once; a figure draws into a frame and differs by
facing.

### ISO-06 Chunk baking

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-04 | review |

**Scope.** Static scenery drawn once per world chunk into cached colour and depth rasters the
first time a chunk comes near the view, kept (with a memory budget and eviction), and composed
each frame with dynamic primitives depth-tested against the cached depth. Drawing an
exploration mask (TILE-08) over it as a dither. Tests: a baked frame equals a fully redrawn one
texel for texel; eviction under budget; a mask hides unseen ground.

**Spec.** The iso module spec's baking item; TILE-08.

**Built (review).** In `bake.rs`: `ChunkCache` (a projection, square chunks in metres, the
tallest scenery's height and a byte budget). `update` lists the chunks near the view (the view's
corners picked at the ground and at that height, widened by a margin), asks the game's closure
for each new chunk's static primitives and draws them once into a raster covering every pixel
they reach, so a primitive crossing a chunk edge draws whole. Over budget, it evicts the least
recently used chunks not near the view. `compose` copies the rasters into a frame with a depth
test in key order; the dynamic primitives draw over it. The rasters are drawn at a zero origin,
so they stay valid while the camera scrolls by whole pixels. `draw_explore_mask` hides pixels
whose ground point a TILE-08 `ExploreMask` has not seen, dithered by its seen value; this adds
the peer edge to `euc_tilemap`.

Difference from the scope: the cache keeps each chunk's drawn `Texel`s (colour, depth, normal,
paint), not shaded colour, and shading, shadows and the mask run each frame on the composed
frame, so dynamic casters still shadow baked ground.

Tests (`bake_tests.rs`): at four camera positions a composed frame with dynamic primitives
equals a full redraw texel for texel, sprites and edge-crossing props included, and an update
in place bakes nothing; scrolling 40 views under a three-view budget stays under it, never
evicts a chunk in view, bakes each chunk once, and bakes evicted chunks again on return; a mask
shows seen ground, fogs unseen ground and dithers the falloff ring.

The GPU path, ISO-07, was split on 2026-11-07, after Ollie decided the Open question (analytic: instanced quads with
analytic depth in the fragment shader), into ISO-07a to ISO-07e below. The CPU path stays the
reference: each part is checked against it.

### ISO-07a GPU primitives with analytic depth

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-02 | review |

**Scope.** A WGSL pipeline in `euc_iso::gpu` that draws boxes, roofs, spheres, capsules and
cylinders as instanced quads over each primitive's pixel bounds. The fragment shader traces the
CPU reference's ray (analytic ray-primitive intersection). It writes colour, depth, the coarse
normal and the paint code into offscreen targets of canvas size, depth-tested so nearer wins and
the earlier draw wins ties. Instances are built as the CPU builds its primitives, and the targets
read back as `Texel`s. Tests: per-pixel comparison with `IsoFrame::draw` for the generated scene
and a 500-primitive crowd from three views: at most 0.2% of pixels differing, depth within 1 mm,
normals within 2/127. The tests skip with a message when there is no adapter.

**Spec.** The iso module spec's design ("One reference, two paths") and its decided Open
question on the GPU path.

**Built (review).** In `src/gpu/`: `iso.wgsl` (one pipeline: instanced quads, the CPU's ray
tests per fragment, colour to `Rgba8Unorm`, a `Rgba32Uint` surface target with the depth's
bits, the normal, the paint code and a drawn flag, and `frag_depth` mapped over the frame's depth
range into `Depth32Float` with a Greater test, so equal depths keep the earlier draw);
`instances.rs` (`IsoInstance`, 144 bytes, and `gpu_instances`); `mod.rs` (`IsoGpu::new(&Device)`,
`frame(w, h)`, `draw(&mut frame, &IsoProjection, &[Draw]) -> IsoGpuReport`, `read_texels`). It
uses `euc_rhi` (L2), which the renderer links already, so a 2D build gains no crate.

Measured on lavapipe: no pixel differs in the generated scene (160 × 90) or the 500-primitive
crowd at 480 × 270 from the dimetric, a yaw 0.7 and pitch 0.9, and the top-down view; depth
within 1.1e-4 m, normals within 1/127. The tolerances above leave room for other GPUs.

Differences from the scope:
- Upright sprites are skipped and counted (`skipped_sprites`); they need an atlas (ISO-07b).
- `gpu_instances` repeats the CPU's per-primitive preparation (`frame.rs`'s private
  `prepare_one`) rather than sharing it. The comparison tests catch drift; sharing it is a
  small follow-up.
- `IsoGpu::draw` clears the frame first, since the depth mapping is per frame; it does not add
  onto an earlier draw as `IsoFrame::draw` can.
- The targets are offscreen; the canvas pass is ISO-07c (built: `IsoGpuCanvas`).

### ISO-07b Upright sprites on the GPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | ISO-07a | review |

**Scope.** Sprite images packed into an atlas texture, uploaded when a frame's images change.
Sprites are drawn as instances whose fragment reads the texel, drops alpha under 128, and gives
the card depth that rises row by row from the feet, as the CPU does. Tests: the generated scene
with its sprite matches `IsoFrame::draw` within ISO-07a's tolerance, and a sprite behind a wall
is hidden row by row on the GPU as on the CPU.

**Spec.** The iso module spec's primitives item; ISO-02's sprite rule.

**Built (review).** `gpu_instances` packs each distinct sprite image (by address) once into a
`SpriteAtlas`, stacked top to bottom as RGBA8 in `u32`s up to `MAX_ATLAS_SIDE` (8192) texels
tall; `IsoGpu` keeps the uploaded `R32Uint` texture and uploads again only when the atlas's
hash changes. A sprite instance carries the CPU's preparation (`frame.rs`'s `prepare_one`, now
`pub(crate)` and shared): its corner, feet row, feet depth, depth rise per row and normal. The
fragment reads the texel, drops alpha under 128 and writes the rising card depth. A sprite past
the atlas cap is skipped and counted in `skipped_sprites`.

Tests (`gpu/sprite_tests.rs`, `gpu/tests.rs`): the atlas holds each image once, with copies
reading the same rows; 24 sprites of two images over a floor match the CPU (on lavapipe no
pixel differs, depth exact) and a second draw reuses the atlas with the same result; a sprite
behind a low wall is hidden row by row as on the CPU, row for row; the generated scene now
includes its sprite.

### ISO-07c GPU frames in the canvas pass

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-07a, REND-27 | review |

**Scope.** The GPU frame drawn inside the pixel canvas's pass instead of uploaded from the CPU. A
small additive hook in `euc_renderer`'s canvas, named in both module specs, lets a peer record a
pass into a canvas texture before the canvas's quads. An `IsoGpu` frame then fills that texture
each frame, so canvas lights, grade, ink layers and HUD text draw on top unchanged, and the 3D
world stack stays unlinked. Tests: a `Forward2d` capture of a generated scene drawn through the
GPU path equals the same scene uploaded from `IsoFrame` within tolerance; HUD text and a canvas
light over it match the CPU-upload capture; the lean 2D client links no world crate.

**Spec.** The iso module spec's "Output is canvas textures" and Integration points; the renderer
spec's pixel canvas (REND-25 to REND-27).

**Built (review).** In `euc_renderer`'s canvas, painted textures (`canvas/paint.rs`):
`Canvas2d::create_painted_texture(w, h, painter)` adds an RGBA8 sRGB canvas texture that
`painter(&mut CanvasPaint { encoder, device, target, width, height })` fills on the GPU each
frame. It runs in `renderer.canvas2d.paint` (`Canvas2dFeature::PAINT`), the first canvas pass,
before the ink, light and quad passes, in the frame's encoder. The texture has no CPU copy: it is
made again, transparent, after a device loss, and `update_texture`/`write_texture` refuse it. In
`euc_iso::gpu` (`canvas.rs`): `IsoGpuCanvas::new(Arc<IsoGpu>, &Canvas2d, w, h)`, `texture()`,
`draw(proj, draws)`, `read_texels()`, `remove(canvas)`; its painter copies the `Rgba8Unorm`
colour target into the painted texture byte for byte. Measured on lavapipe through a forward2d
capture at 2x: the generated scene (160 × 90) from the GPU path equals the CPU `IsoFrame::upload`
capture in every pixel, with and without a canvas light and HUD text over it. No crate added;
`check-deps` and `check-server` pass.

Differences from the scope:
- The iso draw is submitted by `IsoGpu::draw` just before the renderer's frame; only the copy is
  recorded in the canvas pass. Recording the draw in the painter needs `IsoGpu::draw` split into
  an encode and a submit.
- After a device loss the painted texture is transparent until the game makes its
  `IsoGpuCanvas` again on the new device.

### ISO-07d Shading, shadows, edges and AO on the GPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-07c, ISO-04 | review |

**Scope.** Ramps with the world-fixed Bayer dither, sun-view depth shadows, depth-edge outlines
and rims, and ambient occlusion as full-screen passes over the GPU surface target, honouring
`iso.dither` and `iso.edge_outlines`. Tests: each pass on and off matches `IsoFrame::shade`,
`shadows`, `edges` and `ambient_occlusion` on the same scene within a stated tolerance (dither
thresholds exact where both agree on the ramp step); the dither stays fixed as the camera scrolls
by whole pixels.

**Spec.** The iso module spec's shading item; `iso.settings.ron`.

**Built (review).** In `src/gpu/passes.rs` and `passes.wgsl`: `IsoGpuPasses` runs the CPU's
shading passes as full-screen fragment passes over an `IsoGpuFrame`'s surface target, in the
CPU's order. `shadows` draws the casters with the ISO-07a pipeline from `sun_projection`'s view
into a second frame and marks pixels whose rebuilt world point that view sees something nearer
the sun than (two sun texels of slack). `ambient_occlusion` rebuilds the world points eight
neighbours away as the CPU does. Both write an `IsoGpuLight` target (`Rg8Unorm`: shadowed flag,
occlusion byte). `shade` picks ramp steps from a palette storage buffer with the 4×4 Bayer
dither indexed from the projection's floored origin (`iso.dither`), shows magenta for a missing
ramp and leaves flat paints alone. `edges` recolours the nearer side of depth jumps with
outlines and rims when `iso.edge_outlines` is on. `read_light` reads the light target back.

Measured on lavapipe: with no pass, dither, shadows, edges, AO and all four, no pixel's colour,
shadow flag or occlusion differs from the CPU on the tower scene (128 × 96), every primitive
kind (160 × 90, with a flat paint and a missing ramp) and the 500-primitive crowd (480 × 270,
no pass and all four; occlusion within 1). A floor 0.4 of a step between two steps matches
exactly. The dither is unchanged as the camera scrolls by whole pixels. The tolerances (0.5% of
pixels per pass, 0.1% where both sides shade the same inputs) leave room for other GPUs.

Difference from the scope: the sun view frames the canvas between the casters' depth range
rather than the frame's drawn points, so nothing is read back. Its origin is whole pixels either
way, so it samples the CPU's texel grid. A receiver that is not a caster and lies deeper than
every caster stays lit.

### ISO-07e Baked chunks and the frame budget on the GPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-07d, ISO-06 | review |

**Scope.** ISO-06's cached chunk rasters kept as GPU textures. Dynamic primitives are
depth-tested against them, the exploration mask dither is applied, and eviction stays under the
memory budget. A bench draws a 480 × 270 frame of 500 primitives plus baked ground under an
`euc_verify` budget. Tests: a baked GPU frame equals a fully redrawn GPU frame and the CPU baked
frame within tolerance; eviction under budget; the bench reports against its budget.

**Spec.** The iso module spec's baking item and Performance budgets; TILE-08.

**Built (review).** In `src/gpu/chunks.rs` and `chunks.wgsl`: `GpuChunkCache` follows
`ChunkCache`'s rules (the same chunks near the view, one raster per chunk covering all its
primitives' pixels, least recently used chunks not near the view freed over a byte budget at
24 bytes a pixel) with each chunk drawn once by `IsoGpu` into textures that stay on the device.
`compose` copies the rasters into a frame in key order through a depth-tested pass, with one
depth range over the chunks and the dynamic primitives, then draws the dynamic primitives over
them (`IsoGpu::draw` gained a `DepthRange` and a draw that loads rather than clears).
`draw_explore_mask` uploads the TILE-08 mask's cells under the view and dithers unseen ground
to fog from rebuilt world points, as `draw_explore_mask` does on the CPU. The bench
`bench_iso_gpu_frame_500_prims` (baked ground and 500 dynamic primitives at 480 × 270, waiting
for the GPU) has its budget in the module spec, 2 ms target and 8 ms limit for the reference
machine's GPU; on lavapipe, a software rasteriser on the CPU, it measured 17.6 ms.

Tests (`gpu/chunks_tests.rs`, `tests/bench_gpu_frame.rs`): at three camera positions a composed
GPU frame equals a full GPU redraw (no pixel differs, depth exact) and the CPU cache's frame (no
pixel differs, depth within 5e-5 m), baking the same chunks as the CPU; scrolling 30 views under
a three-view budget stays under it and never frees a chunk in view; the GPU mask matches the CPU
on every pixel.

Difference from the scope: shading (ISO-07d) runs on the composed `IsoGpuFrame` like on any
other; the cache keeps unshaded rasters, as the CPU cache does, so dynamic casters still shadow
baked ground.

ISO-08 to ISO-12 come from the same game's second round of feedback (2026-11-07): what it still
draws with its own rasteriser before it can move to `euc_iso`'s CPU path. Each is CPU only and
off by default, so frames that do not use them are unchanged, byte for byte, and the GPU path
still matches the CPU on them. ISO-13 brings the new features to the GPU.

### ISO-08 Anchors and the fall-through layer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-06 | review |

**Goal.** A house, tree or car appears whole once the ground it stands on has been seen, and
until then the ground behind it shows: a hidden roof never hides newly seen road.

**Read first.** The module spec's baking item; ISO-06 above; `frame.rs`, `bake.rs`;
`euc_tilemap::ExploreMask` (TILE-08).

**Change.** `frame.rs` (`Draw` options and constructor, `Texel::anchor`, the under layer),
`layers.rs` (new: `reveal_anchors`), `bake.rs` (`ChunkCache::with_under_layer`, an anchor-aware
`draw_explore_mask`), every `Draw { .. }` literal in the crate and its tests (now `Draw::new`).

**API.**

```rust
pub struct Draw<'a> { pub prim: Prim<'a>, pub paint: Paint, pub anchor: Option<Vec2>, pub sway: Option<Sway> }
impl<'a> Draw<'a> {
    pub const fn new(prim: Prim<'a>, paint: Paint) -> Self;
    pub const fn with_anchor(self, anchor: Vec2) -> Self;
}
pub struct Texel { /* ISO-02 fields */ pub flags: u8, pub anchor: Option<Vec2> }
impl Texel { pub fn same_object(&self, other: &Texel) -> bool; }
impl IsoFrame {
    pub fn with_under_layer(width: u32, height: u32) -> Self;
    pub fn has_under_layer(&self) -> bool;
    pub fn under(&self) -> Option<&[Texel]>;
    pub fn layers_mut(&mut self) -> (&mut [Texel], Option<&mut [Texel]>);
}
pub fn reveal_anchors(frame: &mut IsoFrame, proj: &IsoProjection, mask: &ExploreMask) -> u32;
impl ChunkCache {
    pub fn with_under_layer(self) -> Self;
    pub fn has_under_layer(&self) -> bool;
}
```

**Steps.**
1. `Draw::new` and the `with_` setters, so options added later stay optional; every literal in
   the crate moves to it (no other crate builds an iso `Draw`).
2. Each texel carries its draw's anchor. A frame built with `with_under_layer` keeps, under each
   pixel's top texel, the nearest surface that is not part of the top's anchored object (two
   texels are one object when both carry the same anchor; unanchored draws are each their own).
   That rule is independent of draw order, so a chunk's top and under layers merge into a frame's
   exactly, in `draw_parallel` too.
3. `reveal_anchors` (after drawing, before shading): a top texel whose anchor the mask has not
   seen, dithered by the Bayer threshold as the mask pass dithers, falls through to the under
   texel. `draw_explore_mask` reads the anchor when a texel has one, so a seen object never fogs
   in slices. One layer falls through: an anchored under texel that is unseen too fogs.
4. `ChunkCache::with_under_layer` bakes and composes the under layer; a frame without the layer
   composes as before.

**Tests.** `layers_tests.rs`: `texels_carry_their_draws_anchor`;
`the_under_layer_keeps_the_nearest_surface_of_another_object` (under a house lies the ground,
never its own body; unanchored, the roof's under is the body; any draw order gives the same
layers; a frame without the layer hashes as before); `both_layers_draw_the_same_in_every_kernel_mode`;
`a_roof_anchored_to_unseen_ground_hides_whole_and_the_ground_behind_shows` (no slice of the house
left, the frame equals the bare ground's);
`an_anchored_house_on_seen_ground_shows_whole` (unanchored, the same house fogs in slices);
`without_an_under_layer_an_unseen_anchored_object_fogs_whole`. `bake_tests.rs`:
`a_baked_under_layer_equals_a_full_redraw_in_both_layers`.

**Settings.** None.

**Done when.** `cargo test -p euc_iso` passes, the earlier goldens and GPU parity tests
unchanged; `cargo clippy -p euc_iso --all-targets -- -D warnings`; `cargo run -p xtask -- ci`.

**Review.** The under rule's order independence (the bake equality test checks it); the fast
path of a frame without the layer is unchanged; `Texel` grew from 16 to 28 bytes, which the
CPU cache's byte budget counts (the GPU's baked texel, `GPU_BAKED_TEXEL_BYTES`, is unchanged).

**Built (review).** As above, in `frame.rs`, `layers.rs` and `bake.rs`. `insert` is the one
rule both `raster_band` and `ChunkCache::compose` use; `draw_parallel` splits both layers into
the same bands. A frame without the layer skips a texel that is not nearer before building it,
as before. Tests as listed; every earlier test, golden and bench passes unchanged (GPU tests
skipped here: no adapter).

### ISO-09 Flutter and decals in baked chunks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-08 | review |

**Goal.** Baked scenery with parts that move (leaves and grass tufts swaying at about 8 steps a
second) and marks added after the bake (a stain on the ground), without baking again.

**Read first.** ISO-06 and ISO-08 above; `bake.rs`.

**Change.** `frame.rs` (`Sway`, `sway_offset`, `Draw::with_sway`), `bake.rs` (flutter texels,
`Decal`, the flutter step), `iso.settings.ron` (`iso.flutter_fps`).

**API.**

```rust
pub struct Sway { pub phase: u8, pub amplitude: u8 }
impl Sway { pub const fn new(phase: u8, amplitude: u8) -> Self; }
pub fn sway_offset(phase: u8, step: u32, amplitude: u8) -> i32;
impl<'a> Draw<'a> { pub const fn with_sway(self, sway: Sway) -> Self; }
pub const FLUTTER_FPS: &str = "iso.flutter_fps";
pub struct Decal { pub center: Vec2, pub max_height: f32, pub shape: DecalShape }
pub enum DecalShape { Disc { radius: f32, paint: Paint }, Image { image: Arc<IsoImage>, metres_per_texel: f32 } }
impl Decal {
    pub const DEFAULT_MAX_HEIGHT: f32;
    pub fn disc(center: Vec2, radius: f32, paint: Paint) -> Self;
    pub fn image(center: Vec2, image: Arc<IsoImage>, metres_per_texel: f32) -> Self;
    pub fn with_max_height(self, max_height: f32) -> Self;
}
impl ChunkCache {
    pub const DEFAULT_FLUTTER_FPS: f32;
    pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool;
    pub fn flutter_fps(&self) -> f32;
    pub fn flutter_step(&self) -> u32;
    pub fn set_flutter_step(&mut self, step: u32);
    pub fn set_flutter_time(&mut self, time_s: f64);
    pub fn add_decal(&mut self, decal: Decal) -> u32;
    pub fn decals(&self) -> &[Decal];
    pub fn clear_decals(&mut self);
}
```

**Steps.**
1. A draw with a sway is baked apart: its texels (anchor kept) go in a list beside the chunk's
   static raster, which holds what is behind them. `compose` adds them after the rasters, each
   moved sideways by `sway_offset(phase, step, amplitude)` whole pixels, a triangle wave of
   period `4 × amplitude` steps, integer only. `IsoFrame::draw` ignores the sway.
2. The step is set by the game (`set_flutter_step`) or from the frame clock
   (`set_flutter_time`, `floor(time × iso.flutter_fps)`).
3. `add_decal` paints the baked texels, in both layers, whose world point lies inside the
   decal on the ground and no higher than `max_height`: a disc with a paint (a ramp paint keeps
   shading) or a flat image. The cache keeps its decals and paints them into chunks baked later,
   so eviction and `invalidate` do not lose them.

**Tests.** `bake_tests.rs`: `sway_offsets_follow_a_triangle_wave_from_their_phase`;
`flutter_offsets_texels_by_phase_deterministically` (at nine steps the composed frame equals the
static raster with the leaf drawn alone moved by the offset; the cycle repeats; at no amplitude
it equals a full redraw); `the_flutter_step_follows_the_clock_and_its_setting`;
`a_decal_changes_baked_colour_without_rebaking` (no bake, only ground texels in the disc change,
depth and normal kept; a chunk baked again gets the decal back);
`an_image_decal_paints_its_opaque_texels_flat_on_the_ground`.

**Settings.** `iso.flutter_fps` (`Float(1, 60)`, default 8, live: `ChunkCache::apply_setting`).

**Done when.** As ISO-08, and `cargo run -p xtask -- check-settings`.

**Review.** Sway is cosmetic and integer, so every platform moves the same pixels; decals are
applied in the order they were added.

**Built (review).** As above, in `frame.rs` and `bake.rs`. Swaying draws are drawn one sway at a
time at bake, so each texel keeps its own; a chunk's bytes count its flutter texels. Tests as
listed.

### ISO-10 Ground pass

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | ISO-06, ISO-03 | review |

**Goal.** Textured terrain (grass, dirt, sand, road markings, water that moves) as the floor
under everything, coloured per pixel by the game, live or baked.

**Read first.** ISO-03 and ISO-06 above; `frame.rs`, `bake.rs`.

**Change.** `ground.rs` (new), `bake.rs` (`update_with_ground`, `with_ground_height`),
`frame.rs` (`Texel::ANIMATED`).

**API.**

```rust
pub struct GroundSample { pub world: Vec2, pub pixel: [i32; 2] }
pub struct GroundPaint { pub paint: Paint, pub animated: bool }
impl GroundPaint { pub const fn still(paint: Paint) -> Self; pub const fn animated(paint: Paint) -> Self; }
pub struct GroundImage<'a> { pub image: &'a IsoImage, pub origin: Vec2, pub metres_per_texel: f32, pub wrap: bool }
impl GroundImage<'_> { pub fn sample(&self, world: Vec2) -> Option<Rgba8>; }
impl Texel { pub const ANIMATED: u8; }
impl IsoFrame {
    pub fn draw_ground(&mut self, proj: &IsoProjection, height: f32,
        color: impl FnMut(GroundSample) -> Option<GroundPaint>);
    pub fn repaint_animated(&mut self, proj: &IsoProjection,
        color: impl FnMut(GroundSample) -> Option<Paint>) -> u32;
}
impl ChunkCache {
    pub fn with_ground_height(self, height: f32) -> Self;
    pub fn update_with_ground<'s>(&mut self, proj: &IsoProjection, view: [u32; 2], margin: u32,
        scenery: impl FnMut(ChunkKey, &mut Vec<Draw<'s>>),
        ground: impl FnMut(GroundSample) -> Option<GroundPaint>) -> BakeReport;
}
```

**Steps.**
1. `draw_ground` traces the plane at a height under every pixel, depth-tested like any draw, its
   texels facing straight up so ramp paints shade. The game's function gets the ground point and
   a world-fixed pixel (canvas pixel less the floored origin), the same live and baked, so a
   pattern stays fixed as the camera scrolls. `GroundImage` samples a world-space image.
2. Animated ground is flagged; `repaint_animated` recolours flagged texels in both layers each
   frame from their ground point, without tracing again.
3. `update_with_ground` bakes each new chunk's ground square first, then its scenery; the flag
   survives the bake, so baked water still moves.

**Tests.** `ground_tests.rs`: `the_ground_pass_fills_depth_and_colour_from_the_callback`;
`primitives_draw_over_the_ground_and_the_ground_stays_behind` (before or after, the same frame);
`animated_ground_repaints_without_tracing_again`;
`ground_patterns_stay_fixed_to_the_world_as_the_camera_scrolls`;
`a_ground_image_samples_world_space_and_wraps`; `ramp_ground_shades_like_a_surface_facing_up`
(matches a ramp-painted slab). `bake_tests.rs`:
`baked_ground_equals_a_live_ground_pass_and_water_repaints`.

**Settings.** None.

**Done when.** As ISO-08.

**Review.** The callback runs once a pixel (a 480 × 270 frame is 130k calls); a baked chunk
calls it once a pixel of its raster, at bake.

**Built (review).** As above, in `ground.rs` and `bake.rs`. Tests as listed.

### ISO-11 Cut-away and x-ray

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | ISO-08 | review |

**Goal.** Roofs and canopies in front of the player thin to a dither inside an ellipse around
them, and the player and close chasers show as a dithered silhouette through anything in front.

**Read first.** ISO-08 above; `layers.rs`, `shade.rs` (`bayer_threshold`).

**Change.** `layers.rs`, `iso.settings.ron` (`iso.cut_away_density`).

**API.**

```rust
pub const CUT_AWAY_DENSITY: &str = "iso.cut_away_density";
pub struct CutAway { pub center: Vec2, pub radii: Vec2, pub depth: f32, pub above: f32, pub density: f32 }
impl CutAway {
    pub const DEFAULT_ABOVE: f32;
    pub const DEFAULT_DENSITY: f32;
    pub fn new(center: Vec2, radii: Vec2, depth: f32) -> Self;
    pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool;
}
pub struct XRay { pub color: Rgba8, pub density: f32, pub slack: f32 }
impl XRay { pub fn new(color: Rgba8) -> Self; }
impl IsoFrame {
    pub fn cut_near(&mut self, proj: &IsoProjection, center: Vec2, radii: Vec2, depth: f32) -> u32;
    pub fn cut_away(&mut self, proj: &IsoProjection, cut: &CutAway) -> u32;
    pub fn xray(&mut self, proj: &IsoProjection, draws: &[Draw<'_>], xray: &XRay) -> u32;
}
```

**Steps.**
1. `cut_away` (after drawing, before shading): inside the ellipse of canvas pixels, a top texel
   nearer than `depth` and whose world point is higher than `above` (0.1 m by default, so the
   ground in front stays) is cut on the world-fixed Bayer dither at `density` (0.5, a checker):
   it falls through to the under layer, or empties without one. `cut_near` takes the defaults.
2. `xray` (after shading): draws the given primitives into a scratch buffer the frame keeps and
   colours, on the dither, each pixel where the frame's surface is nearer than theirs by more
   than `slack`; their visible pixels and the depth stay.

**Tests.** `layers_tests.rs`: `cut_near_dithers_only_nearer_texels_inside_the_ellipse` (every
changed pixel is a nearer block texel inside the ellipse on the checker, every such texel
changes, the ground never does, the player shows through);
`a_cut_away_follows_its_density_and_needs_no_under_layer` (density 1 cuts more than the checker;
without a layer the cut pixels empty; the setting applies);
`xray_draws_only_occluded_pixels_on_a_checker` (exactly the hidden pixels on the checker, depth
kept, the figure's visible pixels untouched, repeatable with the reused buffer).

**Settings.** `iso.cut_away_density` (`Float(0, 1)`, default 0.5, live: `CutAway::apply_setting`).

**Done when.** As ISO-09.

**Review.** The cut is a pass on the drawn frame, so it works on baked chunks too, through their
under layer; only one layer falls through, so a cut roof over a nearer wall shows the wall.

**Built (review).** As above, in `layers.rs`. Tests as listed. Difference from the ask:
`cut_near` also takes the projection (the dither is fixed to the world), and the cut skips
texels no higher than `above`, since in this view the ground in front of a point is nearer than
it too.

### ISO-12 Pose blend and bone mask

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | ISO-05 | review |

**Goal.** A keyed clip (a reload, a bite) drives part of a figure, such as the arms, while code
drives the rest, such as the legs.

**Read first.** ISO-05 above; `figure.rs`.

**Change.** `figure.rs`.

**API.**

```rust
pub struct BoneMask { /* MAX_BONES bits */ }
impl BoneMask {
    pub const NONE: BoneMask;
    pub const ALL: BoneMask;
    pub fn of(bones: &[u16]) -> Self;
    pub fn insert(&mut self, bone: u16);
    pub fn remove(&mut self, bone: u16);
    pub fn contains(&self, bone: u16) -> bool;
    pub fn union(self, other: BoneMask) -> BoneMask;
    pub fn inverse(self) -> BoneMask;
}
impl Rig { pub fn subtree_mask(&self, bone: u16) -> BoneMask; }
pub fn blend_poses(a: &[Quat], b: &[Quat], weight: f32, mask: &BoneMask, out: &mut Vec<Quat>);
impl FigureClip {
    pub fn sample_over(&self, time_s: f32, weight: f32, mask: &BoneMask, pose: &mut [Quat]);
}
```

**Steps.**
1. `blend_poses`: each masked bone goes from `b` at weight 0 to `a` at 1 by ISO-05's normalised
   lerp, exactly `b` and `a` at the ends (and past them); the other bones keep `b`.
2. `FigureClip::sample_over` blends a clip over a pose in place with no allocation, equal to
   `blend_poses` of `sample` over it; `Rig::subtree_mask` masks a bone and every bone below it.

**Tests.** `figure_tests.rs`: `a_bone_mask_holds_its_bones_and_a_subtree`;
`blend_with_a_mask_takes_masked_bones_from_a_and_the_rest_from_b` (weight 0 and 1 exact to the
bit, clamped past them, between turns between, a short pose is the identity past its end);
`a_clip_drives_the_arms_while_code_drives_the_legs` (`sample_over` equals `blend_poses` of
`sample` to the bit at three weights and four times, the legs keep the code's pose even where
the clip keys them, and posed leg tips match the code's).

**Settings.** None.

**Done when.** As ISO-08.

**Review.** No trigonometry, so the same keys and weights give the same bits everywhere.

**Built (review).** As above, in `figure.rs`; `FigureClip::sample` now shares the per-track
sampling with `sample_over`, unchanged in result. Tests as listed.

### ISO-13 ISO-08 to ISO-11 on the GPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | ISO-08, ISO-09, ISO-10, ISO-11 | todo |

**Scope.** The GPU path matches the CPU per pixel today, but the features of ISO-08 to ISO-11
are CPU only: `gpu_instances` ignores anchors and sways, and `GpuChunkCache` bakes a swaying
draw still and has no under layer, decals or ground. Bring them to the GPU, each checked against
the CPU as ISO-07a to ISO-07e are: anchors in the surface target and a second depth layer (or
depth peel) with the fall-through rule, `reveal_anchors` and the anchor-aware mask; flutter
texels and decals in `GpuChunkCache`; the ground pass with its animated flag; cut-away and x-ray
passes. Tests: per-pixel comparison with the CPU for each on the scenes of ISO-08 to ISO-11,
within ISO-07d's tolerances, skipping without an adapter.

**Spec.** The iso module spec's design ("One reference, two paths") and Implementation status;
ISO-07a to ISO-07e and ISO-08 to ISO-11 above.

## Module rules for implementers

1. The CPU path is the reference: every GPU result is checked against it.
2. No game's art, palettes or scenes in tests; tests generate their scenes.
3. Movement, collision and pathing stay in the top-down crates; this module only projects and
   draws.
