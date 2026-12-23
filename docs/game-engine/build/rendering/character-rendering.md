# Character rendering build spec (`euc_char_render`)

| | |
|---|---|
| Module spec | [rendering/character-rendering.md](../../modules/rendering/character-rendering.md) |
| Crates | `euc_char_render` (L3) |
| Level now | P2 (skinned hero) |
| Next level | v1 for the 3D slice's cast (P3a), skin, hair and crowds (P5), 150-participant LOD (P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `CharacterFeature`: G-buffer and shadow passes drawing from geometry's compute skinning
  (`geo.skin` into `geo.skinned`, linear or dual quaternion; GEOM-04), per-view frustum culling by
  geometry's pose-following sphere, `Characters` handle (`set_pose`,
  `set_pose_rows`, `bounds`, `drawn`).
- ECS characters (`components.rs`, CHAR-01): `SkinnedCharacter`, `WorldTransform` and
  `CharacterPose` are extracted into the render world and synced to the scene in `update_scene`.
  `r.char.debug_view` (`lod`, `profile`) is read.
- Blendshapes (CHAR-04, done): `Characters::set_mesh_morphs` gives a mesh `MorphTargets`, and
  `set_morph_weights` or the `CharacterMorphWeights` component sets a character's weights;
  geometry's skinning pass applies them in bind space before the joints.
- Pre-integrated skin (CHAR-02, done): shading model 1 through materials' registry, the model
  word and curvature slot in the G-buffer, `char.skin_lut`, and lighting's `skin_direct`.
- Eyes and teeth (CHAR-03, done): shading models 2 and 3, `Characters::set_eye` and
  `set_teeth`, the iris with parallax made in `char.gbuffer`, lighting's `eye_direct` and
  `teeth_direct`.
- **Missing:** the hero subsurface blur, dual-quaternion skinning, occlusion culling and LOD,
  impostors, hair, cloth, the `r.char.*`
  settings other than the debug view, the `char.*` surface. Settings: 9 keys, none live:
  `r.char.debug_view` is read, but it is a `Session` setting, and those are not live until they
  arrive with Play.

## Work packages

### CHAR-01 ECS extraction and settings

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | REND-03 | done |

**Goal.** Characters come from ECS components (`SkinnedCharacter`, pose from animation) through
extraction, not only the `Characters` handle, and the `r.char.*` keys the code can honour are read.

**Tests.** `ecs_character_draws_like_handle_character` (golden); settings tests.

**Settings.** Keys read become live; the rest stay without `live`.

**Done when.** `cargo test -p euc_char_render`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** The handle stays for games that do not use the ECS path.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch15-ruling-c.md` C3 (sample, passed); record `reviews/done-sweep/CHAR-01.md`, on `main` cd2c9ecc (`ci-logs/done-sweep/main-ci-cd2c9ecc.log`, "ci ok", no skips; the code was read at cd2c9ecc). Every dependency is `done`.

### CHAR-02 Skin profile and pre-integrated skin

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | MAT-02 | done |

**Goal.** A `SkinProfile` and a pre-integrated skin lookup used by a skin shading path, so faces read
well at the P3 mission's distances without subsurface blur.

**Tests.** `skin_lut_has_no_nan_and_energy_le_one`; a face golden.

**Done when.** `cargo test -p euc_char_render -p euc_materials`; `cargo run -p xtask -- ci`.

**Review.** Shading model id registered through materials, not hard-coded in the renderer.

**Built.** As `reviews/char02-skin-gbuffer-decision.md` (option A, delegated review 2026-10-26)
lays out. Skin is shading model 1, registered by the app through materials'
`ShadingModelRegistry` from `skin_shading_model()`; the renderer and lighting never name it. A
skinned character writes the model word `1 | family << 4` into `gbuffer.emissive` alpha and its
bind-pose vertex curvature over `SKIN_CURVATURE_MAX_INV_M` (400 /m) into `gbuffer.normal.w`.
`char.skin_lut` (256 × 256 × 16, `Rgba16Float`) holds one pre-integrated layer per family, and
lighting evaluates `skin_direct` (pre-integrated diffuse plus GGX specular) for punctual lights.
Readers that do not evaluate a model read its metallic as 0, decals keep its slot, and standard
frames are bit-identical (renderer, materials and lighting scenes hashed before and after).
`r.char.debug_view` `profile` and `r.debug_view` `shading_model` show the word. The face golden is
`lit_face_matches_the_skin_model_twin`, against the CPU twin rather than a stored image. Limits:
area and indirect light shade skin as the standard dielectric; curvature ignores character scale;
transmission waits.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch4-ruling-b.md` B6 (sample, passed); record `reviews/done-sweep/CHAR-02.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### CHAR-03 Eyes and teeth

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | CHAR-02 | done |

**Goal.** Eye (refraction approximation, iris parallax, wet highlight) and teeth shading models.

**Tests.** Shader compile; a face golden.

**Done when.** `cargo test -p euc_char_render`; `cargo run -p xtask -- ci`.

**Review.** Permutation budget respected.

**Built.** Eye is shading model 2 and teeth model 3 (ids proposed here for review, as CHAR-02's
resolution leaves them to this WP), registered like skin: `eye_shading_model()`,
`teeth_shading_model()`, and `shading_models()` for all three, which `euc_client` registers.
A character is one model: `Characters::set_eye` and `set_teeth` sit beside `set_skin`, and each
replaces the others. An eye's mesh uses the front-projected UV convention (iris centred on
`(0.5, 0.5)`); its `EyeProfile` gives the iris colour, iris radius, pupil size, chamber depth and
limbus width (two extra words per draw, so `DRAW_WORDS` is 6), its material the sclera and the
tear film's roughness. `char.gbuffer` makes the iris: the view ray refracted by the cornea (IOR
1.376) travels the chamber's depth, which falls from the profile's at the centre to 0 at the
limbus, and that tangent offset moves the iris lookup through the surface's screen-derivative UV
frame (iris parallax); the albedo is sclera, iris or a black pupil with soft rings, and the
metallic slot holds the iris mask. Lighting's `eye_direct` shades the sclera Lambertian, the iris
by light refracted through the cornea (Fresnel in and out, the refracted cosine against the
cornea's normal: the refraction approximation, normalised by `EYE_IRIS_NORM` to add no energy
over the hemisphere, like the teeth wrap), and the tear film's GGX over both (the wet
highlight). `teeth_direct` is a wrapped diffuse normalised over the hemisphere, `w` from four parameter bits
of translucency, plus dielectric GGX. Permutations: none added. Both are runtime branches in the
one `char.gbuffer` pipeline and the one lighting resolve, and registering them leaves a
skin-only frame bit-identical (`registering_eyes_and_teeth_leaves_skin_frames_identical`). The
face golden is `lit_face_with_eyes_and_teeth_matches_each_models_twin`: a head in skin with two
eyes and teeth, every pixel against its model's CPU twin, with half the albedo's 8-bit sRGB step
either side as slack (lavapipe's decode is off by up to half a step at dark bytes).
Also `an_eye_writes_its_iris_pupil_and_mask`, `the_iris_shifts_as_the_refracted_ray_predicts`
(CHAR-15) and `a_character_has_one_shading_model`. Limits: the iris plane is taken as the
cornea's normal in lighting; no sclera transmission, iris caustics or eye AO; area and indirect
light shade both as the standard dielectric; ECS characters get eyes and teeth only through the
handle (`CharacterSkin` covers skin alone).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch8-ruling-a.md` A9, with its Tests text naming the successor test; record `reviews/done-sweep/CHAR-03.md`, on `main` c50f3058 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### CHAR-04 Blendshapes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | APIPE-05, GEOM-04 | done |

**Goal.** Morph targets from the cook apply in the skinning pass with per-character weights from
animation (faces, correctives).

**Tests.** `blendshape_weight_round_trip`; `zero_weights_match_bind_pose`; a golden at full weight.

**Done when.** `cargo test -p euc_char_render -p euc_animation`; `cargo run -p xtask -- ci`.

**Review.** Characters without morphs pay nothing.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch8-ruling-a.md` A4 (sample, passed); record `reviews/done-sweep/CHAR-04.md`, on `main` c50f3058 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### CHAR-05 LOD chain and unseen skinning skip

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | GEOM-04 | done |

**Goal.** `CharacterLodChain` picks a LOD by screen size per the module spec's table, and characters
no view sees are not skinned.

**Tests.** `lod_table_classifies_by_screen_size`; `unseen_character_not_skinned` (counter).

**Done when.** `cargo test -p euc_char_render`; `cargo run -p xtask -- ci`.

**Review.** A character seen only by a shadow view is still skinned.

**Implementer notes.** The module spec's table is by camera distance; "by screen size" is read as that distance scaled by the main view's field of view against a 60° reference (`REFERENCE_FOV_Y_DEG`), so the table's metres hold at 60° and a scope picks a nearer column. That reading is the implementer's; a person may prefer projected size against a per-asset radius. The renderer gained `PrepareContext::views` and geometry `Skinning::set_skipped` and `Skinning::skinned`. Only the hero path exists, so every LOD draws the character's own mesh; the pick shows in `Characters::lod`, the stats and the `lod` debug view. ECS characters have no tier field yet. The test shows a shadow-only caster still skinned and drawn in the shadow view.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch6-ruling-a.md` A7 (sample, passed); record `reviews/done-sweep/CHAR-05.md`, on `main` 384b00c8 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### CHAR-06 Dual-quaternion skinning and the agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | GEOM-04 | done |

**Goal.** Optional dual-quaternion skinning per mesh (no candy-wrapper twist at wrists), and `char.*`
tools (list characters, LOD, drawn counts) with goldens.

**Tests.** `dq_skinning_preserves_volume_on_twist`; contract tests.

**Done when.** `cargo test -p euc_char_render -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Linear blend stays the default.

**Built.** `Characters::set_mesh_skinning(mesh, Some(method))` skins a mesh's characters, those
spawned before and after, with that method through a per-instance override in geometry's
`Skinning` (`set_instance_method`, which fills each job's existing method word); `None`, the
default, follows `geo.skinning_method`, which stays linear. The tools are named `char_list`
(`world.read`: a session's `SkinnedCharacter` entities, LOD always `full` until CHAR-05) and
`char_capture` (`capture`: the built-in twisted arm, linear beside dual quaternions, with each
arm's cross-section ratio and the drawn counts), with underscores as the other surfaces use rather
than the `char.*` this WP named. A session has no renderer or character meshes, so the capture
draws its own scene. The goldens are the full responses written out in
`euc_engine_mcp/tests/char.rs`; nothing was added under `verify/`. These choices came from the
decision agent. Tests: `dq_skinning_preserves_volume_on_twist` (CPU oracles at 90° to 170°, and the
GPU pass against the oracle), and the three contract tests.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch18-ruling-b.md` B9 and B10; record `reviews/done-sweep/CHAR-06.md`, on `main` 7545d490 (`ci-logs/done-sweep/main-ci-7545d490.log`, "ci ok", no skips; the code was read at 7545d490; main 193fd1d4 adds only #560 (`euc_lighting`) and #562 (a test), neither in its crates). Every dependency is `done`.

### CHAR-07 Crowds with animation textures

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | CHAR-05, CHAR-25 | review |

**Scope.** Characters at the crowd LOD are skinned in the vertex shader from animation textures
baked when the game loads, batched by mesh part and clip set, with the hand-over to and from their
own pose. The offline cook is CHAR-26. Gate: 200 instances inside the hard limit.

**Spec.** Task slicing step 6.

**Built.** `euc_char_render`: `src/crowd.rs` (`CrowdClips`, `CrowdPlayback`, the vertex stages and
their CPU twin), `Characters::add_crowd_animation`, `set_crowd_playback`, `needs_pose`,
`entity_needs_pose` and `drawn_from`, one instanced draw a batch and view, and `MapCasters`
batches for lighting's shadow maps. `euc_animation`: `AnimGraphInstance::playing` and
`evaluations`, `BoundGraph::clips` and `clip_roots`, all read-only. `euc_client`: `src/crowds.rs`
(`install_crowds`, `Crowds`, `CrowdBake`, `KeepOwnPose`, the `Extract` system
`client.crowd_playbacks`). `r.char.animtex` is live.
- The design points are ruled in `reviews/char07-char25-ruling.md`.
- `bench_horde` on a software driver (lavapipe), 200 bodies of 14,000, 5,000 or 1,800 triangles, 127
  in view, median frame: 201 ms with the hero mesh at every distance, 52 ms with a mesh per LOD, 53 ms
  with the 71 bodies past the near cap also baked. So on this driver the lighter meshes are the
  whole gain and baked clips are level at best (an earlier run at a near cap of 64 had them behind,
  62 against 49 ms). They cut skinned vertices from 204,408 to 140,224, and save palette uploads,
  poses and draws; a GPU is not measured.
- Tests: `euc_char_render/tests/crowd.rs` and `map_shadows.rs`, `euc_client/tests/crowds.rs`,
  `euc_animation/tests/playing.rs`, and the unit tests in both `crowd.rs` and `crowds.rs`.

**Still open:**
- Person check: run `bench_crowd_p5` on a hardware GPU with `r.char.animtex` on (hard limit
  0.40 ms), then compare whole-frame GPU time with it on and off, with shadow cascades on. Compute
  skinning runs once for every view; a baked body is skinned again in each view and shadow map. If
  the whole frame is slower baked, the setting's default goes back for a ruling.
- Until CHAR-08 nothing caps the number of crowd bodies, those past 80 m and the `Minimal` tier
  included, and `r.char.lod2_cap` is not live.
- The character feature's classification and batching still allocate per frame, as they did before.
- The crowd vertex shader applies no morph targets.

### CHAR-08 Impostors for far characters

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-07, GEOM-05 | todo |

**Scope.** LOD3 draws one quad from geometry's impostor atlas.

**Spec.** Task slicing step 7.

### CHAR-09 Separable subsurface scattering

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | CHAR-02, MAT-11 | todo |

**Scope.** Screen-space SSS for heroes. Gate: `bench_hero_skin`, golden. Align the skin LUT's profile with this kernel (`1/r` and albedo scaling), CHAR-14 N2.

**Spec.** Task slicing step 8.

### CHAR-10 Hair

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | MAT-11, REND-15 | todo |

**Scope.** `HairAsset` strands for heroes and cards for the rest. Gate: strand budget error on
overflow; `bench_hero_hair`.

**Spec.** Task slicing step 9.

### CHAR-11 Cloth shading

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-05 | todo |

**Scope.** Cloth through `ClothDeformSource`. Gate: normals within 5° of a finite-difference check.

**Spec.** Task slicing step 10.

### CHAR-12 150-participant LOD policy

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | CHAR-08 | todo |

**Scope.** The competitive LOD policy and `bench_150_characters`.

**Spec.** Task slicing step 11.

### CHAR-13 v3: 2,000 pedestrians and fur

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | CHAR-12, CHAR-10 | todo |

**Scope.** 2,000 pedestrians with a LOD2 cap of 400, fur, wrinkle maps at scale.

**Spec.** Evolution path v3.

### CHAR-14 Skin follow-ups from the CHAR-02 review

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | CHAR-02 | done |

**Scope.** The non-blocking items of `reviews/char02-pr208-review.md` (N1 to N10):
- Hand the registered model ids to `validate()`, `MaterialLibrary` (the `mat_*` tools) and
  `PsoCook`, so a graph naming a registered model validates and cooks (N1).
- Align the LUT's profile with CHAR-09's Burley kernel (`1/r` and albedo scaling) before or with
  CHAR-09 (N2).
- Regenerate only dirty LUT layers off the render thread, or cook them, and warn when two live
  characters give one family different mean free paths (N3); decide whether the LUT is cooked for
  cross-platform bit-identity (N4).
- An independent LUT reference check and monotonicity tests (N5); tighten the face test's bound
  to the measured error × 1.3 (N6); one face frame with sun shadows on (N7).
- Declare `char.skin_lut` in `CharacterFeature::uses()` (N8); keep the last good lighting resolve
  when a model's WGSL fails, and free superseded pipelines (N9).
- Test every model the client registers for layout fit, and the `shading_model` debug view's
  colours (N10).
- A fixed 16-entry palette for `r.char.debug_view` `profile`: the hashed `family_color` gives
  families 2, 5, 9 and 13 near-identical yellow-greens (evidence capture, v146).

**Status note (review).** Built: N1, N3 (dirty layers off the render thread, the conflict
report), N5 to N8, N9's fallback, N10 and the palette. Left: N2 waits for CHAR-09's kernel (the
table is still `r·R(r)` of a Burley-shaped ring with no albedo scaling); N4 is ruled (delegated, Decision Maker, 2026-11-22; `reviews/done-sweep/batch19-ruling-b.md` B5): the table is not cooked, since skin shading is render output outside the cross-OS determinism contract and its tests compare with tolerances; revisit if a render golden ever hashes skin pixels across OSes; N9's freeing of superseded pipelines
needs an eviction call the RHI's pipeline cache does not have.

**Spec.** Character spec, Skin; `reviews/char02-pr208-review.md`.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_char_render -p euc_lighting -p euc_materials -p euc_client`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch19-ruling-b.md` B5 (a full read), with N4 ruled (the table is not cooked), N2 moved to CHAR-09's Scope, CHAR-17 filed and the Done when line added; record `reviews/done-sweep/CHAR-14.md`, on `main` 36011dbf (`ci-logs/done-sweep/main-ci-36011dbf.log`, "ci ok", no skips; the code was read at 36011dbf; main ee0fb236 adds only #564 and #565, neither in its crates). Every dependency is `done`.

### CHAR-15 Eye and teeth follow-ups from the CHAR-03 review

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | CHAR-03 | done |

**Scope.** The non-blocking items of `reviews/char03-pr216-review.md`:
- One Fresnel for the eye: the wet highlight uses f0 0.04 while the iris transmission uses the
  cornea's 0.025; share one `EYE_F0` (a tear film's is about 0.021) through
  `brdf_cos(n, v, l, vec3(EYE_F0), roughness, 1.0)` (N1).
- A parallax test that tells refraction from a straight ray: predict the pupil's centroid shift
  on the CPU (trace, refract with `CORNEA_IOR`, walk the dome) and assert it within ±25 % or
  ±1 px, and check a few pixels' albedo against the same twin (N3).
- Optionally, measure the device's decode of all 256 sRGB bytes once and use it in the face
  twin, so eye pixels take the skin bound unchanged (N4).
- The chamber depth is in world metres: note it under Limits or scale it by the instance's
  scale (N5).
- Material graphs naming model 2 or 3 get the lighting but no iris, parallax or translucency:
  document it, or refuse them in compile until a graph can supply the data (N6).
- Every character draw now pays for the eye (the `world` varying, four derivatives, two loads);
  revisit if character fragment cost shows in the budgets (N7).
- Say "over the hemisphere" wherever the docs call the teeth wrap or the iris energy-normalised
  (N8).
- The spec can say `r.char.debug_view` `profile` shows eyes and teeth grey; ECS characters get
  eyes and teeth only through the handle; the shadow pass's vertex stage emits the eye outputs
  harmlessly (N9).

**Spec.** Character spec, Eyes and teeth; `reviews/char03-pr216-review.md`.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_char_render`; `cargo run -p xtask -- ci`.

**Built.** `EYE_F0` (0.0207, the tear film's) is the Fresnel of the wet highlight
(`brdf_cos(n, v, l, vec3(EYE_F0), roughness, 1.0)`) and of the iris lobe's transmission, and
`EYE_IRIS_NORM` is 1.3368 for it (N1). `the_iris_shifts_as_the_refracted_ray_predicts` replaces
`the_iris_shifts_towards_the_viewer`: a CPU twin traces the eyeball, refracts with `CORNEA_IOR` and
walks the dome's depth; the pupil's shift must be within 10 % or 0.5 px of it (tighter than the
review's 25 %, as lavapipe lands within 0.12 px and a straight ray only a third off), and every pixel
away from the rings must match its mask and albedo, which a chamber without the falloff fails
(N3). N5, N6, N7 and N9 are documented under the spec's Limits, and the teeth wrap and the iris lobe
say "over the hemisphere" (N8). N4 (a per-device sRGB table) is not done: the portable interval
stays.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch19-ruling-b.md` B6, with the Done when line added; record `reviews/done-sweep/CHAR-15.md`, on `main` 36011dbf (`ci-logs/done-sweep/main-ci-36011dbf.log`, "ci ok", no skips; the code was read at 36011dbf; main ee0fb236 adds only #564 and #565, neither in its crates). Every dependency is `done`.

### CHAR-16 Normal maps in the character draw

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | REND-05 | done |

**Scope.** Character rendering's draw samples a character material's normal map through the
skinned tangent frame REND-05 built, so a skinned character shows its normal-mapped detail. Tests
include a character golden with a normal map, which is the golden REND-05's Tests asked for and
could not make because no character draw used normal maps. Filed by the done ruling
(`reviews/done-sweep/layer0-ruling.md`, question 3, REND-05).

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (the draw), the
renderer build spec's REND-05.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): met by the approval of `character_normal_mapped.png`, reviews/done-sweep/batch27-ruling-A.md P10. Approval into `goldens` (a protected area; `qa-lead` owns it) of the character
  golden with a normal map that Tests asks for. The golden does not exist yet and cannot until
  character rendering's draw uses normal maps; making it is agent work, and approving it is this
  check. Under Ollie's delegation, a delegated reviewer can give the approval. Passing is a recorded
  approval naming the golden.

**Built (review).** `euc_char_render::normal_map`: `CharacterNormalMap { texture, two_channel, strength }` (`new`, `from_uploaded` from `upload_cooked_texture`'s `UploadedTexture`), set per character with `Characters::set_normal_map` (refused with `CharacterError::InvalidNormalMap` for a strength that is not finite or is negative) and read with `normal_map`. `char.gbuffer` reads the deformed vertex's skinned tangent (vertex attribute 4, byte 48 of geometry's 64-byte vertex), turns it by the instance (`instance_tangent`), samples the map at the top of `fs_character` and, for a strength above 0, perturbs the normal before the G-buffer and the eye's iris use it. Draw words grow from 6 to 8 (the strength's bits and a two-channel bit). `unpack_normal` and `perturb_normal` are CPU twins of the shader's `char_unpack_normal` and `char_perturb_normal`.

Provisional on: the map belonging to the character rather than to its material, until the GPU scene's materials can name textures.

Choices:
- **The character holds the map, not the material.** The scene's standard `Material` is three vec4 of factors, the textured materials live in `euc_materials`, and this crate has no edge to it (adding one is a layer change, and characters draw outside materials' bins). Taking a texture on the character keeps the crate's edges as they are; the app passes the texture the character's material names as `normal_map`, the same way it passes a skin profile. When the scene's materials gain texture slots (bindless or otherwise), the draw should read the material's map and `set_normal_map` become a shim.
- **The frame and unpacking are copied from `euc_materials`' shader** (`mat_unpack_normal`, `mat_unpack_normal_rg`, `mat_perturb_normal`), glTF's convention, so a map looks the same on a character as on a static mesh with that material. Meshes without tangents use the same screen-difference frame materials fall back to, so old skinned data still draws a map (REND-05's review asked that old data still load).
- **Strength 0 or no map is exact.** The perturbation runs only for a strength above 0, so frames without maps keep their bits; the test compares them bit for bit, and the existing skin, eye and teeth twins and goldens pass unchanged.
- **Sampled with `textureSample` before any branch** (the fade discard, the model branches), for its implicit derivatives and the GEOM-27 lavapipe rule. One linear, repeating, mipmapped sampler, anisotropy off; characters without a map bind a flat 1 × 1 texture, and the bind group is rebound only when the next draw's texture differs.
- **No setting.** Nothing is tunable that a setting should own; quality tiers can drop a map by setting strength 0.

**⚠ PSO change.** The `char.gbuffer` and `char.depth` pipelines change: a fifth vertex attribute, two more varyings, and a fourth bind group on the G-buffer pipeline. Character PSOs need a re-cook. No material hash changes.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch27-ruling-A.md P10. Approval into `goldens` of `engine/crates/rendering/euc_char_render/tests/goldens/character_normal_mapped.png` (the character golden with a normal map REND-05's Tests asked for, blessed on lavapipe here) — the check above.
- Person check (delegated, Decision Maker, 2026-11-28): met as the interim design, reviews/done-sweep/batch27-ruling-A.md P11; the material-held map is CHAR-23. The character-held map instead of a material-held one (choice 1), and whether a later WP should give the GPU scene's materials texture slots so characters, and the renderer's own skinned bin, read the material's maps.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, reviews/done-sweep/batch27-ruling-A.md P12. The extra texture sample on every character pixel, against the character fragment budget, once a hero scene is measured.
- Not built: per-submesh maps (one map per character), detail maps, a `CharacterNormalMap` ECS component (ECS characters get a map through the handle only), and maps in the shadow pass (not needed for depth).
- The eucalyptus MCP server did not connect, so the board was not updated; cargo-deny and Miri are not installed here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-A.md`, with #672 retro-reviewed and clear (`reviews/done-sweep/retro-CHAR-16.md`); the golden approved into `goldens` (P10); choice 1 met, with CHAR-23 filed (P11); carry: the fragment cost to VER-20 (P12); record `reviews/done-sweep/CHAR-16.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; no later commit touches its crates, per the ruling). Every dependency is `done`.

### CHAR-17 Bound the skin table jobs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | CHAR-14 | done |

**Goal.** Off the P3b → P4 gate. Filed by the CHAR-14 done ruling (`reviews/done-sweep/batch19-ruling-b.md` B5). `LutJobs::request` and
the prepare check compare paths with float `==`, so a NaN path never matches: each frame spawns a
thread and keeps a further 512 KiB layer, and `retain` never runs; a path changed every frame grows
the same way. `set_skin` refuses (or defaults) non-finite or non-positive paths; at most one job is
in flight per family, the latest path winning; layers no family wants are dropped while jobs are
pending.

**Tests.** A NaN path, and a path changed on each of 1,000 frames, leave the thread count and the
`ready` list bounded.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (skin).

**Built.** `set_skin` refuses a mean free path that is not finite and positive in every channel (`CharacterError::InvalidSkin`). `LutJobs` runs at most one job per slot (a family, or the shared default path): asking again while it runs replaces the queued path, so the latest wins, and a finished job starts its slot's queued one. `write_skin_lut` drops ready layers no family wants every frame, not only once every layer is written. Tests: `lut::tests::a_nan_path_and_a_path_changed_every_frame_stay_bounded` (1,000 frames: at most one running and one queued job, at most two ready layers) and the `InvalidSkin` cases in `eyes_teeth.rs`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m1-ruling.md` row CHAR-17; record `reviews/done-sweep/CHAR-17.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### CHAR-18 Animated poses reach the character draw

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | ANIM-16, CHAR-16 | done |

**Goal.** An ECS character that animation drives is drawn with the pose animation draws this
frame, with no copy written by the game: between its last two tick poses at the frame's
`TickAlpha` (ANIM-16), placed at the same drawn transform the character feature already draws
its instance at (REND-17), and with no motion on the frame that draws a snap (REND-28). The
space change from animation's pose to `CharacterPose`'s model space is made in one place and
documented there. A character animation does not drive draws exactly as before.

**Read first.** This module's spec: Implementation status (CHAR-01's ECS characters, the
"Still to do" copy system), Interfaces (animation), CHAR-D5 (no dependency on
`euc_animation`). Animation spec: Implementation status (ANIM-16), `SkinningPalette`, module
rule 3 (`SkinningPalette` is the only skinning output). Animation build spec ANIM-16 (`Built`,
its "Still open" about this bridge). Renderer build spec REND-28. Runtime-kernel spec, GAME-44
(`euc_client`'s `gameplay-vfx`, the precedent for a client system joining two crates that may
not depend on each other). Code: `euc_char_render/src/components.rs`, `src/feature.rs`
(`extract`, `sync_ecs`, the teleport on a snap count change); `euc_animation/src/ecs.rs`
(`palette_system`, `placement_of`, `drawn_placement_of`, `ModelFacing`), `src/tick_pose.rs`
(`drawn_pose`), `src/pose.rs` (`write_palette`); `euc_client/src/smoke.rs`.

**What is there.** `anim.palette` (Extract) writes each animated entity's `SkinningPalette`:
world times inverse bind, translations relative to `PaletteCamera`, from the drawn pose at
`drawn_placement_of` (`drawn_transform` turned by `ModelFacing`). The character feature's
extract draws a `SkinnedCharacter` instance at `drawn_transform` with the entity's scale, and
skins it with `CharacterPose` rows in model space, the instance's own space. Nothing writes
`CharacterPose` from animation, so a game copies rows itself, and copying
`SkinningPalette::current` as the component's doc said puts a camera-relative world palette
into model space: the character is drawn twice displaced.

**Where the bridge lives.** `euc_char_render` may not depend on `euc_animation` (CHAR-D5: both
L3, no peer edge), and `euc_animation` is a shared crate that may not depend on a client one.
The game client joins them, as it joins gameplay and VFX for smoke (GAME-44): `euc_client`, L5,
gains an optional dependency on `euc_animation` (L3) in its `world` feature, which already
links `euc_char_render`. A downward edge needs no `layers.ron` change. Animation gains no new
output (its rule 3): the bridge writes character rendering's existing `CharacterPose`.

**The space change, once.** Model space is the instance's space: the entity's drawn position,
rotation and scale removed, and `ModelFacing` kept, because the instance's rotation is the
entity's and the facing turn belongs to the model. So the rows are
`Pose::write_palette(skeleton, model_placement_of(world, entity), WorldPos::ORIGIN, …)` of the
drawn pose, with `model_placement_of` the placement at the origin turned by `ModelFacing`. The
character feature then draws `instance(drawn_transform, scale) × rows`, which is the
`SkinningPalette` placed back at the camera (`camera + current`) up to rounding, and exactly
the entity's scale about its origin when the scale is not 1.

The rows are composed from the drawn pose (`drawn_pose`), not converted back from
`SkinningPalette::current`. Converting back subtracts the camera-relative root from rows that
were made relative to `PaletteCamera`; with no `PaletteCamera` they are world coordinates in
`f32`, so a character 10 km out would lose a millimetre per joint and the result is never the
tick's pose bit for bit. Composing again costs one blend and one palette per drawn character
per frame (a few microseconds for a hero skeleton), and keeps the rows exact at alpha 1 and
as precise at any distance as at the origin.

**Which characters.** An entity with a `SkinnedCharacter`, a `Pose`, an `AnimGraphInstance`
and a `SkinningPalette`: the palette is how ANIM-16 marks a character as drawn, so only those
keep a `PreviousPose` and blend. Every other `SkinnedCharacter`, with or without a
`CharacterPose` of the game's, is not touched. Netcode's remote pawns (`NoTickInterpolation`)
get the tick's pose, as their palette does.

**Snaps.** Nothing new: `drawn_pose` draws the current pose after a snap (ANIM-16), and the
character feature's extract sees the `drawn_snaps` change and teleports the instance after
setting the pose, so the joints' previous palette in the GPU scene is the new one (REND-28).

**Change.**
- `euc_animation/src/ecs.rs`: `model_placement_of`, exported.
- `euc_client`: `src/character_poses.rs` (new, `world` feature): the system and its install;
  `Cargo.toml` (`world` gains `dep:euc_animation` and `dep:euc_ecs`); `src/lib.rs` exports;
  `tests/character_poses.rs`.
- `euc_char_render/src/components.rs`, `src/lib.rs`: docs only, naming the bridge and the space.

**API.**

```rust
// euc_animation
/// Where a pose sits in its own entity's space: at the origin, turned by `ModelFacing`.
pub fn model_placement_of(world: &World, entity: Entity) -> Placement;

// euc_client (feature `world`)
pub const CHARACTER_POSES: &str = "client.character_poses";
/// Writes each animated `SkinnedCharacter`'s `CharacterPose` from its drawn pose; returns how
/// many it wrote.
pub fn write_character_poses(world: &mut World, scratch: &mut CharacterPoseScratch) -> u32;
/// Adds `CHARACTER_POSES` to `Extract`, after `anim.palette`, once per world.
pub fn install_character_poses(world: &mut World);
#[derive(Debug, Default)]
pub struct CharacterPoseScratch { /* a Pose and a SkinningPalette, kept across frames */ }
```

**Steps.** `model_placement_of` (tested through `the_rows_draw_where_the_palette_says`); the client module, its install and exports;
the tests; the docs in `euc_char_render`; the module specs (character rendering, animation,
runtime kernel), `progress.md`, this WP's `Built`.

**Tests.** `euc_client/tests/character_poses.rs`: a world with `PhysicsPlugin`,
`AnimationPlugin` and the bridge, the walking fixture (`euc_animation::fixture::walker`) on a
tracked pawn with a `ModelFacing`, 60 Hz ticks through physics' `TickRecorder` and
`publish_tick_alpha`, `Extract`, then the character feature's extract and a frame where a GPU
adapter exists (a cube skinned to the left foot):
- `alpha_one_rows_are_the_ticks_pose_bit_for_bit`: at alpha 1 the `CharacterPose` rows equal
  `write_palette` of the tick's `Pose` at `model_placement_of` bit for bit, and the frame's
  pixels equal those of the same world with the game copying those rows by hand.
- `a_half_frame_sits_between_its_tick_poses`: at alpha 0.5 the rows are those of the pose
  blended halfway, the foot joint lies strictly between its two tick positions in model space,
  and on the GPU the skinned vertices lie between the two ticks' skins and the instance
  halfway between the two roots.
- `the_rows_draw_where_the_palette_says`: the instance at `drawn_transform` times each row is
  the `SkinningPalette` row placed back at `PaletteCamera`, within 1e-4 m, at alphas 0.25 and 0.75.
- `a_snap_has_no_motion`: after `PreviousTransform::snap`, the first frame's rows are the
  current pose's and on the GPU every skinned vertex's `previous` equals its `position` and
  the instance's previous transform its current one; the next tick blends again.
- `characters_animation_does_not_drive_are_untouched`: a `SkinnedCharacter` with a game's
  `CharacterPose` and no animation keeps its rows bit for bit and draws the same pixels as in a
  world without the bridge; one with a `Pose` but no `SkinningPalette` gets no `CharacterPose`.
- `installs_once`: installing twice adds one system.

**Settings.** None. The bridge runs wherever a game installs it.

**Done when.** `cargo test -p euc_client --test character_poses`; `cargo test -p
euc_animation`; `cargo test -p euc_char_render --test ecs`; `cargo run -p xtask -- ci`.

**Review.** No dependency of `euc_char_render` on `euc_animation`; no new animation output;
no shader, material or PSO change; the rows are written only for characters with a
`SkinningPalette`, and a world without the bridge draws as before.

**Built.** As the Change list says. `euc_animation::model_placement_of` (the origin
turned by `ModelFacing`). `euc_client` (feature `world`, on by default): `src/character_poses.rs`
with `CHARACTER_POSES` (`client.character_poses`), `write_character_poses`,
`install_character_poses` and `CharacterPoseScratch`, installed as an exclusive `Extract` system
anchored after `anim.palette`; `world` now also turns on `dep:euc_animation` and `dep:euc_ecs`.
Docs only in `euc_char_render` (`components.rs`, `lib.rs`). No shader, material or PSO change;
no setting; no `layers.ron` change (the new edge is `euc_client` L5 → `euc_animation` L3).

Provisional on: ANIM-16 (`review`) and CHAR-16 (`review`). Nothing here depends on CHAR-16's
code; it is a dependency for order only, and its golden check carries forward below.

Choices:
- **The bridge is in `euc_client`.** CHAR-D5 keeps `euc_char_render` off `euc_animation`, and
  animation is a shared crate that may not link a client one, so the client crate that already
  links character rendering joins them, as GAME-44 joined gameplay and VFX. A downward edge,
  so no protected file changes. It sits in `world`, which is the feature that brings skinned
  characters, rather than a feature of its own, since a 3D client without animation has no
  skinned characters to pose.
- **Composed from the drawn pose, not converted from the palette.** Animation's rule 3 rules
  out a second animation output, and converting `SkinningPalette::current` back to model space
  loses precision with the distance from `PaletteCamera` (which no engine code sets yet, so
  palettes are world coordinates in `f32` today) and is never bit-exact. Writing the drawn pose
  at `model_placement_of` with animation's own `write_palette` gives the tick's pose bit for bit
  at alpha 1 and full precision anywhere. The cost is a second blend and palette per animated
  character per frame; a hero skeleton is a few microseconds.
- **Model space keeps `ModelFacing` and drops the entity's scale.** The instance's rotation is
  the entity's, so the facing turn belongs in the rows; the `SkinnedCharacter`'s scale stays the
  instance's, scaling the character about its origin as for any other character.
- **"Animated" means it has a `SkinningPalette`.** That is ANIM-16's mark of a drawn character,
  the one that keeps a `PreviousPose`; without it there is no blend to draw. Every other
  character, and a `CharacterPose` the game writes for it, is left alone.
- **Snaps reuse REND-28.** The drawn pose is the current one on a snap, and the feature
  teleports the instance after posing it, so nothing in the bridge looks at snap counts.
- **An install function, not part of `AnimationPlugin` or the renderer.** Neither crate can
  name the other's types; the game calls `install_character_poses` beside `AnimationPlugin`,
  as it calls `install_smoke_occluders`.

Tests: the six listed above, in `euc_client/tests/character_poses.rs`; the GPU halves ran on
lavapipe here. `cargo test -p euc_animation` and `cargo test -p euc_char_render --test ecs`
are unchanged.

Still open:
- Nothing sets `PaletteCamera` from the client's camera yet, so `SkinningPalette` is relative
  to the world origin; the character draw no longer depends on it.
- Remote pawns (`NoTickInterpolation`) get their tick pose, as their palette does; drawing them
  between net states is P4m.
- `client.character_poses` is exclusive and lists its entities with a fresh `QueryState` each
  frame, as `anim.palette` lists its own; a kept query is ECS-02's sweep.
- (Delegated, Decision Maker, 2026-12-08: approved, reviews/done-sweep/batch37-ruling.md P4.) Person check: the new `euc_client` → `euc_animation` dependency (a downward edge that
  `check-deps` allows; `layers.ron` is unchanged).
- (Delegated, Decision Maker, 2026-12-08: met by batch27-ruling-A.md P10, reviews/done-sweep/batch37-ruling.md P4.) Person check: carried from CHAR-16, approval into `goldens` of
  `character_normal_mapped.png`.
- (Carried to VER-23, batch37-ruling.md P1.) Person check: watch a walking character at a high refresh rate on a 60 Hz tick, and a
  respawn, in a windowed client; the tests check rows, vertices and pixels, not the look.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The eucalyptus MCP server did not connect, so the board was not updated; cargo-deny and Miri
  are not installed here.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch37-ruling.md` row 2; record `reviews/done-sweep/CHAR-18.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips). Every dependency is `done`. Carried to VER-23: see its Person-check lines.

### CHAR-19 Characters with several materials

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | REND-37 | done |

**Goal.** Filed from a game's engine request. A character drew with one material, so skin,
clothes and hair could not each have their own. Let a character's mesh draw one part per
material, skinned once.

**Tests.** `euc_char_render` `tests/characters.rs`
`a_two_material_character_is_skinned_once_and_draws_both` (a red and a blue part both draw; the
stats count one character and 24 skinned vertices, not 48; a tint on the character reaches its
part; despawning the character's own instance directly despawns its part), and the existing
character tests.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md)
(Implementation status).

**Built (review).** `Characters::spawn_parts(scene, desc, &[MaterialId])` spawns a character
whose mesh's submeshes (REND-37) each draw with their own material, and
`set_part_materials(scene, id, &[MaterialId])` gives an existing one its part materials;
`part_instances(id)` lists the instances. The first part is the character's own instance; later
parts are hidden GPU-scene instances that only hold their material and pose. The mesh is skinned
once, and the prepare step emits one draw per part from the same skinned vertices (a draw names
its owning character, which the skinning and bounds checks use). Despawn, `set_transform` and
teleports carry the parts; each frame the parts take the character's own instance overrides
(a game's tint and emission, and `r.char.debug_view`'s colours), and a character whose own
instance is despawned directly has its part instances despawned with it. Changes from the request: `CharacterDesc` is unchanged (parts are a
separate call), and the skin, eye, teeth and normal-map profiles apply to the first part only.

Still open:
- Every part draws through the character's opaque G-buffer and shadow path, whatever its
  material's domain: a translucent part (glasses, a visor) or an alpha-cut part (hair cards)
  draws opaque. CHAR-20.
- Profiles (skin, eye, teeth) per part.
- ECS characters (`SkinnedCharacter`) with part materials.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch31-ruling.md` row 9, reviewed in `reviews/look-pr721-review.md` and `reviews/look-pr724-review.md`; record `reviews/done-sweep/CHAR-19.md`, on the full ci at edf7aee2 (`ci-logs/done-sweep/pr-ci-86239dec.log`, run at the #824 head with main edf7aee2's tree, one full `xtask ci`, all passed, 0 skips), the targeted reruns at ce3685c5 (`ci-logs/done-sweep/extra-b31-ruler.log`) and main's own full ci with Miri after KERN-34, which the PR cites (condition 2 as amended). Every dependency is `done`.

### CHAR-20 Translucent and alpha-cut part materials on characters

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | CHAR-19 | done |

**Goal.** Filed from PR #721's review. A character's parts (CHAR-19) all draw through the
character's opaque G-buffer and shadow path, whatever their material's domain, so a translucent
part (glasses, a visor) or an alpha-cut part (hair cards) draws opaque. Draw each part through
the path its material's domain needs: alpha-cut parts with the masked test in the G-buffer and
shadow draws, translucent parts from the skinned vertices in the translucency pass, sorted with
the scene's other translucent surfaces.

**Tests.** A character with an opaque body, an alpha-cut part with a checker texture and a
translucent part draws the body opaque, holes in the cut part and its shadow, and the scene
behind the translucent part tinted; the skinned vertex count is unchanged (skinned once).

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md)
(Implementation status, part materials), the materials spec (domains).

**Read first.** CHAR-19 (`spawn_parts`, the hidden part instances, `Draw::owner`); the
materials runtime's masked and translucent draws; the renderer's translucency pass.

Until it is built, a game gives characters opaque part materials only.

**Built (review).** `euc_char_render::parts`: `PartCoverage { texture, cutoff }`, `PartDomain`
(`Opaque`, `AlphaCut`, `Translucent`), `part_domain` and `part_opacity`; `Characters::set_part_coverage`,
`part_coverage` and `part_domain`; `CharacterError::InvalidCoverage` and `UnknownPart`. The prepare
step gives each part draw its domain from its material's uploaded flags and its coverage. Opaque
and alpha-cut parts draw in `char.gbuffer`, which now drops an alpha-cut part's pixels below its
cutoff; in shadow views alpha-cut parts draw with the new `char.depth_cut` (a fragment stage that
drops the same pixels) and every other caster keeps `char.depth`. Translucent parts draw in neither:
the feature submits them to the renderer's translucency queue (source `char.translucent`, one item
per part, `TranslucentLayer::Sorted` at the character's posed sphere), and the queue's pass records
them with the new `char.translucent` pipelines from `geo.skinned`. `CharacterFeature::uses`
declares `renderer.translucent_queue` (`Modify`, `Translucency`), so it builds before the
translucency feature. Draw words grow from 8 to 9 (the cutoff's bits); group 3 of the pipelines
with a fragment stage gains binding 2, the coverage texture (a white 1 × 1 when a part has none).
No setting, no new crate edge, no `layers.ron` change.

**⚠ PSO change.** `char.gbuffer` and `char.depth` change (one more draw word, a coverage binding
and varying, the cut's discard in `fs_character`), and three pipelines are new: `char.depth_cut`,
`char.translucent` and `char.translucent.back`. Character PSOs need a re-cook. No material hash
changes, and no renderer or materials pipeline changes.

Provisional on: CHAR-19 (`review`) and CHAR-16 (`review`); the coverage belonging to the character
rather than its material, until the GPU scene's materials can name textures (as CHAR-16's map).

Choices:
- **The domain comes from the material where the scene can say it.** Translucency is a GPU scene
  material flag (`MATERIAL_FLAG_TRANSLUCENT`), which `euc_materials` sets for translucent materials,
  so a part's translucency follows its material with no call. An alpha cut needs a texture and a
  cutoff, which the scene's three-vec4 materials do not hold and this crate cannot read from
  `euc_materials` (no edge; a new one is a layer change). So, as with CHAR-16's normal map, the
  part holds them (`PartCoverage`) and the app passes what the part's material names. When the
  scene's materials gain texture slots, the draw should read them and `set_part_coverage` become
  a shim.
- **Translucent parts use the translucency queue (REND-14), not the renderer's glass list.** The
  queue is the renderer's contract for other features' translucent surfaces, so the parts sort
  with glass, particles and water by the same key, and the renderer is unchanged. The character
  draws them with its own pipelines because materials' registered translucent pipelines take the
  mesh pool's vertex layouts, not the deformed vertices (stride 64, previous position at 32,
  tangent at 48); a materials vertex path for deformed vertices would let textured translucent
  materials draw on characters, and is the longer-term fix (Still open).
- **Shaded as the default translucent material, term for term.** `fs_char_translucent` builds the
  same `TranslucentSurface` from the material entry and the tint as `fs_translucent_default`, with
  the default options, fog in front, and the view's published forward lighting (the froxel
  lights, cascades, probes and captures through `ForwardLightReads`), so a visor on a character
  looks as the same material on a static mesh. The coverage's alpha and the fade scale the
  opacity; the first part's normal map turns its normal.
- **One sort key per character.** Every translucent part sorts at the character's posed sphere,
  tie-broken by its part instance's id, the same key the renderer's glass uses for an instance.
  Per-part spheres would need posed part bounds, which geometry does not keep.
- **Cut in the existing G-buffer pipeline, a separate shadow pipeline.** `fs_character` already
  discards for the fade, so the cut adds a branch, not a pipeline; opaque characters' pixels are
  unchanged (the normal-map golden and the bit-identical test pass). The shadow pass keeps
  `char.depth` without a fragment stage for every caster that is not cut.
- **Translucent parts cast no shadow**, as translucent materials do not (`MATERIAL_FLAG_TRANSLUCENT`).

Tests: `tests/parts.rs` `parts_draw_opaque_cut_and_translucent_from_one_skinning` (an opaque red
body, a green card cut by a 4 × 4 checker and a translucent blue visor, one character: the body
draws red; the card keeps 30 to 70 % of its pixels with the checker and none when every texel is
below the cutoff; a shadow view's depth keeps 30 to 70 % of the card, none of the visor and all of
the body; the wall shows through the visor tinted blue, and the visor drawn opaque hides it; the
stats count one character and 32 skinned vertices; the queue holds the visor and a red glass
pane from two sources; and the lit frame against the golden `character_parts.png`) and
`coverage_is_validated_and_removable`; unit tests in `parts.rs`. The existing character tests,
the normal-map golden among them, pass unchanged. GPU tests ran on lavapipe here.

Still open:
- Person check (delegated, Decision Maker, 2026-11-29): approved into `goldens` (delegated qa-lead approval), reviews/done-sweep/batch31-ruling.md P6. Approval into `goldens` of
  `engine/crates/rendering/euc_char_render/tests/goldens/character_parts.png` (blessed on lavapipe
  here).
- Person check (delegated, Decision Maker, 2026-11-29): decided as the interim, reviews/done-sweep/batch31-ruling.md F2: CHAR-23 reads it from the material. The character-held coverage (choice 1), as for CHAR-16's map.
- Person check (delegated, Decision Maker, 2026-11-29): decided, reviews/done-sweep/batch31-ruling.md P8: a one-time re-cook, for a release note. The PSO change above (character PSOs need a re-cook).
- Characters reach shadows only through the renderer's shadow views (`char.shadow_depth`):
  `euc_lighting`'s sun and local-light maps skip hidden instances, so a character, cut or not,
  casts no shadow in a lit scene with lighting's cascades. Found while writing the test; it predates
  this WP. A follow-up should make characters a map caster source (WPART-31's `MapCasters`, as
  impostors and world proxies are), with the cut. Not built here; filed as CHAR-21.
- Textured translucent materials on characters (a materials vertex path for deformed vertices);
  translucent parts draw the scene entry's factors and the coverage's alpha only.
- Two translucent parts of one character sort by the one sphere; no per-part order.
- Profiles (skin, eye, teeth) per part, and ECS characters with part materials or coverage, stay
  as CHAR-19 left them.
- The eucalyptus MCP server did not connect, so the board was not updated; cargo-deny and Miri
  are not installed here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch31-ruling.md` row 18; the golden approved into `goldens` (P6), the PSO re-cook decided (P8); filing: CHAR-23's scope takes the part coverage (F2); record `reviews/done-sweep/CHAR-20.md`, on the full ci at edf7aee2 (`ci-logs/done-sweep/pr-ci-86239dec.log`, run at the #824 head with main edf7aee2's tree, one full `xtask ci`, all passed, 0 skips), the targeted reruns at ce3685c5 (`ci-logs/done-sweep/extra-b31-ruler.log`) and main's own full ci with Miri after KERN-34, which the PR cites (condition 2 as amended). Every dependency is `done`.

### CHAR-21 Characters cast into lighting's shadow maps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | CHAR-20, WPART-31 | done |

**Goal.** Filed from CHAR-20's Still open (PR #744). A lit character casts its shadow in play.
`euc_lighting`'s sun cascades and spot and point maps draw the GPU scene's casters and skip
`FLAG_HIDDEN` instances, and every character instance is hidden (this feature draws it), so
characters cast only into the renderer's own `ViewKind::Shadow` views, which no lit pixel samples
(LGT-19's evidence). Make skinned characters a caster source for lighting's maps through
WPART-31's hook, with CHAR-20's alpha-cut parts cut by `char.depth_cut`'s rule and translucent
parts casting nothing, so a character's shadow (and the holes in its hair cards) is in the
cascades a lit frame samples.

**Read first.** The character-rendering module spec (Implementation status: part domains) and
the lighting-gi module spec (Integration points: other features' casters); WPART-31 (#664) in
the world-partition build spec (`MapCasters`, `MapCasterDraws`, `CasterMaps`, `MapCasterPass`,
`HlodFeature::casters` as the worked example); LGT-19 (#658) in the lighting build spec
(`ShadowJob`, the shadow part of `build_view`); CHAR-16 (#672), CHAR-18 (#701) and CHAR-20
(#744) above (the draw words, group 3, `char.depth_cut`, `Draw::owner`, `classify` and the
unseen skinning skip); geometry's `Skinning` (`skinned`, `bounds`, the `geo.skin` pass at
`PreDepth`, `async_ok`).

**Change.**
- `euc_char_render/src/feature.rs`: `CharacterFeature::casters` and the hook behind it (a
  shared snapshot of the frame's draws and buffers made in `prepare`); two depth pipelines for
  lighting's maps with the renderer's shadow raster bias; `classify` also keeps casters that
  touch last frame's lighting maps skinned.
- `euc_geometry`: `MapCasterDraws::reads` (a provided method, empty by default: the graph
  buffers a hook's draws read as vertices). The skinned buffer itself comes from the existing
  `Skinning::buffer`.
- `euc_lighting/src/feature.rs`: the shadow passes declare each hook's `reads` as vertex reads,
  so the maps are drawn after `geo.skin` writes the buffer (it may run on async compute).
- `euc_char_render/tests/map_shadows.rs` (new).
- `euc_client/src/features.rs`: the client's lighting feature registers the characters' hook.
- Module specs (character rendering, lighting, geometry), `progress.md`.

**API.**

```rust
// euc_char_render
impl CharacterFeature { pub fn casters(&self) -> Arc<dyn MapCasters>; }

// euc_geometry
pub trait MapCasterDraws: Send + Sync {
    fn casters(&self) -> u32;
    fn record(&self, pass: &mut MapCasterPass<'_>);
    /// Graph buffers the draws read as vertices; the map's pass declares the reads.
    fn reads(&self) -> Vec<&'static str> { Vec::new() }
}
```

**Steps.**
1. The hook. Each frame `prepare` publishes the draws it made (each part's owner, domain,
   cast flag, index range, base vertex and coverage) with the visible list, the curvature
   buffer and the scene's index buffer. `cast` keeps the draws whose character casts, whose
   part is not translucent and that geometry skinned this frame, culls each owner's posed sphere
   against each map, and returns per map the visible-list indices to draw. It appends nothing to
   lighting's buffer: the character's own visible list already holds every draw's words.
2. Recording. Opaque parts draw with `char.map_depth` (no fragment stage), alpha-cut parts
   with `char.map_depth_cut` (`fs_char_cut_depth` and group 3, the coverage), both from
   `geo.skinned` with group 2 the character's visible list and curvature, both sides, with the
   renderer's shadow raster bias (`SHADOW_SLOPE_BIAS`, `SHADOW_CONSTANT_BIAS`) as lighting's own
   casters and WPART-31's proxies draw. `char.depth` and `char.depth_cut` are unchanged, so the
   renderer's shadow views are too.
3. Ordering. The draws name `geo.skinned` in `reads`; lighting's cascade and local shadow
   passes declare a vertex read of each named buffer the graph has, so the graph orders them
   after `geo.skin` and puts the barrier in.
4. Skinning off-screen casters. `classify` skips skinning characters no view sees. A caster can
   be out of every view and still in a cascade, so `cast` records each view's map planes and the
   next frame's `classify` counts a casting character touching one of them as seen. One frame
   late for a character that enters a map; with no hook registered nothing is recorded and
   `classify` is unchanged.
5. A fade does not reach the shadow, as in the renderer's shadow views.

**Tests** (`euc_char_render/tests/map_shadows.rs`, lavapipe, numbers, no goldens, early return
without an adapter; one sun cascade captured with `LightingHandle::request_capture`).
- `a_character_casts_in_the_cascade`: a character in view casts texels in the cascade that
  match the same mesh drawn as a static GPU-scene caster (IoU), none without the hook;
  `shadows.feature_casters` counts it.
- `a_cut_part_leaves_holes_in_the_cascade`: an opaque body, an alpha-cut card and a translucent
  visor: the card's texels all cast without coverage, about half with a checker, none when every
  texel is below the cutoff; the translucent visor casts none, and the same visor made opaque
  does.
- `an_off_screen_character_still_casts`: a character out of the camera's frustum but in the
  cascade is skinned and casts from the second frame.
- `characters_that_cast_nothing_leave_the_maps_bit_identical`: with the hook registered and the
  character's `cast_shadow` off, the cascade is the same bit for bit as with no hook.
- The existing character tests, `tests/parts.rs` and its golden among them, pass unchanged.

**Settings.** None. Whether characters cast is the character's `cast_shadow` and whether the
app registers the hook; lighting's shadow settings govern the maps.

**Done when.** `cargo test -p euc_char_render -p euc_geometry -p euc_lighting`;
`cargo run -p xtask -- check-deps`, `check-server`, `check-plan`, `check-settings`;
`cargo run -p xtask -- ci`.

**Review.** No new crate edge (lighting names no character type; the character crate names
lighting only in its tests, as before). The maps are bit for bit unchanged with no hook or no
casting character. `char.depth` and `char.depth_cut` are unchanged; any new pipeline is named
in the Built paragraph as a PSO change. No storage buffer is added to the visibility-buffer cull.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md)
(Implementation status); [lighting-gi.md](../../modules/rendering/lighting-gi.md) (Integration
points).

**Built (review).** As the Steps above, in `euc_char_render/src/casters.rs` (new) and
`feature.rs`. `CharacterFeature::casters()` returns the hook; the feature's `prepare` publishes
its frame (each casting, skinned, non-translucent part draw with its index in the visible list,
index range, base vertex, the character's posed sphere and an alpha-cut part's coverage) to a
`Mutex` the hook shares, and clears it at the start of every `prepare`, so the hook never draws
a stale frame. `cast` culls each draw's sphere against each map and keeps, per map, opaque draws
first and cut ones grouped by coverage; `record` binds the map's view (group 0), the scene
(1), the character's own visible list and curvature (2) and, for cut draws, group 3 with the
coverage. `MapCasterDraws::reads` (geometry, provided, empty by default) names `geo.skinned`, and
lighting's cascade and local shadow passes declare a vertex read of every buffer a hook names.
`classify` takes last frame's map planes (moved to this frame's scene origin; dropped when no
lighting cast the frame before). Measured on lavapipe, one 1,024-texel sun cascade over 12 m:
- A 0.8 m box character casts 1,384 texels, IoU 1.000 against the same mesh as a static GPU
  scene caster; 0 texels without the hook; `shadows.feature_casters` is 1.
- A 1 m card's 1,861 shadow texels: all with no coverage, 49.7 % with a 4 × 4 checker at cutoff
  0.5, none with every texel below the cutoff; the body's 1,384 throughout. The translucent visor
  casts none, and made opaque adds more than 200.
- A character 8 m above the camera's frustum: no texels and `unseen` 1 on the first frame; from
  the second, `unseen` 0 and it casts. Without the hook it stays unskinned.
- With the hook and a character whose `cast_shadow` is off, the cascade and the lit frame are
  bit-identical to no hook.

**⚠ PSO change.** Two new pipelines: `char.map_depth` and `char.map_depth_cut`. They are
`char.depth` and `char.depth_cut` with the renderer's shadow raster bias (`SHADOW_SLOPE_BIAS`,
`SHADOW_CONSTANT_BIAS`). Character PSOs need a re-cook. `char.depth`, `char.depth_cut`,
`char.gbuffer`, the translucent pipelines and every lighting, renderer and materials pipeline are
unchanged, and no material hash changes.

Provisional on: CHAR-20 (done), WPART-31 (done), and through them CHAR-16, CHAR-19 and LGT-19
(review). Their person checks carry forward: CHAR-20's `character_parts.png` golden, its PSO
re-cook and character-held coverage; WPART-31's real-hardware runs.

Choices:
- **The character's own visible list, not lighting's buffer.** The hook appends nothing to the
  bytes lighting uploads. The draws use the visible-list indices that the character's own passes
  use, so a map draws exactly the words (slot, cutoff) that `char.shadow_depth` draws, and no
  storage buffer is added anywhere (the visibility-buffer cull is untouched).
- **New pipelines with the raster bias, `char.depth` unchanged.** Lighting's own casters and
  WPART-31's proxies draw with the renderer's shadow raster bias, and lighting's receiver biases
  are tuned to it, so characters match them in the maps. Giving `char.depth` the bias instead
  would change the renderer's own shadow views, which other tests pin.
- **The skinned buffer's read is declared, by name.** `geo.skin` may run on async compute and
  lighting's map passes are lighting's, so the hook names `geo.skinned` and lighting declares it.
  The read is a provided trait method, so WPART-31's existing hooks are unchanged.
- **Off-screen casters are skinned a frame late.** `classify` runs before lighting fits this
  frame's maps, so it uses last frame's planes. A caster entering a map casts from the frame
  after. The other options were to skin every caster (this loses CHAR-05's skip) or to fit the
  maps in the character feature (this duplicates lighting).
- **No setting.** A character's `cast_shadow` and whether the app registers the hook decide it;
  lighting's settings govern the maps.
- **The client registers it.** `euc_client`'s world features pass `CharacterFeature::casters` to
  their `LightingFeature`, so a game's characters cast in play with no code of its own. This is
  the one line outside the character, lighting and geometry crates, and it is what makes the bug
  fixed for games rather than only fixable.

Still open:
- Person check (delegated, Decision Maker, 2026-11-29): met, reviews/done-sweep/batch32-ruling.md P8: a one-time re-cook, for a release note. The PSO change above (two new character pipelines; re-cook).
- Person check (delegated, Decision Maker, 2026-11-29): carried to VER-23, reviews/done-sweep/batch32-ruling.md P1. A run of `tests/map_shadows.rs` on real GPU hardware, and a look at a lit
  character's sun shadow in a viewport (bias and acne at character scale; no golden is added).
- Characters now cast into both the renderer's shadow views and lighting's maps when both exist.
  A later WP could drop `char.shadow_depth` once nothing samples the renderer's shadow views.
- The fade does not reach the shadow, as before. A character faded out by the camera keeps its
  shadow.
- (Delegated, Decision Maker, 2026-11-29: moot: the marking records the status; cargo-deny and Miri ran in b15a.) The eucalyptus MCP server did not connect, so the board was not updated; cargo-deny and Miri
  are not installed here.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch32-ruling.md` row 20; the PSO change met (P8); carry: `map_shadows.rs` on real GPU and the look to VER-23 (P1); record `reviews/done-sweep/CHAR-21.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to aa2a6d64 except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at aa2a6d64 in `ci-logs/done-sweep/extra-b32.log` and `ci-logs/done-sweep/extra-b32-ruler.log` (the standing rule, condition 2). Every dependency is `done`.

### CHAR-22 Character parts share one model transform

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | REND-38, CHAR-20, CHAR-21 | done |

**Goal.** Filed after REND-38 (#745), which left this crate alone. A character with several
materials (CHAR-19) is one hidden GPU-scene instance per part, each with its own full-layout
entry, so every part is its own transform upload, culling sphere and joint palette slot, and
`Characters::set_transform` and `teleport` make one scene call per part. A 3-material hero
moving every frame uploads three transforms, and the feature copies the character's overrides
to each part every frame. Give a character's parts one shared model transform, overrides and
skin palette through REND-38's `GpuScene::spawn_part`, so a character moves with one call and
one upload whatever its part count, with no change to what is drawn.

**Read first.** The character-rendering module spec (Implementation status: part materials,
part domains, shadow casting) and the renderer module spec (GPU scene: models of several
parts). REND-38 (#745) in the renderer build spec (`spawn_parts`, `spawn_part`, `model_parts`,
`SceneStats::uploaded_transforms`, what a teleport does to a model). CHAR-16, CHAR-18,
CHAR-19, CHAR-20 (#744) and CHAR-21 (#750) above (the hidden part instances, `Draw::owner`
and `Draw::instance`, the per-part draw words, the shadow-map hook).

**Change.**
- `euc_char_render/src/feature.rs`: `set_part_materials` adds each later part with
  `GpuScene::spawn_part(character_instance, geometry, material, FLAG_HIDDEN)` instead of
  `GpuScene::spawn`; `Characters::set_transform` and `teleport` make one scene call, on the
  character's own instance; `update_scene` drops the per-frame copy of the character's
  overrides to its parts (the model shares them).
- `euc_char_render/tests/parts.rs`: the tests below.
- Module spec (Implementation status), `progress.md`.

**API.** No public signature changes. `Characters::part_instances` still lists the part
instances; they are now `GpuScene::model_parts` of the character's instance. A game that moved
a part instance directly now moves the whole character (documented on `part_instances`).

**Steps.**
1. Spawn parts with `spawn_part`. A character's instance is already a full-layout skinned
   instance (it has a palette), so its parts join its entry: one transform, previous transform,
   overrides and palette. The entry's sphere is the union of the parts' geometry spheres; every
   part names the character's whole-mesh geometry, so the sphere is the mesh's bit for bit.
2. Move once. `set_transform` and `teleport` call the scene once on the character's instance.
   A teleport after the frame's pose is no motion for every part's transform and the shared
   palette (REND-28's snap through CHAR-18's ECS path keeps working).
3. Drop the overrides copy. A game's tint and emission and `r.char.debug_view`'s colours are
   set on the character's instance and so reach every part.
4. Despawning. The character's despawn removes its own instance and its parts; a character
   whose own instance is despawned behind the handle's back still takes its parts with it
   (REND-38 keeps the entry for the remaining parts, so the orphan sweep stays).
5. Measure before and after: transforms uploaded and CPU time to move N three-part characters
   a frame.

**Tests** (`euc_char_render/tests/parts.rs`, early return without an adapter).
- `a_multi_part_character_moves_with_one_upload`: a three-part character moves; the scene
  uploads one transform (`SceneStats::uploaded_transforms`), its parts are one model
  (`model_parts`), and on the GPU every part reads the same transform and previous transform.
- `a_snap_gives_every_part_zero_motion`: after a move with motion, a teleport after the pose
  gives every part's GPU transform equal to its previous one and one shared palette.
- The CHAR-16 golden (`character_normal_mapped.png`) and CHAR-20 golden
  (`character_parts.png`) are unchanged; `tests/map_shadows.rs` (CHAR-21) and every other
  character test pass unchanged.

**Settings.** None.

**Done when.** `cargo test -p euc_char_render`; `cargo run -p xtask -- check-deps`,
`check-server`, `check-plan`, `check-settings`; `cargo run -p xtask -- ci`.

**Review.** No shader, pipeline or material hash changes (the draw words and bindings are
unchanged); any that does is named loudly in the Built paragraph. No storage buffer is added
to the visibility-buffer cull. No new crate edge. Before and after numbers are in the Built
paragraph.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md)
(Implementation status).

**Built.** As the Change list says, in `euc_char_render/src/feature.rs`.
`set_part_materials` adds each later part with `GpuScene::spawn_part(character_instance,
mesh_geometry, material, FLAG_HIDDEN)`, so the parts join the character instance's full-layout
entry: one transform, previous transform, sphere, overrides and joint palette.
`Characters::set_transform` and `teleport` make one scene call on the character's instance, and
`update_scene` no longer copies the character's overrides to its parts each frame. Despawn and
the orphan sweep (a character whose own instance is despawned behind the handle's back) are
unchanged; REND-38 keeps the entry for the remaining parts until the sweep takes them. No
public signature changes; `part_instances` documents that its instances are the character's
model. A dev-dependency on `euc_verify_harness` (already in the workspace; no new third-party
crate) times the bench.

**No PSO or material hash change.** No shader, pipeline, draw word, binding or material
changes. Every part already drew from its own slot's transform, which held the same values; it
is now the same entry. The entry's sphere is the union of the parts' geometry spheres, and every
part names the character's one whole-mesh geometry, so `sphere_union` returns the mesh's sphere
bit for bit. Re-blessing `character_normal_mapped.png` (CHAR-16) and `character_parts.png`
(CHAR-20) on lavapipe wrote byte-identical files.

Measured (`tests/bench_character_parts.rs`, release, 4-vCPU cloud container, lavapipe; 1,024
characters of three parts, each with its own material, all moved every frame with
`Characters::set_transform`, then the scene's upload and `end_frame`; two runs each):

| | CPU a frame | Transforms uploaded | Bytes uploaded |
|---|---|---|---|
| Before (a full entry a part) | 0.50 to 0.52 ms | 3,072 | 540,672 |
| After (one model a character) | 0.18 to 0.20 ms | 1,024 | 245,696 |
| One part a character (floor) | 0.15 to 0.30 ms | 1,024 | 180,224 |

The after row writes 32-byte records between moved ones because the upload coalesces records
closer than 8 slots (as REND-38's bench).

Tests:
- `tests/parts.rs` `a_multi_part_character_moves_with_one_upload`: the three part instances
  are the character instance's `model_parts`; a still frame uploads no transform; a move
  uploads one (`SceneStats::uploaded_transforms`). On the GPU every part reads the same
  transform, previous transform, sphere and palette, and the move has motion.
- `tests/parts.rs` `a_snap_gives_every_part_zero_motion`: after a posed move with motion, a
  pose then a teleport gives every part's GPU transform equal to its previous one and one
  palette. The motion-vector view over the body and the card equals the still wall's.
- `tests/bench_character_parts.rs` `moving_characters_upload_one_transform_each_whatever_their_parts`
  and the ignored `bench_character_parts_{three,one}`.
- On the old code the first two and the bench check fail: the parts are not one model, there is
  no shared palette (a part names `NO_SKIN`), and 48 transforms are uploaded for 16 characters.
- Unchanged and passing: every other `euc_char_render` test, including CHAR-16's
  `tests/normal_map.rs` and CHAR-20's `tests/parts.rs` goldens, CHAR-21's
  `tests/map_shadows.rs`, the REND-28 snap test in `tests/ecs.rs`, and `euc_client`'s
  `tests/character_poses.rs` (CHAR-18).

Provisional on: REND-38 (done), CHAR-20 (done) and CHAR-21 (done), and through them
CHAR-16, CHAR-19, REND-37 and WPART-31 (done). Their person checks carry forward:
- CHAR-16's and CHAR-20's goldens;
- CHAR-20's and CHAR-21's PSO re-cooks;
- the character-held coverage;
- CHAR-21's real-hardware run of `tests/map_shadows.rs`.

Choices:
- **The character's own instance is the model's anchor.** Parts are added to it with
  `spawn_part`, not spawned together with `GpuScene::spawn_parts`. `spawn_parts` would make the
  character's instance and its parts at once, but `set_part_materials` can also add parts to a
  character that already exists. One path for both keeps `spawn` and the ECS path unchanged.
- **Parts stay `FLAG_HIDDEN` and keep their own slot.** Each part still needs a slot of its own
  for its material, which the draw words name. The renderer and lighting skip hidden instances.
  The cast flag is still the character's (`Draw::cast_shadow`), so CHAR-21's hook and the
  renderer's shadow views see the same draws as before.
- **The orphan sweep stays.** When the character's own instance is despawned directly, REND-38
  hands the entry to the next part, so the parts would otherwise keep drawing nothing but
  holding slots. The sweep still despawns them on the next frame.
- **No setting.** Sharing is always right for a character's parts: they are one skinned mesh
  and can never move apart.

Still open:
- A game that moved a part instance directly (`part_instances` and `GpuScene::set_transform`)
  now moves the whole character. Nothing in the engine did this, and the doc comment says so.
- A part still costs a slot and a 32-byte record. Dropping the hidden part instances altogether
  (the draw naming the material directly) would need the scene's materials to reach the
  character draw without a slot.
- (Delegated, Decision Maker, 2026-12-08: met, every dependency is `done`, reviews/done-sweep/batch37-ruling.md row 3.) Person check: carried forward from the dependencies, listed under Provisional on above.
- (Delegated, Decision Maker, 2026-12-08: moot: the marking records the status.) The eucalyptus MCP server did not connect, so the board was not updated; cargo-deny and Miri
  are not installed here.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch37-ruling.md` row 3; record `reviews/done-sweep/CHAR-22.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips). Every dependency is `done`.

### CHAR-23 Characters and the skinned bin read the material's normal map

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-16 | todo |

**Scope (as outlined).** Filed by the CHAR-16 done ruling (`reviews/done-sweep/batch27-ruling-A.md` P11). CHAR-16 holds a character's
normal map on the character (`set_normal_map`), since `euc_char_render` has no edge to
`euc_materials`. Once the GPU scene's materials have texture slots (or bindless textures land),
characters and the renderer's own skinned bin read the material's normal map, and
`set_normal_map` becomes a shim. The unpacking and frame already match materials', so the switch
is invisible in the image. The part coverage CHAR-20 holds on the character
(`set_part_coverage`: the alpha-cut texture and cutoff) is read from the material too, so
`set_part_coverage` becomes a shim (added by the CHAR-20 done ruling, `reviews/done-sweep/batch31-ruling.md` F2).

**Tests.** `character_normal_mapped.png` holds with the map read from the material, and `character_parts.png` holds with the coverage read from the material.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md), CHAR-16.

### CHAR-24 Character passes within WebGPU's storage budget

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | REND-48 | done |

Marked done: `reviews/done-sweep/p4w-batch-a-ruling.md` (delegated, Decision Maker, 2026-12-02). Met by REND-48, merged as c144f777 (#912); filing D1 is in VER-42.

**Goal.** Filed by the RHI-35 audit (`plans/p4w-rhi35-audit.md`; ruling
`reviews/p4w-rhi35-plan-ruling.md` Q1 and Q2). The character depth, G-buffer and map-depth passes
(vertex 9) and the translucent passes (fragment 11) keep their own bindings within the 5 storage
buffers per stage that REND-48 leaves. It re-sizes itself from REND-48's recount when it starts,
and is closed as met by REND-48 if the recount shows nothing is left.
- Met by REND-48 (#912): the recount (`ci-logs/p4w/rend48-recount-counts.log`) finds no
  pipeline of this module over 8 in a stage, and its tests pass under the profile at 8
  (`ci-logs/p4w/rend48-web-profile-at-8.log`). Person check delegated by Ollie; ruling
  `reviews/p4w-pr912-review.md`. Marked done with REND-48.

**Tests.** euc_char_render's GPU tests pass under `EUC_RHI_WEB_PROFILE=1`; its entries leave
VER-42's allow-list.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md).

### CHAR-25 A lighter mesh for each level of detail

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-05 | review |

**Goal.** A character mesh can name a lighter mesh for the near and the crowd LOD, on the same
skeleton, so a far character stops costing its full mesh. Filed with CHAR-07's ruling
(`reviews/char07-char25-ruling.md`).

**Tests.** `a_character_draws_a_lighter_mesh_at_each_lod`,
`morph_weights_follow_a_character_through_its_lods`, `lods_that_do_not_fit_are_refused`,
`a_horde_is_one_draw_and_holds_no_skinned_vertices`, `a_horde_at_the_camera_overflows_to_the_crowd`,
`a_character_on_an_edge_does_not_flicker`, and geometry's
`a_released_instance_holds_no_vertices_and_morphs_are_shared`.

**Done when.** `cargo test -p euc_char_render -p euc_geometry`; `cargo run -p xtask -- ci`.

**Built.** `Characters::set_mesh_lods` with `CharacterLods` and `CharacterLodMesh`,
`CharacterLodChain::near_cap` (`r.char.near_cap`, live, default 56), `LOD_HYSTERESIS`, and
`CharacterTier` as a component. Geometry's `Skinning` gained `set_source`, `release`,
`add_released`, `set_shared_morphs` and `still_morphs`; the GPU scene `still_skin`.

**Still open:**
- A character only a shadow map sees competes for hero and near places by distance with those a
  camera sees, as heroes did before. Ranking the camera's first would swap meshes as it turns.
- The competitive limit of 16 characters at LOD0 and LOD1 is CHAR-12's.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md), LOD selection.

### CHAR-26 Cook baked crowd clips (`.manimtex`)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-07 | todo |

**Scope.** A cook step that bakes a skeleton's crowd clips offline, where CHAR-07 bakes them when
the game loads: the versioned `.manimtex` header with a skeleton check, identical bytes for
identical input, the packed-half format, and the resident budget (32 MB, hard limit 48 MB)
reported. Clip sets can be removed too (`Characters::add_crowd_animation` keeps each until the
feature is destroyed), so a game that loads sets by level does not grow.

**Tests.** The cooked set's palettes against `CrowdBake`'s; the same bytes from two cooks; a file of
another skeleton refused.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md), Data formats and schemas.

## Module rules for implementers

1. Characters go through the standard material and lighting paths; no private lighting.
2. Every skinning path has a CPU reference within tolerance.
3. Silhouettes stay readable: LOD changes never shrink a silhouette past the table's limit.
