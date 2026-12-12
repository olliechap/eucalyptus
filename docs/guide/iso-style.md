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

Rows for shadow offset and tint, contact marks, slope bias, gloss and bounce, tinted edges,
the scene grade, bend and reach, gusts, tufts and `Draw::translated` are round 2: built on `main`
at `e7c870d`, at `review` (a person has not marked them done yet).

| Look | Use |
|---|---|
| Ramp colours from the style's formula (scale, then mix toward a colour) | `Ramp::from_recipe(base, &[RampStep::new(scale, toward, mix), ..])` |
| Softer dither for the whole scene | `IsoShading::default().with_dither_amount(0.7)`, or the `iso.dither_amount` setting (1 is a full step, 0 rounds) |
| Dither per ramp (rounded shapes vs boxes) | `Ramp::with_dither(amount)` |
| People and creatures that read as solid | `Ramp::solid()` (no dither, never the darkest step); `with_lowest_step(k)` for another floor |
| A game's own per-texel offset on top | `IsoFrame::shade_with` and `ChunkCache::shade_baked_with` with the same callback |
| Planks, tiles, bark | `Ramp::with_grain` and `Grain` |
| Shadows only on the ground; static shadows baked | `shadows_with` with `ShadowPass` and `ShadowReceivers::Ground`; `ChunkCache::with_baked_shadows`, then `ShadowPass::keeping` for movers |
| Shadows longer or flatter than the face light | `Sun::with_shadow_offset(per_metre)` (live and baked) |
| A dark spot under each caster | `IsoFrame::contact_marks` with `ContactMark`s (`IsoGpuLight::set_contact_marks` on the GPU) |
| Coloured shadows; shadows on flat ground and flat props | `Sun::with_tint(ShadowTint::new(rgb))`; `ShadowTint::with_ramps` to tint ramp texels too |
| A cool ground shadow that leaves walls and trunks their own hue (at `review`) | `ShadowTint::with_ground(rgb)`: ground-pass texels and up-facing ones take it |
| Long shadows from a low sun without stripes on the walls it grazes | `Sun::with_slope_bias(1.0)` |
| Spheres and capsules that read as round | `Ramp::with_gloss(Gloss::new(level, colour))` for a glint, `Ramp::with_bounce(Bounce::new(floor, grow))` for light bounced on the underside |
| Outlines and rims | `IsoFrame::edges` with an `EdgeStyle` |
| Edges that darken or warm an object's own colour, never on the ground | `EdgeStyle::default().tinted()` with `outline_tint`, `behind_tint`, `rim_toward`, `rim_mix`; `skip_ground`, `with_ground_slope(proj)` |
| Night: ambient colour and pools of light | `IsoLights` with `PointLight`s, `IsoFrame::light` |
| A night or mood grade over the whole scene, with lamp glass left bright | `IsoLights::with_grade(SceneGrade::new(mul, add).keeping([lamp_ramp_code]))` |
| The same grade when the game lights the frame itself (at `review`) | `IsoFrame::grade(&grade)`; `IsoGpuPasses::grade` on the GPU |
| Leaves and grass that sway, held still for reduced motion | `Draw::with_sway`, `ChunkCache::set_flutter_time`; `ChunkCache::apply_setting("ui.reduced_motion", ..)` or `set_reduced_motion` |
| Canopies and stalks that bend from their base, in a rolling gust | `Sway::bend` or `Sway::reach`; `ChunkCache::set_gust(Some(Gust::new(direction, wavelength)))` |
| Grass tufts on baked ground | `ChunkCache::with_tufts(Tufts { .. })` (or `GpuChunkCache`'s), baked with `update_with_ground` |
| Figures at another size | `Draw::scaled_about(pivot, k)` |
| A figure standing on a deck or step | `Draw::translated(Vec3::new(0.0, 0.0, height))` |
| Empty pixels in a paper colour (a room on paper) | `IsoFrame::set_paper(colour)` ([Places](places.md#diorama-rooms)) |
| Roofs thinning round the player, silhouettes through walls | `IsoFrame::cut_near`, `IsoFrame::xray` |
| Textured or moving ground | `IsoFrame::draw_ground` with `GroundPaint`; `repaint_animated` |

Two things that catch games out:

- **Baked chunks follow the palette, not your own offset.** Pass the new `Palette` to
  `ChunkCache::shade_baked` (a season, a night palette) and it shades every chunk again by itself.
  A `shade_baked_with` offset cannot be compared, so after changing what it returns, call
  `ChunkCache::unshade_baked` before the next shade.
- **`Sun` and `IsoShading` grow fields.** Build them with `Sun::new(dir).with_ambient(..)` and
  `IsoShading::default().with_*(..)`, or end a literal with `..Default::default()`, so a new
  field does not break your build ([games.md](../games.md#depend-on-the-engine)).
