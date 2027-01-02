# Lighting and GI (`euc_lighting`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-25 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | rendering |
| Layer | L3 World and systems |
| Crate(s) | `euc_lighting`, `euc_lighting_bake` (offline/low-end bake processor, `tools` feature) |
| Depends on | [renderer](renderer.md), [geometry](geometry.md), [materials-shaders](materials-shaders.md), [rhi](rhi.md), [asset-pipeline](../assets/asset-pipeline.md) (bake and card processors), [world-partition](../world/world-partition.md) (peer: cells, `OriginShift`), core/* |
| Used by | [environment](environment.md), [post-upscaling](post-upscaling.md) (exposure inputs), [vfx](vfx.md) (lit particles), [character-rendering](character-rendering.md), world-editor (studio) (lighting preview) |
| Phase first needed | P2 (v1 direct, cascaded shadows, screen-space GI), real-time GI and VSM by P4, v2 by P5 (RT GI, night city), v3 by P7 |
| Status | Design |

## Implementation status

**Done.** The Phase 2 path above, in `euc_lighting`. `LightingFeature` replaces the renderer's The `light_*` surface lives in `euc_lighting` behind its `tools` feature and reaches a session through `euc_agent_surface`'s session access; `euc_engine_mcp` registers it (LGT-13).
basic lighting resolve; `LightingHandle` sets lights, sky, probes, settings and debug views, and `sky_radiance` reads back the two hemispheres the resolve uses, which the environment's drawn sky can follow. `LightingHandle::set_sun_occlusion` takes a `SunOcclusion`, a map of the share of the first directional light that gets through occluders the cascades do not hold, lying on a horizontal plane and made along a stated direction; the resolve multiplies that light by the map where its ray through the surface crosses the plane. The environment's cloud shadows reach surfaces this way (ENV-06, done); without a map the resolve is unchanged. `LightingHandle::set_sky_sh` takes the sky's radiance as L2 SH (`ShL2`), which replaces the two hemispheres wherever the resolve, SSGI and SSR read the sky, and `set_sky_cubemap` a `SkyCubemap`, a cube texture of the sky with mip m prefiltered for GGX roughness m / (mips − 1): the resolve's indirect specular reads it at the surface's roughness where no probe covers the point, and an SSR miss reads its sharpest mip. The environment's sky capture sets both (ENV-14, done); without them the resolve is unchanged bit for bit. The forward-lighting contract (translucent surfaces) keeps the hemispheres.
Light components (`PointLight`, `SpotLight`, `DirectionalLight`, `SkyLight`, `LightCommon`) use
lumens, lux and nits, and are read from the ECS with `euc_physics::WorldTransform`. GPU
clustered assignment matches the CPU oracle `assign_lights`. The resolve uses GGX and Lambert
(`units::brdf_cos` is the CPU twin). The sun gets stabilised cascades with PCF and texel-sized
bias; up to `r.shadow.max_local_lights` spot lights (one map) and point lights (six cube faces)
get shadow maps. GTAO, screen-space GI, the temporal and à-trous `Denoiser`, L2 SH probe
volumes with a binary file format, and `bake_probes`, which renders cube maps through the
renderer. GPU timestamps per pass through `LightingHandle::pass_timings`. GPU tests on lavapipe
cover point light falloff against the CPU BRDF, sun, spot and point shadows, cascade choice by
distance, AO in a corner, 300 lights in froxels against the CPU, SSGI bounce from an emissive
wall, and a baked sky's SH irradiance with a file round trip. All 15 lighting settings the
code reads are live. Casters whose material has an alpha-tested shadow pipeline in the GPU scene (masked materials, MAT-01) draw with it, cut out by their mask. Other shadow casters draw through the renderer's `ScenePipelines::shadow` pipelines, which add slope-scaled raster depth bias (`SHADOW_SLOPE_BIAS` 2.0, `SHADOW_CONSTANT_BIAS` 0) on top of the receiver bias: a sun 4° above the horizon leaves no acne on open floor even with receiver bias off, and contact shadows stay (`grazing_sun_shadow_has_no_acne_and_keeps_contact`). The engine MCP server has `light_list` (a session's light entities), `light_get_settings` (a tier's shadow and GI settings with both biases) and `light_pass_timings` (a built-in scene through the feature on this machine's GPU). The resolve multiplies GTAO by the material occlusion in the G-buffer's albedo alpha, for diffuse and specular indirect light, and `LightingDebug::Ao` shows the product (`material_occlusion_darkens_indirect_light_with_gtao`, MAT-02).

**Done (budget measurement, LGT-02).** `bench::LightingBench` renders a city block (a ground plane, ten by ten buildings, a sun and optional street lights) through the lighting feature and sums its GPU pass timings per frame after a warm-up. `bench_city_day`, an ignored test the perf gate runs, records that total for the "city day" budget row at High and 1440p. `bench::measurable` refuses a software rasteriser or an adapter without timestamp queries, and the benchmark then records nothing, so a CPU's timings never pass or fail a GPU budget. The other budget rows' benchmarks are not written yet, and no samples from the reference GPU are in the baselines.

**Done (path-traced reference, LGT-03).** `reference` (behind the crate's `reference` feature, which only its own tests turn on, so no shipping build carries it and no renderer feature calls it) is an unbiased progressive path tracer for ground truth. A `RefScene` holds triangles with Lambertian materials (albedo and emitted radiance in nits), a uniform sky radiance and an optional sun in lux, with builders for quads, boxes, convex spheres, the white furnace, a closed emissive furnace and a Cornell box. `Bvh::build` splits on the CPU at the median of the widest centroid axis into flattened nodes, deterministically. `trace_cpu` is the CPU oracle and `PathTracer` traces the same nodes in one compute kernel, sixteen samples per pixel per dispatch into an accumulation buffer. Both run the same estimator: jittered camera rays, emission where a path hits it, the sun by a shadow ray at every bounce, the sky where a path escapes, cosine-weighted bounces and Russian roulette from the fourth bounce, with every random number from a PCG hash of pixel, sample and seed, so a seed always traces the same image. Tests: `white_furnace_returns_the_sky` (albedo 1 and 0.5, within 2%, CPU and GPU), `closed_furnace_converges_to_emission_over_one_minus_albedo` (radiance 2 within 2% at 256 samples, and the error at 256 samples under a third of that at 16), `sun_on_a_plane_is_lambert`, `bvh_finds_the_nearest_hit` (against brute force), and `gpu_matches_the_cpu_oracle_on_the_cornell_box` (quarter means within 5%, same seed same image).

**Done (contact shadows and SSR, LGT-04, done).** Contact shadows are traced inline in the resolve for the sun and for the local lights that have a shadow map this view, when `r.shadow.contact` is on and the light has `contact_shadows` (on by default, `LightCommon::contact_shadows` and `LightDesc::with_contact_shadows`; a light that casts no shadows casts no contact shadows). Each ray marches `r.shadow.contact_steps` jittered steps up to `r.shadow.contact_length_m` (0.95 of the distance for a lamp) through the linear depth, skips samples at or behind the receiver's own facet plane (rebuilt from the neighbouring depths, so normal maps do not tilt it, within one pixel's depth step), and is combined with the shadow map by `min`. SSR is a new pass at render size, `lighting.ssr`, after SSGI: one GGX visible-normal ray per pixel (spherical caps) below `r.gi.ssr_max_roughness`, a linear screen-space march of `r.gi.ssr_steps` steps with an interval test and four bisection steps, hits read from last frame's lit HDR reprojected with motion vectors, and a confidence from the screen edge and roughness that blends to the fallback: the L2 SH probe volume in the reflected direction, or the sky hemispheres. The denoiser's temporal pass accumulates it with variance clipping (`DenoiseSignal::Specular`, history of 16) into `lighting.reflections`, which the resolve uses in place of the probe lookup. `r.gi.reflections` gains `probes`, and `hybrid` and `hwrt` run as `ssr`; competitive rules fix both effects on and cap their steps at the Medium values. Probe bakes turn both off. `view_pos` now reconstructs view positions with the TAA jitter, so short screen-space rays do not self-shadow under jitter, and `brdf_cos` lives in `BRDF_WGSL`, shared by the resolve and the reference. Debug views `Reflections` and `ContactShadows`. Limits: off-screen reflections are L2 SH and so soft until reflection captures arrive (LGT-17); hits are one frame late and miss translucents and particles drawn after lighting; the march is full-resolution and linear, without Hi-Z. The reference gains GGX materials (`RefMaterial::surface`, one-sample GGX and cosine mixture through the engine's BRDF on CPU and GPU) and point lights (`RefPoint`, up to `MAX_POINTS`). Tests: `contact_shadows_match_the_reference`, `wet_night_street_matches_the_reference`, `ssr_falls_back_offscreen`, `screen_space_effects_toggle_by_settings`, `contact_shadows_leave_open_ground_lit_under_jitter`, and in the reference `point_light_on_a_plane_is_inverse_square`, `ggx_under_the_sun_matches_the_brdf`, `smooth_metal_reflects_the_sky_by_schlick`, `ggx_furnace_never_gains_energy` and `gpu_matches_the_cpu_oracle_on_the_wet_street`. `LightingBench::city_night_wet` and the ignored `bench_city_night_rain` (total and reflections rows) and `bench_city_night_rain_competitive` measure them on real GPUs.

**Built (sky reflections by roughness, LGT-56, review).** Without a sky cubemap a surface's sky reflection used to pick the upper or lower hemisphere by the sign of the reflected direction, which drew a hard line across matte surfaces. It now spreads by roughness. With the sky as SH, each band is scaled by how much a GGX lobe of that roughness keeps of it (`specular_bands`, `ShL2::specular`). With two hemispheres, the share of the upper one is the lobe's part above the horizon (`refl_sky_share` in the renderer's shared WGSL, `captures::sky_share` on the CPU). Forward surfaces and translucents share the hemisphere rule. A mirror is unchanged. Probe reflections keep their SH as it is. Tests: `rough_surfaces_blend_the_sky_halves`, `specular_bands_follow_the_lobe`, `the_sky_share_follows_the_lobe`.

**Built (contact shadows around thin shapes, LGT-57, review).** A thin sheet near a surface, such as a hem, is hit by some rays' steps and missed by their neighbours', which drew dotted lines under a low sun. The march (`contact_shadow`) now skips samples on the pixels next to the receiver, takes no more steps than the pixels its ray crosses, and weighs a hit by four samples up to half a step either side, so a lone hit darkens little and a solid caster fully. On two hem scenes the lone dark pixels contact shadows add fall from 17.4 and 6.4 to 0.9 and 0.4. The cost is some contact shadow where a caster is thinner than a step: `contact_shadows_match_the_reference` moves from FLIP 0.0728 to 0.0771 (sun) and 0.0556 to 0.0593 (lamp), inside its bounds. Test: `contact_shadows_draw_no_dots_around_thin_sheets`.

**Built (contact shadows behind a raised shoe, LGT-62, review).** LGT-57's march still drew a patch of dots on the ground beside a raised shoe's shadow: a low ray passes behind the shoe for less than a step there, so jittered steps landed on it in some pixels and not in others. The march now takes its steps at the same places in every pixel, with no jitter, finds where each stretch behind a surface starts and ends by halving, and darkens by the stretch's length: none up to one step, which a step could miss, and fully from a step and a quarter. It replaces LGT-57's four samples round a hit. On three raised-shoe scenes the lone dark pixels contact shadows add fall from 30.2, 10.8 and 133.9 to 0, 0 and 16.7; what is left in the third is the ragged edge of a shadow, not dots. LGT-57's hems stay clean, at -0.5 and -0.3. `contact_shadows_match_the_reference` moves from FLIP 0.0771 to 0.0770 (sun) and 0.0593 to 0.0600 (lamp), inside its bounds. Test: `contact_shadows_draw_no_dots_behind_a_raised_shoe`.

**Built (contact shadows where light passes behind a shoe, LGT-63, review).** LGT-62 still left thin dashed lines and specks on the pavement behind a walking shoe. Light that passes well behind the shoe reaches that ground, but every surface was assumed 0.1 m deep, and there the ray runs about that far behind it, so samples counted as blocked in some pixels and as past the shoe in others. A surface is now assumed a step and a half deep, at least 3 cm and at most 10 cm, or 1% of the view depth if that is more: 3.75 cm at High. On three views of a bent shoe the lone dark pixels contact shadows add fall from 28.2, 17.4 and 11.0 to 0, 1.5 and 5.4, and in LGT-62's third view from 16.7 to 0. `contact_shadows_match_the_reference` moves from FLIP 0.0770 to 0.0753 (sun) and 0.0600 to 0.0589 (lamp). A caster thicker than that along the ray loses the part of its contact shadow that lies deeper. The shadow map draws that part except within its bias of the contact, where nothing does. Test: `contact_shadows_draw_no_lines_where_light_passes_behind_a_shoe`.

**Built (contact shadows only where the shadow map may miss, LGT-64, review).** On the screen, how far a surface reaches behind what it shows is a guess, so a ray over lit ground that passes behind a raised shoe still darkened part of the strip of light between the shoe and its shadow. Nearly all of that came from stretches that start a hand or more from the ground, where the shadow map is right. A stretch now counts in full only if it starts within the shadow map's own blind spot, fades past that, and stops counting at twice it. The blind spot is the map's receiver bias, raster slope bias and filter radius, six texels by default, over the cosine between the surface and the light: about 9 cm for a sun 10° up in the first cascade at the defaults, and longer with coarser maps. The march stops there too. Where no cascade reaches, or the light's static shadow comes from a baked mask, every stretch counts as before, so that ground keeps the old gap. Under `baked`, a receiver with neither a lightmap nor a probe mask gets the short reach, though the map leaves baked casters out; and a caster that no map holds loses its contact shadow past the reach. With the default maps contact shadows now change little: against the path-traced reference the sun scene scores 0.0626 with and without them, where they made it slightly worse before (0.0628), and the lamp scene 0.0508 against 0.0509 (0.0507 before). On two views of a bent shoe the lit ground that contact shadows darken falls from 14.9 and 15.9 pixels to 0, and they add no lone dark pixels in any shoe scene. The reference scenes, whose maps are coarse on purpose, keep their FLIP to four places. Test: `contact_shadows_leave_the_light_behind_a_raised_shoe`.

**Done (area and emissive-mesh lights, LGT-05, done).** Three area light kinds join point and spot lights in the clustered list, in nits: rectangles (`AreaShape::Rect` on the `AreaLight` component, `LightDesc::rect` and `LightDesc::quad`), discs (`AreaShape::Disc`, `LightDesc::disc`) and triangles (`LightDesc::triangle`, for emitter parts), one- or two-sided. `GpuLight` stays 64 bytes; froxels test an area light's sphere (range plus the shape's extent) and, one-sided, the half-space in front of it. The resolve shades them by linearly transformed cosines (Heitz et al. 2016): GGX by a 64 × 64 table of inverse matrices and Fresnel weights per roughness and view angle, fitted by `ltc_fit` to the engine's own `brdf_cos` and written by `examples/fit_ltc.rs` (the table reproduces from the fit, and `ltc_fit` is behind the `reference` feature), Lambert by the exact form factor, polygons clipped to the horizon and discs by their sphere-clipped form factor. LTC accuracy against quadrature of the BRDF: about 1–3% for lights in the lobe at view angles up to 30°, about 1.3% mean and 10% worst of the lobe's albedo over all views, and up to about 60% relative on lights that hold under 1% of the lobe at grazing views, the limit of a single isotropic lobe. Polygons are clipped to the shading horizon before the lobe maps them and again after, a deliberate deviation from Heitz et al. 2016, whose single clip lets a grazing lobe pick up light from below the surface; a disc wholly below the horizon gives nothing, and one that straddles it keeps a small leak. `r.light.area_shading` `point` shades each as a cosine-lobed point at its centre instead (Low). Rectangles and discs that cast shadows get cube shadow maps from their centre, so their penumbrae are hard. An `EmissiveMeshLight` turns a GPU-scene instance's emission into lights: `LightingHandle::add_emitter` merges an `EmitterMesh`'s triangles once into at most 32 parts (coplanar parallelogram pairs become quads), and every frame the parts are posed by the instance's transform and lit by its material's and override's emission times `scale`, until the instance is hidden or despawned. The parts are drawn emitters: the resolve leaves their emission out of `lighting.gi_source`, the copy that SSGI, SSR and probe bakes read next frame, so GI does not count that light twice. `r.light.emissive_meshes` turns emissive-mesh lights off; competitive rules fix `r.light.area_shading` to `ltc`. Limits: no tube or IES lights; penumbrae from the centre only; emitter parts and triangles cast no shadows; at most 32 parts per emitter; an `AreaLight` is not drawn; the sketch's `EmissiveMeshLight::sample_weight` and `AreaShape::Tube` are not built, and the built `EmissiveMeshLight` names its emitter and instance. The reference gains area lights (`RefArea`: quads and discs, transparent sheets sampled by next-event estimation with per-light MIS on CPU and GPU). Tests: `area_lights_match_the_reference` (five rect and disc cases, every one under the High ceiling and closer to the reference than point shading), `emissive_mesh_lights_neighbour`, `emissive_mesh_lights_follow_their_instance`, `area_light_shadows`, `area_lights_toggle_by_settings`, `area_lights_shade_as_the_cpu_twin_predicts`, `area_lights_land_in_the_right_froxels`, `probe_bakes_leave_out_emissive_mesh_lights`, the LTC unit tests in `ltc.rs` and `ltc_fit.rs`, and in the reference `rect_light_on_a_plane_matches_the_form_factor`, `disc_light_on_a_plane_matches_the_form_factor`, `ggx_under_a_rect_light_matches_quadrature`, `area_lights_are_seen_only_when_visible` and `gpu_matches_the_cpu_oracle_with_area_lights`. `LightingBench::add_signs_and_floodlights` and the ignored `bench_city_night_signs` measure them on real GPUs.

**Done (disc lights near their plane, LGT-18, done).** A disc gives 0 at points within 1e-5 m of its plane, on the GPU and the CPU twin, as the design says. The cubic behind a disc's form factor now takes its two small roots from Vieta's formulas rather than the trigonometric form, whose values cancelled in f32 near the plane (up to 9e-3 of form factor where the truth is near 0). Against an f64 twin, the error near the plane is now about 1e-6, and test 6 checks that every floor pixel is finite.

**Done (forward light, REND-07, done).** Every frame, at the end of `prepare`, lighting publishes its directional lights (shadowed first, then brightest, at most four, each colour times intensity) and the sky's two hemisphere radiances to the renderer's `ForwardLight` for forward passes, and translucent instances (`MATERIAL_FLAG_TRANSLUCENT`) cast no shadows. Tests: `forward_light_follows_the_lighting_sun_and_sky`, `translucent_casters_leave_shadow_maps_unchanged` and `forward_brdf_matches_brdf_cos`.

**Done (forward lighting v2, LGT-14).** Per view, lighting publishes to the renderer's forward-lighting contract: `forward.view_light` (a 432-byte `ForwardViewLight`: the froxel grid's parameters, the sun's cascades and their filter, the probe grid), `forward.lights`, `forward.froxel_grid`, `forward.froxel_lights`, `forward.probes` and `forward.cascades` (allocated with at least two layers, so a one-cascade setting still binds as an array). Four outputs were renamed to the contract's names: `lighting.lights`, `lighting.froxel_grid`, `lighting.froxel_lights` and `lighting.shadow_cascades` are now `forward.lights`, `forward.froxel_grid`, `forward.froxel_lights` and `forward.cascades`, and the crate's `LIGHT_BUFFER`, `FROXEL_GRID`, `FROXEL_LIGHTS` and `CASCADE_SHADOWS` constants alias the renderer's. `GpuLight` is the renderer's `ForwardLocalLight` byte for byte (`From<GpuLight>`, with compile-time checks of the stride and kind codes), and `ProbeVolume::gpu_coefficients` is the probe buffer both read. `LightingHandle::forward_view_light` returns what a view was given. Forward surfaces take the directional lights (the first through the cascades, with the resolve's PCF), the froxel's local lights unshadowed, area lights as points, and the probes or else the sky; the opaque resolve is unchanged. Lit particles (VFX-07) take the same forward lighting per vertex. Tests: `translucent_at_full_opacity_matches_its_opaque_twin` (the golden: the opaque resolve is the oracle for the same pane drawn translucent at alpha 1), `one_cascade_still_shadows_translucent_surfaces`, `forward_view_light_follows_the_view`, `gpu_light_is_the_forward_record`, `forward_local_twin_matches_the_lighting_oracles` and `forward_probe_twin_matches_probe_volume_sample`.

**Built (sun occlusion for forward passes, ENV-26, done).** While lighting has a `SunOcclusion` (the environment's cloud shadow map), each view imports its texture under the renderer's `forward.sun_occlusion` and writes its frame into `forward.view_light`, so glass, translucent materials and particles lit through `fwd_direct` take the occlusion the resolve applies to the opaque scene.

**Built (lighting volume, LGT-16, done).** Per view, lighting writes a coarse lighting volume for forward passes, on its own light grid subdivided `r.light.volume_detail` times along each axis (1 on Low and Medium, 2 on High and Ultra): in each cell, the L1 spherical harmonics of the light arriving at its centre (the local lights in the cell's froxel, shadowed where they have a shadow map, area lights as points, no nearer than half a cell; plus the L1 part of the probes, else the sky's SH, else the hemispheres) and the share of the first directional light that reaches it (the cascades times the sun occlusion map). The `lighting.volume` compute pass writes it into `forward.lighting_volume`, a transient `Rgba16Float` 2D array (four texel blocks a cell, a layer a slice of cells), and `forward.volume` describes its grid; the renderer's contract reads it at group 2 bindings 13..=15 (`fwd_volume_irradiance`: the directional lights exactly, the first times the visibility, plus the SH's irradiance; `fwd_volume_isotropic`: the mean radiance). It is for what is drawn too often to walk a light list: lit particles at weather scale, later cards and the fog's ambient. A view in which nothing reads it culls the pass and the texture, so it costs nothing and the frame is unchanged; `r.light.volume` off publishes nothing and readers fall back to the directional lights and the forward ambient. It is separate from the fog's froxel grid, which holds a medium and must be fine for god rays; the volume holds light and is coarse. `volume.rs` is the CPU twin (`VolumeGrid`, `ShL1`, `volume_cell`), and `LightingHandle::read_volume` reads a captured volume back. Tests on lavapipe: every cell against the twin within 1%, the sun's visibility under a roof, the sealed-room gate, local shadows in the volume, the contract's reader against its twin, the fallback, the cull and the settings. Limits: one lookup of the sun's shadow per cell (no jitter or history); no particles read it yet (VFX-27).

**Built (reflection captures, LGT-17, done).** A reflection capture (`euc_lighting::captures`) is a cube map of the light around a point, placed as a box (centre, half extents, rotation) with a blend margin: mip 0 is the radiance, mip `m` is GGX-prefiltered for roughness `m / (mips − 1)` (ENV-14's convention), down to 4 texels a face. Captures are baked offline: `euc_lighting_bake`'s cook step `euc.lighting.capture_bake` traces every texel with the probe bake's CPU path tracer and prefilters with only `+ − × ÷ √`, so the `MRCP` bytes are the same on every machine and worker count and are cached; low-end machines pay a lookup and the memory of the captures they keep, and rendering captures at run time for the time of day is LGT-24. `LightingHandle::set_reflection_capture` places a capture by `CaptureId`; each view picks its nearest `r.gi.captures_per_view` (by distance to the box) and orders them smallest box first, a pool of `r.gi.capture_slots` cubes in one `Rgba16Float` cube array holds them (uploaded when one becomes resident, evicted least recently used), and `r.gi.reflection_captures` turns them off. The resolve's indirect specular, SSR's misses and rough surfaces (`ambient_specular`) and translucent surfaces (the forward contract's `fwd_specular_radiance`, bindings 17..=19) read each capture's share in turn (0 outside its box, smoothstep to 1 at the margin) in the direction from its position to where the reflected ray leaves its box, and hand the rest to the probes or the sky; with no capture over a point the image is unchanged bit for bit. `capture_specular` is the CPU twin. Tests: the twin on the GPU (mean 0.12%), SSR's off-screen fallback against the path-traced reference (FLIP 0.0715, ROI 0.105 against 0.978 without), translucent at full opacity against opaque, determinism of the bake. Limits: captures hold the light of their bake; at most 16 a view (64, read through per-froxel lists, since LGT-26); the bake sees Lambertian surfaces only. Cube arrays are required: every desktop backend has them; a WebGL2 build has none and gets probes only.

**Built (BC6H reflection captures, LGT-25, done).** Captures are baked as BC6H by default: the bake encodes each mip's 4×4 blocks with the texture cook's encoder (`euc_asset_pipeline::bc6h_encode_block`, as lightmaps are), deterministically, into `MRCP` v2 (an encoding byte, then halves or blocks; `CaptureBakeSettings::encoding`). A 128² slot costs 128 KiB on the GPU instead of 1 MiB, and the copy the handle keeps is as small. The slot array is `Bc6hRgbUfloat` where the GPU has BC, else `Rgba16Float` decoded at upload; one encoding per handle. No binding, shader or PSO changes. The twin reads the decoded blocks (mean 0.20% on the GPU) and the golden's FLIP against the path-traced reference is unchanged (0.0715). The cook's encoder writes mode 11 only, so the last mips of strongly coloured captures lose some of their weakest channel (mean 0.5% to 1.6%). Per-froxel capture lists and captures from cooked cells are LGT-26 and LGT-27.

**Built (capture roughness correction, LGT-28, done).** A capture's mip `m` is a GGX lobe of `α = r²` seen from its position; a point closer to the wall it reflects than the capture covers less of that wall with the same lobe, and a farther point more. The resolve's `ambient_specular`, SSR's fallback through it, and the forward contract's `fwd_specular_radiance` read each capture at `r' = min(r · √(t / ‖x − c‖), 1)`, `t` the distance from the point to where the reflected ray leaves the box and `‖x − c‖` the capture's distance to the same place (at least 1 mm), through `refl_capture_lod` in `CAPTURE_WGSL`; `GpuCapture::lookup` and `capture_roughness` are the CPU twin, and `capture_specular` takes the flag. Mirrors are unchanged. `r.gi.capture_roughness_correction` (on) sets a flag in the view's `CaptureBlock` (`counts.y`, so the block and every binding keep their size); off, the lookup is LGT-17's term for term. A WGSL change: every pipeline including `CAPTURE_WGSL` or `FORWARD_LIGHT_WGSL` compiles a new module and the translucent and lit particle material domains get new hashes; no layout or binding changes and no bake bytes change. Tests: the twin with the correction on (mean 0.14%, worst 4.1%) and off, BC6H (worst 7.1%), and a golden of LGT-17's off-screen scene with a 0.3-rough floor reflecting a 0.5 m strip, against the path-traced reference: full FLIP 0.111 against 0.139 uncorrected, 0.084 against 0.352 over the reflection; LGT-17's golden is unchanged (0.0715).

**Built (run-time reflection captures, LGT-24, done).** A capture can be placed to be rendered at run time (`LightingHandle::set_runtime_capture`, a `CaptureDesc` and a `CaptureRefresh`), with no baked texels. Each frame the lighting feature's scheduler (`captures::RuntimeCaptures`) picks at most one capture in flight and renders up to `r.gi.capture_faces_per_frame` of its faces (1/1/2/3 low to ultra; 0 pauses them) as capture views it adds to the frame through the renderer's `RenderFeature::extra_views`, seen from the capture's position as `bake_probes` sees its cubes: GI from the probes, no AO, SSR, contact shadows or captures. After each face's lit HDR a compute pass writes it into a staging cube in the GPU's cube convention; after the sixth it box-filters the cube's pyramid, copies mip 0 into the capture's slot of LGT-17's pool and prefilters every other mip there by GGX filtered importance sampling (256 Hammersley samples, each read at the pyramid mip its solid angle covers; within 3.7% L1 of the CPU `Prefilter`). The staging cube keeps a slot from ever holding half a capture, and a capture is read from the frame after its slot first held it. The next capture is the stale one the frame's main and editor views would read that covers most of them; a capture is stale when placed, when its slot went to another capture, on `refresh_reflection_capture`, when the first directional light turned more than `r.gi.capture_relight_deg` (2°) or its or the sky's colour changed by more than 1/32 since its render, and always for `CaptureRefresh::Always`. While a run-time capture is placed the pool is `Rgba16Float` with storage use and BC6H captures are decoded at upload (LGT-32 keeps the pool BC6H on a GPU with BC); `r.gi.runtime_captures` turns them off. `read_reflection_capture` reads a resident capture back as halves, so a tool can save a run-time capture as a baked one. Tests: LGT-17's golden with the capture rendered at run time (FLIP 0.0716 against the baked capture's 0.0715, bound 0.093), the slot's mip 0 against the bake's rays texel for texel and its mips against the CPU prefilter, the budget, the sun, and off changing nothing. Limits: one capture in flight; its faces see the scene as the bake does (no glossy surfaces in a capture); baked captures relit for low tiers are LGT-31's.

**Built (run-time captures kept as BC6H, LGT-32, done).** On a GPU with BC, run-time captures go into a `Bc6hRgbUfloat` pool: after the prefilter (which then writes an encode source of halves rather than the pool) a compute pass, `capture_encode`, encodes every mip of the capture to BC6H mode 11 by the texture cook's `bc6h_encode_block` algorithm step for step, one thread a block, into a buffer copied into the slot's six layers in the same pass. The steps WGSL leaves loose (half patterns, the 64/31 scale, rounding, 64-bit error sums) are integers, so on lavapipe every block is the CPU encoder's bit for bit (2,304 test blocks; 2,046 blocks of a rendered slot); the tolerance for other GPUs is ≥ 90% bit for bit and every block's error within 1.05 × the CPU's + 48 half steps². The pool stays BC6H while `r.gi.capture_bc6h` is on and the baked captures are BC6H (or none is placed), else it is LGT-24's halves; a device without BC always keeps halves. A 128² slot is 131,040 bytes instead of 1,048,320, plus one encode source and block buffer (1.2 MB). `read_reflection_capture` reads a BC6H slot back as blocks. LGT-17's golden with the capture as BC6H: FLIP 0.0716, the same as the halves. One new compute PSO (`lighting.capture_encode`); no existing PSO or material hash changes. Two-region BC6H (both CPU and GPU) is LGT-33.

**Built (relit baked captures and capture bench rows, LGT-31, done).** A baked capture can carry light terms so it follows the time of day without being rendered: `CaptureBakeSettings::relight` (`SunKeys`, up to 13 directions toward the sun) makes the bake trace each path once and keep, beside the radiance (the plain bake's bit for bit), what it owes to the static sources, the upper and lower sky per nit and the sun at each key per lux, each prefiltered and encoded as the capture (`MRCP` v3, `CaptureTerms`; captures without terms keep their v2 bytes and cache keys). While `r.gi.relit_captures` is on and such a capture is placed, the pool is written on the GPU; when the first directional light or the sky's hemispheres move from the light a capture's slot holds by `r.gi.capture_relight_deg` or 1/32 of a colour, `lighting.capture_relight` sums its terms, times the sky's colours and the sun's colour shared between the two nearest keys by angle, into its slot (halves, or BC6H through LGT-32's encoder), one capture a frame; `ReflectionCapture::relit` is the CPU twin. Relighting is a sum per texel, with no face render and no prefilter, and readers are unchanged. Goldens on lavapipe (a courtyard baked under noon light, lit by an evening one): the slot within a half step of the twin; on a key within 0.13% of a capture baked directly under the new light; 20° between keys mean 13.7% (stale 46.5%) and image FLIP 0.069 (stale 0.241). Four budget rows (capture face render, prefilter, BC6H encode, relight) with `bench_capture_*` benches that record on a real GPU; only lavapipe samples exist so far. One new compute PSO; no existing PSO or material hash changes. Limits: between keys sunlit patches cross-fade; point lights and emitters are static.

**Built (two-region BC6H, LGT-33, done).** `euc_asset_format::bc6h_decode_block` decodes every BC6H unsigned mode (the fourteen modes' bit layouts, endpoint deltas, the 32 two-region partitions and their anchors), bit for bit the GPU's own decoder on random blocks of every mode; the four reserved mode codes are refused. The texture cook's `bc6h_encode_block` keeps mode 11's search and, where a line through each region of the best partitions promises less error, fits the ten two-region modes (quantised within each mode's deltas, refitted by least squares, nudged) and writes whichever block has the least error, mode 11 on ties; deterministic, with only correctly rounded float steps. Every BC6H the engine cooks gains it: LGT-25's strongly coloured painted capture falls from a mean of 1.57% and a worst of 34% of a channel to 1.07% and 15%, a baked room from 0.53% and 16.4% to 0.46% and 15.2%; the off-screen golden is unchanged (FLIP 0.0715). `TEXTURE_PROCESSOR_VERSION` 4, `euc.lighting.lightmap_bake` version 2, `euc.lighting.capture_bake` version 3; the formats are unchanged. Run-time captures stay on mode 11 (LGT-32's GPU encoder, held to `bc6h_encode_block_mode11`); every reader decodes both, so baked and run-time captures share a BC6H pool. Two-region modes on the GPU are LGT-34. No WGSL, PSO or material hash change.

**Built (two-region BC6H in the GPU capture encoder, LGT-34, done).** The GPU capture encoder (`capture_encode`) runs the texture cook's two-region search after its mode 11 search, step for step (the 32 partitions scored by a line through each region, the best two fitted in the ten modes within their deltas, least-squares refits, anchor swaps, nudges) and writes whichever block has less error, as `bc6h_encode_block` does; integers wherever WGSL leaves floats loose, the mode tables checked against `euc_asset_format`'s. On lavapipe every block is the cook's bit for bit (2,304 test blocks, two-hue blocks, LGT-25's painted capture, and a rendered slot's 2,046 blocks); other GPUs are held to LGT-32's share and tolerance. Run-time captures now match baked ones: the painted capture's worst error falls from 34.2% to 15.3% of a channel (mean 1.57% to 1.07%). The search costs about 5× mode 11's encode on lavapipe (41 ms to 210 ms for a 128² capture's 8,190 blocks), once per capture render or relight, so it sits behind `r.gi.capture_bc6h_two_region` (on at High and Ultra, off at Low and Medium), which picks one of two variants of the encode pipeline: off, the encoder is LGT-32's. PSO change: `lighting.capture_encode`'s shader changes and `lighting.capture_encode_two_region` is new; no material hash changes.

**Built (APIPE-40, done).** The texture cook's two-region search now nudges every mode whose error after the refits is within 5/4 of the best mode's, not only the best, while run-time captures keep the best-only nudge, LGT-34's cost: the GPU capture encoder runs the same search with the ratio as a constant per pipeline variant (`enc_nudge`, `enc_five_quarters`, `enc_nudge_limit`, `capture_encode_wgsl(two_region, nudge_within)`), and the shipping `lighting.capture_encode_two_region` nudges within 1/1 (`CAPTURE_NUDGE_WITHIN`: the best block alone, the first of equal errors, so run-time captures are LGT-34's encoder byte for byte). Baked captures (the cook's encoder) and run-time captures can therefore differ in a few blocks, always in the cook's favour. Parity holds per policy (`runtime_captures`, every two-region block bit for bit on llvmpipe or lavapipe, crossed channels included): the 1/1 pipeline against `bc6h_encode_block_runtime`, and a 5/4 variant built only in the tests (`gpu_bc6h_encode_nudging`) against `bc6h_encode_block`. On lavapipe the two-region encode of LGT-31's capture is 151.1 ms (168.9 ms on main; mode 11 27.2 ms); the reference GPU's sample of `bench_capture_encode` against the 0.3 and 0.6 ms row is a VER-20 person check, and a 5/4 run-time nudge at Ultra waits on it (LGT-48). The capture and lightmap bake steps' cache-key versions now carry `TEXTURE_PROCESSOR_VERSION`, so an encoder change re-bakes them. No PSO layout changes; `lighting.capture_encode` and `lighting.capture_encode_two_region` share the changed source.

**Built (per-froxel reflection capture lists, LGT-26, done).** A point reads the reflection captures whose boxes reach its froxel, not every capture its view keeps: the cluster pass (`build_clusters`) tests each of the view's captures (an oriented box, in view space) against each froxel's box, grown by a pixel across and 0.1% of its depth range so a jittered or rounded point is never outside it, by separating axes, and writes a 64-bit mask a froxel (bit `i` capture `i` of the view's block) into the light-index buffer after the light indices; the block's header (`CaptureLists`) says where the masks start and how a point finds its froxel. The resolve, SSR's fallback and the forward contract project the shaded point to its froxel and walk the set bits in order, which is the block's order, smallest box first; a pixel's cost follows the captures over it. No new buffer or binding in the forward contract; SSR's pass binds the index buffer; the cluster pass binds the block. The block holds up to 64 captures (was 16; 6,192 bytes), each view keeps those in its frustum that cover most of it (`capture_coverage`, the bounding sphere's `(r / d)²`, a box holding the eye first), and `r.gi.captures_per_view` (now 1 to 64, defaults 8/16/32/64) is that resident set; `r.gi.capture_froxel_lists` turns the lists off (every point walks every capture). `cluster::assign_captures` is the CPU oracle. Tests: a point inside a capture always finds it marked in its froxel (random views, rotated boxes, perspective and orthographic), the masks read back equal the oracle (0 of 512 froxels differ), 24 rooms each read their own capture against the twin (mean 0.006%) where LGT-17's 16 a view leaves 8 rooms on the probes, the lists off change no pixel, and LGT-17's golden is unchanged (FLIP 0.0715, ROI 0.1052). Limits: at most 64 captures a view; a froxel's box is a bound on its frustum piece, so a long slice far away marks more than it covers; the cost was measured on lavapipe only.

**Built (mesh distance fields, LGT-08, done).** `euc_lighting::mesh_sdf` holds the cooked mesh distance field (`MeshSdf`, `MSDF` v1): the signed distance to a mesh's surface in its own space, on a lattice cut into bricks of 8³ samples spanning 7 cells (neighbours repeat their shared face, so a trilinear read is one brick), stored as `R8_SNORM` (±1 is `band_voxels` voxels, 4 by default) only where a sample is within the band; every other brick's index entry holds its side and a conservative lower bound of the distance anywhere in it, in whole voxels, for a tracer to step over. `MeshSdf::sample` is the CPU twin of a GPU read. `euc_lighting_bake`'s cook step `euc.lighting.mesh_sdf` makes one from a cooked mesh's positions and triangles: exact distances through a closest-point walk of the bake's BVH, the sign by a vote of 32 fixed rays (inside when more than a quarter first hit a back face, so open meshes keep an inside), an unsigned field for two-sided meshes, a resolution from the mesh's size (8 cells a metre, clamped to 8..64), bricks ruled out by their centre's distance before any sample, made through `CookCtx::par_map` with correctly rounded arithmetic, so the bytes are the same on any machine and worker count. Tests: a box and an icosphere against their exact distances, an open box's inside, an unsigned field, worker counts and the cache, pinned bytes, damage, the shell bound on size. Limits: nothing reads fields at run time until LGT-09; surface cards and running the step for every static mesh are LGT-29 and LGT-30; a field's size follows its surface area, so the spec's 2% of the cooked mesh holds only for dense meshes.

**Built (surface cards, LGT-29, done).** `euc_lighting::mesh_cards` holds a mesh's cooked surface cards (`MeshCards`, `MCRD` v1), the spec's `{card_count u8, cards: [{obb, axis, resolution_log2}]}`: up to six cards, one a signed axis (`CardAxis`, the way the surfaces it holds face), each a box in the mesh's own space (axis-aligned there; an instance's transform orients it) and a power-of-two resolution along each of its two other sides, plus the share of the surface the cards see and a flag that the mesh's hits are lit from its distance field instead. `euc_lighting_bake`'s cook step `euc.lighting.surface_cards` places them from a cooked mesh's positions and triangles: each triangle goes to the axis its normal is nearest (both ways for two-sided meshes), an axis holding at least 0.5% of the surface gets a card on the tight box of its triangles, at 16 texels a metre rounded up to a power of two in 4..128. A validator measures coverage with 4,096 area-weighted, stratified samples, each seen when it faces a card (cosine over 0.25), lies in its box and a ray from it along the card's axis leaves the box unhit; under 80% the mesh is flagged and the step warns. Correctly rounded arithmetic and integer counts, so the bytes are the same on any machine and worker count. Tests: a box and a sphere fully covered, two stacked slabs and a cup within 1% of their analytic coverage (64% and 68%, both flagged), an open box, a two-sided quad, slivers, worker counts and the cache, pinned bytes, damage, size (at most 198 bytes). Limits: one card an axis, so surfaces that face each other inside a mesh are not covered (the validator says so); nothing captures or reads cards until LGT-09; running the step for every static mesh is LGT-30.

**Built (fields and cards in the mesh cook, LGT-30, done).** `euc_lighting_bake::MeshGiProcessor` is an asset-pipeline `MeshProcessor` (a hook this WP added: `Cooker::add_mesh_processor`): registered with a cook, it writes beside every static mesh its distance field (`sdf/<mesh>`, type `euc.mesh_sdf`) and surface cards (`cards/<mesh>`, `euc.mesh_cards`) through LGT-08's and LGT-29's steps on the cook's step runner, so the bytes are the bakers', cached per mesh as well as with the scene, and double-cooked like any step. Skinned and morphing meshes get none; a scene's importer setting `gi_mesh` is `auto`, `off` or `two_sided`, and `gi_voxels_per_m` sets its density; the project's `r.gi.mesh_cook`, `r.gi.mesh_sdf_voxels_per_m`, `r.gi.mesh_sdf_max_resolution` and `r.gi.mesh_card_texels_per_m` are read from `config/lighting-gi.ron`. A degenerate mesh is skipped with a warning. The "Mesh distance fields and cards" budget row (`bench_mesh_gi_size`) measures fields and cards over cooked meshes on a corpus of engine-made meshes: 4.9% by bytes against the spec's 2% (a 12-triangle crate's field is 14 KB, a 327k-triangle statue's 0.7% of it); the target is unchanged and a person check. Limits: no engine binary registers the processor yet (the studio and tools do, as with source generators); far-field mips are not built.

**Built (mesh fields within the size target, LGT-49, done).** A field's bytes are `MSDF` version 2: the header as before, then the index and the bricks as one payload, each brick row's samples after its first stored as the difference from the one before, cut into frames of 64 KiB each, each a zstd frame at level 19 through `euc_compress` (a new dependency of `euc_lighting`, already in every client through `euc_io`) or raw when zstd does not shrink it. `MeshSdf::from_bytes` decodes it to the same bricks, so nothing that reads a field changed, and still reads version 1. The cook step is version 2 and its key holds `mesh_sdf_codec()` (the libzstd fingerprint and the level), so a libzstd change is a new key. No setting, band, floor or brick size changed. `bench_mesh_gi_size` now measures both sides as a package stores them (zstd at `io.zstd_level`'s default 9, a block compressed only when that saves a 4 KiB unit; the #984 review's ruling 1): on LGT-30's corpus fields and cards are **1.55%** of the meshes, from 1.90% before this WP (raw bytes 0.96%, from 4.9%; padded to 4 KiB blocks 2.35%). `from_bytes` walks the frame table and checks the index before it reserves any sample, so damaged bytes cannot make it allocate more than about the index's 1 MiB. Limits: a small mesh still pays more than its mesh (a 12-triangle crate's field is 719 bytes for a 413-byte mesh); the budget row's sample is a person's to write.

**Done (SDF GI's surface cache, LGT-09).** `euc_lighting::surface_cache` holds the surface cache of "Global illumination" item 3. A game registers a mesh's cards (LGT-29), its distance field (LGT-08) and the cards' captures (`capture_cards`: an orthographic ray a texel along the card's axis, per-triangle albedo and emissive, the geometric normal and the depth in the card's box) with `LightingHandle::add_gi_mesh`, and places instances (position, rotation, uniform scale) with `set_gi_instance`. The atlas is sized from `r.gi.surface_cache_budget` at 60 bytes a texel (2048² at 256 MB) and allocated by a quadtree buddy whose squares are cut into slots of one card shape, so thin cards pack; the layout depends only on the scene and the camera. Each frame, instances take a level by distance (`r.gi.surface_cache_lod_distance_m`, `r.gi.surface_cache_lod_bias`, 25% hysteresis, nearest first, the farthest evicted or dropped when full) and their captures are filtered down and uploaded; then whole cards, never-lit first and then by age over distance, are relit until `r.gi.surface_cache_update_texels`. Two compute passes, `lighting.surface_cache_light` and `lighting.surface_cache_combine`, light each texel by the sun and the point and spot lights, each shadowed by a sphere-traced ray through the instances' fields, and by one bounce of `r.gi.surface_cache_bounce_rays` stratified cosine-weighted rays reading the last frame's radiance of the card that sees each hit or the hemisphere sky on a miss (bounces accumulate over frames), and write `albedo × (direct + indirect) / π + emissive` into the radiance atlas, published with the scene and field buffers as `lighting.surface_cache.radiance`, `.scene` and `.sdf`, with `SURFACE_CACHE_TRACE_WGSL` to trace and read them. `CpuSurfaceCache` is the twin (the same arithmetic, no transcendental functions); the GPU matches it within 1% on lavapipe. It runs under `r.gi.method = sdf`, and `hwrt` until LGT-10, for registered instances only; no existing shader or pipeline changed, and the resolve reads nothing from it yet. Tests: the allocator, capture, residency, levels, a pinned layout, the update budget, Lambert sun, shadows, sky, a wall's bounce, point and spot falloff against analytic answers, the GPU against the twin, goldens at Medium and High, the feature running it only when on. Limits: area and emissive-mesh lights and the SH sky are not read; captures are per-triangle colours, not the material graph; the radiance cache, screen probes, the resolve and the gates are LGT-39 to LGT-42.

**Built (SDF GI's radiance cache and global distance-field clipmap, LGT-39, done).** `euc_lighting::sdf_clipmap` holds the global distance-field clipmap of "Global illumination" item 2: four levels around the camera (`r.gi.sdf_clipmap_resolution` voxels a side, the finest `r.gi.sdf_clipmap_voxel_m`, each level twice as coarse), each voxel a lower bound of the distance to any instance's surface in 32nds of a voxel, composed deterministically on the CPU from the mesh fields and stored toroidally by absolute world cell, so camera moves compose only the cells that come into view and origin shifts nothing; a dirty cell reads 0 (rays there read the exact fields) until composed within `r.gi.sdf_clipmap_update_cells` a frame. Each cell lists the instances whose mesh bounds come within two voxels, and every SDF GI ray, the surface cache's included (its per-instance walk is gone), skips empty space on the bound and reads the listed instances' exact fields near surfaces, so hits name their instance as before. `euc_lighting::radiance_cache` holds the radiance cache of item 4: four levels of `r.gi.radiance_cache_probes`³ probes (finest spacing `r.gi.radiance_cache_spacing_m`), each 8 × 8 octahedral radiance in RGB9E5, on an absolute lattice stored toroidally; `r.gi.radiance_cache_update_probes` a frame are traced through the clipmap (new probes first, then those near changes and `invalidate` regions, then round-robin), hits lit from the surface cache's radiance atlas and misses from the sky, in `lighting.radiance_cache_update` after the surface cache's passes, published as `lighting.radiance_cache.probes` with `rc_sample` in `SURFACE_CACHE_TRACE_WGSL`. The surface cache's bounce rays that leave the clipmap read it. `CpuRadianceCache` is the twin (integer RGB9E5, the same trace); the GPU matches it on 99.98% of probe texels on lavapipe. Memory at most 56.5 MiB (High), 7.1 MiB (Medium). Tests: the bound against true distances, determinism and incremental updates, the trace against LGT-09's walk, probes against analytic answers, origin shifts bit for bit, memory, a 10 cm wall that does not leak, the schedule, the GPU against the twin, the feature. Limits: composition runs on the render thread (about 20 µs a cell near geometry); on a five-instance room the trace costs about 3× the walk on lavapipe, and less from a few hundred instances; probe rays are texel centres without temporal accumulation; no visibility-weighted interpolation yet; the screen probes that gather from both caches are LGT-40.

**Done (SDF GI's screen probes, LGT-40).** `euc_lighting::screen_probes` holds the screen probes of "Global illumination" items 1, 2 and 5. Each frame, in the view the GI caches follow, a probe is placed a tile of `r.gi.probe_spacing` pixels at a jittered pixel holding geometry, and an adaptive one in each sub-tile the uniform probes serve poorly (depth and normal edges), in fixed slots so placement is deterministic. Each probe traces `r.gi.rays_per_probe` rays (twice at a disocclusion) allotted over its 8 × 8 octahedral texels by the cosine and the radiance cache's light that way; a ray marches a closest linear-depth pyramid first (a hit reads last frame's lit HDR), then the global distance-field clipmap for two of the radiance cache's finest spacings (hits read the surface cache's cards), then the radiance cache at its end. Probes are filtered with their neighbours by plane and normal agreement and projected to L1 SH; the full-resolution gather reads four uniform probes and the pixel's adaptive one at a screen-space bent normal, scales by its visibility and blends with a history reprojected by the G-buffer's motion and clamped to this frame's probes (96.5% of a light switch within 4 frames). Five compute passes `lighting.screen_probes.hzb`, `.place`, `.trace`, `.filter`, `.gather` write `lighting.screen_probes.diffuse` (irradiance, validity), read by nothing yet. `CpuScreenProbes` is the twin; the GPU matches it on lavapipe (placement exactly, 99.9% of texels, every gathered pixel within 2%). 148 MB at 1440p. New pipelines only; no material hash changes. Limits: one view; no camera-cut signal; empty adaptive slots still dispatch; the resolve, the baked fallback and the gates are LGT-41 and LGT-42.

**Done (SDF GI in the resolve, LGT-41).** `r.gi.method` `sdf` and `hwrt` (software tracing until LGT-10) select `GiMethod::Sdf`, the Medium, High and Ultra preset. In the view the GI caches follow, when they hold instances and the view is perspective, the resolve reads `lighting.screen_probes.diffuse` instead of SSGI and blends it to the baked fallback (a drawn lightmap, else the probe volume or paged probes, else the sky) by the probes' validity times a fade over the last fifth of the GI's reach (the smaller of the clipmap's and the radiance cache's coarsest half side, 128 m at Medium). GTAO darkens the fallback and not the probes, whose gather already holds bent-normal visibility, unless `r.gi.screen_probe_gtao` is on; specular, its occlusion and the captures are unchanged. Every other view (orthographic, a second split-screen view, capture faces) and every frame without GI instances runs as `screen`, the same graph and the same image bit for bit as before. The screen probes' history resets on a camera cut: when the graph dropped the view's history (`Renderer::reset_history`, a resize) the first pass clears the uniform's history bits at record time, and a frame that does not follow the last one they ran starts over; the first frame after a cut is that frame's probes, never black. `r.gi.debug_view` is live: `surface_cache` (the cached radiance of the card under each pixel) and `radiance_probes` (the radiance cache's light along each pixel's normal) are a sixth pass, `lighting.screen_probes.debug`, over the gather's output, magenta where nothing is cached or outside the SDF GI view. `LightingHandle::gi_memory` and the counters `gi.memory_bytes` and `gi.sdf_views` report SDF GI's GPU bytes (from the RHI's descriptors) and the views reading it. Competitive rules hold the probe spacing, rays and both caches' updates at the Medium preset and `r.gi.screen_probe_gtao` off. `euc_lighting::sdf_gi` is the CPU twin of the blend; on lavapipe the resolve matches it on every floor pixel within 2%. The resolve's shader changes (lighting's own pipeline); no material's source, hash or PSO changes. Limits: the fallback is per pixel by validity and distance, not by whether a surface has cards (screen probes light every receiver from the G-buffer; meshes without fields are missing as occluders and bouncers, which LGT-42's leak gate measures); screen probes in one view only; `MemTag::Lighting` accounting needs a tag in `euc_memory`; card capture through the material graph is LGT-43; the gates are LGT-42.

**Done (SDF GI's gates, LGT-42, done).** `tests/sdf_gi_gates.rs` holds the step-9 gate over the integrated GI, on scenes of boxes the renderer and the path-traced reference build from one list, held by the GI caches with fields and cards as the cook's defaults make them. Goldens: a room lit almost wholly indirectly through a sunlit window, at the Medium and High presets, against a reference traced once at 4,096 samples a pixel and checked in with the hash of its scene (`EUC_LIGHTING_BLESS_REFERENCE=1` traces it again); FLIP 0.164 (Medium) and 0.150 (High) on lavapipe, gated by POST-03's rule (measured × 1.3), at most half of screen-space GI's (0.75), the mean light within 20%, and the engine's own images within FLIP 0.01. `test_gi_response`: a door opened and a lamp switched on in the closed room, the screen probes' mean each frame; 90% of the converged indirect light in 4 and 8 frames at Medium, 7 and 7 at High, within the hard limit of 8. `the_sealed_room_stays_dark`: a sealed room beside a roofless one in the noon sun, walls of 40, 12.5 (a voxel of the cooked field) and 10 cm; the sealed room's mean luminance 0% to 0.079% of the exterior's (the spec allows 0.5%), no 8 × 8 block over 1%. The gates found leaks, now fixed in lighting's own passes (no material hash changes): the screen trace handed the world trace a distance already past the surface it went behind, and its depth pyramid skipped cells a ray crossed a surface in, so rays went through 20 cm walls (now a cell is skipped only when the whole segment is in front, and the hand-off is the last distance so proven); a hit could read the far side's card of a wall thinner than two field voxels (now never a card facing along the ray); radiance cache reads now weight each of the eight probes by whether the point lies within its texel's hit distance (four bits a texel, +11% of the cache's bytes; without it High's sealed room kept 0.46% of the exterior); the gather's validity is measured against placement's threshold, a pixel no probe on its plane serves takes the nearby probes by distance at a token validity, and with only the sky behind it the resolve takes the probes wherever any serves (`sdf_gi_weight`'s `baked`); without reflection captures the specular's sky or probe light is darkened by the GI's irradiance over that source's (`sdf_gi_specular`). The radiance cache's round robin now spends half its budget on the central half of the finest level, traced each frame at the presets' budgets (High's response went from 11 and 10 frames to 7 and 7). Limits: the goldens are over the spec's ceilings (0.10, 0.05; walls and ceiling 20% to 35% dark), the response target of 4 frames holds only for Medium's door (a frame of screen-trace lag and a surface-cache bounce a frame), the gather swings about ±10% frame to frame, and the white furnace is 2% to 3% under: LGT-44.

**Done (SDF GI to the spec's rows, LGT-44, done).** LGT-42's gates measured the window room's light 16% under the reference; LGT-44 found where it went and fixed it in lighting's own passes (no material hash changes, no new setting, GPU memory unchanged). The screen probes' L1 SH read a bright source facing a surface up to a quarter dark, so each probe's SH is now scaled per channel to its 64 texels' exact cosine-weighted irradiance at its own normal (`project_sh_at`). Cards capture the engine BRDF's reflectance under diffuse light, the diffuse albedo plus the GGX lobe's white-sky albedo (`card_albedo`, `specular_albedo`), so the bounces keep the lobe's energy. The gather reads the SH at the bent normal without also darkening by the screen-space visibility the probes' rays already see. Without reflection captures, the specular adds the probes' irradiance beyond its sky or probe source as even radiance (`sdf_gi_specular`), so a room lit by its own lamps reflects them. A screen-probe ray past the near field takes the radiance cache only where its probes keep half their trilinear weight after the visibility test (`rc_sample` returns that share), else it traces on to the cards. A card texel's shadow and bounce rays start one field voxel off the surface instead of two (two moved a large slab's sunlit patch most of a metre). The cards' bounce blend takes more of a large change (`bounce_blend`). On lavapipe: goldens FLIP 0.095 (Medium, gated at the spec's 0.10) and 0.080 (High, gated at 0.105 against the spec's 0.05), mean light within 5%; a door opened reaches 90% in 4 frames at both tiers and a lamp in 6; a new white-furnace gate holds the gathered radiance within 1.7% of `E / (1 − ρ)`; a new 300-frame gate measures each pixel's σ/μ at 19% (Medium) and 11% (High) without TAA; the sealed room stays under 0.02% of the exterior's luminance. Limits: High's golden, the lamp's response and the temporal row are short of the spec: LGT-45.

**Done (SDF GI's remaining rows measured, LGT-45, done).** No engine change: LGT-45 traced the three rows LGT-44 left short to their causes and tried two designs, each of which moved a row but broke a gate, so neither shipped and the gates stand as LGT-44 set them. High's golden (FLIP 0.080 against 0.05) loses most at concave creases, 120% to 185% of the reference, because the gather reads the probes' SH at a bent normal tilted toward the open room; the pixel's normal gives 0.072, but the sealed room's brightest block rises over its 1.3% gate (LGT-47). The reference's own noise scores 0.024 against itself blurred, about half of 0.05. The temporal noise is the screen probes' sampling (placement and ray jitter frozen: 11.2% to 1.3% a pixel at High), and the gather's history clamped to its probes' range averages nothing past 8 frames; a per-tile change test in place of the clamp gave 8.4% a pixel, the view's mean 1.09% and the lamp in 5 frames, but exposed a leaking probe at a sealed wall's top and the lag of a long history inside the bounce loop (High's furnace −2.2%) (LGT-46). A lamp's first frame reaches 15% of its change because screen hits read last frame's image. The stability gate now also reports the share of pixels whose σ²/μ² is within 1% (38.6% at Medium, 45.3% at High).

**Done (SDF GI's history held by a change test, LGT-46, done; the creases' light and a quieter reference, LGT-47, done).** The screen probes' gather keeps a history capped per probe tile by a change test (`tile_update`: each uniform tile's mean luminance, relative variance about a drift and frames since its last change, reprojected by motion; a value off by 3σ and half the mean restarts it, and its pixels keep no history for 4 frames) instead of clamping it to its probes' range, up to 16 frames, and reads the probes' SH at the pixel's normal instead of a bent normal. Two faults the clamp had hidden are fixed in lighting's own passes (no material, hash or PSO changes): a probe's texels facing into its own surface, which get no ray, now take their mirror image in the probe's plane instead of the radiance cache's light that way, which beside a sealed room's 40 cm wall and roof came from the sunlit side (a block at 1.16% of the exterior, now 0.03%); and the Rgba16Float history rounds to halves without bias (`round_half`), since a store's rounding dropped a 16-frame history's small steps and held High's furnace 0.6% low. The window room's reference is traced at 65,536 samples a pixel (4,096 before). On lavapipe: goldens FLIP 0.0739 (Medium) and 0.0697 (High, gated at 0.091 against the spec's 0.05); door 4 frames, lamp 5 (Medium) and 6 (High); per-pixel σ/μ 8.4% and 7.8% without TAA (19.3% and 11.2% before), 58% of pixels within the temporal row's 1% σ²/μ²; furnace −1.2% and −1.7%; sealed rooms' brightest block at most 0.13%. Tiles add 64 bytes a uniform probe. Limits: High's golden over 0.05, the lamp over its 4-frame target (a bounce a frame through the lit image) and the temporal row for four pixels in ten.

**Done (a change test by ratio, LGT-51, done).** A tile's history restarts only where its probe's light moves by more than 2.5 times either way and by more than 3σ (`SP_CHANGE_RATIO`), so ray noise no longer restarts it. Pixels steady to σ²/μ² within 1% before TAA went from 58% to 77% at Medium and High against the row's 99%; the lamp stays at 5 and 6 frames against 4, and High's golden at FLIP 0.0704 against 0.05. Those three stay open as LGT-53 (the temporal row), LGT-54 (the lamp) and LGT-55 (High's golden), each owning its bound in `sdf_gi_gates.rs`, with the figures and the levers measured in LGT-51.

**Done (card capture through the material graph, LGT-43, done).** A GI mesh may name its renderer mesh and the material of each index range (`GiMeshDesc::gpu`, `GiMeshGpu`). Lighting asks the material feature for those materials' card-capture variant (`GpuScene::request_card_captures`; `euc_materials`' `ShaderVariant::CardCapture`, a module of its own compiled only on request), which publishes a `CardCaptureDraw` (pipeline, group 3, a revision that moves with every parameter write) once ready; the renderer's `card_capture` module is the contract. A resident card is captured when its rectangle does not hold its current capture (it became resident, changed level, or a part's revision moved), at most `r.gi.surface_cache_captures` a frame: the mesh is rasterised along the card into scratch targets at the card's size times `2^min(level, 2)`, and `lighting.surface_cache_capture` box-filters them as `downsample_capture` does, applies `card_albedo`, and writes the atlas's albedo, normal and depth, and emissive, before the card is lit. Until then a card holds its CPU capture (`GiMeshDesc::captures`, the fallback; `capture_cards_flat` is the twin for flat materials). Textured, masked (cut-out texels are invalid) and parameter-driven materials bounce their own colour: beside a wall whose map is red on one half and green on the other, the floor's red-over-green ratio is 1.327 against 1.332 for a red and a green box, and 1.000 for a per-triangle capture. On lavapipe the GPU capture matches the cook's on untextured meshes at levels 0 to 2. No existing material module, hash, pipeline or pass changes; the variant's PSOs are new records (`PsoCook::set_card_capture`), so projects with SDF GI re-cook their PSO payload. Limits: static meshes only; instance overrides are not captured (cards are per mesh); the asset cook does not fill `gpu` yet; GPU time unmeasured on a real GPU.

**Built (impostors in the shadow maps, LGT-19, done).** The sun's cascades and the spot and point maps switch casters to their impostors as geometry's instance cull does: given `LightingFeature::with_impostors` (geometry's `Impostors`), in a view with a perspective projection each caster's distance from the view's camera to its bounds' centre gives its form through geometry's `CasterSwitch` (the slots the culling feature hands over, its `geo.imposter_fade_m` band). Past the impostor distance a caster draws no mesh in any map; its impostor is drawn with geometry's depth-only impostor pipeline (`ImpostorCasterKit`), one non-instanced run per map and impostor. Inside the band a solid caster's mesh draws with the renderer's `shadow_fade` pipelines and its share, so the two split the texels by one screen door; masked casters switch hard at the distance, since the materials' alpha-tested shadow stage keeps every texel. Orthographic views, `geo.imposters` off, and a scene with no switching instance cast meshes and give the maps they gave before, bit for bit. The choice was the same rule on the CPU rather than these maps on geometry's GPU cull: lighting already walks every caster each frame, the switch adds one distance per caster per view, and the GPU path for lighting's shadows is virtual shadow maps' (geometry culls page frusta), which would replace a GPU cull of today's maps. Shadow arrays can be captured (`read_capture_layer`); `shadows.meshes`, `shadows.impostors` and `shadows.fading` count casters over every map. Limits: masked casters do not cross-fade.

**Review (other features' casters, WPART-31).** `LightingFeature::with_casters` takes a geometry `MapCasters` hook: once a view and frame it culls its own casters against every map and appends what they read to one storage buffer lighting uploads, and records its draws inside each map's depth pass after the GPU scene's casters and their impostors. `with_impostors` registers geometry's impostor placement groups this way, so groups (HLOD proxies' impostors) cast in these maps as in the renderer's shadow views; world partition's `HlodFeature::casters` casts HLOD proxy meshes, and character rendering's `CharacterFeature::casters` casts skinned characters (CHAR-21). A hook's draws can name graph buffers they read as vertices (`MapCasterDraws::reads`, such as `geo.skinned`), and the cascade and local shadow passes declare those reads, so they run after the pass that writes them. `shadows.feature_casters` counts them over every map. With no hook and no group the maps are unchanged bit for bit.

**Built (the probe bake processor, LGT-07, done).** `euc_lighting_bake` (tool side; tools and the cook farm link it, a game never does) bakes probe volumes as a cook step. A `BakeScene` is the static scene in the module's units: triangles with Lambertian materials (albedo, emission in nits from both sides, and a one-sided flag for the outsides of solids), the sky's two hemispheres, a sun in lux and point lights in candela, positions `f32` relative to the scene's `WorldPos` origin, with a versioned encoding that refuses damaged bytes without panicking. A CPU path tracer (a median-split BVH; emission where a path hits it, the sun and point lights by shadow rays at every bounce, one emissive triangle sampled by a shadow ray at every bounce and weighted against the bounce that would hit it by the power heuristic, cosine bounces, Russian roulette from the fourth) traces `rays_per_probe` directions uniform on the sphere from each probe and projects them onto L2 SH, so a probe holds all the light arriving at it but the direct sun and point lights, which the resolve adds. A probe is invalid when more than `buried_fraction` of its first hits are the back of a one-sided surface or nearer than a tenth of the spacing. The tracer uses only correctly rounded `f32` arithmetic and integer hashing (directions by rejection, never `sin` or `cos`), each probe has its own random numbers, and the probes run through `CookCtx::par_map` joined in order, so `ProbeBakeStep` (`euc.lighting.probe_bake`, inputs `scene` and `probes`) is `Strict`: its output, `ProbeVolume::to_bytes`, is the same on every machine and worker count, and `ProbeBaker` runs it on a cook's `StepRunner` through the derived-data cache. `bake_probe_volume` is the same bake on the calling thread. The goldens compare bakes with the reference's cube maps at the probe (`trace_cpu`, `project_cube`): a Cornell box within 5% of the brightest irradiance, a sunlit yard within 3%, a lamp-lit room within 4%; a closed furnace holds its mean radiance to 0.5%. `bake_probes`, which renders cube maps through the live renderer, stays here as the in-editor preview bake: it shades with every material and light kind, but its bytes depend on the GPU. Limits: Lambertian surfaces only (glossy surfaces bake as their base colour), no spot or area lights in a bake scene yet, and scenes are built by the caller (LGT-22 since builds them from cooked cells, with area lights as emitters).

**Built (lightmaps, LGT-20, done).** `euc_lighting_bake` also bakes lightmaps, as two more `Strict` cook steps. `euc.lighting.lightmap_uvs` lays out a mesh's lightmap UVs when it has none of its own (`LightmapMesh`, `UvSettings` in, `LightmapUvs` out: the triangles in their order over vertices split at chart seams, UVs in [0, 1]): charts grown across edges shared by position while a face stays within about 37° of the seed's and its flattened triangle overlaps none of the chart's, flattened without trigonometry, turned to their smallest box and packed by a skyline packer with padding at the largest scale that fits. `euc.lighting.lightmap_bake` takes the `BakeScene`, `LightmapReceivers` (meshes with lightmap UVs, authored or laid out, and their instances' transforms; `add_to_scene` puts the same triangles in the scene) and `LightmapSettings`; it gives each instance a square rect from the texel density (`r.gi.lightmap_texels_per_m`), packs the rects into the smallest power-of-two atlas up to `r.gi.lightmap_max_size`, covers texels by their centres and then conservatively, and traces each with the probe bake's estimator from points jittered across the texel: the irradiance in lux about the face normal (everything but the direct sun and point lights, as a probe), `q`, the luminance-weighted mean direction of the light (a normal-mapped normal `n` sees `E (0.5 + 0.5 n·q) / (0.5 + 0.5 n_face·q)`), and a shadow mask of the sun and the first point lights (four channels) for the `baked` shadow method. Texels whose first hits are mostly the backs of one-sided surfaces are buried and, with the padding round each chart, filled from their neighbours inside the instance's rect. The output, `Lightmap` (`MLMP`), holds the rects (`scale_offset` maps an instance's UVs into the atlas) and three one-level cooked textures: irradiance in BC6H, direction and shadow mask in BC7. `LightmapBaker` runs both steps through the derived-data cache, and `fill_uvs` lays out the meshes that have no UVs. A floor and wall agree with the reference's cosine-weighted cube map within 3% of the brightest irradiance, and seams between instances and charts within the largest step between neighbouring texels. No mesh, material or shader changes: nothing reads lightmaps at run time until LGT-21, which also writes generated UVs into a mesh's second UV set. The chart layout itself now lives in `euc_geometry_build::charts` (`layout_charts`), shared with the HLOD atlas bake (WPART-16, done); `generate_lightmap_uvs` keeps its API, checks and step, and its bytes are unchanged.

**Built (lightmaps at run time, LGT-21, done).** The atlas format (`Lightmap`, `MLMP`, unchanged bytes) now lives in `euc_lighting::lightmap`, so a game reads it without the bake crate. `LightingHandle::add_lightmap` takes an atlas and the lights its mask's point channels hold (`LightKey`s; its sun channel is the shadowed directional light), checks it and uploads its three textures at the next prepare (BC6H and BC7 as they are, decoded where the adapter has no BC). A `LightmapReceiver` (a component like `EmissiveMeshLight`, or `LightingHandle::set_receiver`) places a GPU-scene instance in an atlas at a rect; with no rect the instance was baked only as a caster. While `r.gi.method` or `r.shadow.method` is `baked`, the pass `lighting.lightmap` draws each visible static receiver from the static vertex buffer (position and the second UV set) against `gbuffer.depth` (read-only, with a small bias toward the eye) and keeps only fragments whose `gbuffer.ids` slot is its own, so it writes exactly the surface the G-buffer holds; it samples the atlas at `uv1 × scale + offset`, turns the irradiance toward the G-buffer's normal by the directional term `E (0.5 + 0.5 n·q) / a` (`lightmap_irradiance`) and writes `lighting.lightmap` (Rgba32Uint: the irradiance as halves, the lightmap's index, the mask as bytes). With `r.gi.method = baked` the resolve takes a lightmapped pixel's indirect light from it in place of the probes or the sky; with `r.shadow.method = baked` (live: `cascaded` and `baked`, the later methods run as cascades) a light that a pixel's lightmap mask holds multiplies its shadow by the mask, and the maps of the lights some lightmap holds leave out the casters baked for them (receivers and caster-only instances), so cascades and lamp maps draw only dynamic casters. Pixels without a lightmap shade as before, and with no receiver the shadow method changes nothing. `euc_lighting_bake`'s cook step `euc.lighting.lightmap_mesh` writes generated lightmap UVs into a cooked mesh's second UV set, splitting vertices at chart seams and rebuilding its meshlets: a mesh whose UVs were generated is re-cooked. GPU goldens of a baked floor agree with the CPU bake (irradiance within 1% mean, the mask within 1%), and LGT-20's goldens hold the bake against the reference.

**Built (baked shadows for every receiver, LGT-23, done).** Under `r.shadow.method = baked` the static lights a lightmap's mask holds now shadow every surface, not only lightmapped ones. The probe bake also bakes, per probe, the visibility of the same lights (the sun, then the bake scene's first point lights, four channels), one shadow ray each from the probe; `ProbeVolume` carries them (`shadow_sun`, `shadow_points`, `shadow`; `MPRB` version 2, written only when a volume has channels, so a volume without them keeps its version 1 bytes; `euc.lighting.probe_bake` is version 2) and the GPU probe buffer holds channel `k` in the `w` of coefficient `k + 1`. `LightingHandle::set_baked_probes` sets a volume and the lights of its point channels (`set_probes` keeps the sun's). Each frame the channels name only lights whose maps leave baked casters out (the lighting uniform's `probe_lights`), so nothing is shadowed by its static casters twice and with no receiver the frame is unchanged; for those lights a pixel without a lightmap multiplies its shadow by the probes' blend (`probe_shadow`, CPU twin `ProbeVolume::sample_shadow`; a point up to half a spacing outside the grid takes the nearest probes), the lighting volume's cells do the same, and translucent surfaces take the sun's through the forward-lighting contract (`ForwardViewLight::probe_sun_shadow`, `FORWARD_FLAG_PROBE_SUN_SHADOW`, `fwd_probe_sun`, CPU twin `twin::probe_sun`). The lightmap pass draws a receiver at every LOD of its geometry that holds the atlas layout in its second UV set (`LightmapReceiver::lods`, all by default; a LOD simplified from the lightmapped mesh keeps it) and keeps the pixels whose `gbuffer.ids` names that slot and LOD, so a receiver keeps its lightmap whichever LOD the cull draws. A dynamic, character-sized box and a translucent pane under a baked roof are shadowed under `baked` as under the cascades, and the probes' channels match shadow rays through the reference's BVH. Every forward pipeline's shader and every lighting PSO's shader change (no layout changes).

**Built (bakes from cooked content, LGT-22, done).** `euc_lighting_bake::cell_scene` builds a leaf cell's `BakeScene` from a cooked world: the `static_meshes` (`MSTM`) payloads of every manifest cell, at any level, whose content comes within `r.gi.bake_margin_m` of the cell, their cooked meshes (`MSH2`) and their materials as Lambert (through `BakeContent`, which a cook implements over its outputs), with the scene's origin at the cell's centre and instances placed with plain `f32` arithmetic in manifest order, mirrored ones rewound. Lights and authored captures come from a new cell payload kind, `static_lighting` (`MSLG`): point lights in lumens and rectangle and disc area lights in nits, brightest first so the shadow mask's channels go to the brightest points, and capture boxes; area lights become emissive triangles, a one-sided one with a black twin a millimetre behind it so its back is dark. Light components are not read from `entities` payloads, because a cooked entity has no reflected pose yet; spot lights are not baked (the tracer has no cone). Probes cover the cell's footprint and content height at `r.gi.bake_probe_min_spacing_m`, doubling while over `r.gi.bake_max_probes_per_cell` up to `r.gi.bake_probe_max_spacing_m`, which a cell without geometry of its own takes. A cell's lightmap receivers are its own instances whose cooked mesh has `uv1`. `CellBaker` bakes, per time-of-day key (1 to 8), a probe volume and a lightmap through the existing steps, then each capture under the first key, relit at every key's sun; every step is keyed by the scene's bytes, so a rebake after an edit traces only the cells whose scene changed, and the bytes are the same on any worker count. `eucalyptus-cook light bake` runs it through the project's cache on the folder `eucalyptus-cook world hlod --out` writes (`<world>.manifest`, LGT-66, review). Time keys are blended at run time by LGT-36 and streamed as cell payloads by LGT-37 (captures: LGT-27); `light.bake` is LGT-35.

**Built (run-time blending between baked time keys, LGT-36, done).** `LightingHandle::set_keyed_probes` and `add_keyed_lightmap` take one cell's probe volumes and lightmap atlases baked at up to eight time keys, each key named by the unit direction toward the sun at its time (all keys over the same grid, rects and channels). Each frame the sun set with `set_key_sun`, else the first directional light, picks the two nearest keys and a weight by LGT-31's rule (`time_keys::key_blend`, over `sun_key_shares`), so probes, lightmaps and relit captures blend the same keys alike; a held pair stays until a better pair is nearer by `r.gi.time_key_hysteresis_deg`, and `r.gi.time_key_blend` off takes the nearest key. Probes are blended by a compute pass, `lighting.probe_blend`, into the one probe buffer every reader samples (SH and shadow visibilities are linear), when the pair changes or the weight moves by `r.gi.probe_blend_step`; lightmaps are blended in the lightmap pass, which reads both keys' BC6H and BC7 atlases and blends the lit values, since the directional term is not linear in the texels. Only the pair's keys are on the GPU. A weight of 0 or 1 reads one key, so the end keys and a one-key set are the plain bake bit for bit; `blend_probe_entries` and `blend_lightmap_texel` are the CPU twins (on lavapipe the probes match bit for bit, the lightmap texels within 0.04% of the brightest). One new compute PSO and a changed `lighting.lightmap` PSO; no material hash changes. Limits: a sunless key cannot join a set of sunlit keys whose masks hold the sun.

**Built (baked lighting streamed from cooked cells, LGT-37, done).** The cell bake's results become cell payloads: `euc_lighting_bake::baked_cell_payloads` writes per baked cell a `baked_lighting` index (`MBLC` v1: each key's direction toward the sun and its payload's asset, the probe grid, the atlas layout, the receivers by `static_meshes` index and rect, the cell's other static instances as casters, and the static lights its shadow channels hold) and a `baked_lighting_key` payload a key (`MBLK` v1: its `MPRB` volume and `MLMP` atlas), with ids derived from the world's; `eucalyptus-cook light bake --payloads` writes them to a folder, and `--list` writes them into the world's and lists them in its manifest (LGT-66, review). No cook step is added and no step's version or bytes change; the payloads are a pure function of the cached results, the same bytes on any worker count. World partition defers the key kind (`WorldPartition::defer_payload_kind`): it is never read with the cell. `euc_world_render::WorldBakedLighting` (the payload kind and a `sync` once a tick) places each active cell's probes (`LightingHandle::set_probe_cell`) and atlas (`add_streamed_lightmap`), reads through the game's `CellIo` only the keys the sun's pair names, keeping the keys it has until a new pair is loaded, places the cell's lightmapped statics as receivers and its other statics as casters, and takes all of it away, reads cancelled, as the cell deactivates. **Storage: a volume per cell, paged in the one probe buffer** every reader already binds: a table over the ground plane at the buffer's head names each cell's page (a three-entry header: origin, spacing, dims and flags, the shadow channels' lights; then the volume), so each cell keeps its own spacing and memory follows the active cells (25 cells of 128 m, 9 at 2 m and 16 at 8 m: 45 MB paged against 251 MB for one volume over their union at 2 m). A point within half a spacing of its page's grid blends in the neighbouring page by its distance from the border, so cells meet without a seam (a 65% step in irradiance becomes 0.03% at the test world's borders; `r.gi.probe_page_seams`). Each page blends its two keys at its offset (`lighting.probe_blend` gains an offset word). `probe_sh`, `probe_shadow`, `fwd_probe_sh` and `fwd_probe_sun` read pages behind a new flag (lighting's `FLAG_PROBE_PAGED`, the renderer's `FORWARD_FLAG_PROBES_PAGED`) with no pipeline layout change; the renderer's `forward_light::twin` reads them on the CPU. One volume set with `set_probes` keeps the flat layout bit for bit. Limits: the table is over the ground plane (vertical slabs, WPART-18, are not cooked yet); on lavapipe the resolve over a page costs about 1.8× the flat read (no real-GPU number yet); data layers carry no baked lighting. An interior carries an index and keys with an atlas and no probes, placed and taken away with it (WPART-46, review).

**Built (reflection captures streamed from cooked cells, LGT-27, done).** The captures authored in a cell's `static_lighting` payload are baked by `CellBaker` each over a scene of its own (`euc_lighting_bake::capture_scene`): every static instance's triangles and static light, from any cell at any level, within `r.gi.bake_margin_m` of the capture's box and position, with the scene's origin at the capture's position. A box that reaches past the cell's margin sees the neighbours it reflects, and since the step is keyed by the scene's bytes, an edit traces again only the captures whose region it reaches (`euc.lighting.capture_bake` stays version 3; a world baked before this traces its captures once more, as their scenes are new). `baked_cell_payloads` also writes, for a cell with baked captures, a `reflection_captures` index (`MRCI` v1, `euc_lighting::streamed_captures`: the relit captures' sun keys, and per capture its index, description, encoding and part assets) and deferred `reflection_capture` parts, each an `MRCP`: a capture's base (its mips and, relit, its three fixed terms with no sun key) and a relit capture's sun term a key, so a capture is read with the sun terms of the keys the sun's pair names only (`assemble_capture`; relit over the pair it is the whole capture relit). `euc_world_render::WorldCaptures` (a payload kind and a `sync` once a tick with the view's position) ranks the active cells' captures by the distance from the view to the box (ties by the smaller box), a placed one favoured by `r.gi.capture_stream_hysteresis_m`, keeps the nearest `r.gi.capture_slots` placed under `streamed_capture_id(cell, index)` and takes out the rest at once, reads cancelled; reads go nearest first, at most `r.gi.capture_stream_reads` in flight. When the pair moves, a placed capture reads the new key, keeps its keys until the pair is in, and swaps its terms with `LightingHandle::set_reflection_capture_terms`, which keeps its generation and slot (no upload) and relights the slot with the new terms (`PlacedCapture::terms_generation`). No shader, pipeline layout, PSO or material hash changes. Limits: every streamed capture in a handle shares one face size and encoding (lighting refuses others); the ranking is by distance, not by what the view sees (each view's `r.gi.captures_per_view` is then picked from the placed ones by coverage, LGT-26).

**Done (shading-model dispatch, CHAR-02).** The resolve decodes the model word in `gbuffer.emissive` alpha and reads metallic through the renderer's `gb_metallic`, so models that keep their own scalar in `normal.w` and unregistered ids shade as dielectric. It is generated from the GPU scene's `ShadingModelTable` (`shading_models_wgsl`): standard pixels take an `id == 0` fast path through the unchanged `brdf_cos`, and each registered model's direct-light entry replaces it for punctual lights; area lights and indirect light shade every model as the standard dielectric. Each model resource is bound at group 3 from binding 6 (`MODEL_RESOURCE_BINDING`) by its graph name, with a 1 × 1 × 2 zero fallback where no feature put it in the graph, and the resolve pipeline rebuilds when the table's generation changes. Standard frames are bit-identical with or without registered models. A table whose resolve does not build, such as a model with WGSL that does not compile, keeps the last resolve that did (the standard-only one when it fails at registration), is not tried again until the table changes, and is reported by `LightingHandle::shading_model_error` (CHAR-14). Tests: `unknown_model_shades_as_dielectric_standard`, `registered_model_replaces_the_direct_brdf` and `a_model_that_does_not_build_keeps_the_last_good_resolve` (`tests/models.rs`).

**Built (the cluster pass covers the render rectangle, POST-27, done).** The cluster grid still covers the view's allocation (POST-18), but `lighting.clusters` builds only `ClusterGrid::drawn`, the columns and rows over the render rectangle with every slice, the froxels the rectangle's pixels read; `build_clusters` maps its invocations onto the grid's indices. `LightingStats::cluster_froxels` counts them. With dynamic resolution off they are the whole grid.

**Built (a room's own probes, LGT-67, review).** `LightingHandle::set_probe_room`, `set_probe_room_key` and `remove_probe_room` place a room's volume beside the cells': a page of the same buffer, blended between time keys the same way, never with another page. Behind the page table stands, for each leaf cell, the list of the rooms over it (at most 16, the smallest first), which `own_page` in the resolve and `fwd_own_page` in the forward shaders go through before they take the cell's page; both remember what they found, so a surface's light and its shadow channels cost one search. Without rooms the buffer is what it was. `CellBaker::bake_interior` bakes them over the interior's scene and `WorldBakedLighting` streams them with the interior; an index baked before, without probes, still loads. A sealed room at noon is black where it was up to 85 % as bright as a slab in the sun, deferred and forward; 16 rooms over the view cost the resolve 20 % on lavapipe, none cost nothing.

**Built (light through a doorway, LGT-69, review).** `LightingHandle::set_probe_room_openings` gives a room its openings (`ProbeOpening`), which stand behind the lists of rooms in the probe buffer, and `through_openings` in the resolve, `fwd_through_openings` in the forward shaders and `forward_light::twin` blend the other side's page in. All of a room's openings have their place in the buffer, open or shut, so a door that moves writes a few entries and moves no page. `WorldBakedLighting` hands over an interior's portals from the partition's graph, again when one has moved by 2 % or come to an end. The step at a door goes from 52 % to 0.9 % in the noon sun and from 70 % to 2.4 % in the shade. It costs nothing where no pixel is within a metre of an open door, and a third of the resolve where all are.

**Built (no bright rows on flat ground, LGT-70, review).** A page, and one volume's shadow channels, are read up to 0.55 of a spacing outside the grid (`PROBE_REACH`) and no longer up to 0.5: flat ground lies exactly half a spacing under a cell's lowest probes, so rounding took whole rows of pixels out of the probes' light and shade.

**Built (a lamp without a shadow map stops at walls, LGT-73, review).** Ruling: `reviews/lgt73-ruling.md`. A light has a place (`LightDesc::place`: not known, outside, or a room), which `WorldLamps` gives and `GpuLight` holds as a number in a point light's unused direction, as each probe page does in its header. A lamp that has no shadow map in a view is stopped by its channel in the probes, whatever `r.shadow.method` is (`PROBE_CHANNEL_UNMAPPED` marks a channel that counts only so), and where the page has none, by the walls of its place. The bake gives the channels to the owner's own lamps first. The rule and its limits are under "Baked fallback".

**Built (a world's lamps at run time, LGT-72, review).** Ruling: `reviews/lgt72-ruling.md`. `euc_world_render::WorldLamps` registers the `static_lighting` payload kind and sets each listed point lamp's direct light while its cell, and its room if it has one, is active. A rectangle or a disc stays with the bake. `WorldLamps::light_key` gives the baked shadow channels their light. What a lamp's numbers become, and the limits, are under "Baked fallback" with LGT-66 and LGT-68. `LightingHandle::light` is new.

**Built (a world file's lamps and material colours, LGT-68, review).** `eucalyptus-cook world hlod` writes a `static_lighting` payload for each cell that has a lamp or a reflection capture in the world file's `lights` and `captures`, and with `--out` each drawn material's colour, so `light bake --list` needs no hex ids and lights a room by its own lamp. The payload's format (`MSLG`, version 1, byte for byte as it was) is `euc_world::StaticLighting` now, beside `static_meshes`, and names no lighting type; `euc_lighting_bake`'s `point_light`, `area_light`, `capture_desc` and `static_capture` turn lighting's into it and back. `gather` looks for lamps by the ground alone, so one high over its cell's content is found by the neighbour that is up there with it. The gate: a closed white room with one red wall, a lamp of 800 lm and nothing in the bake file but a key without light, baked by the two commands.

**Built (the `light_bake` agent tool, LGT-35, done).** `LightSurface::with_baker` offers `light_bake` (`asset.write`): `{world, bake, cells?, quality?, out?, payloads?, list?}`, paths relative to the project. `euc_lighting_bake::ProjectBaker` (its `tools` feature), which `euc_engine_mcp` registers, runs `cook_light_bake_at`, the bake `eucalyptus-cook light bake` runs, through the project's cook cache, and returns per cell its probe volumes, lightmaps, captures, steps and cache hits, and per interior its lightmaps, steps and cache hits (WPART-46, review). `quality` is `project` (the default: the project's values and the bake file's, the command's bytes), `preview` (128 rays a probe, 16 samples a lightmap texel, 8 a capture texel), `standard` (1,024, 256, 64) or `high` (4,096, 1,024, 256); a bake without captures keeps none. The gate: one cell of a generated world baked by the tool in one project and by the command in another gives the same files. Unlike the table's row, it runs to the end and returns the report, not a job id: the server has no job queue and the asset pipeline no cook farm yet.

**Built (cooked GI meshes captured through their materials, LGT-50, done).** A scene spawned from cooked content (`Client::spawn_scene` on a package) brings its meshes' cooked fields and cards (`sdf/<mesh>`, `cards/<mesh>`, read by `Content::mesh_sub_assets`) into the lighting feature as GI meshes, with `GiMeshDesc::gpu` naming the mesh and each part's material when every part has one, so cooked content is captured through its materials on the GPU with no game code; each node gets a GI instance that moves and goes with the scene (none for an uneven scale). Scenes from a content folder have no GI meshes. The capture's copy of the mesh was a second upload of its geometry until LGT-52 (below).

**Built (Direct3D 12 with Windows' own compiler, LGT-65, review).** `D3DCompile` refused the resolve, GTAO, the surface cache capture, the radiance cache and the screen probes, because they wrote a vector's part by index inside a loop. They write whole vectors now. Do the same in a new shader.

**Done (a cooked GI mesh's capture shares the scene's upload, LGT-52, done).** `GiMeshGpu` is a list of parts (`GiMeshPart`: a mesh, a range of its indices and a material), so the card capture draws each part from its own mesh in the pool; `GiMeshGpu::one_mesh` builds the earlier shape. `Client::spawn_scene` names the meshes the scene already uploaded for its parts, so a cooked GI mesh is on the GPU once: `gi_scene`'s crate holds 24 vertices and 36 indices (1,584 bytes at 60 bytes a static vertex) where it held twice that, and a scene of many static meshes saves each GI mesh's whole vertex and index size. The capture names the parts' meshes rather than the client drawing parts from one mesh, because the capture already draws a part at a time from the pool's shared buffers and the renderer's part drawing needs no change.

**Still to do.** Virtual shadow maps, ray-traced shadows, cached static shadow
pages. SDF
GI's High golden at 0.05, the lamp's 4-frame response and the temporal row pixel by pixel (LGT-53 to LGT-55), screen probes in more than one view, the HWRT GI path, ReSTIR DI and GI; for the path-traced
reference, spot lights by shadow rays, scenes taken from the renderer's GPU scene, an image denoiser, and ground-truth images of the reference scenes for goldens. Reflections: Hi-Z and half-resolution SSR, and traced reflections; off screen, SSR falls back to the reflection captures (LGT-17), then the L2 SH probes or the sky.
Tube and IES lights, soft area-light shadows, shadowed emissive meshes (ReSTIR); night-city light aggregation. Half-resolution GTAO and the
SVGF variance guide. Probe relighting at runtime, probe placement tools; spot lights and lights read from cooked entities in bake scenes. The rest of the `light.*` agent surface (`set_settings`, `set_tier`, `capture`, `debug_view`,
`explain_pixel`, `bake` (LGT-35), `golden_compare`, invariants) and editor panels. Local-light shadows and LTC area lights on forward surfaces. Shadowed directional lights beyond the first, and more than four directional
lights. Budgets are unmeasured on real GPUs: lavapipe timings are a software rasteriser's and
say nothing about the frame budget.

**Done (the resolve's store, POST-30, done).** `fs_resolve` writes `scene.hdr` and `lighting.gi_source` through `LIT_STORE_WGSL`'s `lit_store`: each channel clamped to 65504 and NaN stored as 0, tested from the bits. A sunlit specular core past a half float's range was stored as +Inf on SwiftShader, and the reflection and GI filters turned that into NaN that came back through the next frame's indirect light; lavapipe stores 65504, so `the_resolve_store_rule_sends_inf_and_nan_to_halves` runs the rule on f32 storage, where Inf and NaN survive. Post applies the same rule to everything it reads (post-upscaling.md).

**Gone views (REND-46, done).** The lighting feature's `forget_view` frees a gone view's buffers and shadow maps, froxels, forward and volume records, stage captures and denoiser parameters once the renderer has not drawn it for `VIEW_KEEP_FRAMES` (8) frames. Since REND-50 (done) nothing in lighting keeps a shorter clock of its own, so a view drawn round-robin keeps its state (`a_view_drawn_every_eighth_frame_keeps_its_lighting_state`: no texture or buffer made per cycle), and `tests/gone_views.rs` (`a_view_no_longer_drawn_frees_its_lighting_state`, REND-51, done) holds it to two views then one, three times, on lavapipe.

**Done (still shadows kept, LGT-60, review).** With `r.shadow.keep_still` (on at the Phone preset) the shadows of things that stand still are drawn once into a second copy of each shadow array, and a frame draws only the casters that move, over a copy of it; a map in which nothing moves costs nothing. It needs no bake, so it serves maps made while the game runs. Cascades are then fitted round the camera with a margin, so turning does not redraw them.

**Review (a lean resolve, LGT-61, review).** `lighting.resolve_lean` is the resolve's source with SSGI, SDF GI, probes, lightmaps, captures, SSR, contact shadows, area lights and debug views fixed to off, so the shader compiler drops their code. `build` picks it for a view that uses none of them; `LightingStats::lean_resolve` says so. The two give the same picture.

## Purpose and scope

`euc_lighting` turns the GPU scene, material G-buffer/visibility data and light entities into lit
radiance every frame. It owns every algorithm that answers "how much light reaches this pixel":
direct lighting from many lights, shadows, global illumination (diffuse indirect), reflections
(specular indirect), ambient occlusion and the denoisers they need. It must light a 200+ km² city
at night with 100k+ emissive windows, street lights and car headlights, and keep the competitive
mode inside an 8.3 ms GPU frame by degrading gracefully.

**In scope**

- Light components (point, spot, rect/disk/tube area, directional sun/moon, sky light, emissive-mesh lights) and their GPU light list.
- Clustered (froxel) light culling for opaque and translucent paths; tiled culling for the deferred resolve.
- Shadows: cascaded shadow maps (P2–P3), virtual shadow maps (VSM) for sun and local lights, ray-traced shadows on capable hardware, contact shadows, cached shadow pages for static geometry.
- Real-time GI: screen-space probes plus a world-space surface cache and radiance cache, traced by hardware ray tracing (HWRT) or signed-distance-field (SDF) software tracing as fallback.
- Many-light sampling via ReSTIR DI for thousands of shadowed emitters; ReSTIR GI for path-traced mode.
- Reflections: screen-space traces, hit-lighting from the surface cache, HWRT reflections on high tier; probe fallback.
- Ambient occlusion (GTAO-class) and specular occlusion.
- Night-city emissive lighting: aggregated light "clusters" for distant windows and street lights.
- Baked fallback for low-end tiers and dedicated photo modes: probe volumes and lightmaps produced by `euc_lighting_bake`.
- Denoisers behind the `Denoiser` trait (spatio-temporal, per-signal).
- Path-traced reference mode used for golden tests and the PC-high "full path tracing" option.

**Out of scope (owned elsewhere)**

- Sky, atmosphere, sun disc radiance, volumetric clouds and fog: [environment](environment.md). Environment provides sky radiance and transmittance; lighting consumes them.
- Render graph, views, GPU scene and frame scheduling: [renderer](renderer.md).
- Cluster culling, visibility buffer and HZB: [geometry](geometry.md).
- BSDF definitions and shader compilation: [materials-shaders](materials-shaders.md).
- Skin subsurface scattering and hair shading: [character-rendering](character-rendering.md) (it uses our shadow and GI outputs).
- Exposure, tonemapping, bloom: [post-upscaling](post-upscaling.md).
- Time of day and sun position: [time-weather](../world/time-weather.md) (`WorldClock`).

## What to build

1. **Light components**: `PointLight`, `SpotLight`, `AreaLight` (rect, disk, tube), `DirectionalLight`, `SkyLight`, `EmissiveMeshLight`; all `#[derive(Component, Reflect)]` with physical units (lumens, candela, lux, nits) and IES profile support.
2. **GPU light list**: per-frame packed light buffer built from `Changed<T>` light components during `Extract`, with persistent slots so static lights cost nothing per frame.
3. **Clustered light culling**: froxel grid (default 64 × 36 × 32, log-depth slices) with per-froxel light index lists built in a compute pass; shared by opaque resolve, translucency, volumetric fog and particles.
4. **Virtual shadow maps**: 16k × 16k virtual resolution per light (clipmap of 16 levels for the sun), 128 × 128 texel pages in a physical pool, page marking from visible depth, static/dynamic page caching with invalidation by moved instances. Cascaded shadow maps for the sun are the P2–P3 bootstrap; VSM arrives in P4.
5. **Ray-traced shadows**: HWRT shadow rays for sun and important local lights on tiers with RT, with one-sample-per-pixel plus denoise; soft shadows from area lights.
6. **Contact shadows**: screen-space short rays (≤ 0.5 m) for small-scale detail VSM misses.
7. **ReSTIR DI many-light sampler**: reservoir-based spatio-temporal resampling for thousands of shadowed lights, with a light BVH or regional light grid for initial candidates.
8. **Surface cache**: world-space cards (Lumen-style mesh cards) storing albedo, normal, emissive and accumulated radiance in an atlas, updated incrementally with a budget of texels per frame.
9. **Radiance cache**: world-space probe clipmap (4 levels, 32³ probes each, octahedral 8 × 8 radiance) around each view, fed by traces into the surface cache; provides far-field and multi-bounce GI.
10. **Screen probes**: one probe per 16 × 16 pixel tile placed on the depth buffer, traced with importance sampling (BRDF × previous-frame lighting), filtered and interpolated to full res.
11. **Tracing backends**: HWRT against the RHI `AccelStruct` (TLAS of GPU scene, BLAS per cluster LOD), global SDF and per-mesh distance fields as software fallback, screen-space traces first in all modes.
12. **Reflections**: roughness-driven: mirror and glossy via HWRT/SDF traces hitting the surface cache; rough reflections reuse screen probes; fallback to reflection probes.
13. **AO**: GTAO at half resolution with temporal accumulation; bent normals for specular occlusion; disabled automatically when GI provides short-range occlusion on high tier.
14. **Night-city aggregation**: emissive windows and distant street lights merged into per-cell light clusters (point clouds of radiant intensity) that inject into the radiance cache and render as glints beyond 300 m.
15. **Baked fallback** (`euc_lighting_bake`): GPU path-traced bake of irradiance probe volumes (L2 spherical harmonics) and optional lightmaps per cell, as an asset-pipeline processor; runtime path selects baked or dynamic GI per tier.
16. **Denoisers**: `Denoiser` trait; v1 implementations: temporal accumulation + à-trous wavelet spatial filter (SVGF-class) per signal (shadow, diffuse, specular, AO); v2 adds an ML denoiser.
17. **Path-traced reference mode**: unbiased progressive path tracer over the same scene for goldens, look development and the PC-high option (with ReSTIR GI + ML denoiser).
18. **Scalability tiers**: Low (baked GI, VSM only, SSR, GTAO), Medium (SDF GI, VSM, SSR), High (HWRT GI + reflections, VSM + RT contact), Ultra (ReSTIR DI/GI, RT shadows), Path traced. Each tier maps to cvars and a per-frame ms budget.
19. **Debug views**: light complexity heatmap, shadow page residency, surface-cache cards, radiance cache probes, trace hit types, denoiser history length.
20. **Agent surface**: list/inspect lights, set GI settings, capture lighting buffers, run golden comparisons, report pass timings.

## How it works

### Frame data flow

```mermaid
flowchart LR
    ECS[Light components<br/>ECS Extract] --> LL[GPU light list]
    GS[GPU scene + visibility buffer<br/>renderer/geometry] --> GB[G-buffer decode]
    LL --> CC[Clustered culling<br/>froxels]
    GS --> VSM[Virtual shadow maps<br/>page mark, render, cache]
    CC --> DL[Direct lighting resolve<br/>ReSTIR DI on Ultra]
    VSM --> DL
    GB --> DL
    GB --> SP[Screen probes]
    SC[Surface cache<br/>incremental update] --> RC[Radiance cache clipmap]
    SP -->|trace: screen, then SDF/HWRT| SC
    RC --> SP
    ENV[Sky radiance<br/>environment] --> RC
    SP --> DN[Denoisers]
    REF[Reflections] --> DN
    AO[GTAO] --> DN
    DN --> COMP[Composite lit HDR]
    DL --> COMP
    COMP --> POST[post-upscaling]
```

All passes are `RenderFeature` registrations in the renderer's render graph. Passes that don't
depend on the current frame's G-buffer (surface-cache update, radiance-cache update, VSM static
page renders) run on the **async compute** queue overlapping geometry passes.

### Direct lighting

- **Clustered culling**: froxels are view-space depth slices (log distribution, near 0.1 m, far
  configurable). A compute pass bins light bounding spheres/cones against froxel AABBs and writes
  a compact index list (max 256 lights per froxel; overflow falls back to the ReSTIR path).
- **Resolve**: a full-screen compute pass reads the visibility buffer through
  [materials-shaders](materials-shaders.md) material evaluation, loops lights in the pixel's
  froxel, evaluates the layered BSDF, multiplies by shadow term.
- **ReSTIR DI** (Bitterli et al. 2020): each pixel draws M = 32 candidates from the light BVH by
  power × solid-angle estimate, keeps one in a reservoir, reuses temporal and spatial neighbours'
  reservoirs, then traces one shadow ray. Cost is independent of light count, which is how we
  shadow every street light in the city.

### Shadows

- **Virtual shadow maps** (Unreal 5 VSM design): each light has a virtual texture. Visible pixels
  mark the pages they need (based on screen-space texel density), page tables map virtual pages
  to a physical pool (default 8,192 pages of 128² D32). Only marked, invalid pages are rendered,
  using geometry's cluster culling against the page frustum.
- **Caching**: pages store a static and a dynamic layer. Static layer is invalidated only when a
  static instance's GPU-scene bounds change (event from `GpuScene`). Moving characters and vehicles
  re-render only the dynamic layer. Sun clipmap levels scroll with the camera (page reuse with
  wrap addressing), so camera motion costs only newly exposed pages.
- **Filtering**: SMRT (shadow map ray tracing) for soft penumbrae, 8 samples on High.
- **Ray-traced shadows** replace VSM sampling for the sun on Ultra when the TLAS is resident;
  VSM remains for alpha-tested foliage where RT any-hit cost is too high.

### Global illumination

Hybrid final gather, modelled on Lumen (Wright et al., SIGGRAPH 2022) with a radiance cache as in
"Radiance Caching for real-time GI" (SIGGRAPH 2021 course):

1. **Screen probes**: placed adaptively (more at depth discontinuities). Each probe traces 64
   rays (8 × 8 octahedral) distributed by importance sampling of the previous frame's probe
   lighting and the BRDF.
2. **Trace order**: screen-space HZB trace first (short), then:
   - **HWRT** against the TLAS (High/Ultra), hitting a hit-lighting shader that reads the surface
     cache instead of evaluating full materials, or
   - **SDF trace** (Medium) against a global distance field clipmap built from per-mesh SDFs.
   Misses beyond 200 m sample the radiance cache; misses beyond the cache sample sky radiance.
3. **Surface cache**: each mesh LOD has up to 6 axis-aligned cards captured at cook time
   (card placement processor in the asset pipeline). Cards store material attributes in an atlas;
   radiance is computed per card texel by direct lighting + one bounce from the radiance cache,
   giving infinite bounces over frames. Update budget: 512k texels/frame, prioritised by screen
   coverage and age.
4. **Radiance cache**: 4 clipmap levels around the camera; each probe stores 8 × 8 octahedral
   radiance, updated round-robin (≈ 1/8 per frame) plus on-demand when the surface cache changes.
5. **Integration and denoise**: probes are spatially filtered, converted to L1 SH for
   interpolation, then the full-res pass gathers from 4 nearest probes with bent-normal weighting.
   Temporal reprojection uses motion vectors from the renderer; disocclusion boosts sample count.

Large-world handling: all GI structures are camera-relative (D11). On `OriginShift` the clipmaps
are translated by integer probe counts so history survives.

### Reflections

Roughness < 0.3 traces a dedicated reflection ray per pixel (half res on High) through the same
trace pipeline and hit-lighting; 0.3–0.6 uses a blend; > 0.6 reuses screen-probe radiance.
Water and wet roads ([environment](environment.md) wetness) bias towards lower roughness, so
reflection ray budget scales with weather.

### Night city

A night city has ~100k emissive windows in view range. Per-window lights would explode the light
list, so:

- **Near (< 80 m)**: emissive surfaces are lit through the surface cache (emissive term) and
  important fixtures are real lights.
- **Mid (80–300 m)**: windows and lamps become entries in a per-cell **light point cloud**
  sampled by ReSTIR DI as candidates without shadows.
- **Far (> 300 m)**: point clouds splat into the radiance cache and render as screen-space glints
  so skyline lights stay visible.

Cell point clouds are cooked with the cell (data from [world-partition](../world/world-partition.md)
cells) and toggled by `WorldClock` schedules (lights on at dusk, random per-window occupancy seeded
by `Rng` stream).

### Baked fallback

`euc_lighting_bake` is an asset-pipeline `Processor` that path-traces probe volumes (L2 SH, 1 probe
per 2–8 m adaptive) and optional lightmaps for static geometry, per cell and per time-of-day key
(e.g. 8 keys interpolated). Low tier and dedicated servers that need lighting-aware AI visibility
(not by default) use these. Bakes are deterministic and cached in the derived-data cache.

World partition's interiors are in the bake (WPART-46, review): their static meshes shade every scene
within the margin, and an interior gets an atlas for its lightmapped meshes and probes of its own (LGT-67,
review), which stream with it. The probes stand 1 m apart by default, half of `r.gi.bake_probe_min_spacing_m`,
or as many times doubled as keeps a room to 4,096, all in its bounds; a buried one takes the light of its nearest
neighbour. Whatever is in the bounds is lit by the room's probes and not by its cells', whose neighbours are
outside of the walls. On a wall's face the normal says which side it is: a point is in the room if it is 5 cm
or more in the bounds, or if the point 10 cm along its normal is in them. Where rooms are nested the smallest
is read. A portal of the interior lets light through (LGT-69, review): behind it the other side's probes, the leaf
cell's or the other room's, are blended in, all of them at the bounds and none 1 m further in (between two rooms half
and half at the door), in the opening and beside it by half the depth, as far as the partition has it open and not while
it is sealed. Outside of the bounds nothing changes. A room's four largest openings are read. The limits:

- A door is baked open: a room behind a closed one keeps the light that came in by it.
- The light in the first metre behind an opening is a mix of both sides' and not measured light. Two doorways that meet
  in a corner may show a line between them.
- Light steps where the bounds end at an opening that has no portal, at the rim of a hatch, and between two rooms whose
  bounds overlap, by what the overlap is of a metre: let them touch.
- An opening more than 0.5 m from the bounds' side does nothing. So a room inside another is blended on its own side
  only, and its light ends at its bounds.
- A light in the leaf cell's shadow channels and not in the room's is seen whole behind the opening, as at a border
  between cells.
- In one interior probes still see through its inner walls.
- Leaf cells' probes that stand in a room darken what is outside, close to its wall, as before.
- A cell of the fog or of the lighting volume that reaches through a wall mixes both sides.
- More than 16 rooms over one leaf cell: there the largest read the leaf cell's probes
  (`ProbePageStats::rooms_left_out`).

A project lights a world with commands (LGT-66, review), in this order: `eucalyptus-cook world hlod --out
DIR`, `eucalyptus-cook terrain shelter`, `eucalyptus-cook light bake --world DIR --list`. The world cook
writes the cooked meshes the bake reads beside its payloads, and gives each cell the height of its objects and
rooms, which the probe grid covers. `--list` writes the baked payloads into the folder and then lists them in the
manifest, in place of what the baked cells and interiors had; `terrain shelter` and the bake keep each
other's payloads, and a new `world hlod` drops both and says so. The world file lists the static lamps and the
reflection captures (LGT-68, review): the world cook puts a lamp in the payload of its room's host cell, else in that of
the leaf cell under it. It also writes one colour a material, `<material>.bake_material`: the base colour factor times
its texture's mean in linear light, weighted by alpha under a mask, and the emission alike. An entry of the bake file's
`materials` goes before it. The limits:

- One colour a material: a wall half red and half white sends back pink light. Metal does as if it were painted.
- A masked or clear material stops light as a solid one does.
- A spot light, a lamp in a data layer and a colour temperature have no place in the world file.
- A cell that holds only a lamp has the height range 0 to 0, so one layer of probes.
- Two lamps in one place are two lamps.
- A rectangle or a disc is baked whole and not set at run time; it has no highlight on shiny things and moving things
  cast no sharp shadow in its light. Where GI comes from `sdf` its light is missing near the camera (LGT-74).
- A listed lamp shines in every time key: a street lamp that goes on at dusk also lights the noon key.
- An HDR texture's texels count as 1 at most, so an emissive one lights too little: give its colour in the bake file.
- A mesh gets a lightmap when its source has a second UV set or asks for one with `lightmap_uvs` (LGT-71, below).

A source's importer setting `lightmap_uvs` (LGT-71, review) lays lightmap UVs out in the mesh's own cook, under its own
asset id ([asset-pipeline](../assets/asset-pipeline.md)). `world hlod` and `light bake --list`, in that order, then give
each object of it a rect, and `light bake` says for each cell and room how many objects have a lightmap, how many texels
they take, the atlas side and what its bake warned of. The limits:

- A mesh that the world scales unevenly has uneven texels: a wall made of a stretched cube is coarser on its large side
  than the density says. Model walls in their own size where it shows.
- The bake makes no rect smaller than half its layout, so a dense layout in a coarse bake wastes room.
- Under `r.shadow.method` `baked` a lamp that the lightmap's mask holds throws static shadows as coarse as its texels.
  `cascaded` keeps the shadow map.
- A mesh with lightmap UVs may get fewer LODs than it asks for.
- A curved or many-sided mesh is cut into many charts, and each has more vertices at its edge.
- A cell whose lightmaps do not fit `r.gi.lightmap_max_size` fails its bake, as before.
- After the setting is changed the world is cooked and baked again, in that order.

A point lamp is baked without the light that falls straight from it. At run time `euc_world_render::WorldLamps`
(LGT-72, review) sets that from the same `static_lighting` payloads: a lamp shines while its cell is active, and its
room if it hangs in one, with the colour and lumens of the world file, shadows on, and a range that ends at 0.5 lux
(1 to 64 m). `LightingHandle::light` says what is set under a key, so `sync` sends only changes and sets a lamp again
that `clear_lights` took. `WorldLamps::light_key` names the light of a baked shadow channel, whether it is set yet or
not. `set_scale` dims a lamp or puts it out, kept while its cell is away. The limits:

- A lamp comes and goes in one step with its cell or room. If that is seen, load the cells farther out.
- The bake has no 0.5 lux end and no 64 m end.
- The bounced light does not follow the scale.
- A `LampId` holds until the world is cooked again with other lamps, so it is not for saves.

`r.shadow.max_local_lights` lamps have a shadow map in a view. For any other that casts shadows, the resolve and the
lighting volume take what the probes know (LGT-73, review): its channel in the pixel's page, else 1 if the page is of the
lamp's own place and 0 if not, blended with the other side's page in the metre behind an open portal. A light whose place
is not known shines as it did. Few lamps get a channel: the owner's own first, then those that can give its box the most
light. The limits:

- Without a map a lamp's shadow is as coarse as the probes, and moving things cast none.
- A listed lamp beyond the page's three or four channels lights only its own room, not through a window.
- Glass, particles, other translucent things and the volumetric fog take every lamp unshadowed (LGT-75).
- Without baked probes nothing stops a lamp that has no map.
- A light that the game sets shines as before, unless it is given a place.
- A world baked before LGT-73 keeps its channels, so a room's own lamps may lack their soft shadow until it is baked
  again.
- A room without probes of its own (baked before LGT-67, still being read, or left out of a full list) reads the
  outdoor page: its lamps light it, and shine outside through its walls.
- The lamps of a room do not light a room inside it, or the other way round, unless a portal joins them.

### Threading and memory

- CPU work is limited to `Extract` light-list deltas and pass setup: ≤ 0.3 ms render-thread budget.
  Systems run as kernel jobs; no CPU-side per-light loops at runtime beyond change processing.
- GPU memory (High tier, 4K output): VSM physical pool 512 MB, surface-cache atlas 256 MB,
  radiance cache 64 MB, screen probes and history 160 MB, TLAS 300–600 MB depending on scene.
  All allocated through the RHI with `MemTag::Lighting` accounting and reported to the
  renderer's budget.

### Phase 2 path

Phase 2 runs on the `wgpu` backend with no ray tracing, so v1 lighting is one `RenderFeature`,
`LightingFeature`, that replaces the renderer's basic lighting resolve. Its passes, per view:

1. **Clustered light assignment** (compute): froxels of 64 px tiles and 32 log-depth slices
   (near 0.1 m, far 500 m by default, the last slice open-ended) test each light's bounding
   sphere (a cone's bounding sphere for spot lights; for area lights the range plus the
   shape's extent, and for one-sided ones also the half-space in front of the emitter) against
   the froxel's view-space box and
   write a compact index list, at most `r.light.max_per_froxel` per froxel.
2. **Shadow maps**: the sun gets `r.shadow.cascades` cascades out to `r.shadow.distance_m`,
   split by the log split function, each `r.shadow.resolution` texels square. Cascades are
   stabilised: each covers its slice's bounding sphere, so its size does not change as the
   camera turns, and its centre snaps to whole texels in light space. Up to
   `r.shadow.max_local_lights` point and spot lights near the camera get shadow maps of
   `r.shadow.local_resolution`: one perspective map per spot light, six cube faces per point
   light. Casters are culled per map on the CPU from instance bounding spheres. Lookups filter
   with `r.shadow.pcf_samples` hardware-compared taps on a rotated disc, and each light's
   `ShadowBias` offsets the receiver along its normal and towards the light, in shadow texels.
3. **GTAO** (Jimenez et al. 2016) at full resolution: `r.gi.ao_directions` slice directions,
   `r.gi.ao_steps` horizon samples per side, within `r.gi.ao_radius_m`.
4. **Screen-space GI**: `r.gi.screen_rays` cosine-distributed rays per pixel march
   `r.gi.screen_steps` steps through the depth buffer. A hit takes last frame's lit HDR at the
   hit, reprojected with motion vectors, so bounces add up over frames; a miss takes the probe
   volume's radiance in the ray's direction, or the sky light without probes.
5. **Denoise**: the `Denoiser` v1 implementation accumulates GI and AO over time (history
   reprojected with motion vectors and rejected on depth change), then runs
   `r.gi.denoise_passes` à-trous passes with depth and normal edge stops.
6. **Screen-space reflections** (`r.gi.reflections` `ssr`): one GGX visible-normal ray per
   pixel below `r.gi.ssr_max_roughness` marches `r.gi.ssr_steps` steps across the screen
   through the linear depth. A hit takes last frame's lit HDR, reprojected with motion vectors;
   a miss or a rough surface takes the probes or the sky in the reflected direction. The
   denoiser accumulates the result over time, clipping history to the new frame's
   neighbourhood.
7. **Resolve** (fullscreen): a GGX and Lambert BRDF over the G-buffer for every directional
   light and every light in the pixel's froxel, area lights (rectangles, discs and
   emissive-mesh parts) by LTC, times shadows and, for the sun and the shadow-mapped lamps,
   contact shadows traced through the depth buffer; plus emissive, diffuse indirect times AO,
   and specular from the reflections (or the probes' radiance without SSR). It writes
   `scene.hdr`, the lit HDR target post reads, and `lighting.gi_source`, the same without the
   emission of drawn emitter parts, which the history copy keeps as next frame's GI and
   reflection input.

**Light probes**: a `ProbeVolume` is a grid of L2 spherical-harmonic radiance probes, baked by
rendering a small cube map at every probe through the full lighting path and projecting it,
once per bounce. Without probes, ambient light comes from the `SkyLight`'s two hemispheres.

`r.gi.method` `baked` lights with probes only; `screen` adds screen-space GI. Methods not built
yet fall back to `screen`, `r.gi.ao` `from_gi` falls back to GTAO, and every shadow method but
`baked` uses cascaded shadow maps until virtual shadow maps arrive. With `baked`, lightmapped
surfaces take the shadows of the static lights their lightmap's mask holds from the mask, and
those lights' maps draw only casters no lightmap baked (LGT-21); every other surface (no
lightmap, a translucent surface, a lighting-volume cell) takes those lights' static shadows from
the baked probes' visibility channels (LGT-23).

Other features find the outputs by graph name in each view: `scene.hdr` (the lit HDR,
`LIT_HDR`), `lighting.sun` (a 32-byte uniform: direction to the sun and angular radius, then
linear colour and lux), `lighting.linear_depth`, `lighting.ao`, `lighting.diffuse_indirect`,
`lighting.reflections`, `lighting.ssr_trace`, `lighting.gi_source`,
`forward.view_light`, `forward.lights`, `forward.froxel_grid`, `forward.froxel_lights`,
`forward.probes`, `forward.cascades`, `lighting.shadow_local`, and, while `r.light.volume` is on, `forward.volume` and `forward.lighting_volume` (LGT-16). `LightingHandle::sun` gives the same sun on the CPU. The AO signal
takes at most two à-trous passes; SSGI rays reach 4 m and treat surfaces as 0.25 m thick.

### Frame timeline (GPU, 60 fps High, 4K output, internal 1440p)

```text
graphics queue: | visibility (geometry) | VSM page mark | VSM render | direct resolve | screen probes trace+filter | reflections | composite |
async compute :           | surface cache update | radiance cache update | GTAO |            | denoise (spec) |
```

## Public API sketch

Signatures only. The `Light` components below are canonical names owned by this crate.

```rust
// ---------- Light components ----------
/// Shared fields for all light kinds. Units are physical; the editor shows both
/// physical and artist-friendly values.
#[derive(Component, Reflect, Clone)]
pub struct LightCommon {
    pub color: LinearRgb,             // linear Rec.709/sRGB primaries
    #[reflect(unit = "K", range = 1000.0..=40000.0)]
    pub temperature_k: Option<f32>,   // overrides color when set
    pub mobility: LightMobility,      // Static, Stationary, Movable
    pub casts_shadows: bool,
    pub shadow_bias: ShadowBias,
    pub ies_profile: Option<AssetRef<IesProfile>>,
    pub importance: LightImportance,  // hint for ReSTIR candidate selection and RT shadows
    pub channels: LightChannels,      // bitmask: world, characters, cinematic-only
}

#[derive(Component, Reflect, Clone)]
pub struct PointLight { pub intensity_lm: f32, pub radius_m: f32, pub source_radius_m: f32 }

#[derive(Component, Reflect, Clone)]
pub struct SpotLight {
    pub intensity_lm: f32, pub range_m: f32,
    pub inner_angle_rad: f32, pub outer_angle_rad: f32, pub source_radius_m: f32,
}

#[derive(Component, Reflect, Clone)]
pub struct AreaLight { pub shape: AreaShape, pub luminance_nits: f32, pub range_m: f32, pub two_sided: bool }

pub enum AreaShape { Rect { w: f32, h: f32 }, Disk { r: f32 }, Tube { length: f32, r: f32 } }

/// Sun and moon. Direction usually driven by `WorldClock` via environment.
#[derive(Component, Reflect, Clone)]
pub struct DirectionalLight { pub illuminance_lux: f32, pub angular_diameter_rad: f32, pub body: CelestialBody }

/// Distant sky lighting; radiance supplied by `euc_env_render` each frame.
#[derive(Component, Reflect, Clone, Default)]
pub struct SkyLight { pub intensity_scale: f32, pub lower_hemisphere_color: LinearRgb }

/// Marks a mesh whose emissive material contributes direct light via ReSTIR DI.
#[derive(Component, Reflect, Clone)]
pub struct EmissiveMeshLight { pub sample_weight: f32 }

pub enum LightMobility { Static, Stationary, Movable }
pub enum LightImportance { Low, Normal, High, Hero }

// ---------- Settings ----------
#[derive(Resource, Reflect, Clone)]
pub struct ShadowSettings {
    pub method: ShadowMethod,           // Vsm, VsmPlusRtSun, RayTraced, Baked
    pub vsm_physical_pages: u32,        // default 8192
    pub vsm_sun_clipmap_levels: u8,     // default 16
    pub smrt_samples: u8,               // 0 = hard
    pub contact_shadow_length_m: f32,
    pub max_shadowed_local_lights: u32, // above this, ReSTIR DI picks
}

#[derive(Resource, Reflect, Clone)]
pub struct GiSettings {
    pub method: GiMethod,               // Baked, SdfHybrid, HwrtHybrid, PathTraced
    pub screen_probe_spacing_px: u8,    // 16 default, 32 on Low
    pub rays_per_probe: u16,            // 64 default
    pub surface_cache_texels_per_frame: u32,
    pub radiance_cache_levels: u8,
    pub reflections: ReflectionMethod,  // Ssr, Hybrid, HwrtFull
    pub ao: AoMethod,                   // Off, Gtao, FromGi
    pub max_trace_distance_m: f32,
}

pub enum ScalabilityTier { Low, Medium, High, Ultra, PathTraced }

impl GiSettings { pub fn for_tier(tier: ScalabilityTier) -> GiSettings; }
impl ShadowSettings { pub fn for_tier(tier: ScalabilityTier) -> ShadowSettings; }

// ---------- Radiance cache ----------
/// World-space radiance cache shared with environment (fog in-scattering) and vfx (lit particles).
pub struct RadianceCache { /* GPU clipmaps; handles only */ }

impl RadianceCache {
    /// Bindless handles for shader sampling (irradiance at a camera-relative position).
    pub fn bindings(&self) -> RadianceCacheBindings;
    /// Force probes inside `bounds` to refresh (e.g. after destruction or a light switch-off).
    pub fn invalidate(&mut self, bounds: Aabb);
    pub fn stats(&self) -> RadianceCacheStats;
}

#[derive(Clone, Copy)]
pub struct RadianceCacheBindings { pub probe_atlas: BindlessIndex, pub clipmap_params: BindlessIndex }

// ---------- Denoising ----------
pub enum DenoiseSignal { Shadow, DiffuseIndirect, Specular, Ao }

/// Denoisers register as render-graph sub-passes. Implementations must be temporally stable
/// under camera cuts (reset history on `FrameContext::camera_cut`).
pub trait Denoiser: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    fn supports(&self, signal: DenoiseSignal) -> bool;
    fn add_passes(&self, graph: &mut RenderGraph, inputs: DenoiseInputs, ctx: &FrameContext) -> DenoiseOutputs;
}

pub struct DenoiseInputs {
    pub signal: DenoiseSignal,
    pub noisy: RgTexture, pub hit_distance: Option<RgTexture>,
    pub normal_roughness: RgTexture, pub depth: RgTexture, pub motion: RgTexture,
}
pub struct DenoiseOutputs { pub denoised: RgTexture, pub history_length: RgTexture }

// ---------- Feature registration ----------
pub struct LightingPlugin { pub default_tier: ScalabilityTier }
impl EnginePlugin for LightingPlugin { /* registers components, cvars, RenderFeature, agent surface */ }

/// The render feature the renderer schedules. Exposes outputs other features read.
pub struct LightingFeature;
impl RenderFeature for LightingFeature { /* add_passes(...) per view */ }

pub struct LightingOutputs {
    pub lit_hdr: RgTexture,           // scene radiance before translucency and post
    pub diffuse_indirect: RgTexture,
    pub specular: RgTexture,
    pub froxel_lights: RgBuffer,      // consumed by fog, particles, translucency
    pub shadow_atlas: RgTexture,      // VSM physical pool view for volumetric shadowing
    pub radiance_cache: RadianceCacheBindings,
}

// ---------- Baking ----------
pub struct LightBakeProcessor; // implements euc_asset_pipeline::Processor
pub struct BakeRequest { pub cell: CellId, pub time_keys: SmallVec<[f32; 8]>, pub quality: BakeQuality }

#[derive(thiserror::Error, Debug)]
pub enum LightingError {
    #[error("ray tracing requested but device lacks support")]
    RayTracingUnsupported,
    #[error("VSM physical pool exhausted ({requested} > {available} pages)")]
    ShadowPoolExhausted { requested: u32, available: u32 },
    #[error("invalid IES profile {0:?}")]
    InvalidIes(AssetId),
}
```

`RgTexture`/`RgBuffer`/`BindlessIndex` are render-graph and RHI handle types owned by
[renderer](renderer.md) and [rhi](rhi.md); names here are placeholders for theirs.

## Data formats and schemas

- **Light components** serialise via `euc_reflect` (RON in source, binary in cooked cells).
- **IES profiles**: imported from `.ies` (LM-63) to a cooked 1D/2D `R16F` texture asset (`IesProfile`).
- **Surface cards**: cooked per mesh LOD by a geometry-adjacent processor registered by this crate: `{card_count u8, cards: [{obb, axis, resolution_log2}]}` stored alongside `ClusterMesh`.
- **Mesh distance fields**: cooked 3D `R8_SNORM` bricks (8³) with a sparse brick index; ≤ 2% of mesh cooked size on average. Stored (`MSDF` v2, LGT-49) losslessly: the index and the bricks, each brick row's samples after its first as differences, in zstd frames of 64 KiB each; loaded, a field is the same bricks.
- **Night light point cloud**: per cell `{count u32, points: [{pos_cell_local: [u16;3], intensity: f16, color: rgb9e5, schedule_id: u8}]}`, zstd-compressed.
- **Baked GI**: per cell `ProbeVolume { origin, spacing, dims, sh_l2: [f16; 27] per probe, validity mask }` per time key; lightmaps as BC6H atlases.
- **CVars owned** (prefix `r.light.`, `r.shadow.`, `r.gi.`): `r.gi.method`, `r.gi.probe_spacing`, `r.gi.rays_per_probe`, `r.gi.surface_cache_budget`, `r.shadow.method`, `r.shadow.vsm_pages`, `r.shadow.smrt_samples`, `r.light.max_per_froxel` (256), `r.light.restir` (bool), `r.light.night_cloud_far_m` (300), `r.gi.debug_view`; for the phase 2 path, `r.shadow.resolution`, `r.shadow.cascades`, `r.shadow.distance_m`, `r.shadow.pcf_samples`, `r.shadow.local_resolution`, `r.shadow.max_local_lights`, `r.gi.ao_directions`, `r.gi.ao_steps`, `r.gi.ao_radius_m`, `r.gi.screen_rays`, `r.gi.screen_steps`, `r.gi.denoise_passes`, `r.gi.reflections`, `r.gi.ssr_steps`, `r.gi.ssr_max_roughness`, `r.shadow.contact`, `r.shadow.contact_length_m`, `r.shadow.contact_steps`, `r.light.area_shading`, `r.light.emissive_meshes`, `r.light.volume` and `r.light.volume_detail`.

## Integration points

| Module | Lighting consumes | Lighting provides |
|---|---|---|
| [renderer](renderer.md) | `RenderGraph`, `PassBuilder`, `RenderFeature`, `View`, `GpuScene` (instance bounds, change events), `FrameContext` (motion vectors, camera cut, jitter) | `LightingFeature` registration; `LightingOutputs` textures for later passes |
| [geometry](geometry.md) | `CullingPass` (for VSM page frusta), visibility buffer, HZB, `ClusterMesh` LODs for BLAS | Surface-card and distance-field processors that run alongside `MeshletProcessor` |
| [materials-shaders](materials-shaders.md) | `Material` evaluation entry points (full BSDF and a cheap "hit-lighting" variant), `ShaderModule`, `ShaderPermutation` | Light-loop shader library (`lighting.slang`) imported by material domains |
| [rhi](rhi.md) | `AccelStruct`, `BindlessHeap`, `Queue` (async compute), `GpuTimestamp` | — |
| [environment](environment.md) | Sky radiance (SH + cubemap), atmosphere transmittance LUT, sun/moon direction and illuminance | `RadianceCache`, `froxel_lights`, `shadow_atlas` for volumetric fog and clouds; wetness-driven roughness hook |
| [post-upscaling](post-upscaling.md) | — | `lit_hdr`, average luminance histogram input, per-pixel `diffuse_indirect`/`specular` for upscaler guide channels |
| [vfx](vfx.md) | — | `froxel_lights`, `RadianceCache` bindings for lit particles |
| [character-rendering](character-rendering.md) | Skin transmission data through its registered `ShadingModel` (materials extension point; no crate edge, character-rendering depends on us). Built (CHAR-02): the skin model's direct-light WGSL and its `char.skin_lut`, dispatched on the G-buffer's model word | Shadow terms, GI, contact shadows; per-light channels for cinematic rigs |
| [time-weather](../world/time-weather.md) | No crate edge: sun, moon, clock time and wetness arrive through [environment](environment.md) | — |
| [world-partition](../world/world-partition.md) | `CellId`, `CellState` (bake data and point clouds stream with cells), `OriginShift`; `euc_lighting_bake` reads cooked worlds (`WorldManifest`, `GridDesc`, `StaticMeshes`) to build bake scenes (peer edge, LGT-22) | The `static_lighting` cell payload kind (LGT-22); the `baked_lighting` and deferred `baked_lighting_key` kinds, of cells and of interiors (WPART-46), streamed by `euc_world_render::WorldBakedLighting` (LGT-37); the `reflection_captures` and deferred `reflection_capture` kinds, streamed by `euc_world_render::WorldCaptures` (LGT-27) |
| [asset-pipeline](../assets/asset-pipeline.md) | `Processor`, `DerivedDataCache` | `LightBakeProcessor`, IES importer |
| [destruction](../simulation/destruction.md) | No crate edge: fracture swaps arrive as `GpuScene` static-bounds-changed events | — |
| [diagnostics](../core/diagnostics.md) | `Metrics`, `BudgetMonitor` | Per-pass GPU timings, page and texel counts |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `light.*` commands |

**Interface requests**

- To [renderer](renderer.md): `GpuScene` must emit per-instance "static bounds changed" events (instance id + old/new AABB) so VSM static pages and the surface cache can invalidate precisely.
- To [geometry](geometry.md): `CullingPass` must accept arbitrary view frusta plus a page mask (VSM pages), not only camera views.
- To [materials-shaders](materials-shaders.md): every `MaterialDomain::Surface` material must compile a "hit-lighting" permutation (albedo, normal, emissive only) for ray hit shaders.

## Performance budgets

GPU timings on the console-baseline reference (README §2.1), 4K output at 1440p internal for
single-player (16 ms GPU frame) and 1080p internal for competitive (8 ms GPU frame). Lighting's
share is ≤ 6.0 ms single-player High and ≤ 2.5 ms competitive.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Total lighting GPU, single-player High, city day | ≤ 5.0 ms | 6.0 ms | `GpuTimestamp` per pass, `bench_city_day` capture |
| Total lighting GPU, single-player High, city night (rain) | ≤ 5.5 ms | 6.5 ms | `bench_city_night_rain` |
| Total lighting GPU, competitive tier (Medium GI, 1080p) | ≤ 2.0 ms | 2.5 ms | `bench_150_pocket` |
| Clustered culling, 20k visible lights | ≤ 0.25 ms | 0.4 ms | `bench_froxel_cull` |
| VSM page render, steady camera | ≤ 0.6 ms | 1.0 ms | `bench_vsm_steady` |
| VSM page render, 300 km/h drive | ≤ 1.2 ms | 2.0 ms | `bench_vsm_drive` |
| Screen probes + integrate (1440p) | ≤ 1.5 ms | 2.2 ms | per-pass timer |
| Surface cache + radiance cache update (async compute) | ≤ 1.0 ms | 1.5 ms | per-pass timer |
| Reflections (High, wet city) | ≤ 1.0 ms | 1.6 ms | `bench_city_night_rain` |
| Run-time capture face render (128², High) | ≤ 0.4 ms | 0.8 ms | `bench_capture_face`: one face's capture view, every renderer pass, the city day |
| Capture prefilter (128², 256 samples) | ≤ 0.15 ms | 0.3 ms | `bench_capture_prefilter`: the box pyramid and the GGX prefilter of one capture |
| Capture BC6H encode (128², 8,190 blocks) | ≤ 0.3 ms | 0.6 ms | `bench_capture_encode`: every mip of one capture |
| Capture relight (128², 7 terms) | ≤ 0.05 ms | 0.1 ms | `bench_capture_relight`: one capture's terms summed into its slot, its encode not counted |
| CPU render-thread cost (extract + setup) | ≤ 0.3 ms | 0.5 ms | `euc.lighting.*` spans |
| GI lag after light switch / door open | ≤ 4 frames to 90% converged | 8 frames | `test_gi_response` |
| Lighting GPU memory (High, 4K) | ≤ 1.3 GB | 1.6 GB | RHI memory tags |
| Shadow-related hitch (frame > 2× budget) | 0 in 1-hour soak | 0 | soak gate |
| Mesh distance fields and cards, share of cooked mesh bytes | ≤ 2% | 10% | `bench_mesh_gi_size`: LGT-30's corpus of engine-made meshes at the project defaults, all fields' and cards' bytes over all cooked meshes', both as a package stores them (zstd 9, the writer's block rule; LGT-49) |

The four capture rows were added by LGT-31 with targets set from the work each does, not from a
measurement: the benches record only on a real GPU with timestamps, and the only samples so far
are lavapipe's (LGT-31's Built paragraph), for a person to replace with the reference GPU's and to
confirm or restate the targets.

The mesh size row is not a timing: its target is "Data formats and schemas"' 2% of mesh cooked
size on average, and its hard limit was set by LGT-30 from the first measurement (4.9%), confirmed by delegated review; the 2% target stands, read over bytes, and the
gap is LGT-49 (batch39-ruling-a.md P3, F1). LGT-49 (done) stores fields losslessly in zstd frames, with every field's samples unchanged,
and the row measures both sides as a package stores them (`reviews/p4m-pr984-review.md`
ruling 1): 1.55%, from 1.90% on the same measure before it (raw bytes 4.9% to 0.96%).

Competitive rule: lighting must never add latency. No pass may require more than one frame of
pipelining, and temporal history must survive camera cuts without a visible black frame.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `bevy_pbr` / Bevy Solari (study) | latest stable (verify at implementation time) | Reference | Clustered forward+ lighting, cascaded shadows, early ReSTIR experiments; readable Rust/WGSL | Tied to Bevy renderer types; no VSM; GI experimental | Port ideas (froxel layout, light packing) into our `RenderFeature`; do not depend on it. Why: we need our own render graph and GPU scene |
| AMD FidelityFX (SSSR, CACAO, Denoiser, Brixelizer GI) | latest SDK (MIT) | 1 | v1 reflections, AO and shadow denoisers; Brixelizer as a candidate SDF GI backend | C++/HLSL; integration through RHI native backends only; some passes not portable to `wgpu` | Wrap behind `Denoiser` and pass traits; compile HLSL via our shader toolchain. Replace with in-house Slang ports by v2 so all backends share code |
| NVIDIA RTXDI / NRD | latest (licence check required: NVIDIA RTX SDK licence, not OSI) | 1 (PC-high only, flagged) | ReSTIR DI/GI reference and NRD denoisers on NVIDIA hardware | Non-permissive licence; vendor-specific | Human licence approval required. Use only as optional plugin and as correctness reference; in-house ReSTIR is the default. Why: avoid vendor lock-in and licence risk in the core |
| Intel Open Image Denoise (OIDN) | 2.x (Apache-2.0) | 0 | Offline denoise for `euc_lighting_bake` and path-traced reference | Not real-time | Keep for bakes |
| `embree` (Apache-2.0) via C API | 4.x | 0 | CPU ray tracing for bakes on build agents without GPUs | CPU only | Keep for bake farm; GPU bake is primary |
| `glam` (via `euc_math`) | latest | 0 | Math in CPU-side light code | — | Through `euc_math` only |
| Published techniques (no code) | — | 2 | VSM (Epic), Lumen surface cache, ReSTIR (Bitterli 2020, Ouyang 2021), GTAO (Jimenez 2016), SVGF (Schied 2017) | — | In-house implementation is the plan for the core GI/shadow path; no suitable permissive Rust implementation exists at this scale |

Plan: the core of this module (VSM, surface cache, radiance cache, screen probes) is in-house from
v1 because nothing open-source fits our render graph and scale. Third-party code is limited to
denoisers and bakes, behind traits, so it can be removed without touching consumers.

## Everything needed to be fully operational

- **Renderer integration**: `LightingFeature` registered; async-compute scheduling; transient
  resource aliasing for probe and denoiser buffers.
- **Asset processors**: surface-card placement, mesh distance fields, IES import, night light
  point clouds, baked probe volumes; all deterministic and cached in the derived-data cache.
- **Shader library**: `lighting.slang` (light loop, BSDF hooks, shadow sampling, radiance-cache
  sampling) consumed by materials, VFX and environment.
- **Editor UI** (world-editor (studio)): light placement gizmos with physical
  units, IES preview, tier switcher in viewport, debug-view menu, bake panel (per cell, progress,
  cache hits), light-complexity overlay, "why is this dark" inspector (shows top contributing
  lights and GI trace hit types at the cursor).
- **Content**: reference scenes: Cornell box, Sponza-class atrium, `city_block_day`,
  `city_block_night_rain`, interior with doors (GI response), forest (alpha foliage shadows),
  tunnel (light leaking), plus a 4 km² city slice from P5 content.
- **Test data**: path-traced ground-truth images for each reference scene at fixed cameras.
- **Hardware**: RT-capable GPUs in CI perf runners (one per vendor) and a non-RT runner for
  the SDF/baked path.
- **Docs**: lighting artist guide (units, mobility, light channels), tier matrix, `AGENT.md`.

### Definition of done (v1, P2)

- [ ] Light components, GPU light list, clustered culling and direct lighting working on all backends.
- [ ] Cascaded shadow maps for the sun; contact shadows.
- [ ] Screen-space GI (screen probes, screen traces only), GTAO, SSR and baked probe-volume GI via `euc_lighting_bake`.
- [ ] Temporal + à-trous denoisers behind `Denoiser`.
- [ ] Debug views and agent surface registered and tested.
- [ ] Hard-limit budgets met on the P2 course at Low/Medium/High.

P4 adds: VSM with static/dynamic caching for sun and local lights; real-time GI from the surface
cache, radiance cache and SDF-traced screen probes.
v2 (P5) adds: HWRT tracing, hybrid reflections, night-city aggregation, ReSTIR DI; all "target"
budgets met in the 4 km² city.
v3 (P7) adds: path-traced tier with ReSTIR GI + ML denoiser, 200 km² scale soak, flagship night
city at hard limits.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Light unit conversions (lm ↔ cd ↔ nits ↔ lux), froxel slice math, VSM page addressing and wrap, SH projection/eval | Exact or ≤ 1e-5 relative error; 100% of conversions covered |
| Property | Froxel culling never drops a light whose bounds intersect a froxel (compare to brute force on random lights/cameras) | Zero false negatives in 10k random cases |
| Property | VSM cache: after random static/dynamic instance moves, rendered shadow equals a full re-render | Max per-texel depth diff ≤ 1e-6 in 1k cases |
| Golden (image) | Reference scenes vs path-traced ground truth, per tier | FLIP mean ≤ 0.05 (High), ≤ 0.10 (Medium), ≤ 0.15 (Low); diffs need human approval to re-baseline |
| Golden (image) | Regression vs last approved capture of same tier | FLIP mean ≤ 0.01 |
| Energy | White furnace test with all GI methods | Radiance within 2% of expected |
| Temporal | Static camera 300 frames: per-pixel luminance variance after convergence | ≤ 1% (no shimmering); measured on `forest` and `city_block_night_rain` |
| Response | Light toggle / door open in interior scene | 90% converged ≤ 4 frames (target), 8 (hard) |
| Leaking | Tunnel and interior scenes: luminance in sealed rooms with sun at noon (baked method: `a_sealed_room_is_dark_at_noon`, LGT-67) | ≤ 0.5% of exterior luminance |
| Large world | Run reference at 90 km from origin vs at origin | FLIP ≤ 0.01 between them |
| Perf | Benchmarks in Performance budgets | Hard limits block merge; > 5% regression blocks unless approved |
| Soak | 1-hour drive loop at 300 km/h through city day→night cycle | No hitches attributable to lighting; GPU memory growth ≤ 1% |
| Fuzz | IES parser, baked-GI deserialiser | 1 CPU-hour nightly, zero crashes |

## Implementing with AI

### Task slicing (in order)

1. **Components and settings**: light components, `ShadowSettings`, `GiSettings`, cvars, unit conversions. Gate: unit tests, schema export.
2. **GPU light list + clustered culling + direct resolve** (no shadows). Context: renderer `RenderFeature`, materials BSDF entry points. Gate: froxel property test, Cornell golden (direct only).
3. **VSM v1** (sun clipmap, then local lights), then **caching**. Gate: VSM cache property test, `bench_vsm_*`.
4. **Contact shadows, GTAO, SSR**. Gate: goldens.
5. **Denoiser trait + temporal/à-trous implementations**. Gate: temporal stability test.
6. **Bake processor** (probe volumes, then lightmaps) and runtime baked GI. Gate: goldens vs path tracer.
7. **Path-traced reference mode** (needed early as ground truth for every later task). Gate: furnace test, convergence.
8. **Surface cards + mesh SDF processors**. Gate: cook determinism, size budgets.
9. **Surface cache, radiance cache, screen probes** (three separate tasks, one agent each, lead agent integrates). Gate: goldens at Medium/High, response test, leaking test.
10. **HWRT tracing backend and hit-lighting**. Gate: goldens, perf.
11. **Reflections hybrid**, **ReSTIR DI**, **night-city aggregation**. Gate: `city_block_night_rain` budgets.
12. **Editor panels and debug views** (editor crate, separate task).

### Context to give agents

- This doc's "How it works" subsection for the pass being built, the renderer render-graph API,
  materials shader entry points, the reference scenes and their ground-truth images.
- Papers by name (listed in Open-source starting points); agents should cite which variant they implement in the PR.

### Invariants to put in every prompt

1. All lighting quantities are linear and in physical units; no hidden exposure scaling before post.
2. Every pass is a render-graph pass; no direct RHI command recording outside the graph.
3. All world-space GI structures are camera-relative and survive `OriginShift` without history loss.
4. No pass adds a frame of latency; history is reset on camera cut.
5. Each tier stays within its ms budget; new features must declare a tier and a cvar.
6. Static content changes invalidate caches only within their bounds; never full-cache flushes on gameplay events.

### Known traps for agents

- Tuning a golden pass by adding a fudge factor (energy not conserved); the furnace test catches it, reviewers must check.
- Using screen-space data as the only source (leaking and missing off-screen light); goldens include off-screen emitters.
- Temporal accumulation that ghosts under fast motion (only tested on static cameras); include the 300 km/h test.
- Hard-coding NVIDIA-only paths; every feature needs a non-vendor fallback.
- Over-allocating VSM pages to hide aliasing, blowing the memory budget.

### Human review required

- Golden re-baselines, any change to tier definitions or budgets, use of non-permissive SDKs, and
  changes to shared shader library interfaces.

## Agent surface

Namespace `light.`. Reads need `world.read`; `light.capture` and `light.golden_compare` need
`capture`; `light.set_settings`, `light.set_tier` and `light.debug_view` need `world.write`
(`asset.write` too with `persist: true`); `light.bake` needs `asset.write`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `light.list` | `{world, bounds?, kinds?, limit}` | `[{entity, kind, intensity, mobility, shadows}]` | None |
| `light.get_settings` | — | `{shadow: ShadowSettings, gi: GiSettings, tier}` | None |
| `light.set_settings` | `{patch}` | `{ok}` | Changes cvars/resources (session-scoped unless `persist: true`) |
| `light.set_tier` | `{tier}` | `{ok, applied_settings}` | Applies tier preset |
| `light.capture` | `{view?, buffers: ["lit","diffuse","specular","shadow","ao","probes"]}` | `{images: [asset_ref]}` (EXR) | Writes capture to session storage |
| `light.debug_view` | `{mode}` | `{ok}` | Sets viewport debug view |
| `light.pass_timings` | `{frames}` | `[{pass, mean_ms, p99_ms}]` | None |
| `light.explain_pixel` | `{view, x, y}` | `{top_lights: [{entity, contribution}], gi_hit_types, shadow_source}` | None |
| `light.bake` | `{cells: [CellId], quality}` | `{job_id}` | Starts bake in the cook farm |
| `light.golden_compare` | `{scene, tier}` | `{flip_mean, flip_p99, diff_image}` | None |

Invariants exposed (`light.invariants`): the six invariants above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P2–P4 | Clustered direct lighting, cascaded shadows, contact shadows, screen-space GI, GTAO, SSR, baked probe GI, temporal/à-trous denoisers, path-traced reference, FidelityFX wrappers; P4 adds VSM with caching and SDF-traced real-time GI (surface cache, radiance cache, screen probes) | P5 night city needs hardware-RT GI and reflections and night-light aggregation |
| v2 | P5–P6 | HWRT tracing, hybrid reflections, ReSTIR DI, night-city aggregation; in-house denoisers replace FidelityFX | Flagship 200 km² needs path-traced tier, or v2 misses High budgets at night by > 10% |
| v3 | P7 | Path-traced tier with ReSTIR GI, ML denoiser (in-house, trained on our path-traced goldens), neural radiance cache option, work-graph driven VSM page rendering when RHI exposes it | — (10-year target) |

10-year note: hardware RT will be universal; the SDF path should become a fallback only for
handhelds, and the engine should treat path tracing plus ML denoise as the default High tier.

## Risks and open questions

- **Light leaking in dense interiors** (thin walls in procedurally generated buildings). Mitigation: procgen enforces minimum wall thickness 10 cm; leaking test in CI; interior cells can pin baked GI.
- **Surface-cache card coverage on AI-generated meshes** (odd topology). Mitigation: card placement validator in asset pipeline rejects meshes with < 80% card coverage; fallback to SDF hit-lighting.
- **Alpha-tested foliage cost in RT**. Mitigation: VSM for foliage, RT only for opaque; foliage BLAS uses opaque proxy at distance.
- **Denoiser ghosting at 300 km/h**. Mitigation: velocity-aware history clamp; dedicated drive test.
- **Vendor SDK licences** (RTXDI/NRD). Mitigation: optional plugin, human approval, in-house default.
- **Competitive fairness**: GI and shadows must not hide players differently across tiers. Mitigation: competitive mode forces a fixed lighting tier set and a minimum ambient floor on characters (`r.light.competitive_ambient_floor`); verified by bot visibility tests in [verification](../ai-tooling/verification.md).
- **Open question**: should the radiance cache be shared across split-screen views or per view? Lean: shared world-space cache, per-view screen probes.
- **Proposed**: none.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| LIGHT-D1 | Virtual shadow maps as the primary shadow method from P4 (cascaded maps bootstrap P2–P3) | Consistent texel density across huge view distances; caching fits mostly-static cities | Cascaded shadow maps (resolution cliffs, redraws every cascade); RT-only (foliage cost, non-RT tiers) |
| LIGHT-D2 | Hybrid GI: screen probes + surface cache + radiance cache, traced by HWRT or SDF | Proven at open-world scale; scales from SDF to HWRT to path tracing with one data model | Voxel cone tracing (leaks, memory); DDGI-only (low-frequency, probe placement in cities); baked-only (no dynamic time of day) |
| LIGHT-D3 | ReSTIR DI for many shadowed lights | Cost independent of light count; needed for night city | Per-light shadow maps (cost scales with lights) |
| LIGHT-D4 | Physical light units throughout | Matches camera exposure in post, consistent across content and generated assets | Artist-relative units (inconsistent day/night) |
| LIGHT-D5 | Night-city lights aggregated into per-cell point clouds | 100k windows without exploding light lists | Real lights everywhere (memory, culling cost) |
| LIGHT-D6 | Path-traced reference built in v1 | Ground truth for goldens; agents need an objective target | Artist-approved captures only (subjective, drifts) |
| LIGHT-D7 | Third-party code only behind `Denoiser`/pass traits | Replaceable without consumer changes; licence isolation | Deep integration of vendor SDKs |
