# Isometric style

`euc_iso` draws an isometric or dimetric pixel scene on the CPU into an `IsoFrame` (with a GPU
path, `IsoGpu`, checked against it). It has the knobs a lit pixel-art style needs: ramps and
dither, sun shadows, edges, ambient occlusion, point lights, sway, grain and baked chunks. Look
here, and in the Drawing table of [What to use for X](../what-to-use.md#drawing), before writing a
post pass of your own.

## A frame

```rust
let proj = cam.view_projection();                 // Camera page
let mut frame = IsoFrame::new(320, 180);
cache.update(&proj, [320, 180], 1, |key, out| scenery_for(key, out)); // bake chunks in view
cache.shade_baked(&palette, &sun, &shading);      // after every update
cache.compose(&mut frame, &proj);
frame.draw(&proj, &moving_draws);                 // figures, props that move
frame.shadows(&proj, &sun, &casters);
frame.shade(&proj, &palette, &sun, &shading);     // ramp texels to colours
frame.edges(&shading, &EdgeStyle::default());
frame.upload(canvas, streaming_texture)?;         // a canvas texture of the frame's size
```

The `_parallel` forms (`draw_parallel`, `compose_parallel`, `shade_parallel`) take the client's
job pool (`client.jobs()`). A browser build is single-threaded, so there they run on the page's
thread.

## The knobs

| Look | Use |
|---|---|
| Ramp colours from the style's formula (scale, then mix toward a colour) | `Ramp::from_recipe(base, &[RampStep::new(scale, toward, mix), ..])` |
| Softer dither for the whole scene | `IsoShading { dither_amount: 0.7, ..IsoShading::default() }`, or the `iso.dither_amount` setting (1 is a full step, 0 rounds) |
| Dither per ramp (rounded shapes vs boxes) | `Ramp::with_dither(amount)` |
| People and creatures that read as solid | `Ramp::solid()` (no dither, never the darkest step); `with_lowest_step(k)` for another floor |
| A game's own per-texel offset on top | `IsoFrame::shade_with` and `ChunkCache::shade_baked_with` with the same callback |
| Planks, tiles, bark | `Ramp::with_grain` and `Grain` |
| Shadows only on the ground; static shadows baked | `shadows_with` with `ShadowPass` and `ShadowReceivers::Ground`; `ChunkCache::with_baked_shadows`, then `ShadowPass::keeping` for movers |
| A shadow direction apart from the face light | A different `Sun` for `shadows_with` than for `shade`; live shadows only, not baked ones, until ISO-31 |
| Outlines and rims | `IsoFrame::edges` with an `EdgeStyle` |
| Night: ambient colour and pools of light | `IsoLights` with `PointLight`s, `IsoFrame::light` |
| Leaves and grass that sway, held still for reduced motion | `Draw::with_sway`, `ChunkCache::set_flutter_time`; `ChunkCache::apply_setting("ui.reduced_motion", ..)` or `set_reduced_motion` |
| Figures at another size | `Draw::scaled_about(pivot, k)` |
| Roofs thinning round the player, silhouettes through walls | `IsoFrame::cut_near`, `IsoFrame::xray` |
| Textured or moving ground | `IsoFrame::draw_ground` with `GroundPaint`; `repaint_animated` |

Two things that catch games out:

- **A palette change does not reshade baked chunks by itself.** After you change a ramp (a new
  season, a night palette), call `ChunkCache::unshade_baked` before the next `shade_baked`.
- **`IsoShading` grows fields.** Write struct literals with `..IsoShading::default()`, so a new
  field does not break your build.

## Not built yet

Filed from game feedback, mostly P4: ISO-30 shadow tint on flat-painted ground, ISO-31 contact
shadows, ISO-32 gloss and ground bounce, ISO-33 edges that tint instead of replace, ISO-35 a
night grade that keeps chosen paints, ISO-36 grass tufts and sway that bends by height, ISO-37
`IsoFrame::to_png`, and, filed in round 2 (PR #1045), ISO-40 a slope-scaled shadow bias (acne on
walls under a low sun). Check each one's status at your pin before writing a post pass for it.
