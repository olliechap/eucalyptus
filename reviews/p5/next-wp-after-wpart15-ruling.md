# Next stream A WP after WPART-15: choice and expansion ruling (Decision Maker, delegated, 2026-12-18)

The stream A implementer asked which of the nine P5 outlines `xtask plan --ready` offers stream A
should be built next, and for that outline expanded into a full WP that one agent can finish and
test in this container (a few CPU cores, lavapipe and no GPU, no network for new crates, no person
to ask for weeks). Ollie is away, and the standing instruction sends this decision here. Nothing in
this ruling marks an Open section Decided (R16).

Read for this ruling, at the worktree's head cfc36379 (WPART-15 on top of NARR-09, BEH-11 and
ANIM-11): AGENTS.md; `docs/game-engine/build/README.md` (milestones, rules, WP format);
`reviews/p5/wpart15-ruling.md` (format and the earlier "why not" list), `anim11-ruling.md` (R2, R6)
and `stream-a-pr-batching-ruling.md`; the outlines of ANIM-10, CHAR-07, CHAR-08, CHAR-11, ENV-07,
ENV-24, SCRIPT-07, TERR-13, VFX-17 and WPART-16, and ANIM-27; CHAR-18 and CHAR-24 in full; the roadmap
P5 row and P5 → P6 gate and `phase-5-open-city.md`; the character rendering module spec
(Implementation status, What to build 13 to 15, LOD selection, Crowds, Frame placement, Public API
sketch, Data formats, Integration points, Interface requests, Performance budgets, Testing, Task
slicing, Invariants, Known traps, Human review required, Risks and open questions, Design
decisions); `character-rendering.settings.ron`; `progress.md` (matrix row 67, status row 19, section
19); `verify/baselines/reference/euc_char_render.json`; VER-20; `docs/guide/README.md` and
`docs/what-to-use.md`. Code:
- `euc_char_render`: `src/lib.rs`, `src/feature.rs` (`DRAW_WGSL`, `vs_deformed`, `fs_character`,
  `DRAW_WORDS`, `GBUFFER_PASS`, `Characters::{add_mesh, spawn, set_pose_rows, set_transform,
  teleport, bounds}`, `register`, `extract`, `update_scene`, `sync_ecs`, `classify`,
  `sphere_in_frustum`, `prepare`, `build`, `KEYS`, `apply_setting`, `counters`, `debug_tint`),
  `src/lod.rs` (`CharacterLod::Crowd`, `CharacterLodChain::classify`), `src/components.rs`,
  `Cargo.toml`, tests `characters.rs`, `ecs.rs`, `skin.rs`;
- `euc_renderer`: `src/mesh.rs` (`SKINNED_STRIDE` 80, `SKINNED_UV1_OFFSET`, `SKINNED_TANGENT_OFFSET`,
  `MeshPool::{upload, single, range, skinned_vertices, indices}`), `src/deferred.rs`
  (`vertex_layout`, `pub(crate)`; `DebugView`), `src/shaders.rs` (`skin_point`, `skin_normal`,
  `skin_tangent`, `affine_*`, `instance_*`, `visible` at group 2 binding 0), `src/scene.rs`
  (`spawn`, `FLAG_HIDDEN`);
- `euc_rhi`: `Format::Rgba32Float`, `BindingType::TEXTURE_2D_UNFILTERED`,
  `CommandEncoder::draw_indexed(index_count, instance_count, first_index, base_vertex,
  first_instance)`;
- `euc_geometry`: `src/skinning.rs` (`SkinSource`), `src/timing.rs` (`PassTimings`), `tests/bench.rs`
  (`bench_crowd_skinning`, the "not measured" rule);
- `euc_animation`: `src/lod.rs` (`PhaseOnly::{new, clip, clip_key, drawn_phase, sample_pose}`,
  `crowd_clip_key`), `src/crowd.rs` (`CrowdAnim`), `src/ecs.rs` (`ModelFacing`,
  `model_placement_of`), `src/pose.rs` (`write_palette`, `Placement`), `src/mclip.rs` (format
  conventions), `src/fixture.rs`, `tests/crowd.rs`;
- `euc_physics`: `TickAlpha`, `drawn_transform`, `drawn_snaps`;
- `euc_client`: `src/character_poses.rs`, `src/features.rs` (`WorldFeatures::add`), `Cargo.toml`
  (`world` feature, `[[test]]` entries), `tests/character_poses.rs`;
- the absence of a cloth simulation (`ClothSim`) in `euc_physics`, of any WASM runtime in
  `Cargo.lock`, and the HLOD cook's own note that proxies have "no baked material atlas (v2)"
  (`euc_world_cook/src/hlod.rs`).

## Question 1: which WP next

**Ruling: CHAR-07 Crowds with animation textures**, expanded below, with Depends on
`CHAR-05, ANIM-11`.

Why:
- **It is on the P5 → P6 gate.** The gate asks for "the densest districts at the P5 population
  budgets". The spec's P5 split for 1,000 pedestrians is about 32 on the GPU skinning path, about
  200 crowd bodies skinned from animation textures, and the rest impostors. Today every drawn
  character goes through geometry's compute skinning, whose budget row covers about 64. Without
  CHAR-07 the population budget cannot be met at all, and CHAR-08 (impostors, whose other
  dependency GEOM-05 is done) cannot start.
- **It finishes the work this stream just did.** ANIM-11 (in this stack) built the crowd's
  animation side and stopped at the render boundary on purpose: `PhaseOnly::clip_key`,
  `drawn_phase` and `sample_pose` exist only for this WP to read (anim11 ruling R2, R6). Until
  CHAR-07 lands, a demoted pedestrian has no pose to draw.
- **It is feasible here.** The draw is checkable on lavapipe against a CPU twin, as CHAR-02,
  CHAR-16 and CHAR-18 were. The GPU timing row is measured the way GEOM-04's
  `bench_crowd_skinning` is: recorded on hardware with timestamps, "not measured" on lavapipe,
  carried as a person check. The baseline row `euc_char_render::bench_crowd_p5` already exists
  with no samples. No new crate, crate edge, setting decision or Open question is needed.
- **Its risk is bounded.** The draw reuses the character feature's G-buffer fragment, the GPU
  scene's transforms and motion vectors, and the mesh pool's skinned vertices. The new GPU code
  is one vertex entry point and one pass.

Why not the others:
- **ANIM-10 Motion matching (XL)** is the strongest alternative: CPU-only, deterministic, and
  listed for animation v2. It is twice the size, adds hero quality rather than a gate item, and
  needs a large motion set to tune, which tests would have to generate. It is the natural next
  pick after CHAR-07, cut to a database and query first.
- **ENV-07 Ocean (L)** is checkable on lavapipe (GPU and CPU agree), but the ocean is not on the
  P5 gate, and its "within ENV-20's numbers" half is a timing judgement for the reference machine.
- **VFX-17 (M)** and **ENV-24 (M)** are polish (lit fireballs and hero smoke; flying through
  clouds). Neither is on the gate, and ENV-24's temporal rejection and shadows are judged by eye.
- **WPART-16 (L)**: its index half came with WPART-12. What is left is the HLOD material atlas,
  which needs textured materials on proxies that the GPU scene's factor-only standard material
  cannot show until MAT-08 (see the CHAR-23 verdict in `wpart15-ruling.md`), and GPU screen-size
  estimation, whose value shows only in timing.
- **CHAR-11 (M)** reads `ClothSim::positions()`. There is no cloth simulation in `euc_physics`.
- **SCRIPT-07 (XL)** needs a WASM runtime crate. None is in `Cargo.lock`, the network is closed,
  and the crate would need a licence review.
- **TERR-13 (XL)** needs mesh shaders, which lavapipe and the wgpu path here do not offer.
- **CHAR-23** stays blocked on MAT-08 (`wpart15-ruling.md`, CHAR-23 verdict).

## What the code has, and the gaps that shape the ruling

1. **The character draw.** `CharacterFeature` (`feature.rs`) draws every character from
   geometry's compute-skinned buffer with `vs_deformed` and `fs_character` (`DRAW_WGSL`). Its
   pipelines use the layouts `[view, scene, char.visible, char.normal_map]`. Group 2 binding 0
   is `visible`, `DRAW_WORDS` (9) words a draw. Each character is a hidden GPU-scene instance
   (`FLAG_HIDDEN`), so the scene keeps its transform, its previous transform and its material.
   `fs_character` writes the G-buffer from `CharOut` and reads only `in.*`, the scene and group 3.
   The pass is `char.gbuffer`, timed through geometry's `PassTimings`.
2. **The LOD chain classifies but does not change the draw.** `CharacterLod::Crowd` exists
   (`lod.rs`) and is chosen by the table, but "every LOD still draws the character's own mesh".
3. **The mesh pool already holds what a bone-texture vertex shader needs.** Skinned vertices are
   80 bytes: position (0), normal (12), uv (24), four `u16` joints (32), four `f32` weights (40),
   uv1 (`SKINNED_UV1_OFFSET` 56) and tangent (`SKINNED_TANGENT_OFFSET` 64).
   `MeshPool::skinned_vertices()` and `indices()` are public. `deferred::vertex_layout(true)`,
   which lays these out, is `pub(crate)`, and only the uv1 and tangent offsets are named
   constants.
4. **The renderer's own vertex skinning** (`shaders.rs` `skin_point`, `skin_normal`,
   `skin_tangent`) reads `scene_palette`. Its helpers `affine_point`, `affine_normal`,
   `affine_vector`, `instance_point`, `prev_instance_point`, `instance_normal` and
   `instance_tangent` are in `SCENE_WGSL` and can be reused.
5. **The RHI** has `Format::Rgba32Float`, `BindingType::TEXTURE_2D_UNFILTERED` (sampled in the
   vertex stage with `textureLoad`), and an instanced `draw_indexed` with `first_instance`.
   CHAR-24 keeps this module within WebGPU's storage budget, and `EUC_RHI_WEB_PROFILE=1` tests it.
   WebGPU allows 4 bind groups and a 2D texture side of 8192 by default.
6. **Animation's side** (ANIM-11, review, in this stack): `PhaseOnly` with `clip_key()` (FNV-1a of
   name, `0x00`, `skeleton_hash`; `crowd_clip_key` computes the same), `drawn_phase(alpha)` and
   `sample_pose(skeleton, out)` (the clip at `phase × duration`, root held). `CrowdAnim` entities
   are promoted to a graph within `anim.lod_distances_m.quarter` (80 m) and demoted past 96 m.
   Demotion removes the graph components and inserts `PhaseOnly`. `ModelFacing` turns the model
   about +Y. `Pose::write_palette(skeleton, placement, camera, out)` gives the palette times
   inverse binds.
7. **The bridge pattern** is `euc_client::character_poses` (CHAR-18). `euc_char_render` may not
   link `euc_animation` (CHAR-D5), so the client crate, whose `world` feature links both, joins
   them with an `Extract` system that a game installs beside `AnimationPlugin`.
8. **There is no `.manimtex` cook.** The asset pipeline is L1 and cannot link `euc_animation`.
   The `.mclip` format (`mclip.rs`) shows the conventions: magic, version, little-endian, one
   encoding, a reader that refuses.
9. **Budgets.** `bench_crowd_p5` (≤ 0.20 ms GPU, hard limit 0.40 ms, 200 bodies) has a baseline
   row with no samples. GEOM-04's bench shows the lavapipe rule.
10. **Settings.** The file has 9 keys, 2 of them live (`r.char.lod_distances_m`, `r.char.hero_cap`).
    `r.char.animtex` and `r.char.lod2_cap` (default 400) are not live. `r.char.debug_view` has a
    `batch` choice (phase 5) that nothing implements. The build spec's "9 keys, none live" is stale.
11. **Disk.** 7.6 GB is free now, not 14 GB. A debug build of the touched crates' tests and one
    `xtask ci` fit. An extra release build may not.

## Rulings

**R1. Scope.** CHAR-07 builds:
- **The animation texture** (`AnimTexture`): bone palettes per clip frame, its `.manimtex` v1
  bytes, limits, and the CPU twin of what the shader samples.
- **The bake** in `euc_client` (`bake_crowd_atlas`): a skeleton's clips sampled at 30 Hz through
  animation's own sampler.
- **Crowd members** (`Crowds` handle): crowd meshes bound to an atlas, members as hidden GPU-scene
  instances, set by clip and phase.
- **The crowd draw**: `vs_crowd` skinning four influences from the atlas with `textureLoad`, one
  instanced draw per crowd mesh (`CrowdRenderBatch`) per view, in a timed `char.crowd` pass into
  the G-buffer with `fs_character`, with motion vectors from last frame's phase.
- **The ECS path**: `CrowdCharacter` and `CrowdFrame`, extracted and synced like characters.
- **The client glue** (`install_crowd_frames`) that writes `CrowdFrame` from `PhaseOnly`, so a
  pedestrian is drawn as a crowd body exactly while animation runs it as a phase. The rule that an
  entity is never drawn by both paths.
- **The `batch` debug view, crowd stats and counters.**
- **`bench_crowd_p5`** and its headless twin.

**R2. Cut and filed (new outlines below).**
- **Crowd shadows** (renderer shadow depth and lighting's maps through CHAR-21's hook): **CHAR-25**.
  CHAR-07 members cast no shadow.
- **Appearance from the agent seed** (CHAR-D4: variant table, outfits, the skin model on crowd
  bodies, several parts and alpha-cut parts, the same variant on promotion): **CHAR-26**.
  CHAR-07 members draw one opaque standard material each.
- **Atlases in the cook** (the `.manimtex` a game ships, byte for byte the bake's, and the
  resident total under `MemTag::Character`): **CHAR-27**. CHAR-07 bakes at load.
- **`r.char.lod2_cap`**: meaningless without impostors to drop to, so it goes to CHAR-08 (a Scope
  sentence).
- **Not filed**, and listed in the spec's "Still to do":
  - `r.char.animtex` off (it would need a CPU-palette path for `PhaseOnly` entities);
  - packed-half palettes;
  - classification and batch build as `TaskPriority::High` jobs (done inline in `prepare` here);
  - zero allocations in extract (the crowd extract allocates as the character extract does);
  - two-clip crossfades in the draw, which ANIM-27 already says it will file with its CHAR change.

**R3. The animation texture.** `AnimTexture` lives in `euc_char_render` (`src/anim_texture.rs`).
- **Content:** `joints` (`u16`, at least 1), `bake_hz` (`f32`, 1 to 120), a clip table, and rows. A
  row is one frame: per joint the 12 floats of the palette entry (three rows of four, row-major, in
  skeleton space, times the inverse bind), as `CharacterPose` holds them.
- **Row 0 is the bind row**: every joint the identity. Clips follow in the order added. Each clip
  is `AnimTextureClip { key: u64, first_row: u32, frames: u16, duration_s: f32 }`, its rows
  contiguous from `first_row`. `CrowdClip(u16)` is a clip's index in the table.
- **`add_clip`** refuses: a duplicate key; `frames` of 0 or past `u16::MAX`; rows that are not
  `frames × joints` entries; a non-finite value; a non-finite or non-positive `duration_s`; or a
  result past the limits.
- **Limits:** `MAX_ANIMTEX_DIM = 8192` (WebGPU's default texture side). `joints × 3 ≤ 8192` (so at
  most 2730 joints) and total rows `≤ 8192`. Larger casts use several atlases.
- **The GPU texture** is `Rgba32Float`, `joints × 3` texels wide and `rows` high. Texel
  `(3j + r, row)` is row `r` of joint `j`'s matrix. Packed half is not built.
- **The twin** is `sample_rows(clip: Option<CrowdClip>, phase: f32, out: &mut Vec<[f32; 12]>)`,
  exactly the shader's arithmetic:
  - `p = phase.rem_euclid(1.0)`, with NaN or infinite treated as 0;
  - `f = p × frames`, `a = min(floor(f), frames − 1)`, `b = (a + 1) % frames` (every clip loops,
    since `PhaseOnly` wraps), `t = f − a`;
  - each float is `row[a] + (row[b] − row[a]) × t` (WGSL `mix`);
  - `None` (an unbaked clip, R9) gives the bind row.
- **`.manimtex` v1**, every number little-endian, one valid encoding:

  | Bytes | Field |
  |---|---|
  | 4 | magic `MATX` |
  | 2 | version (1) |
  | 2 | format: 0, `Rgba32Float`, three texels a joint |
  | 2 | `joints` |
  | 2 | `clips` |
  | 4 | `rows`, the bind row included |
  | 4 | `bake_hz` (`f32`) |
  | 4 | zero |

  Then `clips` entries of 24 bytes: `key u64`, `first_row u32`, `frames u16`, 2 zero bytes,
  `duration_s f32`, 4 zero bytes. Then `rows × joints × 12` `f32`. Nothing may follow.
- **`from_bytes`** refuses, with `AnimTextureError::Malformed` saying what, and never panics on:
  - a bad magic, version, format or padding;
  - a size that does not match the counts;
  - a bind row that is not the identity;
  - clips that do not tile rows 1.. in order;
  - a duplicate key;
  - any limit or non-finite value.
- `to_bytes(from_bytes(b)) == b` for every accepted `b`.
- The spec's sketched header `{clips, frames, bones, format}` gains magic, version, row count and
  the key table. That is recorded as a difference.

**R4. The bake.** `euc_client::bake_crowd_atlas(skeleton, clips, hz)` (feature `world`):
- For each clip in order: `frames = max(1, round(duration_s × hz))`. Frame `f` is the clip at phase
  `f / frames`, sampled with `PhaseOnly::new(clip, f / frames, 1.0).sample_pose(skeleton, ..)`,
  which is the same function the CPU reference and promotion use.
- The palette is written with `Pose::write_palette(skeleton, Placement::new(WorldPos::ORIGIN,
  Quat::IDENTITY), WorldPos::ORIGIN, ..)`: skeleton space, **no facing**. Facing is applied to the
  member's instance (R8), so one atlas serves entities with any `ModelFacing`.
- The key is `crowd_clip_key(&clip.name, clip.skeleton)`, equal to `PhaseOnly::clip_key`.
- `joints = skeleton.len()`. A clip for another skeleton, `hz` outside 1 to 120, or an atlas past
  the limits is refused with `CrowdBakeError`. It never panics.
- `CROWD_BAKE_HZ = 30.0` is the spec's rate. It is a constant of the data, not a setting.
- Two bakes of the same clips in the same order give the same bytes.

**R5. Crowd members.** A `Crowds` handle (cloneable, behind a mutex like `Characters`) comes from
`CharacterFeature::crowds()`.
- **`add_atlas(device, AnimTexture)`** uploads the texture and keeps the atlas. Atlases are freed
  in `CharacterFeature::destroy` (REND-55).
- **`add_mesh(device, scene, &MeshData, atlas)`**:
  - uploads a skinned mesh to the pool (`MeshPool::upload`, `single`);
  - refuses a mesh that is not skinned (`NotSkinned`), an unknown atlas, or a joint index ≥ the
    atlas's joints (`CrowdJoints`);
  - computes **one bounding sphere per clip, and one for the bind row**: the sphere holding every
    vertex skinned at every frame of that clip by the CPU twin, in model space.

  A crowd mesh draws its whole index range with one material. Its parts are CHAR-26's.
- **`spawn(scene, CrowdDesc)`** makes a scene instance with `FLAG_HIDDEN` and no
  `FLAG_CAST_SHADOW`, the mesh's geometry and the member's material. It registers nothing with
  geometry's `Skinning`, so the spec's invariant 2 holds: LOD2 creates no `SkinnedMesh`.
- **`set_frame(id, clip, phase)`**, `set_transform`, `teleport`, `despawn`, `bounds`, `instance`,
  `len`, `stats` and `batches`, as the API block says.
- **Previous frame.** Each member keeps the clip and phase it was drawn with last frame, for
  motion vectors. A member's first draw, a clip change, a `teleport` and an ECS snap draw with
  previous = current, so there is no motion. The scene instance teleports as characters' do
  (REND-28).

**R6. What draws as a crowd body.** The render form follows the animation form:
- An entity is drawn as a crowd member exactly when it has `CrowdCharacter`, `WorldTransform` and
  `CrowdFrame`.
- The client glue (R8) keeps `CrowdFrame` on an entity exactly while it has `PhaseOnly`.
- The character feature's extract skips a `SkinnedCharacter` entity that has a `CrowdFrame`
  (`Without<CrowdFrame>`).

So a pedestrian with both components is drawn by one path on every frame: the GPU skinning path
while promoted, the crowd path while demoted. On the swap frame the old path's instance is
despawned and the new one spawned with no motion.

`CharacterLodChain`, its table and `CharacterLod::Crowd` are unchanged. A graph-driven character
the table puts at `Crowd` still draws its own mesh, since a graph pose is not a clip frame. **No LOD
distance or cap changes** (Human review required). This leaves a known gap. Animation promotes
within 80 m, so crowd bodies appear from about 80 to 96 m, while the table puts LOD2 at 25 to 80 m.
Closing it is a person's call on the table, or a game's on `anim.lod_distances_m.quarter`. It is
recorded in Implementation status and the PR, not decided here.

**R7. The draw.**
- **Pipeline `char.crowd`**: vertex `vs_crowd`, fragment `fs_character` unchanged, the G-buffer's
  five colour targets and depth as `char.gbuffer`, back-face culling.
  - Layouts: `[view, scene, char.crowd, char.normal_map]`. Group 2 is a new layout: binding 0 the
    crowd words (storage, vertex, the `visible` name `fs_character`'s module already declares) and
    binding 2 the atlas (`TEXTURE_2D_UNFILTERED`, vertex).
  - Group 3 binds the flat normal and white coverage stand-ins.
  - That is 4 groups, within WebGPU's limit. If the shader module cannot be shared because of the
    group 2 declarations, give `vs_crowd` its own module that includes `fs_character`'s source
    unchanged.
- **The vertex layout** is the mesh pool's skinned one, built in `crowd.rs` from the offsets
  `deferred::vertex_layout(true)` uses, with a comment naming it. `euc_renderer` is not changed.
- **Words per instance** (`CROWD_WORDS`, 8): the scene slot entry (as characters' word 0), the
  current clip's first row and frames, the current phase (`f32` bits), the previous clip's first
  row and frames, the previous phase, and the model word.
  - The model word is 0, or `PROFILE_DEBUG_BIT` under the `profile` view, so crowd bodies show
    grey there.
  - `CharOut`'s fade, curvature, eye, normal-map and cutoff fields are 0.
- **`vs_crowd`**:
  - fetches the two frames' three texels per influence with `textureLoad` and mixes them (R3);
  - skins position, normal (`affine_normal`) and tangent (`affine_vector`) over four influences
    as the renderer's `skin_point` and `skin_normal` do;
  - skins the previous position at the previous clip and phase;
  - places the results with `instance_point`, `prev_instance_point`, `instance_normal` and
    `instance_tangent`, and returns `finish(..)` as `vs_deformed` does.

  The palette-fetch and skin functions are a public `CROWD_SKIN_WGSL` string, so a test can run
  them in compute (module rule 2).
- **Culling and batches** run once a frame in `prepare`. A member is drawn when its clip's sphere
  (R5), placed at its transform and scaled by its largest scale axis, is inside any non-shadow
  view's frustum (`sphere_in_frustum`), or when there are no views. Shadow views and lighting's
  maps are ignored (CHAR-25).
  - Drawn members are sorted by (crowd mesh, member id). Each mesh's run is one
    `CrowdRenderBatch`: one `draw_indexed(index_count, instances, first_index, base_vertex,
    first_instance)` per view, from the pool's skinned vertex and index buffers.
  - The words buffer is written once a frame and grows by doubling (`grow`).
  - The sort and word buffers are kept across frames.
  - Materials do not split batches: each member's material is its scene instance's.
- **Pass `char.crowd`** at `InsertionPoint::VisibilityBuffer`, after `char.gbuffer`, timed under
  its own `PassTimings` name, so `bench_crowd_p5` reads crowd time alone. It is added only when a
  batch exists.
- **Opaque only.** A member's material is drawn in the G-buffer whatever its domain. Translucent
  and alpha-cut crowd materials are CHAR-26's, and the rustdoc says so.

**R8. ECS and the client glue.**
- **`CrowdCharacter { mesh: CrowdMeshId, material: MaterialId, scale: Vec3 }`**, with `new(mesh,
  material)`.
- **`CrowdFrame { clip_key: u64, phase: f32, facing: f32 }`**: the clip by key, the drawn phase,
  and the model's turn about +Y in radians.
- The feature's extract copies `(Entity, &CrowdCharacter, &WorldTransform, &CrowdFrame)` with
  `drawn_transform` and `drawn_snaps`, sorted by entity bits, into its own render-world slot.
  `update_scene` syncs members as `sync_ecs` syncs characters:
  - spawn on arrival, despawn when the entity or its `CrowdFrame` goes;
  - the instance at the drawn rotation times `Quat::from_axis_angle(Vec3::UP, facing)`;
  - teleport on a `drawn_snaps` change;
  - the clip from the mesh's atlas by key (`AnimTexture::clip`).
- **`euc_client::install_crowd_frames(world)`** adds the `Extract` system `client.crowd_frames`
  (`CROWD_FRAMES`) once per world, after `anim.palette` as `client.character_poses` is. For every
  entity with `CrowdCharacter`, in entity order:
  - with `PhaseOnly`, it writes `CrowdFrame { clip_key: p.clip_key(), phase:
    p.drawn_phase(alpha), facing }`. `alpha` is `TickAlpha`, taken as 1 when absent, NaN or ≥ 1,
    and 0 below 0 (animation's `blend_alpha` rule). `facing` is `ModelFacing`, or 0 without one.
  - without `PhaseOnly`, it removes any `CrowdFrame`.

  It returns how many it wrote. Its scratch keeps the entity list. A game installs it beside
  `AnimationPlugin` and `install_character_poses`.
- `WorldFeatures` gains `pub crowds: Crowds`. `FEATURES` is unchanged, since the crowd draw is part
  of `char.characters`.

**R9. Unbaked clips.** A `CrowdFrame` whose key the mesh's atlas lacks, or a handle member with
`clip: None`, draws the bind pose (row 0) with the bind sphere. It is counted in
`CrowdStats::unbaked` and the `crowd_unbaked` counter. A T-posed body in a capture is easier to
trace than a missing one. It is never an error and never a panic.

**R10. Debug views, stats and counters.**
- `CharacterDebugView` gains `Batch`, parsed from `batch` (the settings file's existing phase-5
  choice):
  - crowd members are tinted `PROFILE_PALETTE[batch index % 16]`;
  - characters are tinted grey (0.5);
  - turning it off restores the overrides, as `apply_debug_view` does for the others.
- `lod` tints crowd members with `debug_tint`'s `Crowd` colour.
- `CrowdStats { members, drawn, culled, batches, unbaked, atlas_bytes }` is kept per prepared
  frame.
- `CharacterFeature::counters` gains `crowd_members`, `crowd_drawn`, `crowd_batches` and
  `crowd_unbaked`.
- `CharacterStats` and its LOD counts are unchanged: crowd members are not characters.

**R11. The bench and the budget.**
- `tests/bench_crowd.rs` (ignored, `bench_crowd_p5`) draws 200 members spread over 25 to 80 m in
  one 2560 × 1440 view, all in view, with this content:
  - a generated tube of about 2,000 triangles over 16 joints;
  - an atlas of three 2 s clips at 30 Hz.

  It records the `char.crowd` pass with `euc_verify_harness::bench::{exclusive, sample_count,
  record}` as `euc_char_render::bench_crowd_p5`. On a software adapter or without timestamps it
  prints "not measured" and records nothing (GEOM-04's rule).
- `the_crowd_draws_headless` runs the same scene at 320 × 180 on any adapter, in plain
  `cargo test`.
- The baseline file is not changed (its row exists).
- The PR states the person check for whoever marks CHAR-07 done to carry into VER-20: "Person
  check: CHAR-07: `bench_crowd_p5` on a GPU with timestamps, against the LOD2 bone-texture row
  (≤ 0.20 ms, hard limit 0.40 ms); on lavapipe it records nothing." The PR does not edit VER-20
  (stream B's).

**R12. Settings.** No key is added, and none becomes live.
- `r.char.animtex` stays without `live` (R2).
- `r.char.lod2_cap` stays without `live` (CHAR-08).
- `r.char.debug_view`'s help text gains one sentence: "Crowd batch colours crowd bodies by the
  batch they draw in, and characters grey."
- `cargo run -p xtask -- check-settings` must pass. The build spec's settings line becomes
  "9 keys, 2 live".

**R13. Crates, layers, dependencies.** No new crate, crate edge, third-party dependency, golden or
baseline.
- **`euc_char_render`**: `src/anim_texture.rs` and `src/crowd.rs` are new. `src/components.rs`,
  `src/feature.rs` and `src/lib.rs` change. New tests. `Cargo.toml` does not change.
- **`euc_client`** (KERN's crate; CHAR-18 is the precedent): `src/crowd_frames.rs` is new.
  `src/lib.rs` (exports), `src/features.rs` (`WorldFeatures::crowds`) and `Cargo.toml` (one
  `[[test]] name = "crowd_frames"`, `required-features = ["world"]`) change, plus
  `tests/crowd_frames.rs`. Nothing else in `euc_client`. The PR's first lines say this.
- `euc_animation`, `euc_renderer`, `euc_geometry` and `euc_rhi` are not changed. If any of them
  must change, stop (below).

**R14. Docs.** As listed at the end. A game making a 3D city uses this directly, so
`docs/what-to-use.md` gains a row. No guide page covers 3D characters today, so none is added and
the `make-a-game` skill is unchanged, as ANIM-11 did.

**R15. Who reviews what.** This ruling stands in for a person on the `.manimtex` v1 encoding
(R3), a new cooked-data format, under Ollie's delegation. No shading-model id is assigned, and no
LOD table entry, distance or cap changes. Those stay under Human review required.

**R16. Open sections.** Nothing here decides an Open item.
- The open question "should LOD2 store vertex animation textures instead of bone palettes when
  crowd meshes drop under 500 vertices?" stays open. CHAR-07 builds the bone palettes the spec's
  Crowds section already prescribes and adds no second format.
- The population request (`appearance_seed` on `PopulationMember`) is CHAR-26's.
- Animation's Open question on who chooses a crowd character's clip is untouched.

The PR must not edit "Risks and open questions", Design decisions or the Definition of done boxes.

## The full WP (replaces the CHAR-07 outline in `docs/game-engine/build/rendering/character-rendering.md`)

````markdown
### CHAR-07 Crowds with animation textures

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | CHAR-05, ANIM-11 | todo |

**Goal.** Crowd bodies drawn from animation textures, the spec's LOD2. A skeleton's clips are
baked at 30 Hz into a bone-palette atlas (`AnimTexture`, `.manimtex` v1), and a vertex shader
skins each body from it. A crowd body is a hidden GPU-scene instance with a clip and a phase. All
bodies of one crowd mesh are one instanced draw per view (`CrowdRenderBatch`) in a timed
`char.crowd` pass into the G-buffer, with motion vectors and no `SkinnedMesh`. An ECS pedestrian is
drawn as a crowd body exactly while animation runs it as a `PhaseOnly` phase (ANIM-11), through
`euc_client`'s `client.crowd_frames`, and by the GPU skinning path while promoted, never both. A
CPU twin checks the skinning. `bench_crowd_p5` measures 200 bodies on hardware. Ruling:
`reviews/p5/next-wp-after-wpart15-ruling.md` (R1 to R16).

**Read first.** The ruling. Module spec: Implementation status (CHAR-01, CHAR-05, CHAR-18,
CHAR-22); What to build 13 to 15; "LOD selection"; "Crowds"; "Frame placement"; the Public API
sketch (`CrowdRenderBatch`, `CrowdInstance`); Data formats (`.manimtex`); Integration points
(animation, population, geometry); Interface requests; Performance budgets; Testing; Invariants;
Known traps; Human review required. Animation spec: Implementation status (ANIM-11) and the
`crowd_clip_key` formula in Data formats. CHAR-18 and CHAR-24 in this build spec. Code:
- `euc_char_render`: `src/feature.rs` (`DRAW_WGSL`, `vs_deformed`, `fs_character`, `register`,
  `extract`, `update_scene`, `sync_ecs`, `classify`, `sphere_in_frustum`, `prepare`, `build`,
  `grow`, `KEYS`, `apply_setting`, `counters`, `debug_tint`, `apply_debug_view`), `src/lod.rs`,
  `src/components.rs`, `src/lib.rs`, `tests/characters.rs`, `tests/ecs.rs`, `tests/skin.rs` (image
  twins);
- `euc_renderer`: `src/mesh.rs` (skinned layout, `MeshPool`), `src/deferred.rs`
  (`vertex_layout`), `src/shaders.rs` (`skin_point`, `skin_normal`, `affine_*`, `instance_*`,
  `finish`, `visible`), `src/scene.rs` (`spawn`, `FLAG_HIDDEN`);
- `euc_geometry`: `src/timing.rs`, `tests/bench.rs` (`bench_crowd_skinning`, the "not measured"
  rule);
- `euc_animation`: `src/lod.rs` (`PhaseOnly`, `crowd_clip_key`), `src/crowd.rs`, `src/ecs.rs`
  (`ModelFacing`), `src/pose.rs` (`write_palette`, `Placement`), `src/mclip.rs` (format style),
  `src/fixture.rs`, `tests/crowd.rs` (promotion set-up);
- `euc_client`: `src/character_poses.rs`, `src/features.rs`, `Cargo.toml`,
  `tests/character_poses.rs`.

**Change.**
- `euc_char_render`:
  - `src/anim_texture.rs` (new): `AnimTexture`, `AnimTextureClip`, `CrowdClip`,
    `AnimTextureError`, the `.manimtex` v1 reader and writer, the twin, the constants (R3).
  - `src/crowd.rs` (new): `Crowds`, `CrowdAtlasId`, `CrowdMeshId`, `CrowdId`, `CrowdDesc`,
    `CrowdStats`, `CrowdRenderBatch`, the clip spheres, culling and batching, `CROWD_SKIN_WGSL` and
    `vs_crowd`, the `char.crowd` pipeline, layout and pass helpers, the ECS member sync (R5, R7).
  - `src/components.rs`: `CrowdCharacter`, `CrowdFrame` (R8).
  - `src/feature.rs`: the feature owns a `Crowds` and calls the crowd code from `register`,
    `extract` (and `Without<CrowdFrame>` on the character query), `update_scene`, `prepare`,
    `build` and `destroy`; `CharacterDebugView::Batch`; counters (R6, R10).
  - `src/lib.rs`: exports and the crate doc's list of what is built.
- `euc_client`: `src/crowd_frames.rs` (new: `bake_crowd_atlas`, `CrowdBakeError`,
  `install_crowd_frames`, `write_crowd_frames`, `CrowdFrameScratch`, `CROWD_FRAMES`), `src/lib.rs`
  exports, `src/features.rs` (`WorldFeatures::crowds`), `Cargo.toml` (`[[test]] name =
  "crowd_frames"`, `required-features = ["world"]`). Nothing else.
- Tests:
  - new: `euc_char_render/tests/crowds.rs`, `euc_char_render/tests/bench_crowd.rs`,
    `euc_client/tests/crowd_frames.rs`, the unit tests in `anim_texture.rs`;
  - additions: `euc_char_render/tests/ecs.rs`.

  No existing assertion changes.
- Settings: one help-text sentence on `r.char.debug_view` (R12).
- Docs as Step 9 lists.

No new crate, crate edge, third-party dependency, golden or baseline. `euc_animation`,
`euc_renderer`, `euc_geometry` and `euc_rhi` are not changed.

**API.**

```rust
// euc_char_render::anim_texture
pub const ANIMTEX_MAGIC: [u8; 4] = *b"MATX";
pub const ANIMTEX_VERSION: u16 = 1;
pub const MAX_ANIMTEX_DIM: u32 = 8192;
pub const CROWD_BAKE_HZ: f32 = 30.0;
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CrowdClip(pub u16);
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimTextureClip { pub key: u64, pub first_row: u32, pub frames: u16, pub duration_s: f32 }
#[derive(Clone, Debug, PartialEq)]
pub struct AnimTexture { /* joints, bake_hz, clips, rows (row 0 the bind row) */ }
impl AnimTexture {
    pub fn new(joints: u16, bake_hz: f32) -> Result<Self, AnimTextureError>;
    /// `rows`: `frames × joints` palette entries, frame-major. Refused past the limits.
    pub fn add_clip(&mut self, key: u64, duration_s: f32, frames: u16, rows: &[[f32; 12]])
        -> Result<CrowdClip, AnimTextureError>;
    pub fn clip(&self, key: u64) -> Option<CrowdClip>;
    pub fn clips(&self) -> &[AnimTextureClip];
    pub fn joints(&self) -> u16;
    pub fn rows(&self) -> u32;
    pub fn bake_hz(&self) -> f32;
    pub fn resident_bytes(&self) -> u64;
    /// The CPU twin of `vs_crowd`'s palette fetch; `None` is the bind row.
    pub fn sample_rows(&self, clip: Option<CrowdClip>, phase: f32, out: &mut Vec<[f32; 12]>);
    pub fn to_bytes(&self) -> Vec<u8>;
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AnimTextureError>;
}
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum AnimTextureError { Malformed(String), TooLarge(String), DuplicateClip(u64), BadClip(String) }

// euc_char_render::crowd
pub const CROWD_PASS: &str = "char.crowd";
pub const CROWD_SKIN_WGSL: &str = /* palette fetch and skin functions */;
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)] pub struct CrowdAtlasId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)] pub struct CrowdMeshId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)] pub struct CrowdId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrowdDesc { pub mesh: CrowdMeshId, pub material: MaterialId,
                       pub position: WorldPos, pub rotation: Quat, pub scale: Vec3 }
impl CrowdDesc { pub fn new(mesh: CrowdMeshId, material: MaterialId, position: WorldPos) -> Self; }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrowdStats { pub members: u32, pub drawn: u32, pub culled: u32,
                        pub batches: u32, pub unbaked: u32, pub atlas_bytes: u64 }
/// One instanced draw: the drawn bodies of one crowd mesh, last prepared frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CrowdRenderBatch { pub mesh: CrowdMeshId, pub atlas: CrowdAtlasId,
                              pub first_instance: u32, pub instances: u32 }
#[derive(Clone, Default)]
pub struct Crowds(/* Arc<Mutex<..>> */);
impl Crowds {
    pub fn add_atlas(&self, device: &Device, atlas: AnimTexture) -> Result<CrowdAtlasId, CharacterError>;
    pub fn atlas(&self, id: CrowdAtlasId) -> Option<Arc<AnimTexture>>;
    pub fn add_mesh(&self, device: &Device, scene: &mut GpuScene, mesh: &MeshData,
                    atlas: CrowdAtlasId) -> Result<CrowdMeshId, CharacterError>;
    pub fn spawn(&self, scene: &mut GpuScene, desc: CrowdDesc) -> Result<CrowdId, CharacterError>;
    pub fn despawn(&self, scene: &mut GpuScene, id: CrowdId);
    pub fn set_frame(&self, id: CrowdId, clip: Option<CrowdClip>, phase: f32) -> Result<(), CharacterError>;
    pub fn set_transform(&self, scene: &mut GpuScene, id: CrowdId, position: WorldPos,
                         rotation: Quat, scale: Vec3) -> Result<(), CharacterError>;
    pub fn teleport(&self, scene: &mut GpuScene, id: CrowdId, position: WorldPos,
                    rotation: Quat, scale: Vec3) -> Result<(), CharacterError>;
    /// World sphere (scene-origin relative) of the body's current clip, as culling uses it.
    pub fn bounds(&self, scene: &GpuScene, id: CrowdId) -> Option<(Vec3, f32)>;
    pub fn instance(&self, id: CrowdId) -> Option<InstanceId>;
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
    pub fn stats(&self) -> CrowdStats;
    pub fn batches(&self) -> Vec<CrowdRenderBatch>;
}

// euc_char_render::components
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrowdCharacter { pub mesh: CrowdMeshId, pub material: MaterialId, pub scale: Vec3 }
impl CrowdCharacter { pub fn new(mesh: CrowdMeshId, material: MaterialId) -> Self; }
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrowdFrame { pub clip_key: u64, pub phase: f32, pub facing: f32 }

// euc_char_render::feature
impl CharacterFeature { pub fn crowds(&self) -> Crowds; }
pub enum CharacterDebugView { /* …, */ Batch }
pub enum CharacterError { /* …, */ UnknownCrowdMesh(CrowdMeshId), UnknownCrowd(CrowdId),
    UnknownAtlas(CrowdAtlasId), CrowdJoints { mesh: u32, atlas: u16 }, AnimTexture(AnimTextureError) }

// euc_client (feature `world`)
pub const CROWD_FRAMES: &str = "client.crowd_frames";
pub fn bake_crowd_atlas(skeleton: &Skeleton, clips: &[Arc<AnimClip>], hz: f32)
    -> Result<AnimTexture, CrowdBakeError>;
#[derive(Debug, thiserror::Error)]
pub enum CrowdBakeError { Anim(AnimError), Texture(AnimTextureError) }
/// Writes `CrowdFrame` for `CrowdCharacter` entities with `PhaseOnly`, removes it from the
/// others; returns how many it wrote.
pub fn write_crowd_frames(world: &mut World, scratch: &mut CrowdFrameScratch) -> u32;
pub fn install_crowd_frames(world: &mut World);
#[derive(Debug, Default)] pub struct CrowdFrameScratch { /* entity list */ }
// WorldFeatures gains `pub crowds: Crowds`.
```

If a name or signature must differ to fit the code (a derive, an iterator, `thiserror` in
`euc_client`), change the spelling, not the meaning, and say so in the PR.

**Steps.**
1. **`AnimTexture`** (R3) with its unit tests. Run `cargo test -p euc_char_render --lib` first.
2. **The bake and glue** in `euc_client` (R4, R8 second half) with `baked_rows_are_the_clip_at_each_frame`
   and `crowd_frames_follow_phase_only`. This shows the data matches animation before any GPU
   work.
3. **`Crowds`** (R5): atlases, meshes, clip spheres, members, previous frame.
4. **The draw** (R7): `CROWD_SKIN_WGSL`, `vs_crowd`, the `char.crowd` layout and pipeline in
   `register`, culling and batches in `prepare`, the pass in `build`, `destroy`. Then
   `crowd_skinning_matches_the_cpu_twin` and `a_crowd_member_draws_like_its_character_twin`.
5. **ECS** (R6, R8 first half): components, extract, member sync, `Without<CrowdFrame>`. Then the
   `ecs.rs` additions and `promotion_and_demotion_swap_the_draw`.
6. **Debug views, stats and counters** (R9, R10).
7. **The bench** (R11).
8. **Checks**: every command under Done when, including the web profile run.
9. **Docs** (R14):
   - Module spec:
     - a new Implementation status paragraph, "Done (crowds from animation textures, CHAR-07)",
       saying what was built in the terms above, with the twin tolerances measured. It records
       the differences from the sketch:
       - no `CrowdInstance` type (members are `Crowds` entries);
       - `batches()` is on `Crowds` and returns last frame's;
       - no seed or palette yet;
       - the `.manimtex` header;
       - `Rgba32Float` only;
       - batching inline in `prepare`;
       - no shadows;
       - crowd bodies follow animation's form rather than the table's distance (the 80 to 96 m
         gap of R6).
     - "Still to do" drops "`CrowdRenderBatch` with animation textures" and gains CHAR-25 to
       CHAR-27, `r.char.animtex` off, packed half, and zero-allocation extract.
     - Data formats: the `.manimtex` bullet gives the v1 layout and names `bake_crowd_atlas`.
     - Integration points: the animation row names `PhaseOnly::clip_key` and `drawn_phase`, read
       through `euc_client`'s `client.crowd_frames`.

     Not "Risks and open questions", Design decisions or the Definition of done boxes.
   - Runtime-kernel spec Implementation status: a paragraph for `euc_client`'s crowd glue, as
     CHAR-18 added one.
   - Build spec:
     - this WP's Status and its `Built` paragraph;
     - "Where the code stands": a crowd bullet, the Missing list without "crowds" (naming CHAR-25
       to CHAR-27), and "Settings: 9 keys, 2 live";
     - the Level now row gains "crowds from animation textures (CHAR-07)";
     - CHAR-08's Scope sentence;
     - CHAR-25 to CHAR-27 appended after CHAR-24.
   - `progress.md`, the settings file and `docs/what-to-use.md`, as the ruling's list says.

**Tests.** Generated neutral data only: tube and bar meshes, the animation fixtures'
skeletons and clips, ids from counters, no names from any game. GPU tests return early with no
adapter and ran on lavapipe here.

`euc_char_render/src/anim_texture.rs` (unit):
- `anim_textures_round_trip_and_refuse_bad_bytes`:
  - `to_bytes` then `from_bytes` is equal, and its bytes are identical;
  - every truncation is refused;
  - 2,000 seeded single-byte changes are each refused or decode to a texture that re-encodes to
    the changed bytes;
  - nothing panics.
- `the_twin_interpolates_and_wraps`:
  - phase `f / frames` gives frame `f` exactly;
  - halfway gives the mean;
  - phase 0.999 blends the last frame toward frame 0;
  - phases −0.25 and 1.25 equal 0.75 and 0.25;
  - NaN gives frame 0;
  - `None` gives the identity for every joint.
- `atlas_limits_are_refused`, one case each:
  - 0 joints, or 2731 joints;
  - rows past 8192;
  - a duplicate key;
  - rows not `frames × joints`;
  - a NaN row;
  - `bake_hz` 0 or 121;
  - duration 0 or NaN.

`euc_char_render/tests/crowds.rs` (GPU):
- `crowd_skinning_matches_the_cpu_twin`: a compute pass running `CROWD_SKIN_WGSL` over a two-bone
  bar's vertices, with an atlas of two clips, at nine phases (on frames, between frames, across
  the wrap). Positions, normals, tangents and previous positions are within 1e-4 of
  `sample_rows` skinned on the CPU (module rule 2).
- `a_crowd_member_draws_like_its_character_twin`: one crowd member, and in a second frame one
  character of the same mesh, transform and material posed with `set_pose_rows(sample_rows(..))`.
  In the `Normals` and `Depth` captures (`render_and_capture`):
  - coverage differs on at most 1 % of the covered pixels;
  - where both cover, channels differ by at most 2/255;
  - the same holds with the member turned by a `CrowdFrame`-style facing against the character
    turned the same way.
- `motion_vectors_follow_the_phase_and_snaps_have_none`:
  - a member whose phase advances shows motion on its moving limb in `MotionVectors`;
  - a member that only translates shows the instance's motion;
  - after `teleport`, a clip change or the first draw, every pixel of it has zero motion.
- `members_batch_by_mesh_and_culled_ones_are_not_drawn`:
  - three crowd meshes on two atlases, with members in view and behind the camera;
  - `batches()` gives three batches in mesh order with the counts in view;
  - `stats()` agrees, and so do the counters;
  - geometry's `Skinning` has no instance for any member;
  - `CharacterStats` is unchanged (the spec's "LOD2 produces a `CrowdRenderBatch` and no
    `SkinnedMesh`").
- `clip_spheres_hold_every_frame`: for each clip of a bent tube, `bounds` holds every vertex the
  CPU twin skins at 64 phases, at three transforms with non-uniform scale.
- `unbaked_clips_draw_the_bind_pose_and_are_counted`: a member with `clip: None` draws the same
  pixels as a character in the bind pose, and `unbaked` counts it.
- `bad_crowd_meshes_and_ids_are_refused`: an unskinned mesh, a joint past the atlas, an unknown
  atlas, mesh or member, and an atlas past the limits each give their `CharacterError`, and none
  panics.
- `debug_views_tint_crowd_members`: under `r.char.debug_view` `batch`, two meshes' members take
  two palette colours and a character is grey. Under `lod`, members take the `Crowd` colour.
  `off` restores every override.

`euc_char_render/tests/ecs.rs` (additions):
- `ecs_crowd_members_follow_their_entities`: an entity with `CrowdCharacter`, `WorldTransform`
  and `CrowdFrame` draws as the handle's member does. A phase or position change moves it. A
  `drawn_snaps` change draws with no motion. Removing `CrowdFrame` or the entity despawns the
  member.
- `an_entity_draws_as_a_crowd_member_or_a_character_never_both`: an entity with
  `SkinnedCharacter` and `CrowdCharacter` is in `Crowds` and not `Characters` while it has a
  `CrowdFrame`, and the reverse without one, through three swaps. `len()` of the two together is
  1 on every frame.

`euc_char_render/tests/bench_crowd.rs`: `bench_crowd_p5` (ignored; R11) and
`the_crowd_draws_headless`: 200 members, one batch, `drawn` 200, with the lavapipe time printed.

`euc_client/tests/crowd_frames.rs`:
- `baked_rows_are_the_clip_at_each_frame`: the biped fixture's skeleton and two
  `biped_cycle` clips baked at 30 Hz.
  - At every phase `f / frames`, `sample_rows` equals bit for bit the `write_palette` (identity
    placement, origin camera) of `PhaseOnly::sample_pose` at that phase.
  - Between frames, each joint's translation is within a bound the test measures and asserts at
    1.3 times the measured worst. The PR states it.
  - Keys equal `PhaseOnly::clip_key`.
- `crowd_frames_follow_phase_only`: `AnimationPlugin`, physics' `TickRecorder` and
  `publish_tick_alpha`, a `CrowdAnim` entity with `CrowdCharacter` and `ModelFacing(PI)`, no
  viewer (so it stays `PhaseOnly`). At alphas 0.25, 0.75 and 1, `CrowdFrame` holds `clip_key`,
  `drawn_phase(alpha)` and the facing.
- `promotion_and_demotion_swap_the_draw`: the same with `AnimLodViewer` walking to 10 m and back
  past 100 m. `CrowdFrame` is present exactly on the frames the entity has `PhaseOnly`.
  `CharacterPose` is written exactly on the others. With an adapter, `Characters::len() +
  Crowds::len()` is 1 on every frame.
- `bad_bakes_are_refused`: a clip for another skeleton, `hz` 0, and an atlas past the limits.
- `installs_once`.

**Settings.** No key is added and none becomes live. `r.char.debug_view`'s help text gains the
`batch` sentence. `cargo run -p xtask -- check-settings` passes.

**Done when.**
- `cargo test -p euc_char_render` (unit, `crowds`, `ecs`, `bench_crowd`, and every existing test)
- `EUC_RHI_WEB_PROFILE=1 cargo test -p euc_char_render --test crowds --test ecs`
- `cargo test -p euc_char_render --test bench_crowd -- --ignored bench_crowd_p5` (prints "not
  measured" on lavapipe)
- `cargo test -p euc_char_render --features tools`
- `cargo test -p euc_client --test crowd_frames --test character_poses`
- `cargo test -p euc_animation --test crowd` (unchanged)
- `cargo run -p xtask -- check-settings`, `check-deps`, `check-server`, `check-plan`
- `cargo run -p xtask -- ci`
- A reviewer can check:
  - every existing `euc_char_render` and `euc_client` test passes with no expectation changed;
  - no `Cargo.toml` `[dependencies]` changed anywhere;
  - `euc_animation`, `euc_renderer`, `euc_geometry` and `euc_rhi` are untouched;
  - no golden, baseline or protected path changed.

**Review.**
- `euc_char_render` does not link `euc_animation`. The only meeting point is
  `euc_client::crowd_frames`.
- Crowd members never enter geometry's `Skinning` (invariant 2). An entity is never drawn by
  both paths.
- The twin is the shader's arithmetic, and the bake samples through animation's own
  `sample_pose` and `write_palette`.
- Previous phase and snaps give correct motion vectors. A clip change or teleport has none.
- The pipeline uses at most 4 bind groups and passes under the web profile.
- No LOD distance, cap or shading-model id changed. No Open section edited.
- `.manimtex` v1 has one encoding, and `from_bytes` never panics.
- The `euc_client` edits are the five R13 names.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (What to build
14; Crowds; Data formats; Performance budgets; Task slicing step 6).
````

## Changes to existing WPs in the same PR

- **CHAR-08** Scope (character rendering build spec), appended: "Makes `r.char.lod2_cap` live:
  past the cap, the farthest crowd bodies (`Crowds`, CHAR-07) draw as impostors. A `PhaseOnly`
  body beyond the table's impostor distance draws as an impostor; CHAR-07 draws every one as a
  body."
- **CHAR-07** itself is replaced by the full WP above. Its metadata row becomes
  `| P5 | L | CHAR-05, ANIM-11 | todo |`. Then `doing`, then `review` with a `Built` paragraph that
  says "Provisional on: ANIM-11 (`review`)".

## New outline WPs

Append after CHAR-24 in `docs/game-engine/build/rendering/character-rendering.md`:

````markdown
### CHAR-25 Crowd shadows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-07, CHAR-21 | todo |

**Scope.** Filed by `reviews/p5/next-wp-after-wpart15-ruling.md` (R2). Crowd bodies cast into the
renderer's shadow depth and into lighting's sun cascades and spot and point maps, through
CHAR-21's `MapCasters` hook, with a depth-only `vs_crowd`. Culling counts shadow views and maps as
`classify` does for characters. `CrowdCharacter` and `CrowdDesc` gain `cast_shadow`. Gate: a crowd
body's shadow in a sun cascade covers the texels its character twin's does, within CHAR-07's
image tolerance, and a demoted pedestrian keeps its shadow.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Crowds; Frame
placement).

### CHAR-26 Crowd appearance from the agent seed

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-07 | todo |

**Scope.** Filed by `reviews/p5/next-wp-after-wpart15-ruling.md` (R2). The spec's variant table
(RON, at most 256 a archetype: tint, outfit material, face preset) chosen by the agent's
`appearance_seed` (population's interface request). `CrowdCharacter` and `CrowdDesc` gain `seed`,
and the same variant is applied when animation promotes the pedestrian to the GPU skinning path
(CHAR-D4). Crowd meshes with several parts, one material each as CHAR-19. The skin shading model
on crowd skin. Alpha-cut and translucent crowd parts. `profile` debug colours for crowds. Gate: the
spec's "seed → variant stable across promotion, 10k seeds" and "0 identity pops over a 60 s walk".

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Crowds;
CHAR-D4; Testing).

### CHAR-27 Crowd atlases in the cook

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | CHAR-07 | todo |

**Scope.** Filed by `reviews/p5/next-wp-after-wpart15-ruling.md` (R2). A cook step that reads a
skeleton and its `.mclip` files and writes the `.manimtex` that `euc_client::bake_crowd_atlas` makes
at load, byte for byte, packaged so a game ships atlases instead of baking at start. The resident
total is reported under `MemTag::Character` against "Animation textures resident" (≤ 32 MB, 48 MB).
The crate is chosen when this is expanded: the asset pipeline is L1 and cannot link
`euc_animation`. Gate: two cooks give the same bytes, and a cooked atlas draws the same pixels as
the baked one.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Data formats;
Performance budgets).
````

## Doc changes in the CHAR-07 PR, in one list

| File | Change |
|---|---|
| `docs/game-engine/build/rendering/character-rendering.md` | CHAR-07 replaced by the full WP (Depends on `CHAR-05, ANIM-11`; status `doing`, then `review` with `Built`). "Where the code stands": a crowd bullet (atlas, bake, `Crowds`, `char.crowd`, the glue); the Missing list drops "crowds" and names CHAR-25 to CHAR-27; "Settings: 9 keys, 2 live". The Level now row gains "crowds from animation textures (CHAR-07)". CHAR-08's Scope sentence. CHAR-25, CHAR-26 and CHAR-27 appended after CHAR-24 |
| `docs/game-engine/modules/rendering/character-rendering.md` | Implementation status: "Done (crowds from animation textures, CHAR-07)" with the measured tolerances and the differences Step 9 lists; "Still to do" as Step 9 says. Data formats: the `.manimtex` v1 layout. Integration points: the animation row. Not "Risks and open questions", Design decisions or the Definition of done boxes |
| `docs/game-engine/modules/rendering/character-rendering.settings.ron` | `r.char.debug_view` help text gains the `batch` sentence (R12). Nothing else |
| `docs/game-engine/modules/core/runtime-kernel.md` | Implementation status: a paragraph for `euc_client`'s `client.crowd_frames`, `bake_crowd_atlas` and `WorldFeatures::crowds` (test `tests/crowd_frames.rs`), as CHAR-18's |
| `progress.md` | Status row 19 (line 132): append "crowds from animation textures: a 30 Hz bone-palette atlas baked from animation's clips, one instanced draw per crowd mesh into the G-buffer with motion vectors and no `SkinnedMesh`, drawn while animation runs a pedestrian as a phase (CHAR-07, review)". Its last cell's "**P5 (v2):** subsurface, hair, crowds, impostors" becomes "**P5 (v2):** subsurface, hair, crowd shadows (CHAR-25), crowd appearance (CHAR-26), crowd atlases in the cook (CHAR-27), impostors (CHAR-08)". Section 19: a Done bullet saying the same with the twin tolerances. The P5 To do line becomes "subsurface blur, hair strands, crowd shadows (CHAR-25), crowd appearance from the seed (CHAR-26), crowd atlases in the cook (CHAR-27), impostors (CHAR-08), cloth rendering, 1,000 pedestrians". Matrix row 67 is unchanged |
| `docs/what-to-use.md` | Under "Drawing", a row: "Hundreds of animated background people in a 3D world" → `euc_char_render`'s `CrowdCharacter` and `Crowds` (atlas from `euc_client::bake_crowd_atlas`, frames from `euc_client::install_crowd_frames`) with `euc_animation::CrowdAnim` |
| `docs/guide/*`, `.claude/skills/make-a-game/SKILL.md` | Unchanged: no guide page covers 3D characters (as ANIM-11 ruled) |

## Stop and report, do not decide

Stop and report it on the board and in the PR, rather than working around it, if:
1. **Another crate must change.** The draw cannot be built without changing `euc_renderer`,
   `euc_geometry`, `euc_rhi` or `euc_animation` (for example, the GPU scene refuses a hidden
   instance of skinned geometry with no palette, or `fs_character` cannot be reused). Those are
   other modules' code, and stream B owns RHI.
2. **WebGPU limits.** The pipeline needs more than 4 bind groups, or fails CHAR-24's storage
   limits under `EUC_RHI_WEB_PROFILE=1`.
3. **The image twin misses.** `a_crowd_member_draws_like_its_character_twin` cannot meet 1 % and
   2/255 on lavapipe. Report the measured numbers. Do not loosen past them.
4. **ANIM-11 moves.** ANIM-11's review changes `clip_key`, `drawn_phase`, `sample_pose`,
   promotion or demotion. CHAR-07 is provisional on it.
5. **A distance or cap looks wrong.** Matching the crowd to the LOD table's distances seems to
   need changing a distance, a cap or the table, including `anim.lod_distances_m` defaults. That
   is Human review required (R6). Record the gap; do not change it.
6. **An Open question blocks.** A choice would settle the spec's open VAT question or animation's
   clip-choice question.
7. **Disk.** Free disk falls under about 3 GB before `xtask ci`. Then report and run `ci` with
   `--allow-missing deny` only if cargo-deny is the missing piece, and say so.

## Notes for the implementer

- **Order.** Do Steps 1 and 2 first. The bake-against-`sample_pose` test is the data's ground
  truth, and every later GPU difference is then the draw's.
- **One arithmetic.** Write `sample_rows` and the WGSL palette fetch side by side, in the same
  order of operations (`mix` per float). The 1e-4 twin bound is for skinning order, not for two
  different interpolations.
- **The bind row is row 0 of every atlas.** An unbaked key then needs no branch in the shader:
  first row 0, frames 1.
- **Facing lives on the instance, not in the atlas** (R4). If `crowd_frames_follow_phase_only`
  passes but bodies face the wrong way in `promotion_and_demotion_swap_the_draw`, the turn is
  applied on the wrong side of the rotation. It is `drawn.rotation × turn(facing)`, as
  `placement_of` does.
- **Kept buffers.** Keep the member sort, the word bytes and the batch list in the crowd state
  and clear them each frame. No allocation per member per frame. The spec's zero-allocation
  extract row is not claimed here.
- **Debug tints** go through the same scene overrides `apply_debug_view` saves and restores. A
  member spawned while a view is on takes the tint at spawn.
- **The bench content** is generated, as `euc_geometry/tests/bench.rs` generates its tube. No
  asset files.
- **Commit and PR.** One commit, `CHAR-07 Crowds with animation textures`, on the stream A stack
  (`stream-a-pr-batching-ruling.md`: at most six WPs a batch). The PR section's first lines say
  that `euc_client` (KERN's crate) is touched in the five R13 places, that the WP is provisional on
  ANIM-11, and the R11 person check for VER-20.
- **The board.** If the eucalyptus MCP server does not connect in the container, say so in the
  PR; the reviewer then updates the board.

## Follow-up ruling: TickAlpha in euc_client

(Decision Maker, delegated, 2026-12-18.) Raised during CHAR-07: R8 has `install_crowd_frames` read
`TickAlpha`, which is `euc_physics::TickAlpha`, but `euc_client` has `euc_physics` only in its
native dev-dependencies, and R13 and Done-when allow no `[dependencies]` change and no crate edge.

**Ruling: option A.** `euc_client` gains one optional normal dependency, enabled by `world`:
- `[dependencies]`: `euc_physics = { workspace = true, optional = true }`, with a comment in the
  CHAR-18 style: "The frame's `TickAlpha` in the crowd frames (`install_crowd_frames`, CHAR-07):
  `world` already links physics through animation and character rendering." `world` gains
  `"dep:euc_physics"`. The dev-dependency entry stays as it is.
- Why it is allowed: the crate is already in every `world` build (`euc_animation` and
  `euc_char_render` depend on it), so nothing new links, and `xtask check-server`'s lean rows
  are unchanged. Layers: `euc_client` is L5, `euc_physics` L2, a downward edge with no `peers`
  entry. Sides: client to shared. Licence: engine crate. R13's purpose (no new code in the build,
  no other module touched) holds; only its letter moves.
- The rule is written in `src/crowd_frames.rs` as a private `fn crowd_alpha(world) -> f32`: 1 when
  absent, NaN or ≥ 1, 0 below 0, with a doc line naming animation's `blend_alpha` as the rule it
  matches. `crowd_frames_follow_phase_only` (or a sibling test in `tests/crowd_frames.rs`) checks
  absent, NaN, -0.5, 0.25 and 1.5. If animation later makes its rule public, the copy goes then;
  no WP is filed for it.

**Not chosen.** B makes a render crate the public path to a physics type, an API that outlives
the WP to save one manifest line. C changes `euc_animation` (stop condition 1). D drops
between-tick interpolation, contradicting R8 and the test.

**Amendments.** R13 and the WP's file list read "`Cargo.toml` (one `[[test]]` entry and the
optional `euc_physics` dependency under `world`)"; "No new crate edge" reads "No new crate edge but
`euc_client` to `euc_physics`, already linked under `world`"; the Done-when line reads "no
`Cargo.toml` `[dependencies]` changed except `euc_client`'s `euc_physics` (this ruling)". Make the
same edits in the CHAR-07 text in `docs/game-engine/build/rendering/character-rendering.md`. The
PR's first lines name this deviation and link this section. Not a stop: the implementer goes on.
