# CHAR-35 expansion ruling (Decision Maker, delegated, 2026-12-18)

The stream A implementer asked for the CHAR-35 outline, **Alpha-cut crowd parts and their
shadows**, to be expanded into a full WP that one agent can finish and test in this container. If
that cannot be done honestly here, the ruling must say what to do instead. The container has
lavapipe and no GPU, a few CPU cores, about 9 GB of free disk, no network for new crates, no
subagents and no person to ask for weeks. Ollie is away, and the standing instruction sends this
decision here. Nothing in this ruling marks an Open section Decided (R16).

**Verdict: CHAR-35 is buildable and testable here, as one M, with no change to any other crate.**
It goes second in stream A's batch 4, on top of CHAR-32 (14affd83). The order that
`reviews/p5/next-wp-after-char31-ruling.md` set stands: DEST-01 is still at `review`, so CHAR-35
comes next, then CHAR-33, then ANIM-27. DEST-02 comes back in front as soon as DEST-01 passes
review.

I read the following at the worktree's head, 14affd83 (`local/anim-11`). No cargo command was run
for this ruling.

Docs:
- AGENTS.md;
- `reviews/p5/next-wp-after-char31-ruling.md` in full: R1 to R15, the CHAR-32 WP, the CHAR-35
  outline and the order after it;
- `reviews/p5/stream-a-pr-batching-ruling.md`;
- the character rendering build spec: "Where the code stands"; CHAR-19, CHAR-20, CHAR-21,
  CHAR-23, CHAR-24 and CHAR-25 with their `Built` paragraphs; CHAR-32 with its `Built` paragraph;
  the CHAR-33, CHAR-34 and CHAR-35 outlines;
- the module spec: Implementation status (CHAR-20, CHAR-21, CHAR-25, CHAR-32, Still to do),
  Crowds, Invariants, Known traps, Human review required, Risks and open questions;
- `progress.md` (row 19 and section 19) and `docs/what-to-use.md` (the crowd row).

Code:
- `euc_char_render`:
  - `src/crowd.rs`: `CROWD_WORDS`, `VS_CROWD_WGSL` (`vs_crowd`, `vs_crowd_depth`), `crowd_wgsl`,
    `CrowdRenderBatch`, `BatchDraw`, `MeshEntry`, `Member`, `add_mesh`, `spawn`,
    `add_part_variants`, `set_variants`, `look_parts`, `set_outfit_impostor`, `prepare` (the
    G-buffer list part by part, the shadow lists, `map_members`, `map_meshes`), `entry_words`,
    `push_entry`, `crowd_posed_mesh`;
  - `src/parts.rs` (`PartCoverage`, `is_valid`, `PartDomain`, `part_domain`, `part_opacity`,
    `COVERAGE_WGSL`);
  - `src/feature.rs`:
    - `DRAW_WGSL`: `CharOut`, `vs_deformed`, `fs_char_cut_depth`, `fs_character` (the order of
      its discards: fade, screen door, cut);
    - `Characters::set_part_coverage`, `part_coverage` and `part_domain`;
    - `register` (the `char.normal_map` layout, `make`, the `char.crowd`, `char.crowd_depth` and
      `char.crowd_map_depth` pipelines, `crowd_source`);
    - `build_crowd`, `build_crowd_shadow`;
    - `sync_ecs`, `apply_character_look`, `apply_character_parts`;
    - `prepare` (the crowd frame it publishes) and `destroy`;
  - `src/casters.rs` (all of it, with its unit tests);
  - `src/lib.rs` (`CharacterError::InvalidCoverage`, `UnknownPart`, `UnknownCrowdMesh`);
  - `tests/crowd_parts.rs` (its rig, `split`, `halves`, `bake`, `compare`, `holes_and_extras`, the
    ECS helpers), `tests/parts.rs` (`coverage_map`, `checker`, the cut checks),
    `tests/crowd_shadows.rs`, `tests/map_shadows.rs`;
- `euc_renderer`: `MeshData` (`uvs`, `parts`), `shaders.rs` (`finish`, `draw_entry`,
  `DRAW_FADE_MAX_SLOT`, `mesh_faded_out`);
- `euc_rhi::binding` (`BindingType::UniformBuffer`, `BindingResource::Buffer { offset, size }`);
- `euc_geometry_build/src/impostor.rs`:
  - `BakeAlpha` (`Opaque`, `Mask(cutoff)`, `Blend`), `BakeMaterial`, `BakeTexture`, `BakeMesh::uv0`;
  - the raster loop: the mask tests `base_color` times the base colour texture's sample, alpha
    included, at `uv0`;
  - `check_material`.

## What the code has, and the gaps that shape the ruling

1. **A crowd member's G-buffer draw never cuts.** `vs_crowd` writes `cutoff` 0.0 into `CharOut`,
   and `build_crowd` binds group 3 with the flat normal and the white coverage. `fs_character`
   already holds CHAR-20's cut (`in.cutoff > 0.0 && char_opacity(slot, coverage, 0.0) < cutoff`),
   after the fade and the screen door. So the cut needs two things: a cutoff reaching the
   varying, and the part's coverage in group 3.
2. **The crowd list has no free word.** An entry is 8 words: the slot entry (slot, fade and LOD
   bits, all used), this frame's clip and phase, last frame's, and the model word. A ninth word
   would have these effects:
   - it changes every list's bytes;
   - it changes the stride the shadow and map paths read;
   - it breaks the literal and the record arithmetic in the unit test
     `crowd_casters_are_culled_per_map_and_packed_after_padding`.

   A cut is per (mesh, part), and every batch draws one part (CHAR-32). So the cutoff can be a
   per-draw binding instead of a per-entry word.
3. **The shadow paths have no fragment stage, and draw the whole mesh.**
   - `vs_crowd_depth` returns only a position. `fs_char_cut_depth` takes the whole `CharOut`,
     so a cut depth draw needs a vertex stage that returns `CharOut`.
   - The renderer's shadow lists and lighting's maps hold one entry a member from part 0's slot,
     drawn over the whole mesh's index range (CHAR-32 R8).
   - `char_opacity` reads the slot's material alpha. So a cut part's shadow entry needs that
     part's own slot. An uncut part needs only the model's transform, which every part's slot
     shares (REND-38).
4. **The map hook's types are pinned by an existing unit test.**
   - `CrowdMapMember { mesh, id, sphere, words }` is built by struct literal in `casters.rs`'s
     tests. `crowd_runs` groups runs by `mesh`. `record_crowd` binds group 2 only, and draws each
     run over the whole mesh.
   - CHAR-21's `record_characters` shows that the hook may bind group 3 in lighting's pass.
5. **The baker already takes a mask, and the coverage cannot reach it by itself.**
   - `BakeAlpha::Mask(cutoff)` drops a sample whose alpha is below the cutoff. The alpha is the
     base colour factor's alpha times the base colour texture's alpha at `uv0`.
   - `PartCoverage::texture` is an RHI handle with no readback. The game must give the bake the
     same texels it uploaded, as a `BakeTexture`.
   - CHAR-32's test bake passes no `uv0`. `crowd_posed_mesh` copies the uvs.
   - Geometry's impostor draw and its shadow already test the atlas's coverage. **No geometry
     change is needed.**
6. **Promoted characters never get coverage.**
   - `apply_character_parts` sets materials only. It runs on spawn and on a look change, and
     returns early for a one-part character mesh.
   - ECS characters have no coverage of their own (CHAR-19 and CHAR-20 left them so).
7. **WebGPU budget.** CHAR-24 and REND-48 hold character passes within the storage-buffer budget
   a stage. A cutoff in a **uniform** buffer adds no storage binding. Four bind groups are already
   in use, so the cut must fit within groups 0 to 3.
8. **Counters.**
   - `push_entry` returning true is what counts `shadow_drawn`.
   - The hook's `instances` is what counts `crowd_map_drawn`, and also `casters()`, which lighting
     reports as `shadow_feature_casters`.

   Per-part shadow entries would inflate all three unless the WP says they count members.
9. **Disk.** About 9 GB is free. One new test binary, the `euc_char_render` tests and one
   `xtask ci` fit.

## Rulings

**R1. Scope.** CHAR-35 builds, in `euc_char_render` only:
- **A coverage per crowd mesh part.** It is CHAR-20's `PartCoverage`, set with
  `Crowds::set_part_coverage` (R2).
- **The cut in every place a crowd part draws** (R3 to R7):
  - the `char.crowd` G-buffer draw;
  - the renderer's shadow views (`char.crowd_shadow`);
  - lighting's maps through the character hook;
  - the promoted character (R8);
  - the impostor, through the game's masked bake (R9).
- One-part meshes and uncut parts keep CHAR-32's exact path and bytes (R10).

**R2. Where the coverage lives, and its API.** The coverage lives on the **crowd mesh part**, as
the outline says: every member of a mesh shares its geometry, and a hair card is a part of the
mesh. It does not live on the outfit or the member. CHAR-20's type and checks are reused as they
are.

```rust
// euc_char_render::crowd
impl Crowds {
    /// Gives part `part` of crowd mesh `mesh` a coverage (CHAR-20's `PartCoverage`), for every
    /// member of the mesh. With a cutoff above 0 the part is alpha-cut: pixels whose opacity is
    /// below it are dropped in the G-buffer, the renderer's shadow views and lighting's maps.
    /// A cutoff of 0 has no effect, since crowd parts are never translucent. `None` removes it.
    pub fn set_part_coverage(
        &self,
        mesh: CrowdMeshId,
        part: u32,
        coverage: Option<PartCoverage>,
    ) -> Result<(), CharacterError>;
    /// Part `part`'s coverage, from `set_part_coverage`.
    pub fn part_coverage(&self, mesh: CrowdMeshId, part: u32) -> Option<PartCoverage>;
    /// `AlphaCut` for a part whose coverage has a cutoff above 0, else `Opaque`; `None` for an
    /// unknown mesh or part. Never `Translucent`: crowd parts draw opaque whatever their material.
    pub fn part_domain(&self, mesh: CrowdMeshId, part: u32) -> Option<PartDomain>;
}

pub struct CrowdRenderBatch {
    // …CHAR-32's fields, then:
    /// The batch's part is alpha-cut (CHAR-35).
    pub cut: bool,
}
```

- **Refusals, in this order:**
  1. `CharacterError::InvalidCoverage` when `!coverage.is_valid()`;
  2. `UnknownCrowdMesh(mesh)`;
  3. `UnknownPart { part, parts }` for a part at or past the mesh's part count.

  A one-part mesh takes a coverage on part 0.
- **The domain** is `parts::part_domain(0, coverage)`: the material flags count as 0, because a
  crowd part draws opaque whatever its material (CHAR-26). No new error variant, type or setting
  is added.
- **No device argument.** The change takes effect at the next `prepare`, which writes the cutoffs
  (R4). Members carry no coverage state.
- **Texture lifetime.** The texture is the game's, as for characters. The crowd neither frees it
  nor reads it back.
- **Rustdoc.** `set_part_coverage`'s rustdoc says how to bake a cut part's impostor (R9).

**R3. The cut's data: the cutoff in a uniform, the coverage in group 3. No ninth word.**
- **New group 3 layout, `char.crowd_cut`:**
  - binding 0: normal texture, FRAGMENT;
  - binding 1: filtering sampler, FRAGMENT;
  - binding 2: coverage texture, FRAGMENT;
  - binding 3: `UniformBuffer`, VERTEX.

  Bindings 0 to 2 are `char.normal_map`'s, so `fs_character` and `fs_char_cut_depth` read the
  coverage as they do now. The `char.normal_map` layout itself is unchanged.
- **New uniform buffer, `char.crowd_cuts`, owned by the feature.**
  - It holds one 256-byte record for each cut (mesh, part), in (mesh, part) order. Each record is
    a `vec4<f32>` with the cutoff in `x`. 256 bytes is WebGPU's largest
    `minUniformBufferOffsetAlignment`, so every device accepts the offsets.
  - `prepare` rewrites it when a coverage changed, and grows it as `char.crowd_words` grows.
  - `destroy` frees it (REND-55).
  - Each cut draw binds its record with `BindingResource::Buffer { offset, size: Some(16) }`.
- **No existing WGSL text changes.** `VS_CROWD_WGSL`, `CROWD_SKIN_WGSL`, `DRAW_WGSL` and
  `COVERAGE_WGSL` stay byte for byte. A new `CROWD_CUT_WGSL` in `crowd.rs` holds:
  - `@group(3) @binding(3) var<uniform> crowd_cut: vec4<f32>;`
  - `vs_crowd_cut`, which is `vs_crowd`'s body with `crowd_cut.x` as `CharOut`'s cutoff. It is a
    copy, not a refactor, so `char.crowd`'s shader text and PSO are untouched.
- **New `crowd_cut_source`.** It is `crowd_source` plus `CROWD_CUT_WGSL`, and only the three new
  pipelines are built from it. `crowd_source` itself is unchanged.
- **A unit test pins the copy.** `vs_crowd_cut` must stay `vs_crowd` except for its name and its
  cutoff argument (R12).
- **Why not a ninth word** (gap 2): it changes every list's bytes and a pinned unit test.
- **Why not the model word's spare bits:** they would quantize the cutoff, so the twin would differ
  from the character's `f32` cutoff at texels near it.
- **Why not a storage buffer:** CHAR-24's storage budget.

**R4. The G-buffer: `char.crowd_cut`. Batches are unchanged.**
- **New pipeline `char.crowd_cut`**: `vs_crowd_cut` with `fs_character`. It has `char.crowd`'s
  vertex layout, targets, depth state and back-face culling, and the layouts
  `[view, scene, char.crowd (group 2), char.crowd_cut (group 3)]`.
- **Batches.** `prepare`'s G-buffer list, its words, its batches and their order are exactly
  CHAR-32's. A batch whose part is alpha-cut has `cut: true`. Its `BatchDraw` carries the part's
  coverage texture (white when it has none) and its record's offset.
- **`build_crowd`:**
  - uncut batches draw with `char.crowd` and the flat stand-ins in group 3, as now;
  - cut batches draw with `char.crowd_cut`, with group 3 bound to the part's coverage and record;
  - whenever the pipeline changes, it sets the pipeline and binds group 3 again (the layouts of
    group 3 differ);
  - with no cut batch, the pass records exactly what it records now.
- **Pixels.** `fs_character` keeps its order: fade, screen door (the member's share), then cut. A
  pixel is drawn only if both the screen door and the cut keep it.
- `CrowdStats` and `batches()` counts are unchanged.

**R5. The renderer's shadow views: split per part only for meshes with a cut part.**
- **A mesh with no cut part** keeps CHAR-32's shadow list exactly: one entry a casting member
  from part 0's slot, and one draw over the whole mesh with `char.crowd_depth`.
- **A mesh with at least one cut part**, in each shadow view's list, in mesh order:
  - Each member keeps its one part-0 entry, as now.
  - **Each uncut part** draws one `char.crowd_depth` draw over the part's index range, all over
    those same entries (the same `first_instance` and `instances`). Every part's slot holds the
    model's one transform, so a part-0 entry places any uncut part exactly.
  - **Each cut part, in part order**, appends one entry a casting member, with that part's slot
    and otherwise the same words (no share: shadows are whole, CHAR-28), and draws them over the
    part's range.
  - Cut draws use the new **`char.crowd_depth_cut`**: `vs_crowd_cut` with `fs_char_cut_depth`,
    both faces, no bias, group 3 `char.crowd_cut`. This is CHAR-20's `char.depth_cut` for crowds.
- **The cost of a cut mesh.** With u uncut and c cut parts, it draws u + c draws a shadow view
  where it drew 1, and holds 1 + c entries a casting member where it held 1. This is recorded
  (R15).
- **`shadow_stats().shadow_drawn` counts members**, one a member a shadow view, as now. Part
  entries do not count.
- `CROWD_SHADOW_PASS` and the pass's place are unchanged.

**R6. Lighting's maps: the same split, through the hook.**
- **`CrowdMapMember` and `crowd_runs` are unchanged.** Their fields, signature and behaviour stay,
  so `crowd_casters_are_culled_per_map_and_packed_after_padding` compiles and passes unedited.
- **`prepare` publishes, in addition:**
  - **cut entries**: one `CrowdMapMember` a casting member and cut part, with that part's slot. Its
    `mesh` field holds the index of a cut draw, not a mesh index;
  - **cut draws**: for each cut (mesh, part), the part's index range, base vertex, atlas, coverage
    and record offset;
  - for each mesh with cut parts, **its uncut parts' ranges**.

  `CrowdMapFrame` gains these, and `CrowdMapMesh` gains the uncut ranges, kept `Copy`, for
  example in a fixed array of `MAX_CROWD_PARTS` and a count. The spelling is the implementer's.
- **`cast`** calls `crowd_runs` a second time over the cut entries, after the members' runs, into
  the same data buffer. Each map's cut runs are then grouped by cut draw.
- **`record_crowd`:**
  - a mesh with no cut part draws one whole-mesh draw a run with `char.crowd_map_depth`, exactly
    as now;
  - a mesh with cut parts draws each uncut part's range over the run's entries with
    `char.crowd_map_depth`;
  - then each cut run draws with the new **`char.crowd_map_depth_cut`**. This is `vs_crowd_cut`
    with `fs_char_cut_depth`, both faces, the renderer's shadow raster bias (as
    `char.map_depth_cut`), group 2 `char.crowd` on lighting's data buffer and the atlas, and
    group 3 `char.crowd_cut` with the coverage and the record;
  - `MapPipelines` gains the pipeline, the `char.crowd_cut` layout, the white coverage and the
    cuts buffer.
- **Counts.** `crowd_map_drawn` and `casters()` (lighting's `shadow_feature_casters`) count
  members. The cut runs' instances are not added. `reads()` is unchanged, since the cuts buffer is
  written in `prepare`, outside the graph.
- A frame with no cut part appends exactly the bytes it appends now, and records exactly the draws
  it records now.

**R7. Fades, switches and the screen door.**
- Every cut part's G-buffer entry carries the member's share, as every part's does (CHAR-32 R3).
  So the screen door splits the cut part's pixels with the impostor exactly as for an uncut part.
- The impostor's bake carries the same holes (R9), up to the bake's resolution.
- CHAR-28's "no hole or extra" holds by construction:
  - a fading pixel is the body's pixel or the impostor's, so it can be no extra;
  - where both twins cover a pixel, one of them draws it, so it can be no hole.
- `DRAW_FADE_MAX_SLOT` and CHAR-32's largest-part-slot rule are unchanged.
- Shadows in the band cast as the body, whole, with the cut (CHAR-28's rule: the shadow lists take
  plain entries).

**R8. The promoted character takes the crowd mesh's coverage, by part.**
- **When it applies.** Wherever CHAR-32 applies `look_parts` to an ECS character, which is on
  spawn and on a look change with a seeded `CrowdCharacter` and a look, the feature also sets
  `Characters::set_part_coverage(id, k, crowds.part_coverage(mesh, k))` for every k below
  min(n, m), `None` included. n is the crowd mesh's part count and m the character mesh's.
- **One-part characters too.** This includes part 0 and one-part character meshes, unlike
  `apply_character_parts`. CHAR-32's material rule is unchanged.
- **Parts past min(n, m)** are not touched by the crowd.
- **When the look goes away**, the coverage of every part it set is set back to `None`.
- **A change on the mesh.** `Crowds` keeps a `pub(crate)` counter that `set_part_coverage` bumps.
  `sync_ecs` reads it once a sync. When it has moved, the coverage of every ECS character with a
  look is applied again in the same sync. So a mesh's change reaches promoted characters on the
  next frame, as it reaches bodies.
- **Ownership.** While a look applies, the feature owns those parts' coverage. This is recorded,
  and the rustdoc of `set_part_coverage` and `look_parts` says it.
- **Coverage follows the look**, as materials do. A pedestrian with no seed, or whose mesh has no
  table, keeps its own `SkinnedCharacter` look and takes no crowd coverage. This is recorded.

**R9. Impostors: the game's bake masks the cut part. No helper and no geometry change.**
- **The recipe.** It goes in the rustdoc of `set_part_coverage`, `set_outfit_impostor`,
  `set_impostor` and `crowd_posed_mesh`. A cut part's `BakeSection` takes a `BakeMaterial` with:
  - `base_color` = `[r, g, b, a]`, where `a` is the part's material base colour alpha. It is 1 for
    an opaque material, as CHAR-32 bakes;
  - `alpha: BakeAlpha::Mask(cutoff)`;
  - `base_color_texture: Some(&t)`, where `t` holds the same texels the game uploaded as the
    coverage, with red, green and blue at 255 and alpha the coverage's (`srgb: false`);
  - `double_sided: false`, matching the G-buffer's back-face cull.

  The `BakeMesh` passes `uv0: &posed.uvs`.
- **The same recipe for the mesh's white bake** (CHAR-26) when the mesh has cut parts.
- **Holes in the impostor's shadow.** Geometry's impostor shadow tests the atlas's coverage, so the
  holes reach the renderer's shadow views through the group. Lighting's maps cast crowd impostors
  only after CHAR-30 (blocked on GEOM-34), which this WP does not touch.
- **Why no helper:** `euc_geometry_build` stays a dev-dependency (CHAR-08, CHAR-32), and the
  coverage texels are the game's.
- **Why no readback:** an RHI readback for a cook-time step would be new API, and the game has the
  texels already.

**R10. Uncut is CHAR-32, bit for bit.**
- A mesh with no part whose cutoff is above 0 makes no `char.crowd_cut` bind, no record and no
  extra entry or draw. Its batches, words, shadow lists, map runs and data bytes are CHAR-32's.
- A coverage with cutoff 0 is the same as none.
- Removing a coverage puts everything back.
- In a frame with a cut mesh, every other mesh's bytes are what they would be without it. So are
  the cut mesh's uncut parts in the G-buffer and its part-0 entries in shadows.
- Every existing test passes unchanged (R13).

**R11. Crates, layers, dependencies, PSOs.** Only `euc_char_render` changes:
- `src/crowd.rs`, `src/casters.rs`, `src/feature.rs` and `src/lib.rs`, the crate doc's list
  included;
- one new test file and new unit tests;
- the docs.

`Cargo.toml` is unchanged. No change to `euc_renderer`, `euc_rhi`, `euc_lighting`, `euc_geometry`,
`euc_geometry_build`, `euc_animation`, `euc_population` or `euc_client`, nor to `layers.ron`,
`deny.toml`, any settings file, golden, baseline or budget row.

**No other crate needs to change:**
- the uniform binding and buffer ranges exist in `euc_rhi`;
- lighting's `MapCasterPass` already lets the hook bind groups 2 and 3;
- the baker's `Mask` and base colour texture exist;
- geometry's impostor shadows test the atlas's coverage.

No separate WP is filed. If the build finds otherwise, that is stop condition 1.

**⚠ PSO change.** Three new pipelines: `char.crowd_cut`, `char.crowd_depth_cut` and
`char.crowd_map_depth_cut`, and one new layout, `char.crowd_cut`. Every existing pipeline's
shader text, layouts and states are unchanged. Character PSOs need a one-time re-cook (R15).

**R12. Tests.** Generated neutral data only, with no names from any game. GPU tests return early
with no adapter, and run on lavapipe here. Bounds are CHAR-07's, CHAR-20's and CHAR-25's, and none
is new or looser:
- G-buffer twins: at most 1% of covered pixels differ, and channels by at most 2/255;
- a cut keeps 30 to 70% of its part's pixels with a 4 × 4 checker at cutoff 0.5, and none when
  every texel is below the cutoff;
- shadow twins: coverage IoU at least 0.995, and depths within 1e-4 where both cover.

The full list is in the WP.

**R13. Existing tests: zero edits, zero pins.**
- No existing test, unit test or expectation changes.
- New unit tests go in the existing `#[cfg(test)]` modules of `crowd.rs` and `casters.rs`, as new
  functions only. New GPU tests go in a new `tests/crowd_cut_parts.rs`.
- If an existing test fails, that is stop condition 3. Do not edit it.

**R14. Size and dependencies.**
- **Size: M**, at its top. The work is:
  - the API and state (S);
  - the G-buffer pipeline (S);
  - the shadow split and the map split (S each);
  - the promoted character (S);
  - eight GPU tests that mostly copy CHAR-32's and CHAR-25's rigs.
- **Depends on: `CHAR-32, CHAR-20, CHAR-25`**, as the outline says.
  - CHAR-20 is `done`.
  - CHAR-32 and CHAR-25 are at `review` in this stack. The WP lists them under Provisional, and
    through them CHAR-07, CHAR-08, CHAR-26, CHAR-28, CHAR-29, CHAR-31 and ANIM-11.
  - Stop condition 4 covers any of them moving.
- **No split.** The three cut places share one layout, one buffer and one vertex stage. Splitting
  them would ship a crowd that cuts in the G-buffer and casts whole quads, which is worse than
  CHAR-32's honest opaque.

**R15. The person checks and the records.**
- **Person checks:**
  - **VER-23:** on a real GPU with real crowd content (hair cards, lace), cut parts read as cut
    on bodies, the band and switch, the promoted character and outfit impostors, with the holes
    in shadows under a low sun. A cut part at 80 m does not shimmer more than its impostor.
  - **VER-20:** `bench_crowd_p5` with one cut part on a three-part mesh, on a GPU with
    timestamps, against the LOD2 bone-texture row (≤ 0.20 ms, hard limit 0.40 ms). A cut batch
    discards in the fragment stage, which loses early depth.
  - The PR carries forward the person checks of CHAR-07, CHAR-08, CHAR-25, CHAR-26, CHAR-28,
    CHAR-29, CHAR-31 and CHAR-32.
- **Recorded for a person, not decided:**
  - the PSO change (three pipelines, one layout: a one-time re-cook, as CHAR-20's and CHAR-21's
    were);
  - the coverage belongs to the crowd mesh part, not the outfit. Every outfit of a mesh shares a
    part's cut, so lace on one outfit and cloth on another need two meshes. CHAR-23 (coverage
    read from the material) is the long-term fix, and its Scope gains the crowd's
    `set_part_coverage` (see "Changes to existing WPs");
  - a mesh with u uncut and c cut parts draws u + c shadow draws a view, and holds 1 + c shadow
    entries a casting member;
  - the impostor's holes are only as fine as its bake. The game passes the coverage texels to the
    bake;
  - a promoted character's crowd-given coverage is owned by the feature while the look applies,
    and follows the look (none without a seed);
  - a coverage with cutoff 0 does nothing on a crowd part;
  - cut parts cull back faces in the G-buffer and cast both faces, as characters' cut parts do;
  - crowd impostors' holes reach lighting's maps only with CHAR-30.

  No LOD table entry, distance, cap or bias changes.

**R16. Open sections.** Nothing here decides an Open item:
- the spec's open question on vertex animation textures, and animation's on who changes a crowd
  clip, are untouched;
- the PR must not edit any of these in the module spec:
  - the LOD table;
  - "Risks and open questions";
  - Design decisions;
  - Human review required;
  - Known traps;
  - Invariants;
  - Data formats;
  - the Definition of done boxes;
- no guide page covers 3D crowds, so `docs/guide/` and the `make-a-game` skill are unchanged.

## The full WP (replaces the CHAR-35 outline in `docs/game-engine/build/rendering/character-rendering.md`)

````markdown
### CHAR-35 Alpha-cut crowd parts and their shadows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | CHAR-32, CHAR-20, CHAR-25 | todo |

**Goal.** CHAR-32 draws every crowd part opaque, so hair cards, lace and foliage on gear show
their whole quads. Give a crowd mesh's part CHAR-20's coverage (`Crowds::set_part_coverage`), and
cut its pixels in every place the part draws:
- `char.crowd`;
- the renderer's shadow views (`char.crowd_shadow`);
- lighting's maps through the character hook;
- the promoted character;
- the impostor, through a masked bake.

One-part meshes and uncut parts keep CHAR-32's exact path and bytes. Ruling:
`reviews/p5/char35-expansion-ruling.md` (R1 to R16).

**Read first.**
- The ruling, and `reviews/p5/next-wp-after-char31-ruling.md` (R3, R5 and R8).
- Module spec: Implementation status (part domains (CHAR-20), CHAR-21, CHAR-25, CHAR-28, CHAR-32);
  Crowds; Known traps; Human review required.
- CHAR-20, CHAR-21, CHAR-25 and CHAR-32 in this build spec, with their `Built` paragraphs.
- Code:
  - `euc_char_render`:
    - `src/parts.rs`;
    - `src/crowd.rs`: `VS_CROWD_WGSL`, `crowd_wgsl`, `CrowdRenderBatch`, `BatchDraw`,
      `MeshEntry`, `prepare`, `entry_words`, `push_entry`, `set_outfit_impostor`,
      `crowd_posed_mesh`;
    - `src/feature.rs`: `DRAW_WGSL` (`CharOut`, `fs_char_cut_depth`, `fs_character`),
      `set_part_coverage`, `register` (`make`, the crowd pipelines), `build_crowd`,
      `build_crowd_shadow`, `sync_ecs`, `apply_character_parts`, `destroy`;
    - `src/casters.rs` (all of it, and its unit tests);
    - `tests/parts.rs` (`coverage_map`, `checker`), `tests/crowd_parts.rs`,
      `tests/crowd_shadows.rs`, `tests/map_shadows.rs`;
  - `euc_renderer`: `shaders.rs` (`finish`, `mesh_faded_out`);
  - `euc_rhi::binding` (`UniformBuffer`, buffer ranges);
  - `euc_geometry_build::impostor` (`BakeAlpha::Mask`, `BakeMaterial::base_color_texture`,
    `BakeTexture`, `BakeMesh::uv0`).

**Change.**
- `euc_char_render`:
  - `src/crowd.rs`:
    - a coverage per mesh part on `MeshEntry`;
    - `set_part_coverage`, `part_coverage` and `part_domain` (R2), and a `pub(crate)` coverage
      counter (R8);
    - `CrowdRenderBatch::cut`, and `BatchDraw`'s coverage and record (R4);
    - the shadow lists' split for meshes with cut parts (R5);
    - the map frame's cut entries, cut draws and uncut ranges (R6);
    - `CROWD_CUT_WGSL` (`vs_crowd_cut` and the cutoff uniform) (R3);
    - the rustdoc of `set_part_coverage`, `set_impostor`, `set_outfit_impostor`, `look_parts` and
      `crowd_posed_mesh` (R8, R9).
  - `src/casters.rs`: cut runs, `record_crowd`'s per-part and cut draws, and `MapPipelines`'
    additions (R6).
  - `src/feature.rs`:
    - the `char.crowd_cut` layout and the `char.crowd_cuts` buffer (written in `prepare`, freed
      in `destroy`);
    - the pipelines `char.crowd_cut`, `char.crowd_depth_cut` and `char.crowd_map_depth_cut`;
    - `build_crowd` and `build_crowd_shadow` (R4, R5);
    - the promoted character's coverage in `sync_ecs` (R8).
  - `src/lib.rs`: the crate doc's list of what is built.
- Tests:
  - new: `euc_char_render/tests/crowd_cut_parts.rs`;
  - new unit tests in `src/crowd.rs` and `src/casters.rs`.

  No existing test changes.
- Docs as Step 8 lists.

No `Cargo.toml`, settings file, crate, third-party dependency, golden, baseline or budget row
changes. No existing WGSL text changes: `VS_CROWD_WGSL`, `CROWD_SKIN_WGSL`, `DRAW_WGSL` and
`COVERAGE_WGSL` are byte for byte the same, and `CROWD_CUT_WGSL` is new. `euc_renderer`,
`euc_rhi`, `euc_lighting`, `euc_geometry`, `euc_geometry_build`, `euc_animation`,
`euc_population` and `euc_client` are not changed.

**API.**

```rust
// euc_char_render::crowd
pub struct CrowdRenderBatch {
    pub mesh: CrowdMeshId,
    pub atlas: CrowdAtlasId,
    pub part: u32,
    pub first_instance: u32,
    pub instances: u32,
    /// The batch's part is alpha-cut (CHAR-35).
    pub cut: bool,
}

impl Crowds {
    /// CHAR-20's coverage on part `part` of `mesh`, for every member; `None` removes it.
    /// Refuses, in order: an invalid cutoff (`InvalidCoverage`), an unknown mesh
    /// (`UnknownCrowdMesh`), a part past the mesh's parts (`UnknownPart`).
    pub fn set_part_coverage(
        &self,
        mesh: CrowdMeshId,
        part: u32,
        coverage: Option<PartCoverage>,
    ) -> Result<(), CharacterError>;
    pub fn part_coverage(&self, mesh: CrowdMeshId, part: u32) -> Option<PartCoverage>;
    /// `AlphaCut` or `Opaque` (`parts::part_domain(0, coverage)`); `None` for an unknown mesh or
    /// part.
    pub fn part_domain(&self, mesh: CrowdMeshId, part: u32) -> Option<PartDomain>;
}
```

If a name or signature must differ to fit the code, change the spelling, not the meaning, and
say so in the PR.

**Steps.**
1. **Coverage on mesh parts** (R2): the API, the domain, `CrowdRenderBatch::cut` and the counter.
   Run `cargo test -p euc_char_render`. Every existing test must pass unchanged.
2. **The G-buffer cut** (R3, R4): the layout, the buffer, `CROWD_CUT_WGSL`, `char.crowd_cut` and
   `build_crowd`. Then `crowd_part_coverage_is_validated_and_kept_per_mesh_part` and
   `a_cut_crowd_part_draws_like_its_cut_character_twin`.
3. **Shadow views** (R5): the split lists and `char.crowd_depth_cut`. **Maps** (R6): the cut
   entries and draws, `record_crowd` and `char.crowd_map_depth_cut`. Then
   `a_cut_crowd_part_casts_its_holes_like_its_character_twin`, and the unit tests
   `cut_parts_add_map_entries_but_count_members` and `crowd_cut_vertex_is_vs_crowd_but_its_cutoff`.
4. **Bytes** (R10): `uncut_crowd_parts_keep_char_32_s_bytes`. Run `cargo test -p euc_char_render`.
5. **Forms** (R7, R9): `each_form_of_a_cut_member_keeps_its_holes`,
   `a_cut_member_fades_with_no_hole_or_extra` and `a_cut_member_s_impostor_casts_its_holes`.
6. **Promotion** (R8): `a_promoted_pedestrian_keeps_its_cut_parts`.
7. **Checks**: every command under Done when, the web profile run included.
8. **Docs** (R15, R16):
   - Module spec:
     - a new Implementation status paragraph after CHAR-32's: "Done (alpha-cut crowd parts,
       CHAR-35, in review)", in the terms above. It carries:
       - the measured numbers;
       - the PSO change;
       - R15's person checks and records;
       - "Provisional on CHAR-32 and CHAR-25 (and CHAR-07, CHAR-08, CHAR-26, CHAR-28, CHAR-29,
         CHAR-31 and ANIM-11), all in review".
     - In CHAR-32's paragraph, "alpha-cut ones wait for CHAR-35" becomes "alpha-cut ones wait for
       CHAR-35 (below)".
     - "Still to do":
       - drop "alpha-cut crowd parts and their shadows (CHAR-35), ";
       - after "a tint per crowd part", add ", a crowd part coverage per outfit rather than per
         mesh part".

     Do not edit the LOD table, "Risks and open questions", Design decisions, Human review
     required, Known traps, Invariants, Data formats or the Definition of done boxes.
   - Build spec:
     - this WP's Status and its `Built` paragraph, with the PSO change;
     - "Where the code stands": a bullet after CHAR-32's, "Alpha-cut crowd parts (CHAR-35,
       review): a crowd mesh part with a coverage (`Crowds::set_part_coverage`) is cut in
       `char.crowd`, the renderer's shadow views and lighting's maps, on the promoted character
       and in a masked impostor bake";
     - in "Missing", drop "alpha-cut crowd parts (CHAR-35), ";
     - the Level now row gains "; alpha-cut crowd parts (CHAR-35)";
     - CHAR-23's Scope sentence, as the ruling's "Changes to existing WPs" gives it.
   - `progress.md` and `docs/what-to-use.md`, as the ruling's table says.

**Tests.** Generated neutral data only: CHAR-07's bar, CHAR-28's tube, CHAR-20's coverage maps,
and grey, green and plain materials. No names from any game. GPU tests return early with no
adapter, and ran on lavapipe here.

The test data:
- **"The carded bar"**:
  - part 0 is CHAR-07's bar;
  - part 1 is a card: a 0.6 m × 0.6 m quad beside the bar's upper half, facing the camera,
    UVs (0, 0) to (1, 1), every vertex weighted 1.0 to the bar's upper joint, so it bends with
    it;
  - the card is placed so that its region and the bar's are disjoint in every capture a test
    measures. The test asserts that from a bar-only capture.
- **"The carded tube"** is the same card on CHAR-28's tube.
- **"The checker"** is CHAR-20's 4 × 4 checker coverage map at cutoff 0.5. **"All below"** is
  CHAR-20's map whose every texel is below the cutoff. Each test that needs the texels on the CPU
  builds them with the same function it uploads them from.
- **"R"** is the card's region: the pixels the uncut card covers that the bar-only capture does
  not. Every R used has at least 1,500 pixels, and each checker cell spans at least 8 pixels a
  side. The test asserts both before it checks. If they are smaller, move the member nearer, use
  a view of up to 512 × 512, or grow the card up to 1 m. That is not a loosening.
- **"The card's shadow region"** is the same in a shadow capture. It has at least 1,000 texels,
  with cells of at least 8 texels a side.

`euc_char_render` unit tests (new functions in the existing test modules):
- `crowd.rs`, `crowd_cut_vertex_is_vs_crowd_but_its_cutoff`: `vs_crowd_cut`'s text is
  `vs_crowd`'s with only its name and its cutoff argument (`crowd_cut.x` for `0.0`) replaced.
- `casters.rs`, `cut_parts_add_map_entries_but_count_members`:
  - cut entries packed after the members' runs keep their words and their cut-draw grouping;
  - the members' runs and bytes are those of the same call without cut entries;
  - `instances` counts members only.

`euc_char_render/tests/crowd_cut_parts.rs` (GPU):
- `crowd_part_coverage_is_validated_and_kept_per_mesh_part`:
  - **refusals**: a cutoff of NaN, -0.1 or 1.1 gives `InvalidCoverage` (on an unknown mesh too, so
    the order holds); an unknown mesh gives `UnknownCrowdMesh`; part 2 of a two-part mesh gives
    `UnknownPart { part: 2, parts: 2 }`;
  - **read-back**: `part_coverage` reads back, and `None` removes it;
  - **domains**: `part_domain` is `Opaque` with none, `AlphaCut` with the checker at 0.5, `Opaque`
    with a texture and cutoff 0, and `None` for an unknown part. A one-part mesh takes a coverage
    on part 0;
  - **independence**: two meshes keep their coverages apart;
  - **batches**: with members in view, the cut part's batch has `cut: true` and every other batch
    `false`. `stats().batches` and the batches' parts, first instances and counts equal the run
    with no coverage.
- `a_cut_crowd_part_draws_like_its_cut_character_twin`. CHAR-07's four `(phase, facing)` poses of
  the carded bar. The crowd member's part 1 has the checker. Its twin character is spawned with
  `spawn_parts([grey, green])`, with the same coverage on part 1 through
  `Characters::set_part_coverage`:
  - CHAR-07's `compare` on Albedo, Normals and Depth: at most 1% of covered pixels differ, and
    channels by at most 2/255;
  - in both, the cut keeps 30 to 70% of R;
  - with all-below, both keep none of R. With no coverage, both keep all of it;
  - the worst share and channel, and each kept share, are printed.
- `a_cut_crowd_part_casts_its_holes_like_its_character_twin`. The same member and twin, frozen at
  one pose. First CHAR-25's `View::shadow`, sized so the card spans at least 32 texels. Then
  `tests/map_shadows.rs`'s cascade rig (one cascade, 1024 texels, the character hook):
  - crowd against twin: coverage IoU at least 0.995, and depths within 1e-4 where both cover;
  - the card's shadow region keeps 30 to 70% of its texels with the checker, none with all-below,
    and all with no coverage, for both;
  - `shadow_stats()` is `{ casting: 1, shadow_drawn: 1 }` with and without the cut;
  - `shadow_feature_casters` is 1 for the crowd run, and the `crowd_map_drawn` counter is 1 a
    frame. Part entries do not count;
  - the measured IoU and depth difference are printed.
- `uncut_crowd_parts_keep_char_32_s_bytes`. **First**, the carded bar in three runs:
  - never given a coverage;
  - given the checker and then `None`;
  - given a texture with cutoff 0.

  For each run, the Albedo, Normals, Depth and InstanceIds captures, a shadow view and the cascade
  are bit-identical to the first run's. `batches()` are equal, with every `cut` false, and so is
  `shadow_stats()`.

  **Then** two meshes side by side and apart: A, the carded bar, and B, CHAR-32's two-part split
  bar, with no coverage. Two runs, A's card cut and A's card uncut:
  - every pixel outside A's R, and every shadow and cascade texel outside A's card shadow region,
    is bit-identical between the two runs;
  - B's batches are equal in the two runs.
- `each_form_of_a_cut_member_keeps_its_holes`. The carded tube, card cut by the checker, at
  CHAR-32's distances. Its outfit has an impostor baked as R9 says (the card's section
  `BakeAlpha::Mask(0.5)` with the checker texels, `uv0` set, `atlas_px` 2048). The forms are:
  - body (`Player`);
  - band (CHAR-28's share 8);
  - switch (CHAR-31's share 8);
  - impostor (`Minimal`);
  - promoted character (ECS, as CHAR-32's promotion test promotes).

  For each, the share of R covered is measured, and the bounds are:
  - **character**: at most 1% of R's pixels differ in coverage from the body's;
  - **band, switch and impostor**: the covered share is within 0.10 of the body's;
  - **impostor**: in addition, at least 80% of R's pixels agree with the body's (both covered or
    both not).

  All forms keep at least 0.25 and at most 0.75 of R. Per form, the covered share and the
  agreement are printed.
- `a_cut_member_fades_with_no_hole_or_extra`. CHAR-28's twins (body `Player`, impostor `Minimal`)
  for a carded-tube member with the checker cut and its masked outfit bake, through a walk
  through the band and a CHAR-31 tier switch at 40 m. CHAR-28's `holes_and_extras` is (0, 0) on
  every frame. The frame count is printed.
- `a_cut_member_s_impostor_casts_its_holes`. In a renderer shadow view, the carded-tube member is
  `Minimal`, first with the masked bake and then with the same bake unmasked (`Opaque`):
  - the masked bake's shadow covers 30 to 70% of the card's shadow region that the unmasked bake
    covers;
  - the masked impostor's covered share of that region is within 0.10 of the cut body's (the same
    member as `Player`).

  Lighting's cascade is not asserted for impostors (CHAR-30).
- `a_promoted_pedestrian_keeps_its_cut_parts`. ECS crowd entities on the carded tube, part 1 cut,
  over a two-row table, with 16 seeds. Two-part and three-part character meshes. The steps run
  crowd, then character, then crowd:
  - promoted, each character's `part_coverage(id, k)` equals `crowds.part_coverage(mesh, k)` for
    k below min(n, m), and part 2 of a three-part character has `None`;
  - demoted and promoted again, there are 0 mismatches;
  - on one seed, R's coverage on the last crowd frame and on the first character frame differs in
    at most 1% of R's pixels;
  - `set_part_coverage(mesh, 1, None)` while promoted reaches every character's part 1 on the
    next frame;
  - a seed of `None` sets every crowd-given coverage back to `None`.

Existing tests: none changes (R13).

**Settings.** None. `cargo run -p xtask -- check-settings` passes unchanged.

**Done when.**
- `cargo test -p euc_char_render`: unit tests, `crowd_cut_parts`, `crowd_parts`, `crowds`,
  `crowd_variants`, `crowd_fade`, `crowd_switch`, `crowd_impostors`, `crowd_shadows`, `ecs_tiers`,
  `ecs`, `parts`, `map_shadows`, and every existing test.
- `EUC_RHI_WEB_PROFILE=1 cargo test -p euc_char_render --test crowd_cut_parts --test crowd_parts --test crowd_shadows`
- `cargo test -p euc_char_render --features tools`
- `cargo test -p euc_geometry --test impostor` (unchanged)
- `cargo test -p euc_client --test crowd_frames --test population_tiers` (unchanged)
- `cargo run -p xtask -- check-settings`, `check-deps`, `check-server`, `check-plan`
- `cargo run -p xtask -- ci`
- A reviewer can check:
  - no existing test changed;
  - no `Cargo.toml` or settings file changed;
  - no existing WGSL text changed;
  - no file changed in `euc_renderer`, `euc_rhi`, `euc_lighting`, `euc_geometry`,
    `euc_geometry_build`, `euc_animation`, `euc_population` or `euc_client`;
  - no golden, baseline, budget row or protected path changed.

**Review.**
- A mesh with no part cut takes exactly CHAR-32's path: the same words, batches, shadow lists, map
  runs and draws, and no `char.crowd_cut` bind.
- A cut batch is CHAR-32's batch with `cut: true`, `char.crowd_cut` and its part's coverage and
  record. The G-buffer list is unchanged.
- The shadow views and maps of a mesh with cut parts:
  - each member's part-0 entry draws every uncut part;
  - each cut part adds its own entries with that part's slot, drawn with the cut pipeline;
  - the counters count members.
- `CrowdMapMember` and `crowd_runs` are unchanged.
- Every cut part's entry carries the member's share. The impostor's bake is masked by the game,
  as the rustdoc says.
- A promoted character takes the mesh's coverage on parts below min(n, m) with its look, and
  loses it with the look.
- Nothing is allocated per member per frame in `prepare`.

**Spec.** [character-rendering.md](../../modules/rendering/character-rendering.md) (Crowds;
Implementation status: part domains, CHAR-32).
````

## Changes to existing WPs in the same PR

- **CHAR-35** is replaced by the full WP above.
  - Its metadata row stays `| P5 | M | CHAR-32, CHAR-20, CHAR-25 | todo |`, then becomes `doing`,
    then `review`.
  - Its `Built` paragraph says "Provisional on: CHAR-32 and CHAR-25 (`review`), and through them
    CHAR-07, CHAR-08, CHAR-26, CHAR-28, CHAR-29, CHAR-31 (`review`) and ANIM-11 (`review`)".
  - It carries the measured numbers, a `**⚠ PSO change.**` paragraph, R15's person checks
    (`Person check:` bullets under `Still open:`) and R15's records.
- **CHAR-23** (todo). Append one sentence to its Scope: "The crowd's part coverage (CHAR-35:
  `Crowds::set_part_coverage`, held per crowd mesh part) is read from each outfit's part material
  too, which also gives a coverage per outfit (`reviews/p5/char35-expansion-ruling.md` R15)."
  Nothing else in CHAR-23 changes.
- No other WP's text changes. CHAR-33, CHAR-34 and ANIM-27 stay as they are.

## Doc changes in the CHAR-35 PR, in one list

| File | Change |
|---|---|
| `docs/game-engine/build/rendering/character-rendering.md` | CHAR-35 replaced by the full WP (status `doing`, then `review` with `Built` and the PSO change). "Where the code stands": Step 8's bullet after CHAR-32's. "Missing": drop "alpha-cut crowd parts (CHAR-35), ". The Level now row gains "; alpha-cut crowd parts (CHAR-35)". CHAR-23's Scope sentence, as above |
| `docs/game-engine/modules/rendering/character-rendering.md` | Implementation status: the new paragraph after CHAR-32's, and in CHAR-32's paragraph "alpha-cut ones wait for CHAR-35 (below)". "Still to do" as Step 8 says. Not the LOD table, "Risks and open questions", Design decisions, Human review required, Known traps, Invariants, Data formats or the Definition of done boxes |
| `progress.md` | **Status row 19**: append ", alpha-cut crowd parts: a crowd mesh part's coverage cuts it on bodies, in shadows and maps, on promoted characters and in masked impostor bakes (CHAR-35, review)". In its last cell, drop "alpha-cut crowd parts (CHAR-35), ". **Section 19**: a Done bullet saying the same, with the measured numbers (the twin's worst share and channel, the kept shares, the shadow IoU and depth difference, each form's covered share and the impostor's agreement). In the P5 To do line, drop "alpha-cut crowd parts (CHAR-35), " |
| `docs/what-to-use.md` | In the "Hundreds of animated background people in a 3D world" row, after the CHAR-32 clause, add: "; a crowd mesh part can be alpha-cut (hair cards, lace) with `Crowds::set_part_coverage`, in its shadows and on the promoted character too, with the impostor baked masked (CHAR-35)" |
| `docs/guide/*`, `.claude/skills/make-a-game/SKILL.md` | Unchanged: no guide page covers 3D crowds |

## Stop and report, do not decide

Report it on the board and in the PR, rather than working around it, if:
1. **Another crate must change.** For example:
   - lighting's `MapCasterPass` cannot bind group 3 with a uniform range;
   - `euc_rhi` refuses a uniform buffer range at a 256-byte offset;
   - the baker cannot take the coverage as a base colour texture with `Mask`;
   - geometry's impostor shadow ignores the baked holes.

   These are other modules' code. File nothing; report what is needed.
2. **A twin misses.** The G-buffer twin misses 1% and 2/255, or the shadow twin misses IoU 0.995
   or 1e-4. Report the numbers and the pose. Do not loosen.
3. **Existing tests.** Any existing test, unit test or expectation fails. Report it. Do not edit it
   (R13).
4. **A dependency moves.** CHAR-32, CHAR-25, CHAR-28, CHAR-31 or CHAR-20's `PartCoverage` changes
   in review in a way that touches the crowd list, `prepare`, the shadow lists, the hook or the
   coverage. Or batch 3 or 4 is split so that one of them leaves the stack.
5. **The impostor checks miss**, at a footprint where R has at least 1,500 pixels and cells at
   least 8 pixels: the covered share is off by more than 0.10, or the agreement is below 80%.
   - Report per form: the numbers, the bake's settings and R's size.
   - `supersample` may go up to 4. Say so if it does.
   - Do not loosen a bound or shrink R to pass.
6. **Bytes move.** `uncut_crowd_parts_keep_char_32_s_bytes` finds any differing byte or texel
   outside the card's regions. That is R10 broken. Report it.
7. **WebGPU limits.** The web profile run fails on the new layout, the uniform or the bind groups.
8. **An Open question blocks.** A choice would settle the spec's VAT question or animation's
   crowd clip question.
9. **Disk.** Free disk falls under about 3 GB before `xtask ci`. Run `cargo clean -p` on crates
   that are not needed, or report. Run `ci` with `--allow-missing deny` only if cargo-deny is the
   missing piece, and say so.
10. **A cost wants a number.** A cap on cut parts, a budget row, or a coverage per outfit. These
    are R15's records or Human review. Record it; do not change it.

## Notes for the implementer

- **`vs_crowd_cut`.** Copy `vs_crowd`'s body into `CROWD_CUT_WGSL` and change only the name and
  the 0.0 passed as `CharOut`'s cutoff (its 12th field) to `crowd_cut.x`. The unit test compares
  the two texts with those two substitutions. Build `crowd_cut_source` as
  `format!("{crowd_source}{CROWD_CUT_WGSL}")`, and make only the three new pipelines from it.
- **`char.crowd_depth_cut` and `char.crowd_map_depth_cut`.** Make them as CHAR-20's `make` makes
  `char.depth_cut` and `char.map_depth_cut`: no colour targets, `CullMode::None`, the fragment
  `fs_char_cut_depth`, and for the map one the bias. Their vertex stage is `vs_crowd_cut` with
  `crowd_vertex_layout()`, and their layouts are `[view, scene, char.crowd, char.crowd_cut]`.
- **Records.** One record a cut (mesh, part), at offset `256 × r`, in (mesh, part) order. Write
  the buffer in `prepare` only when the set of cuts or a cutoff changed, and reuse it. Each
  `BatchDraw` and each map cut draw carries its record's offset and coverage texture. Group 3's
  bind group is then `[flat_normal, sampler, coverage, Buffer { offset, size: Some(16) }]`.
- **Shadow lists.** Push a mesh run's part-0 entries as now. If the mesh has cut parts, replace
  that run's one whole-mesh `BatchDraw` with one `BatchDraw` an uncut part over the same
  `first_instance..+instances`. Then, for each cut part, push the run's members again with
  `Some(k)`-style slot lookup but share 0. `shadow_drawn` counts the first pass only.
- **The map frame.** Keep `CrowdMapMember` and `crowd_runs` as they are. Publish the cut entries
  as `CrowdMapMember`s whose `mesh` is the cut-draw index, so `crowd_runs` groups them by cut
  draw. Call it once for members and once for cuts. The second call's `instances` is not added to
  `crowd_drawn` or to `casters`.
- **Twin rigs.** Copy CHAR-07's `compare`, CHAR-20's `coverage_map` and `checker`, CHAR-25's
  shadow-view and cascade capture, and CHAR-32's rig, `bake`, promotion helpers and
  `holes_and_extras` into `crowd_cut_parts.rs`, since test files share no module here. Give
  `bake` a `uv0` and, for a cut section, a `BakeTexture` built by the same function as the
  uploaded checker.
- **The promoted character.** Put the coverage beside `apply_character_parts`, at both of its call
  sites. Keep the counter check to one `Crowds` lock a sync.
- **Commit and PR.** One commit, `CHAR-35 Alpha-cut crowd parts and their shadows`, second in
  stream A's batch 4, on top of CHAR-32 (14affd83). That is two of at most six WPs
  (`stream-a-pr-batching-ruling.md`: one commit a WP). The CHAR-23 sentence rides in this commit.
  The PR section's first lines say:
  - the WP is provisional on CHAR-32 and CHAR-25, and through them on CHAR-07, CHAR-08, CHAR-26,
    CHAR-28, CHAR-29, CHAR-31 and ANIM-11;
  - the PSO change;
  - R15's person checks and records;
  - that no existing test and no existing WGSL text was edited.
- **The board.** Set CHAR-35 to `in_progress`, then `review`. If the eucalyptus MCP server does
  not connect in the container, say so in the PR. The reviewer then updates the board.
- **After CHAR-35.** The order stands: DEST-02 if DEST-01 has passed review by then, else CHAR-33,
  then ANIM-27.
