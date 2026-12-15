# Isometric pixel rendering build spec (`euc_iso`)

| | |
|---|---|
| Module spec | [rendering/iso.md](../../modules/rendering/iso.md) |
| Crates | `euc_iso` (L3) |
| Level now | v1 done: the CPU path (ISO-01 to ISO-06, ISO-08 to ISO-12, ISO-14 to ISO-22), the GPU path (ISO-07a to ISO-07e, ISO-13, ISO-23 to ISO-25), the fifth round's features on both (ISO-26 to ISO-42) and the sixth round's (ISO-43 to ISO-46) |
| Next level | v1 in P3c (2D games), Ollie 2026-11-07 |
| Checked against | `main` at `f19fc89` |

## Where the code stands

- **Done:** the CPU reference path, ISO-01 to ISO-06: projection and picking, primitives
  with depth, ramps and dither, shadows, edges and ambient occlusion, bone figures, chunk baking
  and exploration masks. A 2D isometric game in its own repository has a CPU version of most of
  v1; its feedback of 2026-11-07 is the source of these WPs. The engine takes no code or content
  from it: each WP builds from the spec and proves itself with generated scenes.
- **Done:** analytic primitives on the GPU into offscreen targets, matching the CPU
  (ISO-07a).
- **Done:** GPU sprites, the GPU frame shown through the canvas pass, shading passes
  and baking (ISO-07b to ISO-07e).
- **Done:** on the CPU path, from the game's second round of feedback: anchors and a
  fall-through under layer (ISO-08), swaying texels and decals in baked chunks (ISO-09), a
  ground pass (ISO-10), cut-away and x-ray (ISO-11), and pose blending with a bone mask
  (ISO-12).
- **Done:** on the CPU path, from the game's third round of feedback: darkness and
  pools of light (ISO-14), a side paint for upright faces and shadow receivers (ISO-15), shadows
  baked with their chunks (ISO-16), compose over the job pool (ISO-17), surface grain on ramps
  (ISO-18), and a ground layer under the top and under layers (ISO-19).
- **Done:** on the CPU path, from the game's fourth round of feedback: compose that
  walks only a band's own swaying texels and reads only the layers a pixel holds, and moving
  water repainted over the job pool (ISO-20), shade over the job pool (ISO-21), and shading
  baked with the chunks (ISO-22).
- **Done:** on the GPU, the third round's features a frame of one layer shows: side
  paint, the ground pass with animated ground, shadow receivers and keeping passes, ramp grain,
  and darkness with pools of light (ISO-13).
- **Done:** on the GPU, layered frames with anchors, the under and ground layers, the
  fall-through, the anchor-aware mask, cut-away and x-ray (ISO-23).
- **Done:** on the GPU, the chunk cache's layers, baked ground with its water
  repainted, and swaying scenery (ISO-24).
- **Done:** on the GPU, the chunk cache's decals and baked shadows, with shadow marks
  on every layer (ISO-25).
- **Done:** from the fifth round of feedback, dither amount and ramp finishes, a ramp
  recipe, reduced motion, scaled draws, PNG frames, moved draws and diorama paper (ISO-26 to
  ISO-29, ISO-37 to ISO-39).
- **Done:** on the CPU and GPU, the fifth round's shading: a slope-scaled shadow bias,
  shadow tints, a shadow direction of its own and contact marks, gloss and bounce, edges that
  tint and a scene grade (ISO-30 to ISO-33, ISO-35, ISO-40).
- **Done:** on the CPU and GPU, grass tufts and sway that bends and reaches by height
  in a rolling gust (ISO-36).
- **Done:** a follow camera clamped to the map's projected diamond (ISO-34), props by chunk for a
  scenery source that grows (ISO-41), and baked shading that follows the palette, with builders
  for `Sun` and `IsoShading` (ISO-42).
- **Done:** from the sixth round of feedback, a shadow tint of its own for the ground
  (CPU and GPU), a camera clamp with overscan or on the centre only, a frame grade without
  lights (CPU and GPU) and a PNG of any RGBA8 buffer (ISO-43 to ISO-46).
- **Missing:** euc_iso's `png` feature in the pre-merge gate, and one stale sentence in
  `shade_baked`'s doc (ISO-47).

## Work packages

### ISO-01 Crate, projection, picking and camera

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | MATH-09 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch4-ruling-b.md` B5 (sample, passed), with the architect's sign-off (delegated) for the `"euc_iso": 3` row; record `reviews/done-sweep/ISO-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### ISO-02 CPU primitives with depth

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-01, REND-27, KERN-21 | done |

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

Still open:
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-20): run bench_iso_frame_500_prims on the reference machine and record its samples (4 ms target, 12 ms hard limit).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch10-ruling-b.md` B7, with the architect's `layers.ron` and the qa-lead's `euc_iso` baseline sign-offs (delegated), and the reference bench carried to VER-20; record `reviews/done-sweep/ISO-02.md`, on `main` adc5c164 (`ci-logs/done-sweep/main-ci-adc5c164.log`, "ci ok", the commit the records read; later engine changes to its crates are listed in the record). Every dependency is `done`.

### ISO-03 Ramps and dither

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | ISO-02 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch11-ruling-b.md` B9 to B14; record `reviews/done-sweep/ISO-03.md`, on `main` 115ee4c0 (`ci-logs/done-sweep/main-ci-115ee4c0.log`, "ci ok", the commit the records read). Every dependency is `done`.

### ISO-04 Shadows, edges and ambient occlusion

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-03 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch12-ruling-b.md` B9 to B14; record `reviews/done-sweep/ISO-04.md`, on `main` 79325fa8 (`ci-logs/done-sweep/main-ci-79325fa8.log`, "ci ok", the commit the records read). Every dependency is `done`.

### ISO-05 Figures from bones

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-02 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch12-ruling-b.md` B9 to B14; record `reviews/done-sweep/ISO-05.md`, on `main` 79325fa8 (`ci-logs/done-sweep/main-ci-79325fa8.log`, "ci ok", the commit the records read). Every dependency is `done`.

### ISO-06 Chunk baking

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-04 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch13-ruling-c.md` C1, with the architect sign-off (delegated) for the `("euc_iso", "euc_tilemap")` peer row in `engine/layers.ron` (8fdf0569), void if `euc_tilemap` ever depends on a rendering crate, and both module specs now naming the edge; record `reviews/done-sweep/ISO-06.md`, on `main` efaf3d8f (`ci-logs/done-sweep/main-ci-efaf3d8f.log`, "ci ok", no skips; the code was read at efaf3d8f). Every dependency is `done`.

### ISO-07a GPU primitives with analytic depth

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-02 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-A.md`, with #351 (`b5fbbbcf`, built as ISO-07 before the split) retro-reviewed and clear (`reviews/done-sweep/retro-ISO-07a.md`); record `reviews/done-sweep/ISO-07a.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; no later commit touches its crates, per the ruling). Every dependency is `done`.

### ISO-07b Upright sprites on the GPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | ISO-07a | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch36-ruling-b.md` B2, #353 (`6882a29c`) read on main, with the qa-lead's `euc_iso` baseline sign-off (delegated) for `bench_iso_gpu_frame_500_prims`; record `reviews/done-sweep/ISO-07b.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Every dependency is `done`.

### ISO-07c GPU frames in the canvas pass

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-07a, REND-27 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch31-ruling.md` row 15; record `reviews/done-sweep/ISO-07c.md`, on the full ci at edf7aee2 (`ci-logs/done-sweep/pr-ci-86239dec.log`, run at the #824 head with main edf7aee2's tree, one full `xtask ci`, all passed, 0 skips), the targeted reruns at ce3685c5 (`ci-logs/done-sweep/extra-b31-ruler.log`) and main's own full ci with Miri after KERN-34, which the PR cites (condition 2 as amended). Every dependency is `done`.

### ISO-07d Shading, shadows, edges and AO on the GPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-07c, ISO-04 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch32-ruling.md` row 14; record `reviews/done-sweep/ISO-07d.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to aa2a6d64 except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at aa2a6d64 in `ci-logs/done-sweep/extra-b32.log` and `ci-logs/done-sweep/extra-b32-ruler.log` (the standing rule, condition 2). Every dependency is `done`.

### ISO-07e Baked chunks and the frame budget on the GPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-07d, ISO-06 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch36-ruling-b.md` B3, #353 (`68831409`) read on main; the GPU frame bench carried to VER-20; record `reviews/done-sweep/ISO-07e.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe); the bench run at 370b9143, `ci-logs/sweep2/extra-b34.log` L1041, no `euc_iso` change since but #916's doc fix. Every dependency is `done`.

### ISO-08 Anchors and the fall-through layer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-06 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch14-ruling-c.md` C2 (sample, passed); record `reviews/done-sweep/ISO-08.md`, on `main` 9a64816a (`ci-logs/done-sweep/main-ci-9a64816a.log`, "ci ok", no skips; the code was read at 9a64816a, and main to 54e23d2a changed docs only). Every dependency is `done`.

### ISO-09 Flutter and decals in baked chunks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-08 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch15-ruling-c.md` C6; record `reviews/done-sweep/ISO-09.md`, on `main` cd2c9ecc (`ci-logs/done-sweep/main-ci-cd2c9ecc.log`, "ci ok", no skips; the code was read at cd2c9ecc). Every dependency is `done`.

### ISO-10 Ground pass

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | ISO-06, ISO-03 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch14-ruling-c.md` C4; record `reviews/done-sweep/ISO-10.md`, on `main` 9a64816a (`ci-logs/done-sweep/main-ci-9a64816a.log`, "ci ok", no skips; the code was read at 9a64816a, and main to 54e23d2a changed docs only). Every dependency is `done`.

### ISO-11 Cut-away and x-ray

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | ISO-08 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch15-ruling-c.md` C7; record `reviews/done-sweep/ISO-11.md`, on `main` cd2c9ecc (`ci-logs/done-sweep/main-ci-cd2c9ecc.log`, "ci ok", no skips; the code was read at cd2c9ecc). Every dependency is `done`.

### ISO-12 Pose blend and bone mask

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | ISO-05 | done |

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

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-b.md` B5 and the commands outside ci in `ci-logs/done-sweep/extra-b21.log` (exit 0, clean); record `reviews/done-sweep/ISO-12.md`, on `main` bb187e10 (`ci-logs/done-sweep/main-ci-bb187e10.log`, "ci ok", no skips; the code was read at bb187e10; main d6ce5c29 adds only #570 (`xtask`) and #571 (`euc_package`, tested with its dependents in `ci-logs/pkg20-targeted-c9a08ca.log`)). Every dependency is `done`.

### ISO-13 Side paint, ground, shadow receivers, grain and lights on the GPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | ISO-10, ISO-14, ISO-15, ISO-18 | done |

**Goal.** A game on the GPU path gets the per-pixel features of the third round that need no
second layer: gabled roofs with wall-coloured ends, a ground pass with moving water, rough
casters that shadow only the ground and add to marks already made, grained ramps, and night with
pools of light. Each matches the CPU reference per pixel within ISO-07d's tolerances, and a
frame that uses none of them draws exactly what it drew before.

The outline asked for all of ISO-08 to ISO-11 and ISO-14 to ISO-19. That is more than one
package, so this one takes the paths a GPU frame of one layer can show, in order of what a game
on the GPU path gets from each, and files the rest: anchors, the under and ground layers, the
fall-through, the anchor-aware mask, cut-away and x-ray as ISO-23, and flutter, decals, baked
ground and baked shadows in `GpuChunkCache` as ISO-24.

**Read first.** The module spec's design ("One reference, two paths"); ISO-07a to ISO-07e,
ISO-10, ISO-14, ISO-15 and ISO-18 above; `gpu/mod.rs`, `gpu/instances.rs`, `gpu/iso.wgsl`,
`gpu/passes.rs`, `gpu/passes.wgsl`; on the CPU `frame.rs` (`hit`'s side paint), `ground.rs`,
`passes.rs` (`SunView`, `mark_shadows`), `shade.rs` (`Grain`, `ShadeAt::shade`), `light.rs`;
`euc_math::Noise::value2` and `mix64`. For context only: REND-23 (the canvas's passes move to
`InsertionPoint::Overlay`) and REND-29 (2D tick interpolation in `canvas::interp`) change nothing
here: the iso frame still reaches the canvas through ISO-07c's painted texture, and a game
interpolates what it draws before it builds its `Draw`s.

**Change.** `euc_iso` only: `gpu/instances.rs` and `gpu/iso.wgsl` (the side paint, the flags
word), `gpu/mod.rs` (`IsoGpuFrame` keeps its depth range; the ground pass), new `gpu/ground.rs`
and `gpu/ground.wgsl`, `gpu/passes.rs` and `gpu/passes.wgsl` (receivers, grain, lights),
`passes.rs` (the casters' corners shared with the GPU), new tests `gpu/round3_tests.rs`. No other
crate, no setting, no new dependency.

**API.**

```rust
pub const INSTANCE_BYTES: usize = 160;               // was 144: the side paint's code and colour
impl IsoInstance { pub side: [u32; 4] }             // code, RGBA8, 1 when the draw has one, 0
// The surface target's fourth word is now 1 | Texel::flags << 8 (was 1); empty stays 0.

pub struct GroundPaints { /* width × height: depth bits, RGBA8, code | flags << 16, drawn */ }
impl GroundPaints {
    pub fn new(proj: &IsoProjection, width: u32, height: u32, ground_height: f32,
        color: impl FnMut(GroundSample) -> Option<GroundPaint>) -> Self;
    pub fn width(&self) -> u32;
    pub fn height(&self) -> u32;
    pub fn animated(&self) -> u32;
    pub fn repaint(&mut self, color: impl FnMut(GroundSample) -> Option<Paint>) -> u32;
}
impl IsoGpu {
    pub fn draw_over_ground(&self, frame: &mut IsoGpuFrame, proj: &IsoProjection,
        ground: &GroundPaints, draws: &[Draw<'_>]) -> Result<IsoGpuReport, RhiError>;
    pub fn repaint_animated(&self, frame: &mut IsoGpuFrame, ground: &GroundPaints)
        -> Result<(), RhiError>;
}
impl IsoGpuPasses {
    pub fn shadows_with(&self, gpu: &IsoGpu, frame: &IsoGpuFrame, light: &mut IsoGpuLight,
        proj: &IsoProjection, sun: &Sun, casters: &[Draw<'_>], pass: &ShadowPass)
        -> Result<Option<IsoGpuSunView>, RhiError>;
    pub fn light(&self, frame: &mut IsoGpuFrame, proj: &IsoProjection, lights: &IsoLights)
        -> Result<(), RhiError>;  // named light_pass: `light` already makes the light target
}
// IsoGpuPasses::shade reads each ramp's Grain from the palette, as IsoFrame::shade does.
```

**Steps.**
1. Side paint (ISO-15 step 1). The instance carries the side paint's code and colour; the
   fragment takes them where the unit normal's `z` is under 1e-3, as `hit` does. Sprites,
   spheres and capsules never have one. The instance grows by one `Uint32x4` attribute.
2. Flags. The surface target's fourth word keeps 1 in bit 0, so every pass's "drawn" test is
   unchanged, and the texel's flags above it; `read_texels` returns them.
3. Ground (ISO-10). `GroundPaints::new` asks the game's function once a pixel, as
   `IsoFrame::draw_ground` does, and keeps the plane's depth, colour, paint code and flags
   (`GROUND`, and `ANIMATED` when asked) and the sample it asked with. `draw_over_ground` clears
   the frame, draws the ground as a full-screen pass that writes those values with that depth,
   then the draws over it with one depth range over both, so it equals `draw_ground` then `draw`
   on the CPU (on a depth tie the ground, drawn first, wins). The frame keeps the depth range it
   was drawn with. `GroundPaints::repaint` asks the function again at the animated pixels;
   `repaint_animated` redraws those pixels' colour and paint where the frame's depth still
   equals the ground's (an equal depth test, no write), so water under a primitive stays hidden.
4. Shadow receivers (ISO-15 step 3). `shadows_with` frames the sun's view on the casters'
   bounds as the CPU's `SunView` does (the corner list is shared), draws them from the sun, and
   marks the light target: a receiver gets the sun test, or with `keep` only adds a mark; a
   texel that does not receive is cleared, or with `keep` left. Receivers are all, the ground
   flag, or a list of paint codes in a storage buffer. The GPU frame has one layer, so only it
   is marked.
5. Grain (ISO-18). Each ramp's record in the palette buffer gains its grain: cell, strength
   and the noise key. `fs_shade` rebuilds the world point and builds `along` and `up` as
   `Grain::offset` does, hashes the lattice with `mix64` on pairs of `u32`s (WGSL has no `u64`),
   blends with the quintic fade, and adds `strength × noise / (steps − 1)` to the light. The hash
   is exact; the blend is float, so a value on a step's edge may round the other way.
6. Lights (ISO-14). `light_pass` returns at once in daylight. Otherwise it copies the colour
   target aside and a full-screen pass multiplies each drawn pixel's colour by the brightest of
   the ambient and every light at its strength, per channel, with the bands on the world-fixed
   Bayer threshold, rounding as the CPU does. The lights are a storage buffer.
7. Storage buffers per stage stay at one: the shade pass reads the palette, the shadow pass the
   receiver codes, the light pass the lights. D3D12's limit is 16.

**Tests.** `gpu/round3_tests.rs`, each skipping with a message when there is no adapter:
`side_paint_matches_the_cpu_on_roofs_boxes_and_cylinders` (at most 0.2% of pixels differ,
depth within 1 mm, flags equal); `a_frame_without_the_new_features_is_unchanged` (no side paint:
the instances' first 144 bytes as before, the texels as ISO-07a's);
`ground_under_primitives_matches_draw_ground_then_draw` (colours, depth, paint and flags);
`animated_ground_repaints_like_the_cpu_and_stays_hidden_under_primitives`;
`shadow_receivers_match_the_cpu_for_all_ground_and_paints` (the marks within ISO-07d's 0.5%);
`a_keeping_shadow_pass_adds_to_the_marks_already_there`;
`grained_ramps_shade_like_the_cpu` (0.5% of pixels; the hash checked exactly against `mix64`
through `Noise::value2` at lattice points); `lights_match_the_cpu_with_and_without_bands`
(daylight changes nothing; channels within 1 where both agree on the band).

**Settings.** None.

**Done when.** `cargo test -p euc_iso` passes here on lavapipe with the GPU tests run, every
earlier GPU parity test unchanged; `cargo clippy -p euc_iso --all-targets -- -D warnings`;
`cargo run -p xtask -- ci`.

**Review.** The instance layout changed (144 to 160 bytes) and the iso pipeline's PSO with it;
`passes.wgsl` gained entry points and the shade pass's ramp record grew, so the shade PSO
changed too. No material or renderer shader changed. The ground pass costs what the CPU's
callback costs, once a pixel: it is for a game that colours its ground in code; ground from an
image sampled on the GPU is a follow-up.

**Built (review).** As above, in `euc_iso` only: `gpu/instances.rs`, `gpu/iso.wgsl` and
`gpu/mod.rs` (the side paint as a tenth vertex attribute, the flags word, `read_texels` returning
the flags, `IsoGpuFrame::depth_range`), new `gpu/ground.rs` and `gpu/ground.wgsl`
(`GroundPaints`, `IsoGpu::draw_over_ground`, `IsoGpu::repaint_animated`, `GROUND_SHADER`),
`gpu/passes.rs` and `gpu/passes.wgsl` (`IsoGpuPasses::shadows_with`, `IsoGpuPasses::light_pass`,
the grain in `fs_shade`), `passes.rs` (`caster_projection`, the casters' framing shared by the
CPU's `SunView` and the GPU), `shade.rs` (`Grain::noise_key`, crate-private). Tests as listed, in
`gpu/round3_tests.rs`, plus `gpu_grain_key_is_the_noise_key` (no adapter needed). No other crate,
no setting, no dependency; `layers.ron` untouched.

Measured on lavapipe (llvmpipe, Mesa 25.2): side paint, 1 pixel of 15,360 differs (a horizontal
normal on a sphere's outline, as both sides' rule allows), depth within 2.4e-6 m; ground at two
heights and three repaint steps, no pixel differs; shadow receivers (all, ground, a paint) and
the keeping and replacing passes, no mark differs; grain at three yaws, no colour differs; lights
in daylight, at night and in three bands, no channel differs. Every earlier GPU test is unchanged
(30 GPU tests pass here).

Choices, and why:
- **The game's ground colour stays on the CPU.** `draw_ground` takes a Rust closure, which a
  shader cannot run; `GroundPaints` asks it once a pixel and keeps the plane's depth beside the
  answer, so the GPU writes the CPU's bits and the ground matches exactly. A GPU-sampled
  `GroundImage` would save the callback's cost; it is left for when a game asks (Still open).
- **Repaint by an equal depth test.** The GPU frame cannot tell the CPU which pixels show
  ground without a readback, so `repaint_animated` redraws every animated pixel of the
  `GroundPaints` with an Equal depth test and no write: only where the ground is still on top
  does it land, which is the CPU's rule for the top layer. The frame keeps the depth range it was
  drawn with for this.
- **Keeping marks without reading them.** The shadow pass writes the mark through the light
  target's red mask and discards where a keeping pass leaves a texel alone, so it never reads
  the target it writes.
- **The lights pass reads a copy of the colour.** A blend cannot multiply by more than 1, and
  lights may be brighter than white, so the pass copies the colour aside and writes the product,
  rounded as the CPU rounds.
- **64-bit hashing on 32-bit words.** The grain's lattice hash is `mix64` on pairs of `u32`s, so
  every GPU hashes the same lattice the CPU does; `gpu_grain_key_is_the_noise_key` pins the key
  against `Noise::value2` at lattice points.
- **Storage buffers.** One per pipeline (the palette, the receiver codes, the lights), far under
  D3D12's 16 per stage.

Provisional on: ISO-07a to ISO-07e (done), whose GPU frame, passes and tolerances these extend.

Still open:
- `IsoFrame::shade_with`'s per-call offset is a Rust closure and stays CPU only; a GPU frame
  takes only the ramps' own grain.
- `light_rgba` (a picture without depth) has no GPU pass.
- Ground from a `GroundImage` sampled on the GPU, so the callback's cost (once a pixel, about
  130k calls at 480 × 270) is not paid each `GroundPaints::new`.
- The layers, the fall-through, cut-away and x-ray (ISO-23) and the chunk cache's options
  (ISO-24).

Person check:
- **PSOs changed.** The iso pipeline's vertex layout (144 to 160 bytes an instance, a tenth
  attribute) and the shade pass's ramp record (17 to 23 words) changed, so `iso.gpu.prims` and
  `iso.gpu.shade` are new PSOs; `iso.gpu.shadow_with`, `iso.gpu.lights`, `iso.gpu.ground` and
  `iso.gpu.ground.repaint` are added. No material, no renderer shader and no material hash
  changed.
- The surface target's fourth word now carries the texel's flags above bit 0. A reader outside
  this crate that tested it for exactly 1 would see drawn ground as something else; none does in
  this repository.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-A.md`, with #356 and #696 retro-reviewed and clear (`reviews/done-sweep/retro-ISO-13.md`); record `reviews/done-sweep/ISO-13.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; no later commit touches its crates, per the ruling). Every dependency is `done`.

## From the third round of feedback (ISO-14 to ISO-19)

A 2D isometric game moved its map onto `IsoFrame` and `ChunkCache` behind a flag and measured
the frame at 9 to 15 ms against its own renderer's 3 to 7 ms at 480 × 270, most of it in the sun
shadows (2.5 to 6.7 ms) and in `compose` on one thread (2.4 to 4 ms). These WPs answer the six
items that keep it on its old renderer. Each is CPU only and off by default, so frames that do
not use them are unchanged, byte for byte; ISO-13 brings them to the GPU.

### ISO-14 Darkness and pools of light

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | ISO-03 | done |

**Goal.** Dusk and night over a run: the picture dims and cools, with soft pools of light round
the player and each flare, given in world metres so the projection squashes them for free.

**Read first.** ISO-03 above; `shade.rs` (`bayer_threshold`); KERN-22 `parallel_rows`.

**Change.** `light.rs` (new).

**API.**

```rust
pub struct PointLight { pub position: Vec3, pub radius: f32, pub inner: f32, pub color: [f32; 3] }
impl PointLight {
    pub fn new(position: Vec3, radius: f32) -> Self;
    pub fn with_color(self, color: [f32; 3]) -> Self;
    pub fn with_inner(self, inner: f32) -> Self;
    pub fn strength(&self, p: Vec3) -> f32;
}
pub struct IsoLights { pub ambient: [f32; 3], pub lights: Vec<PointLight>, pub bands: u8 }
impl IsoLights {
    pub fn new(ambient: [f32; 3]) -> Self;
    pub fn with_bands(self, bands: u8) -> Self;
    pub fn add(&mut self, light: PointLight);
    pub fn is_daylight(&self) -> bool;
    pub fn at(&self, p: Vec3, threshold: Option<f32>) -> [f32; 3];
}
impl IsoFrame {
    pub fn light(&mut self, proj: &IsoProjection, lights: &IsoLights);
    pub fn light_parallel(&mut self, jobs: &JobSystem, proj: &IsoProjection, lights: &IsoLights);
}
pub fn light_rgba(rgba: &mut [u8], width: u32, proj: &IsoProjection, height: f32, lights: &IsoLights);
```

**Steps.**
1. A light is full strength inside `inner × radius` metres and fades by a smoothstep to nothing
   at `radius`, measured in 3D from each texel's world point, so a pool lies on the ground and
   climbs the walls beside it.
2. Each pixel takes, per channel, the brightest of the ambient and every light at its
   strength, and its colour is multiplied by that. `bands` cuts the falloff into steps dithered
   on the world-fixed Bayer matrix.
3. `light` runs last, after shading, edges and the mask; `light_parallel` splits rows over the
   job pool; `light_rgba` lights a picture without depth (the game's own figures) by the plane at
   a height.

**Tests.** `light_tests.rs`: `daylight_changes_nothing`;
`a_pool_lights_round_its_light_and_the_rest_darkens_to_the_ambient`;
`the_brightest_light_wins_per_channel`; `bands_cut_a_pool_into_steps_dithered_at_their_edges`;
`parallel_lighting_equals_lighting_on_one_thread`;
`a_picture_without_depth_is_lit_by_the_plane_under_it`.

**Settings.** None.

**Done when.** `cargo test -p euc_iso`; `cargo clippy -p euc_iso --all-targets -- -D warnings`;
`cargo run -p xtask -- ci`.

**Review.** Lighting is cosmetic; one multiply a pixel, so it costs what one pass over the frame
costs (the game measured 1.5 ms for its own on one thread).

**Built (review).** As above, in `light.rs`. Tests as listed. The canvas's own 2D lights stay
as they were; these are for an iso frame.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch12-ruling-b.md` B9 to B14; its clippy run is `ci-logs/done-sweep/extra-b12.log`:22 to :25; record `reviews/done-sweep/ISO-14.md`, on `main` 79325fa8 (`ci-logs/done-sweep/main-ci-79325fa8.log`, "ci ok", the commit the records read). Every dependency is `done`.

### ISO-15 Side paint and shadow receivers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | ISO-04, ISO-10 | done |

**Goal.** A gabled roof's ends in the wall's colour without an extra primitive, and shadows
from rough stand-in casters that fall only where they should (the ground), not on the props'
own faces; and a shadow pass that adds to marks already made, framed on its casters, so a few
moving casters cost little.

**Read first.** ISO-04 and ISO-10 above; `frame.rs`, `passes.rs`, `ground.rs`.

**Change.** `frame.rs` (`Draw::side`, `Texel::GROUND`), `ground.rs` (sets the flag), `passes.rs`
(`ShadowReceivers`, `ShadowPass`, `shadows_with`).

**API.**

```rust
impl<'a> Draw<'a> { pub const fn with_side_paint(self, side: Paint) -> Self; } // field `side`
impl Texel { pub const GROUND: u8; pub fn is_ground(&self) -> bool; }
pub enum ShadowReceivers { All, Ground, Paints(Vec<u16>) }
impl ShadowReceivers { pub fn receives(&self, texel: &Texel) -> bool; }
pub struct ShadowPass { pub receivers: ShadowReceivers, pub keep: bool }
impl ShadowPass { pub fn new(receivers: ShadowReceivers) -> Self; pub fn keeping(self) -> Self; }
impl IsoFrame {
    pub fn shadows_with(&mut self, proj: &IsoProjection, sun: &Sun, casters: &[Draw<'_>],
        pass: &ShadowPass) -> u32;
}
```

**Steps.**
1. A texel whose surface normal is horizontal (a box's walls, a roof's gable ends, a cylinder's
   side) takes the draw's side paint when it has one. Spheres, capsules and sprites ignore it.
2. The ground pass flags its texels `Texel::GROUND`.
3. `shadows_with` frames the sun's view on the casters' bounds rather than the frame's, marks
   only the receivers in every layer the frame keeps, and either replaces marks (clearing
   non-receivers) or keeps them and adds. `shadows` is unchanged.

**Tests.** `round3_tests.rs`: `side_paint_colours_upright_faces_only`;
`shadow_receivers_keep_to_the_ground_or_to_paints`;
`a_keeping_pass_adds_to_the_marks_already_there`;
`shadows_framed_on_the_casters_match_the_whole_frame_pass` (only shadow-edge texels differ).

**Settings.** None.

**Done when.** As ISO-14.

**Review.** Flat paints share one code, so `Paints` tells ramps apart, not flat colours; the
ground flag is set by the ground pass only, so a ground made of boxes needs `Paints`.

**Built (review).** As above. Tests as listed. Every earlier golden passes unchanged.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch15-ruling-c.md` C2 (sample, passed), with its Review caveat added to the module spec; record `reviews/done-sweep/ISO-15.md`, on `main` cd2c9ecc (`ci-logs/done-sweep/main-ci-cd2c9ecc.log`, "ci ok", no skips; the code was read at cd2c9ecc). Every dependency is `done`.

### ISO-16 Baked shadows of static scenery

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-15, ISO-06 | done |

**Goal.** Shadows of static props baked with each chunk, so only moving casters are drawn from
the sun each frame.

**Read first.** ISO-06, ISO-15 above; `bake.rs`, `passes.rs`.

**Change.** `bake.rs`.

**API.**

```rust
impl ChunkCache {
    pub fn with_baked_shadows(self, sun: Sun, receivers: ShadowReceivers) -> Self;
    pub fn baked_shadows(&self) -> Option<(&Sun, &ShadowReceivers)>;
    pub fn shadow_reach(&self) -> u32;
}
```

**Steps.**
1. `shadow_reach` is how many chunks a shadow of `max_height` reaches along the sun:
   `ceil(max_height × horizontal / vertical / chunk_size)`.
2. A chunk bakes its own primitives and, as casters only, those of every chunk within reach
   (the scenery callback is asked for them), and marks the shadows on its receivers in every
   layer and on its swaying texels.
3. `invalidate` drops the chunks within reach too, since their shadows may include the changed
   chunk's casters.
4. Each frame the game composes and runs `shadows_with(.., ShadowPass::new(r).keeping())` over
   its moving casters only.

**Tests.** `round3_tests.rs`: `the_shadow_reach_follows_the_sun_and_the_tallest_scenery`;
`baked_shadows_match_a_live_pass_and_reach_across_chunks` (colours equal, marks differ only on
shadow edges, a post's shadow falls into the next chunk);
`a_moving_caster_adds_its_shadow_to_the_baked_ones`;
`invalidating_a_chunk_drops_the_chunks_its_shadow_reaches`.

**Settings.** None.

**Done when.** As ISO-14.

**Review.** A baked shadow falls only on baked texels: a figure standing in a house's shadow is
not shaded by it unless the frame's pass lists the house too. The sun is fixed per cache; a new
sun needs a new cache.

**Built (review).** As above. Tests as listed.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch17-ruling-b.md` B6 (sample, passed), its "As ISO-14" clippy run at e8dd633d in `ci-logs/done-sweep/extra-b17.log`:2 to :3; record `reviews/done-sweep/ISO-16.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the code was read at e8dd633d). Every dependency is `done`.

### ISO-17 Compose over the job pool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | ISO-06, KERN-22 | done |

**Goal.** `compose` split by row bands over the job pool, as `draw_parallel` is.

**Read first.** ISO-06 above; `bake.rs`; KERN-22 `parallel_rows`.

**Change.** `bake.rs`.

**API.**

```rust
impl ChunkCache {
    pub fn compose_parallel(&mut self, jobs: &JobSystem, frame: &mut IsoFrame, proj: &IsoProjection);
}
```

**Steps.** One row-band routine composes every chunk in key order (rasters, then that chunk's
swaying texels) into a band's rows of each layer; `compose` runs it over the whole frame and
`compose_parallel` over bands of `BAND_ROWS` with `parallel_rows`.

**Tests.** `round3_tests.rs`: `parallel_compose_equals_compose_in_every_layer_and_mode` (top,
under and ground layers with flutter texels and baked shadows, in all four kernel modes).

**Settings.** None.

**Done when.** As ISO-14.

**Review.** The same texels in every mode; `compose` is the same routine, so its earlier tests
cover it.

**Built (review).** As above. Tests as listed.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch14-ruling-c.md` C6; record `reviews/done-sweep/ISO-17.md`, on `main` 9a64816a (`ci-logs/done-sweep/main-ci-9a64816a.log`, "ci ok", no skips; the code was read at 9a64816a, and main to 54e23d2a changed docs only). Every dependency is `done`.

### ISO-18 Surface grain on ramp paint

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | ISO-03 | done |

**Goal.** Planks along a wall, tile courses on a roof and bark from noise in the ramp-step choice,
so ramp-painted surfaces do not read as an even checker.

**Read first.** ISO-03 above; `shade.rs`; `euc_math::Noise`.

**Change.** `shade.rs`.

**API.**

```rust
pub struct Grain { pub cell: Vec2, pub strength: f32, pub seed: u64 }
impl Grain {
    pub fn new(cell: Vec2, strength: f32) -> Self;
    pub fn with_seed(self, seed: u64) -> Self;
    pub fn offset(&self, p: Vec3, normal: Vec3) -> f32;
}
impl Ramp { pub fn with_grain(self, grain: Grain) -> Self; pub fn grain(&self) -> Option<&Grain>; }
pub type StepOffset<'a> = &'a (dyn Fn(u16, Vec3, Vec3) -> f32 + Sync);
impl IsoFrame {
    pub fn shade_with(&mut self, proj: &IsoProjection, palette: &Palette, sun: &Sun,
        shading: &IsoShading, offset: StepOffset<'_>);
}
```

**Steps.**
1. The grain's value noise lies on the surface: along the face (the horizontal direction across
   an upright or sloped face, world `x` on a flat one) by `cell.x` metres a cell, and up it by
   `cell.y`, so it follows a wall at any yaw. It moves the step by up to `strength` steps.
2. `shade` adds a ramp's grain to the light level, in steps; `shade_with` adds the game's own
   offset from a callback too.

**Tests.** `round3_tests.rs`: `grain_lies_along_the_surface_at_any_yaw`;
`a_grained_ramp_varies_its_steps_and_stays_fixed_to_the_world`.

**Settings.** None.

**Done when.** As ISO-14.

**Review.** `Ramp` and `Palette` lose `Eq` (the grain holds floats); nothing in the workspace
used it. A ramp without grain shades as before, bit for bit.

**Built (review).** As above. Tests as listed.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch12-ruling-b.md` B8 (sample, passed); record `reviews/done-sweep/ISO-18.md`, on `main` 79325fa8 (`ci-logs/done-sweep/main-ci-79325fa8.log`, "ci ok", the commit the records read). Every dependency is `done`.

### ISO-19 A ground layer under the two

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | ISO-08, ISO-10 | done |

**Goal.** Where an unseen tree stands in front of an unseen house, the pixel still falls through
to ground, not fog.

**Read first.** ISO-08, ISO-10, ISO-11 above; `frame.rs`, `ground.rs`, `layers.rs`, `bake.rs`.

**Change.** `frame.rs`, `ground.rs`, `layers.rs`, `bake.rs`.

**API.**

```rust
impl IsoFrame {
    pub fn with_ground_layer(self) -> Self;
    pub fn has_ground_layer(&self) -> bool;
    pub fn ground(&self) -> Option<&[Texel]>;
}
impl ChunkCache { pub fn with_ground_layer(self) -> Self; pub fn has_ground_layer(&self) -> bool; }
```

**Steps.**
1. A frame with a ground layer keeps each ground-pass texel there as well as in the top and
   under layers; only `draw_ground` writes it, and `repaint_animated` recolours it.
2. `reveal_anchors`: an unseen top texel whose under texel is empty or anchored and unseen too
   falls to the ground layer's texel. `cut_away`: a cut pixel with an empty under texel takes
   the ground layer's.
3. `ChunkCache::with_ground_layer` bakes and composes the layer.

**Tests.** `round3_tests.rs`: `a_ground_layer_keeps_the_ground_under_everything`;
`an_unseen_tree_before_an_unseen_shed_falls_through_to_ground`;
`a_cut_away_falls_to_ground_where_the_under_layer_is_empty`;
`a_baked_ground_layer_equals_a_live_one_and_water_repaints_in_it`.

**Settings.** None.

**Done when.** As ISO-14.

**Review.** A third layer of 28-byte texels, counted in the cache's bytes; frames without it are
unchanged.

**Built (review).** As above. Tests as listed.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch15-ruling-c.md` C5; record `reviews/done-sweep/ISO-19.md`, on `main` cd2c9ecc (`ci-logs/done-sweep/main-ci-cd2c9ecc.log`, "ci ok", no skips; the code was read at cd2c9ecc). Every dependency is `done`.

## From the fourth round of feedback (ISO-20 to ISO-22)

The game made `euc_iso` its default renderer and measured the map's passes at 5.7 to 13.6 ms at
480 × 270, against 2.5 to 5.8 ms for its own renderer, with `compose_parallel` no faster than
`compose` and `shade` at 1 to 3 ms after grain. Built against a local copy of the game's
`--iso` path, the cause of the first was that every band walked every chunk's swaying texels
(leaves are most of them), and the cause of the rest that a still sun's answer was worked out
again for every texel every frame. These WPs answer items 39 to 41. They are CPU performance
work; the GPU path shades on the GPU and needs none of them. Frames that do not call the new
functions are unchanged, byte for byte.

### ISO-20 Compose and repaint by band

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | ISO-17, ISO-19 | done |

**Goal.** `compose_parallel` faster than `compose` on a frame of leaves and a ground layer, and
moving water recoloured over the job pool.

**Read first.** ISO-09, ISO-10, ISO-17, ISO-19 above; `bake.rs`, `ground.rs`.

**Change.** `bake.rs`, `ground.rs`.

**API.**

```rust
impl IsoFrame {
    pub fn repaint_animated_parallel(
        &mut self,
        jobs: &JobSystem,
        proj: &IsoProjection,
        color: impl Fn(GroundSample) -> Option<Paint> + Sync,
    ) -> u32;
}
```

**Steps.**
1. A chunk's swaying texels are kept in row order, and a band composes only those on its rows
   (found by a search) instead of walking them all.
2. Each band empties its own rows, so `compose_parallel` no longer clears the frame on one
   thread first.
3. A chunk keeps a byte a pixel saying which layers hold a texel there, and whether its ground
   texel is its top texel. A compose reads only those layers, and the ground texel that is the
   top texel once. The ground layer is unchanged: where a neighbour's scenery covers the ground
   in the frame, the ground layer still holds it.
4. `repaint_animated` asks `color` once a pixel where its layers hold the same ground texel
   (the same depth gives the same sample); `repaint_animated_parallel` runs it by bands of
   `BAND_ROWS` over the pool.

**Tests.** `round4_tests.rs`:
`a_banded_compose_equals_compose_with_many_sways_in_every_layer_and_mode` (four sways a chunk,
decals, baked shadows, every layer set, flutter steps 0, 1, 2 and 7, four kernel modes, and a
used frame composed again); `the_ground_layer_is_whole_where_a_neighbours_scenery_covers_it`;
`parallel_repaint_equals_repaint_and_asks_once_a_pixel`. The ISO-06 to ISO-19 compose tests
pass unchanged.

**Settings.** None.

**Done when.** As ISO-14.

**Review.** On the game's scenes (a local build of its `--iso` path against this branch, 4-core
container, 2 pool workers, averaged over 60 frames), compose with the water repaint after it
fell from 5.9 to 12.2 ms to 1.5 to 2.5 ms, of which `compose_parallel` is 1.2 to 1.9 ms.

**Built (review).** As above. Tests as listed.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-b.md` B5 and B6 and the commands outside ci in `ci-logs/done-sweep/extra-b21.log` (exit 0, clean); record `reviews/done-sweep/ISO-20.md`, on `main` bb187e10 (`ci-logs/done-sweep/main-ci-bb187e10.log`, "ci ok", no skips; the code was read at bb187e10; main d6ce5c29 adds only #570 (`xtask`) and #571 (`euc_package`, tested with its dependents in `ci-logs/pkg20-targeted-c9a08ca.log`)). Every dependency is `done`.

### ISO-21 Shade over the job pool

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | ISO-18, KERN-22 | done |

**Goal.** `shade` by row bands over the job pool, as `light_parallel` is.

**Read first.** ISO-03, ISO-18 above; `shade.rs`.

**Change.** `shade.rs`.

**API.**

```rust
impl IsoFrame {
    pub fn shade_parallel(&mut self, jobs: &JobSystem, proj: &IsoProjection, palette: &Palette, sun: &Sun, shading: &IsoShading);
    pub fn shade_with_parallel(&mut self, jobs: &JobSystem, proj: &IsoProjection, palette: &Palette, sun: &Sun, shading: &IsoShading, offset: StepOffset<'_>);
}
```

**Steps.** One row routine shades a texel from its ramp, normal, shadow mark, occlusion, grain
and Bayer threshold; `shade` runs it over the frame and `shade_parallel` over bands of
`BAND_ROWS`.

**Tests.** `round4_tests.rs`: `parallel_shade_equals_shade_in_every_mode` (with and without a
step offset, four kernel modes).

**Settings.** None.

**Done when.** As ISO-14.

**Built (review).** As above. Tests as listed.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch13-ruling-c.md` C6; its clippy run is `ci-logs/done-sweep/extra-b12.log`:22 to :25, and `euc_iso` has not changed since; record `reviews/done-sweep/ISO-21.md`, on `main` efaf3d8f (`ci-logs/done-sweep/main-ci-efaf3d8f.log`, "ci ok", no skips; the code was read at efaf3d8f). Every dependency is `done`.

### ISO-22 Shading baked with the chunks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-16, ISO-18, ISO-21 | done |

**Goal.** With a still sun, a baked chunk is shaded once, so a frame's `shade` only shades what
was drawn over the composed chunks.

**Read first.** ISO-06, ISO-16, ISO-18, ISO-21 above; `bake.rs`, `shade.rs`, `passes.rs`.

**Change.** `frame.rs`, `shade.rs`, `bake.rs`, `passes.rs`.

**API.**

```rust
impl Texel {
    pub const SHADED: u8;
    pub fn is_shaded(&self) -> bool;
}
impl ChunkCache {
    pub fn shade_baked(&mut self, palette: &Palette, sun: &Sun, shading: &IsoShading) -> u32;
    pub fn shade_baked_parallel(&mut self, jobs: &JobSystem, palette: &Palette, sun: &Sun, shading: &IsoShading) -> u32;
    pub fn unshade_baked(&mut self);
}
```

**Steps.**
1. `shade_baked` shades every ramp texel of each chunk not yet shaded with this sun and these
   settings, in all layers and its swaying texels, at the raster's own pixels (the same world
   points and Bayer thresholds the composed frame gives them), and flags them
   `Texel::SHADED`. It is called after `update`, since the palette may grow while chunks bake;
   a texel whose ramp the palette lacks is left for the frame.
2. `shade` and `shade_parallel` skip `SHADED` texels.
3. A pass that changes what shading reads clears the flag where it changes it: the shadow
   passes (so a mover's shadow on baked scenery is shaded) and ambient occlusion. Decals clear
   it (they are flat).
4. A new sun or setting shades every chunk again on the next call; `unshade_baked` does so after
   a ramp changes.

**Tests.** `round4_tests.rs`: `baked_shading_equals_shading_the_composed_frame` (under and
ground layers, baked shadows, grain, a decal, a dynamic draw over it; the under and ground
layers come shaded); `a_shadow_marked_after_the_bake_is_shaded_again`;
`shading_follows_the_sun_and_the_palette`; `a_ramp_the_palette_lacks_is_left_for_the_frame`;
`parallel_baked_shading_equals_baked_shading_and_sways_come_shaded`.

**Settings.** None.

**Done when.** As ISO-14.

**Review.** Equal to shading the composed frame, texel for texel, for a frame whose projection
origin is whole pixels, as `ChunkCache` asks, and except for swaying texels: those keep the
shade of where they rest, so their grain and dither move with them instead of sliding under
them. With a fractional origin, `compose` floors it, so a frame shaded live samples grain a
fraction of a pixel away from the baked one. On the game's scenes the map's passes (bake check,
compose, repaint, the game's own reveal, shade and copy out) fell from 12.5 to 20.7 ms to 5.6 to
6.9 ms on the container above.

**Built (review).** As above. Tests as listed.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch21-ruling-b.md` B5 and B6 and the commands outside ci in `ci-logs/done-sweep/extra-b21.log` (exit 0, clean); record `reviews/done-sweep/ISO-22.md`, on `main` bb187e10 (`ci-logs/done-sweep/main-ci-bb187e10.log`, "ci ok", no skips; the code was read at bb187e10; main d6ce5c29 adds only #570 (`xtask`) and #571 (`euc_package`, tested with its dependents in `ci-logs/pkg20-targeted-c9a08ca.log`)). Every dependency is `done`.

## The rest of ISO-13's outline (ISO-23 to ISO-25)

ISO-13's outline asked for every feature of ISO-08 to ISO-11 and ISO-14 to ISO-19 on the GPU.
ISO-13 took those a frame of one layer can show; these take the rest.

### ISO-23 Layers, the fall-through, cut-away and x-ray on the GPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | ISO-13, ISO-08, ISO-11, ISO-19 | done |

**Goal.** A game on the GPU path gets what the second and third rounds built on the CPU's layers:
a house whose ground is unseen hides whole and the ground behind it shows, an unseen tree before
an unseen shed falls through to ground, fog that takes anchored objects whole, roofs that thin
round the player, and the player's silhouette through walls. Each matches the CPU reference per
pixel within ISO-07a's and ISO-07d's tolerances, the CPU stays the reference and the fallback,
and a frame without layers draws exactly what it drew before.

**Read first.** The module spec's design ("One reference, two paths"); ISO-07a, ISO-07d,
ISO-08, ISO-10, ISO-11, ISO-13 and ISO-19 above; on the CPU `frame.rs` (`insert`, `raster_band`,
`Texel::same_object`), `ground.rs` (`draw_ground` with layers, `repaint_rows`), `layers.rs`
(`reveal_anchors`, `cut_away`, `xray`, `unseen`), `bake.rs` (`draw_explore_mask`); on the GPU
`gpu/mod.rs`, `gpu/iso.wgsl`, `gpu/ground.rs`, `gpu/chunks.rs` (its world-point mask pass);
`euc_tilemap::ExploreMask` (`value_at` is the cell holding the point, no blend).

**Change.** `euc_iso` only: `gpu/mod.rs` (layered frames, `read_layers`), `gpu/iso.wgsl` (the
fragment body moves into a function the layered entries share; `fs` itself is unchanged in
result), new `gpu/layered.wgsl` (the layered and peeling entries, appended to `iso.wgsl`),
`gpu/instances.rs` (an object id in the instance's spare word, for layered frames only),
`gpu/ground.rs` and `gpu/ground.wgsl` (the ground in a layered frame, its layer and repaint),
new `gpu/layers.rs` and `gpu/layers.wgsl` (`IsoGpuLayerPasses`), new tests `gpu/layers_tests.rs`.
No other crate, no setting, no new dependency, no edge in `layers.ron`.

**API.**

```rust
pub const OBJECT_FORMAT: Format = Format::R32Uint;     // the object target of a layered frame
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IsoGpuLayers { pub under: bool, pub ground: bool }
impl IsoGpuLayers { pub const ANCHORS: Self; pub const UNDER: Self; pub const ALL: Self; }
impl IsoGpu {
    pub fn layered_frame(&self, width: u32, height: u32, layers: IsoGpuLayers)
        -> Result<IsoGpuFrame, RhiError>;
    pub fn read_layers(&self, frame: &IsoGpuFrame) -> Result<IsoGpuTexels, RhiError>;
}
pub struct IsoGpuTexels { pub top: Vec<Texel>, pub under: Option<Vec<Texel>>, pub ground: Option<Vec<Texel>> }
impl IsoGpuFrame { pub fn layers(&self) -> Option<IsoGpuLayers>; pub fn object(&self) -> Option<Texture>; }
// IsoGpu::draw, draw_over_ground and repaint_animated fill and repaint every layer a frame keeps.

pub struct IsoGpuLayerPasses { /* pipelines */ }
impl IsoGpuLayerPasses {
    pub fn new(device: &Device) -> Result<Self, RhiError>;
    pub fn reveal_anchors(&self, frame: &mut IsoGpuFrame, proj: &IsoProjection,
        mask: &ExploreMask) -> Result<(), RhiError>;
    pub fn cut_away(&self, frame: &mut IsoGpuFrame, proj: &IsoProjection, cut: &CutAway)
        -> Result<(), RhiError>;
    pub fn draw_explore_mask(&self, frame: &mut IsoGpuFrame, proj: &IsoProjection,
        mask: &ExploreMask, fog: Rgba8) -> Result<(), RhiError>;
    pub fn xray(&self, gpu: &IsoGpu, frame: &mut IsoGpuFrame, proj: &IsoProjection,
        draws: &[Draw<'_>], xray: &XRay) -> Result<(), RhiError>;
}
```

**Steps.**
1. Objects. A layered frame keeps an object target (`R32Uint`): 0 where nothing is drawn, the
   ground pass's id, an anchor's index plus 1 for an anchored draw, and a bit-31 id per draw for
   an unanchored one. Equal ids are `Texel::same_object` or the same draw, so one compare does
   both. The frame keeps the anchor table it numbered by (anchors equal under `==`, as
   `same_object` compares them), and `read_layers` maps ids back to `Texel::anchor`. The id rides
   in the instance's spare fourth `side` word, set only for a layered frame, so a plain frame's
   instance bytes are unchanged. A layered frame with neither layer (`ANCHORS`) is the GPU twin of
   a plain CPU frame whose texels carry anchors.
2. The under layer by peeling. After the top pass (the ISO-07a pipeline with the object as a
   third target), a second draw of the same instances, and before them the ground, into the
   under targets (colour, surface, object, depth) discards every fragment whose id equals the
   top's at its pixel, so the nearest of the rest wins the depth test. That is the CPU's
   `insert` rule, which is independent of order but for ties: the nearest surface that is not
   the top's object. Colour, surface and object come to 28 bytes a sample, under WebGPU's
   portable 32.
3. The ground layer. `draw_over_ground` into a frame with the ground layer keeps the
   `GroundPaints` it drew as a texture of the frame; that is the CPU's ground layer, which only
   the ground pass writes. `repaint_animated` writes the top and under layers' animated pixels
   under their own equal depth tests and uploads the repainted paints into the ground layer.
4. Choosing between layers. `reveal_anchors` and `cut_away` copy the top's surface and object
   and the under's surface aside, then run two full-screen passes that make the same choice per
   pixel from the copies: one writes the top (colour, surface, object, and the depth under an
   Always test, so later equal-depth repaints still land), the other empties the under texels
   that fell (surface and depth). The rules are the CPU's, rule for rule: the anchor's seen value
   against the world-fixed Bayer threshold (compared as integers, `32 v < 255 (2k + 1)`, which
   never ties), one layer falling through then the ground; the ellipse, the density, the depth
   and the height for the cut. The anchors' mask values are worked out on the CPU (`value_at`,
   exact) into one storage buffer. A frame without an under layer reveals nothing, as on the CPU;
   a plain frame's cut empties its pixels.
5. The mask. `draw_explore_mask` fogs each drawn pixel whose anchor (in a layered frame) or
   rebuilt world point the mask has not seen, from the mask's cells under the canvas between the
   frame's depth range, uploaded as a texture as `GpuChunkCache::draw_explore_mask` does.
6. X-ray. The given draws go into a scratch frame the frame keeps for the next call, and a
   full-screen pass colours, on the dither, each pixel where the frame's surface is nearer than
   theirs by more than the slack. Any frame, layered or not.
7. Pipelines. The layered draw's four pipelines are built the first time a layered frame is
   made, so a game that never asks for one compiles nothing new. Storage buffers per stage: the
   reveal and mask passes read one (the anchors' values), every other pass none. D3D12's limit
   is 16.
8. Shadows. The layers are revealed and cut before shading, as the CPU's passes say, so only
   the top's light target is shaded; ISO-13's shadow pass marks only the top. Marks on the under
   and ground layers matter only for layers baked with their shadows, which is ISO-24's.

**Tests.** `gpu/layers_tests.rs`, each skipping with a message when there is no adapter, every
comparison against the CPU frame drawn with the same layers (texels: coverage, colour, paint,
flags and anchor; depth within 1 mm; at most ISO-07a's 0.2% of pixels per layer, ISO-07d's 0.5%
per pass): `anchored_layers_match_the_cpu_in_every_draw_order` (top and under of anchored and
unanchored houses over a box ground, two draw orders, and the anchors-only frame);
`layers_over_the_ground_pass_match_the_cpu` (top, under and ground layers, with animated ground
repainted); `reveal_anchors_matches_the_cpu` (ISO-08's scenes: an unseen house falls through
whole, a seen one stays, an unseen under texel fogs; and with the ground layer, ISO-19's tree
before a shed falls to ground); `cut_away_matches_the_cpu_with_and_without_layers` (the
defaults, density 1, a plain frame emptying, and falling to ground);
`the_explore_mask_fogs_anchored_objects_whole_like_the_cpu` (layered and plain frames);
`xray_matches_the_cpu` (a figure behind a wall, the scratch reused);
`a_frame_without_layers_is_unchanged` (instance bytes as before and the texels as ISO-07a's).

**Settings.** None new: `iso.cut_away_density` reaches the GPU through `CutAway`, as on the CPU.

**Done when.** `cargo test -p euc_iso` passes here on lavapipe with the GPU tests run, every
earlier GPU parity test unchanged; `cargo clippy -p euc_iso --all-targets -- -D warnings`;
`cargo run -p xtask -- ci`.

**Review.** The peeling rule's equality with `insert` (the draw-order test); the 32-byte
colour budget of the layered passes; that a plain frame's pipelines, instances and results are
unchanged. PSOs: `iso.wgsl`'s text changes (the body becomes a function), so `iso.gpu.prims`
is rebuilt with the same result; new are `iso.gpu.prims.layered`, `iso.gpu.prims.under`,
`iso.gpu.ground.layered`, `iso.gpu.ground.under` and the layer passes.

**Built.** As above, in `euc_iso` only: new `gpu/layered.rs` and `gpu/layered.wgsl`
(`IsoGpuLayers`, `IsoGpu::layered_frame`, `IsoGpu::read_layers`, `IsoGpuTexels`,
`OBJECT_FORMAT`, the peeling draw), new `gpu/layers.rs` and `gpu/layers.wgsl`
(`IsoGpuLayerPasses` with `reveal_anchors`, `cut_away`, `draw_explore_mask` and `xray`,
`LAYERS_SHADER`), `gpu/instances.rs` (the object id in the fourth side word through a
crate-private `instances_with`), `gpu/iso.wgsl` and `gpu/ground.wgsl` (each fragment body moved
into a function the layered entries share), `gpu/ground.rs` (layered `draw_over_ground` and
`repaint_animated`), `gpu/mod.rs` (`IsoGpuFrame::layers`, `object`, the kept x-ray scratch),
`gpu/chunks.rs` (refuses a layered frame), `gpu/passes.rs` (`canvas_volume` shared). Tests as
listed, in `gpu/layers_tests.rs`. No other crate, no setting, no dependency; `layers.ron`
untouched.

Measured on lavapipe (llvmpipe, Mesa 25.2), 160 × 96, a scene of anchored houses on seen, unseen
and half-seen ground, a loose house, an unseen tree before an unseen shed and a figure: in every
test no pixel of any layer differs from the CPU (coverage, colour, paint, flags and anchor), in
both draw orders, over the box floor and over the ground pass with water repainted at two steps,
after `reveal_anchors` (four layer sets), after three cuts (four layer sets and a plain frame),
under the mask (plain, anchors-only and layered frames) and the x-ray (two densities, plain and
layered, the scratch reused). Depth within 2.9e-6 m. Every earlier GPU test is unchanged (133
tests in the crate pass here with the GPU tests run).

Choices, and why:
- **One object id, not the anchor's bits.** The 32-byte colour budget a sample that WebGPU
  guarantees holds colour (8), surface (16) and one `u32` (4), not two `f32`s and an id. Anchors
  are numbered on the CPU when the draws become instances (equal under `==`, as `same_object`
  compares them), unanchored draws get an id of their own, and the ground one more; one compare
  then is both "the same object" and "the top's own fragment", and `read_layers` maps ids back
  to `Texel::anchor`.
- **The under layer by peeling, not by sorting.** The CPU's `insert` rule gives the nearest
  surface that is not the top's object whatever the order (but ties), so a second draw of the same
  instances that discards the top's object's fragments and keeps the depth test gives it exactly,
  with no per-pixel lists and no ordering of instances. It costs a second draw of the instances
  and of the ground.
- **The anchors' mask values on the CPU.** `reveal_anchors` asks the mask once an anchor
  (`value_at`, exact) and puts the answers in the pipeline's one storage buffer; the seen test is
  `32 v < 255 (2k + 1)` in integers, which the CPU's float test never disagrees with since the
  two sides are never equal. The mask pass uploads the cells under the canvas between the frame's
  depth range, as `GpuChunkCache::draw_explore_mask` does, for unanchored texels.
- **Two passes per choice.** Writing the top (28 bytes) and emptying the under (16) do not fit
  one pass's 32 bytes, so both passes make the same choice from copies of the top's surface and
  object and the under's surface, which the frame keeps.
- **Depth kept true.** The top pass writes the chosen texel's depth under an Always test and the
  under pass writes 0 where a texel emptied, so ISO-13's equal-depth repaint still lands on ground
  that fell through and never on an emptied under texel.
- **The ground layer is the `GroundPaints` texture.** Only the ground pass writes it on the CPU,
  so the frame keeps the paints it drew as a texture, which `repaint_animated` uploads again;
  nothing is rasterised for it.
- **Lazy pipelines.** The layered draw's four pipelines are built with the first layered frame,
  and the layer passes only by `IsoGpuLayerPasses::new`, so a game on plain frames compiles
  nothing new. A plain frame's instances keep the side word 0, so their bytes and results are
  as before (`a_frame_without_layers_is_unchanged`).
- **Storage buffers.** The choosing passes and the mask pass read one each (the anchors' seen
  values), every other pass none; D3D12 allows 16 a stage.

Differences from the outline:
- ISO-13's shadow receivers mark only the top on the GPU. The layers are revealed and cut
  before shading, as the CPU's passes say, so the top's marks are the ones shaded; marks on the
  under and ground layers matter only for layers baked with their shadows, so they go with
  ISO-24.
- `reveal_anchors`, `cut_away` and `xray` return nothing rather than a count: a count would need
  a readback each frame.
- `GpuChunkCache::compose` refuses a layered frame; baking and composing the layers is ISO-24's.

Provisional on: ISO-07a to ISO-07e and ISO-13 (done), whose GPU frame, passes and tolerances
these extend.

Still open:
- Layered compose in `GpuChunkCache`, and shadow marks on the under and ground layers (ISO-24).
- The GPU passes return no counts; a game that needs one reads the frame back.
- The peeling pass draws every instance twice; a frame of many draws and few anchored objects
  could peel only the instances whose bounds hold an anchored top, a follow-up when a game
  measures it.

Person check:
- Decided (delegated, Decision Maker, 2026-11-29), reviews/done-sweep/batch31-ruling.md P11; held only until ISO-07b, ISO-07d and ISO-07e are done (Q1).
- **PSOs changed.** `iso.wgsl`'s fragment body moved into a function (`fs` returns `prim(in)`)
  and `ground.wgsl`'s likewise (`fs` returns `ground_texel(pos)`), so `iso.gpu.prims`,
  `iso.gpu.ground` and `iso.gpu.ground.repaint` are rebuilt from new text with the same results
  (every earlier GPU test unchanged). New: `iso.gpu.prims.layered`, `iso.gpu.prims.under`,
  `iso.gpu.ground.layered`, `iso.gpu.ground.under` (built with the first layered frame) and
  `iso.gpu.layers.top`, `.under`, `.plain`, `.mask` and `.xray` (built by
  `IsoGpuLayerPasses::new`). No material, renderer shader or material hash changed.
- The layered passes use 28 bytes of colour targets a sample, under WebGPU's guaranteed 32; a
  further target on a layered frame would pass it.
- The object id rides in `IsoInstance::side[3]`, documented as 0 before; it is 0 still for every
  plain frame.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-d-ruling.md` row 1: MARK; built in #699 (`c8d4c138`); cleared in `retro-b31-prs.md`, its checks decided in `batch31-ruling.md` P11; on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run). Every dependency is `done`.

### ISO-24 Flutter, baked ground and layers in `GpuChunkCache`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | ISO-23, ISO-09, ISO-10, ISO-19 | done |

**Goal.** A game on the GPU path bakes the same chunks the CPU's `ChunkCache` bakes: anchored
scenery with its under and ground layers, so `IsoGpuLayerPasses` reveals, cuts and fogs a
composed frame as it does a drawn one; the ground pass baked with each chunk, its water
repainted each frame; and swaying leaves composed moved by `sway_offset` at the flutter step.
Each composed layer matches the CPU cache's composed layer per pixel within ISO-07a's
tolerances, the CPU cache stays the reference and the fallback, and a cache built as ISO-07e's
composes exactly what it composed before.

The outline also asked for decals and baked shadows. Both rewrite baked surfaces after the bake
and share that machinery (a pass that reads a baked surface and writes it again, and a shadow
bit in the surface word that the light target is seeded from), so they move together to ISO-25,
filed below; this package takes what the bake itself draws.

**Read first.** The module spec's design ("One reference, two paths"); ISO-06, ISO-07e, ISO-08,
ISO-09, ISO-10, ISO-19, ISO-20 and ISO-23 above; on the CPU `bake.rs` (`ChunkCache::bake`,
`bake_flutter`, `compose_rows`), `frame.rs` (`insert`, `sway_offset`), `ground.rs`
(`draw_ground`, `repaint_rows`); on the GPU `gpu/chunks.rs`, `gpu/chunks.wgsl`,
`gpu/layered.rs` (`objects`, `draw_layered`, the peeling rule), `gpu/ground.rs`
(`GroundPaints`, `repaint_animated`), `gpu/layers.rs` (`choose`, which copies the layers aside).

**Change.** `euc_iso` only: `gpu/chunks.rs` and `gpu/chunks.wgsl` (the options, the layered
compose, flutter, baked ground and its repaint), `gpu/layered.rs` (object numbering shared with
the compose; a layered frame's copies made on first use), `gpu/layers.rs` (makes the copies when
it first needs them), `gpu/mod.rs` (freeing a frame on a `Device`), new tests
`gpu/chunk_layers_tests.rs`. No other crate, no setting, no new dependency, no edge in
`layers.ron`.

**API.**

```rust
impl GpuChunkCache {
    // As ChunkCache's options; each drops what is baked.
    pub fn with_layers(self, layers: IsoGpuLayers) -> Self;      // under/ground as ISO-23's frames
    pub fn layers(&self) -> Option<IsoGpuLayers>;
    pub fn with_ground_height(self, height: f32) -> Self;
    pub fn update_with_ground<'s>(&mut self, gpu: &IsoGpu, proj: &IsoProjection, view: [u32; 2],
        margin: u32, scenery: impl FnMut(ChunkKey, &mut Vec<Draw<'s>>),
        ground: impl FnMut(GroundSample) -> Option<GroundPaint>) -> Result<BakeReport, RhiError>;
    pub fn repaint_animated(&mut self, gpu: &IsoGpu, proj: &IsoProjection, view: [u32; 2],
        color: impl FnMut(GroundSample) -> Option<Paint>) -> Result<u32, RhiError>;
    // The flutter step, as ChunkCache's.
    pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool;  // iso.flutter_fps
    pub fn flutter_fps(&self) -> f32;
    pub fn flutter_step(&self) -> u32;
    pub fn set_flutter_step(&mut self, step: u32);
    pub fn set_flutter_time(&mut self, time_s: f64);
    // compose now takes a layered frame too, when the cache has layers.
}
pub fn gpu_baked_texel_bytes(layers: Option<IsoGpuLayers>) -> usize;  // 24 plain, as before
impl Drop for GpuChunkCache;                                          // frees the rasters
```

**Steps.**
1. Options. `with_layers` bakes each chunk into a layered frame with those layers (ISO-23), so
   its texels carry object ids and it keeps the under and ground layers; `with_ground_height`
   and `update_with_ground` bake the ground pass first, as `ChunkCache::update_with_ground`
   does: `GroundPaints` over the chunk's raster with the chunk's own square only, then
   `draw_over_ground`. The raster covers the still draws and the chunk's ground.
2. Objects across chunks. A raster's ids are its own (ISO-23's numbering), so compose numbers
   the frame's objects again: the anchors of every raster it composes and of the dynamic draws
   go into one table, deduplicated under `==` as `Texel::same_object` compares them, and each
   raster's unanchored ids are moved past the ones before. A raster's anchored ids are mapped
   through that table in one storage buffer; the frame keeps it, so `read_layers` and the layer
   passes see the frame's anchors.
3. Layered compose. Into the top (colour, surface, object, depth), in key order, each chunk's top
   then its under then its swaying rasters, then the dynamic draws, nearest winning and the
   earlier winning a tie: the CPU's `compose` then `draw`. Into the under layer the same again,
   discarding every texel whose id is the top's at its pixel (ISO-23's peeling, which is
   `insert`'s rule). Into the ground layer each chunk's ground layer where it has one, in
   reverse key order without a depth test (a chunk's ground covers only its own square, so the
   squares do not overlap but at their edges, where the earlier chunk wins as on the CPU).
   Colour, surface and object stay at ISO-23's 28 bytes a sample; the ground layer has a pass
   of its own. A plain frame composes the tops as ISO-07e did, of any cache; a layered frame
   needs a cache with layers.
4. Flutter. The swaying draws are baked apart, one raster per sway cropped to its draws, as
   `bake_flutter` draws them one sway at a time; compose draws each after its chunk's rasters,
   moved sideways by `sway_offset` at the flutter step, which the cache keeps as `ChunkCache`
   does (`iso.flutter_fps`).
5. Repaint. A chunk with animated ground keeps its `GroundPaints`; `repaint_animated` asks the
   game again for the animated pixels of the chunks on the view and writes them into the
   chunk's rasters (`IsoGpu::repaint_animated`, every layer), so the next compose carries the
   new water. On the CPU the repaint follows the compose; here it comes before it, which gives
   the same texels because only the ground pass makes animated texels.
6. Memory. A layered frame's copies for the layer passes are made the first time a pass needs
   them, so a baked raster holds only its targets: `gpu_baked_texel_bytes` is 24 bytes plain,
   +4 for objects, +28 for the under layer and +16 for the ground layer. A chunk's kept
   `GroundPaints` count too. Eviction keeps the budget as before.
7. Storage buffers: the layered compose reads one (the id table), every other new pass none.

**Tests.** `gpu/chunk_layers_tests.rs`, each skipping with a message when there is no adapter,
every comparison against the CPU cache's composed frame with the same layers and the same
dynamic draws (texels: coverage, colour, paint, flags and anchor; depth within 1 mm; at most
ISO-07a's 0.2% of pixels per layer): `layered_compose_matches_the_cpu_cache_in_every_layer`
(anchored scenery across chunks, an anchor shared by two chunks, `ANCHORS`, `UNDER` and `ALL`,
three views); `swaying_chunks_compose_like_the_cpu_at_every_flutter_step` (plain and layered,
eight steps, sways of several phases and amplitudes); `baked_ground_matches_the_cpu_and_water_repaints`
(plain and `ALL`, two repaints); `the_layer_passes_work_on_a_composed_frame` (`reveal_anchors`,
`cut_away` and the mask on a composed frame against the CPU's on its composed frame);
`a_layered_frame_needs_a_cache_with_layers`; `layered_chunks_evict_under_the_budget` (the bytes
follow `gpu_baked_texel_bytes`). ISO-07e's tests unchanged.

**Settings.** None new: `iso.flutter_fps` reaches the GPU cache through `apply_setting`, as on
the CPU.

**Done when.** `cargo test -p euc_iso` passes here on lavapipe with the GPU tests run, every
earlier GPU parity test unchanged; `cargo clippy -p euc_iso --all-targets -- -D warnings`;
`cargo run -p xtask -- ci`.

**Review.** That the cross-chunk numbering keeps `same_object` (two chunks sharing an anchor);
that a plain cache's compose is unchanged; the 28-byte budget of the layered compose. PSOs: new
`iso.gpu.compose.layered`, `iso.gpu.compose.under` and `iso.gpu.compose.ground`, built the
first time a layered frame is composed; `iso.gpu.compose` and `iso.gpu.mask` unchanged.

**Built.** As above, in `euc_iso` only: `gpu/chunks.rs` (`GpuChunkCache::with_layers`,
`layers`, `with_ground_height`, `update_with_ground`, `repaint_animated`, `apply_setting`, the
flutter step, the layered compose, `gpu_baked_texel_bytes`, `Drop`), `gpu/chunks.wgsl` (`part_vs`,
`compose_layered_fs`, `compose_under_fs`, `compose_ground_fs`), `gpu/layered.rs` (`Objects`, the
numbering `objects` now uses; the copies made on first use), `gpu/layers.rs` (`choose` makes
them), `gpu/mod.rs` (`destroy_frame_on`), `gpu/ground.rs` (`GroundPaints::kept_bytes`). Tests as
listed, in `gpu/chunk_layers_tests.rs`; `gpu/layers_tests.rs`'s helpers are shared with them. No
other crate, no setting, no dependency; `layers.ron` untouched.

Measured on lavapipe (llvmpipe, Mesa 25.2), 160 × 96, chunks of 4 m with anchored houses, a
fence whose halves two chunks share, loose posts, trees of four sways (amplitudes 1 and 2) and
dynamic draws one of which shares a baked house's anchor: in every comparison no pixel of any
layer differs from the CPU cache's composed frame (coverage, colour, paint, flags and anchor),
for plain, `ANCHORS`, `UNDER` and `ALL` caches at three views, at eight flutter steps, over the
ground pass with water repainted at two times, and after `reveal_anchors`, the mask and a cut on
the composed frame. Depth within 4.4e-5 m. Every earlier GPU test is unchanged (139 tests in the
crate pass here with the GPU tests run).

Choices, and why:
- **Rasters keep their own ids; compose numbers the frame.** A raster's object ids are
  ISO-23's, local to it. Compose puts every composed raster's anchors and the dynamic draws'
  into one table, deduplicated as `same_object` compares them, maps each raster's anchored ids
  through it (one storage buffer) and moves its unanchored ids past the rasters before. The
  frame's anchor table then holds only what it shows, so `reveal_anchors` asks the mask for those
  alone, however large the world; a cache-wide table would grow with every chunk ever baked.
- **The under layer by peeling, again.** The composed under layer is the nearest texel of every
  raster's top and under layers, the swaying rasters and the dynamic draws that is not the top's
  object, which is what `insert` leaves after the CPU's `compose` and `draw`: the same second pass
  ISO-23 draws, with no per-pixel lists.
- **The ground layer without a depth test.** A chunk's ground covers its own square only, so the
  ground layers of two chunks meet but do not overlap; drawing them in reverse key order lets
  the earlier chunk win an edge pixel both claim, as the CPU's strict `>` does. The ground
  layer's 16 bytes would pass the 32-byte budget beside the top's 28, so it is a pass of its
  own.
- **One raster a sway, cropped to its draws.** The CPU draws each sway's draws alone into a
  chunk-sized frame and keeps their texels; a raster per sway, cropped to its draws' bounds, is
  that on the GPU without a chunk-sized frame each, and compose moves it by the flutter step's
  offset with the rectangle it is drawn at.
- **Repaint into the rasters, before the compose.** The GPU cannot tell which composed pixels
  hold animated ground without a readback, but the chunk's rasters can be repainted where their
  own depth still equals the ground's (`IsoGpu::repaint_animated`), and only the ground pass
  makes animated texels, so repainting before the compose gives the CPU's frame. Only chunks on
  the view are asked.
- **Copies on first use.** A layered frame no longer makes the copies the layer passes read
  until a pass needs them, so a baked layered raster holds 72 bytes a pixel (`ALL`) rather than
  108, and a frame never revealed or cut saves them too.
- **`Drop` frees the rasters.** The cache keeps its device, so dropping it no longer leaks the
  rasters; `clear` still frees them at once.

Differences from the outline:
- Decals and baked shadows, with shadow marks on the under and ground layers, are ISO-25: both
  rewrite baked surfaces after the bake and share that machinery.
- The rasters keep the last repaint: a frame composed with no repaint since shows the water of
  the last one, where the CPU's composed frame shows the bake's until its own repaint. A game
  repaints every frame, so the two agree.
- No pass returns a count needing a readback; `repaint_animated` returns the pixels the game
  repainted, which the CPU knows.

Provisional on: ISO-07e and ISO-23 (review), whose cache, layered frames and peeling rule these
extend; ISO-13 (review) for the ground pass on the GPU.

Still open:
- Decals and baked shadows in `GpuChunkCache` (ISO-25).
- `repaint_animated` uploads a repainted chunk's whole paints texture; a game with much water on
  the view could upload only the animated pixels' rows, a follow-up when one measures it.
- The CPU's `shade_baked` (ISO-22) has no GPU twin: the GPU shades a composed frame in one pass,
  which ISO-07d measured cheap.

Person check:
- Decided (delegated, Decision Maker, 2026-12-11), reviews/done-sweep/sweep-all-d-ruling.md P1: the PSOs as built, the 28 and 16 bytes a sample, the copies made on first reveal or cut.
- **PSOs added.** `iso.gpu.compose.layered`, `iso.gpu.compose.under` and
  `iso.gpu.compose.ground`, built the first time a layered frame is composed. `chunks.wgsl`
  gained those entry points, so `iso.gpu.compose` and `iso.gpu.mask` are rebuilt from new text
  with the same results (ISO-07e's tests unchanged). No material, renderer shader or material
  hash changed; the iso, ground, layered and layer-pass pipelines are as ISO-23 left them.
- The layered compose uses ISO-23's 28 bytes of colour targets a sample, and its ground pass 16.
- A layered frame's copies are now made on its first reveal or cut, so that call allocates
  where it did not before.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-d-ruling.md` row 2: MARK; built in #717 (`39c059e7`); retro read and its PSO checks decided in this ruling (P1); on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run). Every dependency is `done`.

### ISO-25 Decals and baked shadows in `GpuChunkCache`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ISO-24, ISO-09, ISO-16 | done |

**Goal.** A game on the GPU path gets the rest of the CPU cache's options: decals painted into
the baked rasters after the bake (a stain on the ground, kept for chunks baked later), and
shadows of static scenery baked with each chunk, so only moving casters are drawn from the sun
each frame. The marks ride in every baked layer, so a texel that falls through by
`reveal_anchors` or `cut_away` brings its own shadow, as on the CPU. Each composed layer's
colours, flags and shadow marks match the CPU cache's composed layer within ISO-07a's and
ISO-07d's tolerances, the CPU cache stays the reference and the fallback, and a cache without
decals or baked shadows composes exactly what it composed before.

**Read first.** The module spec's design ("One reference, two paths"); ISO-09, ISO-15, ISO-16,
ISO-23 and ISO-24 above; on the CPU `bake.rs` (`Decal`, `Baked::apply_decal`,
`ChunkCache::bake`, `invalidate`, `shadow_reach`), `passes.rs` (`mark_shadows`, `SunView`,
`caster_projection`); on the GPU `gpu/chunks.rs`, `gpu/passes.rs` and `gpu/passes.wgsl`
(`shadows_with`, `blocked`, `receives`), `gpu/ground.rs` and `gpu/ground.wgsl` (the repaint),
`gpu/layers.wgsl` (`fs_top`, which turns a ground-layer texel into a top one).

**Change.** `euc_iso` only: new `gpu/marks.rs` and `gpu/marks.wgsl` (the mark, decal and seed
passes; the shader is `passes.wgsl` with `marks.wgsl` appended, as ISO-23's layered shader is),
`gpu/chunks.rs` (the options, baking the marks, `add_decal`, `invalidate`, `seed_light`),
`gpu/mod.rs` and `gpu/layered.rs` (the mark decoded into `Texel::shadowed` on readback),
`gpu/ground.rs` and `gpu/ground.wgsl` (a repaint keeps marks; the ground layer's repaint is a
pass), `gpu/layers.wgsl` (a ground texel that falls through keeps its mark), `gpu/passes.rs`
(the parameter block shared with the new passes), `bake.rs` (the decal's pixel rectangle shared),
new tests `gpu/chunk_marks_tests.rs`. No other crate, no setting, no new dependency, no edge in
`layers.ron`.

**API.**

```rust
impl GpuChunkCache {
    // As ChunkCache's; each option drops what is baked.
    pub fn with_baked_shadows(self, sun: Sun, receivers: ShadowReceivers) -> Self;
    pub fn baked_shadows(&self) -> Option<(&Sun, &ShadowReceivers)>;
    pub fn shadow_reach(&self) -> u32;
    pub fn invalidate(&mut self, gpu: &IsoGpu, key: ChunkKey);    // and the chunks in reach
    pub fn add_decal(&mut self, gpu: &IsoGpu, decal: Decal) -> Result<u32, RhiError>; // chunks
    pub fn decals(&self) -> &[Decal];
    pub fn clear_decals(&mut self);
    // Seeds a light target's shadow flag from the marks a composed frame carries.
    pub fn seed_light(&mut self, frame: &IsoGpuFrame, light: &mut IsoGpuLight)
        -> Result<(), RhiError>;
}
// IsoGpu::read_texels and read_layers now fill Texel::shadowed from the mark.
```

**Steps.**
1. The mark. A shadow mark is bit 16 of a texel's fourth surface word (the bit above the
   flags) and of a ground-layer texel's fourth word, which held only "drawn". Every pass that
   moves a texel moves the whole word, so compose, the layered compose, the under peeling and
   `reveal_anchors`/`cut_away` carry it; `fs_top` carries it when a ground texel becomes the top.
   The draw and ground passes write it 0, so a frame with no baked shadows is unchanged.
   Readback fills `Texel::shadowed` from it.
2. Baking the marks. With baked shadows, a chunk's casters are its own draws (swaying ones at
   rest) and those of every chunk within `shadow_reach`, asked of the scenery callback as on the
   CPU. They are drawn from the sun framed on their bounds (`caster_projection`, as
   `shadows_with` frames them), and a mark pass over each baked layer (top, under, ground, and
   each sway's raster) sets the bit where a receiver is blocked and clears it elsewhere: the
   CPU's `mark_shadows` with a pass that does not keep. It reads a copy of the layer and writes
   only the fourth word (write mask), so one storage buffer (the receivers' paint codes).
3. Decals. `add_decal` paints the still rasters of every baked chunk the decal's pixel
   rectangle reaches (the CPU's `apply_decal` rectangle, shared), top, under and ground layers,
   and keeps the decal; a chunk baked later gets every kept decal after its marks, in order. The
   pass reads a copy of the layer, rebuilds each pixel's world point from its depth and paints
   where the point is no higher than `max_height` and inside the disc or on an opaque image texel:
   the colour and paint code, `ANIMATED` and `SHADED` cleared, the mark kept. A disc rides in the
   uniforms, an image as a texture (at most 8192 a side; larger is refused). Swaying rasters are
   not painted, as on the CPU.
4. Decals on animated ground. A chunk that keeps its `GroundPaints` (ISO-24) gets the decal in
   them too, worked out on the CPU with the CPU's rule, so the painted pixels leave the animated
   list and `repaint_animated` no longer writes water over the decal.
5. Repaint keeps marks. `IsoGpu::repaint_animated` writes the surface's first three words only,
   so a mark under water stays; a layered frame's ground layer is repainted by a pass that writes
   the animated pixels' first three words, where it uploaded the whole texture before.
6. Seeding. `seed_light` writes the light target's shadow flag (red) from the mark of every
   drawn pixel of the frame, as it stands after the layer passes. Then
   `IsoGpuPasses::shadows_with(.., ShadowPass::new(r).keeping())` over the moving casters adds
   to it, as `IsoFrame::shadows_with` adds to the marks a CPU composed frame carries.
7. `invalidate` drops the chunk and the chunks within `shadow_reach`, freeing their rasters.
8. Pipelines and buffers. The mark, two decal and seed pipelines are built the first time the
   cache bakes a shadow, paints a decal or seeds a light; the ground layer's repaint with the
   layered pipelines. The mark pass reads one storage buffer, the rest none. The decal pass
   writes colour and surface (20 bytes a sample); no layered compose target is added.

**Tests.** `gpu/chunk_marks_tests.rs`, each skipping with a message when there is no adapter,
every comparison against the CPU cache's composed frame with the same options (texels:
coverage, colour, paint, flags, anchor and shadow mark; at most ISO-07a's 0.2% of pixels per
layer for colours and ISO-07d's 0.5% for marks, whose sun-view edges may differ):
`baked_shadows_match_the_cpu_cache_in_every_layer` (plain and `ALL`, over the ground pass, a
post whose shadow falls into the next chunk, `Ground` and `All` receivers);
`baked_marks_survive_reveal_and_cut` (an unseen house falls through onto shadowed ground);
`a_moving_caster_adds_to_the_seeded_light` (the light target against the CPU's marks after a
keeping pass); `decals_match_the_cpu_cache_and_reach_chunks_baked_later` (a disc and an image,
in every layer, a chunk evicted and baked again); `a_decal_on_water_is_not_repainted`;
`invalidating_drops_the_chunks_a_shadow_reaches`; `a_cache_without_marks_is_unchanged`.
ISO-07e's and ISO-24's tests unchanged.

**Settings.** None.

**Done when.** `cargo test -p euc_iso` passes here on lavapipe with the GPU tests run, every
earlier GPU parity test unchanged; `cargo clippy -p euc_iso --all-targets -- -D warnings`;
`cargo run -p xtask -- ci`.

**Review.** That the mark bit is carried by every pass that moves a texel and written 0 by every
draw; that a repaint keeps it; the decal's agreement with the CPU at disc edges (float rounding
of the world point). PSOs: new `iso.gpu.marks.shadow`, `iso.gpu.marks.decal`,
`iso.gpu.marks.decal_ground`, `iso.gpu.marks.seed` and `iso.gpu.ground.layer_repaint`; changed
`iso.gpu.ground.repaint` (surface write mask), and the text of `ground.wgsl` and `layers.wgsl`,
so the ground and layer-pass pipelines are rebuilt.

**Built.** As above, in `euc_iso` only: new `gpu/marks.rs` and `gpu/marks.wgsl`
(`MarkPipes`: the mark, decal and seed passes; `SunCasters`, `DecalUpload`), `gpu/chunks.rs`
(`with_baked_shadows`, `baked_shadows`, `shadow_reach`, `invalidate`, `add_decal`, `decals`,
`clear_decals`, `seed_light`; marks and kept decals at bake), `gpu/ground.rs` and
`gpu/ground.wgsl` (the repaint keeps the fourth word; `fs_layer_repaint`;
`GroundPaints::paint_decal`), `gpu/layered.rs` (the ground layer's repaint pipeline; the mark
read back), `gpu/mod.rs` (`MARK`, the mark read back), `gpu/layers.wgsl` (`fs_top` carries a
ground texel's mark), `gpu/passes.rs` (its parameter block shared), `bake.rs` (`decal_rect`
shared, `Decal::paint_at` and `half_extent` crate-visible; the CPU's results unchanged). Tests as
listed, in `gpu/chunk_marks_tests.rs`; ISO-24's scene helpers are shared with them. No other
crate, no setting, no dependency; `layers.ron` untouched.

Measured on lavapipe (llvmpipe, Mesa 25.2), 160 × 96, ISO-24's town over the shore's ground with
a low sun whose shadows reach the next chunk: in every comparison no pixel of any layer differs
from the CPU cache's composed frame in coverage, colour, paint, flags, anchor or shadow mark, for
plain and `ALL` caches, `Ground` and `All` receivers, at two views, after `reveal_anchors` and a
cut, with disc and image decals before and after a chunk is baked again, and over water
repainted at two times with decals on it. The seeded light target equals the CPU's marks, and
after a keeping `shadows_with` over a moving figure the light equals the CPU's marks. Depth within
8.6e-6 m. Every
earlier GPU test is unchanged.

Choices, and why:
- **The mark is a bit in the fourth word, not a target.** Every pass that moves a texel (the
  plain and layered compose, the peeling, the choosing passes) copies the whole surface word, so
  a bit there travels with its texel for free, and no colour target is added to the layered
  passes at 28 of 32 bytes. Bit 16 is the one above the flags, in the surface and in the ground
  layer's fourth word (which held only "drawn"), so the one place a ground texel becomes a
  surface one (`fs_top`) carries it with a mask.
- **A light seeded from the marks.** The GPU's shade reads the light target, not the surface, so
  `seed_light` writes the light's shadow flag from the marks after the layer passes have chosen
  the top; a keeping `shadows_with` then adds the moving casters, which is the CPU's
  `shadows_with(.., keeping())` on a composed frame.
- **Passes that read a copy and write through a write mask.** A pass cannot read the target it
  writes; the mark and decal passes copy the layer aside and write only the words they change
  (the mark: the fourth; a decal: colour, code and flags), so depth, normal and the other words
  stay bit for bit. The copies are made and freed per call, at bake or `add_decal` only.
- **The sun view as `shadows_with` frames it.** A chunk's casters are drawn from the sun framed
  on their bounds (`caster_projection`), the CPU bake's `SunView::of`, and the mark pass reuses
  `passes.wgsl`'s `blocked` and `receives`; the shader is `passes.wgsl` with `marks.wgsl`
  appended.
- **Decals on animated ground on the CPU too.** The repaint writes from the chunk's kept
  `GroundPaints`, so a decal on water is applied to them with the CPU's rule as well; its pixels
  leave the animated list and the repaint leaves them. A repaint writes only the first three
  surface words, so a mark under water stays, and the ground layer is repainted by a pass rather
  than a whole-texture upload for the same reason.
- **The decal's rectangle shared.** `decal_rect` is the CPU's `apply_decal` rectangle, now one
  function both paths call, so the GPU paints exactly the pixels the CPU may.
- **Lazy pipelines.** The mark, decal and seed pipelines are built the first time a cache bakes a
  shadow, paints a decal or seeds a light, and the ground layer's repaint with the layered
  pipelines, so a game that uses none compiles nothing new.

Differences from the outline:
- `seed_light` takes no `IsoGpu`: it needs only the cache's device.
- `add_decal` returns the chunks painted and an error when an image decal passes 8192 texels a
  side or its pixels are short; the CPU paints any size.

Provisional on: ISO-24, ISO-23 and ISO-13 (review), whose cache, layered frames, ground pass and
`shadows_with` these extend.

Still open:
- A decal's world point is rebuilt on the GPU in `f32` with the CPU's formula; at a disc's edge
  the two may round differently, and on animated ground the CPU's answer decides whether the
  repaint leaves the pixel. None differed here; ISO-07a's tolerance covers it.
- Each kept decal is uploaded again for every chunk baked; a game with many image decals could
  keep them on the device, a follow-up when one measures it.
- The CPU's `shade_baked` (ISO-22) still has no GPU twin (ISO-24).

Person check:
- Decided (delegated, Decision Maker, 2026-12-11), reviews/done-sweep/sweep-all-d-ruling.md P1: the PSOs added and changed as built, the ground-layer repaint as a pass, `Texel::shadowed` filled from the mark.
- **PSOs added.** `iso.gpu.marks.shadow`, `iso.gpu.marks.decal`, `iso.gpu.marks.decal_ground`
  and `iso.gpu.marks.seed` (built on first use by a cache), and `iso.gpu.ground.layer_repaint`
  (built with the layered pipelines).
- **PSOs changed.** `iso.gpu.ground.repaint` writes the surface through a write mask of its first
  three words (was all four), so a mark under animated ground stays; its results on frames
  without marks are unchanged. `ground.wgsl` gained `fs_layer_repaint`, so `iso.gpu.ground`,
  `iso.gpu.ground.repaint`, `iso.gpu.ground.layered` and `iso.gpu.ground.under` are rebuilt
  from new text; `layers.wgsl`'s `fs_top` carries the ground's mark, so the layer passes
  (`iso.gpu.layers.*`) are rebuilt. No material, renderer shader or material hash changed.
- A layered frame's ground-layer repaint is now a render pass (was a texture upload).
- `IsoGpu::read_texels` and `read_layers` now fill `Texel::shadowed` from the mark; it is false
  wherever no baked shadow was marked, as before.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-d-ruling.md` row 3: MARK; built in #725 (`53fb2502`); retro read and its PSO checks decided in this ruling (P1); on the full ci at main (`ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok", not resumed, cargo deny run). Every dependency is `done`.

## Fifth round of feedback (ISO-26 to ISO-37)

A cozy isometric game built on the public engine, and the house style guide written for it, sent
their notes on 2026-12-11. Like the rounds before, the engine takes no code, palette or content
from either: each WP is generic and proves itself with generated scenes. Most of the notes are
shading and motion details the CPU path lacks; a few (shadow tint, edge tint, the night grade)
the game wrote as its own post passes, which confirms the need. Where a WP changes what the CPU
path draws, the GPU path follows it in the same WP, since the CPU path is the reference (module
rule 1).

### ISO-26 Dither amount and ramp finishes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ISO-22, ISO-13 | done |

**Goal.** A scene can soften the dither between ramp steps, a ramp can carry its own finish (a
dither amount of its own, and a lowest step it never goes below, so figures read as solid), and
the shading baked with the chunks takes the game's own step offset like the frame's shade does.

**Read first.** ISO-03, ISO-18, ISO-22 above; `shade.rs`, `bake.rs` (`shade_baked`),
`gpu/passes.rs` and `gpu/passes.wgsl` (`fs_shade`).

**Change.** `shade.rs`, `bake.rs`, `gpu/passes.rs`, `gpu/passes.wgsl`, `iso.settings.ron`.

**API.**

```rust
pub const DITHER_AMOUNT: &str = "iso.dither_amount";
pub struct IsoShading { pub dither: bool, pub edge_outlines: bool, pub dither_amount: f32 } // PartialEq, no longer Eq
impl IsoShading { pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool; }
impl Ramp {
    pub fn with_dither(self, amount: f32) -> Self;
    pub fn with_lowest_step(self, step: usize) -> Self;
    pub fn solid(self) -> Self;
    pub fn dither(&self) -> Option<f32>;
    pub fn lowest_step(&self) -> usize;
}
pub fn dither_threshold(threshold: f32, amount: f32) -> Option<f32>;
impl ChunkCache {
    pub fn shade_baked_with(&mut self, palette: &Palette, sun: &Sun, shading: &IsoShading, offset: StepOffset<'_>) -> u32;
    pub fn shade_baked_with_parallel(&mut self, jobs: &JobSystem, palette: &Palette, sun: &Sun, shading: &IsoShading, offset: StepOffset<'_>) -> u32;
}
```

**Steps.**
1. The amount is the width of the band the Bayer threshold spans, in ramp steps: 1 (the
   default) is today's full-step dither, 0.7 spans ±0.35 of a step round the midpoint, 0 rounds.
   `dither_threshold(t, a)` gives `0.5 + (t - 0.5) * a` for an amount in (0, 1] (clamped), and
   `None` (round) for 0, so an amount of 0 picks exactly the steps `iso.dither` off picks.
2. A ramp's own amount (`with_dither`) wins over the scene's. `with_lowest_step(k)` clamps the
   picked step to at least `k` (and at most the top step); light still spreads over every step.
   `solid()` is `with_dither(0.0).with_lowest_step(1)`.
3. `shade`, `shade_with`, their parallel forms and `shade_baked` use both. `shade_baked_with`
   adds the offset as `shade_with` does; a cache shaded with an offset is shaded again only on
   `unshade_baked` or a new sun or setting, as the offset cannot be compared.
4. The GPU's `fs_shade` reads the scene amount from the params and each ramp's amount and lowest
   step from two more words per ramp (`RAMP_WORDS` 23 to 25), with the same formula.

**Tests.** `round5_tests.rs`: `amount_one_is_the_full_dither` (the step counts ISO-03's test
counts; the hash goldens hold); `amount_zero_picks_what_dither_off_picks`; `amount_narrows_the_band`
(a level 0.4 of a step above a step takes the upper step at 6 of 16 pixels with amount 1, 5 of 16
with 0.5 and none with 0.2);
`a_ramps_amount_wins_over_the_scene`; `solid_never_takes_the_lowest_step`;
`iso_dither_amount_applies`. `round4_tests.rs`: `baked_shading_with_an_offset_equals_shade_with`.
GPU: `fs_shade` with an amount and a solid ramp matches the CPU within ISO-07d's tolerance
(`gpu/passes_tests.rs`, skipped without an adapter).

**Settings.** Add `iso.dither_amount` (Float 0 to 1, default 1, `scope: Game`, live).

**Done when.** `cargo test -p euc_iso`, `cargo run -p xtask -- check-settings`, clippy and fmt.

**Review.** The default draws the same texels as before (the existing goldens do not move). The
PSO `iso.gpu.shade` is rebuilt from new text (a person check, as ISO-23's). The GPU agrees
exactly on lavapipe; a GPU that fuses `0.5 + (t − 0.5) × amount` into one multiply-add may flip a
pixel at an exact tie, which ISO-07d's tolerance covers.

**Built.** As above. `dither_threshold` returns the Bayer threshold itself for an
amount of 1 or more, so the default draws the same texels (the hash goldens hold), and `None` for
0, NaN or infinity. `IsoShading` lost `Eq` (it holds an `f32`); a game that builds it by a struct
literal adds `..IsoShading::default()`. Tests as listed, in `round5_tests.rs`, `round4_tests.rs`
and `gpu/passes_tests.rs` (`dither_amounts_and_ramp_finishes_match_the_cpu_exactly`, exact on
lavapipe). Person check: the PSO `iso.gpu.shade` is rebuilt from new text (its bind group layout
is unchanged). Decided (delegated, Decision Maker, 2026-12-12), `reviews/done-sweep/sweep2-c-ruling.md` P1.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-c-ruling.md` row 1: MARK WITH CARRY (VER-23); built in #1042 (`60ac98aa4`); retro read in that ruling; its PSO check decided there (P1); the real-GPU run carried to VER-23 (C3); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### ISO-27 A ramp from a step recipe

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | ISO-03 | done |

**Goal.** A style that defines its ramps by a formula (each step the base scaled, then mixed
toward a shadow or highlight colour) can build them from a base colour, rather than loading the
steps from a file. `Ramp::generate` works in OKLab and gives other colours.

**Read first.** ISO-03; `shade.rs` (`Ramp::generate`).

**Change.** `shade.rs`.

**API.**

```rust
pub struct RampStep { pub scale: f32, pub toward: Rgba8, pub mix: f32 }
impl RampStep { pub const fn new(scale: f32, toward: Rgba8, mix: f32) -> Self; }
impl Ramp { pub fn from_recipe(base: Rgba8, recipe: &[RampStep]) -> Option<Self>; }
```

**Steps.** Each step is `lerp(base × scale, toward, mix)` per channel in sRGB bytes, as the style
writes it, rounded and clamped to 0 to 255, with the base's alpha. `None` for an empty recipe or
more than `MAX_RAMP_STEPS` steps. The recipe is the game's (a style constant), not the engine's.

**Tests.** `a_recipe_step_scales_then_mixes` (hand-worked bytes for a five-step recipe);
`a_recipe_of_scale_one_and_no_mix_is_the_base`; `an_empty_or_long_recipe_is_none`.

**Settings.** None.

**Done when.** `cargo test -p euc_iso`, clippy and fmt.

**Review.** sRGB bytes, not linear light: that is what the style's formula means.

**Built.** As above, with `RampStep::apply` public for a single colour. A scale or
mix that is not finite counts as 1 and 0. Tests as listed, in `round5_tests.rs`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-c-ruling.md` row 2: MARK; built in #1042 (`60ac98aa4`); retro read in that ruling; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### ISO-28 Scenery holds still with reduced motion

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | ISO-09, ISO-24 | done |

**Goal.** A player who turns on `ui.reduced_motion` sees swaying scenery hold still, on the CPU
and GPU chunk caches.

**Read first.** ISO-09, ISO-24; `bake.rs` (`apply_setting`, `set_flutter_time`),
`gpu/chunks.rs`; player settings' `ui.reduced_motion`.

**Change.** `bake.rs`, `gpu/chunks.rs`, `iso.settings.ron` (comment only).

**API.**

```rust
pub const REDUCED_MOTION: &str = "ui.reduced_motion";
impl ChunkCache { pub fn set_reduced_motion(&mut self, on: bool); pub fn reduced_motion(&self) -> bool; }
impl GpuChunkCache { pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool; pub fn set_reduced_motion(&mut self, on: bool); }
```

**Steps.** `apply_setting` also takes `ui.reduced_motion` (a toggle). While it is on,
`set_flutter_time` and `set_flutter_step` hold the step at 0, so every swaying texel sits at
rest; turning it off resumes from the clock. The GPU cache forwards to its layout.

**Tests.** `reduced_motion_holds_the_flutter_still` (a composed frame at two times is identical
with it on and differs with it off); `reduced_motion_applies_from_the_setting`; the GPU cache's
forward.

**Settings.** None new: the module reads `ui.reduced_motion`, owned by player settings. The
comment at the top of `iso.settings.ron` says so.

**Done when.** `cargo test -p euc_iso`, `check-settings`, clippy and fmt.

**Review.** The setting stays owned by `ui.`; no copy of it under `iso.`.

**Built.** As above, plus `GpuChunkCache::reduced_motion`. `REDUCED_MOTION` is the
player setting's key, re-exported; `iso.settings.ron`'s header says the module reads it. Tests:
`reduced_motion_holds_the_flutter_still` and `reduced_motion_applies_from_the_setting` in
`bake_tests.rs` (held frames equal the scene baked without a sway: reduced motion composes every
swaying texel at offset 0, whatever its phase, not at step 0);
`the_gpu_cache_takes_reduced_motion_from_the_setting` in `gpu/chunks_tests.rs`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-c-ruling.md` row 3: MARK; built in #1042 (`60ac98aa4`); retro read in that ruling; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### ISO-29 Scaled draws

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | ISO-02 | done |

**Goal.** A game draws a figure or creature built as a list of draws at another size (a child, a
large fish) without rebuilding it.

**Read first.** ISO-02; `frame.rs` (`Prim`, `Draw`).

**Change.** `frame.rs`.

**API.**

```rust
impl<'a> Prim<'a> { pub fn scaled_about(self, pivot: Vec3, k: f32) -> Self; }
impl<'a> Draw<'a> { pub fn scaled_about(self, pivot: Vec3, k: f32) -> Self; }
```

**Steps.** Positions move to `pivot + (p - pivot) × k`; radii, halves and heights scale by `k`;
yaw is kept; the anchor (a ground point) moves with the pivot's x and y. A sprite moves its feet
only (sprites are pixel art and do not resample). A `k` that is not positive and finite returns
the draw unchanged.

**Tests.** `scaling_by_one_changes_nothing`; `a_box_scaled_about_its_base_keeps_its_base`;
`scaled_draws_cover_the_scaled_area` (a sphere at k = 2 covers about four times the pixels);
`a_sprite_moves_but_keeps_its_size`; `bad_scales_change_nothing`.

**Settings.** None.

**Done when.** `cargo test -p euc_iso`, clippy and fmt.

**Review.** Pure functions; no allocation.

**Built.** As above; a `k` of exactly 1 also returns the draw unchanged, so a list
scaled by 1 is bit-identical. Tests as listed, in `round5_tests.rs`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-c-ruling.md` row 4: MARK; built in #1042 (`60ac98aa4`); retro read in that ruling; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### ISO-30 Shadows on flat paint and a shadow tint

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | ISO-15, ISO-22, ISO-13 | done |

**Goal.** Shadows show on flat-painted texels too (ground painted per pixel through
`GroundPaint`, flat props), as a multiply by a tint, so a style can give shadows a colour
instead of the ambient step of a ramp. Shadows do not stack: a texel is either in shadow or not.

**Read first.** ISO-04, ISO-10, ISO-15; `shade.rs` (`ShadeAt::shade` returns early for texels
that are not ramp texels), `passes.rs`, `gpu/passes.wgsl`.

**Change.** `shade.rs`, `passes.rs`, the GPU shade pass.

**API.**

```rust
pub struct ShadowTint { pub flat: [f32; 3], pub ramps: Option<[f32; 3]> }
impl ShadowTint { pub fn new(flat: [f32; 3]) -> Self; pub fn with_ramps(self, ramps: [f32; 3]) -> Self; }
impl Sun { pub fn with_tint(self, tint: ShadowTint) -> Self; } // Sun gains `pub tint: Option<ShadowTint>`
```

`Sun` stays `Copy + PartialEq` (the baked-shading key compares it). A game that builds a `Sun`
by struct literal adds `..Sun::default()`, as ISO-26 asked of `IsoShading`.

**Steps.** With a tint, `shade` multiplies a shadowed flat texel's colour by `flat` once (the
`SHADED` flag keeps a second shade from tinting it again). `ramps`, when set, multiplies a
shadowed ramp texel's picked colour as well (the ambient step still applies). Without a tint
nothing changes. The GPU pass does the same.

**Tests.** `a_tint_darkens_shadowed_flat_ground`; `flat_texels_are_tinted_once`;
`no_tint_changes_nothing` (goldens hold); `ramp_tint_multiplies_the_picked_step`; GPU match.

**Settings.** None.

**Done when.** `cargo test -p euc_iso`, clippy and fmt.

**Review.** Contact marks (ISO-31) use the same tint path with their own colour.

**Built.** As above, plus `ShadowTint::new` and `with_ramps`. A factor is rounded half
away from zero and clamped to a byte, as the light pass's; one that is not finite counts as 0.
A flat texel takes the tint only in a frame's shade, never in `ChunkCache::shade_baked`: the
caches compose flat texels fresh each frame, so the frame's mark (which a live pass may change)
decides, and a baked tint could not be lifted again. Outside the Change list, one line in
`ground.rs`: `repaint_animated` clears `Texel::SHADED` on the texels it recolours, so repainted
water is shaded and tinted again. On the GPU, `fs_shade` tints a shadowed flat pixel from a copy
of the colour drawn (made only when the sun has a tint), so run it once a frame; its uniforms
grow two vec4s (`tint_flat`, `tint_ramps`). Tests: `a_tint_darkens_shadowed_flat_ground`,
`flat_texels_are_tinted_once`, `no_tint_changes_nothing`, `ramp_tint_multiplies_the_picked_step`,
`baked_flat_texels_take_the_frames_shadow_once` and `repainted_ground_is_tinted_again`
(`round5_shading_tests.rs`); `shadow_tints_match_the_cpu` (`gpu/round5_tests.rs`, exact on
lavapipe).

Still open:

- Person check (decided as built, delegated, Decision Maker, 2026-12-12, `reviews/done-sweep/sweep2-c-ruling.md` P1): the PSOs built from `passes.wgsl` (`iso.gpu.shadow`, `iso.gpu.shadow_with`,
  `iso.gpu.ao`, `iso.gpu.shade`, `iso.gpu.edges`, `iso.gpu.lights`) and from `passes.wgsl` with
  `marks.wgsl` (`iso.gpu.marks.*`) are rebuilt from new text; `iso.gpu.shade`'s bind group
  layout gains binding 7 (the colour copy).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-c-ruling.md` row 5: MARK WITH CARRY (VER-23); built in #1045 (`e7c870d2f`); retro read in that ruling; its PSO check decided there (P1); the real-GPU run carried to VER-23 (C3); on the web-storage cover: the strict `web-storage --full` at `15e8fcc03` exits 0 (`ci-logs/p4w/web-storage-full-15e8fcc03.log`; C2, met with no cover commit); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### ISO-31 A shadow direction of its own and contact marks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | ISO-30 | done |

**Goal.** Faces keep the light of the sun while shadows fall longer and flatter in their own
direction, and a small darker ellipse sits under a caster's base apart from its cast shadow.

**Read first.** ISO-04, ISO-15, ISO-16; `passes.rs` (`sun_projection`, `shadows_with`),
`bake.rs` (baked shadows).

**Change.** `shade.rs`, `passes.rs`, `bake.rs`, the GPU shadow pass.

**API.**

```rust
impl Sun { pub fn with_shadow_offset(self, per_metre: Vec2) -> Self; pub fn shadow_direction(&self) -> Vec3; } // Sun gains `pub shadow: Option<Vec2>`
pub struct ContactMark { pub base: Vec3, pub half: Vec2, pub tint: [f32; 3] }
impl ContactMark { pub fn new(base: Vec3, half: Vec2, tint: [f32; 3]) -> Self; }
impl IsoFrame { pub fn contact_marks(&mut self, proj: &IsoProjection, marks: &[ContactMark]); }
impl IsoGpuLight { pub fn set_contact_marks(&mut self, marks: &[ContactMark]); pub fn contact_marks(&self) -> &[ContactMark]; }
impl Texel { pub const CONTACT: u8 = 8; }
```

**Steps.** With `shadow` set, the shadow passes (live and baked) cast along the ground offset
`per_metre × height` instead of along the face light's direction; `light` is unchanged.
`contact_marks` multiplies the ground texels inside each ellipse (on the ground plane at the
base's height) by its tint once, on top of a cast shadow but never twice.

**Tests.** `a_shadow_offset_moves_the_shadow_and_not_the_faces`;
`baked_and_live_shadows_agree_with_an_offset`; `contact_marks_do_not_stack`; GPU match.

**Settings.** None.

**Done when.** `cargo test -p euc_iso`, clippy and fmt.

**Review.** The shadow's sun view for baked shadows is keyed by the offset, so a change re-bakes.

A note from use: a second `Sun` passed to `shadows_with` already casts in another direction while
`shade` keeps the first sun's face light. Until this WP lands, the module spec's shadows section
should say so; this WP makes it one `Sun` and bakes it.

**Built.** As above. `Sun::shadow_direction` is `(−x, −y, 1)` of the offset, or the
sun's direction without one; `sun_projection` (so every live, baked and GPU shadow pass) and
`ChunkCache::shadow_reach` cast along it, and the slope bias (ISO-40) measures θ along it, while
`Sun::light` keeps `direction`. A cache's baked shadows key on the whole `Sun`, offset included.
Contact marks: `contact_marks` flags the texels of every layer that face up, lie within a pixel
of the mark's height and inside its ellipse `Texel::CONTACT` (a change clears `SHADED`) and keeps
the marks on the frame (each call replaces them; a frame field, so `frame.rs` changes too); the
shade then multiplies such a texel by the first covering mark's tint once, in place of the
shadow's tint, so a mark never stacks on a cast shadow or another mark (a ramp texel there takes
the ambient level, as in shadow, then the tint; a flat one takes the tint with or without a
`ShadowTint`). That is the reading of "on top of a cast shadow but never twice" that matches the
game's own post pass (contact or cast, never both). On the GPU the marks ride on the light target
(`IsoGpuLight::set_contact_marks`) and `fs_shade` makes the same test per pixel from a storage
buffer (binding 9) and a seventeenth uniform vec4. Tests:
`a_shadow_offset_moves_the_shadow_and_not_the_faces`, `baked_and_live_shadows_agree_with_an_offset`
and `contact_marks_do_not_stack` (`round5_shading_tests.rs`);
`shadow_offsets_and_contact_marks_match_the_cpu` (`gpu/round5_tests.rs`, exact on lavapipe).

Still open:

- Person check (decided as built, delegated, Decision Maker, 2026-12-12, `reviews/done-sweep/sweep2-c-ruling.md` P1): the PSOs built from `passes.wgsl` (`iso.gpu.shadow`, `iso.gpu.shadow_with`,
  `iso.gpu.ao`, `iso.gpu.shade`, `iso.gpu.edges`, `iso.gpu.lights`) and from `passes.wgsl` with
  `marks.wgsl` (`iso.gpu.marks.*`) are rebuilt from new text; `iso.gpu.shade`'s bind group
  layout gains binding 9 (the contact marks).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-c-ruling.md` row 6: MARK WITH CARRY (VER-23); built in #1045 (`e7c870d2f`); retro read in that ruling; its PSO check decided there (P1); the real-GPU run carried to VER-23 (C3); on the web-storage cover: the strict `web-storage --full` at `15e8fcc03` exits 0 (`ci-logs/p4w/web-storage-full-15e8fcc03.log`; C2, met with no cover commit); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### ISO-32 Gloss and ground bounce on spheres

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | ISO-26 | done |

**Goal.** A ramp can carry a highlight (light above a level becomes a fixed colour) and a
ground bounce (the lower half of a rounded surface keeps a floor of light that grows downward),
so spheres and capsules read as round.

**Read first.** ISO-03, ISO-26; `shade.rs`.

**Change.** `shade.rs`, the GPU shade pass.

**API.**

```rust
pub struct Gloss { pub above: f32, pub color: Rgba8 }
pub struct Bounce { pub floor: f32, pub grow: f32 }
impl Gloss { pub fn new(above: f32, color: Rgba8) -> Self; }
impl Bounce { pub fn new(floor: f32, grow: f32) -> Self; pub fn level(&self, normal: Vec3) -> Option<f32>; }
impl Ramp {
    pub fn with_gloss(self, gloss: Gloss) -> Self; pub fn with_bounce(self, bounce: Bounce) -> Self;
    pub fn gloss(&self) -> Option<&Gloss>; pub fn bounce(&self) -> Option<&Bounce>;
}
```

**Steps.** Gloss: a lit level above `above` takes `color` (no dither). Bounce: a texel whose
normal points down (`n.z < 0`) keeps at least `floor + grow × (-n.z)`. Both apply after the
ambient and occlusion and before the pick.

**Tests.** `gloss_paints_the_brightest_texels`; `bounce_lifts_the_underside`;
`ramps_without_them_are_unchanged`; GPU match.

**Settings.** None.

**Done when.** `cargo test -p euc_iso`, clippy and fmt.

**Review.** Per ramp, so boxes are untouched.

**Built.** As above, plus the constructors and getters. The order in `shade`: the sun's
level, the occlusion, the grain and the game's offset, then the bounce's floor, then the gloss,
which shows only on a lit texel (not in shadow or a contact mark, ISO-31) and so never takes a
shadow tint. A gloss level or bounce that is not finite is ignored. The GPU's `fs_shade` reads
five more words a ramp (`RAMP_WORDS` 25 to 30: flags, the gloss level and colour, the bounce).
Tests: `gloss_paints_the_brightest_texels`, `bounce_lifts_the_underside` and
`ramps_without_them_are_unchanged` (`round5_shading_tests.rs`); `gloss_and_bounce_match_the_cpu`
(`gpu/round5_tests.rs`, exact on lavapipe with dither on and off).

Still open:

- Person check (decided as built, delegated, Decision Maker, 2026-12-12, `reviews/done-sweep/sweep2-c-ruling.md` P1): the PSOs built from `passes.wgsl` (`iso.gpu.shadow`, `iso.gpu.shadow_with`,
  `iso.gpu.ao`, `iso.gpu.shade`, `iso.gpu.edges`, `iso.gpu.lights`) and from `passes.wgsl` with
  `marks.wgsl` (`iso.gpu.marks.*`) are rebuilt from new text; their bind group layouts are as
  ISO-31 left them.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-c-ruling.md` row 7: MARK WITH CARRY (VER-23); built in #1045 (`e7c870d2f`); retro read in that ruling; its PSO check decided there (P1); the real-GPU run carried to VER-23 (C3); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### ISO-33 Edges that tint

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | ISO-04, ISO-13 | done |

**Goal.** Edges can darken or warm the object's own colour instead of replacing it, measure the
depth jump without the ground's own slope, and leave ground texels alone.

**Read first.** ISO-04; `passes.rs` (`EdgeStyle`, `edges`), `gpu/passes.wgsl` (`fs_edges`).

**Change.** `passes.rs`, the GPU edge pass.

**API.**

```rust
pub enum EdgeMode { Replace, Tint } // Default: Replace
pub struct EdgeStyle { /* as now */ pub mode: EdgeMode, pub outline_tint: [f32; 3], pub behind_tint: [f32; 3], pub rim_toward: Rgba8, pub rim_mix: [f32; 3], pub skip_ground: bool, pub ground_slope: f32 }
impl EdgeStyle { pub fn tinted(self) -> Self; pub fn with_ground_slope(self, proj: &IsoProjection) -> Self; }
```

**Steps.** In `Tint` mode: an object texel whose neighbour is ground or empty is multiplied by
`outline_tint`; one whose neighbour is a nearer object by `behind_tint`; a top or left texel in
front of another object is mixed toward `rim_toward` by `rim_mix` per channel. With
`skip_ground`, ground texels are never edges. The jump is measured after removing the depth the
ground's slope gives a neighbour one pixel away, so flat ground never edges. `Replace` is today's
behaviour and the default.

**Tests.** `replace_is_unchanged` (goldens); `tint_multiplies_outlines`;
`behind_tint_marks_the_farther_object`; `rims_mix_toward_the_colour`; `ground_never_edges`; GPU
match.

**Settings.** None (`iso.edge_outlines` still turns edges off).

**Done when.** `cargo test -p euc_iso`, clippy and fmt.

**Review.** `EdgeStyle::default()` draws today's edges.

**Built.** As above, with one field more than the first text: the ground's slope needs
the projection, which neither `IsoFrame::edges` nor `IsoGpuPasses::edges` takes, so
`EdgeStyle::ground_slope` holds it (the depth the ground gains a pixel row down, `cot(pitch) /
pixels a metre`), set by `with_ground_slope(proj)`, and is removed from the jumps up and down.
It and `skip_ground` apply in both modes and default to off, so `EdgeStyle::default()` draws
today's edges (the goldens hold). In `Tint`, the first that holds of: a farther neighbour that is
ground or empty (outline), a neighbour nearer by the threshold that is not ground (behind), a
farther object above or to the left (rim, so a rim is never laid against ground or open sky).
Tints and mixes round half away from zero; a factor that is not finite counts as 0. On the GPU,
`Tint` runs a new pass, `fs_edges_tint` (PSO `iso.gpu.edges_tint`), over a copy of the colour;
`Replace` keeps `fs_edges`, which reads the new flags and slope. The uniforms grow three vec4s.
Tests: `replace_is_unchanged`, `tint_multiplies_outlines`, `behind_tint_marks_the_farther_object`,
`rims_mix_toward_the_colour` and `ground_never_edges` (`round5_shading_tests.rs`);
`tinted_edges_match_the_cpu` (`gpu/round5_tests.rs`, exact on lavapipe).

Still open:

- Person check (decided as built, delegated, Decision Maker, 2026-12-12, `reviews/done-sweep/sweep2-c-ruling.md` P1): the PSO `iso.gpu.edges_tint` is new (bindings 0, 1 and 7). The PSOs built from
  `passes.wgsl` (`iso.gpu.shadow`, `iso.gpu.shadow_with`, `iso.gpu.ao`, `iso.gpu.shade`,
  `iso.gpu.edges`, `iso.gpu.lights`) and from `passes.wgsl` with `marks.wgsl`
  (`iso.gpu.marks.*`) are rebuilt from new text; their bind group layouts are as ISO-31 left
  them.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-c-ruling.md` row 8: MARK WITH CARRY (VER-23); built in #1045 (`e7c870d2f`); retro read in that ruling; its PSO check decided there (P1); the real-GPU run carried to VER-23 (C3); on the web-storage cover: the strict `web-storage --full` at `15e8fcc03` exits 0 (`ci-logs/p4w/web-storage-full-15e8fcc03.log`; C2, met with no cover commit); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### ISO-34 A follow camera on the projected map

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | ISO-01, ISO-06 | done |

**Goal.** The open-world framing comes from the engine: `FollowCamera2d`'s dead zone and easing
in screen pixels, clamped so the view never shows past the map's projected diamond (not a
screen-space box), the origin on whole pixels, and the chunks near the view baked as it moves.

**Read first.** ISO-01 (`IsoCamera`, the follow example), ISO-06 (`chunks_near`);
`euc_gameplay_topdown`'s `FollowCamera2d`.

**Change.** `projection.rs`, `bake.rs` (an example in docs only).

**API.**

```rust
impl IsoCamera {
    pub fn clamp_to_ground(&mut self, lo: Vec2, hi: Vec2, height: f32);
    pub fn ground_bounds_px(&self, lo: Vec2, hi: Vec2, height: f32) -> [Vec2; 4];
}
```

**Steps.** `clamp_to_ground` moves `center_px` the least so that the view's four corners, put on
the ground, lie inside the rectangle `lo..hi` (the map's ground bounds) seen from `height`; a view
larger than the map centres it on that axis. It runs after the follow and before the snap. The
module spec's camera section shows the whole loop with `chunks_near` and `update`.

**Tests.** `a_clamped_view_never_shows_past_the_map` (a walk round a map's edge, every corner
inside); `a_view_wider_than_the_map_centres`; `the_clamp_keeps_whole_pixels`.

**Settings.** None.

**Done when.** `cargo test -p euc_iso`, clippy and fmt.

**Review.** No new camera type: the follow stays `FollowCamera2d`.

**Built.** `IsoCamera::clamp_to_ground(lo, hi, height)` clamps the ground point under
the view's centre on each ground axis so the four corners, put on the ground at `height`, stay
in `lo..hi`, and centres an axis the view is wider than; the origin stays on whole pixels.
`ground_bounds_px` gives the map's projected diamond. The tests are in `round5_tests.rs` (the
last is `the_clamp_keeps_whole_pixel_origins`).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-c-ruling.md` row 9: MARK; built in #1045 (`e7c870d2f`); retro read in that ruling; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### ISO-35 A scene grade

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | ISO-14, ISO-13 | done |

**Goal.** Night (or any mood) as a whole-scene grade, each channel `c × mul + add`, with
emissive paints (lamp glass) and chosen paints (paper) left ungraded, under ISO-14's pools of
light.

**Read first.** ISO-14; `light.rs`, `gpu/passes.wgsl` (light pass).

**Change.** `light.rs`, the GPU light pass.

**API.**

```rust
pub struct SceneGrade { pub mul: [f32; 3], pub add: [f32; 3], pub keep: Vec<u16> }
impl SceneGrade { pub fn new(mul: [f32; 3], add: [f32; 3]) -> Self; pub fn keeping(self, codes: impl IntoIterator<Item = u16>) -> Self; pub fn is_identity(&self) -> bool; }
impl IsoLights { pub fn with_grade(self, grade: SceneGrade) -> Self; } // IsoLights gains `pub grade: Option<SceneGrade>`
```

**Steps.** `IsoFrame::light` grades every drawn texel whose paint is not in `keep` before the
pools add their light. The grade stacks after `IsoLights::ambient` (itself a per-channel
multiply): ambient keeps darkening as today, and the grade adds the offset a multiply cannot; pools then lift the graded colour toward the ungraded one in the existing
dithered bands. `add` is in bytes.

**Tests.** `a_grade_maps_each_channel`; `kept_paints_are_not_graded`;
`pools_lift_toward_the_ungraded_colour`; GPU match.

**Settings.** None.

**Done when.** `cargo test -p euc_iso`, clippy and fmt.

**Review.** A grade of `mul` 1 and `add` 0 changes nothing.

**Built.** As above, plus `SceneGrade::new`, `keeping` and `is_identity`. Each channel
of a texel is lit as before (`c × m`, `m` the brightest of the ambient and the pools), then
graded before rounding: `c × m × (mul + (1 − mul) × s) + add × (1 − s)`, `s` the strongest
pool's banded strength there. So away from the pools the grade is `(c × ambient) × mul + add`, at
a pool's full strength the texel is the ungraded lit colour, and between the bands step from one
to the other; a grade of `mul` 1 and `add` 0 is the same arithmetic as no grade (bit for bit), and
`is_daylight` counts it as daylight. A factor that is not finite counts as 1 for `mul` and 0 for
`add`. `keep` holds paint codes, so it can keep ramps (lamp glass, paper) but not one flat colour:
every flat paint shares `Texel::FLAT_PAINT`. Kept texels still take the ambient and the pools; a
game that wants them bright uses the grade, not the ambient, for its darkness. `light_rgba`
grades every pixel (a picture without depth has no paints). On the GPU, `fs_lights` does the same
with two more uniform vec4s and the kept codes in a storage buffer (binding 10). Tests:
`a_grade_maps_each_channel`, `kept_paints_are_not_graded`, `pools_lift_toward_the_ungraded_colour`
and `an_identity_grade_changes_nothing` (`round5_shading_tests.rs`); `a_scene_grade_matches_the_cpu`
(`gpu/round5_tests.rs`, exact on lavapipe).

Still open:

- Person check (decided as built, delegated, Decision Maker, 2026-12-12, `reviews/done-sweep/sweep2-c-ruling.md` P1): the PSOs built from `passes.wgsl` (`iso.gpu.shadow`, `iso.gpu.shadow_with`,
  `iso.gpu.ao`, `iso.gpu.shade`, `iso.gpu.edges`, `iso.gpu.edges_tint`, `iso.gpu.lights`) and
  from `passes.wgsl` with `marks.wgsl` (`iso.gpu.marks.*`) are rebuilt from new text;
  `iso.gpu.lights`'s bind group layout gains binding 10 (the kept paint codes).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-c-ruling.md` row 10: MARK WITH CARRY (VER-23); built in #1045 (`e7c870d2f`); retro read in that ruling; its PSO check decided there (P1); the real-GPU run carried to VER-23 (C3); on the web-storage cover: the strict `web-storage --full` at `15e8fcc03` exits 0 (`ci-logs/p4w/web-storage-full-15e8fcc03.log`; C2, met with no cover commit); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### ISO-36 Grass tufts and bending sway

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ISO-09, ISO-10, ISO-24, ISO-28 | done |

**Goal.** Ground can grow short blades whose tips bend with a rolling gust while their bases stay
put, and leaf clusters move in x and y with a reach that grows with height.

**Read first.** ISO-09, ISO-10, ISO-24, ISO-28; `frame.rs` (`Sway`, `sway_offset`), `ground.rs`,
`bake.rs` (`bake_flutter`, `compose_rows`), `gpu/chunks.rs` (`parts`, the swaying rasters).

**Change.** `frame.rs`, `ground.rs`, `bake.rs`, `gpu/chunks.rs`. No shader text, setting or
dependency.

**API.**

```rust
pub enum SwayShape { #[default] Shift, Bend, Reach }      // Sway gains `pub shape: SwayShape`
impl Sway {
    pub const fn bend(phase: u8, amplitude: u8) -> Self;
    pub const fn reach(phase: u8, amplitude: u8) -> Self;
    pub const fn with_shape(self, shape: SwayShape) -> Self;
    pub fn offset_at(&self, step: u32, level: u8) -> [i32; 2];  // whole pixels, x and y
}
pub fn sway_level(height: i32, of: i32, amplitude: u8) -> u8;
pub struct Gust { pub direction: Vec2, pub wavelength: f32 }
impl Gust { pub const fn new(direction: Vec2, wavelength: f32) -> Self;
    pub fn phase_at(&self, p: Vec2, amplitude: u8) -> u8; pub fn sway_at(&self, sway: Sway, p: Vec2) -> Sway; }
pub struct Tufts { pub share: f32, pub height: [u8; 2], pub bloom_share: f32, pub amplitude: u8,
    pub seed: u64, pub blade: Paint, pub bloom: Paint }
impl ChunkCache {
    pub fn with_tufts(self, tufts: Tufts) -> Self; pub fn tufts(&self) -> Option<&Tufts>;
    pub fn set_gust(&mut self, gust: Option<Gust>); pub fn gust(&self) -> Option<Gust>;
}
impl GpuChunkCache { /* the same four */ }
```

**Steps.**
1. Levels. A texel's level is `sway_level(height, of, amplitude)`: `amplitude × height / of`
   rounded half up, 0 at and below the base, `amplitude` at and above the top.
   `Sway::offset_at(step, level)` is, for `Shift`, the whole `sway_offset` (as ISO-09); for
   `Bend`, `offset × level / amplitude` rounded half away from zero; for `Reach`, the same in x
   and, in y, the offset a quarter period (`amplitude` steps) later times
   `level / (2 × amplitude)`, rounded toward zero. Integer only.
2. Bend and Reach draws. A draw's height is measured in screen rows between its base and its top
   (the rows of its lowest and highest points: a box's bottom and top centres, a sphere's south
   and north poles, a cylinder's base and top, a sprite's feet and top row), so a canopy's
   bottom rows stay with its trunk. Each such draw bakes alone, into one group whose rows fall
   into runs of one level. Compose fills each destination row from its run's offset away (a
   gather), so a bent primitive neither tears (no empty row) nor overlaps itself. Shift sways bake
   as before, the draws of one sway together.
3. Gust. With `set_gust`, each swaying draw's phase (`Gust::sway_at`) is moved by
   `Gust::phase_at` of its anchor, or its base, so a point a wavelength further along the wind is a
   whole cycle behind: the wave rolls across at `wavelength` per `4 × amplitude` flutter steps.
   Phases are fixed at bake, so a different gust drops the baked chunks.
4. Tufts. With `with_tufts`, `update_with_ground` grows, from every ground texel of the chunk
   that a seeded hash of its world-fixed pixel picks (`share`), a blade `height[0]..=height[1]`
   pixels tall straight up the screen, its tip painted `bloom` for a `bloom_share` of them; a
   blade texel `k` pixels up is an upright card's (depth rises as a sprite's), so props in front
   cover it and it covers what stands behind its foot, and faces up, so a ramp paint shades as
   ground does. Blades sway as `Bend` of `amplitude`, level `sway_level(k, height)`, so the ground
   under them never moves; their phase is the gust's at their foot, or hashed. They are kept in
   groups of one phase and level.
5. GPU. A bent draw's raster is drawn once and composed once a run of rows, moved by the run's
   offset under a scissor of the run's rows; tufts are grown on the CPU (the same code) and
   written into rasters of their own, one a group, each texel its own object. Reduced motion
   (ISO-28) composes every run at offset 0.

**Tests.** `tufts_tests.rs`: `bend_levels_scale_the_offset_by_height`,
`bend_keeps_the_base_still_and_moves_the_top`, `reach_grows_with_height`, `a_gust_rolls_across`,
`tufts_are_the_same_every_bake`, `blade_bases_never_move`, `reduced_motion_holds_tufts_still`,
`tufts_grow_only_on_baked_ground_and_stay_in_front_of_what_stands_behind`. `gpu/tufts_tests.rs`:
`bend_and_reach_compose_like_the_cpu` (plain and `UNDER`, with and without a gust, twelve
steps), `tufts_compose_like_the_cpu` (plain, `UNDER` and `ALL`, with and without a gust, eight
steps, and held by reduced motion), every layer asserted exactly equal to the CPU's. Earlier tests and hash goldens unchanged.

**Settings.** None.

**Done when.** `cargo test -p euc_iso`, clippy and fmt.

**Review.** Shares and heights are the game's; the engine has no default grass. A note from
use: swaying whole spheres tore tree canopies apart, so the game holds trees still; `Bend` and
`Reach` must move texels by their height within one primitive, the base never parting from the
trunk.

**Built.** As above, in `frame.rs` (`SwayShape`, `Sway::offset_at`, `sway_level`,
`Gust`), `ground.rs` (`Tufts`, the growing shared by both caches), `bake.rs` (sway groups shared
by both caches, runs of rows, the gather in `compose_rows`, `with_tufts`, `set_gust`) and
`gpu/chunks.rs` (a scissored part per run, rasters written from CPU texels). Defaults leave every
earlier output unchanged: a `Shift` sway is one run at its amplitude, and groups keep ISO-09's
order (by phase, then amplitude). On lavapipe every composed frame of the GPU tests equals the
CPU's in every layer kept: no pixel differs, and the tests assert it. A blade's depth is taken
from its foot's screen row alone (ground depth hangs only on the row), so blades whose feet share
a row tie exactly and both caches break the tie alike (the earlier group wins); with the depth
of each foot's own pixel, float noise broke those ties differently on the GPU. 214 tests in the
crate pass with the GPU tests run.

Differences from the outline, and why:
- **Height in screen rows, per draw.** Heights are rows between the draw's base and top points
  rather than each texel's world height, so the GPU needs no new shader (a run of rows is a
  scissor) and a row moves as a whole, which keeps a bent primitive free of tears. Bend and
  Reach draws bake one draw a group (each has its own base); Shift draws still share a group.
- **No `speed` in `Gust`.** The flutter step is a fixed triangle wave of `4 × amplitude` steps,
  so a wave's speed is `wavelength × iso.flutter_fps / (4 × amplitude)`: speed and wavelength
  cannot both be free. A game sets the wavelength (and the fps).
- **`Tufts::amplitude`.** Added: how far a tip sways is the game's, like the shares.
- **A bloom is a blade's tip** painted `bloom`, not a texel of its own.
- **Phases are a byte**, so above an amplitude of 63 a gust's phases wrap within 256 steps.

Person check:
- Decided (delegated, Decision Maker, 2026-12-12), `reviews/done-sweep/sweep2-c-ruling.md` P1.
- No shader text changed and no PSO added: `iso.gpu.compose` and the layered compose passes now
  set a scissor rectangle before each part (the whole frame for every part but a bent draw's
  run, and before the dynamic draws), which leaves every earlier frame as it was.
- Tuft rasters are written with `write_texture` (their colour, surface and object targets carry
  `COPY_DST`); their depth target is never drawn, as compose reads depth from the surface.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-c-ruling.md` row 11: MARK WITH CARRY (VER-23); built in #1045 (`e7c870d2f`); retro read in that ruling; its PSO check decided there (P1); the real-GPU run carried to VER-23 (C3); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### ISO-37 Frames to images without a GPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | ISO-02 | done |

**Goal.** A game's tests and agents can save what an `IsoFrame` shows, scaled by whole pixels,
as a PNG, with no GPU, window or audio, for style checks and regression shots.

**Read first.** ISO-02; `frame.rs` (`IsoFrame::rgba`); the workspace's `image` crate (PNG only).

**Change.** `frame.rs` (behind a `png` feature, off by default).

**API.**

```rust
impl IsoFrame { pub fn to_png(&mut self, scale: u32) -> Vec<u8>; }
```

**Steps.** Nearest-neighbour scale by `scale` (1 to 8), RGBA8, through the workspace's `image`
crate (PNG only). The module spec shows the loop a game uses: step its state, draw, shade, save.

**Tests.** `a_png_round_trips_the_frame`; `scaling_repeats_pixels`.

**Settings.** None.

**Done when.** `cargo test -p euc_iso --features png`, clippy and fmt.

**Review.** No new third-party crate.

**Built.** As above, behind the `png` feature (`image`, optional). The frame's paper
(ISO-39) fills empty pixels. Test: `a_png_round_trips_the_frame_and_scaling_repeats_pixels`
(`round5_tests.rs`, with `--features png`).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-c-ruling.md` row 12: MARK WITH FILING (ISO-47, as ISO-43 in the ruling); built in #1045 (`e7c870d2f`); retro read in that ruling; the png test and clippy run at `c64f120ff` in `ci-logs/dm/sweep2-c-iso37-png-c64f120ff.log` and again at `15e8fcc03` through `png::encode` in `ci-logs/dm/sweep2-d-round3-15e8fcc03.log`; the gate's png steps filed as ISO-47; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### ISO-38 Moved draws

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | ISO-02 | done |

**Goal.** A figure built as a list of draws stands on a deck, a bridge or a step without the game
rebuilding it: the same list, moved up by the surface's height. Asked for by the same game, whose
player sank into a jetty deck.

**Read first.** ISO-02, ISO-29; `frame.rs` (`Prim`, `Draw`).

**Change.** `frame.rs`.

**API.**

```rust
impl<'a> Prim<'a> { pub fn translated(self, offset: Vec3) -> Self; }
impl<'a> Draw<'a> { pub fn translated(self, offset: Vec3) -> Self; }
```

**Steps.** Every point moves by `offset`; sizes and yaw are kept; the anchor (a ground point)
moves by the offset's x and y. Where the height comes from is the game's: a collision layer that
movers and drawers both read is GAME-58's.

**Tests.** `a_translated_draw_moves_every_point_and_its_anchor` (`round5_tests.rs`).

**Settings.** None.

**Done when.** `cargo test -p euc_iso`, clippy and fmt.

**Review.** Pure functions; no allocation.

**Built.** As above.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-c-ruling.md` row 13: MARK; built in #1045 (`e7c870d2f`); retro read in that ruling; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### ISO-39 Paper round a diorama, and a fitted room camera

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | ISO-01, ISO-02 | done |

**Goal.** A room drawn as a diorama sits on paper (empty pixels take a colour, not transparency)
and a fixed camera frames it at a chosen share of the canvas, in whole pixels a metre.

**Read first.** ISO-01 (`IsoCamera`), ISO-02 (`IsoFrame::rgba`, `upload`).

**Change.** `frame.rs`, `projection.rs`.

**API.**

```rust
impl IsoFrame { pub fn set_paper(&mut self, paper: Rgba8); pub fn paper(&self) -> Rgba8; }
impl IsoCamera { pub fn fit_box(&mut self, lo: Vec3, hi: Vec3, fill: f32) -> f32; }
```

**Steps.** `rgba` (and so `upload`) gives empty texels the paper colour, transparent by default;
the texels stay empty, so picking and every pass still see nothing there. `fit_box` projects the
box's eight corners at one pixel a metre, picks the largest whole pixels a metre at which the
bounds fit `fill` of the view on both axes (at least 1), centres the view on them, and returns
the share of the view's area the bounds cover. On the GPU path the canvas pass's clear colour is
the paper already.

**Tests.** `paper_fills_empty_pixels_and_only_them`; `a_fitted_room_fills_the_view_and_is_centred`
(`round5_tests.rs`).

**Settings.** None.

**Done when.** `cargo test -p euc_iso`, clippy and fmt.

**Review.** The default (transparent) leaves `rgba` byte-identical.

**Built.** As above.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-c-ruling.md` row 14: MARK; built in #1045 (`e7c870d2f`); retro read in that ruling; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### ISO-40 Slope-scaled shadow bias

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | ISO-04, ISO-15, ISO-13 | done |

**Goal.** Walls lit at a grazing angle by a low sun take no false shadow (thin vertical stripes),
so games can keep `ShadowReceivers::All` with long shadows.

**Read first.** ISO-04, ISO-15, ISO-16; `passes.rs` (the bias of 2 pixels of the sun view, in
`shadows_with` and the baked shadows), `gpu/passes.wgsl` (`fs_shadow`).

**Change.** `shade.rs`, `passes.rs`, the GPU shadow pass and mark pass.

**API.**

```rust
impl Sun { pub fn with_slope_bias(self, k: f32) -> Self; } // Sun gains `pub slope_bias: f32`, default 0
pub const MAX_SLOPE: f32 = 8.0;
```

**Steps.** The bias becomes `(2 + k × tan θ) / sun pixels a metre`, θ the angle between the
sun and the normal of the blocker the sun's view holds, `tan θ` capped at `MAX_SLOPE`. Baked and
live shadows use the same formula. `k = 0` is today's bias and the default.

**Tests.** `a_grazing_wall_takes_no_stripes` (a wall facing +y under a low sun: no shadowed texel
on it that no caster covers, with `k` 1, and stripes with `k` 0); `slope_bias_zero_is_unchanged`
(goldens); GPU match.

**Settings.** None.

**Done when.** `cargo test -p euc_iso`, clippy and fmt.

**Review.** Contact shadows at a wall's foot still show (the bias does not detach them).

**Built.** As above, with three changes from the first text. The slope bias is on
`Sun` (`Sun::with_slope_bias`, field `slope_bias`), not `ShadowPass`: every shadow pass already
takes the sun, so the live passes (`shadows`, `shadows_with`), the CPU's baked shadows and the
GPU chunk cache's marks all read it with no new builder on either chunk cache, and a cache's
baked shadows key on it with the sun. The default is 0, not 1, so existing output and the hash
goldens do not move; a game with a low sun sets 1. θ is measured at the blocker the sun's view
holds, not at the receiver: where a surface would shadow itself the blocker is that surface, so
grazing walls lose their stripes the same, but where another caster blocks, its sunlit face is
not steep to the sun, so the bias stays small and the shadow still meets the caster's foot. At the
receiver, ground under a sun 19° up would take nearly three more sun texels and the shadow would
part from a wall's foot by about half a metre at 10 pixels a metre. A sprite (no normal) takes
no slope. Tests: `a_grazing_wall_takes_no_stripes`, `the_slope_bias_keeps_contact_shadows`,
`slope_bias_zero_is_unchanged` and `baked_and_live_shadows_take_the_same_slope_bias`
(`round5_shading_tests.rs`); `the_slope_bias_matches_the_cpu` (`gpu/round5_tests.rs`, exact on
lavapipe). A `Sun` built by struct literal adds `..Sun::default()`.

Still open:

- Person check (decided as built, delegated, Decision Maker, 2026-12-12, `reviews/done-sweep/sweep2-c-ruling.md` P1): the PSOs built from `passes.wgsl` (`iso.gpu.shadow`, `iso.gpu.shadow_with`,
  `iso.gpu.ao`, `iso.gpu.shade`, `iso.gpu.edges`, `iso.gpu.lights`) and from `passes.wgsl` with
  `marks.wgsl` (`iso.gpu.marks.shadow`, `iso.gpu.marks.decal`, `iso.gpu.marks.decal_ground`,
  `iso.gpu.marks.seed`) are rebuilt from new text (`blocked` adds the slope bias); their bind
  group layouts are unchanged.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-c-ruling.md` row 15: MARK WITH CARRY (VER-23); built in #1045 (`e7c870d2f`); retro read in that ruling; its PSO check decided there (P1); the real-GPU run carried to VER-23 (C3); on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### ISO-41 Props by chunk for a scenery source that grows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | ISO-06 | done |

**Goal.** A world laid out as the player walks feeds `ChunkCache::update_with_ground` its props
without its own index and without stale bakes. The `scenery` closure has no notion of a source
that grows: a chunk baked before the region next to it was laid out keeps showing it empty, and
props drawn past a region's edge land in a neighbour's chunk. Asked for by a game with an
endless streamed forest (TILE-15).

**Read first.** `bake.rs` (`ChunkCache::update`, `update_with_ground`, `invalidate`, the rule that
each primitive belongs to one chunk); TILE-15.

**Change.** `euc_iso/src/props.rs` (new), `lib.rs`, a test file; the iso spec, `progress.md`,
`docs/what-to-use.md`.

**API.**

```rust
pub struct ChunkProps<T> { /* props by chunk, owned by region keys, and the chunks changed */ }
impl<T> ChunkProps<T> {
    pub fn new(chunk_size: f32) -> Self;
    pub fn for_cache(cache: &ChunkCache) -> Self;
    pub fn chunk_of(&self, at: Vec2) -> ChunkKey;
    pub fn add(&mut self, region: (i32, i32), at: Vec2, prop: T) -> ChunkKey;
    pub fn remove_region(&mut self, region: (i32, i32)) -> usize;
    pub fn in_chunk(&self, key: ChunkKey) -> impl Iterator<Item = &T>;
    pub fn take_changed(&mut self) -> Vec<ChunkKey>;
    pub fn invalidate_changed(&mut self, cache: &mut ChunkCache) -> usize;
}
```

**Steps.** A prop is listed under the chunk its ground point is in, as `ChunkCache::chunk_of`
finds it; a chunk's props come in the order they were added. Adding or removing a region marks
the chunks its props are in; `invalidate_changed` invalidates them (with the shadow reach the
cache already adds) before the next update. `T` is the game's (a `Draw`, an index into its own
prop list). It lives in `euc_iso` because its keys are the cache's; it needs no projection.

**Tests.** `props_are_listed_by_chunk_and_leave_with_their_region`,
`props_added_after_a_bake_are_baked_and_dropped_ones_go` (the frame after invalidating equals a
fresh cache's).

**Settings.** None.

**Done when.** `cargo test -p euc_iso`, clippy and fmt.

**Review.** Deterministic order (`BTreeMap`, insertion order within a chunk); no change to the
cache's own behaviour.

**Built.** As above, plus `in_chunk_with_region`, `has_region`, `len`, `is_empty` and
`chunk_size`. Tests in `props_tests.rs`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-c-ruling.md` row 16: MARK; built in #1045 (`e7c870d2f`); retro read in that ruling; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

## Module rules for implementers

1. The CPU path is the reference: every GPU result is checked against it.
2. No game's art, palettes or scenes in tests; tests generate their scenes.
3. Movement, collision and pathing stay in the top-down crates; this module only projects and
   draws.

### ISO-42 Baked shading that follows the palette, and builders that keep compiling

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | ISO-22, ISO-26 | done |

**Goal.** Two traps a game met. A palette changed for a season left every chunk already baked
with the old shading until the game called `clear` (or knew of `unshade_baked`). And a new field
on `IsoShading` (ISO-26) broke every struct literal of it in the game, as `Sun`'s new fields
would. Asked for by a game that moved to a newer engine revision.

**Read first.** `bake.rs` (`ChunkCache::shade_baked`, `shaded_with`, `unshade_baked`);
`shade.rs` (`Sun`, `IsoShading`).

**Change.** `bake.rs`, `shade.rs`, `round4_tests.rs`, `round5_tests.rs`; the iso spec,
`progress.md`, `docs/what-to-use.md`.

**API.**

```rust
impl Sun {
    pub fn new(direction: Vec3) -> Self;
    pub fn with_ambient(self, ambient: f32) -> Self;
}
impl IsoShading {
    pub fn with_dither(self, dither: bool) -> Self;
    pub fn with_edge_outlines(self, on: bool) -> Self;
    pub fn with_dither_amount(self, amount: f32) -> Self;
}
```

**Steps.** The cache keeps a copy of the palette its chunks were last shaded with. Each
`shade_baked*` call compares it with the one passed (one comparison of the ramps) and, when they
differ, unshades every chunk and copies the new one, so a palette change shows on the next call
with no clear and no rebake. `#[non_exhaustive]` is not used: it would refuse
`..Default::default()` literals outside the crate too. Instead both types' docs say to build them
with the builders or with `..Default::default()`, and the builders cover every field. A
`with_dither_amount` that is not finite keeps the amount (a NaN would never compare equal and
shade every chunk on every call).

**Tests.** `shading_follows_the_sun_and_the_palette` (a changed ramp reshades every chunk with
no `unshade_baked`, the same palette again shades none, the parallel path too);
`builders_make_the_same_sun_and_shading_as_literals`.

**Settings.** None.

**Done when.** `cargo test -p euc_iso`, clippy and fmt.

**Review.** No allocation while the palette is unchanged.

**Built.** As above.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-c-ruling.md` row 17: MARK WITH FILING (ISO-47, as ISO-43 in the ruling); built in #1045 (`e7c870d2f`); retro read in that ruling; the stale sentence in shade_baked's doc (round 2 guide review E5) filed as ISO-47; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

## Sixth round of feedback (ISO-43 to ISO-46)

A game on the public engine sent four notes on the fifth round's features. Each WP is generic
and proves itself with generated scenes; where both paths draw it, the GPU matches the CPU
(module rule 1).

### ISO-43 A shadow tint of its own for the ground

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | ISO-30 | done |

**Goal.** A shadow tint strong enough to make sunlit warm ground read cool turns walls, trunks
and room walls the same hue. The ground takes a multiply of its own, and everything else keeps
`flat` and `ramps`.

**Read first.** ISO-30; `shade.rs` (`ShadeAt::shade`), `gpu/passes.wgsl` (`fs_shade`).

**Change.** `shade.rs`, `gpu/passes.rs`, `gpu/passes.wgsl`.

**API.**

```rust
impl ShadowTint {
    pub fn with_ground(self, ground: [f32; 3]) -> Self; // ShadowTint gains `pub ground: Option<[f32; 3]>`
    pub fn is_ground(t: &Texel) -> bool;
}
pub const GROUND_NORMAL_Z: i8 = 115;
```

**Steps.** At shade time a texel carries its flags and its normal, so a texel is ground when the
ground pass drew it (`Texel::GROUND`) or its normal's z is at least `GROUND_NORMAL_Z` of 127
(about 25° from up): painted ground, floor tiles drawn as boxes and box tops, never walls or
trunks. A shadowed ground texel, flat or ramp, is multiplied by `ground` in place of `flat` or
`ramps` (the ambient step still applies to a ramp). Without `ground` nothing changes. The GPU's
`fs_shade` reads the same flag and the normal's z byte, and its uniforms grow one vec4
(`tint_ground`); the ramp words do not change.

**Tests.** `a_ground_tint_takes_ground_texels_only` (ground from the ground pass and a ramp
floor of box tops, with and without `ramps`); `without_a_ground_tint_nothing_changes`;
`is_ground_reads_the_flag_and_the_normal` (`round6_tests.rs`); `ground_shadow_tints_match_the_cpu`
(`gpu/round5_tests.rs`).

**Settings.** None.

**Done when.** `cargo test -p euc_iso`, clippy and fmt.

**Review.** The default output is unchanged: the ISO-30 tests hold as they were.

**Built.** As above. A struct literal of `ShadowTint` needs the new field (or
`..ShadowTint::new(flat)`); the builders are unchanged. The GPU matches the CPU exactly on
lavapipe.

Still open:

- Person check (decided as built, delegated, Decision Maker, 2026-12-12, `reviews/done-sweep/sweep2-d-ruling.md` D1): the PSOs built from `passes.wgsl` (`iso.gpu.shadow`, `iso.gpu.shadow_with`,
  `iso.gpu.ao`, `iso.gpu.shade`, `iso.gpu.edges`, `iso.gpu.edges_tint`, `iso.gpu.lights`) and
  from `passes.wgsl` with `marks.wgsl` (`iso.gpu.marks.*`) are rebuilt from new text; the
  shared uniform block grows from 88 to 92 words.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-d-ruling.md` row 10: MARK WITH CARRY (VER-23: the parity test on a real GPU, and the look); built in #1052 (`15e8fcc03`); no PR review on record: retro read in that ruling; its PSO check decided there (D1); its GPU test also in `ci-logs/dm/sweep2-d-round3-15e8fcc03.log`; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### ISO-44 A camera clamp with overscan, or on the centre only

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | ISO-34 | done |

**Goal.** `clamp_to_ground` keeps all four view corners on the map, so a map smaller than the
view's ground footprint centres the camera and it stops following. A game may want the corners
to pass the map's edge on purpose, by a margin, or only the view's centre kept on the map.

**Read first.** ISO-34; `projection.rs` (`IsoCamera::clamp_to_ground`).

**Change.** `projection.rs`.

**API.**

```rust
pub enum ClampMode { Corners { overscan_m: f32 }, Centre }
impl IsoCamera { pub fn clamp_to_ground_with(&mut self, lo: Vec2, hi: Vec2, height: f32, mode: ClampMode); }
```

**Steps.** `Corners { overscan_m }` clamps as ISO-34 within the map grown by `overscan_m` metres
on every side, and centres an axis only where the view is wider than that; an overscan that is
not positive and finite is 0. `Centre` clamps only the ground point under the view's centre to
`lo..hi`. `clamp_to_ground` is `Corners { overscan_m: 0.0 }`, unchanged.

**Tests.** `overscan_lets_the_corners_pass_the_edge_by_the_margin`; `no_overscan_is_the_old_clamp`
(bad overscans too); `a_small_map_is_followed_with_overscan_or_on_the_centre` (`round6_tests.rs`).

**Settings.** None.

**Done when.** `cargo test -p euc_iso`, clippy and fmt.

**Review.** `clamp_to_ground` keeps its signature and its results.

**Built.** As above.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-d-ruling.md` row 11: MARK; built in #1052 (`15e8fcc03`); no PR review on record: retro read in that ruling; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### ISO-45 A frame grade without lights

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | ISO-35 | done |

**Goal.** A game that lights its frame itself, without `IsoLights`, still grades it with a
`SceneGrade`, keeping the same paints (lamp glass, paper and other kept ramps).

**Read first.** ISO-35; `light.rs`, `gpu/passes.rs` (`light_pass`).

**Change.** `light.rs`, `gpu/passes.rs`.

**API.**

```rust
impl IsoFrame { pub fn grade(&mut self, grade: &SceneGrade); }
impl IsoGpuPasses { pub fn grade(&self, frame: &mut IsoGpuFrame, grade: &SceneGrade) -> Result<(), RhiError>; }
```

**Steps.** Each channel of every drawn texel whose paint `keep` does not hold becomes
`c × mul + add`, rounded and clamped: bit for bit `IsoFrame::light` under a white ambient with no
pools. The GPU runs its light pass with exactly those lights, so no new shader. An identity grade
runs nothing.

**Tests.** `a_frame_grade_is_the_light_pass_without_lights` (non-finite factors too);
`a_frame_grade_keeps_its_paints` (`round6_tests.rs`); `a_frame_grade_matches_the_cpu`
(`gpu/round5_tests.rs`).

**Settings.** None.

**Done when.** `cargo test -p euc_iso`, clippy and fmt.

**Review.** No new pass or PSO.

**Built.** As above; exact on lavapipe.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-d-ruling.md` row 12: MARK WITH CARRY (VER-23: the parity test on a real GPU, and the look); built in #1052 (`15e8fcc03`); no PR review on record: retro read in that ruling; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### ISO-46 A PNG of any RGBA8 buffer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | ISO-37 | done |

**Goal.** A game saves what it draws outside an `IsoFrame` (a figure sheet, its own composite)
as a PNG the same way, with no GPU.

**Read first.** ISO-37; `frame.rs` (`IsoFrame::to_png`).

**Change.** `png.rs` (new, behind the `png` feature), `frame.rs`, `lib.rs`.

**API.**

```rust
pub mod png {
    pub enum PngError { Empty, Length { expected: usize, actual: usize }, TooLarge, Encode(String) }
    pub const MAX_SCALE: u32 = 8;
    pub fn encode(rgba: &[u8], width: u32, height: u32, scale: u32) -> Result<Vec<u8>, PngError>;
}
```

**Steps.** Nearest-neighbour scale by `scale` clamped to 1 to `MAX_SCALE`, RGBA8, through the
workspace's `image` crate. An empty size, a buffer that is not `width × height × 4` bytes or a
size that overflows is an error, never a panic. `IsoFrame::to_png` encodes through it, its
output unchanged (an empty frame is still one pixel of paper).

**Tests.** `encode_round_trips_any_buffer_and_scales`; `encode_refuses_empty_and_mismatched_buffers`;
`a_frames_png_goes_through_encode` (`round6_tests.rs`, with `--features png`).

**Settings.** None.

**Done when.** `cargo test -p euc_iso --features png`, clippy and fmt.

**Review.** No new third-party crate.

**Built.** As above.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-d-ruling.md` row 13: MARK; built in #1052 (`15e8fcc03`); no PR review on record: retro read in that ruling; `cargo test -p euc_iso --features png` and its clippy in `ci-logs/dm/sweep2-d-round3-15e8fcc03.log`; the gate's `png` steps are ISO-47's; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### ISO-47 euc_iso's `png` feature in the gate, and `shade_baked`'s palette sentence

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | ISO-37, ISO-42, ISO-46 | done |

**Goal.** Filed by `reviews/done-sweep/sweep2-c-ruling.md` (rows 12 and 17), as ISO-43 there,
widened by `reviews/done-sweep/sweep2-d-ruling.md` (row 13); renumbered at marking, since #1052
took ISO-43. Two loose ends of the iso work:
- `IsoFrame::to_png` (ISO-37), `png::encode` (ISO-46) and their four tests sit behind euc_iso's
  `png` feature, which no workspace crate turns on and no step of `ci/pre-merge.ron` enables, so
  the gate neither compiles nor runs them, and a regression would land unseen.
  `check-feature-tests` (BUILD-37) sees only `[[test]]` targets with `required-features`, not a
  `#[cfg(feature = "png")]` test inside the lib.
- `ChunkCache::shade_baked`'s doc (`bake.rs`, about line 810) still says to call `unshade_baked`
  after changing a ramp in the palette. Since ISO-42 a changed palette reshades by itself, as the
  same doc's first paragraph, `unshade_baked`'s doc and the guide say (round 2 guide review E5).

**Read first.** `engine/ci/pre-merge.ron` (the mono-font steps); `euc_build`'s `ci.rs` test `the_pre_merge_pipeline_reads`; `euc_iso/src/bake.rs` (`shade_baked`, `unshade_baked`); ISO-37, ISO-42 and ISO-46's Built paragraphs.

**Change.** `engine/ci/pre-merge.ron`; `engine/crates/build-ops/euc_build/src/ci.rs` (the pinned step list); `engine/crates/rendering/euc_iso/src/bake.rs` (a doc comment).

**API.** None.

**Steps.**
- Add two steps to `ci/pre-merge.ron`, beside the mono-font clippy steps:
  `(name: "clippy iso png", step: Cargo(["clippy", "-p", "euc_iso", "--features", "png", "--all-targets", "--", "-D", "warnings"]))`
  and a test step that runs the `png` tests without re-running the crate's GPU tests:
  `(name: "test iso png", step: Cargo(["test", "-p", "euc_iso", "--features", "png", "--lib", "--", "round5_tests::a_png", "round6_tests::"]))`
  (12 CPU tests, well under a second after the build; `round5_tests::` alone would also match
  `gpu::round5_tests::`). Add both names to `the_pre_merge_pipeline_reads` in `euc_build`'s
  `ci.rs` test module. The step is a qa-lead path.
- Replace the sentence in `shade_baked`'s doc with one that matches ISO-42: a changed `palette`
  reshades every baked chunk by itself; `unshade_baked` is for a changed `shade_baked_with`
  offset.
- Done by VER-51's landing `web-storage --full --update` (`reviews/p4w-pr1064-review.md`, the targets-file sign-off): the comments now list `iso.gpu.shade#92102f`, `iso.gpu.lights#6aef2d` and `iso.gpu.edges_tint#66c05c`, so nothing is left of this bullet. It read: refresh `ci/web-storage-targets.ron`'s comments, which still list the old iso hashes
  (`iso.gpu.shade#c976ba`, `iso.gpu.lights#1345c5`) and lack `iso.gpu.edges_tint#66c05c`, from a
  strict `web-storage --full` (`ci-logs/p4w/web-storage-full-15e8fcc03.log` passed at
  `15e8fcc03`; `reviews/done-sweep/sweep2-brief.md`, third note). A protected file: qa-lead.

**Tests.** None new: the steps run `a_png_round_trips_the_frame_and_scaling_repeats_pixels`,
`encode_round_trips_any_buffer_and_scales`, `encode_refuses_empty_and_mismatched_buffers` and
`a_frames_png_goes_through_encode`.

**Settings.** None.

**Done when.** `cargo test -p euc_build` (the pinned step list), `cargo run -p xtask -- ci` with
the two new steps run, and `cargo doc -p euc_iso` clean. The targeted gate follows the reader
table: a `pre-merge.ron` change runs `cargo test -p euc_build`.

**Review.** The test step runs only the CPU `png` tests (no GPU test twice); the step names match the pinned list; `pre-merge.ron` is a qa-lead path.

**Spec.** [rendering/iso.md](../../modules/rendering/iso.md).

**Built (review).** `engine/ci/pre-merge.ron` gains `clippy iso png` (after the mono-font clippy steps) and `test iso png` (after the panel sample test), both pinned in `the_pre_merge_pipeline_reads`. The test step runs 12 CPU tests in 0.1 s (`round5_tests::a_png_round_trips_the_frame_and_scaling_repeats_pixels` and the eleven `round6_tests`, the four PNG tests among them) and no GPU test. `shade_baked`'s doc now says a changed palette reshades every baked chunk by itself and `unshade_baked` is for a changed `shade_baked_with` offset. `pre-merge.ron` is a qa-lead path.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-15): `reviews/done-sweep/sweep8-ruling.md` row 19: MARK; built in #1078 (`29934cdd2`). Retro read, with the delegated qa-lead sign-off on `ci/pre-merge.ron`: its two steps are the WP's text. Main's ci ran `clippy iso png` and `test iso png` (12 CPU tests, the four PNG tests among them, no GPU test) and its rustdoc step; `the_pre_merge_pipeline_reads` passes. Base: main `2b25b29c7`'s full `xtask ci` (`ci-logs/dm/main-2b25b29c-full-ci.log`: all 60 pre-merge steps at that commit and tree, resumed once after the container's 2-hour limit, parallel on the 1.4.304 validation layer with 0 SIGSEGV and 0 VUID; `ci ok`, exit 0; Miri not installed and not required for this WP). Every dependency is `done`.
