# Next stream A WP after CHAR-08: choice and expansion ruling (Decision Maker, delegated, 2026-12-18)

The stream A implementer asked which P5 WP should come next in batch 3, on top of CHAR-08
(1cbf9e28), and for that WP to be expanded into a full WP that one agent can finish and test in
this container: 4 CPU cores, lavapipe and no GPU, about 14 GB free disk, no network for new
crates, no subagents and no person to ask for weeks. Ollie is away, and the standing instruction
sends this decision here. Nothing in this ruling marks an Open section Decided (R14).

Read for this ruling, at the worktree's head 1cbf9e28 (CHAR-08 on top of batch 2, over batch 1):
- AGENTS.md; `docs/game-engine/build/README.md` (rules for every WP, the WP format);
- `reviews/p5/next-wp-after-anim10-ruling.md` (the model, and its R7 on crowd shadows),
  `next-wp-after-wpart15-ruling.md` (where CHAR-25 was filed), `stream-a-pr-batching-ruling.md`;
- the outlines `xtask plan --ready` offers, and every P5 `todo` WP of a stream A module whose
  dependencies are `done` or at `review` in this stack (listed under "Why not the others");
- the character rendering build spec: "Where the code stands", CHAR-07 and CHAR-08 with their
  `Built` paragraphs, CHAR-21, CHAR-25 to CHAR-29;
- GEOM-16, GEOM-22 and WPART-31 in the geometry and world partition build specs;
- the character rendering module spec: Implementation status (CHAR-07, CHAR-08, CHAR-20,
  CHAR-21), What to build 13 to 15, LOD selection, Crowds, Frame placement, Data formats,
  Integration points, Performance budgets, Definition of done, Testing, Invariants, Known traps,
  Human review required, Risks and open questions, Design decisions;
- `character-rendering.settings.ron` and `geometry.settings.ron` (`geo.imposter_shadows`);
- `progress.md` (status row 19, section 19) and `docs/what-to-use.md` (the crowd row).

Code read:
- `euc_char_render`:
  - `src/crowd.rs`: `CrowdState::prepare` (non-shadow frustums only, the eight-word list,
    `BatchDraw`), `decide` (one group a mesh, key `mesh.0`, `shadows: false`),
    `remove_groups`, `Member`, `CrowdDesc`, `CrowdStats`, `VS_CROWD_WGSL`;
  - `src/feature.rs`: `build_crowd` (returns on shadow views), `build_characters` (the
    `char.shadow_depth` pass into `SHADOW_DEPTH`), `register` (`char.depth`, `char.map_depth`
    with the shadow raster bias, the `char.crowd` pipeline and its group 2), `prepare` (the
    early return when no character draws exist, before `publish_map_frame`), `sync_crowds`,
    `counters`;
  - `src/casters.rs` (`MapShared`, `MapFrame`, `CharacterCasters::cast`, `cull`,
    `CharacterMapDraws::record`), `src/components.rs` (`CrowdCharacter`);
  - `tests/crowds.rs` (the counter list), `tests/crowd_impostors.rs`
    (`no_table_draws_as_char_07`'s exact `crowd_` names,
    `impostor_groups_cast_no_shadow_and_go_on_destroy`), `tests/map_shadows.rs` (the cascade
    rig), `tests/characters.rs` (the shadow view capture), `Cargo.toml`;
- `euc_geometry`: `src/map_casters.rs` (`CasterMaps`, `MapCasterPass`, `pad_to`, `reads`),
  `src/impostor.rs` (`ImpostorRange::shadows`, `group_casters`, `GroupCasters::cast`);
- `euc_lighting/src/feature.rs` (`with_casters`, `with_impostors`, `cast` called in `build`,
  `shadow_feature_casters`);
- `euc_client/src/features.rs` (lighting takes the character hook, not the impostor table),
  `tests/crowd_frames.rs`.

## Question 1: which WP next

**Ruling: CHAR-25 Crowd shadows**, size M, expanded below, with Depends on
`CHAR-07, CHAR-08, CHAR-21`. CHAR-08 is added to the row, because this WP changes the groups
CHAR-08 writes.

Why:
- **It is the next piece of the work CHAR-08 started.** CHAR-08 R7 held crowd impostors'
  shadows off until crowd bodies cast, "so near bodies and far impostors cast alike", and gave
  both to CHAR-25 (its appended Scope sentence). Today, a P5 street of 1,000 pedestrians casts
  no shadow at all. Promoted pedestrians cast as characters, so a pedestrian's shadow vanishes
  the frame animation demotes it. That is the visible flaw left in the P5 crowd path.
- **Everything it needs is built.** CHAR-21's `MapCasters` hook is `done` and takes a
  per-map data buffer (`pad_to`). CHAR-07's crowd list and `vs_crowd` are in this stack.
  Geometry's impostor shadows (GEOM-22) and group casters (WPART-31) are `done`, and are turned
  on by one flag per group (`ImpostorRange::shadows`). CHAR-25 adds two depth pipelines, a
  shadow pass and a hook branch. It adds no crate, no `[dependencies]` line and no setting.
- **It is checkable here.** Each gate compares shadow depth texels against a twin on lavapipe,
  as CHAR-21 compared a character's cascade with a static caster and CHAR-07 compared a body
  with its character twin. Nothing is timed.
- **It is M**, all in `euc_char_render`, with one bounded risk: the hook's data buffer as the
  crowd list. R5 rules it.

On the dependency rule: CHAR-07 and CHAR-08 are at `review` in this stack, not merged. As
before, CHAR-25 lists them (and ANIM-11 through CHAR-07) under Provisional dependencies, under
the batching ruling, and stop condition 4 covers either one moving.

### The order after it

1. **CHAR-29 Population tiers on ECS characters and crowd bodies (M).** It makes Minimal
   pedestrians impostors at any distance, which the P5 split relies on. Population already has
   `PopulationMember.tier`. Its bridge crate is chosen when it is expanded.
2. **CHAR-28 Crowd body and impostor cross-fade (S).** After CHAR-25, so the cross-fade
   expansion can rule on shadows in the band (its Scope sentence below).
3. **CHAR-26 Crowd appearance from the agent seed (M).** It carries the Definition of done's
   "zero identity pops". `PopulationMember.appearance_seed` exists, and the variant reaches
   impostors too (CHAR-D4).

That makes batch 3 CHAR-08, CHAR-25, CHAR-29, CHAR-28 and CHAR-26: five WPs, under the
batching ruling's six. DEST-02 (L) takes the sixth place, or starts batch 4, once DEST-01
passes batch 1's review.

### Why not the others

- **CHAR-29, CHAR-28, CHAR-26**: next, in the order above. CHAR-25 goes first because shadows
  are the one crowd look that every pedestrian is missing now, and because CHAR-28's band must
  say what shadows do.
- **CHAR-27 Crowd atlases in the cook (M)**: tooling, not on the gate, and its crate is still
  to be chosen, with the asset pipeline (L1) unable to link `euc_animation`.
- **DEST-02 Fracture processor (L)**: a gate item, but its base DEST-01 is in batch 1's
  unreviewed PR. It is the pick once that passes.
- **BEH-24 (L)**: its evidence is wall-time benches. On 4 shared cores, those decide nothing.
- **PROC-28, NAV-21 to NAV-24, PROC-14, PROC-27, PROC-30, PROC-31, GAME-60, GAME-61,
  GAME-63, GAME-64, GAME-66, NARR-10, NARR-20, BEH-12, BEH-25 to BEH-28, WPART-39 to
  WPART-41, ANIM-27 to ANIM-33**: as the model ruling found. Each follows a batch 1 or batch 2
  WP that is still unreviewed, and none fixes a visible gap the way CHAR-25 does.
- **ENV-07 (L), ENV-24 (M), VFX-17 (M), WPART-16 (L), CHAR-11 (M), SCRIPT-07 (XL),
  TERR-13 (XL)**: unchanged since the model ruling. There is no `ClothSim` for CHAR-11, no
  WASM runtime in `Cargo.lock` for SCRIPT-07, and no mesh shaders here for TERR-13.
  WPART-16's atlas needs MAT-08. Ocean, clouds and lit particles are not on the gate.

## What the code has, and the gaps that shape the ruling

1. **Characters cast in two places.**
   - **The renderer's shadow views** (`ViewKind::Shadow`): `char.shadow_depth` draws into
     `SHADOW_DEPTH` with `char.depth`, which has no raster bias and culls no faces.
   - **Lighting's maps**, through CHAR-21's hook. Lighting calls `MapCasters::cast` once a view
     in its `build`, after every feature's `prepare`. `char.map_depth` carries the renderer's
     shadow raster bias.
2. **Crowd bodies cast in neither.** `CrowdState::prepare` culls against non-shadow views only.
   `build_crowd` returns on shadow views. Members are hidden scene instances with no
   `FLAG_CAST_SHADOW`, so neither the renderer's bins nor lighting's own casters draw them.
3. **The hook gives a data buffer.** `cast(maps, data)` may append records to `data` (padded
   with `pad_to` to its own stride). `MapCasterPass::data` is that buffer, bound as storage, so
   per-map instance lists need no buffer of their own. Geometry's `GroupCasters` does exactly
   this. `instance_index` counts from the draw's first instance, as CHAR-07's batches rely on.
4. **The hook only works when characters exist.** `prepare` returns before
   `publish_map_frame` when there are no character draws, and `cast` returns `None` when the
   frame is missing. A crowd-only scene would cast nothing.
5. **Impostor groups.** `decide` writes one group a crowd mesh, key `mesh.0`, with
   `shadows: false`. A group has one range, so members of one mesh that differ in
   `cast_shadow` need two groups. With `shadows: true`:
   - geometry draws the group in the renderer's shadow views (GEOM-22, while
     `geo.imposter_shadows` is on, its default);
   - lighting's maps draw it only if the app gave lighting the table
     (`LightingFeature::with_impostors`).

   `euc_client`'s lighting takes the character hook but not an impostor table. CHAR-08 already
   recorded that the client adds no impostor feature.
6. **Existing tests that pin current behaviour.**
   - `no_table_draws_as_char_07` asserts the exact list of `crowd_` counter names.
   - `tests/crowds.rs` asserts that the list contains CHAR-07's four.
   - `impostor_groups_cast_no_shadow_and_go_on_destroy` asserts that geometry's
     `impostor.shadow_drawn` stays 0 for crowd groups.
   - `CrowdStats` is built with a struct literal.
   - `CrowdDesc` literals all use `..CrowdDesc::new(..)`, and `CrowdCharacter` is only made with
     `new`, so a new field with a default compiles everywhere.
7. **The cap counts what is in view.** CHAR-08's cap orders only members in a kept non-shadow
   frustum. Bodies out of view within 80 m are not capped, so the number that cast into a
   cascade is bounded by the members within 80 m, not by `r.char.lod2_cap`.
8. **Budgets.** No row covers crowd shadows. "Character passes, P5 city (1,000 pedestrians)
   ≤ 1.5 ms GPU" is the street soak's, on hardware.
9. **Disk.** About 14 GB free. One debug build of the touched crates' tests and one `xtask ci`
   fit.

## Rulings

**R1. Scope.** CHAR-25 builds, all in `euc_char_render`:
- **Who casts**: `CrowdDesc::cast_shadow`, `CrowdCharacter::cast_shadow` and
  `Crowds::set_cast_shadow`, all true by default, as for characters.
- **Bodies in the renderer's shadow views**: one culled list per shadow view, drawn by a
  depth-only `vs_crowd_depth` in a `char.crowd_shadow` pass.
- **Bodies in lighting's maps**: through CHAR-21's hook, culled per map on the CPU, with their
  lists in the hook's data buffer, whether or not any character exists.
- **Impostor members cast as their members do**: casting and non-casting members of one mesh
  go in separate groups, with `shadows` true and false respectively.
- **Stats and counters**, kept apart from `CrowdStats`.

**R2. Cut and filed, or left in "Still to do".**
- **Crowd impostors' shadows in `euc_client`'s lighting maps.** The client's lighting does not
  take the impostor table, and adding geometry's impostor feature to every game is the
  `WorldFeatures` change CHAR-08 recorded. Filed as **CHAR-30**.
- **Not filed**, and listed in the spec's "Still to do":
  - shadows of crowd parts that are alpha-cut or translucent (CHAR-26 brings those parts);
  - a fade for crowd shadows (characters' fade does not reach their shadow either);
  - a cap on bodies that are out of view and cast (gap 7). That number is a person's call
    (R12).
- **CHAR-28** gains a Scope sentence on shadows in its band (below).

**R3. Who casts.**
- `CrowdDesc` gains `cast_shadow: bool`. `CrowdDesc::new` sets it to true.
- `CrowdCharacter` gains `cast_shadow: bool`. `CrowdCharacter::new` sets it to true, so a
  pedestrian with `SkinnedCharacter::new` and `CrowdCharacter::new` casts in both forms.
- `Crowds::set_cast_shadow(id, cast)` changes it. `cast_shadow(id)` reads it. Both refuse or
  return `None` for a stale id, as `set_tier` and `tier` do.
- `sync_crowds` calls `set_cast_shadow` when an entity's `CrowdCharacter::cast_shadow`
  changes. The member is not respawned.
- The scene instance's flags do not change: `FLAG_HIDDEN` and no `FLAG_CAST_SHADOW`, so the
  renderer's bins and lighting's own casters still skip members. `cast_shadow` is crowd state
  only.

**R4. Bodies in the renderer's shadow views.**
- **The lists.** After the G-buffer list, `CrowdState::prepare` builds one list per view of
  kind `Shadow`, in `views` order. Each list holds the members that:
  - are bodies (`form == Body`);
  - cast;
  - have a clip sphere that touches that view's `view_proj(origin).frustum_planes()`.

  Each list is sorted by (mesh, id). The lists are appended to the same `words` (and so the
  same `char.crowd_words` buffer), with each entry's eight words written exactly as the
  G-buffer list writes them. Each shadow view keeps its own `BatchDraw`s, whose
  `first_instance` counts from the start of the buffer.
- **What stays the same.** The G-buffer list, its batches, `CrowdStats` and `batches()` are
  unchanged. They come first in the buffer and are built as before. A shadow view never adds a
  member to the G-buffer list, and never changes a form.
- **The pass.** `build_crowd` in a shadow view with batches adds the raster pass
  `CROWD_SHADOW_PASS` (`char.crowd_shadow`) at `VisibilityBuffer`. It loads and stores
  `SHADOW_DEPTH`, binds groups 0, 1 and 2 as `char.crowd` does, and makes one instanced
  `draw_indexed` per batch. It is not timed, as `char.shadow_depth` is not.
- **The pipeline `char.crowd_depth`:**
  - vertex `vs_crowd_depth`, no fragment stage;
  - layouts `[view, scene, char.crowd]`;
  - reverse-Z `Depth32Float` with writes and no bias, and both faces, as `char.depth`.
- **`vs_crowd_depth`** reads words 0 to 3, picks the current frame with `crowd_pick`, skins
  the position with `crowd_skin_point`, and returns `u_view.view_proj *
  vec4(instance_point(slot, p), 1.0)`. That is the same position `vs_crowd` gives through
  `finish`. It skins no normal, no tangent and no previous frame. It lives in
  `VS_CROWD_WGSL` beside `vs_crowd`.

**R5. Bodies in lighting's maps.**
- **The published frame.** At the start of `prepare`, `MapShared` clears its crowd frame along
  with `frame`. After `CrowdState::prepare`, and before `prepare`'s early return for no
  character draws, the feature publishes `MapShared::crowd = Some(CrowdMapFrame)`. It holds:
  - the frame number and the scene origin it was made at;
  - for every member that is a body and casts, in id order: its mesh, its id, its clip sphere
    from that origin, and its eight words, written as the G-buffer list writes them;
  - each crowd mesh's `first_index`, `index_count`, `base_vertex` and atlas texture;
  - the mesh pool's skinned vertex buffer and the index buffer.

  It is published only when at least one member casts. The hook never locks the crowd state.
- **`CharacterCasters::cast`** keeps CHAR-21's planes bookkeeping as it is, then works out the
  two parts independently:
  - **characters**: CHAR-21's draws, when this frame's `frame` exists;
  - **crowd**: when this frame's `crowd` exists, each member's sphere is shifted from the
    frame's origin to `maps.origin` (as `last_planes` shifts planes), then culled against each
    map with `sphere_in_map`. Each map's kept members are sorted by (mesh, id). Their words
    are appended to `data` after `pad_to(data, CROWD_WORDS * 4)`, one run per map and mesh:
    `(mesh, first record, count)`.

  It returns one `CharacterMapDraws` holding both parts (either may be empty), or `None` when
  both are empty.
- **`casters()`** is CHAR-21's count (characters per map, summed) plus crowd instances per map,
  summed.
- **`reads()`** names `DEFORMED` only when the character part is not empty. Crowd draws read
  the mesh pool, which is outside the graph.
- **`record`** draws the character part as CHAR-21 does. Then, for the crowd runs of
  `pass.map`, it records:
  - pipeline `char.crowd_map_depth`;
  - `bind_view(0)`, and the scene at group 1;
  - group 2 = `char.crowd` with binding 0 `pass.data` and binding 2 the mesh's atlas;
  - the skinned vertex and index buffers;
  - `draw_indexed(index_count, count, first_index, base_vertex, first)`.

  If both parts exist, the vertex buffer and groups are bound again when moving from one part
  to the other.
- **The pipeline `char.crowd_map_depth`** is `char.crowd_depth` with the renderer's shadow
  raster bias (`-SHADOW_CONSTANT_BIAS`, `-SHADOW_SLOPE_BIAS`), as `char.map_depth` has it.
  `MapPipelines` gains it and `char.crowd`'s layout.
- **No skinning skip.** Crowds are skinned in the vertex stage, so a member out of every view
  but in a map casts in the same frame, with nothing kept from the frame before.

**R6. Impostor members cast as their members do.** In `decide`, a crowd mesh with impostor
members writes up to two groups:
- **key `mesh.0 as u64`**: its casting impostor members, with
  `ImpostorRange { min_distance: 0.0, max_distance: 0.0, shadows: true }`;
- **key `mesh.0 as u64 | CROWD_GROUP_NO_SHADOW`** (`1 << 32`): its impostor members that do
  not cast, with `shadows: false`.

An empty group is removed, as now. `MeshEntry::grouped` becomes one flag per key.
`remove_groups`, `destroy` and the refused-group path (CHAR-08 R6.4) handle both keys. If
either group's `set_group` or `set_range` is refused, all of that mesh's impostor members
become bodies for the frame and are counted in `no_impostor`, as in CHAR-08.
- A crowd whose members all cast has exactly CHAR-08's group count and keys.
- Shadows never change a form. `decide` does not read `cast_shadow` except to choose the
  group.
- `use_impostors`' rustdoc gains one sentence. Impostor members' shadows reach the renderer's
  shadow views through the impostor feature. They reach lighting's maps only if the app also
  calls `LightingFeature::with_impostors` on the same table.

**R7. Stats and counters.**
- `CrowdShadowStats { casting, shadow_drawn }` comes from `Crowds::shadow_stats()`, for the
  last prepared frame:
  - `casting` counts members that are bodies and cast;
  - `shadow_drawn` counts body instances in the renderer's shadow view lists, summed over
    views.
- `CrowdStats` is unchanged (the literal in `tests/crowds.rs` stays as it is).
- `MapShared` sums the crowd instances `cast` recorded this frame over every map and view,
  reset when the frame changes, as `planes` is.
- `CharacterFeature::counters` adds `crowd_shadow_drawn` and `crowd_map_drawn` once either has
  been above zero in some frame. The feature keeps a latch for this, so the names do not come
  and go. A scene that never draws a crowd shadow reports what CHAR-08 reported, so
  `no_table_draws_as_char_07`'s exact name list still holds.
- The debug views are unchanged. Shadow passes draw no colour.

**R8. Existing tests.** One existing test changes, by one statement:
`impostor_groups_cast_no_shadow_and_go_on_destroy` calls `rig.crowds.set_cast_shadow(m, false)`
for its two members before its frames, with the comment "CHAR-25: members that do not cast".
Its name and every assertion stay. No other existing test or expectation changes. If another
existing test fails because crowd members now cast by default, that is stop condition 3. Do
not turn the default off.

**R9. No setting.** The spec's CVars list no crowd shadow switch, and per-member `cast_shadow`
is the characters' model. No key is added, and the settings file is not touched. A game that
wants crowds without shadows sets `cast_shadow` to false.

**R10. Crates, layers, dependencies.** Only `euc_char_render` changes:
- `src/crowd.rs`, `src/casters.rs`, `src/feature.rs`, `src/components.rs` and `src/lib.rs`;
- tests.

`Cargo.toml` is unchanged: `euc_lighting`, `euc_geometry_build` and `euc_geometry_format` are
already dev-dependencies. There is no new crate, third-party dependency, golden, baseline or
budget row. `euc_geometry`, `euc_lighting`, `euc_renderer`, `euc_rhi`, `euc_animation` and
`euc_client` are not changed.

**R11. The person check.** Nothing here is timed. The PR states one look for whoever marks
CHAR-25 done to carry into VER-23: "Person check: CHAR-25: on a real GPU, a street of crowd
bodies and impostors under a low sun, with real crowd content: shadows hold through the 80 m
switch and through a demotion, and the cascade cost of 200 casting bodies against the 1.5 ms
character row." The PR does not edit VER-23 (stream B's).

**R12. Who reviews what.** The PR records for a person, and does not decide:
- bodies that are out of view and cast are not counted against `r.char.lod2_cap` (gap 7);
- in `euc_client` games, crowd impostors cast in the renderer's shadow views but not in
  lighting's maps until CHAR-30.

No LOD table entry, distance, cap default or bias changes.

**R13. Docs.** As listed at the end. `docs/what-to-use.md`'s crowd row gains shadows. No guide
page covers 3D characters, so none is added and the `make-a-game` skill is unchanged, as CHAR-07
and CHAR-08 ruled.

**R14. Open sections.** Nothing here decides an Open item. The spec's open question on vertex
animation textures, and animation's on who chooses a crowd character's clip, are untouched. The
PR must not edit "Risks and open questions", Design decisions or the Definition of done boxes.

## The full WP (replaces the CHAR-25 outline in `docs/game-engine/build/rendering/character-rendering.md`)

````markdown
### CHAR-25 Crowd shadows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-07, CHAR-08, CHAR-21 | todo |

**Goal.** Crowd bodies and their impostors cast shadows, as characters do. A body that casts
(`CrowdDesc::cast_shadow`, `CrowdCharacter::cast_shadow`, true by default) is drawn depth-only
in three places:
- each of the renderer's shadow views that it touches (`char.crowd_shadow`);
- each of lighting's maps that it touches, through CHAR-21's `MapCasters` hook;
- for its impostor, geometry's impostor shadows, since the group's `ImpostorRange::shadows`
  now follows its members.

A pedestrian keeps its shadow when animation demotes it from a character to a crowd body.
Ruling: `reviews/p5/next-wp-after-char08-ruling.md` (R1 to R14).

**Read first.** The ruling. Module spec: Implementation status (CHAR-07, CHAR-08, CHAR-21);
"Crowds"; "Frame placement"; Integration points (geometry, lighting-gi); Invariants; Known
traps. CHAR-07, CHAR-08 and CHAR-21 in this build spec, with their `Built` paragraphs. GEOM-22
and WPART-31. Code:
- `euc_char_render`:
  - `src/crowd.rs`: `CrowdState::prepare` and `decide`, `remove_groups`, `Member`,
    `MeshEntry`, `CrowdDesc`, `VS_CROWD_WGSL`;
  - `src/casters.rs` (all of it);
  - `src/feature.rs`: `prepare` (its early return, `publish_map_frame`), `build_crowd`,
    `build_characters` (the `char.shadow_depth` pass), `register` (`make`, the `char.crowd`
    pipeline), `sync_crowds`, `counters`;
  - `src/components.rs`;
  - `tests/map_shadows.rs`, `tests/crowds.rs`, `tests/crowd_impostors.rs`, `tests/ecs.rs`;
- `euc_geometry`: `src/map_casters.rs`; `src/impostor.rs` (`ImpostorRange`, `group_casters`,
  `GroupCasters::cast` and `GroupDraws::record`, the data-buffer pattern);
- `euc_lighting/src/feature.rs`: `with_casters`, `with_impostors`, where `cast` is called,
  `shadow_feature_casters`.

**Change.**
- `euc_char_render`:
  - `src/crowd.rs`:
    - `cast_shadow` on `CrowdDesc` and each member;
    - `set_cast_shadow`, `cast_shadow` and `shadow_stats`;
    - the shadow view lists and their draws (R4), and `vs_crowd_depth`;
    - the two groups a mesh in `decide` and `remove_groups` (R6);
    - `CROWD_SHADOW_PASS`, `CROWD_GROUP_NO_SHADOW` and `CrowdShadowStats`.
  - `src/casters.rs`: `CrowdMapFrame`, the crowd branch of `cast`, `casters` and `record`, the
    crowd map count, and `MapPipelines`' crowd pipeline and layout (R5).
  - `src/feature.rs`:
    - the `char.crowd_depth` and `char.crowd_map_depth` pipelines;
    - the `char.crowd_shadow` pass in `build_crowd`;
    - publishing the crowd map frame before `prepare`'s early return;
    - `cast_shadow` in `sync_crowds`;
    - the counters and their latch (R7).
  - `src/components.rs`: `CrowdCharacter::cast_shadow`.
  - `src/lib.rs`: exports, and the crate doc's list of what is built.
- Tests:
  - new: `euc_char_render/tests/crowd_shadows.rs`, and unit tests in `src/casters.rs`;
  - the one statement in `impostor_groups_cast_no_shadow_and_go_on_destroy` (R8).

  No other existing test changes.
- Docs as Step 8 lists.

No `Cargo.toml`, settings file, crate, third-party dependency, golden, baseline or budget row
changes. `euc_geometry`, `euc_lighting`, `euc_renderer`, `euc_rhi`, `euc_animation` and
`euc_client` are not changed.

**API.**

```rust
// euc_char_render::crowd
/// The pass crowd bodies cast into the renderer's shadow views in.
pub const CROWD_SHADOW_PASS: &str = "char.crowd_shadow";
/// Key bit of a crowd mesh's impostor group for members that cast no shadow.
pub const CROWD_GROUP_NO_SHADOW: u64 = 1 << 32;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrowdShadowStats { pub casting: u32, pub shadow_drawn: u32 }
pub struct CrowdDesc { /* …, */ pub cast_shadow: bool } // `new`: true
impl Crowds {
    pub fn set_cast_shadow(&self, id: CrowdId, cast: bool) -> Result<(), CharacterError>;
    pub fn cast_shadow(&self, id: CrowdId) -> Option<bool>;
    /// Last prepared frame's casting bodies and their instances in the renderer's shadow views.
    pub fn shadow_stats(&self) -> CrowdShadowStats;
}

// euc_char_render::components
pub struct CrowdCharacter { /* …, */ pub cast_shadow: bool } // `new`: true
```

If a name or signature must differ to fit the code, change the spelling, not the meaning, and
say so in the PR.

**Steps.**
1. **Who casts** (R3): the fields, `set_cast_shadow`, `cast_shadow` and `sync_crowds`. Run
   `cargo test -p euc_char_render` first. Every existing test must pass, except
   `impostor_groups_cast_no_shadow_and_go_on_destroy` before its R8 statement, if crowd groups
   already cast at this step. They should not until step 4.
2. **Shadow views** (R4): the lists, `vs_crowd_depth`, `char.crowd_depth` and the pass. Then
   `crowd_bodies_cast_into_shadow_views`.
3. **Lighting's maps** (R5): the published frame, the hook's crowd branch, `char.crowd_map_depth`,
   and the casters unit tests. Then `crowd_bodies_cast_like_their_character_twin` and
   `a_crowd_only_scene_casts_and_out_of_view_members_too`.
4. **Impostor groups** (R6) and the R8 statement. Then
   `crowd_impostors_cast_as_their_members_do`.
5. **Stats and counters** (R7). Then `shadow_counters_appear_once_a_crowd_casts`.
6. **ECS and the street**: `a_demoted_pedestrian_keeps_its_shadow` and
   `shadows_change_no_form_on_a_p5_street`.
7. **Checks**: every command under Done when, the web profile run included.
8. **Docs** (R13):
   - Module spec:
     - a new Implementation status paragraph, "Done (crowd shadows, CHAR-25, in review)", in
       the terms above, with the measured IoU and depth numbers. It records:
       - shadow views and maps culled per view and per map on the CPU;
       - `vs_crowd_depth`, with no motion;
       - impostor groups split by `cast_shadow`;
       - the two items of ruling R12, for a person.
     - In the CHAR-07 paragraph, "and no shadows" becomes "and no shadows (until CHAR-25,
       below)". In the CHAR-08 paragraph, "with shadows off" becomes "with shadows off (until
       CHAR-25, below)". This follows CHAR-20's "until CHAR-21, below".
     - "Still to do": drop "crowd shadows (CHAR-25)". Add:
       - crowd impostors' shadows in the client's lighting maps (CHAR-30);
       - shadows of alpha-cut and translucent crowd parts (with CHAR-26);
       - a fade for crowd shadows;
       - a cap on out-of-view casting bodies.
     - Integration points:
       - the geometry row's "(CHAR-08)" becomes "(CHAR-08; their groups cast as their members
         do, CHAR-25)";
       - the lighting-gi row's "Character rendering provides" cell gains "; characters and crowd
         bodies as casters in lighting's maps through geometry's `MapCasters` hook (CHAR-21,
         CHAR-25)".

     Do not edit "Risks and open questions", Design decisions or the Definition of done boxes.
   - Build spec:
     - this WP's Status and its `Built` paragraph;
     - "Where the code stands": a crowd shadow bullet, and "crowd shadows (CHAR-25)" dropped
       from **Missing**;
     - the Level now row gains "crowd shadows (CHAR-25)";
     - the CHAR-28 Scope sentence;
     - CHAR-30 appended after CHAR-29.
   - `progress.md` and `docs/what-to-use.md`, as the ruling's list says.

**Tests.** Generated neutral data only: CHAR-07's bar and CHAR-08's tube, generated atlases,
grey materials, no names from any game. GPU tests return early with no adapter, and ran on
lavapipe here. Captures are depth (reverse-Z, 0 where nothing cast): the renderer's shadow view
through `Renderer::capture(view)`, and lighting's cascade through
`read_capture_layer(…, CASCADE_SHADOWS, 0)` as `tests/map_shadows.rs` reads it. "Coverage" is
texels above 0.

`euc_char_render` (unit, `src/casters.rs`):
- `crowd_casters_are_culled_per_map_and_packed_after_padding`:
  - three members of two meshes against three boxes;
  - each map keeps exactly the members whose sphere touches it, sorted by (mesh, id);
  - runs start at `pad_to`'s record index after 20 bytes of another hook's data, and hold each
    member's eight words unchanged;
  - `casters` sums characters and crowd instances;
  - a sphere that is not finite is kept in every map;
  - a frame made at another origin is shifted before culling.

`euc_char_render/tests/crowd_shadows.rs` (GPU):
- `crowd_bodies_cast_into_shadow_views`:
  - a bar member at a frozen clip and phase, and its character twin posed with
    `sample_rows`, as CHAR-07's twin test poses it;
  - each drawn alone with a camera and a `View::shadow` sized so the member spans at least 40
    texels;
  - the two shadow views' coverage IoU is at least 0.995, and depths where both cover are
    within 1e-4;
  - the report has `view1/char.crowd_shadow`;
  - `shadow_stats()` is `{ casting: 1, shadow_drawn: 1 }`;
  - a second member outside the shadow view's frustum is not in its list;
  - with `set_cast_shadow(false)`, the shadow view is empty and the pass is not added;
  - `CrowdStats` and `batches()` equal a run with no shadow view.
- `crowd_bodies_cast_like_their_character_twin`, on `tests/map_shadows.rs`'s cascade rig
  (one cascade, 1024 texels, the character hook):
  - the same member and twin;
  - cascade coverage IoU is at least 0.995, and depths where both cover are within 1e-4;
  - `shadow_feature_casters` is 1 for each;
  - a member with `cast_shadow` false casts nothing;
  - with no hook, nothing casts.
- `a_crowd_only_scene_casts_and_out_of_view_members_too`:
  - with no character at all, a member in view casts in the cascade on the first frame;
  - a member outside the camera's frustum but inside the cascade:
    - is counted in `CrowdStats::culled`;
    - casts in the cascade in the same frame;
    - is counted in `crowd_map_drawn`.
- `crowd_impostors_cast_as_their_members_do`, with CHAR-08's tube and its impostor, a member
  past 80 m:
  - in a shadow view, `impostor.shadow_drawn` is above 0;
  - its shadow view coverage against the same member drawn as a body (tier `Active`, near
    camera, same transform) has IoU at least 0.85;
  - with lighting given `with_impostors` on the table, the member casts in the cascade;
  - with `set_cast_shadow(false)`:
    - the member's group key has `CROWD_GROUP_NO_SHADOW`;
    - `impostor.shadow_drawn` is 0;
  - two members of one mesh, one casting and one not, make two groups, and the scope's
    `placement_count` is 2;
  - `destroy` removes both groups.
- `shadow_counters_appear_once_a_crowd_casts`:
  - with no shadow view and no lighting, the `crowd_` counter names are CHAR-08's exactly;
  - after one frame with a shadow view, `crowd_shadow_drawn` and `crowd_map_drawn` appear;
  - they stay, at 0, when the shadow view goes.
- `a_demoted_pedestrian_keeps_its_shadow`, with an ECS world built as `tests/ecs.rs` builds
  one, on the cascade rig. One entity has:
  - `SkinnedCharacter::new` with a `CharacterPose` of the same rows;
  - `CrowdCharacter::new`;
  - a `WorldTransform`.

  A `CrowdFrame` is inserted and removed every 3 frames over 18 frames. Then:
  - every frame's cascade coverage is at least 0.95 of the character form's;
  - coverage IoU between the two forms at the same pose is at least 0.995;
  - with `CrowdCharacter::cast_shadow` false, the crowd frames cast nothing.
- `shadows_change_no_form_on_a_p5_street`: 1,000 members of two meshes with impostors,
  between 5 and 200 m, cap 200, one 640 × 360 view. The run is made twice, once with a shadow
  view and the cascade rig and once without. Then:
  - forms, `impostor_stats`, `CrowdStats` and `batches()` are equal;
  - `shadow_stats().casting` is the body count;
  - the frame's lavapipe time for each run is printed, not asserted.

`euc_char_render/tests/crowd_impostors.rs`: the one statement of R8.

**Settings.** None changed. `cargo run -p xtask -- check-settings` passes.

**Done when.**
- `cargo test -p euc_char_render` (unit, `crowd_shadows`, `crowd_impostors`, `crowds`, `ecs`,
  `map_shadows`, `bench_crowd`, and every existing test)
- `EUC_RHI_WEB_PROFILE=1 cargo test -p euc_char_render --test crowd_shadows --test crowds --test map_shadows`
- `cargo test -p euc_char_render --features tools`
- `cargo test -p euc_geometry --test impostor` (unchanged)
- `cargo test -p euc_client --test crowd_frames` (unchanged)
- `cargo run -p xtask -- check-settings`, `check-deps`, `check-server`, `check-plan`
- `cargo run -p xtask -- ci`
- A reviewer can check:
  - every existing `euc_char_render` test passes with no expectation changed, and the only
    edit to an existing test is R8's one statement;
  - no `Cargo.toml` and no settings file changed;
  - `euc_geometry`, `euc_lighting`, `euc_renderer`, `euc_rhi`, `euc_animation` and
    `euc_client` are untouched;
  - no golden, baseline, budget row or protected path changed.

**Review.**
- Crowd bodies cast in the renderer's shadow views and in lighting's maps with the same
  skinned position the G-buffer draws, and with the same bias as characters in each place.
- A crowd-only scene casts. The crowd branch does not depend on character draws existing.
- The G-buffer list, `CrowdStats`, `batches()` and every form are unchanged by shadows.
- Impostor groups follow their members' `cast_shadow`. A crowd whose members all cast has
  CHAR-08's groups and keys exactly.
- Members' scene instances keep `FLAG_HIDDEN` and no `FLAG_CAST_SHADOW`.
- The hook never locks the crowd state. Kept buffers are reused, with nothing allocated per
  member per frame in `prepare`.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Crowds;
Frame placement; Integration points).
````

## Changes to existing WPs in the same PR

- **CHAR-25** is replaced by the full WP above. Its metadata row becomes
  `| P5 | M | CHAR-07, CHAR-08, CHAR-21 | todo |`, then `doing`, then `review` with a `Built`
  paragraph that says "Provisional on: CHAR-07 and CHAR-08 (`review`), and through CHAR-07
  ANIM-11 (`review`)".
- **CHAR-28** Scope, appended: "Shadows in the band: CHAR-25 casts each member by its one form
  (a body's depth or its impostor group's). Whether both forms cast inside the band, or the
  shadow switches at its middle, is chosen when this is expanded. The fade does not reach
  shadows, as for characters."

## New outline WP

Append after CHAR-29 in `docs/game-engine/build/rendering/character-rendering.md`:

````markdown
### CHAR-30 Crowd impostor shadows in the client's lighting maps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | CHAR-25 | todo |

**Scope.** Filed by `reviews/p5/next-wp-after-char08-ruling.md` (R2). `euc_client`'s lighting
takes the character hook but not geometry's impostor table, so in a client game crowd
impostors (CHAR-08) cast in the renderer's shadow views but not in lighting's sun cascades and
local maps, and a pedestrian's shadow leaves the cascade at the 80 m switch. Give the client a
way to take one impostor table for the impostor feature and for lighting
(`LightingFeature::with_impostors`), without breaking a game that adds its own
`ImpostorFeature` (`add_feature` refuses a duplicate). How the client is told is chosen when
this is expanded. Gate: in a client game with crowd impostors, a member walking out through
80 m keeps its cascade shadow on every frame, and a game that adds its own impostor feature
still starts.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Crowds;
Integration points: geometry, lighting-gi).
````

## Doc changes in the CHAR-25 PR, in one list

| File | Change |
|---|---|
| `docs/game-engine/build/rendering/character-rendering.md` | CHAR-25 replaced by the full WP (Depends on `CHAR-07, CHAR-08, CHAR-21`; status `doing`, then `review` with `Built`). "Where the code stands": a bullet "Crowd shadows (CHAR-25, review): crowd bodies cast depth-only into the renderer's shadow views (`char.crowd_shadow`) and lighting's maps (CHAR-21's hook, culled per map, a crowd-only scene included), and impostor groups cast as their members do"; **Missing** drops "crowd shadows (CHAR-25)"; "Settings: 9 keys, 3 live" unchanged. The Level now row gains "crowd shadows (CHAR-25)". The CHAR-28 Scope sentence. CHAR-30 appended after CHAR-29 |
| `docs/game-engine/modules/rendering/character-rendering.md` | Implementation status: "Done (crowd shadows, CHAR-25, in review)" with the measured numbers and the records Step 8 lists; the CHAR-07 and CHAR-08 paragraphs' "until CHAR-25, below"; "Still to do" as Step 8 says. Integration points: the geometry and lighting-gi rows as Step 8 says. Not "Risks and open questions", Design decisions, the CVars line or the Definition of done boxes |
| `docs/game-engine/modules/rendering/character-rendering.settings.ron` | Unchanged |
| `progress.md` | Status row 19: append ", crowd shadows: crowd bodies and their impostors cast into shadow views and lighting's maps, and a demoted pedestrian keeps its shadow (CHAR-25, review)"; in its last cell, "crowd shadows (CHAR-25), " is removed and "client impostor shadows (CHAR-30)" is added after "population tiers (CHAR-29)". Section 19: a Done bullet saying the same, with the measured IoU and depth numbers. The P5 To do line drops "crowd shadows (CHAR-25)" and gains "crowd impostor shadows in the client's lighting maps (CHAR-30)" after "population tiers on characters (CHAR-29)". Matrix row 67 is unchanged |
| `docs/what-to-use.md` | The "Hundreds of animated background people in a 3D world" row gains: "; they cast shadows as characters do (`CrowdCharacter::cast_shadow`, true by default), and their impostors' shadows reach lighting's maps when lighting takes the same table (`LightingFeature::with_impostors`) (CHAR-25)" |
| `docs/guide/*`, `.claude/skills/make-a-game/SKILL.md` | Unchanged: no guide page covers 3D characters (as CHAR-07 and CHAR-08 ruled) |

## Stop and report, do not decide

Stop and report it on the board and in the PR, rather than working around it, if:
1. **Another crate must change.** Crowd shadows cannot be drawn without changing
   `euc_geometry`, `euc_lighting`, `euc_renderer`, `euc_rhi`, `euc_animation` or `euc_client`.
   Examples:
   - lighting's data buffer cannot be bound as `char.crowd`'s storage binding in the vertex
     stage;
   - `instance_index` does not count from the first instance on some path;
   - the map pass cannot take a vertex buffer outside the graph.

   Those are other modules' code.
2. **The twins miss.** A body against its character twin cannot reach IoU 0.995 with depths
   within 1e-4, in the shadow view or the cascade, or an impostor's shadow cannot reach 0.85
   against its body with a reasonable bake (frames up to 12 × 12, atlas up to 2,048). Report
   the measured numbers. Do not loosen past them.
3. **An existing test breaks.** An existing test other than R8's fails because members cast by
   default, or because the counters or groups moved. Report it. Do not turn the default off,
   and do not edit that test.
4. **CHAR-07 or CHAR-08 moves.** Their review changes `prepare`, `decide`, the crowd list's
   words, the groups or the member sync, or batch 2 or 3 is split so either one leaves the
   stack. CHAR-25 is provisional on both.
5. **A cost wants a number.** The P5 street with shadows seems to need a cap on casting bodies,
   a new setting, or a changed `r.char.lod2_cap`, bias or distance. That is Human review
   required (R12). Record it; do not change it.
6. **An Open question blocks.** A choice would settle the spec's open VAT question or
   animation's clip-choice question.
7. **Disk.** Free disk falls under about 3 GB before `xtask ci`. Then report. Run `ci` with
   `--allow-missing deny` only if cargo-deny is the missing piece, and say so.

## Notes for the implementer

- **Order.** Do Step 2 before Step 3. The shadow view is the simpler place to check
  `vs_crowd_depth` against the twin. Once it matches there, a cascade miss is the hook's
  packing, not the skinning.
- **One pose.** Freeze the member and its twin at the same clip and phase, with
  `set_frame(id, clip, phase)` and `set_pose_rows(sample_rows(clip, phase))`. CHAR-07's twin
  test shows how.
- **Why the data buffer.** Do not draw the G-buffer list into every map: it holds only members
  some camera sees, so out-of-view members in a cascade would cast nothing, and in-view ones
  would be drawn into maps they do not touch. Per-map runs in `data` are what geometry's group
  casters do.
- **The early return.** `prepare` returns before `publish_map_frame` when there are no
  character draws. Publish the crowd frame above that return, or a crowd-only scene casts
  nothing (`a_crowd_only_scene_casts_and_out_of_view_members_too` checks this).
- **Lock order.** `prepare` holds the crowd lock, then takes `MapShared`'s. `cast` takes only
  `MapShared`'s. Keep it so.
- **Kept buffers.** Keep the shadow view lists and draws in the crowd state, as CHAR-07 keeps
  `order`, `words` and `draws`. The hook's per-map vectors are made each frame, as CHAR-21's
  `cull` makes them. That is accepted and recorded.
- **Commit and PR.** One commit, `CHAR-25 Crowd shadows`, second in stream A's batch 3, on top
  of 1cbf9e28 (`stream-a-pr-batching-ruling.md`: at most six WPs a batch). The PR section's
  first lines say:
  - the WP is provisional on CHAR-07 and CHAR-08 (and ANIM-11);
  - the R11 person check for VER-23;
  - the two items of R12, recorded for a person;
  - R8's one-statement test edit.
- **The board.** If the eucalyptus MCP server does not connect in the container, say so in the
  PR. The reviewer then updates the board.
