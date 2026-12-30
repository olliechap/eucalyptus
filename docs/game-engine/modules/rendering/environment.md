# Environment rendering (`euc_env_render`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-17 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | rendering |
| Layer | L3 World and systems |
| Crate(s) | `euc_env_render` (GPU rendering, `client`), `euc_env_water` (CPU water surface model and `WaterQuery`; no renderer dependency, builds for `server`), `euc_env_render_cook` (ocean spectra, cloud noise bake; `tools`) |
| Depends on | [renderer](renderer.md), [lighting-gi](lighting-gi.md), [materials-shaders](materials-shaders.md), [time-weather](../world/time-weather.md), [world-partition](../world/world-partition.md) (peer: cells, `OriginShift`), [terrain-foliage](../world/terrain-foliage.md) (cook: heightfield; `euc_env_water`: the ground under water as its bed, rivers from its river splines), [asset-pipeline](../assets/asset-pipeline.md) (cook processors), core/* |
| Used by | [vehicles](../simulation/vehicles.md) (`WaterQuery`), [gameplay-framework](../gameplay/gameplay-framework.md) (`WaterQuery` for swimming), [vfx](vfx.md) (water splashes, rain), [audio-engine](../audio/audio-engine.md) (`Underwater` from `euc_env_water`), [post-upscaling](post-upscaling.md), world-editor (studio) |
| Phase first needed | P2 (stub sky, height fog, wind from time-weather's stub `WindField`), v1 by P4 (sky, clouds, fog, dust), v2 by P5 (water, rain), v3 by P7 |
| Status | Design |

## Implementation status

**Done.** Analytic sky colour and height fog. Wind comes from time-weather's `WindField`: `wind_at` samples it, and `WindVolume` fills a camera-centred grid of wind and gust values on the CPU.

`EnvironmentFeature` draws the analytic sky and height fog on the GPU in one fullscreen pass, `env.sky_fog`, on the lit HDR at the Lighting insertion point. It declares that it modifies the lit HDR there, so the renderer builds it after lighting's resolve in whatever order the two were added. Where nothing was drawn it writes the sky: the `sky_rgb` colour at the zenith, whiter toward the horizon, a glow around the sun, dimmer ground below the horizon, and the sun disc at lux over its solid angle, clamped to 60000 nits for half floats. Over geometry it blends fog by the existing density profile integrated along the view ray, which is `fog_amount` for a level ray. The fog colour is the horizon sky in the view's direction. `sky_radiance`, `fog_amount_ray` and `composite` in `sky` are the CPU references, and the GPU tests match them. The sun is lighting's `lighting.sun` uniform when lighting is in the graph, else `EnvironmentHandle::set_sun`. The sky's brightness and tint follow `AnalyticSky::brightness`, not a fixed level. `SkyBrightness::Sun` (the default) is 0.08 nits per lux of the sun, so a 100 000 lux sun gives an 8 000 nit sky that dims as the sun sets. `Hemispheres` matches two radiances: the sky's cosine-weighted average over each hemisphere equals them, per channel, and the gradient, glow and sun disc stay. `Lighting` reads lighting's sky light every frame (a `SkyLight` component, else `LightingHandle::set_sky`, through `LightingHandle::sky_radiance`) and draws it as `Hemispheres`. In `Sun` and `Hemispheres`, `EnvironmentFeature::with_lighting` hands lighting the sky's two-hemisphere ambient through `set_sky`; in `Lighting` it leaves lighting's sky alone. `AnalyticSky::ambient`, when set, is the brightness of the sky lighting gets instead, with the same shape, so a game can draw a sky that reads bluer through the tonemapper than the sky that lights its shadows. On lavapipe the pass takes about 0.16 ms for a 64 by 64 view; this is not a budget.

How a game turns the sky on and feeds it:

1. Add `LightingFeature` to the renderer, then `EnvironmentFeature::new().with_lighting(lighting.handle())`, and keep `EnvironmentFeature::handle()`. The sky draws wherever nothing else was drawn; `EnvironmentHandle::show_sky(false)` turns it off.
2. Give lighting a directional light for the sun. Its direction, colour, angular size and lux set the sky's gradient, glow, disc and, in `Sun`, its brightness. Without lighting, call `EnvironmentHandle::set_sun`.
3. Pick the brightness. A game that sets its own `SkyLight`, per round or per time of day, sets `brightness: SkyBrightness::Lighting` with `EnvironmentHandle::set_sky`, and the drawn sky then matches the ambient surfaces receive. A game that wants the sky to light the scene keeps `Sun`, and lighting gets the matching ambient.
4. Set height fog with `EnvironmentHandle::set_fog`; `FogSettings { enabled: false, .. }` turns it off. The fog colour follows the sky's brightness too.

5. Settings (ENV-01): `r.env.fog_far_m` stops fog accumulating that far from the camera, over the sky too; `EnvironmentHandle::set_competitive(true)` caps the fog density at `r.env.competitive_max_extinction`; and `r.env.debug_view` shows `fog_media` (the fog amount as grey) or `fog_inscatter` (the fog colour), while its cloud, atmosphere and water views draw nothing until those exist. The first two are live; the debug view is a Session setting, which stays without `live` like the renderer's.
6. The wind volume on the GPU: `WindTexture` is a 3D `Rgba32Float` texture of `WindVolume`'s texels (`[x, y, z, gust]`, read with `textureLoad`). Give the feature a rebuilt volume with `EnvironmentHandle::set_wind`; it uploads in the next prepare, into the same texture while the size holds, and `EnvironmentHandle::wind_texture` returns it. With `EnvironmentHandle::follow_world_wind(Some(WorldWind { .. }))` the feature builds the volume itself each frame (ENV-12, done): it copies the world's `WindField` and the `WorldClock`'s game time in extract, samples the field around the main view and uploads it, so a field that follows the weather brings the weather's prevailing wind and each region's speed and gust factors to the GPU; `EnvironmentHandle::wind_bounds` gives the volume's corner and extent for VFX. The followed volume is evaluated on the GPU by default (ENV-13, done): from `WindField::frame`, `env.wind` runs the field's `sample` at every texel straight into the texture (the SplitMix64 lattice hash on pairs of `u32`, lattice coordinates split into exact integer parts so far worlds and long-travelled gusts keep their precision), so the specified 128 × 16 × 128 volume costs the CPU nothing; it matches `WindVolume::rebuild` within 1e-3 relative. `EnvironmentHandle::set_wind_on_gpu(false)` rebuilds it on the CPU instead (about 40 ms a frame at that size), bit for bit.

Geometry drawn far out to stand in for the sky hides it. The scale is worked out on the CPU from the last frame's sun, so it trails a moving sun by one frame.

**The atmosphere (ENV-03, done).** `EnvironmentHandle::set_atmosphere(Some(AtmosphereSky))` swaps the analytic sky for the Hillaire 2020 atmosphere; `None` goes back, and the analytic sky stays the default. The game hands the frame's sky over with `set_sky_inputs(SkyInputs::from_weather(&celestial, &weather, snow_cover))`: the sun and moon directions lifted by refraction, the moon's phase, the pole and sidereal angle for the stars, haze from humidity (fog and dust went to the volumetric fog in ENV-05), cloud cover and snow cover. `euc_weather` gained nothing.

- **The tables.** Four compute passes write `Rgba16Float` textures. The transmittance table (256 × 64, Bruneton's mapping, 40 steps that integrate each exponential layer exactly within a step) and the multi-scattering table (32 × 32, 64 directions of 20 steps) depend on the medium alone and are baked outside the graph when a parameter moves by more than 0.5%. The sky-view table (192 × 108) is per view: Hillaire's elevation mapping about the horizon, and azimuth both ways about the sun with more texels near it, because the moon breaks the left-right symmetry his mapping uses. It is baked when a light moves 0.1°, the medium was baked, the lights' brightness changes or the eye's altitude changes by a metre or half a percent. The aerial-perspective volume (32³, a 3D texture, slices spaced on the square of the distance out to `r.env.aerial_far_km`) is baked every frame in the same `env.atmosphere` pass. `EnvironmentHandle::atmosphere_outputs(view)` returns the four textures for other features.
- **The sky pass.** `env.sky_fog` reads the sky-view table where nothing was drawn, adds the lit ground below the horizon, the sun disc (limb darkened, through the transmittance table, scaled under the half-float limit with its hue held, so it reddens as it sets) and the moon disc (a sphere lit from the sun's side, so its phase is the one `CelestialState` gives, plus earthshine). Over geometry it applies aerial perspective and then the height fog in one premultiplied blend; the fog's colour is the table's horizon. The sun and the moon both light the atmosphere, so a moonlit night has a dim blue sky.
- **Stars.** `env.stars` draws one two-pixel quad a star from a storage buffer, turned by `star_basis(pole, sidereal angle)`, dimmed by the transmittance table, the cloud cover and the fog, with its illuminance from its magnitude and its colour from B-V, on sky pixels only. A star's light is spread so the pixels it touches sum to its illuminance wherever it falls. The engine ships no catalogue: `StarCatalogue::procedural` makes a sky with the naked-eye sky's counts by magnitude (9,110 stars by default), and `StarCatalogue::from_bytes` reads a game's own.
- **Lighting.** `ground_light(&sky, &inputs, altitude_m)` is the sun's light on the ground through the air (about 100,000 lux and near white overhead, a few thousand to a few tens of thousands and red at five degrees), or the moon's when it gives more; a game sets lighting's directional light from it. In the atmosphere model the feature does not take the sun from lighting, and feeds lighting's sky light only through the sky light capture.
- **Sky light capture (ENV-04, done).** `EnvironmentHandle::set_sky_capture(true)` (off by default) makes `env.sky_capture` project the main view's sky, as the sky pass draws it without the sun and moon discs, onto L2 spherical harmonics (`SkySh`) whenever its sky-view table is baked: 1,024 directions of a spherical Fibonacci set, read from the sky-view table, summed per workgroup on the GPU. The feature reads the sums back without waiting, keeps them (`sky_sh`) and hands lighting `SkyLight` with the capture's two hemispheres (`SkySh::hemispheres`, the cosine-weighted mean radiance above and below the horizon). `capture_sky` is the CPU reference. The 128² cubemap and lighting reading the SH itself are ENV-14.
- **Sky cubemap and lighting reading the SH (ENV-14, done).** With sky capture on, `env.sky_cubemap` draws the same sky into a 128² cube (`Rgba16Float`, eight mips), one face a frame after each sky-view bake and nothing while the sky holds still: mip 0 is the sky at the texel's direction, mip m its GGX prefilter at roughness m / 7 (64 Hammersley samples of the sky-view table, the split-sum approximation). `capture::prefilter_sky` and `sky_cube_texel` are the CPU twin and `cube_face_direction` the GPU's face convention. Once all six faces are drawn, `EnvironmentHandle::sky_cubemap` offers it and the feature hands lighting the cube (`LightingHandle::set_sky_cubemap`) and, with every capture, the SH (`set_sky_sh`) beside the hemispheres, so ambient light follows the sky's direction and reflections show its gradient.
- **CPU references.** `atmosphere.rs` holds the model in `f64`: `AtmosphereLuts`, `sky_luminance`, `sky_view_texel`, `aerial_perspective`, `atmosphere_radiance`. The GPU tables match them within 2 to 5%, sky pixels within 6%, aerial perspective within 10%. A scattering-only atmosphere over a black ground conserves energy within 5%.
- **Settings.** `r.env.sky_view_steps`, `r.env.aerial_perspective` and `r.env.aerial_far_km` are live, and `r.env.debug_view` has `atmosphere_luts`.
- **Limits.** The eye is kept inside the atmosphere: views from space are not handled. A disc smaller than a pixel is point sampled, so at very low resolutions the sun or moon can fall between pixel centres. Aerial perspective is not shadowed by terrain or clouds. There is no airglow, so a moonless night sky is black between the stars. No GPU timing was measured: the tests run on lavapipe only.

**Volumetric fog and dust (ENV-05, done).** `EnvironmentHandle::set_fog_media(Some(FogMedia))` makes fog volumetric; `None` (the default) keeps the analytic height fog. `FogMedia` is a height layer (extinction per metre under `base_y_m`, thinning over `scale_height_m`) with an albedo, a Henyey-Greenstein anisotropy and value noise that drifts by `noise_offset_m`; `FogMedia::from_weather(&weather, ground_y, wind, t)` maps `fog_density` 1 to 50 m visibility (white droplets in a 60 m layer, or a sandstorm's tan dust in a 400 m one) and drifts its noise with the wind. `set_fog_volumes` adds up to 64 `FogVolume` boxes and spheres with their own extinction, albedo, emission and falloff.
- **The volume.** Per perspective view, a froxel grid of 16-pixel tiles and `r.env.fog_slices` slices spaced on the square of the view depth to `r.env.fog_far_m`. `env.fog_light` (compute) samples the medium at each froxel's centre, relative to the GPU scene's origin, and lights it by the renderer's forward-lighting contract as a translucent surface is lit: directional light 0 through lighting's cascades (`fwd_sun_shadow`), the other directional lights, the local lights in lighting's froxel at the point (`fwd_froxel`; the fog culls no light itself), and the probes' mean radiance where they cover the point, else the sky's. `env.fog_integrate` marches each column front to back, each slice's step integrated exactly for a constant medium (materials' MAT-16 step). `env.fog_apply` lays the in-scatter and transmittance at each pixel's depth (the sky's at `r.env.fog_far_m`) over the sky, the aerial perspective and the stars, premultiplied; the analytic height fog is off meanwhile. The competitive cap clamps the volume's extinction; the `fog_media` and `fog_inscatter` debug views show it. `EnvironmentHandle::fog_outputs(view)` returns the grid and both `Rgba16Float` volumes.
- **Freeing a view's fog (ENV-29, done).** Turning the media off (`set_fog_media(None)`) destroys every view's fog volumes and buffers, through one `FogView::destroy` that a grid resize uses too. A view absent from a frame keeps its fog until the renderer's grace frees it (REND-50, below), so a view drawn only on some frames keeps its volumes and history. Toggling the media leaves the device's live textures and buffers where they started.
- **Weather.** `SkyInputs::from_weather` no longer adds fog to the atmosphere's haze: humidity thickens the aerosols, and fog and dust are the volume's medium.
- **CPU twin.** `fog.rs`: `medium_at`, `lit_point` (sun and ambient, no shadow), `integrate_column`, `FroxelGrid`. GPU tests match it froxel for froxel, match the closed form of a uniform fog over a wall within 2%, leave the atmosphere's image unchanged with an empty medium, and keep a sealed room under 1% of the open air's in-scatter with the sun overhead.
- **Volume materials (ENV-15, done).** A `FogVolume` may name a Volume-domain material instance (`FogVolume::material`); with `EnvironmentFeature::with_materials(runtime)` the fog registers its inject stage, `env_fog_inject` (a materials `VolumeStage`), the first frame one appears. Inside `env.fog_light`, each material volume is dispatched with its own pipeline (or `standard.volume` while it compiles) over the froxels it can cover (`FroxelGrid::volume_range`), adding `mat_volume_medium` at each froxel's centre, weighted by the volume's falloff, to a per-view accumulator of packed halves; the light dispatch then adds the accumulator to the froxel's own medium and lights the sum once. `medium_at_with` is the twin. Without a runtime, or for an id that names no Volume instance, a volume keeps its own medium.
- **Temporal fog (ENV-17, done).** With `r.env.fog_temporal` on (the default; off at Low), `env.fog_light` samples each froxel at a point jittered inside it (`fog_jitter`: Halton bases 2 and 3 across the tile, 5 along the slice, over 16 frames; the inject stage uses the same point), reprojects the froxel's centre through last frame's camera into the view's history (a render-graph history pair, a `Rgba16Float` 2D array with a layer a slice, read with a trilinear filter of eight loads) and keeps 90% of it. History is rejected where the centre was outside last frame's grid or behind its eye, and where the froxel's extinction or scattered light changed by more than 8 times either way; it is dropped on the view's first frame, after a camera cut (`Renderer::reset_history`), a resize, a skipped frame or a new `r.env.fog_far_m`. The renderer's last-frame camera is made relative to this frame's scene origin, so an origin shift costs nothing. `FogOutputs` reports the frame's jitter and whether history was blended. Off, the passes are ENV-05's to the bit (checked against the previous code's lit and integrated volumes on lavapipe). Twins: `FroxelGrid::froxel_point`, `FroxelGrid::froxel_coord`, `temporal_blend`.
- **Fog on translucent surfaces and particles (ENV-19, done).** Each view's integrated volume is published under the renderer's forward-fog names (`forward.fog_volume`, with its grid in the `forward.fog` uniform), and everything in the translucency queue takes the fog between the eye and its own depth: glass, Translucent-domain materials and every particle (lit or not, any blend) return `fwd_fog_apply` of their premultiplied colour, `(T·c + a·S, a)`, from the renderer's contract at group 2 bindings 10..=12. `env.fog_apply` reads the volume through the same `fwd_fog_at`, so an opaque and a translucent surface at one depth take one fog (a black opaque pane at 20 m matched a wall at 20 m within the half-float error at every pixel on lavapipe). Without volumetric fog nothing is published and the function returns its input: glass and particles draw as before, bit for bit.
- **Smoke in the fog (ENV-18, done).** With `r.env.fog_smoke` on (the default; off at Low) each view publishes the renderer's media contract (`euc_renderer::media`): a target on its froxel grid (`media.target`, four `u32` a froxel in fixed point: extinction and scattering r, g, b per metre) and its grid (`media.grid`, with the frame's jitter). `env.fog_smoke_clear` clears it at `PreDepth`; writers add at `MaterialResolve` with `MEDIA_WGSL`'s `media_add`; `env.fog_light` adds its medium after the material volumes' (`fog::add_smoke` is the twin) and lights the sum. VFX's `FogMedium` emitters are the first writer. Off, nothing is made or read and the light pass is ENV-17's. The renderer's contract stands in for the API sketch's `EnvironmentOutputs::media_density_target`, so neither VFX nor the environment names the other.
- **Limits.** Rejection compares a froxel with its own history only, with no neighbourhood clamp, so a light that dims by less than 8 times in a frame fades over about ten frames instead of at once; the ghost-trail metric of the spec's test table (300 km/h camera) is not measured. The smoke target carries no emission, and a particle smaller than a froxel is caught only by the jittered samples that fall inside it (ENV-18). Translucent surfaces get neither the analytic height fog nor aerial perspective (`env_aerial_perspective()`), and VFX's occluding-smoke composite takes no fog. The sky's ambient is occluded only where probes cover the fog. Orthographic views get no volumetric fog.

**Clouds and cloud shadows (ENV-06, done).** `EnvironmentHandle::set_clouds(Some(Clouds))` draws up to two `CloudLayer`s over the atmosphere (they need it on): `CloudLayer::cumulus()` (1.5 to 3 km), `stratus()` or `cirrus()` (8 km), each with a base, depth, extinction, cell size and a `CloudCover` (the weather's times a scale, or fixed). `None` (the default) draws none, and the image is as before bit for bit.
- **Cover from the weather.** In extract the feature samples the world's `WeatherGrid` (fronts included) on a 64 × 64 map of 1 km texels about the main view (`CloudCoverage::from_grid`), or uses the sky inputs' `cloud_cover` without a grid; `set_cloud_coverage` takes a game's own map. A column is cloudy where an equalised Perlin-Worley coverage noise exceeds `1 − cover`, so the cloudy share of the ground is the cover; rain thickens the clouds. `euc_weather` gained nothing.
- **Drift.** The clouds drift on the world's `WindField` at the lowest layer's middle over each `WorldClock` step (`Clouds::wind_m_s` for a fixed wind; `cloud_drift` reads it), so clouds and particle wind agree; a clock that is set does not drift them.
- **The march.** `env.clouds` (compute, per perspective view) marches at `1/r.env.cloud_res_div` of the view, `r.env.cloud_steps` through each volumetric layer, front to back over the planet's curve, with a fixed per-pixel jitter: a periodic shape noise (128³) and detail noise (32³) baked once on the GPU, a height profile per kind, `r.env.cloud_light_steps` toward the sun or moon, three Wrenninge octaves of a two-lobe phase, the atmosphere's transmittance at each sample and the sky's two hemispheres (the sky capture's, else lighting's sky light) for ambient. `env.clouds_apply` upsamples it with depth-aware weights, puts the air between the eye and the clouds over it, and blends it over the sky, the geometry beyond and the stars (which no longer use `1 − cloud_cover` while clouds draw), before the volumetric fog. `cloud_outputs(view)` returns the textures.
- **Temporal clouds (ENV-16, done).** With `r.env.cloud_temporal` on (the default, at every tier), `env.clouds` marches one texel of each 4 × 4 block of its image a frame (`cloud_update_texel`, a Bayer order over 16 frames) and keeps the other fifteen from the view's history (a render-graph history pair: the image in `Rgba16Float`, its distance and the march's reach in `Rg32Float`), reprojected by placing each texel's point at the distance its history held along this frame's ray, moving it back by the clouds' drift since last frame and projecting it through last frame's camera, read bilinearly. A texel is marched instead where its point was outside last frame's image or behind its eye, where the farthest surface under it moved by more than 2%, and on the view's first frame, after a camera cut, a resize or a skipped frame. A still camera keeps the full march bit for bit; a weather or sun change reaches every texel within 16 frames. `CloudOutputs` reports the frame's texel and whether history was used. Off, the march is ENV-06's (bit for bit before the ray fix). The clouds now drift downwind (ENV-06 moved the pattern against the wind), and the march's ray is taken to a point far out rather than between two points by the near plane, which lost precision a kilometre from the scene origin. Twins: `cloud_texel_coord`, `cloud_history_at`, `cloud_snap`, `cloud_nearest`, `cloud_reach_matches`.
- **Clouds in the sky light (ENV-22, done).** With clouds drawing and sky capture on, `env.cloud_sky` marches a 256 × 128 latitude-longitude table of the sky with its clouds from the main view's eye (`CLOUD_SKY_SIZE`, rows crowding the horizon): the clear sky without discs, its ground's direct light under the cloud shadow map, behind the clouds and the air in front of them, as the composite lays them. The first frame marches it whole, then one texel of each 4 × 4 block a frame while the clouds, the eye or the sky change, and nothing while they hold still; each full refresh makes the SH capture and the six cube faces due, and both read the table in place of the clear sky, so an overcast lights and reflects grey and the ground's bounce dims under it. The capture also sums the clear sky (`clear_sky_sh`), which lights the clouds themselves. Without clouds or capture the capture and the cube are as before, bit for bit. `cloud_sky`, `cloud_sky_marches`; twins `cloud_sky_radiance`, `cloud_sky_at`, `air_in_front`.
- **The flat layer (ENV-23, done).** `r.env.cloud_mode = flat` (the competitive rule sets it) marches no view's clouds. `env.cloud_sky` writes, beside ENV-22's table, the cloud layer (`cloud_layer`: the clouds' light with the air in front, premultiplied, and their transmittance), one texel of each 8 × 8 block a frame while anything moves, and `env.clouds_flat` lays it over each view's sky pixels at full resolution; pixels with geometry are untouched. The cloud shadow map's frame is held while the eye stays within 4 km of it and the light within half a degree, and one texel of each 8 × 8 block of it is marched a frame; a new frame is marched whole. Volumetric mode is unchanged. Limits: no parallax (the layer is the main view's), no clouds in front of distant terrain.
- **Goldens and the density view (ENV-25, done).** `r.env.debug_view = cloud_density` replaces the frame with density slices through each layer (a column a layer: a horizontal slice at its middle over 32 km about the eye above a vertical slice through the eye; `cloud_density_point`), from the march's own density; it is Off unless clouds draw. Six goldens hold cumulus and cirrus at a morning, noon and evening sun, a raining overcast, a front and a moonlit night on the software driver.
- **Cloud shadows.** `env.cloud_shadow` marches a top-down transmittance map along the light (`r.env.cloud_shadow_res` a side over 32 km, about where the light's ray through the eye crosses the lowest base) in prepare, on its own submission. With a lighting handle the feature gives lighting the map as a `SunOcclusion`, which its resolve multiplies the first directional light by; the volumetric fog's sun reads the same map, so cloud shadows sweep over the ground and through god rays. No shadow is drawn into lighting's cascades. `cloud_shadow()` returns the map.
- **CPU twin.** `clouds.rs`: `CloudTwin` (`density`, `march`, `shadow`, `column_cover`), `layer_span`, `cloud_light_energy`, `CloudShadowFrame`; GPU tests match it (transmittance within 0.03, light within 6%, the shadow map within 0.02), lit ground and fog follow the map, and clear or absent clouds change nothing.
- **Cloud shadows on translucent surfaces (ENV-26, done).** Glass, Translucent-domain materials and particles lit through the renderer's `fwd_direct` take the cloud shadow as the opaque scene does: lighting publishes the shadow map it is handed (`SunOcclusion`) into the renderer's forward lighting at group 2 binding 16 with its frame in `forward.view_light`, and `fwd_direct` multiplies the sun by it (a glass pane matched the same pane drawn opaque within the translucency test's bound on lavapipe). The environment hands lighting the map as before; the fog's light pass, which applies the cloud shadow itself, is unchanged. Every pipeline that includes the forward lighting WGSL changes its hash, so cooked translucent PSOs are cooked again.
- **Cooked noise (ENV-21, done).** `euc_env_render_cook` (tool side, never linked by a game) makes the clouds' noise as a `CloudNoiseSet`: the shape (128³, two 8-bit channels), detail (32³, one) and equalised coverage noise (256², `u16` ranks) in the versioned `MCNS` format, by one cook step (`euc.env.cloud_noise`, keyed by the noise's version and sizes) on the asset pipeline's step runner, so a project makes it once and reads it from the derived-data cache after. `EnvironmentHandle::set_cloud_noise(Some(set))` uploads it in place of the GPU bake, which stays the default and the fallback; `CloudTwin::with_noise` reads the same texels. The set is the CPU noise the twin always read; on lavapipe 26 of the bake's 4.2 million texels are one 8-bit step from it, the march's image is the bake's bit for bit and the shadow map within 0.001. `decode` refuses a set with too few channels (the spec's `InvalidCloudNoise`), other sizes or another version. One set serves every layer.
- **Limits.** The march's jitter is fixed, so the history does not average its step noise; no fly-through (ENV-24). A receiver among or above the clouds gets the whole column's shadow, faded out over the shell. No GPU timing was measured: lavapipe only.

**Water surface queries (ENV-02, done).** The new shared crate `euc_env_water` (L3, `side = "shared"`, no renderer type; `xtask check-server` passes with it) is the one answer to where the water is. `WaterWorld::new(tick_hz)` holds water bodies inserted and removed by id as their cells stream (`insert(WaterBodyId, WaterBody)`, `remove`, `bodies`, `bodies_in`) and the world's ocean (`set_ocean(OceanSettings, at_tick, blend_ticks)`), and implements `WaterQuery`: `sample(pos, tick)` gives a `WaterSample` (surface height in `f64`, normal, flow, depth, body), `sample_batch` the same for many points at one tick, `has_water(&DAabb)` a fast reject.
- **Bodies.** `WaterShape::Ocean` (everywhere, at the world's sea level), `Lake` and `Pool` (a flat level inside an outline on the ground plane, even-odd), `River` (centripetal Catmull-Rom through `RiverPoint`s with width, depth and speed, cut every 2 m; the surface follows the curve's height and is level across, the current runs along it as a parabola across, zero at the banks; past either end is dry). `WaterShape::river_from_spline` takes terrain's `SplineRoad` of kind `River`: the cook flattens the bed to the spline and the water stands the given depth over it. Where bodies overlap, the greater `priority` wins (defaults: ocean 0, lake 1, river 2, pool 3), then the higher surface, then the greater id.
- **The ocean.** Gerstner waves, either given (`OceanWaves::Waves`) or drawn (`OceanWaves::Spectrum`) from Pierson-Moskowitz or JONSWAP under an `OceanWind`: up to 32 waves between 0.7 and 2.7 times the peak frequency, spread about the wind, seeded phases, deep-water dispersion, chopped so the sum of `k * chop` is the choppiness (at most 0.9, so the surface never folds). `OceanWind::from_weather` takes `WindField::prevailing` scaled by the weather kind's wind factor at its intensity, as the weather grid scales a region. The point above `(x, z)` is found by two Newton steps on the horizontal displacement; the normal and the flow (the waves' orbital velocity) come with it. `OceanSettings::waves()` is the list the drawn sea is made of (ENV-07). A new sea blends in over `blend_ticks`; ticks before the change read the sea it replaced.
- **A level that moves (ENV-37, review; reviews/p5/env08-ruling.md D3 and D4).** Each body but the ocean has a *rise*, metres above its authored surface: at most 128 `RiseKey { from_tick, from_m, to_tick, to_m }`, one a move, each a straight line whose end is held until the next key begins; before the first key its `from_m` holds. `WaterWorld::set_rise(id, rise_m, at_tick, over_ticks)` moves it from where it is at `at_tick`; `set_level` does so to a world height for a lake or pool; `rise_m(id, tick, alpha)` reads it; `rise_keys` and `set_rise_keys` carry it to a save or a late joiner. In a sample the surface and the depth gain the rise, `flow_mps.y` gains the speed over the tick that ended at the one asked for, and where the authored depth plus a negative rise is 0 or below there is no water. A body that never moved, or stands at a rise of 0, gives the bits it did. A call drops the keys from `at_tick` on and adds its own, so no tick before `at_tick` changes a bit, however far ahead the call is made. Past 128 keys the oldest goes; with a call every tick the last 126 ticks still read back to the bit. `has_water` and `bodies_in` cover every key kept. Removing a body drops its rise.
- **Bed and depth.** `WaterBed` (terrain implements it: a resident tile or far heightfield, not a hole) through `WaterOverBed`: depth is the surface over the bed, and where the bed is at or above the surface there is no water; where the bed is unknown a body's authored depth stands (open ocean: infinite). `Underwater::at` gives the `Underwater` component's depth for a listener.
- **Determinism.** Time is `tick / tick_hz` simulation seconds, not game time. Every operation on a sampled path is an IEEE basic operation (the spectrum's `exp` and `ln` come from `det::soft`), so answers are bit-identical across runs, worker counts, `det` strict mode and (by construction) platforms; 90 km from the origin the sea matches the origin's within 1e-4 m.
- **Evaluation (ENV-20, done; the hard limits are ENV-30's).** Each wave's phase at the asked point is formed and reduced by whole turns in `f64`; the two Newton steps and the surface then run in `f32` with a branch-free `sin_cos`, one point across the waves (`sample`) or a block of 16 points across the points (`sample_batch`), with the same operations per point in both, so a batch gives the single sample's bits. Against ENV-02's `f64` sum the answer is within 1e-6 × (1 m + ΣA) in height, 1e-6 × (1 + ΣAk² × (1 m + Σchop)) in the normal and 1e-6 × (1 m/s + Σω(A + chop)) in the flow, within 100 km and 1e7 s (tests hold it). The ground-cell index is an open-addressed table under a fixed hash. No per-tick grid: a grid cannot cover a non-periodic Gerstner sea (ENV-20, Built), so the CPU grid is ENV-33's cascade, below. The query budget is set at 12 waves (ENV-30's ruling): cost grows with the wave count, in steps of four lanes; games are told so in `docs/guide/water.md`.
- **The wind sea's grid (ENV-33, review; reviews/p5/env07-ruling.md D10, reviews/p5/env35-42-ruling.md item 7).** Opt-in: `OceanSettings::cascade: Some(OceanCascade { res })`, 32, 64, 128 or 256 cells over a 250 m tile, for an `OceanWaves::Spectrum` sea. The waves from 4 cells (15.6 m at 64) to 62.5 m leave the Gerstner sum and hundreds of waves with the same energy take their place, as heights from one in-house radix-2 transform a tick, read bicubically and added after the Newton steps. Longer waves stay Gerstner waves, whose repeat the eye would otherwise catch. Texels are held to 4 rms and the reach is 6.25 rms, which `bodies_in`, the river mouths and the drawn extent use. `WaterWorld::prepare(tick)` keeps the tables of 32 ticks; a tick not kept costs a transform a call and gives the same bits. The same bits on x86-64 and wasm32 (a pinned hash). The renderer reads the same table. The flow is the Gerstner waves' alone. Four waves and the grid cost less than twelve waves.
- **The sea's finest waves (ENV-32, review; reviews/p5/env35-42-ruling.md item 7).** Drawn only: three layers that repeat at 250 m, 37 m and 5 m (`r.env.ocean_cascades`, 0 to 3) carry the waves from 8 cm up to where the queried sea ends, from the same wind, by a 256² transform on the GPU once a frame. They move the surface by at most 0.15 m and give it the wind's own slopes; what a pixel cannot show goes to its roughness. Where they fold the water is white, over as much of the sea as is seen in that wind, and dries over 4 s in a map about each view's eye. The foam is a net of strands about holes, 80 cm down to 11 cm and 2.2 times as long along the wind (ENV-49, review): fresh foam has small holes and keeps them where all the water is white, and as it dries they open and the strands thin. A sea of the game's own waves, or a calm one, has none.
- **Lower basins (ENV-42, review; reviews/p5/env35-42-ruling.md item 5).** The sea stays out of a pool, lake or river that a query prefers to it and that stands lower than its highest crest, within 255 m of the eye: `env.sea_mask` draws them from above into a 1024² `R8Unorm` and the sea's fragments over them are discarded. A river that runs out into the sea is not one. Without a basin there is no pass, no texture and the same pipeline. The query, the underwater fog and other bodies are as before.
- **Limits.** On the 2.1 GHz container (SSE2) a sample over a 12-wave sea takes about 280 ns and a 64-point batch about 12 µs (ENV-02: 0.94 µs and 40 µs), against budgets of 80 ns (150 ns) and 2 µs (4 µs): the hard limits are not met there, and the reference runner's numbers are a Person check. Lakes have no wind waves; a lake's outline is tested point by point; no agent surface (`r.env.water_sample`). Drawing is below: the ocean (ENV-07), still water (ENV-38) and rivers (ENV-08).

**Built (fog and cloud dispatches cover the render rectangle, POST-27, done).** The fog grid and the cloud targets still cover the view's allocation (POST-18), but the fog's light and integrate passes fill only `FroxelGrid::drawn`, the columns and rows over the render rectangle and one more each (the neighbour the forward fog lookup and the history filter read at the edge), and the cloud march covers only the texels over the rectangle. `FogOutputs::dispatched` and `CloudOutputs::dispatched` report them. With dynamic resolution off they are the whole grid and the whole target.

**Wetness, puddles and snow (ENV-09, review; reviews/p5/env09-ruling.md).** Weather wets every opaque surface, with no work per material; what each takes of it can be said (ENV-35, below). A client calls `follow_wetness(&mut world, eye)` each frame before the simulation ticks: it inserts time-weather's `WetnessClipmap` when the World has `SurfaceWetness`, and centres it. A server never calls it, and gameplay never reads the clipmap.
- **Where it is drawn, a departure from the design below.** The design has materials sample `env_wetness()`. Instead one pair of passes at the end of `MaterialResolve`, `env.surface_copy` and `env.surface_weather`, rewrites the G-buffer's albedo, normal, roughness and metallic after every writer (materials, terrain, decals, characters, foliage). It meets ENV-D6's intent, that every material gets the response for free, and changes no material module, hash or cooked pipeline. The pure functions `env_wetness` and `env_snow` are `euc_renderer::SURFACE_WEATHER_WGSL`, with CPU twins of the same names, where a material could call them later.
- **The look.** Water darkens rough dielectrics to a fifth of their albedo and smooths them; metal keeps its albedo. Puddles are flat, smooth water on ground within about 26 degrees of level, broken up by noise fixed to the world, and show from `EnvironmentHandle::set_puddle_threshold` (0.4) up. Snow covers what faces up, in patches while it is under 5 cm deep. Occlusion, emissive, depth, ids and motion are never written.
- **The puddle is final.** The clipmap's puddle level is already times the `SHLT` capacity. The shader multiplies it by no shelter, capacity or exposure, and has no input that could.
- **The clipmap on the GPU.** `env.wetness`: three `Rgba8Unorm` layers of 256² (768 KB). A level is compared when its revision moves, and its changed rows are copied with its corner, so no texel is read for another place. The finest level that holds the point is read by its nearest texel, blended into the next over its last 8 texels; past the last the ground is the open-sky sample at the eye.
- **Dry is the same bits.** With no clipmap, with everything zero or with `set_surface_weather(false)`, no pass is added; before the first wet frame no texture is made either. In a wet frame a dry pixel is discarded. Only Main and Editor views draw it, so captures and cooked light stay dry.
- **For effects.** `EnvironmentHandle::wetness()` gives `WetnessParams`: the ground's wetness and snow at the eye, and the rain and snow rates in mm/h. A game copies the rates into its `WeatherDrive`. `r.env.debug_view = wetness` shows wetness, puddle and snow as red, green and blue, after the sky and fog.
- **What each surface takes (ENV-35, review; reviews/p5/env35-42-ruling.md, item 2).** `Material::weather` (`MaterialWeather`, and on an instance) gives the porosity and says whether water, puddles and snow lie on the surface; unsaid, all of it, but no puddles or snow on skinned things and crowd members (`FLAG_MOVES`). The pass finds the material through the pixel's instance id, in nine spare bits of the material's flag word. Terrain, foliage and impostors have no instance, so the standard model's parameter in `gbuffer.emissive` says what they refuse: terrain by its layers' `accepts_wetness` and `accepts_snow`, blended by weight in steps of a seventh (in the virtual texture path through two alphas that held 1); foliage and impostors no puddles, since their normals face up whatever the leaves do. Another shading model says it in `ShadingModelDesc::weather`: skin only shines, cloth darkens, leaves also take snow, eyes and teeth and a game's own model stay as they are. Its metallic slot and parameter are never touched.
- **Falling rain and deep snow (ENV-47, review; reviews/p5/env35-42-ruling.md, item 2).** While rain falls at the eye, drops ring in the puddles, more of them the harder it rains (all the grid's cells from 50 mm/h), and water runs down walls: streaks 4 cm wide that smooth the wall by up to half and lean its normal by up to 0.1. Both stop where the rain occlusion map has cover. What is too fine for a pixel becomes roughness, as the water's ripples do. The clock is the frame's time, wrapped at 168 s, so drops fall as fast at any time scale of the world. From 2 to 25 cm of snow the normal leans to straight up, so deep snow buries bumps; no geometry is raised, since a height would need every material's depth, shadow and motion passes to know it. Snowfall gives neither rings nor runs, and with no rain the pass draws the bits it drew before. Lakes, pools and rivers do not ring yet (ENV-48).
- **Limits.** Rings and runs have no motion vectors, so temporal antialiasing sees them as change in place; how that looks is to be judged on a real GPU (VER-23). Deep snow lights a slope up to 37 degrees as if it were level. Glass and other translucent surfaces show no water: a film on a smooth surface changes nothing, and drops on a window are a material a game draws, with `WetnessParams` for the rate. Nothing cooks `SHLT` yet, so covered floors are as wet as the open until TERR-39; with a mask, a roof's top past the rain map, 128 m off, is as dry as the ground under it. Texels are read unfiltered, so a change of puddle capacity shows its 1 m edge. A clipmap replaced by another at the same revision is seen at its next refresh, within half a second. Tested on lavapipe only, with no timing.

**The ocean, drawn (ENV-07, review; reviews/p5/env07-ruling.md).** A client draws the sea its `WaterWorld` answers. Each frame it hands `WaterWorld::ocean_surface(tick, alpha)` (the waves, the level and the time, and during a change the sea before with its share) to `EnvironmentHandle::set_ocean`; `set_ocean_look` sets the water's absorption and scattering per metre and its roughness.
- **The surface.** The vertex and pixel shaders evaluate `WaterQuery`'s function: height over world `(x, z)` by two Newton steps, the kernel's polynomial sine and cosine, the same blend. Phases are formed and reduced in `f64` at a whole-metre anchor under the eye, so 90 km out is the origin's sea. Up to 32 waves a set, two sets, in a uniform buffer.
- **The grid.** Johanson's projected grid, 128 columns by 192 rows, out to 50 km; vertices move only up and down. A wave leaves the geometry as it falls from 4 to 2 cells long and the pixel's normal as it falls from 4 to 2 pixels long, and the slope it takes with it widens the roughness.
- **Two passes** at `Lighting`, after the resolve and before the sky, the fog and the clouds: `env.ocean_copy` keeps the lit scene and its depth, and `env.ocean` draws the surface opaque into `scene.hdr`, `gbuffer.depth`, `gbuffer.normal` and `gbuffer.motion`. So fog, aerial perspective, clouds and particles treat the sea as a surface.
- **The light.** The scene's lights through `fwd_direct`; the sky by the environment's own prefiltered cubemap when the atmosphere's sky capture is on, else a cubemap a game gave lighting, else the analytic sky while it is shown, else lighting's ambient light (ENV-38), weighted by `fwd_env_brdf`; what lies beneath through one refracted look at the copied scene, dimmed by Beer-Lambert along the refracted path, with light scattered once in the water. From below, the air through the surface and total reflection past the critical angle.
- **No sea is the same bits.** With none set, or one with a number that is not finite, there is no pass, and before the first sea no pipeline or buffer. Orthographic and shadow views and the overdraw view draw none.
- **Limits.** No reflections of the scene, caustics, foam, shoreline waves or underwater fog. Translucents under the surface are hidden. The albedo, instance ids and emissive target keep the bed's values, and motion is the camera's only. Where nothing was drawn behind the surface the water has no bottom. The sea is flat and ends at 50 km. With the atmosphere on and sky capture off, reflections are the analytic sky's. Particles with depth collision rest on the sea whichever feature is added first (VFX-29, review). What lies beneath is found from the picture alone, so at the picture's edge a bed that is out of it can be taken for a deeper or a nearer one, and its colour is drawn stretched there, up to about three times (ENV-36 and ENV-38, review). Tested on lavapipe only, with no timing.

**Lakes and pools, drawn (ENV-38, review; reviews/p5/env08-ruling.md D2 and D5 to D11).** `EnvironmentHandle::draw_water(&world, tick, alpha)`, once a frame, draws every lake and pool of a `WaterWorld` and hands over its sea; `set_water_look(id, look)` gives a body a `WaterLook`, `stop_drawing_water` draws none, and `undrawn_water` names the bodies that were not drawn and why. No atmosphere, terrain, material or mesh is needed.
- **The surface** is the queried one: `WaterWorld::still_surfaces(tick, alpha)` gives each body's outline and its level between the two ticks, and a drained body is left out. An in-house ear clipper cuts the outline into triangles once, up to 65,536 points, and keeps them until the body leaves the world or its outline changes; the level is a uniform. An outline that crosses itself is answered but not drawn. The ground's depth cuts the shore, where the water's own reflection fades in over 2 cm.
- **Ripples** are sixteen sine waves on the normal, over five octaves from `Ripples::length_m` down, together as steep as `Ripples::slope`. They are drawn only: a query answers flat water. Each fades from 4 to 2 pixels long and its slope goes to the roughness; a pixel counts as at least a tenth of its longer side wide, so none stays in the far lake as a spoke.
- **The light** is the sea's, from one text (`water_gpu.rs`) over a private medium each surface fills. The sky comes in the sea's order, scaled by `WaterLook::sky`, with lighting's ambient light for the rest, so a pool indoors can take none. Lamps are `fwd_direct`.
- **What lies beneath** is sought along the bent look in the depth copy: along a straight track the gap to a flat bed falls in a straight line in clip space, in both projections, so two samples find a flat bed and up to twelve a broken one. Behind something that stands on the bed, the bed is taken to go on as it came there. Past the picture's edge it is too, unless one of up to six planes read farther along that edge closes the hollow sooner. The colour's place eases off toward the edge, so nothing there smears up the picture.
- **The pass** is `env.water`, after `env.ocean`, with its targets; one `env.ocean_copy` a view serves both. It draws in perspective and orthographic views, at most the 64 nearest bodies a view, from one uniform block and no storage buffer. With no body in view there is no pass, and the frame is the same bits.
- **Several bodies.** The depth test settles different heights. Where two overlap within 2 cm, the one that loses the query is drawn 2 cm below the other. Only bodies whose bounds meet are compared, and only when a level moved.
- **The scene in it, and tiers (ENV-39, review).** `r.env.water_quality` picks the shader's text, so a tier compiles nothing it does not run. `high` (the default) mirrors what the picture has of the scene in lakes, pools and rivers: 24 steps along the mirrored ray through the scene and depth copies, 4 halvings, a hit within 0.5 m plus 2% of the distance, faded over the last 10% of the picture at its top and bottom and from roughness 0.25 to 0.4, with the sky where nothing is met. A surface that runs away from the eye, as a deck or a flat roof does, counts as one thing, so a ray that passes under it goes on. What is far brighter than the sky and only a few pixels wide, as a bulb is, is held to 4 times what stands about it, as lighting draws the lamp's glint. Ripples too fine for a pixel spread the reflection up and down over eight places, whose pattern changes each frame only in a jittered view (temporal anti-aliasing), and the height fog and haze between the water and the thing dim it. `medium` mirrors the sky and lamps only. `low` looks straight through the water (the way is exact over a flat bed), leaves the cascades' shadow out of the scattered light, and copies only the part of the picture the lakes, pools and rivers cover when no sea is drawn. The sea is the same at `medium` and `high`.
- **Limits.** Only what is in the picture is mirrored, from the side the eye sees: no underside of a jetty, and nothing above the picture's top or hidden behind something. A rail, a wire or a far thin deck can drop out of the reflection between two of the 24 steps, and small bright things far off, such as windows, are dimmed. Without temporal anti-aliasing rough water shows a fine, still grain. Volumetric fog and aerial perspective do not dim a reflection. A lamp's bulb with a mesh of its own is mirrored on top of the lamp's glint, dimmed where it is small. Where a lake or river that loses the query stands higher than another, it shows; a lake level with a calm sea can flicker against it, as the 2 cm rule is among lakes and pools; for two shapes of over four million triangle pairs, overlapping bounds count as an overlap; single pixels along the outline of a thing standing in the water can be wrong; near the picture's lower edge the depth is a guess, and what lies under the water is stretched. The sea's other limits hold here too. Tested on lavapipe only, with no timing.

*Rivers, drawn (ENV-08, review).* `WaterWorld::river_surfaces` hands over the sections a query reads (`RiverSection`: place, half width, depth, speed) and how far each river stands over them now, and `draw_water` draws them in `env.water` with the lakes' light, tiers and 64-body limit (`river.rs`, `river_gpu.rs`).
- **The strip** has three vertices a section, bank, centre and bank, each with how far across it is, the current, the fall, the depth and the way left to the river's end. Joints are mitred to at most twice the half width, and an inner bank stands still in a bend tighter than the river. The shader makes the query's parabola of the current from them. A fallen river is cut where the query says it is dry.
- **Ripples** are carried by the current. Two copies of sixteen ripples, each with its own, are put back in turn while they do not show, after 0.6 of the time a current takes to cross half the river, from 0.5 to 8 s. Their lengths go down three octaves, more of them long than on a lake, and they run every way, so that the few that show some way off weave no grid. Half of them run against the others, from 0.4 m/s on at a twentieth of their pace, so the pattern as a whole goes where a float goes. A river that falls is up to three times as rough.
- **The mouth.** Over its last two widths a river takes the look, ripples and current of the water it ends in: a lake or pool, another river, or the sea from where the highest crest reaches it. Where that water has risen over the last of a sloping river, the turn is done where the two are one height, and moves with the level. One that ends 0.1 to 0.5 m over it keeps more and more of its own look, and past that it is a fall.
- **White water (ENV-40, review; reviews/p5/env35-42-ruling.md, item 3).** A river is white where its Froude number, the current over the speed of its own waves, comes to 1 (from 0.7, all of it by 1.3), or where it falls 0.2 to 0.6 of a metre a metre at over half a metre a second. So is the water a river falls into: a disc of a half width and half the drop, at most 12 m, from a drop of 0.1 m to all of it at 0.5 m, for the nearest 16 falls. It is a rough white solid (albedo 0.8) over the water, lit by what comes down on it, in a pattern the current carries as it does the ripples. `WaterLook::foam` turns it down: 1 for a river or a lake, 0 for a pool. Drawn only: no height, no spray, and `WaterQuery` knows nothing of it.
- **Rocks (ENV-41, review; reviews/p5/env35-42-ruling.md, item 4).** `WaterWorld::set_rocks` gives a river up to 64 round rocks, piers or stumps, 8 in reach of one place, and `WaterQuery`'s flow goes round them: the flow past a cylinder, let go of between 2 and 4 radii, at most twice the river's own, still at the banks and 0 inside a rock. Behind each is a slack 6 radii long that takes up to two fifths of the current; it does not turn back. Height, normal, depth and body stay, and a river with no list keeps its bits. `f64` basic operations and `sqrt` only, with the same pinned bits on the host and on wasm32. The picture shows white water before each rock and in its slack, for the 64 nearest in a view. The ripples stay carried by the river's own current, so within two radii of a rock they run another way than a float does. Rocks closer than a radius leak up to a sixth of the current through each other's edge: give a cluster as one circle. Nothing collides with the list.
- **Several bodies.** Within 2 cm the body a query names shows, as among lakes, also where two brooks cross with no corner in each other. What the bodies are to each other is found once: at rest a frame looks at no pair, and one that moves or changes asks only about those near it. A hidden or dry river keeps its strip.
- **Limits.** Where a river starts, nothing blends. The drawn current is even through a joint where the query's turns at once, so they differ by up to half the joint's turn and 1% (5.6% in a bend of twice the river's width). A current under 0.4 m/s carries ripples that also have a way of their own. A lake whose outline ends short of where it has risen to up a river ends there in a line. For two shapes with over four million pairs of sides near each other, only their corners are compared. Banks are as smooth as the sections, 2 m apart. A river that stays under the sea's crests for more than two widths before its end shows its own look there. Foam is not seen from under water. Tested on lavapipe only, with no timing.

**Still to do.** Light pollution, a star catalogue import, fly-through (ENV-24), the analytic height fog and aerial perspective on translucents, the water agent surface, rings, runs and settled snow (ENV-47), the `env_wind()` shader function that samples the wind texture, the shared `env_aerial_perspective()` function for translucent materials, and the rest of the `r.env.*` surface: ocean, ripple and caustic keys, and `r.env.light_pollution` wait for their features.

**Sky gradient (ENV-27, done).** `AnalyticSky::gradient: Option<SkyGradient>` replaces the `sky_rgb` ramp with an art-directed one: `zenith` overhead, `horizon` away from the sun and `horizon_sun` toward it, blended by azimuth with `sun_side_power`, giving way to the zenith by `(1 - max(d.y, 0))^falloff`, with a glow of strength `glow` and exponent `glow_power` in the `horizon_sun` colour. The ground below the horizon is that horizon colour times `ground_albedo`. The brightness still comes from `SkyBrightness`, so `Hemispheres` and `sky_ambient` keep working, and fog's in-scatter picks up the horizon colours. `None` is the sky as before (bit-equal on the CPU). CPU `sky_shape` and the WGSL agree within 1% on lavapipe; the golden `sky_sunset_gradient` holds the look. The atmosphere sky ignores it. **Fog reference and distance haze (ENV-28, done).** `FogSettings::reference` measures the height fog's `height` from the world (as before) or from the camera (`FogReference::Camera`: the layer at `eye_y + height`, so haze is the same at every altitude), and `FogSettings::distance: Option<DistanceFog { start_m, density, sky_fade_deg }>` adds `density * max(d - start_m, 0)` of optical depth in the same in-scatter colour, not limited by `r.env.fog_far_m`. Over the sky the haze is that at `sky_distance_m` faded by elevation to none at `sky_fade_deg`, so the horizon pales and the zenith keeps its colour. The camera reference is in the shared `fog_depth` and the haze in the shared `haze_depth`, so the atmosphere composite takes both; `FogSettings::amount` and `sky_optical_depth` are the CPU references. The froxel fog does not draw the haze, and neither fog reaches translucent surfaces. `EnvParams` is 160 bytes.

**The analytic sky lights by direction (ENV-31, review).** The feature projects the analytic sky it draws, gradient, sunset side and ground included, onto L2 SH (`sky_light_sh`) and hands it to lighting when the sky or sun changes, so a surface facing a sunset is lit warmer than one facing away. `AnalyticSky::directional_ambient` (on by default) turns it off, for the flat two-colour ambient. It acts only while lighting uses the hemisphere pair this feature feeds it: a game's own sky light, SH or sky cubemap is left alone. Swapping to and from the atmosphere hands over cleanly, the cubemap included. Limits: translucents (`fwd_light`) and SDF GI's sky misses still read the flat pair, so under a sunset they do not take its direction as opaque surfaces do. Tests: `the_sky_lights_by_direction_as_it_is_drawn`, `lighting_gets_the_analytic_sky_by_direction`, `lighting_takes_the_sky_sh_and_cubemap`.

**What rain cannot reach (ENV-34, review).** While something falls at the main view's eye, or the ground there is still wet from it, the feature draws the scene from straight above into a 2048 squared map of world heights, 256 m across, and publishes it as `rain.occlusion` with `rain.params` in every view but shadows. A map lasts until the eye has moved 32 m or a second has passed. Any feature asks `rain_covered(p)` through the renderer's `RainReads`, without naming the environment. The surface pass uses it to wet roofs. It is geometry seen from above, not the shelter mask, and costs nothing in dry weather. Tests: `tests/rain_map.rs`.

**An even sky is even (ENV-46, review).** In the band under the horizon the sky and the ground are each scaled to their brightness and then blended. Before, a sky with `SkyBrightness::Hemispheres` or `Lighting` drew a bright line there, which `sky_light_sh` passed on to lighting. Tests: `an_even_sky_has_no_line_under_the_horizon`, `an_even_sky_lights_alike_from_everywhere`.

**Gone views (REND-46, done).** `EnvFeature::forget_view` frees what the environment keeps for a view the renderer has not drawn for `VIEW_KEEP_FRAMES` (8) frames: the sky uniform `env.view<id>`, the atmosphere view tables, the cloud targets, its fog volumes and buffers, and the view's entries in the shared outputs maps. Since REND-50 (done) the fog has no clock of its own: a view absent from a frame keeps its fog through the grace, and only fog off frees it at once. Tests: `tests/fog.rs`, two views then one, three times, back to the one-view counts; `a_view_drawn_every_eighth_frame_keeps_its_fog` (no texture or buffer made per cycle, the same `FogOutputs` volumes); `fog_off_frees_the_fog_and_an_undrawn_view_keeps_it_through_the_grace` (ENV-29's test, changed).

**Built (the underside of water, a fog limit, ENV-43 and ENV-44, review).** `WaterLook::underside` and `OceanLook::underside` give the surface the water's own colour from below, where it was black. `DistanceFog::max_opacity` limits how much fog covers, however far.

**Built (a material's share of the fog, ENV-45, review).** `Material::fog` and `MaterialInstance::fog` say how much of the distance, height, atmosphere and froxel fog a surface takes. One full-screen pass writes the shares to an 8-bit texture, only while a material asks for less than all. Impostors, terrain, foliage, merged far meshes and transparent materials take all of it.

## Purpose and scope

`euc_env_render` draws everything between the camera and the ground that is not an object: the
physically-based sky and atmosphere, volumetric clouds, volumetric fog and light shafts, all water
(ocean, rivers, lakes, puddles, underwater), and the visual response of surfaces to weather (wet
roads, puddles, snow cover, rain streaks). It reads simulation state from
[time-weather](../world/time-weather.md) and never decides weather itself. It also owns
`WaterQuery`, the single source of truth for water height and flow that vehicles, gameplay
and VFX sample, so that a boat's buoyancy and the rendered wave agree to the centimetre.

**In scope**

- Sky and atmosphere: precomputed-scattering LUTs (Hillaire 2020 model), sun/moon discs, stars, aerial perspective volume.
- Volumetric clouds: raymarched layered cloud volumes driven by weather coverage maps, with temporal reprojection; cloud shadows.
- Volumetric fog and god rays: froxel-based participating media with local `FogVolume`s, height fog, lit by lighting's froxel lights and shadow atlas.
- Water: FFT ocean (Tessendorf), shoreline waves, rivers whose current goes round rocks, lakes, interaction ripples and wakes, caustics, underwater fog and refraction, waterline.
- Weather surface effects: wetness darkening and roughness drop, puddles (masked by time-weather's `ShelterMask` puddle-capacity plane), rain ripples, snow accumulation layer, rain/snow screen and lens effects hand-off to post.
- `WaterQuery` (CPU height/normal/flow sampling) in the server-safe `euc_env_water` crate.
- Environment probes: sky radiance SH and cubemap for [lighting-gi](lighting-gi.md).
- Global wind texture: time-weather's `WindField` uploaded into a camera-centred 3D texture each frame, so foliage and other shaders read wind without a crate edge to time-weather.

**Out of scope (owned elsewhere)**

- Weather state, wind, wetness and snow *simulation*: [time-weather](../world/time-weather.md) (`WeatherState`, `WindField`, `SurfaceWetness`, `ShelterMask`). Time-weather owns wind from P2.
- Rain and snow particles, splashes, spray meshes: [vfx](vfx.md) (we provide water surface data and occlusion).
- Lighting of opaque surfaces, GI, reflections: [lighting-gi](lighting-gi.md).
- Buoyancy forces and boat dynamics: [vehicles](../simulation/vehicles.md) and [physics](../simulation/physics.md); we only answer height/flow queries.
- Terrain and foliage rendering: [terrain-foliage](../world/terrain-foliage.md) (receives our wetness/snow material parameters through materials).
- Underwater audio filtering: [audio-engine](../audio/audio-engine.md) reads an `Underwater` listener flag we publish as an ECS component.

## What to build

1. **Atmosphere LUT pipeline**: transmittance, multi-scattering and sky-view LUTs (Hillaire 2020), recomputed when sun angle changes > 0.1° or atmosphere parameters change; aerial-perspective froxel volume (32 × 32 × 32) per view.
2. **Celestial bodies**: sun and moon discs with limb darkening, moon phase from `WorldClock`, star field from a catalogue (≈ 9k naked-eye stars) with atmospheric extinction.
3. **Sky light capture**: sky radiance projected to L2 SH and a 128² cubemap per frame (amortised over 6 frames) handed to `SkyLight` in lighting.
4. **Volumetric clouds**: up to 3 `CloudLayer`s (cumulus, stratus, cirrus 2D), raymarched at 1/4 resolution with blue-noise jitter and temporal reprojection (Schneider 2015/2017 Nubis model), shaped by weather coverage/type maps; cloud shadow map (2k, 32 km extent) consumed by lighting and fog.
5. **Volumetric fog**: froxel grid matching lighting's clustered froxels (160 × 90 × 64 at 1440p), media injection (global height fog + `FogVolume`s + weather), in-scattering from sun (VSM + cloud shadows), local lights (froxel light lists) and radiance cache; temporal integration and front-to-back accumulation.
6. **Ocean**: FFT waves (Tessendorf 2001, JONSWAP spectrum, 3 cascades 250 m / 37 m / 5 m) computed on GPU; matching CPU cascade in `euc_env_water` at low resolution for queries; foam via Jacobian; geometry via camera-projected grid with adaptive tessellation.
7. **Rivers and lakes**: spline-authored rivers whose mesh carries the spline's across, current and depth, with no cook (reviews/p5/env08-ruling.md D12); normals that flow with the current; lakes as flat bodies whose ripples are drawn only (D5); waterfalls as two rivers with an effect between them. Currents round rocks are a closed form over a list the game gives (ENV-41); cooked flow maps were dropped (reviews/p5/env35-42-ruling.md, item 4).
8. **Shoreline**: signed-distance-to-shore field per cell driving breaking-wave bands (Gerstner-style) and foam.
9. **Interactions**: GPU ripple/wake simulation (2D wave equation on a 256² camera-following grid, 64 m extent), fed by `WaterInteraction` events (bodies entering water, boat hulls, explosions).
10. **Water shading**: Fresnel reflection (from lighting's reflection output), refraction with depth-based absorption and scattering, screen-space caustics, subsurface colour.
11. **Underwater**: waterline detection per pixel, underwater fog/absorption, god rays under the surface, `Underwater` component on listener entities.
12. **Weather surface effects**: global `WetnessParams` material inputs from `SurfaceWetness`, puddle mask from time-weather's `ShelterMask` puddle-capacity plane (`SHLT`) and `SurfaceWetness` puddle level, rain rings and runs worked out from hashes (no atlas, ENV-47), snow coverage and the levelling of deep snow (its height moves no geometry) from time-weather's snow field, applied via material domains.
13. **`WaterQuery`** (in `euc_env_water`): CPU height, normal and flow sampling at any `WorldPos`, batch API, deterministic for a given `EnvironmentSnapshot` and tick, used by server and client.
14. **Scalability tiers**: cloud raymarch steps, fog froxel depth, ocean cascades, ripple sim resolution, caustics on/off.
15. **Debug views**: atmosphere LUTs, cloud density slices, fog media and in-scatter, ocean cascades, wetness/puddle masks.
16. **Global wind texture**: sample `WindField` into a 3D texture (128 × 16 × 128 over 1 km around the camera), published as the `wind_volume` render-graph resource and read through a shared `env_wind()` shader function; terrain-foliage's foliage shaders are the first reader.
17. **Agent surface**: set time/weather overrides for render tests, sample water, capture sky/cloud buffers, timings.

## How it works

### Data flow

```mermaid
flowchart LR
    TW[time-weather<br/>WorldClock, WeatherState,<br/>WindField, SurfaceWetness] --> ENVX[Extract: EnvironmentSnapshot, a copy]
    ENVX --> ATM[Atmosphere LUTs]
    ENVX --> CL[Cloud coverage + raymarch]
    ENVX --> OC[Ocean spectrum + FFT]
    ENVX --> WET[Wetness / snow params]
    ATM --> SKY[Sky + aerial perspective]
    ATM --> SH[Sky SH + cubemap] --> LGI[lighting-gi SkyLight]
    CL --> CSM[Cloud shadow map] --> LGI
    LGI -->|froxel lights, shadow atlas,<br/>radiance cache| FOG[Volumetric fog]
    CSM --> FOG
    OC --> WR[Water render]
    RIP[Ripple sim] --> WR
    WET --> MAT[materials: wetness/snow inputs]
    SKY --> COMP[Composite]
    FOG --> COMP
    WR --> COMP
    COMP --> POST[post-upscaling]
    TW --> CPU[euc_env_water CPU model] --> WQ[WaterQuery<br/>vehicles, gameplay]
```

### Atmosphere and sky

Hillaire's "A Scalable and Production Ready Sky and Atmosphere Rendering Technique" (EGSR 2020):
a 256 × 64 transmittance LUT, a 32 × 32 multi-scattering LUT, a 192 × 108 sky-view LUT in
latitude-longitude around the camera, and a 32³ aerial-perspective volume. Parameters
(Rayleigh/Mie/ozone coefficients, ground albedo, planet radius 6,360 km) are `SkySettings`.
Weather modulates Mie density (haze, smog) and ground albedo (snow). Night sky combines moon
illumination (Hapke-lite phase function), stars, and light pollution: a ground-emitted glow term
from the sum of night-city point-cloud intensity within 20 km (provided by lighting as a scalar
per cell), so a city skyline glows orange under low clouds.

### Volumetric clouds

Raymarching through a shell between 1.5 km and 8 km altitude:

- Density = weather coverage map (2D, 64 km tiling, from `WeatherState` fronts) × height
  gradient per cloud type × 3D Perlin-Worley base noise (128³) eroded by Worley detail noise (32³).
- 64 primary steps (High) with early exit, 6 light steps toward the sun, Beer-Powder lighting with
  dual-lobe Henyey-Greenstein phase; ambient from sky SH.
- Rendered at 1/4 resolution in a checkerboard of 1/16 pixels per frame, reprojected using cloud
  motion (wind), then upsampled with depth-aware filtering. Cloud motion uses the `WindField`
  altitude sample, so clouds and particle wind agree.
- Fly-through support: when the camera is inside the shell (aircraft), switch to full-res
  near-field march for the first 500 m.
- Cloud shadow map: top-down transmittance for the sun, 2048², 32 km extent, scrolled with camera.

### Volumetric fog

Froxel volume aligned to lighting's clusters so light lists are shared:

1. **Inject** extinction and albedo: height fog (exponential), weather fog/rain density,
   `FogVolume` boxes/spheres with noise, smoke from VFX (VFX writes density into a shared 3D
   texture via a render-graph resource we expose).
2. **Light**: per froxel, sun in-scatter × VSM shadow × cloud shadow; local lights from froxel
   lists; ambient from radiance cache.
3. **Temporal**: blend 90% history with jittered sample positions.
4. **Integrate** front to back into an in-scatter/transmittance volume sampled by opaque
   composite, translucents, water and particles.

God rays fall out of shadowed in-scatter; no separate screen-space shafts pass.

### Water

- **One surface model, two evaluators**: the GPU evaluates full-resolution FFT cascades for
  rendering; `euc_env_water` evaluates a deterministic CPU model built from the same spectrum
  seed: a low-resolution FFT (64², largest cascade) plus analytic Gerstner swell and shoreline
  bands. Rendering adds detail cascades that are visual only (amplitude ≤ 0.15 m). Therefore
  `WaterQuery` height matches the rendered surface within 0.15 m by construction.
- **Determinism**: ocean phase is a pure function of `(spectrum seed, world time)`, where world
  time comes from the replicated `WorldClock` (WTHR-06). Clients and server sample identical
  heights for the same tick, so boat prediction does not mispredict on waves.
- **Rivers**: a mesh along the spline that carries the across, the current and the depth; the shader
  evaluates the query's own parabola, so nothing is cooked. Surface height from the spline
  profile; flow returned by `WaterQuery::sample` drives boat drift and floating debris. Round the
  rocks a river is given (`WaterWorld::set_rocks`) the query's current is that past a cylinder,
  with a slack behind each (ENV-41).
- **Rendering**: camera-projected grid (Johanson 2004) for ocean, mesh strips for rivers, the
  triangulated outline for lakes, flat, with ripples on the normal only. Reflection uses lighting's reflection result where
  available (HWRT tier), otherwise SSR + sky fallback. Refraction samples scene colour with
  depth-based Beer-Lambert absorption.
- **Ripples**: a 2D wave-equation simulation on a 256² grid following the camera; inputs are
  `WaterInteraction` events (position, radius, strength). Visual only; never feeds `WaterQuery`.

### Weather on surfaces

`SurfaceWetness` (from time-weather) gives a global wetness value plus a low-res regional field
(e.g. 32 m texels) and sheltered masks. We publish a `WetnessParams` uniform and a regional
texture that one pass over the finished G-buffer samples through a shared function, taking of it what
the pixel's material, terrain layer or shading model accepts (ENV-35):
albedo darkening (porosity-weighted), roughness toward 0.05, puddle mask = `ShelterMask` puddle
capacity (the `SHLT` cell payload time-weather registers) × `SurfaceWetness` puddle level,
rain rings where `rain_rate > 0` and a puddle lies, and runs down walls (ENV-47).
Snow uses its depth: patches, then cover, then a levelled normal (up-facing, sheltered-mask aware). Indoors and under bridges
are excluded by a top-down occlusion depth map (2k, 256 m, rendered on demand).

### Threading and frame timeline

CPU: `Extract` makes the `EnvironmentSnapshot`, this module's own copy of time-weather's state for a frame
(not a type of time-weather's, and not what goes over the network), and copies water bodies near the camera (≤ 0.1 ms).
`euc_env_water` queries run in the caller's job (vehicles or gameplay) and are lock-free reads of
immutable per-tick tables.

```text
graphics queue: | atmosphere LUT (rare) | ... opaque ... | fog inject+light | water | sky+fog composite |
async compute :  | cloud march 1/16 px | ocean FFT | ripple sim | fog integrate |
```

Memory (High): cloud noise 40 MB, cloud history 32 MB, fog volumes 60 MB, ocean cascades 24 MB,
LUTs 4 MB, ripple 2 MB. Tagged `MemTag::Environment`.

## Public API sketch

```rust
// ================= euc_env_water (server-safe) =================

/// Result of sampling the water surface at one point.
#[derive(Clone, Copy, Debug)]
pub struct WaterSample {
    pub surface_height_m: f64,      // world-space Y of the surface (f64, D11)
    pub normal: Vec3,
    pub flow_mps: Vec3,             // river current + wave orbital velocity
    pub depth_m: f32,               // surface to bed; f32::INFINITY for open ocean beyond data
    pub body: Option<WaterBodyId>,
}

/// Height/flow sampling for vehicle buoyancy, gameplay (swimming), AI and VFX.
/// Deterministic: identical inputs and `EnvironmentSnapshot` tick give identical outputs.
/// Implementations must be lock-free and callable from any kernel job.
pub trait WaterQuery: Send + Sync {
    fn sample(&self, pos: WorldPos, tick: u64) -> Option<WaterSample>;
    /// Batched form used by boat hulls (16–64 points per hull) and particle systems.
    fn sample_batch(&self, positions: &[WorldPos], tick: u64, out: &mut [Option<WaterSample>]);
    /// Fast reject: is there any water body within `bounds`?
    fn has_water(&self, bounds: &Aabb) -> bool;
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct WaterBodyId(u32);

/// Authored water body; lives on an entity placed in a world-partition cell.
#[derive(Component, Reflect, Clone)]
pub struct WaterBody {
    pub kind: WaterBodyKind,            // Ocean, River, Lake, Pool
    pub shape: AssetRef<WaterShape>,    // spline + profile, or polygon + level
    pub material: AssetRef<MaterialInstance>,
    pub wave_scale: f32,
    pub absorption: LinearRgb,          // per-metre
    pub scattering: LinearRgb,
}

pub enum WaterBodyKind { Ocean, River, Lake, Pool }

/// Global ocean configuration (resource).
#[derive(Resource, Reflect, Clone)]
pub struct OceanSettings {
    pub spectrum: OceanSpectrum,        // Jonswap { fetch_km, peak_enhancement }, PiersonMoskowitz
    pub seed: u64,
    pub cascades_m: [f32; 3],           // 250, 37, 5
    pub sea_level_m: f64,
    pub choppiness: f32,
}

/// Visual-only interaction (ripples, wakes). Never affects `WaterQuery`.
#[derive(Event, Clone, Copy)]
pub struct WaterInteraction { pub pos: WorldPos, pub radius_m: f32, pub strength: f32, pub velocity: Vec3 }

/// Published on listener/camera entities so audio and post can react.
#[derive(Component, Reflect, Clone, Copy)]
pub struct Underwater { pub depth_m: f32 }

pub struct WaterWorld { /* immutable per-tick tables; implements WaterQuery */ }
impl WaterWorld {
    pub fn update(&mut self, env: &EnvironmentSnapshot, bodies: &WaterBodyIndex, tick: u64);
}
impl WaterQuery for WaterWorld { /* ... */ }

// ================= euc_env_render (client) =================

#[derive(Resource, Reflect, Clone)]
pub struct SkySettings {
    pub rayleigh_scattering: Vec3,      // per km
    pub mie_scattering: f32, pub mie_absorption: f32, pub mie_anisotropy: f32,
    pub ozone_absorption: Vec3,
    pub planet_radius_km: f32, pub atmosphere_height_km: f32,
    pub ground_albedo: LinearRgb,
    pub star_catalogue: AssetRef<StarCatalogue>,
    pub light_pollution_scale: f32,
}

#[derive(Component, Reflect, Clone)]
pub struct CloudLayer {
    pub kind: CloudKind,                // Cumulus, Stratus, Cirrus2d
    pub base_altitude_m: f32, pub thickness_m: f32,
    pub density_scale: f32,
    pub noise: AssetRef<CloudNoiseSet>,
    pub coverage_source: CoverageSource, // Weather (default) or Override(f32)
}

pub enum CloudKind { Cumulus, Stratus, Cirrus2d }

/// Local participating media volume (tunnels, swamps, interiors, smoke-filled rooms).
#[derive(Component, Reflect, Clone)]
pub struct FogVolume {
    pub shape: FogShape,                // Box { half_extents }, Sphere { radius }
    pub extinction_per_m: f32,
    pub albedo: LinearRgb,
    pub emissive: LinearRgb,
    pub falloff_m: f32,
    pub noise: Option<FogNoise>,
    pub priority: i8,
}

#[derive(Resource, Reflect, Clone)]
pub struct EnvRenderSettings {
    pub tier: ScalabilityTier,
    pub cloud_steps: u16, pub cloud_light_steps: u8,
    pub fog_froxel_depth_slices: u16,
    pub ocean_cascades: u8,
    pub ripple_resolution: u16,
    pub caustics: bool,
}

pub struct EnvironmentPlugin;
impl EnginePlugin for EnvironmentPlugin { /* components, cvars, RenderFeature, agent surface */ }

pub struct EnvironmentFeature;
impl RenderFeature for EnvironmentFeature { /* ... */ }

/// Products other features read this frame.
pub struct EnvironmentOutputs {
    pub sky_sh: [Vec3; 9],
    pub sky_cubemap: RgTexture,
    pub transmittance_lut: RgTexture,
    pub aerial_perspective: RgTexture,
    pub cloud_shadow: RgTexture,
    pub fog_integrated: RgTexture,      // in-scatter (rgb) + transmittance (a), froxel space
    pub media_density_target: RgTexture, // VFX writes smoke density here before fog inject
    pub wind_volume: RgTexture,         // WindField around the camera; foliage shaders read it via env_wind()
    pub wetness: WetnessParams,
}

#[derive(Clone, Copy, Reflect)]
pub struct WetnessParams { pub global: f32, pub puddle_threshold: f32, pub rain_rate_mmph: f32, pub snow_rate_mmph: f32, pub snow_cover: f32 }

#[derive(thiserror::Error, Debug)]
pub enum EnvError {
    #[error("water body {0:?} has invalid spline or profile")]
    InvalidWaterShape(AssetId),
    #[error("cloud noise set {0:?} missing required channels")]
    InvalidCloudNoise(AssetId),
}
```

## Data formats and schemas

- **`WaterShape`** (asset): `River { spline: Spline, profile: [(offset_m, depth_m)], width_m: Curve }` or `Lake { polygon: [DVec2], level_m: f64 }`.
- **Shore distance field**: per cell R16 signed distance (4 m texels) cooked from terrain + sea level.
- **Puddle capacity**: not cooked here. Read from time-weather's `ShelterMask` (`SHLT`, `u8` plane at 1 m), which the terrain cook writes.
- **Wind volume**: RGBA16F 128 × 16 × 128 over 1 km around the camera (xyz velocity, gust), rebuilt each frame from `WindField::sample`.
- **Cloud noise sets**: 128³ RGBA8 base + 32³ RGB8 detail, tileable, generated deterministically at cook time.
- **Star catalogue**: `[{ra, dec, magnitude, bv_color}]` binary, ≈ 9k entries.
- **Network**: none owned. The replicated clock and weather (WTHR-06) belong to [time-weather](../world/time-weather.md); ocean seed and settings are part of world config.
- **CVars** (prefix `r.env.`): `r.env.cloud_steps` (64), `r.env.cloud_res_div` (4), `r.env.fog_slices` (64), `r.env.fog_far_m` (2000), `r.env.ocean_cascades` (3), `r.env.ripples` (bool), `r.env.caustics` (bool), `r.env.light_pollution` (1.0), `r.env.water.cpu_fft_res` (64, server-relevant). The `env.` prefix belongs to time-weather.

## Integration points

| Module | Environment consumes | Environment provides |
|---|---|---|
| [time-weather](../world/time-weather.md) | `WorldClock` (sun/moon, star rotation), `WeatherState`, `WeatherFront` (coverage maps), `WindField` (cloud motion, wave direction, wind volume), `SurfaceWetness`, `ShelterMask` (puddle capacity) | — |
| [renderer](renderer.md) | `RenderGraph`, `PassBuilder`, `RenderFeature`, `View`, `FrameContext` | `EnvironmentFeature`; `EnvironmentOutputs` |
| [lighting-gi](lighting-gi.md) | Froxel light lists, VSM `shadow_atlas`, `RadianceCache` bindings, reflection result for water | Sky SH/cubemap and transmittance LUT for `SkyLight` and sun illuminance; `cloud_shadow` |
| [materials-shaders](materials-shaders.md) | `MaterialDomain` (water, sky), `ShaderModule` | Shared shader functions `env_wetness()`, `env_snow()`, `env_fog_apply()`, `env_aerial_perspective()`, `env_wind()` for every surface/translucent material |
| [terrain-foliage](../world/terrain-foliage.md) | Heightfield for shore distance cooking | Wetness and snow material inputs and the global wind texture (`wind_volume`, `env_wind()`), all via materials and the render graph, not a crate edge back |
| [world-partition](../world/world-partition.md) | `CellId`, `CellState` (water bodies stream with cells), `OriginShift` | — |
| [vehicles](../simulation/vehicles.md), [gameplay-framework](../gameplay/gameplay-framework.md) | — | `WaterQuery` (via `euc_env_water`) |
| [vfx](vfx.md) | Smoke/fire density written by VFX into `media_density_target` before fog inject | `WaterQuery`, `WaterInteraction` events (VFX emits them for splashes), rain occlusion depth map, `wind_volume` and `WetnessParams` rain/snow rates (so VFX needs no time-weather edge) |
| [audio-engine](../audio/audio-engine.md) | — | `Underwater` component (in `euc_env_water`); rain rate and wind via time-weather directly |
| [post-upscaling](post-upscaling.md) | — | `Underwater` state and rain-on-lens intensity for lens effects |
| [asset-pipeline](../assets/asset-pipeline.md) | `Processor`, `DerivedDataCache` | Cook processors for shore fields, cloud noise |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `r.env.*` commands |

**Interface requests**

- To the README (§6 and §7.1): `WaterQuery` and `WaterBody` live in the server-safe sub-crate `euc_env_water` (still owned by this module), because dedicated servers must compile without `euc_renderer` (README §7.1 rule 5) yet need buoyancy. `euc_env_water` depends only on core/*, `euc_weather` and, since ENV-02, `euc_terrain` (the bed under the water and river splines; a peer edge in `layers.ron`). Vehicles should depend on `euc_env_water`, not `euc_env_render`.
- To [time-weather](../world/time-weather.md): `WorldClock` must carry the world-time value used for ocean phase (`f64` seconds) and `WindField` must expose an altitude-dependent sample (`sample(pos, altitude)`) for clouds.
- From [terrain-foliage](../world/terrain-foliage.md) (accepted): a global wind texture bound per frame. It is `EnvironmentOutputs::wind_volume` plus the `env_wind()` shader function (What to build 16).
- To [lighting-gi](lighting-gi.md): expose a per-cell night-light intensity scalar for sky light pollution (cheap derivative of its point clouds).

## Performance budgets

Console-baseline reference, same resolutions as [lighting-gi](lighting-gi.md). Environment's
GPU share is ≤ 2.5 ms single-player High and ≤ 1.0 ms competitive.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Total environment GPU, single-player High, storm over ocean | ≤ 2.2 ms | 2.8 ms | `bench_env_storm_ocean` |
| Total environment GPU, competitive (clouds 2D + fog Low) | ≤ 0.8 ms | 1.0 ms | `bench_150_pocket` |
| Atmosphere LUT update (when triggered) | ≤ 0.15 ms | 0.3 ms | per-pass timer |
| Volumetric clouds (async, 1/4 res, 1/16 per frame) | ≤ 0.8 ms | 1.2 ms | per-pass timer |
| Volumetric fog inject + light + integrate | ≤ 0.6 ms | 0.9 ms | per-pass timer |
| Ocean FFT (3 cascades, 256²) | ≤ 0.15 ms | 0.25 ms | per-pass timer |
| Water shading at 50% screen coverage | ≤ 0.5 ms | 0.8 ms | `bench_harbour` |
| `WaterQuery::sample` CPU | ≤ 80 ns | 150 ns | `bench_water_sample` |
| `sample_batch`, 64 points | ≤ 2 µs | 4 µs | `bench_water_batch` |
| Cloud noise set cook (128³ + 32³ + 256², 4 workers, cache miss) | ≤ 2 s | 4 s | `bench_cloud_noise_cook` |
| Server water update per tick (CPU FFT 64², 128 Hz) | ≤ 0.05 ms | 0.1 ms | `euc.r.env.water.update` span |
| CPU/GPU water height agreement | ≤ 0.15 m | 0.25 m | `test_water_agreement` |
| GPU memory (High) | ≤ 170 MB | 220 MB | RHI memory tags |

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| Hillaire 2020 reference implementation (Unreal/Sébastien Hillaire public sample, MIT) | — | 1 | Port of LUT shaders for v1 sky | Sample code, single view | Port to Slang in our shader library; add night sky, light pollution, weather Mie. Why: own code, all backends |
| `bevy_atmosphere` / Bevy atmosphere module (study) | latest (verify) | Reference | Readable WGSL atmosphere code | Tied to Bevy | Read only |
| CPU FFT (in-house, `euc_env_water`) | — | 2 | The wind sea's queried grid (32² to 256²) | `rustfft` picks its code by processor, so its bits differ between machines | Built (ENV-33): a scalar radix-2 transform in `f64`, the same bits everywhere |
| GPU FFT (in-house compute shader) | — | 2 | Ocean cascades | No suitable portable crate | In-house from v2 (small: Stockham radix-2/4, 256²) |
| Nubis cloud papers (Schneider, Guerrilla, SIGGRAPH 2015/2017/2022) | — | 2 (technique) | Cloud model | — | In-house implementation |
| `noise` crate | latest (MIT/Apache) | 0 | Cook-time Perlin-Worley generation (via `euc_math` noise where available) | CPU, slow at 128³ | Prefer `euc_math` noise; GPU bake in v2 |
| `oceanwaves`-style Tessendorf references (various MIT samples) | — | Reference | Spectrum parameter validation | — | Read only |

No open-source Rust crate covers production sky + clouds + water at our scale; the module is
in-house from v1, with third-party code limited to cook-time noise.

## Everything needed to be fully operational

- **Renderer and lighting integration**: shared froxel grid, shadow atlas and radiance cache
  bindings; composite order defined in the renderer's pass graph (opaque → water → sky and fog →
  translucents).
- **Shared shader functions** registered with [materials-shaders](materials-shaders.md) so every
  material gets fog, aerial perspective, wetness and snow without per-material work.
- **Cook processors**: shore distance fields, cloud
  noise sets, star catalogue import.
- **Editor UI** (world-editor (studio)): sky/atmosphere panel with presets,
  time-of-day scrubber (drives a preview override of `WorldClock`), weather preview selector,
  water body spline tool with live preview of the current, fog volume gizmos, ocean spectrum editor
  with live preview, debug view menu.
- **Content**: presets (clear, overcast, storm, fog, smog, snow), reference scenes:
  `harbour` (ocean + boats), `river_valley`, `city_rain_night`, `mountain_fog`, `aircraft_clouds`.
- **Test data**: reference sky radiance from a spectral path tracer (e.g. our path-traced mode
  with spectral atmosphere) at 12 sun angles; recorded boat-physics traces for agreement tests.
- **Server support**: `euc_env_water` in the dedicated server build with ocean and river data.
- **Docs**: environment artist guide, water authoring guide, `AGENT.md`.

### Definition of done (v1, P4)

- [ ] Sky, atmosphere, sun/moon, stars render correctly across a 24-hour cycle.
- [ ] One cumulus + one cirrus layer with cloud shadows driven by `WeatherState`.
- [ ] Volumetric fog with sun, local lights, `FogVolume`s and dust.
- [ ] Hard-limit budgets met on a P4 course; debug views and agent surface live.

v2 (P5) adds: ocean, lakes and rivers, with `WaterQuery` live on client and server
and the agreement test passing; wetness and puddles in rain; interaction ripples and wakes,
underwater, caustics, snow accumulation, fly-through clouds; deterministic in-house CPU FFT (ENV-33).
v3 (P7) adds: hurricane-class storms, spectral sky,
neural cloud upsampling, all target budgets at 200 km².

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | LUT parameterisation round-trips, star coordinate transforms, moon phase vs `WorldClock`, JONSWAP spectrum integrals | ≤ 1e-4 relative error |
| Golden (image) | Sky at 12 sun angles vs spectral reference | FLIP mean ≤ 0.05; luminance within 5% |
| Golden (image) | Reference scenes per preset and tier vs last approved | FLIP mean ≤ 0.01 |
| Determinism | `WaterQuery` on server and client builds, x86-64 and ARM64, 1M random samples at 100 ticks | Bit-identical on every platform |
| Agreement | CPU `WaterQuery` height vs GPU readback of rendered surface at 10k points | ≤ 0.15 m p99 (target), 0.25 m max |
| Physics integration | Boat floating in `harbour` for 10 min (server-authoritative, client predicted) | Zero buoyancy-caused reconciliations > 5 cm |
| Temporal | Clouds and fog under 300 km/h camera and 500 km/h flight | No visible ghost trails (history-rejection metric ≤ 2% of pixels flagged) |
| Leaking | Fog/sky in sealed tunnel with sun overhead | In-scatter ≤ 1% of exterior |
| Large world | Ocean and sky at 90 km from origin vs origin | FLIP ≤ 0.01; `WaterQuery` delta ≤ 1e-4 m |
| Perf | Benchmarks in Performance budgets | Hard limits block merge; > 5% regression blocks unless approved |
| Soak | 24-hour accelerated day/night cycle with weather transitions | No hitches; memory growth ≤ 1% |
| Fuzz | Water shape deserialisers | 1 CPU-hour nightly, zero crashes |

## Implementing with AI

### Task slicing (in order)

1. **`euc_env_water` skeleton and `WaterQuery`** with flat-water lakes, then Gerstner swell, then CPU FFT cascade. Gate: determinism and perf tests. This is first because vehicles depend on it.
2. **Atmosphere LUTs + sky + aerial perspective**. Gate: sky goldens.
3. **Sky light capture** for lighting. Gate: integration test with lighting's `SkyLight`.
4. **Volumetric fog** on lighting's froxels. Gate: leaking test, budgets.
5. **Clouds v1** (one layer, coverage from weather), then cloud shadows. Gate: goldens, temporal test.
6. **Ocean GPU FFT + projected grid + shading**. Gate: agreement test.
7. **Rivers and lakes, with currents round rocks**. Gate: goldens, boat drift test.
8. **Wetness/puddles/snow shader functions** (with materials owner). Gate: city rain golden.
9. **Ripples, underwater, caustics** (v2). Gate: goldens, perf.
10. **Editor panels** (editor crate).

### Context to give agents

- This doc's relevant "How it works" subsection, time-weather's clock, weather, wind and wetness, and
  `WindField` APIs, lighting froxel layout, renderer pass API, papers named above.

### Invariants to put in every prompt

1. Environment never mutates weather or time; it only reads `EnvironmentSnapshot`.
2. `WaterQuery` is deterministic, lock-free and has no renderer dependency.
3. Visual-only detail (detail cascades, ripples) never changes `WaterQuery` results.
4. All radiance is physical and linear; no exposure baked into sky values.
5. All world-space structures are camera-relative and survive `OriginShift`.
6. Fog and clouds share lighting's froxel grid and shadow data; no duplicate shadow rendering.

### Known traps for agents

- Using `f32` world positions in ocean phase or river UVs (precision loss at 90 km); tests run far from origin.
- Sampling wall-clock time for wave animation (breaks determinism); time comes only from the `EnvironmentSnapshot`.
- Making `WaterQuery` call into GPU readbacks (latency, server incompatibility).
- Over-darkening fog in tunnels by ignoring the sheltered/occlusion map.
- "Fixing" cloud temporal artefacts with more steps instead of correct reprojection (budget blow-up).

### Human review required

- Changes to `WaterQuery` semantics, ocean determinism, golden re-baselines, and budget changes.

## Agent surface

Namespace `r.env.` (time-weather owns `env.`). Reads need `world.read`, `r.env.capture` and
`r.env.golden_compare` need `capture`, and the override commands need `world.write` (overrides are
session-scoped and never replicated).

| Command | Input | Output | Side effects |
|---|---|---|---|
| `r.env.override_time` | `{hours, day_of_year}` | `{ok}` | Render-only time override for captures |
| `r.env.override_weather` | `{preset \| WeatherState json}` | `{ok}` | Render-only weather override |
| `r.env.clear_overrides` | — | `{ok}` | Removes overrides |
| `r.env.water_sample` | `{positions: [WorldPos], tick?}` | `[WaterSample \| null]` | None |
| `r.env.list_water_bodies` | `{bounds}` | `[{id, kind, entity}]` | None |
| `r.env.capture` | `{buffers: ["sky","clouds","fog","water","wetness"]}` | `{images: [asset_ref]}` | Writes capture |
| `r.env.pass_timings` | `{frames}` | `[{pass, mean_ms, p99_ms}]` | None |
| `r.env.golden_compare` | `{scene, preset, tier}` | `{flip_mean, diff_image}` | None |
| `r.env.validate_water` | `{cell}` | `{issues: [..]}` | None (checks shapes, rocks, agreement) |

Invariants exposed (`r.env.invariants`): the six invariants above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P4 | Hillaire sky, one-to-two cloud layers, froxel fog with dust | P5 needs water (`WaterQuery` for boats) and rain |
| v2 | P5–P6 | FFT ocean, rivers/lakes, `WaterQuery` with an in-house deterministic CPU FFT (ENV-33), wetness/puddles; ripples/wakes, underwater, caustics, snow, fly-through clouds, 3 cloud layers | Flagship needs storm-scale weather visuals or budgets missed by > 10% at 200 km² |
| v3 | P7 | Spectral sky, hurricane/tornado-class cloud systems, neural cloud upsampling, shoreline breaking-wave simulation, river interaction at gameplay level (dams, floods) via time-weather events | — |

## Risks and open questions

- **Cross-platform float determinism of `WaterQuery`** (FMA, transcendental differences). Mitigation: deterministic float mode from `euc_math`, polynomial approximations for sin/cos in the CPU model, an in-house FFT (ENV-33).
- **CPU/GPU water mismatch** making boats look like they float above or sink into waves. Mitigation: shared spectrum, visual-only detail capped at 0.15 m amplitude, agreement test.
- **Fog over-darkening competitive visibility**. Mitigation: competitive mode caps fog extinction (`r.env.competitive_max_extinction`) and the anti-cheat/fairness review checks that visibility does not differ by tier.
- **Cloud cost at 120 fps**. Mitigation: competitive tier uses 2D cloud layer + cached 3D clouds updated at 1/64 per frame.
- **Open question**: should rivers support gameplay-relevant dynamic level changes (floods) in v3? Needs a time-weather decision.
- **Proposed**: none (the `euc_env_water` sub-crate stays inside this module; see Interface requests).

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| ENV-D1 | Hillaire 2020 LUT atmosphere | Scales to any altitude, cheap, physically based | Preetham/Hosek analytic skies (no altitude, no multi-scatter) |
| ENV-D2 | Raymarched Nubis-style clouds at 1/4 res with temporal reprojection | Proven quality/cost; supports fly-through | Sky-box cloud textures (no parallax, no weather) |
| ENV-D3 | Fog froxels shared with lighting clusters | One light list, consistent lighting of media | Separate fog grid (duplicate culling) |
| ENV-D4 | One water spectrum, CPU and GPU evaluators | Gameplay and visuals agree; server-safe queries | GPU readback for queries (latency, no server); separate physics water (mismatch) |
| ENV-D5 | `WaterQuery` in server-safe `euc_env_water` sub-crate | Dedicated servers build without renderer | Trait in physics (wrong owner, and L2 cannot hold an environment type); query in vehicles (duplicated for swimming, AI) |
| ENV-D6 | Wetness/snow as shared material functions | Every material gets weather response for free; consistent | Per-material weather authoring |
| ENV-D7 | Ripples are visual-only | Keeps queries deterministic and cheap | Feeding ripples into buoyancy (nondeterministic, expensive) |
