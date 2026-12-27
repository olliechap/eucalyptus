# Character rendering (`euc_char_render`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Last updated | 2026-10-17 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | rendering |
| Layer | L3 World and systems |
| Crate(s) | `euc_char_render` |
| Depends on | [renderer](renderer.md), [geometry](geometry.md), [materials-shaders](materials-shaders.md), [lighting-gi](lighting-gi.md) (shadow terms, GI, `lit_hdr`), [physics](../simulation/physics.md) (`ClothSim` positions), core/* ([kernel](../core/runtime-kernel.md), [memory](../core/memory.md), [math](../core/math.md), [ecs](../core/ecs.md), [reflection](../core/reflection.md), [diagnostics](../core/diagnostics.md)), [asset-pipeline](../assets/asset-pipeline.md), [asset-database](../assets/asset-database.md), [io-streaming](../assets/io-streaming.md) |
| Used by | world-editor (studio) (character preview), [verification](../ai-tooling/verification.md) (golden characters) |
| Phase first needed | P2 (hero mesh on the skinned path), v1 by P3a (the mission's cast with a LOD chain), v2 skin/hair/crowds by P5, 150-participant LOD by P6, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** Characters are skinned on the GPU in one compute pass (first `char.skin`, now geometry's `geo.skin`; see GEOM-04 below), up to four joints per vertex. It reads each character's joint palette from the GPU scene and writes skinned positions, normals, UVs and last frame's positions to one shared buffer. The `char.gbuffer` pass draws that buffer into the deferred G-buffer with the renderer's standard material, so lighting, ids and motion vectors work as for any mesh. Shadow views draw casters in `char.shadow_depth`. Each view, shadow views included, draws only the characters whose bounding sphere touches its frustum, and skips its pass when none do; `Characters::drawn` gives the count per view and the `drawn` counter the frame's total. The sphere follows the pose: `set_pose` moves the mesh's bind sphere by every joint and keeps the sphere around them (plus the model origin for joints the palette lacks, and the bind sphere for unweighted vertices), which holds every skinned vertex. `Characters::bounds` returns it in world space. The `Characters` handle adds skinned meshes, spawns and moves characters, and takes a pose as a plain slice of joint matrices (`set_pose`) or affine rows (`set_pose_rows`), so animation's `SkinningPalette` feeds it directly. `set_fade` fades a character from solid to gone with a screen-door dither that moves every frame, which TAA blends into a fade; its shadow stays whole. A game uses it to clear a character out of a camera that has come too close. `SkinProfile` maps to a standard material for now. CPU `skin_point` and `skin_normal` stay as the test oracle, and a two-bone test checks the GPU output against them. Characters also come from the ECS (CHAR-01): an entity with a `SkinnedCharacter` (mesh, material, scale, shadow, fade), a `WorldTransform` and optionally a `CharacterPose` is extracted into the render world, and before the scene upload the feature spawns, moves, poses, fades and despawns a character to match, drawn exactly as the handle's are. `CharacterPose` holds the palette as `Mat3x4` rows in model space; the game client writes it from animation (CHAR-18, below), and this crate still does not link `euc_animation`. The feature reads `r.char.debug_view` (a `Session` setting, so not marked live until Play carries session settings): `lod` tints every character by its LOD (CHAR-05, below) and `profile` tints each by its material, and `off` puts the characters' own overrides back.

**Done (skinning in geometry, GEOM-04).** Skinning runs in geometry's pass: `char.skin` and its shader are gone, characters register with geometry's `Skinning` handle (`Characters::with_skinning` shares one with a `SkinningFeature`), and `char.gbuffer` and `char.shadow_depth` draw from `geo.skinned` (`DEFORMED`). Geometry keeps the posed bounding sphere, and `geo.skinning_method` chooses linear blending or dual quaternions for every character. The CPU oracles `skin_point` and `skin_normal` and `PassTimings` are re-exported from geometry.

**Done (dual quaternions per mesh and the agent surface, CHAR-06, done).** `Characters::set_mesh_skinning` chooses dual quaternions (or linear) for one mesh's characters, already spawned or not, through geometry's per-instance `Skinning::set_instance_method`; a mesh without a choice follows `geo.skinning_method`, and linear blending stays the default. `Characters::skinning_method` reports a character's method. The built-in twisted arm (`twist_arm_mesh`, `twist_pose`, `middle_ring_ratio`) shows the difference: at a 170° twist linear blending collapses the arm's middle and dual quaternions keep it within 1%. The `char_*` surface lives here behind the `tools` feature: `char_list` reads a session's `SkinnedCharacter` entities (mesh, position, scale, fade, shadows, pose joints, LOD `full` until the LOD chain), and `char_capture` renders the arm with both methods side by side on this machine's adapter. Tests: `dq_skinning_preserves_volume_on_twist` and the contract tests in `euc_engine_mcp/tests/char.rs`.

**Done (no motion across a snap, REND-28, done).** The ECS path reads `euc_physics::drawn_snaps` with the drawn pose; when the count changed since the last extract, the character is moved with `Characters::teleport` (new: `GpuScene::teleport`, which also makes the previous joint palette the current one) after its pose is set, so a teleport or respawn draws with no motion vectors for the body or its joints on the frame that shows it (`a_snapped_character_has_no_motion_on_its_first_frame`).

**Done (LOD chain and unseen skinning skip, CHAR-05, done).** `CharacterLodChain` holds the LOD distances and the hero cap (`r.char.lod_distances_m` and `r.char.hero_cap`, both live) and classifies a character by the LOD selection table: its `CharacterTier` (`Active`, `Reduced`, `Minimal` or `Player`, set with `Characters::set_tier`; characters start `Active`) against its screen-size distance, the camera distance scaled by the main view's field of view against `REFERENCE_FOV_Y_DEG` (60°), so a zoomed view picks a nearer column (`screen_distance`). `assign` drops the table's hero picks over the cap to the near LOD, keeping players first and then the nearest. Every frame, before the skinning pass, the feature checks each character's posed sphere against every view's frustum (a shadow view counts only for a shadow caster) and leaves the ones no view sees out of `geo.skin` (geometry's `Skinning::set_skipped`); a view draws only characters skinned that frame (`Skinning::skinned`), and a character that comes back is skinned with its current pose and last palette, so its motion vectors hold. `Characters::lod` reports the picked LOD, `CharacterStats` counts `unseen` characters and the seen ones at each LOD, and the feature adds an `unseen` counter. The `lod` debug view tints by LOD (green, yellow, orange, red), a frame behind the pick. Lighter meshes came with CHAR-36, below; animation-texture crowds and impostors are still to do, and ECS characters have no tier field yet, so they are `Active` (until CHAR-29, below). Tests: `lod_table_classifies_by_screen_size`, `lod_distances_parse_and_refuse_bad_lists` and `unseen_character_not_skinned` (counter, shadow-only caster still skinned, a character posed while unseen comes back with that pose).

**Done (blendshapes, CHAR-04, done).** `Characters::set_mesh_morphs` gives a character mesh its morph targets (`MorphTargets`, re-exported from geometry: per target a name and a position and optional normal delta per vertex, as the cook's `MorphTargetIr` holds them), for its characters now and later, each at weight 0. `Characters::set_morph_weights` sets a character's weights, one a target in order (the rest go to 0), and an ECS character takes them from a `CharacterMorphWeights` component; whatever runs animation copies `AnimClip::sample_morph_weights` into it, as with `CharacterPose`. Geometry's skinning pass applies them (GEOM-04's pass; see geometry's spec). A mesh without morph targets costs nothing: its job reads no morph data. Tests: `zero_weights_match_bind_pose` (a morphed character at weight 0 is bit-identical to a plain one, also once weights return to 0), `blendshape_weight_round_trip` (GPU output against the CPU oracle `morph_point` then `skin_point`, last frame's weights in `previous`, bounds holding every vertex, bad weights and deltas refused) and `full_weight_draws_like_the_baked_mesh` (at weight 1 the frame matches a mesh with the deltas baked in, within 2 of 255 a channel). This is the frame comparison standing in for the golden the build spec names; no image is committed. Deltas are stored dense (six floats a vertex and target) and per character; sparse deltas shared by every character of a mesh, and wrinkle maps, are still to do.

**Done (pre-integrated skin shading model, CHAR-02, done).** Skin is shading model 1 (`SKIN_MODEL_ID`), the only id this crate names. `skin_shading_model()` exports its `ShadingModelDesc`, and the app registers it with materials (`MaterialRuntime::register_shading_model`; `euc_client` does at startup), which publishes it to lighting; this crate gains no crate edge. `Characters::set_skin` (or the `CharacterSkin` component) gives a character a `SkinProfile`; its pixels then write the model word `1 | family << 4` into `gbuffer.emissive` alpha (param bits 4..6 stay 0, reserved for CHAR-09) and the curvature slot into `gbuffer.normal.w`. Curvature is each vertex's bind-pose curvature in 1/m (`vertex_curvature`: the mean over its edges of `|Δn·Δp| / |Δp|²`, exactly `1/r` on a sphere), computed once when the mesh is added, interpolated across the triangle and stored as `clamp(curvature / SKIN_CURVATURE_MAX_INV_M, 0, 1)`. Lighting evaluates `SKIN_WGSL`'s `skin_direct` for punctual lights: `base / π` times the pre-integrated falloff at `n·l` and the slot, plus the standard dielectric GGX specular. The falloff comes from `char.skin_lut`, an `Rgba16Float` 256 × 256 × 16 texture array imported into each main view's graph: one layer per family, made once per distinct mean free path on a thread of its own (CHAR-14), and a layer is rewritten only when its family's path changes; until every layer has been written once the table is not handed to lighting, which shades skin with the plain clamped cosine meanwhile (`Characters::wait_for_skin_lut` blocks until the layers are made, `skin_lut_pending` counts them) (`skin_lut_layer`, Penner's ring integral per channel weighted by `r·R(r)` of a Burley-shaped profile with `s` the mean free path and no albedo scaling, every texel at most 1), sampled bilinearly with `textureLoad`; `skin_lut_sample` is its CPU twin. Unset families use `SkinProfile::with_albedo`'s mean free path. Without the model registered, skin pixels shade as the standard dielectric. `r.char.debug_view` `profile` colours each character by the family decoded from its word, from the fixed 16-colour `PROFILE_PALETTE` (CHAR-14; distinct colours chosen in sRGB and stored converted to linear, so the pale ones stay apart once lit), and characters without skin grey. `Characters::skin_family_conflicts` reports families whose live characters have different mean free paths, since the family's one layer follows the last profile set. `CharacterFeature::uses` declares `char.skin_lut`. Limits: area lights and indirect light shade skin as the standard dielectric; curvature is the bind pose's in mesh units, so a scaled character keeps its unscaled curvature; `SkinProfile::transmission` is not used yet; at face scale the sun cascades' slope-scaled bias keeps a head from shadowing its own terminator, so the wrap survives with shadows on (`shadowed_face_keeps_the_twin_and_its_wrap`); a softened shadow edge for skin is CHAR-09's; the table's profile is not yet CHAR-09's Burley kernel (`1/r` and albedo scaling), and it is made with the platform's libm, so a texel may differ by an f16 step across platforms. Follow-ups from the PR review are CHAR-14. Tests: `skin_word_carries_family_and_curvature`, `registering_a_model_leaves_standard_frames_identical`, `lit_face_matches_the_skin_model_twin` (a head with a nose and ears under a sun, every skin pixel against the CPU twin within 0.34 % plus 1e-4, the measured worst error times 1.3, with light past the terminator), `shadowed_face_keeps_the_twin_and_its_wrap`, `profile_debug_view_colours_by_family`, `shading_model_debug_view_colours_by_model` and `a_changed_family_relights_and_conflicts_are_reported` in `tests/skin.rs`, and the unit tests `skin_lut_has_no_nan_and_energy_le_one`, `skin_lut_matches_an_independent_integral`, `skin_lut_rises_with_n_dot_l_and_wraps_more_with_curvature`, `every_registered_model_layout_fits`, `profile_palette_colours_are_far_apart_and_from_grey` and `sphere_vertices_have_the_inverse_radius_as_curvature`; `euc_client`'s `every_registered_model_layout_fits` checks every model the client registers (`euc_client::shading_models`).

**Done (eyes and teeth, CHAR-03, done).** Eye is shading model 2 (`EYE_MODEL_ID`) and teeth model 3 (`TEETH_MODEL_ID`), registered like skin (`eye_shading_model`, `teeth_shading_model`; `shading_models()` returns all three, and `euc_client` registers that). `Characters::set_eye` and `set_teeth` give a character an `EyeProfile` or `TeethProfile`; a character has one model, so each setter replaces the others. An eyeball mesh uses the front-projected UV convention, the iris centred on `(0.5, 0.5)` with the profile's radius. `char.gbuffer` makes the iris: the view ray refracted by the cornea (`CORNEA_IOR`, 1.376) travels the chamber's depth (the profile's at the centre, 0 at the limbus), and its tangent offset moves the iris lookup through the surface's screen-derivative UV frame, so the pupil and iris shift towards the viewer as the eye turns (iris parallax). The albedo is the material's sclera, the profile's iris or a black pupil with soft rings, and the metallic slot holds the iris mask. Lighting's `eye_direct` shades the sclera as Lambertian, the iris by light refracted through the cornea (Fresnel transmission in and out and the refracted cosine against the cornea's normal: the refraction approximation, which keeps a side-lit iris lit; normalised by `EYE_IRIS_NORM` to add no energy over the hemisphere, like the teeth wrap), and the tear film's GGX over both at the material's roughness (the wet highlight). One Fresnel serves the highlight and the iris transmission: the tear film's `EYE_F0` (0.0207, n ≈ 1.336), so the highlight reflects what the iris lobe does not transmit (CHAR-15). `teeth_direct` is a wrapped diffuse normalised to add no energy over the hemisphere (not per direction: near the terminator one direction can return more than it receives, which direct light tolerates), with the wrap from four bits of translucency in the parameter, plus dielectric GGX; teeth keep the material's metallic in the slot. No permutations are added: both are branches in the one character pipeline and the one lighting resolve, and registering them leaves a skin-only frame bit-identical. The face golden (`lit_face_with_eyes_and_teeth_matches_each_models_twin`) compares every pixel of a head with eyes and teeth against its model's CPU twin. `the_iris_shifts_as_the_refracted_ray_predicts` checks the parallax against a CPU trace of the refracted ray through the chamber: the pupil's shift within 10 % or half a pixel, and each pixel's mask and albedo away from the rings. `r.char.debug_view` `profile` colours eyes and teeth grey, as it does every model but skin. Limits: lighting takes the iris plane as the cornea's normal; there is no sclera transmission, iris caustic or eye occlusion; area and indirect light shade eyes and teeth as the standard dielectric; ECS characters get eyes and teeth only through the handle; the chamber's depth is in world metres, so a scaled eyeball keeps the profile's millimetres; a material graph naming model 2 or 3 gets that model's lighting but no iris, pupil or parallax (an eye graph's metallic becomes the iris mask) and teeth no wrap (`w` = 0), since only `euc_char_render`'s draw supplies them; every character draw pays for the eye's inputs (a world-position varying, four derivatives and two loads, also in the shadow pass's vertex stage, which emits them unused), to revisit if character fragment cost shows in the budgets.

**Done (drawn pose, NETC-13, done).** Extraction reads each character's optional physics `VisualOffset` and draws `WorldTransform::drawn`, so a predicted pawn's correction eases on screen while its simulation snaps. The crate gains no netcode dependency.

**Done (bounded skin table jobs, CHAR-17, done).** Skin table jobs are bounded: a NaN or non-positive path is refused, each family runs one job at a time with the latest path winning, and unwanted layers are dropped every frame.

**Done (normal maps in the character draw, CHAR-16, done).** `Characters::set_normal_map` gives a character a `CharacterNormalMap`: a filterable texture (such as one `upload_cooked_texture` made, with `CharacterNormalMap::from_uploaded` taking its two-channel flag), whether Z is rebuilt (BC5), and a strength. `char.gbuffer` samples it at the pixel's UV with a linear, repeating, mipmapped sampler (group 3, before any branch) and turns the normal through the tangent geometry's skinning writes with each deformed vertex (REND-05, vertex attribute 4 at byte 48): `euc_materials`' unpacking and frame (glTF's: bitangent `cross(n, t) * w`, +Y where V decreases), and for meshes without tangents the frame of the surface's screen differences, as materials do. The mapped normal feeds the G-buffer and the eye's iris. A map of strength 0, or none, leaves the interpolated normal exactly as before, so frames without maps are bit-identical; characters without one bind a flat 1 × 1 texture. The map is the character's, not its material's: the scene's standard material holds factors only and this crate does not link `euc_materials`, so the app hands the character the same texture its material names as `normal_map`. `unpack_normal` and `perturb_normal` are the CPU twins. Tests: `the_mapped_normal_follows_the_skinned_tangent` (the G-buffer normal against the twin within 0.01 at three joint turns and half strength), `a_mesh_without_tangents_takes_its_frame_from_the_screen`, `characters_without_a_map_draw_the_same_bits` (and refused strengths), and `lit_normal_mapped_character_matches_its_golden` (`tests/goldens/character_normal_mapped.png`, FLIP mean ≤ 0.01 on a software driver) in `tests/normal_map.rs`, plus three unit tests of the twins. Limits: one map per character, not per material slot of a mesh; no detail map; the draw's PSO changed (a vertex attribute, two varyings and a bind group), and every character pixel pays one more texture sample.

**Done (animated poses in the draw, CHAR-18, done).** `CharacterPose` is written from animation by the game client, since this crate does not link `euc_animation` (CHAR-D5): `euc_client::install_character_poses` adds the `Extract` system `client.character_poses` after `anim.palette`. For every entity with a `SkinnedCharacter`, a `Pose`, an `AnimGraphInstance` and a `SkinningPalette` it writes the rows of the pose animation draws this frame (`euc_animation::drawn_pose`, between the last two tick poses at `TickAlpha`, ANIM-16) in model space: the palette at `model_placement_of` (the origin turned by `ModelFacing`) relative to the origin. That is the one place the space changes: the feature draws the instance at `drawn_transform` with the entity's scale, so `instance × rows` is `PaletteCamera + SkinningPalette::current` up to rounding. The rows are composed from the drawn pose rather than converted back from the camera-relative palette, so they are the tick's pose bit for bit at alpha 1 and keep their precision far from the origin. A snap needs nothing new: the drawn pose is the current one and the feature teleports the instance after posing it (REND-28). Characters animation does not drive, and a game's own `CharacterPose`, are not touched. Tests (`euc_client/tests/character_poses.rs`): `alpha_one_rows_are_the_ticks_pose_bit_for_bit` (and the same pixels as rows copied by hand), `a_half_frame_sits_between_its_tick_poses` (rows, skinned vertices and instance), `the_rows_draw_where_the_palette_says`, `a_snap_has_no_motion`, `characters_animation_does_not_drive_are_untouched` and `installs_once`.

**Done (crowds from animation textures, CHAR-07, in review).** Crowd bodies, the LOD2 of the table, draw from bone palettes in a texture rather than geometry's skinning pass. `AnimTexture` (`anim_texture.rs`) holds a skeleton's clips: per frame one row of every joint's palette entry (three rows of four floats, skeleton space, times the inverse bind), row 0 the bind row (identity), each clip `{key, first_row, frames, duration_s}` with its rows contiguous; at most 8,192 rows and 2,730 joints (`MAX_ANIMTEX_DIM`, WebGPU's default texture side). Its GPU form is `Rgba32Float`, three texels a joint. `sample_rows` is the CPU twin of the shader's fetch: the phase wraps (NaN or infinite is 0), frame `a = floor(phase × frames)` mixes toward the next, which wraps to the first (a phase meant as a frame snaps to it, within four `f32` steps), and an unbaked clip is the bind row. `euc_client::bake_crowd_atlas` bakes a skeleton's clips at `CROWD_BAKE_HZ` (30) through animation's own `PhaseOnly::sample_pose` and `Pose::write_palette` at the origin with no facing, keyed by `crowd_clip_key`; at every frame the rows equal animation's palette bit for bit, and between frames the linear mix of palettes strays from animation's pose by at most 19.3 mm on the biped fixture's clips (bound 25 mm). `Crowds` (from `CharacterFeature::crowds`) adds atlases and crowd meshes (one sphere a clip, and one for the bind row, holding every vertex at every frame) and spawns members: hidden scene instances with no shadow flag, never registered with geometry's `Skinning`, set by clip and phase (`set_frame`), moved with `set_transform` and `teleport`. Each frame `prepare` culls members by their clip's sphere against the views that are not shadow views, sorts the drawn ones by (mesh, id) and writes eight words each (scene slot, clip rows and phase, last frame's clip rows and phase, model word); `build` draws one instanced `draw_indexed` per crowd mesh (`CrowdRenderBatch`) per view in the timed `char.crowd` pass after `char.gbuffer`, with `vs_crowd` (`CROWD_SKIN_WGSL`: the two frames' texels by `textureLoad`, mixed, four influences over their sum as geometry takes a character's weights) and `fs_character` unchanged; the pipeline has four bind groups and passes under `EUC_RHI_WEB_PROFILE`. A member's first draw, a clip change and a teleport draw with last frame's pose equal to this frame's, so they have no motion. On the ECS side an entity with `CrowdCharacter`, `WorldTransform` and `CrowdFrame` (clip key, phase, facing about +Y) is drawn as a member, and the character extract skips entities with a `CrowdFrame`; `euc_client`'s `client.crowd_frames` keeps a `CrowdFrame` on a `CrowdCharacter` entity exactly while animation runs it as a `PhaseOnly`, so a pedestrian with both components is drawn by one path every frame. A key the atlas lacks draws the bind pose and counts in `CrowdStats::unbaked`. `r.char.debug_view` `batch` tints crowd bodies by their batch (`PROFILE_PALETTE`) and characters grey, and `lod` tints bodies the `Crowd` colour; the counters `crowd_members`, `crowd_drawn`, `crowd_batches` and `crowd_unbaked` appear once an atlas is added. Measured: the compute twin of the skinning within 2.4e-7 of the CPU's; a body against its character twin posed with `sample_rows`, no coverage difference and channels within 2/255 on lavapipe; 200 bodies of 1,980 triangles at 320 × 180 about 110 to 140 ms of `char.crowd` on lavapipe (`bench_crowd_p5` records on hardware only). Differences from the sketch: no `CrowdInstance` type (members are `Crowds` entries); `batches()` is on `Crowds` and returns last frame's; no seed or palette yet (until CHAR-26, below); `.manimtex` v1's header is `{magic MATX, version, format, joints, clips, rows, bake_hz}` with a 24-byte key table, not `{clips, frames, bones, format}`; `Rgba32Float` only; culling and batching inline in `prepare`; no shadows (until CHAR-25, below); and crowd bodies follow animation's form, not the table's distance, so with the defaults bodies appear from about 80 to 96 m (animation's promotion band) while the table puts LOD2 at 25 to 80 m. That gap is recorded, not changed: closing it is a person's call on the table or a game's on `anim.lod_distances_m.quarter`. Tests: `crowds.rs`, `bench_crowd.rs` and two in `ecs.rs` here, and `euc_client/tests/crowd_frames.rs`.

**Done (crowd impostors, CHAR-08, in review).** The table's LOD3 for crowds. `Crowds::use_impostors` gives the crowd geometry's impostor table (scoped to `CROWD_IMPOSTOR_SCOPE`) and `set_impostor` names a crowd mesh's impostor, baked by geometry's `bake_impostor` from the mesh posed on the CPU twin by `crowd_posed_mesh`. In `update_scene`, after the ECS sync, every member is classified from the main view the last `prepare` kept: its `CharacterTier` (`Crowds::set_tier`; members start `Active`, ECS members take their entity's `CharacterTier` (CHAR-29, below)) against its screen-size distance, and the first `r.char.lod2_cap` members in view by (player first, distance, id) stay bodies (with a cross-fade band past the impostor distance and a margin at the cap since CHAR-28, below). A far or over-cap member whose mesh has an impostor is drawn as one placement of its transform in that mesh's group, with shadows off (until CHAR-25, below), and not as a body; a mesh without an impostor keeps its members as bodies (`crowd_no_impostor`). `r.char.lod2_cap` is live (default 400, 0 to 2000), and `Crowds::form` and `impostor_stats` and the counters `crowd_impostors`, `crowd_over_cap` and `crowd_no_impostor` report the split. Measured on lavapipe: an impostor against its body, IoU 0.938 to 0.960 and mean colour difference 0.33/255 from three headings; a 1,000-member street with cap 200 splits 200 bodies and 800 impostors. Person check for VER-23: on a real GPU, a pedestrian's impostor against its body at the 80 m switch in a viewport, with real crowd content. Recorded for a person: the cap default (400) against this spec's P5 number (200), and the gap between animation's crowd promotion distance and the 80 m impostor column. Provisional on CHAR-07 and ANIM-11 (both in review).

**Done (crowd shadows, CHAR-25, in review).** Crowd members cast shadows as characters do. `CrowdDesc::cast_shadow` and `CrowdCharacter::cast_shadow` (true by default) and `Crowds::set_cast_shadow` choose it; members' scene instances keep `FLAG_HIDDEN` and no `FLAG_CAST_SHADOW`, so the renderer's bins and lighting's own casters still skip them. For each of the renderer's shadow views, `prepare` culls the casting bodies by their clip spheres against that view on the CPU and appends its list, sorted by (mesh, id), after the G-buffer list in the same `char.crowd_words` buffer; `build` draws it in `char.crowd_shadow` with `char.crowd_depth` (`vs_crowd_depth`: the position `vs_crowd` gives, with no normal, tangent or previous frame; no bias, both faces). For lighting's maps, `prepare` publishes every casting body with its eight words and clip sphere before its return for no character draws, so a crowd-only scene casts; the character hook culls them per map on the CPU, appends each map's entries to lighting's data buffer and draws them one instanced draw a mesh with `char.crowd_map_depth` (the shadow raster bias, as `char.map_depth`). Crowd bodies are skinned in the vertex stage, so a body out of every view casts in the same frame. A crowd mesh's impostor members are split into two groups: its casting ones (key the mesh index) with `ImpostorRange::shadows` on, and those that cast none (key with `CROWD_GROUP_NO_SHADOW`) with shadows off; a crowd that all casts keeps CHAR-08's group and key. The G-buffer list, `CrowdStats`, `batches()` and every form are unchanged by shadows. `Crowds::shadow_stats` gives the casting bodies and their instances in shadow views, and the counters `crowd_shadow_drawn` and `crowd_map_drawn` appear once a crowd body has cast. Measured on lavapipe: a body against its character twin in a shadow view and in a sun cascade, coverage IoU 1.0 and depths equal; an impostor's shadow against its body's, IoU 0.995; a pedestrian promoted and demoted every three frames keeps all of its character form's cascade shadow on every frame; a 1,000-member street with cap 200 has the same forms, stats and batches with and without shadows. Recorded for a person: bodies out of view that cast are not counted against `r.char.lod2_cap`, so the bodies casting into a cascade are bounded only by the members within 80 m; and in `euc_client` games crowd impostors cast in the renderer's shadow views but not in lighting's maps until CHAR-30. Provisional on CHAR-07 and CHAR-08 (both in review).

**Done (population tiers on ECS characters and crowd bodies, CHAR-29, in review).** `CharacterTier` is an ECS component. An entity with a `SkinnedCharacter` or a `CrowdCharacter` takes the LOD table row of its `CharacterTier`, `Active` without one: both extracts read it, and the ECS syncs apply it on every spawn (each switch between the character and crowd forms spawns again, so each form has the tier from its first frame) and whenever it changes. A game marks its pawn `Player`; `euc_client::install_population_tiers` adds `client.population_tiers` to `Extract`, which writes each population member's tier (`Active`, `Reduced`, `Minimal`, and `Virtual` as `Minimal`) on entities with a character or crowd component, only when it differs, never over `Player`, and never removes one. So a Minimal pedestrian's crowd body is an impostor at any distance and a Reduced one never takes LOD0. Animation is not touched: a Minimal pedestrian stays a crowd body near the camera only if the game pins it (`AnimLodPin(AnimLod::PhaseOnly)` in its `MemberHooks`). Measured on lavapipe: every cell of the table for ECS characters and crowd bodies, and each tier through a promotion and a demotion every three frames over 24 frames at 15 m and 120 m, matched its cell on every frame. Recorded for a person: every native 3D client (`world`) now links `euc_population`, `euc_world` and `euc_nav`, used or not; an unpinned Minimal pedestrian in character form draws its own mesh at LOD3 until single-character impostors exist; and `Virtual` maps to `Minimal`. Provisional on CHAR-07 and CHAR-08 (and ANIM-11), all in review.

**Done (crowd cross-fade and cap margin, CHAR-28, in review).** An Active or Reduced crowd member past the impostor distance, within a band `r.char.crowd_fade_pct` of that distance (default 10%, 0 to 50), is drawn as both forms: its share in sixteenths comes from geometry's `band_share`, its body's G-buffer entry is `draw_entry(slot, 0, share)` and `fs_character` drops the pixels `mesh_faded_out` gives the impostor, and its impostor is in its mesh's group keyed `mesh | share << CROWD_GROUP_FADE_SHIFT` at opacity `share / 16`, which keeps exactly those pixels. In the band the member casts as its body, whole (the shadow lists and lighting's maps take plain entries, and fading groups cast none), so its shadow switches once, at the band's far end. A fading body takes a place under `r.char.lod2_cap`; past the cap it is its impostor alone. Body candidates sort by (player first, key, id), where an incumbent's key is its distance less `r.char.lod2_cap_margin_pct` of it (default 10%, 0 to 50) and a newcomer's its distance; the cap stays a hard count. Minimal and Player members never fade. `Crowds::band_share` and `band_stats` (`fading`, `held`) report it, and the counters `crowd_fading` and `crowd_cap_held` appear once either has been above 0. With both settings at 0 everything is CHAR-08's and CHAR-25's. Measured on lavapipe: walking through the band, no pixel both forms cover is lost and none outside them appears on any frame, and the body's share of the common pixels is within 0.0065 of its sixteenths; with the column walking through a still member, at most 4 pixels are lost in a frame against 21 with no band; ten members at equal distance under a cap of 5 change form 0 times over 300 frames, against 262 with no margin. Person check for VER-23: on a real GPU with TAA, the band reads as a dissolve, the shadow swap is not seen, and bodies do not visibly trade places at the cap. Recorded for a person: the two defaults; fading bodies count under the cap; the shadow switches at the band's far end; cap and tier switches still pop until CHAR-31, below; incumbency survives a camera cut. Provisional on CHAR-07, CHAR-08 and CHAR-25 (and ANIM-11), all in review.

**Done (crowd appearance from the agent seed, CHAR-26, in review).** A crowd archetype's variant table is a RON asset (`CrowdVariantTable`: version 1, up to 256 outfits by name and up to 256 rows of an outfit and a linear tint in 0..=1, unknown fields refused, one canonical writer). `Crowds::add_variants` registers it with one `MaterialId` per outfit (refusing a wrong count, an unknown material or a translucent one) and `set_variants` binds it to a crowd mesh. A member's seed (`CrowdDesc::seed`, `CrowdCharacter::seed`, set by a game from `PopulationMember::appearance_seed` in its `MemberHooks`) picks its row with `appearance_variant(seed, rows)`, a salted jump consistent hash that depends on the seed and the row count only; `Crowds::look` is the one resolver. A crowd body wears its row at once (its instance's material is the outfit and its tint the row's; the look owns the tint); an ECS character with a seeded `CrowdCharacter` (a promoted pedestrian) wears the same row from its first frame; and impostor members are placed in groups split by variant (key bits from `CROWD_GROUP_VARIANT_SHIFT`) whose geometry tint (`Impostors::set_tint`) is the outfit's base colour times the row's tint, so a mesh with a table bakes its impostor white. Members without a seed keep CHAR-08's, CHAR-25's and CHAR-28's groups and keys. Turning `r.char.debug_view` off puts back each form's current look. Measured on lavapipe: each form (character, body, band, impostor) within 0.4/255 of its look's colour; 10,000 seeds through crowd, character and crowd form with 0 mismatches; a 60 s walk of 32 pedestrians (28 promotions, 27 demotions, bodies over the cap, fading and impostor members) with 0 identity pops. Person check for VER-23: on a real GPU with real crowd content, the crowd reads as varied, a promoted pedestrian keeps its clothes, and impostor colours match bodies through the switch and the band. Recorded for a person: impostor PSOs changed and need a one-time re-cook; the pick and its nine pinned values are a format (appending rows moves about one pedestrian in rows + 1, reordering or removing rows moves most); the impostor records grow for every impostor user; impostors show the bake's roughness and metallic, not the outfit's; bake white, and unseeded members of a mesh with a table show white impostors; the look owns a member's tint; tints are in 0..=1; up to 17 groups a variant a mesh; hair and face presets wait for CHAR-34. Provisional on CHAR-07, CHAR-08, CHAR-25 and CHAR-28 (and ANIM-11), all in review.

**Done (crowd fade at the cap and tier switches, CHAR-31, in review).** A crowd member that `r.char.lod2_cap` turns, or whose tier makes it an impostor where its distance alone would not (Active or Reduced to Minimal near the camera), dissolves between its body and its impostor over `r.char.crowd_switch_frames` decisions (default 16, 0 to 60, one sixteenth a frame at 16), with CHAR-28's screen door and share groups, and comes back the same way. Each member keeps a switch timer that steps one decision toward its target; the drawn share is the larger of its distance share (CHAR-28's band) and its timed share, so distance alone is never timed and the band is unchanged. Players, a member's first decision, members entering or leaving the view, meshes without an impostor and slots past the screen door's range switch at once. The cap stays a hard count: in view, a body coming in waits as its impostor until an outgoing one has faded (so a swap takes 31 decisions at the default), and an out-fade is cut only for a player or a lowered cap, the farthest first. A switching member casts as its body, whole, until its body stops drawing. `Crowds::switch_share` and `switch_stats` (`CrowdSwitchStats`: `switching`, `waiting`, `cut`) report it, and the counters `crowd_switching`, `crowd_switch_waiting` and `crowd_switch_cut` appear once any has been above 0. At 0 everything is CHAR-28's. Measured on lavapipe: a cap swap at cap 1 steps the incumbent 1 to 16 and the newcomer 16 (waiting) then 15 down to 0 by decision 31, with at most one body and no hole or extra pixel on any decision; a tier switch steps exactly one sixteenth a decision (four at 4 frames); with |B △ I| 148 pixels, at most 15 are lost in a frame against 138 with the switch at 0; a 1,000-member street walk under a cap of 200 draws at most 200 bodies on every frame, and no member well inside the view steps more than one sixteenth a frame, against 16 at 0. Person check for VER-23: on a real GPU with real crowd content and TAA, at 60 and 120 fps, cap swaps and a pedestrian turned Minimal at 40 m read as dissolves, a newcomer's wait as its impostor is not noticed, and the shadow's switch at the end of the fade is not seen. Recorded for a person: the default of 16 frames; the timer counts frames, not seconds, so its length depends on the frame rate; the cap stays hard, so a swap takes about twice the setting and a newcomer waits as its impostor; out-fades are cut for a player or a lowered cap; members that spawn, enter the view or leave it switch at once; four existing tests are pinned to 0. Provisional on CHAR-28 and CHAR-29 (and CHAR-07, CHAR-08, CHAR-25 and ANIM-11), all in review.

**Done (crowd meshes with parts, CHAR-32, in review).** A crowd mesh with submeshes (up to `MAX_CROWD_PARTS`, 8) draws each part with its own material, one instanced draw a part: `prepare` writes the G-buffer list mesh by mesh and part by part, every part's entry carrying the member's slot for that part and the member's words and share, and `batches()` reports each with its `part`. Each member is a model of n parts in the GPU scene (`spawn_part`), so the transform, the tint and a snap reach every part; `Crowds::part_instances` gives the later parts. A member with any part slot past the screen door's range switches hard, whole. A variant table's format is unchanged: `Crowds::add_part_variants` binds each outfit to a list of materials, one a part (one material covers every part), `set_variants` refuses an outfit of another length, and `look_parts` gives a pedestrian's part materials, which the body, the band and switch, and the promoted character (through `set_part_materials`; a part past the look keeps part 0's, and without a look every part takes `SkinnedCharacter::material`) all wear. An outfit can have its own impostor bake (`set_outfit_impostor`: one bake section a part of `crowd_posed_mesh`, in that part's outfit material); its groups are tinted with the row's tint alone. Without one the mesh's white bake is tinted as part 0 (CHAR-26's rule). Shadows are unchanged: one whole-mesh entry a member from part 0's slot. One-part meshes and one-material outfits draw as CHAR-26's. Measured on lavapipe: a two-part crowd member against its two-part character twin, 0.0000 of covered pixels differ and channels by 2 at most; a three-part member's shadow is texel for texel the same mesh's without submeshes in a shadow view and a cascade; every part's interior on the body, band, switch and promoted character is within 0.5/255 of its outfit colour, and on its outfit's impostor the median is within 0.5/255 with 100% of pixels nearer their own part; no hole or extra pixel through the band and a 40 m switch; 192 forms through promotion with 0 mismatches; one-material outfits are bit-identical to the mesh without submeshes. Person checks for VER-23 (outfits read per part on bodies, characters and outfit impostors on a real GPU, with impostor colours matching bodies through the band and a cap switch) and VER-20 (`bench_crowd_p5` with a three-part mesh against the LOD2 bone-texture row). Recorded for a person: the part limit of 8; n parts cost n draws a view, n slots a member and n list entries; one bake an outfit; outfits without a bake fall back to the white bake tinted as part 0; the row's tint multiplies every part; a character mesh with fewer parts takes the first ones; later parts have their own instance ids; translucent crowd parts are refused or drawn opaque, and alpha-cut ones wait for CHAR-35 (below). Provisional on CHAR-26 and CHAR-31 (and CHAR-07, CHAR-08, CHAR-25, CHAR-28, CHAR-29 and ANIM-11), all in review.

**Done (alpha-cut crowd parts, CHAR-35, in review).** A crowd mesh's part takes CHAR-20's coverage (`Crowds::set_part_coverage`, held per mesh part and shared by every member and outfit; `part_coverage` reads it back and `part_domain` gives `AlphaCut` or `Opaque`). The part is cut wherever it draws: its G-buffer batch (`CrowdRenderBatch::cut`) draws with `char.crowd_cut`, whose vertex stage is `vs_crowd` with the cutoff read from a 256-byte record in `char.crowd_cuts`; the renderer's shadow views split a mesh with a cut part into one draw a part, the cut parts through `char.crowd_depth_cut`; lighting's maps take cut entries through the character hook and `char.crowd_map_depth_cut`, while their counters keep counting members; a promoted character takes the crowd mesh's coverage on the parts both meshes have, and loses it with the look; an outfit's impostor bakes the cut with `BakeAlpha::Mask` from the coverage texels and the posed mesh's uvs. Meshes with no cut part keep CHAR-32's path and bytes. Measured on lavapipe: a cut crowd part against its cut character twin, 0.0000 of covered pixels differ and channels by 2 at most, both keeping 0.500 to 0.510 of the card with a checker, none with all-below and all with none; its shadow against the twin's, IoU 1.0000 and depth gap 0 in a shadow view and lighting's cascade; never cut, cut then cleared, and a cutoff of 0 are bit-identical, and cutting one card changes no pixel or texel outside it; each form keeps the body's share (body 0.501, band 0.501, switch 0.500, impostor 0.499 with 0.992 agreement, promoted character 0.501); no hole or extra pixel through the band and a 40 m switch on 105 frames; the masked impostor's shadow keeps 0.503 of the card's shadow region against the body's 0.497; 32 promotions with 0 coverage mismatches. **PSO change:** three new pipelines (`char.crowd_cut`, `char.crowd_depth_cut`, `char.crowd_map_depth_cut`) and one new layout (`char.crowd_cut`), a one-time re-cook; every existing pipeline is unchanged. Person checks for VER-23 (cut parts read as cut on bodies, band, switch, promoted characters and outfit impostors on a real GPU, with the holes in shadows under a low sun, and no more shimmer at 80 m than the impostor) and VER-20 (`bench_crowd_p5` with one cut part on a three-part mesh against the LOD2 bone-texture row; a cut batch loses early depth). Recorded for a person: the coverage belongs to the crowd mesh part, not the outfit (CHAR-23 is the long-term fix); u uncut and c cut parts make u + c shadow draws a view and 1 + c shadow entries a casting member; the impostor's holes are only as fine as its bake, and the game passes the coverage texels to it; a promoted character's crowd-given coverage follows the look; a cutoff of 0 does nothing; cut parts cull back faces in the G-buffer and cast both faces; crowd impostors' holes reach lighting's maps only with CHAR-30. Provisional on CHAR-32 and CHAR-25 (and CHAR-07, CHAR-08, CHAR-26, CHAR-28, CHAR-29, CHAR-31 and ANIM-11), all in review.

**Done (skin on crowd bodies, CHAR-33, in review).** A crowd member's skin profile (`Crowds::set_skin`, or its entity's `CharacterSkin`, the component its promoted character reads) draws its first mesh part with skin model 1: the part-0 G-buffer entry carries the model word with the family (no new word), and `char.crowd_skin_model` (or `char.crowd_skin_model_cut` for a cut part) reads the mesh's bind-pose curvature from a second vertex buffer, `char.crowd_curvature`, drawn with `base_vertex` 0 and the pool bound at the mesh. A family's table layer follows the last profile set through either handle (`Crowds::set_skin` records it through the feature's `Characters` with the crowd lock released), and a crowd-only scene writes the skin table and hands it to lighting. Shadows, maps, impostors and the variant table are unchanged, and frames without a profile keep CHAR-35's bytes. Measured on lavapipe: a skin crowd part against its character twin in CHAR-07's four poses, 0.0000 of covered pixels differ, channels by 2 at most, words differ on 0.0000 and slots within one f16 step; a crowd-only face within 0.00235 of the skin model's CPU twin (bound 0.0034) on 602 skin pixels with 44 past the terminator, as many as the face as a character; with a profile, 45 pixels change word and 0 pixels or texels change outside them; a cut skin head keeps 0.500 in both forms; 10 promotions with 0 family mismatches, the family-7 head within the twin's bound on both sides of a promotion; `profile` colours crowd skin by family as it colours characters. **PSO change:** two new pipelines (`char.crowd_skin_model`, `char.crowd_skin_model_cut`) with a new vertex buffer layout (the curvature at slot 1, location 6), a one-time re-cook; no bind group layout and no existing pipeline changes. Person checks for VER-23 (faces and hands read as skin as the promoted character's do, no shading pop on promotion, the dissolve into the impostor unnoticed at 80 m) and VER-20 (`bench_crowd_p5` with skin on part 0 of a three-part mesh against the LOD2 bone-texture row). Recorded for a person: the profile is the pedestrian's, not the variant table's or the mesh's; skin goes on the first part only, as for characters; crowd impostors shade skin parts with the bake's albedo; under `profile` a crowd body's later parts and members without skin stay grey; crowd members are not in `skin_family_conflicts`; curvature is the bind pose's, in mesh units; `vs_crowd` now has three pinned copies (`vs_crowd_cut`, `vs_crowd_skin_model`, `vs_crowd_skin_model_cut`) that ANIM-27 must change with it or fold into one function at the cost of a re-cook. Provisional on CHAR-32 and CHAR-35 (and CHAR-07, CHAR-08, CHAR-25, CHAR-26, CHAR-28, CHAR-29, CHAR-31 and ANIM-11), all in review.

**Done (crowd clip crossfades, ANIM-27, in review).** A crowd member fading out of a clip (`Crowds::set_fade_from` with a `CrowdFadeFrom`: the outgoing clip, its phase and its share; or its entity's `CrowdClipFade`, which `euc_client`'s crowd glue writes from animation's `PhaseOnly::drawn_fade`) draws the mix of its two clips' palettes. Each atlas is made `2 × fade_half` rows taller (`CROWD_CLIP_FADE_ROWS`, 32 a half, as many as fit under `MAX_ANIMTEX_DIM`); once a frame `prepare` blends each fading member's two palettes on the CPU (`AnimTexture::sample_clip_fade`, `mix(from, to, 1 − weight)` per float, so weight 1 is the outgoing clip exactly) into a row of this frame's half, the feature writes the rows with `write_texture`, and the member's entry names its row as a one-frame clip. Last frame's words read the other half, so motion follows the blend: it continues when the clip is last frame's or the one it fades out of, and is still after a cut or a teleport. A fader is culled by the sphere holding both clips' spheres. Every path draws the blend: shadows, maps, cut and skin parts, and the band and switch dissolves. Rows go in member id order within an atlas to every fader that draws a body; faders past the half draw their frame's clip (`over_rows`), and a fade clip the atlas lacks draws the frame's clip (`unbaked`). `clip_fade_stats` (`CrowdClipFadeStats`: `fading`, `blended`, `over_rows`, `unbaked`, `reserve_bytes`) reports it. No WGSL, pipeline, layout or list word changes, so there is no PSO change and no re-cook; `vs_crowd`'s three pinned copies are unchanged, and CHAR-33's note on them binds the next WP that changes `vs_crowd`. A frame with no fade is CHAR-33's to the byte, with no texture write. Measured on lavapipe: a fading body against a character twin posed with the blended rows, at four weights and two facings, 0.0000 of covered pixels differ and channels by 2 at most; its cascade, in view and out of every view, IoU 1.0000 and depth gap 0; a fade's first frame moves exactly as the outgoing clip going on; a fading cut skin head keeps 0.500 with its word and family; never fading, fading then `None` and fading at weight 0 are bit-identical, and a fader changes no pixel it does not cover. The reserve is 64 rows an atlas (`joints × 48` bytes a row: 6,144 bytes for a two-joint atlas). Person checks for VER-23 (a pedestrian crossfading between walk and idle on a real GPU shows no pop and no visible limb shortening mid-fade) and VER-20 (`bench_crowd_p5` with a tenth of the bodies fading against the LOD2 row, with the CPU cost of `prepare` at 32 faders an atlas). Recorded for a person: the fade mixes palettes, not local poses, so a large turn between clips is cut across mid-fade; the reserve counts in the 32 MB "Animation textures resident" row; nothing in the engine calls `crossfade_to`. Provisional on ANIM-11, CHAR-07 and CHAR-33 (and CHAR-08, CHAR-25, CHAR-26, CHAR-28, CHAR-29, CHAR-31, CHAR-32 and CHAR-35), all in review.

**Done (clip fades for a whole horde, CHAR-45, in review).** ANIM-27's reserve grows: 32 rows a half when the atlas is added, then the next power of two that holds every body of the atlas fading at once, up to `MAX_ANIMTEX_DIM` rows in all. The atlas is made again with last frame's blended rows in it, so motion goes on. Only bodies in a view, a shadow view or a shadow map of the last frame take a row. Where an atlas cannot grow, a body with a row keeps it until its fade ends, and one without draws its frame's clip until its own ends (`over_rows`). 200 bodies of 60 joints: 0.25 to 0.35 ms a frame in release, 1.6 ms on the frame it grows, 1.47 MB of reserve. Provisional on ANIM-27.

**Done (blob shadows, CHAR-37, in review).** A soft round shadow under a crowd member, a character or any point a game names, with no light or shadow map (see Crowds: Blob shadows). `BlobShadow { radius_m, strength, below_m, above_m }` (`new(radius)`: strength 0.6, 0.5 m below, 0.25 m above; `validate` refuses a radius that is not finite and positive, a strength outside 0..=1 or a height that is negative or not finite with `CharacterError::InvalidBlobShadow`). `Crowds::set_blob_shadow` gives every member of a crowd mesh one, in every form it draws in; `Characters::set_blob_shadow` gives a character one, drawn at its opacity; an ECS character takes its `CharacterBlobShadow`, else its `CrowdCharacter`'s mesh's, so a promoted pedestrian keeps its blob; `CharacterFeature::blob_shadows` returns `BlobShadows`, a table of generational `BlobId`s a game places under anything (`add`, `set_position`, `set`, `remove`). Each frame `prepare` lists every blob, culls it per view that is not a shadow view by its box's sphere and by `r.char.blob_shadow_distance_m` (fading over its last tenth), and writes 32-byte records relative to the scene origin; `build` adds `char.blob_mask` (inside faces of one box a blob, no depth test, into the render-size `R8Unorm` `char.blob_mask` with a max blend) and `char.blob_apply` (a full-screen multiply of `gbuffer.albedo`'s colour by `1 − mask`, alpha kept) at `MaterialResolve`, only for a view with a record. `blob_coverage` is the CPU twin. `r.char.blob_shadows` and `r.char.blob_shadow_distance_m` are live, and `blob_listed` and `blob_drawn` count once a blob was listed (`blob_stats`). Measured on lavapipe: every floor pixel under a member, two overlapping blobs and a game blob is the bare floor darkened by the twin within one sRGB step; pixels the twin leaves at 0 are bit-identical; a wall through a blob and a floor out of its reach are unchanged; a frame with no blob drawn, or the setting off, adds no pass and equals the frame without blobs byte for byte; a pedestrian promoted and demoted every 3 frames over 18 frames keeps the same darkening; a body out of view whose blob is in view still draws it; a 1,000-member street under a 200 cap keeps every form, stat and batch with blobs on, and draws 548 blob records (about 38 ms a frame without blobs and 58 ms with them on lavapipe at 640 × 360; real-GPU cost is a person check, VER-23). All of it holds under `EUC_RHI_WEB_PROFILE`. Differences from the ruling's sketch: `BlobShadow` derives no `Reflect` or serde (the crate derives neither on its other value types); the feature declares no new resource uses, so its passes run after the G-buffer by insertion point and the feature order is unchanged. Two pipelines (`char.blob_mask`, `char.blob_apply`) and two layouts are new; no existing pipeline changes. Still to do: tier values for the two settings, a person's call (`reviews/p5/feedback17-ruling.md` R7).

**Done (crowd map shadows setting, CHAR-38, in review).** `r.char.crowd_cast_shadows` (live, on by default) off drops every crowd body and crowd impostor out of the renderer's shadow views and lighting's maps, whatever its own `cast_shadow`: `shadow_stats().casting` is 0, `char.crowd_shadow` is not added, the map hook's crowd runs are empty and impostor members are grouped with `CROWD_GROUP_NO_SHADOW`. `Crowds::cast_shadow` still returns the member's own flag, and a promoted pedestrian is a character and still casts. Back on, the shadows, casting count and group keys are CHAR-25's exactly (measured on lavapipe and under the web profile). For cheap builds, pair it with a blob shadow on the crowd mesh (CHAR-37).

**Done (part colour maps, CHAR-39, in review).** `Characters::set_part_maps(id, part, Option<PartMaps>)` gives a part (0 is the character's own) a base-colour, a metallic-roughness and an emissive texture (`PartMaps`, each optional; an empty set is none; the textures stay the game's), refusing an unknown character and then a part past its mesh's parts; `part_maps` reads them back. They follow `euc_materials`' standard material (glTF): the colour texel multiplies the base colour and tint, the metal-rough texel's G the roughness and B the metallic, and the emissive texel the material's emissive, with the instance emission added after; upload colour and emissive as sRGB and metal-rough as linear. `char.gbuffer` and `char.translucent` sample the three before any branch with the normal map's sampler and apply them right after the G-buffer texel is written (so the skin curvature and the eye still overwrite their channels and see the mapped albedo), each only when its bit (1, 2 or 3 of the normal map's flags word) is set, so a part without a map draws bit for bit as before. Group 3 of `char.normal_map` and `char.crowd_cut` gains bindings 4 to 6, which crowds and map casters fill with the white stand-in: every pipeline on those layouts is re-cooked. `apply_part_maps` is the CPU twin. Measured on lavapipe: a checker's colours, the roughness, metallic and emissive within the twin's tolerance, unmapped parts, cleared maps and white maps byte-identical to the plain frame, and the `character_color_mapped.png` golden; CHAR-16's and CHAR-20's goldens are unchanged. Limits: the first UV set only, no occlusion map, no `KHR_texture_transform`, colour alpha not read (give a masked or blended material the same texture as its `PartCoverage`). CHAR-23 turns this and CHAR-40 into shims when materials carry textures. Ruling: `reviews/p5/char23-colour-ruling.md`.

**Done (crowd part colour maps, CHAR-40, in review).** `Crowds::set_part_maps(mesh, part, Option<PartMaps>)` and `part_maps` hold CHAR-39's maps per crowd mesh part (refusing an unknown mesh, then a part past its parts; an empty set is none). Every outfit of the part shares them, and the outfit's material factors and the look's tint multiply them. A mapped part draws in `char.crowd`'s G-buffer through its 16-byte record in `char.crowd_cuts` (CHAR-35's, now `vec4<u32>`: `.x` the cutoff's bits, `.y` the map bits) and the record-reading vertex stage, with the maps in group 3; shadow and map draws of uncut parts keep their pipelines. A promoted pedestrian's character takes the mesh's maps on its matching parts while it wears the look, and a change on the mesh reaches it on the next frame. Measured on lavapipe: a mapped crowd card matches its mapped character twin to 2 channel steps in every G-buffer channel, with and without a cut; cleared and white maps leave the crowd's bytes unchanged; promotion changes no card pixel. For impostors, pass the same colour texels as the bake's `BakeMaterial::base_color_texture`.

**Built, in review (a lighter mesh per LOD, CHAR-36).** `Characters::set_mesh_lods(mesh, CharacterLods { near, crowd })` gives a mesh's characters a lighter mesh at the near and the crowd LOD, on the same skeleton; a missing one is the next finer, and the impostor LOD draws the crowd one until impostors exist. A `CharacterLodMesh` may list, for each of its submeshes, the part of the character's own mesh it stands for, so a LOD can drop or merge parts and keep their materials, coverage and profiles. The character keeps its instance, pose, tint, fade and profiles through every LOD, a swap is no motion, and morph weights reach a LOD's targets by name. A character of a mesh with LODs holds room in `geo.skinned` only for the mesh it is drawn from (geometry's `Skinning::set_source`, `release` and `add_released`), and characters of one mesh share its morph deltas. `r.char.near_cap` (live, 56) bounds what a horde around the camera costs, which the distances alone do not. A character takes a finer LOD only `LOD_HYSTERESIS` (10%) inside its edge, so by default it returns at 7.3, 22.7 and 72.7 m. Every LOD is still skinned in the character's own pose. Tests: `tests/mesh_lods.rs`, and `a_horde_at_the_camera_overflows_to_the_crowd` and `a_character_on_an_edge_does_not_flicker` in `lod.rs`.

**Built, in review (garments, CHAR-11).** One submesh of a character can be drawn where a `ClothSim` put it while the rest skins as before. `Characters::cloth_part(mesh, data, part)` checks the submesh (one run of vertices, shared with no other submesh, at most `MAX_CLOTH_VERTICES`) and gives a `ClothPart`; `CharacterCloth::new` makes the simulation from it, a `CharacterClothDesc` (the anchor joint, the pinned vertices, the cloth's values) and a `ClothPose` (the entity's transform and the tick's palette rows). The caller steps it once a tick, after the rigid step, with `step`, or `hold`, `teleport` or `reset`. Pins are skinned on the CPU with the tick's palette and are drawn exactly there; the pins at one place follow the first of them named, so a seam stays closed. A refused step, teleport or reset holds the last tick's shape. Drawn positions are kept in the character's model space for the last two ticks and blended at `TickAlpha`, so a `VisualOffset`, an origin move and distance from the world's origin change nothing. A `CharacterCloth` component beside `SkinnedCharacter` is drawn by extraction; `Characters::set_cloth` does the same for a handle. Normals are rebuilt each frame on the CPU, area-weighted over the vertices at one place whose authored normals point the same way, and tangents from the UV gradient, so hard edges inside a garment become smooth. Motion vectors come from the positions drawn in the frame before, and are the rigid motion only when the garment was not drawn then. The garment is drawn at the `Hero` and `Near` LODs and from the mesh it was made from; otherwise, for positions that do not fit or are not finite, and when a `SkinningFeature` sharing the pass was added before `CharacterFeature`, the whole mesh is skinned that frame and `Characters::cloth_stats` counts it. A crowd member (an entity with a `CrowdFrame`) has no garment: demotion drops it with the character, and the first frame after promotion draws it again with no motion of its own. Its bounds join the character's, so a cape outside the authored bounds is seen and cast. Tests: `tests/cloth.rs` and `tests/cloth_alloc.rs`. Limit: one garment a character.

**Built, in review (garments driven by animation, CHAR-41).** `euc_client::install_character_cloth` adds `client.character_cloth` to `Tick`, after animation's last system. It steps the `CharacterCloth` of every entity that also has a `SkinnedCharacter` and a `Pose` from a graph or a motion matcher, from the tick's own pose (`CharacterPose` is a frame's, between two ticks), against the capsules of its `ClothBody` (`from_ragdoll` takes a `RagdollRig`'s), in the world's `WindField` times the body's `wind_share`, at the quality a `ClothQualityFeed` holds, one job a garment. `wear_garment` dresses an entity. `Characters::cloth_uses` says which garments the last prepared frame could draw: the others are carried with their pins on the body and not simulated, and one no frame has drawn yet is stepped. A snap, a move over 16 m, a tick missed (a crowd member) or a refused tick carries the garment before the next step. A refused garment holds and the rest go on; `CharacterClothStats` counts them. The bridge that writes `CharacterPose` now also poses characters a motion matcher drives without a graph. Nothing here runs on a server or reaches a hash or snapshot. Tests: `euc_client`'s `tests/character_cloth.rs` and `tests/character_cloth_alloc.rs`. Limits: the ground and walls do not hold a garment, one that comes back into view starts from the shape it left with, and nothing limits how many step in a tick.

**Built (cloth sheen, CHAR-44, in review).** `Characters::set_part_sheen` gives any part a `ClothSheen`, the pale edge of wool, felt and velvet, drawn with shading model 5 (`crate::sheen`); a material graph with `shading_model` 5 draws the same with its metallic output as the amount. It never returns more light than arrives where the standard model does not. Isotropic cloth sheen is built; the anisotropic part of Goals item 12 is CHAR-49, and area lights, the sky and bounced light are CHAR-50.

**Built (a look for each part of an entity's character, CHAR-47, in review).** `CharacterParts`, beside a `SkinnedCharacter`, holds a `PartLook` (material, maps, coverage, sheen) for each submesh. The feature applies it when the character is spawned and when it changes, through the calls the handle has. A crowd look wins over it. What is not valid is left out, and an unchanged component costs a pointer compare.

**Built (garments an artist authors, CHAR-43, in review).** `euc_client::GarmentDef` reads a `<name>.garment.ron` beside the model: the garment's material, its anchor joint, its pins by painted colour or by joint weights, the cloth's values, a sheen, and the body's capsules. `bind` finds it in the `SceneIr` as loaded, loose or cooked, and gives what `wear_garment` and `PartLook` take. No vertex number is in the file, since the cook renumbers them. It needs no GPU, and each refusal names the field, joint, material or vertex. The cook does not check the file against its model: a game's test does.

**Built (garments on lighter meshes, CHAR-42, in review).** `Characters::cloth_part_with_lods` names the garment's submesh in the character's lighter meshes (CHAR-36), and a near character keeps its simulated garment there. There is one simulation, the full mesh's: each place of a lighter garment is bound once, in the bind pose, to the nearest point of the full garment's triangles that face its way, and what is left over turns with the triangle. A change of mesh is no motion. A vertex farther off than a tenth of the garment's radius is refused by name. `GarmentDef::lods` names them in the file.

**Built (garments ease into the skinned mesh, CHAR-48, in review).** From 0.8 to 0.9 of the distance at which the LOD table takes a character out of the near LOD, its garment goes smoothly from the simulated shape to the skinned one (`CharacterLodChain::cloth_share`), and past that it is not simulated. The table, the caps and the hysteresis are unchanged; a character the caps push out of the near LOD still cuts. The pins are skinned with the character's own method, linear or dual quaternion, on the CPU (`euc_geometry::skin_vertex_rows`), so a collar stays on the shoulders.

**Still to do.** The hero screen-space subsurface blur (CHAR-09) and skin transmission, occlusion culling of characters, impostors for single characters, a crowd switch fade timed in seconds rather than frames, a fade for crowd members that spawn or enter the view past the cap, crowd impostors' shadows in the client's lighting maps (CHAR-30, after GEOM-34), translucent crowd parts, a tint per crowd part, a crowd part coverage per outfit rather than per mesh part, skin on a part other than a mesh's first (characters and crowds), skin shading on crowd impostors, crowd members in the skin family conflict report, variant hair cards and face presets (CHAR-34), outfit roughness and metallic on crowd impostors without their own bake, a fade for crowd shadows, a cap on out-of-view casting bodies, crowd atlases in the cook (CHAR-27), `r.char.animtex` off, packed-half palettes, crowd clip fades blended in pose space, a zero-allocation crowd extract, hair, sparse shared blendshape deltas and wrinkle maps, the `r.char.*` settings other than `r.char.debug_view`, `r.char.lod_distances_m`, `r.char.hero_cap`, `r.char.lod2_cap`, `r.char.crowd_fade_pct`, `r.char.lod2_cap_margin_pct` and `r.char.crowd_switch_frames` (each waits for the LOD, strand or subsurface work it controls), and the `char.*` surface.

**Part materials (CHAR-19, done).** `Characters::spawn_parts` and `set_part_materials` give a character one material per submesh of its mesh (REND-37): the mesh is skinned once and each part draws from the skinned vertices with its own material; the skin, eye, teeth and normal-map profiles apply to the first part. Since CHAR-22 a character's later parts are parts of its instance's GPU-scene model (REND-38's `GpuScene::spawn_part`): they share its transform, previous transform, overrides (tints, emission, the debug view's colours) and joint palette, so `set_transform` and `teleport` are one scene call and one uploaded transform whatever the part count, and a snap is no motion for every part. Every part draws through the opaque path whatever its material's domain, so translucent and alpha-cut part materials draw opaque until CHAR-20.

**Part domains (CHAR-20, done).** Each part draws by its material's domain (`euc_char_render::parts`), still from the one skinned copy. A part whose GPU scene material has `MATERIAL_FLAG_TRANSLUCENT` (as a translucent `euc_materials` material sets it) draws neither into the G-buffer nor into shadows: its triangles go into the renderer's translucency queue (`TranslucentQueue`, source `char.translucent`), sorted back to front with the scene's other translucent surfaces by the character's posed bounding sphere, and are shaded by `char.translucent` (back faces first for a two-sided material) with the renderer's `translucent_shade` through the forward-lighting contract (group 2 is `translucent_layout_desc`: the character's visible list at binding 0, forward light, fog and captures at 2..=12 and 16..=19), as the default translucent material is: the material entry's base colour, roughness, metallic and emission, the tint, and an opacity of base alpha × tint alpha × coverage alpha × (1 − fade). A part given a `PartCoverage` with a cutoff above 0 (`Characters::set_part_coverage`, any part, the first included) is alpha-cut: `char.gbuffer` drops its pixels whose opacity (base alpha × tint alpha × the coverage texture's alpha) is below the cutoff, and shadow views draw it with `char.depth_cut`, which drops the same pixels. Like the normal map, the coverage texture belongs to the character, since the scene's materials name no textures; the app passes the texture and cutoff the part's material names. An opaque or alpha-cut part with a two-sided material (`MATERIAL_FLAG_TWO_SIDED`) is drawn from both sides by `char.gbuffer.two_sided`, its normal turned to the camera (CHAR-51, in review); crowd bodies draw one side (CHAR-52). `Characters::part_domain` reports a part's domain and `part_domain`/`part_opacity` are the CPU rules. Limits: the translucent parts of one character sort by its one sphere (parts tie-broken by instance id), so two translucent parts of one character do not sort against each other; translucent parts get no profiles, decals or motion vectors; the coverage texture's colour is not used. Lighting's own shadow maps skipped characters until CHAR-21, below.

**Casters in lighting's maps (CHAR-21, done).** Characters cast into lighting's sun cascades and spot and point maps through geometry's `MapCasters` hook (WPART-31): `CharacterFeature::casters` returns it for `LightingFeature::with_casters`, and `euc_client` registers it. Each frame the feature publishes its casting draws (every part that is not translucent of a character with `cast_shadow` that geometry skinned this frame, with the character's posed sphere). Lighting calls the hook once a view; each draw is culled per map by that sphere and recorded in the map's depth pass. Opaque parts use `char.map_depth` and alpha-cut parts `char.map_depth_cut`, which drops the same pixels as `char.depth_cut`. Both are the renderer-shadow-view pipelines with the renderer's shadow raster bias, and they read the character's own visible list from `geo.skinned`. The hook names `geo.skinned` in `MapCasterDraws::reads`, so lighting's map passes run after `geo.skin`. A character that no view sees but that touches one of last frame's maps counts as seen, so it is skinned and casts a frame after it enters the map. With no hook, or a character that does not cast, the maps are bit-identical. The fade does not reach these shadows either. Tests: `tests/map_shadows.rs`.

**Built (crowd bounds, CHAR-46, review).** `Crowds::add_mesh_with_bounds` takes the sphere the crowd's animation stays in.

## Purpose and scope

Characters are the pixels players judge the engine by: skin, eyes, teeth, hair, cloth and a city
full of people. This module owns the character shading models, the groom and facial assets, the
LOD chain from strand hair down to impostors, and the crowd batches that draw thousands of
pedestrians without putting every one of them through hero skinning.

Pose computation stays in [animation](../simulation/animation.md). Cluster skinning of hero meshes
stays in [geometry](geometry.md). This crate decides which representation each character uses and
registers the shading models that evaluate it.

**In scope**

- Skin shading: diffusion profiles, screen-space subsurface blur for heroes, pre-integrated skin for everyone else.
- Eyes (cornea, iris, sclera) and teeth as separate shading models.
- Strand hair and fur, with a LOD chain to clustered strands, cards and impostors.
- Facial blendshapes and wrinkle maps driven by animation weights.
- Cloth *rendering*: tangent-frame update and a cloth shading model from simulated positions. Simulation is [physics](../simulation/physics.md) `ClothSim`.
- `CharacterLodChain` and `CrowdRenderBatch`: GPU skinning from animation textures, plus impostors, for population and for the P6 150-participant session.
- `SkinProfile` and `HairAsset` authoring data, cooked by a `Processor` in this crate.

**Out of scope (owned elsewhere)**

- Skeletal pose, graphs, IK, facial weight computation, lipsync curves: [animation](../simulation/animation.md).
- Cloth, soft-body and ragdoll simulation: [physics](../simulation/physics.md).
- Deformed cluster buffers, HZB culling, meshlet pages, generic imposter quads: [geometry](geometry.md). This crate selects that path for heroes; geometry's imposter processor (the only imposter baker) bakes character imposter atlases from this crate's LOD2 meshes.
- BSDF slab algebra, shader compiler, material graphs: [materials-shaders](materials-shaders.md). This crate registers `ShadingModel`s.
- Who spawns pedestrians and at which tier: [population](../game-ai/population.md). This crate reads `PopulationMember` and appearance seeds from ECS.
- Direct lighting, shadows, GI: [lighting-gi](lighting-gi.md), which gets skin transmission through the skin `ShadingModel`, not a crate edge back to us.

## What to build

1. **`CharacterFeature`**: a `RenderFeature` that extracts characters, classifies LOD, and inserts skin, hair and crowd passes at `MaterialResolve` and `Translucency`.
2. **`SkinProfile`**: per-character diffusion profile (RGB mean free path in mm, albedo, roughness, lobe weights). One profile per instance, not per material graph.
3. **Hero subsurface pass**: separable screen-space blur (Jimenez et al., "Separable Subsurface Scattering", 2015) masked to `ShadingModelId` skin, six samples per axis, heroes only.
4. **Pre-integrated skin**: Penner lookup (curvature × N·L) for LOD1 and crowds, so mid-range characters pay no extra blur pass.
5. **Eye model**: two-layer shading (sclera/iris under a thin refractive cornea), pupil dilation parameter, parallax iris. No ray-marched caustics; a single analytic highlight.
6. **Teeth model**: thin subsurface lobe plus a wrapped specular, same G-buffer path as skin with a different profile.
   Resolution (delegated review, 2026-10-26): teeth are their own model (id 3), with an energy-normalised wrapped diffuse as the thin subsurface lobe and the dielectric GGX; they do not take the skin path.
7. **`HairAsset`**: strand groom (root/tip, width, colour, tangent), scalp binding to a `Skeleton`, and cooked LOD: full strands, clustered strands, cards.
8. **Strand raster**: expanded ribbon or mesh-shader segments for LOD0 hair; depth pre-pass then lighting with the Marschner fibre BSDF approximated by Chiang et al. 2016 ("A Practical and Controllable Hair and Fur Model").
9. **Fur**: same asset type with shorter strands and a card LOD biased to the shell; no separate fur system.
10. **Wrinkle maps**: up to four normal/AO masks blended by facial-region weights that animation writes next to blendshape weights.
11. **Blendshape routing**: copy sparse weights onto `SkinnedMesh.blendshape_weights` for the geometry path, and into the crowd vertex shader for animation-texture characters that still show a face.
12. **Cloth shading**: draw one submesh from `ClothSim::positions()`, which returns `(WorldPos, &[Vec3])` (an origin plus origin-relative positions in authored vertex order, no normals), given to geometry each frame through `Skinning::set_deformed`; rebuild normals from those positions (area-weighted face normals over the cloth mesh's triangles), and register a cloth `ShadingModel` (anisotropic sheen). No constraint solver here.
13. **`CharacterLodChain`**: per-asset distances and triangle/strand budgets for LOD0 hero, LOD1 near mesh, LOD2 animation-texture, LOD3 impostor.
14. **`CrowdRenderBatch`**: instances grouped by mesh and animation-texture atlas. Each instance stores clip id, phase and appearance seed. Vertex shader skins from a bone-matrix texture (one row per clip frame).
15. **Crowd impostors**: octahedral atlases baked by geometry's imposter processor from the LOD2 mesh, used for `PopTier::Minimal` and for characters beyond the impostor distance.
16. **Appearance variants**: seed → palette, outfit material instance, hair card set and face blendshape preset. Tables are assets; this crate does not generate meshes.
17. **P6 player policy**: in competitive mode, at most 16 characters on LOD0/LOD1; the other players in a 150-participant session use LOD2. Strands and the SSS blur are disabled.
18. **Cook processors**: groom compression, card bake, animation-texture bake from cooked clips, skin LUT (imposter atlases come from geometry). Registered with [asset-pipeline](../assets/asset-pipeline.md).
19. **Debug views**: LOD colour, strand count, batch id, profile id. Metrics under `euc.char.*`.
20. **Agent surface**: set LOD overrides, dump batch stats, capture a character golden, validate a groom (see Agent surface).

## How it works

### LOD selection

Population tiers and render LODs are different axes. A Reduced-tier pedestrian 8 m from the camera
can still be LOD1; a Minimal-tier pedestrian is never higher than LOD3. Distances are camera-relative
and use the same streaming sources as population.

```text
PopTier \ distance     0–8 m     8–25 m      25–80 m        > 80 m
Active (full brain)    LOD0*     LOD1        LOD2           LOD3
Reduced                LOD1      LOD2        LOD2           LOD3
Minimal                LOD3      LOD3        LOD3           LOD3
Player (any mode)      LOD0      LOD0        LOD1           LOD2
* LOD0 cap: 8 characters (1 in competitive). Overflow drops to LOD1.
  LOD0 and LOD1 together: 64. Overflow drops to LOD2, farthest first, players last.
```

P5 (v2) budgets inside that table, for 1,000 active pedestrians: about 32 LOD0/LOD1 on the GPU
skinning path, about 200 LOD2 bodies skinned from animation textures, the rest impostors. P7
(v3) doubles the city (2,000 pedestrians) and raises the LOD2 cap to 400. Only LOD0/LOD1 (about
64) use the GPU skinning path; the rest skin from animation textures or draw as impostors. The
800 active vehicles at P7 are not characters; occupants use the same chain and count against the
LOD caps.

Crowd bodies and their impostors (CHAR-28): an Active or Reduced crowd member past the impostor
distance is drawn as both forms over a band `r.char.crowd_fade_pct` of that distance wide, split
pixel by pixel by the renderer's screen door as geometry's instances are, and casts as its body
until it leaves the band. A body keeps its place under `r.char.lod2_cap` until a member
`r.char.lod2_cap_margin_pct` nearer needs it. Neither changes the table. A member the cap turns, or whose tier makes it an impostor, dissolves the same way over
`r.char.crowd_switch_frames` frames, and a body coming in under the cap waits as its impostor
until one going out has faded, so the cap stays a hard count (CHAR-31).

```mermaid
flowchart LR
    ECS[Extract: Pose palette, blendshapes,<br/>PopulationMember, seed] --> CLS[LOD classify]
    CLS -->|LOD0-1| GEO[geometry SkinnedMesh<br/>cluster skinning]
    CLS -->|LOD2| CRB[CrowdRenderBatch<br/>bone-texture skinning]
    CLS -->|LOD3| IMP[Impostor quad<br/>geometry imposter path]
    GEO --> SM[ShadingModel: skin, eye, teeth, cloth]
    CRB --> PI[Pre-integrated skin + hair cards]
    SM --> SSS[Separable SSS blur<br/>heroes only]
    HAIR[HairAsset strands] --> SSS
```

### Skin

Hero skin writes a thin G-buffer plus a scatter amount. After lighting, a separable blur
(Jimenez 2015) gathers `lit_hdr` along a kernel scaled by the `SkinProfile` mean free path in
world units, converted to pixels with the camera. The kernel is albedo-modulated (Burley
diffusion profile, Christensen and Burley, "Approximate Reflectance Profiles for Efficient
Subsurface Scattering", SIGGRAPH 2015) so the blur does not wash out shadow edges: samples are
rejected when the depth difference exceeds 2 cm. LOD1 and LOD2 skip this pass and use a
pre-integrated lookup (Penner) stored in a 256×256 LUT per profile family (at most 16 families
resident).

**G-buffer layout (CHAR-02).** Skin is shading model 1. Its model word in `gbuffer.emissive`
alpha holds the family in param bits 0..3 (the LUT layer) and 0 in bits 4..6, reserved for
CHAR-09. The metallic slot `gbuffer.normal.w` holds `clamp(curvature_inv_m /
SKIN_CURVATURE_MAX_INV_M, 0, 1)`; roughness and the normal keep their places. One constant,
`SKIN_CURVATURE_MAX_INV_M = 400` (a 2.5 mm radius, the smallest at ears and nostrils), is shared
by the encoder, the LUT's curvature axis and the evaluator; changing it is a LUT format change,
not a setting.

**G-buffer layout (CHAR-03).** Eye is model 2: param bits 0..6 are written 0 and reserved, the
metallic slot holds the iris mask (`uses_metallic_slot`), and the draw writes the iris albedo
with parallax applied. Teeth are model 3: param bits 0..3 hold the translucency (`w = p / 30`,
0 to 0.5), bits 4..6 are written 0, and the slot keeps the material's metallic
(`uses_metallic_slot: false`).

### Hair

LOD0 expands strands on the GPU (mesh shader when the device reports it, else a compute expand
into a transient ribbon buffer capped at 2 M segments per frame). Lighting is the Chiang 2016
practical model: longitudinal and azimuthal lobes R, TT, TRT with artist-facing roughness and
tint, not a path-traced Marschner integral. LOD1 draws clustered strands (cook-time, about 1/8
the count). LOD2/3 use cards and the imposter atlas. Fur never takes LOD0 strands beyond 20 cm
from the camera; past that it is cards.

### Crowds

Animation textures are bone palettes, not vertex animation textures. Cook samples a clip at 30 Hz,
stores each frame's `Mat3x4` palette in a row of an `RGBA32Float` (or packed half) texture, and
the instance carries `clip_id` and `phase`. The vertex shader skins with four influences. That
avoids geometry's per-cluster deformed buffers, which is what keeps geometry's mixed-LOD skinning
budget honest: only LOD0/LOD1 enter `SkinnedMesh`.

Appearance seed (population's per-agent `seed`) picks a row in the archetype's variant table:
albedo tint, outfit `MaterialInstance`, card groom, and a face preset index. The same seed is
used if the agent is later promoted to a full mesh, so identity does not pop.

#### Blob shadows

A crowd mesh, a character or a point a game places can carry a blob shadow: a soft round disc
darkening the ground under it (CHAR-37). It needs no light and no shadow map, so it grounds a
crowd in shade, at night, past the shadow distance and as impostors, at the cost of one box a
blob. Two passes run at `MaterialResolve`, after the G-buffer is complete and before lighting:
`char.blob_mask` draws each blob's box (inside faces, no depth test) into a render-size `R8Unorm`
mask with a max blend, so overlapping blobs darken once; each fragment rebuilds the world point
from depth and writes `strength × disc × height × facing`, where `disc` is the soft disc's
`1 − smoothstep(0, 1, d)`, `height` falls linearly to nothing `below_m` under the centre and
`above_m` over it, and `facing` is `smoothstep(0.2, 0.5, n·up)`, so walls and the sides of bodies
are untouched. `char.blob_apply` then multiplies the base colour by `1 − mask`, so the blob dims
direct and indirect light alike. The centre is the feet: the model transform's translation.
Blobs are culled per view by their own box, not the body's, and by
`r.char.blob_shadow_distance_m`, fading over its last tenth. A view with no blob adds no pass. A
member's blob comes from its crowd mesh in every form, and a promoted pedestrian's character
takes the same one unless its entity has its own `CharacterBlobShadow`.

### Frame placement

Extract runs in the render extract schedule (read-only ECS). Classification and batch build are
CPU jobs on `TaskPriority::High`, target ≤ 0.2 ms. GPU order inside the frame graph: geometry
skinning of LOD0/1, crowd skinning is in the vertex shader (no extra pass), visibility buffer,
material resolve (shading models), lighting, SSS blur, then hair translucency and impostor
composite with the rest of the opaque/translucent stack. No character work allocates per frame;
batches grow from a frame arena.

## Public API sketch

Signatures only. Canonical names: `HairAsset`, `SkinProfile`, `CrowdRenderBatch`, `CharacterLodChain`.

```rust
use euc_materials::{MaterialInstance, ShadingModel, ShadingModelId};
use euc_renderer::MaterialId;                // renderer-owned GPU table index

/// Diffusion profile. Lengths are millimetres inside the asset, metres at runtime.
#[derive(Clone, Debug, Reflect)]
pub struct SkinProfile {
    pub id: AssetId,
    pub mean_free_path_mm: [f32; 3],       // RGB
    pub albedo: [f32; 3],
    pub roughness: f32,
    pub transmission: [f32; 3],            // reaches lighting through the skin ShadingModel's G-buffer bytes
    pub family: u8,                        // LUT family, 0..16
}

/// Groom plus its cooked LODs. Fur uses the same type (`kind = Fur`).
#[derive(Clone, Debug, Reflect)]
pub struct HairAsset {
    pub id: AssetId,
    pub skeleton: AssetRef<SkeletonBinding>,
    pub kind: HairKind,                    // Hair | Fur
    pub strands: AssetRef<StrandBuffer>,   // LOD0, absent for card-only assets
    pub clusters: AssetRef<StrandBuffer>,  // LOD1
    pub cards: AssetRef<CardMesh>,
    pub shading: AssetRef<MaterialInstance>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum CharacterLod { Hero, Near, AnimTexture, Impostor }

#[derive(Clone, Debug, Reflect)]
pub struct CharacterLodChain {
    pub mesh: AssetId,                     // cluster mesh for Hero and Near
    pub crowd_mesh: AssetId,               // low mesh bound to the animation texture
    pub hair: Option<AssetRef<HairAsset>>,
    pub skin: AssetRef<SkinProfile>,
    pub impostor: AssetId,
    /// Camera distance in metres where the *next* LOD begins: [Near, AnimTexture, Impostor].
    pub distances_m: [f32; 3],
    pub max_strands: u32,
}

/// One draw of many people who share a mesh and a bone-texture atlas.
#[derive(Clone, Debug)]
pub struct CrowdRenderBatch {
    pub mesh: AssetId,
    pub anim_texture: AssetId,
    pub material: MaterialId,
    pub instances: Vec<CrowdInstance>,     // built into a GPU buffer; CPU vec is frame-arena
}

#[derive(Clone, Copy, Debug)]
pub struct CrowdInstance {
    pub entity: Entity,
    pub clip: u16,
    pub phase: f32,                        // 0..1, from animation
    pub seed: u64,
    pub palette: u16,
}

/// Registered at startup. Ids must fit in the 4-bit G-buffer field (materials-shaders).
pub fn shading_models() -> Vec<Box<dyn ShadingModel>>; // skin, eye, teeth, hair, cloth

pub struct CharacterFeature { /* lod chains, batches, profiles */ }
impl RenderFeature for CharacterFeature { /* extract, prepare, build_passes */ }

impl CharacterFeature {
    pub fn classify(&self, q: &CharacterQuery) -> CharacterLod;
    pub fn batches(&self) -> &[CrowdRenderBatch];
}

#[derive(thiserror::Error, Debug)]
pub enum CharacterError {
    #[error("lod chain {0:?} missing a cooked representation")]
    IncompleteChain(AssetId),
    #[error("strand budget exceeded: {count} > {budget}")]
    StrandBudget { count: u32, budget: u32 },
    #[error("shading model id {0} out of 4-bit range")]
    BadShadingModel(u8),
}
```

`SkeletonBinding` is a bone-name map into animation's `Skeleton`, stored as data so this crate
does not link `euc_animation`. `CharacterQuery` is the extract view: entity, world position,
`PopulationMember.tier` when present, distance to camera, and whether the pawn is a player.

## Data formats and schemas

- **`SkinProfile` (`.mskin`, RON)**: mean free path, albedo, roughness, transmission, family id.
  Cook bakes a 256×256 pre-integrated LUT (`RGBA16Float`) shared by family.
- **Strand buffer (`.mstrand`)**: `{magic "MSTR", version u16, strand_count u32, points_per_strand u8}`,
  then interleaved `pos: f16×3, width: f16, tangent: octahedral u32` in scalp order. GDeflate in
  the package. Hard cap 100k strands authored, 30k at LOD0 runtime, 4k clusters at LOD1.
- **Cards**: a `ClusterMesh` plus UV regions into a hair atlas (BC7 albedo, BC5 tangent).
- **Animation texture (`.manimtex`)**: header `{clips: u16, frames: u16, bones: u16, format}`, then
  a packed palette per `(clip, frame)`. Baked by sampling animation's cooked `AnimClip` layout
  (see that module) at 30 Hz. Resident budget 32 MB.
  Built (CHAR-07): v1 is, little-endian, magic `MATX`, version `u16` 1, format `u16` 0
  (`Rgba32Float`, three texels a joint), `joints u16`, `clips u16`, `rows u32` (the bind row
  included), `bake_hz f32`, 4 zero bytes; then `clips` 24-byte entries (`key u64`,
  `first_row u32`, `frames u16`, 2 zero bytes, `duration_s f32`, 4 zero bytes); then
  `rows × joints × 12` `f32`. One encoding: `AnimTexture::from_bytes` refuses anything else and
  never panics. `euc_client::bake_crowd_atlas` makes it at load; the cook is CHAR-27.
- **Variant table (RON)**: `seed → {tint, outfit: AssetRef<MaterialInstance>, hair, face_preset}`.
  At most 256 variants per archetype. Built (CHAR-26): v1 is `(version: 1, outfits: [names],
  variants: [(outfit, tint)])`, 1 to 256 of each, linear tints in 0..=1, unknown fields refused,
  one canonical writer (`CrowdVariantTable`); `hair` and `face_preset` wait for CHAR-34. The row
  is `appearance_variant(seed, rows)`, a salted jump consistent hash.
- **Garment (`<name>.garment.ron`, RON)**: built (CHAR-43), v1: `(version: 1, mesh, material, anchor,
  pinned: Painted(channel, over) or Weighted(joints, over), cloth: (ClothDesc's values), sheen,
  body: [(joint, end, radius)], lods: [(mesh, material)])`. `mesh`, `cloth`, `sheen`, `body` and
  `lods` may be left out; unknown fields
  are refused. It cooks as RON data, and the painted colours are the mesh's `COLOR_0`.
- **Wrinkle set**: four `Texture2D` masks plus a `u8` region per blendshape channel.
- **CVars owned**: `r.char.lod_distances_m` ([8, 25, 80]), `r.char.hero_cap` (8; 1 when
  `r.char.competitive` is set), `r.char.near_cap` (56), `r.char.lod2_cap` (200 at P5, 400 at P7), `r.char.sss` (true; forced
  false in competitive), `r.char.strands` (true; false in competitive), `r.char.max_segments`
  (2_000_000), `r.char.animtex` (true).


## Integration points

| Module | Character rendering consumes | Character rendering provides |
|---|---|---|
| [renderer](renderer.md) | `RenderGraph`, `PassBuilder`, `RenderFeature`, `View`, `GpuScene` extension columns, `FrameContext` | `CharacterFeature`; crowd instance buffers as extension columns |
| [geometry](geometry.md) | `SkinnedMesh`, cluster skinning, deformed buffers, `Skinning::set_deformed` and `set_extra_bounds`, imposter processor and quad path, `MeshletProcessor` output; group tints for crowd variants (`Impostors::set_tint`, CHAR-26) | LOD0/1 submissions; LOD2 meshes for character imposters; crowd impostors placed as groups in geometry's `Impostors` table (scope `CROWD_IMPOSTOR_SCOPE`, CHAR-08; their groups cast as their members do, CHAR-25); blendshape weights copied onto `SkinnedMesh`; a garment's deformed vertices |
| [materials-shaders](materials-shaders.md) | `ShadingModel`, `Material`, `MaterialInstance`, `MaterialDomain::Surface` and hair `Custom` domain | Skin, eye, teeth, hair and cloth shading-model modules |
| [lighting-gi](lighting-gi.md) | Shadow terms, GI, `lit_hdr` (SSS gathers after lighting) | Skin transmission, encoded by the skin `ShadingModel` (no edge back); characters and crowd bodies as casters in lighting's maps through geometry's `MapCasters` hook (CHAR-21, CHAR-25) |
| [animation](../simulation/animation.md) | Cooked `AnimClip` bytes, extract `SkinningPalette`, facial weights, crowd `phase` (built: `PhaseOnly::clip_key` and `drawn_phase`, read through `euc_client`'s `client.crowd_frames` into `CrowdFrame`, CHAR-07) | No API back; render-only |
| [population](../game-ai/population.md) | `PopulationMember.tier`, agent `seed`, archetype id (ECS only; no crate dependency); the tier reaches extract as a `CharacterTier` component, which `euc_client`'s `client.population_tiers` writes (CHAR-29); the seed reaches `CrowdCharacter::seed`, which a game sets from `PopulationMember::appearance_seed` in its `MemberHooks` (CHAR-26) | `CrowdRenderBatch` built in extract |
| [physics](../simulation/physics.md) | `ClothSim::positions()` → `(WorldPos, &[Vec3])` (L2, a downward edge) | Cloth shading only; normals rebuilt here |
| [asset-pipeline](../assets/asset-pipeline.md) | `Processor`, `CookTarget` | Groom, card, animation-texture and LUT processors |
| [io-streaming](../assets/io-streaming.md) | `StreamHandle`, `ResidencyManager` | Strand page requests |
| [diagnostics](../core/diagnostics.md) | `Metrics`, `BudgetMonitor`, `DebugDraw` | `euc.char.*` spans |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `char.*` commands |

**Interface requests**

- **animation**: keep the cooked `AnimClip` layout stable and documented so the groom/crowd cook can sample it with no crate dependency (`euc_char_render` is not allowed to depend on `euc_animation`; both are L3 and the dependency is not in the spec). Publish extract `SkinningPalette` as contiguous `[Mat3x4]` for LOD0/1.
- **population**: put `appearance_seed: u64` on `PopulationMember` (today `seed` lives on `VirtualAgent` only) so extract can colour a crowd batch after the entity exists. Answered: `PopulationMember::appearance_seed` exists (POP-04); CHAR-26 reads it through `CrowdCharacter::seed`.
- **physics** (answered): `ClothSim::positions()` returns `(WorldPos, &[Vec3])` in authored vertex order with no normals, so this crate rebuilds normals every frame. It gives geometry the vertices in model space with `Skinning::set_deformed`, a push for one frame.
- **geometry**: `bench_crowd_skinning` is the LOD0/LOD1 GPU path only (about 64). Animation-texture crowds stay outside that bench.
- **materials-shaders**: reserve five `ShadingModelId` values (skin, eye, teeth, hair, cloth) inside the 4-bit field, and a `MaterialDomain::Custom` slot for strand lighting.
  Resolution (delegated review, 2026-10-26): skin is id 1 now; the others are assigned with their WPs, and teeth may share the skin layout.
  Resolution (delegated review, 2026-10-26, CHAR-03): eye is id 2 and teeth id 3, each with its own layout; teeth do not share the skin layout, so CHAR-09's skin mask never covers them.
  Resolution (delegated review, 2026-12-27, CHAR-44): cloth is id 5. Id 4 is `euc_materials`' leaf (MAT-25).

## Performance budgets

Console baseline, 1440p internal, flagship city street plus a competitive session. Character GPU
time is *extra* passes (SSS, strands, crowd vertex cost attributed here). Cluster skinning of
LOD0/1 stays inside [geometry](geometry.md)'s ≤ 0.6 ms mixed-LOD skinning budget.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Character feature CPU (extract, classify, batch) | ≤ 0.20 ms | 0.40 ms | Tracy `euc.char.*` |
| SSS blur, ≤ 8 heroes | ≤ 0.40 ms GPU | 0.70 ms | `bench_hero_skin` |
| Strand lighting, 4 grooms × 30k strands | ≤ 0.60 ms GPU | 1.00 ms | `bench_hero_hair` |
| LOD2 bone-texture skinning, P5 cap 200 | ≤ 0.20 ms GPU | 0.40 ms | `bench_crowd_p5` |
| LOD2 bone-texture skinning, P7 (v3) cap 400 | ≤ 0.35 ms GPU | 0.60 ms | `bench_crowd_p7` |
| Impostor quads, P7 remainder of 2,000 pedestrians | ≤ 0.15 ms GPU | 0.30 ms | same |
| Character passes, P5 city (1,000 pedestrians) | ≤ 1.5 ms GPU | 2.0 ms | street soak |
| Character passes, P7 city | ≤ 2.0 ms GPU | 2.5 ms | street soak |
| Competitive 150-participant session, LOD policy on, strands and SSS off | ≤ 0.8 ms GPU | 1.2 ms | `bench_150_characters` |
| Strand memory resident | ≤ 64 MB | 96 MB | `MemTag::Character` |
| Animation textures resident | ≤ 32 MB | 48 MB | same |
| Frame allocations in extract | 0 | 0 | allocation harness |
| LOD pop (hero ↔ crowd) over a 60 s walk | 0 identity pops (seed stable) | 0 | screenshot diff of palette |

Of the 16.6 ms frame (README §2.3), character-specific GPU work stays inside the ≤ 16 ms GPU
budget after geometry (≤ 4 ms) and lighting. Competitive (8.3 ms frame) uses the P6 policy.

## Open-source starting points

Verify current versions at implementation time. Prefer MIT, Apache-2.0, BSD or zlib.

| Library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `meshopt` | latest stable | 0 | Quantise card meshes and imposter quads during cook (already used by geometry) | Not a hair or skin renderer | Keep for card meshes only |
| Intel Embree | latest stable | 0, cook-time only | Bake hair-card visibility during cook | CPU ray tracing; not a runtime dependency | Keep behind the cook feature. Apache-2.0 |
| "Separable Subsurface Scattering" (Jimenez 2015) and Burley diffusion profiles | papers | 2 | Hero SSS kernel and LUT shape | Screen-space only; fails on ears seen edge-on | In-house compute pass. No library ships this inside our render graph |
| Chiang et al. 2016 hair model | paper | 2 | Strand BSDF parameters | Full path-traced version is too slow for 60 fps | In-house analytic lobes in the hair `ShadingModel` |
| Unreal groom / Alembic | interchange | 2 | Authoring interchange via the asset pipeline's Alembic importer | Runtime is not usable (licence and engine lock-in) | Convert to `.mstrand` at cook. Flag: do not link Unreal or Maya runtimes |

No permissive crate covers strand rendering, SSS and crowd bone textures together at this scale.
The runtime is in-house from P2. Embree is cook-only.

## Everything needed to be fully operational

- **Shading-model slots** agreed with materials (five ids) and a strand `MaterialDomain::Custom`.
- **Hero content**: one player body, one face with 52 blendshapes, one groom under 30k strands, eye and teeth materials, a wrinkle set.
- **Crowd content**: one pedestrian archetype with 64 variants, a 2k-triangle crowd mesh, an animation-texture atlas of walk/idle/talk (each ≤ 2 s), an impostor atlas.
- **Preview panel** in world-editor (studio): LOD force, profile sliders, groom stats. Uses the agent surface, no second renderer.
- **Golden captures**: front and rim-light frames of the hero, and a 32-pedestrian street, stored in [verification](../ai-tooling/verification.md) `GoldenStore`.
- **Competitive config**: `r.char.competitive` packaged with the P6 game mode, SSS and strands off.
- rustdoc on public types and a crate `AGENT.md` listing the LOD table and the no-allocation rule.

### Definition of done

- [ ] P2: one hero mesh renders through `SkinnedMesh` with a lit material (no SSS required yet).
- [ ] P3: the P3 mission's cast uses `SkinProfile` pre-integrated skin, eyes, teeth and a `CharacterLodChain`; blendshapes move the face.
- [ ] P5 (v2): separable SSS on ≤ 8 heroes, strand hair on the player, crowd path holds 1,000 pedestrians at the P5 caps with zero identity pops.
- [ ] P6: a 150-participant session stays inside the competitive GPU budget with strands and SSS off.
- [ ] P7 (v3): 2,000 pedestrians at the P7 LOD2 cap of 400, all hard limits met, golden frames approved.
- [ ] `#![forbid(unsafe_code)]` (this crate is not on the README unsafe list).
- [ ] Agent surface contract tests pass; cooks are deterministic for the same `ContentHash`.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | LOD classify against the distance/tier table, including hero cap overflow and competitive cap 1 | 100% of table cells |
| Unit | Seed → variant is stable across promotion (same seed, same palette id) | Zero mismatches in 10k seeds |
| Property | Strand buffer round-trip (write `.mstrand`, read back) | Bit-identical |
| Integration | Hero extract produces a `SkinnedMesh` and a `SkinProfile` id; LOD2 produces a `CrowdRenderBatch` and no `SkinnedMesh` | Both asserts |
| Golden | Hero front/rim and a 32-person street at fixed camera and time | PSNR ≥ 40 dB against approved frames, or human waiver |
| Perf | Budgets table | Hard limits block merge; > 5% regression vs baseline blocks merge |
| Soak | 30 min city walk at P7 counts | No strand-pool growth; no batch leak; SSS stays inside budget |
| Cook | Same groom cooked twice | Identical `ContentHash` |

## Implementing with AI

### Task slicing (in order)

1. **Feature skeleton**: `CharacterFeature` extracts a skinned mesh and submits it. Context: geometry's `SkinnedMesh`, renderer `RenderFeature`. Gate: P2 hero draws.
2. **`SkinProfile` + pre-integrated LUT**. Gate: unit test on LUT bounds (no NaN, energy ≤ 1).
3. **Eye and teeth shading models** registered with materials. Gate: shader compile + golden face.
4. **Blendshape and wrinkle routing** onto `SkinnedMesh`. Gate: weight round-trip.
5. **`CharacterLodChain` classifier** with the table above. Gate: table unit test.
6. **`CrowdRenderBatch` and animation textures** (cook + vertex shader). Gate: 200 instances, perf hard limit.
7. **Impostor hookup** using geometry's imposter processor and atlas layout. Gate: LOD3 draws one quad.
8. **Separable SSS** (heroes). Gate: `bench_hero_skin` hard limit, golden.
9. **`HairAsset` strands and cards**. Gate: strand budget error on overflow, `bench_hero_hair`.
10. **Cloth shading** via `Skinning::set_deformed`. Gate: normals match a finite-difference check within 5°.
11. **Competitive policy and P6 bench**. Gate: `bench_150_characters`.
12. **Agent surface and goldens**.

### Context each task needs

This doc, the `RenderFeature` and `ShadingModel` signatures, and the geometry skinning paragraph.
Tasks 6–7 also need population's tier enum. Do not give agents unrelated modules.

### Invariants to put in prompts

1. Pose and simulation do not live here. No graph evaluator, no XPBD.
2. LOD2/LOD3 must not create a `SkinnedMesh`.
3. No per-frame heap allocation in extract or batch build.
4. `#![forbid(unsafe_code)]`.
5. Shading-model ids stay in 0..=15.
6. Competitive mode disables SSS and strands.
7. Appearance comes from the agent seed, not from entity id (ids change on respawn).

### Known traps

- Running SSS on the whole city because the mask was left on. The mask is the shading-model id, tested in the bench with 1,000 non-hero pixels.
- Skinning crowds through geometry's deformed cluster path and blowing the 0.6 ms budget.
- Divergent strand counts per batch (one indirect draw per batch, not per strand).
- Linking `euc_animation` to read a type. Use the cooked layout.

### Human review required

Shading-model id assignment, any change to the LOD table or the P5/P7 caps, golden-frame waivers, and the competitive-mode feature list.

## Agent surface

Registered with [engine-mcp](../ai-tooling/engine-mcp.md) under `char.`. Reads need `world.read`
(`asset.read` for `char.validate_groom`), `char.capture` needs `capture`, and `char.force_lod`,
`char.clear_override` and `char.set_cvar` need `world.write`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `char.stats` | `{view}` | `{lod_counts, batches, strands, sss_ms, gpu_ms}` | None |
| `char.force_lod` | `{entity, lod}` | `{ok}` | Overrides classification until cleared |
| `char.clear_override` | `{entity}` | `{ok}` | Removes the override |
| `char.validate_groom` | `{asset}` | `{strands, lods, warnings}` | None |
| `char.capture` | `{camera, name}` | `{golden_id, hash}` | Writes a capture into the session |
| `char.set_cvar` | `{name, value}` | `{ok}` | Sets a `r.char.*` cvar |

Invariants exposed as `char.invariants`: the seven prompt invariants.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P2–P3 | Skinned hero, pre-integrated skin, eyes, teeth, blendshapes, `CharacterLodChain` for the P3 mission's cast | P5 needs hair and more than a handful of characters |
| v2 | P5–P6 | SSS, strands, `CrowdRenderBatch`, impostors, 1,000 pedestrians, 150-participant LOD policy | P7 street exceeds the LOD2 cap of 200 or the 1.5 ms character GPU budget |
| v3 | P7 | 2,000 pedestrians, LOD2 cap 400, fur, wrinkle maps at scale, half-precision bone textures if the 32 MB atlas overflows | — |

v3 does not turn crowds into per-character strand grooms. That cost stays on LOD0.

## Risks and open questions

- **Joint skinning budget.** `bench_crowd_skinning` covers the GPU skinning path only: LOD0/LOD1, about 64 characters, ≤ 0.6 ms GPU. The rest of a crowd skins from animation textures.
- **No crate edge to animation.** Cook parses `AnimClip` bytes. A layout change breaks grooms silently. Mitigation: version word in the header; cook fails on mismatch.
- **SSS on split screen.** Two views double the blur. Mitigation: hero cap is per view, and split screen forces LOD1 beyond the primary player.
- **4-bit shading-model field.** Five character models plus terrain, foliage and default fill 4 bits quickly. Mitigation: hair strands use `MaterialDomain::Custom` and do not take a G-buffer id beyond the resolve bin; still flagged as an interface request.
  Resolution (delegated review, 2026-10-26): skin is id 1 now; the others are assigned with their WPs, and teeth may share the skin layout. Id 15 is the extended escape; extra data goes to REND-15.
  Resolution (delegated review, 2026-10-26, CHAR-03): eye is id 2 and teeth id 3, each with its own layout; teeth do not share the skin layout, so CHAR-09's skin mask never covers them.
  Resolution (delegated review, 2026-12-27, CHAR-44): cloth is id 5. Id 4 is `euc_materials`' leaf (MAT-25).
- **Proposed:** none. Cloth deformation is a push into geometry's skinning (`Skinning::set_deformed`), not a new module.
- **Open question:** should LOD2 store vertex animation textures instead of bone palettes when crowd meshes drop under 500 vertices? Current lean: bone palettes, one format.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| CHAR-D1 | Bone-texture skinning for LOD2, cluster skinning only for LOD0/1 | Keeps geometry's deformed-buffer budget on heroes | Skin every pedestrian as `SkinnedMesh`, including the P7 (v3) city count of 2,000 pedestrians |
| CHAR-D2 | Separable screen-space SSS only for ≤ 8 heroes; Penner LUT otherwise | Blur cost tracks hero count, not city count | Pre-integrated skin everywhere (waxy heroes); SSS on every pedestrian |
| CHAR-D3 | Chiang 2016 analytic lobes, not path-traced Marschner | Fits the strand GPU budget at 60 fps | Full hair path tracing |
| CHAR-D4 | Appearance from agent seed, shared by mesh and impostor | Promotion does not change clothes | Randomise on spawn (pops) |
| CHAR-D5 | No dependency on `euc_animation` | Layer peer rule; the cook parses the documented `AnimClip` layout. `euc_physics` is L2, so reading `ClothSim` is a legal downward edge | Link `euc_animation` for convenience |
| CHAR-D6 | Competitive mode disables strands and SSS | 150 participants at 120 fps cannot spend 0.6 ms on hair | Scale strands down per player and hope |
| CHAR-D7 | One `HairAsset` for hair and fur | Same LOD chain and cook | A second fur system |
