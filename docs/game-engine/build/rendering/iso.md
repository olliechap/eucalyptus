# Isometric pixel rendering build spec (`euc_iso`)

| | |
|---|---|
| Module spec | [rendering/iso.md](../../modules/rendering/iso.md) |
| Crates | `euc_iso` (L3, not created yet) |
| Level now | — |
| Next level | v1 in P3c (2D games), Ollie 2026-11-07 |
| Checked against | `main` at `33ddbfb` |

## Where the code stands

- Nothing is built. A 2D isometric game in its own repository has a working CPU version of most
  of v1 (projection, primitives with depth, ramps, dither, shadows, edges, bone figures, chunk
  baking); its feedback of 2026-11-07 is the source of these WPs. The engine takes no code or
  content from it: each WP builds from the spec and proves itself with generated scenes.
- **Missing:** everything below.

These are outline WPs: expand each against the code before it starts.

## Work packages

### ISO-01 Crate, projection, picking and camera

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | MATH-09 | todo |

**Scope.** Create `crates/rendering/euc_iso` (L3, a row in `engine/layers.ron` with the peer edge
to `euc_renderer`, `ships` on the client side, no world features). Add `IsoProjection`
(yaw, pitch, pixels a metre, origin) with `world_to_screen`, `depth` and `screen_to_plane(pixel,
height)`, and `IsoCamera`, which follows a target in screen pixels through `FollowCamera2d`.
Tests: round trips `screen_to_plane(world_to_screen(p), p.z) == p.xy` within a pixel across
yaws and pitches, the classic 2:1 dimetric preset, a ray through the cursor at a given height
passes within half a pixel of it, deterministic results in strict mode.

**Spec.** The iso module spec's projection item; `euc_gameplay_topdown::FollowCamera2d`.

### ISO-02 CPU primitives with depth

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-01, REND-27, KERN-21 | todo |

**Scope.** `IsoFrame` (colour, depth and a coarse normal at canvas size) and `draw` for boxes,
spheres, capsules, cylinders, roofs and upright sprites, rasterised analytically per pixel with a
depth test, split by rows over `parallel_for`, and `upload` into a streaming canvas texture.
Tests: goldens of a generated scene; overlapping primitives sort per pixel; identical output in
every kernel mode; a 480×270 frame of 500 primitives under an `euc_verify` budget.

**Spec.** The iso module spec's primitives item and design.

### ISO-03 Ramps and dither

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | ISO-02 | todo |

**Scope.** `Ramp` (a few colour steps, built by hand or generated with a hue shift toward warm
lights and cool shadows) and shading from the coarse normal and a sun direction into ramp steps,
with a 4×4 Bayer dither between steps (`iso.dither`, made live). Tests: generated ramps are
monotonic in lightness; dither patterns are stable as the camera moves by whole pixels.

**Spec.** The iso module spec's shading item; `iso.settings.ron`.

### ISO-04 Shadows, edges and ambient occlusion

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-03 | todo |

**Scope.** Long hard shadows from one sun direction (casters projected onto the ground and onto
other primitives through the depth buffer), depth-edge outlines and rims (`iso.edge_outlines`,
made live), and a cheap ambient occlusion from depth differences. Tests: goldens of a generated
scene with each pass on and off.

**Spec.** The iso module spec's shading item.

### ISO-05 Figures from bones

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-02 | todo |

**Scope.** A small rig (bones with lengths and primitives attached) posed per frame from keyed
poses, drawn as ISO-02 primitives, so one rig gives every facing; timed notifies on clips (a
swing's landing frame). Decide first, in the spec's Open question, whether to share
`euc_animation`'s skeleton and notifies. Tests: posed bone positions; notifies fire once on
their frame at any frame rate.

**Spec.** The iso module spec's figures item and Open questions; the animation spec's notifies.

### ISO-06 Chunk baking

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | M | ISO-04 | todo |

**Scope.** Static scenery drawn once per world chunk into cached colour and depth rasters the
first time a chunk comes near the view, kept (with a memory budget and eviction), and composed
each frame with dynamic primitives depth-tested against the cached depth. Drawing an
exploration mask (TILE-08) over it as a dither. Tests: a baked frame equals a fully redrawn one
texel for texel; eviction under budget; a mask hides unseen ground.

**Spec.** The iso module spec's baking item; TILE-08.

### ISO-07 GPU path

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | L | ISO-06 | todo |

**Scope.** The same frame on the GPU, checked against the CPU reference, once the module spec's
Open question on how is decided by a person. Split before it starts.

**Spec.** The iso module spec's design and Open questions.

## Module rules for implementers

1. The CPU path is the reference: every GPU result is checked against it.
2. No game's art, palettes or scenes in tests; tests generate their scenes.
3. Movement, collision and pathing stay in the top-down crates; this module only projects and
   draws.
