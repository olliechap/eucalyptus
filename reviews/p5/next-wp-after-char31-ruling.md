# Next stream A WP after CHAR-31: choice and expansion ruling (Decision Maker, delegated, 2026-12-18)

The stream A implementer asked which WP should start batch 4, on top of CHAR-31 (1705eb1b), and
for that WP to be expanded into a full WP that one agent can finish and test in this container.
The container has 4 CPU cores, lavapipe and no GPU, about 9 GB of free disk, no network for new
crates, no subagents and no person to ask for weeks. Ollie is away, and the standing instruction
sends this decision here. Nothing in this ruling marks an Open section Decided (R15).

The plan for batch 4 was to start with CHAR-30. CHAR-30 stopped under
`reviews/p5/char30-coverage-ruling.md` R4: at 4096 texels the impostor's cascade shadow averages
0.784 of the body's, against a bound of [0.8, 1.25]. Its work is parked on the local branch
`local/char-30-wip` (86ab1b54), with the stop report in that commit. DEST-02 still waits for
DEST-01, which is in batch 1's unreviewed PR. The order in `reviews/p5/next-wp-after-char26-ruling.md`
put CHAR-32 third, noting that its open impostor choice could change geometry's bake and PSOs.

I read the following at the worktree's head, 1705eb1b. Batch 3 is CHAR-08 1cbf9e28, CHAR-25
54425306, CHAR-29 b0886e90, CHAR-28 14924b3a, CHAR-26 a4963b2a and CHAR-31 1705eb1b. It sits on
batch 2 (ANIM-11, BEH-11, NARR-09, WPART-15, CHAR-07, ANIM-10), over batch 1 (DEST-01, GAME-16,
GAME-17, GAME-18, NAV-08, PROC-13), none of it in `origin/main`. No cargo command was run for
this ruling.

Docs:
- AGENTS.md; `docs/game-engine/build/README.md` (picking a WP, provisional dependencies, the WP
  format, statuses including `blocked: <reason>`, the rules for every WP);
- `reviews/p5/next-wp-after-char26-ruling.md` (the model, and its order after CHAR-31),
  `char26-expansion-ruling.md` (gaps 3, 8 and 9; R2, where CHAR-32 to CHAR-34 were filed; R9, the
  group tint and its "why not an impostor per variant"), `stream-a-pr-batching-ruling.md` (six WPs
  a batch, one commit a WP);
- from 86ab1b54: `reviews/p5/char30-coverage-ruling.md` (R1 to R8) and
  `reviews/p5/char30-stop-report.md` (both walks' numbers and traces);
- the character rendering build spec: "Where the code stands"; CHAR-19, CHAR-20, CHAR-22,
  CHAR-25, CHAR-26, CHAR-28 and CHAR-31 with their `Built` paragraphs; the CHAR-30, CHAR-32,
  CHAR-33 and CHAR-34 outlines;
- the character rendering module spec: Implementation status (CHAR-19 to CHAR-31, Still to do),
  What to build 14 to 16, Crowds, Data formats (the variant table), Definition of done, Known
  traps, Human review required, Risks and open questions, Design decisions (CHAR-D4);
- the geometry build spec: GEOM-22, and the order of its sections;
- `progress.md` (status rows 17 and 19, section 19) and `docs/what-to-use.md` (the crowd row);
- the P5 `todo` WPs of every stream A module whose dependencies are `done` or at `review` in this
  stack (listed under "Why not the others"), found by reading every build spec's metadata rows.

Code:
- `euc_char_render`:
  - `src/crowd.rs`: `CROWD_WORDS`, `vs_crowd` and `vs_crowd_depth`, `CrowdDesc`, `CrowdStats`,
    `CrowdRenderBatch`, `BatchDraw`, `MeshEntry`, `Member`, `Crowds::add_mesh`, `spawn`,
    `despawn`, `set_impostor`, `add_variants`, `set_variants`, `look`, `set_seed`,
    `CrowdState::prepare` (the G-buffer list, the shadow lists after it in the same buffer,
    `map_members`, `map_meshes`), `entry_words`, `push_entry`, `batch_of`, `look_of`,
    `apply_look`, `variant_colour`, `crowd_posed_mesh`;
  - `src/appearance.rs` (the v1 table, `validate`, `pick`, the unit tests' struct literals);
  - `src/feature.rs`: `Characters::set_part_materials`, `spawn_parts`, `part_instances`,
    `set_part_coverage`; the per-part draw loop (`mesh.parts`, `state.parts`); the ECS sync of
    characters and crowds and `apply_character_look`;
  - `src/parts.rs` (CHAR-20's domains); `src/casters.rs` (`CrowdMapMesh`);
  - `tests/crowds.rs` (`add_bar`, `assert_twins`, `a_crowd_member_draws_like_its_character_twin`),
    `tests/crowd_variants.rs` (`pixel_check`, `each_form_shows_the_variant_colour`,
    `ten_thousand_seeds_keep_their_variant_through_promotion`, its `CrowdVariant` literals),
    `tests/crowd_fade.rs` (`twins`, `holes_and_extras`), `tests/crowd_shadows.rs`
    (`crowd_impostors_cast_as_their_members_do`), `Cargo.toml`;
- `euc_renderer`: `MeshData::parts`, `split_parts`, `MeshPool::single`, `GpuScene::spawn_parts`,
  `spawn_part` and the shared model entry (REND-38), `shaders.rs` (`draw_entry`,
  `DRAW_FADE_MAX_SLOT`, `mesh_faded_out`: the screen door depends on the pixel and the share, not
  the slot);
- `euc_geometry/src/impostor.rs` (the module doc on shadows, `ImpostorPlacement::new`,
  `set_group`, `set_tint`, `IMPOSTOR_SHADOW_CONSTANT_TEXELS`);
- `euc_geometry_build/src/impostor.rs` (`BakeMesh::sections`, `BakeSection`, `BakeMaterial`).

## Question 1: which WP starts batch 4

**Ruling: CHAR-32 Crowd meshes with parts**, size M, cut and expanded below, with Depends on
`CHAR-26, CHAR-31`. CHAR-31 is added because a parted member must fade through CHAR-28's band and
CHAR-31's switch, and the WP sits on CHAR-31's `decide`. It goes **first in batch 4**, on top of
1705eb1b.

Its open impostor choice is ruled in R5: **a bake per outfit, chosen by the crowd, with no change
to geometry**. That removes the reason the CHAR-26 ruling placed it after CHAR-30.

Why:
- **It closes the next visible gap in the crowd path.** A crowd mesh draws one material on all its
  triangles today. A pedestrian's face, clothes and hair are one colour, and its variant recolours
  the whole body. The P5 street's 1,000 pedestrians all look like that.
- **Everything it needs is built.** The pieces are:
  - CHAR-19 and CHAR-22 draw a character's parts from one skinned copy, with parts of one GPU
    scene model (REND-38) that share its transform and overrides;
  - CHAR-26 resolves a look per seed and groups impostors by variant;
  - geometry's baker already takes one material a section (`BakeMesh::sections`);
  - geometry's groups already name an impostor per placement.

  CHAR-32 joins them. It needs no new crate, dependency, setting, shader stage or geometry change.
- **Without alpha-cut parts it is an honest M** (R2). All parts are opaque, so the depth-only
  shadow draws stay one draw over the whole mesh, exactly as now. CHAR-25's shadow lists,
  lighting's hook and every shadow test are untouched.
- **It is checkable here without timing.** Every gate is a twin comparison, a colour check in the
  Albedo capture, a batch count or a material id on lavapipe. Nothing is timed.
- **It does not depend on batch 1.** Its chain is CHAR-26 and CHAR-31, then batch 3 and batch 2.

On the dependency rule: CHAR-26 and CHAR-31 are at `review` in this stack, not merged. CHAR-32
lists them under Provisional dependencies, and through them CHAR-07, CHAR-08, CHAR-25, CHAR-28,
CHAR-29 and ANIM-11. CHAR-19, CHAR-20, CHAR-22 and REND-38 are `done`. Stop condition 4 covers any
of them moving.

### The CHAR-30 deficit: a follow-up is filed, but not for stream A

The deficit does not look like the fixed rim the coverage ruling expected. A fixed rim predicted
about 0.87 at 4096. The walks measured 0.738 at 2048 and 0.784 at 4096, so the shadow is close to
a steady fraction of the body's. The cause is not found. It may be:
- geometry's impostor shadow path (GEOM-22: the level choice in shadow views, the three-frame
  blend and the 0.5 coverage test);
- lighting's casting of groups (LGT-19);
- the crowd's placement of the impostor.

CHAR-25's only fidelity bound in a shadow view was IoU ≥ 0.85, which a shrink of this size would
also meet. So no test has ruled any of the three out.

The follow-up is **not clearly stream A's**. Geometry and lighting are other modules' code, and
P4 streams change `euc_geometry` on `main` now. A fix in the shadow path would change the shadows
of every impostor user (HLOD, terrain, foliage), and a golden that moves needs a person. It is
buildable here, since it is coverage counts on lavapipe, but it does not belong in stream A's
order. R14 therefore rules:
- **file it as GEOM-34**, an outline whose first step locates the cause;
- **make CHAR-30 depend on it**, with status `blocked: GEOM-34`, so `plan --ready` stops offering
  CHAR-30.

This supersedes the coverage ruling's R8 line "a person decides whether to file it", under the
standing delegation. A person can still choose instead to accept a looser bound, which is Human
review. That would remove the dependency and unblock CHAR-30.

### The order after it

1. **DEST-02 Fracture processor (L)**, if DEST-01 has passed batch 1's review by then. It is a P5
   gate item and has waited since the CHAR-08 ruling. If DEST-01 has not passed, take item 2.
2. **CHAR-35 Alpha-cut crowd parts and their shadows (M)**, filed by R2. It needs CHAR-32, and
   uses CHAR-20's coverage and CHAR-25's shadow paths. It adds cut pipelines in `char.crowd`,
   `char.crowd_shadow` and the crowd's map draws.
3. **CHAR-33 Skin on crowd bodies (M).** It needs CHAR-32 and CHAR-02. Its expansion must choose
   where a part's skin family comes from (the mesh part or the outfit). It also adds bind-pose
   curvature to the crowd vertex path.
4. **ANIM-27 Crowd clip crossfades (S)**, once CHAR-33 and CHAR-35 have stopped changing
   `vs_crowd` and the crowd list. Its outline already leaves animation's Open question on who
   changes a crowd clip undecided, and its expansion must keep it so.

If DEST-02 goes first, CHAR-35, CHAR-33 and ANIM-27 follow it, and batch 4 is then five WPs.

### Why not the others

- **CHAR-30 (S).** It is stopped. R14 blocks it on GEOM-34.
- **GEOM-34 now.** Not stream A's (above).
- **DEST-02 (L).** DEST-01 is unreviewed in batch 1, and this batch must not depend on that.
- **CHAR-33 (M)** needs CHAR-32. **CHAR-34 (S)** needs CHAR-10, a `todo` XL. **CHAR-27 (M)** is
  cook tooling whose crate is still to be chosen, and it is not on the gate. **CHAR-11 (M)** has no
  `ClothSim` to read.
- **ANIM-27 (S).** It changes the crowd list and `vs_crowd`, which CHAR-32, CHAR-35 and CHAR-33
  change first. It goes after them.
- **ANIM-28 to ANIM-33, BEH-12, BEH-24 to BEH-28, NAV-21 to NAV-24, PROC-14, PROC-27, PROC-28,
  PROC-30, PROC-31, GAME-60, GAME-61, GAME-63, GAME-64, GAME-66, NARR-10, NARR-20, WPART-39 to
  WPART-41**: as the model rulings found.
  - The GAME, NAV-21 to NAV-23 and PROC WPs follow batch 1 WPs, so they depend on batch 1.
  - The rest follow batch 2 WPs that are still unreviewed. None closes a visible gap in the crowd
    path this stream is building.
  - BEH-24's evidence is wall-time benches, which decide nothing on 4 shared cores.
  - BEH-26 (S) is tooling and output schemas with a tool version bump. It is a fair filler for a
    later batch, but not the next step of the P5 crowd.
- **ENV-07, ENV-24, VFX-17, WPART-16, SCRIPT-07, TERR-13, WTHR-09, REND-15**: unchanged since the
  model ruling. None is on the P5 crowd gate, and SCRIPT-07 and TERR-13 cannot run here (no WASM
  runtime in `Cargo.lock`, no mesh shaders).

## What the code has, and the gaps that shape the ruling

1. **A crowd mesh is one geometry and one draw.** `add_mesh` uploads the whole `MeshData` as one
   geometry (`single`) and keeps one index range. `prepare` makes one `BatchDraw` a mesh over that
   range. A mesh with submeshes (REND-37) already loads and draws every part in the member's one
   material.
2. **A crowd member is one GPU scene instance.** Word 0 of its eight words is its slot.
   `fs_character` reads the material and the tint by that slot. The renderer has models of
   several parts (`spawn_parts`, `spawn_part`, REND-38). Each part has its own slot and material,
   and all of them share one transform, previous transform, overrides (so one tint) and palette.
   Characters already use this (CHAR-22): every part's draw reads the same geometry at its own
   index range.
3. **Shadows do not need materials.** `vs_crowd_depth` reads only the slot's transform and the
   clip. A whole-mesh depth draw from part 0's slot is the union of the parts as long as every part
   is opaque. The shadow lists, `map_members` and `CrowdMapMesh` can stay exactly as they are.
4. **The screen door does not depend on the slot.** `mesh_faded_out(pixel, fade)` depends only on
   the pixel and the share. So parts that carry the same share in their entries split each pixel
   with the impostor exactly as one draw does. CHAR-28's complementarity holds per part. The one
   per-slot limit is `DRAW_FADE_MAX_SLOT`: `entry_words` falls back to a whole entry when
   `draw_entry` refuses a slot.
5. **A look is one material and one tint.** `add_variants` resolves each row to
   `(MaterialId, tint)` and drops the outfit's index. `look_of` returns `CrowdLook { variant,
   material, tint }`, and `apply_look` sets the instance's material and tint. `CrowdVariant` and
   `CrowdVariantTable` are built by struct literal in `appearance.rs`'s unit tests and in
   `tests/crowd_variants.rs` (three literals). A new field on either breaks them.
6. **An impostor's colour is baked, and one tint a group recolours it.** CHAR-26 bakes a mesh with
   a table white and tints each variant's groups with the outfit's base colour times the row's
   tint. One tint cannot give two parts two colours.
   - Geometry's baker already draws each `BakeSection` with its own `BakeMaterial`: base colour,
     roughness and metallic.
   - Each `ImpostorPlacement` names its impostor, so one mesh's groups can place different
     impostors.

   A bake per outfit therefore needs no geometry change. A part mask would need geometry's
   `MIMP` format, baker, shader and PSOs to change.
7. **A promoted pedestrian is an ECS character with one material.** `apply_character_look` sets
   part 0's material and the tint. `Characters::set_part_materials` gives later parts theirs, and
   spawns their part instances. ECS characters never call it today.
8. **Alpha-cut and translucent parts.**
   - Alpha-cut needs a coverage texture per mesh part, a fragment stage in `char.crowd`, a cut
     variant of `vs_crowd_depth` for shadow views and for lighting's maps, and a mask in the
     impostor bake. That is three new pipelines and per-part shadow lists, an M of its own.
   - Translucent outfits are already refused by `add_variants`, and `CrowdDesc::material` is
     drawn opaque whatever its domain.
9. **Disk**: about 9 GB free. One debug build of `euc_char_render`'s tests and one `xtask ci` fit,
   but not much more (stop condition 8).

## Rulings

**R1. Scope.** CHAR-32 builds, in `euc_char_render` only:
- **Parted crowd meshes.** A crowd mesh with n > 1 parts (`MeshData::parts`, up to
  `MAX_CROWD_PARTS`) draws one instanced draw for each part (R3). Each member is a model of n
  parts in the GPU scene (R4).
- **Outfits with a material per part** (R6). A variant table's format is unchanged. A game binds
  each outfit to a list of materials, one a part, with `Crowds::add_part_variants`.
- **The look on every form**: body, band and switch, impostor (R5), and the promoted character
  (R7).
- **Shadows unchanged** (R8).
- One-part meshes and one-material outfits draw as CHAR-26's (R9).

**R2. Cut, and filed or recorded.**
- **Filed: CHAR-35 Alpha-cut crowd parts and their shadows** (outline under "Changes to existing
  WPs"). It takes gap 8's alpha-cut half, and the "Still to do" item CHAR-25 left for alpha-cut
  crowd parts' shadows. CHAR-32 draws every part opaque, as crowds do now.
- **Recorded, not filed: translucent crowd parts.** Outfit materials stay refused when translucent
  (`add_variants`, and now `add_part_variants`). `CrowdDesc::material` stays drawn opaque. P5
  pedestrians need no glasses or visors at crowd range. "Still to do" names it.
- **Recorded: a tint per part.** A model's parts share one set of overrides (gap 2), so a row's
  tint multiplies every part, skin included. Per-part colour comes from the outfit's materials. A
  game that wants untinted skin uses white tints, or puts the colour in its outfit materials.

**R3. Draws.** For a mesh of n > 1 parts, `prepare` writes the G-buffer list mesh by mesh, and
within a mesh part by part:
- for each part k, one entry per drawn member, in the same (mesh, id) order;
- word 0 is the member's part-k slot, a fading draw entry when its share is above 0;
- words 1 to 7 are the member's, the same for every part.

Each part is one `BatchDraw` over the part's index range of the mesh's one geometry, with the
mesh's atlas. So:
- `CrowdRenderBatch` gains `part: u32` (0 for a one-part mesh);
- `CrowdStats::batches` counts draws by mesh and part. Its rustdoc changes from "one a crowd mesh
  with drawn members" to "one a crowd mesh part with drawn members";
- `CrowdStats::drawn` still counts members, not entries;
- `batch_of(mesh)` keeps returning the mesh's first batch, so the `batch` debug view colours a
  member by its mesh as now.

Shadow lists are not split (R8). A one-part mesh takes exactly today's path: one entry, one
batch, `part` 0.

**R4. Members are models.** `spawn` makes the member's instance as now. For a mesh of n > 1 parts
it then adds n − 1 hidden parts of that model with `GpuScene::spawn_part`, each on the mesh's
geometry, with the material its look or `CrowdDesc::material` gives that part (R6).
- If any part fails, the member is despawned and the error returned. Nothing stays spawned.
- `despawn` removes every part.
- `set_transform`, `teleport` and the tint already reach every part through the model.
- A member's parts are read with `scene.slot` each frame, as its first slot is.
- **New: `Crowds::part_instances(id) -> Vec<InstanceId>`.** It returns the later parts' instances
  in part order, and is empty for a one-part mesh or an unknown id.
- **New: `Crowds::parts(mesh) -> Option<u32>`.**
- **The fade limit.** Wherever `decide` gives `band_share` or CHAR-31's untimed rule a member's
  slot, it gives the **largest of its part slots**. A member with any part slot over
  `DRAW_FADE_MAX_SLOT` then switches hard, whole, and no part dithers alone.
- **The part limit.** `add_mesh` refuses a mesh of more than `MAX_CROWD_PARTS` (8) parts with
  `CharacterError::Render(RenderError::BadMesh(_))`, as CHAR-19 refuses a list longer than the
  mesh. CHAR-32 adds no error variant.

**R5. The impostor choice: a bake per outfit, chosen by the crowd. Geometry is unchanged.**
- **New: `Crowds::set_outfit_impostor(mesh, outfit, Option<ImpostorId>)`.** It names the impostor
  for the members of `mesh` whose row wears outfit `outfit` of the mesh's bound table. It is
  refused:
  - with no impostor table (`NoImpostorTable`, as `set_impostor` is);
  - for an unknown mesh;
  - for a mesh with no table, or an outfit past the table's outfits (`Variants(_)`).

  `outfit_impostor(mesh, outfit)` reads it back. `set_variants` clears a mesh's outfit impostors
  whenever it changes the mesh's table, `None` included.
- **A member's impostor** is its outfit's when one is set, and otherwise the mesh's (CHAR-08).
  With neither, it stays a body, counted in `no_impostor`, as now. For CHAR-28's and CHAR-31's
  rules, "has an impostor" means one of the two.
- **The group's tint.** A variant's groups place the variant's impostor, so CHAR-26's group keys
  (one set a variant) still give one impostor and one tint a group. The tint is:
  - **the row's tint alone** when the impostor is the outfit's. The bake carries the outfit's part
    colours;
  - **CHAR-26's rule** otherwise: part 0's outfit base colour times the row's tint, over the
    mesh's white bake. On a parted mesh this colours the whole impostor as part 0. That is the
    documented fallback (R13), not an error.
- **How to bake an outfit's impostor**, in the rustdoc of `set_outfit_impostor` and
  `crowd_posed_mesh`:
  - pose the mesh with `crowd_posed_mesh` (which keeps the parts);
  - make one `BakeSection` a part from `posed.parts()`, each with the `BakeMaterial` of that part's
    outfit material: its base colour with alpha 1, its roughness and its metallic;
  - bake with geometry's baker and register the result in the table.

  No helper is added: `euc_geometry_build` stays a dev-dependency.
- **Why not a part mask in the bake.** It changes geometry's `MIMP` format, the baker, the
  impostor shader and every impostor PSO, for every impostor user. That is other modules' code and
  a format change for one client.
- **Why a bake per outfit, not per row.** A table's rows (up to 256) mostly vary the tint over a
  few outfits. One bake an outfit, tinted per row, costs one bake for each distinct set of part
  materials. That is the outline's "bake per outfit set", because an outfit now is that set (R6).
  CHAR-26 rejected a bake per row (variant); this is not that.
- **A gain, recorded.** Outfit impostors bake the outfit's roughness and metallic per part. For
  them, the "outfit roughness and metallic on crowd impostors" item in "Still to do" is met. It
  stays for the fallback.

**R6. Outfits with a material per part; the table's format is unchanged.**
- **New: `Crowds::add_part_variants(scene, table, outfits: &[Vec<MaterialId>])`.**
  - Each outfit is a list of 1 to `MAX_CROWD_PARTS` materials in part order.
  - Every material must be in the scene and not translucent, as `add_variants` checks.
  - The count must equal the table's outfits.
  - `add_variants(scene, table, &[MaterialId])` becomes `add_part_variants` with one-element
    lists. Its behaviour and errors are unchanged.
- **Binding.** `set_variants(mesh, Some(t))` refuses, with `Variants(_)`, a table that has an
  outfit list whose length is neither 1 nor the mesh's part count. A one-material outfit covers
  every part.
- **Inside the crate.** The stored rows keep each row's outfit index, and the table keeps its
  outfit lists, so `look_of` can give the outfit and each part's material. `CrowdLook` is
  unchanged: `material` stays part 0's.
- **New: `Crowds::look_parts(mesh, seed) -> Option<Vec<MaterialId>>`.** One material a part of the
  mesh: the outfit's list, or its one material repeated. `None` when `look` is `None`.
- **`apply_look`** sets part 0's material and the tint as now, then each later part's material
  from `look_parts`. Without a look, every part takes `CrowdDesc::material`, as a character part
  past CHAR-19's list keeps the first part's.
- **Why the format is unchanged.** An outfit was already "a name the game binds to a material". A
  set of part materials under one name fits "outfit: `AssetRef<MaterialInstance>`" as well as one
  material does. A row field would break five struct literals in existing tests (gap 5) and
  version the table, which CHAR-34 may need for its own fields. The pick, the pinned values and
  the canonical text are untouched.

**R7. The promoted character.** For an ECS character with a seeded `CrowdCharacter`, the feature
applies `look_parts`:
- part 0's material and the tint go through `apply_character_look`, as now;
- the later parts go through `Characters::set_part_materials`, with the first `min(n, m)`
  materials, where n is the crowd mesh's parts and m the character mesh's. A character part past
  them keeps part 0's material (CHAR-19);
- when the look goes away, every part returns to `SkinnedCharacter::material`.

The rustdoc of `look_parts` and `look` tells a game that promotes by hand to pass `look_parts` to
`set_part_materials`. CHAR-29's spawn-on-switch and CHAR-26's identity rules are unchanged.

**R8. Shadows are unchanged.**
- Every part is opaque (R2). The shadow lists, `map_members` and `CrowdMapMesh` keep one entry a
  member, from part 0's slot, over the whole mesh's range.
- `shadow_stats` counts members.
- Impostor shadows cast through the member's group, whichever impostor it places.
- CHAR-35 splits shadows per part for alpha-cut parts. CHAR-32 does not.

**R9. One part is CHAR-26.**
- A one-part mesh spawns no part instances, makes one batch with `part` 0, and draws exactly as
  now.
- A parted mesh whose members wear one-material outfits, or no look, draws every part in that
  material. In the Albedo, Normal and Depth captures it is bit-identical to the same mesh without
  submeshes.
- The Id capture differs on later parts, because they are other instances. That is recorded.
- Every existing test passes unchanged (R12).

**R10. Composition.**
- **CHAR-28's band and CHAR-31's switch**: every part's entry carries the member's share (R3).
  The group places the member's impostor (R5), and the screen door splits each pixel between the
  two (gap 4).
- **CHAR-29's tiers**: unchanged.
- **The debug views**: the tint is the model's, so `lod` and `batch` tint every part. Turning a
  view off puts back the look's tint, as CHAR-26 does.
- **No allocation per member per frame in `prepare`.** The part loop reuses `order`, `words` and
  `draws`.

**R11. Crates, layers, dependencies.** Only `euc_char_render` changes:
- `src/crowd.rs`, `src/feature.rs` and `src/lib.rs`, with the exports and the crate doc's list;
- its tests;
- the docs.

`Cargo.toml` is unchanged. No change to `euc_geometry`, `euc_geometry_build`, `euc_renderer`,
`euc_rhi`, `euc_lighting`, `euc_animation`, `euc_population` or `euc_client`, nor to
`layers.ron`, `deny.toml` or any WGSL text. There is no new pipeline, crate, golden, baseline,
budget row or setting.

**R12. Existing tests: zero pins.**
- No existing test or expectation changes. Every existing rig uses one-part meshes (R9).
- If one fails, that is stop condition 3. Do not edit it.
- The `CrowdVariant` and `CrowdVariantTable` literals compile unchanged, because R6 adds no field.

**R13. The person check and the records.**
- **Person checks (VER-23 and VER-20).**
  - VER-23: on a real GPU with real parted crowd content, outfits read per part on bodies, the
    promoted character and impostors with their own bake. Impostor colours match bodies through
    the band and a cap switch.
  - VER-20: `bench_crowd_p5` with a three-part mesh, on a GPU with timestamps, against the LOD2
    bone-texture row (≤ 0.20 ms, hard limit 0.40 ms). Parts make n draws and n× entries.
  - The PR carries forward the person checks of CHAR-07, CHAR-08, CHAR-25, CHAR-28, CHAR-29,
    CHAR-26 and CHAR-31.
- **Recorded for a person, not decided:**
  - `MAX_CROWD_PARTS` is 8;
  - n parts cost n draws a view, n slots a member and n entries in the crowd list;
  - one bake an outfit, about three atlases each at the sizes CHAR-08 bakes;
  - outfits without a bake fall back to the mesh's white bake, tinted as part 0;
  - the row's tint multiplies every part;
  - a character mesh with fewer parts than the crowd mesh takes the first ones;
  - later parts have their own instance ids;
  - translucent crowd parts are refused or drawn opaque; alpha-cut ones wait for CHAR-35.

  No LOD table entry, distance, cap or bias changes.

**R14. The CHAR-30 deficit: GEOM-34, and CHAR-30 blocked on it.** The same PR files the GEOM-34
outline and changes CHAR-30's row (under "Changes to existing WPs"). These are docs only, and
nothing of CHAR-30's parked code comes into this branch.

**R15. Open sections.** Nothing here decides an Open item:
- the spec's open question on vertex animation textures and animation's on who changes a crowd
  clip are untouched;
- the PR must not edit the LOD table, "Risks and open questions", Design decisions, Human review
  required, the Data formats lines (the table's format is unchanged) or the Definition of done
  boxes;
- no guide page covers 3D crowds, so `docs/guide/` and the `make-a-game` skill are unchanged.

## The full WP (replaces the CHAR-32 outline in `docs/game-engine/build/rendering/character-rendering.md`)

````markdown
### CHAR-32 Crowd meshes with parts

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-26, CHAR-31 | todo |

**Goal.** A crowd mesh with submeshes draws each part with its own material, one instanced draw
a part. A variant's outfit gives a material per part, worn by the body, the band, the promoted
character and an impostor baked for that outfit. Shadows, one-part meshes and the table's format
are unchanged. Alpha-cut parts are CHAR-35. Ruling: `reviews/p5/next-wp-after-char31-ruling.md`
(R1 to R15).

**Read first.** The ruling. Module spec:
- Implementation status: part materials (CHAR-19), part domains (CHAR-20), CHAR-22, CHAR-25,
  CHAR-26, CHAR-28 and CHAR-31;
- Crowds; What to build 14 to 16; Data formats (the variant table); Known traps; Human review
  required.

CHAR-19, CHAR-22, CHAR-26 and CHAR-31 in this build spec, with their `Built` paragraphs, and
`reviews/p5/char26-expansion-ruling.md` R6 to R9. Code:
- `euc_char_render`:
  - `src/crowd.rs`: `vs_crowd`, `CrowdRenderBatch`, `BatchDraw`, `MeshEntry`, `Member`,
    `add_mesh`, `spawn`, `despawn`, `set_impostor`, `add_variants`, `set_variants`, `look_of`,
    `apply_look`, `variant_colour`, `prepare`, `entry_words`, `push_entry`, `batch_of`, `decide`
    (where a slot reaches `band_share` and CHAR-31's untimed rule), `crowd_posed_mesh`;
  - `src/feature.rs`: `set_part_materials`, the per-part draw loop, the ECS syncs,
    `apply_character_look`;
  - `tests/crowds.rs`, `tests/crowd_variants.rs`, `tests/crowd_fade.rs`,
    `tests/crowd_shadows.rs`;
- `euc_renderer`: `MeshData::parts`, `GpuScene::spawn_part` (REND-38), `shaders.rs`
  (`draw_entry`, `DRAW_FADE_MAX_SLOT`, `mesh_faded_out`);
- `euc_geometry_build::impostor` (`BakeMesh::sections`, `BakeMaterial`).

**Change.**
- `euc_char_render`:
  - `src/crowd.rs`:
    - `MAX_CROWD_PARTS`; `MeshEntry`'s part ranges; `Member`'s part instances;
    - `add_mesh` (the part limit), `spawn` and `despawn` (models of n parts) (R4);
    - `prepare`'s G-buffer list part by part, and `CrowdRenderBatch::part` (R3);
    - the largest part slot in the fade limit (R4);
    - outfit lists, `add_part_variants`, `look_parts`, and `apply_look` per part (R6);
    - `set_outfit_impostor`, `outfit_impostor`, the member's impostor and the group tint (R5);
    - `parts`, `part_instances`;
    - the rustdoc of `CrowdStats::batches`, `CrowdRenderBatch`, `set_variants`, `look`,
      `set_impostor` and `crowd_posed_mesh`.
  - `src/feature.rs`: the promoted character's parts (R7).
  - `src/lib.rs`: exports, and the crate doc's list of what is built.
- Tests: new `euc_char_render/tests/crowd_parts.rs`. No existing test changes.
- Docs as Step 8 lists.

No `Cargo.toml`, WGSL, pipeline, crate, third-party dependency, setting, golden, baseline or
budget row changes. `euc_geometry`, `euc_geometry_build`, `euc_renderer`, `euc_rhi`,
`euc_lighting`, `euc_animation`, `euc_population` and `euc_client` are not changed.

**API.**

```rust
// euc_char_render::crowd
/// Most parts a crowd mesh has (CHAR-32): each is one instanced draw a view and one scene slot a
/// member.
pub const MAX_CROWD_PARTS: usize = 8;

pub struct CrowdRenderBatch {
    pub mesh: CrowdMeshId,
    pub atlas: CrowdAtlasId,
    /// The mesh part this batch draws; 0 for a one-part mesh (CHAR-32).
    pub part: u32,
    pub first_instance: u32,
    pub instances: u32,
}

impl Crowds {
    /// A crowd mesh's part count; `None` for an unknown mesh.
    pub fn parts(&self, mesh: CrowdMeshId) -> Option<u32>;
    /// The scene instances of a member's later parts, after `instance`'s, in part order.
    pub fn part_instances(&self, id: CrowdId) -> Vec<InstanceId>;
    /// `add_variants` with a material per part for each outfit (1 to `MAX_CROWD_PARTS`; one
    /// material covers every part).
    pub fn add_part_variants(
        &self,
        scene: &GpuScene,
        table: &CrowdVariantTable,
        outfits: &[Vec<MaterialId>],
    ) -> Result<CrowdVariantsId, CharacterError>;
    /// One material a part of `mesh` for a pedestrian seeded `seed`; `None` when `look` is.
    pub fn look_parts(&self, mesh: CrowdMeshId, seed: u64) -> Option<Vec<MaterialId>>;
    /// The impostor, baked in outfit `outfit`'s part materials, for the members wearing it.
    pub fn set_outfit_impostor(
        &self,
        mesh: CrowdMeshId,
        outfit: u16,
        impostor: Option<ImpostorId>,
    ) -> Result<(), CharacterError>;
    pub fn outfit_impostor(&self, mesh: CrowdMeshId, outfit: u16) -> Option<ImpostorId>;
}
```

If a name or signature must differ to fit the code, change the spelling, not the meaning, and
say so in the PR.

**Steps.**
1. **Parts and models.** Add the part ranges, `MAX_CROWD_PARTS`, `spawn` and `despawn` as models,
   `parts` and `part_instances`, and the per-part G-buffer list and batches. Then run
   `cargo test -p euc_char_render`. Every existing test must pass unchanged (R12).
2. **Outfit lists** (R6) and the promoted character (R7). Run `cargo test -p euc_char_render`.
3. **Outfit impostors** (R5), and the fade limit on the largest part slot (R4).
4. **Tests**: `part_outfits_bind_by_part_count`,
   `a_two_part_crowd_member_draws_like_its_two_part_character_twin` and
   `parts_draw_one_batch_a_part_and_shadows_stay_whole`.
5. **The look on every form**: `each_part_wears_its_outfit_on_every_form`,
   `outfits_without_their_own_impostor_keep_char_26_s_tint` and
   `a_parted_member_fades_with_no_hole_or_extra`.
6. **Promotion and one part**: `a_promoted_pedestrian_keeps_each_part_s_outfit` and
   `one_material_outfits_on_parts_draw_as_one_part`.
7. **Checks**: every command under Done when, the web profile run included.
8. **Docs** (R13, R14):
   - Module spec:
     - a new Implementation status paragraph after CHAR-31's: "Done (crowd meshes with parts,
       CHAR-32, in review)", in the terms above. It carries the measured numbers, R13's person
       checks and records, and "Provisional on CHAR-26 and CHAR-31 (and CHAR-07, CHAR-08,
       CHAR-25, CHAR-28, CHAR-29 and ANIM-11), all in review";
     - "Still to do":
       - replace "crowd meshes with parts, alpha-cut and translucent ones and their shadows
         among them (CHAR-32)" with "alpha-cut crowd parts and their shadows (CHAR-35),
         translucent crowd parts, a tint per crowd part";
       - "outfit roughness and metallic on crowd impostors" becomes "outfit roughness and
         metallic on crowd impostors without their own bake";
       - "crowd impostors' shadows in the client's lighting maps (CHAR-30)" becomes "...
         (CHAR-30, after GEOM-34)".

     Do not edit the LOD table, "Risks and open questions", Design decisions, Human review
     required, Data formats or the Definition of done boxes.
   - Build spec:
     - this WP's Status and its `Built` paragraph;
     - "Where the code stands": a bullet after CHAR-31's, "Crowd parts (CHAR-32, review): a
       crowd mesh's submeshes draw one instanced draw a part with the materials its outfit
       gives, on bodies, promoted characters and impostors baked per outfit; shadows draw the
       whole mesh";
     - in "Missing", "crowd meshes with parts (CHAR-32)" becomes "alpha-cut crowd parts
       (CHAR-35)";
     - the Level now row gains "crowd parts (CHAR-32)";
     - CHAR-35 and GEOM-34 filed and CHAR-30's row changed, as the ruling lists.
   - `progress.md` and `docs/what-to-use.md`, as the ruling's list says.

**Tests.** Generated neutral data only: CHAR-07's bar and CHAR-28's tube, split into parts by
height, grey and plain coloured materials, and no names from any game. GPU tests return early with
no adapter, and ran on lavapipe here.
- "Split by height": part 0 is the triangles whose vertices' mean height is below the joint
  (1 m), and part 1 is the rest. A three-part split uses thirds of the height.
- Outfit A is `[grey (0.5, 0.5, 0.5), red (0.7, 0.2, 0.2)]` and outfit B is
  `[grey, blue (0.2, 0.3, 0.7)]`. Row 0 is (A, tint 1) and row 1 is (B, tint (0.9, 0.9, 1.0)).
- "A part's interior" is the pixels at least 2 pixels (Chebyshev) from the silhouette and from the
  other part in the body twin's capture. Every interior used in a colour check has at least
  1,000 pixels; the test asserts that before it checks a colour. If a part's interior is smaller,
  move the member nearer or use a view of up to 512 × 512. That is not a loosening.

`euc_char_render/tests/crowd_parts.rs` (GPU):
- `part_outfits_bind_by_part_count`:
  - `add_part_variants` refuses an empty list, a list of nine, an unknown material and a
    translucent one;
  - `set_variants` refuses a three-material outfit on a two-part mesh, and takes one-material
    and two-material outfits;
  - `look_parts` gives the outfit's list, or its one material twice;
  - `add_mesh` refuses a nine-part mesh;
  - a one-part member has no part instances, and a two-part member has one;
  - after `despawn`, `scene.slot` of every part is `None`;
  - `set_outfit_impostor` is refused with no table, for an outfit past the table's, and for an
    unknown mesh. It reads back, and `set_variants` clears it.
- `a_two_part_crowd_member_draws_like_its_two_part_character_twin`. CHAR-07's four
  `(phase, facing)` poses of the split bar. The crowd member wears row 0, and its twin character
  is spawned with `spawn_parts([grey, red])` and the same tint:
  - CHAR-07's `assert_twins` on the normals and depth, within 1% and 2/255;
  - the same `compare` on the Albedo captures, within 1% and 2/255;
  - the worst share and channel are printed.
- `parts_draw_one_batch_a_part_and_shadows_stay_whole`. Ten members of the three-part bar in
  view:
  - `batches()` has three entries for the mesh, parts 0, 1 and 2 in that order, each with
    `instances == 10` and consecutive `first_instance` (0, 10, 20);
  - `stats().batches == 3` and `stats().drawn == 10`;
  - in CHAR-25's renderer shadow view and in its lighting cascade rig, a three-part member's
    depth equals, texel for texel, that of a member of the same mesh without submeshes;
  - `shadow_stats()` is equal for the two.
- `each_part_wears_its_outfit_on_every_form`. The split tube at a distance where each part's
  interior is at least 1,000 pixels. Outfit A and outfit B each have an impostor baked as R5
  says, with sections per part. Seeds wear row 0 and row 1. The forms are:
  - body (tier `Player`);
  - band (CHAR-28's share 8, by distance);
  - switch (CHAR-31's share 8, from a tier toggle);
  - impostor (tier `Minimal`);
  - promoted character (ECS, as `ten_thousand_seeds_keep_their_variant_through_promotion`
    promotes).

  For body, band, switch and character, every pixel of each part's interior is within 1/255 of
  that part's colour (its outfit material's base colour times the tint), with `look_bytes` as
  CHAR-26 measures. For the impostor:
  - each part's median over its interior is within 1/255 of that colour;
  - at least 98% of the interior's pixels are nearer to their own part's colour than to the
    other part's.

  The worst values are printed per form and part.
- `outfits_without_their_own_impostor_keep_char_26_s_tint`. On the split tube with a white mesh
  bake:
  - with no outfit impostor, a row-1 impostor member's group places the mesh's impostor, and
    `Impostors::tint(group)` equals grey times row 1's tint, component by component (CHAR-26's
    rule, part 0's colour). Both parts' interiors show that colour within 1/255;
  - after `set_outfit_impostor(mesh, 1, Some(b))`, the group places `b`, and its tint equals row
    1's tint exactly;
  - after `set_outfit_impostor(mesh, 1, None)`, it is back to the mesh's impostor.
- `a_parted_member_fades_with_no_hole_or_extra`. CHAR-28's twins (body: tier `Player`; impostor:
  tier `Minimal`) for a split-tube member wearing outfit A with its own impostor:
  - a walk through the band, and a CHAR-31 tier switch at 40 m;
  - CHAR-28's `holes_and_extras` is (0, 0) on every frame;
  - every part's entry carries the member's share: each part's pixels split with the impostor's.
- `a_promoted_pedestrian_keeps_each_part_s_outfit`. ECS crowd entities on the two-part tube with
  a two-part character mesh, 64 seeds over a four-row table of two outfits:
  - as crowd bodies, `instance` and `part_instances` have the materials `look_parts` gives;
  - promoted (CHAR-26's mechanism), the character's `instance` and `part_instances` have the
    same materials, and the tint is the look's;
  - demoted again, the crowd body has them again. 0 mismatches;
  - on one seed, each part's interior albedo on the last crowd frame and the first character
    frame differs by at most 1/255;
  - with a three-part character mesh, parts 0 and 1 take the look and part 2 keeps part 0's
    material;
  - a seed of `None` puts every character part back to `SkinnedCharacter::material`.
- `one_material_outfits_on_parts_draw_as_one_part`:
  - the split bar wearing a v1 table (`add_variants`, one material) is bit-identical in the
    Albedo, Normal and Depth captures to the same bar without submeshes;
  - so is the split bar with no table;
  - the Id capture is not compared (R9).

Existing tests: none changes (R12).

**Settings.** None. `cargo run -p xtask -- check-settings` passes unchanged.

**Done when.**
- `cargo test -p euc_char_render` (unit, `crowd_parts`, `crowds`, `crowd_variants`,
  `crowd_fade`, `crowd_switch`, `crowd_impostors`, `crowd_shadows`, `ecs_tiers`, `ecs`, `parts`,
  `map_shadows`, and every existing test)
- `EUC_RHI_WEB_PROFILE=1 cargo test -p euc_char_render --test crowd_parts --test crowds`
- `cargo test -p euc_char_render --features tools`
- `cargo test -p euc_geometry --test impostor` (unchanged)
- `cargo test -p euc_client --test crowd_frames --test population_tiers` (unchanged)
- `cargo run -p xtask -- check-settings`, `check-deps`, `check-server`, `check-plan`
- `cargo run -p xtask -- ci`
- A reviewer can check:
  - no existing test changed;
  - no `Cargo.toml`, WGSL text or settings file changed;
  - no file changed in `euc_geometry`, `euc_geometry_build`, `euc_renderer`, `euc_rhi`,
    `euc_lighting`, `euc_animation`, `euc_population` or `euc_client`;
  - no golden, baseline, budget row or protected path changed.

**Review.**
- A one-part mesh takes exactly the old path: one entry a member, one batch, `part` 0, no part
  instance.
- Shadows draw one whole-mesh entry a member from part 0's slot. No part is in a shadow list.
- Every part's entry carries the member's share. A member with any part slot over
  `DRAW_FADE_MAX_SLOT` switches hard, whole.
- A group's impostor is the outfit's or the mesh's. The tint is the row's tint with the outfit's
  bake, and CHAR-26's colour otherwise.
- The variant table's format, pick, pinned values and canonical text are unchanged, and
  `CrowdLook` is unchanged.
- A promoted character's parts take `look_parts`, and return to its own material without a look.
- Nothing is allocated per member per frame in `prepare`.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Crowds;
Data formats: the variant table; Implementation status: part materials).
````

## Changes to existing WPs in the same PR

- **CHAR-32** is replaced by the full WP above. Its metadata row becomes
  `| P5 | M | CHAR-26, CHAR-31 | todo |`, then `doing`, then `review`, with a `Built` paragraph
  that says "Provisional on: CHAR-26 and CHAR-31 (`review`), and through them CHAR-07, CHAR-08,
  CHAR-25, CHAR-28, CHAR-29 (`review`) and ANIM-11 (`review`)". The paragraph carries the measured
  numbers, R13's person checks (`Person check:` bullets under `Still open:`) and R13's records.
- **CHAR-35 Alpha-cut crowd parts and their shadows** is filed after CHAR-34 in the character
  rendering build spec:

  ```markdown
  ### CHAR-35 Alpha-cut crowd parts and their shadows

  | Milestone | Size | Depends on | Status |
  |---|---|---|---|
  | P5 | M | CHAR-32, CHAR-20, CHAR-25 | todo |

  **Scope.** Filed by `reviews/p5/next-wp-after-char31-ruling.md` (R2). CHAR-32 draws every crowd
  part opaque, so hair cards, lace and foliage on gear show their whole quads. Give a crowd mesh's
  part a coverage (CHAR-20's `PartCoverage`, held per mesh part, since crowd members share a
  mesh): cut its pixels in `char.crowd`, in the renderer's shadow views (`char.crowd_shadow`)
  and in lighting's maps, each with a cut pipeline as CHAR-20's characters have. Shadow lists then
  split per part for cut parts. An outfit impostor bakes the cut with `BakeAlpha::Mask`. Gate: a
  cut crowd part matches its cut character twin (CHAR-07's twin bounds), its holes show in a
  shadow view and a cascade texel for texel against the twin, and with no coverage, frames are
  CHAR-32's.

  **Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Crowds;
  Implementation status: part domains).
  ```

- **CHAR-30**: its metadata row becomes `| P5 | S | CHAR-25, GEOM-34 | blocked: GEOM-34 |`. If
  `xtask check-plan` does not accept that status with a dependency, the status stays `todo`: the
  dependency alone keeps it out of `plan --ready`. Say so in the PR. One paragraph is appended to
  its Scope:

  > Stopped (2026-12-18) under `reviews/p5/char30-coverage-ruling.md` R4. The client wiring is
  > built and kept on the local branch `local/char-30-wip` (86ab1b54). The member's cascade shadow
  > never drops, but its impostor's averages 0.738 of the body's at 2048 texels and 0.784 at 4096,
  > against the bound [0.8, 1.25]. GEOM-34 locates and fixes that first. A person may instead
  > accept another bound (Human review), which removes the dependency. Ruling:
  > `reviews/p5/next-wp-after-char31-ruling.md` (R14).

- **GEOM-34** is filed at the end of `docs/game-engine/build/rendering/geometry.md`, after the
  last WP there:

  ```markdown
  ### GEOM-34 Impostor shadows of thin casters keep their area

  | Milestone | Size | Depends on | Status |
  |---|---|---|---|
  | P5 | M | GEOM-22 | todo |

  **Scope.** Filed by `reviews/p5/next-wp-after-char31-ruling.md` (R14) for CHAR-30. A crowd
  impostor about 0.5 m wide in lighting's sun cascade (one cascade over 120 m, 60° camera) casts
  a shadow smaller than its mesh's by a steady fraction, not by a fixed rim:

  | Cascade texels | Body mean (texels) | Per-frame ratio | Impostor mean / body |
  |---|---|---|---|
  | 2048 | 35.3 | 0.708 to 1.133 | 0.738 |
  | 4096 | 142.0 | 0.768 to 1.056 | 0.784 |

  The only bounds that cover this case are lighting's IoU > 0.95 above 1,000 mesh texels and
  CHAR-25's IoU ≥ 0.85, and neither rules out a shrink this size.

  First locate it, with the same posed tube and bake (`local/char-30-wip`,
  `euc_client/tests/crowd_impostor_shadows.rs`), in geometry's and lighting's own paths: a group
  placement cast through `GroupCasters`, and a GPU scene instance past its impostor distance
  through `CasterSwitch`, in a renderer shadow view and in lighting's cascade, at 2048 and 4096,
  against the mesh. Then:
  - **If geometry's paths reproduce it**, fix it in the shadow path only: the level choice in
    shadow views, the three-frame blend or the coverage test in `fs_impostor_shadow`. G-buffer
    frames stay bit-identical. A shadow golden that moves (HLOD, terrain, foliage) is Human
    review, so stop and report it.
  - **If they do not**, the cause is the crowd's placement. Report it, and file a CHAR WP instead.

  Gate: at 4096 texels a thin impostor's cascade coverage averages within [0.8, 1.25] of its
  mesh's, the existing GEOM-22 and LGT-19 tests pass, and CHAR-30's walk can then pass its R3.

  **Spec.** [geometry.md](../../modules/rendering/geometry.md) (Imposters).
  ```

- No other WP's text changes. CHAR-33 and CHAR-34 stay as CHAR-26 left them. CHAR-33's "the mesh
  part" now has a meaning, but its choice stays open for its expansion.

## Doc changes in the CHAR-32 PR, in one list

| File | Change |
|---|---|
| `docs/game-engine/build/rendering/character-rendering.md` | CHAR-32 replaced by the full WP (status `doing`, then `review` with `Built`). "Where the code stands": Step 8's bullet; "Missing": "crowd meshes with parts (CHAR-32)" becomes "alpha-cut crowd parts (CHAR-35)". The Level now row gains "crowd parts (CHAR-32)". CHAR-35 filed after CHAR-34. CHAR-30's row and Scope paragraph as above |
| `docs/game-engine/build/rendering/geometry.md` | GEOM-34 filed at the end, as above. Nothing else |
| `docs/game-engine/modules/rendering/character-rendering.md` | Implementation status: the new paragraph after CHAR-31's, with the measured numbers, the person checks and R13's records. "Still to do" as Step 8 says. Not the LOD table, "Risks and open questions", Design decisions, Human review required, Data formats or the Definition of done boxes |
| `progress.md` | Status row 19: append ", crowd parts: a crowd mesh's submeshes draw with a material per part from the pedestrian's outfit on bodies, promoted characters and impostors baked per outfit (CHAR-32, review)". In its last cell, "crowd parts (CHAR-32)" becomes "alpha-cut crowd parts (CHAR-35)", and "client impostor shadows (CHAR-30)" becomes "client impostor shadows (CHAR-30, after GEOM-34)". Section 19: a Done bullet saying the same, with the measured numbers (the twins' worst share and channel, the per-part colour checks per form, the batch counts). In the P5 To do line, "crowd meshes with parts (CHAR-32)" becomes "alpha-cut crowd parts (CHAR-35)", and CHAR-30 gains "after GEOM-34". Row 17 (geometry): its last cell gains "thin impostor shadows (GEOM-34)" in its P5 list, or in a P5 list added to the cell if it has none |
| `docs/what-to-use.md` | In the "Hundreds of animated background people in a 3D world" row, after the CHAR-31 clause, add: "; a crowd mesh with parts draws each part in the material its outfit gives (`Crowds::add_part_variants`), and an outfit can have its own impostor bake (`set_outfit_impostor`) (CHAR-32)" |
| `docs/guide/*`, `.claude/skills/make-a-game/SKILL.md` | Unchanged: no guide page covers 3D crowds |

## Stop and report, do not decide

Stop and report it on the board and in the PR, rather than working around it, if:
1. **Another crate must change.** Examples:
   - `spawn_part` refuses a hidden part of a crowd member's model;
   - a part's slot cannot carry its own material while sharing the model's tint;
   - a group cannot place an outfit's impostor;
   - the outfit bake needs a geometry change.

   Those are other modules' code, or R5's choice reopened.
2. **A twin misses.** `a_two_part_crowd_member_draws_like_its_two_part_character_twin` cannot meet
   1% and 2/255, or `one_material_outfits_on_parts_draw_as_one_part` is not bit-identical.
   Report the numbers. Do not loosen past them.
3. **Existing tests.** Any existing test fails. Report it. Do not edit it (R12).
4. **A dependency moves.** CHAR-26, CHAR-28, CHAR-31, CHAR-25 or CHAR-29 changes in review in a
   way that touches the look, the groups, the crowd list or `decide`. Or batch 3 is split so one
   of them leaves the stack. CHAR-32 is provisional on them.
5. **The impostor colour check misses** at a footprint where each part's interior has at least
   1,000 pixels: the median is off by more than 1/255, or fewer than 98% of pixels are nearer
   their own part. Report the numbers per form and part, and the bake's settings. Do not loosen
   the bound or shrink the interior below 1,000 pixels to pass. The bake's `atlas_px` may go up
   to 2048 and `supersample` up to 4; say so if it does. This is CHAR-30's lesson: a bound is
   only checked at a scale where it can measure what it was written for.
6. **WebGPU limits.** The web profile run fails on parts: storage, bind groups or the list's size.
7. **An Open question blocks.** A choice would settle the spec's VAT question or animation's
   crowd clip question.
8. **Disk.** Free disk falls under about 3 GB before `xtask ci`. About 9 GB is free now. Run
   `cargo clean -p` on crates that are not needed, or report. Run `ci` with
   `--allow-missing deny` only if cargo-deny is the missing piece, and say so.
9. **A cost wants a number.** A part limit other than 8, a budget row, or a cap on outfit bakes.
   These are R13's records or Human review. Record it; do not change it.

## Notes for the implementer

- **Order in `prepare`.** Keep `order` sorted by (mesh, id). For each run of one mesh, loop over
  its parts and then its members, pushing an entry with that part's slot. `push_entry`'s
  "same batch" test becomes (mesh, part). The shadow loop after it is unchanged and still pushes
  part 0's whole-mesh entry.
- **`BatchDraw` ranges.** A part's `first_index` is the mesh's `first_index` plus the part's start
  in `MeshData::parts()`, with the same `base_vertex`. Keep the whole-mesh range on `MeshEntry`
  for the shadow lists and `CrowdMapMesh`.
- **Twin helpers.** Copy CHAR-07's `rig`, `add_bar`, `compare` and `assert_twins`, CHAR-26's
  `look_bytes` and `pixel_check`, and CHAR-28's `twins` and `holes_and_extras` into
  `crowd_parts.rs`, since test files share no module here. Split meshes by height with one helper
  used by every test.
- **The bake.** Build `BakeSection`s from `posed.parts()`. Use each outfit material's
  `scene.material(m)` base colour, roughness and metallic. Bake once per outfit, not per row.
- **Commit and PR.** One commit, `CHAR-32 Crowd meshes with parts`, first in stream A's batch 4, on
  top of 1705eb1b (`stream-a-pr-batching-ruling.md`: at most six WPs a batch, one commit a WP).
  The CHAR-35 and GEOM-34 outlines and CHAR-30's row change ride in this commit, as earlier
  rulings filed WPs in the WP that found them. The PR section's first lines say:
  - the WP is provisional on CHAR-26 and CHAR-31, and through them on CHAR-07, CHAR-08, CHAR-25,
    CHAR-28, CHAR-29 and ANIM-11;
  - R13's person checks and records;
  - that no existing test was edited;
  - that CHAR-30 is now blocked on GEOM-34 (R14).
- **The board.** Set CHAR-32 to `in_progress`, then `review`, and add a note on CHAR-30 that
  points to R14. If the eucalyptus MCP server does not connect in the container, say so in the PR.
  The reviewer then updates the board.
