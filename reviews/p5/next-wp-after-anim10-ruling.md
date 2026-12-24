# Next stream A WP after ANIM-10: choice and expansion ruling (Decision Maker, delegated, 2026-12-18)

The stream A implementer asked which P5 WP should start batch 3, on top of batch 2's head, and
for that WP to be expanded into a full WP that one agent can finish and test in this container
(4 CPU cores, lavapipe and no GPU, no network for new crates, no release builds, a 3-hour CI gate
running beside it, no person to ask for weeks). Ollie is away, and the standing instruction sends
this decision here. Nothing in this ruling marks an Open section Decided (R15).

Read for this ruling, at the worktree's head f2f5642e (ANIM-10 on top of CHAR-07, WPART-15,
NARR-09, BEH-11 and ANIM-11, over batch 1): AGENTS.md; `docs/game-engine/build/README.md` (rule 1
on provisional dependencies, the WP format); `reviews/p5/next-wp-after-wpart15-ruling.md` (the
model), `anim10-ruling.md` (its filed outlines), `stream-a-pr-batching-ruling.md`; the outlines
`xtask plan --ready` offers and every P5 `todo` WP of a stream A module whose dependencies are
`done` or at `review` in this stack (listed under "Why not the others"); BEH-24 in full; GEOM-05,
GEOM-16 and GEOM-22 in full; CHAR-07 in full with its `Built` paragraph, and CHAR-25 to CHAR-27;
the roadmap's P5 → P6 gate; the character rendering module spec (Implementation status, What to
build 13 to 15, LOD selection, Crowds, Frame placement, Public API sketch, Data formats and its
CVars, Integration points, Performance budgets, Definition of done, Testing, Task slicing step 7,
Invariants, Known traps, Human review required, Risks and open questions, Design decisions);
`character-rendering.settings.ron`; `verify/baselines/reference/euc_char_render.json`;
`progress.md` (status row 19, section 19); `docs/what-to-use.md`. Code:
- `euc_char_render`: `src/crowd.rs` (`Crowds`, `CrowdState::prepare`, `Member`, `MeshEntry`,
  `member_sphere`, `skin_point`, `clip_spheres`, `CrowdStats`), `src/feature.rs` (`classify`, the
  main-view rule, `update_scene` and `sync_crowds`, `apply_setting`, `KEYS`, `counters`,
  `destroy`), `src/lod.rs` (`CharacterLodChain::classify` and `assign`, `CharacterTier`,
  `screen_distance`), `src/lib.rs` (`CharacterError`), `Cargo.toml`, `tests/crowds.rs` (the
  `CrowdStats` literal, the counters check);
- `euc_geometry`: `src/impostor.rs` (`Impostors::{register, scoped, set_group, set_range,
  set_opacity, remove_group, remove, group_count, placement_count}`, `ImpostorPlacement`,
  `ImpostorRange`, `ImpostorFeature`, the motion it writes), `src/lib.rs` exports, `Cargo.toml`
  (the dev-dependency on `euc_geometry_build`);
- `euc_geometry_build::impostor` and `euc_geometry_format::impostor` (the API in GEOM-05);
- `euc_renderer`: `src/renderer.rs` (`render`: every feature's `update_scene`, then every
  `prepare`; `add_feature`: `DuplicateFeature` and `order_features`), `src/mesh.rs` (`MeshData`),
  `src/deferred.rs` (`DebugView::Albedo`), `src/scene.rs` (`transform`);
- `euc_client`: `src/features.rs` (`WorldFeatures::add` adds no impostor feature; `FEATURES`);
- the dev-dependencies of `euc_lighting`, `euc_world_render` and `euc_terrain_render` (each bakes
  impostors in tests through `euc_geometry_build`);
- the absence of `ClothSim` in `euc_physics` and of any WASM runtime in `Cargo.lock`.

## Question 1: which WP next

**Ruling: CHAR-08 Impostors for far characters**, size M, expanded below, with Depends on
`CHAR-07, GEOM-05, GEOM-16` (GEOM-16, done, is the draw it uses and is added to the row).

Why:
- **It is the gate's missing piece.** The P5 → P6 gate asks for "the densest districts at the P5
  population budgets", and the spec's P5 split for 1,000 pedestrians is about 32 on the GPU
  skinning path, about 200 crowd bodies, and **the rest impostors**. CHAR-07 built the 200; with
  no LOD3, the other 770 are either drawn as bodies (past the LOD2 cap and its 0.20 ms row) or not
  at all. The module's Definition of done for P5 ("crowd path holds 1,000 pedestrians at the P5
  caps") cannot be met without it.
- **It finishes the stream's own work.** CHAR-07 (batch 2) left `r.char.lod2_cap` and the table's
  LOD3 to CHAR-08 by name (its R2 and CHAR-08's appended Scope sentence). CHAR-08 reads only
  CHAR-07's handle and its `prepare`.
- **Everything it needs is built and done.** Geometry's impostor baker (GEOM-05), its draw
  (GEOM-16: placements in keyed groups, culled per view, lit through the G-buffer) and its
  shadows (GEOM-22) are `done`. CHAR-08 adds no pass, no shader, no crate and no `[dependencies]`
  line: it decides who is drawn as what and writes geometry's placements.
- **It is checkable here.** The impostor bake runs on the CPU and gives the same bytes on every
  machine. The draw is checkable on lavapipe against the body it stands for, as GEOM-16 checked a
  slab against its impostor (IoU and mean colour difference). No timing claim is needed: no new
  budget row exists for P5 impostors, and none is added.
- **It is M**, and its risk is bounded by one ordering question (R5), ruled below.

On the dependency rule: CHAR-07 is at `review` in this stack, not merged to main, so rule 1's
"merged to main at `review`" is not met to the letter. The model ruling built CHAR-07 on ANIM-11
the same way, under the batching ruling (one PR, one CI run on the stack head, review per WP).
CHAR-08 follows that precedent: it lists CHAR-07 (and, through it, ANIM-11) under Provisional
dependencies, and stop condition 4 covers CHAR-07 moving.

Why not the others:
- **DEST-02 Fracture processor (L)** is also a gate item ("destruction at v1+ budgets"). Its base
  DEST-01 is in batch 1's CI gate and not yet reviewed, so it is the base most likely to move, and
  it is an L with a robust Voronoi clipper and goldens. It is the natural pick once DEST-01 passes
  review.
- **BEH-24 Perception broad phase for city load (L)** is gate-relevant and CPU-only, and its base
  BEH-23 is merged at `review`. Its evidence is a wall-time bench against the perception budget;
  on 4 cores that share the machine with a 3-hour CI gate, timings are not evidence, and the
  choice it must make (candidates on the jobs or not) is decided by those timings. It is a good
  pick on a quiet machine.
- **CHAR-26 Crowd appearance from the agent seed (M)** carries the Definition of done's "zero
  identity pops". CHAR-D4 says the seed is "shared by mesh and impostor", so building CHAR-08 first
  lets CHAR-26 cover all three forms at once (its Scope gains the sentence below). It also needs
  population's `appearance_seed` request.
- **CHAR-25 Crowd shadows (M)**: bodies cast no shadow. If CHAR-08 lands first, body and impostor
  shadows turn on together in CHAR-25 (R7), rather than near bodies casting and far ones not.
- **CHAR-27 Crowd atlases in the cook (S)**: tooling, not on the gate, and its crate is still to
  be chosen. It gains the crowd impostor's cook (below).
- **ANIM-27 Crowd clip crossfades (S)**: polish that also needs a CHAR change to the crowd words,
  next to an Open question on who changes a crowd clip.
- **ANIM-28, ANIM-29, ANIM-30, ANIM-32, ANIM-33**: follow-ups to ANIM-10, the newest commit in the
  stack and unreviewed. They add hero quality, not a gate item.
- **PROC-28 City layouts in the bake (M)** is on the path to NAV-09 and POP-06 (pedestrians), but
  POP-06 also waits on BEH-13 and BEH-14, so it unblocks nothing now. It is a good pick after
  PROC-13's review.
- **NAV-21 to NAV-24, PROC-14, PROC-27, PROC-30, PROC-31, GAME-60, GAME-61, GAME-63, GAME-64,
  GAME-66, NARR-10, NARR-20, BEH-12, BEH-25 to BEH-28, WPART-39 to WPART-41**: each follows a
  batch 1 or batch 2 WP that is still unreviewed. Stacking a follow-up on it compounds rework if
  review changes it, and none is the gate's missing piece the way LOD3 is.
- **ENV-07 (L), ENV-24 (M), VFX-17 (M), WPART-16 (L), CHAR-11 (M), SCRIPT-07 (XL), TERR-13 (XL)**:
  as the model ruling found, unchanged. Ocean, clouds and lit particles are not on the gate.
  WPART-16's atlas needs textured proxy materials (MAT-08). There is still no `ClothSim` for
  CHAR-11, no WASM runtime in `Cargo.lock` for SCRIPT-07, and no mesh shaders here for TERR-13.
  CHAR-23 stays blocked on MAT-08.

## What the code has, and the gaps that shape the ruling

1. **Geometry draws impostors.** `Impostors` is a shared table: `register(Impostor) ->
   ImpostorId` (validated), `set_group(key, Vec<ImpostorPlacement>)` (refused for an unknown
   impostor or a non-finite placement), `set_range`, `set_opacity`, `remove_group`, and `scoped(n)`,
   a handle whose keys never touch another scope's groups. `ImpostorFeature` (`geometry.impostors`)
   draws every group's placements as camera-facing quads into the G-buffer at `VisibilityBuffer`,
   culled per view (on the GPU past `GPU_CULL_MIN_PLACEMENTS`, 256). Placements are not GPU-scene
   instances, so their motion vectors are the camera's only. `ImpostorRange::shadows`, true by
   default, makes shadow views and lighting's maps draw a group. `geo.imposters` turns the feature
   off.
2. **Geometry bakes impostors on the CPU.** `euc_geometry_build::impostor::bake_impostor(BakeMesh,
   [BakeMaterial], ImpostorSettings)` gives the same bytes on every machine. Runtime crates take a
   baked `Impostor`, and their tests bake with `euc_geometry_build` as a dev-dependency (lighting,
   world render, terrain render). The baker links `meshopt`, so no shipping crate should link it.
3. **A crowd mesh is skinned, and an impostor of its bind pose is a T-pose.** The cook's impostor
   step reads a cooked mesh as it stands. A pedestrian impostor needs the mesh posed at a chosen
   clip and phase first. CHAR-07's CPU twin (`sample_rows` and `skin_point`) already poses
   vertices for the clip spheres.
4. **CHAR-07's crowd draw.** `CrowdState::prepare` culls each member by its clip sphere against
   the non-shadow views and batches the seen ones by mesh. `CrowdStats` is built with a struct
   literal in `tests/crowds.rs`, so adding fields to it would change an existing test. Members do
   not keep their transform (the scene does, as a `Mat4`).
5. **The LOD table is built.** `CharacterLodChain::classify(tier, distance)` gives `Impostor` past
   `distances_m[2]` (80 m) for `Active` and `Reduced`, always for `Minimal`, never for `Player`.
   `classify` in `feature.rs` measures `screen_distance` from the main view (the first
   `ViewKind::Main`, else the first non-shadow view). Crowd members have no tier.
6. **Frame order.** The renderer runs every feature's `update_scene`, then every feature's
   `prepare`, in an order `order_features` derives from resource uses with ties broken by add
   order. `ImpostorFeature` also uses `PreDepth` (its cull), so whether it prepares before or after
   the character feature is not something CHAR-08 should rely on.
7. **`euc_client` adds no impostor feature.** World render and terrain tell the app to add
   `ImpostorFeature` itself, and `add_feature` refuses a second feature of the same name. Adding
   one to `WorldFeatures` would break a game that already adds its own.
8. **Settings.** `r.char.lod2_cap` (Int 0 to 2000, default 400, phase 5) is not live. The module
   spec's CVars line says "200 at P5, 400 at P7", and the file's help text says the same; the
   default is 400. The file has 9 keys, 2 live.
9. **Budgets.** The only impostor row is "Impostor quads, P7 remainder of 2,000 pedestrians ≤ 0.15
   ms GPU", measured by the street soak. There is no P5 impostor bench row, and the baseline file
   has none.
10. **The distance gap of CHAR-07 R6 grows.** Animation promotes a crowd character to a graph
    within 80 m (`anim.lod_distances_m.quarter`) and demotes it past 96 m. The table starts LOD3
    at 80 m. So with every default, an ECS pedestrian goes from the GPU skinning path straight to
    an impostor, and bone-texture bodies are drawn only for members animation keeps as a phase
    inside 80 m (its per-tick promotion cap, an `AnimLodPin(Minimal)`) and for handle members.
11. **Disk.** About 21 GB free. A debug build of the touched crates' tests and one `xtask ci` fit.

## Rulings

**R1. Scope.** CHAR-08 builds, all in `euc_char_render`:
- **Crowd impostors**: a crowd mesh may name an impostor registered in geometry's `Impostors`
  table (`Crowds::use_impostors`, `set_impostor`).
- **The form of each member** (`CrowdForm::{Body, Impostor}`), decided each frame from the LOD
  table (a member's `CharacterTier`, `Crowds::set_tier`, against its screen-size distance) and the
  LOD2 cap (`r.char.lod2_cap`, made live).
- **Impostor members as placements**, one group a crowd mesh, in a scope of their own, with no
  shadows; bodies drawn by CHAR-07's pass.
- **The posed mesh** (`crowd_posed_mesh`): a crowd mesh posed at a clip and phase by the CPU twin,
  unskinned, ready for geometry's baker.
- **Stats and counters** for the split, kept apart from `CrowdStats`.

**R2. Cut and filed, or left in "Still to do".**
- **Cross-fade and hysteresis** between a body and its impostor (a screen-door band, as
  geometry's GEOM-24 switch has, and a margin at the cap so two members at equal distance do not
  trade forms each frame): **CHAR-28**. CHAR-08 switches in one frame, with no margin.
- **Tiers from population** on ECS characters and crowd bodies (population's
  `PopulationMember.tier` through the client, so a Minimal pedestrian is an impostor at any
  distance): **CHAR-29**. CHAR-08's ECS members are `Active`; the handle sets tiers.
- **Crowd impostors' shadows** turn on with crowd bodies' in **CHAR-25** (its Scope gains a
  sentence). CHAR-08's groups cast nothing (R7).
- **The impostor per appearance variant** goes to **CHAR-26**, and **the crowd impostor's cook**
  (geometry's impostor step over the posed mesh) to **CHAR-27**. Both Scopes gain a sentence.
- **Not filed**, and listed in the spec's "Still to do":
  - skinned characters (the GPU skinning path) at LOD3 still draw their own mesh; animation
    demotes ECS pedestrians to the crowd form past 96 m anyway;
  - one impostor a crowd mesh, whatever its clip (no walk and idle impostors);
  - object motion for moving impostors (geometry's placements carry no previous transform, so a
    walking impostor's motion vector is the camera's);
  - `euc_client` adding geometry's impostor feature to every 3D game (a `WorldFeatures` change
    that would break games adding their own; a game adds it today, as for HLOD and foliage);
  - the `lod` and `batch` debug views do not tint impostors (geometry draws them with no override).

**R3. Impostors for crowd meshes.**
- **`Crowds::use_impostors(impostors)`** keeps `impostors.scoped(CROWD_IMPOSTOR_SCOPE)`. Calling it
  again first removes this crowd's groups from the old table. The app must add one
  `ImpostorFeature` on the same table, as for HLOD and foliage; the rustdoc says so with a
  three-line example.
- **`set_impostor(mesh, Some(id))`** draws that mesh's impostor members as `id`. `None` stops it.
  It is refused with `CharacterError::NoImpostorTable` before `use_impostors`, and with
  `UnknownCrowdMesh` for an unknown mesh. It does not check the id against the table, since the
  table has no query for one. A refused group (R6) covers an unknown or removed id.
- **The impostor is baked by the caller** from `crowd_posed_mesh` with geometry's baker, in the
  model space of the crowd mesh. Its bounds are then the posed body's, and a placement at the
  member's transform puts it where the body would stand.
- **`crowd_posed_mesh(mesh, atlas, clip, phase)`** returns a copy of `mesh` with positions,
  normals and tangents skinned by the CPU twin:
  - the palette is `sample_rows(clip, phase)`;
  - weights are taken over their sum, as `vs_crowd` takes them (CHAR-07's recorded difference);
  - normals and tangents use the rows' 3 × 3 part as `crowd_skin_normal` and `crowd_skin_tangent`
    do, then normalise;
  - joints and weights are emptied, so the result is a static mesh;
  - uvs, uv1, indices and parts are copied.

  It refuses an unskinned mesh (`NotSkinned`) and a joint past the atlas (`CrowdJoints`), and
  never panics.

**R4. Tiers.** Each member has a `CharacterTier`, `Active` at spawn. `Crowds::set_tier(id, tier)`
sets it, and `tier(id)` reads it. The table's rows apply as they are. A crowd member is never
drawn at Hero or Near: any LOD but `Impostor` is a body. No row, distance or cap changes.

**R5. When the form is decided.** In `update_scene`, after `sync_crowds`, from **the main view of
the last prepared frame**:
- `prepare` keeps a copy of this frame's main view (the rule `classify` uses: the first
  `ViewKind::Main`, else the first non-shadow view) and the frustum planes of every non-shadow
  view.
- `update_scene` runs for every feature before any `prepare` (`Renderer::render`). So the groups
  are written before geometry's feature prepares, whatever order `order_features` gives the two
  features, and a member is drawn as a body or as an impostor in a frame, never both and never
  neither.
- The decision is a frame late. The `lod` view's tint is already a frame behind the pick, and a
  frame at 80 m does not show.
- Before any frame has prepared (no kept view), or with no table, every member is a body: CHAR-07
  exactly.

**R6. The rule.** For every member, in id order:
1. `d` is `screen_distance(main, |c − camera|)`, where `c` is the centre of the member's current
   clip sphere at its transform (what `Crowds::bounds` returns). `lod` is
   `chain.classify(tier, d)` with the characters' chain (`r.char.lod_distances_m`).
2. If `lod` is `Impostor` and the member's mesh has an impostor, the member is an **impostor**.
   If the mesh has none, it is a **body**, counted in `no_impostor`.
3. Every other member is a body candidate. Candidates whose sphere touches a kept frustum are
   ordered: `Player` tier first, then by `d`, then by id. The first `r.char.lod2_cap` stay bodies.
   Each later one becomes an impostor if its mesh has one (counted in `over_cap`); if not, it stays
   a body (counted in `no_impostor`). Candidates outside every kept frustum stay bodies, which
   `prepare` culls as before, and are not counted against the cap.
4. For each crowd mesh with at least one impostor member, the group with key `mesh.0 as u64` is
   set to their placements in member id order:
   - each placement is `ImpostorPlacement { impostor, position, rotation, scale }` with the
     member's own transform;
   - the group's range is `ImpostorRange { min_distance: 0.0, max_distance: 0.0, shadows: false }`;
   - a mesh with none has its group removed.

   If `set_group` refuses (the impostor was removed from the table), that mesh's impostor members
   are bodies this frame, counted in `no_impostor`. It is never an error and never a panic.
5. **A member that becomes a body** keeps its motion. CHAR-07's `prepare` already makes every
   member, drawn or not, remember the clip and phase it had this frame, and the hidden scene
   instance keeps its previous transform. Keep that for impostor members, so a member's first body
   frame draws with last frame's phase and transform, as a body that stayed a body does. Only a
   snap, a clip change or a first draw has none (CHAR-07).

Members keep the transform they were given (`spawn`, `set_transform`, `teleport`, the ECS sync),
so placements never decompose the scene's matrix. `prepare` draws bodies only. `CrowdStats.drawn`
and `culled` count bodies, and impostor members are in neither.

**R7. No shadows yet.** Crowd bodies cast none (CHAR-25), so their impostors cast none either: a
crowd that throws shadows only past 80 m would look wrong. CHAR-25 turns both on (its Scope
sentence below).

**R8. The cap setting.** `r.char.lod2_cap` becomes live:
- it is added to `KEYS`;
- `apply_setting` takes `Int` 0 to 2000, the file's range, and refuses anything else;
- 0 makes every candidate with an impostor an impostor.

**The default stays 400.** The spec says 200 at P5, and the caps are under Human review required;
the mismatch is recorded in Implementation status and the PR for a person, not changed here. The
help text stays as it is.

**R9. Stats, counters and debug views.**
- `CrowdImpostorStats { impostors, over_cap, no_impostor }` per decided frame, from
  `Crowds::impostor_stats()`. `CrowdStats` is unchanged (the literal in `tests/crowds.rs` stays as
  it is). `Crowds::form(id)` gives a member's last decided form.
- Once `use_impostors` has been called, `CharacterFeature::counters` adds `crowd_impostors`,
  `crowd_over_cap` and `crowd_no_impostor`. A feature with no table reports what it did before.
- The `lod` and `batch` views tint bodies as before. Impostors keep their baked colours (R2).

**R10. Destroy.** `CharacterFeature::destroy` removes this crowd's groups from the table. The
impostors themselves belong to whoever registered them.

**R11. Crates, layers, dependencies.**
- `euc_char_render`: `src/crowd.rs`, `src/feature.rs` and `src/lib.rs` change. `src/impostor.rs`
  (new) may hold R3, R5 and R6 if `crowd.rs` grows past reading.
- `Cargo.toml` `[dev-dependencies]` gain `euc_geometry_build` and `euc_geometry_format`, each with
  a comment ("Crowd impostors baked in tests (CHAR-08)"), as lighting's, world render's and terrain
  render's tests do. Both are L0 engine crates already in the workspace.
- No `[dependencies]` line changes: `Impostors`, `ImpostorId`, `ImpostorPlacement` and
  `ImpostorRange` come from `euc_geometry`, already a dependency.
- No new crate, third-party dependency, golden, baseline or budget row. `euc_geometry`,
  `euc_renderer`, `euc_rhi`, `euc_animation` and `euc_client` are not changed.

**R12. The person check.** Nothing here is timed. The PR states one look for whoever marks CHAR-08
done to carry into VER-23, as GEOM-16's look was: "Person check: CHAR-08: on a real GPU, a
pedestrian's impostor against its body at the 80 m switch in a viewport, with real crowd
content." The PR does not edit VER-23 (stream B's).

**R13. Docs.** As listed at the end. `docs/what-to-use.md`'s crowd row gains the impostor. No
guide page covers 3D characters, so none is added and the `make-a-game` skill is unchanged (as
CHAR-07 ruled).

**R14. Who reviews what.** No LOD table entry, distance, cap default or shading-model id changes.
The cap's default against the spec's P5 number, and the distance gap (gap 10 above), stay under
Human review required, recorded and not decided.

**R15. Open sections.** Nothing here decides an Open item.
- The open question on vertex animation textures for small crowd meshes is untouched.
- Animation's Open question on who chooses a crowd character's clip is untouched.

The PR must not edit "Risks and open questions", Design decisions or the Definition of done boxes.

## The full WP (replaces the CHAR-08 outline in `docs/game-engine/build/rendering/character-rendering.md`)

````markdown
### CHAR-08 Impostors for far characters

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-07, GEOM-05, GEOM-16 | todo |

**Goal.** The table's LOD3 for crowds. A crowd mesh names an impostor baked by geometry (GEOM-05)
from the mesh posed by the CPU twin (`crowd_posed_mesh`). Each frame every crowd member is drawn
either as a body (CHAR-07) or as one quad of that impostor through geometry's impostor draw
(GEOM-16), never both. The form comes from the LOD table (the member's `CharacterTier` against its
screen-size distance) and from `r.char.lod2_cap`, which becomes live: past the cap the farthest
bodies become impostors. Ruling: `reviews/p5/next-wp-after-anim10-ruling.md` (R1 to R15).

**Read first.** The ruling. Module spec: Implementation status (CHAR-05, CHAR-07); What to build
13 to 15; "LOD selection"; "Crowds"; "Frame placement"; Data formats (CVars); Integration points
(geometry); Performance budgets; Invariants; Known traps; Human review required. GEOM-05, GEOM-16
and GEOM-22 in the geometry build spec. CHAR-07 in this build spec, with its `Built` paragraph.
Code:
- `euc_char_render`: `src/crowd.rs` (`Crowds`, `CrowdState::prepare`, `Member`, `MeshEntry`,
  `member_sphere`, `skin_point`, `clip_spheres`), `src/feature.rs` (`classify` and its main-view
  rule, `update_scene`, `sync_crowds`, `prepare`, `apply_setting`, `KEYS`, `counters`,
  `destroy`), `src/lod.rs`, `src/lib.rs`, `tests/crowds.rs`, `tests/ecs.rs`;
- `euc_geometry`: `src/impostor.rs` (`Impostors`, `ImpostorPlacement`, `ImpostorRange`,
  `ImpostorFeature`, counters), `tests/impostor.rs` (the slab against its impostor);
- `euc_geometry_build::impostor` (`bake_impostor`, `BakeMesh`, `BakeMaterial`,
  `ImpostorSettings`), `euc_geometry_format::impostor` (`Impostor`, `ImpostorLayout`);
- `euc_renderer`: `src/renderer.rs` (`render`: `update_scene` before any `prepare`), `src/mesh.rs`
  (`MeshData`), `src/deferred.rs` (`DebugView::Albedo`).

**Change.**
- `euc_char_render`:
  - `src/crowd.rs`: `CROWD_IMPOSTOR_SCOPE`, `CrowdForm`, `CrowdImpostorStats`, the `Crowds`
    methods below, each member's tier, transform and form, the mesh's impostor, the form decision
    and the groups (R3 to R7, R9). If the file grows past reading, put the impostor parts in
    `src/impostor.rs` (new).
  - `src/feature.rs`: the kept main view and frustums in `prepare`; the decision after
    `sync_crowds` in `update_scene`; `r.char.lod2_cap` in `KEYS` and `apply_setting`; the cap
    passed to the crowd state; counters; groups removed in `destroy` (R5, R8 to R10).
  - `src/lib.rs`: exports, `CharacterError::NoImpostorTable`, and the crate doc's list of what is
    built.
  - `Cargo.toml`: `[dev-dependencies]` gain `euc_geometry_build` and `euc_geometry_format`, with
    one comment.
- Tests:
  - new: `euc_char_render/tests/crowd_impostors.rs`, and unit tests for `crowd_posed_mesh`;
  - additions: `euc_char_render/tests/ecs.rs`.

  No existing assertion changes.
- Settings: `r.char.lod2_cap` gains `live: true`. Nothing else in the file.
- Docs as Step 8 lists.

No new crate, `[dependencies]` line, third-party dependency, golden, baseline or budget row.
`euc_geometry`, `euc_renderer`, `euc_rhi`, `euc_animation` and `euc_client` are not changed.

**API.**

```rust
// euc_char_render::crowd
/// The scope of geometry's impostor table that crowd groups live in ("CROW").
pub const CROWD_IMPOSTOR_SCOPE: u32 = 0x4352_4F57;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CrowdForm { Body, Impostor }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrowdImpostorStats { pub impostors: u32, pub over_cap: u32, pub no_impostor: u32 }
impl Crowds {
    /// Draws impostor members through `impostors` (scoped to `CROWD_IMPOSTOR_SCOPE`). Add one
    /// `euc_geometry::ImpostorFeature` on the same table. Replaces an earlier table.
    pub fn use_impostors(&self, impostors: Impostors);
    pub fn set_impostor(&self, mesh: CrowdMeshId, impostor: Option<ImpostorId>)
        -> Result<(), CharacterError>;
    pub fn impostor(&self, mesh: CrowdMeshId) -> Option<ImpostorId>;
    pub fn set_tier(&self, id: CrowdId, tier: CharacterTier) -> Result<(), CharacterError>;
    pub fn tier(&self, id: CrowdId) -> Option<CharacterTier>;
    /// The form decided for the last frame (from the frame before's main view).
    pub fn form(&self, id: CrowdId) -> Option<CrowdForm>;
    pub fn impostor_stats(&self) -> CrowdImpostorStats;
}
/// `mesh` posed at `clip` and `phase` by the CPU twin, unskinned: what to bake an impostor from.
pub fn crowd_posed_mesh(mesh: &MeshData, atlas: &AnimTexture, clip: Option<CrowdClip>, phase: f32)
    -> Result<MeshData, CharacterError>;

// euc_char_render
pub enum CharacterError { /* …, */ NoImpostorTable }
```

If a name or signature must differ to fit the code, change the spelling, not the meaning, and
say so in the PR.

**Steps.**
1. **`crowd_posed_mesh`** (R3) with its unit test. Run `cargo test -p euc_char_render --lib`
   first.
2. **Impostors on meshes and tiers on members** (R3, R4): `use_impostors`, `set_impostor`,
   `set_tier`, and each member's kept transform.
3. **The decision** (R5, R6): the kept view in `prepare`, the rule in `update_scene`, the groups,
   and bodies only in `prepare`, with impostor members still remembering their phase. Then
   `an_impostor_member_looks_like_its_body` and `a_member_is_a_body_or_an_impostor_never_both`.
4. **The cap** (R8). Then `the_cap_keeps_the_nearest_bodies`.
5. **ECS, stats, counters and destroy** (R9, R10). Then the `ecs.rs` addition and the rest of
   `crowd_impostors.rs`.
6. **The P5 street** (`a_p5_street_splits_by_the_table_and_the_cap`).
7. **Checks**: every command under Done when, the web profile run included.
8. **Docs** (R13):
   - Module spec:
     - a new Implementation status paragraph, "Done (crowd impostors, CHAR-08, in review)", in the
       terms above, with the measured IoU and colour differences. It records:
       - the frame-late decision;
       - one impostor a mesh;
       - no shadows, cross-fade or object motion for impostors;
       - ECS members are `Active`;
       - the `r.char.lod2_cap` default (400) against the spec's P5 number (200), for a person;
       - the distance gap (ruling gap 10), for a person.
     - "Still to do": "per-LOD meshes (the near mesh and impostors)" becomes "the near mesh,
       impostors for skinned characters". It gains CHAR-28, CHAR-29, impostors per clip, and
       object motion for moving impostors.
     - Integration points: the geometry row's "imposter processor and quad path" gains "(built:
       crowd impostor groups in `Impostors`, CHAR-08)".

     Not "Risks and open questions", Design decisions, the CVars line's numbers or the Definition
     of done boxes.
   - Build spec:
     - this WP's Status and its `Built` paragraph;
     - "Where the code stands": a crowd impostor bullet; "Settings: 9 keys, 3 live";
     - the Level now row gains "crowd impostors (CHAR-08)";
     - the CHAR-25, CHAR-26 and CHAR-27 Scope sentences;
     - CHAR-28 and CHAR-29 appended after CHAR-27.
   - `progress.md`, the settings file and `docs/what-to-use.md`, as the ruling's list says.

**Tests.** Generated neutral data only: tube and bar meshes, generated atlases as CHAR-07's tests
make them, ids from counters, no names from any game. GPU tests return early with no adapter and
ran on lavapipe here. Bakes use small settings (for example `Hemisphere`, 8 × 8 frames, a 512
atlas, supersample 2), so a debug build bakes in seconds.

`euc_char_render` (unit, in the file that holds `crowd_posed_mesh`):
- `posed_meshes_follow_the_twin`:
  - at three clips and phases, every position equals the twin's `skin_point` of `sample_rows`;
  - every posed vertex lies in the mesh's sphere for that clip;
  - normals and tangents are unit length;
  - the result has no joints or weights, and the same uvs, indices and parts;
  - an unskinned mesh and a joint past the atlas are refused, and nothing panics.

`euc_char_render/tests/crowd_impostors.rs` (GPU):
- `an_impostor_member_looks_like_its_body`:
  - a bent tube posed at one clip and phase;
  - its impostor baked from `crowd_posed_mesh` with the member's material colour;
  - one member at a frozen phase, drawn once as a body (tier `Active`, near) and once as an
    impostor (tier `Minimal`), at least 60 pixels tall, at three headings.

  In the `Albedo` capture:
  - coverage IoU is at least 0.90;
  - the mean colour difference where both draw is at most 12/255.

  These are GEOM-16's bounds; the PR states the measured numbers.
- `a_member_is_a_body_or_an_impostor_never_both`, with a member walking from 60 m to 100 m and
  back in 2 m steps, one frame a step:
  - on every frame it is either in a crowd batch or a placement of its mesh's group, never both
    and never neither while in view;
  - `form` turns to `Impostor` on the frame after the one whose main view first puts its screen
    distance past 80 m, and back the same way on the way in;
  - on its first body frame after an impostor, its motion in `MotionVectors` matches, within
    1/255, a twin member beside it at the same distance that was a body throughout;
  - `set_tier(Minimal)` makes it an impostor at 10 m, and `Player` never makes it one.
- `the_cap_keeps_the_nearest_bodies`, with ten members in view between 25 and 75 m and
  `r.char.lod2_cap` at 4:
  - the four nearest are bodies and six are impostors, and `over_cap` is 6;
  - two members at equal distance are ordered by id;
  - a `Player` member stays a body however far it is;
  - at 0 every member is an impostor, and at 2000 none is;
  - -1 and 2001 are refused.
- `members_without_an_impostor_stay_bodies`:
  - a mesh with no impostor draws its members past 80 m and past the cap as bodies, counted in
    `no_impostor`;
  - after `Impostors::remove` of a mesh's impostor, its members are bodies on the next frame,
    counted, with no panic.
- `no_table_draws_as_char_07`: with no `use_impostors`:
  - forms are all `Body`;
  - `CrowdStats` and batches equal CHAR-07's for the same scene;
  - the counters are the four CHAR-07 reports.
- `impostor_groups_cast_no_shadow_and_go_on_destroy`:
  - with a shadow view, geometry's `shadow_drawn` counter stays 0 for the crowd's groups;
  - groups live only in `CROWD_IMPOSTOR_SCOPE` (a scope-0 group of the same key is untouched);
  - `destroy` removes them;
  - `use_impostors` with a second table moves them.
- `a_p5_street_splits_by_the_table_and_the_cap`: 1,000 members of two meshes, both with
  impostors, between 5 and 200 m in one 640 × 360 view, cap 200, 900 `Active` and 100 `Minimal`.
  - At most 200 bodies are drawn, and every body is nearer than every over-cap impostor.
  - Every member past 80 m and every `Minimal` one is an impostor.
  - `members` equals bodies drawn plus bodies culled plus impostors.
  - The counters agree.
  - The frame's lavapipe time is printed, not asserted.

`euc_char_render/tests/ecs.rs` (addition):
- `ecs_crowd_members_take_impostor_form_past_the_distance`: an entity with `CrowdCharacter`,
  `WorldTransform` and `CrowdFrame` past 80 m is a placement at its drawn transform turned by its
  facing, and a body again once moved inside. Removing the entity removes the placement on the
  next frame.

**Settings.** `r.char.lod2_cap` becomes live (Int 0 to 2000, default 400 unchanged). No key is
added. `cargo run -p xtask -- check-settings` passes.

**Done when.**
- `cargo test -p euc_char_render` (unit, `crowd_impostors`, `crowds`, `ecs`, `bench_crowd`, and
  every existing test)
- `EUC_RHI_WEB_PROFILE=1 cargo test -p euc_char_render --test crowd_impostors --test crowds`
- `cargo test -p euc_char_render --features tools`
- `cargo test -p euc_geometry --test impostor` (unchanged)
- `cargo test -p euc_client --test crowd_frames` (unchanged)
- `cargo run -p xtask -- check-settings`, `check-deps`, `check-server`, `check-plan`
- `cargo run -p xtask -- ci`
- A reviewer can check:
  - every existing `euc_char_render` test passes with no expectation changed;
  - only `euc_char_render`'s `[dev-dependencies]` changed in any `Cargo.toml`;
  - `euc_geometry`, `euc_renderer`, `euc_rhi`, `euc_animation` and `euc_client` are untouched;
  - no golden, baseline, budget row or protected path changed.

**Review.**
- A member is drawn by one form in every frame. The decision is in `update_scene`, so it does
  not depend on the order of the two features' `prepare`.
- The table's rows, the distances and the cap's default are unchanged. No Open section is
  edited.
- Crowd members never enter geometry's `Skinning`, and no crate links `euc_geometry_build` but as
  a dev-dependency.
- Impostor groups stay in their scope, cast nothing, and go on `destroy`.
- A member's first body frame after an impostor moves as a body that stayed a body does: its
  remembered phase and its instance's previous transform are kept while it is an impostor.
- `CrowdStats` and CHAR-07's tests are untouched.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (What to build
15; LOD selection; Crowds; Task slicing step 7).
````

## Changes to existing WPs in the same PR

- **CHAR-08** is replaced by the full WP above. Its metadata row becomes
  `| P5 | M | CHAR-07, GEOM-05, GEOM-16 | todo |`. Then `doing`, then `review` with a `Built`
  paragraph that says "Provisional on: CHAR-07 (`review`), and through it ANIM-11 (`review`)".
- **CHAR-25** Scope, appended: "Crowd impostors' groups (CHAR-08) turn their shadows on at the
  same time (`ImpostorRange::shadows`), so near bodies and far impostors cast alike."
- **CHAR-26** Scope, appended: "The variant reaches impostors too (CHAR-D4: 'shared by mesh and
  impostor'): an impostor per variant, or a tint the impostor draw takes, chosen when this is
  expanded."
- **CHAR-27** Scope, appended: "And the crowd mesh's impostor: geometry's impostor step over the
  mesh posed by `crowd_posed_mesh` (CHAR-08) at a clip and phase the cook names." Its size becomes
  M.

## New outline WPs

Append after CHAR-27 in `docs/game-engine/build/rendering/character-rendering.md`:

````markdown
### CHAR-28 Crowd body and impostor cross-fade

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | CHAR-08 | todo |

**Scope.** Filed by `reviews/p5/next-wp-after-anim10-ruling.md` (R2). CHAR-08 switches a member
between its body and its impostor in one frame, with no margin at the LOD2 cap. Add a screen-door
cross-fade band at the impostor distance, as geometry's instance switch has (GEOM-24), with the
body and its impostor each keeping the texels the other drops. Add a margin at the cap, so two
members at nearly equal distance do not trade forms every frame. Any new number is a setting in
`character-rendering.settings.ron`, without `live` until read, and no table distance changes.
Gate: a member walking through the switch shows no frame where its coverage drops by more than
the band allows, and ten members at equal distance around the cap change form at most once each
over 300 frames.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (LOD selection;
Crowds).

### CHAR-29 Population tiers on ECS characters and crowd bodies

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-08 | todo |

**Scope.** Filed by `reviews/p5/next-wp-after-anim10-ruling.md` (R2). ECS characters and crowd
bodies take their `CharacterTier` from population's `PopulationMember.tier` (ECS only: character
rendering links no population crate), so a Minimal pedestrian draws as an impostor at any
distance and a Reduced one skips LOD0, as the LOD selection table says. A player's pawn is
`Player`. The bridge's crate is chosen when this is expanded, as CHAR-18's was. Gate: the table's
cells for ECS entities, each tier through a promotion and a demotion.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (LOD selection;
Integration points: population).
````

## Doc changes in the CHAR-08 PR, in one list

| File | Change |
|---|---|
| `docs/game-engine/build/rendering/character-rendering.md` | CHAR-08 replaced by the full WP (Depends on `CHAR-07, GEOM-05, GEOM-16`; status `doing`, then `review` with `Built`). "Where the code stands": a bullet "Crowd impostors (CHAR-08, review): crowd meshes name an impostor in geometry's table, members drawn as a body or an impostor by the LOD table and `r.char.lod2_cap`, decided in `update_scene`"; "Settings: 9 keys, 3 live" with `r.char.lod2_cap` named. The Level now row gains "crowd impostors (CHAR-08)". The CHAR-25, CHAR-26 and CHAR-27 Scope sentences (CHAR-27's size M). CHAR-28 and CHAR-29 appended after CHAR-27 |
| `docs/game-engine/modules/rendering/character-rendering.md` | Implementation status: "Done (crowd impostors, CHAR-08, in review)" with the measured numbers and the records Step 8 lists; "Still to do" as Step 8 says. Integration points: the geometry row. Not "Risks and open questions", Design decisions, the CVars line's numbers or the Definition of done boxes |
| `docs/game-engine/modules/rendering/character-rendering.settings.ron` | `r.char.lod2_cap` gains `live: true`. Nothing else |
| `progress.md` | Status row 19: append "crowd impostors: far and over-cap crowd bodies drawn as geometry's impostors by the LOD table and `r.char.lod2_cap` (CHAR-08, review)"; in its last cell, "impostors (CHAR-08)" becomes "crowd cross-fade (CHAR-28), population tiers (CHAR-29)". Section 19: a Done bullet saying the same with the measured IoU and colour difference. The P5 To do line's "impostors (CHAR-08)" becomes "crowd body and impostor cross-fade (CHAR-28), population tiers on characters (CHAR-29)". Matrix row 67 is unchanged |
| `docs/what-to-use.md` | The "Hundreds of animated background people in a 3D world" row gains: "past 80 m or the LOD2 cap they draw as geometry's impostors: `Crowds::use_impostors` and `set_impostor`, baked from `crowd_posed_mesh` (CHAR-08)" |
| `docs/guide/*`, `.claude/skills/make-a-game/SKILL.md` | Unchanged: no guide page covers 3D characters (as CHAR-07 ruled) |

## Stop and report, do not decide

Stop and report it on the board and in the PR, rather than working around it, if:
1. **Another crate must change.** The form cannot be drawn without changing `euc_geometry`,
   `euc_renderer`, `euc_rhi`, `euc_animation` or `euc_client`. For example, `Impostors` refuses
   per-frame `set_group` calls at a thousand placements, or a group's placements must be written
   in `prepare` to be seen that frame. Those are other modules' code.
2. **The image twin misses.** `an_impostor_member_looks_like_its_body` cannot reach IoU 0.90 and
   12/255 on lavapipe with a reasonable bake (frames up to 12 × 12, atlas up to 2,048). Report
   the measured numbers. Do not loosen past them.
3. **Both or neither.** A frame draws a member as a body and an impostor, or as neither while in
   view, and the cause is not in this crate.
4. **CHAR-07 moves.** CHAR-07's review changes `Crowds`, `prepare`, the clip spheres or the
   member sync, or batch 2 is split so CHAR-07 leaves the stack. CHAR-08 is provisional on it.
5. **A distance, cap or table cell looks wrong.** Meeting the P5 split seems to need a different
   `r.char.lod2_cap` default, LOD distance, table cell or `anim.lod_distances_m` default. That is
   Human review required (R14). Record it; do not change it.
6. **An Open question blocks.** A choice would settle the spec's open VAT question or animation's
   clip-choice question.
7. **Disk.** Free disk falls under about 3 GB before `xtask ci`. Then report, and run `ci` with
   `--allow-missing deny` only if cargo-deny is the missing piece, and say so.

## Notes for the implementer

- **Order.** Step 1 first. The posed mesh is the bake's ground truth, and every later image
  difference is then the impostor's, not the pose's.
- **One pose.** Bake the impostor and freeze the compared member at the same clip and phase. A
  phase that advances between the bake and the capture shows up as an IoU miss that is not the
  impostor's fault.
- **Why `update_scene`.** Do not move the decision into `prepare` because a test passes there:
  the order of `prepare` between the character feature and geometry's impostor feature comes
  from `order_features` and can change with either feature's uses.
- **Kept buffers.** Keep the candidate order and each mesh's placement list in the crowd state.
  `set_group` takes a `Vec` by value, so one allocation per crowd mesh with impostors per frame is
  accepted and recorded; nothing is allocated per member.
- **Tests set the cap.** CHAR-07's tests and `bench_crowd` draw at most 200 bodies under the
  default 400 and use no table, so they need nothing new.
- **Commit and PR.** One commit, `CHAR-08 Impostors for far characters`, first in stream A's batch
  3, on top of f2f5642e (`stream-a-pr-batching-ruling.md`: at most six WPs a batch). The PR
  section's first lines say:
  - the WP is provisional on CHAR-07 (and ANIM-11);
  - the R12 person check for VER-23;
  - the cap default and the distance gap, recorded for a person.
- **The board.** If the eucalyptus MCP server does not connect in the container, say so in the
  PR; the reviewer then updates the board.
