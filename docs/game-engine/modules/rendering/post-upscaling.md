# Post-processing and upscaling (`euc_post`)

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
| Crate(s) | `euc_post`, `euc_post_ml` (in-house ML upscaler and frame interpolation runtime; inference only through `euc_inference`) |
| Depends on | [renderer](renderer.md), [rhi](rhi.md), [lighting-gi](lighting-gi.md) (`lit_hdr`), [environment](environment.md) (`Underwater`), [materials-shaders](materials-shaders.md) (`MaterialDomain::PostProcess`, shader toolchain), [behavior](../game-ai/behavior.md) (`euc_inference`, planned L2; `euc_post_ml` only), core/* |
| Used by | Every client view; [ui-runtime](../gameplay/ui-runtime.md) (composited after tonemap), editor-shell (studio) viewports |
| Phase first needed | P1 (stub: simple glow), v1 by P2 (TAA, tonemap, exposure, bloom, LUT), competitive preset by P3, v2 by P4 (upscaler plugins, DRS, motion blur), v3 by P7 |
| Status | Design |

## Implementation status

**Done.** `PostFeature` in `euc_post` runs on the GPU at the Post insertion point, from the lit HDR (`scene.hdr`) to the view's output. Its write to the output culls the renderer's simple tonemap. It declares that write and its read of the lit HDR, so the renderer builds it after the deferred path in any add order. `PostHandle` sets the `PostStack`, resets history, captures each `Stage` and reads exposure, counters and GPU pass timings.

- Post-process materials (MAT-17, done): `PostFeature::with_materials(runtime)` draws the PostProcess-domain materials a view's `PostStack::materials` names, in order and at their weights (at most `MAX_POST_MATERIALS`, 8), each one full-screen pass `post.material.<i>` over the HDR after the lens effects and before the LUT and the tonemap, reading the scene's depth. Post volumes and a camera's overrides blend them (`PostOverrides::materials`: a volume's materials fade in from nothing by its weight). A material still compiling draws nothing. `PostFeature::new()` draws none, as before. The pipelines and instances come from `euc_materials` (peer edge `euc_post` → `euc_materials`).
- Jitter contract: `RenderFeature::jitter` lets one feature set each view's sub-pixel jitter, and the view uniforms shift the projection by it. Motion vectors stay free of jitter. Post uses Halton (2, 3) over 8 phases (`stack::jitter`).
- TAA at native resolution (TAAU under render scale is below): motion-vector reprojection from the closest depth in 3x3, Catmull-Rom history, variance clipping in YCoCg with `r.post.taa_gamma`, and a history length per pixel (with the thin-feature lock packed beside it since POST-22, both in the `post.taa_aux` history beside the stored depth since POST-23). Disocclusion compares the closest depth with the stored history depth, and a nearer surface still two render pixels away is not one (POST-24). The optional `post.reactive_mask` raises the current weight. A camera cut (`reset_history`), a teleport and a new size start a new history.
- Exposure: a 256-bin histogram of EV100 from -10 to +20, average, centre-weighted and spot metering, percentile trimming, and adaptation at separate up and down speeds. Manual and physical-camera (`PhysicalCamera`) EV100 use the same mapping. `r.post.exposure_compensation` adds stops. `exposure` holds the CPU references.
- Bloom: a 13-tap downsample chain and tent upsample with additive blending, then a composite. Threshold 0 blends toward the blur and keeps energy; a threshold adds a soft-kneed bright part. `r.post.bloom` turns it off.
- Colour: the whole grade is baked on the CPU into a 33 or 65 cubed LUT (`r.post.lut_size`) over a log2 shaper, applied after exposure in the tonemap pass. The grade is white balance and tint, contrast, saturation, the tonemapper (`r.post.tonemapper`: AgX, ACES fitted, PBR Neutral), lift, gamma and gain as in the CPU `grade`, and an authored `.cube` LUT (`CubeLut::parse`) with a weight. `grade_color` is the CPU reference.
- Debug: `PostDebug::History` shows TAA history length.
- The CPU `glow`, `tonemap`, `grade` and `taa_blend` stay as references.

**Done (phase 3).** Contrast-adaptive sharpening (`r.post.sharpen`) just before the grade, on the exposed colour squeezed into 0..1 by `x / (1 + x)`, so the grade is read once a pixel; it stays within 0.06 (sRGB; measured 0.044) of sharpening the graded image (POST-01, `sharpening_before_the_grade_matches_its_cpu_reference`), the colour-vision correction (daltonisation for protan, deutan and tritan at a strength, `r.post.colorblind_filter` and `r.post.colorblind_strength`) and the simulation for checking content (`r.post.colorblind_simulation`, at `r.post.colorblind_simulation_severity` from 0.1 to 1: Machado's published severity matrices for protan and deutan, interpolated between the 0.1 steps, and Brettel, Viénot and Mollon's two-plane tritan, chosen per pixel, after a CPU check found Machado's tritan visibly off it) as one matrix a simulation plane, followed by a hue-preserving range step in place of a per-channel clamp (below 0 the colour mixes towards its own luminance, above 1 it scales down; the hue a correction makes moves at most 5.1° in Oklab where the clamp moved it 21°), all in the tonemap pass (POST-28, done); the flash limiter (`r.post.flash_limiter`) in the exposure pass, which dims a frame whose mean displayed luminance rises more than 10% per sixtieth of a second, and never more than 10% in one frame, and holds a rise once five changes of 12.5% or more fall in the last second, so at most three flashes a second pass (POST-16, done; the owner accepted the numbers as written, POST-02). Each has a CPU reference (`cas_sharpen_hdr` on `cas_sharpen`, `ColorVision`, `FlashLimiter`) and a GPU test against it. Profile rules (`PostProfileRules`, RON with `forbid` and `ranges`): the competitive profile (`COMPETITIVE_RULES`) forbids frame generation, depth of field, motion blur, the ML upscaler, grain, chromatic aberration, vignette and lens flare, and keeps exposure compensation within one stop and dynamic resolution at 67% or more and 7.5 ms. `PostStack::set_profile(Competitive)` installs them and pulls the stack inside; `try_setting` refuses a forbidden value with a `ProfileViolation`, and the renderer's settings path does not apply it. The rules hash the same on every machine (`PostProfileRules::hash`) for integrity reports, and player settings turns them into session locks (`SessionLocks::from_post_rules`) so the menu shows them. That call is behind `euc_settings`' `post` feature, which only a client's 3D `world` feature turns on, so a client without it links no `euc_post` (KERN-19, done); the rules stay in `euc_post`, beside `check`, which enforces them (POST-15, done).

**Done (reduced-motion profile, POST-04).** `REDUCED_MOTION_RULES` forbids motion blur, film grain (moving noise) and lens flare (ghosts that sweep with the camera) and keeps the flash limiter on, through the rules' new `keep_on` list. The player's `ui.reduced_motion` (player settings, Accessibility) reaches the stack like any setting and `PostStack::set_reduced_motion` lays these rules over the profile's: `PostProfileRules::combine` takes every forbidden value and kept toggle of both and narrows each range to the overlap, so the stricter rule wins in either order, and switching the profile keeps reduced motion. Post adds no camera shake of its own; shake is the camera's (gameplay). Session locks pin a kept toggle on. Tests: `reduced_motion_rules_refuse_motion_and_keep_the_flash_limiter`, `profiles_combine_with_the_stricter_rule_winning`, `reduced_motion_applies_over_any_profile` and `combined_post_rules_lock_both_profiles` (euc_settings). UI-08's transitions also read it, and it is live.

**Done (agent surface in this crate, POST-13).** The `post_*` tools (`post_get_stack`, `post_pass_timings`, `post_capture`) live in `PostSurface` behind the `tools` feature, over `euc_agent_surface` without `host` and the asset pipeline's PNG encoder, and `euc_engine_mcp` only registers it. Names, schemas and versions are unchanged, and a build without `tools` links none of it.

**Done (TAAU and render scale, POST-03).** `r.post.scale` (live, 0.33 to 1) sets the render size per axis: post answers the renderer's `render_scale` hook for main and editor views, the scene draws at the render size, and TAA upsamples into a history at the output size. `PostStack`'s own default is 1.0, so a stack with no settings applied stays native; games get the catalogue's 0.67. Jitter uses `ceil(8 / ratio²)` phases, from 8 at native to 32 at 50% (`jitter_phases`). TAAU builds each output pixel's current value from the 3x3 render samples with a Gaussian in output pixels and weights it by how near the nearest sample came, so a far sample leans on the history. Two rules apply only under render scale. A nearer surface than last frame keeps its history, clipped, instead of resetting it; the reset made thin features flicker. A ridge in the render samples sets a thin-feature lock, which keeps the history from being clipped, or read as a disocclusion, in the frames the jitter misses the feature; it decays 1/8 a frame and ends when the pixel's motion moves more than half an output pixel from the motion it was set with, so a moving wire leaves no trail. The lock is `post.taa_lock` (Rgba16Float, lock and motion), kept for every TAA view since POST-14, native included: 66 MB more at a 4K output. TAA and TAAU are one `fs_taa` since POST-14; scale 1.0 matches native bit for bit (`scale_one_matches_native_taa`). Without TAA, a scaled view is upscaled bilinearly (`post.upscale`). The competitive profile keeps `r.post.scale` at 0.67 or more (`COMPETITIVE_RULES` and a settings rule), which changes its rules hash. Tests run three scenes built in the test at a 128x128 output against a 16x supersampled render of each of the last 8 poses; they stand in for `thin_wires`, `foliage_motion` and `fast_strafe` and are not approved goldens. Measured on lavapipe (mean FLIP, TAAU then bilinear): thin wires 0.0142 / 0.0375 at 67% and 0.0270 / 0.0552 at 50%; a panning camera 0.0269 / 0.0396 and 0.0350 / 0.0540, with less frame-to-frame error than bilinear; a moving wire leaves 0.69% and 0.37% of pixels off by more than 10% (`taau_quality_at_67_percent`, `taau_quality_at_50_percent`, `taau_does_not_trail_a_moving_thin_wire`). Known limits: a moving feature thinner than a render pixel fades under TAAU, because its lock ends.

**Done (thin features at native resolution, POST-14).** TAA and TAAU are one pipeline (`fs_taa`): only the reconstruction filter and its confidence weight run when the view renders below its output size, and the nearer-surface rule, the thin-feature lock and its motion-divergence release run at native resolution too. The lock history (`post.taa_lock`) is now kept for every TAA view, 66 MB at a 4K output. Where the reactive mask is set, a lock ends and no new one is set. Measured on lavapipe at native: thin wires 0.0157 mean FLIP (0.0285 before) with 0.00067 flicker (0.0066 before) and a per-pixel luma spread of 0.0021 over 8 frames after 30 to settle; a pan 0.0207 (0.0246); a moving wire 0.0070 with 0.54% ghosted pixels (0.0071 and 0.45% before). Tests: `native_taa_keeps_thin_wires_stable` (the spec's temporal-stability test), `native_taa_does_not_trail_a_moving_thin_wire`, `native_taa_pan_stays_within_its_bound` and `the_reactive_mask_ends_thin_feature_locks` (a rig that writes the mask over half the view and reads the lock back). The bounds are these measurements plus about 30%, for a person to confirm.

**Done (camera effects, POST-07, done).** Depth of field, motion blur and the lens effects, each off by default and adding no pass or texture while off (`effects.rs` holds the settings and the CPU references). They run on main and editor views after TAA or the upscale: depth of field, motion blur, bloom, the lens pass, then the grade. Depth of field (`r.post.dof`) takes its circle of confusion from a thin lens (`DofSettings::coc`: aperture, focal length, sensor height, focus distance, capped at `max_coc`), prefilters to half resolution keeping the nearest circle of each four texels, gathers in rings where a sample counts only if its own circle reaches the pixel, and composites over the sharp image where the circle is over a pixel. A sample behind the pixel blurs no further than the pixel, so a blurred background stays off a sharp foreground; a blurred foreground spreads over what is behind it. `r.post.dof_quality` is the ring count: `gaussian` one (9 taps), `gather` two (25), `bokeh` three (49) with brighter samples weighted up; the quality tiers pick one, two, two and three. Motion blur (`r.post.mblur`) follows McGuire 2012: blur vectors in output pixels (half the motion while the shutter is open, `shutter_angle_deg`, capped at `max_blur`), the longest per 16 pixel tile and of its neighbours, and a gather along it weighted by depth order; the camera's and objects' shares scale separately, and a still scene is untouched texel for texel. The lens pass does chromatic aberration (`r.post.chromatic_aberration`: red and blue read radially either side), flare ghosts (`r.post.lens_flare`: the blurred bright image mirrored through the centre at fixed scales, over a threshold), lens dirt (`r.post.lens_dirt`: the blurred bright image through a mask, built in or set with `PostHandle::set_lens_dirt`) and the vignette (`r.post.vignette`); the flare and the dirt read the bloom chain's second level and build the chain when bloom is off. Film grain (`r.post.grain`) is in the tonemap pass on the display-linear image: an integer hash of the pixel and the frame, scaled by `2·sqrt(l·(1−l))` so the mean holds and nothing clips. `PostStack::enforce` turns off every effect the profile's rules forbid (the competitive profile all but lens dirt; reduced motion the blur, the grain and the flare), and `set_camera` shares one `PhysicalCamera` between exposure and the lens. Not built: tile classification and sprite scatter for bright bokeh, sprite flares at light positions, rain on the lens and underwater distortion, and any budget bench; the tests measure properties at 64 pixels on the software rasteriser, and a person has not yet looked at the effects at a real resolution.

**Done (HDR output and the GPU bake, POST-08, review).** `PostStack::output` (`HdrOutput`) sends the graded image to the display in the mode `r.post.hdr_mode` asks for when the view's output can carry it: scRGB on a float target, HDR10 (Rec. 2020 primaries, the PQ curve) on `Rgb10a2Unorm`, SDR otherwise and by default, unchanged. HDR is the SDR picture with its highlights expanded: the graded display-linear image sits at paper white (`r.post.paper_white`) and is multiplied by `1 + (headroom − 1)·m⁴` of its largest channel, with headroom the peak (`r.post.hdr_peak_nits`, or the display's, 1000 nits until the swapchain reports one) over paper white; the dark and middle of the image are the SDR image, SDR white reaches the peak, and hue holds. The picture's gamut stays Rec. 709 inside the HDR10 container. `output.rs` is the CPU reference (`HdrOutput::encode`, `pq_encode`). The grading LUT is baked on the GPU: when the grade or `r.post.lut_size` changes, one compute pass (`post.lut_bake`, the grade in WGSL) writes the 3D LUT, an imported graph texture (`post.grade_lut`) the tonemap pass reads; `bake_lut` stays as the CPU reference. An authored LUT is uploaded as a 3D texture and applies where `ColorGrade::lut_space` says: on the display-encoded image after the tonemapper (the default, as before) or, as a log LUT, on scene light through the grade's shaper before it, log in and log out, so highlights above display white pass through it. `ColorGrade::working_space` lets contrast and saturation work in Rec. 2020; a colour that leaves Rec. 709 is drawn back to the gamut's edge along its own hue (`fit_rec709`). Not built: a display-referred HDR tone curve and a wide-gamut display transform, the display's range from the RHI, the UI composite on a PQ target (a game should use scRGB until then), `GradeCurves`, and a grade per view (POST-09). It has run on the software rasteriser only; no HDR display has shown it.

**Done (post volumes and camera overrides, POST-09, review).** Each view is drawn with its own stack: the base stack, then every post volume that reaches its camera, then the camera's own overrides, then the profile's rules (`blend_volumes`, `volume.rs`). A `PostVolume` is a sphere or a box of any rotation with a priority, a blend distance and `PostOverrides`; its weight is 1 inside and falls to 0 over the blend distance outside, and an `unbounded` volume covers the world. Volumes apply in rising priority, each at its weight over the result so far. `PostOverrides` holds options over what a look is made of (exposure compensation and a fixed exposure, bloom, the grade and its LUT, sharpening, depth of field, motion blur, vignette, chromatic aberration, grain); numbers blend, an effect that is off fades in from nothing, and what has no in-between (the tonemapper, a fixed exposure, one authored LUT for another) switches at half weight. `PostStack::enforce` runs last, so no volume or camera turns on what a game mode forbids. Volumes are a list given to `PostHandle::set_volumes`, and a camera's overrides to `set_view_overrides`; `view_stack` reads back what a view was drawn with. Each view owns its `PostParams`, its grading LUT and its authored LUT texture, so two cameras in one frame can be in different volumes; a view crossing a blend region bakes its LUT every frame with POST-08's compute pass, and a steady view bakes nothing. Only main and editor views blend volumes. Not built: volumes and overrides as ECS components, a spatial index over volumes, blending two authored LUTs, and freeing a view's state when the view goes.

**Done (dynamic resolution, POST-05, done).** `DynamicResolution` (`drs.rs`) picks the render scale of each frame from the GPU time of a finished one, while `r.post.drs` is on, within `r.post.drs_min_scale` and `r.post.drs_max_scale`, aiming for `r.post.drs_target_ms` (all live); `r.post.scale` is where it starts. A timing is judged against the scale its own frame was drawn at (the scale that frame would have needed is `s·√(T/t)`, cost following the pixel count), so the frames still in flight after a change are not counted again; falls are taken at once, rises a quarter of the way a measured frame; the scale is a multiple of 1/32, rounded down, and moves only by `r.post.drs_hysteresis` (0.02) or more. `FrameCostHint::HeavyAhead` drops it by at most 10% before a heavy frame, and a camera cut (`PostHandle::reset_history`, `FrameCostHint::CameraCut`) discards timings from before it. The controller reads no clock or device, so its tests run on a simulated GPU: a 40% spike is over budget for the three frames drawn before its timing lands (none when hinted), and ±3% timing noise moves nothing. The renderer stamps the start and end of every frame's submission while a feature asks (`RenderFeature::wants_gpu_frame_time`, `PrepareContext::gpu_frame`); one scale serves every main and editor view. The competitive profile's ranges hold it at 67% or more and 7.5 ms or less. `PostHandle::drs_report` has the data for the DRS tool and overlay, which are not built.

**Done (upscaler trait and FSR, POST-06, done).** `Upscaler` (`upscaler.rs`) is one interface for every upscaler: `caps` per device (scale range, temporal or spatial, whether it sharpens, added latency), `jitter_phases`, `register`, and `add_passes` with the same `UpscaleInputs` for all (render-size colour, depth, motion, reactive mask, post's exposure buffer, jitter, camera cut, sizes, sharpness). Post's TAAU is built in as `taau` and always available; `r.post.upscaler` (live) picks a plugin by name, and `auto` or a name that is not registered or cannot run on the device falls back to TAAU (`PostHandle::upscalers`, `active_upscaler`). A spatial plugin gets an image post's TAA has anti-aliased at the render size (TAA resolves there, `params.taa.w`); a temporal one would replace post's TAA. The scale and dynamic resolution's lowest scale stay inside the active upscaler's range, and post's own sharpening steps back for an upscaler that sharpens, which gets `r.post.sharpen`. The first plugin is FSR 1 (`FsrUpscaler`, `fsr`): EASU and RCAS ported to WGSL and Rust from AMD's `ffx_fsr1.h` (MIT; the notice is in `fsr.rs` and `engine/licence_texts/fidelityfx-fsr.txt`), with HDR mapped through FSR's reversible tonemapper at the view's exposure; 33% to 100% (POST-45). On lavapipe it matches its CPU reference within 1% plus a half-float step and beats bilinear against the full-resolution image (FLIP 0.140 against 0.209). The temporal FSR line (POST-19) and vendor SDK plugins, DLSS and XeSS, which need a person's licence decision (POST-20), are not built.

**Done (DRS without reallocation, POST-18, done).** Invariant 4: while DRS is on, post answers `RenderFeature::max_render_scale` with `r.post.drs_max_scale` (within the upscaler's caps), and the renderer allocates every render-size target at that scale (`View::alloc_size`, `View::render_desc`); the frame draws in the top-left rectangle of the render size (`GraphTextureDesc::viewport`, which render passes take as their viewport and scissor and which the pool, aliasing and history pairs ignore). The view block carries the allocation and last frame's render size (`u_view.alloc`, `u_view.prev_viewport`; 544 bytes, so every material module's hash changed), and every render-size history is read through last frame's rectangle: lighting's SSGI, SSR and denoiser, the HZB (built over the allocation, whose depth past the rectangle is the far plane), fog, clouds, and TAA before a spatial upscaler. The fog, cluster and cloud grids cover the allocation. Reads that took a render size from `textureDimensions` (post's histogram and depth-of-field and motion-blur depth reads, VFX collision and smoke, decals, forward and post-material depth, the visibility buffer's tiles) take it from `u_view.viewport`, and the bilinear upscale samples inside the rectangle. A sweep through every 1/32 step creates no texture or buffer after the first pass, in the renderer and in post with TAA, TAAU and FSR, and a frame at a scale is the same whether a sweep or a fixed scale reached it. With DRS off nothing changes: the allocation is the render size.

**Built (fog, cluster and cloud dispatches cover the render rectangle, POST-27, done).** The fog, light-cluster and cloud grids still cover the allocation (POST-18), but their dispatches now cover only what the frame's rectangle needs, so at scale 0.5 they do about a quarter of the allocation's work, and a step still allocates nothing. The fog's light and integrate passes fill `FroxelGrid::drawn`: the columns and rows over the rectangle and one more each, the neighbour the forward fog lookup's bilinear filter and the history's trilinear filter read at the rectangle's edge (`FogOutputs::dispatched`). Lighting's cluster pass builds `ClusterGrid::drawn`, the columns and rows the rectangle's pixels read, with every slice; `build_clusters` maps its invocations onto the larger grid's indices (`LightingStats::cluster_froxels`). The cloud march covers the texels over the rectangle, those `cs_clouds` already drew (`CloudOutputs::dispatched`). Froxels and texels past them keep what an earlier, larger frame wrote and nothing reads them; histories read through last frame's rectangle as before. With DRS off every one is the whole grid, as before. Tests on lavapipe: `at_half_scale_fog_clusters_and_clouds_dispatch_only_the_render_rectangle` (fog `[3, 3, 64]` of a 4 × 4 grid, clusters 4 × 4 of 8 × 8, clouds 8 × 8 of 16 × 16, and the built froxels hold the lights the CPU assigns for a native view of the rectangle) and `a_frame_is_the_same_reached_by_a_sweep_or_set` (fog and clouds at 75% and at 50%, after a sweep that drew larger frames just before, equal the frame at that scale from the start, texel for texel), with POST-18's sweep tests unchanged.

**Done (TAA history memory and the native lock setting, POST-17, done).** `ResourcePool::history_bytes` reports each history name's bytes, both halves of every view's pair, as the RHI sizes them, and `taa_history_bytes(output, lock)` gives one TAA view's pairs at an output size; the GPU test `taa_history_memory_matches_its_budget_and_the_lock_can_be_left_out` checks the pool against it. The Performance budgets rows for `post.taa`, `post.taa_depth` and `post.taa_lock` come from it: 132.7, 66.4 and 132.7 MB at a 4K output, 83 MB in all at 1080p (132.7, 33.2 and 66.4 MB, and 59 MB, since POST-22). `r.post.taa_lock_native` (live, on by default, off on the Low preset) leaves the lock out when the view renders at its output size: TAA then runs `fs_taa_nolock`, with two targets and the zero dummy for the previous lock, and no `post.taa_lock` pair is made. Under render scale the lock is always kept. A lock pair whose previous half is not valid (made this frame) binds the dummy instead of dropping the colour history. A history pair no pass asks for is freed after the pool's 8-frame grace (`ResourcePool::end_frame`), so turning the setting or TAA off on a running view frees its memory without a cut or resize (`a_live_taa_toggle_frees_its_history`). The three pairs at 4K exceed post's 240 MB memory limit; POST-22 holds that gap.

**Done (number settings clamp to the settings file, POST-21, done).** Every number `r.post.*` setting is clamped to the range `post-upscaling.settings.ron` declares, read from the file built into `euc_post` (`bounds`), not to bounds in code: `r.post.drs_target_ms` now starts at 4 ms and `drs_min_scale` and `drs_max_scale` at 0.5, as the file says. The competitive profile's rules check is unchanged.

**Done (post GPU memory at 4K measured, smaller TAA pairs, POST-22, done).** The GPU test `post_gpu_memory_at_4k` totals post's GPU memory at a 4K output: its history pairs, both halves (`ResourcePool::history_bytes`); its transients at their aliased peak, every graph slot that holds a `post.*` texture counted whole (`post.color` 66.4 MB, which shares its slot with `gbuffer.normal` at native, and the bloom chain 22.1 MB); and the textures and buffers post makes itself (the grading and look LUTs, the exposure state, uniforms, the dummy and the lens dirt, 0.35 MB), found by their `post.` labels with the RHI's new `Device::labelled_bytes`. Before: 420.6 MB with the lock, 287.9 MB with it off, 420.6 MB at a scale of 0.67. Two format changes, each leaving every TAA FLIP, flicker, ghost and thin-feature bound with the same measured numbers: the lock's motion is a Rg16Float pair and the lock rides in the colour history's alpha with the history length (`n + lock / 2`, so 16 times the alpha is the integer `16 n + 8 lock`, exact in Rgba16Float for every `n` up to `TAA_MAX_HISTORY`, 127, and every lock step of 1/8; `taa_history_alpha` and `taa_history_decode` are the CPU's copy, the shader decodes it for the resolve, and the history-length debug view decodes `n`); and the depth history holds the closest depth's linear view distance at R16Float (0 for the sky, held to 1e-4 m and 65504 m, past which disocclusion is not detected), not the device depth at R32Float. `TaaSettings::max_history` is used as a whole number from 1 to 127. After: 321.1 MB with the lock, 254.7 MB with it off, 321.1 MB at a scale of 0.67, still over the 240 MB hard limit; the case is a person's (POST-22).

**Done (TAA history in a compact colour format, POST-23, done).** The person's choice for POST-22: the TAA colour history `post.taa` is a Rg11b10Ufloat pair on a device that draws to it (the RHI's new `DeviceCaps::rg11b10_renderable`, from wgpu's `RG11B10UFLOAT_RENDERABLE` and Vulkan's format features), and Rgba16Float where it cannot or while the history-length debug view, which reads its alpha, is on (`taa_history_format`). The depth history and the packed history length and lock share one Rg16Float pair, `post.taa_aux` (red the view distance, green `n + lock / 2`), which replaces `post.taa_depth`; `post.taa_lock` keeps the lock's motion. Devices convert to the compact format by rounding to nearest or toward zero (lavapipe truncates, which pulled a flat wall 1% dark), so the shader rounds each channel to nearest itself, ties to even, with the step and its reciprocal exact powers of two built from bits, clamps to the format's largest finite value (65024, 64512 in blue) and sends NaN to 0, so it writes only values the format holds exactly (`COMPACT_ROUND_WGSL`, matched bit for bit by its CPU twin `taa_compact_round` in `the_compact_history_rounding_matches_its_cpu_twin`). A dither of half a step was tried and measured worse on the thin-feature tests. A capture keeps one copy a format, so a stage whose source changes format under dynamic resolution allocates nothing (`TextureData::to_f32` now decodes Rg11b10Ufloat and Rgb10a2Unorm). At a 4K output: pairs 199.1 MB, post's GPU memory 287.9 MB with the lock, 221.5 MB without and 287.9 MB at 0.67, within the 300 MB limit (240 MB before). The TAA output changes, measured on lavapipe (before, then after): native thin wires FLIP 0.0157 to 0.0186, flicker 0.00067 to 0.0013, luma spread 0.0021 to 0.0040; a moving wire 0.0070 to 0.0075 FLIP (no TAA 0.0073), 0.54% to 0.44% ghosted; a pan 0.0207 to 0.0228; TAAU thin wires 0.0142 to 0.0172 at 67% and 0.0270 to 0.0307 at 50%, flicker 0.0008 to 0.0016 and 0.0009 to 0.0025; pans 0.0269 to 0.0293 and 0.0350 to 0.0399; FSR unchanged. The native flicker and spread bounds, the TAAU-at-50% flicker bound and the moving wire's comparison with no TAA (now within 5% of it) moved; they were re-approved by delegated review (`reviews/p4m-pr906-review.md`) as the re-approval the person's choice asked for. The 300 MB limit holds only where the device draws to Rg11b10Ufloat; the Rgba16Float fallback stays at 321.1 MB (Risks and open questions).

**Done (TAA settles on alpha-cut, thin-chroma edges, POST-24, done).** On a still camera the edges of the masked card and its shadow did not settle: a pixel's largest variance over frames 8 to 11 was 1745 sRGB codes squared with the compact history and 1866 with Rgba16Float. Two causes in the resolve, both fixed. First, a nearer surface's jittered edge came and went from the 3x3 whose closest depth is the history depth, so the pixel beside it read as uncovered and dropped its history; now, where last frame's nearer depth is still in this frame's depth two render pixels out (`nearer_beside`), the history is kept and clipped. Second, `clip_aabb` scaled the whole history onto the centre of a box thin in chroma (grey on grey), so a few codes of hue (a compact history's rounding) pulled the luma too; the box now has a least chroma half-width of 1/16 of its luma (`CLIP_CHROMA_FLOOR`). After: 153 and 153, the jitter's own sawtooth on a history of at most 16 frames, asserted against 200 with both formats by `euc_client`'s masked-card test (`PostHandle::force_full_taa_history` runs the Rgba16Float history on a device that has the compact one), and a lavapipe seam rig (`taa_settles_a_seam_beside_a_jittered_edge`) goes from 1042 to 2.2, bound 3. Native thin-wire flicker returns to 0.00063 (0.0013 with the compact history before); every TAA bound holds. `masked_card.png` is unchanged (FLIP 0.0069 with the compact history); the Rgba16Float history had its own golden, `masked_card_rgba16f.png`, because the two formats round the flat ground a code apart: rounding noise of the compact history (6 and 5 mantissa bits; any lag under 0.1 code), FLIP 0.0142 between them. POST-26 made `masked_card.png` the one golden again. A person reviews the resolve change, the golden and the bounds.

**Done (a slowly moving solid edge does not trail, POST-25, done).** A lavapipe test slides a light box over a dark wall, 1 and then 2 render pixels a frame, at TAA 1 and TAAU 0.67, against a 4x supersampled reference of each pose. The band revealed this frame is within 0.175 and 0.269 of the box's contrast (bounds 0.23 and 0.35), and the wall revealed one or two frames before is within 0.013 and 0.010 (bound 0.02): the history `nearer_beside` keeps beside a nearer edge does not trail. A person approves the bounds.

**Done (one masked-card golden for both history formats, POST-26, done).** `masked_card.png`, re-blessed from the compact history, is the only golden. The compact run is held to 0.01 (FLIP 0); the Rgba16Float run, whose flat ground differs from it by the compact history's rounding noise (6 and 5 mantissa bits; any lag under 0.1 code), to `MASKED_CARD_FULL_HISTORY_FLIP`, 0.019 (measured 0.0142). Each run asserts the history format it used, so a forced full history that fell back to the compact one fails. `masked_card_rgba16f.png` is deleted. Ruling: `reviews/post26-golden-ruling.md`.

**Done (over-range and non-finite HDR, POST-30, done).** The rule: every colour post reads (the lit HDR, the TAA history and current colour, bloom's sources and mips, the composite, the proxy and the grade's input, depth of field, motion blur and the lens effects) goes through `HDR_FINITE_WGSL`'s `hdr_finite` first: NaN becomes 0, and an infinity or any value past the largest finite half float becomes 65504 with its sign, tested from the float's bits so a compiler that assumes finite floats cannot drop it. `euc_post::hdr_finite` is its CPU twin and a GPU test runs both at the boundary inputs. So a value past a half float's range draws as 65504 does on every device and history format, whether the device stored it as +Inf (SwiftShader) or as 65504 (lavapipe). On the 3D web smoke the over-range value was made inside post, not by lighting: the sunlit red face is about 26 176 in `scene.hdr`, but `post.bloom.0` (Rgba16Float, filled by additively blending the up passes) saturates past 65504, which SwiftShader stores as +Inf, and the composite drew that red teal. The rule covers it because every read of a bloom level goes through `hdr_finite`, but a bloom level can still hold +Inf on a device that stores overflow as +Inf; keeping the bloom chain within half range is POST-31. The sphere highlight's blue was NaN in `scene.hdr` itself, from the lighting resolve's filters. Upstream, the lighting resolve stores only what a half float holds (lighting-gi.md). `DeviceDesc::rg11b10_renderable` (RHI) makes a test device without `rg11b10ufloat-renderable`, so `bright_and_non_finite_hdr_keeps_its_hue_through_post` runs the default stack on both history formats under the web profile.

**Still to do.** Temporal FSR and vendor upscaler plugins (POST-19, POST-20), the ML upscaler and frame generation. Tile-classified depth of field with sprite bokeh, sprite lens flares, rain on the lens and underwater distortion. A display-referred HDR tone curve and a wide-gamut display transform, and the UI on an HDR10 target. A Harding-type analyser run of the flash limiter on a calibrated display (VER-23; the owner accepted its limits as written on 2026-12-08, POST-02) and the colour-vision follow-up: a test with people who have each kind of colour vision (POST-29; its stimuli, same/different pairs, seeded trial orders and a blank record are POST-33, at review: `euc_post::study` and the `colour_vision_study` example, on the CPU through `ColorFilter::apply`); the [accessibility review packet](reviews/post-accessibility.md) has the numbers, test clips, questions and the reviewer's record. Sharpening steps back for an upscaler plugin that sharpens (POST-06), but there is no per-upscaler strength. Of the `post.*` agent surface, `PostSurface` has `post_get_stack` (a profile's stack), `post_pass_timings` (GPU milliseconds per pass and the exposure reached, for a built-in scene on this machine's adapter) and `post_capture` (one stage of that scene as a PNG); `post.set_stack`, the upscaler, DRS, latency, golden and profile tools and the DRS and latency overlays are still to do. Where the adapter writes timestamps inside encoders the tonemap pass is always timed (`pass_timings_are_reported_where_supported`). On lavapipe a 64 by 64 view takes about 0.2 ms for the histogram, 0.7 ms for TAA, 1.4 ms for the bloom chain and 0.25 ms for the tonemap; these are not budgets.

**Forced render scale (KERN-29, done).** `PostHandle::force_render_scale(Some(s))` draws main and editor views at `s` over `r.post.scale` and dynamic resolution until cleared (DRS stops steering while it is set), and `PostHandle::render_scale()` reports the scale the next frame draws at. The game client forces 1 on offscreen clients so screenshots are full resolution.

**Gone views (REND-46, done).** The post feature's `forget_view` frees a gone view's buffers, LUTs, material blocks, stage captures and `view_stack` once the renderer has not drawn it for `VIEW_KEEP_FRAMES` (8) frames, and calls the new `Upscaler::forget_view`, through which FSR frees its parameters buffer. A camera's own overrides are kept, since the game set them. Test: `tests/gpu.rs`, two views then one with FSR on, three times, back to the one-view counts.

**Done (bloom within half-float range, POST-31, done).** The bloom chain holds an eighth of the bloom (`BLOOM_CHAIN_SCALE`), its first level clamped to 8000, and a view builds at most 8 levels (`BLOOM_MAX_LEVELS`), so the additive up passes cannot pass 64 000 and no level holds a value past the largest finite half float on any device. The composite and the lens multiply back. A capture or readback of a `post.bloom.<i>` texture (an aux copy, a frame capture's resources) therefore holds an eighth of the bloom: multiply by 8 to read it in the scene's units. One look golden moved, `euc_client`'s `masked_card.png`: the old golden captured `post.bloom.0` saturated past 65504. Otherwise native goldens did not move.

**Done (TAAU at 33% and the upscalers compared, POST-34, done).** Tests only, no shader, setting or default changed. On lavapipe against the 16x supersampled reference (mean FLIP; TAAU, FSR 1, bilinear): thin wires 0.0159 / 0.0178 / 0.0375 at 67%, 0.0246 / 0.0336 / 0.0552 at 50% and TAAU 0.0434 against bilinear 0.0876 at 33%; pan 0.0289 / 0.0298 / 0.0396, 0.0332 / 0.0404 / 0.0540, and 0.0422 against 0.0781 at 33%. Every moving-wire ghost share is under 1%; at 33% TAAU matches bilinear on the moving wire (0.0087 against 0.0085), the thin-feature limit, and FSR 1 at 50% is worse than bilinear there (0.0129 against 0.0084). FSR asked for 33% drew at its 50% floor until POST-45. Tests: `taau_quality_at_33_percent`, `upscalers_compared_on_the_quality_scenes`; the bounds are these measurements plus about 30%, for a real GPU to confirm (VER-23).

**Built (plain enlarging and fewer colours, POST-35, review).** For a deliberate low-resolution look, `r.post.upscaler` takes two more built-in values. `nearest` repeats each render pixel as a block (`fs_upscale_nearest`, an unfiltered read) and `bilinear` blends between render pixels (the pass post already used without TAA). With either, and at any scale, main and editor views run no TAA, no camera jitter and no sharpening, so a frame is exactly what the scene drew; edges are as jagged as the render size makes them. They are post's own names, listed by `PostHandle::upscalers` with `PLAIN_CAPS`, whose lower scale limit (0.05) lets `force_render_scale` hold a small fixed picture height at any window size; a whole-number division (0.5, 0.3333, 0.25) gives even blocks. Camera effects and bloom still run at the output size, over the enlarged picture. `PostStack::color_limit` (`ColorLimit { levels, dither }`; `r.post.color_levels`, 0 to 64, 0 by default, off under 2; `r.post.color_dither`, 0.5) holds each channel to evenly spaced shades of the sRGB signal with a 4 by 4 ordered dither, last in the tonemap pass before the output encoding and before the UI, which keeps every colour; the pattern follows render pixels under `nearest` and output pixels otherwise, and black and white never change. With the defaults no pass, pixel or allocation changes. Tests: `plain_upscalers_only_enlarge` (every 2 by 2 block one colour, equal to its render pixel), `plain_upscalers_draw_an_edge_the_same_every_frame`, `the_colour_limit_matches_its_cpu_reference`, `the_colour_limit_keeps_black_white_and_the_mean`, `the_plain_upscalers_are_built_in`. Limits: the colour pattern under dynamic resolution shifts as the scale moves, so a game with this look fixes its scale.

**Review (a light bloom, POST-36, review).** `r.post.bloom_light` (on at Phone) starts the bloom chain at a quarter of the output on each axis, a level shorter, and composites it with four bilinear samples a pixel instead of nine, after one small blur that keeps a tiny light's glow round. The Decision Maker approved its look.

**Built (a look the settings cannot undo, POST-37, review).** `PostHandle::force_upscaler(Option<&str>)` and `PostHandle::force_color_limit(Option<ColorLimit>)` win over the stack's upscaler and colour limit until cleared, as `force_render_scale` does over the scale. A client applies the player's settings after the game starts, which put back what a game had set through `PostHandle::update`. `PostHandle::stack` still gives the player's choice; `PostHandle::view_stack` gives what was drawn. With nothing forced nothing changes. Test: `a_forced_look_outlives_the_players_settings`.

**Built (no trail of dots behind a moving shadow, POST-38, review).** The thin-feature lock was set by any pixel that stood out from its neighbours, so the ragged edge of a moving shadow set it too. A lock ends when the surface's motion changes, and the ground under a shadow does not move, so each dot stayed for up to eight frames and the shadow left a trail of them. A lock is now set only where the surface itself stands out: from both neighbours on an axis in depth (a wire), or in base colour or emitted light (a painted or glowing line). TAA reads `gbuffer.albedo` and `gbuffer.emissive` for that, only where it keeps a lock; a view without them locks as before. Beside a walking shoe's shadow, what stands out by more than 6 sRGB codes falls from 462 and 369 to 158 and 157 at full scale, and from 692 and 674 to 309 and 334 at 0.67. With no lock at all it is 158 and 160 at full scale, so what is left is not the lock's. The test leaves out the feet, whose own thin parts can still set a lock, and its ground is plain: ground whose base colour varies by over 10% from pixel to pixel can still lock under a moving shadow. The sky locks as before, as no shadow falls on its stars. Thin wires, and lines painted on a wall, score what they did to four digits. Tests: `euc_client`'s `a_moving_shadow_leaves_no_trail_of_dots`, `taa_keeps_thin_painted_lines`.

**Built (no dots along edges, POST-39, review).** Under render scale the TAAU history is the weighted mean of every sample, and the sample filter is a little wider (falloff 1.5). Native resolution is unchanged.

**Built (a cap on the final picture, POST-40, review).** `r.post.max_output_height` holds the picture's short side. A native window enlarges it with one pass, a page leaves that to the browser, and the client's size, UI scale and cursor follow.

**Built (far less of a trail behind a moving thing, POST-41, review).** Under render scale the TAAU keeps each pixel's own motion beside the locks and drops the history of ground that a moving thing has just uncovered. Native resolution is unchanged.

**Built (the finished picture for a game's feature, POST-42, review).** While a feature declares that it reads `POST_GRADED`, post writes the finished picture there and the feature writes the output. `POST_LIGHT` is the light before the last step, under one name whatever the settings are.

**Built (the GPU's pace, one thing's history and a lower FSR floor, POST-43 to 45, review).** `PostHandle::gpu_pace` times the frame and a pass of fixed work without waiting, for automatic quality. `PostHandle::drop_history` drops TAA's history in a ball, for a thing swapped for another in its place. FSR 1 draws down to 33% of the output, where it scores a little worse than at 50%, and better than bilinear except on a moving thin wire.

**Built (fewer single dots, POST-47, and steady marks, POST-48, review).** Under render scale a young pixel is held near its surroundings, so a lone bright sample no longer stands out. `POST_MARKS` holds the share of each pixel that the three user flags cover, at the picture's size and steady under TAA, while a feature reads it.

## Purpose and scope

`euc_post` turns the lit, jittered, internal-resolution HDR scene into the final display image:
temporal anti-aliasing and upscaling, optional frame generation, camera effects (exposure, bloom,
depth of field, motion blur, lens effects), colour grading, tonemapping and HDR/SDR output. It also
owns the **dynamic resolution controller** that keeps the GPU frame inside budget, which makes it
one of the two levers (with scalability tiers) that hold 120 fps in competitive mode.

Responsiveness is a first-class constraint: every feature declares its latency cost, and the
competitive profile forbids anything that adds a frame of latency (frame generation is off by
default there; see POST-D3).

**In scope**

- Temporal anti-aliasing (TAA) and temporal upscaling (TAAU) in-house; plugin upscalers (FSR, DLSS, XeSS) behind `Upscaler`; own ML upscaler (`euc_post_ml`).
- Frame generation integration (vendor plugins and in-house interpolation) with latency accounting and Reflex/Anti-Lag interplay via RHI present hooks.
- Sub-pixel jitter sequence ownership (Halton 2,3) and its hand-off to the renderer.
- Dynamic resolution scaling (DRS) controller tied to GPU timing and frame budget.
- Exposure (histogram auto-exposure with physical camera mode), bloom (energy-conserving, convolution option), depth of field (physically based, gather/scatter hybrid), motion blur (per-object, McGuire-style tile max), lens flare, vignette, chromatic aberration, film grain, lens dirt, rain-on-lens and underwater screen effects.
- Colour grading via 3D LUTs (33³/65³) and parametric grading (ACES-style workflow), tonemapping (configurable curve; default AgX-class), HDR10/scRGB output with display mapping and calibration UI data.
- Post stack composition per view (`PostStack`), per-camera overrides, blending volumes (post volumes in the world).
- Sharpening (contrast-adaptive), and accessibility filters (colour-blind simulation/correction, reduced motion, flash reduction).

**Out of scope (owned elsewhere)**

- Motion vectors, depth, and render-graph scheduling: [renderer](renderer.md) (we specify requirements).
- Lighting quantities and physical units: [lighting-gi](lighting-gi.md).
- UI rendering: [ui-runtime](../gameplay/ui-runtime.md) composites after our tonemap (or in HDR with paper-white scaling we provide).
- Present modes and latency markers: [rhi](rhi.md) (`PresentMode`, `Swapchain`) and [runtime-kernel](../core/runtime-kernel.md) (frame pacing, latency markers).
- Cinematic camera authoring: [narrative-cinematics](../gameplay/narrative-cinematics.md). It has no DOF or grade tracks; camera entities carry `PhysicalCamera` and `PostStack` overrides that any owner can set.
- The HDR calibration page and saved calibration: [player-settings](../gameplay/player-settings.md). Post supplies the calibration data and applies the result.
- The ONNX runtime wrapper: `euc_inference` ([behavior](../game-ai/behavior.md)). `euc_post_ml` does not wrap `ort` itself.

## What to build

1. **Jitter and history contract**: Halton(2,3) sequence (8 or 16 phases scaled by upscale ratio), published per view in `FrameContext`; history reset on camera cut, resolution change and teleport.
2. **TAA/TAAU** (in-house): reprojection with motion vectors, variance clipping in YCoCg (Salvi 2016), Catmull-Rom history sampling, reactive/transparency masks, disocclusion detection; upscales from 33–100% internal resolution (Ultra Performance is 33%).
3. **`Upscaler` trait and plugins**: FSR (open source), DLSS and XeSS (vendor SDK plugins, optional), and our TAAU, all behind one trait with identical inputs (colour, depth, motion, exposure, reactive mask, jitter).
4. **In-house ML upscaler** (`euc_post_ml`): a small convolutional network (≈ 1–2 GFLOP at 4K output) run through `euc_inference`, trained outside the engine on our own path-traced and supersampled captures; v2 target. It ships only when a person approves the feature, and it is off in deterministic and competitive modes (README D13).
5. **Frame generation**: plugin interface for vendor frame generation and an in-house interpolator (v3); requires UI-less scene buffer, HUD composited on generated frames, and latency accounting.
6. **Dynamic resolution controller**: PID controller on GPU frame time from `GpuTimestamp`, outputting the internal resolution scale per view within `[min, max]` bounds; reacts within 2 frames; upscaler-aware.
7. **Exposure**: luminance histogram (256 bins, log2 range −10..+20 EV) compute pass, auto exposure with speed-up/down rates, metering modes, physical camera mode (ISO, shutter, aperture) shared with DOF and motion blur.
8. **Bloom**: dual-filter downsample/upsample chain (Jimenez 2014 COD:AW style) with energy-conserving weights; optional FFT convolution bloom for cinematics.
9. **Depth of field**: circle-of-confusion from physical camera, tile-based gather with scatter for bright bokeh (cinematic tier); cheap Gaussian on Low; disabled in competitive by default.
10. **Motion blur**: per-pixel velocity, tile max / neighbour max (McGuire 2012), camera and object blur separable, shutter angle from camera; disabled in competitive by default.
11. **Lens and screen effects**: flare (sprite + screen-space ghosts), vignette, chromatic aberration, grain (with temporal noise), lens dirt, rain-on-lens and underwater distortion (inputs from [environment](environment.md)).
12. **Colour pipeline**: scene-linear working space (ACEScg-like primaries option), grading in log space, 3D LUT bake of the full grade chain per `ColorGrade` blend state, tonemapper, output transform per display.
13. **HDR output**: HDR10 PQ and scRGB; display metadata (peak, paper white) from platform; calibration data for the in-game calibration page (the page is player-settings'; ui-runtime draws it); SDR fallback with same grade.
14. **Post volumes**: `PostVolume` components (box/sphere, priority, blend distance) blending `PostStack` overrides; per-camera overrides as components on the camera entity.
15. **Sharpening**: contrast-adaptive sharpening after upscaling, strength per upscaler.
16. **Accessibility**: colour-blind correction filters (protan/deutan/tritan, daltonisation), reduced-motion profile (disables blur, shake-related effects), photosensitivity flash limiter (a limit on how fast the metered brightness may rise per unit of time, and at most three flashes a second; it has not been reviewed against the Harding test, see the [review packet](reviews/post-accessibility.md)).
17. **Competitive profile**: fixed set of allowed settings (no DOF, no motion blur, no frame generation, no ML upscaler, limited grain/vignette, fixed exposure range) enforced on competitive servers' rule sets.
18. **Debug views and capture**: per-pass toggles, history visualisation, DRS graph, latency breakdown overlay.
19. **Agent surface**: get/set stack, capture before/after each pass, DRS stats, latency report, goldens.

## How it works

### Pass order

```mermaid
flowchart LR
    LIT[Lit HDR + translucency<br/>internal res, jittered] --> EXP[Exposure histogram]
    LIT --> UPS[Upscaler: TAAU / FSR / DLSS / XeSS / ML<br/>to output res]
    EXP --> UPS
    UPS --> DOF[DOF]
    DOF --> MB[Motion blur]
    MB --> BLOOM[Bloom]
    BLOOM --> LENS[Lens + screen effects]
    LENS --> GRADE[Grade LUT + tonemap + output transform]
    GRADE --> SHARP[Sharpen]
    SHARP --> UI[UI composite<br/>ui-runtime]
    UI --> FG{Frame generation?}
    FG -->|off| PRESENT[Present]
    FG -->|on| INTERP[Interpolate N-1..N<br/>HUD re-composited] --> PRESENT
    GPU[GpuTimestamp] --> DRS[DRS controller] -->|scale for frame N+1| LIT
```

- **Upscale early**: DOF, motion blur and bloom run at output resolution on stable, anti-aliased
  colour, which avoids shimmering in effects. Exposure is computed from the pre-upscale image and
  passed to the upscaler (required by FSR/DLSS for stable reactive behaviour).
- **Render graph**: every pass is a `RenderFeature` pass; output-resolution passes use transient
  aliased textures. Total post memory at 4K ≈ 180 MB (history 2 × RGBA16F + intermediates).

### TAAU details

1. Reproject history with motion vectors (closest-depth velocity in 3 × 3 to keep edges).
2. Neighbourhood clamp: compute mean/variance in YCoCg over the 3 × 3 internal-res neighbourhood;
   clip history to the AABB (variance clipping, γ = 1.0 default, 1.25 with stable camera).
3. Weight current sample by its sub-pixel distance to the output pixel centre (Lanczos-2 kernel)
   and by reactive mask (particles, animated textures, water get higher current weight).
4. Disocclusion (depth/velocity mismatch) resets per-pixel history; history length is stored for
   the sharpener and for agents' debug views.
5. Anti-flicker: luminance-weighted blend (Karis 2014) to suppress fireflies.
6. Thin-feature locks with motion-divergence release: a pixel where a thin feature was seen keeps
   its history unclipped (a lock), and the lock records the motion it was set with and ends when
   the pixel's motion diverges from it by more than 0.5 output px, so a moving thin object leaves
   no trail (`reviews/post03-taau-quality.md`; POST-03). Only a feature of the surface sets one (its
   depth, base colour or emitted light), not one of the light on it (POST-38).

### Dynamic resolution

```text
error      = target_gpu_ms - measured_gpu_ms(frame N-2)   // timestamp latency is 2 frames
scale(N+1) = clamp(scale(N) + Kp*error + Ki*Σerror + Kd*Δerror, min_scale, max_scale)
quantise to 1/32 steps; hysteresis 2% to avoid oscillation
```

- Targets: 90% of GPU budget (15 ms of 16.6 single-player, 7.5 ms of 8.3 competitive).
- **Predictive boost**: [renderer](renderer.md) can pass a "heavy frame ahead" hint (e.g. large
  explosion `SpawnVfx`, camera cut to dense city); controller pre-drops scale by up to 10%.
- Bounds: single-player 50–100% per axis, competitive 67–100% (keeps target readability). The
  render targets are allocated at max size; scale changes only viewport, no reallocation.

### Exposure and colour

- Scene radiance arrives in physical units (cd/m²). Exposure maps EV100 to a middle-grey target;
  in physical camera mode EV100 = log2(N²/t × 100/S).
- Grading chain (white balance → lift/gamma/gain → saturation → curves → LUT) is baked into a
  single 33³ (65³ cinematic) RGBA16F 3D LUT in log space when parameters change, blended across
  post volumes by baking a new LUT (≤ 0.05 ms, at most once per frame).
- Tonemapper: default AgX-class curve with configurable shoulder; HDR output uses the same grade
  then a display-referred tone curve to the display's peak (from `HdrOutput`).

### Latency accounting and frame generation

Post is on the critical path from render to present. Rules:

- Post work for frame N must finish in the same GPU frame; no post pass reads a future frame.
- Frame generation (interpolation) inherently delays the real frame by about half a frame plus the
  interpolation cost. When enabled we report `added_latency_ms` to the kernel's latency markers so
  the latency overlay and telemetry stay truthful, and we require the RHI low-latency mode
  (Reflex-class) to be active.
- **Competitive profile**: frame generation forbidden, one frame in flight (README §8.1), DOF and
  motion blur off, sharpening allowed. Server match rules (from gameplay mode config) push this
  profile to clients and validate it in client integrity reports. [Player settings](../gameplay/player-settings.md)
  shows the locked rows and refuses the write. It does not own the profile.

### Threading

CPU work: building pass descriptions and DRS controller (≤ 0.15 ms render thread). The LUT bake and
histogram readback are GPU-side; histogram readback for auto-exposure is 2 frames delayed and
non-blocking (`Fence` polling).

## Public API sketch

```rust
// ---------- Post stack ----------
/// Per-view post configuration. Blended from defaults, post volumes and camera overrides.
#[derive(Component, Resource, Reflect, Clone)]
pub struct PostStack {
    pub profile: PostProfile,              // SinglePlayer, Competitive, Cinematic, Editor
    pub exposure: ExposureSettings,
    pub bloom: BloomSettings,
    pub dof: Option<DofSettings>,
    pub motion_blur: Option<MotionBlurSettings>,
    pub lens: LensSettings,
    pub grade: ColorGrade,
    pub sharpen: f32,
    pub accessibility: AccessibilityPost,
}

pub enum PostProfile { SinglePlayer, Competitive, Cinematic, Editor }

#[derive(Reflect, Clone)]
pub struct ExposureSettings {
    pub mode: ExposureMode,                // Auto { min_ev100, max_ev100, speed_up, speed_down }, Manual { ev100 }, PhysicalCamera
    pub compensation_ev: f32,
    pub metering: Metering,                // Average, CenterWeighted, Spot
}

#[derive(Reflect, Clone)]
pub struct PhysicalCamera { pub iso: f32, pub shutter_s: f32, pub aperture_f: f32, pub focal_length_mm: f32, pub sensor_mm: Vec2 }

/// Colour grading parameters; baked to a 3D LUT on change.
#[derive(Reflect, Clone)]
pub struct ColorGrade {
    pub white_balance_k: f32,
    pub tint: f32,
    pub lift: Vec4, pub gamma: Vec4, pub gain: Vec4,
    pub saturation: f32, pub contrast: f32,
    pub curves: Option<AssetRef<GradeCurves>>,
    pub lut: Option<AssetRef<ColorLut>>,   // authored LUT applied in log space
    pub lut_weight: f32,
    pub tonemapper: Tonemapper,            // AgxLike, AcesFitted, Neutral, Custom(AssetRef<..>)
}

/// Blend volume placed in the world.
#[derive(Component, Reflect, Clone)]
pub struct PostVolume { pub shape: VolumeShape, pub priority: i16, pub blend_distance_m: f32, pub overrides: PostOverrides, pub unbounded: bool }

// ---------- Upscaling ----------
pub struct UpscaleInputs {
    pub color: RgTexture,                  // internal res, HDR, jittered
    pub depth: RgTexture,
    pub motion: RgTexture,                 // pixels, internal res
    pub reactive_mask: Option<RgTexture>,
    pub transparency_mask: Option<RgTexture>,
    pub exposure: RgBuffer,                // 1x1 exposure value
    pub jitter_px: Vec2,
    pub camera_cut: bool,
    pub frame_dt_s: f32,
}

pub struct UpscaleCaps { pub min_scale: f32, pub max_scale: f32, pub needs_exposure: bool, pub added_latency_ms: f32, pub vendor: Option<GpuVendor> }

/// Implemented by TAAU, FSR, DLSS, XeSS and the in-house ML upscaler.
pub trait Upscaler: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    fn caps(&self, device: &Device) -> Option<UpscaleCaps>; // None = unsupported on this device
    fn jitter_phases(&self, scale: f32) -> u32;
    fn add_passes(&self, graph: &mut RenderGraph, inputs: UpscaleInputs, output_size: UVec2) -> RgTexture;
    fn reset_history(&mut self);
}

pub struct UpscalerRegistry { /* name -> Box<dyn Upscaler> */ }
impl UpscalerRegistry {
    pub fn register(&mut self, upscaler: Box<dyn Upscaler>);
    pub fn select(&self, preferred: &[&str], device: &Device) -> &dyn Upscaler;
}

// ---------- Frame generation ----------
pub trait FrameGenerator: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    fn added_latency_ms(&self) -> f32;
    fn add_passes(&self, graph: &mut RenderGraph, scene_no_ui: RgTexture, ui: RgTexture, motion: RgTexture, depth: RgTexture) -> GeneratedFrames;
}

// ---------- Dynamic resolution ----------
#[derive(Resource, Reflect, Clone)]
pub struct DynamicResolution {
    pub enabled: bool,
    pub target_gpu_ms: f32,
    pub min_scale: f32, pub max_scale: f32,
    pub gains: PidGains,
    pub hysteresis: f32,
}

impl DynamicResolution {
    /// Called once per frame by the post feature with the latest resolved GPU timing.
    pub fn update(&mut self, measured_gpu_ms: f32, hint: FrameCostHint) -> f32;
    pub fn current_scale(&self) -> f32;
}

pub enum FrameCostHint { None, HeavyAhead { expected_extra_ms: f32 }, CameraCut }

// ---------- HDR output ----------
#[derive(Resource, Reflect, Clone)]
pub struct HdrOutput {
    pub mode: OutputMode,                  // Sdr, Hdr10Pq, ScRgb
    pub peak_nits: f32,
    pub paper_white_nits: f32,             // UI brightness in HDR
    pub min_nits: f32,
    pub display_primaries: ColorPrimaries,
}

// ---------- Plugin ----------
pub struct PostPlugin;
impl EnginePlugin for PostPlugin { /* registers PostStack, volumes, cvars, RenderFeature, built-in upscalers, agent surface */ }

pub struct PostFeature;
impl RenderFeature for PostFeature { /* ... */ }

#[derive(thiserror::Error, Debug)]
pub enum PostError {
    #[error("upscaler {0} unavailable on this device")]
    UpscalerUnavailable(&'static str),
    #[error("setting {setting} not allowed in profile {profile:?}")]
    ProfileViolation { setting: &'static str, profile: PostProfile },
    #[error("invalid LUT asset {0:?}")]
    InvalidLut(AssetId),
}
```

## Data formats and schemas

- **`ColorLut`** asset: imported from `.cube` (Adobe/Resolve) 17³–65³, cooked to RGBA16F 3D texture with the input log encoding recorded.
- **`GradeCurves`** asset: master + RGB + hue-vs-sat curves as monotone cubic splines.
- **ML upscaler weights**: `.mweights` (header `{magic "MWTS", version, arch_hash, precision fp16|int8}` + tensor blobs), provenance recorded in [asset-database](../assets/asset-database.md) including training-data licence.
- **Competitive profile rules**: RON `PostProfileRules { forbid: [..], ranges: {setting: (min,max)} }` shipped with game modes; hashed into client integrity reports.
- **CVars** (prefix `r.post.`): `r.post.upscaler` (`auto`), `r.post.scale` (0.67), `r.post.color_levels` (0, off), `r.post.color_dither` (0.5), `r.post.drs` (bool), `r.post.drs_target_ms`, `r.post.framegen` (bool, false), `r.post.taa_gamma` (1.0), `r.post.bloom`, `r.post.dof`, `r.post.mblur`, `r.post.sharpen` (0.2), `r.post.hdr_mode`, `r.post.paper_white` (200), `r.post.flash_limiter` (true).

## Integration points

| Module | Post consumes | Post provides |
|---|---|---|
| [renderer](renderer.md) | `RenderGraph`, `PassBuilder`, `RenderFeature`, `View`, `FrameContext` (motion vectors, depth, camera cut), reactive masks from translucency | Jitter sequence and internal resolution scale per view; `PostFeature` |
| [rhi](rhi.md) | `GpuTimestamp`, `Swapchain`, `PresentMode` (low-latency), `Device` caps, `Fence` | — |
| [lighting-gi](lighting-gi.md) | `lit_hdr`, optional `diffuse_indirect`/`specular` guide buffers for ML upscaler | Exposure value buffer as a named render-graph resource (no crate edge back) |
| [environment](environment.md) | `Underwater`, rain-on-lens intensity | — |
| [materials-shaders](materials-shaders.md) | `MaterialDomain::PostProcess`, shader toolchain | — |
| [vfx](vfx.md) | Reactive mask contributions (particles write to it); heavy-frame hints on large spawns | — |
| [ui-runtime](../gameplay/ui-runtime.md) | UI texture/layer for composite (and for frame-generation HUD path) | `HdrOutput` paper white, final composite pass hook |
| [runtime-kernel](../core/runtime-kernel.md) | Latency markers, frame pacing | `added_latency_ms` for frame generation/upscalers |
| [behavior](../game-ai/behavior.md) | `euc_inference` (planned): model load and run for `euc_post_ml` | — |
| [player-settings](../gameplay/player-settings.md) | — (no crate edge; settings writes our `r.post.*` cvars) | Calibration data for its HDR calibration page; latency figure; competitive profile id |
| [gameplay-framework](../gameplay/gameplay-framework.md) | Game-mode post profile (`Competitive`) | `PostError::ProfileViolation` |
| [anti-cheat](../networking/anti-cheat.md) | — | Hash of active post profile and settings for integrity reports |
| [diagnostics](../core/diagnostics.md) | `Metrics`, `BudgetMonitor` | DRS scale, per-pass timings, history-reset counts |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `post.*` commands |

**Interface requests**

- To [renderer](renderer.md): `FrameContext` must include per-view jitter set by `euc_post` before the frame is recorded, motion vectors in internal-res pixels including camera motion, and a reactive mask target that translucent features can write.
- To [rhi](rhi.md): `Swapchain` must expose the display's HDR capabilities (peak/min nits, primaries) and allow present-mode switching without device recreation.
- To [runtime-kernel](../core/runtime-kernel.md): latency markers need a slot for "post-render added latency" reported by frame generation.
- To [behavior](../game-ai/behavior.md) (`euc_inference`): a GPU backend that runs on RHI buffers inside a render-graph pass, so the upscaler has a console path, and a per-feature enable that a person sets.

## Performance budgets

Console-baseline reference. Post's GPU share is ≤ 2.0 ms single-player (4K output) and ≤ 0.8 ms
competitive (1440p or 4K output from 1080p internal, minimal effects).

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Total post GPU, single-player High, 4K output | ≤ 1.8 ms | 2.2 ms | per-pass `GpuTimestamp`, `bench_post_city` |
| Total post GPU, competitive profile | ≤ 0.6 ms | 0.8 ms | `bench_post_competitive` |
| TAAU 1440p → 4K | ≤ 0.6 ms | 0.9 ms | per-pass timer |
| In-house ML upscaler 1080p → 4K (v2) | ≤ 1.0 ms | 1.4 ms | per-pass timer |
| Bloom (4K) | ≤ 0.25 ms | 0.4 ms | per-pass timer |
| DOF cinematic (4K) | ≤ 0.8 ms | 1.2 ms | per-pass timer (cinematic profile only) |
| Grade + tonemap + output | ≤ 0.15 ms | 0.25 ms | per-pass timer |
| CPU render-thread cost | ≤ 0.15 ms | 0.3 ms | `euc.post.*` spans |
| DRS: frames over GPU budget during `bench_scene_spike` | ≤ 2 consecutive | 4 | `test_drs_spike` |
| DRS: steady-state oscillation | ≤ 2% scale amplitude | 4% | `test_drs_steady` |
| Added latency, competitive profile | 0 ms beyond render | 0 | latency markers (input-to-photon tests) |
| Added latency, frame generation on (single-player) | ≤ 0.5 frame + 1 ms | 1 frame | latency markers |
| Post GPU memory at 4K | ≤ 180 MB | 300 MB where the device draws to Rg11b10Ufloat (240 MB before POST-23); 321.1 MB on the Rgba16Float fallback (WebGL2), a known exception, see Risks and open questions | RHI memory tags; `euc_post` `tests/gpu.rs` `post_gpu_memory_at_4k` (POST-23) |
| TAA colour history `post.taa`, a Rg11b10Ufloat pair (Rgba16Float, 133 MB, where the device cannot draw to it), 4K output | ≤ 67 MB | 67 MB | pool history sizes, `euc_post` `tests/gpu.rs` (POST-17, POST-23) |
| TAA aux history `post.taa_aux`, a Rg16Float pair (view distance; the packed history length and lock), 4K output | ≤ 67 MB | 67 MB | pool history sizes, `euc_post` `tests/gpu.rs` (POST-17, POST-22, POST-23) |
| TAA thin-feature lock `post.taa_lock`, a Rg16Float pair (the lock's motion; the lock is in `post.taa_aux`), 4K output | ≤ 67 MB, 0 at native with `r.post.taa_lock_native` off | 67 MB | pool history sizes, `euc_post` `tests/gpu.rs` (POST-17, POST-22) |
| TAA history, all three pairs, 1080p output | ≤ 50 MB | 50 MB | pool history sizes, `euc_post` `tests/gpu.rs` (POST-17, POST-22, POST-23) |

The four TAA rows record measured allocations held to POST-22, not budgets that fit inside the
"Post GPU memory at 4K" row: each row's target and limit is its pair's exact size, so it passes
by construction. POST-22 moved the lock's motion to Rg16Float (the lock itself into the colour
history's alpha) and the depth history to R16Float view distances: at a 4K output the pairs
came from 332 MB to 232 MB (166 MB with the lock left out at native resolution). All of post's
GPU memory at a 4K output, measured by `tests/gpu.rs` `post_gpu_memory_at_4k` (the pairs from
the pool, the transients at their aliased peak from the compiled graph, post's own textures and
buffers by their `post.` labels in the RHI), is 321.1 MB with the lock, 254.7 MB with it off
(the Low preset) and 321.1 MB at a render scale of 0.67, over the 240 MB hard limit then. A
person chose POST-23 (2026-12-01): the colour history in Rg11b10Ufloat, the depth and the packed
history length and lock in one Rg16Float pair, and the hard limit raised to 300 MB. The pairs
are 199.1 MB at 4K (132.7 MB with the lock left out at native), and post's GPU memory is
287.9 MB with the lock, 221.5 MB with it off and 287.9 MB at 0.67, which `post_gpu_memory_at_4k`
holds to the limit on a device that draws to Rg11b10Ufloat. The limit applies only there: on the
Rgba16Float fallback (WebGL2, and Vulkan devices without B10G11R11 attachment and blend support)
post's GPU memory at 4K stays 321.1 MB, a known exception and an open question for a person.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| AMD FidelityFX Super Resolution (FSR 2/3/4 line, MIT for open versions) | latest open SDK (verify licence per version) | 1 | Cross-vendor upscaler plugin; FSR frame generation as optional plugin | HLSL/C++; ML-based later versions may not be open; integration needs our shader toolchain | Wrap behind `Upscaler`/`FrameGenerator`; compile shaders through materials toolchain. Keep as a selectable option; our TAAU and ML upscaler are the defaults by v2. Why: identical behaviour across backends and consoles |
| NVIDIA DLSS (Streamline SDK) | latest (proprietary licence) | 1 (optional plugin, flagged) | Best-in-class upscaling/frame gen on NVIDIA | Proprietary; vendor-only; human licence approval required | Optional plugin only, never in the default path |
| Intel XeSS | latest (proprietary/permissive mix, verify) | 1 (optional, flagged) | Upscaler plugin | Licence verification needed | Optional plugin |
| `bevy_core_pipeline` TAA/tonemapping (study) | latest (verify) | Reference | Readable WGSL TAA and AgX/TonyMcMapface tonemapping | Tied to Bevy | Read for reference; implement our own |
| AgX (Troy Sobotka, open config) / OpenColorIO configs | — | 0 (data) | Tonemapper curve and display transforms reference | — | Bake into our LUT pipeline |
| `lut-parser`-style `.cube` parsing (or in-house, ~200 lines) | — | 2 | `.cube` import | Trivial | In-house in asset-pipeline importer |
| ONNX models via `ort` (ONNX Runtime, MIT) | latest (verify) | 1 (through `euc_inference` only) | Running the ML upscaler | No console GPU path, large | Not wrapped here: `euc_inference` is the engine's only `ort` wrapper (README §7.2). Why: one wrapper, one place to swap the runtime |

TAAU, exposure, bloom, DOF, motion blur, grading and DRS are in-house from v1: they are small,
well-documented techniques and must behave identically across backends.

## Everything needed to be fully operational

- **Renderer contract**: jitter, motion vectors, reactive mask, internal resolution scaling
  without reallocation, camera-cut flag.
- **Upscaler plugins**: FSR (default fallback), optional vendor plugins behind `cfg` features with
  licence gates; ML upscaler weights shipped as an asset.
- **Training data** for the ML upscaler (`tools`): dataset generator capturing 16× supersampled
  path-traced reference frames from reference scenes and bot-driven gameplay, and evaluation
  against goldens. Training runs outside the engine (README D13); weights come back as an asset
  with provenance recorded.
- **Editor UI**: post-stack inspector with live A/B split view, post volume gizmos, LUT import and
  preview, grading wheels (lift/gamma/gain), exposure histogram view, DRS graph, upscaler selector,
  HDR preview with nit readout and false-colour mode.
- **Calibration data** for the HDR calibration page (owned by [player-settings](../gameplay/player-settings.md)).
- **Content**: default grades per game template, competitive profile rules, reference scenes
  (`foliage_motion`, `thin_wires`, `particles_over_sky`, `neon_night` for HDR, `fast_strafe` for
  competitive clarity).
- **Hardware**: CI runners for each GPU vendor (plugin tests), HDR capture path (scRGB readback).
- **Docs**: colour pipeline guide for artists, competitive profile documentation, `AGENT.md`.

### Definition of done (v1, P2)

- [ ] Jitter contract and TAA at native resolution; TAAU at 33–100% scale.
- [ ] Auto exposure, bloom, grading LUT, tonemapping, SDR output.
- [ ] Post volumes and per-camera overrides.
- [ ] Accessibility filters and flash limiter.
- [ ] Agent surface, debug views and goldens in CI.
- [ ] Hard-limit budgets met on the P2 level.

P3 adds: competitive profile enforcement. v2 (P4) adds: DRS, `Upscaler` plugins (FSR + optional vendor), HDR10/scRGB output, DOF, motion blur, ML upscaler (by P5). v3 (P7) adds: in-house frame interpolation, ML upscaler v2 with denoise-aware guide buffers, all target budgets met.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Halton sequence, EV100 maths, PID controller, LUT bake vs direct evaluation, PQ/scRGB encode | ≤ 1e-4 relative error; LUT vs direct ΔE2000 ≤ 0.5 |
| Golden (image) | Reference scenes per profile vs last approved | FLIP mean ≤ 0.01 |
| Golden (quality) | TAAU/ML at 50%, 67% vs 16× supersampled reference on `thin_wires`, `foliage_motion` | FLIP mean ≤ 0.08 (TAAU 67%), ≤ 0.06 (ML 50%); ≤ 0.10 (TAAU 50%, proposed; a person confirms) |
| Temporal stability | Static camera 300 frames | Per-pixel luminance std-dev ≤ 1% after 30 frames |
| Ghosting | `fast_strafe` and 300 km/h drive scenes | Ghost-trail metric (history pixels differing from reference > 10%) ≤ 1% |
| DRS | Synthetic GPU load spikes and ramps | Thresholds in Performance budgets |
| Latency | End-to-end input-to-photon with hardware latency tester (or RHI markers) in competitive profile | No regression vs baseline; ≤ 25 ms total (README §2.3) with 120 Hz display |
| Profile enforcement | Attempt forbidden settings in competitive profile | All rejected with `ProfileViolation`; integrity hash changes when tampered |
| Accessibility | Flash limiter on standard flash test sequences | No frame pair exceeds flash thresholds; colour-blind filters match reference matrices |
| HDR | Grey ramp and colour checker in HDR10 and scRGB | Output nits within 3% of expected up to display peak |
| Perf | Benchmarks in Performance budgets | Hard limits block merge; > 5% regression blocks unless approved |
| Fuzz | `.cube` and `.mweights` parsers | 1 CPU-hour nightly, zero crashes |

## Implementing with AI

### Task slicing (in order)

1. **Post feature skeleton** with pass order, `PostStack`, cvars, debug toggles. Gate: compiles, passthrough golden.
2. **Jitter contract + TAA (native)**. Context: renderer `FrameContext`. Gate: temporal stability, ghosting tests.
3. **Exposure histogram + auto exposure**, then **grading LUT bake + tonemap**. Gate: unit + goldens.
4. **Bloom**, **lens effects**, **sharpen**. Gate: goldens, perf.
5. **TAAU** (upscaling path). Gate: quality goldens.
6. **DRS controller** (pure Rust controller first with simulated load, then wired to timestamps). Gate: DRS tests.
7. **`Upscaler` trait + FSR plugin**, then optional vendor plugins (separate tasks, licence gate).
8. **Post volumes + cinematic overrides**. Gate: blending tests.
9. **DOF, motion blur**. Gate: goldens, perf.
10. **HDR output**. Gate: HDR tests.
11. **Competitive profile enforcement and integrity hash**. Gate: profile tests; human security review.
12. **ML upscaler**: dataset tool (tools), the `euc_inference` integration, evaluation. Training is outside the engine. Each a separate task.
13. **Frame generation plugins** with latency accounting.

### Context to give agents

- This doc, renderer `FrameContext`/render-graph API, RHI present and timestamp APIs, reference
  scenes and their supersampled goldens, latency budget table from the README.

### Invariants to put in every prompt

1. No post pass adds a frame of latency; frame generation reports `added_latency_ms` and is off in competitive.
2. All inputs are scene-linear physical radiance; exposure is applied exactly once.
3. History resets on camera cut, resolution change and teleport.
4. DRS never reallocates render targets at runtime.
5. Every upscaler takes identical inputs through `Upscaler`; no consumer depends on a specific vendor.
6. Competitive profile rules are data-driven and enforced in one place.

### Known traps for agents

- Tuning TAA on static scenes only (ghosting under motion); motion tests are mandatory.
- Applying exposure twice (once in lighting debug, once in post) or tonemapping UI in HDR.
- DRS controllers that oscillate because they ignore the 2-frame timestamp delay.
- Sharpening to "win" FLIP on one scene while adding ringing elsewhere; goldens include thin wires and text.
- Shipping vendor SDKs in the default build without licence approval.

### Human review required

- Golden re-baselines, competitive profile rules, vendor SDK inclusion, accessibility thresholds,
  and anything touching latency markers.

## Agent surface

Namespace `post.`. Reads need `world.read`, `post.capture` and `post.golden_compare` need `capture`,
and `post.set_stack` and `post.set_upscaler` need `world.write`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `post.get_stack` | `{view?}` | `PostStack` json (blended) | None |
| `post.set_stack` | `{view?, patch}` | `{ok}` | Session override |
| `post.list_upscalers` | — | `[{name, available, caps}]` | None |
| `post.set_upscaler` | `{name, scale?}` | `{ok}` | Switches upscaler, resets history |
| `post.drs_stats` | `{frames}` | `{scale_series, gpu_ms_series, over_budget_frames}` | None |
| `post.latency_report` | `{frames}` | `{input_to_photon_ms p50/p99, added_latency_ms}` | None |
| `post.capture` | `{stages: ["pre_upscale","post_upscale","pre_grade","final"]}` | `{images}` (EXR/PNG) | Writes capture |
| `post.golden_compare` | `{scene, profile}` | `{flip_mean, diff_image}` | None |
| `post.validate_profile` | `{profile}` | `{violations: []}` | None |

Invariants exposed (`post.invariants`): the six invariants above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P2–P3 | TAA/TAAU, exposure, bloom, LUT grade, tonemap, lens basics, post volumes, accessibility; competitive profile (P3) | P4 needs 60 fps on PC min from 1080p internal with upscaling, and dynamic resolution |
| v2 | P4–P6 | DRS, `Upscaler` plugins, HDR output, DOF, motion blur, in-house ML upscaler (P5) | Flagship 4K/60 needs 50% internal res at High quality, or frame generation demand from single-player |
| v3 | P7 | ML upscaler v2 (joint denoise/upscale with lighting guide buffers), in-house frame interpolation with HUD-aware compositing, perceptual DRS (foveated by gameplay importance) | — |

10-year note: expect neural reconstruction to absorb TAA, denoising and upscaling into one pass;
keep the `Upscaler` inputs superset-friendly so that pass can drop in.

## Risks and open questions

- **ML upscaler quality vs vendor solutions.** Mitigation: keep vendor plugins as options; train on our content; quality goldens.
- **Frame generation and competitive integrity.** Mitigation: forbidden in competitive profile; integrity hash; clear UI disclosure of added latency.
- **HDR inconsistency across displays.** Mitigation: calibration screen, conservative defaults, paper-white control.
- **DRS hurting target readability in competitive.** Mitigation: higher min scale (67%), sharpening, bot visibility tests.
- **Training-data licensing** for the ML upscaler. Mitigation: only our own rendered content; provenance recorded in asset database.
- **Open question**: should the UI be rendered at internal resolution and upscaled in v3 for frame generation? Lean: no, always native UI.
- **Open question** (PR 906 review C4, for a person): a device that cannot draw to Rg11b10Ufloat keeps TAA's colour history in Rgba16Float, and post's GPU memory at a 4K output is then 321.1 MB, over the 300 MB limit. Today that is WebGL2 (wgpu's GL backend never sets the feature) and Vulkan devices whose B10G11R11 format lacks colour attachment or blend support. Does a WebGL2 page at a 4K output need its own answer, such as a render scale or an output cap, or does the exception stand?
- **Proposed**: none.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| POST-D1 | Upscale before DOF/motion blur/bloom | Effects run on stable, full-res colour; required by upscaler SDKs | Upscale last (shimmering effects, wrong SDK inputs) |
| POST-D2 | One `Upscaler` trait for in-house and vendor upscalers | Vendor neutrality; easy A/B and fallback | Vendor-specific integration paths |
| POST-D3 | Frame generation off by default and forbidden in competitive | Adds latency, conflicts with competitive responsiveness | Always-on frame generation |
| POST-D4 | PID DRS on GPU timestamps with predictive hints | Simple, stable, reacts within 2 frames | Fixed resolution tiers (coarse); purely predictive (fragile) |
| POST-D5 | Bake grading chain into one 3D LUT | Constant cost regardless of grade complexity | Per-operation passes |
| POST-D6 | AgX-class default tonemapper | Graceful highlight desaturation for neon nights and HDR | Reinhard (dull), ACES fitted (hue shifts on saturated lights) |
| POST-D7 | Runtime ML inference only through `euc_inference`, gated by a person and off in deterministic and competitive modes | One wrapper per third-party crate (README §7.2); README D13 allows shipped on-device inference only this way | `euc_post_ml` wrapping `ort` or its own runtime |
